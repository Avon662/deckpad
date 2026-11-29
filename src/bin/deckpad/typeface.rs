//! The screen's font: Inter (variable, OFL; assets/fonts/OFL-Inter.txt),
//! built in. It's the usual free stand-in for Motiva Sans, the font
//! SteamOS's own interface uses.

use deckpad::gui::text::{FontId, Fonts};

const INTER: &[u8] = include_bytes!("../../../assets/fonts/Inter.ttf");

/// The weights the screen uses.
#[derive(Clone, Copy)]
pub struct FontSet {
    /// The "Deckpad" wordmark.
    pub title: FontId,
    pub bold: FontId,
    pub semibold: FontId,
    pub medium: FontId,
}

impl FontSet {
    pub fn load(fonts: &mut Fonts) -> FontSet {
        let mut weight = |w: f32| {
            fonts
                .add(INTER, &[("wght", w)])
                .expect("the built-in Inter is a valid font")
        };
        FontSet {
            title: weight(800.0),
            bold: weight(700.0),
            semibold: weight(600.0),
            medium: weight(500.0),
        }
    }
}
