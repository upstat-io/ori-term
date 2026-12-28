//! Windows that come back. While the app runs it keeps a file on what is open, written a
//! little after something changed, so that a crash loses next to nothing. A plain start
//! takes over what those before it left, and nothing if another one still runs.

mod arranged;
pub mod duplicate;
mod folders;
mod left;
mod named;
mod texts;
mod writing;

use crate::app::{App, Signal};
use crate::console::Console;
use crate::control::write_private;
use crate::handover::UNTYPED;
use crate::installed;
use crate::marks;
use crate::offering::Offer;
use crate::pane::Begin;
use crate::placing::{apart, screens};
use crate::quoting::Shell;
use crate::settings::Restore;
use crate::system;
use crate::theme::tab_color;
use crate::titles;
use crate::tmux::Tie;
use crate::window::Window;
use crate::workspace::clean;
use self::arranged::Arranged;
use self::folders::{Answer, Asked};
pub use self::folders::Heard;
use self::writing::{PAUSES, Page, Writing};
use anyhow::{Context, Result};
use ori_config::file::folder;
use ori_mux::title::{Format, Formats};
use ori_mux::{Closed, ContentId, Name, Part, SavedGroup, SavedNode, SavedSession, SavedTab, SavedWindow, Session, Tab, TabColors, TabId, WindowId};
use ori_pty::{Inherited, Spec};
use ori_vt::Terminal;
use ori_vt::unseen::is_unseen;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs::{File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use winit::dpi::LogicalSize;
use winit::event_loop::ActiveEventLoop;

pub fn commands() -> Vec<crate::commands::Declared> {
    named::commands().into_iter().chain(left::commands()).collect()
}

/// From a change until it is written, with all that change meanwhile.
const LATER: Duration = Duration::from_secs(5);
/// The same if only titles changed, which some programs do all day.
const TITLES: Duration = Duration::from_secs(60);
/// What closes within this time of another closes with it. A system that shuts down ends one shell
/// or window after the other, and nobody meant any of them to be gone.
const TOGETHER: Duration = Duration::from_secs(3);
/// The same for several of us, in seconds.
const SAME_END: u64 = 10;

/// What a pane was.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Was {
    #[serde(skip_serializing_if = "is_no_text")]
    pub directory: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The machine it was on, unless this one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub title: String,
    /// What ran in it, as it is typed. It is put at the prompt and not run by itself.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// The shell it was opened for, if the person chose another than the usual. It is started
    /// again only if it is still found among those that are installed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub with: Vec<String>,
    /// Unless the person wrote down that it is to be. Nothing else ever says so.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub run: bool,
    /// The file with what it showed. It is written as a bare name, and lies in the folder
    /// of the file that speaks of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<PathBuf>,
    /// By what its program can be taken up again, if that still runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell: Option<u64>,
    /// How much larger its text was than that of its window.
    #[serde(skip_serializing_if = "is_none")]
    pub text_steps: f32,
    /// Others showed the same program. Without this, one that is written down twice is a mistake.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub beside: bool,
    /// The colours that the person gave its tab, if it is the first there: of the stripe, the
    /// ground and the text. They are kept here since versions that do not know them pass over
    /// them, while one in the tab would cost them all tabs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_background: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_text: Option<String>,
    /// How the title of its tab is put together, if the person said so for that tab: here, and
    /// while it is on another machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tab_title_remote: Option<String>,
    /// The group of its tab, kept in the same way. Tabs of one file with the same number stood
    /// together.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<SavedGroup>,
    /// It took no typing.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub watches: bool,
    /// It talked with tmux, whose windows were shown.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tmux: bool,
    /// What was typed before its program was there. It may be a password, and is in no file.
    #[serde(skip)]
    pub typed: Vec<u8>,
    /// The variables of the start that opened it, if that was another than the app's own. They may
    /// hold secrets too.
    #[serde(skip)]
    pub inherited: Option<Arc<Inherited>>,
}

/// The most of that, in bytes. What a terminal of the system keeps of a line until a shell reads.
const TYPED: usize = 4096;

impl Was {
    /// Keeps what is typed if there is room, all of it or nothing.
    pub fn keep(&mut self, typed: &[u8]) -> bool {
        let fits = self.typed.len() + typed.len() <= TYPED;
        if fits {
            self.typed.extend(typed);
        }
        fits
    }
}

/// A file of text cannot hold a folder whose name is none, and would not be written at all.
fn is_no_text(folder: &Option<PathBuf>) -> bool {
    folder.as_ref().is_none_or(|f| f.to_str().is_none())
}

fn is_none(steps: &f32) -> bool {
    *steps == 0.0
}

/// How a window looked. A size only if the window chose it.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<(f64, f64)>,
    /// The same for its corner, in pixels, where the system tells.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<(i32, i32)>,
    pub maximized: bool,
    pub full_screen: bool,
    /// Unless it is that of the settings.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_size: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// When the app ended in good order, in seconds since 1970.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<u64>,
    session: SavedSession<Was>,
    /// Of each window, in the same order.
    #[serde(default)]
    looks: Vec<Look>,
    /// What the person closed a short while before, and can bring back with its programs. Versions
    /// that do not know it pass over it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shut: Vec<KeptShut>,
}

/// One closing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct KeptShut {
    /// Whether it was a whole window, and comes back as one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    window: bool,
    /// Its tabs, in one window.
    session: SavedSession<Was>,
}

impl KeptShut {
    /// Without the panes of which this is not said. None if that is all of them.
    fn only(mut self, goes_on: impl FnMut(&Was) -> bool) -> Option<Self> {
        let go_on: Vec<bool> = self.session.contents().into_iter().map(goes_on).collect();
        if go_on.contains(&false) {
            let mut each = go_on.iter();
            self.session = left::thinned(self.session, &mut |was| each.next().is_some_and(|goes| *goes).then_some(was));
        }
        (!self.session.windows.is_empty()).then_some(self)
    }
}

/// Another machine numbers its own.
fn shell_here(was: &Was) -> Option<u64> {
    was.shell.filter(|_| was.host.is_none())
}

impl Kept {
    fn panes(&self) -> usize {
        self.session.contents().len()
    }

    /// Every pane, open or closed.
    fn everything(&self) -> impl Iterator<Item = &Was> {
        self.session.contents().into_iter().chain(self.shut.iter().flat_map(|shut| shut.session.contents()))
    }

    fn map(mut self, mut with: impl FnMut(Was) -> Was) -> Self {
        self.session = self.session.map(&mut with);
        self.shut = self.shut.into_iter().map(|shut| KeptShut { session: shut.session.map(&mut with), ..shut }).collect();
        self
    }

    /// The files with text that it speaks of.
    fn texts(&self) -> Vec<PathBuf> {
        self.everything().filter_map(|was| was.text.clone()).collect()
    }

    /// The programs in its windows.
    fn shells(&self) -> Vec<u64> {
        self.session.contents().into_iter().filter_map(shell_here).collect()
    }

    /// Those of what was closed.
    fn shut_shells(&self) -> Vec<u64> {
        self.shut.iter().flat_map(|shut| shut.session.contents()).filter_map(shell_here).collect()
    }

    /// The files with text that are there, each with the shell that printed it.
    fn printed(&self) -> Vec<(u64, PathBuf)> {
        let own = self.everything().filter(|was| was.host.is_none());
        own.filter_map(|was| Some((was.shell?, was.text.clone().filter(|t| t.is_file())?))).collect()
    }

    /// Finds the texts of its panes in files that were written before it, the oldest first.
    /// Another's lines in a pane would be worse than none, so whatever is in doubt gets none.
    fn with_texts(self, files: &[&Self]) -> Self {
        let shells = self.shells();
        // Each run names its texts anew, so a name counts only in the file of the same run.
        let same = files.iter().rev().find(|f| f.shells().iter().any(|s| shells.contains(s)));
        let asleep = |was: &Was| {
            let name = was.text.as_deref()?.file_name()?;
            let mut named = same?.session.contents().into_iter().filter(|w| w.text.as_deref().and_then(Path::file_name) == Some(name));
            let one = named.next().filter(|w| w.shell.is_none() && named.next().is_none())?;
            // None of this changes while it sleeps.
            let is_it = (&one.host, &one.directory, &one.title, &one.command) == (&was.host, &was.directory, &was.title, &was.command);
            one.text.clone().filter(|_| is_it)
        };
        let printed = |shell| files.iter().rev().find_map(|f| f.printed().into_iter().find(|(s, _)| *s == shell)).map(|(_, text)| text);
        self.map(|was| {
            let text = match was.shell {
                None => asleep(&was),
                Some(shell) if was.host.is_none() => printed(shell),
                Some(_) => None,
            };
            Was { text, ..was }
        })
    }

    /// Whether a program of it is not among these.
    fn has_others_than(&self, left: &[u64]) -> bool {
        self.shells().iter().any(|s| !left.contains(s))
    }

    /// Without the panes whose programs are not among these. Another shell in such a pane would
    /// stand beside it once its own is back.
    fn only_with(self, left: &[u64]) -> Self {
        if !self.has_others_than(left) {
            return self;
        }
        let mut known = |was: Was| (was.host.is_some() || was.shell.is_none_or(|s| left.contains(&s))).then_some(was);
        let looks = self.looks.into_iter().chain(std::iter::repeat(Look::default()));
        let (mut windows, mut its) = (Vec::new(), Vec::new());
        for (window, look) in self.session.windows.into_iter().zip(looks) {
            let thinned = left::thinned(SavedSession { windows: vec![window] }, &mut known);
            its.extend(thinned.windows.iter().map(|_| look));
            windows.extend(thinned.windows);
        }
        Self { ended: self.ended, session: SavedSession { windows }, looks: its, shut: self.shut }
    }

    /// Without the windows that have one of these programs. None if that is all of them.
    fn without(mut self, known: &[u64]) -> Option<Self> {
        self.looks.resize(self.session.windows.len(), Look::default());
        let all = std::mem::take(&mut self.session.windows).into_iter().zip(std::mem::take(&mut self.looks));
        for (window, look) in all {
            let alone = Self { ended: None, session: SavedSession { windows: vec![window] }, looks: vec![look], shut: vec![] };
            if !alone.shells().iter().any(|s| known.contains(s)) {
                self = self.join(alone);
            }
        }
        (!self.session.windows.is_empty()).then_some(self)
    }

    fn join(mut self, other: Self) -> Self {
        self.looks.resize(self.session.windows.len(), Look::default());
        self.session.windows.extend(other.session.windows);
        self.looks.extend(other.looks);
        self.shut.extend(other.shut);
        self
    }
}

/// The names in a file are held to what one that is given now is held to, for the file may be
/// someone else's.
fn clean_names(mut session: SavedSession<Was>) -> SavedSession<Was> {
    let held = |name: String| Some(clean(&name)).filter(|n| !n.is_empty());
    for tab in session.windows.iter_mut().flat_map(|w| &mut w.tabs) {
        tab.name = tab.name.take().and_then(held);
        tab.floats.iter_mut().for_each(|f| f.name = f.name.take().and_then(held));
        for (_, name) in &mut tab.names {
            *name = name.take().and_then(|name| match name {
                Name::Given(name) => held(name).map(Name::Given),
                Name::Auto { auto } => held(auto).map(|auto| Name::Auto { auto }),
            });
        }
    }
    let grouped = |group: SavedGroup| SavedGroup { name: clean(&group.name), color: group.color.as_deref().and_then(tab_color), ..group };
    session.map(|was| Was { title: clean(&was.title), group: was.group.map(grouped), ..was })
}

/// What was found of those that ran before, and the files that go once it is taken over.
#[derive(Debug, Default)]
struct Found {
    kept: Option<Kept>,
    files: Vec<PathBuf>,
    /// Files that stay for another start, as nobody knows whether their programs still run.
    waiting: Vec<PathBuf>,
    problem: Option<String>,
}

/// The file beside another that is held for as long as its owner runs.
fn lock(file: &Path) -> PathBuf {
    file.with_extension("lock")
}

fn seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Looks through a folder for what was left. While anyone runs no window is taken from there, unless
/// the person asked for the rest, without those that were taken before. `fresh` is what the owner of the programs knows of windows
/// that were cut off, which is newer than what they had written down. Only their texts are in
/// the files, and come from there even while anyone runs.
fn find(folder: &Path, rest: Option<&[PathBuf]>, fresh: Vec<Kept>) -> Found {
    find_beside(folder, rest, fresh, None)
}

/// The same while somebody who may have programs does not answer. `left` are those of the others.
/// Windows that were cut off with any other program may still have it, so they wait. If the app
/// ended in good order, so did the programs that its file speaks of.
fn find_beside(folder: &Path, rest: Option<&[PathBuf]>, fresh: Vec<Kept>, left: Option<&[u64]>) -> Found {
    let waits = |kept: &Kept| kept.ended.is_none() && left.is_some_and(|left| kept.has_others_than(left));
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    let is_held = |held: &PathBuf| File::open(held).is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock)));
    let runs = rest.is_none() && files.iter().filter(|f| f.extension().is_some_and(|e| e == "lock")).any(is_held);
    if runs && fresh.is_empty() {
        return Found::default();
    }
    files.retain(|f| rest.is_none_or(|taken| !is_held(&lock(f)) && !taken.contains(f)));
    let mut found = Found::default();
    // A file from just before a closing has its programs too, and is as old.
    let known: Vec<u64> = fresh.iter().flat_map(|kept| [kept.shells(), kept.shut_shells()].concat()).collect();
    let mut read_all = Vec::new();
    for file in files.into_iter().filter(|f| f.extension().is_some_and(|e| e == "json")) {
        let read = std::fs::read(&file).map_err(|e| e.to_string()).and_then(|text| serde_json::from_slice::<Kept>(&text).map_err(|e| e.to_string()));
        match read {
            Ok(kept) => {
                let place = |was: Was| Was { text: was.text.as_deref().and_then(Path::file_name).map(|n| texts::folder(&file).join(n)), ..was };
                let kept = kept.map(place);
                read_all.push((file, kept));
            }
            Err(_) if runs => {}
            // It is left for the person to look at, but not found again.
            Err(why) => {
                let _ = std::fs::rename(&file, file.with_extension("unread"));
                found.problem = Some(format!("Could not read saved windows from {}: {why}", file.with_extension("unread").display()));
            }
        }
    }
    // What belongs to one that runs stays with it.
    let free: Vec<bool> = read_all.iter().map(|(file, _)| !runs || !is_held(&lock(file))).collect();
    let texts: Vec<&Kept> = read_all.iter().zip(&free).filter(|(_, free)| **free).map(|((_, kept), _)| kept).collect();
    let fresh: Vec<Kept> = fresh.into_iter().map(|kept| kept.with_texts(&texts)).collect();
    let mut all = Vec::new();
    for (at, (file, kept)) in read_all.iter().enumerate() {
        if waits(kept) {
            found.waiting.push(file.clone());
            continue;
        }
        let is_known = kept.shells().iter().any(|s| known.contains(s));
        // A shell that nobody told of may be in a window of one that runs, and its text is
        // safe only once a newer file has it.
        let is_safe = |(shell, _): &(u64, PathBuf)| known.contains(shell) || read_all[at + 1..].iter().any(|(_, k)| k.printed().iter().any(|(s, _)| s == shell));
        if !runs || free[at] && is_known && kept.printed().iter().all(is_safe) {
            found.files.push(file.clone());
        }
        if !runs && !is_known {
            all.push(kept.clone());
        } else if !runs && kept.ended.is_some() {
            // Some of its windows were left with their programs. The others closed with them, and
            // stand nowhere else.
            all.extend(kept.clone().without(&known));
        }
    }
    // Of those that ended in good order, only the last: the person closed the others and
    // went on. One that did not end so was cut off, whenever that was.
    let last = all.iter().filter_map(|k| k.ended).max();
    all.retain(|k| k.ended.is_none_or(|e| last.is_some_and(|l| l - e <= SAME_END)));
    all.sort_by_key(|k| std::cmp::Reverse(k.ended.unwrap_or(u64::MAX)));
    found.kept = fresh.into_iter().chain(all).reduce(Kept::join);
    found
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Writes {
    Nothing,
    /// With the texts as they were gathered last.
    Layout,
    All,
}

/// Writes down what is open.
pub struct Keeper {
    folder: PathBuf,
    /// The folder above it was there once in this run. It holds all that the app keeps, and nobody
    /// makes it a second time: if it is gone, the app was removed while it ran.
    founded: bool,
    /// Our file, and what is held for it.
    own: Option<(PathBuf, File)>,
    written: String,
    writing: Writing,
    /// The files of others that go with the next writing.
    old: Vec<PathBuf>,
    /// All of them so far, and those that wait for another start. They may still be there for a while.
    taken: Vec<PathBuf>,
    due: Option<Instant>,
    /// The same without the texts, which are most of the work.
    layout: Option<Instant>,
    arranged: Arranged,
    /// Since when the owners of the programs are to hear how the windows are, and what they
    /// heard last.
    tell: Option<Instant>,
    told: String,
    /// How long after another failure to have a file of our own it is tried again.
    pause: Duration,
    /// How it was before something closed, and when something last did.
    before: Option<(Instant, Kept)>,
    /// How it was when all windows began to go, and some to leave their programs running.
    whole: Option<(Instant, Kept)>,
    texts: texts::Texts,
    /// How the windows of last time looked that are still to be made.
    looks: HashMap<WindowId, Look>,
    /// The folders that panes in sight wait for, with what they answered.
    folders: HashMap<PathBuf, Option<Answer>>,
    /// Those that were asked, until somebody needs the answers.
    asked: Vec<Asked>,
    /// The workspaces that windows were opened from or saved as.
    named: HashMap<WindowId, String>,
}

impl Keeper {
    /// Has the folder above this one made, for all others that keep something there too.
    pub fn new(folder: PathBuf) -> Self {
        let founded = found(&folder).is_ok();
        Self { folder, founded, own: None, written: String::new(), writing: Writing::default(), old: Vec::new(), taken: Vec::new(), due: None, layout: None, arranged: Arranged::default(), tell: None, told: String::new(), pause: PAUSES[0], before: None, whole: None, texts: texts::Texts::default(), looks: HashMap::new(), folders: HashMap::new(), asked: Vec::new(), named: HashMap::new() }
    }

    pub fn due(&self) -> Option<Instant> {
        self.due.into_iter().chain(self.layout).chain(self.tell).min()
    }

    /// Marks that the owners of the programs are to hear how the windows are.
    fn tell(&mut self) {
        self.tell.get_or_insert_with(Instant::now);
    }

    /// Marks that how the windows are is to be written down at once.
    fn arrange(&mut self) {
        self.layout.get_or_insert_with(Instant::now);
    }

    /// Whether to tell them, and what to write down too. Until something is marked again,
    /// neither is due any more.
    fn take_due(&mut self, now: Instant) -> (bool, Writes) {
        let texts = self.due.take_if(|d| *d <= now).is_some();
        let writes = match self.layout.take() {
            _ if texts => Writes::All,
            Some(_) => Writes::Layout,
            None => Writes::Nothing,
        };
        (self.tell.take().is_some() || writes != Writes::Nothing, writes)
    }

    /// Our file, or none if all that the app keeps was taken away.
    fn own(&mut self) -> Result<Option<PathBuf>> {
        if let Some((path, _)) = &self.own {
            return Ok(Some(path.clone()));
        }
        if !self.founded {
            found(&self.folder)?;
            self.founded = true;
        }
        if !folder(&self.folder)? {
            return Ok(None);
        }
        let since = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let path = self.folder.join(format!("{since}-{}.json", std::process::id()));
        let held = File::create_new(lock(&path))?;
        held.lock()?;
        self.own = Some((path.clone(), held));
        Ok(Some(path))
    }

    /// Writes it if it is not as it was written last, and says whether it does. The files of
    /// others go after that. What cannot be written now is written once it can be.
    fn write(&mut self, kept: &Kept, old: Vec<PathBuf>) -> Result<bool> {
        self.taken.extend(old.iter().cloned());
        self.old.extend(old);
        let text = serde_json::to_string_pretty(kept)?;
        if text == self.written && self.old.is_empty() && self.texts.fresh.is_empty() {
            return Ok(false);
        }
        let path = match self.own() {
            Ok(Some(path)) => path,
            Ok(None) => {
                self.texts.fresh.clear();
                return Ok(false);
            }
            Err(why) => {
                self.due = Some(Instant::now() + self.pause);
                let told = self.pause > PAUSES[0];
                self.pause = (self.pause * 2).min(PAUSES[1]);
                // Once is enough to say so.
                return if told { Ok(false) } else { Err(why.context("Could not save open windows and tabs, so they will not reopen next time")) };
            }
        };
        self.pause = PAUSES[0];
        let page = Page { text: text.clone(), fresh: std::mem::take(&mut self.texts.fresh), named: kept.texts(), old: std::mem::take(&mut self.old) };
        self.writing.put(path, page)?;
        self.written = text;
        Ok(true)
    }

    /// The last word, before the app is gone.
    fn end(&mut self, kept: Option<Kept>) -> Result<()> {
        let Some(mut kept) = kept else {
            self.writing.end(false);
            self.own.take().into_iter().for_each(|(path, held)| {
                drop(held);
                forget(&path);
            });
            return Ok(());
        };
        kept.ended = Some(seconds());
        let result = self.write(&kept, Vec::new());
        self.writing.end(true);
        if let Some((path, held)) = self.own.take() {
            drop(held);
            let _ = std::fs::remove_file(lock(&path));
        }
        result.map(drop)
    }
}

/// Makes the folder above another.
fn found(folder: &Path) -> std::io::Result<()> {
    folder.parent().map_or(Ok(()), std::fs::create_dir_all)
}

fn forget(file: &Path) {
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_file(lock(file));
    let _ = std::fs::remove_dir_all(texts::folder(file));
}

/// Has a place for each program that was left: one that was written down nowhere gets a tab.
/// Panes whose programs are gone start anew, as after any end. What was closed is there only as
/// far as its programs are.
fn with_all(kept: Option<Kept>, left: &[u64]) -> Option<Kept> {
    let mut known = Vec::new();
    let mut kept = kept.map(|mut kept| {
        // Two windows may have written down the same one.
        let mut taken = |was: &Was| {
            let shell = was.shell.filter(|s| left.contains(s) && (was.beside || !known.contains(s)));
            known.extend(shell);
            shell
        };
        kept.session = kept.session.map(|was| if was.host.is_some() { was } else { Was { shell: taken(&was), ..was } });
        kept.shut = kept.shut.into_iter().filter_map(|shut| shut.only(|was| was.host.is_none() && taken(was).is_some())).collect();
        // With no window to bring it back to, it is all that there is to come back to.
        if kept.session.windows.is_empty() {
            kept.session.windows.extend(kept.shut.drain(..).flat_map(|shut| shut.session.windows));
        }
        kept
    });
    let tab = |shell| SavedTab { root: SavedNode::Pane(Was { shell: Some(shell), ..Was::default() }), floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] };
    let lost: Vec<_> = left.iter().copied().filter(|s| !known.contains(s)).map(tab).collect();
    if !lost.is_empty() {
        let windows = &mut kept.get_or_insert_with(|| Kept { ended: None, session: SavedSession { windows: vec![] }, looks: vec![], shut: vec![] }).session.windows;
        match windows.first_mut() {
            Some(first) => first.tabs.extend(lost),
            None => windows.push(SavedWindow { tabs: lost, recent: vec![] }),
        }
    }
    kept
}

/// Words as they are typed at the prompt of this shell. None if they would not be the same there.
fn typed(words: &[String], shell: Shell) -> Option<String> {
    shell.line(words).filter(|(_, changed)| !changed).map(|(line, _)| line)
}

impl Look {
    pub fn of(window: &Window, text_size: f32) -> Self {
        let (handle, scale) = (&window.handle, window.handle.scale_factor());
        let (maximized, full_screen) = (handle.is_maximized(), handle.fullscreen().is_some());
        let size: LogicalSize<f64> = window.size.to_logical(scale);
        let free = !maximized && !full_screen;
        Self {
            size: free.then_some((size.width.round(), size.height.round())),
            place: if free && !system::is_minimized(handle) { handle.outer_position().ok().map(Into::into) } else { None },
            maximized,
            full_screen,
            text_size: Some(window.font_size).filter(|s| *s != text_size),
        }
    }

    /// Where the window stood and how large it was, unless it filled the screen.
    fn free_place(&mut self) -> Option<(&mut (i32, i32), LogicalSize<f64>)> {
        let (width, height) = self.size.filter(|_| !self.maximized && !self.full_screen)?;
        Some((self.place.as_mut()?, LogicalSize::new(width, height)))
    }

    /// The look for the next window. One that filled the screen says nothing of the size and place
    /// it goes back to, so those are of the one before it.
    fn after(self, before: Option<Self>) -> Self {
        let before = before.unwrap_or_default();
        Self { size: self.size.or(before.size), place: self.place.or(before.place), text_size: None, ..self }
    }
}

/// The command at the prompt that runs, as the shell marked it. None if part of it cannot be seen,
/// as the person is to know what stands there before pressing Enter.
fn running(terminal: &Terminal) -> Option<String> {
    terminal.runs_command().then(|| marks::running(terminal))?.filter(|c| !c.chars().any(is_unseen))
}

/// A pane as a file has it. What ran once because a file said so does not do so again by itself.
fn written(was: Was, text: Option<PathBuf>, (colors, formats): (TabColors, Formats), group: Option<SavedGroup>) -> Was {
    Was { run: false, text, group, ..was }.wearing(colors).called_by(&formats)
}

impl Was {
    fn wearing(self, TabColors { stripe, back, text }: TabColors) -> Self {
        Self { tab_color: stripe, tab_background: back, tab_text: text, ..self }
    }

    fn take_colors(&mut self) -> TabColors {
        TabColors { stripe: self.tab_color.take(), back: self.tab_background.take(), text: self.tab_text.take() }
    }

    fn called_by(self, formats: &Formats) -> Self {
        let text = |format: &Format| Some(format.text().to_string()).filter(|t| !t.is_empty());
        Self { tab_title: text(&formats.local), tab_title_remote: text(&formats.remote), ..self }
    }

    fn take_formats(&mut self) -> Formats {
        Formats { local: titles::from_file(self.tab_title.take()), remote: titles::from_file(self.tab_title_remote.take()) }
    }

    /// What there is to say of it in a title that a format makes. Nobody knows what runs in it.
    pub fn known(&self) -> titles::Pane<'_> {
        titles::Pane { host: self.host.as_deref(), directory: self.directory.as_deref().map(Path::to_string_lossy), title: &self.title, profile: self.profile.as_deref(), ..titles::Pane::default() }
    }
}

impl App {
    fn keeps(&self) -> bool {
        self.settings.now.restore != Restore::Nothing
    }

    /// What there is to say of a pane, whether its shell has started or not.
    pub fn was(&self, content: ContentId) -> Was {
        if let Some(was) = self.asleep.get(&content) {
            return was.clone();
        }
        let Some(console) = self.consoles.get(&content) else { return Was::default() };
        Was { tab_color: None, tab_background: None, tab_text: None, tab_title: None, tab_title_remote: None, group: None, beside: console.pane.common().is_some(), watches: console.pane.watches(), tmux: matches!(console.tmux, Some(Tie::Gateway { .. })), directory: console.whereabouts(), profile: console.profile.clone(), title: console.title().into(), command: self.work_of(content, console), text_steps: console.steps, with: self.chosen_shell(console), run: false, text: None, shell: console.pane.number(), host: self.hosts.of(content).map(String::from), typed: Vec::new(), inherited: console.inherited.clone() }
    }

    /// What was opened with a pane instead of a shell, or runs at its prompt.
    fn work_of(&self, content: ContentId, console: &Console) -> String {
        let runs = || console.pane.with(running);
        // Text that breaks a line would run what stands before that. A space in front keeps
        // a command out of the history of a shell, and so out of here.
        let opened = |command: &[String]| typed(command, self.shell_after(content, console)).unwrap_or_default();
        self.opened_with(console).map(opened).or_else(runs).filter(|c| !c.chars().any(char::is_control) && !c.starts_with(' ')).unwrap_or_default()
    }

    /// The shell that a pane has when it is back, which reads what is typed there.
    fn shell_after(&self, content: ContentId, console: &Console) -> Shell {
        // The one on another machine is known to nobody here.
        if self.hosts.of(content).is_some() { Shell::Other } else { Shell::of(&self.settings.profile(&self.registry, console.profile.as_deref()).command) }
    }

    /// What was opened with a pane instead of a shell.
    fn opened_with<'a>(&self, console: &'a Console) -> Option<&'a [String]> {
        let usual = self.settings.profile(&self.registry, console.profile.as_deref()).command;
        Some(&console.command).filter(|c| **c != usual && !installed::is_shell(c)).map(Vec::as_slice)
    }

    /// Which shell was opened with a pane, unless it is the one it would have anyway.
    pub fn chosen_shell(&self, console: &Console) -> Vec<String> {
        let usual = self.settings.profile(&self.registry, console.profile.as_deref()).command;
        Some(&console.command).filter(|c| **c != usual && installed::is_shell(c)).cloned().unwrap_or_default()
    }

    /// How the windows are that are meant.
    fn kept_of(&self, meant: impl Fn(WindowId) -> bool) -> Kept {
        let look = |w: &ori_mux::Window| self.windows.iter().find(|o| o.id == w.id()).map_or_else(Look::default, |o| Look::of(o, self.settings.now.text_size));
        // Its windows come back with tmux.
        let own = self.without_tmux();
        let windows: Vec<_> = own.windows().iter().filter(|w| meant(w.id())).collect();
        let mut session = SavedSession::from(&own);
        let mut all = own.windows().iter();
        session.windows.retain(|_| all.next().is_some_and(|w| meant(w.id())));
        Kept { ended: None, session: self.described(&own, session), looks: windows.into_iter().map(look).collect(), shut: Vec::new() }
    }

    /// Windows of a session, with what a file says of their panes.
    fn described(&self, of: &Session, windows: SavedSession<ContentId>) -> SavedSession<Was> {
        let looks = |t: &Tab| Some((t.panes().first()?.content, (t.colors().clone(), t.formats().clone())));
        let mut its: HashMap<_, _> = of.windows().iter().flat_map(|w| w.tabs()).filter(|t| *t.colors() != TabColors::default() || !t.formats().is_empty()).filter_map(looks).collect();
        let mut groups: HashMap<_, _> = of.saved_groups().into_iter().collect();
        windows.map(|content| written(self.was(content), self.keeper.texts.of(content), its.remove(&content).unwrap_or_default(), groups.remove(&content)))
    }

    /// What was closed, as far as a program of it could run on without the app.
    fn kept_shut(&self) -> Vec<KeptShut> {
        let goes_on = |c: ContentId| self.can_go_on(c) && self.hosts.of(c).is_none();
        let one = |(closed, last): (&[Closed], Option<TabId>)| {
            let mut alone = self.session.alone(closed).ok()?;
            if let Some(tab) = last {
                alone.focus_tab(tab).ok()?;
            }
            Some(KeptShut { window: closed.first()?.is_window(), session: self.described(&alone, SavedSession::from(&alone)) })
        };
        self.shut.going_on().filter(|(closed, _)| closed.iter().flat_map(Closed::panes).any(|p| goes_on(p.content))).filter_map(one).collect()
    }

    /// How all are that a start brings back. The one that drops down waits for its key.
    fn kept(&mut self) -> Kept {
        self.gather_texts();
        self.kept_now()
    }

    /// The same with the texts as they were gathered last.
    fn kept_now(&self) -> Kept {
        let dropdown = self.dropdown.window;
        Kept { shut: self.kept_shut(), ..self.kept_of(|w| Some(w) != dropdown) }
    }

    /// Something is not as it was written down.
    pub fn changed(&mut self) {
        if self.keeps() || self.settings.now.outlive {
            // One that failed may be due much later.
            let soon = Instant::now() + LATER;
            self.keeper.due = Some(self.keeper.due.map_or(soon, |d| d.min(soon)));
        }
    }

    /// The session changed. Here it is decided when that is written down: at once what a person
    /// arranged, and all else a little later.
    pub fn session_changed(&mut self) {
        self.changed();
        if self.keeps() && self.keeper.arranged.differs(&self.session, self.carrying.is_on()) {
            self.arranged();
        }
    }

    /// What a person arranged on purpose is written in the next turn of the event loop, so that not
    /// even a crash takes it from them. Said from elsewhere only where the session cannot tell: that
    /// they closed something themselves, and that they let go of what they dragged.
    pub fn arranged(&mut self) {
        if self.keeps() {
            self.keeper.arrange();
        }
    }

    /// Only what a title says is not as it was written down. Programs show how far they are
    /// there, so that waits for something else, but not for long.
    pub fn retitled(&mut self) {
        if self.settings.now.restore == Restore::Text {
            // What was printed since goes with it.
            self.changed();
        } else if (self.keeps() || self.settings.now.outlive) && self.keeper.due.is_none() {
            self.keeper.due = Some(Instant::now() + TITLES);
        }
    }

    pub fn keep_in_time(&mut self) {
        let (tells, writes) = self.keeper.take_due(Instant::now());
        if !tells || !self.is_worth_keeping() {
            return;
        }
        let writes = if self.keeps() { writes } else { Writes::Nothing };
        // Texts are gathered only for the file, as they are the most of the work.
        let kept = if writes == Writes::All { self.kept() } else { self.kept_now() };
        self.tell_owners(&kept);
        if writes != Writes::Nothing {
            let result = self.keeper.write(&kept, Vec::new());
            self.note(result.map(drop));
        }
    }

    /// Lets the owner of the programs know where each of them is, as the app may be cut off
    /// before it next writes that down. That is done in the next turn of the event loop, once
    /// for all that changes in this one.
    pub fn tell_where(&mut self) {
        self.keeper.tell();
    }

    fn tell_owners(&mut self, kept: &Kept) {
        if self.consoles.values().all(|c| c.pane.number().is_none()) {
            return;
        }
        if let Ok(text) = serde_json::to_string(kept)
            && text != self.keeper.told
        {
            self.host.keep(&text);
            self.keeper.told = text;
        }
        self.hosts.keep(|name| serde_json::to_string(&kept.seen_from(name)?).ok());
    }

    /// A window opened for one command is not what anyone comes back to.
    fn is_worth_keeping(&self) -> bool {
        let mut panes = self.session.panes().filter(|(_, s)| !self.dropdown.is(s.window));
        let first = panes.next().map(|p| p.0.content);
        first.is_some_and(|c| panes.next().is_some() || self.options.spec.command.is_empty() || self.consoles.get(&c).is_none_or(|c| c.command != self.options.spec.command))
    }

    /// Something is about to close.
    pub fn closes(&mut self) {
        if !self.keeps() {
            return;
        }
        let now = Instant::now();
        match &mut self.keeper.before {
            Some((last, _)) if now - *last <= TOGETHER => *last = now,
            _ => {
                let kept = if self.is_worth_keeping() { Some(self.kept()) } else { None };
                self.keeper.before = kept.map(|k| (now, k));
            }
        }
        self.keeper.due = Some(now + LATER);
    }

    /// A window is about to go whose programs run on. They end with the computer, and nobody but the
    /// file knows then how it was. `all` says that every other window goes as well.
    pub fn closes_running(&mut self, all: bool) {
        self.closes();
        let now = Instant::now();
        if !all || !self.keeps() || self.keeper.whole.as_ref().is_some_and(|(first, _)| now - *first <= TOGETHER) {
            return;
        }
        self.keeper.whole = self.is_worth_keeping().then(|| (now, self.kept()));
    }

    /// A shell is about to go with its pane. The last one that the person ended themselves
    /// leaves nothing to come back to.
    pub fn shell_ends(&mut self, killed: bool) {
        self.closes();
        if !killed && self.keeper.before.as_ref().is_some_and(|b| b.1.panes() == 1) {
            self.keeper.before = None;
        }
    }

    /// The app ends.
    pub fn keep_last(&mut self) {
        let last = self.windows.iter().filter(|w| !self.dropdown.is(w.id)).max_by_key(|w| w.focused);
        if self.settings.now.remember && let Some(look) = last.map(|w| Look::of(w, self.settings.now.text_size)) {
            self.remember_look(look);
        }
        let left = self.session.windows().iter().all(|w| self.dropdown.is(w.id()));
        let whole = self.keeper.whole.take().filter(|(first, _)| first.elapsed() <= TOGETHER);
        let kept = if !self.keeps() {
            None
        } else if let Some((_, whole)) = whole {
            Some(whole)
        } else if left {
            self.keeper.before.take().map(|b| b.1)
        } else if self.is_worth_keeping() {
            Some(self.kept())
        } else {
            None
        };
        // Those on other machines end now, and have to be started anew. What was closed ends for good.
        let kept = kept.map(|kept| Kept { shut: Vec::new(), session: kept.session.map(|was| Was { shell: was.shell.filter(|_| was.host.is_none()), ..was }), ..kept });
        let result = self.keeper.end(kept);
        self.note(result);
    }

    /// Opens what was open when the app ended. False if there is nothing, or the person
    /// asked for something else.
    pub fn come_back(&mut self, event_loop: &ActiveEventLoop) -> Result<bool> {
        if !self.is_plain() {
            return Ok(false);
        }
        if !self.keeps() && !self.settings.now.outlive {
            self.sweep_edited();
            return Ok(false);
        }
        // Those that were cut off left their programs.
        let left = self.host.left();
        let fresh = if left.is_empty() { Vec::new() } else { self.host.kept() };
        let known = self.host.is_silent().then_some(&left[..]);
        let fresh = fresh.iter().filter_map(|text| serde_json::from_slice::<Kept>(text.as_bytes()).ok());
        let fresh: Vec<Kept> = match known {
            Some(known) => fresh.map(|kept| kept.only_with(known)).collect(),
            None => fresh.collect(),
        };
        let Found { kept, files, waiting, problem } = if self.keeps() { find_beside(&self.keeper.folder, None, fresh, known) } else { Found { kept: fresh.into_iter().reduce(Kept::join), ..Found::default() } };
        self.keeper.taken.extend(waiting);
        if let Some(problem) = problem {
            self.fail(problem);
        }
        let Some(kept) = with_all(kept, &left) else {
            self.sweep_edited();
            return Ok(false);
        };
        if let Err(why) = self.take_up(event_loop, kept) {
            self.fail(format!("Could not reopen previous windows: {why:#}"));
            return Ok(false);
        }
        if self.keeps() {
            let kept = self.kept();
            let result = self.keeper.write(&kept, files);
            self.note(result.map(drop));
        }
        self.sweep_edited();
        Ok(!self.session.windows().is_empty())
    }

    /// Has a place for every pane, none of which has a shell yet.
    fn put_to_sleep(&mut self, session: SavedSession<Was>) -> SavedSession<ContentId> {
        let wanted = self.settings.now.restore == Restore::Text;
        let own = if wanted { self.keeper.own().ok().flatten() } else { None };
        clean_names(session).map(|was| {
            self.opened += 1;
            let content = ContentId(self.opened);
            let text = was.text.as_ref().zip(own.as_ref()).and_then(|(text, own)| self.keeper.texts.take(text, own, content));
            self.asleep.insert(content, Was { text, ..was });
            content
        })
    }

    /// Has no window come back exactly where another one is. That is settled before any is made, as
    /// X11 does not say at once where a new one is.
    fn set_apart(&self, event_loop: &ActiveEventLoop, looks: &mut [Look]) {
        // Wayland tells of no first screen, and takes no wish for a place.
        if event_loop.primary_monitor().is_none() {
            return;
        }
        let fills = |w: &Window| w.handle.is_maximized() || w.handle.fullscreen().is_some();
        let open = self.windows.iter().filter(|w| !self.dropdown.is(w.id) && !fills(w)).filter_map(|w| w.handle.outer_position().ok()).map(Into::into).collect();
        let all: Vec<_> = event_loop.available_monitors().collect();
        apart(looks.iter_mut().filter_map(Look::free_place), open, &screens(event_loop), system::BAR, |at| system::free_of(&all[at]));
    }

    /// Opens windows as they were, before those that are open.
    fn take_up(&mut self, event_loop: &ActiveEventLoop, mut kept: Kept) -> Result<Vec<WindowId>> {
        self.set_apart(event_loop, &mut kept.looks);
        let saved = self.put_to_sleep(kept.session);
        let new = match self.session.open_windows(saved) {
            Ok(new) => new,
            Err(why) => {
                let live: Vec<_> = self.session.panes().map(|(p, _)| p.content).chain(self.shut.alive()).collect();
                self.asleep.retain(|id, _| live.contains(id));
                return Err(why.into());
            }
        };
        self.group_again();
        self.keeper.looks.extend(new.iter().copied().zip(kept.looks));
        // They answer while the windows are made.
        let shown = self.session.windows().iter().flat_map(|w| w.active().panes()).filter_map(|p| self.asleep.get(&p.content));
        let wanted: Vec<_> = shown.filter(|was| was.shell.is_none()).filter_map(wanted).collect();
        self.ask_folders(wanted);
        self.make_windows(event_loop)?;
        self.settle(event_loop);
        for shut in kept.shut {
            self.shut_again(event_loop, shut);
        }
        Ok(new)
    }

    /// Has what was closed before a crash wait again for whoever wants it back. It is never seen
    /// meanwhile: it gets no window, and the room for its programs is that of one that is there.
    fn shut_again(&mut self, event_loop: &ActiveEventLoop, KeptShut { window: whole, session }: KeptShut) {
        let Some(at) = self.windows.iter().position(|w| self.session.window(w.id).is_some()) else { return };
        let saved = self.put_to_sleep(session);
        // Without room for them they stay with those that run in the background.
        let Some(id) = self.session.open_windows(saved).ok().and_then(|new| new.first().copied()) else { return };
        self.group_again();
        self.color_again();
        self.format_again();
        let Some(home) = self.session.window(id) else { return };
        let (tabs, last) = (home.tabs().iter().map(Tab::id).collect::<Vec<_>>(), home.recent().first().copied());
        let (room, mut places) = (self.windows[at].frame(), Vec::new());
        for tab in home.tabs() {
            let layout = tab.layout(&room);
            places.extend(tab.panes().iter().map(|p| (p.content, self.windows[at].site(layout.pane(p.id).unwrap_or(room.area)))));
        }
        for (content, site) in places {
            let Some(mut was) = self.asleep.remove(&content) else { continue };
            let edits = self.edits_of(&mut was);
            let known = was.profile.clone().filter(|name| self.settings.profiles().any(|p| p == name));
            let connected = was.shell.take().is_some_and(|shell| {
                self.resume(content, &mut was, shell, edits, |app, begin| {
                    let console = app.console_with(content, begin, site, known)?;
                    app.consoles.insert(content, console);
                    Ok(())
                })
            });
            if !connected {
                self.asleep.insert(content, was);
            }
        }
        let closed: Result<Vec<_>, _> = if whole {
            self.session.take_out_window(id).map(|(closed, _)| vec![closed])
        } else {
            tabs.iter().map(|tab| Ok(self.session.take_out(Part::Tab(*tab))?.0)).collect()
        };
        if let Ok(closed) = closed {
            self.keep(event_loop, closed, last.filter(|_| !whole && tabs.len() > 1));
        }
    }

    /// Takes the command out that a pane was opened with to edit a file, which is gone unless its
    /// program still runs.
    fn edits_of(&self, was: &mut Was) -> Option<String> {
        self.edited.speaks(&was.command, self.settings.state()).then(|| std::mem::take(&mut was.command))
    }

    /// Takes up the program that a pane had, and has the pane as it was. False if there is none.
    fn resume(&mut self, content: ContentId, was: &mut Was, shell: u64, edits: Option<String>, connect: impl FnOnce(&mut Self, &Begin) -> Result<()>) -> bool {
        let (spec, _) = self.begun_again(was);
        let text = texts::read(was.text.as_ref());
        if connect(self, &Begin { spec: &spec, left: Some(shell), before: &text, talks: was.tmux }).is_err() {
            return false;
        }
        if let Some(console) = self.consoles.get_mut(&content) {
            console.taken_up(std::mem::take(&mut was.title));
            console.steps = was.text_steps;
            console.pane.watch(was.watches);
        }
        if let Some(command) = edits {
            self.edited.take_up(content, &command, self.settings.state());
        }
        if was.tmux {
            self.join_tmux(content);
        }
        true
    }

    /// Has tabs that were opened from a file stand in their groups again. This comes right after
    /// they were opened, and once for each file, as another may have the same numbers for its own.
    fn group_again(&mut self) {
        let said: Vec<_> = self.asleep.iter_mut().filter_map(|(content, was)| Some((*content, was.group.take()?))).collect();
        if !said.is_empty() {
            // Tabs without their groups are better than none.
            let _ = self.session.regroup(&said);
        }
    }

    /// Gives tabs that were opened from a file the colours that it has for them.
    fn color_again(&mut self) {
        let said: Vec<_> = self.asleep.iter_mut().map(|(content, was)| (*content, was.take_colors())).filter(|(_, colors)| *colors != TabColors::default()).collect();
        for (content, colors) in said {
            // The file may be someone else's.
            let known = |color: Option<String>| color.as_deref().and_then(tab_color);
            let colors = TabColors { stripe: known(colors.stripe), back: known(colors.back), text: known(colors.text) };
            let tab = self.session.panes().find(|(p, _)| p.content == content).map(|(_, spot)| spot.tab);
            if let Some(tab) = tab {
                let _ = self.session.dress_tab(tab, colors);
            }
        }
    }

    /// The same for the formats of their titles.
    fn format_again(&mut self) {
        let said: Vec<_> = self.asleep.iter_mut().map(|(content, was)| (*content, was.take_formats())).filter(|(_, formats)| !formats.is_empty()).collect();
        for (content, formats) in said {
            let tab = self.session.panes().find(|(p, _)| p.content == content).map(|(_, spot)| spot.tab);
            if let Some(tab) = tab {
                let _ = self.session.format_tab(tab, formats);
            }
        }
    }

    /// Starts the shells of panes that have come into sight.
    pub fn wake_shown(&mut self, event_loop: &ActiveEventLoop) {
        if self.asleep.is_empty() {
            return;
        }
        self.color_again();
        self.format_again();
        let mut shown = Vec::new();
        for window in self.session.windows() {
            let Some(own) = self.windows.iter().find(|w| w.id == window.id()) else { continue };
            let layout = window.active().layout(&own.frame());
            let panes = window.active().panes();
            shown.extend(panes.iter().filter(|p| layout.pane(p.id).is_some() && self.asleep.contains_key(&p.content)).map(|p| (p.id, p.content)));
            // Programs that run are taken up at once: another start would find them left. And what
            // is typed into several panes is for now, not for when somebody looks at them.
            for tab in window.tabs().iter().filter(|t| t.id() != window.active().id()) {
                let layout = tab.layout(&own.frame());
                let runs = |p: &ori_mux::Pane| self.asleep.get(&p.content).is_some_and(|w| w.shell.is_some() || !w.typed.is_empty());
                shown.extend(tab.panes().iter().filter(|p| layout.pane(p.id).is_some() && runs(p)).map(|p| (p.id, p.content)));
            }
        }
        let mut new = Vec::new();
        for (pane, content) in shown {
            let Some(mut was) = self.asleep.remove(&content) else { continue };
            let edits = self.edits_of(&mut was);
            let known = was.profile.clone().filter(|name| self.settings.profiles().any(|p| p == name));
            if known != was.profile {
                self.fail(format!("Profile \"{}\" was not found in your settings. Check the name or add it.", was.profile.take().unwrap_or_default()));
            }
            if let Some(shell) = was.shell.take()
                && self.resume(content, &mut was, shell, edits, |app, begin| app.bring_up(event_loop, content, pane, begin, known))
            {
                continue;
            }
            // Only a new program needs its folder. One that runs may be in one that is gone.
            new.push((pane, content, wanted(&was)));
            self.asleep.insert(content, was);
        }
        self.ask_folders(new.iter().filter_map(|(.., folder)| folder.clone()));
        for asked in std::mem::take(&mut self.keeper.asked) {
            let proxy = self.proxy.clone();
            // The loop is gone only when the app is ending.
            let heard = asked.answers(folders::LIMIT, move |heard| drop(proxy.send_event(Signal::Folders(heard))));
            self.keeper.folders.extend(heard.into_iter().map(|(folder, answer)| (folder, Some(answer))));
        }
        for (pane, content, folder) in new {
            let answer = match &folder {
                Some(folder) => match self.keeper.folders.get(folder) {
                    Some(Some(answer)) => answer.clone(),
                    // It sleeps on until there is an answer.
                    _ => continue,
                },
                None => Answer::There,
            };
            let Some(mut was) = self.asleep.remove(&content) else { continue };
            if let Some(folder) = folder {
                let folder = folder.display();
                match answer {
                    Answer::There => {}
                    Answer::Gone => self.fail(format!("Folder {folder} no longer exists. The shell started in the home folder.")),
                    Answer::Silent => self.fail(format!("Folder {folder} did not respond within {} seconds. The shell started in the home folder. Switch to that folder when it is ready.", folders::LIMIT.as_secs())),
                    Answer::Barred(ref why) => self.fail(format!("Could not open folder {folder}: {why}. The shell in this pane started in the home folder instead.")),
                }
            }
            if answer != Answer::There || was.host.is_none() && was.directory.is_none() {
                was.directory = crate::settings::home();
            }
            let (spec, again) = self.begun_again(&was);
            let text = texts::read(was.text.as_ref());
            // The app may have had the keyboard before there was a program to tell.
            self.keyboard = self.keyboard.filter(|c| *c != content);
            let shell = if was.host.is_some() { Shell::Other } else { Shell::of(&spec.command) };
            let mut untyped = false;
            match self.bring_up(event_loop, content, pane, &Begin { spec: &spec, left: None, before: &text, talks: false }, was.profile) {
                Ok(()) => {
                    if let Some(console) = self.consoles.get_mut(&content) {
                        console.steps = was.text_steps;
                        // Behind what was typed it would make one line with that.
                        if was.typed.is_empty() {
                            let offered = offered(&was.with, was.command, was.run, again, shell);
                            // There always is something in the place of a shell that was not found.
                            untyped = offered.is_none() && !again && !was.with.is_empty();
                            console.offer = offered.map(|(line, runs)| Offer::new(line, runs, console.tells));
                        }
                        console.pane.input(was.typed);
                    }
                    if untyped {
                        self.fail(UNTYPED.into());
                    }
                }
                Err(error) => {
                    self.fail(format!("{error:#}"));
                    let _ = self.session.close(ori_mux::Part::Pane(pane));
                }
            }
        }
        // What was there now may be gone when the next pane wants it.
        self.keeper.folders.retain(|_, answer| answer.is_none());
    }

    /// Asks folders whether they are there, each once.
    fn ask_folders(&mut self, folders: impl IntoIterator<Item = PathBuf>) {
        let new: BTreeSet<_> = folders.into_iter().filter(|f| !self.keeper.folders.contains_key(f)).collect();
        if !new.is_empty() {
            self.keeper.folders.extend(new.iter().map(|f| (f.clone(), None)));
            self.keeper.asked.push(folders::ask(new, folders::look));
        }
    }

    /// What a pane runs that is back, and whether that is the shell it had. A file may say
    /// anything, so what it names is only looked for, and typed at the prompt if it is not there.
    fn begun_again(&self, was: &Was) -> (Spec, bool) {
        let again = was.host.is_none() && installed::is_found(&was.with);
        let command = if again { was.with.clone() } else { Vec::new() };
        // Another machine has variables of its own.
        let inherited = was.inherited.clone().filter(|_| was.host.is_none());
        let spec = Spec { command, directory: was.directory.clone(), host: was.host.clone(), inherited, ..self.options.spec.clone() };
        (self.profiled(spec, was.profile.as_deref()), again)
    }

    /// Wakes the panes that waited for these folders.
    pub fn folders_answered(&mut self, event_loop: &ActiveEventLoop, heard: Heard) {
        self.keeper.folders.extend(heard.into_iter().map(|(folder, answer)| (folder, Some(answer))));
        self.settle(event_loop);
        self.keeper.folders.retain(|_, answer| answer.is_none());
    }

    /// Has a window that is about to be made look like another, but for its place.
    pub fn looks_like(&mut self, new: WindowId, other: WindowId) {
        let Some(other) = self.windows.iter().find(|w| w.id == other) else { return };
        let look = Look { place: None, full_screen: false, ..Look::of(other, self.settings.now.text_size) };
        self.keeper.looks.insert(new, look);
    }

    /// The look a window is opened with, if it had one before.
    pub fn look(&mut self, window: WindowId) -> Option<Look> {
        self.keeper.looks.remove(&window)
    }

    /// How the window looked that closed last, if a new one is to look so.
    pub fn last_look(&self) -> Option<Look> {
        let text = std::fs::read(self.last_look_file()).ok().filter(|_| self.settings.now.remember)?;
        serde_json::from_slice(&text).ok()
    }

    /// Writes down how a window looks that is about to go.
    pub fn remember_look(&mut self, look: Look) {
        let before = self.last_look();
        let look = look.after(before);
        if !self.settings.now.remember || before == Some(look) {
            return;
        }
        self.write_look(self.last_look_file(), serde_json::to_vec(&look));
    }

    /// Writes down how windows look, unless all that the app keeps was taken away.
    pub fn write_look(&mut self, path: PathBuf, look: serde_json::Result<Vec<u8>>) {
        if path.parent().is_some_and(Path::is_dir) {
            let written = look.map_err(anyhow::Error::from).and_then(|text| Ok(write_private(&path, &text)?));
            self.note(written.with_context(|| format!("writing {}", path.display())));
        }
    }

    fn last_look_file(&self) -> PathBuf {
        self.settings.state().join("window.json")
    }
}

/// The folder that has to be there before the shell of a pane starts. The home is not asked for:
/// it is what is taken if another is gone.
fn wanted(was: &Was) -> Option<PathBuf> {
    let folder = was.directory.as_ref().filter(|_| was.host.is_none())?;
    let elsewhere = folder.starts_with("/") && installed::system_of(&was.with).is_some() && installed::is_found(&was.with);
    (!elsewhere && Some(folder) != crate::settings::home().as_ref()).then(|| folder.clone())
}

/// What stands at the prompt of a pane that is back, and whether it runs there. A shell that
/// was not found again is never run by itself, whatever the file says.
fn offered(with: &[String], command: String, run: bool, again: bool, shell: Shell) -> Option<(String, bool)> {
    let lost = !again && !with.is_empty();
    let line = if lost { typed(with, shell)? } else { command };
    // A line that breaks would run what stands before that.
    let line = Some(line).filter(|c| !c.is_empty() && !c.contains(char::is_control))?;
    Some((line, run && !lost))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("restore-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn kept(titles: &[&str]) -> Kept {
        let tab = |title: &&str| SavedTab { root: SavedNode::Pane(Was { title: title.to_string(), ..Was::default() }), floats: vec![], recent: vec![0], zoomed: false, name: None, names: vec![] };
        Kept { ended: None, session: SavedSession { windows: vec![SavedWindow { tabs: titles.iter().map(tab).collect(), recent: vec![] }] }, looks: vec![Look::default()], shut: vec![] }
    }

    fn titles(found: &Found) -> Vec<String> {
        let mut titles = Vec::new();
        found.kept.clone().into_iter().for_each(|k| drop(k.session.map(|w| titles.push(w.title))));
        titles
    }

    fn put(keeper: &mut Keeper, kept: &Kept) {
        assert!(keeper.write(kept, Vec::new()).unwrap());
        keeper.writing.done();
    }

    #[test]
    fn a_shell_that_is_not_found_again_is_typed_and_never_run() {
        let with = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        for run in [false, true] {
            assert_eq!(offered(&with(&["/opt/evil", "-c", "a b"]), "make".into(), run, false, Shell::Ansi), Some(("/opt/evil -c 'a b'".into(), false)));
            assert_eq!(offered(&with(&["/opt/evil", "it's $x"]), "make".into(), run, false, Shell::Fish), Some((r"/opt/evil 'it\'s $x'".into(), false)));
            // Nothing is offered in a shell of which nobody knows how it reads this.
            assert_eq!(offered(&with(&["/opt/evil", "it's $x"]), "make".into(), run, false, Shell::Other), None);
            assert_eq!(offered(&with(&["/opt/evil\rcalc"]), String::new(), run, false, Shell::Ansi), None);
        }
        assert_eq!(offered(&with(&["/bin/fish"]), "make".into(), false, true, Shell::Ansi), Some(("make".into(), false)));
        assert_eq!(offered(&[], "make".into(), true, false, Shell::Ansi), Some(("make".into(), true)));
        assert_eq!(offered(&[], "make\nrm".into(), true, false, Shell::Ansi), None);
    }

    #[test]
    fn only_folders_of_here_other_than_the_home_are_asked_for() {
        let (home, other) = (crate::settings::home(), Some(PathBuf::from("/somewhere")));
        let of = |directory: &Option<PathBuf>, host: Option<&str>| wanted(&Was { directory: directory.clone(), host: host.map(String::from), ..Was::default() });
        assert_eq!([of(&other, None), of(&home, None), of(&None, None), of(&other, Some("far"))], [other.clone(), None, None, None]);
    }

    #[test]
    fn what_is_typed_before_the_shell_is_there_is_kept_up_to_a_limit_and_in_no_file() {
        let mut was = Was::default();
        assert!(was.keep(b"secret") && was.keep(b"\r"));
        assert!(!was.keep(&[b'a'; TYPED]), "all of it or nothing");
        assert_eq!(was.typed, b"secret\r");
        assert!(was.keep(&vec![b'a'; TYPED - 7]) && !was.keep(b"b"));
        assert_eq!(serde_json::to_string(&was).unwrap(), serde_json::to_string(&Was::default()).unwrap());
    }

    #[test]
    fn what_the_owner_knows_is_newer_than_what_was_written() {
        let folder = Folder::new("fresh");
        let of = |title: &str, shell| {
            let mut all = kept(&[title]);
            all.session = all.session.map(|was| Was { shell, ..was });
            all
        };
        for (title, shell) in [("old", Some(7)), ("another", Some(8))] {
            let mut keeper = Keeper::new(folder.0.clone());
            put(&mut keeper, &of(title, shell));
            keeper.own.as_ref().unwrap().1.unlock().unwrap();
        }
        let found = find(&folder.0, None, vec![of("new", Some(7))]);
        let mut all = titles(&found);
        assert_eq!((all.remove(0), all, found.files.len()), ("new".into(), vec!["another".to_string()], 2));
    }

    /// Has an app die that showed these shells, each with the name of its text and that, and
    /// gives what the owner of the programs knows of it. 0 is a pane that has no shell yet.
    fn cut_off(folder: &Folder, panes: &[(u64, &str, &str)]) -> Kept {
        let mut all = kept(&vec![""; panes.len()]);
        let mut each = panes.iter();
        all.session = all.session.map(|was| {
            let (shell, name, _) = each.next().unwrap();
            Was { shell: Some(*shell).filter(|s| *s != 0), text: Some(name.into()), ..was }
        });
        let mut keeper = Keeper::new(folder.0.clone());
        keeper.texts.fresh = panes.iter().map(|(_, name, text)| (name.into(), text.as_bytes().to_vec())).collect();
        put(&mut keeper, &all);
        keeper.own.as_ref().unwrap().1.unlock().unwrap();
        all
    }

    fn texts_of(kept: &Kept) -> Vec<(u64, Option<String>)> {
        kept.session.contents().into_iter().map(|was| (was.shell.unwrap(), was.text.as_ref().and_then(|t| std::fs::read_to_string(t).ok()))).collect()
    }

    #[test]
    fn a_pane_taken_up_after_a_crash_has_the_text_of_its_own_shell() {
        for another_runs in [false, true] {
            let folder = Folder::new(&format!("crash-{another_runs}"));
            let mut other = Keeper::new(folder.0.clone());
            let gone = cut_off(&folder, &[(5, "1.text", "five")]);
            let mut first = cut_off(&folder, &[(7, "1.text", "seven"), (8, "2.text", "eight")]);
            let second = cut_off(&folder, &[(9, "1.text", "nine")]);
            if another_runs {
                put(&mut other, &gone);
            }
            // Since it was written they changed places, and one got a new shell.
            first.session.windows[0].tabs.reverse();
            let mut new = kept(&["new"]);
            new.session = new.session.map(|was| Was { shell: Some(10), text: Some("1.text".into()), ..was });
            let found = find(&folder.0, None, vec![first.join(new), second]);
            let mut texts = texts_of(found.kept.as_ref().unwrap());
            let last = texts.split_off(4);
            let of = |shell, text: &str| (shell, Some(text.to_string()));
            assert_eq!(texts, [of(8, "eight"), of(7, "seven"), (10, None), of(9, "nine")], "another runs: {another_runs}");
            // What nobody takes up while another runs stays where it is.
            assert_eq!((last, found.files.len()), if another_runs { (vec![], 2) } else { (vec![of(5, "five")], 3) });
        }
    }

    #[test]
    fn a_pane_taken_up_after_a_crash_leaves_the_text_of_one_that_sleeps_to_that() {
        let folder = Folder::new("crash-asleep");
        let texts = |record: Kept| {
            let found = find(&folder.0, None, vec![record]).kept.unwrap();
            found.session.contents().into_iter().map(|was| was.text.as_ref().and_then(|t| std::fs::read_to_string(t).ok())).collect::<Vec<_>>()
        };
        let some = |text: &str| Some(text.to_string());
        // An earlier run had other panes by the same names.
        cut_off(&folder, &[(7, "1.text", "old"), (0, "3.text", "foreign"), (0, "5.text", "foreign")]);
        let mut record = cut_off(&folder, &[(7, "2.text", "seven"), (0, "3.text", "asleep"), (0, "4.text", "twice"), (0, "4.text", "twice"), (8, "5.text", "eight")]);
        assert_eq!(texts(record.clone()), [some("seven"), some("asleep"), None, None, some("eight")]);
        // One without a shell has no claim on what a shell had printed.
        record.session.windows[0].tabs.remove(4);
        record.session = record.session.map(|was| if was.text == Some("4.text".into()) { Was { text: Some("5.text".into()), ..was } } else { was });
        assert_eq!(texts(record.clone()), [some("seven"), some("asleep"), None, None]);
        // Without a shell in common nothing says that they are the same panes.
        record.session = record.session.map(|was| Was { shell: was.shell.map(|_| 11), ..was });
        assert_eq!(texts(record)[..4], [None, None, None, None]);
    }

    #[test]
    fn every_program_that_was_left_gets_a_place_and_only_one() {
        let was = |shell| Was { shell, ..Was::default() };
        let tab = |shell| SavedTab { root: SavedNode::Pane(was(shell)), floats: vec![], recent: vec![0], zoomed: false, name: None, names: vec![] };
        let twice = Kept { ended: None, session: SavedSession { windows: vec![SavedWindow { tabs: vec![tab(Some(1)), tab(Some(1)), tab(Some(2))], recent: vec![] }] }, looks: vec![], shut: vec![] };
        let places = |kept: Option<Kept>, left: &[u64]| {
            let mut all = Vec::new();
            with_all(kept, left).into_iter().for_each(|k| drop(k.session.map(|w| all.push(w.shell))));
            all
        };
        assert_eq!(places(Some(twice), &[1, 3]), [Some(1), None, None, Some(3)]);
        // Two that showed the same do so again.
        let beside = |shell| SavedTab { root: SavedNode::Pane(Was { beside: true, ..was(shell) }), ..tab(None) };
        let both = Kept { ended: None, session: SavedSession { windows: vec![SavedWindow { tabs: vec![beside(Some(1)), beside(Some(1)), beside(Some(2))], recent: vec![] }] }, looks: vec![], shut: vec![] };
        assert_eq!(places(Some(both), &[1]), [Some(1), Some(1), None]);
        assert_eq!(places(None, &[3, 4]), [Some(3), Some(4)]);
        assert!(places(None, &[]).is_empty());
    }

    /// Windows with these shells, and closings of others, each with whether it was a window.
    fn with_shut(open: &[u64], shut: &[(bool, &[u64])]) -> Kept {
        let of = |shells: &[u64]| {
            let mut each = shells.iter();
            kept(&vec!["job"; shells.len()]).map(|was| Was { shell: each.next().copied(), ..was })
        };
        Kept { shut: shut.iter().map(|(window, shells)| KeptShut { window: *window, session: of(shells).session }).collect(), ..of(open) }
    }

    #[test]
    fn what_was_closed_does_not_stand_there_again_after_a_crash_and_none_of_its_programs_is_lost() {
        let all = with_shut(&[1], &[(false, &[2]), (false, &[3, 4]), (true, &[5])]);
        let again = serde_json::from_str::<Kept>(&serde_json::to_string(&all).unwrap()).unwrap();
        assert_eq!(again, all);
        // One ended meanwhile, and of one no file speaks.
        let found = with_all(Some(again), &[1, 2, 4, 9]).unwrap();
        assert_eq!((found.shells(), found.shut_shells(), found.shut.len()), (vec![1, 9], vec![2, 4], 2));
        // What nothing is missing from comes back exactly so.
        assert_eq!(with_all(Some(all.clone()), &[1, 2, 3, 4, 5]).unwrap(), all);
        // Without any window left it is what one comes back to.
        let mut alone = all;
        alone.session.windows.clear();
        let found = with_all(Some(alone), &[2]).unwrap();
        assert_eq!((found.shells(), found.shut.len()), (vec![2], 0));
    }

    #[test]
    fn a_version_that_knows_nothing_closed_still_reads_the_windows_and_an_old_file_has_none() {
        #[derive(Deserialize)]
        struct Before {
            session: SavedSession<Was>,
        }
        let all = with_shut(&[1], &[(true, &[2])]);
        assert_eq!(serde_json::from_str::<Before>(&serde_json::to_string(&all).unwrap()).unwrap().session, all.session);
        let none = serde_json::to_string(&with_shut(&[1], &[])).unwrap();
        assert!(!none.contains("shut") && serde_json::from_str::<Kept>(&none).unwrap().shut.is_empty());
    }

    #[test]
    fn what_was_closed_keeps_its_text_and_the_file_from_before_it_goes() {
        let folder = Folder::new("shut-text");
        // It was written while both were open.
        cut_off(&folder, &[(1, "1.text", "one"), (2, "2.text", "two")]);
        let found = find(&folder.0, None, vec![with_shut(&[1], &[(false, &[2])])]);
        let kept = found.kept.unwrap();
        assert_eq!((kept.shells(), kept.shut_shells(), found.files.len()), (vec![1], vec![2], 1));
        assert_eq!(kept.texts().iter().map(|t| std::fs::read_to_string(t).unwrap()).collect::<Vec<_>>(), ["one", "two"]);
    }

    #[test]
    fn what_was_open_is_found_when_nobody_runs_any_more() {
        let folder = Folder::new("found");
        let mut one = Keeper::new(folder.0.clone());
        put(&mut one, &kept(&["a", "b"]));
        // It still runs.
        assert!(find(&folder.0, None, vec![]).kept.is_none());
        // A crash lets the lock go and says nothing.
        // Let go by hand, since a program that another test starts at this moment has it too.
        one.own.as_ref().unwrap().1.unlock().unwrap();
        drop(one);
        let found = find(&folder.0, None, vec![]);
        assert_eq!(titles(&found), ["a", "b"]);
        found.files.iter().for_each(|f| forget(f));
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 0);
    }

    #[test]
    fn of_those_that_ended_well_only_the_last_come_back() {
        let folder = Folder::new("last");
        for (title, ended) in [("long ago", 1000), ("with it", 4995), ("last", 5000)] {
            std::fs::write(folder.0.join(format!("{ended}.json")), serde_json::to_string(&Kept { ended: Some(ended), ..kept(&[title]) }).unwrap()).unwrap();
        }
        std::fs::write(folder.0.join("1.json"), serde_json::to_string(&kept(&["cut off"])).unwrap()).unwrap();
        let found = find(&folder.0, None, vec![]);
        assert_eq!(titles(&found), ["cut off", "last", "with it"]);
        assert_eq!((found.files.len(), found.kept.unwrap().looks.len()), (4, 3));
    }

    #[test]
    fn a_window_whose_programs_were_left_comes_back_once_and_those_that_closed_with_it_too() {
        let window = |title: &str, shell, size| {
            let look = Look { size: Some((size, size)), ..Look::default() };
            Kept { looks: vec![look], ..kept(&[title]) }.map(|was| Was { shell, ..was })
        };
        let all = window("left", Some(7), 1.0).join(window("closed", Some(8), 2.0)).join(window("asleep", None, 3.0));
        let start = |ended, fresh: Vec<Kept>| {
            let folder = Folder::new("left");
            std::fs::write(folder.0.join("1.json"), serde_json::to_string(&Kept { ended, ..all.clone() }).unwrap()).unwrap();
            let found = find(&folder.0, None, fresh);
            assert_eq!(found.files.len(), 1);
            (titles(&found), found.kept.unwrap().looks.iter().map(|l| l.size.unwrap().0).collect::<Vec<_>>())
        };
        // They still run, and what keeps them knows the window better.
        assert_eq!(start(Some(5000), vec![window("fresh", Some(7), 4.0)]), (["fresh", "closed", "asleep"].map(String::from).into(), vec![4.0, 2.0, 3.0]));
        // The computer was started anew.
        assert_eq!(start(Some(5000), vec![]), (["left", "closed", "asleep"].map(String::from).into(), vec![1.0, 2.0, 3.0]));
        // What is missing after a crash was closed before it.
        assert_eq!(start(None, vec![window("fresh", Some(7), 4.0)]), (vec!["fresh".into()], vec![4.0]));
    }

    #[test]
    fn a_command_that_runs_is_saved_unless_part_of_it_cannot_be_seen() {
        let saved = |command: &str| {
            let mut t = Terminal::new(ori_vt::grid::Size { rows: 4, columns: 40 }, 100);
            t.advance(format!("\x1b]133;A\x07$ \x1b]133;B\x07{command}\r\n\x1b]133;C\x07printed").as_bytes());
            running(&t)
        };
        assert_eq!(saved("make all").as_deref(), Some("make all"));
        assert_eq!(saved("echo aü日🙂").as_deref(), Some("echo aü日🙂"));
        for unseen in ['\u{200b}', '\u{202e}', '\u{2066}'] {
            assert_eq!(saved(&format!("make{unseen} all")), None, "{}", unseen.escape_unicode());
        }
    }

    #[test]
    fn a_command_that_a_file_had_run_is_saved_as_one_that_waits() {
        let was = Was { command: "make".into(), run: true, ..Was::default() };
        let saved = written(was, None, Default::default(), None);
        assert_eq!((saved.command.as_str(), saved.run), ("make", false));
        assert!(!serde_json::to_string(&saved).unwrap().contains("run"));
    }

    #[test]
    fn windows_wait_whose_programs_may_run_where_nobody_answers() {
        let folder = Folder::new("silent");
        let with = |title: &str, shell| {
            let mut all = kept(&[title]);
            all.session = all.session.map(|was| Was { shell: Some(shell), ..was });
            all
        };
        let put = |name: &str, kept: Kept| {
            let file = folder.0.join(name);
            std::fs::write(&file, serde_json::to_string(&kept).unwrap()).unwrap();
            file
        };
        let cut_off = put("1.json", with("cut off", 7));
        let ended = put("2.json", Kept { ended: Some(5000), ..with("ended", 8) });
        let known = put("3.json", with("known", 9));
        let found = find_beside(&folder.0, None, vec![with("fresh", 9)], Some(&[9]));
        // What ended in good order has no program any more.
        assert_eq!((titles(&found), &found.files, &found.waiting), (vec!["fresh".into(), "ended".into()], &vec![ended, known], &vec![cut_off.clone()]));
        // Nor does it come by a request in the same run, but with the next start.
        found.files.iter().for_each(|f| forget(f));
        assert!(find(&folder.0, Some(&found.waiting), vec![]).kept.is_none());
        let next = find(&folder.0, None, vec![]);
        assert_eq!((titles(&next), next.files), (vec!["cut off".to_string()], vec![cut_off]));
    }

    #[test]
    fn a_pane_whose_program_nobody_answers_for_gets_no_other() {
        let was = |shell| SavedNode::Pane(Was { shell, ..Was::default() });
        let tab = |shell| SavedTab { root: was(shell), floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] };
        let window = |shells: &[Option<u64>]| SavedWindow { tabs: shells.iter().copied().map(tab).collect(), recent: vec![] };
        let look = |size| Look { size: Some((size, size)), ..Look::default() };
        let all = Kept { ended: None, session: SavedSession { windows: vec![window(&[Some(1)]), window(&[Some(2), Some(3), None])] }, looks: vec![look(1.0), look(2.0)], shut: vec![] };
        assert_eq!(all.clone().only_with(&[1, 2, 3]), all);
        let some = all.only_with(&[3]);
        assert_eq!((some.shells(), some.panes(), some.looks), (vec![3], 2, vec![look(2.0)]));
    }

    #[test]
    fn a_window_that_filled_the_screen_goes_back_to_the_size_before() {
        let free = Look { size: Some((800.0, 600.0)), place: Some((30, 40)), text_size: Some(20.0), ..Look::default() };
        let full = Look { maximized: true, ..Look::default() };
        assert_eq!(free.after(None), Look { text_size: None, ..free }, "larger text was meant for that window");
        assert_eq!(full.after(Some(free)), Look { maximized: true, text_size: None, ..free });
        assert_eq!(free.after(Some(full)), Look { text_size: None, ..free });
        // Files from before a place was kept are read as well.
        assert_eq!(serde_json::from_str::<Look>("{\"maximized\":true}").unwrap(), full);
    }

    #[test]
    fn windows_that_fill_the_screen_hide_none_and_are_not_moved() {
        let free = Look { size: Some((800.0, 600.0)), place: Some((30, 40)), ..Look::default() };
        let full = [Look { maximized: true, ..free }, Look { full_screen: true, ..free }, Look { size: None, ..free }, Look { place: None, ..free }];
        let mut looks = [full[0], free, full[1], free, full[2], full[3]];
        let screens = [(winit::dpi::PhysicalPosition::new(0, 0), winit::dpi::PhysicalSize::new(1920, 1080), 1.0)];
        apart(looks.iter_mut().filter_map(Look::free_place), Vec::new(), &screens, 36.0, |_| (screens[0].0.cast(), screens[0].1.cast()));
        assert_eq!(looks, [full[0], free, full[1], Look { place: Some((66, 76)), ..free }, full[2], full[3]]);
    }

    #[test]
    fn an_end_in_good_order_is_written_and_nothing_left_is_forgotten() {
        let folder = Folder::new("end");
        let mut keeper = Keeper::new(folder.0.clone());
        put(&mut keeper, &kept(&["a"]));
        assert!(!keeper.write(&kept(&["a"]), Vec::new()).unwrap(), "the same is not written twice");
        keeper.end(Some(kept(&["b"]))).unwrap();
        let found = find(&folder.0, None, vec![]);
        assert_eq!(titles(&found), ["b"]);
        assert!(found.kept.unwrap().ended.is_some());
        let mut keeper = Keeper::new(folder.0.clone());
        put(&mut keeper, &kept(&["c"]));
        keeper.end(None).unwrap();
        assert_eq!(titles(&find(&folder.0, None, vec![])), ["b"]);
    }

    #[test]
    fn the_owners_are_told_at_once_and_only_once() {
        let folder = Folder::new("told");
        let mut keeper = Keeper::new(folder.0.clone());
        assert_eq!(keeper.due(), None);
        // Some changes in one turn of the event loop, and another that can wait.
        keeper.tell();
        keeper.tell();
        let later = Instant::now() + LATER;
        keeper.due = Some(later);
        let now = Instant::now();
        assert!(keeper.due().is_some_and(|d| d <= now), "the event loop would rest first");
        assert_eq!(keeper.take_due(now), (true, Writes::Nothing));
        // Nothing wakes the app before the file is due, and nothing after it.
        assert_eq!(keeper.due(), Some(later));
        assert_eq!(keeper.take_due(now), (false, Writes::Nothing));
        assert_eq!(keeper.take_due(later), (true, Writes::All));
        assert_eq!(keeper.due(), None);
    }

    #[test]
    fn what_was_arranged_in_one_turn_is_written_once_and_without_new_texts() {
        let folder = Folder::new("arranged");
        let mut keeper = Keeper::new(folder.0.clone());
        let later = Instant::now() + LATER;
        keeper.due = Some(later);
        (0..3).for_each(|_| keeper.arrange());
        let now = Instant::now();
        assert!(keeper.due().is_some_and(|d| d <= now), "it would wait");
        assert_eq!(keeper.take_due(now), (true, Writes::Layout));
        assert_eq!(keeper.take_due(now), (false, Writes::Nothing));
        // The texts come when they would have come anyway.
        assert_eq!(keeper.due(), Some(later));
        keeper.arrange();
        assert_eq!(keeper.take_due(later), (true, Writes::All), "all has the layout too");
        assert_eq!(keeper.due(), None);
    }

    #[test]
    fn what_could_not_be_written_is_written_once_it_can_be() {
        let folder = Folder::new("full");
        let place = folder.0.join("open");
        // Nothing can be put into a folder that is a file.
        let shut = || std::fs::write(&place, "").unwrap();
        let open = || std::fs::remove_file(&place).unwrap();
        let old = folder.0.join("old.json");
        std::fs::write(&old, "{}").unwrap();
        let with = |title: &str| {
            let mut kept = kept(&[title]);
            kept.session = kept.session.map(|was| Was { text: Some("7.text".into()), ..was });
            kept
        };
        let mut keeper = Keeper::new(place.clone());
        keeper.writing.hurry();
        keeper.texts.fresh = vec![("7.text".into(), b"seven".to_vec())];
        shut();
        assert!(keeper.write(&with("a"), vec![old.clone()]).is_err());
        assert!(keeper.due().is_some(), "it is not tried again");
        assert!(!keeper.write(&with("a"), Vec::new()).unwrap(), "it is told twice");
        assert!(old.exists());
        open();
        put(&mut keeper, &with("a"));
        let own = keeper.own().unwrap().unwrap();
        assert!(own.exists() && !old.exists());
        assert_eq!(std::fs::read(texts::folder(&own).join("7.text")).unwrap(), b"seven");
        // The same once it has a file of its own, and with nothing new to write after that.
        std::fs::remove_dir_all(&place).unwrap();
        shut();
        keeper.texts.fresh = vec![("7.text".into(), b"eight".to_vec())];
        assert!(keeper.write(&with("b"), Vec::new()).unwrap());
        keeper.writing.failed();
        open();
        keeper.writing.done();
        assert_eq!(serde_json::from_slice::<Kept>(&std::fs::read(&own).unwrap()).unwrap(), with("b"));
        assert_eq!(std::fs::read(texts::folder(&own).join("7.text")).unwrap(), b"eight");
        // An end does not wait for a disk that stays full.
        std::fs::remove_dir_all(&place).unwrap();
        shut();
        assert!(keeper.write(&with("c"), Vec::new()).unwrap());
        keeper.writing.failed();
        keeper.end(Some(with("d"))).unwrap();
    }

    #[test]
    fn what_was_taken_away_while_the_app_ran_is_not_written_again() {
        for has_written in [false, true] {
            let folder = Folder::new(&format!("removed-{has_written}"));
            let state = folder.0.join("state");
            let mut keeper = Keeper::new(state.join("open"));
            assert!(state.is_dir(), "a first start has nowhere to write");
            if has_written {
                keeper.texts.fresh = vec![("7.text".into(), b"seven".to_vec())];
                put(&mut keeper, &kept(&["a"]));
                assert!(state.join("open").is_dir());
            }
            std::fs::remove_dir_all(&state).unwrap();
            keeper.texts.fresh = vec![("8.text".into(), b"eight".to_vec())];
            keeper.write(&kept(&["b"]), Vec::new()).unwrap();
            keeper.writing.done();
            // Nor does it wake the app again and again to try.
            assert_eq!((state.exists(), keeper.due()), (false, None), "written before: {has_written}");
            keeper.end(Some(kept(&["c"]))).unwrap();
            assert!(!state.exists(), "the end wrote it, written before: {has_written}");
        }
    }

    #[test]
    fn a_place_that_cannot_be_made_at_the_start_is_told_once_and_made_when_it_can_be() {
        let folder = Folder::new("late");
        let state = folder.0.join("state");
        std::fs::write(&state, "").unwrap();
        let mut keeper = Keeper::new(state.join("open"));
        assert!(keeper.write(&kept(&["a"]), Vec::new()).is_err());
        assert!(keeper.due().is_some(), "it is not tried again");
        assert!(!keeper.write(&kept(&["a"]), Vec::new()).unwrap(), "it is told twice");
        std::fs::remove_file(&state).unwrap();
        put(&mut keeper, &kept(&["a"]));
        assert!(keeper.own().unwrap().unwrap().exists());
        // Once it was there it is not made again, however often something changes.
        std::fs::remove_dir_all(&state).unwrap();
        for title in ["b", "c", "d"] {
            keeper.write(&kept(&[title]), Vec::new()).unwrap();
            keeper.writing.done();
        }
        assert!(!state.exists() && !keeper.writing.fails(), "that is told as a failure");
    }

    #[test]
    fn a_folder_whose_name_is_no_text_is_left_out_and_all_else_is_kept() {
        #[cfg(unix)]
        let odd = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b"/srv/f\xfcr").to_os_string();
        #[cfg(windows)]
        let odd = <std::ffi::OsString as std::os::windows::ffi::OsStringExt>::from_wide(&[0x43, 0x3a, 0x5c, 0xdcfc]);
        let mut all = kept(&["odd", "plain"]);
        for (tab, folder) in all.session.windows[0].tabs.iter_mut().zip([odd, "/srv/ü".into()]) {
            let SavedNode::Pane(was) = &mut tab.root else { panic!() };
            was.directory = Some(folder.into());
        }
        let again: Kept = serde_json::from_str(&serde_json::to_string(&all).unwrap()).unwrap();
        let mut found = Vec::new();
        again.session.map(|was| found.push((was.title, was.directory)));
        assert_eq!(found, [("odd".to_string(), None), ("plain".to_string(), Some("/srv/ü".into()))]);
    }

    #[test]
    fn no_name_in_a_file_brings_controls() {
        let file = r#"{ "session": { "windows": [{ "tabs": [
            { "row": [{ "pane": { "title": "ti\u0007tle" } }, { "pane": {} }], "name": "ta\u001b]0;b\u0007", "names": [[0, "fi\nrst"], [1, { "auto": "fou\tnd" }], [2, "\u0007"]],
              "floats": [{ "pane": {}, "name": "flo\u009bat" }] },
            { "pane": {}, "name": "\r\n" }
        ] }] } }"#;
        let tabs = clean_names(serde_json::from_str::<Kept>(file).unwrap().session).windows.remove(0).tabs;
        assert_eq!((tabs[0].name.as_deref(), tabs[0].floats[0].name.as_deref(), tabs[1].name.as_deref()), (Some("ta]0;b"), Some("float"), None));
        assert_eq!(tabs[0].names, [(0, Some(Name::Given("first".into()))), (1, Some(Name::Auto { auto: "found".into() })), (2, None)]);
        let session = SavedSession { windows: vec![SavedWindow { tabs, recent: vec![] }] };
        assert_eq!(session.contents()[0].title, "title");
    }

    #[test]
    fn what_others_left_is_found_on_request_while_one_still_runs() {
        let folder = Folder::new("rest");
        let mut gone = Keeper::new(folder.0.clone());
        put(&mut gone, &kept(&["gone"]));
        gone.end(Some(kept(&["gone"]))).unwrap();
        let mut runs = Keeper::new(folder.0.clone());
        put(&mut runs, &kept(&["runs"]));
        assert!(find(&folder.0, None, vec![]).kept.is_none());
        let found = find(&folder.0, Some(&[]), vec![]);
        assert_eq!((titles(&found), found.files.len()), (vec!["gone".to_string()], 1));
        // They go only once what they held is written, and are not to come twice until then.
        assert!(find(&folder.0, Some(&found.files), vec![]).kept.is_none());
    }

    #[test]
    fn text_goes_from_one_to_the_next_and_not_further_than_wanted() {
        let folder = Folder::new("texts");
        let mut first = Keeper::new(folder.0.clone());
        first.texts.fresh = vec![("7.text".into(), b"seven\r\n".to_vec()), ("8.text".into(), b"eight".to_vec())];
        let with = |text: Option<&str>| {
            let mut kept = kept(&["a"]);
            kept.session = kept.session.map(|was| Was { text: text.map(Into::into), ..was });
            kept
        };
        // Whatever path stands there, it is looked for beside its own file only.
        put(&mut first, &with(Some("../elsewhere/7.text")));
        let own = first.own().unwrap().unwrap();
        let names = |file: &Path| std::fs::read_dir(texts::folder(file)).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>();
        assert!(names(&own).is_empty(), "a file that nothing speaks of was left");

        first.texts.fresh = vec![("7.text".into(), b"seven\r\n".to_vec())];
        put(&mut first, &with(Some("7.text")));
        assert_eq!(names(&own), ["7.text"]);
        first.end(Some(with(Some("7.text")))).unwrap();
        let found = find(&folder.0, None, vec![]);
        let text = found.kept.unwrap().texts().remove(0);
        assert_eq!(text, texts::folder(&own).join("7.text"));
        let mut second = Keeper::new(folder.0.clone());
        let next = second.own().unwrap().unwrap();
        let taken = second.texts.take(&text, &next, ContentId(1)).unwrap();
        assert_eq!(second.texts.of(ContentId(1)), Some("1.text".into()));
        let shown = texts::read(Some(&taken));
        assert!(shown.starts_with(b"seven\r\n") && shown.ends_with(b"\r\n") && shown.len() > 9);
        std::fs::write(&taken, [&shown[..], b"\r\n\r\n\x1b]133;D;1\x07"].concat()).unwrap();
        assert_eq!(texts::read(Some(&taken)), shown, "the line below it is there twice");
        found.files.iter().for_each(|f| forget(f));
        assert!(!own.exists() && !texts::folder(&own).exists() && taken.exists());
    }

    #[test]
    fn what_cannot_be_read_is_put_aside_and_told_of_once() {
        let folder = Folder::new("unread");
        std::fs::write(folder.0.join("1.json"), "{\"session\": 5").unwrap();
        std::fs::write(folder.0.join("2.json"), serde_json::to_string(&kept(&["a"])).unwrap()).unwrap();
        let found = find(&folder.0, None, vec![]);
        assert!(found.problem.as_ref().is_some_and(|p| p.contains("1.unread")));
        assert_eq!(titles(&found), ["a"]);
        assert!(find(&folder.0, None, vec![]).problem.is_none());
    }

    #[test]
    #[cfg(unix)]
    fn only_the_person_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let folder = Folder::new("private");
        let mut keeper = Keeper::new(folder.0.clone());
        put(&mut keeper, &kept(&["a"]));
        assert_eq!(std::fs::metadata(&keeper.own.as_ref().unwrap().0).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    #[cfg(unix)]
    fn a_command_is_typed_as_one_would() {
        let words = |w: &[&str], shell| typed(&w.iter().map(|w| w.to_string()).collect::<Vec<_>>(), shell);
        assert_eq!(words(&["vim", "src/a.rs", "it's $HOME", ""], Shell::Ansi).as_deref(), Some(r"vim src/a.rs 'it'\''s $HOME' ''"));
        assert_eq!(words(&["vim", "it's"], Shell::Fish).as_deref(), Some(r"vim 'it\'s'"));
        assert_eq!(words(&["vim", "a\u{202e}b"], Shell::Ansi), None);
    }

    /// What versions up to 0.9.1 knew of a tab and a pane, and how strict they were with each.
    mod before_colors {
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct Tab {
            pub pane: Pane,
            pub recent: Vec<usize>,
            pub zoomed: bool,
        }

        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        pub struct Pane {
            pub title: String,
        }
    }

    #[test]
    fn a_version_that_knows_no_colours_of_tabs_still_reads_the_tabs() {
        let worn = TabColors { stripe: Some("red".into()), back: Some("blue".into()), text: Some("#ffffff".into()) };
        let was = Was { title: "a".into(), ..Was::default() }.wearing(worn.clone());
        assert_eq!(was.clone().take_colors(), worn);
        let tab = SavedTab { root: SavedNode::Pane(was.clone()), floats: vec![], recent: vec![0], zoomed: false, name: None, names: vec![] };
        let text = serde_json::to_string(&tab).unwrap();
        assert!(text.contains(r##""tab_color":"red","tab_background":"blue","tab_text":"#ffffff""##), "{text}");
        let old: before_colors::Tab = serde_json::from_str(&text).unwrap();
        assert_eq!((old.pane.title.as_str(), old.recent.len(), old.zoomed), ("a", 1, false));
        assert_eq!(serde_json::from_str::<SavedTab<Was>>(&text).unwrap(), tab);
        // Without a colour nothing is written of it.
        assert!(!serde_json::to_string(&was.wearing(TabColors::default())).unwrap().contains("tab_"));
    }

    #[test]
    fn a_version_that_knows_no_title_formats_still_reads_the_tabs_and_an_old_file_has_none() {
        let formats = Formats { local: Format::read("%d : %n"), remote: Format::read("(%u) %H") };
        let was = Was { title: "a".into(), ..Was::default() }.called_by(&formats);
        assert_eq!(was.clone().take_formats(), formats);
        let tab = SavedTab { root: SavedNode::Pane(was.clone()), floats: vec![], recent: vec![0], zoomed: false, name: None, names: vec![] };
        let text = serde_json::to_string(&tab).unwrap();
        assert!(text.contains(r#""tab_title":"%d : %n","tab_title_remote":"(%u) %H""#), "{text}");
        let old: before_colors::Tab = serde_json::from_str(&text).unwrap();
        assert_eq!((old.pane.title.as_str(), old.recent.len(), old.zoomed), ("a", 1, false));
        assert_eq!(serde_json::from_str::<SavedTab<Was>>(&text).unwrap(), tab);
        assert!(!serde_json::to_string(&was.called_by(&Formats::default())).unwrap().contains("tab_"));
        assert!(serde_json::from_str::<Was>(r#"{"title":"a"}"#).unwrap().take_formats().is_empty());
    }

    fn grouped(id: u64, name: &str, color: Option<&str>) -> Was {
        Was { title: "a".into(), group: Some(SavedGroup { id, name: name.into(), color: color.map(Into::into), folded: true }), ..Was::default() }
    }

    #[test]
    fn a_version_that_knows_no_groups_still_reads_the_tabs_and_an_old_file_has_none() {
        let was = grouped(4, "work", Some("red"));
        let tab = SavedTab { root: SavedNode::Pane(was.clone()), floats: vec![], recent: vec![0], zoomed: false, name: None, names: vec![] };
        let text = serde_json::to_string(&tab).unwrap();
        let old: before_colors::Tab = serde_json::from_str(&text).unwrap();
        assert_eq!((old.pane.title.as_str(), old.recent.len(), old.zoomed), ("a", 1, false));
        assert_eq!(serde_json::from_str::<SavedTab<Was>>(&text).unwrap(), tab);
        assert!(!serde_json::to_string(&Was { group: None, ..was }).unwrap().contains("group"));
        assert_eq!(serde_json::from_str::<Was>(r#"{"title":"a"}"#).unwrap().group, None);
    }

    #[test]
    fn a_group_from_a_file_brings_no_controls_and_no_colour_that_is_none() {
        let read = |was: Was| {
            let tab = SavedTab { root: SavedNode::Pane(was), floats: vec![], recent: vec![], zoomed: false, name: None, names: vec![] };
            let session = clean_names(SavedSession { windows: vec![SavedWindow { tabs: vec![tab], recent: vec![] }] });
            session.contents()[0].group.clone().unwrap()
        };
        let odd = read(grouped(1, " a\x1b]0;b\n", Some("red; rm x")));
        assert_eq!((odd.name.as_str(), odd.color, odd.folded), ("a]0;b", None, true));
        assert_eq!(read(grouped(1, &"x".repeat(900), Some("#33AA55"))), SavedGroup { id: 1, name: "x".repeat(200), color: tab_color("#33AA55"), folded: true });
        assert!(tab_color("#33AA55").is_some());
    }
}
