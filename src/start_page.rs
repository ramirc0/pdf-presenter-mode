//! The start page: pick a deck, place the two windows, set the countdown, and start.

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, EventEmitter, FocusHandle,
    Focusable as _, InteractiveElement, IntoElement, KeyBinding, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled,
    Subscription, Task, Window, WindowBounds, WindowHandle, actions, anchored, deferred, div,
    point, prelude::FluentBuilder as _, px, size,
};

use crate::console::window_options;
use crate::controls::{button, tip};
use crate::deck::Deck;
use crate::field::{Field, FieldEvent};
use crate::launch::Launch;
use crate::monitors::{Monitor, names_of};
use crate::outputs::{self, Outputs};
use crate::settings::{Recent, Saved};
use crate::setup::{Setup, Spot, spots};
use crate::xdg::tilde_home;
use crate::{fonts, identify, look};

/// The width of the deck field with Open…, of the map, and of the drop-down lists.
const WIDTH: Pixels = px(560.0);

/// The height of the map.
const MAP_HEIGHT: Pixels = px(200.0);

/// The width of the labels down the left side.
const LABELS: Pixels = px(80.0);

/// The page's text size: egui's body text, enlarged by 1.4 as the egui page had it.
const TEXT: Pixels = px(17.5);

/// The key context the page's bindings apply in.
const CONTEXT: &str = "StartPage";

actions!(
    start_page,
    [
        /// Moves the keyboard focus to the next control.
        FocusNext,
        /// Moves the keyboard focus to the previous control.
        FocusPrevious,
        /// Closes the open drop-down list.
        Dismiss,
    ]
);

/// Binds the page's keys.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, Some(CONTEXT)),
        KeyBinding::new("shift-tab", FocusPrevious, Some(CONTEXT)),
        KeyBinding::new("escape", Dismiss, Some(CONTEXT)),
    ]);
}

/// The speaker started the talk. The app opens it and closes the page.
pub struct StartTalk {
    /// What to present and where.
    pub launch: Launch,
    /// The deck, opened just now.
    pub deck: Deck,
}

/// One of the page's drop-down lists.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Audience,
    Presenter,
}

/// The start page's window content.
pub struct StartPage {
    setup: Setup,
    recent: Recent,
    monitors: Vec<Monitor>,
    /// The monitor the page is on, once the compositor says.
    here: Option<String>,
    /// The page's own focus, which a click on its background takes, so a field there loses it.
    focus: FocusHandle,
    path: Entity<Field>,
    minutes: Entity<Field>,
    ends_at: Entity<Field>,
    /// The drop-down list that is open, if one is.
    menu: Option<Menu>,
    /// The file chooser, while it is open.
    chooser: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StartTalk> for StartPage {}

impl StartPage {
    /// Opens the start page in a window of its own, with `setup`'s choices.
    /// It follows the monitors as they come and go.
    ///
    /// # Errors
    ///
    /// Fails if ppm cannot reach the compositor, or cannot open the window.
    pub fn open(setup: Setup, cx: &mut App) -> anyhow::Result<WindowHandle<Self>> {
        crate::field::bind_keys(cx);
        bind_keys(cx);
        let mut outputs = Outputs::connect()?;
        let recent = Saved::path()
            .map(|path| Saved::load(&path).recent)
            .unwrap_or_default();
        let monitors = outputs.monitors();
        let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
        let options = window_options("ppm", WindowBounds::Windowed(bounds), None);
        let handle = cx.open_window(options, |window, cx| {
            cx.new(|cx| {
                let mut page = Self::new(setup, recent, monitors, window, cx);
                let moved = cx.observe_window_display(window, |page: &mut Self, window, cx| {
                    page.locate(window, cx);
                });
                page._subscriptions.push(moved);
                page
            })
        })?;
        let displays = cx.observe_displays(move |_, cx| match outputs.refresh() {
            Ok(monitors) => {
                let _ = handle.update(cx, |page, window, cx| {
                    page.monitors = monitors;
                    page.locate(window, cx);
                });
            }
            Err(err) => log::warn!("cannot read the monitors: {err:#}"),
        });
        // With one monitor gpui knows the window's display from the start, and reports no change.
        handle.update(cx, |page, window, cx| {
            page._subscriptions.push(displays);
            page.locate(window, cx);
        })?;
        Ok(handle)
    }

    /// The page in `window` with `setup`'s choices, the `recent` decks and the connected `monitors`.
    /// The deck field has the keyboard focus.
    fn new(
        setup: Setup,
        recent: Recent,
        monitors: Vec<Monitor>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = "the PDF to present, such as ~/talks/talk.pdf";
        let path = cx.new(|cx| Field::new(setup.path(), hint, window, cx));
        let minutes = cx.new(|cx| Field::new(setup.minutes(), "", window, cx));
        let ends_at = cx.new(|cx| Field::new(setup.ends_at(), "HH:MM", window, cx));
        window.focus(&path.focus_handle(cx), cx);
        let subscriptions = vec![
            cx.subscribe(&path, |page: &mut Self, field, event, cx| {
                match event {
                    FieldEvent::Edited => page.setup.type_path(field.read(cx).text().to_owned()),
                    FieldEvent::Left => {
                        page.setup.open_typed();
                        page.fill_fields(cx);
                    }
                    FieldEvent::Submitted => page.start(cx),
                }
                cx.notify();
            }),
            cx.subscribe(&minutes, |page: &mut Self, field, event, cx| {
                if let FieldEvent::Edited = event {
                    page.setup.type_minutes(field.read(cx).text().to_owned());
                }
                page.timer_event(event, cx);
            }),
            cx.subscribe(&ends_at, |page: &mut Self, field, event, cx| {
                if let FieldEvent::Edited = event {
                    page.setup.type_end_time(field.read(cx).text().to_owned());
                }
                page.timer_event(event, cx);
            }),
        ];
        Self {
            setup,
            recent,
            monitors,
            here: None,
            focus: cx.focus_handle(),
            path,
            minutes,
            ends_at,
            menu: None,
            chooser: None,
            _subscriptions: subscriptions,
        }
    }

    /// Learns which monitor `window` is on.
    fn locate(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.here = window
            .display(cx)
            .and_then(|display| outputs::name_of(&*display, &self.monitors));
        cx.notify();
    }

    /// Enter in a timer field starts the talk, and any change shows.
    fn timer_event(&mut self, event: &FieldEvent, cx: &mut Context<Self>) {
        if let FieldEvent::Submitted = event {
            self.start(cx);
        }
        cx.notify();
    }

    /// Shows the setup's path and timer in the fields, which change as decks open.
    fn fill_fields(&self, cx: &mut Context<Self>) {
        let setup = &self.setup;
        self.path
            .update(cx, |field, cx| field.fill(setup.path(), cx));
        self.minutes
            .update(cx, |field, cx| field.fill(setup.minutes(), cx));
        self.ends_at
            .update(cx, |field, cx| field.fill(setup.ends_at(), cx));
    }

    /// Opens the deck at `path`, picked from the recent decks or the file chooser.
    fn choose_deck(&mut self, path: &std::path::Path, cx: &mut Context<Self>) {
        self.setup.choose_deck(path);
        self.fill_fields(cx);
        cx.notify();
    }

    /// Starts the talk, once the deck at the typed path opens and the timer fields make sense.
    fn start(&mut self, cx: &mut Context<Self>) {
        self.setup.open_typed();
        self.fill_fields(cx);
        if let Some((launch, deck)) = self.setup.launch(self.here.as_deref()) {
            cx.emit(StartTalk { launch, deck });
        }
        cx.notify();
    }

    /// Opens the desktop's file chooser in the background, so the page keeps drawing.
    fn pick_file(&mut self, cx: &mut Context<Self>) {
        let folder = self.setup.folder();
        let picked = cx.background_spawn(async move {
            let mut dialog = rfd::FileDialog::new()
                .set_title("Open a deck")
                .add_filter("PDF", &["pdf"]);
            if let Some(folder) = folder {
                dialog = dialog.set_directory(folder);
            }
            dialog.pick_file()
        });
        self.chooser = Some(cx.spawn(async move |page, cx| {
            let picked = picked.await;
            let _ = page.update(cx, |page, cx| {
                page.chooser = None;
                match picked {
                    Some(path) => page.choose_deck(&path, cx),
                    None => cx.notify(),
                }
            });
        }));
        cx.notify();
    }

    /// Sends the audience to `spot`, from the map or its list.
    fn choose_audience(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let names = names_of(&self.monitors);
        self.setup
            .choose_audience(spot, &names, self.here.as_deref());
        self.menu = None;
        cx.notify();
    }

    /// Sends the presenter to `spot`, from its list.
    fn choose_presenter(&mut self, spot: Spot, cx: &mut Context<Self>) {
        let names = names_of(&self.monitors);
        self.setup
            .choose_presenter(spot, &names, self.here.as_deref());
        self.menu = None;
        cx.notify();
    }

    /// Sends the window that `menu` places to `spot`.
    fn choose(&mut self, menu: Menu, spot: Spot, cx: &mut Context<Self>) {
        match menu {
            Menu::Audience => self.choose_audience(spot, cx),
            Menu::Presenter => self.choose_presenter(spot, cx),
        }
    }

    /// The deck field, Open…, and what the opened deck holds or why it did not open.
    fn deck(&self, cx: &mut Context<Self>) -> Div {
        let open = button(
            "open",
            self.chooser.is_none(),
            cx.listener(|page, _, _, cx| page.pick_file(cx)),
        )
        .min_w(px(88.0))
        .child("Open…");
        let mut remarks: Vec<AnyElement> = Vec::new();
        match self.setup.opened() {
            Some(Ok(deck)) => {
                remarks.push(
                    div()
                        .text_color(look::weak())
                        .child(format!(
                            "{} slides · notes on {}",
                            deck.pages.len(),
                            deck.noted()
                        ))
                        .into_any_element(),
                );
                if let Some(why) = &deck.ignored_notes {
                    remarks.push(
                        div()
                            .debug_selector(|| String::from("ignored notes"))
                            .text_color(look::error())
                            .child(format!("Notes ignored: {why}"))
                            .into_any_element(),
                    );
                }
            }
            Some(Err(why)) => remarks.push(
                div()
                    .text_color(look::error())
                    .child(why.to_owned())
                    .into_any_element(),
            ),
            None => {}
        }
        div()
            .w(WIDTH)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(12.0))
                    .child(div().flex_1().child(self.path.clone()))
                    .child(open),
            )
            .children(remarks)
    }

    /// The recent decks by name, which a click opens, and their folders.
    fn recent_decks(&self, cx: &mut Context<Self>) -> Div {
        // Two columns, each as wide as its widest line. Every line is one line high, so rows align.
        let column = || div().flex().flex_col().gap(px(4.0)).whitespace_nowrap();
        let (mut names, mut folders) = (column(), column());
        for (index, deck) in self.recent.decks().iter().enumerate() {
            let name = deck.file_name().unwrap_or_default().to_string_lossy();
            let folder = tilde_home(deck.parent().unwrap_or(deck));
            let deck = deck.clone();
            names = names.child(
                div()
                    .id(("recent", index))
                    .tab_index(0)
                    .text_color(look::link())
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .focus_visible(|style| style.underline())
                    .child(SharedString::from(name.into_owned()))
                    .on_click(cx.listener(move |page, _, _, cx| page.choose_deck(&deck, cx))),
            );
            folders = folders.child(div().text_color(look::weak()).child(folder));
        }
        div()
            .flex()
            .flex_row()
            .gap(px(16.0))
            .child(names)
            .child(folders)
    }

    /// The map of the monitors, and Identify.
    fn screens(
        &self,
        audience: Option<&str>,
        presenter: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let identify = button(
            "identify",
            self.here.is_some(),
            cx.listener(|page, _, _, cx| {
                identify::identify(&page.monitors, page.here.as_deref(), cx);
            }),
        )
        .w(px(120.0))
        .tooltip(tip("Show each monitor's name on it for 3 seconds"))
        .child("Identify");
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(look::weak())
                    .child("Click a screen to put the audience there."),
            )
            .child(self.map(audience, presenter, cx))
            .child(identify)
    }

    /// The monitors as the compositor arranges them, with the role of each.
    /// A click sends the audience to a monitor.
    fn map(&self, audience: Option<&str>, presenter: Option<&str>, cx: &mut Context<Self>) -> Div {
        let map = div().relative().w(WIDTH).h(MAP_HEIGHT);
        let mut named: Vec<&Monitor> = self
            .monitors
            .iter()
            .filter(|monitor| !monitor.name.is_empty())
            .collect();
        // Tab goes through the tiles in the order they draw, so they draw left to right.
        named.sort_by(|a, b| f32::from(a.area.origin.x).total_cmp(&f32::from(b.area.origin.x)));
        let Some(all) = named
            .iter()
            .map(|monitor| monitor.area)
            .reduce(|a, b| a.union(&b))
        else {
            return map;
        };
        let scale = (WIDTH / all.size.width).min(MAP_HEIGHT / all.size.height);
        let tiles = named.into_iter().map(|monitor| {
            let tile = Bounds::new(
                point(px(0.0), px(0.0)) + (monitor.area.origin - all.origin) * scale,
                size(
                    monitor.area.size.width * scale,
                    monitor.area.size.height * scale,
                ),
            )
            .dilate(px(-2.0));
            let name = monitor.name.clone();
            let role = if audience == Some(name.as_str()) {
                "AUDIENCE"
            } else if presenter == Some(name.as_str()) {
                "PRESENTER"
            } else {
                ""
            };
            let [width, height] = monitor.pixels;
            div()
                .id(SharedString::from(format!("screen {name}")))
                .debug_selector({
                    let name = name.clone();
                    move || format!("screen {name}")
                })
                .tab_index(0)
                .absolute()
                .left(tile.origin.x)
                .top(tile.origin.y)
                .w(tile.size.width)
                .h(tile.size.height)
                .px(px(8.0))
                .py(px(6.0))
                .flex()
                .flex_col()
                .bg(look::control())
                .border_1()
                .border_color(look::control())
                .hover(|style| style.bg(look::hovered()).border_color(look::hovered_edge()))
                .focus_visible(|style| style.border_color(look::focus()))
                .text_color(look::control_text())
                .child(name.clone())
                .child(format!("{width}×{height}"))
                .child(div().flex_1())
                .child(
                    div()
                        .flex()
                        .justify_center()
                        .text_color(look::strong())
                        .child(role),
                )
                .on_click(cx.listener(move |page, _, _, cx| {
                    page.choose_audience(Spot::Monitor(name.clone()), cx);
                }))
        });
        map.children(tiles)
    }

    /// The drop-down list `menu`, which shows `shown`, and when open, the `choices` by their
    /// labels, with `chosen` marked.
    fn drop_down(
        &self,
        menu: Menu,
        shown: String,
        choices: Vec<(Spot, String)>,
        chosen: &Spot,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = match menu {
            Menu::Audience => "audience",
            Menu::Presenter => "presenter",
        };
        let order: Vec<Spot> = choices.iter().map(|(spot, _)| spot.clone()).collect();
        let now = order.iter().position(|spot| spot == chosen).unwrap_or(0);
        let opener = button(
            id,
            true,
            cx.listener(move |page, _, _, cx| {
                page.menu = Some(menu);
                cx.notify();
            }),
        )
        // Up and Down pick the choice before or after, as in a native list.
        .on_key_down(cx.listener(move |page, event: &KeyDownEvent, _, cx| {
            let next = match event.keystroke.key.as_str() {
                "up" => now.saturating_sub(1),
                "down" => (now + 1).min(order.len() - 1),
                _ => return,
            };
            cx.stop_propagation();
            page.choose(menu, order[next].clone(), cx);
        }))
        .debug_selector(move || format!("{id} list"))
        .w_full()
        .justify_between()
        .child(shown)
        .child("▼");
        let items = choices
            .into_iter()
            .enumerate()
            .map(|(index, (spot, label))| {
                let marked = spot == *chosen;
                div()
                    .id((id, index))
                    .debug_selector({
                        let label = label.clone();
                        move || format!("{id}: {label}")
                    })
                    .tab_index(0)
                    .px(px(8.0))
                    .text_color(look::control_text())
                    .when(marked, |item| {
                        item.bg(look::selection()).text_color(look::strong())
                    })
                    .hover(|style| style.bg(look::hovered()).text_color(look::strong()))
                    .focus_visible(|style| style.bg(look::hovered()))
                    .child(label)
                    .on_click(cx.listener(move |page, _, _, cx| {
                        page.choose(menu, spot.clone(), cx);
                    }))
            });
        // The list hides the page behind it from the mouse, which closes the list on a press.
        let list = div()
            .occlude()
            .w(WIDTH)
            .py(px(2.0))
            .bg(look::panel())
            .border_1()
            .border_color(look::seam())
            .children(items);
        div()
            .w(WIDTH)
            .flex()
            .flex_col()
            .child(opener)
            // The list hangs from a box below the button: an anchored element starts at its parent.
            .when(self.menu == Some(menu), |drop_down| {
                drop_down.child(div().child(deferred(anchored().child(list)).with_priority(1)))
            })
    }

    /// The countdown's minutes and end time, and what is wrong with them.
    fn timer(&self) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(48.0)).child(self.minutes.clone()))
            .child("min, or ends at")
            .child(div().w(px(80.0)).child(self.ends_at.clone()))
            .children(
                self.setup
                    .goal()
                    .err()
                    .map(|why| div().text_color(look::error()).child(why)),
            )
    }
}

/// A row of the page: `label` on the left, `content` beside it.
fn row(label: &'static str, content: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(24.0))
        .child(div().w(LABELS).flex_none().child(label))
        .child(content)
}

impl Render for StartPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let names = names_of(&self.monitors);
        let here = self.here.clone();
        let presenter = self.setup.presenter_on(here.as_deref());
        let audience = self.setup.audience_on(&names, presenter.as_deref());
        let audience_choices = spots(&names, None)
            .into_iter()
            .map(|spot| {
                let label = spot.audience_label(&names, presenter.as_deref());
                (spot, label)
            })
            .collect();
        let presenter_choices = spots(&names, here.as_deref())
            .into_iter()
            .map(|spot| {
                let label = spot.presenter_label(here.as_deref());
                (spot, label)
            })
            .collect();
        let audience_list = self.drop_down(
            Menu::Audience,
            self.setup
                .audience()
                .audience_label(&names, presenter.as_deref()),
            audience_choices,
            self.setup.audience(),
            cx,
        );
        let presenter_list = self.drop_down(
            Menu::Presenter,
            self.setup.presenter().presenter_label(here.as_deref()),
            presenter_choices,
            self.setup.presenter(),
            cx,
        );
        let start = button(
            "start",
            self.setup.ready(),
            cx.listener(|page, _, _, cx| page.start(cx)),
        )
        .min_w(px(160.0))
        .child("Start (Enter)");
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, _: &FocusNext, window, cx| window.focus_next(cx)))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, cx| window.focus_prev(cx)))
            .on_action(cx.listener(|page, _: &Dismiss, _, cx| {
                page.menu = None;
                cx.notify();
            }))
            .relative()
            .size_full()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .bg(look::panel())
            .font_family(fonts::FAMILY)
            .text_size(TEXT)
            .line_height(TEXT * look::LINE_HEIGHT)
            .text_color(look::text())
            .child(row("Deck", self.deck(cx)))
            .when(!self.recent.decks().is_empty(), |page| {
                page.child(row("Recent", self.recent_decks(cx)))
            })
            .child(row(
                "Screens",
                self.screens(audience.as_deref(), presenter.as_deref(), cx),
            ))
            .child(row("Audience", audience_list))
            .child(row("Presenter", presenter_list))
            .child(row("Timer", self.timer()))
            .child(row("", start))
            // While a list is open, a click anywhere else only closes it.
            .when(self.menu.is_some(), |page| {
                page.child(
                    div()
                        .id("outside the list")
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|page, _, _, cx| {
                                page.menu = None;
                                cx.notify();
                            }),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::field;
    use crate::launch::Projector;
    use crate::timer::Countdown;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join(name)
    }

    /// A laptop panel with an external monitor to its right.
    fn desk() -> Vec<Monitor> {
        let monitor = |name: &str, x: f32, width: f32, height: f32| Monitor {
            name: name.into(),
            pixels: [width as u32, height as u32],
            area: Bounds::new(point(px(x), px(0.0)), size(px(width), px(height))),
        };
        vec![
            monitor("eDP-1", 0.0, 1920.0, 1200.0),
            monitor("DP-6", 1920.0, 3072.0, 1728.0),
        ]
    }

    /// The page on `setup` in a window on eDP-1, drawn once, and the talks it starts.
    fn page(
        setup: Setup,
        cx: &mut TestAppContext,
    ) -> (
        Entity<StartPage>,
        VisualTestContext,
        Rc<RefCell<Vec<Launch>>>,
    ) {
        cx.update(|cx| {
            field::bind_keys(cx);
            bind_keys(cx);
        });
        let (page, cx) = cx.add_window_view(|window, cx| {
            let mut page = StartPage::new(setup, Recent::default(), desk(), window, cx);
            page.here = Some("eDP-1".into());
            page
        });
        let started = Rc::new(RefCell::new(Vec::new()));
        cx.update(|_, cx| {
            let started = started.clone();
            cx.subscribe(&page, move |_, StartTalk { launch, .. }: &StartTalk, _| {
                started.borrow_mut().push(launch.clone());
            })
            .detach();
        });
        cx.simulate_resize(size(px(1600.0), px(1000.0)));
        cx.run_until_parked();
        (page, cx.clone(), started)
    }

    /// Clicks the middle of the monitor called `name` on the map.
    fn click_screen(name: &'static str, cx: &mut VisualTestContext) {
        let tile = cx.debug_bounds(name).expect("the map shows the monitor");
        cx.simulate_click(tile.center(), Modifiers::default());
    }

    #[gpui::test]
    fn enter_reopens_a_deck_that_did_not_open(cx: &mut TestAppContext) {
        let launch = Launch {
            deck: fixture("basic.pdf"),
            notes: None,
            audience: Projector::Windowed,
            presenter: None,
            countdown: Countdown::FromNotes,
        };
        let (_, mut cx, started) = page(Setup::retry(&launch, "it was half written".into()), cx);
        cx.simulate_keystrokes("enter");
        let started = started.borrow();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].deck, fixture("basic.pdf"));
    }

    #[gpui::test]
    fn typing_a_path_and_enter_start_the_talk_here(cx: &mut TestAppContext) {
        let (_, mut cx, started) = page(Setup::default(), cx);
        cx.simulate_input(fixture("basic.pdf").to_str().unwrap());
        cx.simulate_keystrokes("enter");
        let started = started.borrow();
        assert_eq!(started.len(), 1);
        assert_eq!(started[0].presenter.as_deref(), Some("eDP-1"));
    }

    #[gpui::test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "gpui records debug selectors only with debug assertions"
    )]
    fn the_check_names_ignored_notes(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("ppm-page-ignored-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let deck = dir.join("talk.pdf");
        std::fs::copy(fixture("basic.pdf"), &deck).unwrap();
        std::fs::write(dir.join("talk.pdfpc"), "{broken").unwrap();
        let mut setup = Setup::default();
        setup.choose_deck(&deck);
        let (_, mut cx, _) = page(setup, cx);
        assert!(cx.debug_bounds("ignored notes").is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[gpui::test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "gpui records debug selectors only with debug assertions"
    )]
    fn a_click_on_a_screen_sends_the_audience_there(cx: &mut TestAppContext) {
        let mut setup = Setup::default();
        setup.choose_presenter(Spot::Window, &[], None);
        let (page, mut cx, _) = page(setup, cx);
        click_screen("screen eDP-1", &mut cx);
        page.read_with(&cx, |page, _| {
            assert_eq!(*page.setup.audience(), Spot::Monitor("eDP-1".into()));
        });
    }

    #[gpui::test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "gpui records debug selectors only with debug assertions"
    )]
    fn sending_the_audience_to_the_presenter_swaps_them(cx: &mut TestAppContext) {
        let (page, mut cx, _) = page(Setup::default(), cx);
        click_screen("screen eDP-1", &mut cx);
        page.read_with(&cx, |page, _| {
            assert_eq!(*page.setup.audience(), Spot::Monitor("eDP-1".into()));
            assert_eq!(*page.setup.presenter(), Spot::Monitor("DP-6".into()));
        });
    }

    #[gpui::test]
    fn down_on_a_list_picks_the_next_choice(cx: &mut TestAppContext) {
        let (page, mut cx, _) = page(Setup::default(), cx);
        // From the deck field: Open…, the two screens, Identify, the audience list, the presenter list.
        cx.simulate_keystrokes("tab tab tab tab tab tab down");
        page.read_with(&cx, |page, _| {
            assert_eq!(*page.setup.presenter(), Spot::Monitor("DP-6".into()));
            assert_eq!(*page.setup.audience(), Spot::Monitor("eDP-1".into()));
        });
    }

    #[gpui::test]
    #[cfg_attr(
        not(debug_assertions),
        ignore = "gpui records debug selectors only with debug assertions"
    )]
    fn a_choice_in_a_list_sends_the_presenter_there(cx: &mut TestAppContext) {
        let (page, mut cx, _) = page(Setup::default(), cx);
        let opener = cx.debug_bounds("presenter list").unwrap();
        cx.simulate_click(opener.center(), Modifiers::default());
        let window = cx.debug_bounds("presenter: A window").unwrap();
        cx.simulate_click(window.center(), Modifiers::default());
        page.read_with(&cx, |page, _| {
            assert_eq!(*page.setup.presenter(), Spot::Window);
            assert!(page.menu.is_none());
        });
    }
}
