//! Operating system commands: titles, colours, links, clipboard, shell marks.

pub(super) mod colors;
mod contexts;
mod iterm2;
pub(super) mod marks;

use super::base64::BASE64;
use super::notice::{Notice, Piece};
use super::words::{ITERM2, Pairs, plain};
use super::written::TOLD;
use super::{Event, Machine, Progress, ProgressState, Sequence};
use crate::cell::Hyperlink;
use base64::Engine;
use base64::engine::general_purpose;
use std::sync::Arc;

/// Every cell can have a link of its own. This is VTE's limit, which programs keep
/// to already.
const MAX_LINK: usize = 2083;
/// VTE's too. A cut one would join links that are not the same.
const MAX_LINK_ID: usize = 250;

pub use contexts::Context;
pub use iterm2::FEATURES;
pub use marks::Clicks;

const VARIABLE: &[u8] = b"SetUserVar=";
const MAX_NAME: usize = 128;

/// Clipboard names are echoed in replies, so only the defined ones pass.
fn selection_name(text: &str) -> Option<&str> {
    match text {
        "" => Some("c"),
        _ if text.len() <= 8 && text.bytes().all(|b| b"cpqs01234567".contains(&b)) => Some(text),
        _ => None,
    }
}

/// Nearly every address is ASCII, for which one look at all bytes together is enough.
fn has_controls(text: &str) -> bool {
    let printable = text.bytes().fold(true, |all, b| all & matches!(b, b' '..=b'~'));
    !printable && text.chars().any(char::is_control)
}

impl Machine {
    pub(super) fn operating_system_command(&mut self, data: &mut Vec<u8>, bell: bool) {
        if data.starts_with(ITERM2) {
            return self.iterm2(data);
        }
        if self.set_in_short(data) {
            return;
        }
        let text = String::from_utf8_lossy(data);
        // Sun's way has no number, and mintty wants a semicolon there.
        if let Some(name) = text.strip_prefix('L') {
            return self.name_tab(name.strip_prefix(';').unwrap_or(name));
        }
        if let Some(title) = text.strip_prefix('l') {
            return self.set_title(title.strip_prefix(';').unwrap_or(title));
        }
        let (number, rest) = text.split_once(';').unwrap_or((&text, ""));
        match number {
            "0" | "2" => self.set_title(rest),
            // The next is what DEC's own terminals have for it.
            "1" | "2L" => self.name_tab(rest),
            // A directory for one terminal, a note on the window's frame for another.
            "3" if rest.starts_with('/') => self.events.push(Event::Directory(plain(rest))),
            "3" => {}
            "4" => self.set_indexed(rest, bell),
            "5" => self.set_styles(rest, bell),
            "6" if self.tab_or_styles(rest) => {}
            // For xterm this is a title, which has sequences enough.
            "21" => self.control_colors(rest, bell),
            "104" => self.reset_indexed(rest),
            "105" => self.reset_styles(rest),
            "106" if self.use_styles(rest) => {}
            "30001" => self.palette.push(),
            "30101" => {
                self.palette.pop();
                self.events.push(Event::PaletteChanged);
            }
            "7" => self.events.push(Event::Directory(plain(rest))),
            "8" => self.set_link(rest),
            "9" => self.conemu(rest),
            "22" => self.shape_pointer(rest),
            // The older number of the same. For xterm it is a font, which is no such command.
            "50" if rest != "?" && self.iterm2_command(rest) => {}
            "52" => self.clipboard(rest, bell),
            "5522" => self.clip(rest),
            "5113" => self.transfer(rest),
            "133" => self.shell_mark(rest),
            "633" => self.editor_mark(rest),
            "3008" => self.context(rest),
            TOLD if self.printing_again => self.hear_told(rest),
            "7501" => self.status(rest),
            "66" => self.sized(rest),
            "72" => self.dragging(rest),
            "99" => self.notice_piece(rest),
            "777" => self.notice(rest),
            _ if self.named_color(number, rest, bell) => {}
            _ => self.events.push(Event::Unhandled { kind: Sequence::Osc, data: data.to_vec() }),
        }
    }

    fn set_link(&mut self, rest: &str) {
        let open = &mut self.cursor().pen.link;
        let Some((params, uri)) = rest.split_once(';').filter(|(_, uri)| !uri.is_empty()) else {
            *open = None;
            return;
        };
        let id = Pairs::new(params, ':').first("id").filter(|id| id.len() <= MAX_LINK_ID).unwrap_or("");
        if open.as_ref().is_some_and(|open| open.uri == uri && open.id == id) {
            return;
        }
        // A cut address would open something else, so a long one is no link.
        let usable = uri.len() <= MAX_LINK && !has_controls(uri);
        *open = usable.then(|| Arc::new(Hyperlink { id: plain(id), uri: uri.to_string() }));
    }

    fn shape_pointer(&mut self, rest: &str) {
        let shapes = &mut self.screen_mut().shapes;
        let before = shapes.current();
        let (answer, now) = (shapes.command(rest), shapes.current());
        if now != before {
            self.events.push(Event::PointerShape);
        }
        if let Some(answer) = answer {
            self.reply(format!("\x1b]22;{answer}\x1b\\"));
        }
    }

    fn clipboard(&mut self, rest: &str, bell: bool) {
        // An empty payload clears the clipboard; a missing one must not.
        let Some((selection, payload)) = rest.split_once(';') else { return };
        let Some(selection) = selection_name(selection).map(String::from) else { return };
        if payload == "?" {
            self.events.push(Event::ClipboardRead { selection, bell });
        } else if let Ok(data) = BASE64.decode(payload) {
            self.events.push(Event::ClipboardWrite { selection, data });
        }
    }

    fn notice_piece(&mut self, rest: &str) {
        match self.pieces.take(rest) {
            Piece::Whole(notice) => self.events.push(Event::Notify(notice)),
            Piece::Close(id) => self.events.push(Event::NoticeClosed(id)),
            Piece::Alive(id) => self.events.push(Event::NoticesAsked(id)),
            Piece::Answer(answer) => self.replies.extend_from_slice(answer.as_bytes()),
            Piece::Nothing => {}
        }
    }

    /// What urxvt calls by the names of its extensions, of which only this one is known.
    fn notice(&mut self, rest: &str) {
        let mut parts = rest.splitn(3, ';');
        if parts.next() == Some("notify") {
            let title = plain(parts.next().unwrap_or(""));
            let body = plain(parts.next().unwrap_or(""));
            // What coding agents tell one terminal of themselves, as data.
            if title == "warp://cli-agent" {
                return;
            }
            if !title.is_empty() || !body.is_empty() {
                self.events.push(Event::Notify(Box::new(Notice::new(&title, &body))));
            }
        }
    }

    /// Pictures, and what programs tell of themselves.
    fn iterm2(&mut self, data: &mut Vec<u8>) {
        if self.iterm2_file(data) || self.inline_picture(data) {
            return;
        }
        let Some(told) = data[ITERM2.len()..].strip_prefix(VARIABLE) else {
            if !self.iterm2_command(&String::from_utf8_lossy(&data[ITERM2.len()..])) {
                self.events.push(Event::Unhandled { kind: Sequence::Osc, data: std::mem::take(data) });
            }
            return;
        };
        let told = String::from_utf8_lossy(told);
        let (name, value) = told.split_once('=').unwrap_or((&told, ""));
        let Ok(value) = BASE64.decode(value) else { return };
        let name = plain(name);
        // A cut name would be another.
        if (1..=MAX_NAME).contains(&name.len()) {
            let value = Some(plain(&String::from_utf8_lossy(&value))).filter(|v| !v.is_empty());
            self.events.push(Event::Variable { name, value });
        }
    }

    /// OSC 9 is iTerm2's notification, unless a ConEmu subcommand follows.
    fn conemu(&mut self, rest: &str) {
        let mut parts = rest.split(';');
        match (parts.next(), parts.next()) {
            (Some("4"), Some(state)) => {
                let percent = parts.next().and_then(|p| p.parse::<u8>().ok()).unwrap_or(0).min(100);
                let state = match state {
                    "0" => return self.events.push(Event::Progress(None)),
                    "1" => ProgressState::Normal,
                    "2" => ProgressState::Error,
                    "3" => ProgressState::Indeterminate,
                    "4" => ProgressState::Paused,
                    _ => return,
                };
                self.events.push(Event::Progress(Some(Progress { state, percent })));
            }
            (Some("3"), Some(_)) => self.set_title(&rest[2..]),
            (Some("9"), Some(path)) => self.events.push(Event::Directory(plain(path.trim_matches('"')))),
            (Some("12"), _) => self.shell_mark("P;redraw=0"),
            // What ConEmu has under its other numbers is no news to anybody.
            (Some(number), _) if number.parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => {}
            (Some("progress"), Some(state)) => self.progress_in_words(state, parts.next()),
            _ if rest.is_empty() => {}
            _ => self.events.push(Event::Notify(Box::new(Notice::new("", &plain(rest))))),
        }
    }

    /// Progress as mintty has it. A level alone keeps the colour, which is not kept here.
    fn progress_in_words(&mut self, state: &str, level: Option<&str>) {
        let percent = level.and_then(|p| p.parse::<u8>().ok()).unwrap_or(0).min(100);
        let state = match state {
            "off" => return self.events.push(Event::Progress(None)),
            "green" | "default" | "level" => ProgressState::Normal,
            "yellow" => ProgressState::Paused,
            "red" => ProgressState::Error,
            "busy" => ProgressState::Indeterminate,
            _ => return,
        };
        self.events.push(Event::Progress(Some(Progress { state, percent })));
    }
}

/// The reply to a clipboard read that the owner allowed.
pub fn clipboard_reply(selection: &str, data: &[u8], bell: bool) -> String {
    let end = if bell { "\x07" } else { "\x1b\\" };
    format!("\x1b]52;{selection};{}{end}", general_purpose::STANDARD.encode(data))
}
