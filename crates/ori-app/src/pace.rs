//! What a program can have the app tell the desktop as often as it likes. The first time it
//! is told at once. After that only the newest is, a few times a second: each is a call to
//! another program, and thousands of them have hung whole desktops.

use std::time::{Duration, Instant};

/// Has a deadline that many share come no later than one of them needs it, if that one needs any.
pub fn sooner(deadline: &mut Option<Instant>, due: impl Into<Option<Instant>>) {
    *deadline = deadline.take().into_iter().chain(due.into()).min();
}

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

/// The time between two pictures on a screen that does not say how fast it is.
const USUAL: Duration = Duration::from_micros(16_667);

/// The pictures that a key may have at once: one for the cursor, which stops blinking, and one
/// for what the program answers.
const TYPED: u8 = 2;
/// Beside a program that never stops printing those two are gone before the answer is there. So
/// for as long as one picture is on the screen, the next may follow after this part of that time.
const HURRIED: u32 = 24;

/// When the next picture of a window may go out, where the desktop does not ask for each: one
/// that comes sooner than the screen can show it is work that nobody sees.
#[derive(Default)]
pub struct Pictures {
    free: Option<Instant>,
    /// So many more go out at once, as somebody waits for them.
    hurried: u8,
    /// Until when somebody waits, and from when the next may go out for them.
    typed: Option<Instant>,
    soon: Option<Instant>,
    /// How long the screen shows each, and when it was asked.
    screen: Option<(Duration, Instant)>,
}

impl Pictures {
    /// A key was pressed.
    pub fn typed(&mut self, now: Instant) {
        self.hurried = TYPED;
        self.typed = Some(now + self.screen.map_or(USUAL, |s| s.0));
    }

    /// Until when one that is wanted now has to wait, if at all.
    pub fn waits(&self, now: Instant) -> Option<Instant> {
        let free = self.free.filter(|free| now < *free && self.hurried == 0)?;
        if self.typed.is_some_and(|until| now < until) {
            return self.soon.map(|soon| soon.min(free)).filter(|soon| now < *soon);
        }
        Some(free)
    }

    /// One went out that was begun at this time. `rate` gives the screen's pictures in a thousand
    /// seconds, and is asked now and then only, as it may be a question to the system.
    pub fn shown(&mut self, now: Instant, rate: impl FnOnce() -> Option<u32>) {
        if self.free.is_some_and(|free| now < free) {
            self.hurried = self.hurried.saturating_sub(1);
        }
        let known = self.screen.filter(|(_, asked)| now.duration_since(*asked) < Duration::from_secs(1));
        let (each, _) = *self.screen.insert(known.unwrap_or_else(|| (period(rate()), now)));
        // The system wakes the app a little late each time. That is not added up, or the screen
        // would now and then show a picture twice.
        let late = self.free.filter(|free| now.checked_duration_since(*free).is_some_and(|late| late < each / 8));
        self.free = Some(late.unwrap_or(now) + each);
        self.soon = Some(now + each / HURRIED);
    }
}

/// Screens that nobody sees say 0, and what is slower than any real one is no answer.
fn period(rate: Option<u32>) -> Duration {
    rate.filter(|rate| *rate >= 20_000).map_or(USUAL, |rate| Duration::from_secs(1000) / rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many pictures a second has, each wanted as soon as the last one is out.
    fn flood(late: Duration, rate: Option<u32>) -> Vec<Instant> {
        let (mut pictures, start) = (Pictures::default(), Instant::now());
        let (mut now, mut out) = (start, Vec::new());
        while now < start + Duration::from_secs(1) {
            match pictures.waits(now) {
                Some(until) => now = until + late,
                None => {
                    pictures.shown(now, || rate);
                    out.push(now);
                    now += Duration::from_micros(300);
                }
            }
        }
        out
    }

    #[test]
    fn a_shared_deadline_is_the_first_of_all_and_whoever_needs_none_moves_nothing() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut deadline = None;
        sooner(&mut deadline, None);
        assert_eq!(deadline, None, "nothing wakes for nothing");
        for (due, first) in [(Some(after(20)), 20), (Some(after(30)), 20), (None, 20), (Some(after(10)), 10)] {
            sooner(&mut deadline, due);
            assert_eq!(deadline, Some(after(first)));
        }
    }

    #[test]
    fn a_flood_has_as_many_pictures_as_the_screen_shows_and_the_first_at_once() {
        for (late, rate, wanted) in [(0, Some(60_000), 60..=61), (900, Some(60_000), 59..=61), (0, Some(143_856), 143..=145), (0, None, 60..=61), (0, Some(0), 60..=61), (0, Some(1000), 60..=61)] {
            let out = flood(Duration::from_micros(late), rate);
            assert!(wanted.contains(&out.len()), "{} with {rate:?}, {late} late", out.len());
            let apart = out.windows(2).map(|w| w[1] - w[0]).min().unwrap();
            assert!(apart >= period(rate) - Duration::from_micros(late), "{apart:?}");
        }
    }

    #[test]
    fn a_picture_after_a_pause_waits_for_nothing() {
        let (mut pictures, start) = (Pictures::default(), Instant::now());
        for n in 0..100 {
            let now = start + Duration::from_millis(17) * n;
            assert_eq!(pictures.waits(now), None);
            pictures.shown(now, || Some(60_000));
        }
    }

    #[test]
    fn what_a_key_brings_is_seen_at_once_and_a_held_key_opens_no_flood() {
        let (mut pictures, start) = (Pictures::default(), Instant::now());
        let after = |ms| start + Duration::from_millis(ms);
        pictures.shown(start, || None);
        assert!(pictures.waits(after(1)).is_some());
        pictures.typed(after(2));
        pictures.typed(after(2));
        for ms in [2, 3] {
            assert_eq!(pictures.waits(after(ms)), None, "the cursor, and then the letter");
            pictures.shown(after(ms), || None);
        }
        assert_eq!(pictures.waits(after(3)), Some(after(3) + USUAL / HURRIED), "beside a flood the answer waits a little");
        assert_eq!(pictures.waits(after(19)), Some(after(3) + USUAL), "what comes later is no answer to the key");
    }

    #[test]
    fn a_key_beside_a_flood_costs_a_bounded_number_of_pictures() {
        let (mut pictures, start) = (Pictures::default(), Instant::now());
        pictures.shown(start, || None);
        pictures.typed(start);
        let (mut now, mut count) = (start, 0);
        while now < start + USUAL {
            now = match pictures.waits(now) {
                Some(until) => until,
                None => {
                    pictures.shown(now, || None);
                    count += 1;
                    now + Duration::from_micros(300)
                }
            };
        }
        assert!((HURRIED..=HURRIED + 2).contains(&count), "{count}");
    }

    #[test]
    fn a_screen_is_asked_how_fast_it_is_once_a_second_at_the_most() {
        let (mut pictures, start, mut asked) = (Pictures::default(), Instant::now(), 0);
        for n in 0..300 {
            pictures.shown(start + Duration::from_millis(10) * n, || {
                asked += 1;
                Some(100_000)
            });
        }
        assert_eq!(asked, 3);
    }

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
