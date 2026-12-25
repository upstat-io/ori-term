//! The daemon itself: one thread that waits for windows, one for each window and one for
//! each shell. All of them sleep until something happens.

use crate::client::Daemon;
use crate::ends::Ends;
use crate::shared::{Out, Rest, Shared};
use crate::system::{self, FETCHES, Line, Listener, Note, Waker, private};
use crate::wire::{Ask, Listed, PROTOCOL, ShellId, Tell, With, receive, send, unpack};
use crate::gate;
use crate::views::Counts;
use anyhow::{Context, Result, bail};
use ori_pty::{Program, Session, Sink, Size, Source, Spec, Terminal, Variables, Writer};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

/// Lines that are kept of what a shell prints while nobody shows it.
pub const LINES: usize = 10_000;

type Client = Arc<Mutex<Line>>;

struct Shell {
    terminal: Terminal,
    pid: Option<u32>,
    note: Note,
    now: Now,
    /// The last window that had it.
    of: u64,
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
}

struct Reader {
    screen: Arc<Mutex<ori_vt::Terminal>>,
    writer: Writer,
}

impl Sink for Reader {
    fn output(&mut self, bytes: &[u8]) {
        let mut screen = lock(&self.screen);
        screen.advance(bytes);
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
    fn new(terminal: &Terminal, pid: Option<u32>, state: &[u8], blank: bool) -> Result<Self> {
        let size = terminal.size()?;
        let now = if blank { system::set_aside(terminal, size)? } else { size };
        let mut screen = ori_vt::Terminal::new(cells(now), LINES);
        screen.set_redrawn(cfg!(windows));
        screen.resize(cells(now), cell(size));
        screen.go_on(state);
        let screen = Arc::new(Mutex::new(screen));
        // Its own thread hears of the end from the program itself.
        let session = Session::over(terminal.copy()?, pid, channel().1, |writer| Reader { screen: screen.clone(), writer })?;
        Ok(Self { session, screen, size, blank })
    }

    /// Stops reading, and gives all that was. What comes after that is for the next.
    fn stop(self) -> Vec<u8> {
        self.session.stop();
        let mut screen = lock(&self.screen);
        screen.resize(cells(self.size), cell(self.size));
        if self.blank { system::after_a_death(&mut screen, LINES) } else { screen.again(LINES) }
    }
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
            let done = match received.message {
                Ok(ask) => self.answer(id, &client, ask, &received.rest),
                Err(error) => Err(error.into()),
            };
            if let Err(error) = done
                && send(&lock(&client), &Tell::Refused { why: format!("{error:#}") }, With::default()).is_err()
            {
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
            Ask::Hello { shares, beside, .. } => {
                let mut state = self.state();
                if shares {
                    state.sharing.insert(id);
                }
                if let Some(first) = beside {
                    state.beside.insert(id, first);
                }
                drop(state);
                tell(Tell::Hello { protocol: PROTOCOL, version: env!("CARGO_PKG_VERSION").into(), line: Some(id) })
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
            Ask::Read { length } => {
                self.change(id, |shared| shared.change(|views| views.read(id, length)));
                Ok(())
            }
            Ask::Watch { on } => {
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
        let (pid, handed) = (program.pid(), (terminal.copy()?, note.copy()?));
        self.state().shells.insert(shell, Shell { terminal, pid, note, now: Now::Held(id), of: id });
        let sent = self.hand(id, client, &Tell::Started { shell, pid }, shell, handed, &[]);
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
        drop((known, still));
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

    fn take(&self, id: u64, client: &Client, shell: ShellId) -> Result<()> {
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
        let shown = keeper.stop();
        let mut state = self.state();
        // It may have ended meanwhile.
        let known = state.shells.get_mut(&shell).context("the background session just ended")?;
        (known.now, known.of) = (Now::Held(id), id);
        let (pid, handed) = (known.pid, (known.terminal.copy()?, known.note.copy()?));
        drop(state);
        if blank {
            handed.0.resize(size)?;
        }
        // If the window has left, that shows with its next message, and the shell is kept.
        self.forget();
        let _ = self.hand(id, client, &Tell::Taken { shell, pid, size, blank }, shell, handed, &shown);
        Ok(())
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
                Keeper::new(&known.terminal, known.pid, given.unwrap_or(&noted), given.is_none())
            };
            match kept {
                Ok(keeper) => known.now = Now::Left(keeper),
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
        thread::Builder::new().name("view".into()).stack_size(128 << 10).spawn(move || {
            for Out { tell, rest, handed } in outs {
                if send(&lock(&client), &tell, With { rest: &rest, handed: handed.as_ref() }).is_err() {
                    return;
                }
            }
        })?;
        state.views.insert(id, View { shell, line, shared: None });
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

    /// Lets those show a shell who wait for that, as far as it can be now. To be called whenever
    /// it has changed hands.
    fn serve(self: &Arc<Self>, shell: ShellId) {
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
                let (terminal, pid) = (known.terminal.copy(), known.pid);
                drop(state);
                let (blank, size) = (keeper.blank, keeper.size);
                let kept = keeper.stop();
                let shared = terminal.and_then(|terminal| {
                    if blank {
                        terminal.resize(size)?;
                    }
                    Shared::new(shell, &terminal, pid, size, &kept, |_| ())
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
        let State { shells, joining, views, .. } = &mut *state;
        let known = shells.get(&shell)?;
        for one in joining.remove(&shell).into_iter().flatten() {
            let Some(view) = views.get_mut(&one.id) else { continue };
            let handed = if one.watches { None } else { known.terminal.copy().ok().zip(known.note.copy().ok()) };
            let _ = view.line.send(Out { handed, ..Tell::Joined { shell, pid: known.pid }.into() });
            view.shared = Some(shared.clone());
            shared.change(|views| views.count(one.counts));
            shared.join(one.id, view.line.clone(), |views| views.join(one.id, one.size, one.watches));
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
        let State { shells, beside, asked, views, .. } = &mut *state;
        let known = shells.get_mut(&shell).filter(|s| holds(s, beside)).context("the background session just ended")?;
        let view = views.get_mut(&by.id).context("the line is gone")?;
        let shared = Shared::new(shell, &known.terminal, known.pid, by.size, given, |now| now.begin(by.id, view.line.clone(), by.size, by.watches, by.counts))?;
        asked.remove(&shell);
        (known.now, known.of) = (Now::Shared(shared.clone()), window);
        view.shared = Some(shared);
        Ok(())
    }

    /// One of several goes, or was not one of them. `ends` if it closes the shell, which goes on
    /// if there are others.
    fn part(self: &Arc<Self>, id: u64, ends: bool) -> bool {
        let still = lock(&self.moving);
        let mut state = self.state();
        let Some((shell, shared)) = state.views.get_mut(&id).and_then(|v| Some((v.shell, v.shared.take()?))) else { return false };
        // One that only watches ends nothing.
        let ends = ends && shared.may_type(id);
        if shared.part(id) == 0 && ends {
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
        let keeper = Keeper::new(&self.terminal, self.pid, &rest.state, false)?;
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
