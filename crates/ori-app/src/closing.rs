//! Closing for the person: a question first if something still runs, and a while after
//! it in which what was closed comes back as it was, its programs never having stopped.

use crate::app::App;
use crate::commands::{act, Declared, Ends, Outcome};
use crate::console::Console;
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::installed;
use crate::marks;
use crate::quoting;
use crate::screen::Next;
use crate::settings::{Ask, OnClose};
use crate::tmux::Tie;
use crate::workspace::naming_pane;
use anyhow::{Context, Result, anyhow, bail};
use ori_core::{Effect, Schema, Values};
use ori_mux::{Closed, ContentId, GroupId, Part, Refusal, Tab, TabId, WindowId};
use ori_pty::Spec;
use ori_vt::Terminal;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use winit::event_loop::ActiveEventLoop;

/// How many closings can be taken back. An older one is forgotten.
const MOST: usize = 20;

/// Said instead of a restart. The first is for a pane whose program has ended.
pub const STUCK: &str = "Could not start the program again: {why}. Press Enter to try again or Ctrl+D to close the pane.";
const OF_TMUX: &str = "Could not restart this pane because it belongs to a tmux session. Restart it from inside tmux.";
const GOES_ON: &str = "Could not restart this pane: {why}. The current program is still running.";

/// One closing that can be taken back.
struct Shut {
    /// In the order in which it went. Several tabs are closed one by one.
    closed: Vec<Closed>,
    /// Of several tabs the one that was used last.
    last: Option<TabId>,
    /// Until when its programs go on. After that they are started anew.
    until: Option<Instant>,
    again: HashMap<ContentId, Again>,
}

/// What a pane is started with again.
struct Again {
    command: Vec<String>,
    directory: Option<PathBuf>,
    profile: Option<String>,
    host: Option<String>,
}

impl Shut {
    /// The programs that still go on.
    fn alive(&self) -> impl Iterator<Item = ContentId> {
        self.until.into_iter().flat_map(|_| self.closed.iter().flat_map(Closed::panes).map(|p| p.content))
    }
}

#[derive(Default)]
pub struct Shuts {
    /// What was closed and can be brought back, the last at the end.
    all: Vec<Shut>,
    /// Whether the person ends the app, and was asked whatever there was to ask.
    pub quits: bool,
}

impl Shuts {
    fn add(&mut self, shut: Shut) {
        self.all.push(shut);
        if self.all.len() > MOST {
            self.all.remove(0);
        }
    }

    pub fn alive(&self) -> impl Iterator<Item = ContentId> {
        self.all.iter().flat_map(Shut::alive)
    }

    /// What was closed and still has its programs, with the tab of each that was used last.
    pub fn going_on(&self) -> impl Iterator<Item = (&[Closed], Option<TabId>)> {
        self.all.iter().filter(|s| s.until.is_some()).map(|s| (&s.closed[..], s.last))
    }

    /// When programs of something closed end next.
    pub fn due(&self) -> Option<Instant> {
        self.all.iter().filter_map(|s| s.until).min()
    }

    /// The programs whose time is over by now.
    fn end(&mut self, now: Instant) -> Vec<ContentId> {
        let over = self.all.iter_mut().filter(|s| s.until.is_some_and(|u| u <= now));
        over.flat_map(|shut| {
            let ended: Vec<_> = shut.alive().collect();
            shut.until = None;
            ended
        }).collect()
    }
}

/// The question, where these are at work.
fn question(ends: Ends, names: &[String]) -> String {
    match names {
        [] if ends == Ends::Program => "Restart this pane?".into(),
        [one, ..] if ends == Ends::Program => format!("Stop \"{}\" and restart this pane? Unsaved work will be lost.", short(one, 30)),
        [one] => format!("Close while {} is still running?", short(one, 40)),
        [one, other] => format!("Close while {} and {} are still running?", short(one, 20), short(other, 20)),
        [one, rest @ ..] => format!("Close while {} and {} more are still running?", short(one, 30), rest.len()),
        [] => "Do you want to close?".into(),
    }
}

/// A command as a question has room for it. It may be what a program on another machine says that
/// it is, and must not turn around the words that follow it.
fn short(command: &str, most: usize) -> String {
    let line: String = command.trim().lines().next().unwrap_or_default().chars().filter(|c| !ori_vt::unseen::is_unseen(*c)).collect();
    match line.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line,
    }
}

/// For a program of which nobody can say more.
const NAMELESS: &str = "a program";

/// Shells that edit their line themselves, and so read single keys at each prompt. Others read
/// whole lines there too, as dash does and ksh may, and cannot be told from those at work.
const EDITORS: [&str; 4] = ["bash", "zsh", "tcsh", "fish"];

/// What is at work where tmux has no part in it.
fn at_work(console: &Console) -> Option<String> {
    let typed = || {
        let name = |t: &Terminal| marks::running(t).map_or_else(|| NAMELESS.into(), |c| c.trim().into());
        console.pane.with(|t| (t.runs_command() && console.pane.ended.is_none()).then(|| name(t)))
    };
    console.pane.running().filter(|_| !installed::waits(console)).or_else(typed).or_else(|| is_busy_unmarked(console).then(|| NAMELESS.into()))
}

/// Whether a shell that tells nothing runs a loop of its own. The bash of macOS is too old to tell,
/// and one that was started with a file of settings is left as it is.
fn is_busy_unmarked(console: &Console) -> bool {
    let tells = |t: &Terminal| t.is_typed_at() || marks::ran(t, t.grid().numbers().end).next().is_some();
    // It gives its answer only where whole lines are read.
    let reads_lines = || console.pane.hides().is_some();
    let edits = || console.pane.pid().and_then(quoting::in_front).is_some_and(|name| EDITORS.contains(&name.as_str()));
    console.pane.ended.is_none() && !console.pane.with(tells) && reads_lines() && edits()
}

impl App {
    /// The programs that would end with it.
    fn would_end(&self, at: usize, ends: Ends, given: &Values) -> Option<Vec<ContentId>> {
        let all = |part: &dyn Fn(&ori_mux::Pane, &ori_mux::Spot) -> bool| Some(self.session.panes().filter(|(p, s)| part(p, s)).map(|(p, _)| p.content).collect());
        let named = |name: &str| given.get(name).and_then(Value::as_u64);
        match ends {
            Ends::App => all(&|_, _| true),
            Ends::Window => all(&|_, s| s.window == self.windows[at].id),
            Ends::Tab => {
                let tabs = self.tabs_meant(at, given).ok()?;
                all(&|_, s| tabs.contains(&s.tab))
            }
            Ends::Group => {
                let group = named("group").map(GroupId).or_else(|| self.session.window(self.windows[at].id)?.active().group())?;
                let tabs: Vec<_> = self.session.home_of(group)?.members(group).iter().map(Tab::id).collect();
                all(&|_, s| tabs.contains(&s.tab))
            }
            Ends::Pane | Ends::Program => {
                let pane = named("pane").or_else(|| Some(self.current(at)?.0))?;
                all(&|p, _| p.id.0 == pane)
            }
        }
    }

    /// Whether the app ends once these are gone. Panes of tmux go with the one it was started in.
    pub fn are_the_last(&self, going: impl Fn(ContentId) -> bool) -> bool {
        let goes = |c: ContentId| going(c) || matches!(self.consoles.get(&c).and_then(|c| c.tmux.as_ref()), Some(Tie::Pane { gateway, .. }) if going(*gateway));
        !self.dropdown.stays() && self.session.panes().all(|(p, _)| goes(p.content))
    }

    /// Ends the app for a person who sees no window of it. The quick terminal may be hidden, and
    /// comes up if there is something to ask.
    pub fn quit_unseen(&mut self, event_loop: &ActiveEventLoop) {
        let now = &self.settings.now;
        let ends = self.session.panes().any(|(p, _)| self.running(p.content).is_some() && !(now.on_close == OnClose::Leave && self.can_go_on(p.content)));
        let asks = self.settings.waits() || now.ask == Ask::Always && !self.session.windows().is_empty() || now.ask == Ask::Running && ends;
        if asks {
            let shown = self.show_dropdown(event_loop);
            self.note(shown);
            if let Some(at) = self.windows.iter().position(|w| self.dropdown.is(w.id)) {
                return self.command(event_loop, at, "app.quit", Values::new());
            }
        }
        let result = self.quit(event_loop);
        self.note(result);
    }

    /// Asks first if the person might lose something by a command. False if there is
    /// nothing to ask.
    pub fn asks_first(&mut self, at: usize, command: &str, given: &Values) -> bool {
        let ask = self.settings.now.ask;
        let next = || Next::Run(command.into(), given.clone());
        // It ends no program, but the app, if these are its last windows.
        if command == "window.leave" {
            let (all, own) = (given.get("all") == Some(&json!(true)), self.windows[at].id);
            let goes = |c| all || self.session.showing(c).is_some_and(|(_, spot)| spot.window == own);
            return self.are_the_last(goes) && self.asks_for_unsaved(at, next());
        }
        let Some(ends) = self.registry.command(command).ok().and_then(|c| c.handler.traits().ends) else { return false };
        let Some(programs) = self.would_end(at, ends, given) else { return false };
        // One of tmux is refused, whatever the answer would be.
        if ends == Ends::Program && programs.iter().any(|c| self.consoles.get(c).is_none_or(|c| c.tmux.is_some())) {
            return false;
        }
        // Changes to the settings that wait would go with the screen they are on, or with the app.
        if self.settings.waits() && ends != Ends::Program {
            let all = ends == Ends::App || self.are_the_last(|c| programs.contains(&c));
            let asks = if all { self.asks_for_unsaved(at, next()) } else { self.asks_to_leave(at, Some((command.into(), given.clone()))) };
            if asks {
                return true;
            }
        }
        if ask == Ask::Never {
            return false;
        }
        let goes_on = self.settings.now.on_close == OnClose::Leave && matches!(ends, Ends::App | Ends::Window);
        // With its window tmux is only let go of.
        let of_tmux = |c: &ContentId| self.consoles.get(c).is_some_and(|c| c.tmux.is_some());
        let stays = |c: &ContentId| matches!(ends, Ends::App | Ends::Window) && of_tmux(c) || goes_on && self.can_go_on(*c);
        // What another pane shows as well goes on there, and of two that close one is enough to say.
        let last = |c: &ContentId| {
            let same = self.showing_same(*c);
            same.iter().all(|(other, _)| programs.contains(other)) && same.first().is_none_or(|(first, _)| first == c)
        };
        let names: Vec<_> = programs.iter().filter(|c| !stays(c) && last(c)).filter_map(|c| self.running(*c)).collect();
        if names.is_empty() && ask == Ask::Running {
            return false;
        }
        let item = |title: &str, choice| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice };
        let yes = match ends {
            Ends::App => "Quit and stop programs",
            Ends::Program => "Stop and restart pane",
            _ => "Close and stop",
        };
        let mut items = vec![item(yes, Choice::Sure(command.into(), given.clone())), item("Cancel", Choice::Value(Value::Null))];
        let may_leave = matches!(ends, Ends::App | Ends::Window) && programs.iter().any(|c| self.can_go_on(*c));
        if !names.is_empty() && !goes_on && may_leave {
            let all = Values::from_iter([("all".to_string(), json!(ends == Ends::App))]);
            let mut leave = item("Keep running in background", Choice::Sure("window.leave".into(), all));
            leave.detail = "Programs return next time you open the app".into();
            items.insert(1, leave);
        }
        self.open_overlay(at, Open::list(Picker::question(question(ends, &names), items)), None);
        true
    }

    /// What is at work in a pane, by name. A loop is run by the shell itself, which then
    /// looks as if it waited, but shells of which we hear tell when they begin.
    pub fn running(&self, content: ContentId) -> Option<String> {
        let console = self.consoles.get(&content)?;
        match &console.tmux {
            Some(Tie::Gateway { .. }) => None,
            Some(Tie::Pane { runs, .. }) => runs.clone(),
            None => at_work(console),
        }
    }

    /// Whether it can run without a window.
    pub fn can_go_on(&self, content: ContentId) -> bool {
        self.consoles.get(&content).is_some_and(|c| c.pane.number().is_some())
    }

    /// Shells that only wait are nothing to keep: they come back as they were anyway. `goes` says
    /// which windows close now, as a program that another one goes on showing needs no keeping.
    fn is_to_be_left(&self, window: WindowId, goes: impl Fn(WindowId) -> bool) -> bool {
        let mut panes = self.session.panes().filter(|(_, s)| s.window == window);
        let closing = |c: ContentId| self.session.showing(c).is_some_and(|(_, spot)| goes(spot.window));
        let runs = |c: ContentId| self.showing_same(c).iter().any(|(same, _)| self.running(*same).is_some());
        panes.any(|(p, _)| self.can_go_on(p.content) && !self.is_shown_beside(p.content, closing) && runs(p.content))
    }

    /// Closes a window as the person has it: what runs there ends or goes on.
    pub fn close_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) -> Result<()> {
        if self.settings.now.on_close == OnClose::Leave && self.is_to_be_left(id, |w| w == id) {
            return self.leave_window(event_loop, id);
        }
        self.shut_window(event_loop, id)
    }

    /// Ends the app, and before that leaves what is to go on.
    pub fn quit(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        self.leave_every_tmux();
        if self.settings.now.on_close == OnClose::Leave {
            // All of them go. Each that shows a program leaves it, as one that only closed would end it
            // after the others have left.
            let left: Vec<_> = self.session.windows().iter().map(|w| w.id()).filter(|w| self.is_to_be_left(*w, |_| true)).collect();
            self.shut.quits = true;
            let done = left.into_iter().try_for_each(|w| self.leave_window(event_loop, w));
            self.shut.quits = false;
            done?;
        }
        event_loop.exit();
        Ok(())
    }

    /// Closes a part, which can be brought back.
    pub fn shut(&mut self, event_loop: &ActiveEventLoop, part: Part) -> Result<()> {
        if self.shut_tmux(part) {
            return Ok(());
        }
        self.closes();
        let (closed, _) = self.session.take_out(part)?;
        self.keep(event_loop, vec![closed], None);
        Ok(())
    }

    /// Closes all tabs of a group. They come back together, and the group with them.
    pub fn shut_group(&mut self, event_loop: &ActiveEventLoop, group: GroupId) -> Result<()> {
        let home = self.session.home_of(group).context(Refusal::NoSuchGroup)?;
        let tabs = home.members(group).iter().map(Tab::id).collect();
        self.shut_tabs(event_loop, tabs)
    }

    /// Closes tabs, which come back together.
    pub fn shut_tabs(&mut self, event_loop: &ActiveEventLoop, mut tabs: Vec<TabId>) -> Result<()> {
        // Those of tmux go once it says so.
        tabs.retain(|tab| !self.shut_tmux(Part::Tab(*tab)));
        // One that spoke with tmux may have taken others along.
        tabs.retain(|tab| self.session.tab(*tab).is_some());
        if tabs.is_empty() {
            self.settle(event_loop);
            return Ok(());
        }
        let last = self.session.windows().iter().flat_map(|w| w.recent()).copied().find(|t| tabs.contains(t));
        self.closes();
        let closed = self.session.take_out_tabs(&tabs)?;
        // A window, or a tab alone, knows itself what was used last.
        let last = last.filter(|_| closed.len() > 1);
        self.keep(event_loop, closed, last);
        Ok(())
    }

    pub fn shut_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) -> Result<()> {
        self.leave_tmux_of(id);
        if self.session.window(id).is_none() {
            // It had nothing else.
            self.settle(event_loop);
            return Ok(());
        }
        self.closes();
        let (closed, _) = self.session.take_out_window(id)?;
        self.keep(event_loop, vec![closed], None);
        Ok(())
    }

    /// Has what was taken out wait for whoever wants it back. `last` is the tab used last, if there
    /// were several.
    pub fn keep(&mut self, event_loop: &ActiveEventLoop, closed: Vec<Closed>, last: Option<TabId>) {
        let again = |content: ContentId| {
            if let Some(was) = self.asleep.get(&content) {
                return Some((content, Again { command: Vec::new(), directory: was.directory.clone(), profile: was.profile.clone(), host: was.host.clone() }));
            }
            let console = self.consoles.get(&content)?;
            let beside = self.beside(content);
            Some((content, Again { command: if self.edited.is_in(content) { Vec::new() } else { console.command.clone() }, directory: beside.directory, profile: console.profile.clone(), host: beside.host }))
        };
        let again = closed.iter().flat_map(Closed::panes).filter_map(|p| again(p.content)).collect();
        // What nobody sees has no say in the size of a shell that others show.
        closed.iter().flat_map(Closed::panes).filter_map(|p| self.consoles.get(&p.content)).filter(|c| c.pane.common().is_some()).for_each(|c| c.pane.set_aside(true));
        let length = self.settings.now.keep_closed;
        let until = (length > Duration::ZERO).then(|| Instant::now() + length);
        self.shut.add(Shut { closed, last, until, again });
        self.settle(event_loop);
        // After a crash it must not stand there again.
        self.arranged();
    }

    /// Ends the programs of what was closed long enough ago.
    pub fn end_closed(&mut self) {
        let mut gone = false;
        for content in self.shut.end(Instant::now()) {
            gone |= self.consoles.remove(&content).is_some();
            self.edited.tidy(|c| c != content);
        }
        if gone {
            self.host.let_go();
        }
    }

    /// Closes the pane that only waited for the answer to a question, as it would have gone without.
    /// `killed` says whether the system ended its program.
    pub fn close_answered(&mut self, event_loop: &ActiveEventLoop, content: ContentId, killed: bool) {
        // It may have been closed or started again meanwhile.
        if self.session.showing(content).is_some() {
            self.shell_ends(killed);
            self.close_ended(event_loop, content);
        }
    }

    /// Runs the program of a pane anew, whether the last one has ended or not.
    fn restart(&mut self, event_loop: &ActiveEventLoop, at: usize, given: &Values) -> Result<Outcome> {
        let content = self.pane_meant(at, given)?.content;
        let console = self.console(at, given)?;
        if console.tmux.is_some() {
            bail!(OF_TMUX);
        }
        let stuck = if console.pane.ended.is_some() { STUCK } else { GOES_ON };
        self.run_again(event_loop, content).map_err(|why| anyhow!(stuck.replace("{why}", &format!("{why:#}"))))?;
        Ok(Outcome::DONE)
    }

    /// Brings back what was closed last. Programs that have ended meanwhile start anew
    /// where they were.
    fn reopen(&mut self, event_loop: &ActiveEventLoop) -> Result<Outcome> {
        let Some(Shut { mut closed, last, again, .. }) = self.shut.all.pop() else { return Ok(Outcome::DONE) };
        let (before, consoles, mut opened) = (self.session.clone(), &self.consoles, self.opened);
        let (mut anew, mut back) = (Vec::new(), Vec::new());
        let mut renewed = |content| {
            if consoles.contains_key(&content) {
                back.push(content);
                return content;
            }
            // Late news of the old one must not reach the new one.
            opened += 1;
            anew.push((content, ContentId(opened)));
            ContentId(opened)
        };
        closed.iter_mut().for_each(|c| c.replace(&mut renewed));
        self.opened = opened;
        // What went last comes first, as each knows its place from when the ones before it were gone.
        let returned = closed.into_iter().rev().try_for_each(|c| self.session.bring_back(c).map(drop));
        let returned = returned.and_then(|()| last.map_or(Ok(()), |tab| self.session.focus_tab(tab).map(drop)));
        let result = returned.map_err(anyhow::Error::from).and_then(|()| {
            self.make_windows(event_loop)?;
            anew.iter().try_for_each(|(old, new)| {
                let was = again.get(old).context("Could not reopen: the app lost track of what ran in one of the closed panes. Open a new tab or pane instead.")?;
                let pane = self.session.showing(*new).context("the pane has no place")?.0.id;
                let spec = Spec { command: was.command.clone(), directory: was.directory.clone().filter(|d| was.host.is_some() || d.is_dir()), host: was.host.clone(), ..self.options.spec.clone() };
                let spec = self.profiled(spec, was.profile.as_deref());
                self.bring_up(event_loop, *new, pane, &(&spec).into(), was.profile.clone())
            })
        });
        if result.is_err() {
            self.session = before;
        } else {
            back.iter().filter_map(|c| self.consoles.get(c)).for_each(|c| c.pane.set_aside(false));
        }
        self.settle(event_loop);
        result.map(|()| Outcome::DONE)
    }
}

pub fn commands() -> Vec<Declared> {
    vec![
        act("tab.reopen", "Reopen closed tab, pane, or window", "Tabs", Effect::Risks, Schema::default(), |app, event_loop, _, _| app.reopen(event_loop)).anywhere(),
        act("pane.restart", "Restart pane", "Panes", Effect::Risks, naming_pane(Schema::default()), |app, event_loop, at, given| app.restart(event_loop, at, given)).ends(Ends::Program),
    ]
}

#[cfg(test)]
mod tests {
    use super::{Ends, question, short};

    #[test]
    fn a_long_command_is_cut_to_fit_the_question() {
        assert_eq!((short(" make\ntest ", 9), short("", 9)), ("make".into(), String::new()));
        assert_eq!(short(&"é".repeat(41), 40), format!("{}…", "é".repeat(40)));
    }

    #[test]
    fn the_question_names_what_runs() {
        let names = |n: &[&str]| question(Ends::Pane, &n.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(names(&["vim"]), "Close while vim is still running?");
        assert_eq!(names(&["vim", "cargo"]), "Close while vim and cargo are still running?");
        assert_eq!(names(&["vim", "cargo", "ssh"]), "Close while vim and 2 more are still running?");
        assert_eq!(question(Ends::Program, &["vim".into()]), "Stop \"vim\" and restart this pane? Unsaved work will be lost.");
        assert_eq!(question(Ends::Program, &["v\u{202e}i\u{200b}m\u{2066}".into()]), question(Ends::Program, &["vim".into()]));
        assert_eq!(question(Ends::Program, &[]), "Restart this pane?");
    }

    #[cfg(unix)]
    mod shells {
        use crate::closing::at_work;
        use crate::console::{Console, Site};
        use crate::pane::{Begin, Rules};
        use crate::quoting::in_front;
        use crate::theme::Theme;
        use ori_mux::Rect;
        use ori_render::text::Cells;
        use std::path::{Path, PathBuf};
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        struct Folder(PathBuf);

        impl Drop for Folder {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        fn until(what: &str, holds: impl Fn() -> bool) {
            let begun = Instant::now();
            while !holds() {
                assert!(begun.elapsed() < Duration::from_secs(60), "{what} never came");
                std::thread::yield_now();
            }
        }

        /// Runs a shell to which nobody has said how to tell of its commands. None if there is no
        /// such shell here.
        fn start(name: &str, command: &[&str]) -> Option<(Console, Folder)> {
            if !["/bin", "/usr/bin"].iter().any(|d| Path::new(d).join(command[0]).exists()) {
                eprintln!("there is no {} here", command[0]);
                return None;
            }
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/closing-{name}-{}-{}", command[0], std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            let folder = Folder(path.canonicalize().unwrap());
            let spec = ori_pty::Spec { command: command.iter().map(|w| w.to_string()).collect(), directory: Some(folder.0.clone()), ..Default::default() };
            let cells = Cells { size: 16.0, width: 10, height: 20, baseline: 15, light: 1, underline: 17, under: 1, strike: 10 };
            let site = Site { area: Rect { x: 0, y: 0, width: 800, height: 480 }, padding: 0, beside: 0, centered: false, cells, given: None, past: (0, 0) };
            let console = Console::spawn(&ori_pty::Own, &Begin::from(&spec), site, Rules { scrollback: 100, ..Rules::default() }, &Arc::new(Theme::built_in()), |_| ()).unwrap();
            until(command[0], || console.pane.pid().and_then(in_front).as_deref() == Some(command[0]));
            Some((console, folder))
        }

        /// Has it run a loop in which it starts no other program, and waits until that is under way.
        fn run_loop(console: &Console, folder: &Folder, line: &str) {
            assert!(console.pane.give(line.into(), false).is_ok());
            until("the loop", || folder.0.join("ran").exists());
        }

        const LOOP: &str = "while true; do echo x >ran; done\r";

        #[test]
        fn a_loop_in_a_shell_that_tells_nothing_is_at_work_and_its_prompt_is_not() {
            for (command, line) in [
                (&["bash", "--norc", "-i"][..], LOOP),
                (&["zsh", "-f", "-i"], LOOP),
                (&["tcsh", "-f", "-i"], "while (1)\recho x >ran\rend\r"),
                (&["fish", "--no-config", "-i"], "while true; echo x >ran; end\r"),
            ] {
                let Some((console, folder)) = start("untold", command) else { continue };
                let waits = || until("a prompt", || console.pane.hides().is_none());
                waits();
                assert_eq!(at_work(&console), None, "{command:?} at its first prompt");
                run_loop(&console, &folder, line);
                assert_eq!(at_work(&console).as_deref(), Some("a program"), "{command:?}");
                assert!(console.pane.give(b"\x03".to_vec(), false).is_ok());
                waits();
                assert_eq!(at_work(&console), None, "{command:?} at its prompt again");
            }
        }

        #[test]
        fn a_shell_that_always_reads_whole_lines_is_never_taken_to_be_at_work() {
            let Some((console, folder)) = start("lines", &["dash", "-i"]) else { return };
            assert!(console.pane.hides().is_some());
            assert_eq!(at_work(&console), None);
            run_loop(&console, &folder, LOOP);
            assert_eq!(at_work(&console), None);
        }

        #[test]
        fn a_shell_that_tells_of_its_prompts_is_believed() {
            let Some((console, folder)) = start("told", &["bash", "--norc", "-i"]) else { return };
            until("a prompt", || console.pane.hides().is_none());
            let tells = |mark: &str| console.pane.tell(|t| t.advance(format!("\x1b]133;{mark}\x07").as_bytes()));
            tells("A");
            tells("B");
            run_loop(&console, &folder, LOOP);
            assert_eq!(at_work(&console), None);
            tells("C");
            assert!(at_work(&console).is_some());
        }
    }
}
