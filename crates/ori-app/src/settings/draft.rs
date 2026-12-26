//! Changes on the settings screen that wait to be saved. Nothing but the screen knows of them
//! until all of them count together.

use super::store::Store;
use crate::app::App;
use crate::commands::Handler;
use crate::outside;
use crate::overlay::{Open, Overlay};
use crate::picker::{Choice, Item, Picker};
use crate::screen::Next;
use anyhow::{Context, Result, bail};
use ori_config::{Change, Problem, Settings};
use ori_core::{Registry, SettingScope, Values};
use serde_json::{Value, json};

/// Whether two values mean the same, however a number is written.
fn alike(one: &Value, other: &Value) -> bool {
    one == other || one.as_f64().is_some_and(|n| Some(n) == other.as_f64())
}

fn is_of(change: &Change, id: &str, profile: Option<&str>) -> bool {
    (change.id.as_str(), change.profile.as_deref()) == (id, profile)
}

/// Whether a change belongs in the file, where what only a hand may change never is.
pub fn is_written(registry: &Registry<Handler>, change: &Change) -> bool {
    registry.setting(&change.id).is_ok_and(|s| s.scope != SettingScope::Hand)
}

/// What the last save did, so that it can be taken back and then be done again.
pub struct Saved {
    /// The text of the file before and since, and none where there was no file.
    was: Option<String>,
    is: Option<String>,
    /// For each setting the change that takes it back, and the one that was made.
    parts: Vec<(Change, Change)>,
    /// It was taken back, and can be done again.
    pub undone: bool,
}

/// What a file says itself of a setting.
fn said_in(file: &Settings, registry: &Registry<Handler>, change: &Change) -> Option<Value> {
    let (setting, profile) = (registry.setting(&change.id).ok()?, change.profile.as_deref());
    file.is_set(&change.id, profile).then(|| file.get(setting, profile).clone())
}

fn same(one: &Option<Value>, other: &Option<Value>) -> bool {
    match (one, other) {
        (Some(one), Some(other)) => alike(one, other),
        (one, other) => one.is_none() && other.is_none(),
    }
}

impl Saved {
    /// What the file is to be for this to be taken back, with the parts that are, and the ids
    /// of those that somebody has changed since. They are left alone.
    fn back(&self, registry: &Registry<Handler>, absent: &[String], now: Option<&str>, by_hand: &Option<Value>) -> Result<(Self, Vec<String>)> {
        let text = now.unwrap_or_default();
        let whole = now == self.is.as_deref();
        let file = if whole { Settings::default() } else { ori_config::read(text, registry, absent)?.0 };
        let stands = |made: &Change| if is_written(registry, made) { whole || same(&said_in(&file, registry, made), &made.value) } else { same(by_hand, &made.value) };
        let (kept, left): (Vec<_>, Vec<_>) = self.parts.iter().cloned().partition(|(_, made)| stands(made));
        // The old text as a whole has every sign in its place again.
        let to = if whole {
            self.was.clone()
        } else {
            let back: Vec<Change> = kept.iter().map(|(back, _)| back).filter(|c| is_written(registry, c)).cloned().collect();
            if back.is_empty() { now.map(String::from) } else { Some(ori_config::change(text, &back)?) }
        };
        let parts = kept.into_iter().map(|(back, made)| (made, back)).collect();
        Ok((Self { was: now.map(String::from), is: to, parts, undone: !self.undone }, left.into_iter().map(|(_, made)| made.id).collect()))
    }

    /// What becomes of the setting that is in no file, if it is among them.
    fn by_hand(&self) -> Option<Option<Value>> {
        self.parts.iter().find(|(_, made)| made.id == outside::SETTING).map(|(_, made)| made.value.clone())
    }
}

/// The question to who leaves with changes that are not saved.
pub fn asks() -> Picker {
    let item = |title: &str, value: Value| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice: Choice::Value(value) };
    let answers = vec![item("Save and close", json!(true)), item("Discard and close", json!(false)), item("Keep editing", Value::Null)];
    Picker::question("Save changes to your settings before closing?", answers)
}

impl Store {
    /// Has a change wait to be saved. One back to what counts already leaves nothing to save.
    pub fn propose(&mut self, registry: &Registry<Handler>, mut change: Change) -> Result<()> {
        if let Some(value) = &mut change.value {
            registry.check_setting(&change.id, value)?;
        }
        let (setting, profile) = (registry.setting(&change.id)?, change.profile.as_deref());
        let is_set = self.file.is_set(&change.id, profile);
        let same = match &change.value {
            // A profile may hold on to what counts for all now.
            Some(value) => (is_set || profile.is_none()) && alike(value, self.file.get(setting, profile)),
            None => !is_set,
        };
        self.withdraw(&change.id, profile);
        if !same {
            self.draft.push(change);
        }
        Ok(())
    }

    pub fn withdraw(&mut self, id: &str, profile: Option<&str>) {
        self.draft.retain(|c| !is_of(c, id, profile));
    }

    pub fn proposed(&self, id: &str, profile: Option<&str>) -> Option<&Change> {
        self.draft.iter().find(|c| is_of(c, id, profile))
    }

    /// What is wrong here and not with another.
    pub fn problem_beside(&self, other: &Self) -> Option<&Problem> {
        self.problems.iter().find(|p| !other.problems.iter().any(|o| o.what == p.what))
    }

    pub fn waits(&self) -> bool {
        !self.draft.is_empty()
    }

    /// The setting that is in no file, if it was changed.
    fn by_hand(&self) -> Option<Value> {
        Some(self.said(outside::SETTING).clone()).filter(|v| !v.is_null())
    }

    /// The save of all that waits, if all of it can count.
    pub fn to_save(&self, registry: &Registry<Handler>) -> Result<Saved> {
        let text = self.text_to_save(registry)?;
        let was = ori_config::load(&self.path)?;
        let (file, _) = ori_config::read(was.as_deref().unwrap_or_default(), registry, &self.absent)?;
        let part = |made: &Change| {
            let value = if is_written(registry, made) { said_in(&file, registry, made) } else { self.by_hand() };
            (Change { value, ..made.clone() }, made.clone())
        };
        let parts = self.draft.iter().map(part).collect();
        // What only a hand may change leaves the file as it is.
        let is = if text == self.text { was.clone() } else { Some(text) };
        Ok(Saved { was, is, parts, undone: false })
    }

    /// What takes the last save back, and the ids of what somebody changed since.
    pub fn taken_back(&self, registry: &Registry<Handler>) -> Result<(Saved, Vec<String>)> {
        let saved = self.saved.as_ref().context("nothing was saved")?;
        saved.back(registry, &self.absent, ori_config::load(&self.path)?.as_deref(), &self.by_hand())
    }

    /// The text of the file with all that waits, if all of it can count.
    pub fn text_to_save(&self, registry: &Registry<Handler>) -> Result<String> {
        let text = ori_config::load(&self.path)?.unwrap_or_default();
        let written: Vec<Change> = self.draft.iter().filter(|c| is_written(registry, c)).cloned().collect();
        let changed = ori_config::change(&text, &written)?;
        if text != self.text {
            bail!("Nothing was saved because the settings file changed elsewhere. Its new values and your edits are shown. Check them and save again.");
        }
        if let Some(problem) = self.drafted(registry)?.problem_beside(self) {
            bail!("{}", problem.what);
        }
        Ok(changed)
    }
}

impl App {
    /// Has a change from the settings screen wait to be saved.
    pub fn propose_setting(&mut self, change: Change) -> Result<()> {
        if self.is_by_hand(&change.id) {
            self.may_say_by_hand(&change.id, change.value.as_ref())?;
        }
        self.settings.propose(&self.registry, change)
    }

    /// Puts all that waits into the file and in force, or nothing of it.
    pub fn save_settings(&mut self) -> Result<()> {
        if self.settings.draft.is_empty() {
            return Ok(());
        }
        let result = self.write_draft();
        self.saved(result)
    }

    /// Takes the last save back, or does it again after that.
    pub fn revert(&mut self) -> Result<()> {
        if !self.settings.draft.is_empty() {
            bail!("Cannot undo the last save while the settings window has unsaved changes. Save or discard them first.");
        }
        if self.settings.saved.is_none() {
            bail!("Cannot undo the last save because no settings have been saved since the app started");
        }
        let (next, left) = self.settings.taken_back(&self.registry)?;
        let result = self.put(&next);
        if result.is_ok() {
            self.settings.saved = Some(next).filter(|s| !s.parts.is_empty());
        }
        self.saved(result)?;
        if !left.is_empty() {
            let names = left.iter().map(|id| format!("`{id}`")).collect::<Vec<_>>().join(", ");
            bail!("The last save was undone, except for settings edited in the settings file since then: {names}. Review or change them here.");
        }
        Ok(())
    }

    /// Has all follow the file, and says so if the desktop does not do what is wanted now.
    fn saved(&mut self, result: Result<()>) -> Result<()> {
        let blurs = |app: &Self| app.settings.now.style.blur && app.settings.now.style.opacity < u8::MAX;
        let before = blurs(self);
        // Also if it failed: somebody else may have changed the file.
        self.reload_settings();
        if !before && blurs(self) && self.windows.iter().any(|w| w.is_refused_blur()) {
            self.fail("Desktop blur is off, so nothing is blurred. In KDE, turn on Blur in System Settings under Desktop Effects. Once it is on, change a setting or restart the app.".into());
        }
        result
    }

    fn write_draft(&mut self) -> Result<()> {
        let saved = self.settings.to_save(&self.registry)?;
        self.put(&saved)?;
        self.settings.draft.clear();
        self.settings.saved = Some(saved);
        Ok(())
    }

    /// Writes the file, and what only a hand may change, or neither of them.
    fn put(&mut self, saved: &Saved) -> Result<()> {
        let (before, by_hand) = (self.settings.by_hand(), saved.by_hand());
        if let Some(value) = &by_hand {
            self.may_say_by_hand(outside::SETTING, value.as_ref())?;
            self.say_by_hand(value.clone())?;
        }
        let path = &self.settings.path;
        let written = match &saved.is {
            is if *is == saved.was => Ok(()),
            Some(text) => ori_config::save(path, text),
            None => std::fs::remove_file(path),
        };
        if let Err(error) = written.with_context(|| format!("Could not write file \"{}\"", path.display())) {
            if by_hand.is_some() {
                self.say_by_hand(before)?;
            }
            return Err(error);
        }
        Ok(())
    }

    /// Asks the person who leaves the settings screen what is to become of changes that are not
    /// saved. After the answer the command runs, if there is one. False if nothing would be lost.
    pub fn asks_to_leave(&mut self, at: usize, next: Option<(String, Values)>) -> bool {
        self.asks_on_screen(at, next.map(|(command, given)| Next::Run(command, given)))
    }

    fn asks_on_screen(&mut self, at: usize, next: Option<Next>) -> bool {
        if self.settings.draft.is_empty() {
            return false;
        }
        let Some(Overlay { open: Open::Settings(screen), .. }) = &mut self.windows[at].overlay else { return false };
        screen.ask_to_leave(next);
        self.windows[at].refresh();
        true
    }

    /// The same where the changes would be lost with the app, whatever is open in the window.
    pub fn asks_for_unsaved(&mut self, at: usize, next: Next) -> bool {
        if self.settings.draft.is_empty() {
            return false;
        }
        match self.windows[at].overlay.as_ref().and_then(Overlay::screen) {
            // Asked anew, it would forget what the person was about to choose.
            Some(screen) if matches!(next, Next::End(..)) && screen.asks_to_leave() => return true,
            Some(_) => {}
            None => self.open_settings(at),
        }
        self.asks_on_screen(at, Some(next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::registry;
    use std::path::PathBuf;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let folder = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("draft-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            Self(folder)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Does what the app does with it, but for the way in from outside.
    fn put(store: &mut Store, registry: &Registry<Handler>, saved: Saved) {
        match &saved.is {
            Some(text) => ori_config::save(&store.path, text).unwrap(),
            None => std::fs::remove_file(&store.path).unwrap(),
        }
        if let Some(value) = saved.by_hand() {
            store.say(outside::SETTING, value);
        }
        store.draft.clear();
        store.saved = Some(saved);
        store.load(registry);
    }

    fn in_force(store: &Store, registry: &Registry<Handler>) -> Vec<Value> {
        let all = [None, Some("work")].into_iter().flat_map(|p| registry.settings().map(move |(_, s)| store.file.get(s, p).clone()));
        all.chain([json!(store.scheme_of(None).2), json!(store.bindings.len())]).collect()
    }

    fn save(store: &mut Store, registry: &Registry<Handler>, changes: &[(&str, Option<&str>, Option<Value>)]) {
        for (id, profile, value) in changes {
            store.propose(registry, Change { id: id.to_string(), profile: profile.map(String::from), value: value.clone() }).unwrap();
        }
        let saved = store.to_save(registry).unwrap();
        put(store, registry, saved);
    }

    fn several() -> Vec<(&'static str, Option<&'static str>, Option<Value>)> {
        vec![
            ("colors.scheme", None, Some(json!("Brutal Light"))),
            ("input.keys", None, Some(json!({ "ctrl+shift+f5": "tab.close" }))),
            ("text.size", None, None),
            ("text.ligatures", None, Some(json!(false))),
            ("scrollback.lines", Some("work"), Some(json!(7))),
            (outside::SETTING, None, Some(json!("reading"))),
        ]
    }

    #[test]
    fn a_save_that_is_taken_back_leaves_every_sign_as_it_was_and_can_be_done_again() {
        let (registry, scratch) = (registry(), Scratch::new("back"));
        for before in [Some("# mine\n[text]   # big\nsize  =  14.0 # so\n\n[input.keys]\n'ctrl+shift+f6' = 'tab.new'\n[profiles.work]\n"), None] {
            let path = scratch.0.join(format!("{}.toml", before.is_some()));
            before.into_iter().for_each(|text| std::fs::write(&path, text).unwrap());
            let mut store = Store::open(path.clone(), &registry);
            let was = in_force(&store, &registry);
            save(&mut store, &registry, &if before.is_some() { several() } else { several().into_iter().filter(|c| c.2.is_some()).collect() });
            let (now, text) = (in_force(&store, &registry), std::fs::read_to_string(&path).unwrap());
            assert!(now != was && Some(text.as_str()) != before);
            let (back, left) = store.taken_back(&registry).unwrap();
            assert!(back.undone && left.is_empty());
            put(&mut store, &registry, back);
            assert_eq!(std::fs::read_to_string(&path).ok().as_deref(), before);
            assert!(in_force(&store, &registry) == was);
            let (again, left) = store.taken_back(&registry).unwrap();
            assert!(!again.undone && left.is_empty());
            put(&mut store, &registry, again);
            assert!(std::fs::read_to_string(&path).unwrap() == text && in_force(&store, &registry) == now);
        }
    }

    #[test]
    fn what_was_edited_since_a_save_stays_when_that_is_taken_back() {
        let (registry, scratch) = (registry(), Scratch::new("edited"));
        let path = scratch.0.join("settings.toml");
        std::fs::write(&path, "text.size = 14 # so\n").unwrap();
        let mut store = Store::open(path.clone(), &registry);
        save(&mut store, &registry, &[("text.size", None, Some(json!(20))), ("text.ligatures", None, Some(json!(false))), ("window.opacity", None, Some(json!(80)))]);
        let edited = std::fs::read_to_string(&path).unwrap().replace("80", "70") + "# a new remark\n";
        std::fs::write(&path, &edited).unwrap();
        store.load(&registry);
        let (back, left) = store.taken_back(&registry).unwrap();
        assert_eq!(left, ["window.opacity"]);
        put(&mut store, &registry, back);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("text.size = 14") && text.contains("# so") && text.contains("70") && text.contains("# a new remark") && !text.contains("ligatures"), "{text}");
        // Again is only for what was taken back.
        let (again, left) = store.taken_back(&registry).unwrap();
        assert!(left.is_empty() && again.parts.len() == 2);
        put(&mut store, &registry, again);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), edited);
    }
}
