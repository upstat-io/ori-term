//! Which transfers a pane has, and what becomes of what its programs say. Whatever is printed
//! can ask for one, so nothing begins before the person said so, whatever word a program gives.
//! Nothing here touches a file.

use super::names;
use crate::choice::words;
use crate::clipboard::reading::Leave;
use ori_vt::terminal::transfer::{Entry, Fault, Quiet, Said, Teller, What};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

words! {
    /// What the person says of one transfer.
    pub enum Answer {
        Once = "once",
        /// Files of the same name make way.
        Replace = "replace",
        Refused = "refuse",
        /// This one and all others until the pane closes.
        Never = "never",
    }
}

words! {
    /// What becomes of a file whose name is taken.
    pub enum Same {
        Number = "number",
        Replace = "replace",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    /// A program sends files to this computer.
    Take,
    /// It wants some from here.
    Give,
}

/// Transfers of one pane that wait or run. A program that asks on and on is refused.
const MOST: usize = 8;
/// Files in one transfer, and paths that may be asked for at once.
pub const MOST_FILES: usize = 32_768;
pub const MOST_PATHS: usize = 1024;
/// Bytes that are held for the person's answer, for programs that do not wait for it. One
/// sequence of iTerm2's can bring as much.
const MOST_HELD: usize = 48 << 20;
/// Pieces on their way to the disk. A program that is faster is held back.
const AHEAD: usize = 16;
/// What the owner of a pane has to do and has not done yet.
const MOST_NEWS: usize = 64;
/// How often the person sees how far it is.
const PACE: Duration = Duration::from_millis(250);

/// How a transfer ended.
#[derive(Debug, PartialEq)]
pub struct End {
    pub files: usize,
    pub bytes: u64,
    /// The last file or folder that was put into the folder itself.
    pub last: Option<String>,
    /// What went wrong first.
    pub fault: Option<String>,
    pub stopped: bool,
}

/// Has the owner look. Called from other threads.
#[derive(Debug, Clone, Copy)]
pub struct Wake(pub fn());

impl Default for Wake {
    fn default() -> Self {
        Self(|| ())
    }
}

/// What a person set for all of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// Where files go that come; the system's own folder for that if there is none.
    pub folder: Option<PathBuf>,
    pub receive: Leave,
    pub send: Leave,
    pub same: Same,
}

/// How far a transfer is.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    /// Of all files so far, if every one of them said it.
    size: AtomicU64,
    pub files: AtomicU64,
    told: Mutex<Option<Instant>>,
    wake: Wake,
}

impl Progress {
    /// Another file is to come or go.
    pub fn expect(&self, size: Option<u64>) {
        let more = |sum: u64| Some(size.map_or(u64::MAX, |size| sum.saturating_add(size)));
        let _ = self.size.fetch_update(Ordering::Relaxed, Ordering::Relaxed, more);
    }

    /// So much more has gone over. No timer runs for it: it shows as long as something moves.
    pub fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
        if told.is_none_or(|at| at.elapsed() >= PACE) {
            *told = Some(Instant::now());
            (self.wake.0)();
        }
    }

    /// The same for the person.
    pub fn says(&self, deed: Deed) -> String {
        let [done, size, files] = [&self.done, &self.size, &self.files].map(|n| n.load(Ordering::Relaxed));
        let what = if deed == Deed::Take { "Receiving" } else { "Sending" };
        match size {
            0 | u64::MAX if files == 1 => format!("{what}: {}, 1 file done", names::size(done)),
            0 | u64::MAX if files > 0 => format!("{what}: {}, {files} files done", names::size(done)),
            0 | u64::MAX => format!("{what}: {}", names::size(done)),
            _ => format!("{what}: {}% of {}", (done.min(size) as u128 * 100 / size as u128), names::size(size)),
        }
    }
}

#[derive(Debug)]
enum Line {
    Held(SyncSender<What>),
    /// What asks for files must never wait: the program may not read while it writes.
    Free(Sender<What>, Arc<AtomicUsize>),
}

#[derive(Debug)]
enum Stage {
    /// Not all paths are named yet.
    Named(usize, Vec<Entry>),
    /// The person has not answered, and may not know of it before all of it was looked at.
    Waits { held: Vec<What>, known: bool },
    Runs { line: Option<Line>, stop: Arc<AtomicBool>, progress: Arc<Progress> },
}

#[derive(Debug)]
struct Transfer {
    number: u64,
    /// Goes once the program has nothing more to say of it.
    id: Option<String>,
    teller: Teller,
    deed: Deed,
    waits: bool,
    stage: Stage,
    /// What the program told of the files that it sends.
    files: usize,
    name: Option<String>,
    size: Option<u64>,
}

/// What the owner of a pane has to do.
#[derive(Debug, PartialEq)]
pub enum News {
    Refuse(Teller, Fault, &'static str),
    Canceled(Teller),
    /// These paths are asked for. They have to be looked at before the person is.
    Look(u64, Vec<Entry>),
    /// Files were dropped, for this reason.
    Lost(String),
    /// The person may have to be asked.
    Asks,
}

/// What is put before the person.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    pub number: u64,
    pub deed: Deed,
    pub files: usize,
    pub name: Option<String>,
    pub size: Option<u64>,
}

/// A transfer that may begin.
pub struct Granted {
    pub deed: Deed,
    pub teller: Teller,
    /// What the program said meanwhile, which comes before what is heard.
    pub held: Vec<What>,
    pub hears: Hears,
    pub stop: Arc<AtomicBool>,
    pub progress: Arc<Progress>,
}

pub struct Hears(Receiver<What>, Arc<AtomicUsize>);

impl Hears {
    /// Waits for what comes next. `None` once nothing more does.
    pub fn next(&self) -> Option<What> {
        let what = self.0.recv().ok()?;
        self.1.fetch_sub(1, Ordering::Relaxed);
        Some(what)
    }
}

#[derive(Debug, Default)]
struct State {
    transfers: Vec<Transfer>,
    next: u64,
    news: VecDeque<News>,
    /// The person wants to hear no more of this pane.
    never: bool,
    held: usize,
    ended: Vec<(Deed, End)>,
}

/// The transfers of one pane, for the thread that reads what it prints and for its owner.
#[derive(Debug, Default)]
pub struct Desk {
    state: Mutex<State>,
    wake: Wake,
}

fn weight(what: &What) -> usize {
    match what {
        What::Data { data, file, .. } => data.len() + file.len(),
        What::File(entry) => entry.file.len() + entry.name.as_ref().map_or(0, String::len) + size_of::<Entry>(),
        _ => 0,
    }
}

impl State {
    fn tell(&mut self, news: News) -> bool {
        if self.news.len() < MOST_NEWS {
            self.news.push_back(news);
        }
        true
    }

    fn at(&self, id: &str) -> Option<usize> {
        self.transfers.iter().position(|t| t.id.as_deref() == Some(id))
    }

    fn end(&mut self, at: usize) -> Transfer {
        let mut gone = self.transfers.remove(at);
        match &mut gone.stage {
            Stage::Waits { held, .. } => self.held -= held.iter().map(weight).sum::<usize>(),
            Stage::Runs { stop, line, .. } => {
                stop.store(true, Ordering::Relaxed);
                *line = None;
            }
            Stage::Named(..) => {}
        }
        gone
    }

    fn begin(&mut self, id: String, deed: Deed, quiet: Quiet, waits: bool, stage: Stage) -> bool {
        let teller = Teller { id: id.clone(), quiet };
        if let Some(at) = self.at(&id) {
            self.end(at);
            if waits {
                return self.tell(News::Refuse(teller, Fault::Invalid, "another file transfer with the same name is running"));
            }
        }
        if self.never {
            return self.tell(News::Refuse(teller, Fault::Refused, "the file transfer was declined"));
        }
        if self.transfers.len() >= MOST {
            return self.tell(News::Refuse(teller, Fault::Busy, "too many file transfers are running at once"));
        }
        self.transfers.push(Transfer { number: self.next, id: Some(id), teller, deed, waits, stage, files: 0, name: None, size: None });
        self.next += 1;
        // One that sends without waiting says next what it sends.
        waits && deed == Deed::Take && self.tell(News::Asks)
    }

    fn hold(&mut self, at: usize, what: What) -> bool {
        let transfer = &mut self.transfers[at];
        let Stage::Waits { held, .. } = &mut transfer.stage else { return false };
        // Metadata may come at once from one that has a password. Data may not.
        let breaks = transfer.waits && !matches!(what, What::File(_)) || transfer.deed == Deed::Give;
        if breaks {
            let gone = self.end(at);
            return self.tell(News::Refuse(gone.teller, Fault::Invalid, "the program did not wait for approval"));
        }
        let more = weight(&what);
        if self.held + more > MOST_HELD || transfer.files >= MOST_FILES {
            let gone = self.end(at);
            let name = gone.name.unwrap_or_else(|| "a file".into());
            self.tell(News::Lost(format!("the file {name} is too large to keep while waiting for approval")));
            return self.tell(News::Refuse(gone.teller, Fault::TooLarge, "the program sent too much data before approval"));
        }
        let mut asks = false;
        if let What::File(entry) = &what {
            transfer.files += 1;
            transfer.name = entry.name.as_deref().map(|n| n.rsplit('/').next().unwrap_or(n).to_string()).filter(|_| transfer.files == 1);
            transfer.size = entry.size.filter(|_| transfer.files == 1);
            asks = true;
        }
        if what == What::Finish {
            transfer.id = None;
        }
        held.push(what);
        self.held += more;
        asks && self.tell(News::Asks)
    }
}

impl Desk {
    pub fn new(wake: Wake) -> Self {
        Self { wake, ..Self::default() }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes what a program says. It waits while the disk is behind. Says whether there is news.
    pub fn take(&self, said: Said) -> bool {
        let Said { id, what } = said;
        let mut state = self.state();
        let at = match what {
            What::Send { quiet, waits } => return state.begin(id, Deed::Take, quiet, waits, Stage::Waits { held: Vec::new(), known: true }),
            What::Receive { quiet, count } if (1..=MOST_PATHS).contains(&count) => return state.begin(id, Deed::Give, quiet, true, Stage::Named(count, Vec::new())),
            What::Receive { quiet, .. } => return state.tell(News::Refuse(Teller { id, quiet }, Fault::TooMany, "the program announced a number of file paths that is not allowed")),
            _ => match state.at(&id) {
                Some(at) => at,
                // One that was refused or stopped, and goes on.
                None => return false,
            },
        };
        if what == What::Cancel {
            let gone = state.end(at);
            // The thread of one that runs tells it itself, once it has put its things away.
            return matches!(gone.stage, Stage::Runs { .. }) || state.tell(News::Canceled(gone.teller));
        }
        let transfer = &mut state.transfers[at];
        match &mut transfer.stage {
            Stage::Named(count, paths) => {
                let What::File(entry) = what else {
                    let gone = state.end(at);
                    return state.tell(News::Refuse(gone.teller, Fault::Invalid, "the program asked for fewer file paths than it announced"));
                };
                paths.push(entry);
                if paths.len() < *count {
                    return false;
                }
                let (number, paths) = (transfer.number, std::mem::take(paths));
                transfer.stage = Stage::Waits { held: Vec::new(), known: false };
                state.tell(News::Look(number, paths))
            }
            Stage::Waits { .. } => state.hold(at, what),
            Stage::Runs { line, .. } => {
                let last = what == What::Finish;
                if last {
                    transfer.id = None;
                }
                match line {
                    Some(Line::Held(to)) => {
                        let to = to.clone();
                        if last {
                            *line = None;
                        }
                        // The person can stop it meanwhile, and that ends the waiting too.
                        drop(state);
                        let _ = to.send(what);
                    }
                    Some(Line::Free(to, waiting)) => {
                        if waiting.fetch_add(1, Ordering::Relaxed) >= MOST_FILES * 2 {
                            state.end(at);
                            return true;
                        }
                        let _ = to.send(what);
                        if last {
                            *line = None;
                        }
                    }
                    None => {}
                }
                false
            }
        }
    }

    pub fn news(&self) -> Vec<News> {
        self.state().news.drain(..).collect()
    }

    /// What was asked for has been looked at, so the person can be asked. `false` if nobody
    /// wants it any more.
    pub fn looked(&self, number: u64) -> bool {
        let mut state = self.state();
        let found = state.transfers.iter_mut().find(|t| t.number == number);
        found.is_some_and(|t| if let Stage::Waits { known, .. } = &mut t.stage { std::mem::replace(known, true) || *known } else { false })
    }

    /// What waits longest for the person's answer.
    pub fn first(&self) -> Option<Wish> {
        let state = self.state();
        // Without its first file there is nothing to ask about one that does not wait.
        let ready = |t: &&Transfer| matches!(t.stage, Stage::Waits { known: true, .. }) && (t.waits || t.files > 0);
        let t = state.transfers.iter().find(ready)?;
        Some(Wish { number: t.number, deed: t.deed, files: t.files, name: t.name.clone(), size: t.size })
    }

    /// Those that run, with how far they are.
    pub fn running(&self) -> Vec<(u64, Deed, Arc<Progress>)> {
        let state = self.state();
        state.transfers.iter().filter_map(|t| if let Stage::Runs { progress, .. } = &t.stage { Some((t.number, t.deed, progress.clone())) } else { None }).collect()
    }

    /// The person has answered for the one of this number, or a setting has.
    pub fn answer(&self, number: u64, answer: Answer) -> Result<Granted, Option<Teller>> {
        let mut state = self.state();
        let ready = |t: &Transfer| t.number == number && matches!(t.stage, Stage::Waits { known: true, .. });
        let at = state.transfers.iter().position(ready).ok_or(None)?;
        if matches!(answer, Answer::Refused | Answer::Never) {
            state.never |= answer == Answer::Never;
            return Err(Some(state.end(at).teller));
        }
        let waiting = Arc::<AtomicUsize>::default();
        let (line, hears) = match state.transfers[at].deed {
            Deed::Take => {
                let (to, hears) = sync_channel(AHEAD);
                (Line::Held(to), hears)
            }
            Deed::Give => {
                let (to, hears) = channel();
                (Line::Free(to, waiting.clone()), hears)
            }
        };
        let transfer = &mut state.transfers[at];
        let (stop, progress) = (Arc::<AtomicBool>::default(), Arc::new(Progress { wake: self.wake, ..Progress::default() }));
        // All of it is here already if the program is done.
        let line = transfer.id.is_some().then_some(line);
        let stage = std::mem::replace(&mut transfer.stage, Stage::Runs { line, stop: stop.clone(), progress: progress.clone() });
        let Stage::Waits { held, .. } = stage else { unreachable!("only one that waits is answered") };
        let (deed, teller) = (transfer.deed, transfer.teller.clone());
        state.held -= held.iter().map(weight).sum::<usize>();
        Ok(Granted { deed, teller, held, hears: Hears(hears, waiting), stop, progress })
    }

    /// Ends one that runs, or all. Their threads put away what was not finished.
    pub fn stop(&self, number: Option<u64>) {
        let mut state = self.state();
        while let Some(at) = state.transfers.iter().position(|t| matches!(t.stage, Stage::Runs { .. }) && number.is_none_or(|n| n == t.number)) {
            state.end(at);
        }
    }

    /// Its thread is done with it.
    pub fn ended(&self, number: u64, deed: Deed, end: End) {
        let mut state = self.state();
        if let Some(at) = state.transfers.iter().position(|t| t.number == number) {
            state.end(at);
        }
        state.ended.push((deed, end));
    }

    /// Those that ended since the last call.
    pub fn ends(&self) -> Vec<(Deed, End)> {
        std::mem::take(&mut self.state().ended)
    }

    /// Nothing is left that anybody has to know.
    pub fn is_idle(&self) -> bool {
        let state = self.state();
        state.transfers.is_empty() && state.news.is_empty() && state.ended.is_empty() && !state.never
    }

    /// The pane goes, and whatever its program still says is nobody's.
    pub fn close(&self) {
        let mut state = self.state();
        state.never = true;
        while !state.transfers.is_empty() {
            state.end(0);
        }
    }

    /// The program is not there any more that waited for answers, so nothing more comes of what
    /// it had open. One that is done has said so.
    pub fn leave(&self) {
        let mut state = self.state();
        while let Some(at) = state.transfers.iter().position(|t| t.waits && t.id.is_some()) {
            state.end(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(id: &str, what: What) -> Said {
        Said { id: id.into(), what }
    }

    fn send(id: &str) -> Said {
        said(id, What::Send { quiet: Quiet::All, waits: true })
    }

    fn receive(id: &str, count: usize) -> Said {
        said(id, What::Receive { quiet: Quiet::All, count })
    }

    fn blind() -> Said {
        said("", What::Send { quiet: Quiet::Nothing, waits: false })
    }

    fn file(id: &str, name: &str) -> Said {
        said(id, What::File(Entry { file: "1".into(), name: Some(name.into()), size: Some(3), ..Entry::default() }))
    }

    fn data(id: &str, length: usize) -> Said {
        said(id, What::Data { file: "1".into(), data: vec![7; length], last: false })
    }

    fn refused(news: &[News]) -> Fault {
        let [News::Refuse(_, fault, _)] = news else { panic!("{news:?}") };
        *fault
    }

    #[test]
    fn nothing_begins_before_the_person_said_so() {
        let desk = Desk::default();
        assert!(desk.take(send("a")));
        assert_eq!(desk.news(), [News::Asks]);
        let wish = desk.first().unwrap();
        assert_eq!((wish.deed, wish.files), (Deed::Take, 0));
        assert!(desk.running().is_empty());
        let granted = desk.answer(wish.number, Answer::Once).ok().unwrap();
        assert!(desk.first().is_none() && desk.running().len() == 1 && granted.held.is_empty());
        desk.take(file("a", "x"));
        desk.take(said("a", What::Finish));
        assert!(matches!(granted.hears.next(), Some(What::File(_))));
        assert_eq!((granted.hears.next(), granted.hears.next()), (Some(What::Finish), None));
        desk.ended(0, Deed::Take, End { files: 1, bytes: 1, last: None, fault: None, stopped: false });
        assert_eq!((desk.ends().len(), desk.ends().len()), (1, 0));
        assert!(desk.running().is_empty());
    }

    #[test]
    fn a_no_ends_it_and_what_follows_is_nobodys() {
        let desk = Desk::default();
        desk.take(send("a"));
        let number = desk.first().unwrap().number;
        assert_eq!(desk.answer(number, Answer::Refused).err().unwrap().unwrap().id, "a");
        assert!(desk.answer(number, Answer::Once).is_err_and(|t| t.is_none()), "an answer counts once");
        desk.news();
        assert!(!desk.take(file("a", "x")) && !desk.take(data("a", 9)) && !desk.take(said("a", What::Finish)));
        assert!(desk.news().is_empty() && desk.first().is_none());
        desk.take(send("b"));
        assert!(desk.answer(desk.first().unwrap().number, Answer::Never).is_err());
        desk.news();
        desk.take(send("c"));
        assert_eq!(refused(&desk.news()), Fault::Refused, "and no other question comes");
    }

    /// The first question is answered before a second is put, and an answer names its own.
    #[test]
    fn a_second_transfer_waits() {
        let desk = Desk::default();
        desk.take(send("a"));
        desk.take(send("b"));
        let first = desk.first().unwrap().number;
        desk.take(said("a", What::Cancel));
        let second = desk.first().unwrap().number;
        assert!(first != second && desk.answer(first, Answer::Once).is_err_and(|t| t.is_none()));
        assert_eq!(desk.answer(second, Answer::Once).ok().unwrap().teller.id, "b");
    }

    #[test]
    fn data_before_the_answer_ends_it() {
        for early in [data("a", 1), said("a", What::Finish)] {
            let desk = Desk::default();
            desk.take(send("a"));
            desk.news();
            desk.take(early);
            assert_eq!(refused(&desk.news()), Fault::Invalid);
            assert!(desk.first().is_none());
        }
        // Names may come at once, and the question then says how many.
        let desk = Desk::default();
        [send("a"), file("a", "/x/y"), file("a", "/x/z")].into_iter().for_each(|s| { desk.take(s); });
        let wish = desk.first().unwrap();
        assert_eq!((wish.files, wish.name), (2, None));
        assert_eq!(desk.answer(wish.number, Answer::Once).ok().unwrap().held.len(), 2);
    }

    #[test]
    fn a_program_that_does_not_wait_is_held_until_the_answer() {
        let desk = Desk::default();
        assert!(!desk.take(blind()) && desk.first().is_none(), "nothing is known of it yet");
        assert!(desk.take(file("", "../a.txt")));
        assert_eq!(desk.first().unwrap(), Wish { number: 0, deed: Deed::Take, files: 1, name: Some("a.txt".into()), size: Some(3) });
        [data("", 3), said("", What::Finish)].into_iter().for_each(|s| { desk.take(s); });
        // The next has the same name, and is another.
        [blind(), file("", "b")].into_iter().for_each(|s| { desk.take(s); });
        let granted = desk.answer(0, Answer::Once).ok().unwrap();
        assert_eq!((granted.held.len(), granted.hears.next()), (3, None));
        assert_eq!(desk.first().unwrap().name.as_deref(), Some("b"));
        desk.answer(1, Answer::Refused).err().unwrap();
        assert_eq!(desk.state().held, 0);
    }

    #[test]
    fn no_more_is_held_than_one_sequence_brings() {
        let desk = Desk::default();
        [blind(), file("", "big")].into_iter().for_each(|s| { desk.take(s); });
        for _ in 0..200 {
            desk.take(data("", 1 << 20));
            assert!(desk.state().held <= MOST_HELD);
        }
        let news = desk.news();
        assert!(news.contains(&News::Lost("the file big is too large to keep while waiting for approval".into())), "{news:?}");
        assert!(desk.first().is_none() && desk.state().held == 0);
    }

    #[test]
    fn paths_are_looked_at_before_the_person_is_asked() {
        let desk = Desk::default();
        assert!(!desk.take(receive("r", 2)) && !desk.take(file("r", "~/a")));
        assert!(desk.take(file("r", "~/b")));
        let [News::Look(number, paths)] = &desk.news()[..] else { panic!() };
        assert_eq!(paths.len(), 2);
        assert!(desk.first().is_none() && desk.answer(*number, Answer::Once).is_err(), "it is not known yet");
        assert!(desk.looked(*number));
        let granted = desk.answer(desk.first().unwrap().number, Answer::Once).ok().unwrap();
        assert_eq!(granted.deed, Deed::Give);
        for count in [0, MOST_PATHS + 1] {
            desk.take(receive("x", count));
            assert_eq!(refused(&desk.news()), Fault::TooMany);
        }
        [receive("y", 2), said("y", What::Finish)].into_iter().for_each(|s| { desk.take(s); });
        assert_eq!(refused(&desk.news()), Fault::Invalid);
        assert!(!desk.looked(99));
    }

    #[test]
    fn a_program_that_asks_on_and_on_is_put_off() {
        let desk = Desk::default();
        (0..8).for_each(|n| { desk.take(send(&n.to_string())); });
        desk.news();
        desk.take(send("9"));
        assert_eq!(refused(&desk.news()), Fault::Busy);
        (0..1000).for_each(|n| { desk.take(send(&format!("x{n}"))); });
        assert_eq!(desk.news().len(), MOST_NEWS);
        // The same name twice is a mistake, and neither goes on.
        desk.take(send("0"));
        assert_eq!(refused(&desk.news()), Fault::Invalid);
        assert_eq!(desk.first().unwrap().number, 1);
    }

    #[test]
    fn a_cancel_is_told_by_whoever_has_the_transfer() {
        let desk = Desk::default();
        desk.take(send("a"));
        desk.news();
        desk.take(said("a", What::Cancel));
        assert!(matches!(&desk.news()[..], [News::Canceled(t)] if t.id == "a"));
        desk.take(send("b"));
        let granted = desk.answer(desk.first().unwrap().number, Answer::Once).ok().unwrap();
        desk.news();
        desk.take(said("b", What::Cancel));
        assert!(desk.news().is_empty() && granted.stop.load(Ordering::Relaxed) && granted.hears.next().is_none());
    }

    /// The reading thread waits while the disk is behind, and is let go when it is stopped.
    #[test]
    fn a_fast_program_waits_for_the_disk_but_never_for_good() {
        let desk = Arc::new(Desk::default());
        desk.take(send("a"));
        let granted = desk.answer(desk.first().unwrap().number, Answer::Once).ok().unwrap();
        (0..AHEAD).for_each(|_| { desk.take(data("a", 1)); });
        let (from, (told, heard)) = (desk.clone(), channel());
        let reads = std::thread::spawn(move || {
            from.take(data("a", 1));
            told.send(()).unwrap();
        });
        assert!(heard.try_recv().is_err());
        desk.stop(None);
        drop(granted.hears);
        heard.recv().unwrap();
        reads.join().unwrap();
        assert!(!desk.take(data("a", 1)));
    }

    /// It is told while bytes move, now and then, and never by a clock.
    #[test]
    fn progress_is_told_in_figures_and_not_for_each_piece() {
        static WOKEN: AtomicUsize = AtomicUsize::new(0);
        let wake = Wake(|| _ = WOKEN.fetch_add(1, Ordering::Relaxed));
        let progress = Progress { size: 2_000_000.into(), wake, ..Progress::default() };
        let begun = Instant::now();
        (0..1000).for_each(|_| progress.add(1000));
        assert!(WOKEN.load(Ordering::Relaxed) as u128 <= 1 + begun.elapsed().as_millis() / PACE.as_millis());
        assert_eq!(progress.says(Deed::Take), "Receiving: 50% of 2.0 MB");
        progress.add(5_000_000);
        assert_eq!(progress.says(Deed::Give), "Sending: 100% of 2.0 MB");
        let open = Progress { done: 1500.into(), files: 2.into(), ..Progress::default() };
        assert_eq!(open.says(Deed::Take), "Receiving: 1.5 kB, 2 files done");
        [Some(2000), Some(1000)].into_iter().for_each(|size| open.expect(size));
        assert_eq!(open.says(Deed::Take), "Receiving: 50% of 3.0 kB");
        [None, Some(1000)].into_iter().for_each(|size| open.expect(size));
        assert_eq!(open.says(Deed::Take), "Receiving: 1.5 kB, 2 files done");
    }

    #[test]
    fn a_closed_pane_takes_nothing_more() {
        let desk = Desk::default();
        desk.take(send("a"));
        let granted = desk.answer(0, Answer::Once).ok().unwrap();
        desk.take(send("b"));
        desk.close();
        assert!(granted.stop.load(Ordering::Relaxed) && desk.first().is_none());
        desk.take(send("c"));
        assert!(desk.first().is_none());
    }

    #[test]
    fn what_nobody_finishes_is_given_up() {
        let desk = Desk::default();
        [send("a"), blind(), file("", "x"), said("", What::Finish)].into_iter().for_each(|s| { desk.take(s); });
        desk.leave();
        assert!(desk.answer(0, Answer::Once).is_err());
        assert_eq!(desk.first().unwrap().name.as_deref(), Some("x"), "that one came whole");
    }
}
