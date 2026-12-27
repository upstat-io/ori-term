//! What a program calls its window, the shorter name it may give the tab, and what it kept of
//! both to put back.

use super::words::plain;
use super::{Event, Machine};
use std::fmt::Write;

/// How many titles are kept.
pub(super) const TITLES: usize = 16;
/// How many of them have a place that a program can name.
const PLACES: usize = 10;

#[derive(Default)]
pub(super) struct Titles {
    window: String,
    /// Empty while the tab goes by the window's.
    tab: String,
    kept: Kept,
}

#[derive(Default)]
struct Kept {
    window: Vec<String>,
    tab: Vec<String>,
}

impl Titles {
    pub(super) fn window(&self) -> &str {
        &self.window
    }

    pub(super) fn tab(&self) -> Option<&str> {
        (!self.tab.is_empty()).then_some(&self.tab)
    }

    /// How many are kept of the window's.
    pub(super) fn len(&self) -> usize {
        self.kept.window.len()
    }

    /// What brings all of it about in another terminal.
    pub(super) fn again(&self, out: &mut dyn Write) {
        // The window's come first, as each of them ends the name of the tab.
        for title in &self.kept.window {
            let _ = write!(out, "\x1b]2;{title}\x07\x1b[22;2t");
        }
        if !self.window.is_empty() || !self.kept.window.is_empty() {
            let _ = write!(out, "\x1b]2;{}\x07", self.window);
        }
        for title in &self.kept.tab {
            let _ = write!(out, "\x1b]1;{title}\x07\x1b[22;1t");
        }
        if !self.tab.is_empty() || !self.kept.tab.is_empty() {
            let _ = write!(out, "\x1b]1;{}\x07", self.tab);
        }
    }
}

impl Machine {
    /// Ends the name of the tab as well: a program that knows of no such name would otherwise
    /// run under the one that the shell gave.
    pub(super) fn set_title(&mut self, title: &str) {
        self.name_tab("");
        // Prompts send the same one each time.
        if title == self.titles.window {
            return;
        }
        let title = plain(title);
        if title != self.titles.window {
            self.titles.window.clone_from(&title);
            self.events.push(Event::Title(title));
        }
    }

    pub(super) fn name_tab(&mut self, name: &str) {
        if name == self.titles.tab {
            return;
        }
        let name = plain(name);
        if name != self.titles.tab {
            self.titles.tab.clone_from(&name);
            self.events.push(Event::TabTitle(name));
        }
    }

    /// Puts titles on their stacks or takes them back, or does either at one place of them.
    /// `which` is 0 for both, 1 for the tab's and 2 for the window's.
    pub(super) fn keep_title(&mut self, keeps: bool, which: u16, place: usize) {
        let Titles { window, tab, kept } = &mut self.titles;
        let window = (which != 1).then(|| turn(&mut kept.window, window, keeps, place)).flatten();
        let tab = (which != 2).then(|| turn(&mut kept.tab, tab, keeps, place)).flatten();
        if let Some(title) = window {
            // The name of the tab is no part of this.
            let name = self.titles.tab.clone();
            self.set_title(&title);
            self.name_tab(&name);
        }
        if let Some(name) = tab {
            self.name_tab(&name);
        }
    }
}

/// Keeps `now`, or gives what is to stand in its place.
fn turn(kept: &mut Vec<String>, now: &str, keeps: bool, place: usize) -> Option<String> {
    match place {
        0 if keeps => {
            // The programs that run now want theirs back, not those that began it.
            if kept.len() == TITLES {
                kept.remove(0);
            }
            kept.push(now.into());
        }
        0 => return kept.pop(),
        1..=PLACES if keeps => {
            if kept.len() < place {
                kept.resize(place, String::new());
            }
            kept[place - 1] = now.into();
        }
        1..=PLACES => return kept.get(place - 1).cloned(),
        _ => {}
    }
    None
}
