//! What a pane keeps of a drag out of it. What is done with that is in `dragout.rs`.

use crate::giving::{Giving, News};
use crate::system::Gift;
use ori_vt::terminal::drags::Tell;
use std::sync::Arc;

/// How far the pointer goes with the button held until that is no click any more, in logical
/// pixels.
const FAR: f64 = 5.0;

/// What became of a drag, by its number.
#[derive(Debug)]
pub enum Step {
    /// The program says something.
    Program(News),
    /// The desktop says how it goes with the target.
    Target(Tell<'static>),
}

/// The drag out of a pane. It ends with this, and with it all who wait for its data.
pub struct Out {
    pub number: u64,
    pub giving: Arc<Giving>,
    /// Once the desktop has it.
    pub gift: Option<Gift>,
    /// What is under the pointer would take it now.
    pub wanted: bool,
    /// It has fallen, and the target may still read.
    pub fallen: bool,
}

impl Drop for Out {
    fn drop(&mut self) {
        self.giving.stop();
    }
}

/// What a pane knows of drags out of it.
#[derive(Default)]
pub struct Outgoing {
    /// Where the button went down, if the program lets things be dragged out from there.
    pub pressed: Option<(f64, f64)>,
    pub out: Option<Box<Out>>,
}

impl Outgoing {
    /// Whether a drag may begin with the next movement.
    pub fn is_pressed(&self) -> bool {
        self.pressed.is_some()
    }

    pub fn state(&self) -> Option<&'static str> {
        self.out.as_ref().map(|out| match out.gift {
            None => "asked for",
            Some(_) if out.fallen => "fallen",
            Some(_) if out.wanted => "wanted",
            Some(_) => "carried",
        })
    }

    /// Whether the pointer has gone so far that it is a drag. It says so once.
    pub fn pulls(&mut self, to: (f64, f64), scale: f64) -> Option<(f64, f64)> {
        self.pressed.take_if(|p| (to.0 - p.0).hypot(to.1 - p.1) > FAR * scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_with_a_shaking_hand_is_no_drag() {
        let mut outgoing = Outgoing { pressed: Some((100.0, 100.0)), out: None };
        assert_eq!(outgoing.pulls((103.0, 103.0), 1.0), None);
        assert_eq!(outgoing.pulls((106.0, 106.0), 2.0), None);
        assert_eq!(outgoing.pulls((104.0, 104.0), 1.0), Some((100.0, 100.0)));
        assert_eq!(outgoing.pulls((200.0, 200.0), 1.0), None, "it began already");
    }
}
