//! Cursors that a program shows beside its own, by kitty's rules.

use ori_vt::grid::Size;
use ori_vt::terminal::{CursorShape, ExtraShape, ExtraTint, Terminal, UsualCursor};

fn run(text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 4, columns: 8 }, 100);
    t.advance(text.as_bytes());
    t
}

fn places(t: &Terminal) -> Vec<(usize, usize, ExtraShape)> {
    (0..t.grid().size().rows).flat_map(|row| t.extra_cursors().on(row).map(move |(column, shape)| (row, column, shape))).collect()
}

fn asked(t: &mut Terminal, what: &str) -> String {
    t.take_replies();
    t.advance(what.as_bytes());
    String::from_utf8(t.take_replies()).unwrap().replace('\x1b', "")
}

#[test]
fn cursors_stand_where_they_are_put() {
    use ExtraShape::*;
    let t = run("\x1b[2;3H\x1b[>29;0 q\x1b[>1;2:1:1:1:2:9:9:3 q\x1b[>3;4:3:7:9:9 q\x1b[>2;2:4:1;2:0:5;7:1:1 q");
    // What is outside is left out, and numbers without a partner are nothing.
    assert_eq!(places(&t), [(0, 0, Block), (0, 1, Block), (1, 2, Same), (2, 6, Underline), (2, 7, Underline), (3, 0, Bar), (3, 6, Underline), (3, 7, Underline)]);
}

#[test]
fn a_hundred_in_one_sequence_all_arrive() {
    let mut t = Terminal::new(Size { rows: 100, columns: 80 }, 0);
    let pairs: String = (1..=100).map(|n| format!(":{n}:{}", n % 80 + 1)).collect();
    t.advance(format!("\x1b[>1;2{pairs} q").as_bytes());
    assert_eq!(places(&t).len(), 100);
}

#[test]
fn they_go_with_the_screen_and_not_with_its_text() {
    let set = "\x1b[>1;2:2:2 q";
    for gone in ["\x1b[2J", "\x1b[3J", "\x1b[22J", "\x1bc", "\x1b[?1049h", "\x1b[>0;4 q", "\x1b[>0;2:2:2 q", "\x1b[>0;4:1:1:4:8 q"] {
        assert_eq!(places(&run(&format!("{set}{gone}"))), [], "{gone:?}");
    }
    for stays in ["\r\n\n\n\n\n\n", "\x1b[J", "\x1b[K", "\x1b[?25l", "\x1bM", "x"] {
        assert_eq!(places(&run(&format!("{set}{stays}"))).len(), 1, "{stays:?}");
    }
    let mut t = run(&format!("{set}\x1b[>1;2:4:8 q"));
    t.resize(Size { rows: 3, columns: 5 }, (8, 16));
    assert_eq!(places(&t), [(1, 1, ExtraShape::Block)]);
}

#[test]
fn a_program_can_ask() {
    let mut t = run("");
    assert_eq!(asked(&mut t, "\x1b[> q"), "[>1;2;3;29;30;40;100;101 q");
    assert_eq!(asked(&mut t, "\x1b[>100 q"), "[>100 q");
    assert_eq!(asked(&mut t, "\x1b[>1;4:1:2:2:4 q\x1b[>29;2:4:8 q\x1b[>100 q"), "[>100;1:4:1:2:1:4;1:4:2:2:2:4;29:2:4:8 q");
    assert_eq!(asked(&mut t, "\x1b[>30;2:1:2:3 q\x1b[>40;5:200 q\x1b[>101 q"), "[>101;30:2:1:2:3;40:5:200 q");
    // A colour that is none changes nothing.
    assert_eq!(asked(&mut t, "\x1b[>30;2:1:2 q\x1b[>40;9 q\x1b[>30;2:1:2:300 q\x1b[>40;1 q\x1b[>101 q"), "[>101;30:2:1:2:3;40:1 q");
    assert_eq!((t.extra_cursors().text, t.extra_cursors().back), (ExtraTint::Own([1, 2, 3]), ExtraTint::Swapped));
    // The name of the terminal is asked for by nearly the same.
    assert!(asked(&mut t, "\x1b[>q").contains("ori-term"));
}

#[test]
fn asking_costs_no_more_than_it_is_worth() {
    let mut t = Terminal::new(Size { rows: 200, columns: 400 }, 0);
    let many: String = (0..200).flat_map(|row| (0..4).map(move |_| row)).enumerate().map(|(n, row)| format!("\x1b[>{};4:{}:{}:{}:{} q", n % 3 + 1, row + 1, n % 4 * 100 + 1, row + 1, n % 4 * 100 + 50)).collect();
    t.advance(many.as_bytes());
    (1..200).for_each(|n| t.advance(format!("\x1b[>2;4:1:{}:200:{} q", n * 2, n * 2).as_bytes()));
    assert!(asked(&mut t, "\x1b[>100 q").len() < 32 << 10);
}

#[test]
fn the_usual_cursor_shows_until_a_program_chooses_one() {
    let mut t = run("");
    let mut now = |blinks, bytes: &str| {
        t.set_usual_cursor(UsualCursor { shape: CursorShape::Bar, blinks });
        t.advance(bytes.as_bytes());
        (t.cursor_shape(), t.cursor_blinks(), asked(&mut t, "\x1bP$q q\x1b\\"))
    };
    let (block, bar, line) = (CursorShape::Block, CursorShape::Bar, CursorShape::Underline);
    let is = |shape, blinks, code| (shape, blinks, format!("P1$r{code} q\\"));
    assert_eq!(now(None, ""), is(bar, false, 6));
    assert_eq!(now(None, "\x1b[?12h"), is(bar, true, 5));
    // What programs send to show the cursor again is no choice.
    assert_eq!(now(Some(true), "\x1b[?12l\x1b[?25h"), is(bar, true, 5));
    assert_eq!(now(Some(true), "\x1b[2 q"), is(block, false, 2));
    assert_eq!(now(Some(true), "\x1b[3 q"), is(line, true, 3));
    assert_eq!(now(Some(false), ""), is(line, false, 4));
    for back in ["\x1b[0 q", "\x1b[2 q\x1b[ q", "\x1b[2 q\x1bc"] {
        assert_eq!(now(Some(true), back), is(bar, true, 5), "{back:?}");
    }
}

#[test]
fn a_terminal_that_is_drawn_again_leaves_the_usual_cursor_to_the_new_one() {
    for (bytes, shape) in [("", CursorShape::Bar), ("\x1b[4 q", CursorShape::Underline), ("\x1b[4 q\x1b[0 q", CursorShape::Bar)] {
        let (mut t, mut next) = (run(bytes), run(""));
        next.set_usual_cursor(UsualCursor { shape: CursorShape::Bar, blinks: None });
        next.advance(&t.again(1 << 16));
        assert_eq!(next.cursor_shape(), shape, "{bytes:?}");
    }
}

#[test]
fn the_pointer_has_a_shape_for_each_screen() {
    let mut t = run("\x1b]22;pointer\x1b\\");
    assert_eq!(t.pointer_shape(), Some("pointer"));
    t.advance(b"\x1b[?1049h");
    assert_eq!(t.pointer_shape(), None);
    t.advance(b"\x1b]22;>wait\x07");
    assert_eq!(asked(&mut t, "\x1b]22;?__current__,nonsense\x1b\\"), "]22;wait,0\\");
    t.advance(b"\x1b[?1049l");
    assert_eq!(t.pointer_shape(), Some("pointer"));
    t.advance(b"\x1bc");
    assert_eq!(t.pointer_shape(), None);
}
