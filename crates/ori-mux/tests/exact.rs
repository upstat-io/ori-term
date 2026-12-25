//! Tabs whose panes somebody else lays out, in cells.

use ori_mux::{Axis, Cells, ContentId, DividerId, Frame, Given, PaneId, Part, Place, Rect, Session, Side, Size, TabId};

fn frame(width: u32, height: u32, inset: u32, divider: u32) -> Frame {
    Frame { area: Rect { x: 5, y: 40, width, height }, divider, smallest: Size { width: 40, height: 40 }, cell: Size { width: 9, height: 20 }, inset: Size { width: inset, height: inset } }
}

fn pane(content: u64, columns: u16, rows: u16) -> Cells {
    Cells::Pane { content: ContentId(content), columns, rows }
}

fn split(axis: Axis, parts: Vec<Cells>) -> Cells {
    Cells::Split { axis, parts }
}

fn given(root: Cells) -> Given {
    Given { root, floats: Vec::new(), zoomed: None }
}

fn session() -> (Session, TabId) {
    let mut session = Session::default();
    session.open(ContentId(1), Place::NewWindow).unwrap();
    let tab = session.windows()[0].tabs()[0].id();
    (session, tab)
}

fn of(session: &Session, content: u64) -> PaneId {
    session.panes().find(|(p, _)| p.content == ContentId(content)).unwrap().0.id
}

/// Arrangements as whoever lays out panes makes them, for a size: each split shares its cells
/// out, less one between neighbours.
fn shared(axis: Axis, sizes: &[u16], other: u16) -> Vec<(u16, u16)> {
    sizes.iter().map(|&s| if axis == Axis::Row { (s, other) } else { (other, s) }).collect()
}

fn even(total: u16, parts: u16) -> Vec<u16> {
    let room = total - (parts - 1);
    (0..parts).map(|i| room / parts + u16::from(i < room % parts)).collect()
}

/// A pane beside a column of a pane and a row of three.
fn nested((columns, rows): (u16, u16)) -> Cells {
    let across = even(columns, 2);
    let down = even(rows, 2);
    let row = shared(Axis::Row, &even(across[1], 3), down[1]).into_iter().enumerate().map(|(i, (c, r))| pane(3 + i as u64, c, r)).collect();
    split(Axis::Row, vec![pane(1, across[0], rows), split(Axis::Column, vec![pane(2, across[1], down[0]), split(Axis::Row, row)])])
}

/// What we ask for always fits, whatever is made of it, and to ask again changes nothing.
#[test]
fn every_pane_gets_its_cells_and_the_size_stays() {
    for (inset, divider) in [(0, 1), (4, 1), (16, 2), (30, 3)] {
        for width in (500..1100).step_by(7) {
            for height in [300, 333, 610] {
                let frame = frame(width, height, inset, divider);
                let (mut session, tab) = session();
                session.give(tab, &given(nested((80, 24)))).unwrap();
                let room = session.tab(tab).unwrap().room(&frame);
                session.give(tab, &given(nested(room))).unwrap();
                let shown = session.tab(tab).unwrap();
                assert_eq!(shown.room(&frame), room);
                for (pane, rect) in shown.layout(&frame).panes {
                    let (columns, rows) = shown.given(pane).unwrap();
                    let has = ((rect.width.saturating_sub(inset)) / 9, (rect.height.saturating_sub(inset)) / 20);
                    assert!(has.0 >= u32::from(columns) && has.1 >= u32::from(rows), "{inset} {divider} {width}x{height}: {pane:?} has {has:?} for {columns}x{rows}");
                    assert!(rect.right() <= frame.area.right() && rect.bottom() <= frame.area.bottom());
                }
            }
        }
    }
}

/// Another client made it larger or smaller than what there is room for here.
#[test]
fn a_size_that_does_not_fit_stays_within_the_tab() {
    let frame = frame(400, 200, 8, 1);
    for size in [(300, 90), (12, 6), (45, 60)] {
        let (mut session, tab) = session();
        session.give(tab, &given(nested(size))).unwrap();
        let layout = session.tab(tab).unwrap().layout(&frame);
        assert_eq!(layout.panes.len(), 5);
        for rect in layout.panes.iter().map(|p| p.1).chain(layout.dividers.iter().map(|d| d.rect)) {
            assert!(rect.x >= 5 && rect.y >= 40 && rect.right() <= 405 && rect.bottom() <= 240, "{size:?}: {rect:?}");
        }
    }
}

#[test]
fn panes_and_dividers_stay_the_same_ones() {
    let (mut session, tab) = session();
    let first = of(&session, 1);
    let two = |a, b| given(split(Axis::Row, vec![pane(1, a, 24), pane(2, b, 24)]));
    let change = session.give(tab, &two(40, 39)).unwrap();
    assert_eq!((change.panes.opened.len(), change.panes.closed.len(), of(&session, 1)), (1, 0, first));
    let divider = |s: &Session| s.tab(tab).unwrap().layout(&frame(800, 500, 0, 1)).dividers[0];
    let (before, second) = (divider(&session), of(&session, 2));
    session.give(tab, &two(30, 49)).unwrap();
    assert_eq!((divider(&session).id, of(&session, 2)), (before.id, second));
    assert_eq!(before.rect.x - divider(&session).rect.x, 90);
    let change = session.give(tab, &given(pane(2, 80, 24))).unwrap();
    assert_eq!(change.panes.closed.iter().map(|p| p.id).collect::<Vec<_>>(), [first]);
    assert_eq!(session.focused(), Some(second));
}

/// tmux may have a row right within a row, which is one row here.
#[test]
fn a_row_within_a_row_is_one() {
    let (mut session, tab) = session();
    let inner = split(Axis::Row, vec![pane(2, 20, 24), pane(3, 19, 24)]);
    session.give(tab, &given(split(Axis::Row, vec![pane(1, 39, 24), inner]))).unwrap();
    let shown = session.tab(tab).unwrap();
    let layout = shown.layout(&frame(800, 500, 0, 1));
    assert_eq!(layout.dividers.iter().map(|d| d.id.after).collect::<Vec<_>>(), [0, 1]);
    assert_eq!(layout.panes.iter().map(|p| p.1.width / 9).take(2).collect::<Vec<_>>(), [39, 20]);
}

#[test]
fn a_zoomed_pane_has_all_of_the_tab() {
    let (mut session, tab) = session();
    let zoomed = Given { zoomed: Some(ContentId(4)), ..given(nested((80, 24))) };
    session.give(tab, &zoomed).unwrap();
    let (shown, frame) = (session.tab(tab).unwrap(), frame(800, 500, 8, 1));
    let four = of(&session, 4);
    assert_eq!((shown.is_zoomed(), shown.focused(), shown.given(four)), (true, four, Some((80, 24))));
    assert_eq!(shown.layout(&frame).panes, [(four, frame.area)]);
    let (columns, rows) = shown.room(&frame);
    assert!(u32::from(columns) * 9 + 8 <= 800 && u32::from(rows) * 20 + 8 <= 500);
    session.give(tab, &given(nested((80, 24)))).unwrap();
    assert!(!session.tab(tab).unwrap().is_zoomed());
}

#[test]
fn what_stands_over_a_tab_has_its_cells_and_its_place() {
    let (mut session, tab) = session();
    let over = |column| Given { floats: vec![(ContentId(9), [column, 2, 38, 8])], ..given(pane(1, 100, 30)) };
    session.give(tab, &over(4)).unwrap();
    let frame = frame(1000, 700, 6, 2);
    let float = |s: &Session| s.tab(tab).unwrap().layout(&frame).floats[0].clone();
    let first = float(&session);
    assert_eq!((first.rect.x, first.rect.y), (5 + 4 * 9, 40 + 2 * 20));
    assert_eq!((first.layout.panes[0].1.width, first.layout.panes[0].1.height), (38 * 9 + 6, 8 * 20 + 6));
    session.give(tab, &over(95)).unwrap();
    let moved = float(&session);
    assert_eq!((moved.id, moved.rect.right()), (first.id, 1005), "it stays within the tab");
}

#[test]
fn a_divider_asks_for_whole_cells() {
    let (mut session, tab) = session();
    session.give(tab, &given(nested((80, 24)))).unwrap();
    let frame = frame(900, 600, 0, 1);
    let shown = session.tab(tab).unwrap();
    let dividers = shown.layout(&frame).dividers;
    let ask = |id: DividerId, by: i32| {
        let rect = dividers.iter().find(|d| d.id == id).unwrap();
        shown.moved_divider(id, if rect.axis == Axis::Row { rect.rect.x } else { rect.rect.y } + by, &frame)
    };
    let of_first = dividers.iter().find(|d| d.axis == Axis::Row && d.rect.height == 600).unwrap().id;
    let was = shown.given(of(&session, 1)).unwrap().0;
    assert_eq!(ask(of_first, 4), None, "less than half a cell");
    assert_eq!(ask(of_first, 5), Some((of(&session, 1), Axis::Row, was + 1)));
    assert_eq!(ask(of_first, -27), Some((of(&session, 1), Axis::Row, was - 3)));
    assert_eq!(ask(of_first, -10_000), Some((of(&session, 1), Axis::Row, 1)));
    let down = dividers.iter().find(|d| d.axis == Axis::Column).unwrap().id;
    assert_eq!(ask(down, 20).map(|a| (a.0, a.1)), Some((of(&session, 2), Axis::Column)));
    assert_eq!(shown.moved_divider(DividerId { after: 7, ..down }, 0, &frame), None);
}

/// A pane that leaves for a tab of its own is arranged here from then on.
#[test]
fn what_is_taken_out_or_given_back_is_ours_again() {
    let (mut session, tab) = session();
    session.give(tab, &given(split(Axis::Row, vec![pane(1, 40, 24), pane(2, 39, 24)]))).unwrap();
    let second = of(&session, 2);
    session.rearrange(Part::Pane(second), Place::NewWindow).unwrap();
    let other = session.spot(second).unwrap().tab;
    assert!(!session.tab(other).unwrap().is_given() && session.tab(tab).unwrap().is_given());
    session.take_back(Part::Tab(tab)).unwrap();
    session.open(ContentId(7), Place::Beside(of(&session, 1), Side::Right)).unwrap();
    let widths: Vec<_> = session.tab(tab).unwrap().layout(&frame(901, 500, 0, 1)).panes.iter().map(|p| p.1.width).collect();
    assert_eq!(widths, [450, 450]);
}
