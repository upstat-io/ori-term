//! The file the settings are kept in, what is wrong with it, and what follows from it.

pub use crate::system::home;
use super::draft::{Saved, is_written};
use super::now::{Bold, Columns, Half, MOST_RANGES, Now, Profile, characters, feature, resolve, value};
use crate::bindings::{self, Binding};
use crate::commands::Handler;
use crate::features;
use crate::highlights::{self, Rule};
use crate::manifest;
use crate::modes::{self, Mode};
use crate::pane::Rules;
use crate::theme::{self, Theme};
use ori_config::{Change, Gathered, Problem, Settings, Watch};
use ori_core::{Registry, Values};
use ori_theme::Shade;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How often commands came or went, the person's keys, whether ours count, and those of ours
/// that do not.
type AboutKeys = (u64, Values, bool, Vec<String>);

/// What was made of settings, with those that it was made of. Reading the file again is mostly
/// about something else, and making the keys and modes anew was most of what that cost.
struct Kept<From, Made>(Option<(From, Made)>);

impl<From: PartialEq, Made> Kept<From, Made> {
    fn of(&mut self, from: From, make: impl FnOnce(&From) -> Made) -> &Made {
        if self.0.as_ref().is_none_or(|kept| kept.0 != from) {
            let made = make(&from);
            self.0 = Some((from, made));
        }
        &self.0.as_ref().expect("it is there by now").1
    }
}

/// Which setting gives a scheme, of which profile if that has one of its own, and the
/// scheme's name.
type Chosen = (&'static str, Option<String>, String);

pub struct Store {
    pub path: PathBuf,
    /// The file as it was read last, which may be broken.
    pub(super) text: String,
    pub(super) file: Settings,
    pub now: Now,
    pub bindings: Vec<Binding>,
    pub modes: BTreeMap<String, Mode>,
    pub highlights: Arc<[Rule]>,
    /// What was wrong with the keys, by the commands there are and the settings about keys.
    keys: Kept<AboutKeys, Vec<(String, String)>>,
    /// The same of the modes.
    moded: Kept<(u64, Values), modes::Problems>,
    themes: BTreeMap<String, Arc<Theme>>,
    /// What each profile has of them, and what counts without one.
    chosen: BTreeMap<Option<String>, Chosen>,
    /// Files that themes came from.
    sources: Vec<PathBuf>,
    /// The files that it takes in.
    included: Vec<PathBuf>,
    /// It could be read once.
    known: bool,
    pub(super) problems: Vec<Problem>,
    /// What was changed by hand and is never in the file.
    said: BTreeMap<String, Value>,
    /// Changes that wait to be saved, and do not count before.
    pub(super) draft: Vec<Change>,
    /// What the last save did, for as long as the app runs.
    pub(super) saved: Option<Saved>,
    /// The value that is selected in a list which has each count while it is.
    pub tried: Option<Change>,
    /// Whether the desktop is set to light.
    pub light: bool,
    /// Its fonts, and by `Font` whether the person chose another.
    pub fonts: crate::fonts::own::Own,
    pub chosen_fonts: [bool; 2],
    /// Those named for ranges of characters that were needed and are not there.
    missing_fonts: Vec<String>,
    /// A theme that was not saved when something else took its place.
    pub unfinished: Option<Box<crate::themes::live::Making>>,
    watch: Option<Watch>,
    /// The files of plugins, which are watched too.
    pub code: Vec<PathBuf>,
    /// Plugins that may have a table in the file while they are not running.
    pub absent: Vec<String>,
    /// The plugins were looked at once.
    pub settled: bool,
}

/// A path with `~` for the person's own directory.
pub fn expanded(path: &str) -> PathBuf {
    match path.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with(['/', '\\'])) {
        Some(rest) => home().map_or_else(|| path.into(), |home| home.join(rest.trim_start_matches(['/', '\\']))),
        None => path.into(),
    }
}

/// A name for what an app has that goes by this file. One with settings of its own has its own.
pub fn beside(settings: &Path, name: &str) -> String {
    if settings == usual_path() {
        return name.into();
    }
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    std::path::absolute(settings).unwrap_or_else(|_| settings.into()).hash(&mut hasher);
    format!("{name}-{:016x}", hasher.finish())
}

/// Where the settings are unless the person says otherwise. On a Mac too they are
/// where people keep those of other programs for the terminal.
pub fn usual_path() -> PathBuf {
    let set = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let base = if cfg!(windows) { set("APPDATA") } else { set("XDG_CONFIG_HOME") };
    settings_in(base.or_else(|| home().map(|h| h.join(".config"))))
}

/// Never in the folder that the app was started in: the file says which programs to run, and
/// that folder may be anybody's.
fn settings_in(base: Option<PathBuf>) -> PathBuf {
    base.unwrap_or_else(|| std::path::MAIN_SEPARATOR_STR.into()).join("ori-term").join("settings.toml")
}

impl Store {
    pub fn open(path: PathBuf, registry: &Registry<Handler>) -> Self {
        let mut store = Self::unread(path, registry);
        store.load(registry);
        store
    }

    fn unread(path: PathBuf, registry: &Registry<Handler>) -> Self {
        let file = Settings::default();
        let now = resolve(registry, &file);
        Self { path, text: String::new(), file, now, bindings: Vec::new(), modes: BTreeMap::new(), highlights: Arc::default(), keys: Kept(None), moded: Kept(None), themes: BTreeMap::new(), chosen: BTreeMap::new(), sources: Vec::new(), included: Vec::new(), known: false, problems: Vec::new(), said: BTreeMap::new(), draft: Vec::new(), saved: None, tried: None, light: false, fonts: Default::default(), chosen_fonts: [false; 2], missing_fonts: Vec::new(), unfinished: None, watch: None, code: Vec::new(), absent: Vec::new(), settled: false }
    }

    /// What would count if all that waits were saved, for the settings screen alone. The fonts
    /// are left out, as it draws with those that are in use.
    pub fn drafted(&self, registry: &Registry<Handler>) -> Result<Self, Problem> {
        let (written, by_hand): (Vec<Change>, Vec<Change>) = self.draft.iter().cloned().partition(|c| is_written(registry, c));
        let text = ori_config::change(&self.text, &written)?;
        let Gathered { settings, problems, files, .. } = ori_config::gather(&self.path, &text, registry, &self.absent, home().as_deref())?;
        let mut said = self.said.clone();
        for change in by_hand {
            match change.value {
                Some(value) => drop(said.insert(change.id, value)),
                None => drop(said.remove(&change.id)),
            }
        }
        let mut drafted = Self { text, file: settings, problems, included: files, known: true, said, themes: self.themes.clone(), missing_fonts: self.missing_fonts.clone(), light: self.light, absent: self.absent.clone(), settled: self.settled, ..Self::unread(self.path.clone(), registry) };
        drafted.settle(registry);
        Ok(drafted)
    }

    /// The text that counts: that of the file, and what is being tried.
    fn counting(&self, text: &str) -> Result<String, Problem> {
        if self.tried.is_none() { Ok(text.into()) } else { ori_config::change(text, self.tried.as_slice()) }
    }

    /// Reads the file. One that is broken changes nothing but what is told of it.
    pub fn load(&mut self, registry: &Registry<Handler>) {
        self.absent = manifest::installed(&self.plugins()).into_iter().map(|p| p.0).chain(features::NAMES.map(String::from)).collect();
        let read = ori_config::load(&self.path).and_then(|text| {
            let text = text.unwrap_or_default();
            let gathered = ori_config::gather(&self.path, &self.counting(&text)?, registry, &self.absent, home().as_deref())?;
            self.text = text;
            Ok(gathered)
        });
        match read {
            Ok(Gathered { settings, problems, files, whole }) => {
                self.included = files;
                // One of the others that is half written now is as it was before.
                if whole || !self.known {
                    (self.file, self.known) = (settings, true);
                    self.problems = problems;
                    self.settle(registry);
                } else {
                    self.settle(registry);
                    self.problems = problems;
                }
            }
            Err(problem) => {
                // The desktop may have turned light, and at the first reading nothing is there yet.
                self.settle(registry);
                self.problems = vec![problem];
            }
        }
        self.dress(registry);
        self.follow();
    }

    /// Changes what only a hand may change. What is taken back is the default again once
    /// the settings are loaded.
    pub fn say(&mut self, id: &str, value: Option<Value>) {
        match value {
            Some(value) => {
                self.file.lay(id, value.clone());
                self.said.insert(id.into(), value);
            }
            None => drop(self.said.remove(id)),
        }
    }

    pub fn said(&self, id: &str) -> &Value {
        self.said.get(id).unwrap_or(&Value::Null)
    }

    /// Gives the text the fonts that the file and the system name.
    fn dress(&mut self, registry: &Registry<Handler>) {
        self.chosen_fonts = ["text.family", "window.interface_font"].map(|id| !value::<Vec<String>>(registry, &self.file, id, None).is_empty());
        let styles = &self.now.text.font;
        if self.chosen_fonts != [false; 2] || !styles.bold.families.is_empty() || !styles.slanted.families.is_empty() {
            self.fonts.named.begin(self.state().join("chosen-fonts"), crate::system::font_rules);
        }
        self.fonts.named.dress(&mut self.now.text);
        self.fonts.dress(&mut self.now.text, self.chosen_fonts);
    }

    /// Works out everything that follows from the file, but for the fonts.
    fn settle(&mut self, registry: &Registry<Handler>) {
        for (id, value) in &self.said {
            self.file.lay(id, value.clone());
        }
        self.now = resolve(registry, &self.file);
        let mut wrong: Vec<(Vec<String>, String)> = Vec::new();
        let path = |parts: &[&str]| parts.iter().map(|p| p.to_string()).collect::<Vec<_>>();
        if let Some(name) = self.now.profile.take_if(|name| !self.file.profiles().any(|p| p == name)) {
            wrong.push((path(&["app", "profile"]), format!("Profile `{name}` does not exist. Choose an existing profile or create it first.")));
        }
        if self.now.place.is_none() {
            let place: String = value(registry, &self.file, "window.place", None);
            wrong.push((path(&["window", "place"]), format!("Window position `{place}` is not recognized. Use `center`, two whole numbers with a comma (`100,50`), or leave it empty.")));
        }
        let features: BTreeMap<String, u32> = value(registry, &self.file, "text.features", None);
        for name in features.keys().filter(|name| feature(name).is_none()) {
            wrong.push((path(&["text", "features", name]), format!("Font feature `{name}` has the wrong format. Use exactly four characters, with letters and digits only.")));
        }
        let ranges: BTreeMap<String, String> = value(registry, &self.file, "text.ranges", None);
        let mut parts = 0;
        for (range, family) in &ranges {
            let family = family.trim();
            match characters(range) {
                None => wrong.push((path(&["text", "ranges", range]), format!("Could not read `{range}` in the per-character fonts table. Use a hexadecimal code point like `U+E0A0`, a range like `U+E0A0-U+E0D4` with the lower code point first, or a single character."))),
                Some(_) if self.missing_fonts.iter().any(|f| f == family) => {
                    wrong.push((path(&["text", "ranges", range]), format!("Font `{family}` is not installed on this computer, so the characters assigned to it are drawn as usual. Install it or choose another font.")));
                }
                Some(own) => parts += own.len(),
            }
        }
        if parts > MOST_RANGES {
            let most = MOST_RANGES;
            wrong.push((path(&["text", "ranges"]), format!("The per-character fonts table has more than {most} parts, so the rest are ignored. Combine neighboring parts into one range.")));
        }
        let own: Values = value(registry, &self.file, "input.keys", None);
        let (ours, unbound): (bool, Vec<String>) = (value(registry, &self.file, "input.default_keys", None), value(registry, &self.file, "input.unbound", None));
        for id in unbound.iter().filter(|id| registry.command(id).is_err()) {
            wrong.push((path(&["input", "unbound"]), format!("No action has the ID `{id}`. Check the action ID.")));
        }
        let bad = self.keys.of((registry.commands_changed(), own, ours, unbound), |(_, own, ours, unbound)| {
            let (bindings, bad) = bindings::all(registry, own, *ours, unbound);
            self.bindings = bindings;
            bad
        });
        wrong.extend(bad.iter().map(|(keys, what)| (path(&["input", "keys", keys]), what.clone())));
        let bad = self.moded.of((registry.commands_changed(), value(registry, &self.file, "input.modes", None)), |(_, given)| {
            let (modes, bad) = modes::read_all(registry, given);
            self.modes = modes;
            bad
        });
        wrong.extend(bad.iter().map(|(at, what)| (path(&["input", "modes"]).into_iter().chain(at.iter().cloned()).collect(), what.clone())));

        let (highlights, bad) = highlights::read(&value(registry, &self.file, "text.highlights", None));
        self.highlights = highlights;
        wrong.extend(bad.into_iter().map(|(name, what)| (path(&["text", "highlights", &name]), what)));

        let before = std::mem::take(&mut self.themes);
        self.sources.clear();
        let profiles = std::iter::once(None).chain(self.file.profiles().map(Some));
        self.chosen = profiles.map(|p| (p.map(String::from), self.choose(registry, p))).collect();
        for (id, own, name) in self.chosen.values().cloned() {
            if self.themes.contains_key(&name) {
                continue;
            }
            // One of ours is always the same, and no file can take its name.
            if let Some(same) = before.get(&name).filter(|_| theme::is_built_in(&name)) {
                self.themes.insert(name, same.clone());
                continue;
            }
            let found = theme::find(&name, &expanded(&name), &self.themes_folder()).map(|(scheme, source)| {
                self.sources.extend(source);
                Arc::new(Theme::from(&scheme))
            });
            let theme = found.unwrap_or_else(|why| {
                let place = own.iter().flat_map(|p| ["profiles", p]).chain(id.split('.')).map(String::from).collect();
                wrong.push((place, why));
                // One that was fine a moment ago is half written now.
                before.get(&name).cloned().unwrap_or_else(|| Arc::new(Theme::built_in()))
            });
            self.themes.insert(name, theme);
        }
        for (path, what) in wrong {
            let path: Vec<&str> = path.iter().map(String::as_str).collect();
            self.problems.push(ori_config::problem_among(&self.text, &self.included, &path, what));
        }
        self.problems.sort_by_cached_key(|p| (p.file.clone(), p.line, p.column));
    }

    /// Settles again after commands or settings came or went with a plugin.
    pub fn refresh(&mut self, registry: &Registry<Handler>) {
        let gathered = self.counting(&self.text).and_then(|text| ori_config::gather(&self.path, &text, registry, &self.absent, home().as_deref()));
        if let Ok(Gathered { settings, problems, whole: true, .. }) = gathered {
            (self.file, self.problems) = (settings, problems);
            self.settle(registry);
            self.dress(registry);
        }
    }

    /// Calls back when the file or a theme from a file changes. The thread for it
    /// sleeps until then.
    pub fn watch(&mut self, changed: impl Fn() + Send + 'static) {
        match Watch::new(changed) {
            Ok(watch) => self.watch = Some(watch),
            Err(error) => eprintln!("ori-term: Changes to the settings file will not be detected: {error}. Reload settings manually after editing."),
        }
        self.follow();
    }

    /// Takes over which fonts for ranges of characters turned out not to be there. Says whether
    /// that is news, which is told once the settings are settled again.
    pub fn misses_fonts(&mut self, names: Vec<String>) -> bool {
        let news = self.missing_fonts != names;
        self.missing_fonts = names;
        news
    }

    /// The folder that plugins are put in.
    pub fn plugins(&self) -> PathBuf {
        self.path.with_file_name("plugins")
    }

    /// Where a plugin keeps things.
    pub fn storage(&self, plugin: &str) -> PathBuf {
        self.state().join("plugins").join(plugin).with_extension("json")
    }

    /// Where the app keeps things. That is no part of what the person writes, and so not
    /// beside it, unless they chose another file for this start.
    pub fn state(&self) -> PathBuf {
        let set = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        let base = if cfg!(windows) { set("LOCALAPPDATA") } else { set("XDG_STATE_HOME") };
        let usual = base.or_else(|| home().map(|h| h.join(".local/state"))).filter(|_| self.path == usual_path()).map(|b| b.join("ori-term"));
        usual.unwrap_or_else(|| self.path.with_file_name("state"))
    }

    /// Whether the file has a table of this name.
    pub fn mentions(&self, name: &str) -> bool {
        self.text.contains(name)
    }

    pub fn follow(&mut self) {
        let files = std::iter::once(&self.path).chain(&self.included).chain(&self.sources).chain(&self.code).map(PathBuf::as_path);
        if let Some(watch) = &mut self.watch
            && let Err(error) = watch.follow(files)
        {
            eprintln!("ori-term: Changes to the settings file will not be detected: {error}. Reload settings manually after editing.");
        }
    }

    pub fn profile(&self, registry: &Registry<Handler>, name: Option<&str>) -> Profile {
        let file = &self.file;
        let directory: Option<String> = value(registry, file, "shell.directory", name);
        Profile {
            scrollback: value(registry, file, "scrollback.lines", name),
            command: value(registry, file, "shell.command", name),
            directory: directory.map(|d| expanded(&d)),
            environment: value(registry, file, "shell.environment", name),
            marks: value(registry, file, "shell.marks", name),
            host: value::<Option<String>>(registry, file, "shell.host", name).filter(|h| !h.is_empty()),
        }
    }

    /// What the terminal of a pane of this profile goes by.
    pub fn rules(&self, registry: &Registry<Handler>, profile: Option<&str>) -> Rules {
        Rules {
            scrollback: value(registry, &self.file, "scrollback.lines", profile),
            ambiguous_wide: value::<Columns>(registry, &self.file, "text.ambiguous_width", None) == Columns::Two,
            key_texts: value(registry, &self.file, "input.key_overrides", None),
            status_lines: value(registry, &self.file, "panes.status_line", None),
            sums: value(registry, &self.file, "panes.checksums", None),
            pictures: value::<usize>(registry, &self.file, "panes.picture_memory", None) << 20,
            bold_is_bright: value::<Bold>(registry, &self.file, "colors.bold", None) == Bold::Bright,
            bold_text: value::<Option<String>>(registry, &self.file, "colors.bold_text", None).and_then(|c| ori_theme::color::parse(&c)).map(|c| c.rgb),
        }
    }

    /// The text that the file itself gives a setting there.
    pub fn text_set(&self, registry: &Registry<Handler>, id: &str, profile: Option<&str>) -> Option<String> {
        self.file.is_set(id, profile).then(|| value::<Option<String>>(registry, &self.file, id, profile)).flatten()
    }

    /// The folder that themes are put in.
    pub fn themes_folder(&self) -> PathBuf {
        self.path.with_file_name("themes")
    }

    /// The fonts asked for, in order.
    pub fn families(&self, registry: &Registry<Handler>) -> Vec<String> {
        value(registry, &self.file, "text.family", None)
    }

    /// Shells that the person wants in no list.
    pub fn hidden_shells(&self, registry: &Registry<Handler>) -> Vec<String> {
        value(registry, &self.file, "shell.hidden", None)
    }

    /// The names of our own themes and of the person's.
    fn own_schemes(&self) -> Vec<String> {
        let files = std::fs::read_dir(self.themes_folder()).into_iter().flatten().flatten();
        let mut names: Vec<_> = files.filter_map(|e| Some(e.path().file_stem()?.to_str()?.to_string())).filter(|n| !n.starts_with('.')).collect();
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        theme::built_in_names().map(String::from).chain(names).collect()
    }

    /// The names of the themes there are: ours, the person's, and the others that come with the
    /// app, which are many. The shade is told of those alone, as it takes no look into a file.
    pub fn schemes_with_shades(&self) -> Vec<(String, Option<Shade>)> {
        let own = self.own_schemes();
        let taken: HashSet<String> = own.iter().map(|n| n.to_lowercase()).collect();
        let shipped = theme::shipped_names().into_iter().filter(|(name, _)| !taken.contains(&name.to_lowercase()));
        let shipped: Vec<_> = shipped.map(|(name, shade)| (name, Some(shade))).collect();
        own.into_iter().map(|name| (name, None)).chain(shipped).collect()
    }

    pub fn schemes(&self) -> Vec<String> {
        self.schemes_with_shades().into_iter().map(|s| s.0).collect()
    }

    /// The themes among which the other half of one is. For one of the person's that is what the
    /// person has, or it would change by itself with what comes with the app.
    pub fn schemes_beside(&self, name: &str) -> Vec<String> {
        let own = self.own_schemes();
        if own.iter().any(|n| n.eq_ignore_ascii_case(name)) { own } else { self.schemes() }
    }

    pub fn profiles(&self) -> impl Iterator<Item = &str> {
        self.file.profiles()
    }

    /// The theme of a profile, or of the app without one.
    pub fn theme(&self, profile: Option<&str>) -> &Arc<Theme> {
        &self.themes[&self.scheme_of(profile).2]
    }

    /// Where a profile has its scheme from, and its name. One that is not in the file has
    /// what counts without any.
    pub fn scheme_of(&self, profile: Option<&str>) -> Chosen {
        self.chosen.get(&profile.map(String::from)).unwrap_or_else(|| &self.chosen[&None]).clone()
    }

    /// Looks into the folder of themes for a light half, so it is done once a reading.
    fn choose(&self, registry: &Registry<Handler>, profile: Option<&str>) -> Chosen {
        const EVER: &str = "colors.scheme";
        const LIGHT: &str = "colors.light_scheme";
        let set = |id: &str| profile.is_some_and(|p| self.file.is_set(id, Some(p)));
        let own = profile.filter(|_| set(EVER)).map(String::from);
        let usual: String = value(registry, &self.file, EVER, own.as_deref());
        if !self.is_light(registry) {
            return (EVER, own, usual);
        }
        // A profile with a scheme of its own keeps it from the light one of all.
        let from = if set(LIGHT) || set(EVER) { profile } else { None };
        let light: Option<String> = if from.is_some() && !set(LIGHT) { None } else { value(registry, &self.file, LIGHT, from) };
        let name = light.unwrap_or_else(|| theme::light_half(&usual, &self.schemes_beside(&usual)).cloned().unwrap_or(usual));
        (LIGHT, from.map(String::from), name)
    }

    fn is_light(&self, registry: &Registry<Handler>) -> bool {
        match value(registry, &self.file, "colors.mode", None) {
            Half::System => self.light,
            Half::Dark => false,
            Half::Light => true,
        }
    }

    /// The first thing wrong with the file, for the status bar.
    pub fn problem(&self) -> Option<String> {
        self.first_problem(Problem::clone)
    }

    /// The same for whoever may not know all settings: where it is, and not what, as that may
    /// repeat what the person wrote there.
    pub fn problem_place(&self) -> Option<String> {
        self.first_problem(|p| Problem { what: "Settings file error; details are hidden because the value could be a password. Programs with full access can see them.".into(), ..p.clone() })
    }

    fn first_problem(&self, told: impl Fn(&Problem) -> Problem) -> Option<String> {
        // Before the plugins were looked at, what is of one of them looks wrong.
        let first = told(self.problems.first().filter(|_| self.settled)?);
        let more = if self.problems.len() > 1 { format!(" (and {} more)", self.problems.len() - 1) } else { String::new() };
        if first.file.is_some() {
            return Some(format!("{first}{more}"));
        }
        Some(format!("{}, {first}{more}", self.path.file_name().unwrap_or_default().to_string_lossy()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_render::ori_font::Range;
    use ori_render::text::TextOptions;
    use std::path::Path;
    use crate::commands::registry;
    use crate::window::Spot;
    use ori_core::Kind;
    use serde_json::json;

    /// A settings file of its own that goes with the test.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("settings-{name}-{}", std::process::id()));
            std::fs::create_dir_all(path.join("themes")).unwrap();
            Self(path)
        }

        fn store(&self, text: &str) -> Store {
            let path = self.0.join("settings.toml");
            std::fs::write(&path, text).unwrap();
            Store { settled: true, ..Store::open(path, &registry()) }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_folder_of_the_start_never_gives_the_settings() {
        assert!(usual_path().is_absolute());
        assert!(settings_in(None).has_root());
        assert_eq!(settings_in(Some("base".into())), Path::new("base").join("ori-term").join("settings.toml"));
    }

    #[test]
    fn without_a_file_all_is_as_it_was_made() {
        let (registry, scratch) = (registry(), Scratch::new("none"));
        let store = Store::open(scratch.0.join("gone.toml"), &registry);
        assert_eq!((store.now.text.clone(), store.now.text_size, store.now.opening), (TextOptions::default(), 15.0, (100, 34)));
        assert_eq!((store.problem(), store.bindings.len()), (None, bindings::defaults().len()));
        // Everything a pane goes by can be read as what it is used as.
        assert_eq!(store.profile(&registry, None), Profile { scrollback: 10_000, command: vec![], directory: None, environment: BTreeMap::new(), marks: true, host: None });
        // And the file that people start from says the same.
        let printed = scratch.store(&ori_config::print(&registry));
        assert_eq!((&printed.now, &printed.bindings, printed.problem()), (&store.now, &store.bindings, None));
    }

    #[test]
    fn where_a_mistake_is_can_be_told_without_what_was_written_there() {
        let scratch = Scratch::new("untold");
        for text in ["text.size = 15\ninput.keys = 'no-secret'\n", "text.size = 15\nshell.environment = { A = ['no-secret'] }\n", "text.size = 15\ninput.keys.f5 = { run = 'edit.paste', text = ['no-secret'] }\n"] {
            let store = scratch.store(text);
            let place = store.problem_place().unwrap();
            assert!(place.starts_with("settings.toml, line 2, ") && !place.contains("no-secret"), "{place}");
        }
        assert_eq!(scratch.store("text.size = 15\n").problem_place(), None);
    }

    #[test]
    fn a_file_that_is_taken_in_counts_and_what_is_wrong_there_is_told() {
        let (registry, scratch) = (registry(), Scratch::new("include"));
        let other = scratch.0.join("other.toml");
        std::fs::write(&other, "window.rows = 20\nwindow.columns = 90\n").unwrap();
        let mut store = scratch.store("include = 'other.toml'\nwindow.columns = 80\n");
        assert_eq!((store.now.opening, store.problem()), ((80, 20), None));
        assert_eq!(store.included, std::slice::from_ref(&other));
        // The same place, which Windows has two ways to write.
        let named = store.included[0].display().to_string();
        // What was fine a moment ago stays while the file is written.
        std::fs::write(&other, "window.rows = 21\nwindow.").unwrap();
        store.load(&registry);
        assert_eq!(store.now.opening, (80, 20));
        assert!(store.problem().is_some_and(|p| p.starts_with(&named)), "{:?}", store.problem());
        std::fs::write(&other, "window.rows = 22\nwindow.place = 'nowhere'\n").unwrap();
        store.load(&registry);
        assert_eq!(store.now.opening, (80, 22));
        assert_eq!(store.problems.iter().map(|p| (p.file.as_deref(), p.line)).collect::<Vec<_>>(), [(Some(other.as_path()), 2)]);
        // What the person sets goes into their own file and counts more.
        store.tried = Some(Change { id: "window.rows".into(), profile: None, value: Some(json!(30)) });
        store.load(&registry);
        assert_eq!(store.now.opening, (80, 30));
        store.tried = None;
        store.load(&registry);
        assert_eq!(store.now.opening, (80, 22));
    }

    #[test]
    fn an_earlier_word_counts_from_wherever_it_comes_and_the_present_one_is_written() {
        let (registry, scratch) = (registry(), Scratch::new("earlier"));
        let setting = registry.setting("window.picture_fit").unwrap();
        std::fs::write(scratch.0.join("other.toml"), "window.picture_fit = 'centre'\n").unwrap();
        for text in ["window.picture_fit = 'centre'\n", "include = 'other.toml'\n"] {
            let store = scratch.store(text);
            assert_eq!((store.file.get(setting, None), store.problem()), (&json!("center"), None), "{text}");
        }
        let mut store = scratch.store("window.picture_fit = 'tile'\n");
        store.propose(&registry, Change { id: setting.id.clone(), profile: None, value: Some(json!("centre")) }).unwrap();
        assert_eq!(store.text_to_save(&registry).unwrap(), "window.picture_fit = \"center\"\n");
        // Each leads to a word that there is, and hides none.
        for setting in registry.settings_as_declared() {
            for (word, now) in setting.options.iter().filter_map(|o| Some((o.earlier.as_ref()?, &o.word))) {
                assert!(setting.kind.check(&mut json!(word)).is_err() && setting.kind.check(&mut json!(now)).is_ok(), "{}: {word}", setting.id);
            }
        }
    }

    /// Goes through all that is declared, so that no setting can come that counts by itself.
    #[test]
    fn no_setting_counts_before_it_is_saved_and_none_after_it_is_cancelled() {
        let (registry, scratch) = (registry(), Scratch::new("draft"));
        let text = "# mine\ntext.size = 20 # large\n[profiles.work.colors]\nscheme = \"Brutal Light\"\n";
        let mut store = scratch.store(text);
        let all = |store: &Store| {
            let values: Vec<Value> = registry.settings().flat_map(|(_, s)| [None, Some("work")].map(|p| store.file.get(s, p).clone())).collect();
            let panes = [None, Some("work")].map(|p| (format!("{:?}", store.profile(&registry, p)), format!("{:?}", store.rules(&registry, p))));
            (values, panes, store.said.clone(), store.text.clone(), store.highlights.len())
        };
        let (start, before) = (whole(&store), all(&store));
        let unmoved = |store: &Store, id: &str| {
            assert!(whole(store) == start && all(store) == before, "{id} counts already");
            assert_eq!(std::fs::read_to_string(&store.path).unwrap(), text, "{id} is in the file already");
        };
        for setting in registry.settings_as_declared() {
            let profiles: &[Option<&str>] = if setting.scope == ori_core::SettingScope::Profile { &[None, Some("work")] } else { &[None] };
            for (value, profile) in others(setting).iter().flat_map(|v| profiles.iter().map(move |p| (v, p))) {
                let change = Change { id: setting.id.clone(), profile: profile.map(String::from), value: Some(value.clone()) };
                if store.propose(&registry, change).is_err() {
                    unmoved(&store, &setting.id);
                    continue;
                }
                if store.draft.is_empty() {
                    continue;
                }
                let shown = store.drafted(&registry).unwrap();
                assert!(shown.file.is_set(&setting.id, *profile) || shown.problem_beside(&store).is_some(), "{} is not shown as changed", setting.id);
                // What a file that is read again has, and a plugin that comes or goes.
                store.load(&registry);
                store.refresh(&registry);
                unmoved(&store, &setting.id);
                match store.text_to_save(&registry) {
                    Ok(changed) => assert_eq!(changed == text, setting.scope == ori_core::SettingScope::Hand, "{}", setting.id),
                    Err(_) => assert!(shown.problem_beside(&store).is_some(), "{} cannot be saved", setting.id),
                }
                unmoved(&store, &setting.id);
                store.draft.clear();
                store.load(&registry);
                unmoved(&store, &setting.id);
            }
        }
    }

    #[test]
    fn a_change_back_to_what_counts_leaves_nothing_to_save() {
        let (registry, scratch) = (registry(), Scratch::new("back"));
        let mut store = scratch.store("text.size = 20\n[profiles.work]\n");
        let mut left = |id: &str, profile: Option<&str>, value: Option<Value>| {
            store.propose(&registry, Change { id: id.into(), profile: profile.map(String::from), value }).unwrap();
            store.draft.len()
        };
        assert_eq!((left("text.size", None, Some(json!(21))), left("text.size", None, Some(json!(20)))), (1, 0));
        assert_eq!((left("text.size", None, None), left("text.size", None, Some(json!(20.0)))), (1, 0));
        assert_eq!((left("text.ligatures", None, Some(json!(false))), left("text.ligatures", None, Some(json!(true)))), (1, 0));
        assert_eq!(left("text.ligatures", None, None), 0);
        // A profile that says the same as all others holds on to it.
        assert_eq!((left("scrollback.lines", Some("work"), Some(json!(10_000))), left("scrollback.lines", Some("work"), None)), (1, 0));
    }

    #[test]
    fn what_cannot_be_saved_whole_is_not_saved_at_all() {
        let (registry, scratch) = (registry(), Scratch::new("refused"));
        let mut store = scratch.store("text.size = 20\n");
        let change = |id: &str, value| Change { id: id.into(), profile: None, value: Some(value) };
        assert!(store.propose(&registry, change("text.size", json!(9000))).is_err() && store.draft.is_empty());
        store.propose(&registry, change("text.size", json!(21))).unwrap();
        assert_eq!(store.text_to_save(&registry).unwrap(), "text.size = 21\n");
        store.propose(&registry, change("colors.scheme", json!("gone"))).unwrap();
        assert!(store.text_to_save(&registry).unwrap_err().to_string().contains("gone"));
        store.withdraw("colors.scheme", None);
        // Somebody else was at the file: that comes first, and then all can be saved.
        std::fs::write(&store.path, "text.size = 20\nwindow.rows = 30\n").unwrap();
        assert!(store.text_to_save(&registry).is_err());
        store.load(&registry);
        assert_eq!(store.text_to_save(&registry).unwrap(), "text.size = 21\nwindow.rows = 30\n");
        std::fs::write(&store.path, "text.size = \n").unwrap();
        store.load(&registry);
        assert!(store.text_to_save(&registry).is_err() && store.draft.len() == 1);
    }

    #[test]
    fn a_place_that_is_none_is_told_and_leaves_it_to_the_desktop() {
        let (registry, scratch) = (registry(), Scratch::new("place"));
        for (text, place) in [("", Some(Spot::Any)), ("center", Some(Spot::Center)), ("100, -50", Some(Spot::At(100, -50))), ("100", None), ("1.5,2", None), ("99999999999,0", None), ("left", None)] {
            let mut store = scratch.store(&format!("[window]\nrows = 30\nplace = \"{text}\"\n"));
            store.load(&registry);
            assert_eq!(store.now.place, place, "{text}");
            assert_eq!(store.problems.iter().map(|p| p.line).collect::<Vec<_>>(), if place.is_none() { vec![3] } else { vec![] }, "{text}");
        }
    }

    /// What follows from the file, to be compared. Only the highlights are left out, which
    /// cannot be and are read anew each time.
    fn whole(store: &Store) -> impl PartialEq + std::fmt::Debug + use<> {
        let themes: BTreeMap<String, Theme> = store.themes.iter().map(|(name, theme)| (name.clone(), Theme::clone(theme))).collect();
        let modes = format!("{:?}", store.modes);
        (store.now.clone(), store.bindings.clone(), modes, themes, store.chosen.clone(), store.sources.clone(), store.chosen_fonts, store.problem())
    }

    fn written(value: &Value) -> String {
        match value {
            Value::Object(all) => format!("{{ {} }}", all.iter().map(|(key, value)| format!("{key:?} = {}", written(value))).collect::<Vec<_>>().join(", ")),
            Value::Array(all) => format!("[{}]", all.iter().map(written).collect::<Vec<_>>().join(", ")),
            value => value.to_string(),
        }
    }

    /// Values other than the usual one, as the file has them.
    fn others(setting: &ori_core::Setting) -> Vec<Value> {
        // Some words mean something only here, and some only do something together.
        let own = match setting.id.as_str() {
            "colors.scheme" | "colors.light_scheme" => vec![json!("Brutal Light"), json!("mine"), json!("none")],
            "app.profile" => vec![json!("work"), json!("none")],
            "text.features" => vec![json!({ "zero": 1 }), json!({ "wrong name": 1 })],
            "colors.bold_text" => vec![json!("#0a0b0c")],
            "text.ranges" => vec![json!({ "U+41-U+5A, U+2665": "Hack" }), json!({ "U+5A-U+41": "Hack" })],
            "text.highlights" => vec![json!({ "e": { "pattern": "error", "text": "red" } }), json!({ "e": { "pattern": "(" } })],
            "input.keys" => vec![json!({ "f5": "tab.new" }), json!({ "f5": "no.command" })],
            "input.unbound" => vec![json!(["tab.new"]), json!(["no.command"])],
            "input.modes" => vec![json!({ "m": { "keys": { "h": "tab.new" } } }), json!({ "m": { "keys": { "h": "no.command" } } }), json!({ "m": 1 })],
            _ => vec![],
        };
        if !own.is_empty() {
            return own;
        }
        fn of(kind: &Kind) -> Vec<Value> {
            match kind {
                Kind::Bool => vec![json!(true), json!(false)],
                Kind::Integer { min, max } => vec![json!(min), json!(max)],
                Kind::Number { min, max } => vec![json!(min), json!(max)],
                Kind::Choice { options } => options.iter().map(|o| json!(o)).collect(),
                Kind::Optional { of: kind } => of(kind),
                Kind::List { of: kind } => of(kind).into_iter().map(|v| json!([v])).collect(),
                Kind::Map { of: kind } => of(kind).into_iter().map(|v| json!({ "one": v })).collect(),
                _ => vec![json!("one")],
            }
        }
        of(&setting.kind).into_iter().filter(|v| *v != setting.default).collect()
    }

    /// What is kept from one reading to the next must never be what a fresh start would not
    /// have, whatever changed and whatever was there before.
    #[test]
    fn a_change_leads_where_a_start_with_it_does() {
        let (registry, scratch) = (registry(), Scratch::new("live"));
        std::fs::write(scratch.0.join("themes/mine.json"), include_str!("../../../../assets/themes/brutal-light.json")).unwrap();
        let profile = "[profiles.work.colors]\nscheme = \"Brutal Light\"\n";
        let path = scratch.0.join("settings.toml");
        let (mut live, start) = (scratch.store(profile), whole(&scratch.store(profile)));
        let mut turns = |text: &str| {
            std::fs::write(&path, text).unwrap();
            live.load(&registry);
            whole(&live)
        };
        let mut all = String::new();
        for setting in registry.settings_as_declared().into_iter().filter(|s| s.scope != ori_core::SettingScope::Hand) {
            let others = others(setting);
            assert!(!others.is_empty(), "{} has no other value here", setting.id);
            for value in &others {
                let line = format!("{} = {}\n", setting.id, written(value));
                let text = line.clone() + profile;
                let now = turns(&text);
                assert!(now == whole(&scratch.store(&text)), "{line}");
                // And after all that came before it, with nothing in between.
                let text = all.clone() + &line + profile;
                let now = turns(&text);
                assert!(now == whole(&scratch.store(&text)), "after the others, {line}");
                assert!(turns(profile) == start, "{line} was taken back");
            }
            all += &format!("{} = {}\n", setting.id, written(&others[0]));
        }
    }

    #[test]
    fn a_broken_file_keeps_what_was() {
        let (registry, scratch) = (registry(), Scratch::new("broken"));
        let mut store = scratch.store("text.size = 20\n[input.keys]\nf5 = 'tab.new'\n");
        let bindings = store.bindings.clone();
        std::fs::write(&store.path, "text.size = 30\n[input.keys\n").unwrap();
        store.load(&registry);
        assert_eq!((store.now.text_size, &store.bindings), (20.0, &bindings));
        assert!(store.problem().unwrap().starts_with("settings.toml, line 2, "), "{:?}", store.problem());
        std::fs::write(&store.path, "text.size = 30\n").unwrap();
        store.load(&registry);
        assert_eq!((store.now.text_size, store.problem()), (30.0, None));
        // One that is broken from the start leaves all defaults, keys among them.
        assert_eq!(scratch.store("[").bindings.len(), bindings::defaults().len());
    }

    #[test]
    fn the_colours_of_bold_text_reach_the_panes() {
        let (registry, scratch) = (registry(), Scratch::new("bold"));
        let of = |text| {
            let rules = scratch.store(text).rules(&registry, None);
            (rules.bold_is_bright, rules.bold_text)
        };
        assert_eq!(of(""), (false, None));
        assert_eq!(of("[colors]\nbold = 'bright'\nbold_text = '#0a0B0c'\n"), (true, Some([10, 11, 12])));
        assert_eq!(of("[colors]\nbold = 'loud'\nbold_text = 'red'\n"), (false, None));
    }

    #[test]
    fn profiles_and_their_colours() {
        let (registry, scratch) = (registry(), Scratch::new("profiles"));
        let sample: String = (0..16).map(|i| format!("color{i} #{i:x}0{i:x}040\n")).chain(["foreground #202020\nbackground #f0f0e8\n".into()]).collect();
        std::fs::write(scratch.0.join("themes/Paper.conf"), sample).unwrap();
        let store = scratch.store("app.profile = 'work'\n[profiles.work]\ncolors.scheme = 'paper'\nshell.directory = '~/x'\nscrollback.lines = 5\n[profiles.home.colors]\nscheme = 'gone'\n");
        assert_eq!(store.now.profile.as_deref(), Some("work"));
        assert!(store.theme(Some("work")) != store.theme(None) && **store.theme(Some("home")) == Theme::built_in());
        let work = store.profile(&registry, Some("work"));
        assert_eq!((work.scrollback, work.directory), (5, home().map(|h| h.join("x"))));
        assert_eq!(store.sources, [scratch.0.join("themes/Paper.conf")]);
        assert!(store.problem().unwrap().starts_with("settings.toml, line 7, ") && store.problem().unwrap().contains("gone"), "{:?}", store.problem());
    }

    #[test]
    fn what_a_type_cannot_tell_is_told_with_its_place() {
        let scratch = Scratch::new("wrong");
        let store = scratch.store("app.profile = 'nobody'\n[text.features]\nss01 = 1\nlong_name = 1\n[input]\nunbound = ['tab.nwe']\nkeys.f1 = 'nothing.here'\n");
        assert_eq!(store.problems.iter().map(|p| p.line).collect::<Vec<_>>(), [1, 4, 6, 7]);
        assert_eq!((store.now.profile.clone(), store.now.text.font.features.clone()), (None, vec![(*b"ss01", 1)]));
    }

    #[test]
    fn a_font_for_some_characters_that_is_missing_is_told_where_it_is_named() {
        let (registry, scratch) = (registry(), Scratch::new("ranges"));
        let mut store = scratch.store("[text.ranges]\n'U+E0A0-U+E0D4, x' = ' Gone '\n'z-a' = 'Hack'\n'-' = ''\n");
        let lines = |store: &Store| store.problems.iter().map(|p| p.line).collect::<Vec<_>>();
        assert_eq!(lines(&store), [3]);
        let range = |from, to| Range { from, to, family: "Gone".into() };
        assert_eq!(store.now.text.font.ranges, [range('\u{e0a0}', '\u{e0d4}'), range('x', 'x')]);
        assert!(store.misses_fonts(vec!["Gone".into()]) && !store.misses_fonts(vec!["Gone".into()]));
        store.load(&registry);
        assert_eq!(lines(&store), [2, 3]);
        assert!(store.problem().is_some_and(|p| p.contains("`Gone`")), "{:?}", store.problem());
        assert!(store.misses_fonts(Vec::new()));
        store.load(&registry);
        assert_eq!(lines(&store), [3]);
        // Too many are told, and as many as there may be count.
        let many = (0..300).map(|n| format!("U+{:X}", 0x4e00 + n * 2)).collect::<Vec<_>>().join(",");
        let store = scratch.store(&format!("text.ranges = {{ \"{many}\" = 'Hack' }}\n"));
        assert_eq!((lines(&store), store.now.text.font.ranges.len()), (vec![1], MOST_RANGES));
    }

    #[test]
    fn fonts_that_are_none_still_leave_text_to_read() {
        let long = "x".repeat(100_000);
        // Nothing, too much, one that holds only pictures, and what is no name.
        for family in ["", &long, "Noto Color Emoji", "../../etc/passwd", "\u{0}", "%s%n"] {
            let mut options = TextOptions::default();
            options.font.families.insert(0, family.into());
            for (weight, size) in [(1.0, 5.0), (1000.0, 200.0)] {
                options.font.weight = weight;
                let cells = ori_render::text::Text::new(options.clone(), 2048).cells(size, 1.0);
                assert!((1..1000).contains(&cells.width) && (1..1000).contains(&cells.height), "{:.20}: {cells:?}", family);
            }
        }
    }

    #[test]
    fn a_light_desktop_takes_the_light_half_and_never_a_theme_away() {
        let scratch = Scratch::new("light");
        let ours = |name: &str| ori_theme::export(&theme::built_in(name).unwrap());
        for name in ["Paper", "Paper Light", "Stone"] {
            std::fs::write(scratch.0.join(format!("themes/{name}.json")), ours("Brutal")).unwrap();
        }
        let registry = registry();
        let with = |text: &str, light: bool, profile: Option<&str>| {
            let mut store = scratch.store(text);
            store.light = light;
            store.load(&registry);
            assert_eq!(store.problems, []);
            store.theme(profile);
            store.scheme_of(profile).2
        };
        assert_eq!((with("", false, None), with("", true, None)), ("Brutal".into(), "Brutal Light".into()));
        assert_eq!(with("colors.mode = 'light'", false, None), "Brutal Light");
        assert_eq!(with("colors.mode = 'dark'", true, None), "Brutal");
        assert_eq!(with("colors.scheme = 'paper'", true, None), "Paper Light");
        assert_eq!(with("colors.scheme = 'Stone'", true, None), "Stone");
        let own = "[colors]\nlight_scheme = 'Paper'\n[profiles.work.colors]\nscheme = 'Stone'\n[profiles.home.colors]\nlight_scheme = 'Stone'\n[profiles.other]\n";
        assert_eq!([None, Some("work"), Some("home"), Some("other")].map(|p| with(own, true, p)), ["Paper", "Stone", "Stone", "Paper"]);
        assert_eq!([None, Some("work"), Some("home")].map(|p| with(own, false, p)), ["Brutal", "Stone", "Brutal"]);
    }

    #[test]
    fn the_schemes_that_come_along_stand_last_and_change_none_of_the_persons() {
        let (registry, scratch) = (registry(), Scratch::new("along"));
        let put = |name: &str| std::fs::write(scratch.0.join(format!("themes/{name}.json")), ori_theme::export(&theme::built_in("Brutal").unwrap())).unwrap();
        for name in ["zebra", "nord", "Apple"] {
            put(name);
        }
        let mut store = scratch.store("colors = { mode = 'light', scheme = 'Nord' }\n[profiles.work]\ncolors.scheme = 'One Half Dark'\n");
        assert_eq!(store.problems, []);
        let names = store.schemes();
        assert_eq!(names[..5], ["Brutal", "Brutal Light", "Apple", "nord", "zebra"]);
        assert!(names[5..].is_sorted_by_key(|n| n.to_lowercase()) && !names.contains(&"Nord".into()) && names.contains(&"Nord Light".into()));
        // The person's has no light half, and one that comes along is not taken for it.
        assert_eq!((store.scheme_of(None).2.as_str(), store.scheme_of(Some("work")).2.as_str()), ("Nord", "One Half Light"));
        assert_eq!(store.theme(None).ground(), Theme::built_in().ground());
        // Once the file is gone, the pair that comes along counts.
        std::fs::remove_file(scratch.0.join("themes/nord.json")).unwrap();
        store.load(&registry);
        assert_eq!((store.scheme_of(None).2.as_str(), &store.problems), ("Nord Light", &vec![]));
        // A file counts before one that comes along from the next reading on.
        let shipped = store.theme(None).clone();
        put("Nord Light");
        store.load(&registry);
        assert!(store.theme(None) != &shipped && store.theme(None).ground() == Theme::built_in().ground());
    }

    #[test]
    fn a_light_half_that_comes_later_counts_from_the_next_reading() {
        let (registry, scratch) = (registry(), Scratch::new("later"));
        let put = |name: &str, from: &str| std::fs::write(scratch.0.join(format!("themes/{name}.json")), ori_theme::export(&theme::built_in(from).unwrap())).unwrap();
        put("Stone", "Brutal");
        let mut store = scratch.store("colors = { mode = 'light', scheme = 'Stone' }\n[profiles.work]\n");
        let dark = store.theme(None).clone();
        put("Stone Light", "Brutal Light");
        for profile in [None, Some("work"), Some("gone")] {
            assert!(store.theme(profile) == &dark);
            assert_eq!(store.scheme_of(profile).2, "Stone");
        }
        store.load(&registry);
        assert!(store.theme(Some("work")) != &dark);
        assert_eq!(store.scheme_of(None).2, "Stone Light");
    }

    #[test]
    fn a_desktop_that_turns_light_is_followed_with_a_broken_file_too() {
        let (registry, scratch) = (registry(), Scratch::new("turned"));
        let mut store = scratch.store("text.size = 20\n");
        let dark = store.theme(None).clone();
        std::fs::write(&store.path, "text.size = 30\n[input.keys\n").unwrap();
        store.light = true;
        store.load(&registry);
        assert!(store.theme(None) != &dark);
        assert_eq!((store.now.text_size, store.problems.len()), (20.0, 1));
    }
}
