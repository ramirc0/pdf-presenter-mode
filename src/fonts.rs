//! The UI font.

use std::borrow::Cow;

use gpui::App;

/// ProggyForever by Omar Cornut, under the MIT license in `assets/fonts/ProggyForever-LICENSE.txt`.
const PROGGY_FOREVER: &[u8] = include_bytes!("../assets/fonts/ProggyForever-Regular.ttf");

/// The family name inside the font file, which gpui matches on.
pub const FAMILY: &str = "ProggyForever";

/// Adds ProggyForever to gpui's fonts. The system's fonts remain as fallbacks for glyphs it lacks.
///
/// # Errors
///
/// Fails if gpui cannot read the font.
pub fn install(cx: &App) -> anyhow::Result<()> {
    cx.text_system()
        .add_fonts(vec![Cow::Borrowed(PROGGY_FOREVER)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_font_is_a_truetype_file() {
        assert_eq!(&PROGGY_FOREVER[..4], &[0, 1, 0, 0]);
    }
}
