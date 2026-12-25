//! Things that fall on a program that asks for them, by kitty's OSC 72: it is told where they
//! are, and gets what it asks for once they have fallen. One on another computer cannot open
//! the files, so it gets what is in them too.
//!
//! A program gets nothing that the person did not let fall on it, and that only until it is
//! done or something else comes.

use crate::system;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ori_pty::Writer;
use ori_vt::input::Spot;
use ori_vt::terminal::Want;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

/// Bytes in one message, which are 4096 as text.
const PART: usize = 3072;
/// Bytes read of a file at a time.
const READ: u64 = 16 * PART as u64;
/// What a program may ask for before the first of it is answered.
const MOST_WAITING: usize = 128;
/// Folders that a program may have open, and bytes of names in them.
const MOST_FOLDERS: usize = 4096;
const MOST_NAMES: usize = 16 << 20;

/// What was dragged: addresses with the files they mean, if they mean any, or text.
pub struct Load {
    pub text: String,
    pub files: Option<Vec<Option<PathBuf>>>,
}

pub fn kind(files: bool) -> &'static str {
    if files { "text/uri-list" } else { "text/plain" }
}

/// A program that takes what falls on it.
#[derive(Default)]
pub struct Handing {
    /// Said in every message, so that a program between us can tell whose it is.
    pub id: u32,
    /// The program runs on another computer.
    remote: bool,
    /// Whether it would take what hangs over it, if it has said so.
    pub would: Option<bool>,
    /// Where that was last.
    over: Option<Spot>,
    out: Option<Out>,
}

/// What has fallen, on a thread that gives it to the program.
struct Out {
    ask: Sender<Want>,
    waiting: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
}

impl Drop for Out {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn head(kind: char, keys: &str, id: u32) -> String {
    let id = if id == 0 { String::new() } else { format!(":i={id}") };
    format!("\x1b]72;t={kind}{keys}{id}")
}

impl Handing {
    pub fn state(&self) -> &'static str {
        match self.would {
            None => "asked for",
            Some(true) => "taken",
            Some(false) => "refused",
        }
    }

    /// The program says which computer it runs on.
    pub fn runs_on(&mut self, machine: &str) {
        self.remote = !is_here(machine);
    }

    /// It is still being given what fell before.
    pub fn is_busy(&self) -> bool {
        self.out.as_ref().is_some_and(|o| o.waiting.load(Ordering::Relaxed) > 0)
    }

    fn place(&self, letter: char, at: Spot, with: Option<&str>) -> Vec<u8> {
        let keys = format!(":x={}:y={}:X={}:Y={}:o=1", at.column, at.row, at.x, at.y);
        let with = with.map_or(String::new(), |w| format!(";{w}"));
        format!("{}{with}\x1b\\", head(letter, &keys, self.id)).into_bytes()
    }

    /// What to tell the program of something over it, if that is news.
    pub fn hangs(&mut self, at: Spot, kind: &str) -> Option<Vec<u8>> {
        if self.over.is_none() {
            (self.out, self.would) = (None, None);
        }
        let first = self.over.is_none();
        (self.over.replace(at) != Some(at)).then(|| self.place('m', at, first.then_some(kind)))
    }

    /// The same when it has gone.
    pub fn leaves(&mut self) -> Option<Vec<u8>> {
        self.would = None;
        self.over.take().map(|_| format!("{}\x1b\\", head('m', ":x=-1:y=-1", self.id)).into_bytes())
    }

    /// It fell where it was last.
    pub fn falls(&mut self, load: Load, to: Writer) {
        let at = self.over.take().unwrap_or_default();
        self.would = None;
        to.write(self.place('M', at, Some(kind(load.files.is_some()))));
        let (ask, asked) = channel();
        let (waiting, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let giver = Giver { load, id: self.id, remote: self.remote, listed: false, folders: HashMap::new(), last: 1, names: 0, stop: stop.clone(), send: move |bytes| to.write_through(bytes) };
        let left = waiting.clone();
        match std::thread::Builder::new().name("dropped".into()).stack_size(1 << 18).spawn(move || giver.serve(&asked, &left)) {
            Ok(_) => self.out = Some(Out { ask, waiting, stop }),
            Err(error) => eprintln!("ori-term: Could not send the dragged content to the program in the pane: {error}"),
        }
    }

    /// The program asks for something. What is given back is told to it at once.
    pub fn wants(&mut self, want: Want) -> Option<Vec<u8>> {
        let fault = match &self.out {
            None => "EPERM:nothing has fallen here",
            Some(out) if out.waiting.load(Ordering::Relaxed) >= MOST_WAITING => {
                self.out = None;
                "EMFILE:too much was asked for at once"
            }
            Some(out) => {
                out.waiting.fetch_add(1, Ordering::Relaxed);
                let _ = out.ask.send(want);
                return None;
            }
        };
        Some(format!("{};{fault}\x1b\\", head('R', &keys(want), self.id)).into_bytes())
    }

    pub fn done(&mut self) {
        self.out = None;
    }
}

/// Whether a program that calls its computer this runs on ours.
pub fn is_here(machine: &str) -> bool {
    system::machine().is_some_and(|here| name_of(&here) == machine)
}

/// How programs name a computer without giving away its own name for itself.
fn name_of(machine: &str) -> String {
    let mut key = [0u8; 64];
    let word = b"tty-dnd-protocol-machine-id";
    key[..word.len()].copy_from_slice(word);
    let keyed = |by: u8, data: &[u8]| Sha256::new().chain_update(key.map(|b| b ^ by)).chain_update(data).finalize();
    let sum = keyed(0x5c, &keyed(0x36, machine.as_bytes()));
    sum.iter().fold(String::from("1:"), |name, b| name + &format!("{b:02x}"))
}

fn keys(want: Want) -> String {
    let named = [("x", want.item), ("y", want.file), ("Y", want.folder)];
    named.iter().filter(|(_, n)| *n != 0).map(|(name, n)| format!(":{name}={n}")).collect()
}

struct Folder {
    path: PathBuf,
    names: Vec<OsString>,
}

/// Gives a program what it asks for, one after the other.
struct Giver<S> {
    load: Load,
    id: u32,
    remote: bool,
    /// The program has the list, so it may ask for what is in it.
    listed: bool,
    folders: HashMap<u32, Folder>,
    /// The newest number of a folder. The first two mean a file and a link.
    last: u32,
    /// Bytes of names in all folders.
    names: usize,
    stop: Arc<AtomicBool>,
    /// False if there is nobody any more who listens.
    send: S,
}

/// Why something is not given. Of the first the program was told, or is gone.
enum Not {
    Told,
    For(&'static str),
}

impl From<std::io::Error> for Not {
    fn from(error: std::io::Error) -> Self {
        Self::For(match error.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => "ENOENT",
            ErrorKind::PermissionDenied => "EPERM",
            _ => "EIO",
        })
    }
}

#[cfg(unix)]
fn bytes_of(name: &std::ffi::OsStr) -> &[u8] {
    std::os::unix::ffi::OsStrExt::as_bytes(name)
}

#[cfg(not(unix))]
fn bytes_of(name: &std::ffi::OsStr) -> &[u8] {
    name.to_str().unwrap_or_default().as_bytes()
}

/// Opens it only if it is still a file: a pipe put in its place would never end.
fn open(path: &Path) -> Result<File, Not> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let file = options.open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(Not::For("EINVAL")) }
}

impl<S: Fn(Vec<u8>) -> bool> Giver<S> {
    fn serve(mut self, asked: &Receiver<Want>, waiting: &AtomicUsize) {
        for want in asked {
            if self.stop.load(Ordering::Relaxed) {
                return;
            }
            self.give(want);
            waiting.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn give(&mut self, want: Want) {
        let keys = keys(want);
        let given = match want {
            Want { item: 0, folder, .. } if folder != 0 => {
                if let Some(folder) = self.folders.remove(&folder) {
                    self.names -= folder.names.iter().map(|n| n.len()).sum::<usize>();
                }
                Ok(())
            }
            Want { item, folder, .. } if folder != 0 => {
                let path = self.folders.get(&folder).and_then(|f| Some(f.path.join(f.names.get(item as usize - 1)?)));
                path.ok_or(Not::For("EINVAL")).and_then(|path| self.give_file(&keys, &path))
            }
            Want { item, file, .. } if file != 0 => match &self.load.files {
                Some(files) if self.listed && item == 1 => match files.get(file as usize - 1).cloned() {
                    Some(Some(path)) => self.give_file(&keys, &path),
                    Some(None) => Err(Not::For("EUNKNOWN")),
                    None => Err(Not::For("ENOENT")),
                },
                _ => Err(Not::For("EINVAL")),
            },
            Want { item: 1, .. } => {
                self.listed = self.load.files.is_some();
                let keys = if self.listed && self.remote { keys + ":X=1" } else { keys };
                return drop(self.give_all(&keys, self.load.text.as_bytes()));
            }
            _ => Err(Not::For("ENOENT")),
        };
        if let Err(Not::For(fault)) = given {
            (self.send)(format!("{};{fault}\x1b\\", head('R', &keys, self.id)).into_bytes());
        }
    }

    fn give_file(&mut self, keys: &str, path: &Path) -> Result<(), Not> {
        let kind = fs::symlink_metadata(path)?.file_type();
        if kind.is_symlink() {
            let to = match fs::metadata(path) {
                Ok(there) => format!(":T={}", 1 + u8::from(there.is_dir())),
                Err(_) => String::new(),
            };
            let goal = fs::read_link(path)?;
            return self.give_all(&format!("{keys}:X=1{to}"), bytes_of(goal.as_os_str()));
        }
        if kind.is_dir() {
            return self.give_folder(keys, path);
        }
        if !kind.is_file() {
            return Err(Not::For("EINVAL"));
        }
        let mut file = open(path)?;
        let mut data = Vec::new();
        while !self.stop.load(Ordering::Relaxed) {
            data.clear();
            if (&mut file).take(READ).read_to_end(&mut data)? == 0 {
                return self.end(keys);
            }
            self.part(keys, &data)?;
        }
        Err(Not::Told)
    }

    fn give_folder(&mut self, keys: &str, path: &Path) -> Result<(), Not> {
        let mut names = Vec::new();
        let mut size = 0;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_file() || kind.is_dir() || kind.is_symlink() {
                size += entry.file_name().len();
                names.push(entry.file_name());
            }
            if self.folders.len() >= MOST_FOLDERS || self.names + size > MOST_NAMES {
                return Err(Not::For("ENOMEM"));
            }
        }
        names.sort();
        let list = names.iter().map(|n| bytes_of(n)).collect::<Vec<_>>().join(&0);
        self.last += 1;
        self.names += size;
        self.folders.insert(self.last, Folder { path: path.into(), names });
        self.give_all(&format!("{keys}:X={}", self.last), &list)
    }

    fn give_all(&self, keys: &str, data: &[u8]) -> Result<(), Not> {
        for data in data.chunks(READ as usize) {
            self.part(keys, data)?;
        }
        self.end(keys)
    }

    fn part(&self, keys: &str, data: &[u8]) -> Result<(), Not> {
        let head = head('r', keys, self.id);
        let mut out = String::new();
        let mut parts = data.chunks(PART).peekable();
        while let Some(part) = parts.next() {
            out += &format!("{head}:m={};", u8::from(parts.peek().is_some()));
            STANDARD.encode_string(part, &mut out);
            out += "\x1b\\";
        }
        if (self.send)(out.into_bytes()) { Ok(()) } else { Err(Not::Told) }
    }

    /// Nothing more comes.
    fn end(&self, keys: &str) -> Result<(), Not> {
        if (self.send)(format!("{}\x1b\\", head('r', keys, self.id)).into_bytes()) { Ok(()) } else { Err(Not::Told) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use std::cell::RefCell;
    #[cfg(unix)]
    use std::rc::Rc;

    #[cfg(unix)]
    struct Trial<S> {
        giver: Giver<S>,
        sent: Rc<RefCell<Vec<u8>>>,
    }

    #[cfg(unix)]
    fn trial(files: Vec<Option<PathBuf>>, remote: bool) -> Trial<impl Fn(Vec<u8>) -> bool> {
        let sent = Rc::new(RefCell::new(Vec::new()));
        let to = sent.clone();
        let send = move |bytes: Vec<u8>| {
            to.borrow_mut().extend(bytes);
            true
        };
        let load = Load { text: "the list\r\n".into(), files: Some(files) };
        Trial { giver: Giver { load, id: 0, remote, listed: false, folders: HashMap::new(), last: 1, names: 0, stop: Arc::default(), send }, sent }
    }

    #[cfg(unix)]
    impl<S: Fn(Vec<u8>) -> bool> Trial<S> {
        /// The keys of the answer and what is in it.
        fn ask(&mut self, item: u32, file: u32, folder: u32) -> (String, Vec<u8>) {
            self.giver.give(Want { item, file, folder });
            let sent = String::from_utf8(self.sent.take()).unwrap();
            let (mut keys, mut data) = (String::new(), Vec::new());
            for message in sent.split_terminator("\x1b\\") {
                let (head, text) = message.strip_prefix("\x1b]72;").unwrap().split_once(';').unwrap_or((&message[5..], ""));
                assert!(text.len() <= 4096);
                keys = head.split(":m=").next().unwrap().to_string();
                if head.starts_with("t=R") {
                    data.extend(text.as_bytes());
                } else {
                    data.extend(STANDARD.decode(text).unwrap());
                }
            }
            assert!(sent.is_empty() || sent.contains("t=R") || !sent.trim_end_matches("\x1b\\").rsplit("\x1b\\").next().unwrap().contains(":m="), "the end is said by itself");
            (keys, data)
        }
    }

    #[cfg(unix)]
    fn fault(keys: &str, name: &str) -> (String, Vec<u8>) {
        (format!("t=R{keys}"), name.as_bytes().to_vec())
    }

    #[test]
    fn a_computer_is_named_as_other_terminals_name_it() {
        assert_eq!(name_of("0123456789abcdef0123456789abcdef"), "1:a81b6c3c9d37b0caa4a9c6b7de41059238bc101829db2975223b93d39d663b08");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_elsewhere_gets_files_folders_and_links() {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/handing-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let at = |name: &str| root.join(name);
        let long: Vec<u8> = (0..200_000u32).map(|i| (i * 7) as u8).collect();
        fs::write(at("long"), &long).unwrap();
        fs::write(at("empty"), "").unwrap();
        fs::create_dir_all(at("folder/deep")).unwrap();
        fs::write(at("folder/deep/end"), "end").unwrap();
        for (goal, name) in [("../long", "folder/to file"), ("deep", "folder/to folder"), ("nowhere", "folder/to nothing")] {
            std::os::unix::fs::symlink(goal, at(name)).unwrap();
        }
        let files = ["long", "empty", "folder", "gone", "/dev/null"].map(|n| Some(at(n))).into_iter().chain([None]).collect();
        let mut t = trial(files, true);
        assert_eq!(t.ask(1, 1, 0), fault(":x=1:y=1", "EINVAL"), "it has not read the list");
        assert_eq!(t.ask(1, 0, 0), ("t=r:x=1:X=1".into(), b"the list\r\n".to_vec()));
        assert_eq!(t.ask(1, 1, 0), ("t=r:x=1:y=1".into(), long));
        assert_eq!(t.ask(1, 2, 0), ("t=r:x=1:y=2".into(), vec![]));
        for (file, name) in [(4, "ENOENT"), (5, "EINVAL"), (6, "EUNKNOWN"), (7, "ENOENT")] {
            assert_eq!(t.ask(1, file, 0), fault(&format!(":x=1:y={file}"), name));
        }
        assert_eq!(t.ask(2, 0, 0), fault(":x=2", "ENOENT"));
        assert_eq!(t.ask(2, 1, 0), fault(":x=2:y=1", "EINVAL"));

        assert_eq!(t.ask(1, 3, 0), ("t=r:x=1:y=3:X=2".into(), b"deep\0to file\0to folder\0to nothing".to_vec()));
        assert_eq!(t.ask(2, 0, 2), ("t=r:x=2:Y=2:X=1:T=1".into(), b"../long".to_vec()));
        assert_eq!(t.ask(3, 0, 2), ("t=r:x=3:Y=2:X=1:T=2".into(), b"deep".to_vec()));
        assert_eq!(t.ask(4, 0, 2), ("t=r:x=4:Y=2:X=1".into(), b"nowhere".to_vec()));
        assert_eq!(t.ask(5, 0, 2), fault(":x=5:Y=2", "EINVAL"));
        assert_eq!(t.ask(1, 0, 2), ("t=r:x=1:Y=2:X=3".into(), b"end".to_vec()));
        assert_eq!(t.ask(1, 0, 3), ("t=r:x=1:Y=3".into(), b"end".to_vec()));
        assert_eq!(t.ask(0, 0, 2), (String::new(), vec![]));
        assert_eq!(t.ask(1, 0, 2), fault(":x=1:Y=2", "EINVAL"));
        assert_eq!(t.giver.names, 3);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn nothing_is_given_before_it_has_fallen() {
        let mut handing = Handing { id: 5, ..Handing::default() };
        let refused = |keys: &str| Some(format!("\x1b]72;t=R{keys}:i=5;EPERM:nothing has fallen here\x1b\\").into_bytes());
        let at = Spot { column: 2, row: 1, x: 20, y: 30 };
        assert_eq!(handing.hangs(at, kind(true)).unwrap(), b"\x1b]72;t=m:x=2:y=1:X=20:Y=30:o=1:i=5;text/uri-list\x1b\\");
        assert_eq!(handing.hangs(at, kind(true)), None);
        assert_eq!(handing.wants(Want { item: 1, ..Want::default() }), refused(":x=1"));
        assert_eq!(handing.wants(Want { item: 1, file: 1, folder: 0 }), refused(":x=1:y=1"));
        assert_eq!(handing.hangs(Spot::default(), kind(true)).unwrap(), b"\x1b]72;t=m:x=0:y=0:X=0:Y=0:o=1:i=5\x1b\\");
        assert_eq!(handing.leaves().unwrap(), b"\x1b]72;t=m:x=-1:y=-1:i=5\x1b\\");
        assert_eq!(handing.leaves(), None);
    }
}
