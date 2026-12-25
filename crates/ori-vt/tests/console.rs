//! A window that changes its size before the console of Windows, which knows no scrollback.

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
