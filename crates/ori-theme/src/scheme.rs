//! A colour scheme, and how one is made whole from what a file gives.

use crate::color::{self, Color, Rgb};
use crate::formats::registry::Format;
use ori_vt::palette::{Palette, Slot as Place};
use ori_vt::unseen::is_unseen;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shade {
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scheme {
    pub name: String,
    pub author: Option<String>,
    pub shade: Shade,
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// Nothing means the background's colour.
    pub cursor_text: Option<Rgb>,
    pub selection_background: Rgb,
    /// Nothing means that text keeps its colours.
    pub selection_foreground: Option<Rgb>,
    pub palette: [Rgb; 16],
    /// Any of the colours 16 to 255.
    pub indexed: BTreeMap<u8, Rgb>,
    /// Any of the first eight as faint text shows them.
    pub dim: BTreeMap<u8, Rgb>,
    /// How opaque the file wants the background, from 0 to 1.
    pub opacity: Option<f64>,
    /// Colours of tab bars, borders and the like, by a name of ours.
    pub extras: BTreeMap<String, Rgb>,
    /// Colours for our own tabs, borders and menus that the file gives, by name.
    pub chrome: BTreeMap<String, Rgb>,
    pub format: Format,
    /// What was missing, guessed or left behind, in words for the person.
    pub notes: Vec<String>,
}

/// What a name in a file stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Slot {
    Foreground,
    Background,
    Cursor,
    CursorText,
    SelectionForeground,
    SelectionBackground,
    Indexed(u8),
    Dim(u8),
    Extra(&'static str),
    Name,
    Author,
    Shade,
    Opacity,
    Transparency,
    /// Another file or a built-in scheme that the file refers to.
    Elsewhere,
}

/// What a file says a colour is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Meaning {
    Color(Color),
    Foreground,
    Background,
    /// The file says in words that there is none.
    Nothing,
}

/// Told of a scheme that says it is of this shade and does not look it. By itself, since a
/// scheme that turns out to be both takes it back.
pub fn mislabeled(says: Shade) -> &'static str {
    match says {
        Shade::Light => "This color scheme is marked as light, but its background is dark.",
        Shade::Dark => "This color scheme is marked as dark, but its background is light.",
    }
}

/// What was found in a file, before the gaps are filled.
#[derive(Debug, Default)]
pub struct Draft {
    pub name: Option<String>,
    pub author: Option<String>,
    pub shade: Option<Shade>,
    pub opacity: Option<f64>,
    pub colors: BTreeMap<Slot, Meaning>,
    pub extras: BTreeMap<String, Rgb>,
    pub notes: Vec<String>,
}

const NAMES: [&str; 8] = ["black", "red", "green", "yellow", "blue", "magenta", "cyan", "white"];

impl Draft {
    /// Every guess is told, for a scheme that looks wrong is blamed on whoever
    /// showed it.
    pub fn finish(mut self, format: Format, name: String) -> Scheme {
        let mut notes = std::mem::take(&mut self.notes);
        let plain = |slot: Slot| match self.colors.get(&slot) {
            Some(Meaning::Color(c)) => Some(c.rgb),
            _ => None,
        };
        let ansi = |i: u8| plain(Slot::Indexed(i));

        let light = self.shade == Some(Shade::Light);
        let (foreground, background) = match (plain(Slot::Foreground), plain(Slot::Background)) {
            (Some(f), Some(b)) => (f, b),
            (Some(f), None) => {
                notes.push("The file has no background color. White was used for dark text, or black for light text.".into());
                (f, if color::luminance(f) < 0.18 { [255; 3] } else { [0; 3] })
            }
            (None, b) => {
                let b = b.unwrap_or(if light { [255; 3] } else { [0; 3] });
                let candidates = [ansi(7), ansi(15), ansi(0), Some([0; 3]), Some([255; 3])];
                let f = candidates.into_iter().flatten().find(|f| color::contrast(*f, b) >= 4.5).unwrap_or([255; 3]);
                notes.push(if plain(Slot::Background).is_none() { "The file has no text or background color. Readable colors were used." } else { "The file has no text color. A readable color was used." }.into());
                (f, b)
            }
        };

        let standard = Palette::default();
        let mut missing = Vec::new();
        let palette: [Rgb; 16] = std::array::from_fn(|i| {
            let i = i as u8;
            ansi(i).unwrap_or_else(|| {
                let (twin, stand_in) = match ansi(i ^ 8) {
                    Some(twin) => (true, twin),
                    None => (false, standard.get(Place::Indexed(i)).unwrap_or_default()),
                };
                missing.push((i, twin));
                stand_in
            })
        });
        for twin in [true, false] {
            let names: Vec<String> = missing.iter().filter(|m| m.1 == twin).map(|(i, _)| format!("{}{}", if *i > 7 { "bright " } else { "" }, NAMES[*i as usize % 8])).collect();
            if !names.is_empty() {
                let names = names.join(", ");
                notes.push(if twin { format!("The file is missing {names}. Bright versions were used for normal colors, and normal versions for bright ones.") } else { format!("The file is missing {names}. Matching values from the standard 16 terminal colors were used.") });
            }
        }

        // Some colours follow the text or background they lie on. Ours are fixed, so
        // they follow the scheme's own.
        let refer = |slot: Slot, nothing: Option<Rgb>| match self.colors.get(&slot) {
            Some(Meaning::Color(c)) => Some(c.rgb),
            Some(Meaning::Foreground) => Some(foreground),
            Some(Meaning::Background) => Some(background),
            Some(Meaning::Nothing) => nothing,
            None => None,
        };
        let cursor = refer(Slot::Cursor, Some(foreground)).unwrap_or_else(|| {
            notes.push("The file has no cursor color. The text color was used instead.".into());
            foreground
        });
        let cursor_text = refer(Slot::CursorText, None).filter(|_| self.colors.get(&Slot::CursorText) != Some(&Meaning::Background));
        let selected = self.colors.get(&Slot::SelectionBackground).copied();
        let mut selection_foreground = refer(Slot::SelectionForeground, None).filter(|_| self.colors.get(&Slot::SelectionForeground) != Some(&Meaning::Foreground));
        let selection_background = match selected {
            Some(Meaning::Color(Color { rgb, alpha })) if alpha < 0.999 => {
                notes.push("The selection color had less than 100% opacity and was made solid.".into());
                color::mix(background, rgb, alpha)
            }
            Some(Meaning::Nothing | Meaning::Foreground) => {
                selection_foreground = selection_foreground.or(Some(background));
                notes.push("The selection swaps the text and background colors.".into());
                foreground
            }
            Some(_) => refer(Slot::SelectionBackground, None).unwrap_or(background),
            None => {
                notes.push("The file has no selection color. A light mix of the text and background colors was used.".into());
                color::mix(background, foreground, 0.25)
            }
        };
        if color::contrast(selection_background, background) < 1.05 && selection_foreground.is_none_or(|f| color::contrast(f, foreground) < 1.05) {
            notes.push("The selection color is nearly the same as the background and is hard to see.".into());
        }

        let looks = if color::luminance(background) > color::luminance(foreground) { Shade::Light } else { Shade::Dark };
        let shade = self.shade.unwrap_or(looks);
        if shade != looks {
            notes.push(mislabeled(shade).into());
        }
        let some = |wanted: fn(&Slot) -> Option<u8>| self.colors.iter().filter_map(|(slot, m)| Some((wanted(slot)?, match m {
            Meaning::Color(c) => c.rgb,
            _ => return None,
        }))).collect();
        Scheme {
            name,
            author: self.author,
            shade,
            foreground,
            background,
            cursor,
            cursor_text,
            selection_background,
            selection_foreground,
            palette,
            indexed: some(|s| match s {
                Slot::Indexed(i @ 16..) => Some(*i),
                _ => None,
            }),
            dim: some(|s| match s {
                Slot::Dim(i) => Some(*i),
                _ => None,
            }),
            opacity: self.opacity,
            extras: self.extras,
            chrome: BTreeMap::new(),
            format,
            notes,
        }
    }
}

impl Scheme {
    /// Whether another has the same colours, whatever its name.
    pub fn same_colors(&self, other: &Self) -> bool {
        let colors = |s: &Self| (s.foreground, s.background, s.cursor, s.cursor_text, s.selection_background, s.selection_foreground, s.palette);
        colors(self) == colors(other) && self.indexed == other.indexed && self.dim == other.dim
    }
}

/// Names and notes may be shown anywhere, so nothing in them may act: no controls,
/// no marks that turn the direction of text, and no great length.
pub fn clean(text: &str) -> String {
    text.chars().filter(|c| !is_unseen(*c)).take(100).collect::<String>().trim().to_string()
}
