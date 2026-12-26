//! One row as quads, with what lies over it: marks, labels, cursors and text being composed.

use crate::loaded;
use crate::paint::{Above, Colors, Paint};
use crate::quad::{Quad, Rect, opaque};
use crate::rare;
use crate::sprite::{self, Pattern};
use crate::text::{Cells, Run, Text};
use ori_font::{Style, joins};
use ori_vt::bidi::{self, Order, Path};
use ori_vt::cell::{Cell, Color, Flags, Frame, LineSize, Pen, Rare, Row, Underline};
use ori_vt::palette::Rgb;
use ori_vt::terminal::ExtraTint;
use std::ops::Range;
use unicode_width::UnicodeWidthChar;

/// A stretch of one line shown in another way: a selection, a search hit, a link. With none
/// of the three, its text and its ground change places.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub line: u64,
    pub columns: Range<usize>,
    pub text: Option<Rgb>,
    pub back: Option<Rgb>,
    /// In place of the line that the text has under it.
    pub under: Option<Underline>,
}

/// Letters shown in place of the text from a cell on.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub line: u64,
    pub column: usize,
    pub text: String,
    pub ink: Rgb,
    pub back: Rgb,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorLook {
    Block,
    /// An outline, for a pane without focus.
    Hollow,
    Underline,
    Bar,
}

/// The cursor by its place in the terminal, and not in the view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cursor {
    pub line: u64,
    pub column: usize,
    pub look: CursorLook,
}

/// What lies over one line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Over {
    pub marks: Vec<Mark>,
    pub labels: Vec<Label>,
    pub cursor: Option<Cursor>,
    /// Others, by their columns, and the colours of the letters under them and their own.
    pub extras: Vec<(usize, CursorLook)>,
    pub tints: (ExtraTint, ExtraTint),
    /// How thick a bar or a line under the cell is; 0 goes by the size of the text.
    pub thick: i32,
    pub preedit: String,
    /// The line blinks and is in its hidden phase.
    pub hidden: bool,
}

/// Storage reused from line to line.
#[derive(Default)]
pub struct Scratch {
    paints: Vec<Paint>,
    text: String,
    starts: Vec<(u32, u16)>,
}

/// Makes the quads of a row: what is behind the text of all rows, and the rest.
/// `order` says where its cells are shown, unless that is where they are stored. What lies over
/// them goes by where they are stored.
///
/// Of a row with large letters, `columns` and `cells` are those it shows.
pub fn build((row, order): (&Row, Option<&Order>), over: &Over, columns: usize, (colors, cells): (&Colors, &Cells), text: &mut Text, scratch: &mut Scratch, [back, front]: [&mut Vec<Quad>; 2]) {
    let size = row.size();
    let composed = over.cursor.filter(|_| !over.preedit.is_empty()).map(|c| compose(row, columns, c.column, &over.preedit));
    let row = composed.as_ref().unwrap_or(row);
    let anew = composed.as_ref().and_then(|row| Order::of(std::slice::from_ref(row), 0, columns, Path::default()));
    let order = if composed.is_some() { anew.as_ref() } else { order };
    let Scratch { paints, text: letters, starts } = scratch;
    back.clear();
    front.clear();
    paint(paints, row, columns, colors, &over.marks);
    let arranged = order.map(|order| {
        let stored = paints.clone();
        paints.iter_mut().enumerate().for_each(|(at, paint)| *paint = stored[order.stored(at)]);
        row.arranged(order)
    });
    let row = arranged.as_ref().unwrap_or(row);
    let place = |column: usize| order.map_or(column, |o| o.shown(column));
    let labels: Vec<_> = over.labels.iter().map(|l| Label { column: place(l.column), ..l.clone() }).collect();
    let labelled = (!labels.is_empty()).then(|| labelled(row, columns, &labels));
    let row = labelled.as_ref().unwrap_or(row);
    let span = |column: usize| {
        let column = place(column);
        // On any part of a wide character, a cursor covers all of it.
        let piece = row.piece(column);
        piece.start..piece.end.min(columns)
    };
    let cursor = over.cursor.filter(|c| c.column < columns).map(|c| (span(c.column), c.look));
    // The program's own cursor goes over one that stands in the same place.
    let extras = over.extras.iter().filter(|e| e.0 < columns).map(|e| (span(e.0), e.1)).filter(|e| cursor.as_ref().is_none_or(|c| c.0 != e.0));
    let mut extras: Vec<_> = extras.map(|(span, look)| (span, look, colors.cursor)).collect();
    extras.dedup_by(|a, b| a.0 == b.0);
    for label in &labels {
        let end = (label.column + label.text.chars().count()).min(columns);
        paints[label.column.min(end)..end].fill(Paint { text: label.ink, back: label.back, under: None, over: Above::Mark });
    }
    for (span, look, color) in &mut extras {
        let cell = paints[span.start];
        let (text, back) = colors.extra(over.tints, cell);
        *color = back;
        if *look == CursorLook::Block {
            paints[span.clone()].fill(Paint { text, back, under: None, over: Above::Cursor });
        }
    }
    if let Some((span, CursorLook::Block)) = &cursor {
        let (text, back) = colors.under_cursor(paints[span.start]);
        paints[span.clone()].fill(Paint { text, back, under: None, over: Above::Cursor });
    }
    // A block has gone into the colours of its cell by now, and needs none.
    let cursor = cursor.map(|(span, look)| {
        let color = if look == CursorLook::Block { colors.cursor } else { colors.under_cursor(paints[span.start]).1 };
        (span, look, color)
    });
    // What lies over the row may reach beyond its text. In another order, blanks stand anywhere.
    let reached = over.marks.iter().map(|m| m.columns.end).chain(cursor.iter().map(|c| c.0.end)).chain(extras.iter().map(|e| e.0.end)).chain(labels.iter().map(|l| l.column + l.text.chars().count()));
    let end = if order.is_some() { columns } else { reached.fold(row.used(), usize::max).min(columns) };
    let row = Painter { row, order, paints, end, hidden: over.hidden, wide: size == LineSize::Wide, colors, cells };
    row.grounds(back);
    // A stroke through text lies over it, the others under it.
    let rare = row.lines(text, front);
    if rare || row.wide {
        row.letters::<true>(text, (letters, starts), front);
        if rare {
            row.loaded(text, front);
            row.around(text, front);
        }
    } else {
        row.letters::<false>(text, (letters, starts), front);
    }
    if row.row.has_blocks() {
        row.blocks(text, front);
    }
    row.strikes(front);
    let thick = cells.thin(over.thick);
    for (span, look, color) in extras.into_iter().chain(cursor) {
        let Some(bit) = row.row.bit(span.start) else {
            // Text goes in on the side that it comes from.
            let bar = if look == CursorLook::Bar && row.leftwards(span.start) {
                Rect { x: span.end as i32 * cells.width - thick.min(cells.width), width: thick.min(cells.width), ..row.bar(span, 0, cells.height) }
            } else {
                row.bar(span, 0, cells.height)
            };
            outline(look, bar, cells.light, thick, color, front);
            continue;
        };
        // Around all of its block, of which this row shows a part.
        let (first, own) = (front.len(), row.bar(span, 0, cells.height));
        let whole = Rect { y: -(bit.row as i32) * cells.height, height: bit.block.rows() as i32 * cells.height, ..own };
        outline(look, whole, cells.light, thick, color, front);
        cut(front, first, own);
    }
}

/// The row with letters written over its text.
fn labelled(row: &Row, columns: usize, labels: &[Label]) -> Row {
    let mut row = row.clone();
    row.resize(columns);
    let mut pen = Pen::default();
    pen.flags.set(Flags::BOLD, true);
    for label in labels {
        for (column, c) in (label.column..columns).zip(label.text.chars()) {
            row.write(column, c, false, &pen);
        }
    }
    row
}

/// The row with text still being composed written over it, underlined.
fn compose(row: &Row, columns: usize, start: usize, preedit: &str) -> Row {
    let mut row = row.clone();
    row.resize(columns);
    let mut pen = Pen::default();
    pen.flags.set_underline(Underline::Single);
    let mut column = start;
    for c in preedit.chars() {
        let width = c.width().unwrap_or(0);
        if width == 0 {
            row.combine(column.saturating_sub(1).max(start), c);
        } else if column + width <= columns {
            row.write(column, c, width == 2, &pen);
            column += width;
        }
    }
    row
}

/// The colours of every column, marks included.
fn paint(paints: &mut Vec<Paint>, row: &Row, columns: usize, colors: &Colors, marks: &[Mark]) {
    paints.clear();
    paints.resize(columns, colors.paint(&Cell::default()));
    paints.iter_mut().zip(&row.cells()[..row.used()]).for_each(|(paint, cell)| *paint = colors.paint(cell));
    for mark in marks {
        let swaps = mark.text.is_none() && mark.back.is_none() && mark.under.is_none();
        for paint in &mut paints[mark.columns.start.min(columns)..mark.columns.end.min(columns)] {
            if swaps {
                (paint.text, paint.back, paint.over) = (paint.back, paint.text, Above::Mark);
                continue;
            }
            *paint = Paint { text: mark.text.unwrap_or(paint.text), back: mark.back.unwrap_or(paint.back), under: mark.under.or(paint.under), over: if mark.back.is_some() { Above::Mark } else { paint.over } };
        }
    }
}

/// One row on its way to quads.
struct Painter<'a> {
    row: &'a Row,
    order: Option<&'a Order>,
    paints: &'a [Paint],
    /// From this column on there is only the ground of the terminal.
    end: usize,
    /// Blinking cells are in their hidden phase.
    hidden: bool,
    /// Its letters are twice as wide as they are by their height.
    wide: bool,
    colors: &'a Colors,
    cells: &'a Cells,
}

impl Painter<'_> {
    fn shows(&self, cell: &Cell) -> bool {
        !(cell.flags.has(Flags::HIDDEN) || self.hidden && cell.flags.has(Flags::BLINK))
    }

    /// Whether the text at a column on show runs from right to left.
    fn leftwards(&self, column: usize) -> bool {
        self.order.is_some_and(|o| o.is_leftwards(o.stored(column)))
    }

    fn spell(&self, column: usize, letters: &mut String) {
        match self.row.extra(column).and_then(|e| e.cluster.as_deref()) {
            Some(cluster) => letters.push_str(cluster),
            None => letters.push(self.row.cells()[column].ch),
        }
    }

    /// The black letter to show in place of that of a cell, if it asks for one and a font has it.
    fn black(&self, column: usize, text: &mut Text) -> Option<char> {
        self.row.extra(column).filter(|e| e.rare.font() == Some(Rare::BLACK_LETTER) && e.cluster.is_none())?;
        let cell = &self.row.cells()[column];
        let style = Style { bold: cell.flags.has(Flags::BOLD), italic: cell.flags.has(Flags::ITALIC) };
        rare::black(cell.ch, style.bold).filter(|c| text.has(*c, style))
    }

    /// The columns with something to show, with their cells, but for those of blocks.
    fn shown(&self) -> impl Iterator<Item = (usize, &Cell, Paint)> {
        let shown = |c: &Cell| !c.flags.has(Flags::SIZED) && self.shows(c);
        self.row.cells().iter().zip(&self.paints[..self.end]).enumerate().map(|(i, (c, p))| (i, c, *p)).filter(move |(_, c, _)| shown(c))
    }

    fn bar(&self, columns: Range<usize>, y: i32, height: i32) -> Rect {
        Rect { x: columns.start as i32 * self.cells.width, y, width: columns.len() as i32 * self.cells.width, height }
    }

    fn grounds(&self, out: &mut Vec<Quad>) {
        let mut start = 0;
        if self.colors.through.is_some() {
            // What marks something has to be seen, whatever is behind the window.
            for run in self.paints[..self.end].chunk_by(|a, b| a.back == b.back && (a.over == Above::Nothing) == (b.over == Above::Nothing)) {
                let (back, marked) = (run[0].back, run[0].over != Above::Nothing);
                if marked || back != self.colors.ground() {
                    let color = if marked { opaque(back) } else { self.colors.fill(back) };
                    out.push(Quad::solid(self.bar(start..start + run.len(), 0, self.cells.height), color));
                }
                start += run.len();
            }
            return;
        }
        for run in self.paints[..self.end].chunk_by(|a, b| a.back == b.back) {
            if run[0].back != self.colors.ground() {
                out.push(Quad::solid(self.bar(start..start + run.len(), 0, self.cells.height), self.colors.fill(run[0].back)));
            }
            start += run.len();
        }
    }

    /// Says whether any cell has a rare style or shows what a program loaded, as this looks
    /// at all of them.
    fn lines(&self, text: &mut Text, out: &mut Vec<Quad>) -> bool {
        let Cells { light, underline, under, .. } = *self.cells;
        let mut rare = false;
        for (column, cell, paint) in self.shown() {
            let mut line = |y, thick, color| join(out, Quad::solid(self.bar(column..column + 1, y, thick), opaque(color)));
            if cell.flags.has(Flags::OVERLINE) {
                line(0, light, paint.text);
            }
            let color = self.row.extra(column).map_or(Color::DEFAULT, |e| {
                // Without the cells of blocks, only what a program loaded is a cell's own.
                rare |= (e.rare != Rare::default()) | e.own.is_some();
                e.underline_color
            });
            let color = self.colors.resolve(color, paint.text);
            let color = if paint.under.is_some() { paint.text } else { color };
            let pattern = match paint.under.unwrap_or(cell.flags.underline()) {
                Underline::None => continue,
                Underline::Single => {
                    line(underline, under, color);
                    continue;
                }
                Underline::Double => {
                    let (tops, thick) = self.cells.double();
                    tops.into_iter().for_each(|y| line(y, thick, color));
                    continue;
                }
                Underline::Curly => Pattern::Curly,
                Underline::Dotted => Pattern::Dotted,
                Underline::Dashed => Pattern::Dashed,
            };
            text.underline(self.cells, pattern, column as u16, opaque(color), opaque(paint.back), out);
        }
        rare
    }

    /// What stands around letters of rare styles: frames, circles and the marks of ideograms.
    fn around(&self, text: &mut Text, out: &mut Vec<Quad>) {
        let mut boxes: Vec<(Range<usize>, Rgb)> = Vec::new();
        for (column, cell, paint) in self.shown().filter(|(_, c, _)| !c.flags.has(Flags::SPACER)) {
            let Some(rare) = self.row.extra(column).map(|e| e.rare) else { continue };
            let columns = column..column + 1 + cell.flags.has(Flags::WIDE) as usize;
            let ink = opaque(paint.text);
            if let Some(kind) = rare.ideogram() {
                let marks = rare::beside(kind, self.cells, self.bar(columns.clone(), 0, 0));
                marks.into_iter().flatten().for_each(|mark| join(out, Quad::solid(mark, ink)));
            }
            match rare.frame() {
                // One goes around all that stand together, in the colour of the first.
                Some(Frame::Box) => match boxes.last_mut().filter(|b| b.0.end == column) {
                    Some(last) => last.0.end = columns.end,
                    None => boxes.push((columns, paint.text)),
                },
                Some(Frame::Circle) if cell.ch != ' ' => text.ring(self.cells, columns, (ink, opaque(paint.back)), out),
                _ => {}
            }
        }
        for (columns, color) in boxes {
            outline(CursorLook::Hollow, self.bar(columns, 0, self.cells.height), self.cells.light, 0, color, out);
        }
    }

    /// The characters that a program loaded, each over its cell. One that is made for two has
    /// both if nothing stands in the next. Apart from the rest, which every row pays for.
    #[inline(never)]
    fn loaded(&self, text: &mut Text, out: &mut Vec<Quad>) {
        for (column, _, paint) in self.shown() {
            let Some(loaded) = self.row.loaded(column) else { continue };
            let next = self.row.cells().get(column + 1).filter(|_| column + 1 < self.paints.len());
            let both = loaded.wide && next.is_some_and(|c| c.ch == ' ' && !c.flags.has(Flags::SPACER) && !c.flags.has(Flags::SIZED));
            let area = self.bar(column..column + 1 + usize::from(both), 0, self.cells.height);
            let ink = loaded::is_inked(loaded).then_some(paint.text);
            let draw = || loaded::draw(loaded, (area.width as u32, area.height as u32), paint.text);
            text.loaded((loaded.id, ink), area, (opaque(paint.text), opaque(paint.back)), draw, out);
        }
    }

    /// This row's part of each block, with the lines that go with its text.
    fn blocks(&self, text: &mut Text, out: &mut Vec<Quad>) {
        let mut column = 0;
        while column < self.paints.len().min(self.row.len()) {
            let piece = self.row.piece(column);
            let (at, end) = (column, piece.end.min(self.paints.len()));
            column = end;
            let (cell, paint) = (&self.row.cells()[at], self.paints[at]);
            let Some(bit) = self.row.bit(at).filter(|_| self.shows(cell)) else { continue };
            let first = out.len();
            let (block, height) = (&*bit.block, self.cells.height);
            let (cells, (_, top)) = self.cells.of(block);
            let (ink, under) = (opaque(paint.text), opaque(paint.back));
            let all = |y: i32, height: i32, color| Quad::solid(Rect { x: 0, y: top + y, width: block.columns() as i32 * self.cells.width, height }, color);
            if cell.flags.has(Flags::OVERLINE) {
                out.push(all(0, cells.light, ink));
            }
            let color = self.row.extra(at).map_or(Color::DEFAULT, |e| e.underline_color);
            let color = if paint.under.is_some() { ink } else { opaque(self.colors.resolve(color, paint.text)) };
            let pattern = match paint.under.unwrap_or(cell.flags.underline()) {
                Underline::None => None,
                Underline::Single => {
                    out.push(all(cells.underline, cells.under, color));
                    None
                }
                Underline::Double => {
                    let (tops, thick) = cells.double();
                    out.extend(tops.map(|y| all(y, thick, color)));
                    None
                }
                Underline::Curly => Some(Pattern::Curly),
                Underline::Dotted => Some(Pattern::Dotted),
                Underline::Dashed => Some(Pattern::Dashed),
            };
            if let Some(pattern) = pattern {
                // As large as the letters are, and the same in every column of that size.
                let wide = Cells { width: self.cells.width * block.scale as i32, ..cells };
                (0..block.width as i32).for_each(|n| text.underline_at(&wide, pattern, (n * wide.width, top), (color, under), out));
            }
            let style = Style { bold: cell.flags.has(Flags::BOLD), italic: cell.flags.has(Flags::ITALIC) };
            text.block(self.cells, block, style, (ink, under), out);
            if cell.flags.has(Flags::STRIKE) {
                out.push(all(cells.strike, cells.light, ink));
            }
            for quad in &mut out[first..] {
                quad.x += ((at as i32 - bit.column as i32) * self.cells.width) as i16;
                quad.y -= (bit.row as i32 * height) as i16;
            }
            // Its rows show nothing of each other, but letters may reach out of it as others do.
            let own = self.bar(at..end, 0, height);
            let (over, below) = (if bit.row == 0 { height } else { 0 }, if bit.row as usize + 1 == block.rows() { height } else { 0 });
            cut(out, first, Rect { y: -over, height: height + over + below, ..own });
        }
    }

    fn strikes(&self, out: &mut Vec<Quad>) {
        for (column, _, paint) in self.shown().filter(|(_, c, _)| c.flags.has(Flags::STRIKE)) {
            join(out, Quad::solid(self.bar(column..column + 1, self.cells.strike, self.cells.light), opaque(paint.text)));
        }
    }

    /// Text goes to the shaper in runs of one style and colour without blanks.
    /// Runs also end at a block cursor, since a ligature must not hide which of
    /// its characters the cursor is on.
    /// Made twice, as pictures of cells in a colour each ask thousands of times whether one
    /// is `ODD`: in a rare style, loaded by a program, or in a wide line.
    fn letters<const ODD: bool>(&self, text: &mut Text, (letters, starts): (&mut String, &mut Vec<(u32, u16)>), out: &mut Vec<Quad>) {
        let under = |column: u16| opaque(self.paints[column as usize].back);
        let look = |cell: &Cell, paint: Paint, column| {
            let style = Style { bold: cell.flags.has(Flags::BOLD), italic: cell.flags.has(Flags::ITALIC) };
            let script = if ODD { self.row.extra(column).and_then(|e| e.rare.script()) } else { None };
            (style, paint.text, (paint.over == Above::Cursor).then_some(column), script)
        };
        let spell = |column, text: &mut Text, letters: &mut String| match ODD.then(|| self.black(column, text)).flatten() {
            Some(c) => letters.push(c),
            None => self.spell(column, letters),
        };
        // The sign that stands for a piece of a picture is no letter, and no font has it. Nor is
        // what a program loaded, whatever character it goes by.
        let is_none = |column, c: &Cell| matches!(c.ch, ' ' | '\0' | '\u{10eeee}') || c.flags.has(Flags::SPACER) || ODD && self.row.loaded(column).is_some();
        let mut cells = self.shown().filter(|(column, c, _)| !is_none(*column, c)).peekable();
        let mut joined = false;
        while let Some((column, cell, paint)) = cells.next() {
            if sprite::covers(cell.ch) {
                let turned = self.order.is_some_and(|o| o.mirrors(o.stored(column)));
                text.sprite(self.cells, if turned { bidi::mirrored(cell.ch) } else { cell.ch }, column as u16, opaque(paint.text), under(column as u16), out);
                continue;
            }
            if starts.is_empty() {
                joined = joins(cell.ch);
            }
            starts.push((letters.len() as u32, column as u16));
            let leftwards = self.leftwards(column);
            if !leftwards {
                spell(column, text, letters);
            }
            let end = column + 1 + cell.flags.has(Flags::WIDE) as usize;
            let current = look(cell, paint, column);
            // A word whose letters join is placed as a whole, by the widths of its font. Letters
            // beside it that do not join would leave their cells with it.
            let goes_on = |(c, cell, paint): &(usize, &Cell, Paint)| *c == end && !sprite::covers(cell.ch) && look(cell, *paint, *c) == current && self.leftwards(*c) == leftwards && joins(cell.ch) == joined;
            if !cells.peek().is_some_and(goes_on) {
                if leftwards {
                    // The shaper takes them as they are read.
                    starts.reverse();
                    for start in starts.iter_mut() {
                        start.0 = letters.len() as u32;
                        spell(start.1 as usize, text, letters);
                    }
                }
                let small = current.3.map(|script| rare::small(self.cells, script));
                let cells = small.as_ref().unwrap_or(self.cells);
                if joined {
                    let first = if leftwards { starts.last() } else { starts.first() }.map_or(column, |s| s.1 as usize);
                    let word = if ODD && self.wide { Text::wide_word } else { Text::word };
                    word(text, cells, (letters, current.0, leftwards), first..end, (opaque(current.1), under(first as u16)), out);
                } else {
                    let run = Run { text: letters, style: current.0, starts, end: end as u16, color: opaque(current.1), leftwards };
                    if ODD && self.wide { text.wide_run(cells, &run, under, out) } else { text.run(cells, &run, under, out) }
                }
                letters.clear();
                starts.clear();
            }
        }
    }
}

/// A cursor other than a block, which recolours its cell instead.
fn outline(look: CursorLook, cell: Rect, light: i32, thick: i32, color: Rgb, out: &mut Vec<Quad>) {
    let side = Rect { y: cell.y + light, width: light, height: cell.height - 2 * light, ..cell };
    let sides = [
        Rect { height: light, ..cell },
        Rect { y: cell.y + cell.height - light, height: light, ..cell },
        side,
        Rect { x: cell.x + cell.width - light, ..side },
    ];
    let (tall, wide) = (thick.min(cell.height), thick.min(cell.width));
    let (bottom, left) = ([Rect { y: cell.y + cell.height - tall, height: tall, ..cell }], [Rect { width: wide, ..cell }]);
    let rects: &[Rect] = match look {
        CursorLook::Block => &[],
        CursorLook::Hollow => &sides,
        CursorLook::Underline => &bottom,
        CursorLook::Bar => &left,
    };
    out.extend(rects.iter().map(|r| Quad::solid(*r, opaque(color))));
}

/// Leaves only what is inside `clip` of the quads from the first on.
fn cut(quads: &mut Vec<Quad>, first: usize, clip: Rect) {
    let mut kept = first;
    for index in first..quads.len() {
        if let Some(quad) = quads[index].placed(0, 0, clip) {
            quads[kept] = quad;
            kept += 1;
        }
    }
    quads.truncate(kept);
}

/// Leaves the half of a line that its row shows, where the letters are two rows high. What
/// reaches out of them above and below stays.
pub fn halve(quads: &mut Vec<Quad>, size: LineSize, height: i32) {
    /// Farther than anything on a screen is.
    const FAR: i32 = 1 << 14;
    let all = Rect { x: -FAR, y: -FAR, width: 2 * FAR, height: 2 * FAR };
    match size {
        LineSize::Ordinary | LineSize::Wide => {}
        LineSize::Upper => cut(quads, 0, Rect { height: FAR + height, ..all }),
        LineSize::Lower => {
            quads.iter_mut().for_each(|q| q.y -= height as i16);
            cut(quads, 0, Rect { y: 0, height: FAR, ..all });
        }
    }
}

/// Adds a bar, lengthening the one before it if they touch.
pub fn join(out: &mut Vec<Quad>, bar: Quad) {
    match out.last_mut() {
        Some(last) if last.x as i32 + last.width as i32 == bar.x as i32 && *last == (Quad { x: last.x, width: last.width, ..bar }) => last.width += bar.width,
        _ => out.push(bar),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::TextOptions;
    use ori_vt::palette::{Palette, Slot, Style, Tint};

    const FULL: usize = 6;

    /// The columns of the ground in their colours, and those of all else, of six cells: bold
    /// and underlined ones without a colour, a reversed one, a red one, a blank, and one on
    /// a green ground.
    fn shown(palette: &Palette, over: &Over) -> (Vec<[u8; 4]>, Vec<[u8; 4]>) {
        let mut text = Text::new(TextOptions::default(), 2048);
        let cells = text.cells(16.0, 1.0);
        let mut row = Row::new(FULL, Cell::default());
        let looks: [fn(&mut Pen); FULL] = [
            |p| p.flags.set(Flags::BOLD, true),
            |p| p.flags.set_underline(Underline::Single),
            |p| p.flags.set(Flags::REVERSE, true),
            |p| (p.fg, p.flags) = (Color::rgb(255, 0, 0), Flags::BOLD),
            |_| {},
            |p| p.bg = Color::rgb(0, 255, 0),
        ];
        for (column, look) in looks.into_iter().enumerate() {
            let mut pen = Pen::default();
            look(&mut pen);
            // Full blocks, whose colour is all there is of them.
            row.write(column, if column == 4 { ' ' } else { '█' }, false, &pen);
        }
        let colors = Colors::new(palette, false, false, 1.0);
        let (mut back, mut front) = (Vec::new(), Vec::new());
        build((&row, None), over, FULL, (&colors, &cells), &mut text, &mut Scratch::default(), [&mut back, &mut front]);
        let [r, g, b] = colors.ground();
        let at = |quads: &[Quad], column: usize| {
            let x = column as i32 * cells.width + cells.width / 2;
            quads.iter().rfind(|q| q.height as i32 == cells.height && (q.x as i32..q.x as i32 + q.width as i32).contains(&x)).map_or([r, g, b, 255], |q| q.color)
        };
        ((0..FULL).map(|c| at(&back, c)).collect(), (0..FULL).map(|c| at(&front, c)).collect())
    }

    const TEXT: [u8; 4] = [0xe6, 0xe6, 0xe6, 255];
    const GROUND: [u8; 4] = [0x12, 0x12, 0x16, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn a_style_gives_its_colour_to_text_without_one() {
        let mut p = Palette::default();
        p.set(Slot::Style(Style::Bold), [0, 0, 255]);
        let (back, text) = shown(&p, &Over::default());
        assert_eq!(text[..4], [BLUE, TEXT, GROUND, [255, 0, 0, 255]]);
        assert_eq!(back[2], TEXT);
        // The exchange gives way to the colour.
        p.set(Slot::Style(Style::Reverse), [0, 0, 255]);
        let (back, text) = shown(&p, &Over::default());
        assert_eq!((text[2], back[2]), (BLUE, GROUND));
        p.use_style(Style::Bold, false);
        assert_eq!(shown(&p, &Over::default()).1[0], TEXT);
    }

    #[test]
    fn a_ground_is_as_clear_as_its_colour_says() {
        let mut p = Palette::default();
        assert_eq!(shown(&p, &Over::default()).0[5], [0, 255, 0, 255]);
        p.set(Slot::Clear(3), Tint { rgb: [0, 255, 0], opacity: 51 });
        let (back, _) = shown(&p, &Over::default());
        assert_eq!((back[5], back[2]), ([0, 255, 0, 51], TEXT));
    }

    #[test]
    fn a_colour_of_two_goes_by_the_ground() {
        let two = Color::either(Color::rgb(1, 2, 3), Color::indexed(200));
        let mut p = Palette::default();
        let shows = |p: &Palette| Colors::new(p, false, false, 1.0).resolve(two, [0; 3]);
        assert_eq!(Some(shows(&p)), p.get(Slot::Indexed(200)));
        p.set(Slot::Background, [250; 3]);
        assert_eq!(shows(&p), [1, 2, 3]);
    }

    #[test]
    fn a_cursor_can_follow_its_cell_and_colour_its_letter() {
        let on = |column, look| Over { cursor: Some(Cursor { line: 0, column, look }), ..Over::default() };
        let mut p = Palette::default();
        p.set(Slot::Cursor, [0, 0, 255]);
        p.set(Slot::CursorText, [1, 2, 3]);
        let (back, text) = shown(&p, &on(3, CursorLook::Block));
        assert_eq!((back[3], text[3]), (BLUE, [1, 2, 3, 255]));
        p.reset(Slot::CursorText);
        p.follow(Slot::Cursor);
        let (back, text) = shown(&p, &on(3, CursorLook::Block));
        assert_eq!((back[3], text[3]), ([255, 0, 0, 255], GROUND));
        let (back, text) = shown(&p, &on(5, CursorLook::Block));
        assert_eq!((back[5], text[5]), (TEXT, [0, 255, 0, 255]));
    }

    #[test]
    fn a_mark_without_colours_exchanges_those_of_the_text() {
        let mark = Mark { line: 0, columns: 3..6, text: None, back: None, under: None };
        let (back, text) = shown(&Palette::default(), &Over { marks: vec![mark], ..Over::default() });
        assert_eq!((back[3], text[3]), ([255, 0, 0, 255], GROUND));
        assert_eq!((back[4], back[5], text[5]), (TEXT, TEXT, [0, 255, 0, 255]));
        assert_eq!(text[0], TEXT);
    }

    /// A bold blank at its end shows nothing, but makes a row be looked at to there.
    #[test]
    fn what_lies_beyond_the_text_shows_as_it_does_among_it() {
        const COLUMNS: usize = 20;
        let mut text = Text::new(TextOptions::default(), 2048);
        let cells = text.cells(16.0, 1.0);
        let mark = |columns, back, under| Mark { line: 0, columns, text: None, back, under };
        let on = |column, look| Some(Cursor { line: 0, column, look });
        let overs = [
            Over::default(),
            Over { marks: vec![mark(1..9, None, None), mark(12..COLUMNS + 5, Some([1, 2, 3]), None)], ..Over::default() },
            Over { marks: vec![mark(6..15, None, Some(Underline::Curly))], ..Over::default() },
            Over { cursor: on(9, CursorLook::Block), ..Over::default() },
            Over { cursor: on(COLUMNS - 1, CursorLook::Hollow), extras: vec![(7, CursorLook::Block), (11, CursorLook::Bar)], ..Over::default() },
            Over { labels: vec![Label { line: 0, column: 8, text: "ab ".into(), ink: [1; 3], back: [9; 3] }], ..Over::default() },
            Over { cursor: on(10, CursorLook::Bar), preedit: "xy".into(), ..Over::default() },
        ];
        for (reversed, through) in [(false, None), (true, None), (false, Some(90)), (true, Some(90))] {
            let mut colors = Colors::new(&Palette::default(), reversed, false, 1.0);
            colors.through = through;
            for letters in ["", "abc"] {
                let mut quads = |over: &Over, far: bool| {
                    let mut row = Row::new(COLUMNS, Cell::default());
                    letters.chars().enumerate().for_each(|(column, c)| row.write(column, c, false, &Pen::default()));
                    if far {
                        let mut bold = Pen::default();
                        bold.flags.set(Flags::BOLD, true);
                        row.write(COLUMNS - 1, ' ', false, &bold);
                    }
                    let (mut back, mut front) = (Vec::new(), Vec::new());
                    build((&row, None), over, COLUMNS, (&colors, &cells), &mut text, &mut Scratch::default(), [&mut back, &mut front]);
                    (back, front)
                };
                for over in &overs {
                    assert!(quads(over, false) == quads(over, true), "{letters:?} {reversed} {through:?} {over:?}");
                }
                let (back, front) = quads(&overs[0], false);
                assert_eq!((back.len(), front.is_empty()), (0, letters.is_empty()));
            }
        }
    }

    /// The quads of what stands over the ground.
    fn drawn(letters: &str) -> usize {
        let mut text = Text::new(TextOptions::default(), 2048);
        let cells = text.cells(16.0, 1.0);
        let mut row = Row::new(8, Cell::default());
        for (column, c) in letters.chars().filter(|c| c.width() == Some(1)).enumerate() {
            row.write(column, c, false, &Pen::default());
        }
        let marks = letters.chars().filter(|c| c.width() == Some(0));
        marks.for_each(|mark| row.combine(0, mark));
        let (mut back, mut front) = (Vec::new(), Vec::new());
        let colors = Colors::new(&Palette::default(), false, false, 1.0);
        build((&row, None), &Over::default(), 8, (&colors, &cells), &mut text, &mut Scratch::default(), [&mut back, &mut front]);
        assert!(back.is_empty());
        front.len()
    }

    #[test]
    fn a_sign_that_stands_for_a_picture_draws_no_letter() {
        assert_eq!(drawn("\u{10eeee}"), 0);
        assert_eq!(drawn("\u{10eeee}\u{305}\u{30d}"), 0, "with its row and column");
        assert_eq!(drawn("a\u{10eeee}b"), drawn("a b"));
        assert!(drawn("a") > 0);
    }

    #[test]
    fn a_cursor_is_as_thick_as_the_person_says() {
        let cell = Rect { x: 0, y: 0, width: 16, height: 20 };
        let size = |look, thick| {
            let mut quads = Vec::new();
            outline(look, cell, 1, thick, Rgb::default(), &mut quads);
            quads.iter().map(|q| (q.width, q.height)).collect::<Vec<_>>()
        };
        assert_eq!((size(CursorLook::Bar, 3), size(CursorLook::Underline, 3)), (vec![(3, 20)], vec![(16, 3)]));
        // Never more than the cell.
        assert_eq!((size(CursorLook::Bar, 90), size(CursorLook::Underline, 90)), (vec![(16, 20)], vec![(16, 20)]));
        // The outline is that of a cell, and stays thin.
        assert_eq!(size(CursorLook::Hollow, 3), size(CursorLook::Hollow, 2));
    }
}
