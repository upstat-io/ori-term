//! What the person sees of a command that waits, and what they can do with it.

use super::Offer;
use crate::app::App;
use crate::chrome::Sign;
use crate::commands::{Declared, Outcome, act};
use anyhow::{Context, Result};
use ori_core::{Effect, Schema, Values};
use ori_mux::{ContentId, WindowId};

const INSERT: &str = "prompt.insert";
const DISMISS: &str = "prompt.dismiss";

impl App {
    fn offered_in(&self, window: WindowId) -> Option<(ContentId, &Offer)> {
        let tab = self.session.window(window)?.active();
        let content = tab.panes().into_iter().find(|p| p.id == tab.focused())?.content;
        Some((content, self.consoles.get(&content)?.offer.as_ref()?))
    }

    /// Of the pane with the keyboard, as the key that it names goes there.
    pub fn offer_sign(&self, window: WindowId) -> Option<Sign> {
        let (_, offer) = self.offered_in(window).filter(|(_, offer)| offer.is_stuck())?;
        let (keys, command) = (self.keys_of(INSERT, &Values::new()), offer.brief());
        let says = if keys.is_empty() { format!("Click here to put \"{command}\" at the prompt") } else { format!("{keys} puts \"{command}\" at the prompt") };
        Some(Sign { says, warns: false, leads: INSERT })
    }

    /// Takes it from the pane with the keyboard, for the person to do with as they say.
    fn take_offer(&mut self, at: usize) -> Result<(ContentId, Offer)> {
        let window = self.windows[at].id;
        let content = self.offered_in(window).map(|(content, _)| content);
        let taken = content.and_then(|c| Some((c, self.consoles.get_mut(&c)?.offer.take()?)));
        self.windows[at].refresh();
        taken.context("No restored command is waiting in this pane")
    }
}

pub fn commands() -> [Declared; 2] {
    [
        // It is for the person to run it, whatever was saved: they see where it stands.
        act(INSERT, "Put command from before restart at the prompt", "Edit", Effect::Risks, Schema::default(), |app, _, at, _| {
            let (content, offer) = app.take_offer(at)?;
            if let Some(console) = app.consoles.get_mut(&content) {
                console.pane.input(offer.line().as_bytes().to_vec());
            }
            Ok(Outcome::DONE)
        }),
        act(DISMISS, "Forget command from before restart", "Edit", Effect::Arranges, Schema::default(), |app, _, at, _| {
            app.take_offer(at)?;
            Ok(Outcome::DONE)
        }),
    ]
}
