//! Panes that float over a tab: the commands that open, show and place them, and what the
//! pointer does at their edges.

use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use crate::room::grown;
use crate::workspace::{naming_pane, program};
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{Float, FloatId, Node, PaneId, Part, Place, Rect, Room, Side, Tab};
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;
use winit::window::CursorIcon;

/// What of a float's edge the pointer is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grip {
    /// The upper edge, by which it is moved.
    Whole,
    /// Edges that follow the pointer: one, or two at a corner.
    Sides(Option<Side>, Option<Side>),
}

impl Grip {
    /// The one at a point. Edges are taken from as far off as `reach`, and corners are
    /// as long as `corner` along both edges.
    pub fn at(rect: Rect, reach: i32, corner: i32, (x, y): (i32, i32)) -> Option<Self> {
        if !grown(rect, reach).contains(x, y) {
            return None;
        }
        let near = |by: i32| {
            let end = |at: i32, start: i32, end: i32, first, last| if at < start + by { Some(first) } else { (at >= end - by).then_some(last) };
            (end(x, rect.x, rect.right(), Side::Left, Side::Right), end(y, rect.y, rect.bottom(), Side::Top, Side::Bottom))
        };
        match (near(reach), near(corner)) {
            ((None, None), _) => None,
            (_, (Some(across), Some(down))) => Some(Self::Sides(Some(across), Some(down))),
            ((None, Some(Side::Top)), _) => Some(Self::Whole),
            ((across, down), _) => Some(Self::Sides(across, down)),
        }
    }

    /// From the point of the float that it holds to the pointer.
    pub fn offset(self, rect: Rect, (x, y): (i32, i32)) -> (i32, i32) {
        let edge = |side| match side {
            Side::Left => rect.x,
            Side::Right => rect.right(),
            Side::Top => rect.y,
            Side::Bottom => rect.bottom(),
        };
        match self {
            Self::Whole => (x - rect.x, y - rect.y),
            Self::Sides(across, down) => (across.map_or(0, |s| x - edge(s)), down.map_or(0, |s| y - edge(s))),
        }
    }

    pub fn icon(self) -> CursorIcon {
        use Side::{Bottom, Left, Right, Top};
        match self {
            Self::Whole => CursorIcon::Move,
            Self::Sides(Some(Left), Some(Top)) | Self::Sides(Some(Right), Some(Bottom)) => CursorIcon::NwseResize,
            Self::Sides(Some(_), Some(_)) => CursorIcon::NeswResize,
            Self::Sides(Some(_), None) => CursorIcon::EwResize,
            Self::Sides(None, _) => CursorIcon::NsResize,
        }
    }
}

/// The pane of a float that had the keyboard last.
fn front(tab: &Tab, float: &Float) -> Option<PaneId> {
    tab.recent().iter().copied().find(|p| tab.float_of(*p).is_some_and(|f| f.id() == float.id()))
}

/// The float that was used last, of those with a name if one is given. One on show comes
/// before those that are hidden.
fn wanted<'a>(tab: &'a Tab, name: Option<&str>) -> Option<&'a Float> {
    tab.recent().iter().filter_map(|p| tab.float_of(*p)).find(|f| name.is_none() || f.name() == name)
}

fn whole(float: &Float) -> Part {
    match float.root() {
        Node::Pane(pane) => Part::Pane(pane.id),
        Node::Split(split) => Part::Split(split.id()),
    }
}

/// A room with what was given, in percent, and otherwise as it was.
fn room(given: &Values, was: Room) -> Room {
    let share = |name: &str, was: f64| given.get(name).and_then(Value::as_f64).map_or(was, |percent| percent / 100.0);
    let (size, at) = (was.size(), was.at());
    Room::new((share("width", size.0), share("height", size.1)), (share("x", at.0), share("y", at.1)))
}

impl App {
    /// Moves or sizes a float by what is held of it.
    pub fn drag_float(&mut self, at: usize, id: FloatId, grip: Grip, to: (i32, i32)) {
        // Where tmux has it is not for us to change.
        if self.active(at).is_ok_and(Tab::is_given) {
            return;
        }
        let window = &mut self.windows[at];
        let frame = window.frame();
        // A refusal means it is as far as it goes, or there already.
        let moved = match grip {
            Grip::Whole => self.session.move_float(id, to, &frame).is_ok(),
            Grip::Sides(across, down) => [(across, to.0), (down, to.1)].into_iter().filter_map(|(side, to)| Some((side?, to))).fold(false, |moved, (side, to)| self.session.stretch_float(id, side, to, &frame).is_ok() || moved),
        };
        if moved && let Some(shown) = self.session.window(window.id) {
            let result = window.arrange(shown.active(), &mut self.consoles, &self.text);
            self.note(result);
        }
    }

    /// The keyboard goes to a float whose edge was pressed.
    pub fn raise_float(&mut self, event_loop: &ActiveEventLoop, at: usize, id: FloatId) {
        let tab = self.session.window(self.windows[at].id).map(|w| w.active());
        let pane = tab.and_then(|t| front(t, t.floats().iter().find(|f| f.id() == id)?));
        if pane != self.current(at) && pane.is_some_and(|p| self.session.focus_pane(p).is_ok()) {
            self.settle(event_loop);
        }
    }

    fn active(&self, at: usize) -> Result<&Tab> {
        Ok(self.session.window(self.windows[at].id).context("The window was not found. It may have been closed.")?.active())
    }

    fn usual_room(&self) -> Room {
        let (width, height) = self.settings.now.float;
        Room::centred(width as f64 / 100.0, height as f64 / 100.0)
    }

    fn open_float(&mut self, event_loop: &ActiveEventLoop, at: usize, given: &Values) -> Result<PaneId> {
        let (follows, tab) = (self.settings.now.follows.split, self.active(at)?.id());
        // Over a pane whose shell has not started yet, nothing is known to follow.
        let beside = if follows { self.beside_meant(at, given).ok() } else { None };
        let from = self.console(at, given).ok().and_then(|c| c.profile.clone());
        let (spec, profile) = self.spec(given, beside, from)?;
        let pane = self.open(event_loop, Place::Over(tab, room(given, self.usual_room())), &spec, profile)?;
        let name = given.get("name").and_then(Value::as_str).map(String::from);
        if let Some(id) = self.session.tab(tab).and_then(|t| t.float_of(pane)).map(Float::id).filter(|_| name.is_some()) {
            self.session.name_float(id, name)?;
        }
        Ok(pane)
    }

    /// Hides the float with the keyboard, else shows the one used last, else opens one.
    fn toggle_float(&mut self, event_loop: &ActiveEventLoop, at: usize, given: &Values) -> Result<Option<PaneId>> {
        let tab = self.active(at)?;
        let Some(float) = wanted(tab, given.get("name").and_then(Value::as_str)) else {
            return self.open_float(event_loop, at, given).map(Some);
        };
        let (id, pane) = (float.id(), front(tab, float).context("the float has no pane")?);
        let shown = tab.focused() != pane;
        if shown { self.session.focus_pane(pane)? } else { self.session.hide(id)? }
        self.settle(event_loop);
        Ok(shown.then_some(pane))
    }

    /// Takes a pane out of the splits to float, or puts it back beside the others.
    fn float_pane(&mut self, event_loop: &ActiveEventLoop, at: usize, given: &Values) -> Result<()> {
        let pane = self.meant(at, given)?;
        let tab = self.session.spot(pane).and_then(|s| self.session.tab(s.tab)).context("The pane was not found. It may have been closed.")?;
        let below = tab.recent().iter().copied().find(|p| tab.root().has_pane(*p));
        let place = match (tab.float_of(pane), below) {
            (Some(_), Some(below)) => Place::Beside(below, Side::Right),
            _ if tab.panes().len() == 1 => bail!("Cannot turn the only pane in a tab into a floating pane. Split the tab first."),
            _ => Place::Over(tab.id(), room(given, self.usual_room())),
        };
        self.rearrange(event_loop, Part::Pane(pane), place)
    }

    fn place_float(&mut self, event_loop: &ActiveEventLoop, at: usize, given: &Values) -> Result<()> {
        let pane = self.meant(at, given)?;
        let tab = self.session.spot(pane).and_then(|s| self.session.tab(s.tab)).context("The pane was not found. It may have been closed.")?;
        let float = tab.float_of(pane).context("Cannot move this pane freely because it is not a floating pane")?;
        let to = room(given, float.room());
        // It is there already.
        if to == float.room() { Ok(()) } else { self.rearrange(event_loop, whole(float), Place::Over(tab.id(), to)) }
    }
}

pub fn commands() -> Vec<Declared> {
    let percent = || Kind::Number { min: 0.0, max: 100.0 }.optional();
    let sized = |s: Schema| s.with_default("width", percent(), Value::Null, "Width, in percent of the tab width.").with_default("height", percent(), Value::Null, "Height, in percent of the tab height.");
    let placed = move |s: Schema| sized(s).with_default("x", percent(), Value::Null, "Horizontal position from 0 (left) to 100 (right); 50 is centered.").with_default("y", percent(), Value::Null, "Vertical position from 0 (top) to 100 (bottom); 50 is centered.");
    let named = move || placed(program(Schema::default())).with_default("name", Kind::Text.optional(), Value::Null, "Name for this floating pane, used to identify it later.");
    vec![
        act("float.toggle", "Show or hide floating pane", "Panes", Effect::Risks, named(), |app, event_loop, at, given| {
            Ok(json!(app.toggle_float(event_loop, at, given)?.map(|p| p.0)).into())
        }),
        act("float.new", "Open new floating pane", "Panes", Effect::Risks, named(), |app, event_loop, at, given| {
            Ok(json!(app.open_float(event_loop, at, given)?.0).into())
        }),
        act("pane.float", "Float or dock current pane", "Panes", Effect::Arranges, naming_pane(placed(Schema::default())), |app, event_loop, at, given| {
            app.float_pane(event_loop, at, given)?;
            Ok(Outcome::DONE)
        }),
        act("float.place", "Move and resize floating pane", "Panes", Effect::Arranges, naming_pane(placed(Schema::default())), |app, event_loop, at, given| {
            app.place_float(event_loop, at, given)?;
            Ok(Outcome::DONE)
        }).unlisted(),
    ]
}

/// What the state of the app says of the floats of a tab.
pub fn state(tab: &Tab) -> Value {
    let float = |f: &Float| {
        // As it was given, though it is kept in other parts than hundreds.
        let percent = |share: f64| (share * 1e6).round() / 1e4;
        let ((width, height), (x, y)) = (f.room().size(), f.room().at());
        let panes: Vec<_> = f.root().panes().iter().map(|p| p.id.0).collect();
        json!({ "name": f.name(), "hidden": f.is_hidden(), "panes": panes, "width": percent(width), "height": percent(height), "x": percent(x), "y": percent(y) })
    };
    tab.floats().iter().map(float).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_mux::{ContentId, Session};

    #[test]
    fn edges_corners_and_the_way_to_move() {
        let rect = Rect { x: 100, y: 100, width: 200, height: 100 };
        let at = |x, y| Grip::at(rect, 6, 16, (x, y));
        assert_eq!([at(200, 99), at(200, 105)], [Some(Grip::Whole); 2]);
        assert_eq!([at(200, 106), at(200, 93), at(400, 150)], [None; 3]);
        assert_eq!(at(98, 150), Some(Grip::Sides(Some(Side::Left), None)));
        assert_eq!(at(200, 199), Some(Grip::Sides(None, Some(Side::Bottom))));
        // Near a corner both follow, along the upper edge too.
        assert_eq!([at(110, 101), at(101, 110)], [Some(Grip::Sides(Some(Side::Left), Some(Side::Top))); 2]);
        assert_eq!(at(299, 199), Some(Grip::Sides(Some(Side::Right), Some(Side::Bottom))));
        // What is held stays under the pointer.
        assert_eq!(Grip::Whole.offset(rect, (150, 98)), (50, -2));
        assert_eq!(Grip::Sides(Some(Side::Right), None).offset(rect, (303, 150)), (3, 0));
    }

    #[test]
    fn a_name_asks_for_its_own_and_none_for_the_last_used() {
        let mut s = Session::default();
        s.open(ContentId(1), Place::NewWindow).unwrap();
        let home = s.windows()[0].active().id();
        let mut open = |content, name: Option<&str>| {
            let pane = s.open(ContentId(content), Place::Over(home, Room::default())).unwrap().0;
            let id = s.tab(home).unwrap().float_of(pane).unwrap().id();
            s.name_float(id, name.map(String::from)).unwrap();
            id
        };
        let (git, plain) = (open(2, Some("git")), open(3, None));
        let found = |s: &Session, name| wanted(s.tab(home).unwrap(), name).map(Float::id);
        assert_eq!((found(&s, None), found(&s, Some("git")), found(&s, Some("notes"))), (Some(plain), Some(git), None));
        s.hide(plain).unwrap();
        assert_eq!(found(&s, None), Some(git));
    }

    #[test]
    fn only_what_is_given_changes() {
        let given = Values::from_iter([("width".to_string(), json!(50)), ("y".to_string(), json!(0))]);
        assert_eq!(room(&given, Room::new((0.8, 0.7), (0.5, 0.5))), Room::new((0.5, 0.7), (0.5, 0.0)));
    }
}
