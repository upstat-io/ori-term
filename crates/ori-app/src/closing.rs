//! Closing for the person: a question first if something still runs, and a while after
//! it in which what was closed comes back as it was, its programs never having stopped.

use crate::app::App;
use crate::commands::{act, Declared, Ends, Outcome};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::installed;
use crate::marks;
use crate::settings::{Ask, OnClose};
use crate::tmux::Tie;
use anyhow::{Context, Result};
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

/// What was closed and can be brought back, the last at the end.
#[derive(Default)]
pub struct Shuts(Vec<Shut>);

impl Shuts {
    fn add(&mut self, shut: Shut) {
        self.0.push(shut);
        if self.0.len() > MOST {
            self.0.remove(0);
        }
    }

    pub fn alive(&self) -> impl Iterator<Item = ContentId> {
        self.0.iter().flat_map(Shut::alive)
    }

    /// When programs of something closed end next.
    pub fn due(&self) -> Option<Instant> {
        self.0.iter().filter_map(|s| s.until).min()
    }

    /// The programs whose time is over by now.
    fn end(&mut self, now: Instant) -> Vec<ContentId> {
        let over = self.0.iter_mut().filter(|s| s.until.is_some_and(|u| u <= now));
        over.flat_map(|shut| {
            let ended: Vec<_> = shut.alive().collect();
            shut.until = None;
            ended
        }).collect()
    }
}

/// The question, where these are at work.
fn question(names: &[String]) -> String {
    match names {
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
            Ends::Pane => {
                let pane = named("pane").or_else(|| Some(self.current(at)?.0))?;
                all(&|p, _| p.id.0 == pane)
            }
        }
    }

    /// Asks first if the person might lose something by a command. False if there is
    /// nothing to ask.
    pub fn asks_first(&mut self, at: usize, command: &str, given: &Values) -> bool {
        let ask = self.settings.now.ask;
        let Some(ends) = self.registry.command(command).ok().and_then(|c| c.handler.traits().ends) else { return false };
        let Some(programs) = self.would_end(at, ends, given).filter(|_| ask != Ask::Never) else { return false };
        let goes_on = self.settings.now.on_close == OnClose::Leave && matches!(ends, Ends::App | Ends::Window);
        // With its window tmux is only let go of.
        let of_tmux = |c: &ContentId| self.consoles.get(c).is_some_and(|c| c.tmux.is_some());
        let stays = |c: &ContentId| matches!(ends, Ends::App | Ends::Window) && of_tmux(c) || goes_on && self.can_go_on(*c);
        let names: Vec<_> = programs.iter().filter(|c| !stays(c)).filter_map(|c| self.running(*c)).collect();
        if names.is_empty() && ask == Ask::Running {
            return false;
        }
        let item = |title: &str, choice| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice };
        let yes = if ends == Ends::App { "Quit and stop programs" } else { "Close and stop" };
        let mut items = vec![item(yes, Choice::Sure(command.into(), given.clone())), item("Cancel", Choice::Value(Value::Null))];
        let may_leave = matches!(ends, Ends::App | Ends::Window) && programs.iter().any(|c| self.can_go_on(*c));
        if !names.is_empty() && !goes_on && may_leave {
            let all = Values::from_iter([("all".to_string(), json!(ends == Ends::App))]);
            let mut leave = item("Keep running in background", Choice::Sure("window.leave".into(), all));
            leave.detail = "Programs return next time you open the app".into();
            items.insert(1, leave);
        }
        self.open_overlay(at, Open::list(Picker::question(question(&names), items)), None);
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

    /// Shells that only wait are nothing to keep: they come back as they were anyway.
    fn is_to_be_left(&self, window: WindowId) -> bool {
        let mut panes = self.session.panes().filter(|(_, s)| s.window == window);
        panes.any(|(p, _)| self.can_go_on(p.content) && self.running(p.content).is_some())
    }

    /// Closes a window as the person has it: what runs there ends or goes on.
    pub fn close_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) -> Result<()> {
        if self.settings.now.on_close == OnClose::Leave && self.is_to_be_left(id) {
            return self.leave_window(event_loop, id);
        }
        self.shut_window(event_loop, id)
    }

    /// Ends the app, and before that leaves what is to go on.
    pub fn quit(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        self.leave_every_tmux();
        if self.settings.now.on_close == OnClose::Leave {
            let left: Vec<_> = self.session.windows().iter().map(|w| w.id()).filter(|w| self.is_to_be_left(*w)).collect();
            left.into_iter().try_for_each(|w| self.leave_window(event_loop, w))?;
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
        let length = self.settings.now.keep_closed;
        let until = (length > Duration::ZERO).then(|| Instant::now() + length);
        self.shut.add(Shut { closed, until, again });
        self.settle(event_loop);
    }

    /// Ends the programs of what was closed long enough ago.
    pub fn end_closed(&mut self) {
        for content in self.shut.end(Instant::now()) {
            self.consoles.remove(&content);
            self.edited.tidy(|c| c != content);
        }
    }

    /// Brings back what was closed last. Programs that have ended meanwhile start anew
    /// where they were.
    fn reopen(&mut self, event_loop: &ActiveEventLoop) -> Result<Outcome> {
        let Some(Shut { mut closed, again, .. }) = self.shut.0.pop() else { return Ok(Outcome::DONE) };
        let (before, consoles, mut opened) = (self.session.clone(), &self.consoles, self.opened);
        let mut anew = Vec::new();
        closed.replace(|content| {
            if consoles.contains_key(&content) {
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
        }
        self.settle(event_loop);
        result.map(|()| Outcome::DONE)
    }
}

pub fn commands() -> Vec<Declared> {
    vec![act("tab.reopen", "Reopen closed tab, pane, or window", "Tabs", Effect::Risks, Schema::default(), |app, event_loop, _, _| app.reopen(event_loop)).anywhere()]
}

#[cfg(test)]
mod tests {
    use super::{question, short};

    #[test]
    fn a_long_command_is_cut_to_fit_the_question() {
        assert_eq!((short(" make\ntest ", 9), short("", 9)), ("make".into(), String::new()));
        assert_eq!(short(&"é".repeat(41), 40), format!("{}…", "é".repeat(40)));
    }

    #[test]
    fn the_question_names_what_runs() {
        let names = |n: &[&str]| question(&n.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(names(&["vim"]), "Close while vim is still running?");
        assert_eq!(names(&["vim", "cargo"]), "Close while vim and cargo are still running?");
        assert_eq!(names(&["vim", "cargo", "ssh"]), "Close while vim and 2 more are still running?");
    }
}
