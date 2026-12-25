//! Pictures among the text, whichever way they came: how they go with rows that move, make
//! room for what is written over them, and are put at the cursor.

use super::{Machine, Screen, inline, kitty, sixel};
use crate::graphics::{Fault, Fixed, Image, Placement, SPARED, drop_oldest};
use crate::grid::Point;
use std::ops::Range;
use std::ptr::from_ref;

/// Pictures of which not all has come, for each way of sending them.
#[derive(Default)]
pub(super) struct Arriving {
    pub kitty: Option<Box<kitty::Loading>>,
    pub sixel: Option<Box<sixel::Sixel>>,
    /// The colours of the last Sixel picture, while such pictures share them.
    pub registers: Option<Vec<[u8; 4]>>,
    pub file: Option<Box<inline::File>>,
}

/// A picture that is to be tied to its cells.
pub(super) struct Drawn {
    /// The room it takes, in pixels.
    pub size: (u32, u32),
    /// Its own size in there.
    pub shown: (u32, u32),
    pub image: Option<Image>,
    /// Whether nothing shows through it.
    pub opaque: bool,
    /// Whether what was there before shows through where it can be seen through.
    pub clear: bool,
}

/// Where a picture begins and what becomes of the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// At the top left of the screen. Nothing scrolls and the cursor stays.
    Top,
    /// At the cursor, likewise.
    Here,
    /// At the cursor, which ends in the row of the last pixel. The screen scrolls for it.
    Below,
    /// The same, with the cursor at its right.
    Beside,
}

impl Screen {
    // Apart, so that text without pictures scrolls as fast as if there were none.
    #[cold]
    pub(super) fn scroll_up_with_pictures(&mut self, rows: Range<usize>, columns: Range<usize>, count: usize) {
        let (first, by) = (self.grid.number(0), count.min(rows.len()) as i64);
        self.grid.scroll_up(rows.clone(), columns.clone(), count, &self.cursor.pen);
        match self.grid.number(0) - first {
            0 => self.move_pictures(first, rows, columns, -by),
            kept => {
                self.graphics.renumber(first + rows.end as u64, kept);
                self.ruled.renumber(first + rows.end as u64, kept);
                self.forget_before(self.grid.numbers().start);
            }
        }
    }

    /// Forgets what was in rows that are no longer kept.
    pub(super) fn forget_before(&mut self, first: u64) {
        self.graphics.forget_before(first);
        self.ruled.forget_before(first);
    }

    /// What is written or erased takes the place of pictures that belong to those cells.
    pub(super) fn cut_pictures(&mut self, rows: Range<usize>, columns: Range<usize>) {
        if !self.graphics.is_empty() {
            let first = self.grid.number(0);
            let columns = open_ended(columns, self.grid.size().columns);
            self.graphics.cut(first + rows.start as u64..first + rows.end as u64, columns);
        }
    }

    /// Has pictures and ruled lines follow rows of the screen that moved by so many. `first`
    /// is the number of its first row. The lines stay where only a part of the columns moves.
    #[cold]
    pub(super) fn move_pictures(&mut self, first: u64, rows: Range<usize>, columns: Range<usize>, by: i64) {
        let columns = open_ended(columns, self.grid.size().columns);
        let lines = first + rows.start as u64..first + rows.end as u64;
        if columns.start == 0 && columns.end == usize::MAX {
            self.ruled.scroll(lines.clone(), by);
        }
        self.graphics.scroll(lines, columns, by);
    }
}

impl Machine {
    /// Goes from the first of some rows to the last, and scrolls for those there are not.
    /// Returns where the first is now, which may be above all there are, and from which row
    /// on what is in them is seen.
    pub(super) fn go_down(&mut self, rows: usize, mut in_each: impl FnMut(&mut Self)) -> (i64, i64) {
        let start = self.cursor().point;
        let mut top = self.screen().grid.number(start.row) as i64;
        let mut seen = top;
        in_each(self);
        for _ in 1..rows {
            let (row, first) = (self.cursor().point.row, self.screen().grid.number(0));
            let scrolls = row + 1 == self.rows.end && self.columns.contains(&start.column);
            self.index();
            // Rows that are not kept take the numbers of those above them.
            if scrolls && self.screen().grid.number(0) == first {
                top -= 1;
                seen = top.max(self.screen().grid.number(self.rows.start) as i64);
            }
            in_each(self);
        }
        (top, seen)
    }

    /// Ties a picture to the cells it reaches over. One that is not clear takes the place of
    /// what is in them.
    pub(super) fn show_fixed(&mut self, Drawn { size, shown, image, opaque, clear }: Drawn, place: Place) {
        let cell = self.cell_size();
        let (columns, rows) = Fixed { size, cell }.span();
        let screen = self.size();
        let before = self.cursor().point;
        if place == Place::Top {
            self.cursor().point = Point::default();
        }
        let start = self.cursor().point;
        let end = (start.column + columns).min(screen.columns);
        let mut top = self.screen().grid.number(start.row) as i64;
        let mut seen = top..top + rows as i64;
        if matches!(place, Place::Top | Place::Here) {
            let last = (start.row + rows).min(screen.rows);
            if !clear {
                self.erase_rectangle(start.row..last, start.column..end, false);
            }
            seen.end = top + (last - start.row) as i64;
            self.cursor().point = before;
        } else {
            (top, seen.start) = self.go_down(rows, |machine| {
                if !clear {
                    machine.erase_in_row(start.column..end, false);
                }
            });
            seen.end = top + rows as i64;
            let cursor = self.cursor();
            cursor.pending_wrap = false;
            if place == Place::Beside {
                cursor.point.column = end.min(screen.columns - 1);
            }
        }
        let graphics = &mut self.screen_mut().graphics;
        if let Some(image) = image {
            let id = graphics.spare_id();
            let placement = Placement::fixed(id, (top, start.column), image.whole(), Fixed { size: shown, cell }, seen);
            // One for which there is no room is not shown, as there is nobody to tell.
            if let Ok(Some(layers)) = self.add_picture(id, image).and_then(|()| self.screen.graphics.lay(placement, opaque)) {
                let merge = move || (layers.merge(), layers);
                self.aside(merge, |machine, (pixels, layers)| machine.screen_mut().graphics.merged(layers, pixels));
            }
        }
    }
}

/// One bound for the pictures of all screens. The memory of each is known, so that no picture
/// is looked at before the bound is reached.
impl Machine {
    /// Keeps a picture on the screen that is written to, in place of any with the same id.
    pub(super) fn add_picture(&mut self, id: u32, image: Image) -> Result<(), Fault> {
        let graphics = &self.screen.graphics;
        self.make_room_for_picture(image.held().saturating_sub(graphics.held_by(id)), Some(id));
        self.screen.graphics.add(id, image)
    }

    /// Has the oldest pictures out of sight make room for so many bytes more on the screen that
    /// is written to. Whatever is missing then, that screen has to let go of itself, and it
    /// can do so only if it shows. What shows never goes for what does not.
    pub(super) fn make_room_for_picture(&mut self, more: usize, keep: Option<u32>) {
        let most = self.picture_memory;
        let held: usize = self.screens_mut().map(|s| s.graphics.held()).sum();
        if held + more > most {
            self.drop_out_of_sight(more, keep);
        }
        let others: usize = self.screens_mut().skip(1).map(|s| s.graphics.held()).sum();
        self.screen.graphics.may_hold(most.saturating_sub(others));
    }

    fn drop_out_of_sight(&mut self, more: usize, keep: Option<u32>) {
        let most = self.picture_memory;
        let showing = [Some(from_ref(self.view())), self.strip().map(from_ref)];
        // The one that is written to is the first of all, but may show.
        let writes_hidden = !showing.contains(&Some(from_ref(&self.screen)));
        let keep = keep.filter(|_| writes_hidden);
        let mut stays = keep.map_or(0, |id| self.screen.graphics.held_by(id)) + more;
        let mut held = more;
        let mut hidden = Vec::new();
        for screen in self.screens_mut() {
            let shows = showing.contains(&Some(from_ref(screen)));
            screen.graphics.drop_spare();
            held += screen.graphics.held();
            if shows {
                stays += screen.graphics.held();
            } else {
                hidden.push(&mut screen.graphics);
            }
        }
        // Nothing goes for what is refused even so.
        if held > most && !(writes_hidden && stays > most) {
            drop_oldest(&mut hidden, held - most, most / SPARED, keep);
            hidden.into_iter().for_each(|g| g.drop_spare());
        }
    }

    pub(super) fn limit_pictures(&mut self, most: usize) {
        self.picture_memory = most;
        self.drop_out_of_sight(0, None);
        // Now those that show have to.
        let mut held: usize = self.screens_mut().map(|s| s.graphics.held()).sum();
        for screen in self.screens_mut() {
            let graphics = &mut screen.graphics;
            let others = held - graphics.held();
            graphics.keep_at_most(most.saturating_sub(others));
            held = others + graphics.held();
        }
    }
}

/// A picture may reach beyond the last column, and all of it goes with that one.
fn open_ended(columns: Range<usize>, all: usize) -> Range<usize> {
    if columns.end >= all { columns.start..usize::MAX } else { columns }
}
