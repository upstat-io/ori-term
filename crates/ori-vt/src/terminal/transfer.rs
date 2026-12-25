//! Files that a program sends to the computer of the person, or asks of it: kitty's OSC 5113,
//! and those that iTerm2 takes without showing them. Here they are only taken apart and
//! answers put together. What may come or go, and where to, is for whoever takes them.

use super::base64::{BASE64, Fours, LONG};
use super::words::{ITERM2, Pairs};
use super::{Machine, Terminal};
use base64::Engine;
use base64::engine::general_purpose::STANDARD_NO_PAD as PLAIN;
use std::fmt::Write;

/// Longer than any program needs to tell its transfers and files apart.
const MAX_ID: usize = 256;
/// What the protocol allows for a path and for each part of one.
const MAX_PATH: usize = 4096;
const MAX_PART: usize = 255;
/// Of data in one answer, before it is written as text.
pub const CHUNK: usize = 4096;
/// Text of a file that is taken at once, in whole groups of four letters.
const TEXT: usize = 64 << 10;
/// Longer than what any program says of its file, whose name can be among it.
const MAX_SAID: usize = 8 << 10;

/// What a program says, and which of its transfers it is about. One from iTerm2's sequences
/// has no name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub id: String,
    pub what: What,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    /// It would like to send files. If it does not wait for the answer, they come anyway.
    Send { quiet: Quiet, waits: bool },
    /// It would like to have what is at so many paths, each of which it then names.
    Receive { quiet: Quiet, count: usize },
    /// A file that it sends or wants.
    File(Entry),
    Data { file: String, data: Vec<u8>, last: bool },
    /// Something about this file that cannot be read, so that no more of it is right.
    Broken { file: String },
    Finish,
    Cancel,
}

/// Which answers a program wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Quiet {
    #[default]
    All,
    Faults,
    Nothing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Regular,
    Directory,
    Symlink,
    Link,
}

impl Kind {
    const WORDS: [(Self, &str); 4] = [(Self::Regular, "regular"), (Self::Directory, "directory"), (Self::Symlink, "symlink"), (Self::Link, "link")];

    fn word(self) -> &'static str {
        Self::WORDS[self as usize].1
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub file: String,
    /// The path that the program gave, if that can be one.
    pub name: Option<String>,
    pub kind: Kind,
    pub size: Option<u64>,
    /// In nanoseconds since 1970.
    pub modified: Option<i64>,
    pub permissions: Option<u32>,
    /// Its data is packed with zlib, or should be.
    pub packed: bool,
    /// Only what differs from another file should go over.
    pub delta: bool,
}

/// Is given what programs say of files, on the thread that feeds the terminal. It may wait,
/// which holds that program back and no other. The number says which terminal it was.
pub type Takes = fn(u64, Said);

/// With the number of this terminal, so that one that never sees a file holds nothing for them.
#[derive(Clone, Copy)]
struct To(Takes, u64);

impl To {
    fn give(self, said: Said) {
        (self.0)(self.1, said);
    }
}

#[derive(Default)]
pub(super) struct Transfers {
    to: Option<To>,
    /// Letters of a file in parts that do not make whole bytes yet, while there is one.
    text: Option<Fours>,
}

impl Terminal {
    /// Has files taken by this. Without it nobody answers.
    pub fn take_files(&mut self, takes: Takes, number: u64) {
        self.state.transfers.to = Some(To(takes, number));
    }
}

/// It stands in answers, so only the letters that are defined pass. A cut one would be another.
fn id(text: &str) -> Option<String> {
    let fits = text.len() <= MAX_ID && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_:./@-".contains(&b));
    fits.then(|| text.into())
}

fn path(text: &str) -> Option<String> {
    let name = String::from_utf8(BASE64.decode(text).ok()?).ok()?;
    let fits = !name.is_empty() && name.len() <= MAX_PATH && name.split('/').all(|part| part.len() <= MAX_PART);
    fits.then_some(name)
}

impl Said {
    fn parse(text: &str) -> Option<Self> {
        let key = |name: &str| Pairs::new(text, ';').iter().find(|k| k.0.trim() == name).map(|k| k.1);
        let number = |name: &str| key(name).and_then(|n| n.parse::<i64>().ok());
        let own = id(key("id")?).filter(|id| !id.is_empty())?;
        let file = || id(key("fid").unwrap_or(""));
        let quiet = || match number("q") {
            Some(1) => Quiet::Faults,
            Some(2..) => Quiet::Nothing,
            _ => Quiet::All,
        };
        let what = match key("ac")? {
            "send" => What::Send { quiet: quiet(), waits: true },
            "receive" => What::Receive { quiet: quiet(), count: number("sz").and_then(|n| n.try_into().ok()).unwrap_or(0) },
            "file" => What::File(Entry {
                file: file()?,
                name: key("n").and_then(path),
                kind: key("ft").and_then(|word| Kind::WORDS.iter().find(|k| k.1 == word)).map_or(Kind::Regular, |k| k.0),
                size: number("sz").and_then(|n| n.try_into().ok()),
                modified: number("mod").filter(|&n| n != -1),
                permissions: number("prm").and_then(|n| n.try_into().ok()),
                packed: key("zip") == Some("zlib"),
                delta: key("tt") == Some("rsync"),
            }),
            what @ ("data" | "end_data") => {
                let text = key("d").unwrap_or("");
                match BASE64.decode(text) {
                    Ok(data) if text.len() <= LONG => What::Data { file: file()?, data, last: what == "end_data" },
                    _ => What::Broken { file: file()? },
                }
            }
            "finish" => What::Finish,
            "cancel" => What::Cancel,
            _ => return None,
        };
        Some(Self { id: own, what })
    }
}

fn unnamed(what: What) -> Said {
    Said { id: String::new(), what }
}

/// The beginning of a file from iTerm2's sequences, unless it is to be shown.
fn begins(told: &[u8]) -> Option<[Said; 2]> {
    let told = String::from_utf8_lossy(&told[..told.len().min(MAX_SAID)]);
    let key = |name: &str| Pairs::new(&told, ';').last(name);
    if key("inline") == Some("1") || key("inlineMedia") == Some("1") {
        return None;
    }
    let entry = Entry { name: key("name").and_then(path), size: key("size").and_then(|n| n.parse().ok()), ..Entry::default() };
    Some([What::Send { quiet: Quiet::Nothing, waits: false }, What::File(entry)].map(unnamed))
}

/// Gives data on as it comes, so that it is never held twice.
fn pour(to: To, fours: &mut Fours, text: &[u8], last: bool) {
    let give = |text: &[u8], last| {
        let file = String::new();
        to.give(unnamed(BASE64.decode(text).map_or_else(|_| What::Broken { file: String::new() }, |data| What::Data { file, data, last })));
    };
    fours.take(text, |whole| whole.chunks(TEXT).for_each(|text| give(text, false)));
    if last {
        give(&fours.end(), true);
        to.give(unnamed(What::Finish));
    }
}

impl Machine {
    fn give_files(&mut self, give: impl FnOnce(To) + Send + 'static) {
        let Some(to) = self.transfers.to else { return };
        self.aside(move || give(to), |_, ()| ());
    }

    pub(super) fn transfer(&mut self, text: &str) {
        if self.transfers.to.is_some() && let Some(said) = Said::parse(text) {
            self.give_files(move |to| to.give(said));
        }
    }

    /// Takes what belongs to a file that is not to be shown, and says whether it did.
    pub(super) fn iterm2_file(&mut self, command: &mut Vec<u8>) -> bool {
        if self.transfers.to.is_none() {
            return false;
        }
        let rest = &command[ITERM2.len()..];
        if let Some(text) = rest.strip_prefix(b"FilePart=") {
            let Some(mut held) = self.transfers.text.take() else { return false };
            let start = command.len() - text.len();
            let text = std::mem::take(command);
            let Some(to) = self.transfers.to else { return false };
            let give = move || {
                pour(to, &mut held, &text[start..], false);
                held
            };
            self.aside(give, |machine, held| machine.transfers.text = Some(held));
            return true;
        }
        if rest == b"FileEnd" {
            let Some(mut held) = self.transfers.text.take() else { return false };
            self.give_files(move |to| pour(to, &mut held, b"", true));
            return true;
        }
        let (told, start) = if let Some(told) = rest.strip_prefix(b"MultipartFile=") {
            (told, None)
        } else if let Some(told) = rest.strip_prefix(b"File=") {
            let end = told.iter().take(MAX_SAID).position(|b| *b == b':');
            let Some(end) = end else { return false };
            (&told[..end], Some(command.len() - told.len() + end + 1))
        } else {
            return false;
        };
        let Some(begun) = begins(told) else {
            // The parts that come are those of a picture from now on.
            if start.is_none() && self.transfers.text.take().is_some() {
                self.give_files(|to| to.give(unnamed(What::Cancel)));
            }
            return false;
        };
        let broken_off = self.transfers.text.take().is_some();
        if let Some(unfinished) = self.arriving.file.take() {
            self.let_go(unfinished);
        }
        let text = std::mem::take(command);
        if start.is_none() {
            self.transfers.text = Some(Fours::default());
        }
        self.give_files(move |to| {
            if broken_off {
                to.give(unnamed(What::Cancel));
            }
            begun.into_iter().for_each(|said| to.give(said));
            if let Some(start) = start {
                pour(to, &mut Fours::default(), &text[start..], true);
            }
        });
        true
    }
}

/// Why something does not come or go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Refused,
    Missing,
    Busy,
    Failed,
    Invalid,
    TooLarge,
    TooMany,
    Full,
}

impl Fault {
    fn code(self) -> &'static str {
        match self {
            Self::Refused => "EPERM",
            Self::Missing => "ENOENT",
            Self::Busy => "EBUSY",
            Self::Failed => "EIO",
            Self::Invalid => "EINVAL",
            Self::TooLarge => "EFBIG",
            Self::TooMany => "EMFILE",
            Self::Full => "ENOSPC",
        }
    }
}

/// How it stands with a transfer or with one of its files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status<'a> {
    /// It may begin, or is done: where the file is and how large.
    Done { name: Option<&'a str>, size: Option<u64> },
    /// Data may come for a file that will be called so.
    Started(&'a str),
    Progress(u64),
    Canceled,
    Fault(Fault, &'a str),
}

/// Writes answers for one transfer. kitty's client reads no base64 with `=` at its end.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Teller {
    pub id: String,
    pub quiet: Quiet,
}

impl Teller {
    fn packet(&self, action: &str, file: &str, fill: impl FnOnce(&mut String)) -> String {
        let mut out = format!("\x1b]5113;ac={action};id={}", self.id);
        if !file.is_empty() {
            let _ = write!(out, ";fid={file}");
        }
        fill(&mut out);
        out.push_str("\x1b\\");
        out
    }

    /// For a file, or for all of it if that has no name. `None` if the program wants no such answer.
    pub fn status(&self, file: &str, status: Status) -> Option<String> {
        let most = if matches!(status, Status::Fault(..)) { Quiet::Faults } else { Quiet::All };
        (self.quiet <= most).then(|| self.told(file, status))
    }

    fn told(&self, file: &str, status: Status) -> String {
        let (word, name, size) = match status {
            Status::Done { name, size } => ("OK".into(), name, size),
            Status::Started(name) => ("STARTED".into(), Some(name), None),
            Status::Progress(size) => ("PROGRESS".into(), None, Some(size)),
            Status::Canceled => ("CANCELED".into(), None, None),
            Status::Fault(fault, why) => (format!("{}:{why}", fault.code()), None, None),
        };
        self.packet("status", file, |out| {
            let _ = write!(out, ";st={}", PLAIN.encode(word));
            if let Some(name) = name {
                let _ = write!(out, ";n={}", PLAIN.encode(name));
            }
            if let Some(size) = size {
                let _ = write!(out, ";sz={size}");
            }
        })
    }

    /// Something that is there: what was asked for or lies in it. Its own name is `entry.file`,
    /// that of the folder it is in `parent`, and `target` is what a link leads to.
    pub fn listed(&self, asked: &str, entry: &Entry, parent: &str, target: &str) -> String {
        self.packet("file", asked, |out| {
            let name = entry.name.as_deref().unwrap_or("");
            let _ = write!(out, ";st={};n={};ft={}", PLAIN.encode(&entry.file), PLAIN.encode(name), entry.kind.word());
            for (key, number) in [("sz", entry.size.map(|n| n as i64)), ("mod", entry.modified), ("prm", entry.permissions.map(i64::from))] {
                if let Some(number) = number {
                    let _ = write!(out, ";{key}={number}");
                }
            }
            if !parent.is_empty() {
                let _ = write!(out, ";pr={parent}");
            }
            if !target.is_empty() {
                let _ = write!(out, ";d={}", PLAIN.encode(target));
            }
        })
    }

    /// The end of the list, with the person's own folder, from which `~` counts. It is told
    /// however little a program wants to hear, as it could not go on without.
    pub fn all_listed(&self, home: &str) -> String {
        self.told("", Status::Done { name: Some(home), size: None })
    }

    /// Data of a file, after which more comes or not.
    pub fn data(&self, file: &str, data: &[u8], last: bool) -> String {
        let mut out = String::with_capacity(data.len() / 3 * 4 + 64 * (data.len() / CHUNK + 1));
        let mut parts = data.chunks(CHUNK).peekable();
        while let Some(part) = parts.next() {
            let ends = last && parts.peek().is_none();
            out += &self.packet(if ends { "end_data" } else { "data" }, file, |out| {
                out.push_str(";d=");
                PLAIN.encode_string(part, out);
            });
        }
        if data.is_empty() && last {
            out = self.packet("end_data", file, |_| ());
        }
        out
    }
}
