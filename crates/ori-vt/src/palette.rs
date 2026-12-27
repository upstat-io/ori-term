//! The colours a program can query and change.

mod names;

pub use names::named;

use std::collections::BTreeMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};

pub type Rgb = [u8; 3];

/// Everything that has a colour of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    Indexed(u8),
    Foreground,
    Background,
    Cursor,
    /// The letter under a block cursor.
    CursorText,
    SelectionBackground,
    SelectionForeground,
    PointerForeground,
    PointerBackground,
    /// Of the window that xterm draws vector graphics in.
    TekForeground,
    TekBackground,
    TekCursor,
    Style(Style),
    VisualBell,
    /// Text on this background lets what is behind the window through. From 1 to 7.
    Clear(u8),
    /// The rest is for programs to ask for, and not to set.
    Link,
    ScrollbarHandle,
    ScrollbarTrack,
    ActiveTabText,
    ActiveTabBack,
    TabText,
    TabBack,
}

/// Text of a style that can have a colour of its own, in place of the usual one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Style {
    Bold,
    Underline,
    Blink,
    Reverse,
    Italic,
}

impl Style {
    /// By their numbers in OSC 5.
    pub const ALL: [Self; 5] = [Self::Bold, Self::Underline, Self::Blink, Self::Reverse, Self::Italic];
}

impl Slot {
    /// By the number of the OSC that sets it.
    pub const NUMBERED: [(u16, Self); 10] = [
        (10, Self::Foreground),
        (11, Self::Background),
        (12, Self::Cursor),
        (13, Self::PointerForeground),
        (14, Self::PointerBackground),
        (15, Self::TekForeground),
        (16, Self::TekBackground),
        (17, Self::SelectionBackground),
        (18, Self::TekCursor),
        (19, Self::SelectionForeground),
    ];

    pub(crate) fn from_osc(number: u16) -> Option<Self> {
        Self::NUMBERED.iter().find(|(own, _)| *own == number).map(|(_, slot)| *slot)
    }

    pub(crate) fn is_fixed(self) -> bool {
        self >= Self::Link
    }

    /// What it follows while it has no colour of its own.
    fn follows(self) -> Option<Self> {
        Some(match self {
            Self::Cursor | Self::PointerForeground | Self::TekForeground | Self::SelectionForeground | Self::Style(_) => Self::Foreground,
            Self::CursorText | Self::PointerBackground | Self::TekBackground => Self::Background,
            Self::TekCursor => Self::Cursor,
            _ => return None,
        })
    }
}

/// A colour with how much of what is behind it is hidden, as programs write it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tint {
    pub rgb: Rgb,
    pub opacity: u8,
}

impl From<Rgb> for Tint {
    fn from(rgb: Rgb) -> Self {
        Self { rgb, opacity: 255 }
    }
}

/// What the program set. `None` stands for a colour that follows what is shown there.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Own {
    pub colors: BTreeMap<Slot, Option<Tint>>,
    /// A bit for each style whose colour is not to be used.
    pub styles_off: u8,
}

/// The theme's colours with the running program's overrides on top.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    theme: BTreeMap<Slot, Rgb>,
    own: Own,
    /// What was saved, the oldest first. What is above the top was taken back already,
    /// and can still be read by its number.
    saved: Vec<Option<Own>>,
    top: usize,
    tab: Option<Rgb>,
    stamp: Stamp,
}

/// Which state of which palette it is. Two that are alike in all else are the same.
#[derive(Debug, Clone, Copy, Default)]
struct Stamp(u64);

impl PartialEq for Stamp {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Stamp {
    fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

impl Default for Palette {
    fn default() -> Self {
        let mut theme: BTreeMap<_, _> = (0..=255).map(|i| (Slot::Indexed(i), xterm(i))).collect();
        theme.insert(Slot::Foreground, [0xe6, 0xe6, 0xe6]);
        theme.insert(Slot::Background, [0x12, 0x12, 0x16]);
        theme.insert(Slot::Cursor, [0xe6, 0xe6, 0xe6]);
        Self { theme, own: Own::default(), saved: Vec::new(), top: 0, tab: None, stamp: Stamp::default() }
    }
}

impl Palette {
    /// A number that no other colours of any palette have, for whoever keeps what it made of
    /// them.
    pub fn stamp(&self) -> u64 {
        self.stamp.0
    }

    /// Where what the program set is changed.
    fn own(&mut self) -> &mut Own {
        self.stamp = Stamp::next();
        &mut self.own
    }

    /// `None` if it has none of its own, or is to follow what is shown there.
    pub fn get(&self, slot: Slot) -> Option<Rgb> {
        match self.own.colors.get(&slot) {
            Some(own) => own.map(|tint| tint.rgb),
            None => self.theme.get(&slot).copied(),
        }
    }

    /// The colour that a program is told, which for most is never none.
    pub fn told(&self, slot: Slot) -> Option<Rgb> {
        self.get(slot).or_else(|| self.told(slot.follows()?))
    }

    /// Whether the program wants it to follow what is shown there.
    pub fn is_dynamic(&self, slot: Slot) -> bool {
        self.own.colors.get(&slot) == Some(&None)
    }

    pub fn tint(&self, slot: Slot) -> Option<Tint> {
        self.own.colors.get(&slot).copied().flatten().or_else(|| self.get(slot).map(Tint::from))
    }

    /// The colour of text in a style, if it has one that is in use.
    pub fn style(&self, style: Style) -> Option<Rgb> {
        if self.own.styles_off & 1 << style as u8 == 0 { self.get(Slot::Style(style)) } else { None }
    }

    pub fn use_style(&mut self, style: Style, on: bool) {
        let bit = 1 << style as u8;
        if on { self.own().styles_off &= !bit } else { self.own().styles_off |= bit }
    }

    pub fn is_style_used(&self, style: Style) -> bool {
        self.own.styles_off & 1 << style as u8 == 0
    }

    /// What the program wants its tab to have.
    pub fn tab(&self) -> Option<Rgb> {
        self.tab
    }

    pub(crate) fn set_tab(&mut self, color: Option<Rgb>) {
        self.tab = color;
    }

    pub fn set_theme(&mut self, slot: Slot, color: Rgb) {
        self.stamp = Stamp::next();
        self.theme.insert(slot, color);
    }

    /// Forgets the theme for the colours there are without one, since the next may
    /// lack some that this one had. What the program set stays.
    pub fn clear_theme(&mut self) {
        self.stamp = Stamp::next();
        self.theme = Self::default().theme;
    }

    pub fn set(&mut self, slot: Slot, color: impl Into<Tint>) {
        if !slot.is_fixed() {
            self.own().colors.insert(slot, Some(color.into()));
        }
    }

    /// Lets it follow what is shown there. Text and its ground have nothing to follow.
    pub fn follow(&mut self, slot: Slot) {
        if !slot.is_fixed() && !matches!(slot, Slot::Indexed(_) | Slot::Foreground | Slot::Background) {
            self.own().colors.insert(slot, None);
        }
    }

    /// What the program set, over the theme, what it saved, and how much of that it pushed
    /// and has not taken back.
    pub(crate) fn state(&self) -> (&Own, &[Option<Own>], usize) {
        (&self.own, &self.saved, self.top)
    }

    pub fn reset(&mut self, slot: Slot) {
        self.own().colors.remove(&slot);
    }

    pub(crate) fn reset_indexed(&mut self) {
        self.own().colors.retain(|slot, _| !matches!(slot, Slot::Indexed(_)));
    }

    pub(crate) fn reset_styles(&mut self) {
        self.own().colors.retain(|slot, _| !matches!(slot, Slot::Style(_)));
    }

    pub(crate) fn reset_all(&mut self) {
        *self.own() = Own::default();
        (self.saved, self.top, self.tab) = Default::default();
    }

    const MAX_STACK: usize = 16;
    /// Places in the stack that programs may name by their number.
    pub(crate) const NUMBERED: usize = 10;

    /// Saves all of it. Whoever saves without end loses what was saved first, and gets back
    /// what was saved last.
    pub(crate) fn push(&mut self) {
        if self.top == Self::MAX_STACK {
            self.saved.remove(0);
            self.top -= 1;
        }
        self.top += 1;
        self.saved.resize(self.saved.len().max(self.top), None);
        self.saved[self.top - 1] = Some(self.own.clone());
    }

    pub(crate) fn pop(&mut self) {
        if self.top > 0 {
            self.top -= 1;
            *self.own() = self.saved[self.top].clone().unwrap_or_default();
        }
    }

    /// Saves it at a place, from 1, and leaves what was pushed where it is.
    pub(crate) fn save_at(&mut self, place: usize) {
        if (1..=Self::NUMBERED).contains(&place) {
            self.saved.resize(self.saved.len().max(place), None);
            self.saved[place - 1] = Some(self.own.clone());
        }
    }

    pub(crate) fn load_from(&mut self, place: usize) {
        if let Some(Some(own)) = place.checked_sub(1).and_then(|p| self.saved.get(p)).cloned() {
            *self.own() = own;
        }
    }

    /// The place of what was pushed last, and how many places are held.
    pub fn places(&self) -> (usize, usize) {
        (self.top, self.saved.len())
    }

    pub fn is_dark(&self) -> bool {
        let [r, g, b] = self.get(Slot::Background).unwrap_or_default().map(u32::from);
        r * 299 + g * 587 + b * 114 < 128_000
    }
}

/// How much light each strength of a colour gives, from 0 to 1. With a least contrast this is asked
/// many times for each cell of a page, and a power takes far longer than to look it up.
static LIGHT: LazyLock<[f64; 256]> = LazyLock::new(|| std::array::from_fn(|c| light(c as u8)));

fn light(strength: u8) -> f64 {
    let c = strength as f64 / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// How bright a colour looks, from 0 to 1 (WCAG 2).
pub fn luminance(rgb: Rgb) -> f64 {
    let [r, g, b] = rgb.map(|c| LIGHT[c as usize]);
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// From 1, the same, to 21, black on white (WCAG 2).
pub fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The text's colour, moved towards black or white as little as it takes to stand out
/// from what is behind it by `least`. Text in the colour of its ground is hidden on
/// purpose, and stays so.
pub fn legible(text: Rgb, back: Rgb, least: f64) -> Rgb {
    if least <= 1.0 || text == back || contrast(text, back) >= least {
        return text;
    }
    let pole = if contrast([255; 3], back) >= contrast([0; 3], back) { 255.0 } else { 0.0 };
    let mixed = |share: f64| text.map(|c| (c as f64 + (pole - c as f64) * share).round() as u8);
    // Halving finds the least share, which contrast grows with once it has passed the ground.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..8 {
        let middle = (low + high) / 2.0;
        *(if contrast(mixed(middle), back) >= least { &mut high } else { &mut low }) = middle;
    }
    mixed(high)
}

fn xterm(i: u8) -> Rgb {
    const BASE: [Rgb; 16] = [
        [0x00, 0x00, 0x00], [0xcd, 0x31, 0x31], [0x0d, 0xbc, 0x79], [0xe5, 0xe5, 0x10],
        [0x24, 0x72, 0xc8], [0xbc, 0x3f, 0xbc], [0x11, 0xa8, 0xcd], [0xe5, 0xe5, 0xe5],
        [0x66, 0x66, 0x66], [0xf1, 0x4c, 0x4c], [0x23, 0xd1, 0x8b], [0xf5, 0xf5, 0x43],
        [0x3b, 0x8e, 0xea], [0xd6, 0x70, 0xd6], [0x29, 0xb8, 0xdb], [0xff, 0xff, 0xff],
    ];
    match i {
        0..=15 => BASE[i as usize],
        16..=231 => {
            let n = i - 16;
            [n / 36, n / 6 % 6, n % 6].map(|v| if v == 0 { 0 } else { 55 + v * 40 })
        }
        _ => [8 + (i - 232) * 10; 3],
    }
}

/// The ways in which X11, WezTerm and kitty write a colour, without its opacity.
pub fn parse(spec: &str) -> Option<Rgb> {
    parse_tint(spec).map(|tint| tint.rgb)
}

/// `#rgb`, `#rrggbb`, `#rrrgggbbb`, `#rrrrggggbbbb`, `rgb:r/g/b` with one to four digits
/// each, `rgbi:` with numbers up to 1, `rgba:r/g/b/a`, `rgba(r,g,b,a)` and the names of X11.
/// What follows an `@` is the opacity, up to 1.
pub fn parse_tint(spec: &str) -> Option<Tint> {
    /// Longer than any of them.
    const LONGEST: usize = 64;
    // Integer parsing would accept a sign.
    if !spec.is_ascii() || spec.len() > LONGEST || spec.contains('+') {
        return None;
    }
    let (spec, opacity) = match spec.split_once('@') {
        Some((spec, share)) => (spec, unit(share)?),
        None => (spec, 255),
    };
    if let Some(hex) = spec.strip_prefix('#') {
        return Some(Tint { rgb: hexadecimal(hex)?, opacity });
    }
    if let Some((kind, parts)) = spec.split_once(':') {
        let parts: Vec<&str> = parts.split('/').collect();
        return match (kind.to_ascii_lowercase().as_str(), &parts[..]) {
            ("rgb", [r, g, b]) => Some(Tint { rgb: [scaled(r)?, scaled(g)?, scaled(b)?], opacity }),
            ("rgbi", [r, g, b]) => Some(Tint { rgb: [unit(r)?, unit(g)?, unit(b)?], opacity }),
            ("rgba", [r, g, b, a]) => Some(Tint { rgb: [scaled(r)?, scaled(g)?, scaled(b)?], opacity: scaled(a)? }),
            _ => None,
        };
    }
    if let Some(parts) = spec.strip_prefix("rgba(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<&str> = parts.split(',').map(str::trim).collect();
        let [r, g, b, a] = parts[..] else { return None };
        return Some(Tint { rgb: [r.parse().ok()?, g.parse().ok()?, b.parse().ok()?], opacity: unit(a)? });
    }
    named(&spec.to_ascii_lowercase()).map(|rgb| Tint { rgb, opacity })
}

/// One to four hexadecimal digits, of which the highest number is the brightest.
fn scaled(digits: &str) -> Option<u8> {
    if !(1..=4).contains(&digits.len()) {
        return None;
    }
    let max = (1u32 << (4 * digits.len() as u32)) - 1;
    u32::from_str_radix(digits, 16).ok().map(|v| ((v * 255 + max / 2) / max) as u8)
}

/// A number from 0 to 1. What else is a number to Rust, like `inf`, is none here.
fn unit(text: &str) -> Option<u8> {
    let plain = text.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let share = text.parse::<f64>().ok().filter(|share| plain && *share <= 1.0)?;
    Some((share * 255.0).round() as u8)
}

fn hexadecimal(hex: &str) -> Option<Rgb> {
    let n = hex.len() / 3;
    if !(1..=4).contains(&n) || !hex.len().is_multiple_of(3) {
        return None;
    }
    // Short `#` forms give the high bits, unlike `rgb:`, except the CSS-like `#rgb`.
    let channel = |i: usize| match n {
        1 => scaled(&hex[i..i + 1]),
        _ => u8::from_str_radix(&hex[i * n..i * n + 2], 16).ok(),
    };
    Some([channel(0)?, channel(1)?, channel(2)?])
}

/// The 16-bit form that xterm uses in replies.
pub fn format([r, g, b]: Rgb) -> String {
    format!("rgb:{r:02x}{r:02x}/{g:02x}{g:02x}/{b:02x}{b:02x}")
}

/// The form with two digits, for the replies that have it.
pub fn format_short([r, g, b]: Rgb) -> String {
    format!("rgb:{r:02x}/{g:02x}/{b:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_colour_is_as_bright_as_the_formula_says() {
        for c in 0..=255 {
            for (rgb, share) in [([c, 0, 0], 0.2126), ([0, c, 0], 0.7152), ([0, 0, c], 0.0722)] {
                assert_eq!(luminance(rgb), share * light(c), "{rgb:?}");
            }
        }
        assert_eq!([0, 10, 11, 128, 255].map(|c| (light(c) * 1e6).round()), [0.0, 3035.0, 3347.0, 215_861.0, 1e6]);
        assert!((contrast([0; 3], [255; 3]) - 21.0).abs() < 1e-9);
    }

    #[test]
    fn whoever_keeps_colours_is_told_of_every_change() {
        let mut p = Palette::default();
        type Change = fn(&mut Palette);
        let changes: [(&str, Change); 11] = [
            ("theme", |p| p.set_theme(Slot::Background, [1; 3])),
            ("set", |p| p.set(Slot::Indexed(3), [2; 3])),
            ("follow", |p| p.follow(Slot::Cursor)),
            ("save", |p| p.save_at(1)),
            ("style", |p| p.use_style(Style::ALL[0], false)),
            ("load", |p| p.load_from(1)),
            ("reset", |p| p.reset(Slot::Indexed(3))),
            ("indexed", |p| p.reset_indexed()),
            ("styles", |p| p.reset_styles()),
            ("all", |p| p.reset_all()),
            ("clear", |p| p.clear_theme()),
        ];
        for (name, change) in changes {
            let before = p.clone();
            assert_eq!(p.stamp(), before.stamp());
            change(&mut p);
            assert!(name == "save" || p.stamp() != before.stamp(), "{name}");
        }
        p.push();
        p.set(Slot::Foreground, [9; 3]);
        let before = p.stamp();
        p.pop();
        assert_ne!(p.stamp(), before);
        assert_eq!(p.own, Own::default());
    }

    #[test]
    fn colour_syntax() {
        assert_eq!(parse("#f80"), Some([255, 136, 0]));
        assert_eq!(parse("#ff8000"), Some([255, 128, 0]));
        assert_eq!(parse("#ffff80000000"), Some([255, 128, 0]));
        assert_eq!(parse("rgb:ff/8/0000"), Some([255, 136, 0]));
        for bad in ["", "#", "#ff", "rgb:1/2", "rgb:1/2/3/4", "rgb:1//2", "\u{e9}", "#+1+1+1"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert_eq!(parse(&format([1, 2, 3])), Some([1, 2, 3]));
        assert_eq!(parse(&format_short([1, 2, 3])), Some([1, 2, 3]));
    }

    #[test]
    fn colours_by_name_by_share_and_with_an_opacity() {
        let tint = |rgb, opacity| Some(Tint { rgb, opacity });
        for (spec, wanted) in [
            ("Dark Slate Grey", tint([0x2f, 0x4f, 0x4f], 255)),
            ("red", tint([255, 0, 0], 255)),
            ("RGB:FF/80/0", tint([255, 128, 0], 255)),
            ("rgbi:1.0/0.5/0", tint([255, 128, 0], 255)),
            ("rgba:ff/80/00/80", tint([255, 128, 0], 128)),
            ("rgba(255, 128, 0, 0.5)", tint([255, 128, 0], 128)),
            ("rgba(255,128,0,1)", tint([255, 128, 0], 255)),
            ("#ff8000@0.2", tint([255, 128, 0], 51)),
            ("red@0", tint([255, 0, 0], 0)),
        ] {
            assert_eq!(parse_tint(spec), wanted, "{spec}");
        }
        for bad in ["reddish", "rgbi:1.1/0/0", "rgbi:-0.1/0/0", "rgbi:nan/0/0", "rgbi:inf/0/0", "rgbi:1/1", "rgba:1/2/3", "rgba(256,0,0,1)", "rgba(1,2,3)", "red@", "red@2", "red@1e0", "red@0.5@0.5", "cmyk:1/1/1", &"0".repeat(5000)] {
            assert_eq!(parse_tint(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_full_stack_drops_what_was_saved_first() {
        let mut p = Palette::default();
        for i in 0..40 {
            p.set(Slot::Indexed(1), [i, 0, 0]);
            p.push();
        }
        assert_eq!(p.places(), (Palette::MAX_STACK, Palette::MAX_STACK));
        p.set(Slot::Indexed(1), [99, 0, 0]);
        let mut given = Vec::new();
        while p.places().0 > 0 {
            p.pop();
            given.push(p.get(Slot::Indexed(1)).unwrap()[0]);
        }
        assert_eq!(given, (24..40).rev().collect::<Vec<_>>());
        p.pop();
        assert_eq!(p.get(Slot::Indexed(1)), Some([24, 0, 0]));
    }

    #[test]
    fn a_place_in_the_stack_is_named_by_its_number() {
        let mut p = Palette::default();
        p.set(Slot::Foreground, [3; 3]);
        p.save_at(3);
        assert_eq!(p.places(), (0, 3));
        p.set(Slot::Foreground, [4; 3]);
        // Nothing is there, or no place has that number.
        for place in [0, 1, 4, 11, usize::MAX] {
            p.load_from(place);
            assert_eq!(p.get(Slot::Foreground), Some([4; 3]));
        }
        p.load_from(3);
        assert_eq!(p.get(Slot::Foreground), Some([3; 3]));
        p.save_at(11);
        p.save_at(0);
        assert_eq!(p.places(), (0, 3));
    }

    #[test]
    fn a_colour_that_follows_is_none_and_what_a_program_is_told_is_some() {
        let mut p = Palette::default();
        p.set(Slot::Cursor, [1; 3]);
        p.follow(Slot::Cursor);
        assert_eq!((p.get(Slot::Cursor), p.is_dynamic(Slot::Cursor)), (None, true));
        assert_eq!(p.told(Slot::TekCursor), p.get(Slot::Foreground));
        p.reset(Slot::Cursor);
        assert!(!p.is_dynamic(Slot::Cursor) && p.get(Slot::Cursor).is_some());
        for slot in [Slot::Foreground, Slot::Background, Slot::Indexed(3), Slot::Link] {
            p.follow(slot);
            assert!(!p.is_dynamic(slot));
        }
        p.set(Slot::Link, [1; 3]);
        assert_eq!(p.get(Slot::Link), None, "only the theme gives it one");
    }

    #[test]
    fn overrides_reset_to_the_theme_and_stack() {
        let mut p = Palette::default();
        let theme = p.get(Slot::Indexed(1));
        p.set(Slot::Indexed(1), [1, 1, 1]);
        p.push();
        p.set(Slot::Indexed(1), [2, 2, 2]);
        p.pop();
        assert_eq!(p.get(Slot::Indexed(1)), Some([1, 1, 1]));
        p.reset(Slot::Indexed(1));
        assert_eq!(p.get(Slot::Indexed(1)), theme);
    }

    #[test]
    fn a_theme_goes_and_what_the_program_set_stays() {
        let mut p = Palette::default();
        for slot in [Slot::Indexed(200), Slot::Foreground, Slot::SelectionForeground] {
            p.set_theme(slot, [1, 1, 1]);
        }
        p.set(Slot::Foreground, [2, 2, 2]);
        p.push();
        p.set(Slot::Foreground, [3, 3, 3]);
        p.clear_theme();
        assert_eq!(p.get(Slot::Indexed(200)), Palette::default().get(Slot::Indexed(200)));
        assert_eq!(p.get(Slot::SelectionForeground), None);
        assert_eq!(p.get(Slot::Foreground), Some([3, 3, 3]));
        p.pop();
        assert_eq!(p.get(Slot::Foreground), Some([2, 2, 2]));
    }

    #[test]
    fn faint_text_is_made_legible_and_no_more() {
        for back in [[0; 3], [14, 14, 18], [40, 90, 200], [118; 3], [200; 3], [255; 3]] {
            for text in [[1; 3], [28, 28, 36], [200, 20, 20], [120; 3], [250, 250, 240]] {
                let now = legible(text, back, 4.5);
                assert!(contrast(now, back) >= 4.5, "{text:?} on {back:?} became {now:?}");
                assert!(contrast(text, back) >= 4.5 || contrast(now, back) < 5.2, "{text:?} on {back:?} went too far: {now:?}");
                assert_eq!(legible(text, back, 1.0), text);
            }
            assert_eq!(legible(back, back, 7.0), back);
        }
    }
}
