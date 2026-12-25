//! Lines of double width and height.

use ori_vt::Terminal;
use ori_vt::cell::{Cell, LineSize, Pen, Row};
use ori_vt::grid::Size;

const LARGE: [LineSize; 3] = [LineSize::Wide, LineSize::Upper, LineSize::Lower];

#[test]
fn half_of_the_letters_fit_into_a_large_line() {
    for (all, large) in [(80, 40), (81, 40), (2, 1), (1, 1)] {
        assert_eq!(LineSize::Ordinary.columns(all), all);
        assert_eq!(LARGE.map(|size| size.columns(all)), [large; 3]);
    }
}

#[test]
fn a_line_is_ordinary_until_somebody_says_otherwise() {
    let mut t = Terminal::new(Size { rows: 2, columns: 10 }, 5);
    t.advance("text\r\n\x1b]66;s=2;tall\x07\r\n\r\nmore".as_bytes());
    assert!(t.grid().numbers().all(|n| t.grid().line(n).unwrap().size() == LineSize::Ordinary));
}

#[test]
fn a_row_keeps_its_letters_whatever_its_size() {
    let mut row = Row::new(10, Cell::default());
    (0..).zip("0123456789".chars()).for_each(|(column, c)| row.write(column, c, false, &Pen::default()));
    for size in LARGE.into_iter().chain([LineSize::Ordinary]) {
        row.set_size(size);
        let kept: String = row.cells().iter().map(|cell| cell.ch).collect();
        assert_eq!((row.size(), row.is_tall(), kept.as_str()), (size, false, "0123456789"));
        assert_eq!(row.text(0..10), if size == LineSize::Ordinary { &kept } else { "01234" });
    }
}

const NAMES: [(&str, LineSize); 4] = [("\x1b#3", LineSize::Upper), ("\x1b#4", LineSize::Lower), ("\x1b#5", LineSize::Ordinary), ("\x1b#6", LineSize::Wide)];
const SIZE: Size = Size { rows: 6, columns: 20 };

fn after(bytes: &str) -> Terminal {
    let mut t = Terminal::new(SIZE, 50);
    t.advance(bytes.as_bytes());
    t
}

/// A letter for the size of each row: ordinary, wide, upper, lower.
fn sizes(t: &Terminal) -> String {
    (0..t.grid().size().rows).map(|r| ['o', 'W', 'U', 'L'][t.grid().row(r).size() as usize]).collect()
}

fn rows(t: &Terminal) -> Vec<String> {
    (0..t.grid().size().rows).map(|r| t.grid().row(r).text(0..usize::MAX)).collect()
}

fn cursor(t: &Terminal) -> (usize, usize) {
    let point = t.cursor();
    (point.row + 1, point.column + 1)
}

/// Six wide lines with their number on each, and the cursor where it is said.
fn wide(more: &str) -> Terminal {
    after(&((1..=6).map(|r| format!("\x1b[{r}H\x1b#6{r}")).collect::<String>() + more))
}

#[test]
fn a_program_sizes_the_line_of_the_cursor_and_it_is_drawn_anew() {
    let mut t = after("one\r\ntwo\x1b[H");
    for (name, size) in NAMES {
        let before = t.grid().row(0).stamp();
        t.advance(name.as_bytes());
        assert_eq!((t.grid().row(0).size(), t.grid().row(1).size()), (size, LineSize::Ordinary));
        assert!(t.grid().row(0).stamp() > before);
        t.advance(name.as_bytes());
        assert_eq!(rows(&t)[..2], ["one", "two"]);
    }
}

#[test]
fn half_of_the_columns_are_reached_and_the_rest_is_kept() {
    let long = "abcdefghijklmnopqrst";
    let mut t = after(&format!("{long}\x1b#6"));
    assert_eq!((rows(&t)[0].as_str(), cursor(&t)), (&long[..10], (1, 10)));
    // The letter after a full line goes to the next one.
    t.advance(b"x");
    assert_eq!((rows(&t)[1].as_str(), cursor(&t)), ("x", (2, 2)));
    t.advance(b"\x1b[H\x1b#5");
    assert_eq!(rows(&t)[0], long);
    assert!(t.grid().numbers().all(|n| !t.grid().line(n).unwrap().wrapped));
}

#[test]
fn the_cursor_never_leaves_what_shows() {
    for (moves, there) in [
        ("\x1b[1;15H\x1b#6", (1, 10)), ("\x1b#6\x1b[1;15H", (1, 10)), ("\x1b#6\x1b[15G", (1, 10)), ("\x1b#6\x1b[15`", (1, 10)), ("\x1b#6\x1b[14C", (1, 10)), ("\x1b#6\x1b[14a", (1, 10)), ("\x1b#6\t\t", (1, 10)),
        ("\x1b[2H\x1b#6\x1b[1;15H\x1b[B", (2, 10)), ("\x1b[2H\x1b#6\x1b[1;15H\n", (2, 10)), ("\x1b[2H\x1b#6\x1b[1;15H\x1bD", (2, 10)), ("\x1b[2H\x1b#6\x1b[3;15H\x1bM", (2, 10)), ("\x1b[2H\x1b#6\x1b[3;15H\x1b[A", (2, 10)),
        ("\x1b[2H\x1b#6\x1b[3;15H\x1b[2d", (2, 10)), ("\x1b[2H\x1b#6\x1b[1;15H\x1b[2B", (3, 15)), ("\x1b[1;15H\x1b7\x1b#6\x1b8", (1, 10)), ("\x1b[2H\x1b#6\x1b[1;15H\x1b[S", (1, 10)), ("\x1b#6\x1b[2;15H\x1b[T", (2, 10)),
        ("\x1b#6abcdefghijkl\x1b[?45h\x1b[2;1H\x08", (2, 1)), ("\x1b#6\x1b[?45h\x1b[?1045h\x1b[2;1H\x08", (1, 10)), ("\x1b#6\x1b[1;9H\x1b9\x1b9", (1, 10)), ("\x1b[2H\x1b#6\x1b[1;15H\x1b[?1049h\x1b[2;15H\x1b[?1049l", (1, 15)),
    ] {
        let mut t = after(moves);
        assert_eq!(cursor(&t), there, "{moves:?}");
        t.advance(b"x");
        assert!(rows(&t).concat().contains('x'), "{moves:?}: what is written is seen");
    }
}

#[test]
fn text_goes_on_in_the_next_line_and_the_two_are_not_one() {
    let t = after("\x1b#6abcdefghijkl");
    assert_eq!((rows(&t)[..2].join("|"), t.grid().row(0).wrapped), ("abcdefghij|kl".into(), false));
    // A wide character that has no room left does so too.
    let t = after("\x1b#6abcdefghi中");
    assert_eq!((rows(&t)[..2].join("|"), cursor(&t)), ("abcdefghi|中".into(), (2, 3)));
    let t = after("\x1b#6\x1b[?7labcdefghijkl");
    assert_eq!((rows(&t)[0].as_str(), cursor(&t)), ("abcdefghil", (1, 10)));
    let t = after("\x1b#6a\x1b[14b");
    assert_eq!(rows(&t)[..2].join("|"), "aaaaaaaaaa|aaaaa");
    // The line that ran on into one that becomes large ends before it.
    let t = after(&("a".repeat(25) + "\x1b#6"));
    assert_eq!((t.grid().row(0).wrapped, sizes(&t).as_str()), (false, "oWoooo"));
}

#[test]
fn what_clears_a_line_wholly_ends_its_size() {
    for (more, left) in [
        ("\x1b[3H\x1b[K", "WWWWWW"), ("\x1b[3;5H\x1b[1K", "WWWWWW"), ("\x1b[3H\x1b[2K", "WWWWWW"), ("\x1b[3H\x1b[30X", "WWWWWW"), ("\x1b[!p", "WWWWWW"),
        ("\x1b[3;5H\x1b[J", "WWWooo"), ("\x1b[3H\x1b[J", "WWoooo"), ("\x1b[H\x1b[J", "oooooo"), ("\x1b[3;5H\x1b[1J", "ooWWWW"), ("\x1b[2J", "oooooo"), ("\x1b[?2J", "oooooo"), ("\x1b[3;5H\x1b[?J", "WWWooo"),
        ("\x1bc", "oooooo"), ("\x1b#8", "oooooo"), ("\x1b[?40h\x1b[?3l", "oooooo"), ("\x1b[?1049h", "oooooo"), ("\x1b[?1049h\x1b[?1049l", "WWWWWW"),
        ("\x1b[3H\x1b[L", "WWoWWW"), ("\x1b[3H\x1b[M", "WWWWWo"), ("\x1b[6H\n", "WWWWWo"), ("\x1b[H\x1bM", "oWWWWW"), ("\x1b[2S", "WWWWoo"), ("\x1b[2T", "ooWWWW"), ("\x1b[2;5r\x1b[3H\x1b[L", "WWoWWW"), ("\x1b[22J", "oooooo"),
    ] {
        assert_eq!(sizes(&wide(more)), left, "{more:?}");
    }
}

#[test]
fn rectangles_change_letters_and_no_sizes() {
    let t = wide("\x1b[88;1;1;3;20$x");
    assert_eq!((sizes(&t).as_str(), rows(&t)[2].as_str(), t.grid().row(2).cells()[19].ch), ("WWWWWW", "XXXXXXXXXX", 'X'));
    assert_eq!(sizes(&wide("\x1b[1;1;3;20$z")), "WWWWWW");
    let t = after("\x1b#6abc\x1b[1;1;1;20;1;3;1;1$v");
    assert_eq!((sizes(&t).as_str(), rows(&t)[2].as_str()), ("Wooooo", "abc"));
    // Letters are pushed as far as they show.
    for (keys, shown, kept) in [("\x1b[2@", "  abcdefgh", "klmnopqrst"), ("\x1b[2P", "cdefghij", "klmnopqrst"), ("\x1b[4hXY", "XYabcdefgh", "klmnopqrst"), ("\x1b[2'}", "  abcdefgh", "klmnopqrst"), ("\x1b[2'~", "cdefghij", "klmnopqrst")] {
        let mut t = after(&format!("abcdefghijklmnopqrst\x1b#6\r{keys}"));
        assert_eq!(rows(&t)[0], shown, "{keys:?}");
        t.advance(b"\r\x1b#5");
        assert_eq!(rows(&t)[0].get(10..), Some(kept), "{keys:?}");
    }
}

#[test]
fn side_margins_and_large_letters_exclude_each_other() {
    assert_eq!(sizes(&wide("\x1b[?69h")), "oooooo");
    assert_eq!(sizes(&after("\x1b[?69h\x1b[3;8s\x1b#6")), "oooooo");
    assert_eq!(sizes(&after("\x1b[?69h\x1b[?69l\x1b#6")), "Wooooo");
    // Also on the screen that waits.
    assert_eq!(sizes(&wide("\x1b[?1049h\x1b[?69h\x1b[?1049l")), "oooooo");
}

#[test]
fn the_status_line_has_no_large_letters() {
    let t = after("\x1b[2$~\x1b[1$}\x1b#6abcdefghijkl");
    let line = t.status_line().unwrap();
    assert_eq!((line.row(0).size(), line.row(0).text(0..20).as_str()), (LineSize::Ordinary, "abcdefghijkl"));
}

#[test]
fn a_line_is_large_or_has_blocks_and_the_later_counts() {
    for block in ["\x1b]66;s=2;ab\x07", "\x1b]66;w=2;ab\x07"] {
        let t = after(&format!("\x1b#6{block}"));
        assert_eq!((sizes(&t).as_str(), t.grid().row(0).bit(0).is_some()), ("oooooo", true), "{block:?}");
        let t = after(&format!("{block}\x1b[H\x1b#6"));
        assert_eq!(sizes(&t), "Wooooo", "{block:?}");
        assert!((0..2).all(|r| (0..20).all(|c| t.grid().row(r).bit(c).is_none())), "{block:?}");
        let t = after(&format!("{block}\x1b[4H\x1b#6\x1b[1;1;2;9;1;4;1;1$v"));
        assert_eq!((sizes(&t).as_str(), t.grid().row(3).bit(0).is_some()), ("oooooo", true), "{block:?}");
        // A block needs as many columns as show.
        let t = after(&format!("\x1b#6abcdefghi{block}"));
        assert_eq!((sizes(&t).as_str(), t.grid().row(1).bit(0).is_some()), ("Wooooo", true), "{block:?}");
    }
}

#[test]
fn large_lines_stay_so_in_the_scrollback_and_at_every_width() {
    let mut t = after("a long line that is wrapped\r\n\x1b#3abcdefghij\r\n\x1b#4abcdefghij\r\nlast");
    t.advance("\r\n".repeat(9).as_bytes());
    let all = |t: &Terminal| t.grid().numbers().map(|n| t.grid().line(n).unwrap()).filter(|l| l.used() > 0).map(|l| (l.text(0..99), l.size())).collect::<Vec<_>>();
    let before = all(&t);
    assert_eq!(before.iter().filter(|(text, size)| text == "abcdefghij" && *size != LineSize::Ordinary).count(), 2);
    for columns in [12, 7, 33, 20] {
        t.resize(Size { columns, ..SIZE }, (8, 16));
        while t.rewrap_more(100) {}
        let now = all(&t);
        let large: Vec<_> = now.iter().filter(|(_, size)| *size != LineSize::Ordinary).map(|(text, size)| (text.as_str(), *size)).collect();
        let shown = if columns == 12 { "abcdef" } else if columns == 7 { "abc" } else { "abcdefg" };
        assert_eq!(large, [(shown, LineSize::Upper), (shown, LineSize::Lower)], "{columns}");
    }
    let mut t = after("\x1b#6abcdefghij\r\n");
    t.resize(Size { columns: 12, ..SIZE }, (8, 16));
    t.resize(SIZE, (8, 16));
    assert_eq!(rows(&t)[0], "abcdefghij", "what was only hidden is there again");
}

#[test]
fn a_page_with_a_large_line_is_no_blank_one() {
    let mut t = after("\x1b[2 P\x1b#6\x1b[1 P");
    t.advance(b"\x1b[2 P");
    assert_eq!(sizes(&t), "Wooooo");
}

/// All that a program or a person can see of it.
fn seen(t: &mut Terminal, blocks: bool) -> String {
    let mut all = String::new();
    for more in ["", "\x1b[?6n", "x", "\x1b8\x1b[?6n", "y", "\x1b[?1049l\x1b[?6n", "z"] {
        t.advance(more.as_bytes());
        // Whether a row goes on says something only where it has letters and one comes after it.
        // One that had a tall block may end its line for longer than it has to.
        let end = t.grid().numbers().end;
        let lines: Vec<_> = t.grid().numbers().map(|n| (n, t.grid().line(n).unwrap())).map(|(n, l)| (l.size(), !blocks && l.wrapped && l.used() > 0 && n + 1 < end, l.cells().iter().map(|c| c.ch).collect::<String>())).collect();
        all += &format!("{lines:?} {:?} {:?}\n", cursor(t), String::from_utf8(t.take_replies()).unwrap());
    }
    all
}

/// Whatever a program does with sizes, the cursor stays where letters show, no line has a size
/// and blocks at once, and who takes over has the same.
#[test]
fn any_order_of_commands_keeps_what_holds_of_sizes_and_is_handed_over() {
    const PARTS: [&str; 52] = [
        "a", "word", "a long line that wraps", "中文", "e\u{301}", "\r\n", "\n", "\r", "\t", "\x08", "\x1b[2;3H", "\x1b[4;19H", "\x1b[9C", "\x1b[A", "\x1b[B", "\x1bM", "\x1b[31m", "\x1b[m", "\x1b[2;3r", "\x1b[r", "\x1b7", "\x1b8",
        "\x1b#3", "\x1b#4", "\x1b#5", "\x1b#6", "\x1b#6", "\x1b#8", "\x1b[J", "\x1b[1J", "\x1b[2J", "\x1b[K", "\x1b[L", "\x1b[M", "\x1b[S", "\x1b[T", "\x1b[2@", "\x1b[2P", "\x1b[3'}", "\x1b[4h", "\x1b[4l",
        "\x1b]66;s=2;ab\x07", "\x1b]66;w=2;c\x07", "\x1b[?1049h", "\x1b[?1049l", "\x1b[1;1;2;14;1;2;2;2$v", "\x1b[?69h\x1b[2;6s", "\x1b[?69l", "\x1b[?6h", "\x1b[?6l", "\x1b[2 P", "\x1b[1 P",
    ];
    let mut state = 88172645463325252u64;
    let mut pick = |most: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state as usize % most
    };
    for _ in 0..6000 {
        let (mut t, mut size, mut done) = (after(""), SIZE, String::new());
        for _ in 0..pick(40) {
            let part = PARTS[pick(PARTS.len())];
            t.advance(part.as_bytes());
            done.push_str(part);
            if pick(20) == 0 {
                size = Size { rows: 1 + pick(6), columns: 2 + pick(24) };
                t.resize(size, (8, 16));
                done.push_str(&format!(" {size:?} "));
            }
            let (point, grid) = (t.cursor(), t.grid());
            assert!(point.column < grid.row(point.row).size().columns(size.columns), "{done:?}");
            for row in (0..size.rows).map(|r| grid.row(r)).filter(|r| r.size() != LineSize::Ordinary) {
                assert!(!row.wrapped && (0..size.columns).all(|c| row.bit(c).is_none()), "{done:?}");
            }
        }
        let mut next = Terminal::new(size, 50);
        next.go_on(&t.again(50));
        let blocks = done.contains("s=2");
        assert_eq!(seen(&mut next, blocks), seen(&mut t, blocks), "{done:?} at {size:?}");
    }
}

#[test]
fn what_is_saved_is_as_large_at_any_width() {
    let t = after("\x1b#3Title\r\n\x1b#4Title\r\n\x1b#6abcdefghijklmnop\x1b[3;1H\x1b#5abcdefghijklmnop\x1b#6\r\n\x1b[Kend");
    let saved = t.written(50);
    for columns in [20, 60, 8] {
        let mut next = Terminal::new(Size { columns, ..SIZE }, 50);
        next.print_again(&saved);
        let lines: Vec<_> = next.grid().numbers().map(|n| next.grid().line(n).unwrap()).map(|l| (l.text(0..99), l.size())).filter(|l| !l.0.is_empty()).collect();
        if columns >= 20 {
            assert_eq!(lines[..3], [("Title".into(), LineSize::Upper), ("Title".into(), LineSize::Lower), ("abcdefghij".into(), LineSize::Wide)], "{columns}");
        } else {
            assert_eq!(lines[..2], [("Titl".into(), LineSize::Upper), ("e".into(), LineSize::Ordinary)]);
        }
        assert_eq!(lines.last().unwrap().0, "end");
    }
}
