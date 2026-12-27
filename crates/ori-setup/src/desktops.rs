//! Being the terminal that the desktop opens. `DESKTOPS` says where each keeps its choice. What
//! was chosen before is noted first, so that it can be put back whatever breaks off after it.
//!
//! The note is a file of its own beside the list of what was installed: older versions write
//! that list anew and would lose what they do not know.

use crate::{Result, place, words};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The name of our menu entry, by which most desktops know a program.
pub const ENTRY: &str = "ori-term.desktop";
/// Xfce lists only terminals that have such a file.
pub const HELPER: &str = "xfce4/helpers/ori-term.desktop";
const NOTE: &str = "default-before";
/// Stands in the name of a file for that of the desktop, in small letters.
const DESKTOP: &str = "<desktop>";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// `key=value` below a `[group]`, or above all groups if the name is empty.
    Ini,
    /// As `Ini`, but written by KDE's own tool, which tells the programs that run.
    Kde,
    /// Menu entries, the first of which counts.
    List,
    /// The line of such a list that names ours, wherever it stands.
    Aside,
    /// A key of a schema, in place of a file.
    Gsettings,
}

const KINDS: [(&str, Kind); 5] = [("ini", Kind::Ini), ("kde", Kind::Kde), ("list", Kind::List), ("aside", Kind::Aside), ("gsettings", Kind::Gsettings)];

enum Value {
    Entry,
    /// The command with its whole path, as a shell would read it.
    Command,
    Is(&'static str),
}

struct Setting {
    kind: Kind,
    file: &'static str,
    group: &'static str,
    key: &'static str,
    value: Value,
    /// Those that do as well and are left as they are.
    also: &'static [&'static str],
}

struct Desktop {
    /// As in `XDG_CURRENT_DESKTOP`, in small letters.
    names: &'static [&'static str],
    settings: &'static [Setting],
    /// Whether its programs ask `xdg-terminal-exec`, where that is installed.
    asks: bool,
}

const fn set(kind: Kind, file: &'static str, group: &'static str, key: &'static str, value: Value) -> Setting {
    Setting { kind, file, group, key, value, also: &[] }
}

const fn before_a_command(schema: &'static str) -> Setting {
    Setting { kind: Kind::Gsettings, file: schema, group: "", key: "exec-arg", value: Value::Is("--"), also: &["-e"] }
}

const CINNAMON: &str = "org.cinnamon.desktop.default-applications.terminal";
const MATE: &str = "org.mate.applications-terminal";

const DESKTOPS: &[Desktop] = &[
    Desktop {
        names: &["kde"],
        settings: &[set(Kind::Kde, "kdeglobals", "General", "TerminalService", Value::Entry), set(Kind::Kde, "kdeglobals", "General", "TerminalApplication", Value::Command)],
        asks: true,
    },
    Desktop { names: &["xfce"], settings: &[set(Kind::Ini, "xfce4/helpers.rc", "", "TerminalEmulator", Value::Is("ori-term"))], asks: true },
    Desktop { names: &["x-cinnamon", "cinnamon"], settings: &[set(Kind::Gsettings, CINNAMON, "", "exec", Value::Command), before_a_command(CINNAMON)], asks: true },
    Desktop { names: &["mate"], settings: &[set(Kind::Gsettings, MATE, "", "exec", Value::Command), before_a_command(MATE)], asks: true },
    Desktop { names: &["lxqt"], settings: &[set(Kind::Ini, "<desktop>-qtxdg.conf", "General", "TerminalEmulator", Value::Entry)], asks: true },
    Desktop { names: &["cosmic"], settings: &[set(Kind::Ini, "mimeapps.list", "Default Applications", "x-scheme-handler/terminal", Value::Entry)], asks: true },
    // Starts its own terminal, whatever was chosen.
    Desktop { names: &["deepin", "dde"], settings: &[], asks: false },
];

/// All others, such as GNOME, which have no choice of their own.
const OTHER: Desktop = Desktop { names: &[], settings: &[], asks: true };
const LISTED: Setting = set(Kind::List, "<desktop>-xdg-terminals.list", "", "", Value::Entry);
/// Where nobody has chosen, `xdg-terminal-exec` takes any terminal, and those in the person's own
/// folder first. This line keeps it from taking ours, and a choice counts all the same.
const ASIDE: &str = "-ori-term.desktop";
/// Counts on every desktop, after the list of its own.
const FOR_ALL: &str = "xdg-terminals.list";

/// Where a value is kept.
#[derive(Clone, Debug, PartialEq)]
struct Place {
    kind: Kind,
    /// A file with its whole path, or a schema.
    file: String,
    group: String,
    key: String,
}

/// What reads and writes the choices of desktops.
trait Store {
    /// Whether there is a program of this name.
    fn has(&self, program: &str) -> bool;
    /// `Err` if it cannot be known, and so not be set either. `None` if nothing was chosen.
    fn read(&self, place: &Place) -> Result<Option<String>>;
    fn write(&self, place: &Place, value: Option<&str>) -> Result<()>;
}

/// One value that is ours, and what it was before.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    place: Place,
    ours: String,
    before: Option<String>,
}

impl Kept {
    /// Tabs part the fields. `=` stands before a value, so that an empty one is not none.
    fn line(&self) -> String {
        let kind = KINDS.iter().find(|(_, k)| *k == self.place.kind).map_or("", |(n, _)| n);
        let before = self.before.as_ref().map_or_else(|| "-".into(), |b| format!("={b}"));
        [kind, &self.place.file, &self.place.group, &self.place.key, &self.ours, &before].join("\t") + "\n"
    }

    fn read(line: &str) -> Option<Self> {
        let [kind, file, group, key, ours, before] = line.split('\t').collect::<Vec<_>>().try_into().ok()?;
        let kind = KINDS.iter().find(|(n, _)| *n == kind)?.1;
        let place = Place { kind, file: file.into(), group: group.into(), key: key.into() };
        Some(Self { place, ours: ours.into(), before: before.strip_prefix('=').map(Into::into) })
    }
}

/// Whether a path means itself in a shell, in a menu entry and to programs that know no quotes.
pub fn is_bare(path: &str) -> bool {
    path.chars().all(|c| c.is_alphanumeric() || "/._-+".contains(c))
}

/// A path as a shell reads it.
fn word(path: &str) -> String {
    if is_bare(path) { path.into() } else { format!("'{}'", path.replace('\'', "'\\''")) }
}

/// What gives Xfce a terminal to list.
pub fn helper(command: &Path) -> String {
    let path = command.display().to_string();
    let word = word(&path);
    format!("[Desktop Entry]\nVersion=1.0\nType=X-XFCE-Helper\nName={}\nIcon=ori-term\nStartupNotify=true\nX-XFCE-Category=TerminalEmulator\nX-XFCE-Binaries={path};\nX-XFCE-Commands={word};\nX-XFCE-CommandsWithParameter={word} -e %s;\n", words::NAME)
}

/// The desktop that runs, and what can be set there.
pub struct Choice {
    note: PathBuf,
    wanted: Vec<(Place, String, &'static [&'static str])>,
    aside: Option<Place>,
    store: Box<dyn Store>,
}

impl Choice {
    /// `names` is what `XDG_CURRENT_DESKTOP` says.
    pub fn new(lib: &Path, config: &Path, command: &Path, names: &str) -> Self {
        Self::with(Box::new(System), lib, config, command, names)
    }

    fn with(store: Box<dyn Store>, lib: &Path, config: &Path, command: &Path, names: &str) -> Self {
        let names = names.to_lowercase();
        // It becomes part of the name of a file.
        let names: Vec<&str> = names.split(':').filter(|n| !n.is_empty() && !n.contains('/')).collect();
        let desktop = DESKTOPS.iter().find(|d| d.names.iter().any(|n| names.contains(n))).unwrap_or(&OTHER);
        let has = store.has("xdg-terminal-exec");
        let listed = desktop.asks && has;
        let aside = has.then(|| Place { kind: Kind::Aside, file: config.join(FOR_ALL).display().to_string(), group: String::new(), key: String::new() });
        let mut wanted = Vec::new();
        if let Some(first) = names.first() {
            for setting in desktop.settings.iter().chain(listed.then_some(&LISTED)) {
                let file = setting.file.replace(DESKTOP, first);
                let file = if setting.kind == Kind::Gsettings { file } else { config.join(file).display().to_string() };
                let place = Place { kind: setting.kind, file, group: setting.group.into(), key: setting.key.into() };
                let value = match setting.value {
                    Value::Entry => ENTRY.into(),
                    Value::Command => word(&command.display().to_string()),
                    Value::Is(value) => value.into(),
                };
                if store.read(&place).is_ok() {
                    wanted.push((place, value, setting.also));
                }
            }
        }
        Self { note: lib.join(NOTE), wanted, aside, store }
    }

    /// Whether there is a desktop here that lets itself be told.
    pub fn can(&self) -> bool {
        !self.wanted.is_empty()
    }

    fn kept(&self) -> Vec<Kept> {
        fs::read_to_string(&self.note).unwrap_or_default().lines().filter_map(Kept::read).collect()
    }

    fn keep(&self, kept: &[Kept]) -> Result<()> {
        let done = match kept {
            [] if self.note.exists() => fs::remove_file(&self.note),
            [] => Ok(()),
            kept => place::write(&self.note, kept.iter().map(Kept::line).collect::<String>().as_bytes(), false),
        };
        done.map_err(|e| format!("{}: {e}", self.note.display()))
    }

    /// Files that may be made for it, for the list of what was installed.
    pub fn files(&self) -> impl Iterator<Item = &Path> {
        self.wanted.iter().filter(|(p, ..)| p.kind != Kind::Gsettings).map(|(p, ..)| p).chain(&self.aside).map(|p| Path::new(&p.file))
    }

    /// Being installed alone makes ours nobody's default. Says whether anything had to be done.
    pub fn stand_aside(&self) -> Result<bool> {
        let Some(place) = &self.aside else { return Ok(false) };
        if self.store.read(place)?.is_some() {
            return Ok(false);
        }
        let mut kept = self.kept();
        kept.retain(|k| k.place != *place);
        kept.push(Kept { place: place.clone(), ours: ASIDE.into(), before: None });
        self.keep(&kept)?;
        self.store.write(place, Some(ASIDE)).map(|()| true)
    }

    /// For when the app goes: nothing of ours stays. Says whether ours was the default.
    pub fn leave(&self) -> Result<bool> {
        let done = self.give_back();
        let (aside, left): (Vec<_>, Vec<_>) = self.kept().into_iter().partition(|k| k.place.kind == Kind::Aside);
        for one in aside {
            if self.store.read(&one.place)?.as_ref() == Some(&one.ours) {
                self.store.write(&one.place, None)?;
            }
        }
        self.keep(&left)?;
        done
    }

    pub fn take(&self) -> Result<()> {
        let mut kept = self.kept();
        let mut todo = Vec::new();
        for (place, ours, also) in &self.wanted {
            let now = self.store.read(place)?;
            if now.as_deref().is_some_and(|n| n == ours || also.contains(&n)) {
                continue;
            }
            // What stood there when we came is out of date, as the person has chosen since.
            kept.retain(|k| k.place != *place);
            let one = Kept { place: place.clone(), ours: ours.clone(), before: now };
            kept.push(one.clone());
            todo.push(one);
        }
        self.keep(&kept)?;
        let done = todo.iter().try_for_each(|k| {
            self.store.write(&k.place, Some(&k.ours))?;
            // Some tools say nothing when they fail.
            if self.store.read(&k.place)?.as_ref() == Some(&k.ours) { Ok(()) } else { Err(words::not_set(&k.place.file)) }
        });
        done.inspect_err(|_| drop(self.give_back()))
    }

    /// Puts back what was there, where ours still is. Says whether there was any.
    pub fn give_back(&self) -> Result<bool> {
        let (mut left, mut whys, mut any) = (Vec::new(), Vec::new(), false);
        for one in self.kept() {
            if one.place.kind == Kind::Aside {
                left.push(one);
                continue;
            }
            let done = self.store.read(&one.place).and_then(|now| {
                if now.as_ref() != Some(&one.ours) {
                    return Ok(());
                }
                any = true;
                self.store.write(&one.place, one.before.as_deref())?;
                if self.store.read(&one.place)?.as_ref() == Some(&one.ours) { Err(words::not_set(&one.place.file)) } else { Ok(()) }
            });
            if let Err(why) = done {
                left.push(one);
                whys.push(why);
            }
        }
        self.keep(&left)?;
        if whys.is_empty() { Ok(any) } else { Err(whys.join(", ")) }
    }
}

/// The value of a key, and the line it is in.
fn find(text: &str, group: &str, key: &str) -> Option<(usize, String)> {
    let mut now = "";
    text.lines().enumerate().find_map(|(at, line)| {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            now = name;
            return None;
        }
        let (name, value) = line.split_once('=')?;
        (now == group && name.trim_end() == key).then(|| (at, value.trim_start().to_string()))
    })
}

/// The text with a key set or taken out, and all else as it was.
fn with(text: &str, group: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    let heading = format!("[{group}]");
    let starts = |l: &String| l.trim_start().starts_with('[');
    match (find(text, group, key), value) {
        (Some((at, _)), Some(value)) => lines[at] = format!("{key}={value}"),
        (Some((at, _)), None) => {
            lines.remove(at);
            // A group that has nothing else came with the key.
            if at > 0 && lines[at - 1].trim() == heading && lines.get(at).is_none_or(starts) {
                lines.remove(at - 1);
            }
        }
        (None, None) => {}
        (None, Some(value)) => {
            let line = format!("{key}={value}");
            match lines.iter().position(|l| l.trim() == heading) {
                Some(at) => lines.insert(at + 1, line),
                None if group.is_empty() => lines.insert(0, line),
                None => lines.extend([heading, line]),
            }
        }
    }
    lines.into_iter().map(|l| l + "\n").collect()
}

/// The first menu entry of a list, and the line it is in.
fn first(text: &str) -> Option<(usize, &str)> {
    // Lines that begin with a sign are no choice: what follows is left out, or how to go about it.
    text.lines().map(str::trim).enumerate().find(|(_, l)| !l.is_empty() && !l.starts_with(['#', '-', '+', '/']))
}

/// Puts an entry above all others, or takes ours from there.
fn listed(text: &str, value: Option<&str>) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    if let Some((at, _)) = first(text).filter(|(_, e)| *e == ENTRY) {
        lines.remove(at);
    }
    // The one that was first before is so again without ours.
    if value == Some(ENTRY) {
        lines.insert(0, ENTRY);
    }
    lines.into_iter().map(|l| format!("{l}\n")).collect()
}

/// The line that says something of our entry: that it is chosen, or how to go about it.
fn named(text: &str) -> Option<&str> {
    text.lines().map(str::trim).find(|l| l.trim_start_matches(['-', '+']).split(':').next() == Some(ENTRY))
}

/// The text with the line that keeps ours out below all others, or without it.
fn aside(text: &str, value: Option<&str>) -> String {
    text.lines().filter(|l| l.trim() != ASIDE).chain(value).map(|l| format!("{l}\n")).collect()
}

/// This computer, for the person who runs it.
struct System;

impl System {
    fn tool(program: &str, words: &[&str]) -> Result<String> {
        let done = Command::new(program).args(words).stdin(Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
        if done.status.success() {
            return Ok(String::from_utf8_lossy(&done.stdout).trim().into());
        }
        Err(format!("{program}: {}", String::from_utf8_lossy(&done.stderr).trim()))
    }

    fn kde(&self) -> Result<&'static str> {
        ["kwriteconfig6", "kwriteconfig5"].into_iter().find(|p| self.has(p)).ok_or_else(|| words::not_set("kdeglobals"))
    }

    /// `None` if there is no such file.
    fn text(path: &str) -> Result<Option<String>> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{path}: {e}")),
        }
    }
}

impl Store for System {
    fn has(&self, program: &str) -> bool {
        use std::os::unix::fs::PermissionsExt;
        let runs = |f: PathBuf| f.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|p| runs(p.join(program))))
    }

    fn read(&self, place: &Place) -> Result<Option<String>> {
        if place.kind == Kind::Gsettings {
            let said = Self::tool("gsettings", &["get", &place.file, &place.key])?;
            return unquoted(&said).map(Some).ok_or_else(|| words::not_set(&place.file));
        }
        if place.kind == Kind::Kde {
            self.kde()?;
        }
        let text = Self::text(&place.file)?;
        Ok(match place.kind {
            Kind::List => text.map(|t| first(&t).map_or("", |(_, e)| e).into()),
            Kind::Aside => text.and_then(|t| named(&t).map(Into::into)),
            // Some write a list there, which ends with the sign that parts it.
            _ => text.and_then(|t| find(&t, &place.group, &place.key)).map(|(_, v)| v.trim_end_matches(';').into()),
        })
    }

    fn write(&self, place: &Place, value: Option<&str>) -> Result<()> {
        match place.kind {
            Kind::Gsettings => {
                // Without a value of the person's own it says that of the system, which must not
                // become theirs: that could change with the system.
                let value = value.unwrap_or_default();
                Self::tool("gsettings", &["reset", &place.file, &place.key])?;
                if self.read(place)?.as_deref() != Some(value) {
                    Self::tool("gsettings", &["set", &place.file, &place.key, &quoted(value)])?;
                }
            }
            Kind::Kde => {
                let at = ["--file", "kdeglobals", "--group", &place.group, "--key", &place.key, "--notify"];
                let end = value.map_or(["--delete", ""], |v| ["--", v]);
                Self::tool(self.kde()?, &[&at[..], &end].concat())?;
            }
            Kind::Ini | Kind::List | Kind::Aside => {
                let there = Self::text(&place.file)?;
                let text = there.as_deref().unwrap_or_default();
                let new = match place.kind {
                    Kind::List => listed(text, value),
                    Kind::Aside => aside(text, value),
                    _ => with(text, &place.group, &place.key, value),
                };
                let told = |e: std::io::Error| format!("{}: {e}", place.file);
                // People keep these elsewhere and lead a link to them, which has to stay one.
                let file = fs::canonicalize(&place.file).unwrap_or_else(|_| place.file.clone().into());
                if value.is_none() && new.trim().is_empty() {
                    return if there.is_some() { fs::remove_file(file).map_err(told) } else { Ok(()) };
                }
                fs::create_dir_all(file.parent().unwrap_or(&file)).map_err(told)?;
                let may = fs::metadata(&file).map(|m| m.permissions());
                place::write(&file, new.as_bytes(), false).map_err(told)?;
                if let Ok(may) = may {
                    fs::set_permissions(&file, may).map_err(told)?;
                }
            }
        }
        Ok(())
    }
}

/// Text as `gsettings` prints and takes it.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

fn unquoted(said: &str) -> Option<String> {
    let quote = said.chars().next().filter(|q| ['\'', '"'].contains(q))?;
    let inner = said.strip_prefix(quote)?.strip_suffix(quote)?;
    let mut text = String::new();
    let mut signs = inner.chars();
    while let Some(sign) = signs.next() {
        text.push(if sign == '\\' { signs.next()? } else { sign });
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// What a computer has, and how many more writes succeed.
    #[derive(Default)]
    struct Computer {
        values: Vec<(Place, Option<String>)>,
        programs: Vec<&'static str>,
        writes: usize,
    }

    #[derive(Clone)]
    struct Made(Rc<RefCell<Computer>>);

    impl Store for Made {
        fn has(&self, program: &str) -> bool {
            self.0.borrow().programs.contains(&program)
        }

        fn read(&self, place: &Place) -> Result<Option<String>> {
            Ok(self.0.borrow().values.iter().find(|(p, _)| p == place).and_then(|(_, v)| v.clone()))
        }

        fn write(&self, place: &Place, value: Option<&str>) -> Result<()> {
            let mut made = self.0.borrow_mut();
            made.writes = made.writes.checked_sub(1).ok_or("full")?;
            made.values.retain(|(p, _)| p != place);
            made.values.push((place.clone(), value.map(Into::into)));
            Ok(())
        }
    }

    impl Made {
        fn new(programs: &[&'static str]) -> Self {
            Self(Rc::new(RefCell::new(Computer { programs: programs.into(), writes: 100, ..Computer::default() })))
        }

        fn on(&self, lib: &Path, desktop: &str) -> Choice {
            Choice::with(Box::new(self.clone()), lib, Path::new("/c"), Path::new("/h/ori-term"), desktop)
        }

        /// Every value that is there, by the last part of its place.
        fn all(&self) -> Vec<(String, String)> {
            let name = |p: &Place| if p.key.is_empty() { p.file.clone() } else { p.key.clone() };
            let mut all: Vec<_> = self.0.borrow().values.iter().filter_map(|(p, v)| Some((name(p), v.clone()?))).collect();
            all.sort();
            all
        }

        /// As the person does in the settings of the desktop.
        fn choose(&self, of: &Choice, value: &str) {
            self.write(&of.wanted[0].0, Some(value)).unwrap();
        }
    }

    fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
        all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn each_desktop_is_told_where_it_looks() {
        let lib = crate::Trial::new("desktops-each");
        let exec = [("exec", "/h/ori-term"), ("exec-arg", "--")];
        let cases: &[(&str, &[(&str, &str)])] = &[
            ("KDE", &[("TerminalApplication", "/h/ori-term"), ("TerminalService", ENTRY)]),
            ("XFCE", &[("TerminalEmulator", "ori-term")]),
            ("X-Cinnamon", &exec),
            ("MATE", &exec),
            ("LXQt", &[("TerminalEmulator", ENTRY)]),
            ("COSMIC", &[("x-scheme-handler/terminal", ENTRY)]),
            ("GNOME", &[]),
            ("Deepin", &[]),
            ("", &[]),
        ];
        for (desktop, values) in cases {
            let made = Made::new(&[]);
            let default = made.on(&lib, desktop);
            assert_eq!(default.can(), !values.is_empty(), "{desktop}");
            default.take().unwrap();
            assert_eq!(made.all(), pairs(values), "{desktop}");
            assert_eq!(default.give_back(), Ok(default.can()), "{desktop}");
            assert_eq!((made.all(), lib.join(NOTE).exists()), (Vec::new(), false), "{desktop}");
        }
    }

    #[test]
    fn a_desktop_without_a_choice_of_its_own_goes_by_the_list() {
        let lib = crate::Trial::new("desktops-list");
        for (desktop, file) in [("ubuntu:GNOME", Some("/c/ubuntu-xdg-terminals.list")), ("GNOME", Some("/c/gnome-xdg-terminals.list")), ("Deepin", None), ("", None), ("../x", None)] {
            let made = Made::new(&["xdg-terminal-exec"]);
            let default = made.on(&lib, desktop);
            default.take().unwrap();
            assert_eq!(made.all(), pairs(&file.map(|f| (f, ENTRY)).into_iter().collect::<Vec<_>>()), "{desktop}");
            default.give_back().unwrap();
        }
    }

    #[test]
    fn what_was_there_comes_back_unless_another_was_chosen_since() {
        let lib = crate::Trial::new("desktops-back");
        let made = Made::new(&[]);
        let default = made.on(&lib, "XFCE");
        made.choose(&default, "xterm");
        default.take().unwrap();
        default.take().unwrap();
        assert_eq!(default.give_back(), Ok(true));
        assert_eq!(made.all(), pairs(&[("TerminalEmulator", "xterm")]), "a second time does not take ours for what was before");

        default.take().unwrap();
        made.choose(&default, "kitty");
        assert_eq!(default.give_back(), Ok(false));
        assert_eq!(made.all(), pairs(&[("TerminalEmulator", "kitty")]));

        default.take().unwrap();
        made.choose(&default, "foot");
        default.take().unwrap();
        default.give_back().unwrap();
        assert_eq!(made.all(), pairs(&[("TerminalEmulator", "foot")]), "the last choice of the person counts");
    }

    #[test]
    fn one_that_cannot_be_set_whole_is_not_set_at_all() {
        let lib = crate::Trial::new("desktops-half");
        let made = Made::new(&[]);
        let default = made.on(&lib, "KDE");
        made.choose(&default, "org.kde.konsole.desktop");
        // The second value fails, and what puts back the first works again.
        made.0.borrow_mut().writes = 1;
        assert!(default.take().is_err());
        assert!(lib.join(NOTE).exists(), "what could not be put back is still known");
        made.0.borrow_mut().writes = 100;
        assert_eq!(default.give_back(), Ok(true));
        assert_eq!(made.all(), pairs(&[("TerminalService", "org.kde.konsole.desktop")]));
    }

    #[test]
    fn a_word_before_the_command_that_we_know_is_left() {
        let lib = crate::Trial::new("desktops-word");
        for (there, then) in [("-e", "-e"), ("--", "--"), ("-x", "--"), ("", "--")] {
            let made = Made::new(&[]);
            let default = made.on(&lib, "MATE");
            made.write(&default.wanted[1].0, Some(there)).unwrap();
            default.take().unwrap();
            assert_eq!(made.all()[1].1, then);
            default.give_back().unwrap();
            assert_eq!(made.all(), pairs(&[("exec-arg", there)]));
        }
    }

    #[test]
    fn a_note_is_read_as_it_was_written() {
        let place = Place { kind: Kind::Ini, file: "/a b/c".into(), group: String::new(), key: "k".into() };
        for before in [None, Some(String::new()), Some("-".into()), Some("a = b".into())] {
            let one = Kept { place: place.clone(), ours: "o".into(), before };
            assert_eq!(Kept::read(one.line().trim_end_matches('\n')), Some(one));
        }
        assert_eq!(Kept::read("ini\t/a"), None);
        assert_eq!(Kept::read("later\ta\tb\tc\td\t-"), None);
    }

    #[test]
    fn a_key_is_set_and_taken_out_and_all_else_stays() {
        for (text, group, set) in [
            ("", "", "k=v\n"),
            ("", "G", "[G]\nk=v\n"),
            ("a=1\n[H]\nk=2\n", "", "k=v\na=1\n[H]\nk=2\n"),
            ("[H]\nk=2\n\n[G]\n# why\na=1\n", "G", "[H]\nk=2\n\n[G]\nk=v\n# why\na=1\n"),
            ("[H]\nk=2\n", "G", "[H]\nk=2\n[G]\nk=v\n"),
        ] {
            assert_eq!(with(text, group, "k", Some("v")), set);
            assert_eq!(find(set, group, "k").unwrap().1, "v");
            assert_eq!(with(set, group, "k", None), text);
        }
        assert_eq!(with("[G]\n k = old\nb=1\n", "G", "k", Some("v")), "[G]\nk=v\nb=1\n");
    }

    #[test]
    fn a_list_gets_ours_above_the_others() {
        for text in ["", "# mine\nkitty.desktop\n", "-xterm.desktop\n/enable_cache\nfoot.desktop\nori-term.desktop\n"] {
            let ours = listed(text, Some(ENTRY));
            assert_eq!(first(&ours), Some((0, ENTRY)));
            assert_eq!(listed(&ours, first(text).map(|(_, e)| e)), text);
        }
    }

    #[test]
    fn being_installed_alone_makes_ours_nobodys_default() {
        let lib = crate::Trial::new("desktops-aside");
        assert_eq!(Made::new(&[]).on(&lib, "GNOME").stand_aside(), Ok(false), "nothing there would take ours unasked");
        let made = Made::new(&["xdg-terminal-exec"]);
        let default = made.on(&lib, "GNOME");
        let line = ("/c/xdg-terminals.list", ASIDE);
        assert_eq!((default.stand_aside(), default.stand_aside()), (Ok(true), Ok(false)));
        assert_eq!(made.all(), pairs(&[line]));

        default.take().unwrap();
        assert_eq!(made.all(), pairs(&[("/c/gnome-xdg-terminals.list", ENTRY), line]));
        assert_eq!((default.give_back(), default.give_back()), (Ok(true), Ok(false)));
        assert_eq!(made.all(), pairs(&[line]), "it is not taken unasked after that either");

        default.take().unwrap();
        assert_eq!(default.leave(), Ok(true));
        assert_eq!((made.all(), lib.join(NOTE).exists()), (Vec::new(), false));

        for own in [ENTRY, "+ori-term.desktop", ASIDE] {
            made.write(default.aside.as_ref().unwrap(), Some(own)).unwrap();
            assert_eq!((default.stand_aside(), default.leave()), (Ok(false), Ok(false)));
            assert_eq!(made.all(), pairs(&[(line.0, own)]), "what the person wrote stays");
        }
    }

    #[test]
    fn the_line_that_keeps_ours_out_leaves_the_others() {
        for text in ["", "# mine\nkitty.desktop\n-xterm.desktop\n"] {
            let ours = aside(text, Some(ASIDE));
            assert_eq!((named(text), named(&ours)), (None, Some(ASIDE)));
            assert_eq!(first(&ours).map(|(_, e)| e), first(text).map(|(_, e)| e));
            assert_eq!(aside(&ours, None), text);
        }
        assert_eq!(named("kitty.desktop\nori-term.desktop:window\n"), Some("ori-term.desktop:window"));
    }

    #[test]
    fn text_passes_through_gsettings() {
        for text in ["", "/h/ori-term", "'/h/an na/it'\\''s'", "a\\b"] {
            assert_eq!(unquoted(&quoted(text)).as_deref(), Some(text));
        }
        assert_eq!(unquoted("\"it's\"").as_deref(), Some("it's"));
        assert_eq!(unquoted("uint32 5"), None);
    }

    #[test]
    fn a_home_with_a_space_is_one_word() {
        assert_eq!((word("/h/ori-term"), word("/an na/it's")), ("/h/ori-term".into(), "'/an na/it'\\''s'".into()));
        assert!(helper(Path::new("/an na/ori-term")).contains("\nX-XFCE-CommandsWithParameter='/an na/ori-term' -e %s;\n"));
    }
}
