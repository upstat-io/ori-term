//! Characters that a program loads, on the screen: which cells show them, what else they are,
//! and that they come along to whoever takes over.

use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::loaded::{Loaded, Shape};
use std::sync::Arc;

const SIZE: Size = Size { rows: 4, columns: 12 };
/// Two characters, from `!` on, with the name `SP @`.
const FONT: &str = "\x1bP1;1;1;8;0;2;16;0{ @~~~~~~~~/~~~~~~~~;@@@@@@@@/@@@@@@@@\x1b\\";
const ICON: &str = "\x1b_25a1;r;cp=100000;fmt=vg;vb=0,0,1,1;fill=nonzero,fg:M0 0H1V1H0Z\x1b\\";
const OTHER: &str = "\x1b_25a1;r;cp=100000;fmt=vg;vb=0,0,1,1;fill=nonzero,fg:M0 0H1V1Z\x1b\\";

fn run(input: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 50);
    t.advance(input.as_bytes());
    t
}

fn loaded(t: &Terminal, row: usize, column: usize) -> Option<&Arc<Loaded>> {
    t.grid().row(row).loaded(column)
}

fn letters(t: &Terminal, row: usize) -> String {
    t.grid().row(row).text(0..usize::MAX)
}

/// All that is there, with what each cell shows of what was loaded.
fn all(t: &Terminal) -> Vec<(String, Vec<Option<Shape>>)> {
    let line = |n| {
        let row = t.grid().line(n).unwrap();
        (row.text(0..usize::MAX), (0..SIZE.columns).map(|c| row.loaded(c).map(|l| l.shape.clone())).collect())
    };
    t.grid().numbers().map(line).collect()
}

/// How many different ones the cells show.
fn kinds(t: &Terminal) -> usize {
    let line = |n| t.grid().line(n).unwrap();
    let ids = |n| (0..SIZE.columns).filter_map(|c| line(n).loaded(c).map(|l| l.id)).collect::<Vec<_>>();
    t.grid().numbers().flat_map(ids).collect::<std::collections::BTreeSet<_>>().len()
}

fn handed(t: &mut Terminal) -> Terminal {
    let mut next = Terminal::new(SIZE, 50);
    next.go_on(&t.again(50));
    next
}

#[test]
fn a_loaded_letter_is_shown_where_its_set_is_in_force() {
    let t = run(&format!("{FONT}!\x1b( @!\" #\x1b(B!"));
    assert_eq!(letters(&t, 0), "!\u{ef21}\u{ef22} \u{fffd}!");
    let shown: Vec<_> = (0..6).map(|c| loaded(&t, 0, c).is_some()).collect();
    assert_eq!(shown, [false, true, true, false, false, false], "a space is one, and what was not loaded shows that");
    // What takes its place among the bytes is no letter of the set.
    assert!(loaded(&run(&format!("{FONT}\x1b( @\u{ef21}")), 0, 0).is_none());
}

#[test]
fn no_usual_set_is_replaced() {
    let t = run(&format!("{}\x1b(B!\x1b(0q", FONT.replace("{ @", "{B")));
    assert_eq!((letters(&t, 0).as_str(), loaded(&t, 0, 0)), ("!\u{2500}", None));
    let t = run(&format!("{}\x1b(0q", FONT.replace("{ @", "{0")));
    assert_eq!((letters(&t, 0).as_str(), loaded(&t, 0, 0)), ("\u{2500}", None));
}

#[test]
fn text_keeps_what_it_was_printed_with() {
    let mut t = run(&format!("\u{100000}{ICON}\u{100000}{OTHER}\u{100000}"));
    assert_eq!(letters(&t, 0), "\u{100000}\u{100000}\u{100000}");
    let first = loaded(&t, 0, 1).unwrap().clone();
    assert!(loaded(&t, 0, 0).is_none() && loaded(&t, 0, 2).is_some_and(|l| *l != first));
    t.advance(b"\x1b_25a1;c\x1b\\\x1b[5;1H\r\n\r\n\r\n\r\n");
    let start = t.grid().numbers().start;
    assert_eq!(t.grid().line(start).unwrap().loaded(1), Some(&first), "also in the scrollback, and once it is cleared");
}

#[test]
fn a_loaded_letter_takes_one_column_and_moves_like_any() {
    // At the edge it goes to the next row, and what is repeated is the same.
    let t = run(&format!("{ICON}0123456789a\u{100000}\x1b[2b"));
    let shown: Vec<_> = [(0, 10), (0, 11), (1, 0), (1, 1), (1, 2)].map(|(r, c)| loaded(&t, r, c).is_some()).into();
    assert_eq!(shown, [false, true, true, true, false]);
    let t = run(&format!("{FONT}\x1b( @!\x1b[b\x1b[1;1H\x1b[2@"));
    assert_eq!((loaded(&t, 0, 0), loaded(&t, 0, 2).is_some(), loaded(&t, 0, 3).is_some()), (None, true, true));
    // An accent joins it, and it joins nothing.
    let t = run(&format!("{ICON}\u{600}\u{100000}\u{301}"));
    assert!(loaded(&t, 0, 1).is_some() && t.cursor().column == 2);
    assert_eq!(t.grid().row(0).text(1..2), "\u{100000}\u{301}");
    // What is written over it is an ordinary letter.
    assert!(loaded(&run(&format!("{ICON}\u{100000}\rx")), 0, 0).is_none());
}

#[test]
fn a_program_is_answered() {
    let answers = |input: &str| String::from_utf8(run(input).take_replies()).unwrap();
    assert_eq!(answers("\x1b_25a1;s\x1b\\"), "\x1b_25a1;s;fmt=vg\x1b\\");
    assert!(answers(ICON).contains("cp=100000;status=0"));
}

#[test]
fn a_reset_forgets_them() {
    let t = run(&format!("{ICON}{FONT}\x1b( @\x1bc!\u{100000}\x1b( @!"));
    assert_eq!((letters(&t, 0).as_str(), loaded(&t, 0, 0), loaded(&t, 0, 1)), ("!\u{100000}!", None, None));
}

#[test]
fn who_takes_over_has_them_all() {
    let screens = format!("{ICON}{FONT}\u{100000}\r\n{OTHER}a\u{100000}\u{301}\x1b[31m\u{100000}\x1b( @!\r\n\r\n\r\n\r\n0123456789a!");
    for more in ["", "\x1b[?1049h\"", "\x1b[2 P\"", "\x1b[2$~\x1b[1$}\"", "\x1b_25a1;c\x1b\\", "\x1b7\x1b(B", "\x1b)B\x0e"] {
        let mut t = run(&format!("{screens}{more}"));
        let mut next = handed(&mut t);
        assert_eq!((all(&next), next.cursor()), (all(&t), t.cursor()), "{more:?}");
        for part in ["!\"", "\u{301}", "\u{100000}", "\x0f\x1b8!", "\x1b[?1049l!", "\x1b( @\""] {
            t.advance(part.as_bytes());
            next.advance(part.as_bytes());
            assert_eq!((all(&next), next.cursor()), (all(&t), t.cursor()), "{more:?} {part:?}");
        }
        // Cells that showed the same one still share it.
        assert_eq!(kinds(&handed(&mut next)), kinds(&next), "{more:?}");
    }
}

#[test]
fn no_program_can_say_what_only_who_takes_over_is_told() {
    let mut t = run(&format!("{ICON}\u{100000}"));
    let id = loaded(&t, 0, 0).unwrap().id;
    t.advance(format!("\x1b]9110;c{id};A\x07\x1b]9110;s00\x07\x1b]9110;w\x07B").as_bytes());
    assert_eq!((letters(&t, 0).as_str(), loaded(&t, 0, 1)), ("\u{100000}B", None));
}

#[test]
fn what_is_written_down_has_only_the_characters() {
    let written = run(&format!("{ICON}\u{100000}x\r\n")).written(50);
    let mut next = Terminal::new(SIZE, 50);
    next.print_again(&written);
    assert_eq!((letters(&next, 0).as_str(), loaded(&next, 0, 0)), ("\u{100000}x", None));
}
