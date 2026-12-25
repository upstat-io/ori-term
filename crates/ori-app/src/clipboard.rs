//! The system clipboard and, on Linux, the primary selection. What is there comes from the
//! program that has it, which may hang, so a thread of its own asks for it. The thread and
//! the connection are made on first use, which keeps them out of the launch.

pub mod asking;
pub mod reading;

use crate::pace::PACE;
use crate::system::Board;
use ori_vt::terminal::clip::{Part, Trouble};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

/// How long a paste may hold up the windows. What is typed after it has to come
/// after it, so they wait.
const PATIENCE: Duration = Duration::from_secs(1);
const TEXT: &str = "text/plain";
/// The most that is read from the clipboard at once, on every system.
pub const MOST: usize = 64 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Clipboard,
    /// What was last selected, pasted with the middle button.
    Primary,
}

impl Which {
    pub fn primary(primary: bool) -> Self {
        if primary { Self::Primary } else { Self::Clipboard }
    }
}

/// Data with the kind of each.
pub type Found = Vec<(String, Vec<u8>)>;
/// Is told what came of it, on the thread that did it.
type Tell<T> = Box<dyn FnOnce(Result<T, Trouble>) + Send>;

enum Job {
    Kinds(Which, Tell<Vec<String>>),
    Get(Which, Vec<String>, Tell<Found>),
    Put(Which, Vec<Part>, Tell<()>),
}

struct Worker {
    jobs: Sender<Job>,
    thread: JoinHandle<()>,
}

#[derive(Default)]
pub struct Clipboards {
    worker: Option<Worker>,
}

impl Clipboards {
    fn ask(&mut self, job: Job) {
        if self.worker.is_none() {
            let (jobs, queue) = channel();
            let thread = Builder::new().name("clipboard".into()).spawn(move || work(&queue, Board::new));
            self.worker = thread.ok().map(|thread| Worker { jobs, thread });
        }
        if let Some(worker) = &self.worker {
            let _ = worker.jobs.send(job);
        }
    }

    /// Which kinds of data there are.
    pub fn kinds(&mut self, which: Which, tell: impl FnOnce(Result<Vec<String>, Trouble>) + Send + 'static) {
        self.ask(Job::Kinds(which, Box::new(tell)));
    }

    /// Those of some kinds that there are.
    pub fn get(&mut self, which: Which, kinds: Vec<String>, tell: impl FnOnce(Result<Found, Trouble>) + Send + 'static) {
        self.ask(Job::Get(which, kinds, Box::new(tell)));
    }

    pub fn put(&mut self, which: Which, parts: Vec<Part>, tell: impl FnOnce(Result<(), Trouble>) + Send + 'static) {
        self.ask(Job::Put(which, parts, Box::new(tell)));
    }

    pub fn read(&mut self, which: Which) -> Option<String> {
        let (answer, text) = channel();
        self.get(which, vec![TEXT.into()], move |found| {
            let text = found.ok().and_then(|mut f| f.pop()).map(|(_, data)| String::from_utf8_lossy(&data).into_owned());
            let _ = answer.send(text);
        });
        self.wait(&text, PATIENCE)
    }

    fn wait(&mut self, text: &Receiver<Option<String>>, patience: Duration) -> Option<String> {
        match text.recv_timeout(patience) {
            Ok(text) => text,
            Err(RecvTimeoutError::Disconnected) => None,
            Err(RecvTimeoutError::Timeout) => {
                eprintln!("ori-term: Could not paste because the program holding the clipboard did not respond. Try copying again.");
                // It is left to its waiting, and another does what comes next.
                self.worker = None;
                None
            }
        }
    }

    /// Text that is empty is not written: it would only lose what is there.
    pub fn write(&mut self, which: Which, text: &str) {
        if !text.is_empty() {
            self.put(which, vec![Part { kinds: vec![TEXT.into()], data: text.into() }], drop);
        }
    }
}

impl Drop for Clipboards {
    fn drop(&mut self) {
        // What was copied last is handed to the system before the app ends.
        if let Some(Worker { jobs, thread }) = self.worker.take() {
            drop(jobs);
            let _ = thread.join();
        }
    }
}

/// Whoever keeps it, or nobody.
trait System {
    fn kinds(&mut self, which: Which) -> Result<Vec<String>, Trouble>;
    fn get(&mut self, which: Which, kinds: &[String]) -> Result<Found, Trouble>;
    fn put(&mut self, which: Which, parts: Vec<Part>) -> Result<(), Trouble>;
}

impl System for Board {
    fn kinds(&mut self, which: Which) -> Result<Vec<String>, Trouble> {
        Self::kinds(self, which == Which::Primary)
    }
    fn get(&mut self, which: Which, kinds: &[String]) -> Result<Found, Trouble> {
        Self::get(self, which == Which::Primary, kinds)
    }
    fn put(&mut self, which: Which, parts: Vec<Part>) -> Result<(), Trouble> {
        Self::put(self, which == Which::Primary, parts)
    }
}

fn work<S: System>(jobs: &Receiver<Job>, open: impl Fn() -> Option<S>) {
    let mut system = None;
    // Of what is copied faster than anyone could paste it, only the newest is handed on.
    let mut waiting: Vec<(Which, Vec<Part>, Tell<()>)> = Vec::new();
    let mut free = Instant::now();
    loop {
        let job = if waiting.is_empty() { jobs.recv().map_err(|_| RecvTimeoutError::Disconnected) } else { jobs.recv_timeout(free.saturating_duration_since(Instant::now())) };
        let job = match job {
            Ok(Job::Put(which, parts, tell)) => {
                if let Some(older) = waiting.iter().position(|w| w.0 == which) {
                    waiting.remove(older).2(Ok(()));
                }
                waiting.push((which, parts, tell));
                if Instant::now() < free {
                    continue;
                }
                None
            }
            Ok(other) => Some(other),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) if waiting.is_empty() => return,
            Err(RecvTimeoutError::Disconnected) => None,
        };
        if system.is_none() {
            system = open();
        }
        for (which, parts, tell) in waiting.drain(..) {
            tell(system.as_mut().ok_or(Trouble::Failed).and_then(|s| s.put(which, parts)));
            free = Instant::now() + PACE;
        }
        let there = system.as_mut().ok_or(Trouble::Failed);
        match job {
            Some(Job::Kinds(which, tell)) => tell(there.and_then(|s| s.kinds(which))),
            Some(Job::Get(which, kinds, tell)) => tell(there.and_then(|s| s.get(which, &kinds))),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keeps the last part only.
    struct Kept(Option<Part>);

    impl System for Kept {
        fn kinds(&mut self, _: Which) -> Result<Vec<String>, Trouble> {
            Ok(self.0.iter().flat_map(|p| p.kinds.clone()).collect())
        }
        fn get(&mut self, _: Which, kinds: &[String]) -> Result<Found, Trouble> {
            Ok(self.0.iter().filter(|p| p.kinds == kinds).map(|p| (p.kinds[0].clone(), p.data.clone())).collect())
        }
        fn put(&mut self, _: Which, mut parts: Vec<Part>) -> Result<(), Trouble> {
            self.0 = parts.pop();
            Ok(())
        }
    }

    fn clipboards() -> Clipboards {
        let (jobs, queue) = channel();
        let thread = Builder::new().spawn(move || work(&queue, || Some(Kept(None)))).unwrap();
        Clipboards { worker: Some(Worker { jobs, thread }) }
    }

    #[test]
    fn who_asks_is_told_when_it_is_there_and_when_there_is_no_clipboard() {
        let mut c = clipboards();
        let (told, heard) = channel();
        c.put(Which::Clipboard, vec![Part { kinds: vec!["a/b".into()], data: vec![1, 2] }], drop);
        c.kinds(Which::Clipboard, { let told = told.clone(); move |kinds| told.send(format!("{kinds:?}")).unwrap() });
        c.get(Which::Clipboard, vec!["a/b".into()], { let told = told.clone(); move |found| told.send(format!("{found:?}")).unwrap() });
        assert_eq!(heard.recv().unwrap(), r#"Ok(["a/b"])"#);
        assert_eq!(heard.recv().unwrap(), r#"Ok([("a/b", [1, 2])])"#);
        assert_eq!(c.read(Which::Clipboard), None, "there is no text");
        let (jobs, queue) = channel();
        jobs.send(Job::Kinds(Which::Primary, Box::new(move |kinds| told.send(format!("{kinds:?}")).unwrap()))).unwrap();
        drop(jobs);
        work(&queue, || None::<Kept>);
        assert_eq!(heard.recv().unwrap(), "Err(Failed)");
    }

    #[test]
    fn what_was_written_is_read() {
        let mut c = clipboards();
        c.write(Which::Clipboard, "a");
        c.write(Which::Clipboard, "");
        // Not by `read`, which gives up after a while and could do so on a busy machine.
        let (told, heard) = channel();
        c.get(Which::Clipboard, vec![TEXT.into()], move |found| told.send(found).unwrap());
        assert_eq!(heard.recv().unwrap().unwrap(), [(TEXT.to_string(), b"a".to_vec())]);
    }

    #[test]
    fn a_flood_of_copies_is_handed_on_now_and_then_and_the_last_one_always() {
        struct Counted(Kept, Sender<usize>);
        impl System for Counted {
            fn kinds(&mut self, which: Which) -> Result<Vec<String>, Trouble> {
                self.0.kinds(which)
            }
            fn get(&mut self, which: Which, kinds: &[String]) -> Result<Found, Trouble> {
                self.0.get(which, kinds)
            }
            fn put(&mut self, which: Which, parts: Vec<Part>) -> Result<(), Trouble> {
                self.1.send(1).unwrap();
                self.0.put(which, parts)
            }
        }
        let (puts, counted) = channel();
        let (jobs, queue) = channel();
        let thread = Builder::new().spawn(move || work(&queue, || Some(Counted(Kept(None), puts.clone())))).unwrap();
        let mut c = Clipboards { worker: Some(Worker { jobs, thread }) };
        let (told, heard) = channel();
        let started = Instant::now();
        for n in 0..10_000 {
            let told = told.clone();
            c.put(Which::Clipboard, vec![Part { kinds: vec![TEXT.into()], data: n.to_string().into() }], move |result| told.send(result).unwrap());
        }
        assert_eq!(c.read(Which::Clipboard).as_deref(), Some("9999"));
        let turns = started.elapsed().as_millis() / PACE.as_millis();
        c.write(Which::Clipboard, "last");
        drop((c, told));
        assert_eq!(heard.iter().filter(|r| r.is_ok()).count(), 10_000, "each is answered");
        assert!(counted.iter().sum::<usize>() as u128 <= turns + 3);
    }

    #[test]
    fn a_program_that_never_answers_is_given_up() {
        let mut c = clipboards();
        let (held, text) = channel();
        assert_eq!(c.wait(&text, Duration::ZERO), None);
        assert!(c.worker.is_none(), "the next paste gets another thread");
        drop(held);
    }
}
