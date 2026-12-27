//! The files of a transfer. What comes is written as it comes, to a file that nobody takes for
//! the whole one, and gets its name when it is whole. What goes is read as it is sent. So no
//! file is ever held in memory.

use super::names::{self, inner, numbered, split, top};
use super::rules::{End, Heard, Hears, MOST_FILES, Progress, Same};
use crate::system::{Folder, permissions, read_same, settle_file};
use flate2::Compression;
use flate2::write::{ZlibDecoder, ZlibEncoder};
use ori_vt::terminal::transfer::{CHUNK, Entry, Fault, Kind, Status, Teller, What};
use std::collections::{HashMap, HashSet};
use std::fs::{File, Metadata};
use std::hash::{BuildHasher, RandomState};
use std::io::{self, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use xxhash_rust::xxh3::Xxh3Default;

/// Files of one transfer that are written at once. Programs send one after the other.
const MOST_OPEN: usize = 32;
/// Names that are tried for one file.
const MOST_TRIES: usize = 10_000;
/// Folders within folders that are looked through.
const MOST_DEEP: usize = 64;
/// How much more of a file is there before its program is told again.
const TOLD: u64 = 64 << 10;
/// Bytes read of a file at a time.
const READ: usize = 16 * CHUNK;
/// Hidden files that a question names.
const MOST_NAMED: usize = 4;

type Wrong = (Fault, &'static str);

fn wrong(error: &io::Error, what: &'static str) -> Wrong {
    match error.kind() {
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => (Fault::Full, "the disk is full"),
        ErrorKind::PermissionDenied | ErrorKind::ReadOnlyFilesystem => (Fault::Refused, "the system denied permission"),
        ErrorKind::FileTooLarge => (Fault::TooLarge, "the program sent more data than it announced"),
        ErrorKind::InvalidData | ErrorKind::InvalidInput => (Fault::Invalid, "the compressed data is damaged"),
        ErrorKind::ArgumentListTooLong => (Fault::TooMany, "too many files"),
        ErrorKind::NotFound => (Fault::Missing, "the file does not exist"),
        _ => (Fault::Failed, what),
    }
}

/// Leaves a note on where files are that are not whole, so that the next start finds them
/// should this one die. It is held for as long as they are written.
pub struct Mark {
    path: PathBuf,
    _held: File,
    word: String,
}

fn part(word: &str) -> String {
    format!(".{word}.part-")
}

impl Mark {
    pub fn new(notes: &Path, folder: &Path) -> io::Result<Self> {
        if !ori_config::file::folder(notes)? {
            return Err(ErrorKind::NotFound.into());
        }
        let word = format!("ori-term-{:016x}", RandomState::new().hash_one(std::process::id()));
        let path = notes.join(&word);
        let mut held = File::create_new(&path)?;
        held.lock()?;
        held.write_all(folder.to_str().ok_or(ErrorKind::InvalidInput)?.as_bytes())?;
        Ok(Self { path, _held: held, word })
    }
}

impl Drop for Mark {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Takes away what those left that died in the middle.
pub fn sweep(notes: &Path) {
    let Ok(entries) = std::fs::read_dir(notes) else { return };
    for entry in entries.flatten() {
        let (path, word) = (entry.path(), entry.file_name());
        let Some(word) = word.to_str().filter(|w| w.starts_with("ori-term-")) else { continue };
        let Ok(mut note) = File::options().read(true).write(true).open(&path) else { continue };
        let mut folder = String::new();
        // One that is held belongs to somebody who still writes.
        if note.try_lock().is_err() || note.read_to_string(&mut folder).is_err() {
            continue;
        }
        if Path::new(&folder).is_dir() && let Ok(folder) = Folder::open(Path::new(&folder)) {
            for name in folder.names().unwrap_or_default().iter().filter(|n| n.starts_with(&part(word))) {
                let _ = folder.remove(name);
            }
        }
        drop(note);
        let _ = std::fs::remove_file(path);
    }
}

/// Counts what is written and holds it to what was said.
struct Bounded {
    file: File,
    written: u64,
    most: Option<u64>,
}

impl Write for Bounded {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.most.is_some_and(|most| self.written + data.len() as u64 > most) {
            return Err(ErrorKind::FileTooLarge.into());
        }
        let count = self.file.write(data)?;
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

enum Output {
    Plain(Bounded),
    Packed(Box<ZlibDecoder<Bounded>>),
}

impl Output {
    fn to(&mut self) -> &mut dyn Write {
        match self {
            Self::Plain(file) => file,
            Self::Packed(file) => file,
        }
    }

    fn written(&self) -> u64 {
        match self {
            Self::Plain(file) => file.written,
            Self::Packed(file) => file.get_ref().written,
        }
    }

    fn end(self) -> io::Result<Bounded> {
        match self {
            Self::Plain(file) => Ok(file),
            Self::Packed(file) => file.finish(),
        }
    }
}

/// A file that comes.
struct Coming {
    entry: Entry,
    /// Where it goes, by names of ours, and how it will be called there.
    inside: Vec<String>,
    name: String,
    /// What the person said of taken names when they agreed to this one.
    same: Same,
    into: Option<(String, Output)>,
    /// What its program was last told is there.
    told: u64,
}

enum Slot {
    File(Box<Coming>),
    Folder,
    /// Nothing more is taken for it.
    Over,
}

struct Made {
    path: Vec<String>,
    modified: Option<i64>,
    permissions: Option<u32>,
}

/// Files that a program sends, on their way into one folder.
pub struct Incoming<'a, S: FnMut(String)> {
    folder: Folder,
    /// How the folder is called before the program and the person.
    place: String,
    mark: Mark,
    same: Same,
    teller: Teller,
    say: S,
    progress: &'a Progress,
    /// Folders that were sent, by the path the program gave, and where they are here.
    folders: HashMap<String, Vec<String>>,
    made: Vec<Made>,
    files: HashMap<String, Slot>,
    /// Names that are given away already, though nothing may be there yet.
    given: HashSet<(Vec<String>, String)>,
    /// The next number for a name that was wanted before, so that a thousand files of one name
    /// do not each try all numbers.
    numbers: HashMap<(Vec<String>, String), usize>,
    parts: usize,
    open: usize,
    end: End,
}

impl<'a, S: FnMut(String)> Incoming<'a, S> {
    pub fn new(folder: Folder, place: String, mark: Mark, same: Same, teller: Teller, progress: &'a Progress, say: S) -> Self {
        let end = End { files: 0, bytes: 0, last: None, fault: None, stopped: false };
        Self { folder, place, mark, same, teller, say, progress, folders: HashMap::new(), made: Vec::new(), files: HashMap::new(), given: HashSet::new(), numbers: HashMap::new(), parts: 0, open: 0, end }
    }

    /// Goes on until the program is done, or somebody stops it.
    pub fn run(mut self, held: Vec<What>, hears: &Hears, stop: &AtomicBool) -> End {
        self.status("", Status::Done { name: None, size: None });
        let mut held = held.into_iter();
        while let Some(heard) = held.next().map(Heard::Said).or_else(|| hears.next()) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let what = match heard {
                Heard::Said(what) => what,
                Heard::Same(same) => {
                    self.same = same;
                    continue;
                }
                Heard::Refused(file) => {
                    self.refuse(file);
                    continue;
                }
                Heard::Agreed => continue,
            };
            match what {
                What::File(entry) => self.begin(entry),
                What::Data { file, data, last } => self.data(&file, &data, last),
                What::Broken { file } => self.fail(&file, (Fault::Invalid, "the incoming data could not be understood")),
                What::Finish => return self.finish(),
                _ => {}
            }
        }
        self.stop()
    }

    fn status(&mut self, file: &str, status: Status) {
        if let Some(told) = self.teller.status(file, status) {
            (self.say)(told);
        }
    }

    fn shown(&self, inside: &[String], name: &str) -> String {
        inside.iter().map(String::as_str).chain([name]).fold(self.place.clone(), |path, part| path + "/" + part)
    }

    fn within(&self, inside: &[String]) -> io::Result<Option<Folder>> {
        let mut at: Option<Folder> = None;
        for name in inside {
            at = Some(at.as_ref().unwrap_or(&self.folder).sub(name)?);
        }
        Ok(at)
    }

    /// Nothing more is taken for a file, and what there is of it goes.
    fn fail(&mut self, file: &str, (fault, why): Wrong) {
        let gone = self.files.insert(file.into(), Slot::Over);
        let mut name = None;
        if let Some(Slot::File(coming)) = gone {
            name = Some(coming.name.clone());
            self.put_away(*coming);
        }
        if self.end.fault.is_none() {
            self.end.fault = Some(name.map_or_else(|| why.into(), |name| format!("{}: {why}", names::shown(&name, 60))));
        }
        self.status(file, Status::Fault(fault, why));
    }

    /// The person does not want this one, which is no fault that they have to hear of.
    fn refuse(&mut self, file: String) {
        if self.files.len() < MOST_FILES {
            self.files.entry(file.clone()).or_insert(Slot::Over);
        }
        self.status(&file, Status::Fault(Fault::Refused, "the file transfer was declined"));
    }

    fn put_away(&mut self, coming: Coming) {
        if let Some((part, into)) = coming.into {
            drop(into);
            self.open -= 1;
            let _ = self.folder.remove(&part);
        }
    }

    fn begin(&mut self, entry: Entry) {
        let file = entry.file.clone();
        if self.files.contains_key(&file) {
            return self.status(&file, Status::Fault(Fault::Invalid, "the program announced the same file twice"));
        }
        if self.files.len() >= MOST_FILES {
            return self.status(&file, Status::Fault(Fault::TooMany, "too many files"));
        }
        self.files.insert(file.clone(), Slot::Over);
        if let Err(why) = self.place(entry) {
            self.fail(&file, why);
        }
    }

    fn place(&mut self, entry: Entry) -> Result<(), Wrong> {
        if matches!(entry.kind, Kind::Symlink | Kind::Link) {
            return Err((Fault::Refused, "it is a symbolic link and is not saved for safety"));
        }
        // iTerm2 needs no name for a file.
        let given = match &entry.name {
            Some(name) => name.clone(),
            None if self.teller.id.is_empty() => "file".into(),
            None => return Err((Fault::Invalid, "the name is missing or has characters not allowed on this computer")),
        };
        let path = split(&given).filter(|p| *p != ["~"]).ok_or((Fault::Invalid, "the name is missing or has characters not allowed on this computer"))?;
        let file = entry.file.clone();
        if entry.kind == Kind::Directory {
            let own = self.folder_for(&path, true)?;
            if let Some(made) = self.made.iter_mut().find(|m| m.path == own) {
                (made.modified, made.permissions) = (entry.modified, entry.permissions);
            }
            self.files.insert(file.clone(), Slot::Folder);
            let shown = self.shown(&own[..own.len() - 1], &own[own.len() - 1]);
            self.status(&file, Status::Done { name: Some(&shown), size: None });
            return Ok(());
        }
        let (name, above) = path.split_last().ok_or((Fault::Invalid, "the name is missing or has characters not allowed on this computer"))?;
        let inside = self.folder_for(above, false)?;
        let name = if inside.is_empty() { top(name) } else { inner(name) };
        let there = self.within(&inside).map_err(|e| wrong(&e, "its folder could not be opened"))?;
        let there = there.as_ref().unwrap_or(&self.folder);
        let is_free = |name: &String| !self.given.contains(&(inside.clone(), name.clone())) && (self.same == Same::Replace || !there.has(name));
        let wanted = (inside.clone(), name);
        let from = self.numbers.get(&wanted).copied().unwrap_or(0);
        let free = (from..from + MOST_TRIES).map(|n| (n, numbered(&wanted.1, n))).find(|(_, name)| is_free(name));
        let (number, name) = free.ok_or((Fault::Failed, "this name and all numbered names are already taken"))?;
        self.numbers.insert(wanted, number + 1);
        self.progress.expect(entry.size);
        self.given.insert((inside.clone(), name.clone()));
        let shown = self.shown(&inside, &name);
        self.files.insert(file.clone(), Slot::File(Box::new(Coming { entry, inside, name, same: self.same, into: None, told: 0 })));
        self.status(&file, Status::Started(&shown));
        Ok(())
    }

    /// Where a folder that the program has is here. One that was not sent, nor lies in one
    /// that was, is the person's own: what a program calls it does not matter.
    fn folder_for(&mut self, path: &[&str], sent: bool) -> Result<Vec<String>, Wrong> {
        let known = (1..=path.len()).rev().find_map(|n| Some((n, self.folders.get(&path[..n].join("/"))?.clone())));
        let (from, mut own) = match known {
            Some((n, own)) => (n, own),
            None if sent => (path.len() - 1, Vec::new()),
            None => return Ok(Vec::new()),
        };
        for n in from..path.len() {
            let name = if own.is_empty() { top(path[n]) } else { inner(path[n]) };
            own = self.make(own, &name)?;
            self.folders.insert(path[..=n].join("/"), own.clone());
        }
        Ok(own)
    }

    fn make(&mut self, inside: Vec<String>, name: &str) -> Result<Vec<String>, Wrong> {
        const WHY: &str = "its folder could not be created";
        if self.made.len() >= MOST_FILES {
            return Err((Fault::TooMany, "too many folders"));
        }
        let there = self.within(&inside).map_err(|e| wrong(&e, WHY))?;
        let there = there.as_ref().unwrap_or(&self.folder);
        let wanted = (inside.clone(), name.to_string());
        let from = self.numbers.get(&wanted).copied().unwrap_or(0);
        for (number, name) in (from..from + MOST_TRIES).map(|n| (n, numbered(name, n))) {
            let path: Vec<_> = inside.iter().cloned().chain([name.clone()]).collect();
            if self.given.contains(&(inside.clone(), name.clone())) {
                continue;
            }
            match there.make(&name) {
                Ok(()) => self.made.push(Made { path: path.clone(), modified: None, permissions: None }),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                    // What comes is put among what is there, if that may be replaced.
                    if self.same == Same::Number || there.sub(&name).is_err() {
                        continue;
                    }
                }
                Err(e) => return Err(wrong(&e, WHY)),
            }
            self.numbers.insert(wanted, number + 1);
            self.given.insert((inside.clone(), name.clone()));
            if inside.is_empty() {
                self.end.last = Some(name);
            }
            return Ok(path);
        }
        Err((Fault::Failed, "this name and all numbered names are already taken"))
    }

    fn data(&mut self, file: &str, data: &[u8], last: bool) {
        let done = match self.files.get_mut(file) {
            Some(Slot::File(coming)) => {
                if coming.into.is_none() {
                    if self.open == MOST_OPEN {
                        return self.fail(file, (Fault::TooMany, "the program is sending too many files at once"));
                    }
                    let part = format!("{}{}", part(&self.mark.word), self.parts);
                    let made = match self.folder.create(&part) {
                        Ok(made) => Bounded { file: made, written: 0, most: coming.entry.size },
                        Err(e) => return self.fail(file, wrong(&e, "saving to disk failed")),
                    };
                    self.parts += 1;
                    self.open += 1;
                    coming.into = Some((part, if coming.entry.packed { Output::Packed(Box::new(ZlibDecoder::new(made))) } else { Output::Plain(made) }));
                }
                let Some((_, into)) = &mut coming.into else { return };
                let before = into.written();
                let done = into.to().write_all(data);
                let now = into.written();
                self.progress.add(now - before);
                let tells = now - coming.told >= TOLD || coming.told == 0 && now > 0;
                if tells {
                    coming.told = now;
                }
                done.map(|()| (now, tells))
            }
            Some(_) => return,
            None => return self.status(file, Status::Fault(Fault::Invalid, "the program sent data for a file it did not announce")),
        };
        match done {
            Err(e) => self.fail(file, wrong(&e, "saving to disk failed")),
            Ok(_) if last => {
                if let Err(why) = self.complete(file) {
                    self.fail(file, why);
                }
            }
            Ok((now, true)) => self.status(file, Status::Progress(now)),
            Ok(_) => {}
        }
    }

    /// All of it has come, so it gets its name.
    fn complete(&mut self, file: &str) -> Result<(), Wrong> {
        const WHY: &str = "the finished file could not be moved to its folder";
        let Some(Slot::File(coming)) = self.files.get_mut(file) else { return Ok(()) };
        let Some((part, into)) = coming.into.take() else { return Ok(()) };
        self.open -= 1;
        let before = into.written();
        let done = into.end().map_err(|e| wrong(&e, "saving to disk failed")).and_then(|into| {
            self.progress.add(into.written - before);
            if coming.entry.size.is_some_and(|size| size != into.written) {
                return Err((Fault::Failed, "the program sent less data than it announced"));
            }
            // Before its time is set, which this would change on Windows.
            self.folder.mark(&part, &into.file);
            settle_file(&into.file, coming.entry.modified, coming.entry.permissions).map_err(|e| wrong(&e, WHY))?;
            Ok(into.written)
        });
        let (inside, wanted, entry, same) = (coming.inside.clone(), coming.name.clone(), coming.entry.name.clone(), coming.same);
        let put = done.and_then(|written| {
            let there = self.within(&inside).map_err(|e| wrong(&e, WHY))?;
            let there = there.as_ref().unwrap_or(&self.folder);
            // Somebody may have taken the name since it was chosen.
            let first = entry.as_deref().and_then(split).and_then(|p| p.last().map(|n| if inside.is_empty() { top(n) } else { inner(n) })).unwrap_or(wanted.clone());
            for name in [wanted.clone()].into_iter().chain((0..MOST_TRIES).map(|n| numbered(&first, n))) {
                if name != wanted && self.given.contains(&(inside.clone(), name.clone())) {
                    continue;
                }
                match self.folder.put(&part, there, &name, same == Same::Replace) {
                    Ok(()) => return Ok((name, written)),
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    Err(e) => return Err(wrong(&e, WHY)),
                }
            }
            Err((Fault::Failed, "this name and all numbered names are already taken"))
        });
        let (name, written) = put.inspect_err(|_| drop(self.folder.remove(&part)))?;
        self.files.insert(file.into(), Slot::Over);
        self.given.insert((inside.clone(), name.clone()));
        self.end.files += 1;
        self.end.bytes += written;
        self.progress.files.fetch_add(1, Ordering::Relaxed);
        let shown = self.shown(&inside, &name);
        if inside.is_empty() {
            self.end.last = Some(name);
        }
        self.status(file, Status::Done { name: Some(&shown), size: Some(written) });
        Ok(())
    }

    fn put_all_away(&mut self) -> usize {
        let open: Vec<_> = self.files.drain().filter_map(|(_, slot)| if let Slot::File(coming) = slot { Some(*coming) } else { None }).collect();
        let count = open.len();
        open.into_iter().for_each(|coming| self.put_away(coming));
        count
    }

    fn finish(mut self) -> End {
        if self.put_all_away() > 0 && self.end.fault.is_none() {
            self.end.fault = Some("the program stopped before sending everything".into());
        }
        // Whatever is put in a folder changes its time, so the innermost comes first.
        self.made.sort_by_key(|m| std::cmp::Reverse(m.path.len()));
        for made in std::mem::take(&mut self.made) {
            if let Ok(Some(folder)) = self.within(&made.path) {
                let _ = folder.settle(made.modified, made.permissions);
            }
        }
        self.end
    }

    fn stop(mut self) -> End {
        self.put_all_away();
        self.made.sort_by_key(|m| std::cmp::Reverse(m.path.len()));
        for made in std::mem::take(&mut self.made) {
            // One with whole files in it stays, as they do.
            if let Some((name, inside)) = made.path.split_last()
                && let Ok(there) = self.within(inside)
            {
                let _ = there.as_ref().unwrap_or(&self.folder).remove_folder(name);
            }
        }
        self.status("", Status::Canceled);
        self.end.stopped = true;
        self.end
    }
}

struct Found {
    /// What the program calls its request.
    asked: String,
    entry: Entry,
    parent: String,
    target: String,
    path: PathBuf,
    about: Metadata,
}

/// What there is at the paths that a program asks for. Nobody but the person hears of it before
/// they agreed.
#[derive(Default)]
pub struct Listing {
    found: Vec<Found>,
    faults: Vec<(String, Fault, &'static str)>,
    /// The paths as they were asked for, for the person.
    pub asked: Vec<String>,
    /// Hidden files among them or in them, by their first hidden part.
    pub hidden: Vec<String>,
    pub files: usize,
    pub size: u64,
}

/// A path as programs write it, whichever system it is on.
fn written(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    Some(if cfg!(windows) { format!("/{}", text.replace('\\', "/")) } else { text.into() })
}

/// Where a path that a program gave is. What is no full path counts from the person's folder.
fn meant(given: &str, home: &Path) -> Option<PathBuf> {
    let parts: Vec<_> = given.split('/').filter(|p| !p.is_empty() && *p != ".").collect();
    if parts.len() > MOST_DEEP || parts.iter().any(|p| *p == ".." || p.contains('\0')) {
        return None;
    }
    let from = if given.starts_with('/') {
        if cfg!(windows) {
            let drive = parts.first().filter(|d| d.len() == 2 && d.ends_with(':') && d.as_bytes()[0].is_ascii_alphabetic())?;
            return Some(parts[1..].iter().fold(PathBuf::from(format!("{drive}\\")), |path, part| path.join(part))).filter(|_| parts[1..].iter().all(|p| !p.contains(['\\', ':'])));
        }
        PathBuf::from("/")
    } else {
        home.into()
    };
    let skip = usize::from(parts.first() == Some(&"~"));
    (!cfg!(windows) || parts.iter().all(|p| !p.contains(['\\', ':']))).then(|| parts[skip..].iter().fold(from, |path, part| path.join(part)))
}

impl Listing {
    pub fn of(paths: &[Entry], home: &Path) -> Self {
        let mut listing = Self::default();
        for entry in paths {
            let given = entry.name.as_deref().unwrap_or("");
            listing.asked.push(given.into());
            match meant(given, home).filter(|_| !given.is_empty()) {
                None => listing.faults.push((entry.file.clone(), Fault::Invalid, "the requested file path cannot be used")),
                Some(path) => {
                    listing.note_hidden(&path, home);
                    if let Err(e) = listing.walk(&entry.file, path) {
                        let (fault, why) = wrong(&e, "the file could not be opened or read");
                        listing.faults.push((entry.file.clone(), fault, why));
                    }
                }
            }
        }
        listing.link();
        listing
    }

    fn note_hidden(&mut self, path: &Path, home: &Path) {
        let within = path.strip_prefix(home).unwrap_or(path);
        let is_hidden = |part: &std::ffi::OsStr| part.to_string_lossy().starts_with('.');
        if let Some(name) = within.iter().find(|p| is_hidden(p)).map(|p| p.to_string_lossy().into_owned())
            && !self.hidden.contains(&name)
            && self.hidden.len() <= MOST_NAMED
        {
            self.hidden.push(name);
        }
    }

    fn walk(&mut self, asked: &str, path: PathBuf) -> io::Result<()> {
        // A path that somebody only printed can be a pipe or a device, which has no end.
        let mut open = vec![(path, String::new(), 0)];
        let mut first = true;
        while let Some((path, parent, depth)) = open.pop() {
            let about = match path.symlink_metadata() {
                Ok(about) => about,
                Err(e) if first => return Err(e),
                Err(_) => continue,
            };
            let kind = about.file_type();
            let kind = if kind.is_symlink() { Kind::Symlink } else if kind.is_dir() { Kind::Directory } else if kind.is_file() { Kind::Regular } else if first { return Err(ErrorKind::Unsupported.into()) } else { continue };
            first = false;
            if self.found.len() >= MOST_FILES || depth > MOST_DEEP {
                return Err(ErrorKind::ArgumentListTooLong.into());
            }
            let Some(name) = written(&path) else { continue };
            let own = (self.found.len() + 1).to_string();
            if kind == Kind::Directory {
                let mut inside: Vec<_> = std::fs::read_dir(&path)?.flatten().map(|e| e.path()).take(MOST_FILES).collect();
                inside.sort();
                for path in &inside {
                    self.note_hidden(path.file_name().map_or(path, Path::new), Path::new(""));
                }
                open.extend(inside.into_iter().rev().map(|path| (path, own.clone(), depth + 1)));
            } else if kind == Kind::Regular {
                self.files += 1;
                self.size += about.len();
            }
            let modified = about.modified().ok().and_then(|at| match at.duration_since(std::time::UNIX_EPOCH) {
                Ok(after) => i64::try_from(after.as_nanos()).ok(),
                Err(before) => i64::try_from(before.duration().as_nanos()).ok().map(|n| -n),
            });
            let entry = Entry { file: own, name: Some(name), kind, size: Some(about.len()), modified, permissions: Some(permissions(&about)), ..Entry::default() };
            self.found.push(Found { asked: asked.into(), entry, parent, target: String::new(), path, about });
        }
        Ok(())
    }

    /// Says of each link whether it leads to something that goes too.
    fn link(&mut self) {
        let own: HashMap<_, _> = self.found.iter().map(|f| (f.path.clone(), f.entry.file.clone())).collect();
        for link in self.found.iter_mut().filter(|f| f.entry.kind == Kind::Symlink) {
            let Ok(to) = std::fs::read_link(&link.path) else { continue };
            let mut at = link.path.parent().map(Path::to_path_buf).unwrap_or_default();
            for part in to.components() {
                match part {
                    std::path::Component::ParentDir => drop(at.pop()),
                    std::path::Component::CurDir => {}
                    part => at.push(part),
                }
            }
            link.target = own.get(&at).cloned().unwrap_or_default();
        }
    }
}

/// Gives a program what the person agreed to, and nothing that was not on the list.
pub struct Outgoing<'a, S: Fn(String) -> bool> {
    pub listing: Listing,
    pub home: PathBuf,
    pub teller: Teller,
    pub progress: &'a Progress,
    /// Waits until the program has taken it. False if there is nobody any more.
    pub say: S,
}

impl<S: Fn(String) -> bool> Outgoing<'_, S> {
    fn status(&self, file: &str, status: Status) -> bool {
        self.teller.status(file, status).is_none_or(&self.say)
    }

    pub fn run(self, hears: &Hears, stop: &AtomicBool) -> End {
        let mut end = End { files: 0, bytes: 0, last: None, fault: None, stopped: false };
        self.progress.expect(Some(self.listing.size));
        let mut heard = self.status("", Status::Done { name: None, size: None });
        for (file, fault, why) in &self.listing.faults {
            heard &= self.status(file, Status::Fault(*fault, why));
        }
        for found in &self.listing.found {
            if !heard || stop.load(Ordering::Relaxed) {
                break;
            }
            heard = (self.say)(self.teller.listed(&found.asked, &found.entry, &found.parent, &found.target));
        }
        heard = heard && (self.say)(self.teller.all_listed(&written(&self.home).unwrap_or_default()));
        let known: HashMap<_, _> = self.listing.found.iter().filter_map(|f| Some((f.entry.name.as_deref()?, f))).collect();
        // Those that first send what they have already, to get only what differs.
        let mut compared: HashMap<String, Entry> = HashMap::new();
        let mut finished = false;
        while heard && !stop.load(Ordering::Relaxed) {
            let wanted = match hears.said() {
                Some(What::File(entry)) if entry.delta && compared.len() < MOST_FILES => {
                    compared.insert(entry.file.clone(), entry);
                    continue;
                }
                Some(What::File(entry)) => entry,
                Some(What::Data { file, last: true, .. }) => match compared.remove(&file) {
                    Some(entry) => entry,
                    None => continue,
                },
                Some(What::Finish) => {
                    finished = true;
                    break;
                }
                Some(_) => continue,
                None => break,
            };
            let found = wanted.name.as_deref().and_then(|name| known.get(name));
            let given = found.ok_or(Some((Fault::Refused, "no permission was given to read this file"))).and_then(|found| self.give(&wanted, found, stop));
            match given {
                Ok(bytes) => {
                    end.files += 1;
                    end.bytes += bytes;
                    self.progress.files.fetch_add(1, Ordering::Relaxed);
                }
                Err(None) => break,
                Err(Some((fault, why))) => {
                    end.fault.get_or_insert_with(|| format!("{}: {why}", names::shown(wanted.name.as_deref().unwrap_or("?"), 60)));
                    heard = self.status(&wanted.file, Status::Fault(fault, why));
                }
            }
        }
        if !finished {
            self.status("", Status::Canceled);
            end.stopped = true;
        }
        end
    }

    /// Nothing is wrong with a file if the program or the person wants no more of it.
    fn give(&self, wanted: &Entry, found: &Found, stop: &AtomicBool) -> Result<u64, Option<Wrong>> {
        const WHY: &str = "the file could not be opened or read";
        let mut file: Box<dyn Read> = match found.entry.kind {
            Kind::Regular => Box::new(read_same(&found.path, &found.about).map_err(|e| Some(wrong(&e, WHY)))?),
            Kind::Symlink => {
                let to = std::fs::read_link(&found.path).map_err(|e| Some(wrong(&e, WHY)))?;
                Box::new(io::Cursor::new(to.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/").into_bytes()))
            }
            _ => return Err(Some((Fault::Invalid, "it is a folder and cannot be sent"))),
        };
        let mut packed = wanted.packed.then(|| ZlibEncoder::new(Vec::new(), Compression::fast()));
        let mut sum = wanted.delta.then(Xxh3Default::new);
        let (mut data, mut bytes) = (vec![0; READ], 0);
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(None);
            }
            let count = match file.read(&mut data) {
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                count => count.map_err(|e| Some(wrong(&e, WHY)))?,
            };
            bytes += count as u64;
            let mut out = data[..count].to_vec();
            if let Some(sum) = &mut sum {
                // As the difference to a file of which nothing is used.
                sum.update(&out);
                let mut step = if count > 0 { [&[1][..], &(count as u32).to_le_bytes()].concat() } else { [&[2, 16, 0][..], &sum.digest128().to_be_bytes()].concat() };
                step.append(&mut out);
                out = step;
            }
            if let Some(packer) = &mut packed {
                let failed = |e: io::Error| Some(wrong(&e, WHY));
                packer.write_all(&out).map_err(failed)?;
                if count == 0 {
                    packer.try_finish().map_err(failed)?;
                }
                out = std::mem::take(packer.get_mut());
            }
            if (!out.is_empty() || count == 0) && !(self.say)(self.teller.data(&wanted.file, &out, count == 0)) {
                return Err(None);
            }
            self.progress.add(count as u64);
            if count == 0 {
                return Ok(bytes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::rules::{Answer, Desk, Shown};
    use ori_vt::terminal::transfer::{Quiet, Said};
    use std::cell::RefCell;

    struct Place(PathBuf);

    impl Place {
        fn new(name: &str) -> Self {
            let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(format!("../../.local/test/transfer-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("into")).unwrap();
            Self(root.canonicalize().unwrap())
        }

        fn inbox(&self) -> PathBuf {
            self.0.join("into")
        }

        /// Everything in the folder, with what is in the files.
        fn tree(&self) -> Vec<String> {
            fn walk(at: &Path, name: &str, out: &mut Vec<String>) {
                let mut all: Vec<_> = std::fs::read_dir(at).unwrap().map(|e| e.unwrap()).collect();
                all.sort_by_key(|e| e.file_name());
                for entry in all {
                    let name = format!("{name}{}", entry.file_name().to_str().unwrap());
                    let kind = entry.file_type().unwrap();
                    if kind.is_dir() {
                        out.push(format!("{name}/"));
                        walk(&entry.path(), &format!("{name}/"), out);
                    } else if kind.is_symlink() {
                        out.push(format!("{name}@"));
                    } else {
                        out.push(format!("{name}={}", String::from_utf8_lossy(&std::fs::read(entry.path()).unwrap())));
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.inbox(), "", &mut out);
            out
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn entry(file: &str, name: &str) -> Entry {
        Entry { file: file.into(), name: Some(name.into()), ..Entry::default() }
    }

    fn data(file: &str, text: impl AsRef<[u8]>, last: bool) -> What {
        What::Data { file: file.into(), data: text.as_ref().into(), last }
    }

    fn folder(file: &str, name: &str) -> What {
        What::File(Entry { kind: Kind::Directory, ..entry(file, name) })
    }

    /// Runs a transfer of which all is there at once, and returns what its program was told.
    fn takes(place: &Place, id: &str, same: Same, mut said: Vec<What>, whole: bool) -> (End, Vec<String>) {
        let desk = Desk::default();
        desk.take(Said { id: "".into(), what: What::Send { quiet: Quiet::Nothing, waits: false } });
        desk.take(Said { id: "".into(), what: What::File(entry("", "x")) });
        desk.take(Said { id: "".into(), what: What::Finish });
        let granted = desk.answer(0, Answer::Once, Shown::All).ok().unwrap();
        let told = RefCell::new(Vec::new());
        if whole {
            said.push(What::Finish);
        }
        let end = {
            let mark = Mark::new(&place.0.join("notes"), &place.inbox()).unwrap();
            let teller = Teller { id: id.into(), quiet: Quiet::All };
            let incoming = Incoming::new(Folder::open(&place.inbox()).unwrap(), "~/into".into(), mark, same, teller, &granted.progress, |t| told.borrow_mut().push(heard(&t)));
            incoming.run(said, &granted.hears, &granted.stop)
        };
        assert_eq!(std::fs::read_dir(place.0.join("notes")).unwrap().count(), 0);
        (end, told.into_inner())
    }

    /// An answer in short: the file, the word and the name or size.
    fn heard(packet: &str) -> String {
        use base64::Engine;
        let mut out = String::new();
        for field in packet.trim_start_matches("\x1b]5113;").trim_end_matches("\x1b\\").split(';') {
            let (key, value) = field.split_once('=').unwrap();
            let text = || String::from_utf8_lossy(&base64::engine::general_purpose::STANDARD_NO_PAD.decode(value).unwrap()).into_owned();
            match key {
                "fid" => out += &format!("{value} "),
                "st" | "n" | "d" => out += &format!("{} ", text()),
                "sz" => out += value,
                _ => {}
            }
        }
        out.trim().into()
    }

    #[test]
    fn a_tree_is_put_into_the_folder_whatever_paths_it_names() {
        let place = Place::new("tree");
        let (end, told) = takes(&place, "s", Same::Number, vec![
            folder("d", "/etc/deep/dir"),
            What::File(entry("a", "/etc/deep/dir/a.txt")),
            What::File(entry("g", "/etc/deep/dir/.git/x/config")),
            What::File(entry("b", "~/.bashrc")),
            data("a", "one ", false),
            data("a", "two", true),
            data("g", "", true),
            data("b", "x", true),
        ], true);
        assert_eq!(place.tree(), ["_.bashrc=x", "dir/", "dir/.git/", "dir/.git/x/", "dir/.git/x/config=", "dir/a.txt=one two"]);
        assert_eq!(told, ["OK", "d OK ~/into/dir", "a STARTED ~/into/dir/a.txt", "g STARTED ~/into/dir/.git/x/config", "b STARTED ~/into/_.bashrc", "a PROGRESS 4", "a OK ~/into/dir/a.txt 7", "g OK ~/into/dir/.git/x/config 0", "b OK ~/into/_.bashrc 1"]);
        assert_eq!((end.files, end.bytes, end.last.as_deref(), end.fault), (3, 8, Some("_.bashrc"), None));
    }

    #[test]
    fn no_name_leads_out_of_the_folder() {
        let place = Place::new("out");
        std::fs::write(place.0.join("x"), "mine").unwrap();
        let names = ["../x", "/a/../../x", "..", "/", "~", "..\\..\\x", "a/..\\x"];
        let said = names.iter().enumerate().flat_map(|(n, name)| [What::File(entry(&n.to_string(), name)), data(&n.to_string(), "bad", true)]).collect();
        let (_, told) = takes(&place, "s", Same::Replace, said, true);
        assert_eq!(told.iter().filter(|t| t.contains("EINVAL")).count(), 5, "{told:?}");
        assert_eq!(place.tree(), [".._.._x=bad", ".._x=bad"].map(|n| n.replacen("..", "_..", 1)));
        assert_eq!(std::fs::read(place.0.join("x")).unwrap(), b"mine");
    }

    #[test]
    fn what_is_there_stays_unless_it_may_be_replaced() {
        let place = Place::new("same");
        std::fs::write(place.inbox().join("a.txt"), "old").unwrap();
        std::fs::create_dir(place.inbox().join("d")).unwrap();
        std::fs::write(place.inbox().join("d/k"), "old").unwrap();
        let said = || vec![What::File(entry("1", "/a.txt")), data("1", "new", true), folder("2", "/d"), What::File(entry("3", "/d/k")), data("3", "new", true)];
        takes(&place, "s", Same::Number, said(), true);
        assert_eq!(place.tree(), ["a (2).txt=new", "a.txt=old", "d/", "d/k=old", "d (2)/", "d (2)/k=new"]);
        takes(&place, "s", Same::Replace, said(), true);
        assert_eq!(place.tree(), ["a (2).txt=new", "a.txt=new", "d/", "d/k=new", "d (2)/", "d (2)/k=new"]);
        // Two of one name in one transfer are two files, and a folder never makes way for one.
        let (_, told) = takes(&place, "s", Same::Replace, vec![What::File(entry("1", "/z/d")), data("1", "f", true), What::File(entry("2", "/y/a.txt")), What::File(entry("3", "/x/a.txt")), data("2", "2", true), data("3", "3", true)], true);
        assert!(place.tree().contains(&"d/k=new".into()) && place.tree().contains(&"d (3)=f".into()), "{told:?}");
        assert!(place.tree().contains(&"a.txt=2".into()) && place.tree().contains(&"a (2).txt=3".into()), "{:?}", place.tree());
    }

    /// Runs a transfer whose question named the first files, then answers for those named later.
    fn asked_twice(place: &Place, first: Answer, second: Answer) -> (End, Vec<String>) {
        let desk = Desk::default();
        let says = |what| desk.take(Said { id: "s".into(), what });
        says(What::Send { quiet: Quiet::All, waits: true });
        says(What::File(entry("1", "/a")));
        let same = |answer| if answer == Answer::Replace { Same::Replace } else { Same::Number };
        let granted = desk.answer(0, first, Shown::First(1)).ok().unwrap();
        [What::File(entry("2", "/b")), What::File(entry("3", "/c")), data("1", "new", true), data("2", "new", true), data("3", "new", true), What::Finish].into_iter().for_each(|what| { says(what); });
        assert!(desk.answer_later(0, second, Shown::First(2), same(second)));
        let told = RefCell::new(Vec::new());
        let mark = Mark::new(&place.0.join("notes"), &place.inbox()).unwrap();
        let incoming = Incoming::new(Folder::open(&place.inbox()).unwrap(), "~/into".into(), mark, same(first), granted.teller, &granted.progress, |t| told.borrow_mut().push(heard(&t)));
        let end = incoming.run(granted.held, &granted.hears, &granted.stop);
        (end, told.into_inner())
    }

    #[test]
    fn overwriting_is_for_the_files_that_were_named() {
        for (first, second, wanted) in [
            (Answer::Replace, Answer::Once, &["a=new", "b=old", "b (2)=new", "c=new"][..]),
            (Answer::Once, Answer::Replace, &["a=old", "a (2)=new", "b=new", "c=new"]),
            (Answer::Replace, Answer::Refused, &["a=new", "b=old"]),
        ] {
            let place = Place::new("twice");
            ["a", "b"].into_iter().for_each(|name| std::fs::write(place.inbox().join(name), "old").unwrap());
            let (end, told) = asked_twice(&place, first, second);
            let (mut tree, mut wanted) = (place.tree(), wanted.to_vec());
            tree.sort();
            wanted.sort();
            assert_eq!(tree, wanted, "{told:?}");
            assert_eq!((end.fault, end.stopped), (None, false));
            assert_eq!(told.iter().filter(|t| t.contains("EPERM")).count(), if second == Answer::Refused { 2 } else { 0 }, "{told:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_are_neither_taken_nor_followed() {
        use std::os::unix::fs::symlink;
        let place = Place::new("links");
        std::fs::create_dir(place.0.join("away")).unwrap();
        std::fs::write(place.0.join("away/f"), "mine").unwrap();
        symlink(place.0.join("away/f"), place.inbox().join("a")).unwrap();
        symlink(place.0.join("away"), place.inbox().join("d")).unwrap();
        symlink("nowhere", place.inbox().join("n")).unwrap();
        for same in [Same::Number, Same::Replace] {
            let link = |file: &str, kind| What::File(Entry { kind, ..entry(file, "/l") });
            let (_, told) = takes(&place, "s", same, vec![
                link("0", Kind::Symlink), data("0", "path:/etc", true), link("9", Kind::Link), data("9", "0", true), What::File(entry("8", "/l/passwd")), data("8", "x", true),
                What::File(entry("1", "/a")), data("1", "new", true),
                folder("2", "/d"), What::File(entry("3", "/d/f")), data("3", "new", true),
                What::File(entry("4", "/n")), data("4", "new", true),
            ], true);
            assert_eq!(told.iter().filter(|t| t.contains("EPERM")).count(), 2, "{told:?}");
        }
        assert_eq!(std::fs::read(place.0.join("away/f")).unwrap(), b"mine");
        assert_eq!((std::fs::read_dir(place.0.join("away")).unwrap().count(), place.0.join("into/nowhere").exists()), (1, false));
        assert!(place.tree().contains(&"d@".into()) && place.tree().contains(&"d (2)/f=new".into()));
        // The link itself made way, and not what it led to.
        assert!(place.tree().contains(&"a=new".into()));
    }

    /// Somebody else on this computer puts something there while a file comes.
    #[cfg(unix)]
    #[test]
    fn what_is_planted_meanwhile_leads_nowhere() {
        let place = Place::new("planted");
        std::fs::create_dir(place.0.join("away")).unwrap();
        let mark = Mark::new(&place.0.join("notes"), &place.inbox()).unwrap();
        let progress = Progress::default();
        let mut incoming = Incoming::new(Folder::open(&place.inbox()).unwrap(), "~".into(), mark, Same::Number, Teller::default(), &progress, |_| ());
        incoming.begin(Entry { kind: Kind::Directory, ..entry("d", "/d") });
        incoming.begin(entry("1", "/d/f"));
        incoming.begin(entry("2", "/g"));
        incoming.data("1", b"x", false);
        incoming.data("2", b"x", false);
        std::fs::remove_dir(place.inbox().join("d")).unwrap();
        std::os::unix::fs::symlink(place.0.join("away"), place.inbox().join("d")).unwrap();
        std::fs::write(place.inbox().join("g"), "theirs").unwrap();
        incoming.data("1", b"", true);
        incoming.data("2", b"", true);
        assert!(incoming.finish().fault.is_some());
        assert_eq!(std::fs::read_dir(place.0.join("away")).unwrap().count(), 0);
        assert_eq!(place.tree(), ["d@", "g=theirs", "g (2)=x"]);
    }

    /// A junction needs no rights, so any program on Windows can make one.
    #[cfg(windows)]
    #[test]
    fn a_junction_leads_nowhere() {
        let place = Place::new("junction");
        let away = place.0.join("away");
        std::fs::create_dir(&away).unwrap();
        let junction = |name: &str| {
            let plain = |path: PathBuf| path.to_str().unwrap().replace('/', "\\");
            std::process::Command::new("cmd").args(["/c", "mklink", "/J", &plain(place.inbox().join(name)), &plain(away.clone())]).output().unwrap().status.success()
        };
        assert!(junction("there"));
        for same in [Same::Number, Same::Replace] {
            takes(&place, "s", same, vec![folder("1", "/there"), What::File(entry("2", "/there/f")), data("2", "x", true)], true);
        }
        assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0);

        // One that is put in the place of a folder while a file comes is not followed.
        let mark = Mark::new(&place.0.join("notes"), &place.inbox()).unwrap();
        let progress = Progress::default();
        let mut incoming = Incoming::new(Folder::open(&place.inbox()).unwrap(), "~".into(), mark, Same::Number, Teller::default(), &progress, |_| ());
        incoming.begin(Entry { kind: Kind::Directory, ..entry("d", "/d") });
        incoming.begin(entry("1", "/d/f"));
        std::fs::remove_dir(place.inbox().join("d")).unwrap();
        assert!(junction("d"));
        incoming.data("1", b"x", true);
        assert!(incoming.finish().fault.is_some());
        assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0);

        // And none can be put there between the look at a folder and the use of its path.
        std::fs::create_dir(place.inbox().join("e")).unwrap();
        let exchanged = || std::fs::rename(place.inbox().join("e"), place.0.join("moved")).is_ok() || std::fs::remove_dir(place.inbox().join("e")).is_ok();
        let held = Folder::open(&place.inbox()).unwrap().sub("e").unwrap();
        assert!(!exchanged(), "it is held");
        drop(held);
        assert!(exchanged(), "and only as long as it is written in");
    }

    #[test]
    fn a_file_is_held_to_its_size() {
        let place = Place::new("size");
        let sized = |file: &str, size| What::File(Entry { size: Some(size), ..entry(file, file) });
        let (end, told) = takes(&place, "s", Same::Number, vec![
            sized("long", 3), data("long", "1234", false), data("long", "5", true),
            sized("short", 3), data("short", "12", true),
            sized("right", 3), data("right", "123", true),
        ], true);
        assert_eq!(place.tree(), ["right=123"]);
        assert_eq!(told.iter().filter(|t| t.starts_with("long")).collect::<Vec<_>>(), ["long STARTED ~/into/long", "long EFBIG:the program sent more data than it announced"]);
        assert!(told.contains(&"short EIO:the program sent less data than it announced".into()));
        assert_eq!(end.fault.unwrap(), "long: the program sent more data than it announced");
    }

    #[test]
    fn packed_data_is_unpacked_as_it_comes() {
        let place = Place::new("packed");
        let pack = |data: &[u8]| {
            let mut packer = ZlibEncoder::new(Vec::new(), Compression::fast());
            packer.write_all(data).unwrap();
            packer.finish().unwrap()
        };
        let packed = |file: &str, size| What::File(Entry { packed: true, size, ..entry(file, file) });
        let text = "all work and no play ".repeat(1000);
        let mut said = vec![packed("a", None)];
        let whole = pack(text.as_bytes());
        said.extend(whole.chunks(7).map(|part| data("a", part, false)));
        said.push(data("a", "", true));
        // A few bytes that would fill a disk, one that is cut off, and one that is none.
        said.extend([packed("bomb", Some(10)), data("bomb", pack(&vec![0; 10 << 20]), true)]);
        said.extend([packed("cut", None), data("cut", &whole[..whole.len() / 2], true)]);
        said.extend([packed("none", None), data("none", "what is this", true)]);
        said.extend([packed("empty", None), data("empty", pack(b""), true)]);
        let (_, told) = takes(&place, "s", Same::Number, said, true);
        assert_eq!(place.tree(), [format!("a={text}"), "empty=".into()], "{told:?}");
        assert!(told.contains(&"bomb EFBIG:the program sent more data than it announced".into()) && told.contains(&"none EINVAL:the compressed data is damaged".into()));
    }

    #[cfg(unix)]
    #[test]
    fn times_and_rights_are_kept_but_none_to_run_as_another() {
        use std::os::unix::fs::MetadataExt;
        let place = Place::new("rights");
        let with = |file: &str, kind, permissions| What::File(Entry { kind, modified: Some(1_500_000_000_000_000_007), permissions: Some(permissions), ..entry(file, &format!("/{file}").replace("in", "d/in")) });
        takes(&place, "s", Same::Number, vec![with("d", Kind::Directory, 0o555), with("in", Kind::Regular, 0o6755), data("in", "x", true), with("p", Kind::Regular, 0o600), data("p", "x", true)], true);
        let about = |name: &str| std::fs::metadata(place.inbox().join(name)).unwrap();
        assert_eq!([about("d/in"), about("p")].map(|a| a.mode() & 0o7777), [0o755, 0o600]);
        assert_eq!(["d", "d/in"].map(|n| (about(n).mtime(), about(n).mtime_nsec())), [(1_500_000_000, 7); 2]);
        assert_eq!(about("d").mode() & 0o7700, 0o700, "the person can still clear it away");
    }

    /// The system asks before it runs something that came from elsewhere, if it can tell.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn what_comes_bears_the_mark_of_the_system() {
        let place = Place::new("mark");
        let named = |file: &str| What::File(Entry { modified: Some(1_500_000_000_000_000_000), permissions: Some(0o444), ..entry(file, &format!("/{file}")) });
        takes(&place, "s", Same::Number, vec![named("a.exe"), data("a.exe", "x", true), folder("d", "/d"), What::File(entry("in", "/d/in")), data("in", "x", true)], true);
        for name in ["a.exe", "d/in"] {
            #[cfg(windows)]
            assert!(std::fs::read_to_string(place.inbox().join(format!("{name}:Zone.Identifier"))).unwrap().contains("ZoneId=3"), "{name}");
            #[cfg(target_os = "macos")]
            {
                let mut held = [0u8; 64];
                let count = rustix::fs::getxattr(place.inbox().join(name), "com.apple.quarantine", &mut held[..]).unwrap();
                assert!(held[..count].starts_with(b"0081;") && held[..count].ends_with(b";ori-term;"), "{name}");
            }
        }
        let modified = std::fs::metadata(place.inbox().join("a.exe")).unwrap().modified().unwrap();
        assert_eq!(modified.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs(), 1_500_000_000);
    }

    #[test]
    fn a_stop_leaves_whole_files_and_no_parts() {
        let place = Place::new("stop");
        std::fs::write(place.inbox().join("a"), "old").unwrap();
        let said = vec![folder("d", "/d"), folder("e", "/e"), What::File(entry("1", "/d/x")), data("1", "x", true), What::File(entry("2", "/a")), data("2", "ha", false), What::File(entry("3", "/e/y")), data("3", "ha", false)];
        let (end, told) = takes(&place, "s", Same::Replace, said, false);
        assert_eq!(place.tree(), ["a=old", "d/", "d/x=x"]);
        assert!(end.stopped && told.last().unwrap() == "CANCELED");
    }

    #[test]
    fn a_program_that_ends_too_early_is_no_success() {
        let place = Place::new("early");
        let (end, _) = takes(&place, "s", Same::Number, vec![What::File(entry("1", "/a")), data("1", "ha", false)], true);
        assert_eq!((place.tree().len(), end.fault.as_deref()), (0, Some("the program stopped before sending everything")));
    }

    #[test]
    fn mistakes_cost_only_their_own_file() {
        let place = Place::new("mistakes");
        let mut said = vec![data("x", "1", true), What::File(entry("1", "/a")), What::File(entry("1", "/b")), What::Broken { file: "1".into() }, data("1", "late", true), What::File(Entry { name: None, ..entry("2", "") }), What::File(entry("ok", "/ok")), data("ok", "k", true), data("ok", "more", true)];
        said.extend((0..40).flat_map(|n| [What::File(entry(&format!("m{n}"), &format!("/m{n}"))), data(&format!("m{n}"), "x", false)]));
        let (_, told) = takes(&place, "s", Same::Number, said, true);
        assert_eq!(place.tree(), ["ok=k"]);
        assert_eq!(told.iter().filter(|t| t.contains("EMFILE")).count(), 40 - MOST_OPEN);
        assert_eq!(told.iter().filter(|t| t.contains("EINVAL")).count(), 4, "{told:?}");
    }

    #[test]
    fn thousands_of_files_come_up_to_a_bound() {
        let place = Place::new("many");
        let said = (0..3000).flat_map(|n| [What::File(entry(&n.to_string(), "/one name")), data(&n.to_string(), "", true)]).collect();
        let (end, _) = takes(&place, "s", Same::Number, said, true);
        assert_eq!((end.files, end.fault, place.tree().len()), (3000, None, 3000));
        // Links are refused at once, so that no disk is needed to count so far.
        let links = (0..MOST_FILES + 2).map(|n| What::File(Entry { kind: Kind::Link, ..entry(&n.to_string(), "/l") })).collect();
        let (_, told) = takes(&place, "s", Same::Number, links, true);
        assert_eq!(told.iter().filter(|t| t.contains("EMFILE")).count(), 2);
    }

    #[test]
    fn a_full_disk_is_called_that() {
        assert_eq!(wrong(&ErrorKind::StorageFull.into(), "").0, Fault::Full);
        assert_eq!(wrong(&ErrorKind::QuotaExceeded.into(), "").0, Fault::Full);
    }

    /// iTerm2's sequences need no name, and no answer goes out.
    #[test]
    fn a_file_without_a_name_gets_one() {
        let place = Place::new("nameless");
        takes(&place, "", Same::Number, vec![What::File(Entry::default()), data("", "x", true)], true);
        assert_eq!(place.tree(), ["file=x"]);
    }

    #[test]
    fn what_a_crash_left_goes_at_the_next_start() {
        let place = Place::new("sweep");
        let notes = place.0.join("notes");
        let (alive, dead) = (Mark::new(&notes, &place.inbox()).unwrap(), Mark::new(&notes, &place.inbox()).unwrap());
        for (mark, name) in [(&alive, "1"), (&dead, "2")] {
            std::fs::write(place.inbox().join(format!("{}{name}", part(&mark.word))), name).unwrap();
        }
        std::fs::write(place.inbox().join("ori-term-notes"), "mine").unwrap();
        // Its lock ends with it, and the note stays.
        let Mark { path, _held, .. } = &dead;
        _held.unlock().unwrap();
        sweep(&notes);
        assert_eq!((path.exists(), alive.path.exists()), (false, true));
        assert_eq!(place.tree().iter().map(|n| n.rsplit_once('=').unwrap().1).collect::<Vec<_>>(), ["1", "mine"]);
        sweep(&place.0.join("missing"));
    }

    fn asks(paths: &[&str]) -> Vec<Entry> {
        paths.iter().enumerate().map(|(n, path)| entry(&n.to_string(), path)).collect()
    }

    fn gives(listing: Listing, home: &Path, quiet: Quiet, said: Vec<What>) -> (End, Vec<String>) {
        let desk = Desk::default();
        desk.take(Said { id: "r".into(), what: What::Receive { quiet: Quiet::All, count: 1 } });
        desk.take(Said { id: "r".into(), what: What::File(entry("", "x")) });
        desk.looked(0);
        let granted = desk.answer(0, Answer::Once, Shown::All).ok().unwrap();
        said.into_iter().for_each(|what| { desk.take(Said { id: "r".into(), what }); });
        desk.take(Said { id: "r".into(), what: What::Finish });
        let told = RefCell::new(Vec::new());
        let outgoing = Outgoing { listing, home: home.into(), teller: Teller { id: "r".into(), quiet }, progress: &granted.progress, say: |t: String| { told.borrow_mut().push(t); true } };
        let end = outgoing.run(&granted.hears, &granted.stop);
        (end, told.into_inner())
    }

    #[test]
    fn what_is_asked_for_is_listed_and_only_that_goes() {
        let place = Place::new("give");
        let root = place.inbox();
        std::fs::create_dir_all(root.join("d/.ssh")).unwrap();
        std::fs::write(root.join("d/.ssh/key"), "secret").unwrap();
        std::fs::write(root.join("d/f"), "text").unwrap();
        std::fs::write(root.join("other"), "mine").unwrap();
        let listing = Listing::of(&asks(&["~/d", "~/missing", "~/../x", ""]), &root);
        assert_eq!((listing.files, listing.size, &listing.hidden[..]), (2, 10, &[".ssh".to_string()][..]));
        let name = |path: &str| written(&root.join(path)).unwrap();
        let (end, told) = gives(listing, &root, Quiet::All, vec![What::File(entry("9", &name("d/f"))), What::File(entry("8", &name("other"))), What::File(entry("7", &name("d")))]);
        let told: Vec<_> = told.iter().map(|t| heard(t)).collect();
        assert_eq!(told[0], "OK");
        assert_eq!(told[1..4], ["1 ENOENT:the file does not exist", "2 EINVAL:the requested file path cannot be used", "3 EINVAL:the requested file path cannot be used"]);
        assert!(told[4].starts_with(&format!("0 1 {}", name("d"))) && told[7].starts_with(&format!("0 4 {} 4", name("d/f"))), "{told:?}");
        assert_eq!(told[8], format!("OK {}", written(&root).unwrap()));
        assert_eq!(told[9..], ["9 text", "9", "8 EPERM:no permission was given to read this file", "7 EINVAL:it is a folder and cannot be sent"]);
        assert_eq!((end.files, end.bytes, end.stopped), (1, 4, false));
        assert_eq!(Listing::of(&asks(&["~/d/.ssh/key"]), &root).hidden, [".ssh"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_goes_as_a_link_and_a_file_that_was_exchanged_does_not() {
        let place = Place::new("exchange");
        let root = place.inbox();
        std::fs::write(root.join("f"), "text").unwrap();
        std::fs::write(root.join("secret"), "mine").unwrap();
        std::os::unix::fs::symlink("f", root.join("in")).unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.join("out")).unwrap();
        let listing = Listing::of(&asks(&["~/f", "~/in", "~/out"]), &root);
        assert_eq!(listing.found.iter().map(|f| f.target.as_str()).collect::<Vec<_>>(), ["", "1", ""]);
        std::fs::rename(root.join("secret"), root.join("f")).unwrap();
        let name = |path: &str| written(&root.join(path)).unwrap();
        let (_, told) = gives(listing, &root, Quiet::Nothing, vec![What::File(entry("9", &name("f"))), What::File(entry("8", &name("out")))]);
        let told: Vec<_> = told.iter().map(|t| heard(t)).collect();
        assert_eq!(told[told.len() - 2..], ["8 /etc/passwd", "8"], "{told:?}");
        assert!(!told.iter().any(|t| t.contains("mine")));
        // A pipe would never end.
        rustix::fs::mknodat(rustix::fs::CWD, root.join("pipe"), rustix::fs::FileType::Fifo, rustix::fs::Mode::from_raw_mode(0o600), 0).unwrap();
        assert_eq!(Listing::of(&asks(&["~/pipe"]), &root).faults.len(), 1);
    }

    #[test]
    fn a_file_goes_packed_or_as_a_difference_to_nothing() {
        use base64::Engine;
        let place = Place::new("ways");
        let root = place.inbox();
        let text: Vec<u8> = (0..200_000u32).map(|n| (n / 7) as u8).collect();
        std::fs::write(root.join("f"), &text).unwrap();
        let sent = |packed, delta| {
            let wanted = Entry { packed, delta, ..entry("9", &written(&root.join("f")).unwrap()) };
            let (_, told) = gives(Listing::of(&asks(&["~/f"]), &root), &root, Quiet::Nothing, vec![What::File(wanted), data("9", "its signature", false), data("9", "", true)]);
            let all: String = told[2..].concat();
            assert_eq!(all.matches("end_data").count(), 1);
            all.split("\x1b\\").filter_map(|p| p.split_once(";d=")).flat_map(|(_, d)| base64::engine::general_purpose::STANDARD_NO_PAD.decode(d).unwrap()).collect::<Vec<u8>>()
        };
        assert_eq!(sent(false, false), text);
        let mut whole = Vec::new();
        flate2::read::ZlibDecoder::new(&sent(true, false)[..]).read_to_end(&mut whole).unwrap();
        assert_eq!(whole, text);
        let (mut steps, mut out) = (&sent(false, true)[..], Vec::new());
        while steps[0] == 1 {
            let length = u32::from_le_bytes(steps[1..5].try_into().unwrap()) as usize;
            out.extend_from_slice(&steps[5..5 + length]);
            steps = &steps[5 + length..];
        }
        assert_eq!((out == text, steps.len(), &steps[..3]), (true, 19, &[2, 16, 0][..]));
    }

    #[test]
    fn a_path_counts_from_home_unless_it_is_whole() {
        let home = Path::new(if cfg!(windows) { "C:\\home" } else { "/home" });
        assert_eq!([meant("~/a", home), meant("a//./b", home), meant("~", home)], [Some(home.join("a")), Some(home.join("a").join("b")), Some(home.into())]);
        for path in ["~/../x", "/a/..", "a\0"] {
            assert_eq!(meant(path, home), None);
        }
        if cfg!(windows) {
            assert_eq!(meant("/C:/a/b", home), Some("C:\\a\\b".into()));
            // Windows would sign in at the server of such a path, or open a device.
            for path in ["//server/share", "/server/share", "/C:/a\\..\\b", "~/a:stream", "\\\\server\\x"] {
                assert_eq!(meant(path, home), None, "{path}");
            }
        } else {
            assert_eq!(meant("/a/b", home), Some("/a/b".into()));
        }
    }
}
