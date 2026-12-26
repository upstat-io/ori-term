//! Which panes can be seen, and whether that has to be asked again.

use ori_mux::{Pane, Session, Spot, TabId, WindowId};

/// What a window on the screen adds to what the session says of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Glass {
    pub id: WindowId,
    pub covered: bool,
    /// The tab of which it shows a small picture.
    pub pictured: Option<TabId>,
}

/// How the panes of a tab are seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sight {
    /// Its output has to be drawn, covered or not.
    pub drawn: bool,
    /// Some of it may be on a screen.
    pub visible: bool,
    /// What was drawn of it is worth keeping.
    pub kept: bool,
}

/// Goes through all panes.
pub fn walk<'a>(session: &'a Session, glasses: impl Iterator<Item = Glass> + Clone + 'a) -> impl Iterator<Item = (Pane, Sight)> + 'a {
    // The panes of a tab come one after the other, and are seen alike.
    let mut last = None;
    session.panes().map(move |(pane, spot)| {
        let sight = match last {
            Some((tab, sight)) if tab == spot.tab => sight,
            _ => of(session, glasses.clone(), spot.tab, spot.window),
        };
        last = Some((spot.tab, sight));
        (pane, sight)
    })
}

fn of(session: &Session, glasses: impl Iterator<Item = Glass> + Clone, tab: TabId, window: WindowId) -> Sight {
    let home = session.window(window);
    let front = home.is_some_and(|w| w.active().id() == tab);
    // One that dropped down and is hidden has no window on the screen.
    let own = glasses.clone().find(|g| front && g.id == window);
    let pictured = glasses.clone().any(|g| g.pictured == Some(tab));
    Sight {
        drawn: own.is_some() || pictured,
        visible: own.is_some_and(|g| !g.covered) || pictured,
        // People go back and forth between two.
        kept: pictured || home.is_some_and(|w| w.recent().iter().take(2).any(|t| *t == tab)),
    }
}

/// Whether any of some panes may be on a screen, in whatever window.
pub fn is_any_visible(session: &Session, glasses: impl Iterator<Item = Glass> + Clone, mut panes: impl Iterator<Item = Spot>) -> bool {
    panes.any(|spot| of(session, glasses.clone(), spot.tab, spot.window).visible)
}

/// What else decides what is done with a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Around {
    /// How many consoles were ever made. A new one may have taken the place of another.
    pub made: u64,
    /// How often panes that show the same program came, went or took turns.
    pub regrouped: u64,
    /// Extensions want to know of all output.
    pub listened: bool,
    /// Someone waits for something, perhaps in a pane that is out of sight.
    pub awaited: bool,
}

/// What the panes were last gone through for. Going through them at each turn would make a
/// key cost more with each tab that is open.
#[derive(Debug, Default)]
pub struct Walked {
    session: Option<u64>,
    glasses: Vec<Glass>,
    around: Around,
    /// A pane out of sight has something new, and can be quiet from now on.
    pub marked: bool,
}

impl Walked {
    /// Whether they have to be gone through again, which is then taken as done.
    pub fn is_due(&mut self, session: &Session, glasses: impl Iterator<Item = Glass> + Clone, around: Around) -> bool {
        let same = self.session == Some(session.state()) && self.around == around && glasses.clone().eq(self.glasses.iter().copied());
        if !same {
            (self.session, self.around) = (Some(session.state()), around);
            self.glasses.clear();
            self.glasses.extend(glasses);
        }
        std::mem::take(&mut self.marked) || !same || around.awaited
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_mux::{ContentId, Part, PaneId, Place, Side};
    use std::collections::HashMap;

    /// What the app holds of each pane, once kept by going through them only when that is due
    /// and once by going through them always.
    #[derive(Default)]
    struct Kept {
        session: Session,
        glasses: Vec<Glass>,
        walked: Walked,
        around: Around,
        news: HashMap<ContentId, bool>,
        /// Panes that show the same program.
        same: Vec<ContentId>,
        /// Of each pane whether it is awake, whether its program counts as seen, and the rest.
        short: HashMap<ContentId, (bool, bool, Sight)>,
        full: HashMap<ContentId, (bool, bool, Sight)>,
        walks: usize,
    }

    impl Kept {
        /// The end of a turn, after which both must agree.
        fn turn(&mut self, what: &str) {
            // As the app does: a window comes and goes with that of the session, and what is
            // arranged in front is no longer news.
            self.glasses.retain(|g| self.session.window(g.id).is_some());
            let see = |kept: &Self| {
                let quiet = |c| kept.news.get(&c) == Some(&true) && !kept.around.listened && !kept.around.awaited;
                let visible = |c: ContentId| kept.same.contains(&c) && is_any_visible(&kept.session, kept.glasses.iter().copied(), kept.same.iter().filter_map(|c| Some(kept.session.showing(*c)?.1)));
                walk(&kept.session, kept.glasses.iter().copied()).map(|(p, s)| (p.content, (s.drawn || !quiet(p.content), s.visible || visible(p.content), s))).collect::<HashMap<_, _>>()
            };
            for (pane, sight) in walk(&self.session, self.glasses.iter().copied()) {
                if sight.drawn {
                    self.news.insert(pane.content, false);
                }
            }
            self.full = see(self);
            if self.walked.is_due(&self.session, self.glasses.iter().copied(), self.around) {
                self.walks += 1;
                self.short = see(self);
            }
            assert_eq!(self.short, self.full, "after {what}");
        }

        /// A turn in which nothing happened goes through nothing.
        fn rests(&mut self) {
            let before = self.walks;
            self.turn("nothing");
            assert_eq!(self.walks, before);
        }

        fn open(&mut self, content: u64, place: Place) -> PaneId {
            let pane = self.session.open(ContentId(content), place).unwrap().0;
            let window = self.session.spot(pane).unwrap().window;
            if !self.glasses.iter().any(|g| g.id == window) {
                self.glasses.push(Glass { id: window, covered: false, pictured: None });
            }
            self.around.made += 1;
            pane
        }

        /// Output in every pane, of which those out of sight tell once.
        fn output(&mut self) {
            let hidden: Vec<_> = walk(&self.session, self.glasses.iter().copied()).filter(|(_, s)| !s.drawn).map(|(p, _)| p.content).collect();
            for content in hidden {
                self.walked.marked |= self.news.insert(content, true) != Some(true);
            }
            self.turn("output");
        }

        fn is_drawn(&self, content: u64) -> bool {
            self.short[&ContentId(content)].2.drawn
        }
    }

    #[test]
    fn every_way_to_show_or_hide_a_pane_is_noticed() {
        let mut kept = Kept::default();
        let first = kept.open(1, Place::NewWindow);
        kept.turn("the first pane");
        kept.rests();
        let home = kept.session.spot(first).unwrap();
        let second = kept.open(2, Place::Bar(home.window, 1));
        kept.turn("a new tab");
        kept.output();
        kept.rests();
        assert!(!kept.is_drawn(1) && kept.is_drawn(2) && !kept.short[&ContentId(1)].0);

        kept.session.focus_tab(home.tab).unwrap();
        kept.turn("a switch");
        assert!(kept.is_drawn(1) && !kept.is_drawn(2));
        kept.output();

        let beside = kept.open(3, Place::Beside(first, Side::Right));
        kept.turn("a split");
        kept.session.toggle_zoom(home.tab).unwrap();
        kept.turn("zoom");
        kept.session.toggle_zoom(home.tab).unwrap();
        kept.turn("the end of zoom");
        kept.rests();

        for covered in [true, false] {
            kept.glasses[0].covered = covered;
            kept.turn("covered or minimized, or no more");
            assert!(kept.is_drawn(1) && kept.short[&ContentId(1)].1 != covered);
            kept.output();
        }

        let other = kept.session.spot(second).unwrap().tab;
        for pictured in [Some(other), None] {
            kept.glasses[0].pictured = pictured;
            kept.turn("the picture of a tab");
            assert_eq!(kept.is_drawn(2), pictured.is_some());
            kept.output();
        }

        kept.session.rearrange(Part::Tab(other), Place::NewWindow).unwrap();
        kept.turn("a tab without a window yet");
        assert!(!kept.is_drawn(2));
        kept.glasses.push(Glass { id: kept.session.spot(second).unwrap().window, covered: false, pictured: None });
        kept.turn("the window of a tab that left");
        assert!(kept.is_drawn(2));
        kept.session.rearrange(Part::Tab(other), Place::Bar(home.window, 0)).unwrap();
        kept.turn("a tab that moved to another window");
        assert!(kept.is_drawn(2) && !kept.is_drawn(1));
        kept.output();

        let (closed, _) = kept.session.take_out(Part::Tab(other)).unwrap();
        kept.turn("a closed tab");
        assert!(kept.is_drawn(1));
        kept.session.bring_back(closed).unwrap();
        kept.turn("a tab that was brought back");
        kept.output();
        kept.session.close(Part::Pane(beside)).unwrap();
        kept.turn("a closed pane");
        kept.session.rearrange(Part::Pane(second), Place::Swap(first)).unwrap();
        kept.turn("two panes that changed places");

        let before = kept.session.clone();
        kept.session.focus_tab(kept.session.windows()[0].recent()[1]).unwrap();
        kept.turn("a switch");
        kept.output();
        kept.session = before;
        kept.turn("a session that was put back");

        kept.output();
        kept.rests();
        // Taken up again: another console with the same content, that has no news.
        kept.news.clear();
        kept.around.made += 1;
        kept.turn("a pane that was taken up again");
        kept.output();
        for on in [true, false] {
            kept.around.listened = on;
            kept.turn("an extension that listens");
            kept.around.awaited = on;
            kept.turn("someone who waits");
        }
        kept.rests();
    }

    #[test]
    fn a_program_shown_in_two_windows_is_seen_as_long_as_one_of_them_is() {
        let mut kept = Kept::default();
        let first = kept.open(1, Place::NewWindow);
        let home = kept.session.spot(first).unwrap();
        kept.turn("the first pane");
        kept.output();
        // The same in another window. That they show the same is known later than the pane is there.
        let mirror = kept.open(2, Place::NewWindow);
        kept.turn("the second window");
        (kept.same, kept.around.regrouped) = (vec![ContentId(1), ContentId(2)], 1);
        kept.turn("two that show the same");
        kept.rests();

        let program = |kept: &Kept| [1, 2].map(|c| kept.short[&ContentId(c)].1);
        kept.glasses[0].covered = true;
        kept.turn("the first window is covered");
        assert_eq!(program(&kept), [true, true]);
        kept.glasses[1].covered = true;
        kept.turn("both are covered");
        assert_eq!(program(&kept), [false, false]);
        kept.glasses[0].covered = false;
        kept.turn("the first is back");
        assert_eq!(program(&kept), [true, true]);

        // Behind another tab in the first window, and in front in the second.
        kept.open(3, Place::Bar(home.window, 1));
        kept.turn("a tab in front of the first");
        assert_eq!(program(&kept), [false, false]);
        kept.output();
        assert!(!kept.short[&ContentId(1)].0, "each pane is quiet or awake by itself");
        kept.glasses[1].covered = false;
        kept.turn("the second window is back");
        assert_eq!(program(&kept), [true, true]);
        assert!(!kept.is_drawn(1) && kept.is_drawn(2));
        kept.output();
        kept.rests();

        let whole = kept.session.spot(mirror).unwrap().window;
        kept.session.close_window(whole).unwrap();
        kept.turn("the second window is closed");
        assert!(!kept.short[&ContentId(1)].1);
        (kept.same, kept.around.regrouped) = (vec![], 2);
        kept.turn("one that is alone again");
        kept.session.focus_tab(home.tab).unwrap();
        kept.turn("a switch");
        assert!(kept.is_drawn(1) && kept.short[&ContentId(1)].1);
    }
}
