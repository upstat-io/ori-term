//! Files that programs in panes send to this computer or ask of it. The person is asked first
//! ([`rules`]), and what comes goes into one folder under a plain name ([`names`]). A thread
//! does the reading and writing, which is there only while a transfer runs, as is all else:
//! a pane itself has but a number for it.

pub mod asking;
mod files;
mod names;
pub mod rules;

use files::Listing;
use ori_vt::Terminal;
use ori_vt::terminal::transfer::Said;
use rules::{Desk, Wake};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

/// Those of one pane that are under way.
#[derive(Default)]
struct Open {
    desk: Desk,
    /// What there is at the paths that were asked for, by the number of the transfer.
    listings: Mutex<BTreeMap<u64, Listing>>,
    /// A program was seen to run there. Not every system says so.
    runs: AtomicBool,
}

impl Open {
    fn listings(&self) -> MutexGuard<'_, BTreeMap<u64, Listing>> {
        self.listings.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// By the numbers of the panes.
static OPEN: Mutex<BTreeMap<u64, Arc<Open>>> = Mutex::new(BTreeMap::new());
static WAKES: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
/// The app was woken and has not looked yet.
static WOKEN: AtomicBool = AtomicBool::new(false);

fn all() -> MutexGuard<'static, BTreeMap<u64, Arc<Open>>> {
    OPEN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open(number: u64) -> Option<Arc<Open>> {
    all().get(&number).cloned()
}

fn is_quiet() -> bool {
    all().is_empty()
}

fn wake() {
    if let Some(wakes) = WAKES.get() && !WOKEN.swap(true, Ordering::AcqRel) {
        wakes();
    }
}

/// All there are, for the app that was woken for them.
fn heard() -> Vec<(u64, Arc<Open>)> {
    WOKEN.store(false, Ordering::Release);
    all().iter().map(|(number, open)| (*number, open.clone())).collect()
}

/// Forgets those of panes where nothing is left to do. One that somebody still holds may get more.
fn tidy() {
    all().retain(|_, open| Arc::strong_count(open) > 1 || !open.desk.is_idle());
}

/// The pane is gone, and with it all that it had under way.
fn forget(number: u64) {
    let gone = all().remove(&number);
    if let Some(open) = gone {
        open.desk.close();
    }
}

fn takes(number: u64, said: Said) {
    let open = all().entry(number).or_insert_with(|| Arc::new(Open { desk: Desk::new(Wake(wake)), ..Open::default() })).clone();
    let news = open.desk.take(said);
    let idle = !news && open.desk.is_idle();
    drop(open);
    if news {
        wake();
    } else if idle {
        tidy();
    }
}

fn notes(state: &Path) -> PathBuf {
    state.join("transfers")
}

/// Says how the app is woken.
pub fn begin(wakes: impl Fn() + Send + Sync + 'static) {
    let _ = WAKES.set(Box::new(wakes));
}

/// Takes away what was left by an app that died while files came.
pub fn sweep(state: &Path) {
    let notes = notes(state);
    // Nearly always there is none, and then no thread is needed.
    if std::fs::read_dir(&notes).is_ok_and(|mut left| left.next().is_some()) {
        let _ = std::thread::Builder::new().name("sweep".into()).spawn(move || files::sweep(&notes));
    }
}

/// The transfers of one pane, which end with it.
pub struct Transfers(u64);

impl Transfers {
    /// Takes what the programs in a terminal say of files.
    pub fn of(terminal: &mut Terminal) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        terminal.take_files(takes, number);
        Self(number)
    }

    /// Whether they are taken here. Where several show the same, one takes them for all.
    pub fn taken(&self, terminal: &mut Terminal, here: bool) {
        terminal.take_files(if here { takes } else { |_, _| () }, self.0);
    }
}

impl Drop for Transfers {
    fn drop(&mut self) {
        forget(self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    #[test]
    fn a_pane_holds_nothing_until_a_program_says_something_of_files() {
        let mut terminal = Terminal::new(Size { rows: 3, columns: 20 }, 0);
        let transfers = Transfers::of(&mut terminal);
        let mut says = |what: &str| terminal.advance(format!("\x1b]5113;id=a;{what}\x1b\\").as_bytes());
        says("ac=data;fid=x;d=YQ==");
        assert!(open(transfers.0).is_none(), "what belongs to nothing leaves nothing");
        says("ac=send");
        let theirs = open(transfers.0).unwrap();
        assert!(theirs.desk.first().is_some());
        let number = transfers.0;
        drop(transfers);
        assert!(open(number).is_none() && theirs.desk.first().is_none());
    }
}
