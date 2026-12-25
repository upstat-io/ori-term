//! How long the work of one pointer move takes, and how much memory a session
//! holds. Run with `cargo run --release -p ori-mux --example timing`.

use ori_mux::*;
use std::alloc::{GlobalAlloc, Layout as Block, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

struct Counting;

static CALLS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes on to the system's allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, block: Block) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed);
        BYTES.fetch_add(block.size(), Relaxed);
        // SAFETY: as the caller promised us.
        unsafe { System.alloc(block) }
    }

    unsafe fn dealloc(&self, at: *mut u8, block: Block) {
        // SAFETY: as the caller promised us.
        unsafe { System.dealloc(at, block) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const SAMPLES: usize = 20_000;

fn time<T>(what: &str, mut work: impl FnMut() -> T) {
    let (calls, bytes) = (CALLS.load(Relaxed), BYTES.load(Relaxed));
    drop(black_box(work()));
    let (calls, bytes) = (CALLS.load(Relaxed) - calls, BYTES.load(Relaxed) - bytes);
    let mut nanoseconds: Vec<u128> = (0..SAMPLES)
        .map(|_| {
            let start = Instant::now();
            black_box(work());
            start.elapsed().as_nanos()
        })
        .collect();
    nanoseconds.sort_unstable();
    let at = |part: f64| nanoseconds[(SAMPLES as f64 * part) as usize] as f64 / 1000.0;
    println!("  {what:<28} median {:>6.2} µs   99% {:>6.2} µs   {calls:>3} allocations, {bytes:>6} bytes", at(0.5), at(0.99));
}

fn measure(name: &str, session: &Session) {
    let one = Size { width: 1, height: 1 };
    let area = Rect { x: 0, y: 36, width: 3840, height: 2100 };
    let frame = Frame { area, divider: 2, smallest: Size { width: 40, height: 20 }, cell: Size { width: 9, height: 20 }, inset: Size { width: 20, height: 16 } };
    let window = &session.windows()[0];
    let panes: Vec<PaneId> = session.panes().map(|(p, _)| p.id).collect();
    let (first, last) = (panes[0], panes[panes.len() - 1]);
    let bar = Rect { x: 0, y: 0, width: 3840, height: 36 };
    let tabs: Vec<Rect> = (0..window.tabs().len()).map(|i| Rect { x: i as i32 * 100, width: 100, ..bar }).collect();
    let view = View { window: window.id(), bar, along: Axis::Row, tabs: &tabs, frame: Frame { cell: one, ..frame } };
    println!("{name}: {} panes", panes.len());
    time("copy the session", || session.clone());
    time("lay out the active tab", || window.active().layout(&frame));
    time("copy, move, lay out", || {
        let mut copy = session.clone();
        copy.rearrange(Part::Pane(first), Place::Beside(last, Side::Bottom)).unwrap();
        copy.windows()[0].active().layout(&frame)
    });
    time("find a drop and its outline", || session.target(Part::Pane(first), &view, 3000, 2050));
}

fn main() {
    let pane = || SavedNode::Pane(ContentId(1));
    let line = |axis: fn(Vec<SavedChild<ContentId>>) -> SavedNode<ContentId>, nodes: Vec<SavedNode<ContentId>>| {
        axis(nodes.into_iter().map(|node| SavedChild { weight: 1.0, node }).collect())
    };
    let tab = |root| SavedTab { root, floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] };
    let open = |tabs| Session::try_from(SavedSession { windows: vec![SavedWindow { tabs, recent: vec![] }] }).unwrap();

    let grid = line(SavedNode::Row, (0..10).map(|_| line(SavedNode::Column, (0..10).map(|_| pane()).collect())).collect());
    measure("a grid in one tab", &open(vec![tab(grid)]));
    measure("four panes in each of 25 tabs", &open((0..25).map(|_| tab(line(SavedNode::Row, (0..4).map(|_| pane()).collect()))).collect()));
    let mut nested = pane();
    for level in 0..48 {
        let axis = if level % 2 == 0 { SavedNode::Row } else { SavedNode::Column };
        nested = line(axis, vec![pane(), nested, pane()]);
    }
    measure("as deep as splits go", &open(vec![tab(nested)]));
}
