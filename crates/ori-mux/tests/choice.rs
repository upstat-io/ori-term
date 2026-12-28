//! Several tabs chosen at once, one story each. A bar is told as `a* (b c*) d`, with the members
//! of a group in brackets and a star at what is chosen.

use ori_mux::*;

fn content(name: char) -> ContentId {
    ContentId(name as u64)
}

struct Story(Session);

impl Story {
    /// A window with these tabs, the one named after them active.
    fn new(tabs: &str, active: char) -> Self {
        let mut story = Self(Session::default());
        story.window(tabs);
        story.go(active);
        story
    }

    fn window(&mut self, tabs: &str) {
        for (at, tab) in tabs.chars().enumerate() {
            let place = if at == 0 { Place::NewWindow } else { Place::Bar(self.0.windows()[0].id(), at) };
            self.0.open(content(tab), place).unwrap();
        }
    }

    fn tab(&self, name: char) -> TabId {
        self.0.showing(content(name)).unwrap().1.tab
    }

    fn tabs(&self, names: &str) -> Vec<TabId> {
        names.chars().map(|n| self.tab(n)).collect()
    }

    fn home(&self, name: char) -> WindowId {
        self.0.showing(content(name)).unwrap().1.window
    }

    fn go(&mut self, name: char) {
        self.0.focus_tab(self.tab(name)).unwrap();
    }

    fn group(&mut self, tabs: &str) -> GroupId {
        self.0.make_group(&self.tabs(tabs), String::new(), None).unwrap().0
    }

    /// Chooses these beside the active one.
    fn choose(&mut self, names: &str) {
        self.tabs(names).into_iter().for_each(|t| self.0.choose(t).unwrap());
    }

    /// Moves all that are chosen, by the hold of one of them.
    fn carry(&mut self, name: char, place: Place) -> Result<Change, Refusal> {
        self.0.move_tabs(&self.0.held_with(self.tab(name)), place)
    }

    fn active(&self, name: char) -> char {
        Self::name(self.0.window(self.home(name)).unwrap().active())
    }

    fn name(tab: &Tab) -> char {
        char::from_u32(tab.root().panes()[0].content.0 as u32).unwrap()
    }

    /// The windows in the order they were opened.
    fn bars(&self) -> String {
        let mut windows: Vec<_> = self.0.windows().iter().collect();
        windows.sort_by_key(|w| w.id());
        let bar = |w: &&Window| {
            let runs = w.tabs().chunk_by(|a, b| a.group().is_some() && a.group() == b.group());
            let told = runs.map(|run| {
                let names: Vec<_> = run.iter().map(|t| format!("{}{}", Self::name(t), if w.is_chosen(t.id()) { "*" } else { "" })).collect();
                if run[0].group().is_some() { format!("({})", names.join(" ")) } else { names.join(" ") }
            });
            told.collect::<Vec<_>>().join(" ")
        };
        windows.iter().map(bar).collect::<Vec<_>>().join(" | ")
    }
}

#[test]
fn the_active_tab_belongs_to_every_choice_and_stays_active() {
    let mut s = Story::new("abcd", 'b');
    s.choose("d");
    assert_eq!((s.bars().as_str(), s.active('a')), ("a b* c d*", 'b'));
    s.choose("a");
    assert_eq!(s.bars(), "a* b* c d*");
    // It cannot be taken out, and the others can.
    s.choose("b");
    assert_eq!(s.bars(), "a* b* c d*");
    s.choose("a");
    assert_eq!(s.bars(), "a b* c d*");
    // One tab alone is no choice.
    s.choose("d");
    assert_eq!(s.bars(), "a b c d");
    assert!(!s.0.window(s.home('a')).unwrap().has_choice());
}

#[test]
fn a_range_goes_from_the_active_tab_either_way_and_takes_the_place_of_what_was_chosen() {
    let mut s = Story::new("abcde", 'c');
    s.choose("a");
    s.0.choose_through(s.tab('e')).unwrap();
    assert_eq!(s.bars(), "a b c* d* e*");
    s.0.choose_through(s.tab('b')).unwrap();
    assert_eq!(s.bars(), "a b* c* d e");
    s.0.choose_through(s.tab('c')).unwrap();
    assert_eq!(s.bars(), "a b c d e");
    assert_eq!(s.active('a'), 'c');
}

#[test]
fn what_is_folded_away_is_never_chosen() {
    let mut s = Story::new("abcde", 'a');
    let id = s.group("bcd");
    s.0.fold_group(id, true).unwrap();
    s.0.choose_through(s.tab('e')).unwrap();
    assert_eq!(s.bars(), "a* (b c d) e*");
    assert_eq!(s.0.choose(s.tab('c')), Err(Refusal::FoldedAway));
    assert_eq!(s.0.choose_through(s.tab('c')), Err(Refusal::FoldedAway));
    // Nor does it stay chosen once it is.
    s.0.fold_group(id, false).unwrap();
    s.choose("c");
    assert_eq!(s.bars(), "a* (b c* d) e*");
    s.0.fold_group(id, true).unwrap();
    assert_eq!(s.bars(), "a* (b c d) e*");
}

#[test]
fn a_choice_ends_with_a_tab_that_nobody_chose() {
    let mut s = Story::new("abcd", 'a');
    s.choose("bc");
    // Among the chosen one may go about.
    s.go('c');
    assert_eq!((s.bars().as_str(), s.active('a')), ("a* b* c* d", 'c'));
    s.go('d');
    assert_eq!(s.bars(), "a b c d");
    s.choose("a");
    assert!(s.0.end_choice(s.home('a')) && !s.0.end_choice(s.home('a')));
    assert_eq!(s.bars(), "a b c d");
}

#[test]
fn a_tab_that_closes_or_leaves_the_window_leaves_the_choice() {
    let mut s = Story::new("abcd", 'a');
    s.choose("bc");
    s.0.close(Part::Tab(s.tab('b'))).unwrap();
    assert_eq!(s.bars(), "a* c* d");
    s.0.rearrange(Part::Tab(s.tab('c')), Place::NewWindow).unwrap();
    assert_eq!(s.bars(), "a d | c");
    // The tab used before the active one was not chosen, so none is any more.
    let mut s = Story::new("abcd", 'd');
    s.go('a');
    s.choose("bc");
    s.0.close(Part::Tab(s.tab('a'))).unwrap();
    assert_eq!((s.bars().as_str(), s.active('b')), ("b c d", 'd'));
}

#[test]
fn chosen_tabs_move_side_by_side_in_their_order() {
    let mut s = Story::new("abcdef", 'e');
    s.choose("bc");
    s.carry('c', Place::Bar(s.home('a'), 6)).unwrap();
    assert_eq!((s.bars().as_str(), s.active('a')), ("a d f b* c* e*", 'e'));
    s.carry('e', Place::Bar(s.home('a'), 1)).unwrap();
    assert_eq!(s.bars(), "a b* c* e* d f");
    let before = s.0.clone();
    assert_eq!(s.carry('b', Place::Bar(s.home('a'), 2)), Err(Refusal::AlreadyThere));
    assert_eq!(s.carry('b', Place::Bar(s.home('a'), 9)), Err(Refusal::NoSuchPlace));
    assert_eq!(s.0, before);
    // One that is not chosen goes alone.
    s.carry('f', Place::Bar(s.home('a'), 0)).unwrap();
    assert_eq!(s.bars(), "f a b* c* e* d");
}

#[test]
fn chosen_tabs_go_into_a_group_and_out_of_it() {
    let mut s = Story::new("abcde", 'a');
    let id = s.group("cd");
    s.choose("e");
    s.carry('a', Place::Group(id, 1)).unwrap();
    assert_eq!(s.bars(), "b (c a* e* d)");
    s.carry('e', Place::Bar(s.home('a'), 0)).unwrap();
    assert_eq!(s.bars(), "a* e* b (c d)");
    s.0.add_to_group(&s.tabs("eca"), id).unwrap();
    assert_eq!(s.bars(), "b (c d a* e*)");
    assert_eq!(s.0.add_to_group(&s.tabs("ea"), id), Err(Refusal::AlreadyThere));
    s.0.leave_group(&s.tabs("bca")).unwrap();
    assert_eq!(s.bars(), "b (d e*) c a*");
    assert_eq!(s.0.leave_group(&s.tabs("ba")), Err(Refusal::AlreadyThere));
}

#[test]
fn tabs_leave_several_groups_at_once() {
    let mut s = Story::new("abcdef", 'f');
    s.group("abc");
    s.group("de");
    s.0.leave_group(&s.tabs("eab")).unwrap();
    assert_eq!(s.bars(), "(c) a b (d) e f");
}

#[test]
fn a_group_that_moves_as_a_whole_stays_one() {
    let mut s = Story::new("abcdef", 'a');
    let (one, other) = (s.group("bc"), s.group("ef"));
    s.0.name_group(one, "one".into()).unwrap();
    s.choose("bce");
    s.carry('b', Place::Bar(s.home('a'), 6)).unwrap();
    // Of the other one only a part goes, which leaves it.
    assert_eq!(s.bars(), "d (f) a* (b* c*) e*");
    s.carry('a', Place::NewWindow).unwrap();
    assert_eq!((s.bars().as_str(), s.active('b')), ("d (f) | a* (b* c*) e*", 'a'));
    assert_eq!((s.0.home_of(one).unwrap().id(), s.0.group(one).unwrap().name()), (s.home('a'), "one"));
    assert_eq!(s.carry('a', Place::NewWindow), Err(Refusal::AlreadyThere));
    s.carry('a', Place::Group(other, 0)).unwrap();
    assert_eq!(s.bars(), "d (a* b* c* e* f)");
    assert!(s.0.group(one).is_none());
}

#[test]
fn on_the_way_through_another_group_a_whole_one_is_not_lost() {
    let mut s = Story::new("abcde", 'a');
    let (own, other) = (s.group("ab"), s.group("de"));
    s.choose("bc");
    let (tabs, whole) = (s.0.held_with(s.tab('a')), s.0.whole_groups(&s.tabs("abc")));
    s.0.move_tabs_as(&tabs, &whole, Place::Group(other, 1)).unwrap();
    assert_eq!(s.bars(), "(d a* b* c* e)");
    s.0.move_tabs_as(&tabs, &whole, Place::Bar(s.home('a'), 5)).unwrap();
    assert_eq!(s.bars(), "(d e) (a* b*) c*");
    assert!(s.0.group(own).is_some());
}

#[test]
fn on_the_way_through_a_folded_group_the_choice_is_not_lost() {
    let mut s = Story::new("abcd", 'a');
    let id = s.group("cd");
    s.0.fold_group(id, true).unwrap();
    s.choose("b");
    let tabs = s.tabs("ab");
    s.0.move_tabs(&tabs, Place::Group(id, 2)).unwrap();
    s.0.choose_again(&tabs);
    assert_eq!(s.bars(), "(c d a b)");
    s.0.move_tabs(&tabs, Place::Bar(s.home('a'), 4)).unwrap();
    s.0.choose_again(&tabs);
    assert_eq!(s.bars(), "(c d) a* b*");
}

#[test]
fn a_group_does_not_swallow_what_moves_beside_it() {
    let mut s = Story::new("abcd", 'a');
    let own = s.group("ab");
    s.choose("bc");
    assert_eq!(s.carry('c', Place::Group(own, 1)), Err(Refusal::AlreadyThere));
    assert_eq!(s.bars(), "(a* b*) c* d");
}

#[test]
fn a_choice_goes_along_to_another_window() {
    let mut s = Story::new("abcd", 'b');
    s.window("xyz");
    s.choose("x");
    s.choose("c");
    assert_eq!(s.bars(), "a b* c* d | x* y z*");
    s.carry('c', Place::Bar(s.home('x'), 1)).unwrap();
    assert_eq!((s.bars().as_str(), s.active('x'), s.active('a')), ("a d | x b* c* y z", 'b', 'd'));
    // The window that lost all its tabs is gone.
    s.go('a');
    s.choose("d");
    s.carry('a', Place::Bar(s.home('x'), 0)).unwrap();
    assert_eq!(s.bars(), "a* d* x b c y z");
}

#[test]
fn once_in_another_window_nothing_is_chosen_any_more() {
    for new in [true, false] {
        let mut s = Story::new("abcd", 'b');
        s.window("xy");
        s.go('b');
        s.choose("c");
        let place = |s: &Story| if new { Place::NewWindow } else { Place::Bar(s.home('x'), 0) };
        let before = s.0.clone();
        // Along its own bar it stays.
        s.carry('b', Place::Bar(s.home('a'), 4)).unwrap();
        assert!(!s.0.end_choice_moved(s.tab('b'), &before));
        assert_eq!(s.bars(), "a d b* c* | x y");
        s.carry('b', place(&s)).unwrap();
        assert!(s.0.end_choice_moved(s.tab('b'), &before));
        assert!(!s.0.window(s.home('b')).unwrap().has_choice());
        // So the next one to close goes alone.
        let held = s.0.held_with(s.tab('b'));
        s.0.take_out_tabs(&held).unwrap();
        assert_eq!(s.bars(), if new { "a d | x y | c" } else { "a d | c x y" });
    }
}

#[test]
fn chosen_tabs_close_together_and_come_back_where_they_were() {
    let mut s = Story::new("abcdef", 'b');
    s.group("cd");
    let before = s.bars();
    s.choose("de");
    let closed = s.0.take_out_tabs(&s.tabs("ebd")).unwrap();
    assert_eq!((closed.len(), s.bars().as_str()), (3, "a (c) f"));
    closed.into_iter().rev().for_each(|c| drop(s.0.bring_back(c).unwrap()));
    assert_eq!(s.bars(), before);
    // With all its tabs a window goes as one, and what is in others goes tab by tab.
    s.window("xy");
    let closed = s.0.take_out_tabs(&s.tabs("xya")).unwrap();
    assert_eq!((closed.iter().filter(|c| c.is_window()).count(), closed.len()), (1, 2));
    assert_eq!(s.bars(), "b (c d) e f");
    closed.into_iter().rev().for_each(|c| drop(s.0.bring_back(c).unwrap()));
    assert_eq!(s.bars(), "a b (c d) e f | x y");
    let before = s.0.clone();
    assert_eq!(s.0.take_out_tabs(&[TabId(0)]), Err(Refusal::NoSuchPart));
    assert_eq!(s.0, before);
}

#[test]
fn a_choice_is_not_written_down() {
    let mut s = Story::new("abc", 'a');
    let before = SavedSession::from(&s.0);
    s.choose("bc");
    let saved = SavedSession::from(&s.0);
    assert_eq!(saved, before);
    assert!(Session::try_from(saved).unwrap().windows().iter().all(|w| !w.has_choice()));
}

#[test]
fn the_place_under_the_pointer_is_one_for_all_that_are_carried() {
    let mut s = Story::new("abcdef", 'a');
    let id = s.group("de");
    s.choose("b");
    let window = s.0.window(s.home('a')).unwrap();
    let area = Rect { x: 0, y: 0, width: 100, height: 200 };
    let rows: Vec<_> = window.rows().enumerate().map(|(at, row)| (row, Rect { y: at as i32 * 20, height: 20, ..area })).collect();
    let bar = Bar { window: window.id(), area, along: Axis::Column, rows: &rows };
    let at = |y| s.0.target_in_bar(Carried::Chosen(s.tab('b')), &bar, 5, y).map(|t| t.place);
    // The rows are a, b, c, the header, d, e and f.
    assert_eq!([at(45), at(55)], [Some(Place::Bar(window.id(), 2)), Some(Place::Bar(window.id(), 3))]);
    assert_eq!([at(75), at(95), at(135)], [Some(Place::Group(id, 0)), Some(Place::Group(id, 1)), Some(Place::Bar(window.id(), 6))]);
    assert_eq!(at(250), None);
}
