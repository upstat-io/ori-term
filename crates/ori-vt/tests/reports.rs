//! What programs are told when they ask for the state of the terminal, and the way back.

use ori_vt::grid::Size;
use ori_vt::palette::Slot;
use ori_vt::terminal::{Event, Terminal};

const SIZE: Size = Size { rows: 5, columns: 20 };

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 50);
    t.advance(bytes.as_bytes());
    t.take_replies();
    t
}

fn replies(t: &mut Terminal, asked: &str) -> String {
    t.advance(asked.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn a_program_finds_out_how_wide_ambiguous_letters_are() {
    let asked = "\r\u{25bd}\x1b[6n";
    let mut t = after("");
    assert_eq!(replies(&mut t, asked), "\x1b[1;2R");
    t.set_ambiguous_wide(true);
    assert_eq!(replies(&mut t, asked), "\x1b[1;3R");
}

#[test]
fn only_what_the_owner_allows_is_told_as_something_the_terminal_does() {
    let has = |t: &mut Terminal, number: &str| replies(t, "\x1b[c").trim_end_matches('c').split(';').any(|n| n == number);
    let mut t = after("");
    assert!(!has(&mut t, "8") && has(&mut t, "11"));
    t.set_key_texts(true);
    t.set_status_lines(false);
    assert!(has(&mut t, "8") && !has(&mut t, "11"));
    t.set_status_lines(true);
    let all = replies(&mut t, "\x1b[c");
    assert!(all.split(';').count() <= 16 && all.ends_with(";52c"), "Neovim reads no more, and looks for the last: {all}");
    let told = replies(&mut t, "\x1b[c");
    assert_eq!(replies(&mut t, "\x1bZ"), told);
}

#[test]
fn iterm2_is_told_of_wide_ambiguous_letters_only_while_they_are() {
    let asked = "\x1b]1337;Capabilities\x07";
    let mut t = after("");
    let narrow = replies(&mut t, asked);
    t.set_ambiguous_wide(true);
    assert_eq!(replies(&mut t, asked), narrow.replace("\x1b\\", "Aw\x1b\\"));
}

#[test]
fn whether_text_is_protected_is_told() {
    let mut t = after("");
    let asked = "\x1bP$q\"q\x1b\\";
    assert_eq!(replies(&mut t, asked), "\x1bP1$r0\"q\x1b\\");
    assert_eq!(replies(&mut t, &format!("\x1b[1\"q{asked}")), "\x1bP1$r1\"q\x1b\\");
}

/// A report as the sequence that brings it back.
fn back(report: &str) -> String {
    report.replacen("$u", "$t", 1).replacen("$s", "$p", 1)
}

const CURSOR: &str = "\x1b[1$w";
const TABS: &str = "\x1b[2$w";
const COLORS: &str = "\x1b[2;2$u";

#[test]
fn a_cursor_is_taken_along_and_brought_back() {
    let usual = "\x1bP1$u1;1;1;@;@;@;0;2;@;BBBB\x1b\\";
    let mut t = after("");
    assert_eq!(replies(&mut t, CURSOR), usual);
    for (set, told) in [
        ("\x1b[3;7H\x1b[1;4;5;7m", "3;7;1;O;@;@;0;2;@;BBBB"),
        ("\x1b[8m\x1b[1\"q", "1;1;1;P;A;@;0;2;@;BBBB"),
        ("\x1b[1;20Hx", "1;20;1;@;@;H;0;2;@;BBBB"),
        ("\x1b(0\x1b)>\x1b*%5\x1b/A\x0e\x1b|", "1;1;1;@;@;@;1;3;H;0>%5A"),
        ("\x1bN", "1;1;1;@;@;B;0;2;@;BBBB"),
        ("\x1bO", "1;1;1;@;@;D;0;2;@;BBBB"),
        ("\x1b[3 P\x1b[2;2H", "2;2;3;@;@;@;0;2;@;BBBB"),
    ] {
        let mut t = after(set);
        let report = replies(&mut t, CURSOR);
        assert_eq!(report, format!("\x1bP1$u{told}\x1b\\"), "{set:?}");
        let mut other = after("");
        assert_eq!(replies(&mut other, &back(&report)), "");
        assert_eq!(replies(&mut other, CURSOR), report, "{set:?}");
        assert_eq!(replies(&mut t, &format!("{}{CURSOR}", back(usual))), usual, "{set:?}");
    }
}

#[test]
fn what_a_cursor_report_has_no_room_for_stays() {
    let mut t = after("\x1b[3;4:3;31m");
    let report = replies(&mut t, CURSOR);
    assert_eq!(replies(&mut t, &format!("{}\x1bP$qm\x1b\\", back(&report))), "\x1bP1$r0;3;4:3;38:5:1m\x1b\\");
}

#[test]
fn a_wrap_that_waits_is_only_brought_back_to_an_edge() {
    let mut t = after("\x1bP1$t1;5;1;@;@;H;0;2;@;BBBB\x1b\\x");
    assert_eq!(replies(&mut t, "\x1b[6n"), "\x1b[1;6R");
    t.advance(b"\x1bP1$t1;20;1;@;@;H;0;2;@;BBBB\x1b\\x");
    assert_eq!(replies(&mut t, "\x1b[6n"), "\x1b[2;2R");
}

#[test]
fn the_place_of_a_reported_cursor_counts_from_the_margins() {
    let mut t = after("\x1b[2;4r\x1b[?6h\x1b[2;3H");
    let report = replies(&mut t, CURSOR);
    assert_eq!(report, "\x1bP1$u2;3;1;@;@;A;0;2;@;BBBB\x1b\\");
    t.advance(b"\x1b[?6l\x1b[H");
    assert_eq!(replies(&mut t, &format!("{}\x1b[6n\x1b[?6l", back(&report))), "\x1b[2;3R");
    assert_eq!(t.cursor().row, 0, "the end of origin mode goes to the first row");
}

#[test]
fn a_loaded_set_is_not_told_by_the_name_that_its_program_chose() {
    let mut t = after("\x1bP1;1;1;8;0;2;16;0{ @~~~~~~~~/~~~~~~~~\x1b\\\x1b( @\x1bP1;2;1;8;0;2;16;1{&x~~~~~~~~/~~~~~~~~\x1b\\\x1b-&x");
    assert_eq!(replies(&mut t, CURSOR), "\x1bP1$u1;1;1;@;@;@;0;2;B;BABB\x1b\\");
}

#[test]
fn a_report_that_is_not_whole_changes_nothing() {
    let mut t = after("\x1b[2;2H\x1b[1m\x1b[4G\x1b[3g\x1bH\x1b]4;1;#102030\x07");
    let asked = format!("{CURSOR}{TABS}{COLORS}");
    let before = replies(&mut t, &asked);
    for cut in [
        "1$t", "1$t3", "1$t3;3;1;@;@;@;0;2;@;BBB", "1$t3;3;1;@;@;@;0;2;@;BBBBB", "1$t3;3;1;@;@;@;0;4;@;BBBB", "1$t3;3;1;1;@;@;0;2;@;BBBB", "1$t3;x;1;@;@;@;0;2;@;BBBB", "1$t3;3;1;@;@;@;0;2;@;!!B B B", "3$t9",
        "2$t9/x", "2$t9;17", "2$p", "2$p1;2;0;0", "2$p1;2;0;0;0/2;2;0", "2$p1;2;0;0;101", "2$p1;1;361;0;0", "2$p1;3;0;0;0", "1$p1;2;0;0;0",
    ] {
        t.advance(format!("\x1bP{cut}\x1b\\").as_bytes());
        assert_eq!(replies(&mut t, &asked), before, "{cut:?}");
    }
}

#[test]
fn a_place_beyond_the_screen_is_its_last() {
    let mut t = after("\x1bP1$t99999999999;99999999999;99999999999;@;@;@;0;2;@;BBBB\x1b\\");
    assert_eq!(replies(&mut t, "\x1b[?6n"), "\x1b[?5;20;6R");
}

#[test]
fn tab_stops_are_taken_along_and_brought_back() {
    let mut t = after("");
    let usual = replies(&mut t, TABS);
    assert_eq!(usual, "\x1bP2$u9/17\x1b\\");
    t.advance(b"\x1b[3g\x1b[5G\x1bH");
    assert_eq!(replies(&mut t, TABS), "\x1bP2$u5\x1b\\");
    assert_eq!(replies(&mut t, &format!("{}{TABS}", back(&usual))), usual);
    // None at all is a report too, and lines may be broken in one.
    assert_eq!(replies(&mut t, &format!("\x1bP2$t\x1b\\{TABS}")), "\x1bP2$u\x1b\\");
    assert_eq!(replies(&mut t, &format!("\x1bP2$t3/\r\n6/0\x1b\\{TABS}")), "\x1bP2$u3/6\x1b\\");
}

#[test]
fn tab_stops_beyond_the_screen_wait_for_a_wider_one() {
    let mut t = after("\x1bP2$t5/30/132/133/60000\x1b\\");
    assert_eq!(replies(&mut t, TABS), "\x1bP2$u5\x1b\\");
    t.resize(Size { rows: 5, columns: 150 }, (8, 16));
    let told = replies(&mut t, TABS);
    assert!(told.contains("/30/") && told.contains("/132/") && !told.contains("/133"), "{told}");
}

/// The entries of a table of colours.
fn entries(report: &str) -> Vec<String> {
    report.trim_start_matches("\x1bP2$s").trim_end_matches("\x1b\\").split('/').map(String::from).collect()
}

#[test]
fn the_table_of_colours_is_told_in_both_units() {
    let mut t = after("\x1b]4;1;#ff0000;2;#00ff00;3;#0000ff;4;#ffffff;5;#804020\x07");
    let rgb = entries(&replies(&mut t, COLORS));
    assert_eq!(rgb.len(), 256);
    assert_eq!(rgb[1..=5], ["1;2;100;0;0", "2;2;0;100;0", "3;2;0;0;100", "4;2;100;100;100", "5;2;50;25;13"]);
    let hls = replies(&mut t, "\x1b[2;1$u");
    assert_eq!(entries(&hls)[1..=5], ["1;1;120;50;100", "2;1;240;50;100", "3;1;0;50;100", "4;1;0;100;0", "5;1;140;31;60"]);
    assert_eq!(replies(&mut t, "\x1b[2$u"), hls);
    assert_eq!(replies(&mut t, "\x1b[2;3$u\x1b[1$u\x1b[$u"), "");
}

#[test]
fn bringing_colours_back_changes_only_those_that_are_others() {
    for asked in [COLORS, "\x1b[2;1$u"] {
        let mut t = after("\x1b]4;7;#123456\x07");
        let color = |t: &Terminal, n| t.palette().get(Slot::Indexed(n)).unwrap();
        let (one, two) = (color(&t, 1), color(&t, 2));
        let report = replies(&mut t, asked);
        t.take_events();
        t.advance(back(&report).as_bytes());
        assert!(t.take_events().is_empty(), "nothing is other than it was");
        assert_eq!(color(&t, 7), [0x12, 0x34, 0x56]);
        t.advance(b"\x1b]4;1;#abcdef;7;#ffffff\x07");
        t.take_events();
        t.advance(back(&report).as_bytes());
        assert_eq!(t.take_events(), [Event::PaletteChanged]);
        assert_eq!((color(&t, 1), color(&t, 2)), (one, two), "exactly the theme's");
        assert_eq!(replies(&mut t, asked), report);
        t.palette_mut().set_theme(Slot::Indexed(1), [9, 9, 9]);
        assert_eq!(color(&t, 1), [9, 9, 9], "which it follows again");
    }
}

#[test]
fn a_reset_that_was_given_a_number_says_when_it_is_done() {
    let mut t = after("\x1b[1m\x1b[3;3Hx\x1b[?7l");
    assert_eq!(replies(&mut t, "\x1b[16383+p\x1b[6n\x1bP$qm\x1b\\\x1b[?7$p"), "\x1b[16383*q\x1b[1;1R\x1bP1$r0m\x1b\\\x1b[?7;1$y");
    assert_eq!(replies(&mut t, "\x1b[0+p\x1b[+p\x1b[16384+p"), "\x1b[0*q");
}

#[test]
fn long_answers_are_not_given_while_many_wait() {
    let mut t = Terminal::new(Size { rows: 5, columns: 65_535 }, 0);
    for asked in [TABS, COLORS] {
        t.advance(asked.repeat(100_000).as_bytes());
        let told = t.take_replies().len();
        assert!((64 << 10..160 << 10).contains(&told), "{told}");
        assert!(!replies(&mut t, asked).is_empty(), "they come again once those are gone");
    }
}

#[test]
fn more_bits_than_are_known_are_passed_over() {
    let mut t = after("\x1bP1$t2;2;1;a@;aA;bA;0;2;`@;BBBB\x1b\\");
    assert_eq!(replies(&mut t, CURSOR), "\x1bP1$u2;2;1;A;A;B;0;2;@;BBBB\x1b\\");
}
