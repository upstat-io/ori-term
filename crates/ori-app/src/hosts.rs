//! Other machines whose shells are shown here, and which pane is on which.

pub mod ask;
mod copying;
mod ssh;
mod join;

pub use join::serve;

use crate::app::{App, Signal};
use crate::overlay::Open;
use crate::pane::Begin;
use crate::picker::{Choice, Item, Picker};
use crate::tmux::Tie;
use crate::window::Window;
use anyhow::{Context, Result, bail};
use ori_core::{Event, Kind, Schema, Values};
use ori_mux::{ContentId, WindowId};
use ori_pty::{Host, Spec};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};

/// What the program is started with on the other machine.
pub const WORD: &str = "serve-shells";
/// What stands in a pane that never had a line to its machine.
const LOST_LINE: &str = "Could not connect to remote host {host}: {why}. Press Enter to try again or Ctrl+D to close the pane.";

/// What stands in a pane whose machine did not get the app.
const LOST_COPY: &str = "Could not copy the app file to {host}: {why}. Press Enter to try again, or Ctrl+D to close this pane.";

/// How the line to a machine does.
#[derive(Debug)]
pub enum News {
    Joined,
    /// `lacks` if ssh got there and found no app: what the machine is like, for a copy of it.
    Lost { why: String, lacks: Option<copying::Found> },
    /// What runs there without a window, and what windows kept that left it.
    Left { shells: Vec<u64>, kept: Vec<String> },
    /// Whether the person wants that copy.
    Allowed(bool),
    /// The connection that brought the app and has started it, or why there is none.
    Sent(Result<Box<ssh::Running>, String>),
}

/// Where a pane is that another is opened beside.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Beside {
    pub directory: Option<PathBuf>,
    /// The machine, unless it is this one.
    pub host: Option<String>,
    /// The system of WSL that its shell is in.
    pub system: Option<String>,
}

#[derive(Default)]
pub struct Hosts {
    lines: join::Lines,
    /// The panes that are not on this machine.
    shown: HashMap<ContentId, String>,
    /// Those whose line ended while their programs may run on, with the numbers of these there.
    cut: HashMap<ContentId, u64>,
    /// The machines of those.
    trying: HashMap<String, Trying>,
    /// The panes that wait for the app to come to their machine.
    lacking: HashMap<String, Vec<ContentId>>,
    /// Those that were asked for what runs there without a window: in which window it is to be
    /// chosen, unless it was named.
    wanted: HashMap<String, (WindowId, Option<u64>)>,
    /// How the windows were when each was last told.
    told: HashMap<String, String>,
}

/// How a machine is joined again after its line has ended.
struct Trying {
    /// When next, unless it needs the person.
    due: Option<Instant>,
    /// How long after another failure.
    wait: Duration,
    why: String,
}

/// Where a copy goes: a folder of the person's own, in which it is looked for.
const FOLDER: &str = "~/.local/bin";

/// The first pause before a line is tried again, and the longest: each try costs a program.
const PAUSES: [Duration; 2] = [Duration::from_secs(1), Duration::from_secs(60)];

impl Trying {
    fn new(now: Instant, why: String) -> Self {
        Self { due: Some(now + PAUSES[0]), wait: PAUSES[0] * 2, why }
    }

    fn failed(&mut self, now: Instant, why: String) {
        // Asking again and again without a key looks like an attack to the machine.
        let refused = ["Permission denied", "Host key verification failed", "authentication failures"].iter().any(|w| why.contains(w));
        (self.due, self.why) = ((!refused).then(|| now + self.wait), why);
        self.wait = (self.wait * 2).min(PAUSES[1]);
    }
}

impl Hosts {
    /// The machine of that name for a pane, which is joined first if it is not. That goes on
    /// by itself: what is asked of the machine meanwhile waits for it.
    pub fn at(&mut self, name: &str, content: ContentId, ssh: &[String], proxy: &EventLoopProxy<Signal>) -> Result<&dyn Host> {
        let host = self.lines.at(checked(name)?, ssh, false, proxy)?;
        self.shown.insert(content, name.into());
        Ok(host)
    }

    /// Asks a machine for what runs there without a window, and joins it first if it has to.
    pub fn list(&mut self, name: &str, window: WindowId, number: Option<u64>, ssh: &[String], proxy: &EventLoopProxy<Signal>) -> Result<()> {
        self.lines.at(checked(name)?, ssh, false, proxy)?;
        self.lines.list(name)?;
        self.wanted.insert(name.into(), (window, number));
        Ok(())
    }

    /// Lets each machine know where the panes are that it has, for the day the line breaks.
    pub fn keep(&mut self, seen_from: impl Fn(&str) -> Option<String>) {
        self.told.retain(|name, _| self.lines.all().any(|(n, _)| n == name));
        for (name, host) in self.lines.all() {
            if let Some(windows) = seen_from(name).filter(|w| self.told.get(name) != Some(w)) {
                host.keep(&windows);
                self.told.insert(name.into(), windows);
            }
        }
    }

    /// Has a machine remember windows whose programs were just left there.
    pub fn set_down(&self, name: &str, windows: &str, programs: &[u64]) {
        if let Some((_, host)) = self.lines.all().find(|(n, _)| *n == name) {
            host.set_down(windows, programs);
        }
    }

    /// The machine a pane is on, unless it is this one.
    pub fn of(&self, content: ContentId) -> Option<&str> {
        self.shown.get(&content).map(String::as_str)
    }

    pub fn is_cut(&self, content: ContentId) -> bool {
        self.cut.contains_key(&content)
    }

    /// Whether a pane is on another machine to which there is no line any more.
    pub fn is_over(&self, content: ContentId) -> bool {
        self.of(content).is_some_and(|name| self.lines.is_over(name))
    }

    /// Keeps the panes of a machine whose line has ended, each with the number that its program
    /// has there, if it has started at all. Those that have not are given back.
    fn cut_off(&mut self, name: &str, why: &str, number: impl Fn(ContentId) -> Option<u64>) -> Vec<ContentId> {
        let of: Vec<_> = self.shown.iter().filter(|(c, n)| *n == name && !self.cut.contains_key(c)).map(|(c, _)| *c).collect();
        let (ran, never): (Vec<_>, Vec<_>) = of.into_iter().map(|c| (c, number(c))).partition(|(_, number)| number.is_some());
        self.cut.extend(ran.into_iter().filter_map(|(c, number)| Some((c, number?))));
        let now = Instant::now();
        if let Some(trying) = self.trying.get_mut(name) {
            trying.failed(now, why.into());
        } else if !self.cut_from(name).is_empty() {
            self.trying.insert(name.into(), Trying::new(now, why.into()));
        }
        never.into_iter().map(|(c, _)| c).collect()
    }

    fn cut_from(&self, name: &str) -> Vec<(ContentId, u64)> {
        self.cut.iter().filter(|(content, _)| self.of(**content) == Some(name)).map(|(content, number)| (*content, *number)).collect()
    }

    /// When a machine is tried again.
    pub fn due(&self) -> Option<Instant> {
        self.trying.values().filter_map(|t| t.due).min()
    }

    /// What the person should know of.
    pub fn problem(&self) -> Option<String> {
        let (name, trying) = self.trying.iter().next()?;
        let why = trying.why.trim_end_matches('.');
        Some(if trying.due.is_some() { format!("Lost connection to {name}: {why}. Programs there keep running. Reconnecting automatically; press Enter in the pane to retry now.") } else { format!("Lost connection to {name}: {why}. Programs there keep running. Stopped reconnecting; press Enter in the pane to retry.") })
    }

    /// Lets go of the machines of which nothing is shown any more.
    pub fn keep_only(&mut self, live: impl Fn(ContentId) -> bool) {
        if self.shown.is_empty() && self.lines.is_empty() {
            return;
        }
        self.shown.retain(|content, _| live(*content));
        self.cut.retain(|content, _| live(*content));
        self.lacking.retain(|_, panes| {
            panes.retain(|content| live(*content));
            !panes.is_empty()
        });
        let named: HashSet<&str> = self.shown.values().chain(self.wanted.keys()).map(String::as_str).collect();
        self.lines.keep_only(|name| named.contains(name));
        self.trying.retain(|name, _| self.cut.keys().any(|c| self.shown.get(c) == Some(name)));
    }

    /// Waits until each was told what is to end, but not for long.
    pub fn finish(&mut self) {
        self.shown.clear();
        self.lines.finish();
    }
}

/// What means something to a shell. The person's own ssh settings may put a name into a command,
/// and an ssh older than 9.6 passes it on as it is.
const OF_SHELLS: &str = "'`\";&<>|(){}";

/// A name that ssh takes for a machine and for nothing else. It allows what the ssh of today
/// does: a user may have a backslash in it, as `DOMAIN\user` has, a machine may not.
fn checked(name: &str) -> Result<&str> {
    let odd = |c: char| c.is_control() || c.is_whitespace() || OF_SHELLS.contains(c);
    // ssh takes the codes out of an address before it uses its parts.
    let plain = name.strip_prefix("ssh://").map(|rest| String::from_utf8_lossy(&crate::percent::decoded(rest)).into_owned());
    let (user, host) = plain.as_deref().unwrap_or(name).rsplit_once('@').map_or((None, plain.as_deref().unwrap_or(name)), |(user, host)| (Some(user), host));
    let bad_user = user.is_some_and(|u| u.starts_with('-') || u.ends_with('\\') || u.contains(odd));
    if bad_user || host.is_empty() || host.starts_with('-') || host.contains(|c| odd(c) || c == '$' || c == '\\') {
        bail!("Cannot use \"{name}\" as a host name. Check the name and try again.");
    }
    Ok(name)
}

impl App {
    pub fn host_said(&mut self, event_loop: &ActiveEventLoop, name: &str, line: u64, news: News) {
        if !self.hosts.lines.said(name, line, &news) {
            return;
        }
        match news {
            News::Joined => {
                self.hosts.trying.remove(name);
                self.emit(JOINED, &json!({ "host": name }));
                for (content, number) in self.hosts.cut_from(name) {
                    let result = self.take_again(name, content, number);
                    self.note(result);
                }
            }
            News::Lost { why, lacks } => {
                let consoles = &self.consoles;
                let never = self.hosts.cut_off(name, &why, |c| consoles.get(&c)?.pane.number());
                // Where it cannot go, the pane says that the app is not there, and no more.
                if !never.is_empty() && lacks.is_some_and(|found| found.place == copying::Place::Free && found.is_like_here()) {
                    self.hosts.lacking.insert(name.into(), never.clone());
                    self.offer_copy(name);
                }
                let line = LOST_LINE.replace("{host}", name).replace("{why}", why.trim_end_matches('.'));
                for content in never {
                    if let Some(console) = self.consoles.get_mut(&content) {
                        console.pane.end(255, &line);
                    }
                    self.heard(content);
                }
                if self.hosts.wanted.remove(name).is_some() {
                    self.fail(format!("Could not connect to {name}: {why}"));
                }
                self.emit(LOST, &json!({ "host": name, "why": why }));
            }
            News::Left { shells, kept } => {
                if let Some((window, number)) = self.hosts.wanted.remove(name) {
                    let result = self.take_from(event_loop, name, window, number, &shells, &kept);
                    self.note(result);
                    // Its line goes if nothing is shown over it.
                    self.settle(event_loop);
                }
            }
            News::Allowed(true) => self.copy_to(name),
            News::Allowed(false) => drop(self.hosts.lacking.remove(name)),
            News::Sent(Ok(ssh)) => {
                let result = self.hosts.lines.goes_on(name, *ssh, &self.proxy);
                self.note(result);
                for content in self.hosts.lacking.remove(name).unwrap_or_default() {
                    let result = self.begin_again(name, content);
                    self.note(result);
                }
                // The line goes if they were closed meanwhile.
                self.settle(event_loop);
            }
            News::Sent(Err(why)) => {
                let line = LOST_COPY.replace("{host}", name).replace("{why}", why.trim_end_matches('.'));
                for content in self.hosts.lacking.remove(name).unwrap_or_default() {
                    if let Some(console) = self.consoles.get_mut(&content) {
                        console.pane.end(255, &line);
                    }
                    self.heard(content);
                }
            }
        }
        self.windows.iter_mut().for_each(Window::refresh);
    }

    /// Asks whether the app may be copied to a machine that lacks it.
    fn offer_copy(&mut self, name: &str) {
        let waits = self.hosts.lacking.get(name).cloned().unwrap_or_default();
        let shows = |w: &ori_mux::Window| w.tabs().iter().flat_map(|t| t.panes()).any(|p| waits.contains(&p.content));
        let window = self.session.windows().iter().find(|w| shows(w)).map(|w| w.id());
        let Some(at) = self.windows.iter().position(|w| Some(w.id) == window) else { return };
        let item = |title: &str, detail: String, choice| Item { title: title.into(), detail, keys: String::new(), also: String::new(), choice };
        let bytes = crate::owner::ourselves().and_then(std::fs::metadata).map_or(0, |of| of.len());
        // Enter alone changes nothing there.
        let answers = vec![item("Do not copy", String::new(), Choice::Value(Value::Null)), item("Copy to remote host", format!("{FOLDER}/ori-term, {} MB", bytes.div_ceil(1_000_000)), Choice::Value(true.into()))];
        let picker = Picker::question(format!("Ori Term is not on {name}. Copy the app file there from this computer?"), answers);
        let (proxy, host, number) = (self.proxy.clone(), name.to_string(), self.hosts.lines.numbered(name));
        let done = move |answer: Result<Value, String>| drop(proxy.send_event(Signal::Host(host, number, News::Allowed(answer == Ok(Value::Bool(true))))));
        self.open_overlay(at, Open::list(picker), Some(Box::new(done)));
    }

    fn copy_to(&mut self, name: &str) {
        let program = crate::owner::ourselves().and_then(std::fs::File::open).context("reading the app's own file");
        let result = program.and_then(|p| self.hosts.lines.send(name, &self.settings.now.ssh, p, &self.proxy));
        self.note(result);
    }

    /// Starts what a pane was to show, now that the machine can.
    fn begin_again(&mut self, name: &str, content: ContentId) -> Result<()> {
        let Some(old) = self.consoles.get(&content) else { return Ok(()) };
        let (site, profile) = (old.site, old.profile.clone());
        let spec = Spec { host: Some(name.into()), command: old.command.clone(), ..Spec::default() };
        let console = self.console_with(content, &Begin { spec: &spec, left: None, before: &[], talks: false }, site, profile)?;
        self.consoles.insert(content, console);
        Ok(())
    }

    /// Shows what ran in a pane again, now that there is a line to it.
    fn take_again(&mut self, name: &str, content: ContentId, number: u64) -> Result<()> {
        let Some(old) = self.consoles.get(&content) else { return Ok(()) };
        let (site, profile, title, command) = (old.site, old.profile.clone(), old.title().to_string(), old.command.clone());
        let talks = matches!(old.tmux, Some(Tie::Gateway { .. }));
        if talks {
            // Its tabs come back with what tmux says now.
            self.tmux_over(content, None);
        }
        let spec = Spec { host: Some(name.into()), command, ..Spec::default() };
        let mut console = self.console_with(content, &Begin { spec: &spec, left: Some(number), before: &[], talks }, site, profile)?;
        console.taken_up(title);
        self.hosts.cut.remove(&content);
        self.consoles.insert(content, console);
        if talks {
            self.join_tmux(content);
        }
        Ok(())
    }

    pub fn join_in_time
(&mut self) {
        let now = Instant::now();
        let due: Vec<_> = self.hosts.trying.iter_mut().filter(|(_, t)| t.due.is_some_and(|d| d <= now)).map(|(name, trying)| {
            trying.due = None;
            name.clone()
        }).collect();
        due.into_iter().for_each(|name| self.join_again(&name, true));
    }

    /// The person wants it now, and can be asked.
    pub fn join_now(&mut self, content: ContentId) {
        if let Some(name) = self.hosts.of(content).map(String::from) {
            self.join_again(&name, false);
        }
    }

    fn join_again(&mut self, name: &str, quiet: bool) {
        let result = self.hosts.lines.at(name, &self.settings.now.ssh, quiet, &self.proxy).map(drop);
        if let (Err(why), Some(trying)) = (result, self.hosts.trying.get_mut(name)) {
            trying.failed(Instant::now(), format!("{why:#}"));
        }
    }

    /// Where the pane is that a command means.
    pub fn beside_meant(&self, at: usize, given: &Values) -> Result<Beside> {
        let content = self.content(self.meant(at, given)?).context("The pane was not found. It may have been closed.")?;
        Ok(self.beside(content))
    }

    /// Where a pane is, for opening another beside it.
    pub fn beside(&self, content: ContentId) -> Beside {
        let (host, console) = (self.hosts.of(content).map(String::from), self.consoles.get(&content));
        // A folder of another machine cannot be looked for here.
        let system = console.and_then(|c| crate::installed::system_of(&c.command)).map(String::from);
        let directory = console.and_then(|c| if host.is_some() || system.is_some() { c.whereabouts() } else { c.place_of_work() });
        Beside { directory, host, system }
    }
}

const JOINED: &str = "host.joined";
const LOST: &str = "host.lost";
const ASKS: &str = "host.asks";

pub fn events() -> Vec<Event> {
    let of = || Schema::default().required("host", Kind::Text, "Name of the remote host.");
    let event = |id: &str, help: &str, payload| Event { id: id.into(), help: help.into(), payload };
    vec![
        event(JOINED, "Sent when a remote host connects and panes can run on it.", of()),
        event(LOST, "Sent when the connection to a remote host is lost or fails.", of().required("why", Kind::Text, "Cause of the failure, as reported by ssh.")),
        event(ASKS, "Sent when ssh needs input to connect, such as a password.", of()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_machine_is_tried_less_and_less_and_not_at_all_once_it_refused() {
        let now = Instant::now();
        let mut trying = Trying::new(now, "the connection was closed".into());
        let mut pauses = vec![trying.due.unwrap() - now];
        for _ in 0..8 {
            trying.failed(now, "Connection timed out".into());
            pauses.push(trying.due.unwrap() - now);
        }
        assert_eq!(pauses.iter().map(Duration::as_secs).collect::<Vec<_>>(), [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        trying.failed(now, "me@host: Permission denied (publickey,password).".into());
        assert_eq!(trying.due, None);
    }

    #[test]
    fn a_name_is_never_an_option_and_never_two_words() {
        for good in ["laptop", "me@host.example", "ssh://me@host:22", "ssh://me@[2001:db8::1]:22", "::1", "[::1]", "me@fe80::1%eth0", r"CORP\me@host", "me@corp.example@host", "ssh://me%40corp.example@host", "日本"] {
            assert_eq!(checked(good).unwrap(), good);
        }
        for bad in ["", "-oProxyCommand=x", "a b", "a\nb", "me@", "me@-oProxyCommand=x", "-l@host", "ssh://-oProxyCommand=x", "ssh://"] {
            assert!(checked(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_name_has_nothing_in_it_that_a_shell_would_run() {
        for c in OF_SHELLS.chars() {
            for bad in [format!("a{c}b"), format!("a{c}b@host"), format!("me@a{c}b"), format!("ssh://a%{:02X}b@host", c as u32), format!("ssh://me@a{c}b:22")] {
                assert!(checked(&bad).is_err(), "{bad:?}");
            }
        }
        for bad in ["$HOME", "me@$HOME", r"a\b", r"me@a\b", r"me\@host", "ssh://me%0a@host", "ssh://%2DoProxyCommand=x@host"] {
            assert!(checked(bad).is_err(), "{bad:?}");
        }
    }
}
