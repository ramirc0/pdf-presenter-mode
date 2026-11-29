//! The interface's colors and text sizes, from egui's dark theme, which ppm used before gpui.

use gpui::{App, Hsla, Pixels, Rgba, px, rgb};
use gpui_component::{Theme, ThemeMode};

use crate::fonts;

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

/// The start page's text size: body text, enlarged by 1.4 as egui's page had it.
pub const PAGE_TEXT: Pixels = px(17.5);

/// Styles gpui-kit's widgets in ppm's look: its dark theme, with square corners, no focus ring,
/// and ProggyForever at the start page's size, for code too.
pub fn style_kit(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = fonts::FAMILY.into();
    theme.font_size = PAGE_TEXT;
    theme.radius = px(0.0);
    theme.radius_lg = px(0.0);
    theme.window_radius = px(0.0);
    theme.shadow = false;
    theme.focus_ring = false;
    // ProggyForever is monospaced already, and the kit's default mono font may be missing.
    theme.mono_font_family = fonts::FAMILY.into();
    // The base layer, which draws text views and scrollbars, takes the edits only through this.
    Theme::sync_base(cx);
}
