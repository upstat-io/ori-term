//! Asks the app that runs to take a start over, and has the app open a tab for one that comes.

use super::{UNTYPED, Asked, Handed, Patience, Place, Request, Waiting, Way, hand};
use crate::app::{App, Signal};
use crate::offering::Offer;
use crate::quoting::Shell;
use crate::settings::{self, NewStart};
use crate::{control, drivers, dropdown, system};
use ori_api::Line;
use ori_mux::PaneId;
use ori_pty::Spec;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use winit::event_loop::ActiveEventLoop;
use winit::window::UserAttentionType;

/// What a start says that waited for its command.
pub const LEFT: &str = "The running app quit or crashed before the command finished, so its exit code is unknown. Check if it succeeded before retrying.";
const TYPED: &str = "An earlier window crashed or froze, so \"{command}\" may have already run. It is waiting at the prompt. Press Enter to run it.";
const CHANGED: &str = "An earlier window crashed or froze, so this command may have run. Spaces replaced line breaks or control characters. Check it before pressing Enter.";

/// Where new starts reach the app. One with settings of its own has its own.
fn door(settings: &Path) -> PathBuf {
    control::home().join(settings::beside(settings, "ori-starts"))
}

/// The same file from whichever folder it was named.
fn whole(settings: &Path) -> PathBuf {
    std::path::absolute(settings).unwrap_or_else(|_| settings.into())
}

/// Gives what was asked for to the app that runs with these settings, if one does.
pub fn ask(settings: &Path, spec: &Spec) -> Handed {
    let Ok(line) = Line::to_alike(&door(settings)) else { return Handed::Not };
    let text = |(name, value): (OsString, OsString)| Some((name.into_string().ok()?, value.into_string().ok()?));
    // One that is no text could not go along, and the tab would be without it.
    let Some(variables) = std::env::vars_os().map(text).collect() else { return Handed::Not };
    system::let_forward();
    let request = Request::new(&whole(settings), spec.clone(), variables, dropdown::token());
    hand(line, &request, Patience::default())
}

impl App {
    /// Opens or closes the way in as the settings have it, and lets starts go whose program is gone.
    pub fn follow_starts(&mut self) {
        let wanted = self.settings.now.new_start == NewStart::Tab;
        if std::mem::replace(&mut self.starts.wanted, wanted) != wanted {
            self.starts.way = None;
            self.let_starts_in();
        }
        if !self.starts.waiting.is_empty() {
            let waiting = std::mem::take(&mut self.starts.waiting);
            let (here, gone) = waiting.into_iter().partition(|w| self.consoles.contains_key(&w.content) || w.number.is_some_and(|n| self.has_program(n)));
            self.starts.waiting = here;
            // Closed before its end, which is nothing good.
            gone.into_iter().for_each(|w: Waiting| w.running.ended(1));
        }
        // This start's own command goes on where another pane shows it.
        if let Some((given, None)) = self.given
            && self.shut.alive().any(|closed| closed == given)
            && let Some(other) = self.shown_elsewhere(given)
        {
            self.given = Some((other, None));
        }
    }

    /// Of several apps the first has it, and once that is gone the one that the person goes to.
    pub fn let_starts_in(&mut self) {
        if !self.starts.wanted || self.starts.way.is_some() {
            return;
        }
        let proxy = self.proxy.clone();
        // Refused if the app is ending.
        let take = move |asked| drop(proxy.send_event(Signal::Start(Box::new(asked))));
        let here = Place::new(&whole(&self.options.settings), |name| std::env::var(name).ok());
        self.starts.way = Way::open(&door(&self.options.settings), here, Line::is_alike, take).ok();
    }

    /// Opens a tab for a start in the window that was used last, or a window if there is none.
    pub fn start_came(&mut self, event_loop: &ActiveEventLoop, asked: Asked) {
        // The settings may have changed since. One that is let go of is refused.
        if self.starts.way.is_none() {
            return;
        }
        let Some((mut request, opening)) = asked.begin() else { return };
        #[cfg(target_os = "linux")]
        let startup = request.startup();
        let (waits, token) = (!request.spec.command.is_empty(), request.token.take());
        let last = self.session.windows().iter().find(|w| !self.dropdown.is(w.id()));
        let place = last.map_or(ori_mux::Place::NewWindow, |w| ori_mux::Place::Bar(w.id(), w.tabs().len()));
        let mut spec = self.begun(request.into_spec());
        // Another machine has its own.
        spec.inherited = spec.inherited.filter(|_| spec.host.is_none());
        // As in any other tab, but for what was meant to keep our own choice of a driver from it:
        // theirs is one that a person made.
        for (name, value) in self.options.spec.environment.iter().filter(|(name, _)| *name != drivers::SELECT) {
            spec.environment.insert(name.clone(), value.clone());
        }
        // The new start tries by itself then, and says what is wrong where it was started.
        let Ok(pane) = self.open(event_loop, place, &spec, self.settings.now.profile.clone()) else { return };
        let running = opening.opened();
        // No window of the new start will do it, as it has none.
        #[cfg(target_os = "linux")]
        startup.and_then(|name| system::end_startup(&name));
        let Some((content, spot)) = self.session.content(pane).zip(self.session.spot(pane)) else { return };
        if waits {
            let number = self.consoles.get(&content).and_then(|c| c.pane.number());
            self.starts.waiting.push(Waiting { content, number, running });
        }
        if let Some(window) = self.windows.iter().find(|w| w.id == spot.window)
            && !system::raise(&window.handle, token)
        {
            window.handle.request_user_attention(Some(UserAttentionType::Informational));
        }
    }

    /// Puts a command at the prompt of a new window that may have run elsewhere already.
    pub fn type_unsure(&mut self, pane: PaneId) {
        let Some(words) = self.options.typed.take() else { return };
        let Some(console) = self.session.content(pane).and_then(|c| self.consoles.get_mut(&c)) else { return };
        let Some((line, changed)) = Shell::of(&console.command).line(&words) else { return self.fail(UNTYPED.into()) };
        let offer = Offer::new(line, false, console.tells);
        let told = if changed { CHANGED.into() } else { TYPED.replace("{command}", &offer.brief()) };
        console.offer = Some(offer);
        self.fail(told);
    }
}
