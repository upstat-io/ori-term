//! A terminal's rows as quads, rebuilt only where they changed.

use crate::folds::{Fold, Folds};
use crate::image::{self, Piece, Shown};
use crate::line::{self, Over, Scratch};
use crate::paint::Colors;
use crate::quad::{Quad, Rect, opaque};
use crate::rare;
use crate::text::{Cells, Text};
use ori_vt::Terminal;
use ori_vt::bidi::Order;
use ori_vt::block::Bit;
use ori_vt::cell::{Cell, Flags, LineSize, Pen, Row};
use ori_vt::grid::Grid;
use ori_vt::graphics::{Image, Placement};
use ori_vt::mode::Mode;
use ori_vt::terminal::ExtraShape;
use std::borrow::Cow;
use std::sync::Arc;

pub use crate::line::{Cursor, CursorLook, Label, Mark};

/// Which part of a terminal to show, and what lies over it.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    /// The stable number of the top line.
    pub first: u64,
    /// How much of it is out of view, from 0 to less than 1. Another line shows below then.
    pub part: f64,
    pub rows: usize,
    pub marks: &'a [Mark],
    /// Lines that are put away. The first is never one of those within a fold.
    pub folds: &'a Folds,
    pub labels: &'a [Label],
    pub cursor: Option<Cursor>,
    /// How the program's own cursor looks when it shows, for others that look the same.
    /// None while cursors blink out of sight.
    pub extra: Option<CursorLook>,
    /// Text still being composed by an input method, shown at the cursor.
    pub preedit: &'a str,
    /// Whether blinking text is in its visible phase.
    pub blink: bool,
    pub bold_is_bright: bool,
    /// The least contrast of text, from 1, which changes nothing, to 21.
    pub contrast: f64,
}

#[derive(Default)]
struct Line {
    number: u64,
    stamp: u64,
    row: Row,
    blinks: bool,
    /// It has letters that run from right to left.
    turns: bool,
    /// Where its cells are shown, if not where they are stored, and the stamps of all rows
    /// of its paragraph that this comes from.
    order: Option<Order>,
    ordered_from: Vec<u64>,
    /// It stands for a fold of so many lines.
    folded: u64,
    /// The lines on the edges of its cells, by column.
    edges: Vec<u8>,
    over: Over,
    stale: bool,
    /// Its cells leave nothing to be seen of the ground.
    covers: bool,
    /// Around all its quads.
    reach: Rect,
    back: Vec<Quad>,
    front: Vec<Quad>,
}

impl Line {
    /// Puts its cells in order, which goes by all of its paragraph.
    fn arrange(&mut self, grid: &Grid, columns: usize) {
        /// The most rows looked at on either side. A program may print without end.
        const FAR: u64 = 32;
        if !self.turns && !grid.is_directed() || self.folded > 0 {
            self.ordered_from.clear();
            self.stale |= self.order.take().is_some();
            return;
        }
        let own = self.number;
        let above = (1..=FAR).take_while(|n| own.checked_sub(*n).is_some_and(|n| grid.goes_on(n))).count() as u64;
        let below = (0..FAR).take_while(|n| grid.goes_on(own + n)).count() as u64;
        let numbers = own - above..own + below + 1;
        let from: Vec<u64> = numbers.clone().filter_map(|n| grid.stamp(n)).chain([columns as u64, above]).collect();
        if self.ordered_from == from {
            return;
        }
        self.ordered_from = from;
        let rows: Vec<_> = numbers.filter_map(|n| grid.line(n)).collect();
        let order = rows.get(above as usize).and_then(|_| Order::of(&rows, above as usize, columns, grid.path(own - above)));
        if self.order != order {
            self.order = order;
            self.stale = true;
        }
    }
}

/// Holds copies of the lines on show and the quads made from them. A line is told by its
/// number, so scrolling moves them without a rebuild. There is room for one more than
/// fit, which shows while the first is partly out of view.
#[derive(Default)]
pub struct Screen {
    /// From the top of the view down.
    lines: Vec<Line>,
    part: f64,
    /// Those that are put away among them.
    folds: Folds,
    columns: usize,
    colors: Option<Colors>,
    /// What those were made of: making them costs more than a line does.
    colored_from: (u64, bool, bool, f64),
    cells: Option<Cells>,
    generation: u64,
    scratch: Scratch,
    shown: Vec<Shown>,
    pieces: Vec<Piece>,
    /// Its place among those that draw with the text.
    user: Option<Arc<()>>,
    resting: bool,
    /// How thick a cursor is that is a bar or a line, in pixels; 0 goes by the text.
    pub thick: i32,
    /// How much a ground that a program colours covers, of 255, if not all.
    through: Option<u8>,
}

/// The whole pixels that a part of a line makes.
pub fn shift(part: f64, height: i32) -> i32 {
    ((part * height as f64).round() as i32).min(height - 1)
}

impl Screen {
    /// Copies what changed. Quick, so that the terminal is locked only briefly.
    /// Says whether there is anything new to draw.
    pub fn copy(&mut self, terminal: &Terminal, view: &View) -> bool {
        let grid = terminal.grid();
        let columns = grid.size().columns;
        let mut changed = self.part != view.part || self.folds != *view.folds;
        self.resting = false;
        self.part = view.part;
        if self.folds != *view.folds {
            self.folds = view.folds.clone();
        }
        let room = view.rows + 1;
        if self.lines.len() != room || self.columns != columns {
            self.lines.clear();
            self.lines.resize_with(room, Line::default);
            self.columns = columns;
            changed = true;
        }
        let from = (terminal.palette().stamp(), terminal.mode(Mode::ReverseScreen), view.bold_is_bright, view.contrast);
        if self.colors.is_none() || self.colored_from != from {
            self.colored_from = from;
            let mut colors = Colors::new(terminal.palette(), from.1, from.2, from.3);
            colors.through = self.through;
            if self.colors.as_ref() != Some(&colors) {
                self.colors = Some(colors);
                self.lines.iter_mut().for_each(|l| l.stale = true);
                changed = true;
            }
        }
        let on_show = room - (self.part == 0.0) as usize;
        let runs = view.folds.runs(view.first, room as u64);
        if self.lines[0].number != view.first || runs.len() > 1 {
            changed |= self.arrange(runs.iter().cloned().flatten().take(on_show));
        }
        let (extra, top) = (terminal.extra_cursors(), grid.number(0));
        // They come from several places, each in its own order. Those of one line stay as they
        // are, since a later one goes over those before.
        let mut all_marks = Cow::Borrowed(view.marks);
        if !all_marks.is_sorted_by_key(|m| m.line) {
            all_marks.to_mut().sort_by_key(|m| m.line);
        }
        // What the cursor is on, if that is more than one row high.
        let mut on = None;
        for (line, number) in self.lines.iter_mut().zip(runs.into_iter().flatten()).take(on_show) {
            let stamp = grid.stamp(number).unwrap_or_default();
            let fold = view.folds.at(number);
            let folded = fold.map_or(0, |f| f.lines.end - f.lines.start);
            if (line.number, line.stamp, line.folded) != (number, stamp, folded) {
                line.row = match fold {
                    Some(fold) => summary(fold, columns),
                    None => grid.line(number).map(Cow::into_owned).unwrap_or_default(),
                };
                let edges = if folded == 0 { terminal.edges(number) } else { &[] };
                if !(edges.is_empty() && line.edges.is_empty()) {
                    line.edges = edges[..edges.len().min(columns)].to_vec();
                }
                line.turns = line.row.turns();
                line.blinks = line.row.cells().iter().any(|c| c.flags.has(Flags::BLINK));
                (line.number, line.stamp, line.folded, line.stale) = (number, stamp, folded, true);
            }
            if line.turns || line.order.is_some() || grid.is_directed() {
                line.arrange(grid, line.row.size().columns(columns));
            }
            let extras: Vec<_> = match (view.extra, number.checked_sub(top)) {
                (Some(own), Some(row)) if folded == 0 => extra.on(row as usize).map(|(column, shape)| (column, look(shape, own))).collect(),
                _ => Vec::new(),
            };
            let tall = folded == 0 && line.row.is_tall();
            let mut cursor = view.cursor.filter(|c| c.line == number);
            if let Some(at) = view.cursor.filter(|_| tall && cursor.is_none()) {
                let on = on.get_or_insert_with(|| grid.line(at.line).and_then(|row| row.bit(at.column).cloned()));
                let other = |bit: &Bit| {
                    let here = line.row.bit(at.column)?;
                    let apart = number as i64 - at.line as i64;
                    (here.column == bit.column && here.row as i64 - bit.row as i64 == apart && here.block == bit.block).then_some(Cursor { line: number, ..at })
                };
                cursor = on.as_ref().and_then(other);
            }
            let mut marks = on_line(&all_marks, number).to_vec();
            if tall && !all_marks.is_empty() {
                below_marks(&line.row, number, &all_marks, &mut marks);
            }
            let over = Over {
                tints: if extras.is_empty() { Default::default() } else { (extra.text, extra.back) },
                extras,
                thick: self.thick,
                marks,
                labels: view.labels.iter().filter(|l| l.line == number).cloned().collect(),
                cursor,
                preedit: if view.cursor.is_some_and(|c| c.line == number) { view.preedit.into() } else { String::new() },
                hidden: line.blinks && !view.blink,
            };
            if line.over != over {
                line.over = over;
                line.stale = true;
            }
            changed |= line.stale;
        }
        let graphics = terminal.graphics();
        if !graphics.is_empty() || !self.shown.is_empty() {
            let seen = terminal.pictures(self.lines[0].number..self.lines[on_show - 1].number + 1);
            let shown = |(placement, i): (Placement, &Image)| Shown { placement, frame: i.frame().clone(), stride: i.width };
            let shown: Vec<_> = seen.into_iter().map(shown).collect();
            changed |= self.shown != shown;
            self.shown = shown;
        }
        changed
    }

    /// Puts the lines that are held where they are to show now. Says whether any moved.
    fn arrange(&mut self, numbers: impl Iterator<Item = u64>) -> bool {
        let mut moved = false;
        // In a flood all are newer than any that is held, and need no search.
        let newest = self.lines.iter().map(|l| l.number).max().unwrap_or(0);
        for (row, number) in numbers.enumerate() {
            if self.lines[row].number != number {
                moved = true;
                if number <= newest
                    && let Some(held) = self.lines.iter().position(|l| l.number == number)
                {
                    self.lines.swap(row, held);
                }
            }
        }
        moved
    }

    /// The lines on show, of which the first and the last may be cut.
    fn shown_lines(&self) -> &[Line] {
        &self.lines[..self.lines.len() - (self.part == 0.0) as usize]
    }

    /// Which column of its line is shown at one, in a row of the view as it was last copied.
    pub fn stored(&self, row: usize, column: usize) -> usize {
        self.lines.get(row).and_then(|l| l.order.as_ref()).map_or(column, |o| o.stored(column))
    }

    /// Whether the cell of a column of the line is part of text that runs from the right.
    pub fn runs_leftwards(&self, row: usize, column: usize) -> bool {
        self.lines.get(row).and_then(|l| l.order.as_ref()).is_some_and(|o| o.is_leftwards(column))
    }

    /// How many columns wide a letter of one is in a row of the view: 2 where they are large.
    pub fn breadth(&self, row: usize) -> usize {
        if self.lines.get(row).is_none_or(|l| l.row.size() == LineSize::Ordinary) { 1 } else { 2 }
    }

    /// The column of its line under a pixel of a row, and whether that lies in the right half of
    /// the cell. `width` is that of an ordinary cell.
    pub fn under(&self, row: usize, x: usize, width: usize) -> (usize, bool) {
        let last = self.lines.get(row).map_or(usize::MAX, |l| l.row.size().columns(self.columns) - 1);
        let width = width * self.breadth(row);
        let shown = x / width;
        if shown > last { (self.stored(row, last), true) } else { (self.stored(row, shown), x % width * 2 >= width) }
    }

    /// Whether it has anything to draw, be it only its ground.
    pub fn is_made(&self) -> bool {
        self.colors.is_some() && self.cells.is_some()
    }

    /// Gives back what was made for a view that nobody sees now. The next copy makes all of it
    /// anew, which takes as long as a page of new text.
    pub fn rest(&mut self) {
        *self = Self { thick: self.thick, through: self.through, user: self.user.take(), resting: self.resting || self.is_made(), ..Self::default() };
    }

    /// Has the grounds that programs colour cover only so much of 255 of what is behind the
    /// window, as the plain one does, or all of it.
    pub fn let_through(&mut self, through: Option<u8>) {
        if self.through != through {
            self.through = through;
            if let Some(colors) = &mut self.colors {
                colors.through = through;
                self.lines.iter_mut().for_each(|l| l.stale = true);
            }
        }
    }

    /// Whether it had a picture and gave it back. The next copy must not be put off then, or
    /// the place would be blank for as long.
    pub fn is_resting(&self) -> bool {
        self.resting
    }

    /// Whether any line on show blinks, and so needs frames of its own.
    pub fn blinks(&self) -> bool {
        !self.lines.is_empty() && self.shown_lines().iter().any(|l| l.blinks)
    }

    /// Makes quads for the lines that need them.
    pub fn build(&mut self, text: &mut Text, cells: &Cells) {
        let Some(colors) = &self.colors else { return };
        let all = self.cells != Some(*cells) || self.generation != text.generation();
        if !self.shown.is_empty() || !self.pieces.is_empty() {
            // The new ones are made first, so that what stays is not made again.
            let mut pieces = Vec::new();
            let lines = self.shown_lines();
            let lines = lines[0].number as i64..lines[lines.len() - 1].number as i64 + 1;
            for shown in &self.shown {
                image::pieces(shown, (cells.width, cells.height), self.columns, lines.clone(), text.pictures_mut(), &mut pieces);
            }
            self.pieces = pieces;
            text.pictures_mut().tidy();
        }
        self.cells = Some(*cells);
        self.user.get_or_insert_with(|| text.user());
        self.generation = text.generation();
        for line in self.lines.iter_mut().filter(|l| l.stale || all) {
            line.stale = false;
            let size = line.row.size();
            let (columns, own) = (size.columns(self.columns), cells.large(size));
            line::build((&line.row, line.order.as_ref()), &line.over, columns, (colors, &own), text, &mut self.scratch, [&mut line.back, &mut line.front]);
            if !line.edges.is_empty() {
                rare::rule(&line.edges[..line.edges.len().min(columns)], &own, opaque(colors.paint(&Cell::default()).text), &mut line.front);
            }
            if size != LineSize::Ordinary {
                [&mut line.back, &mut line.front].into_iter().for_each(|quads| line::halve(quads, size, cells.height));
            }
            // They stand side by side, each as high as the line.
            let covered: i32 = line.back.iter().filter(|q| q.is_opaque()).map(|q| q.width as i32).sum();
            line.covers = covered == self.columns as i32 * cells.width;
            line.reach = Rect::around_all(line.back.iter().chain(&line.front).map(Quad::rect));
        }
    }

    /// Adds everything inside `clip`, which is filled first where the cells do not cover it. `origin` is where
    /// the first line starts; `opacity` is that of the plain background.
    pub fn draw(&self, origin: (i32, i32), clip: Rect, opacity: u8, out: &mut Vec<Quad>) {
        self.draw_part(origin, (clip, clip), opacity, out);
    }

    /// The same where not all of the text has room: it is seen in `clip` only, and what else there
    /// is of `whole` is filled.
    pub fn draw_part(&self, origin: (i32, i32), (clip, whole): (Rect, Rect), opacity: u8, out: &mut Vec<Quad>) {
        let (Some(colors), Some(cells)) = (&self.colors, &self.cells) else { return };
        let [r, g, b] = colors.ground();
        let ground = [r, g, b, opacity];
        let hidden = shift(self.part, cells.height);
        // A cut line ends where lines begin and end, and not at the edge of the padding,
        // where it would vanish at once when all of it is out of view.
        let clip = if hidden > 0 {
            let (top, bottom) = (clip.y.max(origin.1), (clip.y + clip.height).min(origin.1 + (self.lines.len() as i32 - 1) * cells.height));
            Rect { y: top, height: (bottom - top).max(0), ..clip }
        } else {
            clip
        };
        let origin = (origin.0, origin.1 - hidden);
        if self.through.is_some() {
            self.around(origin, (clip, whole), cells, |r| out.push(Quad::solid(r, ground)));
        }
        // Pictures and videos made of cells cover it, and are what comes with the most frames.
        let mut holes = Vec::new();
        let mut row = 0;
        for lines in self.shown_lines().chunk_by(|a, b| a.covers == b.covers) {
            if lines[0].covers {
                let block = Rect { x: origin.0, y: origin.1 + row * cells.height, width: self.columns as i32 * cells.width, height: lines.len() as i32 * cells.height };
                holes.push(block.within(clip));
            }
            row += lines.len() as i32;
        }
        if self.through.is_none() {
            out.extend(whole.without(holes).into_iter().map(|r| Quad::solid(r, ground)));
        }
        let pictures = |layer: std::ops::Range<i64>, out: &mut Vec<Quad>| {
            let seen = self.pieces.iter().filter(|p| layer.contains(&(p.z as i64)));
            let first = self.lines[0].number;
            if self.folds.is_empty() {
                return out.extend(seen.filter_map(|p| p.quad(origin, first as i64, cells.height, clip)));
            }
            // Those of each run between folds stand together, and within its rows.
            let mut row = 0;
            for run in self.folds.runs(first, self.lines.len() as u64) {
                let (rows, top) = ((run.end - run.start) as i32, origin.1 + row * cells.height);
                // The row of a fold shows only its text.
                let own = rows - self.folds.at(run.end - 1).is_some() as i32;
                let (from, to) = (clip.y.max(top), (clip.y + clip.height).min(top + own * cells.height));
                let within = Rect { y: from, height: (to - from).max(0), ..clip };
                out.extend(seen.clone().filter_map(|p| p.quad((origin.0, top), run.start as i64, cells.height, within)));
                row += rows;
            }
        };
        let add = |part: fn(&Line) -> &[Quad], out: &mut Vec<Quad>| {
            for (row, line) in self.shown_lines().iter().enumerate() {
                let y = origin.1 + row as i32 * cells.height;
                let reach = Rect { x: line.reach.x + origin.0, y: line.reach.y + y, ..line.reach };
                // Nearly every line is seen whole, and is only moved.
                if reach.within(clip) == reach {
                    out.extend(part(line).iter().map(|q| q.moved(origin.0, y)));
                } else {
                    out.extend(part(line).iter().filter_map(|q| q.placed(origin.0, y, clip)));
                }
            }
        };
        // All backgrounds first: a tall glyph may reach into the next line.
        // Pictures go under these, under the text or over it, as they ask.
        const UNDER_ALL: i64 = i32::MIN as i64 / 2;
        pictures(i64::MIN..UNDER_ALL, out);
        add(|line| &line.back, out);
        pictures(UNDER_ALL..0, out);
        add(|line| &line.front, out);
        pictures(0..i64::MAX, out);
    }
}

impl Screen {
    /// Brings what was drawn of it closer to its ground, by a share of 255, or less where its plain
    /// text would get hard to read.
    pub fn fade(&self, share: u8, drawn: &mut [Quad]) {
        let Some(colors) = &self.colors else { return };
        let (ground, share) = (colors.ground(), colors.fading(share));
        drawn.iter_mut().for_each(|q| q.fade(ground, share));
    }

    /// The plain ground where no cell has one of its own. Two that let something through would
    /// let less through where they lie over each other, and mix their colours.
    fn around(&self, origin: (i32, i32), (clip, whole): (Rect, Rect), cells: &Cells, mut plain: impl FnMut(Rect)) {
        let lines = self.shown_lines();
        let text = Rect { x: origin.0, y: origin.1, width: self.columns as i32 * cells.width, height: lines.len() as i32 * cells.height };
        whole.without([text.within(clip)]).into_iter().for_each(&mut plain);
        let mut plain = |x: i32, y: i32, right: i32, bottom: i32| {
            let part = Rect { x, y, width: right - x, height: bottom - y }.within(clip);
            if part.width > 0 && part.height > 0 {
                plain(part);
            }
        };
        let (mut y, right) = (origin.1, text.x + text.width);
        // Lines with nothing but the plain ground make one piece.
        for same in lines.chunk_by(|a, b| a.back.is_empty() && b.back.is_empty()) {
            let bottom = y + same.len() as i32 * cells.height;
            let mut x = text.x;
            for own in same[0].back.iter().map(Quad::rect) {
                plain(x, y, text.x + own.x, bottom);
                x = text.x + own.x + own.width;
            }
            plain(x, y, right, bottom);
            y = bottom;
        }
    }
}

/// Those on one line, of marks in the order of their lines.
fn on_line(marks: &[Mark], line: u64) -> &[Mark] {
    let marks = &marks[marks.partition_point(|m| m.line < line)..];
    &marks[..marks.partition_point(|m| m.line == line)]
}

/// Marks on the first row of a block go over all of it.
fn below_marks(row: &Row, number: u64, marks: &[Mark], out: &mut Vec<Mark>) {
    let mut column = 0;
    while column < row.len() {
        let piece = row.piece(column);
        if let Some(above) = row.bit(column).filter(|b| b.row > 0).map(|b| number.wrapping_sub(b.row as u64)) {
            let there = on_line(marks, above).iter().filter(|m| m.columns.contains(&column));
            out.extend(there.map(|m| Mark { line: number, columns: piece.clone(), ..m.clone() }));
        }
        column = piece.end;
    }
}

/// The row that stands for a fold.
pub fn summary(fold: &Fold, columns: usize) -> Row {
    let (mut row, mut pen) = (Row::new(columns, Cell::default()), Pen::default());
    pen.flags.set(Flags::FAINT, true);
    for (column, c) in fold.text().chars().enumerate().take(columns) {
        row.write(column, c, false, &pen);
    }
    row
}

/// How one that the program shows beside its own looks. Without the keyboard all are hollow.
fn look(shape: ExtraShape, own: CursorLook) -> CursorLook {
    match shape {
        _ if own == CursorLook::Hollow => own,
        ExtraShape::Same => own,
        ExtraShape::Block => CursorLook::Block,
        ExtraShape::Bar => CursorLook::Bar,
        ExtraShape::Underline => CursorLook::Underline,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextOptions;
    use ori_vt::grid::Size;

    /// How much each pixel is covered by grounds, and by how many, with half of 255 as the
    /// opacity of the plain one and `through` as that of others.
    fn grounds(said: &str, marks: &[Mark], cursor: Option<Cursor>, part: f64, through: Option<u8>) -> (Vec<Quad>, Cells) {
        let mut terminal = Terminal::new(Size { rows: 4, columns: 8 }, 0);
        terminal.advance(said.as_bytes());
        let mut text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let mut screen = Screen::default();
        screen.let_through(through);
        screen.copy(&terminal, &View { first: 0, part, rows: 3, marks, folds: Folds::NONE, labels: &[], cursor, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 });
        screen.build(&mut text, &cells);
        let mut quads = Vec::new();
        screen.draw((5, 5), Rect { x: 0, y: 0, width: 8 * cells.width + 10, height: 3 * cells.height + 10 }, 128, &mut quads);
        quads.retain(|q| q.fill == crate::quad::Fill::Solid as u32);
        (quads, cells)
    }

    #[test]
    fn grounds_that_let_something_through_never_lie_over_each_other() {
        let said = "\x1b[41mab\x1b[mcd\x1b[42mef\x1b[m\r\n\r\n\x1b[7m        \x1b[m\r\n\x1b[44m x";
        for part in [0.0, 0.4] {
            let (quads, cells) = grounds(said, &[], None, part, Some(128));
            for (y, x) in (0..3 * cells.height + 10).flat_map(|y| (0..8 * cells.width + 10).map(move |x| (y, x))) {
                let on: Vec<_> = quads.iter().filter(|q| { let r = q.rect(); (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y) }).collect();
                assert_eq!(on.len(), 1, "at {x}, {y}, {part} of a line out of view");
                assert_eq!(on[0].color[3], 128);
            }
        }
    }

    /// The first rows of what a program says, as quads with all that draws them, and how large it is.
    fn drawn(said: &str, (rows, columns): (usize, usize), underline: f32, size: f32, contrast: f64) -> (Screen, Text, Vec<Quad>, Rect) {
        let mut terminal = Terminal::new(Size { rows, columns }, 0);
        terminal.advance(said.as_bytes());
        let mut text = Text::new(TextOptions { underline, ..TextOptions::default() }, 4096);
        let cells = text.cells(size, 1.0);
        let cursor = Some(Cursor { line: 0, column: columns - 1, look: CursorLook::Hollow });
        let mut screen = Screen::default();
        screen.copy(&terminal, &View { first: 0, part: 0.0, rows, marks: &[], folds: Folds::NONE, labels: &[], cursor, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast });
        screen.build(&mut text, &cells);
        let whole = Rect { x: 0, y: 0, width: columns as i32 * cells.width, height: rows as i32 * cells.height };
        let mut quads = Vec::new();
        screen.draw((0, 0), whole, 255, &mut quads);
        (screen, text, quads, whole)
    }

    fn pixels(text: &Text, quads: &[Quad], whole: Rect) -> crate::capture::Shot {
        crate::software::capture((whole.width as u32, whole.height as u32), text, quads)
    }

    #[test]
    fn a_part_leaves_nothing_of_the_text_around_it() {
        use crate::software::{Bands, Past};
        let said = "\x1b[44mabcdefghijkl\x1b[mmnop\r\n\x1b[7mABCDEFGHIJKLMNOP\x1b[m\r\n0123456789\x1b[41m012345\r\n█▓▒░█▓▒░█▓▒░█▓▒░\x1b[m\r\nqrstuvwxyz\r\nQRSTUVWXYZ\r\n!?!?!?\r\n========";
        for see_through in [None, Some(255)] {
            let (mut screen, text, _, all) = drawn(said, (8, 16), 1.0, 16.0, 1.0);
            screen.let_through(see_through);
            let (width, height) = (all.width / 16, all.height / 8);
            // Six columns and five rows, with a padding that is nearly a letter wide.
            let clip = Rect { x: width - 1, y: 7, width: 6 * width, height: 5 * height };
            let whole = Rect { x: 0, y: 0, width: clip.width + 2 * clip.x, height: clip.height + 2 * clip.y };
            let [r, g, b] = screen.colors.as_ref().unwrap().ground();
            let of = |x: i32, y: i32| {
                let mut quads = Vec::new();
                screen.draw_part((clip.x - x * width, clip.y - y * height), (clip, whole), 255, &mut quads);
                quads
            };
            let mut full = Vec::new();
            screen.draw((0, 0), all, 255, &mut full);
            let full = pixels(&text, &full, all);
            let size = (whole.width as u32, whole.height as u32);
            // The processor moves what it has where it can, and must not leave any of it behind.
            let (mut held, mut past) = (vec![0; (size.0 * size.1) as usize], Past::default());
            for (n, (x, y)) in [(0, 0), (3, 0), (10, 0), (10, 1), (4, 3), (4, 0), (0, 0)].into_iter().enumerate() {
                let quads = of(x, y);
                let shot = pixels(&text, &quads, whole);
                for (px, py) in (0..whole.width).flat_map(|px| (0..whole.height).map(move |py| (px, py))) {
                    let inside = (clip.x..clip.x + clip.width).contains(&px) && (clip.y..clip.y + clip.height).contains(&py);
                    let wanted = if inside { *full.at((px - clip.x + x * width) as u32, (py - clip.y + y * height) as u32).first_chunk::<3>().unwrap() } else { [r, g, b] };
                    assert_eq!(*shot.at(px as u32, py as u32).first_chunk::<3>().unwrap(), wanted, "{px}, {py} of {x}, {y}");
                }
                past.draw(&mut held, u8::from(n > 0), Bands::of(size, (clip.y, height), &quads, 0), &text, &quads);
                let mut fresh = vec![0; held.len()];
                crate::software::draw(&mut fresh, size, &text, &quads);
                assert!(held == fresh, "{x}, {y}");
            }
        }
    }

    #[test]
    fn thicker_lines_under_text_change_no_other_line() {
        // Large enough that two lines have the room to be thicker.
        let shows = |said: &str, underline: f32| {
            let (_, text, quads, whole) = drawn(said, (1, 16), underline, 24.0, 1.0);
            pixels(&text, &quads, whole).pixels
        };
        let others = "┌─┬╌╮ ⎯╱▔ \x1b[9mstr\x1b[m\x1b[53mo\x1b[m \x1b[51mbox";
        assert!(shows(others, 1.0) == shows(others, 4.0));
        for kind in ["4", "21", "4:3", "4:4", "4:5", "60", "61"] {
            let said = format!("\x1b[{kind}m agH");
            assert!(shows(&said, 1.0) != shows(&said, 4.0), "{kind}");
        }
    }

    #[test]
    fn a_faded_screen_looks_as_if_its_ground_lay_over_it() {
        for ground in ["", "\x1b]11;#f4f0e0\x07\x1b]10;#202020\x07"] {
            let said = format!("{ground}\x1b[31mred\x1b[m plain\r\n\x1b[44mon blue\x1b[7mturned\x1b[m\r\n█▓▒ 😀 \x1b[4:3mwavy");
            let (screen, text, plain, whole) = drawn(&said, (3, 14), 1.0, 16.0, 1.0);
            let (mut faded, mut covered) = (plain.clone(), plain.clone());
            screen.fade(100, &mut faded);
            let [r, g, b] = screen.colors.as_ref().unwrap().ground();
            covered.push(Quad::solid(whole, [r, g, b, 100]));
            let [plain, faded, covered] = [plain, faded, covered].map(|quads| pixels(&text, &quads, whole).pixels);
            assert!(faded != plain);
            // Each rounds in its own way, once for each layer.
            let apart = faded.iter().zip(&covered).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            assert!(apart <= 2, "differs by {apart}");
        }
    }

    #[test]
    fn a_faded_screen_can_still_be_read() {
        let left = |ink: &str, ground: &str, least: f64, share: u8| {
            let (screen, text, mut quads, whole) = drawn(&format!("\x1b]10;{ink}\x07\x1b]11;{ground}\x07█"), (1, 3), 1.0, 16.0, least);
            screen.fade(share, &mut quads);
            let shot = pixels(&text, &quads, whole);
            let at = |x: i32| *shot.at(x as u32, 4).first_chunk::<3>().unwrap();
            ori_vt::palette::contrast(at(whole.width / 6), at(whole.width / 2))
        };
        let (white, black) = ("#ffffff", "#000000");
        for (ink, ground) in [(white, black), (black, white), ("#839496", "#002b36"), ("#657b83", "#fdf6e3")] {
            assert!((3.0..3.1).contains(&left(ink, ground, 1.0, 255)), "{ink} on {ground}");
        }
        // Less than that is as asked for, and the least contrast that is set counts if it is more.
        assert!(left(white, black, 1.0, 50) > 10.0);
        assert!((7.0..7.2).contains(&left(white, black, 7.0, 255)));
        // What is hard to read already stays as it is.
        assert_eq!(left("#666666", "#444444", 1.0, 255), left("#666666", "#444444", 1.0, 0));
    }

    #[test]
    fn what_marks_something_lets_nothing_through() {
        let mark = Mark { line: 0, columns: 1..3, text: None, back: Some([9, 8, 7]), under: None };
        // Even in the colour of the ground beside it.
        let red = Mark { line: 1, back: Some(Colors::new(&ori_vt::palette::Palette::default(), false, false, 1.0).ground()), ..mark.clone() };
        let cursor = Cursor { line: 2, column: 0, look: CursorLook::Block };
        let (quads, cells) = grounds("\x1b[41mabcd\r\nabcd\r\nabcd", &[mark, red], Some(cursor), 0.0, Some(128));
        let solid: Vec<_> = quads.iter().filter(|q| q.is_opaque()).map(Quad::rect).collect();
        let cell = |row: i32, column: i32, columns: i32| Rect { x: 5 + column * cells.width, y: 5 + row * cells.height, width: columns * cells.width, height: cells.height };
        assert_eq!(solid, [cell(0, 1, 2), cell(1, 1, 2), cell(2, 0, 1)]);
    }

    #[test]
    fn grounds_of_programs_are_opaque_unless_said_and_change_back() {
        let said = "\x1b[41mab\x1b[m";
        let (quads, _) = grounds(said, &[], None, 0.0, None);
        assert_eq!(quads.iter().filter(|q| q.is_opaque()).count(), 1);
        let mut terminal = Terminal::new(Size { rows: 1, columns: 4 }, 0);
        terminal.advance(said.as_bytes());
        let mut text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let mut screen = Screen::default();
        screen.copy(&terminal, &View { first: 0, part: 0.0, rows: 1, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 });
        // Without another copy, as while a program holds back what it draws.
        for (through, alpha) in [(None, 255), (Some(40), 40), (None, 255)] {
            screen.let_through(through);
            screen.build(&mut text, &cells);
            assert_eq!(screen.lines[0].back[0].color[3], alpha);
        }
    }

    #[test]
    fn a_screen_that_rested_looks_the_same_afterwards() {
        let mut terminal = Terminal::new(Size { rows: 3, columns: 9 }, 0);
        terminal.advance(b"one\r\n\x1b[31mtwo\x1b[0m\r\n\x1b[5mthree");
        let mut text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let mut screen = Screen { thick: 3, ..Screen::default() };
        let mut look = |screen: &mut Screen| {
            let view = View { first: 0, part: 0.0, rows: 3, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
            let changed = screen.copy(&terminal, &view);
            screen.build(&mut text, &cells);
            let mut quads = Vec::new();
            screen.draw((0, 0), Rect { x: 0, y: 0, width: 200, height: 100 }, 255, &mut quads);
            (changed, quads)
        };
        let before = look(&mut screen);
        assert_eq!(look(&mut screen), (false, before.1.clone()));
        assert!(!screen.is_resting());
        screen.rest();
        screen.rest();
        assert!(screen.is_resting());
        assert_eq!((screen.lines.capacity(), screen.is_made(), screen.blinks(), screen.thick), (0, false, false, 3));
        assert_eq!(look(&mut screen), before);
        assert!(!screen.is_resting());
        // One that never had a picture has none to miss.
        let mut new = Screen::default();
        new.rest();
        assert!(!new.is_resting());
    }

    /// Which font is found hangs on the machine, and it may be none; the rest of the picture must
    /// not hang on it.
    #[test]
    fn letters_whose_font_is_found_later_change_nothing_but_their_cells() {
        let mut text = Text::new(TextOptions::default(), 4096);
        let (wake, woken) = std::sync::mpsc::channel();
        text.search_apart(ori_font::Apart { memory: None, wake: Arc::new(move || _ = wake.send(())) });
        let cells = text.cells(16.0, 1.0);
        let size = (12 * cells.width as u32, 2 * cells.height as u32);
        let picture = |text: &mut Text, line: &str| {
            let mut terminal = Terminal::new(Size { rows: 2, columns: 12 }, 0);
            terminal.advance(format!("{line}\r\nbelow").as_bytes());
            let mut screen = Screen::default();
            screen.copy(&terminal, &View { first: 0, part: 0.0, rows: 2, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 });
            screen.build(text, &cells);
            let mut quads = Vec::new();
            screen.draw((0, 0), Rect { x: 0, y: 0, width: size.0 as i32, height: size.1 as i32 }, 255, &mut quads);
            crate::software::capture(size, text, &quads).pixels
        };
        let early = picture(&mut text, "ab\u{6f22}cd \u{f120}ef");
        assert!(early == picture(&mut text, "ab  cd  ef"));
        while text.is_searching() {
            woken.recv().unwrap();
            text.arrived();
        }
        let late = picture(&mut text, "ab\u{6f22}cd \u{f120}ef");
        // It ends as if there had been no wait.
        assert!(late == picture(&mut Text::new(TextOptions::default(), 4096), "ab\u{6f22}cd \u{f120}ef"));
        let depth = early.len() / (size.0 * size.1) as usize;
        let mut inside = 0;
        for (at, (a, b)) in early.chunks(depth).zip(late.chunks(depth)).enumerate() {
            let (x, y) = (at as i32 % size.0 as i32, at as i32 / size.0 as i32);
            // The edge of a sign that fills its cell can lie on the pixel next to that.
            let near = [2..4, 7..8].iter().any(|c| (c.start * cells.width - 1..c.end * cells.width + 1).contains(&x));
            if y < cells.height && near {
                inside += (a != b) as usize;
            } else {
                assert!(a == b, "{x} {y}");
            }
        }
        assert!(inside > 0);
    }

    #[test]
    fn marks_reach_their_lines_in_whatever_order_the_lines_come() {
        let mut terminal = Terminal::new(Size { rows: 4, columns: 9 }, 0);
        terminal.advance(b"one\r\ntwo\r\n\x1b]66;s=2;ab\x07");
        let mark = |line, columns, shade| Mark { line, columns, text: None, back: Some([shade; 3]), under: None };
        // Two overlap, of which the later one is seen, and one is on a block two rows high.
        let (first, second, third, block) = (mark(0, 0..3, 1), mark(0, 1..2, 2), mark(1, 0..1, 3), mark(2, 0..2, 4));
        let made = |marks: &[Mark]| {
            let mut screen = Screen::default();
            screen.copy(&terminal, &View { first: 0, part: 0.0, rows: 4, marks, folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 });
            screen.lines.iter().take(4).map(|l| l.over.marks.clone()).collect::<Vec<_>>()
        };
        let ordered = made(&[first.clone(), second.clone(), third.clone(), block.clone()]);
        assert_eq!(ordered[..2], [vec![first.clone(), second.clone()], vec![third.clone()]]);
        assert!(!ordered[2].is_empty() && !ordered[3].is_empty());
        assert_eq!(made(&[block, first, third, second]), ordered);
    }

    #[test]
    fn one_that_is_not_made_says_so_and_paints_nothing() {
        let terminal = Terminal::new(Size { rows: 2, columns: 4 }, 0);
        let mut text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let clip = Rect { x: 0, y: 0, width: 300, height: 200 };
        let mut screen = Screen::default();
        screen.build(&mut text, &cells);
        let painted = |screen: &Screen| {
            let mut quads = Vec::new();
            screen.draw((4, 3), clip, 255, &mut quads);
            quads.first().map(Quad::rect)
        };
        assert_eq!((screen.is_made(), painted(&screen)), (false, None));
        screen.copy(&terminal, &View { first: 0, part: 0.0, rows: 2, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 });
        screen.build(&mut text, &cells);
        assert_eq!((screen.is_made(), painted(&screen)), (true, Some(clip)));
    }

    #[test]
    fn the_ground_is_painted_only_where_no_cell_covers_it() {
        let mut terminal = Terminal::new(Size { rows: 5, columns: 10 }, 0);
        // Covered in one colour, in two, but for one cell, not at all, and covered.
        let covered = "\x1b[41m          ";
        terminal.advance(format!("{covered}\r\n\x1b[42m    \x1b[43m      \r\n\x1b[41m         \x1b[m\r\n\r\n{covered}").as_bytes());
        let mut text = Text::new(TextOptions::default(), 4096);
        let cells = text.cells(16.0, 1.0);
        let view = |part| View { first: 0, part, rows: 5, marks: &[], folds: Folds::NONE, labels: &[], cursor: None, extra: None, preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 };
        let (width, height) = (cells.width, cells.height);
        let clip = Rect { x: 0, y: 0, width: 10 * width + 9, height: 5 * height + 7 };
        let inside = |r: &Rect, x: i32, y: i32| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        // Also with the first line cut in half.
        for part in [0.0, 0.5] {
            let mut screen = Screen::default();
            screen.copy(&terminal, &view(part));
            screen.build(&mut text, &cells);
            let mut quads = Vec::new();
            screen.draw((4, 3), clip, 255, &mut quads);
            let third = Rect { x: 4, y: 3 + 2 * height - shift(part, height), width: 9 * width, height };
            for (x, y) in (0..clip.width).flat_map(|x| (0..clip.height).map(move |y| (x, y))) {
                let painted = quads.iter().filter(|q| q.is_opaque() && inside(&q.rect(), x, y)).count();
                assert_eq!(painted, 1 + inside(&third, x, y) as usize, "{x} {y} of part {part}");
            }
        }
    }
}
