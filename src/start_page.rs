//! The start page, built from gpui-kit's widgets: pick a deck, place the two windows, set the
//! countdown, and start.

use gpui::{
    App, AppContext as _, Bounds, Context, Div, Entity, EventEmitter, FocusHandle,
    InteractiveElement, IntoElement, ParentElement, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled, Subscription, Task, Window, WindowBounds,
    WindowHandle, div, point, prelude::FluentBuilder as _, px, size,
};
use gpui_component::button::Button;
use gpui_component::input::{Input, InputEvent, InputState};
use gpui_component::searchable_list::SearchableListItem;
use gpui_component::select::{Select, SelectEvent, SelectState};
use gpui_component::{ActiveTheme as _, Disableable as _, Root};

use crate::console::window_options;
use crate::deck::Deck;
use crate::launch::Launch;
use crate::monitors::{Monitor, names_of};
use crate::outputs::{self, Outputs};
use crate::settings::{Recent, Saved};
use crate::setup::{Setup, Spot, spots};
use crate::xdg::tilde_home;
use crate::{identify, look};

/// The width of the deck field with Open…, of the map, and of the lists.
const WIDTH: Pixels = px(560.0);

/// The height of the map.
const MAP_HEIGHT: Pixels = px(200.0);

/// The width of the labels down the left side.
const LABELS: Pixels = px(80.0);

/// The speaker started the talk. The app opens it and closes the page.
pub struct StartTalk {
    /// What to present and where.
    pub launch: Launch,
    /// The deck, opened just now.
    pub deck: Deck,
}

/// A choice in one of the page's lists: where a window goes, and how that reads now.
#[derive(Clone)]
struct Choice {
    spot: Spot,
    label: SharedString,
}

impl SearchableListItem for Choice {
    type Value = Spot;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &Spot {
        &self.spot
    }
}

/// One of the page's two lists, of where a window goes.
type List = Entity<SelectState<Vec<Choice>>>;

/// A list's report that the speaker picked a choice.
type Chosen = SelectEvent<Vec<Choice>>;

/// The start page's window content.
pub struct StartPage {
    setup: Setup,
    recent: Recent,
    monitors: Vec<Monitor>,
    /// The monitor the page is on, once the compositor says.
    here: Option<String>,
    /// The page's own focus, which a click on its background takes, so a field there loses it.
    focus: FocusHandle,
    path: Entity<InputState>,
    minutes: Entity<InputState>,
    ends_at: Entity<InputState>,
    audience: List,
    presenter: List,
    /// The file chooser, while it is open.
    chooser: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<StartTalk> for StartPage {}

impl StartPage {
    /// Opens the start page in a window of its own, with `setup`'s choices, and returns the
    /// window and the page. It follows the monitors as they come and go.
    ///
    /// # Errors
    ///
    /// Fails if ppm cannot reach the compositor, or cannot open the window.
    pub fn open(
        setup: Setup,
        cx: &mut App,
    ) -> anyhow::Result<(WindowHandle<Root>, Entity<StartPage>)> {
        let mut outputs = Outputs::connect()?;
        let recent = Saved::path()
            .map(|path| Saved::load(&path).recent)
            .unwrap_or_default();
        let monitors = outputs.monitors();
        let bounds = Bounds::centered(None, size(px(1280.0), px(800.0)), cx);
        let options = window_options("ppm", WindowBounds::Windowed(bounds), None);
        let mut opened = None;
        let handle = cx.open_window(options, |window, cx| {
            let page = cx.new(|cx| {
                let mut page = Self::new(setup, recent, monitors, window, cx);
                let moved = cx.observe_window_display(window, |page: &mut Self, window, cx| {
                    page.locate(window, cx);
                });
                page._subscriptions.push(moved);
                page
            });
            opened = Some(page.clone());
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        let page = opened.expect("open_window builds the page");
        let displays = cx.observe_displays({
            let page = page.clone();
            move |_, cx| match outputs.refresh() {
                Ok(monitors) => {
                    let _ = handle.update(cx, |_, window, cx| {
                        page.update(cx, |page, cx| {
                            page.monitors = monitors;
                            page.locate(window, cx);
                        });
                    });
                }
                Err(err) => log::warn!("cannot read the monitors: {err:#}"),
            }
        });
        // With one monitor gpui knows the window's display from the start, and reports no change.
        handle.update(cx, |_, window, cx| {
            page.update(cx, |page, cx| {
                page._subscriptions.push(displays);
                page.locate(window, cx);
            });
        })?;
        Ok((handle, page))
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
        let field =
            |text: &str, hint: &'static str, window: &mut Window, cx: &mut Context<Self>| {
                let text = SharedString::from(text.to_owned());
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(hint)
                        .default_value(text)
                })
            };
        let path = field(
            setup.path(),
            "the PDF to present, such as ~/talks/talk.pdf",
            window,
            cx,
        );
        let minutes = field(setup.minutes(), "", window, cx);
        let ends_at = field(setup.ends_at(), "HH:MM", window, cx);
        let audience = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        let presenter = cx.new(|cx| SelectState::new(Vec::new(), None, window, cx));
        path.update(cx, |input, cx| input.focus(window, cx));
        let subscriptions = vec![
            cx.subscribe_in(&path, window, |page, input, event, window, cx| {
                match event {
                    InputEvent::Change => page.setup.type_path(input.read(cx).value().into()),
                    InputEvent::Blur => {
                        page.setup.open_typed();
                        page.fill_fields(window, cx);
                    }
                    InputEvent::PressEnter { .. } => page.start(window, cx),
                    InputEvent::Focus => {}
                }
                cx.notify();
            }),
            cx.subscribe_in(&minutes, window, |page, input, event, window, cx| {
                if let InputEvent::Change = event {
                    page.setup.type_minutes(input.read(cx).value().into());
                }
                page.timer_event(event, window, cx);
            }),
            cx.subscribe_in(&ends_at, window, |page, input, event, window, cx| {
                if let InputEvent::Change = event {
                    page.setup.type_end_time(input.read(cx).value().into());
                }
                page.timer_event(event, window, cx);
            }),
            cx.subscribe_in(&audience, window, |page, _, event: &Chosen, window, cx| {
                let SelectEvent::Confirm(Some(spot)) = event else {
                    return;
                };
                let names = names_of(&page.monitors);
                page.setup
                    .choose_audience(spot.clone(), &names, page.here.as_deref());
                page.refresh_lists(window, cx);
            }),
            cx.subscribe_in(&presenter, window, |page, _, event: &Chosen, window, cx| {
                let SelectEvent::Confirm(Some(spot)) = event else {
                    return;
                };
                let names = names_of(&page.monitors);
                page.setup
                    .choose_presenter(spot.clone(), &names, page.here.as_deref());
                page.refresh_lists(window, cx);
            }),
        ];
        let mut page = Self {
            setup,
            recent,
            monitors,
            here: None,
            focus: cx.focus_handle(),
            path,
            minutes,
            ends_at,
            audience,
            presenter,
            chooser: None,
            _subscriptions: subscriptions,
        };
        page.refresh_lists(window, cx);
        page
    }

    /// Learns which monitor `window` is on.
    fn locate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.here = window
            .display(cx)
            .and_then(|display| outputs::name_of(&*display, &self.monitors));
        self.refresh_lists(window, cx);
    }

    /// Fills both lists with the choices the monitors give now, each marking the setup's.
    fn refresh_lists(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = names_of(&self.monitors);
        let here = self.here.as_deref();
        let presenter = self.setup.presenter_on(here);
        let audience_choices: Vec<Choice> = spots(&names, None)
            .into_iter()
            .map(|spot| Choice {
                label: spot.audience_label(&names, presenter.as_deref()).into(),
                spot,
            })
            .collect();
        let presenter_choices: Vec<Choice> = spots(&names, here)
            .into_iter()
            .map(|spot| Choice {
                label: spot.presenter_label(here).into(),
                spot,
            })
            .collect();
        for (list, choices, chosen) in [
            (&self.audience, audience_choices, self.setup.audience()),
            (&self.presenter, presenter_choices, self.setup.presenter()),
        ] {
            list.update(cx, |list, cx| {
                list.set_items(choices, window, cx);
                list.set_selected_value(chosen, window, cx);
            });
        }
        cx.notify();
    }

    /// Enter in a timer field starts the talk, and any change shows.
    fn timer_event(&mut self, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        if let InputEvent::PressEnter { .. } = event {
            self.start(window, cx);
        }
        cx.notify();
    }

    /// Shows the setup's path and timer in the fields, which change as decks open.
    /// Filling a field sends no change, so the speaker has not typed in it.
    fn fill_fields(&self, window: &mut Window, cx: &mut Context<Self>) {
        for (field, text) in [
            (&self.path, self.setup.path()),
            (&self.minutes, self.setup.minutes()),
            (&self.ends_at, self.setup.ends_at()),
        ] {
            field.update(cx, |field, cx| {
                if field.value() != text {
                    field.set_value(SharedString::from(text.to_owned()), window, cx);
                }
            });
        }
    }

    /// Opens the deck at `path`, picked from the recent decks or the file chooser.
    fn choose_deck(&mut self, path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>) {
        self.setup.choose_deck(path);
        self.fill_fields(window, cx);
        cx.notify();
    }

    /// Starts the talk, once the deck at the typed path opens and the timer fields make sense.
    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.setup.open_typed();
        self.fill_fields(window, cx);
        if let Some((launch, deck)) = self.setup.launch(self.here.as_deref()) {
            cx.emit(StartTalk { launch, deck });
        }
        cx.notify();
    }

    /// Opens the desktop's file chooser in the background, so the page keeps drawing.
    fn pick_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        self.chooser = Some(cx.spawn_in(window, async move |page, cx| {
            let picked = picked.await;
            let _ = page.update_in(cx, |page, window, cx| {
                page.chooser = None;
                match picked {
                    Some(path) => page.choose_deck(&path, window, cx),
                    None => cx.notify(),
                }
            });
        }));
        cx.notify();
    }

    /// The deck field, Open…, and what the opened deck holds or why it did not open.
    fn deck(&self, cx: &mut Context<Self>) -> Div {
        let open = Button::new("open")
            .label("Open…")
            .disabled(self.chooser.is_some())
            .on_click(cx.listener(|page, _, window, cx| page.pick_file(window, cx)));
        let weak = cx.theme().muted_foreground;
        let remarks = match self.setup.opened() {
            Some(Ok(deck)) => {
                let counts = div().text_color(weak).child(format!(
                    "{} slides · notes on {}",
                    deck.pages.len(),
                    deck.noted()
                ));
                let ignored = deck.ignored_notes.as_ref().map(|why| {
                    div()
                        .debug_selector(|| String::from("ignored notes"))
                        .text_color(look::error())
                        .child(format!("Notes ignored: {why}"))
                });
                vec![counts].into_iter().chain(ignored).collect()
            }
            Some(Err(why)) => vec![div().text_color(look::error()).child(why.to_owned())],
            None => Vec::new(),
        };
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
                    .child(div().flex_1().child(Input::new(&self.path)))
                    .child(open),
            )
            .children(remarks)
    }

    /// The recent decks by name, which a click opens, and their folders.
    fn recent_decks(&self, cx: &mut Context<Self>) -> Div {
        // Two columns, each as wide as its widest line. Every line is one line high, so rows align.
        let column = || div().flex().flex_col().gap(px(4.0)).whitespace_nowrap();
        let (mut names, mut folders) = (column(), column());
        let (link, weak) = (cx.theme().link, cx.theme().muted_foreground);
        for (index, deck) in self.recent.decks().iter().enumerate() {
            let name = deck.file_name().unwrap_or_default().to_string_lossy();
            let folder = tilde_home(deck.parent().unwrap_or(deck));
            let deck = deck.clone();
            names = names.child(
                div()
                    .id(("recent", index))
                    .tab_index(0)
                    .text_color(link)
                    .cursor_pointer()
                    .hover(|style| style.underline())
                    .focus_visible(|style| style.underline())
                    .child(SharedString::from(name.into_owned()))
                    .on_click(cx.listener(move |page, _, window, cx| {
                        page.choose_deck(&deck, window, cx);
                    })),
            );
            folders = folders.child(div().text_color(weak).child(folder));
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
        let identify = Button::new("identify")
            .label("Identify")
            .tooltip("Show each monitor's name on it for 3 seconds")
            .disabled(self.here.is_none())
            .on_click(cx.listener(|page, _, _, cx| {
                identify::identify(&page.monitors, page.here.as_deref(), cx);
            }));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child("Click a screen to put the audience there."),
            )
            .child(self.map(audience, presenter, cx))
            .child(identify)
    }

    /// The monitors as the compositor arranges them, with the role of each.
    /// A click sends the audience to a monitor. gpui-kit has no such widget, so it is plain gpui.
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
        let theme = cx.theme();
        let (tile_color, hovered, edge, focus) = (
            theme.secondary,
            theme.secondary_hover,
            theme.border,
            theme.ring,
        );
        let (text, strong) = (theme.secondary_foreground, theme.foreground);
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
                .bg(tile_color)
                .border_1()
                .border_color(tile_color)
                .hover(|style| style.bg(hovered).border_color(edge))
                .focus_visible(|style| style.border_color(focus))
                .text_color(text)
                .child(name.clone())
                .child(format!("{width}×{height}"))
                .child(div().flex_1())
                .child(div().flex().justify_center().text_color(strong).child(role))
                .on_click(cx.listener(move |page, _, window, cx| {
                    let names = names_of(&page.monitors);
                    page.setup.choose_audience(
                        Spot::Monitor(name.clone()),
                        &names,
                        page.here.as_deref(),
                    );
                    page.refresh_lists(window, cx);
                }))
        });
        map.children(tiles)
    }

    /// The countdown's minutes and end time, and what is wrong with them.
    fn timer(&self) -> Div {
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(div().w(px(56.0)).child(Input::new(&self.minutes)))
            .child("min, or ends at")
            .child(div().w(px(88.0)).child(Input::new(&self.ends_at)))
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
        let presenter = self.setup.presenter_on(self.here.as_deref());
        let audience = self.setup.audience_on(&names, presenter.as_deref());
        let start = Button::new("start")
            .label("Start (Enter)")
            .disabled(!self.setup.ready())
            .on_click(cx.listener(|page, _, window, cx| page.start(window, cx)));
        div()
            .track_focus(&self.focus)
            .size_full()
            .p(px(24.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(row("Deck", self.deck(cx)))
            .when(!self.recent.decks().is_empty(), |page| {
                page.child(row("Recent", self.recent_decks(cx)))
            })
            .child(row(
                "Screens",
                self.screens(audience.as_deref(), presenter.as_deref(), cx),
            ))
            .child(row(
                "Audience",
                div().w(WIDTH).child(Select::new(&self.audience)),
            ))
            .child(row(
                "Presenter",
                div().w(WIDTH).child(Select::new(&self.presenter)),
            ))
            .child(row("Timer", self.timer()))
            .child(row("", start))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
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
            gpui_component::init(cx);
            look::style_kit(cx);
        });
        let mut opened = None;
        let window = cx.add_window(|window, cx| {
            let page = cx.new(|cx| {
                let mut page = StartPage::new(setup, Recent::default(), desk(), window, cx);
                page.here = Some("eDP-1".into());
                page.refresh_lists(window, cx);
                page
            });
            opened = Some(page.clone());
            Root::new(page, window, cx)
        });
        let page = opened.unwrap();
        let mut cx = VisualTestContext::from_window(window.into(), cx);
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
        (page, cx, started)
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
        let dir = std::env::temp_dir().join(format!("ppm-kit-ignored-{}", std::process::id()));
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
    fn a_choice_in_a_list_sends_the_presenter_there(cx: &mut TestAppContext) {
        let (page, mut cx, _) = page(Setup::default(), cx);
        let list = page.read_with(&cx, |page, _| page.presenter.clone());
        list.update(&mut cx, |_, cx| {
            cx.emit(SelectEvent::Confirm(Some(Spot::Window)))
        });
        cx.run_until_parked();
        page.read_with(&cx, |page, _| {
            assert_eq!(*page.setup.presenter(), Spot::Window);
        });
    }
}
