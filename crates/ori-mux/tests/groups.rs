//! Tabs in groups, one story each. A bar is told as `a (b c) d`, with the members of a group in
//! brackets.

use ori_mux::*;
use serde::{Deserialize, Serialize};

fn content(name: char) -> ContentId {
    ContentId(name as u64)
}

struct Story(Session);

impl Story {
    /// A window with these tabs, the last of them active.
    fn new(tabs: &str) -> Self {
        let mut story = Self(Session::default());
        story.window(tabs);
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

    fn home(&self, name: char) -> WindowId {
        self.0.showing(content(name)).unwrap().1.window
    }

    /// The group of a tab.
    fn group(&self, name: char) -> GroupId {
        self.0.tab(self.tab(name)).unwrap().group().unwrap()
    }

    fn make(&mut self, tabs: &str) -> GroupId {
        let tabs: Vec<_> = tabs.chars().map(|t| self.tab(t)).collect();
        self.0.make_group(&tabs, String::new(), None).unwrap().0
    }

    fn put(&mut self, name: char, place: Place) -> Result<Change, Refusal> {
        self.0.rearrange(Part::Tab(self.tab(name)), place)
    }

    fn close(&mut self, name: char) -> Closed {
        self.0.take_out(Part::Tab(self.tab(name))).unwrap().0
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
                let names: Vec<_> = run.iter().map(|t| Self::name(t).to_string()).collect();
                if run[0].group().is_some() { format!("({})", names.join(" ")) } else { names.join(" ") }
            });
            told.collect::<Vec<_>>().join(" ")
        };
        windows.iter().map(bar).collect::<Vec<_>>().join(" | ")
    }

    fn active(&self) -> char {
        Self::name(self.0.windows()[0].active())
    }

    fn shown(&self) -> String {
        self.0.windows()[0].shown().map(Self::name).collect()
    }
}

#[test]
fn chosen_tabs_gather_where_the_first_of_them_is() {
    let mut s = Story::new("abcde");
    let (id, change) = s.0.make_group(&[s.tab('d'), s.tab('b'), s.tab('d')], "work".into(), Some("red".into())).unwrap();
    assert_eq!(s.bars(), "a (b d) c e");
    let group = s.0.group(id).unwrap();
    assert_eq!((group.name(), group.color(), group.is_folded()), ("work", Some("red"), false));
    assert_eq!((change.groups.opened, s.active()), (vec![id], 'e'), "choosing tabs is not leaving the one that is active");
    // Out of a group, the new one stands after what is left of that.
    s.make("bc");
    assert_eq!(s.bars(), "a (d) (b c) e");
    let before = s.0.clone();
    s.window("x");
    for wrong in [vec![], vec![TabId(0)], vec![s.tab('a'), s.tab('x')]] {
        assert_eq!(s.0.make_group(&wrong, String::new(), None).map(|m| m.0), Err(Refusal::NoSuchPart));
    }
    assert_eq!(s.0.window(s.home('a')), before.window(s.home('a')));
}

#[test]
fn a_tab_comes_last_and_leaves_to_right_after_the_group() {
    let mut s = Story::new("abcd");
    let id = s.make("bc");
    s.0.add_to_group(&[s.tab('a')], id).unwrap();
    assert_eq!(s.bars(), "(b c a) d");
    assert_eq!(s.0.add_to_group(&[s.tab('a')], id), Err(Refusal::AlreadyThere));
    s.0.leave_group(&[s.tab('b')]).unwrap();
    assert_eq!((s.bars().as_str(), s.active()), ("(c a) b d", 'd'));
    assert_eq!(s.0.leave_group(&[s.tab('b')]), Err(Refusal::AlreadyThere));
    // The group goes with the last one.
    s.0.leave_group(&[s.tab('c')]).unwrap();
    let change = s.0.leave_group(&[s.tab('a')]).unwrap();
    assert_eq!((s.bars().as_str(), change.groups.closed), ("a c b d", vec![id]));
    assert_eq!(s.0.add_to_group(&[s.tab('d')], id), Err(Refusal::NoSuchGroup));
}

#[test]
fn a_group_is_named_colored_folded_and_dissolved() {
    let mut s = Story::new("abc");
    let id = s.make("ab");
    s.0.name_group(id, "servers".into()).unwrap();
    s.0.color_group(id, Some("#102030".into())).unwrap();
    s.0.fold_group(id, true).unwrap();
    s.0.color_tab(s.tab('a'), Some("blue".into())).unwrap();
    let group = s.0.group(id).unwrap();
    assert_eq!((group.name(), group.color(), group.is_folded()), ("servers", Some("#102030"), true));
    assert_eq!(s.0.tab(s.tab('a')).unwrap().color(), Some("blue"), "a tab keeps its own");
    let change = s.0.dissolve_group(id).unwrap();
    assert_eq!((s.bars().as_str(), change.groups.closed, change.tabs.closed.len()), ("a b c", vec![id], 0));
    let before = s.0.clone();
    assert_eq!(s.0.name_group(id, String::new()), Err(Refusal::NoSuchGroup));
    assert_eq!(s.0.color_group(id, None), Err(Refusal::NoSuchGroup));
    assert_eq!(s.0.fold_group(id, false), Err(Refusal::NoSuchGroup));
    assert_eq!(s.0.dissolve_group(id), Err(Refusal::NoSuchGroup));
    assert_eq!((&s.0, s.0.state()), (&before, before.state()));
}

#[test]
fn what_opens_between_two_members_joins_and_at_the_end_of_the_bar_does_not() {
    let mut s = Story::new("abc");
    let id = s.make("bc");
    let window = s.home('a');
    s.0.open(content('d'), Place::Bar(window, 3)).unwrap();
    s.0.open(content('e'), Place::Bar(window, 2)).unwrap();
    s.0.open(content('f'), Place::Bar(window, 1)).unwrap();
    assert_eq!(s.bars(), "a f (b e c) d");
    // Where both are possible the place says which.
    s.0.open(content('g'), Place::Group(id, 3)).unwrap();
    s.0.open(content('h'), Place::Group(id, 0)).unwrap();
    assert_eq!(s.bars(), "a f (h b e c g) d");
    let members: Vec<_> = s.0.home_of(id).unwrap().members(id).iter().map(Story::name).collect();
    assert_eq!(members, ['h', 'b', 'e', 'c', 'g']);
    let before = s.0.clone();
    assert_eq!(s.0.open(content('i'), Place::Group(id, 6)).map(|o| o.1), Err(Refusal::NoSuchPlace));
    assert_eq!(s.0.open(content('i'), Place::Group(GroupId(0), 0)).map(|o| o.1), Err(Refusal::NoSuchGroup));
    assert_eq!(s.0, before);
}

#[test]
fn a_tab_is_dropped_into_out_of_and_between_groups() {
    let mut s = Story::new("abcdef");
    let (one, two) = (s.make("bc"), s.make("de"));
    let window = s.home('a');
    s.put('a', Place::Group(one, 1)).unwrap();
    assert_eq!(s.bars(), "(b a c) (d e) f");
    // Out and into the next one in one movement.
    s.put('a', Place::Bar(window, 4)).unwrap();
    assert_eq!(s.bars(), "(b c) (d a e) f");
    // The gap between two groups that touch is in neither.
    s.put('a', Place::Bar(window, 2)).unwrap();
    assert_eq!(s.bars(), "(b c) a (d e) f");
    // At its own place, but in or out.
    s.put('a', Place::Group(one, 2)).unwrap();
    assert_eq!(s.bars(), "(b c a) (d e) f");
    assert_eq!(s.put('a', Place::Group(one, 3)), Err(Refusal::AlreadyThere));
    assert_eq!(s.put('a', Place::Group(one, 2)), Err(Refusal::AlreadyThere));
    assert_eq!(s.put('c', Place::Bar(window, 1)), Err(Refusal::AlreadyThere), "next to itself is still between two members");
    s.put('b', Place::Group(one, 3)).unwrap();
    assert_eq!(s.bars(), "(c a b) (d e) f");
    s.put('b', Place::Bar(window, 3)).unwrap();
    assert_eq!(s.bars(), "(c a) b (d e) f");
    // One that is torn off leaves its group, and the rest stays.
    s.put('d', Place::NewWindow).unwrap();
    assert_eq!(s.bars(), "(c a) b (e) f | d");
    assert_eq!(s.put('e', Place::Group(two, 1)), Err(Refusal::AlreadyThere));
    // A pane too goes into a group as a tab.
    s.put('f', Place::Beside(s.0.showing(content('b')).unwrap().0.id, Side::Right)).unwrap();
    let pane = s.0.showing(content('f')).unwrap().0.id;
    s.0.rearrange(Part::Pane(pane), Place::Group(two, 1)).unwrap();
    assert_eq!(s.bars(), "(c a) b (e f) | d");
}

#[test]
fn a_whole_group_moves_along_the_bar_and_jumps_over_others() {
    let mut s = Story::new("abcdefg");
    let (one, two) = (s.make("ab"), s.make("cde"));
    let window = s.home('a');
    // Into the first half of another means before it, which is where it is.
    assert_eq!(s.0.move_group(one, Place::Bar(window, 3)), Err(Refusal::AlreadyThere));
    s.0.move_group(one, Place::Bar(window, 4)).unwrap();
    assert_eq!((s.bars().as_str(), s.active()), ("(c d e) (a b) f g", 'g'));
    assert_eq!(s.0.window(window).unwrap().groups().iter().map(Group::id).collect::<Vec<_>>(), [two, one], "groups are in the order of the bar");
    s.0.move_group(two, Place::Bar(window, 7)).unwrap();
    assert_eq!(s.bars(), "(a b) f g (c d e)");
    let before = s.0.clone();
    for (place, why) in [(Place::Bar(window, 4), Refusal::AlreadyThere), (Place::Bar(window, 8), Refusal::NoSuchPlace), (Place::Bar(WindowId(0), 0), Refusal::NoSuchPlace), (Place::Group(one, 1), Refusal::NoSuchPlace)] {
        assert_eq!(s.0.move_group(two, place), Err(why), "{place:?}");
    }
    assert_eq!(s.0.move_group(GroupId(0), Place::NewWindow), Err(Refusal::NoSuchGroup));
    assert_eq!(s.0, before);
}

/// Warp 14152: a group could not be dragged to another window.
#[test]
fn a_whole_group_goes_to_another_window_and_into_one_of_its_own() {
    let mut s = Story::new("abcd");
    let id = s.make("bc");
    s.0.name_group(id, "work".into()).unwrap();
    s.0.fold_group(id, true).unwrap();
    s.0.focus_tab(s.tab('b')).unwrap();
    s.0.focus_tab(s.tab('c')).unwrap();
    s.0.focus_tab(s.tab('a')).unwrap();
    let from = s.home('a');
    let change = s.0.move_group(id, Place::NewWindow).unwrap();
    assert_eq!((s.bars().as_str(), s.active()), ("a d | (b c)", 'c'));
    assert_eq!(change.groups.moved, [(id, from, s.home('b'))]);
    assert_eq!((change.tabs.moved.len(), change.tabs.closed.len(), change.windows.opened.len()), (2, 0, 1));
    assert_eq!(s.0.move_group(id, Place::NewWindow), Err(Refusal::AlreadyThere), "it has one already");
    let group = s.0.group(id).unwrap();
    assert_eq!((group.name(), group.is_folded()), ("work", true));
    let change = s.0.move_group(id, Place::Bar(from, 1)).unwrap();
    assert_eq!((s.bars().as_str(), change.windows.closed.len()), ("a (b c) d", 1));
}

/// Warp 14152, a comment there: a drop closed the wrong tab when a shell ended during the drag.
#[test]
fn what_is_dragged_is_known_by_itself_and_not_by_its_number() {
    let mut s = Story::new("abcde");
    let id = s.make("bcd");
    s.0.close(Part::Tab(s.tab('b'))).unwrap();
    let change = s.0.move_group(id, Place::NewWindow).unwrap();
    assert_eq!((s.bars().as_str(), change.tabs.closed.len()), ("a e | (c d)", 0));
    let gone = s.tab('c');
    s.0.close(Part::Tab(gone)).unwrap();
    assert_eq!(s.0.rearrange(Part::Tab(gone), Place::Group(id, 0)), Err(Refusal::NoSuchPart));
    s.0.close(Part::Tab(s.tab('d'))).unwrap();
    let before = s.0.clone();
    assert_eq!(s.0.move_group(id, Place::Bar(s.home('a'), 0)), Err(Refusal::NoSuchGroup));
    assert_eq!(s.0, before, "the others are unharmed");
}

#[test]
fn a_closed_tab_comes_back_to_its_group_or_with_it() {
    let mut s = Story::new("abcd");
    let id = s.make("bc");
    s.0.name_group(id, "work".into()).unwrap();
    let before = s.0.clone();
    let c = s.close('c');
    s.0.name_group(id, "later".into()).unwrap();
    s.0.bring_back(c).unwrap();
    assert_eq!((s.bars().as_str(), s.0.group(id).unwrap().name()), ("a (b c) d", "later"));
    s.0.name_group(id, "work".into()).unwrap();

    let (b, c) = (s.close('b'), s.close('c'));
    assert_eq!((s.bars().as_str(), s.0.group(id)), ("a d", None));
    let mut other = Story(s.0.clone());
    assert_eq!(s.0.bring_back(c.clone()).unwrap().groups.opened, [id]);
    s.0.bring_back(b.clone()).unwrap();
    assert_eq!((s.0.windows()[0].tabs(), s.0.windows()[0].groups()), (before.windows()[0].tabs(), before.windows()[0].groups()));
    // The first one alone finds no group and brings it back as well.
    other.0.bring_back(b).unwrap();
    assert_eq!((other.bars().as_str(), other.0.group(id).unwrap().name()), ("a (b) d", "work"));
    other.0.bring_back(c).unwrap();
    assert_eq!(other.0.home_of(id).unwrap().groups().len(), 1);

    // To wherever the group is now, though its window is gone.
    let mut s = Story::new("abc");
    let id = s.make("ab");
    let a = s.close('a');
    s.0.move_group(id, Place::NewWindow).unwrap();
    s.0.close_window(s.home('c')).unwrap();
    s.0.bring_back(a).unwrap();
    assert_eq!(s.bars(), "(a b)");
}

#[test]
fn a_closed_tab_that_was_in_no_group_comes_back_to_none() {
    let mut s = Story::new("abc");
    let b = s.close('b');
    s.make("ac");
    s.0.bring_back(b).unwrap();
    assert_eq!(s.bars(), "(a c) b");
}

#[test]
fn a_closed_window_comes_back_with_its_groups_and_never_shares_one() {
    let mut s = Story::new("abc");
    let id = s.make("ab");
    let (window, _) = s.0.take_out_window(s.home('a')).unwrap();
    s.0.bring_back(window).unwrap();
    assert_eq!((s.bars().as_str(), s.group('a')), ("(a b) c", id));
    // One closed before the window brings the group back elsewhere first.
    let a = s.close('a');
    let (window, _) = s.0.take_out_window(s.home('b')).unwrap();
    s.0.bring_back(a).unwrap();
    s.0.bring_back(window).unwrap();
    assert_eq!(s.bars(), "(a) | (b) c");
    assert_eq!(s.group('a'), id);
    assert_ne!(s.group('b'), id);
}

#[test]
fn a_folded_group_shows_only_the_active_tab() {
    let mut s = Story::new("abcde");
    let (one, two) = (s.make("bc"), s.make("d"));
    s.0.fold_group(one, true).unwrap();
    s.0.fold_group(two, true).unwrap();
    assert_eq!(s.shown(), "ae");
    let (a, e) = (s.tab('a'), s.tab('e'));
    assert_eq!(s.0.windows()[0].rows().collect::<Vec<_>>(), [Row::Tab(a), Row::Header(one), Row::Header(two), Row::Tab(e)]);
    s.0.focus_tab(s.tab('c')).unwrap();
    assert_eq!((s.shown().as_str(), s.0.group(one).unwrap().is_folded()), ("ace", true));
    assert_eq!(s.0.windows()[0].rows().collect::<Vec<_>>(), [Row::Tab(a), Row::Header(one), Row::Tab(s.tab('c')), Row::Header(two), Row::Tab(e)]);
    s.0.fold_group(one, false).unwrap();
    assert_eq!(s.shown(), "abce");
    let plain = Story::new("abc");
    assert_eq!((plain.shown().as_str(), plain.0.windows()[0].rows().count()), ("abc", 3));
}

/// A list at the side, with each row ten pixels high.
fn rows(window: &Window) -> Vec<(Row, Rect)> {
    window.rows().enumerate().map(|(at, row)| (row, Rect { x: 0, y: at as i32 * 10, width: 100, height: 10 })).collect()
}

#[test]
fn the_place_under_the_pointer_says_in_or_out() {
    let mut s = Story::new("abcdef");
    let (one, two) = (s.make("bc"), s.make("de"));
    s.window("x");
    let id = s.home('a');
    // a, one, b, c, two, d, e, f
    let rows = rows(s.0.window(id).unwrap());
    let bar = Bar { window: id, area: Rect { x: 0, y: 0, width: 100, height: 200 }, along: Axis::Column, rows: &rows };
    let before = s.0.clone();
    let at = |carried, y| s.0.target_in_bar(carried, &bar, 50, y).map(|t| {
        assert_eq!((t.outline.x, t.outline.width, t.outline.height), (0, 100, 0));
        (t.place, t.outline.y)
    });
    let tab = Carried::Part(Part::Tab(s.tab('x')));
    for (y, place, line) in [
        (4, Place::Bar(id, 0), 0),
        (5, Place::Bar(id, 1), 10),
        (14, Place::Bar(id, 1), 10),
        // On the header of an open group it goes first.
        (15, Place::Group(one, 0), 20),
        (20, Place::Group(one, 0), 20),
        (25, Place::Group(one, 1), 30),
        (34, Place::Group(one, 1), 30),
        (39, Place::Group(one, 2), 40),
        // Between two groups that touch.
        (40, Place::Bar(id, 3), 40),
        (45, Place::Group(two, 0), 50),
        (69, Place::Group(two, 2), 70),
        (70, Place::Bar(id, 5), 70),
        (150, Place::Bar(id, 6), 80),
    ] {
        assert_eq!(at(tab, y), Some((place, line)), "at {y}");
    }
    assert_eq!(at(tab, 200), None);
    // A tab over its own row stays in its group.
    assert_eq!(at(Carried::Part(Part::Tab(s.tab('b'))), 20), Some((Place::Group(one, 0), 20)));
    // Pulled back over its header, the first member stays until it is out.
    let first = Carried::Part(Part::Tab(s.tab('b')));
    assert_eq!([at(first, 15), at(first, 14)], [Some((Place::Group(one, 0), 20)), Some((Place::Bar(id, 1), 10))]);
    // A whole group goes to the nearer side of another.
    let group = Carried::Group(one);
    assert_eq!([at(group, 0), at(group, 9)], [Some((Place::Bar(id, 0), 0)), Some((Place::Bar(id, 1), 10))]);
    assert_eq!([at(group, 54), at(group, 55)], [Some((Place::Bar(id, 3), 40)), Some((Place::Bar(id, 5), 70))]);
    assert_eq!(at(Carried::Group(GroupId(0)), 0), None);
    assert_eq!(s.0, before);
}

#[test]
fn the_place_under_the_pointer_counts_what_is_folded_away() {
    let mut s = Story::new("abcde");
    let one = s.make("bcd");
    s.0.fold_group(one, true).unwrap();
    s.0.focus_tab(s.tab('b')).unwrap();
    s.window("x");
    let id = s.home('a');
    // a, one, b, e
    let mut shown = rows(s.0.window(id).unwrap());
    let place = |rows: &[(Row, Rect)], y| {
        let bar = Bar { window: id, area: Rect { x: 0, y: 0, width: 100, height: 200 }, along: Axis::Column, rows };
        s.0.target_in_bar(Carried::Part(Part::Tab(s.tab('x'))), &bar, 50, y).unwrap().place
    };
    assert_eq!([place(&shown, 19), place(&shown, 29), place(&shown, 30)], [Place::Group(one, 3), Place::Group(one, 1), Place::Bar(id, 4)]);
    // With the group at the end of what shows, after it means after all of it.
    shown.truncate(3);
    assert_eq!(place(&shown, 50), Place::Bar(id, 4));
    shown.truncate(2);
    assert_eq!(place(&shown, 50), Place::Bar(id, 4));
    assert_eq!(place(&[], 50), Place::Bar(id, 5));
}

/// What an app writes of a pane, with room for the group of its tab.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct Was {
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    group: Option<SavedGroup>,
}

/// As an app writes it.
fn written(session: &Session) -> String {
    let groups = session.saved_groups();
    let of = |c: ContentId| groups.iter().find(|g| g.0 == c).map(|g| g.1.clone());
    let title = |c: ContentId| char::from_u32(c.0 as u32).unwrap().to_string();
    serde_json::to_string(&SavedSession::from(session).map(|c| Was { title: title(c), group: of(c) })).unwrap()
}

/// As an app opens it, beside what is open.
fn open(session: &mut Session, text: &str, first: u64) {
    let read: SavedSession<Was> = serde_json::from_str(text).unwrap();
    let mut groups = Vec::new();
    let saved = read.map(|was| {
        let content = ContentId(was.title.chars().next().unwrap() as u64 + first);
        groups.extend(was.group.map(|g| (content, g)));
        content
    });
    session.open_windows(saved).unwrap();
    session.regroup(&groups).unwrap();
}

/// Warp 16027 (the tabs forget their group), 16196 (folding is lost), 14860 (all groups are
/// lost at the end) and 13898 (saved layouts drop them). A file is all that is left of a session
/// here, whoever writes it, so one test holds them all.
#[test]
fn groups_come_back_from_a_file_with_name_color_and_folding() {
    let mut s = Story::new("abcdef");
    let (one, two) = (s.make("bc"), s.make("ef"));
    s.0.name_group(one, "work \"1\"".into()).unwrap();
    s.0.color_group(one, Some("red".into())).unwrap();
    s.0.fold_group(two, true).unwrap();
    s.0.open(content('p'), Place::Beside(s.0.showing(content('b')).unwrap().0.id, Side::Left)).unwrap();
    s.window("xy");
    s.make("xy");
    let text = written(&s.0);
    let mut again = Story(Session::default());
    open(&mut again.0, &text, 0);
    assert_eq!(again.bars().replace('p', "b"), "(x y) | a (b c) d (e f)");
    let told = |s: &Session| s.windows().iter().flat_map(|w| w.groups()).map(|g| (g.name().to_string(), g.color().map(String::from), g.is_folded())).collect::<Vec<_>>();
    assert_eq!(told(&again.0), told(&s.0));
    assert_eq!(told(&again.0)[1..], [("work \"1\"".into(), Some("red".into()), false), (String::new(), None, true)]);
    assert_eq!((again.active(), again.0.windows().len()), ('y', 2));
}

#[test]
fn an_older_version_passes_over_the_groups_and_keeps_all_tabs() {
    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Before {
        title: String,
    }
    let mut s = Story::new("abc");
    s.make("ab");
    let text = written(&s.0);
    assert!(text.contains(r#""group":{"id":"#), "{text}");
    let old: SavedSession<Before> = serde_json::from_str(&text).unwrap();
    assert_eq!(old.contents().iter().map(|b| b.title.as_str()).collect::<String>(), "abc");
    // And nothing is written where there is no group.
    assert!(!written(&Story::new("abc").0).contains("group"));
}

#[test]
fn the_same_file_opened_twice_makes_two_groups() {
    let mut s = Story::new("abc");
    s.make("ab");
    let text = written(&s.0);
    let mut both = Session::default();
    open(&mut both, &text, 0);
    open(&mut both, &text, 100);
    let mut ids: Vec<_> = both.windows().iter().flat_map(|w| w.groups()).map(Group::id).collect();
    assert_eq!((ids.len(), both.windows().iter().map(|w| w.tabs().len()).collect::<Vec<_>>()), (2, vec![3, 3]));
    ids.dedup();
    assert_eq!(ids.len(), 2);

    // The same as tabs of a window that is open.
    let mut s = Story::new("abcd");
    let home = s.make("ab");
    let saved = s.0.saved_groups();
    let window = s.home('a');
    let mut new = Vec::new();
    for (at, (old, group)) in saved.into_iter().enumerate() {
        let tab = SavedTab { root: SavedNode::Pane(ContentId(old.0 + 20)), floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] };
        s.0.open_saved(tab, Place::Bar(window, 4 + at)).unwrap();
        new.push((ContentId(old.0 + 20), group));
    }
    s.0.regroup(&new).unwrap();
    assert_eq!(s.bars(), "(a b) c d (u v)");
    assert_eq!(s.group('a'), home);
}

#[test]
fn the_first_member_in_a_file_decides_and_the_others_come_to_it() {
    let mut s = Story::new("abcde");
    let group = |id, name: &str, folded| SavedGroup { id, name: name.into(), color: None, folded };
    let said = [(content('d'), group(1, "last", true)), (content('b'), group(1, "first", false)), (content('c'), group(2, "", true)), (content('z'), group(1, "nobody", true))];
    s.0.regroup(&said).unwrap();
    assert_eq!(s.bars(), "a (b d) (c) e");
    let told: Vec<_> = s.0.windows()[0].groups().iter().map(|g| (g.name(), g.is_folded())).collect();
    assert_eq!(told, [("first", false), ("", true)]);
    // The same number in two windows is two groups.
    let mut s = Story::new("ab");
    s.window("xy");
    s.0.regroup(&"abxy".chars().map(|c| (content(c), group(1, "", false))).collect::<Vec<_>>()).unwrap();
    assert_eq!(s.bars(), "(a b) | (x y)");
    assert_ne!(s.group('a'), s.group('x'));
}
