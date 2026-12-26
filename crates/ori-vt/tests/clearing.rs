//! What stays when the person clears a terminal, and what is gone.

use ori_vt::Terminal;
use ori_vt::cell::Mark;
use ori_vt::grid::{Point, Size};

const A: &str = "\x1b]133;A\x07";
const B: &str = "\x1b]133;B\x07";
const C: &str = "\x1b]133;C\x07";

fn run(rows: usize, columns: usize, text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows, columns }, 100);
    t.advance(text.as_bytes());
    t
}

fn all(t: &Terminal) -> Vec<String> {
    let grid = t.grid();
    let width = grid.size().columns;
    let mut lines: Vec<_> = grid.numbers().map(|n| grid.line(n).unwrap().text(0..width).trim_end().to_string()).collect();
    lines.truncate(lines.iter().rposition(|l| !l.is_empty()).map_or(0, |last| last + 1));
    lines
}

#[test]
fn a_prompt_stays_whole_with_what_is_typed_at_it() {
    let before = format!("{A}$ {B}seq 9\r\n{C}1\r\n2\r\n3\r\n4\r\n5\r\n\x1b]133;D;0\x07");
    let mut t = run(6, 20, &format!("{before}{A}~/src\r\n$ {B}echo a line that is longer"));
    let cursor = t.cursor();
    let number = t.grid().number(cursor.row);
    t.clear(true);
    assert_eq!(all(&t), ["~/src", "$ echo a line that i", "s longer"]);
    assert_eq!(t.cursor(), Point { row: 2, column: cursor.column });
    assert_eq!(t.grid().number(2), number, "lines keep their numbers");
    assert_eq!(t.grid().mark(t.grid().number(0)), Some(Mark::Prompt));
    // The shell goes on where it was.
    t.advance(format!("!\r\n{C}ok\r\n").as_bytes());
    assert_eq!(all(&t), ["~/src", "$ echo a line that i", "s longer!", "ok"]);
}

#[test]
fn without_marks_the_line_with_the_cursor_stays() {
    let mut t = run(4, 10, "a\r\nb\r\nc\r\nd\r\n$ echo and more");
    t.clear(true);
    assert_eq!(all(&t), ["$ echo and", " more"]);
    assert_eq!(t.cursor(), Point { row: 1, column: 5 });
    // Twice changes nothing.
    t.clear(true);
    assert_eq!(all(&t), ["$ echo and", " more"]);
}

#[test]
fn while_a_program_prints_nothing_of_before_is_left() {
    let mut t = run(4, 20, &format!("{A}$ {B}yes\r\n{C}"));
    (0..50).for_each(|n| t.advance(format!("line {n}\r\n").as_bytes()));
    t.advance(b"half");
    t.clear(true);
    assert_eq!(all(&t), ["half"]);
    t.advance(b" done\r\nnext");
    assert_eq!(all(&t), ["half done", "next"]);
}

#[test]
fn a_prompt_higher_than_the_screen_loses_nothing_on_it() {
    let mut t = run(3, 10, &format!("{A}$ {B}1\r\n2\r\n3\r\n4\r\n5"));
    t.clear(true);
    assert_eq!(all(&t), ["3", "4", "5"]);
}

#[test]
fn the_scrollback_alone_goes_and_the_screen_stays() {
    let mut t = run(3, 10, "1\r\n2\r\n3\r\n4\r\n5");
    let cursor = t.cursor();
    t.clear(false);
    assert_eq!((all(&t), t.cursor()), (vec!["3".into(), "4".into(), "5".into()], cursor));
}

#[test]
fn a_full_screen_program_keeps_its_picture() {
    let mut t = run(3, 10, "1\r\n2\r\n3\r\n4\r\n5\x1b[?1049h\x1b[Hpicture");
    t.clear(true);
    assert_eq!(all(&t), ["picture"]);
    t.advance(b"\x1b[?1049l");
    assert_eq!(all(&t), ["3", "4", "5"]);
}

#[test]
fn colours_of_the_program_do_not_fill_what_comes_free() {
    let mut t = run(3, 10, "1\r\n2\r\n\x1b[41mred");
    t.clear(true);
    assert_eq!(all(&t), ["red"]);
    let last = t.grid().line(t.grid().number(2)).unwrap();
    assert!(last.cells().iter().all(|c| c.bg == Default::default()));
}

#[test]
fn a_place_to_come_back_to_moves_with_its_line() {
    let mut t = run(4, 10, "1\r\n2\r\n$ \x1b7ls");
    t.clear(true);
    t.advance(b"\x1b8cd");
    assert_eq!(all(&t), ["$ cd"]);
}

#[test]
fn one_row_alone_can_stay_and_nothing_below_it() {
    let mut t = run(6, 20, &format!("1\r\n2\r\n{A}~/src\r\n$ {B}ls\x1b7\r\nlist\r\nmore\x1b8"));
    let number = t.grid().number(3);
    t.clear_to_row();
    assert_eq!((all(&t), t.cursor()), (vec!["$ ls".into()], Point { row: 0, column: 4 }));
    assert_eq!(t.grid().number(0), number, "lines keep their numbers");
    t.advance(b" -l\r\nout");
    assert_eq!(all(&t), ["$ ls -l", "out"]);

    // Of a line that goes on for several rows it is the one with the cursor.
    let mut t = run(4, 10, "a\r\n$ echo and more");
    t.clear_to_row();
    assert_eq!((all(&t), t.cursor()), (vec![" more".into()], Point { row: 0, column: 5 }));
}

#[test]
fn with_the_cursor_at_the_top_the_rows_below_stay() {
    let mut t = run(4, 10, "1\r\n2\r\n3\r\n4\r\n5\x1b[H");
    t.clear_to_row();
    assert_eq!(all(&t), ["2", "3", "4", "5"]);
}

#[test]
fn one_row_is_kept_behind_no_full_screen_program() {
    let mut t = run(3, 10, "1\r\n2\r\n3\r\n4\x1b[?1049h\x1b[2;1Hpicture");
    t.clear_to_row();
    assert_eq!(all(&t), ["", "picture"]);
    t.advance(b"\x1b[?1049l");
    assert_eq!(all(&t), ["2", "3", "4"]);
}
