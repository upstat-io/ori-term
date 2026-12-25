//! What the app does at a time instead of when something happens. While nothing here is
//! due, nothing wakes it.

use crate::app::App;
use std::time::Instant;

pub struct Timer {
    pub due: fn(&App) -> Option<Instant>,
    /// Must clear that time or move it on, or the app would never rest again.
    pub act: fn(&mut App),
}

impl App {
    pub fn next_due(&self) -> Option<Instant> {
        self.timers.iter().filter_map(|t| (t.due)(self)).min()
    }

    pub fn act_in_time(&mut self) {
        let now = Instant::now();
        for at in 0..self.timers.len() {
            let timer = self.timers[at];
            if (timer.due)(self).is_some_and(|due| due <= now) {
                (timer.act)(self);
            }
        }
    }

    pub fn title_in_time(&mut self) {
        let now = Instant::now();
        for window in self.windows.iter_mut().filter(|w| w.title.due().is_some_and(|d| d <= now)) {
            if let Some(title) = window.title.give_waiting(now) {
                window.handle.set_title(title);
            }
        }
    }

    pub fn redraw_in_time(&mut self) {
        let now = Instant::now();
        for window in self.windows.iter_mut().filter(|w| w.deadline.is_some_and(|d| d <= now)) {
            window.deadline = None;
            window.handle.request_redraw();
        }
    }
}
