//! Plugins in Lua. Each has a thread and a Lua state of its own, so one that
//! waits or fails holds up nobody else, and costs nothing while nothing happens.
//!
//! A plugin sees one table, `ori`. What it can do through it is the registry:
//! `ori.tab.new{}` runs the command `tab.new`. The host is asked for everything
//! and may refuse. Each call into a plugin has a budget of instructions, and the
//! plugin a limit of memory.

mod clock;
mod pattern;
mod storage;
mod stubs;
mod values;

pub use stubs::stubs;

/// What plugins can do, as one number that grows when something they rely on changes.
/// What is only added does not change it.
pub const API: u32 = 1;
/// The oldest that still works.
pub const OLDEST_API: u32 = 1;

use omnilua::{Function, Lua, Sandbox, SandboxConfig, Table, Value};
use ori_core::{Event, Id, Right, Schema, Setting, Values};
use serde::Deserialize;
use serde_json::Value as Json;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Weak};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What a plugin wants to add.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Declaration {
    Command { id: Id, title: String, category: String, arguments: Schema },
    Setting(Setting),
    Event(Event),
    /// It wants to be told of an event.
    Listen(Id),
}

/// Does what plugins ask for. Called on their threads, which wait for the
/// answer, so the app must never wait for a plugin.
pub trait Host: Send + Sync + 'static {
    fn call(&self, plugin: &str, command: &str, arguments: Values) -> Result<Json, String>;
    fn declare(&self, plugin: &str, what: Declaration) -> Result<(), String>;
    /// Words for the person who writes or runs the plugin, errors included.
    fn log(&self, plugin: &str, text: &str);
    /// One that a plugin runs, for a host that has something to say about how it begins.
    fn program(&self, name: &str) -> Command {
        Command::new(name)
    }
}

/// The text of a module by its name. The one called `init` is run at the start.
pub type Modules = Box<dyn Fn(&str) -> Option<String> + Send>;

pub struct Spec {
    pub name: String,
    pub modules: Modules,
    pub rights: BTreeSet<Right>,
    /// The file for what it keeps from one start to the next.
    pub storage: Option<PathBuf>,
    /// What an earlier run of the plugin kept in `ori.state`.
    pub state: Json,
}

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// For each call into the plugin.
    pub instructions: u64,
    pub memory: usize,
}

impl Default for Limits {
    /// About a tenth of a second, and 64 MB.
    fn default() -> Self {
        Self { instructions: 15_000_000, memory: 64 << 20 }
    }
}

pub type Answer = Box<dyn FnOnce(Result<Json, String>) + Send>;

enum Message {
    /// With what to call once it is handled.
    Event(Id, Json, Option<Box<dyn FnOnce() + Send>>),
    Command(Id, Json, Answer),
    /// Asks for what it keeps in `ori.state`.
    State(Answer),
    /// A program it started has ended.
    Ran(i64, Result<Json, String>),
    /// Whether the person can see any window.
    Seen(bool),
}

/// The way back to a plugin, for what runs on its threads. It leads nowhere once the plugin is
/// dropped.
type Own = Weak<Sender<Message>>;

/// Whether the plugin is still there. Its code may be in the middle of a handler when it is
/// dropped, perhaps since a right was taken away from it, and does nothing outside from then on.
fn there(own: &Own) -> Result<(), String> {
    if own.strong_count() == 0 { Err("The plugin was stopped, so it can no longer run programs or store data.".into()) } else { Ok(()) }
}

/// A running plugin. It ends once this is dropped and it has done what it was
/// told before, though it starts no program and stores nothing any more.
pub struct Plugin {
    /// Programs that run for it hold no more than a weak one, or it would not end.
    messages: Arc<Sender<Message>>,
}

impl Plugin {
    /// `ready` is told, on the plugin's thread, how loading it went.
    pub fn start(spec: Spec, limits: Limits, host: Arc<dyn Host>, ready: impl FnOnce(Result<(), String>) + Send + 'static) -> std::io::Result<Self> {
        let (messages, received) = channel();
        let messages = Arc::new(messages);
        let own = Arc::downgrade(&messages);
        std::thread::Builder::new().name(format!("lua {}", spec.name)).spawn(move || match Running::load(spec, limits, host, own) {
            Ok(mut running) => {
                ready(Ok(()));
                running.serve(&received);
            }
            Err(problem) => ready(Err(problem)),
        })?;
        Ok(Self { messages })
    }

    pub fn event(&self, id: &str, payload: Json) {
        let _ = self.messages.send(Message::Event(id.into(), payload, None));
    }

    /// The same for one that comes often: `done` is called on the plugin's thread once
    /// it is through with it, so that the next can wait for that.
    pub fn event_then(&self, id: &str, payload: Json, done: impl FnOnce() + Send + 'static) {
        let _ = self.messages.send(Message::Event(id.into(), payload, Some(Box::new(done))));
    }

    /// Tells whether the person can see any window, which some timers rest without.
    pub fn seen(&self, seen: bool) {
        let _ = self.messages.send(Message::Seen(seen));
    }

    /// Runs a command the plugin declared.
    pub fn command(&self, id: &str, arguments: Values, answer: Answer) {
        if let Err(back) = self.messages.send(Message::Command(id.into(), arguments.into(), answer))
            && let Message::Command(_, _, answer) = back.0
        {
            answer(Err("The plugin is no longer running. Start it before trying again.".into()));
        }
    }

    /// Tells what it keeps in `ori.state`, for the code that takes its place. It
    /// runs on, since that code may turn out to be broken.
    pub fn state(&self, answer: Answer) {
        if let Err(back) = self.messages.send(Message::State(answer))
            && let Message::State(answer) = back.0
        {
            answer(Err("The plugin is no longer running. Start it before trying again.".into()));
        }
    }
}

#[derive(Default)]
struct Timers {
    next: i64,
    /// No window can be seen.
    unseen: bool,
    waiting: Vec<Timer>,
}

struct Timer {
    id: i64,
    at: Instant,
    /// Runs again after this long.
    period: Option<Duration>,
    /// Rests while nobody can see what it does.
    rests: bool,
}

/// Shorter ones would keep a processor busy.
const SHORTEST: Duration = Duration::from_millis(10);

/// How long until a clock shows a multiple of the period. Timers that go by it wake a
/// processor together, and what tells the time changes when that does.
fn to_mark(period: Duration, clock: Duration) -> Duration {
    period - Duration::from_nanos((clock.as_nanos() % period.as_nanos().max(1)) as u64)
}

impl Timers {
    fn add(&mut self, seconds: f64, again: bool, rests: bool) -> i64 {
        // About a hundred years stand for ever; a time that is no number is now.
        let wait = Duration::try_from_secs_f64(seconds.clamp(0.0, 3e9)).unwrap_or_default().max(if again { SHORTEST } else { Duration::ZERO });
        self.next += 1;
        // One that shows something shows it at once.
        let first = if rests { Duration::ZERO } else { wait };
        self.waiting.push(Timer { id: self.next, at: Instant::now() + first, period: again.then_some(wait), rests });
        self.next
    }

    /// Takes one that is due.
    fn due(&mut self, now: Instant) -> Option<i64> {
        let i = (0..self.waiting.len()).filter(|&i| self.waiting[i].at <= now && !(self.unseen && self.waiting[i].rests)).min_by_key(|&i| self.waiting[i].at)?;
        let timer = &mut self.waiting[i];
        let id = timer.id;
        match timer.period {
            Some(period) if timer.rests => timer.at = now + to_mark(period, SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()),
            // Counted from now, so that a slow plugin has no backlog.
            Some(period) => timer.at = now + period,
            None => drop(self.waiting.swap_remove(i)),
        }
        Some(id)
    }

    fn next_at(&self) -> Option<Instant> {
        self.waiting.iter().filter(|t| !(self.unseen && t.rests)).map(|t| t.at).min()
    }

    /// What rested runs at once when it can be seen again.
    fn see(&mut self, seen: bool) {
        if seen && self.unseen {
            let now = Instant::now();
            self.waiting.iter_mut().filter(|t| t.rests).for_each(|t| t.at = now);
        }
        self.unseen = !seen;
    }
}

struct Running {
    name: String,
    host: Arc<dyn Host>,
    lua: Lua,
    sandbox: Sandbox,
    /// The functions `prelude.lua` returns.
    calls: Table,
    timers: Rc<RefCell<Timers>>,
    /// How many programs run for it.
    programs: Rc<Cell<usize>>,
}

/// How a function told by Lua answers: whether it went well, then the value or
/// what is wrong. The prelude turns the latter into an error at the right line.
type Told = omnilua::Result<(bool, Value)>;

fn told(lua: &Lua, result: Result<Json, String>) -> Told {
    Ok(match result {
        Ok(value) => (true, values::to_lua(lua, &value)?),
        Err(problem) => (false, Value::String(lua.create_string(problem)?)),
    })
}

/// Named values from a table, where an empty one may stand for a list.
fn named(value: &Value) -> Result<Values, String> {
    match values::to_json(value)? {
        Json::Object(values) => Ok(values),
        _ => Err("A plugin passed a plain list of arguments. Give each argument a name, as in `{ title = \"x\" }`.".into()),
    }
}

impl Running {
    fn load(spec: Spec, limits: Limits, host: Arc<dyn Host>, own: Own) -> Result<Self, String> {
        let words = |e: omnilua::Error| e.to_string();
        let config = SandboxConfig { instruction_limit: Some(limits.instructions), memory_limit_bytes: Some(limits.memory), ..SandboxConfig::strict() };
        let (lua, sandbox) = Lua::sandboxed(config).map_err(words)?;
        let timers = Rc::new(RefCell::new(Timers::default()));
        let main = (spec.modules)("init").ok_or("The plugin folder is missing init.lua. Add the file or reinstall the plugin.")?;
        let name = spec.name.clone();
        let programs = Rc::new(Cell::new(0));
        let raw = raw(&lua, spec, &host, &timers, own, &programs).map_err(words)?;
        let calls = lua.load(include_str!("prelude.lua")).set_name("=ori").into_function().and_then(|f| f.call(raw)).map_err(words)?;
        sandbox.reset();
        lua.load(main).set_name("@init.lua").exec().map_err(words)?;
        Ok(Self { name, host, lua, sandbox, calls, timers, programs })
    }

    fn serve(&mut self, messages: &Receiver<Message>) {
        loop {
            // One at a time, so that messages are not held up by many timers.
            let due = self.timers.borrow_mut().due(Instant::now());
            if let Some(id) = due {
                self.report("a timer", "timer", id);
            }
            let next = self.timers.borrow().next_at();
            let message = match next {
                Some(at) => messages.recv_timeout(at.saturating_duration_since(Instant::now())),
                None => messages.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(Message::Event(id, payload, done)) => {
                    match values::to_lua(&self.lua, &payload) {
                        Ok(payload) => self.report(&id, "event", (id.as_str(), payload)),
                        Err(e) => self.host.log(&self.name, &format!("{id}: {e}")),
                    }
                    done.into_iter().for_each(|done| done());
                }
                Ok(Message::Command(id, arguments, answer)) => {
                    let result = values::to_lua(&self.lua, &arguments).map_err(|e| e.to_string());
                    answer(result.and_then(|arguments| self.call("command", (id.as_str(), arguments))).and_then(|value| values::to_json(&value)));
                }
                Ok(Message::State(answer)) => answer(self.call("state", ()).and_then(|value| values::to_json(&value))),
                Ok(Message::Ran(id, result)) => {
                    self.programs.set(self.programs.get().saturating_sub(1));
                    match told(&self.lua, result) {
                        Ok((well, value)) => self.report("what follows a program", "ran", (id, well, value)),
                        Err(e) => self.host.log(&self.name, &e.to_string()),
                    }
                }
                Ok(Message::Seen(seen)) => self.timers.borrow_mut().see(seen),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn call(&self, what: &str, arguments: impl omnilua::IntoLuaMulti) -> Result<Value, String> {
        let words = |e: omnilua::Error| e.to_string();
        self.sandbox.reset();
        let result = self.calls.get::<_, Function>(what).and_then(|f| f.call(arguments));
        if self.sandbox.tripped().is_some() {
            // It would do so each time, so it is not called again.
            self.sandbox.reset();
            let forgotten = self.calls.get::<_, Function>("forget").and_then(|f| f.call::<_, ()>(()));
            forgotten.map_err(words)?;
        }
        result.map_err(words)
    }

    fn report(&self, about: &str, what: &str, arguments: impl omnilua::IntoLuaMulti) {
        if let Err(problem) = self.call(what, arguments) {
            self.host.log(&self.name, &format!("{about}: {problem}"));
        }
    }
}

/// The few functions that `prelude.lua` builds everything from.
fn raw(lua: &Lua, spec: Spec, host: &Arc<dyn Host>, timers: &Rc<RefCell<Timers>>, own: Own, programs: &Rc<Cell<usize>>) -> omnilua::Result<Table> {
    let raw = lua.create_table()?;
    let Spec { name, modules, rights, storage, state } = spec;
    let state = if state.is_null() { Json::Object(Values::new()) } else { state };
    raw.set("state", values::to_lua(lua, &state)?)?;
    raw.set("name", name.as_str())?;

    let (plugin, asked) = (name.clone(), host.clone());
    raw.set("call", lua.create_function(move |lua, (command, arguments): (String, Value)| -> Told {
        told(lua, named(&arguments).and_then(|a| asked.call(&plugin, &command, a)))
    })?)?;
    let (plugin, asked) = (name.clone(), host.clone());
    raw.set("declare", lua.create_function(move |lua, what: Value| -> Told {
        let what = values::to_json(&what).and_then(|v| serde_json::from_value(listed(v)).map_err(|e| e.to_string()));
        told(lua, what.and_then(|w| asked.declare(&plugin, w)).map(|()| Json::Null))
    })?)?;
    let (plugin, asked) = (name, host.clone());
    raw.set("log", lua.create_function(move |_, text: String| -> omnilua::Result<()> {
        asked.log(&plugin, &text);
        Ok(())
    })?)?;
    let patterns = Rc::new(Cell::new(0));
    raw.set("regex", lua.create_function(move |lua, text: String| -> Told {
        match pattern::matcher(lua, &text, &patterns) {
            Ok(find) => Ok((true, Value::Function(find))),
            Err(problem) => told(lua, Err(problem)),
        }
    })?)?;
    raw.set("offset", lua.create_function(|_, at: i64| -> omnilua::Result<i64> { Ok(clock::offset(at)) })?)?;
    let kept = Rc::new(storage::Storage { file: storage, own: own.clone() });
    let from = kept.clone();
    raw.set("kept", lua.create_function(move |lua, ()| -> Told { told(lua, from.all().map(Json::Object)) })?)?;
    raw.set("keep", lua.create_function(move |lua, (key, value): (String, Value)| -> Told {
        told(lua, values::to_json(&value).and_then(|v| kept.set(&key, v)).map(|()| Json::Null))
    })?)?;
    let set = timers.clone();
    raw.set("timer", lua.create_function(move |_, (seconds, again, rests): (f64, bool, bool)| -> omnilua::Result<i64> { Ok(set.borrow_mut().add(seconds, again, rests)) })?)?;
    let set = timers.clone();
    raw.set("cancel", lua.create_function(move |_, id: i64| -> omnilua::Result<()> {
        set.borrow_mut().waiting.retain(|t| t.id != id);
        Ok(())
    })?)?;
    raw.set("module", lua.create_function(move |lua, name: String| -> Told {
        match modules(&name) {
            Some(text) => match lua.load(text).set_name(format!("@{name}.lua")).into_function() {
                Ok(chunk) => Ok((true, Value::Function(chunk))),
                Err(e) => told(lua, Err(e.to_string())),
            },
            None => told(lua, Err(format!("The plugin cannot load Lua module {name:?} because it is not in the app or plugin folder. Check the name or add the file."))),
        }
    })?)?;
    let allowed = rights.contains(&Right::Processes);
    let read = move |spec: &Value| match values::to_json(spec) {
        _ if !allowed => Err("The plugin cannot run programs without the `processes` permission. Add `processes` to its description file.".into()),
        Ok(Json::Array(words)) => Ok((1..).map(|i: usize| i.to_string()).zip(words).collect()),
        Ok(Json::Object(spec)) => Ok(spec),
        other => other.map(|_| Values::new()),
    };
    let (own_host, back) = (host.clone(), own.clone());
    raw.set("run", lua.create_function(move |lua, spec: Value| -> Told { told(lua, read(&spec).and_then(|spec| run(spec, &*own_host, &back))) })?)?;
    let (programs, last, host) = (programs.clone(), Cell::new(0_i64), host.clone());
    raw.set("start", lua.create_function(move |lua, spec: Value| -> Told {
        let start = |spec: Values| {
            there(&own)?;
            if programs.get() >= MOST_PROGRAMS {
                return Err(format!("The plugin cannot run more than {MOST_PROGRAMS} programs at once. Wait for one to finish or stop one."));
            }
            let (id, own, host) = (last.get() + 1, own.clone(), host.clone());
            std::thread::Builder::new().name("program".into()).spawn(move || {
                let result = run(spec, &*host, &own);
                // Nobody is left to hear of it once the plugin is gone.
                drop(own.upgrade().map(|own| own.send(Message::Ran(id, result))));
            }).map_err(|e| e.to_string())?;
            last.set(id);
            programs.set(programs.get() + 1);
            Ok(Json::from(id))
        };
        told(lua, read(&spec).and_then(start))
    })?)?;
    Ok(raw)
}

/// Empty tables where a list of fields belongs.
fn listed(mut what: Json) -> Json {
    for (of, key) in [("command", "arguments"), ("event", "payload")] {
        if let Some(fields) = what.get_mut(of).and_then(|c| c.get_mut(key)).filter(|f| f.as_object().is_some_and(|o| o.is_empty())) {
            *fields = Json::Array(Vec::new());
        }
    }
    what
}

/// Programs that run on without end, or say too much, are stopped.
const PATIENCE: f64 = 30.0;
const MOST_OUTPUT: u64 = 16 << 20;
/// At once and for one plugin, each with a thread that waits for it.
const MOST_PROGRAMS: usize = 16;

/// Where to look for programs. A Mac gives an app from the Dock only the system's own
/// places, so there the login shell is asked once, by the first plugin that runs one.
#[cfg(target_os = "macos")]
fn places(host: &dyn Host) -> Option<&'static str> {
    static PLACES: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    let ask = || {
        let shell = std::env::var("SHELL").ok()?;
        // What its files print comes before the mark.
        let words = [shell.as_str(), "-l", "-c", "printf '\\001%s' \"$PATH\""];
        let mut spec: Values = (1..).map(|i: usize| i.to_string()).zip(words.map(Json::from)).collect();
        spec.insert("seconds".into(), 5.into());
        let answer = run_in(spec, None, host).ok()?;
        answer["output"].as_str()?.rsplit_once('\u{1}').map(|(_, path)| path.to_string()).filter(|p| !p.is_empty())
    };
    PLACES.get_or_init(ask).as_deref()
}

#[cfg(not(target_os = "macos"))]
fn places(_: &dyn Host) -> Option<&'static str> {
    None
}

fn run(spec: Values, host: &dyn Host, own: &Own) -> Result<Json, String> {
    there(own)?;
    let places = places(host);
    // Finding them may have taken seconds.
    there(own)?;
    run_in(spec, places, host)
}

/// Runs a program to its end: its words are numbered, all else has names.
fn run_in(mut spec: Values, places: Option<&str>, host: &dyn Host) -> Result<Json, String> {
    let words: Vec<String> = (1..).map_while(|i: usize| spec.remove(&i.to_string())).map(|w| w.as_str().map_or(w.to_string(), String::from)).collect();
    let mut take = |name: &str| spec.remove(name);
    let (directory, input, seconds) = (take("directory"), take("input"), take("seconds"));
    if let Some(unknown) = spec.keys().next() {
        return Err(format!("The plugin passed an unknown argument \"{unknown}\" when starting a program. Use only `directory`, `input`, or `seconds`."));
    }
    let (program, arguments) = words.split_first().ok_or("The plugin did not specify a program to run. Pass a list such as `{ \"git\", \"status\" }`.")?;
    let mut command = host.program(program);
    command.args(arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(places) = places {
        command.env("PATH", places);
    }
    if let Some(directory) = directory.as_ref().and_then(Json::as_str) {
        command.current_dir(directory);
    }
    let failed = |e: std::io::Error| format!("{program}: {e}");
    let mut child = command.spawn().map_err(failed)?;
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.as_ref().and_then(Json::as_str).unwrap_or_default().to_string();
        // On a thread, since the program may write before it has read it all.
        std::thread::spawn(move || drop(stdin.write_all(input.as_bytes())));
    }
    let (sender, read) = channel();
    let collect = |from: Option<Box<dyn Read + Send>>, first: bool| {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = from.map(|f| f.take(MOST_OUTPUT).read_to_end(&mut bytes));
            let _ = sender.send((first, String::from_utf8_lossy(&bytes).into_owned()));
        });
    };
    collect(child.stdout.take().map(|o| Box::new(o) as _), true);
    collect(child.stderr.take().map(|o| Box::new(o) as _), false);
    let patience = seconds.as_ref().and_then(Json::as_f64).unwrap_or(PATIENCE).clamp(0.0, 3600.0);
    let until = Instant::now() + Duration::from_secs_f64(patience);
    let (mut output, mut error) = (String::new(), String::new());
    for _ in 0..2 {
        match read.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok((true, text)) => output = text,
            Ok((false, text)) => error = text,
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("The program {program} took longer than {patience} seconds and was stopped. Check the program or try again."));
            }
        }
    }
    let status = child.wait().map_err(failed)?;
    Ok(serde_json::json!({ "code": status.code(), "output": output, "error": error }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_timer_that_shows_something_goes_by_the_clock() {
        let at = |seconds: u64, millis: u64| to_mark(Duration::from_secs(60), Duration::from_millis(seconds * 1000 + millis));
        assert_eq!(at(120, 0), Duration::from_secs(60));
        assert_eq!(at(150, 250), Duration::from_millis(29_750));
        assert_eq!(at(179, 999), Duration::from_millis(1));
    }
}
