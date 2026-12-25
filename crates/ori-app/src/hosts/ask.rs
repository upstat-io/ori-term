//! What ssh asks: a password, whether a machine is the right one, a second factor. It asks by
//! starting a program, which is this one, and that asks in the window.

use crate::app::{App, Signal};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use anyhow::{Context, Error, Result, bail};
use ori_api::{Door, Line};
use ori_vt::unseen::is_unseen;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use winit::event_loop::EventLoopProxy;

/// Where the answer comes from, for a program that is started to ask.
pub const ASKS: &str = "ORI_TERM_ASKS";
/// For which machine.
const FOR: &str = "ORI_TERM_ASKS_FOR";

/// Nobody reads more than this before typing a password.
const LONGEST: u64 = 4 << 10;

/// Each has a thread. More machines than this hardly ask at once, and one that is turned away
/// asks in the end as if nobody had answered.
const MOST: usize = 32;

#[derive(Debug)]
pub struct Question {
    host: String,
    words: String,
    reply: Reply,
}

/// Dropped, it says that there is no answer.
struct Reply {
    line: Arc<Line>,
    queue: Arc<Queue>,
    number: u64,
}

impl Reply {
    fn send(self, answer: &str) {
        let _ = (&*self.line).write_all(format!("{answer}\n").as_bytes());
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        self.line.end();
        self.queue.over(self.number);
    }
}

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Reply({})", self.number)
    }
}

/// The person gets one question at a time.
struct Queue {
    ask: Box<dyn Fn(Question) + Send + Sync>,
    state: Mutex<Waiting>,
}

#[derive(Default)]
struct Waiting {
    /// Those who came and have not left, whether they said anything yet or not.
    callers: usize,
    /// The one before the person.
    now: Option<u64>,
    next: VecDeque<Question>,
    last: u64,
}

impl Queue {
    fn state(&self) -> MutexGuard<'_, Waiting> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Shows the next if none is shown.
    fn go_on(&self) {
        let mut state = self.state();
        if state.now.is_some() {
            return;
        }
        let next = state.next.pop_front();
        state.now = next.as_ref().map(|q| q.reply.number);
        // Whoever gets it may answer at once.
        drop(state);
        if let Some(question) = next {
            (self.ask)(question);
        }
    }

    /// The person is done with this one.
    fn over(&self, number: u64) {
        let mut state = self.state();
        if state.now == Some(number) {
            state.now = None;
        }
        drop(state);
        self.go_on();
    }

    /// Who asked this waits no more, so it need not be shown. If it is before the person, it stays
    /// there: they may be typing, and the rest of a password must not go to another machine.
    fn left(&self, number: u64) {
        let mut state = self.state();
        let at = state.next.iter().position(|q| q.reply.number == number);
        let gone = at.and_then(|at| state.next.remove(at));
        drop(state);
        drop(gone);
    }

    /// Hears one caller to the end.
    fn serve(self: &Arc<Self>, line: Line) {
        let line = Arc::new(line);
        let mut asked = String::new();
        let mut reader = BufReader::new((&*line).take(LONGEST));
        let read = reader.read_line(&mut asked).map_err(Error::from).and_then(|_| Ok(serde_json::from_str(&asked)?));
        let Ok((host, words)) = read else { return };
        let number = {
            let mut state = self.state();
            state.last += 1;
            let number = state.last;
            state.next.push_back(Question { host, words, reply: Reply { line: line.clone(), queue: self.clone(), number } });
            number
        };
        self.go_on();
        // It says nothing more. This ends once it was answered, or has left.
        let _ = (&*line).read(&mut [0]);
        self.left(number);
    }
}

/// The place where questions arrive, for as long as there is a line that may ask.
pub struct Asking {
    path: PathBuf,
    over: Arc<AtomicBool>,
}

impl Asking {
    pub fn begin(proxy: &EventLoopProxy<Signal>) -> Result<Self> {
        let proxy = proxy.clone();
        let path = crate::control::home().join(format!("ori-ask-{}", std::process::id()));
        Self::at(path, move |question| drop(proxy.send_event(Signal::Asked(question))))
    }

    fn at(path: PathBuf, ask: impl Fn(Question) + Send + Sync + 'static) -> Result<Self> {
        let door = Door::open(&path).with_context(|| format!("listening at {}", path.display()))?;
        let over = Arc::new(AtomicBool::new(false));
        let ended = over.clone();
        let queue = Arc::new(Queue { ask: Box::new(ask), state: Mutex::default() });
        thread::Builder::new().name("questions".into()).stack_size(128 << 10).spawn(move || {
            loop {
                let came = door.next();
                if ended.load(Ordering::SeqCst) {
                    return;
                }
                let Some(line) = came else { continue };
                if queue.state().callers >= MOST {
                    continue;
                }
                queue.state().callers += 1;
                // Each by itself, so that one who says nothing keeps nobody from asking.
                let own = queue.clone();
                let serve = move || {
                    own.serve(line);
                    own.state().callers -= 1;
                };
                if thread::Builder::new().name("question".into()).stack_size(128 << 10).spawn(serve).is_err() {
                    queue.state().callers -= 1;
                }
            }
        })?;
        Ok(Self { path, over })
    }

    /// What has ssh ask here.
    pub fn variables(&self, host: &str) -> Result<Vec<(&'static str, OsString)>> {
        // Without the second, it would ask in the terminal the app was started in.
        let mut all = vec![("SSH_ASKPASS", crate::owner::ourselves()?.into()), ("SSH_ASKPASS_REQUIRE", "force".into()), (ASKS, self.path.clone().into()), (FOR, host.into())];
        // The ssh that came with Windows 10 does not know the second, and starts a program to
        // ask only where there is a screen of X. It never looks which, so this names none.
        if cfg!(windows) && std::env::var_os("DISPLAY").is_none() {
            all.push(("DISPLAY", "none".into()));
        }
        Ok(all)
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
        // Its thread sleeps until somebody comes.
        let _ = Line::to(&self.path);
        if cfg!(unix) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The program that ssh starts with its question: asks at that socket, and prints the answer.
pub fn answer(socket: &OsStr, words: &str) -> Result<()> {
    let answer = answered(Path::new(socket), &std::env::var(FOR).unwrap_or_default(), words)?;
    Ok(std::io::stdout().write_all(answer.as_bytes())?)
}

fn answered(socket: &Path, host: &str, words: &str) -> Result<String> {
    let line = Line::to(socket)?;
    // In one piece: whoever hears it reads until its end.
    (&line).write_all(format!("{}\n", serde_json::to_string(&(host, words))?).as_bytes())?;
    let mut answer = String::new();
    BufReader::new(&line).read_line(&mut answer)?;
    if answer.is_empty() {
        bail!("the ssh question was canceled");
    }
    Ok(answer)
}

#[derive(Debug, PartialEq)]
enum Asked {
    /// Whether this is the key of the machine.
    Key(String),
    Secret(String),
}

fn read(words: &str) -> Asked {
    let clean = |text: &str| text.chars().filter(|c| !is_unseen(*c)).collect::<String>().trim().to_string();
    if words.contains("(yes/no") {
        let key = words.split_whitespace().find(|w| w.starts_with("SHA256:"));
        return Asked::Key(clean(key.unwrap_or_default().trim_end_matches('.')));
    }
    Asked::Secret(clean(&words.lines().collect::<Vec<_>>().join(" ")))
}

/// What is before the person for it. A password shows nowhere and is told to nobody but ssh.
fn picker(host: &str, words: &str) -> Picker {
    let item = |title: &str, detail: String, choice| Item { title: title.into(), detail, keys: String::new(), also: String::new(), choice };
    let no = item("Do not connect", String::new(), Choice::Value(Value::Null));
    match read(words) {
        // Enter alone must not trust a stranger.
        Asked::Key(key) => Picker::question(format!("This is the first ssh connection to {host}. Does the key below belong to that computer?"), vec![no, item("Trust key and connect", key, Choice::Value("yes".into()))]),
        Asked::Secret(words) => Picker::secret(if words.is_empty() { host.into() } else { words }, vec![item("Send password", host.into(), Choice::Typed), no]),
    }
}

impl App {
    /// Asks the person what ssh wants to know.
    pub fn ssh_asks(&mut self, question: Question) {
        let Question { host, words, reply } = question;
        let picker = picker(&host, &words);
        // Where the machine is shown, or else wherever there is a window.
        let shows = |w: &ori_mux::Window| w.tabs().iter().flat_map(|t| t.panes()).any(|p| self.hosts.of(p.content) == Some(&host));
        let window = self.session.windows().iter().find(|w| shows(w)).map(|w| w.id());
        let at = self.windows.iter().position(|w| Some(w.id) == window).unwrap_or(0);
        if at >= self.windows.len() {
            return;
        }
        let done = move |answer: std::result::Result<Value, String>| {
            if let Some(answer) = answer.ok().as_ref().and_then(Value::as_str) {
                reply.send(answer);
            }
        };
        self.open_overlay(at, Open::list(picker), Some(Box::new(done)));
        self.emit(super::ASKS, &json!({ "host": host }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    /// Where to ask in a test, and what is asked there.
    fn asking(name: &str) -> (PathBuf, Asking, Receiver<Question>) {
        let own = format!("{name}{}", std::process::id());
        let path = if cfg!(windows) {
            PathBuf::from(format!(r"\\.\pipe\ori-test-{own}"))
        } else {
            // The path of a socket may only be about a hundred letters long.
            Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).ancestors().nth(2).unwrap().join(".local/test").join(own).join("s")
        };
        let (told, asked) = channel();
        let asking = Asking::at(path.clone(), move |question| told.send(question).unwrap()).unwrap();
        (path, asking, asked)
    }

    #[test]
    fn who_says_nothing_keeps_nobody_from_asking_and_the_person_gets_one_question_at_a_time() {
        let (path, asking, asked) = asking("ask");
        let silent = Line::to(&path).unwrap();
        thread::scope(|scope| {
            let both = ["one", "two"].map(|host| (host, scope.spawn({ let path = &path; move || answered(path, host, "password:").unwrap() })));
            for _ in 0..2 {
                let Question { host, reply, .. } = asked.recv().unwrap();
                assert!(asked.try_recv().is_err(), "both at once");
                reply.send(&format!("for {host}"));
            }
            for (host, answer) in both {
                assert_eq!(answer.join().unwrap(), format!("for {host}\n"));
            }
            // One that the person does not answer.
            let third = scope.spawn(|| answered(&path, "three", "password:"));
            drop(asked.recv().unwrap());
            assert!(third.join().unwrap().is_err());
        });
        drop((silent, asking));
        let _ = path.parent().filter(|_| cfg!(unix)).map(std::fs::remove_dir_all);
    }

    #[test]
    fn a_password_goes_to_who_asked_and_is_kept_and_told_nowhere() {
        const SECRET: &str = "correct horse";
        let (path, asking, asked) = asking("kept");
        let mut picker = picker("laptop", "me@laptop's password: ");
        picker.field.insert(SECRET);
        assert!(!picker.state().to_string().contains("horse"));
        assert_eq!(picker.id, None, "a plugin that follows a list hears what is typed");
        picker.field.select_all();
        assert!(!picker.line().selected().contains("horse"), "it can be copied");
        thread::scope(|scope| {
            let one = scope.spawn(|| answered(&path, "laptop", "password:"));
            let question = asked.recv().unwrap();
            let queue = question.reply.queue.clone();
            question.reply.send(SECRET);
            assert_eq!(one.join().unwrap().unwrap(), format!("{SECRET}\n"));
            assert!(queue.state().next.is_empty());
            // If there is no answer to the next, nothing that was said before takes its place.
            let two = scope.spawn(|| answered(&path, "laptop", "password:"));
            let question = asked.recv().unwrap();
            assert!(!format!("{question:?}").contains("horse"));
            drop(question);
            assert_eq!(format!("{:#}", two.join().unwrap().unwrap_err()), "the ssh question was canceled");
        });
        drop(asking);
        let _ = path.parent().filter(|_| cfg!(unix)).map(std::fs::remove_dir_all);
    }

    #[cfg(unix)]
    #[test]
    fn what_ssh_asks_goes_through_no_place_that_others_can_enter() {
        use std::os::unix::fs::PermissionsExt;
        let (path, asking, asked) = asking("open");
        let folder = path.parent().unwrap();
        let may = |mode| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(std::fs::metadata(folder).unwrap().permissions().mode() & 0o777, 0o700);
        may(0o755);
        // Neither side trusts it: another could listen there, or hear the answer.
        assert!(answered(&path, "laptop", "password:").is_err() && asked.try_recv().is_err());
        assert!(Asking::at(folder.join("other"), |_| {}).is_err());
        may(0o700);
        drop(asking);
        let _ = std::fs::remove_dir_all(folder);
    }

    #[test]
    fn a_caller_that_leaves_makes_room_and_there_is_a_most_of_them() {
        let (path, asking, asked) = asking("room");
        let say = |line: &Line, host: &str| (&*line).write_all(format!("[\"{host}\",\"password:\"]\n").as_bytes()).unwrap();
        let until = |right: &dyn Fn(&Waiting) -> bool, queue: &Queue| {
            while !right(&queue.state()) {
                thread::yield_now();
            }
        };
        // One is killed while its question is before the person, and one while it waits.
        let [shown, waits, next] = ["shown", "waits", "next"].map(|host| {
            let line = Line::to(&path).unwrap();
            say(&line, host);
            line
        });
        let old = asked.recv().unwrap();
        let queue = old.reply.queue.clone();
        until(&|s| s.next.len() == 2, &queue);
        let before = old.host.clone();
        let others: Vec<_> = [("shown", &shown), ("waits", &waits), ("next", &next)].into_iter().filter(|o| o.0 != before).collect();
        [&shown, &waits, &next].into_iter().zip(["shown", "waits", "next"]).find(|o| o.1 == before).unwrap().0.end();
        others[0].1.end();
        // Their threads are gone, and yet nothing else takes the place of what the person sees.
        until(&|s| s.callers == 1 && s.next.len() == 1, &queue);
        assert!(asked.try_recv().is_err(), "it was replaced while the person may be typing");
        drop(old);
        let last = asked.recv().unwrap();
        assert_eq!(last.host, others[1].0);
        drop(last);
        until(&|s| s.callers == 0, &queue);
        // All places are taken by such as say nothing.
        let silent: Vec<_> = (0..MOST).map(|_| Line::to(&path).unwrap()).collect();
        let turned_away = Line::to(&path).unwrap();
        assert!(!matches!((&turned_away).read(&mut [0]), Ok(1..)));
        drop(silent);
        until(&|s| s.callers == 0, &queue);
        let late = Line::to(&path).unwrap();
        say(&late, "late");
        assert_eq!(asked.recv().unwrap().host, "late");
        drop(asking);
        let _ = path.parent().filter(|_| cfg!(unix)).map(std::fs::remove_dir_all);
    }

    #[test]
    fn an_ssh_that_asks_only_where_there_is_a_screen_asks_too() {
        let (_, asking, _questions) = asking("screen");
        let all = asking.variables("there").unwrap();
        // Elsewhere the person's own is the only one, as ssh hands it on if they want that.
        let own = std::env::var_os("DISPLAY").is_some();
        assert_eq!(all.iter().any(|(name, _)| *name == "DISPLAY"), cfg!(windows) && !own);
        assert!(all.iter().any(|(name, value)| *name == "SSH_ASKPASS_REQUIRE" && value == "force"));
    }

    #[test]
    fn a_new_key_is_told_from_a_password() {
        let new = "The authenticity of host 'laptop (100.1.2.3)' can't be established.\nED25519 key fingerprint is SHA256:abc/def+1.\nThis key is not known by any other names.\nAre you sure you want to continue connecting (yes/no/[fingerprint])? ";
        assert_eq!(read(new), Asked::Key("SHA256:abc/def+1".into()));
        assert_eq!(read("me@laptop's password: \x07"), Asked::Secret("me@laptop's password:".into()));
    }
}
