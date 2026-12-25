//! Controls of one byte, for programs that ask for them, and the level of conformance.

use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::input::{self, Button, Key, KeyEvent, Mods, Mouse, Named, Spot};

fn after(text: &[u8]) -> Terminal {
    let mut t = Terminal::new(Size { rows: 3, columns: 20 }, 0);
    t.advance(text);
    t
}

fn answers(text: &[u8]) -> Vec<u8> {
    after(text).take_replies()
}

#[test]
fn answers_have_controls_of_one_byte_only_where_text_is_no_utf8() {
    let asked = b"\x1b[6n\x1bP$qr\x1b\\";
    let (long, short) = (b"\x1b[1;1R\x1bP1$r1;3r\x1b\\".to_vec(), b"\x9b1;1R\x901$r1;3r\x9c".to_vec());
    let after = |before: &[u8]| answers(&[before, asked].concat());
    assert_eq!(after(b"\x1b%@\x1b G"), short);
    assert_eq!(after(b"\x1b G\x1b%@"), short);
    assert_eq!(after(b"\x1b%@\x1b[62\"p"), short);
    for usual in ["", "\x1b G", "\x1b%@", "\x1b%@\x1b G\x1b F", "\x1b%@\x1b G\x1b%G", "\x1b%@\x1b[62;1\"p", "\x1b%@\x1b[61\"p", "\x1b G\x1bc\x1b%@"] {
        assert_eq!(after(usual.as_bytes()), long, "{usual:?}");
    }
}

#[test]
fn the_level_is_kept_and_told_and_the_screen_stays() {
    let level = |text: &str| String::from_utf8(answers(&[text.as_bytes(), b"\x1bP$q\"p\x1b\\"].concat())).unwrap();
    assert_eq!(level(""), "\x1bP1$r62;1\"p\x1b\\");
    assert_eq!(level("\x1b[64;1\"p"), "\x1bP1$r64;1\"p\x1b\\");
    assert_eq!(level("\x1b[65\"p"), "\x1bP1$r65;0\"p\x1b\\");
    assert_eq!(level("\x1b[61;2\"p"), "\x1bP1$r61;1\"p\x1b\\");
    assert_eq!(level("\x1b[60\"p\x1b[66\"p"), "\x1bP1$r62;1\"p\x1b\\");
    let mut t = after(b"kept\x1b[2;3r\x1b[64;1\"p\x1bP$qr\x1b\\");
    assert_eq!((t.grid().row(0).text(0..4), t.take_replies()), ("kept".into(), b"\x1bP1$r1;3r\x1b\\".to_vec()));
}

#[test]
fn whoever_takes_a_terminal_over_answers_in_the_same_way() {
    for how in ["\x1b[64;1\"p", "\x1b[65\"p\x1b%@", "\x1b G", "\x1b%@\x1b G"] {
        let mut t = after(how.as_bytes());
        let mut next = after(b"");
        next.go_on(&t.again(0));
        let ask = b"\x1bP$q\"p\x1b\\";
        t.advance(ask);
        next.advance(ask);
        assert_eq!(t.take_replies(), next.take_replies(), "{how:?}");
    }
}

/// Every control of ESC and a letter as the one byte that stands for it.
fn short(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some((&first, after)) = rest.split_first() {
        match after.first() {
            Some(letter @ 0x40..=0x5f) if first == 0x1b => {
                out.push(letter + 0x40);
                rest = &after[1..];
            }
            _ => {
                out.push(first);
                rest = after;
            }
        }
    }
    out
}

const ALL: [&[u8]; 12] = [
    b"a\x1bDb\x1bEc\x1bMd",
    b"\x1b[2;3Hx\x1b[1;31my\x1b[0m\x1b[6n",
    b"\x1b[3g\x1b[1;5H\x1bH\r\tx",
    b"\x1b*0\x1bNqq\x1b+0\x1bOqq",
    b"\x1b]2;title\x1b\\x",
    b"\x1b]2;broken off\x1b[Bx",
    b"\x1bP$qm\x1b\\\x1b[c",
    b"\x1bPq#0;2;50;50;50#0~~\x1b\\x",
    b"\x1bXdropped\x1b\\\x1b^dropped\x1b\\x",
    b"\x1b_Ga=q,i=1,s=1,v=1,f=24;AAAA\x1b\\x",
    b"\x1b[1;\x1b[4Cx",
    b"\x1bPtmux;x\x1b\\y",
];

#[test]
fn a_control_of_one_byte_does_what_its_long_form_does() {
    for text in ALL {
        let mut long = after(&[b"\x1b%@", text].concat());
        let mut brief = after(&[b"\x1b%@", &short(text)[..]].concat());
        let mut cut = after(b"\x1b%@");
        short(text).iter().for_each(|b| cut.advance(&[*b]));
        let wanted = (long.again(9), long.take_replies());
        assert_ne!(short(text), text);
        assert_eq!((brief.again(9), brief.take_replies()), wanted, "{:?}", String::from_utf8_lossy(text));
        assert_eq!((cut.again(9), cut.take_replies()), wanted, "{:?}", String::from_utf8_lossy(text));
    }
}

#[test]
fn such_bytes_do_nothing_until_a_program_asks_and_none_after_it() {
    let title = b"\x9d2;file name\x9c";
    for before in ["", "\x1b G", "\x1b[62\"p", "\x1b%@\x1b%G", "\x1b%@\x1bc"] {
        let t = after(&[before.as_bytes(), title].concat());
        assert_eq!(t.title(), "", "{before:?}");
    }
    assert_eq!(after(&[b"\x1b%@", &title[..]].concat()).title(), "file name");
    // The middle of a letter is no control.
    let t = after("\x1b%@\u{1b}%GЖЛ".as_bytes());
    assert_eq!(t.grid().row(0).text(0..2), "ЖЛ");
}

#[test]
fn their_high_bit_can_be_cut_off() {
    // 8D is a control of its own, or a return.
    let row = |text: &[u8], row| after(text).grid().row(row).text(0..3).trim_end().to_owned();
    assert_eq!(row(b"\x1b%@\x1b 6abc\x8dx", 0), "xbc");
    assert_eq!(row(b"\x1b%@\x1b 6\x1b 7a\x85b", 1), "b");
    // 9B is ESC then.
    assert_eq!(after(b"\x1b%@\x1b 6\x9b[6n").take_replies(), b"\x1b[1;1R");
    let mut next = after(b"");
    next.go_on(&after(b"\x1b%@\x1b 6").again(0));
    next.advance(b"abc\x8dx");
    assert!(next.grid().row(0).text(0..3).starts_with("xbc"));
}

#[test]
fn what_begins_and_ends_with_them_costs_no_more_the_longer_it_is() {
    // Each of these looks ahead for the next control, and must not look twice at any byte.
    for piece in [&b"\x1b(B"[..], b"\x1b%@\x1b%G", b"\x9bm", b"\x1b%@a"] {
        let mut t = after(b"\x1b%@");
        t.advance(&piece.repeat((4 << 20) / piece.len()));
    }
}

#[test]
fn keys_mouse_paste_and_focus_begin_with_one_byte_too() {
    let modes = b"\x1b[?1000;1006;1004;2004h";
    let long = after(modes);
    let short = after(&[&modes[..], b"\x1b%@\x1b G"].concat());
    let press = |t: &Terminal, key, mods| input::key(t, &KeyEvent::new(key, mods));
    let none = Mods::default();
    assert_eq!(press(&long, Key::Named(Named::Up), none), b"\x1b[A");
    assert_eq!(press(&short, Key::Named(Named::Up), none), b"\x9bA");
    assert_eq!(press(&short, Key::Named(Named::F1), none), b"\x8fP");
    assert_eq!(press(&short, Key::Named(Named::Escape), none), b"\x1b");
    // These are typed, and no controls.
    assert_eq!(press(&short, Key::Char('['), Mods::ALT), b"\x1b[");
    assert_eq!(press(&short, Key::Char('O'), Mods::ALT), b"\x1bO");
    let spot = Spot { row: 0, column: 0, x: 0, y: 0 };
    assert_eq!(input::mouse(&short, Mouse::Press(Button::Left), none, spot), b"\x9b<0;1;1M");
    assert_eq!(input::paste(&short, "a"), b"\x9b200~a\x9b201~");
    assert_eq!((input::focus(&short, true), input::focus(&short, false)), (&b"\x9bI"[..], &b"\x9bO"[..]));
    // With UTF-8 it is only remembered.
    let text = after(b"\x1b G");
    assert_eq!(press(&text, Key::Named(Named::Up), none), b"\x1b[A");
}
