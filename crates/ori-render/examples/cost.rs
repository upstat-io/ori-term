//! What drawing costs, in numbers that a busy machine does not change: instructions,
//! allocations and bytes held. `cost [rows columns] [gpu]`, best with
//! `--release`. Each picture ends with a number made from its pixels, so that two versions
//! that should draw the same can be compared line by line. `cost.txt` has the last record.

use ori_render::folds::Folds;
use ori_render::gpu::{Gpu, Renderer};
use ori_render::quad::{Quad, Rect};
use ori_render::screen::{Cursor, CursorLook, Mark, Screen, View};
use ori_render::text::{Cells, Text, TextOptions};
use ori_render::ori_font::Apart;
use ori_render::{software, wgpu};
use ori_vt::Terminal;
use ori_vt::grid::Size;
use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;

static CALLS: AtomicUsize = AtomicUsize::new(0);
static HELD: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, block: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        HELD.fetch_add(block.size(), Relaxed);
        // SAFETY: as the caller promised us.
        unsafe { System.alloc(block) }
    }

    unsafe fn dealloc(&self, at: *mut u8, block: Layout) {
        HELD.fetch_sub(block.size(), Relaxed);
        // SAFETY: as the caller promised us.
        unsafe { System.dealloc(at, block) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// Counts the instructions of this thread outside the kernel. Without the right to, or on
/// another system, it stays at 0.
struct Counter(Option<std::fs::File>);

impl Counter {
    #[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
    fn new() -> Self {
        use std::os::fd::FromRawFd;
        unsafe extern "C" {
            fn syscall(number: std::ffi::c_long, ...) -> std::ffi::c_long;
        }
        const OPEN: std::ffi::c_long = if cfg!(target_arch = "x86_64") { 298 } else { 241 };
        // The size of the struct, 1 for instructions, and neither kernel nor hypervisor.
        let mut asked = [0u64; 16];
        (asked[0], asked[1], asked[5]) = (128 << 32, 1, 1 << 5 | 1 << 6);
        let (own, any, none) = (0i32, -1i32, 0u64);
        // SAFETY: `asked` is as long as it says, and what comes back is a file of ours.
        let file = unsafe { syscall(OPEN, asked.as_ptr(), own, any, any, none) };
        // SAFETY: as above.
        Self((file >= 0).then(|| unsafe { std::fs::File::from_raw_fd(file as i32) }))
    }

    #[cfg(not(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    fn new() -> Self {
        Self(None)
    }

    /// Thousands of instructions and allocations until now.
    fn read(&self) -> (f64, usize) {
        let mut count = [0; 8];
        if let Some(mut file) = self.0.as_ref() {
            let _ = std::io::Read::read(&mut file, &mut count);
        }
        (u64::from_ne_bytes(count) as f64 / 1000.0, CALLS.load(Relaxed))
    }
}

struct Bench {
    counter: Counter,
    gpu: Option<(Gpu, Renderer, wgpu::Texture)>,
    text: Text,
    cells: Cells,
    screen: Screen,
    terminal: Terminal,
    quads: Vec<Quad>,
    size: (u32, u32),
    /// What the text was at when the last frame was made.
    made: u64,
}

fn view(terminal: &Terminal) -> View<'static> {
    let (grid, point) = (terminal.grid(), terminal.cursor());
    let cursor = Some(Cursor { line: grid.number(point.row), column: point.column, look: CursorLook::Block });
    View { first: grid.number(0), part: 0.0, rows: grid.size().rows, marks: &[], folds: Folds::NONE, labels: &[], cursor, extra: Some(CursorLook::Block), preedit: "", blink: true, bold_is_bright: false, contrast: 1.0 }
}

impl Bench {
    fn frame(&mut self, name: &str, view: View) {
        let mut said = format!("{name:<26}");
        let mut last = self.counter.read();
        let mut step = |counter: &Counter, what: &str| {
            let now = counter.read();
            let _ = write!(said, " {what} {:>8.1}k {:>5}", now.0 - last.0, now.1 - last.1);
            last = counter.read();
        };
        let changed = self.screen.copy(&self.terminal, &view) || self.made != self.text.generation();
        step(&self.counter, "copy");
        if changed {
            loop {
                self.screen.build(&mut self.text, &self.cells);
                step(&self.counter, "build");
                self.quads.clear();
                self.screen.draw((0, 0), Rect { x: 0, y: 0, width: self.size.0 as i32, height: self.size.1 as i32 }, 255, &mut self.quads);
                step(&self.counter, "list");
                if !self.text.make_room() {
                    break;
                }
            }
            self.made = self.text.generation();
            if let Some((gpu, renderer, target)) = &mut self.gpu {
                renderer.draw(gpu, target, &mut self.text, &self.quads, [0; 4], 0.0);
                step(&self.counter, "gpu");
                let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            }
        }
        let mut pixels = DefaultHasher::new();
        software::capture(self.size, &self.text, &self.quads).pixels.hash(&mut pixels);
        println!("{said}  {} quads, picture {:016x}", self.quads.len(), pixels.finish());
    }

    fn feed(&mut self, name: &str, bytes: impl AsRef<[u8]>) {
        self.terminal.advance(bytes.as_ref());
        self.frame(name, view(&self.terminal));
    }

    fn held(&self, name: &str) {
        print!("-- {name}: {} kB of heap", HELD.load(Relaxed) / 1000);
        if let Some(report) = self.gpu.as_ref().and_then(|(gpu, ..)| gpu.device.generate_allocator_report()) {
            let blocks: Vec<_> = report.blocks.iter().map(|b| b.size / 1000).collect();
            print!(", the GPU uses {} of {} kB, in blocks of {blocks:?}", report.total_allocated_bytes / 1000, report.total_reserved_bytes / 1000);
        }
        println!();
    }
}

/// A line as an editor colours it, with numbers that make some of its words new.
fn code(n: usize) -> String {
    format!("\x1b[34m{n:>4}\x1b[0m \x1b[35mlet\x1b[0m value_{} = \x1b[33mcompute\x1b[0m(&items[{}], {}); \x1b[90m// some words of a comment here\x1b[0m\r\n", n % 7, n * 31 % 97, n * 17)
}

/// A screen on which each cell has colours of its own.
fn colours(rows: usize, columns: usize, turn: usize) -> String {
    let mut all = String::from("\x1b[H");
    for row in 0..rows {
        for column in 0..columns {
            let letter = (b'a' + ((row + column + turn) % 26) as u8) as char;
            let _ = write!(all, "\x1b[38;2;{};{};{}m\x1b[48;2;{};{};40m{letter}", (row * 5 + turn) % 256, column % 256, turn % 256, column % 256, (row * 3 + turn) % 256);
        }
        all.push_str(if row + 1 < rows { "\r\n" } else { "\x1b[0m" });
    }
    all
}

/// Text of all kinds. What it looks like depends on the fonts that are installed.
const ODD: &str = "\x1b[1mbold \x1b[3mboth\x1b[0m \x1b[3mslanted\x1b[0m \x1b[4mline\x1b[0m \x1b[4:3mcurl\x1b[0m \x1b[7mreversed\x1b[0m \x1b[2mfaint\x1b[0m \x1b[9mstruck\x1b[0m -> => != ===\r\n\
    \u{6f22}\u{5b57} \u{304b}\u{306a} \u{d55c}\u{ae00} e\u{301}\u{316} \u{1f600} \u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} \u{2764}\u{fe0f} \u{e0b0}\u{e0a0} \u{f015} \u{2192}\u{25c6}\u{2713}\r\n\
    \u{633}\u{644}\u{627}\u{645} abc \u{5e9}\u{5dc}\u{5d5}\u{5dd} \u{928}\u{92e}\u{938}\u{94d}\u{924}\u{947} \u{e2a}\u{e27}\u{e31}\u{e2a}\u{e14}\u{e35} \u{3b1}\u{3b2}\u{3b3} \u{436}\u{449}\r\n\
    \u{250c}\u{2500}\u{252c}\u{2510} \u{2588}\u{2593}\u{2592}\u{2591} \u{28ff}\u{2847} \x1b]66;s=2;Large\x07\r\n\r\n";

/// A picture as the kitty protocol sends it, all of one colour.
fn picture((width, height): (u32, u32), shade: u8) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bits = u32::from_be_bytes([0, shade * 40, 90, 200]);
    let group: String = (0..4).map(|n| LETTERS[(bits >> (18 - 6 * n) & 63) as usize] as char).collect();
    let mut left = (width * height) as usize;
    let mut all = format!("\x1b[H\x1b_Ga=T,q=2,C=1,i=1,f=24,s={width},v={height},m=1;\x1b\\");
    while left > 0 {
        let some = left.min(1024);
        left -= some;
        let _ = write!(all, "\x1b_Gm={};{}\x1b\\", (left > 0) as u8, group.repeat(some));
    }
    all
}

/// A soft font whose letters all differ, and a page that is written in it.
fn soft(rows: usize, columns: usize, turn: usize) -> String {
    let mut all = String::from("\x1bP1;1;0;10;0;2;16;0{ @");
    for letter in 0..94u8 {
        all.extend((0..10).map(|n| char::from(b'?' + (letter * 7 + n * 13) % 63)));
        all.push(';');
    }
    all.push_str("\x1b\\\x1b[H\x1b( @");
    for row in 0..rows {
        all.extend((0..columns).map(|column| char::from(b'!' + ((row * 3 + column + turn) % 94) as u8)));
        all.push_str(if row + 1 < rows { "\r\n" } else { "\x1b(B" });
    }
    all
}

/// Lines of one long word, no two alike.
fn long_words(length: usize) -> impl FnMut(usize) -> String {
    let mut seed = 1u64;
    move |rows| {
        let mut all = String::new();
        for _ in 0..rows {
            for _ in 0..length {
                seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(0x1405_7b7e_f767_814f);
                all.push((b'A' + ((seed >> 40) % 26) as u8) as char);
            }
            all.push_str("\r\n");
        }
        all
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut numbers = args.iter().filter_map(|a| a.parse::<usize>().ok());
    let (rows, columns) = (numbers.next().unwrap_or(50), numbers.next().unwrap_or(100));
    let counter = Counter::new();

    let text = Text::new(TextOptions::default(), 16384);
    let before = counter.read();
    let cells = text.cells(16.0, 1.0);
    let after = counter.read();
    println!("{rows} x {columns} cells of {} x {} pixels", cells.width, cells.height);
    println!("the sizes of a cell: {:.1}k instructions, {} allocations", after.0 - before.0, after.1 - before.1);

    let size = ((columns as i32 * cells.width) as u32, (rows as i32 * cells.height) as u32);
    let terminal = Terminal::new(Size { rows, columns }, 10_000);
    let mut bench = Bench { counter, gpu: None, text, cells, screen: Screen::default(), terminal, quads: Vec::new(), size, made: 0 };
    if args.iter().any(|a| a == "gpu") {
        let gpu = Gpu::new(&wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()), None, || {})?;
        println!("{}", gpu.adapter.get_info().name);
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let renderer = Renderer::new(&gpu, format);
        // The pictures of a window are not among what is reported, so neither is this one.
        let made = gpu.device.generate_allocator_report().map(|r| (r.total_allocated_bytes / 1000, r.total_reserved_bytes / 1000));
        println!("-- a renderer alone uses {made:?} kB of the GPU's, of those it holds");
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        bench.gpu = Some((gpu, renderer, target));
    }
    bench.held("at the start");

    let page = |from: usize| (from..from + rows).map(code).collect::<String>();
    bench.feed("first page", page(0));
    bench.feed("nothing changed", "");
    let without = View { cursor: None, ..view(&bench.terminal) };
    bench.frame("the cursor goes", without);
    bench.feed("the cursor comes", "");
    bench.feed("a key", "e");
    bench.feed("a key", "e");
    bench.feed("a new line", "\r\n");
    bench.feed("a line more", code(900));
    bench.feed("a line more", code(901));
    bench.feed("a page more", page(100));
    bench.feed("a page more", page(300));
    bench.feed("the page again", page(300));
    // A shell that nobody typed much in yet, as most tabs are when they come to the front.
    bench.feed("a page with one line", format!("\x1b[H\x1b[2J{}", code(1)));
    bench.feed("the page again", page(300));
    let first = bench.terminal.grid().number(0);
    let marks: Vec<_> = (0..1000).map(|n| Mark { line: first + (n * rows / 1000) as u64, columns: n % columns..n % columns + 1, text: None, back: Some([90, 80, 20]), under: None }).collect();
    let marked = View { marks: &marks, ..view(&bench.terminal) };
    bench.frame("a thousand marks", marked);
    let marked = View { marks: &marks, cursor: None, ..view(&bench.terminal) };
    bench.frame("the cursor goes", marked);
    bench.held("after text");

    bench.feed("odd text", format!("\x1b[2J\x1b[H{ODD}"));
    bench.feed("a colour for each cell", colours(rows, columns, 0));
    bench.feed("a colour for each cell", colours(rows, columns, 1));
    bench.feed("a key among those", "\x1b[5;5Hx");
    bench.held("after colours");

    // Plain, mixed without a joined word, and with one on every line. The first of each
    // finds its fonts; the later ones count.
    let plain: fn(usize) -> String = |n| format!("{n:>4} some words of plain text that go on for a while, number {} of {}\r\n", n * 17, n * 31 % 97);
    let mixed: fn(usize) -> String = |n| format!("{n:>4} caf\u{e9} na\u{ef}ve \u{3b1}\u{3b2}\u{3b3} \u{436}\u{449}\u{438} \u{6f22}\u{5b57} \u{304b}\u{306a} \u{1f600} \u{2192} {} e\u{301} \u{2713} text {}\r\n", n * 17, n * 31 % 97);
    let joined: fn(usize) -> String = |n| format!("{n:>4} file_\u{928}\u{93e}\u{92e}.txt and \u{939}\u{93f}\u{928}\u{94d}\u{926}\u{940} {} \u{ba4}\u{bae}\u{bbf}\u{bb4}\u{bcd} beside {}\r\n", n * 17, n * 31 % 97);
    for (name, line) in [("plain", plain), ("mixed", mixed), ("joined", joined)] {
        let page = |from: usize| (from..from + rows).map(line).collect::<String>();
        bench.feed(&format!("{name}, first"), format!("\x1b[2J\x1b[H{}", page(0)));
        bench.feed(&format!("{name}, a page more"), page(100));
        bench.feed(&format!("{name}, a page more"), page(300));
        bench.feed(&format!("{name}, the same again"), page(300));
    }

    for (name, fill) in [("text", page(500)), ("colours", colours(rows, columns, 2))] {
        let mut terminal = Terminal::new(Size { rows, columns }, 10);
        terminal.advance(fill.as_bytes());
        let before = HELD.load(Relaxed);
        let mut screen = Screen::default();
        screen.copy(&terminal, &view(&terminal));
        screen.build(&mut bench.text, &cells);
        let made = HELD.load(Relaxed);
        screen.rest();
        println!("-- one screen of {name}: {} kB, of which a rest gives back {}", (made - before) / 1000, (made - HELD.load(Relaxed)) / 1000);
    }

    for (name, length) in [("base64", 76), ("digests", 40)] {
        let before = HELD.load(Relaxed) as i64;
        let (mut words, mut most) = (long_words(length), 0);
        bench.terminal.advance(b"\x1b[0m\x1b[2J");
        for _ in 0..40_000 / rows {
            bench.terminal.advance(words(rows).as_bytes());
            bench.screen.copy(&bench.terminal, &view(&bench.terminal));
            bench.screen.build(&mut bench.text, &cells);
            most = most.max(HELD.load(Relaxed) as i64 - before);
        }
        println!("-- 40,000 lines of {name}: at most {} kB more, {} at the end", most / 1000, (HELD.load(Relaxed) as i64 - before) / 1000);
    }
    bench.held("before the terminal closes");
    (bench.screen, bench.terminal) = (Screen::default(), Terminal::new(Size { rows, columns }, 10_000));
    bench.text.make_room();
    bench.held("after it closed");

    // A video, each picture as large as half of the screen.
    let (width, height) = (size.0 / 2, size.1);
    bench.terminal.resize(Size { rows, columns }, (cells.width as u16, cells.height as u16));
    for n in 0..4u8 {
        bench.feed("a picture", picture((width, height), n));
    }
    bench.held("with a picture");
    bench.feed("the picture goes", "\x1b_Ga=d,d=A\x1b\\");
    bench.held("at the end");

    // What a window does with text whose fonts nobody knows yet, and when it starts again. The
    // instructions are those of the thread that draws.
    let memory = std::env::current_exe().expect("a program has a file").with_file_name("cost-fonts");
    let _ = std::fs::remove_file(&memory);
    for name in ["odd text, no font known", "odd text, next start"] {
        let (wake, woken) = std::sync::mpsc::channel();
        bench.text = Text::new(TextOptions::default(), 16384);
        bench.text.search_apart(Apart { memory: Some(memory.clone()), wake: Arc::new(move || _ = wake.send(())) });
        bench.screen = Screen::default();
        bench.feed(name, format!("\x1b[2J\x1b[H{ODD}"));
        while bench.text.is_searching() && woken.recv().is_ok() {
            if bench.text.arrived() {
                bench.frame("odd text, found", view(&bench.terminal));
            }
        }
    }
    bench.screen = Screen::default();
    bench.feed("a page of a soft font", soft(rows, columns, 0));
    bench.feed("the same moved on", soft(rows, columns, 1));
    bench.feed("a key among those", "\x1b( @!\x1b(B");
    println!("-- {} bytes remember them", std::fs::metadata(&memory).map_or(0, |m| m.len()));

    // The least contrast is held for each cell, so a colour for each asks the most of it.
    for (name, fill) in [("text", page(700)), ("colours", colours(rows, columns, 3))] {
        bench.terminal.advance(b"\x1b[2J\x1b[H");
        bench.feed(&format!("a page of {name}"), fill);
        bench.frame("the same with contrast", View { contrast: 4.5, ..view(&bench.terminal) });
        let mut pixels = vec![0; (size.0 * size.1) as usize];
        let before = bench.counter.read();
        software::draw(&mut pixels, size, &bench.text, &bench.quads);
        let after = bench.counter.read();
        println!("-- drawn by the processor: {:.1}k instructions, {} allocations", after.0 - before.0, after.1 - before.1);
    }
    Ok(())
}
