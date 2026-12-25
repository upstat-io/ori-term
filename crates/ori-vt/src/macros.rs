//! Texts that a program leaves in the terminal, to have them printed later by their number
//! (DECDMAC, DECINVM). They are output like any other: what is in one goes to the screen, and
//! nothing of it to the shell.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::Arc;

/// The numbers that the standard has.
const NUMBERS: u16 = 64;
/// What all of them may hold together. Pictures are loaded this way too.
const SPACE: usize = 256 << 10;

#[derive(Debug, Default)]
pub struct Macros {
    texts: BTreeMap<u16, Arc<[u8]>>,
}

impl Macros {
    /// Takes `DCS number ; clear ; form ! z data`. One that is spoiled or has no room is left
    /// out whole, as a part of a text could be the start of any sequence.
    pub fn define(&mut self, number: u16, clear: u16, form: u16, data: &[u8]) {
        if number >= NUMBERS || clear > 1 || form > 1 {
            return;
        }
        if clear == 1 {
            self.texts.clear();
        }
        self.texts.remove(&number);
        let text = if form == 1 { unpacked(data, self.left()) } else { printable(data, self.left()) };
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            self.texts.insert(number, text.into());
        }
    }

    /// The text of one, which stays whole for whoever prints it while it is defined anew.
    pub fn text(&self, number: u16) -> Option<Arc<[u8]>> {
        self.texts.get(&number).cloned()
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }

    /// Bytes there is still room for.
    pub fn left(&self) -> usize {
        SPACE - self.texts.values().map(|t| t.len()).sum::<usize>()
    }

    /// What DECCKSR tells: all bytes taken from zero.
    pub fn checksum(&self) -> u16 {
        self.texts.values().flat_map(|t| t.iter()).fold(0, |sum, &b| sum.wrapping_sub(u16::from(b)))
    }

    /// The sequences that define them once more, for whoever takes the terminal over.
    pub fn again(&self) -> String {
        let mut out = String::new();
        for (number, text) in &self.texts {
            let _ = write!(out, "\x1bP{number};0;1!z");
            for b in text.iter() {
                let _ = write!(out, "{b:02X}");
            }
            out.push_str("\x1b\\");
        }
        out
    }
}

/// Controls in the plain form are there for the line that carried it, and are no part of it.
fn printable(data: &[u8], room: usize) -> Option<Vec<u8>> {
    let text: Vec<u8> = data.iter().copied().filter(|b| !b.is_ascii_control()).take(room + 1).collect();
    (text.len() <= room).then_some(text)
}

/// Pairs of hexadecimal digits, of which `! times ; pairs ;` stands for a part that repeats.
fn unpacked(mut data: &[u8], room: usize) -> Option<Vec<u8>> {
    let mut text = Vec::new();
    while !data.is_empty() {
        let at = data.iter().position(|&b| b == b'!').unwrap_or(data.len());
        let (plain, rest) = data.split_at(at);
        text.extend_from_slice(&unhex(plain)?);
        data = rest;
        if let Some(repeat) = rest.strip_prefix(b"!") {
            let (times, after) = split(repeat)?;
            // The last one may lack its end.
            let (pairs, after) = split(after).unwrap_or((after, b""));
            let times = match times {
                [] => 1,
                digits => std::str::from_utf8(digits).ok()?.parse::<usize>().ok()?.max(1),
            };
            let part = unhex(pairs)?;
            // Asked before anything is written, so that a few bytes cannot fill the memory.
            if part.len().checked_mul(times)?.checked_add(text.len())? > room {
                return None;
            }
            if !part.is_empty() {
                (0..times).for_each(|_| text.extend_from_slice(&part));
            }
            data = after;
        }
        if text.len() > room {
            return None;
        }
    }
    Some(text)
}

fn split(data: &[u8]) -> Option<(&[u8], &[u8])> {
    let at = data.iter().position(|&b| b == b';')?;
    Some((&data[..at], &data[at + 1..]))
}

/// Bytes from their pairs of digits. White space and line ends between pairs count for nothing.
pub(crate) fn unhex(data: &[u8]) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(data.len() / 2);
    let mut high = None;
    for &b in data {
        match ((b as char).to_digit(16), high.take()) {
            (Some(low), Some(up)) => bytes.push((up << 4 | low) as u8),
            (Some(up), None) => high = Some(up),
            (None, None) if b.is_ascii_control() || b == b' ' => {}
            (None, _) => return None,
        }
    }
    high.is_none().then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(form: u16, data: &[u8]) -> Option<Vec<u8>> {
        let mut macros = Macros::default();
        macros.define(5, 0, form, data);
        macros.text(5).map(|t| t.to_vec())
    }

    #[test]
    fn both_forms_give_the_text() {
        assert_eq!(with(0, b"a\r\nb \x7f~").unwrap(), b"ab ~");
        assert_eq!(with(1, b"1B5b\r\n31 6D").unwrap(), b"\x1b[1m");
        assert_eq!(with(1, b"41!3;4243;44").unwrap(), b"ABCBCBCD");
        assert_eq!(with(1, b"!2;41;!0;42;!;43").unwrap(), b"AABC");
    }

    #[test]
    fn a_spoiled_one_is_left_out_whole() {
        for data in [&b"4"[..], b"41x", b"4 1", b"!3", b"!3;4", b"!x;41;", b"!-1;41;", b"41!3;42;5"] {
            assert_eq!(with(1, data), None, "{:?}", String::from_utf8_lossy(data));
        }
        let mut macros = Macros::default();
        [(64, 0, 0), (0, 2, 0), (0, 0, 2)].iter().for_each(|&(n, clear, form)| macros.define(n, clear, form, b"41"));
        assert!(macros.is_empty());
    }

    #[test]
    fn a_few_bytes_cannot_fill_the_memory() {
        for data in [&b"!4294967295;4141;"[..], b"!18446744073709551615;4141;", b"!99999999999999999999999;41;", b"!262145;41;"] {
            assert_eq!(with(1, data), None);
        }
        // Nothing, very often, must not take long either.
        assert_eq!(with(1, b"!18446744073709551615;;41").unwrap(), b"A");
        assert_eq!(with(1, b"!262144;41;").unwrap().len(), SPACE);
        assert_eq!(with(0, &vec![b'x'; SPACE + 1]), None);
    }

    #[test]
    fn all_share_one_space_and_give_it_back() {
        let mut macros = Macros::default();
        macros.define(0, 0, 1, b"!200000;41;");
        macros.define(1, 0, 1, b"!200000;42;");
        assert!(macros.text(1).is_none());
        assert_eq!(macros.left(), SPACE - 200_000);
        macros.define(0, 0, 1, b"!200000;43;");
        assert_eq!(macros.text(0).unwrap()[0], b'C', "its own space is free for it");
        macros.define(1, 1, 0, b"only");
        assert_eq!((macros.text(0), macros.left()), (None, SPACE - 4));
        macros.define(1, 0, 0, b"");
        assert!(macros.is_empty());
    }

    #[test]
    fn one_that_is_being_printed_stays_whole() {
        let mut macros = Macros::default();
        macros.define(1, 0, 0, b"first");
        let printing = macros.text(1).unwrap();
        macros.define(1, 0, 0, b"second");
        assert_eq!(&*printing, b"first");
    }

    #[test]
    fn it_is_told_and_handed_over() {
        let mut macros = Macros::default();
        assert_eq!(macros.checksum(), 0);
        macros.define(1, 0, 0, b"AB");
        macros.define(2, 0, 1, b"1b00FF");
        assert_eq!(macros.checksum(), 0u16.wrapping_sub(0x41 + 0x42 + 0x1b + 0xff));
        assert_eq!(macros.again(), "\x1bP1;0;1!z4142\x1b\\\x1bP2;0;1!z1B00FF\x1b\\");
    }
}
