//! Styles that hardly any program uses: raised letters, frames, further fonts, marks of ideograms.

use ori_vt::Terminal;
use ori_vt::cell::{Extra, Frame, Rare, Script};
use ori_vt::grid::Size;

fn after(text: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 3, columns: 10 }, 100);
    t.advance(text.as_bytes());
    t
}

fn rare(t: &Terminal, row: usize, column: usize) -> Rare {
    t.grid().row(row).extra(column).map_or_else(Rare::default, |e| e.rare)
}

fn told(t: &mut Terminal) -> String {
    t.advance(b"\x1bP$qm\x1b\\");
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn each_is_set_and_ended_by_its_numbers_and_told() {
    let look = |text: &str| rare(&after(&format!("{text}x")), 0, 0);
    assert_eq!([73, 74].map(|n| look(&format!("\x1b[{n}m")).script()), [Some(Script::Raised), Some(Script::Lowered)]);
    assert_eq!([51, 52].map(|n| look(&format!("\x1b[{n}m")).frame()), [Some(Frame::Box), Some(Frame::Circle)]);
    assert_eq!([11, 19, 20].map(|n| look(&format!("\x1b[{n}m")).font()), [Some(1), Some(9), Some(Rare::BLACK_LETTER)]);
    assert_eq!([60, 64].map(|n| look(&format!("\x1b[{n}m")).ideogram()), [Some(1), Some(5)]);
    for ended in ["73;75", "74;75", "51;54", "52;54", "15;10", "20;10", "20;23", "62;65", "11;52;60;74;0", "26", "50", "76"] {
        assert_eq!(look(&format!("\x1b[{ended}m")), Rare::default(), "{ended}");
    }
    // The end of italics ends no other font, and one number of a kind takes the place of another.
    assert_eq!(look("\x1b[12;3;23m").font(), Some(2));
    assert_eq!(told(&mut after("\x1b[73;51;12;61;52;74m")), "\x1bP1$r0;12;52;61;74m\x1b\\");
}

#[test]
fn they_stay_beside_all_else_and_in_the_scrollback() {
    let mut t = after("\x1b[73;1;58:5:3me\x1b[0mplain\r\n\x1b[51me\u{301}\x1b[m\r\n\r\n\r\n\r\n");
    let kept = |number: u64| -> (String, Extra) {
        let row = t.grid().line(number).unwrap();
        (row.text(0..6), row.extra(0).cloned().unwrap_or_default())
    };
    assert_eq!(t.grid().scrollback(), 3);
    let first = t.grid().number(0) - 3;
    let (plain, accent) = (kept(first), kept(first + 1));
    assert_eq!((plain.0.as_str(), plain.1.rare.script()), ("eplain", Some(Script::Raised)));
    assert_eq!((accent.1.cluster.as_deref(), accent.1.rare.frame()), (Some("e\u{301}"), Some(Frame::Box)));
    t.advance(b"\x1b[H\x1b[73mx\x1b[m\x1b[Hx");
    assert_eq!(rare(&t, 0, 0), Rare::default());
}

#[test]
fn a_rectangle_can_be_given_them_and_tells_which_all_have() {
    let mut t = after("abcd");
    t.advance(b"\x1b[2*x\x1b[1;1;1;2;51;73$r\x1b[1;2;1;3;74$r");
    let scripts = [0, 1, 2, 3].map(|c| rare(&t, 0, c).script());
    assert_eq!(scripts, [Some(Script::Raised), Some(Script::Lowered), Some(Script::Lowered), None]);
    t.advance(b"\x1b[1;1;1;2#|");
    assert_eq!(t.take_replies(), b"\x1b[0;51m");
}

#[test]
fn whoever_takes_a_terminal_over_has_them_too() {
    let mut t = after("\x1b[73ma\x1b[52;20mb\x1b[1;1H\x1b[#{\x1b[0;61m");
    let mut next = after("");
    next.go_on(&t.again(0));
    assert_eq!([0, 1].map(|c| rare(&next, 0, c)), [0, 1].map(|c| rare(&t, 0, c)));
    assert_eq!(told(&mut next), told(&mut t));
    let popped = [&mut t, &mut next].map(|t| {
        t.advance(b"\x1b[#}");
        told(t)
    });
    assert_eq!(popped, ["\x1bP1$r0;20;52;73m\x1b\\"; 2]);
}
