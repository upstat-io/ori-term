//! The whole program, in made-up homes. In place of the app it installs a small stand-in.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::Write;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Mutex;

const SETUP: &str = env!("CARGO_BIN_EXE_ori-setup");
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// A part of the question that is asked once.
const ASKED: &str = "default terminal?";
const ENTRY: &str = "[Desktop Entry]\nName=Oriterm\nTryExec=ori-term\nExec=ori-term\n";

/// Held while a program is written and while one is started: a process that another test begins
/// at that moment has the open file too, and the system runs no file that is open for writing.
static WRITING: Mutex<()> = Mutex::new(());

fn start(command: &mut Command) -> Child {
    let _held = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    command.spawn().unwrap()
}

fn write_program(path: &Path, data: &[u8]) {
    let _held = WRITING.lock().unwrap_or_else(|e| e.into_inner());
    fs::write(path, data).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn pipes(paths: &[&Path]) {
    assert!(start(Command::new("mkfifo").args(paths)).wait().unwrap().success());
}

/// Ends with the test, also with one that fails: whoever reads what the tests say would wait for it.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A home of its own, gone with it.
struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new(name: &str) -> Self {
        // One with a space, as some have.
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("setup {name} {}", std::process::id()));
        fs::create_dir_all(path.join("home")).unwrap();
        Self(path)
    }

    fn at(&self, path: &str) -> PathBuf {
        self.0.join("home").join(path)
    }

    /// An installer with this app in it.
    fn pack(&self, name: &str, app: &[u8]) -> PathBuf {
        self.pack_all(name, &[("ori-term", true, app), ("share/applications/ori-term.desktop", false, ENTRY.as_bytes()), ("share/icons/hicolor/16x16/apps/ori-term.png", false, b"picture")])
    }

    fn pack_all(&self, name: &str, files: &[(&str, bool, &[u8])]) -> PathBuf {
        let mut plain = Vec::new();
        for (name, runs, data) in files {
            plain.extend((name.len() as u16).to_le_bytes());
            plain.push(u8::from(*runs));
            plain.extend((data.len() as u64).to_le_bytes());
            plain.extend(name.as_bytes());
            plain.extend(*data);
        }
        plain.extend([0, 0]);
        let options = lzma_rust2::LzmaOptions::with_preset(1);
        let mut packed = lzma_rust2::LzmaWriter::new_use_header(Vec::new(), &options, Some(plain.len() as u64)).unwrap();
        packed.write_all(&plain).unwrap();
        let packed = packed.finish().unwrap();
        let mut whole = fs::read(SETUP).unwrap();
        whole.extend(&packed);
        whole.extend((packed.len() as u64).to_le_bytes());
        whole.extend(<sha2::Sha256 as sha2::Digest>::digest(&packed));
        whole.extend(b"ORIPACK1");
        let path = self.0.join(name);
        write_program(&path, &whole);
        path
    }

    fn command(&self, program: &Path, words: &[&str]) -> Command {
        let mut command = Command::new(program);
        command.args(words).env_clear().env("HOME", self.at("")).env("PATH", "/usr/bin:/bin").stdin(Stdio::null());
        command
    }

    fn run(&self, program: &Path, words: &[&str]) -> Output {
        start(self.command(program, words).stdout(Stdio::piped()).stderr(Stdio::piped())).wait_with_output().unwrap()
    }

    /// What the command that a shell finds answers.
    fn answers(&self) -> String {
        String::from_utf8(self.run(&self.at(".local/bin/ori-term"), &["--version"]).stdout).unwrap()
    }

    /// Every path in the home, in order.
    fn all(&self) -> Vec<PathBuf> {
        let (mut found, mut open) = (Vec::new(), vec![self.at("")]);
        while let Some(folder) = open.pop() {
            for entry in fs::read_dir(folder).unwrap().flatten() {
                if entry.file_type().unwrap().is_dir() {
                    open.push(entry.path());
                }
                found.push(entry.path());
            }
        }
        found.sort();
        found
    }

    fn versions(&self) -> usize {
        let all = fs::read_dir(self.at(".local/lib/ori-term")).unwrap().flatten();
        all.filter(|e| e.file_type().unwrap().is_dir()).count()
    }
}

/// Tells its version and which of several it is.
fn app(which: &str) -> Vec<u8> {
    format!("#!/bin/sh\necho 'ori-term {VERSION} {which}'\n").into_bytes()
}

fn good(done: &Output) -> String {
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    String::from_utf8_lossy(&done.stdout).into_owned()
}

fn bad(done: &Output) -> String {
    assert!(!done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
    String::from_utf8_lossy(&done.stderr).into_owned()
}

#[test]
fn what_it_installs_it_takes_away_again() {
    let home = Home::new("both ways");
    fs::create_dir_all(home.at(".local/share")).unwrap();
    let before = home.all();
    let said = good(&home.run(&home.pack("a", &app("a")), &["--quiet"]));
    assert!(said.contains("export PATH="), "the command is not on this PATH, which has to be said: {said}");
    assert_eq!(home.answers(), format!("ori-term {VERSION} a\n"));
    let entry = fs::read_to_string(home.at(".local/share/applications/ori-term.desktop")).unwrap();
    assert!(entry.contains(&format!("Exec=\"{}\"", home.at(".local/bin/ori-term").display())), "{entry}");
    assert!(home.at(".local/share/icons/hicolor/16x16/apps/ori-term.png").is_file());

    // The one that stays takes it away, without the file that was downloaded.
    good(&home.run(&home.at(".local/lib/ori-term/current/ori-setup"), &["--remove", "--quiet"]));
    assert_eq!(home.all(), before, "nothing of ours is left, and nothing else is gone");
}

const SETUP_THERE: &str = ".local/lib/ori-term/current/ori-setup";
const CHOSEN: &str = ".config/xfce4/helpers.rc";

/// On a desktop that keeps its choice in a plain file, so that no program of a desktop is needed.
fn on_xfce(home: &Home, program: &Path, words: &[&str]) -> Output {
    start(home.command(program, words).env("XDG_CURRENT_DESKTOP", "XFCE").stdout(Stdio::piped()).stderr(Stdio::piped())).wait_with_output().unwrap()
}

/// With a terminal, where these answers are typed.
fn typed(home: &Home, program: &Path, desktop: &str, answers: &str) -> String {
    let mut command = home.command(Path::new("script"), &["-qec", &format!("'{}'", program.display()), "/dev/null"]);
    let mut runs = start(command.env("XDG_CURRENT_DESKTOP", desktop).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()));
    runs.stdin.take().unwrap().write_all(answers.as_bytes()).unwrap();
    good(&runs.wait_with_output().unwrap())
}

#[test]
fn a_desktop_has_its_terminal_back_when_the_app_goes() {
    for chosen in [None, Some("# mine\nWebBrowser=firefox\nTerminalEmulator=xterm\n")] {
        let home = Home::new(if chosen.is_some() { "default back" } else { "default none" });
        if let Some(text) = chosen {
            fs::create_dir_all(home.at(".config/xfce4")).unwrap();
            fs::write(home.at(CHOSEN), text).unwrap();
        }
        let before = home.all();
        good(&on_xfce(&home, &home.pack("a", &app("a")), &["--quiet"]));
        assert_eq!(fs::read_to_string(home.at(CHOSEN)).ok().as_deref(), chosen, "nobody was asked");
        assert!(home.at(".local/share/xfce4/helpers/ori-term.desktop").is_file(), "it can be chosen there");

        good(&on_xfce(&home, &home.at(SETUP_THERE), &["--default"]));
        good(&home.run(&home.pack("b", &app("b")), &["--quiet"]));
        assert!(fs::read_to_string(home.at(CHOSEN)).unwrap().contains("TerminalEmulator=ori-term\n"), "an update leaves it");
        good(&home.run(&home.at(SETUP_THERE), &["--quiet", "--remove"]));
        assert_eq!((home.all(), fs::read_to_string(home.at(CHOSEN)).ok().as_deref()), (before, chosen));
    }
}

#[test]
fn a_terminal_that_was_chosen_since_stays() {
    let home = Home::new("default since");
    good(&on_xfce(&home, &home.pack("a", &app("a")), &["--quiet"]));
    good(&on_xfce(&home, &home.at(SETUP_THERE), &["--default"]));
    fs::write(home.at(CHOSEN), "TerminalEmulator=kitty\n").unwrap();
    good(&on_xfce(&home, &home.at(SETUP_THERE), &["--no-default"]));
    good(&home.run(&home.at(SETUP_THERE), &["--quiet", "--remove"]));
    assert_eq!(fs::read_to_string(home.at(CHOSEN)).unwrap(), "TerminalEmulator=kitty\n");
}

#[test]
fn a_first_installation_asks_and_no_other_does() {
    let home = Home::new("default asked");
    let pack = home.pack("a", &app("a"));
    let chosen = || fs::read_to_string(home.at(CHOSEN)).ok();
    let asks = |said: &str| said.contains(ASKED);
    assert!(!asks(&typed(&home, &pack, "", "y\nn\n")), "there is no desktop to ask about");
    good(&home.run(&pack, &["--quiet", "--remove"]));

    assert!(asks(&typed(&home, &pack, "XFCE", "y\nn\nn\n")));
    assert_eq!(chosen(), None);
    good(&home.run(&pack, &["--quiet", "--remove"]));

    assert!(asks(&typed(&home, &pack, "XFCE", "y\n\nn\n")));
    assert_eq!(chosen().as_deref(), Some("TerminalEmulator=ori-term\n"), "Enter means yes");
    good(&on_xfce(&home, &home.at(SETUP_THERE), &["--no-default"]));
    assert!(!asks(&typed(&home, &pack, "XFCE", "y\n")), "an update asks nothing");
    assert_eq!(chosen(), None);
}

/// A version that knows nothing of the choice cannot put it back when it is removed.
#[test]
fn an_older_version_leaves_no_desktop_without_a_terminal() {
    let home = Home::new("default older");
    let there = home.at(".local/lib/ori-term");
    fs::create_dir_all(home.at(".config/xfce4")).unwrap();
    fs::write(home.at(CHOSEN), "TerminalEmulator=xterm\n").unwrap();
    good(&home.run(&home.pack("a", &app("a")), &["--quiet"]));
    good(&home.run(&home.pack("b", &app("b")), &["--quiet"]));
    good(&on_xfce(&home, &home.at(SETUP_THERE), &["--default"]));

    // One that is put over ours takes away what it does not bring, and lists only the rest.
    let list = fs::read_to_string(there.join("installed")).unwrap();
    let known: String = list.lines().filter(|l| !l.contains("xfce4")).map(|l| format!("{l}\n")).collect();
    assert_ne!(known, list);
    fs::write(there.join("installed"), known).unwrap();
    fs::remove_file(home.at(".local/share/xfce4/helpers/ori-term.desktop")).unwrap();
    good(&home.run(&home.pack("c", &app("c")), &["--quiet"]));
    good(&on_xfce(&home, &home.at(SETUP_THERE), &["--no-default"]));
    assert_eq!(fs::read_to_string(home.at(CHOSEN)).unwrap(), "TerminalEmulator=xterm\n", "it is still known");

    good(&on_xfce(&home, &home.at(SETUP_THERE), &["--default"]));
    let before = fs::canonicalize(there.join("before")).unwrap();
    fs::remove_dir_all(before.join("share/xfce4")).unwrap();
    good(&home.run(&home.at(SETUP_THERE), &["--back"]));
    assert_eq!(fs::read_to_string(home.at(CHOSEN)).unwrap(), "TerminalEmulator=xterm\n", "who goes back to it gets the earlier one first");
}

#[test]
fn settings_stay_unless_the_person_says_so() {
    let home = Home::new("settings");
    let (pack, settings) = (home.pack("a", &app("a")), home.at(".config/ori-term/settings.toml"));
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::create_dir_all(home.at(".local/state/ori-term")).unwrap();
    fs::write(&settings, "x = 1").unwrap();
    good(&home.run(&pack, &["--quiet"]));
    good(&home.run(&pack, &["--quiet", "--remove"]));
    assert!(settings.is_file());
    good(&home.run(&pack, &["--quiet"]));
    good(&home.run(&pack, &["--quiet", "--remove", "--settings"]));
    assert!(!settings.exists() && !home.at(".local/state/ori-term").exists());
    assert!(home.at(".config").is_dir(), "the folder of all programs is not ours");
    assert!(bad(&home.run(&pack, &["--quiet", "--remove"])).contains("No installation"));
}

#[test]
fn versions_do_not_pile_up_and_one_that_runs_keeps_its_files() {
    one_that_runs_keeps_its_files(&Home::new("running"));
}

#[test]
fn one_that_runs_keeps_its_files_where_the_home_is_a_link() {
    let home = Home::new("linked");
    let real = home.0.join("real");
    fs::rename(home.0.join("home"), &real).unwrap();
    symlink(&real, home.0.join("home")).unwrap();
    one_that_runs_keeps_its_files(&home);
}

fn one_that_runs_keeps_its_files(home: &Home) {
    // The installer itself answers as the app has to, and waits when it reads from a pipe.
    good(&home.run(&home.pack("a", &fs::read(SETUP).unwrap()), &["--quiet"]));
    let pipe = home.0.join("pipe");
    pipes(&[&pipe]);
    let mut runs = Running(start(&mut home.command(&home.at(".local/bin/ori-term"), &["--quiet", "--from", pipe.to_str().unwrap()])));
    // The link is that of the program only once it was started, which `spawn` waits for.
    let own = fs::read_link(format!("/proc/{}/exe", runs.0.id())).unwrap();
    for name in ["b", "c", "d", "e"] {
        good(&home.run(&home.pack(name, &app(name)), &["--quiet"]));
        assert_eq!(home.answers(), format!("ori-term {VERSION} {name}\n"));
        assert!(own.is_file(), "a new window or daemon of the one that runs still finds its program");
    }
    assert_eq!(runs.0.try_wait().unwrap(), None);
    assert_eq!(home.versions(), 3, "the one that runs, the last and the one before it");
    drop(runs);
    good(&home.run(&home.pack("f", &app("f")), &["--quiet"]));
    assert_eq!(home.versions(), 2);
}

#[test]
fn an_update_says_that_open_windows_have_the_previous_version_and_only_then() {
    let home = Home::new("windows open");
    let says = |said: &str| said.contains("Close and reopen the app");
    // The shell of the system runs what it is given as a file, or waits for lines of its own. So it
    // has the words of the app and its place, and stays as long as its input is open.
    let shell = fs::read("/bin/sh").unwrap();
    let packed = home.pack("a", &app("a"));
    assert!(!says(&typed(&home, &packed, "", "y\nn\n")), "nothing was there before");
    let current = home.at(".local/lib/ori-term/current/ori-term");
    fs::write(home.at("keep-shells"), "read line\n").unwrap();
    for (words, open) in [(&["keep-shells"][..], false), (&["-s"], true), (&[], true)] {
        write_program(&current, &shell);
        let runs = Running(start(home.command(&current, words).current_dir(home.at("")).stdin(Stdio::piped()).stdout(Stdio::null())));
        assert!(!says(&good(&home.run(&packed, &["--quiet"]))), "a script is told nothing new");
        let said = typed(&home, &packed, "", "y\n");
        assert_eq!(says(&said), open, "{words:?}: {said}");
        drop(runs);
        assert!(!says(&typed(&home, &packed, "", "y\n")), "it is closed");
    }
}

#[test]
fn the_version_before_comes_back_and_the_other_stays_to_return_to() {
    let home = Home::new("back");
    let setup = home.at(".local/lib/ori-term/current/ori-setup");
    good(&home.run(&home.pack("a", &app("a")), &["--quiet"]));
    assert!(bad(&home.run(&setup, &["--back"])).contains("no previous version"));
    let older: [(&str, bool, &[u8]); 2] = [("ori-term", true, b"#!/bin/sh\necho 'ori-term 0.0.1 b'\n"), ("share/applications/ori-term.desktop", false, ENTRY.as_bytes())];
    // An installer says its own version, so the older app is put there by hand.
    good(&home.run(&home.pack("b", &app("b")), &["--quiet"]));
    let before = fs::canonicalize(home.at(".local/lib/ori-term/before")).unwrap();
    write_program(&before.join("ori-term"), older[0].2);
    let icon = home.at(".local/share/icons/hicolor/16x16/apps/ori-term.png");
    fs::remove_file(before.join("share/icons/hicolor/16x16/apps/ori-term.png")).unwrap();

    assert!(good(&home.run(&setup, &["--back"])).contains("0.0.1"));
    assert_eq!(home.answers(), "ori-term 0.0.1 b\n");
    assert!(!icon.exists(), "what only the other version has is gone");
    let left = home.at(".local/lib/ori-term/.update/left");
    assert_eq!(fs::read_to_string(&left).unwrap(), VERSION);

    good(&home.run(&setup, &["--back"]));
    assert_eq!(home.answers(), format!("ori-term {VERSION} b\n"));
    assert!(icon.is_file() && !left.exists(), "the newer one is wanted again");
    good(&home.run(&setup, &["--remove", "--quiet"]));
    assert!(home.all().iter().all(|p| p.is_dir()), "{:?}", home.all());
}

#[test]
fn a_version_that_does_not_start_changes_nothing() {
    let home = Home::new("does not start");
    let old = b"#!/bin/sh\necho \"ori-term: /lib64/libc.so.6: version GLIBC_9.9 not found\" >&2\nexit 1\n";
    assert!(bad(&home.run(&home.pack("bad", old), &["--quiet"])).contains("GLIBC_9.9"));
    assert_eq!(home.all(), Vec::<PathBuf>::new(), "a first one leaves nothing");
    good(&home.run(&home.pack("a", &app("a")), &["--quiet"]));
    let before = home.all();
    bad(&home.run(&home.pack("bad", old), &["--quiet"]));
    assert_eq!((home.all(), home.answers()), (before, format!("ori-term {VERSION} a\n")));
}

#[test]
fn one_that_is_killed_half_way_leaves_the_old_version() {
    let home = Home::new("killed");
    good(&home.run(&home.pack("a", &app("a")), &["--quiet"]));
    // All is unpacked when the new app is tried. This one says so and then waits for ever.
    let (told, waits) = (home.0.join("told"), home.0.join("waits"));
    pipes(&[&told, &waits]);
    let stuck = format!("#!/bin/sh\necho here > '{}'\nread line < '{}'\n", told.display(), waits.display());
    let pack = home.pack("b", stuck.as_bytes());
    let mut dies = start(home.command(&pack, &["--quiet"]).stdout(Stdio::null()));
    assert_eq!(fs::read_to_string(&told).unwrap(), "here\n");
    dies.kill().unwrap();
    dies.wait().unwrap();
    assert_eq!(home.answers(), format!("ori-term {VERSION} a\n"));
    drop(fs::OpenOptions::new().write(true).open(&waits).unwrap());
    good(&home.run(&home.pack("a2", &app("a")), &["--quiet"]));
    let unfinished = |home: &Home| home.all().iter().any(|p| p.to_string_lossy().contains("/.new-"));
    assert_eq!((unfinished(&home), home.versions()), (false, 2), "what the killed one unpacked is gone");
}

#[test]
fn one_that_fails_at_the_end_brings_the_old_version_back() {
    let home = Home::new("late");
    good(&home.run(&home.pack("a", &app("a")), &["--quiet"]));
    let menu = home.at(".local/share/applications");
    fs::set_permissions(&menu, fs::Permissions::from_mode(0o555)).unwrap();
    let said = bad(&home.run(&home.pack("b", &app("b")), &["--quiet"]));
    fs::set_permissions(&menu, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(said.contains("applications"), "{said}");
    assert_eq!(home.answers(), format!("ori-term {VERSION} a\n"));
}

#[test]
fn what_something_else_put_there_is_left_alone() {
    let home = Home::new("foreign");
    let command = home.at(".local/bin/ori-term");
    fs::create_dir_all(command.parent().unwrap()).unwrap();
    symlink("/bin/true", &command).unwrap();
    let before = home.all();
    let pack = home.pack("a", &app("a"));
    assert!(bad(&home.run(&pack, &["--quiet"])).contains(command.to_str().unwrap()));
    assert_eq!(home.all(), before);
    good(&home.run(&pack, &["--quiet", "--replace"]));
    assert_eq!(home.answers(), format!("ori-term {VERSION} a\n"));

    // Somebody puts their own there again: removing leaves it.
    fs::remove_file(&command).unwrap();
    symlink("/bin/true", &command).unwrap();
    good(&home.run(&pack, &["--quiet", "--remove"]));
    assert_eq!(fs::read_link(&command).unwrap(), Path::new("/bin/true"));
}

#[test]
fn a_file_that_was_cut_short_or_changed_is_refused() {
    let home = Home::new("damaged");
    let pack = home.pack("a", &app("a"));
    let whole = fs::read(&pack).unwrap();
    write_program(&pack, &whole[..whole.len() - 100]);
    bad(&home.run(&pack, &["--quiet"]));
    let mut changed = whole.clone();
    let at = whole.len() - 60;
    changed[at] ^= 1;
    write_program(&pack, &changed);
    assert!(bad(&home.run(&pack, &["--quiet"])).contains("incomplete or altered"));
    let out = home.pack_all("out", &[("ori-term", true, &app("a")), ("../../out", false, b"x")]);
    bad(&home.run(&out, &["--quiet"]));
    assert_eq!(home.all(), Vec::<PathBuf>::new());
}

#[test]
fn without_anybody_to_ask_nothing_is_done() {
    let home = Home::new("nobody");
    let pack = home.pack("a", &app("a"));
    // A session of its own has no terminal.
    let said = bad(&home.run(Path::new("setsid"), &["-w", pack.to_str().unwrap()]));
    assert!(said.contains("--quiet"), "{said}");
    assert_eq!(home.all(), Vec::<PathBuf>::new());
}
