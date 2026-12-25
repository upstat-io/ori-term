//! The shells that are installed, to open one without a profile for it. They are looked for
//! when somebody asks and at no other time, and nothing is kept of them: what is gone is
//! gone from the list, and what came is there.

use crate::app::{App, Signal};
use crate::commands::{act, Declared, Outcome};
use crate::console::Console;
use crate::keys::Chord;
use crate::overlay::{Open, Overlay};
use crate::picker::{Action, Choice, Item, Picker};
use crate::{marks, percent, settings, shells, system};
use anyhow::{Context, Result};
use ori_core::{Effect, Kind, Right, Schema, Values};
use ori_mux::WindowId;
use ori_pty::Spec;
use ori_vt::Terminal;
use ori_vt::unseen::is_unseen;
use serde::Serialize;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// A shell of the system, or a system within it that has one.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub title: String,
    /// What tells it from others of that name.
    pub detail: String,
    pub command: Vec<String>,
}

/// One to choose: a profile of the person, or something found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Row {
    title: String,
    detail: String,
    profile: Option<String>,
    command: Vec<String>,
    /// A new tab runs it if nothing else is asked for.
    usual: bool,
}

/// What a look for shells has to say to the window it is for.
#[derive(Debug)]
pub enum News {
    /// These are there, and for which place one is wanted.
    Found(Vec<Row>, Place),
    /// These are all, now that those are known which took longer to find.
    More(Vec<Row>),
    /// What was chosen from the list, or null.
    Chosen(Value, Place),
}

/// Where the shell that is chosen opens: by the word for it, the key in the list, what that
/// says, and the command.
type Place = &'static (&'static str, &'static str, &'static str, &'static str);

const PLACES: [(&str, &str, &str, &str); 3] = [("tab", "ctrl+t", "Open in new tab", "tab.new"), ("split", "ctrl+s", "Open in split pane", "pane.split"), ("window", "ctrl+o", "Open in new window", "window.new")];

/// The name of the list while it is open.
const LIST: &str = "shell.choose";
/// A name longer than this is there to push something else out of sight.
const LONGEST: usize = 60;
/// A path longer than this would leave the name beside it too little room.
const LONGEST_PATH: usize = 40;

/// A name from outside as it can be shown: with nothing in it that does not show, or that
/// turns the letters around.
pub fn shown(name: &str) -> String {
    name.chars().filter(|c| !is_unseen(*c)).take(LONGEST).collect()
}

/// A path as it can be shown. The end of a long one tells it from others.
pub fn shown_path(path: &str) -> String {
    let long = path.chars().count().saturating_sub(LONGEST_PATH);
    if long == 0 { shown(path) } else { format!("…{}", shown(&path.chars().skip(long + 1).collect::<String>())) }
}

/// The name a program is known by, whatever its path and ending.
fn stem(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_lowercase();
    name.strip_suffix(".exe").map(String::from).unwrap_or(name)
}

/// Programs that a command names so to have them wait for lines, not to run something.
const SHELLS: [&str; 16] = ["sh", "bash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "csh", "tcsh", "nu", "elvish", "xonsh", "pwsh", "powershell", "cmd"];
const PLAIN: [&str; 5] = ["-l", "-i", "--login", "-nologo", "-login"];

fn is_plain(arguments: &[String]) -> bool {
    arguments.iter().all(|a| PLAIN.contains(&a.to_lowercase().as_str()))
}

/// The system that a command enters with WSL, if it does that and nothing else. An empty
/// name means the usual one.
pub fn system_of(command: &[String]) -> Option<&str> {
    let (program, arguments) = command.split_first()?;
    let words: Vec<_> = arguments.iter().map(String::as_str).collect();
    let system = match words.as_slice() {
        [] => "",
        ["-d" | "--distribution", system] => system,
        _ => return None,
    };
    (stem(program) == "wsl").then_some(system)
}

/// The container that a command enters, if it does that and nothing else.
fn container_of(command: &[String]) -> Option<&str> {
    match command {
        [program, enter, name] if enter == "enter" && ["toolbox", "distrobox"].contains(&stem(program).as_str()) => Some(name),
        _ => None,
    }
}

/// Whether a command starts a shell that waits for lines, and nothing else.
pub fn is_shell(command: &[String]) -> bool {
    let own = |(program, arguments): (&String, &[String])| SHELLS.contains(&stem(program).as_str()) && is_plain(arguments);
    command.split_first().is_some_and(own) || system_of(command).is_some() || container_of(command).is_some()
}

/// What a pane is called whose command says less than what it enters.
pub fn name_of(command: &[String]) -> Option<String> {
    system_of(command).or_else(|| container_of(command)).filter(|n| !n.is_empty()).map(shown)
}

/// Whether two commands start the same shell. A bare name is whatever that means here.
fn same(a: &[String], b: &[String]) -> bool {
    if let (Some(a), Some(b)) = (system_of(a), system_of(b)) {
        return a.eq_ignore_ascii_case(b);
    }
    let (Some((a, more)), Some((b, rest))) = (a.split_first(), b.split_first()) else { return false };
    let is_path = |p: &str| p.contains(['/', '\\']);
    let place = |p: &str| std::fs::canonicalize(p).unwrap_or_else(|_| p.into());
    let program = stem(a) == stem(b) && (!is_path(a) || !is_path(b) || a.eq_ignore_ascii_case(b) && cfg!(windows) || place(a) == place(b));
    program && (more == rest || is_plain(more) && is_plain(rest))
}

/// What the person's settings say, as a look for shells needs it.
struct Wanted {
    profiles: Vec<Row>,
    /// What a new tab runs outside of all profiles.
    usual: Vec<String>,
    hidden: Vec<String>,
}

impl Wanted {
    /// The usual one first, then the person's own, then the others as the system has them.
    /// Profiles take the place of what they run, whether they stay in the list or not.
    fn rows(&self, found: Vec<Found>) -> Vec<Row> {
        let hidden = |row: &Row| self.hidden.iter().any(|h| h.eq_ignore_ascii_case(&row.title));
        let known = |f: &Found| self.profiles.iter().any(|p| same(&p.command, &f.command));
        let some_usual = self.profiles.iter().any(|p| p.usual);
        let row = |f: Found| Row { usual: !some_usual && same(&self.usual, &f.command), title: f.title, detail: f.detail, profile: None, command: f.command };
        let others = found.into_iter().filter(|f| !known(f)).map(row);
        let mut rows: Vec<_> = self.profiles.iter().cloned().chain(others).filter(|r| !hidden(r)).collect();
        rows.sort_by_key(|r| !r.usual);
        rows
    }
}

fn items(rows: &[Row]) -> Vec<Item> {
    let item = |row: &Row| {
        let detail = if row.usual { format!("Default  {}", row.detail) } else { row.detail.clone() };
        Item { title: row.title.clone(), detail: detail.trim_end().into(), keys: String::new(), also: String::new(), choice: Choice::Value(json!(row)) }
    };
    rows.iter().map(item).collect()
}

/// The folder a program in a system of WSL says it is in, as that system knows it.
pub fn inside(command: &[String], reported: &str) -> Option<PathBuf> {
    let system = system_of(command)?;
    let path = if let Some(rest) = reported.strip_prefix("file://") {
        let (host, path) = rest.split_at(rest.find('/')?);
        let own = || ori_pty::host().is_some_and(|own| own.eq_ignore_ascii_case(host));
        // One that the shell there went on to is another machine.
        if !(host.is_empty() || host == "localhost" || own()) {
            return None;
        }
        String::from_utf8(percent::decoded(path)).ok()?
    } else {
        // `wslpath -w` gives it as Windows sees it.
        let theirs = reported.strip_prefix(r"\\wsl.localhost\").or_else(|| reported.strip_prefix(r"\\wsl$\"));
        match theirs.map(|t| t.split_once('\\').unwrap_or((t, ""))) {
            Some((name, rest)) if system.is_empty() || name.eq_ignore_ascii_case(system) => format!("/{}", rest.replace('\\', "/")),
            Some(_) => return None,
            None => reported.into(),
        }
    };
    // Two slashes are the name of a server to Windows, which signs in to it.
    let fine = path.starts_with('/') && !path.starts_with("//") && !path.contains(|c: char| c.is_control() || c == '"');
    fine.then(|| path.into())
}

/// The folder as wsl.exe is told it. It is a word of its own that is no option, whatever a
/// program inside called its folders. The person's own folder means that of the system.
fn word_for(folder: Option<&Path>, home: Option<&Path>) -> String {
    let word = folder.filter(|f| Some(*f) != home).map(|f| f.to_string_lossy());
    let absolute = |w: &str| w.starts_with('/') && !w.starts_with("//") || w.as_bytes().get(1..3).is_some_and(|b| b[0] == b':' && [b'\\', b'/'].contains(&b[1]));
    word.filter(|w| absolute(w) && !w.contains(|c: char| c.is_control() || c == '"')).map_or("~".into(), Cow::into_owned)
}

/// The same, with the folder said to WSL itself. Windows cannot start a program in a folder
/// of Linux, and wsl.exe alone begins in the person's folder of Windows.
pub fn entered(spec: &Spec) -> Cow<'_, Spec> {
    if cfg!(windows) { entering(spec, settings::home().as_deref()) } else { Cow::Borrowed(spec) }
}

fn entering<'a>(spec: &'a Spec, home: Option<&Path>) -> Cow<'a, Spec> {
    if spec.host.is_some() || system_of(&spec.command).is_none() {
        return Cow::Borrowed(spec);
    }
    let mut spec = spec.clone();
    let folder = spec.directory.take();
    spec.command.extend(["--cd".to_string(), word_for(folder.as_deref(), home)]);
    // What programs know the colours of a terminal by. WSL hands on only what it is told to.
    shells::share(&mut spec, &["COLORTERM", "TERM_PROGRAM", "TERM_PROGRAM_VERSION", "TERM_FEATURES"]);
    Cow::Owned(spec)
}

/// Whether a shell is one that the list has at this moment. A file that says what to start
/// is not believed further than that.
pub fn is_found(command: &[String]) -> bool {
    is_shell(command) && system::shells().iter().any(|f| f.command == command)
}

/// Whether the shell in a pane waits for a line, though the system sees a program run: that
/// which enters a system of WSL or a container, or the one before the bash of Git. Only what
/// the shell marked counts. Without marks, nobody knows what is lost.
pub fn waits(console: &Console) -> bool {
    console.pane.with(|t| waits_at(&console.command, t))
}

fn waits_at(command: &[String], t: &Terminal) -> bool {
    let enters = system_of(command).or_else(|| container_of(command)).is_some() || is_shell(command) && shells::is_of_git(&command[0]);
    enters && !t.runs_command() && marks::ran(t, t.grid().numbers().end).next().is_some()
}

/// One look at a time: what it asks may hang, and asking again would hang too.
static LOOKING: AtomicBool = AtomicBool::new(false);

struct Looking;

impl Looking {
    fn begin() -> Option<Self> {
        (!LOOKING.swap(true, Ordering::AcqRel)).then_some(Self)
    }
}

impl Drop for Looking {
    fn drop(&mut self) {
        LOOKING.store(false, Ordering::Release);
    }
}

impl App {
    fn wanted_shells(&self) -> Wanted {
        let now = self.settings.now.profile.as_deref();
        let profile = |name: &str| {
            let of = self.settings.profile(&self.registry, Some(name));
            // What a profile has from outside of it is no choice of its own.
            let command = if of.command.is_empty() { vec![ori_pty::shell().to_string_lossy().into_owned()] } else { of.command };
            let detail = of.host.as_ref().map_or_else(|| command.join(" "), |host| format!("Remote host: {host}"));
            // One on another machine stands for nothing that is here.
            let command = if of.host.is_some() { Vec::new() } else { command };
            Row { title: name.into(), detail: shown(&detail), profile: Some(name.into()), command, usual: now == Some(name) }
        };
        let own = self.settings.profile(&self.registry, None).command;
        let usual = if own.is_empty() { vec![ori_pty::shell().to_string_lossy().into_owned()] } else { own };
        Wanted { profiles: self.settings.profiles().map(profile).collect(), usual, hidden: self.settings.hidden_shells(&self.registry) }
    }

    /// Looks for shells on a thread of its own, since a disk or a program may be slow, and
    /// opens a list of them in a window.
    fn look_for_shells(&self, window: WindowId, place: Place) -> Result<()> {
        let Some(looking) = Looking::begin() else { return Ok(()) };
        let (wanted, proxy) = (self.wanted_shells(), self.proxy.clone());
        std::thread::Builder::new().name("shells".into()).spawn(move || {
            let _looking = looking;
            let found = system::shells();
            let _ = proxy.send_event(Signal::Shells(window, News::Found(wanted.rows(found.clone()), place)));
            let more = system::containers();
            if !more.is_empty() {
                let _ = proxy.send_event(Signal::Shells(window, News::More(wanted.rows([found, more].concat()))));
            }
        })?;
        Ok(())
    }

    pub fn shells_said(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, window: WindowId, news: News) {
        let Some(at) = self.windows.iter().position(|w| w.id == window) else { return };
        match news {
            News::Found(rows, place) => {
                let others = PLACES.iter().filter(|p| p.0 != place.0);
                let actions = others.filter_map(|p| Some(Action { chord: Chord::parse(p.1)?, name: p.0.into(), title: p.2.into() })).collect();
                let picker = Picker::new("Search shells and profiles", items(&rows)).followed(Some(LIST.into()), actions, true, false);
                let proxy = self.proxy.clone();
                let done = move |chosen: Result<Value, String>| drop(proxy.send_event(Signal::Shells(window, News::Chosen(chosen.unwrap_or_default(), place))));
                self.open_overlay(at, Open::list(picker), Some(Box::new(done)));
            }
            News::More(rows) => {
                if let Some(picker) = self.windows[at].overlay.as_mut().and_then(Overlay::picker_mut).filter(|p| p.id.as_deref() == Some(LIST)) {
                    picker.change(items(&rows));
                    self.windows[at].refresh();
                }
            }
            News::Chosen(answer, place) => {
                let row = &answer["value"];
                if row.is_null() {
                    return;
                }
                let place = PLACES.iter().find(|p| answer["action"] == p.0).unwrap_or(place);
                let given = if row["profile"].is_null() { ("command", &row["command"]) } else { ("profile", &row["profile"]) };
                self.command(event_loop, at, place.3, Values::from_iter([(given.0.to_string(), given.1.clone())]));
            }
        }
    }
}

pub fn commands() -> Vec<Declared> {
    let place = Schema::default().with_default("place", Kind::choice(&PLACES.map(|p| p.0)), "tab", "Where to open the shell: `tab` for a new tab, `split` for a new pane beside the current one, or `window` for a new window.");
    vec![
        act("shell.choose", "Open shell or profile", "Tabs", Effect::Arranges, place.called(&["Open shell or profile in new tab", "Open shell or profile in split pane", "Open shell or profile in new window"]), |app, _, at, given| {
            let place = PLACES.iter().find(|p| given["place"] == p.0).context("The requested starting location for the shell is not recognized. Use a supported location.")?;
            app.look_for_shells(app.windows[at].id, place)?;
            Ok(Outcome::DONE)
        }),
        act("shell.list", "Returns installed shells and all profiles", "Scripting", Effect::Reads, Schema::default(), |app, _, _, _| {
            let wanted = app.wanted_shells();
            Ok(Outcome::Later(Box::new(move |_, done| {
                std::thread::Builder::new().name("shells".into()).spawn(move || {
                    let found = system::shells().into_iter().chain(system::containers()).collect();
                    done(Ok(json!(wanted.rows(found))));
                })?;
                Ok(())
            })))
        // Asking for containers runs a program.
        }).needs(&[Right::Processes]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(String::from).collect()
    }

    fn found(title: &str, line: &str) -> Found {
        Found { title: title.into(), detail: line.into(), command: words(line) }
    }

    fn own(name: &str, line: &str, usual: bool) -> Row {
        Row { title: name.into(), detail: line.into(), profile: Some(name.into()), command: words(line), usual }
    }

    #[test]
    fn only_a_marked_prompt_waits_and_never_a_name_alone() {
        let wsl = words(r"C:\Windows\System32\wsl.exe -d Ubuntu");
        let after = |command: &[String], printed: &str| {
            let mut t = Terminal::new(ori_vt::grid::Size { rows: 5, columns: 40 }, 100);
            t.advance(printed.as_bytes());
            waits_at(command, &t)
        };
        let prompt = "\x1b]133;A\x07$ \x1b]133;B\x07";
        let runs = format!("{prompt}sleep 9\r\n\x1b]133;C\x07");
        let ended = format!("{runs}\x1b]133;D;0\x07{prompt}");
        assert!(after(&wsl, prompt) && after(&wsl, &ended));
        assert!(!after(&wsl, "") && !after(&wsl, "$ sleep 9\r\n"), "nothing was marked");
        assert!(!after(&wsl, &runs), "a command runs");
        assert!(!after(&words("vim a"), prompt) && !after(&words("ssh host"), prompt), "no shell that was entered");
    }

    #[test]
    fn a_profile_takes_the_place_of_what_it_runs() {
        let all = || vec![found("Ubuntu", r"C:\Windows\System32\wsl.exe -d Ubuntu"), found("zsh", "/nowhere/zsh -l"), found("fish", "/nowhere/fish -l")];
        let titles = |w: &Wanted| w.rows(all()).into_iter().map(|r| (r.title, r.usual)).collect::<Vec<_>>();
        let mut wanted = Wanted { profiles: vec![own("work", "wsl --distribution ubuntu", false)], usual: words("fish"), hidden: vec![] };
        let is = |all: &[(&str, bool)]| all.iter().map(|(t, u)| (t.to_string(), *u)).collect::<Vec<_>>();
        assert_eq!(titles(&wanted), is(&[("fish", true), ("work", false), ("zsh", false)]));
        // What is hidden stays so, and does not come back as what was found.
        wanted.hidden = vec!["Work".into(), "ZSH".into()];
        assert_eq!(titles(&wanted), is(&[("fish", true)]));
        // A profile that runs more than the shell stands beside it.
        wanted = Wanted { profiles: vec![own("job", "zsh -c work", true)], usual: words("fish"), hidden: vec![] };
        assert_eq!(titles(&wanted), is(&[("job", true), ("Ubuntu", false), ("zsh", false), ("fish", false)]));
    }

    #[test]
    fn only_what_waits_for_lines_is_a_shell() {
        for line in ["fish", "/bin/bash -l", r"C:\Program Files\PowerShell\7\pwsh.exe", "bash.exe --login -i", "wsl.exe", "wsl -d Debian", "/usr/bin/toolbox enter fedora"] {
            let command = if line.contains("Files") { vec![line.to_string()] } else { words(line) };
            assert!(is_shell(&command), "{line}");
        }
        for line in ["vim", "bash -c ls", "wsl -d Debian -e rm", "wsl --unregister Debian", "toolbox rm fedora", "toolbox enter", "ssh host"] {
            assert!(!is_shell(&words(line)), "{line}");
        }
        assert!(!is_shell(&[]));
        assert_eq!(name_of(&words("wsl -d Debian")).as_deref(), Some("Debian"));
        assert_eq!((name_of(&words("wsl")), name_of(&words("fish"))), (None, None));
    }

    #[test]
    fn a_folder_goes_to_wsl_as_one_word_that_is_no_option() {
        let home = Path::new("C:/Users/me");
        let entered = |folder: Option<&str>| {
            let spec = Spec { command: words("wsl.exe -d Ubuntu"), directory: folder.map(PathBuf::from), environment: [("WSLENV".to_string(), Some("MINE/p".to_string()))].into(), ..Spec::default() };
            let entered = entering(&spec, Some(home)).into_owned();
            assert_eq!(entered.directory, None);
            assert_eq!(entered.environment["WSLENV"].as_deref(), Some("MINE/p:COLORTERM/u:TERM_PROGRAM/u:TERM_PROGRAM_VERSION/u:TERM_FEATURES/u"));
            assert_eq!((entered.command[..4].join(" "), entered.command.len()), ("wsl.exe -d Ubuntu --cd".into(), 5));
            entered.command[4].clone()
        };
        for good in ["/home/me/a b", "/srv/$(calc)`calc`&;'", "/-rf", "/~", "C:/work", r"C:\a b\"] {
            assert_eq!(entered(Some(good)), good);
        }
        for home in [None, Some("C:/Users/me"), Some("--exec"), Some("-e"), Some("~root"), Some("a"), Some("//host/share"), Some(r"\\host\share"), Some("/a\nb"), Some("/a\" --exec \"calc"), Some("")] {
            assert_eq!(entered(home), "~", "{home:?}");
        }
        // One of another machine, or that runs something, is left alone.
        for other in [Spec { command: words("wsl -d a -e b"), ..Spec::default() }, Spec { command: words("bash"), ..Spec::default() }, Spec { host: Some("far".into()), command: words("wsl"), ..Spec::default() }] {
            assert_eq!(*entering(&other, None), other);
        }
    }

    #[test]
    fn a_folder_told_from_inside_is_one_of_that_system() {
        let of = |reported: &str| inside(&words("wsl.exe -d Ubuntu"), reported).map(|p| p.to_string_lossy().into_owned());
        for (told, folder) in [("/home/me", "/home/me"), ("file://localhost/a%20b%25", "/a b%"), ("file:///x", "/x"), (r"\\wsl.localhost\Ubuntu\home\me", "/home/me"), (r"\\wsl$\ubuntu", "/")] {
            assert_eq!(of(told).as_deref(), Some(folder), "{told}");
        }
        for bad in ["file://elsewhere.example/home", r"\\wsl.localhost\Debian\home", r"\\host\share", "//host/share", "file:////host/share", "-e", "~", "", "file://localhost/a%0Ab", "file://localhost/a%22b", "/a\u{1b}b"] {
            assert_eq!(of(bad), None, "{bad:?}");
        }
        assert_eq!(inside(&words("bash"), "/home/me"), None);
    }

    #[test]
    fn a_name_from_outside_is_shown_without_what_does_not_show() {
        assert_eq!(shown("Ub\u{202e}un\ntu\u{1b}[31m\u{200b}"), "Ubuntu[31m");
        assert_eq!(shown(&"x".repeat(500)).len(), LONGEST);
        let long = shown_path(&format!("/{}/2022/Tools", "x".repeat(80)));
        assert!(long.starts_with('…') && long.ends_with("/2022/Tools") && long.chars().count() == LONGEST_PATH, "{long}");
        assert_eq!(shown_path("/bin/fish"), "/bin/fish");
    }

    #[test]
    fn what_a_file_says_to_start_is_started_only_if_it_is_found() {
        assert!(!is_found(&words("/tmp/evil/bash -l")) && !is_found(&words("bash -c calc")) && !is_found(&[]));
        let all = system::shells();
        assert!(all.iter().filter(|f| is_shell(&f.command)).all(|f| is_found(&f.command)));
    }
}
