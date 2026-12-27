//! What a program says that it is doing (OSC 7501), and whether it can be seen (mode 2033).

use super::again::Out;
use super::base64::BASE64;
use super::words::Pairs;
use super::{Event, Machine, Terminal};
use crate::mode::Mode;
use base64::Engine;
use std::fmt::Write;

/// Of one pane. The one that was not heard of for the longest time goes for a new one.
const MOST: usize = 256;
/// A whole sequence, with its beginning and end.
const LONGEST: usize = 4096;
const AROUND: usize = "\x1b]7501;\x1b\\".len();
const MAX_ID: usize = 128;
const MAX_PARTS: usize = 8;
const MAX_NAME: usize = 32;
const MAX_TITLE: usize = 192;
const MAX_MESSAGE: usize = 2048;

/// Those that count more come later: who waits for the person comes before who goes on without.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Idle,
    Done,
    Working,
    Error,
    Blocked,
}

impl State {
    const NAMES: [(&str, Self); 5] = [("idle", Self::Idle), ("working", Self::Working), ("done", Self::Done), ("blocked", Self::Blocked), ("error", Self::Error)];

    pub fn name(self) -> &'static str {
        Self::NAMES.iter().find(|n| n.1 == self).map_or("", |n| n.0)
    }

    /// Whether it is over once the program is, and not left for the person to see.
    fn passes(self) -> bool {
        matches!(self, Self::Idle | Self::Working | Self::Blocked)
    }
}

/// What a blocked program waits for.
const KINDS: [&str; 3] = ["permission", "question", "auth"];

/// Only what a program says of itself, or of a part of what it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// Such as `build/test`, and empty for the program as a whole.
    pub id: String,
    pub state: State,
    /// Of [`KINDS`].
    pub kind: Option<&'static str>,
    /// In percent.
    pub progress: Option<u8>,
    pub app: Option<String>,
    pub title: Option<String>,
    pub message: Option<String>,
}

/// Those that were heard of last come last.
#[derive(Default)]
pub(super) struct Statuses(Vec<Status>);

fn is_name(text: &str) -> bool {
    (1..=MAX_NAME).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.+-".contains(&b))
}

fn is_id(id: &str) -> bool {
    id.len() <= MAX_ID && id.split('/').count() <= MAX_PARTS && id.split('/').all(is_name)
}

fn is_under(id: &str, above: &str) -> bool {
    above.is_empty() || id == above || id.strip_prefix(above).is_some_and(|rest| rest.starts_with('/'))
}

/// `Err` if it is over its limit, and nothing if it is no text.
fn text(value: &str, most: usize) -> Result<Option<String>, ()> {
    let Some(text) = BASE64.decode(value).ok().and_then(|t| String::from_utf8(t).ok()) else { return Ok(None) };
    if text.len() > most {
        return Err(());
    }
    Ok(Some(text).filter(|t| !t.is_empty() && !t.contains(char::is_control)))
}

impl Statuses {
    /// Says whether anything is another now.
    fn take(&mut self, rest: &str) -> bool {
        self.told(rest).unwrap_or(false)
    }

    /// Nothing for a report that does not count.
    fn told(&mut self, rest: &str) -> Option<bool> {
        if rest.len() + AROUND > LONGEST {
            return None;
        }
        let (mut wanted, mut kind, mut progress) = (None, None, None);
        let mut told = Status { id: String::new(), state: State::Idle, kind: None, progress: None, app: None, title: None, message: None };
        for (key, value) in Pairs::new(rest, ':').iter() {
            match key {
                "state" => wanted = Some(value),
                "id" if is_id(value) => told.id = value.into(),
                "id" => return None,
                "kind" => kind = KINDS.into_iter().find(|k| *k == value),
                "progress" => progress = value.parse().ok().filter(|p| *p <= 100),
                "app" => told.app = Some(value.into()).filter(|v: &String| is_name(v)),
                "title" => told.title = text(value, MAX_TITLE).ok()?,
                "msg" => told.message = text(value, MAX_MESSAGE).ok()?,
                _ => {}
            }
        }
        if wanted? == "clear" {
            let before = self.0.len();
            self.0.retain(|s| !is_under(&s.id, &told.id));
            return Some(self.0.len() < before);
        }
        told.state = State::NAMES.iter().find(|n| Some(n.0) == wanted)?.1;
        told.kind = kind.filter(|_| told.state == State::Blocked);
        told.progress = progress.filter(|_| matches!(told.state, State::Working | State::Blocked));
        let known = self.0.iter().position(|s| s.id == told.id).map(|at| self.0.remove(at));
        if self.0.len() == MOST {
            self.0.remove(0);
        }
        let new = known.as_ref() != Some(&told);
        self.0.push(told);
        Some(new)
    }

    fn keep(&mut self, which: impl Fn(&Status) -> bool) -> bool {
        let before = self.0.len();
        self.0.retain(which);
        self.0.len() < before
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The same as sequences.
    pub fn again(&self, out: &mut dyn Write) {
        for s in &self.0 {
            let _ = write!(out, "\x1b]7501;state={}", s.state.name());
            let coded = |t: &Option<String>| t.as_ref().map(|t| BASE64.encode(t));
            let id = Some(s.id.clone()).filter(|id| !id.is_empty());
            for (key, value) in [("id", id), ("kind", s.kind.map(Into::into)), ("progress", s.progress.map(|p| p.to_string())), ("app", s.app.clone()), ("title", coded(&s.title)), ("msg", coded(&s.message))] {
                if let Some(value) = value {
                    let _ = write!(out, ":{key}={value}");
                }
            }
            out.push_str("\x1b\\");
        }
    }
}

impl Machine {
    pub(super) fn status(&mut self, rest: &str) {
        if rest == "?" {
            return self.reply(format!("\x1b]7501;?:states={}:kinds={}\x1b\\", State::NAMES.map(|n| n.0).join(","), KINDS.join(",")));
        }
        if self.statuses.take(rest) {
            self.events.push(Event::Status);
        }
    }

    /// The shell asks for the next command, so whatever ran has ended.
    pub(super) fn end_statuses(&mut self) {
        if !self.statuses.is_empty() && self.statuses.keep(|s| !s.state.passes()) {
            self.events.push(Event::Status);
        }
    }

    pub(super) fn report_visibility(&mut self) {
        self.reply(if self.unseen { "\x1b[?999;2n" } else { "\x1b[?999;1n" });
    }
}

impl Terminal {
    /// All that programs say they are doing, the latest last.
    pub fn statuses(&self) -> &[Status] {
        &self.state.statuses.0
    }

    /// The one of them that matters most to the person.
    pub fn doing(&self) -> Option<&Status> {
        self.statuses().iter().max_by_key(|s| s.state)
    }

    /// The program that a status is of, which one above it may have named.
    pub fn app_of(&self, status: &Status) -> Option<&str> {
        let above = self.statuses().iter().filter(|s| s.app.is_some() && is_under(&status.id, &s.id));
        above.max_by_key(|s| s.id.len()).and_then(|s| s.app.as_deref())
    }

    /// The person has seen how things ended. Says whether anything had.
    pub fn acknowledge(&mut self) -> bool {
        self.state.manner = None;
        self.state.statuses.keep(|s| s.state.passes())
    }

    /// The program at the other end is gone.
    pub fn end_statuses(&mut self) {
        self.state.manner = None;
        self.state.end_statuses();
    }

    /// Whether the person may see it, for programs that want to know.
    pub fn set_visible(&mut self, visible: bool) {
        if std::mem::replace(&mut self.state.unseen, !visible) == visible && self.mode(Mode::VisibilityReports) {
            self.state.report_visibility();
        }
    }
}
