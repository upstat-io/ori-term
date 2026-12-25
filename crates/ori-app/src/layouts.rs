//! Panes that are arranged at one word, and that keep to it if the person wants that.

use crate::app::App;
use crate::choice::words;
use crate::commands::{Declared, Outcome, act};
use crate::workspace::naming_pane;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{Arrangement, Large, PaneId, Side, TabId};
use serde_json::Value;

words! {
    /// What new panes keep to.
    pub enum Standing {
        /// Each goes where it is put.
        Free = "free",
        Columns = "columns",
        Rows = "rows",
        MainLeft = "main-left",
        MainRight = "main-right",
        MainTop = "main-top",
        MainBottom = "main-bottom",
        Grid = "grid",
    }
}

/// The same words, and one for whatever comes after what is there.
const NAMED: [(&str, Option<Arrangement>); 8] = [
    ("next", None),
    ("columns", Some(Arrangement::Columns)),
    ("rows", Some(Arrangement::Rows)),
    ("main-left", Some(Arrangement::Main(Side::Left))),
    ("main-right", Some(Arrangement::Main(Side::Right))),
    ("main-top", Some(Arrangement::Main(Side::Top))),
    ("main-bottom", Some(Arrangement::Main(Side::Bottom))),
    ("grid", Some(Arrangement::Grid)),
];

impl Standing {
    pub fn arrangement(self) -> Option<Arrangement> {
        Some(match self {
            Self::Free => return None,
            Self::Columns => Arrangement::Columns,
            Self::Rows => Arrangement::Rows,
            Self::MainLeft => Arrangement::Main(Side::Left),
            Self::MainRight => Arrangement::Main(Side::Right),
            Self::MainTop => Arrangement::Main(Side::Top),
            Self::MainBottom => Arrangement::Main(Side::Bottom),
            Self::Grid => Arrangement::Grid,
        })
    }
}

fn of_tmux(arrangement: Arrangement) -> ori_tmux::Arrangement {
    match arrangement {
        Arrangement::Columns => ori_tmux::Arrangement::Columns,
        Arrangement::Rows => ori_tmux::Arrangement::Rows,
        Arrangement::Main(side) => ori_tmux::Arrangement::Main(crate::tmux::way(side)),
        Arrangement::Grid => ori_tmux::Arrangement::Grid,
    }
}

/// What a tab keeps to, noted before a pane of it comes or goes.
pub struct Kept {
    tab: TabId,
    arrangement: Arrangement,
    large: Option<Large>,
}

impl App {
    /// What the tab of a pane keeps to. tmux arranges its own, and a pane of a float is none
    /// of those that stand in order.
    pub fn order_of(&self, pane: PaneId) -> Option<Kept> {
        let arrangement = self.settings.now.standing.arrangement()?;
        let tab = self.session.tab(self.session.spot(pane)?.tab)?;
        let own = !tab.is_given() && tab.float_of(pane).is_none();
        own.then(|| Kept { tab: tab.id(), arrangement, large: tab.large(arrangement) })
    }

    /// Has the panes that are there now stand in order again.
    pub fn stand_again(&mut self, kept: &Kept) {
        // A tab whose last pane has gone keeps to nothing.
        let _ = self.session.arrange(kept.tab, kept.arrangement, kept.large);
    }
}

pub fn commands() -> [Declared; 3] {
    let tab = Schema::default().with_default("tab", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the tab to act on. Defaults to the current tab.");
    let words = Kind::choice(&NAMED.map(|n| n.0));
    [
        act(
            "pane.arrange",
            "Set pane layout",
            "Panes",
            Effect::Arranges,
            tab.with_default("as", words, "next", "Layout to apply. Use `next` to step through all layouts in turn.")
                .called(&["Use next pane layout", "Use side-by-side pane layout", "Use stacked pane layout", "Use layout with large pane on the left", "Use layout with large pane on the right", "Use layout with large pane at the top", "Use layout with large pane at the bottom", "Use grid pane layout"]),
            |app, event_loop, at, given| {
                let tab = app.tab_meant(at, given)?;
                let next = app.session.tab(tab).context("The tab was not found. It may have been closed.")?.next_arrangement();
                let arrangement = NAMED.iter().find(|n| Some(n.0) == given["as"].as_str()).and_then(|n| n.1).unwrap_or(next);
                if app.ask_tmux_active(tab, move |talk, pane| talk.arrange(pane, of_tmux(arrangement))) {
                    return Ok(Outcome::DONE);
                }
                app.session.arrange(tab, arrangement, None)?;
                app.settle(event_loop);
                Ok(Outcome::DONE)
            },
        ),
        act("pane.turn", "Switch split between side by side and stacked", "Panes", Effect::Arranges, naming_pane(Schema::default()), |app, event_loop, at, given| {
            let pane = app.meant(at, given)?;
            if app.is_of_tmux(pane) {
                bail!("Cannot rotate a single row of panes in a tmux session. Choose a layout for the whole tab instead.");
            }
            // One that stands alone has nothing to turn.
            if app.session.turn(pane).is_ok() {
                app.settle(event_loop);
            }
            Ok(Outcome::DONE)
        }),
        act("pane.to_first", "Swap with main pane", "Panes", Effect::Arranges, naming_pane(Schema::default()), to_first),
    ]
}

/// Has a pane change places with the large one, or with the first if none is.
fn to_first(app: &mut App, event_loop: &winit::event_loop::ActiveEventLoop, at: usize, given: &Values) -> Result<Outcome> {
    let pane = app.meant(at, given)?;
    let spot = app.session.spot(pane).context("The pane was not found. It may have been closed.")?;
    let first = app.session.tab(spot.tab).and_then(|t| t.first()).context("the tab has no pane")?;
    if first != pane {
        app.rearrange(event_loop, ori_mux::Part::Pane(pane), ori_mux::Place::Swap(first))?;
    }
    Ok(Outcome::DONE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_kept_to_is_what_can_be_asked_for() {
        let kept: Vec<_> = Standing::WORDS.iter().map(|w| (*w, serde_json::from_value::<Standing>((*w).into()).unwrap().arrangement())).collect();
        assert_eq!((kept[0], &kept[1..]), (("free", None), &NAMED[1..]));
    }
}
