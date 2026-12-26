//! Several windows that show one shell: who gets what, which of them answers its questions,
//! and what size it has. Nothing here reads, writes or waits.
//!
//! Every view is told the same in the same order, so that all hold the same screen. One that
//! does not keep up is left out, and gets the state of the terminal once it has read what it
//! was sent.

use ori_pty::Size;
use serde::{Deserialize, Serialize};

/// Whose size a shell has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Counts {
    /// That of the view that was typed in last.
    #[default]
    Typed,
    /// The fewest rows and the fewest columns of all, so that each sees everything.
    Smallest,
    /// That of the view that was chosen, and until then as with [`Counts::Typed`].
    Chosen,
}

/// What a view is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// What was just printed.
    Bytes,
    /// All that the terminal holds, in the size that it has now.
    State,
    /// The shell has another size from here on.
    Size(Size),
    /// From here on it answers what programs ask and does what they want of the desktop, or
    /// no longer does. Exactly one does at any place, or a program would hear two answers.
    Answers(bool),
}

/// What is to be done, in this order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Due {
    /// The shell and the terminal here get this size first.
    pub size: Option<Size>,
    pub tell: Vec<(u64, News)>,
}

struct View {
    id: u64,
    size: Size,
    /// How many bytes may still be sent before it has read some.
    room: usize,
    /// It is left out until it has read what it was sent.
    behind: bool,
    /// Greater for each that is typed in later, and nothing before that.
    typed: u64,
    /// It takes no typing, and its size does not count.
    watches: bool,
}

pub struct Views {
    /// In the order in which they came.
    all: Vec<View>,
    counts: Counts,
    chosen: Option<u64>,
    answers: Option<u64>,
    size: Size,
    /// The last given out for `typed`.
    turn: u64,
    /// How much a view may be sent ahead of what it has read.
    ahead: usize,
}

/// A view says what it has read once it is one of so many parts of what it may be sent.
pub const PARTS: usize = 4;

impl Views {
    /// Of a shell that has this size.
    pub fn new(size: Size, counts: Counts, ahead: usize) -> Self {
        Self { all: Vec::new(), counts, chosen: None, answers: None, size, turn: 0, ahead }
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    /// The only one there is, if it may have the terminal itself.
    pub fn alone(&self) -> Option<u64> {
        let [one] = self.all.as_slice() else { return None };
        (!one.watches).then_some(one.id)
    }

    /// Whether what is printed goes to this one.
    pub fn keeps_up(&self, id: u64) -> bool {
        self.all.iter().any(|v| v.id == id && !v.behind)
    }

    /// The first, which has shown the shell alone until now and lacks nothing.
    pub fn begin(&mut self, id: u64, size: Size, watches: bool) -> Due {
        let mut due = self.join(id, size, watches);
        due.tell.retain(|(_, news)| *news != News::State);
        due
    }

    pub fn size(&self) -> Size {
        self.size
    }

    pub fn join(&mut self, id: u64, size: Size, watches: bool) -> Due {
        self.all.push(View { id, size, room: self.ahead, behind: false, typed: 0, watches });
        self.settle(Some(id))
    }

    pub fn leave(&mut self, id: u64) -> Due {
        self.all.retain(|v| v.id != id);
        self.settle(None)
    }

    /// Whether what is typed in this one is for the shell.
    pub fn may_type(&self, id: u64) -> bool {
        self.all.iter().any(|v| v.id == id && !v.watches)
    }

    /// The person typed in this one.
    pub fn typed(&mut self, id: u64) -> Due {
        // Those who type on change nothing, which is nearly always.
        let turn = self.turn + 1;
        if let Some(view) = self.view(id).filter(|v| !v.watches) {
            view.typed = turn;
            self.turn = turn;
        }
        self.settle(None)
    }

    /// The person has it have the size of this one.
    pub fn choose(&mut self, id: u64) -> Due {
        self.chosen = Some(id);
        self.typed(id)
    }

    pub fn watch(&mut self, id: u64, watches: bool) -> Due {
        if let Some(view) = self.view(id) {
            view.watches = watches;
        }
        self.settle(None)
    }

    pub fn resize(&mut self, id: u64, size: Size) -> Due {
        if let Some(view) = self.view(id) {
            view.size = size;
        }
        self.settle(None)
    }

    pub fn count(&mut self, counts: Counts) -> Due {
        self.counts = counts;
        self.settle(None)
    }

    /// How much of what the shell prints can go out now. With nothing, the shell waits: that is
    /// so only if every view is behind, and then as with a single window.
    pub fn room(&self) -> usize {
        self.all.iter().filter(|v| !v.behind).map(|v| v.room).max().unwrap_or(0)
    }

    /// So many bytes were printed, no more than there is [`Self::room`] for.
    pub fn printed(&mut self, length: usize) -> Due {
        for view in self.all.iter_mut().filter(|v| !v.behind) {
            match view.room.checked_sub(length) {
                Some(left) => view.room = left,
                None => view.behind = true,
            }
        }
        // Who answers has to have what is asked.
        let mut due = self.settle(None);
        due.tell.extend(self.all.iter().filter(|v| !v.behind).map(|v| (v.id, News::Bytes)));
        due
    }

    /// A view has read so many bytes of what was printed.
    pub fn read(&mut self, id: u64, length: usize) -> Due {
        let ahead = self.ahead;
        let Some(view) = self.view(id) else { return Due::default() };
        // Nobody can have read more than there was.
        view.room = view.room.saturating_add(length).min(ahead);
        // It says so only of a good part at once, so the last of it may be missing.
        if !view.behind || view.room <= ahead - ahead / PARTS {
            return Due::default();
        }
        view.behind = false;
        self.settle(Some(id))
    }

    /// What all show was changed by one of them, and the others get it anew. Those that are
    /// behind get it once they have read.
    pub fn changed(&self, by: u64) -> Due {
        Due { size: None, tell: self.all.iter().filter(|v| v.id != by && !v.behind).map(|v| (v.id, News::State)).collect() }
    }

    fn view(&mut self, id: u64) -> Option<&mut View> {
        self.all.iter_mut().find(|v| v.id == id)
    }

    /// The one that was typed in last, of those that `may`. If none was, the one that came first.
    fn last(&self, may: impl Fn(&View) -> bool) -> Option<&View> {
        self.all.iter().rev().filter(|v| may(v)).max_by_key(|v| v.typed)
    }

    fn wanted(&self) -> Size {
        let Some(last) = self.last(|v| !v.watches) else { return self.size };
        let chosen = self.all.iter().find(|v| Some(v.id) == self.chosen && !v.watches);
        match self.counts {
            Counts::Typed => last.size,
            Counts::Chosen => chosen.unwrap_or(last).size,
            Counts::Smallest => {
                let counting = || self.all.iter().filter(|v| !v.watches).map(|v| v.size);
                let (rows, columns) = (counting().map(|s| s.rows).min().unwrap_or(1), counting().map(|s| s.columns).min().unwrap_or(1));
                let cell = |length: u16, cells: u16| length / cells.max(1);
                let (width, height) = (cell(last.size.width, last.size.columns), cell(last.size.height, last.size.rows));
                Size { rows, columns, width: width.saturating_mul(columns), height: height.saturating_mul(rows) }
            }
        }
    }

    /// Tells what has changed, and all of it to the one that is `new` here or back again.
    fn settle(&mut self, new: Option<u64>) -> Due {
        let mut due = Due::default();
        let size = self.wanted();
        let told = |v: &&View| !v.behind && Some(v.id) != new;
        if size != self.size {
            (self.size, due.size) = (size, Some(size));
            due.tell.extend(self.all.iter().filter(told).map(|v| (v.id, News::Size(size))));
        }
        due.tell.extend(new.map(|id| (id, News::State)));
        // One that only watches does it if there is no other, or programs would wait for good.
        let answers = self.last(|v| !v.behind && !v.watches).or_else(|| self.last(|v| !v.behind)).map(|v| v.id);
        // While all are behind, the last one has everything that was sent.
        if let Some(now) = answers.filter(|_| answers != self.answers) {
            let before = self.answers.replace(now).filter(|id| self.all.iter().any(|v| v.id == *id));
            due.tell.extend(before.map(|id| (id, News::Answers(false))));
            due.tell.push((now, News::Answers(true)));
        }
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use News::{Answers, Bytes, State};

    const AHEAD: usize = 100;

    fn size(columns: u16, rows: u16) -> Size {
        Size { rows, columns, width: columns * 10, height: rows * 20 }
    }

    /// A large window, 1, and a small one, 2. The first was there before.
    fn two(counts: Counts) -> Views {
        let mut views = Views::new(size(120, 40), counts, AHEAD);
        assert_eq!(views.join(1, size(120, 40), false), Due { size: None, tell: vec![(1, State), (1, Answers(true))] });
        views.join(2, size(80, 50), false);
        views
    }

    #[test]
    fn one_that_reads_nothing_holds_up_nobody_and_gets_the_state_once_it_reads_again() {
        let mut views = two(Counts::Typed);
        assert_eq!(views.printed(60).tell, [(1, Bytes), (2, Bytes)]);
        for _ in 0..1000 {
            views.read(1, 60);
            assert_eq!((views.room(), views.printed(60).tell), (AHEAD, vec![(1, Bytes)]));
        }
        // Not before it has read nearly all that it was sent, or the state would come on top.
        assert_eq!(views.read(2, 35), Due::default());
        assert_eq!(views.read(2, 1).tell, [(2, State)]);
        views.read(1, 60);
        assert_eq!(views.printed(1).tell, [(1, Bytes), (2, Bytes)]);
    }

    #[test]
    fn the_shell_waits_only_while_every_view_is_behind() {
        let mut views = two(Counts::Typed);
        views.printed(AHEAD);
        assert_eq!(views.room(), 0);
        views.read(2, 7);
        assert_eq!((views.room(), views.printed(7).tell), (7, vec![(1, Answers(false)), (2, Answers(true)), (2, Bytes)]));
        assert_eq!(views.room(), 0);
        // The one that was left out does not keep it waiting either.
        views.leave(2);
        assert_eq!(views.room(), 0);
        assert_eq!(views.read(1, AHEAD).tell, [(1, State), (1, Answers(true))]);
        assert_eq!(views.room(), AHEAD);
    }

    #[test]
    fn what_is_printed_is_answered_by_one_view_and_by_no_two() {
        // Everything that can happen, in an order that a simple generator makes.
        let (mut views, mut answering, mut seed) = (two(Counts::Typed), vec![1], 7u32);
        let mut here = vec![1, 2];
        let mut next = move |most: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % most
        };
        for id in 3..20_000 {
            let some = here.get(next(4) as usize).copied().unwrap_or(1);
            let mut printed = false;
            let due = match next(8) {
                0 if here.len() < 4 => {
                    here.push(id);
                    views.join(id, size(90, 30), next(2) == 0)
                }
                1 if here.len() > 1 => {
                    here.retain(|h| *h != some);
                    answering.retain(|a| *a != some);
                    views.leave(some)
                }
                2 => views.typed(some),
                3 => views.watch(some, next(2) == 0),
                4 | 5 => views.read(some, next(AHEAD as u32 + 1) as usize),
                _ if views.room() > 0 => {
                    printed = true;
                    views.printed(1 + next(views.room() as u32) as usize)
                }
                _ => Due::default(),
            };
            let mut got = vec![];
            for (view, news) in due.tell {
                assert!(here.contains(&view), "one that has left is told nothing");
                match news {
                    Answers(true) => answering.push(view),
                    Answers(false) => answering.retain(|a| *a != view),
                    Bytes => got.push(view),
                    _ => {}
                }
            }
            assert!(answering.len() < 2, "{answering:?}");
            assert!(!printed || got.contains(answering.first().unwrap()), "{answering:?} {got:?}");
        }
    }

    #[test]
    fn it_has_the_size_of_the_one_typed_in_last_and_of_the_next_when_that_leaves() {
        let mut views = two(Counts::Typed);
        views.join(3, size(60, 20), false);
        assert_eq!(views.typed(1), Due::default(), "a window that comes changes nothing");
        assert_eq!(views.typed(3).size, Some(size(60, 20)));
        assert_eq!(views.typed(2).size, Some(size(80, 50)));
        assert_eq!(views.typed(2), Due::default());
        assert_eq!(views.leave(2).size, Some(size(60, 20)));
        assert_eq!(views.leave(3).size, Some(size(120, 40)));
    }

    #[test]
    fn the_fewest_rows_and_columns_count_where_all_are_to_see_everything() {
        let mut views = two(Counts::Smallest);
        assert_eq!(views.size(), size(80, 40));
        assert_eq!(views.typed(1).size, None);
        assert_eq!(views.watch(2, true).size, Some(size(120, 40)), "one that watches has no say");
        assert_eq!(views.typed(2), Due::default());
        assert_eq!([1, 2, 3].map(|id| views.may_type(id)), [true, false, false]);
        assert_eq!(views.count(Counts::Typed), Due::default());
    }

    #[test]
    fn a_chosen_size_stays_whoever_types() {
        let mut views = two(Counts::Chosen);
        assert_eq!(views.choose(2).size, Some(size(80, 50)));
        assert_eq!(views.typed(1).size, None);
        assert_eq!(views.resize(1, size(200, 60)), Due::default());
        assert_eq!(views.resize(2, size(81, 50)).size, Some(size(81, 50)));
        assert_eq!(views.leave(2).size, Some(size(200, 60)));
    }

    #[test]
    fn all_get_a_new_size_at_the_same_place_and_none_that_is_the_same() {
        let mut views = two(Counts::Typed);
        let due = views.typed(2);
        let new = News::Size(size(80, 50));
        assert_eq!(due.tell, [(1, new), (2, new), (1, Answers(false)), (2, Answers(true))]);
        // Whoever then says that it has the size it had is not the start of another round.
        assert_eq!(views.resize(1, size(120, 40)), Due::default());
        assert_eq!(views.resize(2, size(80, 50)), Due::default());
    }
}
