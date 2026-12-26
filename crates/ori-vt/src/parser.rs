//! The DEC/ANSI escape-sequence state machine.
//!
//! Follows Paul Williams' VT500 parser, with UTF-8 decoding in the ground
//! state, colon sub-parameters, and APC collected for the Kitty graphics
//! protocol. Input may be split at any byte.

use crate::music;

/// Bounds memory for a string sequence that never ends. Images arrive in
/// chunks far below this.
const MAX_STRING: usize = 64 << 20;
const MAX_PARAMS: usize = 256;
const MAX_INTERMEDIATES: usize = 4;

/// Receives parsed actions.
pub trait Handler {
    fn print(&mut self, c: char);
    /// A run of printable ASCII, the common case in bulk output.
    fn print_ascii(&mut self, run: &[u8]) {
        for &b in run {
            self.print(b as char);
        }
    }
    /// Text of any kind, with no control but those of C1, which are not printable. Returns how
    /// many bytes it was, up to the first that are not whole valid UTF-8.
    fn print_text(&mut self, text: &[u8]) -> usize {
        let mut done = 0;
        while let Some((c, length)) = first_character(&text[done..]) {
            if !is_c1(c) {
                self.print(c);
            }
            done += length;
        }
        done
    }
    /// Whole lines of which nobody will see the first, as more follow than there are rows. The
    /// handler may take those at once, and says how many bytes they were. It is asked where a
    /// line has just ended, and not for every one.
    fn lines(&mut self, _text: &[u8]) -> usize {
        0
    }
    /// Whether bytes above 7F are each a character of their own, and no UTF-8.
    fn takes_bytes(&self) -> bool {
        false
    }
    /// Whether of those that are controls only the lower seven bits count.
    fn cuts_controls(&self) -> bool {
        false
    }
    /// One of those, or DEL, which some sets have a character for.
    fn print_byte(&mut self, _byte: u8) {}
    fn execute(&mut self, control: u8);
    fn csi(&mut self, params: &Params, intermediates: &[u8], action: u8);
    fn esc(&mut self, intermediates: &[u8], action: u8);
    /// Whether something has to be done before more can be taken.
    fn waits(&self) -> bool {
        false
    }
    /// `bell` is whether BEL ended the string, so that replies can match it. The data can
    /// be kept without a copy.
    fn osc(&mut self, data: &mut Vec<u8>, bell: bool);
    fn dcs(&mut self, params: &Params, intermediates: &[u8], action: u8, data: &[u8]);
    /// Whether the data of this one is to be given as it comes, by `dcs_part`, instead
    /// of being kept until its end.
    fn dcs_begins(&mut self, _params: &Params, _intermediates: &[u8], _action: u8) -> bool {
        false
    }
    /// Returns how much of it was taken. The rest is given again.
    fn dcs_part(&mut self, data: &[u8]) -> usize {
        data.len()
    }
    /// `whole` is false if it was broken off.
    fn dcs_ends(&mut self, _whole: bool) {}
    fn apc(&mut self, data: &mut Vec<u8>);
    /// The music of `CSI |`, whole.
    fn tune(&mut self, _tune: &[u8]) {}
}

/// Makes room for more of what never becomes longer than `most`. What is long gets all of
/// it at once: memory that is not written to costs nothing, while moving it each time it
/// grows would hold everybody up.
pub(crate) fn make_room(data: &mut Vec<u8>, more: usize, most: usize) {
    const LONG: usize = 128 << 10;
    let needed = data.len() + more;
    if needed > data.capacity() && needed > LONG {
        data.reserve_exact(more.max(most.saturating_sub(data.len())));
    }
}

/// Numeric parameters. Each holds one value plus any colon sub-parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Params {
    values: [Option<u16>; MAX_PARAMS],
    len: usize,
    /// Bit `i` is set when value `i` continues the previous parameter.
    joined: [u64; MAX_PARAMS / 64],
    /// Whether any bit is set there, which is asked several times for each sequence.
    any_joined: bool,
    overflow: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self { values: [None; MAX_PARAMS], len: 0, joined: [0; _], any_joined: false, overflow: false }
    }
}

impl Params {
    fn clear(&mut self) {
        if self.any_joined {
            (self.joined, self.any_joined) = ([0; _], false);
        }
        (self.len, self.overflow) = (0, false);
    }

    /// Takes the digits and separators at the start, of which there is one at least, and
    /// returns how many bytes they were. It ends early where there are too many values.
    fn take(&mut self, bytes: &[u8]) -> usize {
        if self.len == 0 {
            self.push(false);
        }
        let mut last = self.len - 1;
        if self.values[last].is_some() {
            return self.take_each(bytes);
        }
        let mut rest = bytes;
        // Few numbers have more than three digits, so one look finds the number and its end.
        while let Some(value) = self.values.get_mut(last)
            && let Some((four, _)) = rest.split_first_chunk::<4>()
        {
            let digits = u32::from_le_bytes(*four) ^ 0x3030_3030;
            // The lowest top bit set here is that of the first byte that is no digit.
            let others = (digits.wrapping_add(0x7676_7676) | digits) & 0x8080_8080;
            if others == 0 {
                break;
            }
            let count = others.trailing_zeros() as usize / 8;
            // The last digit moves to the top byte, and zeros come in below the first.
            let [_, hundreds, tens, ones] = (((digits as u64) << 32 >> (count * 8)) as u32).to_le_bytes();
            *value = (count > 0).then_some(hundreds as u16 * 100 + tens as u16 * 10 + ones as u16);
            let end = four[count & 3];
            if end != b';' && end != b':' {
                self.len = last + 1;
                return bytes.len() - rest.len() + count;
            }
            rest = &rest[(count & 3) + 1..];
            last += 1;
            if end == b':' && last < MAX_PARAMS {
                self.joined[last / 64] |= 1 << (last % 64);
                self.any_joined = true;
            }
        }
        self.len = last.min(MAX_PARAMS - 1) + 1;
        if last == MAX_PARAMS {
            self.overflow = true;
            return bytes.len() - rest.len();
        }
        self.values[last] = None;
        bytes.len() - rest.len() + self.take_each(rest)
    }

    /// The same a byte at a time, for long numbers and those that are not all there.
    fn take_each(&mut self, bytes: &[u8]) -> usize {
        let known = self.values[self.len - 1];
        let (mut value, mut any) = (known.unwrap_or(0) as u32, known.is_some());
        let mut taken = 0;
        for &b in bytes {
            let digit = b.wrapping_sub(b'0');
            if digit < 10 {
                (value, any) = ((value * 10 + digit as u32).min(u16::MAX as u32), true);
            } else if b == b';' || b == b':' {
                self.values[self.len - 1] = any.then_some(value as u16);
                self.push(b == b':');
                if self.overflow {
                    return taken + 1;
                }
                (value, any) = (0, false);
            } else {
                break;
            }
            taken += 1;
        }
        self.values[self.len - 1] = any.then_some(value as u16);
        taken
    }

    fn push(&mut self, joined: bool) {
        if self.len == MAX_PARAMS {
            self.overflow = true;
            return;
        }
        self.values[self.len] = None;
        if joined {
            self.joined[self.len / 64] |= 1 << (self.len % 64);
            self.any_joined = true;
        }
        self.len += 1;
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// As they were written, up to where they are.
    fn written(&self) -> String {
        let mut out = String::new();
        for (i, value) in self.values[..self.len].iter().enumerate() {
            if i > 0 {
                out.push(if self.joined[i / 64] >> (i % 64) & 1 == 1 { ':' } else { ';' });
            }
            out.extend(value.iter().map(u16::to_string));
        }
        out
    }

    /// The parameter groups: `4:3;1` is `[4, 3]` then `[1]`.
    pub fn groups(&self) -> impl Iterator<Item = &[Option<u16>]> + Clone {
        let mut start = 0;
        std::iter::repeat(()).map_while(move |()| {
            if start >= self.len {
                return None;
            }
            let end = if !self.any_joined { start + 1 } else { (start + 1..self.len).find(|&i| self.joined[i / 64] >> (i % 64) & 1 == 0).unwrap_or(self.len) };
            let group = &self.values[start..end];
            start = end;
            Some(group)
        })
    }

    /// Those that come after so many groups, by themselves.
    pub(crate) fn after(&self, count: usize) -> Self {
        let mut rest = Self::default();
        for group in self.groups().skip(count) {
            for (i, value) in group.iter().enumerate() {
                rest.push(i > 0);
                rest.values[rest.len - 1] = *value;
            }
        }
        rest
    }

    pub fn has_subparameters(&self) -> bool {
        self.any_joined
    }

    /// The first value of group `i`, or `default` when absent.
    #[inline]
    pub fn get(&self, i: usize, default: u16) -> u16 {
        // Without sub-parameters, groups and values coincide.
        let value = if self.any_joined { self.first_of(i) } else { self.values[..self.len].get(i).copied().flatten() };
        value.unwrap_or(default)
    }

    #[cold]
    fn first_of(&self, i: usize) -> Option<u16> {
        self.groups().nth(i).and_then(|g| g[0])
    }

    /// Like `get`, with zero meaning one, as cursor movements define it.
    pub fn count(&self, i: usize) -> usize {
        self.get(i, 1).max(1) as usize
    }
}

/// One and the top bit in each of eight bytes.
const EACH: u64 = u64::from_le_bytes([1; 8]);
pub(crate) const TOP: u64 = EACH << 7;

/// The top bit of the first of eight bytes that is a control, the lowest that is set here. Those
/// after it may be told wrongly, as it borrows from them.
#[inline(always)]
fn controls(eight: u64) -> u64 {
    let delete = eight ^ (EACH * 0x7f);
    (eight.wrapping_sub(EACH * 0x20) | delete.wrapping_sub(EACH) & !delete) & !eight & TOP
}

/// How many bytes there are before the first that these bits tell of, eight in one step.
#[inline(always)]
fn before(bytes: &[u8], bits: impl Fn(u64) -> u64) -> usize {
    let (eights, rest) = bytes.as_chunks();
    for (at, eight) in eights.iter().enumerate() {
        let found = bits(u64::from_le_bytes(*eight));
        if found != 0 {
            return at * 8 + found.trailing_zeros() as usize / 8;
        }
    }
    let mut last = [b' '; 8];
    last.iter_mut().zip(rest).for_each(|(to, b)| *to = *b);
    let found = bits(u64::from_le_bytes(last));
    eights.len() * 8 + if found != 0 { found.trailing_zeros() as usize / 8 } else { rest.len() }
}

/// How many letters of ASCII there are at the start. Programs that draw a screen print a few at
/// a time, so the first are looked at by themselves, and the others in blocks that the compiler
/// turns into vector instructions.
// Every piece of text begins with it, so it costs no call.
#[inline(always)]
pub(crate) fn letters_len(bytes: &[u8]) -> usize {
    const FIRST: usize = 16;
    const BLOCK: usize = 32;
    let others = |eight| controls(eight) | eight & TOP;
    let Some((first, rest)) = bytes.split_first_chunk::<FIRST>() else { return before(bytes, others) };
    let known = before(first, others);
    if known < FIRST {
        return known;
    }
    let is_other = |b: u8| b.wrapping_sub(b' ') > b'~' - b' ';
    let whole = rest.chunks_exact(BLOCK).take_while(|block| !block.iter().fold(false, |any, &b| any | is_other(b))).count() * BLOCK;
    FIRST + whole + before(&rest[whole..], others)
}

/// Bytes between two looks at whether many lines follow.
const LINES_APART: usize = 4096;

/// How many leading bytes are text rather than controls. Works in blocks that
/// the compiler turns into vector instructions.
fn text_len(bytes: &[u8]) -> usize {
    const BLOCK: usize = 32;
    let control = |b: u8| (b < 0x20) | (b == 0x7f);
    let whole = bytes.chunks_exact(BLOCK).take_while(|block| !block.iter().fold(false, |any, &b| any | control(b))).count() * BLOCK;
    whole + before(&bytes[whole..], controls)
}

pub(crate) fn ascii_len(bytes: &[u8]) -> usize {
    const BLOCK: usize = 32;
    let whole = bytes.chunks_exact(BLOCK).take_while(|block| block.iter().fold(0, |any, &b| any | b) < 0x80).count() * BLOCK;
    whole + before(&bytes[whole..], |eight| eight & TOP)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Ground,
    Escape,
    EscapeIntermediate,
    CsiEntry,
    CsiParam,
    CsiIntermediate,
    CsiIgnore,
    DcsEntry,
    DcsParam,
    DcsIntermediate,
    DcsData,
    /// Data that is given on as it comes.
    DcsStream,
    DcsIgnore,
    Osc,
    Apc,
    /// Music, which any byte ends that is none.
    Tune,
    /// SOS and PM: consumed and dropped.
    Ignored,
    /// What may be the word with which programs have tmux pass something on.
    Passing,
    /// After an ESC in a string, which ends it if `\\` follows and breaks it off otherwise.
    StringEscape,
}

/// Where we are in something that tmux was to pass on, in which each ESC stands twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Passed {
    No,
    Within,
    /// After an ESC, which counts or begins the end.
    Escape,
}

/// What ends a tune, elsewhere another character set.
const TUNE_END: u8 = 0x0e;

/// The one byte for `ESC \\`, where text is no UTF-8.
const STRING_END: u8 = 0x9c;

/// What follows `DCS t` there.
const PASSING: &[u8] = b"mux;";

/// Tells a [`Handler`] what bytes mean. They may come in pieces cut anywhere, within a
/// character or a sequence too.
pub struct Parser {
    state: State,
    params: Params,
    intermediates: Vec<u8>,
    string: Vec<u8>,
    /// The kind of string in which an ESC came.
    broken: State,
    dcs_action: u8,
    utf8: [u8; 4],
    utf8_len: usize,
    /// Whether somebody takes the bytes from here on when tmux begins to speak of its windows.
    /// Without anyone, what it says is dropped.
    pub hands_over: bool,
    handed_over: bool,
    passed: Passed,
    /// Reads what tmux was to pass on. A sequence may go on in the next of these, whatever
    /// comes between them.
    inner: Option<Box<Parser>>,
    is_inner: bool,
}

impl Default for Parser {
    fn default() -> Self {
        Self {
            state: State::Ground,
            params: Params::default(),
            intermediates: Vec::new(),
            string: Vec::new(),
            broken: State::Ground,
            dcs_action: 0,
            utf8: [0; 4],
            utf8_len: 0,
            hands_over: false,
            handed_over: false,
            passed: Passed::No,
            inner: None,
            is_inner: false,
        }
    }
}

impl Parser {
    #[cfg(test)]
    pub fn advance<H: Handler>(&mut self, handler: &mut H, bytes: &[u8]) {
        let mut rest = bytes;
        while !rest.is_empty() {
            rest = &rest[self.advance_some(handler, rest)..];
        }
    }

    /// Goes on until the handler has had enough, and returns how many bytes that were.
    pub fn advance_some<H: Handler>(&mut self, handler: &mut H, bytes: &[u8]) -> usize {
        if self.passed == Passed::No { self.read(handler, bytes) } else { self.pass(handler, bytes) }
    }

    /// What tmux was to pass on is read as if it had been, as whoever shows the panes of tmux
    /// gets it as it was printed.
    #[cold]
    fn pass<H: Handler>(&mut self, handler: &mut H, bytes: &[u8]) -> usize {
        let inner = self.inner.get_or_insert_with(|| Box::new(Self { is_inner: true, ..Self::default() }));
        if self.passed == Passed::Within {
            let brief = handler.takes_bytes();
            let end = bytes.iter().position(|&b| b == 0x1b || brief && b == STRING_END).unwrap_or(bytes.len());
            if end > 0 {
                return inner.read(handler, &bytes[..end]);
            }
            if bytes.first() == Some(&STRING_END) {
                self.passed = Passed::No;
                return 1;
            }
            self.passed = Passed::Escape;
            return 1;
        }
        match bytes.first() {
            None => 0,
            Some(0x1b) => {
                self.passed = Passed::Within;
                inner.read(handler, &bytes[..1])
            }
            Some(b'\\') => {
                self.passed = Passed::No;
                1
            }
            // Something else begins, which ends it as well.
            _ => {
                self.passed = Passed::No;
                self.escape();
                0
            }
        }
    }

    fn read<H: Handler>(&mut self, handler: &mut H, bytes: &[u8]) -> usize {
        if handler.takes_bytes() { self.read_in_bytes(handler, bytes) } else { self.read_on(handler, bytes, false) }
    }

    /// Where text is no UTF-8, each byte from 80 to 9F stands for ESC and a letter, wherever it
    /// comes.
    #[cold]
    fn read_in_bytes<H: Handler>(&mut self, handler: &mut H, bytes: &[u8]) -> usize {
        let is_control = |b: &u8| (0x80..=0x9f).contains(b);
        match bytes.first() {
            Some(control) if is_control(control) && handler.cuts_controls() => self.read_on(handler, &[control & 0x7f], true),
            Some(control) if is_control(control) => {
                self.read_on(handler, b"\x1b", true);
                self.read_on(handler, &[control - 0x40], true);
                1
            }
            _ => {
                let end = bytes.iter().position(is_control).unwrap_or(bytes.len());
                self.read_on(handler, &bytes[..end], true)
            }
        }
    }

    /// `in_bytes` is whether the text was no UTF-8 at the start. When that begins, it stops.
    fn read_on<H: Handler>(&mut self, handler: &mut H, bytes: &[u8], in_bytes: bool) -> usize {
        let mut i = 0;
        // Where lines are next looked at together.
        let mut lines = if in_bytes { usize::MAX } else { 0 };
        while i < bytes.len() {
            match self.state {
                State::Ground if self.utf8_len == 0 && bytes[i] == 0x1b => {
                    let length = self.whole_sequence(handler, &bytes[i..]);
                    if length == 0 {
                        self.escape();
                    }
                    i += length.max(1);
                }
                State::Ground if self.utf8_len == 0 => {
                    let before = i;
                    let rest = &bytes[i..];
                    let letters = letters_len(rest);
                    if letters > 0 {
                        handler.print_ascii(&rest[..letters]);
                    }
                    i += letters;
                    if rest.get(letters).is_some_and(|b| *b >= 0x80) {
                        let rest = &rest[letters..];
                        i += print_beyond_ascii(handler, &rest[..text_len(rest)]);
                    }
                    // Often several follow each other, as at the end of a line.
                    while let Some(&control @ (0..=0x1a | 0x1c..=0x1f)) = bytes.get(i) {
                        handler.execute(control);
                        i += 1;
                        if control == b'\n' && i >= lines {
                            i += handler.lines(&bytes[i..]);
                            lines = i + LINES_APART;
                        }
                    }
                    if i == before {
                        // Bytes that are not whole valid UTF-8, or DEL.
                        self.ground(handler, bytes[i]);
                        i += 1;
                    }
                }
                State::DcsStream => {
                    let run = text_len(&bytes[i..]);
                    let taken = handler.dcs_part(&bytes[i..i + run]);
                    i += taken;
                    if taken < run {
                        return i;
                    }
                    if i < bytes.len() {
                        self.byte(handler, bytes[i]);
                        i += 1;
                        if handler.waits() {
                            return i;
                        }
                    }
                }
                State::Osc | State::Apc | State::DcsData => {
                    // Bulk-copy string data up to the next control byte.
                    let run = text_len(&bytes[i..]);
                    self.collect(&bytes[i..i + run]);
                    i += run;
                    if i < bytes.len() {
                        self.byte(handler, bytes[i]);
                        i += 1;
                        if handler.waits() {
                            return i;
                        }
                    }
                }
                State::StringEscape => {
                    self.after_escape(handler, bytes[i]);
                    i += 1;
                    if handler.waits() {
                        return i;
                    }
                }
                // What most bytes of sequences are, so they take the short way.
                State::CsiEntry | State::CsiParam if (0x20..=0x7e).contains(&bytes[i]) => {
                    if (b'0'..=b';').contains(&bytes[i]) {
                        i += self.numbers(&bytes[i..], State::CsiParam, State::CsiIgnore);
                    } else {
                        self.csi_byte(handler, bytes[i]);
                        i += 1;
                    }
                }
                _ => {
                    self.byte(handler, bytes[i]);
                    i += 1;
                    if self.handed_over || self.passed != Passed::No || !in_bytes && handler.takes_bytes() || handler.waits() {
                        return i;
                    }
                }
            }
        }
        i
    }

    /// Whether the bytes after those that were taken are for somebody else. What comes once
    /// that has ended is read as if there had been nothing.
    pub fn take_handed_over(&mut self) -> bool {
        std::mem::take(&mut self.handed_over)
    }

    /// The character or sequence that has begun and not ended, as bytes with which another
    /// one would be where this one is.
    pub fn unfinished(&self) -> Vec<u8> {
        let inner = self.inner.as_ref().map_or(Vec::new(), |i| i.unfinished_here());
        if self.passed == Passed::No && inner.is_empty() {
            return self.unfinished_here();
        }
        let mut out = [b"\x1bPt", PASSING].concat();
        inner.iter().for_each(|&b| out.extend(std::iter::repeat_n(b, if b == 0x1b { 2 } else { 1 })));
        match self.passed {
            Passed::Within => {}
            Passed::Escape => out.push(0x1b),
            Passed::No => {
                out.extend(b"\x1b\\");
                out.extend(self.unfinished_here());
            }
        }
        out
    }

    fn unfinished_here(&self) -> Vec<u8> {
        if self.state == State::StringEscape {
            return [self.unfinished_in(self.broken), b"\x1b".to_vec()].concat();
        }
        self.unfinished_in(self.state)
    }

    fn unfinished_in(&self, state: State) -> Vec<u8> {
        let (private, others): (Vec<u8>, Vec<u8>) = self.intermediates.iter().partition(|b| (0x3c..=0x3f).contains(*b));
        let numbered = |start: &str| [start.as_bytes(), &private, self.params.written().as_bytes(), &others].concat();
        match state {
            State::Ground | State::StringEscape => self.utf8[..self.utf8_len].to_vec(),
            State::Escape | State::EscapeIntermediate => [b"\x1b", &self.intermediates[..]].concat(),
            State::CsiEntry | State::CsiParam | State::CsiIntermediate => numbered("\x1b["),
            // A number after an intermediate makes no sequence.
            State::CsiIgnore => b"\x1b[ 0".to_vec(),
            State::DcsEntry | State::DcsParam | State::DcsIntermediate => numbered("\x1bP"),
            State::DcsData | State::Passing => [&numbered("\x1bP")[..], &[self.dcs_action], &self.string].concat(),
            State::Osc => [b"\x1b]", &self.string[..]].concat(),
            State::Apc => [b"\x1b_", &self.string[..]].concat(),
            State::Tune => [b"\x1b[|", &self.string[..]].concat(),
            // Of a picture that was given on in parts nothing is left here. What comes of it
            // yet is dropped, and not printed as text.
            State::DcsStream | State::DcsIgnore | State::Ignored => b"\x1bX".to_vec(),
        }
    }

    // Apart, so that sequences without a string, which are most, do not pay for it.
    #[inline(never)]
    fn collect(&mut self, data: &[u8]) {
        let data = &data[..data.len().min(MAX_STRING - self.string.len())];
        make_room(&mut self.string, data.len(), MAX_STRING);
        self.string.extend_from_slice(data);
    }

    fn ground<H: Handler>(&mut self, handler: &mut H, b: u8) {
        if self.utf8_len > 0 {
            if b & 0xc0 == 0x80 {
                self.utf8[self.utf8_len] = b;
                self.utf8_len += 1;
                match std::str::from_utf8(&self.utf8[..self.utf8_len]) {
                    Ok(s) => {
                        let c = s.chars().next().unwrap_or(char::REPLACEMENT_CHARACTER);
                        self.utf8_len = 0;
                        if !is_c1(c) {
                            handler.print(c);
                        }
                    }
                    // `None` means more bytes could still complete it.
                    Err(e) if e.error_len().is_none() => {}
                    Err(_) => {
                        // Replace the maximal valid prefix, then read this byte afresh.
                        self.utf8_len = 0;
                        handler.print(char::REPLACEMENT_CHARACTER);
                        self.ground(handler, b);
                    }
                }
                return;
            }
            self.utf8_len = 0;
            handler.print(char::REPLACEMENT_CHARACTER);
        }
        match b {
            0x1b => self.escape(),
            0..=0x1f => handler.execute(b),
            0x20..=0x7e => handler.print(b as char),
            0x7f => handler.print_byte(b),
            0x80.. if handler.takes_bytes() => handler.print_byte(b),
            0xc2..=0xf4 => {
                self.utf8[0] = b;
                self.utf8_len = 1;
            }
            _ => handler.print(char::REPLACEMENT_CHARACTER),
        }
    }

    fn escape(&mut self) {
        self.state = State::Escape;
        self.params.clear();
        self.intermediates.clear();
    }

    /// Gives up on an escape at a byte that is text: the rest of its character
    /// follows, so dropping it alone would leave a broken one.
    fn abandon<H: Handler>(&mut self, handler: &mut H, b: u8) {
        self.state = State::Ground;
        self.ground(handler, b);
    }

    fn intermediate(&mut self, b: u8, next: State, overflow: State) {
        self.state = if self.intermediates.len() < MAX_INTERMEDIATES {
            self.intermediates.push(b);
            next
        } else {
            overflow
        };
    }

    /// Reads a control sequence that is all there and has nothing but numbers and at most a sign
    /// before them, as nearly all are. Returns its length. For any other that is zero, and it is
    /// to be read byte by byte from its start.
    #[inline]
    fn whole_sequence<H: Handler>(&mut self, handler: &mut H, bytes: &[u8]) -> usize {
        let [_, b'[', rest @ ..] = bytes else { return 0 };
        self.params.clear();
        self.intermediates.clear();
        let mut at = 0;
        if let Some(&sign @ 0x3c..=0x3f) = rest.first() {
            self.intermediates.push(sign);
            at = 1;
        }
        if rest.get(at).is_some_and(|b| (b'0'..=b';').contains(b)) {
            at += self.params.take(&rest[at..]);
        }
        match rest.get(at) {
            // What ends with a bar may be a tune.
            Some(&action @ 0x40..=0x7e) if action != b'|' && !self.params.overflow => {
                handler.csi(&self.params, &self.intermediates, action);
                at + 3
            }
            _ => 0,
        }
    }

    fn numbers(&mut self, bytes: &[u8], next: State, overflow: State) -> usize {
        let taken = self.params.take(bytes);
        self.state = if self.params.overflow { overflow } else { next };
        taken
    }

    fn start_string(&mut self, state: State) {
        self.string.clear();
        self.state = state;
    }

    fn csi<H: Handler>(&mut self, handler: &mut H, action: u8) {
        if action == b'|' && self.state == State::CsiEntry {
            return self.start_string(State::Tune);
        }
        self.state = State::Ground;
        handler.csi(&self.params, &self.intermediates, action);
    }

    /// Text that is no music goes on as text, so that little is lost if it was not meant as such.
    #[cold]
    fn tune<H: Handler>(&mut self, handler: &mut H, b: u8) {
        if music::is_of_tunes(b) && self.string.len() < music::LONGEST {
            return self.string.push(b);
        }
        self.state = State::Ground;
        if b == TUNE_END {
            handler.tune(&self.string);
        } else {
            self.ground(handler, b);
        }
        self.string.clear();
    }

    /// Delivers a finished string sequence. Its buffer is released when large.
    fn end_string<H: Handler>(&mut self, handler: &mut H, bell: bool) {
        match std::mem::replace(&mut self.state, State::Ground) {
            State::Osc => handler.osc(&mut self.string, bell),
            State::Apc => handler.apc(&mut self.string),
            State::DcsData => handler.dcs(&self.params, &self.intermediates, self.dcs_action, &self.string),
            State::DcsStream => handler.dcs_ends(true),
            _ => {}
        }
        self.string.clear();
        self.string.shrink_to(64 << 10);
    }

    #[cold]
    fn after_escape<H: Handler>(&mut self, handler: &mut H, b: u8) {
        if b == b'\\' {
            self.state = self.broken;
            return self.end_string(handler, false);
        }
        self.string.clear();
        if self.broken == State::DcsStream {
            handler.dcs_ends(false);
        }
        self.escape();
        self.byte(handler, b);
    }

    /// A byte that is no control, before the end of a control sequence.
    #[inline]
    fn csi_byte<H: Handler>(&mut self, handler: &mut H, b: u8) {
        match b {
            b'0'..=b'9' | b':' | b';' => {
                self.numbers(&[b], State::CsiParam, State::CsiIgnore);
            }
            0x3c..=0x3f if self.state == State::CsiEntry => self.intermediate(b, State::CsiParam, State::CsiIgnore),
            0x20..=0x2f => self.intermediate(b, State::CsiIntermediate, State::CsiIgnore),
            0x40..=0x7e => self.csi(handler, b),
            _ => self.state = State::CsiIgnore,
        }
    }

    fn byte<H: Handler>(&mut self, handler: &mut H, b: u8) {
        if self.state == State::Ground {
            return self.ground(handler, b);
        }
        if self.state == State::Tune {
            return self.tune(handler, b);
        }
        let ignores_controls = matches!(
            self.state,
            State::Osc | State::Apc | State::DcsEntry | State::DcsParam | State::DcsIntermediate | State::DcsStream | State::DcsIgnore | State::Ignored | State::Passing
        );
        match b {
            0x18 | 0x1a => {
                self.string.clear();
                if self.state == State::DcsStream {
                    handler.dcs_ends(false);
                }
                self.state = State::Ground;
                handler.execute(b);
                return;
            }
            0x1b => {
                if matches!(self.state, State::Osc | State::Apc | State::DcsData | State::DcsStream) {
                    self.broken = std::mem::replace(&mut self.state, State::StringEscape);
                    return;
                }
                return self.escape();
            }
            0x07 if self.state == State::Osc => return self.end_string(handler, true),
            // A picture can be long, and the bell is not a part of it.
            0x07 if self.state == State::DcsStream => return handler.execute(b),
            // Sixel and similar payloads may contain line breaks.
            0..=0x1f if self.state == State::DcsData => return self.collect(&[b]),
            0..=0x1f if ignores_controls => return,
            0..=0x1f => return handler.execute(b),
            0x7f => return,
            _ => {}
        }
        match self.state {
            State::Escape => match b {
                b'[' => self.state = State::CsiEntry,
                b']' => self.start_string(State::Osc),
                b'P' => self.state = State::DcsEntry,
                b'_' => self.start_string(State::Apc),
                // How screen and tmux have a title named, which prompts send everywhere.
                b'k' => {
                    self.start_string(State::Osc);
                    self.string.extend_from_slice(b"2;");
                }
                b'X' | b'^' => self.state = State::Ignored,
                0x20..=0x2f => self.intermediate(b, State::EscapeIntermediate, State::EscapeIntermediate),
                0x30..=0x7e => {
                    self.state = State::Ground;
                    handler.esc(&self.intermediates, b);
                }
                _ => self.abandon(handler, b),
            },
            State::EscapeIntermediate => match b {
                0x20..=0x2f => self.intermediate(b, State::EscapeIntermediate, State::EscapeIntermediate),
                0x30..=0x7e => {
                    self.state = State::Ground;
                    handler.esc(&self.intermediates, b);
                }
                _ => self.abandon(handler, b),
            },
            State::CsiEntry | State::CsiParam => self.csi_byte(handler, b),
            State::CsiIntermediate => match b {
                0x20..=0x2f => self.intermediate(b, State::CsiIntermediate, State::CsiIgnore),
                0x40..=0x7e => self.csi(handler, b),
                _ => self.state = State::CsiIgnore,
            },
            State::Tune => {}
            State::CsiIgnore => {
                if (0x40..=0x7e).contains(&b) {
                    self.state = State::Ground;
                }
            }
            State::DcsEntry | State::DcsParam | State::DcsIntermediate => match b {
                b'0'..=b'9' | b':' | b';' if self.state != State::DcsIntermediate => {
                    self.numbers(&[b], State::DcsParam, State::DcsIgnore);
                }
                0x3c..=0x3f if self.state == State::DcsEntry => self.intermediate(b, State::DcsParam, State::DcsIgnore),
                0x20..=0x2f => self.intermediate(b, State::DcsIntermediate, State::DcsIgnore),
                b'p' if self.hands_over && self.intermediates.is_empty() && self.params.get(0, 0) == 1000 => {
                    (self.state, self.handed_over) = (State::Ground, true);
                }
                b't' if !self.is_inner && self.params.is_empty() && self.intermediates.is_empty() => {
                    self.dcs_action = b;
                    self.start_string(State::Passing);
                }
                0x40..=0x7e => {
                    self.dcs_action = b;
                    let stream = handler.dcs_begins(&self.params, &self.intermediates, b);
                    self.start_string(if stream { State::DcsStream } else { State::DcsData });
                }
                _ => self.state = State::DcsIgnore,
            },
            State::Passing => {
                self.string.push(b);
                if self.string == PASSING {
                    self.string.clear();
                    (self.state, self.passed) = (State::Ground, Passed::Within);
                } else if !PASSING.starts_with(&self.string) {
                    self.state = State::DcsData;
                }
            }
            _ => {}
        }
    }
}

/// Prints the valid UTF-8 at the start of a run and returns its length.
fn print_beyond_ascii<H: Handler>(handler: &mut H, run: &[u8]) -> usize {
    if handler.takes_bytes() {
        print_bytes(handler, run);
        return run.len();
    }
    handler.print_text(run)
}

/// The character that some bytes begin with, and how many of them it is. None if they are no
/// whole valid UTF-8. Text is read and checked in one go with it.
#[inline(always)]
pub(crate) fn first_character(bytes: &[u8]) -> Option<(char, usize)> {
    // Nearly all that is not ASCII has two to four bytes, and is told by looking at them once.
    match *bytes {
        [first @ 0xc2..=0xdf, second, ..] if second & 0xc0 == 0x80 => {
            char::from_u32((first as u32 & 0x1f) << 6 | second as u32 & 0x3f).map(|c| (c, 2))
        }
        [first @ 0xe1..=0xef, second, third, ..] if (second & 0xc0 == 0x80) & (third & 0xc0 == 0x80) => {
            char::from_u32((first as u32 & 0xf) << 12 | (second as u32 & 0x3f) << 6 | third as u32 & 0x3f).map(|c| (c, 3))
        }
        // Emoji, and rare Han.
        [0xf0, second @ 0x90..=0xbf, third, fourth, ..] if (third & 0xc0 == 0x80) & (fourth & 0xc0 == 0x80) => {
            char::from_u32((second as u32 & 0x3f) << 12 | (third as u32 & 0x3f) << 6 | fourth as u32 & 0x3f).map(|c| (c, 4))
        }
        _ => any_character(bytes),
    }
}

fn any_character(bytes: &[u8]) -> Option<(char, usize)> {
    let (&first, rest) = bytes.split_first()?;
    let more = |at: usize| rest.get(at).filter(|b| **b & 0xc0 == 0x80).map(|b| (b & 0x3f) as u32);
    let first = first as u32;
    // The least that so many bytes may stand for, as each character is written in one way only.
    let (code, least, length) = match first {
        0..0x80 => return Some((first as u8 as char, 1)),
        0xe0..0xf0 => ((first & 0xf) << 12 | more(0)? << 6 | more(1)?, 0x800, 3),
        0xc0..0xe0 => ((first & 0x1f) << 6 | more(0)?, 0x80, 2),
        0xf0..0xf8 => ((first & 7) << 18 | more(0)? << 12 | more(1)? << 6 | more(2)?, 0x10000, 4),
        _ => return None,
    };
    char::from_u32(code).filter(|_| code >= least).map(|c| (c, length))
}

// Apart, so that text in UTF-8 does not pay for it.
#[cold]
#[inline(never)]
fn print_bytes<H: Handler>(handler: &mut H, bytes: &[u8]) {
    bytes.iter().for_each(|&b| if b < 0x80 { handler.print(b as char) } else { handler.print_byte(b) });
}

/// C1 controls encoded as UTF-8 are not printable.
pub(crate) fn is_c1(c: char) -> bool {
    ('\u{80}'..'\u{a0}').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_the_same_read_at_once_and_a_byte_at_a_time() {
        let parts = ["", "0", "7", "38", "255", "007", "1000", "65535", "65536", "99999999"];
        let all = parts.iter().flat_map(|a| parts.iter().flat_map(move |b| [";", ":"].map(|by| format!("{a}{by}{b}"))));
        let many = [";".repeat(MAX_PARAMS + 5), "1:22;".repeat(MAX_PARAMS)];
        for numbers in all.chain(many) {
            for end in ["", "m", "m1;2;3", "\u{fc}\u{fc}", "/;;;", "<1;2", "\x1b[1;1H"] {
                let bytes = format!("{numbers}{end}").into_bytes();
                let (mut at_once, mut each) = (Params::default(), Params::default());
                each.push(false);
                let taken = at_once.take(&bytes);
                assert_eq!((taken, &at_once), (each.take_each(&bytes), &each), "{numbers}{end}");
                for cut in 1..taken.min(20) {
                    let mut in_two = Params::default();
                    assert_eq!(in_two.take(&bytes[..cut]), cut);
                    in_two.take(&bytes[cut..]);
                    assert_eq!(in_two, at_once, "{numbers}{end} cut at {cut}");
                }
            }
        }
    }

    #[test]
    fn text_ends_at_the_first_control_wherever_that_is() {
        for length in [0, 1, 7, 8, 9, 31, 32, 33, 47, 80] {
            for at in 0..length {
                for first in 0..=255 {
                    let mut bytes = vec![b'a'; length];
                    (bytes[length - 1], bytes[at]) = (0x7f, first);
                    let ends = |is: fn(&u8) -> bool| bytes.iter().position(is).unwrap_or(length);
                    assert_eq!(text_len(&bytes), ends(|b| *b < 0x20 || *b == 0x7f), "{bytes:x?}");
                    assert_eq!(ascii_len(&bytes), ends(|b| *b >= 0x80), "{bytes:x?}");
                    assert_eq!(letters_len(&bytes), ends(|b| !(b' '..=b'~').contains(b)), "{bytes:x?}");
                }
            }
        }
    }

    #[test]
    fn characters_are_read_as_the_standard_library_reads_them() {
        let same = |bytes: &[u8]| {
            let known = match std::str::from_utf8(bytes) {
                Ok(text) => text,
                Err(e) => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap(),
            };
            assert_eq!(first_character(bytes), known.chars().next().map(|c| (c, c.len_utf8())), "{bytes:x?}");
        };
        same(b"");
        let edges = [0, 0x41, 0x7f, 0x80, 0x8f, 0x90, 0x9f, 0xa0, 0xbf, 0xc0, 0xff];
        for first in 0..=255 {
            same(&[first]);
            for second in 0..=255 {
                same(&[first, second]);
                for third in edges {
                    same(&[first, second, third]);
                    edges.iter().for_each(|&fourth| same(&[first, second, third, fourth]));
                }
            }
        }
        ('\0'..=char::MAX).for_each(|c| same(c.encode_utf8(&mut [0; 4]).as_bytes()));
    }

    #[derive(Default, Debug, PartialEq)]
    struct Log(Vec<String>);

    impl Handler for Log {
        fn print(&mut self, c: char) {
            self.0.push(format!("print {c}"));
        }
        fn execute(&mut self, b: u8) {
            self.0.push(format!("exec {b:02x}"));
        }
        fn csi(&mut self, p: &Params, i: &[u8], a: u8) {
            let groups: Vec<_> = p.groups().map(|g| g.iter().map(|v| v.map_or("_".into(), |v| v.to_string())).collect::<Vec<_>>().join(":")).collect();
            self.0.push(format!("csi {}{} {}", String::from_utf8_lossy(i), a as char, groups.join(";")));
        }
        fn esc(&mut self, i: &[u8], a: u8) {
            self.0.push(format!("esc {}{}", String::from_utf8_lossy(i), a as char));
        }
        fn osc(&mut self, d: &mut Vec<u8>, bell: bool) {
            self.0.push(format!("osc {} {bell}", String::from_utf8_lossy(d)));
        }
        fn dcs(&mut self, p: &Params, i: &[u8], a: u8, d: &[u8]) {
            self.0.push(format!("dcs {}{} {} {}", String::from_utf8_lossy(i), a as char, p.get(0, 0), String::from_utf8_lossy(d)));
        }
        fn apc(&mut self, d: &mut Vec<u8>) {
            self.0.push(format!("apc {}", String::from_utf8_lossy(d)));
        }
        fn tune(&mut self, d: &[u8]) {
            self.0.push(format!("tune {}", String::from_utf8_lossy(d)));
        }
    }

    /// Every case must parse the same whole and split at every byte.
    fn parse(input: &[u8]) -> Vec<String> {
        let mut whole = Log::default();
        Parser::default().advance(&mut whole, input);
        let mut split = Log::default();
        let mut parser = Parser::default();
        for b in input {
            parser.advance(&mut split, &[*b]);
        }
        assert_eq!(whole, split);
        whole.0
    }

    #[test]
    fn csi_parameters() {
        assert_eq!(parse(b"\x1b[1;;3m"), ["csi m 1;_;3"]);
        assert_eq!(parse(b"\x1b[4:3;38:2::1:2:3m"), ["csi m 4:3;38:2:_:1:2:3"]);
        assert_eq!(parse(b"\x1b[?1049h"), ["csi ?h 1049"]);
        assert_eq!(parse(b"\x1b[2 q\x1b[m"), ["csi  q 2", "csi m "]);
        assert_eq!(parse(b"\x1b[99999999C"), ["csi C 65535"]);
    }

    #[test]
    fn controls_inside_a_sequence_run_and_cancel_aborts() {
        assert_eq!(parse(b"\x1b[1\n2A"), ["exec 0a", "csi A 12"]);
        assert_eq!(parse(b"\x1b[1\x18A"), ["exec 18", "print A"]);
        assert_eq!(parse(b"\x1b[1\x1b[2A"), ["csi A 2"]);
        assert_eq!(parse(b"\x1b[1?2hA"), ["print A"]);
    }

    #[test]
    fn strings_and_their_terminators() {
        assert_eq!(parse(b"\x1b]0;hi\x07"), ["osc 0;hi true"]);
        assert_eq!(parse("\x1b]0;h\u{e9}\x1b\\".as_bytes()), ["osc 0;h\u{e9} false"]);
        assert_eq!(parse(b"\x1bP1$qm\x1b\\"), ["dcs $q 1 m"]);
        assert_eq!(parse(b"\x1b_Ga=T;AAAA\x1b\\x"), ["apc Ga=T;AAAA", "print x"]);
        assert_eq!(parse(b"\x1b^secret\x1b\\x"), ["esc \\", "print x"]);
    }

    #[test]
    fn a_string_that_an_escape_breaks_off_is_dropped() {
        for string in ["]0;hi", "P1$qm", "_Ga=T;AAAA", "^secret", "Xsecret", "k"] {
            assert_eq!(parse(format!("\x1b{string}\x1b[2Ax").as_bytes()), ["csi A 2", "print x"], "{string}");
            assert_eq!(parse(format!("\x1b{string}\x1b\x1b\\x").as_bytes()), ["esc \\", "print x"], "{string}");
            assert_eq!(parse(format!("\x1b{string}\x1b\x18x").as_bytes()), ["exec 18", "print x"], "{string}");
            assert_eq!(parse(format!("\x1b{string}\x1b]2;a\x07x").as_bytes()), ["osc 2;a true", "print x"], "{string}");
        }
    }

    #[test]
    fn an_escape_and_what_makes_it_an_end_can_come_apart() {
        let (mut log, mut parser) = (Log::default(), Parser::default());
        parser.advance(&mut log, b"\x1b]0;x\x1b");
        assert!(log.0.is_empty());
        parser.advance(&mut log, b"\\y");
        assert_eq!(log.0, ["osc 0;x false", "print y"]);
    }

    #[test]
    fn what_tmux_says_of_its_windows_is_handed_over() {
        let input = b"a\x1b[1m\x1bP1000p%begin 1 2 0\r\n";
        let (before, after) = input.split_at(12);
        // However it is cut, it stops right after the introducer.
        for cut in 0..=before.len() {
            let (mut log, mut parser) = (Log::default(), Parser { hands_over: true, ..Parser::default() });
            parser.advance(&mut log, &input[..cut.min(before.len() - 1)]);
            assert!(!parser.take_handed_over());
            let rest = &input[cut.min(before.len() - 1)..];
            let taken = parser.advance_some(&mut log, rest);
            assert_eq!(&rest[taken..], after);
            assert!(parser.take_handed_over() && !parser.take_handed_over());
            // Its end has been taken by whoever had it, and the shell goes on.
            parser.advance(&mut log, b"b");
            assert_eq!(log.0, ["print a", "csi m 1", "print b"]);
        }
        // Not where nobody takes it, and not what only looks like it.
        assert_eq!(parse(b"\x1bP1000p%exit\r\n\x1b\\x"), ["dcs p 1000 %exit\r\n", "print x"]);
        for other in [b"\x1bP1001pq".as_slice(), b"\x1bP$1000pq", b"\x1bP1000$pq", b"\x1bP?1000pq", b"\x1b[1000pq"] {
            let mut parser = Parser { hands_over: true, ..Parser::default() };
            assert_eq!(parser.advance_some(&mut Log::default(), other), other.len());
            assert!(!parser.take_handed_over(), "{}", other.escape_ascii());
        }
    }

    #[test]
    fn music_goes_on_until_its_end_or_anything_else() {
        assert_eq!(parse(b"\x1b[|MF T120 c#4.\x0ex"), ["tune MF T120 c#4.", "print x"]);
        assert_eq!(parse(b"\x1b[|\x0e"), ["tune "]);
        // A picture on the screen, a word, a line break and another sequence end it.
        assert_eq!(parse(b"\x1b[|cd|"), ["print |"]);
        assert_eq!(parse("\x1b[|cé".as_bytes()), ["print é"]);
        assert_eq!(parse(b"\x1b[|c\n\x1b[|c\x1b[H"), ["exec 0a", "csi H "]);
        assert_eq!(parse(b"\x1b[?|\x1b[1|"), ["csi ?| ", "csi | 1"]);
        let long = [b"\x1b[|", &[b'c'; music::LONGEST][..], b"cz\x0e"].concat();
        assert_eq!(parse(&long), ["print c", "print z", "exec 0e"]);
    }

    #[test]
    fn utf8_replaces_each_maximal_bad_prefix() {
        assert_eq!(parse("a\u{1f600}".as_bytes()), ["print a", "print \u{1f600}"]);
        assert_eq!(parse(b"\xe2\x82A"), ["print \u{fffd}", "print A"]);
        assert_eq!(parse(b"\xe2\x82\x1b[A"), ["print \u{fffd}", "csi A "]);
        assert_eq!(parse(b"\xc0\xff"), ["print \u{fffd}", "print \u{fffd}"]);
        assert_eq!(parse(b"\xe0\x80\x80"), ["print \u{fffd}"; 3]);
    }

    #[test]
    fn too_many_parameters_drop_the_sequence() {
        let mut input = b"\x1b[".to_vec();
        input.extend(b"1;".repeat(MAX_PARAMS));
        input.extend(b"mA");
        assert_eq!(parse(&input), ["print A"]);
    }
}
