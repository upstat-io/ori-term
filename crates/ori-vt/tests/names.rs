//! What programs hear when they ask which terminal this is.

use ori_vt::grid::Size;
use ori_vt::terminal::Terminal;

fn asked(pieces: &[&str]) -> String {
    let mut t = Terminal::new(Size { rows: 4, columns: 8 }, 100);
    let mut heard = Vec::new();
    for piece in pieces {
        t.advance(piece.as_bytes());
        heard.extend(t.take_replies());
    }
    String::from_utf8(heard).unwrap()
}

const OURS: &str = concat!("ori-term ", env!("CARGO_PKG_VERSION"));

#[test]
fn programs_hear_our_own_name() {
    assert!(asked(&["\x1b[>0q"]).contains(OURS));
    assert!(asked(&["\x1b[>q\x1b[=c"]).contains(OURS));
    assert!(asked(&["\x1b[=c\x1b[c\x1b[>0q"]).contains(OURS));
    // They were asked at two times, so perhaps by two programs.
    assert!(asked(&["\x1b[=c", "\x1b[>0q"]).contains(OURS));
}

#[test]
fn notcurses_hears_a_name_that_it_knows() {
    // As it asks in one write: the unit, the name, some of terminfo, and the kind.
    let answer = asked(&["\x1b[=c\x1b[>0q\x1bP+q544e;524742;687061\x1b\\\x1b[>c"]);
    assert!(answer.starts_with("\x1bP!|00000000\x1b\\\x1bP>|kitty(0.47.1)\x1b\\"), "{answer:?}");
}
