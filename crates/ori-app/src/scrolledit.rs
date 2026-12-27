//! What a pane holds, opened in the person's own editor. The text goes there in a file that
//! only they can read, which is gone when the editor is. It is read a little at a time by a
//! thread of its own, so that neither the program nor the window waits for it.

use crate::app::{App, Signal};
use crate::commands::{Declared, Outcome, act};
use crate::links::Reading;
use crate::marks;
use crate::opening;
use crate::workspace::naming_pane;
use crate::{control, system};
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Right, Values};
use ori_mux::{ContentId, Place as Spot, WindowId};
use ori_pty::Spec;
use ori_vt::Terminal;
use ori_vt::grid::Grid;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;

/// Rows that are read before the terminal is let go of.
const ROWS: u64 = 512;
/// Rows of the scrollback that are wrapped anew at once, if they still wait for that.
const REWRAPPED: usize = 128;

/// An editor that ends sooner than this may have handed the file to a window that was open.
const SOON: Duration = Duration::from_secs(2);

const WHATS: [&str; 2] = ["all", "output"];

/// Text as it is read by people: what is blank at the end of a line, or after the last
/// one, is not there.
struct Plain<W> {
    to: W,
    /// Lines that ended and blanks since the last letter.
    lines: u64,
    blanks: usize,
    /// How many lines are written, with the one that is being written.
    count: u64,
}

impl<W: Write> Plain<W> {
    fn new(to: W) -> Self {
        Self { to, lines: 0, blanks: 0, count: 0 }
    }

    /// Adds a row, and says whether its line ends with it.
    fn row(&mut self, text: &str, ends: bool) -> io::Result<()> {
        let letters = text.trim_end_matches(' ');
        if !letters.is_empty() {
            for _ in 0..self.lines {
                self.to.write_all(b"\n")?;
            }
            write!(self.to, "{:1$}{letters}", "", self.blanks)?;
            self.count = self.count.max(1) + self.lines;
            (self.lines, self.blanks) = (0, 0);
        }
        self.blanks += text.len() - letters.len();
        if ends {
            self.lines += 1;
            self.blanks = 0;
        }
        Ok(())
    }

    /// The line that a row added now would be in.
    fn line(&self) -> u64 {
        self.count.max(1) + self.lines
    }

    /// Ends the last line, as editors expect. Gives how many there are.
    fn end(mut self) -> io::Result<u64> {
        if self.count > 0 {
            self.to.write_all(b"\n")?;
        }
        self.to.flush()?;
        Ok(self.count)
    }
}

/// Lends the terminal for a moment.
type Lend<'a> = &'a dyn Fn(&mut dyn FnMut(&mut Terminal));

/// Writes all that a terminal holds, and says in which line of that a row is. Without one,
/// it is the last. What is printed after this began is left out, or a flood would never end.
fn write(file: &mut File, lend: Lend, row: Option<u64>) -> io::Result<u64> {
    let ground = |t: &Terminal| (t.is_alternate(), t.grid().size().columns);
    'anew: loop {
        // Another width numbers the rows anew.
        file.set_len(0)?;
        file.rewind()?;
        let mut waits = true;
        while waits {
            lend(&mut |t| waits = t.rewrap_more(REWRAPPED));
        }
        let (mut begun, mut next, mut end) = (None, 0, 0);
        lend(&mut |t| (begun, next, end) = (Some(ground(t)), t.grid().numbers().start, t.grid().numbers().end));
        let (mut out, mut at) = (Plain::new(io::BufWriter::new(&mut *file)), None);
        let (mut text, mut rows) = (String::new(), Vec::new());
        while next < end {
            let mut same = true;
            text.clear();
            rows.clear();
            lend(&mut |t| {
                same = begun == Some(ground(t));
                let grid: &Grid = t.grid();
                // The oldest may have gone meanwhile, or the screen was cleared.
                next = next.max(grid.numbers().start);
                end = end.min(grid.numbers().end);
                for line in next..end.min(next + ROWS) {
                    grid.read(line, &mut text);
                    rows.push((line, text.len(), !grid.goes_on(line)));
                }
            });
            if !same {
                continue 'anew;
            }
            let mut from = 0;
            for &(line, to, ends) in &rows {
                if at.is_none() && row.is_some_and(|row| row <= line) {
                    at = Some(out.line());
                }
                out.row(&text[from..to], ends)?;
                (from, next) = (to, line + 1);
            }
            if rows.is_empty() {
                break;
            }
        }
        let count = out.end()?.max(1);
        return Ok(at.map_or(count, |at| at.min(count)));
    }
}

/// What a file is called. Each has a folder of its own, so that what an editor puts beside it
/// goes with it.
const NAME: &str = "scrollback.txt";

/// Takes a file away, with all that is in its folder.
fn forget(file: &Path) {
    if let Some(folder) = file.parent().filter(|_| file.ends_with(NAME)) {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// The files there are, and what each waits for.
#[derive(Default)]
pub struct Edited {
    /// Held for as long as the app runs, so that others leave its files alone.
    held: Option<File>,
    count: u64,
    /// Those of panes, with the time of their start if the program may hand the file over to
    /// another and end.
    panes: Vec<(ContentId, PathBuf, Option<Instant>)>,
    /// Those that go when the app ends.
    late: Vec<PathBuf>,
}

/// Where they are. Passwords may be in them, so it is where the system keeps what ends with
/// the session, which is in memory on most: no other user can look there, and nothing there
/// is backed up or sent to other machines.
fn folder(state: PathBuf) -> PathBuf {
    if cfg!(windows) { state } else { control::home() }.join("scrollback")
}

fn lock(folder: &Path, process: &str) -> PathBuf {
    folder.join(format!("{process}.lock"))
}

fn locked(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(false);
    system::keep_private(&mut options);
    let file = options.open(path)?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(io::ErrorKind::WouldBlock.into()),
        Err(TryLockError::Error(why)) => Err(why),
    }
}

/// Lets a lock go at once. Closing the file does not: a program that is being started has
/// it too, until it runs.
fn free(held: File) {
    let _ = held.unlock();
}

/// Takes away what an app left that did not end by itself, but for what is still open.
fn sweep(folder: &Path, open: impl Fn(&Path) -> bool) {
    let Ok(all) = std::fs::read_dir(folder) else { return };
    let own = std::process::id().to_string();
    let names: Vec<String> = all.flatten().filter_map(|f| f.file_name().into_string().ok()).collect();
    for name in &names {
        let Some((process, _)) = name.split_once('-') else { continue };
        let path = folder.join(name).join(NAME);
        if process != own && !open(&path) && let Ok(held) = locked(&lock(folder, process)) {
            forget(&path);
            free(held);
        }
    }
    for name in names.iter().filter_map(|n| n.strip_suffix(".lock")).filter(|n| *n != own) {
        if let Ok(held) = locked(&lock(folder, name)) {
            // Windows takes no file away that is open.
            free(held);
            let _ = std::fs::remove_file(lock(folder, name));
        }
    }
    // Unless something is left in it.
    let _ = std::fs::remove_dir(folder);
}

impl Edited {
    /// A new file, which nobody else can read.
    fn make(&mut self, folder: &Path) -> io::Result<(PathBuf, File)> {
        if cfg!(windows) {
            // It lies where the app keeps things, which nobody makes again.
            if !ori_config::file::folder(folder)? {
                return Err(io::ErrorKind::NotFound.into());
            }
        } else {
            folder.parent().map_or(Ok(()), ori_api::private)?;
            ori_api::private(folder)?;
        }
        let own = std::process::id().to_string();
        if self.held.is_none() {
            self.held = Some(locked(&lock(folder, &own))?);
        }
        self.count += 1;
        let path = folder.join(format!("{own}-{}", self.count)).join(NAME);
        // From a process that had the same number.
        forget(&path);
        ori_api::private(path.parent().unwrap_or(folder))?;
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        system::keep_private(&mut options);
        let file = options.open(&path)?;
        Ok((path, file))
    }

    /// Whether a pane has one open. It is nothing to come back to.
    pub fn is_in(&self, content: ContentId) -> bool {
        self.panes.iter().any(|p| p.0 == content)
    }

    /// Takes away those whose pane has gone.
    pub fn tidy(&mut self, lives: impl Fn(ContentId) -> bool) {
        for (_, path, since) in self.panes.extract_if(.., |p| !lives(p.0)) {
            if since.is_some_and(|s| s.elapsed() < SOON) {
                self.late.push(path);
            } else {
                forget(&path);
            }
        }
    }

    /// The program that runs in place of another one gets its file.
    pub fn passes(&mut self, from: ContentId, to: ContentId) {
        self.panes.iter_mut().filter(|p| p.0 == from).for_each(|p| p.0 = to);
    }

    /// The program of a pane runs on without us, and needs its file.
    pub fn let_go(&mut self, content: ContentId) {
        self.panes.retain(|p| p.0 != content);
    }

    /// Whether a command is about a file of ours.
    pub fn speaks(&self, command: &str, state: PathBuf) -> bool {
        command.contains(&*folder(state).to_string_lossy())
    }

    /// The program of a pane runs on from before, and has the file open that its command names.
    pub fn take_up(&mut self, content: ContentId, command: &str, state: PathBuf) {
        let folder = folder(state);
        let Some(from) = command.find(&*folder.to_string_lossy()) else { return };
        let name = command[from..].find(NAME).map(|to| PathBuf::from(&command[from..from + to + NAME.len()]));
        // Nothing but a folder of ours is ever taken away.
        let own = name.filter(|n| n.ends_with(NAME) && n.parent().and_then(Path::parent) == Some(&folder) && !n.components().any(|c| c.as_os_str() == "..") && n.is_file());
        self.panes.extend(own.map(|path| (content, path, None)));
    }

    /// The app ends, and with it the panes it still has.
    pub fn end(&mut self, state: PathBuf) {
        for path in self.panes.drain(..).map(|p| p.1).chain(self.late.drain(..)) {
            forget(&path);
        }
        if self.held.take().is_some() {
            let folder = folder(state);
            let _ = std::fs::remove_file(lock(&folder, &std::process::id().to_string()));
            let _ = std::fs::remove_dir(folder);
        }
    }
}

/// A file that is ready, and the line to begin at.
#[derive(Debug)]
pub struct Written {
    window: WindowId,
    path: PathBuf,
    line: Result<u64, String>,
    directory: Option<PathBuf>,
}

impl App {
    /// What a crash left goes, once it is known what is open again. Panes that nobody has
    /// looked at yet may still have one open.
    pub fn sweep_edited(&self) {
        let waits = |path: &Path| self.asleep.values().any(|w| w.command.contains(&*path.to_string_lossy()));
        sweep(&folder(self.settings.state()), |path| self.edited.panes.iter().any(|p| p.1 == path) || waits(path));
    }

    fn edit_scrollback(&mut self, at: usize, given: &Values) -> Result<Outcome> {
        let content = self.pane_meant(at, given)?.content;
        let pane = &self.consoles.get(&content).context("No program is running in the pane yet. Wait a moment and try again.")?.pane;
        let row = pane.with(|t| Some(pane.first_line(t)).filter(|first| *first < pane.latest(t)));
        let output = match given["what"].as_str() {
            Some("output") => {
                let last = pane.with(|t| marks::ran(t, pane.last_line(t) + 1).find_map(|r| r.text(t.grid(), marks::What::Output)));
                let Some(last) = last else { bail!(marks::UNTOLD) };
                Some(last)
            }
            _ => None,
        };
        let (lend, window, proxy) = (pane.lend(), self.windows[at].id, self.proxy.clone());
        // Where the editor finds what is named in the text.
        let near = self.hosts.of(content).is_none();
        let directory = self.consoles.get(&content).filter(|_| near).and_then(|c| c.whereabouts()).filter(|d| d.is_dir());
        let (path, mut file) = self.edited.make(&folder(self.settings.state())).context("Could not create a temporary file for the pane contents")?;
        let there = path.clone();
        let run = move || {
            let line = match output {
                Some(text) => file.write_all(text.trim_end_matches('\n').as_bytes()).and_then(|()| file.write_all(b"\n")).map(|()| 1),
                None => write(&mut file, &lend, row),
            };
            drop(file);
            let line = line.map_err(|e| format!("Could not write the pane contents to a temporary file: {e}"));
            if let Err(gone) = proxy.send_event(Signal::Scrollback(Written { window, path, line, directory }))
                && let Signal::Scrollback(written) = gone.0
            {
                forget(&written.path);
            }
        };
        if let Err(why) = std::thread::Builder::new().name("scrollback".into()).spawn(run) {
            forget(&there);
            return Err(why.into());
        }
        Ok(Outcome::DONE)
    }

    /// The file is ready for the editor.
    pub fn scrollback_written(&mut self, event_loop: &ActiveEventLoop, written: Written) {
        let path = written.path.clone();
        if let Err(problem) = self.show_scrollback(event_loop, written) {
            forget(&path);
            self.fail(format!("{problem:#}"));
        }
    }

    fn show_scrollback(&mut self, event_loop: &ActiveEventLoop, written: Written) -> Result<()> {
        let Written { window, path, line, directory } = written;
        let line = line.map_err(anyhow::Error::msg)?;
        let reading = Reading { path: path.display().to_string(), line: Some(line.min(u32::MAX as u64) as u32), column: None };
        let (command, windowed) = opening::editor(&self.settings.now.links.editor, &reading);
        if windowed {
            let at = self.windows.iter().position(|w| w.id == window).unwrap_or(usize::MAX);
            let (command, waits) = opening::waiting(command);
            let proxy = self.proxy.clone();
            if !waits {
                self.edited.late.push(path.clone());
            }
            return self.with_token(at, Box::new(move |token| {
                opening::start_and(command, token, move |problem| {
                    if waits {
                        forget(&path);
                    }
                    problem.into_iter().for_each(|p| drop(proxy.send_event(Signal::Failed(p))));
                })
            }));
        }
        let shown = self.session.window(window).context("Could not open the pane contents in the editor because the pane closed")?;
        let place = Spot::Bar(shown.id(), shown.tabs().len());
        let since = (!opening::stays(&command)).then(Instant::now);
        let spec = Spec { command, directory, ..self.options.spec.clone() };
        let pane = self.open(event_loop, place, &spec, None)?;
        let content = self.content(pane).context("Could not open the pane contents in the editor because the pane closed")?;
        self.edited.panes.push((content, path, since));
        Ok(())
    }
}

pub fn commands() -> [Declared; 1] {
    let given = naming_pane(ori_core::Schema::default()).with_default("what", Kind::choice(&WHATS), "all", "Use `all` for the entire scrollback, or `output` for the output of the latest visible command.");
    [act("scrollback.edit", "Open pane in text editor", "Edit", Effect::Risks, given.called(&["Open scrollback in text editor", "Open last command output in text editor"]), |app, _, at, given| app.edit_scrollback(at, given)).needs(&[Right::Screens, Right::Processes])]
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::grid::Size;
    use std::cell::RefCell;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("scrolledit-{name}-{}", std::process::id()));
            // Elsewhere the one above is made with it, for the person alone.
            std::fs::create_dir_all(if cfg!(windows) { path.join("own") } else { path.clone() }).unwrap();
            Self(path.join("own/scrollback"))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(self.0.ancestors().nth(2).unwrap());
        }
    }

    fn terminal(rows: usize, columns: usize, limit: usize, text: &str) -> Terminal {
        let mut t = Terminal::new(Size { rows, columns }, limit);
        t.advance(text.as_bytes());
        t
    }

    /// What is written of a terminal to which something happens at each look.
    fn read(name: &str, t: Terminal, row: Option<u64>, mut meanwhile: impl FnMut(&mut Terminal, usize)) -> (String, u64) {
        let folder = Folder::new(name);
        let (path, mut file) = Edited::default().make(&folder.0).unwrap();
        let all = RefCell::new((t, 0, &mut meanwhile));
        let lend = |look: &mut dyn FnMut(&mut Terminal)| {
            let (t, count, meanwhile) = &mut *all.borrow_mut();
            look(t);
            *count += 1;
            meanwhile(t, *count);
        };
        let line = write(&mut file, &lend, row).unwrap();
        (std::fs::read_to_string(path).unwrap(), line)
    }

    #[test]
    fn lines_are_as_they_were_printed() {
        let long = "a line that is longer than the pane is wide, with   blanks";
        let t = terminal(5, 10, 100, &format!("\r\nfirst   \r\n\r\n{long}\r\n     \r\n漢字漢字漢字\r\nlast\r\n\r\n   "));
        let (text, line) = read("lines", t, None, |_, _| ());
        assert_eq!(text, format!("\nfirst\n\n{long}\n\n漢字漢字漢字\nlast\n"));
        assert_eq!(line, 7);
        let (text, line) = read("nothing", terminal(5, 10, 100, ""), None, |_, _| ());
        assert_eq!((text.as_str(), line), ("", 1));
    }

    #[test]
    fn it_begins_with_the_oldest_line_and_ends_with_the_screen() {
        let numbered = |range: std::ops::Range<usize>| range.map(|n| format!("line {n}\n")).collect::<String>();
        let t = terminal(10, 20, 100_000, &numbered(0..3000).replace('\n', "\r\n"));
        let (text, line) = read("whole", t, Some(1234), |_, _| ());
        assert_eq!((text, line), (numbered(0..3000), 1235));
    }

    #[test]
    fn what_goes_on_meanwhile_neither_mixes_lines_nor_keeps_it_from_ending() {
        let numbers = |text: &str| text.lines().filter_map(|l| l.strip_prefix("line ")?.parse::<usize>().ok()).collect::<Vec<_>>();
        let output = |from: usize| (from..from + 700).map(|n| format!("line {n}\r\n")).collect::<String>();
        // The scrollback is full, and the oldest lines go while others are read.
        let t = terminal(10, 20, 2000, &(0..5).map(|n| output(n * 700)).collect::<String>());
        let (text, _) = read("flood", t, None, |t, n| t.advance(output((n + 4) * 700).as_bytes()));
        let all = numbers(&text);
        assert!(!all.is_empty() && all.len() == text.lines().count() && all.is_sorted() && *all.last().unwrap() < 10 * 700, "{}", all.len());
        // Another width in the middle of it.
        let t = terminal(10, 20, 100_000, &output(0).repeat(4));
        let (text, _) = read("width", t, None, |t, n| if n == 4 { t.resize(Size { rows: 10, columns: 5 }, (8, 16)) });
        assert_eq!(numbers(&text), (0..700).cycle().take(2800).collect::<Vec<_>>());
        // Another screen.
        let t = terminal(10, 20, 100_000, &output(0).repeat(4));
        let (text, _) = read("screen", t, None, |t, n| if n == 4 { t.advance(b"\x1b[?1049h\x1b[Hfull") });
        assert_eq!(text, "full\n");
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_read_it() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let folder = Folder::new("rights");
        let mut edited = Edited::default();
        let (path, _) = edited.make(&folder.0).unwrap();
        let rights = |path: &Path| std::fs::metadata(path).unwrap().mode() & 0o777;
        assert_eq!((rights(&folder.0), rights(&path)), (0o700, 0o600));
        // A link that somebody put there is not followed.
        let other = folder.0.join("other");
        std::fs::write(&other, "mine").unwrap();
        let next = folder.0.join(format!("{}-2", std::process::id()));
        std::fs::create_dir(&next).unwrap();
        symlink(&other, next.join(NAME)).unwrap();
        edited.make(&folder.0).unwrap().1.write_all(b"text").unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "mine");
        // Nor is a folder used that is open to others.
        std::fs::set_permissions(&folder.0, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(edited.make(&folder.0).is_err());
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_that_was_taken_away_is_not_made_again() {
        let folder = Folder::new("removed");
        let state = folder.0.parent().unwrap();
        std::fs::remove_dir_all(state).unwrap();
        assert!(Edited::default().make(&folder.0).is_err() && !state.exists());
    }

    #[test]
    fn a_file_goes_with_its_pane() {
        let folder = Folder::new("panes");
        let mut edited = Edited::default();
        let paths: Vec<_> = (0..4).map(|_| edited.make(&folder.0).unwrap().0).collect();
        let long_ago = Instant::now().checked_sub(2 * SOON);
        for (n, path) in paths.iter().enumerate() {
            edited.panes.push((ContentId(n as u64), path.clone(), if n == 2 { Some(Instant::now()) } else { long_ago }));
        }
        assert!(edited.is_in(ContentId(3)));
        edited.let_go(ContentId(3));
        edited.tidy(|c| c == ContentId(0));
        // One that ended at once may have left the file to a window of its own, and the last
        // one runs on elsewhere.
        assert_eq!(paths.iter().map(|p| p.exists()).collect::<Vec<_>>(), [true, false, true, true]);
        assert!(edited.is_in(ContentId(0)) && !edited.is_in(ContentId(3)));
        for path in edited.panes.drain(..).map(|p| p.1).chain(edited.late.drain(..)) {
            forget(&path);
        }
        assert!(paths[3].exists());
        // One that starts anew in its pane finds it, and has it alone.
        edited.panes.push((ContentId(5), paths[3].clone(), None));
        edited.passes(ContentId(5), ContentId(6));
        edited.tidy(|c| c == ContentId(6));
        assert!(paths[3].exists() && edited.is_in(ContentId(6)) && !edited.is_in(ContentId(5)));
        edited.let_go(ContentId(6));
        // What the editor put beside it goes too.
        edited.panes.push((ContentId(7), paths[3].clone(), None));
        std::fs::write(paths[3].with_file_name(".scrollback.txt.swp"), "text").unwrap();
        edited.tidy(|_| false);
        assert!(!paths[3].parent().unwrap().exists());
    }

    #[test]
    fn what_a_crash_left_is_swept_and_nothing_else() {
        let folder = Folder::new("sweep");
        let mut edited = Edited::default();
        let (own, _) = edited.make(&folder.0).unwrap();
        let put = |name: &str| {
            let path = folder.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "text").unwrap();
            path
        };
        // No process has such a number.
        let (dead, open) = (put("4999999999-1/scrollback.txt"), put("4999999999-2/scrollback.txt"));
        let (other, alive) = (put("notes.md"), put("4999999998-1/scrollback.txt"));
        let held = locked(&lock(&folder.0, "4999999998")).unwrap();
        sweep(&folder.0, |path| path == open);
        assert_eq!([&own, &dead, &open, &other, &alive].map(|p| p.exists()), [true, false, true, true, true]);
        // As a program has it that is just being started.
        let _shared = held.try_clone().unwrap();
        free(held);
        sweep(&folder.0, |_| false);
        assert_eq!([&own, &open, &other, &alive].map(|p| p.exists()), [true, false, true, false]);
    }

    #[test]
    fn a_command_can_name_no_other_file_than_one_of_ours() {
        let state = Folder::new("back");
        let folder = folder(state.0.clone());
        let mut edited = Edited::default();
        assert!(!edited.speaks("vi notes.txt", state.0.clone()));
        for bad in ["4999999997-1/../../scrollback.txt", "scrollback.txt", "4999999997-1/other.txt", "4999999997-9/scrollback.txt"] {
            let command = format!("vi +3 {}/{bad}", folder.display());
            assert!(edited.speaks(&command, state.0.clone()), "it is not offered again");
            edited.take_up(ContentId(1), &command, state.0.clone());
            assert!(!edited.is_in(ContentId(1)), "{bad}");
        }
    }
}
