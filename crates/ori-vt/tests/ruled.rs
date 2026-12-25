//! Lines on the edges of cells.

use ori_vt::Terminal;
use ori_vt::grid::Size;

const SIZE: Size = Size { rows: 4, columns: 6 };

fn after(text: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 100);
    t.advance(text.as_bytes());
    t
}

/// The edges of all cells, a digit for each, and `.` for none.
fn edges(t: &Terminal) -> Vec<String> {
    let size = t.grid().size();
    let digit = |e: u8| if e == 0 { '.' } else { char::from_digit(e.into(), 16).unwrap() };
    (0..size.rows).map(|r| (0..size.columns).map(|c| digit(t.edges(t.grid().number(r)).get(c).copied().unwrap_or(0))).collect()).collect()
}

const NONE: [&str; 4] = ["......"; 4];
const FRAME: &str = "\x1b[15;2;3;1;3,r";
const FRAMED: [&str; 4] = [".c46..", ".8.2..", ".913..", "......"];

#[test]
fn a_frame_is_drawn_and_erased_by_its_edges() {
    let mut t = after(FRAME);
    assert_eq!(edges(&t), FRAMED);
    t.advance(b"\x1b[10;2;3;1;3,s");
    assert_eq!(edges(&t), [".444..", "......", ".111..", "......"]);
    t.advance(b"\x1b[2;2;1;1;3,t");
    assert_eq!(edges(&t), ["..44..", "......", "..11..", "......"]);
    for all in ["\x1b[,t", "\x1b[1;2;1;1;1,t", "\x1bc", "\x1b[?40h\x1b[?3h"] {
        assert_eq!(edges(&after(&format!("{FRAME}{all}"))), NONE, "{all:?}");
    }
}

#[test]
fn numbers_left_out_are_one_and_the_screen_cuts_the_rest() {
    assert_eq!(edges(&after("\x1b[15,r")), ["f.....", "......", "......", "......"]);
    assert_eq!(edges(&after("\x1b[,r\x1b[0;1;5;1;5,r")), NONE);
    assert_eq!(edges(&after("\x1b[15;5;9;3;65535,r")), ["......", "......", "....c4", "....8."]);
    assert_eq!(edges(&after("\x1b[15;7;1;1;1,r\x1b[15;1;1;5;1,r\x1b[15;65535;65535;65535;65535,r\x1b[3;1,t")), NONE);
}

#[test]
fn letters_come_and_go_beneath_them() {
    for text in ["abcdef", "\x1b[2J", "\x1b[2;1H\x1b[2K", "\x1b[2;3H\x1b[X", "\x1b[2;1H\x1b[3P", "\x1b[2;1H\x1b[3@", "\x1b[4hxy", "\x1b[!p", "\x1b#8"] {
        assert_eq!(edges(&after(&format!("{FRAME}{text}"))), FRAMED, "{text:?}");
    }
}

#[test]
fn they_move_with_their_rows_and_into_the_scrollback() {
    assert_eq!(edges(&after(&format!("{FRAME}\x1b[H\x1b[L"))), ["......", FRAMED[0], FRAMED[1], FRAMED[2]]);
    assert_eq!(edges(&after(&format!("{FRAME}\x1b[H\x1b[M"))), [FRAMED[1], FRAMED[2], "......", "......"]);
    let mut t = after(&format!("{FRAME}e\u{301}\x1b[4;1H\n"));
    assert_eq!(edges(&t), [FRAMED[1], FRAMED[2], "......", "......"]);
    let kept = t.grid().line(t.grid().number(0) - 1).unwrap().into_owned();
    assert_eq!(t.edges(t.grid().number(0) - 1), [0, 12, 4, 6]);
    assert_eq!((kept.text(0..6).as_str(), kept.extra(0).unwrap().cluster.as_deref()), ("e\u{301}", Some("e\u{301}")));
    // The row that comes in at the bottom has the storage of one that left.
    t.advance(b"\n\n\n\n\n");
    assert_eq!(edges(&t), NONE);
}

#[test]
fn another_width_keeps_them_at_their_columns_and_those_out_of_sight_come_back() {
    let mut t = after(&format!("{FRAME}ab"));
    t.resize(Size { rows: 4, columns: 3 }, (8, 16));
    assert_eq!(edges(&t)[1..3], [".8.", ".91"]);
    t.resize(Size { rows: 4, columns: 9 }, (8, 16));
    assert_eq!(edges(&t)[1..3], [".8.2.....", ".913....."]);
}

#[test]
fn each_screen_has_its_own_and_whoever_takes_over_gets_them() {
    let mut t = after(&format!("{FRAME}\x1b[?1049h"));
    assert_eq!(edges(&t), NONE);
    t.advance(b"\x1b[5;1;2;4,r");
    let mut next = after("");
    next.go_on(&t.again(0));
    assert_eq!((edges(&next), edges(&t)[3].as_str()), (edges(&t), "55...."));
    [&mut t, &mut next].into_iter().for_each(|t| t.advance(b"\x1b[?1049l"));
    assert_eq!((edges(&t), edges(&next)), (FRAMED.map(String::from).to_vec(), FRAMED.map(String::from).to_vec()));
}

#[test]
fn they_are_announced() {
    let mut t = after("\x1b[c");
    assert!(String::from_utf8(t.take_replies()).unwrap().contains(";43;"));
}
