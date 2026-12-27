//! Puts down what is open, in a thread, as a disk may sleep. What cannot be written is tried
//! again until it can, together with whatever is newer by then, so that nothing is missing
//! after a disk was full for a while.

use super::{forget, texts};
use ori_config::file::{How, folder, replace};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{Builder, JoinHandle};
use std::time::Duration;

/// From a failure to the next try, which doubles with each up to the longest.
pub const PAUSES: [Duration; 2] = [Duration::from_secs(5), Duration::from_secs(300)];

/// All that one writing puts down.
#[derive(Debug, Default, PartialEq)]
pub struct Page {
    pub text: String,
    /// The texts of panes that are new, by the names of their files.
    pub fresh: Vec<(OsString, Vec<u8>)>,
    /// Those that `text` speaks of. Others go.
    pub named: Vec<PathBuf>,
    /// The files of others, which go once this is safe.
    pub old: Vec<PathBuf>,
}

impl Page {
    /// Takes along what an older one still had to do.
    fn over(mut self, older: Self) -> Self {
        let missed: Vec<_> = older.fresh.into_iter().filter(|(name, _)| self.fresh.iter().all(|(n, _)| n != name)).collect();
        self.fresh.extend(missed);
        self.old.extend(older.old);
        self
    }

    /// If all that the app keeps was taken away while it ran, nothing is written and all is well.
    fn write(&self, path: &Path) -> std::io::Result<()> {
        if !path.parent().map_or(Ok(true), folder)? {
            return Ok(());
        }
        texts::write(path, &self.fresh, &self.named)?;
        // Once the files of others are gone, a power cut must not find this one empty.
        replace(path, self.text.as_bytes(), How { private: true, synced: !self.old.is_empty() })?;
        self.old.iter().for_each(|f| forget(f));
        Ok(())
    }
}

#[derive(Default)]
struct Desk {
    next: Option<Page>,
    /// A thread is there, and sees whatever is laid down next.
    busy: bool,
    failing: bool,
    /// The app ends: what fails now is not tried again.
    last: bool,
}

/// Where pages are laid down for the thread that writes them. It ends when none is left.
pub struct Writing {
    desk: Arc<(Mutex<Desk>, Condvar)>,
    pause: Duration,
    thread: Option<JoinHandle<()>>,
}

impl Default for Writing {
    fn default() -> Self {
        Self { desk: Arc::default(), pause: PAUSES[0], thread: None }
    }
}

impl Writing {
    pub fn put(&mut self, path: PathBuf, page: Page) -> std::io::Result<()> {
        let mut desk = lock(&self.desk.0);
        desk.next = Some(match desk.next.take() {
            Some(older) => page.over(older),
            None => page,
        });
        self.desk.1.notify_all();
        if !desk.busy {
            let (shared, pause) = (self.desk.clone(), self.pause);
            self.thread = Some(Builder::new().name("keep".into()).stack_size(256 << 10).spawn(move || work(&path, &shared, pause))?);
            desk.busy = true;
        }
        Ok(())
    }

    /// Waits for what is being written, and has it tried only once more if it fails. What was
    /// not begun is written as well if it is `wanted`.
    pub fn end(&mut self, wanted: bool) {
        let mut desk = lock(&self.desk.0);
        desk.last = true;
        if !wanted {
            desk.next = None;
        }
        drop(desk);
        self.desk.1.notify_all();
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

fn work(path: &Path, (desk, news): &(Mutex<Desk>, Condvar), first: Duration) {
    let mut pause = first;
    let mut now = lock(desk);
    while let Some(page) = now.next.take() {
        drop(now);
        let done = page.write(path);
        now = lock(desk);
        let told = std::mem::replace(&mut now.failing, done.is_err());
        let Err(error) = done else {
            pause = first;
            continue;
        };
        if !told {
            eprintln!("ori-term: Could not save open windows and tabs, so they will not reopen next time ({}: {error})", path.display());
        }
        let newer = now.next.take();
        if now.last && newer.is_none() {
            break;
        }
        now.next = Some(match newer {
            Some(newer) => newer.over(page),
            None => page,
        });
        news.notify_all();
        if now.last {
            continue;
        }
        now = news.wait_timeout(now, pause).unwrap_or_else(PoisonError::into_inner).0;
        pause = (pause * 2).min(PAUSES[1]);
    }
    now.busy = false;
    news.notify_all();
}

fn lock(desk: &Mutex<Desk>) -> MutexGuard<'_, Desk> {
    desk.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
impl Writing {
    /// Waits until all is written.
    pub fn done(&self) {
        drop(self.desk.1.wait_while(lock(&self.desk.0), |d| d.busy).unwrap());
    }

    /// Waits until a try has failed. The next follows soon.
    pub fn failed(&self) {
        drop(self.desk.1.wait_while(lock(&self.desk.0), |d| !d.failing).unwrap());
    }

    pub fn fails(&self) -> bool {
        lock(&self.desk.0).failing
    }

    pub fn hurry(&mut self) {
        self.pause = Duration::from_millis(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_page_takes_along_what_an_older_one_had_to_do() {
        let page = |text: &str, fresh: &[(&str, &str)], old: &[&str]| Page {
            text: text.into(),
            fresh: fresh.iter().map(|(n, t)| (n.into(), t.as_bytes().to_vec())).collect(),
            named: vec![],
            old: old.iter().map(Into::into).collect(),
        };
        let both = page("new", &[("1.text", "new")], &["b"]).over(page("old", &[("1.text", "old"), ("2.text", "two")], &["a"]));
        assert_eq!(both, page("new", &[("1.text", "new"), ("2.text", "two")], &["b", "a"]));
    }
}
