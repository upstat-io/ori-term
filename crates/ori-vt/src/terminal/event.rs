//! What a program does that concerns the world outside the grid.

use super::{Drag, Notice, Wish};
use super::clip::Clip;
use crate::music::Note;
use std::collections::VecDeque;

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The tone that the program wants for it, if any. Its volume may be 0.
    Bell(Option<Note>),
    /// For whoever lets programs play.
    Music(Vec<Note>),
    /// The program wants to be looked at.
    Attention,
    Title(String),
    /// A shorter name for the tab, or none any more if it is empty.
    TabTitle(String),
    /// A `file://` URL or a path, as the shell reported it.
    Directory(String),
    Notify(Box<Notice>),
    /// The program takes back what it had announced under this name.
    NoticeClosed(String),
    /// The program asks, under a name of its own, what is still on show.
    NoticesAsked(String),
    /// ConEmu progress: `None` clears it.
    Progress(Option<Progress>),
    /// Text for the clipboard (`c`), primary selection (`p`) and so on.
    ClipboardWrite { selection: String, data: Vec<u8> },
    ClipboardRead { selection: String, bell: bool },
    /// The same for data of every kind.
    Clip(Clip),
    Drag(Drag),
    /// It is another now, or none. See [`Terminal::pointer_shape`].
    PointerShape,
    PaletteChanged,
    /// `None` takes it away.
    Variable { name: String, value: Option<String> },
    /// What the program runs in is another. See [`Terminal::contexts`].
    Contexts,
    /// What programs say they are doing is another. See [`Terminal::doing`].
    Status,
    /// There is a status line now, or none any more, and the screen has one row less or more.
    /// See [`super::Terminal::status_line`].
    StatusLine,
    CommandStarted,
    CommandFinished { exit: Option<i32> },
    /// A program wants something of the window.
    Wish(Wish),
    /// A sequence with no built-in meaning, for plugins to handle.
    Unhandled { kind: Sequence, data: Vec<u8> },
}

impl Event {
    /// What it holds beside itself. Each kind is named, so that a new one cannot wait without
    /// bound unseen.
    fn weight(&self) -> usize {
        match self {
            Self::Title(text) | Self::TabTitle(text) | Self::Directory(text) => text.len(),
            Self::Notify(notice) => notice.weight(),
            Self::NoticeClosed(id) | Self::NoticesAsked(id) => id.len(),
            Self::Variable { name, value } => name.len() + value.as_ref().map_or(0, String::len),
            Self::ClipboardWrite { selection, data } => selection.len() + data.len(),
            Self::ClipboardRead { selection, bell: _ } => selection.len(),
            Self::Unhandled { kind: _, data } => data.len(),
            Self::Clip(clip) => clip.weight(),
            Self::Music(notes) => std::mem::size_of_val(&notes[..]),
            Self::Drag(Drag::Runs(machine)) => machine.len(),
            Self::Drag(Drag::Taken { .. } | Drag::Refused | Drag::Would(_) | Drag::Wants(_) | Drag::Done) => 0,
            Self::Bell(_) | Self::Attention | Self::Progress(_) | Self::PointerShape | Self::PaletteChanged | Self::Contexts => 0,
            Self::Status | Self::StatusLine | Self::CommandStarted | Self::CommandFinished { .. } | Self::Wish(_) => 0,
        }
    }
}

/// What a list of names holds. Short ones take less room than what stands for them in the list.
pub(super) fn weight_of(names: &[String]) -> usize {
    size_of_val(names) + names.iter().map(String::len).sum::<usize>()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sequence {
    Osc,
    Dcs,
    Apc,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    pub state: ProgressState,
    pub percent: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProgressState {
    Normal,
    Error,
    Indeterminate,
    Paused,
}

/// What happened and was not taken yet. When whoever takes it falls behind, the
/// latest matters most, so the oldest goes.
#[derive(Default)]
pub(super) struct Events {
    waiting: VecDeque<Event>,
    /// Bytes of text and data in them.
    held: usize,
}

impl Events {
    const MOST: usize = 4096;
    /// One event may be larger, and is then alone.
    const MOST_HELD: usize = 16 << 20;

    pub fn push(&mut self, event: Event) {
        self.held += event.weight();
        self.waiting.push_back(event);
        while self.waiting.len() > Self::MOST || self.held > Self::MOST_HELD && self.waiting.len() > 1 {
            self.held -= self.waiting.pop_front().map_or(0, |e| e.weight());
        }
    }

    pub fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

impl From<Events> for Vec<Event> {
    fn from(events: Events) -> Self {
        events.waiting.into()
    }
}
