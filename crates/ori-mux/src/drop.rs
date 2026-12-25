//! Hit testing: from a pointer to the place a drop would give.

use crate::layout::{Frame, Rect};
use crate::session::{Part, Place, Refusal, Session, WindowId};
use crate::tree::{Axis, Side};

/// What a window shows under the pointer, in its own pixels.
#[derive(Debug, Clone, Copy)]
pub struct View<'a> {
    pub window: WindowId,
    pub bar: Rect,
    /// The way the tabs follow each other.
    pub along: Axis,
    /// The tabs in the bar, the first at its start.
    pub tabs: &'a [Rect],
    pub frame: Frame,
}

impl View<'_> {
    /// How many tabs are before a point of the bar.
    pub fn index(&self, x: i32, y: i32) -> usize {
        let at = if self.along == Axis::Row { x } else { y };
        self.tabs.iter().filter(|t| t.start(self.along) + (t.extent(self.along) / 2) as i32 <= at).count()
    }
}

/// Where a drop goes and what to outline for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub place: Place,
    /// Exactly the room the part will have. In a tab bar it has no extent along
    /// it: it is the line between two tabs.
    pub outline: Rect,
}

/// The strip along the outer edges of a tab, as a part of its extent.
const STRIP: f64 = 1.0 / 32.0;
/// How far from its edge a pane still means that edge and not its middle.
const REACH: f64 = 0.25;

impl Session {
    /// The place under a pointer for a part that is being dragged, or `None` if a
    /// drop there does nothing. A pointer outside every window means
    /// [`Place::NewWindow`], which only the app can tell.
    ///
    /// Where the part already is, the outline shows its present place.
    pub fn target(&self, part: Part, view: &View, x: i32, y: i32) -> Option<Target> {
        let place = self.place_at(view, x, y)?;
        let mut after = self.clone();
        match after.rearrange(part, place) {
            Ok(_) | Err(Refusal::AlreadyThere) => {}
            Err(_) => return None,
        }
        if let Place::Bar(_, index) = place {
            let end = |t: &Rect| t.start(view.along) + t.extent(view.along) as i32;
            let last = view.tabs.last().map_or(view.bar.start(view.along), end);
            let at = view.tabs.get(index).map_or(last, |t| t.start(view.along));
            let outline = if view.along == Axis::Row { Rect { x: at, width: 0, ..view.bar } } else { Rect { y: at, height: 0, ..view.bar } };
            return Some(Target { place, outline });
        }
        let panes = self.panes_of(part)?;
        let tab = after.tab(after.spot(panes[0])?.tab)?;
        let outline = tab.layout(&view.frame).around(|p| panes.contains(&p))?;
        Some(Target { place, outline })
    }

    fn place_at(&self, view: &View, x: i32, y: i32) -> Option<Place> {
        if view.bar.contains(x, y) {
            return Some(Place::Bar(view.window, view.index(x, y)));
        }
        if !view.frame.area.contains(x, y) {
            return None;
        }
        let tab = self.window(view.window)?.active();
        let layout = tab.layout(&view.frame);
        let float = layout.float_at(x, y);
        // With one pane on show, its own edges mean the same.
        if float.is_none()
            && layout.panes.len() > 1
            && let (side, distance) = nearest_side(view.frame.area, x, y)
            && distance < STRIP
        {
            return Some(Place::Edge(tab.id(), side));
        }
        // On a divider this is the pane next to it, so no pixel is dead.
        let panes = float.map_or(&layout.panes, |f| &f.layout.panes);
        let (pane, rect) = panes.iter().copied().min_by_key(|(_, r)| distance(*r, x, y))?;
        let (side, distance) = nearest_side(rect, x, y);
        Some(if distance < REACH { Place::Beside(pane, side) } else { Place::Swap(pane) })
    }
}

/// The side a point is nearest to, and how far it is as a part of the extent.
fn nearest_side(rect: Rect, x: i32, y: i32) -> (Side, f64) {
    let far = |side: Side| {
        let (at, axis) = if side.axis() == Axis::Row { (x, Axis::Row) } else { (y, Axis::Column) };
        // The middle of the pixel, so that both sides of an axis count alike.
        let along = (f64::from(at - rect.start(axis)) + 0.5) / f64::from(rect.extent(axis).max(1));
        (side, if side.leads() { along } else { 1.0 - along })
    };
    Side::ALL.map(far).into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).expect("there are four sides")
}

fn distance(rect: Rect, x: i32, y: i32) -> i32 {
    let outside = |at: i32, start: i32, end: i32| (start - at).max(at - end + 1).max(0);
    // A pane with no room cannot be meant while another is near.
    let empty = i32::from(rect.width == 0 || rect.height == 0);
    outside(x, rect.x, rect.right()) + outside(y, rect.y, rect.bottom()) + empty
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Size;
    use crate::tree::ContentId;

    #[test]
    fn pointer_positions_mean_what_the_outline_shows() {
        let mut session = Session::default();
        let mut open = |place| session.open(ContentId(1), place).unwrap().0;
        let one = open(Place::NewWindow);
        let two = open(Place::Beside(one, Side::Right));
        let away = open(Place::NewWindow);
        let spot = session.spot(one).unwrap();
        let rect = |x, y, width, height| Rect { x, y, width, height };
        let cell = Size { width: 1, height: 1 };
        let frame = Frame { area: rect(0, 36, 1002, 600), divider: 2, smallest: cell, cell, inset: Size::default() };
        let view = View { window: spot.window, bar: rect(0, 0, 1002, 36), along: Axis::Row, tabs: &[rect(0, 0, 120, 36)], frame };
        let at = |part, x, y| session.target(Part::Pane(part), &view, x, y).map(|t| (t.place, t.outline));
        assert_eq!(at(away, 250, 336), Some((Place::Swap(one), rect(0, 36, 500, 600))));
        assert_eq!(at(away, 250, 80), Some((Place::Beside(one, Side::Top), rect(0, 36, 500, 299))));
        assert_eq!(at(away, 1, 300), Some((Place::Edge(spot.tab, Side::Left), rect(0, 36, 333, 600))));
        // The divider belongs to a pane beside it.
        assert!(matches!(at(away, 500, 336), Some((Place::Beside(p, Side::Right), _)) if p == one));
        assert_eq!(at(away, 59, 5), Some((Place::Bar(spot.window, 0), rect(0, 0, 0, 36))));
        assert_eq!(at(away, 60, 5), Some((Place::Bar(spot.window, 1), rect(120, 0, 0, 36))));
        // Itself, then the place it already has, then outside of everything.
        assert_eq!(at(two, 700, 336), None);
        assert_eq!(at(two, 450, 336), Some((Place::Beside(one, Side::Right), rect(502, 36, 500, 600))));
        assert_eq!(at(two, 450, 700), None);
        // The same tab in a bar at the side.
        let view = View { bar: rect(1002, 36, 200, 600), along: Axis::Column, tabs: &[rect(1002, 36, 200, 30)], ..view };
        let at = |y| session.target(Part::Pane(away), &view, 1100, y).map(|t| (t.place, t.outline));
        assert_eq!(at(50), Some((Place::Bar(spot.window, 0), rect(1002, 36, 200, 0))));
        assert_eq!(at(51), Some((Place::Bar(spot.window, 1), rect(1002, 66, 200, 0))));
    }
}
