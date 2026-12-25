//! Cells and rows.
//!
//! A cell is 16 bytes. The rare attributes (combined characters, underline
//! colour, hyperlinks) live in a side table owned by the row, so they are freed
//! with the row and need no reference counting across the grid.

use crate::line::{Bit, Facts, Stature};
use crate::loaded::Loaded;
use crate::parser::first_character;
use crate::width::alone_beyond_ascii;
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
    fn is_plain(&self) -> bool {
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

/// Whether a character may run from right to left. Asked of nearly each that is not ASCII, so
/// only for the ranges.
pub(crate) fn may_turn(ch: char) -> bool {
    matches!(ch, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{1efff}')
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

enum Part<'a> {
    Letters(&'a [u8]),
    One(char, bool),
}

/// Tells of the characters at the start of a text that join nothing, those of ASCII together and
/// of all others whether they are wide, as long as there is room and up to many letters of ASCII.
#[inline(always)]
fn run_of<const WIDE: bool>(text: &[u8], room: usize, mut tell: impl FnMut(Part)) -> Run {
    let (mut rest, mut columns, mut last) = (text, 0, ' ');
    while let Some(&first) = rest.first() {
        if first < 0x80 {
            let count = rest.iter().take(LONG.min(room - columns)).take_while(|b| **b < 0x80).count();
            let (letters, more) = rest.split_at(count);
            let Some(&letter) = letters.last().filter(|_| count < LONG) else { break };
            tell(Part::Letters(letters));
            (rest, columns, last) = (more, columns + count, letter as char);
            continue;
        }
        let Some((ch, length)) = first_character(rest) else { break };
        let width = alone_beyond_ascii::<WIDE>(ch);
        if width == 0 || columns + width > room {
            break;
        }
        tell(Part::One(ch, width == 2));
        (rest, columns, last) = (&rest[length..], columns + width, ch);
    }
    Run { columns, bytes: text.len() - rest.len(), last }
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
    pub(crate) fn clear(&mut self, blank: Cell) {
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
    #[inline]
    pub(crate) fn write_alone<const WIDE: bool>(&mut self, columns: std::ops::Range<usize>, text: &[u8], pen: &Pen) -> Run {
        let start = columns.start;
        // Plain text where nothing stands yet, which is most, only needs its characters. For any
        // other the last column has to be known before anything is written, as half of a wide
        // character may be left over.
        let ready = self.is_ready(start, pen);
        let room = if ready { columns.len() } else { run_of::<WIDE>(text, columns.len(), |_| ()).columns };
        if ready {
            self.holds = self.holds.with_more();
        } else {
            let cell = self.prepare(start, start + room, ' ', pen);
            self.cells[start..start + room].fill(cell);
        }
        let mut cells = self.cells[start..start + room].iter_mut();
        let run = run_of::<WIDE>(text, room, |part| match part {
            Part::Letters(letters) => letters.iter().zip(cells.by_ref()).for_each(|(b, cell)| cell.ch = *b as char),
            Part::One(ch, wide) => {
                let Some(one) = cells.next() else { return };
                one.ch = ch;
                if wide && let Some(other) = cells.next() {
                    one.flags = one.flags.with(Flags::WIDE);
                    other.flags = other.flags.with(Flags::SPACER);
                }
            }
        });
        self.occupy(start + run.columns);
        self.wrapped &= start + run.columns < self.cells.len();
        run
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

    /// What a cell would hold with one more character, with room for just that.
    pub(crate) fn cluster_with(&self, column: usize, ch: char) -> String {
        let (mut one, first) = ([0; 4], self.cells[column].ch);
        let before = self.extra(column).and_then(|e| e.cluster.as_deref()).unwrap_or_else(|| first.encode_utf8(&mut one));
        let mut text = String::with_capacity(before.len() + ch.len_utf8());
        text.push_str(before);
        text.push(ch);
        text
    }

    /// Appends to the grapheme cluster in a cell.
    pub fn combine(&mut self, column: usize, ch: char) {
        self.set_cluster(column, self.cluster_with(column, ch));
    }

    /// Gives a cell the grapheme cluster that [`Self::cluster_with`] made of it.
    pub(crate) fn set_cluster(&mut self, column: usize, cluster: String) {
        /// Bounds what a stream of combining marks can store in one cell.
        const MAX_CLUSTER: usize = 128;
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
        self.holds = Holds::Anything;
        let end = end.min(self.cells.len());
        if start < end {
            self.split_wide(start, end);
            self.cells[start..end].fill(cell);
            if !cell.is_blank() {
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
        assert_eq!(size_of_val(&PAIRS), 48 << 10);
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
