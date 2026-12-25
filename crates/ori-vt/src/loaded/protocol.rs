//! The Glyph Protocol 1.22: `APC 25a1 ; verb ; key=value ... ; payload ST`. Of its formats
//! `vg` is taken, which is the one it recommends and the only one that is text.

use super::paths::{self, Color, Layer, Refusal};
use super::{Store, slot};

/// What every message begins with.
pub const START: &str = "25a1;";
const LONGEST: usize = 32 << 10;
/// All fields before the outline. The longest that the protocol knows are a tenth of it.
const KEYS: usize = 4 << 10;

/// An outline, checked when it came and kept as what it was sent as. It is read again when an
/// image is made of it, so nothing that is held is larger than what a program sent for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Paths {
    pub(super) text: Box<str>,
    /// Its own numbers: the least of each, and the width and height.
    pub view: [f32; 4],
    pub fit: Fit,
    /// Across and down.
    pub align: [Place; 2],
    pub inks: Inks,
}

/// Which colours there are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Inks {
    /// That of the text alone, so that one image does for all of them.
    Text,
    Own,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    Contain,
    Cover,
    Stretch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Start,
    Center,
    End,
}

const FITS: [(&str, Fit); 3] = [("contain", Fit::Contain), ("cover", Fit::Cover), ("stretch", Fit::Stretch)];
const PLACES: [(&str, Place); 3] = [("start", Place::Start), ("center", Place::Center), ("end", Place::End)];

fn named<T: Copy>(names: &[(&str, T)], name: &str) -> Option<T> {
    names.iter().find(|n| n.0 == name).map(|n| n.1)
}

fn name_of<T: Copy + PartialEq>(names: &[(&'static str, T)], value: T) -> &'static str {
    names.iter().find(|n| n.1 == value).map_or("", |n| n.0)
}

fn get<'a>(fields: &[&'a str], key: &str) -> Option<&'a str> {
    fields.iter().find_map(|field| field.split_once('=').filter(|(k, _)| *k == key).map(|(_, value)| value))
}

/// Why nothing was loaded, in the words of the protocol.
type Reason = &'static str;
const MALFORMED: Reason = "malformed_payload";

impl Paths {
    /// Reads the placement and the outline, and whether it is two cells wide.
    pub(super) fn read(keys: &[&str], outline: &[u8]) -> Result<(Self, bool), Reason> {
        let wide = match get(keys, "width") {
            None | Some("1") => false,
            Some("2") => true,
            Some(_) => return Err(MALFORMED),
        };
        let view = get(keys, "vb").and_then(view).ok_or(MALFORMED)?;
        let fit = get(keys, "fit").map_or(Some(Fit::Contain), |f| named(&FITS, f)).ok_or(MALFORMED)?;
        let align = match get(keys, "align") {
            None => [Place::Center; 2],
            Some(both) => {
                let (across, down) = both.split_once(',').ok_or(MALFORMED)?;
                [named(&PLACES, across).ok_or(MALFORMED)?, named(&PLACES, down).ok_or(MALFORMED)?]
            }
        };
        if outline.len() > LONGEST {
            return Err("payload_too_large");
        }
        let text = std::str::from_utf8(outline).ok().filter(|t| t.bytes().all(|b| (b' '..=b'~').contains(&b))).ok_or(MALFORMED)?;
        let mut out = Self { text: text.into(), view, fit, align, inks: Inks::Text };
        let layers = out.checked().map_err(|refusal| match refusal {
            Refusal::Malformed => MALFORMED,
            Refusal::TooLarge => "outline_too_large",
        })?;
        let colors = || layers.iter().filter_map(|l| match &l.kind {
            paths::Kind::Fill { paint, .. } | paths::Kind::Stroke { paint, .. } => Some(paint),
            paths::Kind::Clip { .. } => None,
        });
        let any = |own: bool| colors().any(|p| p.colors().any(|c| matches!(c, Color::Fixed(_)) == own));
        out.inks = match (any(true), any(false)) {
            (true, true) => Inks::Both,
            (true, false) => Inks::Own,
            _ => Inks::Text,
        };
        Ok((out, wide))
    }

    fn checked(&self) -> Result<Vec<Layer>, Refusal> {
        let [x, y, width, height] = self.view;
        // The side that fills the cell, which the limits are measured in.
        let unit = if self.fit == Fit::Contain { width.max(height) } else { width.min(height) };
        paths::layers(&self.text, [x, y], [width, height], unit)
    }

    /// All that there is to draw, from the back to the front.
    pub fn layers(&self) -> Vec<Layer> {
        self.checked().unwrap_or_default()
    }

    /// The placement and the outline as a program would send them.
    pub(super) fn told(&self, wide: bool) -> String {
        let [x, y, width, height] = self.view;
        let [across, down] = self.align.map(|a| name_of(&PLACES, a));
        let wide = if wide { 2 } else { 1 };
        format!("width={wide};vb={x},{y},{width},{height};fit={};align={across},{down};{}", name_of(&FITS, self.fit), self.text)
    }
}

fn view(text: &str) -> Option<[f32; 4]> {
    let view = paths::four(text)?;
    let [_, _, width, height] = view;
    let good = width > 0.0 && height > 0.0 && f64::from(width.max(height)) <= 4096.0 * f64::from(width.min(height)) && view.iter().all(|v| v.abs() <= 1e6);
    good.then_some(view)
}

/// The number of a character as a program wrote it, if it is one.
fn code(text: &str) -> Option<char> {
    let good = (1..=8).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit());
    char::from_u32(u32::from_str_radix(text, 16).ok().filter(|_| good)?)
}

/// Does what a message says, given without its `APC` and `ST`, and returns the answer to it in
/// the same way. The store is made with the first character that is loaded.
pub fn hear(store: &mut Option<Box<Store>>, body: &[u8]) -> Option<String> {
    let rest = body.strip_prefix(START.as_bytes())?;
    let end = rest.iter().position(|b| *b == b';');
    let (verb, rest) = end.map_or((rest, &[][..]), |end| (&rest[..end], &rest[end + 1..]));
    // One with too much in it is refused without a look at the rest of it.
    let known = if rest.len() > KEYS + LONGEST { &rest[..KEYS] } else { rest };
    let (keys, outline) = match known.iter().rposition(|b| *b == b';') {
        _ if verb != b"r" => (rest, &[][..]),
        Some(at) => (&rest[..at], &rest[at + 1..]),
        None => (&[][..], rest),
    };
    if keys.len() > KEYS {
        return None;
    }
    let fields: Vec<_> = std::str::from_utf8(keys).ok()?.split(';').collect();
    let answer = match verb {
        b"s" => "s;fmt=vg".to_owned(),
        b"q" => query(store.as_deref(), &fields),
        b"c" => finish('c', &fields, clear(store, &fields))?,
        b"r" => finish('r', &fields, register(store, &fields, outline))?,
        _ => return None,
    };
    Some(format!("{START}{answer}"))
}

/// The answer to a verb that changes something, unless the program wants none.
fn finish(verb: char, fields: &[&str], result: Result<(), Reason>) -> Option<String> {
    let wanted = match get(fields, "reply") {
        Some("0") => false,
        Some("2") => result.is_err(),
        _ => true,
    };
    let cp = get(fields, "cp").filter(|cp| code(cp).is_some()).map_or(String::new(), |cp| format!(";cp={cp}"));
    wanted.then(|| match result {
        Ok(()) => format!("{verb}{cp};status=0"),
        Err(reason) => format!("{verb}{cp};status=1;reason={reason}"),
    })
}

fn query(store: Option<&Store>, fields: &[&str]) -> String {
    match (get(fields, "cp"), get(fields, "grapheme")) {
        (Some(cp), None) if code(cp).is_some() => {
            let c = code(cp).unwrap_or_default();
            if slot(c).is_none() {
                // Which fonts there are is not for a program to know, nor known here.
                return format!("q;cp={};reason=unknown", cp.to_ascii_lowercase());
            }
            let status = if store.is_some_and(|s| s.at(c).is_some()) { "glossary" } else { "" };
            format!("q;cp={};status={status}", cp.to_ascii_lowercase())
        }
        (None, Some(all)) if all.split(',').take(33).map(code).collect::<Option<Vec<_>>>().is_some_and(|c| c.len() <= 32) => {
            format!("q;grapheme={};reason=unsupported", all.to_ascii_lowercase())
        }
        _ => "q;reason=malformed_query".to_owned(),
    }
}

fn slot_of(cp: &str) -> Result<usize, Reason> {
    code(cp).and_then(slot).ok_or("out_of_namespace")
}

fn clear(store: &mut Option<Box<Store>>, fields: &[&str]) -> Result<(), Reason> {
    let slot = get(fields, "cp").map(slot_of).transpose()?;
    if let Some(store) = store {
        store.clear(slot);
    }
    Ok(())
}

fn register(store: &mut Option<Box<Store>>, fields: &[&str], outline: &[u8]) -> Result<(), Reason> {
    let slot = slot_of(get(fields, "cp").unwrap_or(""))?;
    if get(fields, "fmt") != Some("vg") {
        return Err("unsupported_format");
    }
    let (paths, wide) = Paths::read(fields, outline)?;
    if store.get_or_insert_default().put(slot, paths, wide) { Ok(()) } else { Err("no_space") }
}
