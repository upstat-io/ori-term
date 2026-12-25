//! What programs send that take us for tmux or screen.

use ori_vt::cell::Flags;
use ori_vt::grid::Size;
use ori_vt::mode::Mode;
use ori_vt::{Event, Terminal};

const SIZE: Size = Size { rows: 4, columns: 20 };

/// The same whole and cut at every byte.
fn after(bytes: &str) -> Terminal {
    let (mut whole, mut cut) = (Terminal::new(SIZE, 10), Terminal::new(SIZE, 10));
    whole.advance(bytes.as_bytes());
    bytes.as_bytes().iter().for_each(|b| cut.advance(&[*b]));
    assert_eq!((screen(&whole), whole.cursor(), whole.title()), (screen(&cut), cut.cursor(), cut.title()), "{bytes:?}");
    let events = whole.take_events();
    assert_eq!(events, cut.take_events());
    // They are looked at again by the test.
    let mut again = Terminal::new(SIZE, 10);
    again.advance(bytes.as_bytes());
    again
}

fn screen(t: &Terminal) -> Vec<String> {
    (0..SIZE.rows).map(|r| t.grid().row(r).text(0..usize::MAX).trim_end().to_string()).collect()
}

/// What tmux passes on when a program puts `bytes` into it.
fn passed(bytes: &str) -> String {
    format!("\x1bPtmux;{}\x1b\\", bytes.replace('\x1b', "\x1b\x1b"))
}

#[test]
fn names_and_titles() {
    let mut t = after("\x1bkvim\x1b\\x");
    assert_eq!((t.title(), screen(&t)[0].as_str()), ("vim", "x"));
    assert_eq!(t.take_events(), [Event::Title("vim".into())]);
    // Many programs speak a language of their own here, which is no title.
    for sent in ["\x1b_vim\x1b\\", "\x1b_f2l\x1b\\", "\x1b_bk;t=1\x1b\\"] {
        let t = after(&format!("{sent}x"));
        assert_eq!((t.title(), screen(&t)[0].as_str()), ("", "x"), "{sent:?}");
    }
}

#[test]
fn what_tmux_was_to_pass_on_is_done() {
    let mut t = after(&format!("a{}b", passed("\x1b]2;it\x07\x1b[1mbold\x1b[m")));
    assert_eq!((t.title(), screen(&t)[0].as_str()), ("it", "aboldb"));
    assert!(t.grid().row(0).cells()[1].flags.has(Flags::BOLD) && !t.grid().row(0).cells()[5].flags.has(Flags::BOLD));
    assert_eq!(t.take_events(), [Event::Title("it".into())]);
    // Strings with an end of their own, and one that goes on in the next.
    assert_eq!(after(&passed("\x1b]2;own\x1b\\")).title(), "own");
    assert_eq!(after(&(passed("\x1b]2;in ") + &passed("parts\x07") + "x")).title(), "in parts");
    // Whatever tmux itself draws in between is no part of it.
    let t = after(&(passed("\x1b]2;in ") + "\x1b[1mx\x1b[m" + &passed("parts\x07") + "y"));
    assert_eq!((t.title(), screen(&t)[0].as_str()), ("in parts", "xy"));
    // What ends it otherwise, and what only begins like it.
    assert_eq!(screen(&after("\x1bPtmux;a\x1b[2Cb"))[0], "a  b");
    assert_eq!(screen(&after("\x1bPtmuch;a\x1b\\b"))[0], "b");
    assert_eq!(screen(&after("\x1bPtm\x1b\\b"))[0], "b");
    assert_eq!(screen(&after("\x1bPtm\x18b"))[0], "b");
    // One within another was meant for one more tmux.
    assert_eq!(screen(&after(&(passed(&passed("inner")) + "b")))[0], "b");
}

#[test]
fn what_screen_was_to_pass_on_is_done() {
    let t = after("\x1bP\x1b]2;it\x07\x1b\\\x1bP\x1b[3Cx\x1b\\y");
    assert_eq!((t.title(), screen(&t)[0].as_str()), ("it", "   xy"));
}

#[test]
fn a_message_is_not_printed() {
    assert_eq!(screen(&after("\x1b^a message\x1b\\x"))[0], "x");
}

#[test]
fn the_bell_that_is_seen_is_a_bell() {
    assert_eq!(after("\x1bgx").take_events(), [Event::Bell(None)]);
}

#[test]
fn the_cursor_is_very_visible_until_it_is_as_usual() {
    let blinks = |bytes: &str| after(bytes).mode(Mode::CursorBlink);
    let usual = blinks("");
    assert!(blinks("\x1b[2 q\x1b[34l"));
    assert!(!blinks("\x1b[2 q\x1b[34l\x1b[34l\x1b[34h"));
    assert!(blinks("\x1b[1 q\x1b[34l\x1b[34h"));
    assert_eq!(blinks("\x1b[34h"), usual);
    // What was asked for since then stays.
    assert!(!blinks("\x1b[1 q\x1b[34l\x1b[2 q\x1b[34h") && !blinks("\x1b[1 q\x1b[34l\x1b[?12l\x1b[34h"));
    // Whoever takes the terminal over knows how it was.
    let mut next = Terminal::new(SIZE, 10);
    next.go_on(&after("\x1b[2 q\x1b[34l").again(10));
    assert!(next.mode(Mode::CursorBlink));
    next.advance(b"\x1b[34h");
    assert!(!next.mode(Mode::CursorBlink));
}

#[test]
fn lines_go_down() {
    let t = after("one\r\ntwo\x1b[2^");
    assert_eq!(screen(&t), ["", "", "one", "two"]);
}

#[test]
fn standout_is_italic() {
    let t = after("\x1b[3ma\x1b[23mb");
    let cells = t.grid().row(0).cells();
    assert!(cells[0].flags.has(Flags::ITALIC) && !cells[1].flags.has(Flags::ITALIC));
}

/// A new terminal goes on within what is being passed on, wherever it was cut.
#[test]
fn something_passed_on_survives_being_handed_over() {
    let all = format!("a{}b", passed("\x1b]2;i") + "-" + &passed("t\x1b\\\x1b[1mc\u{e9}\x1b[m"));
    let whole = after(&all);
    for cut in 0..all.len() {
        let mut first = Terminal::new(SIZE, 10);
        first.advance(&all.as_bytes()[..cut]);
        let mut next = Terminal::new(SIZE, 10);
        next.go_on(&first.again(10));
        next.advance(&all.as_bytes()[cut..]);
        assert_eq!((screen(&next), next.title()), (screen(&whole), "it"), "cut at {cut}");
    }
}

#[test]
fn what_tmux_says_goes_to_whoever_takes_over() {
    let mut t = Terminal::new(SIZE, 10);
    t.hand_over(true);
    let bytes = b"$ tmux -CC\r\n\x1bP1000p%begin 1 2 0\r\n";
    let mut taken = 0;
    while !t.take_handed_over() {
        taken += t.advance_some(&bytes[taken..]);
    }
    assert_eq!(&bytes[taken..], b"%begin 1 2 0\r\n");
    t.advance(b"$ ");
    assert_eq!(screen(&t)[..2], ["$ tmux -CC", "$"]);
    // Not when something passes it on, as nobody speaks there.
    t.advance(passed("\x1bP1000p").as_bytes());
    assert!(!t.take_handed_over());
}
