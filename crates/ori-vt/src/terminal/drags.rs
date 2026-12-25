//! What a program says of things that are dragged out of it: the other half of kitty's OSC 72.
//! Here it is only taken apart, and what the program is told is put together. A drag begins by
//! the hand of a person and never by what a program prints.

use super::base64::{BASE64, Fours};
use super::words::{Pairs, plain};
use super::{Machine, Terminal};
use base64::Engine;
use std::fmt::Write;

/// Kinds of data, and the bytes of a name of one.
const KINDS: usize = 64;
const NAME: usize = 256;
/// What the protocol has everybody take before a drag begins. Programs give what they have there
/// already, so that the target need not wait for them.
const AHEAD: usize = 64 << 20;
/// All pictures of one drag together, which are as large as a thumb.
const PICTURES: usize = 4 << 20;
const MOST_PICTURES: u32 = 16;
/// Of text in one sequence. The protocol has 4096 bytes, which not every program keeps to.
const PART: usize = 64 << 10;

/// What a program says about a drag that a person began in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// What there is, and what may be done with it.
    Kinds { copies: bool, moves: bool, kinds: Vec<String> },
    /// Data that it gives before anybody asks, for a kind by its place from 0. What was given
    /// once the drag starts is all, also if its end was not told. Only its size is bounded here.
    Ahead { kind: u32, part: Part },
    /// The same for a picture to show at the pointer. Nobody has looked whether it is as large
    /// as it says.
    Picture { number: u32, look: Look, part: Part },
    /// All is said, and the drag may start.
    Start,
    /// It would like another of its pictures, or none if there is no such.
    Show(u32),
    /// Data that was asked for.
    Data { kind: u32, part: Part },
    Fails { kind: u32, why: String },
    /// A file for another computer.
    File { place: Place, is: Is, part: Part },
    /// The drag has to end, or is not to begin, and the program needs not be told. It also
    /// comes when the program is gone.
    Stop { why: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub data: Vec<u8>,
    pub last: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    Rgb { width: u32, height: u32 },
    Rgba { width: u32, height: u32 },
    Png,
    /// Text so many times as large as usual, as a fraction, on a ground that is solid at 1024.
    Text { size: (u32, u32), solid: u32 },
}

/// Which file it is: one of the list, from 1, or an entry of a folder, from 1 too, by the number
/// that the folder was given with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Place {
    pub item: u32,
    pub within: Option<(i32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    File,
    /// With what it leads to, if the program knows: 1 for a file and 2 for a folder.
    Link(u32),
    /// Its data are the names in it, with zero bytes between.
    Folder(i32),
}

/// What a program is told of a drag that began in it. What it was offered as and asked for goes
/// by places from 0, files by those in their list from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tell<'a> {
    /// A person drags from this cell, and from this pixel.
    Begins { cell: (usize, usize), pixel: (i32, i32) },
    Started,
    /// It cannot start or go on, by a name of POSIX such as `EPERM`.
    Refused(&'a str),
    /// A target would take it, and likely this kind.
    Accepted(u32),
    /// What the target is about to do now: 0 nothing, 1 copy, 2 move.
    Would(u32),
    Dropped,
    Wants(u32),
    WantsFile(u32),
    Cancelled,
    /// It is through, and this was done, if the target has said so itself. A program deletes
    /// what was moved, so what the target was only about to do may never stand here.
    Done(Option<u32>),
}

/// Is given what a program says, on the thread that feeds the terminal. The number says which
/// terminal it was.
///
/// Data comes while nobody holds the terminal, so this may wait for a target that reads slowly.
/// That holds back this program and no other. All else comes while the terminal is held, and
/// nothing may be waited for then, nor may the terminal be asked for anything.
pub type Takes = fn(u64, Said);

/// A program that lets things be dragged out of it.
#[derive(Default)]
pub(super) struct Source {
    id: u32,
    machine: String,
    stage: Stage,
    /// The data that comes in parts, and letters of it that do not make whole bytes yet.
    open: Option<Open>,
    text: Fours,
    /// The last part said that another follows, which need not say of what.
    more: bool,
    names: String,
    ahead: usize,
    pictures: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Stage {
    #[default]
    Idle,
    /// A person drags, and the program has not said what.
    Asked,
    /// It has so many kinds.
    Offered(u32),
    Started(u32),
}

/// What data is for. Only the first of its parts has to say so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Open {
    Kinds(u32),
    Ahead(u32),
    Picture(u32, Look),
    Data(u32),
    File(Place, Is),
}

const SPOILED: &str = "EINVAL";
const TOO_MUCH: &str = "EFBIG";
const NOT_NOW: &str = "EPERM";

impl Terminal {
    /// Has what programs say of drags out of them taken by this. Without it none can begin.
    ///
    /// Nobody here can end a wait in it. Its owner has to, before anything waits for the thread
    /// that feeds the terminal: when the pane closes, when the terminal is left to another, when
    /// the person stops the drag, and when the target is gone. A target may well never read.
    pub fn take_drags(&mut self, takes: Takes, number: u64) {
        self.state.tells_drags = Some((takes, number));
    }

    /// The computer that a program runs on, as it names it, if it lets things be dragged out.
    /// Without this a press and a movement of the mouse are for the program or select text.
    pub fn drags_from(&self) -> Option<&str> {
        self.state.gives_drags.as_ref().map(|s| s.machine.as_str())
    }

    /// The bytes that tell the program. Write them like what a person types, which is never
    /// refused, and not like an answer, which is dropped if many wait: this has moved on with
    /// them, and a program that misses an end waits for ever. Only [`Tell::Accepted`] and
    /// [`Tell::Would`] may be dropped then, as the next one says all of it again.
    /// Where a faulty message ends the drag, the program hears that by an answer, and misses it
    /// only if it reads none of them.
    ///
    /// There are none if the program knows of no drag that this could be about. It has ended it
    /// then, or was told of the end, and [`Said::Stop`] has come. From [`Tell::Started`] until
    /// that or an end told here there are always some, and [`Tell::Cancelled`] has them as soon
    /// as the drag has begun. A drag that is under way does not go over to another terminal, so
    /// it is cancelled before that.
    pub fn tell_drag(&mut self, what: Tell) -> Option<Vec<u8>> {
        self.state.tells_drags?;
        let source = self.state.gives_drags.as_mut()?;
        let started = matches!(source.stage, Stage::Started(_));
        // One that has not started is no drag yet for the program, so it cannot be cancelled.
        let what = if what == Tell::Cancelled && !started { Tell::Refused(NOT_NOW) } else { what };
        let (fits, stage) = match what {
            Tell::Begins { .. } => (!started, Stage::Asked),
            Tell::Started => match source.stage {
                Stage::Offered(kinds) => (true, Stage::Started(kinds)),
                _ => (false, Stage::Idle),
            },
            Tell::Refused(_) => (source.stage != Stage::Idle, Stage::Idle),
            Tell::Cancelled | Tell::Done(_) => (started, Stage::Idle),
            _ => (started, source.stage),
        };
        if !fits {
            return None;
        }
        if source.stage != stage {
            source.begin(stage);
        }
        Some(source.told(what).into_bytes())
    }
}

impl Source {
    fn begin(&mut self, stage: Stage) {
        (self.stage, self.open, self.text, self.more) = (stage, None, Fours::default(), false);
        if !matches!(stage, Stage::Started(_)) {
            (self.names, self.ahead, self.pictures) = (String::new(), 0, 0);
        }
    }

    fn told(&self, what: Tell) -> String {
        let id = if self.id > 0 { format!(":i={}", self.id) } else { String::new() };
        let (keys, text) = match what {
            Tell::Begins { cell, pixel } => (format!("t=o:x={}:y={}:X={}:Y={}", cell.0, cell.1, pixel.0, pixel.1), ""),
            Tell::Started => ("t=E".into(), "OK"),
            Tell::Refused(why) => ("t=E".into(), why),
            Tell::Accepted(kind) => (format!("t=e:x=1:y={kind}"), ""),
            Tell::Would(does) => (format!("t=e:x=2:o={does}"), ""),
            Tell::Dropped => ("t=e:x=3".into(), ""),
            Tell::Cancelled => ("t=e:x=4:y=1".into(), ""),
            Tell::Done(None) => ("t=e:x=4:y=0".into(), ""),
            Tell::Done(Some(did)) => (format!("t=e:x=4:y=0:o={did}"), ""),
            Tell::Wants(kind) => (format!("t=e:x=5:y={kind}"), ""),
            Tell::WantsFile(item) => (format!("t=k:x={item}"), ""),
        };
        format!("\x1b]72;{keys}{id}{}{text}\x1b\\", if text.is_empty() { "" } else { ";" })
    }

    /// Takes a part of data, and gives what is to be said of it.
    fn take(&mut self, open: Open, text: &str, more: bool) -> Result<Option<Said>, &'static str> {
        self.more = more;
        if self.open != Some(open) {
            // Letters without the rest of them would be missing without a word.
            if !self.text.is_whole() {
                return Err(SPOILED);
            }
            (self.open, self.text) = (Some(open), Fours::default());
            if let Open::Kinds(_) = open {
                self.names.clear();
            }
        }
        if let Open::Kinds(does) = open {
            if self.names.len() + text.len() > KINDS * (NAME + 1) {
                return Err(TOO_MUCH);
            }
            self.names.push_str(text);
            if more {
                return Ok(None);
            }
            self.open = None;
            let kinds: Vec<String> = std::mem::take(&mut self.names).split(' ').filter(|n| !n.is_empty()).map(plain).collect();
            if kinds.len() > KINDS || kinds.iter().any(|n| n.len() > NAME) {
                return Err(TOO_MUCH);
            }
            if kinds.is_empty() {
                return Err(SPOILED);
            }
            self.stage = Stage::Offered(kinds.len() as u32);
            return Ok(Some(Said::Kinds { copies: does & 1 != 0, moves: does & 2 != 0, kinds }));
        }
        if text.len() > PART {
            return Err(TOO_MUCH);
        }
        // Only a part without text ends it. One with text that says no more follows ends no more
        // than its own letters.
        let ends = text.is_empty() && !more;
        let mut data = Vec::new();
        let mut whole = true;
        let mut decode = |text: &[u8]| whole &= BASE64.decode_vec(text, &mut data).is_ok();
        self.text.take(text.as_bytes(), &mut decode);
        if !more {
            decode(&self.text.end());
        }
        if ends {
            self.open = None;
        }
        if !whole {
            return Err(SPOILED);
        }
        match open {
            Open::Ahead(_) => self.ahead += data.len(),
            Open::Picture(..) => self.pictures += data.len(),
            _ => {}
        }
        if self.ahead > AHEAD || self.pictures > PICTURES {
            return Err(TOO_MUCH);
        }
        if data.is_empty() && !ends {
            return Ok(None);
        }
        Ok(open.said(Part { data, last: ends }))
    }
}

impl Open {
    fn said(self, part: Part) -> Option<Said> {
        Some(match self {
            Self::Ahead(kind) => Said::Ahead { kind, part },
            Self::Picture(number, look) => Said::Picture { number, look, part },
            Self::Data(kind) => Said::Data { kind, part },
            Self::File(place, is) => Said::File { place, is, part },
            Self::Kinds(_) => return None,
        })
    }
}

impl Machine {
    /// Takes what a program says of drags out of it. Says whether it was that.
    pub(super) fn drag_out(&mut self, keys: &str, text: &str) -> bool {
        let key = |name: &str| Pairs::new(keys, ':').first(name);
        let number = |name: &str| key(name).and_then(|v| v.parse::<i32>().ok());
        let count = |name: &str| number(name).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
        let more = count("m") == 1;
        if key("t") == Some("o") && number("x") == Some(1) {
            let source = self.gives_drags.get_or_insert_default();
            source.id = count("i");
            source.machine = text.chars().filter(|c| !c.is_control()).take(super::drops::MAX_MACHINE).collect();
            return true;
        }
        let Some(source) = &mut self.gives_drags else { return matches!(key("t"), Some("o" | "p" | "P" | "e" | "E" | "k")) };
        let place = || {
            let within = number("Y").filter(|n| *n != 0).map(|folder| (folder, count("y")));
            let place = Place { item: count("x"), within };
            (place.item > 0 && within.is_none_or(|w| w.1 > 0)).then_some(place)
        };
        let look = || {
            let (width, height) = (count("X"), count("Y"));
            let sized = width > 0 && height > 0;
            match count("y") {
                0 => Some(Look::Text { size: (width.max(1), height.max(1)), solid: count("o").min(1024) }),
                24 if sized => Some(Look::Rgb { width, height }),
                32 if sized => Some(Look::Rgba { width, height }),
                100 => Some(Look::Png),
                _ => None,
            }
        };
        let kinds = match source.stage {
            Stage::Offered(kinds) | Stage::Started(kinds) => kinds,
            _ => 0,
        };
        let started = matches!(source.stage, Stage::Started(_));
        let offered = matches!(source.stage, Stage::Offered(_));
        let open = match key("t") {
            // Only the first part has to say what it is of. Another text without a word of that is
            // the rest of something else.
            None if source.open.is_some() && (source.more || text.is_empty()) => source.open.ok_or(SPOILED),
            Some("o") => match number("x") {
                Some(2) => {
                    self.keep_drags();
                    return true;
                }
                // Nobody drags here, or no longer.
                _ if source.stage == Stage::Idle => Err(NOT_NOW),
                _ if started => Err(SPOILED),
                _ => match (source.open, count("o") & 3) {
                    (Some(open @ Open::Kinds(_)), _) => Ok(open),
                    (_, 0) => Err(SPOILED),
                    (_, does) => Ok(Open::Kinds(does)),
                },
            },
            // What is still under way when a drag has ended is meant for nobody, also if the next
            // has begun: a program says what it has before it gives anything of that.
            Some("p" | "e" | "k") if matches!(source.stage, Stage::Idle | Stage::Asked) => return true,
            Some("E") if source.stage == Stage::Idle => return true,
            Some("p") if !offered => Err(SPOILED),
            Some("p") => match number("x").unwrap_or(0) {
                kind @ 0.. if (kind as u32) < kinds => Ok(Open::Ahead(kind as u32)),
                0.. => Err(SPOILED),
                before => match (source.open, before.unsigned_abs() - 1) {
                    (_, MOST_PICTURES..) => Err(TOO_MUCH),
                    (Some(open @ Open::Picture(same, _)), number) if same == number => Ok(open),
                    (_, number) => look().map(|look| Open::Picture(number, look)).ok_or(SPOILED),
                },
            },
            Some("P") => match number("x").unwrap_or(0) {
                0.. if offered || started => {
                    self.say_drag(Said::Show(count("x")));
                    return true;
                }
                0.. => return true,
                _ if offered => {
                    self.say_drag(Said::Start);
                    return true;
                }
                _ => Err(NOT_NOW),
            },
            Some("E") => {
                let why: String = plain(text).chars().take(NAME).collect();
                match number("y") {
                    Some(kind @ 0..) if started && (kind as u32) < kinds => self.say_drag(Said::Fails { kind: kind as u32, why }),
                    _ => {
                        source.begin(Stage::Idle);
                        self.say_drag(Said::Stop { why });
                    }
                }
                return true;
            }
            Some("e" | "k") if !started => Err(SPOILED),
            Some("e") => Some(count("y")).filter(|kind| *kind < kinds).map(Open::Data).ok_or(SPOILED),
            Some("k") => match (source.open, place(), number("X").unwrap_or(0)) {
                // Its later parts need not say again what it is.
                (Some(open @ Open::File(same, _)), Some(place), _) if same == place => Ok(open),
                (_, None, _) => Err(SPOILED),
                (_, Some(place), 0) => Ok(Open::File(place, Is::File)),
                (_, Some(place), 1) => Ok(Open::File(place, Is::Link(count("T")))),
                (_, Some(place), folder) => Ok(Open::File(place, Is::Folder(folder))),
            },
            _ => return false,
        };
        match open.and_then(|open| source.take(open, text, more)) {
            Ok(None) => {}
            Ok(Some(said)) => self.say_drag(said),
            Err(why) => {
                let was = std::mem::replace(&mut source.stage, Stage::Idle);
                source.begin(Stage::Idle);
                let answer = source.told(Tell::Refused(why));
                self.reply(answer);
                if matches!(was, Stage::Offered(_) | Stage::Started(_)) {
                    self.say_drag(Said::Stop { why: why.into() });
                }
            }
        }
        true
    }

    /// Nothing can be dragged out any more, also once the program that offered it is gone.
    pub(super) fn keep_drags(&mut self) {
        let under_way = self.gives_drags.take().is_some_and(|s| matches!(s.stage, Stage::Offered(_) | Stage::Started(_)));
        if under_way && let Some((takes, number)) = self.tells_drags {
            takes(number, Said::Stop { why: String::new() });
        }
    }

    fn say_drag(&mut self, said: Said) {
        let Some((takes, number)) = self.tells_drags else { return };
        match said {
            Said::Ahead { .. } | Said::Picture { .. } | Said::Data { .. } | Said::File { .. } => self.aside(move || takes(number, said), |_, ()| ()),
            said => takes(number, said),
        }
    }

    /// Another number, of three bits, whenever that is another, but for some of the names.
    pub(super) fn drags_key(&self) -> u128 {
        self.gives_drags.as_ref().map_or(0, |s| 1 | (!s.machine.is_empty() as u128) << 1 | (s.id as u128 & 1) << 2)
    }

    pub(super) fn drags_again(&self, out: &mut String) {
        if let Some(source) = &self.gives_drags {
            let id = if source.id > 0 { format!(":i={}", source.id) } else { String::new() };
            let _ = write!(out, "\x1b]72;t=o:x=1{id};{}\x1b\\", source.machine);
        }
    }
}
