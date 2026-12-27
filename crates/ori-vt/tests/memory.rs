//! What a terminal may hold, counted at the allocator. Alacritty takes about
//! 48 MB for the first case, and users call memory that stays after a clear a
//! leak.

use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct Counting;
static HELD: AtomicUsize = AtomicUsize::new(0);
/// Each piece costs the allocator some bytes more than were asked for.
static PIECES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        HELD.fetch_add(layout.size(), Ordering::Relaxed);
        PIECES.fetch_add(1, Ordering::Relaxed);
        // SAFETY: as the caller promised us.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        HELD.fetch_sub(layout.size(), Ordering::Relaxed);
        PIECES.fetch_sub(1, Ordering::Relaxed);
        // SAFETY: as the caller promised us.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const SIZE: Size = Size { rows: 50, columns: 200 };
const LINES: usize = 10_000;

/// Kilobytes held after each of some rounds of output.
fn fill(terminal: &mut Terminal, rounds: usize, line: impl Fn(usize) -> String) -> Vec<usize> {
    let round = |_| {
        (0..LINES + SIZE.rows).for_each(|i| terminal.advance(line(i).as_bytes()));
        HELD.load(Ordering::Relaxed) / 1000
    };
    (0..rounds).map(round).collect()
}

/// One test, since the count is of the whole process.
#[test]
fn scrollback_stays_within_its_budget_and_goes_when_cleared() {
    let text: String = ('!'..='~').cycle().take(200).collect();
    type Line<'a> = &'a dyn Fn(usize) -> String;
    let link = |i: usize, c: usize| format!("\x1b]8;;http://{i}.{c}/{}\x1b\\#", "x".repeat(2000));
    let cases: [(&str, usize, Line); 5] = [
        ("a long link for each cell", 100_000, &|i| (0..20).map(|c| link(i, c)).chain(["\x1b]8;;\x1b\\\r\n".into()]).collect()),
        ("a pile of accents on each cell", 100_000, &|_| format!("{}\r\n", format!("e{}", "\u{301}".repeat(63)).repeat(20))),
        ("full lines of plain text", 4_000, &|_| format!("{text}\r\n")),
        ("a coloured listing", 6_000, &|i| format!("\x1b[32m-rw-r--r--\x1b[0m {i} \x1b[1;34mname\x1b[0m {}\r\n", &text[..100])),
        ("a colour for each cell", 48_000, &|i| (0..200).map(|c| format!("\x1b[38;2;{};{c};9m#", i % 256)).chain(["\r\n".into()]).collect()),
    ];
    for (name, budget, line) in cases {
        let mut terminal = Terminal::new(SIZE, LINES);
        let empty = HELD.load(Ordering::Relaxed) / 1000;
        let held = fill(&mut terminal, 3, line);
        println!("{name}: {held:?} kB over {empty} kB");
        assert!(held.iter().all(|h| h - empty < budget), "{name}: {held:?} kB");
        // Full once, it stays as it is.
        assert!(held[2] <= held[1] + 50, "{name} grows: {held:?} kB");
        terminal.advance(b"\x1b[H\x1b[2J\x1b[3J");
        let left = HELD.load(Ordering::Relaxed) / 1000;
        assert!(left <= empty + 200, "{name} leaves {left} kB of {empty}");
    }
    lines_cost_what_is_in_them();
    pages_cost_what_is_on_them();
}

/// What one line of a full scrollback costs beside its place in it, in bytes and in pieces of
/// memory, for lines as programs print them.
fn lines_cost_what_is_in_them() {
    let link = |i: usize, name: &str| format!("\x1b]8;;file://host/home/me/project/{name}{i}.txt\x1b\\{name}{i}.txt\x1b]8;;\x1b\\");
    type Line<'a> = &'a dyn Fn(usize) -> String;
    let cases: [(&str, usize, usize, Line); 6] = [
        ("letters", 80, 1, &|i| format!("{i:06} {}\r\n", "letters ".repeat(8))),
        ("a link", 260, 5, &|i| format!("{}\r\n", link(i, "name"))),
        ("five links", 1_200, 13, &|i| (0..5).map(|n| link(i * 5 + n, "name") + "  ").chain(["\r\n".into()]).collect()),
        ("one emoji", 160, 4, &|i| format!("\u{1f44d}\u{1f3fd} {i:06} done\r\n")),
        ("nine letters of several characters", 1_130, 12, &|_| format!("{}\r\n", "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{1f44d}\u{1f3fd} e\u{301} ".repeat(3))),
        ("the same emoji nine times", 690, 4, &|_| format!("{}\r\n", "\u{1f44d}\u{1f3fd}".repeat(9))),
    ];
    let now = || [&HELD, &PIECES].map(|count| count.load(Ordering::Relaxed));
    for (name, bytes, pieces, line) in cases {
        let mut terminal = Terminal::new(SIZE, LINES);
        let print = |terminal: &mut Terminal, lines: std::ops::Range<usize>| lines.for_each(|i| terminal.advance(line(i).as_bytes()));
        // The places of all lines are there after this, and lines of nothing in them.
        (0..2 * LINES).for_each(|_| terminal.advance(b"\r\n"));
        let empty = now();
        print(&mut terminal, 0..2 * LINES);
        let full = now();
        let each = [0, 1].map(|n| full[n].saturating_sub(empty[n]) as f64 / LINES as f64);
        println!("{name}: {:.0} bytes in {:.1} pieces a line", each[0], each[1]);
        // The rows on the screen hold a little too.
        assert!(each[0] <= bytes as f64 && each[1] < pieces as f64 + 0.5,"{name}: {:.0} bytes in {:.1} pieces a line", each[0], each[1]);
    }
}

/// Each of the five beside the first is a screen at most. One of plain text is 16 bytes a cell,
/// so all are 0.8 MB at this size. The worst a program can do is a long link in each cell.
fn pages_cost_what_is_on_them() {
    type Cell<'a> = &'a dyn Fn(usize) -> String;
    let mut terminal = Terminal::new(SIZE, LINES);
    // A cell at a time, so that the text itself is not counted.
    let on_each = |terminal: &mut Terminal, cells: usize, cell: Cell| {
        for page in 2..=6 {
            terminal.advance(format!("\x1b[{page} P\x1b[H").as_bytes());
            (0..cells).for_each(|i| terminal.advance(cell(i).as_bytes()));
        }
        terminal.advance(b"\x1b[1 P");
        HELD.load(Ordering::Relaxed) / 1000
    };
    let empty = HELD.load(Ordering::Relaxed) / 1000;
    let visited = on_each(&mut terminal, 0, &|_| String::new());
    assert!(visited <= empty + 1, "{visited} kB of {empty}");
    let link = |i: usize| format!("\x1b]8;;http://{i}/{}\x1b\\#", "x".repeat(2000));
    let cases: [(&str, usize, Cell); 2] = [("plain text", 900, &|_| "x".into()), ("a long link for each cell", 110_000, &link)];
    for (name, budget, cell) in cases {
        let full = on_each(&mut terminal, SIZE.rows * SIZE.columns, cell);
        println!("pages with {name}: {full} kB over {empty} kB");
        assert!(full - empty < budget, "{name}: {full} kB");
    }
    terminal.advance(b"\x1bc");
    let left = HELD.load(Ordering::Relaxed) / 1000;
    assert!(left <= empty + 200, "a reset leaves {left} kB of {empty}");
}
