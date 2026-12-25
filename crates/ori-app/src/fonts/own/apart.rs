//! Looks for a font of the system in a process of its own that ends right after. The library
//! that knows all fonts, and what that needs, would stay in the terminal for good for one look.
//! What the process says is taken like the word of a stranger, and if anything is wrong with
//! it, the look is done in here after all.

use crate::fonts::found::{self, Known};
use anyhow::{Result, bail};
use ori_render::ori_font::{self, Font, Found};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::process::{Pid, PidfdFlags, pidfd_open};
use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// What the program is started with to look for a font and end.
pub const WORD: &str = "find-system-font";

/// Far more than it takes on a slow machine with thousands of fonts.
const LONGEST: Duration = Duration::from_secs(20);
/// Four paths of the longest kind and some words.
const MOST: usize = 20 << 10;

/// Before the answer and after it, so that neither another text nor half of one is taken for it.
const HEAD: &str = "found\n";
const END: &str = "end\n";

/// All that fontconfig goes by, or the person's own rules would not count, and where it is if
/// we were told. The way to the display and to the desktop is not among it.
const ALLOWED: [&str; 8] = ["HOME", "LANG", "LC_ALL", "LC_CTYPE", "LD_LIBRARY_PATH", "XDG_CACHE_HOME", "XDG_CURRENT_DESKTOP", "FC_LANG"];
const ALLOWED_IF: [&str; 3] = ["XDG_CONFIG_", "XDG_DATA_", "FONTCONFIG_"];

/// None if there is no good answer, and else what was found, which may be nothing.
pub fn look(kind: Option<Font>, families: &[String], (weight, bold): (f32, f32)) -> Option<Option<Found>> {
    // The very file that runs here, also when an update has put another in its place.
    let mut command = Command::new("/proc/self/exe");
    let word = KINDS.iter().find(|k| k.1 == kind)?.0;
    command.args([WORD, word, &weight.to_string(), &bold.to_string()]).args(families);
    heard(kind, &answer(bare(command, std::env::vars_os()), LONGEST)?)
}

/// What it may be asked for: the system's font for a use, or one by its name.
const KINDS: [(&str, Option<Font>); 3] = [("mono", Some(Font::Mono)), ("interface", Some(Font::Interface)), ("named", None)];

/// The whole life of that process.
pub fn serve(words: &[String]) -> Result<()> {
    let kind = words.first().and_then(|word| KINDS.iter().find(|k| k.0 == word));
    let ([_, weight, bold, families @ ..], Some((_, kind))) = (words, kind) else { bail!("this is for ori-term itself") };
    let Some(text) = told(super::find(*kind, families, (weight.parse()?, bold.parse()?))) else { bail!("its name or place is not plain text") };
    print!("{text}");
    Ok(())
}

/// None if it cannot be said, which is not the same as that there is none.
fn told(found: Option<Found>) -> Option<String> {
    let lines = match found {
        Some(found) => found::lines(found::NAMES[0], &Known { wish: None, weights: None, found })?,
        None => String::new(),
    };
    Some(format!("{HEAD}{lines}{END}"))
}

/// The answer in it, if it is one and the fonts in it can be used.
fn heard(kind: Option<Font>, text: &str) -> Option<Option<Found>> {
    let lines = text.strip_prefix(HEAD)?.strip_suffix(END)?;
    if lines.is_empty() {
        return Some(None);
    }
    let found = found::parse(lines, found::NAMES[0])?.found;
    // Whoever names a font has it, however wide its letters are, and it may be right only by name.
    let named = kind.is_none() && !found.family.is_empty() && found.files.iter().all(Option::is_none);
    let usable = named || ori_font::is_usable(kind.unwrap_or(Font::Interface), &found);
    (usable && !found.family.chars().any(char::is_control)).then_some(Some(found))
}

/// Has nothing of ours but that: no open file, and of our variables only those that it needs.
/// It ends with us.
fn bare(mut command: Command, variables: impl Iterator<Item = (OsString, OsString)>) -> Command {
    let allowed = |name: &str| ALLOWED.contains(&name) || ALLOWED_IF.iter().any(|a| name.starts_with(a));
    command.env_clear().envs(variables.filter(|(name, _)| name.to_str().is_some_and(allowed))).current_dir("/");
    ori_pty::as_before(&mut command);
    let ours = std::process::id();
    let begin = move || {
        // SAFETY: these take numbers and need neither memory nor a lock. The files are closed as
        // the program begins, since one of them still tells of a failure.
        let done = unsafe { libc::syscall(libc::SYS_close_range, 3, u32::MAX, libc::CLOSE_RANGE_CLOEXEC) == 0 && libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) == 0 };
        if !done {
            return Err(std::io::Error::last_os_error());
        }
        // We may have ended before that was said.
        // SAFETY: it takes nothing.
        if unsafe { libc::getppid() } as u32 == ours { Ok(()) } else { Err(ErrorKind::NotFound.into()) }
    };
    // SAFETY: it makes a few system calls and nothing else.
    unsafe { command.pre_exec(begin) };
    command
}

/// What a program prints, if it ends well and in time. In every case it has ended after this.
fn answer(mut command: Command, longest: Duration) -> Option<String> {
    let end = Instant::now() + longest;
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let said = read(&mut child, end);
    // One that has ended takes no notice of it.
    let _ = child.kill();
    let ended = child.wait().ok()?;
    said.filter(|_| ended.success())
}

fn read(child: &mut Child, end: Instant) -> Option<String> {
    let mut from = child.stdout.take()?;
    let handle = pidfd_open(Pid::from_child(child), PidfdFlags::empty()).ok()?;
    let (mut said, mut part) = (Vec::new(), [0; 4096]);
    loop {
        if !tells(&from, end) {
            return None;
        }
        match from.read(&mut part) {
            Ok(0) => break,
            Ok(n) if said.len() + n <= MOST => said.extend_from_slice(&part[..n]),
            Err(why) if why.kind() == ErrorKind::Interrupted => {}
            _ => return None,
        }
    }
    // It may have closed what it prints on and go on.
    if tells(&handle, end) { String::from_utf8(said).ok() } else { None }
}

/// Waits until there is something to read, an end too. False once it is too late.
fn tells(what: &impl AsFd, end: Instant) -> bool {
    loop {
        let left = end.saturating_duration_since(Instant::now());
        let Some(time) = left.try_into().ok().filter(|_| !left.is_zero()) else { return false };
        match poll(&mut [PollFd::new(what, PollFlags::IN)], Some(&time)) {
            Err(rustix::io::Errno::INTR) => {}
            told => return told.is_ok_and(|n| n > 0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::path::{Path, PathBuf};

    fn fonts() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts").canonicalize().unwrap()
    }

    fn found(path: PathBuf) -> Found {
        Found { family: "Some Mono".into(), files: [Some((path, 0)), None, None, None] }
    }

    /// A stand-in for our program that does what the text says.
    fn says(script: &str, longest: Duration) -> Option<String> {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        answer(bare(command, std::env::vars_os()), longest)
    }

    #[test]
    fn a_good_answer_is_taken() {
        let good = found(fonts().join("IBMPlexMono-Regular.ttf"));
        let text = told(Some(good.clone())).unwrap();
        let said = says(&format!("printf %s '{text}'"), LONGEST).unwrap();
        assert_eq!(heard(Some(Font::Mono), &said), Some(Some(good)));
        assert_eq!(heard(Some(Font::Mono), &told(None).unwrap()), Some(None), "that there is none is an answer too");
    }

    #[test]
    fn what_is_no_good_answer_leaves_the_look_to_us() {
        let text = told(Some(found(fonts().join("IBMPlexMono-Regular.ttf")))).unwrap();
        for (script, why) in [
            (format!("printf %s '{text}'; exit 3"), "it ended with an error"),
            ("exec yes".into(), "it prints without end"),
            ("printf 'found\\n\\377\\376end\\n'".into(), "it is no text"),
            ("kill -9 $$".into(), "it was killed"),
        ] {
            assert_eq!(says(&script, LONGEST), None, "{why}");
        }
        let short = Duration::from_millis(200);
        assert_eq!(says("kill -STOP $$", short), None, "it hangs");
        assert_eq!(says(&format!("printf %s '{text}'; exec >&-; kill -STOP $$"), short), None, "it hangs after its answer");
        assert_eq!(answer(bare(Command::new("/none/there"), std::iter::empty()), short), None);

        let half = &text[..text.len() - 6];
        for rubbish in ["", "running 0 tests\n", "found\n", "found\nrubbish\nend\n", half] {
            assert_eq!(heard(Some(Font::Mono), rubbish), None, "{rubbish}");
        }
    }

    #[test]
    fn only_a_font_that_can_be_used_is_taken() {
        let font = |path: &str| heard(Some(Font::Mono), &told(Some(found(path.into()))).unwrap());
        assert_eq!(font("/dev/null"), None);
        assert_eq!(font(&fonts().join("../../Cargo.toml").display().to_string()), None);
        assert_eq!(font("../../assets/fonts/IBMPlexMono-Regular.ttf"), None, "whichever folder that is in");
        let mut odd = found(fonts().join("IBMPlexMono-Regular.ttf"));
        odd.family = "Some\u{1b}[2J".into();
        assert_eq!(heard(Some(Font::Mono), &told(Some(odd.clone())).unwrap()), None);
        odd.family = "Some\tMono".into();
        assert_eq!(told(Some(odd)), None);
    }

    #[test]
    fn a_font_asked_for_by_its_name_may_have_no_files_or_uneven_letters() {
        let by_name = Found { family: "Some Sans".into(), ..Found::default() };
        let text = told(Some(by_name.clone())).unwrap();
        assert_eq!((heard(None, &text), heard(Some(Font::Interface), &text)), (Some(Some(by_name)), None));
        let uneven = found(Path::new(env!("CARGO_MANIFEST_DIR")).join("../ori-font/tests/fonts/optical.ttf").canonicalize().unwrap());
        let text = told(Some(uneven.clone())).unwrap();
        assert_eq!((heard(None, &text), heard(Some(Font::Mono), &text)), (Some(Some(uneven)), None));
        assert_eq!(heard(None, &told(Some(found("/dev/null".into()))).unwrap()), None);
    }

    #[test]
    fn it_has_none_of_our_files_and_no_way_to_the_display() {
        // The shell opens files of its own, which have the first numbers that are free.
        let file = rustix::io::fcntl_dupfd_cloexec(std::fs::File::open("/dev/null").unwrap(), 100).unwrap();
        rustix::io::fcntl_setfd(&file, rustix::io::FdFlags::empty()).unwrap();
        let mut command = Command::new("/bin/sh");
        command.args(["-c", "echo /proc/self/fd/*; export"]);
        let ours = ["DISPLAY", "WAYLAND_DISPLAY", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS", "LC_CTYPE", "XDG_DATA_DIRS", "FC_LANG"].map(|name| (name.into(), "/x".into()));
        let said = answer(bare(command, ours.into_iter()), LONGEST).unwrap();
        let (open, variables) = said.split_once('\n').unwrap();
        assert!(!open.split(' ').any(|f| f == format!("/proc/self/fd/{}", file.as_raw_fd())), "{open}");
        assert_eq!(["DISPLAY", "RUNTIME_DIR", "DBUS"].map(|name| variables.contains(name)), [false; 3], "{variables}");
        assert_eq!(["LC_CTYPE", "XDG_DATA_DIRS", "FC_LANG"].map(|name| variables.contains(name)), [true; 3], "{variables}");
    }

    #[test]
    fn the_rules_of_the_person_count_in_it() {
        // Started anew by itself, with the same variables as the real one, it stands in for that.
        const TELLS: &str = "FONTCONFIG_TEST_TELLS";
        if let Some(path) = std::env::var_os(TELLS) {
            return std::fs::write(path, told(ori_font::find(Font::Mono, &[], (400.0, 700.0))).unwrap()).unwrap();
        }
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/apart-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("fonts")).unwrap();
        let folder = folder.canonicalize().unwrap();
        let place = folder.join("fonts/any-name.ttf");
        std::fs::copy(fonts().join("IBMPlexMono-Regular.ttf"), &place).unwrap();
        let (rules, tells) = (folder.join("rules.conf"), folder.join("told"));
        let alias = "<alias binding=\"same\"><family>monospace</family><prefer><family>IBM Plex Mono</family></prefer></alias>";
        std::fs::write(&rules, format!("<?xml version=\"1.0\"?><fontconfig><dir>{0}/fonts</dir><cachedir>{0}/cache</cachedir>{alias}</fontconfig>", folder.display())).unwrap();
        let mut command = Command::new("/proc/self/exe");
        command.args(["--exact", std::thread::current().name().unwrap()]);
        let ours = std::env::vars_os().chain([("FONTCONFIG_FILE".into(), rules.into()), (TELLS.into(), tells.clone().into())]);
        answer(bare(command, ours), LONGEST).unwrap();
        let found = heard(Some(Font::Mono), &std::fs::read_to_string(tells).unwrap()).unwrap().unwrap();
        assert_eq!((found.family.as_str(), &found.files[0]), ("IBM Plex Mono", &Some((place, 0))));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
