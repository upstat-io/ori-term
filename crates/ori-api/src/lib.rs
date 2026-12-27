//! Drives a running terminal from outside: one JSON message a line, over a
//! socket that only its user can open.
//!
//! It knows no command by name. A call goes to the app as it came, and the app
//! looks it up in the registry like a key or a menu entry.

#![forbid(unsafe_code)]

mod pipe;

pub use pipe::{Door, Line};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::{BufRead, BufReader, Error, Read, Result, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// The longest message taken, in bytes.
const LONGEST: u64 = 1 << 20;
/// How long the end waits for answers that were given and not yet written, for all callers
/// together. Writing one takes no time unless the machine is very busy or its caller does not
/// read, and many of those must not hold up the end more than one does.
const WRITTEN: Duration = Duration::from_secs(1);

/// The answers that were given and are still to be written.
#[derive(Debug, Default)]
struct Owed {
    count: Mutex<usize>,
    fewer: Condvar,
}

impl Owed {
    fn change(&self, by: isize) {
        let mut count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        *count = count.saturating_add_signed(by);
        self.fewer.notify_all();
    }

    /// Waits until there are none. Says whether that came in time.
    fn settled(&self, within: Duration) -> bool {
        let count = self.count.lock().unwrap_or_else(PoisonError::into_inner);
        let (count, _) = self.fewer.wait_timeout_while(count, within, |c| *c > 0).unwrap_or_else(PoisonError::into_inner);
        *count == 0
    }
}

/// One of them. It is over when this goes, written or not.
struct Owing<'a>(&'a Owed);

impl Drop for Owing<'_> {
    fn drop(&mut self) {
        self.0.change(-1);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub command: String,
    #[serde(default)]
    pub arguments: Map<String, Value>,
    /// The window it is for. Without one, the window used last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    /// The most that is to be done for it, as the setting with the leave has the words, for a
    /// caller that was started for less than the app allows. It can only take away.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<Box<str>>,
}

/// What an app from before `most` says to a call that has it.
const UNHEARD: &str = "unknown field `most`, expected one of `command`, `arguments`, `window`";

/// What a command gave, or why it did not run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Result(Value),
    Error(String),
}

impl Answer {
    /// Whether this is of an app that knows no `most`. It has done nothing then. One that runs may
    /// well be older than the program that asks, until it is started again.
    pub fn knows_no_limit(&self) -> bool {
        matches!(self, Self::Error(why) if why.contains(UNHEARD))
    }
}

/// Where an answer goes. It may be given later and from any thread. One that is
/// dropped tells the caller so.
#[derive(Debug)]
pub struct Reply(Sender<Answer>, Arc<Owed>);

impl Reply {
    /// With the end where its answer arrives.
    pub fn pair() -> (Self, Receiver<Answer>) {
        let (sender, receiver) = channel();
        (Self(sender, Arc::default()), receiver)
    }

    pub fn send(self, answer: Answer) {
        self.1.change(1);
        if self.0.send(answer).is_err() {
            // The caller has left.
            self.1.change(-1);
        }
    }
}

/// Takes calls until dropped. One thread sleeps for new callers, and one for
/// each caller connected.
pub struct Server {
    path: PathBuf,
    ended: Arc<AtomicBool>,
    callers: Arc<AtomicUsize>,
    owed: Arc<Owed>,
    listening: Option<std::thread::JoinHandle<()>>,
}

impl Server {
    pub fn new(path: &Path, take: impl Fn(Call, Reply) + Send + Sync + 'static, left: impl Fn() + Send + Sync + 'static) -> Result<Self> {
        let door = Door::open(path)?;
        let (take, left) = (Arc::new(take), Arc::new(left));
        let (ended, callers) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (over, count, owed) = (ended.clone(), callers.clone(), Arc::<Owed>::default());
        let owes = owed.clone();
        let listening = std::thread::Builder::new().name("control".into()).spawn(move || {
            loop {
                let came = door.next();
                if over.load(Ordering::SeqCst) {
                    return;
                }
                let Some(line) = came else { continue };
                let (take, left, owes, caller) = (take.clone(), left.clone(), owes.clone(), Caller::new(&count));
                let serve = move || {
                    // An error here is a caller that left.
                    let _ = serve(&line, &*take, &owes);
                    drop(caller);
                    left();
                };
                let _ = std::thread::Builder::new().name("caller".into()).stack_size(256 << 10).spawn(serve);
            }
        })?;
        Ok(Self { path: path.into(), ended, callers, owed, listening: Some(listening) })
    }

    /// How many are connected.
    pub fn callers(&self) -> usize {
        self.callers.load(Ordering::SeqCst)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Counts as one while it is there.
struct Caller(Arc<AtomicUsize>);

impl Caller {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);
        Self(count.clone())
    }
}

impl Drop for Caller {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
        // The thread sleeps until somebody comes. If the socket is gone, so nobody can,
        // it sleeps on.
        if Line::to(&self.path).is_ok()
            && let Some(listening) = self.listening.take()
        {
            let _ = listening.join();
        }
        // The process may end right after this, and its threads with it.
        self.owed.settled(WRITTEN);
        if cfg!(unix) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// Removes the socket of a terminal that was killed, and says whether it did. One
/// that is answered stays.
pub fn clear(path: &Path) -> bool {
    // Elsewhere they go with their process.
    cfg!(unix) && Line::to(path).is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionRefused) && std::fs::remove_file(path).is_ok()
}

/// Makes a directory for this user alone, or refuses one that others may enter.
#[cfg(unix)]
pub fn private(directory: &Path) -> Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(directory)?;
    is_private(directory)
}

/// Whether nobody else can enter it. Where the system does not tell who we are, one of somebody
/// else that is closed to others is closed to us as well.
#[cfg(unix)]
fn is_private(directory: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(directory)?;
    let mine = std::fs::metadata("/proc/self").map_or(meta.uid(), |p| p.uid());
    let folder = directory.display();
    if meta.uid() != mine {
        return Err(Error::other(format!("Connection folder {folder} was not used because another user owns it and could listen in. Use a folder you own.")));
    }
    if meta.mode() & 0o077 != 0 {
        return Err(Error::other(format!("Connection folder {folder} is not private, so others on this computer could listen in. Run `chmod 700` on it.")));
    }
    Ok(())
}

/// The same where the folders of a user are private already.
#[cfg(not(unix))]
pub fn private(directory: &Path) -> Result<()> {
    std::fs::create_dir_all(directory)
}

fn serve(stream: &Line, take: &impl Fn(Call, Reply), owed: &Arc<Owed>) -> Result<()> {
    let mut reader = BufReader::new(stream);
    loop {
        let mut line = String::new();
        if reader.by_ref().take(LONGEST).read_line(&mut line)? == 0 {
            return Ok(());
        }
        let whole = line.ends_with('\n');
        let mut owing = None;
        let answer = match serde_json::from_str(&line) {
            _ if !whole => Answer::Error(format!("The message is longer than the {LONGEST}-byte line limit. Send a shorter message.")),
            Err(error) => Answer::Error(format!("The message could not be read as a call: {error}. Check the message format.")),
            Ok(call) => {
                let (sender, receiver) = channel();
                take(call, Reply(sender, owed.clone()));
                let given = receiver.recv().inspect(|_| owing = Some(Owing(owed)));
                given.unwrap_or_else(|_| Answer::Error("The action stopped without returning a result. Try running it again.".into()))
            }
        };
        let mut text = serde_json::to_vec(&answer)?;
        text.push(b'\n');
        let mut writer = stream;
        writer.write_all(&text)?;
        drop(owing);
        if !whole {
            return Ok(());
        }
    }
}

/// A connection to a running terminal.
pub struct Client(BufReader<Line>);

impl Client {
    pub fn new(path: &Path) -> Result<Self> {
        Ok(Self(BufReader::new(Line::to(path)?)))
    }

    /// Waits until the terminal is gone.
    pub fn outlast(mut self) {
        let mut line = String::new();
        while self.0.read_line(&mut line).is_ok_and(|read| read > 0) {
            line.clear();
        }
    }

    /// Runs a command and waits for what it gives.
    pub fn call(&mut self, call: &Call) -> Result<Answer> {
        let mut text = serde_json::to_vec(call)?;
        text.push(b'\n');
        self.0.get_ref().write_all(&text)?;
        let mut line = String::new();
        if self.0.read_line(&mut line)? == 0 {
            return Err(Error::other("The app closed the connection. Check that the app is running and try again."));
        }
        Ok(serde_json::from_str(&line)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    /// A directory of its own under the build output, removed afterwards.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            // The path of a socket is limited to about a hundred bytes.
            let directory = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("{name}{}", std::process::id()));
            std::fs::create_dir_all(directory.parent().unwrap()).unwrap();
            Self(directory)
        }

        /// Where to listen. On Windows that is a name and in no folder.
        fn path(&self) -> PathBuf {
            if cfg!(windows) { Path::new(r"\\.\pipe").join(self.0.file_name().unwrap()) } else { self.0.join("s") }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn call(command: &str) -> Call {
        Call { command: command.into(), arguments: Map::new(), window: None, most: None }
    }

    #[test]
    fn an_app_that_knows_no_limit_can_be_told_by_its_answer() {
        // The call as it was before.
        #[derive(Debug, Deserialize)]
        #[serde(deny_unknown_fields)]
        #[allow(dead_code)]
        struct Old {
            command: String,
            #[serde(default)]
            arguments: Map<String, Value>,
            #[serde(default)]
            window: Option<u64>,
        }
        let limited = Call { most: Some("reading".into()), ..call("one") };
        let text = serde_json::to_string(&limited).unwrap();
        assert_eq!(serde_json::from_str::<Call>(&text).unwrap(), limited);
        let why = serde_json::from_str::<Old>(&text).unwrap_err();
        assert!(Answer::Error(format!("The message could not be read as a call: {why}.")).knows_no_limit());
        assert!(!Answer::Error("unknown field `most`".into()).knows_no_limit() && !Answer::Result(Value::Null).knows_no_limit());
        // Without a limit it is what it always was.
        assert_eq!(serde_json::to_string(&call("one")).unwrap(), r#"{"command":"one","arguments":{}}"#);
    }

    #[test]
    fn calls_are_answered_in_turn_and_mistakes_do_not_end_the_connection() {
        let scratch = Scratch::new("a");
        let take = |call: Call, reply: Reply| {
            if call.command != "drop" {
                reply.send(Answer::Result(call.command.into()));
            }
        };
        let server = Server::new(&scratch.path(), take, || {}).unwrap();
        let mut client = Client::new(server.path()).unwrap();
        assert_eq!(client.call(&call("one")).unwrap(), Answer::Result("one".into()));
        client.0.get_ref().write_all(b"nonsense\n").unwrap();
        let mut line = String::new();
        client.0.read_line(&mut line).unwrap();
        assert!(line.contains("could not be read as a call"), "{line}");
        assert_eq!(client.call(&call("drop")).unwrap(), Answer::Error("The action stopped without returning a result. Try running it again.".into()));
        assert_eq!(client.call(&call("two")).unwrap(), Answer::Result("two".into()));
        let path = server.path().to_path_buf();
        drop((client, server));
        assert!(Client::new(&path).is_err() && (cfg!(windows) || !path.exists()));
    }

    #[cfg(unix)]
    #[test]
    fn the_socket_of_one_that_was_killed_is_in_nobodys_way() {
        let scratch = Scratch::new("c");
        std::fs::DirBuilder::new().mode(0o700).create(&scratch.0).unwrap();
        let path = scratch.0.join("s");
        // It leaves its socket behind, as no one that ends by itself does.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        assert!(path.exists() && Client::new(&path).is_err());
        let server = Server::new(&path, |_, reply| reply.send(Answer::Result(Value::Null)), || {}).unwrap();
        assert!(!clear(&path) && !clear(&scratch.0.join("none")));
        assert_eq!(Client::new(server.path()).unwrap().call(&call("one")).unwrap(), Answer::Result(Value::Null));
    }

    #[cfg(unix)]
    #[test]
    fn a_directory_others_can_enter_is_refused() {
        let scratch = Scratch::new("b");
        std::fs::DirBuilder::new().mode(0o700).create(&scratch.0).unwrap();
        std::fs::set_permissions(&scratch.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(Server::new(&scratch.0.join("s"), |_, _| {}, || {}).is_err());
        std::fs::set_permissions(&scratch.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        let server = Server::new(&scratch.0.join("s"), |_, _| {}, || {}).unwrap();
        assert!(Server::new(server.path(), |_, _| {}, || {}).is_err());
        // Somebody else could have made such a folder first, and would hear what is said.
        std::fs::set_permissions(&scratch.0, std::fs::Permissions::from_mode(0o711)).unwrap();
        let refused = Client::new(server.path()).err().unwrap().to_string();
        assert!(refused.contains(&*scratch.0.to_string_lossy()) && refused.contains("is not private"), "{refused}");
        std::fs::set_permissions(&scratch.0, std::fs::Permissions::from_mode(0o700)).unwrap();
        Client::new(server.path()).unwrap();
    }

    #[test]
    fn the_end_waits_for_answers_that_were_given_and_not_once_for_each_caller() {
        const LIMIT: Duration = Duration::from_millis(300);
        let scratch = Scratch::new("w");
        let (given, heard) = channel();
        let held = Mutex::new(Vec::new());
        let take = move |call: Call, reply: Reply| {
            if call.command == "wait" {
                held.lock().unwrap().push(reply);
            } else {
                // More than the system takes while nobody reads.
                reply.send(Answer::Result("a".repeat(8 << 20).into()));
            }
            given.send(()).unwrap();
        };
        let server = Server::new(&scratch.path(), take, || {}).unwrap();
        let ask = |command: &str| {
            let client = Client::new(server.path()).unwrap();
            client.0.get_ref().write_all(format!("{}\n", serde_json::to_string(&call(command)).unwrap()).as_bytes()).unwrap();
            heard.recv().unwrap();
            client
        };
        let _waits = ask("wait");
        assert!(server.owed.settled(Duration::ZERO), "nobody has answered that one");
        let clients: Vec<_> = (0..10).map(|_| ask("tell")).collect();
        let began = std::time::Instant::now();
        assert!(!server.owed.settled(LIMIT));
        assert!((LIMIT..LIMIT * 9).contains(&began.elapsed()), "{:?}", began.elapsed());
        for mut client in clients {
            let mut line = String::new();
            client.0.read_line(&mut line).unwrap();
            assert!(line.len() > 8 << 20 && line.ends_with('\n'));
        }
        assert!(server.owed.settled(Duration::from_secs(600)));
    }

    #[test]
    fn it_tells_when_a_caller_leaves_and_ends_when_dropped() {
        let scratch = Scratch::new("l");
        let path = scratch.path();
        let (left, heard) = channel();
        let open = || {
            let left = left.clone();
            Server::new(&path, |_, reply| reply.send(Answer::Result(Value::Null)), move || left.send(()).unwrap())
        };
        let server = open().unwrap();
        assert_eq!(server.callers(), 0);
        let mut client = Client::new(&path).unwrap();
        client.call(&call("one")).unwrap();
        assert_eq!(server.callers(), 1);
        drop(client);
        heard.recv().unwrap();
        assert_eq!(server.callers(), 0);
        // The same place is free again at once, and nobody answers in between.
        drop(server);
        assert!(Client::new(&path).is_err());
        let server = open().unwrap();
        Client::new(server.path()).unwrap().call(&call("two")).unwrap();
    }
}
