//! On Linux. Each version has a folder of its own in `~/.local/lib/ori-term`, and the link
//! `current` there leads to the one in use. So a version is put in place by exchanging one
//! link, which the system does whole or not at all, and a program that runs keeps its files.

use crate::desktops::{self, Choice};
use crate::folder::BESIDE;
use crate::pack::Pack;
use crate::place::{self, Installed};
use crate::{Asked, Result, words};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};

const APP: &str = "ori-term";
const SETUP: &str = "ori-setup";
const CURRENT: &str = "current";
/// The link to the version that was in use before.
const BEFORE: &str = "before";
/// What an installation that broke off leaves.
const UNFINISHED: &str = ".new-";

struct Places {
    /// The versions, the link and the list.
    lib: PathBuf,
    /// The command, a link.
    command: PathBuf,
    share: PathBuf,
    /// Where desktops keep what the person chose.
    config: PathBuf,
    /// What the app wrote for the person.
    own: Vec<PathBuf>,
}

impl Places {
    fn new() -> Result<Self> {
        let set = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let home = set("HOME").filter(|h| h.is_dir()).ok_or(words::NO_HOME)?;
        // With `sudo`, HOME often stays that of the person, and root's files would lie in it.
        let of = |path: &Path| fs::metadata(path).map(|m| m.uid()).map_err(|e| format!("{}: {e}", path.display()));
        if of(&home)? != of(Path::new("/proc/self"))? {
            return Err(words::NOT_YOURS.into());
        }
        let folder = |name: &str, usual: &str| set(name).unwrap_or_else(|| home.join(usual));
        Ok(Self {
            lib: home.join(".local/lib").join(APP),
            command: home.join(".local/bin").join(APP),
            share: folder("XDG_DATA_HOME", ".local/share"),
            config: folder("XDG_CONFIG_HOME", ".config"),
            own: vec![folder("XDG_CONFIG_HOME", ".config").join(APP), folder("XDG_STATE_HOME", ".local/state").join(APP)],
        })
    }

    fn list(&self) -> PathBuf {
        self.lib.join("installed")
    }

    /// Where programs may add to the menus of the desktop.
    fn menus(&self) -> PathBuf {
        self.config.join("menus/applications-merged")
    }

    /// The folder of the version in use.
    fn current(&self) -> Option<PathBuf> {
        self.led(CURRENT)
    }

    fn led(&self, link: &str) -> Option<PathBuf> {
        let name = fs::read_link(self.lib.join(link)).ok()?;
        Some(self.lib.join(name.file_name()?)).filter(|f| f.is_dir())
    }

    fn choice(&self) -> Choice {
        Choice::new(&self.lib, &self.config, &self.command, &std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default())
    }

    /// Lets nobody else work here until it is dropped.
    fn lock(&self) -> Result<File> {
        let file = File::options().create(true).append(true).open(self.lib.join(".lock")).map_err(|e| told(&self.lib, e))?;
        file.try_lock().map_err(|_| words::BUSY)?;
        Ok(file)
    }
}

fn told(path: &Path, why: impl std::fmt::Display) -> String {
    format!("{}: {why}", path.display())
}

pub fn run(asked: &Asked) -> Result<()> {
    let places = Places::new()?;
    if asked.remove { remove(&places, asked) } else { install(&places, asked) }
}

/// Only the copy that was installed updates itself. One that something else put there is for
/// that to update.
fn ours() -> Result<Places> {
    let places = Places::new()?;
    let (lib, own) = (places.lib.canonicalize(), std::env::current_exe());
    if lib.is_ok_and(|lib| own.is_ok_and(|own| own.starts_with(lib))) { Ok(places) } else { Err(words::NOT_INSTALLED.into()) }
}

/// Exchanges the version in use for the one before it, which stays to come back to.
pub fn back() -> Result<()> {
    let places = ours()?;
    let folder = places.lib.join(BESIDE);
    let (_update, _lock) = (crate::update::hold(&folder)?, places.lock()?);
    let now = places.current();
    let before = places.led(BEFORE).filter(|b| Some(b) != now.as_ref()).ok_or(words::NO_BEFORE)?;
    let to = place::says(&before.join(APP))?;
    // That version would not put it back when it is removed, and leave a desktop with none.
    if !before.join("share").join(desktops::HELPER).exists() && places.choice().give_back()? {
        println!("{}", words::DEFAULT_BACK);
    }
    change(&places, &before, &Installed::read(&places.list()))?;
    crate::update::went_back(&folder, &to)
}

pub fn update(itself: bool) -> Result<()> {
    let places = ours()?;
    crate::update::run(&places.lib.join(BESIDE), itself, |package, _| crate::update::start(std::process::Command::new("sh").arg(package).arg("--quiet")))
}

/// Makes the app the terminal that the desktop opens, or brings back the one before.
pub fn default(yes: bool) -> Result<()> {
    let places = ours()?;
    let _lock = places.lock()?;
    if yes {
        return take(&places);
    }
    let was = places.choice().give_back()?;
    println!("{}", if stand_aside(&places)? || was { words::DEFAULT_BACK } else { words::DEFAULT_NOT_OURS });
    Ok(())
}

/// Folders that are made for the choice go with the app, if nothing else is in them by then.
fn note_folders(places: &Places, choice: &Choice) -> Result<()> {
    let mut installed = Installed::read(&places.list());
    for file in choice.files() {
        installed.folder(file.parent().unwrap_or(&places.config));
    }
    installed.write(&places.list()).map_err(|e| told(&places.list(), e))
}

/// Keeps the desktop from taking the app for its terminal only because it is there.
fn stand_aside(places: &Places) -> Result<bool> {
    let choice = places.choice();
    note_folders(places, &choice)?;
    choice.stand_aside()
}

fn take(places: &Places) -> Result<()> {
    let choice = places.choice();
    if !choice.can() {
        return Err(words::NO_DESKTOP.into());
    }
    note_folders(places, &choice)?;
    choice.take()?;
    println!("{}", words::default_set(&places.lib.join(CURRENT).join(SETUP).display().to_string()));
    Ok(())
}

/// Asks where the person is, even if this was started by a script that reads a file.
fn agrees(question: &str) -> Result<bool> {
    Ok(matches!(asks(question, "[y/N]")?.as_str(), "y" | "Y" | "yes"))
}

fn asks(question: &str, answers: &str) -> Result<String> {
    let terminal = File::options().read(true).write(true).open("/dev/tty").map_err(|_| words::NOBODY_TO_ASK)?;
    write!(&terminal, "{question} {answers} ").map_err(|e| e.to_string())?;
    let mut said = String::new();
    BufReader::new(&terminal).read_line(&mut said).map_err(|e| e.to_string())?;
    Ok(said.trim().into())
}

/// The version in the name of its folder, `0.9.0-1a2b3c4d`.
fn version(folder: &Path) -> Option<&str> {
    folder.file_name()?.to_str()?.split('-').next()
}

fn install(places: &Places, asked: &Asked) -> Result<()> {
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut pack = Pack::open(asked.from.as_ref().unwrap_or(&own))?.ok_or(words::NOTHING_PACKED)?;
    let before = places.current();
    println!("{}\n\n{}\n", words::heading(), words::title(before.as_deref().and_then(version)));
    println!("{}", words::program(&places.lib.display().to_string()));
    println!("{}", words::command(&places.command.display().to_string()));
    println!("{}\n", words::menu(&places.share.display().to_string()));
    if !asked.quiet && !agrees(words::GO_ON)? {
        println!("{}", words::STOPPED);
        return Ok(());
    }
    let would = |text: &str, question: &str| {
        println!("\n{text}");
        asks(question, "[Y/n]").map(|said| !matches!(said.as_str(), "n" | "N" | "no"))
    };
    let default = !asked.quiet && before.is_none() && places.choice().can() && would(words::DEFAULT_TEXT, words::DEFAULT)?;
    let folder = places.lib.join(BESIDE);
    let updates = if !asked.quiet && crate::update::is_open(&folder) { Some(would(words::UPDATES_TEXT, words::UPDATES)?) } else { None };
    let mut installed = Installed::read(&places.list());
    installed.folder(&places.lib);
    fs::create_dir_all(&places.lib).map_err(|e| told(&places.lib, e))?;
    let done = places.lock().and_then(|lock| {
        clear(places, &[]);
        let done = put(places, &mut pack, &own, installed.clone(), asked.replace);
        // Those that ran out of use, and what a failure left.
        let current = places.current();
        clear(places, &[current.as_deref(), before.as_deref().filter(|_| done.is_ok())].into_iter().flatten().collect::<Vec<_>>());
        drop(lock);
        done
    });
    if done.is_err() && before.is_none() && done != Err(words::BUSY.into()) {
        let noted = Installed::read(&places.list());
        noted.remove();
        let _ = fs::remove_dir_all(&places.lib);
        Installed { files: Vec::new(), folders: [noted.folders, installed.folders].concat() }.remove();
    }
    done?;
    if let Some(yes) = updates {
        crate::update::answer(&folder, yes)?;
    }
    println!("{}", words::done(APP));
    if !asked.quiet && before.is_some() && has_window(&places.lib) {
        println!("\n{}", words::OPEN_WINDOW);
    }
    // An update changes nothing about what the desktop opens.
    if before.is_none() {
        let done = places.lock().and_then(|_lock| {
            stand_aside(places)?;
            if default { take(places) } else { Ok(()) }
        });
        // The app is there all the same.
        if let Err(why) = done {
            println!("\n{}", words::default_failed(&why));
        }
    }
    if !finds_fonts(Path::new("/")) {
        println!("\n{}", words::NO_FONTS);
    }
    let folder = places.command.parent().unwrap_or(&places.lib);
    if !std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|p| p == folder)) {
        println!("\n{}", words::not_on_path(&folder.display().to_string()));
    }
    Ok(())
}

/// Whether the library is there by which the app finds the fonts of the system. Without it the
/// app has its own font and no other. It is where the loader looks if nothing says otherwise.
fn finds_fonts(root: &Path) -> bool {
    let kind = format!("{}-linux-gnu", std::env::consts::ARCH);
    let folders = ["lib64", "lib"].into_iter().flat_map(|l| [root.join(l), root.join("usr").join(l), root.join(l).join(&kind), root.join("usr").join(l).join(&kind)]);
    folders.into_iter().any(|f| f.join("libfontconfig.so.1").exists())
}

/// Until the link is exchanged nothing of this counts, and after that all of it does.
fn put(places: &Places, pack: &mut Pack, own: &Path, old: Installed, replace: bool) -> Result<()> {
    let new = places.lib.join(format!("{UNFINISHED}{}", std::process::id()));
    fs::create_dir(&new).map_err(|e| told(&new, e))?;
    pack.unpack(&new)?;
    place::keep_setup(own, &new.join(SETUP)).map_err(|e| told(own, e))?;
    place::starts(&new.join(APP), env!("CARGO_PKG_VERSION"))?;
    let helper = new.join("share").join(desktops::HELPER);
    fs::create_dir_all(helper.parent().unwrap_or(&new)).and_then(|()| fs::write(&helper, desktops::helper(&places.command))).map_err(|e| told(&helper, e))?;

    let shared = shared(&new);
    let taken = shared.iter().map(|n| places.share.join(n)).chain([places.command.clone()]).find(|to| to.symlink_metadata().is_ok() && !old.files.contains(to));
    if let Some(taken) = taken.filter(|_| !replace) {
        return Err(words::foreign(&taken.display().to_string()));
    }
    let base = places.lib.join(format!("{}-{}", env!("CARGO_PKG_VERSION"), pack.sum));
    // The same version again gets another folder, as the one that is there may be running.
    let folder = (1..).map(|n| if n == 1 { base.clone() } else { PathBuf::from(format!("{}-{n}", base.display())) }).find(|f| !f.exists()).ok_or(words::BUSY)?;
    fs::rename(&new, &folder).map_err(|e| told(&folder, e))?;
    change(places, &folder, &old)
}

/// The files of a version for the desktop, by their paths in its folder `share`.
fn shared(folder: &Path) -> Vec<PathBuf> {
    let share = folder.join("share");
    let (mut found, mut open) = (Vec::new(), vec![share.clone()]);
    while let Some(folder) = open.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                open.push(entry.path());
            } else if let Ok(name) = entry.path().strip_prefix(&share) {
                found.push(name.into());
            }
        }
    }
    found
}

/// Makes a version that lies there the one in use, or leaves the one that is.
fn change(places: &Places, folder: &Path, old: &Installed) -> Result<()> {
    let shared = shared(folder);
    // The list comes first: whatever breaks off after it can still be removed.
    let mut installed = Installed { files: Vec::new(), folders: old.folders.clone() };
    for to in shared.iter().map(|n| places.share.join(n)).chain([places.command.clone()]) {
        installed.file(&to);
        installed.folder(to.parent().unwrap_or(&places.share));
    }
    let unseen = !places.share.join("applications").is_dir();
    if unseen {
        installed.folder(&places.menus());
    }
    let both = Installed { files: old.files.iter().filter(|f| !installed.files.contains(f)).chain(&installed.files).cloned().collect(), folders: installed.folders.clone() };
    both.write(&places.list()).map_err(|e| told(&places.list(), e))?;

    let before = places.current();
    let to = |folder: &Path| lead(Path::new(folder.file_name().unwrap_or_default()), &places.lib.join(CURRENT)).map_err(|e| told(&places.lib, e));
    to(folder)?;
    if let Err(why) = show(places, folder, &shared) {
        if let Some(before) = before {
            to(&before)?;
        }
        return Err(why);
    }
    if let Some(before) = before.as_deref().and_then(Path::file_name) {
        lead(Path::new(before), &places.lib.join(BEFORE)).map_err(|e| told(&places.lib, e))?;
    }
    if unseen {
        // Without that the entry shows after the next login.
        let _ = read_menus_anew(&places.menus());
    }
    // Desktops read icons anew only when the folder of the theme is newer than what they kept.
    if let Ok(theme) = File::open(places.share.join("icons/hicolor")) {
        let _ = theme.set_modified(std::time::SystemTime::now());
    }
    let gone = Installed { files: old.files.iter().filter(|f| !installed.files.contains(f)).cloned().collect(), folders: Vec::new() };
    gone.remove();
    installed.write(&places.list()).map_err(|e| told(&places.list(), e))
}

/// Puts the command and the files for the desktop where those look for them.
fn show(places: &Places, folder: &Path, shared: &[PathBuf]) -> Result<()> {
    let into = |to: &Path| to.parent().map_or(Ok(()), fs::create_dir_all).map_err(|e| told(to, e));
    into(&places.command)?;
    lead(&places.lib.join(CURRENT).join(APP), &places.command).map_err(|e| told(&places.command, e))?;
    for name in shared {
        let to = &places.share.join(name);
        into(to)?;
        let mut data = fs::read(folder.join("share").join(name)).map_err(|e| told(to, e))?;
        if to.extension().is_some_and(|e| e == "desktop") {
            data = starting(&String::from_utf8_lossy(&data), &places.command).into_bytes();
        }
        place::write(to, &data, false).map_err(|e| told(to, e))?;
    }
    Ok(())
}

/// Cinnamon and MATE pass over a folder of entries that was not there at login, until something
/// changes about their menus. So a menu without anything in it comes and goes. The folder has to
/// stay, as they look for a new one only every few seconds.
fn read_menus_anew(menus: &Path) -> std::io::Result<()> {
    fs::create_dir_all(menus)?;
    let file = menus.join(format!("{APP}.menu"));
    File::create_new(&file)?.write_all(b"<!DOCTYPE Menu PUBLIC \"-//freedesktop//DTD Menu 1.0//EN\" \"http://www.freedesktop.org/standards/menu-spec/1.0/menu.dtd\">\n<Menu></Menu>\n")?;
    fs::remove_file(file)
}

/// A link that takes the place of an older one in one step.
fn lead(to: &Path, link: &Path) -> std::io::Result<()> {
    let part = place::beside(link);
    let _ = fs::remove_file(&part);
    symlink(to, &part)?;
    fs::rename(&part, link)
}

/// The menu entry with the whole path of the command: a desktop seldom has `~/.local/bin` in
/// its PATH.
fn starting(entry: &str, command: &Path) -> String {
    let path = command.display().to_string();
    let quoted: String = path.chars().flat_map(|c| match c {
        // Once for the quotes, and once for the file, where a backslash means something too.
        '"' | '`' | '$' => vec!['\\', '\\', c],
        '\\' => vec!['\\'; 4],
        '%' => vec!['%', '%'],
        c => vec![c],
    }).collect();
    // Nemo, Cinnamon's file manager, takes quotes for a part of the name.
    let bare = path.chars().all(|c| c.is_alphanumeric() || "/._-+%".contains(c));
    let quoted = if bare { quoted } else { format!("\"{quoted}\"") };
    let line = |line: &str| match line.split_once('=') {
        Some(("Exec", rest)) if rest.split(' ').next() == Some(APP) => format!("Exec={quoted}{}\n", &rest[APP.len()..]),
        Some(("TryExec", _)) => format!("TryExec={}\n", path.replace('\\', "\\\\")),
        _ => format!("{line}\n"),
    };
    entry.lines().map(line).collect()
}

/// All programs that run from this folder, by where the system tells of them, with their files as
/// named from the folder. The system names a program by its real path, and a home may be reached
/// through a link.
fn programs(lib: &Path) -> Vec<(PathBuf, PathBuf)> {
    let real = fs::canonicalize(lib).unwrap_or_else(|_| lib.into());
    let all = fs::read_dir("/proc").into_iter().flatten().flatten().map(|p| p.path());
    all.filter_map(|p| Some((fs::read_link(p.join("exe")).ok()?.strip_prefix(&real).ok()?.into(), p))).map(|(file, p)| (p, file)).collect()
}

fn running(lib: &Path) -> Vec<PathBuf> {
    programs(lib).into_iter().map(|(_, file)| file).collect()
}

/// Whether the app has a window open, or waits in the background to show one. What keeps shells and
/// what talks to a window are the same program. A word tells them what to be, while a window is
/// started with options or nothing.
fn has_window(lib: &Path) -> bool {
    let told = |program: &Path| fs::read(program.join("cmdline")).unwrap_or_default().split(|b| *b == 0).nth(1).is_some_and(|word| !word.is_empty() && !word.starts_with(b"-"));
    programs(lib).iter().any(|(program, file)| file.ends_with(APP) && !told(program))
}

/// Deletes versions and unfinished ones, but for those to keep and those that still run.
fn clear(places: &Places, keep: &[&Path]) {
    let running = running(&places.lib);
    for folder in fs::read_dir(&places.lib).into_iter().flatten().flatten() {
        let (path, name) = (folder.path(), folder.file_name());
        let unfinished = name.to_string_lossy().starts_with(UNFINISHED);
        let is_version = path.join(APP).is_file() && folder.file_type().is_ok_and(|t| t.is_dir());
        let wanted = keep.contains(&path.as_path()) || running.iter().any(|r| r.starts_with(&name));
        if unfinished || (is_version && !keep.is_empty() && !wanted) {
            let _ = fs::remove_dir_all(path);
        }
    }
}

fn remove(places: &Places, asked: &Asked) -> Result<()> {
    let installed = Installed::read(&places.list());
    if !places.lib.is_dir() {
        return Err(words::NOT_INSTALLED.into());
    }
    println!("{}", words::removes(&places.lib.display().to_string()));
    if !asked.quiet && !agrees(words::GO_ON)? {
        println!("{}", words::STOPPED);
        return Ok(());
    }
    let own: Vec<&PathBuf> = places.own.iter().filter(|p| p.exists()).collect();
    let settings = asked.settings || (!asked.quiet && !own.is_empty() && agrees(words::REMOVE_SETTINGS)?);
    let lock = places.lock()?;
    // A place that something else has taken meanwhile is not ours any more.
    let ours = |f: &PathBuf| *f != places.command || fs::read_link(f).is_ok_and(|to| to.starts_with(&places.lib));
    let list = Installed { files: installed.files.iter().filter(|f| ours(f)).cloned().collect(), folders: Vec::new() };
    let runs = running(&places.lib).iter().any(|p| p.ends_with(APP));
    // First, so that no desktop is left with a terminal that is gone.
    match places.choice().leave() {
        Ok(true) => println!("{}", words::DEFAULT_BACK),
        Ok(false) => {}
        Err(why) => println!("{}", words::default_failed(&why)),
    }
    let mut left = list.remove();
    let own = own.into_iter().filter(|_| settings);
    for folder in own.chain([&places.lib]) {
        if let Err(e) = fs::remove_dir_all(folder) {
            left.push(told(folder, e));
        }
    }
    Installed { files: Vec::new(), folders: installed.folders }.remove();
    drop(lock);
    if !left.is_empty() {
        return Err(words::left(&left.join(", ")));
    }
    println!("{}", words::REMOVED);
    if runs {
        println!("{}", words::STILL_RUNS);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_starts_the_program_where_it_is() {
        let entry = "[Desktop Entry]\nTryExec=ori-term\nExec=ori-term\nName=Oriterm\n[Desktop Action window]\nExec=ori-term --dropdown\n";
        let made = starting(entry, Path::new("/home/an na/$x/50%/.local/bin/ori-term"));
        assert!(made.contains("\nExec=\"/home/an na/\\\\$x/50%%/.local/bin/ori-term\"\n"), "{made}");
        assert!(made.contains("\nExec=\"/home/an na/\\\\$x/50%%/.local/bin/ori-term\" --dropdown\n"), "{made}");
        assert!(made.contains("\nTryExec=/home/an na/$x/50%/.local/bin/ori-term\n"), "{made}");
    }

    #[test]
    fn a_path_is_in_quotes_only_if_it_must_be() {
        for (path, line) in [("/home/zoë/.local/bin/ori-term", "/home/zoë/.local/bin/ori-term"), ("/home/50%/ori-term", "/home/50%%/ori-term"), ("/home/a;b/ori-term", "\"/home/a;b/ori-term\"")] {
            assert_eq!(starting("Exec=ori-term --dropdown\n", Path::new(path)), format!("Exec={line} --dropdown\n"));
        }
    }

    #[test]
    fn a_system_without_the_library_for_fonts_is_known() {
        let root = crate::Trial::new("fonts");
        for folder in ["usr/lib64".to_string(), format!("usr/lib/{}-linux-gnu", std::env::consts::ARCH)] {
            let system = root.join(folder.replace('/', "-"));
            fs::create_dir_all(system.join(&folder)).unwrap();
            assert!(!finds_fonts(&system));
            fs::write(system.join(&folder).join("libfontconfig.so.1"), "").unwrap();
            assert!(finds_fonts(&system), "{folder}");
        }
    }

    #[test]
    fn menus_are_read_anew_without_a_trace_in_them() {
        let menus = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/menus-{}/menus/applications-merged", std::process::id()));
        read_menus_anew(&menus).unwrap();
        assert_eq!(fs::read_dir(&menus).unwrap().count(), 0);
        // What somebody else has there by that name stays.
        let file = menus.join("ori-term.menu");
        fs::write(&file, "theirs").unwrap();
        assert!(read_menus_anew(&menus).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"theirs");
        fs::remove_dir_all(menus.ancestors().nth(2).unwrap()).unwrap();
    }

    #[test]
    fn a_folder_tells_its_version() {
        assert_eq!(version(Path::new("/x/0.9.0-1a2b3c4d")), Some("0.9.0"));
        assert_eq!(version(Path::new("/x/0.9.0-1a2b3c4d-2")), Some("0.9.0"));
    }
}
