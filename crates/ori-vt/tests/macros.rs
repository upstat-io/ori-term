//! Texts that a program leaves in the terminal: macros, which are printed by their number, and
//! those of function keys, which are typed.

use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::input::{Key, KeyEvent, Mods, Named, key};

const SIZE: Size = Size { rows: 4, columns: 12 };
const NONE: Mods = Mods(0);

fn new() -> Terminal {
    let mut t = Terminal::new(SIZE, 50);
    t.set_key_texts(true);
    t
}

fn run(input: &str) -> Terminal {
    let mut t = new();
    t.advance(input.as_bytes());
    t
}

fn letters(t: &Terminal) -> Vec<String> {
    (0..SIZE.rows).map(|r| t.grid().row(r).text(0..usize::MAX)).collect()
}

fn replies(input: &str) -> String {
    String::from_utf8(run(input).take_replies()).unwrap()
}

fn hex(text: &str) -> String {
    text.bytes().map(|b| format!("{b:02x}")).collect()
}

fn defined(number: u16, text: &str) -> String {
    format!("\x1bP{number};0;1!z{}\x1b\\", hex(text))
}

fn typed(t: &Terminal, named: Named, mods: Mods) -> String {
    String::from_utf8(key(t, &KeyEvent::new(Key::Named(named), mods))).unwrap()
}

#[test]
fn a_macro_is_printed_where_it_is_called() {
    let t = run(&format!("{}a\x1b[5*zb\x1b[5*z\x1b[6*z", defined(5, "\x1b[1mhi\r\n")));
    assert_eq!(letters(&t)[..3], ["ahi", "bhi", ""]);
    // What it began ends with it.
    let t = run(&format!("{}\x1b[1*z2JA", defined(1, "x\x1b[")));
    assert_eq!(letters(&t)[0], "x2JA");
    let t = run(&format!("{}\x1b[1*zB", defined(1, "x\x1b]2;title")));
    assert_eq!((letters(&t)[0].as_str(), t.title()), ("xB", ""));
}

#[test]
fn a_macro_calls_and_defines_none() {
    let t = run(&format!("{}{}\x1b[1*zc\x1b[2*z", defined(2, "two"), defined(1, "a\x1b[1*z\x1b[2*z\x1bP2;0;0!zother\x1b\\b")));
    assert_eq!(letters(&t)[0], "abctwo");
    // One that resets the terminal ends with that.
    let t = run(&format!("{}\x1b[1*z", defined(1, "\x1bc\x1bP1;0;0!zx\x1b\\\x1b[1*za")));
    assert_eq!(letters(&t)[0], "");
}

#[test]
fn many_calls_leave_the_terminal_free_in_between() {
    let calls = "\x1b[*z".repeat(13_000);
    let mut t = run("\x1bP0;0;1!z!100000;41;\x1b\\");
    assert_eq!(t.advance_some(calls.as_bytes()), 4, "the first of them waits to be printed");
    let mut pieces = 0;
    let mut most = 0;
    while let Some(work) = t.take_work() {
        let before = t.grid().numbers().end * SIZE.columns as u64;
        t.finish(work.run());
        most = most.max(t.grid().numbers().end * SIZE.columns as u64 - before);
        pieces += 1;
    }
    assert!(pieces >= 25 && most <= 4200, "{pieces} {most}");
}

#[test]
fn the_calls_of_one_read_print_no_more_than_a_few_do() {
    let mut t = run("\x1bP0;0;1!z!200000;41;\x1b\\\r\n\r\n\r\n\r\n");
    let rows = |t: &Terminal| t.grid().numbers().end;
    // As a program shows a picture again and again.
    for _ in 0..20 {
        let before = rows(&t);
        t.advance(b"\x1b[*z\r\n");
        assert_eq!(rows(&t) - before, 200_000 / 12 + 1);
    }
    let before = rows(&t);
    t.advance("\x1b[*z\r\n".repeat(9000).as_bytes());
    assert!(rows(&t) - before < 9000 + (1 << 20) / 12 + 6);
}

#[test]
fn a_reset_ends_what_is_still_to_be_printed() {
    let mut t = run("\x1bP0;0;1!z!100000;41;\x1b\\");
    t.advance_some(b"\x1b[*z");
    let work = t.take_work().unwrap();
    t.finish(work.run());
    let work = t.take_work().unwrap();
    // By somebody else, while whoever reads has let go of it.
    t.advance(b"\x1bcnew");
    t.finish(work.run());
    assert!(t.take_work().is_none());
    assert_eq!((letters(&t)[0].as_str(), t.grid().numbers().count()), ("new", 4));
    // And the next one is printed.
    t.advance(b"\x1bP0;0;0!zmore\x1b\\\x1b[*z");
    assert_eq!(letters(&t)[0], "newmore");
}

#[test]
fn work_that_a_macro_makes_is_done_before_it_goes_on() {
    let sixel = "\x1bPq#0;2;100;0;0#0~~~~~~\x1b\\";
    let text = format!("a{sixel}\x1b[1;5Hb{sixel}\x1b[1;9Hc");
    let (direct, called) = (run(&text), run(&format!("{}\x1b[3*z", defined(3, &text))));
    assert_eq!((letters(&called), called.cursor()), (letters(&direct), direct.cursor()));
}

#[test]
fn a_program_learns_the_room_and_the_sum() {
    assert_eq!(replies("\x1b[?62n\x1b[?63;7n"), "\x1b[16384*{\x1bP7!~0000\x1b\\");
    assert_eq!(replies(&format!("{}\x1b[?62n\x1b[?63;1n", defined(1, "AB"))), "\x1b[16383*{\x1bP1!~FF7D\x1b\\");
    assert_eq!(replies(&format!("{}\x1bc\x1b[?63n", defined(1, "AB"))), "\x1bP0!~0000\x1b\\");
}

#[test]
fn a_function_key_types_its_text() {
    let t = run("\x1bP0;1;1|17/6c730d;11/1b5b41;34/7a\x1b\\\x1bP1;1;2|17/6f\x1b\\");
    assert_eq!((typed(&t, Named::F6, NONE), typed(&t, Named::F6, Mods::SHIFT)), ("ls\r".into(), "o".into()));
    assert_eq!((typed(&t, Named::F1, NONE), typed(&t, Named::F20, NONE)), ("\x1b[A".into(), "z".into()));
    assert_eq!(typed(&t, Named::F7, NONE), "\x1b[18~");
    // Controls of one byte are for what the terminal says itself.
    let t = run("\x1bP0;1;1|11/1b5b41\x1b\\\x1b G");
    assert_eq!(typed(&t, Named::F1, NONE), "\x1b[A");
    // Who asked for a newer way to tell of keys gets that.
    let t = run("\x1bP0;1;1|17/6c\x1b\\\x1b[>1u");
    assert_eq!(typed(&t, Named::F6, NONE), "\x1b[17~");
}

#[test]
fn only_who_may_puts_texts_on_keys() {
    let load = "\x1bP0;1;1|17/6c\x1b\\\x1b[?25n";
    let mut t = Terminal::new(SIZE, 50);
    t.advance(load.as_bytes());
    assert_eq!((typed(&t, Named::F6, NONE).as_str(), t.take_replies()), ("\x1b[17~", b"\x1b[?21n".to_vec()));
    assert!(t.take_events().is_empty());
    t.set_key_texts(true);
    t.advance(load.as_bytes());
    assert_eq!((typed(&t, Named::F6, NONE).as_str(), t.take_replies()), ("l", b"\x1b[?20n".to_vec()));
    let key = t.manner_key();
    t.set_key_texts(false);
    assert!(typed(&t, Named::F6, NONE) == "\x1b[17~" && t.manner_key() != key);
}

#[test]
fn locked_ones_stay_until_a_reset() {
    let mut t = run("\x1bP0;0;1|17/6c\x1b\\\x1bP0;1;1|17/6d\x1b\\\x1b[?25n");
    assert_eq!((typed(&t, Named::F6, NONE).as_str(), t.take_replies()), ("l", b"\x1b[?21n".to_vec()));
    t.advance(b"\x1bc\x1b[?25n");
    assert_eq!((typed(&t, Named::F6, NONE).as_str(), t.take_replies()), ("\x1b[17~", b"\x1b[?20n".to_vec()));
}

#[test]
fn who_takes_over_has_them_too() {
    let mut t = run(&format!("{}\x1bP0;1;1|17/6c;18/00ff\x1b\\\x1bP1;1;4|17/6d\x1b\\\x1bP1;0;3|17/6e\x1b\\", defined(9, "nine\x1b[1m")));
    for (allowed, with) in [(true, "l"), (false, "\x1b[17~")] {
        let mut next = Terminal::new(SIZE, 50);
        next.set_key_texts(allowed);
        next.go_on(&t.again(50));
        assert_eq!(typed(&next, Named::F6, NONE), with);
        assert_eq!(next.manner() == t.manner(), allowed);
        next.advance(b"\x1b[9*z\x1b[?63n");
        assert_eq!(letters(&next)[0], "nine");
        assert_eq!(next.take_replies(), format!("\x1bP0!~{:04X}\x1b\\", 0u16.wrapping_sub("nine\x1b[1m".bytes().map(u16::from).sum())).into_bytes());
        if allowed {
            next.advance(b"\x1bP0;1;1|17/7a\x1b\\");
            assert_eq!((typed(&next, Named::F6, Mods::ALT), typed(&next, Named::F6, Mods(Mods::ALT.0 | Mods::SHIFT.0))), ("n".into(), "m".into()), "and the lock");
        }
    }
}
