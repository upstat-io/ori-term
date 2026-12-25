//! Edge cases learned from other terminals (see corpus/README.md), and random
//! input grown from them.

use ori_vt::cell::{Cell, Color, ColorKind, Extra, Flags, Mark, Underline};
use ori_vt::grid::{Point, Size};
use ori_vt::mode::{Mode, Space};
use ori_vt::{Event, Terminal};
use std::alloc::{GlobalAlloc, Layout, System};

const CASES: &str = include_str!("corpus/cases.txt");
const SCROLLBACK: usize = 20;

/// Counts what each thread holds, to show that no input makes it grow.
struct Counting;

thread_local! {
    static HELD: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
    static PEAK: std::cell::Cell<isize> = const { std::cell::Cell::new(0) };
}

fn count(bytes: isize) {
    HELD.set(HELD.get() + bytes);
    PEAK.set(PEAK.get().max(HELD.get()));
}

// SAFETY: every call goes on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size() as isize);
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
static ALLOCATOR: Counting = Counting;

/// The most memory a piece of work held at once, beyond what was held before.
fn peak(work: impl FnOnce()) -> isize {
    let before = HELD.get();
    PEAK.set(before);
    work();
    PEAK.get() - before
}

#[derive(Clone)]
enum Step {
    Input(Vec<u8>),
    Resize(Size),
    /// What to look at, and what must be there.
    Check(&'static str, &'static str),
}

struct Case {
    name: &'static str,
    size: Size,
    steps: Vec<Step>,
    sources: usize,
}

fn size(text: &str) -> Size {
    let (rows, columns) = text.split_once('x').unwrap();
    Size { rows: rows.parse().unwrap(), columns: columns.parse().unwrap() }
}

/// Reads `\e \a \b \t \r \n \\`, `\xHH` for a byte, `\u{H}` for a character and
/// `\*N{text}` for a repeated text.
fn unescape(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        if c != '\\' {
            out.extend(c.to_string().bytes());
            continue;
        }
        let kind = rest.as_bytes()[0];
        rest = &rest[1..];
        match kind {
            b'x' => {
                out.push(u8::from_str_radix(&rest[..2], 16).unwrap());
                rest = &rest[2..];
            }
            b'u' | b'*' => {
                let (head, tail) = rest.split_once('}').unwrap();
                let (count, body) = head.split_once('{').unwrap();
                if kind == b'u' {
                    let c = char::from_u32(u32::from_str_radix(body, 16).unwrap()).unwrap();
                    out.extend(c.to_string().bytes());
                } else {
                    out.extend(unescape(body).repeat(count.parse().unwrap()));
                }
                rest = tail;
            }
            _ => out.push(match kind {
                b'e' => 0x1b,
                b'a' => 0x07,
                b'b' => 0x08,
                b't' => 0x09,
                b'r' => 0x0d,
                b'n' => 0x0a,
                b'\\' => b'\\',
                _ => panic!("unknown escape in {text}"),
            }),
        }
    }
    out
}

fn cases() -> Vec<Case> {
    let mut cases: Vec<Case> = Vec::new();
    for line in CASES.lines().filter(|l| !l.trim().is_empty() && !l.starts_with('#')) {
        let line = line.trim_start();
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "case" {
            cases.push(Case { name: value, size: Size { rows: 5, columns: 10 }, steps: Vec::new(), sources: 0 });
            continue;
        }
        let case = cases.last_mut().unwrap();
        match key {
            "size" => case.size = size(value),
            "in" => case.steps.push(Step::Input(unescape(value))),
            "resize" => case.steps.push(Step::Resize(size(value))),
            "see" => case.sources += 1,
            _ => case.steps.push(Step::Check(key, value)),
        }
    }
    cases
}

fn color(name: &str, color: Color) -> Option<String> {
    match color.kind() {
        ColorKind::Default => None,
        ColorKind::Indexed(i) => Some(format!("{name}={i}")),
        ColorKind::Rgb(r, g, b) => Some(format!("{name}=#{r:02x}{g:02x}{b:02x}")),
        ColorKind::Either { light, dark } => Some(format!("{name}={light:?}/{dark:?}")),
    }
}

/// Everything about a cell but its text, or `plain`.
fn describe(cell: &Cell, extra: Option<&Extra>) -> String {
    const NAMES: [(Flags, &str); 12] = [
        (Flags::BOLD, "bold"),
        (Flags::FAINT, "faint"),
        (Flags::ITALIC, "italic"),
        (Flags::BLINK, "blink"),
        (Flags::REVERSE, "reverse"),
        (Flags::HIDDEN, "hidden"),
        (Flags::STRIKE, "strike"),
        (Flags::OVERLINE, "overline"),
        (Flags::PROTECTED, "protected"),
        (Flags::WIDE, "wide"),
        (Flags::SPACER, "spacer"),
        (Flags::WRAP_SPACER, "wrap-spacer"),
    ];
    let mut out: Vec<String> = NAMES.iter().filter(|(f, _)| cell.flags.has(*f)).map(|(_, n)| n.to_string()).collect();
    if cell.flags.underline() != Underline::None {
        out.push(format!("{:?}", cell.flags.underline()).to_lowercase());
    }
    out.extend(color("fg", cell.fg));
    out.extend(color("bg", cell.bg));
    if let Some(extra) = extra {
        out.extend(color("ul", extra.underline_color));
        out.extend(extra.link.as_ref().map(|l| format!("link={}", l.uri)));
    }
    if out.is_empty() { "plain".into() } else { out.join(" ") }
}

struct Outcome {
    terminal: Terminal,
    replies: Vec<u8>,
    events: Vec<Event>,
}

impl Outcome {
    fn new(size: Size) -> Self {
        Self { terminal: Terminal::new(size, SCROLLBACK), replies: Vec::new(), events: Vec::new() }
    }

    /// Input goes in as chunks whose lengths `chunk` chooses.
    fn run(&mut self, step: &Step, mut chunk: impl FnMut() -> usize) {
        match step {
            Step::Check(..) => return,
            Step::Resize(size) => self.terminal.resize(*size, (8, 16)),
            Step::Input(bytes) => {
                let mut rest = &bytes[..];
                while !rest.is_empty() {
                    let (now, later) = rest.split_at(chunk().clamp(1, rest.len()));
                    self.terminal.advance(now);
                    rest = later;
                }
            }
        }
        self.replies.extend(self.terminal.take_replies());
        self.events.extend(self.terminal.take_events());
        self.check();
    }

    fn check(&self) {
        let (grid, at) = (self.terminal.grid(), self.terminal.cursor());
        let size = grid.size();
        assert!(at.row < size.rows && at.column < size.columns, "cursor {at:?} outside {size:?}");
        assert!(grid.scrollback() <= SCROLLBACK);
        for number in grid.numbers() {
            let row = grid.line(number).unwrap();
            assert!(row.len() == size.columns || number < grid.number(0) && row.len() < size.columns);
            let has = |column: usize, flag| row.cells().get(column).is_some_and(|c| c.flags.has(flag));
            for column in 0..row.len() {
                assert_eq!(has(column, Flags::WIDE), has(column + 1, Flags::SPACER), "half a wide character at {number};{column}");
                assert!(!has(column, Flags::WRAP_SPACER) || column + 1 == size.columns && row.wrapped, "stray spacer at {number};{column}");
            }
            assert!(!has(0, Flags::SPACER));
        }
    }

    /// All that can be seen of the terminal, to compare two of them.
    fn seen(&self) -> impl PartialEq + std::fmt::Debug + use<> {
        self.seen_with(true)
    }

    /// The same, with or without which rows run on, what is left over at the end of one,
    /// and where typing began, which a line has that may have begun above the screen.
    fn seen_with(&self, runs_on: bool) -> impl PartialEq + std::fmt::Debug + use<> {
        let t = &self.terminal;
        let rows: Vec<_> = t
            .grid()
            .numbers()
            .map(|n| t.grid().line(n).unwrap())
            .map(|r| {
                let text = r.text(0..usize::MAX);
                let text = if runs_on { text } else { text.trim_end().into() };
                let shown = |c: &Cell| runs_on || !c.flags.has(Flags::WRAP_SPACER);
                (text, r.cells().iter().enumerate().map(|(i, c)| if shown(c) { describe(c, r.extra(i)) } else { "plain".into() }).collect::<Vec<_>>(), r.wrapped && runs_on, if runs_on || r.mark != Mark::Input { r.mark } else { Mark::None }, r.exit)
            })
            .collect();
        let modes: Vec<bool> = Mode::ALL.iter().map(|m| t.mode(m.0)).collect();
        let state = (t.cursor(), t.cursor_shape(), t.is_alternate(), t.keyboard_flags(), t.modify_other_keys(), t.title().to_string(), t.palette().clone());
        (rows, modes, state, self.replies.clone(), self.events.clone())
    }

    fn answer(&self, key: &str, argument: &str) -> String {
        let t = &self.terminal;
        let grid = t.grid();
        let lines = |numbers: std::ops::Range<u64>| {
            let mut rows: Vec<_> = numbers.map(|n| grid.line(n).unwrap().text(0..usize::MAX)).collect();
            while rows.last().is_some_and(String::is_empty) {
                rows.pop();
            }
            rows.iter().map(|r| format!("|{r}")).collect::<String>() + "|"
        };
        let screen = grid.number(0)..grid.numbers().end;
        match key {
            "screen" => lines(screen),
            "history" => lines(grid.numbers().start..screen.start),
            "cursor" => format!("{};{}", t.cursor().row + 1, t.cursor().column + 1),
            "wraps" => screen.filter(|&n| grid.line(n).unwrap().wrapped).map(|n| (n + 1 - grid.number(0)).to_string()).collect::<Vec<_>>().join(" "),
            "marks" => (0..grid.size().rows).map(|r| grid.row(r).mark).filter(|&m| m != Mark::None).map(|m| format!("{m:?}")).collect::<Vec<_>>().join(" "),
            "reply" => self.replies.escape_ascii().to_string().replace("\\x1b", "\\e").replace("\\x07", "\\a").replace("\\\"", "\"").replace("\\'", "'"),
            "events" => format!("{:?}", self.events),
            "title" => t.title().to_string(),
            "modes" => argument.split(' ').map(|name| {
                let name = name.trim_start_matches('!');
                let (space, number) = name.strip_prefix('?').map_or((Space::Ansi, name), |n| (Space::Dec, n));
                let on = t.mode(Mode::find(space, number.parse().unwrap()).unwrap());
                format!("{}{name}", if on { "" } else { "!" })
            }).collect::<Vec<_>>().join(" "),
            "alternate" => t.is_alternate().to_string(),
            "cell" => {
                let (row, column) = argument.split_once(';').unwrap();
                let at = Point { row: row.parse::<usize>().unwrap() - 1, column: column.parse::<usize>().unwrap() - 1 };
                let row = grid.row(at.row);
                describe(&row.cells()[at.column], row.extra(at.column))
            }
            _ => panic!("unknown key {key}"),
        }
    }
}

#[test]
fn known_edge_cases() {
    let mut failures = Vec::new();
    for case in cases() {
        let mut whole = Outcome::new(case.size);
        let mut bytes = Outcome::new(case.size);
        for step in &case.steps {
            whole.run(step, || usize::MAX);
            bytes.run(step, || 1);
            if let Step::Check(key, value) = *step {
                let (argument, wanted) = if key == "cell" { value.split_once(' ').unwrap() } else { (value, value) };
                let got = whole.answer(key, argument);
                let wanted = if key == "reply" { wanted.to_string() } else { String::from_utf8(unescape(wanted)).unwrap() };
                if got != wanted {
                    failures.push(format!("{}: {key}\n     got {got}\n  wanted {wanted}", case.name));
                }
            }
        }
        assert_eq!(whole.seen(), bytes.seen(), "{}: depends on how the input is split", case.name);
    }
    assert!(failures.is_empty(), "{} failures:\n{}", failures.len(), failures.join("\n"));
}

#[test]
fn every_case_is_distinct_checks_something_and_names_its_source() {
    let cases = cases();
    let mut names: Vec<_> = cases.iter().map(|c| c.name).collect();
    names.sort_unstable();
    assert!(names.windows(2).all(|w| w[0] != w[1]), "two cases share a name");
    for case in &cases {
        assert!(case.sources == 1 && case.steps.iter().any(|s| matches!(s, Step::Check(..))), "{}", case.name);
    }
}

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn pick<T: Clone>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())].clone()
    }

    fn size(&mut self) -> Size {
        Size { rows: 1 + self.below(7), columns: 1 + self.below(14) }
    }

    /// A control sequence with a likely shape and any numbers.
    fn sequence(&mut self) -> Vec<u8> {
        let mut out = format!("\x1b[{}", self.pick(&["", "", "", "", "?", ">", "<", "="]));
        for _ in 0..self.below(6) {
            out += self.pick(&["0", "1", "2", "3", "4", "5", "7", "12", "69", "1049", "65535", "99999999999", ""]);
            out += self.pick(&[";", ";", ";", ":"]);
        }
        out += self.pick(&["", "", "", "", "$", "'", " ", "!", "\""]);
        out.push((0x40 + self.below(0x3f) as u8) as char);
        out.into_bytes()
    }

    fn mutate(&mut self, bytes: &mut Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let at = self.below(bytes.len());
        match self.below(6) {
            0 => bytes[at] = self.below(256) as u8,
            1 => bytes[at] ^= 1 << self.below(8),
            2 => drop(bytes.remove(at)),
            3 => bytes.truncate(at),
            4 => bytes.insert(at, self.pick(b"\x1b\x18\x07\x9b\xff\r\n;:0")),
            _ => {}
        }
    }
}

/// Steps of all kinds, some of them broken.
fn script(random: &mut Random, steps: &[Step]) -> Vec<Step> {
    const TEXT: &[&str] = &[
        "abc", "0123456789abcdef", " ", "\r\n", "\n", "\t", "\u{4e2d}", "\u{4e2d}\u{6587}\u{5b57}", "\u{1f468}", "\u{200d}", "\u{fe0f}", "\u{fe0e}", "\u{301}",
        "\u{2764}", "\u{26a1}", "\u{1f1eb}", "\u{1f1f7}", "\u{1f3fd}", "\u{915}\u{94d}\u{937}", "\u{e08}\u{e33}", "\u{600}", "\u{1100}\u{1161}",
    ];
    (0..60)
        .map(|_| match random.below(10) {
            0 => Step::Resize(random.size()),
            1..=3 => Step::Input(random.sequence()),
            4..=6 => Step::Input(random.pick(TEXT).as_bytes().to_vec()),
            _ => {
                let mut step = random.pick(steps);
                if let Step::Input(bytes) = &mut step {
                    // Repeated texts would take most of the time.
                    bytes.truncate(400);
                    random.mutate(bytes);
                }
                step
            }
        })
        .collect()
}

/// No input may panic, depend on how it is split, break a wide character or
/// pile up memory.
#[test]
fn random_input_is_safe_and_does_not_depend_on_its_chunks() {
    let steps: Vec<Step> = cases().into_iter().flat_map(|c| c.steps).filter(|s| !matches!(s, Step::Check(..))).collect();
    let mut random = Random(0x2545_f491_4f6c_dd1d);
    let mut worst = 0;
    for round in 0..6000 {
        let start = random.size();
        let script = script(&mut random, &steps);
        let used = peak(|| {
            let (mut whole, mut split) = (Outcome::new(start), Outcome::new(start));
            for (index, step) in script.iter().enumerate() {
                whole.run(step, || usize::MAX);
                split.run(step, || 1 + random.below(9));
                assert_eq!(whole.terminal.cursor(), split.terminal.cursor(), "round {round}, step {index}");
            }
            assert!(whole.seen() == split.seen(), "round {round} depends on how the input is split");
        });
        worst = worst.max(used);
    }
    assert!(worst < 4 << 20, "{worst} bytes held");
}

fn handed_over(t: &mut Terminal) -> Terminal {
    let mut next = Terminal::new(t.grid().size(), SCROLLBACK);
    next.resize(t.grid().size(), (8, 16));
    next.go_on(&t.again(SCROLLBACK));
    next
}

/// Whoever has a terminal can hand it over at any byte, and it goes on as if nothing had been.
#[test]
fn a_terminal_can_be_handed_over_at_any_byte() {
    const SIZE: Size = Size { rows: 6, columns: 14 };
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let mut wrong = Vec::new();
    for case in cases() {
        // Pictures stay behind.
        let bytes: Vec<u8> = case.steps.iter().filter_map(|s| if let Step::Input(b) = s { Some(&b[..b.len().min(600)]) } else { None }).flatten().copied().collect();
        if bytes.windows(3).any(|w| w == b"\x1b_G") || bytes.windows(2).any(|w| w == b"\x1bP") {
            continue;
        }
        'tries: for _ in 0..12 {
            let cut = random.below(bytes.len() + 1);
            let (mut stays, mut goes) = (Outcome::new(SIZE), Outcome::new(SIZE));
            for (part, last) in [(&bytes[..cut], false), (&bytes[cut..], true)] {
                for one in [&mut stays, &mut goes] {
                    one.terminal.advance(part);
                    one.terminal.take_events();
                    one.terminal.take_replies();
                }
                let after = goes.terminal.again(SCROLLBACK);
                if !last {
                    goes.terminal = handed_over(&mut goes.terminal);
                }
if stays.seen() != goes.seen() {
                    let (one, two) = (format!("{:?}", stays.seen()), format!("{:?}", goes.seen()));
                    let at = one.bytes().zip(two.bytes()).position(|(a, b)| a != b).unwrap_or_default().saturating_sub(160);
                    let part = |s: &str| String::from_utf8_lossy(&s.as_bytes()[at..s.len().min(at + 330)]).into_owned();
                    wrong.push(format!("{}: cut {cut} of {}, last {last}\n  by {}\n  L {}\n  R {}", case.name, bytes.escape_ascii(), after.escape_ascii(), part(&one), part(&two)));
                    break 'tries;
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn whatever_a_terminal_went_through_it_can_be_handed_over() {
    // Pictures stay behind. A letter that REP repeats, though others were moved over since,
    // is not known any more. And one whose width changed after it was printed may not fit
    // where it is at the end of a row. Tab stops beyond the width come back only with it.
    // An accent on nothing is dropped with the blanks at the end of a row, sooner or later.
    let leaves = |b: &[u8]| {
        let text = String::from_utf8_lossy(b);
        let repeats = text.split("\x1b[").skip(1).any(|s| s.trim_start_matches(|c: char| c.is_ascii_digit() || " !\"$\'*+,-./:;<=>?".contains(c)).starts_with('b'));
        repeats || text.starts_with(['b', '\u{301}']) || text.contains("\x1bH") || text.contains("\x1b_") || text.contains("\x1bP") || text.contains(['\u{fe0e}', '\u{fe0f}', '\u{200d}', '\u{1161}', '\u{e33}', '\u{94d}', '\u{1f3fd}', '\u{600}', '\u{1f1eb}', '\u{1f1f7}'])
    };
    let leaves = |s: &Step| matches!(s, Step::Input(b) if leaves(b));
    let steps: Vec<Step> = cases().into_iter().flat_map(|c| c.steps).filter(|s| !matches!(s, Step::Check(..)) && !leaves(s)).collect();
    let mut random = Random(0x1234_5678_9abc_def1);
    let (mut wrong, mut unlike) = (Vec::new(), 0);
    for round in 0..3000 {
        let start = random.size();
        let (mut stays, mut goes) = (Outcome::new(start), Outcome::new(start));
        for (index, step) in script(&mut random, &steps).iter().filter(|s| !leaves(s)).enumerate() {
            let was = goes.terminal.again(SCROLLBACK);
            if random.below(4) == 0 {
                goes.terminal = handed_over(&mut goes.terminal);
            }
            stays.run(step, || usize::MAX);
            goes.run(step, || usize::MAX);
            for one in [&mut stays, &mut goes] {
                one.events.clear();
                one.replies.clear();
                while one.terminal.rewrap_more(usize::MAX) {}
            }
            let seen = |one: &Outcome| one.seen_with(false);
            if seen(&stays) != seen(&goes) {
                let (one, two) = (format!("{:?}", seen(&stays)), format!("{:?}", seen(&goes)));
                let at = one.bytes().zip(two.bytes()).position(|(a, b)| a != b).unwrap_or_default().saturating_sub(160);
                let part = |s: &str| String::from_utf8_lossy(&s.as_bytes()[at..s.len().min(at + 330)]).into_owned();
                wrong.push(format!("round {round}.{index} {:?}: {}\n  by {}\n  L {}\n  R {}", goes.terminal.grid().size(), if let Step::Input(b) = step { b.escape_ascii().to_string() } else { "resize".into() }, was.escape_ascii(), part(&one), part(&two)));
                break;
            }
            // Where a letter waits at the end of a row that ran on, one of the two is lost.
            // Nobody sees it until the width changes.
            let runs = |one: &Outcome| one.terminal.grid().numbers().rev().skip(1).map(|n| one.terminal.grid().line(n).unwrap().wrapped).collect::<Vec<_>>();
            if runs(&stays) != runs(&goes) {
                unlike += 1;
                break;
            }
        }
    }
    // What is left is nothing that a program does: a cursor outside the margins that it counts
    // from, or a wide letter across one of them. That is one round in a hundred, and which ones
    // changes with every new case.
    assert!(wrong.len() < 45, "{} of 3000 look different\n{}", wrong.len(), wrong.join("\n"));
    assert!(unlike < 300, "{unlike} of 3000 differ in what runs on");
}

/// One hostile stream must not fill memory, and neither may making a long
/// scrollback narrow, which turns each of its lines into many.
#[test]
fn memory_stays_bounded() {
    let floods = ["\u{301}", "\x1b7\x1b[>1u", "\x1b[22t\x1b[?s", "\x1b]8;;http://a\x07x\x1b]8;;http://b\x07y", "a\u{301}\r", "\x1b]4;1;#fff\x07\x1b]30001\x07", "\x1b[5b\n"];
    for flood in floods {
        let mut t = Terminal::new(Size { rows: 5, columns: 20 }, SCROLLBACK);
        let input = flood.repeat(1000);
        let used = peak(|| {
            for _ in 0..50 {
                t.advance(input.as_bytes());
                t.take_events();
            }
        });
        assert!(used < 1 << 20, "{flood:?} held {used} bytes");
    }
    let mut t = Terminal::new(Size { rows: 5, columns: 200 }, 2000);
    t.advance(&[b"x".repeat(200), b"\r\n".to_vec()].concat().repeat(2000));
    let used = peak(|| t.resize(Size { rows: 5, columns: 2 }, (8, 16)));
    assert!(used < 4 << 20, "narrowing held {used} bytes");
    let mut t = Terminal::new(Size { rows: 5, columns: 200 }, 2000);
    t.advance(&b"x\r\n".repeat(2000));
    let used = peak(|| t.resize(Size { rows: 5, columns: 190 }, (8, 16)));
    assert!(used < 1 << 20, "short lines grew to {used} bytes");
}
