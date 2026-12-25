//! Things that a person drags out of a program: a press and a movement in a pane whose program
//! offers something. The program says what it has, the desktop carries it, and the data goes
//! from one to the other past this thread (`giving.rs`).

use crate::app::{App, Signal};
use crate::console::Console;
use crate::giving::{self, Giving, News};
use crate::handing;
use crate::outgoing::{Out, Step};
use crate::pane::Pane;
use crate::window::{Hold, Window};
use ori_mux::{ContentId, PaneId};
use ori_vt::input::{Button, Mods};
use ori_vt::terminal::drags::Tell;
use std::sync::atomic::{AtomicU64, Ordering};

/// The desktop would not take it, or the button was let go before the program had answered.
const NOT_NOW: &str = "EPERM";

impl Pane {
    /// A button went down at a point, or up. With Shift held the mouse selects text, whatever
    /// the program would like.
    pub fn minds_press(&mut self, button: Button, down: bool, at: (f64, f64), mods: Mods) {
        let from = down && button == Button::Left && !mods.has(Mods::SHIFT) && self.with(|t| t.drags_from().is_some());
        self.outgoing.pressed = from.then_some(at);
    }

    fn tells_drag(&self, what: Tell) -> bool {
        let bytes = self.tell(|t| t.tell_drag(what));
        let told = bytes.is_some();
        bytes.into_iter().for_each(|b| self.write(b));
        told
    }

    /// Ends the drag out of it, wherever it is.
    pub fn stops_drag(&mut self) {
        if self.outgoing.out.take().is_some() {
            self.tells_drag(Tell::Cancelled);
        }
    }
}

impl App {
    /// Asks a program what it has, once the pointer has gone far enough from where it was pressed.
    /// Where nothing can be carried none begins, and the mouse selects text.
    pub fn pulls_out(&mut self, at: usize, pane: PaneId) {
        if !self.carries_gifts() {
            return;
        }
        let (to, scale) = (self.windows[at].pointer, self.windows[at].handle.scale_factor());
        let Some(content) = self.content(pane) else { return };
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let Some(from) = console.pane.outgoing.pulls(to, scale) else { return };
        // A target that never got through with the one before must not keep the person from this.
        console.pane.stops_drag();
        static LAST: AtomicU64 = AtomicU64::new(0);
        let number = LAST.fetch_add(1, Ordering::Relaxed);
        let proxy = self.proxy.clone();
        let elsewhere = console.pane.with(|t| t.drags_from().is_some_and(|m| !handing::is_here(m)));
        let giving = Giving::begin(number, elsewhere, move |news| drop(proxy.send_event(Signal::Out(content, number, Step::Program(news)))));
        let spot = console.spot_at(from);
        console.pane.tell(|t| t.take_drags(giving::takes, number));
        if console.pane.tells_drag(Tell::Begins { cell: (spot.column, spot.row), pixel: (spot.x as i32, spot.y as i32) }) {
            console.pane.outgoing.out = Some(Box::new(Out { number, giving, gift: None, wanted: false, fallen: false }));
            console.pane.selection = None;
            self.windows[at].handle.request_redraw();
        }
    }

    /// Goes on with a drag out of a pane, if it is still that one.
    pub fn goes_out(&mut self, content: ContentId, number: u64, step: Step) {
        let is_this = |c: &&mut Console| c.pane.outgoing.out.as_ref().is_some_and(|o| o.number == number);
        let Some(console) = self.consoles.get_mut(&content).filter(is_this) else { return };
        match step {
            Step::Program(News::Ready) => self.hands_out(content),
            Step::Program(News::Ask(kind)) => drop(console.pane.tells_drag(Tell::Wants(kind))),
            Step::Program(News::Show(number)) => console.pane.outgoing.out.iter().filter_map(|o| o.gift.as_ref()).for_each(|g| g.shows(number)),
            // It knows, so it is told nothing.
            Step::Program(News::Stop(_)) => console.pane.outgoing.out = None,
            Step::Target(tell) => {
                console.pane.tells_drag(tell);
                match tell {
                    Tell::Done(_) | Tell::Cancelled => console.pane.outgoing.out = None,
                    Tell::Would(does) => console.pane.outgoing.out.iter_mut().for_each(|o| o.wanted = does > 0),
                    Tell::Dropped => console.pane.outgoing.out.iter_mut().for_each(|o| o.fallen = true),
                    _ => {}
                }
            }
        }
    }

    /// Gives what a program has to the desktop, if the person still holds it.
    fn hands_out(&mut self, content: ContentId) {
        let holds = |w: &Window| matches!(w.hold, Some((Button::Left, Hold::Pane(pane))) if self.content(pane) == Some(content));
        let at = self.windows.iter().position(holds);
        let Some(console) = self.consoles.get(&content) else { return };
        let Some(out) = &console.pane.outgoing.out else { return };
        let (giving, number, proxy) = (out.giving.clone(), out.number, self.proxy.clone());
        let hears = Box::new(move |tell| drop(proxy.send_event(Signal::Out(content, number, Step::Target(tell)))));
        let gift = at.and_then(|at| self.gives_away(at, giving, hears));
        if let Some(at) = at.filter(|_| gift.is_some()) {
            // The desktop has the button now, and never says that it went up.
            self.windows[at].hold = None;
        }
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let started = gift.is_some();
        console.pane.tells_drag(if started { Tell::Started } else { Tell::Refused(NOT_NOW) });
        if started {
            console.lets_go();
        }
        match &mut console.pane.outgoing.out {
            Some(out) if started => out.gift = gift,
            out => *out = None,
        }
    }
}
