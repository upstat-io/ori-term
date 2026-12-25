//! Whether folders are there, asked of all at once. One may be on a network that hangs, and then
//! the question never comes back: it is asked on a thread of its own, and only that long.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread::Builder;
use std::time::{Duration, Instant};

/// How long the windows wait for the answers. Those of a disk come well within it, so that a
/// shell starts as early as if nobody had asked.
const NEAR: Duration = Duration::from_millis(10);
/// How long all folders together may take to answer. A pane that loses its folder is worse than
/// one that comes late, and a busy machine is slow to answer too.
pub const LIMIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    There,
    Gone,
    /// It may be there, but it cannot be used, for this reason.
    Barred(String),
    /// Nothing was heard of it in time.
    Silent,
}

pub type Heard = Vec<(PathBuf, Answer)>;

pub fn look(folder: &Path) -> Answer {
    match folder.metadata() {
        Ok(is) if is.is_dir() => Answer::There,
        Ok(_) => Answer::Gone,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => Answer::Gone,
        Err(e) => Answer::Barred(e.to_string()),
    }
}

/// Folders that were asked, and have not all answered.
pub struct Asked {
    waits: BTreeSet<PathBuf>,
    told: Receiver<(PathBuf, Answer)>,
}

/// Asks them. The earlier that is done, the more of them have answered by the time it counts: on
/// a busy machine a thread may be a while until it runs.
pub fn ask(folders: BTreeSet<PathBuf>, look: impl Fn(&Path) -> Answer + Clone + Send + 'static) -> Asked {
    let (tell, told) = channel();
    for folder in &folders {
        let (tell, look, folder) = (tell.clone(), look.clone(), folder.clone());
        // One that cannot be asked is silent.
        let _ = Builder::new().name("look".into()).spawn(move || {
            let answer = look(&folder);
            let _ = tell.send((folder, answer));
        });
    }
    Asked { waits: folders, told }
}

impl Asked {
    /// The next answer, unless there is none until then.
    fn next(&mut self, until: Instant) -> Option<(PathBuf, Answer)> {
        if self.waits.is_empty() {
            return None;
        }
        let heard = self.told.recv_timeout(until.saturating_duration_since(Instant::now())).ok()?;
        self.waits.remove(&heard.0);
        Some(heard)
    }

    /// Gives what is known at once. All others are told to `late` as they answer, and what is
    /// still silent at the limit is told then. The limit counts from here: until now the machine
    /// may have been too busy for them to answer.
    pub fn answers(mut self, limit: Duration, late: impl Fn(Heard) + Send + 'static) -> Heard {
        let began = Instant::now();
        let mut heard: Heard = std::iter::from_fn(|| self.next(began + NEAR.min(limit))).collect();
        if self.waits.is_empty() {
            return heard;
        }
        let silent = |folders: BTreeSet<PathBuf>| folders.into_iter().map(|f| (f, Answer::Silent));
        let left = self.waits.clone();
        let wait = move || {
            while let Some(heard) = self.next(began + limit) {
                late(vec![heard]);
            }
            if !self.waits.is_empty() {
                late(silent(self.waits).collect());
            }
        };
        if Builder::new().name("folders".into()).spawn(wait).is_err() {
            heard.extend(silent(left));
        }
        heard
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Sender;
    use std::sync::{Arc, Mutex};

    /// What no test should ever wait for.
    const LONG: Duration = Duration::from_secs(600);

    fn named(names: &[&str]) -> BTreeSet<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    /// A look that answers for folders called `there` at once, and for others when it is let.
    fn hanging() -> (Sender<()>, impl Fn(&Path) -> Answer + Clone + Send + 'static) {
        let (let_go, held) = channel::<()>();
        let held: Arc<Mutex<Receiver<()>>> = Arc::new(Mutex::new(held));
        (let_go, move |folder: &Path| {
            if !folder.starts_with("there") {
                let _ = held.lock().unwrap().recv();
            }
            Answer::There
        })
    }

    #[test]
    fn a_folder_is_there_and_a_file_is_none() {
        let us = std::env::current_exe().unwrap();
        assert_eq!(look(us.parent().unwrap()), Answer::There);
        assert_eq!(look(&us), Answer::Gone);
        assert_eq!(look(&us.with_file_name("none")), Answer::Gone);
        assert_eq!(look(&us.join("none")), Answer::Gone);
    }

    #[test]
    fn a_folder_that_answers_late_is_still_there() {
        let ((let_go, look), (tell, told)) = (hanging(), channel());
        let first = ask(named(&["slow"]), look).answers(LONG, move |heard| tell.send(heard).unwrap());
        assert_eq!(first, []);
        let_go.send(()).unwrap();
        assert_eq!(told.recv().unwrap(), [("slow".into(), Answer::There)]);
        assert!(told.recv().is_err(), "it is told once");
    }

    #[test]
    fn those_that_answered_since_they_were_asked_are_known_at_once() {
        let (tell, told) = channel();
        named(&["a", "b"]).into_iter().for_each(|f| tell.send((f, Answer::There)).unwrap());
        let asked = Asked { waits: named(&["a", "b"]), told };
        // Even with no time left.
        assert_eq!(asked.answers(Duration::ZERO, |_| panic!("nothing is late")).len(), 2);
    }

    #[test]
    fn many_that_hang_take_the_limit_once_and_keep_no_other() {
        const LIMIT: Duration = Duration::from_millis(300);
        let ((_held, look), (tell, told)) = (hanging(), channel());
        let mut all: BTreeSet<PathBuf> = (0..10).map(|n| format!("hangs {n}").into()).collect();
        let hang = all.clone();
        all.insert("there".into());
        let began = Instant::now();
        let mut heard = ask(all, look).answers(LIMIT, move |heard| tell.send(heard).unwrap());
        told.iter().for_each(|h| heard.extend(h));
        // A busy machine may be late, but not by the limit of each of the others.
        assert!((LIMIT..LIMIT * 9).contains(&began.elapsed()), "{:?}", began.elapsed());
        heard.sort_by(|a, b| a.0.cmp(&b.0));
        let wanted: Heard = hang.into_iter().map(|f| (f, Answer::Silent)).chain([("there".into(), Answer::There)]).collect();
        assert_eq!(heard, wanted);
    }

    #[test]
    fn nothing_is_left_to_wait_for_when_all_are_there() {
        let (looked, late) = (Arc::new(Mutex::new(Vec::new())), channel());
        let seen = looked.clone();
        let look = move |folder: &Path| {
            seen.lock().unwrap().push(folder.to_path_buf());
            Answer::There
        };
        let mut heard = ask(named(&["a", "b", "a"]), look).answers(LONG, move |heard| late.0.send(heard).unwrap());
        // On a busy machine some may come after all, but none waits for the limit.
        late.1.iter().for_each(|h| heard.extend(h));
        heard.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(heard, [("a".into(), Answer::There), ("b".into(), Answer::There)]);
        looked.lock().unwrap().sort();
        assert_eq!(*looked.lock().unwrap(), [PathBuf::from("a"), "b".into()], "each is asked once");
    }
}
