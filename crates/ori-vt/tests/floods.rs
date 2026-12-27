//! Output without end or measure. All that a program prints may be hostile, and what is
//! only shown must neither fill the memory nor type anything.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_vt::Terminal;
use ori_vt::grid::Size;
use ori_vt::terminal::{Event, Wish};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Counts what each thread holds, as the tests run side by side.
struct Counting;

thread_local! {
    static HELD: Cell<isize> = const { Cell::new(0) };
    static MOST: Cell<isize> = const { Cell::new(0) };
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

fn count(by: isize) {
    let _ = HELD.try_with(|held| {
        held.set(held.get() + by);
        let _ = MOST.try_with(|most| most.set(most.get().max(held.get())));
    });
}

// SAFETY: every call goes on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
        let _ = ASKED.try_with(|asked| asked.set(asked.get() + layout.size()));
        // SAFETY: as the caller promised us.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        count(-(layout.size() as isize));
        // SAFETY: as the caller promised us.
        unsafe { System.dealloc(at, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

const SIZE: Size = Size { rows: 24, columns: 80 };

/// The most bytes held at any time while something ran, beyond what was held before.
fn most(run: impl FnOnce()) -> isize {
    let before = HELD.get();
    MOST.set(before);
    run();
    MOST.get() - before
}

#[test]
fn a_string_that_never_ends_is_kept_in_bounds_and_let_go() {
    let piece = vec![b'a'; 1 << 20];
    for begin in ["\x1b]0;", "\x1b]52;c;", "\x1b]1337;File=inline=1:", "\x1bP", "\x1bPq", "\x1b_G", "\x1b_", "\x1b^", "\x1bX"] {
        let mut t = Terminal::new(SIZE, 0);
        t.advance(b"warm");
        let before = HELD.get();
        let held = most(|| {
            t.advance(begin.as_bytes());
            (0..70).for_each(|_| t.advance(&piece));
        });
        // While it grows, the old place and the new one are both there.
        assert!(held < 130 << 20, "{begin:?} holds {} MB", held >> 20);
        t.advance(b"\x1b\\\x1b[2J\x1b[H\r\nafter");
        t.take_events();
        t.take_work();
        assert!(HELD.get() - before < 2 << 20, "{begin:?} leaves {} MB", (HELD.get() - before) >> 20);
        assert_eq!(t.grid().line(t.grid().number(1)).unwrap().text(0..5), "after", "{begin:?}");
    }
}

#[test]
fn names_of_any_length_are_cut_and_a_flood_of_them_waits_as_one() {
    let mut t = Terminal::new(SIZE, 0);
    let long = "n".repeat(1 << 20);
    for sequence in [format!("\x1b]0;{long}\x07"), format!("\x1b]2;{long}\x1b\\"), format!("\x1bk{long}\x1b\\")] {
        t.advance(sequence.as_bytes());
        assert!(t.title().len() <= 8192, "{} bytes of title", t.title().len());
    }
    t.take_events();
    let held = most(|| {
        for n in 0..200_000 {
            t.advance(format!("\x1b]0;{n}\x07\x07\x1b]7;file:///{n}\x07").as_bytes());
        }
    });
    assert!(held < 4 << 20, "{held} bytes wait");
    let events = t.take_events();
    assert!(events.len() <= 4096, "{} events wait", events.len());
    assert_eq!(t.title(), "199999");
    assert!(events.iter().any(|e| *e == Event::Title("199999".into())), "the last one is told");
}

/// Not only the data of an event counts, but every name that it carries.
#[test]
fn events_that_are_nothing_but_names_wait_within_the_same_bound() {
    let base = |text: String| STANDARD.encode(text);
    let names = |letter: char, most: usize| (0..most).map(|n| format!("{n:03}{}", letter.to_string().repeat(245))).collect::<Vec<_>>();
    let (plain, kinds) = (base("text/plain".into()), names('k', 64).join(" "));
    let written = format!("\x1b]5522;type=write\x07\x1b]5522;type=wdata:mime={plain};eA==\x07\x1b]5522;type=walias:mime={plain};{}\x07\x1b]5522;type=wdata\x07", base(names('n', 256).join(" ")));
    let word = |key: &str, times: usize| format!(":{key}={}", base("w".repeat(126))).repeat(times);
    let notice = format!("\x1b]99;i={}{}{}{}{}{};title\x07", "i".repeat(128), word("f", 1), word("t", 8), word("n", 8), word("N", 8), word("s", 1));
    for (sequence, times) in [(written, 1000), (format!("\x1b]5522;type=read;{}\x07", base(kinds)), 5000), (notice, 9000)] {
        let mut t = Terminal::new(SIZE, 0);
        let held = most(|| (0..times).for_each(|_| t.advance(sequence.as_bytes())));
        assert!(held < 20 << 20, "{:?} holds {} MB", &sequence[..20], held >> 20);
        assert!(t.take_events().len() > 100, "{:?} is told", &sequence[..20]);
    }
}

/// Each at a place of its own, so that all of them stay.
#[test]
fn a_picture_among_thousands_takes_no_more_than_the_first() {
    let mut t = Terminal::new(SIZE, 0);
    let mut show = |n: usize| {
        t.advance(format!("\x1b[{};{}H\x1bPq@\x1b\\", n / 80 + 1, n % 80 + 1).as_bytes());
        while let Some(work) = t.take_work() {
            let done = work.run();
            t.finish(done);
        }
    };
    let mut asked = |pictures: std::ops::Range<usize>| {
        let before = ASKED.get();
        pictures.for_each(&mut show);
        ASKED.get() - before
    };
    asked(0..20);
    let first = asked(20..30);
    // Beyond where the lists of them last grew.
    asked(30..1100);
    let late = asked(1100..1110);
    assert!(late < first + 4096, "ten more ask for {late} bytes, and for {first} at first");
    assert_eq!(t.graphics().visible(0..24).len(), 1110);
}

/// What a file can hold that is shown with `cat`: nothing of it may come back as something a
/// shell would run, which takes the end of a line, or as text of its choice.
#[test]
fn what_is_shown_never_types_a_line() {
    let bad = "\rrm -rf x\n";
    let hex: String = bad.bytes().map(|b| format!("{b:02x}")).collect();
    let base = "DXJtIC1yZiB4Cg==";
    let set = [
        format!("\x1b]0;{bad}\x07"), "\x1b]2;a\u{85}rm -rf x\u{85}\x07".into(), format!("\x1b]7;file:///{bad}\x07"), format!("\x1b]1337;SetUserVar=a={base}\x07"),
        format!("\x1b]52;c;{base}\x07"), format!("\x1b]4;1;{bad}\x07"), format!("\x1b]21;foreground={bad}\x07"), format!("\x1b]8;;{bad}\x07x\x1b]8;;\x07"),
    ];
    let ask = [
        "\x1b[21t".into(), "\x1b[20t".into(), "\x1b[c".into(), "\x1b[>c".into(), "\x1b[=c".into(), "\x1b[>q".into(), "\x1b[5n".into(), "\x1b[6n".into(), "\x1b[?6n".into(), "\x05".into(), "\x1b[x".into(),
        format!("\x1bP$q{bad}\x1b\\"), format!("\x1bP$qm{bad}\x1b\\"), format!("\x1bP+q{hex}\x1b\\"), format!("\x1bP+q{bad}\x1b\\"), format!("\x1b_Ga=q,i=1;{bad}\x1b\\"), format!("\x1b_Ga=q,i=1,t=f;{base}\x1b\\"),
        format!("\x1b]4;1;?;{bad}\x07"), format!("\x1b]10;?;{bad}\x07"), format!("\x1b]21;{bad}=?\x07"), format!("\x1b]1337;ReportVariable={base}\x07"), format!("\x1b]1337;ReportCellSize{bad}\x07"),
        format!("\x1b]99;i={bad}:p=?;\x1b\\"), format!("\x1b]99;i=a:p=alive;{bad}\x1b\\"), format!("\x1b]5522;type=read:id={bad};{base}\x1b\\"), format!("\x1b]52;c;?{bad}\x07"), format!("\x1b]52;{bad};?\x07"),
        format!("\x1b]22;?{bad}\x1b\\"), format!("\x1b]72;t=a:x={bad};{base}\x1b\\"), format!("\x1bP@kitty-echo|{base}\x1b\\"), format!("\x1bP@kitty-ssh|{base}\x1b\\"), format!("\x1bP@kitty-cmd{{\"{bad}\"}}\x1b\\"),
        format!("\x1bP@kitty-print|{base}\x1b\\"), format!("\x1bP@kitty-ask|{base}\x1b\\"), format!("\x1bP@kitty-edit|{base}\x1b\\"), format!("\x1bP{bad}\x1b\\"), format!("\x1b[?{bad}$p"), "\x1b[?2026$p".into(), "\x1b[?996n".into(), "\x1b[18t".into(),
        "\x1b[1$w".into(), "\x1b[2$w".into(), "\x1b[2;1$u".into(), "\x1b[2;2$u".into(), "\x1b[7+p\x1b[1$w".into(), format!("\x1bP$q>4{bad}m\x1b\\"), "\x1b[0x".into(),
        format!("\x1bP1$t1;1;1;@;@;@;0;2;@;{bad}\x1b\\\x1b[1$w"), format!("\x1bP1$t{bad}\x1b\\\x1b[1$w"), format!("\x1bP2$t9/{bad}/17\x1b\\\x1b[2$w"), format!("\x1bP2$p1;2;{bad}\x1b\\\x1b[2;2$u"),
    ];
    let mut t = Terminal::new(SIZE, 0);
    let mut heard = 0;
    for sequence in set.iter().chain(&ask) {
        t.advance(sequence.as_bytes());
        t.advance(b"\x1b[21t\x1b]1337;ReportVariable=YQ==\x07");
        let replies = t.take_replies();
        heard += replies.len();
        let shown = String::from_utf8_lossy(&replies);
        assert!(!replies.iter().any(|b| matches!(b, b'\r' | b'\n')) && !shown.contains('\u{85}'), "{sequence:?} types {shown:?}");
        assert!(!shown.contains("rm -rf"), "{sequence:?} types {shown:?}");
    }
    assert!(heard > 200, "it does answer");
}

#[test]
fn a_screen_of_any_width_is_made_narrow_and_wide_again() {
    let mut t = Terminal::new(Size { rows: 4, columns: 65_535 }, 1000);
    t.advance("wide \u{6f22} e\u{301} ".repeat(30_000).as_bytes());
    for columns in [2, 65_535, 3, 80] {
        t.resize(Size { rows: 4, columns }, (8, 16));
        while t.rewrap_more(10_000) {}
        assert_eq!(t.grid().size(), Size { rows: 4, columns });
        t.advance(b"\r\nmore");
    }
}

#[test]
fn a_program_that_asks_for_a_size_changes_nothing_by_itself() {
    let mut t = Terminal::new(SIZE, 0);
    t.advance(b"\x1b[8;65535;65535t\x1b[8;99999999999;99999999999t\x1b[4;65535;65535t\x1b[?40h\x1b[?3h\x1b[65535$|\x1b[65535*|\x1b[65535t");
    assert_eq!(t.grid().size(), SIZE);
    for event in t.take_events() {
        if let Event::Wish(Wish::Cells(size)) = event {
            assert!(size.rows <= 65_535 && size.columns <= 65_535, "{size:?}");
        }
    }
}

/// Everything that can be read of a terminal and its lines.
fn seen(t: &Terminal) -> (Vec<String>, ori_vt::grid::Point, std::ops::Range<u64>) {
    let grid = t.grid();
    let lines = grid.numbers().map(|n| format!("{:?} {:?}", grid.line(n).unwrap().cells(), (grid.mark(n), grid.goes_on(n), grid.typed(n)))).collect();
    (lines, t.cursor(), grid.numbers())
}

/// Many lines that come together are taken together, and nobody may tell that from what is there
/// afterwards.
#[test]
fn a_flood_leaves_what_the_same_lines_leave_one_by_one() {
    let short: String = (0..3000).map(|n| format!("{}\r\n", "y ".repeat(n % 7))).collect();
    let full: String = (0..900).map(|n| format!("{n:080}\r\n")).collect();
    let mixed: String = (0..3000)
        .map(|n| match n % 701 {
            300 => format!("{n:0200}\r\n"),
            400 => format!("\x1b[31m{n}\x1b[m\r\n"),
            500 => format!("{n} \u{4e00}e\u{301}\r\n"),
            600 => format!("{n}\n"),
            _ => format!("line {n}  \r\n"),
        })
        .collect();
    // The last letter, which can be asked for again, is above what stays on the screen.
    let empty = "word\r\n".repeat(2000) + "last\r\n" + &"\r\n".repeat(100);
    let before = [
        "", "\x1b[42m", "\x1b[1m", "\x1b[3;9r\x1b[9;1H", "\x1b[1;9r\x1b[9;1H", "\x1b[1;23r\x1b[24;1Hbelow\x1b[5;1H", "\x1b[2;24r\x1b[1;78Habove", "\x1b[23;24r", "\x1b[?1049h\x1b[2;20r", "\x1b[?69h\x1b[3;40s", "\x1b[20h", "\x1b[?1049h", "\x1b(0", "\x1b[4h", "\x1b[?7l", "\x1b]133;A\x07$ \x1b]133;C\x07",
        "\x1b[24;1Hlast\x1b[24;1H", "\x1b[24;1H\x1b]133;A\x07", "\x1b[24;80Hx", "\x1b[24;1H\x1b#6", "\x1b]8;;http://a\x07", "\x1bPq#0;2;0;0;0~~\x1b\\",
    ];
    // Each comes with every flood and limit in turn, as all together would take long.
    let mut afters = ["", "\x1b[3b", "\u{301}", "end\x1b[A\x1b[2Kup", "x\x1b[2b"].into_iter().cycle();
    for limit in [0, 10, 500, 100_000] {
        for (flood, begin) in [&short, &full, &mixed, &empty].into_iter().flat_map(|f| before.map(|b| (f, b))) {
            let after = afters.next().unwrap();
            let all = format!("{begin}{flood}{after}");
            let (mut whole, mut parts) = (Terminal::new(SIZE, limit), Terminal::new(SIZE, limit));
            whole.advance(all.as_bytes());
            all.as_bytes().chunks(20).for_each(|part| parts.advance(part));
            assert!(seen(&whole) == seen(&parts), "{limit} lines kept, {begin:?}, {:?}, {after:?}", &flood[..20]);
        }
    }
}
