//! What a program gives away while a person drags something out of its pane: the data goes from
//! what the program prints to whoever the thing fell on.
//!
//! The two have nothing to do with each other's pace. A target may read slowly, or never, and
//! the program prints on. So each request has a thread that writes to its target, and a little
//! room before it. Once that is full, the thread that reads the program waits, which holds back
//! this program and no other. Whoever ends the drag ends that wait: see [`Giving::stop`].
//!
//! There is one of these from the press of a button to the end of the drag, and nothing at rest.

use ori_vt::picture::{self, Pixels};
use ori_vt::terminal::drags::{Look, Part, Said, Tell};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;

/// The kind of a list of files.
const LIST: &str = "text/uri-list";
/// What waits for one target, in bytes. More only fills the memory.
const ROOM: usize = 1 << 20;

/// No side of a picture at the pointer is longer. It would hide what it is dragged over.
const THUMB: u32 = 1024;

/// What the app has to do. It is told on the thread that reads the program, so it must not wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// The program has said all that is needed for the drag to start.
    Ready,
    /// It has to be asked for the data of a kind, by its place.
    Ask(u32),
    /// It wants to have another of its pictures shown, or none.
    Show(u32),
    /// It ends the drag, or is gone.
    Stop(String),
}

/// Is told what happens to a drag at its target, on another thread.
pub type Hears = Box<dyn Fn(Tell<'static>) + Send>;

type Target = Box<dyn Write + Send>;

/// The request that the program is answering, for one kind.
#[derive(Default)]
struct Flow {
    parts: VecDeque<Vec<u8>>,
    bytes: usize,
    /// All has come.
    whole: bool,
    /// Nobody reads it any more.
    unread: bool,
}

#[derive(Default)]
struct State {
    kinds: Vec<String>,
    copies: bool,
    moves: bool,
    /// Data that came before the drag began.
    ahead: HashMap<u32, Vec<u8>>,
    /// The same once it is whole.
    kept: HashMap<u32, Arc<Vec<u8>>>,
    /// Who waits behind the one that is answered, for each kind.
    asked: HashMap<u32, VecDeque<Target>>,
    flows: HashMap<u32, Arc<Mutex<Flow>>>,
    /// To be shown at the pointer, as they came.
    pictures: HashMap<u32, (Look, Vec<u8>)>,
    over: bool,
}

pub struct Giving {
    /// The program runs on another computer, whose files nobody here can open by their names.
    elsewhere: bool,
    state: Mutex<State>,
    /// Something was read, has come, or is over.
    changed: Condvar,
    tell: Box<dyn Fn(News) + Send + Sync>,
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

static ALL: Mutex<BTreeMap<u64, Weak<Giving>>> = Mutex::new(BTreeMap::new());

/// Hands on what the program of a terminal says to the drag that goes on there, if one does.
pub fn takes(number: u64, said: Said) {
    let giving = lock(&ALL).get(&number).and_then(Weak::upgrade);
    if let Some(giving) = giving {
        giving.said(said);
    }
}

impl Giving {
    /// For a drag out of the terminal of that number, in place of an older one.
    pub fn begin(number: u64, elsewhere: bool, tell: impl Fn(News) + Send + Sync + 'static) -> Arc<Self> {
        let giving = Arc::new(Self { elsewhere, state: Mutex::default(), changed: Condvar::new(), tell: Box::new(tell) });
        let mut all = lock(&ALL);
        all.retain(|_, g| g.strong_count() > 0);
        let before = all.insert(number, Arc::downgrade(&giving));
        drop(all);
        if let Some(before) = before.and_then(|b| b.upgrade()) {
            before.stop();
        }
        giving
    }

    /// What there is, and whether it may be copied and moved.
    pub fn offer(&self) -> (Vec<String>, bool, bool) {
        let state = lock(&self.state);
        (state.kinds.clone(), state.copies, state.moves)
    }

    /// Whether a target may have this kind. A list of files of another computer would name files
    /// of ours that nobody meant.
    pub fn hands(&self, kind: &str) -> bool {
        !self.elsewhere || kind != LIST
    }

    /// A picture to show at the pointer, with four bytes for each pixel, if it is one.
    pub fn picture(&self, number: u32) -> Option<Pixels> {
        let (look, data) = lock(&self.state).pictures.get(&number).cloned()?;
        let fits = |width: u32, height: u32| (1..=THUMB).contains(&width) && (1..=THUMB).contains(&height);
        let raw = |width: u32, height: u32, bytes: usize| fits(width, height) && data.len() == width as usize * height as usize * bytes;
        match look {
            Look::Rgba { width, height } if raw(width, height, 4) => Some(Pixels { width, height, data }),
            Look::Rgb { width, height } if raw(width, height, 3) => {
                Some(Pixels { width, height, data: data.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect() })
            }
            Look::Png => picture::read(&data).ok().filter(|p| fits(p.width, p.height)),
            _ => None,
        }
    }

    /// Ends every wait, at once and for good. Targets see the end of their data.
    pub fn stop(&self) {
        let mut state = lock(&self.state);
        state.over = true;
        // Those who are not answered yet hear of it by the end of their pipe.
        state.asked.clear();
        drop(state);
        self.changed.notify_all();
    }

    /// Writes the data of a kind to a target, now or as it comes.
    pub fn give(self: &Arc<Self>, kind: u32, to: Target) {
        let mut state = lock(&self.state);
        if state.over || kind as usize >= state.kinds.len() {
            return;
        }
        if let Some(data) = state.kept.get(&kind).cloned() {
            drop(state);
            // Without a thread the pipe closes, and the target sees that nothing comes.
            let _ = writer(move || {
                let mut to = to;
                let _ = to.write_all(&data);
            });
        } else if state.flows.contains_key(&kind) {
            state.asked.entry(kind).or_default().push_back(to);
        } else {
            self.answer(state, kind, to);
        }
    }

    /// Asks the program for data that this target wants.
    fn answer(self: &Arc<Self>, mut state: MutexGuard<State>, kind: u32, to: Target) {
        let flow = Arc::new(Mutex::new(Flow::default()));
        state.flows.insert(kind, flow.clone());
        let (own, read) = (self.clone(), flow.clone());
        if writer(move || own.write(&read, to)).is_err() {
            lock(&flow).unread = true;
        }
        drop(state);
        (self.tell)(News::Ask(kind));
    }

    /// Writes what comes for one target until its end.
    fn write(&self, flow: &Mutex<Flow>, mut to: Target) {
        loop {
            let mut state = lock(&self.state);
            let part = loop {
                let mut flow = lock(flow);
                if let Some(part) = flow.parts.pop_front() {
                    flow.bytes -= part.len();
                    break Some(part);
                }
                if flow.whole || state.over {
                    break None;
                }
                drop(flow);
                state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
            };
            drop(state);
            self.changed.notify_all();
            let Some(part) = part else { return };
            if to.write_all(&part).is_err() {
                let state = lock(&self.state);
                let mut flow = lock(flow);
                (flow.unread, flow.parts, flow.bytes) = (true, VecDeque::new(), 0);
                drop((flow, state));
                self.changed.notify_all();
                return;
            }
        }
    }

    fn said(self: &Arc<Self>, said: Said) {
        match said {
            Said::Kinds { copies, moves, kinds } => {
                let mut state = lock(&self.state);
                (state.kinds, state.copies, state.moves) = (kinds, copies, moves);
            }
            Said::Ahead { kind, part } => {
                let mut state = lock(&self.state);
                if !state.over && (kind as usize) < state.kinds.len() {
                    state.ahead.entry(kind).or_default().extend(part.data);
                }
            }
            Said::Start => {
                let mut state = lock(&self.state);
                let ahead = std::mem::take(&mut state.ahead);
                state.kept.extend(ahead.into_iter().map(|(kind, data)| (kind, Arc::new(data))));
                drop(state);
                (self.tell)(News::Ready);
            }
            Said::Data { kind, part } => self.came(kind, part),
            // What came of it is all that the target gets: its pipe has no word for a failure.
            Said::Fails { kind, .. } => self.ends(kind),
            Said::Show(number) => (self.tell)(News::Show(number)),
            Said::Stop { why } => {
                self.stop();
                (self.tell)(News::Stop(why));
            }
            Said::Picture { number, look, part } => {
                let mut state = lock(&self.state);
                if !state.over {
                    state.pictures.entry(number).or_insert((look, Vec::new())).1.extend(part.data);
                }
            }
            Said::File { .. } => {}
        }
    }

    /// Takes a part of what was asked for, and waits while its target has enough to read.
    fn came(self: &Arc<Self>, kind: u32, part: Part) {
        let mut state = lock(&self.state);
        if let Some(flow) = state.flows.get(&kind).cloned() {
            loop {
                let mut waits = lock(&flow);
                if state.over || waits.unread {
                    break;
                }
                if waits.bytes < ROOM {
                    waits.bytes += part.data.len();
                    if !part.data.is_empty() {
                        waits.parts.push_back(part.data);
                    }
                    break;
                }
                drop(waits);
                state = self.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
            }
        }
        drop(state);
        self.changed.notify_all();
        if part.last {
            self.ends(kind);
        }
    }

    /// The program has given all that it has of a kind to the one that asked first.
    fn ends(self: &Arc<Self>, kind: u32) {
        let mut state = lock(&self.state);
        let Some(flow) = state.flows.remove(&kind) else { return };
        lock(&flow).whole = true;
        self.changed.notify_all();
        let next = state.asked.get_mut(&kind).and_then(VecDeque::pop_front);
        if let Some(to) = next.filter(|_| !state.over) {
            self.answer(state, kind, to);
        }
    }
}

/// Runs what writes to a target, which ends with it.
fn writer(write: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    thread::Builder::new().name("drag-data".into()).stack_size(128 << 10).spawn(write).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::sync::mpsc::{Receiver, channel};
    use std::sync::atomic::{AtomicU64, Ordering};

    fn begin(kinds: &[&str]) -> (u64, Arc<Giving>, Receiver<News>) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        let number = LAST.fetch_add(1, Ordering::Relaxed);
        let (told, news) = channel();
        let giving = Giving::begin(number, false, move |n| drop(told.send(n)));
        takes(number, Said::Kinds { copies: true, moves: false, kinds: kinds.iter().map(|k| k.to_string()).collect() });
        (number, giving, news)
    }

    fn data(number: u64, kind: u32, text: &[u8], last: bool) {
        takes(number, Said::Data { kind, part: Part { data: text.into(), last } });
    }

    fn read(mut from: impl Read) -> Vec<u8> {
        let mut all = Vec::new();
        from.read_to_end(&mut all).unwrap();
        all
    }

    #[test]
    fn what_was_given_ahead_is_never_asked_for() {
        let (number, giving, news) = begin(&["text/plain", "text/html"]);
        takes(number, Said::Ahead { kind: 0, part: Part { data: b"he".into(), last: false } });
        takes(number, Said::Ahead { kind: 0, part: Part { data: b"llo".into(), last: false } });
        takes(number, Said::Start);
        assert_eq!(news.recv().unwrap(), News::Ready);
        for _ in 0..2 {
            let (from, to) = std::io::pipe().unwrap();
            giving.give(0, Box::new(to));
            assert_eq!(read(from), b"hello");
        }
        assert!(news.try_recv().is_err());
    }

    #[test]
    fn those_who_want_the_same_get_it_one_after_the_other() {
        let (number, giving, news) = begin(&["text/plain"]);
        let pipes = [(); 2].map(|()| {
            let (from, to) = std::io::pipe().unwrap();
            giving.give(0, Box::new(to));
            from
        });
        for (text, from) in [b"one", b"two"].into_iter().zip(pipes) {
            assert_eq!(news.recv().unwrap(), News::Ask(0));
            assert!(news.try_recv().is_err(), "asked for the same twice at once");
            data(number, 0, text, false);
            data(number, 0, b"", true);
            assert_eq!(read(from), text);
        }
        assert!(news.try_recv().is_err());
    }

    #[test]
    fn a_target_that_never_reads_holds_the_program_back_until_the_drag_is_stopped() {
        let (number, giving, news) = begin(&["a", "b"]);
        let (from, to) = std::io::pipe().unwrap();
        giving.give(0, Box::new(to));
        assert_eq!(news.recv().unwrap(), News::Ask(0));
        let (told, ended) = channel();
        let program = thread::spawn(move || {
            let part = vec![b'x'; 64 << 10];
            for n in 0..64 {
                data(number, 0, &part, false);
                told.send(n).unwrap();
            }
        });
        // It gets through what has room, and no more than that and what the pipe takes.
        for _ in 0..16 {
            ended.recv().unwrap();
        }
        giving.stop();
        program.join().unwrap();
        // The thread that writes lets go once the target is gone.
        drop(from);
    }

    #[test]
    fn a_target_that_leaves_holds_nobody_back() {
        let (number, giving, news) = begin(&["a"]);
        let (from, to) = std::io::pipe().unwrap();
        giving.give(0, Box::new(to));
        assert_eq!(news.recv().unwrap(), News::Ask(0));
        drop(from);
        let part = vec![b'x'; 64 << 10];
        for _ in 0..256 {
            data(number, 0, &part, false);
        }
        data(number, 0, b"", true);
        let (from, to) = std::io::pipe().unwrap();
        giving.give(0, Box::new(to));
        assert_eq!(news.recv().unwrap(), News::Ask(0));
        data(number, 0, b"again", true);
        assert_eq!(read(from), b"again");
    }

    #[test]
    fn the_end_of_a_program_ends_all_and_a_new_drag_ends_the_one_before() {
        let (number, giving, news) = begin(&["a"]);
        let (from, to) = std::io::pipe().unwrap();
        giving.give(0, Box::new(to));
        assert_eq!(news.recv().unwrap(), News::Ask(0));
        data(number, 0, b"part", false);
        takes(number, Said::Stop { why: "gone".into() });
        assert_eq!(news.recv().unwrap(), News::Stop("gone".into()));
        assert_eq!(read(from), b"part");
        let next = Giving::begin(number, true, |_| ());
        takes(number, Said::Kinds { copies: false, moves: true, kinds: vec!["b".into()] });
        assert_eq!((giving.offer().0, next.offer()), (vec!["a".to_string()], (vec!["b".to_string()], false, true)));
        let (from, to) = std::io::pipe().unwrap();
        giving.give(0, Box::new(to));
        assert!(read(from).is_empty(), "one that is over gives nothing");
    }

    #[test]
    fn a_picture_is_as_large_as_it_says_or_is_none() {
        let (number, giving, _news) = begin(&["a"]);
        let says = |at: u32, look: Look, data: &[u8]| takes(number, Said::Picture { number: at, look, part: Part { data: data.into(), last: true } });
        says(0, Look::Rgb { width: 2, height: 1 }, &[1, 2, 3, 4, 5, 6]);
        says(1, Look::Rgba { width: 1, height: 1 }, &[1, 2, 3, 4]);
        says(2, Look::Rgba { width: 2, height: 1 }, &[1, 2, 3, 4]);
        says(3, Look::Rgba { width: 0, height: 0 }, &[]);
        says(4, Look::Rgb { width: u32::MAX, height: u32::MAX }, &[1, 2, 3]);
        says(5, Look::Png, b"no picture");
        assert_eq!(giving.picture(0).map(|p| p.data), Some(vec![1, 2, 3, 255, 4, 5, 6, 255]));
        assert_eq!(giving.picture(1).map(|p| p.data), Some(vec![1, 2, 3, 4]));
        assert!((2..7).all(|at| giving.picture(at).is_none()));
    }

    #[test]
    fn files_of_another_computer_are_named_to_nobody() {
        let giving = |number, elsewhere| Giving::begin(number, elsewhere, |_| ());
        assert!(giving(u64::MAX, false).hands("text/uri-list"));
        let far = giving(u64::MAX, true);
        assert_eq!(["text/uri-list", "text/plain"].map(|k| far.hands(k)), [false, true]);
    }

    #[test]
    fn data_that_nobody_asked_for_is_dropped() {
        let (number, giving, news) = begin(&["a"]);
        for kind in [0, 1, u32::MAX] {
            data(number, kind, b"x", true);
        }
        giving.give(7, Box::new(std::io::sink()));
        assert!(news.try_recv().is_err());
        assert!(lock(&giving.state).kept.is_empty());
    }
}
