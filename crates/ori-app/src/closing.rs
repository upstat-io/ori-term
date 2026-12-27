//! Closing for the person: a question first if something still runs, and a while after
//! it in which what was closed comes back as it was, its programs never having stopped.

use crate::app::App;
use crate::commands::{act, Declared, Ends, Outcome};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::installed;
use crate::marks;
use crate::screen::Next;
use crate::settings::{Ask, OnClose};
use crate::tmux::Tie;
use crate::workspace::naming_pane;
use anyhow::{Context, Result, anyhow, bail};
use ori_core::{Effect, Schema, Values};
use ori_mux::{Closed, ContentId, Part, WindowId};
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
    closed: Closed,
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
        self.until.into_iter().flat_map(|_| self.closed.panes().map(|p| p.content))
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

/// A command as a question has room for it.
fn short(command: &str, most: usize) -> String {
    let line = command.trim().lines().next().unwrap_or_default();
    match line.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", line[..end].trim_end()),
        None => line.into(),
    }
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
                let tab = named("tab").or_else(|| Some(self.session.window(self.windows[at].id)?.active().id().0))?;
                all(&|_, s| s.tab.0 == tab)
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
            Some(Tie::Gateway { .. }) => return None,
            Some(Tie::Pane { runs, .. }) => return runs.clone(),
            None => {}
        }
        let typed = || {
            let name = |t: &Terminal| marks::running(t).map_or_else(|| "a program".into(), |c| c.trim().into());
            console.pane.with(|t| (t.runs_command() && console.pane.ended.is_none()).then(|| name(t)))
        };
        console.pane.running().filter(|_| !installed::waits(console)).or_else(typed)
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
        self.keep(event_loop, closed);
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
        self.keep(event_loop, closed);
        Ok(())
    }

    fn keep(&mut self, event_loop: &ActiveEventLoop, closed: Closed) {
        let again = |content: ContentId| {
            if let Some(was) = self.asleep.get(&content) {
                return Some((content, Again { command: Vec::new(), directory: was.directory.clone(), profile: was.profile.clone(), host: was.host.clone() }));
            }
            let console = self.consoles.get(&content)?;
            let beside = self.beside(content);
            Some((content, Again { command: if self.edited.is_in(content) { Vec::new() } else { console.command.clone() }, directory: beside.directory, profile: console.profile.clone(), host: beside.host }))
        };
        let again = closed.panes().filter_map(|p| again(p.content)).collect();
        // What nobody sees has no say in the size of a shell that others show.
        closed.panes().filter_map(|p| self.consoles.get(&p.content)).filter(|c| c.pane.common().is_some()).for_each(|c| c.pane.set_aside(true));
        let length = self.settings.now.keep_closed;
        let until = (length > Duration::ZERO).then(|| Instant::now() + length);
        self.shut.add(Shut { closed, until, again });
        self.settle(event_loop);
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
        let Some(Shut { mut closed, again, .. }) = self.shut.all.pop() else { return Ok(Outcome::DONE) };
        let (before, consoles, mut opened) = (self.session.clone(), &self.consoles, self.opened);
        let (mut anew, mut back) = (Vec::new(), Vec::new());
        closed.replace(|content| {
            if consoles.contains_key(&content) {
                back.push(content);
                return content;
            }
            // Late news of the old one must not reach the new one.
            opened += 1;
            anew.push((content, ContentId(opened)));
            ContentId(opened)
        });
        self.opened = opened;
        let result = self.session.bring_back(closed).map_err(anyhow::Error::from).and_then(|_| {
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
        assert_eq!(question(Ends::Program, &[]), "Restart this pane?");
    }
}
