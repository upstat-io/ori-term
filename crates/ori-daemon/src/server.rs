//! The daemon itself: one thread that waits for windows, one for each window and one for
//! each shell. All of them sleep until something happens.

use crate::client::Daemon;
use crate::ends::Ends;
use crate::shared::{Out, Rest, Shared};
use crate::system::{self, FETCHES, Line, Listener, Note, Waker, private};
use crate::wire::{Ask, Listed, PROTOCOL, ShellId, Tell, With, receive, send, unpack};
use crate::{LINES, fitting, gate, longest, state_of};
use crate::views::Counts;
use anyhow::{Context, Result, bail};
use ori_pty::{Program, give_back, Session, Sink, Size, Source, Spec, Terminal, Variables, Writer};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

type Client = Arc<Mutex<Line>>;

struct Shell {
    terminal: Terminal,
    pid: Option<u32>,
    note: Note,
    /// How many lines above the screen are kept of it while no window has it alone.
    lines: usize,
    now: Now,
    /// The last window that had it.
    of: u64,
    /// It runs on though the last window that shows it closes it. A window that was closed is
    /// still there for a while, and only watches. The person has not ended a shell with that if
    /// the window in which they typed has gone and left it running.
    goes_on: bool,
}

enum Now {
    /// A window has it, by its number.
    Held(u64),
    /// The last of several gets it back. Until it says that it reads it, what it typed still
    /// comes this way, and waits here with the state.
    Handing(u64, Rest),
    /// Several show it.
    Shared(Arc<Shared>),
    Left(Keeper),
    /// It is on its way from one to the other.
    Between,
}

impl Now {
    /// The one window that has it.
    fn holder(&self) -> Option<u64> {
        match self {
            Self::Held(id) | Self::Handing(id, _) => Some(*id),
            _ => None,
        }
    }

    fn is(&self, shared: &Arc<Shared>) -> bool {
        matches!(self, Self::Shared(now) if Arc::ptr_eq(now, shared))
    }
}

/// One that waits to show a shell beside others.
struct Joining {
    id: u64,
    size: Size,
    watches: bool,
    counts: Counts,
}

/// A line on which a window shows one shell beside others.
struct View {
    shell: ShellId,
    /// Goes out in this order, by a thread of its own.
    line: Sender<Out>,
    /// Ends once all that is out, or cannot be.
    writes: thread::JoinHandle<()>,
    /// While others show it too. That may be longer than the shell is known here, as it is with
    /// a window that has one alone: what it started may print on.
    shared: Option<Arc<Shared>>,
}

#[derive(Default)]
struct State {
    shells: HashMap<ShellId, Shell>,
    clients: HashMap<u64, Client>,
    /// Those that give up what another asks for.
    yielding: HashSet<u64>,
    /// Who waits for a shell that was asked back.
    wanting: HashMap<ShellId, (u64, Client)>,
    /// Those that can go on with a shell that others show as well.
    sharing: HashSet<u64>,
    /// Those that take what comes in parts, by each line.
    parting: HashSet<u64>,
    /// The first line of the window, for each further one.
    beside: HashMap<u64, u64>,
    /// Who waits to show a shell with whoever has it.
    joining: HashMap<ShellId, Vec<Joining>>,
    /// Those whose window was asked to share them.
    asked: HashSet<ShellId>,
    views: HashMap<u64, View>,
    /// What is on its way to a window that has to fetch it, by the window.
    handing: HashMap<(u64, ShellId), Arc<(Terminal, Note)>>,
    /// What each window kept, until the last shell that it had is gone.
    kept: HashMap<u64, String>,
    /// The last given out, to shells and windows alike.
    numbers: u64,
    /// Whether there was ever anything to do.
    used: bool,
}

impl State {
    fn number(&mut self) -> u64 {
        self.used = true;
        self.numbers += 1;
        self.numbers
    }

    /// The line on which the same window says how it is.
    fn window(&self, id: u64) -> u64 {
        self.beside.get(&id).copied().unwrap_or(id)
    }
}

struct Server {
    /// Where the socket is.
    folder: PathBuf,
    /// Has the first thread look whether anything is left to do.
    waker: Waker,
    ends: Ends,
    state: Mutex<State>,
    /// One shell at a time comes to be shown by several, or by several no more, and nothing is
    /// typed into one of those meanwhile. Nobody waits for a window while it has this.
    moving: Mutex<()>,
}

/// Reads a shell that no window has, so that it can print on, and answers what it asks.
struct Keeper {
    session: Session,
    screen: Arc<Mutex<ori_vt::Terminal>>,
    /// As its window had it.
    size: Size,
    /// The window died, and with it all that was shown.
    blank: bool,
    /// The console is asked what it shows, in its place.
    #[cfg(windows)]
    looks: Option<system::Looks>,
}

struct Reader {
    screen: Arc<Mutex<ori_vt::Terminal>>,
    writer: Writer,
    #[cfg(windows)]
    passing: Option<Arc<Mutex<system::Passing>>>,
}

impl Reader {
    #[cfg(unix)]
    fn read(&mut self, bytes: &[u8]) -> MutexGuard<'_, ori_vt::Terminal> {
        let mut screen = lock(&self.screen);
        screen.advance(bytes);
        screen
    }

    #[cfg(windows)]
    fn read(&mut self, bytes: &[u8]) -> MutexGuard<'_, ori_vt::Terminal> {
        let mut screen = lock(&self.screen);
        match &self.passing {
            None => screen.advance(bytes),
            Some(passing) => {
                let mut passing = lock(passing);
                passing.pass(bytes, &mut screen);
                let over = passing.is_over();
                drop(passing);
                self.passing = self.passing.take().filter(|_| !over);
            }
        }
        screen
    }
}

impl Sink for Reader {
    fn output(&mut self, bytes: &[u8]) {
        let mut screen = self.read(bytes);
        // There is nobody to tell.
        screen.take_events();
        let replies = screen.take_replies();
        drop(screen);
        if !replies.is_empty() {
            self.writer.answer(replies);
        }
    }

    fn exited(&mut self, _: u32) {}
}

impl Keeper {
    fn new(terminal: &Terminal, pid: Option<u32>, state: &[u8], lines: usize, blank: bool) -> Result<Self> {
        let size = terminal.size()?;
        let now = if blank { system::set_aside(terminal, size)? } else { size };
        let screen = screen_of(now, cell(size), state, lines, terminal.redraws());
        let screen = Arc::new(Mutex::new(screen));
        #[cfg(windows)]
        let looks = if blank { system::Looks::at(terminal) } else { None };
        #[cfg(windows)]
        let passing = looks.as_ref().map(|l| l.passing.clone());
        let reader = |writer| Reader {
            screen: screen.clone(),
            writer,
            #[cfg(windows)]
            passing,
        };
        // Its own thread hears of the end from the program itself.
        let session = Session::over(terminal.copy()?, pid, channel().1, reader)?;
        Ok(Self {
            session,
            screen,
            size,
            blank,
            #[cfg(windows)]
            looks,
        })
    }

    /// Stops reading, and gives all that was, to one that takes `parts` or does not. What comes
    /// after that is for the next. It may wait for a console that is asked what it shows, so
    /// nothing may be locked that others need.
    fn stop(self, parts: bool) -> Vec<u8> {
        #[cfg(windows)]
        self.looks.iter().for_each(system::Looks::wait);
        self.session.stop();
        let mut screen = lock(&self.screen);
        #[cfg(windows)]
        self.looks.into_iter().for_each(|looks| looks.end(&mut screen));
        screen.resize(cells(self.size), cell(self.size));
        if self.blank { fitting(&mut screen, longest(parts), system::after_a_death) } else { state_of(&mut screen, parts) }
    }
}

/// One that goes on from a state, and holds so many lines above the screen.
pub fn screen(size: Size, cell: (u16, u16), state: &[u8], lines: usize) -> ori_vt::Terminal {
    screen_of(size, cell, state, lines, cfg!(windows))
}

/// Whether a console stands between it and its programs that can be told to clear.
#[cfg(windows)]
fn clears(terminal: &Terminal) -> bool {
    terminal.clears()
}

#[cfg(unix)]
fn clears(_: &Terminal) -> bool {
    false
}

/// The same of a terminal that draws its screen again itself, or does not.
fn screen_of(size: Size, cell: (u16, u16), state: &[u8], lines: usize, redraws: bool) -> ori_vt::Terminal {
    let mut screen = ori_vt::Terminal::new(cells(size), lines);
    screen.set_redrawn(redraws);
    screen.resize(cells(size), cell);
    screen.go_on(state);
    screen
}

pub fn cells(size: Size) -> ori_vt::grid::Size {
    ori_vt::grid::Size { rows: size.rows.max(1).into(), columns: size.columns.max(1).into() }
}

pub fn cell(size: Size) -> (u16, u16) {
    (size.width / size.columns.max(1), size.height / size.rows.max(1))
}

/// The daemon as a process of its own. It says on its output that it is there, and then
/// leaves the terminal and the folder it was started in.
pub fn run(path: &Path) -> Result<()> {
    #[cfg(windows)]
    if let Some(read) = system::read_if_asked() {
        return read;
    }
    // An app of another version has started this one if its own file was replaced under it. It
    // would not be understood, and owns its programs itself if it hears so.
    if Daemon::socket(path.parent().unwrap_or(path)) != path {
        bail!("Cannot start background sessions (protocol {PROTOCOL}) at {}: another version uses it. Stop that version or use a new address.", path.display());
    }
    let ready = || -> Result<()> {
        system::leave()?;
        writeln!(std::io::stdout(), "ready")?;
        system::hush()
    };
    serve(path, ready)?;
    // The next daemon can begin by now.
    system::until_closed();
    Ok(())
}

/// Serves until there is neither a shell nor a window left. `ready` is called once windows
/// can come.
pub fn serve(path: &Path, ready: impl FnOnce() -> Result<()>) -> Result<()> {
    private(path)?;
    let (listener, waker) = Listener::bind(path)?;
    ready()?;
    let server = Arc::new(Server { folder: path.parent().unwrap_or(path).into(), waker, ends: Ends::default(), moving: Mutex::default(), state: Mutex::new(State { numbers: first()?, ..State::default() }) });
    loop {
        if let Some(stream) = listener.next()? {
            let server = server.clone();
            let _ = thread::Builder::new().name("client".into()).stack_size(256 << 10).spawn(move || server.client(stream));
        }
        if server.is_over() {
            let gate = gate(path)?;
            if gate.try_lock().is_ok() {
                // None that is counted can come now, and one may have until now.
                if server.is_over() {
                    listener.end();
                    return Ok(());
                }
            } else {
                // A window is about to come. If it does not, this is seen to once more.
                let server = server.clone();
                thread::Builder::new().name("gate".into()).stack_size(128 << 10).spawn(move || {
                    let _ = gate.lock();
                    drop(gate);
                    server.wake();
                })?;
            }
        }
    }
}

impl Server {
    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    /// Whether there was something to do, and is no more.
    fn is_over(&self) -> bool {
        let state = self.state();
        state.used && state.shells.is_empty() && state.clients.is_empty()
    }

    /// Lets go of what windows kept that are gone, and all that they had.
    fn forget(&self) {
        let mut state = self.state();
        let State { kept, clients, shells, .. } = &mut *state;
        kept.retain(|id, _| clients.contains_key(id) || shells.values().any(|s| s.of == *id));
    }

    fn wake(&self) {
        self.waker.wake();
    }

    fn look(&self) {
        if self.is_over() {
            self.wake();
        }
    }

    fn client(self: &Arc<Self>, stream: Line) {
        if !system::may_come(&stream) {
            return;
        }
        let Ok(client) = stream.try_clone().map(|s| Arc::new(Mutex::new(s))) else { return };
        // Only one that says something is a window.
        let Ok(Some(first)) = receive(&stream) else { return };
        if !system::may_ask(&stream) {
            return;
        }
        let id = {
            let mut state = self.state();
            let id = state.number();
            state.clients.insert(id, client.clone());
            id
        };
        let mut next = Some(first);
        while let Some(received) = next {
            let lets_go = matches!(received.message, Ok(Ask::End { .. } | Ask::Leave { .. }));
            let done = match received.message {
                Ok(ask) => self.answer(id, &client, ask, &received.rest),
                Err(error) => Err(error.into()),
            };
            if let Err(error) = done
                && send(&lock(&client), &Tell::Refused { why: format!("{error:#}") }, With::default()).is_err()
            {
                break;
            }
            // The next may come after days, and the state of a shell is long.
            drop(received.rest);
            // Nothing more is asked on the line of one shell after this. The window shuts it too,
            // but a Mac does not always wake one who begins to read just then, and both sides would
            // wait for each other for good.
            let view = if lets_go { self.state().views.remove(&id) } else { None };
            if let Some(View { line, writes, .. }) = view {
                drop(line);
                let _ = writes.join();
                let _ = stream.shutdown(Shutdown::Both);
                // Closed with something unread in it, it would take from the window what that has
                // not read yet either.
                let _ = std::io::copy(&mut &stream, &mut std::io::sink());
                break;
            }
            next = receive(&stream).unwrap_or(None);
        }
        // Or it would still be open for a moment when the next daemon begins.
        let _ = stream.shutdown(Shutdown::Both);
        self.left(id);
        self.look();
    }

    fn answer(self: &Arc<Self>, id: u64, client: &Client, ask: Ask, rest: &[u8]) -> Result<()> {
        let tell = |tell: Tell| send(&lock(client), &tell, With::default());
        match ask {
            Ask::Hello { shares, beside, parts, .. } => {
                let mut state = self.state();
                if shares {
                    state.sharing.insert(id);
                }
                if parts {
                    state.parting.insert(id);
                }
                if let Some(first) = beside {
                    state.beside.insert(id, first);
                }
                drop(state);
                tell(Tell::Hello { protocol: PROTOCOL, version: env!("CARGO_PKG_VERSION").into(), line: Some(id), clears: true, shares: true, holds: true })
            }
            Ask::Start { spec, size } => self.start(id, client, &spec, size, &unpack(rest)?),
            Ask::Yields => {
                self.state().yielding.insert(id);
                Ok(())
            }
            Ask::Take { shell } => match self.ask_back(id, client, shell) {
                true => Ok(()),
                false => self.take(id, client, shell),
            },
            Ask::Leave { shell } => {
                if !self.part(id, false) {
                    self.leave(id, shell, Some(rest));
                }
                Ok(())
            }
            Ask::End { shell } => {
                if self.part(id, true) {
                    return Ok(());
                }
                let mut state = self.state();
                // A window ends its own, or one that nobody has.
                let may = state.shells.get(&shell).is_some_and(|s| s.now.holder().is_none_or(|other| other == id) && !matches!(s.now, Now::Shared(_)));
                let ended = may.then(|| state.shells.remove(&shell));
                drop(state);
                // Closing the last copy of its terminal is what tells it.
                drop(ended);
                Ok(())
            }
            Ask::Got { shell } => {
                let got = self.state().handing.remove(&(id, shell));
                drop(got);
                self.is_there(id, shell);
                Ok(())
            }
            Ask::Join { shell, size, watches, counts } => {
                self.follow(id, client, shell)?;
                self.state().joining.entry(shell).or_default().push(Joining { id, size, watches, counts });
                self.serve(shell);
                Ok(())
            }
            Ask::Give { shell, size, watches, counts } => {
                self.follow(id, client, shell)?;
                let given = self.give(Joining { id, size, watches, counts }, shell, rest);
                self.serve(shell);
                // Who asked for it may have gone meanwhile.
                self.change(id, |_| ());
                given
            }
            Ask::Keeps { shell } => {
                let mut state = self.state();
                state.asked.remove(&shell);
                state.refuse(shell, "the window that shows the background session cannot share it");
                Ok(())
            }
            Ask::Typed { answer } => {
                self.typed(id, rest, answer);
                Ok(())
            }
            Ask::Clear { screen_too } => {
                self.clear(id, screen_too);
                Ok(())
            }
            Ask::Hold { shell, lines } => {
                self.hold(id, shell, lines);
                Ok(())
            }
            Ask::Read { length } => {
                self.change(id, |shared| shared.change(|views| views.read(id, length)));
                Ok(())
            }
            Ask::Watch { on } => {
                if !on {
                    let mut state = self.state();
                    let State { shells, views, .. } = &mut *state;
                    // The person has it back.
                    if let Some(known) = views.get(&id).and_then(|v| shells.get_mut(&v.shell)) {
                        known.goes_on = false;
                    }
                }
                self.change(id, |shared| shared.change(|views| views.watch(id, on)));
                Ok(())
            }
            Ask::Choose => {
                self.change(id, |shared| shared.change(|views| views.choose(id)));
                Ok(())
            }
            Ask::Count { counts } => {
                self.change(id, |shared| shared.change(|views| views.count(counts)));
                Ok(())
            }
            Ask::Resize { shell, size } => {
                if self.change(id, |shared| shared.change(|views| views.resize(id, size))) {
                    return Ok(());
                }
                let held = |s: &&Shell| s.now.holder() == Some(id);
                let terminal = self.state().shells.get(&shell).filter(held).map(|s| s.terminal.copy()).transpose()?;
                // Nobody waits for an answer, and one that is just ending needs no size.
                let _ = terminal.map(|t| t.resize(size));
                Ok(())
            }
            Ask::ClearAround { shell } => {
                #[cfg(windows)]
                {
                    let held = |s: &&Shell| s.now.holder() == Some(id);
                    let terminal = self.state().shells.get(&shell).filter(held).map(|s| s.terminal.copy()).transpose()?;
                    let _ = terminal.map(|t| t.clear());
                }
                #[cfg(unix)]
                let _ = shell;
                Ok(())
            }
            Ask::Keep => {
                let windows = String::from_utf8(rest.into())?;
                self.state().kept.insert(id, windows);
                Ok(())
            }
            Ask::SetDown { shells } => {
                let windows = String::from_utf8(rest.into())?;
                let mut state = self.state();
                // As if a window of its own had kept it and gone.
                let of = state.number();
                state.kept.insert(of, windows);
                for shell in shells {
                    // Another window may have taken it already.
                    if let Some(known) = state.shells.get_mut(&shell).filter(|s| matches!(s.now, Now::Left(_))) {
                        known.of = of;
                    }
                }
                drop(state);
                self.forget();
                Ok(())
            }
            Ask::List => {
                let state = self.state();
                let mut shells: Vec<_> = state.shells.iter().map(|(&shell, s)| Listed { shell, pid: s.pid, held: !matches!(s.now, Now::Left(_)) }).collect();
                shells.sort_unstable_by_key(|s| s.shell);
                let gone = state.kept.iter().filter(|(id, _)| !state.clients.contains_key(id));
                let kept = gone.map(|(_, windows)| windows.clone()).collect();
                let listed = Tell::Listed { shells, kept };
                drop(state);
                tell(listed)
            }
        }
    }

    fn start(self: &Arc<Self>, id: u64, client: &Client, spec: &Spec, size: Size, variables: &Variables) -> Result<()> {
        let (program, terminal) = Program::start(spec, size, Some(variables))?;
        let shell = ShellId(self.state().number());
        let note = system::note(&self.folder, shell.0)?;
        let (pid, redraws, clears, handed) = (program.pid(), terminal.redraws(), clears(&terminal), (terminal.copy()?, note.copy()?));
        self.state().shells.insert(shell, Shell { terminal, pid, note, lines: LINES, now: Now::Held(id), of: id, goes_on: false });
        let sent = self.hand(id, client, &Tell::Started { shell, pid, redraws, clears }, shell, handed, &[]);
        if sent.is_err() {
            // Nobody knows of it.
            self.state().shells.remove(&shell);
        }
        // After that message, so that no window hears of the end of one it does not know.
        let server = self.clone();
        self.ends.wait(program, move |code| server.ended(shell, code))?;
        sent
    }

    /// Sends a message with a terminal, which stays open here for as long as it has to.
    fn hand(&self, id: u64, client: &Client, tell: &Tell, shell: ShellId, handed: (Terminal, Note), state: &[u8]) -> Result<()> {
        let handed = Arc::new(handed);
        if FETCHES {
            // Before it is told, as it may be fetched at once.
            self.state().handing.insert((id, shell), handed.clone());
        }
        let sent = send(&lock(client), tell, With { rest: state, handed: Some(&handed) });
        if sent.is_err() {
            self.state().handing.remove(&(id, shell));
        }
        sent
    }

    fn ended(self: &Arc<Self>, shell: ShellId, code: u32) {
        // Or whoever gets the shell just now would never hear of it.
        let still = lock(&self.moving);
        let mut state = self.state();
        let known = state.shells.remove(&shell);
        let wanting = state.wanting.remove(&shell);
        state.asked.remove(&shell);
        state.refuse(shell, "the background session just ended");
        let tell = Tell::Exited { shell, code };
        let holder = known.as_ref().and_then(|s| s.now.holder()).and_then(|id| state.tell(id, tell));
        drop(state);
        if let Some(Shell { now: Now::Shared(shared), .. }) = &known {
            shared.ended(code);
        }
        // Only then was there a copy of it here.
        let copied = known.as_ref().is_some_and(|s| s.now.holder().is_none());
        drop((known, still));
        if copied {
            give_back();
        }
        if let Some(client) = holder {
            let _ = send(&lock(&client), &Tell::Exited { shell, code }, With::default());
        }
        wanting.into_iter().for_each(|(_, client)| refuse(&client, "the background session just ended"));
        self.forget();
        self.look();
    }

    /// Has the one that holds a shell give it up, if it does that. The answer comes once it did.
    fn ask_back(&self, id: u64, client: &Client, shell: ShellId) -> bool {
        let mut state = self.state();
        let holder = match state.shells.get(&shell).map(|s| &s.now) {
            // The window that has it is asked on its first line.
            Some(Now::Held(holder)) if *holder != id && state.yielding.contains(&state.window(*holder)) => state.window(*holder),
            _ => return false,
        };
        let Some(holder) = state.clients.get(&holder).cloned() else { return false };
        let before = state.wanting.insert(shell, (id, client.clone()));
        drop(state);
        before.into_iter().for_each(|(_, client)| refuse(&client, "another window took the background session at the same time"));
        // If it is just leaving, its shells are left all the same.
        let _ = send(&lock(&holder), &Tell::Wanted { shell }, With::default());
        true
    }

    /// Gives a shell that was just left to whoever waits for it.
    fn hand_on(self: &Arc<Self>, shell: ShellId) {
        let Some((id, client)) = self.state().wanting.remove(&shell) else { return };
        if let Err(why) = self.take(id, &client, shell) {
            refuse(&client, &format!("{why:#}"));
        }
        self.serve(shell);
        // Who asked for it may have gone before it had it.
        if !self.state().clients.contains_key(&id) {
            self.leave(id, shell, None);
        }
    }

    fn take(self: &Arc<Self>, id: u64, client: &Client, shell: ShellId) -> Result<()> {
        let keeper = {
            let mut state = self.state();
            let known = state.shells.get_mut(&shell).context("the background session no longer exists")?;
            match std::mem::replace(&mut known.now, Now::Between) {
                Now::Left(keeper) => keeper,
                other => {
                    known.now = other;
                    bail!("the background session is already shown in another window");
                }
            }
        };
        let (blank, size) = (keeper.blank, keeper.size);
        let parts = self.state().parting.contains(&id);
        let shown = keeper.stop(parts);
        let mut state = self.state();
        // It may have ended meanwhile.
        let known = state.shells.get_mut(&shell).context("the background session just ended")?;
        (known.now, known.of, known.goes_on) = (Now::Held(id), id, false);
        let (pid, redraws, clears, handed) = (known.pid, known.terminal.redraws(), clears(&known.terminal), (known.terminal.copy()?, known.note.copy()?));
        drop(state);
        if blank {
            if cfg!(windows) && !redraws {
                // Its programs hear nothing of a size that it has, and nobody else draws again.
                handed.0.resize(Size { rows: size.rows.saturating_add(1), ..size })?;
            }
            handed.0.resize(size)?;
        }
        self.forget();
        let sent = self.hand(id, client, &Tell::Taken { shell, pid, size, blank, redraws, clears }, shell, handed, &shown);
        if sent.is_err() {
            // Nobody reads it otherwise.
            self.leave(id, shell, (!blank).then_some(&shown));
        }
        // This may wait for the next one for days.
        drop(shown);
        give_back();
        sent
    }

    /// Without a state it is as its note says, and shows nothing.
    fn leave(self: &Arc<Self>, id: u64, shell: ShellId, given: Option<&[u8]>) {
        let mut state = self.state();
        if let Some(known) = state.shells.get_mut(&shell).filter(|s| s.now.holder() == Some(id)) {
            let kept = if let Now::Handing(_, rest) = &mut known.now {
                // It has not read any of it itself, so nothing is newer than what was kept.
                let rest = std::mem::take(rest);
                known.keep(&rest)
            } else {
                let noted = if given.is_none() { known.note.read().unwrap_or_default() } else { Vec::new() };
                Keeper::new(&known.terminal, known.pid, given.unwrap_or(&noted), known.lines, given.is_none())
            };
            match kept {
                Ok(keeper) => (known.now, known.goes_on) = (Now::Left(keeper), true),
                // Without a reader it would hang for ever.
                Err(_) => drop(state.shells.remove(&shell)),
            }
        }
        state.asked.remove(&shell);
        drop(state);
        self.hand_on(shell);
        self.serve(shell);
    }

    /// A window is gone. What it had runs on.
    fn left(self: &Arc<Self>, id: u64) {
        self.state().joining.values_mut().for_each(|all| all.retain(|j| j.id != id));
        self.part(id, false);
        let held: Vec<_> = {
            let mut state = self.state();
            state.clients.remove(&id);
            state.yielding.remove(&id);
            state.sharing.remove(&id);
            state.parting.remove(&id);
            state.views.remove(&id);
            state.handing.retain(|(window, _), _| *window != id);
            state.shells.iter().filter(|(_, s)| s.now.holder() == Some(id)).map(|(&shell, _)| shell).collect()
        };
        held.into_iter().for_each(|shell| self.leave(id, shell, None));
        self.state().beside.remove(&id);
        self.forget();
    }

    /// Has a thread tell a window what comes of one shell, so that nobody else waits for it.
    fn follow(&self, id: u64, client: &Client, shell: ShellId) -> Result<()> {
        let mut state = self.state();
        if let Some(view) = state.views.get(&id) {
            if view.shell != shell {
                bail!("a line shows one background session");
            }
            return Ok(());
        }
        let ((line, outs), client) = (channel::<Out>(), client.clone());
        let writes = thread::Builder::new().name("view".into()).stack_size(128 << 10).spawn(move || {
            for Out { tell, rest, handed } in outs {
                let client = lock(&client);
                if send(&client, &tell, With { rest: &rest, handed: handed.as_ref() }).is_err() {
                    // It may still be there, and wait for what does not come. Now it counts as
                    // gone, and what it showed is read on here.
                    let _ = client.shutdown(Shutdown::Both);
                    return;
                }
            }
        })?;
        state.views.insert(id, View { shell, line, writes, shared: None });
        Ok(())
    }

    /// Does something with the shell that this line shows beside others. False if there is none.
    fn change(self: &Arc<Self>, id: u64, with: impl FnOnce(&Shared)) -> bool {
        let Some(shared) = self.state().shared(id) else { return false };
        with(&shared);
        self.settle(id, &shared);
        true
    }

    fn typed(&self, id: u64, bytes: &[u8], answer: bool) {
        let _still = lock(&self.moving);
        let mut state = self.state();
        if let Some(shared) = state.shared(id) {
            drop(state);
            return shared.typed(id, bytes, answer);
        }
        let Some(shell) = state.views.get(&id).map(|v| v.shell) else { return };
        if let Some(Now::Handing(to, rest)) = state.shells.get_mut(&shell).map(|s| &mut s.now)
            && *to == id
        {
            rest.typed.extend(bytes);
        }
    }

    /// A window that has it alone has the only copy, so nothing is to be done for that one.
    fn clear(&self, id: u64, screen_too: bool) {
        let _still = lock(&self.moving);
        let mut state = self.state();
        if let Some(shared) = state.shared(id) {
            drop(state);
            return shared.clear(id, screen_too);
        }
        let Some(shell) = state.views.get(&id).map(|v| v.shell) else { return };
        if let Some(Now::Handing(to, rest)) = state.shells.get_mut(&shell).map(|s| &mut s.now)
            && *to == id
        {
            rest.cleared = Some(screen_too || rest.cleared == Some(true));
        }
    }

    /// The window that has it alone says how much a copy holds. With others, or before them, one
    /// can only ask for more, or it would cut what they still want.
    fn hold(&self, id: u64, shell: ShellId, lines: usize) {
        let mut state = self.state();
        let window = state.window(id);
        let alone = state.shells.get(&shell).and_then(|s| s.now.holder()).is_some_and(|h| state.window(h) == window);
        let Some(known) = state.shells.get_mut(&shell) else { return };
        known.lines = if alone { lines } else { known.lines.max(lines) };
        if let Now::Shared(shared) = &known.now {
            let (shared, lines) = (shared.clone(), known.lines);
            drop(state);
            shared.hold(lines);
        }
    }

    /// Lets those show a shell who wait for that, as far as it can be now. To be called whenever
    /// it has changed hands.
    fn serve(self: &Arc<Self>, shell: ShellId) {
        #[cfg(windows)]
        {
            let state = self.state();
            let looks = state.shells.get(&shell).filter(|_| state.joining.contains_key(&shell)).and_then(|s| if let Now::Left(keeper) = &s.now { keeper.looks.clone() } else { None });
            drop(state);
            // Before anything is locked that those need who show other shells.
            looks.iter().for_each(system::Looks::wait);
        }
        let still = lock(&self.moving);
        let ask = self.join(shell);
        drop(still);
        if let Some(client) = ask {
            let _ = send(&lock(&client), &Tell::Share { shell }, With::default());
        }
    }

    /// Gives the window that has to be asked first, if it is not told in the order of a line.
    fn join(&self, shell: ShellId) -> Option<Client> {
        let mut state = self.state();
        if state.joining.get(&shell).is_none_or(Vec::is_empty) {
            state.joining.remove(&shell);
            return None;
        }
        let Some(known) = state.shells.get_mut(&shell) else {
            state.refuse(shell, "the background session no longer exists");
            return None;
        };
        let shared = match &mut known.now {
            // Whoever sees to it calls this again.
            Now::Between | Now::Handing(..) => return None,
            Now::Held(holder) => {
                let holder = *holder;
                if !state.sharing.contains(&holder) {
                    state.refuse(shell, "the background session is open in an app version that cannot share it");
                    return None;
                }
                return if state.asked.insert(shell) { state.tell(holder, Tell::Share { shell }) } else { None };
            }
            Now::Shared(shared) => shared.clone(),
            now @ Now::Left(_) => {
                let Now::Left(keeper) = std::mem::replace(now, Now::Between) else { return None };
                let (terminal, pid, lines) = (known.terminal.copy(), known.pid, known.lines);
                drop(state);
                let (blank, size) = (keeper.blank, keeper.size);
                let kept = keeper.stop(true);
                let shared = terminal.and_then(|terminal| {
                    if blank {
                        terminal.resize(size)?;
                    }
                    Shared::new(shell, &terminal, pid, size, &kept, lines, |_| ())
                });
                state = self.state();
                match (state.shells.get_mut(&shell), shared) {
                    (Some(known), Ok(shared)) => {
                        known.now = Now::Shared(shared.clone());
                        shared
                    }
                    (_, shared) => {
                        // It ended meanwhile, or nobody would read it.
                        let _ = shared.map(|s| s.finish());
                        drop(state.shells.remove(&shell));
                        state.refuse(shell, "the background session just ended");
                        return None;
                    }
                }
            }
        };
        let State { shells, joining, views, parting, .. } = &mut *state;
        let known = shells.get_mut(&shell)?;
        for one in joining.remove(&shell).into_iter().flatten() {
            let Some(view) = views.get_mut(&one.id) else { continue };
            let handed = if one.watches { None } else { known.terminal.copy().ok().zip(known.note.copy().ok()) };
            let _ = view.line.send(Out { handed, ..Tell::Joined { shell, pid: known.pid }.into() });
            view.shared = Some(shared.clone());
            known.goes_on &= one.watches;
            shared.change(|views| views.count(one.counts));
            shared.join(one.id, view.line.clone(), parting.contains(&one.id), |views| views.join(one.id, one.size, one.watches));
        }
        None
    }

    /// Whoever had a shell alone gives it back to show it with others.
    fn give(&self, by: Joining, shell: ShellId, given: &[u8]) -> Result<()> {
        let _still = lock(&self.moving);
        let mut state = self.state();
        // Only the window that has it was asked, on whichever line.
        let window = state.window(by.id);
        if !state.asked.contains(&shell) {
            bail!("nobody asked for the background session");
        }
        let holds = |s: &&mut Shell, state: &HashMap<u64, u64>| s.now.holder().is_some_and(|h| state.get(&h).copied().unwrap_or(h) == window);
        let State { shells, beside, asked, views, parting, .. } = &mut *state;
        let known = shells.get_mut(&shell).filter(|s| holds(s, beside)).context("the background session just ended")?;
        let view = views.get_mut(&by.id).context("the line is gone")?;
        let shared = Shared::new(shell, &known.terminal, known.pid, by.size, given, known.lines, |now| now.begin(by.id, view.line.clone(), parting.contains(&by.id), by.size, by.watches, by.counts))?;
        asked.remove(&shell);
        (known.now, known.of) = (Now::Shared(shared.clone()), window);
        view.shared = Some(shared);
        Ok(())
    }

    /// One of several goes, or was not one of them. `ends` if it closes the shell, which goes on
    /// if there are others, or if it is to go on without any.
    fn part(self: &Arc<Self>, id: u64, ends: bool) -> bool {
        let still = lock(&self.moving);
        let mut state = self.state();
        let Some((shell, shared)) = state.views.get_mut(&id).and_then(|v| Some((v.shell, v.shared.take()?))) else { return false };
        let typed = shared.may_type(id);
        let last = shared.part(id) == 0;
        let State { shells, views, .. } = &mut *state;
        let known = shells.get_mut(&shell).filter(|s| s.now.is(&shared));
        // Windows close and leave in no fixed order, so it is remembered who said what.
        let goes_on = known.is_some_and(|known| {
            if ends {
                known.goes_on &= !typed;
            } else if !views.iter().any(|(id, v)| v.shared.as_ref().is_some_and(|s| Arc::ptr_eq(s, &shared)) && shared.may_type(*id)) {
                known.goes_on = true;
            }
            known.goes_on
        });
        if last && ends && !goes_on {
            let known = state.shells.get(&shell).is_some_and(|s| s.now.is(&shared)).then(|| state.shells.remove(&shell));
            drop(state);
            shared.finish();
            drop((known, shared, still));
            self.look();
            return true;
        }
        let window = state.window(id);
        if let Some(known) = state.shells.get_mut(&shell) {
            known.of = window;
        }
        drop((state, still));
        self.settle_shell(shell, &shared);
        true
    }

    fn settle(self: &Arc<Self>, id: u64, shared: &Arc<Shared>) {
        // This is asked for all that is read, and is nearly never so.
        if shared.is_left().is_some() {
            let shell = self.state().views.get(&id).map(|v| v.shell);
            shell.into_iter().for_each(|shell| self.settle_shell(shell, shared));
        }
    }

    /// Hands a shell to the last that shows it, or keeps it if there is none.
    fn settle_shell(self: &Arc<Self>, shell: ShellId, shared: &Arc<Shared>) {
        let still = lock(&self.moving);
        let Some(last) = shared.is_left() else { return };
        let mut state = self.state();
        let Some(known) = state.shells.get_mut(&shell).filter(|s| s.now.is(shared)) else {
            drop(state);
            // The program has ended, and who still shows what it started goes on as it is.
            if last.is_none() {
                shared.finish();
            }
            return;
        };
        let handed = match (last, known.terminal.copy(), known.note.copy()) {
            (None, ..) => None,
            (Some(_), Ok(terminal), Ok(note)) => Some((terminal, note)),
            // It is as well off as it is.
            _ => return,
        };
        known.now = Now::Between;
        drop(state);
        let rest = shared.finish();
        let mut state = self.state();
        let window = last.map(|id| state.window(id));
        let State { shells, views, .. } = &mut *state;
        let Some(known) = shells.get_mut(&shell) else {
            // Somebody closed it.
            return;
        };
        if let Some((id, view)) = last.and_then(|id| Some((id, views.get_mut(&id)?))) {
            view.shared = None;
            (known.now, known.of) = (Now::Handing(id, rest), window.unwrap_or(id));
            let _ = view.line.send(Out { handed, ..Tell::Alone { shell }.into() });
            return;
        }
        match known.keep(&rest) {
            Ok(keeper) => known.now = Now::Left(keeper),
            Err(_) => drop(shells.remove(&shell)),
        }
        drop((state, still));
        self.hand_on(shell);
        self.serve(shell);
        self.forget();
        self.look();
    }

    /// The last of several reads the shell itself now, and all that it typed before is here.
    fn is_there(self: &Arc<Self>, id: u64, shell: ShellId) {
        let mut state = self.state();
        let State { shells, views, .. } = &mut *state;
        let Some(known) = shells.get_mut(&shell).filter(|s| matches!(s.now, Now::Handing(to, _) if to == id)) else {
            // It has ended meanwhile, and nobody is to wait for this.
            let _ = views.get(&id).map(|v| v.line.send(Tell::Yours.into()));
            return;
        };
        if let (Now::Handing(_, rest), Some(view)) = (std::mem::replace(&mut known.now, Now::Held(id)), views.get(&id)) {
            let _ = view.line.send(Out { rest: rest.typed.into(), ..Tell::Yours.into() });
        }
        drop(state);
        give_back();
        self.serve(shell);
    }
}

impl State {
    /// What this line shows beside others.
    fn shared(&self, id: u64) -> Option<Arc<Shared>> {
        self.views.get(&id)?.shared.clone()
    }

    /// Tells a window something of a shell that it has, behind all else that it is told of it.
    /// Gives back where to say it if there is no such line.
    fn tell(&self, id: u64, tell: Tell) -> Option<Client> {
        match self.views.get(&id) {
            Some(view) => {
                let _ = view.line.send(tell.into());
                None
            }
            None => self.clients.get(&id).cloned(),
        }
    }

    fn refuse(&mut self, shell: ShellId, why: &str) {
        for one in self.joining.remove(&shell).into_iter().flatten() {
            let _ = self.views.get(&one.id).map(|v| v.line.send(Tell::Refused { why: why.into() }.into()));
        }
    }
}

impl Shell {
    /// Reads it from here on, as nobody shows it any more.
    fn keep(&self, rest: &Rest) -> Result<Keeper> {
        let cleared = rest.cleared.map(|screen_too| -> Result<_> {
            let size = self.terminal.size()?;
            let mut screen = screen_of(size, cell(size), &rest.state, self.lines, self.terminal.redraws());
            screen.clear(screen_too);
            Ok(state_of(&mut screen, true))
        });
        let keeper = Keeper::new(&self.terminal, self.pid, cleared.transpose()?.as_ref().unwrap_or(&rest.state), self.lines, false)?;
        keeper.session.writer().write(&*rest.typed);
        Ok(keeper)
    }
}

fn refuse(client: &Client, why: &str) {
    let _ = send(&lock(client), &Tell::Refused { why: why.into() }, With::default());
}

/// Where numbers begin. No two daemons run in the same nanosecond, or give out more than one
/// in each, and what is written down of a shell means none of a later daemon.
fn first() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos() as u64)
}

/// What a thread that failed was changing is whole, as nothing here changes in steps.
fn lock<T>(shared: &Mutex<T>) -> MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use ori_pty::Host;

    const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };

    struct Hears(Sender<Vec<u8>>);

    impl Sink for Hears {
        fn output(&mut self, bytes: &[u8]) {
            let _ = self.0.send(bytes.into());
        }
        fn exited(&mut self, _: u32) {}
        fn state(&mut self) -> Option<Vec<u8>> {
            Some(Vec::new())
        }
    }

    /// A daemon, and a window that has two shells.
    struct Scene {
        folder: PathBuf,
        socket: PathBuf,
        serves: thread::JoinHandle<Result<()>>,
        window: Daemon,
        shell: Box<dyn Source>,
        other: Box<dyn Source>,
    }

    fn started(window: &Daemon, script: &str) -> Box<dyn Source> {
        let spec = Spec { command: ["/bin/sh", "-c", script].map(String::from).into(), ..Spec::default() };
        let (hears, heard) = channel();
        let shell = window.start(&spec, SIZE, Box::new(|_| Box::new(Hears(hears)))).unwrap();
        heard.recv().unwrap();
        shell
    }

    impl Scene {
        fn new(name: &str, script: &str) -> Self {
            let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
            let folder = checkout.join(format!(".local/test/{name}-{}", std::process::id()));
            let socket = Daemon::socket(&folder);
            private(&socket).unwrap();
            let (tell, told) = channel();
            let at = socket.clone();
            let serves = thread::spawn(move || serve(&at, || Ok(tell.send(())?)));
            told.recv().unwrap();
            let window = Daemon::connect(&socket, || unreachable!()).unwrap();
            let (shell, other) = (started(&window, script), started(&window, "echo go; exec cat"));
            Self { folder, socket, serves, window, shell, other }
        }

        /// Another window, by its bare line.
        fn line(&self) -> Line {
            let line = system::connect(&self.socket).unwrap();
            send(&line, &crate::client::hello(PROTOCOL, None), With::default()).unwrap();
            assert!(matches!(next(&line), Tell::Hello { .. }));
            line
        }

        /// The same, that shows the shell too and answers for it.
        fn beside(&self) -> Line {
            let line = self.line();
            let shell = ShellId(self.shell.number().unwrap());
            send(&line, &Ask::Join { shell, size: SIZE, watches: false, counts: Counts::default() }, With::default()).unwrap();
            while !matches!(next(&line), Tell::Again { .. }) {}
            send(&line, &Ask::Typed { answer: false }, With { rest: b"one\n", handed: None }).unwrap();
            while !matches!(next(&line), Tell::Answers { on: true }) {}
            line
        }

        /// Waits until the shells are so.
        fn until(&self, is: impl Fn(&[Listed]) -> bool) {
            let begun = std::time::Instant::now();
            while !is(&self.window.list().unwrap().0) {
                assert!(begun.elapsed().as_secs() < 60, "nobody has the shell");
                thread::yield_now();
            }
        }

        fn end(self) {
            let other = self.other.number();
            // The other shell of the window has noticed nothing.
            assert!(self.window.list().unwrap().0.iter().any(|s| Some(s.shell.0) == other && s.held));
            drop((self.shell, self.other, self.window));
            self.serves.join().unwrap().unwrap();
            std::fs::remove_dir_all(self.folder).unwrap();
        }
    }

    fn next(line: &Line) -> Tell {
        receive::<Tell>(line).unwrap().unwrap().message.unwrap()
    }

    #[test]
    fn a_program_goes_on_though_one_of_its_windows_takes_nothing_more() {
        // Much more than a terminal holds.
        let mut scene = Scene::new("deaf", "stty -echo; echo go; read a; read b; seq 1 100000");
        let deaf = scene.beside();
        deaf.shutdown(Shutdown::Read).unwrap();
        scene.shell.writer().write("two\n");
        let shell = std::mem::replace(&mut scene.shell, started(&scene.window, "echo go; exec cat"));
        let number = shell.number().unwrap();
        assert!(shell.leave(&mut Vec::new));
        scene.until(|all| all.iter().all(|s| s.shell.0 != number));
        scene.end();
    }

    /// The window does not shut its side here, as if nobody had woken the daemon for that.
    #[test]
    fn the_line_of_one_shell_ends_once_its_window_lets_go_and_all_that_was_printed_is_on_it() {
        for lets_go in [|shell| Ask::End { shell }, |shell| Ask::Leave { shell }] {
            // More than a line holds, and less than one may be behind.
            let scene = Scene::new("lets-go", "stty -echo -onlcr; echo go; read a; read b; seq 1 40000; echo end; exec cat");
            let (slow, quick) = (scene.beside(), scene.beside());
            for line in [&slow, &quick] {
                line.set_read_timeout(Some(std::time::Duration::from_secs(60))).unwrap();
            }
            // Whoever has read all of it shows that the other has it on its way.
            let mut all = Vec::new();
            while !all.ends_with(b"end\n") {
                all.extend(printed(&quick).unwrap());
            }
            let shell = ShellId(scene.shell.number().unwrap());
            send(&slow, &lets_go(shell), With::default()).unwrap();
            // Nobody reads this one any more.
            send(&slow, &Ask::Watch { on: true }, With::default()).unwrap();
            let mut got = Vec::new();
            while let Some(more) = printed(&slow) {
                got.extend(more);
            }
            let wanted = (1..=40_000).map(|n| format!("{n}\n")).collect::<String>() + "end\n";
            assert!(got.ends_with(wanted.as_bytes()), "{} of {} bytes", got.len(), wanted.len());
            // A line that is only cut leaves its shell running if it is the last to go, and the daemon with it.
            send(&quick, &Ask::End { shell }, With::default()).unwrap();
            while printed(&quick).is_some() {}
            drop((slow, quick));
            scene.end();
        }
    }

    /// What comes next, if it was printed. None once the line has ended.
    fn printed(line: &Line) -> Option<Vec<u8>> {
        let said = receive::<Tell>(line).expect("the line stays open, or is torn")?;
        Some(if said.message.unwrap() == Tell::Printed { said.rest } else { Vec::new() })
    }

    #[test]
    fn a_shell_comes_back_from_a_window_that_cannot_be_given_it() {
        let mut scene = Scene::new("alone", "stty -echo; echo go; read a; read b; echo $a $b; exec cat");
        let deaf = scene.beside();
        // The next that it is told is that it has the shell alone.
        deaf.shutdown(Shutdown::Read).unwrap();
        let shell = std::mem::replace(&mut scene.shell, started(&scene.window, "echo go; exec cat"));
        let number = shell.number().unwrap();
        assert!(shell.leave(&mut Vec::new));
        scene.until(|all| all.iter().any(|s| s.shell.0 == number && !s.held));
        let (hears, heard) = channel();
        let again = scene.window.take(number, Box::new(|_, _| Box::new(Hears(hears)))).unwrap();
        again.writer().write("two\n");
        let mut all = Vec::new();
        while !String::from_utf8_lossy(&all).contains("one two") {
            all.extend(heard.recv_timeout(std::time::Duration::from_secs(60)).unwrap());
        }
        drop(again);
        scene.end();
    }

    #[test]
    fn a_shell_that_cannot_be_taken_up_is_there_for_the_next() {
        let scene = Scene::new("taken", "echo go; exec cat");
        let [id, mark] = [0; 2].map(|_| {
            let shell = started(&scene.window, "echo go; exec cat");
            let id = shell.number().unwrap();
            assert!(shell.leave(&mut Vec::new));
            id
        });
        // The window says that on its own line, and what is said on another could be read before it.
        scene.until(|all| [id, mark].iter().all(|id| all.iter().any(|s| s.shell.0 == *id && !s.held)));
        let deaf = scene.line();
        deaf.shutdown(Shutdown::Read).unwrap();
        send(&deaf, &Ask::Take { shell: ShellId(id) }, With::default()).unwrap();
        // Either it hangs up over this, or it takes what is said next. So it has seen to it.
        let _ = send(&deaf, &Ask::End { shell: ShellId(mark) }, With::default());
        let begun = std::time::Instant::now();
        while !has_hung_up(&deaf) && scene.window.list().unwrap().0.iter().any(|s| s.shell.0 == mark) {
            assert!(begun.elapsed().as_secs() < 60, "it does not answer");
        }
        scene.until(|all| all.iter().any(|s| s.shell.0 == id && !s.held));
        let (hears, heard) = channel();
        let again = scene.window.take(id, Box::new(|_, _| Box::new(Hears(hears)))).unwrap();
        again.writer().write("still\n");
        assert!(heard.recv_timeout(std::time::Duration::from_secs(60)).is_ok());
        drop((again, deaf));
        // It is still there if the line was hung up first.
        drop(scene.window.take(mark, Box::new(|_, _| Box::new(Hears(channel().0)))));
        scene.end();
    }

    /// Whether the other side takes nothing any more.
    fn has_hung_up(line: &Line) -> bool {
        send(line, &Ask::Yields, With::default()).is_err()
    }
}
