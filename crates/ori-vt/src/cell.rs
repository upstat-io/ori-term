//! Cells and rows.
//!
//! A cell is 16 bytes. The rare attributes (combined characters, underline
//! colour, hyperlinks) live in a side table owned by the row, so they are freed
//! with the row and need no reference counting across the grid.

use crate::line::{Bit, Facts, Stature};
use crate::loaded::Loaded;
use crate::parser::{TOP, first_character};
use crate::width::{alone, alone_beyond_ascii, may_turn};
pub use crate::line::{Hyperlink, LineSize, Mark};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, OnceLock};

/// A colour packed into 32 bits: the default, a palette index, RGB, or one of two by how
/// bright the ground of the terminal is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Color(u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorKind {
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
    Either { light: Color, dark: Color },
}

/// The pairs that [`Color::either`] has made, for all terminals together. They do not fit
/// into a cell, and who reads one has only that. Few programs use them, and those a handful,
/// so the table has a fixed size and is never emptied. Its pages stay untouched until then.
static PAIRS: [OnceLock<[Color; 2]>; 4096] = [const { OnceLock::new() }; 4096];
/// Places looked at for a pair.
const TRIED: usize = 16;

impl Color {
    pub const DEFAULT: Self = Self(0);

    pub const fn indexed(i: u8) -> Self {
        Self(1 << 24 | i as u32)
    }

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self(2 << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32)
    }

    /// One for a light ground and one for a dark one. Whoever fills the table gets only the
    /// second for further pairs.
    #[cold]
    pub fn either(light: Self, dark: Self) -> Self {
        if light == dark {
            return dark;
        }
        let mut hasher = DefaultHasher::new();
        (light, dark).hash(&mut hasher);
        let first = hasher.finish() as usize;
        let mut places = (first..).take(TRIED).map(|at| at % PAIRS.len());
        places.find(|&at| *PAIRS[at].get_or_init(|| [light, dark]) == [light, dark]).map_or(dark, |at| Self(3 << 24 | at as u32))
    }

    pub fn kind(self) -> ColorKind {
        let [tag, r, g, b] = self.0.to_be_bytes();
        match tag {
            0 => ColorKind::Default,
            1 => ColorKind::Indexed(b),
            2 => ColorKind::Rgb(r, g, b),
            _ => {
                let pair = PAIRS.get((self.0 & 0xff_ffff) as usize).and_then(OnceLock::get);
                pair.map_or(ColorKind::Default, |&[light, dark]| ColorKind::Either { light, dark })
            }
        }
    }
}

impl std::fmt::Debug for Color {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.kind().fmt(f)
    }
}

/// Style bits, plus the cell's place in a wide character.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Flags(pub u16);

impl Flags {
    pub const BOLD: Self = Self(1);
    pub const FAINT: Self = Self(1 << 1);
    pub const ITALIC: Self = Self(1 << 2);
    pub const BLINK: Self = Self(1 << 3);
    pub const REVERSE: Self = Self(1 << 4);
    pub const HIDDEN: Self = Self(1 << 5);
    pub const STRIKE: Self = Self(1 << 6);
    pub const OVERLINE: Self = Self(1 << 7);
    /// DECSCA: selective erase leaves the cell alone.
    pub const PROTECTED: Self = Self(1 << 8);
    /// The left half of a wide character.
    pub const WIDE: Self = Self(1 << 9);
    /// The right half, which holds no content of its own.
    pub const SPACER: Self = Self(1 << 10);
    /// Blank last column, left because a wide character wrapped to the next row.
    pub const WRAP_SPACER: Self = Self(1 << 11);
    /// One cell of a block with a size of its own. All but the first are spacers too.
    pub const SIZED: Self = Self(1 << 15);
    const UNDERLINE_SHIFT: u16 = 12;
    const UNDERLINE_MASK: u16 = 0b111 << Self::UNDERLINE_SHIFT;
    const LAYOUT: u16 = Self::WIDE.0 | Self::SPACER.0 | Self::WRAP_SPACER.0 | Self::SIZED.0;

    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn set(&mut self, other: Self, on: bool) {
        if on { self.0 |= other.0 } else { self.0 &= !other.0 }
    }

    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(crate) const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// Whether the cell is anything but a character of its own in one column.
    pub(crate) const fn is_part(self) -> bool {
        self.0 & Self::LAYOUT != 0
    }

    pub const fn underline(self) -> Underline {
        match (self.0 & Self::UNDERLINE_MASK) >> Self::UNDERLINE_SHIFT {
            0 => Underline::None,
            1 => Underline::Single,
            2 => Underline::Double,
            3 => Underline::Curly,
            4 => Underline::Dotted,
            _ => Underline::Dashed,
        }
    }

    pub fn set_underline(&mut self, u: Underline) {
        self.0 = self.0 & !Self::UNDERLINE_MASK | (u as u16) << Self::UNDERLINE_SHIFT;
    }

    pub(crate) const fn style(self) -> Self {
        Self(self.0 & !Self::LAYOUT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u16)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// Styles that hardly any program uses, and that no cell has room for: raised and lowered
/// letters, the font, a frame, and the marks of ideograms. Each holds a number of its own.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Rare(u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    Raised,
    Lowered,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    Box,
    Circle,
}

/// Which bits a style has, and the number of SGR for each value from 1 on.
type Kind = (u16, u16, &'static [u16]);
const SCRIPT: Kind = (0, 0b11, &[73, 74]);
const FRAME: Kind = (2, 0b11, &[51, 52]);
const FONT: Kind = (4, 0b1111, &[11, 12, 13, 14, 15, 16, 17, 18, 19, 20]);
const IDEOGRAM: Kind = (8, 0b111, &[60, 61, 62, 63, 64]);

impl Rare {
    /// Sets what a number of SGR says, if it is one of these.
    #[cold]
    pub(crate) fn set(&mut self, number: u16) {
        let kind = match number {
            10..=20 | 23 => FONT,
            51 | 52 | 54 => FRAME,
            60..=65 => IDEOGRAM,
            73..=75 => SCRIPT,
            _ => return,
        };
        let value = kind.2.iter().position(|n| *n == number).map_or(0, |at| at as u16 + 1);
        // The end of italics is that of black letter too, and of no other font.
        if number != 23 || self.font() == Some(Self::BLACK_LETTER) {
            self.0 = self.0 & !(kind.1 << kind.0) | value << kind.0;
        }
    }

    fn value(self, kind: Kind) -> u16 {
        self.0 >> kind.0 & kind.1
    }

    /// The numbers of SGR that make it from none.
    pub(crate) fn numbers(self) -> impl Iterator<Item = u16> {
        [FONT, FRAME, IDEOGRAM, SCRIPT].into_iter().filter_map(move |kind| kind.2.get((self.value(kind) as usize).checked_sub(1)?).copied())
    }

    /// What both have.
    pub(crate) fn common(self, other: Self) -> Self {
        [FONT, FRAME, IDEOGRAM, SCRIPT].into_iter().filter(|kind| self.value(*kind) == other.value(*kind)).fold(Self(0), |all, kind| Self(all.0 | self.0 & kind.1 << kind.0))
    }

    /// Letters like those of old German prints, as a number of [`Self::font`].
    pub const BLACK_LETTER: u8 = 10;

    /// One of nine further fonts, or black letter.
    pub fn font(self) -> Option<u8> {
        Some(self.value(FONT) as u8).filter(|n| *n > 0)
    }

    pub fn script(self) -> Option<Script> {
        [None, Some(Script::Raised), Some(Script::Lowered), None][self.value(SCRIPT) as usize]
    }

    pub fn frame(self) -> Option<Frame> {
        [None, Some(Frame::Box), Some(Frame::Circle), None][self.value(FRAME) as usize]
    }

    /// Lines beside ideograms: below, two below, above, two above, and a mark of stress.
    pub fn ideogram(self) -> Option<u8> {
        Some(self.value(IDEOGRAM) as u8).filter(|n| *n > 0)
    }
}

/// What new cells are written with.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Pen {
    pub fg: Color,
    pub bg: Color,
    pub underline_color: Color,
    pub flags: Flags,
    pub rare: Rare,
    pub link: Option<Arc<Hyperlink>>,
}

impl Pen {
    pub(crate) fn is_plain(&self) -> bool {
        self.fg == Color::DEFAULT && self.bg == Color::DEFAULT && self.flags.style() == Flags(0) && !self.needs_extra()
    }

    /// Whether a cell has no room for all of it.
    fn needs_extra(&self) -> bool {
        // At once and not one after the other, as this is asked for every piece of text.
        self.link.is_some() | (self.underline_color.0 | u32::from(self.rare.0) != Color::DEFAULT.0)
    }

    /// Erased cells keep only the background, as xterm does.
    pub fn blank(&self) -> Cell {
        Cell { bg: self.bg, ..Cell::default() }
    }

    pub(crate) fn extra(&self) -> Extra {
        Extra { underline_color: self.underline_color, rare: self.rare, link: self.link.clone(), ..Extra::default() }
    }
}

/// What a cell shows instead of a letter of the font.
#[derive(Debug, Clone, PartialEq)]
pub enum Own {
    Block(Bit),
    /// A character that a program loaded, as it was when this was printed.
    Loaded(Arc<Loaded>),
}

/// What few cells have.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Extra {
    /// The whole grapheme cluster, when it is more than one character.
    pub cluster: Option<Box<str>>,
    /// In a box, as nearly no cell has one and all of these are moved about.
    pub own: Option<Box<Own>>,
    pub underline_color: Color,
    pub rare: Rare,
    pub link: Option<Arc<Hyperlink>>,
    /// The cursor was sent to this very cell, and what is written from here on is no part of
    /// the sentence before it. Only noted beside text that may run from right to left.
    pub placed: bool,
}

/// One column of a row. What few cells have is an [`Extra`] of the row, which keeps these small.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub flags: Flags,
    /// One-based index into the row's extras; zero means none.
    pub(crate) extra: u16,
}

const _: () = assert!(size_of::<Cell>() == 16);

impl Default for Cell {
    fn default() -> Self {
        Self { ch: ' ', fg: Color::DEFAULT, bg: Color::DEFAULT, flags: Flags(0), extra: 0 }
    }
}

impl Cell {
    pub fn is_blank(&self) -> bool {
        *self == Self::default()
    }
}

/// What is known of the cells of a row, so that packing it need not look at each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Holds {
    #[default]
    Anything,
    /// Text without any style. Each cell is blank but for its character, or half of a wide one.
    Plain,
    /// The same, and all of it is ASCII.
    Ascii,
}

#[derive(Debug, Clone, Default)]
pub struct Row {
    pub(crate) cells: Vec<Cell>,
    pub(crate) extras: Vec<Extra>,
    /// Every cell from here on is blank. Clearing and measuring stop here, so
    /// a short line costs only its own length.
    pub(crate) occupied: usize,
    /// Letters that may run from right to left were written to it since it was empty.
    pub(crate) turned: bool,
    /// Whoever gets a row to change it loses this, and only writing plain text keeps it.
    pub(crate) holds: Holds,
    /// Changes whenever the row may have, and never repeats, so that a renderer
    /// can keep what it built for a row.
    pub(crate) stamp: u64,
    pub(crate) facts: Facts,
}

/// A row is asked for them as for its cells.
impl Deref for Row {
    type Target = Facts;
    fn deref(&self) -> &Facts {
        &self.facts
    }
}

impl DerefMut for Row {
    fn deref_mut(&mut self) -> &mut Facts {
        &mut self.facts
    }
}

impl Holds {
    /// What a row holds when plain text beyond ASCII was added.
    fn with_more(self) -> Self {
        if self == Self::Anything { self } else { Self::Plain }
    }
}

/// Characters that go into a row together.
pub(crate) struct Run {
    pub columns: usize,
    pub bytes: usize,
    pub last: char,
}

/// So many letters of ASCII are worth being put apart from what is around them.
pub(crate) const LONG: usize = 24;

/// Bounds what a stream of combining marks can store in one cell, in bytes.
pub(crate) const MAX_CLUSTER: usize = 128;

/// Where the characters of a run go, each if there is room for it.
trait Room {
    fn narrow(&mut self, ch: char) -> bool;
    fn wide(&mut self, ch: char) -> bool;
    /// As many of these as there is room for. Returns how many that were.
    fn letters(&mut self, letters: &[u8]) -> usize;
}

/// So many columns, to know what goes into them before anything is written.
impl Room for usize {
    #[inline(always)]
    fn narrow(&mut self, _: char) -> bool {
        self.checked_sub(1).map(|left| *self = left).is_some()
    }

    #[inline(always)]
    fn wide(&mut self, _: char) -> bool {
        self.checked_sub(2).map(|left| *self = left).is_some()
    }

    #[inline(always)]
    fn letters(&mut self, letters: &[u8]) -> usize {
        let count = letters.len().min(*self);
        *self -= count;
        count
    }
}

/// Cells that need only their characters.
impl Room for &mut [Cell] {
    #[inline(always)]
    fn narrow(&mut self, ch: char) -> bool {
        self.split_off_first_mut().map(|one| one.ch = ch).is_some()
    }

    #[inline(always)]
    fn wide(&mut self, ch: char) -> bool {
        let Some([one, other]) = self.split_off_mut(..2) else { return false };
        one.ch = ch;
        one.flags = one.flags.with(Flags::WIDE);
        other.flags = other.flags.with(Flags::SPACER);
        true
    }

    #[inline(always)]
    fn letters(&mut self, letters: &[u8]) -> usize {
        let count = letters.len().min(self.len());
        let cells = self.split_off_mut(..count).unwrap_or_default();
        cells.iter_mut().zip(letters).for_each(|(cell, b)| cell.ch = *b as char);
        count
    }
}

/// Puts the characters at the start of a text that join nothing where they go, as long as there
/// is room and up to many letters of ASCII. Returns how many bytes that were.
///
/// Words and signs of all lengths alternate in most text, so there is one loop for all, in which
/// each character is told and read from four bytes at once. Each length goes on by itself, as
/// what they have in common would cost another step for it.
#[inline(always)]
fn run_of<const WIDE: bool>(text: &[u8], room: &mut impl Room) -> usize {
    let mut rest = text;
    loop {
        if let Some(four) = rest.first_chunk() {
            let four = u32::from_le_bytes(*four);
            if four & 0x80 == 0 {
                if let Some(eight) = rest.first_chunk() && u64::from_le_bytes(*eight) & TOP == 0 {
                    let count = rest.iter().take(LONG).take_while(|b| **b < 0x80).count();
                    let done = if count < LONG { room.letters(&rest[..count]) } else { 0 };
                    if done > 0 {
                        rest = &rest[done..];
                        continue;
                    }
                } else if room.narrow(four as u8 as char) {
                    rest = &rest[1..];
                    continue;
                }
                break;
            }
            if four & 0xc0e0 == 0x80c0 {
                if put_code::<WIDE>((four & 0x1f) << 6 | four >> 8 & 0x3f, room) {
                    rest = &rest[2..];
                    continue;
                }
                break;
            }
            // Three bytes whose first five bits are zeros have room in two, and are no character.
            if four & 0xc0_c0f0 == 0x80_80e0 && four & 0x200f != 0 {
                if put_code::<WIDE>((four & 0xf) << 12 | four >> 2 & 0xfc0 | four >> 16 & 0x3f, room) {
                    rest = &rest[3..];
                    continue;
                }
                break;
            }
        }
        match any_alone::<WIDE>(rest) {
            Some((ch, columns)) if put(ch, columns, room) => rest = &rest[ch.len_utf8()..],
            _ => break,
        }
    }
    text.len() - rest.len()
}

/// Puts one character of two or three bytes.
#[inline(always)]
fn put_code<const WIDE: bool>(code: u32, room: &mut impl Room) -> bool {
    char::from_u32(code).is_some_and(|ch| put(ch, alone_beyond_ascii::<WIDE>(ch), room))
}

/// Puts one character, if it joins nothing and there is room for it.
#[inline(always)]
fn put(ch: char, columns: usize, room: &mut impl Room) -> bool {
    match columns {
        0 => false,
        1 => room.narrow(ch),
        _ => room.wide(ch),
    }
}

/// The first character of any text and its columns, for the last bytes of one and for characters
/// of four.
#[cold]
#[inline(never)]
fn any_alone<const WIDE: bool>(text: &[u8]) -> Option<(char, usize)> {
    first_character(text).map(|(ch, _)| (ch, alone::<WIDE>(ch)))
}

/// The last character of a text that is whole.
fn last_character(text: &[u8]) -> char {
    let start = text.iter().rposition(|b| b & 0xc0 != 0x80).unwrap_or(0);
    first_character(&text[start..]).map_or(' ', |(ch, _)| ch)
}

/// Writes letters that are alike in all else. Apart from what makes the cell, so that it
/// comes in two registers and each letter is written in as few steps.
#[inline(never)]
fn letters(cells: &mut [Cell], run: &[u8], cell: Cell) {
    for (target, &b) in cells.iter_mut().zip(run) {
        *target = Cell { ch: b as char, ..cell };
    }
}

impl Row {
    pub fn new(columns: usize, fill: Cell) -> Self {
        let (occupied, holds) = if fill.is_blank() { (0, Holds::Ascii) } else { (columns, Holds::Anything) };
        Self { cells: vec![fill; columns], occupied, holds, ..Self::default() }
    }

    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    pub fn len(&self) -> usize {
        self.cells.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    pub fn extra(&self, column: usize) -> Option<&Extra> {
        self.extras.get((self.cells.get(column)?.extra as usize).checked_sub(1)?)
    }

    /// Columns up to the last cell that is not blank.
    pub fn used(&self) -> usize {
        self.cells[..self.occupied].iter().rposition(|c| !c.is_blank()).map_or(0, |i| i + 1)
    }

    fn occupy(&mut self, end: usize) {
        self.occupied = self.occupied.max(end);
    }

    /// Empties the row, keeping its storage.
    #[inline]
    pub(crate) fn clear(&mut self, blank: Cell) {
        // Nearly every row of output, and each one that scrolls is cleared.
        if self.extras.capacity() == 0 && blank.is_blank() {
            self.cells[..self.occupied].fill(blank);
            (self.occupied, self.holds, self.turned, self.facts) = (0, Holds::Ascii, false, Facts::default());
        } else {
            self.clear_all(blank);
        }
    }

    #[inline(never)]
    fn clear_all(&mut self, blank: Cell) {
        if blank.is_blank() {
            self.cells[..self.occupied].fill(blank);
            (self.occupied, self.holds) = (0, Holds::Ascii);
        } else {
            self.cells.fill(blank);
            (self.occupied, self.holds) = (self.cells.len(), Holds::Anything);
        }
        // Few rows need many of these, and those that did need not keep the room.
        if self.extras.capacity() > 16 {
            self.extras = Vec::new();
        }
        self.extras.clear();
        self.turned = false;
        self.facts = Facts::default();
    }

    /// Writes one character, clearing the other half of any wide character it
    /// lands on. The caller guarantees that a wide one fits.
    pub fn write(&mut self, column: usize, ch: char, wide: bool, pen: &Pen) {
        let cell = self.prepare(column, column + 1 + wide as usize, ch, pen);
        if wide {
            self.cells[column] = Cell { flags: cell.flags.with(Flags::WIDE), ..cell };
            self.cells[column + 1] = Cell { ch: ' ', flags: cell.flags.with(Flags::SPACER), ..cell };
        } else {
            self.cells[column] = cell;
            if may_turn(ch) {
                self.turned = true;
            }
        }
    }

    /// Makes room for new cells and returns what to fill them with.
    #[inline(always)]
    pub(crate) fn prepare(&mut self, start: usize, end: usize, ch: char, pen: &Pen) -> Cell {
        self.holds = Holds::Anything;
        self.split_wide(start, end);
        self.occupy(end);
        // A new end belongs to a new line, until that wraps too.
        self.wrapped &= end < self.cells.len();
        let extra = if pen.needs_extra() { self.intern(pen.extra()) } else { 0 };
        Cell { ch, fg: pen.fg, bg: pen.bg, flags: pen.flags.style(), extra }
    }

    /// Writes a run of printable ASCII. The caller guarantees that it fits.
    #[inline(always)]
    pub(crate) fn write_ascii(&mut self, column: usize, run: &[u8], pen: &Pen) {
        let end = column + run.len();
        if self.is_ready(column, pen) {
            self.occupy(end);
            self.wrapped &= end < self.cells.len();
            return self.cells[column..end].iter_mut().zip(run).for_each(|(cell, b)| cell.ch = *b as char);
        }
        let cell = self.prepare(column, end, ' ', pen);
        letters(&mut self.cells[column..], run, cell);
    }

    /// Whether the cells from here on are as this pen would leave them, but for their characters.
    #[inline(always)]
    fn is_ready(&self, column: usize, pen: &Pen) -> bool {
        self.occupied <= column && pen.is_plain()
    }

    /// Writes the characters at the start of a text that join nothing, as far as these columns go.
    /// `WIDE` is whether those of ambiguous width take two.
    /// They are read and written in one pass, as each step for one character counts.
    // It stays apart, as what is around it would otherwise take registers from the loop that each
    // letter passes, and any change there could make all such text dearer.
    #[inline(never)]
    pub(crate) fn write_alone<const WIDE: bool>(&mut self, columns: std::ops::Range<usize>, text: &[u8], pen: &Pen) -> Run {
        let start = columns.start;
        // Plain text where nothing stands yet, which is most, only needs its characters. For any
        // other the last column has to be known before anything is written, as half of a wide
        // character may be left over.
        let ready = self.is_ready(start, pen);
        let mut most = columns.len();
        if ready {
            self.holds = self.holds.with_more();
        } else {
            let mut left = most;
            run_of::<WIDE>(text, &mut left);
            most -= left;
            let cell = self.prepare(start, start + most, ' ', pen);
            self.cells[start..start + most].fill(cell);
        }
        let mut cells = &mut self.cells[start..start + most];
        let bytes = run_of::<WIDE>(text, &mut cells);
        let columns = most - cells.len();
        self.occupy(start + columns);
        self.wrapped &= start + columns < self.cells.len();
        Run { columns, bytes, last: last_character(&text[..bytes]) }
    }

    /// Writes the same narrow character to a range of columns.
    pub(crate) fn write_all(&mut self, columns: std::ops::Range<usize>, ch: char, pen: &Pen) {
        if !columns.is_empty() {
            let cell = self.prepare(columns.start, columns.end, ch, pen);
            self.cells[columns].fill(cell);
        }
    }

    /// Notes that the cursor was sent to a cell that was just written.
    #[cold]
    pub(crate) fn place(&mut self, column: usize) {
        let extra = Extra { placed: true, ..self.extra(column).cloned().unwrap_or_default() };
        self.cells[column].extra = self.intern(extra);
    }

    /// Makes a text what a cell would hold with one more character.
    #[inline]
    pub(crate) fn cluster_with(&self, column: usize, ch: char, text: &mut String) {
        text.clear();
        match self.extra(column).and_then(|e| e.cluster.as_deref()) {
            Some(cluster) => text.push_str(cluster),
            None => text.push(self.cells[column].ch),
        }
        text.push(ch);
    }

    /// Appends to the grapheme cluster in a cell.
    pub fn combine(&mut self, column: usize, ch: char) {
        let mut text = String::new();
        self.cluster_with(column, ch, &mut text);
        self.set_cluster(column, &text);
    }

    /// Gives a cell the grapheme cluster that [`Self::cluster_with`] made of it.
    pub(crate) fn set_cluster(&mut self, column: usize, cluster: &str) {
        if cluster.len() > MAX_CLUSTER {
            return;
        }
        // An accent may come to a cell that nothing was written to.
        self.occupy(column + 1);
        self.cells[column].flags.set(Flags::WRAP_SPACER, false);
        let known = self.extra(column).map(|e| (e.own.clone().filter(|own| matches!(**own, Own::Loaded(_))), e.underline_color, e.rare, e.link.clone(), e.placed));
        let (own, underline_color, rare, link, placed) = known.unwrap_or_default();
        let extra = Extra { cluster: Some(cluster.into()), own, underline_color, rare, link, placed };
        self.cells[column].extra = self.intern(extra);
    }

    /// The character that a program loaded and that a cell shows.
    pub fn loaded(&self, column: usize) -> Option<&Arc<Loaded>> {
        match self.extra(column)?.own.as_deref()? {
            Own::Loaded(loaded) => Some(loaded),
            Own::Block(_) => None,
        }
    }

    /// Has a cell show it instead of its letter.
    pub(crate) fn show(&mut self, column: usize, loaded: Arc<Loaded>) {
        let extra = Extra { own: Some(Box::new(Own::Loaded(loaded))), ..self.extra(column).cloned().unwrap_or_default() };
        self.cells[column].extra = self.intern(extra);
    }

    /// Turns a narrow cell into a wide one, for clusters such as emoji followed
    /// by a presentation selector.
    pub(crate) fn widen(&mut self, column: usize) {
        self.split_wide(column + 1, column + 2);
        self.occupy(column + 2);
        self.cells[column].flags.set(Flags::WIDE, true);
        let mut spacer = Cell { ch: ' ', ..self.cells[column] };
        spacer.flags.set(Flags::WIDE, false);
        spacer.flags.set(Flags::SPACER, true);
        self.cells[column + 1] = spacer;
    }

    /// Turns a wide cell into a narrow one, for a text presentation selector.
    pub(crate) fn narrow(&mut self, column: usize) {
        self.cells[column].flags.set(Flags::WIDE, false);
        self.cells[column + 1] = Cell { bg: self.cells[column].bg, ..Cell::default() };
    }

    /// The line stops here: what follows on the next row is another one.
    pub(crate) fn end_line(&mut self) {
        self.wrapped = false;
        if let Some(last) = self.cells.last_mut() {
            last.flags.set(Flags::WRAP_SPACER, false);
        }
    }

    pub(crate) fn intern(&mut self, extra: Extra) -> u16 {
        self.holds = Holds::Anything;
        // Neighbouring cells usually share a link or underline colour.
        if self.extras.last().is_some_and(|last| last.cluster == extra.cluster && *last == extra) {
            return self.extras.len() as u16;
        }
        if self.extras.len() >= self.cells.len().max(16) * 2 {
            self.compact();
        }
        if self.extras.len() >= u16::MAX as usize {
            return 0;
        }
        self.extras.push(extra);
        self.extras.len() as u16
    }

    /// Drops extras that no cell uses any more.
    pub(crate) fn compact(&mut self) {
        // Written from left to right, as most rows are, they are in order already.
        let (mut last, mut count) = (0, 0);
        let in_order = self.cells[..self.occupied].iter().filter(|cell| cell.extra != 0).all(|cell| {
            count += (cell.extra > last) as usize;
            cell.extra >= std::mem::replace(&mut last, cell.extra)
        });
        if in_order {
            if count < self.extras.len() {
                self.close_gaps();
            }
            return;
        }
        let mut old = std::mem::take(&mut self.extras);
        let mut moved = vec![0u16; old.len()];
        for cell in &mut self.cells[..self.occupied] {
            let Some(i) = (cell.extra as usize).checked_sub(1) else { continue };
            if moved[i] == 0 {
                self.extras.push(std::mem::take(&mut old[i]));
                moved[i] = self.extras.len() as u16;
            }
            cell.extra = moved[i];
        }
    }

    /// The same where those in use are in order: each moves down to the one before it.
    fn close_gaps(&mut self) {
        let (mut last, mut kept) = (0, 0);
        for cell in self.cells[..self.occupied].iter_mut().filter(|cell| cell.extra != 0) {
            if cell.extra != last {
                last = cell.extra;
                self.extras.swap(kept, last as usize - 1);
                kept += 1;
            }
            cell.extra = kept as u16;
        }
        self.extras.truncate(kept);
    }

    /// Blanks wide characters and blocks that straddle either edge of a range. All of them
    /// goes, since a caller may be about to move the one inside.
    #[inline]
    pub(crate) fn split_wide(&mut self, start: usize, end: usize) {
        for edge in [start, end] {
            if edge > 0 && self.cells.get(edge).is_some_and(|c| c.flags.has(Flags::SPACER)) {
                self.split_at(edge);
            }
        }
    }

    #[cold]
    fn split_at(&mut self, edge: usize) {
        let piece = self.piece(edge);
        if piece.start < edge {
            self.blank(piece);
        }
    }

    fn blank(&mut self, columns: std::ops::Range<usize>) {
        for cell in &mut self.cells[columns] {
            *cell = Cell { bg: cell.bg, ..Cell::default() };
        }
    }

    pub(crate) fn fill(&mut self, start: usize, end: usize, cell: Cell) {
        let end = end.min(self.cells.len());
        if start < end {
            self.split_wide(start, end);
            self.cells[start..end].fill(cell);
            // Plain text of which a piece was erased is plain text still.
            if !cell.is_blank() {
                self.holds = Holds::Anything;
                self.occupy(end);
            } else if end >= self.occupied {
                self.occupied = self.occupied.min(start);
                if self.occupied == 0 && !self.extras.is_empty() {
                    self.extras = Vec::new();
                    self.no_blocks();
                }
            }
        }
    }

    /// Like `fill`, but leaves protected cells.
    pub(crate) fn fill_unprotected(&mut self, start: usize, end: usize, cell: Cell) {
        for column in start..end.min(self.cells.len()) {
            if !self.cells[column].flags.has(Flags::PROTECTED) {
                self.fill(column, column + 1, cell);
            }
        }
    }

    /// Moves cells right from `start`, dropping what passes `end`.
    pub(crate) fn insert(&mut self, start: usize, end: usize, count: usize, blank: Cell) {
        let count = count.min(end - start);
        self.occupy(end);
        self.end_line();
        self.split_wide(start, end);
        self.split_wide(end - count, end - count);
        self.cells.copy_within(start..end - count, start + count);
        self.cells[start..start + count].fill(blank);
    }

    /// Removes cells at `start`, pulling the rest left and blanking up to `end`.
    pub(crate) fn delete(&mut self, start: usize, end: usize, count: usize, blank: Cell) {
        let count = count.min(end - start);
        self.occupy(end);
        self.end_line();
        self.split_wide(start, end);
        self.split_wide(start + count, start + count);
        self.cells.copy_within(start + count..end, start);
        self.cells[end - count..end].fill(blank);
    }

    /// Copies columns from another row, with their extras. A part of a wide character
    /// or a block at either edge becomes blank.
    pub(crate) fn copy_from(&mut self, source: &Row, from: std::ops::Range<usize>, to: usize) {
        self.holds = Holds::Anything;
        if source.is_tall() {
            self.tall = source.tall;
        }
        // What lies past the content of both is blank in both.
        let filled = to + source.occupied.clamp(from.start, from.end) - from.start;
        if filled < self.occupied {
            self.cells[filled..self.occupied.min(to + from.len())].fill(Cell::default());
        }
        self.occupy(filled);
        let cells = &source.cells[from.start..from.start + filled - to];
        if source.extras.is_empty() {
            let copied = &mut self.cells[to..filled];
            copied.copy_from_slice(cells);
            copied.iter_mut().for_each(|cell| cell.flags = cell.flags.without(Flags::WRAP_SPACER));
        } else {
            // Neighbours share what they have, so it is looked for once for all of them.
            let mut last = (0, 0);
            for (offset, cell) in cells.iter().enumerate() {
                if cell.extra != 0 && cell.extra != last.0 {
                    last = (cell.extra, source.extra(from.start + offset).cloned().map_or(0, |e| self.intern(e)));
                }
                let extra = if cell.extra == 0 { 0 } else { last.1 };
                self.cells[to + offset] = Cell { flags: cell.flags.without(Flags::WRAP_SPACER), extra, ..*cell };
            }
            if self.stands_alone() && !self.is_tall() && cells.iter().any(|c| c.flags.has(Flags::SIZED)) {
                self.tall = Stature::Plain;
            }
        }
        if from.is_empty() {
            return;
        }
        let (first, last) = (source.piece(from.start), source.piece(from.end - 1));
        if first.start < from.start {
            self.blank(to..to + first.end.min(from.end) - from.start);
        }
        if last.end > from.end {
            self.blank(to + last.start.max(from.start) - from.start..to + from.len());
        }
    }

    /// The same columns of another row in place of its own, as if these were blank before.
    pub(crate) fn replace_from(&mut self, source: &Row, columns: std::ops::Range<usize>, blank: Cell) {
        // Letters of ASCII have no other half to be cut off at an edge, and nothing beside them
        // that has to come along. Between margins each line that scrolls goes this way.
        if self.holds == Holds::Ascii && source.holds == Holds::Ascii && !source.is_tall() {
            // What lies past the content of both is blank in both.
            let filled = source.occupied.clamp(columns.start, columns.end);
            if filled < self.occupied {
                self.cells[filled..self.occupied.min(columns.end)].fill(Cell::default());
            }
            self.cells[columns.start..filled].copy_from_slice(&source.cells[columns.start..filled]);
            self.occupy(filled);
            self.wrapped = false;
            return;
        }
        self.split_wide(columns.start, columns.end);
        // Then nothing is left that has any of them.
        if columns.start == 0 && columns.end >= self.occupied && blank.is_blank() && !self.extras.is_empty() {
            self.extras.clear();
            self.no_blocks();
        }
        self.end_line();
        self.copy_from(source, columns.clone(), columns.start);
    }

    pub fn resize(&mut self, columns: usize) {
        if columns != self.cells.len() {
            self.split_wide(0, columns);
            self.end_line();
        }
        self.cells.resize(columns, Cell::default());
        self.occupied = self.occupied.min(columns);
    }

    /// The text of a column range, without trailing blanks unless the line goes
    /// on in the next row, and without what lies beyond the end of large letters.
    pub fn text(&self, range: std::ops::Range<usize>) -> String {
        let mut out = String::new();
        let end = if self.wrapped { self.len() } else { self.used().min(self.size().columns(self.len())) };
        for column in range.start..range.end.min(end) {
            let cell = &self.cells[column];
            if cell.flags.has(Flags::SPACER) || cell.flags.has(Flags::WRAP_SPACER) {
                continue;
            }
            match self.extra(column).and_then(|e| e.cluster.as_deref()) {
                Some(cluster) => out.push_str(cluster),
                None => out.push(cell.ch),
            }
        }
        if !self.wrapped {
            out.truncate(out.trim_end_matches(' ').len());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(text: &str) -> Row {
        let mut row = Row::new(8, Cell::default());
        for (i, c) in text.chars().enumerate() {
            row.write(i, c, false, &Pen::default());
        }
        row
    }

    #[test]
    fn pairs_of_colours_are_bounded_and_one_is_left_when_they_run_out() {
        let pair = |i: u32| (Color::rgb(1, 1, 1), Color::rgb((i >> 16) as u8, (i >> 8) as u8, i as u8));
        let first = Color::either(pair(9).0, pair(9).1);
        assert_eq!(first, Color::either(pair(9).0, pair(9).1), "it is made once");
        let single = (0..60_000).filter(|&i| Color::either(pair(i).0, pair(i).1) == pair(i).1).count();
        assert!(single >= 60_000 - PAIRS.len());
        assert_eq!(first.kind(), ColorKind::Either { light: pair(9).0, dark: pair(9).1 });
        // A lock takes 4 bytes more on a Mac.
        assert_eq!(size_of_val(&PAIRS), if cfg!(target_os = "macos") { 64 << 10 } else { 48 << 10 });
    }

    #[test]
    fn overwriting_half_a_wide_character_blanks_the_other_half() {
        for column in [2, 3] {
            let mut r = row("ab");
            r.write(2, '\u{4e2d}', true, &Pen::default());
            r.write(column, 'x', false, &Pen::default());
            let expected = if column == 2 { "abx" } else { "ab x" };
            assert_eq!(r.text(0..8), expected);
            assert!(r.cells().iter().all(|c| !c.flags.has(Flags::WIDE) && !c.flags.has(Flags::SPACER)));
        }
    }

    /// All orders of pieces of every length, with room for some of it and for all: what is written,
    /// and what is only counted, is what reading one character after the other says.
    #[test]
    fn a_run_is_what_its_characters_are_one_by_one() {
        let pieces: [&[u8]; 14] = [
            b"a", b"seven..", b"eight...", &[b'x'; LONG], "\u{fc}".as_bytes(), "\u{436}".as_bytes(), "\u{6f22}".as_bytes(), "\u{304b}".as_bytes(), "\u{20000}".as_bytes(),
            "\u{301}".as_bytes(), "\u{1f468}".as_bytes(), b"\xe0\x81\x81", b"\xed\xa0\x80", b"\xe6\xbc",
        ];
        for order in 0..14 * 14 * 14 {
            let text = [order / 14 / 14, order / 14 % 14, order % 14].map(|piece| pieces[piece]).concat();
            for most in [0, 1, 2, 3, 8, 9, 40, 80] {
                let (mut at, mut known) = (0, Vec::new());
                while let Some((ch, length)) = first_character(&text[at..]) {
                    let columns = alone::<false>(ch);
                    let many = ch.is_ascii() && text[at..].iter().take(LONG).filter(|b| b.is_ascii()).count() == LONG;
                    if columns == 0 || known.len() + columns > most || many {
                        break;
                    }
                    known.push((ch, if columns == 2 { Flags::WIDE } else { Flags(0) }));
                    known.extend((columns == 2).then_some((' ', Flags::SPACER)));
                    at += length;
                }
                let (mut left, mut row) = (most, Row::new(most, Cell::default()));
                assert_eq!((run_of::<false>(&text, &mut left), most - left), (at, known.len()), "{text:x?} in {most}");
                let run = row.write_alone::<false>(0..most, &text, &Pen::default());
                assert_eq!((run.bytes, run.columns), (at, known.len()), "{text:x?} in {most}");
                assert!(row.cells[..run.columns].iter().map(|c| (c.ch, c.flags)).eq(known.iter().copied()), "{text:x?} in {most}");
                let last = known.iter().rfind(|(_, flags)| *flags != Flags::SPACER).map_or(' ', |(ch, _)| *ch);
                assert_eq!(run.last, last, "{text:x?} in {most}");
            }
        }
    }

    /// The same is done to rows of which it is known what they hold, and to others of which it
    /// never is.
    #[test]
    fn rows_known_to_be_ascii_take_the_columns_of_others_as_any_do() {
        const COLUMNS: usize = 12;
        let mut seed = 0x2545_f491_u32;
        let mut below = |most: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize % most
        };
        let (blank, bold) = (Cell::default(), Pen { flags: Flags::BOLD, ..Pen::default() });
        let mut known: [Row; 3] = std::array::from_fn(|_| Row::new(COLUMNS, blank));
        let (mut unknown, mut short) = (known.clone(), 0);
        for round in 0..100_000 {
            let (at, other, does) = (below(3), below(3), below(32));
            let start = below(COLUMNS);
            let end = start + 1 + below(COLUMNS - start);
            let from = [known[other].clone(), unknown[other].clone()];
            short += (does < 10 && known[at].holds == Holds::Ascii && from[0].holds == Holds::Ascii) as usize;
            unknown[at].holds = Holds::Anything;
            for (row, from) in [&mut known[at], &mut unknown[at]].into_iter().zip(&from) {
                match does {
                    0..10 => row.replace_from(from, start..end, blank),
                    10..15 => row.write_ascii(start, &b"letters here"[..end - start], &Pen::default()),
                    15..19 => row.fill(start, end, blank),
                    19 => row.fill(start, end, Cell { bg: Color::rgb(1, 2, 3), ..blank }),
                    20 => row.write_ascii(start, &b"letters here"[..end - start], &bold),
                    21 => drop(row.write_alone::<false>(start..end, "\u{e9}\u{6f22}\u{e9}\u{6f22}".as_bytes(), &Pen::default())),
                    22..24 => row.wrapped = true,
                    // Often, or soon all rows would have something of the three before.
                    _ => row.clear(blank),
                }
            }
            unknown[at].holds = Holds::Anything;
            let (one, two) = (&known[at], &unknown[at]);
            assert!(one.cells == two.cells && one.wrapped == two.wrapped && one.extras == two.extras, "round {round}: {one:?} and {two:?}");
            assert!(one.cells[one.occupied..].iter().all(Cell::is_blank), "round {round}: {one:?}");
            assert!(one.holds != Holds::Ascii || one.cells.iter().all(|c| c.ch.is_ascii() && Cell { ch: ' ', ..*c } == blank), "round {round}: {one:?}");
        }
        assert!(short > 5_000, "only {short} rounds had two such rows");
        let mut row = Row::new(COLUMNS, blank);
        row.write_ascii(0, b"letters here", &Pen::default());
        row.fill(3, 5, blank);
        assert_eq!(row.holds, Holds::Ascii, "a piece that was erased leaves the rest what it was");
    }

    #[test]
    fn insert_and_delete_stay_inside_their_range() {
        let mut r = row("abcdefgh");
        r.insert(1, 5, 2, Cell::default());
        assert_eq!(r.text(0..8), "a  bcfgh");
        r.delete(1, 5, 2, Cell::default());
        assert_eq!(r.text(0..8), "abc  fgh");
    }

    #[test]
    fn extras_are_shared_compacted_and_copied() {
        let link = Arc::new(Hyperlink { id: String::new(), uri: "https://example.com".into() });
        let pen = Pen { link: Some(link.clone()), ..Pen::default() };
        let mut r = Row::new(8, Cell::default());
        for column in 0..8 {
            r.write(column, 'x', false, &pen);
        }
        assert_eq!(r.extras.len(), 1);
        for _ in 0..100 {
            r.write(0, 'e', false, &Pen::default());
            r.combine(0, '\u{301}');
        }
        assert!(r.extras.len() <= 33);
        assert_eq!(r.extra(7).unwrap().link.as_ref(), Some(&link));
        let mut other = Row::new(4, Cell::default());
        other.copy_from(&r, 0..2, 1);
        assert_eq!(other.text(0..4), " e\u{301}x");
        assert!(other.extra(2).unwrap().link.is_some());
    }

    #[test]
    fn underline_styles_round_trip() {
        let mut f = Flags::BOLD;
        for u in [Underline::Curly, Underline::Dashed, Underline::None] {
            f.set_underline(u);
            assert_eq!(f.underline(), u);
            assert!(f.has(Flags::BOLD));
        }
    }
}
