//! Files put where they belong, whole or not at all, and a list of them for taking them away.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(target_os = "linux")]
use crate::pack::Pack;
use crate::{Result, words};

/// A new file. One that runs may be run by all, as any program.
pub fn create(path: &Path, runs: bool) -> io::Result<File> {
    let mut how = OpenOptions::new();
    how.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut how, if runs { 0o755 } else { 0o644 });
    let _ = runs;
    how.open(path)
}

/// Writes beside it and then takes its place, so nobody ever reads half of it.
pub fn write(path: &Path, data: &[u8], runs: bool) -> io::Result<()> {
    let part = beside(path);
    let written = create(&part, runs).and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all()));
    written.and_then(|()| fs::rename(&part, path)).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

pub fn beside(path: &Path) -> PathBuf {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(".{name}.{}", std::process::id()))
}

/// This program without what is packed behind it, for removing the app later.
#[cfg(target_os = "linux")]
pub fn keep_setup(own: &Path, to: &Path) -> io::Result<()> {
    let program = fs::read(own)?;
    let end = Pack::open(own).ok().flatten().map_or(program.len(), |p| p.program());
    let mut file = create(to, true)?;
    file.write_all(&program[..end])?;
    file.sync_all()
}

/// Runs the new program once. Libraries that are missing or too old show here, while the
/// old version still is the one in use.
pub fn starts(app: &Path, version: &str) -> Result<()> {
    if says(app)? == version { Ok(()) } else { Err(words::does_not_start("--version")) }
}

/// The version that a program says it is, which it can only if it starts.
pub fn says(app: &Path) -> Result<String> {
    let answer = Command::new(app).arg("--version").output().map_err(|e| words::does_not_start(&e.to_string()))?;
    let text = String::from_utf8_lossy(&answer.stdout);
    if let (true, Some(version)) = (answer.status.success(), text.split_whitespace().find(|w| crate::update::version(w).is_some())) {
        return Ok(version.into());
    }
    let said = String::from_utf8_lossy(&answer.stderr);
    Err(words::does_not_start(said.lines().next().unwrap_or(&answer.status.to_string())))
}

/// What was put outside of our own folder: files, and folders that were not there before.
#[cfg(target_os = "linux")]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Installed {
    pub files: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
}

#[cfg(target_os = "linux")]
impl Installed {
    /// A line for each, with a word before it. Paths are kept as they are, so one with a line
    /// break, which nobody has, would only be left behind.
    pub fn read(path: &Path) -> Self {
        let text = fs::read_to_string(path).unwrap_or_default();
        let of = |word: &str| text.lines().filter_map(|l| l.strip_prefix(word)).map(PathBuf::from).filter(|p| p.is_absolute()).collect();
        Self { files: of("file "), folders: of("folder ") }
    }

    pub fn write(&self, path: &Path) -> io::Result<()> {
        let lines = |word: &str, all: &[PathBuf]| all.iter().map(|p| format!("{word} {}\n", p.display())).collect::<String>();
        write(path, (lines("file", &self.files) + &lines("folder", &self.folders)).as_bytes(), false)
    }

    /// Notes a folder that is about to be made, with those above it that are missing too.
    pub fn folder(&mut self, path: &Path) {
        for missing in path.ancestors().take_while(|p| !p.exists()) {
            if !self.folders.iter().any(|f| f == missing) {
                self.folders.push(missing.to_path_buf());
            }
        }
    }

    pub fn file(&mut self, path: &Path) {
        if !self.files.iter().any(|p| p == path) {
            self.files.push(path.to_path_buf());
        }
    }

    /// Takes all of it away. Folders go only if they are empty by then.
    pub fn remove(&self) -> Vec<String> {
        let gone = |r: io::Result<()>| r.or_else(|e| if e.kind() == io::ErrorKind::NotFound { Ok(()) } else { Err(e) });
        let mut left = Vec::new();
        for file in &self.files {
            if let Err(e) = gone(fs::remove_file(file)) {
                left.push(format!("{}: {e}", file.display()));
            }
        }
        let mut folders = self.folders.clone();
        folders.sort_by_key(|f| std::cmp::Reverse(f.components().count()));
        for folder in folders {
            let _ = fs::remove_dir(folder);
        }
        left
    }
}

/// Several files exchanged for new ones where they lie. A program that runs can be renamed on
/// Windows but not written over, so the old ones move into a folder. While that has a note of
/// what was there before, the exchange is not finished, and `undo` takes it back.
#[cfg(any(windows, test))]
pub mod exchange {
    use super::*;

    pub const NEW: &str = ".new-";
    const OLD: &str = ".old-";
    const NOTE: &str = "undo";
    /// Ends the name of a new file that was taken back.
    const TAKEN_BACK: &str = ".new";

    /// The folders with older files, by their number.
    fn olds(root: &Path) -> Vec<(u32, PathBuf)> {
        let number = |e: fs::DirEntry| Some((e.file_name().to_str()?.strip_prefix(OLD)?.parse().ok()?, e.path()));
        let mut found: Vec<_> = fs::read_dir(root).into_iter().flatten().flatten().filter_map(number).collect();
        found.sort();
        found
    }

    /// Puts the files of a folder into the root. Call `keep` when all else is done too.
    pub fn swap(root: &Path, new: &Path, names: &[&str]) -> io::Result<()> {
        let old = root.join(format!("{OLD}{}", olds(root).last().map_or(1, |(n, _)| n + 1)));
        fs::create_dir(&old)?;
        let there: String = names.iter().filter(|n| root.join(n).exists()).map(|n| format!("{n}\n")).collect();
        super::write(&old.join(NOTE), there.as_bytes(), false)?;
        for name in names {
            if root.join(name).exists() {
                fs::rename(root.join(name), old.join(name))?;
            }
            fs::rename(new.join(name), root.join(name))?;
        }
        Ok(())
    }

    /// From here on the new files are the ones that count.
    pub fn keep(root: &Path) -> io::Result<()> {
        olds(root).iter().map(|(_, f)| f.join(NOTE)).filter(|n| n.exists()).try_for_each(fs::remove_file)
    }

    /// Takes back what was begun and not kept.
    pub fn undo(root: &Path, names: &[&str]) -> io::Result<()> {
        for (_, old) in olds(root).into_iter().rev() {
            let Ok(there) = fs::read_to_string(old.join(NOTE)) else { continue };
            for name in names {
                let (now, before) = (root.join(name), old.join(name));
                let was = there.lines().any(|l| l == *name);
                // One that was there and has not moved yet is still the old one.
                if (before.exists() || !was) && now.exists() {
                    fs::rename(&now, old.join(format!("{name}{TAKEN_BACK}")))?;
                }
                if before.exists() {
                    fs::rename(&before, &now)?;
                }
            }
            fs::remove_file(old.join(NOTE))?;
        }
        Ok(())
    }

    /// The version before, if all of its files are there.
    pub fn last(root: &Path, names: &[&str]) -> Option<PathBuf> {
        olds(root).into_iter().rev().map(|(_, f)| f).find(|f| names.iter().all(|n| f.join(n).is_file()))
    }

    /// Deletes what nobody needs: all but the last older files, if those are to stay. What
    /// still runs cannot be deleted, and is next time.
    pub fn clear(root: &Path, last: bool) {
        let mut gone: Vec<PathBuf> = olds(root).into_iter().map(|(_, f)| f).filter(|f| !f.join(NOTE).exists()).collect();
        if last {
            // What was taken back left only new files in its folder, and is no version before.
            let old = |f: &PathBuf| fs::read_dir(f).into_iter().flatten().flatten().any(|e| !e.file_name().to_string_lossy().ends_with(TAKEN_BACK));
            if let Some(at) = gone.iter().rposition(old) {
                gone.remove(at);
            }
        }
        let new = |e: &fs::DirEntry| e.file_name().to_string_lossy().starts_with(NEW);
        gone.extend(fs::read_dir(root).into_iter().flatten().flatten().filter(new).map(|e| e.path()));
        for folder in gone {
            for file in fs::read_dir(&folder).into_iter().flatten().flatten() {
                let _ = fs::remove_file(file.path()).or_else(|_| fs::remove_dir_all(file.path()));
            }
            let _ = fs::remove_dir(folder);
        }
    }

    /// Every program with this name that is there: the one in use, the one before it and those
    /// that still run.
    pub fn all(root: &Path, name: &str) -> Vec<PathBuf> {
        olds(root).into_iter().map(|(_, f)| f).chain([root.to_path_buf()]).map(|f| f.join(name)).filter(|f| f.is_file()).collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const NAMES: [&str; 2] = ["app", "setup"];

        fn root(name: &str) -> crate::Trial {
            crate::Trial::new(&format!("exchange-{name}"))
        }

        #[test]
        fn a_program_is_found_in_use_and_among_the_older_ones() {
            let root = root("all");
            assert!(all(&root, "app").is_empty());
            for version in ["1", "2"] {
                let new = unpack(&root, version);
                swap(&root, &new, &NAMES).unwrap();
                keep(&root).unwrap();
            }
            let found: Vec<_> = all(&root, "app").into_iter().map(|f| fs::read_to_string(f).unwrap()).collect();
            assert_eq!(found, ["1", "2"]);
        }

        fn unpack(root: &Path, what: &str) -> PathBuf {
            let new = root.join(format!("{NEW}{what}"));
            fs::create_dir(&new).unwrap();
            for name in NAMES {
                fs::write(new.join(name), what).unwrap();
            }
            new
        }

        fn now(root: &Path) -> [Option<String>; 2] {
            NAMES.map(|n| fs::read_to_string(root.join(n)).ok())
        }

        fn both(what: &str) -> [Option<String>; 2] {
            [Some(what.into()), Some(what.into())]
        }

        #[test]
        fn an_exchange_that_breaks_off_anywhere_is_taken_back() {
            for lacks in NAMES {
                let root = root(lacks);
                swap(&root, &unpack(&root, "one"), &NAMES).unwrap();
                keep(&root).unwrap();
                let new = unpack(&root, "two");
                fs::remove_file(new.join(lacks)).unwrap();
                assert!(swap(&root, &new, &NAMES).is_err());
                assert_ne!(now(&root), both("one"), "it stopped in the middle");
                undo(&root, &NAMES).unwrap();
                assert_eq!(now(&root), both("one"));
                undo(&root, &NAMES).unwrap();
                assert_eq!(now(&root), both("one"), "a second time changes nothing");
            }
        }

        #[test]
        fn a_first_one_that_is_taken_back_leaves_no_file() {
            let root = root("first");
            swap(&root, &unpack(&root, "one"), &NAMES).unwrap();
            undo(&root, &NAMES).unwrap();
            clear(&root, false);
            assert_eq!(fs::read_dir(&*root).unwrap().count(), 0);
        }

        #[test]
        fn only_the_last_older_files_stay() {
            let root = root("last");
            for what in ["one", "two", "three"] {
                swap(&root, &unpack(&root, what), &NAMES).unwrap();
                keep(&root).unwrap();
                clear(&root, true);
            }
            assert_eq!(now(&root), both("three"));
            assert_eq!(olds(&root).len(), 1);
            assert_eq!(fs::read_to_string(last(&root, &NAMES).unwrap().join("app")).unwrap(), "two");
            // One that fails does not take the place of the version before.
            let new = unpack(&root, "four");
            fs::remove_file(new.join("setup")).unwrap();
            assert!(swap(&root, &new, &NAMES).is_err());
            undo(&root, &NAMES).unwrap();
            clear(&root, true);
            assert_eq!((now(&root), olds(&root).len()), (both("three"), 1));
            assert_eq!(fs::read_to_string(last(&root, &NAMES).unwrap().join("app")).unwrap(), "two");
        }
    }
}

/// The consoles that versions of the app bring for Windows. Each lies in a folder with the name of
/// its own version, below one that all share, so none is ever written over while it runs.
#[cfg(any(windows, test))]
pub mod consoles {
    use super::*;

    const ALL: &str = "console";
    /// Begins the name of one that is being deleted.
    const GONE: &str = ".gone-";

    fn folders(root: &Path) -> Vec<(String, PathBuf)> {
        let one = |e: fs::DirEntry| Some((e.file_name().into_string().ok()?, e.path()));
        fs::read_dir(root.join(ALL)).into_iter().flatten().flatten().filter_map(one).collect()
    }

    /// Whether a folder has every file of another, byte for byte.
    fn has_all(there: &Path, of: &Path) -> io::Result<bool> {
        for file in fs::read_dir(of)? {
            let file = file?;
            if fs::read(there.join(file.file_name())).ok() != Some(fs::read(file.path())?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether it went. The system moves no folder that holds a program or library in use, so one
    /// of those stays whole.
    fn delete(name: &str, folder: &Path) -> bool {
        if name.starts_with(GONE) {
            return fs::remove_dir_all(folder).is_ok();
        }
        let aside = folder.with_file_name(format!("{GONE}{name}"));
        let _ = fs::remove_dir_all(&aside);
        fs::rename(folder, &aside).map(|()| drop(fs::remove_dir_all(&aside))).is_ok()
    }

    /// Moves what a new version brings from its folder to where it is looked for.
    pub fn put(root: &Path, new: &Path) -> io::Result<()> {
        for (name, from) in folders(new) {
            let to = root.join(ALL).join(&name);
            if to.exists() && (has_all(&to, &from)? || !delete(&name, &to)) {
                continue;
            }
            fs::create_dir_all(root.join(ALL))?;
            fs::rename(from, to)?;
        }
        match fs::remove_dir_all(new.join(ALL)) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }

    /// Deletes those that none of the programs looks for. Each has the name of its own in it. What
    /// is in use stays until next time.
    pub fn clear(root: &Path, programs: &[PathBuf]) {
        let found = folders(root);
        if found.is_empty() {
            return;
        }
        let mut needed = vec![false; found.len()];
        for program in programs {
            // One that cannot be read may need any.
            let whole = fs::read(program);
            for ((name, _), needed) in found.iter().zip(&mut needed) {
                *needed |= whole.as_ref().map_or(true, |w| memmem(w, name.as_bytes()));
            }
        }
        for ((name, folder), _) in found.iter().zip(needed).filter(|((name, _), needed)| !needed || name.starts_with(GONE)) {
            delete(name, folder);
        }
        let _ = fs::remove_dir(root.join(ALL));
    }

    fn memmem(whole: &[u8], part: &[u8]) -> bool {
        whole.windows(part.len()).any(|w| w == part)
    }

    pub fn are_left(root: &Path) -> bool {
        root.join(ALL).exists()
    }

    /// Bytes that all of them take.
    pub fn size(root: &Path) -> u64 {
        let files = |(_, folder): (String, PathBuf)| fs::read_dir(folder).into_iter().flatten().flatten();
        folders(root).into_iter().flat_map(files).filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn made(root: &Path, version: &str, says: &str) {
            let folder = root.join(ALL).join(version);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join("library"), says).unwrap();
        }

        fn names(root: &Path) -> Vec<String> {
            let mut names: Vec<_> = folders(root).into_iter().map(|(n, _)| n).collect();
            names.sort();
            names
        }

        #[test]
        fn one_that_is_there_stays_as_it_is_and_a_broken_one_is_mended() {
            let root = crate::Trial::new("consoles-put");
            for (there, brought) in [(None, "whole"), (Some("whole"), "whole"), (Some("cut"), "whole")] {
                let new = root.join(".new-1");
                fs::create_dir_all(&new).unwrap();
                if let Some(says) = there {
                    made(&root, "1.2", says);
                }
                made(&new, "1.2", brought);
                put(&root, &new).unwrap();
                assert_eq!(fs::read_to_string(root.join(ALL).join("1.2/library")).unwrap(), "whole");
                assert!(!new.join(ALL).exists());
            }
            put(&root, &root.join("one-that-brings-none")).unwrap();
            assert_eq!((names(&root), size(&root)), (vec!["1.2".into()], 5));
        }

        /// Windows moves no folder in which a file is open, and one of a running program is.
        #[cfg(windows)]
        #[test]
        fn one_in_use_stays_whole_until_next_time() {
            let root = crate::Trial::new("consoles-in-use");
            made(&root, "1.1", "whole");
            fs::write(root.join(ALL).join("1.1/words"), "too").unwrap();
            let used = fs::File::open(root.join(ALL).join("1.1/library")).unwrap();
            clear(&root, &[]);
            assert_eq!((names(&root), size(&root)), (vec!["1.1".into()], 8));
            drop(used);
            clear(&root, &[]);
            assert!(!are_left(&root));
        }

        #[test]
        fn only_those_go_that_no_program_looks_for() {
            let root = crate::Trial::new("consoles-clear");
            for version in ["1.1", "1.2", "1.3", ".gone-1.0"] {
                made(&root, version, "whole");
            }
            let program = |name: &str, says: &str| {
                fs::write(root.join(name), says).unwrap();
                root.join(name)
            };
            let programs = [program("app", "looks for 1.3 here"), program("before", "1.2"), program("oldest", "none")];
            clear(&root, &programs);
            assert_eq!(names(&root), ["1.2", "1.3"]);
            clear(&root, &[root.join("cannot be read")]);
            assert_eq!(names(&root), ["1.2", "1.3"]);
            clear(&root, &[]);
            assert!(!are_left(&root));
        }
    }
}
