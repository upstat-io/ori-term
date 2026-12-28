//! Dragging tabs, groups of them and panes to another place. Everything is tried on the session
//! itself, and a copy from before is kept, so Escape puts it all back.
//!
//! A tab joins a group only on its header or among its tabs, and no two tabs become one by it:
//! many who drag a tab over another only want to move it.

use crate::app::App;
use crate::chrome::Area;
use crate::giving::{Giving, Hears};
use crate::system::{Carrier, Carry, Gift, Pointer, SurfaceId};
use crate::tabgroup::turned_to;
use crate::window::{Hold, Under, Window};
use anyhow::Result;
use ori_mux::{Axis, Bar, Carried, ContentId, Part, Place, Rect, Refusal, Row, Session, Spot, Tab, TabId, View, Whole, WindowId};
use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

/// How far the pointer moves, in logical pixels, before a press is a drag.
pub const THRESHOLD: f64 = 8.0;
/// How much of the first tab in sight stands for the tabs before it.
const EDGE: f64 = 12.0;

pub struct Drag {
    carried: Carried,
    /// If it is the chosen tabs, all of them. In a folded group they are out of sight, and so out
    /// of the choice, until they leave it again.
    tabs: Vec<TabId>,
    /// The groups that go along as a whole. Within another group they are none for a while.
    whole: Whole,
    /// The window whose bar or pane was pressed, which gets the pointer until
    /// the button is let go.
    from: WindowId,
    before: Session,
    /// Where letting go would put it, if it is not there already.
    place: Option<Place>,
    /// The window that is yet to be hung on the pointer, and by which point.
    hanging: Option<(WindowId, (i32, i32))>,
    own: Option<Own>,
    /// The end of a bar where the pointer still is since it turned the page there or took
    /// hold. It has to leave before it turns the next, or they would all fly past.
    turned: Option<(WindowId, bool)>,
    /// The pointer is where a tab cannot go, so letting go there calls the drag off.
    astray: bool,
}

/// Where the system tells where windows are, we move them with the pointer
/// ourselves. Positions are pixels of the desktop.
struct Own {
    system: Pointer,
    pointer: PhysicalPosition<i32>,
    /// Where the window was that the drag began in.
    origin: PhysicalPosition<i32>,
    /// The window that hangs on the pointer, and by which point.
    hung: Option<(WindowId, (i32, i32))>,
}

/// Where the pointer holds a window that hangs on it, in logical pixels: on its
/// first tab.
const GRIP: (i32, i32) = (60, 20);

/// What a pull at something takes along: all chosen tabs if it is one of them.
fn taken(session: &Session, carried: Carried) -> Carried {
    match carried {
        Carried::Part(Part::Tab(tab)) if session.windows().iter().any(|w| w.is_chosen(tab)) => Carried::Chosen(tab),
        other => other,
    }
}

/// Moves the chosen tabs that are on their way, and has them stay chosen. One may have ended
/// meanwhile.
fn carry(session: &mut Session, tabs: &[TabId], whole: &Whole, place: Place) -> Result<(), Refusal> {
    let tabs: Vec<_> = tabs.iter().copied().filter(|t| session.tab(*t).is_some()).collect();
    session.move_tabs_as(&tabs, whole, place)?;
    session.choose_again(&tabs);
    Ok(())
}

/// The window that something is in, and its tab, of a group the first.
fn seat(session: &Session, carried: Carried) -> Option<Spot> {
    match carried {
        Carried::Part(Part::Pane(pane)) => session.spot(pane),
        Carried::Part(Part::Tab(tab)) | Carried::Chosen(tab) => session.windows().iter().find(|w| w.tabs().iter().any(|t| t.id() == tab)).map(|w| Spot { window: w.id(), tab }),
        Carried::Part(Part::Split(_)) => None,
        Carried::Group(group) => session.home_of(group).and_then(|w| Some(Spot { window: w.id(), tab: w.members(group).first()?.id() })),
    }
}

/// What stands for it in a bar, if it is there while it is dragged.
fn row(carried: Carried) -> Option<Row> {
    match carried {
        Carried::Part(Part::Tab(tab)) | Carried::Chosen(tab) => Some(Row::Tab(tab)),
        Carried::Part(_) => None,
        Carried::Group(group) => Some(Row::Header(group)),
    }
}

/// Where something begins and ends along a bar.
fn span(r: &Rect, along: Axis) -> (i32, i32) {
    if along == Axis::Row { (r.x, r.right()) } else { (r.y, r.bottom()) }
}

/// Which of the tabs that are not folded away a bar has room for.
fn on_show(tabs: &[&Tab], rows: &[(Row, Rect)]) -> Range<usize> {
    let seen = |tab: &&Tab| rows.iter().any(|(row, _)| *row == Row::Tab(tab.id()));
    let first = tabs.iter().position(seen).unwrap_or(0);
    first..tabs.iter().rposition(seen).map_or(first, |last| last + 1)
}

/// The end of a bar that a point is at, if there are more of its `count` tabs beyond it: true for
/// the last, which is all that comes after what shows, and false for the first.
fn at_end(rows: &[(Row, Rect)], shown: &Range<usize>, count: usize, along: Axis, (x, y): (i32, i32), edge: i32) -> Option<bool> {
    let at = if along == Axis::Row { x } else { y };
    // A header may be the first or the last there.
    let ((_, first), (_, last)) = (rows.first()?, rows.last()?);
    if shown.is_empty() {
        None
    } else if shown.end < count && at >= span(last, along).1 {
        Some(true)
    } else if shown.start > 0 && at < span(first, along).0 + edge {
        Some(false)
    } else {
        None
    }
}

fn contents(session: &Session) -> HashSet<ContentId> {
    session.panes().map(|(p, _)| p.content).collect()
}

impl Window {
    fn has(&self, (x, y): (i32, i32)) -> bool {
        (0..self.size.width as i32).contains(&x) && (0..self.size.height as i32).contains(&y)
    }

    /// The tab bar for hit testing, with the headers and tabs that it has room for, or `None`
    /// before it was first painted.
    fn rows_on_show(&self, session: &Session) -> Option<(Rect, Vec<(Row, Rect)>)> {
        self.drawn().then_some(())?;
        let place = |row| self.area(Area::of(row)).map(|r| (row, Rect { x: r.x, y: r.y, width: r.width as u32, height: r.height as u32 }));
        Some((self.room().bars().tabs, session.window(self.id)?.rows().filter_map(place).collect()))
    }
}

/// What is being carried with the pointer.
#[derive(Default)]
pub struct Carrying {
    drag: Option<Drag>,
    /// Made when a drag could first begin.
    carrier: Option<Option<Carrier>>,
}

impl Carrying {
    pub fn is_on(&self) -> bool {
        self.drag.is_some()
    }
}

impl App {
    /// The pointer moved with something under a pressed button.
    pub fn drag(&mut self, event_loop: &ActiveEventLoop, at: usize, carried: Carried, start: (f64, f64)) {
        // Settled when it begins: on the way the choice may change.
        let carried = self.carrying.drag.as_ref().map_or_else(|| taken(&self.session, carried), |d| d.carried);
        let window = &mut self.windows[at];
        let (id, scale) = (window.id, window.handle.scale_factor());
        let (x, y) = window.pointer;
        if self.carrying.drag.is_none() {
            if (x - start.0).hypot(y - start.1) < THRESHOLD * scale {
                return;
            }
            window.shape_pointer(CursorIcon::Grabbing);
            // A click after it is no second one.
            self.windows[at].pressed = None;
            let turned = self.end_under(at, (start.0 as i32, start.1 as i32)).map(|(_, onwards)| (id, onwards));
            let tabs = if let Carried::Chosen(tab) = carried { self.session.held_with(tab) } else { Vec::new() };
            let own = |w: &ori_mux::Window| match carried {
                Carried::Group(group) => w.members(group).len(),
                Carried::Chosen(_) => tabs.len(),
                Carried::Part(_) => 1,
            };
            let alone = self.session.window(id).is_some_and(|w| w.tabs().len() == own(w));
            let whole = if tabs.is_empty() { Whole::new() } else { self.session.whole_groups(&tabs) };
            self.carrying.drag = Some(Drag { carried, tabs, whole, from: id, before: self.session.clone(), place: None, hanging: None, own: None, turned, astray: false });
            match carried {
                // All its tabs are the window, so that is what moves.
                Carried::Part(Part::Tab(_)) | Carried::Group(_) | Carried::Chosen(_) if alone => {
                    if self.begin_carrying(at) {
                        self.hang(id, ((start.0 / scale) as i32, (start.1 / scale) as i32));
                    } else {
                        self.carrying.drag = None;
                        self.windows[at].hold = None;
                        self.windows[at].drag_away();
                    }
                    return;
                }
                Carried::Part(Part::Pane(_)) => drop(self.begin_carrying(at)),
                _ => {}
            }
        } else if self.system_carries() {
            // It says itself where the pointer is. What still comes this way is older.
            return;
        }
        self.track(at);
        let over = self.window_under(at);
        let in_bar = over.is_some_and(|(over, (x, y))| self.windows[over].rows_on_show(&self.session).is_some_and(|(bar, _)| bar.contains(x, y)));
        let leaves = row(carried).is_some() && !in_bar && !self.is_carrying();
        let stays = leaves && !self.settings.now.tear_off;
        if let Some(drag) = &mut self.carrying.drag {
            drag.astray = stays;
            drag.turned = drag.turned.filter(|_| in_bar);
        }
        if leaves {
            if stays {
                // It waits where it is until the pointer is back on a bar.
                return self.point(None, None);
            }
            self.begin_carrying(at);
        }
        if self.system_carries() {
            // The hand may be elsewhere by now, and over no window of ours nothing is said.
            return self.point(Some(Place::NewWindow), None);
        }
        self.aim(event_loop, over);
        self.follow();
    }

    /// The window under a point of another, with the point in its own pixels.
    /// Where the system does not tell where windows are, only the same one.
    fn window_under(&self, at: usize) -> Option<(usize, (i32, i32))> {
        let (x, y) = self.windows[at].pointer;
        let here = (x as i32, y as i32);
        let hung = self.carrying.drag.as_ref().and_then(|d| d.own.as_ref()?.hung).map(|h| h.0);
        // One that hangs on the pointer is always under it, but is not meant.
        let meant = |w: &Window| Some(w.id) != hung && self.session.window(w.id).is_some();
        if meant(&self.windows[at]) && self.windows[at].has(here) {
            return Some((at, here));
        }
        let corner = || self.windows[at].handle.inner_position().ok().map(|c| (here.0 + c.x, here.1 + c.y));
        let (x, y) = match self.carrying.drag.as_ref().and_then(|d| d.own.as_ref()) {
            Some(own) => (own.pointer.x, own.pointer.y),
            None => corner()?,
        };
        self.windows.iter().enumerate().find_map(|(i, w)| {
            let own = w.handle.inner_position().ok()?;
            let point = (x - own.x, y - own.y);
            (meant(w) && w.has(point)).then_some((i, point))
        })
    }

    /// The tabs that show in the bar of a window, and at which end of them a point is, if
    /// there are more beyond it.
    fn end_under(&self, at: usize, (x, y): (i32, i32)) -> Option<(Range<usize>, bool)> {
        let window = &self.windows[at];
        let (bar, rows) = window.rows_on_show(&self.session)?;
        let tabs: Vec<_> = self.session.window(window.id)?.shown().collect();
        let shown = on_show(&tabs, &rows);
        let edge = (EDGE * window.handle.scale_factor()) as i32;
        let onwards = at_end(&rows, &shown, tabs.len(), window.room().along(), (x, y), edge).filter(|_| bar.contains(x, y))?;
        Some((shown, onwards))
    }

    /// Finds the place under the pointer and shows it. A tab or a group joins a bar at
    /// once, and what hangs on the pointer is a window at once. For the rest
    /// there is an outline until the button is let go.
    fn aim(&mut self, event_loop: &ActiveEventLoop, over: Option<(usize, (i32, i32))>) {
        let Some(carried) = self.carrying.drag.as_ref().map(|d| d.carried) else { return };
        let end = over.and_then(|(over, point)| Some((self.windows[over].id, self.end_under(over, point)?)));
        let now = end.as_ref().map(|(id, (_, onwards))| (*id, *onwards));
        let before = self.carrying.drag.as_mut().and_then(|d| std::mem::replace(&mut d.turned, now));
        let Some((over, (x, y))) = over else { return self.float(event_loop) };
        let Some((area, rows)) = self.windows[over].rows_on_show(&self.session) else { return };
        let (id, along) = (self.windows[over].id, self.windows[over].room().along());
        if let Some(held) = row(carried)
            && area.contains(x, y)
        {
            let place = match &end {
                Some(_) if before == now => return self.show_held(None, None, Some((id, held))),
                Some((_, (shown, onwards))) => self.session.window(id).and_then(|w| turned_to(w, carried, shown, *onwards)).map(|gap| Place::Bar(id, gap)),
                None => self.session.target_in_bar(carried, &Bar { window: id, area, along, rows: &rows }, x, y).map(|t| t.place),
            };
            let drag = self.carrying.drag.as_ref();
            let moved = place.is_some_and(|place| match carried {
                Carried::Part(part) => self.session.rearrange(part, place).is_ok(),
                Carried::Group(group) => self.session.move_group(group, place).is_ok(),
                Carried::Chosen(_) => drag.is_some_and(|d| carry(&mut self.session, &d.tabs, &d.whole, place).is_ok()),
            });
            // A bar shows the page with the tab in front. A group goes on to the next one only if
            // one of its own is that. Among chosen tabs one is in front already, and stays it.
            let front = seat(&self.session, carried).filter(|spot| spot.window == id).filter(|_| match carried {
                Carried::Part(_) => true,
                Carried::Group(_) => moved && end.is_some(),
                Carried::Chosen(_) => false,
            });
            let hidden = front.filter(|spot| self.session.window(id).is_some_and(|w| w.active().id() != spot.tab));
            if let Some(spot) = hidden {
                let _ = self.session.focus_tab(spot.tab);
            }
            if moved || hidden.is_some() {
                self.settle(event_loop);
            }
            return self.show_held(None, None, Some((id, held)));
        }
        // No pane has room for a group or for several tabs.
        let Carried::Part(part) = carried else { return self.float(event_loop) };
        // Found on a copy. Over the middle of a pane it stays the window it is; to put
        // it home first and pull it out again would open one for every movement.
        let Some(home) = self.at_home() else { return };
        let Some((area, rows)) = self.windows[over].rows_on_show(&home) else { return };
        let target = if area.contains(x, y) {
            home.target_in_bar(carried, &Bar { window: id, area, along, rows: &rows }, x, y)
        } else {
            home.target(part, &View { window: id, bar: area, along, tabs: &[], frame: self.windows[over].frame() }, x, y)
        };
        match target {
            // A tab in the middle of a pane is not meant for it.
            Some(target) if matches!((part, target.place), (Part::Tab(_), Place::Swap(_))) => self.float(event_loop),
            target => {
                if home != self.session {
                    let result = self.turn_to(event_loop, home);
                    self.note(result);
                }
                self.point(target.map(|t| t.place), target.map(|t| (id, t.outline)));
            }
        }
    }

    /// Over no place: what is dragged is a window, now or when it is let go.
    fn float(&mut self, event_loop: &ActiveEventLoop) {
        let Some(carried) = self.carrying.drag.as_ref().map(|d| d.carried) else { return };
        // tmux is asked once, when it is let go.
        let asks = matches!(carried, Carried::Part(Part::Pane(pane)) if self.is_of_tmux(pane));
        if asks || !self.is_carrying() {
            return self.point(Some(Place::NewWindow), None);
        }
        // It may be one already.
        let along = self.carrying.drag.as_ref().map(|d| (d.tabs.clone(), d.whole.clone())).unwrap_or_default();
        match self.bring(event_loop, carried, &along, Place::NewWindow) {
            Ok(()) => {
                if let Some(spot) = seat(&self.session, carried) {
                    self.hang(spot.window, GRIP);
                }
            }
            Err(error) if error.is::<Refusal>() => {}
            Err(error) => self.fail_if(Err(error)),
        }
        self.point(None, None);
    }

    /// The session with what is dragged back where it came from, showing the tab that
    /// was used before it, to be dropped on.
    fn at_home(&self) -> Option<Session> {
        let drag = self.carrying.drag.as_ref()?;
        let (carried, home) = (drag.carried, seat(&drag.before, drag.carried));
        let away = seat(&self.session, carried) != home;
        let mut tried = if away && contents(&drag.before) == contents(&self.session) { drag.before.clone() } else { self.session.clone() };
        let own = home.and_then(|h| tried.window(h.window)).filter(|w| carried == Carried::Part(Part::Tab(w.active().id())));
        if let Some(other) = own.and_then(|w| w.recent().iter().copied().find(|t| *t != w.active().id())) {
            let _ = tried.focus_tab(other);
        }
        Some(tried)
    }

    /// A window yet to be hung on the pointer is not drawn: the first picture
    /// makes the system give it a place of its own.
    pub fn waits_to_hang(&self, id: WindowId) -> bool {
        self.carrying.drag.as_ref().and_then(|d| d.hanging).is_some_and(|(waiting, _)| waiting == id)
    }

    fn point(&mut self, place: Option<Place>, outline: Option<(WindowId, Rect)>) {
        self.show_held(place, outline, None);
    }

    /// Shows where letting go would put what is dragged: an outline, or the tab or group in the
    /// bar of a window that it already is. Either way the group that it is in then shows it.
    fn show_held(&mut self, place: Option<Place>, outline: Option<(WindowId, Rect)>, held: Option<(WindowId, Row)>) {
        if let Some(drag) = &mut self.carrying.drag {
            drag.place = place;
        }
        let into = match (place, held) {
            (_, Some((_, Row::Tab(tab)))) => self.session.tab(tab).and_then(Tab::group),
            (Some(Place::Group(group, _)), None) => Some(group),
            _ => None,
        };
        for window in &mut self.windows {
            let mark = outline.filter(|o| o.0 == window.id).map(|o| o.1);
            let held = held.filter(|h| h.0 == window.id).map(|h| h.1);
            let joins = into.filter(|_| mark.is_some() || held.is_some());
            if (window.mark, window.held, window.joins) != (mark, held, joins) {
                (window.mark, window.held, window.joins) = (mark, held, joins);
                window.refresh();
            }
        }
    }

    /// The button was let go: what is dragged goes where the outline is.
    pub fn drop_part(&mut self, event_loop: &ActiveEventLoop) {
        if self.carrying.drag.as_ref().is_some_and(|d| d.astray) {
            self.cancel_drag(event_loop);
            return;
        }
        let Some(mut drag) = self.carrying.drag.take() else { return };
        let along = (std::mem::take(&mut drag.tabs), std::mem::take(&mut drag.whole));
        self.point(None, None);
        // One that was still to be hung is drawn now after all.
        if let Some(window) = drag.hanging.and_then(|(id, _)| self.windows.iter_mut().find(|w| w.id == id)) {
            window.refresh();
        }
        let result = match drag.place {
            // Where it is already, nothing happens.
            Some(place) => self.bring(event_loop, drag.carried, &along, place).or_else(|error| if error.is::<Refusal>() { Ok(()) } else { Err(error) }),
            None => Ok(()),
        };
        self.end_drag(drag.from);
        self.fail_if(result);
        if along.0.iter().any(|t| self.session.end_choice_moved(*t, &drag.before)) {
            self.windows.iter_mut().for_each(Window::refresh);
        }
        if drag.own.is_some() {
            // The window it began in was kept for the pointer.
            self.settle(event_loop);
        }
        if drag.before != self.session {
            self.arranged();
        }
    }

    /// Puts everything back where it was. Says whether there was a drag.
    pub fn cancel_drag(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let Some(drag) = self.carrying.drag.take() else { return false };
        // A program that ended or started meanwhile cannot be undone.
        let back = if contents(&drag.before) == contents(&self.session) { drag.before } else { self.session.clone() };
        if let (Some(own), Some(window)) = (drag.own, self.windows.iter().find(|w| w.id == drag.from)) {
            window.handle.set_outer_position(own.origin);
        }
        self.point(None, None);
        self.end_drag(drag.from);
        let result = self.turn_to(event_loop, back);
        self.note(result);
        true
    }

    fn end_drag(&mut self, from: WindowId) {
        if let Some(window) = self.windows.iter_mut().find(|w| w.id == from) {
            window.hold = window.hold.filter(|(_, h)| !matches!(h, Hold::Part(..) | Hold::Group(..)));
            // Where the system carried it, the shape was its own.
            window.shape.forget();
            window.shape_pointer(CursorIcon::Default);
        }
    }

    /// Moves what is dragged. Of the chosen tabs, `along` has all, and the groups that are whole.
    fn bring(&mut self, event_loop: &ActiveEventLoop, carried: Carried, along: &(Vec<TabId>, Whole), place: Place) -> Result<()> {
        match carried {
            Carried::Chosen(_) => {
                let mut session = self.session.clone();
                carry(&mut session, &along.0, &along.1, place)?;
                self.turn_to(event_loop, session)
            }
            Carried::Part(part) => self.rearrange(event_loop, part, place),
            Carried::Group(group) => {
                let mut session = self.session.clone();
                session.move_group(group, place)?;
                self.turn_to(event_loop, session)
            }
        }
    }

    /// Moves a part, and makes the window it needs. If that fails, nothing has
    /// moved.
    pub fn rearrange(&mut self, event_loop: &ActiveEventLoop, part: Part, place: Place) -> Result<()> {
        if let Some(asked) = self.rearrange_tmux(part, place) {
            return asked;
        }
        let mut session = self.session.clone();
        session.rearrange(part, place)?;
        self.turn_to(event_loop, session)
    }

    /// Shows another arrangement, with the windows it needs. If one of them cannot be
    /// made, all stays as it is, for what is in it would run on unseen.
    pub fn turn_to(&mut self, event_loop: &ActiveEventLoop, session: Session) -> Result<()> {
        let before = std::mem::replace(&mut self.session, session);
        let result = self.make_windows(event_loop);
        if result.is_err() {
            self.session = before;
        }
        self.settle(event_loop);
        result
    }
}

/// Carrying: a window hangs on the pointer. On Wayland the system does it, and
/// elsewhere we do.
impl App {
    fn is_carrying(&self) -> bool {
        self.system_carries() || self.carrying.drag.as_ref().is_some_and(|d| d.own.is_some())
    }

    /// False if a window cannot follow the pointer here.
    fn begin_carrying(&mut self, at: usize) -> bool {
        if self.is_carrying() || self.system_begins(at) {
            return true;
        }
        let (Ok(origin), Some(drag)) = (self.windows[at].handle.outer_position(), &mut self.carrying.drag) else { return false };
        drag.own = Some(Own { system: Pointer::new(), pointer: origin, origin, hung: None });
        self.track(at);
        true
    }

    fn hang(&mut self, id: WindowId, grip: (i32, i32)) {
        if let Some(own) = self.carrying.drag.as_mut().and_then(|d| d.own.as_mut()) {
            own.hung = Some((id, grip));
            return self.follow();
        }
        self.system_hangs(id, grip);
    }

    /// Notes where the pointer is on the desktop.
    fn track(&mut self, at: usize) {
        let (window, Some(own)) = (&self.windows[at], self.carrying.drag.as_mut().and_then(|d| d.own.as_mut())) else { return };
        let inside = || window.handle.inner_position().ok().map(|c| PhysicalPosition::new(c.x + window.pointer.0 as i32, c.y + window.pointer.1 as i32));
        if let Some(place) = own.system.place().or_else(inside) {
            own.pointer = place;
        }
    }

    /// Moves the window that hangs on the pointer to it. The one that gets the
    /// pointer's news must stay until the button is let go, so if it has become
    /// empty it waits out of sight. Hiding it would end the news.
    fn follow(&self) {
        let Some((from, own)) = self.carrying.drag.as_ref().and_then(|d| Some((d.from, d.own.as_ref()?))) else { return };
        let find = |id| self.windows.iter().find(|w| w.id == id);
        if self.session.window(from).is_none()
            && let Some(window) = find(from)
        {
            let left = window.handle.available_monitors().map(|m| m.position().x).min().unwrap_or(0);
            window.handle.set_outer_position(PhysicalPosition::new(left - window.size.width as i32 - 100, own.pointer.y));
        }
        if let Some((id, grip)) = own.hung.filter(|(id, _)| self.session.window(*id).is_some())
            && let Some(window) = find(id)
        {
            window.handle.set_outer_position(held_at(own.pointer, grip, window.handle.scale_factor()));
        }
    }

    /// Where a window that is made in the middle of a drag opens.
    pub fn dragged_to(&self) -> Option<PhysicalPosition<i32>> {
        let drag = self.carrying.drag.as_ref()?;
        let from = self.windows.iter().find(|w| w.id == drag.from)?;
        Some(held_at(drag.own.as_ref()?.pointer, GRIP, from.handle.scale_factor()))
    }

    /// How large a window is that is made in the middle of a drag. One that
    /// fills the screen is no measure.
    pub fn pulled_size(&self) -> Option<LogicalSize<f64>> {
        let from = self.carrying.drag.as_ref()?.from;
        let window = self.windows.iter().find(|w| w.id == from && !w.filling())?;
        Some(window.size.to_logical(window.handle.scale_factor()))
    }

    /// The window that hears of the pointer, needed even when it is empty.
    pub fn needed_for_drag(&self) -> Option<WindowId> {
        self.carrying.drag.as_ref().filter(|d| d.own.is_some()).map(|d| d.from)
    }
}

/// The corner of a window that the pointer holds by a point in logical pixels.
fn held_at(pointer: PhysicalPosition<i32>, grip: (i32, i32), scale: f64) -> PhysicalPosition<i32> {
    let pixels = |n: i32| (n as f64 * scale) as i32;
    PhysicalPosition::new(pointer.x - pixels(grip.0), pointer.y - pixels(grip.1))
}

/// Where the system lets a window hang on the pointer.
impl App {
    /// Listens for presses once the pointer has come to a window, and not before, so
    /// that no launch waits for it.
    pub fn watch_presses(&mut self, event_loop: &ActiveEventLoop, at: usize) {
        if self.windows[at].under == Under::Nothing {
            return;
        }
        let proxy = &self.proxy;
        if let Some(carrier) = self.carrying.carrier.get_or_insert_with(|| Carrier::new(&event_loop.owned_display_handle(), crate::app::system_tells(proxy))) {
            carrier.listen();
        }
    }

    /// Hears of what other programs drag while it can come to a window: only while the
    /// pointer is over none and another program has the keyboard, as all who listen to the
    /// system wait for each other with every event, and typing must not.
    pub fn heed_drops(&mut self, event_loop: &ActiveEventLoop) {
        let wanted = !self.windows.iter().any(|w| w.focused || w.under != Under::Nothing) && !self.windows.is_empty();
        if !wanted && !matches!(self.carrying.carrier, Some(Some(_))) {
            return;
        }
        let proxy = &self.proxy;
        if let Some(carrier) = self.carrying.carrier.get_or_insert_with(|| Carrier::new(&event_loop.owned_display_handle(), crate::app::system_tells(proxy))) {
            carrier.heed(wanted);
        }
    }

    /// Hears of keys as well while one of them may open something.
    pub fn heed_keys(&mut self, wanted: bool) {
        let (Some(window), proxy) = (self.windows.first(), &self.proxy) else { return };
        if !wanted && self.carrying.carrier.is_none() {
            return;
        }
        if let Some(carrier) = self.carrying.carrier.get_or_insert_with(|| Carrier::new(&*window.handle, crate::app::system_tells(proxy))) {
            carrier.heed_keys(wanted);
        }
    }

    /// What lets another program come before a window, if the desktop gives it at once.
    pub fn token(&mut self, at: usize) -> Option<String> {
        let Some(Some(carrier)) = &mut self.carrying.carrier else { return None };
        carrier.token(&self.windows.get(at)?.handle)
    }

    /// Whether the desktop carries what a program gives away.
    pub fn carries_gifts(&self) -> bool {
        matches!(&self.carrying.carrier, Some(Some(_))) || self.windows.first().is_some_and(|w| Gift::is_for(&w.handle))
    }

    /// Has the desktop carry what a program gives away, if it can.
    pub fn gives_away(&mut self, at: usize, giving: Arc<Giving>, hears: Hears) -> Option<Gift> {
        let from = &self.windows[at].handle;
        if let Some(Some(carrier)) = &mut self.carrying.carrier {
            return carrier.give(from, giving, hears);
        }
        Gift::begin(from, giving, hears).inspect_err(|e| eprintln!("ori-term: following a drag: {e:#}")).ok()?
    }

    fn system_carries(&self) -> bool {
        matches!(&self.carrying.carrier, Some(Some(t)) if t.is_running())
    }

    /// From here on the system says where the pointer is. False if it will not.
    fn system_begins(&mut self, at: usize) -> bool {
        match &mut self.carrying.carrier {
            Some(Some(carrier)) => carrier.is_running() || carrier.begin(&self.windows[at].handle),
            _ => false,
        }
    }

    fn system_hangs(&mut self, id: WindowId, grip: (i32, i32)) {
        if let Some(drag) = &mut self.carrying.drag {
            drag.hanging = Some((id, grip));
        }
        self.hang_what_waits();
    }

    fn hang_what_waits(&mut self) {
        if let (Some(Some(carrier)), Some(drag)) = (&mut self.carrying.carrier, &mut self.carrying.drag)
            && let Some((id, grip)) = drag.hanging
            // One that has closed meanwhile has nothing to wait for.
            && self.windows.iter().find(|w| w.id == id).is_none_or(|w| carrier.attach(&w.handle, grip))
        {
            drag.hanging = None;
            if let Some(window) = self.windows.iter_mut().find(|w| w.id == id) {
                window.refresh();
            }
        }
    }

    pub fn carried(&mut self, event_loop: &ActiveEventLoop, news: Carry) {
        match news {
            Carry::Over(surface, x, y) => {
                let over = self.windows.iter().position(|w| SurfaceId::of(&w.handle) == Some(surface));
                let scaled = |at: usize| {
                    let scale = self.windows[at].handle.scale_factor();
                    (at, ((x * scale) as i32, (y * scale) as i32))
                };
                // A pointer that has left the window it was pressed in may still count as over it.
                self.aim(event_loop, over.map(scaled).filter(|(at, point)| self.windows[*at].has(*point)));
            }
            Carry::Away => self.aim(event_loop, None),
            Carry::Again => self.hang_what_waits(),
            Carry::Dropped => self.drop_part(event_loop),
            Carry::Cancelled => drop(self.cancel_drag(event_loop)),
            Carry::Ended => {
                if let Some(Some(carrier)) = &mut self.carrying.carrier {
                    carrier.end();
                }
            }
        }
    }
}
