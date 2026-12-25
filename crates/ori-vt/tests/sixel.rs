//! Sixel pictures, from bytes to what a renderer is given.

use ori_vt::Terminal;
use ori_vt::graphics::{MOST_HELD, MOST_SIDE};
use ori_vt::grid::Size;

const CELL: (u16, u16) = (10, 20);
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const CLEAR: [u8; 4] = [0; 4];

fn sized(rows: usize, columns: usize, scrollback: usize) -> Terminal {
    let mut t = Terminal::new(Size { rows, columns }, scrollback);
    t.resize(Size { rows, columns }, CELL);
    t
}

fn term() -> Terminal {
    sized(10, 20, 50)
}

fn answer(t: &mut Terminal, bytes: &str) -> String {
    t.advance(bytes.as_bytes());
    String::from_utf8(t.take_replies()).unwrap()
}

/// A red picture of this size, whose background is left alone or not.
fn red(width: u32, height: u32, clear: bool) -> String {
    let band = |rows: u32| format!("#1!{width}{}", (b'?' + ((1u32 << rows) - 1) as u8) as char);
    let mut bands = vec![band(6); height as usize / 6];
    if !height.is_multiple_of(6) {
        bands.push(band(height % 6));
    }
    format!("\x1bP0;{};0q\"1;1;{width};{height}#1;2;100;0;0{}\x1b\\", clear as u8, bands.join("-"))
}

struct Seen {
    row: i64,
    column: usize,
    size: (u32, u32),
    /// The rows and columns of the screen it is seen in.
    rows: std::ops::Range<i64>,
    columns: std::ops::Range<usize>,
    pixels: Vec<[u8; 4]>,
}

fn seen(t: &Terminal) -> Vec<Seen> {
    let first = t.grid().number(0);
    let rows = first..first + t.grid().size().rows as u64;
    let first = first as i64;
    let each = t.graphics().visible(rows).into_iter().map(|(p, i)| Seen {
        row: p.top() - first,
        column: p.column,
        size: (i.width, i.height),
        rows: p.shown().start - first..p.shown().end - first,
        columns: p.across(),
        pixels: i.frame().pixels.as_chunks::<4>().0.to_vec(),
    });
    each.collect()
}

fn only(t: &Terminal) -> Seen {
    let mut all = seen(t);
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn drawn(data: &str) -> Seen {
    let mut t = term();
    t.advance(format!("\x1bP9;1q{data}\x1b\\").as_bytes());
    only(&t)
}

fn cursor(t: &Terminal) -> (usize, usize) {
    (t.cursor().row, t.cursor().column)
}

#[test]
fn columns_repeats_and_bands_land_where_they_belong() {
    let p = drawn("#1;2;100;0;0#2;2;0;0;100#1!2~$#2??@-#1A");
    assert_eq!(p.size, (3, 8));
    let at = |x: usize, y: usize| p.pixels[y * 3 + x];
    assert_eq!([at(0, 0), at(1, 5), at(2, 0), at(2, 1)], [RED, RED, BLUE, CLEAR]);
    assert_eq!([at(0, 6), at(0, 7), at(1, 7)], [CLEAR, RED, CLEAR]);
}

#[test]
fn colours_are_read_in_both_systems_and_left_out_numbers_are_zero() {
    let color = |command: &str| drawn(&format!("{command}~")).pixels[0];
    assert_eq!(color("#5;2;50;100;0"), [128, 255, 0, 255]);
    assert_eq!(color("#5;2;;;100"), BLUE);
    // One that cannot be is ignored, and so is the choice of its register.
    for no in ["#5;2;101;0;0", "#5;2;0;0;999", "#5;1;361;50;50", "#5;1;0;101;0", "#5;1;0;0;101", "#5;3;1;1;1", "#5;0;1;1;1"] {
        assert_eq!(color(&format!("#1;2;100;0;0{no}")), RED, "{no}");
        assert_eq!(drawn(&format!("#5;2;0;0;100#1;2;100;0;0~{no}~#5~")).pixels[..3], [RED, RED, BLUE], "{no}");
    }
    // Blue comes first in DEC's circle, then red, then green.
    assert_eq!([color("#5;1;0;50;100"), color("#5;1;120;50;100"), color("#5;1;240;50;100")], [BLUE, RED, [0, 255, 0, 255]]);
    assert_eq!(color("#5;1;77;100;100"), [255; 4]);
    assert_eq!(color("#5;1;77;50;0"), [128, 128, 128, 255]);
}

#[test]
fn the_shape_and_size_are_announced_first_or_not_at_all() {
    let size = |data: &str| drawn(data).size;
    assert_eq!(size("\"2;1;5;9@"), (5, 18));
    assert_eq!(size("#1;2;100;0;0\"2;1;5;9@"), (5, 18));
    for before in ["@", "?", "!3?", "$", "-"] {
        assert_eq!(size(&format!("{before}\"2;1;5;9$@")), size(&format!("{before}$@")), "{before}");
    }
}

#[test]
fn the_size_of_the_grid_says_nothing_and_a_bell_rings() {
    let mut t = term();
    t.advance(b"\x1bP9;1;99q#1;2;100;0;0~\x07\x05\x01~\x1b\\");
    assert_eq!(only(&t).pixels[..2], [RED; 2]);
    assert_eq!(t.take_events().iter().filter(|e| **e == ori_vt::Event::Bell(None)).count(), 1);
    assert!(t.take_replies().is_empty());
}

#[test]
fn a_colour_set_anew_leaves_what_is_drawn_and_any_register_is_in_the_table() {
    let p = drawn("#1;2;100;0;0~-#1;2;0;0;100~");
    assert_eq!([p.pixels[0], p.pixels[6]], [RED, BLUE]);
    for register in ["255", "4095", "4096", "99999999999"] {
        assert_eq!(drawn(&format!("#{register};2;100;0;0~#0~#{register}~")).pixels[2], RED);
    }
}

#[test]
fn pictures_share_their_colours_only_where_asked() {
    let last = |setup: &str, more: &str| {
        let mut t = term();
        t.advance(format!("{setup}\x1bP9;1q#1;2;100;0;0~\x1b\\{more}\x1b[5;1H\x1bP9;1q#1~\x1b\\").as_bytes());
        seen(&t).into_iter().find(|p| p.row == 4).unwrap().pixels[0]
    };
    let usual = last("", "");
    assert_ne!(usual, RED);
    assert_eq!(last("\x1b[?1070l", ""), RED);
    // One that was given up leaves what it had set.
    assert_eq!(last("\x1b[?1070l", "\x1bP9;1q#1;2;0;0;100~\x18"), BLUE);
    for forget in ["\x1b[?1070h", "\x1bc\x1b[?1070l"] {
        assert_eq!(last("\x1b[?1070l", forget), usual, "{forget:?}");
    }
}

#[test]
fn it_may_come_split_anywhere_and_with_line_breaks() {
    let whole = drawn("\"1;1;12;6#1;2;100;0;0!12~");
    let mut t = term();
    for b in "\x1bP9;1q\"1;1;1\r\n2;6#1;2;100;0;0!1\n2~\x1b\\".bytes() {
        t.advance(&[b]);
    }
    let split = only(&t);
    assert_eq!((split.size, split.pixels), (whole.size, whole.pixels));
}

#[test]
fn the_cursor_ends_in_the_row_of_the_last_pixel() {
    for (height, row) in [(1, 2), (20, 2), (21, 3), (40, 3), (41, 4)] {
        let mut t = term();
        t.advance(format!("\x1b[3;5H{}", red(30, height, true)).as_bytes());
        assert_eq!(cursor(&t), (row, 4), "{height}");
        assert_eq!((only(&t).row, only(&t).column), (2, 4));
    }
    // A line feed of the picture at its end, or rows of nothing, are no part of it.
    for end in ["-", "-!30?", "--"] {
        let mut t = term();
        t.advance(format!("\x1bP9;1q\"1;1;30;18!30~-!30~-!30~{end}\x1b\\").as_bytes());
        assert_eq!((cursor(&t), only(&t).size), ((0, 0), (30, 18)), "{end}");
    }
}

#[test]
fn only_as_much_scrolls_as_the_picture_needs() {
    for (scrollback, alternate) in [(50, false), (0, false), (50, true)] {
        let mut t = sized(4, 20, scrollback);
        t.advance(if alternate { b"\x1b[?1049h" } else { b"" });
        t.advance(format!("one\x1b[4;1H{}", red(10, 20, false)).as_bytes());
        assert_eq!((only(&t).row, cursor(&t)), (3, (3, 0)));
        assert_eq!(t.grid().row(0).cells()[0].ch, 'o');
        t.advance(format!("\x1b[2J\x1b[4;1H{}", red(10, 50, false)).as_bytes());
        let p = only(&t);
        assert_eq!((p.row, p.rows, cursor(&t)), (1, 1..4, (3, 0)), "{scrollback} {alternate}");
    }
}

#[test]
fn it_can_leave_the_cursor_at_its_right() {
    let mut t = term();
    t.advance(format!("\x1b[?8452h\x1b[3;5H{}", red(25, 30, true)).as_bytes());
    assert_eq!(cursor(&t), (3, 7));
    t.advance(format!("\x1b[1;15H{}", red(100, 20, true)).as_bytes());
    assert_eq!(cursor(&t), (0, 19));
}

#[test]
fn without_scrolling_it_starts_at_the_top_and_ends_with_the_screen() {
    let mut t = term();
    t.advance(format!("text\x1b[10;7H\x1b[?80h{}", red(30, 500, true)).as_bytes());
    let p = only(&t);
    assert_eq!((p.row, p.column, p.size), (0, 0, (30, 200)));
    assert_eq!((cursor(&t), t.grid().numbers()), ((9, 6), 0..10));
}

#[test]
fn what_is_not_drawn_shows_what_was_there_only_if_asked_for() {
    for (parameters, stays) in [(";1", true), ("0;1", true), ("0;1;0", true), ("", false), ("0;0", false), ("0;2", false)] {
        let mut t = term();
        t.advance(format!("abcdef\r{}\x1b[H\x1bP{parameters}q\"1;1;20;20#1~\x1b\\", red(40, 20, true)).as_bytes());
        let text: String = t.grid().row(0).cells()[..6].iter().map(|c| c.ch).collect();
        assert_eq!(text, if stays { "abcdef" } else { "  cdef" }, "{parameters}");
        let below = seen(&t).into_iter().find(|p| p.size == (40, 20)).unwrap();
        assert_eq!(below.columns, if stays { 0..4 } else { 2..4 }, "{parameters}");
    }
}

#[test]
fn text_and_erasing_take_the_place_of_the_cells_they_touch() {
    let mut t = term();
    t.advance(format!("{}\x1b[2;2Hxy", red(50, 80, true)).as_bytes());
    let mut parts: Vec<_> = seen(&t).into_iter().map(|p| (p.rows, p.columns)).collect();
    parts.sort_by_key(|(rows, columns)| (rows.start, columns.start));
    assert_eq!(parts, [(0..1, 0..5), (1..2, 0..1), (1..2, 3..5), (2..4, 0..5)]);
    // An erased rest of the screen that begins below it leaves it alone.
    let mut t = term();
    t.advance(format!("{}\r\n\x1b[J\x1b[K", red(50, 40, true)).as_bytes());
    assert_eq!((only(&t).rows, only(&t).columns), (0..2, 0..5));
    t.advance(b"\x1b[2;1H\x1b[J");
    assert_eq!(only(&t).rows, 0..1);
    t.advance(b"\x1b[2J");
    assert!(seen(&t).is_empty() && t.graphics().is_empty());
}

#[test]
fn a_film_at_one_place_keeps_one_picture() {
    let holed = "\x1bP9;1q\"1;1;40;40#1;2;100;0;0!30~-!30~-!30~\x1b\\";
    for frame in [red(40, 40, false), red(40, 40, true), holed.to_string()] {
        let mut t = term();
        for _ in 0..300 {
            t.advance(format!("\x1b[H{frame}").as_bytes());
        }
        assert_eq!(t.graphics().tops().len(), 1);
    }
    // One that peeps out from under a smaller one stays, and the later is on top.
    let mut t = term();
    t.advance(format!("{}\x1b[H{}", red(40, 40, true), red(20, 20, true)).as_bytes());
    assert_eq!(seen(&t).iter().map(|p| p.size).collect::<Vec<_>>(), [(40, 40), (20, 20)]);
}

#[test]
fn what_an_earlier_picture_held_never_shows_through_a_later_one() {
    let mut t = term();
    let full = red(40, 24, false);
    t.advance(format!("\x1b[H{full}\x1b[H{full}").as_bytes());
    // It takes the memory of the first, and draws in its second band only.
    t.advance(b"\x1b[4;1H\x1bP9;1q\"1;1;40;24-#1;2;0;0;100!30~\x1b\\");
    let all = seen(&t);
    assert_eq!(all.len(), 2);
    let below = all.iter().find(|s| s.row == 3).unwrap();
    for (n, pixel) in below.pixels.iter().enumerate() {
        let drawn = (6..12).contains(&(n / 40)) && n % 40 < 30;
        assert_eq!(*pixel, if drawn { BLUE } else { CLEAR }, "{n}");
    }
}

#[test]
fn a_line_that_is_too_long_ends_at_the_largest_width() {
    let picture = drawn(&format!("#1;2;100;0;0!{}~~", MOST_SIDE + 5));
    assert_eq!(picture.size, (MOST_SIDE, 6));
    assert!(picture.pixels.iter().all(|p| *p == RED));
}

#[test]
fn layers_with_holes_become_one_picture_of_all_of_them() {
    let layer = |color: &str, data: &str| format!("\x1b[H\x1bP9;1q\"1;1;2;6#1;2;{color}{data}\x1b\\");
    let mut t = term();
    t.advance((layer("100;0;0", "~?") + &layer("0;0;100", "?@")).as_bytes());
    let p = only(&t);
    assert_eq!([p.pixels[0], p.pixels[1], p.pixels[3]], [RED, BLUE, CLEAR]);
}

#[test]
fn a_region_that_scrolls_moves_only_what_is_in_it() {
    let mut t = term();
    t.advance(format!("{}\x1b[6;1H{}", red(10, 40, true), red(10, 80, true)).as_bytes());
    // Rows 4 to 7, of which the lower two hold half of the second picture.
    t.advance(b"\x1b[4;7r\x1b[7;1H\n");
    let mut parts: Vec<_> = seen(&t).into_iter().map(|p| (p.size.1, p.row, p.rows)).collect();
    parts.sort_by_key(|p| (p.0, p.1));
    assert_eq!(parts, [(40, 0, 0..2), (80, 4, 4..6), (80, 5, 7..9)]);
}

#[test]
fn it_goes_with_its_text_and_grows_with_its_cells() {
    let mut t = term();
    t.advance(format!("{}\r\nbelow", red(30, 40, true)).as_bytes());
    t.resize(Size { rows: 5, columns: 10 }, (20, 40));
    let first = t.grid().number(0) as i64;
    let row = (0..5).find(|&r| t.grid().row(r).cells()[0].ch == 'b').unwrap() as i64;
    let all = t.graphics().visible(t.grid().numbers());
    let (p, _) = all[0];
    assert_eq!((p.shown().end - first, p.across()), (row, 0..3));
    let area = p.area((20, 40));
    assert_eq!((area.width, area.height), (60, 80));
}

#[test]
fn numbers_beyond_all_bounds_harm_nothing() {
    let most = u32::MAX;
    for data in [
        format!("\"1;1;{most};{most}~"),
        format!("!{most}~!{most}~"),
        format!("\"{most};1;5;5!{most}~"),
        format!("\"0;0;0;0{}~", "-".repeat(100_000)),
        format!("#{most};{most};{most};{most};{most};{most}~"),
        format!("!2147483647~-{}", "!2147483647~-".repeat(3000)),
        ";;;;;;;;;;;;~\"~#~!~".into(),
        String::new(),
    ] {
        let mut t = term();
        t.advance(format!("\x1bP9;1q{data}\x1b\\after").as_bytes());
        for p in seen(&t) {
            assert!(p.size.0 <= MOST_SIDE && p.size.1 <= MOST_SIDE && p.pixels.len() * 4 <= MOST_HELD);
            assert_eq!(p.pixels.len(), p.size.0 as usize * p.size.1 as usize);
        }
        let row = t.grid().row(t.cursor().row);
        assert!(row.cells().iter().any(|c| c.ch == 'r'));
    }
}

#[test]
fn one_that_is_broken_off_is_not_shown_and_the_next_is() {
    let mut t = term();
    for end in ["\x18ok", "\x1aok", "\x1b[mok"] {
        t.advance(format!("\x1b[H\x1b[K\x1bP9;1q#1!50~{end}").as_bytes());
        assert!(t.graphics().is_empty(), "{end:?}");
        assert_eq!(t.grid().row(0).text(0..20), "ok", "{end:?}");
    }
    t.advance(b"\x1b[H");
    t.advance(red(10, 10, true).as_bytes());
    assert_eq!(only(&t).size, (10, 10));
}

#[test]
fn screens_of_any_size_take_any_picture() {
    for (rows, columns) in [(1, 2), (1, 20), (2, 2), (10, 20)] {
        for scrollback in [0, 5] {
            let mut t = sized(rows, columns, scrollback);
            for size in [(500, 500), (1, 1), (9, 21)] {
                t.advance(red(size.0, size.1, false).as_bytes());
                t.advance(&red(size.0, size.1, true).as_bytes()[..20]);
                t.resize(Size { rows: rows + 1, columns: columns + 3 }, (7, 13));
                t.advance(red(size.0, size.1, true).as_bytes());
                t.advance(b"\n\n\n\x1b[3J\x1b[1;1Hx\x1bM\x1bM");
                t.resize(Size { rows, columns }, CELL);
            }
        }
    }
}

#[test]
fn programs_are_told_what_they_can_send() {
    let mut t = term();
    assert!(answer(&mut t, "\x1b[c").contains(";4;"));
    for action in 1..=4 {
        assert_eq!(answer(&mut t, &format!("\x1b[?1;{action};256S")), "\x1b[?1;0;4096S");
    }
    // What cannot be had is refused, and nothing changes.
    assert_eq!(answer(&mut t, "\x1b[?1;3;4096S\x1b[?1;3;4097S\x1b[?1;3;0S\x1b[?1;1S"), "\x1b[?1;0;4096S\x1b[?1;3S\x1b[?1;3S\x1b[?1;0;4096S");
    assert_eq!(answer(&mut t, "\x1b[?2;1;0S"), "\x1b[?2;0;200;200S");
    assert_eq!(answer(&mut t, "\x1b[?2;3;65535;65535S\x1b[?2;1S"), "\x1b[?2;3S\x1b[?2;0;200;200S");
    assert_eq!(answer(&mut t, "\x1b[?2;2S"), "\x1b[?2;0;200;200S");
    let most = answer(&mut t, "\x1b[?2;4;0S");
    let side: usize = most.trim_end_matches('S').rsplit(';').next().unwrap().parse().unwrap();
    assert!(side * side * 4 < MOST_HELD && side > 5000);
    assert_eq!(answer(&mut t, "\x1b[?3;1;0S\x1b[?1;9;0S"), "\x1b[?3;1S\x1b[?1;2S");
    assert_eq!(answer(&mut t, "\x1b[?80$p\x1b[?8452$p"), "\x1b[?80;2$y\x1b[?8452;2$y");
}

#[test]
fn a_few_bytes_that_ask_for_much_are_done_in_turns() {
    let data = format!("\x1b[H\x1bP9;1q\"1;1;5000;600#1;2;100;0;0{}\x1b\\", "!5000~-".repeat(100));
    let mut t = sized(40, 20, 0);
    let (mut rest, mut turns) = (data.as_bytes(), 0);
    while !rest.is_empty() {
        let taken = t.advance_some(rest);
        assert!(taken > 0 && taken <= rest.len());
        (rest, turns) = (&rest[taken..], turns + 1);
        if let Some(work) = t.take_work() {
            t.finish(work.run());
        }
    }
    assert!((6..20).contains(&turns), "{turns}");
    let mut whole = sized(40, 20, 0);
    whole.advance(data.as_bytes());
    assert_eq!((only(&t).pixels, cursor(&t)), (only(&whole).pixels, cursor(&whole)));
}

#[test]
fn a_large_picture_keeps_what_is_drawn_and_not_what_was_promised() {
    let mut t = sized(310, 20, 0);
    t.advance(b"\x1bP9;1q\"1;1;6000;6000#1!6000~\x1b\\");
    let p = only(&t);
    assert_eq!((p.size, p.pixels.len()), ((6000, 6), 6000 * 6));
    // It takes its room all the same.
    assert_eq!(cursor(&t), (299, 0));
}
