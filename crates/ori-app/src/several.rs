//! A shell that several panes show at once, and panes that take no typing.
//!
//! Each of them has a terminal of its own, so that scrolling, selecting and searching are its
//! own too. Only the size is that of the shell: of the pane that was typed in last. One of them
//! at a time answers programs and does what they want of the desktop, which the owner of the
//! shell decides.

use crate::app::App;
use crate::chrome::Sign;
use crate::commands::{Declared, Outcome, act};
use crate::pane::Begin;
use crate::workspace::naming_pane;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{ContentId, Place, SavedTab, Spot, TabId, WindowId};
use ori_pty::Spec;
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

const REFUSED: &str = "Cannot mirror this tab in another window: {why}";

const AGAIN: &str = "tab.show_again";
const WATCH: &str = "pane.watch";

/// What keeps a pane from being shown twice.
#[derive(Debug, Clone, PartialEq)]
enum Hinders {
    Windows,
    Tmux,
    Host(String),
    Asleep,
    Ended,
    /// Its program ends with the app, as nobody else has it.
    Own,
}

impl Hinders {
    fn told(&self) -> String {
        match self {
            Self::Windows => "this is not supported on Windows yet".into(),
            Self::Tmux => "a pane is in a tmux session. Attach to it again with tmux.".into(),
            Self::Host(name) => format!("a shell runs on remote host {name}. For now, only shells on this computer work."),
            Self::Asleep => "a restored pane has not started its shell yet. Select that pane to start the shell.".into(),
            Self::Ended => "the program in a pane has ended".into(),
            Self::Own => "background sessions are off or did not start for this tab. Make sure `app.outlive` is on, then open a new tab.".into(),
        }
    }
}

/// What the status bar says of a pane that so many show. `size` is that of the shell, and `room`
/// what the pane has room for.
fn says(watches: bool, count: usize, size: (u16, u16), room: (u16, u16)) -> Option<String> {
    if watches {
        return Some("Read-only pane".into());
    }
    if count < 2 {
        return None;
    }
    let ((columns, rows), whole) = (size, size.0 <= room.0 && size.1 <= room.1);
    Some(if whole { format!("Mirrored ({count} panes)") } else { format!("Shell {columns}x{rows}, following cursor") })
}

impl App {
    /// The panes that show the program of this one, with this one. A closed one that can still be
    /// brought back is none of them.
    pub fn showing_same(&self, content: ContentId) -> Vec<(ContentId, Spot)> {
        let number = self.consoles.get(&content).filter(|c| c.pane.common().is_some()).and_then(|c| c.pane.number());
        let same = |other: ContentId| other == content || number.is_some() && self.is_here(other, number);
        self.session.panes().filter(|(p, _)| same(p.content)).map(|(p, spot)| (p.content, spot)).collect()
    }

    /// Whether a pane has this program of this machine. Others number their own.
    fn is_here(&self, content: ContentId, number: Option<u64>) -> bool {
        self.hosts.of(content).is_none() && self.consoles.get(&content).is_some_and(|c| c.pane.number() == number)
    }

    /// Whether any pane has it, be it one that is closed for a while.
    pub fn has_program(&self, number: u64) -> bool {
        self.consoles.keys().any(|c| self.is_here(*c, Some(number)))
    }

    /// Whether its program is shown elsewhere too, so that closing these ends nothing.
    pub fn is_shown_beside(&self, content: ContentId, closing: impl Fn(ContentId) -> bool) -> bool {
        self.showing_same(content).iter().any(|(other, _)| !closing(*other))
    }

    fn hinders(&self, content: ContentId) -> Option<Hinders> {
        if cfg!(windows) {
            return Some(Hinders::Windows);
        }
        if let Some(host) = self.hosts.of(content) {
            return Some(Hinders::Host(host.into()));
        }
        let Some(console) = self.consoles.get(&content) else { return Some(Hinders::Asleep) };
        match console {
            c if c.tmux.is_some() => Some(Hinders::Tmux),
            c if c.pane.ended.is_some() => Some(Hinders::Ended),
            c if c.pane.number().is_none() => Some(Hinders::Own),
            _ => None,
        }
    }

    /// Opens a window with the same programs in the same places. It has all of them or there is
    /// none.
    fn show_again(&mut self, event_loop: &ActiveEventLoop, id: TabId) -> Result<WindowId> {
        let tab = self.session.tab(id).context("The tab was not found. It may have been closed.")?;
        let from = tab.panes().first().and_then(|p| self.session.spot(p.id)).map(|s| s.window);
        if let Some(why) = tab.panes().iter().find_map(|p| self.hinders(p.content)) {
            bail!(REFUSED.replace("{why}", &why.told()));
        }
        let (mut opened, mut pairs) = (self.opened, Vec::new());
        let saved = SavedTab::from(tab).map(|old| {
            opened += 1;
            pairs.push((old, ContentId(opened)));
            ContentId(opened)
        });
        self.opened = opened;
        // Not before all are there does anything change that a person sees.
        let mut consoles = Vec::new();
        for (old, new) in &pairs {
            let console = self.beside_console(*old, *new).map_err(|why| anyhow::anyhow!(REFUSED.replace("{why}", &format!("{why:#}"))))?;
            consoles.push((*new, console));
        }
        let before = self.session.clone();
        self.session.open_saved(saved, Place::NewWindow)?;
        self.consoles.extend(consoles);
        let window = pairs.first().and_then(|(_, new)| self.session.showing(*new)).map(|(_, spot)| spot.window).context("the tab has no window")?;
        if let Some(from) = from {
            self.looks_like(window, from);
        }
        let made = self.make_windows(event_loop);
        if made.is_err() {
            self.session = before;
        }
        self.settle(event_loop);
        made.map(|()| window)
    }

    /// Another pane with the program of one, of which nobody sees anything yet.
    fn beside_console(&mut self, old: ContentId, new: ContentId) -> Result<crate::console::Console> {
        let console = self.consoles.get(&old).context("The pane was not found. It may have been closed.")?;
        let (number, site, steps) = (console.pane.number(), console.site, console.steps);
        let (profile, title) = (console.profile.clone(), console.title().to_string());
        let (directory, variables) = (console.directory.clone(), console.variables.clone());
        let spec = Spec { command: console.command.clone(), directory: console.whereabouts(), inherited: console.inherited.clone(), ..self.options.spec.clone() };
        let spec = self.profiled(spec, profile.as_deref());
        let begin = Begin { left: number, ..Begin::from(&spec) };
        let mut console = self.console_with(new, &begin, crate::console::Site { given: None, ..site }, profile)?;
        console.taken_up(title);
        (console.steps, console.directory, console.variables) = (steps, directory, variables);
        Ok(console)
    }

    pub fn several_sign(&self, window: WindowId) -> Option<Sign> {
        let content = crate::painting::focused(self.session.window(window)?.active())?;
        let console = self.consoles.get(&content)?;
        let watches = console.pane.watches();
        // Nearly always there is nothing to say, and then nobody is counted.
        if !watches && console.pane.common().is_none() {
            return None;
        }
        let count = self.showing_same(content).len();
        let says = says(watches, count, console.size(), console.room())?;
        Some(Sign { says, warns: false, leads: if watches { WATCH } else { AGAIN } })
    }
}

pub fn commands() -> Vec<Declared> {
    let tab = Schema::default().with_default("tab", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the tab to act on. Defaults to the current tab.");
    let on = naming_pane(Schema::default()).with_default("on", Kind::Bool.optional(), Value::Null, "Make the pane read-only so typed keys do nothing. Omit this argument to toggle the current state.");
    vec![
        act(AGAIN, "Open a new window sharing this tab", "Tabs", Effect::Risks, tab, |app, event_loop, at, given: &Values| {
            let window = app.show_again(event_loop, app.tab_meant(at, given)?)?;
            Ok(json!(window.0).into())
        }),
        // It may take away what the person put there to keep keys from a program.
        act(WATCH, "Toggle read-only pane", "Panes", Effect::Risks, on, |app, _, at, given| {
            let console = app.console(at, given)?;
            let on = given["on"].as_bool().unwrap_or(!console.pane.watches());
            console.pane.watch(on);
            app.changed();
            app.tell_where();
            // The pane may be in another window.
            app.windows.iter_mut().for_each(|w| w.refresh());
            Ok::<Outcome, _>(json!(on).into())
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_bar_says_what_matters_most_of_a_shell_in_several_panes() {
        let (size, small) = ((80, 24), (60, 30));
        assert_eq!((says(false, 1, size, size), says(false, 1, size, small)), (None, None));
        assert_eq!(says(false, 3, size, (200, 50)).unwrap(), "Mirrored (3 panes)");
        assert_eq!(says(false, 2, size, small).unwrap(), "Shell 80x24, following cursor");
        // That a key does nothing is what a person wonders about first.
        assert_eq!(says(true, 2, size, small), says(true, 1, size, size));
        assert!(says(true, 1, size, size).is_some());
    }

    #[test]
    fn a_refusal_says_why() {
        for why in [Hinders::Windows, Hinders::Tmux, Hinders::Asleep, Hinders::Ended, Hinders::Own] {
            assert!(!why.told().is_empty() && !why.told().contains('{'), "{why:?}");
        }
        assert!(Hinders::Host("box".into()).told().contains("remote host box"));
    }
}
