//! What windows and the daemon say to each other: two lengths, so many bytes of JSON, and so
//! many that are passed on as they are: what a shell printed, its variables, or how the windows
//! are. A terminal travels with the message that speaks of it, and a
//! note beside it, each system in its own way.
//!
//! Either side may be older than the other. A message that one does not know is answered
//! with a refusal and changes nothing.

#[cfg(unix)]
use crate::system::reading;
use crate::system::{self, Line, Note, head, put};
use crate::views::Counts;
use crate::{PART, WHOLE};
use anyhow::{Context, Result, bail};
use ori_pty::{Size, Spec, Terminal, Variables};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::{Read, Write};

/// Goes up when an older side could take a message for something else than it is, and when new
/// shells are to have what an older daemon cannot do. An update ends no daemon, and with the same
/// number the old one would be asked for new shells too, for as long as one of its own is open.
///
/// 5 and 6 say the same. On Windows the shells of a daemon with 5 cannot be stopped by Ctrl+C, so new
/// ones must not begin there. Elsewhere nothing is wrong with it, and with another number a person
/// who goes back to the version before would not find the shells that are open. The next is 7
/// everywhere.
pub const PROTOCOL: u32 = if cfg!(windows) { 6 } else { 5 };

/// The longest message, in bytes, and the longest that is passed on with it.
const LONGEST: usize = 64 << 20;

/// Set in the length of what is passed on if another part follows it: its length and so many
/// bytes. Only to one that said in its greeting that it takes parts.
const MORE: u32 = 1 << 31;

/// Room for so much of a message is made at once. More is made as it comes, and not for what is
/// only promised.
const ROOM: usize = 64 << 10;

/// A shell. Numbers are not used again, by later daemons either.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ShellId(pub u64);

/// From a window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Hello {
        protocol: u32,
        version: String,
        /// It can go on with a shell that others are to show as well.
        #[serde(default)]
        shares: bool,
        /// The line of the same window that came first, by the number that it was told.
        #[serde(default)]
        beside: Option<u64>,
        /// It takes what comes in parts.
        #[serde(default)]
        parts: bool,
    },
    /// With the folder and, as [`pack`] writes them, all variables of who asks: those of the
    /// daemon are of the time when it was started.
    Start { spec: Spec, size: Size },
    /// This one gives up a shell that another asks for, once it is told to. Not answered.
    Yields,
    /// Takes up one that nobody has, or that is given up for it.
    Take { shell: ShellId },
    /// Lets go of one that is to run on, with its state. Nothing is answered to this, nor to
    /// the next.
    Leave { shell: ShellId },
    End { shell: ShellId },
    /// What was handed over is here. Said only where it has to be fetched, and not answered.
    Got { shell: ShellId },
    /// Only where a window cannot tell the terminal itself. Not answered.
    Resize { shell: ShellId, size: Size },
    /// With the windows, tabs and splits, in the words of who says it. Not answered either.
    Keep,
    /// With the same of windows that are closed while who says it goes on. These shells were
    /// left there. Not answered.
    SetDown { shells: Vec<ShellId> },
    List,
    /// Shows one beside those who have it. Whoever asks this shows no other shell on the same
    /// line, and is told all that follows there. One that only watches never gets the terminal,
    /// and what it types is dropped.
    Join { shell: ShellId, size: Size, watches: bool, counts: Counts },
    /// Hands back the terminal of one that others are to show as well, with its state, and
    /// joins them.
    Give { shell: ShellId, size: Size, watches: bool, counts: Counts },
    /// It has ended there, or cannot be given.
    Keeps { shell: ShellId },
    /// What was typed there, or answered to a program, comes with it.
    Typed { answer: bool },
    /// So much of what was printed was read.
    Read { length: usize },
    Watch { on: bool },
    /// The person has the shell have the size of this one.
    Choose,
    /// Whose size counts.
    Count { counts: Counts },
    /// The person cleared the terminal there, and the copy of what all show is to be as that.
    Clear { screen_too: bool },
    /// Has the console of one drop its copy of the screen but for the row with the cursor. Only to
    /// who said that it can. Not answered.
    ClearAround { shell: ShellId },
    /// How many lines above the screen a copy of it is to hold. Only to one that said that it
    /// knows this, as each refusal is taken for the answer to a question. Not answered.
    Hold { shell: ShellId, lines: usize },
}

/// From the daemon.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tell {
    Hello {
        protocol: u32,
        version: String,
        /// The number of this line.
        #[serde(default)]
        line: Option<u64>,
        /// It knows [`Ask::Clear`].
        #[serde(default)]
        clears: bool,
        /// One of several that show a shell may go while much is printed. With one of before the
        /// program could stand still for good on a Mac.
        #[serde(default)]
        shares: bool,
        /// It knows [`Ask::Hold`], and takes what comes in parts.
        #[serde(default)]
        holds: bool,
    },
    /// Its terminal comes with it, and a note to be kept while the window has it.
    Started {
        shell: ShellId,
        pid: Option<u32>,
        #[serde(default = "redraws")]
        redraws: bool,
        /// It passes [`Ask::ClearAround`] on to a console that can do that.
        #[serde(default)]
        clears: bool,
    },
    /// The same, with its state.
    Taken {
        shell: ShellId,
        pid: Option<u32>,
        size: Size,
        blank: bool,
        #[serde(default = "redraws")]
        redraws: bool,
        /// It passes [`Ask::ClearAround`] on to a console that can do that.
        #[serde(default)]
        clears: bool,
    },
    Exited { shell: ShellId, code: u32 },
    /// To one that yields: somebody else asks for it.
    Wanted { shell: ShellId },
    /// Others are to show it as well.
    Share { shell: ShellId },
    /// Its terminal comes with it, except to one that watches. It is only to be asked, not read.
    Joined { shell: ShellId, pid: Option<u32> },
    /// The state of it, to go on from.
    Again { size: Size },
    /// What it printed.
    Printed,
    /// What comes next was printed for this size.
    Resized { size: Size },
    /// Whether this view is the one that answers programs.
    Answers { on: bool },
    /// Nobody else shows it now. The terminal comes with it, to be read from here on.
    Alone { shell: ShellId },
    /// All that was typed before is behind, and what the terminal has not taken comes with it.
    Yours,
    /// With what windows kept that are gone and left shells.
    Listed { shells: Vec<Listed>, kept: Vec<String> },
    Refused { why: String },
}

/// Whether a terminal draws its screen again itself, from a daemon that does not say: it has only
/// the console of the system.
fn redraws() -> bool {
    cfg!(windows)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub shell: ShellId,
    pub pid: Option<u32>,
    /// Whether a window has it.
    pub held: bool,
}

/// What travels with a message beside its words.
#[derive(Default)]
pub struct With<'a> {
    /// What the message says goes with it. The state of a terminal is bytes that bring another
    /// one there, and may end within a letter.
    pub rest: &'a [u8],
    /// A terminal and a note.
    pub handed: Option<&'a (Terminal, Note)>,
}

/// A message, if it is one that is known here, and what came with it.
pub struct Received<T> {
    pub message: serde_json::Result<T>,
    pub rest: Vec<u8>,
    pub handed: Option<(Terminal, Note)>,
}

pub fn send<T: Serialize>(stream: &Line, message: &T, with: With) -> Result<()> {
    let body = serde_json::to_vec(message)?;
    if body.len() > LONGEST || with.rest.len() > WHOLE {
        bail!("a message of {} and {} bytes is too long", body.len(), with.rest.len());
    }
    let mut parts = with.rest.chunks(PART).peekable();
    let first = parts.next().unwrap_or_default();
    let length = |part: &[u8], more: bool| (part.len() as u32 | if more { MORE } else { 0 }).to_le_bytes();
    let mut frame = Vec::with_capacity(8 + body.len() + first.len());
    frame.extend((body.len() as u32).to_le_bytes());
    frame.extend(length(first, parts.peek().is_some()));
    frame.extend(body);
    frame.extend(first);
    put(stream, &frame, with.handed)?;
    while let Some(part) = parts.next() {
        let mut to = stream;
        to.write_all(&length(part, parts.peek().is_some()))?;
        to.write_all(part)?;
    }
    Ok(())
}

/// What reads the rest of a message.
#[cfg(windows)]
fn reading(line: &Line) -> &Line {
    line
}

/// `None` once the other side has left.
pub fn receive<T: DeserializeOwned>(stream: &Line) -> Result<Option<Received<T>>> {
    let mut lengths = [0; 8];
    let Some(handed) = head(stream, &mut lengths)? else { return Ok(None) };
    let part = |length: u32| -> Result<Vec<u8>> {
        let length = length as usize;
        if length > LONGEST {
            bail!("a message of {length} bytes is too long");
        }
        let mut bytes = Vec::with_capacity(length.min(ROOM));
        reading(stream).take(length as u64).read_to_end(&mut bytes)?;
        if bytes.len() < length {
            bail!("the other side left in the middle of a message");
        }
        Ok(bytes)
    };
    let [body, mut length] = [&lengths[..4], &lengths[4..]].map(|four| u32::from_le_bytes(four.try_into().unwrap_or_default()));
    let (body, mut rest) = (part(body)?, part(length & !MORE)?);
    while length & MORE != 0 {
        let (mut four, mut from) = ([0; 4], reading(stream));
        from.read_exact(&mut four)?;
        length = u32::from_le_bytes(four);
        rest.extend(part(length & !MORE)?);
        if rest.len() > WHOLE {
            bail!("what comes in parts is too long");
        }
    }
    Ok(Some(Received { message: serde_json::from_slice(&body), rest, handed }))
}

/// Variables with their names, each after its length. They need not be text.
pub fn pack(variables: &Variables) -> Vec<u8> {
    let mut all = Vec::new();
    for one in variables.iter().flat_map(|(name, value)| [name, value]) {
        let bytes = system::bytes(one);
        all.extend((bytes.len() as u32).to_le_bytes());
        all.extend(bytes);
    }
    all
}

pub fn unpack(mut all: &[u8]) -> Result<Variables> {
    let mut words = Vec::new();
    while !all.is_empty() {
        let (length, rest) = all.split_first_chunk().context("the list of environment variables was cut off")?;
        let (word, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize).context("the list of environment variables was cut off")?;
        words.push(system::word(word));
        all = rest;
    }
    let mut words = words.into_iter();
    Ok(std::iter::from_fn(|| words.next().zip(words.next())).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variables_arrive_as_they_were_whatever_is_in_them() {
        #[cfg(unix)]
        let odd = <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(b"/srv/f\xfcr".into());
        #[cfg(windows)]
        let odd = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0x43, 0x3a, 0x5c, 0xdcfc]);
        let all: Variables = vec![("HOME".into(), odd), ("EMPTY".into(), "".into()), ("=C:".into(), "a=b\n\u{fc}".into())];
        let packed = pack(&all);
        assert_eq!(unpack(&packed).unwrap(), all);
        assert_eq!(unpack(&[]).unwrap(), []);
        assert!(unpack(&packed[..packed.len() - 1]).is_err());
        assert!(unpack(&[255; 6]).is_err());
    }
}
