//! A new start that gives what it was asked for to the app that runs, which opens a tab for it.
//!
//! What a person started must neither be lost nor run twice, whichever of the two hangs or dies.
//! So the new start decides: the app asks once it is about to open the tab, and is told to go on
//! once at most. Until then the new start may still do it by itself, and after that it does not.
//!
//! A new start with a command stays until that command has ended, as whoever started it may wait
//! for that: git does so for an editor.

pub mod acts;

use crate::system;
use ori_api::{Door, Line};
use ori_mux::ContentId;
use ori_pty::{Inherited, Spec};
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

/// Told when a command that may have run has no form that the shell is sure to read as it was.
pub const UNTYPED: &str = "The command was not put at the prompt: unsafe to write for this shell. It may have already run; decide whether to run it again.";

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
        let given = |name| variable(name).filter(|value| !value.is_empty());
        let runtime = given("XDG_RUNTIME_DIR");
        let [wayland, x11] = DESKTOP.map(given);
        let desktop = [wayland.map(|name| socket(name, runtime.as_deref())), x11.map(display)];
        Self { version: env!("CARGO_PKG_VERSION").into(), settings: settings.into(), desktop }
    }
}

/// The name of a display of X11 without its first screen, which some desktops name and others leave out.
fn display(name: String) -> String {
    let first = name.rsplit_once(':').is_some_and(|(_, number)| number.ends_with(".0"));
    if first { name[..name.len() - 2].into() } else { name }
}

/// The name of a socket of Wayland, which may also be given with the folder that it is in anyway.
fn socket(name: String, runtime: Option<&str>) -> String {
    let short = runtime.and_then(|folder| Path::new(&name).strip_prefix(folder).ok()).and_then(Path::to_str);
    short.map_or_else(|| name.clone(), String::from)
}

/// What a new start was asked for.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    place: Place,
    pub spec: Spec,
    /// All variables of the new start. They may hold secrets, so a request is never printed.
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

    /// By which a desktop under X11 knows the new start, and shows it as starting until it hears that
    /// this is over. Wayland has the token for that, which ends with its use.
    #[cfg(target_os = "linux")]
    fn startup(&self) -> Option<String> {
        let given = |name| self.variables.get(name).filter(|value| !value.is_empty());
        given("DESKTOP_STARTUP_ID").filter(|_| given("WAYLAND_DISPLAY").is_none()).cloned()
    }

    /// What to start. The variables of the new start take the place of those of the app, and what
    /// tells a program its terminal is put right after them, as anywhere.
    fn into_spec(self) -> Spec {
        // The desktop's leave to come forward is used up by our window.
        let variables = self.variables.into_iter().filter(|(name, _)| !system::TOKENS.contains(&name.as_str()));
        let inherited = Inherited(variables.map(|(name, value)| (name.into(), value.into())).collect());
        Spec { inherited: Some(Arc::new(inherited)), ..self.spec }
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
    /// The command has, with this code.
    Ended(u32),
}

/// What became of a request.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Handed {
    /// The tab is there, and there was no command to wait for.
    Opened,
    /// The command ran there and has ended with this code.
    Ended(u32),
    /// The command was started there, and the app went away before that had ended.
    Left,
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
/// a line has no deadline of its own. It ends with the line, or once so many have come.
fn listen(line: &Arc<Line>, first: Option<Vec<u8>>, most: usize) -> Result<Receiver<String>> {
    let (sender, lines) = channel();
    let line = line.clone();
    Builder::new().name("handover".into()).stack_size(256 << 10).spawn(move || {
        let mut end = &*line;
        if first.is_some_and(|first| end.write_all(&first).is_err()) {
            return;
        }
        let mut reader = BufReader::new(end);
        for _ in 0..most {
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

/// Gives the request to the app that listens there. With a command in it, this returns only once
/// that has ended or the app is gone.
pub fn hand(line: Line, request: &Request, patience: Patience) -> Handed {
    let Ok(mut text) = serde_json::to_vec(request) else { return Handed::Not };
    text.push(b'\n');
    if text.len() as u64 > LONGEST {
        return Handed::Not;
    }
    let line = Arc::new(line);
    let handed = said(&line, text, !request.spec.command.is_empty(), patience);
    line.end();
    handed
}

fn said(line: &Arc<Line>, request: Vec<u8>, waits: bool, patience: Patience) -> Handed {
    // It may ask, open the tab, and tell of the end.
    let Ok(lines) = listen(line, Some(request), 3) else { return Handed::Not };
    // Unless it asks in time, it is never told to go on. A word that cannot be written has not
    // arrived either.
    if word(&lines, patience.asked) != Some(Word::May) || write(line, &Word::Go).is_err() {
        return Handed::Not;
    }
    match word(&lines, patience.opened) {
        Some(Word::Opened) if waits => match lines.recv().ok().and_then(|line| serde_json::from_str(&line).ok()) {
            Some(Word::Ended(code)) => Handed::Ended(code),
            _ => Handed::Left,
        },
        Some(Word::Opened) => Handed::Opened,
        Some(Word::Refused) => Handed::Not,
        _ => Handed::Unsure,
    }
}

/// The other end, and the last that it hears.
struct Answer(Arc<Line>, Option<Word>);

impl Drop for Answer {
    fn drop(&mut self) {
        // Whoever has left has decided by itself.
        let _ = self.1.map_or(Ok(()), |word| write(&self.0, &word));
        self.0.end();
    }
}

/// A request that waits for the window. One that is let go of is refused.
pub struct Asked {
    request: Request,
    answer: Answer,
    lines: Receiver<String>,
}

/// Nothing of what is in the request, where secrets may be.
impl std::fmt::Debug for Asked {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        out.debug_struct("Asked").finish_non_exhaustive()
    }
}

/// The tab may be opened now, and by nobody else. Without `opened` it counts as refused.
pub struct Opening(Answer);

impl Opening {
    pub fn opened(mut self) -> Running {
        let _ = write(&self.0.0, &Word::Opened);
        self.0.1 = None;
        Running(self.0)
    }
}

/// Belongs to the program in the tab and not to the tab, which may go to another window. A new
/// start with a command waits as long as this is there, and hears that the app is gone if it is
/// let go of without `ended`. Without a command nobody waits, and it can go at once.
pub struct Running(Answer);

impl Running {
    pub fn ended(mut self, code: u32) {
        self.0.1 = Some(Word::Ended(code));
    }
}

impl Asked {
    fn read(line: Line, here: &Place, alike: fn(&Line) -> bool) -> Option<Self> {
        let line = Arc::new(line);
        // Said also to one whose request is not understood, so that it need not wait.
        let answer = Answer(line.clone(), Some(Word::Refused));
        // The request and the word to go on. No thread stays for as long as a command runs.
        let lines = listen(&line, None, 2).ok()?;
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

/// What the app keeps for starts that come while it runs.
#[derive(Default)]
pub struct Starts {
    way: Option<Way>,
    /// Whether the settings wanted it when they were looked at last.
    wanted: bool,
    waiting: Vec<Waiting>,
}

/// A start that waits for its program, wherever that is shown.
struct Waiting {
    content: ContentId,
    /// By which it is known in other panes that show it too.
    number: Option<u64>,
    running: Running,
}

impl Starts {
    /// A program has ended, and whoever waits for it hears its code.
    pub fn ended(&mut self, content: ContentId, number: Option<u64>, code: u32) {
        let its = |w: &mut Waiting| w.content == content || number.is_some() && w.number == number;
        self.waiting.extract_if(.., its).for_each(|w| w.running.ended(code));
    }

    /// Its program runs once more, in another pane's place.
    pub fn passes(&mut self, from: ContentId, to: ContentId, number: Option<u64>) {
        for waiting in self.waiting.iter_mut().filter(|w| w.content == from) {
            (waiting.content, waiting.number) = (to, number);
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
        let spec = Spec { command: vec!["vim".into(), "a\nb".into()], directory: Some("/srv".into()), ..Spec::default() };
        Request::new(&here().settings, spec, variables(&[("DISPLAY", ":1"), ("SECRET", "hush"), ("XDG_ACTIVATION_TOKEN", "token")]), Some("token".into()))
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
            assert_eq!(format!("{asked:?}"), "Asked { .. }", "it may hold secrets");
            let (got, opening) = asked.begin().unwrap();
            opening.opened().ended(3);
            got
        });
        assert_eq!(handed, Handed::Ended(3));
        assert!(got == request());
        let spec = got.into_spec();
        assert_eq!((&spec.command, &spec.directory), (&request().spec.command, &request().spec.directory));
        let inherited = [("DISPLAY", ":1"), ("SECRET", "hush")].map(|(name, value)| (name.into(), value.into()));
        assert_eq!(spec.inherited(), Some(&inherited.into()), "and not the token");
        assert!(!format!("{spec:?}").contains("hush"));
    }

    #[test]
    fn a_new_start_waits_for_its_command_and_holds_up_no_other() {
        let scratch = Scratch::new("j");
        let (sender, opened) = channel();
        let _way = scratch.way(Line::is_alike, move |asked| sender.send(asked.begin().unwrap().1.opened()).unwrap());
        std::thread::scope(|all| {
            let waiting = all.spawn(|| scratch.hand(&request(), PATIENT));
            let first = opened.recv().unwrap();
            // One without a command is done at once, while the program in its tab goes on.
            let plain = Request::new(&here().settings, Spec::default(), variables(&[("DISPLAY", ":1")]), None);
            assert_eq!(scratch.hand(&plain, PATIENT), Handed::Opened);
            let _second = opened.recv().unwrap();
            assert!(!waiting.is_finished());
            // The app keeps the connection for it and no thread, which would have it as well.
            while Arc::strong_count(&first.0.0) > 1 {
                std::thread::yield_now();
            }
            first.ended(0);
            assert_eq!(waiting.join().unwrap(), Handed::Ended(0));
        });
    }

    #[test]
    fn a_new_start_hears_of_its_program_wherever_that_is_shown_by_then() {
        let scratch = &Scratch::new("m");
        let (sender, opened) = channel();
        let _way = scratch.way(Line::is_alike, move |asked| sender.send(asked.begin().unwrap().1.opened()).unwrap());
        std::thread::scope(|all| {
            let mut starts = Starts::default();
            let waiting = [1, 2].map(|n| {
                let start = all.spawn(move || scratch.hand(&request(), PATIENT));
                starts.waiting.push(Waiting { content: ContentId(n), number: Some(n), running: opened.recv().unwrap() });
                start
            });
            starts.passes(ContentId(1), ContentId(3), Some(3));
            // Late news of the one that ran there before, and then of the one that does now.
            starts.ended(ContentId(1), Some(1), 9);
            starts.ended(ContentId(3), Some(3), 4);
            // The other was closed where it was opened, and another pane showed it too.
            starts.ended(ContentId(7), Some(2), 5);
            assert_eq!(waiting.map(|start| start.join().unwrap()), [Handed::Ended(4), Handed::Ended(5)]);
        });
    }

    #[test]
    fn an_app_that_goes_before_the_command_ends_is_no_success() {
        assert_eq!(tried("k", |asked| drop(asked.begin().unwrap().1.opened())).0, Handed::Left);
        assert_eq!(tried("l", |asked| dies(asked.begin().unwrap().1.opened().0)).0, Handed::Left);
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
        assert!(read(&whole) == Some(request()));
        for (at, name) in [("", "more"), ("/spec", "more"), ("/place", "more"), ("/place", "version"), ("/place", "settings")] {
            let mut other = whole.clone();
            other.pointer_mut(at).unwrap()[name] = "another".into();
            assert!(read(&other).is_none(), "{at} {name}");
        }
        assert!(Request::read("{", &here()).is_none());
        // One from another desktop would open its tab where nobody looks.
        for desktop in [variables(&[]), variables(&[("DISPLAY", ":2")]), variables(&[("DISPLAY", ":1"), ("WAYLAND_DISPLAY", "wayland-0")])] {
            let other = Request::new(&here().settings, Spec::default(), desktop, None);
            assert!(read(&serde_json::to_value(other).unwrap()).is_none());
        }
    }

    #[test]
    fn a_desktop_is_the_same_however_it_is_written() {
        let place = |all: &[(&str, &str)]| {
            let all = variables(all);
            Place::new(Path::new("/s.toml"), |name| all.get(name).cloned())
        };
        let x11 = |name| place(&[("DISPLAY", name)]);
        assert_eq!(x11(":0"), x11(":0.0"));
        assert_eq!(x11("far:10"), x11("far:10.0"));
        assert_eq!(x11(":0"), place(&[("DISPLAY", ":0.0"), ("WAYLAND_DISPLAY", "")]), "an empty one counts as none");
        let others = [":0", ":0.1", ":0.10", ":1", ":10", "far:0", "far.0:0", "10.0.0.0:0"].map(x11);
        for (at, one) in others.iter().enumerate() {
            assert!(others[at + 1..].iter().all(|other| other != one), "{one:?}");
        }
        let wayland = |name| place(&[("XDG_RUNTIME_DIR", "/run/user/1"), ("WAYLAND_DISPLAY", name)]);
        assert_eq!(wayland("wayland-0"), wayland("/run/user/1/wayland-0"));
        assert_ne!(wayland("wayland-0"), wayland("/run/user/2/wayland-0"));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_x11_has_a_start_to_end() {
        let startup = |all: &[(&str, &str)]| Request::new(&here().settings, Spec::default(), variables(all), None).startup();
        assert_eq!(startup(&[("DESKTOP_STARTUP_ID", "menu_TIME5"), ("DISPLAY", ":0")]).as_deref(), Some("menu_TIME5"));
        assert_eq!(startup(&[("DESKTOP_STARTUP_ID", "menu_TIME5"), ("WAYLAND_DISPLAY", "wayland-0")]), None);
        assert_eq!(startup(&[("DESKTOP_STARTUP_ID", "")]), None);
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
