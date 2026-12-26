//! The character sets that ISO 2022 puts into four slots, and which of them a byte is taken from.

mod national;
mod registered;

use national::{NATIONAL, SAME};
use registered::REGISTERED;

use crate::loaded::SoftSet;

/// One row of the tables: what the designation ends with, the set that it differs from, and how.
///
/// Each character of the text is that of the next position, except for four signs: 1 goes to the
/// position that follows, written as its ASCII character; 2 leaves one position unused; 3 leaves
/// as many unused as its next character says, counted from the space; 4 fills as many with the
/// character after that and those that follow it in Unicode.
struct Set {
    ident: u16,
    base: u8,
    text: &'static str,
}

/// Those that need no row: ASCII, the right half of Latin-1, and the set that is empty.
const PLAIN: usize = 3;
/// From here on they are what a program loaded: each of its fonts for 94 and for 96 characters.
const SOFT: u8 = 252;
const ROWS: usize = NATIONAL.len() + REGISTERED.len();

const fn row(n: usize) -> &'static Set {
    const { assert!(PLAIN + ROWS <= SOFT as usize) };
    if n < NATIONAL.len() { &NATIONAL[n] } else { &REGISTERED[n - NATIONAL.len()] }
}

const LENGTH: usize = {
    let (mut n, mut length) = (0, 0);
    while n < ROWS {
        length += row(n).text.len();
        n += 1;
    }
    length
};

/// The rows with one text for all of them. A text for each would need a pointer that the
/// loader has to put right.
static INDEX: [(u16, u8, u16); ROWS] = {
    let mut index = [(0, 0, 0); ROWS];
    let (mut n, mut end) = (0, 0);
    while n < ROWS {
        end += row(n).text.len();
        index[n] = (row(n).ident, row(n).base, end as u16);
        n += 1;
    }
    index
};

static TEXT: &str = {
    const BYTES: [u8; LENGTH] = {
        let mut bytes = [0; LENGTH];
        let (mut n, mut at) = (0, 0);
        while n < ROWS {
            let text = row(n).text.as_bytes();
            let mut from = 0;
            while from < text.len() {
                bytes[at] = text[from];
                (from, at) = (from + 1, at + 1);
            }
            n += 1;
        }
        bytes
    };
    match std::str::from_utf8(&BYTES) {
        Ok(text) => text,
        Err(_) => panic!(),
    }
};

/// A set, as its number.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Charset(u8);

impl Charset {
    pub const ASCII: Self = Self(0);
    pub const LATIN_1: Self = Self(1);
    const EMPTY: Self = Self(2);
    /// DEC Supplemental.
    pub const SUPPLEMENTAL: Self = {
        let mut n = 0;
        while row(n).ident != 5 << 7 | b'5' as u16 {
            n += 1;
        }
        Self((n + PLAIN) as u8)
    };

    /// The set that is named so: the byte before the final one if there is one, and whether it
    /// is of those with 96 characters.
    pub fn named(before: Option<u8>, end: u8, wide: bool) -> Option<Self> {
        let plain = before.is_none();
        let end = SAME.iter().find(|same| plain && !wide && same.0 == end).map_or(end, |same| same.1);
        match end {
            b'~' if plain => return Some(Self::EMPTY),
            b'B' if plain && !wide => return Some(Self::ASCII),
            b'A' if plain && wide => return Some(Self::LATIN_1),
            _ => {}
        }
        let before = match before {
            None => 0,
            Some(b @ b'!'..=b'&') => u16::from(b - b' '),
            Some(_) => return None,
        };
        let ident = u16::from(end) | before << 7 | (wide as u16) << 10;
        INDEX.iter().position(|row| row.0 == ident).map(|n| Self((n + PLAIN) as u8))
    }

    pub fn soft(set: SoftSet, wide: bool) -> Self {
        Self(SOFT + 2 * set.number() + wide as u8)
    }

    fn loaded(self) -> Option<SoftSet> {
        SoftSet::numbered(self.0.checked_sub(SOFT)? / 2)
    }

    /// What names it: the byte before the final one, the final one, and whether it has 96.
    fn name(self) -> (Option<u8>, u8, bool) {
        let ident = match self {
            Self::ASCII => return (None, b'B', false),
            Self::LATIN_1 => return (None, b'A', true),
            Self::EMPTY => return (None, b'~', false),
            Self(n) => INDEX[n as usize - PLAIN].0,
        };
        let before = (ident >> 7 & 7) as u8;
        ((before > 0).then_some(before + b' '), ident as u8 & 0x7f, ident >> 10 == 1)
    }

    /// Its name as the end of a sequence.
    pub fn ends(self) -> String {
        let (before, end, _) = self.name();
        before.into_iter().chain([end]).map(char::from).collect()
    }

    pub fn is_wide(self) -> bool {
        if self.0 >= SOFT { self.0 % 2 == 1 } else { self.name().2 }
    }

    fn is_national(self) -> bool {
        (PLAIN..PLAIN + NATIONAL.len()).contains(&(self.0 as usize))
    }

    /// Whether its accents come before their letter. In Vietnam they come after it.
    fn accents_first(self) -> bool {
        self.name() != (None, b'Z', true)
    }

    /// The character at a position from 20 to 7F.
    fn at(mut self, position: u8) -> char {
        while let Some(row) = (self.0 as usize).checked_sub(PLAIN) {
            let start = row.checked_sub(1).map_or(0, |above| INDEX[above].2);
            if let Some(c) = find(&TEXT[start as usize..INDEX[row].2 as usize], position) {
                return c;
            }
            self = Self(INDEX[row].1);
        }
        match self {
            Self::ASCII if position < 0x7f => position.into(),
            Self::LATIN_1 => (position | 0x80).into(),
            Self::EMPTY if position == b' ' => ' ',
            _ => char::REPLACEMENT_CHARACTER,
        }
    }
}

/// What a row says of a position, if it differs from the base there.
fn find(text: &str, position: u8) -> Option<char> {
    let wanted = u32::from(position);
    let mut at = u32::from(b' ');
    let mut signs = text.chars();
    while let Some(sign) = signs.next() {
        let (count, first) = match sign {
            '\x01' => {
                at = signs.next()?.into();
                continue;
            }
            '\x02' => (1, None),
            '\x03' => (u32::from(signs.next()?) - 0x20, None),
            '\x04' => (u32::from(signs.next()?) - 0x20, signs.next()),
            _ => (1, Some(sign)),
        };
        if (at..at + count).contains(&wanted) {
            return Some(first.and_then(|first| char::from_u32(u32::from(first) + wanted - at)).unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        at += count;
    }
    None
}

/// Which sets are in force, and what the next character is waited for with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Letters {
    slots: [Charset; 4],
    /// The slots of bytes below 80 and above it.
    left: u8,
    right: u8,
    /// The slot that only the next character is from, or 0.
    shift: u8,
    /// Accents that go on the next letter, and the set they are from.
    accents: [u8; 2],
    from: Charset,
    /// Whether an ASCII letter may be anything but itself. The path of plain text asks for no more.
    special: bool,
}

impl Default for Letters {
    fn default() -> Self {
        // Whatever slot a stray byte brings in, it is ASCII.
        Self { slots: [Charset::ASCII; 4], left: 0, right: 2, shift: 0, accents: [0; 2], from: Charset::ASCII, special: false }
    }
}

/// What a byte stands for.
pub(crate) enum Letter {
    Nothing,
    One(char),
    /// With accents, which are 0 where there is none.
    Accented(char, [char; 2]),
    /// The position in a set that a program loaded.
    Loaded(SoftSet, u8),
}

impl Letters {
    #[inline]
    pub fn special(&self) -> bool {
        self.special
    }

    fn settle(&mut self) {
        self.special = self.slots[self.left as usize] != Charset::ASCII || self.waits();
    }

    /// Whether something was said of the next character alone.
    pub fn waits(&self) -> bool {
        self.shift != 0 || self.accents[0] != 0
    }

    /// Takes back what [`Self::again`] says of a loaded set.
    pub fn designate_told(&mut self, told: &str) {
        if let [slot @ b'0'..=b'3', number @ b'0'..=b'3'] = told.as_bytes() {
            self.designate((slot - b'0').into(), Charset(SOFT + (number - b'0')));
        }
    }

    pub fn designate(&mut self, slot: usize, set: Charset) {
        // There is no sequence for a set of 96 in the first slot.
        self.slots[slot] = if slot == 0 && set.is_wide() { Charset::ASCII } else { set };
        self.settle();
    }

    /// What was said of the next character alone is taken back by this.
    pub fn invoke_left(&mut self, slot: u8) {
        self.left = slot;
        self.passed();
    }

    pub fn invoke_right(&mut self, slot: u8) {
        self.right = slot;
    }

    pub fn shift(&mut self, slot: u8) {
        self.shift = slot;
        self.settle();
    }

    /// Something was printed that no set has a say in.
    pub fn passed(&mut self) -> [char; 2] {
        let accents = self.accents.map(|a| if a == 0 { '\0' } else { self.from.at(a) });
        (self.shift, self.accents) = (0, [0; 2]);
        self.settle();
        accents
    }

    /// The character that a byte stands for. `national` is whether the national sets count.
    pub fn letter(&mut self, byte: u8, national: bool) -> Letter {
        let (position, right) = (byte & 0x7f, byte >= 0x80);
        let slot = match self.shift {
            0 if right => self.right,
            0 => self.left,
            shift => shift,
        };
        let mut set = self.slots[slot as usize];
        if set.is_national() && !national {
            set = Charset::ASCII;
        }
        // ASCII has nothing for the right half that the left would not have.
        if set == Charset::ASCII && right {
            set = Charset::LATIN_1;
        }
        if position == 0x7f && !set.is_wide() {
            return Letter::Nothing;
        }
        if let Some(soft) = set.loaded() {
            self.passed();
            // The first is a blank, unless there are 96.
            return if position == b' ' && !set.is_wide() { Letter::One(' ') } else { Letter::Loaded(soft, position) };
        }
        let c = set.at(position);
        if matches!(c, '\u{300}'..='\u{36f}' | '\u{20d7}' | '\u{fe20}'..='\u{fe2f}') && set.accents_first() {
            if self.from != set {
                (self.from, self.accents) = (set, [0; 2]);
            }
            if let Some(free) = self.accents.iter_mut().find(|a| **a == 0) {
                *free = position;
            }
            self.shift = 0;
            self.settle();
            return Letter::Nothing;
        }
        match self.passed() {
            ['\0', _] => Letter::One(c),
            accents => Letter::Accented(c, accents),
        }
    }

    /// The slots of the left and the right half, and the one of the next character alone, or 0.
    pub fn invoked(&self) -> (u8, u8, u8) {
        (self.left, self.right, self.shift)
    }

    /// The names of the sets, and which have 96 characters. A program may name the one that
    /// it loads as it likes, and no answer repeats that.
    pub fn told(&self) -> [(String, bool); 4] {
        self.slots.map(|set| {
            let usual = if set.is_wide() { Charset::LATIN_1 } else { Charset::ASCII };
            let set = set.loaded().map_or(set, |_| usual);
            (set.ends(), set.is_wide())
        })
    }

    /// Sequences that bring this about, whatever is in force. Nothing may be printed after them.
    /// The sets that a program loaded have a word that only who takes over hears.
    pub fn again(&self) -> String {
        let designate = |slot: usize, set: Charset| if set.0 >= SOFT { format!("\x1b]9110;s{slot}{}\x07", set.0 - SOFT) } else { format!("\x1b{}{}", char::from(if set.is_wide() { b"--./"[slot] } else { b"()*+"[slot] }), set.ends()) };
        let mut out: String = self.slots.iter().enumerate().map(|(slot, set)| designate(slot, *set)).collect();
        out.push_str(["\x0f", "\x0e", "\x1bn", "\x1bo"][self.left as usize]);
        out.push_str(["", "\x1b~", "\x1b}", "\x1b|"][self.right as usize]);
        if self.accents[0] != 0 {
            out.push_str(&designate(2, self.from));
            self.accents.iter().filter(|a| **a != 0).for_each(|a| out.extend(["\x1bN", char::from(*a).encode_utf8(&mut [0; 4])]));
            out.push_str(&designate(2, self.slots[2]));
        }
        out.push_str(["", "", "\x1bN", "\x1bO"][self.shift as usize]);
        out
    }
}
