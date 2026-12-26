//! What is said to another machine to put a copy of this program there, and how its answers are
//! read. Nothing is fetched on either side: the copy goes over the line that ssh has open.
//!
//! Each connection may ask the person for a password or a touch of their key. So the first one
//! looks at the machine itself where it finds no program, and the one that brings it goes on as
//! the line to the shells.
//!
//! The words pass through whatever shell the person has there and then through `sh`. So they
//! stand in single quotes, have none inside, and nothing that a shell reads within them.

use super::WORD;
use super::ssh::{self, Running};
use anyhow::{Result, anyhow, ensure};
use std::env::consts;
use std::fs::File;
use std::io::{Read, copy};
use std::process::Command;
use std::thread;

/// Before each answer, as a login may print anything.
const MARK: &str = "ori-term-copy:";

/// How a machine answers when it is looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// As `uname` tells them.
    pub system: String,
    pub processor: String,
    pub place: Place,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Free,
    /// Something has the name already.
    Taken,
    /// The person may not write there.
    Closed,
}

impl Found {
    /// Whether a program made for this machine is made for that one too.
    pub fn is_like_here(&self) -> bool {
        let system = match self.system.as_str() {
            "Linux" => "linux",
            "Darwin" => "macos",
            _ => return false,
        };
        let processor = match self.processor.as_str() {
            "amd64" => "x86_64",
            "arm64" => "aarch64",
            other => other,
        };
        (system, processor) == (consts::OS, consts::ARCH)
    }
}

/// A folder as `sh` is told it, between double quotes.
fn folder(name: &str) -> Result<String> {
    let name = name.trim_end_matches('/');
    ensure!(name.starts_with('/') || name.starts_with("~/"), "the folder must begin with / or ~/");
    ensure!(!name.chars().any(|c| c.is_control() || "'\"\\$`!".contains(c)), "the folder has a letter in its name that shells read as something else");
    Ok(name.strip_prefix('~').map_or_else(|| name.into(), |rest| format!("$HOME{rest}")))
}

fn in_sh(words: &str) -> String {
    debug_assert!(!words.contains('\''));
    format!("exec sh -c '{words}'")
}

/// Many a login that runs a command has only the shortest of paths.
const PATHS: &str = "PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:/usr/local/bin:/opt/homebrew/bin:$PATH\"";

/// Starts the program there. Where there is none, it says among its complaints what machine it is
/// and whether a copy could go to a folder, and changes nothing.
pub fn start(to: &str) -> Result<String> {
    Ok(in_sh(&format!("{PATHS}; command -v ori-term >/dev/null 2>&1 && exec ori-term {WORD}; {} >&2; exit 127", look(to)?)))
}

fn look(to: &str) -> Result<String> {
    let to = folder(to)?;
    Ok(format!(
        "d=\"{to}\"; p=$d; while [ ! -e \"$p\" ]; do p=${{p%/*}}; p=${{p:-/}}; done; \
         if [ -e \"$d/ori-term\" ] || [ -h \"$d/ori-term\" ]; then s=taken; elif [ -d \"$p\" ] && [ -w \"$p\" ]; then s=free; else s=closed; fi; \
         echo \"{MARK}$s $(uname -s) $(uname -m)\""
    ))
}

/// Whether it was said that there is no program.
pub fn is_lacking(said: &str) -> bool {
    answer(said).is_some()
}

pub fn looked(said: &str) -> Option<Found> {
    let mut words = answer(said)?.split_whitespace();
    let place = match words.next()? {
        "free" => Place::Free,
        "taken" => Place::Taken,
        "closed" => Place::Closed,
        _ => return None,
    };
    Some(Found { place, system: words.next()?.into(), processor: words.next()?.into() })
}

/// Takes so many bytes from the line. They get their name only once all are there and the program
/// has run, so what is broken or cannot run there leaves nothing. Then it is started. Not all
/// systems name the place when they refuse it, so that goes before their own words.
pub fn put(to: &str, bytes: u64) -> Result<String> {
    let to = folder(to)?;
    Ok(in_sh(&format!(
        "d=\"{to}\"; n=\"$d/.ori-term.$$\"; v=; e=; \
         if e=$( (umask 077; mkdir -p \"$d\" && head -c {bytes} > \"$n\") 2>&1) && [ \"$(wc -c < \"$n\")\" -eq {bytes} ] && e=$(chmod 755 \"$n\" 2>&1) && v=$(\"$n\" --version 2>&1) \
         && [ ! -d \"$d/ori-term\" ] && e=$(mv -f \"$n\" \"$d/ori-term\" 2>&1); \
         then echo \"{MARK}done $v\"; {PATHS}; exec \"$d/ori-term\" {WORD}; else rm -f \"$n\"; \
         if [ -n \"$e\" ]; then v=\"$d: $(echo \"$e\" | tail -n 1)\"; fi; echo \"{MARK}failed $v\"; exit 1; fi"
    )))
}

/// The version that is there now, or what kept it from being there: the program's own words if
/// it was started, else none.
pub fn was_put(said: &str) -> Option<Result<String, String>> {
    let (how, words) = answer(said)?.split_once(' ')?;
    let words = words.trim().to_string();
    match how {
        // What it says once it is started may follow.
        "done" => Some(Ok(words.lines().next().unwrap_or_default().into())),
        "failed" => Some(Err(words)),
        _ => None,
    }
}

/// Puts a program there, for which `ssh` runs `put` with its size, and gives the line on which it
/// waits for the first word. Not for the thread of the windows. If this program ends on the way, so
/// does the line, and the other side clears away what it has.
pub fn send(mut ssh: Command, mut program: File) -> Result<Running> {
    let Running { mut to, mut from, child, complaints } = Running::begin(&mut ssh)?;
    // Beside the reading: a login that prints a lot would else wait for us, and we for it. What
    // broke off on the way shows in the answer, which says why.
    let sends = thread::Builder::new().name("ssh-send".into()).stack_size(128 << 10).spawn(move || {
        let _ = copy(&mut program, &mut to);
        to
    })?;
    let answer = was_put(&hear(&mut from));
    if let Some(Ok(_)) = answer {
        let to = sends.join().map_err(|_| anyhow!("the copy broke off"))?;
        return Ok(Running { to, from, child, complaints });
    }
    let said = complaints.last();
    ssh::end(child);
    Err(match answer {
        Some(Err(why)) if !why.is_empty() => anyhow!(plain(&why)),
        _ => unanswered(&said),
    })
}

/// Why a program that was just put there does not run, for people. The loader and the shells there
/// name files and symbols.
fn plain(why: &str) -> String {
    let wanted = why.split("version `GLIBC_").skip(1).filter_map(|rest| rest.split_once("' not found")).map(|(version, _)| version);
    let number = |version: &str| version.split('.').map(|part| part.parse().unwrap_or(0)).collect::<Vec<u32>>();
    if let Some(version) = wanted.max_by_key(|version| number(version)) {
        return format!("the remote host runs a system with glibc older than {version}");
    }
    let last = why.lines().rfind(|line| !line.trim().is_empty()).unwrap_or_default().trim();
    // It is there. What is not is the loader that it names, which none of them says.
    let is_foreign = last.contains(".ori-term.") && (last.ends_with("not found") || last.ends_with("No such file or directory"));
    if is_foreign { "the remote host runs a system without glibc, such as Alpine Linux".into() } else { last.into() }
}

/// What is said up to a good answer, or to the end. What follows that answer is for the line.
fn hear(from: &mut impl Read) -> String {
    let good = format!("{MARK}done ");
    let (mut said, mut line, mut one) = (Vec::new(), 0, [0]);
    while from.read_exact(&mut one).is_ok() {
        said.push(one[0]);
        if one[0] == b'\n' {
            if said[line..].windows(good.len()).any(|w| w == good.as_bytes()) {
                break;
            }
            line = said.len();
        }
    }
    String::from_utf8_lossy(&said).into_owned()
}

/// Why there was no answer: the last that was complained about.
fn unanswered(said: &str) -> anyhow::Error {
    let last = said.lines().map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>()).rfind(|l| !l.trim().is_empty());
    last.map_or_else(|| anyhow!("the connection was closed"), |l| anyhow!(l.trim().to_string()))
}

fn answer(said: &str) -> Option<&str> {
    said.rfind(MARK).map(|at| &said[at + MARK.len()..])
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::Stdio;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    
    const PROGRAM: &[u8] = b"#!/bin/sh\necho ori-term 9.9.9\n";

    struct Home(PathBuf);

    impl Home {
        fn new(name: &str) -> Self {
            let place = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test/copying").join(format!("{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&place);
            std::fs::create_dir_all(&place).unwrap();
            Self(place.canonicalize().unwrap())
        }

        fn say(&self, shell: &str, words: &str, input: &[u8]) -> String {
            // A program of our name on this machine is not the one that is looked for.
            let mut child = Command::new(shell).args(["-c", words]).env("HOME", &self.0).env("PATH", "/usr/bin:/bin").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap();
            // One that has stopped reading is told by what it answers.
            let _ = child.stdin.take().unwrap().write_all(input);
            String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
        }

        fn place(&self, to: &str) -> Place {
            looked(&self.say("sh", &look(to).unwrap(), b"")).unwrap().place
        }

        fn put(&self, to: &str, input: &[u8], bytes: usize) -> Result<String, String> {
            was_put(&self.say("sh", &put(to, bytes as u64).unwrap(), input)).unwrap()
        }

        fn names(&self, folder: &str) -> Vec<String> {
            std::fs::read_dir(self.0.join(folder)).into_iter().flatten().map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn is_here(shell: &str) -> bool {
        Command::new(shell).args(["-c", "true"]).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    #[test]
    fn a_copy_goes_through_every_shell() {
        for shell in ["sh", "bash", "zsh", "fish", "tcsh", "dash", "ksh"].into_iter().filter(|s| is_here(s)) {
            let home = Home::new(shell);
            // What it says goes among the complaints, which nobody hears here.
            let words = start("~/.local/bin").unwrap().replace(">&2", "");
            let said = home.say(shell, &words, b"");
            assert!(is_lacking(&said), "{shell}");
            let found = looked(&said).unwrap();
            assert_eq!(found.place, Place::Free, "{shell}");
            assert!(found.is_like_here(), "{shell}: {found:?}");
            // fish itself puts folders into a new home.
            assert!(!home.0.join(".local/bin").exists(), "{shell}: looking changes nothing");
            let said = home.say(shell, &put("~/.local/bin", PROGRAM.len() as u64).unwrap(), PROGRAM);
            assert_eq!(was_put(&said), Some(Ok("ori-term 9.9.9".into())), "{shell}");
            assert_eq!(home.names(".local/bin"), ["ori-term"], "{shell}");
            assert_eq!(home.place("~/.local/bin"), Place::Taken, "{shell}");
            let said = home.say(shell, &words, b"");
            assert!(said.ends_with("ori-term 9.9.9\n") && !is_lacking(&said), "{shell}: {said}");
        }
    }

    #[test]
    fn what_is_broken_or_cannot_run_leaves_nothing() {
        let home = Home::new("broken");
        assert_eq!(home.put("~/bin", &PROGRAM[..9], PROGRAM.len()), Err(String::new()));
        let old = b"#!/bin/sh\necho too old; exit 1\n";
        assert_eq!(home.put("~/bin", old, old.len()), Err("too old".into()));
        assert!(home.names("bin").is_empty());
        // Neither does it touch the one before it.
        std::fs::write(home.0.join("bin/ori-term"), "before").unwrap();
        assert_eq!(home.put("~/bin", &PROGRAM[..9], PROGRAM.len()), Err(String::new()));
        assert_eq!(std::fs::read(home.0.join("bin/ori-term")).unwrap(), b"before");
        assert_eq!(home.put("~/bin", PROGRAM, PROGRAM.len()), Ok("ori-term 9.9.9".into()));
        assert_eq!(home.names("bin"), ["ori-term"]);
    }

    #[test]
    fn a_folder_of_that_name_or_one_that_is_closed_is_left_alone() {
        let home = Home::new("closed");
        std::fs::create_dir_all(home.0.join("bin/ori-term")).unwrap();
        assert!(home.put("~/bin", PROGRAM, PROGRAM.len()).is_err());
        assert_eq!((home.names("bin"), home.names("bin/ori-term")), (vec!["ori-term".to_string()], vec![]));
        let closed = home.0.join("closed");
        std::fs::create_dir(&closed).unwrap();
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o500)).unwrap();
        // Root may write anywhere.
        if std::fs::write(closed.join("x"), "").is_err() {
            assert_eq!((home.place("~/closed"), home.place("~/closed/a/b")), (Place::Closed, Place::Closed));
            assert!(home.put("~/closed/a", PROGRAM, PROGRAM.len()).is_err());
        }
    }

    /// Stands in for ssh: runs the words here, after what a login there would print.
    fn line(home: &Home, login: &str, words: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", &format!("{login}; {words}")]).env("HOME", &home.0);
        command
    }

    #[test]
    fn a_program_larger_than_any_pipe_goes_over_the_line_whole_and_the_line_goes_on() {
        let home = Home::new("line");
        let mut program = b"#!/bin/sh\n[ \"$1\" = --version ] && echo ori-term 9.9.9 && exit\necho \"$1\"; umask; exec cat\n".to_vec();
        program.extend((0..3 << 20).map(|n: u32| (n * 7) as u8));
        let own = home.0.join("own");
        std::fs::write(&own, &program).unwrap();
        // More than a pipe holds, on both ways, before anything is read.
        let login = "head -c 300000 /dev/zero | tr '\\0' x; head -c 300000 /dev/zero >&2";
        let Running { mut to, mut from, mut child, .. } = send(line(&home, login, &put("~/bin", program.len() as u64).unwrap()), File::open(&own).unwrap()).unwrap();
        to.write_all(b"hello").unwrap();
        drop(to);
        let mut said = String::new();
        from.read_to_string(&mut said).unwrap();
        // Its shells make files as those of any other login do.
        let mask = home.say("sh", "umask", b"");
        assert_eq!(said, format!("{WORD}\n{mask}hello"));
        assert!(child.wait().unwrap().success());
        assert_eq!(std::fs::read(home.0.join("bin/ori-term")).unwrap(), program);
        assert_eq!(std::fs::metadata(home.0.join("bin/ori-term")).unwrap().permissions().mode() & 0o777, 0o755);
    }

    #[test]
    fn a_line_that_fails_says_why() {
        let home = Home::new("fails");
        let own = home.0.join("own");
        std::fs::write(&own, "#!/bin/sh\necho needs a newer system >&2; exit 1\n").unwrap();
        let sent = |login: &str, to: &str| send(line(&home, login, &put(to, std::fs::metadata(&own).unwrap().len()).unwrap()), File::open(&own).unwrap()).unwrap_err().to_string();
        assert_eq!(sent(":", "~/bin"), "needs a newer system");
        assert_eq!(sent("echo 'Permission denied (publickey).' >&2; exit 255", "~/bin"), "Permission denied (publickey).");
        assert_eq!(sent("exit 255", "~/bin"), "the connection was closed");
        // Each system has its own words for it, and some leave the place out. We name it.
        std::fs::write(home.0.join("file"), "").unwrap();
        let place = format!("{}: ", home.0.join("file/bin").display());
        let why = sent(":", "~/file/bin");
        assert!(why.strip_prefix(&place).is_some_and(|words| !words.is_empty()), "{why}");
        let odd = home.0.join("odd");
        std::fs::create_dir(&odd).unwrap();
        std::fs::write(odd.join("mkdir"), "#!/bin/sh\necho first >&2; echo mkdir: Not a directory >&2; exit 1\n").unwrap();
        std::fs::set_permissions(odd.join("mkdir"), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(sent("export PATH=\"$HOME/odd:$PATH\"", "~/file/bin"), format!("{place}mkdir: Not a directory"));
    }

    #[test]
    fn a_system_that_cannot_run_it_is_told_in_plain_words() {
        let n = "/home/me/.local/bin/.ori-term.40";
        let old = plain(&format!("{n}: libm.so.6: version `GLIBC_2.27' not found (required by {n})\n{n}: libc.so.6: version `GLIBC_2.9' not found (required by {n})"));
        assert!(old.contains("2.27") && !old.contains('/'), "{old}");
        for shell in [format!("sh: {n}: not found"), format!("sh: line 1: {n}: cannot execute: required file not found"), format!("sh: {n}: No such file or directory")] {
            let other = plain(&shell);
            assert!(other.contains("glibc") && !other.contains('/'), "{other}");
        }
        let closed = format!("sh: 1: {n}: Permission denied");
        assert_eq!(plain(&closed), closed);
    }

    #[test]
    fn no_name_of_a_folder_is_read_as_a_command() {
        for name in ["", "/", "//", "bin", "~", "~/", "~x/bin", "/a'b", "/a\"b", "/$HOME", "/`id`", "/a\\b", "/a\nb", "/a!b", "-x"] {
            assert!(start(name).is_err() && put(name, 1).is_err(), "{name:?}");
        }
        let home = Home::new("odd");
        assert!(home.put("~/a b;c (d) *&|<>#~é/", PROGRAM, PROGRAM.len()).is_ok());
        assert_eq!(home.names("."), ["a b;c (d) *&|<>#~é"]);
    }

    #[test]
    fn what_a_login_prints_is_passed_over() {
        let said = format!("Welcome!\n{MARK}free HP-UX 9000/800\n");
        let found = looked(&said).unwrap();
        assert_eq!((found.place, found.is_like_here()), (Place::Free, false));
        assert_eq!(looked("Welcome!"), None);
        assert_eq!(was_put(&format!("hello\n{MARK}failed a\nb\n")), Some(Err("a\nb".into())));
        assert_eq!(was_put(&format!("{MARK}odd x")), None);
    }
}
