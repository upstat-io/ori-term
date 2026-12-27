//! How windows and the daemon reach each other on Windows: by a named pipe. The console stays
//! with the daemon. A window gets copies of the ends that are read from and typed into, which it
//! fetches itself: so a program can never get what belongs to one with more rights.

mod picture;

pub use picture::{Looks, Passing, read_if_asked};
/// The last consoles still have to end, which only this process sees to.
pub use ori_pty::windows::until_closed;
pub use ori_pty::windows::{pipe::Line, shared::Note, variables};

use anyhow::{Context, Result, bail};
use ori_pty::windows::{Event, hush_own_streams, keep_own_streams, pipe};
use ori_pty::{Size, Terminal};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsHandle, AsRawHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;

/// What is handed over must stay open until a window has fetched it, and only the daemon can
/// tell a console of its size.
pub const FETCHES: bool = true;

/// The console of the system draws its whole screen whenever it is told of its size, for whoever
/// reads next. It must not be told of another one in between: it would move its lines for a screen
/// that nobody shows, and what it draws then would cover lines that are in no history yet.
pub fn set_aside(_: &Terminal, size: Size) -> Result<Size> {
    Ok(size)
}

/// What was printed since a window died, for the next one.
pub fn after_a_death(screen: &mut ori_vt::Terminal, most: usize) -> Vec<u8> {
    let grid = screen.grid();
    if grid.numbers().any(|n| grid.line(n).is_some_and(|l| l.used() > 0)) {
        return screen.again(most);
    }
    // The screen of the newer one would be here, so this is the system's or shows nothing. That
    // one draws again what was shown last. If the next window still knows those lines, that
    // goes over them, as long as an empty screen has not moved them up.
    screen.manner()
}

/// Pipes are in no folder, and are let in by who asks. What is in this one keeps two windows
/// from starting a daemon at once.
pub fn private(socket: &Path) -> Result<()> {
    Ok(std::fs::create_dir_all(socket.parent().context("the socket has no folder")?)?)
}

const BEGIN: &str = "ori-shells-";

/// What the names of all daemons of these settings and this person end with.
fn ending(socket: &Path, user: &str) -> String {
    // Two ways to write one path must not give two daemons.
    let path = socket.to_string_lossy().to_lowercase().replace('/', "\\");
    let mixed = path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |mixed, byte| (mixed ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    format!("-{mixed:016x}-{user}")
}

/// Each desktop has a daemon of its own, as what one starts cannot open a window on another,
/// and so have programs with more rights.
pub fn name(socket: &Path) -> Result<String> {
    let own = pipe::Who::own()?;
    Ok(format!(r"\\.\pipe\{BEGIN}{}-{:x}{}", own.session, own.level, ending(socket, &own.user)))
}

pub fn connect(socket: &Path) -> Result<Line> {
    Ok(Line::connect(&name(socket)?)?)
}

/// Lines to the other daemons of this person that let this program in.
pub fn others(socket: &Path) -> Result<Vec<Line>> {
    let (own, ending) = (name(socket)?, ending(socket, &pipe::Who::own()?.user));
    let all = std::fs::read_dir(r"\\.\pipe\")?.flatten().map(|e| e.file_name().to_string_lossy().into_owned());
    let named = all.filter(|n| n.starts_with(BEGIN) && n.ends_with(&ending)).map(|n| format!(r"\\.\pipe\{n}"));
    Ok(named.filter(|n| *n != own).filter_map(|n| Line::connect_to_any_level(&n).ok()).collect())
}

/// The system has seen to it that it is this person.
pub fn may_come(_: &Line) -> bool {
    true
}

/// The same looked at once more, with the rights of who asks, which are known only now.
pub fn may_ask(line: &Line) -> bool {
    line.is_ours()
}

pub struct Listener {
    listener: pipe::Listener,
    woken: Arc<Event>,
}

/// Has the one who waits for windows look whether anything is left to do.
pub struct Waker(Arc<Event>);

impl Waker {
    pub fn wake(&self) {
        self.0.set();
    }
}

impl Listener {
    pub fn bind(path: &Path) -> Result<(Self, Waker)> {
        let name = name(path)?;
        let listener = pipe::Listener::bind(&name).with_context(|| format!("listening at {name}"))?;
        let woken = Arc::new(Event::new()?);
        Ok((Self { listener, woken: woken.clone() }, Waker(woken)))
    }

    /// The next that comes. None if it was woken instead, or if they did not stay.
    pub fn next(&self) -> Result<Option<Line>> {
        Ok(self.listener.next(&self.woken)?)
    }

    /// Nobody finds it from here on.
    pub fn end(self) {}
}

/// Numbers of what is handed over, before each message.
const HANDED: usize = 3 * 8;

/// Sends a message, after the numbers by which what is handed over can be fetched.
pub fn put(line: &Line, frame: &[u8], handed: Option<&(Terminal, Note)>) -> Result<()> {
    let numbers = handed.map_or([0; 3], |(terminal, note)| {
        let [output, input] = terminal.ends();
        [output, input, note.as_handle()].map(|h| h.as_raw_handle() as usize as u64)
    });
    let whole: Vec<u8> = numbers.iter().flat_map(|n| n.to_le_bytes()).chain(frame.iter().copied()).collect();
    Ok((&mut &*line).write_all(&whole)?)
}

/// Reads how a message begins, and fetches what was handed over. `None` once the other side has
/// left.
pub fn head(line: &Line, begin: &mut [u8]) -> Result<Option<Option<(Terminal, Note)>>> {
    let mut numbers = [0; HANDED];
    if (&mut &*line).read(&mut numbers[..1])? == 0 {
        return Ok(None);
    }
    (&mut &*line).read_exact(&mut numbers[1..])?;
    (&mut &*line).read_exact(begin)?;
    let mut fetched = Vec::new();
    for number in numbers.chunks_exact(8).map(|n| u64::from_le_bytes(n.try_into().unwrap_or_default())).filter(|n| *n != 0) {
        fetched.push(line.fetch(number)?);
    }
    let mut fetched = fetched.into_iter();
    let (Some(output), Some(input), Some(note)) = (fetched.next(), fetched.next(), fetched.next()) else { return Ok(Some(None)) };
    // Whoever has the console knows its size.
    let terminal = Terminal::given(output, input, Size { rows: 24, columns: 80, width: 0, height: 0 })?;
    Ok(Some(Some((terminal, Note::given(note)?))))
}

pub fn note(_: &Path, _: u64) -> Result<Note> {
    Ok(Note::new()?)
}

/// A variable or its name, which need not be text, as it goes over the line.
pub fn bytes(word: &OsStr) -> Vec<u8> {
    word.encode_wide().flat_map(u16::to_le_bytes).collect()
}

pub fn word(bytes: &[u8]) -> OsString {
    OsString::from_wide(&bytes.chunks_exact(2).map(|two| u16::from_le_bytes([two[0], two[1]])).collect::<Vec<_>>())
}

/// Starts the daemon without a console. Where a whole group of processes is ended together, as
/// after a login from another machine, it leaves the group if it may.
///
/// It gets no process group of its own: the first process of one ignores Ctrl+C, and so would
/// all shells that it starts, and their programs.
pub fn spawn(mut command: Command) -> std::io::Result<Child> {
    const DETACHED: u32 = 0x8;
    const AWAY: u32 = 0x0100_0000;
    const NOT_ALLOWED: i32 = 5;
    keep_own_streams();
    match command.creation_flags(DETACHED | AWAY).spawn() {
        Err(why) if why.raw_os_error() == Some(NOT_ALLOWED) => command.creation_flags(DETACHED).spawn(),
        other => other,
    }
}

/// Leaves the folder this process was started in, which could not be deleted otherwise.
pub fn leave() -> Result<()> {
    let system = std::env::var_os("SystemRoot").map(PathBuf::from).filter(|d| d.is_absolute());
    match system {
        Some(system) => Ok(std::env::set_current_dir(system)?),
        None => bail!("the system has no folder"),
    }
}

/// Lets go of whoever waited for the first words.
pub fn hush() -> Result<()> {
    Ok(hush_own_streams()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> ori_vt::Terminal {
        ori_vt::Terminal::new(ori_vt::grid::Size { rows: 24, columns: 80 }, 1000)
    }

    fn lines(numbers: std::ops::RangeInclusive<u32>, end: &str) -> String {
        numbers.map(|n| format!("n{n}.{end}")).collect()
    }

    /// What a console was seen to print that is told of its size after so many lines: all that
    /// is on its screen, and then it goes on.
    fn drawn(last: u32) -> String {
        let shown = lines(last.saturating_sub(22).max(1)..=last, "\x1b[K\r\n");
        format!("\x1b[?25l\x1b[H{shown}\x1b[K\x1b[?25h")
    }

    fn numbers(screen: &ori_vt::Terminal) -> Vec<u32> {
        let all = screen.grid().numbers().filter_map(|n| screen.grid().line(n));
        all.filter_map(|l| l.text(0..80).trim().strip_prefix('n')?.strip_suffix('.')?.parse().ok()).collect()
    }

    /// A window dies after so many lines. The daemon reads on for some, and then there is a next
    /// window.
    #[test]
    fn no_line_is_lost_wherever_a_window_dies_and_the_next_one_begins() {
        const LAST: u32 = 60;
        let mut wrong = Vec::new();
        for died in [1, 5, 22, 23, 24, 40, LAST] {
            let known = lines(1..=died, "\r\n");
            let meanwhile = lines(died + 1..=LAST, "\r\n");
            for till in died..=LAST {
                let now = lines(died + 1..=till, "\r\n");
                let mut kept = screen();
                kept.advance(now.as_bytes());
                let mut next = screen();
                next.print_again(known.as_bytes());
                next.go_on(&after_a_death(&mut kept, 1000));
                // What came before the console heard of it.
                let later = &meanwhile[now.len()..];
                next.advance(format!("{later}{}{}", drawn(LAST), lines(LAST + 1..=LAST + 40, "\r\n")).as_bytes());
                let seen = numbers(&next);
                let (missing, twice) = ((1..=LAST + 40).filter(|n| !seen.contains(n)).count(), seen.windows(2).filter(|w| w[1] <= w[0]).count());
                // What is printed in between moves the screen up, and part of it is drawn again.
                let moved = usize::from(till > died);
                if missing > 0 || twice > moved || seen.len() > (LAST + 40) as usize + moved * 23 {
                    wrong.push((died, till, missing, twice, seen.len()));
                }
            }
        }
        assert!(wrong.is_empty(), "died after, taken up after, missing, steps back, seen: {wrong:?}");
    }
}
