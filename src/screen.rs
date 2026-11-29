//! A window's content: the presenter view or the audience view, whichever its window shows.

use gpui::{
    Bounds, Context, Entity, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Pixels, Render, Styled, WeakEntity, Window, div, rgb,
};

use crate::awake::Awake;
use crate::clock::Clock;
use crate::console::Console;
use crate::stage::{self, Seam, Stage, View};
use crate::{audience, fonts, keys, look, presenter};

/// The root view of one of the two windows.
pub struct Screen {
    /// Which of the two windows this is.
    pub window: stage::Window,
    /// What both windows show.
    pub stage: Entity<Stage>,
    /// The app, which acts on keys.
    pub console: WeakEntity<Console>,
    /// The wall clock, which the presenter view's status bar shows.
    pub clock: Entity<Clock>,
    /// The seam a drag is moving, and the space it divides.
    pub dragging: Option<(Seam, Bounds<Pixels>)>,
    focus: FocusHandle,
    /// Keeps the screen awake while this window shows, if the compositor can.
    _awake: Option<Awake>,
}

impl Screen {
    /// The content of `window`, the app window `role`, which takes the keyboard focus.
    pub fn new(
        role: stage::Window,
        stage: Entity<Stage>,
        console: WeakEntity<Console>,
        clock: Entity<Clock>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let awake = Awake::keep(&*window)
            .inspect_err(|err| log::warn!("cannot keep the screen awake: {err:#}"))
            .ok();
        Self {
            window: role,
            stage,
            console,
            clock,
            dragging: None,
            focus,
            _awake: awake,
        }
    }

    /// Whether this window shows the audience view.
    pub fn shows_audience(&self, cx: &gpui::App) -> bool {
        self.stage.read(cx).view_of(self.window) == View::Audience
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = keys::action_for(&event.keystroke) else {
            return;
        };
        let role = self.window;
        let _ = self
            .console
            .update(cx, |console, cx| console.act(action, role, window, cx));
    }
}

impl Render for Screen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.stage.read(cx).view_of(self.window) {
            View::Presenter => presenter::view(self, window, cx),
            View::Audience => audience::view(self, window, cx),
        };
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .bg(rgb(0x000000))
            .font_family(fonts::FAMILY)
            .text_size(look::BODY)
            .text_color(look::text())
            .child(content)
    }
}
