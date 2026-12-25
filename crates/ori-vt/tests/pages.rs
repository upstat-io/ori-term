//! Pages of memory and the status line: what is on them, what shows, and that they cost and
//! change nothing before a program asks for them.

use ori_vt::grid::{Grid, Point, Size};
use ori_vt::mode::Mode;
use ori_vt::terminal::Wish;
use ori_vt::{Event, Terminal};

const SIZE: Size = Size { rows: 4, columns: 10 };
const CELL: (u16, u16) = (8, 16);

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 100);
    t.advance(bytes.as_bytes());
    t
}

fn replies(t: &mut Terminal, bytes: &str) -> String {
    t.take_replies();
    t.advance(bytes.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

fn rows(grid: &Grid) -> Vec<String> {
    (0..grid.size().rows).map(|r| grid.row(r).text(0..usize::MAX).trim_end().to_string()).collect()
}

fn screen(t: &Terminal) -> Vec<String> {
    rows(t.grid())
}

fn status(t: &Terminal) -> Option<String> {
    t.status_line().map(|grid| rows(grid).remove(0))
}

/// All that a program or a person can see of it, page by page.
fn all(t: &mut Terminal) -> Vec<String> {
    let mut seen = vec![format!("{:?} {:?} {:?} {:?}", screen(t), t.cursor(), t.mode(Mode::CursorVisible), status(t))];
    let asked = "\x1b[?6n\x1b[\"v\x1b[?64$p\x1bP$q$}\x1b\\\x1bP$q$~\x1b\\\x1bP$qr\x1b\\\x1bP$qm\x1b\\\x1b[6n";
    seen.push(replies(t, asked));
    t.advance(b"\x1b[0$}");
    seen.push(replies(t, asked));
    for page in 1..=6 {
        t.advance(format!("\x1b[?64h\x1b[{page} P").as_bytes());
        seen.push(format!("{:?} {}", screen(t), replies(t, "\x1bP$qr\x1b\\")));
    }
    t.advance(b"\x1b8");
    seen.push(format!("{:?} {}", t.cursor(), replies(t, "\x1b[?6n")));
    seen
}

fn handed_over(t: &mut Terminal, size: Size) -> Terminal {
    let mut next = Terminal::new(size, 100);
    next.go_on(&t.again(100));
    next
}

#[test]
fn a_page_is_gone_to_and_keeps_what_is_on_it() {
    let mut t = after("one\x1b[2 Ptwo\x1b[4 Pfour");
    assert_eq!((screen(&t)[0].as_str(), t.cursor().column), ("      four", 9));
    for (go, page, text) in [("\x1b[2 P", 2, "   two"), ("\x1b[2 Q", 4, "      four"), ("\x1b[3 R", 1, "one"), ("\x1b[99 P", 6, ""), ("\x1b[ P", 1, "one")] {
        t.advance(go.as_bytes());
        assert_eq!((screen(&t)[0].as_str(), replies(&mut t, "\x1b[?6n")), (text, format!("\x1b[?1;10;{page}R")), "{go:?}");
    }
    // The next and the one before begin at the top left.
    t.advance(b"\x1b[3;3H\x1b[U");
    assert_eq!((screen(&t)[0].as_str(), t.cursor()), ("   two", Point::default()));
    t.advance(b"\x1b[3;3H\x1b[3V");
    assert_eq!((screen(&t)[0].as_str(), t.cursor()), ("one", Point::default()));
}

#[test]
fn only_the_first_page_has_a_scrollback() {
    let mut t = after("a\r\nb\r\nc\r\nd\r\ne\r\nf\x1b[2 P\x1b[H1\r\n2\r\n3\r\n4\r\n5\r\n6");
    assert_eq!((screen(&t), t.grid().scrollback(), t.is_alternate()), (["3", "4", "5", "6"].map(String::from).to_vec(), 0, true));
    let written = String::from_utf8(t.written(100)).unwrap();
    assert!(written.contains('a') && written.contains('f') && !written.contains('3'), "{written:?}");
    t.set_scrollback(1);
    t.advance(b"\x1b[1 P");
    assert_eq!((screen(&t), t.grid().scrollback(), t.is_alternate()), (["c", "d", "e", "f"].map(String::from).to_vec(), 1, false));
}

#[test]
fn each_page_has_margins_of_its_own() {
    let mut t = after("\x1b[2;3r\x1b[2 P");
    assert_eq!(replies(&mut t, "\x1bP$qr\x1b\\"), "\x1bP1$r1;4r\x1b\\");
    t.advance(b"\x1b[1;2r\x1b[1 P");
    assert_eq!(replies(&mut t, "\x1bP$qr\x1b\\"), "\x1bP1$r2;3r\x1b\\");
    assert_eq!(replies(&mut t, "\x1b[2 P\x1bP$qr\x1b\\"), "\x1bP1$r1;2r\x1b\\");
    // The mode that allows left and right ones takes them away everywhere.
    t.advance(b"\x1b[?69h\x1b[2;4s\x1b[1 P\x1b[?69l\x1b[?69h\x1b[2 P");
    assert_eq!(replies(&mut t, "\x1bP$qs\x1b\\"), "\x1bP1$r1;10s\x1b\\");
}

#[test]
fn a_page_that_does_not_show_changes_nothing_that_is_seen() {
    let mut t = after("seen\x1b[?64l\x1b[2 P");
    assert!(!t.mode(Mode::CursorVisible) && t.cursor() == Point { row: 0, column: 4 });
    let before = (t.grid().revision(), t.graphics().revision());
    t.take_events();
    t.advance(b"\x1b[Hhidden\r\n\n\n\n\nmore\x1b_Ga=T,f=24,s=1,v=1;AAAA\x1b\\\x1b[1;1;2;2;1,r");
    assert_eq!((t.grid().revision(), t.graphics().revision()), before);
    assert!(!t.has_events() && t.graphics().is_empty() && t.edges(t.grid().number(0)).is_empty());
    assert_eq!(screen(&t)[0], "seen");
    // The view says which page it is on, and the mode whether it goes along.
    assert_eq!(replies(&mut t, "\x1b[\"v\x1b[?64$p"), "\x1b[4;10;1;1;1\"w\x1b[?64;2$y");
    assert_eq!(replies(&mut t, "\x1b[?64h\x1b[\"v\x1b[?64$p"), "\x1b[4;10;1;1;2\"w\x1b[?64;1$y");
    assert!(t.mode(Mode::CursorVisible) && t.grid().revision() != before.0 && !t.graphics().is_empty());
}

#[test]
fn a_copy_goes_from_one_page_to_another() {
    // A menu over the text, which then is there again.
    let mut t = after("abcdef\r\nghijkl\x1b[1;2;2;4;1;3;3;2$v");
    assert_eq!(screen(&t)[..2], ["abcdef", "ghijkl"]);
    t.advance(b"\x1b[1;2H###\x1b[2;2H###");
    assert_eq!(screen(&t)[..2], ["a###ef", "g###kl"]);
    t.advance(b"\x1b[3;3;4;5;2;1;2;1$v");
    assert_eq!(screen(&t)[..2], ["abcdef", "ghijkl"]);
    t.advance(b"\x1b[2 P");
    assert_eq!(screen(&t), ["", "", "  bcd", "  hij"]);
    // A sum is of the page that it asks for.
    assert_eq!(replies(&mut t, "\x1b[2$~\x1b[0$~"), "");
    t.give_sums(true);
    let of = |t: &mut Terminal, page: u8| replies(t, &format!("\x1b[1;{page};1;1;1;1*y"));
    assert_ne!(of(&mut t, 1), of(&mut t, 2));
    assert_eq!(of(&mut t, 0), of(&mut t, 2));
}

#[test]
fn a_saved_cursor_knows_its_page() {
    let t = after("\x1b[2 P\x1b[2;3Hx\x1b7\x1b[1 P\x1b[4;4H\x1b8");
    assert_eq!((screen(&t)[1].as_str(), t.cursor()), ("  x", Point { row: 1, column: 3 }));
    // One that was never saved leads to no other page.
    assert_eq!(replies(&mut after("\x1b[3 P\x1b8"), "\x1b[?6n"), "\x1b[?1;1;3R");
}

#[test]
fn there_are_no_pages_beside_the_alternate_screen() {
    let mut t = after("one\x1b[2 Ptwo\x1b[?1049h\x1b[Halt\x1b[1 P\x1b[U\x1b[V");
    assert_eq!((screen(&t)[0].as_str(), t.cursor().column), ("alt", 3));
    assert_eq!(replies(&mut t, "\x1b[?6n\x1b[\"v"), "\x1b[?1;4;1R\x1b[4;10;1;1;1\"w");
    t.advance(b"\x1b[?1049l");
    assert_eq!((screen(&t)[0].as_str(), replies(&mut t, "\x1b[?6n")), ("   two", "\x1b[?1;7;2R".into()));
    // Those behind it go with a reset.
    t.advance(b"\x1b[?1049h\x1b[62\"p\x1b[?1049l");
    assert_eq!((screen(&t)[0].as_str(), replies(&mut t, "\x1b[?6n")), ("one", "\x1b[?1;7;1R".into()));
}

#[test]
fn a_reset_drops_all_pages() {
    for reset in ["\x1bc", "\x1b[62\"p"] {
        let mut t = after(&format!("\x1b[2 Ptwo\x1b[?64l\x1b[3 Pthree{reset}\x1b[?64$p"));
        assert_eq!(t.take_replies(), b"\x1b[?64;1$y", "{reset:?}");
        for page in 1..=6 {
            t.advance(format!("\x1b[{page} P").as_bytes());
            assert!(screen(&t).iter().all(String::is_empty), "{reset:?}");
        }
    }
}

#[test]
fn a_new_size_reaches_every_page() {
    let mut t = after("a long line of the first page\x1b[2 P\x1b[Hsecond page\x1b[?64l\x1b[3 P\x1b[Hthird");
    for size in [Size { rows: 2, columns: 5 }, Size { rows: 6, columns: 40 }, Size { rows: 1, columns: 2 }, Size { rows: 5, columns: 12 }] {
        t.resize(size, CELL);
        for page in [2, 1, 3] {
            t.advance(format!("\x1b[?64h\x1b[{page} P\x1b[?64l").as_bytes());
            assert_eq!(t.grid().size(), size);
            t.advance(b"\x1b[99;99H\x1b[r\n");
        }
    }
    let mut t = after("a long line of the first page\x1b[2 P\x1b[Hx");
    t.resize(Size { rows: 4, columns: 40 }, CELL);
    t.advance(b"\x1b[1 P");
    assert_eq!(screen(&t)[0], "a long line of the first page");
}

#[test]
fn the_status_line_takes_what_is_written_there() {
    let mut t = after("text\x1b[2$~");
    assert_eq!((t.take_events(), t.grid().size().rows, status(&t)), (vec![Event::StatusLine], 3, Some(String::new())));
    t.advance(b"\x1b[1$}\x1b[1;3Hready\x1b[0$}er");
    assert_eq!((screen(&t), status(&t).as_deref()), (["texter", "", ""].map(String::from).to_vec(), Some("  ready")));
    assert_eq!(replies(&mut t, "\x1bP$q$~\x1b\\\x1bP$q$}\x1b\\\x1b[1$}\x1bP$q$}\x1b\\"), "\x1bP1$r2$~\x1b\\\x1bP1$r0$}\x1b\\\x1bP1$r1$}\x1b\\");
    // What says so once more, as the way there in terminfo does, keeps it.
    t.advance(b"\x1b[2$~");
    assert_eq!(status(&t).as_deref(), Some("  ready"));
    // Nothing gets from there into the scrollback.
    t.advance(b"\n\n\n");
    assert_eq!((status(&t).as_deref(), t.grid().scrollback()), (Some(""), 0));
    t.advance(b"\x1b[0$~!");
    assert_eq!((screen(&t), status(&t)), (["texter!", "", "", ""].map(String::from).to_vec(), None));
}

#[test]
fn a_status_line_of_the_terminal_there_is_none() {
    let mut t = after("a\x1b[1$~\x1b[1$}b");
    assert_eq!((screen(&t)[0].as_str(), status(&t), t.has_events()), ("ab", None, false));
    assert_eq!(replies(&mut t, "\x1bP$q$~\x1b\\\x1bP$q$}\x1b\\"), "\x1bP1$r0$~\x1b\\\x1bP1$r0$}\x1b\\");
    // To ask for it takes the other away, even while that is written to.
    t.advance(b"\x1b[2$~\x1b[1$}x\x1b[1$~c");
    assert_eq!((screen(&t)[0].as_str(), status(&t)), ("abc", None));
}

#[test]
fn the_status_line_has_a_cursor_and_looks_of_its_own() {
    let mut t = after("\x1b[2$~\x1b[2;2H\x1b[1m\x1b[?25l\x1b[1$}");
    assert_eq!((t.cursor(), t.status_cursor()), (Point { row: 1, column: 1 }, Some(0)));
    assert!(!t.mode(Mode::CursorVisible));
    // It is on line 1, and says so.
    assert_eq!(replies(&mut t, "\x1b[3;4H\x1b[B\x1b[6n\x1bP$qm\x1b\\"), "\x1b[1;4R\x1bP1$r0m\x1b\\");
    t.advance(b"\x1b[?7l\x1b[?6h\x1b7\x1b[31m\x1b[?25l");
    assert_eq!(t.status_cursor(), None);
    assert_eq!(replies(&mut t, "\x1b[0$}\x1bP$qm\x1b\\\x1b[6n\x1b[?7$p\x1b[?6$p"), "\x1bP1$r0;1m\x1b\\\x1b[2;2R\x1b[?7;1$y\x1b[?6;2$y");
    t.advance(b"\x1b[?25h\x1b[1$}\x1b[2J");
    assert!(t.mode(Mode::CursorVisible) && t.status_cursor().is_none());
}

#[test]
fn the_status_line_outlives_a_resize_while_it_is_written_to() {
    let mut t = after("text\x1b[2$~\x1b[1$}status");
    t.resize(Size { rows: 3, columns: 4 }, CELL);
    t.advance(b"X");
    assert_eq!((screen(&t), status(&t).as_deref()), (["text", ""].map(String::from).to_vec(), Some("staX")));
    // The screen keeps a row, and the line gives way.
    t.resize(Size { rows: 1, columns: 8 }, CELL);
    t.advance(b"\x1b[0$}er\x1b[1$}");
    assert_eq!((screen(&t), status(&t), t.status_cursor()), (vec!["texter".to_string()], None, None));
    t.resize(Size { rows: 5, columns: 8 }, CELL);
    assert_eq!((t.grid().size().rows, status(&t).is_some()), (4, true));
    t.advance(b"\x1b[0$~");
    assert_eq!((t.grid().size().rows, screen(&t)[0].as_str()), (5, "texter"));
}

#[test]
fn what_concerns_the_whole_screen_does_so_from_the_status_line() {
    let mut t = after("text\x1b[2$~\x1b[1$}s\x1b[?1049halt?\x1b[18t");
    assert_eq!((t.is_alternate(), screen(&t)[0].as_str(), status(&t).as_deref()), (true, "", Some("salt?")));
    assert_eq!(t.take_replies(), b"\x1b[8;3;10t");
    t.advance(b"\x1b[?1049l\x1b[2 P\x1b[0$}2");
    assert_eq!((screen(&t)[0].as_str(), status(&t).as_deref()), ("    2", Some("salt?")));
    // A soft reset leaves the line and keeps it, a full one takes it away.
    t.advance(b"\x1b[1$}\x1b[!p!");
    assert_eq!((screen(&t)[0].as_str(), status(&t).as_deref()), ("    2!", Some("salt?")));
    t.advance(b"\x1b[1$}\x1b[?40h\x1b[?3h");
    assert_eq!(status(&t).as_deref(), Some(""));
    t.advance(b"\x1bc");
    assert_eq!((t.grid().size().rows, status(&t)), (4, None));
}

#[test]
fn the_size_of_a_page_is_a_wish() {
    let cells = |rows, columns| vec![Event::Wish(Wish::Cells(Size { rows, columns }))];
    for (asked, wish) in [("\x1b[$|", cells(4, 80)), ("\x1b[80$|", cells(4, 80)), ("\x1b[132$|", cells(4, 132)), ("\x1b[90$|", vec![]), ("\x1b[36*|", cells(36, 10)), ("\x1b[256*|", vec![])] {
        let mut t = after(&format!("text{asked}"));
        assert_eq!((t.take_events(), screen(&t)[0].as_str(), t.grid().size()), (wish, "text", SIZE), "{asked:?}");
    }
    assert_eq!(replies(&mut after(""), "\x1bP$qt\x1b\\\x1bP$q*|\x1b\\\x1bP$q$|\x1b\\"), "\x1bP1$r4t\x1b\\\x1bP1$r4*|\x1b\\\x1bP1$r10$|\x1b\\");
}

#[test]
fn programs_have_no_status_line_where_nobody_wants_one() {
    let asked = "\x1bP$q$}\x1b\\\x1bP$q$~\x1b\\";
    let none = "\x1bP1$r0$}\x1b\\\x1bP1$r0$~\x1b\\";
    let refused = |t: &mut Terminal, first: &str| {
        t.take_events();
        t.advance(format!("\x1b[H\x1b[J{first}\x1b[2$~\x1b[1$}}er").as_bytes());
        assert_eq!((screen(t)[0].as_str(), t.grid().size().rows, status(t), t.has_events()), (&*format!("{first}er"), 4, None, false));
        assert_eq!(replies(t, asked), none);
    };
    // From the start, and after a reset.
    let mut t = after("");
    t.set_status_lines(false);
    refused(&mut t, "text");
    t.advance(b"\x1bc");
    refused(&mut t, "text");
    // While one is written to: the row comes back, and what follows is for the screen.
    let mut t = after("text\x1b[2$~\x1b[1$}status");
    t.take_events();
    t.set_status_lines(false);
    assert_eq!((screen(&t), status(&t), t.status_cursor(), t.take_events()), (["text", "", "", ""].map(String::from).to_vec(), None, None, vec![Event::StatusLine]));
    assert_eq!((t.cursor(), replies(&mut t, asked).as_str()), (Point { row: 0, column: 4 }, none));
    t.advance(b"er");
    assert_eq!(screen(&t)[0], "texter");
    refused(&mut t, "more");
    // Said twice it is no news, and once more allowed there is none until a program asks.
    t.set_status_lines(false);
    t.set_status_lines(true);
    assert!(!t.has_events() && status(&t).is_none());
    t.advance(b"\x1b[2$~\x1b[1$}new");
    assert_eq!((status(&t).as_deref(), t.grid().size().rows, t.take_events()), (Some("new"), 3, vec![Event::StatusLine]));
    t.set_status_lines(true);
    assert_eq!((status(&t).as_deref(), t.has_events()), (Some("new"), false));
}

#[test]
fn a_status_line_that_is_handed_over_leaves_nothing_where_nobody_wants_one() {
    for case in ["text\x1b[2$~\x1b[1$}status", "text\x1b[2$~\x1b[1$}status\x1b[0$}"] {
        let mut t = after(case);
        for state in [t.again(100), t.manner()] {
            let mut next = Terminal::new(SIZE, 100);
            next.set_status_lines(false);
            next.go_on(&state);
            assert_eq!((status(&next), next.grid().size().rows), (None, 4));
            assert!(!screen(&next).concat().contains("status"), "{:?}", screen(&next));
        }
    }
}

#[test]
fn pages_and_the_status_line_are_handed_over() {
    let pages = "one\x1b7\x1b[2;3r\x1b[2 P\x1b[1;2H\x1b[32mtwo\x1b[1;3r\x1b[?69h\x1b[2;5s\x1b[4 P\x1b[3;1H\x1b[4mfour";
    let line = "\x1b[2$~\x1b[1$}\x1b[33mstatus\x1b7\x1b[?7l";
    let cases = [
        pages.to_string(),
        format!("{pages}\x1b[2 P\x1b7\x1b[4 P"),
        format!("{pages}\x1b[6 P\x1b[2;2H\x1b7\x1b[1 P"),
        format!("{pages}\x1b[?64l\x1b[2 P\x1b[1;1H"),
        format!("{pages}\x1b[?64l\x1b[5 P"),
        format!("{pages}\x1b[?64l\x1b[1 P\x1b[?1049halternate"),
        line.to_string(),
        format!("text{line}\x1b[0$}}er"),
        format!("{pages}{line}"),
        format!("{pages}\x1b[?64l{line}\x1b[1 P\x1b[0$}}\x1b[?1049h\x1b[1$}}"),
        format!("{line}\x1b[1;10Hx"),
        format!("{line}\x1b[?7h\x1b[1;10Hx"),
    ];
    for case in cases {
        // Once as it is, and once with more text after it.
        for more in ["", "é\u{301}\x1b[Dy", "\x1b8z"] {
            let mut t = after(&case);
            let mut next = handed_over(&mut t, SIZE);
            t.advance(more.as_bytes());
            next.advance(more.as_bytes());
            assert_eq!(all(&mut next), all(&mut t), "{case:?} {more:?}");
        }
    }
}

/// Whatever a program does with them, the one that takes over has the same, and no size and no
/// order of commands is too much.
#[test]
fn any_order_of_commands_is_handed_over() {
    const PARTS: [&str; 34] = [
        "a", "word", "a long line that wraps", "\r\n", "\n", "\x1b[2;3H", "\x1b[4;9H", "\x1b[31m", "\x1b[m", "\x1b[2;3r", "\x1b[r", "\x1b7", "\x1b8", "\x1b[2 P", "\x1b[3 P", "\x1b[1 P", "\x1b[U", "\x1b[V",
        "\x1b[?64l", "\x1b[?64h", "\x1b[2$~", "\x1b[0$~", "\x1b[1$}", "\x1b[0$}", "\x1b[?1049h", "\x1b[?1049l", "\x1b[1;1;2;4;1;2;2;2$v", "\x1b[?6h", "\x1b[?6l", "\x1b[?69h\x1b[2;6s", "\x1b[?69l", "\x1b[2J", "\x1b[!p", "\x1b[?7l\x1b[?7h",
    ];
    let mut state = 88172645463325252u64;
    let mut pick = |most: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize % most
    };
    for _ in 0..3000 {
        let (mut t, mut size, mut done) = (after(""), SIZE, String::new());
        for _ in 0..pick(40) {
            let part = PARTS[pick(PARTS.len())];
            t.advance(part.as_bytes());
            done.push_str(part);
            if pick(20) == 0 {
                size = Size { rows: 1 + pick(6), columns: 2 + pick(14) };
                t.resize(size, CELL);
                done.push_str(&format!(" {size:?} "));
            }
        }
        let mut next = handed_over(&mut t, size);
        assert_eq!(all(&mut next), all(&mut t), "{done:?} at {size:?}");
    }
}

/// A page is a screen of cells at most, and there are five beside the one that text goes to.
#[test]
fn pages_are_there_only_with_something_on_them() {
    let visit = |text: &str| (1..=6).map(|page| format!("\x1b[{page} P{text}")).collect::<String>();
    let mut t = after(&(visit("") + "\x1b[1 P"));
    // None is left over, so a page that is gone to is a new one each time.
    let revision = |t: &mut Terminal| {
        t.advance(b"\x1b[2 P");
        let revision = t.grid().revision();
        t.advance(b"\x1b[1 P");
        revision
    };
    assert_ne!(revision(&mut t), revision(&mut t));
    t.advance((visit("x") + "\x1b[1 P").as_bytes());
    assert_eq!(revision(&mut t), revision(&mut t));
}

#[test]
fn the_scrollback_is_found_from_wherever_text_goes() {
    let wide = Size { rows: 4, columns: 40 };
    let lines: String = (0..3000).map(|n| format!("\x1b[3{}mline {n} of many\x1b[m\r\n", n % 8)).collect();
    let saved = |t: &Terminal| String::from_utf8(t.written(9000)).unwrap();
    let mut usual = Terminal::new(wide, 9000);
    usual.advance(lines.as_bytes());
    let all = saved(&usual);
    for elsewhere in ["\x1b[2 Ptwo", "\x1b[2$~\x1b[1$}status", "\x1b[2 P\x1b[2$~\x1b[1$}both", "\x1b[?1049hother", "\x1b[3 P\x1b[?1049hother", "\x1b[2$~\x1b[?1049h\x1b[1$}all"] {
        let mut t = Terminal::new(wide, 9000);
        t.advance((lines.clone() + elsewhere).as_bytes());
        assert!(saved(&t) == all, "{elsewhere:?}");
        t.resize(Size { columns: 9, ..wide }, CELL);
        assert!(t.rewrap_more(1), "{elsewhere:?}");
        while t.rewrap_more(500) {}
        assert!(saved(&t) == all, "{elsewhere:?} at another width");
        t.set_scrollback(20);
        // It may begin within a line.
        let left = saved(&t).split_once("\r\n").unwrap().1.to_string();
        assert!(all.ends_with(&left) && left.len() < 1000 && left.contains("line 2995 "), "{elsewhere:?} {left:?}");
    }
}

#[test]
fn a_cursor_that_waits_after_a_block_is_handed_over() {
    for block in ["w=2;c", "s=2;c", "s=2:w=1;c"] {
        let mut t = after(&format!("\x1b[1;9H\x1b]66;{block}\x07"));
        let mut next = handed_over(&mut t, SIZE);
        t.advance(b"x");
        next.advance(b"x");
        assert_eq!((screen(&next), next.cursor()), (screen(&t), t.cursor()), "{block:?}");
        assert!(next.grid().row(0).bit(8).is_some(), "{block:?}");
    }
}
