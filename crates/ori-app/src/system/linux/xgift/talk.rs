//! What a drag under X11 says to its targets and when, apart from the wire.

use ori_vt::terminal::drags::Tell;

/// The newest of the protocol.
pub const NEWEST: u32 = 5;

/// A window that takes what is dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub window: u32,
    /// Who hears for it.
    pub ear: u32,
    pub version: u32,
}

/// Where the pointer is, and what the person wants done: 1 to copy, 2 to move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub x: i16,
    pub y: i16,
    pub wants: u32,
}

/// What a drag says to its target, and to the program that it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Say {
    Enter(Target),
    Position(Target, Spot),
    Leave(Target),
    Drop(Target),
    Tell(Tell<'static>),
}

#[derive(Debug, Default)]
pub struct Talk {
    /// Whether the program lets go of what is moved.
    pub moves: bool,
    target: Option<Target>,
    spot: Option<Spot>,
    /// The last that the target was told.
    told: Option<Spot>,
    /// It has not answered that.
    waits: bool,
    takes: bool,
    would: u32,
    /// So often it is still asked after the fall before its no counts.
    chances: u8,
    pub released: bool,
    pub fallen: bool,
    pub ended: bool,
}

impl Talk {
    pub fn new(moves: bool) -> Self {
        Self { moves, ..Self::default() }
    }

    fn ends(&mut self, how: Tell<'static>) -> Vec<Say> {
        self.ended = true;
        vec![Say::Tell(how)]
    }

    /// Goes on as far as it can without an answer.
    fn goes(&mut self) -> Vec<Say> {
        if self.fallen || self.ended {
            return Vec::new();
        }
        let Some(target) = self.target else { return if self.released { self.ends(Tell::Cancelled) } else { Vec::new() } };
        if self.waits {
            return Vec::new();
        }
        if let Some(spot) = self.spot.filter(|s| self.told != Some(*s)) {
            (self.told, self.waits) = (Some(spot), true);
            return vec![Say::Position(target, spot)];
        }
        if !self.released {
            return Vec::new();
        }
        if self.takes {
            self.fallen = true;
            return vec![Say::Drop(target), Say::Tell(Tell::Dropped)];
        }
        // The first time at once, the second after a while.
        if self.chances == 2 {
            return self.asks_again();
        }
        if self.chances == 1 {
            return Vec::new();
        }
        self.stops()
    }

    /// The pointer is here, over this target.
    pub fn comes(&mut self, target: Option<Target>, spot: Spot) -> Vec<Say> {
        if self.fallen || self.ended {
            return Vec::new();
        }
        let mut says = Vec::new();
        if self.target != target {
            says.extend(self.target.map(Say::Leave));
            says.extend(self.forgets());
            says.extend(target.map(Say::Enter));
            self.target = target;
        }
        self.spot = Some(spot);
        says.extend(self.goes());
        says
    }

    fn forgets(&mut self) -> Option<Say> {
        (self.target, self.told, self.waits, self.takes) = (None, None, false, false);
        (std::mem::take(&mut self.would) != 0).then_some(Say::Tell(Tell::Would(0)))
    }

    /// The button is up.
    pub fn lets_go(&mut self) -> Vec<Say> {
        (self.released, self.chances) = (true, 2);
        self.goes()
    }

    /// Whether a target says no and is to be asked again after a while. That may be only the answer from before
    /// it had looked: Chrome gives that and lets its page decide, and then says nothing of its own.
    pub fn doubts(&self) -> bool {
        self.target.is_some() && !self.waits && !self.takes && !self.fallen && !self.ended
    }

    /// Asks the target the same once more.
    pub fn asks_again(&mut self) -> Vec<Say> {
        (self.told, self.chances) = (None, self.chances.saturating_sub(1));
        self.goes()
    }

    /// A target says whether it takes it, and what it would do. What one that was left says is
    /// late.
    pub fn status(&mut self, window: u32, takes: bool, does: u32) -> Vec<Say> {
        if self.fallen || self.ended || self.target.is_none_or(|t| t.window != window) {
            return Vec::new();
        }
        self.waits = false;
        let mut says = Vec::new();
        if takes && !self.takes {
            // Which kind it wants is not said, only asked for in the end.
            says.push(Say::Tell(Tell::Accepted(0)));
        }
        self.takes = takes;
        // Some do as they please and say so. For the program that is a copy.
        let would = if takes { does.max(1) } else { 0 };
        if std::mem::replace(&mut self.would, would) != would {
            says.push(Say::Tell(Tell::Would(would)));
        }
        says.extend(self.goes());
        says
    }

    /// The target is through. Only a target that says that it was done, and what, is believed:
    /// a program deletes what was moved.
    pub fn finished(&mut self, window: u32, done: bool, does: u32) -> Vec<Say> {
        let Some(target) = self.target.filter(|t| self.fallen && !self.ended && t.window == window) else { return Vec::new() };
        let says_so = target.version >= NEWEST;
        if says_so && !done {
            return self.ends(Tell::Cancelled);
        }
        let known = does == 1 || does == 2 && self.moves;
        self.ends(Tell::Done((says_so && known).then_some(does)))
    }

    /// A window is no more.
    pub fn gone(&mut self, window: u32) -> Vec<Say> {
        if self.ended || self.target.is_none_or(|t| t.window != window && t.ear != window) {
            return Vec::new();
        }
        if self.fallen {
            return self.ends(Tell::Cancelled);
        }
        let mut says: Vec<_> = self.forgets().into_iter().collect();
        says.extend(self.goes());
        says
    }

    /// Nothing comes of it.
    pub fn stops(&mut self) -> Vec<Say> {
        if self.ended {
            return Vec::new();
        }
        let left = self.target.filter(|_| !self.fallen).map(Say::Leave);
        left.into_iter().chain(self.ends(Tell::Cancelled)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Target = Target { window: 7, ear: 7, version: 5 };
    const B: Target = Target { window: 8, ear: 9, version: 5 };

    fn at(x: i16) -> Spot {
        Spot { x, y: 0, wants: 1 }
    }

    /// One that would take it at the point 1.
    fn taken(target: Target, moves: bool) -> Talk {
        let mut talk = Talk::new(moves);
        assert_eq!(talk.comes(Some(target), at(1)), [Say::Enter(target), Say::Position(target, at(1))]);
        assert_eq!(talk.status(target.window, true, 1), [Say::Tell(Tell::Accepted(0)), Say::Tell(Tell::Would(1))]);
        talk
    }

    #[test]
    fn a_target_is_told_the_next_place_once_it_has_answered() {
        let mut talk = taken(A, false);
        assert_eq!(talk.comes(Some(A), at(2)), [Say::Position(A, at(2))]);
        assert_eq!([talk.comes(Some(A), at(3)), talk.comes(Some(A), at(4))], [[], []]);
        assert_eq!(talk.status(7, true, 1), [Say::Position(A, at(4))]);
        assert_eq!(talk.status(7, true, 1), []);
        assert_eq!(talk.comes(Some(B), at(5)), [Say::Leave(A), Say::Tell(Tell::Would(0)), Say::Enter(B), Say::Position(B, at(5))]);
        assert_eq!(talk.status(7, true, 1), [], "it was left");
        assert_eq!(talk.comes(None, at(6)), [Say::Leave(B)]);
        assert_eq!(talk.lets_go(), [Say::Tell(Tell::Cancelled)]);
    }

    #[test]
    fn a_drop_that_is_faster_than_the_answer_still_falls() {
        let mut talk = Talk::default();
        talk.comes(Some(A), at(1));
        assert_eq!(talk.comes(Some(A), at(2)), []);
        assert_eq!(talk.lets_go(), []);
        assert_eq!(talk.status(7, false, 0), [Say::Position(A, at(2))], "it is asked for the place where it fell");
        assert_eq!(talk.status(7, true, 1), [Say::Tell(Tell::Accepted(0)), Say::Tell(Tell::Would(1)), Say::Drop(A), Say::Tell(Tell::Dropped)]);
    }

    #[test]
    fn a_target_that_says_no_is_asked_again() {
        let mut talk = Talk::default();
        talk.comes(Some(A), at(1));
        assert!(!talk.doubts(), "it has not answered");
        assert_eq!(talk.status(7, false, 0), []);
        assert!(talk.doubts());
        assert_eq!(talk.asks_again(), [Say::Position(A, at(1))]);
        assert_eq!(talk.status(7, true, 1), [Say::Tell(Tell::Accepted(0)), Say::Tell(Tell::Would(1))]);
        assert!(!talk.doubts());
        assert_eq!(talk.lets_go(), [Say::Drop(A), Say::Tell(Tell::Dropped)]);
        assert_eq!(talk.status(7, false, 0), [], "it has fallen");
    }

    #[test]
    fn a_target_that_does_not_take_it_is_asked_twice_more_and_left() {
        let mut talk = Talk::default();
        talk.comes(Some(A), at(1));
        talk.status(7, false, 0);
        assert_eq!(talk.lets_go(), [Say::Position(A, at(1))]);
        assert_eq!(talk.status(7, false, 0), []);
        assert!(talk.doubts());
        assert_eq!(talk.asks_again(), [Say::Position(A, at(1))]);
        assert_eq!(talk.status(7, false, 0), [Say::Leave(A), Say::Tell(Tell::Cancelled)]);
        assert!(!talk.doubts());
        // One that takes it the second time gets it.
        let mut talk = Talk::default();
        talk.comes(Some(A), at(1));
        talk.lets_go();
        assert_eq!(talk.status(7, false, 0), [Say::Position(A, at(1))]);
        assert_eq!(talk.status(7, true, 1)[2..], [Say::Drop(A), Say::Tell(Tell::Dropped)]);
    }

    #[test]
    fn a_move_is_only_what_the_target_says_was_moved() {
        let ends = |version, moves, done, does| {
            let mut talk = taken(Target { version, ..A }, moves);
            assert_eq!(talk.lets_go().len(), 2);
            assert_eq!(talk.finished(99, true, 2), [], "a stranger");
            let says = talk.finished(7, done, does);
            assert_eq!(talk.finished(7, true, 2), [], "it is over");
            says
        };
        assert_eq!(ends(5, true, true, 2), [Say::Tell(Tell::Done(Some(2)))]);
        assert_eq!(ends(5, true, true, 1), [Say::Tell(Tell::Done(Some(1)))]);
        assert_eq!(ends(5, true, true, 0), [Say::Tell(Tell::Done(None))]);
        assert_eq!(ends(5, true, false, 2), [Say::Tell(Tell::Cancelled)], "it failed");
        assert_eq!(ends(5, false, true, 2), [Say::Tell(Tell::Done(None))], "nobody let it");
        assert_eq!(ends(4, true, false, 0), [Say::Tell(Tell::Done(None))], "it cannot say");
    }

    #[test]
    fn a_target_that_goes_away_ends_only_what_fell_on_it() {
        let mut talk = taken(A, false);
        assert_eq!(talk.gone(7), [Say::Tell(Tell::Would(0))]);
        talk.comes(Some(B), at(2));
        talk.status(8, true, 1);
        talk.lets_go();
        assert_eq!(talk.gone(7), []);
        assert_eq!(talk.gone(9), [Say::Tell(Tell::Cancelled)]);
        let mut talk = Talk::default();
        talk.comes(Some(A), at(1));
        talk.lets_go();
        assert_eq!(talk.gone(7), [Say::Tell(Tell::Cancelled)], "nobody is left to answer");
    }

    #[test]
    fn what_is_stopped_leaves_the_target_and_is_over() {
        let mut talk = taken(A, false);
        assert_eq!(talk.stops(), [Say::Leave(A), Say::Tell(Tell::Cancelled)]);
        assert_eq!([talk.stops(), talk.comes(Some(B), at(2)), talk.lets_go()], [[], [], []]);
        let mut talk = taken(A, false);
        talk.lets_go();
        assert_eq!(talk.stops(), [Say::Tell(Tell::Cancelled)], "what fell cannot be left");
    }
}
