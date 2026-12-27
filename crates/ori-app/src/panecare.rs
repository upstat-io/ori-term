//! Two things that a person may want of single panes: that the one under the pointer has the
//! keyboard, and that the text of one is larger or smaller than that of the others.

use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use crate::settings::SIZES;
use crate::window::Under;
use crate::workspace::naming_pane;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::PaneId;
use winit::event_loop::ActiveEventLoop;

impl Under {
    /// The pane that a point belongs to, whatever part of it that is.
    fn pane(self) -> Option<PaneId> {
        match self {
            Self::Pane(pane) | Self::Handle(pane) | Self::Scrollbar(pane) => Some(pane),
            _ => None,
        }
    }
}

/// Where the pointer goes, for a keyboard that follows it.
#[derive(Debug, Default)]
pub struct Follower {
    /// It has come into the window and not moved in it yet. A window that opens under a
    /// pointer at rest is told of it in the same way.
    came: bool,
}

impl Follower {
    /// The pane that a move took the pointer into. `was` is what it was known to be on, and
    /// `left` what lies now at the point it left: a pane that came to lie under a pointer at
    /// rest was not gone into.
    /// What it went into while the window had no keyboard to give counts once it has.
    pub fn moved(&mut self, was: Under, left: Under, to: Under, gives: bool) -> Option<PaneId> {
        if was == Under::Nothing {
            self.came = true;
            return None;
        }
        let into = to.pane().filter(|pane| self.came || left.pane() != Some(*pane));
        self.came = into.is_some() && !gives;
        into.filter(|_| gives)
    }
}

/// The text size of a pane, so many steps from that of its window.
pub fn size(window: f32, steps: f32) -> f32 {
    (window + steps).clamp(*SIZES.start(), *SIZES.end())
}

impl App {
    /// Gives the keyboard to the pane that the pointer went into. Nothing else brings it there:
    /// no new layout, no pointer at rest, and no move while something is open or typed for a
    /// search.
    pub fn keyboard_follows(&mut self, event_loop: &ActiveEventLoop, at: usize, was: Under, from: (f64, f64), to: Under) {
        let window = &self.windows[at];
        let (left, gives) = (window.at(from.0 as i32, from.1 as i32), window.focused && window.overlay.is_none());
        let gives = gives && !self.is_finding(at);
        let Some(pane) = self.pointing.follower.moved(was, left, to, gives) else { return };
        if self.current(at) != Some(pane) && self.session.focus_pane(pane).is_ok() {
            self.settle_chosen(event_loop);
        }
    }

    /// Changes the text size of one pane by some pixels, or takes that back.
    fn step_size(&mut self, at: usize, given: &Values, by: Option<f32>) -> Result<Outcome> {
        let pane = self.meant(at, given)?;
        if self.is_of_tmux(pane) {
            bail!("Cannot change the font size of one pane in a tmux session because its panes share one font size");
        }
        let spot = self.session.spot(pane).context("The pane was not found. It may have been closed.")?;
        let window = self.windows.iter().position(|w| w.id == spot.window).context("The window was not found. It may have been closed.")?;
        let whole = self.windows[window].font_size;
        let content = self.content(pane).context("The pane was not found. It may have been closed.")?;
        let console = self.consoles.get_mut(&content).context("No program is running in the pane yet. Wait a moment and try again.")?;
        // Counted from what shows, so that a step beyond the largest is not to be taken back.
        let steps = by.map_or(0.0, |by| size(whole, size(whole, console.steps) - whole + by) - whole);
        if std::mem::replace(&mut console.steps, steps) != steps {
            self.changed();
            if let Some(shown) = self.session.window(spot.window) {
                self.windows[window].arrange(shown.active(), &mut self.consoles, &self.text)?;
            }
        }
        Ok(Outcome::DONE)
    }
}

pub fn commands() -> [Declared; 2] {
    let by = naming_pane(Schema::default()).with_default("by", Kind::Number { min: -100.0, max: 100.0 }, 1.0, "Amount to add to the font size. Decimal numbers are allowed, and a negative number makes it smaller.").named_for([("Increase font size in the current pane", 1.0.into()), ("Decrease font size in the current pane", (-1.0).into())]);
    [
        act("pane.font_size", "Adjust font size in the current pane", "View", Effect::Arranges, by, |app, _, at, given| app.step_size(at, given, Some(given["by"].as_f64().unwrap_or(0.0) as f32))),
        act("pane.font_size_reset", "Reset font size in the current pane", "View", Effect::Arranges, naming_pane(Schema::default()), |app, _, at, given| app.step_size(at, given, None)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Under = Under::Pane(PaneId(1));
    const B: Under = Under::Pane(PaneId(2));

    #[test]
    fn only_a_pointer_that_goes_into_a_pane_brings_the_keyboard() {
        let mut follower = Follower::default();
        assert_eq!(follower.moved(A, A, B, true), Some(PaneId(2)));
        assert_eq!(follower.moved(B, B, B, true), None, "it moves within one");
        // The other pane was closed, or put elsewhere, under a pointer at rest.
        assert_eq!(follower.moved(A, B, B, true), None);
        assert_eq!(follower.moved(B, B, Under::Nothing, true), None);
        // Its marks and its bar are parts of it.
        assert_eq!(follower.moved(A, A, Under::Handle(PaneId(1)), true), None);
        assert_eq!(follower.moved(A, A, Under::Scrollbar(PaneId(2)), true), Some(PaneId(2)));
        assert_eq!(follower.moved(Under::ListEdge, Under::ListEdge, A, true), Some(PaneId(1)));
        // While a list is open, or another window has the keyboard, it does nothing yet.
        assert_eq!(follower.moved(A, A, B, false), None);
        assert_eq!((follower.moved(B, B, B, true), follower.moved(B, B, B, true)), (Some(PaneId(2)), None));
    }

    #[test]
    fn a_window_that_comes_under_a_pointer_at_rest_changes_nothing() {
        let mut follower = Follower::default();
        assert_eq!(follower.moved(Under::Nothing, A, A, true), None);
        assert_eq!(follower.moved(A, A, A, true), Some(PaneId(1)), "but a pointer that came in and goes on does");
        assert_eq!(follower.moved(A, A, A, true), None);
    }

    #[test]
    fn a_pane_keeps_its_distance_from_the_size_of_the_window() {
        assert_eq!((size(15.0, -4.0), size(20.0, -4.0), size(6.0, -4.0), size(199.0, 4.0)), (11.0, 16.0, 5.0, 200.0));
    }
}
