//! The keys that run commands: ours, and what the person made of them.

use crate::commands::Handler;
use crate::keys::Chord;
use ori_core::{Registry, Values};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// When a binding applies. Otherwise its key goes to the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    Always,
    Selected,
    /// Where the pane has this variable, and it is not empty.
    Set(String),
    /// Where it has not.
    Unset(String),
    /// Where another pane is in the tab.
    Split,
    /// While this program runs there.
    Running(String),
    NotRunning(String),
    All(Vec<When>),
}

/// Says whether a program runs, if that can be said.
pub type Runs<'a> = &'a dyn Fn(&str) -> Option<bool>;

/// What a binding may depend on.
#[derive(Clone, Copy, Default)]
pub struct Now<'a> {
    pub selected: bool,
    pub split: bool,
    /// About the pane with the keyboard. It is looked up, so it is asked only for a key
    /// that depends on it.
    pub runs: Option<Runs<'a>>,
    /// Those of the pane with the keyboard.
    pub variables: Option<&'a BTreeMap<String, String>>,
}

impl When {
    fn read(text: &str) -> Option<Self> {
        if text.contains(" and ") {
            return text.split(" and ").map(Self::read).collect::<Option<_>>().map(Self::All);
        }
        match text.split_once(':') {
            None if text == "selected" => Some(Self::Selected),
            None if text == "split" => Some(Self::Split),
            Some(("running", name)) if !name.is_empty() => Some(Self::Running(name.into())),
            Some(("not running", name)) if !name.is_empty() => Some(Self::NotRunning(name.into())),
            Some(("set", name)) if !name.is_empty() => Some(Self::Set(name.into())),
            Some(("unset", name)) if !name.is_empty() => Some(Self::Unset(name.into())),
            _ => None,
        }
    }

    fn holds(&self, now: Now) -> bool {
        let set = |name: &str| now.variables.and_then(|v| v.get(name)).is_some_and(|v| !v.is_empty());
        match self {
            Self::Always => true,
            Self::Selected => now.selected,
            Self::Set(name) => set(name),
            Self::Unset(name) => !set(name),
            Self::Split => now.split,
            Self::All(all) => all.iter().all(|w| w.holds(now)),
            Self::Running(name) => now.runs.and_then(|r| r(name)) == Some(true),
            Self::NotRunning(name) => now.runs.and_then(|r| r(name)) == Some(false),
        }
    }
}

impl When {
    /// Whether the key is the program's wherever this does not hold, and not one of ours.
    fn is_for_programs(&self) -> bool {
        match self {
            Self::Always | Self::Unset(_) | Self::NotRunning(_) => true,
            Self::All(all) => all.iter().all(Self::is_for_programs),
            _ => false,
        }
    }
}

/// As it is written.
impl std::fmt::Display for When {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Self::Always => f.write_str("always"),
            Self::Selected => f.write_str("selected"),
            Self::Set(name) => write!(f, "set:{name}"),
            Self::Unset(name) => write!(f, "unset:{name}"),
            Self::Split => f.write_str("split"),
            Self::All(all) => f.write_str(&all.iter().map(Self::to_string).collect::<Vec<_>>().join(" and ")),
            Self::Running(name) => write!(f, "running:{name}"),
            Self::NotRunning(name) => write!(f, "not running:{name}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Binding {
    /// Pressed one after the other. Most have only one.
    pub chords: Vec<Chord>,
    /// The command; with none, the keys go to the program after all.
    pub command: Option<String>,
    pub arguments: Values,
    pub when: When,
}

impl Binding {
    /// The keys as they are printed on keyboards.
    pub fn keys(&self) -> String {
        self.chords.iter().map(Chord::to_string).collect::<Vec<_>>().join(" ")
    }
}

/// What the keys pressed so far come to.
#[derive(Debug, PartialEq)]
pub enum Found<'a> {
    Bound(&'a Binding),
    /// More keys have to follow.
    Begun,
    Nothing,
}

/// Looks up the keys pressed so far, of which the last may have several readings.
pub fn find<'a>(bindings: &'a [Binding], before: &[Chord], last: impl Iterator<Item = Chord>, now: Now) -> (Found<'a>, Option<Chord>) {
    let live = |b: &&Binding| b.when.holds(now);
    for chord in last {
        let begins = |b: &&Binding| b.chords.len() > before.len() && b.chords[..before.len()] == *before && b.chords[before.len()] == chord;
        let mut fits = bindings.iter().filter(begins).filter(live).peekable();
        if fits.peek().is_none() {
            continue;
        }
        return match fits.find(|b| b.chords.len() == before.len() + 1) {
            Some(Binding { command: None, .. }) => (Found::Nothing, None),
            Some(bound) => (Found::Bound(bound), None),
            None => (Found::Begun, Some(chord)),
        };
    }
    (Found::Nothing, None)
}

/// The binding of a single key to one of these commands.
pub fn kept<'a>(bindings: &'a [Binding], commands: &[String], pressed: impl Iterator<Item = Chord>, now: Now) -> Option<&'a Binding> {
    let one = |b: &&Binding, chord| b.chords == [chord] && b.command.as_ref().is_some_and(|c| commands.contains(c)) && b.when.holds(now);
    pressed.into_iter().find_map(|chord| bindings.iter().find(|b| one(b, chord)))
}

/// On a Mac, Command does what Ctrl+Shift does elsewhere, since plain Ctrl
/// belongs to the program everywhere.
const APP: &str = if cfg!(target_os = "macos") { "super" } else { "ctrl+shift" };
/// The same as in the editors that made it known.
const PALETTE: &str = if cfg!(target_os = "macos") { "super+shift+p" } else { "ctrl+shift+p" };
const ZOOM: &str = if cfg!(target_os = "macos") { "super" } else { "ctrl" };

/// Moving between panes. Ctrl+Shift with left and right moves a word at a time
/// in many shells and editors, so it is left to them.
const GO: &str = if cfg!(target_os = "macos") { "super+alt" } else { "ctrl+alt" };

/// Going to the prompt before and after, and taking what the last command printed. On a
/// Mac the arrows do it, as in the terminal that comes with it.
const PROMPT: [&str; 3] = if cfg!(target_os = "macos") { ["super+up", "super+down", "super+shift+c"] } else { ["ctrl+shift+k", "ctrl+shift+j", "ctrl+shift+g"] };

/// Command and H hides every app on a Mac.
const INSERT: &str = if cfg!(target_os = "macos") { "super+i" } else { "ctrl+shift+h" };

/// Keys, a command and its arguments, and when the keys count.
type Row = (String, &'static str, Value, When);

pub fn defaults() -> Vec<Binding> {
    let binding = |(keys, command, arguments, when): Row| {
        let Value::Object(arguments) = arguments else { return None };
        Some(Binding { chords: vec![Chord::parse(&keys)?], command: Some(command.into()), arguments, when })
    };
    table().into_iter().filter_map(binding).collect()
}

fn table() -> Vec<Row> {
    let mut table = vec![
        (format!("{APP}+c"), "edit.copy", json!({}), When::Always),
        ("ctrl+c".into(), "edit.copy", json!({}), When::Selected),
        (format!("{APP}+v"), "edit.paste", json!({}), When::Always),
        ("ctrl+insert".into(), "edit.copy", json!({}), When::Always),
        ("shift+insert".into(), "edit.paste", json!({}), When::Always),
        ("shift+page_up".into(), "view.scroll_pages", json!({ "pages": -1 }), When::Always),
        ("shift+page_down".into(), "view.scroll_pages", json!({ "pages": 1 }), When::Always),
        ("shift+home".into(), "view.scroll_top", json!({}), When::Always),
        ("shift+end".into(), "view.scroll_bottom", json!({}), When::Always),
        (PROMPT[0].into(), "prompt.go", json!({ "by": -1 }), When::Always),
        (PROMPT[1].into(), "prompt.go", json!({ "by": 1 }), When::Always),
        (PROMPT[2].into(), "prompt.copy", json!({}), When::Always),
        (format!("{APP}+s"), "prompt.select", json!({}), When::Always),
        (format!("{APP}+x"), "prompt.fold", json!({}), When::Always),
        (INSERT.into(), "prompt.insert", json!({}), When::Always),
        (format!("{ZOOM}+="), "view.font_size", json!({ "by": 1 }), When::Always),
        (format!("{ZOOM}+shift+="), "view.font_size", json!({ "by": 1 }), When::Always),
        (format!("{ZOOM}+-"), "view.font_size", json!({ "by": -1 }), When::Always),
        (format!("{ZOOM}+0"), "view.font_size_reset", json!({}), When::Always),
        ("mouse_right".into(), "menu.open", json!({}), When::Always),
        ("f11".into(), "window.fullscreen", json!({}), When::Always),
        ("ctrl+shift+space".into(), "select.start", json!({}), When::Always),
        (format!("{APP}+a"), "select.all", json!({}), When::Always),
        (format!("{APP}+l"), "pick.start", json!({}), When::Always),
        (format!("{APP}+f"), "find.open", json!({}), When::Always),
        (PALETTE.into(), "palette.open", json!({}), When::Always),
        (format!("{ZOOM}+,"), "settings.open", json!({}), When::Always),
        (format!("{APP}+n"), "window.new", json!({}), When::Always),
        (format!("{APP}+q"), "app.quit", json!({}), When::Always),
        (format!("{APP}+t"), "tab.new", json!({}), When::Always),
        (format!("{APP}+w"), "pane.close", json!({}), When::Always),
        (format!("{APP}+b"), "pane.broadcast", json!({}), When::Always),
        (format!("{APP}+z"), "tab.reopen", json!({}), When::Always),
        ("ctrl+tab".into(), "tab.go", json!({ "by": 1 }), When::Always),
        ("ctrl+shift+tab".into(), "tab.go", json!({ "by": -1 }), When::Always),
        ("ctrl+page_down".into(), "tab.go", json!({ "by": 1 }), When::Always),
        ("ctrl+page_up".into(), "tab.go", json!({ "by": -1 }), When::Always),
        ("ctrl+shift+page_down".into(), "tab.move", json!({ "by": 1 }), When::Always),
        ("ctrl+shift+page_up".into(), "tab.move", json!({ "by": -1 }), When::Always),
        (format!("{APP}+o"), "pane.split", json!({ "side": "right" }), When::Always),
        (format!("{APP}+e"), "pane.split", json!({ "side": "down" }), When::Always),
        (format!("{APP}+enter"), "pane.zoom", json!({}), When::Always),
        (format!("{APP}+backspace"), "pane.even", json!({}), When::Always),
        (format!("{APP}+y"), "float.toggle", json!({}), When::Always),
    ];
    if !cfg!(target_os = "macos") {
        for (key, lines) in [("up", -1), ("down", 1)] {
            table.push((format!("{APP}+{key}"), "view.scroll_lines", json!({ "lines": lines }), When::Always));
        }
    } else {
        // What people know from the other terminals there, and from the system.
        for (keys, command, arguments) in [
            ("super+d", "pane.split", json!({ "side": "right" })),
            ("super+shift+d", "pane.split", json!({ "side": "down" })),
            ("super+shift+]", "tab.go", json!({ "by": 1 })),
            ("super+shift+[", "tab.go", json!({ "by": -1 })),
            ("super+ctrl+f", "window.fullscreen", json!({})),
            ("super+k", "scrollback.clear", json!({})),
            ("super+g", "find.older", json!({})),
            ("super+shift+g", "find.newer", json!({})),
        ] {
            table.push((keys.into(), command, arguments, When::Always));
        }
    }
    for side in ["left", "right", "up", "down"] {
        table.push((format!("{GO}+{side}"), "pane.go", json!({ "side": side }), When::Always));
        table.push((format!("{GO}+shift+{side}"), "pane.resize", json!({ "side": side }), When::Always));
    }
    for number in 1..=9 {
        // The last of the keys means the last tab, as in browsers.
        let to = if number == 9 { -1 } else { number };
        table.push((format!("{APP}+{number}"), "tab.select", json!({ "number": to }), When::Always));
    }
    table
}

/// The chords of `ctrl+a c`. The space key itself is written `space`. A button of the mouse
/// stands alone.
fn chords(keys: &str) -> Option<Vec<Chord>> {
    let all: Option<Vec<_>> = keys.split_whitespace().map(Chord::parse).collect();
    all.filter(|c| c.len() == 1 || !c.is_empty() && c.iter().all(|c| c.key().is_some()))
}

/// What the person wrote for one key: `"tab.new"`, or a table with the command
/// under `run` and its arguments beside it, or `false` to leave the key to programs.
fn read(registry: &Registry<Handler>, keys: &str, value: &Value) -> Result<Binding, String> {
    let chords = chords(keys).ok_or("Shortcut key is not recognized. Use a format like `alt+f4`, or `ctrl+a c` for a key sequence.")?;
    let (command, mut arguments, when) = match value {
        Value::Bool(false) => (None, Values::new(), When::Always),
        Value::String(command) => (Some(command.clone()), Values::new(), When::Always),
        Value::Object(table) => {
            let mut arguments = table.clone();
            let Some(Value::String(command)) = arguments.remove("run") else { return Err("Shortcut table is missing `run`. Add `run` with an action ID.".into()) };
            let when = match arguments.remove("when") {
                None => When::Always,
                Some(when) => match when.as_str().and_then(When::read) {
                    Some(when) => when,
                    None => return Err(format!("Shortcut condition `{when}` is not recognized. Use `selected`, `split`, `set:name` or `unset:name` for a variable, or `running:name` for a program (which can have `not` in front). Join several with `and`.")),
                },
            };
            (Some(command), arguments, when)
        }
        other => return Err(format!("Shortcut cannot be set to `{other}`. Use an action ID, a table, or `false`.")),
    };
    if let Some(command) = &command {
        registry.prepare(command, &mut arguments.clone()).map_err(|e| e.to_string())?;
    }
    arguments.retain(|_, v| !v.is_null());
    Ok(Binding { chords, command, arguments, when })
}

/// The person's own keys before ours, and what is wrong with them, by the key it is
/// written under. `unbound` are commands that ours should not run.
pub fn all(registry: &Registry<Handler>, own: &Values, ours: bool, unbound: &[String]) -> (Vec<Binding>, Vec<(String, String)>) {
    let (mut all, mut problems) = (Vec::<Binding>::new(), Vec::new());
    for (keys, value) in own {
        let binding = match read(registry, keys, value) {
            Ok(binding) => binding,
            Err(what) => {
                problems.push((keys.clone(), what));
                continue;
            }
        };
        match all.iter().find(|b| b.when == binding.when && clash(b, &binding)) {
            Some(other) => problems.push((keys.clone(), format!("Shortcut `{}` is ignored because `{}` already {}. Change one of these shortcuts.", binding.keys(), other.keys(), other.command.as_ref().map_or("goes to the program in the pane".into(), |c| format!("runs the action `{c}`"))))),
            None => all.push(binding),
        }
    }
    let wanted = |b: &Binding| ours && !unbound.iter().any(|u| Some(u) == b.command.as_ref());
    // A key of theirs means what they say at all times. One that a program is to get does
    // not run ours there instead.
    let free = |b: &Binding| !all.iter().any(|o| o.when.is_for_programs() && clash(o, b));
    let ours: Vec<_> = defaults().into_iter().filter(|b| wanted(b) && free(b)).collect();
    all.extend(ours);
    (all, problems)
}

/// Whether one would keep the other from ever being reached.
fn clash(a: &Binding, b: &Binding) -> bool {
    a.chords.starts_with(&b.chords) || b.chords.starts_with(&a.chords)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::registry;

    fn made(own: Value, ours: bool, unbound: &[&str]) -> (Vec<Binding>, Vec<String>) {
        let Value::Object(own) = own else { panic!("not a table") };
        let unbound: Vec<_> = unbound.iter().map(|u| u.to_string()).collect();
        let (all, problems) = all(&registry(), &own, ours, &unbound);
        (all, problems.into_iter().map(|(keys, what)| format!("{keys}: {what}")).collect())
    }

    fn press<'a>(bindings: &'a [Binding], keys: &str, selected: bool) -> Option<&'a str> {
        let chords = chords(keys).unwrap();
        let (last, before) = chords.split_last().unwrap();
        match find(bindings, before, [*last].into_iter(), Now { selected, ..Now::default() }).0 {
            Found::Bound(b) => b.command.as_deref(),
            Found::Begun => Some("more"),
            Found::Nothing => None,
        }
    }

    #[test]
    fn every_default_runs_a_command_with_arguments_it_takes() {
        let (registry, bindings) = (registry(), defaults());
        // One that cannot be read would be missing without a word.
        let lost: Vec<_> = table().into_iter().filter(|r| Chord::parse(&r.0).is_none() || !r.2.is_object()).map(|r| r.0).collect();
        assert_eq!((lost, bindings.len()), (vec![], table().len()));
        for (at, binding) in bindings.iter().enumerate() {
            // The first would win, and the other never run.
            let taken = |b: &&Binding| b.chords == binding.chords && b.when == binding.when;
            assert_eq!(bindings[..at].iter().find(taken), None, "{} means two things", binding.keys());
        }
        for mut binding in bindings {
            registry.prepare(binding.command.as_ref().unwrap(), &mut binding.arguments).unwrap();
        }
    }

    #[test]
    fn a_key_reads_the_same_however_its_argument_is_written() {
        let registry = registry();
        let own = json!({ "ctrl+tab": "tab.go", "f1": { "run": "tab.go", "by": 1 }, "f2": { "run": "tab.go", "by": -1 }, "f3": { "run": "tab.go", "by": 3 }, "f4": { "run": "view.font_size", "by": 1 }, "ctrl+page_down": false });
        let (all, problems) = made(own, true, &[]);
        assert_eq!(problems, Vec::<String>::new());
        let row = |key: &str| {
            let chord = Chord::parse(key).unwrap();
            let with: Vec<_> = all.iter().filter(|b| b.chords == [chord]).collect();
            // One of theirs stands in the place of ours, and is not beside it.
            assert_eq!(with.len(), 1, "{key}");
            with[0].command.as_ref().and_then(|c| crate::overlay::row_of(&registry, c, &with[0].arguments)).map(|r| r.0)
        };
        let told = ["ctrl+tab", "f1", "f2", "f3", "f4", "ctrl+page_down", "ctrl+shift+tab"].map(row);
        assert_eq!(told.each_ref().map(Option::as_deref), [Some("Switch to next tab"), Some("Switch to next tab"), Some("Switch to previous tab"), None, Some("Increase font size"), None, Some("Switch to previous tab")]);
        // Where a command has names for some values, ours use no other.
        for ours in defaults() {
            let id = ours.command.as_ref().unwrap();
            let named = registry.command(id).unwrap().arguments.0.iter().any(|f| !f.values.is_empty());
            assert!(!named || crate::overlay::row_of(&registry, id, &ours.arguments).is_some(), "{}", ours.keys());
        }
    }

    #[test]
    fn the_wheel_changes_nothing_unasked() {
        assert!(!defaults().iter().any(|b| b.keys().to_lowercase().contains("wheel")));
        let of = |name: &str| Chord::parse(name).unwrap();
        assert!(of("ctrl+wheel_up").to_string().to_lowercase().contains("wheel"));
    }

    #[test]
    fn a_program_is_looked_up_only_for_a_key_that_depends_on_it() {
        let (all, problems) = made(json!({
            "f1": { "run": "tab.new", "when": "running:vim" },
            "f2": { "run": "tab.new", "when": "not running:vim" },
            "f3": { "run": "tab.new", "when": "split" },
            "f4": { "run": "tab.new", "when": "split and not running:vim" },
        }), true, &[]);
        assert!(problems.is_empty(), "{problems:?}");
        let asked = std::cell::Cell::new(0);
        let there = |key: &str, runs: Option<&str>, split| {
            let runs = |name: &str| {
                asked.set(asked.get() + 1);
                runs.map(|r| r == name)
            };
            matches!(find(&all, &[], chords(key).unwrap().into_iter(), Now { split, runs: Some(&runs), ..Now::default() }).0, Found::Bound(_))
        };
        assert_eq!(["vim", "cat"].map(|r| (there("f1", Some(r), false), there("f2", Some(r), false))), [(true, false), (false, true)]);
        assert!(!there("f1", None, false) && !there("f2", None, false), "without an answer the key is the program's");
        assert_eq!(asked.replace(0), 6);
        assert!(there("f3", Some("vim"), true) && !there("f3", Some("vim"), false) && !there("a", Some("vim"), true));
        assert!(!there("f4", Some("cat"), false), "the first that fails is enough");
        assert_eq!(asked.get(), 0);
        assert!(there("f4", Some("cat"), true) && !there("f4", Some("vim"), true));
    }

    #[test]
    fn no_command_has_an_argument_that_keys_need_themselves() {
        for (_, command) in registry().commands() {
            assert!(command.arguments.0.iter().all(|f| !["run", "when"].contains(&f.name.as_str())), "{}", command.id);
        }
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn a_program_gets_every_letter_with_ctrl() {
        let all = defaults();
        for letter in 'a'..='z' {
            assert_eq!(press(&all, &format!("ctrl+{letter}"), false), None, "{letter}");
        }
        assert_eq!(press(&all, "ctrl+c", true), Some("edit.copy"));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_persons_keys_come_before_ours() {
        let own = json!({
            "ctrl+shift+t": "window.new",
            "ctrl+shift+w": false,
            "ctrl+a c": "tab.new",
            "ctrl+a ctrl+a": { "run": "input.key", "keys": "ctrl+a" },
            "f5": { "run": "tab.new", "command": ["htop"] },
            "ctrl+shift+n x": "palette.open",
        });
        let (all, problems) = made(own, true, &["app.quit"]);
        assert_eq!(problems, Vec::<String>::new());
        for (keys, command) in [
            ("ctrl+shift+t", Some("window.new")),
            ("ctrl+shift+w", None),
            ("ctrl+a", Some("more")),
            ("ctrl+a c", Some("tab.new")),
            ("ctrl+a ctrl+a", Some("input.key")),
            ("ctrl+a z", None),
            ("f5", Some("tab.new")),
            ("ctrl+shift+q", None),
            ("ctrl+shift+n", Some("more")),
            ("ctrl+shift+v", Some("edit.paste")),
        ] {
            assert_eq!(press(&all, keys, false), command, "{keys}");
        }
        let (none, _) = made(json!({}), false, &[]);
        assert_eq!(none, []);
    }

    #[test]
    fn a_key_goes_to_the_program_that_says_it_wants_it() {
        let own = json!({
            "ctrl+h": { "run": "pane.go", "side": "left", "when": "unset:editor" },
            "f1": { "run": "tab.new", "when": "set:editor" },
            "ctrl+shift+n": { "run": "tab.new", "when": "unset:editor" },
            "ctrl+shift+q": { "run": "tab.new", "when": "set:editor" },
        });
        let (all, problems) = made(own, true, &[]);
        assert_eq!(problems, Vec::<String>::new());
        let there = |value: &str, keys: &str| {
            let variables = BTreeMap::from([("editor".to_string(), value.to_string())]);
            match find(&all, &[], chords(keys).unwrap().into_iter(), Now { variables: Some(&variables), ..Now::default() }).0 {
                Found::Bound(b) => b.command.clone(),
                _ => None,
            }
        };
        let some = |command: &str| Some(command.to_string());
        assert_eq!((there("", "ctrl+h"), there("nvim", "ctrl+h")), (some("pane.go"), None));
        assert_eq!((there("", "f1"), there("nvim", "f1")), (None, some("tab.new")));
        if !cfg!(target_os = "macos") {
            assert_eq!((there("", "ctrl+shift+n"), there("nvim", "ctrl+shift+n")), (some("tab.new"), None));
            assert_eq!((there("", "ctrl+shift+q"), there("nvim", "ctrl+shift+q")), (some("app.quit"), some("tab.new")));
        }
        // A pane without any, and nothing at all, are the same.
        assert_eq!(press(&all, "ctrl+h", false), Some("pane.go"));
        for bad in ["editor", "set:", "unset", "without:editor", "split and", "split and nothing", ""] {
            let (_, problems) = made(json!({ "f1": { "run": "tab.new", "when": bad } }), false, &[]);
            assert!(problems.len() == 1 && problems[0].contains("unset:name"), "{bad}: {problems:?}");
        }
    }

    #[test]
    fn what_is_wrong_with_a_key_is_said() {
        let (all, problems) = made(
            json!({ "ctrl+a": "tab.new", "ctrl+a c": "tab.new", "hyper+x": "tab.new", "f1": "tab.nwe", "f2": { "command": [] }, "f3": { "run": "tab.go", "by": "x" }, "f4": 3, "shift+ctrl+x": "tab.new", "ctrl+shift+x": false }),
            false,
            &[],
        );
        assert_eq!(all.len(), 2);
        let of = |keys: &str| problems.iter().find(|p| p.starts_with(&format!("{keys}: "))).unwrap();
        assert!(of("ctrl+a c").contains("tab.new") && of("hyper+x").contains("key is not recognized") && of("f1").contains("was not found"), "{problems:?}");
        assert!(of("f2").contains("run") && of("f3").contains("whole number") && of("f4").contains("cannot be set to `3`") && of("shift+ctrl+x").contains("goes to the program in the pane"), "{problems:?}");
    }
}
