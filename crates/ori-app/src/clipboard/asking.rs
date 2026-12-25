//! Programs in panes that want the clipboard: what they ask for, the person's answer, and
//! what they get.

use super::Which;
use super::reading::{Answer, Deed, Leave, Ruling, question};
use crate::app::App;
use crate::asking;
use crate::chrome::Sign;
use crate::commands::{Declared, Outcome, act};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use anyhow::Context;
use ori_core::{Effect, Right};
use ori_mux::{ContentId, WindowId};
use ori_pty::Writer;
use ori_vt::mode::Mode;
use ori_vt::terminal::clip::{Asker, Clip, Part, Trouble, pasting};
use ori_vt::terminal::clipboard_reply;
use serde_json::Value;
use std::time::Instant;

const ANSWER: &str = "clipboard.answer";

#[derive(Debug, PartialEq)]
pub enum Request {
    /// Text alone, by a name of the clipboard that the answer repeats.
    Text { selection: String, bell: bool },
    Kinds(Asker, Vec<String>),
    Put(Asker, Vec<Part>),
    /// Text that needs no word back.
    Copied(Which, Vec<u8>),
}

fn named(selection: &str) -> Which {
    Which::primary(selection.contains('p'))
}

impl Request {
    fn deed(&self) -> Deed {
        if matches!(self, Self::Text { .. } | Self::Kinds(..)) { Deed::Read } else { Deed::Write }
    }

    fn asker(&self) -> Asker {
        match self {
            Self::Kinds(asker, _) | Self::Put(asker, _) => asker.clone(),
            Self::Text { selection, .. } => Asker { primary: named(selection) == Which::Primary, ..Asker::default() },
            Self::Copied(which, _) => Asker { primary: *which == Which::Primary, ..Asker::default() },
        }
    }

    /// What a program is told that does not get it. One that waits for text would wait on.
    fn denied(self, trouble: Trouble) -> Option<String> {
        match self {
            Self::Text { selection, bell } => Some(clipboard_reply(&selection, b"", bell)),
            Self::Kinds(asker, _) => Some(asker.read_failed(trouble)),
            Self::Put(asker, _) => Some(asker.write_failed(trouble)),
            Self::Copied(..) => None,
        }
    }
}

impl App {
    pub fn clip_said(&mut self, content: ContentId, said: Clip) {
        match said {
            Clip::Read(asker, kinds) => self.asks_clipboard(content, Request::Kinds(asker, kinds)),
            Clip::Write(asker, parts) => self.asks_clipboard(content, Request::Put(asker, parts)),
            Clip::List(asker) => {
                let Some(writer) = self.consoles.get(&content).map(|c| c.pane.writer()) else { return };
                if self.settings.now.may_read == Leave::Never {
                    return reply(&writer, asker.read_failed(Trouble::Refused));
                }
                self.clipboards.kinds(Which::primary(asker.primary), move |kinds| reply(&writer, match kinds {
                    Ok(kinds) => asker.listed(&kinds),
                    Err(trouble) => asker.read_failed(trouble),
                }));
            }
        }
    }

    pub fn asks_clipboard(&mut self, content: ContentId, request: Request) {
        let deed = request.deed();
        let leave = if deed == Deed::Read { self.settings.now.may_read } else { self.settings.now.may_write };
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let writer = console.pane.writer();
        match console.asked.rule(leave, deed, request.asker(), request, Instant::now()) {
            Ruling::Allowed(request) => self.grant(&writer, request),
            Ruling::Refused(request) => deny(&writer, request, Trouble::Refused),
            Ruling::Busy(request) => deny(&writer, request, Trouble::Busy),
            Ruling::Waits => self.windows.iter_mut().for_each(|w| w.refresh()),
        }
    }

    /// Whoever has the clipboard may be slow with it. The program gets it when it is there,
    /// and nobody else waits.
    fn grant(&mut self, writer: &Writer, request: Request) {
        let writer = writer.clone();
        match request {
            Request::Text { selection, bell } => self.clipboards.get(named(&selection), vec![super::TEXT.into()], move |found| {
                let text = found.ok().and_then(|mut f| f.pop()).map(|(_, text)| text).unwrap_or_default();
                reply(&writer, clipboard_reply(&selection, &text, bell));
            }),
            Request::Kinds(asker, kinds) => self.clipboards.get(Which::primary(asker.primary), kinds, move |found| reply(&writer, match found {
                Ok(found) => asker.told(&found),
                Err(trouble) => asker.read_failed(trouble),
            })),
            // It would only lose what is there.
            Request::Put(asker, parts) if parts.is_empty() => reply(&writer, asker.written()),
            Request::Put(asker, parts) => self.clipboards.put(Which::primary(asker.primary), parts, move |done| reply(&writer, match done {
                Ok(()) => asker.written(),
                Err(trouble) => asker.write_failed(trouble),
            })),
            Request::Copied(which, text) => self.clipboards.write(which, &String::from_utf8_lossy(&text)),
        }
    }

    /// Whether the program there wants to hear of a paste, and what can be had, and not the
    /// text. If so, it does.
    pub fn tells_of_paste(&mut self, content: ContentId, which: Which) -> bool {
        let Some(console) = self.consoles.get_mut(&content).filter(|c| c.pane.with(|t| t.mode(Mode::PasteKinds))) else { return false };
        let primary = which == Which::Primary;
        let (word, writer) = (console.asked.pastes(primary, Instant::now()), console.pane.writer());
        self.clipboards.kinds(which, move |kinds| {
            if let Ok(kinds) = kinds && !kinds.is_empty() {
                writer.write(pasting(primary, &kinds, &word));
            }
        });
        true
    }

    /// The pane of a window where a program waits for an answer.
    fn asks_in(&self, window: WindowId) -> Option<ContentId> {
        let mut panes = self.session.panes().filter(|(_, spot)| spot.window == window).map(|(pane, _)| pane.content);
        panes.find(|c| self.consoles.get(c).is_some_and(|c| c.asked.first().is_some()))
    }

    fn asked_there(&self, content: ContentId) -> Option<(u64, String)> {
        let (number, deed, asker) = self.consoles.get(&content)?.asked.first()?;
        Some((number, question(deed, asker, self.running(content).as_deref())))
    }

    /// The sign that a program waits. It is for the person to open the question.
    pub fn clipboard_sign(&self, window: WindowId) -> Option<Sign> {
        let (_, says) = self.asked_there(self.asks_in(window)?)?;
        Some(Sign { says, warns: false, leads: ANSWER })
    }

    fn open_question(&mut self, at: usize) {
        let asks = self.asks_in(self.windows[at].id).and_then(|c| Some((c, self.asked_there(c)?)));
        let Some((content, (number, asks))) = asks else { return };
        let Some(pane) = self.session.showing(content).map(|(p, _)| p.id.0) else { return };
        let item = |title: &str, detail: &str, answer: Answer| {
            let choice = Choice::Sure(ANSWER.into(), asking::says(Answer::WORDS[answer as usize], pane, number));
            Item { title: title.into(), detail: detail.into(), keys: String::new(), also: String::new(), choice }
        };
        let items = vec![
            item("Deny once", "", Answer::Refused),
            item("Allow once", "", Answer::Once),
            item("Allow until this pane closes", "You will not be asked again for this pane", Answer::Always),
            item("Deny until this pane closes", "You will not be asked again for this pane", Answer::Never),
        ];
        self.open_overlay(at, Open::list(Picker::question(asks, items)), None);
    }

    fn answer_clipboard(&mut self, content: ContentId, answer: Answer, number: Option<u64>) {
        let Some(console) = self.consoles.get_mut(&content) else { return };
        let writer = console.pane.writer();
        for (may, request) in console.asked.answer(answer, number) {
            if may { self.grant(&writer, request) } else { deny(&writer, request, Trouble::Refused) }
        }
        self.windows.iter_mut().for_each(|w| w.refresh());
    }
}

/// One that asks and does not read may not fill the memory with what it asked for.
fn reply(writer: &Writer, said: String) {
    writer.answer(said.into());
}

fn deny(writer: &Writer, request: Request, trouble: Trouble) {
    if let Some(answer) = request.denied(trouble) {
        reply(writer, answer);
    }
}

pub fn commands() -> Vec<Declared> {
    vec![act(ANSWER, "Review clipboard request", "Edit", Effect::Risks, asking::given(Answer::WORDS), |app, _, at, given| {
        let Some(answer) = asking::answer::<Answer>(given) else {
            app.open_question(at);
            return Ok(Outcome::DONE);
        };
        let content = match given.get("pane").and_then(Value::as_u64) {
            Some(pane) => app.content(ori_mux::PaneId(pane)).context("The pane was not found. It may have been closed.")?,
            None => app.asks_in(app.windows[at].id).context("No program is waiting for an answer")?,
        };
        app.answer_clipboard(content, answer, given.get("request").and_then(Value::as_u64));
        Ok(Outcome::DONE)
    }).needs(&[Right::Clipboard])]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_refused_hears_of_it_in_the_words_it_asked_in() {
        let asker = Asker { id: "7".into(), ..Asker::default() };
        assert_eq!(Request::Text { selection: "c".into(), bell: true }.denied(Trouble::Refused).unwrap(), "\x1b]52;c;\x07");
        assert_eq!(Request::Kinds(asker.clone(), vec![]).denied(Trouble::Busy).unwrap(), "\x1b]5522;type=read:status=EBUSY:id=7\x1b\\");
        assert_eq!(Request::Put(asker, vec![]).denied(Trouble::Refused).unwrap(), "\x1b]5522;type=write:status=EPERM:id=7\x1b\\");
        assert_eq!(Request::Copied(Which::Clipboard, vec![]).denied(Trouble::Refused), None);
    }

    #[test]
    fn each_is_asked_for_as_what_it_is() {
        let text = Request::Text { selection: "p0".into(), bell: false };
        assert_eq!((text.deed(), text.asker().primary), (Deed::Read, true));
        let copied = Request::Copied(Which::Clipboard, vec![]);
        assert_eq!((copied.deed(), copied.asker().primary), (Deed::Write, false));
    }
}
