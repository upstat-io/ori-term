//! What programs ask of the window and about it.

use ori_vt::grid::Size;
use ori_vt::terminal::{Window, Wish};
use ori_vt::{Event, Terminal};

const SIZE: Size = Size { rows: 24, columns: 80 };

fn terminal() -> Terminal {
    let mut t = Terminal::new(SIZE, 0);
    t.resize(SIZE, (10, 20));
    t.take_events();
    t
}

fn known() -> Window {
    Window { iconified: false, places: Some([(-5, 7), (0, 40)]), outside: Some((810, 520)), screen: Some((1920, 1080)) }
}

fn wishes(t: &mut Terminal, asked: &str) -> Vec<Wish> {
    t.advance(asked.as_bytes());
    t.take_events().into_iter().filter_map(|e| if let Event::Wish(wish) = e { Some(wish) } else { None }).collect()
}

fn answer(t: &mut Terminal, asked: &str) -> String {
    t.advance(asked.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

#[test]
fn every_wish_reaches_the_owner_and_changes_nothing_by_itself() {
    let mut t = terminal();
    let cells = |rows, columns| Wish::Cells(Size { rows, columns });
    for (asked, wish) in [
        ("\x1b[1t", Wish::Iconified(false)),
        ("\x1b[2t", Wish::Iconified(true)),
        ("\x1b[3;30;40t", Wish::Place(30, 40)),
        ("\x1b[4;400;600t", Wish::Pixels(600, 400)),
        ("\x1b[5t", Wish::Raised(true)),
        ("\x1b[6t", Wish::Raised(false)),
        ("\x1b[8;30;100t", cells(30, 100)),
        ("\x1b[9;0t", Wish::Maximized { across: false, down: false }),
        ("\x1b[9;1t", Wish::Maximized { across: true, down: true }),
        ("\x1b[9;2t", Wish::Maximized { across: false, down: true }),
        ("\x1b[9;3t", Wish::Maximized { across: true, down: false }),
        ("\x1b[10;0t", Wish::FullScreen(Some(false))),
        ("\x1b[10;1t", Wish::FullScreen(Some(true))),
        ("\x1b[10;2t", Wish::FullScreen(None)),
        ("\x1b[36t", cells(36, 80)),
    ] {
        assert_eq!(wishes(&mut t, asked), [wish], "{asked:?}");
    }
    assert_eq!(t.grid().size(), SIZE);
    assert!(wishes(&mut t, "\x1b[t\x1b[7t\x1b[9;4t\x1b[10;3t\x1b[12t\x1b[17t").is_empty());
}

#[test]
fn a_missing_number_keeps_the_size_and_none_at_all_is_the_screens() {
    let mut t = terminal();
    let cells = |rows, columns| [Wish::Cells(Size { rows, columns })];
    // Without a screen that is known, there is nothing to fill.
    assert_eq!(wishes(&mut t, "\x1b[8;0;0t"), cells(24, 80));
    t.set_window(known());
    assert_eq!(wishes(&mut t, "\x1b[8;0;0t"), cells(54, 192));
    assert_eq!(wishes(&mut t, "\x1b[8;;100t"), cells(24, 100));
    assert_eq!(wishes(&mut t, "\x1b[8;30t"), cells(30, 80));
    assert_eq!(wishes(&mut t, "\x1b[4;;600t"), [Wish::Pixels(600, 480)]);
    assert_eq!(wishes(&mut t, "\x1b[4;0;0t"), [Wish::Pixels(1920, 1080)]);
}

#[test]
fn only_what_is_known_of_the_window_is_told() {
    let mut t = terminal();
    assert_eq!(answer(&mut t, "\x1b[13t\x1b[13;2t\x1b[15t\x1b[19t"), "");
    assert_eq!(answer(&mut t, "\x1b[11t\x1b[14t\x1b[14;2t\x1b[16t\x1b[18t"), "\x1b[1t\x1b[4;480;800t\x1b[4;480;800t\x1b[6;20;10t\x1b[8;24;80t");
    t.set_window(Window { iconified: true, ..known() });
    assert_eq!(answer(&mut t, "\x1b[11t\x1b[13t\x1b[13;2t"), "\x1b[2t\x1b[3;-5;7t\x1b[3;0;40t");
    assert_eq!(answer(&mut t, "\x1b[14t\x1b[14;2t\x1b[15t\x1b[19t"), "\x1b[4;480;800t\x1b[4;520;810t\x1b[5;1080;1920t\x1b[9;54;192t");
    // A full reset does not move the window.
    assert_eq!(answer(&mut t, "\x1bc\x1b[15t"), "\x1b[5;1080;1920t");
}

#[test]
fn a_cell_without_a_size_breaks_nothing() {
    let mut t = Terminal::new(SIZE, 0);
    t.resize(SIZE, (0, 0));
    t.set_window(known());
    assert_eq!(answer(&mut t, "\x1b[19t\x1b[8;0;0t"), "");
}

#[test]
fn the_title_is_never_told() {
    let mut t = terminal();
    assert_eq!(answer(&mut t, "\x1b]2;rm -rf .\x07\x1b[20t\x1b[21t"), "");
}

#[test]
fn a_title_is_kept_at_a_place_and_taken_from_it_without_the_stack_moving() {
    let mut t = terminal();
    t.advance(b"\x1b]2;one\x07\x1b[22;0;3t\x1b]2;two\x07\x1b[22;2;1t\x1b]2;now\x07");
    for (asked, title) in [("\x1b[23;0;3t", "one"), ("\x1b[23;2;1t", "two"), ("\x1b[23;0;3t", "one"), ("\x1b[23;0;9t", "one"), ("\x1b[23;0;65535t", "one")] {
        t.advance(asked.as_bytes());
        assert_eq!(t.title(), title, "{asked:?}");
    }
    assert_eq!(answer(&mut t, "\x1b[22;0;11t\x1b[22;0;65535t\x1b[#S"), "\x1b[3;16#S");
}
