//! The app: where the two windows go, what the keys do, and what persists.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, AppContext, Bounds, Context, Entity, PlatformDisplay, Subscription, TitlebarOptions,
    Window, WindowBounds, WindowHandle, WindowId, WindowOptions, size,
};

use crate::clock::Clock;
use crate::deck::Deck;
use crate::launch::{Launch, Projector};
use crate::monitors::{Monitor, audience_monitor, names_of, next_audience_monitor};
use crate::outputs::{Outputs, display_uuid};
use crate::screen::Screen;
use crate::settings::Saved;
use crate::stage::{self, SettingsChanged, Stage};
use crate::talk::{Action, Outcome};
use crate::watch;

/// How often to look for a changed deck or notes file.
const RELOAD_POLL: Duration = Duration::from_secs(1);

/// Variables the nixGL wrappers set to Nix's Mesa. A browser from the system must not load it.
const NIXGL: [&str; 7] = [
    "LD_LIBRARY_PATH",
    "LIBGL_DRIVERS_PATH",
    "LIBVA_DRIVERS_PATH",
    "__EGL_VENDOR_LIBRARY_FILENAMES",
    "GBM_BACKENDS_PATH",
    "VK_ICD_FILENAMES",
    "VK_LAYER_PATH",
];

/// The app during a talk: the two windows, the monitors, and the saved preferences.
pub struct Console {
    stage: Entity<Stage>,
    clock: Entity<Clock>,
    outputs: Outputs,
    monitors: Vec<Monitor>,
    placement: Placement,
    /// The monitor list last checked for missing requested monitors.
    checked: Vec<String>,
    saved: Saved,
    /// Where `saved` goes, if ppm has somewhere to keep it.
    saved_at: Option<PathBuf>,
    presenter: Option<WindowHandle<Screen>>,
    /// The monitor the presenter was last put fullscreen on, or `None` while its monitor is missing.
    presenter_on: Option<String>,
    audience: Option<WindowHandle<Screen>>,
    _subscriptions: Vec<Subscription>,
}

/// Where the two windows go.
struct Placement {
    projector: Projector,
    /// The monitor the presenter goes fullscreen on, or `None` for a normal window.
    presenter: Option<String>,
    /// The monitor name the projector window is on, `window` when windowed, or `None` while it is closed.
    shown_on: Option<String>,
    /// The monitor the presenter window is on, as the compositor last reported it.
    presenter_at: Option<String>,
}

impl Placement {
    /// The monitor the audience is fullscreen on, if any.
    fn audience_monitor(&self) -> Option<&str> {
        match self.projector {
            Projector::Monitor { .. } => self.shown_on.as_deref(),
            Projector::Windowed => None,
        }
    }

    /// One line for each monitor asked for by name that is not among `names`, saying what
    /// happens without it.
    fn missing(&self, names: &[String]) -> Vec<String> {
        let connected: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| !name.is_empty())
            .collect();
        let requested = [
            (self.projector.requested(), "there is no audience window"),
            (
                self.presenter.as_deref(),
                "the presenter stays a normal window",
            ),
        ];
        requested
            .into_iter()
            .filter_map(|(monitor, so)| {
                let monitor = monitor.filter(|monitor| !connected.contains(monitor))?;
                Some(format!(
                    "Monitor {monitor} is not connected, so {so}. Connected: {}.",
                    connected.join(", ")
                ))
            })
            .collect()
    }

    /// Asks for the next monitor among `names` that the presenter is not on, for a fullscreen
    /// audience. From then on the audience asks for that monitor by name. Returns its name.
    fn move_audience(&mut self, names: &[String]) -> Option<String> {
        let Projector::Monitor { requested } = &mut self.projector else {
            return None;
        };
        let next = next_audience_monitor(
            names,
            self.shown_on.as_deref(),
            self.presenter_at.as_deref(),
        )?;
        log::info!("Alt+m moves the audience to {}", names[next]);
        *requested = Some(names[next].clone());
        Some(names[next].clone())
    }

    /// Where the audience belongs among `names`: a monitor's name, `window`, or nowhere.
    fn audience_place(&self, names: &[String]) -> Option<String> {
        match &self.projector {
            Projector::Windowed => Some(String::from("window")),
            Projector::Monitor { requested } => {
                audience_monitor(names, requested.as_deref(), self.presenter.as_deref())
                    .map(|index| names[index].clone())
            }
        }
    }
}

impl Console {
    /// Starts the talk `launch` describes, on its opened `deck`: opens the presenter, and the
    /// audience where it belongs. The app keeps the console until it quits.
    ///
    /// # Errors
    ///
    /// Fails if ppm cannot reach the compositor, or cannot open the presenter window.
    pub fn start(launch: Launch, deck: Deck, cx: &mut App) -> anyhow::Result<Entity<Console>> {
        let outputs = Outputs::connect()?;
        let saved_at = Saved::path()
            .inspect_err(|err| log::warn!("cannot keep the settings: {err:#}"))
            .ok();
        let mut saved = saved_at.as_deref().map(Saved::load).unwrap_or_default();
        saved.recent.add(&launch.deck);
        let (wake, woken) = futures::channel::mpsc::unbounded();
        let reloads = watch::watch(
            launch.watched(),
            RELOAD_POLL,
            {
                let launch = launch.clone();
                move || launch.open()
            },
            move || {
                let _ = wake.unbounded_send(());
            },
        );
        let settings = saved.settings;
        let stage = cx.new(|cx| Stage::new(deck, settings, reloads, woken, cx));
        let clock = cx.new(Clock::new);
        let console = cx.new(|cx| {
            let saving = cx.subscribe(
                &stage,
                |console: &mut Console, _, changed: &SettingsChanged, _| {
                    console.saved.settings = changed.0;
                    console.save();
                },
            );
            let monitors = outputs.monitors();
            Console {
                stage,
                clock,
                outputs,
                monitors,
                placement: Placement {
                    projector: launch.audience,
                    presenter: launch.presenter,
                    shown_on: None,
                    presenter_at: None,
                },
                checked: Vec::new(),
                saved,
                saved_at,
                presenter: None,
                presenter_on: None,
                audience: None,
                _subscriptions: vec![saving],
            }
        });
        console.update(cx, |console, _| console.save());
        cx.observe_displays({
            let console = console.clone();
            move |_, cx| console.update(cx, |console, cx| console.monitors_changed(cx))
        })
        .detach();
        cx.on_window_closed({
            let console = console.clone();
            move |cx, id| console.update(cx, |console, cx| console.window_closed(id, cx))
        })
        .detach();
        console.update(cx, |console, cx| {
            console.report_missing();
            console.tell_stage(cx);
            console.open_presenter(cx)?;
            console.place_audience(cx);
            anyhow::Ok(())
        })?;
        Ok(console)
    }

    /// Tells the stage which requested monitors are missing and where the audience is,
    /// for the presenter view.
    fn tell_stage(&self, cx: &mut Context<Self>) {
        let missing = self.placement.missing(&names_of(&self.monitors));
        let audience = self.placement.audience_monitor().map(String::from);
        self.stage
            .update(cx, |stage, cx| stage.set_monitors(missing, audience, cx));
    }

    /// Applies `action`, pressed in `window`, the app window `role`.
    pub fn act(
        &mut self,
        action: Action,
        role: stage::Window,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if action == Action::Fullscreen {
            window.toggle_fullscreen();
        }
        log::debug!("{action:?} in the {role:?} window");
        match self.stage.update(cx, |stage, cx| stage.apply(action, cx)) {
            Outcome::Quit => cx.quit(),
            Outcome::MoveAudience => {
                let names = names_of(&self.monitors);
                if self.placement.move_audience(&names).is_some() {
                    self.place_audience(cx);
                }
            }
            Outcome::Continue => {}
        }
        if matches!(action, Action::Swap | Action::Laser) {
            self.hide_pointers(cx);
        }
    }

    /// Opens `url` in the default browser, and says so in `stage`'s status bar.
    pub fn open_url(url: &str, stage: &Entity<Stage>, cx: &mut App) {
        log::info!("opening {url}");
        stage.update(cx, |stage, cx| {
            stage.show_notice(format!("opened {url}"), cx)
        });
        let mut command = xdg_open(url);
        let url = url.to_string();
        // A thread waits for it, so it leaves no zombie behind.
        let waited =
            std::thread::Builder::new()
                .name("xdg-open".into())
                .spawn(move || match command.status() {
                    Ok(status) if status.success() => {}
                    Ok(status) => log::warn!("xdg-open {url} failed: {status}"),
                    Err(err) => log::warn!("cannot run xdg-open: {err}"),
                });
        if let Err(err) = waited {
            log::warn!("cannot start xdg-open: {err}");
        }
    }

    /// Writes the preferences and recent decks, warning if it cannot.
    fn save(&self) {
        if let Some(path) = &self.saved_at
            && let Err(err) = self.saved.save(path)
        {
            log::warn!("cannot save the settings: {err:#}");
        }
    }

    /// Reads the monitors again after the compositor reported a change, and places the windows anew.
    fn monitors_changed(&mut self, cx: &mut Context<Self>) {
        match self.outputs.refresh() {
            Ok(monitors) if monitors != self.monitors => {
                let described: Vec<String> = monitors
                    .iter()
                    .map(|m| format!("{} {}x{}", m.name, m.pixels[0], m.pixels[1]))
                    .collect();
                log::info!("monitors: {}", described.join(", "));
                self.monitors = monitors;
            }
            Ok(_) => return,
            Err(err) => {
                log::warn!("cannot read the monitors: {err:#}");
                return;
            }
        }
        self.report_missing();
        self.place_presenter(cx);
        self.place_audience(cx);
        self.tell_stage(cx);
    }

    /// Logs each requested monitor that is not connected, once per monitor list.
    fn report_missing(&mut self) {
        let names = names_of(&self.monitors);
        if names == self.checked {
            return;
        }
        for line in self.placement.missing(&names) {
            log::warn!("{line}");
        }
        self.checked = names;
    }

    /// gpui's display for the monitor called `name`, matched by the hash gpui reports.
    fn display_named(name: &str, cx: &App) -> Option<Rc<dyn PlatformDisplay>> {
        let uuid = display_uuid(name);
        cx.displays()
            .into_iter()
            .find(|display| display.uuid().ok() == Some(uuid))
    }

    /// The name of the monitor behind gpui's `display`.
    fn name_of(&self, display: &dyn PlatformDisplay) -> Option<String> {
        let uuid = display.uuid().ok()?;
        self.monitors
            .iter()
            .find(|monitor| display_uuid(&monitor.name) == uuid)
            .map(|monitor| monitor.name.clone())
    }

    /// Opens the presenter window: fullscreen on its monitor if one was asked for and is there,
    /// else as a normal window.
    fn open_presenter(&mut self, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let display = self
            .placement
            .presenter
            .as_deref()
            .and_then(|name| Self::display_named(name, cx));
        let bounds = match &display {
            Some(display) => WindowBounds::Fullscreen(display.bounds()),
            None => WindowBounds::Windowed(Bounds::centered(
                None,
                size(1280.0.into(), 800.0.into()),
                cx,
            )),
        };
        self.presenter_on = display.as_ref().and(self.placement.presenter.clone());
        let options = window_options("ppm", bounds, display.as_ref());
        let console = cx.entity().downgrade();
        let (stage, clock) = (self.stage.clone(), self.clock.clone());
        let handle = cx.open_window(options, move |window, cx| {
            cx.new(|cx| {
                cx.observe_window_display(window, {
                    let console = console.clone();
                    move |_, window, cx| {
                        let display = window.display(cx);
                        let _ = console.update(cx, |console, _| {
                            console.placement.presenter_at =
                                display.and_then(|display| console.name_of(&*display));
                        });
                    }
                })
                .detach();
                Screen::new(stage::Window::Main, stage, console, clock, window, cx)
            })
        })?;
        if let Some(old) = self.presenter.replace(handle) {
            close(old, cx);
        }
        Ok(())
    }

    /// Puts the presenter fullscreen on its monitor again when that monitor comes back.
    fn place_presenter(&mut self, cx: &mut Context<Self>) {
        let Some(monitor) = self.placement.presenter.clone() else {
            return;
        };
        let connected = self.monitors.iter().any(|m| m.name == monitor);
        if !connected {
            self.presenter_on = None;
        } else if self.presenter_on.as_ref() != Some(&monitor) {
            log::info!("presenter back on {monitor}");
            if let Err(err) = self.open_presenter(cx) {
                log::warn!("cannot reopen the presenter on {monitor}: {err:#}");
            }
        }
    }

    /// Opens, moves or closes the audience window so it is where it belongs.
    /// Closing it when its monitor goes keeps it from landing on the laptop panel.
    fn place_audience(&mut self, cx: &mut Context<Self>) {
        let place = self.placement.audience_place(&names_of(&self.monitors));
        if place == self.placement.shown_on && (place.is_none() || self.audience.is_some()) {
            return;
        }
        if let Some(old) = self.audience.take() {
            close(old, cx);
            self.stage
                .update(cx, |stage, cx| stage.set_projector_open(false, cx));
            log::info!("audience closed");
        }
        self.placement.shown_on = None;
        let Some(place) = place else {
            self.tell_stage(cx);
            return;
        };
        let display = match self.placement.projector {
            Projector::Windowed => None,
            Projector::Monitor { .. } => match Self::display_named(&place, cx) {
                Some(display) => Some(display),
                None => {
                    log::warn!("gpui has no display for {place} yet");
                    return;
                }
            },
        };
        let bounds = match &display {
            Some(display) => WindowBounds::Fullscreen(display.bounds()),
            None => {
                WindowBounds::Windowed(Bounds::centered(None, size(960.0.into(), 540.0.into()), cx))
            }
        };
        let options = window_options("ppm audience", bounds, display.as_ref());
        let console = cx.entity().downgrade();
        let (stage, clock) = (self.stage.clone(), self.clock.clone());
        let opened = cx.open_window(options, move |window, cx| {
            cx.new(|cx| Screen::new(stage::Window::Projector, stage, console, clock, window, cx))
        });
        match opened {
            Ok(handle) => {
                log::info!("audience on {place}");
                self.audience = Some(handle);
                self.placement.shown_on = Some(place);
                self.tell_stage(cx);
                self.stage
                    .update(cx, |stage, cx| stage.set_projector_open(true, cx));
                self.hide_pointers(cx);
            }
            Err(err) => log::warn!("cannot open the audience window: {err:#}"),
        }
    }

    /// Hides the pointer over the audience view, and over the presenter's current slide while the
    /// laser points there. Runs once the current event is done, since the window that dispatches
    /// it cannot be updated through its handle.
    fn hide_pointers(&mut self, cx: &mut Context<Self>) {
        let windows: Vec<WindowHandle<Screen>> = self
            .presenter
            .iter()
            .chain(&self.audience)
            .copied()
            .collect();
        let stage = self.stage.clone();
        cx.defer(move |cx| {
            let aiming = stage.read(cx).laser().is_some();
            for handle in windows {
                let _ = handle.update(cx, |screen, window, cx| {
                    let hidden = aiming || screen.shows_audience(cx);
                    gpui_linux::set_pointer_hidden(&*window, hidden);
                });
            }
        });
    }

    /// Quits when the presenter window closes, and forgets an audience window the user closed.
    fn window_closed(&mut self, id: WindowId, cx: &mut Context<Self>) {
        if self
            .presenter
            .is_some_and(|handle| handle.window_id() == id)
        {
            cx.quit();
        } else if self.audience.is_some_and(|handle| handle.window_id() == id) {
            log::info!("audience window closed");
            self.audience = None;
            self.placement.shown_on = None;
            self.stage
                .update(cx, |stage, cx| stage.set_projector_open(false, cx));
            self.tell_stage(cx);
        }
    }
}

/// The options of a window titled `title`, at `bounds`, on `display` if it has one.
fn window_options(
    title: &'static str,
    bounds: WindowBounds,
    display: Option<&Rc<dyn PlatformDisplay>>,
) -> WindowOptions {
    WindowOptions {
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            ..Default::default()
        }),
        app_id: Some(String::from("ppm")),
        window_bounds: Some(bounds),
        display_id: display.map(|display| display.id()),
        // An unfocused window would draw at 30 frames per second, and the laser would stutter.
        inactive_frame_interval: None,
        ..Default::default()
    }
}

/// Closes `handle` once the current event is done. The window that dispatches an event is out
/// of the app's window list until then, so updating it through its handle fails.
fn close(handle: WindowHandle<Screen>, cx: &mut App) {
    cx.defer(move |cx| {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    });
}

/// The command that opens `url` in the default browser, without nixGL's variables.
fn xdg_open(url: &str) -> std::process::Command {
    let mut command = std::process::Command::new("xdg-open");
    command.arg(url);
    for variable in NIXGL {
        command.env_remove(variable);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_browser_does_not_inherit_nixgl() {
        let command = xdg_open("https://typst.app");
        let removed: Vec<&std::ffi::OsStr> = command
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| name)
            .collect();
        for variable in NIXGL {
            assert!(
                removed.contains(&std::ffi::OsStr::new(variable)),
                "{variable}"
            );
        }
    }

    #[test]
    fn missing_names_each_requested_monitor_that_is_not_connected() {
        let placement = Placement {
            projector: Projector::Monitor {
                requested: Some("DP-6".into()),
            },
            presenter: Some("eDP-1".into()),
            shown_on: None,
            presenter_at: None,
        };
        let names = ["HDMI-A-1".to_string(), String::new()];
        assert_eq!(
            placement.missing(&names),
            [
                "Monitor DP-6 is not connected, so there is no audience window. Connected: HDMI-A-1.",
                "Monitor eDP-1 is not connected, so the presenter stays a normal window. Connected: HDMI-A-1.",
            ]
        );
        assert!(
            placement
                .missing(&["eDP-1".into(), "DP-6".into()])
                .is_empty()
        );
    }

    #[test]
    fn alt_m_asks_for_the_next_monitor_by_name() {
        let mut placement = Placement {
            projector: Projector::Monitor { requested: None },
            presenter: None,
            shown_on: Some("DP-6".into()),
            presenter_at: Some("eDP-1".into()),
        };
        let names = ["eDP-1".to_string(), "DP-6".into(), "HDMI-A-1".into()];
        assert_eq!(placement.move_audience(&names).as_deref(), Some("HDMI-A-1"));
        assert_eq!(
            placement.audience_place(&names).as_deref(),
            Some("HDMI-A-1")
        );
    }
}
