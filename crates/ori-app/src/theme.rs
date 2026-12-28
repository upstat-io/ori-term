//! Colours from a theme file, ours or that of another terminal.

use flate2::read::GzDecoder;
use ori_render::quad::{Rgba, opaque};
use ori_theme::{Format, READABLE, Scheme, Shade};
use ori_vt::palette::{Palette, Rgb, Slot, Style, legible};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Schemes that others made and that come with the app: one on a line, in our format and by name.
const COLLECTION: &[u8] = include_bytes!("../../../assets/themes/collection.json.gz");

/// Those of our own, the usual one first.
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

/// The colours of tabs that go by a name, with their places in the palette. More of it would be
/// hard to tell apart, or could not be seen in a dark or in a light theme.
pub const TAB_COLORS: [(&str, u8); 6] = [("red", 1), ("yellow", 3), ("green", 2), ("cyan", 6), ("blue", 4), ("magenta", 5)];
/// Such colours by the name of a profile, and that of tabs without one.
pub type ProfileColors = std::collections::BTreeMap<Option<String>, ori_mux::TabColors>;
/// What a thin line needs to be seen (WCAG 2.1, 1.4.11).
const SEEN: f64 = 3.0;

/// The colour of a tab as it is kept: one of the names, which follow the theme, or `#rrggbb`.
pub fn tab_color(said: &str) -> Option<String> {
    let said = said.trim().to_ascii_lowercase();
    if TAB_COLORS.iter().any(|c| c.0 == said) {
        return Some(said);
    }
    let [r, g, b] = said.starts_with('#').then(|| ori_theme::color::parse(&said))??.rgb;
    Some(format!("#{r:02x}{g:02x}{b:02x}"))
}

/// The same for one that somebody gave to a tab or a group. None for an empty text, which takes
/// the colour away.
pub fn given_color(said: &str) -> anyhow::Result<Option<String>> {
    let said = said.trim();
    let color = tab_color(said);
    if color.is_none() && !said.is_empty() {
        anyhow::bail!("Unknown tab color \"{said}\". Use {}, or a hex code such as #33aa55.", TAB_COLORS.map(|c| c.0).join(", "));
    }
    Ok(color)
}

/// The colours that a tab has of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Worn {
    pub stripe: Option<Rgb>,
    pub back: Option<Rgb>,
    pub text: Option<Rgb>,
}

/// What a tab is drawn with in the state that it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dress {
    pub fill: Rgba,
    pub title: Rgba,
    pub stripe: Option<Rgba>,
    /// For everything else in it. All of these are seen on its ground.
    pub colors: Chrome,
}

/// How much of its own ground a tab shows under the pointer, and how much at rest. The active one
/// shows all of it, so that it stands out among others of the same colour.
const UNDER_POINTER: f64 = 0.55;
const AT_REST: f64 = 0.35;

impl Dress {
    pub fn new(chrome: &Chrome, worn: &Worn, active: bool, hovered: bool) -> Self {
        let (plain, title, much) = match (active, hovered) {
            (true, _) => (chrome.base, chrome.text_bright, 1.0),
            (false, true) => (chrome.hover, chrome.text, UNDER_POINTER),
            (false, false) => (chrome.surface, chrome.text_muted, AT_REST),
        };
        if worn.back.is_none() && worn.text.is_none() {
            return Self { fill: plain, title, stripe: worn.stripe.map(opaque), colors: *chrome };
        }
        let ground = worn.back.map_or(rgb(plain), |back| ori_theme::color::mix(rgb(plain), back, much));
        // Checked against what is behind it in this very state, as a ground that fades may leave
        // a text behind that suited the full one.
        let read = |ink: Rgba| opaque(seen(rgb(ink), ground, READABLE));
        let colors = Chrome {
            text: read(chrome.text),
            text_muted: read(chrome.text_muted),
            text_bright: read(chrome.text_bright),
            accent: read(chrome.accent),
            danger: read(chrome.danger),
            ..*chrome
        };
        Self { fill: opaque(ground), title: read(worn.text.map_or(title, opaque)), stripe: worn.stripe.map(|stripe| opaque(seen(stripe, ground, SEEN))), colors }
    }
}

fn rgb([r, g, b, _]: Rgba) -> Rgb {
    [r, g, b]
}

/// As `legible`, but one in the very colour of its ground is moved too. Programs hide text that
/// way on purpose, while here it only happens when two choices meet.
fn seen(ink: Rgb, ground: Rgb, least: f64) -> Rgb {
    let [r, g, b] = ink;
    legible(if ink == ground { [r ^ 1, g, b] } else { ink }, ground, least)
}

impl Theme {
    /// What such a colour is in this theme. One by name is moved until it is seen on every
    /// ground that a tab has. One by number is as it was asked for.
    pub fn of_tab(&self, said: &str) -> Option<Rgb> {
        let Some((_, index)) = TAB_COLORS.iter().find(|c| c.0 == said) else { return ori_theme::color::parse(said).map(|c| c.rgb) };
        let grounds = [self.chrome.base, self.chrome.surface, self.chrome.hover].map(|[r, g, b, _]| [r, g, b]);
        self.color(Slot::Indexed(*index)).map(|color| grounds.into_iter().fold(color, |color, ground| legible(color, ground, SEEN)))
    }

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
        // Only there if the terminal that the scheme is from would show it. What the person sets
        // comes later and so counts more.
        let bold = scheme.extras.get("bold_text").map(|c| (Slot::Style(Style::Bold), *c));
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
        Self { terminal: slots.into_iter().chain(first).chain(more).chain(selected).chain(under).chain(bold).chain(around).collect(), chrome, found }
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

/// What stands beside a scheme's name in a list.
pub fn shade_title(shade: Shade) -> &'static str {
    if shade == Shade::Light { "Light" } else { "Dark" }
}

/// The text of `COLLECTION`, which is unpacked for each use and not kept.
fn collection() -> String {
    let mut text = String::new();
    GzDecoder::new(COLLECTION).read_to_string(&mut text).expect("a test unpacks it");
    text
}

/// The name in a line of it and the shade, which come first and in this order.
fn heading(line: &str) -> (String, Shade) {
    let line = line.strip_prefix("{\"name\":").unwrap_or_default();
    let mut words = serde_json::Deserializer::from_str(line).into_iter::<String>();
    let name = words.next().and_then(Result::ok).unwrap_or_default();
    let light = line[words.byte_offset()..].starts_with(",\"variant\":\"light\"");
    (name, if light { Shade::Light } else { Shade::Dark })
}

fn scheme_of(line: &str) -> Option<Scheme> {
    Some(ori_theme::import_as(Format::OriTerm, None, line.as_bytes()).ok()?.swap_remove(0))
}

/// The schemes of others that come with the app, by name, with their shades. A file of the
/// person's with such a name counts before it.
pub fn shipped_names() -> Vec<(String, Shade)> {
    collection().lines().map(heading).collect()
}

/// The same with all of their colors.
pub fn shipped() -> Vec<Scheme> {
    collection().lines().filter_map(scheme_of).collect()
}

fn shipped_as(name: &str) -> Option<Scheme> {
    collection().lines().find(|line| heading(line).0.eq_ignore_ascii_case(name)).and_then(scheme_of)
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

/// Whether the first scheme in a file is light. Our own format says so in a word, and the colors of
/// hundreds of files are not looked at for it.
pub fn shade_of(path: &Path) -> Option<Shade> {
    #[derive(serde::Deserialize)]
    struct Told {
        variant: String,
    }
    let ours = path.extension().is_some_and(|e| e == "json") && std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= ori_theme::MOST_BYTES as u64);
    let told = ours.then(|| serde_json::from_slice::<Told>(&std::fs::read(path).ok()?).ok()).flatten();
    match told.as_ref().map(|t| t.variant.as_str()) {
        Some("light") => Some(Shade::Light),
        Some("dark") => Some(Shade::Dark),
        _ => Some(read(path, None).ok()?[0].shade),
    }
}

/// The scheme of a name: ours, the first in the file at that path, or in one in the
/// directory whose name without its ending is the same but for its case, or else one that comes
/// with the app. With the file it came from.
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
        let Some(file) = files.filter(same).min() else {
            let shipped = shipped_as(name).map(|scheme| (scheme, None));
            return shipped.ok_or_else(|| format!("Color scheme \"{name}\" was not found in the folder \"{}\". Check the name or add it there.", directory.display()));
        };
        file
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
    fn every_scheme_that_comes_along_is_whole_and_has_a_name_of_its_own() {
        let (names, all) = (shipped_names(), shipped());
        assert!(names.len() > 500 && names.len() == all.len());
        let lower: Vec<String> = names.iter().map(|n| n.0.to_lowercase()).collect();
        assert!(lower.is_sorted());
        let one: std::collections::HashSet<&String> = lower.iter().collect();
        assert_eq!(one.len(), names.len(), "two have the same name");
        for ((name, shade), scheme) in names.iter().zip(&all) {
            assert_eq!((name, *shade, &scheme.notes), (&scheme.name, scheme.shade, &vec![]), "{name}");
            assert!(!is_built_in(name) && !name.is_empty() && name.trim() == name && !name.contains(['/', '\\']), "{name}");
            let light = ori_theme::color::luminance(scheme.background) > ori_theme::color::luminance(scheme.foreground);
            assert_eq!(light, *shade == Shade::Light, "{name}");
            assert_eq!(Theme::from(scheme).color(Slot::Style(Style::Bold)), None, "{name}");
        }
        for known in ["Dracula", "Nord", "Gruvbox Dark", "Solarized Dark", "Solarized Light", "TokyoNight", "Catppuccin Mocha", "Rose Pine", "One Half Light"] {
            assert!(names.iter().any(|n| n.0 == known), "{known}");
        }
    }

    /// What their makers chose stays as it is, so only what nobody could read is refused. The
    /// person can have more by the setting for the least contrast.
    #[test]
    fn text_can_be_read_on_every_scheme_that_comes_along() {
        for scheme in shipped() {
            let contrast = |ground| ori_theme::color::contrast(scheme.foreground, ground);
            assert!(contrast(scheme.background) >= 2.6, "{}: {:.2}", scheme.name, contrast(scheme.background));
            let c = Theme::from(&scheme).chrome;
            for ink in [c.text, c.text_muted, c.text_bright, c.accent, c.danger] {
                for ground in [c.base, c.surface, c.hover] {
                    assert!(ori_theme::color::contrast(rgb(ink), rgb(ground)) >= READABLE - 0.01, "{}: {ink:?} on {ground:?}", scheme.name);
                }
            }
        }
    }

    #[test]
    fn a_theme_finds_its_light_half() {
        let all = ["Paper", "Paper Light", "paper light 2", "Ink Dark", "INK LIGHT"].map(String::from);
        assert_eq!(["paper", "Paper Dark", "ink dark", "Ink", "Paper Light", "Stone"].map(|n| light_half(n, &all).map(String::as_str)), [Some("Paper Light"), Some("Paper Light"), Some("INK LIGHT"), Some("INK LIGHT"), None, None]);
    }

    #[test]
    fn a_colour_of_a_tab_is_kept_as_one_of_the_names_or_by_its_number() {
        for (said, kept) in [("red", "red"), (" Blue ", "blue"), ("#3a5", "#33aa55"), ("#33AA55", "#33aa55")] {
            assert_eq!(tab_color(said).as_deref(), Some(kept), "{said}");
        }
        for wrong in ["", "#", "#12345", "pink", "rgb:11/22/33", "33aa55", "\u{202e}red"] {
            assert_eq!(tab_color(wrong), None, "{wrong}");
        }
        assert_eq!((given_color(" ").unwrap(), given_color("Red").unwrap()), (None, Some("red".into())));
        let refused = given_color("pink").unwrap_err().to_string();
        assert!(["\"pink\"", "red, yellow, green, cyan, blue, magenta", "#33aa55"].iter().all(|said| refused.contains(said)), "{refused}");
    }

    #[test]
    fn tabs_of_every_named_colour_are_seen_and_told_apart_in_the_themes_of_ours() {
        for (name, _) in BUILT_IN {
            let theme = Theme::from(&built_in(name).unwrap());
            let all = TAB_COLORS.map(|c| theme.of_tab(c.0).unwrap());
            for (at, color) in all.iter().enumerate() {
                for ground in [theme.chrome.base, theme.chrome.surface, theme.chrome.hover] {
                    assert!(ori_vt::palette::contrast(*color, [ground[0], ground[1], ground[2]]) >= SEEN - 0.01, "{}", TAB_COLORS[at].0);
                }
                for (beside, other) in all.iter().enumerate().skip(at + 1) {
                    let apart: i32 = color.iter().zip(other).map(|(a, b)| (i32::from(*a) - i32::from(*b)).pow(2)).sum();
                    assert!(apart > 45 * 45, "{} and {}: {color:?} {other:?}", TAB_COLORS[at].0, TAB_COLORS[beside].0);
                }
            }
        }
        assert_eq!(Theme::built_in().of_tab("#010203"), Some([1, 2, 3]), "a number is as it was asked for");
    }

    #[test]
    fn everything_in_a_tab_is_seen_on_any_ground_in_every_state() {
        let contrast = |ink: Rgba, ground: Rgba| ori_vt::palette::contrast(rgb(ink), rgb(ground));
        for name in built_in_names() {
            let theme = Theme::from(&built_in(name).unwrap());
            let chrome = theme.chrome;
            let steps = [0, 64, 128, 192, 255];
            let mut grounds: Vec<Rgb> = steps.into_iter().flat_map(|r| steps.into_iter().flat_map(move |g| steps.into_iter().map(move |b| [r, g, b]))).collect();
            grounds.extend(TAB_COLORS.iter().filter_map(|c| theme.of_tab(c.0)));
            grounds.extend([chrome.base, chrome.surface, chrome.hover, chrome.accent, chrome.danger].map(rgb));
            for back in grounds {
                for (active, hovered) in [(true, false), (false, true), (false, false)] {
                    // The last one is the ground itself, which nobody could read.
                    for text in [None, Some([255; 3]), Some([0; 3]), Some([200, 30, 30]), Some(back)] {
                        let dress = Dress::new(&chrome, &Worn { stripe: Some(back), back: Some(back), text }, active, hovered);
                        let c = dress.colors;
                        for ink in [dress.title, c.text, c.text_muted, c.text_bright, c.accent, c.danger] {
                            assert!(contrast(ink, dress.fill) >= READABLE, "{name}: {ink:?} on {:?}, chosen {text:?} on {back:?}", dress.fill);
                        }
                        assert!(contrast(dress.stripe.unwrap(), dress.fill) >= SEEN, "{name}: the stripe on {back:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_tab_without_a_ground_or_text_of_its_own_looks_as_ever() {
        let chrome = Theme::built_in().chrome;
        let worn = Worn { stripe: Some([1, 2, 3]), ..Worn::default() };
        for (active, hovered, fill, title) in [(true, false, chrome.base, chrome.text_bright), (true, true, chrome.base, chrome.text_bright), (false, true, chrome.hover, chrome.text), (false, false, chrome.surface, chrome.text_muted)] {
            assert_eq!(Dress::new(&chrome, &worn, active, hovered), Dress { fill, title, stripe: Some([1, 2, 3, 255]), colors: chrome });
        }
    }

    #[test]
    fn of_tabs_with_one_ground_the_active_one_shows_the_most_of_it() {
        for name in built_in_names() {
            let theme = Theme::from(&built_in(name).unwrap());
            for (said, _) in TAB_COLORS {
                let back = theme.of_tab(said).unwrap();
                let far = |active, hovered| {
                    let fill = rgb(Dress::new(&theme.chrome, &Worn { back: Some(back), ..Worn::default() }, active, hovered).fill);
                    fill.iter().zip(back).map(|(a, b)| i32::from(a.abs_diff(b))).sum::<i32>()
                };
                let (active, under, rest) = (far(true, false), far(false, true), far(false, false));
                assert!(active == 0 && under > 20 && rest > under + 20, "{name}, {said}: {active} {under} {rest}");
            }
        }
    }

    #[test]
    fn our_own_schemes_give_bold_text_no_colour() {
        for name in built_in_names() {
            assert_eq!(Theme::from(&built_in(name).unwrap()).color(Slot::Style(Style::Bold)), None, "{name}");
        }
    }

    #[test]
    fn bold_text_has_the_colour_of_a_scheme_only_where_its_own_terminal_shows_it() {
        let alacritty = "[colors.primary]\nforeground = '#c8d0e0'\nbackground = '#101820'\nbright_foreground = '#ffee00'\n";
        let rio = "[colors]\nforeground = '#c8d0e0'\nbackground = '#101820'\nlight-foreground = '#ffee00'\n";
        let contour = "color_schemes:\n  mine:\n    default: { foreground: '#c8d0e0', background: '#101820', bright_foreground: '#ffee00' }\n";
        let termframe = "[theme.colors]\nforeground = '#c8d0e0'\nbackground = '#101820'\nbright-foreground = '#ffee00'\n";
        let gnome = "[:one]\nforeground-color='#c8d0e0'\nbackground-color='#101820'\nbold-color='#ffee00'\n";
        let tilix = |more: &str| format!("{{ \"foreground-color\": \"#c8d0e0\", \"background-color\": \"#101820\", \"bold-color\": \"#ffee00\"{more} }}");
        let xfce = "[Scheme]\nColorForeground=#c8d0e0\nColorBackground=#101820\nColorBold=#ffee00\n";
        let mintty = "ForegroundColour=200,208,224\nBackgroundColour=16,24,32\nBoldColour=255,238,0\n";
        let putty = "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Mine]\n\"Colour0\"=\"200,208,224\"\n\"Colour1\"=\"255,238,0\"\n\"Colour2\"=\"16,24,32\"\n";
        let konsole = "[Foreground]\nColor=200,208,224\n[Background]\nColor=16,24,32\n[ForegroundIntense]\nColor=255,238,0\n";
        let xterm = "XTerm*foreground: #c8d0e0\nXTerm*background: #101820\nXTerm*colorBD: #ffee00\n";
        let iterm = |more: &str| {
            let color = |name: &str, [r, g, b]: Rgb| {
                let part = |n: &str, v: u8| format!("<key>{n} Component</key><real>{}</real>", f64::from(v) / 255.0);
                format!("<key>{name} Color</key><dict>{}{}{}</dict>", part("Red", r), part("Green", g), part("Blue", b))
            };
            format!("<?xml version=\"1.0\"?><plist version=\"1.0\"><dict>{}{}{}{more}</dict></plist>", color("Foreground", [200, 208, 224]), color("Background", [16, 24, 32]), color("Bold", [255, 238, 0]))
        };
        let plus = |text: &str, more: &str| format!("{text}{more}");
        for (format, text, shown) in [
            (Format::Alacritty, plus(alacritty, ""), false),
            (Format::Alacritty, plus(alacritty, "[colors]\ndraw_bold_text_with_bright_colors = true\n"), true),
            (Format::Alacritty, plus(alacritty, "[colors]\ndraw_bold_text_with_bright_colors = false\n"), false),
            (Format::Rio, plus(rio, ""), false),
            (Format::Rio, format!("draw-bold-text-with-light-colors = true\n{rio}"), true),
            (Format::Contour, plus(contour, ""), false),
            (Format::Contour, plus(contour, "profiles:\n  main:\n    draw_bold_text_with_bright_colors: true\n"), true),
            (Format::Termframe, plus(termframe, ""), false),
            (Format::Termframe, plus(termframe, "[rendering]\nbold-is-bright = true\n"), true),
            (Format::GnomeTerminal, plus(gnome, ""), false),
            (Format::GnomeTerminal, plus(gnome, "bold-color-same-as-fg=true\n"), false),
            (Format::GnomeTerminal, plus(gnome, "bold-color-same-as-fg=false\n"), true),
            (Format::GnomeTerminal, plus(gnome, "[:two]\nbold-color-same-as-fg=false\n"), false),
            (Format::Tilix, tilix(""), false),
            (Format::Tilix, tilix(", \"use-bold-color\": false"), false),
            (Format::Tilix, tilix(", \"use-bold-color\": true"), true),
            (Format::Xfce, plus(xfce, ""), false),
            (Format::Xfce, plus(xfce, "ColorBoldUseDefault=FALSE\n"), true),
            (Format::Mintty, plus(mintty, ""), true),
            (Format::Mintty, plus(mintty, "BoldAsColour=no\n"), false),
            (Format::Putty, plus(putty, ""), true),
            (Format::Putty, plus(putty, "\"BoldAsColour\"=dword:00000000\n"), false),
            (Format::Putty, plus(putty, "\"BoldAsColour\"=dword:00000002\n"), true),
            (Format::Konsole, plus(konsole, ""), true),
            (Format::Ghostty, "foreground = #c8d0e0\nbackground = #101820\nbold-color = #ffee00\n".into(), true),
            (Format::Ghostty, "foreground = #c8d0e0\nbackground = #101820\nbold-color = bright\n".into(), false),
            (Format::ITerm2, iterm(""), true),
            (Format::ITerm2, iterm("<key>Use Bright Bold</key><false/>"), false),
            (Format::Remmina, "[colors]\nforeground = #c8d0e0\nbackground = #101820\nforeground_bold = #ffee00\n".into(), true),
            (Format::Xresources, plus(xterm, ""), false),
            (Format::Xresources, plus(xterm, "XTerm*colorBDMode: true\n"), true),
            (Format::Xresources, xterm.replace("XTerm", "URxvt"), true),
        ] {
            let schemes = ori_theme::import_as(format, None, text.as_bytes()).unwrap_or_else(|e| panic!("{}: {e}", format.label()));
            let bold = |scheme: &Scheme| Theme::from(scheme).color(Slot::Style(Style::Bold));
            assert_eq!(schemes[0].foreground, [200, 208, 224], "{}: {text}", format.label());
            assert_eq!(bold(&schemes[0]), shown.then_some([255, 238, 0]), "{}: {text}", format.label());
            // It stays so in the file that is made of it.
            let again = ori_theme::import_as(Format::OriTerm, None, ori_theme::export(&schemes[0]).as_bytes()).unwrap();
            assert_eq!(bold(&again[0]), bold(&schemes[0]), "{}", format.label());
        }
    }
}
