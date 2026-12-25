//! What a program can have the app tell the desktop as often as it likes. The first time it
//! is told at once. After that only the newest is, a few times a second: each is a call to
//! another program, and thousands of them have hung whole desktops.

use std::time::{Duration, Instant};

/// Short enough that nobody sees a title lag.
pub const PACE: Duration = Duration::from_millis(50);

/// The title of a window as the desktop knows it.
#[derive(Default)]
pub struct Title {
    told: String,
    waiting: Option<String>,
    /// When the next may be told.
    free: Option<Instant>,
}

impl Title {
    /// Returns what the desktop is to be told now.
    pub fn give(&mut self, title: &str, now: Instant) -> Option<&str> {
        self.waiting = None;
        if title == self.told {
            return None;
        }
        if self.free.is_some_and(|free| now < free) {
            self.waiting = Some(title.into());
            return None;
        }
        self.told = title.into();
        self.free = Some(now + PACE);
        Some(&self.told)
    }

    /// When the one that waits is to be told.
    pub fn due(&self) -> Option<Instant> {
        self.waiting.as_ref().and(self.free)
    }

    pub fn give_waiting(&mut self, now: Instant) -> Option<&str> {
        self.waiting.take().and_then(|title| self.give(&title, now))
    }
}

/// What is dropped if it comes too soon after the last one, because nobody misses it.
#[derive(Default)]
pub struct Rarely(Option<Instant>);

impl Rarely {
    pub fn may(&mut self, apart: Duration, now: Instant) -> bool {
        let may = self.0.is_none_or(|last| now.duration_since(last) >= apart);
        if may {
            self.0 = Some(now);
        }
        may
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_titles_is_told_now_and_then_and_the_last_one_always() {
        let (mut title, start) = (Title::default(), Instant::now());
        let mut told = Vec::new();
        for n in 0..1000 {
            let now = start + Duration::from_millis(n);
            if title.due().is_some_and(|due| due <= now) {
                told.extend(title.give_waiting(now).map(String::from));
            }
            told.extend(title.give(&format!("{n}"), now).map(String::from));
        }
        assert_eq!(told[0], "0");
        assert!(told.len() <= 21, "{told:?}");
        let due = title.due().unwrap();
        assert_eq!(title.give_waiting(due), Some("999"));
        assert_eq!(title.due(), None, "nothing is left to do");
        assert_eq!(title.give("999", due + PACE), None);
    }

    #[test]
    fn the_first_of_a_flood_counts_and_then_one_now_and_then() {
        let (mut rarely, start) = (Rarely::default(), Instant::now());
        let counted: Vec<_> = (0..1000).filter(|n| rarely.may(Duration::from_millis(400), start + Duration::from_millis(*n))).collect();
        assert_eq!(counted, [0, 400, 800]);
    }

    #[test]
    fn one_that_is_taken_back_before_its_time_is_not_told() {
        let (mut title, now) = (Title::default(), Instant::now());
        assert_eq!(title.give("a", now), Some("a"));
        assert_eq!(title.give("b", now), None);
        assert_eq!(title.give("a", now), None);
        assert_eq!(title.due(), None);
    }
}
