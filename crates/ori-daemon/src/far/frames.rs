//! What goes over the line between two machines: a letter for its kind, the number of a shell,
//! a length and so many bytes. Whoever shows a shell chooses its number, so that nobody waits
//! for an answer before going on.
//!
//! What a shell prints goes only as far as there is credit for it, which comes back as it is
//! read. So one that floods neither fills the memory nor stands in the way of the others.

use anyhow::{Context, Result, bail};
use ori_pty::{Size, Spec};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::io::Read;
use std::path::PathBuf;

/// Goes up when an older side could take a message for something else than it is: the two then
/// do not join each other. What an older side only does not know is a field of the greeting.
pub const LANGUAGE: u32 = 1;

/// How many bytes of one shell may be on their way. More makes a flood faster over a long
/// line, and Ctrl+C later: at a tenth of a second there and back this lets 2.5 MB through each
/// second.
pub const CREDIT: usize = 256 << 10;

/// The same of the state of one that is taken up. More of it than of what is printed, as all of
/// it is waited for: at a tenth of a second there and back this lets 20 MB through each second.
pub const AHEAD: usize = 2 << 20;

/// The longest that is sent in one piece, so that a flood lets others in between.
pub const PIECE: usize = 16 << 10;

/// The longest that is taken from the other side, which is not trusted with our memory.
const LONGEST: usize = 64 << 20;

const HEAD: usize = 13;

/// From whoever shows the shells.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    Hello {
        language: u32,
        version: String,
        /// It can read a folder whose name is no text. Those of before end the line at one.
        #[serde(default)]
        any_folder: bool,
        /// It knows [`News::More`].
        #[serde(default)]
        parts: bool,
    },
    Start {
        #[serde(with = "abroad")]
        spec: Spec,
        size: Size,
    },
    /// Takes up one that nobody has, by the number that it has there.
    Take { number: u64 },
    Resize { size: Size },
    /// The person cleared what is shown, and the copy there is to be as that. Only to a side that
    /// said in its greeting that it knows this.
    Clear { screen_too: bool },
    /// How many lines above the screen the copy there is to hold. Only to a side that said in its
    /// greeting that it knows this.
    Hold { lines: usize },
    /// Lets go of one that is to run on.
    Leave,
    End,
    /// How the windows are, for whoever takes up what the line leaves. Of no shell, as the next two.
    Keep { windows: String },
    /// The same of windows whose shells were just left.
    SetDown { windows: String, shells: Vec<u64> },
    /// Asks for what runs there without a window.
    List,
}

/// From where the shells are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum News {
    Hello {
        language: u32,
        version: String,
        /// It knows [`Order::Clear`]. Those of before end the line at one.
        #[serde(default)]
        clears: bool,
        /// It knows [`Order::Hold`], which is the same with those of before.
        #[serde(default)]
        holds: bool,
    },
    Started { number: Option<u64> },
    /// The state of its terminal comes with it.
    Taken {
        number: u64,
        size: Size,
        blank: bool,
        /// That is only its beginning, and [`News::More`] follows.
        #[serde(default)]
        more: bool,
    },
    /// Some more of that state, which is all there if it is the `last`. Only to a side that said
    /// in its greeting that it knows this. What is read of it comes back as credit, as with what is
    /// printed, and other shells are heard in between.
    More { last: bool },
    /// What runs in it and where, as that has changed.
    Now {
        running: Option<String>,
        /// One that is no text goes only to a side that said it can read it.
        #[serde(serialize_with = "folder::told", deserialize_with = "folder::deserialize")]
        directory: Option<PathBuf>,
    },
    Exited { code: u32 },
    /// It could not be started or taken up, and is no more.
    Refused { why: String },
    /// The shells that nobody shows, and what windows kept that left some.
    Left { shells: Vec<u64>, kept: Vec<String> },
}

/// A folder of the machine where the shells are, whose paths are bytes that need not be text.
/// It goes over the line as those bytes, whatever system writes or reads it, or as text.
mod folder {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use std::path::{Path, PathBuf};

    #[derive(Serialize, Deserialize)]
    enum Written {
        Unix(Vec<u8>),
    }

    #[derive(Serialize, Deserialize)]
    #[serde(untagged)]
    enum Told {
        Text(String),
        Bytes(Written),
    }

    pub fn serialize<S: Serializer>(folder: &Option<PathBuf>, to: S) -> Result<S::Ok, S::Error> {
        folder.as_deref().map(|f| Written::Unix(bytes(f))).serialize(to)
    }

    /// As text if it is some, which every version reads.
    pub fn told<S: Serializer>(folder: &Option<PathBuf>, to: S) -> Result<S::Ok, S::Error> {
        let told = |f: &Path| String::from_utf8(bytes(f)).map_or_else(|e| Told::Bytes(Written::Unix(e.into_bytes())), Told::Text);
        folder.as_deref().map(told).serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<PathBuf>, D::Error> {
        Ok(Option::<Told>::deserialize(from)?.map(|told| match told {
            Told::Text(text) => path(text.into_bytes()),
            Told::Bytes(Written::Unix(bytes)) => path(bytes),
        }))
    }

    #[cfg(unix)]
    fn bytes(path: &Path) -> Vec<u8> {
        std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str()).to_vec()
    }

    #[cfg(unix)]
    fn path(bytes: Vec<u8>) -> PathBuf {
        <std::ffi::OsString as std::os::unix::ffi::OsStringExt>::from_vec(bytes).into()
    }

    #[cfg(windows)]
    fn bytes(path: &Path) -> Vec<u8> {
        narrow(std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()))
    }

    #[cfg(windows)]
    fn path(bytes: Vec<u8>) -> PathBuf {
        <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&widen(&bytes)).into()
    }

    /// Bytes that are no text become halves of pairs, which no text has, so that Windows can
    /// keep them and give them back.
    #[cfg(any(windows, test))]
    pub fn widen(bytes: &[u8]) -> Vec<u16> {
        let odd = |b: &u8| 0xdc00 + u16::from(*b);
        bytes.utf8_chunks().flat_map(|c| c.valid().encode_utf16().chain(c.invalid().iter().map(odd)).collect::<Vec<_>>()).collect()
    }

    #[cfg(any(windows, test))]
    pub fn narrow(wide: impl Iterator<Item = u16>) -> Vec<u8> {
        let mut out = Vec::new();
        for one in char::decode_utf16(wide) {
            match one.map_err(|half| half.unpaired_surrogate()) {
                Ok(sign) => out.extend(sign.encode_utf8(&mut [0; 4]).bytes()),
                Err(odd @ 0xdc80..=0xdcff) => out.push(odd as u8),
                // A name that only Windows can have, as near as bytes come to it.
                Err(half) => out.extend([0xe0 | (half >> 12) as u8, 0x80 | (half >> 6 & 0x3f) as u8, 0x80 | (half & 0x3f) as u8]),
            }
        }
        out
    }
}

/// What is to run on the other machine, with a folder of that one.
mod abroad {
    use super::folder;
    use ori_pty::Spec;
    use serde::{Deserialize, Deserializer, Serialize, Serializer, de, ser};
    use serde_json::Value;

    const FOLDER: &str = "directory";

    pub fn serialize<S: Serializer>(spec: &Spec, to: S) -> Result<S::Ok, S::Error> {
        let mut words = serde_json::to_value(spec).map_err(ser::Error::custom)?;
        words[FOLDER] = folder::serialize(&spec.directory, serde_json::value::Serializer).map_err(ser::Error::custom)?;
        words.serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Spec, D::Error> {
        let mut words = Value::deserialize(from)?;
        let named = words.get_mut(FOLDER).map(Value::take).unwrap_or_default();
        let directory = folder::deserialize(named).map_err(de::Error::custom)?;
        Ok(Spec { directory, ..Spec::deserialize(words).map_err(de::Error::custom)? })
    }
}

pub enum Frame<T> {
    /// Words, and bytes that go with them.
    Say(T, Vec<u8>),
    /// What was printed or typed.
    Bytes(Vec<u8>),
    /// So many bytes were read.
    Credit(usize),
}

fn frame(kind: u8, shell: u64, parts: [&[u8]; 3]) -> Vec<u8> {
    let length = parts.iter().map(|p| p.len()).sum::<usize>();
    let mut out = Vec::with_capacity(HEAD + length);
    out.push(kind);
    out.extend(shell.to_le_bytes());
    out.extend((length as u32).to_le_bytes());
    parts.iter().for_each(|p| out.extend(*p));
    out
}

pub fn say<T: Serialize>(shell: u64, words: &T, with: &[u8]) -> Result<Vec<u8>> {
    let words = serde_json::to_vec(words)?;
    if words.len() + with.len() + 4 > LONGEST {
        bail!("a message of {} bytes is too long", words.len() + with.len());
    }
    Ok(frame(b's', shell, [&(words.len() as u32).to_le_bytes(), &words, with]))
}

pub fn bytes(shell: u64, bytes: &[u8]) -> Vec<u8> {
    frame(b'b', shell, [bytes, &[], &[]])
}

pub fn credit(shell: u64, read: usize) -> Vec<u8> {
    frame(b'c', shell, [&(read as u32).to_le_bytes(), &[], &[]])
}

/// What the other side begins with. A login may print whatever it likes before that.
pub const BEGIN: &[u8] = b"\0ori-term shells\n";

/// More than any login prints before that.
const PREAMBLE: usize = 64 << 10;

/// Reads until the other side begins. False if it never does.
pub fn begins(from: &mut impl Read) -> Result<bool> {
    let (mut met, mut one) = (0, [0]);
    for _ in 0..PREAMBLE {
        if from.read(&mut one)? == 0 {
            return Ok(false);
        }
        // Its first byte is nowhere else in it.
        met = if one[0] == BEGIN[met] { met + 1 } else { usize::from(one[0] == BEGIN[0]) };
        if met == BEGIN.len() {
            return Ok(true);
        }
    }
    bail!("unexpected output at startup. Check if a login script on the remote host prints text.")
}

/// The next one and the shell it is about, or none at the end of the line. That may be anywhere in
/// a message, as a line breaks when it likes.
pub fn next<T: DeserializeOwned>(from: &mut impl Read) -> Result<Option<(u64, Frame<T>)>> {
    let mut head = [0; HEAD];
    match from.read_exact(&mut head) {
        Err(why) if why.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        read => read?,
    }
    let shell = u64::from_le_bytes(head[1..9].try_into()?);
    let length = u32::from_le_bytes(head[9..].try_into()?) as usize;
    if length > LONGEST {
        bail!("a message of {length} bytes is too long");
    }
    // Room is made as it comes, and not for what is only promised.
    let mut body = Vec::new();
    from.take(length as u64).read_to_end(&mut body)?;
    if body.len() < length {
        return Ok(None);
    }
    let number = |four: &[u8]| -> Result<usize> { Ok(u32::from_le_bytes(four.try_into()?) as usize) };
    Ok(Some((shell, match head[0] {
        b'b' => Frame::Bytes(body),
        b'c' => Frame::Credit(number(&body)?),
        b's' => {
            let (words, rest) = body.split_first_chunk::<4>().context("a message without words")?;
            let (words, with) = rest.split_at_checked(number(words)?).context("a message is shorter than it says")?;
            Frame::Say(serde_json::from_slice(words)?, with.to_vec())
        }
        other => bail!("what is no message came over the line: {other:#04x}"),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_breaks_within_a_message_has_ended_and_what_is_not_understood_is_a_fault() {
        let message = |length: usize, words: &str| {
            let head = [&b"s"[..], &1_u64.to_le_bytes(), &(length as u32).to_le_bytes(), &(words.len() as u32).to_le_bytes()];
            [&head.concat(), words.as_bytes()].concat()
        };
        let words = r#"{"started":{"number":7}}"#;
        let whole = message(words.len() + 4, words);
        for end in 0..whole.len() {
            assert!(matches!(next::<News>(&mut &whole[..end]), Ok(None)), "cut after {end} bytes");
        }
        assert!(matches!(next(&mut &whole[..]), Ok(Some((1, Frame::Say(News::Started { number: Some(7) }, _))))));
        let strange = r#"{"started":7}"#;
        assert!(next::<News>(&mut &message(strange.len() + 4, strange)[..]).is_err());
        assert!(next::<News>(&mut &message(LONGEST + 1, words)[..]).is_err());
    }

    #[test]
    fn a_folder_arrives_whole_whichever_system_wrote_it_down() {
        // The last three are no text: a letter of an old charset, one that is cut off, and what
        // Windows would call half a pair.
        let names: [&[u8]; 6] = [b"/srv/a b", "/srv/ü漢😀".as_bytes(), b"/", b"/srv/f\xfcr", b"/srv/\xf0\x9f\x98", b"/srv/\xed\xa0\x80\xdc\xff"];
        for name in names {
            // As Windows holds it, and gives it back for a split.
            assert_eq!(folder::narrow(folder::widen(name).into_iter()), name);
            let bytes = serde_json::json!({ "Unix": name });
            let told = std::str::from_utf8(name).map_or(bytes.clone(), Into::into);
            let told = serde_json::json!({ "now": { "running": null, "directory": told } });
            let News::Now { directory, .. } = serde_json::from_value(told.clone()).unwrap() else { panic!() };
            assert_eq!(serde_json::to_value(News::Now { running: None, directory: directory.clone() }).unwrap(), told);
            let spec = Spec { directory, command: vec!["top".into()], ..Spec::default() };
            let order = Order::Start { spec, size: Size { rows: 2, columns: 3, width: 4, height: 5 } };
            let words = serde_json::to_value(&order).unwrap();
            assert_eq!(words["start"]["spec"]["directory"], bytes, "0.8.0 reads nothing else");
            assert_eq!(serde_json::from_value::<Order>(words).unwrap(), order);
        }
        assert_eq!(folder::widen("/ü".as_bytes()), "/ü".encode_utf16().collect::<Vec<_>>());
        // A name that only Windows can have still ends as a name.
        assert_eq!(folder::narrow([0x2f, 0xd800, 0x61].into_iter()), b"/\xed\xa0\x80a");
        let none = Order::Start { spec: Spec::default(), size: Size { rows: 2, columns: 3, width: 4, height: 5 } };
        assert_eq!(serde_json::from_value::<Order>(serde_json::to_value(&none).unwrap()).unwrap(), none);
    }

    #[test]
    fn what_is_sent_arrives_and_nonsense_is_refused() {
        let taken = News::Taken { number: 7, size: Size { rows: 2, columns: 3, width: 4, height: 5 }, blank: false, more: false };
        let all = [say(1, &taken, b"\x1b[1m").unwrap(), bytes(2, b"text"), credit(3, 99)].concat();
        let mut from = all.as_slice();
        assert!(matches!(next(&mut from).unwrap(), Some((1, Frame::Say(News::Taken { number: 7, .. }, with))) if with == b"\x1b[1m"));
        assert!(matches!(next::<News>(&mut from).unwrap(), Some((2, Frame::Bytes(b))) if b == b"text"));
        assert!(matches!(next::<News>(&mut from).unwrap(), Some((3, Frame::Credit(99)))));
        assert!(next::<News>(&mut from).unwrap().is_none());
        for cut in 1..all.len() - 1 {
            let mut from = &all[..cut];
            while let Ok(Some(_)) = next::<News>(&mut from) {}
        }
        // What a login prints before anything of ours runs, a length beyond all bounds, and
        // words that are longer than what they are in.
        let long = [&b"b"[..], &[0; 8], &[0xff; 4]].concat();
        for wrong in [b"Welcome to this machine".as_slice(), &long, &frame(b's', 0, [&[9, 0, 0, 0], b"{}", b""]), &frame(b'c', 0, [b"x", b"", b""])] {
            let mut from = wrong;
            assert!(next::<News>(&mut from).is_err());
        }
    }
}
