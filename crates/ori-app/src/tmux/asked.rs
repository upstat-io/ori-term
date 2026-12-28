//! What the person does to a tab or a pane of tmux is asked of tmux, and shows once it was done
//! there.

use super::{Gateway, Tie};
use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use anyhow::{Result, anyhow, bail};
use ori_core::{Effect, Values};
use ori_mux::{Axis, ContentId, DividerId, PaneId, Part, Place, Side, TabId, WindowId};
use ori_tmux::{Talk, Turn};
use serde_json::Value;

pub fn way(side: Side) -> ori_tmux::Side {
    match side {
        Side::Left => ori_tmux::Side::Left,
        Side::Right => ori_tmux::Side::Right,
        Side::Top => ori_tmux::Side::Above,
        Side::Bottom => ori_tmux::Side::Below,
    }
}

/// Whether nobody said what is to run in a new one, so that tmux can start its own shell.
pub fn is_plain(given: &Values) -> bool {
    ["host", "profile", "command", "directory"].iter().all(|name| match given.get(*name) {
        None | Some(Value::Null) => true,
        Some(Value::Array(words)) => words.is_empty(),
        Some(_) => false,
    })
}

impl App {
    fn gateway_of(&self, pane: PaneId) -> Option<(&Gateway, ContentId, u64)> {
        let (id, own) = self.tmux.of_pane(self.content(pane)?)?;
        Some((self.tmux.gateways.get(&id)?, id, own))
    }

    pub fn is_of_tmux(&self, pane: PaneId) -> bool {
        self.gateway_of(pane).is_some()
    }

    /// Has something done to a pane of tmux. False if it is none.
    pub fn ask_tmux(&self, pane: PaneId, what: impl FnOnce(&mut Talk, u64) + Send + 'static) -> bool {
        let Some((gateway, _, own)) = self.gateway_of(pane) else { return false };
        gateway.link.ask(move |talk| what(talk, own));
        true
    }

    /// Has something done to the window of tmux that a tab shows. False if it shows none.
    pub fn ask_tmux_window(&self, tab: TabId, what: impl FnOnce(&mut Talk, u64) + Send + 'static) -> bool {
        let Some((id, window)) = self.tmux.of_tab(tab) else { return false };
        let Some(gateway) = self.tmux.gateways.get(&id) else { return false };
        gateway.link.ask(move |talk| what(talk, window));
        true
    }

    /// The same for the pane that a tab has active.
    pub fn ask_tmux_active(&self, tab: TabId, what: impl FnOnce(&mut Talk, u64) + Send + 'static) -> bool {
        self.session.tab(tab).is_some_and(|t| self.ask_tmux(t.focused(), what))
    }

    /// A tab of tmux holds only what tmux put there. Whatever else was to go into it gets a tab
    /// of its own.
    pub fn beside_tmux(&self, place: Place) -> Place {
        let tab = match place {
            Place::Beside(pane, _) | Place::Swap(pane) => self.session.spot(pane).map(|s| s.tab),
            Place::Edge(tab, _) | Place::Over(tab, _) => Some(tab),
            Place::Bar(..) | Place::Group(..) | Place::NewWindow => None,
        };
        let Some(tab) = tab.filter(|t| self.tmux.of_tab(*t).is_some()) else { return place };
        let home = self.session.windows().iter().find_map(|w| Some((w.id(), w.tabs().iter().position(|t| t.id() == tab)?)));
        home.map_or(place, |(window, index)| Place::Bar(window, index + 1))
    }

    /// Moves a pane of tmux within tmux. None if that has nothing to do with it.
    pub fn rearrange_tmux(&self, part: Part, place: Place) -> Option<Result<()>> {
        if self.tmux.is_empty() {
            return None;
        }
        let local = matches!(place, Place::Bar(..) | Place::Group(..) | Place::NewWindow);
        let of_tab = |tab: TabId| self.tmux.of_tab(tab).is_some();
        let (own, whole) = match part {
            // Which window and which place in the bar a whole tab has is ours to say.
            Part::Tab(tab) if of_tab(tab) && local => return None,
            Part::Tab(tab) if of_tab(tab) => {
                let panes = self.session.tab(tab).map(|t| t.panes()).unwrap_or_default();
                (Some(panes.first()?.id).filter(|_| panes.len() == 1), true)
            }
            Part::Pane(pane) if self.is_of_tmux(pane) => {
                let alone = self.session.spot(pane).and_then(|s| self.session.tab(s.tab)).is_some_and(|t| t.panes().len() == 1);
                if alone && local {
                    return None;
                }
                (Some(pane), alone)
            }
            _ => (None, false),
        };
        let into = match place {
            Place::Beside(pane, _) | Place::Swap(pane) => self.is_of_tmux(pane),
            Place::Edge(tab, _) | Place::Over(tab, _) => of_tab(tab),
            Place::Bar(..) | Place::Group(..) | Place::NewWindow => false,
        };
        if own.is_none() && !whole && !into {
            return None;
        }
        let moved = own.is_some_and(|own| match place {
            Place::Beside(other, side) => self.ask_tmux_both(own, other, move |talk, a, b| talk.join_pane(a, b, way(side))),
            Place::Swap(other) => self.ask_tmux_both(own, other, Talk::swap),
            Place::Bar(..) | Place::Group(..) | Place::NewWindow => self.ask_tmux(own, Talk::part_pane),
            Place::Edge(..) | Place::Over(..) => false,
        });
        Some(if moved { Ok(()) } else { Err(anyhow!("Panes can only be moved within the same tmux session, not into or out of one")) })
    }

    /// Has something done to two panes of the same tmux.
    fn ask_tmux_both(&self, pane: PaneId, other: PaneId, what: impl FnOnce(&mut Talk, u64, u64) + Send + 'static) -> bool {
        let (Some((gateway, id, own)), Some((_, other_id, other))) = (self.gateway_of(pane), self.gateway_of(other)) else { return false };
        if id != other_id || own == other {
            return false;
        }
        gateway.link.ask(move |talk| what(talk, own, other));
        true
    }

    /// Moves a divider of a tab of tmux as near to a point as its cells allow. False if the tab
    /// is none.
    pub fn move_tmux_divider(&self, at: usize, id: DividerId, to: i32) -> bool {
        let window = &self.windows[at];
        let Some(tab) = self.session.window(window.id).map(|w| w.active()).filter(|t| t.is_given()) else { return false };
        if let Some((pane, axis, cells)) = tab.moved_divider(id, to, &window.frame()) {
            let turn = if axis == Axis::Row { Turn::Columns } else { Turn::Rows };
            self.ask_tmux(pane, move |talk, own| talk.resize_pane(own, turn, cells));
        }
        true
    }

    pub fn stretch_tmux(&self, pane: PaneId, side: Side, cells: u16) -> bool {
        self.ask_tmux(pane, move |talk, own| talk.stretch(own, way(side), cells))
    }

    pub fn split_tmux(&self, pane: PaneId, side: Side) -> bool {
        self.ask_tmux(pane, move |talk, own| talk.split(own, way(side)))
    }

    /// Ends a window or a pane of tmux, as closing it here would end what runs in it. False if
    /// it is none. A tmux that was started in the part is let go of.
    pub fn shut_tmux(&mut self, part: Part) -> bool {
        if self.tmux.is_empty() {
            return false;
        }
        let ended = match part {
            Part::Tab(tab) => self.ask_tmux_window(tab, Talk::kill_window),
            Part::Pane(pane) => self.ask_tmux(pane, Talk::kill_pane),
            Part::Split(_) => false,
        };
        if !ended {
            let within = |pane: &ori_mux::Pane, tab: TabId| part == Part::Tab(tab) || part == Part::Pane(pane.id);
            let begun: Vec<_> = self.session.panes().filter(|(p, s)| within(p, s.tab)).map(|(p, _)| p.content).collect();
            begun.into_iter().filter(|c| self.tmux.gateways.contains_key(c)).collect::<Vec<_>>().into_iter().for_each(|c| self.leave_tmux(c));
        }
        ended
    }

    /// Lets go of every tmux that a window has to do with. What runs there goes on.
    pub fn leave_tmux_of(&mut self, window: WindowId) {
        let here: Vec<_> = self.session.panes().filter(|(_, s)| s.window == window).map(|(p, _)| p.content).collect();
        let shown = here.iter().filter_map(|c| self.tmux.of_pane(*c).map(|o| o.0));
        let mut all: Vec<_> = shown.chain(here.iter().copied().filter(|c| self.tmux.gateways.contains_key(c))).collect();
        all.sort_unstable();
        all.dedup();
        all.into_iter().for_each(|c| self.leave_tmux(c));
    }

    pub fn leave_every_tmux(&mut self) {
        self.tmux.gateways.keys().copied().collect::<Vec<_>>().into_iter().for_each(|c| self.leave_tmux(c));
    }

    /// The session without what only tmux can bring back.
    pub fn without_tmux(&self) -> ori_mux::Session {
        let mut session = self.session.clone();
        for tab in self.tmux.tabs() {
            let _ = session.close(Part::Tab(tab));
        }
        session
    }
}

pub fn commands() -> [Declared; 1] {
    [act("tmux.detach", "Detach from tmux session", "Panes", Effect::Arranges, crate::workspace::naming_pane(ori_core::Schema::default()), |app, event_loop, at, given| {
        let content = app.content(app.meant(at, given)?);
        let tie = content.and_then(|c| app.consoles.get(&c)).and_then(|c| c.tmux.clone());
        let gateway = match (tie, content) {
            (Some(Tie::Pane { gateway, .. }), _) | (Some(Tie::Gateway { .. }), Some(gateway)) => gateway,
            _ => bail!("This pane is not part of a tmux session"),
        };
        app.leave_tmux(gateway);
        app.settle(event_loop);
        Ok(Outcome::DONE)
    })]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn tmux_starts_a_shell_only_where_nobody_asked_for_something_else() {
        let of = |given: Value| is_plain(&given.as_object().unwrap().clone().into_iter().collect());
        assert!(of(json!({})) && of(json!({ "host": null, "profile": null, "command": [], "directory": null, "side": "left" })));
        for given in [json!({ "host": "" }), json!({ "profile": "a" }), json!({ "command": ["top"] }), json!({ "directory": "/" })] {
            assert!(!of(given.clone()), "{given}");
        }
    }
}
