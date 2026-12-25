//! Where each letter of a row is shown when some of them run from right to left.

use ori_vt::Terminal;
use ori_vt::bidi::{Order, Path};
use ori_vt::cell::{Flags, Row};
use ori_vt::grid::Size;
use ori_vt::input::{self, Key, KeyEvent, Mods, Named};

fn rows(text: &str, columns: usize) -> Vec<Row> {
    let mut terminal = Terminal::new(Size { rows: 8, columns }, 100);
    terminal.advance(text.as_bytes());
    let used = (0..8).rev().find(|r| terminal.grid().row(*r).used() > 0).unwrap_or(0);
    (0..=used).map(|r| terminal.grid().row(r).clone()).collect()
}

/// What the rows of one paragraph show, each blank as a dot.
fn shown(text: &str, columns: usize, path: Path) -> Vec<String> {
    let rows = rows(text, columns);
    let one = |at: usize| {
        let order = Order::of(&rows, at, columns, path);
        let row = order.as_ref().map_or(rows[at].clone(), |o| rows[at].arranged(o));
        let letters = (0..columns).filter(|c| !row.cells()[*c].flags.has(Flags::SPACER));
        letters.map(|c| row.extra(c).and_then(|e| e.cluster.clone()).map_or_else(|| row.cells()[c].ch.to_string(), |c| c.to_string()).replace([' ', '\0'], ".")).collect()
    };
    (0..rows.len()).map(one).collect()
}

const PLAIN: Path = Path { leftwards: false, explicit: false, guessed: false, mirrored: false };
const LEFTWARDS: Path = Path { leftwards: true, ..PLAIN };

#[test]
fn text_without_such_letters_has_no_order_to_look_up() {
    for text in ["plain text 123", "日本語 é λ Ж ─┐", "नमस्ते"] {
        assert_eq!(Order::of(&rows(text, 20), 0, 20, PLAIN), None, "{text}");
    }
}

#[test]
fn words_are_in_order_and_not_only_the_letters_in_them() {
    // "Hello world", of which the first word stands on the right.
    assert_eq!(shown("שלום עולם", 12, PLAIN), ["םלוע.םולש..."]);
    assert_eq!(shown("say שלום עולם now", 20, PLAIN), ["say.םלוע.םולש.now..."]);
}

#[test]
fn the_fields_of_a_table_keep_their_places() {
    assert_eq!(shown("│אב│גד│x│", 9, PLAIN), ["│בא│דג│x│"]);
    // Blanks too, on either side of a word.
    assert_eq!(shown("│ אב │ גד │ x │", 15, PLAIN), ["│.בא.│.דג.│.x.│"]);
    assert_eq!(shown("│ אב │ x │", 10, LEFTWARDS), ["│.x.│.בא.│"]);
}

#[test]
fn what_a_program_puts_over_a_text_stays_where_it_was_put() {
    // A counter over a page of text, as the demo of notcurses has one.
    assert_eq!(shown("אבגדהוזחטי\x1b[1;4H\x1b[1m7.49\x1b[m", 10, PLAIN), ["גבא7.49יטח"]);
    assert_eq!(shown("אבגדהוזחטיכל\x1b[1;4H\x1b[1m2.5K a\x1b[m", 12, PLAIN), ["גבא2.5K.aלכי"]);
    // Drawn again in part, and a blank at its edge.
    assert_eq!(shown("אבגדהוזחטי\x1b[1;4H\x1b[1m 7.4\x1b[1;8H9\x1b[m", 10, PLAIN), ["גבא.7.49יט"]);
}

#[test]
fn what_was_put_over_a_text_stays_there_on_a_screen_that_is_printed_again() {
    let size = Size { rows: 4, columns: 10 };
    let mut terminal = Terminal::new(size, 100);
    terminal.advance("אבגדהוזחטי\x1b[1;4H\x1b[1m7.49\x1b[m".as_bytes());
    let mut again = Terminal::new(size, 100);
    again.advance(&terminal.again(100));
    let order = |t: &Terminal| Order::of(&[t.grid().row(0).clone()], 0, 10, PLAIN).unwrap();
    assert_eq!(order(&again), order(&terminal));
    assert_eq!(order(&again).shown(3), 3);
}

#[test]
fn a_sentence_of_which_a_part_is_written_anew_stays_one() {
    // A number changed in place, a letter changed in place, and a number in a colour that was
    // printed with the rest.
    assert_eq!(shown("אב 123 גד\x1b[1;4H456", 10, PLAIN), ["דג.456.בא."]);
    assert_eq!(shown("אב 123 גד\x1b[1;8H\x1b[1mהו", 10, PLAIN), ["וה.123.בא."]);
    assert_eq!(shown("אב \x1b[1m123\x1b[m גד", 10, PLAIN), ["דג.123.בא."]);
}

#[test]
fn numbers_within_run_from_left_to_right() {
    assert_eq!(shown("אב 123 גד", 10, PLAIN), ["דג.123.בא."]);
}

#[test]
fn a_paragraph_from_the_right_stands_on_the_right() {
    assert_eq!(shown("אב cd", 8, LEFTWARDS), ["...cd.בא"]);
    assert_eq!(shown("ab", 5, LEFTWARDS), ["...ab"]);
    // By its first letter, if it is to go by that.
    let guessed = Path { guessed: true, ..PLAIN };
    assert_eq!(shown("אב cd", 8, guessed), ["...cd.בא"]);
    assert_eq!(shown("cd אב", 8, guessed), ["cd.בא..."]);
    assert_eq!(shown("12", 4, Path { guessed: true, ..LEFTWARDS }), ["..12"]);
}

#[test]
fn a_program_that_puts_its_text_in_order_itself_is_not_put_in_order_again() {
    let explicit = Path { explicit: true, ..PLAIN };
    assert_eq!(shown("םולש", 5, explicit), ["םולש."]);
    assert_eq!(shown("ab", 4, Path { leftwards: true, ..explicit }), ["..ba"]);
}

#[test]
fn a_wrapped_paragraph_is_put_in_order_as_one_and_shown_row_by_row() {
    // The comma is between letters from the right, though they are on two rows.
    assert_eq!(shown("ab אבגד,הו", 8, PLAIN), ["ab.,דגבא", "וה......"]);
}

#[test]
fn wide_letters_stay_whole_and_marks_stay_on_their_letters() {
    assert_eq!(shown("א漢ב", 6, LEFTWARDS), ["..ב漢א"]);
    assert_eq!(shown("ab שָׁב", 7, PLAIN), ["ab.בשָׁ.."]);
}

#[test]
fn direction_marks_go_with_the_letter_before_them() {
    // The sign after the word belongs to it only with a mark behind that sign.
    assert_eq!(shown("אב! x", 6, PLAIN), ["בא!.x."]);
    assert_eq!(shown("אב!\u{200f} x", 6, PLAIN).concat().replace('\u{200f}', ""), "!בא.x.");
    // In front of a line there is no letter that could hold it.
    assert_eq!(shown("\u{200f}ab", 4, PLAIN), ["ab.."]);
}

#[test]
fn a_place_and_what_is_there_lead_to_each_other() {
    for (text, path) in [("ab אבגד 12 漢ה!", PLAIN), ("ab אבגד 12 漢ה!", LEFTWARDS), ("\u{202e}abc\u{202c}", PLAIN)] {
        let rows = rows(text, 20);
        let Some(order) = Order::of(&rows, 0, 20, path) else { continue };
        for column in 0..20 {
            assert_eq!(order.stored(order.shown(column)), column);
        }
    }
}

fn terminal(printed: &str) -> Terminal {
    let mut terminal = Terminal::new(Size { rows: 4, columns: 10 }, 100);
    terminal.advance(printed.as_bytes());
    terminal
}

fn paths(terminal: &Terminal) -> Vec<Path> {
    terminal.grid().numbers().map(|n| terminal.grid().path(n)).collect()
}

#[test]
fn a_direction_is_that_of_the_line_it_is_said_in_and_of_those_that_follow() {
    let t = terminal("one\r\ntwo\x1b[2 k\r\nthree\x1b[1 k\r\nfour");
    assert_eq!(paths(&t), [PLAIN, LEFTWARDS, PLAIN, PLAIN]);
    let t = terminal("one\r\n\x1b[3 Stwo\r\nthree\r\n\x1b[0 Sfour");
    assert_eq!(paths(&t), [PLAIN, LEFTWARDS, LEFTWARDS, PLAIN]);
    // Whether what is shown or what is stored is to be arranged makes no difference here.
    assert_eq!(paths(&terminal("\x1b[2;1 kab"))[0], LEFTWARDS);
    // Said on its second row, it is that of all of a line.
    assert_eq!(paths(&terminal("0123456789abc\x1b[2 k"))[0], LEFTWARDS);
    // A cleared screen takes what is in force, and a reset ends it.
    assert_eq!(paths(&terminal("\x1b[2 k\x1b[2J")), [LEFTWARDS; 4]);
    assert_eq!(paths(&terminal("\x1b[2 kab\x1bc")), [PLAIN; 4]);
    let modes = Path { explicit: true, guessed: true, mirrored: true, ..PLAIN };
    assert_eq!(paths(&terminal("\x1b[8l\x1b[?2501;2500h"))[0], modes);
}

#[test]
fn a_direction_stays_with_its_line_in_the_scrollback_and_at_another_width() {
    let mut t = terminal("\x1b[2 kone\x1b[1 k\r\n2\r\n3\r\n4\r\n5\r\n6");
    // It was said anew within the line, which holds for it.
    assert_eq!(paths(&t)[0], PLAIN);
    t = terminal("\x1b[2 kone\r\n\x1b[1 k2\r\n3\r\n4\r\n5\r\n6");
    assert_eq!(paths(&t), [LEFTWARDS, PLAIN, PLAIN, PLAIN, PLAIN, PLAIN]);
    t.resize(Size { rows: 4, columns: 2 }, (8, 16));
    let grid = t.grid();
    let last = grid.numbers().end;
    assert!((grid.numbers().start..last).any(|n| grid.path(n) == LEFTWARDS));
    assert_eq!(grid.path(last - 1), PLAIN);
}

#[test]
fn a_terminal_handed_over_keeps_the_directions() {
    let mut old = terminal("plain\r\n\x1b[2 k\x1b[8lright\r\n\x1b[?2501h\x1b[1 k\x1b[8hguess\r\n\x1b[2 kx");
    let mut new = Terminal::new(Size { rows: 4, columns: 10 }, 100);
    new.go_on(&old.again(100));
    assert_eq!(paths(&new), paths(&old));
    // And what is in force for the lines to come.
    for t in [&mut old, &mut new] {
        t.advance(b"\r\ny");
    }
    assert_eq!(paths(&new), paths(&old));
    assert!(paths(&new).last().unwrap().leftwards);
}

#[test]
fn arrows_change_places_only_in_a_line_from_the_right() {
    let sent = |printed: &str| {
        let event = KeyEvent::new(Key::Named(Named::Left), Mods::default());
        String::from_utf8(input::key(&terminal(printed), &event)).unwrap()
    };
    assert_eq!(sent("ab"), "\x1b[D");
    assert_eq!(sent("\x1b[2 kab"), "\x1b[C");
    assert_eq!(sent("\x1b[2 kab\x1b[?1243l"), "\x1b[D");
    assert_eq!(sent("\x1b[?2501hאב"), "\x1b[C");
    assert_eq!(sent("\x1b[?2501hab אב"), "\x1b[D");
}

#[test]
fn whoever_asks_is_told_of_the_modes() {
    let mut t = terminal("\x1b[8$p\x1b[?2501$p\x1b[?1243$p\x1b[?2500$p");
    assert_eq!(String::from_utf8(t.take_replies()).unwrap(), "\x1b[8;1$y\x1b[?2501;2$y\x1b[?1243;1$y\x1b[?2500;2$y");
}

#[test]
fn every_mirrored_frame_line_has_its_own_mirror_image() {
    use ori_vt::bidi::mirrored;
    for c in '\u{2500}'..='\u{257f}' {
        assert_eq!(mirrored(mirrored(c)), c);
    }
    assert_eq!("┌─┤╰".chars().map(mirrored).collect::<String>(), "┐─├╯");
}
