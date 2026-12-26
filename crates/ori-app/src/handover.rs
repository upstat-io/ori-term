//! A new start that gives what it was asked for to the app that runs, which opens a tab for it.
//!
//! What a person started must neither be lost nor run twice, whichever of the two hangs or dies.
//! So the new start decides: the app asks once it is about to open the tab, and is told to go on
//! once at most. Until then the new start may still do it by itself, and after that it does not.

use ori_api::{Door, Line};
use ori_pty::Spec;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread::Builder;
use std::time::Duration;

/// The longest request, in bytes. Systems give a new program no more than about this.
const LONGEST: u64 = 4 << 20;
/// How long the app waits for a request to be whole, and holds up others that long.
const WHOLE: Duration = Duration::from_secs(1);
/// How long the window waits for the word to go on, from a program that waits to give it.
const WORD: Duration = Duration::from_millis(300);
/// What says on which desktop of Linux a window appears.
const DESKTOP: [&str; 2] = ["WAYLAND_DISPLAY", "DISPLAY"];

/// How long the new start waits.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    /// Until the app asks. After that the new start opens a window of its own.
    pub asked: Duration,
    /// From its word until the tab is there.
    pub opened: Duration,
}

impl Default for Patience {
    fn default() -> Self {
        Self { asked: Duration::from_secs(1), opened: Duration::from_secs(5) }
    }
}

/// What a start and the app must have in common.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Place {
    /// Another version may mean something else by the same words.
    version: String,
    settings: PathBuf,
    /// Somebody who comes from afar has another one, or none.
    desktop: [Option<String>; 2],
}

impl Place {
    pub fn new(settings: &Path, variable: impl Fn(&str) -> Option<String>) -> Self {
        Self { version: env!("CARGO_PKG_VERSION").into(), settings: settings.into(), desktop: DESKTOP.map(variable) }
    }
}

/// What a new start was asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    place: Place,
    pub spec: Spec,
    /// All variables of the new start.
    variables: BTreeMap<String, String>,
    /// By which the desktop lets the window come to the front.
    pub token: Option<String>,
}

impl Request {
    pub fn new(settings: &Path, spec: Spec, variables: BTreeMap<String, String>, token: Option<String>) -> Self {
        Self { place: Place::new(settings, |name| variables.get(name).cloned()), spec, variables, token }
    }

    /// Nothing if there is anything in it that is not known, or it is for another place.
    fn read(line: &str, here: &Place) -> Option<Self> {
        let whole: Value = serde_json::from_str(line).ok()?;
        let request: Self = serde_json::from_value(whole.clone()).ok()?;
        // What was passed over in reading is missing here, at any depth.
        let known = serde_json::to_value(&request).ok()? == whole;
        (known && request.place == *here).then_some(request)
    }

    /// What to start, with the variables of the new start and not those of the app, whose names
    /// are given.
    pub fn into_spec(self, own: impl IntoIterator<Item = String>) -> Spec {
        let Self { mut spec, variables, .. } = self;
        let mut environment: BTreeMap<_, _> = own.into_iter().map(|name| (name, None)).collect();
        environment.extend(variables.into_iter().map(|(name, value)| (name, Some(value))));
        // What the start itself asked for comes last.
        environment.append(&mut spec.environment);
        Spec { environment, ..spec }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Word {
    /// The app is about to open the tab.
    May,
    Go,
    Opened,
    /// It has not opened it and never will.
    Refused,
}

/// What became of a request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Handed {
    Opened,
    /// Nobody has run it, and nobody will.
    Not,
    /// The app was told to go on and died, or says nothing more. Nobody knows whether it ran.
    Unsure,
}

fn write(mut line: &Line, what: &impl Serialize) -> Result<()> {
    let mut text = serde_json::to_vec(what)?;
    text.push(b'\n');
    line.write_all(&text)
}

/// Writes what is given first, and passes on every line that comes. A thread does it, since
/// a line has no deadline of its own. It ends with the line.
fn listen(line: &Arc<Line>, first: Option<Vec<u8>>) -> Result<Receiver<String>> {
    let (sender, lines) = channel();
    let line = line.clone();
    Builder::new().name("handover".into()).stack_size(256 << 10).spawn(move || {
        let mut end = &*line;
        if first.is_some_and(|first| end.write_all(&first).is_err()) {
            return;
        }
        let mut reader = BufReader::new(end);
        loop {
            let mut text = String::new();
            let read = reader.by_ref().take(LONGEST).read_line(&mut text);
            if !read.is_ok_and(|read| read > 0) || !text.ends_with('\n') || sender.send(text).is_err() {
                return;
            }
        }
    })?;
    Ok(lines)
}

/// Waits for a word. Nothing if none came in time or another line did.
fn word(lines: &Receiver<String>, within: Duration) -> Option<Word> {
    serde_json::from_str(&lines.recv_timeout(within).ok()?).ok()
}

/// Gives the request to the app that listens there.
pub fn hand(line: Line, request: &Request, patience: Patience) -> Handed {
    let Ok(mut text) = serde_json::to_vec(request) else { return Handed::Not };
    text.push(b'\n');
    if text.len() as u64 > LONGEST {
        return Handed::Not;
    }
    let line = Arc::new(line);
    let handed = said(&line, text, patience);
    line.end();
    handed
}

fn said(line: &Arc<Line>, request: Vec<u8>, patience: Patience) -> Handed {
    let Ok(lines) = listen(line, Some(request)) else { return Handed::Not };
    // Unless it asks in time, it is never told to go on. A word that cannot be written has not
    // arrived either.
    if word(&lines, patience.asked) != Some(Word::May) || write(line, &Word::Go).is_err() {
        return Handed::Not;
    }
    match word(&lines, patience.opened) {
        Some(Word::Opened) => Handed::Opened,
        Some(Word::Refused) => Handed::Not,
        _ => Handed::Unsure,
    }
}

/// The other end, which hears that it was refused unless something else is put here.
struct Answer(Arc<Line>, Word);

impl Drop for Answer {
    fn drop(&mut self) {
        // Whoever has left has decided by itself.
        let _ = write(&self.0, &self.1);
        self.0.end();
    }
}

/// A request that waits for the window. One that is let go of is refused.
pub struct Asked {
    request: Request,
    answer: Answer,
    lines: Receiver<String>,
}

/// The tab may be opened now, and by nobody else. Without `opened` it counts as refused.
pub struct Opening(Answer);

impl Opening {
    pub fn opened(mut self) {
        self.0.1 = Word::Opened;
    }
}

impl Asked {
    fn read(line: Line, here: &Place, alike: fn(&Line) -> bool) -> Option<Self> {
        let line = Arc::new(line);
        // Said also to one whose request is not understood, so that it need not wait.
        let answer = Answer(line.clone(), Word::Refused);
        let lines = listen(&line, None).ok()?;
        let text = lines.recv_timeout(WHOLE).ok()?;
        // Not every system knows who came before something of theirs was read.
        let request = Some(text).filter(|_| alike(&line)).and_then(|text| Request::read(&text, here))?;
        Some(Self { request, answer, lines })
    }

    /// Asks whether the tab is still wanted, right before it is opened. Nothing if the new
    /// start has gone its own way.
    pub fn begin(self) -> Option<(Request, Opening)> {
        write(&self.answer.0, &Word::May).ok()?;
        (word(&self.lines, WORD) == Some(Word::Go)).then_some((self.request, Opening(self.answer)))
    }
}

/// Where new starts reach the app. There only while the settings want it.
pub struct Way {
    path: PathBuf,
    ended: Arc<AtomicBool>,
}

impl Way {
    /// `take` gets each request, and `alike` says who may make one.
    pub fn open(path: &Path, here: Place, alike: fn(&Line) -> bool, take: impl Fn(Asked) + Send + 'static) -> Result<Self> {
        let door = Door::open(path)?;
        let ended = Arc::new(AtomicBool::new(false));
        let over = ended.clone();
        // One after the other, so that many of them cost no more than one.
        Builder::new().name("starts".into()).stack_size(256 << 10).spawn(move || {
            while !over.load(Ordering::SeqCst) {
                // It may have ended while somebody took their time.
                let asked = door.next().and_then(|line| Asked::read(line, &here, alike)).filter(|_| !over.load(Ordering::SeqCst));
                asked.into_iter().for_each(&take);
            }
        })?;
        Ok(Self { path: path.into(), ended })
    }
}

impl Drop for Way {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
        // The thread sleeps until somebody comes. Nobody waits for its end here, as that takes
        // as long as whoever is with it.
        drop(Line::to(&self.path));
        if cfg!(unix) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(60);
    const SHORT: Duration = Duration::from_millis(50);
    const PATIENT: Patience = Patience { asked: LONG, opened: LONG };

    /// A place of its own to listen at, removed afterwards.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test");
            std::fs::create_dir_all(&tests).unwrap();
            // The path of a socket is limited to about a hundred bytes.
            Self(tests.canonicalize().unwrap().join(format!("h{name}{}", std::process::id())))
        }

        fn path(&self) -> PathBuf {
            if cfg!(windows) { Path::new(r"\\.\pipe").join(self.0.file_name().unwrap()) } else { self.0.join("s") }
        }

        fn way(&self, alike: fn(&Line) -> bool, take: impl Fn(Asked) + Send + 'static) -> Way {
            Way::open(&self.path(), here(), alike, take).unwrap()
        }

        fn hand(&self, request: &Request, patience: Patience) -> Handed {
            hand(Line::to_alike(&self.path()).unwrap(), request, patience)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn here() -> Place {
        Place::new(Path::new("/somewhere/settings.toml"), |name| (name == "DISPLAY").then(|| ":1".into()))
    }

    fn variables(all: &[(&str, &str)]) -> BTreeMap<String, String> {
        all.iter().map(|(name, value)| (name.to_string(), value.to_string())).collect()
    }

    fn request() -> Request {
        let spec = Spec { command: vec!["vim".into(), "a\nb".into()], directory: Some("/srv".into()), environment: [("GONE".to_string(), None)].into(), ..Spec::default() };
        Request::new(&here().settings, spec, variables(&[("DISPLAY", ":1"), ("GONE", "2")]), Some("token".into()))
    }

    /// The other end goes without a word, as when a process is gone.
    fn dies(answer: Answer) {
        answer.0.end();
    }

    /// Hands a request over to an app that does this with it, and tells what became of it for
    /// the new start and what the app has to say.
    fn tried<T: Send + 'static>(name: &str, app: fn(Asked) -> T) -> (Handed, T) {
        let scratch = Scratch::new(name);
        let (sender, says) = channel();
        let _way = scratch.way(Line::is_alike, move |asked| sender.send(app(asked)).unwrap());
        (scratch.hand(&request(), PATIENT), says.recv().unwrap())
    }

    #[test]
    fn the_app_gets_all_that_the_new_start_was_asked_for() {
        let (handed, got) = tried("a", |asked| {
            let (got, opening) = asked.begin().unwrap();
            opening.opened();
            got
        });
        assert_eq!((handed, &got), (Handed::Opened, &request()));
        let spec = got.into_spec(["DISPLAY", "APPS_OWN"].map(String::from));
        assert_eq!((spec.command, spec.directory), (request().spec.command, request().spec.directory));
        assert_eq!(spec.environment, [("DISPLAY".to_string(), Some(":1".to_string())), ("APPS_OWN".into(), None), ("GONE".into(), None)].into());
    }

    #[test]
    fn what_the_app_does_not_take_is_left_to_the_new_start() {
        // It lets go of the request, before it was told to go on and after that.
        assert_eq!(tried("b", drop).0, Handed::Not);
        assert_eq!(tried("c", |asked| drop(asked.begin().unwrap())).0, Handed::Not);
    }

    #[test]
    fn an_app_that_hangs_opens_nothing_later() {
        let scratch = Scratch::new("d");
        let (sender, held) = channel();
        let _way = scratch.way(Line::is_alike, move |asked| sender.send(asked).unwrap());
        assert_eq!(scratch.hand(&request(), Patience { asked: SHORT, opened: LONG }), Handed::Not);
        assert!(held.recv().unwrap().begin().is_none(), "the new start has run it by itself");
    }

    #[test]
    fn an_app_that_dies_leaves_doubt_only_if_it_was_told_to_go_on() {
        assert_eq!(tried("e", |asked| dies(asked.answer)).0, Handed::Not);
        assert_eq!(tried("f", |asked| dies(asked.begin().unwrap().1.0)).0, Handed::Unsure);
        // One that says nothing more is the same.
        let scratch = Scratch::new("g");
        let (sender, held) = channel();
        let _way = scratch.way(Line::is_alike, move |asked| sender.send(asked.begin().unwrap().1).unwrap());
        assert_eq!(scratch.hand(&request(), Patience { asked: LONG, opened: SHORT }), Handed::Unsure);
        drop(held);
    }

    #[test]
    fn a_request_is_taken_whole_or_not_at_all() {
        let whole = serde_json::to_value(request()).unwrap();
        let read = |value: &Value| Request::read(&value.to_string(), &here());
        assert_eq!(read(&whole), Some(request()));
        for (at, name) in [("", "more"), ("/spec", "more"), ("/place", "more"), ("/place", "version"), ("/place", "settings")] {
            let mut other = whole.clone();
            other.pointer_mut(at).unwrap()[name] = "another".into();
            assert_eq!(read(&other), None, "{at} {name}");
        }
        assert_eq!(Request::read("{", &here()), None);
        // One from another desktop would open its tab where nobody looks.
        for desktop in [variables(&[]), variables(&[("DISPLAY", ":2")]), variables(&[("DISPLAY", ":1"), ("WAYLAND_DISPLAY", "wayland-0")])] {
            let other = Request::new(&here().settings, Spec::default(), desktop, None);
            assert_eq!(read(&serde_json::to_value(other).unwrap()), None);
        }
    }

    #[test]
    fn one_that_is_too_long_is_not_even_sent() {
        let scratch = Scratch::new("h");
        let (sender, taken) = channel();
        let _way = scratch.way(Line::is_alike, move |_| sender.send(()).unwrap());
        let mut long = request();
        long.spec.command.push("a".repeat(LONGEST as usize));
        assert_eq!(scratch.hand(&long, PATIENT), Handed::Not);
        // Whoever comes next is the first that it hears of.
        assert_eq!(scratch.hand(&request(), PATIENT), Handed::Not);
        assert_eq!((taken.recv(), taken.try_recv().is_err()), (Ok(()), true));
    }

    #[test]
    fn a_stranger_is_refused_and_a_way_that_has_ended_is_gone() {
        let scratch = Scratch::new("i");
        let (sender, taken) = channel::<()>();
        let way = scratch.way(|_| false, move |_| sender.send(()).unwrap());
        assert_eq!(scratch.hand(&request(), PATIENT), Handed::Not);
        drop(way);
        // Its thread is over as well, and has passed nothing on.
        assert!(taken.recv().is_err());
        assert!(Line::to(&scratch.path()).is_err());
    }
}
