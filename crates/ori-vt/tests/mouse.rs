//! What a program receives of the mouse, by the usual reports and by DEC's locator.

use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::input::{Button, Mods, Mouse, Spot, is_move, mouse, wants_clicks, wants_mouse, wheel_key};
use ori_vt::mode::Mode;

const NONE: Mods = Mods(0);
const HERE: Spot = Spot { column: 4, row: 2, x: 41, y: 33 };

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(Size { rows: 5, columns: 20 }, 10);
    t.advance(bytes.as_bytes());
    t
}

fn replies(t: &mut Terminal, bytes: &str) -> String {
    t.take_replies();
    t.advance(bytes.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

fn report(setup: &str, event: Mouse, mods: Mods) -> String {
    String::from_utf8(mouse(&after(setup), event, mods, HERE)).unwrap()
}

/// What the locator reports of something the mouse did.
fn located(t: &mut Terminal, event: Mouse, row: usize, column: usize) -> String {
    let spot = Spot { row, column, x: column * 10 + 1, y: row * 16 + 1 };
    String::from_utf8(t.locate(event, spot, true)).unwrap()
}

#[test]
fn the_oldest_mode_tells_of_presses_alone() {
    let left = Button::Left;
    assert_eq!(report("\x1b[?9h", Mouse::Press(left), Mods::CTRL), "\x1b[M %#");
    assert_eq!(report("\x1b[?9h", Mouse::Release(left), NONE), "");
    assert_eq!(report("\x1b[?9h", Mouse::Move(Some(left)), NONE), "");
}

#[test]
fn places_in_utf8_go_up_to_2015() {
    let t = after("\x1b[?1003;1005h");
    let at = |column, event| mouse(&t, event, Mods::CTRL, Spot { column, ..HERE });
    let press = Mouse::Press(Button::Left);
    assert_eq!(at(299, press), "\x1b[M0\u{14c}#".as_bytes());
    assert_eq!(at(2014, press), "\x1b[M0\u{7ff}#".as_bytes());
    assert!(at(2015, press).is_empty());
    // The button is written so as well.
    assert_eq!(at(4, Mouse::Press(Button::Eleventh)), "\x1b[M\u{b3}%#".as_bytes());
}

#[test]
fn each_button_has_its_number() {
    use Button::*;
    let numbers = [(Left, 0), (Middle, 1), (Right, 2), (WheelUp, 64), (WheelDown, 65), (WheelLeft, 66), (WheelRight, 67), (Back, 128), (Forward, 129), (Tenth, 130), (Eleventh, 131)];
    for (button, number) in numbers {
        assert_eq!(report("\x1b[?1000;1006h", Mouse::Press(button), NONE), format!("\x1b[<{number};5;3M"));
    }
    assert_eq!(report("\x1b[?1000;1006h", Mouse::Release(Tenth), NONE), "\x1b[<130;5;3m");
    let all = Mods(Mods::SHIFT.0 | Mods::ALT.0 | Mods::CTRL.0);
    assert_eq!(report("\x1b[?1000;1006h", Mouse::Press(Right), all), "\x1b[<30;5;3M");
}

#[test]
fn only_another_cell_is_a_move_unless_pixels_count() {
    let within = Spot { x: 42, ..HERE };
    let beside = Spot { column: 5, x: 50, ..HERE };
    let cells = after("\x1b[?1003;1006h");
    assert!(!is_move(&cells, HERE, within) && is_move(&cells, HERE, beside));
    let pixels = after("\x1b[?1003;1016h");
    assert!(is_move(&pixels, HERE, within) && !is_move(&pixels, HERE, HERE));
}

#[test]
fn leaving_is_told_to_those_that_count_pixels() {
    assert_eq!(report("\x1b[?1003;1016h", Mouse::Leave, Mods::CTRL), "\x1b[<288;42;34M");
    for others in ["\x1b[?1003;1006h", "\x1b[?1003h", "\x1b[?1002;1016h", ""] {
        assert_eq!(report(others, Mouse::Leave, NONE), "", "{others:?}");
    }
}

#[test]
fn the_wheel_is_cursor_keys_on_the_alternate_screen() {
    assert_eq!(wheel_key(&after(""), true), None);
    assert_eq!(wheel_key(&after("\x1b[?1049h"), true).unwrap(), b"\x1b[A");
    assert_eq!(wheel_key(&after("\x1b[?1049;1h"), false).unwrap(), b"\x1bOB");
    assert_eq!(wheel_key(&after("\x1b[?1049h\x1b[?1007l"), true), None);
}

#[test]
fn the_locator_tells_where_the_pointer_is_when_asked() {
    let mut t = after("");
    assert_eq!(replies(&mut t, "\x1b[?55n\x1b[?56n"), "\x1b[?50n\x1b[?57;1n");
    // It is off, and then nobody knows yet where the pointer is.
    located(&mut t, Mouse::Move(None), 2, 4);
    assert_eq!(replies(&mut t, "\x1b['|"), "\x1b[0&w");
    assert_eq!(replies(&mut after(""), "\x1b[1'z\x1b['|"), "\x1b[0&w");
    assert_eq!(replies(&mut t, "\x1b[1'z\x1b['|\x1b[1'|\x1b[2'|"), "\x1b[1;0;3;5;1&w".repeat(2));
    assert_eq!(replies(&mut t, "\x1b[1;2'z\x1b['|"), "\x1b[1;0;3;5;1&w");
    assert_eq!(replies(&mut t, "\x1b[1;1'z\x1b['|"), "\x1b[1;0;34;42;1&w");
    // Without a word from the program a button is not told, and clicks stay the person's.
    assert_eq!(located(&mut t, Mouse::Press(Button::Left), 2, 4), "");
    assert!(!wants_clicks(&t));
    assert_eq!(replies(&mut t, "\x1b[1'z\x1b['|"), "\x1b[1;4;3;5;1&w");
    located(&mut t, Mouse::Leave, 2, 4);
    assert_eq!(replies(&mut t, "\x1b['|\x1b[0'z\x1b['|"), "\x1b[0&w".repeat(2));
}

#[test]
fn the_locator_reports_buttons_that_the_program_chose() {
    use Button::*;
    let mut t = after("\x1b[1'z\x1b[1;3'{");
    assert!(wants_clicks(&t) && !wants_mouse(&t));
    let told: Vec<String> = [Left, Middle, Right, Back].map(|b| located(&mut t, Mouse::Press(b), 0, 0)).into();
    assert_eq!(told, ["\x1b[2;4;1;1;1&w", "\x1b[4;6;1;1;1&w", "\x1b[6;7;1;1;1&w", "\x1b[8;15;1;1;1&w"]);
    let told: Vec<String> = [Left, Middle, Right, Back].map(|b| located(&mut t, Mouse::Release(b), 0, 1)).into();
    assert_eq!(told, ["\x1b[3;11;1;2;1&w", "\x1b[5;9;1;2;1&w", "\x1b[7;8;1;2;1&w", "\x1b[9;0;1;2;1&w"]);
    assert_eq!(located(&mut t, Mouse::Press(WheelUp), 0, 0) + &located(&mut t, Mouse::Move(None), 1, 1), "");
    t.advance(b"\x1b[2'{");
    assert_eq!(located(&mut t, Mouse::Press(Left), 0, 0), "");
    assert_eq!(located(&mut t, Mouse::Release(Left), 0, 0), "\x1b[3;0;1;1;1&w");
    t.advance(b"\x1b[1;4'{");
    assert_eq!(located(&mut t, Mouse::Press(Left), 0, 0), "\x1b[2;4;1;1;1&w");
    assert_eq!(located(&mut t, Mouse::Release(Left), 0, 0), "");
    t.advance(b"\x1b[0'{");
    assert!(!wants_clicks(&t));
    // What the person keeps from the program still counts for where things are.
    t.advance(b"\x1b[1'{");
    assert!(t.locate(Mouse::Press(Right), HERE, false).is_empty());
    assert_eq!(replies(&mut t, "\x1b['|"), "\x1b[1;1;3;5;1&w");
}

#[test]
fn the_locator_goes_off_after_one_report_if_told_so() {
    let mut t = after("\x1b[2'z\x1b[1;3'{");
    assert_eq!(located(&mut t, Mouse::Press(Button::Left), 1, 1), "\x1b[2;4;2;2;1&w");
    assert_eq!(located(&mut t, Mouse::Release(Button::Left), 1, 1), "");
    assert_eq!(replies(&mut t, "\x1b[2'z\x1b['|\x1b['|"), "\x1b[1;0;2;2;1&w\x1b[0&w");
}

#[test]
fn leaving_the_rectangle_of_the_locator_is_told_once() {
    let mut t = after("\x1b[1'z");
    located(&mut t, Mouse::Move(None), 1, 1);
    assert_eq!(replies(&mut t, "\x1b[2;2;3;4'w"), "");
    let mut to = |row, column| located(&mut t, Mouse::Move(None), row, column);
    assert_eq!([to(2, 3), to(1, 2), to(1, 4), to(1, 1), to(4, 9)], ["", "", "\x1b[10;0;2;5;1&w", "", ""]);
    // Around a place where the pointer is not, that is told at once.
    assert_eq!(replies(&mut t, "\x1b[1;1;2;2'w"), "\x1b[10;0;5;10;1&w");
    // Edges that are left out are where it is.
    assert_eq!(replies(&mut t, "\x1b['w"), "");
    assert_eq!(located(&mut t, Mouse::Move(None), 4, 8), "\x1b[10;0;5;9;1&w");
    // So is leaving the text.
    t.advance(b"\x1b[1;1;99;99'w");
    assert_eq!(located(&mut t, Mouse::Leave, 4, 8), "\x1b[10;0;5;9;1&w");
    // Turning it on again takes the rectangle away.
    t.advance(b"\x1b[1;1;2;2'w\x1b[1'z");
    assert_eq!(located(&mut t, Mouse::Move(None), 4, 8), "");
}

#[test]
fn the_locator_and_the_mouse_modes_replace_one_another() {
    let mut t = after("\x1b[?1000h\x1b[1'z\x1b[1'{");
    assert!(!t.mode(Mode::MouseNormal));
    t.advance(b"\x1b[?1000h");
    assert_eq!(located(&mut t, Mouse::Press(Button::Left), 0, 0), "");
    assert!(wants_mouse(&t));
}

#[test]
fn a_locator_left_on_goes_off_with_its_command_and_a_reset() {
    let on = "\x1b[1'z\x1b[1'{";
    let mut t = after(&format!("\x1b]133;A\x07$ \x1b]133;B\x07vms\r\n\x1b]133;C\x07{on}"));
    assert!(wants_clicks(&t));
    t.advance(b"\x1b]133;D;1\x07");
    assert_eq!((wants_clicks(&t), located(&mut t, Mouse::Press(Button::Left), 0, 0)), (false, String::new()));
    let mut t = after(&format!("{on}\x1bc"));
    assert_eq!((wants_clicks(&t), located(&mut t, Mouse::Press(Button::Left), 0, 0)), (false, String::new()));
}

#[test]
fn the_locator_goes_on_where_another_terminal_left_off() {
    let mut old = after("");
    let key = old.manner_key();
    old.advance(b"\x1b[2;1'z\x1b[1;3'{\x1b[5;6;70;80'w");
    assert_ne!(old.manner_key(), key);
    for bytes in [old.again(10), old.manner()] {
        let mut new = after("");
        new.go_on(&bytes);
        assert_eq!(new.manner_key(), old.manner_key());
        assert_eq!(located(&mut new, Mouse::Move(None), 1, 1), "");
        assert_eq!(located(&mut new, Mouse::Move(None), 0, 0), "\x1b[10;0;2;2;1&w");
        assert!(!wants_clicks(&new));
    }
}
