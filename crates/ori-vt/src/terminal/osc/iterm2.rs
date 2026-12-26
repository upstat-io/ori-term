//! What iTerm2 has under its own number, OSC 1337, but for pictures and variables. What would
//! open, run, move or show something of the person's because any output says so is left out.

use crate::mode::Mode;
use super::super::base64::BASE64;
use super::super::notice::Notice;
use super::super::{CursorShape, Event, Machine};
use super::super::words::{Pairs, address, plain};
use super::MAX_NAME;
use crate::mode::Modes;
use crate::palette::{Rgb, Slot, Style, parse};
use base64::Engine;

/// Text for the clipboard that comes in parts, up to what one part could hold.
const MOST_COPIED: usize = 16 << 20;

/// What this terminal does, as the letters of iTerm2 say it: colours of 24 bits in both ways of
/// writing, writing to the clipboard, side margins, the mouse, all cursor styles, Unicode and
/// the version its widths are of, a stack of titles, pastes in brackets, focus, lines through
/// and over text, synchronized output, links, notifications, Sixel and progress. That letters of
/// ambiguous width are wide is only known once a terminal is there.
pub const FEATURES: &str = "T3CwLrMSc7UUw18Ts3BFGsGoSyHNoSxP";

const COLORS: [(&str, Slot); 26] = [
    ("fg", Slot::Foreground),
    ("bg", Slot::Background),
    ("bold", Slot::Style(Style::Bold)),
    ("underline", Slot::Style(Style::Underline)),
    ("selbg", Slot::SelectionBackground),
    ("selfg", Slot::SelectionForeground),
    ("curbg", Slot::Cursor),
    ("curfg", Slot::CursorText),
    ("black", Slot::Indexed(0)),
    ("red", Slot::Indexed(1)),
    ("green", Slot::Indexed(2)),
    ("yellow", Slot::Indexed(3)),
    ("blue", Slot::Indexed(4)),
    ("magenta", Slot::Indexed(5)),
    ("cyan", Slot::Indexed(6)),
    ("white", Slot::Indexed(7)),
    ("br_black", Slot::Indexed(8)),
    ("br_red", Slot::Indexed(9)),
    ("br_green", Slot::Indexed(10)),
    ("br_yellow", Slot::Indexed(11)),
    ("br_blue", Slot::Indexed(12)),
    ("br_magenta", Slot::Indexed(13)),
    ("br_cyan", Slot::Indexed(14)),
    ("br_white", Slot::Indexed(15)),
    // iTerm2 has a colour for links too, which here only the theme decides.
    ("link", Slot::Link),
    ("tab", Slot::TabBack),
];

/// What a shell told by iTerm2's commands that others need.
#[derive(Default)]
pub(super) struct Told {
    /// The machine it is on.
    host: Option<String>,
    copied: Option<(String, Vec<u8>)>,
}

fn decoded(text: &str) -> Option<String> {
    BASE64.decode(text).ok().map(|bytes| plain(&String::from_utf8_lossy(&bytes)))
}

impl Machine {
    /// Says whether it is one of these.
    pub(super) fn iterm2_command(&mut self, command: &str) -> bool {
        let (name, value) = command.split_once('=').unwrap_or((command, ""));
        match name {
            "SetMark" => self.mark_place(),
            "RemoteHost" => {
                let host = plain(value.rsplit_once('@').map_or(value, |(_, host)| host));
                self.shell.iterm2.host = (1..=MAX_NAME).contains(&host.len()).then_some(host);
            }
            "CurrentDir" => {
                let place = address(self.shell.iterm2.host.as_deref(), &plain(value));
                self.events.push(Event::Directory(place));
            }
            // It says which marks to expect, and they speak for themselves.
            "ShellIntegrationVersion" => {}
            "Copy" => self.copy(value),
            // macOS has more boards, for its own programs.
            "CopyToClipboard" => {
                self.copying = value.is_empty().then(String::new);
                self.modes.note(Modes::COPYING, value.is_empty());
            }
            "EndCopy" => {
                self.modes.note(Modes::COPYING, false);
                if let Some(text) = self.copying.take() {
                    self.events.push(Event::ClipboardWrite { selection: "c".into(), data: text.into_bytes() });
                }
            }
            "Capabilities" if value.is_empty() => {
                let wide = if self.ambiguous_wide { "Aw" } else { "" };
                self.reply(format!("\x1b]1337;Capabilities={FEATURES}{wide}\x1b\\"));
            },
            "ReportCellSize" if value.is_empty() => {
                let (width, height) = self.cell_size();
                self.reply(format!("\x1b]1337;ReportCellSize={height}.0;{width}.0\x1b\\"));
            }
            "CursorShape" => {
                let shape = match value {
                    "0" => CursorShape::Block,
                    "1" => CursorShape::Bar,
                    "2" => CursorShape::Underline,
                    _ => return true,
                };
                // It says nothing of blinking, which stays as it is.
                let blinks = self.cursor_blinks();
                self.modes.set(Mode::CursorBlink, blinks);
                self.cursor_shape = Some(shape);
            }
            "ClearScrollback" => self.erase_display(3, false),
            "RequestAttention" if matches!(value, "yes" | "once" | "fireworks" | "flash") => self.events.push(Event::Attention),
            // The keyboard is the person's, and stays where it is.
            "RequestAttention" | "StealFocus" => {}
            "Notification" => self.iterm2_notice(value),
            "SetColors" => self.iterm2_color(value),
            _ => return false,
        }
        true
    }

    /// Text that is printed goes along while a program has it copied.
    #[cold]
    pub(in crate::terminal) fn copies(&mut self, c: char) {
        if let Some(copy) = &mut self.copying {
            copy.push(c);
            // A part of it would look like the whole.
            if copy.len() > MOST_COPIED {
                self.copying = None;
                self.modes.note(Modes::COPYING, false);
            }
        }
    }

    /// `:` and all of it, or `2;id:`, `3;id:` and `4;id:` for its beginning, middle and end.
    fn copy(&mut self, value: &str) {
        let Some((how, text)) = value.split_once(':') else { return };
        let Ok(data) = BASE64.decode(text) else { return };
        let (step, id) = how.split_once(';').unwrap_or((how, ""));
        let copied = &mut self.shell.iterm2.copied;
        match step {
            "" => self.events.push(Event::ClipboardWrite { selection: "c".into(), data }),
            "2" if id.len() <= MAX_NAME => *copied = Some((id.into(), data)),
            "3" => {
                if let Some((_, all)) = copied.as_mut().filter(|(own, _)| own == id) {
                    // A part of it would look like the whole.
                    if all.len() + data.len() > MOST_COPIED { *copied = None } else { all.extend(data) }
                }
            }
            "4" => {
                if let Some((_, mut all)) = copied.take_if(|(own, _)| own == id) {
                    all.extend(data);
                    self.events.push(Event::ClipboardWrite { selection: "c".into(), data: all });
                }
            }
            _ => {}
        }
    }

    fn iterm2_notice(&mut self, value: &str) {
        let get = |key: &str| Pairs::new(value, ';').first(key).and_then(decoded).unwrap_or_default();
        let (title, subtitle, message) = (get("title"), get("subtitle"), get("message"));
        let body = [subtitle, message].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n");
        if !title.is_empty() || !body.is_empty() {
            self.events.push(Event::Notify(Box::new(Notice::new(&title, &body))));
        }
    }

    fn iterm2_color(&mut self, value: &str) {
        let Some((key, value)) = value.split_once('=') else { return };
        let color = self.iterm2_value(value);
        match (key, color) {
            ("tab", None) if value == "default" => self.palette.set_tab(None),
            ("tab", Some(color)) => self.palette.set_tab(Some(color)),
            (key, Some(color)) => {
                let Some((_, slot)) = COLORS.iter().find(|(name, _)| *name == key) else { return };
                self.palette.set(*slot, color);
            }
            _ => return,
        }
        self.events.push(Event::PaletteChanged);
    }

    /// Three or six digits, perhaps with the name of the space they are in, or `i:` and the
    /// number of another colour. All of it is shown as sRGB.
    fn iterm2_value(&self, value: &str) -> Option<Rgb> {
        let value = value.split('@').next().unwrap_or_default();
        if let Some(index) = value.strip_prefix("i:") {
            return self.palette.get(Slot::Indexed(index.parse().ok()?));
        }
        let digits = ["srgb:", "rgb:", "p3:"].iter().find_map(|space| value.strip_prefix(space)).unwrap_or(value);
        matches!(digits.len(), 3 | 6).then(|| parse(&format!("#{digits}"))).flatten()
    }
}
