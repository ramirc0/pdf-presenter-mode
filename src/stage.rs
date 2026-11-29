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
    let (renderer, mut results) = Renderer::new(pdf);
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
    use super::*;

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
