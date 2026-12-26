//! Tells when files that were read have changed.
//!
//! Only the directories that hold them are watched, and never what is below: an
//! editor may put a new file in the place of the old one, which a watch on the file
//! itself would not see.

use notify::{Config, EventKind, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod mac;

/// Links that lead to links; more are a ring.
const MOST_LINKS: usize = 16;

/// Watches for as long as it is kept.
pub struct Watch {
    watcher: RecommendedWatcher,
    /// The files, the links to them, and the directories still to come.
    awaited: Arc<Mutex<BTreeSet<PathBuf>>>,
    directories: BTreeSet<PathBuf>,
    /// Those that the library does not hear of, and what is told of them.
    #[cfg(target_os = "macos")]
    apart: std::collections::BTreeMap<PathBuf, mac::Stream>,
    #[cfg(target_os = "macos")]
    changed: Arc<Mutex<dyn Fn() + Send>>,
}

impl Watch {
    /// `changed` is called on a thread of its own, which sleeps until then. It may
    /// be called more often than something changed.
    pub fn new(changed: impl Fn() + Send + 'static) -> notify::Result<Self> {
        let awaited = Arc::<Mutex<BTreeSet<PathBuf>>>::default();
        let look = awaited.clone();
        #[cfg(target_os = "macos")]
        let shared = Arc::new(Mutex::new(changed));
        #[cfg(target_os = "macos")]
        let changed = {
            let shared = shared.clone();
            move || shared.lock().unwrap_or_else(PoisonError::into_inner)()
        };
        let handler = move |event: notify::Result<notify::Event>| {
            // Without an event something was missed, so everything is looked at.
            let ours = match event {
                Ok(event) => done(&event.kind) && event.paths.iter().any(|p| look.lock().unwrap_or_else(PoisonError::into_inner).contains(p)),
                Err(_) => true,
            };
            if ours {
                changed();
            }
        };
        let watcher = RecommendedWatcher::new(handler, Config::default().with_event_kinds(KINDS))?;
        Ok(Self {
            watcher,
            awaited,
            directories: BTreeSet::new(),
            #[cfg(target_os = "macos")]
            apart: Default::default(),
            #[cfg(target_os = "macos")]
            changed: shared,
        })
    }

    /// Watches these files and no others. Called again after each change, since a
    /// link may lead elsewhere now, or a directory may have come.
    pub fn follow<'a>(&mut self, files: impl IntoIterator<Item = &'a Path>) -> notify::Result<()> {
        let (mut awaited, mut directories) = (BTreeSet::new(), BTreeSet::new());
        for file in files {
            for link in links(file) {
                let mut awaits = link.as_path();
                // Where the directory is missing, it is awaited itself.
                while let Some(directory) = awaits.parent() {
                    awaited.insert(awaits.to_path_buf());
                    if directory.is_dir() {
                        directories.insert(directory.to_path_buf());
                        break;
                    }
                    awaits = directory;
                }
            }
        }
        *self.awaited.lock().unwrap_or_else(PoisonError::into_inner) = awaited;
        for gone in self.directories.difference(&directories) {
            #[cfg(target_os = "macos")]
            if self.apart.remove(gone).is_some() {
                continue;
            }
            // One that was deleted is watched no more anyway.
            let _ = self.watcher.unwatch(gone);
        }
        let mut result = Ok(());
        let mut watched: BTreeSet<_> = self.directories.intersection(&directories).cloned().collect();
        for new in directories.difference(&self.directories) {
            #[cfg(target_os = "macos")]
            if let Some(stream) = self.apart(new) {
                self.apart.insert(new.clone(), stream);
                watched.insert(new.clone());
                continue;
            }
            match self.watcher.watch(new, RecursiveMode::NonRecursive) {
                Ok(()) => drop(watched.insert(new.clone())),
                Err(error) => result = Err(error),
            }
        }
        self.directories = watched;
        result
    }

    /// Watches a folder that the library would not hear of.
    #[cfg(target_os = "macos")]
    fn apart(&self, directory: &Path) -> Option<mac::Stream> {
        let (awaited, changed, place) = (self.awaited.clone(), self.changed.clone(), directory.to_path_buf());
        mac::Stream::new(mac::told_as(directory)?, move |name| {
            // The lock on what is awaited is not held while others are told.
            let ours = name.is_none_or(|n| awaited.lock().unwrap_or_else(PoisonError::into_inner).contains(&place.join(n)));
            if ours {
                changed.lock().unwrap_or_else(PoisonError::into_inner)();
            }
        })
    }
}

/// What the system is asked to tell. Where it tells when a writer is done, no write before that
/// is asked for: a program may write there all day, and each would wake us.
const KINDS: EventKindMask = if cfg!(target_os = "linux") {
    EventKindMask::ACCESS_CLOSE.union(EventKindMask::CREATE).union(EventKindMask::REMOVE).union(EventKindMask::MODIFY_NAME).union(EventKindMask::MODIFY_META)
} else {
    EventKindMask::ALL
};

/// Whether a file is whole after this. Where the system tells when a writer is
/// done, what comes before that is half of it.
fn done(kind: &EventKind) -> bool {
    use notify::event::{AccessKind, AccessMode, ModifyKind};
    match kind {
        EventKind::Access(AccessKind::Close(AccessMode::Write)) => true,
        EventKind::Access(_) => false,
        EventKind::Modify(ModifyKind::Data(_)) => cfg!(not(target_os = "linux")),
        _ => true,
    }
}

/// A file, and what it leads to if it is a link.
fn links(file: &Path) -> Vec<PathBuf> {
    let mut all = vec![file.to_path_buf()];
    while all.len() < MOST_LINKS
        && let Some(last) = all.last()
        && let Ok(target) = std::fs::read_link(last)
    {
        let next = last.parent().map_or(target.clone(), |d| d.join(&target));
        all.push(next);
    }
    // The directory may be a link too, and its files go by their real place.
    let real = std::fs::canonicalize(file).ok();
    all.extend(real);
    all
}
