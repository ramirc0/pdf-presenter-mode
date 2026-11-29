//! What both windows share: the talk, the renderer, the laser and ink, and what is wrong.

use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui::{Context, EventEmitter, Point, RenderImage};
use hayro::hayro_syntax::Pdf;

use crate::deck::{Deck, PageSize};
use crate::links::Link;
use crate::pdfpc::Notes;
use crate::render::{Renderer, Target};
use crate::settings::Settings;
use crate::talk::{Action, Outcome, Talk};

/// One of the app's two windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Window {
    /// The first window, on the laptop by default.
    Main,
    /// The second window, fullscreen on the projector by default.
    Projector,
}

/// What a window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The speaker's view.
    Presenter,
    /// The slide alone, for the room.
    Audience,
}

/// The presenter preferences changed. The console saves them.
pub struct SettingsChanged(pub Settings);

/// A web or mail link was clicked. The console opens it in the browser.
pub struct OpenUrl(pub String);

/// A seam between panels of the presenter view, which a drag moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seam {
    /// Between the two columns.
    Columns,
    /// Between the two panels of the side column.
    Rows,
}

/// A line of ink on one slide.
pub struct Stroke {
    /// The slide it was drawn on.
    pub slide: usize,
    /// Where the line runs, as fractions of the slide's width and height.
    pub points: Vec<Point<f32>>,
}

/// How long a notice shows at the end of the status bar.
const NOTICE: Duration = Duration::from_secs(2);

/// Shared state of both windows.
pub struct Stage {
    pages: Vec<PageSize>,
    /// The links on each page.
    links: Vec<Vec<Link>>,
    notes: Notes,
    /// Why the notes file of the deck's newest version was ignored, if it was.
    /// The notes from before stay meanwhile.
    ignored_notes: Option<String>,
    talk: Talk,
    renderer: Renderer,
    /// Counts renderers. A reload replaces the renderer, and renders of the old deck still on
    /// their way carry an old count, so they are dropped.
    generation: u64,
    /// Decks reopened after their files changed, or why a version of the files did not open.
    reloads: Receiver<anyhow::Result<Deck>>,
    /// Why the newest version of the files did not open, while an older deck shows.
    reload_error: Option<String>,
    /// When the deck that shows was opened, in local time.
    loaded_at: jiff::civil::Time,
    /// A short note at the end of the status bar, such as `copied`.
    notice: Option<String>,
    /// The renders each window drew in its last frame, most important first.
    shown: [Vec<Target>; 2],
    /// The overview thumbnails each window drew in its last frame. They render last.
    thumbnails: [Vec<Target>; 2],
    /// Where the mouse points on the current slide while the laser is on,
    /// as fractions of the slide's width and height.
    laser: Option<Point<f32>>,
    /// Lines drawn with the laser, oldest first. The last one grows while its drag lasts.
    ink: Vec<Stroke>,
    /// Whether a drag is drawing the last line of ink.
    drawing: bool,
    /// Whether the projector window is open. While it is closed, a swap waits, so the first
    /// window keeps the presenter view.
    projector_open: bool,
    /// One line for each monitor asked for that is not connected, from the console.
    missing: Vec<String>,
    /// The monitor the audience is fullscreen on, from the console.
    audience_monitor: Option<String>,
}

impl EventEmitter<SettingsChanged> for Stage {}
impl EventEmitter<OpenUrl> for Stage {}

impl Stage {
    /// Presents `deck` from the first slide, with the presenter view arranged by `settings`.
    /// After each `woken`, the decks waiting in `reloads` replace the current one, and each error
    /// shows as a warning until a deck arrives.
    pub fn new(
        deck: Deck,
        settings: Settings,
        reloads: Receiver<anyhow::Result<Deck>>,
        mut woken: UnboundedReceiver<()>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while woken.next().await.is_some() {
                if this.update(cx, |stage, cx| stage.take_reloads(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            talk: Talk::new(deck.pages.len(), settings),
            renderer: start_renderer(deck.pdf, 0, cx),
            generation: 0,
            pages: deck.pages,
            links: deck.links,
            notes: deck.notes,
            ignored_notes: deck.ignored_notes,
            reloads,
            reload_error: None,
            loaded_at: jiff::Zoned::now().time(),
            notice: None,
            shown: [Vec::new(), Vec::new()],
            thumbnails: [Vec::new(), Vec::new()],
            laser: None,
            ink: Vec::new(),
            drawing: false,
            projector_open: false,
            missing: Vec::new(),
            audience_monitor: None,
        }
    }

    /// The talk's state.
    pub fn talk(&self) -> &Talk {
        &self.talk
    }

    /// The size of each page, in points.
    pub fn pages(&self) -> &[PageSize] {
        &self.pages
    }

    /// The speaker notes.
    pub fn notes(&self) -> &Notes {
        &self.notes
    }

    /// The links on page `index`.
    pub fn links_on(&self, index: usize) -> &[Link] {
        self.links.get(index).map_or(&[], Vec::as_slice)
    }

    /// The ink drawn on page `index`, oldest first.
    pub fn ink_on(&self, index: usize) -> impl Iterator<Item = &Stroke> {
        self.ink.iter().filter(move |stroke| stroke.slide == index)
    }

    /// Where the laser points on the current slide, as fractions of its width and height.
    pub fn laser(&self) -> Option<Point<f32>> {
        self.laser
    }

    /// The monitor the audience is fullscreen on, if any.
    pub fn audience_monitor(&self) -> Option<&str> {
        self.audience_monitor.as_deref()
    }

    /// Takes the console's `missing` monitors and the `audience_monitor`, for the presenter view.
    /// Views draw from the stage alone: gpui draws a new window's first frame while the console
    /// that opens it is being updated, so a view cannot read the console.
    pub fn set_monitors(
        &mut self,
        missing: Vec<String>,
        audience_monitor: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if missing != self.missing || audience_monitor != self.audience_monitor {
            self.missing = missing;
            self.audience_monitor = audience_monitor;
            cx.notify();
        }
    }

    /// The short note at the end of the status bar, if one shows.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The render for `target`, or a stand-in while it renders.
    pub fn image(&self, target: Target) -> Option<Arc<RenderImage>> {
        self.renderer.image(target)
    }

    /// What `window` shows. A swap exchanges the views only while the projector is open.
    pub fn view_of(&self, window: Window) -> View {
        view_of(window, self.talk.swapped() && self.projector_open)
    }

    /// Applies `action`, and says whether to quit or move the audience.
    pub fn apply(&mut self, action: Action, cx: &mut Context<Self>) -> Outcome {
        if action == Action::Erase {
            let slide = self.talk.slide();
            self.ink.retain(|stroke| stroke.slide != slide);
        }
        let before = self.talk.settings();
        let outcome = self.talk.apply(action, Instant::now());
        if !self.talk.laser() || self.talk.overview().is_some() {
            self.laser = None;
        }
        if self.talk.settings() != before {
            cx.emit(SettingsChanged(self.talk.settings()));
        }
        cx.notify();
        outcome
    }

    /// Records the renders `window` draws, most important first, and asks for them and the ones
    /// a step either way will need.
    pub fn show(
        &mut self,
        window: Window,
        shown: Vec<Target>,
        thumbnails: Vec<Target>,
        cx: &mut Context<Self>,
    ) {
        self.shown[window as usize] = shown;
        self.thumbnails[window as usize] = thumbnails;
        let wanted = plan(
            self.pages.len(),
            self.shown.iter().flatten(),
            self.thumbnails.iter().flatten(),
        );
        if self.renderer.request(wanted) {
            // This runs while a window draws, and gpui frees a texture only in the windows it is
            // not updating. Evicting once the frame is done reaches them all.
            let stage = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = stage.update(cx, |stage, cx| stage.renderer.evict(cx));
            });
        }
    }

    /// Moves `seam` of the current layout to `share` of the space it divides, within 0.1 to 0.9.
    pub fn resize(&mut self, seam: Seam, share: f32, cx: &mut Context<Self>) {
        let splits = self.talk.settings_mut().splits_mut();
        let share = share.clamp(0.1, 0.9);
        match seam {
            Seam::Columns => splits.columns = share,
            Seam::Rows => splits.rows = share,
        }
        cx.notify();
    }

    /// Saves the preferences after a change made of many steps, such as a drag.
    pub fn settle(&mut self, cx: &mut Context<Self>) {
        cx.emit(SettingsChanged(self.talk.settings()));
    }

    /// Marks the projector window open or closed. A closed one draws nothing.
    pub fn set_projector_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.projector_open = open;
        if !open {
            self.shown[Window::Projector as usize].clear();
            self.thumbnails[Window::Projector as usize].clear();
        }
        cx.notify();
    }

    /// Points the laser at `at` on the current slide, as fractions of its size, or nowhere.
    /// Only a moved dot repaints.
    pub fn aim(&mut self, at: Option<Point<f32>>, cx: &mut Context<Self>) {
        let at = at.filter(|_| self.talk.laser() && self.talk.overview().is_none());
        if at != self.laser {
            self.laser = at;
            cx.notify();
        }
    }

    /// Starts a line of ink at `at` on the current slide, while the laser is on.
    pub fn start_stroke(&mut self, at: Point<f32>, cx: &mut Context<Self>) {
        if !self.talk.laser() {
            return;
        }
        self.ink.push(Stroke {
            slide: self.talk.slide(),
            points: vec![at],
        });
        self.drawing = true;
        cx.notify();
    }

    /// Extends the line being drawn to `at`. A point where the line already ends adds nothing,
    /// so a held button never repaints.
    pub fn extend_stroke(&mut self, at: Point<f32>, cx: &mut Context<Self>) {
        if !self.drawing {
            return;
        }
        // An erase or a slide change mid-drag can leave the last line on another slide.
        let page = self.talk.slide();
        let Some(stroke) = self.ink.last_mut().filter(|stroke| stroke.slide == page) else {
            return;
        };
        if stroke.points.last() != Some(&at) {
            stroke.points.push(at);
            cx.notify();
        }
    }

    /// Ends the line being drawn.
    pub fn end_stroke(&mut self) {
        self.drawing = false;
    }

    /// What the speaker should know is wrong, most pressing first, ending with the missing monitors.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if let Some(error) = &self.reload_error {
            warnings.push(format!(
                "Not reloaded: {error}. Still showing the version from {}.",
                self.loaded_at.strftime("%H:%M")
            ));
        }
        if let Some(why) = &self.ignored_notes {
            warnings.push(format!("Notes ignored: {why}."));
        }
        warnings.extend_from_slice(&self.missing);
        warnings
    }

    /// Asks for `url` to open in the browser, and says so in the status bar.
    pub fn open(&mut self, url: String, cx: &mut Context<Self>) {
        self.show_notice(format!("opened {url}"), cx);
        cx.emit(OpenUrl(url));
    }

    /// Shows `text` at the end of the status bar for a moment.
    pub fn show_notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.notice = Some(text.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE).await;
            let _ = this.update(cx, |stage, cx| {
                if stage.notice.as_deref() == Some(text.as_str()) {
                    stage.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Takes the decks and errors the watch has reported. The newest deck replaces the current one.
    fn take_reloads(&mut self, cx: &mut Context<Self>) {
        let mut newest = None;
        for reload in self.reloads.try_iter() {
            match reload {
                Ok(deck) => {
                    newest = Some(deck);
                    self.reload_error = None;
                }
                Err(err) => self.reload_error = Some(format!("{err:#}")),
            }
        }
        if let Some(deck) = newest {
            self.loaded_at = jiff::Zoned::now().time();
            self.talk.reload(deck.pages.len());
            self.pages = deck.pages;
            self.links = deck.links;
            // A typo in the notes file must not wipe the notes mid-talk.
            if deck.ignored_notes.is_none() {
                self.notes = deck.notes;
            }
            self.ignored_notes = deck.ignored_notes;
            // The ink marks spots on the old pages, which may have moved.
            self.ink.clear();
            self.drawing = false;
            // A new renderer has no renders, so no page of the old deck can show.
            self.generation += 1;
            let old = std::mem::replace(
                &mut self.renderer,
                start_renderer(deck.pdf, self.generation, cx),
            );
            old.release(cx);
            self.shown = [Vec::new(), Vec::new()];
            self.thumbnails = [Vec::new(), Vec::new()];
        }
        cx.notify();
    }
}

/// Starts a renderer for `pdf`, whose renders reach the stage while its count is `generation`.
fn start_renderer(pdf: Arc<Pdf>, generation: u64, cx: &mut Context<Stage>) -> Renderer {
    let (renderer, mut results) = Renderer::new(pdf, cx);
    cx.spawn(async move |this, cx| {
        while let Some(rendered) = results.next().await {
            let delivered = this.update(cx, |stage, cx| {
                if stage.generation == generation {
                    stage.renderer.receive(rendered);
                    stage.renderer.evict(cx);
                    cx.notify();
                }
            });
            if delivered.is_err() {
                break;
            }
        }
    })
    .detach();
    renderer
}

/// The view `window` shows. A swap exchanges the two.
fn view_of(window: Window, swapped: bool) -> View {
    match (window, swapped) {
        (Window::Main, false) | (Window::Projector, true) => View::Presenter,
        (Window::Main, true) | (Window::Projector, false) => View::Audience,
    }
}

/// The renders the windows need, most urgent first: everything on screen, then for each
/// page on screen the page after it and the page before it at the same size, then the
/// overview thumbnails. A step either way thus finds its renders ready. The previous and
/// next slides wait at the audience and current sizes, and the current slide and the one
/// after the next at the next-slide panel's size.
fn plan<'a>(
    pages: usize,
    shown: impl Iterator<Item = &'a Target> + Clone,
    thumbnails: impl Iterator<Item = &'a Target>,
) -> Vec<Target> {
    let after = shown.clone().map(|target| Target {
        page: target.page + 1,
        ..*target
    });
    let before = shown.clone().filter_map(|target| {
        let page = target.page.checked_sub(1)?;
        Some(Target { page, ..*target })
    });
    let mut wanted: Vec<Target> = Vec::new();
    for target in shown
        .copied()
        .chain(after)
        .chain(before)
        .chain(thumbnails.copied())
    {
        if target.page < pages && !wanted.contains(&target) {
            wanted.push(target);
        }
    }
    wanted
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use futures::channel::mpsc::UnboundedSender;
    use gpui::{AppContext as _, Entity, TestAppContext};

    use super::*;

    fn fixture_deck() -> Deck {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/basic.pdf");
        Deck::open(&path, None).unwrap()
    }

    /// A stage on the fixture deck, and the ends that feed it reloads, as the watch does.
    struct Fixture {
        stage: Entity<Stage>,
        reload: std::sync::mpsc::Sender<anyhow::Result<Deck>>,
        wake: UnboundedSender<()>,
    }

    fn fixture(cx: &mut TestAppContext) -> Fixture {
        let (reload, reloads) = std::sync::mpsc::channel();
        let (wake, woken) = futures::channel::mpsc::unbounded();
        let stage =
            cx.new(|cx| Stage::new(fixture_deck(), Settings::default(), reloads, woken, cx));
        Fixture {
            stage,
            reload,
            wake,
        }
    }

    impl Fixture {
        fn act(&self, action: Action, cx: &mut TestAppContext) {
            self.stage.update(cx, |stage, cx| {
                stage.apply(action, cx);
            });
        }

        fn aim(&self, at: Option<Point<f32>>, cx: &mut TestAppContext) {
            self.stage.update(cx, |stage, cx| stage.aim(at, cx));
        }

        /// Draws a line from `from` to `to` on the current slide, as a drag does.
        fn drag(&self, from: Point<f32>, to: Point<f32>, cx: &mut TestAppContext) {
            self.stage.update(cx, |stage, cx| {
                stage.start_stroke(from, cx);
                stage.extend_stroke(to, cx);
                stage.end_stroke();
            });
        }

        fn reload(&self, deck: anyhow::Result<Deck>, cx: &mut TestAppContext) {
            self.reload.send(deck).unwrap();
            self.wake.unbounded_send(()).unwrap();
            cx.run_until_parked();
        }

        fn laser(&self, cx: &mut TestAppContext) -> Option<Point<f32>> {
            self.stage.read_with(cx, |stage, _| stage.laser())
        }

        /// The ink on `page`, as lists of points.
        fn ink(&self, page: usize, cx: &mut TestAppContext) -> Vec<Vec<Point<f32>>> {
            self.stage.read_with(cx, |stage, _| {
                stage
                    .ink_on(page)
                    .map(|stroke| stroke.points.clone())
                    .collect()
            })
        }

        fn warnings(&self, cx: &mut TestAppContext) -> Vec<String> {
            self.stage.read_with(cx, |stage, _| stage.warnings())
        }
    }

    const ON: Point<f32> = Point { x: 0.3, y: 0.4 };
    const TO: Point<f32> = Point { x: 0.6, y: 0.5 };

    #[gpui::test]
    fn the_laser_starts_off(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.aim(Some(ON), cx);
        assert_eq!(fixture.laser(cx), None);
    }

    #[gpui::test]
    fn the_dot_follows_the_mouse_and_goes_when_it_leaves(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.aim(Some(ON), cx);
        assert_eq!(fixture.laser(cx), Some(ON));
        fixture.aim(None, cx);
        assert_eq!(fixture.laser(cx), None);
    }

    #[gpui::test]
    fn turning_the_laser_off_hides_the_dot_at_once(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.aim(Some(ON), cx);
        fixture.act(Action::Laser, cx);
        assert_eq!(fixture.laser(cx), None);
    }

    #[gpui::test]
    fn the_overview_hides_the_dot(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.aim(Some(ON), cx);
        fixture.act(Action::Overview, cx);
        assert_eq!(fixture.laser(cx), None);
        fixture.aim(Some(TO), cx);
        assert_eq!(fixture.laser(cx), None);
    }

    #[gpui::test]
    fn a_drag_draws_ink_on_its_slide(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.drag(ON, TO, cx);
        assert_eq!(fixture.ink(0, cx), [vec![ON, TO]]);
    }

    #[gpui::test]
    fn a_drag_draws_nothing_with_the_laser_off(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.drag(ON, TO, cx);
        assert!(fixture.ink(0, cx).is_empty());
    }

    #[gpui::test]
    fn a_move_without_a_press_on_the_slide_draws_nothing(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture
            .stage
            .update(cx, |stage, cx| stage.extend_stroke(TO, cx));
        assert!(fixture.ink(0, cx).is_empty());
    }

    #[gpui::test]
    fn a_held_button_adds_no_points(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.stage.update(cx, |stage, cx| {
            stage.start_stroke(ON, cx);
            stage.extend_stroke(TO, cx);
            stage.extend_stroke(TO, cx);
        });
        assert_eq!(fixture.ink(0, cx), [vec![ON, TO]]);
    }

    #[gpui::test]
    fn the_ink_stays_with_its_slide(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.drag(ON, TO, cx);
        fixture.act(Action::Next, cx);
        assert!(fixture.ink(1, cx).is_empty());
        assert_eq!(fixture.ink(0, cx).len(), 1);
    }

    #[gpui::test]
    fn alt_e_erases_the_ink_on_the_current_slide_only(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.drag(ON, TO, cx);
        fixture.act(Action::Next, cx);
        fixture.drag(ON, TO, cx);
        fixture.act(Action::Erase, cx);
        assert!(fixture.ink(1, cx).is_empty());
        assert_eq!(fixture.ink(0, cx).len(), 1);
    }

    #[gpui::test]
    fn a_reload_erases_the_ink(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Laser, cx);
        fixture.drag(ON, TO, cx);
        fixture.reload(Ok(fixture_deck()), cx);
        assert!(fixture.ink(0, cx).is_empty());
    }

    #[gpui::test]
    fn a_failed_reload_warns_until_a_reload_works(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.reload(Err(anyhow::anyhow!("talk.pdf is incomplete")), cx);
        let warnings = fixture.warnings(cx);
        assert_eq!(warnings.len(), 1);
        assert!(
            warnings[0].starts_with("Not reloaded: talk.pdf is incomplete. Still showing"),
            "{warnings:?}"
        );
        fixture.reload(Ok(fixture_deck()), cx);
        assert!(fixture.warnings(cx).is_empty());
    }

    #[gpui::test]
    fn a_reload_with_broken_notes_keeps_the_notes_it_had(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        let mut broken = fixture_deck();
        broken.notes = Notes::default();
        broken.ignored_notes = Some("cannot parse talk.pdfpc".into());
        fixture.reload(Ok(broken), cx);
        assert_eq!(
            fixture.warnings(cx),
            ["Notes ignored: cannot parse talk.pdfpc."]
        );
        fixture.stage.read_with(cx, |stage, _| {
            assert_eq!(stage.notes().on_page(0), Some("Sidecar note."));
        });
        fixture.reload(Ok(fixture_deck()), cx);
        assert!(fixture.warnings(cx).is_empty());
    }

    #[gpui::test]
    fn missing_monitors_warn_last(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.reload(Err(anyhow::anyhow!("broken")), cx);
        let missing =
            String::from("Monitor DP-6 is not connected, so there is no audience window.");
        fixture.stage.update(cx, |stage, cx| {
            stage.set_monitors(vec![missing.clone()], None, cx);
        });
        let warnings = fixture.warnings(cx);
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[1], missing);
    }

    #[gpui::test]
    fn with_the_projector_closed_a_swap_waits(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.act(Action::Swap, cx);
        let view = |cx: &mut TestAppContext| {
            fixture
                .stage
                .read_with(cx, |stage, _| stage.view_of(Window::Main))
        };
        assert_eq!(view(cx), View::Presenter);
        fixture
            .stage
            .update(cx, |stage, cx| stage.set_projector_open(true, cx));
        assert_eq!(view(cx), View::Audience);
    }

    #[gpui::test]
    fn preferences_are_saved_after_a_key_and_after_a_drag(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        let saved = Rc::new(Cell::new(0));
        let _subscription = cx.update({
            let saved = saved.clone();
            |cx| {
                cx.subscribe(&fixture.stage, move |_, _: &SettingsChanged, _| {
                    saved.set(saved.get() + 1);
                })
            }
        });
        fixture.act(Action::Layout, cx);
        assert_eq!(saved.get(), 1);
        fixture.stage.update(cx, |stage, cx| {
            stage.resize(Seam::Columns, 0.95, cx);
            stage.resize(Seam::Columns, 0.5, cx);
        });
        assert_eq!(saved.get(), 1, "a drag saves when it ends");
        fixture.stage.update(cx, |stage, cx| stage.settle(cx));
        assert_eq!(saved.get(), 2);
        fixture.act(Action::Next, cx);
        assert_eq!(saved.get(), 2, "a slide change is not a preference");
    }

    #[gpui::test]
    fn a_seam_stays_within_a_tenth_of_either_edge(cx: &mut TestAppContext) {
        let fixture = fixture(cx);
        fixture.stage.update(cx, |stage, cx| {
            stage.resize(Seam::Rows, 0.99, cx);
            stage.resize(Seam::Columns, 0.0, cx);
        });
        fixture.stage.read_with(cx, |stage, _| {
            let splits = stage.talk().settings().splits();
            assert_eq!((splits.columns, splits.rows), (0.1, 0.9));
        });
    }

    fn at(page: usize, width: u16) -> Target {
        Target {
            page,
            width,
            height: width / 2,
        }
    }

    #[test]
    fn on_screen_pages_come_before_their_neighbors() {
        let shown = [at(0, 1920), at(0, 640), at(1, 400)];
        let wanted = plan(3, shown.iter(), [].iter());
        let summary: Vec<_> = wanted.iter().map(|t| (t.page, t.width)).collect();
        assert_eq!(
            summary,
            [
                (0, 1920),
                (0, 640),
                (1, 400),
                (1, 1920),
                (1, 640),
                (2, 400),
                (0, 400)
            ]
        );
    }

    #[test]
    fn the_last_page_has_nothing_after_it() {
        let shown = [at(1, 1920)];
        assert_eq!(plan(2, shown.iter(), [].iter()), [at(1, 1920), at(0, 1920)]);
    }

    #[test]
    fn the_first_page_has_nothing_before_it() {
        let shown = [at(0, 1920)];
        assert_eq!(plan(2, shown.iter(), [].iter()), [at(0, 1920), at(1, 1920)]);
    }

    #[test]
    fn same_sized_windows_share_renders() {
        let shown = [at(0, 800), at(0, 800)];
        assert_eq!(plan(2, shown.iter(), [].iter()).len(), 2);
    }

    #[test]
    fn nothing_on_screen_needs_nothing() {
        assert!(plan(3, [].iter(), [].iter()).is_empty());
    }

    #[test]
    fn thumbnails_come_last() {
        let shown = [at(1, 1920)];
        let thumbnails = [at(0, 160), at(1, 160), at(2, 160)];
        let wanted = plan(3, shown.iter(), thumbnails.iter());
        assert_eq!(wanted[..3], [at(1, 1920), at(2, 1920), at(0, 1920)]);
        assert_eq!(wanted[3..], thumbnails);
    }

    #[test]
    fn swap_exchanges_the_views() {
        assert_eq!(view_of(Window::Main, false), View::Presenter);
        assert_eq!(view_of(Window::Projector, false), View::Audience);
        assert_eq!(view_of(Window::Main, true), View::Audience);
        assert_eq!(view_of(Window::Projector, true), View::Presenter);
    }
}
