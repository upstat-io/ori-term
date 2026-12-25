//! Colours from a theme file, ours or that of another terminal.

use ori_render::quad::{Rgba, opaque};
use ori_theme::{Format, Scheme};
use ori_vt::palette::{Palette, Rgb, Slot, legible};
use std::path::{Path, PathBuf};

/// Those that come with the app, the usual one first.
const BUILT_IN: [(&str, &str); 2] = [(BUILT_IN_NAME, include_str!("../../../assets/themes/brutal.json")), ("Brutal Light", include_str!("../../../assets/themes/brutal-light.json"))];

/// The name in the settings of the one that counts without any.
pub const BUILT_IN_NAME: &str = "Brutal";

#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    terminal: Vec<(Slot, Rgb)>,
    pub chrome: Chrome,
    pub found: Found,
}

/// Colours of what a search found, and of the one the person is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    pub text: Rgb,
    pub back: Rgb,
    pub here_text: Rgb,
    pub here: Rgb,
}

/// The least contrast of the text on them.
const READABLE: f64 = 4.5;

/// Colours of everything around the panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chrome {
    pub base: Rgba,
    pub surface: Rgba,
    pub hover: Rgba,
    pub border: Rgba,
    pub border_strong: Rgba,
    pub text: Rgba,
    pub text_muted: Rgba,
    pub text_bright: Rgba,
    pub accent: Rgba,
    pub danger: Rgba,
}

impl Theme {
    pub fn built_in() -> Self {
        Self::from(&built_in(BUILT_IN_NAME).expect("it is in the list"))
    }

    /// What is behind the text where no program says otherwise.
    pub fn ground(&self) -> Rgb {
        self.color(Slot::Background).unwrap_or([0; 3])
    }

    pub fn color(&self, wanted: Slot) -> Option<Rgb> {
        self.terminal.iter().find(|(slot, _)| *slot == wanted).map(|(_, color)| *color)
    }

    /// Its colours in a row: text, background and the sixteen of the palette.
    pub fn swatches(&self) -> Vec<Rgba> {
        let listed = |slot: &Slot| matches!(slot, Slot::Foreground | Slot::Background | Slot::Indexed(0..16));
        self.terminal.iter().filter(|(slot, _)| listed(slot)).map(|(_, [r, g, b])| [*r, *g, *b, 255]).collect()
    }

    pub fn apply(&self, palette: &mut Palette) {
        for (slot, color) in &self.terminal {
            palette.set_theme(*slot, *color);
        }
    }
}

impl From<&Scheme> for Theme {
    fn from(scheme: &Scheme) -> Self {
        let slots = [(Slot::Foreground, scheme.foreground), (Slot::Background, scheme.background), (Slot::Cursor, scheme.cursor), (Slot::SelectionBackground, scheme.selection_background)];
        let first = scheme.palette.iter().enumerate().map(|(i, c)| (Slot::Indexed(i as u8), *c));
        let more = scheme.indexed.iter().map(|(i, c)| (Slot::Indexed(*i), *c));
        let selected = scheme.selection_foreground.map(|c| (Slot::SelectionForeground, c));
        let c = ori_theme::derive(scheme);
        // For programs that ask how the window looks.
        let around = [
            (Slot::Link, c.accent),
            (Slot::ScrollbarHandle, c.border_strong),
            (Slot::ScrollbarTrack, c.surface),
            (Slot::ActiveTabText, c.text_bright),
            (Slot::ActiveTabBack, c.base),
            (Slot::TabText, c.text_muted),
            (Slot::TabBack, c.surface),
        ];
        let under = scheme.cursor_text.map(|c| (Slot::CursorText, c));
        let chrome = Chrome {
            base: opaque(c.base),
            surface: opaque(c.surface),
            hover: opaque(c.hover),
            border: opaque(c.border),
            border_strong: opaque(c.border_strong),
            text: opaque(c.text),
            text_muted: opaque(c.text_muted),
            text_bright: opaque(c.text_bright),
            accent: opaque(c.accent),
            danger: opaque(c.danger),
        };
        let back = ori_theme::color::mix(scheme.background, c.accent, 0.35);
        let found = Found { text: legible(scheme.foreground, back, READABLE), back, here_text: legible(scheme.background, c.accent, READABLE), here: c.accent };
        Self { terminal: slots.into_iter().chain(first).chain(more).chain(selected).chain(under).chain(around).collect(), chrome, found }
    }
}

pub fn built_in(name: &str) -> Option<Scheme> {
    let (_, text) = BUILT_IN.iter().find(|(own, _)| own.eq_ignore_ascii_case(name))?;
    let mut all = ori_theme::import_as(Format::OriTerm, None, text.as_bytes()).expect("the built-in themes are checked by a test");
    Some(all.swap_remove(0))
}

pub fn is_built_in(name: &str) -> bool {
    BUILT_IN.iter().any(|(own, _)| own.eq_ignore_ascii_case(name))
}

pub fn built_in_names() -> impl Iterator<Item = &'static str> {
    BUILT_IN.iter().map(|(name, _)| *name)
}

/// The one of these that is the light half of a theme: `Paper Light` for `Paper` and for
/// `Paper Dark`.
pub fn light_half<'a>(name: &str, all: &'a [String]) -> Option<&'a String> {
    let whole = name.to_lowercase();
    let wanted = format!("{} light", whole.strip_suffix(" dark").unwrap_or(&whole));
    all.iter().find(|n| n.to_lowercase() == wanted)
}

/// Why a file gave no scheme.
#[derive(Debug)]
pub struct Unread {
    pub told: String,
    /// It is of a format that has schemes and is damaged, and not a file of another sort.
    pub broken: bool,
}

impl From<Unread> for String {
    fn from(unread: Unread) -> Self {
        unread.told
    }
}

/// Every scheme in a file of any terminal's, or of the one that is named.
pub fn read(path: &Path, format: Option<Format>) -> Result<Vec<Scheme>, Unread> {
    let told = |e: &dyn std::fmt::Display| Unread { told: format!("{}: {e}", path.display()), broken: false };
    let about = std::fs::metadata(path).map_err(|e| told(&e))?;
    // A pipe would keep us waiting.
    if !about.is_file() {
        return Err(told(&"not a file, such as a folder"));
    }
    if about.len() > ori_theme::MOST_BYTES as u64 {
        return Err(told(&ori_theme::Error::TooBig));
    }
    let bytes = std::fs::read(path).map_err(|e| told(&e))?;
    let name = path.file_name().map(|n| n.to_string_lossy());
    let read = match format {
        Some(format) => ori_theme::import_as(format, name.as_deref(), &bytes),
        None => ori_theme::import(name.as_deref(), &bytes),
    };
    read.map_err(|e| Unread { broken: matches!(e, ori_theme::Error::Broken { .. }), ..told(&e) })
}

/// The scheme of a name: ours, the first in the file at that path, or in one in the
/// directory whose name without its ending is the same but for its case. With the file
/// it came from.
pub fn find(name: &str, path: &Path, directory: &Path) -> Result<(Scheme, Option<PathBuf>), String> {
    if let Some(scheme) = built_in(name) {
        return Ok((scheme, None));
    }
    let same = |p: &PathBuf| {
        let named = |part: Option<&std::ffi::OsStr>| part.is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(name));
        named(p.file_stem()) || named(p.file_name())
    };
    let source = if path.components().count() > 1 {
        path.to_path_buf()
    } else {
        // The first by name, so that it is always the same one.
        let files = std::fs::read_dir(directory).into_iter().flatten().flatten().map(|e| e.path());
        files.filter(same).min().ok_or_else(|| format!("Color scheme \"{name}\" was not found in the folder \"{}\". Check the name or add it there.", directory.display()))?
    };
    let mut all = read(&source, None)?;
    Ok((all.swap_remove(0), Some(source)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_theme_is_whole() {
        let mut palette = Palette::default();
        Theme::built_in().apply(&mut palette);
        assert_eq!(palette.get(Slot::Background), Some([0x0e, 0x0e, 0x12]));
        assert_eq!(palette.get(Slot::Indexed(4)), Some([0x6d, 0x9b, 0xe0]));
        assert_eq!(Theme::built_in().chrome.accent, [0x6d, 0x9b, 0xe0, 255]);
        assert_eq!(Theme::built_in().chrome.surface, [0x16, 0x16, 0x1c, 255]);
        for name in built_in_names() {
            let scheme = built_in(name).unwrap();
            assert_eq!((scheme.name.as_str(), scheme.chrome.len(), &scheme.notes), (name, 10, &vec![]));
        }
    }

    #[test]
    fn the_active_tab_stands_out_in_every_theme_of_ours() {
        let part = |[r, g, b, _]: Rgba| [r, g, b];
        for name in built_in_names() {
            let c = Theme::from(&built_in(name).unwrap()).chrome;
            // What a sign needs to be seen, as the guidelines for the web have it.
            let line = ori_vt::palette::contrast(part(c.accent), part(c.surface));
            assert!(line >= 3.0, "{name}: the line of the active tab has {line:.2} to 1 against the bar");
        }
    }

    #[test]
    fn a_program_that_asks_is_told_how_the_window_looks() {
        let mut scheme = built_in(BUILT_IN_NAME).unwrap();
        scheme.cursor_text = Some([1, 2, 3]);
        let theme = Theme::from(&scheme);
        let mut t = ori_vt::Terminal::new(ori_vt::grid::Size { rows: 1, columns: 9 }, 0);
        theme.apply(t.palette_mut());
        t.advance(b"\x1b]21;active_tab_background=?;inactive_tab_background=?;url_color=?;cursor_text=?\x07");
        assert_eq!(t.take_replies(), b"\x1b]21;active_tab_background=rgb:0e/0e/12;inactive_tab_background=rgb:16/16/1c;url_color=rgb:6d/9b/e0;cursor_text=rgb:01/02/03\x07");
        for slot in [Slot::ScrollbarHandle, Slot::ScrollbarTrack, Slot::ActiveTabText, Slot::TabText] {
            assert!(t.palette().get(slot).is_some(), "{slot:?}");
        }
    }

    /// Black on a dark ground is there to be filled with.
    #[test]
    fn whatever_programs_print_can_be_read_on_our_own_themes() {
        for name in built_in_names() {
            let s = built_in(name).unwrap();
            let c = ori_theme::derive(&s);
            let dark = s.shade == ori_theme::Shade::Dark;
            let printed = s.palette.iter().enumerate().skip(dark as usize).map(|(i, c)| (format!("colour {i}"), *c, s.background));
            let chrome = [c.text, c.text_muted, c.text_bright, c.accent, c.danger].into_iter().enumerate();
            let chrome = chrome.flat_map(|(i, text)| [c.base, c.surface, c.hover].map(|ground| (format!("chrome {i}"), text, ground)));
            for (what, text, ground) in printed.chain(chrome).chain([("selected".into(), s.foreground, s.selection_background)]) {
                let contrast = ori_theme::color::contrast(text, ground);
                assert!(contrast >= 4.5, "{name}, {what}: {contrast:.2}");
            }
        }
    }

    #[test]
    fn a_theme_finds_its_light_half() {
        let all = ["Paper", "Paper Light", "paper light 2", "Ink Dark", "INK LIGHT"].map(String::from);
        assert_eq!(["paper", "Paper Dark", "ink dark", "Ink", "Paper Light", "Stone"].map(|n| light_half(n, &all).map(String::as_str)), [Some("Paper Light"), Some("Paper Light"), Some("INK LIGHT"), Some("INK LIGHT"), None, None]);
    }
}
