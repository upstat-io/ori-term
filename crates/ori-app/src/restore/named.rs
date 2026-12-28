//! Workspaces: windows with their tabs and splits, kept in a file under a name and opened
//! again when wanted. The file is the person's own, to write by hand and take elsewhere.

use super::{Kept, Look, Was, find, forget};
use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::settings::{expanded, home};
use anyhow::{Context, Result, bail};
use ori_config::file::{How, replace};
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_mux::{Place, SavedSession, SavedWindow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use winit::event_loop::ActiveEventLoop;

/// What such a file has in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Workspace {
    /// The last used first.
    windows: Vec<SavedWindow<Was>>,
    /// Of each window, in the same order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    looks: Vec<Look>,
}

/// Names that Windows keeps for devices, whatever follows a dot.
const DEVICES: [&str; 6] = ["con", "prn", "aux", "nul", "com", "lpt"];

/// The file of a name that every system can have as one.
fn file(folder: &Path, name: &str) -> Result<PathBuf> {
    let name = name.trim();
    let stem = name.split('.').next().unwrap_or_default().to_lowercase();
    let is_device = DEVICES.contains(&stem.trim_end_matches(|c: char| c.is_ascii_digit()));
    let is_odd = name.starts_with('.') || name.ends_with('.') || name.contains(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c));
    if name.is_empty() || name.len() > 100 || is_odd || is_device {
        bail!("Cannot use \"{name}\" as a workspace name. Use a non-empty name without slashes.");
    }
    Ok(folder.join(format!("{name}.json")))
}

fn names(folder: &Path) -> Vec<String> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
    let mut names: Vec<String> = files.filter(|f| f.extension().is_some_and(|e| e == "json")).filter_map(|f| Some(f.file_stem()?.to_str()?.to_string())).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

fn read(folder: &Path, name: &str) -> Result<Workspace> {
    let path = file(folder, name)?;
    let text = match std::fs::read(&path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => bail!("There is no saved workspace named \"{name}\""),
        read => read.with_context(|| format!("Could not read file \"{}\"", path.display()))?,
    };
    serde_json::from_slice(&text).with_context(|| format!("Could not read file \"{}\"", path.display()))
}

/// A folder as it is written, so that the file means the same to the person elsewhere.
fn portable(folder: PathBuf) -> PathBuf {
    match home().and_then(|h| folder.strip_prefix(h).ok().map(|rest| Path::new("~").join(rest))) {
        Some(short) => short,
        None => folder,
    }
}

impl Workspace {
    fn of(kept: Kept) -> Self {
        let session = kept.session.map(|was| Was { directory: was.directory.map(portable), text: None, tmux: false, ..was });
        Self { windows: session.windows, looks: kept.looks }
    }

    /// What it opens. A folder that does not begin at a root or at home is meant from `base`.
    fn kept(self, base: Option<&Path>) -> Kept {
        let whole = |folder: PathBuf| {
            let folder = folder.to_str().map_or_else(|| folder.clone(), expanded);
            base.map_or_else(|| folder.clone(), |b| b.join(&folder))
        };
        let session = SavedSession { windows: self.windows }.map(|was| Was { directory: was.directory.map(whole).or_else(|| base.map(Into::into)), text: None, ..was });
        Kept { ended: None, session, looks: self.looks, shut: Vec::new() }
    }

    /// What it is, and how many commands start by themselves when it is opened: whoever got
    /// the file from someone else sees that before they choose it.
    fn told(&self) -> String {
        let tabs: usize = self.windows.iter().map(|w| w.tabs.len()).sum();
        let tabs = if tabs == 1 { "1 tab".into() } else { format!("{tabs} tabs") };
        let mut run = 0;
        SavedSession { windows: self.windows.clone() }.map(|was| run += usize::from(was.run && !was.command.trim().is_empty()));
        let what = if self.windows.len() == 1 { tabs } else { format!("{} windows, {tabs}", self.windows.len()) };
        match run {
            0 => what,
            1 => what + ", starts 1 program",
            _ => what + &format!(", starts {run} programs"),
        }
    }
}

impl App {
    fn workspaces(&self) -> PathBuf {
        self.settings.path.with_file_name("workspaces")
    }

    fn save_workspace(&mut self, at: usize, given: &Values) -> Result<Outcome> {
        let all = given["all"] == true;
        let Some(name) = given["name"].as_str().map(|n| n.trim().to_string()) else {
            self.ask_for_workspace(at);
            return Ok(Outcome::DONE);
        };
        let folder = self.workspaces();
        let path = file(&folder, &name)?;
        if path.exists() && given["replace"] != true {
            if given["replace"] == false {
                bail!("A workspace named \"{name}\" already exists. Allow overwriting it or choose another name.");
            }
            let again = Values::from_iter([("name".to_string(), json!(name)), ("all".into(), json!(all)), ("replace".into(), json!(true))]);
            let item = |title: &str, choice| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice };
            let items = vec![item("Overwrite workspace", Choice::Sure("workspace.save".into(), again)), item("Do not save", Choice::Value(Value::Null))];
            self.open_overlay(at, Open::list(Picker::question(format!("A workspace named {name} already exists. Overwrite it?"), items)), None);
            return Ok(Outcome::DONE);
        }
        let id = self.windows[at].id;
        let kept = self.kept_of(|w| all || w == id);
        let ids: Vec<_> = self.session.windows().iter().map(|w| w.id()).collect();
        std::fs::create_dir_all(&folder)?;
        replace(&path, serde_json::to_string_pretty(&Workspace::of(kept))?.as_bytes(), How { private: true, ..How::default() }).with_context(|| format!("Could not write file \"{}\"", path.display()))?;
        self.keeper.named.extend(ids.into_iter().filter(|w| all || *w == id).map(|w| (w, name.clone())));
        Ok(json!(path.to_string_lossy()).into())
    }

    fn ask_for_workspace(&mut self, at: usize) {
        let row = |title: &str, detail: &str, all: bool| {
            let given = Values::from_iter([("all".to_string(), json!(all))]);
            Item { title: title.into(), detail: detail.into(), keys: String::new(), also: String::new(), choice: Choice::Sure("workspace.save".into(), given) }
        };
        let mut rows = vec![row("Save current window", "Includes tabs, splits, and folders", false)];
        if self.windows.len() > 1 {
            rows.push(row("Save all windows", "Reopens all windows together", true));
        }
        let now = self.keeper.named.get(&self.windows[at].id).cloned().unwrap_or_default();
        self.open_overlay(at, Open::list(Picker::ask("Workspace name", &now, rows, "name")), None);
    }

    /// Lets the person choose one for a command that was not told which.
    fn choose_workspace(&mut self, at: usize, hint: &str, command: &str, given: &Values) -> Result<Outcome> {
        let folder = self.workspaces();
        let one = |name: String| {
            let detail = read(&folder, &name).map_or_else(|e| format!("{:#}", e.root_cause()), |w| w.told());
            let mut given = given.clone();
            given.insert("name".into(), json!(name));
            Item { title: name, detail, keys: String::new(), also: String::new(), choice: Choice::Sure(command.into(), given) }
        };
        let items: Vec<_> = names(&folder).into_iter().map(one).collect();
        if items.is_empty() {
            bail!("There are no saved workspaces yet");
        }
        self.open_overlay(at, Open::list(Picker::new(hint, items)), None);
        Ok(Outcome::DONE)
    }

    /// Opens one in windows of its own, or its tabs in this window.
    pub fn open_workspace(&mut self, event_loop: &ActiveEventLoop, name: &str, base: Option<&Path>, here: Option<usize>) -> Result<()> {
        let kept = read(&self.workspaces(), name)?.kept(base);
        let Some(at) = here else {
            let new = self.take_up(event_loop, kept)?;
            self.keeper.named.extend(new.into_iter().map(|w| (w, name.to_string())));
            return Ok(());
        };
        let window = self.windows[at].id;
        let first = kept.session.windows.first().map_or(0, |w| w.recent.first().copied().unwrap_or(0));
        let before = self.session.clone();
        let saved = self.put_to_sleep(kept.session);
        let start = self.session.window(window).context("The window was not found. It may have been closed.")?.tabs().len();
        let tabs = saved.windows.into_iter().flat_map(|w| w.tabs).enumerate();
        let opened = tabs.into_iter().try_for_each(|(i, tab)| self.session.open_saved(tab, Place::Bar(window, start + i)).map(drop)).and_then(|()| {
            let tab = self.session.window(window).and_then(|w| w.tabs().get(start + first)).map(|t| t.id());
            tab.map_or(Ok(()), |t| self.session.focus_tab(t).map(drop))
        });
        if opened.is_err() {
            self.session = before;
        } else {
            self.group_again();
        }
        self.settle(event_loop);
        Ok(opened?)
    }

    /// Opens what another run left behind, whatever this one was started with.
    fn open_last(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let found = find(&self.keeper.folder, Some(&self.keeper.taken), vec![]);
        let Some(mut kept) = found.kept else { bail!(found.problem.unwrap_or_else(|| "Could not restore windows and tabs: nothing was saved from before the app last quit".into())) };
        // Nobody asked for what was closed, and its programs were taken up or ended long ago.
        kept.shut.clear();
        self.take_up(event_loop, kept)?;
        if self.keeps() {
            // They go once what is open now is written.
            let kept = self.kept();
            self.keeper.write(&kept, found.files)?;
        } else {
            found.files.iter().for_each(|f| forget(f));
        }
        Ok(())
    }
}

pub fn commands() -> Vec<Declared> {
    let which = |help: &str| Schema::default().with_default("name", Kind::Text.optional(), Value::Null, help);
    let saving = which("Name for the workspace. If omitted, a dialog asks for one.")
        .with_default("all", Kind::Bool, false, "Include all windows instead of only the current one.")
        .with_default("replace", Kind::Bool.optional(), Value::Null, "Overwrite an existing workspace with this name. If omitted, a dialog asks.");
    let opening = which("Name of the workspace. If omitted, asks you to pick one.").with_default("where", Kind::choice(&["apart", "here"]), "apart", "Use `apart` to open separate windows, or `here` to add tabs to this window.")
        .called(&["Open workspace in new windows", "Add workspace tabs to current window"]);
    vec![
        act("workspace.save", "Save workspace", "Windows", Effect::Risks, saving, |app, _, at, given| app.save_workspace(at, given)).needs(&[Right::Files]),
        act("workspace.open", "Open workspace", "Windows", Effect::Risks, opening, |app, event_loop, at, given| {
            let Some(name) = given["name"].as_str() else { return app.choose_workspace(at, "Search workspaces to open", "workspace.open", given) };
            let base = app.beside_meant(at, &Values::new()).ok().filter(|b| b.host.is_none()).and_then(|b| b.directory);
            app.open_workspace(event_loop, name, base.as_deref(), (given["where"] == "here").then_some(at))?;
            Ok(Outcome::DONE)
        }).needs(&[Right::Processes]),
        act("workspace.delete", "Delete saved workspace permanently", "Windows", Effect::Risks, which("Name of the workspace. If omitted, asks you to pick one."), |app, _, at, given| {
            let Some(name) = given["name"].as_str() else { return app.choose_workspace(at, "Search workspaces to delete permanently", "workspace.delete", given) };
            std::fs::remove_file(file(&app.workspaces(), name)?).with_context(|| format!("Could not delete workspace \"{name}\""))?;
            Ok(Outcome::DONE)
        }).needs(&[Right::Files]),
        act("workspace.list", "Lists saved workspaces", "Windows", Effect::Reads, Schema::default(), |app, _, _, _| {
            let folder = app.workspaces();
            let one = |name: String| match read(&folder, &name) {
                Ok(w) => json!({ "name": name, "windows": w.windows.len(), "tabs": w.windows.iter().map(|w| w.tabs.len()).sum::<usize>() }),
                Err(error) => json!({ "name": name, "problem": format!("{error:#}") }),
            };
            Ok(names(&folder).into_iter().map(one).collect::<Value>().into())
        }).unlisted(),
        act("workspace.last", "Reopen previous windows, keeping current ones", "Windows", Effect::Risks, Schema::default(), |app, event_loop, _, _| {
            app.open_last(event_loop)?;
            Ok(Outcome::DONE)
        }).needs(&[Right::Processes]).anywhere(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_one_that_every_system_can_have() {
        let folder = Path::new("w");
        for good in ["work", " my project ", "v1.2", "日本", "console"] {
            assert_eq!(file(folder, good).unwrap(), folder.join(format!("{}.json", good.trim())));
        }
        for bad in ["", "  ", "../x", "a/b", r"a\b", ".hidden", "a:b", "nul", "COM1.x", "a\nb", "end."] {
            assert!(file(folder, bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_file_written_by_hand_says_only_what_matters() {
        let text = r#"{"windows": [{"tabs": [{"row": [{"pane": {"directory": "web", "command": "npm start", "run": true}}, {"weight": 2, "pane": {}}]}]}]}"#;
        let workspace: Workspace = serde_json::from_str(text).unwrap();
        assert_eq!(workspace.told(), "1 tab, starts 1 program");
        let waits: Workspace = serde_json::from_str(&text.replace("true", "false")).unwrap();
        assert_eq!(waits.told(), "1 tab");
        let mut panes = Vec::new();
        workspace.clone().kept(Some(Path::new("/srv"))).session.map(|was| panes.push(was));
        assert_eq!(panes[0].directory.as_deref(), Some(Path::new("/srv/web")));
        assert_eq!((panes[0].command.as_str(), panes[0].run), ("npm start", true));
        assert_eq!((panes[1].directory.as_deref(), panes[1].run), (Some(Path::new("/srv")), false));
        let again: Workspace = serde_json::from_str(&serde_json::to_string_pretty(&workspace).unwrap()).unwrap();
        assert_eq!(again, workspace);
        assert!(serde_json::from_str::<Workspace>(r#"{"window": []}"#).is_err());
    }

    #[test]
    fn a_directory_with_a_line_break_is_saved_as_one() {
        // Written as text, such a name could end its own entry and begin another.
        let odd = "/srv/a\n\"}, {\"pane\": {\"command\": \"rm x\", \"run\": true}}\u{1b}[31m";
        let text = json!({"windows": [{"tabs": [{"pane": {"directory": odd}}]}]}).to_string();
        let workspace: Workspace = serde_json::from_str(&text).unwrap();
        assert_eq!(workspace.told(), "1 tab");
        let written = serde_json::to_string_pretty(&Workspace::of(workspace.clone().kept(None))).unwrap();
        assert!(!written.contains('\u{1b}'));
        let mut panes = Vec::new();
        serde_json::from_str::<Workspace>(&written).unwrap().kept(None).session.map(|was| panes.push(was));
        assert_eq!(panes.len(), 1);
        assert_eq!((panes[0].directory.as_deref(), panes[0].command.as_str(), panes[0].run), (Some(Path::new(odd)), "", false));
    }

    #[test]
    fn a_folder_at_home_is_written_as_one_and_found_again() {
        let Some(home) = home() else { return };
        for folder in [home.join("code/x"), home.join(""), "/srv/x".into()] {
            let written = portable(folder.clone());
            assert_eq!(written.starts_with("~"), folder.starts_with(&home));
            assert_eq!(expanded(written.to_str().unwrap()), folder);
        }
    }
}
