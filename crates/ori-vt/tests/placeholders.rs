//! Pictures without a place of their own: in cells of the text, and beside other pictures.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::graphics::Area;
use ori_vt::grid::Size;
use std::ops::Range;

const CELL: (u16, u16) = (10, 20);
/// The marks for 0, 1, 2 and 3.
const MARKS: [char; 4] = ['\u{305}', '\u{30d}', '\u{30e}', '\u{310}'];

fn term() -> Terminal {
    let size = Size { rows: 10, columns: 20 };
    let mut t = Terminal::new(size, 50);
    t.resize(size, CELL);
    t
}

fn send(t: &mut Terminal, keys: &str, data: &[u8]) -> String {
    t.advance(format!("\x1b_G{keys};{}\x1b\\", STANDARD.encode(data)).as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

/// A picture of 40 by 40 pixels.
fn sheet(t: &mut Terminal, keys: &str) -> String {
    send(t, &format!("s=40,v=40,{keys}"), &[7; 6400])
}

/// The cell for a part, with as many marks as are given.
fn cell(marks: &[usize]) -> String {
    std::iter::once('\u{10eeee}').chain(marks.iter().map(|m| MARKS[*m])).collect()
}

/// Id, the top left corner in cells of the screen, and the rows and columns that are seen.
type Seen = (u32, (i64, i64), Range<i64>, Range<usize>);

fn seen(t: &Terminal) -> Vec<Seen> {
    let first = t.grid().number(0) as i64;
    let all = t.pictures(first as u64..first as u64 + 10);
    all.iter().map(|(p, _)| (p.image, (p.top() - first, p.left()), p.shown().start - first..p.shown().end - first, p.across())).collect()
}

#[test]
fn a_picture_shows_where_its_cells_are_printed_and_goes_with_them() {
    let mut t = term();
    assert_eq!(sheet(&mut t, "a=T,U=1,i=42,c=4,r=2"), "\x1b_Gi=42;OK\x1b\\");
    assert_eq!((seen(&t), t.cursor().column), (vec![], 0));
    let row = |r| (0..4).map(|c| cell(&[r, c])).collect::<String>();
    t.advance(format!("\x1b[3;5H\x1b[38;5;42m{}\x1b[4;5H{}\x1b[m", row(0), row(1)).as_bytes());
    assert_eq!(seen(&t), [(42, (2, 4), 2..3, 4..8), (42, (2, 4), 3..4, 4..8)]);
    // It fits into its cells in one piece, and lies under the text.
    let lines = t.grid().numbers();
    assert!(t.pictures(lines).iter().all(|(p, _)| p.area(CELL) == Area { x: 0, y: 0, width: 40, height: 40 } && p.z == -1));
    // Text over it, rows inserted above and scrolling all treat it as text.
    t.advance(b"\x1b[3;6Hx\x1b[1;1H\x1b[L");
    assert_eq!(seen(&t), [(42, (3, 4), 3..4, 4..5), (42, (3, 4), 3..4, 6..8), (42, (3, 4), 4..5, 4..8)]);
    t.advance(b"\x1b[2J");
    assert_eq!(seen(&t), []);
}

#[test]
fn marks_that_are_left_out_follow_from_the_cell_before() {
    let mut t = term();
    sheet(&mut t, "a=T,U=1,i=42,c=4,r=4,q=2");
    let mut shows = |cells: &str| {
        t.advance(format!("\x1b[2J\x1b[H\x1b[38;5;42m{cells}").as_bytes());
        seen(&t).into_iter().map(|(_, (top, left), _, across)| (-top, across.start as i64 - left, across)).collect::<Vec<_>>()
    };
    // Row and column of the picture, and the cells it is in.
    assert_eq!(shows(&(cell(&[2, 1]) + &cell(&[]) + &cell(&[]))), [(2, 1, 0..3)]);
    assert_eq!(shows(&(cell(&[2]) + &cell(&[2]) + &cell(&[2]))), [(2, 0, 0..3)]);
    assert_eq!(shows(&(cell(&[1, 2]) + &cell(&[2]))), [(1, 2, 0..1), (2, 0, 1..2)]);
    // Not over a gap, nor from one of another colour.
    assert_eq!(shows(&(cell(&[1, 1]) + " " + &cell(&[]))), [(1, 1, 0..1), (0, 0, 2..3)]);
    assert_eq!(shows(&(cell(&[1, 1]) + "\x1b[58;5;0m" + &cell(&[]))), [(1, 1, 0..1), (0, 0, 1..2)]);
    // What lies outside of the picture shows nothing.
    assert_eq!(shows(&(cell(&[3, 3]) + &cell(&[]))), [(3, 3, 0..1)]);
}

#[test]
fn colours_and_a_third_mark_say_which_picture_and_placement() {
    let mut t = term();
    let high = (2 << 24) | 0x0a0b0c;
    for id in [0x0a0b0c, high] {
        sheet(&mut t, &format!("a=T,U=1,i={id},p=1,c=4,r=4,q=2"));
    }
    send(&mut t, &format!("a=p,U=1,i={high},p=300,c=2,r=2,q=2"), &[]);
    t.advance(format!("\x1b[38;2;10;11;12m{}{}\r\n{}{}\r\n", cell(&[0, 0]), cell(&[]), cell(&[0, 0, 2]), cell(&[0, 1])).as_bytes());
    assert_eq!(seen(&t).iter().map(|s| (s.0, s.2.start, s.3.clone())).collect::<Vec<_>>(), [(0x0a0b0c, 0, 0..2), (high, 1, 0..2)]);
    t.advance(format!("\x1b[2J\x1b[H\x1b[58;2;0;1;44m{}", cell(&[0, 0, 2])).as_bytes());
    let lines = t.grid().numbers();
    assert_eq!(t.pictures(lines).iter().map(|(p, _)| (p.image, p.id)).collect::<Vec<_>>(), [(high, 300)]);
    t.advance(format!("\x1b[2J\x1b[H\x1b[58;5;9m{}", cell(&[0, 0, 2])).as_bytes());
    assert_eq!(seen(&t), []);
}

#[test]
fn one_in_cells_is_deleted_by_name_only() {
    let mut t = term();
    for keys in ["a", "A", "c", "x,x=1", "y,y=1", "z,z=-1", "z", "p,x=1,y=1", "q,x=1,y=1,z=-1"] {
        sheet(&mut t, "a=T,U=1,i=42,p=5,c=4,r=4,q=2");
        t.advance(format!("\x1b[H\x1b[38;5;42m{}\x1b[H", cell(&[0, 0])).as_bytes());
        send(&mut t, &format!("a=d,d={keys}"), &[]);
        assert_eq!(seen(&t).len(), 1, "{keys}");
    }
    for keys in ["i,i=42", "i,i=42,p=5", "r,x=40,y=50"] {
        sheet(&mut t, "a=T,U=1,i=42,p=5,c=4,r=4,q=2");
        send(&mut t, &format!("a=d,d={keys}"), &[]);
        assert_eq!((seen(&t).len(), t.graphics().image(42).is_some()), (0, true), "{keys}");
    }
    send(&mut t, "a=d,d=I,i=42", &[]);
    assert!(t.graphics().image(42).is_none());
}

#[test]
fn one_tied_to_another_goes_where_that_goes() {
    let mut t = term();
    sheet(&mut t, "a=T,i=1,p=1,C=1,q=2");
    sheet(&mut t, "a=t,i=2,q=2");
    t.advance(b"\x1b[5;5H");
    send(&mut t, "a=p,i=1,p=1,q=2,C=1", &[]);
    assert_eq!(send(&mut t, "a=p,i=2,p=7,P=1,Q=1,H=3,V=-2", &[]), "\x1b_Gi=2,p=7;OK\x1b\\");
    // Nor does it move the cursor.
    assert_eq!((t.cursor().row, t.cursor().column), (4, 4));
    assert_eq!(seen(&t), [(1, (4, 4), 4..6, 4..8), (2, (2, 7), 2..4, 7..11)]);
    t.advance(b"\x1b[10;1H\n");
    assert_eq!(seen(&t)[1].1, (1, 7));
    // The other is put elsewhere, near the edge.
    t.advance(b"\x1b[8;1H");
    send(&mut t, "a=p,i=1,p=1,q=2,C=1", &[]);
    assert_eq!(seen(&t)[1].1, (5, 3));
    send(&mut t, "a=p,i=2,p=7,P=1,H=-2,q=2", &[]);
    assert_eq!(seen(&t)[1], (2, (7, -2), 7..9, 0..2));
    // It goes with it as well, but its picture stays.
    send(&mut t, "a=d,d=I,i=1", &[]);
    assert_eq!((seen(&t), t.graphics().image(2).is_some()), (vec![], true));
}

#[test]
fn chains_hold_eight_and_never_close() {
    let mut t = term();
    (1..=11).for_each(|id| drop(sheet(&mut t, &format!("a=t,i={id},q=2"))));
    send(&mut t, "a=p,i=1,p=1,C=1,q=2", &[]);
    let tie = |t: &mut Terminal, id: u32, to: u32| send(t, &format!("a=p,i={id},p=1,P={to},Q=1,V=1"), &[]);
    for id in 2..=9 {
        assert!(tie(&mut t, id, id - 1).ends_with("OK\x1b\\"), "{id}");
    }
    assert_eq!(seen(&t).iter().map(|s| s.1.0).collect::<Vec<_>>(), (0..9).collect::<Vec<_>>());
    assert!(tie(&mut t, 10, 9).contains("ETOODEEP"));
    assert!(tie(&mut t, 2, 9).contains("ECYCLE"));
    assert!(tie(&mut t, 2, 2).contains("EINVAL"));
    // Nor by hanging a long one on another.
    assert!(send(&mut t, "a=p,i=11,p=1,C=1", &[]).ends_with("OK\x1b\\"));
    assert!(tie(&mut t, 10, 11).ends_with("OK\x1b\\"));
    assert!(tie(&mut t, 2, 10).contains("ETOODEEP"));
    assert!(tie(&mut t, 2, 99).contains("ENOPARENT"));
    assert!(send(&mut t, "a=p,i=2,P=1,Q=9", &[]).contains("ENOPARENT"));
    // What was refused left the old one where it was.
    assert_eq!(seen(&t).iter().filter(|s| s.0 < 10).count(), 9);
    // The first takes all of them along.
    send(&mut t, "a=d,d=i,i=1", &[]);
    assert_eq!(seen(&t).iter().map(|s| s.0).collect::<Vec<_>>(), [10, 11]);
}

#[test]
fn one_tied_to_cells_goes_with_the_text() {
    let mut t = term();
    sheet(&mut t, "a=T,U=1,i=42,p=1,c=2,r=1,q=2");
    sheet(&mut t, "a=t,i=2,q=2");
    assert!(send(&mut t, "a=p,U=1,i=2,P=42", &[]).contains("EINVAL"));
    send(&mut t, "a=p,i=2,P=42,Q=1,H=2,V=1,q=2", &[]);
    assert_eq!(seen(&t), []);
    t.advance(format!("\x1b[4;4H\x1b[38;5;42m{}{}", cell(&[0, 0]), cell(&[])).as_bytes());
    assert_eq!(seen(&t).iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(42, (3, 3)), (2, (4, 5))]);
    t.advance(b"\x1b[1;1H\x1b[M");
    assert_eq!(seen(&t).iter().map(|s| (s.0, s.1)).collect::<Vec<_>>(), [(42, (2, 3)), (2, (3, 5))]);
}

#[test]
fn a_film_plays_in_cells() {
    let mut t = term();
    sheet(&mut t, "a=T,U=1,i=42,c=2,r=1,q=2");
    send(&mut t, "a=f,i=42,s=1,v=1,q=2", &[1; 4]);
    send(&mut t, "a=a,i=42,s=3", &[]);
    let now = std::time::Instant::now();
    assert_eq!(t.play(0..10, now), None);
    t.advance(format!("\x1b[38;5;42m{}", cell(&[0, 0])).as_bytes());
    assert!(t.play(0..10, now).is_some());
}
