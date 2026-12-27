//! Interface as data. A tree of [`View`]s says what there is; [`paint`] turns it
//! into quads and the areas that can be pointed at. A tree is made anew from the
//! state whenever something changed, so it never has to be kept in step.
//!
//! `I` names areas and means nothing here. Lengths are logical pixels.

#![forbid(unsafe_code)]

mod field;
mod list;
mod search;
mod signs;

pub use field::{Field, Move};
pub use list::List;
pub use search::{Fit, find};
pub use signs::Icon;

use ori_font::{Drawing, Font, Style as Face};
use ori_render::quad::{Quad, Rect, Rgba};
use ori_render::text::{Run, Text};
use std::borrow::Cow;
use std::ops::Range;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

/// How long a view is along the direction of its row or column. Across it, it
/// takes all there is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Length {
    /// As its content needs.
    #[default]
    Fit,
    Fixed(f64),
    /// A part of what the others leave.
    Share(f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Border {
    pub width: f64,
    pub color: Rgba,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Align {
    #[default]
    Start,
    Center,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    pub text: String,
    pub font: Font,
    pub size: f64,
    pub bold: bool,
    pub color: Rgba,
    pub align: Align,
    /// Whether the end is what counts, where there is not room for all.
    pub ends: bool,
    /// Characters in another colour, by their number, in order.
    pub marks: Option<(Vec<usize>, Rgba)>,
}

/// A [`Field`] with its looks. It shows the part around its cursor.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub field: Field,
    /// What an input method is still at.
    pub preedit: String,
    /// Shown while there is no text.
    pub hint: String,
    pub font: Font,
    pub size: f64,
    pub color: Rgba,
    pub muted: Rgba,
    pub selection: Rgba,
    pub cursor: Rgba,
}

/// A drawing of any shapes, `side` long and wide, in its own colours or all in one.
#[derive(Debug, Clone, PartialEq)]
pub struct Sketch {
    pub drawing: Arc<Drawing>,
    pub side: f64,
    pub tint: Option<Rgba>,
}

/// Colours to pick from. Each list runs evenly from its first colour to its last.
#[derive(Debug, Clone, PartialEq)]
pub struct Blend {
    pub across: Vec<Rgba>,
    /// Laid over the others, from the top.
    pub down: Vec<Rgba>,
    /// What is picked, as shares of the width and the height; without a height, all of it.
    pub hand: (f64, Option<f64>),
    pub frame: Rgba,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body<I> {
    Empty,
    Blend(Blend),
    /// One over the other in the middle of their room.
    Sketches(Vec<Sketch>),
    /// In the middle of its room, in a square of a side.
    Icon(Icon, f64, Rgba),
    /// One line, cut short with an ellipsis where room ends.
    Text(Label),
    /// The same as a terminal has it, each letter in a cell of whole pixels.
    Cells(Label),
    Line(Line),
    Row(Vec<View<I>>),
    Column(Vec<View<I>>),
    /// A view of any height, of which its room shows a part.
    Scroll(Box<Scroll<I>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scroll<I> {
    pub view: View<I>,
    /// How far down it is, which is corrected where it goes too far.
    pub offset: f64,
    /// What must be on show. It is not looked for in another scrolled view within this one.
    pub reveal: Option<I>,
    /// The colour of a strip at the right that says how much there is, and where in it one is.
    pub bar: Option<Rgba>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct View<I> {
    pub id: Option<I>,
    pub length: Length,
    pub fill: Option<Rgba>,
    /// Top, right, bottom and left, drawn inside the view. This and what follows
    /// in the same order.
    pub borders: [Option<Border>; 4],
    pub padding: [f64; 4],
    /// Between children.
    pub gap: f64,
    pub body: Body<I>,
}

impl<I> View<I> {
    fn new(body: Body<I>) -> Self {
        Self { id: None, length: Length::Fit, fill: None, borders: [None; 4], padding: [0.0; 4], gap: 0.0, body }
    }

    pub fn empty() -> Self {
        Self::new(Body::Empty)
    }

    pub fn row(children: Vec<Self>) -> Self {
        Self::new(Body::Row(children))
    }

    pub fn column(children: Vec<Self>) -> Self {
        Self::new(Body::Column(children))
    }

    pub fn scroll(view: Self, offset: f64, reveal: Option<I>) -> Self {
        Self::new(Body::Scroll(Box::new(Scroll { view, offset, reveal, bar: None })))
    }

    /// Shows how much more there is to scroll to, where that is anything.
    pub fn barred(mut self, color: Rgba) -> Self {
        if let Body::Scroll(scroll) = &mut self.body {
            scroll.bar = Some(color);
        }
        self
    }

    pub fn text(text: impl Into<String>, size: f64, color: Rgba) -> Self {
        Self::new(Body::Text(Label { text: text.into(), font: Font::Interface, size, bold: false, color, align: Align::Start, ends: false, marks: None }))
    }

    pub fn icon(icon: Icon, side: f64, color: Rgba) -> Self {
        Self::new(Body::Icon(icon, side, color))
    }

    pub fn sketches(sketches: Vec<Sketch>) -> Self {
        Self::new(Body::Sketches(sketches))
    }

    pub fn blend(blend: Blend) -> Self {
        Self::new(Body::Blend(blend))
    }

    pub fn line(line: Line) -> Self {
        Self::new(Body::Line(line))
    }

    pub fn marked(mut self, marks: Vec<usize>, color: Rgba) -> Self {
        if let Body::Text(label) = &mut self.body {
            label.marks = Some((marks, color));
        }
        self
    }

    /// Has a text in the terminal's font, as is right for keys, paths and code.
    pub fn fixed(mut self) -> Self {
        match &mut self.body {
            Body::Text(label) => label.font = Font::Mono,
            Body::Line(line) => line.font = Font::Mono,
            _ => {}
        }
        self
    }

    /// Has a text stand as a pane would have it.
    pub fn celled(mut self) -> Self {
        self.body = if let Body::Text(label) = self.body { Body::Cells(label) } else { self.body };
        self
    }

    pub fn bold(mut self) -> Self {
        if let Body::Text(label) | Body::Cells(label) = &mut self.body {
            label.bold = true;
        }
        self
    }

    /// Leaves out the beginning, and not the end, of a text that is too long.
    pub fn ending(mut self, ends: bool) -> Self {
        if let Body::Text(label) = &mut self.body {
            label.ends = ends;
        }
        self
    }

    pub fn centered(mut self) -> Self {
        if let Body::Text(label) = &mut self.body {
            label.align = Align::Center;
        }
        self
    }

    pub fn id(self, id: I) -> Self {
        Self { id: Some(id), ..self }
    }

    pub fn length(self, length: Length) -> Self {
        Self { length, ..self }
    }

    pub fn fill(self, color: Rgba) -> Self {
        Self { fill: Some(color), ..self }
    }

    pub fn borders(self, borders: [Option<Border>; 4]) -> Self {
        Self { borders, ..self }
    }

    pub fn padding(self, padding: [f64; 4]) -> Self {
        Self { padding, ..self }
    }

    pub fn gap(self, gap: f64) -> Self {
        Self { gap, ..self }
    }
}

/// What came of a tree.
#[derive(Debug, Clone)]
pub struct Painted<I> {
    pub quads: Vec<Quad>,
    /// Every named view, those on top last.
    pub areas: Vec<(I, Rect)>,
    /// The cursor of a line, for the list an input method shows.
    pub cursor: Option<Rect>,
    /// How far down each scrolled view is after all, in the order of the tree. One within another
    /// is left out.
    pub offsets: Vec<f64>,
}

impl<I> Default for Painted<I> {
    fn default() -> Self {
        Self { quads: Vec::new(), areas: Vec::new(), cursor: None, offsets: Vec::new() }
    }
}

pub fn contains(rect: Rect, x: i32, y: i32) -> bool {
    (rect.x..rect.x + rect.width).contains(&x) && (rect.y..rect.y + rect.height).contains(&y)
}

impl<I> Painted<I> {
    pub fn at(&self, x: i32, y: i32) -> Option<&I> {
        self.areas.iter().rev().find(|(_, r)| contains(*r, x, y)).map(|(id, _)| id)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Axis {
    Row,
    Column,
}

struct Painter<'a, I> {
    text: &'a mut Text,
    scale: f64,
    /// From where down to where anything is seen, if not everywhere.
    seen: Option<(i32, i32)>,
    out: &'a mut Painted<I>,
}

/// Adds a tree, laid out in `area`, to what is painted already. `scale` is the
/// screen's, and `under` the colour it lies on.
pub fn paint<I: Clone + PartialEq>(view: &View<I>, area: Rect, under: Rgba, scale: f64, text: &mut Text, out: &mut Painted<I>) {
    Painter { text, scale, seen: None, out }.view(view, area, under);
}

/// How wide a view would be if it could, in logical pixels.
pub fn width<I: Clone + PartialEq>(view: &View<I>, scale: f64, text: &mut Text) -> f64 {
    let mut painter = Painter { text, scale, seen: None, out: &mut Painted::default() };
    painter.length(view, Axis::Row).unwrap_or(0) as f64 / scale
}

/// How high a view would be if it could, in logical pixels.
pub fn height<I: Clone + PartialEq>(view: &View<I>, scale: f64, text: &mut Text) -> f64 {
    let mut painter = Painter { text, scale, seen: None, out: &mut Painted::default() };
    painter.length(view, Axis::Column).unwrap_or(0) as f64 / scale
}

impl<I: Clone + PartialEq> Painter<'_, I> {
    fn pixels(&self, length: f64) -> i32 {
        // A line that is there at all is seen.
        let pixels = (length * self.scale).round() as i32;
        if length > 0.0 { pixels.max(1) } else { pixels }
    }

    fn view(&mut self, view: &View<I>, area: Rect, under: Rgba) {
        if area.width <= 0 || area.height <= 0 {
            return;
        }
        // An input method is told of the cursor of a line wherever that is.
        if self.seen.is_some_and(|(top, bottom)| area.y + area.height <= top || area.y >= bottom) && !holds_line(view) {
            return;
        }
        if let Some(id) = &view.id {
            self.out.areas.push((id.clone(), area));
        }
        let under = view.fill.unwrap_or(under);
        if view.fill.is_some() {
            self.out.quads.push(Quad::solid(area, under));
        }
        for (side, border) in view.borders.iter().enumerate() {
            let Some(border) = border else { continue };
            let width = self.pixels(border.width);
            let (right, bottom) = (area.x + area.width - width, area.y + area.height - width);
            let line = match side {
                0 => Rect { height: width, ..area },
                1 => Rect { x: right, width, ..area },
                2 => Rect { y: bottom, height: width, ..area },
                _ => Rect { width, ..area },
            };
            self.out.quads.push(Quad::solid(line, border.color));
        }
        let [top, right, bottom, left] = self.inset(view);
        let inner = Rect { x: area.x + left, y: area.y + top, width: area.width - left - right, height: area.height - top - bottom };
        match &view.body {
            Body::Empty => {}
            Body::Blend(blend) => self.blend(blend, inner),
            Body::Icon(icon, side, color) => self.icon(*icon, *side, *color, inner),
            Body::Sketches(sketches) => self.sketches(sketches, inner, under),
            Body::Text(label) => self.label(label, inner, under),
            Body::Cells(label) => self.cells(label, inner, under),
            Body::Line(line) => self.line(line, inner, under),
            Body::Row(children) => self.children(children, view.gap, Axis::Row, inner, under),
            Body::Column(children) => self.children(children, view.gap, Axis::Column, inner, under),
            Body::Scroll(scroll) => self.scroll(scroll, inner, under),
        }
    }

    /// Paints what of it is on show somewhere else, and takes that over.
    fn scroll(&mut self, scroll: &Scroll<I>, area: Rect, under: Rgba) {
        let height = self.natural(&scroll.view, Axis::Column).max(area.height);
        let mut offset = (scroll.offset * self.scale).round() as i32;
        if let Some((y, high)) = scroll.reveal.as_ref().and_then(|id| self.find(&scroll.view, id, (0, height))) {
            // With some room, so that what is next to it can be seen to go on.
            let room = (area.height - high).clamp(0, self.pixels(24.0));
            offset = offset.min(y - room).max(y + high + room - area.height);
        }
        let offset = offset.clamp(0, height - area.height);
        let mut whole = Painted::default();
        let seen = Some((offset, offset + area.height));
        Painter { text: self.text, scale: self.scale, seen, out: &mut whole }.view(&scroll.view, Rect { x: 0, y: 0, width: area.width, height }, under);
        self.out.quads.extend(whole.quads.into_iter().filter_map(|q| q.placed(area.x, area.y - offset, area)));
        self.out.areas.extend(whole.areas.into_iter().filter_map(|(id, r)| {
            let (top, bottom) = ((r.y - offset).max(0), (r.y + r.height - offset).min(area.height));
            (top < bottom).then_some((id, Rect { x: area.x + r.x, y: area.y + top, height: bottom - top, ..r }))
        }));
        if let Some(cursor) = whole.cursor {
            self.out.cursor = Some(Rect { x: area.x + cursor.x, y: area.y + cursor.y - offset, ..cursor });
        }
        if let Some(color) = scroll.bar.filter(|_| height > area.height) {
            let long = (area.height as i64 * area.height as i64 / height as i64).max(self.pixels(24.0) as i64).min(area.height as i64) as i32;
            let y = area.y + ((area.height - long) as i64 * offset as i64 / (height - area.height) as i64) as i32;
            let width = self.pixels(4.0);
            self.out.quads.push(Quad::solid(Rect { x: area.x + area.width - width, y, width, height: long }, color));
        }
        self.out.offsets.push(offset as f64 / self.scale);
    }

    fn inset(&self, view: &View<I>) -> [i32; 4] {
        std::array::from_fn(|i| self.pixels(view.padding[i]) + view.borders[i].map_or(0, |b| self.pixels(b.width)))
    }

    /// Where a named view begins and how high it is, within one that has `room`, given in the same
    /// way. Heights are known without looking at any text, as widths are not.
    fn find(&mut self, view: &View<I>, id: &I, room: (i32, i32)) -> Option<(i32, i32)> {
        if room.1 <= 0 {
            return None;
        }
        if view.id.as_ref() == Some(id) {
            return Some(room);
        }
        let [top, _, bottom, _] = self.inset(view);
        let inner = (room.0 + top, room.1 - top - bottom);
        match &view.body {
            Body::Row(children) => children.iter().find_map(|c| self.find(c, id, inner)),
            Body::Column(children) => {
                let spans = self.spans(children, view.gap, Axis::Column, inner.1);
                children.iter().zip(spans).find_map(|(c, (at, length))| self.find(c, id, (inner.0 + at, length)))
            }
            _ => None,
        }
    }

    fn children(&mut self, children: &[View<I>], gap: f64, axis: Axis, area: Rect, under: Rgba) {
        let whole = if axis == Axis::Row { area.width } else { area.height };
        for (child, (at, length)) in children.iter().zip(self.spans(children, gap, axis, whole)) {
            let area = match axis {
                Axis::Row => Rect { x: area.x + at, width: length, ..area },
                Axis::Column => Rect { y: area.y + at, height: length, ..area },
            };
            self.view(child, area, under);
        }
    }

    /// Where each child begins along its row or column, and how long it is there.
    fn spans(&mut self, children: &[View<I>], gap: f64, axis: Axis, whole: i32) -> Vec<(i32, i32)> {
        let gap = self.pixels(gap);
        let fixed: Vec<Option<i32>> = children.iter().map(|c| self.length(c, axis)).collect();
        let mut left = (whole - gap * (children.len() as i32 - 1) - fixed.iter().flatten().sum::<i32>()).max(0);
        let mut shares: f64 = children.iter().map(|c| if let Length::Share(s) = c.length { s } else { 0.0 }).sum();
        let mut at = 0;
        let span = |(fixed, child): (Option<i32>, &View<I>)| {
            let length = fixed.unwrap_or_else(|| {
                // What rounding leaves goes to those that follow.
                let Length::Share(share) = child.length else { return 0 };
                let part = (left as f64 * share / shares).round() as i32;
                left -= part;
                shares -= share;
                part
            });
            let begins = at;
            let length = length.min(whole - at);
            at += length + gap;
            (begins, length)
        };
        fixed.into_iter().zip(children).map(span).collect()
    }

    fn length(&mut self, view: &View<I>, axis: Axis) -> Option<i32> {
        match view.length {
            Length::Fit => Some(self.natural(view, axis)),
            Length::Fixed(length) => Some(self.pixels(length)),
            Length::Share(_) => None,
        }
    }

    /// The size a view would like to have.
    fn natural(&mut self, view: &View<I>, axis: Axis) -> i32 {
        let [top, right, bottom, left] = self.inset(view);
        let inset = if axis == Axis::Row { left + right } else { top + bottom };
        inset
            + match &view.body {
                Body::Empty | Body::Blend(_) | Body::Scroll(_) => 0,
                Body::Icon(_, side, _) => self.pixels(*side),
                Body::Sketches(sketches) => sketches.iter().map(|s| self.pixels(s.side)).max().unwrap_or(0),
                Body::Cells(label) => {
                    let cells = self.text.cells(self.size(label.size), 1.0);
                    if axis == Axis::Row { label.text.graphemes(true).count() as i32 * cells.width } else { cells.height }
                }
                Body::Text(label) => {
                    if axis == Axis::Row {
                        self.wide(&clean(&label.text), label.font, label.bold, label.size).ceil() as i32
                    } else {
                        self.text.heights(label.font, self.size(label.size)).height
                    }
                }
                Body::Line(line) => {
                    if axis == Axis::Row { 0 } else { self.text.heights(line.font, self.size(line.size)).height }
                }
                Body::Row(children) | Body::Column(children) => {
                    let along = matches!(view.body, Body::Row(_)) == (axis == Axis::Row);
                    let gaps = self.pixels(view.gap) * (children.len() as i32 - 1).max(0);
                    let lengths = children.iter().map(|c| if along { self.length(c, axis).unwrap_or(0) } else { self.natural(c, axis) });
                    if along { lengths.sum::<i32>() + gaps } else { lengths.max().unwrap_or(0) }
                }
            }
    }

    /// A strip for each pixel, so that every colour there is between two can be seen.
    fn blend(&mut self, blend: &Blend, area: Rect) {
        let share = |i: i32, of: i32| i as f64 / (of - 1).max(1) as f64;
        for x in (0..area.width).filter(|_| !blend.across.is_empty()) {
            self.out.quads.push(Quad::solid(Rect { x: area.x + x, width: 1, ..area }, between(&blend.across, share(x, area.width))));
        }
        for y in (0..area.height).filter(|_| !blend.down.is_empty()) {
            self.out.quads.push(Quad::solid(Rect { y: area.y + y, height: 1, ..area }, between(&blend.down, share(y, area.height))));
        }
        let (side, thick) = (self.pixels(10.0), self.pixels(2.0));
        let place = |share: f64, room: i32| ((share * (room - 1) as f64).round() as i32 - side / 2).clamp(0, (room - side).max(0));
        let (left, down) = (area.x + place(blend.hand.0, area.width), blend.hand.1.map(|y| area.y + place(y, area.height)));
        let hand = Rect { x: left, y: down.unwrap_or(area.y), width: side, height: if down.is_some() { side } else { area.height } };
        let hole = Rect { x: hand.x + thick, y: hand.y + thick, width: hand.width - 2 * thick, height: hand.height - 2 * thick };
        self.out.quads.extend(hand.without([hole]).into_iter().map(|r| Quad::solid(r, blend.frame)));
    }

    fn icon(&mut self, icon: Icon, side: f64, color: Rgba, area: Rect) {
        let made = icon.pixels(side, self.scale);
        let (side, parts) = &*made;
        let (left, top) = (area.x + (area.width - side) / 2, area.y + (area.height - side) / 2);
        self.out.quads.extend(parts.iter().filter_map(|r| Quad::solid(*r, color).placed(left, top, area)));
    }

    fn sketches(&mut self, sketches: &[Sketch], area: Rect, under: Rgba) {
        for sketch in sketches {
            let side = self.pixels(sketch.side);
            let mut made = Vec::new();
            self.text.drawing(&sketch.drawing, (0, 0), side, sketch.tint, under, &mut made);
            let (left, top) = (area.x + (area.width - side) / 2, area.y + (area.height - side) / 2);
            self.out.quads.extend(made.into_iter().filter_map(|q| q.placed(left, top, area)));
        }
    }

    fn size(&self, size: f64) -> f32 {
        (size * self.scale) as f32
    }

    /// How wide a text is in pixels, not rounded.
    fn wide(&mut self, text: &str, font: Font, bold: bool, size: f64) -> f32 {
        self.text.line(font, Face { bold, italic: false }, text).width() * self.size(size)
    }

    /// As much of a text as there is room for, from its beginning or up to its end, with a sign
    /// if that is not all.
    fn fit(&mut self, text: &str, label: &Label, room: i32) -> String {
        let mut whole = |t: &str| self.wide(t, label.font, label.bold, label.size).ceil() as i32 <= room;
        if whole(text) {
            return text.into();
        }
        let ends = label.ends && label.marks.is_none();
        let part = |at: usize| if ends { format!("…{}", &text[at..]) } else { format!("{}…", text[..at].trim_end()) };
        // The places between letters, those that leave the least first. No letter is so narrow
        // that more of them than pixels have room.
        let most = room.max(0) as usize + 1;
        let mut places: Vec<usize> = if ends { text.grapheme_indices(true).rev().map(|g| g.0).take(most).collect() } else { text.grapheme_indices(true).map(|(at, g)| at + g.len()).take(most).collect() };
        places.truncate(places.partition_point(|at| whole(&part(*at))));
        places.last().map(|at| part(*at)).unwrap_or_default()
    }

    /// For words of our own, each letter of which takes one cell.
    fn cells(&mut self, label: &Label, area: Rect, under: Rgba) {
        let cells = self.text.cells(self.size(label.size), 1.0);
        let starts: Vec<(u32, u16)> = label.text.grapheme_indices(true).zip(0..).map(|((at, _), column)| (at as u32, column)).collect();
        if starts.is_empty() {
            return;
        }
        let run = Run { text: &label.text, style: Face { bold: label.bold, italic: false }, starts: &starts, end: starts.len() as u16, color: label.color, leftwards: false };
        let mut quads = Vec::new();
        self.text.run(&cells, &run, |_| under, &mut quads);
        let y = area.y + (area.height - cells.height) / 2;
        self.out.quads.extend(quads.into_iter().filter_map(|q| q.placed(area.x, y, area)));
    }

    fn label(&mut self, label: &Label, area: Rect, under: Rgba) {
        let (mut clean, mut marked) = (String::new(), Vec::new());
        for (n, c) in label.text.chars().enumerate().filter(|(_, c)| !c.is_control()) {
            if label.marks.as_ref().is_some_and(|(marks, _)| marks.binary_search(&n).is_ok()) {
                marked.push(clean.len() as u32);
            }
            clean.push(c);
        }
        let shown = self.fit(&clean, label, area.width);
        if shown.is_empty() {
            return;
        }
        let size = self.size(label.size);
        let line = self.text.line(label.font, Face { bold: label.bold, italic: false }, &shown);
        let heights = self.text.heights(label.font, size);
        let spare = area.width - (line.width() * size).ceil() as i32;
        let x = area.x + if label.align == Align::Center { spare / 2 } else { 0 };
        let y = area.y + (area.height - heights.height) / 2;
        // The whole line is shaped, so that a mark never breaks it up. Letters that are drawn as
        // one have the mark of any.
        let starts: Vec<u32> = if marked.is_empty() { Vec::new() } else { line.stops().iter().map(|s| s.0).collect() };
        let marked: Vec<u32> = marked.into_iter().filter_map(|at| starts[..starts.partition_point(|s| *s <= at)].last().copied()).collect();
        let color = |at: u32| label.marks.as_ref().filter(|_| marked.contains(&at)).map_or(label.color, |m| m.1);
        let mut quads = Vec::new();
        self.text.draw_line(&line, size, (0.0, heights.baseline), color, under, &mut quads);
        self.out.quads.extend(quads.into_iter().filter_map(|q| q.placed(x, y, area)));
    }
}

/// Where each letter of a line that is shaped stands.
struct Letters {
    /// Where each begins and ends in the text, its left and right edge, and whether it is read
    /// leftwards.
    all: Vec<(Range<usize>, (f32, f32), bool)>,
}

impl Letters {
    /// `stops` are the left edges, by where the letters begin in the text.
    fn new(text: &str, stops: &[(u32, f32)], width: f32) -> Self {
        let mut edges: Vec<f32> = stops.iter().map(|s| s.1).chain([width]).collect();
        edges.sort_by(f32::total_cmp);
        let mut all = Vec::new();
        for (n, &(at, left)) in stops.iter().enumerate() {
            let end = stops.get(n + 1).map_or(text.len(), |s| s.0 as usize);
            let right = edges.get(edges.partition_point(|e| *e <= left)).copied().unwrap_or(width);
            // One is read leftwards if the next stands before it, or if it stands before the last.
            let leftwards = stops.get(n + 1).map_or_else(|| n > 0 && stops[n - 1].1 > left, |next| next.1 < left);
            // What is drawn as one is shared out evenly.
            let parts: Vec<(usize, &str)> = text[at as usize..end].grapheme_indices(true).collect();
            let each = (right - left) / parts.len().max(1) as f32;
            for (k, (from, part)) in parts.iter().enumerate() {
                let k = if leftwards { parts.len() - 1 - k } else { k } as f32;
                let from = at as usize + from;
                all.push((from..from + part.len(), (left + k * each, left + (k + 1.0) * each), leftwards));
            }
        }
        Self { all }
    }

    /// Where a cursor stands that is before the letter at a place in the text.
    fn cursor(&self, at: usize) -> f32 {
        if let Some((_, (left, right), leftwards)) = self.all.iter().find(|l| l.0.start >= at) {
            return if *leftwards { *right } else { *left };
        }
        self.all.last().map_or(0.0, |(_, (left, right), leftwards)| if *leftwards { *left } else { *right })
    }

    /// The left and right edges of a part of the text, which is in pieces if it is read both ways.
    fn spans(&self, part: Range<usize>) -> Vec<(f32, f32)> {
        let mut spans: Vec<(f32, f32)> = Vec::new();
        let mut edges: Vec<(f32, f32)> = self.all.iter().filter(|l| l.0.start < part.end && l.0.end > part.start).map(|l| l.1).collect();
        edges.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (left, right) in edges {
            match spans.last_mut() {
                Some(last) if left - last.1 < 0.5 => last.1 = right,
                _ => spans.push((left, right)),
            }
        }
        spans
    }
}

impl<I: Clone + PartialEq> Painter<'_, I> {
    fn line(&mut self, line: &Line, area: Rect, under: Rgba) {
        let size = self.size(line.size);
        let heights = self.text.heights(line.font, size);
        let (text, cursor) = (line.field.text(), line.field.cursor());
        let shown = [&text[..cursor], &line.preedit, &text[cursor..]].concat();
        let caret = cursor + line.preedit.len();
        let shaped = self.text.line(line.font, Face::default(), &shown);
        let stops: Vec<_> = shaped.stops().into_iter().map(|(at, x)| (at, x * size)).collect();
        let letters = Letters::new(&shown, &stops, shaped.width() * size);
        let (thin, thick) = (self.pixels(1.0), self.pixels(2.0));
        // Before a hint, and not on its first letter.
        let x = if shown.is_empty() && !line.hint.is_empty() { -thin - thick } else { letters.cursor(caret).round() as i32 };
        let bar = Rect { x, y: 0, width: thick, height: heights.height };
        // Moved along as far as the cursor needs.
        let hidden = (bar.x + bar.width - area.width).max(0);
        let (left, top) = (area.x - hidden, area.y + (area.height - heights.height) / 2);
        let blocks = |part: Range<usize>| letters.spans(part).into_iter().map(|(from, to)| Rect { x: from.round() as i32, y: 0, width: to.round() as i32 - from.round() as i32, height: heights.height }).collect::<Vec<_>>();
        let mut quads = Vec::new();
        let selection = if line.preedit.is_empty() { line.field.selection() } else { 0..0 };
        if !selection.is_empty() {
            quads.extend(blocks(selection.clone()).into_iter().map(|r| Quad::solid(r, line.selection)));
        }
        if shown.is_empty() {
            let hint = Label { text: line.hint.clone(), font: line.font, size: line.size, bold: false, color: line.muted, align: Align::Start, ends: false, marks: None };
            self.label(&hint, area, under);
        } else {
            // What is under a letter counts for how its edges are drawn, so each part has its own.
            for (from, to, ground) in [(0, selection.start, under), (selection.start, selection.end, line.selection), (selection.end, shown.len(), under)] {
                if from < to {
                    let clear = [line.color[0], line.color[1], line.color[2], 0];
                    let mut part = Vec::new();
                    self.text.draw_line(&shaped, size, (0.0, heights.baseline), |at| if (from..to).contains(&(at as usize)) { line.color } else { clear }, ground, &mut part);
                    quads.extend(part.into_iter().filter(|q| q.color[3] != 0));
                }
            }
        }
        if !line.preedit.is_empty() {
            quads.extend(blocks(cursor..caret).into_iter().map(|r| Quad::solid(Rect { y: heights.height - thin, height: thin, ..r }, line.color)));
        }
        quads.push(Quad::solid(bar, line.cursor));
        let clip = Rect { x: area.x + x.min(0), width: area.width - x.min(0), ..area };
        self.out.quads.extend(quads.into_iter().filter_map(|q| q.placed(left, top, clip)));
        self.out.cursor = Some(Rect { x: left + bar.x, y: top, ..bar });
    }
}

fn holds_line<I>(view: &View<I>) -> bool {
    match &view.body {
        Body::Line(_) => true,
        Body::Row(children) | Body::Column(children) => children.iter().any(holds_line),
        Body::Scroll(scroll) => holds_line(&scroll.view),
        _ => false,
    }
}

/// The colour at a share of the way through some that run evenly into each other.
fn between(colors: &[Rgba], share: f64) -> Rgba {
    let at = share.clamp(0.0, 1.0) * (colors.len().saturating_sub(1)) as f64;
    let (from, to) = (colors[at as usize], colors[(at as usize + 1).min(colors.len() - 1)]);
    std::array::from_fn(|i| (from[i] as f64 + (to[i] as f64 - from[i] as f64) * at.fract()).round() as u8)
}

/// A text without the signs that are none.
fn clean(text: &str) -> Cow<'_, str> {
    if text.contains(char::is_control) { text.replace(char::is_control, "").into() } else { text.into() }
}

/// Measures texts of the interface for those who make views, in logical pixels.
pub struct Ruler<'a> {
    pub text: &'a mut Text,
    pub scale: f64,
}

impl Ruler<'_> {
    pub fn wide(&mut self, text: &str, size: f64) -> f64 {
        self.of(Font::Interface, text, size)
    }

    /// The same in the font of the panes.
    pub fn fixed(&mut self, text: &str, size: f64) -> f64 {
        self.of(Font::Mono, text, size)
    }

    fn of(&mut self, font: Font, text: &str, size: f64) -> f64 {
        (self.text.line(font, Face::default(), &clean(text)).width() * (size * self.scale) as f32) as f64 / self.scale
    }
}

/// A text broken between words into lines that are no wider than there is room, as far as its
/// words let it. `wide` measures a text.
pub fn wrapped(text: &str, room: f64, mut wide: impl FnMut(&str) -> f64) -> Vec<String> {
    let mut lines = vec![String::new()];
    let (blank, mut taken) = (wide(" "), 0.0);
    for word in text.split_whitespace() {
        let more = wide(word);
        let line = lines.last_mut().expect("there is always one");
        if line.is_empty() {
            *line += word;
            taken = more;
        } else if taken + blank + more <= room {
            line.push(' ');
            *line += word;
            taken += blank + more;
        } else {
            lines.push(word.into());
            taken = more;
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_render::text::TextOptions;

    const BLACK: Rgba = [0, 0, 0, 255];

    fn areas(view: View<&'static str>, width: i32, scale: f64) -> Vec<(&'static str, Rect)> {
        let mut out = Painted::default();
        let mut text = Text::new(TextOptions::default(), 2048);
        paint(&view, Rect { x: 0, y: 0, width, height: 40 }, BLACK, scale, &mut text, &mut out);
        out.areas
    }

    #[test]
    fn a_row_gives_fixed_lengths_first_and_shares_the_rest_without_a_gap() {
        let part = |id, length| View::empty().id(id).length(length);
        let row = || View::row(vec![part("a", Length::Share(1.0)), part("b", Length::Fixed(20.0)), part("c", Length::Share(2.0))]).gap(1.0);
        let spans = |width, scale| areas(row(), width, scale).iter().map(|(_, r)| (r.x, r.width)).collect::<Vec<_>>();
        assert_eq!(spans(100, 1.0), [(0, 26), (27, 20), (48, 52)]);
        assert_eq!(spans(200, 1.5), [(0, 55), (57, 30), (89, 111)]);
        // Too little room cuts what comes last and never goes past the edge.
        assert_eq!(spans(15, 1.0), [(1, 14)]);
    }

    #[test]
    fn padding_and_borders_push_children_in_and_the_top_view_is_hit() {
        let line = Some(Border { width: 2.0, color: BLACK });
        let view = View::column(vec![View::empty().id("in").length(Length::Share(1.0))]).id("out").borders([line, None, None, None]).padding([3.0, 0.0, 0.0, 4.0]);
        let mut out = Painted::default();
        paint(&view, Rect { x: 10, y: 0, width: 50, height: 40 }, BLACK, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
        assert_eq!(out.areas[1], ("in", Rect { x: 14, y: 5, width: 46, height: 35 }));
        assert_eq!((out.at(14, 5), out.at(11, 5), out.at(9, 5)), (Some(&"in"), Some(&"out"), None));
    }

    #[test]
    fn colours_to_pick_from_run_into_each_other_at_every_pixel() {
        let (red, blue) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        assert_eq!([0.0, 0.5, 0.75, 1.0].map(|s| between(&[red, BLACK, blue], s)), [red, BLACK, [0, 0, 128, 255], blue]);
        let blend = Blend { across: vec![BLACK, red], down: vec![[0; 4], BLACK], hand: (1.0, Some(0.0)), frame: blue };
        let mut out = Painted::<()>::default();
        paint(&View::blend(blend), Rect { x: 5, y: 7, width: 40, height: 30 }, BLACK, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
        let (fields, frame) = out.quads.split_at(70);
        assert_eq!((fields[0].color, fields[39].color, fields[40].color, fields[69].color), (BLACK, red, [0; 4], BLACK));
        let all = Rect::around_all(frame.iter().map(|q| q.rect()));
        assert_eq!(all, Rect { x: 35, y: 7, width: 10, height: 10 }, "the frame stays within, also at a corner");
    }

    #[test]
    fn a_scrolled_view_shows_a_part_and_stops_at_its_ends() {
        let show = |offset, reveal| {
            let rows = [("a", 30.0), ("b", 30.0), ("c", 30.0), ("d", 30.0)];
            let rows = rows.map(|(id, height)| View::empty().id(id).fill(BLACK).length(Length::Fixed(height)));
            let view = View::column(vec![View::empty().length(Length::Fixed(5.0)), View::scroll(View::column(rows.into()), offset, reveal).length(Length::Share(1.0))]);
            let mut out = Painted::default();
            paint(&view, Rect { x: 7, y: 0, width: 20, height: 55 }, BLACK, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
            assert!(out.quads.iter().all(|q| q.y >= 5 && q.y as i32 + q.height as i32 <= 55));
            (out.offsets[0], out.areas.iter().map(|(id, r)| (*id, r.y, r.height)).collect::<Vec<_>>())
        };
        assert_eq!(show(0.0, None), (0.0, vec![("a", 5, 30), ("b", 35, 20)]));
        assert_eq!(show(40.0, None), (40.0, vec![("b", 5, 20), ("c", 25, 30)]));
        assert_eq!((show(999.0, None).0, show(-9.0, None).0), (70.0, 0.0));
        assert_eq!((show(0.0, Some("d")).0, show(70.0, Some("a")).0, show(20.0, Some("gone")).0), (70.0, 0.0, 20.0));
        let bar = |high: f64| {
            let view = View::scroll(View::<()>::empty().length(Length::Fixed(high)), 0.0, None).barred(BLACK);
            let view = if let Body::Scroll(s) = view.body { View::scroll(View::column(vec![s.view]), 999.0, None).barred(BLACK) } else { view };
            let mut out = Painted::default();
            paint(&view, Rect { x: 0, y: 0, width: 20, height: 50 }, BLACK, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
            out.quads.iter().map(|q| (q.x, q.y, q.width, q.height)).collect::<Vec<_>>()
        };
        assert_eq!((bar(100.0), bar(50.0)), (vec![(16, 25, 4, 25)], vec![]));
    }

    /// Rows of several heights, some with parts of their own and every fifth with a line to type in.
    fn long_list(rows: usize) -> View<usize> {
        let row = |n: usize| {
            let line = Line { field: Field::default(), preedit: String::new(), hint: "find".into(), font: Font::Mono, size: 11.0, color: BLACK, muted: BLACK, selection: BLACK, cursor: BLACK };
            let more = if n % 5 == 3 { View::line(line).length(Length::Share(1.0)) } else { View::text(format!("more of {n}"), 9.0, BLACK).id(1000 + n) };
            let words = View::column(vec![View::text(format!("row {n}"), 12.0, BLACK), View::row(vec![more, View::icon(Icon::Cross, 8.0, BLACK).id(2000 + n)]).gap(3.0)]);
            let border = Some(Border { width: 1.0, color: BLACK });
            words.id(n).fill([n as u8, 0, 0, 255]).borders([border, None, None, None]).padding([2.0, 3.0, (n % 4) as f64, 5.0])
        };
        View::column((0..rows).map(row).collect()).gap(2.0).padding([4.0, 0.0, 6.0, 0.0])
    }

    #[test]
    fn what_is_on_show_of_a_scrolled_view_is_the_same_as_of_all_of_it() {
        let mut text = Text::new(TextOptions::default(), 2048);
        let place = Rect { x: 7, y: 9, width: 120, height: 100 };
        for (rows, scale) in [(0, 1.0), (2, 1.0), (30, 1.0), (30, 1.5)] {
            let list = long_list(rows);
            let high = ((height(&list, scale, &mut text) * scale).round() as i32).max(place.height);
            let mut all = Painted::default();
            paint(&list, Rect { x: 0, y: 0, width: place.width, height: high }, BLACK, scale, &mut text, &mut all);
            let wanted = (0..40).map(|n| (n as f64 * 31.0, None)).chain((0..rows).flat_map(|n| [(0.0, Some(n)), (9999.0, Some(1000 + n)), (200.0, Some(2000 + n))]));
            for (offset, reveal) in wanted {
                let mut out = Painted::default();
                paint(&View::scroll(list.clone(), offset, reveal), place, BLACK, scale, &mut text, &mut out);
                let down = (out.offsets[0] * scale).round() as i32;
                let quads: Vec<_> = all.quads.iter().filter_map(|q| q.placed(place.x, place.y - down, place)).collect();
                assert_eq!(out.quads, quads, "{rows} rows at {offset}, {reveal:?}");
                let areas: Vec<_> = all.areas.iter().filter_map(|(id, r)| {
                    let (top, bottom) = ((r.y - down).max(0), (r.y + r.height - down).min(place.height));
                    (top < bottom).then_some((*id, Rect { x: place.x + r.x, y: place.y + top, height: bottom - top, ..*r }))
                }).collect();
                assert_eq!(out.areas, areas, "{rows} rows at {offset}, {reveal:?}");
                assert_eq!(out.cursor, all.cursor.map(|c| Rect { x: place.x + c.x, y: place.y + c.y - down, ..c }), "also of a line that is out of sight");
                if let Some((_, r)) = reveal.and_then(|id| all.areas.iter().find(|a| a.0 == id)) {
                    assert!(r.y >= down && r.y + r.height <= down + place.height, "{reveal:?} is on show");
                }
            }
        }
    }

    #[test]
    fn a_longer_list_paints_no_more_of_its_rows() {
        /// It counts how often it is taken over, as that is done once for each named view that is painted.
        #[derive(PartialEq)]
        struct Counted(std::rc::Rc<std::cell::Cell<usize>>);
        impl Clone for Counted {
            fn clone(&self) -> Self {
                self.0.set(self.0.get() + 1);
                Self(self.0.clone())
            }
        }
        let painted = |rows| {
            let count = std::rc::Rc::new(std::cell::Cell::new(0));
            let row = |n: usize| View::row(vec![View::text(format!("row {n}"), 12.0, BLACK)]).id(Counted(count.clone())).length(Length::Fixed(20.0));
            let list = View::scroll(View::column((0..rows).map(row).collect()), 60.0, None);
            paint(&list, Rect { x: 0, y: 0, width: 100, height: 100 }, BLACK, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut Painted::default());
            count.get()
        };
        assert_eq!([painted(10), painted(2000)], [5, 5]);
    }

    #[test]
    fn a_line_shows_the_part_around_its_cursor() {
        let mut text = Text::new(TextOptions::default(), 2048);
        let mut place = |field: &Field, preedit: &str| {
            let line = Line { field: field.clone(), preedit: preedit.into(), hint: "find".into(), font: Font::Interface, size: 10.0, color: BLACK, muted: BLACK, selection: BLACK, cursor: BLACK };
            let mut out = Painted::<()>::default();
            let area = Rect { x: 5, y: 0, width: 60, height: 30 };
            paint(&View::column(vec![View::line(line)]), area, BLACK, 1.0, &mut text, &mut out);
            let cursor = out.cursor.unwrap().x;
            assert!(out.quads.iter().all(|q| q.x as i32 >= cursor.min(5) && q.x as i32 + q.width as i32 <= 65));
            cursor - 5
        };
        let mut field = Field::default();
        assert_eq!(place(&field, ""), -3, "before the hint");
        field.insert("ab");
        assert_eq!((place(&field, ""), place(&field, "cd")), (12, 24));
        field.insert(" and far more than fits");
        assert_eq!(place(&field, ""), 58);
        field.go(Move::Start, true);
        assert_eq!(place(&field, ""), 0);
    }

    #[test]
    fn the_cursor_stands_clear_of_a_hint_and_is_seen_whole() {
        const RED: Rgba = [255, 0, 0, 255];
        let mut text = Text::new(TextOptions::default(), 2048);
        for (font, scale) in [Font::Interface, Font::Mono].into_iter().flat_map(|f| [1.0, 1.25, 1.5, 1.75, 2.0, 3.0].map(|s| (f, s))) {
            for (size, hint) in [11.0, 12.0, 13.0, 15.0].into_iter().flat_map(|size| ["Action", "find", "jump", "Type", "W", "/path"].map(|h| (size, h))) {
                let line = Line { field: Field::default(), preedit: String::new(), hint: hint.into(), font, size, color: BLACK, muted: BLACK, selection: BLACK, cursor: RED };
                let mut out = Painted::<()>::default();
                paint(&View::column(vec![View::line(line)]), Rect { x: 40, y: 0, width: 300, height: 80 }, BLACK, scale, &mut text, &mut out);
                let bar = out.quads.iter().find(|q| q.color == RED).unwrap().rect();
                assert_eq!(bar.width, (2.0 * scale).round() as i32);
                let mut letters = out.quads.iter().filter(|q| q.color != RED);
                assert!(letters.all(|q| q.x as i32 >= bar.x + bar.width), "{hint} in {font:?} of {size} at {scale}");
            }
        }
    }

    #[test]
    fn a_cursor_and_a_selection_go_by_where_letters_stand() {
        // Two that are drawn as one share its room.
        let letters = Letters::new("afib", &[(0, 0.0), (1, 10.0), (3, 16.0)], 24.0);
        assert_eq!([0, 1, 2, 3, 4].map(|at| letters.cursor(at)), [0.0, 10.0, 13.0, 16.0, 24.0]);
        assert_eq!((letters.spans(1..3), letters.spans(2..2)), (vec![(10.0, 16.0)], vec![]));
        // Three that are read leftwards after one that is not.
        let text = "aאבג";
        let letters = Letters::new(text, &[(0, 0.0), (1, 20.0), (3, 15.0), (5, 10.0)], 25.0);
        assert_eq!([0, 1, 3, 5, 7].map(|at| letters.cursor(at)), [0.0, 25.0, 20.0, 15.0, 10.0]);
        assert_eq!(letters.spans(0..3), [(0.0, 10.0), (20.0, 25.0)]);
        assert_eq!(Letters::new("", &[], 0.0).cursor(0), 0.0);
    }

    #[test]
    fn a_label_is_as_wide_as_its_letters_in_its_own_font() {
        // One for the interface whose letters are narrower than the terminal's.
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../ori-font/tests/fonts/optical.ttf").into();
        let interface = ori_font::Options { files: [Some((file, 0)), None, None, None], ..Default::default() };
        let mut text = Text::new(TextOptions { interface, ..TextOptions::default() }, 2048);
        let label = || View::<()>::text("abcabc\n", 20.0, BLACK);
        assert_eq!(width(&label().fixed(), 1.0, &mut text), 72.0);
        let wide = Ruler { text: &mut text, scale: 1.0 }.wide("abcabc", 20.0);
        assert!(wide < 70.0, "{wide}");
        assert_eq!(width(&label(), 1.0, &mut text), wide.ceil());
        // In a pane each letter has whole pixels, of which there are 7 for 7.2.
        let small = |view: View<()>| width(&view, 1.0, &mut Text::new(TextOptions::default(), 2048));
        assert_eq!((small(View::text("abcde", 12.0, BLACK).fixed()), small(View::text("abcde", 12.0, BLACK).celled())), (36.0, 35.0));
    }

    #[test]
    fn marked_characters_have_their_own_colour() {
        const RED: Rgba = [255, 0, 0, 255];
        let view = View::text("漢 fast", 10.0, BLACK).marked(vec![0, 3], RED);
        let mut out = Painted::<()>::default();
        paint(&view, Rect { x: 0, y: 0, width: 300, height: 30 }, BLACK, 1.0, &mut Text::new(TextOptions::default(), 2048), &mut out);
        assert_eq!(out.quads.iter().map(|q| q.color == RED).collect::<Vec<_>>(), [true, false, true, false, false]);
    }

    #[test]
    fn long_text_ends_in_an_ellipsis_between_letters() {
        let mut text = Text::new(TextOptions::default(), 2048);
        let mut fit = |says: &str, letters: i32, ends| {
            let Body::Text(label) = View::<()>::text(says, 10.0, BLACK).ending(ends).body else { unreachable!() };
            Painter::<()> { text: &mut text, scale: 1.0, seen: None, out: &mut Painted::default() }.fit(says, &label, letters * 6)
        };
        assert_eq!((fit("shell", 5, false), fit("shells", 5, false)), ("shell".into(), "shel…".into()));
        assert_eq!((fit("ae\u{301}bc", 3, false), fit("one two", 5, false)), ("ae\u{301}…".into(), "one…".into()));
        assert_eq!((fit("abc", 0, false), fit("abc", 1, false)), ("".into(), "".into()));
        assert_eq!((fit("~/deep/down", 6, true), fit("down", 4, true)), ("…/down".into(), "down".into()));
    }

    #[test]
    fn lines_break_between_words_where_room_ends() {
        let letters = |text: &str| text.chars().count() as f64;
        assert_eq!(wrapped("one two  three", 7.0, letters), ["one two", "three"]);
        assert_eq!(wrapped("", 7.0, letters), [""]);
        assert_eq!(wrapped("unbreakable a", 3.0, letters), ["unbreakable", "a"]);
    }
}
