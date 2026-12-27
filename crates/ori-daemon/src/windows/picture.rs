//! The screen of a console whose window died, for the terminal that is read on in its place.
//!
//! The newer console never draws again what it shows, and the window that knew it is gone. So a
//! process that is there for nothing else reads the screen from the console, and is gone after it.
//! This one does not do that itself: it would end with the console, and all shells with it.
//!
//! How nothing is lost or there twice: the console is given a name before the screen is read and
//! another after, and both stand in what it prints. All that comes before the first goes to the
//! terminal as ever. If the second follows at once, nothing was printed while the screen was read.
//! Then the screen takes the place of what the terminal shows, and what comes after goes on from there. If
//! something stands in between, it goes to the terminal, and the screen is read again. The names
//! go to nobody. Lines that were printed since the window died and have left the screen stay above.

use ori_pty::Terminal;
use ori_pty::windows::screen::{self, Picture, ROUNDS, asked, names, printed};
use ori_vt::mode::Mode;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// Tells this program that it is the one that reads, and what.
const ASKED: &str = "ORI_SHELLS_SCREEN";

/// How long all of it may take, in milliseconds. Usually it takes some tens. Whoever wants the
/// shell waits for it that long, and nobody else does.
const MOST: u32 = 3_000;

/// What the process that reads has told so far.
#[derive(Default)]
struct Told {
    title: String,
    picture: Option<Picture>,
    failed: bool,
}

/// Where in the output of the console it is.
#[derive(Clone, Copy, PartialEq)]
enum At {
    /// Before the first name of a round.
    Before,
    /// After it. Whether nothing came since.
    Between(bool),
    /// After the last round, when the console gets its own name back.
    After,
    Over,
}

/// Passes on what a console prints, and puts its screen where it belongs.
pub struct Passing {
    mark: String,
    round: u32,
    at: At,
    /// What may be the beginning of a name.
    held: Vec<u8>,
    told: Arc<Mutex<Told>>,
    /// Hears whether a round was the last.
    enough: Sender<bool>,
    over: Option<Sender<()>>,
}

/// To wait for it, and to end it.
#[derive(Clone)]
pub struct Looks {
    pub passing: Arc<Mutex<Passing>>,
    /// Nobody waits twice.
    over: Arc<Mutex<Option<Receiver<()>>>>,
}

fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Looks {
    /// Begins to read the screen of a console. None where that does not help or cannot be.
    pub fn at(terminal: &Terminal) -> Option<Self> {
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let mark = format!("ori-{:x}-{:x}", std::process::id(), NUMBER.fetch_add(1, Ordering::Relaxed));
        // The console must not be held on to: it closes when nobody has it.
        let asked = asked(terminal, &mark)?;
        let ((passing, heard), (done, over)) = (Passing::new(mark), channel());
        let told = passing.told.clone();
        let passing = Passing { over: Some(done.clone()), ..passing };
        let ask = move || {
            if ask(&asked, &told, &heard).is_err() {
                lock(&told).failed = true;
                // There is nothing to wait for.
                let _ = done.send(());
            }
        };
        std::thread::Builder::new().name("look".into()).stack_size(128 << 10).spawn(ask).ok()?;
        Some(Self { passing: Arc::new(Mutex::new(passing)), over: Arc::new(Mutex::new(Some(over))) })
    }

    /// Waits until the screen is there, or will not come.
    pub fn wait(&self) {
        // It is an error once both that could say something are done.
        let _ = lock(&self.over).take().map(|over| over.recv_timeout(Duration::from_millis(MOST.into())));
    }

    /// Nothing more comes from the console. What was held back belongs to the text.
    pub fn end(self, screen: &mut ori_vt::Terminal) {
        lock(&self.passing).give_up(screen);
    }
}

/// Starts the process and goes through the rounds with it.
fn ask(asked: &str, told: &Mutex<Told>, enough: &Receiver<bool>) -> anyhow::Result<()> {
    const DETACHED: u32 = 0x8;
    // With the same words as this one, or it would be a window. If the file is gone or another
    // since an update, it does not start, says something else or finds that there is a daemon.
    let mut command = Command::new(std::env::current_exe()?);
    command.args(std::env::args_os().skip(1)).env(ASKED, asked).creation_flags(DETACHED);
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    screen::ends_within(&child, MOST)?;
    let done = talk(&mut child, told, enough);
    // It gives the console its name back, also if nobody talks with it any more.
    drop((child.stdin.take(), child.stdout.take()));
    child.wait()?;
    done
}

fn talk(child: &mut Child, told: &Mutex<Told>, enough: &Receiver<bool>) -> anyhow::Result<()> {
    let (Some(from), Some(to)) = (&mut child.stdout, &mut child.stdin) else { anyhow::bail!("nobody to talk with") };
    lock(told).title = screen::greeted(from)?;
    loop {
        lock(told).picture = Some(Picture::hear(from)?);
        // Only now may the second name come.
        to.write_all(&[1])?;
        let last = enough.recv_timeout(Duration::from_millis(MOST.into()))?;
        to.write_all(&[last.into()])?;
        if last {
            return Ok(());
        }
    }
}

/// Where that is in some bytes, or from where on they may be the beginning of it.
fn find(name: &[u8], bytes: &[u8]) -> Result<usize, usize> {
    if let Some(at) = bytes.windows(name.len()).position(|w| w == name) {
        return Ok(at);
    }
    let from = bytes.len().saturating_sub(name.len() - 1);
    Err((from..bytes.len()).find(|&n| name.starts_with(&bytes[n..])).unwrap_or(bytes.len()))
}

impl Passing {
    fn new(mark: String) -> (Self, Receiver<bool>) {
        let (enough, heard) = channel();
        (Self { mark, round: 0, at: At::Before, held: Vec::new(), told: Arc::default(), enough, over: None }, heard)
    }

    pub fn is_over(&self) -> bool {
        self.at == At::Over
    }

    fn give_up(&mut self, screen: &mut ori_vt::Terminal) {
        screen.advance(&std::mem::take(&mut self.held));
        self.at = At::Over;
        self.over = None;
    }

    pub fn pass(&mut self, bytes: &[u8], screen: &mut ori_vt::Terminal) {
        self.held.extend(bytes);
        loop {
            if self.at == At::Over || lock(&self.told).failed {
                return self.give_up(screen);
            }
            let name = match self.at {
                At::Before => names(&self.mark, self.round)[0].clone(),
                At::Between(_) => names(&self.mark, self.round)[1].clone(),
                _ => lock(&self.told).title.clone(),
            };
            let name = printed(&name);
            let found = find(&name, &self.held);
            let (Ok(text) | Err(text)) = found;
            screen.advance(&self.held[..text]);
            if let At::Between(quiet) = &mut self.at {
                *quiet &= text == 0;
            }
            self.held.drain(..text + if found.is_ok() { name.len() } else { 0 });
            if found.is_err() {
                return;
            }
            self.at = match self.at {
                At::Before => At::Between(true),
                At::Between(quiet) => {
                    let picture = lock(&self.told).picture.take();
                    let placed = quiet && picture.is_some_and(|p| place(&p, screen));
                    let last = placed || self.round + 1 == ROUNDS;
                    let _ = self.enough.send(last);
                    self.round += 1;
                    if last { At::After } else { At::Before }
                }
                _ => At::Over,
            };
        }
    }
}

/// Whether a sequence has begun and not ended. What is drawn now would go into it.
fn is_amid(screen: &mut ori_vt::Terminal) -> bool {
    let mut other = ori_vt::Terminal::new(screen.grid().size(), 0);
    other.go_on(&screen.again(0));
    // The first ends nothing but that letters join, and the second a sequence too.
    other.advance(b"\x0f");
    let before = other.again(0);
    other.advance(b"\x18");
    other.again(0) != before
}

/// Has a terminal show that screen. It has read all that was printed since its window died, on an
/// empty screen. Whatever left the real one since stays above. False if it cannot be now.
fn place(picture: &Picture, screen: &mut ori_vt::Terminal) -> bool {
    let size = screen.grid().size();
    if (size.rows, size.columns) != (picture.rows.into(), picture.columns.into()) || is_amid(screen) {
        return false;
    }
    let inserts = screen.mode(Mode::Insert);
    // Margins and the like would move what is drawn. A program that sets them fills the screen,
    // and draws it anew when the next window comes. Letters and pen are as they were after it.
    let mut drawn = b"\x1b[?6l\x1b[?69l\x1b[r\x1b7\x1b[4l\x1b(B\x0f\x1b[0\"q".to_vec();
    if !screen.is_alternate() {
        // The cursor is further down here by as many lines as have left the real screen and not
        // this one, which began at its top.
        let left = screen.cursor().row.saturating_sub(picture.row.into());
        drawn.extend(format!("\x1b[{};1H\x1b[m", size.rows).bytes().chain(std::iter::repeat_n(b'\n', left)));
    }
    drawn.extend(&picture.drawn);
    drawn.extend(b"\x1b8");
    drawn.extend(if inserts { &b"\x1b[4h"[..] } else { b"" });
    drawn.extend(format!("\x1b[{};{}H\x1b[?25{}", picture.row + 1, picture.column + 1, if picture.visible { 'h' } else { 'l' }).bytes());
    screen.advance(&drawn);
    true
}

/// Reads a screen and nothing else, if that is what this process was started for.
pub fn read_if_asked() -> Option<anyhow::Result<()>> {
    std::env::var(ASKED).ok().map(|asked| screen::read(&asked))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;

    const ROWS: u16 = 6;

    fn screen() -> ori_vt::Terminal {
        ori_vt::Terminal::new(Size { rows: ROWS.into(), columns: 20 }, 100)
    }

    fn text(screen: &ori_vt::Terminal) -> Vec<String> {
        let mut all: Vec<_> = screen.grid().numbers().map(|n| screen.grid().line(n).unwrap().text(0..20).trim_end().to_string()).collect();
        while all.last().is_some_and(String::is_empty) {
            all.pop();
        }
        all
    }

    /// The screen of a console after so many lines and a prompt.
    fn after(lines: usize) -> Picture {
        let mut real = screen();
        (0..lines).for_each(|n| real.advance(format!("n{n}\r\n").as_bytes()));
        real.advance(b"> ");
        let shown = (0..ROWS.into()).map(|row| format!("\x1b[{};1H\x1b[m\x1b[K{}", row + 1, real.grid().row(row).text(0..20).trim_end()));
        let at = real.cursor();
        Picture { rows: ROWS, columns: 20, row: at.row as u16, column: at.column as u16, visible: true, drawn: shown.collect::<String>().into_bytes() }
    }

    fn passing(picture: Picture) -> (Passing, Receiver<bool>) {
        let (passing, heard) = Passing::new("m".into());
        *lock(&passing.told) = Told { title: "own".into(), picture: Some(picture), failed: false };
        (passing, heard)
    }

    /// A window dies after so many of twelve lines, and the output comes in two pieces, cut anywhere.
    #[test]
    fn each_line_that_the_dead_window_did_not_have_is_there_once_wherever_it_died() {
        const LINES: usize = 12;
        for died in 0..=LINES {
            let mut all: Vec<u8> = (died..LINES).flat_map(|n| format!("n{n}\r\n").into_bytes()).collect();
            all.extend(b"> ");
            let [first, second] = names("m", 0);
            [first.as_str(), &second, "own"].iter().for_each(|name| all.extend(printed(name)));
            all.extend(b"typed");
            for cut in 0..=all.len() {
                let (mut passing, heard) = passing(after(LINES));
                let mut kept = screen();
                passing.pass(&all[..cut], &mut kept);
                passing.pass(&all[cut..], &mut kept);
                assert!(passing.is_over() && heard.try_recv().unwrap());
                let on_screen = LINES + 1 - ROWS as usize;
                let wanted: Vec<_> = (died.min(on_screen)..LINES).map(|n| format!("n{n}")).chain(["> typed".into()]).collect();
                assert_eq!(text(&kept), wanted, "died after {died}, cut at {cut}");
                assert_eq!(kept.title(), "", "a name went to the terminal");
            }
        }
    }

    #[test]
    fn a_screen_during_which_something_was_printed_is_not_shown_and_is_read_again() {
        let (mut passing, heard) = passing(after(3));
        let mut kept = screen();
        let [first, second] = names("m", 0).map(|n| printed(&n));
        passing.pass(&[&first[..], b"between", &second].concat(), &mut kept);
        assert_eq!((heard.try_recv(), text(&kept)), (Ok(false), vec!["between".to_string()]));
        lock(&passing.told).picture = Some(after(2));
        let [first, second] = names("m", 1).map(|n| printed(&n));
        passing.pass(&[first, second].concat(), &mut kept);
        assert_eq!((heard.try_recv(), text(&kept)), (Ok(true), ["n0", "n1", ">"].map(String::from).to_vec()));
    }

    #[test]
    fn a_program_that_never_pauses_has_all_that_it_printed_and_the_reading_ends() {
        let (mut passing, heard) = passing(after(3));
        let mut kept = screen();
        for round in 0..ROUNDS {
            let [first, second] = names("m", round).map(|n| printed(&n));
            passing.pass(&[&first[..], format!("r{round}\r\n").as_bytes(), &second].concat(), &mut kept);
            assert_eq!(heard.try_recv(), Ok(round + 1 == ROUNDS));
        }
        passing.pass(&printed("own"), &mut kept);
        assert!(passing.is_over());
        assert_eq!(text(&kept), ["r0", "r1", "r2", "r3", "r4"]);
    }

    #[test]
    fn what_is_held_back_is_there_if_the_reading_fails_or_ends() {
        let (mut passing, _heard) = passing(after(3));
        let mut kept = screen();
        passing.pass(b"text\x1b]0;m-", &mut kept);
        lock(&passing.told).failed = true;
        passing.pass(b"x\x07 on\x1b", &mut kept);
        assert!(passing.is_over());
        assert_eq!((text(&kept), kept.title()), (vec!["text on".to_string()], "m-x"));
        assert!(kept.again(0).ends_with(b"\x1b"));
    }

    #[test]
    fn a_screen_is_not_drawn_into_a_sequence_that_has_begun_or_at_another_size() {
        for (before, placed) in [(&b"\x1b[3"[..], false), (b"\x1b]2;na", false), (b"a", true), (b"\x1b[31m", true), (b"\x1b[1;4r\x1b[4h", true)] {
            let mut kept = screen();
            kept.advance(before);
            assert_eq!(place(&after(3), &mut kept), placed, "{before:?}");
        }
        assert!(!place(&Picture { rows: 9, ..after(3) }, &mut screen()));
    }

    #[test]
    fn how_the_terminal_was_set_stays_and_another_screen_is_drawn_where_it_is() {
        let mut kept = screen();
        kept.advance(b"\x1b[?1049h\x1b[?1002h\x1b[4h\x1b[>1u\x1b[31m");
        assert!(place(&after(3), &mut kept));
        assert!(kept.is_alternate() && kept.mode(Mode::MouseButton) && kept.mode(Mode::Insert) && kept.keyboard_flags() == 1);
        assert_eq!(text(&kept), ["n0", "n1", "n2", ">"]);
        assert_eq!((kept.cursor().row, kept.cursor().column), (3, 2));
    }
}
