//! What a person can do with panes, tabs and windows, one story each.

use ori_mux::*;

fn content(name: &str) -> ContentId {
    ContentId(name.bytes().fold(0, |n, b| n << 8 | u64::from(b)))
}

fn name(content: ContentId) -> String {
    content.0.to_be_bytes().iter().filter(|b| **b != 0).map(|b| *b as char).collect()
}

const CELL: Size = Size { width: 1, height: 1 };
const FRAME: Frame =
    Frame { area: Rect { x: 0, y: 36, width: 1202, height: 802 }, divider: 2, smallest: Size { width: 40, height: 20 }, cell: CELL, inset: Size { width: 0, height: 0 } };

/// A session told by the names of its contents.
#[derive(Default)]
struct Story(Session);

impl Story {
    /// Opens a window with one pane.
    fn new(first: &str) -> Self {
        let mut story = Self::default();
        story.window(first);
        story
    }

    fn window(&mut self, pane: &str) {
        self.0.open(content(pane), Place::NewWindow).unwrap();
    }

    /// Opens a tab at the end of the bar of another pane's window.
    fn tab(&mut self, beside: &str, pane: &str) {
        let window = self.spot(beside).window;
        let end = self.0.window(window).unwrap().tabs().len();
        self.0.open(content(pane), Place::Bar(window, end)).unwrap();
    }

    fn split(&mut self, from: &str, side: Side, pane: &str) {
        self.0.open(content(pane), Place::Beside(self.pane(from), side)).unwrap();
    }

    fn pane(&self, wanted: &str) -> PaneId {
        self.0.panes().find(|(p, _)| p.content == content(wanted)).unwrap_or_else(|| panic!("no pane {wanted}")).0.id
    }

    fn part(&self, pane: &str) -> Part {
        Part::Pane(self.pane(pane))
    }

    fn spot(&self, pane: &str) -> Spot {
        self.0.spot(self.pane(pane)).unwrap()
    }

    fn whole_tab(&self, pane: &str) -> Part {
        Part::Tab(self.spot(pane).tab)
    }

    fn tab_of(&self, pane: &str) -> &Tab {
        self.0.tab(self.spot(pane).tab).unwrap()
    }

    fn put(&mut self, part: Part, place: Place) -> Change {
        self.0.rearrange(part, place).unwrap()
    }

    fn focused(&self) -> String {
        let id = self.0.focused().unwrap();
        name(self.0.panes().find(|(p, _)| p.id == id).unwrap().0.content)
    }

    fn size(&self, pane: &str) -> (u32, u32) {
        let rect = self.tab_of(pane).layout(&FRAME).pane(self.pane(pane)).unwrap();
        (rect.width, rect.height)
    }

    /// Windows in the order they were opened: `[tab, tab]`, where a row is
    /// `(a b)` and a column `(a / b)`.
    fn picture(&self) -> String {
        fn draw(node: &Node) -> String {
            match node {
                Node::Pane(pane) => name(pane.content),
                Node::Split(split) => {
                    let between = if split.axis() == Axis::Row { " " } else { " / " };
                    format!("({})", split.children().map(|(_, n)| draw(n)).collect::<Vec<_>>().join(between))
                }
            }
        }
        let mut windows: Vec<_> = self.0.windows().iter().collect();
        windows.sort_by_key(|w| w.id());
        windows.iter().map(|w| format!("[{}]", w.tabs().iter().map(|t| draw(t.root())).collect::<Vec<_>>().join(", "))).collect()
    }
}

#[test]
fn drag_a_pane_beside_another() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Right, "c");
    let before = s.0.panes().map(|(p, _)| p).collect::<Vec<_>>();
    let change = s.put(s.part("a"), Place::Beside(s.pane("c"), Side::Bottom));
    assert_eq!(s.picture(), "[(b (c / a))]");
    assert_eq!(s.focused(), "a");
    assert!(change.panes.moved.is_empty() && change.panes.opened.is_empty() && change.panes.closed.is_empty());
    // The same ids name the same contents, so nothing behind them can tell.
    let mut after = s.0.panes().map(|(p, _)| p).collect::<Vec<_>>();
    after.sort();
    assert_eq!(after, before);
}

#[test]
fn drag_a_pane_to_the_edge_of_the_tab() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Bottom, "c");
    s.put(s.part("b"), Place::Edge(s.spot("a").tab, Side::Bottom));
    assert_eq!(s.picture(), "[((a c) / b)]");
    assert_eq!(s.size("b"), (1202, 400));
}

#[test]
fn drag_a_pane_onto_a_tab_bar() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.tab("a", "c");
    let home = s.spot("a");
    let change = s.put(s.part("b"), Place::Bar(home.window, 1));
    assert_eq!(s.picture(), "[a, b, c]");
    let now = s.spot("b");
    assert_eq!(change.tabs.opened, [now.tab]);
    assert_eq!(change.panes.moved.iter().map(|m| (m.0.id, m.1, m.2)).collect::<Vec<_>>(), [(s.pane("b"), home, now)]);
}

#[test]
fn drag_a_pane_out_into_a_window() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    let change = s.put(s.part("b"), Place::NewWindow);
    assert_eq!(s.picture(), "[a][b]");
    assert_eq!((change.windows.opened, s.focused().as_str()), (vec![s.spot("b").window], "b"));
}

#[test]
fn drag_a_whole_split_somewhere_else() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Bottom, "c");
    s.tab("a", "d");
    let Node::Split(row) = s.tab_of("a").root() else { panic!() };
    let Some((_, Node::Split(column))) = row.children().last() else { panic!() };
    s.put(Part::Split(column.id()), Place::Beside(s.pane("d"), Side::Top));
    assert_eq!(s.picture(), "[a, (b / c / d)]");
}

#[test]
fn drop_a_pane_on_the_middle_of_another_to_swap() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Bottom, "c");
    s.put(s.part("a"), Place::Swap(s.pane("c")));
    assert_eq!(s.picture(), "[(c (b / a))]");
    // Between windows too, and focus stays with the pane that was dragged.
    s.window("d");
    s.put(s.part("d"), Place::Swap(s.pane("b")));
    assert_eq!(s.picture(), "[(c (d / a))][b]");
    assert_eq!(s.focused(), "d");
}

#[test]
fn pull_a_tab_off_into_a_window_and_drop_it_back() {
    let mut s = Story::new("a");
    s.tab("a", "b");
    s.split("b", Side::Right, "c");
    let tab = s.whole_tab("b");
    let change = s.put(tab, Place::NewWindow);
    assert_eq!(s.picture(), "[a][(b c)]");
    // It is still the same tab, with all its panes.
    assert_eq!((s.whole_tab("b"), change.tabs.moved.len(), change.panes.moved.len()), (tab, 1, 2));
    let left = s.spot("b").window;
    let change = s.put(tab, Place::Bar(s.spot("a").window, 0));
    assert_eq!(s.picture(), "[(b c), a]");
    assert_eq!(change.windows.closed, [left]);
}

#[test]
fn drop_a_tab_into_the_splits_of_another() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.tab("a", "c");
    s.split("c", Side::Bottom, "d");
    let tab = s.spot("c").tab;
    let change = s.put(Part::Tab(tab), Place::Beside(s.pane("b"), Side::Right));
    assert_eq!(s.picture(), "[(a b (c / d))]");
    assert_eq!(change.tabs.closed, [tab]);
}

#[test]
fn drag_a_tab_along_its_own_bar() {
    let mut s = Story::new("a");
    s.tab("a", "b");
    s.tab("a", "c");
    let window = s.spot("a").window;
    // The gaps are those on the screen, where the dragged tab still is.
    s.put(s.whole_tab("a"), Place::Bar(window, 2));
    assert_eq!(s.picture(), "[b, a, c]");
    let before = s.0.clone();
    for gap in [1, 2] {
        assert_eq!(s.0.rearrange(s.whole_tab("a"), Place::Bar(window, gap)), Err(Refusal::AlreadyThere));
    }
    assert_eq!(s.0, before);
}

#[test]
fn a_move_that_cannot_be_changes_nothing() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    let (a, b, spot) = (s.pane("a"), s.pane("b"), s.spot("a"));
    let tab = Part::Tab(spot.tab);
    let before = s.0.clone();
    for (part, place, why) in [
        (Part::Pane(a), Place::Beside(a, Side::Left), Refusal::IntoItself),
        (Part::Pane(a), Place::Swap(a), Refusal::IntoItself),
        (Part::Pane(b), Place::Beside(a, Side::Right), Refusal::AlreadyThere),
        (Part::Pane(b), Place::Edge(spot.tab, Side::Right), Refusal::AlreadyThere),
        (tab, Place::Beside(a, Side::Left), Refusal::IntoItself),
        (tab, Place::Edge(spot.tab, Side::Left), Refusal::IntoItself),
        (tab, Place::NewWindow, Refusal::AlreadyThere),
        (tab, Place::Bar(spot.window, 1), Refusal::AlreadyThere),
        (tab, Place::Bar(spot.window, 2), Refusal::NoSuchPlace),
        (tab, Place::Bar(WindowId(999), 0), Refusal::NoSuchPlace),
        (Part::Pane(PaneId(999)), Place::NewWindow, Refusal::NoSuchPart),
        (Part::Pane(a), Place::Beside(PaneId(999), Side::Left), Refusal::NoSuchPlace),
    ] {
        assert_eq!(s.0.rearrange(part, place), Err(why), "{part:?} {place:?}");
        assert_eq!(s.0, before);
    }
}

#[test]
fn the_only_pane_of_a_window_can_go_into_another() {
    let mut s = Story::new("a");
    s.window("b");
    let empty = s.spot("b");
    let change = s.put(s.part("b"), Place::Beside(s.pane("a"), Side::Left));
    assert_eq!(s.picture(), "[(b a)]");
    assert_eq!((change.windows.closed, change.tabs.closed), (vec![empty.window], vec![empty.tab]));
}

#[test]
fn a_preview_is_the_result() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.window("c");
    let window = s.spot("a").window;
    let bar = Rect { x: 0, y: 0, width: 1202, height: 36 };
    let view = View { window, bar, along: Axis::Row, tabs: &[Rect { width: 120, ..bar }], frame: FRAME };
    let before = s.0.clone();
    let target = s.0.target(s.part("c"), &view, 900, 800).unwrap();
    assert_eq!(s.0, before);
    let mut shown = s.0.clone();
    let expected = shown.rearrange(s.part("c"), target.place).unwrap();
    assert_eq!(s.put(s.part("c"), target.place), expected);
    assert_eq!(s.0, shown);
    assert_eq!(s.tab_of("c").layout(&FRAME).pane(s.pane("c")), Some(target.outline));
}

#[test]
fn closing_returns_to_what_was_used_before() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Right, "c");
    s.0.focus_pane(s.pane("a")).unwrap();
    s.0.focus_pane(s.pane("c")).unwrap();
    s.0.close(s.part("c")).unwrap();
    assert_eq!(s.focused(), "a");
    s.tab("a", "d");
    s.tab("a", "e");
    s.0.focus_tab(s.spot("a").tab).unwrap();
    s.0.focus_tab(s.spot("e").tab).unwrap();
    let change = s.0.close(s.part("e")).unwrap();
    assert_eq!((s.focused().as_str(), change.panes.closed.len()), ("a", 1));
    let window = s.spot("a").window;
    assert_eq!(s.0.close_window(window).unwrap().panes.closed.len(), 3);
    assert_eq!(s.0.focused(), None);
}

#[test]
fn going_there_and_back_returns_to_the_same_pane() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("a", Side::Bottom, "c");
    s.split("b", Side::Bottom, "d");
    let go = |s: &mut Story, side| {
        let next = s.0.windows()[0].active().neighbour(side, &FRAME).unwrap();
        s.0.focus_pane(next).unwrap();
        s.focused()
    };
    // Across a grid the pane level with this one is meant, whichever came first.
    s.0.focus_pane(s.pane("b")).unwrap();
    assert_eq!(go(&mut s, Side::Left), "a");
    // Where several panes are level, the one used last is meant.
    s.0.close(s.part("c")).unwrap();
    s.0.focus_pane(s.pane("d")).unwrap();
    assert_eq!([go(&mut s, Side::Left), go(&mut s, Side::Right)], ["a", "d"]);
}

#[test]
fn zoom_follows_focus_and_ends_when_a_pane_comes_or_goes() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    let id = s.0.windows()[0].active().layout(&FRAME).dividers[0].id;
    s.0.move_divider(id, 300, &FRAME).unwrap();
    let tab = s.spot("a").tab;
    assert_eq!(s.0.toggle_zoom(tab), Ok(true));
    assert_eq!(s.size("b"), (1202, 802));
    s.0.focus_pane(s.pane("a")).unwrap();
    assert_eq!(s.size("a"), (1202, 802));
    // Nothing on show could be resized.
    assert_eq!(s.0.nudge(s.pane("a"), Side::Right, 10, &FRAME), Err(Refusal::NoSuchPlace));
    // Unzooming brings back the sizes that were set.
    assert_eq!(s.0.toggle_zoom(tab), Ok(false));
    assert_eq!(s.size("a"), (300, 802));
    // Swapping keeps the zoom, on the pane that was dragged.
    s.0.toggle_zoom(tab).unwrap();
    s.put(s.part("b"), Place::Swap(s.pane("a")));
    assert!(s.tab_of("b").is_zoomed());
    // A new pane is never hidden behind a zoomed one.
    s.split("b", Side::Right, "c");
    assert!(!s.tab_of("c").is_zoomed());
    // Closing a zoomed pane shows the others.
    s.0.toggle_zoom(tab).unwrap();
    s.0.close(s.part("c")).unwrap();
    assert_eq!(s.tab_of("a").layout(&FRAME).panes.len(), 2);
    s.0.close(s.part("a")).unwrap();
    assert_eq!(s.0.toggle_zoom(tab), Ok(false));
}

#[test]
fn split_again_and_again_and_even_it_out() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Right, "c");
    s.split("c", Side::Right, "d");
    s.split("a", Side::Bottom, "e");
    s.split("e", Side::Bottom, "f");
    // One row of four, not four levels.
    assert_eq!(s.picture(), "[((a / e / f) b c d)]");
    s.0.equalise(s.part("d")).unwrap();
    assert_eq!(["a", "b", "c", "d"].map(|p| s.size(p).0), [299; 4]);
    assert_eq!(["a", "e", "f"].map(|p| s.size(p).1), [399, 200, 199]);
    s.0.equalise(s.whole_tab("a")).unwrap();
    assert_eq!(["a", "e", "f"].map(|p| s.size(p).1), [266; 3]);
}

#[test]
fn resize_with_the_keyboard_or_a_double_click() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Right, "c");
    s.0.equalise(s.part("a")).unwrap();
    let widths = |s: &Story| ["a", "b", "c"].map(|p| s.size(p).0);
    assert_eq!(widths(&s), [399, 400, 399]);
    s.0.nudge(s.pane("a"), Side::Right, 50, &FRAME).unwrap();
    assert_eq!(widths(&s), [449, 350, 399]);
    // The last pane has no divider after it, so the one before it moves.
    s.0.nudge(s.pane("c"), Side::Left, 10, &FRAME).unwrap();
    assert_eq!(widths(&s), [449, 340, 409]);
    let first = s.tab_of("a").layout(&FRAME).dividers[0].id;
    s.0.even_out(first).unwrap();
    assert_eq!(widths(&s), [395, 394, 409]);
    assert_eq!(s.0.nudge(s.pane("a"), Side::Top, 10, &FRAME), Err(Refusal::NoSuchPlace));
}

#[test]
fn a_session_survives_being_saved_zoom_and_all() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    s.split("b", Side::Bottom, "c");
    s.tab("a", "d");
    s.window("e");
    s.0.focus_pane(s.pane("b")).unwrap();
    s.0.toggle_zoom(s.spot("b").tab).unwrap();
    let text = serde_json::to_string(&SavedSession::from(&s.0).map(name)).unwrap();
    let read: SavedSession<String> = serde_json::from_str(&text).unwrap();
    let restored = Story(Session::try_from(read.map(|n| content(&n))).unwrap());
    assert_eq!((restored.focused().as_str(), restored.picture()), ("b", s.picture().replace("[e]", "").to_string() + "[e]"));
    assert_eq!(restored.size("b"), (1202, 802));
    assert!(restored.0.clone().toggle_zoom(restored.spot("b").tab) == Ok(false));
}

#[test]
fn open_a_layout_written_by_hand() {
    let read = |text: &str| serde_json::from_str::<SavedTab<String>>(text).map(|t| t.map(|n| content(&n)));
    let mut s = Story::new("a");
    // A row within a row and a column of one are put in order.
    let tab = r#"{"row": [{"weight": 3, "pane": "b"}, {"row": [{"pane": "c"}, {"column": [{"pane": "d"}]}]}], "recent": [1]}"#;
    let change = s.0.open_saved(read(tab).unwrap(), Place::Beside(s.pane("a"), Side::Bottom)).unwrap();
    assert_eq!(s.picture(), "[(a / (b c d))]");
    assert_eq!((s.focused().as_str(), change.panes.opened.len()), ("c", 3));
    assert_eq!(s.size("b").0, 899);
    let before = s.0.clone();
    let deep = |levels: usize| {
        let mut node = SavedNode::Pane(ContentId(1));
        for level in 0..levels {
            let children = vec![SavedChild { weight: 1.0, node: SavedNode::Pane(ContentId(1)) }, SavedChild { weight: 1.0, node }];
            node = if level % 2 == 0 { SavedNode::Row(children) } else { SavedNode::Column(children) };
        }
        SavedTab { root: node, floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] }
    };
    let pane = |weight| SavedChild { weight, node: SavedNode::Pane(ContentId(1)) };
    let row = |children| SavedTab { root: SavedNode::Row(children), floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] };
    for (tab, why) in [
        (row(vec![]), Invalid::Empty),
        (row(vec![pane(0.0)]), Invalid::Weight),
        (row(vec![pane(1.0), pane(f64::NAN)]), Invalid::Weight),
        (row(vec![pane(1.0), pane(f64::INFINITY)]), Invalid::Weight),
        (SavedTab { recent: vec![1, 1], ..row(vec![pane(1.0), pane(1.0)]) }, Invalid::Recent(1)),
        (SavedTab { recent: vec![2], ..row(vec![pane(1.0), pane(1.0)]) }, Invalid::Recent(2)),
        (deep(MAX_DEPTH + 1), Invalid::TooDeep),
        (row(vec![pane(1.0); MAX_PANES + 1]), Invalid::TooMany),
    ] {
        assert_eq!(s.0.open_saved(tab, Place::NewWindow), Err(Refusal::Invalid(why)));
        assert_eq!(s.0, before);
    }
    assert_eq!(s.0.open_saved(row(vec![pane(1.0); MAX_PANES]), Place::NewWindow), Err(Refusal::TooMany));
    // The deepest tree there can be is also within what the reader accepts.
    s.0.open_saved(deep(MAX_DEPTH), Place::NewWindow).unwrap();
    let text = serde_json::to_string(&SavedSession::from(&s.0).map(|c| c.0)).unwrap();
    assert!(serde_json::from_str::<SavedSession<u64>>(&text).is_ok());
    let deepest = s.0.windows()[0].active().root().panes()[MAX_DEPTH].id;
    let before = s.0.clone();
    let results = Side::ALL.map(|side| s.0.clone().open(ContentId(2), Place::Beside(deepest, side)).map(|_| ()));
    assert!(results.contains(&Err(Refusal::TooDeep)) && results.contains(&Ok(())));
    assert_eq!(s.0, before);
    for wrong in [r#"{"row": [{"wieght": 3, "pane": "b"}]}"#, r#"{"pane": "a", "row": []}"#, r#"{"recent": []}"#] {
        assert!(read(wrong).is_err(), "{wrong}");
    }
}

#[test]
fn a_name_that_a_program_found_gives_way_to_one_that_the_person_gave() {
    let mut s = Story::new("a");
    s.split("a", Side::Right, "b");
    let tab = s.spot("a").tab;
    let auto = |s: &Session, tab| s.tab(tab).unwrap().named().map(|n| (n.text().to_string(), n.is_auto()));
    s.0.name_tab_for_now(tab, Some("found".into())).unwrap();
    assert_eq!(auto(&s.0, tab), Some(("found".into(), true)));

    // After a restart it still gives way.
    let text = serde_json::to_string(&SavedSession::from(&s.0).map(|c| c.0)).unwrap();
    let mut again = Session::try_from(read_whole(&text)).unwrap();
    let there = again.windows()[0].active().id();
    assert_eq!(auto(&again, there), Some(("found".into(), true)));
    again.name_tab_for_now(there, Some("later".into())).unwrap();
    assert_eq!(auto(&again, there), Some(("later".into(), true)));

    s.0.name_tab(tab, Some("mine".into())).unwrap();
    for other in [Some("found".to_string()), None] {
        s.0.name_tab_for_now(tab, other).unwrap();
        assert_eq!(auto(&s.0, tab), Some(("mine".into(), false)));
    }
    s.0.name_tab(tab, None).unwrap();
    s.0.name_tab_for_now(tab, Some("found".into())).unwrap();
    s.0.name_tab_for_now(tab, None).unwrap();
    assert_eq!(auto(&s.0, tab), None);
}

fn read_whole(text: &str) -> SavedSession<ContentId> {
    serde_json::from_str::<SavedSession<u64>>(text).unwrap().map(ContentId)
}

#[test]
fn a_colour_stays_with_its_tab_wherever_that_goes() {
    let mut session = Session::default();
    let one = session.open(ContentId(1), Place::NewWindow).unwrap().0;
    let window = session.windows()[0].id();
    let two = session.open(ContentId(2), Place::Bar(window, 1)).unwrap().0;
    let tabs = [0, 1].map(|n| session.windows()[0].tabs()[n].id());
    let color = |session: &Session, tab: TabId| session.tab(tab).unwrap().color().map(String::from);
    session.color_tab(tabs[0], Some("red".into())).unwrap();
    session.color_tab(tabs[1], Some("blue".into())).unwrap();
    session.rearrange(Part::Tab(tabs[1]), Place::NewWindow).unwrap();
    assert_eq!([color(&session, tabs[0]), color(&session, tabs[1])], [Some("red".into()), Some("blue".into())]);

    // The tab that stays has its own, and a pane that leaves takes none along.
    session.rearrange(Part::Tab(tabs[1]), Place::Beside(one, Side::Right)).unwrap();
    assert_eq!(color(&session, tabs[0]), Some("red".into()));
    session.rearrange(Part::Pane(two), Place::NewWindow).unwrap();
    let left = session.windows().iter().flat_map(|w| w.tabs()).find(|t| t.focused() == two).unwrap().id();
    assert_eq!([color(&session, tabs[0]), color(&session, left)], [Some("red".into()), None]);

    session.color_tab(tabs[0], None).unwrap();
    assert_eq!(color(&session, tabs[0]), None);
    assert!(session.color_tab(tabs[1], Some("red".into())).is_err(), "it is gone");
}

#[test]
fn the_formats_of_a_tab_go_with_it_and_not_with_its_panes() {
    use ori_mux::title::{Format, Formats};
    let mut session = Session::default();
    let one = session.open(ContentId(1), Place::NewWindow).unwrap().0;
    let window = session.windows()[0].id();
    let two = session.open(ContentId(2), Place::Bar(window, 1)).unwrap().0;
    let tabs = [0, 1].map(|n| session.windows()[0].tabs()[n].id());
    let own = Formats { local: Format::read("%d : %n"), remote: Format::read("%H") };
    session.format_tab(tabs[1], own.clone()).unwrap();
    session.rearrange(Part::Tab(tabs[1]), Place::NewWindow).unwrap();
    assert_eq!((session.tab(tabs[0]).unwrap().formats(), session.tab(tabs[1]).unwrap().formats()), (&Formats::default(), &own));

    session.rearrange(Part::Tab(tabs[1]), Place::Beside(one, Side::Right)).unwrap();
    session.rearrange(Part::Pane(two), Place::NewWindow).unwrap();
    assert!(session.windows().iter().flat_map(|w| w.tabs()).all(|t| t.formats().is_empty()));
    assert!(session.format_tab(tabs[1], own).is_err(), "it is gone");
}

#[test]
fn the_stripe_the_ground_and_the_text_of_a_tab_go_together_and_change_one_by_one() {
    let mut session = Session::default();
    let one = session.open(ContentId(1), Place::NewWindow).unwrap().0;
    let window = session.windows()[0].id();
    let two = session.open(ContentId(2), Place::Bar(window, 1)).unwrap().0;
    let tabs = [0, 1].map(|n| session.windows()[0].tabs()[n].id());
    let colors = |session: &Session, tab: TabId| session.tab(tab).unwrap().colors().clone();
    let worn = TabColors { stripe: None, back: Some("blue".into()), text: Some("#ffffff".into()) };
    session.dress_tab(tabs[1], worn.clone()).unwrap();
    session.rearrange(Part::Tab(tabs[1]), Place::NewWindow).unwrap();
    assert_eq!([colors(&session, tabs[0]), colors(&session, tabs[1])], [TabColors::default(), worn.clone()]);

    session.color_tab(tabs[1], Some("red".into())).unwrap();
    assert_eq!(colors(&session, tabs[1]), TabColors { stripe: Some("red".into()), ..worn });

    // Joined to a tab without colours, it leaves its own behind.
    session.rearrange(Part::Tab(tabs[1]), Place::Beside(one, Side::Right)).unwrap();
    session.rearrange(Part::Pane(two), Place::NewWindow).unwrap();
    assert!(session.windows().iter().flat_map(|w| w.tabs()).all(|t| *t.colors() == TabColors::default()));
    assert!(session.dress_tab(tabs[1], TabColors::default()).is_err(), "it is gone");
}
