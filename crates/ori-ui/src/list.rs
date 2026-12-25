//! Which row of a list is meant, and which rows are on show. Only those are ever
//! made into views, however long the list is.

/// A step brings the selected row into view. Scrolling may leave it behind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct List {
    selected: usize,
    first: usize,
    count: usize,
    /// How many rows there is room for.
    room: usize,
}

impl List {
    pub fn new(count: usize, room: usize) -> Self {
        Self { count, room: room.max(1), ..Self::default() }
    }

    pub fn selected(&self) -> Option<usize> {
        (self.selected < self.count).then_some(self.selected)
    }

    pub fn shown(&self) -> std::ops::Range<usize> {
        self.first..(self.first + self.room).min(self.count)
    }

    pub fn room(&self) -> usize {
        self.room
    }

    pub fn count(&self) -> usize {
        self.count
    }

    /// The window may have changed.
    pub fn resize(&mut self, room: usize) {
        self.room = room.max(1);
        self.select(self.selected);
    }

    /// Selects a row and brings it into view.
    pub fn select(&mut self, row: usize) {
        self.selected = row.min(self.count.saturating_sub(1));
        self.first = self.first.clamp((self.selected + 1).saturating_sub(self.room), self.selected);
        self.first = self.first.min(self.count.saturating_sub(self.room));
    }

    /// One step past an end comes out at the other. Longer ones stop there.
    pub fn step(&mut self, by: isize) {
        let last = self.count.saturating_sub(1);
        match (self.selected, by) {
            (0, -1) => self.select(last),
            (at, 1) if at >= last => self.select(0),
            (at, by) => self.select(at.saturating_add_signed(by)),
        }
    }

    /// Moves the view alone, as the wheel does.
    pub fn scroll(&mut self, by: isize) {
        self.first = self.first.saturating_add_signed(by).min(self.count.saturating_sub(self.room));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_selected_row_is_always_on_show_after_a_step() {
        let mut l = List::new(10, 4);
        l.step(-1);
        assert_eq!((l.selected(), l.shown()), (Some(9), 6..10));
        l.step(1);
        assert_eq!((l.selected(), l.shown()), (Some(0), 0..4));
        l.step(4);
        assert_eq!((l.selected(), l.shown()), (Some(4), 1..5));
        l.scroll(100);
        assert_eq!((l.selected(), l.shown()), (Some(4), 6..10));
        l.step(1);
        assert_eq!((l.selected(), l.shown()), (Some(5), 5..9));
        l.step(100);
        assert_eq!(l.selected(), Some(9));
        l.resize(20);
        assert_eq!(l.shown(), 0..10);
        let mut empty = List::new(0, 4);
        empty.step(1);
        assert_eq!((empty.selected(), empty.shown()), (None, 0..0));
    }
}
