//! What others are given by the system or hand to it: plain values that say what a system can do.

use super::News;
use anyhow::{Context, Result};
use ori_vt::unseen::is_unseen;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;

/// Tells what the system says, from any thread. False once nobody hears it.
pub type Tell = Arc<dyn Fn(News) -> bool + Send + Sync>;

/// A font as a desktop names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    pub family: String,
    /// From 1 to 1000, where 400 is regular.
    pub weight: f32,
}

/// How a window comes up at first. Not every system lets others ask for it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Shown {
    pub minimized: bool,
    pub maximized: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notified {
    /// On a button, if one is named. The token lets a window come forward.
    Clicked { key: u64, button: Option<usize>, token: Option<String> },
    Ended { key: u64 },
}

/// Enough for tones up to C8, and little to hand over.
pub const RATE: u32 = 22_050;

#[derive(Debug, PartialEq)]
pub enum Sound {
    File(PathBuf),
    /// One channel, of [`RATE`].
    Samples(Vec<i16>),
}

/// As a file, for systems that play nothing else.
#[cfg(any(test, not(target_os = "linux")))]
pub fn wave(samples: &[i16]) -> Vec<u8> {
    let long = 2 * samples.len() as u32;
    let mut out = [b"RIFF", &(36 + long).to_le_bytes()[..], b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes()].concat();
    out.extend([RATE.to_le_bytes(), (2 * RATE).to_le_bytes()].concat());
    out.extend([2u16.to_le_bytes(), 16u16.to_le_bytes()].concat());
    out.extend([&b"data"[..], &long.to_le_bytes()].concat());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

/// The most that is read from the clipboard at once, on every system.
pub const MOST: usize = 64 << 20;

/// The person's own folder. Some services start programs without naming it, and then the account
/// tells it.
pub fn home() -> Option<PathBuf> {
    home_of(|name| std::env::var_os(name), std::env::home_dir)
}

/// One that is no whole path is none, or it would be looked for wherever the app was started.
fn home_of(set: impl Fn(&str) -> Option<OsString>, account: impl Fn() -> Option<PathBuf>) -> Option<PathBuf> {
    let whole = |path: PathBuf| Some(path).filter(|p| p.is_absolute());
    ["HOME", "USERPROFILE"].iter().find_map(|name| whole(set(name)?.into())).or_else(|| whole(account()?))
}

/// What the desktop gave for a click, with which another program may come before us.
pub type Token = Option<String>;

/// Where a program finds its token, on Wayland and on X11.
pub const TOKENS: [&str; 2] = ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"];

/// Starts a program that lives on without us. What it was given is told if it fails.
pub fn set_off(words: Vec<String>, token: Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    set_off_and(words, token, |problem| {
        if let Some(problem) = problem {
            failed(problem);
        }
    })
}

/// The same, and tells when it has ended, with what was wrong if anything.
pub fn set_off_and(words: Vec<String>, token: Token, ended: impl FnOnce(Option<String>) + Send + 'static) -> Result<()> {
    let (name, rest) = words.split_first().context("Cannot open this link: no program is set to open it")?;
    let mut command = ori_pty::program(name);
    command.args(rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // Ours is used up, and it is for us alone which drivers we load.
    for name in TOKENS.into_iter().chain(crate::drivers::chosen()) {
        command.env_remove(name);
    }
    if let Some(token) = token {
        command.envs(TOKENS.map(|name| (name, token.as_str())));
    }
    let mut child = command.spawn().with_context(|| format!("Could not start program \"{name}\""))?;
    let name = name.clone();
    // Waited for, or it would stay in the list of processes for as long as we run.
    std::thread::Builder::new().name("opened".into()).spawn(move || {
        let failed = child.wait().ok().filter(|code| !code.success());
        ended(failed.map(|code| format!("Could not open the link: {name} failed (error code {code})")));
    })?;
    Ok(())
}

/// Logical pixels. On a Mac it is as tall as the title bar in which the system puts
/// its buttons.
pub const BAR: f64 = if cfg!(target_os = "macos") { 38.0 } else { 36.0 };

/// Who draws the buttons that close, minimize and maximize the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Buttons {
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    Ours { maximized: bool },
    /// The system does, over the ends of the bar, which are left free.
    Native { left: f64, right: f64 },
}

/// A shell of the system, or a system within it that has one.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub title: String,
    /// What tells it from others of that name.
    pub detail: String,
    pub command: Vec<String>,
}

/// A name longer than this is there to push something else out of sight.
const LONGEST: usize = 60;

/// A path longer than this would leave the name beside it too little room.
const LONGEST_PATH: usize = 40;

/// A name from outside as it can be shown: with nothing in it that does not show, or that
/// turns the letters around.
pub fn shown(name: &str) -> String {
    name.chars().filter(|c| !is_unseen(*c)).take(LONGEST).collect()
}

/// A path as it can be shown. The end of a long one tells it from others.
pub fn shown_path(path: &str) -> String {
    let long = path.chars().count().saturating_sub(LONGEST_PATH);
    if long == 0 { shown(path) } else { format!("…{}", shown(&path.chars().skip(long + 1).collect::<String>())) }
}

/// Whether what is behind a window shows through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    Yes,
    /// It would if the window were opened now.
    Anew,
    No,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_home_that_is_no_whole_path_is_none() {
        let whole = if cfg!(windows) { r"C:\Users\me" } else { "/home/me" };
        let home = |set: Option<&str>, account: Option<&str>| home_of(|name| set.filter(|_| name == "HOME").map(OsString::from), || account.map(PathBuf::from));
        assert_eq!(home(Some(whole), None), Some(whole.into()));
        for odd in [None, Some(""), Some("."), Some("me")] {
            assert_eq!(home(odd, Some(whole)), Some(whole.into()), "{odd:?}");
            assert_eq!(home(odd, odd), None, "{odd:?}");
        }
    }

    #[test]
    fn a_name_from_outside_is_shown_without_what_does_not_show() {
        assert_eq!(shown("Ub\u{202e}un\ntu\u{1b}[31m\u{200b}"), "Ubuntu[31m");
        assert_eq!(shown(&"x".repeat(500)).len(), LONGEST);
        let long = shown_path(&format!("/{}/2022/Tools", "x".repeat(80)));
        assert!(long.starts_with('…') && long.ends_with("/2022/Tools") && long.chars().count() == LONGEST_PATH, "{long}");
        assert_eq!(shown_path("/bin/fish"), "/bin/fish");
    }

    #[test]
    fn a_wave_is_as_long_as_it_says() {
        let wave = wave(&[1, -2]);
        let number = |at: usize| u32::from_le_bytes(wave[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((wave.len(), number(4), number(24), number(40)), (48, 40, RATE as usize, 4));
        assert_eq!((&wave[36..40], &wave[44..]), (&b"data"[..], &[1, 0, 254, 255][..]));
    }
}
