//! Brings the themes of other terminals into the folder `themes`, in our format, where
//! they can be looked at, changed and shared. Files of the person are never replaced
//! unless they say so.

pub mod files;
pub mod live;
pub mod look;
pub mod maker;

use crate::app::Signal;
use crate::commands::{act, Declared, Outcome};
use crate::chrome::Area;
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::settings::{expanded, home};
use crate::theme;
use live::Making;
use anyhow::{Context, Result, bail};
use ori_config::Change;
use ori_config::file::{How, replace};
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_theme::{Format, Scheme, Shade};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Files looked at in a folder, and how deep it is walked.
const MOST_FILES: usize = 20_000;
const DEEPEST: usize = 8;
/// Problems told one by one.
const MOST_PROBLEMS: usize = 50;

/// Where other terminals keep settings and themes, from the person's own directory or
/// from what the variable in front says.
const PLACES: &[(&str, &str)] = &[
    ("Alacritty", "~/.config/alacritty"),
    ("Alacritty", "~/.alacritty.toml"),
    ("Alacritty", "~/.alacritty.yml"),
    ("Alacritty", "%APPDATA%/alacritty"),
    ("kitty", "~/.config/kitty"),
    ("foot", "~/.config/foot"),
    ("Ghostty", "~/.config/ghostty"),
    ("Ghostty", "~/Library/Application Support/com.mitchellh.ghostty"),
    ("WezTerm", "~/.config/wezterm"),
    ("WezTerm", "~/.wezterm.lua"),
    ("Windows Terminal", "%LOCALAPPDATA%/Packages/Microsoft.WindowsTerminal_8wekyb3d8bbwe/LocalState/settings.json"),
    ("Windows Terminal", "%LOCALAPPDATA%/Packages/Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe/LocalState/settings.json"),
    ("Windows Terminal", "%LOCALAPPDATA%/Microsoft/Windows Terminal"),
    ("Windows Terminal", "%PROGRAMDATA%/Microsoft/Windows Terminal/Fragments"),
    ("iTerm2", "~/Library/Preferences/com.googlecode.iterm2.plist"),
    ("iTerm2", "~/Library/Application Support/iTerm2/DynamicProfiles"),
    ("Terminal", "~/Library/Preferences/com.apple.Terminal.plist"),
    ("Warp", "~/.warp/themes"),
    ("Warp", "~/.local/share/warp-terminal/themes"),
    ("Warp", "%APPDATA%/warp/Warp/data/themes"),
    ("Konsole", "~/.local/share/konsole"),
    ("Ptyxis", "~/.local/share/org.gnome.Ptyxis/palettes"),
    ("Ptyxis", "~/.var/app/app.devsuite.Ptyxis/data/app.devsuite.Ptyxis/palettes"),
    ("Tilix", "~/.config/tilix/schemes"),
    ("Terminator", "~/.config/terminator/config"),
    ("Xfce Terminal", "~/.config/xfce4/terminal"),
    ("Xfce Terminal", "~/.local/share/xfce4/terminal/colorschemes"),
    ("Rio", "~/.config/rio"),
    ("Rio", "%LOCALAPPDATA%/rio"),
    ("Tabby", "~/.config/tabby/config.yaml"),
    ("Tabby", "~/Library/Application Support/tabby/config.yaml"),
    ("Tabby", "%APPDATA%/tabby/config.yaml"),
    ("Hyper", "~/.hyper.js"),
    ("Hyper", "~/.config/Hyper/.hyper.js"),
    ("Hyper", "%APPDATA%/Hyper/.hyper.js"),
    ("mintty", "~/.minttyrc"),
    ("mintty", "~/.config/mintty"),
    ("Termux", "~/.termux/colors.properties"),
    ("X resources", "~/.Xresources"),
    ("X resources", "~/.Xdefaults"),
];

/// Names of files that say nothing about the colours in them.
const GENERIC: [&str; 9] = ["config", "settings", "colors", "init", "current-theme", "theme", "terminalrc", "wezterm", "profiles"];

/// The places of that list that exist, with what they belong to.
fn places() -> Vec<(&'static str, PathBuf)> {
    let from = |path: &str| {
        if let Some((variable, rest)) = path.strip_prefix('%').and_then(|p| p.split_once("%/")) {
            return std::env::var_os(variable).map(|v| PathBuf::from(v).join(rest));
        }
        let rest = path.strip_prefix("~/")?;
        let set = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        match (rest.strip_prefix(".config/").zip(set("XDG_CONFIG_HOME")), rest.strip_prefix(".local/share/").zip(set("XDG_DATA_HOME"))) {
            (Some((rest, base)), _) | (_, Some((rest, base))) => Some(base.join(rest)),
            _ => home().map(|h| h.join(rest)),
        }
    };
    PLACES.iter().filter_map(|(owner, path)| Some((*owner, from(path)?))).filter(|(_, p)| p.exists()).collect()
}

#[derive(Debug, Serialize)]
struct Brought {
    name: String,
    shade: &'static str,
    format: &'static str,
    from: String,
    /// What was missing or guessed.
    notes: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
struct Report {
    imported: Vec<Brought>,
    /// Those whose colours are in the folder already, by the name they have there.
    there_already: Vec<String>,
    problems: Vec<String>,
    /// Files without a colour scheme.
    others: usize,
}

fn shade(scheme: &Scheme) -> &'static str {
    if scheme.shade == Shade::Light { "light" } else { "dark" }
}

/// Every file in a folder, or the one. Links to files count, since people keep their
/// settings elsewhere that way; links to folders do not, or it might never end.
fn files(place: &Path) -> Vec<PathBuf> {
    if !place.is_dir() {
        return vec![place.into()];
    }
    let (mut found, mut folders) = (Vec::new(), vec![(place.to_path_buf(), 0)]);
    while let Some((folder, depth)) = folders.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries.into_iter().filter(|e| !e.file_name().to_string_lossy().starts_with('.')) {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && depth < DEEPEST => folders.push((entry.path(), depth + 1)),
                Ok(kind) if !kind.is_dir() && entry.path().is_file() => found.push(entry.path()),
                _ => {}
            }
            if found.len() == MOST_FILES {
                return found;
            }
        }
    }
    found
}

/// A name that is a file's on every system.
fn file_name(name: &str) -> String {
    let harmless: String = name.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '-' } else { c }).collect();
    let mut name = harmless.trim_matches(['.', ' ']);
    // Such names may be 255 bytes long, and more is put at the end.
    while name.len() > 200 {
        name = &name[..name.char_indices().next_back().map_or(0, |(i, _)| i)];
    }
    let device = name.split('.').next().unwrap_or_default().to_lowercase();
    let port = |start: &str| device.strip_prefix(start).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    if ["con", "prn", "aux", "nul"].contains(&device.as_str()) || port("com") || port("lpt") { format!("{name} theme") } else { name.into() }
}

fn alike(a: &Scheme, b: &Scheme) -> bool {
    (a.foreground, a.background, a.palette) == (b.foreground, b.background, b.palette)
}

/// A theme that has its name already.
struct Taken {
    scheme: Option<Scheme>,
    /// Its file, unless it came with this import.
    path: Option<PathBuf>,
}

struct Importer {
    folder: PathBuf,
    replace: bool,
    taken: HashMap<String, Taken>,
    report: Report,
}

impl Importer {
    fn new(folder: &Path, replace: bool) -> Self {
        let there = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path());
        let named = there.filter_map(|p| Some((p.file_stem()?.to_str()?.to_lowercase(), Taken { scheme: None, path: Some(p.clone()) })));
        let mut taken: HashMap<_, _> = named.collect();
        for name in theme::built_in_names() {
            taken.insert(name.to_lowercase(), Taken { scheme: theme::built_in(name), path: None });
        }
        Self { folder: folder.into(), replace, taken, report: Report::default() }
    }

    fn trouble(&mut self, problem: String) {
        if self.report.problems.len() < MOST_PROBLEMS {
            self.report.problems.push(problem);
        }
    }

    /// Everything in a file. `owner` names what has no name of its own.
    fn take(&mut self, file: &Path, mut schemes: Vec<Scheme>, owner: Option<&str>) {
        // The two halves of one theme.
        let paired: Vec<bool> = schemes.iter().map(|s| schemes.iter().any(|o| o.name == s.name && o.shade != s.shade)).collect();
        for (scheme, paired) in schemes.iter_mut().zip(paired) {
            if let Some(owner) = owner.filter(|_| GENERIC.contains(&scheme.name.to_lowercase().trim_start_matches('.'))) {
                scheme.name = owner.into();
            }
            if paired {
                scheme.name += if scheme.shade == Shade::Light { " Light" } else { " Dark" };
            }
        }
        for scheme in schemes {
            self.put(file, scheme);
        }
    }

    fn put(&mut self, from: &Path, mut scheme: Scheme) {
        let base = Some(file_name(&scheme.name)).filter(|n| !n.is_empty()).unwrap_or_else(|| scheme.format.label().into());
        let mut name = base.clone();
        let mut target = None;
        for i in 2.. {
            let Some(taken) = self.taken.get_mut(&name.to_lowercase()) else { break };
            if let (None, Some(path)) = (&taken.scheme, &taken.path) {
                taken.scheme = theme::read(path, None).ok().map(|mut all| all.swap_remove(0));
            }
            if taken.scheme.as_ref().is_some_and(|s| alike(s, &scheme)) {
                if taken.path.is_some() {
                    self.report.there_already.push(name);
                }
                return;
            }
            if let Some(path) = taken.path.clone() {
                if !self.replace {
                    return self.trouble(format!("{} was skipped because another color scheme named {name} exists. Use `replace=true` to overwrite it.", from.display()));
                }
                if path.extension().is_none_or(|e| e != "json") {
                    return self.trouble(format!("{} was skipped because color scheme {name} is in your own file {}. Delete that file first to replace it.", from.display(), path.display()));
                }
                target = Some(path);
                break;
            }
            name = format!("{base} {i}");
        }
        scheme.name.clone_from(&name);
        let path = target.unwrap_or_else(|| self.folder.join(format!("{name}.json")));
        // Whole or not at all, since the app may be reading it.
        let written = std::fs::create_dir_all(&self.folder).and_then(|()| replace(&path, ori_theme::export(&scheme).as_bytes(), How::default()));
        if let Err(error) = written {
            return self.trouble(format!("{}: {error}", path.display()));
        }
        self.report.imported.push(Brought { name: name.clone(), shade: shade(&scheme), format: scheme.format.label(), from: from.to_string_lossy().into_owned(), notes: scheme.notes.clone() });
        self.taken.insert(name.to_lowercase(), Taken { scheme: Some(scheme), path: None });
    }

    /// All of a folder. What holds no scheme is only counted.
    fn walk(&mut self, place: &Path, format: Option<Format>, owner: Option<&str>) {
        for file in files(place) {
            match theme::read(&file, format) {
                Ok(schemes) => self.take(&file, schemes, owner),
                Err(problem) if problem.broken => self.trouble(problem.told),
                Err(_) => self.report.others += 1,
            }
        }
    }
}

fn import(folder: &Path, from: &Path, format: Option<Format>, replace: bool) -> Result<Report, String> {
    let mut importer = Importer::new(folder, replace);
    if from.is_dir() {
        importer.walk(from, format, None);
    } else {
        importer.take(from, theme::read(from, format)?, None);
    }
    Ok(importer.report)
}

fn bring(folder: &Path, places: &[(&str, PathBuf)]) -> Report {
    let mut importer = Importer::new(folder, false);
    for (owner, place) in places {
        importer.walk(place, None, Some(owner));
    }
    importer.report
}

/// The files in the folder of themes, by name.
fn in_folder(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect();
    paths.sort();
    paths
}

/// Every theme there is, with whether it is light, or what is wrong with it.
fn list(folder: &Path) -> Value {
    let row = |s: &Scheme, path: Option<&Path>| {
        let name = path.and_then(Path::file_stem).map_or(s.name.clone().into(), |n| n.to_string_lossy());
        json!({ "name": name, "shade": shade(s), "format": s.format.label(), "file": path.map(Path::to_string_lossy), "background": ori_theme::color::hex(s.background), "foreground": ori_theme::color::hex(s.foreground) })
    };
    let paths = in_folder(folder);
    let taken: HashSet<String> = paths.iter().filter_map(|p| Some(p.file_stem()?.to_string_lossy().to_lowercase())).collect();
    let files = paths.iter().map(|p| theme::read(p, None).map_or_else(|problem| json!({ "file": p.to_string_lossy(), "problem": problem.told }), |all| row(&all[0], Some(p))));
    let shipped = theme::shipped().into_iter().filter(|s| !taken.contains(&s.name.to_lowercase()));
    theme::built_in_names().filter_map(theme::built_in).map(|s| row(&s, None)).chain(files).chain(shipped.map(|s| row(&s, None))).collect()
}

/// Does what reads many files on a thread of its own.
fn aside(work: impl FnOnce(&Path) -> Result<Value, String> + Send + 'static, then: Option<ori_mux::WindowId>) -> Result<Outcome> {
    Ok(Outcome::Later(Box::new(move |app, done| {
        let (folder, proxy) = (app.settings.themes_folder(), app.proxy.clone());
        std::thread::Builder::new().name("themes".into()).spawn(move || {
            let result = work(&folder);
            // A name that was missing may be there now.
            let _ = proxy.send_event(Signal::Settings);
            if let Some(window) = then.filter(|_| result.is_ok()) {
                let _ = proxy.send_event(Signal::Themes(window));
            }
            done(result);
        })?;
        Ok(())
    })))
}

impl crate::app::App {
    /// Shows every theme there is, each on what is open while it is selected.
    pub fn choose_theme(&mut self, at: usize) {
        let profile = self.console(at, &Values::new()).ok().and_then(|c| c.profile.clone());
        let (id, profile, now) = self.settings.scheme_of(profile.as_deref());
        let detail = profile.as_ref().map(|p| format!("Color scheme for profile {p}"));
        let read = |path: PathBuf| Some((path.file_stem()?.to_string_lossy().to_lowercase(), theme::shade_of(&path)?));
        let own: HashMap<String, Shade> = in_folder(&self.settings.themes_folder()).into_iter().filter_map(read).collect();
        let item = |(name, shade): (String, Option<Shade>)| {
            let shade = shade.or_else(|| Some(theme::built_in(&name)?.shade)).or_else(|| own.get(&name.to_lowercase()).copied()).map_or("", theme::shade_title);
            let detail = detail.clone().unwrap_or_else(|| shade.into());
            Item { also: shade.into(), keys: String::new(), detail, choice: Choice::Value(json!(name)), title: name }
        };
        let names = self.settings.schemes_with_shades().into_iter().map(item).collect();
        self.open_trial(at, Picker::new("Search color schemes", names), id, profile, json!(now));
    }
}

/// Black, white and the usual sixteen, to begin from nothing.
const BARE: &str = "background #000000\nforeground #ffffff\ncursor #ffffff\nselection_background #444444\n";

impl crate::app::App {
    /// Opens the panel in which a theme is made, begun from the one of this name, from what
    /// is worn, or from nothing. What was not finished comes back.
    fn make_theme(&mut self, at: usize, from: Option<&str>) -> Result<()> {
        if let (None, Some(making)) = (from, self.settings.unfinished.take()) {
            self.open_overlay(at, Open::Theme(making), None);
            return Ok(());
        }
        let profile = self.console(at, &Values::new()).ok().and_then(|c| c.profile.clone());
        let worn = self.settings.scheme_of(profile.as_deref()).2;
        let folder = self.settings.themes_folder();
        let find = |name: &str| theme::find(name, Path::new(name), &folder).map_err(anyhow::Error::msg);
        let (base, scheme, other) = match from {
            Some("") => ("New color scheme".to_string(), ori_theme::import(Some("new.conf"), BARE.as_bytes()).map_err(|e| anyhow::anyhow!("{e}"))?.swap_remove(0), None),
            name => {
                let name = name.unwrap_or(&worn);
                // Not a path, or it would read what a plugin may not.
                let all = self.settings.schemes();
                let name = all.iter().find(|s| s.eq_ignore_ascii_case(name)).with_context(|| format!("Color scheme \"{name}\" was not found. Check the name or choose another color scheme."))?;
                let beside = self.settings.schemes_beside(name);
                let other = other_half(name, &beside).and_then(|o| Some((o.clone(), find(o).ok()?.0)));
                (name.clone(), find(name)?.0, other)
            }
        };
        let own = |name: &str| files::of(&folder, name).is_some_and(|p| p.extension().is_some_and(|e| e == "json"));
        let mine: Vec<String> = std::iter::once(&base).chain(other.iter().map(|o| &o.0)).filter(|n| own(n)).cloned().collect();
        let name = if mine.contains(&base) { base.clone() } else { files::free(&folder, &if from == Some("") { base.clone() } else { format!("{base} copy") }) };
        let mut making = Making::new(&name, &worn, scheme, other.map(|o| o.1));
        making.mine = mine;
        self.open_overlay(at, Open::Theme(Box::new(making)), None);
        Ok(())
    }

    /// Has all that is open wear the colours that count now.
    pub fn restyle(&mut self) {
        self.consoles.values_mut().for_each(|c| c.restyle(&self.settings, &self.registry));
        self.theme = self.settings.theme(None).clone();
        for window in &self.windows {
            window.native.color(&window.handle, self.theme.chrome.base);
        }
    }

    fn making(&mut self, at: usize) -> Option<&mut Making> {
        match &mut self.windows.get_mut(at)?.overlay.as_mut()?.open {
            Open::Theme(making) => Some(making),
            _ => None,
        }
    }

    pub fn theme_act(&mut self, at: usize, act: live::Act) {
        match act {
            live::Act::Nothing => {}
            live::Act::Shown => self.windows[at].refresh_overlay(),
            live::Act::Cancel => {
                self.close_overlay(at);
                self.settings.unfinished = None;
            }
            live::Act::Save => {
                if let Err(problem) = self.save_theme(at)
                    && let Some(making) = self.making(at)
                {
                    making.problem = Some(problem.to_string());
                }
                self.windows[at].refresh();
            }
        }
    }

    pub fn click_theme(&mut self, at: usize, spot: live::Spot) {
        if let Some(act) = self.making(at).map(|m| m.click(spot, (0.0, 0.0))) {
            self.theme_act(at, act);
        }
    }

    /// The pointer pulls in the picker.
    pub fn pull_color(&mut self, at: usize, spot: live::Spot, begins: bool) {
        let window = &self.windows[at];
        let Some((_, area)) = window.areas().into_iter().find(|a| a.0 == Area::Theme(spot)) else { return };
        let within = ((window.pointer.0 - area.x as f64) / area.width.max(1) as f64, (window.pointer.1 - area.y as f64) / area.height.max(1) as f64);
        let within = (within.0.clamp(0.0, 1.0), within.1.clamp(0.0, 1.0));
        if let Some(act) = self.making(at).map(|m| if begins { m.click(spot, within) } else { m.pull(spot, within) }) {
            self.theme_act(at, act);
        }
    }

    pub fn let_go_of_color(&mut self, at: usize) {
        if let Some(making) = self.making(at) {
            making.let_go();
        }
    }

    /// Writes the theme and puts it on. If that fails the panel stays as it is.
    fn save_theme(&mut self, at: usize) -> Result<()> {
        let folder = self.settings.themes_folder();
        let Some(making) = self.making(at) else { return Ok(()) };
        let halves: Vec<Scheme> = making.maker.halves().cloned().collect();
        let names = files::save(&folder, making.name.text(), &halves.iter().collect::<Vec<_>>(), &making.mine).map_err(anyhow::Error::msg)?;
        let profile = self.console(at, &Values::new()).ok().and_then(|c| c.profile.clone());
        let (id, profile, now) = self.settings.scheme_of(profile.as_deref());
        // The files are its own from here on, should the settings refuse it.
        if let Some(making) = self.making(at) {
            making.mine.extend(names.iter().cloned());
        }
        // The light half is found by its name, unless another was set for the light.
        let named: Vec<(&str, &String)> = match (names.as_slice(), id) {
            ([dark, light], "colors.light_scheme") => vec![("colors.scheme", dark), (id, light)],
            ([name, ..], _) => vec![(id, name)],
            _ => Vec::new(),
        };
        let changes: Vec<_> = named.into_iter().filter(|(_, name)| **name != now).map(|(id, name)| Change { id: id.into(), profile: profile.clone(), value: Some(json!(name)) }).collect();
        self.write_settings(&changes)?;
        self.close_overlay(at);
        self.settings.unfinished = None;
        Ok(())
    }

    /// Has the settings that name a theme name it as it is called now, or not at all.
    fn follow_name(&mut self, from: &str, to: Option<&str>) -> Result<()> {
        let profiles: Vec<Option<String>> = std::iter::once(None).chain(self.settings.profiles().map(|p| Some(p.to_string()))).collect();
        for profile in profiles {
            for id in ["colors.scheme", "colors.light_scheme"] {
                if self.settings.text_set(&self.registry, id, profile.as_deref()).is_some_and(|n| n.eq_ignore_ascii_case(from)) {
                    let given = Values::from_iter([("id".to_string(), json!(id)), ("profile".to_string(), json!(profile))]);
                    self.set(&given, to.map(|t| json!(t)))?;
                }
            }
        }
        self.reload_settings();
        Ok(())
    }

    /// Lists the person's own themes, for one to be renamed or deleted.
    fn ask_for_theme(&mut self, at: usize, hint: &str, choice: impl Fn(&str) -> Choice) -> Result<()> {
        let folder = self.settings.themes_folder();
        let names = self.settings.schemes().into_iter().filter(|n| files::of(&folder, n).is_some());
        let items: Vec<Item> = names.map(|n| Item { choice: choice(&n), title: n, detail: String::new(), keys: String::new(), also: String::new() }).collect();
        if items.is_empty() {
            bail!("There are no custom color schemes yet. Create one from the command palette.");
        }
        self.open_overlay(at, Open::list(Picker::new(hint, items)), None);
        Ok(())
    }
}

/// The dark half of a light theme or the light one of a dark.
fn other_half<'a>(name: &str, all: &'a [String]) -> Option<&'a String> {
    let whole = name.to_lowercase();
    match whole.strip_suffix(" light") {
        Some(bare) => all.iter().find(|n| n.to_lowercase() == bare || n.to_lowercase() == format!("{bare} dark")),
        None => theme::light_half(name, all),
    }
}

/// The format that a script names. Scripts write ours in two words as well.
fn called(name: &str) -> Option<Format> {
    let is = |label: &str| label.eq_ignore_ascii_case(name);
    Format::all().find(|f| is(f.label())).or_else(|| is("Ori Term").then_some(Format::OriTerm))
}

pub fn commands() -> Vec<Declared> {
    let formats = "Program the file comes from, needed only if not recognized. One of: ";
    let import_takes = Schema::default()
        .required("from", Kind::Path, "Full path to a color scheme file, or to a folder containing several.")
        .with_default("format", Kind::Text.optional(), Value::Null, &format!("{formats}{}", Format::all().map(Format::label).collect::<Vec<_>>().join(", ")))
        .with_default("replace", Kind::Bool, false, "Overwrite an existing color scheme with the same name but different colors.");
    vec![
        act("theme.import", "Imports color schemes made for another terminal from a file or an entire folder", "Scripting", Effect::Risks, import_takes, |_, _, _, given| {
            let text = |name: &str| given.get(name).and_then(Value::as_str);
            let from = expanded(text("from").unwrap_or_default());
            if !from.is_absolute() {
                bail!("{} is a relative path, and the app runs in a different folder. Use a full path instead.", from.display());
            }
            let format = match text("format") {
                Some(name) => Some(called(name).with_context(|| format!("File format {name:?} is not supported. Check the format name and try again."))?),
                None => None,
            };
            let replace = given["replace"] == json!(true);
            aside(move |folder| import(folder, &from, format, replace).map(|r| json!(r)), None)
        }).needs(&[Right::Files]),
        act("theme.bring", "Import color schemes from other terminals", "View", Effect::Risks, Schema::default(), |app, _, at, _| {
            let window = app.windows[at].id;
            aside(
                |folder| {
                    let report = bring(folder, &places());
                    if report.imported.is_empty() && report.there_already.is_empty() {
                        return Err(report.problems.first().cloned().unwrap_or("No color schemes were found in other terminal apps on this computer. Import a color scheme file directly instead.".into()));
                    }
                    Ok(json!(report))
                },
                Some(window),
            )
        }).needs(&[Right::Files]),
        act("theme.choose", "Choose color scheme", "View", Effect::Arranges, Schema::default(), |app, _, at, _| {
            app.choose_theme(at);
            Ok(Outcome::DONE)
        }),
        act("theme.make", "Open color scheme editor", "View", Effect::Arranges, Schema::default().with_default("from", Kind::Text.optional(), Value::Null, "Name of the color scheme to copy and edit. If left out, the editor starts from the current one. Pass an empty string for plain black and white."), |app, _, at, given| {
            app.make_theme(at, given.get("from").and_then(Value::as_str))?;
            Ok(Outcome::DONE)
        }),
        act("theme.color", "Set one color in the color scheme editor", "Scripting", Effect::Arranges, Schema::default().required("color", Kind::Text, "ID of the color to change, such as `red` or `chrome-accent`.").with_default("value", Kind::Text.optional(), Value::Null, "New color, such as `#ff8800`. If left out, the color is calculated from the other colors again, where possible."), |app, _, at, given| {
            let named = given["color"].as_str().unwrap_or_default();
            let part = maker::Part::named(named).with_context(|| format!("Color schemes have no color with ID `{named}`. Check the color ID."))?;
            let value = given.get("value").and_then(Value::as_str).map(|v| ori_theme::color::parse(v).map(|c| c.rgb).with_context(|| format!("Cannot read `{v}` as a color. Use a format like `#ff8800`."))).transpose()?;
            let making = app.making(at).context("The color scheme editor is not open. Run `theme.make` to open it.")?;
            making.give(part, value);
            app.windows[at].refresh_overlay();
            Ok(Outcome::DONE)
        }).keeps_overlay(),
        act("theme.rename", "Rename custom color scheme", "View", Effect::Risks, Schema::default().with_default("name", Kind::Text.optional(), Value::Null, "Name of the custom color scheme to rename. If left out, a list opens so you can pick one.").with_default("to", Kind::Text.optional(), Value::Null, "New name for the color scheme. If left out, a dialog asks for it."), |app, _, at, given| {
            let text = |name: &str| given.get(name).and_then(Value::as_str);
            let folder = app.settings.themes_folder();
            match (text("name"), text("to")) {
                (None, _) => app.ask_for_theme(at, "Pick a custom color scheme to rename", |n| Choice::Command("theme.rename".into(), Values::from_iter([("name".to_string(), json!(n))])))?,
                (Some(name), None) => {
                    let given = Values::from_iter([("name".to_string(), json!(name))]);
                    let item = Item { title: "Rename color scheme".into(), detail: name.into(), keys: String::new(), also: String::new(), choice: Choice::Command("theme.rename".into(), given) };
                    app.open_overlay(at, Open::list(Picker::ask("New color scheme name", name, vec![item], "to")), None);
                }
                (Some(name), Some(to)) => {
                    for (old, new) in files::rename(&folder, name, to).map_err(anyhow::Error::msg)? {
                        app.follow_name(&old, Some(&new))?;
                    }
                }
            }
            Ok(Outcome::DONE)
        }).needs(&[Right::Files]),
        act("theme.delete", "Delete custom color scheme", "View", Effect::Risks, Schema::default().with_default("name", Kind::Text.optional(), Value::Null, "Name of the custom color scheme to delete. If left out, a list opens so you can pick one.").with_default("sure", Kind::Bool, false, "Set to `true` to delete the color scheme and its file right away, which cannot be undone. Otherwise, a dialog asks first."), |app, _, at, given| {
            let Some(name) = given.get("name").and_then(Value::as_str) else {
                app.ask_for_theme(at, "Pick a custom color scheme to delete", |n| Choice::Command("theme.delete".into(), Values::from_iter([("name".to_string(), json!(n))])))?;
                return Ok(Outcome::DONE);
            };
            if given["sure"] != json!(true) {
                let given = Values::from_iter([("name".to_string(), json!(name)), ("sure".to_string(), json!(true))]);
                let item = |title: &str, choice| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice };
                let question = match files::whole(&app.settings.themes_folder(), name).as_slice() {
                    [_, light] => format!("Delete {name} and its light version {light}? This deletes both files and cannot be undone."),
                    _ => format!("Delete color scheme {name}? This deletes its file and cannot be undone."),
                };
                let answers = vec![item("Cancel", Choice::Value(Value::Null)), item("Delete", Choice::Sure("theme.delete".into(), given))];
                app.open_overlay(at, Open::list(Picker::question(question, answers)), None);
                return Ok(Outcome::DONE);
            }
            for gone in files::delete(&app.settings.themes_folder(), name).map_err(anyhow::Error::msg)? {
                app.follow_name(&gone, None)?;
            }
            Ok(Outcome::DONE)
        }).needs(&[Right::Files]),
        act("theme.list", "Returns all color schemes, whether each is light or dark, and its file", "Scripting", Effect::Reads, Schema::default(), |_, _, _, _| aside(|folder| Ok(list(folder)), None)),
        act("theme.export", "Returns a color scheme as text in the app's file format for editing or sharing", "Scripting", Effect::Reads, Schema::default().required("name", Kind::Text, "Name of the color scheme, as shown in settings."), |app, _, _, given| {
            let name = given.get("name").and_then(Value::as_str).unwrap_or_default();
            // Not a path, or it would read what a plugin may not.
            if !app.settings.schemes().iter().any(|s| s.eq_ignore_ascii_case(name)) {
                bail!("Color scheme \"{name}\" was not found. Check the name or choose another color scheme.");
            }
            let (scheme, _) = theme::find(name, Path::new(name), &app.settings.themes_folder()).map_err(anyhow::Error::msg)?;
            Ok(json!(ori_theme::export(&scheme)).into())
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("themes-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            path
        }

        fn themes(&self) -> PathBuf {
            self.0.join("themes")
        }

        fn names(&self) -> Vec<String> {
            let mut all: Vec<_> = std::fs::read_dir(self.themes()).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
            all.sort();
            all
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn kitty(background: &str) -> String {
        let colors: String = (0..16).map(|i| format!("color{i} #{i:02x}{i:02x}40\n")).collect();
        format!("background {background}\nforeground #d0d0d0\ncursor #ffffff\nselection_background #404040\n{colors}")
    }

    fn names(report: &Report) -> Vec<&str> {
        report.imported.iter().map(|b| b.name.as_str()).collect()
    }

    #[test]
    fn a_folder_comes_in_whole_and_only_once() {
        let s = Scratch::new("folder");
        s.file("in/Night One.conf", &kitty("#101010"));
        s.file("in/deep/er/Night One.conf", &kitty("#101010"));
        s.file("in/deep/Night One.conf", &kitty("#202020"));
        s.file("in/readme.md", "Themes for a terminal");
        s.file("in/.git/config.conf", &kitty("#303030"));
        s.file("in/broken.toml", "[colors.primary]\nbackground = '#101010");
        let report = import(&s.themes(), &s.0.join("in"), None, false).unwrap();
        assert_eq!((names(&report), report.others, report.problems.len()), (vec!["Night One", "Night One 2"], 1, 1), "{report:?}");
        assert_eq!(s.names(), ["Night One 2.json", "Night One.json"]);
        let again = import(&s.themes(), &s.0.join("in/Night One.conf"), None, false).unwrap();
        assert!(again.imported.is_empty() && again.there_already == ["Night One"]);
    }

    #[test]
    fn a_theme_of_the_same_name_is_replaced_only_if_asked() {
        let s = Scratch::new("replace");
        let from = s.file("Mine.conf", &kitty("#101010"));
        import(&s.themes(), &from, None, false).unwrap();
        s.file("Mine.conf", &kitty("#202020"));
        let background = || theme::find("mine", Path::new("mine"), &s.themes()).unwrap().0.background;
        let refused = import(&s.themes(), &from, None, false).unwrap();
        assert!(refused.problems[0].contains("replace=true") && background() == [16; 3]);
        assert_eq!(names(&import(&s.themes(), &from, None, true).unwrap()), ["Mine"]);
        assert_eq!((background(), s.names()), ([32; 3], vec!["Mine.json".to_string()]));
        // A file in another format is somebody's own work.
        s.file("themes/Yours.conf", &kitty("#303030"));
        let from = s.file("Yours.conf", &kitty("#404040"));
        assert!(import(&s.themes(), &from, None, true).unwrap().problems[0].contains("in your own file"));
    }

    #[test]
    fn what_other_terminals_have_is_named_after_them() {
        let s = Scratch::new("bring");
        s.file("kitty/current-theme.conf", &kitty("#101010"));
        s.file("kitty/Brutal.conf", &kitty("#202020"));
        let both = |start: &str| format!("[{start}]\nforeground=d0d0d0\nbackground={}\n", if start.ends_with("dark") { "101010" } else { "f0f0f0" }) + &(0..8).map(|i| format!("regular{i}={i:02x}{i:02x}40\nbright{i}={i:02x}{i:02x}80\n")).collect::<String>();
        s.file("foot/colors", &(both("colors-dark") + &both("colors-light")));
        let report = bring(&s.themes(), &[("kitty", s.0.join("kitty")), ("Foot", s.0.join("foot")), ("Rio", s.0.join("none"))]);
        assert_eq!(names(&report), ["Brutal 2", "kitty", "Foot Dark", "Foot Light"], "{report:?}");
        let listed = list(&s.themes());
        let listed = listed.as_array().unwrap();
        assert_eq!((listed[0]["name"].as_str(), listed.len()), (Some("Brutal"), 6 + theme::shipped_names().len()));
        assert!(listed.iter().any(|t| t["name"] == "Foot Light" && t["shade"] == "light"));
        // The list to choose from says the same of each, in our format or in another's.
        s.file("themes/paper.conf", &kitty("#ffffff"));
        for file in in_folder(&s.themes()) {
            assert_eq!(theme::shade_of(&file), Some(theme::read(&file, None).unwrap()[0].shade), "{}", file.display());
        }
        assert_eq!(theme::shade_of(&s.themes().join("Foot Light.json")), Some(Shade::Light));
    }

    #[test]
    fn a_theme_of_the_person_stands_before_one_that_comes_along_and_for_it() {
        let s = Scratch::new("before");
        let shipped = |name: &str| theme::find(name, Path::new(name), &s.themes()).unwrap();
        let (before, all) = (shipped("dracula"), theme::shipped_names().len());
        assert_eq!((before.0.background, before.1), ([0x28, 0x2a, 0x36], None));
        // What another terminal has by that name comes in by it, and is found from then on.
        import(&s.themes(), &s.file("Dracula.conf", &kitty("#101010")), None, false).unwrap();
        assert_eq!((shipped("dracula").0.background, s.names()), ([16; 3], vec!["Dracula.json".to_string()]));
        let listed = list(&s.themes());
        let names: Vec<&str> = listed.as_array().unwrap().iter().filter_map(|t| t["name"].as_str()).collect();
        assert_eq!((&names[..3], names.len()), (&["Brutal", "Brutal Light", "Dracula"][..], 2 + all));
        // Without the file the other is there again, and that one cannot be deleted.
        assert_eq!(files::delete(&s.themes(), "Dracula").unwrap(), ["Dracula"]);
        assert_eq!(shipped("Dracula").0, before.0);
        assert!(files::delete(&s.themes(), "Dracula").unwrap_err().contains("No custom color scheme"));
        // One that is changed is saved by a name of its own, or by the same.
        assert_eq!(files::free(&s.themes(), "Dracula copy"), "Dracula copy");
        files::save(&s.themes(), "Dracula", &[&Scheme { background: [9; 3], ..before.0 }], &[]).unwrap();
        assert_eq!(shipped("Dracula").0.background, [9; 3]);
    }

    #[test]
    fn a_script_may_write_our_format_in_one_word_or_two() {
        assert_eq!(Format::OriTerm.label(), env!("ORI_NAME"));
        assert_eq!(["Oriterm", "oriterm", "Ori Term", "ori term", "Kitty", "ori"].map(called), [Some(Format::OriTerm), Some(Format::OriTerm), Some(Format::OriTerm), Some(Format::OriTerm), Some(Format::Kitty), None]);
    }

    #[test]
    fn names_are_files_on_every_system() {
        for (name, file) in [("a/b\\c:d", "a-b-c-d"), ("..", ""), (" .x. ", "x"), ("Con", "Con theme"), ("com1.x", "com1.x theme"), ("Comic", "Comic"), ("日本", "日本")] {
            assert_eq!(file_name(name), file);
        }
        assert!(file_name(&"日".repeat(100)).len() <= 200);
    }
}
