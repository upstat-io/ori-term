//! Plugins in the app: they are loaded, asked and told of events here. Their
//! commands stand in the same registry as our own, and what they ask for takes
//! the same way as a call from outside, after a look at their rights.

mod life;

use crate::app::{App, Signal};
use crate::commands::{act, Declared, Gives, Handler, Outcome, Traits};
use crate::features;
use crate::install;
use crate::manifest::{self, Manifest, Stamp};
use crate::outside::Maker;
use crate::printed::{Mark, Turn};
use anyhow::{Context, Result, bail};
use ori_api::{Answer, Call, Reply};
use ori_core::{Command, Effect, Event, Hears, Id, Kind, Owner, Registry, Right, Schema, Values};
use ori_lua::{Declaration, Host, Plugin};
use serde_json::{Value, json};
use ori_mux::ContentId;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

/// Told what came of a command, once.
pub type Done = Box<dyn FnOnce(Result<Value, String>) + Send>;

/// What a plugin says from its thread.
#[derive(Debug)]
pub enum Word {
    Call(Call, Reply),
    Declare(Box<Declaration>, Reply),
    Log(String),
    Loaded(Result<(), String>),
    /// It is through with a batch of lines.
    Rested,
    /// What it keeps, for the code that takes its place.
    Kept(Result<Value, String>),
}

struct Entry {
    /// Tells the words of one run from those of the one before it.
    run: u64,
    plugin: Plugin,
    source: Source,
    listens: BTreeSet<Id>,
    log: VecDeque<String>,
    /// Waits to hear how loading went.
    done: Option<Done>,
    loaded: bool,
    /// What it declares while it loads. It counts from then on, all at once.
    fresh: Registry<Handler>,
    /// Those of its settings that count at once, since it may ask for them.
    early: Vec<Id>,
    /// How much of what each pane printed it was told.
    marks: HashMap<ContentId, Mark>,
    /// The pane whose lines it is at.
    busy: Option<ContentId>,
    /// What it wanted to place while it was loading, by the command it asked with.
    held: BTreeMap<Id, Vec<Values>>,
    /// What it takes the place of. That works on until this one is loaded, and stays
    /// if this one fails.
    last: Option<Box<Entry>>,
    /// What takes its place once it told what it keeps.
    next: Option<(Source, Option<Done>)>,
    /// Commands in its manifest that its code has not made yet.
    promised: BTreeSet<Id>,
    /// What woke it and came while it loads, in turn.
    queue: Vec<Queued>,
}

/// A plugin whose code is not needed yet. Its commands and settings are there.
struct Asleep {
    source: Source,
    events: Vec<Id>,
}

enum Queued {
    Event(Id, Value),
    Command(Id, Values, Option<String>, Done),
}

impl Entry {
    /// Whether it was woken for that event and is not there yet.
    fn awaits(&self, id: &str) -> bool {
        self.is_new() && self.queue.iter().any(|q| matches!(q, Queued::Event(other, _) if other == id))
    }

    /// Whether it is on its way for the first time.
    fn is_new(&self) -> bool {
        !self.loaded && self.last.is_none()
    }

    /// The one that does the work while new code loads.
    fn at_work(&self) -> &Self {
        self.last.as_deref().unwrap_or(self)
    }

    fn at_work_mut(&mut self) -> &mut Self {
        match self.last {
            Some(_) => self.last.as_deref_mut().expect("it was there"),
            None => self,
        }
    }

    /// Whether all that runs of it, or is about to, has no other rights than these.
    fn keeps_to(&self, rights: &BTreeSet<Right>) -> bool {
        let next = self.next.as_ref().map(|n| &n.0);
        std::iter::once(&self.source).chain(next).all(|s| s.rights.is_subset(rights)) && self.last.as_ref().is_none_or(|l| l.keeps_to(rights))
    }
}

/// Where a plugin comes from and what it may do.
#[derive(Debug, Clone, PartialEq)]
struct Source {
    directory: PathBuf,
    stamp: Stamp,
    rights: BTreeSet<Right>,
    /// The person loaded it by a command, not by the settings.
    by_hand: bool,
    /// It came with the app, and has no directory.
    ours: bool,
}

impl Source {
    /// Whether there is anything of an event that it may know.
    fn may_listen(&self, registry: &Registry<Handler>, id: &str) -> bool {
        self.rights.contains(&Right::Screens) || !registry.event(id).is_ok_and(|e| matches!(&e.hears, Hears::Screens { without } if without.is_empty()))
    }

    /// What of an event it may know. Of what was typed at a prompt that is only that it ended.
    fn readable(&self, registry: &Registry<Handler>, id: &str, mut payload: Value) -> Value {
        if let Ok(Event { hears: Hears::Screens { without }, .. }) = registry.event(id)
            && !self.rights.contains(&Right::Screens)
        {
            without.iter().for_each(|field| payload[field] = Value::Null);
        }
        payload
    }
}

/// The plugin that something with this id is of, if its name is one of a plugin's.
pub fn owner(id: &str) -> Option<&str> {
    id.split_once('.').map(|(name, _)| name)
}

/// Lines kept of what each plugin writes.
const LOG: usize = 200;

#[derive(Default)]
pub struct Plugins {
    entries: BTreeMap<String, Entry>,
    asleep: BTreeMap<String, Asleep>,
    /// Those in the folder, with what they say of themselves.
    found: BTreeMap<String, Result<Manifest, String>>,
    /// Why one does not run that should, and what it was then: it is tried again once
    /// that has changed.
    failed: BTreeMap<String, (Option<Source>, String)>,
    runs: u64,
    /// Who waits for whom, so that two never wait for each other.
    waits: Arc<Mutex<BTreeMap<String, String>>>,
}

/// The app as a plugin's thread sees it.
struct Line {
    run: u64,
    proxy: EventLoopProxy<Signal>,
}

impl Line {
    fn ask(&self, plugin: &str, word: impl FnOnce(Reply) -> Word) -> Result<Value, String> {
        let (reply, answer) = Reply::pair();
        let _ = self.proxy.send_event(Signal::Plugin(plugin.into(), self.run, word(reply)));
        match answer.recv() {
            Ok(Answer::Result(value)) => Ok(value),
            Ok(Answer::Error(problem)) => Err(problem),
            Err(_) => Err("Cannot complete the plugin request because the app is quitting".into()),
        }
    }
}

impl Host for Line {
    fn call(&self, plugin: &str, command: &str, arguments: Values) -> Result<Value, String> {
        self.ask(plugin, |reply| Word::Call(Call { command: command.into(), arguments, window: None, most: None }, reply))
    }

    fn declare(&self, plugin: &str, what: Declaration) -> Result<(), String> {
        self.ask(plugin, |reply| Word::Declare(Box::new(what), reply)).map(drop)
    }

    fn program(&self, name: &str) -> std::process::Command {
        ori_pty::program(name)
    }

    fn log(&self, plugin: &str, text: &str) {
        let _ = self.proxy.send_event(Signal::Plugin(plugin.into(), self.run, Word::Log(text.into())));
    }
}

/// A pane may run any program, unless it runs the person's own shell.
fn runs_a_program(given: &Values) -> bool {
    given.get("command").and_then(Value::as_array).is_some_and(|c| !c.is_empty())
}

/// Who may hear the event that a call waits for, if it does.
fn waited_for<'a>(registry: &'a Registry<Handler>, traits: &Traits, given: &Values) -> Option<&'a Hears> {
    let id = given.get("event").filter(|_| traits.gives == Some(Gives::Event))?.as_str()?;
    Some(&registry.event(id).ok()?.hears)
}

/// Whether a call reads a secret that is not of the plugin `by`.
fn reads_a_secret(registry: &Registry<Handler>, traits: &Traits, given: &Values, by: Option<&str>) -> bool {
    let id = given.get("id").filter(|_| traits.gives == Some(Gives::Setting)).and_then(Value::as_str);
    id.is_some_and(|id| registry.setting(id).is_ok_and(|s| s.secret) && !by.is_some_and(|name| crate::settings::is_of(name, id)))
}

/// What must have been allowed for a call of the plugin `by`, or of somebody who is none.
pub fn needed(registry: &Registry<Handler>, traits: &Traits, given: &Values, by: Option<&str>) -> impl Iterator<Item = Right> {
    let told = waited_for(registry, traits, given).and_then(Hears::right).or(reads_a_secret(registry, traits, given, by).then_some(Right::Processes));
    traits.rights.iter().copied().chain((traits.further)(given)).chain(told).chain(runs_a_program(given).then_some(Right::Processes))
}

/// Whether a plugin with those rights may do this.
pub fn allowed(registry: &Registry<Handler>, name: &str, rights: &BTreeSet<Right>, call: &Call) -> Result<(), String> {
    // One that does not exist is refused where it would run.
    let Ok(command) = registry.command(&call.command) else { return Ok(()) };
    let traits = command.handler.traits();
    (traits.guard)(name, &call.arguments)?;
    // A plugin listens to what is its own. By waiting it would hear what is of the others.
    if waited_for(registry, &traits, &call.arguments) == Some(&Hears::Owner) {
        return Err(format!("Plugin {name} cannot use `app.wait` for list events. Only the plugin that opened the list receives them; use `ori.on` instead."));
    }
    match needed(registry, &traits, &call.arguments, Some(name)).find(|r| !rights.contains(r)) {
        Some(right) => Err(format!("Plugin {name} tried {}, which needs the {} permission. Allow it in settings if you trust the plugin.", call.command, json!(right))),
        None => Ok(()),
    }
}

/// Else one plugin could give another the rights it lacks.
fn by_the_person(_: &str, _: &Values) -> Result<(), String> {
    Err("Plugins and scripts cannot install or turn on plugins. Install or turn them on yourself.".into())
}

impl Plugins {
    /// Whether any may listen to what opens, closes and moves.
    pub fn follows_places(&self) -> bool {
        !self.entries.is_empty() || self.asleep.values().flat_map(|a| &a.events).any(|e| !e.starts_with("keys."))
    }

    /// Tells every plugin that listens. The payload is made only for one.
    pub fn emit(&self, registry: &Registry<Handler>, id: &str, payload: impl Fn() -> Value) {
        for entry in self.entries.values().map(Entry::at_work).filter(|e| e.listens.contains(id)) {
            entry.plugin.event(id, entry.source.readable(registry, id, payload()));
        }
    }

    pub fn emit_to(&self, registry: &Registry<Handler>, name: &str, id: &str, payload: &Value) {
        if let Some(entry) = self.entries.get(name).map(Entry::at_work).filter(|e| e.listens.contains(id)) {
            entry.plugin.event(id, entry.source.readable(registry, id, payload.clone()));
        }
    }

    /// Tells all whether the person can see a window.
    pub fn seen(&self, seen: bool) {
        self.entries.values().flat_map(|e| [Some(e), e.last.as_deref()]).flatten().for_each(|e| e.plugin.seen(seen));
    }

    /// Whether any plugin listens to that.
    pub fn hear(&self, id: &str) -> bool {
        self.entries.values().any(|e| e.awaits(id) || e.at_work().listens.contains(id)) || self.asleep.values().any(|a| a.events.iter().any(|e| e == id))
    }

    /// Whether one that listens is free for more.
    pub fn idle(&self, id: &str) -> bool {
        self.entries.values().map(Entry::at_work).any(|e| e.listens.contains(id) && e.busy.is_none())
    }

    /// Tells those that listen and are not at another batch what is new since their
    /// marks.
    pub fn tell_batch(&mut self, id: &str, content: ContentId, proxy: &EventLoopProxy<Signal>, turn: Turn, look: impl Fn(&mut Mark) -> Option<Value>) {
        for (name, entry) in &mut self.entries {
            let entry = entry.at_work_mut();
            if !entry.listens.contains(id) || entry.busy.is_some() {
                continue;
            }
            // A pane that it has not met is new, and all in it too.
            let Some(payload) = look(entry.marks.entry(content).or_insert(turn.first())) else { continue };
            entry.busy = Some(content);
            let (proxy, name, run) = (proxy.clone(), name.clone(), entry.run);
            entry.plugin.event_then(id, payload, move || drop(proxy.send_event(Signal::Plugin(name, run, Word::Rested))));
        }
    }

    /// Runs a plugin's command, for another plugin if `from` says so.
    fn command(&self, name: &str, id: &str, arguments: Values, from: Option<&str>, done: Done) {
        let Some(entry) = self.entries.get(name).map(Entry::at_work) else { return done(Err(format!("Plugin \"{name}\" is not installed. Check the name or install it first."))) };
        let Some(from) = from.map(String::from) else { return entry.plugin.command(id, arguments, done) };
        let mut waits = self.waits.lock().unwrap_or_else(|e| e.into_inner());
        let mut at = Some(name);
        while let Some(who) = at {
            if who == from {
                return done(Err(format!("Plugins {from} and {name} are each waiting on the other, so the call was stopped. Update or turn off one of them.")));
            }
            at = waits.get(who).map(String::as_str);
        }
        waits.insert(from.clone(), name.into());
        let waits = self.waits.clone();
        let answered = move |result| {
            waits.lock().unwrap_or_else(|e| e.into_inner()).remove(&from);
            done(result);
        };
        entry.plugin.command(id, arguments, Box::new(answered));
    }
}

impl Plugins {
    /// The first plugin that should run and does not.
    pub fn problem(&self) -> Option<String> {
        self.failed.iter().next().map(|(name, (_, why))| format!("Plugin {name} is not running: {why}"))
    }

    /// Those that could be turned on: title, what they are, and the line for it.
    pub fn offers(&self) -> Vec<(String, String, String)> {
        let good = self.found.iter().filter_map(|(name, m)| Some((name, m.as_ref().ok()?)));
        good.map(|(name, m)| {
            let asks = match (manifest::told(&m.rights), manifest::told(&m.optional)) {
                (needs, more) if needs.is_empty() && more.is_empty() => "Needs no permissions".into(),
                (needs, more) if more.is_empty() => format!("Needs permissions: {needs}"),
                (needs, more) if needs.is_empty() => format!("Needs no permissions; can also use {more}"),
                (needs, more) => format!("Needs permissions: {needs}; can also use {more}"),
            };
            let title = if m.title.is_empty() { name } else { &m.title };
            (title.clone(), asks, format!("{name} = {}", json!(m.rights)))
        })
        .collect()
    }
}

impl Plugins {
    /// What a plugin that is there was allowed.
    pub fn rights(&self, name: &str) -> Option<&BTreeSet<Right>> {
        self.entries.get(name).map(|e| &e.at_work().source.rights)
    }
}

impl App {
    /// Something a plugin said.
    pub fn said(&mut self, event_loop: &ActiveEventLoop, name: &str, run: u64, word: Word) {
        // One that was unloaded has nothing more to say; its replies are dropped.
        let Some(entry) = self.plugins.entries.get_mut(name) else { return };
        let old = entry.last.as_ref().is_some_and(|last| last.run == run);
        if entry.run != run && !old {
            return;
        }
        match word {
            Word::Call(call, reply) => {
                let rights = if old { entry.last.as_ref().map(|l| &l.source.rights) } else { None }.unwrap_or(&entry.source.rights);
                if let Err(problem) = allowed(&self.registry, name, rights, &call) {
                    return reply.send(Answer::Error(problem));
                }
                // What new code shows comes with it, all at once.
                if !old && !entry.loaded && let Ok(command) = self.registry.command(&call.command) {
                    let traits = command.handler.traits();
                    if traits.with_code.is_some() {
                        entry.held.entry(call.command).or_default().push(call.arguments);
                        return reply.send(Answer::Result(Value::Null));
                    }
                    if traits.undoes.is_some_and(|id| entry.held.remove(id).is_some()) {
                        return reply.send(Answer::Result(Value::Null));
                    }
                }
                self.on_behalf(Maker::Plugin(name.into()), |app| app.answer(event_loop, call, Some(name), reply));
            }
            Word::Declare(..) if old => {}
            Word::Declare(what, reply) => {
                let result = self.declare(name, *what);
                reply.send(result.map_or_else(Answer::Error, |()| Answer::Result(Value::Null)));
            }
            Word::Log(text) => {
                eprintln!("ori-term: {name}: {text}");
                entry.log.push_back(text);
                if entry.log.len() > LOG {
                    entry.log.pop_front();
                }
            }
            Word::Kept(state) => {
                let Some((source, mut done)) = entry.next.take() else { return };
                let state = state.unwrap_or_else(|problem| {
                    eprintln!("ori-term: Could not save data for plugin {name}: {problem}");
                    Value::Null
                });
                if let Err(problem) = self.start(name, source.clone(), state, done.take()) {
                    self.failed(name, Some(source), format!("{problem:#}; keeping the previous version"));
                }
            }
            Word::Loaded(result) => self.loaded(name, result),
            Word::Rested => {
                let entry = if old { entry.at_work_mut() } else { entry };
                let last = entry.busy.take();
                // Panes that closed are forgotten.
                entry.marks.retain(|content, _| self.consoles.contains_key(content));
                self.tell_all_printed(last);
            }
        }
    }

    /// Takes in what a plugin adds. While it loads, that counts only once all of it is there.
    fn declare(&mut self, name: &str, what: Declaration) -> Result<(), String> {
        let Some(entry) = self.plugins.entries.get_mut(name) else { return Ok(()) };
        let owner = Owner::Plugin(name.into());
        // The manifest has said all about it but what it does.
        if let Declaration::Command { id, .. } = &what
            && entry.promised.remove(id)
        {
            return Ok(());
        }
        let registry = if entry.loaded { &mut self.registry } else { &mut entry.fresh };
        let result = match what {
            Declaration::Command { id, title, category, arguments } => {
                registry.add_command(&owner, Command { id, title, category, effect: Effect::Risks, arguments, handler: Handler::Plugin(name.into()) })
            }
            Declaration::Setting(setting) => {
                let result = registry.add_setting(&owner, setting.clone());
                // It may ask for the value in the next line.
                let id = setting.id.clone();
                if result.is_ok() && !entry.loaded && self.registry.add_setting(&owner, setting).is_ok() {
                    entry.early.push(id);
                }
                if result.is_ok() && self.settings.mentions(name) {
                    self.settings.refresh(&self.registry);
                }
                result
            }
            Declaration::Event(event) => registry.add_event(&owner, event),
            // The event may be of a plugin that comes later.
            Declaration::Listen(id) if !entry.source.may_listen(&self.registry, &id) => {
                return Err(format!("Plugin {name} cannot receive event {id} without the screens permission. Allow that permission for this plugin."));
            }
            Declaration::Listen(id) => {
                entry.listens.insert(id);
                Ok(())
            }
        };
        result.map_err(|e| e.to_string())
    }

    /// Asks a plugin to run its command.
    pub fn ask_plugin(&mut self, plugin: &str, id: &str, arguments: Values, from: Option<&str>, done: Done) {
        self.wake(plugin);
        if let Some(entry) = self.plugins.entries.get_mut(plugin).filter(|e| e.is_new()) {
            return entry.queue.push(Queued::Command(id.into(), arguments, from.map(String::from), done));
        }
        self.plugins.command(plugin, id, arguments, from, done);
    }
}

/// Does what takes long on a thread of its own, and then looks at the plugins again
/// before the caller hears of it.
fn aside(work: impl FnOnce(&Path) -> Result<Value, String> + Send + 'static) -> Result<Outcome> {
    Ok(Outcome::Later(Box::new(move |app, done| {
        let (folder, proxy) = (app.settings.plugins(), app.proxy.clone());
        std::thread::Builder::new().name("plugins".into()).spawn(move || {
            let result = work(&folder);
            let _ = proxy.send_event(Signal::Settings);
            done(result);
        })?;
        Ok(())
    })))
}

fn name(given: &Values) -> &str {
    given.get("name").and_then(Value::as_str).unwrap_or_default()
}

pub fn commands() -> Vec<Declared> {
    let named = || Schema::default().required("name", Kind::Text, "Name of the plugin, which is also its folder name.");
    vec![
        act(
            "plugin.load",
            "Starts a plugin from any folder for testing during development",
            "Plugins",
            Effect::Risks,
            Schema::default().required("directory", Kind::Path, "Folder containing the plugin's `init.lua`.").with_default("rights", manifest::rights(), json!([]), "Permissions to give the plugin."),
            |_, _, _, given| {
                let directory = PathBuf::from(given.get("directory").and_then(Value::as_str).unwrap_or_default());
                let rights = serde_json::from_value(given["rights"].clone())?;
                Ok(Outcome::Later(Box::new(move |app, done| app.load(&directory, rights, done))))
            },
        ).guarded(by_the_person),
        act(
            "plugin.install",
            "Downloads a plugin from a Git repository without turning it on",
            "Plugins",
            Effect::Risks,
            Schema::default().required("from", Kind::Text, "Git address of the plugin. For GitHub, `user/name` is enough."),
            |_, _, _, given| {
                let from = given.get("from").and_then(Value::as_str).unwrap_or_default().to_string();
                aside(move |folder| {
                    let name = install::install(folder, &from)?;
                    let manifest = Manifest::read(&folder.join(&name))?;
                    // It does not run yet: what it asks for is for the person to grant.
                    Ok(json!({ "name": name, "version": manifest.version, "rights": manifest.rights, "optional": manifest.optional, "to_run": format!("[plugins.enabled] {name} = {}", json!(manifest.rights)) }))
                })
            },
        ).guarded(by_the_person),
        act("plugin.update", "Updates a plugin to the latest version", "Plugins", Effect::Risks, named(), |_, _, _, given| {
            let name = name(given).to_string();
            aside(move |folder| install::update(folder, &name).map(|version| json!({ "name": name, "updated_to": version })))
        }).guarded(by_the_person),
        act("plugin.updates", "Lists plugins that have updates available", "Plugins", Effect::Reads, Schema::default(), |_, _, _, _| {
            aside(|folder| {
                let fetched = manifest::installed(folder).into_iter().filter_map(|(name, place)| Some((name, install::origin(&place)?)));
                let looked = fetched.map(|(name, now)| match install::newest(&now.from) {
                    Ok((_, commit)) if commit == now.commit => None,
                    Ok((tag, commit)) => Some(json!({ "name": name, "now": now.tag, "newest": if tag.is_empty() { commit } else { tag } })),
                    // One that is gone keeps nobody from hearing of the others.
                    Err(problem) => Some(json!({ "name": name, "problem": problem })),
                });
                Ok(looked.flatten().collect())
            })
        }).unlisted(),
        act("plugin.remove", "Deletes a downloaded plugin from disk, which cannot be undone", "Plugins", Effect::Risks, named(), |app, _, _, given| {
            let name = name(given).to_string();
            install::remove(&app.settings.plugins(), &name).map_err(anyhow::Error::msg)?;
            app.disable_plugin(&name)?;
            Ok(Outcome::DONE)
        }).guarded(by_the_person),
        act("plugin.unload", "Stops a running plugin without deleting it", "Plugins", Effect::Arranges, named(), |app, _, _, given| {
            app.unload(name(given))?;
            Ok(Outcome::DONE)
        }).guarded(by_the_person),
        act("plugin.list", "Lists all plugins, which ones are running, and any errors", "Plugins", Effect::Reads, Schema::default(), |app, _, _, _| {
            let names: BTreeSet<_> = app.plugins.entries.keys().chain(app.plugins.asleep.keys()).chain(app.plugins.found.keys()).chain(app.plugins.failed.keys()).collect();
            let one = |name: &String| {
                let (entry, found) = (app.plugins.entries.get(name), app.plugins.found.get(name));
                let problem = app.plugins.failed.get(name).map(|f| f.1.clone()).or_else(|| found?.as_ref().err().cloned());
                json!({
                    "name": name, "asleep": app.plugins.asleep.contains_key(name), "running": entry.is_some_and(|e| e.loaded || e.last.is_some()), "problem": problem,
                    "rights": entry.map(|e| &e.source.rights), "listens": entry.map(|e| &e.listens), "manifest": found.and_then(|m| m.as_ref().ok().cloned()).or_else(|| features::manifest(name)),
                    "origin": found.and_then(|_| install::origin(&app.settings.plugins().join(name))),
                })
            };
            Ok(names.into_iter().map(one).collect::<Value>().into())
        }).unlisted(),
        act("plugin.reload", "Restarts a plugin to load changes to its code", "Plugins", Effect::Arranges, named(), |app, _, _, given| {
            let name = name(given).to_string();
            let entry = app.plugins.entries.get(&name).with_context(|| format!("Plugin \"{name}\" is not installed. Check the name or install it first."))?;
            if !entry.loaded || entry.next.is_some() {
                bail!("Plugin {name} is still starting. Wait a moment and try again.");
            }
            let source = Source { stamp: manifest::stamp(&entry.source.directory), ..entry.source.clone() };
            Ok(Outcome::Later(Box::new(move |app, done| {
                app.replace(&name, source, Some(done));
                Ok(())
            })))
        }).guarded(by_the_person),
        act("plugin.log", "Returns messages logged by a plugin", "Plugins", Effect::Reads, named(), |app, _, _, given| {
            let entry = app.plugins.entries.get(name(given)).with_context(|| format!("Plugin \"{}\" is not installed. Check the name or install it first.", name(given)))?;
            Ok(json!(entry.log).into())
        // It may have written down what it read on a screen.
        }).needs(&[Right::Screens]),
        act("plugin.stubs", "Returns Lua type definitions so a code editor can autocomplete and check plugin code", "Plugins", Effect::Reads, Schema::default(), |app, _, _, _| Ok(json!(ori_lua::stubs(&app.registry)).into())).unlisted(),
    ]
}

#[cfg(test)]
mod tests {
    use super::life::module;
    use super::*;

    #[test]
    fn what_is_held_while_a_plugin_loads_is_said_by_its_commands() {
        let registry = crate::commands::registry();
        let held = |id: &str| registry.command(id).unwrap().handler.traits().with_code.is_some();
        assert!(["view.show", "pane.flag", "keys.enter"].into_iter().all(held) && !held("tab.new"));
        for (_, command) in registry.commands() {
            // What takes nothing back would act at once on what is not there yet.
            assert!(command.handler.traits().undoes.is_none_or(held), "{}", command.id);
        }
        assert_eq!(registry.command("keys.leave").unwrap().handler.traits().undoes, Some("keys.enter"));
    }

    #[test]
    fn a_secret_of_a_plugin_is_read_by_itself_and_by_those_who_may_start_programs() {
        let text = "version = '1'\napi = 1\n[[settings]]\nid = 'mine.token'\ntitle = 'Token'\npage = 'plugins/mine'\nkind = { type = 'text' }\ndefault = ''\nsecret = true\n";
        let [secret] = <[_; 1]>::try_from(Manifest::parse(text).unwrap().settings).unwrap();
        let open = ori_core::Setting { id: "mine.size".into(), secret: false, ..secret.clone() };
        let mut registry = crate::commands::registry();
        for setting in [secret, open] {
            registry.add_setting(&Owner::Plugin("mine".into()), setting).unwrap();
        }
        let reads = |name: &str, id: &str, rights: &[Right]| {
            let call = Call { command: "settings.get".into(), arguments: Values::from_iter([("id".into(), json!(id))]), window: None, most: None };
            allowed(&registry, name, &rights.iter().copied().collect(), &call).is_ok()
        };
        assert!(reads("mine", "mine.token", &[]) && reads("other", "mine.size", &[]));
        assert!(!reads("other", "mine.token", &[Right::Screens]) && !reads("min", "mine.token", &[]) && !reads("mine", "input.keys", &[]));
        assert!(reads("other", "mine.token", &[Right::Processes]));
    }

    #[test]
    fn a_plugin_does_only_what_it_was_allowed_to() {
        let registry = crate::commands::registry();
        let asks = |command: &str, arguments: Value, rights: &[Right]| {
            let Value::Object(arguments) = arguments else { panic!("not a table") };
            allowed(&registry, "mine", &rights.iter().copied().collect(), &Call { command: command.into(), arguments, window: None, most: None })
        };
        // What it needs may hang on what it is given.
        for (command, given, rights) in [
            ("tab.new", json!({ "command": [] }), &[][..]),
            ("tab.new", json!({ "command": ["sh"] }), &[Right::Processes]),
            ("input.text", json!({ "text": "x" }), &[Right::Input]),
            ("edit.paste", json!({ "text": "x" }), &[Right::Input]),
            ("edit.paste", json!({}), &[Right::Input, Right::Clipboard]),
            ("pane.flag", json!({ "name": "mine.state", "text": "x" }), &[][..]),
            ("window.capture", json!({ "path": "x" }), &[Right::Screens, Right::Files]),
            ("app.wait", json!({ "event": "pane.command_finished" }), &[Right::Screens]),
            ("app.wait", json!({ "event": "pane.printed" }), &[Right::Screens]),
            ("app.wait", json!({ "event": "pane.asked" }), &[Right::Screens]),
            ("app.wait", json!({ "event": "pane.rang" }), &[]),
            ("app.state", json!({}), &[]),
            ("find.open", json!({}), &[]),
            ("find.open", json!({ "text": "x" }), &[Right::Screens]),
            ("plugin.log", json!({ "name": "other" }), &[Right::Screens]),
            ("settings.get", json!({ "id": "shell.environment" }), &[Right::Processes]),
            ("settings.get", json!({ "id": "input.keys" }), &[Right::Processes]),
            ("settings.get", json!({ "id": "input.modes", "profile": "work" }), &[Right::Processes]),
            ("settings.get", json!({ "id": "text.size" }), &[]),
            ("settings.set", json!({ "id": "mine.size" }), &[]),
            ("view.show", json!({ "id": "mine.list" }), &[]),
            ("picker.open", json!({ "id": null }), &[]),
            ("keys.enter", json!({ "name": "resize" }), &[]),
            ("plugin.list", json!({}), &[]),
        ] {
            assert_eq!(asks(command, given.clone(), rights), Ok(()), "{command} {given}");
            for left_out in rights {
                let fewer: Vec<_> = rights.iter().copied().filter(|r| r != left_out).collect();
                assert!(asks(command, given.clone(), &fewer).is_err(), "{command} {given} without {left_out:?}");
            }
        }
        // No right is enough for these.
        let all = [Right::Processes, Right::Network, Right::Files, Right::Clipboard, Right::Input, Right::Screens];
        for (command, given) in [
            ("app.wait", json!({ "event": "picker.changed" })),
            ("app.wait", json!({ "event": "picker.closed" })),
            ("plugin.install", json!({ "from": "x" })),
            ("plugin.load", json!({ "directory": "x" })),
            ("plugin.reload", json!({ "name": "mine" })),
            ("plugin.remove", json!({ "name": "other" })),
            ("plugin.unload", json!({ "name": "other" })),
            ("plugin.update", json!({ "name": "other" })),
            ("settings.save", json!({})),
            ("settings.cancel", json!({})),
            ("settings.set", json!({ "id": "shell.program" })),
            ("settings.reset", json!({ "id": "other.size" })),
            ("view.show", json!({ "id": "other.list" })),
            ("view.hide", json!({})),
            ("picker.items", json!({ "id": "other.list" })),
            ("picker.preview", json!({ "id": "other.list" })),
            ("picker.open", json!({ "id": "other.list" })),
            ("keys.enter", json!({ "name": "other.mode", "keys": {} })),
        ] {
            assert!(asks(command, given.clone(), &all).is_err(), "{command} {given}");
        }
    }

    #[test]
    fn what_was_typed_is_told_only_to_those_who_may_read_screens() {
        let source = |rights: &[Right]| Source { directory: PathBuf::new(), stamp: Stamp::default(), rights: rights.iter().copied().collect(), by_hand: false, ours: false };
        let registry = crate::commands::registry();
        let told = |rights: &[Right]| source(rights).readable(&registry, crate::events::COMMAND_FINISHED, json!({ "exit": 0, "command": "login secret" }));
        assert_eq!(told(&[Right::Files]), json!({ "exit": 0, "command": null }));
        assert_eq!(told(&[Right::Screens])["command"], "login secret");
        let asked = |rights: &[Right]| source(rights).readable(&registry, crate::watching::ASKED, json!({ "text": "Password for me:", "hidden": true }));
        assert_eq!(asked(&[Right::Input]), json!({ "text": null, "hidden": true }));
        assert_eq!(asked(&[Right::Screens])["text"], "Password for me:");
        // Its own list tells a plugin all, whatever its rights.
        let typed = json!({ "id": "mine.list", "text": "hush", "value": 1 });
        assert_eq!(source(&[]).readable(&registry, crate::overlay::MOVED, typed.clone()), typed);
        assert!(source(&[]).may_listen(&registry, crate::overlay::MOVED) && source(&[]).may_listen(&registry, crate::watching::ASKED));
        assert!(!source(&[Right::Input]).may_listen(&registry, crate::printed::EVENT) && source(&[Right::Screens]).may_listen(&registry, crate::printed::EVENT));
        // What is left out is a field that can be missing.
        for (_, event) in registry.events() {
            if let Hears::Screens { without } = &event.hears {
                for name in without {
                    let field = event.payload.0.iter().find(|f| f.name == *name).unwrap_or_else(|| panic!("{} has no {name}", event.id));
                    assert!(matches!(field.kind, ori_core::Kind::Optional { .. }), "{} {name}", event.id);
                }
            }
        }
    }

    #[test]
    fn modules_come_from_the_plugins_own_directory() {
        let source = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../ori-lua");
        assert!(module(&source, "src.prelude").is_some());
        // One that is being written just now is none yet.
        let empty = source.join("../../.local/test").join(format!("module-{}", std::process::id()));
        std::fs::create_dir_all(&empty).unwrap();
        std::fs::write(empty.join("init.lua"), "\n").unwrap();
        let read = module(&empty, "init");
        std::fs::remove_dir_all(&empty).unwrap();
        assert_eq!(read, None);
        for bad in ["../ori-lua/src/prelude", "src/prelude", "..", "", "src..prelude", "gone"] {
            assert!(module(&source, bad).is_none(), "{bad}");
        }
    }
}
