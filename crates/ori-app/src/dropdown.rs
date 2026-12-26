//! The window that a key of the desktop shows and hides. It is a window like any other in
//! the session. Hidden, it has none on the screen: its shells go on, and nothing is kept
//! for drawing it.

use crate::app::{App, Signal};
use crate::choice::words;
use crate::commands::{Declared, Outcome, act};
use crate::control::{self, write_private};
use crate::keys::Chord;
use crate::restore::Look;
use crate::system::{self, Area, Hung};
use anyhow::{Context, Result, bail};
use ori_api::{Answer, Call, Client, Server};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{Place, WindowId};
use ori_vt::input::{Key, Mods};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize, Position, Size};
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowAttributes;

words! {
    /// The edge of the screen that it hangs from.
    pub enum Edge { Top = "top", Bottom = "bottom", Left = "left", Right = "right", Middle = "middle" }
}

/// How the settings want it.
#[derive(Debug, Clone, PartialEq)]
pub struct Wanted {
    /// The key that shows and hides it in every program.
    pub key: Option<String>,
    /// `pointer`, `first` or the name of one.
    pub screen: String,
    pub edge: Edge,
    /// Width and height in percent of the screen.
    pub size: (u16, u16),
    /// Whether it goes once another window has the keyboard.
    pub leaves: bool,
}

impl Area {
    /// The corner and size of a window with these shares of it.
    fn at(&self, edge: Edge, share: (f64, f64)) -> ((f64, f64), (f64, f64)) {
        let size = ((self.size.0 * share.0).round(), (self.size.1 * share.1).round());
        let left = (self.size.0 - size.0, self.size.1 - size.1);
        let (x, y) = match edge {
            Edge::Top => (0.5, 0.0),
            Edge::Bottom => (0.5, 1.0),
            Edge::Left => (0.0, 0.5),
            Edge::Right => (1.0, 0.5),
            Edge::Middle => (0.5, 0.5),
        };
        (((self.corner.0 + left.0 * x).round(), (self.corner.1 + left.1 * y).round()), size)
    }

    fn position(&self, (x, y): (f64, f64)) -> Position {
        if self.logical { LogicalPosition::new(x, y).into() } else { PhysicalPosition::new(x as i32, y as i32).into() }
    }

    fn dimensions(&self, (width, height): (f64, f64)) -> Size {
        if self.logical { LogicalSize::new(width, height).into() } else { PhysicalSize::new(width as u32, height as u32).into() }
    }
}

/// How it was left on a screen.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Left {
    /// Shares of the screen, if the person gave it a size of their own, and the size the
    /// settings had then: once they say something else, that counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    size: Option<((f64, f64), (u16, u16))>,
    #[serde(flatten)]
    look: Look,
}

/// How it was left on each screen, by the name of the screen.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
struct Known(BTreeMap<String, Left>);

impl Known {
    fn read(path: &Path) -> Self {
        // Without it, or with one that nobody can read, the settings count.
        std::fs::read(path).ok().and_then(|text| serde_json::from_slice(&text).ok()).unwrap_or_default()
    }

    fn share(&self, screen: &str, wanted: (u16, u16)) -> (f64, f64) {
        let own = self.0.get(screen).and_then(|l| l.size).filter(|(_, then)| *then == wanted);
        own.map_or((f64::from(wanted.0) / 100.0, f64::from(wanted.1) / 100.0), |(share, _)| share)
    }
}

/// On the screen now.
struct Shown {
    area: Option<Area>,
    /// The size it was opened with.
    size: (f64, f64),
    /// It was brought forward and has not had the keyboard since. Not every desktop gives it,
    /// and the key has to hide the window there too.
    raised: bool,
    /// Where the desktop has to be told of its place.
    _hung: Option<Hung>,
}

/// How the app was asked for it at its start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Start {
    Shown,
    /// To be there at once when it is asked for.
    Waiting,
}

#[derive(Default)]
pub struct Dropdown {
    pub window: Option<WindowId>,
    /// The next window that is made is it.
    next: bool,
    shown: Option<Shown>,
    /// Where the desktop's shortcuts reach this app. There once it was asked for.
    door: Option<Server>,
    /// The key, as it was asked for, and what holds it, if it could be had.
    key: Option<(String, Option<system::Claim>)>,
    /// Whether the key goes to our windows like any other for now.
    #[cfg(target_os = "linux")]
    lent: bool,
    /// Another app has the window, and this one waits for its end.
    waits: bool,
    /// Whether the app stays without any window at all.
    stays: bool,
    known: Option<Known>,
    /// What the desktop gave for the key that was pressed, for a window to come forward by.
    pub token: Option<String>,
}

/// What the way in takes besides the command: nothing that could do harm, as it is open
/// without the person's leave.
const TOGGLE: &str = "dropdown.toggle";

/// Where the app with the window is reached. One with settings of its own has its own.
fn door(settings: &Path) -> PathBuf {
    control::home().join(crate::settings::beside(settings, "ori-dropdown"))
}

/// What the desktop gave this start for coming forward. Under X11 it has the older name, and says
/// when the key was pressed.
fn token() -> Option<String> {
    let given = |name| std::env::var(name).ok();
    given("XDG_ACTIVATION_TOKEN").or_else(|| if given("WAYLAND_DISPLAY").is_none() { given("DESKTOP_STARTUP_ID") } else { None })
}

/// Asks the app that has the window, if one runs, and says whether it did.
pub fn ask(settings: &Path, start: Start) -> Result<bool> {
    let Ok(mut client) = Client::new(&door(settings)) else { return Ok(false) };
    // It is there already, which is all that was wanted.
    if start == Start::Waiting {
        return Ok(true);
    }
    system::let_forward();
    let token = token();
    match client.call(&Call { command: TOGGLE.into(), arguments: Values::from_iter([("token".to_string(), json!(token))]), window: None })? {
        Answer::Error(why) => bail!(why),
        Answer::Result(_) => Ok(true),
    }
}

/// A key that no program would miss while somebody types.
fn global(text: &str) -> Result<Chord> {
    let chord = Chord::parse(text).context("unknown key name")?;
    let typed = !matches!(chord.key(), Some(Key::Named(named)) if named.name().strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok()));
    if typed && !chord.mods().has(Mods::CTRL.with(Mods::ALT).with(Mods::SUPER)) {
        bail!("add Super, Ctrl, or Alt so other programs keep this key; only function keys work alone");
    }
    Ok(chord)
}

impl Dropdown {
    pub fn is(&self, window: WindowId) -> bool {
        self.window == Some(window)
    }

    /// Whether the app goes on when its last window is gone.
    pub fn stays(&self) -> bool {
        self.stays
    }

    /// Whether the app has to go on without a window on the screen.
    pub fn holds(&self) -> bool {
        self.stays || self.door.is_some() && self.window.is_some()
    }
}

impl App {
    /// Does what the start asked for. False if that was another window.
    pub fn begin_dropdown(&mut self, event_loop: &ActiveEventLoop) -> Result<bool> {
        let Some(start) = self.options.dropdown else { return Ok(false) };
        self.open_dropdown_door()?;
        self.dropdown.token = token();
        match start {
            Start::Waiting => {
                self.dropdown.stays = true;
                // No window will be drawn that would lead to this.
                self.watch_settings();
            }
            Start::Shown => self.show_dropdown(event_loop)?,
        }
        Ok(true)
    }

    fn open_dropdown_door(&mut self) -> Result<()> {
        if self.dropdown.door.is_some() {
            return Ok(());
        }
        let proxy = self.proxy.clone();
        let take = move |call: Call, reply: ori_api::Reply| {
            if call.command == TOGGLE {
                let token = call.arguments.get("token").and_then(Value::as_str).map(String::from);
                let _ = proxy.send_event(Signal::Dropdown(token));
                reply.send(Answer::Result(Value::Null));
            } else {
                reply.send(Answer::Error("This connection only shows or hides the quick terminal. Other actions cannot be run here.".into()));
            }
        };
        self.dropdown.door = Some(Server::new(&door(&self.options.settings), take, || {}).context("Could not set up the quick terminal to show when the app is started again")?);
        Ok(())
    }

    /// Takes the key that the settings have, or lets go of one. Of several apps, the first has
    /// it, and the next once that is gone.
    pub fn claim_key(&mut self) {
        let wanted = self.settings.now.dropdown.key.clone();
        if self.dropdown.key.as_ref().map(|k| &k.0) == wanted.as_ref() {
            return;
        }
        self.dropdown.key = None;
        let Some(wanted) = wanted else { return };
        if self.dropdown.waits {
            self.dropdown.key = Some((wanted, None));
            return;
        }
        if self.dropdown.door.is_none() {
            if let Ok(client) = Client::new(&door(&self.options.settings)) {
                let proxy = self.proxy.clone();
                let wait = move || {
                    client.outlast();
                    let _ = proxy.send_event(Signal::KeyFree);
                };
                self.dropdown.waits = std::thread::Builder::new().name("key".into()).stack_size(1 << 16).spawn(wait).is_ok();
                self.dropdown.key = Some((wanted, None));
                return;
            }
            if let Err(why) = self.open_dropdown_door() {
                return self.note(Err(why));
            }
        }
        let proxy = self.proxy.clone();
        let tell = move |pressed: Result<_, String>| drop(proxy.send_event(match pressed {
            Ok(token) => Signal::Dropdown(token),
            Err(why) => Signal::Failed(why),
        }));
        let claimed = global(&wanted).and_then(|chord| system::Claim::new(chord, Box::new(tell)));
        let claim = claimed.map_err(|why| self.fail(format!("Could not set quick terminal shortcut {wanted}: {why:#}"))).ok();
        self.dropdown.key = Some((wanted, claim));
        // A new one is taken from everybody. If a page waits, it is lent after this.
        #[cfg(target_os = "linux")]
        {
            self.dropdown.lent = false;
        }
    }

    /// While a page waits for a key, the one that is taken from every program goes there like
    /// any other. This follows all that happens, so whatever ends the waiting takes it back.
    #[cfg(target_os = "linux")]
    pub fn lend_key(&mut self) {
        let waits = |w: &crate::window::Window| w.focused && w.overlay.as_ref().and_then(|o| o.screen()).is_some_and(|s| s.waits());
        let lent = self.windows.iter().any(waits);
        if std::mem::replace(&mut self.dropdown.lent, lent) == lent {
            return;
        }
        let Some((wanted, claim)) = &mut self.dropdown.key else { return };
        if let Some(Err(why)) = claim.as_ref().map(|c| c.lend(lent)) {
            // Another program took it meanwhile.
            *claim = None;
            let wanted = wanted.clone();
            self.fail(format!("Could not set quick terminal shortcut {wanted}: {why:#}"));
        }
    }

    /// The app that had the window is gone.
    pub fn key_is_free(&mut self) {
        (self.dropdown.key, self.dropdown.waits) = (None, false);
        self.claim_key();
    }

    /// Shows it, or hides it if the person is at it. True if it shows then.
    pub fn toggle_dropdown(&mut self, event_loop: &ActiveEventLoop, token: Option<String>) -> Result<bool> {
        let on_screen = self.dropdown.window.and_then(|id| self.windows.iter().position(|w| w.id == id));
        if let Some(at) = on_screen {
            let focused = self.windows[at].focused;
            // The press of the key itself looks like a loss of the keyboard.
            #[cfg(target_os = "linux")]
            let focused = focused || system::has_keyboard(&self.windows[at].handle);
            // One that lies below others is wanted in front, where it can come there.
            let raised = self.dropdown.shown.as_mut().is_none_or(|s| std::mem::replace(&mut s.raised, true));
            if !focused && !raised && system::raise(&self.windows[at].handle, token) {
                return Ok(true);
            }
            self.hide_dropdown();
            return Ok(self.shows_dropdown());
        }
        self.dropdown.token = token;
        self.show_dropdown(event_loop)?;
        Ok(true)
    }

    pub fn show_dropdown(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let there = self.dropdown.window.filter(|id| self.session.window(*id).is_some());
        let Some(id) = there else {
            // Another app may have it, and then this one is reached by its own commands only.
            let door = self.open_dropdown_door();
            self.note(door);
            // Not where the app was started: a login and a shortcut do that anywhere.
            let command = if self.options.dropdown.is_some() { self.options.spec.command.clone() } else { Vec::new() };
            let (spec, profile) = (self.usual(command), self.settings.now.profile.clone());
            self.dropdown.window = None;
            self.dropdown.next = true;
            let opened = self.open(event_loop, Place::NewWindow, &spec, profile);
            self.dropdown.next = false;
            return opened.map(drop);
        };
        self.make_window(event_loop, id)?;
        self.make_canvases(event_loop)?;
        self.settle(event_loop);
        Ok(())
    }

    fn shows_dropdown(&self) -> bool {
        self.windows.iter().any(|w| self.dropdown.is(w.id))
    }

    /// Takes it off the screen. What runs in it goes on. It stays if it is all there is to see of
    /// the app and no key would bring it back.
    pub fn hide_dropdown(&mut self) {
        let Some(id) = self.dropdown.window.filter(|_| self.needed_for_drag().is_none()) else { return };
        if !self.dropdown.holds() && self.windows.iter().all(|w| w.id == id) {
            return;
        }
        self.drop_from_screen();
        self.parting.close(self.windows.extract_if(.., |w| w.id == id));
        self.give_keyboard();
    }

    /// It has the keyboard, so that later it can be brought forward again.
    pub fn reach_dropdown(&mut self, at: usize) {
        if self.dropdown.is(self.windows[at].id) && let Some(shown) = &mut self.dropdown.shown {
            shown.raised = false;
        }
    }

    /// Hides it when the person went on to another window, if they want that.
    pub fn leave_dropdown(&mut self, at: usize) {
        // One that has not had the keyboard yet cannot lose it, though X11 says so while it opens.
        let had = self.dropdown.shown.as_ref().is_some_and(|s| !s.raised);
        if had && self.settings.now.dropdown.leaves && self.dropdown.is(self.windows[at].id) {
            // While the key is held the window is told of a loss too, and would go and come again.
            #[cfg(target_os = "linux")]
            if system::has_keyboard(&self.windows[at].handle) {
                return;
            }
            self.hide_dropdown();
        }
    }

    fn known_dropdown(&mut self) -> &mut Known {
        let path = self.settings.state().join("dropdown.json");
        self.dropdown.known.get_or_insert_with(|| Known::read(&path))
    }

    /// The desktop lists the app only for windows that it can list.
    pub fn list_app(&self) {
        if self.dropdown.window.is_some() || self.dropdown.stays {
            system::list(self.windows.iter().any(|w| !self.dropdown.is(w.id)));
        }
    }

    /// Its window is about to go.
    pub fn drop_from_screen(&mut self) {
        self.remember_dropdown();
        self.dropdown.shown = None;
    }

    /// Writes down how it looks on its screen.
    pub fn remember_dropdown(&mut self) {
        let (Some(id), Some(shown)) = (self.dropdown.window, &self.dropdown.shown) else { return };
        let (Some(area), given) = (shown.area.clone(), shown.size) else { return };
        let Some(window) = self.windows.iter().find(|w| w.id == id) else { return };
        // Moved to another screen, its size says nothing of this one.
        if window.handle.current_monitor().and_then(|m| m.name()).is_some_and(|n| n != area.name) {
            return;
        }
        let wanted = self.settings.now.dropdown.size;
        let mut look = Look::of(window, self.settings.now.text_size);
        let size = look.size.take().map(|logical| if area.logical { logical } else { (f64::from(window.size.width), f64::from(window.size.height)) });
        let known = self.known_dropdown();
        let before = known.0.get(&area.name).and_then(|l| l.size);
        // Systems round sizes.
        let size = match size {
            Some(now) if (now.0 - given.0).abs() > 1.0 || (now.1 - given.1).abs() > 1.0 => Some(((now.0 / area.size.0, now.1 / area.size.1), wanted)),
            _ => before,
        };
        let left = Left { size, look };
        if known.0.get(&area.name) == Some(&left) {
            return;
        }
        known.0.insert(area.name, left);
        let text = serde_json::to_vec(&known);
        let path = self.settings.state().join("dropdown.json");
        let written = text.map_err(anyhow::Error::from).and_then(|text| {
            path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
            Ok(write_private(&path, &text)?)
        });
        self.note(written.with_context(|| format!("writing {}", path.display())));
    }

    /// Whether a window that is about to be made is the one that drops down, which it is
    /// from then on.
    pub fn drops(&mut self, id: WindowId) -> bool {
        if std::mem::take(&mut self.dropdown.next) {
            self.dropdown.window = Some(id);
        }
        self.dropdown.is(id)
    }

    /// Its place and size on the screen it goes to, and how it looked there.
    pub fn place_dropdown(&mut self, event_loop: &ActiveEventLoop, mut attributes: WindowAttributes) -> (WindowAttributes, Look) {
        let wanted = self.settings.now.dropdown.clone();
        let area = system::area(event_loop, &wanted.screen);
        let (mut look, mut size) = (Look::default(), (0.0, 0.0));
        if let Some(area) = &area {
            let known = self.known_dropdown();
            look = known.0.get(&area.name).map(|l| l.look).unwrap_or_default();
            let (corner, long) = area.at(wanted.edge, known.share(&area.name, wanted.size));
            size = long;
            attributes = attributes.with_inner_size(area.dimensions(size)).with_position(area.position(corner));
        }
        self.dropdown.shown = Some(Shown { area, size, raised: true, _hung: None });
        (attributes, look)
    }

    /// Tells the desktop its place, where a window cannot begin there.
    pub fn tie_dropdown(&mut self, handle: &winit::window::Window) {
        let edge = self.settings.now.dropdown.edge;
        let Some(shown) = &mut self.dropdown.shown else { return };
        let Some(area) = &shown.area else { return };
        let share = (shown.size.0 / area.size.0, shown.size.1 / area.size.1);
        shown._hung = system::hung(handle, area.at(edge, share).0);
    }
}

pub fn commands() -> [Declared; 1] {
    let given = Schema::default().with_default("show", Kind::Bool.optional(), Value::Null, "Set to `true` to show it, or `false` to hide it. Switches between shown and hidden when omitted.");
    [act(TOGGLE, "Show or hide quick terminal", "Windows", Effect::Risks, given, |app, event_loop, _, given| {
        let shown = app.shows_dropdown();
        let now = match given.get("show").and_then(Value::as_bool) {
            Some(wanted) if wanted == shown => shown,
            Some(false) => {
                app.hide_dropdown();
                app.shows_dropdown()
            }
            Some(true) => app.show_dropdown(event_loop).map(|()| true)?,
            None => app.toggle_dropdown(event_loop, None)?,
        };
        Ok(Outcome::Now(json!({ "shown": now, "window": app.dropdown.window.map(|w| w.0) })))
    }).anywhere()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Area {
        Area { name: "DP-1".into(), corner: (1920.0, 40.0), size: (2560.0, 1400.0), logical: true }
    }

    #[test]
    fn it_hangs_from_the_middle_of_its_edge() {
        let at = |edge| area().at(edge, (0.5, 0.25));
        assert_eq!(at(Edge::Top), ((2560.0, 40.0), (1280.0, 350.0)));
        assert_eq!(at(Edge::Bottom).0, (2560.0, 1090.0));
        assert_eq!(at(Edge::Left).0, (1920.0, 565.0));
        assert_eq!(at(Edge::Right).0, (3200.0, 565.0));
        assert_eq!(at(Edge::Middle).0, (2560.0, 565.0));
        assert_eq!(area().at(Edge::Top, (1.0, 1.0)), ((1920.0, 40.0), (2560.0, 1400.0)));
    }

    #[test]
    fn each_screen_keeps_its_size_until_the_settings_say_another() {
        let mut known = Known::default();
        known.0.insert("DP-1".into(), Left { size: Some(((0.7, 0.6), (100, 50))), look: Look::default() });
        assert_eq!(known.share("DP-1", (100, 50)), (0.7, 0.6));
        assert_eq!(known.share("DP-2", (100, 50)), (1.0, 0.5));
        assert_eq!(known.share("DP-1", (80, 50)), (0.8, 0.5));
        let again: Known = serde_json::from_slice(&serde_json::to_vec(&known).unwrap()).unwrap();
        assert_eq!(again, known);
    }

    #[test]
    fn no_key_that_people_type_with_is_taken_from_every_program() {
        assert!(["f12", "shift+f1", "ctrl+`", "super+space", "alt+enter"].iter().all(|k| global(k).is_ok()));
        assert!(["a", "shift+a", "`", "enter", "page_up", "nothing"].iter().all(|k| global(k).is_err()));
    }

    #[test]
    fn an_app_with_other_settings_has_another_way_in() {
        assert_eq!(door(&crate::settings::usual_path()), control::home().join("ori-dropdown"));
        assert_ne!(door(Path::new("/a/settings.toml")), door(Path::new("/b/settings.toml")));
    }
}
