//! Colours for tabs, borders and menus, from a scheme that has only a terminal's.

use crate::color::{Rgb, contrast, mix};
use crate::scheme::Scheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chrome {
    pub base: Rgb,
    pub surface: Rgb,
    pub hover: Rgb,
    pub border: Rgb,
    pub border_strong: Rgb,
    pub text: Rgb,
    pub text_muted: Rgb,
    pub text_bright: Rgb,
    pub accent: Rgb,
    pub danger: Rgb,
}

impl Chrome {
    /// The names in the file, in the order for people.
    pub fn named(&mut self) -> [(&'static str, &mut Rgb); 10] {
        [
            ("base", &mut self.base),
            ("surface", &mut self.surface),
            ("hover", &mut self.hover),
            ("border", &mut self.border),
            ("border_strong", &mut self.border_strong),
            ("text", &mut self.text),
            ("text_muted", &mut self.text_muted),
            ("text_bright", &mut self.text_bright),
            ("accent", &mut self.accent),
            ("danger", &mut self.danger),
        ]
    }
}

/// What WCAG 2 asks of text, with a little left over for rounding.
pub const READABLE: f64 = 4.5;

/// All text in it, the accent and the warning too, can be read on the base, the
/// surface and under the pointer. The scheme's own colours are not touched: where one
/// is too faint, the chrome takes a stronger one of the same hue. What the file says of
/// the chrome itself counts as it stands.
pub fn derive(scheme: &Scheme) -> Chrome {
    let base = scheme.background;
    // Black or white, whichever stands out more, always does by at least 4.5.
    let pole = if contrast([255; 3], base) >= contrast([0; 3], base) { [255; 3] } else { [0; 3] };
    // Areas step towards the text. On middling grounds that would take the text's
    // contrast away, so there they step from it.
    let towards = if contrast(pole, mix(base, pole, HOVER)) > READABLE + 0.6 { pole } else { pole.map(|c| 255 - c) };
    let step = |share| mix(base, towards, share);
    let grounds = [base, step(SURFACE), step(HOVER)];
    let readable = |color: Rgb| {
        let fits = |c: Rgb| grounds.iter().all(|g| contrast(c, *g) >= READABLE);
        // Hues are kept as long as possible.
        (0..=50).map(|i| mix(color, pole, i as f64 / 50.0)).find(|c| fits(*c)).unwrap_or(pole)
    };
    let text = readable(scheme.foreground);
    let vivid = |c: &Rgb| c.iter().max().unwrap_or(&0) - c.iter().min().unwrap_or(&0) >= 48;
    let accent = scheme.extras.get("accent").copied();
    let accent = accent.or_else(|| [scheme.palette[4], scheme.palette[12], scheme.cursor].into_iter().find(vivid)).unwrap_or(scheme.cursor);
    let mut chrome = Chrome {
        base,
        surface: grounds[1],
        hover: grounds[2],
        border: step(0.13),
        border_strong: step(0.22),
        text,
        text_muted: readable(mix(text, base, 0.35)),
        text_bright: mix(text, pole, 0.6),
        accent: readable(accent),
        danger: readable(scheme.palette[1]),
    };
    for (name, color) in chrome.named() {
        *color = scheme.chrome.get(name).copied().unwrap_or(*color);
    }
    chrome
}

const SURFACE: f64 = 0.04;
const HOVER: f64 = 0.10;
