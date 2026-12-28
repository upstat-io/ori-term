//! What was closed comes back where it was, and names stay with their tabs.

use ori_mux::*;

const A: ContentId = ContentId(1);
const B: ContentId = ContentId(2);
const C: ContentId = ContentId(3);

fn pane(session: &Session, content: ContentId) -> PaneId {
    session.panes().find(|(p, _)| p.content == content).unwrap().0.id
}

fn tab(session: &Session, content: ContentId) -> TabId {
    session.spot(pane(session, content)).unwrap().tab
}

/// `A` beside `B` above `C`, with `A` larger.
fn split() -> Session {
    let mut s = Session::default();
    s.open(A, Place::NewWindow).unwrap();
    s.open(B, Place::Beside(pane(&s, A), Side::Right)).unwrap();
    s.open(C, Place::Beside(pane(&s, B), Side::Bottom)).unwrap();
    let frame = Frame { area: Rect { x: 0, y: 0, width: 1000, height: 1000 }, divider: 2, smallest: Size { width: 10, height: 10 }, cell: Size { width: 1, height: 1 }, inset: Size { width: 0, height: 0 } };
    s.nudge(pane(&s, A), Side::Right, 200, &frame).unwrap();
    s
}

#[test]
fn a_pane_comes_back_to_its_place_and_size() {
    for closed in [A, B, C] {
        let before = split();
        let mut s = before.clone();
        let (gone, _) = s.take_out(Part::Pane(pane(&s, closed))).unwrap();
        assert_eq!(gone.panes().map(|p| p.content).collect::<Vec<_>>(), [closed]);
        let change = s.bring_back(gone).unwrap();
        assert_eq!(change.panes.opened.len(), 1);
        assert_eq!(s.windows()[0].tabs()[0].root(), before.windows()[0].tabs()[0].root());
        assert_eq!(s.focused(), Some(pane(&s, closed)));
    }
}

#[test]
fn a_pane_whose_tab_has_changed_comes_back_as_a_tab() {
    let mut s = split();
    let (gone, _) = s.take_out(Part::Pane(pane(&s, B))).unwrap();
    s.close(Part::Pane(pane(&s, C))).unwrap();
    s.bring_back(gone).unwrap();
    assert_eq!(s.windows()[0].tabs().len(), 2);
    assert_ne!(tab(&s, A), tab(&s, B));
}

#[test]
fn a_tab_comes_back_to_its_place_in_the_bar_with_its_name() {
    let mut s = split();
    let window = s.windows()[0].id();
    s.open(ContentId(4), Place::Bar(window, 0)).unwrap();
    s.open(ContentId(5), Place::Bar(window, 2)).unwrap();
    s.name_tab(tab(&s, A), Some("three".into())).unwrap();
    let before = s.clone();
    let (gone, _) = s.take_out(Part::Tab(tab(&s, A))).unwrap();
    s.bring_back(gone).unwrap();
    assert_eq!(s.windows()[0].tabs(), before.windows()[0].tabs());
    assert_eq!(s.windows()[0].active().name(), Some("three"));
}

#[test]
fn a_window_comes_back_whole_and_one_without_a_window_makes_its_own() {
    let mut s = split();
    let window = s.windows()[0].id();
    s.open(ContentId(4), Place::Bar(window, 0)).unwrap();
    s.focus_tab(tab(&s, A)).unwrap();
    let tabs = s.windows()[0].tabs().to_vec();
    let recent = s.windows()[0].recent().to_vec();
    let (gone, _) = s.take_out_window(window).unwrap();
    assert!(s.windows().is_empty());
    s.bring_back(gone).unwrap();
    assert_eq!((s.windows()[0].tabs(), s.windows()[0].recent()), (&tabs[..], &recent[..]));

    let (gone, _) = s.take_out(Part::Tab(tab(&s, A))).unwrap();
    s.close_window(s.windows()[0].id()).unwrap();
    s.bring_back(gone).unwrap();
    assert_eq!(s.windows().len(), 1);
}

#[test]
fn what_was_closed_can_be_written_down_without_what_is_open() {
    let mut s = split();
    let window = s.windows()[0].id();
    let more = [ContentId(4), ContentId(5)];
    more.iter().for_each(|c| drop(s.open(*c, Place::Bar(window, 1)).unwrap()));
    s.name_tab(tab(&s, more[0]), Some("four".into())).unwrap();
    let group = s.make_group(&more.map(|c| tab(&s, c)), "work".into(), None).unwrap().0;
    let open = s.clone();

    let all = |s: &Session| s.panes().map(|(p, _)| p.content.0).collect::<Vec<_>>();
    // A pane of a split is a tab of its own, as nothing says that the rest is still there.
    let (part, _) = s.take_out(Part::Pane(pane(&s, B))).unwrap();
    assert_eq!((all(&s.alone(std::slice::from_ref(&part)).unwrap()), part.is_window()), (vec![2], false));

    let tabs: Vec<_> = s.home_of(group).unwrap().members(group).iter().map(Tab::id).collect();
    let order: Vec<_> = tabs.iter().map(|t| s.tab(*t).unwrap().panes()[0].content.0).collect();
    let closed: Vec<_> = tabs.iter().map(|t| s.take_out(Part::Tab(*t)).unwrap().0).collect();
    let left = s.clone();
    let alone = s.alone(&closed).unwrap();
    assert_eq!((s.clone(), all(&alone)), (left, order));
    assert_eq!((alone.windows().len(), alone.saved_groups().len()), (1, 2));
    assert_eq!(alone.tab(tab(&open, more[0])).unwrap().name(), Some("four"));

    let tabs = s.windows()[0].tabs().to_vec();
    let (whole, _) = s.take_out_window(window).unwrap();
    assert!(whole.is_window());
    assert_eq!(s.alone(&[whole]).unwrap().windows()[0].tabs(), tabs);
}

#[test]
fn other_contents_can_stand_for_those_that_ended() {
    let mut s = split();
    let (mut gone, _) = s.take_out(Part::Pane(pane(&s, B))).unwrap();
    gone.replace(|c| ContentId(c.0 + 100));
    s.bring_back(gone).unwrap();
    let all: Vec<_> = s.windows()[0].tabs()[0].root().panes().iter().map(|p| p.content.0).collect();
    assert_eq!(all, [1, 102, 3]);
}

#[test]
fn a_name_stays_through_a_move_to_another_window_and_a_save() {
    let mut s = split();
    s.open(ContentId(4), Place::NewWindow).unwrap();
    let named = tab(&s, A);
    s.name_tab(named, Some("servers".into())).unwrap();
    let other = s.windows()[0].id();
    s.rearrange(Part::Tab(named), Place::Bar(other, 0)).unwrap();
    assert_eq!(s.tab(named).unwrap().name(), Some("servers"));
    let saved = serde_json::to_string(&SavedSession::from(&s).map(|c| c.0)).unwrap();
    let again = Session::try_from(serde_json::from_str::<SavedSession<u64>>(&saved).unwrap().map(ContentId)).unwrap();
    assert!(again.windows().iter().flat_map(|w| w.tabs()).any(|t| t.name() == Some("servers")));
    s.name_tab(named, None).unwrap();
    assert_eq!(s.tab(named).unwrap().name(), None);
}

#[test]
fn saved_windows_open_before_those_that_are_there_or_not_at_all() {
    let mut s = split();
    let old = s.windows()[0].clone();
    let saved = SavedSession::from(&split()).map(|c| ContentId(c.0 + 10));
    let new = s.open_windows(SavedSession { windows: [saved.windows.clone(), saved.windows.clone()].concat() }).unwrap();
    assert_eq!(s.windows().iter().map(|w| w.id()).collect::<Vec<_>>(), [new[0], new[1], old.id()]);
    assert_eq!((s.windows()[0].tabs().len(), &s.windows()[2]), (1, &old));

    let before = s.clone();
    let empty = SavedWindow { tabs: Vec::new(), recent: Vec::new() };
    assert!(s.open_windows(SavedSession { windows: vec![saved.windows[0].clone(), empty] }).is_err());
    assert_eq!(s, before);
}
