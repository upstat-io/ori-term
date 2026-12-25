//! Colours that programs set, ask for and take back.

use super::super::{Event, Machine};
use crate::palette::{self, Own, Palette, Rgb, Slot, Style};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use std::fmt::Write;

/// Longer than any name of a colour that some terminal has.
const MAX_KEY: usize = 128;

/// The names that kitty has for colours other than those with a number.
const KEYS: [(&str, Slot); 21] = [
    ("foreground", Slot::Foreground),
    ("background", Slot::Background),
    ("selection_background", Slot::SelectionBackground),
    ("selection_foreground", Slot::SelectionForeground),
    ("cursor", Slot::Cursor),
    ("cursor_text", Slot::CursorText),
    ("visual_bell", Slot::VisualBell),
    ("transparent_background_color1", Slot::Clear(1)),
    ("transparent_background_color2", Slot::Clear(2)),
    ("transparent_background_color3", Slot::Clear(3)),
    ("transparent_background_color4", Slot::Clear(4)),
    ("transparent_background_color5", Slot::Clear(5)),
    ("transparent_background_color6", Slot::Clear(6)),
    ("transparent_background_color7", Slot::Clear(7)),
    ("url_color", Slot::Link),
    ("scrollbar_handle_color", Slot::ScrollbarHandle),
    ("scrollbar_track_color", Slot::ScrollbarTrack),
    ("active_tab_foreground", Slot::ActiveTabText),
    ("active_tab_background", Slot::ActiveTabBack),
    ("inactive_tab_foreground", Slot::TabText),
    ("inactive_tab_background", Slot::TabBack),
];

fn keyed(key: &str) -> Option<Slot> {
    // Integer parsing would accept a sign.
    if key.bytes().all(|b| b.is_ascii_digit()) {
        return key.parse().ok().map(Slot::Indexed);
    }
    KEYS.iter().find(|(name, _)| *name == key).map(|(_, slot)| *slot)
}

/// Those that OSC 4 numbers: the palette, and after it the colours of styles.
fn numbered(index: u16) -> Option<Slot> {
    match index {
        0..=255 => Some(Slot::Indexed(index as u8)),
        _ => styled(index - 256),
    }
}

fn styled(index: u16) -> Option<Slot> {
    Style::ALL.get(index as usize).map(|&style| Slot::Style(style))
}

/// What brings the colours of a new terminal to these, with those that were saved if wanted.
pub(in crate::terminal) fn again(palette: &Palette, saved: bool, out: &mut String) {
    let (own, kept, pushed) = palette.state();
    let nothing = Own::default();
    let mut now = &nothing;
    for (place, kept) in kept.iter().enumerate().filter(|_| saved) {
        let Some(kept) = kept else { continue };
        change(now, kept, out);
        now = kept;
        if place < pushed {
            out.push_str("\x1b]30001\x07");
        } else if place < Palette::NUMBERED {
            let _ = write!(out, "\x1b[{}#P", place + 1);
        }
    }
    change(now, own, out);
    for (part, value) in ["red", "green", "blue"].iter().zip(palette.tab().into_iter().flatten()) {
        let _ = write!(out, "\x1b]6;1;bg;{part};brightness;{value}\x07");
    }
}

fn change(from: &Own, to: &Own, out: &mut String) {
    for slot in from.colors.keys().filter(|slot| !to.colors.contains_key(slot)) {
        let _ = match *slot {
            Slot::Style(style) => write!(out, "\x1b]105;{}\x07", style as u8),
            slot => match number_of(slot) {
                Some(number) => write!(out, "\x1b]{}\x07", number + 100),
                None => write!(out, "\x1b]21;{}\x07", key_of(slot)),
            },
        };
    }
    for (&slot, tint) in to.colors.iter().filter(|(slot, tint)| from.colors.get(slot) != Some(tint)) {
        let color = tint.map_or(String::new(), |t| palette::format_short(t.rgb));
        let _ = match slot {
            Slot::Style(style) => write!(out, "\x1b]5;{};{color}\x07", style as u8),
            slot => match number_of(slot) {
                Some(number) => write!(out, "\x1b]{number};{color}\x07"),
                None => {
                    let opacity = tint.filter(|t| t.opacity < 255).map_or(String::new(), |t| format!("@{:.3}", t.opacity as f64 / 255.0));
                    write!(out, "\x1b]21;{}={color}{opacity}\x07", key_of(slot))
                }
            },
        };
    }
    for style in Style::ALL {
        let off = |own: &Own| own.styles_off >> style as u8 & 1;
        if off(from) != off(to) {
            let _ = write!(out, "\x1b]6;{};{}\x07", style as u8, 1 - off(to));
        }
    }
}

/// Of those that have no name.
fn number_of(slot: Slot) -> Option<u16> {
    let named = KEYS.iter().any(|(_, own)| *own == slot);
    Slot::NUMBERED.iter().find(|(_, own)| *own == slot && !named).map(|(number, _)| *number)
}

fn key_of(slot: Slot) -> String {
    match slot {
        Slot::Indexed(index) => index.to_string(),
        slot => KEYS.iter().find(|(_, own)| *own == slot).map_or(String::new(), |(key, _)| key.to_string()),
    }
}

impl Machine {
    /// Colours by their numbers, in pairs.
    pub(super) fn set_indexed(&mut self, rest: &str, bell: bool) {
        let mut parts = rest.split(';');
        while let (Some(index), Some(spec)) = (parts.next(), parts.next()) {
            // iTerm2 has the usual ones here too, but only to be asked for.
            let usual = [("-1", Slot::Foreground), ("-2", Slot::Background)].into_iter().find(|u| u.0 == index && spec == "?");
            if let Some((_, slot)) = usual {
                self.color(slot, spec, &format!("4;{index}"), bell);
            } else if let Some((index, slot)) = index.parse().ok().and_then(|i| Some((i, numbered(i)?))) {
                self.color(slot, spec, &format!("4;{index}"), bell);
            }
        }
    }

    /// XTPUSHCOLORS, XTPOPCOLORS and XTREPORTCOLORS: all colours at once, on a stack or in a
    /// place of it with a number.
    #[cold]
    pub(in crate::terminal) fn saved_colors(&mut self, place: u16, what: u8) {
        match (what, place) {
            (b'P', 0) => self.palette.push(),
            (b'P', place) => self.palette.save_at(place.into()),
            (b'R', _) => {
                let (top, held) = self.palette.places();
                self.reply(format!("\x1b[?{top};{held}#Q"));
            }
            (_, place) => {
                if place == 0 { self.palette.pop() } else { self.palette.load_from(place.into()) }
                self.events.push(Event::PaletteChanged);
            }
        }
    }

    pub(super) fn set_styles(&mut self, rest: &str, bell: bool) {
        let mut parts = rest.split(';');
        while let (Some(index), Some(spec)) = (parts.next(), parts.next()) {
            if let Some((index, slot)) = index.parse().ok().and_then(|i| Some((i, styled(i)?))) {
                self.color(slot, spec, &format!("5;{index}"), bell);
            }
        }
    }

    /// Further values set the slots that follow.
    pub(super) fn set_named(&mut self, first: &str, rest: &str, bell: bool) {
        let first: u16 = first.parse().unwrap_or(0);
        for (number, spec) in (first..=19).zip(rest.split(';')) {
            if let Some(slot) = Slot::from_osc(number) {
                self.color(slot, spec, &number.to_string(), bell);
            }
        }
    }

    pub(super) fn reset_indexed(&mut self, rest: &str) {
        if rest.is_empty() {
            self.palette.reset_indexed();
        }
        rest.split(';').filter_map(|i| numbered(i.parse().ok()?)).for_each(|slot| self.palette.reset(slot));
        self.events.push(Event::PaletteChanged);
    }

    pub(super) fn reset_styles(&mut self, rest: &str) {
        if rest.is_empty() {
            self.palette.reset_styles();
        }
        rest.split(';').filter_map(|i| styled(i.parse().ok()?)).for_each(|slot| self.palette.reset(slot));
        self.events.push(Event::PaletteChanged);
    }

    pub(super) fn reset_named(&mut self, number: &str) {
        if let Some(slot) = number.parse::<u16>().ok().and_then(|n| Slot::from_osc(n.checked_sub(100)?)) {
            self.palette.reset(slot);
            self.events.push(Event::PaletteChanged);
        }
    }

    /// OSC 6, which xterm has for the colours of styles, and iTerm2 for that of the tab.
    /// Says whether it is either: others name the file that is open.
    pub(super) fn tab_or_styles(&mut self, rest: &str) -> bool {
        let parts: Vec<&str> = rest.split(';').collect();
        match parts[..] {
            ["1", "bg", "*", "default"] => self.palette.set_tab(None),
            ["1", "bg", part, "brightness", value] => {
                let part = ["red", "green", "blue"].iter().position(|p| *p == part);
                let (Some(part), Ok(value)) = (part, value.parse()) else { return true };
                let mut color = self.palette.tab().unwrap_or_default();
                color[part] = value;
                self.palette.set_tab(Some(color));
            }
            _ => return self.use_styles(rest),
        }
        self.events.push(Event::PaletteChanged);
        true
    }

    /// Whether the colours of styles are used, in pairs of a number and that.
    pub(super) fn use_styles(&mut self, rest: &str) -> bool {
        let numbers: Option<Vec<u16>> = rest.split(';').map(|n| n.parse().ok()).collect();
        let Some(numbers) = numbers.filter(|n| n.len() >= 2) else { return false };
        for pair in numbers.chunks_exact(2) {
            if let Some(&style) = Style::ALL.get(pair[0] as usize) {
                self.palette.use_style(style, pair[1] != 0);
            }
        }
        self.events.push(Event::PaletteChanged);
        true
    }

    /// `P`, a letter or digit for what has the colour, and six digits: iTerm2's own way, which
    /// the console of Linux has without an end. Says whether it is that.
    pub(super) fn set_in_short(&mut self, data: &[u8]) -> bool {
        let Some((&what, digits)) = data.strip_prefix(b"P").and_then(|d| d.split_first()) else { return false };
        let slot = match what.to_ascii_lowercase() {
            digit @ (b'0'..=b'9' | b'a'..=b'f') => Slot::Indexed((digit as char).to_digit(16).unwrap_or(0) as u8),
            b'g' => Slot::Foreground,
            b'h' => Slot::Background,
            b'i' => Slot::Style(Style::Bold),
            b'j' => Slot::SelectionBackground,
            b'k' => Slot::SelectionForeground,
            b'l' => Slot::Cursor,
            b'm' => Slot::CursorText,
            _ => return false,
        };
        let digits = std::str::from_utf8(digits).ok().filter(|d| d.len() == 6);
        let Some(color) = digits.and_then(|d| palette::parse(&format!("#{d}"))) else { return false };
        self.palette.set(slot, color);
        self.events.push(Event::PaletteChanged);
        true
    }

    /// OSC 21, by which kitty has all of them under their names. What it is asked is answered
    /// in one piece.
    pub(super) fn control_colors(&mut self, rest: &str, bell: bool) {
        let (mut answer, mut changed) = (String::new(), false);
        for field in rest.split(';').filter(|f| !f.is_empty()) {
            let (key, value) = field.split_once('=').map_or((field, None), |(key, value)| (key, Some(value)));
            let Some(slot) = keyed(key) else {
                // Whatever a program wrote must not come back to it as typed, so it is in
                // letters that mean nothing to a shell.
                if value == Some("?") && key.len() <= MAX_KEY {
                    let _ = write!(answer, ";unknown={}", STANDARD_NO_PAD.encode(key));
                }
                continue;
            };
            match value {
                Some("?") => {
                    let _ = write!(answer, ";{key}={}", self.shown(slot));
                    continue;
                }
                None => self.palette.reset(slot),
                Some("") => self.palette.follow(slot),
                Some(spec) => match palette::parse_tint(spec) {
                    Some(tint) => self.palette.set(slot, tint),
                    None => continue,
                },
            }
            changed |= !slot.is_fixed();
        }
        if changed {
            self.events.push(Event::PaletteChanged);
        }
        if !answer.is_empty() {
            self.reply(format!("\x1b]21{answer}{}", end(bell)));
        }
    }

    /// As kitty tells it: with the opacity only where there can be one, and nothing if it
    /// has no colour of its own.
    fn shown(&self, slot: Slot) -> String {
        let Some(tint) = self.palette.tint(slot) else { return String::new() };
        let color = palette::format_short(tint.rgb);
        if matches!(slot, Slot::Clear(_)) && tint.opacity < 255 { format!("{color}@{:.3}", tint.opacity as f64 / 255.0) } else { color }
    }

    fn color(&mut self, slot: Slot, spec: &str, name: &str, bell: bool) {
        if spec == "?" {
            // Nobody waits in vain: what has none is told as what is shown in its place.
            let color: Rgb = self.palette.told(slot).unwrap_or_default();
            self.reply(format!("\x1b]{name};{}{}", palette::format(color), end(bell)));
        } else if let Some(color) = palette::parse(spec) {
            self.palette.set(slot, color);
            self.events.push(Event::PaletteChanged);
        }
    }
}

/// An answer ends as the question did.
fn end(bell: bool) -> &'static str {
    if bell { "\x07" } else { "\x1b\\" }
}
