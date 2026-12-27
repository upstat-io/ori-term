//! The installer: `ori-setup [--quiet] [--replace] [--remove [--settings]]`, and with
//! `--update` what brings an installed copy up to date, and with `--back` to the version before.
//! On Linux `--default` makes the app the terminal of the desktop, and `--no-default` undoes it.
//!
//! It is for one person and needs no rights beyond theirs. The app lies packed behind it in
//! the same file. Installed, it stays beside the app without that, to take it away again.
//! Without `--quiet` it asks first: in the terminal on Linux, in a window on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

// Each of the two that share it reads what the other writes.
#[allow(dead_code)]
mod folder;
mod keys;
#[cfg(target_os = "linux")]
mod desktops;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(any(target_os = "linux", windows))]
mod pack;
mod place;
mod update;
#[cfg(windows)]
mod windows;
mod words;

use std::process::ExitCode;

type Result<T> = std::result::Result<T, String>;

#[derive(Default, Debug, PartialEq)]
struct Asked {
    quiet: bool,
    remove: bool,
    settings: bool,
    #[cfg(not(windows))]
    replace: bool,
    /// Without the entry in the file manager's menu, and without the folder in PATH.
    #[cfg(windows)]
    no_menu: bool,
    #[cfg(windows)]
    no_path: bool,
    /// The file that the app is packed in, if it is not this program.
    from: Option<std::path::PathBuf>,
}

enum Wanted {
    Work(Asked),
    Say(String),
    /// Whether by itself, without the person having asked just now.
    Update(bool),
    Back,
    /// Whether to be the terminal that the desktop opens, or to bring back the one before.
    #[cfg(target_os = "linux")]
    Default(bool),
}

fn read(words: impl Iterator<Item = std::ffi::OsString>) -> Result<Wanted> {
    let (mut asked, mut words) = (Asked::default(), words);
    // Those that are said by themselves.
    let mut alone: Vec<(&str, Wanted)> = Vec::new();
    while let Some(word) = words.next() {
        match word.to_str() {
            Some("--quiet") => asked.quiet = true,
            Some("--remove") => asked.remove = true,
            Some("--settings") => asked.settings = true,
            #[cfg(not(windows))]
            Some("--replace") => asked.replace = true,
            #[cfg(windows)]
            Some("--no-menu") => asked.no_menu = true,
            #[cfg(windows)]
            Some("--no-path") => asked.no_path = true,
            Some("--from") => asked.from = words.next().map(Into::into),
            Some("--update") => alone.push(("--update", Wanted::Update(false))),
            Some("--back") => alone.push(("--back", Wanted::Back)),
            #[cfg(target_os = "linux")]
            Some("--default") => alone.push(("--default", Wanted::Default(true))),
            #[cfg(target_os = "linux")]
            Some("--no-default") => alone.push(("--no-default", Wanted::Default(false))),
            Some("--version") => return Ok(Wanted::Say(env!("CARGO_PKG_VERSION").into())),
            Some("--help") => return Ok(Wanted::Say(words::usage())),
            _ => return Err(words::unknown(&word.to_string_lossy())),
        }
    }
    if asked.settings && !asked.remove {
        return Err(words::unknown("--settings"));
    }
    let Some((word, wanted)) = alone.pop() else { return Ok(Wanted::Work(asked)) };
    if !alone.is_empty() || asked != (Asked { quiet: asked.quiet, ..Asked::default() }) {
        return Err(words::alone(word));
    }
    Ok(if let Wanted::Update(_) = wanted { Wanted::Update(asked.quiet) } else { wanted })
}

fn main() -> ExitCode {
    #[cfg(windows)]
    windows::start();
    let done = read(std::env::args_os().skip(1)).and_then(|wanted| match wanted {
        Wanted::Say(what) => {
            println!("{what}");
            Ok(())
        }
        #[cfg(target_os = "linux")]
        Wanted::Update(itself) => linux::update(itself),
        #[cfg(target_os = "linux")]
        Wanted::Back => linux::back(),
        #[cfg(target_os = "linux")]
        Wanted::Default(yes) => linux::default(yes),
        #[cfg(windows)]
        Wanted::Update(itself) => windows::update(itself),
        #[cfg(windows)]
        Wanted::Back => windows::back(),
        #[cfg(target_os = "macos")]
        Wanted::Update(itself) => mac::update(itself),
        #[cfg(target_os = "macos")]
        Wanted::Back => mac::back(),
        #[cfg(target_os = "linux")]
        Wanted::Work(asked) => linux::run(&asked),
        #[cfg(windows)]
        Wanted::Work(asked) => windows::run(&asked),
        #[cfg(target_os = "macos")]
        Wanted::Work(asked) => Err(words::by_hand(asked.remove).into()),
    });
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

/// A folder for one test, gone with it. Two runs at once each have their own.
#[cfg(test)]
struct Trial(std::path::PathBuf);

#[cfg(test)]
impl Trial {
    fn new(name: &str) -> Self {
        let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder");
        Self(folder)
    }
}

#[cfg(test)]
impl std::ops::Deref for Trial {
    type Target = std::path::Path;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[cfg(test)]
impl Drop for Trial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_it_does_not_know_changes_nothing() {
        let of = |line: &str| read(line.split_whitespace().map(Into::into));
        assert!(matches!(of("--quiet --remove"), Ok(Wanted::Work(Asked { quiet: true, remove: true, .. }))));
        assert!(of("--quite").is_err());
        assert!(of("--settings").is_err(), "settings are deleted only with the program");
        assert!(matches!((of("--update"), of("--quiet --update"), of("--back")), (Ok(Wanted::Update(false)), Ok(Wanted::Update(true)), Ok(Wanted::Back))));
        assert!(of("--update --remove").is_err() && of("--back --update").is_err());
        #[cfg(target_os = "linux")]
        {
            assert!(matches!((of("--default"), of("--no-default")), (Ok(Wanted::Default(true)), Ok(Wanted::Default(false)))));
            assert!(of("--default --no-default").is_err() && of("--default --remove").is_err());
        }
    }
}
