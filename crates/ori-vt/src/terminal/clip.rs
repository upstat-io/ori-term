//! The clipboard with data of every kind: kitty's OSC 5522. What may be read or written is
//! for whoever has the clipboard to decide; here a request is only taken apart and an answer
//! put together.

use super::base64::Fours;
use super::event::weight_of;
use super::words::{Pairs, plain};
use super::{Event, Machine};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use std::fmt::Write;

/// Programs may count on as much.
const MOST: usize = 64 << 20;
/// Kinds of data in one request, and other names for them.
const MOST_KINDS: usize = 64;
const MOST_ALIASES: usize = 256;
/// Longer than any kind, name or password is.
const MAX_WORD: usize = 256;
/// Of data in one answer, before it is written as text.
const CHUNK: usize = 4096;
/// Asks which kinds there are, and stands for them in the answer.
const ALL: &str = ".";

/// Who asks, for what an answer needs, and for a question that is put once and not each time.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Asker {
    /// What it wants to find in every answer.
    pub id: String,
    /// The primary selection, and not the clipboard.
    pub primary: bool,
    /// A word that it made up for itself, and the name that it gives to people.
    pub known_by: Option<(String, String)>,
}

/// The same data under each of these kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub kinds: Vec<String>,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Clip {
    /// Which kinds there are. It gives nothing away that is worth a question.
    List(Asker),
    Read(Asker, Vec<String>),
    /// It takes the place of one from the same program that was not decided yet.
    Write(Asker, Vec<Part>),
}

impl Clip {
    pub(super) fn weight(&self) -> usize {
        match self {
            Self::List(asker) => asker.weight(),
            Self::Read(asker, kinds) => asker.weight() + weight_of(kinds),
            Self::Write(asker, parts) => asker.weight() + parts.iter().map(|Part { kinds, data }| weight_of(kinds) + data.len()).sum::<usize>(),
        }
    }
}

/// Why nothing came of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// There is no such clipboard here.
    Missing,
    Refused,
    Busy,
    Failed,
    Invalid,
    TooLarge,
}

impl Trouble {
    fn code(self) -> &'static str {
        match self {
            Self::Missing => "ENOSYS",
            Self::Refused => "EPERM",
            Self::Busy => "EBUSY",
            Self::Failed => "EIO",
            Self::Invalid => "EINVAL",
            Self::TooLarge => "EFBIG",
        }
    }
}

/// Text that arrives in pieces of any length. Each may be padded by itself.
#[derive(Debug, Default)]
struct Arriving {
    kind: String,
    data: Vec<u8>,
    text: Fours,
}

impl Arriving {
    fn take(&mut self, text: &[u8]) -> Result<(), Trouble> {
        let mut readable = true;
        self.text.take(text, |fours| readable = readable && STANDARD.decode_vec(fours, &mut self.data).is_ok());
        if readable { Ok(()) } else { Err(Trouble::Invalid) }
    }
}

/// A write that has begun and not ended.
#[derive(Debug, Default)]
pub(super) struct Writing {
    asker: Asker,
    parts: Vec<Arriving>,
    /// Other names, each with the kind that it stands for.
    aliases: Vec<(String, String)>,
}

impl Writing {
    fn data(&mut self, kind: String, text: &[u8]) -> Result<(), Trouble> {
        let at = match self.parts.iter().rposition(|p| p.kind == kind) {
            Some(at) => at,
            None if self.parts.len() == MOST_KINDS => return Err(Trouble::Invalid),
            None => {
                self.parts.push(Arriving { kind, ..Arriving::default() });
                self.parts.len() - 1
            }
        };
        let held: usize = self.parts.iter().map(|p| p.data.len()).sum();
        if held + text.len() / 4 * 3 > MOST + 2 {
            return Err(Trouble::TooLarge);
        }
        self.parts[at].take(text)
    }

    fn alias(&mut self, kind: String, text: &str) -> Result<(), Trouble> {
        let names = words(text).ok_or(Trouble::Invalid)?;
        for name in names {
            if self.aliases.iter().any(|a| a.0 == name) {
                continue;
            }
            if self.aliases.len() == MOST_ALIASES {
                return Err(Trouble::Invalid);
            }
            self.aliases.push((name, kind.clone()));
        }
        Ok(())
    }

    fn end(self) -> Result<Clip, Trouble> {
        let Self { asker, parts, aliases } = self;
        if parts.iter().any(|p| !p.text.is_whole()) {
            return Err(Trouble::Invalid);
        }
        let own: Vec<String> = parts.iter().map(|p| p.kind.clone()).collect();
        let with_names = |part: Arriving| {
            // What came under a name of its own is not hidden by another.
            let others = aliases.iter().filter(|(name, kind)| *kind == part.kind && !own.contains(name)).map(|a| a.0.clone());
            Part { kinds: [part.kind.clone()].into_iter().chain(others).collect(), data: part.data }
        };
        Ok(Clip::Write(asker, parts.into_iter().map(with_names).collect()))
    }
}

/// A word that was written as base64, with its padding.
fn word(text: &str) -> Option<String> {
    String::from_utf8(STANDARD.decode(text).ok()?).ok()
}

/// A kind of data, as it may be given to other programs.
fn is_kind(text: &str) -> bool {
    !text.is_empty() && text.len() <= MAX_WORD && !text.contains(|c: char| c.is_whitespace() || c.is_control())
}

/// Kinds with blanks between them.
fn words(text: &str) -> Option<Vec<String>> {
    let all = word(text)?;
    let mut kinds: Vec<String> = Vec::new();
    for kind in all.split_ascii_whitespace() {
        if !is_kind(kind) || kinds.len() == MOST_ALIASES {
            return None;
        }
        if !kinds.iter().any(|k| k == kind) {
            kinds.push(kind.into());
        }
    }
    Some(kinds)
}

impl Machine {
    pub(super) fn clip(&mut self, rest: &str) {
        let (keys, text) = rest.split_once(';').unwrap_or((rest, ""));
        let key = |name: &str| Pairs::new(keys, ':').last(name);
        let asker = || {
            let named = key("pw").zip(key("name")).and_then(|(pass, name)| Some((word(pass)?, plain(&word(name)?))));
            Asker {
                id: key("id").unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || "-_+.".contains(*c)).take(MAX_WORD).collect(),
                primary: key("loc") == Some("primary"),
                known_by: named.filter(|(pass, name)| !pass.is_empty() && !name.trim().is_empty() && pass.len() <= MAX_WORD && name.len() <= MAX_WORD),
            }
        };
        match key("type") {
            // There is no answer for one that cannot be read.
            Some("read") => match words(text) {
                Some(kinds) if kinds == [ALL] => self.events.push(Event::Clip(Clip::List(asker()))),
                Some(kinds) if !kinds.is_empty() && kinds.len() <= MOST_KINDS => self.events.push(Event::Clip(Clip::Read(asker(), kinds))),
                _ => {}
            },
            Some("write") => self.writing = Some(Box::new(Writing { asker: asker(), ..Writing::default() })),
            Some(what @ ("wdata" | "walias")) => {
                let Some(mut writing) = self.writing.take() else { return };
                let kind = key("mime").map(|k| word(k).filter(|k| is_kind(k)).ok_or(Trouble::Invalid)).transpose();
                let done = match (what, kind) {
                    ("wdata", Ok(None)) if text.is_empty() => {
                        let asker = writing.asker.clone();
                        match writing.end() {
                            Ok(clip) => self.events.push(Event::Clip(clip)),
                            Err(trouble) => self.reply(asker.write_failed(trouble)),
                        }
                        return;
                    }
                    ("wdata", Ok(Some(kind))) => writing.data(kind, text.as_bytes()),
                    ("walias", Ok(Some(kind))) => writing.alias(kind, text),
                    (_, Err(trouble)) => Err(trouble),
                    _ => Err(Trouble::Invalid),
                };
                match done {
                    Ok(()) => self.writing = Some(writing),
                    // What comes of it after this belongs to nothing.
                    Err(trouble) => self.reply(writing.asker.write_failed(trouble)),
                }
            }
            _ => {}
        }
    }
}

impl Asker {
    fn weight(&self) -> usize {
        let Self { id, primary: _, known_by } = self;
        id.len() + known_by.as_ref().map_or(0, |(word, name)| word.len() + name.len())
    }

    fn packet(&self, out: &mut String, what: &str, status: &str, kind: &str, data: &[u8]) {
        let _ = write!(out, "\x1b]5522;type={what}:status={status}");
        if !kind.is_empty() {
            let _ = write!(out, ":mime={}", STANDARD.encode(kind));
        }
        if !self.id.is_empty() {
            let _ = write!(out, ":id={}", self.id);
        }
        if !data.is_empty() {
            out.push(';');
            STANDARD.encode_string(data, out);
        }
        out.push_str("\x1b\\");
    }

    /// The answer to a read, with each kind that there is. Those that are missing are not told.
    pub fn told(&self, found: &[(String, Vec<u8>)]) -> String {
        let mut out = String::new();
        self.packet(&mut out, "read", if self.primary { "OK:loc=primary" } else { "OK" }, "", b"");
        for (kind, data) in found {
            data.chunks(CHUNK).for_each(|chunk| self.packet(&mut out, "read", "DATA", kind, chunk));
            if data.is_empty() {
                self.packet(&mut out, "read", "DATA", kind, b"");
            }
        }
        self.packet(&mut out, "read", "DONE", "", b"");
        out
    }

    /// Which kinds there are.
    pub fn listed(&self, kinds: &[String]) -> String {
        self.told(&[(ALL.into(), kinds.join(" ").into_bytes())])
    }

    pub fn read_failed(&self, trouble: Trouble) -> String {
        self.short("read", trouble.code())
    }

    pub fn write_failed(&self, trouble: Trouble) -> String {
        self.short("write", trouble.code())
    }

    pub fn written(&self) -> String {
        self.short("write", "DONE")
    }

    fn short(&self, what: &str, status: &str) -> String {
        let mut out = String::new();
        self.packet(&mut out, what, status, "", b"");
        out
    }
}

/// Tells a program that the person pastes, and which kinds it can ask for. With the word it
/// may read once without a question.
pub fn pasting(primary: bool, kinds: &[String], pass: &str) -> String {
    let pass = STANDARD.encode(pass);
    let place = if primary { ":loc=primary" } else { "" };
    let list = STANDARD.encode(kinds.join(" "));
    let all = STANDARD.encode(ALL);
    format!("\x1b]5522;type=read:status=OK{place}:pw={pass}\x1b\\\x1b]5522;type=read:status=DATA:mime={all}:pw={pass};{list}\x1b\\\x1b]5522;type=read:status=DONE:pw={pass}\x1b\\")
}
