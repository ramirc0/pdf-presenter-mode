//! The audience view: the slide alone, letterboxed on black.

use gpui::{AnyElement, Bounds, Context, IntoElement, Window, point, px};

use crate::picture::{self, Picture};
use crate::screen::Screen;

/// The audience view of `screen`'s window.
pub fn view(screen: &mut Screen, window: &mut Window, cx: &mut Context<Screen>) -> AnyElement {
    let area = Bounds::new(point(px(0.0), px(0.0)), window.viewport_size());
    let stage = screen.stage.read(cx);
    let talk = stage.talk();
    let slide = talk.audience_slide();
    // Frozen on another slide, the audience cannot see what the speaker points at.
    let with_laser = slide == Some(talk.slide());
    let picture = Picture::of(stage, slide, area, window.scale_factor(), with_laser);
    let shown = picture.iter().map(|picture| picture.target).collect();
    let role = screen.window;
    screen
        .stage
        .update(cx, |stage, cx| stage.show(role, shown, Vec::new(), cx));
    picture::paint(picture.into_iter().collect(), Vec::new()).into_any_element()
}
