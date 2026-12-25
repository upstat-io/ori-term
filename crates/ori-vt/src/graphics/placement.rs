//! Where a picture is shown: in pixels, and in the cells it reaches over.

use super::MOST_SIDE;
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    pub fn within(&self, width: u32, height: u32) -> bool {
        let fits = |start: u32, length: u32, whole| length > 0 && start.checked_add(length).is_some_and(|end| end <= whole);
        fits(self.x, self.width, width) && fits(self.y, self.height, height)
    }

    /// For parts of one picture, whose sums cannot overflow.
    pub(super) fn overlaps(&self, other: &Self) -> bool {
        let meet = |a: u32, b: u32, c: u32, d: u32| a < c + d && c < a + b;
        meet(self.x, self.width, other.x, other.width) && meet(self.y, self.height, other.y, other.height)
    }
}

/// For a picture that belongs to its cells: it grows with them, and what is written
/// or erased there takes its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fixed {
    /// Its size in pixels while cells are as large as `cell`.
    pub size: (u32, u32),
    pub cell: (u16, u16),
}

impl Fixed {
    /// The columns and rows it reaches over.
    pub fn span(&self) -> (usize, usize) {
        let count = |length: u32, cell: u16| length.div_ceil(cell.max(1) as u32) as usize;
        (count(self.size.0, self.cell.0), count(self.size.1, self.cell.1))
    }

    fn area(&self, cell: (u16, u16)) -> Area {
        let scaled = |length: u32, to: u16, from: u16| {
            let from = from.max(1) as u64;
            ((length as u64 * to.max(1) as u64 + from / 2) / from).clamp(1, MOST_SIDE as u64) as u32
        };
        Area { x: 0, y: 0, width: scaled(self.size.0, cell.0, self.cell.0), height: scaled(self.size.1, cell.1, self.cell.1) }
    }
}

/// A placement without a row of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Loose {
    /// Shown wherever the text has cells that stand for it.
    Virtual,
    /// So many rows and columns from the one with this key, and gone with it.
    Tied { parent: u64, by: (i32, i32) },
}

/// Where a picture is shown, or a part of it that is still seen.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub image: u32,
    /// Zero for one without a name.
    pub id: u32,
    /// Tells it from all others, for those that are tied to it.
    pub(super) key: u64,
    pub(super) loose: Option<Loose>,
    pub column: usize,
    /// How many columns of it lie left of the first one, where that is its column.
    pub(super) before: usize,
    /// Pixels from the top left of its first cell.
    pub offset: (u32, u32),
    /// The part of the picture to show.
    pub source: Area,
    /// The columns and rows to fill, where zero leaves it to the picture.
    pub cells: (u32, u32),
    pub z: i32,
    pub(super) fixed: Option<Fixed>,
    /// The row its top is in, which may lie above every row there is once it was
    /// partly scrolled away.
    pub(super) top: i64,
    /// The rows it is seen in, fewer than it reaches over after it was cut off at
    /// a margin.
    pub(super) shown: Range<i64>,
    /// The columns it is seen in, likewise.
    pub(super) across: Range<usize>,
    /// The columns and rows it reaches over.
    pub(super) span: (usize, usize),
}

impl Placement {
    pub fn new(image: u32, id: u32, (top, column): (i64, usize), source: Area) -> Self {
        Self { image, id, key: 0, loose: None, column, before: 0, offset: (0, 0), source, cells: (0, 0), z: 0, fixed: None, top, shown: 0..0, across: 0..0, span: (0, 0) }
    }

    /// One that belongs to its cells. Rows outside `seen` do not show it.
    pub fn fixed(image: u32, (top, column): (i64, usize), source: Area, fixed: Fixed, seen: Range<i64>) -> Self {
        let span = fixed.span();
        let mut placement = Self::new(image, 0, (0, column), source);
        (placement.fixed, placement.top, placement.span) = (Some(fixed), top, span);
        (placement.shown, placement.across) = (seen.start.max(top)..seen.end.min(top + span.1 as i64), column..column + span.0);
        placement
    }

    /// The same with its top in another row.
    pub fn starting(self, top: i64) -> Self {
        Self { top, ..self }
    }

    /// Shown only where the text has cells for it.
    pub fn in_cells(self) -> Self {
        Self { loose: Some(Loose::Virtual), ..self }
    }

    /// The column that its left edge is in, which may lie before the first.
    pub fn left(&self) -> i64 {
        self.column as i64 - self.before as i64
    }

    /// The same at another place, of which these rows and columns are seen.
    pub(super) fn at(&self, (top, left): (i64, i64), rows: Range<i64>, columns: Range<i64>) -> Self {
        let within = |c: i64| c.max(0) as usize;
        let across = within(columns.start.max(left))..within(columns.end.min(left + self.span.0 as i64));
        let shown = rows.start.max(top)..rows.end.min(top + self.span.1 as i64);
        Self { top, column: within(left), before: within(-left), shown, across, loose: None, ..self.clone() }
    }

    pub fn top(&self) -> i64 {
        self.top
    }

    pub fn shown(&self) -> Range<i64> {
        self.shown.clone()
    }

    pub fn across(&self) -> Range<usize> {
        self.across.clone()
    }

    /// Its place in pixels, from the top left of its first cell. A picture that
    /// has to fill cells of another shape keeps its own, in their middle.
    pub fn area(&self, cell: (u16, u16)) -> Area {
        if let Some(fixed) = &self.fixed {
            return fixed.area(cell);
        }
        let cell = (cell.0.max(1) as u32, cell.1.max(1) as u32);
        let (x, y) = (self.offset.0.min(cell.0 - 1), self.offset.1.min(cell.1 - 1));
        let (width, height) = (self.source.width.max(1) as u64, self.source.height.max(1) as u64);
        let most = MOST_SIDE as u64;
        let room = |cells: u32, cell: u32, offset: u32| (cells as u64 * cell as u64).saturating_sub(offset as u64).clamp(1, most);
        let (wide, high) = (room(self.cells.0, cell.0, x), room(self.cells.1, cell.1, y));
        let scaled = |length: u64, to: u64, from: u64| ((length * to + from / 2) / from).clamp(1, most);
        let (w, h) = match self.cells {
            (0, 0) => (width, height),
            (_, 0) => (wide, scaled(height, wide, width)),
            (0, _) => (scaled(width, high, height), high),
            _ if width * high > height * wide => (wide, scaled(height, wide, width)),
            _ => (scaled(width, high, height), high),
        };
        let both = self.cells.0 > 0 && self.cells.1 > 0;
        let middle = |room: u64, length: u64| if both { (room.saturating_sub(length) / 2) as u32 } else { 0 };
        Area { x: x + middle(wide, w), y: y + middle(high, h), width: w as u32, height: h as u32 }
    }

    /// With the cells worked out that it reaches over.
    pub fn measured(mut self, cell: (u16, u16)) -> Self {
        self.measure(cell);
        self
    }

    pub(super) fn measure(&mut self, cell: (u16, u16)) {
        let area = self.area(cell);
        let count = |asked: u32, end: u32, cell: u16| if asked > 0 { asked } else { end.div_ceil(cell.max(1) as u32) }.min(MOST_SIDE) as usize;
        self.span = (count(self.cells.0, area.x + area.width, cell.0), count(self.cells.1, area.y + area.height, cell.1));
        self.shown = self.top..self.top + self.span.1 as i64;
        self.across = self.column..self.column + self.span.0;
    }

    /// Whether it belongs to its cells.
    pub(super) fn is_fixed(&self) -> bool {
        self.fixed.is_some()
    }

    /// Goes with its rows, which moved by so many.
    pub(super) fn follow(&mut self, by: i64) {
        if self.loose.is_some() {
            return;
        }
        self.top += by;
        self.shown = self.shown.start + by..self.shown.end + by;
    }

    /// Whether both differ in nothing but their picture.
    pub(super) fn covers_same(&self, other: &Self) -> bool {
        Self { image: other.image, key: other.key, ..self.clone() } == *other
    }

    pub(super) fn covers_column(&self, column: usize) -> bool {
        self.across.contains(&column)
    }

    pub(super) fn meets(&self, lines: &Range<i64>, columns: &Range<usize>) -> bool {
        self.seen_in(lines) && self.across.start < columns.end && columns.start < self.across.end
    }

    /// Whether all that is seen of another lies under it. Both belong to their cells.
    pub(super) fn hides(&self, other: &Self) -> bool {
        let (Some(fixed), Some(under)) = (&self.fixed, &other.fixed) else { return false };
        let cell = fixed.cell;
        let (area, below) = (fixed.area(cell), under.area(cell));
        let ends = |p: &Self, area: Area| {
            let right = (p.column as i64 * cell.0 as i64 + area.width as i64).min(p.across.end as i64 * cell.0 as i64);
            let bottom = (p.top * cell.1 as i64 + area.height as i64).min(p.shown.end * cell.1 as i64);
            (right, bottom)
        };
        let (mine, its) = (ends(self, area), ends(other, below));
        self.shown.start <= other.shown.start && self.across.start <= other.across.start && its.0 <= mine.0 && its.1 <= mine.1
    }

    /// Leaves what is in these rows and columns, and adds the parts around them.
    pub(super) fn split(&mut self, lines: &Range<i64>, columns: &Range<usize>, around: &mut Vec<Self>) {
        let (rows, across) = (self.shown.clone(), self.across.clone());
        let middle = rows.start.max(lines.start)..rows.end.min(lines.end);
        let inner = across.start.max(columns.start)..across.end.min(columns.end);
        let parts = [
            (rows.start..middle.start, across.clone()),
            (middle.end..rows.end, across.clone()),
            (middle.clone(), across.start..inner.start),
            (middle.clone(), inner.end..across.end),
        ];
        let parts = parts.into_iter().filter(|(rows, across)| !rows.is_empty() && !across.is_empty());
        around.extend(parts.map(|(shown, across)| Self { shown, across, ..self.clone() }));
        (self.shown, self.across) = (middle, inner);
    }

    pub(super) fn seen_in(&self, lines: &Range<i64>) -> bool {
        self.shown.start < lines.end && lines.start < self.shown.end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: (u16, u16) = (10, 20);

    #[test]
    fn a_picture_keeps_its_shape_in_the_cells_it_is_given() {
        let mut p = Placement::new(1, 0, (0, 0), Area { x: 0, y: 0, width: 100, height: 50 });
        assert_eq!(p.area(CELL), Area { x: 0, y: 0, width: 100, height: 50 });
        p.cells = (4, 0);
        assert_eq!(p.area(CELL), Area { x: 0, y: 0, width: 40, height: 20 });
        p.cells = (4, 4);
        assert_eq!(p.area(CELL), Area { x: 0, y: 30, width: 40, height: 20 });
        p.cells = (u32::MAX, u32::MAX);
        p.measure(CELL);
        assert!(p.span.1 <= MOST_SIDE as usize && p.area(CELL).width <= MOST_SIDE);
    }
}
