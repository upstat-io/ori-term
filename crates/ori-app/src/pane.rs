//! A running program with the terminal it draws on.

use crate::fair::Fair;
use crate::find::Case;
use crate::finding::{BITE, BITES, Finding, Wanted};
use crate::given;
use crate::highlights::Highlights;
use crate::marks;
use crate::picking::Picking;
use crate::selecting::Caret;
use crate::opening::Over;
use crate::select::{self, Place, Selection};
use crate::transfer::Transfers;
use crate::theme::{Found, Theme};
use crate::tmux::Line;
use anyhow::Result;
use ori_daemon::state_of;
use ori_pty::{give_back, Clears, Full, HearOn, Host, Question, Sink, Source, Spec, State, Writer};
use ori_tmux::{Link, Talk};
use ori_render::folds::Folds;
use ori_render::screen::{Cursor, CursorLook, Screen, View};
use crate::outgoing::Outgoing;
use ori_vt::graphics::MOST_HELD;
use ori_vt::grid::Size;
use ori_vt::mode::Mode;
use ori_vt::palette::{Rgb, Slot, Style};
use ori_vt::terminal::{CursorShape, UsualCursor};
use ori_vt::{Event, Terminal};
use std::borrow::Cow;
use std::cell::Cell;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

static REGROUPED: AtomicU64 = AtomicU64::new(0);

/// How often panes began or ceased to show the program of another, or another came to answer it.
/// Whoever reads this first and then the panes misses nothing: a later change raises it again.
pub fn regrouped() -> u64 {
    REGROUPED.load(Ordering::Acquire)
}

/// To be called once the new state can be read.
fn regroup() {
    REGROUPED.fetch_add(1, Ordering::Release);
}

/// Tells the main thread to look at a pane. Called from other threads.
pub trait Wake: Fn(News) + Clone + Send + 'static {}
impl<F: Fn(News) + Clone + Send + 'static> Wake for F {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    Output,
    Exited(u32),
    /// tmux, which was started in it, has something to say.
    Tmux,
}

struct Shared {
    terminal: Fair<Terminal>,
    /// Output has come since it was last drawn. Only the first of it wakes the
    /// main thread, so it wakes no more often than the screen is drawn.
    fresh: AtomicBool,
    /// Nobody looks at the output, only at events.
    unseen: AtomicBool,
    /// A thread wraps the scrollback at another width.
    rewrapping: AtomicBool,
    tmux: Arc<Line>,
    /// What programs reported while another who shows the same does what they want.
    kept: Mutex<Vec<Event>>,
    /// What its programs send or ask for, as long as the pane is there.
    files: Weak<Transfers>,
    /// The size that all have who show it, while others do. Changed with the terminal in hand.
    common: AtomicU32,
    /// Programs are answered here, and what they want is done here. With several who show the
    /// same exactly one does.
    acts: AtomicBool,
    /// The width and height of a cell, in pixels.
    cell: AtomicU32,
    /// Whoever keeps its program takes a state of any length.
    parts: AtomicBool,
    /// How many lines of scrollback it may have.
    history: AtomicUsize,
    /// A console of Windows leaves all to the terminal, and asks it where the cursor is even while
    /// tmux speaks.
    asked: AtomicBool,
    /// Last, so that it goes after the terminal.
    _pages: GiveBack,
}

/// Returns freed memory to the system when it is dropped, or closing tabs would seem to leak.
struct GiveBack;

impl Drop for GiveBack {
    fn drop(&mut self) {
        give_back();
    }
}

/// Tells when so many lines went that their memory is worth giving back. As many have to come
/// before that is so again, so a program that clears without end does not have it done each time.
#[derive(Default)]
struct Shed {
    /// The most lines there were since.
    most: usize,
    due: bool,
}

impl Shed {
    const MANY: usize = 5_000;

    fn follow(&mut self, lines: usize) {
        self.most = self.most.max(lines);
        if self.most - lines >= Self::MANY {
            (self.most, self.due) = (lines, true);
        }
    }
}

impl Shared {
    fn set_cell(&self, (width, height): (u16, u16)) {
        self.cell.store(u32::from(width) << 16 | u32::from(height), Ordering::Relaxed);
    }

    fn cell(&self) -> (u16, u16) {
        let both = self.cell.load(Ordering::Relaxed);
        ((both >> 16) as u16, both as u16)
    }

    fn acts(&self) -> bool {
        self.acts.load(Ordering::Acquire)
    }

    /// Puts what was reported aside, and leaves out what is for another to do. It is decided
    /// here and not where it is looked at, as that may be after another took over.
    fn keep(&self, events: Vec<Event>, acts: bool) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend(events.into_iter().filter(|event| acts || !is_deed(event)));
        let over = kept.len().saturating_sub(MOST_KEPT);
        kept.drain(..over);
    }

    /// Says whether it was another.
    fn set_common(&self, size: Option<Size>) -> bool {
        let new = size.map_or(0, |s| (s.columns as u32) << 16 | s.rows as u32);
        let changed = self.common.swap(new, Ordering::AcqRel) != new;
        if changed {
            regroup();
        }
        changed
    }

    /// No terminal has no columns.
    fn common(&self) -> Option<(u16, u16)> {
        let both = self.common.load(Ordering::Acquire);
        (both != 0).then_some(((both >> 16) as u16, both as u16))
    }

    /// Wraps the scrollback at another width, for one who has the time for it.
    fn rewrap(&self) {
        loop {
            let mut terminal = self.terminal.lock();
            if !terminal.rewrap_more(REWRAPPED) {
                // Under the lock, so that the next change of size sees it.
                return self.rewrapping.store(false, Ordering::Release);
            }
        }
    }

    /// Has a thread of its own wrap what a change of size left waiting. It then ends. Whoever
    /// changes the size calls this before letting go of the terminal, or the lines stay out of reach.
    fn rewrap_behind(self: &Arc<Self>, terminal: &mut Terminal) {
        if terminal.rewrap_more(0) && !self.rewrapping.swap(true, Ordering::AcqRel) {
            let shared = self.clone();
            if std::thread::Builder::new().name("rewrap".into()).spawn(move || shared.rewrap()).is_err() {
                while terminal.rewrap_more(usize::MAX) {}
                self.rewrapping.store(false, Ordering::Release);
            }
        }
    }
}

/// The most reports that are kept for one who does not look.
const MOST_KEPT: usize = 4096;

/// Whether an event wants something of the desktop or an answer, and not only says how things are.
fn is_deed(event: &Event) -> bool {
    matches!(event, Event::Bell(_) | Event::Music(_) | Event::Notify(_) | Event::NoticeClosed(_) | Event::NoticesAsked(_) | Event::ClipboardWrite { .. } | Event::ClipboardRead { .. } | Event::Clip(_) | Event::Drag(_) | Event::Wish(_))
}

struct Reader<W> {
    shared: Arc<Shared>,
    writer: Writer,
    wake: W,
    /// Bytes to take at once.
    slice: usize,
    /// While tmux speaks here, which goes on elsewhere.
    link: Option<Link>,
    shed: Shed,
}

/// Few bytes can ask for much work. The main thread must not wait for it, so the
/// terminal is let go of in between, sooner when the last slice took long.
const SLICE: std::ops::RangeInclusive<usize> = 64..=4096;
const LONG: Duration = Duration::from_millis(1);
/// Rows to wrap anew before it is let go of: well under a millisecond's work.
const REWRAPPED: usize = 128;

impl<W: Wake> Reader<W> {
    /// Has the terminal take the bytes. Says how many it took if those after them are not for it.
    fn print(&mut self, bytes: &[u8], events: &mut bool) -> Option<usize> {
        let mut rest = bytes;
        while !rest.is_empty() {
            let begun = Instant::now();
            let (mut replies, mut work, handed_over) = {
                let mut terminal = self.shared.terminal.lock();
                let taken = terminal.advance_some(&rest[..self.slice.min(rest.len())]);
                rest = &rest[taken..];
                // The other screen has none, and lines that wait to be wrapped anew are not gone.
                if !terminal.is_alternate() && !self.shared.rewrapping.load(Ordering::Relaxed) {
                    self.shed.follow(terminal.grid().scrollback());
                }
                // Its owner has to hear how it is set, seen or not. Whether that is another way than
                // before is asked once for all that came until somebody looks.
                *events |= terminal.has_events() | terminal.manner_may_differ();
                (terminal.take_replies(), terminal.take_work(), terminal.take_handed_over())
            };
            let held = begun.elapsed();
            while let Some(long) = work {
                let done = long.run();
                let mut terminal = self.shared.terminal.lock();
                terminal.finish(done);
                *events |= terminal.has_events();
                replies.append(&mut terminal.take_replies());
                work = terminal.take_work();
            }
            if self.shared.acts() {
                if !replies.is_empty() {
                    self.writer.answer(replies);
                }
            } else if *events {
                let reported = self.shared.terminal.lock().take_events();
                self.shared.keep(reported, false);
            }
            if handed_over {
                return Some(bytes.len() - rest.len());
            }
            let slice = if held > LONG { self.slice / 4 } else { self.slice * 2 };
            self.slice = slice.clamp(*SLICE.start(), *SLICE.end());
        }
        None
    }

    fn talk(&self, with: impl FnOnce((u16, u16), usize) -> Talk) -> Link {
        let (size, history) = (self.shared.terminal.lock().grid().size(), self.shared.history.load(Ordering::Relaxed));
        let wake = self.wake.clone();
        self.shared.tmux.begin(with((size.columns as u16, size.rows as u16), history), self.writer.clone(), move || wake(News::Tmux))
    }
}

impl<W: Wake> Sink for Reader<W> {
    fn output(&mut self, bytes: &[u8]) {
        let (mut now, mut events) = (Cow::Borrowed(bytes), false);
        // A few bytes can call for much that was left in the terminal. The limit on that is for
        // each read, so without this the pane would soon print none of it any more.
        self.shared.terminal.lock().begin_read();
        loop {
            if let Some(link) = &self.link {
                let cursor = self.shared.asked.load(Ordering::Relaxed).then(|| self.shared.terminal.lock().cursor());
                let Some(rest) = link.feed_through(&now, cursor.map(|c| (c.row, c.column))) else { break };
                self.link = None;
                self.shared.tmux.end();
                now = rest.into();
            }
            let Some(taken) = self.print(&now, &mut events) else { break };
            now = now[taken..].to_vec().into();
            self.link = Some(self.talk(Talk::new));
        }
        let of_note = events || self.link.is_none() && !self.shared.unseen.load(Ordering::Acquire);
        if of_note && (!self.shared.fresh.swap(true, Ordering::AcqRel) || events) {
            (self.wake)(News::Output);
        }
        // Last, so that nobody waits for it to see what was printed.
        if std::mem::take(&mut self.shed.due) {
            give_back();
        }
    }

    fn exited(&mut self, code: u32) {
        (self.wake)(News::Exited(code));
    }

    fn state(&mut self) -> Option<Vec<u8>> {
        // What tmux says goes to one, who asked for it.
        if self.link.is_some() {
            return None;
        }
        let mut terminal = self.shared.terminal.lock();
        let state = state_of(&mut terminal, self.shared.parts.load(Ordering::Relaxed));
        let changed = self.shared.set_common(Some(terminal.grid().size()));
        drop(terminal);
        if changed {
            self.tell();
        }
        Some(state)
    }

    fn again(&mut self, state: State) {
        let mut terminal = self.shared.terminal.lock();
        terminal.resize(grid_size(state.size), self.shared.cell());
        // What it holds is a part of what comes now, and would stand there twice.
        terminal.advance(b"\x1bc\x1b[3J");
        terminal.go_on(state.bytes);
        self.shared.set_common(Some(terminal.grid().size()));
        drop(terminal);
        self.tell();
    }

    fn resized(&mut self, size: ori_pty::Size) {
        let mut terminal = self.shared.terminal.lock();
        terminal.resize(grid_size(size), self.shared.cell());
        self.shared.set_common(Some(terminal.grid().size()));
        let waits = terminal.rewrap_more(0) && !self.shared.rewrapping.swap(true, Ordering::AcqRel);
        drop(terminal);
        self.tell();
        if waits {
            self.shared.rewrap();
        }
    }

    fn answers(&mut self, on: bool) {
        let mut terminal = self.shared.terminal.lock();
        // What was reported until now is still for the one who did it until now.
        let reported = terminal.take_events();
        let did = self.shared.acts.swap(on, Ordering::AcqRel);
        self.shared.keep(reported, did);
        terminal.hand_over(on);
        if let Some(files) = self.shared.files.upgrade() {
            files.taken(&mut terminal, on);
        }
        drop(terminal);
        if did != on {
            regroup();
            // What its program knows of being seen is told by the one that answers.
            self.tell();
        }
    }

    fn alone(&mut self) {
        self.shared.set_common(None);
        self.tell();
    }
}

impl<W: Wake> Reader<W> {
    /// Something is other than before that no output says.
    fn tell(&self) {
        self.shared.fresh.store(true, Ordering::Release);
        (self.wake)(News::Output);
    }
}

/// What the window knows that changes how a pane looks.
#[derive(Debug, Clone, Copy)]
pub struct Look<'a> {
    pub focused: bool,
    pub preedit: &'a str,
    pub blink: bool,
    pub contrast: f64,
}

fn cursor_look(shape: CursorShape, full: bool) -> CursorLook {
    match shape {
        _ if !full => CursorLook::Hollow,
        CursorShape::Block => CursorLook::Block,
        CursorShape::Underline => CursorLook::Underline,
        CursorShape::Bar => CursorLook::Bar,
    }
}

/// What the person settled that a terminal goes by from its first byte on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    /// How many lines are kept.
    pub scrollback: usize,
    /// Whether letters that Unicode leaves the width of open are two columns wide.
    pub ambiguous_wide: bool,
    /// Whether programs may say what function keys type.
    pub key_texts: bool,
    /// Whether they may have a line of their own below the text.
    pub status_lines: bool,
    /// Whether they get sums of the screen, by which they can read all of it.
    pub sums: bool,
    /// The most bytes that the pictures of all its screens may take.
    pub pictures: usize,
    /// Whether bold text in one of the first eight colours has the bright one of it.
    pub bold_is_bright: bool,
    /// The colour of bold text that has none of its own.
    pub bold_text: Option<Rgb>,
}

impl Default for Rules {
    fn default() -> Self {
        Self { scrollback: 0, ambiguous_wide: false, key_texts: false, status_lines: false, sums: false, pictures: MOST_HELD, bold_is_bright: false, bold_text: None }
    }
}

impl Rules {
    /// Comes after the theme, since a colour that is set here is wanted with every theme.
    fn apply(self, terminal: &mut Terminal) {
        if let Some(color) = self.bold_text {
            terminal.palette_mut().set_theme(Slot::Style(Style::Bold), color);
        }
        terminal.set_scrollback(self.scrollback);
        terminal.set_ambiguous_wide(self.ambiguous_wide);
        terminal.set_key_texts(self.key_texts);
        terminal.set_status_lines(self.status_lines);
        terminal.give_sums(self.sums);
        terminal.set_picture_memory(self.pictures);
    }
}

/// What a pane begins with.
pub struct Begin<'a> {
    pub spec: &'a Spec,
    /// The program with this number, which runs already, instead of a new one.
    pub left: Option<u64>,
    /// Text that was there before, which stands above.
    pub before: &'a [u8],
    /// The one that is left talked with tmux when nobody read it any more.
    pub talks: bool,
}

impl<'a> From<&'a Spec> for Begin<'a> {
    fn from(spec: &'a Spec) -> Self {
        Self { spec, left: None, before: &[], talks: false }
    }
}

pub struct Pane {
    /// It takes no typing, and only follows what others do.
    watches: bool,
    /// Before the source, which would wait for a thread that waits for the target of a drag.
    pub outgoing: Outgoing,
    shared: Arc<Shared>,
    source: Box<dyn Source>,
    input: Writer,
    screen: Screen,
    pub selection: Option<Selection>,
    /// The signs that belong to a word there, if not the usual ones.
    pub signs: Option<Arc<str>>,
    hollow: bool,
    /// What is looked for in it, while the bar for that is open.
    pub finding: Option<Box<Finding>>,
    found: Found,
    /// The patterns that have colours of their own.
    pub highlights: Highlights,
    /// What its programs send or ask for.
    pub files: Arc<Transfers>,
    /// Where keys select, while they do.
    pub caret: Option<Caret>,
    /// Letters on what may be picked.
    pub picking: Option<Box<Picking>>,
    /// What the pointer is on, if that leads somewhere.
    pub over: Option<Over>,
    /// What it was on is gone from under it, which nobody was told of yet.
    pub lost: bool,
    /// Output that is put away. The rows where it begins know of it; this says which
    /// lines that are now.
    folds: Folds,
    /// The scrollback is still being wrapped anew, and more of them may come.
    refold: bool,
    /// The line at the top while scrolled back; `None` follows the output.
    top: Option<u64>,
    /// How much of that line is out of view, from 0 to less than 1.
    part: f64,
    /// Since when the program has asked for its output to be held back.
    held: Option<Instant>,
    /// Whether the person has given it any input.
    pub typed: bool,
    /// What its program ended with, if it stays to be read.
    pub ended: Option<u32>,
    /// How the terminal was set when its owner was last told.
    noted: Cell<u64>,
    /// Its size is that of a pane of tmux, whose output is made for it.
    led: bool,
    /// How wide it was when it was last given a place.
    columns: usize,
    bold_is_bright: bool,
}

/// Text that was saved, without the lines at its end that `state` begins with. The newer console of
/// Windows gives the screen that a dead window had, and most of that was saved too. The last line
/// saved only says that it was restored, which goes as well where the text goes on without a gap.
fn without_shown(saved: Vec<u8>, state: &[u8], size: Size, history: usize) -> Vec<u8> {
    let rows = |t: &Terminal, until: u64| -> Vec<String> {
        let grid = t.grid();
        (grid.numbers().start..until).map(|n| grid.line(n).map_or(String::new(), |l| l.text(0..size.columns).trim_end().into())).collect()
    };
    let mut next = Terminal::new(size, history);
    next.go_on(state);
    if saved.is_empty() || next.is_alternate() {
        return saved;
    }
    let mut shown = rows(&next, next.grid().numbers().end);
    shown.truncate(shown.iter().rposition(|row| !row.is_empty()).map_or(0, |n| n + 1));
    // All that can be on both is on this one's screen, with room for the last line.
    let mut own = Terminal::new(Size { rows: size.rows * 2, ..size }, history);
    own.print_again(&saved);
    let Some(last) = own.cursor().row.checked_sub(1) else { return saved };
    let had = rows(&own, own.grid().number(last));
    let is_shown = |many: &usize| {
        let both = || had[had.len() - many..].iter().zip(&shown).enumerate();
        // Something may have been typed or printed behind the last since. By itself it could be
        // another line that only begins alike.
        both().all(|(n, (had, shown))| is_row(had, shown) || n > 0 && n + 1 == *many && !had.is_empty() && shown.starts_with(had.as_str())) && both().any(|(_, (had, _))| !had.is_empty())
    };
    match (1..=last.min(had.len()).min(shown.len())).rev().find(is_shown) {
        Some(many) => {
            own.print_again(format!("\x1b[{};1H\x1b[J", last - many + 1).as_bytes());
            own.written(usize::MAX)
        }
        None => saved,
    }
}

/// Whether the console shows that row. It has a sign of its own for each letter that it cannot tell.
fn is_row(had: &str, shown: &str) -> bool {
    let mut parts = shown.split(char::REPLACEMENT_CHARACTER).map(str::trim);
    if !shown.contains(char::REPLACEMENT_CHARACTER) {
        return had == shown;
    }
    let begins = parts.next().and_then(|first| had.trim_start().strip_prefix(first));
    begins.is_some_and(|rest| parts.try_fold(rest, |rest, part| rest.split_once(part).map(|r| r.1)).is_some())
}

/// How long tmux may take to let go of a pane that is left. The window waits for it.
const FAREWELL: Duration = Duration::from_millis(250);

/// How long a program may hold back its output before it is shown anyway.
const HOLD: Duration = Duration::from_millis(150);

impl Pane {
    pub fn spawn(host: &dyn Host, begin: &Begin, size: ori_pty::Size, rules: Rules, theme: &Theme, wake: impl Wake) -> Result<Self> {
        Self::begun(host, begin, false, size, rules, theme, wake)
    }

    /// Shows the program that `begin` says is left, which others show and go on with.
    pub fn join(host: &dyn Host, begin: &Begin, size: ori_pty::Size, rules: Rules, theme: &Theme, wake: impl Wake) -> Result<Self> {
        Self::begun(host, begin, true, size, rules, theme, wake)
    }

    fn begun(host: &dyn Host, begin: &Begin, beside: bool, size: ori_pty::Size, rules: Rules, theme: &Theme, wake: impl Wake) -> Result<Self> {
        let mut terminal = Terminal::new(grid_size(size), rules.scrollback);
        theme.apply(terminal.palette_mut());
        rules.apply(&mut terminal);
        // A program may ask for the size of a cell, or send a picture, before the window
        // ever changes its size.
        terminal.resize(grid_size(size), (size.width / size.columns.max(1), size.height / size.rows.max(1)));
        terminal.hand_over(true);
        let files = Arc::new(Transfers::of(&mut terminal));
        // What draws nothing here itself is the newer console of Windows.
        let consoles = cfg!(windows) && begin.spec.host.is_none();
        if begin.left.is_none() && !begin.before.is_empty() {
            terminal.print_again(begin.before);
            if cfg!(windows) && begin.spec.host.is_none() {
                // The console of Windows begins with an empty screen of its own and wipes this one.
                terminal.print_again(format!("{}\x1b[H", "\r\n".repeat((size.rows as usize).saturating_sub(1))).as_bytes());
            }
        }
        let manner = terminal.manner_key();
        let shared = Arc::new(Shared { terminal: Fair::new(terminal), fresh: AtomicBool::new(false), unseen: AtomicBool::new(false), rewrapping: AtomicBool::new(false), tmux: Arc::default(), kept: Mutex::default(), files: Arc::downgrade(&files), common: AtomicU32::new(0), acts: AtomicBool::new(true), cell: AtomicU32::new(0), history: AtomicUsize::new(rules.scrollback), asked: AtomicBool::new(false), parts: AtomicBool::new(false), _pages: GiveBack });
        shared.set_cell((size.width / size.columns.max(1), size.height / size.rows.max(1)));
        // Some are gone once they were read, and that is for the one who does what programs want.
        let acts = Arc::downgrade(&shared);
        let reads = move |named: &ori_vt::terminal::Named| given::read(acts.upgrade().filter(|s| s.acts()).map(|_| named)?);
        shared.terminal.lock().read_files(Arc::new(reads));
        if begin.talks {
            shared.tmux.expect();
        }
        let heard = shared.clone();
        let reader = move |writer| Reader { shared: heard, writer, wake, slice: *SLICE.end(), link: None, shed: Shed::default() };
        let source = match begin.left {
            None => host.start(begin.spec, size, Box::new(move |writer| Box::new(reader(writer))))?,
            Some(number) => {
                let (before, talks) = (begin.before.to_vec(), begin.talks);
                let hear: HearOn = Box::new(move |state, writer| {
                    let mut reader = reader(writer);
                    let mut terminal = reader.shared.terminal.lock();
                    // That may be long after it was asked for, and the pane of another size now.
                    let (now, cell) = (terminal.grid().size(), reader.shared.cell());
                    terminal.set_redrawn(state.redraws);
                    terminal.set_steady(consoles && !state.redraws);
                    reader.shared.asked.store(consoles && !state.redraws, Ordering::Relaxed);
                    // Its lines stand as they do at the size that it has.
                    terminal.resize(grid_size(state.size), cell);
                    if state.blank && consoles && !state.redraws {
                        let history = reader.shared.history.load(Ordering::Relaxed);
                        terminal.print_again(&without_shown(before, state.bytes, grid_size(state.size), history));
                    } else if state.blank {
                        terminal.print_again(&before);
                    }
                    if !talks {
                        terminal.go_on(state.bytes);
                    }
                    // It has the size that they have.
                    let joined = beside && reader.shared.set_common(Some(terminal.grid().size()));
                    if !beside {
                        terminal.resize(now, cell);
                        reader.shared.rewrap_behind(&mut terminal);
                    }
                    let holds = terminal.has_events() || joined;
                    drop(terminal);
                    if holds {
                        // Its program may be silent, and then nothing else would have anyone look.
                        reader.shared.fresh.store(true, Ordering::Release);
                        (reader.wake)(News::Output);
                    }
                    if talks {
                        // What came meanwhile are lines of tmux, drawn as if they were text.
                        reader.link = Some(reader.talk(Talk::resumed));
                    }
                    Box::new(reader)
                });
                let source = if beside { host.join(number, size, false, hear)? } else { host.take(number, hear)? };
                if !beside {
                    source.resize(size)?;
                }
                source
            }
        };
        let redraws = source.redraws();
        let mut terminal = shared.terminal.lock();
        terminal.set_redrawn(redraws);
        terminal.set_steady(consoles && !redraws);
        drop(terminal);
        shared.asked.store(consoles && !redraws, Ordering::Relaxed);
        shared.parts.store(source.takes_parts(), Ordering::Relaxed);
        source.hold(rules.scrollback);
        Ok(Self { watches: false, outgoing: Outgoing::default(), shared, input: source.writer(), source, screen: Screen::default(), selection: None, signs: None, hollow: true, finding: None, found: theme.found, highlights: Highlights::default(), files, caret: None, picking: None, over: None, lost: false, folds: Folds::default(), refold: false, top: None, part: 0.0, held: None, typed: false, ended: None, noted: Cell::new(manner), led: false, columns: size.columns as usize, bold_is_bright: rules.bold_is_bright })
    }

    /// Whether what runs here has the console of the system, on Windows.
    pub fn has_systems_console(&self) -> bool {
        cfg!(windows) && self.source.redraws()
    }

    /// By what it can be taken up again if the app dies.
    pub fn number(&self) -> Option<u64> {
        self.source.number()
    }

    /// Lets go of a program that is to run on, and says whether it does.
    pub fn leave(mut self) -> bool {
        // Whoever takes it up knows of no drag, and the program would wait for its end.
        self.stops_drag();
        let shared = self.shared;
        // What is still to be written goes with whoever reads the line, the word to tmux too.
        shared.tmux.finish(FAREWELL);
        let parts = self.source.takes_parts();
        self.source.leave(&mut || {
            let mut state = state_of(&mut shared.terminal.lock(), parts);
            if shared.tmux.link().is_some() {
                // As tmux itself began, so that the rest of what it says is no text there either.
                state.extend_from_slice(b"\x1bP1000p");
            }
            state
        })
    }

    pub fn with<T>(&self, look: impl FnOnce(&Terminal) -> T) -> T {
        look(&self.shared.terminal.lock())
    }

    /// All that it shows, to be printed again above what runs there next.
    pub fn written(&self) -> Vec<u8> {
        self.tell(|t| ori_daemon::fitting(t, ori_daemon::WHOLE, |t, most| t.written(most)))
    }

    /// The same for a thread of its own, which has it for a moment at a time.
    pub fn lend(&self) -> impl Fn(&mut dyn FnMut(&mut Terminal)) + Send + use<> {
        let shared = self.shared.clone();
        move |look| look(&mut shared.terminal.lock())
    }

    /// Tells it of something that no output says.
    pub fn tell<T>(&self, tell: impl FnOnce(&mut Terminal) -> T) -> T {
        tell(&mut self.shared.terminal.lock())
    }

    /// Goes on with the talk that somebody else had begun. A shell that is there by now is
    /// typed nothing.
    pub fn join_tmux(&self, number: u32, is_far: bool) {
        // What runs on another machine is not known at once.
        if is_far || self.running().is_some() { self.shared.tmux.join(number) } else { self.shared.tmux.let_go() }
    }

    /// The talk with tmux, if that was started here.
    pub fn tmux(&self) -> &Line {
        &self.shared.tmux
    }

    /// Shows a pane of tmux from now on, which has its size from there.
    pub fn follow(&mut self, line: &Line, pane: u64) {
        self.led = true;
        self.shared.terminal.lock().hand_over(false);
        let shared = Arc::downgrade(&self.shared);
        line.lead(pane, move |columns, rows| {
            let Some(shared) = shared.upgrade() else { return false };
            let size = Size { rows: rows.max(1) as usize, columns: columns.max(1) as usize };
            let mut terminal = shared.terminal.lock();
            if terminal.grid().size() != size {
                terminal.resize(size, shared.cell());
                shared.rewrap_behind(&mut terminal);
            }
            true
        });
    }

    /// The columns and rows that all have who show it, if there are others.
    pub fn common(&self) -> Option<(u16, u16)> {
        self.shared.common()
    }

    /// Whether what programs want is done here, and not by another who shows the same.
    pub fn acts(&self) -> bool {
        self.shared.acts()
    }

    pub fn watches(&self) -> bool {
        self.watches
    }

    /// Whether it takes no typing and has no say in the size.
    pub fn watch(&mut self, on: bool) {
        self.watches = on;
        self.source.watch(on);
    }

    /// Has no say in anything while nobody sees it, if others show the same.
    pub fn set_aside(&self, aside: bool) {
        self.source.watch(aside || self.watches);
    }

    /// Whether it has no ear for what is typed: tmux would run what is written while it speaks here.
    fn is_deaf(&self) -> bool {
        self.watches || self.shared.tmux.talks()
    }

    pub fn write(&self, bytes: impl Into<Vec<u8>>) {
        if !self.is_deaf() {
            self.input.write(bytes);
        }
    }

    /// Writes what is no wish of the person's: with several who show it, the size stays that of
    /// the one they typed in.
    pub fn mention(&self, bytes: Vec<u8>) {
        if self.common().is_none() {
            self.write(bytes);
        } else if !self.is_deaf() && !bytes.is_empty() {
            self.input.answer(bytes);
        }
    }

    /// The same for a program that types here, which is refused if too much waits already.
    pub fn offer(&self, bytes: impl Into<Vec<u8>>) -> Result<(), Full> {
        if self.is_deaf() { Ok(()) } else { self.input.offer(bytes) }
    }

    /// Writes for a hand, which is never refused, or for a program in its place.
    pub fn give(&self, bytes: Vec<u8>, program: bool) -> Result<(), Full> {
        if program {
            return self.offer(bytes);
        }
        self.write(bytes);
        Ok(())
    }

    /// The column of the line whose cell is shown at one of the view.
    pub fn stored(&self, row: usize, column: usize) -> usize {
        self.screen.stored(row, column)
    }

    /// The column of its line under a pixel of a row, and whether that lies in the right half
    /// of the letter. `width` is that of an ordinary cell.
    pub fn under(&self, row: usize, x: usize, width: usize) -> (usize, bool) {
        self.screen.under(row, x, width)
    }

    /// Whether the cell of a column of the line is part of text that runs from the right.
    pub fn runs_leftwards(&self, row: usize, column: usize) -> bool {
        self.screen.runs_leftwards(row, column)
    }

    /// For what is written from a thread of its own.
    pub fn writer(&self) -> Writer {
        if self.is_deaf() { Writer::through(|_, _| ()) } else { self.input.clone() }
    }

    /// Input the person gave.
    pub fn input(&mut self, bytes: Vec<u8>) {
        if !bytes.is_empty() && !self.watches {
            self.write(bytes);
            self.typed_into();
        }
    }

    /// Typing brings the view back to the prompt.
    pub fn typed_into(&mut self) {
        self.top = None;
        self.typed = true;
    }

    /// Keeps the last words of a program that failed, with a line on why and how to go on.
    pub fn end(&mut self, code: u32, line: &str) {
        self.ended = Some(code);
        // A name may come from anywhere, and is no command to the terminal.
        let line: String = line.chars().filter(|c| !c.is_control()).collect();
        let line = format!("\r\n\x1b[0m[{line}]");
        let mut terminal = self.shared.terminal.lock();
        terminal.hang_up();
        terminal.end_statuses();
        terminal.advance(line.as_bytes());
    }

    /// The program and the window wait only for what is on show. A thread of its own
    /// does the scrollback behind that, which then ends, as it can take long.
    pub fn resize(&mut self, size: ori_pty::Size, cell: (i32, i32)) -> Result<()> {
        let mut terminal = self.shared.terminal.lock();
        let cell = (cell.0 as u16, cell.1 as u16);
        self.shared.set_cell(cell);
        // One that is led may have had another size since that one was put down.
        let grid = if self.led || self.shared.common().is_some() { terminal.grid().size() } else { grid_size(size) };
        let columns = std::mem::replace(&mut self.columns, grid.columns);
        let wider = !self.folds.is_empty() && columns != grid.columns;
        match self.top {
            // The lines being read stay where they are.
            Some(top) => self.top = terminal.resize_around(grid, cell, top).filter(|&line| line < terminal.grid().number(0)),
            None => terminal.resize(grid, cell),
        }
        if let Some(caret) = &mut self.caret
            && terminal.grid().size().columns != columns
        {
            // Its line has another number now.
            *caret = Caret::new(Place { line: self.top.unwrap_or(terminal.grid().number(0)), column: 0 });
        }
        if wider || self.refold {
            self.folds = marks::folds(&terminal);
            self.refold = true;
        }
        self.shared.rewrap_behind(&mut terminal);
        drop(terminal);
        self.source.resize(size)
    }

    /// Takes other colours and other rules. The next copy sees that the colours differ and
    /// draws every line anew.
    pub fn restyle(&mut self, theme: &Theme, rules: Rules) {
        self.found = theme.found;
        if self.shared.history.swap(rules.scrollback, Ordering::Relaxed) != rules.scrollback {
            self.source.hold(rules.scrollback);
        }
        let mut terminal = self.shared.terminal.lock();
        let was = terminal.palette().is_dark();
        terminal.palette_mut().clear_theme();
        theme.apply(terminal.palette_mut());
        rules.apply(&mut terminal);
        self.bold_is_bright = rules.bold_is_bright;
        if terminal.palette().is_dark() != was {
            terminal.color_scheme_changed();
            let told = terminal.take_replies();
            drop(terminal);
            if self.acts() {
                self.mention(told);
            }
        }
    }

    /// Whether output matters to anyone; if not, it wakes nobody. Says whether
    /// some may have come and gone unnoticed until now.
    pub fn set_seen(&self, seen: bool) -> bool {
        self.shared.unseen.swap(!seen, Ordering::AcqRel) && seen
    }

    /// The next output wakes the main thread, drawn or not.
    pub fn listen(&self) {
        self.shared.fresh.store(false, Ordering::Release);
    }

    /// What the program reported since the last call.
    pub fn events(&self) -> Vec<Event> {
        let mut terminal = self.shared.terminal.lock();
        let key = terminal.manner_key();
        if self.noted.replace(key) != key {
            self.source.note(&terminal.manner());
        }
        let mut events = std::mem::take(&mut *self.shared.kept.lock().unwrap_or_else(PoisonError::into_inner));
        events.extend(terminal.take_events());
        events
    }

    pub fn first_line(&self, terminal: &Terminal) -> u64 {
        let end = self.latest(terminal);
        self.top.map_or(end, |top| self.folds(terminal).shown(top.clamp(terminal.grid().numbers().start, end)))
    }

    /// The last line on show, if it is a whole one.
    pub fn last_line(&self, terminal: &Terminal) -> u64 {
        self.folds(terminal).down(self.first_line(terminal), terminal.grid().size().rows as u64 - 1)
    }

    /// The first line of the view that follows the output.
    pub fn latest(&self, terminal: &Terminal) -> u64 {
        let (grid, rows) = (terminal.grid(), terminal.grid().size().rows);
        self.folds(terminal).up(grid.number(rows - 1), rows as u64 - 1).max(grid.numbers().start)
    }

    /// What is put away of what is on show. A full-screen program has lines of its own.
    pub fn folds(&self, terminal: &Terminal) -> &Folds {
        if terminal.is_alternate() { Folds::NONE } else { &self.folds }
    }

    /// Puts output away, or shows it again, by the lines where it begins.
    pub fn fold(&mut self, starts: &[u64], away: bool) {
        let mut terminal = self.shared.terminal.lock();
        if terminal.is_alternate() {
            return;
        }
        starts.iter().for_each(|&start| terminal.fold(start, away));
        self.folds = marks::folds(&terminal);
    }

    /// Whether something else than the app holds what the screen shows, and cannot be told to
    /// clear it. Behind a full-screen program the screen is not cleared anyway.
    pub fn keeps_screen(&self) -> bool {
        self.source.clears() == Clears::Nothing && self.with(|t| !t.is_alternate())
    }

    /// Clears the scrollback, and with `screen_too` as much of the screen as can be. The
    /// view goes to the end, as there may be nothing left where it was. False if a copy that
    /// somebody else has may keep the lines.
    pub fn clear(&mut self, screen_too: bool) -> bool {
        let clears = self.source.clears();
        let mut terminal = self.shared.terminal.lock();
        let screen_too = match clears {
            Clears::Above => {
                terminal.clear(screen_too);
                screen_too
            }
            // A console would clear the picture of a full-screen program.
            Clears::Around if screen_too && !terminal.is_alternate() => {
                terminal.clear_to_row();
                true
            }
            Clears::Around | Clears::Nothing => {
                terminal.clear(false);
                false
            }
        };
        self.folds = marks::folds(&terminal);
        drop(terminal);
        self.show(None);
        self.source.clear(screen_too)
    }

    /// Shows what a line stands for. Says whether it is one that does.
    pub fn unfold(&mut self, line: u64) -> bool {
        let folded = self.with(|t| self.folds(t).at(line).is_some());
        if folded {
            // The view stays where it is, and what was hidden goes down from there.
            self.top = Some(self.with(|t| self.first_line(t)));
            self.fold(&[line], false);
            self.scroll(0);
        }
        folded
    }

    /// Puts a line at the top, or follows the output.
    pub fn show(&mut self, line: Option<u64>) {
        (self.top, self.part) = (line, 0.0);
        self.scroll(0);
    }

    /// How much of the first line is out of view, from 0 to less than 1. The end of the
    /// output always stands on whole lines.
    pub fn part(&self) -> f64 {
        if self.top.is_some() { self.part } else { 0.0 }
    }

    /// The line the view stands at, none at the end of the output, and how much of it is out
    /// of view.
    pub fn place(&self) -> (Option<u64>, f64) {
        (self.top, self.part())
    }

    /// Moves the view by parts of a line, down for positive numbers, and leaves it there.
    /// Says whether it moved.
    pub fn glide(&mut self, lines: f64) -> bool {
        let before = {
            let terminal = self.shared.terminal.lock();
            (self.first_line(&terminal), self.part())
        };
        // Steps that add up to a line reach it, though each was rounded.
        let to = before.1 + lines;
        let to = if (to - to.round()).abs() < 1e-6 { to.round() } else { to };
        self.scroll(to.floor() as i64);
        // At either end there is nothing to show a part of.
        let terminal = self.shared.terminal.lock();
        let reached = self.folds(&terminal).rows(before.0, self.first_line(&terminal)) as f64 == to.floor();
        self.part = if reached { to - to.floor() } else { 0.0 };
        (self.first_line(&terminal), self.part()) != before
    }

    /// Moves the view by whole lines, down for positive numbers, and puts it on one. Says
    /// whether it moved.
    pub fn scroll(&mut self, lines: i64) -> bool {
        let terminal = self.shared.terminal.lock();
        let (folds, from, end) = (self.folds(&terminal), self.first_line(&terminal), self.latest(&terminal));
        let to = if lines < 0 { folds.up(from, lines.unsigned_abs()) } else { folds.down(from, lines as u64) };
        let to = to.clamp(terminal.grid().numbers().start, end);
        // While something is read by keys, output must not move it.
        self.top = (to < end || self.caret.is_some() || self.picking.is_some()).then_some(to);
        let part = std::mem::take(&mut self.part);
        to != from || part > 0.0
    }

    /// Opens a search, which looks from the end of the view.
    pub fn start_finding(&mut self, wanted: Wanted, case: Case) {
        let from = self.with(|t| Place { line: self.last_line(t) + 1, column: 0 });
        self.finding = Some(Box::new(Finding::new(wanted, case, from)));
    }

    /// The view stays, and follows the output again if it is at its end.
    pub fn stop_finding(&mut self) {
        self.finding = None;
        if self.part == 0.0 {
            self.scroll(0);
        }
    }

    /// Copies what changed on the grid. Says whether there is something to draw,
    /// and when to look again if output is being held back.
    pub fn copy(&mut self, look: Look, now: Instant) -> (bool, Option<Instant>) {
        // Before looking, or what comes meanwhile would be missed.
        self.listen();
        if let Some(finding) = &mut self.finding {
            // The last bite is taken below, with the rest of the picture.
            (1..BITES).take_while(|_| finding.work(&self.shared.terminal.lock(), Instant::now() + BITE)).count();
        }
        let mut terminal = self.shared.terminal.lock();
        if terminal.mode(Mode::Synchronized) {
            let until = *self.held.get_or_insert(now) + HOLD;
            // One that gave its picture back would show an empty place for as long.
            if now < until && !self.screen.is_resting() {
                return (false, Some(until));
            }
        } else {
            self.held = None;
        }
        if !terminal.is_alternate() && (self.refold || !self.folds.is_empty()) {
            if self.refold {
                self.refold = self.shared.rewrapping.load(Ordering::Acquire);
                self.folds = marks::folds(&terminal);
            }
            // One whose lines were cleared is gone. One that the program writes into opens.
            let (grid, cursor) = (terminal.grid(), terminal.grid().number(terminal.cursor().row));
            let opened: Vec<_> = self.folds.of(cursor).map(|f| f.lines.start).into_iter().collect();
            self.folds.retain(|f| !f.lines.contains(&cursor) && grid.is_folded(f.lines.start));
            opened.into_iter().for_each(|start| terminal.fold(start, false));
        }
        let mut folds = self.folds(&terminal).clone();
        let grid = terminal.grid();
        if self.selection.as_mut().is_some_and(|s| !s.still_holds(grid)) {
            self.selection = None;
            if let Some(caret) = &mut self.caret {
                caret.let_go();
            }
        }
        if let Some(caret) = &mut self.caret {
            caret.at.line = caret.at.line.clamp(grid.numbers().start, grid.numbers().end - 1);
        }
        let (mut first, rows) = (self.first_line(&terminal), grid.size().rows);
        if let Some(finding) = &mut self.finding
            && let Some(top) = finding.look(&terminal, first, &mut folds, &self.found)
        {
            // Output that comes now must not carry off what was found.
            let end = folds.up(grid.number(rows - 1), rows as u64 - 1);
            let top = top.clamp(grid.numbers().start, end.max(grid.numbers().start));
            if top != first {
                self.part = 0.0;
            }
            self.top = Some(top);
            first = top;
            if let (Some(caret), Some(here)) = (&mut self.caret, finding.here()) {
                *caret = Caret::new(here.start);
            }
        }
        self.lost |= self.over.take_if(|o| !o.still_holds(first, grid)).is_some();
        // Of the last line a part may show.
        let runs = folds.runs(first, rows as u64 + 1);
        let mut marks = self.highlights.marks(&terminal, &runs);
        marks.extend(self.finding.iter().flat_map(|f| f.marks.iter().cloned()));
        marks.extend(self.selection.iter().flat_map(|s| {
            let (text, back) = select::colors(terminal.palette());
            runs.iter().flat_map(move |lines| s.marks(lines.clone(), grid, text, back))
        }));
        marks.extend(self.over.iter().flat_map(|o| o.marks(grid.size().columns)));
        marks.extend(self.picking.iter().flat_map(|p| p.marks(grid.size().columns, &self.found)));
        let labels = self.picking.as_ref().map_or(Vec::new(), |p| p.labels(first, &self.found));
        let phase = look.blink || !look.focused || !terminal.cursor_blinks();
        let shown = terminal.mode(Mode::CursorVisible) && phase;
        let own = cursor_look(terminal.cursor_shape(), look.focused || !self.hollow);
        let point = terminal.cursor();
        let cursor = shown.then(|| Cursor {
            line: grid.number(point.row),
            column: point.column,
            look: own,
        });
        let cursor = match &self.caret {
            Some(caret) => Some(Cursor { line: folds.shown(caret.at.line), column: caret.at.column, look: if look.focused { CursorLook::Block } else { CursorLook::Hollow } }),
            None => cursor.filter(|_| self.picking.is_none()),
        };
        let view = View { first, part: self.part(), rows, marks: &marks, folds: &folds, labels: &labels, cursor, extra: phase.then_some(own), preedit: look.preedit, blink: look.blink, bold_is_bright: self.bold_is_bright, contrast: look.contrast };
        let due = terminal.play(first..runs.last().map_or(first, |lines| lines.end), now);
        let changed = self.screen.copy(&terminal, &view);
        if !terminal.is_alternate() && folds != self.folds {
            for fold in self.folds.iter().filter(|f| folds.at(f.lines.start).is_none()) {
                terminal.fold(fold.lines.start, false);
            }
            self.folds = folds;
        }
        (changed, due)
    }

    /// The selected text, unless it changed since and is selected no longer.
    pub fn selected(&mut self) -> Option<String> {
        let terminal = self.shared.terminal.lock();
        self.selection.take_if(|s| !s.still_holds(terminal.grid()));
        self.selection.as_ref().map(|s| s.text(terminal.grid()))
    }

    /// Whether it keeps what was drawn of it, for the next picture.
    pub fn is_drawn(&self) -> bool {
        self.screen.is_made()
    }

    /// Gives that back until it is seen again.
    pub fn rest(&mut self) {
        self.screen.rest();
    }

    pub fn screen(&mut self) -> &mut Screen {
        &mut self.screen
    }

    /// The name of what runs, unless it is a shell that waits for a command. One that has
    /// ended runs nothing.
    pub fn running(&self) -> Option<String> {
        self.source.running()
    }

    /// The same for those that cannot wait. None if there was no answer in time.
    pub fn running_within(&self, question: &Question) -> Option<Option<String>> {
        self.source.running_within(question).ok()
    }

    /// The same with what it was started with, which can hold secrets: it is for titles alone.
    pub fn command_within(&self, question: &Question) -> Option<Option<ori_pty::Running>> {
        self.source.command_within(question).ok()
    }

    /// Whether a line is read there that does not show while it is typed. None if nobody can tell.
    pub fn hides(&self) -> Option<bool> {
        self.source.hides()
    }

    /// The first process there, if it is known and on this machine.
    pub fn pid(&self) -> Option<u32> {
        self.source.pid()
    }

    /// Where the process in the foreground is.
    pub fn directory(&self) -> Option<std::path::PathBuf> {
        self.source.directory()
    }

    /// How the cursor looks while no program says so, and whether it is an outline while the
    /// keyboard is elsewhere.
    pub fn set_cursor(&mut self, usual: UsualCursor, hollow: bool) {
        self.shared.terminal.lock().set_usual_cursor(usual);
        self.hollow = hollow;
    }

    /// Has programs that ask hear how large the window is.
    pub fn set_window(&self, window: ori_vt::terminal::Window) {
        self.shared.terminal.lock().set_window(window);
    }

    /// Has the grounds that programs colour cover only so much of what is behind the window.
    pub fn let_through(&mut self, through: Option<u8>) {
        self.screen.let_through(through);
    }

    /// How thick the cursor is in pixels, or 0 to go by the size of the text.
    pub fn thicken(&mut self, thick: i32) {
        self.screen.thick = thick;
    }

    pub fn thickness(&self) -> i32 {
        self.screen.thick
    }

    /// Whether anything on show blinks and needs frames of its own. A cursor
    /// does so only where the keyboard is.
    pub fn blinks(&self, focused: bool) -> bool {
        self.screen.blinks() || focused && self.with(|t| t.cursor_blinks() && t.mode(Mode::CursorVisible))
    }
}

fn grid_size(size: ori_pty::Size) -> Size {
    Size { rows: size.rows as usize, columns: size.columns as usize }
}

/// A pane whose program takes all that is typed, and reads none of it.
#[cfg(all(test, unix))]
pub fn deaf() -> Pane {
    let spec = Spec { command: ["/bin/sh", "-c", "stty raw -echo; echo ready; exec tail -f /dev/null"].map(String::from).into(), ..Spec::default() };
    let size = ori_pty::Size { rows: 5, columns: 20, width: 200, height: 100 };
    let (sender, news) = std::sync::mpsc::channel();
    let pane = Pane::spawn(&ori_pty::Own, &Begin::from(&spec), size, Rules { scrollback: 100, ..Rules::default() }, &Theme::built_in(), move |news| _ = sender.send(news)).unwrap();
    // Until `stty` has run the system throws away what is too much for a line.
    while !pane.with(|t| t.grid().row(0).text(0..5) == "ready") {
        news.recv_timeout(Duration::from_secs(20)).unwrap();
        pane.listen();
    }
    pane
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use ori_render::capture::Shot;
    use ori_render::quad::Rect;
    use ori_render::software;
    use ori_render::text::{Text, TextOptions};
    use std::sync::mpsc::{Receiver, channel};

    const SIZE: ori_pty::Size = ori_pty::Size { rows: 5, columns: 20, width: 200, height: 100 };
    const LINES: Rules = Rules { scrollback: 100, ambiguous_wide: false, key_texts: false, status_lines: true, sums: false, pictures: MOST_HELD, bold_is_bright: false, bold_text: None };

    fn pane(script: &str) -> (Pane, Receiver<News>) {
        let (sender, receiver) = channel();
        let spec = Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() };
        let wake = move |news| {
            let _ = sender.send(news);
        };
        (Pane::spawn(&ori_pty::Own, &Begin::from(&spec), SIZE, LINES, &Theme::built_in(), wake).unwrap(), receiver)
    }

    fn finish(news: &Receiver<News>) {
        while news.recv_timeout(Duration::from_secs(20)).unwrap() == News::Output {}
    }

    /// Feeds a pane from no process at all.
    struct Told(std::sync::Mutex<Option<(Writer, Box<dyn Sink>)>>, Arc<std::sync::Mutex<Vec<String>>>);

    struct Line(Writer, Arc<std::sync::Mutex<Vec<String>>>);

    impl Source for Line {
        fn writer(&self) -> Writer {
            self.0.clone()
        }
        fn resize(&self, size: ori_pty::Size) -> Result<()> {
            self.1.lock().unwrap().push(format!("{}x{}", size.columns, size.rows));
            Ok(())
        }
        fn clear(&self, screen_too: bool) -> bool {
            self.1.lock().unwrap().push(format!("clear {screen_too}"));
            screen_too
        }
        fn note(&self, manner: &[u8]) {
            self.1.lock().unwrap().push(format!("note {}", String::from_utf8_lossy(manner)));
        }
        fn running(&self) -> Option<String> {
            Some("elsewhere".into())
        }
        fn directory(&self) -> Option<std::path::PathBuf> {
            None
        }
        fn leave(self: Box<Self>, state: &mut dyn FnMut() -> Vec<u8>) -> bool {
            self.1.lock().unwrap().push(String::from_utf8(state()).unwrap());
            true
        }
    }

    impl Host for Told {
        fn start(&self, _: &Spec, _: ori_pty::Size, hear: ori_pty::Hear) -> Result<Box<dyn Source>> {
            let writer = Writer::to(std::io::sink())?;
            *self.0.lock().unwrap() = Some((writer.clone(), hear(writer.clone())));
            Ok(Box::new(Line(writer, self.1.clone())))
        }
    }

    #[test]
    fn a_pane_does_not_care_who_feeds_it() {
        let (sender, news) = channel();
        let host = Told(std::sync::Mutex::default(), Arc::default());
        let wake = move |heard| {
            let _ = sender.send(heard);
        };
        let mut pane = Pane::spawn(&host, &Begin::from(&Spec::default()), SIZE, LINES, &Theme::built_in(), wake).unwrap();
        let (_, mut sink) = host.0.lock().unwrap().take().unwrap();
        sink.output(b"from afar");
        assert_eq!(news.recv().unwrap(), News::Output);
        assert_eq!(pane.with(|t| t.grid().row(0).text(0..9)), "from afar");
        pane.resize(ori_pty::Size { columns: 30, ..SIZE }, (10, 20)).unwrap();
        assert_eq!((pane.running().as_deref(), host.1.lock().unwrap().as_slice()), (Some("elsewhere"), &["30x5".to_string()][..]));
        assert!(pane.clear(true) && !pane.clear(false));
        assert_eq!(host.1.lock().unwrap()[1..], ["clear true", "clear false"]);
        sink.exited(3);
        assert_eq!(news.recv().unwrap(), News::Exited(3));
    }

    #[test]
    fn whoever_keeps_the_shell_is_told_how_the_terminal_is_set_once_for_each_look() {
        let (sender, news) = channel();
        let host = Told(std::sync::Mutex::default(), Arc::default());
        let wake = move |heard| {
            let _ = sender.send(heard);
        };
        let pane = Pane::spawn(&host, &Begin::from(&Spec::default()), SIZE, LINES, &Theme::built_in(), wake).unwrap();
        let (_, mut sink) = host.0.lock().unwrap().take().unwrap();
        pane.set_seen(false);
        let mut told = |sent: &str| {
            sink.output(sent.as_bytes());
            // Out of sight only what matters has anybody look.
            if news.try_recv().is_ok() {
                pane.events();
            }
            std::mem::take(&mut *host.1.lock().unwrap())
        };
        for lasting in ["\x1b[>4;2m", "\x1b[6 q", "\x1b]2;a title\x07", "\x1b]11;rgb:12/34/56\x07", "\x1b[?2004h"] {
            let notes = told(lasting);
            assert_eq!(notes.len(), 1, "{lasting:?}: {notes:?}");
        }
        let notes = told("\x1b]2;one\x07$ \x1b]2;two\x07$ \x1b[?2004l");
        assert!(notes.len() == 1 && notes[0].contains("two") && !notes[0].contains("one"), "{notes:?}");
        // The same title at each prompt, and text with its colours, are nothing new.
        assert!(told("\x1b]2;two\x07$ \x1b[31mred\x1b[m\r\n").is_empty() && told("\x1b[?25l\x1b[2Jtext\x1b[?25h").is_empty());
    }

    /// One that was left, and what its reader is given.
    struct Left(Told, Vec<u8>, Option<String>, Receiver<Vec<u8>>, std::sync::mpsc::Sender<Vec<u8>>);

    struct There(Writer, Option<String>);

    impl Source for There {
        fn writer(&self) -> Writer {
            self.0.clone()
        }
        fn resize(&self, _: ori_pty::Size) -> Result<()> {
            Ok(())
        }
        fn running(&self) -> Option<String> {
            self.1.clone()
        }
        fn directory(&self) -> Option<std::path::PathBuf> {
            None
        }
    }

    impl Host for Left {
        fn start(&self, _: &Spec, _: ori_pty::Size, _: ori_pty::Hear) -> Result<Box<dyn Source>> {
            anyhow::bail!("it runs already")
        }
        fn take(&self, _: u64, hear: ori_pty::HearOn) -> Result<Box<dyn Source>> {
            let to = std::sync::Mutex::new(self.4.clone());
            let writer = Writer::through(move |bytes, _| drop(to.lock().unwrap().send(bytes)));
            let sink = hear(ori_pty::State { bytes: &self.1, size: SIZE, blank: true, redraws: false }, writer.clone());
            *self.0.0.lock().unwrap() = Some((writer.clone(), sink));
            Ok(Box::new(There(writer, self.2.clone())))
        }
    }

    /// What was written, and who did.
    type Typed = (Vec<u8>, ori_pty::Input);
    type Shows = Arc<std::sync::Mutex<Vec<String>>>;

    /// A pane, who feeds it, what it told and what it wrote.
    fn beside() -> (Pane, Box<dyn Sink>, Shows, Receiver<Typed>) {
        beside_with(|_| ())
    }

    fn beside_with(wake: impl Wake) -> (Pane, Box<dyn Sink>, Shows, Receiver<Typed>) {
        struct Joined(Told, std::sync::Mutex<Option<std::sync::mpsc::Sender<Typed>>>);
        impl Host for Joined {
            fn start(&self, _: &Spec, _: ori_pty::Size, _: ori_pty::Hear) -> Result<Box<dyn Source>> {
                anyhow::bail!("it runs already")
            }
            fn join(&self, _: u64, _: ori_pty::Size, _: bool, hear: ori_pty::HearOn) -> Result<Box<dyn Source>> {
                let to = std::sync::Mutex::new(self.1.lock().unwrap().take().unwrap());
                let writer = Writer::through(move |bytes, from| drop(to.lock().unwrap().send((bytes, from))));
                let theirs = ori_pty::Size { columns: 40, rows: 8, ..SIZE };
                let sink = hear(ori_pty::State { bytes: b"there", size: theirs, blank: false, redraws: false }, writer.clone());
                *self.0.0.lock().unwrap() = Some((writer.clone(), sink));
                Ok(Box::new(Line(writer, self.0.1.clone())))
            }
        }
        let (to, typed) = channel();
        let host = Joined(Told(std::sync::Mutex::default(), Arc::default()), std::sync::Mutex::new(Some(to)));
        let spec = Spec::default();
        let begin = Begin { left: Some(1), ..Begin::from(&spec) };
        let pane = Pane::join(&host, &begin, SIZE, LINES, &Theme::built_in(), wake).unwrap();
        let sink = host.0.0.lock().unwrap().take().unwrap().1;
        (pane, sink, host.0.1, typed)
    }

    #[test]
    fn one_beside_others_has_their_size_and_asks_for_its_own_only_once_it_is_alone() {
        let (mut pane, mut sink, told, _typed) = beside();
        let grid = |pane: &Pane| pane.with(|t| (t.grid().size().columns, t.grid().size().rows));
        assert_eq!((pane.common(), grid(&pane)), (Some((40, 8)), (40, 8)));
        assert!(told.lock().unwrap().is_empty(), "it was told a size and answered with one");
        pane.resize(SIZE, (10, 20)).unwrap();
        // That is a wish, and what comes of it is told.
        assert_eq!((grid(&pane), told.lock().unwrap().as_slice()), ((40, 8), &[format!("{}x{}", SIZE.columns, SIZE.rows)][..]));
        sink.resized(ori_pty::Size { columns: 50, rows: 9, ..SIZE });
        assert_eq!((pane.common(), grid(&pane), told.lock().unwrap().len()), (Some((50, 9)), (50, 9), 1));
        sink.again(ori_pty::State { bytes: b"anew", size: SIZE, blank: false, redraws: false });
        assert_eq!(pane.with(|t| (t.grid().row(0).text(0..5), t.grid().scrollback())), ("anew".into(), 0));
        sink.alone();
        pane.resize(ori_pty::Size { columns: 33, ..SIZE }, (10, 20)).unwrap();
        assert_eq!((pane.common(), grid(&pane).0), (None, 33));
    }

    /// Holds as many lines as it was told last.
    struct Holds(Writer, Arc<AtomicUsize>);

    impl Source for Holds {
        fn writer(&self) -> Writer {
            self.0.clone()
        }
        fn resize(&self, _: ori_pty::Size) -> Result<()> {
            Ok(())
        }
        fn running(&self) -> Option<String> {
            None
        }
        fn directory(&self) -> Option<std::path::PathBuf> {
            None
        }
        fn hold(&self, lines: usize) {
            self.1.store(lines, Ordering::Relaxed);
        }
        fn leave(self: Box<Self>, state: &mut dyn FnMut() -> Vec<u8>) -> bool {
            let mut next = Terminal::new(grid_size(SIZE), usize::MAX);
            next.go_on(&state());
            self.1.store(next.grid().scrollback(), Ordering::Relaxed);
            true
        }
    }

    impl Host for Holds {
        fn start(&self, _: &Spec, _: ori_pty::Size, hear: ori_pty::Hear) -> Result<Box<dyn Source>> {
            let mut sink = hear(self.0.clone());
            (0..30_000).for_each(|n| sink.output(format!("{n}\r\n").as_bytes()));
            Ok(Box::new(Holds(self.0.clone(), self.1.clone())))
        }
    }

    #[test]
    fn a_pane_goes_on_with_as_many_lines_as_it_may_have() {
        const LONG: Rules = Rules { scrollback: 50_000, ..LINES };
        let host = Holds(Writer::through(|_, _| ()), Arc::default());
        let told = || host.1.load(Ordering::Relaxed);
        let spec = Spec::default();
        let mut pane = Pane::spawn(&host, &Begin::from(&spec), SIZE, LONG, &Theme::built_in(), |_| ()).unwrap();
        assert_eq!(told(), 50_000);
        pane.restyle(&Theme::built_in(), Rules { scrollback: 40_000, ..LONG });
        assert_eq!(told(), 40_000);
        // Run again: what it showed stands above what comes.
        let held = |pane: &Pane| pane.with(|t| t.grid().numbers().filter(|n| t.grid().line(*n).is_some_and(|l| l.text(0..5).trim().parse::<u32>().is_ok())).count());
        assert_eq!(held(&pane), 30_000);
        let written = pane.written();
        let next = Pane::spawn(&host, &Begin { before: &written, ..Begin::from(&spec) }, SIZE, Rules { scrollback: 100_000, ..LINES }, &Theme::built_in(), |_| ()).unwrap();
        assert_eq!(held(&next), 60_000);
        // Left: all goes with it.
        let above = pane.with(|t| t.grid().scrollback());
        assert!(above > 29_000 && pane.leave());
        assert_eq!(told(), above);
    }

    #[test]
    fn of_several_only_the_one_that_answers_does_what_programs_want() {
        let asks = |title: &str| format!("\x1b[6n\x07\x1b]52;c;YQ==\x07\x1b]2;{title}\x07").into_bytes();
        let (pane, mut sink, _, typed) = beside();
        sink.answers(false);
        sink.output(&asks("one"));
        assert_eq!(pane.events(), [Event::Title("one".into())]);
        assert!(typed.try_recv().is_err() && !pane.acts());
        // What was printed before the change is still for the other, however late it is looked at.
        sink.output(&asks("two"));
        sink.answers(true);
        assert_eq!(pane.events(), [Event::Title("two".into())]);
        sink.output(&asks("three"));
        assert_eq!(typed.try_recv().unwrap().1, ori_pty::Input::Answer);
        sink.answers(false);
        assert_eq!(pane.events().len(), 3);
        assert!(pane.events().is_empty());
    }

    #[test]
    fn a_change_among_those_that_show_the_same_is_told_once_and_without_any_output() {
        let (to, woken) = channel();
        let (pane, mut sink, _, _typed) = beside_with(move |_| { let _ = to.send(regrouped()); });
        // Each wakes the main thread with the count raised already.
        let mut last = 0;
        let mut told = |what: &str, wanted: usize| {
            let counts: Vec<u64> = woken.try_iter().collect();
            assert_eq!(counts.len(), wanted, "{what}");
            assert!(counts.iter().all(|c| *c > last), "{what}: woken, but the count says that nothing changed");
            last = counts.last().copied().unwrap_or(last);
        };
        told("it joined", 1);
        sink.answers(false);
        assert!(!pane.acts());
        told("another answers", 1);
        sink.answers(false);
        told("the same again", 0);
        sink.answers(true);
        assert!(pane.acts());
        told("this one answers", 1);
        sink.alone();
        assert!(pane.common().is_none());
        told("it is alone", 1);
        sink.state().unwrap();
        assert!(pane.common().is_some());
        told("another joins", 1);
        sink.state().unwrap();
        told("and one more", 0);
    }

    #[test]
    fn the_end_of_a_turn_never_misses_who_answers() {
        let (pane, mut sink, ..) = beside();
        let ((ask, asked), (did, done)) = (channel(), channel());
        std::thread::scope(|scope| {
            scope.spawn(move || {
                for on in asked {
                    sink.answers(on);
                    did.send(()).unwrap();
                }
            });
            let (mut seen, mut acts) = (regrouped(), pane.acts());
            let mut turn = || {
                let now = regrouped();
                if now != seen {
                    (seen, acts) = (now, pane.acts());
                }
                acts
            };
            for round in 0..2000 {
                let on = round % 2 == 1;
                ask.send(on).unwrap();
                while done.try_recv().is_err() {
                    turn();
                }
                assert_eq!(turn(), on, "round {round}");
            }
            drop(ask);
        });
    }

    #[test]
    fn one_that_watches_sends_nothing_and_a_mention_is_not_typing() {
        let (mut pane, _sink, _, typed) = beside();
        pane.mention(b"focus".to_vec());
        assert_eq!(typed.try_recv().unwrap(), (b"focus".to_vec(), ori_pty::Input::Answer));
        pane.watch(true);
        pane.write("a");
        pane.input(b"b".to_vec());
        pane.offer("c").unwrap();
        pane.writer().write("d");
        pane.mention(b"e".to_vec());
        assert!(typed.try_recv().is_err());
        pane.watch(false);
        pane.input(b"f".to_vec());
        assert_eq!(typed.try_recv().unwrap(), (b"f".to_vec(), ori_pty::Input::Typed));
    }

    #[test]
    fn macros_are_printed_in_each_read_anew() {
        let host = Told(std::sync::Mutex::default(), Arc::default());
        let pane = Pane::spawn(&host, &Begin::from(&Spec::default()), SIZE, LINES, &Theme::built_in(), |_| {}).unwrap();
        let (_, mut sink) = host.0.lock().unwrap().take().unwrap();
        const LONG: u64 = 200 << 10;
        sink.output(format!("\x1bP1;0;1!z!{LONG};41;\x1b\\").as_bytes());
        for read in 1..=2 {
            sink.output("\x1b[1*z".repeat(5).as_bytes());
            assert_eq!(pane.with(|t| t.grid().numbers().end), read * 5 * LONG / SIZE.columns as u64);
        }
    }

    #[test]
    fn a_talk_that_was_cut_off_goes_on_unless_its_shell_is_back() {
        for runs in [Some("tmux".to_string()), None] {
            let (to, typed) = channel();
            let host = Left(Told(std::sync::Mutex::default(), Arc::default()), b"%output %1 no text".to_vec(), runs.clone(), typed, to);
            let begin = Begin { spec: &Spec::default(), left: Some(1), before: b"before\r\n", talks: true };
            let pane = Pane::spawn(&host, &begin, SIZE, LINES, &Theme::built_in(), |_| ()).unwrap();
            pane.write("rm it\r");
            assert_eq!(host.3.try_iter().count(), 0, "typed into tmux");
            pane.join_tmux(7, false);
            let (_, mut sink) = host.0.0.lock().unwrap().take().unwrap();
            let sent: Vec<u8> = host.3.try_iter().flatten().collect();
            sink.output(b"put %1 more\r\n%output %1 and more\r\n");
            let text = pane.with(|t| (0..2).map(|r| t.grid().row(r).text(0..20)).collect::<Vec<_>>());
            if runs.is_some() {
                assert_eq!(sent, b"display-message -p 'goes on 7 #{session_name}'\n");
                assert_eq!((text[0].trim(), text[1].trim()), ("before", ""), "what tmux says is no text");
                assert!(pane.tmux().talks());
            } else {
                assert_eq!(sent, b"\n", "a shell is given an empty line at most");
                assert!(!pane.tmux().talks());
                assert!(text[1].starts_with("put"), "{text:?}");
            }
        }
    }

    /// A machine that is not joined yet, as somebody types their password.
    struct Joining(std::sync::Mutex<Option<ori_pty::HearOn>>, Arc<std::sync::Mutex<Vec<String>>>);

    impl Host for Joining {
        fn start(&self, _: &Spec, _: ori_pty::Size, _: ori_pty::Hear) -> Result<Box<dyn Source>> {
            anyhow::bail!("it runs already")
        }
        fn take(&self, _: u64, hear: ori_pty::HearOn) -> Result<Box<dyn Source>> {
            *self.0.lock().unwrap() = Some(hear);
            Ok(Box::new(Line(Writer::to(std::io::sink())?, self.1.clone())))
        }
    }

    #[test]
    fn a_pane_taken_up_late_has_the_size_it_was_given_meanwhile() {
        let host = Joining(std::sync::Mutex::default(), Arc::default());
        let begin = Begin { spec: &Spec::default(), left: Some(1), before: &[], talks: false };
        let mut pane = Pane::spawn(&host, &begin, SIZE, LINES, &Theme::built_in(), |_| ()).unwrap();
        pane.resize(ori_pty::Size { rows: 4, columns: 12, width: 96, height: 64 }, (8, 16)).unwrap();
        let hear = host.0.lock().unwrap().take().unwrap();
        // There it had a third one, by which its line is not wrapped.
        let there = ori_pty::Size { rows: 6, columns: 30, width: 300, height: 120 };
        let mut sink = hear(ori_pty::State { bytes: b"fourteen signs\r\n", size: there, blank: false, redraws: false }, Writer::to(std::io::sink()).unwrap());
        assert_eq!(host.1.lock().unwrap().last().unwrap(), "12x4");
        sink.output(b"\x1b[999C>");
        let rows = pane.with(|t| (0..4).map(|r| t.grid().row(r).text(0..t.grid().size().columns).trim_end().to_string()).collect::<Vec<_>>());
        assert_eq!(rows, ["fourteen sig", "ns", "           >", ""]);
    }

    #[test]
    fn a_pane_taken_up_at_another_width_shows_every_line_it_had() {
        for columns in [12, 30, 60] {
            let (pane, ..) = taken_up(&rows(), 30, columns, false);
            assert_eq!(rows_shown(&pane), 300, "{columns} columns");
        }
    }

    #[test]
    fn a_pane_taken_up_and_left_before_all_is_wrapped_keeps_every_line() {
        let (pane, told, _sink) = taken_up(&rows(), 30, 12, true);
        assert!(pane.tell(|t| t.rewrap_more(0)), "nothing waits, so this shows nothing");
        assert!(pane.leave());
        let state = told.lock().unwrap().pop().unwrap();
        let (pane, ..) = taken_up(&state, 12, 12, false);
        assert_eq!(rows_shown(&pane), 300);
    }

    #[test]
    fn a_pane_taken_up_by_tmux_shows_every_line_at_the_width_from_there() {
        let (mut pane, ..) = taken_up(&rows(), 30, 30, false);
        let line = Arc::new(crate::tmux::Line::default());
        let link = line.begin(Talk::new((20, 5), 10), Writer::to(std::io::sink()).unwrap(), || ());
        pane.follow(&line, 0);
        link.feed(b"%layout-change @0 a35d,40x11,0,0,0 a35d,40x11,0,0,0 *\r\n");
        assert_eq!(pane.with(|t| t.grid().size().columns), 40);
        assert_eq!(rows_shown(&pane), 300);
    }

    /// The mark is the line under saved text, and `screen` what the console shows, drawn row by row.
    #[test]
    fn saved_text_that_is_on_the_screen_too_is_there_once() {
        const MARK: &str = "[Restored]\r\n";
        let size = Size { rows: 5, columns: 20 };
        let lines = |all: std::ops::Range<usize>| all.map(|n| format!("n{n}")).collect::<Vec<_>>();
        let shown = |saved: &[String], screen: &[&str]| {
            let state: String = screen.iter().enumerate().map(|(row, text)| format!("\x1b[{};1H{text}", row + 1)).collect();
            let saved: String = saved.iter().map(|line| format!("{line}\r\n")).collect();
            let left = without_shown(format!("{saved}{MARK}").into_bytes(), state.as_bytes(), size, 100);
            let mut terminal = Terminal::new(Size { rows: 60, ..size }, 100);
            terminal.print_again(&left);
            let all: Vec<_> = (0..60).map(|row| terminal.grid().row(row).text(0..20).trim_end().to_string()).collect();
            all[..all.iter().rposition(|row| !row.is_empty()).map_or(0, |n| n + 1)].to_vec()
        };
        let with_mark = |all: std::ops::Range<usize>| [lines(all), vec!["[Restored]".into()]].concat();
        // A full screen, one that has room, and one on which more was printed since.
        assert_eq!(shown(&lines(0..20), &["n15", "n16", "n17", "n18", "n19"]), lines(0..15));
        assert_eq!(shown(&lines(0..3), &["n0", "n1", "n2", "> typed"]), lines(0..0));
        assert_eq!(shown(&lines(0..20), &["n18", "n19", "n20", "n21", ">"]), lines(0..18));
        // The last line went on, and an emoji that the console does not tell.
        assert_eq!(shown(&[lines(0..3), vec![">".into()]].concat(), &["n1", "n2", "> typed"]), lines(0..1));
        assert_eq!(shown(&["n0".into(), "a 😀 b".into()], &["a \u{fffd}  b", ">"]), lines(0..1));
        // Nothing of it is there, or nothing but empty rows, or it is not the end, or another line.
        for screen in [&["m1", "m2"][..], &["", "m1"], &[], &["n1", "m1"], &["n25", "n26"]] {
            assert_eq!(shown(&lines(0..3), screen), with_mark(0..3), "{screen:?}");
        }
        assert_eq!(shown(&["n0".into(), String::new()], &["", "m1"]), ["n0", "", "[Restored]"]);
    }

    fn rows() -> String {
        (0..300).map(|n| format!("row-{n:05}\r\n")).collect()
    }

    /// One that had `there` columns and is taken up with others, and what its source is told.
    /// `waits` has what is to be wrapped later wait for good.
    fn taken_up(state: &str, there: u16, columns: u16, waits: bool) -> (Pane, Arc<std::sync::Mutex<Vec<String>>>, Box<dyn Sink>) {
        let host = Joining(std::sync::Mutex::default(), Arc::default());
        let begin = Begin { spec: &Spec::default(), left: Some(1), before: &[], talks: false };
        let rules = Rules { scrollback: 1000, ..LINES };
        let pane = Pane::spawn(&host, &begin, ori_pty::Size { columns, ..SIZE }, rules, &Theme::built_in(), |_| ()).unwrap();
        pane.shared.rewrapping.store(waits, Ordering::Release);
        let hear = host.0.lock().unwrap().take().unwrap();
        let size = ori_pty::Size { columns: there, ..SIZE };
        let sink = hear(ori_pty::State { bytes: state.as_bytes(), size, blank: false, redraws: false }, Writer::to(std::io::sink()).unwrap());
        (pane, host.1, sink)
    }

    /// How many of those rows can be scrolled to once all is wrapped.
    fn rows_shown(pane: &Pane) -> usize {
        while pane.shared.rewrapping.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        pane.with(|t| t.grid().numbers().filter(|&n| t.grid().line(n).is_some_and(|l| l.text(0..9).starts_with("row-"))).count())
    }

    #[test]
    fn what_a_silent_program_wants_is_heard_as_soon_as_it_is_taken_up() {
        for (state, wakes) in [(&b"\x1b]72;t=a:i=7\x1b\\"[..], 1), (b"$ ", 0)] {
            let (sender, news) = channel();
            let host = Joining(std::sync::Mutex::default(), Arc::default());
            let begin = Begin { spec: &Spec::default(), left: Some(1), before: &[], talks: false };
            let wake = move |heard| {
                let _ = sender.send(heard);
            };
            let pane = Pane::spawn(&host, &begin, SIZE, LINES, &Theme::built_in(), wake).unwrap();
            let hear = host.0.lock().unwrap().take().unwrap();
            let _sink = hear(ori_pty::State { bytes: state, size: SIZE, blank: true, redraws: false }, Writer::to(std::io::sink()).unwrap());
            assert_eq!(news.try_iter().count(), wakes);
            assert_eq!(pane.events().len(), wakes);
        }
    }

    /// One that tmux speaks over, which keeps what it is left with. It is told when all was
    /// read, since the state is that after the last output.
    struct Speaks(Writer, Arc<std::sync::Mutex<Vec<u8>>>, Receiver<()>);

    impl Source for Speaks {
        fn writer(&self) -> Writer {
            self.0.clone()
        }
        fn resize(&self, _: ori_pty::Size) -> Result<()> {
            Ok(())
        }
        fn running(&self) -> Option<String> {
            None
        }
        fn directory(&self) -> Option<std::path::PathBuf> {
            None
        }
        fn leave(self: Box<Self>, state: &mut dyn FnMut() -> Vec<u8>) -> bool {
            self.2.recv().unwrap();
            *self.1.lock().unwrap() = state();
            true
        }
    }

    struct Speaking(std::sync::Mutex<Option<Box<dyn Sink>>>, std::sync::mpsc::Sender<Vec<u8>>, Arc<std::sync::Mutex<Vec<u8>>>, std::sync::Mutex<Option<Receiver<()>>>);

    impl Host for Speaking {
        fn start(&self, _: &Spec, _: ori_pty::Size, hear: ori_pty::Hear) -> Result<Box<dyn Source>> {
            let to = std::sync::Mutex::new(self.1.clone());
            let writer = Writer::through(move |bytes, _| drop(to.lock().unwrap().send(bytes)));
            *self.0.lock().unwrap() = Some(hear(writer.clone()));
            Ok(Box::new(Speaks(writer, self.2.clone(), self.3.lock().unwrap().take().unwrap())))
        }
    }

    #[test]
    fn a_pane_that_is_left_shows_nothing_that_tmux_said() {
        const LAST: &[u8] = b"%output %0 more\r\n%exit\r\n\x1b\\$ next";
        for in_time in [true, false] {
            let (to, typed) = channel();
            let (read, all) = channel();
            let host = Speaking(std::sync::Mutex::default(), to, Arc::default(), std::sync::Mutex::new(Some(all)));
            let pane = Pane::spawn(&host, &Begin::from(&Spec::default()), SIZE, LINES, &Theme::built_in(), |_| ()).unwrap();
            let mut sink = host.0.lock().unwrap().take().unwrap();
            sink.output(b"$ tmux\r\n\x1bP1000p%begin 1 2 0\r\n%end 1 2 0\r\n");
            let asked = typed.recv().unwrap();
            assert!(asked.starts_with(b"display-message"), "{asked:?}");
            let tmux = std::thread::spawn(move || {
                // An empty line has it let go.
                assert_eq!(typed.recv().unwrap(), b"\n");
                if in_time {
                    sink.output(LAST);
                }
                read.send(()).unwrap();
            });
            assert!(pane.leave());
            tmux.join().unwrap();
            let mut left = Terminal::new(grid_size(SIZE), 100);
            left.go_on(&host.2.lock().unwrap());
            if !in_time {
                left.advance(LAST);
            }
            let text: Vec<_> = (0..3).map(|r| left.grid().row(r).text(0..20).trim_end().to_string()).collect();
            assert_eq!(text, ["$ tmux", "$ next", ""], "in time: {in_time}");
        }
    }

    #[test]
    fn a_burst_wakes_once_until_somebody_looks() {
        let (mut pane, news) = pane("yes | head -c 300000");
        finish(&news);
        assert_eq!(news.try_iter().count(), 0);
        assert!(pane.shared.fresh.load(Ordering::Acquire));
        pane.copy(Look { focused: true, preedit: "", blink: true, contrast: 1.0 }, Instant::now());
        assert!(!pane.shared.fresh.load(Ordering::Acquire));
    }

    #[test]
    fn a_pane_out_of_sight_wakes_only_for_events() {
        let (pane, news) = pane("read a; seq 9999; printf '\\033]2;done\\007'; read b; seq 9; read c");
        assert!(!pane.set_seen(false));
        pane.write("\n");
        // The first word is of the title, and all output came before it.
        assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
        assert!(pane.events().iter().any(|e| matches!(e, Event::Title(t) if t == "done")));
        assert!(pane.set_seen(true) && !pane.set_seen(true));
        pane.listen();
        pane.write("\n");
        assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
    }

    #[test]
    fn a_program_that_types_is_refused_where_nothing_is_read_and_a_hand_is_not() {
        let pane = deaf();
        let full = (0..100).find_map(|_| pane.give(vec![b'x'; 100 << 10], true).err()).unwrap();
        // The system may still take some of what waits, so the hand gives more than it could.
        assert_eq!(pane.give(vec![b'y'; 100 << 10], false), Ok(()));
        let more = pane.give(b"z".into(), true).unwrap_err();
        assert!(more.waiting > full.waiting, "the hand's was dropped");
        assert_eq!(more.to_string(), format!("the program in the pane is not accepting input, with {} bytes waiting", more.waiting));
    }

    #[test]
    fn a_new_one_knows_how_large_its_cells_are() {
        let (pane, _news) = pane("read a");
        let mut terminal = pane.shared.terminal.lock();
        terminal.advance(b"\x1b[16t\x1b[14t");
        assert_eq!(terminal.take_replies(), b"\x1b[6;20;10t\x1b[4;100;200t");
    }

    #[test]
    fn another_width_keeps_the_lines_being_read_in_view() {
        let (mut pane, news) = pane("seq -f '%.0f and some more words' 90; read a");
        while !pane.with(|t| t.grid().numbers().end > 180) {
            assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
            pane.listen();
        }
        let first = |p: &Pane| p.with(|t| t.grid().line(p.first_line(t)).unwrap().text(0..20));
        pane.scroll(-41);
        while !first(&pane).contains("and") {
            pane.scroll(-1);
        }
        let before = first(&pane);
        for columns in [60, 12, 33] {
            pane.resize(ori_pty::Size { columns, ..SIZE }, (10, 20)).unwrap();
            assert!(first(&pane).split(' ').next() == before.split(' ').next(), "{before} became {}", first(&pane));
        }
        while pane.shared.rewrapping.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        assert!(pane.with(|t| (t.grid().numbers().start..).find_map(|n| t.grid().line(n)).unwrap().text(0..20).contains("and")));
        assert!(first(&pane).split(' ').next() == before.split(' ').next());
    }

    #[test]
    fn a_screen_that_something_else_holds_is_cleared_as_far_as_that_can() {
        type Told = Arc<std::sync::Mutex<Vec<String>>>;
        struct Holder(Clears, Writer, Told);
        impl Source for Holder {
            fn writer(&self) -> Writer {
                self.1.clone()
            }
            fn resize(&self, _: ori_pty::Size) -> Result<()> {
                Ok(())
            }
            fn running(&self) -> Option<String> {
                None
            }
            fn directory(&self) -> Option<std::path::PathBuf> {
                None
            }
            fn clears(&self) -> Clears {
                self.0
            }
            fn clear(&self, screen_too: bool) -> bool {
                self.2.lock().unwrap().push(format!("clear {screen_too}"));
                true
            }
        }
        struct From(Clears, Told);
        impl Host for From {
            fn start(&self, _: &Spec, _: ori_pty::Size, hear: ori_pty::Hear) -> Result<Box<dyn Source>> {
                let writer = Writer::to(std::io::sink())?;
                hear(writer.clone()).output(b"1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n\x1b]133;A\x07~/src\r\n$ \x1b]133;B\x07ls");
                Ok(Box::new(Holder(self.0, writer, self.1.clone())))
            }
        }
        let shown = |clears, before: &str, screen_too| {
            let told = Told::default();
            let mut pane = Pane::spawn(&From(clears, Arc::clone(&told)), &Begin::from(&Spec::default()), SIZE, LINES, &Theme::built_in(), |_| ()).unwrap();
            pane.shared.terminal.lock().advance(before.as_bytes());
            let keeps = pane.keeps_screen();
            assert!(pane.clear(screen_too));
            let lines = pane.with(|t| t.grid().numbers().map(|n| t.grid().line(n).unwrap().text(0..9).trim_end().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(","));
            let told = told.lock().unwrap().join(", ");
            (lines, keeps, told)
        };
        assert_eq!(shown(Clears::Above, "", true), ("~/src,$ ls".into(), false, "clear true".into()));
        assert_eq!(shown(Clears::Around, "", true), ("$ ls".into(), false, "clear true".into()));
        assert_eq!(shown(Clears::Nothing, "", true), ("4,5,6,~/src,$ ls".into(), true, "clear false".into()));
        for clears in [Clears::Above, Clears::Around, Clears::Nothing] {
            assert_eq!(shown(clears, "", false).0, "4,5,6,~/src,$ ls");
        }
        // The console would lose the picture of the program.
        assert_eq!(shown(Clears::Around, "\x1b[?1049h\x1b[Hpicture", true), ("picture".into(), false, "clear false".into()));
        assert!(!shown(Clears::Nothing, "\x1b[?1049h", true).1);
    }

    #[test]
    fn a_view_of_lines_that_are_cleared_goes_to_the_end() {
        let (mut pane, news) = pane("seq 50; printf 'left> '; read a");
        while !pane.with(|t| t.grid().row(t.cursor().row).text(0..5) == "left>") {
            assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
            pane.listen();
        }
        pane.scroll(-20);
        pane.clear(false);
        assert_eq!(pane.place(), (None, 0.0));
        assert!(pane.with(|t| t.grid().row(0).used() > 0 && t.grid().number(0) == t.grid().numbers().start));
        pane.scroll(-20);
        assert_eq!(pane.place(), (None, 0.0), "there is nothing to go back to");
        pane.clear(true);
        assert_eq!(pane.with(|t| (t.cursor().row, t.grid().row(0).text(0..5))), (0, "left>".into()));
    }

    #[test]
    fn a_scrolled_view_stays_on_its_lines_and_input_returns_it() {
        let (mut pane, news) = pane("seq 50; read a; seq 50; read b");
        while !pane.with(|t| t.grid().row(3).text(0..2) == "50") {
            assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
            pane.listen();
        }
        assert!(pane.scroll(-10));
        let top = pane.with(|t| pane.first_line(t));
        pane.write("\n");
        while !pane.with(|t| t.grid().numbers().end > 100) {
            assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
            pane.listen();
        }
        assert_eq!(pane.with(|t| pane.first_line(t)), top);
        assert!(!pane.scroll(i64::MIN) || pane.with(|t| pane.first_line(t)) == 0);
        pane.input(b"\n".into());
        assert_eq!(pane.with(|t| (pane.first_line(t), t.grid().number(0))).0, pane.with(|t| t.grid().number(0)));
    }

    #[test]
    fn fingers_move_the_view_by_parts_of_a_line_and_the_end_stands_on_whole_ones() {
        let (mut pane, news) = pane("seq 50; read a");
        while !pane.with(|t| t.grid().row(3).text(0..2) == "50") {
            assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
            pane.listen();
        }
        let end = pane.with(|t| t.grid().number(0));
        let at = |p: &Pane| (p.with(|t| p.first_line(t)), p.part());
        assert!(!pane.glide(0.25) && at(&pane) == (end, 0.0));
        assert!(pane.glide(-0.25) && at(&pane) == (end - 1, 0.75));
        assert!(pane.glide(-2.0) && at(&pane) == (end - 3, 0.75));
        // A notch goes by whole lines and does not straighten what the fingers left.
        assert!(pane.glide(1.0) && at(&pane) == (end - 2, 0.75));
        // A command does.
        assert!(pane.scroll(-1) && at(&pane) == (end - 3, 0.0));
        // Twenty steps of a twentieth are one line, whatever the rounding.
        assert!((0..20).all(|_| pane.glide(-0.05)));
        assert_eq!(at(&pane), (end - 4, 0.0));
        assert!(pane.glide(-1e6) && at(&pane) == (0, 0.0) && !pane.glide(-0.5));
        assert!(pane.glide(0.5) && at(&pane) == (0, 0.5));
        assert!(pane.glide(1e6) && at(&pane) == (end, 0.0));
        pane.glide(-1.5);
        pane.input(b"\n".into());
        assert_eq!(pane.part(), 0.0);
    }

    /// The pane as it is on the screen: a line that did not change is not drawn anew.
    fn drawn(pane: &mut Pane, text: &mut Text) -> Shot {
        drawn_with(pane, text, Look { focused: true, preedit: "", blink: true, contrast: 1.0 })
    }

    fn drawn_with(pane: &mut Pane, text: &mut Text, look: Look) -> Shot {
        pane.copy(look, Instant::now());
        let cells = text.cells(16.0, 1.0);
        pane.screen.build(text, &cells);
        let (width, height) = (SIZE.columns as i32 * cells.width, SIZE.rows as i32 * cells.height);
        let mut quads = Vec::new();
        pane.screen.draw((0, 0), Rect { x: 0, y: 0, width, height }, 255, &mut quads);
        software::capture((width as u32, height as u32), text, &quads)
    }

    #[test]
    fn a_running_pane_takes_new_colours_and_keeps_those_its_program_set() {
        // Two rows of colour: one its program chose, one of the theme.
        let (mut pane, news) = pane("seq 90; printf '\\033]4;1;#010203\\007\\033[H\\033[41m\\033[K\\r\\n\\033[44m\\033[K\\033[2;3H'; read a");
        // No number printed before ends there.
        while !pane.with(|t| (t.cursor().row, t.cursor().column) == (1, 2)) {
            assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
            pane.listen();
        }
        // As if a theme before had set colours that the next one lacks.
        for slot in [Slot::Indexed(4), Slot::Indexed(200)] {
            pane.shared.terminal.lock().palette_mut().set_theme(slot, [9, 9, 9]);
        }
        let mut text = Text::new(TextOptions::default(), 2048);
        let ends = |shot: &Shot| [0, 1].map(|row| shot.at(shot.width - 1, (row * 2 + 1) * shot.height / 10));
        assert_eq!(ends(&drawn(&mut pane, &mut text)), [[1, 2, 3, 255], [9, 9, 9, 255]]);
        pane.restyle(&Theme::built_in(), Rules { scrollback: 10, ..LINES });
        assert_eq!(ends(&drawn(&mut pane, &mut text)), [[1, 2, 3, 255], [0x6d, 0x9b, 0xe0, 255]]);
        let plain = ori_vt::palette::Palette::default().get(Slot::Indexed(200));
        assert_eq!(pane.with(|t| (t.palette().get(Slot::Indexed(200)), t.grid().scrollback())), (plain, 10));
    }

    #[test]
    fn bold_text_has_the_colours_that_are_settled_for_it_and_a_program_has_the_last_word() {
        // Full blocks: red and bold, red, bold without a colour, and bold in one above the first eight.
        let (mut pane, news) = pane("printf '\\033[1;31m█\\033[0;31m█\\033[0;1m█\\033[1;38;5;9m█\\033[0m'; read a; printf '\\033]5;0;#010203\\007.'; read a");
        let wait = |pane: &mut Pane, place| {
            while pane.with(|t| (t.cursor().row, t.cursor().column)) != place {
                assert_eq!(news.recv_timeout(Duration::from_secs(20)).unwrap(), News::Output);
                pane.listen();
            }
        };
        wait(&mut pane, (0, 4));
        let mut text = Text::new(TextOptions::default(), 2048);
        let mut colors = |pane: &mut Pane| {
            let shot = drawn(pane, &mut text);
            [0, 1, 2, 3].map(|at| shot.at((at * 2 + 1) * shot.width / 40, shot.height / 10))
        };
        let [red, same, plain, bright] = colors(&mut pane);
        assert!(red == same && red != bright);
        let settled = Rules { bold_is_bright: true, bold_text: Some([7, 8, 9]), ..LINES };
        pane.restyle(&Theme::built_in(), settled);
        assert_eq!(colors(&mut pane), [bright, red, [7, 8, 9, 255], bright]);
        pane.write(b"\n".to_vec());
        // What was typed shows as a new line first.
        wait(&mut pane, (1, 1));
        assert_eq!(colors(&mut pane), [bright, red, [1, 2, 3, 255], bright]);
        pane.restyle(&Theme::built_in(), Rules { bold_is_bright: true, ..LINES });
        assert_eq!(colors(&mut pane)[2], [1, 2, 3, 255]);
        pane.restyle(&Theme::built_in(), LINES);
        assert_eq!(colors(&mut pane)[..2], [red, red]);
        assert_ne!(plain, [7, 8, 9, 255]);
    }

    #[test]
    fn a_program_gets_a_line_of_its_own_and_sums_of_the_screen_only_as_settled() {
        let mut terminal = Terminal::new(grid_size(SIZE), 0);
        let mut asks = |rules: Rules| {
            rules.apply(&mut terminal);
            terminal.take_replies();
            terminal.advance(b"\x1b[2$~\x1b[7;1;1;1;1;1*y");
            (terminal.status_line().is_some(), !terminal.take_replies().is_empty())
        };
        assert_eq!(asks(LINES), (true, false));
        // One that is there already goes as well.
        assert_eq!(asks(Rules { status_lines: false, ..LINES }), (false, false));
        assert_eq!(asks(Rules { sums: true, ..LINES }), (true, true));
    }

    #[test]
    fn a_program_says_what_function_keys_type_only_as_settled() {
        for (key_texts, told) in [(true, "\x1b[?20n"), (false, "\x1b[?21n")] {
            let mut terminal = Terminal::new(grid_size(SIZE), 0);
            Rules { key_texts, ..LINES }.apply(&mut terminal);
            // A text for F6 that leaves room for others, and then whether they may come.
            terminal.advance(b"\x1bP0;1;1|17/6c\x1b\\\x1b[?25n");
            assert_eq!(String::from_utf8(terminal.take_replies()).unwrap(), told);
        }
    }

    #[test]
    fn the_oldest_pictures_go_where_less_memory_is_settled_for_them() {
        let mut terminal = Terminal::new(grid_size(SIZE), 0);
        let mut held = |pictures, add: &str| {
            Rules { pictures, ..LINES }.apply(&mut terminal);
            terminal.advance(add.as_bytes());
            [1, 2, 3].map(|id| terminal.graphics().image(id).is_some())
        };
        // 50 by 50 pixels of four bytes, all zero.
        let add = |id: u32| format!("\x1b_Ga=t,i={id},s=50,v=50;{}\x1b\\", "A".repeat(13_334) + "==");
        assert_eq!(held(MOST_HELD, &(add(1) + &add(2))), [true, true, false]);
        assert_eq!(held(25_000, &add(3)), [false, true, true]);
        assert_eq!(held(15_000, ""), [false, false, true]);
        assert_eq!(held(0, &add(1)), [false; 3]);
    }

    #[test]
    fn the_cursor_keeps_its_shape_without_the_keyboard_if_that_is_wanted() {
        let (mut pane, news) = pane("");
        finish(&news);
        let mut text = Text::new(TextOptions::default(), 2048);
        let mut shot = |pane: &mut Pane, focused| {
            drawn_with(pane, &mut text, Look { focused, preedit: "", blink: true, contrast: 1.0 })
        };
        let bar = UsualCursor { shape: CursorShape::Bar, blinks: None };
        pane.set_cursor(bar, true);
        let (with, without) = (shot(&mut pane, true), shot(&mut pane, false));
        assert!(with != without);
        pane.set_cursor(bar, false);
        assert!(shot(&mut pane, false) == with);
        // It does not blink where the keyboard is not.
        pane.set_cursor(UsualCursor { blinks: Some(true), ..bar }, false);
        assert!(pane.blinks(true) && !pane.blinks(false));
    }

    #[test]
    fn output_held_back_is_shown_once_complete_or_overdue() {
        let (mut pane, news) = pane("printf '\\033[?2026hhalf'; read a");
        while !pane.with(|t| t.mode(Mode::Synchronized)) {
            news.recv_timeout(Duration::from_secs(20)).unwrap();
            pane.listen();
        }
        let look = Look { focused: true, preedit: "", blink: true, contrast: 1.0 };
        let now = Instant::now();
        assert_eq!(pane.copy(look, now), (false, Some(now + HOLD)));
        assert_eq!(pane.copy(look, now + HOLD), (true, None));
    }

    #[test]
    fn one_that_rested_looks_as_before_at_once_even_while_output_is_held_back() {
        let (mut pane, news) = pane("printf '\\033[31mred'");
        finish(&news);
        let mut text = Text::new(TextOptions::default(), 2048);
        let before = drawn(&mut pane, &mut text);
        assert!(pane.is_drawn());
        pane.rest();
        assert!(!pane.is_drawn());
        pane.shared.terminal.lock().advance(b"\x1b[?2026h");
        assert!(drawn(&mut pane, &mut text) == before);
        assert!(pane.is_drawn());
    }

    #[test]
    fn memory_goes_back_after_many_lines_went_and_not_for_each_clear() {
        let (many, mut shed) = (Shed::MANY, Shed::default());
        let mut due = |lines| {
            shed.follow(lines);
            std::mem::take(&mut shed.due)
        };
        // Filling it, clearing it, and clearing it over and over with little in it.
        let told: Vec<_> = [0, many / 2, many, 0, 0, many - 1, 0, many - 1, 0, 2 * many, many].into_iter().map(&mut due).collect();
        assert_eq!(told.iter().enumerate().filter(|(_, due)| **due).map(|(at, _)| at).collect::<Vec<_>>(), [3, 10]);
    }
}
