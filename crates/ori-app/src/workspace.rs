//! Windows, tabs and panes as the app runs them: the session says what there is,
//! and here programs and windows are made to follow it.

pub use crate::system::Shown;
use crate::app::{App, Signal};
use crate::commands::{act, Declared, Ends, Outcome};
use crate::pane::Begin;
use crate::restore::Look;
use crate::console::{Console, Site};
use crate::control;
use crate::access::Access;
use crate::graphics::{Canvas, Graphics, NoneFaster, Started};
use crate::hosts::Beside;
use crate::installed;
use crate::window::{self, Spot, Start, Window};
use crate::settings::{self, Edge};
use crate::shells;
use crate::system;
use crate::tmux;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{ContentId, Node, Pane, PaneId, Part, Place, Side, TabId, WindowId};
use ori_pty::{Spec, give_back};
use ori_tmux::Talk;

use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event_loop::ActiveEventLoop;
use winit::monitor::MonitorHandle;
use winit::window::WindowAttributes;

const SMALLEST: LogicalSize<f64> = LogicalSize::new(320.0, 160.0);

/// Makes a new window smaller where the screen has no room for it.
fn fitted(attributes: WindowAttributes, opening: LogicalSize<f64>, screen: &MonitorHandle) -> WindowAttributes {
    let (corner, room) = system::free(screen);
    let wanted = opening.to_physical::<f64>(screen.scale_factor());
    let size = PhysicalSize::new(wanted.width.min(room.width), wanted.height.min(room.height));
    if size == wanted {
        return attributes;
    }
    let place = PhysicalPosition::new(corner.x + (room.width - size.width) / 2.0, corner.y + (room.height - size.height) / 2.0);
    attributes.with_inner_size(size).with_position(place.cast::<i32>())
}

/// Where a window goes so that no edge of it lies outside the free part of the screen, as
/// far as it has room there. Its upper left corner counts most.
fn inside(place: PhysicalPosition<i32>, size: PhysicalSize<u32>, (corner, room): (PhysicalPosition<f64>, PhysicalSize<f64>)) -> PhysicalPosition<i32> {
    let within = |at: i32, long: u32, from: f64, free: f64| f64::from(at).min(from + free - f64::from(long)).max(from) as i32;
    PhysicalPosition::new(within(place.x, size.width, corner.x, room.width), within(place.y, size.height, corner.y, room.height))
}

/// Where a screen is, how large, and its scale.
type Screen = (PhysicalPosition<i32>, PhysicalSize<u32>, f64);

fn screens(event_loop: &ActiveEventLoop) -> Vec<Screen> {
    event_loop.available_monitors().map(|s| (s.position(), s.size(), s.scale_factor())).collect()
}

/// A place from before, or from the settings, as far as there is still a screen there. All of
/// the window is on it then.
fn placed((x, y): (i32, i32), size: LogicalSize<f64>, screens: &[Screen]) -> Option<PhysicalPosition<i32>> {
    let holds = |from: i32, long: u32, at: i32| (i64::from(from)..i64::from(from) + i64::from(long)).contains(&i64::from(at));
    let on = |x: i32, y: i32| screens.iter().find(|(corner, room, _)| holds(corner.x, room.width, x) && holds(corner.y, room.height, y));
    // One that hung over the left or the upper edge has its middle on the screen.
    let (corner, room, scale) = on(x, y).or_else(|| {
        screens.iter().find(|(corner, room, scale)| {
            let size = size.to_physical::<i32>(*scale);
            holds(corner.x, room.width, x.saturating_add(size.width / 2)) && holds(corner.y, room.height, y.saturating_add(size.height / 2))
        })
    })?;
    Some(inside(PhysicalPosition::new(x, y), size.to_physical(*scale), (corner.cast(), room.cast())))
}

/// Whether everything beside a pane in its row or column has the same share.
fn is_even(node: &Node, pane: PaneId) -> bool {
    let Node::Split(split) = node else { return true };
    let direct = split.children().any(|(_, n)| matches!(n, Node::Pane(p) if p.id == pane));
    let even = split.children().all(|(share, _)| (share * split.children().len() as f64 - 1.0).abs() < 1e-6);
    if direct { even } else { split.children().find(|(_, n)| n.has_pane(pane)).is_none_or(|(_, n)| is_even(n, pane)) }
}

impl App {
    /// The pane with the keyboard, in the window at a place in the app's list.
    pub fn current(&self, at: usize) -> Option<PaneId> {
        Some(self.session.window(self.windows.get(at)?.id)?.active().focused())
    }

    pub fn content(&self, pane: PaneId) -> Option<ContentId> {
        self.session.content(pane)
    }

    /// The pane with the keyboard and what it shows. Keys come here, so it looks at one tab,
    /// however many there are.
    pub fn current_pane(&self, at: usize) -> Option<Pane> {
        self.session.window(self.windows.get(at)?.id)?.active().current()
    }

    /// The console a command means: that of the pane it names, or the current one.
    pub fn console(&mut self, at: usize, given: &Values) -> Result<&mut Console> {
        let pane = self.pane_meant(at, given)?;
        self.consoles.get_mut(&pane.content).context("The pane was not found. It may have been closed.")
    }

    pub fn meant(&self, at: usize, given: &Values) -> Result<PaneId> {
        Ok(self.pane_meant(at, given)?.id)
    }

    /// The pane a command means with what it shows: the one it names, or the current one.
    pub fn pane_meant(&self, at: usize, given: &Values) -> Result<Pane> {
        let Some(id) = given.get("pane").and_then(Value::as_u64).map(PaneId) else {
            return self.current_pane(at).context("there is no pane");
        };
        Ok(Pane { id, content: self.content(id).context("The pane was not found. It may have been closed.")? })
    }

    /// Gives a pane a variable, and tells of it.
    pub fn set_variable(&mut self, content: ContentId, name: &str, value: Option<&str>) {
        if self.consoles.get_mut(&content).is_some_and(|c| c.set_variable(name, value)) {
            self.tell_of(content, "pane.variable_changed", json!({ "name": name, "value": value }));
        }
    }

    pub fn tab_meant(&self, at: usize, given: &Values) -> Result<TabId> {
        let window = self.session.window(self.windows[at].id).context("The window was not found. It may have been closed.")?;
        Ok(given.get("tab").and_then(Value::as_u64).map_or(window.active().id(), TabId))
    }

    /// Opens a pane with a program in it, and the window for it if it has none.
    /// Nothing is left behind if that fails.
    pub fn open(&mut self, event_loop: &ActiveEventLoop, place: Place, spec: &Spec, profile: Option<String>) -> Result<PaneId> {
        let place = self.beside_tmux(place);
        let before = self.session.clone();
        self.opened += 1;
        let content = ContentId(self.opened);
        let opened = self.session.open(content, place).map_err(anyhow::Error::from);
        self.look_for_updates();
        let result = opened.and_then(|(pane, _)| self.bring_up(event_loop, content, pane, &spec.into(), profile).map(|()| pane));
        if result.is_err() {
            self.session = before;
        }
        self.settle(event_loop);
        result
    }

    /// Starts a program in a pane, or takes up one that runs.
    pub fn bring_up(&mut self, event_loop: &ActiveEventLoop, content: ContentId, pane: PaneId, begin: &Begin, profile: Option<String>) -> Result<()> {
        let spot = self.session.spot(pane).context("the pane has no place")?;
        self.make_window(event_loop, spot.window)?;
        let window = self.windows.iter().find(|w| w.id == spot.window).context("the pane has no window")?;
        let tab = self.session.tab(spot.tab).context("the pane has no tab")?;
        let site = window.site(tab.layout(&window.frame()).pane(pane).context("the pane has no room")?);
        let console = self.console_with(content, begin, site, profile)?;
        self.consoles.insert(content, console);
        // So that a crash soon after this finds it in its place.
        self.changed();
        self.make_canvases(event_loop)
    }

    /// A pane as it is shown at some place, with the program that was started or taken up for it.
    pub fn console_with(&mut self, content: ContentId, begin: &Begin, site: Site, profile: Option<String>) -> Result<Console> {
        let proxy = self.proxy.clone();
        // The loop is gone only when the app is ending.
        let wake = move |news| drop(proxy.send_event(Signal::Pane(content, news)));
        // A program that a pane has already is shown beside that one, and not taken from it.
        let beside = begin.spec.host.is_none() && begin.left.is_some_and(|number| self.has_program(number));
        let settings = &self.settings;
        let rules = settings.rules(&self.registry, profile.as_deref());
        // A shell that cannot be asked to is no worse than one that was not.
        let marks = settings.profile(&self.registry, profile.as_deref()).marks;
        let entered = installed::entered(begin.spec);
        // The sockets of Windows lie in no folder.
        let lent = if cfg!(windows) { settings.state() } else { control::home() };
        let marked = match &begin.spec.host {
            Some(_) => Some(Spec { marks, ..begin.spec.clone() }),
            None => marks.then(|| shells::marked(&entered, &lent)).and_then(|m| m.inspect_err(|e| eprintln!("ori-term: Could not add shell integration: {e}")).ok()),
        };
        let host = match &begin.spec.host {
            Some(name) => self.hosts.at(name, content, &settings.now.ssh, &self.proxy)?,
            None => &*self.host,
        };
        let spec = marked.as_ref().unwrap_or(&entered);
        let chosen = settings.now.systems_console.then(|| Spec { systems_console: true, ..Spec::clone(spec) });
        let (begun, theme) = (Begin { spec: chosen.as_ref().unwrap_or(spec), ..*begin }, settings.theme(profile.as_deref()));
        let mut console = if beside { Console::join(host, &begun, site, rules, theme, wake) } else { Console::spawn(host, &begun, site, rules, theme, wake) }?;
        // On another machine nobody says whether its shell is one that can be asked.
        console.tells = if begin.spec.host.is_some() { marks } else { marked.as_ref().is_some_and(|m| *m != *entered) };
        (console.profile, console.command) = (profile, begin.spec.command.clone());
        console.follow(settings);
        if let Some(name) = installed::name_of(&begin.spec.command) {
            console.program = name;
        }
        if let Some(name) = &begin.spec.host {
            // Which shell it is there is not known, and which machine it is matters more.
            console.program = if begin.spec.command.is_empty() { name.clone() } else { format!("{} on {name}", console.program) };
        }
        // One that is taken up has the console that it began with, which says nothing of now.
        if cfg!(windows) && begin.spec.host.is_none() && begin.left.is_none() && chosen.is_none() {
            let newer = !console.pane.has_systems_console();
            // Whoever starts them takes the other one once the newer one has ended by itself.
            if std::mem::replace(&mut self.newer_console, newer) && !newer {
                self.fail("Built-in console crashed. Switch to Windows console in Shell settings.".into());
            }
        }
        Ok(console)
    }

    /// How a window comes up that had no look before.
    fn new_look(&self) -> Look {
        let start = self.settings.now.start;
        self.last_look().unwrap_or_else(|| Look { maximized: start == Start::Maximized, full_screen: start == Start::FullScreen, ..Look::default() })
    }

    /// Where the first window comes up, unless that is left to the desktop.
    fn new_place(&self, event_loop: &ActiveEventLoop, look: &Look, size: LogicalSize<f64>) -> Option<PhysicalPosition<i32>> {
        let screens = screens(event_loop);
        if let Some(at) = look.place {
            return placed(at, size, &screens);
        }
        let screen = event_loop.primary_monitor().or_else(|| event_loop.available_monitors().next())?;
        match self.settings.now.place? {
            Spot::Any => None,
            Spot::Center => {
                let ((corner, room), size) = (system::free(&screen), size.to_physical::<f64>(screen.scale_factor()));
                let middle = |from: f64, room: f64, long: f64| from + ((room - long) / 2.0).max(0.0);
                Some(PhysicalPosition::new(middle(corner.x, room.width, size.width), middle(corner.y, room.height, size.height)).cast())
            }
            // One that is on no screen comes to the first.
            Spot::At(x, y) => placed((x, y), size, &screens).or_else(|| {
                let whole = (screen.position().cast(), screen.size().cast());
                Some(inside(PhysicalPosition::new(x, y), size.to_physical(screen.scale_factor()), whole))
            }),
        }
    }

    pub fn make_window(&mut self, event_loop: &ActiveEventLoop, id: WindowId) -> Result<()> {
        if self.windows.iter().any(|w| w.id == id) {
            return Ok(());
        }
        let drops = self.drops(id);
        let kept = self.look(id);
        // One pulled out of another window or hanging from the edge of the screen has its own way.
        let new = kept.is_none() && !drops && self.pulled_size().is_none() && self.dragged_to().is_none();
        let first = self.windows.iter().all(|w| self.dropdown.is(w.id));
        let mut look = kept.unwrap_or_else(|| if new { self.new_look() } else { Look::default() });
        look.maximized |= self.shown.maximized;
        // Wayland tells of no first screen, and the scale only once there is a window.
        let scale = event_loop.primary_monitor().map_or(1.0, |s| s.scale_factor());
        let opening = look.size.map_or_else(|| window::opening(&self.settings.now, &self.text, scale), |(width, height)| LogicalSize::new(width, height));
        let opens = look.size.is_none() && !drops && self.pulled_size().is_none();
        let attributes = winit::window::Window::default_attributes().with_title("ori-term").with_decorations(self.settings.now.style.frame == Edge::System);
        let attributes = attributes.with_inner_size(opening).with_min_inner_size(SMALLEST).with_transparent(self.settings.now.style.opacity < u8::MAX);
        let attributes = match event_loop.primary_monitor() {
            Some(screen) => fitted(attributes, opening, &screen),
            // Wayland tells of no first screen, and fits windows itself.
            None => attributes,
        };
        // Another of the same place would hide the one that is there.
        let place = if new && first { self.new_place(event_loop, &look, opening) } else { look.place.filter(|_| !new).and_then(|at| placed(at, opening, &screens(event_loop))) };
        let attributes = place.into_iter().fold(attributes, |a, place| a.with_position(place));
        // One pulled out of another window is as large, and where the pointer is.
        let attributes = self.pulled_size().into_iter().fold(attributes, |a, size| a.with_inner_size(size));
        let attributes = self.dragged_to().into_iter().fold(attributes, |a, place| a.with_position(place));
        let (attributes, look) = if drops { self.place_dropdown(event_loop, attributes) } else { (attributes, look) };
        let attributes = attributes.with_maximized(look.maximized);
        let attributes = system::attributes(attributes, look.full_screen);
        let attributes = if drops { system::dropping(attributes, self.dropdown.token.take()) } else { attributes };
        let handle = Arc::new(event_loop.create_window(attributes.with_visible(system::SHOWN_AT_ONCE)).context("Could not open a window")?);
        // Nobody has seen it yet.
        if system::LOWERS_WINDOWS
            && self.dragged_to().is_none()
            && !look.maximized
            && !drops
            && let Some(screen) = event_loop.primary_monitor().filter(|s| handle.current_monitor().as_ref() == Some(s))
            && let Ok(place) = handle.outer_position()
        {
            let better = inside(place, handle.outer_size(), system::free(&screen));
            if better != place {
                handle.set_outer_position(better);
            }
        }
        if drops {
            self.tie_dropdown(&handle);
        }
        handle.set_ime_allowed(true);
        let native = system::Native::new(&handle, id, &crate::app::system_tells(&self.proxy), self.theme.chrome.base);
        let mut window = Window::new(id, handle, native, &self.settings.now, &self.text);
        let real = window.handle.scale_factor();
        if opens && window.size == opening.to_physical(real) {
            window.opened = Some(real);
            if real != scale {
                let _ = window.handle.request_inner_size(window::opening(&self.settings.now, &self.text, real));
                window.measure();
            }
        }
        window.fills = look.full_screen && system::FILLS_LATER;
        window.follow_ground();
        window.font_size = look.text_size.unwrap_or(window.font_size).clamp(*settings::SIZES.start(), *settings::SIZES.end());
        self.windows.push(window);
        self.list_app();
        self.make_accessible(event_loop);
        if drops && let Some(window) = self.windows.last() {
            // Another program has the keyboard, and the person wants it here.
            system::raise(&window.handle, None);
        }
        Ok(())
    }

    /// Lets screen readers find the windows, or stops that if there are none.
    pub fn make_accessible(&mut self, event_loop: &ActiveEventLoop) {
        if !self.reader {
            return self.windows.iter_mut().for_each(|w| w.access = None);
        }
        for window in self.windows.iter_mut().filter(|w| w.access.is_none()) {
            window.access = Some(Access::new(event_loop, &window.handle, window.id, self.proxy.clone()));
            window.access.iter_mut().for_each(|a| a.focus(window.focused));
            system::show(&window.handle, self.shown.minimized && !self.dropdown.is(window.id));
        }
    }

    /// Makes every window that the session has and the screen has not, but for the one that
    /// drops down, which is hidden then.
    pub fn make_windows(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let ids: Vec<_> = self.session.windows().iter().map(|w| w.id()).filter(|w| !self.dropdown.is(*w)).collect();
        ids.into_iter().try_for_each(|id| self.make_window(event_loop, id))?;
        self.make_canvases(event_loop)
    }

    pub fn make_canvases(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        for window in self.windows.iter_mut().filter(|w| w.canvas.is_none()) {
            let display = event_loop.owned_display_handle();
            if let Some(graphics) = &self.graphics {
                window.canvas = Some(Canvas::Gpu(graphics.surface(&window.handle)?));
                continue;
            }
            window.canvas = Some(Canvas::on_cpu(display, &window.handle)?);
        }
        self.start_graphics(event_loop, false)
    }

    /// Has the GPU take over, unless that was tried, or once there was a picture. While a
    /// thread still works with one that failed it has to wait for the word that this is over:
    /// some drivers end the app when two devices are at work at once.
    pub fn start_graphics(&mut self, event_loop: &ActiveEventLoop, drew: bool) -> Result<()> {
        if self.graphics.as_ref().is_some_and(|g| g.stands_in) && !self.needs_graphics() {
            (self.starting, self.none_faster) = (None, true);
            drop(self.leave_graphics());
            give_back();
            return self.make_canvases(event_loop);
        }
        if self.graphics.is_some() || self.starting.is_some() || !self.making.is_over() || !may_start(drew, self.shown.minimized) {
            return Ok(());
        }
        let needed = self.needs_graphics();
        if self.none_faster && !needed {
            return Ok(());
        }
        let Some(window) = self.windows.first() else { return Ok(()) };
        self.starting = Some(window.id);
        let (proxy, failing) = (self.proxy.clone(), self.proxy.clone());
        let failed = move || drop(failing.send_event(Signal::GraphicsFailed));
        Graphics::start(event_loop.owned_display_handle(), window.handle.clone(), needed, failed, move |started| drop(proxy.send_event(Signal::Graphics(Box::new(started)))))
    }

    /// Whether anything is on that only a graphics driver does here, however slow it is.
    fn needs_graphics(&self) -> bool {
        self.windows.iter().any(Window::wants_through) || !self.settings.now.effects.files.is_empty()
    }

    /// Lets go of the driver. The windows have nothing to be drawn on then.
    fn leave_graphics(&mut self) -> Option<Graphics> {
        // A window has room for one of them at a time.
        for window in &mut self.windows {
            window.canvas = None;
            window.refresh();
        }
        self.making.give_up();
        self.graphics.take()
    }

    /// The processor takes over from a GPU that failed, which is then started
    /// again if it had worked for a while. No program notices.
    pub fn graphics_failed(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        // The word may be of one that was given up before.
        let Some(graphics) = &self.graphics else { return Ok(()) };
        let Some(why) = graphics.gpu.failure() else { return Ok(()) };
        if graphics.is_proven() {
            self.starting = None;
        }
        eprintln!("ori-term: Could not use the GPU: {why}. The app will draw with the CPU instead, which is slower.");
        if self.leave_graphics().is_some_and(|g| g.effects.is_some()) {
            self.making.blame(self.settings.now.effects.clone());
            self.fail("The graphics driver crashed. Shaders stay off until you change a shader setting or restart the app.".into());
        }
        self.make_canvases(event_loop)
    }

    /// The GPU takes over from the processor, with the same pixels.
    pub fn started(&mut self, Started(result): Started) {
        let (graphics, first) = match result {
            Ok(started) => started,
            // It is no failure, and what needs it may have been turned on by now.
            Err(error) if error.is::<NoneFaster>() => {
                (self.starting, self.none_faster) = (None, true);
                give_back();
                if self.needs_graphics() {
                    self.windows.iter_mut().for_each(Window::refresh);
                }
                return;
            }
            // Everything goes on without it.
            Err(error) => return self.note(Err(error)),
        };
        self.text.set_limit(graphics.gpu.texture_limit());
        let mut first = Some(first);
        let mut result = Ok(());
        for window in &mut self.windows {
            let own = if Some(window.id) == self.starting { first.take() } else { None };
            match own.map_or_else(|| graphics.surface(&window.handle), |surface| graphics.configure(surface, &window.handle)) {
                Ok(mut surface) => {
                    // A minimized window keeps the size it had.
                    let size = window.size;
                    if size != window.handle.inner_size() {
                        graphics.resize(&mut surface, size.width, size.height);
                    }
                    window.canvas = Some(Canvas::Gpu(surface));
                    window.refresh();
                }
                Err(error) => result = Err(error),
            }
        }
        self.graphics = Some(graphics);
        self.note(result);
        self.follow_effects();
    }

    /// Makes programs and windows match the session. Called after every change
    /// to it.
    pub fn settle(&mut self, event_loop: &ActiveEventLoop) {
        self.settle_with(event_loop, None);
    }

    /// The same if nothing changed but which tab or pane has the keyboard. That is all in one
    /// window, which is the first from then on, and the others are neither arranged nor drawn anew.
    pub fn settle_chosen(&mut self, event_loop: &ActiveEventLoop) {
        self.settle_with(event_loop, self.session.windows().first().map(|w| w.id()));
    }

    fn settle_with(&mut self, event_loop: &ActiveEventLoop, only: Option<WindowId>) {
        self.tidy_tmux();
        let live: HashSet<ContentId> = self.session.panes().map(|(p, _)| p.content).chain(self.shut.alive()).collect();
        self.consoles.retain(|id, _| live.contains(id));
        // Nobody is told of the windows further on if all that is left runs without a daemon.
        self.host.let_go();
        self.edited.tidy(|id| live.contains(&id));
        self.hosts.keep_only(|id| live.contains(&id));
        self.asleep.retain(|id, _| live.contains(id));
        let made = Console::made();
        self.wake_shown(event_loop);
        // Shells that began just now may be in any window.
        let only = only.filter(|_| Console::made() == made);
        self.changed();
        self.tell_where();
        self.together.retain(|c| self.session.panes().any(|(p, _)| p.content == *c));
        let dropped = self.dropdown.window;
        if dropped.is_some_and(|id| self.session.window(id).is_none()) {
            self.drop_from_screen();
        }
        let kept = self.needed_for_drag();
        let stays = |w: &mut Window| self.session.window(w.id).is_some() || Some(w.id) == kept;
        let gone: Vec<_> = self.windows.extract_if(.., |w| !stays(w)).collect();
        if self.settings.now.remember && let Some(look) = gone.iter().rfind(|w| Some(w.id) != dropped).map(|w| Look::of(w, self.settings.now.text_size)) {
            self.remember_look(look);
        }
        self.parting.close(gone.into_iter());
        let mut result = Ok(());
        for window in &mut self.windows {
            if let Some(shown) = self.session.window(window.id) {
                // One that shows a program of the changed window has to follow its size.
                let shares = || shown.active().panes().iter().any(|p| self.consoles.get(&p.content).is_some_and(|c| c.pane.common().is_some()));
                if only.is_some_and(|id| id != window.id) && !shares() {
                    continue;
                }
                window.barred = window.shows_bar(shown.tabs().len());
                result = result.and(window.arrange(shown.active(), &mut self.consoles, &self.text));
            }
        }
        self.note(result);
        self.tell_tmux();
        self.list_app();
        self.give_keyboard();
        self.look_for_waiting();
        self.dropdown.window = self.dropdown.window.filter(|id| self.session.window(*id).is_some());
        if self.windows.is_empty() && !self.dropdown.holds() {
            // A quick terminal that no key reaches, as another app has the key, may be left hidden.
            if self.dropdown.window.is_some() && !self.shut.quits { self.quit_unseen(event_loop) } else { event_loop.exit() }
        }
    }

    /// Tells programs when they get the keyboard and when they lose it.
    pub fn give_keyboard(&mut self) {
        let focused = self.windows.iter().position(|w| w.focused);
        let now = focused.and_then(|at| self.current_pane(at)).map(|p| p.content);
        if now != self.keyboard {
            for (content, has) in [(self.keyboard, false), (now, true)] {
                if let Some(console) = content.and_then(|c| self.consoles.get(&c)) {
                    console.focus(has);
                }
            }
            self.keyboard = now;
        }
        match focused {
            Some(at) => self.windows[at].light(),
            None => self.keying.lose(),
        }
    }

    /// What a new pane runs: what the command names, or the program of its profile.
    /// The profile is the one named, or that of the pane it comes from, or the usual. The
    /// machine is the one named, or that of a named profile, or that of the pane it follows.
    pub fn spec(&self, given: &Values, beside: Option<Beside>, from: Option<String>) -> Result<(Spec, Option<String>)> {
        let named = given.get("profile").and_then(Value::as_str);
        if let Some(name) = named.filter(|n| !self.settings.profiles().any(|p| p == *n)) {
            bail!("Profile \"{name}\" was not found in your settings. Check the name or add it.");
        }
        let name = named.map(String::from).or(from).or_else(|| self.settings.now.profile.clone());
        let words = given.get("command").and_then(Value::as_array).into_iter().flatten();
        let command: Vec<String> = words.filter_map(Value::as_str).map(String::from).collect();
        let host = match (given.get("host").and_then(Value::as_str), named, &beside) {
            (Some(host), ..) => Some(host.to_string()).filter(|h| !h.is_empty()),
            (None, None, Some(beside)) => beside.host.clone(),
            _ => self.settings.profile(&self.registry, name.as_deref()).host,
        };
        let there = |b: Beside| b.directory.filter(|_| b.host == host);
        let runs = if command.is_empty() { self.settings.profile(&self.registry, name.as_deref()).command } else { Vec::clone(&command) };
        let system = installed::system_of(&runs);
        // Nor can one of Linux be on Windows. To another system it means nothing.
        let theirs = system.is_some() && given.get("directory").and_then(Value::as_str).is_some_and(|d| d.starts_with(['/', '~']));
        let beside = beside.filter(|b| b.system.is_none() || b.system.as_deref() == system);
        let directory = folder(given, host.is_some() || theirs)?.or(beside.and_then(there));
        let spec = Spec { command, directory, environment: self.options.spec.environment.clone(), host, marks: false, systems_console: false, inherited: None };
        Ok((self.profiled(spec, name.as_deref()), name))
    }

    /// Fills what is left open with what the profile says, which is meant for its own machine.
    pub fn profiled(&self, mut spec: Spec, profile: Option<&str>) -> Spec {
        let profile = self.settings.profile(&self.registry, profile);
        if spec.host != profile.host {
            return spec;
        }
        if spec.command.is_empty() {
            spec.command = profile.command;
        }
        spec.directory = spec.directory.or(profile.directory);
        // What the app itself hands on is not the person's to lose by accident.
        for (name, value) in profile.environment {
            spec.environment.entry(name).or_insert(Some(value));
        }
        spec
    }

    /// What the first pane runs.
    pub fn first(&self) -> Spec {
        self.begun(self.options.spec.clone())
    }

    /// Fills what a start left open.
    pub fn begun(&self, mut spec: Spec) -> Spec {
        let usual = self.settings.profile(&self.registry, self.settings.now.profile.as_deref());
        // A command that is given is one of this machine.
        spec.host = usual.host.filter(|_| spec.command.is_empty());
        spec.directory = if spec.host.is_some() { None } else { starting(spec.directory, usual.directory, settings::home()) };
        self.profiled(spec, self.settings.now.profile.as_deref())
    }

    /// What a window runs that nobody said more of.
    pub fn usual(&self, command: Vec<String>) -> Spec {
        self.begun(Spec { command, directory: None, ..self.options.spec.clone() })
    }

    /// Whether nobody said what to open.
    pub fn is_plain(&self) -> bool {
        self.options.spec.command.is_empty() && self.options.typed.is_none() && !self.options.spec.directory.as_ref().is_some_and(is_chosen)
    }

    fn split(&mut self, event_loop: &ActiveEventLoop, pane: PaneId, side: Side, spec: &Spec, profile: Option<String>) -> Result<PaneId> {
        // Splitting the same way again gives equal parts, unless the person has
        // chosen sizes.
        let even = self.session.spot(pane).and_then(|s| self.session.tab(s.tab)).is_some_and(|t| is_even(t.float_of(pane).map_or(t.root(), |f| f.root()), pane));
        let own = self.is_of_tmux(pane);
        let kept = self.order_of(pane);
        let opened = self.open(event_loop, Place::Beside(pane, side), spec, profile)?;
        if let Some(kept) = kept {
            self.stand_again(&kept);
            self.settle(event_loop);
        } else if even && !own {
            self.session.equalise(Part::Pane(opened))?;
            self.settle(event_loop);
        }
        Ok(opened)
    }

    /// A split runs the shell that was chosen for the pane beside it, as it keeps its profile.
    fn with_shell_of(&self, pane: PaneId, given: &Values) -> Values {
        let mut given = given.clone();
        let chosen = self.content(pane).filter(|c| self.hosts.of(*c).is_none()).and_then(|c| self.consoles.get(&c)).map(|c| self.chosen_shell(c));
        if ["command", "profile", "host"].iter().all(|n| given.get(*n).is_none_or(|v| v.is_null() || *v == json!([]))) && let Some(shell) = chosen.filter(|s| !s.is_empty()) {
            given.insert("command".into(), json!(shell));
        }
        given
    }

    pub fn close(&mut self, event_loop: &ActiveEventLoop, part: Part) -> Result<()> {
        let kept = if let Part::Pane(pane) = part { self.order_of(pane) } else { None };
        self.session.close(part)?;
        kept.iter().for_each(|k| self.stand_again(k));
        self.settle(event_loop);
        Ok(())
    }

    /// The tab that is `by` further along the bar, going round at its ends.
    fn tab_after(&self, at: usize, by: i64) -> Option<TabId> {
        let window = self.session.window(self.windows[at].id)?;
        let place = window.tabs().iter().position(|t| t.id() == window.active().id())? as i64;
        Some(window.tabs()[(place + by).rem_euclid(window.tabs().len() as i64) as usize].id())
    }
}

/// Where the first shell starts: in the folder the app was started in if somebody chose that.
fn starting(from: Option<PathBuf>, usual: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    from.clone().filter(is_chosen).or(usual).or(home).or(from)
}

/// From a menu, a program starts at home or at the root, which nobody chose. On Windows it
/// starts in its own folder or in one of the system then.
fn is_chosen(directory: &PathBuf) -> bool {
    let system = |name| std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join(name));
    let own = || std::env::current_exe().ok()?.parent().map(PathBuf::from);
    let usual = if cfg!(windows) { [own(), system("System32"), system("")] } else { [const { None }; 3] };
    // One folder can be written in several ways there, which the system knows.
    let whole = |folder: &PathBuf| if cfg!(windows) { folder.canonicalize().unwrap_or_else(|_| folder.clone()) } else { folder.clone() };
    let directory = whole(directory);
    directory.parent().is_some() && !usual.into_iter().flatten().chain(settings::home()).any(|u| whole(&u) == directory)
}

/// The one that was named. A shell that starts elsewhere without a word would run there
/// what was meant for this one.
fn folder(given: &Values, far: bool) -> Result<Option<PathBuf>> {
    let Some(named) = given.get("directory").and_then(Value::as_str) else { return Ok(None) };
    if far {
        // Whether it is there is found out there.
        return Ok(Some(named.into()));
    }
    let folder = settings::expanded(named);
    if !folder.is_dir() {
        bail!("The folder \"{named}\" does not exist. Create it or choose another folder.");
    }
    Ok(Some(folder))
}

const SIDES: [(&str, Side); 4] = [("left", Side::Left), ("right", Side::Right), ("up", Side::Top), ("down", Side::Bottom)];

/// A name as it may stand in a title bar. Whoever drives the app can give one, and so can a
/// file from someone else, so controls, which have become commands elsewhere, and endless ones
/// stay out.
pub fn clean(name: &str) -> String {
    const MOST: usize = 200;
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let mut left = MOST;
    // Whole signs, as half an emoji is another one.
    let fits = |sign: &&str| left.checked_sub(sign.chars().count()).map(|rest| left = rest).is_some();
    name.trim().graphemes(true).take_while(fits).collect::<String>().trim_end().into()
}

/// Whether the driver may be loaded, `drew` being whether there was a picture. The system's
/// loader holds a lock meanwhile, some 11 ms on the test laptop, and whatever needs that too
/// waits, as each variable of a thread does that is tidied up at its end when it is first used.
/// The first picture uses many things for the first time, so it goes before. A window that opens
/// minimized has none, and where the driver has no thread of its own nothing runs beside it.
fn may_start(drew: bool, minimized: bool) -> bool {
    drew || minimized || !system::DRAWS_ANYWHERE
}

fn side(given: &Values) -> Side {
    SIDES.iter().find(|s| given.get("side").and_then(Value::as_str) == Some(s.0)).map_or(Side::Right, |s| s.1)
}

fn number() -> Kind {
    Kind::Integer { min: 0, max: i64::MAX }
}

fn id() -> Kind {
    number().optional()
}

/// Lets a command be about another pane than the current one.
pub fn naming_pane(schema: Schema) -> Schema {
    schema.with_default("pane", id(), Value::Null, "ID of the pane to act on. Defaults to the current pane.")
}

/// What a command that opens a pane can be told of what runs there.
pub fn program(schema: Schema) -> Schema {
    schema.with_default("directory", Kind::Path.optional(), Value::Null, "Folder where the shell or program starts.").with_default("command", Kind::Text.list(), json!([]), "Program and arguments to run instead of the shell.").with_default("profile", Kind::Text.optional(), Value::Null, "Name of the profile to use.").with_default("host", Kind::Text.optional(), Value::Null, "Remote host to run on, as you would type it after `ssh`. An empty string uses this computer.")
}

pub fn commands() -> Vec<Declared> {
    let pane = naming_pane;
    let tab = || Schema::default().with_default("tab", id(), Value::Null, "ID of the tab to act on. Defaults to the current tab.");
    let toward = |s: Schema, default| s.with_default("side", Kind::choice(&SIDES.map(|s| s.0)), default, "Direction: `left`, `right`, `up`, or `down`.");
    let by = |help| Schema::default().with_default("by", Kind::Integer { min: -1000, max: 1000 }, 1, help);
    let none = Schema::default;
    vec![
        act("window.new", "Open new window", "Windows", Effect::Risks, program(none()), |app, event_loop, at, given| {
            // While only the drop-down is left there is no pane to follow.
            let beside = app.settings.now.follows.window.then(|| app.beside_meant(at, &Values::new()).ok()).flatten();
            let (spec, profile) = app.spec(given, beside, None)?;
            let pane = app.open(event_loop, Place::NewWindow, &spec, profile)?;
            Ok(json!(app.session.spot(pane).map(|s| s.window.0)).into())
        }).anywhere(),
        act("window.close", "Close window", "Windows", Effect::Risks, none(), |app, event_loop, at, _| {
            app.close_window(event_loop, app.windows[at].id)?;
            Ok(Outcome::DONE)
        }).ends(Ends::Window),
        act("tab.new", "Open new tab", "Tabs", Effect::Risks, program(none()), |app, event_loop, at, given| {
            if app.settings.now.follows.tab && tmux::is_plain(given) && app.ask_tmux_window(app.tab_meant(at, &Values::new())?, Talk::new_window) {
                return Ok(Outcome::DONE);
            }
            let beside = if app.settings.now.follows.tab { Some(app.beside_meant(at, &Values::new())?) } else { None };
            let (spec, profile) = app.spec(given, beside, None)?;
            let window = app.session.window(app.windows[at].id).context("The window was not found. It may have been closed.")?;
            let place = Place::Bar(window.id(), window.tabs().len());
            let pane = app.open(event_loop, place, &spec, profile)?;
            Ok(json!(app.session.spot(pane).map(|s| s.tab.0)).into())
        }),
        act("tab.close", "Close tab", "Tabs", Effect::Risks, tab(), |app, event_loop, at, given| {
            app.shut(event_loop, Part::Tab(app.tab_meant(at, given)?))?;
            Ok(Outcome::DONE)
        }).ends(Ends::Tab),
        act(
            "tab.rename",
            "Rename tab",
            "Tabs",
            Effect::Arranges,
            tab()
                .with_default("name", Kind::Text.optional(), Value::Null, "Name to set. An empty string removes it so programs set the title again. If omitted, a dialog asks for one.")
                .with_default("auto", Kind::Bool, false, "Mark the name as automatic so it never replaces a name typed manually."),
            |app, event_loop, at, given| {
                let tab = app.tab_meant(at, given)?;
                let auto = given.get("auto").and_then(Value::as_bool).unwrap_or_default();
                let was = app.session.tab(tab).and_then(|t| t.named().cloned());
                match given.get("name").and_then(Value::as_str).map(clean) {
                    None if auto => bail!("Cannot mark a tab name as automatic without a name. Pass a name argument."),
                    Some(name) if auto => app.session.name_tab_for_now(tab, Some(name).filter(|n| !n.is_empty()))?,
                    Some(name) if app.ask_tmux_window(tab, { let name = name.clone(); move |talk, window| talk.rename(window, &name) }) => {}
                    Some(name) => app.session.name_tab(tab, Some(name).filter(|n| !n.is_empty()))?,
                    None => app.ask_for_name(at, tab)?,
                }
                let now = app.session.tab(tab).and_then(|t| t.named().cloned());
                if now != was {
                    app.settle(event_loop);
                    let window = app.session.windows().iter().find(|w| w.tabs().iter().any(|t| t.id() == tab)).map(|w| w.id().0);
                    let name = now.as_ref().map(ori_mux::Name::text);
                    app.emit("tab.renamed", &json!({ "window": window, "tab": tab.0, "name": name, "auto": now.as_ref().is_some_and(|n| n.is_auto()) }));
                }
                Ok(Outcome::DONE)
            },
        ),
        act("tab.show", "Switch to specific tab", "Tabs", Effect::Arranges, none().required("tab", number(), "ID of the tab to bring to the front in its window. The tab can be in any window. Required."), |app, event_loop, at, given| {
            app.session.focus_tab(app.tab_meant(at, given)?)?;
            app.settle_chosen(event_loop);
            Ok(Outcome::DONE)
        }).unlisted(),
        act(
            "tab.select",
            "Switch to tab by position",
            "Tabs",
            Effect::Arranges,
            none().required("number", Kind::Integer { min: -1000, max: 1000 }, "Position in the tab bar, starting at 1. Use -1 for the last position."),
            |app, event_loop, at, given| {
                let tabs = app.session.window(app.windows[at].id).context("The window was not found. It may have been closed.")?.tabs();
                let number = given["number"].as_i64().unwrap_or(1);
                let index = if number < 0 { tabs.len() as i64 + number } else { number - 1 };
                // A key for a tab that is not there does nothing.
                if let Some(id) = usize::try_from(index).ok().and_then(|i| tabs.get(i)).map(|t| t.id()) {
                    app.session.focus_tab(id)?;
                    app.settle_chosen(event_loop);
                }
                Ok(Outcome::DONE)
            },
        ),
        act("tab.go", "Switch to a tab left or right", "Tabs", Effect::Arranges, by("Number of tabs to step right. Negative values step left.").named_for([("Switch to next tab", json!(1)), ("Switch to previous tab", json!(-1))]), |app, event_loop, at, given| {
            if let Some(tab) = app.tab_after(at, given["by"].as_i64().unwrap_or(1)) {
                app.session.focus_tab(tab)?;
                app.settle_chosen(event_loop);
            }
            Ok(Outcome::DONE)
        }),
        act("tab.move", "Move tab left or right", "Tabs", Effect::Arranges, by("Number of positions to shift right. Negative values shift left.").named_for([("Move tab right", json!(1)), ("Move tab left", json!(-1))]), |app, event_loop, at, given| {
            let window = app.session.window(app.windows[at].id).context("The window was not found. It may have been closed.")?;
            let place = window.tabs().iter().position(|t| t.id() == window.active().id()).unwrap_or(0) as i64;
            let to = (place + given["by"].as_i64().unwrap_or(1)).clamp(0, window.tabs().len() as i64 - 1);
            if to != place {
                // Places are counted before the tab is taken out.
                let before = if to > place { to + 1 } else { to } as usize;
                app.session.rearrange(Part::Tab(window.active().id()), Place::Bar(window.id(), before))?;
                app.settle(event_loop);
            }
            Ok(Outcome::DONE)
        }),
        act("pane.split", "Split pane", "Panes", Effect::Risks, program(pane(toward(none(), "right"))).called(&["Split pane left", "Split pane right", "Split pane above", "Split pane below"]), |app, event_loop, at, given| {
            let follows = app.settings.now.follows.split;
            let pane = app.meant(at, given)?;
            if follows && tmux::is_plain(given) && app.split_tmux(pane, side(given)) {
                return Ok(Outcome::DONE);
            }
            let beside = if follows { Some(app.beside_meant(at, given)?) } else { None };
            let from = app.console(at, given)?.profile.clone();
            let given = &app.with_shell_of(pane, given);
            let (spec, profile) = app.spec(given, beside, from)?;
            Ok(json!(app.split(event_loop, pane, side(given), &spec, profile)?.0).into())
        }),
        act("pane.close", "Close pane", "Panes", Effect::Risks, pane(none()), |app, event_loop, at, given| {
            app.shut(event_loop, Part::Pane(app.meant(at, given)?))?;
            Ok(Outcome::DONE)
        }).ends(Ends::Pane),
        act("pane.swap", "Swap with neighboring pane", "Panes", Effect::Arranges, toward(none(), "right").called(&["Swap with pane to the left", "Swap with pane to the right", "Swap with pane above", "Swap with pane below"]), |app, event_loop, at, given| {
            let window = &app.windows[at];
            let tab = app.session.window(window.id).context("The window was not found. It may have been closed.")?.active();
            if let Some(other) = tab.neighbour(side(given), &window.frame()) {
                app.rearrange(event_loop, Part::Pane(tab.focused()), Place::Swap(other))?;
            }
            Ok(Outcome::DONE)
        }),
        act("pane.join", "Move pane next to another pane", "Panes", Effect::Arranges, pane(toward(none(), "right")).required("to", Kind::Integer { min: 0, max: i64::MAX }, "ID of the pane to place it next to."), |app, event_loop, at, given| {
            let to = PaneId(given["to"].as_u64().unwrap_or(0));
            app.rearrange(event_loop, Part::Pane(app.meant(at, given)?), Place::Beside(to, side(given)))?;
            Ok(Outcome::DONE)
        }),
        act("pane.to_tab", "Move pane to new tab", "Panes", Effect::Arranges, pane(none()), |app, event_loop, at, given| {
            let pane = app.meant(at, given)?;
            let spot = app.session.spot(pane).context("The pane was not found. It may have been closed.")?;
            let tabs = app.session.window(spot.window).context("The window was not found. It may have been closed.")?.tabs();
            let after = tabs.iter().position(|t| t.id() == spot.tab).map_or(tabs.len(), |i| i + 1);
            app.rearrange(event_loop, Part::Pane(pane), Place::Bar(spot.window, after))?;
            Ok(Outcome::DONE)
        }),
        act("pane.to_window", "Move pane to new window", "Panes", Effect::Arranges, pane(none()), |app, event_loop, at, given| {
            app.rearrange(event_loop, Part::Pane(app.meant(at, given)?), Place::NewWindow)?;
            Ok(Outcome::DONE)
        }),
        act(
            "tab.to_window",
            "Move tab to new window",
            "Tabs",
            Effect::Arranges,
            tab().with_default("window", id(), Value::Null, "ID of the window to move it to. If omitted, a new window opens."),
            |app, event_loop, at, given| {
                let to = given["window"].as_u64().map(WindowId);
                let place = match to {
                    Some(id) => Place::Bar(id, app.session.window(id).context("The window was not found. It may have been closed.")?.tabs().len()),
                    None => Place::NewWindow,
                };
                app.rearrange(event_loop, Part::Tab(app.tab_meant(at, given)?), place)?;
                Ok(Outcome::DONE)
            },
        ),
        act("pane.show", "Switch to pane", "Panes", Effect::Arranges, none().required("pane", number(), "ID of the pane to focus for keyboard input. The pane can be in any tab or window, and its tab is brought to the front in that window. Required."), |app, event_loop, at, given| {
            app.session.focus_pane(app.meant(at, given)?)?;
            app.settle_chosen(event_loop);
            Ok(Outcome::DONE)
        }).unlisted(),
        act("pane.go", "Focus neighboring pane", "Panes", Effect::Arranges, toward(none(), "right").called(&["Focus pane to the left", "Focus pane to the right", "Focus pane above", "Focus pane below"]), |app, event_loop, at, given| {
            let window = &app.windows[at];
            let tab = app.session.window(window.id).context("The window was not found. It may have been closed.")?.active();
            if let Some(pane) = tab.neighbour(side(given), &window.frame()) {
                app.session.focus_pane(pane)?;
                app.settle_chosen(event_loop);
            }
            Ok(Outcome::DONE)
        }),
        act(
            "pane.variable",
            "Stores a named value on a pane for plugins and shortcuts to read",
            "Scripting",
            Effect::Arranges,
            pane(Schema::default().required("name", Kind::Text, "Name of the variable. Programs can set the same variables using iTerm2's `SetUserVar` sequence.")).with_default("value", Kind::Text.optional(), Value::Null, "Value to set. Omit to remove the variable."),
            |app, _, at, given| {
                let content = app.pane_meant(at, given)?.content;
                let words = |name: &str| given.get(name).and_then(Value::as_str);
                app.set_variable(content, words("name").unwrap_or_default(), words("value"));
                Ok(Outcome::DONE)
            },
        ),
        act("pane.zoom", "Expand or restore pane", "Panes", Effect::Arranges, tab(), |app, event_loop, at, given| {
            let tab = app.tab_meant(at, given)?;
            if app.ask_tmux_active(tab, Talk::zoom) {
                return Ok(Outcome::DONE);
            }
            let zoomed = app.session.toggle_zoom(tab)?;
            app.settle(event_loop);
            Ok(json!(zoomed).into())
        }),
        act(
            "pane.resize",
            "Resize pane",
            "Panes",
            Effect::Arranges,
            pane(toward(none(), "right")).called(&["Resize pane left", "Resize pane right", "Resize pane up", "Resize pane down"]).with_default("by", Kind::Integer { min: 1, max: 1000 }, 2, "Distance in character cells."),
            |app, event_loop, at, given| {
                let (pane, side) = (app.meant(at, given)?, side(given));
                if app.stretch_tmux(pane, side, given["by"].as_u64().unwrap_or(1) as u16) {
                    return Ok(Outcome::DONE);
                }
                let window = &app.windows[at];
                let cell = if matches!(side, Side::Left | Side::Right) { window.cells.width } else { window.cells.height };
                let by = given["by"].as_i64().unwrap_or(1) as u32 * cell as u32;
                // At the edge of the tab, or as far as it goes, there is nothing to do.
                if app.session.nudge(pane, side, by, &window.frame()).is_ok() {
                    app.settle(event_loop);
                }
                Ok(Outcome::DONE)
            },
        ),
        act("pane.even", "Equalize pane sizes", "Panes", Effect::Arranges, tab(), |app, event_loop, at, given| {
            let tab = app.tab_meant(at, given)?;
            if app.ask_tmux_active(tab, Talk::even) {
                return Ok(Outcome::DONE);
            }
            app.session.equalise(Part::Tab(tab))?;
            app.settle(event_loop);
            Ok(Outcome::DONE)
        }),
    ]
}

#[cfg(test)]
mod folders {
    use super::*;

    #[test]
    fn a_pane_starts_where_it_was_told_to_or_not_at_all() {
        let of = |path: Value| folder(&Values::from_iter([("directory".to_string(), path)]), false);
        assert_eq!(of(Value::Null).unwrap(), None);
        assert_eq!(of(json!("~")).unwrap(), settings::home());
        let here = env!("CARGO_MANIFEST_DIR");
        assert_eq!(of(json!(here)).unwrap(), Some(here.into()));
        for bad in [format!("{here}/nothing here"), format!("{here}/Cargo.toml")] {
            assert!(of(json!(bad)).unwrap_err().to_string().contains(&bad));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_makes_a_window_of_its_own_needs_none() {
        let registry = crate::commands::registry();
        for id in ["window.new", "tab.reopen", "workspace.last"] {
            assert!(registry.command(id).unwrap().handler.traits().anywhere, "{id}");
        }
    }

    #[test]
    fn bringing_a_tab_or_pane_to_the_front_needs_to_be_told_which() {
        let registry = crate::commands::registry();
        for (id, which) in [("tab.show", "tab"), ("pane.show", "pane")] {
            let ready = |mut given: Values| registry.prepare(id, &mut given).map(drop).map_err(|e| e.to_string());
            assert!(ready(Values::new()).unwrap_err().contains(&format!("{which}: required but missing")), "{id}");
            assert!(ready(Values::from_iter([(which.to_string(), Value::Null)])).is_err(), "{id}");
            assert_eq!(ready(Values::from_iter([(which.to_string(), json!(3))])), Ok(()), "{id}");
        }
    }

    #[test]
    fn a_place_from_before_counts_only_while_a_screen_is_there() {
        let screens = [(PhysicalPosition::new(0, 0), PhysicalSize::new(1920, 1080), 1.0), (PhysicalPosition::new(1920, 0), PhysicalSize::new(3840, 2160), 2.0)];
        let at = |x, y| placed((x, y), LogicalSize::new(800.0, 600.0), &screens).map(<(i32, i32)>::from);
        assert_eq!(at(100, 50), Some((100, 50)));
        assert_eq!(at(1900, 900), Some((1120, 480)), "all of it is on the screen that has its corner");
        assert_eq!(at(-200, -10), Some((0, 0)), "it hung over the edge");
        assert_eq!(at(5000, 2000), Some((4160, 960)), "it is larger where the scale is");
        assert_eq!(at(-900, 50), None, "that screen is gone");
        assert_eq!(at(i32::MAX, i32::MIN), None);
    }

    #[test]
    fn no_driver_is_loaded_before_the_first_picture() {
        assert_eq!(may_start(false, false), !system::DRAWS_ANYWHERE);
        assert!(may_start(true, false));
        assert!(may_start(false, true), "a minimized window has no picture to wait for");
    }

    #[test]
    fn a_name_brings_no_controls_and_no_half_signs() {
        assert_eq!(clean(" my\twork\r\n"), "mywork");
        assert_eq!(clean("a\x1b]0;b\x07\u{9b}c"), "a]0;bc");
        assert_eq!(clean("\n \x07"), "", "that is none");
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        assert_eq!(clean(family), family);
        assert_eq!(clean(&format!("{}{family}", "x".repeat(195))), format!("{}{family}", "x".repeat(195)));
        assert_eq!(clean(&format!("{}{family}y", "x".repeat(198))), "x".repeat(198));
    }

    #[test]
    fn the_first_shell_starts_where_somebody_chose_or_else_at_home() {
        let (root, home, work) = (PathBuf::from("/"), PathBuf::from("/home/me"), PathBuf::from("/work"));
        let at = |from: &PathBuf, usual: Option<&PathBuf>| starting(Some(from.clone()), usual.cloned(), Some(home.clone())).unwrap();
        assert_eq!(at(&root, None), home, "a Mac starts apps at the root");
        assert_eq!(at(&root, Some(&work)), work);
        assert_eq!(at(&work, None), work);
        assert_eq!(at(&work, Some(&home)), work);
        assert_eq!(starting(Some(root.clone()), None, None), Some(root), "there is no home to go to");
    }

    /// A double click starts it in its own folder, and the search of the system in one of that.
    #[cfg(windows)]
    #[test]
    fn a_folder_that_windows_starts_programs_in_is_no_choice() {
        let own = std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let written = |folder: &PathBuf| {
            let text = folder.to_str().unwrap().to_string();
            [text.to_uppercase(), text.to_lowercase(), format!(r"\\?\{text}"), format!(r"{text}\")].map(PathBuf::from)
        };
        for folder in [&own, &system, &system.join("System32"), &settings::home().unwrap()] {
            for way in written(folder) {
                assert!(!is_chosen(&way), "{}", way.display());
            }
        }
        for folder in [system.join("Temp"), own.join("inside"), system.join("nothing here")] {
            assert!(is_chosen(&folder), "{}", folder.display());
        }
    }

    #[test]
    fn a_window_stays_in_the_free_part_of_its_screen() {
        let free = (PhysicalPosition::new(0.0, 40.0), PhysicalSize::new(1280.0, 712.0));
        let at = |x, y, width, height| <(i32, i32)>::from(inside(PhysicalPosition::new(x, y), PhysicalSize::new(width, height), free));
        assert_eq!(at(26, 66, 900, 600), (26, 66), "one that fits stays");
        assert_eq!(at(26, 66, 900, 700), (26, 52), "it goes up");
        assert_eq!(at(500, 0, 900, 100), (380, 40), "to the left, and below a bar");
        assert_eq!(at(26, 66, 2000, 900), (0, 40), "one that is too large shows its upper left corner");
    }
}
