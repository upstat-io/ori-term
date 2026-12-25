//! Texts that a program puts on the function keys (DECUDK).
//!
//! Such a text is typed for the person, a line end included, so whoever owns the terminal asks
//! them before a program may load any. The keys are those the standard names and no others.

use crate::input::Mods;
use crate::macros::unhex;
use std::collections::BTreeMap;

/// F1 to F20, by the numbers they send.
const KEYS: [u16; 20] = [11, 12, 13, 14, 15, 17, 18, 19, 20, 21, 23, 24, 25, 26, 28, 29, 31, 32, 33, 34];
/// Bytes for all of them together, a little more than the last terminal of DEC had.
const SPACE: usize = 1024;

#[derive(Debug, Default)]
pub struct KeyTexts {
    texts: BTreeMap<(u16, u16), Vec<u8>>,
    locked: bool,
}

impl KeyTexts {
    /// Takes `DCS clear ; lock ; held | key / hex ; …`. A spoiled one ends it, and those before
    /// it hold, as on DEC's terminals. Once locked, only a reset lets anything in again.
    pub fn load(&mut self, clear: u16, lock: u16, held: u16, data: &[u8]) {
        let held = match held {
            0 | 2 => Mods::SHIFT.0,
            1 => 0,
            3 => Mods::ALT.0,
            4 => Mods::SHIFT.0 | Mods::ALT.0,
            _ => return,
        };
        if self.locked || clear > 1 || lock > 1 {
            return;
        }
        if clear == 0 {
            self.texts.clear();
        }
        self.locked = lock == 0;
        for one in data.split(|&b| b == b';').filter(|one| !one.is_empty()) {
            let mut parts = one.split(|&b| b == b'/');
            let key = parts.next().and_then(|n| std::str::from_utf8(n).ok()).and_then(|n| n.trim().parse().ok());
            let (Some(key), Some(text)) = (key.filter(|k| KEYS.contains(k)), parts.next().and_then(unhex)) else { return };
            self.texts.remove(&(key, held));
            // One that is meant for the screen alone is not typed, so it has no place here.
            let typed = matches!(parts.next(), None | Some(b"" | b"0" | b"2"));
            if typed && !text.is_empty() && text.len() <= self.left() {
                self.texts.insert((key, held), text);
            }
        }
    }

    /// What is typed for a key, told by the number it sends, with what is held beside it.
    pub fn text(&self, key: u16, mods: Mods) -> Option<&[u8]> {
        self.texts.get(&(key, mods.0 & !Mods::LOCKS.0)).map(Vec::as_slice)
    }

    /// Whether a program can load no more, for the report on it.
    pub fn locked(&self) -> bool {
        self.locked
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }

    /// The sequences that load them once more, for whoever takes the terminal over.
    pub fn again(&self) -> String {
        let mut out = String::new();
        for (&(key, held), text) in &self.texts {
            let held = [Mods(0), Mods::SHIFT, Mods::ALT].iter().position(|m| m.0 == held).map_or(4, |at| [1, 2, 3][at]);
            let digits: String = text.iter().map(|b| format!("{b:02X}")).collect();
            out += &format!("\x1bP1;1;{held}|{key}/{digits}\x1b\\");
        }
        out + if self.locked { "\x1bP1;0|\x1b\\" } else { "" }
    }

    fn left(&self) -> usize {
        SPACE - self.texts.values().map(Vec::len).sum::<usize>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods(0);

    fn with(data: &[u8]) -> KeyTexts {
        let mut keys = KeyTexts::default();
        keys.load(0, 1, 1, data);
        keys
    }

    #[test]
    fn a_key_types_its_text_with_just_what_is_held() {
        let mut keys = with(b"17/6869;34/21");
        assert_eq!(keys.text(17, NONE), Some(&b"hi"[..]));
        assert_eq!(keys.text(17, Mods::LOCKS), Some(&b"hi"[..]), "Caps Lock changes nothing");
        assert_eq!(keys.text(34, NONE), Some(&b"!"[..]));
        for (held, mods) in [(0, Mods::SHIFT), (3, Mods::ALT), (4, Mods(3))] {
            assert_eq!(keys.text(17, mods), None);
            keys.load(1, 1, held, b"17/6F");
            assert_eq!(keys.text(17, mods), Some(&b"o"[..]));
        }
        assert_eq!(keys.text(17, Mods::CTRL), None);
    }

    #[test]
    fn no_other_key_can_be_taken() {
        // Among them what sends Home, Insert and the arrows elsewhere.
        for key in (0..=10).chain([16, 22, 27, 30]).chain(35..300) {
            assert!(with(format!("{key}/41").as_bytes()).is_empty(), "{key}");
        }
        assert!(with(b"/41").is_empty());
        assert!(with(b"-17/41").is_empty());
    }

    #[test]
    fn a_spoiled_one_ends_it_and_those_before_it_hold() {
        let keys = with(b"17/41;18/4x;19/42");
        assert_eq!((keys.text(17, NONE), keys.text(18, NONE), keys.text(19, NONE)), (Some(&b"A"[..]), None, None));
        let mut keys = KeyTexts::default();
        keys.load(0, 0, 5, b"17/41");
        assert!(keys.is_empty() && !keys.locked());
    }

    #[test]
    fn loading_clears_all_or_only_what_it_names() {
        let mut keys = with(b"17/41;18/42");
        keys.load(1, 1, 1, b"17/;19/43");
        assert_eq!((keys.text(17, NONE), keys.text(18, NONE)), (None, Some(&b"B"[..])));
        keys.load(0, 1, 1, b"20/44");
        assert_eq!((keys.text(18, NONE), keys.text(19, NONE), keys.text(20, NONE)), (None, None, Some(&b"D"[..])));
    }

    #[test]
    fn locked_ones_stay_as_they_are() {
        let mut keys = KeyTexts::default();
        keys.load(0, 0, 1, b"17/41");
        keys.load(0, 1, 1, b"17/42");
        assert_eq!((keys.text(17, NONE), keys.locked()), (Some(&b"A"[..]), true));
    }

    #[test]
    fn the_space_is_small_and_what_goes_to_the_screen_is_not_typed() {
        let keys = with(format!("17/{};18/41;19/{}", "41".repeat(SPACE), "42".repeat(2)).as_bytes());
        assert_eq!((keys.text(17, NONE).map(<[u8]>::len), keys.text(18, NONE)), (Some(SPACE), None));
        assert!(with(format!("17/{}", "41".repeat(SPACE + 1)).as_bytes()).is_empty());
        assert_eq!(with(b"17/41/2").text(17, NONE), Some(&b"A"[..]));
        assert!(with(b"17/41/1").is_empty());
    }
}
