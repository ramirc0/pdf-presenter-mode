//! The interface's colors and text sizes, from egui's dark theme, which ppm used before gpui.

use gpui::{Hsla, Pixels, Rgba, px, rgb};

/// Ordinary text.
pub fn text() -> Rgba {
    rgb(0x8c8c8c)
}

/// Text that matters most, such as the clock.
pub fn strong() -> Rgba {
    rgb(0xffffff)
}

/// Text that matters least, such as where the log file is.
pub fn weak() -> Rgba {
    rgb(0x5f5f5f)
}

/// The notes, brighter than ordinary text.
pub fn notes() -> Rgba {
    rgb(0xd2d2d2)
}

/// Warnings that something is about to go wrong, and badges.
pub fn warn() -> Rgba {
    rgb(0xff8f00)
}

/// Errors, and time that is up.
pub fn error() -> Rgba {
    rgb(0xff0000)
}

/// The outline of the current slide in the overview.
pub fn selection() -> Rgba {
    rgb(0x005c80)
}

/// The lines between panels.
pub fn seam() -> Rgba {
    rgb(0x3c3c3c)
}

/// The laser dot and the ink.
pub fn laser() -> Rgba {
    rgb(0xff2020)
}

/// The laser dot's halo, `laser` at 30% opacity.
pub fn halo() -> Hsla {
    let mut halo: Hsla = laser().into();
    halo.a = 0.3;
    halo
}

/// The size of body text, egui's default.
pub const BODY: Pixels = px(12.5);

/// How much larger the status bar's text is than body text.
pub const STATUS_SCALE: f32 = 1.4;

/// The height of a line of text, as a multiple of its size.
pub const LINE_HEIGHT: f32 = 1.3;
