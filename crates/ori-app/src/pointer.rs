//! What the pointer does: which part of a window it is on, and what a press
//! there takes hold of.

use crate::app::App;
use crate::choosing::chooses;
use crate::chrome::Area;
use crate::clipboard::Which;
use crate::drag::THRESHOLD;
use crate::overlay::Open;
use crate::panecare::Follower;
use crate::screen::Spot;
use crate::console::{Clicked, Console, DOUBLE_CLICK};
use crate::window::{Hold, Under};
use ori_core::Values;
use ori_mux::{Axis, Carried, ContentId, Divider, PaneId, Part};
use ori_vt::input::{Button, Mods};
use serde_json::json;
use std::time::{Duration, Instant};
use winit::dpi::PhysicalPosition;
use winit::event::{MouseScrollDelta, TouchPhase};
use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

/// Held to drag a pane by any part of it, so no handle has to cover text.
pub const DRAG: Mods = if cfg!(target_os = "macos") { Mods::SUPER.with(Mods::ALT) } else { Mods::CTRL.with(Mods::ALT) };

/// Between two steps of a selection that goes on by itself.
const PULL: Duration = Duration::from_millis(30);

/// A click so soon after the window got the keyboard is the one that gave it.
const WAKING: Duration = Duration::from_millis(200);

/// Whether the window can be moved by a part of its bar. A full bar has little else left than
/// its buttons. Whoever pulls away from one of the window's own, or from the cross of a tab,
/// wants to take the press back.
fn moves_window(area: Area) -> bool {
    matches!(area, Area::Bar | Area::Button("tab.new" | "tab.list" | "pane.split" | "settings.open"))
}

/// Whether a press has become a pull. A mere click must not begin a move: Windows takes a
/// maximized window for pulled off its place by it.
fn pulls(from: (f64, f64), to: (f64, f64), scale: f64) -> bool {
    (to.0 - from.0).hypot(to.1 - from.1) >= THRESHOLD * scale
}

fn along(divider: &Divider, (x, y): (f64, f64)) -> i32 {
    if divider.axis == Axis::Row { x as i32 } else { y as i32 }
}

fn start(divider: &Divider) -> i32 {
    if divider.axis == Axis::Row { divider.rect.x } else { divider.rect.y }
}

/// What a press or a pointer held still goes by.
#[derive(Default)]
pub struct Pointing {
    /// The pane in which a selection is held beyond the text, and when it goes on.
    pulled: Option<(ContentId, Instant)>,
    /// Since when a window has the keyboard.
    awake: Option<Instant>,
    /// Whether the last press was in a pane that had the keyboard already. Others only
    /// bring the pane to the front.
    settled: bool,
    /// Less than a notch that fingers went, for what the wheel is bound to.
    pub turned: f64,
    /// Where it goes, for a keyboard that follows it.
    pub follower: Follower,
}

impl Pointing {
    pub fn due(&self) -> Option<Instant> {
        self.pulled.map(|p| p.1)
    }

    /// A window got the keyboard or lost it.
    pub fn wake(&mut self, focused: bool) {
        self.awake = focused.then(Instant::now);
    }
}

impl App {
    pub fn moved(&mut self, event_loop: &ActiveEventLoop, at: usize, to: (f64, f64), mods: Mods) {
        let window = &mut self.windows[at];
        let from = std::mem::replace(&mut window.pointer, to);
        // Some systems tell of a pointer that rests as if it had moved.
        if from != to {
            window.hide_pointer(false);
        }
        let held = window.hold.map(|h| h.1);
        let under = window.at(to.0 as i32, to.1 as i32);
        // Only a pointer that moves selects: one that just lies there when a
        // list opens under it means nothing.
        if let (Some(picker), Under::Area(Area::Row(row))) = (window.overlay.as_mut().and_then(|o| o.picker_mut()), under)
            && picker.select(row)
        {
            window.refresh_overlay();
            self.try_on(at);
        }
        if held.is_some() {
            // What arrives for the drags would pile up during a long selection.
            self.watch_presses(event_loop, at);
        }
        match held {
            Some(Hold::List(grip)) => return self.widen_list(at, to.0 as i32 - grip),
            Some(Hold::Divider(divider, grip)) => return self.drag_divider(at, &divider, along(&divider, to) - grip),
            Some(Hold::Float(id, grip, by)) => return self.drag_float(at, id, grip, (to.0 as i32 - by.0, to.1 as i32 - by.1)),
            Some(Hold::Pane(pane)) => return self.moved_in(at, pane, mods),
            Some(Hold::Scrollbar(pane, grip)) => return self.drag_bar(at, pane, grip, to.1 as i32),
            Some(Hold::Part(part, start)) => return self.drag(event_loop, at, Carried::Part(part), start),
            Some(Hold::Group(id, start)) => return self.drag(event_loop, at, Carried::Group(id), start),
            Some(Hold::Area(Area::Setting(Spot::Slide(i)))) => return self.slide_to(event_loop, at, i),
            Some(Hold::Area(Area::Theme(spot))) if spot.is_pulled() => return self.pull_color(at, spot, false),
            // One that fills the screen has nowhere to go.
            Some(Hold::Bar(_, from)) if pulls(from, to, self.windows[at].handle.scale_factor()) && self.windows[at].handle.fullscreen().is_none() => {
                let window = &mut self.windows[at];
                // The window system takes over from here, and keeps the end of the press to
                // itself. The press is no click any more, even if it refuses.
                window.hold = None;
                // A click after it is no second one.
                window.pressed = None;
                return window.drag_away();
            }
            Some(Hold::Area(_) | Hold::Bar(..) | Hold::Link(_)) | None => {}
        }
        let window = &mut self.windows[at];
        // Not while something is held: a selection may end at the edge of the screen.
        window.reveal(Some((to.0 as i32, to.1 as i32)));
        let before = window.point(under);
        if self.settings.now.keyboard_follows {
            self.keyboard_follows(event_loop, at, before, from, under);
        }
        self.watch_presses(event_loop, at);
        if let Under::Pane(pane) = before
            && before != under
        {
            self.left_pane(pane, mods);
        }
        if let Under::Pane(pane) = under {
            self.moved_in(at, pane, mods);
        }
        self.look_under(at, mods);
        let icon = match under {
            Under::Edge(direction) => direction.into(),
            Under::ListEdge => CursorIcon::ColResize,
            Under::Divider(d) if d.axis == Axis::Row => CursorIcon::ColResize,
            Under::Divider(_) => CursorIcon::RowResize,
            Under::Float(_, grip) => grip.icon(),
            Under::Handle(_) => CursorIcon::Grab,
            Under::Area(_) | Under::Scrollbar(_) | Under::Nothing => CursorIcon::Default,
            Under::Pane(pane) => self.icon(pane, mods),
        };
        self.windows[at].shape_pointer(icon);
    }

    /// The keys that are held changed under a pointer that rests.
    pub fn point_again(&mut self, at: usize, mods: Mods) {
        let Under::Pane(pane) = self.windows[at].under else { return };
        self.look_under(at, mods);
        let icon = self.icon(pane, mods);
        self.windows[at].shape_pointer(icon);
    }

    /// What the pointer looks like over a pane: that a click leads somewhere, else what the
    /// program asked for, unless a held Shift keeps the pointer from it.
    fn icon(&self, pane: PaneId, mods: Mods) -> CursorIcon {
        let Some(console) = self.content(pane).and_then(|c| self.consoles.get(&c)) else { return CursorIcon::Default };
        let gives = console.gives_pointer(mods);
        if self.leads(pane) || !gives && console.is_on_fold() {
            return CursorIcon::Pointer;
        }
        let wanted = console.pane.with(|t| t.pointer_shape()).filter(|_| !console.is_kept(mods));
        wanted.and_then(|name| name.parse().ok()).unwrap_or(if gives { CursorIcon::Default } else { CursorIcon::Text })
    }

    fn moved_in(&mut self, at: usize, pane: PaneId, mods: Mods) {
        let to = self.windows[at].pointer;
        let Some(content) = self.content(pane) else { return };
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let changed = console.moved(to, mods);
        let pulls = console.pane.outgoing.is_pressed();
        if console.beyond() != 0 && self.pointing.pulled.is_none() {
            self.pointing.pulled = Some((content, Instant::now()));
        }
        if changed {
            self.windows[at].handle.request_redraw();
        }
        if pulls {
            self.pulls_out(at, pane);
        }
    }

    /// Scrolls on under a selection that is held beyond the text, though the pointer
    /// rests. Nothing wakes for it at any other time.
    pub fn pull(&mut self) {
        let now = Instant::now();
        let Some((content, _)) = self.pointing.pulled.filter(|p| p.1 <= now) else { return };
        let on = self.consoles.get_mut(&content).is_some_and(|c| c.pull());
        self.pointing.pulled = on.then(|| (content, now + PULL));
        let spot = self.session.panes().find(|(p, _)| p.content == content).map(|p| p.1.window);
        if on && let Some(window) = self.windows.iter().find(|w| Some(w.id) == spot) {
            window.handle.request_redraw();
        }
    }

    /// Moves the edge of the list of tabs. Every window follows when it is let go.
    fn widen_list(&mut self, at: usize, edge: i32) {
        let window = &mut self.windows[at];
        window.move_list_edge(edge);
        if let Some(shown) = self.session.window(window.id) {
            let result = window.arrange(shown.active(), &mut self.consoles, &self.text);
            self.note(result);
        }
    }

    fn drag_divider(&mut self, at: usize, divider: &Divider, to: i32) {
        if self.move_tmux_divider(at, divider.id, to) {
            return;
        }
        let window = &mut self.windows[at];
        // A refusal means it is as far as it goes, or there already.
        if self.session.move_divider(divider.id, to, &window.frame()).is_ok()
            && let Some(shown) = self.session.window(window.id)
        {
            let result = window.arrange(shown.active(), &mut self.consoles, &self.text);
            self.note(result);
        }
    }

    /// The pointer went out of the window.
    pub fn left(&mut self, at: usize) {
        self.unpoint(at);
        let window = &mut self.windows[at];
        // It comes back with a shape from elsewhere.
        window.shape.forget();
        if window.hold.is_none() {
            window.reveal(None);
            let before = std::mem::replace(&mut window.under, Under::Nothing);
            if before != Under::Nothing {
                window.refresh();
            }
            if let Under::Pane(pane) = before {
                self.left_pane(pane, Mods::default());
            }
        }
    }

    /// The window that a program knows of is its pane.
    fn left_pane(&mut self, pane: PaneId, mods: Mods) {
        if let Some(console) = self.content(pane).and_then(|c| self.consoles.get_mut(&c)) {
            console.left(mods);
        }
    }

    pub fn clicked(&mut self, event_loop: &ActiveEventLoop, at: usize, button: Button, down: bool, mods: Mods) {
        if down { self.pressed_on(event_loop, at, button, mods) } else { self.let_go(event_loop, at, button, mods) }
    }

    fn pressed_on(&mut self, event_loop: &ActiveEventLoop, at: usize, button: Button, mods: Mods) {
        // Without a key a press may begin a selection.
        let leads = mods != Mods::default() && matches!(self.windows[at].under, Under::Pane(pane) if self.leads(pane));
        let window = &mut self.windows[at];
        let ((x, y), now) = (window.pointer, Instant::now());
        // The layout may have changed under a pointer that did not move.
        let under = window.at(x as i32, y as i32);
        window.under = under;
        // What is on the settings screen ends it by itself.
        if !matches!(under, Under::Area(Area::Setting(_))) {
            self.stop_seeking(at);
        }
        let window = &mut self.windows[at];
        if window.overlay.is_some() && !matches!(under, Under::Area(_)) {
            return self.leave_overlay(at);
        }
        let again = window.pressed.is_some_and(|(then, on)| on == under && now.duration_since(then) < DOUBLE_CLICK);
        window.pressed = (!again).then_some((now, under));
        let under = match under {
            Under::Scrollbar(pane) if button == Button::Left && window.hold.is_none() => return self.press_bar(at, pane, y as i32),
            // The other buttons mean the text beside it.
            Under::Scrollbar(pane) => Under::Pane(pane),
            under => under,
        };
        if let Under::Pane(pane) = under
            && button != Button::Left
            && !leads
            && self.press_bound(event_loop, at, pane, button, mods)
        {
            return;
        }
        let window = &mut self.windows[at];
        let hold = match (under, button) {
            // The window system takes over from here, or refuses, and then
            // nothing is lost.
            (Under::Edge(direction), Button::Left) => return window.drag_edge(direction),
            (Under::Area(Area::Bar), Button::Left) if again => return self.double_clicked(event_loop, at),
            (Under::Area(area), Button::Left) if moves_window(area) => Hold::Bar(area, (x, y)),
            (Under::Area(Area::Bar), Button::Right) => return window.handle.show_window_menu(PhysicalPosition::new(x, y)),
            // The other button of the mouse asks what kind.
            (Under::Area(Area::Button("tab.new")), Button::Right) => return self.choose_shell(event_loop, at, "tab"),
            (Under::Area(Area::Button("pane.split")), Button::Right) => return self.choose_shell(event_loop, at, "split"),
            (Under::Area(Area::Tab(id)), Button::Left) => {
                if let Some(through) = chooses(mods) {
                    // A click after it is no second one.
                    window.pressed = None;
                    self.command(event_loop, at, "tab.choose", Values::from_iter([("tab".to_string(), json!(id.0)), ("through".to_string(), json!(through))]));
                    if self.is_chosen(at, id) {
                        // Many choose and drag in one go.
                        self.windows[at].hold = Some((button, Hold::Part(Part::Tab(id), (x, y))));
                    }
                    return;
                }
                window.hold = Some((button, Hold::Part(Part::Tab(id), (x, y))));
                if self.is_chosen(at, id) {
                    // It may begin to drag them all, so the choice waits until it is let go.
                    return;
                }
                return self.command(event_loop, at, "tab.show", tab(id.0));
            }
            (Under::Area(Area::Tab(id) | Area::CloseTab(id)), Button::Middle) => return self.command(event_loop, at, "tab.close", tab(id.0)),
            (Under::Area(Area::Tab(id) | Area::CloseTab(id)), Button::Right) => return self.command(event_loop, at, "tab.menu", tab(id.0)),
            (Under::Area(Area::Group(id)), Button::Right) => return self.command(event_loop, at, "group.menu", group(id.0)),
            (Under::Area(Area::Group(id)), Button::Left) => Hold::Group(id, (x, y)),
            (Under::Area(area), Button::Left) => Hold::Area(area),
            (Under::ListEdge, Button::Left) => Hold::List(x as i32 - window.room().list_edge()),
            (Under::Divider(divider), Button::Left) if again => {
                if self.current(at).is_some_and(|p| self.ask_tmux(p, ori_tmux::Talk::even)) {
                    return;
                }

                let result = self.session.even_out(divider.id);
                self.settle(event_loop);
                return self.note(result.map_err(Into::into));
            }
            (Under::Divider(divider), Button::Left) => Hold::Divider(divider, along(&divider, (x, y)) - start(&divider)),
            (Under::Float(id, grip), Button::Left) => {
                let Some(rect) = window.float(id) else { return };
                Hold::Float(id, grip, grip.offset(rect, (x as i32, y as i32)))
            }
            (Under::Handle(pane), Button::Left) => {
                window.hold = Some((button, Hold::Part(Part::Pane(pane), (x, y))));
                if self.session.focus_pane(pane).is_ok() {
                    self.settle(event_loop);
                }
                return self.windows[at].refresh();
            }
            (Under::Pane(pane), Button::Left) if leads => Hold::Link(pane),
            (Under::Pane(pane), Button::Right) if leads => return self.copy_link(pane),
            (Under::Pane(pane), Button::Left) if mods == DRAG => Hold::Part(Part::Pane(pane), (x, y)),
            (Under::Pane(pane), _) => Hold::Pane(pane),
            _ => return,
        };
        window.hold.get_or_insert((button, hold));
        if let Hold::Area(Area::Setting(Spot::Slide(i))) = hold {
            return self.slide_to(event_loop, at, i);
        }
        if let Hold::Area(Area::Theme(spot)) = hold
            && spot.is_pulled()
        {
            return self.pull_color(at, spot, true);
        }
        if let Hold::Float(id, ..) = hold {
            self.raise_float(event_loop, at, id);
        }
        if let Hold::Pane(pane) = hold {
            // Some systems tell of the keyboard before the click that brought it.
            self.pointing.settled = self.current(at) == Some(pane) && self.windows[at].focused && self.pointing.awake.is_some_and(|a| now.duration_since(a) > WAKING);
            if self.current(at) != Some(pane) && self.session.focus_pane(pane).is_ok() {
                self.settle_chosen(event_loop);
            }
            self.clicked_in(at, pane, button, true, mods);
        } else {
            self.windows[at].refresh();
        }
    }

    fn slide_to(&mut self, event_loop: &ActiveEventLoop, at: usize, i: usize) {
        let window = &self.windows[at];
        let Some((_, line)) = window.areas().into_iter().find(|a| a.0 == Area::Setting(Spot::Slide(i))) else { return };
        let part = (window.pointer.0 - line.x as f64) / line.width.max(1) as f64;
        self.slide_setting(event_loop, at, i, part);
    }

    fn choose_shell(&mut self, event_loop: &ActiveEventLoop, at: usize, place: &str) {
        self.command(event_loop, at, "shell.choose", Values::from_iter([("place".to_string(), json!(place))]));
    }

    fn double_clicked(&mut self, event_loop: &ActiveEventLoop, at: usize) {
        if let Some(command) = self.windows[at].native.double_click() {
            self.command(event_loop, at, command, Values::new());
        }
    }

    fn let_go(&mut self, event_loop: &ActiveEventLoop, at: usize, button: Button, mods: Mods) {
        let window = &mut self.windows[at];
        let hold = window.hold.take_if(|h| h.0 == button).map(|h| h.1);
        // One of the chosen tabs was clicked and not dragged. If that click chose it, that was all.
        let chose = window.pressed.is_none();
        if let Some(Hold::Part(Part::Tab(id), _)) = hold
            && !self.carrying.is_on()
            && self.is_chosen(at, id)
        {
            if !chose {
                self.end_choice(at);
                self.command(event_loop, at, "tab.show", tab(id.0));
            }
            return;
        }
        let window = &mut self.windows[at];
        match hold {
            Some(Hold::Area(area) | Hold::Bar(area, _)) => {
                window.refresh();
                // Moving away before letting go takes the click back.
                match area {
                    // It went along with the pointer already.
                    Area::Setting(Spot::Slide(_)) => {}
                    Area::Theme(spot) if spot.is_pulled() => self.let_go_of_color(at),
                    _ if window.under != Under::Area(area) => {}
                    Area::Button(command) => {
                        if matches!(command, "window.minimize" | "window.maximize") {
                            window.lose_pointer();
                        }
                        self.command(event_loop, at, command, Values::new());
                    }
                    Area::Notice(notice) => self.command(event_loop, at, notice.leads(), Values::new()),
                    Area::CloseTab(id) => self.command(event_loop, at, "tab.close", tab(id.0)),
                    Area::Row(_) => self.choose(event_loop, at),
                    Area::Setting(spot) => self.click_setting(event_loop, at, spot),
                    Area::Theme(spot) => self.click_theme(at, spot),
                    Area::Piece(view, piece) => self.click_view(event_loop, at, view, piece),
                    Area::Tab(_) | Area::Group(_) | Area::Bar | Area::Panel | Area::Pages | Area::Side(_) => {}
                }
            }
            Some(Hold::List(_)) => {
                window.refresh();
                let width = window.style.list.round() as i64;
                self.command(event_loop, at, "settings.set", Values::from_iter([("id".to_string(), json!("tabs.width")), ("value".to_string(), json!(width))]));
            }
            Some(Hold::Divider(..) | Hold::Float(..) | Hold::Scrollbar(..)) => window.refresh(),
            // The second click of two, which may as well have begun a drag.
            Some(Hold::Part(Part::Tab(id), _)) if !self.carrying.is_on() && window.pressed.is_none() => self.command(event_loop, at, "tab.rename", tab(id.0)),
            Some(Hold::Group(id, _)) if !self.carrying.is_on() => {
                window.refresh();
                // Within the way that is no drag yet the pointer may have left it.
                if window.at(window.pointer.0 as i32, window.pointer.1 as i32) == Under::Area(Area::Group(id)) {
                    self.command(event_loop, at, "group.fold", group(id.0));
                }
            }
            Some(Hold::Part(..) | Hold::Group(..)) => self.drop_part(event_loop),
            Some(Hold::Pane(pane)) => {
                self.clicked_in(at, pane, button, false, mods);
                // A plain click goes there too if the person wants that, but not the end
                // of a selection.
                self.look_under(at, mods);
                let selected = self.content(pane).and_then(|c| self.consoles.get(&c)).is_some_and(|c| c.pane.selection.is_some());
                if button == Button::Left && mods == Mods::default() && !selected {
                    if self.leads(pane) {
                        self.go_there(event_loop, at, pane);
                    } else if self.pointing.settled && self.settings.now.click && self.content(pane).and_then(|c| self.consoles.get_mut(&c)).is_some_and(Console::go_to_pointer) {
                        self.windows[at].light();
                    }
                }
            }
            Some(Hold::Link(pane)) => {
                self.look_under(at, mods);
                if self.windows[at].under == Under::Pane(pane) && self.leads(pane) {
                    self.go_there(event_loop, at, pane);
                }
            }
            // Another button than the one that has hold.
            None => {
                if let Some((_, Hold::Pane(pane))) = window.hold {
                    self.clicked_in(at, pane, button, false, mods);
                }
            }
        }
    }

    fn clicked_in(&mut self, at: usize, pane: PaneId, button: Button, down: bool, mods: Mods) {
        self.moved_in(at, pane, mods);
        if down && self.is_finding(at) {
            // The search stays open and gives the keyboard back.
            self.finding(at).into_iter().for_each(|f| f.edit(|f| f.typing = false));
        }
        let Some(content) = self.content(pane) else { return };
        let Some(console) = self.consoles.get_mut(&content) else { return };
        match console.clicked(button, down, mods, &mut self.clipboards) {
            Clicked::Nothing => {}
            Clicked::Changed => self.windows[at].handle.request_redraw(),
            Clicked::Pastes(text) => self.paste(at, Some(content), &text),
            Clicked::Tells => drop(self.tells_of_paste(content, Which::Primary)),
        }
    }

    /// The wheel turns what is under the pointer, not what has the keyboard.
    pub fn wheel(&mut self, event_loop: &ActiveEventLoop, at: usize, delta: MouseScrollDelta, phase: TouchPhase, mods: Mods) {
        let window = &mut self.windows[at];
        let rows = match delta {
            MouseScrollDelta::LineDelta(_, lines) => -(lines * 3.0).round() as isize,
            MouseScrollDelta::PixelDelta(by) => -(by.y / (26.0 * window.scale())).round() as isize,
        };
        if let Some(overlay) = &mut window.overlay {
            match &mut overlay.open {
                Open::List(picker) => picker.scroll(rows),
                Open::Settings(screen) => screen.wheel(rows, matches!(window.under, Under::Area(Area::Pages | Area::Setting(Spot::Page(_))))),
                Open::Theme(making) => making.wheel(rows),
            }
            window.refresh_overlay();
            return self.try_on(at);
        }
        if let Under::Area(Area::Side(view) | Area::Piece(view, _)) = window.under {
            // Painting stops it at its ends.
            *window.scrolled.entry(view).or_default() += rows as f64 * 20.0;
            return window.refresh();
        }
        if let Under::Pane(pane) = window.under
            && self.turn_bound(event_loop, at, pane, delta, mods)
        {
            return;
        }
        if let Under::Pane(pane) | Under::Scrollbar(pane) = self.windows[at].under
            && let Some(console) = self.content(pane).and_then(|c| self.consoles.get_mut(&c))
            && console.wheel(delta, phase, mods)
        {
            self.windows[at].handle.request_redraw();
        }
    }
}

fn tab(id: u64) -> Values {
    Values::from_iter([("tab".to_string(), json!(id))])
}

fn group(id: u64) -> Values {
    Values::from_iter([("group".to_string(), json!(id))])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_moves_no_window_and_a_pull_does() {
        let from = (100.0, 20.0);
        assert!(!pulls(from, from, 1.0));
        // A hand that clicks is not quite still.
        assert!(!pulls(from, (104.0, 23.0), 1.0));
        assert!(pulls(from, (108.0, 20.0), 1.0) && pulls(from, (100.0, 12.0), 1.0));
        assert!(!pulls(from, (108.0, 20.0), 2.0) && pulls(from, (116.0, 20.0), 2.0));
    }

    #[test]
    fn the_window_is_moved_by_what_the_bar_offers_and_not_by_its_own_buttons_or_tabs() {
        let button = |command| moves_window(Area::Button(command));
        assert!(moves_window(Area::Bar) && ["tab.new", "tab.list", "pane.split", "settings.open"].map(button) == [true; 4]);
        assert_eq!(["window.minimize", "window.maximize", "window.close", "find.close"].map(button), [false; 4]);
        let id = ori_mux::TabId(1);
        // A tab is a thing to drag itself.
        assert_eq!([Area::Tab(id), Area::CloseTab(id), Area::Panel, Area::Row(0)].map(moves_window), [false; 4]);
    }
}
