//! Attributes changed where text already stands.

use ori_vt::Terminal;
use ori_vt::cell::{Color, Flags, Underline};
use ori_vt::grid::Size;

fn after(text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 4, columns: 8 }, 0);
    t.advance(text.as_bytes());
    t
}

/// Which cells have an attribute, a row a line.
fn with(t: &Terminal, flag: Flags) -> String {
    let row = |r| t.grid().row(r).cells().iter().map(|c| if c.flags.has(flag) { '#' } else { '.' }).collect::<String>();
    (0..4).map(row).collect::<Vec<_>>().join("|")
}

const FULL: &str = "abcdefgh\r\nabcdefgh\r\nabcdefgh\r\nabcdefgh";

#[test]
fn a_change_runs_with_the_text_or_keeps_to_the_rectangle() {
    let t = after(&format!("{FULL}\x1b[1;3;3;5;1$r"));
    assert_eq!(with(&t, Flags::BOLD), "..######|########|#####...|........");
    let t = after(&format!("{FULL}\x1b[2*x\x1b[1;3;3;5;1$r"));
    assert_eq!(with(&t, Flags::BOLD), "..###...|..###...|..###...|........");
    // Read from the first to the last, it may end left of where it began.
    let t = after(&format!("{FULL}\x1b[1;6;2;2;1$r"));
    assert_eq!(with(&t, Flags::BOLD), ".....###|##......|........|........");
    for ends in ["\x1b[*x", "\x1b[1*x", "\x1b[!p", "\x1bc"] {
        let t = after(&format!("\x1b[2*x{ends}\x1b[1;3;2;5;1$r"));
        assert_eq!(with(&t, Flags::BOLD), "..######|#####...|........|........", "{ends:?}");
    }
    for nothing in ["\x1b[2;2;1;1;1$r", "\x1b[2*x\x1b[1;6;2;2;1$r", "\x1b[1;6;1;2;1$r", "\x1b[9;9;9;9;1$r"] {
        assert_eq!(with(&after(nothing), Flags::BOLD), "........|........|........|........", "{nothing:?}");
    }
}

#[test]
fn a_change_leaves_the_text_and_all_that_it_does_not_name() {
    let t = after("\x1b[1;31m\x1b]8;;https://a.example/\x07\x1b[1\"qe\u{301}x\x1b[0m\x1b]8;;\x07\x1b[1;1;1;2;4:3;48;2;1;2;3;58;5;9$r");
    let row = t.grid().row(0);
    let cell = row.cells()[0];
    assert_eq!((cell.fg, cell.bg), (Color::indexed(1), Color::rgb(1, 2, 3)));
    assert!(cell.flags.has(Flags::BOLD.with(Flags::PROTECTED)) && cell.flags.underline() == Underline::Curly);
    let rare = row.extra(0).unwrap();
    assert_eq!((rare.cluster.as_deref(), rare.underline_color), (Some("e\u{301}"), Color::indexed(9)));
    assert_eq!(rare.link.as_ref().unwrap().uri, "https://a.example/");
    assert_eq!(row.cells()[2], Default::default());
}

#[test]
fn without_a_number_all_attributes_go() {
    for none in ["", ";0", ";"] {
        let t = after(&format!("\x1b[1;4;31;58;5;9mab\x1b[1;1;1;1{none}$r"));
        let row = t.grid().row(0);
        assert_eq!((row.cells()[0].flags, row.cells()[0].fg), (Flags::default(), Color::DEFAULT), "{none:?}");
        assert!(row.extra(0).is_none());
        assert!(row.cells()[1].flags.has(Flags::BOLD));
    }
}

#[test]
fn attributes_are_turned_around_and_back() {
    let line = |t: &Terminal, c: usize| t.grid().row(0).cells()[c].flags.underline();
    let t = after("a\x1b[1;4;7mb\x1b[1;1;1;3;1;4;7$t");
    assert_eq!(with(&t, Flags::BOLD.with(Flags::REVERSE)), "#.#.....|........|........|........");
    assert_eq!((line(&t, 0), line(&t, 1)), (Underline::Single, Underline::None));
    let all = Flags::BOLD.with(Flags::BLINK).with(Flags::REVERSE);
    for every in ["", ";0"] {
        assert_eq!(with(&after(&format!("\x1b[1;1;1;2{every}$t")), all), "##......|........|........|........");
    }
    assert_eq!(with(&after("\x1b[1;1;1;2;1;1$t"), Flags::BOLD), "........|........|........|........");
    assert_eq!(with(&after("\x1b[1;1;1;2;8$t"), Flags::HIDDEN), "##......|........|........|........");
}

#[test]
fn half_a_wide_character_takes_the_other_along() {
    let t = after("a中b\x1b[2*x\x1b[1;3;1;3;7$r");
    assert_eq!(with(&t, Flags::REVERSE), ".##.....|........|........|........");
    let row = t.grid().row(0);
    assert_eq!((row.cells()[1].ch, row.cells()[1].flags.has(Flags::WIDE), row.cells()[2].flags.has(Flags::SPACER)), ('中', true, true));
}

#[test]
fn corners_count_from_the_origin_and_stay_within_the_margins() {
    let t = after("\x1b[2;3r\x1b[?69h\x1b[3;6s\x1b[?6h\x1b[1;2;9;2;1$r");
    assert_eq!(with(&t, Flags::BOLD), "........|...###..|..##....|........");
}

#[test]
fn many_underline_colours_in_one_row_do_not_mix_up() {
    let mut t = after("abcdefgh");
    for round in 0..30u8 {
        for column in 1..9u8 {
            t.advance(format!("\x1b[1;{column};1;{column};58;5;{}$r", round * 8 + column).as_bytes());
        }
        let row = t.grid().row(0);
        for column in 1..9u8 {
            let color = row.extra(column as usize - 1).unwrap().underline_color;
            assert_eq!(color, Color::indexed(round * 8 + column));
        }
        t.advance(b"\x1b[1;1;1;8;1$t");
    }
}

#[test]
fn whoever_takes_a_terminal_over_knows_which_extent_is_set() {
    let mut next = after("");
    next.go_on(&after("\x1b[2*x").again(0));
    next.advance(b"\x1b[1;3;2;4;1$r");
    assert_eq!(with(&next, Flags::BOLD), "..##....|..##....|........|........");
}

fn answer(text: &str, allowed: bool) -> String {
    let mut t = after("");
    t.give_sums(allowed);
    t.advance(text.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn a_sum_of_the_screen_is_told_only_to_whom_may_know() {
    let ask = "A\x1b[7;1;1;1;1;1*y";
    assert_eq!(answer(ask, false), "");
    assert_eq!(answer(ask, true), "\x1bP7!~FFBF\x1b\\");
    assert_eq!(answer(&format!("\x1bc{ask}"), true), "\x1bP7!~FFBF\x1b\\");
    assert_eq!(answer(&format!("\x1bc{ask}"), false), "");
}

#[test]
fn a_sum_counts_what_it_is_told_to() {
    let sum = |how: u16, text: &str| answer(&format!("{text}\x1b[{how}#y\x1b[1;1;1;1;1;4*y"), true);
    let is = |n: u16| format!("\x1bP1!~{n:04X}\x1b\\");
    assert_eq!(sum(0, "AB"), is(131u16.wrapping_neg()));
    assert_eq!(sum(1, "AB"), is(131));
    // A blank says something only if it looks like something.
    assert_eq!(sum(1, "A B"), is(131));
    assert_eq!(sum(1, "A\x1b[7m B"), is(65 + 0x20 + 0x20 + 66 + 0x20));
    assert_eq!(sum(5, "A B"), is(131 + 64));
    assert_eq!(sum(1, "\x1b[1;4;5;7;8m\x1b[1\"qA"), is(65 + 0xfc));
    assert_eq!(sum(3, "\x1b[1;4;5;7;8m\x1b[1\"qA"), is(65));
    assert_eq!((sum(1, "中"), sum(17, "中")), (is(27), is('中' as u16)));
    assert_eq!((sum(1, "e\u{301}"), sum(17, "e\u{301}")), (is(101), is(101 + 0x301)));
    assert_eq!(sum(0, ""), is(0));
}

#[test]
fn what_all_cells_of_a_rectangle_share_is_told() {
    let common = |text: &str| answer(&format!("{text}\x1b[1;1;1;2#|"), false);
    assert_eq!(common("\x1b[1;3;31;44mab"), "\x1b[0;1;3;38:5:1;48:5:4m");
    assert_eq!(common("\x1b[1;3;4:3;31;44ma\x1b[23;4:1;32mb"), "\x1b[0;1;48:5:4m");
    assert_eq!(common("\x1b[4:3;58;5;9mab"), "\x1b[0;4:3;58:5:9m");
    assert_eq!(common(""), "\x1b[0m");
    // Sent back, it makes the same.
    let t = after(&format!("\x1b[1;4:3;31mab{}c", common("\x1b[1;4:3;31mab")));
    let cells = t.grid().row(0).cells();
    assert_eq!((cells[0].flags, cells[0].fg), (cells[2].flags, cells[2].fg));
}
