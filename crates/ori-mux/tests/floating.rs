//! Panes that float over a tab.

use ori_mux::*;

const EDITOR: ContentId = ContentId(1);
const SHELL: ContentId = ContentId(2);
const LOGS: ContentId = ContentId(3);

fn pane(s: &Session, content: ContentId) -> PaneId {
    s.panes().find(|(p, _)| p.content == content).unwrap().0.id
}

fn tab(s: &Session) -> &Tab {
    s.windows()[0].active()
}

fn frame() -> Frame {
    let area = Rect { x: 0, y: 40, width: 1000, height: 600 };
    Frame { area, divider: 2, smallest: Size { width: 40, height: 40 }, cell: Size { width: 10, height: 20 }, inset: Size::default() }
}

/// An editor with a shell over it.
fn over() -> Session {
    let mut s = Session::default();
    s.open(EDITOR, Place::NewWindow).unwrap();
    let home = tab(&s).id();
    s.open(SHELL, Place::Over(home, Room::default())).unwrap();
    s
}

#[test]
fn it_stands_in_the_middle_and_nothing_under_it_moves() {
    let s = over();
    let layout = tab(&s).layout(&frame());
    assert_eq!(layout.pane(pane(&s, EDITOR)), Some(frame().area));
    assert_eq!(layout.floats[0].rect, Rect { x: 103, y: 108, width: 794, height: 464 });
    assert_eq!(layout.pane(pane(&s, SHELL)), Some(Rect { x: 105, y: 110, width: 790, height: 460 }));
    assert_eq!(s.focused(), Some(pane(&s, SHELL)));
}

#[test]
fn hidden_it_lives_on_and_comes_back_as_it_was() {
    let mut s = over();
    let (float, before) = (tab(&s).floats()[0].id(), s.clone());
    s.hide(float).unwrap();
    assert_eq!((s.focused(), tab(&s).layout(&frame()).floats.len(), s.panes().count()), (Some(pane(&s, EDITOR)), 0, 2));
    s.focus_pane(pane(&s, SHELL)).unwrap();
    assert_eq!(s, before);
}

#[test]
fn it_stays_on_top_while_the_keyboard_is_below() {
    let mut s = over();
    s.focus_pane(pane(&s, EDITOR)).unwrap();
    assert_eq!(tab(&s).layout(&frame()).float_at(500, 300).map(|f| f.id), Some(tab(&s).floats()[0].id()));
    s.focus_pane(pane(&s, SHELL)).unwrap();
    // Nothing is beside it, so any way out leads back.
    assert_eq!(tab(&s).neighbour(Side::Left, &frame()), Some(pane(&s, EDITOR)));
}

#[test]
fn it_fills_the_tab_for_a_while_and_keeps_its_place() {
    let mut s = over();
    let (home, before) = (tab(&s).id(), s.clone());
    assert_eq!(s.toggle_zoom(home), Ok(true));
    assert_eq!(tab(&s).layout(&frame()).shown().collect::<Vec<_>>(), [(pane(&s, SHELL), frame().area)]);
    assert_eq!(s.toggle_zoom(home), Ok(false));
    assert_eq!(s, before);
}

#[test]
fn what_is_zoomed_below_stays_so() {
    let mut s = Session::default();
    s.open(EDITOR, Place::NewWindow).unwrap();
    s.open(LOGS, Place::Beside(pane(&s, EDITOR), Side::Right)).unwrap();
    let home = tab(&s).id();
    s.toggle_zoom(home).unwrap();
    s.open(SHELL, Place::Over(home, Room::default())).unwrap();
    assert_eq!(tab(&s).layout(&frame()).pane(pane(&s, LOGS)), Some(frame().area));
    s.close(Part::Pane(pane(&s, SHELL))).unwrap();
    assert!(tab(&s).is_zoomed());
}

#[test]
fn it_splits_like_any_other_and_goes_with_its_last_pane() {
    let mut s = over();
    s.open(LOGS, Place::Beside(pane(&s, SHELL), Side::Bottom)).unwrap();
    let layout = tab(&s).layout(&frame());
    assert_eq!((layout.panes.len(), layout.floats[0].layout.panes.len()), (1, 2));
    s.close(Part::Pane(pane(&s, SHELL))).unwrap();
    s.close(Part::Pane(pane(&s, LOGS))).unwrap();
    assert_eq!((tab(&s).floats().len(), s.focused()), (0, Some(pane(&s, EDITOR))));
}

#[test]
fn it_comes_down_when_nothing_is_left_under_it() {
    let mut s = over();
    let float = tab(&s).floats()[0].id();
    s.hide(float).unwrap();
    let (closed, _) = s.take_out(Part::Pane(pane(&s, EDITOR))).unwrap();
    assert_eq!((tab(&s).layout(&frame()).panes.len(), tab(&s).floats().len(), s.focused()), (1, 0, Some(pane(&s, SHELL))));
    s.bring_back(closed).unwrap();
    assert_eq!((tab(&s).floats().len(), tab(&s).root().panes()[0].content), (1, EDITOR));
}

#[test]
fn it_goes_into_the_split_and_out_again() {
    let mut s = over();
    let (home, shell) = (tab(&s).id(), pane(&s, SHELL));
    s.rearrange(Part::Pane(shell), Place::Beside(pane(&s, EDITOR), Side::Right)).unwrap();
    assert_eq!((tab(&s).floats().len(), tab(&s).root().panes().len()), (0, 2));
    s.rearrange(Part::Pane(shell), Place::Over(home, Room::centred(0.5, 0.5))).unwrap();
    assert_eq!((tab(&s).floats().len(), tab(&s).root().panes().len()), (1, 1));
    // All there is has nothing to float over.
    s.rearrange(Part::Pane(shell), Place::NewWindow).unwrap();
    let alone = s.spot(shell).unwrap().tab;
    assert_eq!(s.rearrange(Part::Pane(shell), Place::Over(alone, Room::default())), Err(Refusal::IntoItself));
}

#[test]
fn a_press_on_its_edge_changes_nothing() {
    let mut s = over();
    let (id, before) = (tab(&s).floats()[0].id(), s.clone());
    let rect = tab(&s).layout(&frame()).floats[0].rect;
    assert_eq!(s.move_float(id, (rect.x, rect.y), &frame()), Err(Refusal::AlreadyThere));
    assert_eq!(s.stretch_float(id, Side::Right, rect.right(), &frame()), Err(Refusal::AlreadyThere));
    assert_eq!(s, before);
}

#[test]
fn keys_that_size_a_pane_size_it() {
    let mut s = over();
    s.nudge(pane(&s, SHELL), Side::Left, 100, &frame()).unwrap();
    assert_eq!(tab(&s).layout(&frame()).floats[0].rect, Rect { x: 103, y: 108, width: 694, height: 464 });
}

#[test]
fn one_written_by_hand_needs_only_a_program() {
    let text = r#"{"pane": 1, "floats": [{"pane": 2, "width": 0.5}]}"#;
    let read = |text: &str| serde_json::from_str::<SavedTab<u64>>(text).unwrap().map(ContentId);
    let mut s = Session::default();
    s.open_saved(read(text), Place::NewWindow).unwrap();
    assert_eq!(tab(&s).floats()[0].room(), Room::centred(0.5, 0.8));
    let wrong = read(r#"{"pane": 1, "floats": [{"pane": 2, "x": 1.5}]}"#);
    assert_eq!(s.open_saved(wrong, Place::NewWindow), Err(Refusal::Invalid(Invalid::Room)));
}
