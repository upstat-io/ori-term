//! How plugins come and go: started beside what they replace, laid down until something
//! wakes them, and kept as the settings and their files say.

use super::{Asleep, Done, Entry, LOG, Line, Queued, Source, Word};
use crate::app::{App, Signal};
use crate::commands::Handler;
use crate::features;
use crate::manifest::{self, Manifest, Promise, Stamp};
use crate::settings::Store;
use anyhow::{Context, Result, bail};
use ori_core::{Command, Effect, Id, Owner, Registry, Right, Values};
use ori_lua::{Limits, Plugin, Spec};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The text of a module, which must lie in the plugin's own directory.
pub(super) fn module(directory: &Path, name: &str) -> Option<String> {
    let plain = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !name.split('.').all(plain) {
        return None;
    }
    let text = std::fs::read_to_string(directory.join(name.replace('.', "/")).with_extension("lua")).ok()?;
    // An editor that writes in place empties the file first. What ran before runs on until the
    // text is there.
    (!text.trim().is_empty()).then_some(text)
}

impl App {
    pub(super) fn load(&mut self, directory: &Path, rights: BTreeSet<Right>, done: Done) -> Result<()> {
        let directory = directory.canonicalize().with_context(|| format!("Could not open plugin folder {}", directory.display()))?;
        let name = directory.file_name().and_then(|n| n.to_str()).context("A plugin must be a folder with a name. Choose a plugin folder and try again.")?.to_string();
        if self.plugins.entries.contains_key(&name) {
            bail!("Plugin {name} is already running");
        }
        let stamp = manifest::stamp(&directory);
        if self.plugins.asleep.contains_key(&name) {
            self.unload(&name)?;
        }
        self.start(&name, Source { directory, stamp, rights, by_hand: true, ours: false }, Value::Null, Some(done))
    }

    /// Runs a plugin's code, beside that which runs already if there is some.
    pub(super) fn start(&mut self, name: &str, source: Source, state: Value, done: Option<Done>) -> Result<()> {
        if !manifest::is_name(name) {
            bail!("Plugin name {name} is not allowed. Use only lowercase letters a to z, digits, and underscores.");
        }
        let ours = self.registry.commands().map(|(o, c)| (o, &c.id)).chain(self.registry.settings().map(|(o, s)| (o, &s.id)));
        if ours.into_iter().any(|(owner, id)| *owner == Owner::App && id.split('.').next() == Some(name)) || name == "profiles" {
            bail!("A plugin cannot be named {name} because app actions or settings start with that word. Choose a different name.");
        }
        let promises = self.promises(name, &source);
        // A manifest that says something twice is refused while the old one still stands.
        let fresh = promised_all(name, promises.as_ref())?;
        self.plugins.runs += 1;
        let run = self.plugins.runs;
        let (directory, own) = (source.directory.clone(), source.ours.then(|| name.to_string()));
        let modules = Box::new(move |name: &str| match &own {
            Some(own) => features::file(own, name).map(String::from),
            None => module(&directory, name),
        });
        let spec = Spec { name: name.into(), modules, storage: Some(self.settings.storage(name)), rights: source.rights.clone(), state };
        let (proxy, own) = (self.proxy.clone(), name.to_string());
        let ready = move |result| drop(proxy.send_event(Signal::Plugin(own, run, Word::Loaded(result))));
        let plugin = Plugin::start(spec, Limits::default(), Arc::new(Line { run, proxy: self.proxy.clone() }), ready)?;
        if !self.seen {
            plugin.seen(false);
        }
        let last = self.plugins.entries.remove(name).map(Box::new);
        let (mut early, owner) = (Vec::new(), Owner::Plugin(name.into()));
        for setting in promises.iter().flat_map(|m| &m.settings) {
            // It may be there from when the plugin slept, or from its last run.
            if self.registry.add_setting(&owner, setting.clone()).is_ok() {
                early.push(setting.id.clone());
            }
        }
        if !early.is_empty() {
            self.settings.refresh(&self.registry);
        }
        let promised = promises.iter().flat_map(|m| &m.commands).map(|c| c.id.clone()).collect();
        let entry = Entry { run, plugin, source, listens: BTreeSet::new(), log: VecDeque::new(), done, loaded: false, fresh, early, promised, queue: Vec::new(), marks: HashMap::new(), busy: None, held: BTreeMap::new(), last, next: None };
        self.plugins.entries.insert(name.into(), entry);
        Ok(())
    }

    /// Has new code take the place of what runs, with what that kept.
    pub(super) fn replace(&mut self, name: &str, source: Source, done: Option<Done>) {
        let Some(entry) = self.plugins.entries.get_mut(name) else { return };
        let (proxy, own, run) = (self.proxy.clone(), name.to_string(), entry.run);
        entry.next = Some((source, done));
        entry.plugin.state(Box::new(move |state| drop(proxy.send_event(Signal::Plugin(own, run, Word::Kept(state))))));
    }

    pub(super) fn unload(&mut self, name: &str) -> Result<()> {
        self.take_down(name)?;
        self.follow_settings(Store::refresh);
        Ok(())
    }

    /// Ends a plugin and takes away what it added. The settings are to be followed after.
    fn take_down(&mut self, name: &str) -> Result<()> {
        let (entry, asleep) = (self.plugins.entries.remove(name), self.plugins.asleep.remove(name));
        if entry.is_none() && asleep.is_none() {
            bail!("Plugin \"{name}\" is not installed. Check the name or install it first.");
        }
        self.clear_of(name);
        Ok(())
    }

    /// Ends a plugin of which anything still has a right that it may not have now, and says
    /// whether it did. To hand over what it kept, its code would have to run once more with that
    /// right, and might never get there, so what runs next begins with nothing.
    fn hold_to(&mut self, name: &str, rights: &BTreeSet<Right>) -> bool {
        let (entry, asleep) = (self.plugins.entries.get(name), self.plugins.asleep.get(name));
        if entry.is_none_or(|e| e.keeps_to(rights)) && asleep.is_none_or(|a| a.source.rights.is_subset(rights)) {
            return false;
        }
        let result = self.take_down(name);
        self.note(result);
        true
    }

    /// Takes away all that a plugin added and placed.
    fn clear_of(&mut self, name: &str) {
        drop(self.registry.take_owner(&Owner::Plugin(name.into())));
        self.place(name, &BTreeMap::new());
    }

    /// Puts what a plugin asked for while it was loading in the place of all that it had placed.
    fn place(&mut self, name: &str, held: &BTreeMap<Id, Vec<Values>>) {
        let all: Vec<_> = self.registry.commands().filter_map(|(_, c)| Some((held.get(&c.id), c.handler.traits().with_code?))).collect();
        for (calls, place) in all {
            place(self, name, calls.map_or(&[], Vec::as_slice));
        }
    }

    /// Has those plugins run that the settings name, as their files are now.
    pub fn follow_plugins(&mut self) {
        // While they come and go, what is of one of them looks wrong.
        let before = self.settings.problem();
        self.settings.settled = false;
        let folder = manifest::installed(&self.settings.plugins());
        self.plugins.found = folder
            .iter()
            .map(|(name, directory)| {
                let fits = |m: Manifest| if m.name.is_empty() || m.name == *name { Ok(m) } else { Err(format!("the plugin is named {}, so its folder must have the same name", m.name)) };
                (name.clone(), Manifest::read(directory).and_then(fits))
            })
            .collect();
        let wanted = self.settings.now.plugins.clone();
        let ours: BTreeSet<_> = self.settings.now.features.iter().filter(|name| !wanted.contains_key(*name)).cloned().collect();
        let running = self.plugins.entries.iter().map(|(name, e)| (name, &e.source)).chain(self.plugins.asleep.iter().map(|(name, a)| (name, &a.source)));
        let gone: Vec<_> = running.filter(|(name, s)| !s.by_hand && !if s.ours { ours.contains(*name) } else { wanted.contains_key(*name) }).map(|(n, _)| n.clone()).collect();
        // Every pane and window follows the settings, so that is done once for all of them.
        let mut changed = !gone.is_empty();
        for name in gone {
            let result = self.take_down(&name);
            self.note(result);
        }
        self.plugins.failed.retain(|name, _| wanted.contains_key(name) || self.plugins.entries.contains_key(name));
        for name in ours {
            let rights = features::manifest(&name).map(|m| m.rights).unwrap_or_default();
            changed |= self.catch_up(&name, Some(Source { directory: PathBuf::new(), stamp: Stamp::new(), rights, by_hand: false, ours: true }));
        }
        for (name, rights) in wanted {
            let known = self.plugins.entries.get(&name);
            if known.is_some_and(|e| e.source.by_hand) {
                continue;
            }
            // Before all that may wait for its code or keep it.
            changed |= self.hold_to(&name, &rights);
            let there = folder.iter().find(|p| p.0 == name).and_then(|p| p.1.canonicalize().ok());
            let source = there.map(|directory| Source { stamp: manifest::stamp(&directory), directory, rights, by_hand: false, ours: false });
            changed |= self.catch_up(&name, source);
        }
        let by_hand: Vec<_> = self.plugins.entries.iter().filter(|(_, e)| e.source.by_hand).map(|(n, e)| (n.clone(), e.source.clone())).collect();
        for (name, source) in by_hand {
            changed |= self.catch_up(&name, Some(Source { stamp: manifest::stamp(&source.directory), ..source }));
        }
        if changed {
            // The file may have keys for their commands and values for their settings.
            self.follow_settings(Store::refresh);
        }
        let files = self.plugins.entries.values().map(|e| &e.source).chain(self.plugins.asleep.values().map(|a| &a.source)).filter(|s| !s.ours).chain(self.plugins.failed.values().filter_map(|f| f.0.as_ref()));
        let mut code: Vec<PathBuf> = files.flat_map(|s| s.stamp.iter().map(|f| f.0.clone()).chain([s.directory.join("init.lua"), s.directory.join(manifest::FILE)])).collect();
        // One that is still to be put there is awaited.
        code.extend(self.plugins.failed.keys().map(|name| self.settings.plugins().join(name).join(manifest::FILE)));
        self.settings.code = code;
        self.settings.settled = true;
        if let Some(now) = self.settings.problem().filter(|now| before.as_ref() != Some(now)) {
            eprintln!("ori-term: {now}");
        }
        self.settings.follow();
        self.show_settings();
        self.windows.iter_mut().for_each(|w| w.refresh());
    }

    /// Runs a plugin as its files and rights are now, if they are others than before. Says
    /// whether there are other commands and settings now.
    fn catch_up(&mut self, name: &str, source: Option<Source>) -> bool {
        // Another look follows once it is loaded.
        let entry = self.plugins.entries.get(name);
        if entry.is_some_and(|e| !e.loaded || e.next.is_some()) {
            return false;
        }
        let asleep = self.plugins.asleep.get(name).map(|a| &a.source);
        if asleep.is_some() && asleep == source.as_ref() {
            return false;
        }
        if self.plugins.failed.get(name).is_some_and(|f| f.0 == source) || entry.is_some_and(|e| Some(&e.source) == source.as_ref()) {
            // What was wrong may have been undone.
            if entry.is_some_and(|e| Some(&e.source) == source.as_ref()) {
                self.plugins.failed.remove(name);
            }
            return false;
        }
        let Some(source) = source else {
            self.failed(name, None, format!("no plugin with that name is in the folder {}", self.settings.plugins().display()));
            return false;
        };
        if !source.by_hand && !source.ours {
            let manifest = match self.plugins.found.get(name) {
                Some(Ok(manifest)) => manifest,
                Some(Err(why)) => {
                    let why = why.clone();
                    self.failed(name, Some(source), why);
                    return false;
                }
                None => return false,
            };
            let lacks: Vec<_> = manifest.rights.difference(&source.rights).map(|r| json!(r).to_string()).collect();
            if !lacks.is_empty() {
                self.failed(name, Some(source), format!("the plugin needs permissions {}, which are not allowed in settings", lacks.join(", ")));
                return false;
            }
        }
        let slept = self.plugins.asleep.contains_key(name);
        if slept {
            let result = self.take_down(name);
            self.note(result);
        }
        if self.plugins.entries.contains_key(name) {
            self.replace(name, source, None);
        } else if let Some(manifest) = self.promises(name, &source).filter(Manifest::waits) {
            match self.lay_down(name, source.clone(), manifest) {
                Ok(()) => return true,
                Err(problem) => self.failed(name, Some(source), format!("{problem:#}")),
            }
        } else if let Err(problem) = self.start(name, source.clone(), Value::Null, None) {
            self.failed(name, Some(source), format!("{problem:#}"));
        }
        slept
    }

    /// What its manifest says that it adds.
    fn promises(&self, name: &str, source: &Source) -> Option<Manifest> {
        if source.ours { features::manifest(name) } else { Manifest::read(&source.directory).ok() }
    }

    /// Has a plugin's commands and settings be there without its code. The settings are to be
    /// followed after.
    fn lay_down(&mut self, name: &str, source: Source, manifest: Manifest) -> Result<()> {
        let owner = Owner::Plugin(name.into());
        let settings = manifest.settings.into_iter().map(|s| self.registry.add_setting(&owner, s)).collect::<Result<Vec<_>, _>>();
        let commands = manifest.commands.iter().map(|c| self.registry.add_command(&owner, promised(name, c))).collect::<Result<Vec<_>, _>>();
        if let Err(problem) = settings.and(commands) {
            drop(self.registry.take_owner(&owner));
            bail!("{problem}");
        }
        self.plugins.failed.remove(name);
        self.plugins.asleep.insert(name.into(), Asleep { source, events: manifest.events });
        Ok(())
    }

    /// Loads the code of a plugin that slept. What it was woken for follows once it is
    /// loaded.
    pub(super) fn wake(&mut self, name: &str) {
        let Some(asleep) = self.plugins.asleep.remove(name) else { return };
        if let Err(problem) = self.start(name, asleep.source.clone(), Value::Null, None) {
            drop(self.registry.take_owner(&Owner::Plugin(name.into())));
            self.failed(name, Some(asleep.source), format!("{problem:#}"));
        }
    }

    /// Wakes those that wait for an event, and keeps it for them while they load.
    pub fn wake_for(&mut self, id: &str, payload: &Value) {
        let sleepers: Vec<_> = self.plugins.asleep.iter().filter(|(_, a)| a.events.iter().any(|e| e == id)).map(|(n, _)| n.clone()).collect();
        for name in &sleepers {
            self.wake(name);
        }
        for (name, entry) in self.plugins.entries.iter_mut().filter(|(_, e)| e.is_new()) {
            if sleepers.contains(name) || entry.awaits(id) {
                entry.queue.push(Queued::Event(id.into(), payload.clone()));
            }
        }
    }

    pub(super) fn failed(&mut self, name: &str, source: Option<Source>, why: String) {
        eprintln!("ori-term: plugin {name}: {why}");
        self.plugins.failed.insert(name.into(), (source, why));
    }

    /// Its code has run to its end, or failed.
    pub(super) fn loaded(&mut self, name: &str, result: Result<(), String>) {
        let Some(entry) = self.plugins.entries.get_mut(name) else { return };
        let result = result.and_then(|()| entry.promised.first().map_or(Ok(()), |id| Err(format!("the plugin lists action {id}, but its code does not define it"))));
        let (done, last, queue) = (entry.done.take(), entry.last.take(), std::mem::take(&mut entry.queue));
        match &result {
            Ok(()) => {
                entry.loaded = true;
                // It goes on where the old one was, and else with what comes from now on.
                entry.marks = match &last {
                    Some(last) => last.marks.clone(),
                    None => self.consoles.iter().map(|(content, c)| (*content, c.pane.with(|t| c.turn.now(t)))).collect(),
                };
                let (fresh, held) = (std::mem::take(&mut entry.fresh), std::mem::take(&mut entry.held));
                drop(self.registry.take_owner(&Owner::Plugin(name.into())));
                self.registry.take_in(fresh);
                self.plugins.failed.remove(name);
                self.place(name, &held);
            }
            Err(why) => {
                let source = entry.source.clone();
                entry.early.iter().for_each(|id| self.registry.remove_setting(id));
                let log = self.plugins.entries.remove(name).map(|e| e.log).unwrap_or_default();
                let kept = if let Some(mut entry) = last {
                    entry.log.extend(log);
                    // With what the new one wrote before it failed.
                    entry.log.drain(..entry.log.len().saturating_sub(LOG));
                    self.plugins.entries.insert(name.into(), *entry);
                    "; the previous version keeps running"
                } else {
                    // What it promised while it slept goes too.
                    self.clear_of(name);
                    ""
                };
                // A caller hears of it, all else stands in the status bar.
                if done.is_none() {
                    self.failed(name, Some(source), format!("{why}{kept}"));
                }
            }
        }
        // Its settings and commands may stand in the file, and that may have changed
        // while it loaded.
        self.follow_settings(Store::refresh);
        self.follow_plugins();
        for queued in queue {
            match (queued, &result) {
                (Queued::Event(id, payload), Ok(())) => self.plugins.emit_to(&self.registry, name, &id, &payload),
                (Queued::Event(..), Err(_)) => {}
                (Queued::Command(id, arguments, from, done), Ok(())) => self.ask_plugin(name, &id, arguments, from.as_deref(), done),
                (Queued::Command(.., done), Err(why)) => done(Err(why.clone())),
            }
        }
        if let Some(done) = done {
            done(result.map(|()| json!(name)));
        }
    }
}

/// All that a manifest promises.
fn promised_all(name: &str, manifest: Option<&Manifest>) -> Result<Registry<Handler>> {
    let (mut all, owner) = (Registry::default(), Owner::Plugin(name.into()));
    for setting in manifest.iter().flat_map(|m| &m.settings) {
        all.add_setting(&owner, setting.clone())?;
    }
    for command in manifest.iter().flat_map(|m| &m.commands) {
        all.add_command(&owner, promised(name, command))?;
    }
    Ok(all)
}

/// A command that is there before its code.
fn promised(name: &str, promise: &Promise) -> Command<Handler> {
    let Promise { id, title, category, arguments } = promise.clone();
    Command { id, title, category, effect: Effect::Risks, arguments, handler: Handler::Plugin(name.into()) }
}
