//! A window that changes its size before the consoles of Windows. That of the system knows no
//! scrollback, and the newer one leaves all to the terminal.

use ori_vt::Terminal;
use ori_vt::grid::Size;

const CELL: (u16, u16) = (8, 16);

fn screen(t: &Terminal) -> Vec<String> {
    (0..t.grid().size().rows).map(|r| t.grid().row(r).text(0..usize::MAX).trim_end().to_string()).collect()
}

/// All lines from the oldest on.
fn all(t: &mut Terminal) -> Vec<String> {
    while t.rewrap_more(1000) {}
    let grid = t.grid();
    let mut out = vec![String::new()];
    for row in grid.numbers().filter_map(|n| grid.line(n)) {
        out.last_mut().unwrap().push_str(&row.text(0..usize::MAX));
        if !row.wrapped {
            out.push(String::new());
        }
    }
    out.iter().map(|l| l.trim_end().to_string()).filter(|l| !l.is_empty()).collect()
}

/// What the console sends once its window has another size: its rows from the top.
fn drawn(t: &mut Terminal, rows: &[String]) {
    let Size { rows: height, columns } = t.grid().size();
    let line = |n| rows.get(n).map_or("", String::as_str);
    // After a full row the cursor still stands on its last letter.
    let lines: Vec<String> = (0..height).map(|n| format!("{}{}", line(n), if line(n).len() < columns { "\x1b[K" } else { "" })).collect();
    let last = rows.iter().rposition(|r| !r.is_empty()).unwrap() + 1;
    t.advance(format!("\x1b[H{}\x1b[{last};4H", lines.join("\r\n")).as_bytes());
}

fn told(t: &mut Terminal) -> Vec<String> {
    let told: Vec<String> = (0..30).map(|n| format!("line {n}")).collect();
    told.iter().for_each(|l| t.advance(format!("{l}\r\n").as_bytes()));
    t.advance(b"P> ");
    [told, vec!["P>".into()]].concat()
}

fn terminal(rows: usize, columns: usize) -> Terminal {
    let mut t = Terminal::new(Size { rows, columns }, 1000);
    t.set_redrawn(true);
    t
}

#[test]
fn a_window_made_lower_and_higher_loses_no_line() {
    let mut t = terminal(12, 40);
    let told = told(&mut t);
    for _ in 0..4 {
        t.resize(Size { rows: 6, columns: 40 }, CELL);
        let rows = screen(&t);
        assert_eq!((rows[0].as_str(), rows[5].as_str()), ("line 25", "P>"));
        t.resize(Size { rows: 12, columns: 40 }, CELL);
        assert_eq!(screen(&t)[..6], rows, "a row was brought back");
        drawn(&mut t, &rows);
    }
    assert_eq!(all(&mut t), told);
}

#[test]
fn a_program_on_the_alternate_screen_meanwhile_and_a_reset_change_nothing() {
    let mut t = terminal(12, 40);
    t.advance(b"\x1bc");
    let told = told(&mut t);
    t.advance(b"\x1b[?1049h");
    t.resize(Size { rows: 6, columns: 40 }, CELL);
    t.resize(Size { rows: 12, columns: 40 }, CELL);
    t.advance(b"\x1b[?1049l");
    // The console changed its own screen only now, from the first size to the last.
    let rows = screen(&t);
    assert_eq!(rows[0], "line 19");
    drawn(&mut t, &rows);
    t.advance(b"\x1b[?1049h");
    t.resize(Size { rows: 6, columns: 40 }, CELL);
    t.advance(b"\x1b[?1049l");
    assert_eq!(screen(&t)[0], "line 25");
    assert_eq!(all(&mut t), told);
}

#[test]
fn a_line_across_the_top_is_wrapped_only_where_the_console_has_it() {
    let mut t = terminal(4, 10);
    t.advance(b"0123456789abcdefghijABCDEFGHIJ\r\none\r\ntwo\r\nP> ");
    assert_eq!(screen(&t), ["ABCDEFGHIJ", "one", "two", "P>"]);
    for (columns, first) in [(30, "ABCDEFGHIJ"), (5, "FGHIJ"), (12, "FGHIJ")] {
        t.resize(Size { rows: 4, columns }, CELL);
        let rows = screen(&t);
        assert_eq!(rows, [first, "one", "two", "P>"]);
        drawn(&mut t, &rows);
    }
    assert_eq!(all(&mut t), ["0123456789abcdefghij", "ABCDE", "FGHIJ", "one", "two", "P>"]);
}

#[test]
fn lines_wrapped_on_the_screen_join_again_and_leave_room_below() {
    let mut t = terminal(6, 10);
    t.advance(b"zero\r\none\r\n0123456789abcdefghijABCDE\r\ntwo\r\nP> ");
    assert_eq!(screen(&t)[0], "one");
    t.resize(Size { rows: 6, columns: 30 }, CELL);
    assert_eq!(screen(&t), ["one", "0123456789abcdefghijABCDE", "two", "P>", "", ""]);
}

#[test]
fn elsewhere_a_window_that_grows_shows_what_it_had() {
    let mut t = terminal(12, 40);
    t.set_redrawn(false);
    told(&mut t);
    t.resize(Size { rows: 6, columns: 40 }, CELL);
    t.resize(Size { rows: 12, columns: 40 }, CELL);
    assert_eq!(screen(&t)[0], "line 19");
}

fn cursor_row(t: &Terminal) -> usize {
    t.cursor().row
}

/// Long lines, then a prompt at the bottom.
fn steady(columns: usize) -> Terminal {
    let mut t = Terminal::new(Size { rows: 12, columns }, 1000);
    t.set_steady(true);
    (0..40).for_each(|n| t.advance(format!("line {n} {}\r\n", "x".repeat(25)).as_bytes()));
    t.advance(b"P> ");
    t
}

#[test]
fn before_the_newer_console_the_prompt_keeps_its_row_whatever_the_size() {
    for sizes in [vec![(12, 20), (12, 40)], vec![(12, 60), (12, 40)], vec![(6, 40), (12, 40)], vec![(6, 20), (12, 40)], vec![(20, 40), (12, 40)], vec![(6, 20), (9, 60), (12, 40)], vec![(8, 40), (5, 40), (12, 40)], vec![(5, 40), (8, 40), (12, 40)], [(6, 40), (12, 40)].repeat(3)] {
        let mut t = steady(40);
        let before = all(&mut t);
        for (rows, columns) in sizes {
            t.resize(Size { rows, columns }, CELL);
            while columns == 60 && t.rewrap_more(5) {}
            let row = 11.min(rows - 1);
            assert_eq!((cursor_row(&t), screen(&t)[row].as_str()), (row, "P>"), "at {columns}x{rows}");
            assert!(screen(&t)[..row].iter().all(|l| !l.is_empty()) && screen(&t)[row + 1..].iter().all(String::is_empty));
        }
        assert_eq!(all(&mut t), before);
    }
}

#[test]
fn a_prompt_goes_up_only_where_no_lines_are_left_to_fill_with() {
    let mut t = Terminal::new(Size { rows: 12, columns: 10 }, 1000);
    t.set_steady(true);
    t.advance(b"0123456789abcdefghij\r\nP> ");
    assert_eq!(cursor_row(&t), 2);
    t.resize(Size { rows: 12, columns: 30 }, CELL);
    assert_eq!(screen(&t)[..3], ["0123456789abcdefghij", "P>", ""]);
}

#[test]
fn rows_below_the_prompt_are_not_lost_for_it() {
    let mut t = steady(40);
    t.advance(b"\x1b[4;1Hhere");
    let before = all(&mut t);
    for (rows, columns) in [(12, 20), (12, 40), (8, 40)] {
        t.resize(Size { rows, columns }, CELL);
        assert!(screen(&t)[cursor_row(&t)].starts_with("here"));
    }
    assert!(all(&mut t).len() >= before.len() - 4, "only what is below the last row can go");
}

fn sized(t: &mut Terminal, rows: &[usize]) -> usize {
    rows.iter().for_each(|&rows| t.resize(Size { rows, columns: 40 }, CELL));
    cursor_row(t)
}

#[test]
fn what_is_printed_between_two_sizes_stays_where_it_was_printed() {
    let mut t = steady(40);
    sized(&mut t, &[6]);
    t.advance(b"dir\r\nfile\r\nP> ");
    let before = all(&mut t);
    assert_eq!(sized(&mut t, &[12]), 5);
    assert_eq!((screen(&t)[4].as_str(), screen(&t)[5].as_str()), ("file", "P>"));
    assert_eq!(all(&mut t), before);
    // A letter alone is enough, on the row that the prompt has already.
    let mut t = steady(40);
    sized(&mut t, &[6]);
    t.advance(b"d");
    assert_eq!(sized(&mut t, &[12, 8, 12]), 5);
}

#[test]
fn a_cursor_moved_to_another_row_belongs_there() {
    let mut t = steady(40);
    sized(&mut t, &[6]);
    t.advance(b"\x1b[3;1H");
    assert_eq!(sized(&mut t, &[12]), 2);
    // The console puts it where it is told that it stands.
    let mut t = steady(40);
    sized(&mut t, &[6]);
    t.advance(b"\x1b[6;4H");
    assert_eq!(sized(&mut t, &[12]), 11);
}

#[test]
fn a_prompt_has_its_row_again_after_a_program_on_the_alternate_screen() {
    let mut t = steady(40);
    let before = screen(&t);
    t.advance(b"\x1b[?1049h");
    sized(&mut t, &[6]);
    t.advance(b"\x1b[Hsome text\x1b[2;2Hmore");
    sized(&mut t, &[9, 12]);
    t.advance(b"\x1b[?1049l");
    assert_eq!((cursor_row(&t), screen(&t)), (11, before));
}

#[test]
fn only_before_the_newer_console_does_a_cursor_go_back() {
    // That of the system leaves it where it is, and elsewhere the lines come down with it.
    for (redrawn, row) in [(true, 5), (false, 11)] {
        let mut t = terminal(12, 40);
        t.set_redrawn(redrawn);
        told(&mut t);
        assert_eq!(sized(&mut t, &[6, 12]), row);
        t.advance(b"\x1b[3;1H");
        assert_eq!(sized(&mut t, &[6, 12]), if redrawn { 2 } else { 6 });
    }
}

#[test]
fn a_shell_taken_up_again_has_its_prompt_where_it_was_left() {
    let mut old = steady(40);
    sized(&mut old, &[6]);
    let state = old.again(1000);
    let mut t = Terminal::new(Size { rows: 6, columns: 40 }, 1000);
    t.set_steady(true);
    t.go_on(&state);
    let before = all(&mut t);
    // The row from before that size is not known any more.
    assert_eq!(sized(&mut t, &[12]), 5);
    assert_eq!(sized(&mut t, &[6, 4, 12]), 5);
    assert_eq!(all(&mut t), before);
}
