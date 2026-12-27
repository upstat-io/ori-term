//! Which transfers a pane has, and what becomes of what its programs say. Whatever is printed
//! can ask for one, so nothing begins before the person said so, whatever word a program gives.
//! Nothing here touches a file.

use super::names;
use crate::choice::words;
use crate::clipboard::reading::Leave;
use ori_vt::terminal::transfer::{Entry, Fault, Quiet, Said, Teller, What};
use std::collections::{HashSet, VecDeque};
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
    Held(SyncSender<Heard>),
    /// What asks for files must never wait: the program may not read while it writes.
    Free(Sender<Heard>, Arc<AtomicUsize>),
}

/// What the thread of a transfer is told.
#[derive(Debug, PartialEq)]
pub enum Heard {
    Said(What),
    /// What becomes of a taken name, for the files that are named after this.
    Same(Same),
    /// The person does not want this file.
    Refused(String),
    /// Something was agreed to meanwhile.
    Agreed,
}

/// What the person agreed to or refused while a transfer ran. The app puts it here, as it may
/// never wait for the disk.
#[derive(Debug, Default)]
struct Agreed {
    heard: VecDeque<Heard>,
    /// The program is done, and nothing of it waits any more.
    finished: bool,
}

/// What a program told of files that wait for a yes.
#[derive(Debug, Default)]
struct Told {
    files: usize,
    name: Option<String>,
    size: Option<u64>,
}

impl Told {
    fn add(&mut self, entry: &Entry) {
        self.files += 1;
        self.name = entry.name.as_deref().map(|n| n.rsplit('/').next().unwrap_or(n).to_string()).filter(|_| self.files == 1);
        self.size = entry.size.filter(|_| self.files == 1);
    }

    fn of(held: &[What]) -> Self {
        let mut told = Self::default();
        held.iter().for_each(|what| if let What::File(entry) = what { told.add(entry) });
        told
    }
}

/// Files that were named after the person had said yes to others. They wait for a yes of their
/// own.
#[derive(Debug, Default)]
struct Later {
    held: Vec<What>,
    /// The files that `held` is about.
    files: HashSet<String>,
    agreed: Arc<Mutex<Agreed>>,
    /// The person refused such files once and is not asked again.
    refused: bool,
}

impl Later {
    fn of(held: Vec<What>) -> Self {
        let files = held.iter().filter_map(|what| if let What::File(entry) = what { Some(entry.file.clone()) } else { None }).collect();
        Self { held, files, ..Self::default() }
    }
}

/// The first files of what is held, as many as were on show, with their data, and the rest.
fn parted(held: Vec<What>, most: Option<usize>) -> (Vec<What>, Vec<What>) {
    let Some(most) = most else { return (held, Vec::new()) };
    let (mut files, mut over) = (0, HashSet::new());
    let (rest, agreed) = held.into_iter().partition(|what| match what {
        What::File(entry) => {
            files += 1;
            files > most && { over.insert(entry.file.clone()); true }
        }
        What::Data { file, .. } | What::Broken { file } => over.contains(file),
        // Nothing is done before all of it is.
        _ => files > most,
    });
    (agreed, rest)
}

#[derive(Debug)]
enum Stage {
    /// Not all paths are named yet.
    Named(usize, Vec<Entry>),
    /// The person has not answered, and may not know of it before all of it was looked at.
    Waits { held: Vec<What>, known: bool },
    /// If the question named files, the yes was for those, and others come `later`.
    Runs { line: Option<Line>, stop: Arc<AtomicBool>, progress: Arc<Progress>, later: Option<Later> },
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
    /// Files that the person said yes to, where the question named them.
    agreed: usize,
    told: Told,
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
    /// Files of the same transfer that the person agreed to before.
    pub agreed: usize,
}

/// Bits of a request that count files. A program names no more than that.
const COUNTS: u32 = 32;

impl Wish {
    /// What an answer names: the transfer, and how many of its files were on show.
    pub fn request(&self) -> u64 {
        let shown = if self.files == 0 { 0 } else { self.agreed + self.files };
        self.number << COUNTS | shown as u64
    }

    /// The files that a yes to this request is for. `None` if the request is about something
    /// else, which an answer that comes too late is.
    pub fn shown(&self, request: u64) -> Option<Shown> {
        let shown = (request & ((1 << COUNTS) - 1)) as usize;
        match shown.checked_sub(self.agreed) {
            _ if request >> COUNTS != self.number => None,
            Some(0) | None if self.agreed > 0 => None,
            _ if shown == 0 => Some(Shown::All),
            files => files.map(Shown::First),
        }
    }
}

/// What a yes is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// The whole transfer, as no name was known.
    All,
    /// So many of the files that wait, and no others.
    First(usize),
}

impl Shown {
    fn most(self) -> Option<usize> {
        if let Self::First(most) = self { Some(most) } else { None }
    }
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

pub struct Hears {
    line: Receiver<Heard>,
    waiting: Arc<AtomicUsize>,
    agreed: Arc<Mutex<Agreed>>,
}

impl Hears {
    /// Waits for what comes next. `None` once nothing more does.
    pub fn next(&self) -> Option<Heard> {
        let agreed = || self.agreed.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            // Looked at before each wait, and the sender wakes a thread that waits.
            let next = agreed().heard.pop_front();
            if next.is_some() {
                return next;
            }
            let Ok(heard) = self.line.recv() else {
                let mut agreed = agreed();
                return agreed.heard.pop_front().or_else(|| std::mem::take(&mut agreed.finished).then_some(Heard::Said(What::Finish)));
            };
            self.waiting.fetch_sub(1, Ordering::Relaxed);
            if heard != Heard::Agreed {
                return Some(heard);
            }
        }
    }

    /// The same for one that has only what the program says.
    pub fn said(&self) -> Option<What> {
        loop {
            if let Heard::Said(what) = self.next()? {
                return Some(what);
            }
        }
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
            Stage::Runs { stop, line, later, .. } => {
                stop.store(true, Ordering::Relaxed);
                *line = None;
                self.held -= later.iter().flat_map(|l| &l.held).map(weight).sum::<usize>();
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
        self.transfers.push(Transfer { number: self.next, id: Some(id), teller, deed, waits, stage, agreed: 0, told: Told::default() });
        self.next += 1;
        // One that sends without waiting says next what it sends.
        waits && deed == Deed::Take && self.tell(News::Asks)
    }

    fn hold(&mut self, at: usize, what: What) -> bool {
        let transfer = &mut self.transfers[at];
        let Stage::Waits { .. } = &transfer.stage else { return false };
        // Metadata may come at once from one that has a password. Data may not.
        let breaks = transfer.waits && !matches!(what, What::File(_)) || transfer.deed == Deed::Give;
        if breaks {
            let gone = self.end(at);
            return self.tell(News::Refuse(gone.teller, Fault::Invalid, "the program did not wait for approval"));
        }
        self.keep(at, what)
    }

    /// Holds something for the person's answer, up to a bound.
    fn keep(&mut self, at: usize, what: What) -> bool {
        let more = weight(&what);
        let transfer = &mut self.transfers[at];
        let held = match &mut transfer.stage {
            Stage::Waits { held, .. } | Stage::Runs { later: Some(Later { held, .. }), .. } => held,
            _ => return false,
        };
        if self.held + more > MOST_HELD || transfer.told.files >= MOST_FILES {
            let gone = self.end(at);
            let name = gone.told.name.unwrap_or_else(|| "a file".into());
            self.tell(News::Lost(format!("the file {name} is too large to keep while waiting for approval")));
            return self.tell(News::Refuse(gone.teller, Fault::TooLarge, "the program sent too much data before approval"));
        }
        let mut asks = false;
        if let What::File(entry) = &what {
            transfer.told.add(entry);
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
            Stage::Runs { line, later, .. } => {
                let mut heard = None;
                if let Some(later) = later {
                    let waits = match &what {
                        What::File(entry) if later.refused => {
                            heard = Some(Heard::Refused(entry.file.clone()));
                            false
                        }
                        What::File(entry) => {
                            later.files.insert(entry.file.clone());
                            true
                        }
                        What::Data { file, .. } | What::Broken { file } => later.files.contains(file),
                        _ => !later.files.is_empty(),
                    };
                    if waits {
                        return state.keep(at, what);
                    }
                }
                let last = what == What::Finish;
                if last {
                    transfer.id = None;
                }
                let heard = heard.unwrap_or(Heard::Said(what));
                match line {
                    Some(Line::Held(to)) => {
                        let to = to.clone();
                        if last {
                            *line = None;
                        }
                        // The person can stop it meanwhile, and that ends the waiting too.
                        drop(state);
                        let _ = to.send(heard);
                    }
                    Some(Line::Free(to, waiting)) => {
                        if waiting.fetch_add(1, Ordering::Relaxed) >= MOST_FILES * 2 {
                            state.end(at);
                            return true;
                        }
                        let _ = to.send(heard);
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
        let ready = |t: &&Transfer| matches!(t.stage, Stage::Waits { known: true, .. }) && (t.waits || t.told.files > 0);
        let more = |t: &&Transfer| matches!(t.stage, Stage::Runs { later: Some(_), .. }) && t.told.files > 0;
        let t = state.transfers.iter().find(|t| ready(t) || more(t))?;
        Some(Wish { number: t.number, deed: t.deed, files: t.told.files, name: t.told.name.clone(), size: t.told.size, agreed: t.agreed })
    }

    /// Those that run, with how far they are.
    pub fn running(&self) -> Vec<(u64, Deed, Arc<Progress>)> {
        let state = self.state();
        state.transfers.iter().filter_map(|t| if let Stage::Runs { progress, .. } = &t.stage { Some((t.number, t.deed, progress.clone())) } else { None }).collect()
    }

    /// The person has answered for files that were named while the one of this number ran, or a
    /// setting has. `false` if there are none.
    pub fn answer_later(&self, number: u64, answer: Answer, shown: Shown, same: Same) -> bool {
        let mut state = self.state();
        let State { transfers, never, held, .. } = &mut *state;
        let Some(transfer) = transfers.iter_mut().find(|t| t.number == number && t.told.files > 0) else { return false };
        let Stage::Runs { line, later: Some(later), .. } = &mut transfer.stage else { return false };
        let waited = std::mem::take(&mut later.held);
        *held -= waited.iter().map(weight).sum::<usize>();
        let mut to = later.agreed.lock().unwrap_or_else(PoisonError::into_inner);
        let rest = if matches!(answer, Answer::Refused | Answer::Never) {
            *never |= answer == Answer::Never;
            later.refused = true;
            to.heard.extend(later.files.drain().map(Heard::Refused));
            Vec::new()
        } else {
            let (agreed, rest) = parted(waited, shown.most());
            to.heard.push_back(Heard::Same(same));
            to.heard.extend(agreed.into_iter().filter(|what| *what != What::Finish).map(Heard::Said));
            rest
        };
        to.finished = transfer.id.is_none() && rest.is_empty();
        // One that is behind looks by itself when it has done what it has.
        if let Some(Line::Held(line)) = line {
            let _ = line.try_send(Heard::Agreed);
        }
        if to.finished {
            *line = None;
        }
        drop(to);
        *held += rest.iter().map(weight).sum::<usize>();
        let told = std::mem::replace(&mut transfer.told, Told::of(&rest));
        transfer.agreed += told.files - transfer.told.files;
        *later = Later { agreed: later.agreed.clone(), refused: later.refused, ..Later::of(rest) };
        true
    }

    /// The person has answered for the one of this number, or a setting has.
    pub fn answer(&self, number: u64, answer: Answer, shown: Shown) -> Result<Granted, Option<Teller>> {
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
        let Stage::Waits { held, .. } = &mut transfer.stage else { return Err(None) };
        let held = std::mem::take(held);
        let weighed = held.iter().map(weight).sum::<usize>();
        let (held, rest) = parted(held, shown.most());
        let more = rest.iter().map(weight).sum::<usize>();
        // All of it is here already if the program is done.
        let line = (transfer.id.is_some() || !rest.is_empty()).then_some(line);
        transfer.told = Told::of(&rest);
        let agreed = Arc::<Mutex<Agreed>>::default();
        let later = shown.most().map(|most| {
            transfer.agreed = most;
            Later { agreed: agreed.clone(), ..Later::of(rest) }
        });
        transfer.stage = Stage::Runs { line, stop: stop.clone(), progress: progress.clone(), later };
        let (deed, teller) = (transfer.deed, transfer.teller.clone());
        state.held = state.held - weighed + more;
        Ok(Granted { deed, teller, held, hears: Hears { line: hears, waiting, agreed }, stop, progress })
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
        let granted = desk.answer(wish.number, Answer::Once, Shown::All).ok().unwrap();
        assert!(desk.first().is_none() && desk.running().len() == 1 && granted.held.is_empty());
        desk.take(file("a", "x"));
        desk.take(said("a", What::Finish));
        assert!(matches!(granted.hears.said(), Some(What::File(_))));
        assert_eq!((granted.hears.said(), granted.hears.said()), (Some(What::Finish), None));
        desk.ended(0, Deed::Take, End { files: 1, bytes: 1, last: None, fault: None, stopped: false });
        assert_eq!((desk.ends().len(), desk.ends().len()), (1, 0));
        assert!(desk.running().is_empty());
    }

    #[test]
    fn a_no_ends_it_and_what_follows_is_nobodys() {
        let desk = Desk::default();
        desk.take(send("a"));
        let number = desk.first().unwrap().number;
        assert_eq!(desk.answer(number, Answer::Refused, Shown::All).err().unwrap().unwrap().id, "a");
        assert!(desk.answer(number, Answer::Once, Shown::All).is_err_and(|t| t.is_none()), "an answer counts once");
        desk.news();
        assert!(!desk.take(file("a", "x")) && !desk.take(data("a", 9)) && !desk.take(said("a", What::Finish)));
        assert!(desk.news().is_empty() && desk.first().is_none());
        desk.take(send("b"));
        assert!(desk.answer(desk.first().unwrap().number, Answer::Never, Shown::All).is_err());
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
        assert!(first != second && desk.answer(first, Answer::Once, Shown::All).is_err_and(|t| t.is_none()));
        assert_eq!(desk.answer(second, Answer::Once, Shown::All).ok().unwrap().teller.id, "b");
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
        assert_eq!(desk.answer(wish.number, Answer::Once, Shown::All).ok().unwrap().held.len(), 2);
    }

    #[test]
    fn a_program_that_does_not_wait_is_held_until_the_answer() {
        let desk = Desk::default();
        assert!(!desk.take(blind()) && desk.first().is_none(), "nothing is known of it yet");
        assert!(desk.take(file("", "../a.txt")));
        assert_eq!(desk.first().unwrap(), Wish { number: 0, deed: Deed::Take, files: 1, name: Some("a.txt".into()), size: Some(3), agreed: 0 });
        [data("", 3), said("", What::Finish)].into_iter().for_each(|s| { desk.take(s); });
        // The next has the same name, and is another.
        [blind(), file("", "b")].into_iter().for_each(|s| { desk.take(s); });
        let granted = desk.answer(0, Answer::Once, Shown::All).ok().unwrap();
        assert_eq!((granted.held.len(), granted.hears.said()), (3, None));
        assert_eq!(desk.first().unwrap().name.as_deref(), Some("b"));
        desk.answer(1, Answer::Refused, Shown::All).err().unwrap();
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
        assert!(desk.first().is_none() && desk.answer(*number, Answer::Once, Shown::All).is_err(), "it is not known yet");
        assert!(desk.looked(*number));
        let granted = desk.answer(desk.first().unwrap().number, Answer::Once, Shown::All).ok().unwrap();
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
        let granted = desk.answer(desk.first().unwrap().number, Answer::Once, Shown::All).ok().unwrap();
        desk.news();
        desk.take(said("b", What::Cancel));
        assert!(desk.news().is_empty() && granted.stop.load(Ordering::Relaxed) && granted.hears.said().is_none());
    }

    /// The reading thread waits while the disk is behind, and is let go when it is stopped.
    #[test]
    fn a_fast_program_waits_for_the_disk_but_never_for_good() {
        let desk = Arc::new(Desk::default());
        desk.take(send("a"));
        let granted = desk.answer(desk.first().unwrap().number, Answer::Once, Shown::All).ok().unwrap();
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
        let granted = desk.answer(0, Answer::Once, Shown::All).ok().unwrap();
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
        assert!(desk.answer(0, Answer::Once, Shown::All).is_err());
        assert_eq!(desk.first().unwrap().name.as_deref(), Some("x"), "that one came whole");
    }

    fn names(hears: &Hears, count: usize) -> Vec<Heard> {
        (0..count).map(|_| hears.next().unwrap()).collect()
    }

    fn takes(desk: &Desk, all: impl IntoIterator<Item = Said>) {
        all.into_iter().for_each(|s| { desk.take(s); });
    }

    fn one(id: &str, number: &str, what: &str) -> Said {
        said(id, if what.is_empty() { What::Data { file: number.into(), data: b"x".to_vec(), last: true } } else { What::File(Entry { file: number.into(), name: Some(what.into()), ..Entry::default() }) })
    }

    /// One harmless name is on show, and a crowd comes after the yes.
    #[test]
    fn a_yes_is_for_the_files_that_were_named() {
        let desk = Desk::default();
        takes(&desk, [send("a"), one("a", "1", "photo.png")]);
        let wish = desk.first().unwrap();
        assert_eq!((wish.files, wish.name.as_deref(), wish.shown(wish.request())), (1, Some("photo.png"), Some(Shown::First(1))));
        let granted = desk.answer(wish.number, Answer::Replace, Shown::First(1)).ok().unwrap();
        assert_eq!(granted.held.len(), 1);
        assert!(desk.first().is_none());
        // The one that was named goes on, whatever waits beside it.
        takes(&desk, (2..100).map(|n| one("a", &n.to_string(), "other")).chain([one("a", "2", ""), one("a", "1", ""), said("a", What::Finish)]));
        assert!(matches!(granted.hears.said(), Some(What::Data { file, .. }) if file == "1"));
        assert!(granted.hears.line.try_recv().is_err(), "nothing else is told, not even that it is over");
        let more = desk.first().unwrap();
        assert_eq!((more.number, more.files, more.name.as_deref()), (wish.number, 98, None));
        assert_eq!(more.shown(wish.request()), None, "the answer to the first question is none to the second");
        assert!(desk.answer(more.number, Answer::Once, Shown::All).is_err(), "it does not begin twice");
        assert!(desk.answer_later(more.number, Answer::Once, more.shown(more.request()).unwrap(), Same::Number));
        assert_eq!(names(&granted.hears, 1), [Heard::Same(Same::Number)], "and overwriting was for the first alone");
        assert_eq!(names(&granted.hears, 99).iter().filter(|h| matches!(h, Heard::Said(What::File(_)))).count(), 98);
        assert_eq!((granted.hears.next(), granted.hears.next()), (Some(Heard::Said(What::Finish)), None));
        assert!(desk.first().is_none() && desk.state().held == 0);
    }

    #[test]
    fn a_yes_is_not_for_what_was_named_while_the_question_was_open() {
        let desk = Desk::default();
        takes(&desk, [send("a"), one("a", "1", "x")]);
        let open = desk.first().unwrap().request();
        takes(&desk, [one("a", "2", "y"), one("a", "3", "z")]);
        let now = desk.first().unwrap();
        let granted = desk.answer(now.number, Answer::Once, now.shown(open).unwrap()).ok().unwrap();
        assert_eq!(granted.held.len(), 1);
        let more = desk.first().unwrap();
        assert_eq!((more.files, more.agreed), (2, 1));
        // The same again for the second question.
        takes(&desk, [one("a", "4", "w"), one("a", "4", ""), said("a", What::Finish)]);
        assert!(desk.answer_later(0, Answer::Replace, desk.first().unwrap().shown(more.request()).unwrap(), Same::Replace));
        let last = desk.first().unwrap();
        assert_eq!((last.files, last.name.as_deref(), last.agreed), (1, Some("w"), 3));
        assert_eq!(names(&granted.hears, 3)[0], Heard::Same(Same::Replace));
        assert!(desk.answer_later(0, Answer::Once, Shown::First(1), Same::Number));
        assert_eq!(names(&granted.hears, 4)[3], Heard::Said(What::Finish));
        assert_eq!(desk.state().held, 0);
    }

    #[test]
    fn a_no_to_more_files_keeps_the_first_and_asks_no_more() {
        for answer in [Answer::Refused, Answer::Never] {
            let desk = Desk::default();
            takes(&desk, [send("a"), one("a", "1", "x")]);
            let granted = desk.answer(0, Answer::Once, Shown::First(1)).ok().unwrap();
            takes(&desk, [one("a", "2", "y")]);
            assert!(desk.answer_later(0, answer, Shown::First(1), Same::Number));
            takes(&desk, [one("a", "3", "z"), one("a", "1", ""), said("a", What::Finish)]);
            assert!(desk.first().is_none());
            assert_eq!(names(&granted.hears, 2), [Heard::Refused("2".into()), Heard::Refused("3".into())]);
            assert!(matches!((granted.hears.said(), granted.hears.said(), granted.hears.said()), (Some(What::Data { .. }), Some(What::Finish), None)));
            takes(&desk, [send("b")]);
            assert_eq!(desk.first().is_none(), answer == Answer::Never);
        }
    }

    /// The usual client names nothing before the yes, and is asked about once.
    #[test]
    fn a_yes_without_a_name_is_for_all_of_it() {
        let desk = Desk::default();
        takes(&desk, [send("a")]);
        let wish = desk.first().unwrap();
        assert_eq!(wish.shown(wish.request()), Some(Shown::All));
        let granted = desk.answer(wish.number, Answer::Once, Shown::All).ok().unwrap();
        takes(&desk, [one("a", "1", "x"), one("a", "2", "y"), said("a", What::Finish)]);
        assert!(desk.first().is_none());
        assert!((0..3).all(|_| granted.hears.said().is_some()) && granted.hears.said().is_none());
    }

    /// Files that wait take no more room than those before a first answer, and go with the rest.
    #[test]
    fn more_files_that_wait_are_bounded_and_end_with_their_transfer() {
        let desk = Desk::default();
        takes(&desk, [send("a"), one("a", "1", "x")]);
        let granted = desk.answer(0, Answer::Once, Shown::First(1)).ok().unwrap();
        takes(&desk, [file("a", "1"), one("a", "2", "y")]);
        (0..200).for_each(|_| { desk.take(said("a", What::Data { file: "2".into(), data: vec![7; 1 << 20], last: false })); });
        assert!(granted.stop.load(Ordering::Relaxed) && desk.state().held == 0 && desk.first().is_none());
        takes(&desk, [send("b"), one("b", "1", "x")]);
        desk.answer(1, Answer::Once, Shown::First(1)).ok().unwrap();
        takes(&desk, [one("b", "2", "y")]);
        desk.stop(None);
        assert!(desk.first().is_none() && desk.state().held == 0);
    }

    /// The app never waits for the disk, and a thread that waits hears of a yes.
    #[test]
    fn a_yes_to_more_files_reaches_the_thread_whatever_it_does() {
        let desk = Desk::default();
        takes(&desk, [send("a"), one("a", "1", "x")]);
        let granted = desk.answer(0, Answer::Once, Shown::First(1)).ok().unwrap();
        // Its line is full.
        (0..AHEAD).for_each(|_| { desk.take(one("a", "1", "")); });
        takes(&desk, [one("a", "2", "y")]);
        assert!(desk.answer_later(0, Answer::Once, Shown::First(1), Same::Number));
        assert_eq!(names(&granted.hears, AHEAD + 2).iter().filter(|h| matches!(h, Heard::Said(What::File(_)))).count(), 1);
        let reads = std::thread::spawn(move || names(&granted.hears, 2));
        takes(&desk, [one("a", "3", "z")]);
        assert!(desk.answer_later(0, Answer::Once, Shown::First(1), Same::Number));
        assert_eq!(reads.join().unwrap().len(), 2);
    }
}
