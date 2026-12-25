//! Motion of the text after the hand has done its part: a notch of the wheel that glides, and
//! fingers that let go while they move. Both are the same: a way that is left, of which each
//! moment takes the same share, so that it looks alike at every rate of pictures.
//!
//! It has no timer. Whoever draws asks for the part of the way since the last picture, and
//! nothing is drawn once there is none.

use std::time::{Duration, Instant};

/// How long a notch takes for most of its way. Longer, and text feels tied to rubber.
const NOTCH: Duration = Duration::from_millis(45);
/// The same for fingers that let go, as on phones and on macOS.
const COAST: Duration = Duration::from_millis(325);
/// Fingers that rested this long before they left were not moving.
const REST: Duration = Duration::from_millis(50);
/// The part of a movement that tells how fast it was at its end.
const LAST: Duration = Duration::from_millis(80);
/// Steps that are kept of that movement.
const MOST: usize = 64;
/// Slower than this, in lines a second, nobody meant to throw the text.
const SLOW: f64 = 4.0;
/// What is left below this part of a line is gone at once: it is less than a pixel.
const LEAST: f64 = 0.02;
/// Lines a second. No hand is faster, and a device that says so must not empty the view.
const FASTEST: f64 = 4000.0;

#[derive(Debug, Clone, Copy, PartialEq)]
struct Way {
    /// Lines that are left, down for positive numbers.
    left: f64,
    /// The time in which it becomes less by the factor e.
    pace: Duration,
    seen: Instant,
}

/// What one pane still moves by.
#[derive(Debug, Default)]
pub struct Gliding {
    way: Option<Way>,
    /// The last steps of the fingers, with when they came.
    steps: Vec<(Instant, f64)>,
}

impl Gliding {
    pub fn moves(&self) -> bool {
        self.way.is_some()
    }

    /// When it will have gone on by this part of a line, which is a pixel: a picture before
    /// that would show nothing new.
    pub fn due(&self, pixel: f64) -> Option<Instant> {
        let way = self.way?;
        let left = way.left.abs();
        // It ends once less than the least is left.
        let kept = (left - pixel).max(LEAST).min(left);
        Some(way.seen + way.pace.mul_f64((left / kept).ln()))
    }

    /// Ends it where it is: a key, a click, or fingers that touch again.
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// A notch of the wheel. Those that come while the last one glides add up, and one the
    /// other way ends what was left.
    pub fn notch(&mut self, lines: f64, now: Instant) {
        self.steps.clear();
        let left = self.way.filter(|w| w.pace == NOTCH && w.left * lines > 0.0).map_or(0.0, |w| w.left);
        let seen = self.way.filter(|_| left != 0.0).map_or(now, |w| w.seen);
        self.begin(left + lines, NOTCH, seen);
    }

    /// The text followed the fingers by this much.
    pub fn followed(&mut self, lines: f64, now: Instant) {
        self.way = None;
        self.steps.retain(|(at, _)| now.saturating_duration_since(*at) <= LAST);
        // A device that tells of itself without end must not fill the memory within that time.
        if self.steps.len() >= MOST {
            self.steps.remove(0);
        }
        self.steps.push((now, lines));
    }

    /// The fingers left. Text that moved goes on, slower and slower.
    pub fn released(&mut self, now: Instant) {
        let steps = std::mem::take(&mut self.steps);
        let Some((last, _)) = steps.last().filter(|(at, _)| now.saturating_duration_since(*at) < REST) else { return };
        // The first step was made before the time that is measured.
        let (first, _) = steps[0];
        let took = last.saturating_duration_since(first).as_secs_f64();
        if took <= 0.0 {
            return;
        }
        let speed = steps[1..].iter().map(|s| s.1).sum::<f64>() / took;
        if speed.abs() >= SLOW {
            self.begin(speed.clamp(-FASTEST, FASTEST) * COAST.as_secs_f64(), COAST, now);
        }
    }

    /// The lines to move by for a picture that is drawn now.
    pub fn step(&mut self, now: Instant) -> f64 {
        let Some(way) = &mut self.way else { return 0.0 };
        let past = now.saturating_duration_since(way.seen).as_secs_f64() / way.pace.as_secs_f64();
        let kept = way.left * (-past).exp();
        let lines = way.left - kept;
        (way.left, way.seen) = (kept, now);
        // It is asked for a picture at the very moment when the least is left, and time comes in
        // whole nanoseconds.
        if kept.abs() > LEAST * 1.01 {
            return lines;
        }
        self.way = None;
        lines + kept
    }

    fn begin(&mut self, left: f64, pace: Duration, seen: Instant) {
        self.way = (left.abs() >= LEAST && left.is_finite()).then_some(Way { left, pace, seen });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn after(start: Instant, ms: u64) -> Instant {
        start + Duration::from_millis(ms)
    }

    /// Draws every so many milliseconds until it rests. Gives how far it went and how long.
    fn run(gliding: &mut Gliding, start: Instant, every: u64) -> (f64, u64) {
        let (mut lines, mut ms) = (0.0, 0);
        while gliding.moves() {
            ms += every;
            lines += gliding.step(after(start, ms));
            assert!(ms < 10_000, "it never rests");
        }
        (lines, ms)
    }

    #[test]
    fn a_notch_goes_all_of_its_way_at_every_rate_of_pictures() {
        for every in [1, 7, 16, 33, 1000] {
            let (start, mut gliding) = (Instant::now(), Gliding::default());
            gliding.notch(3.0, start);
            let (lines, ms) = run(&mut gliding, start, every);
            assert!((lines - 3.0).abs() < 1e-9, "{lines} lines with a picture every {every} ms");
            assert!(ms <= 300.max(every), "{ms} ms with a picture every {every} ms");
        }
    }

    #[test]
    fn nothing_is_drawn_once_it_rests() {
        let (start, mut gliding) = (Instant::now(), Gliding::default());
        assert!(!gliding.moves());
        assert_eq!(gliding.step(start), 0.0);
        gliding.notch(1.0, start);
        run(&mut gliding, start, 16);
        assert_eq!(gliding.step(after(start, 20_000)), 0.0);
    }

    #[test]
    fn a_picture_is_wanted_when_the_next_pixel_is_due_and_not_before() {
        let (start, mut gliding) = (Instant::now(), Gliding::default());
        let pixel = 1.0 / 20.0;
        gliding.notch(3.0, start);
        let (mut lines, mut pictures, mut last) = (0.0, 0, start);
        while let Some(due) = gliding.due(pixel) {
            assert!(due > last, "it would be asked again and again");
            let step = gliding.step(due);
            assert!(step <= pixel + LEAST + 1e-6, "{step} lines at once");
            (lines, pictures, last) = (lines + step, pictures + 1, due);
        }
        assert!((lines - 3.0).abs() < 1e-9);
        assert!((58..=60).contains(&pictures), "{pictures} pictures for 60 pixels");
    }

    #[test]
    fn notches_add_up_and_one_the_other_way_turns_at_once() {
        let (start, mut gliding) = (Instant::now(), Gliding::default());
        gliding.notch(3.0, start);
        gliding.notch(3.0, start);
        assert!((run(&mut gliding, start, 16).0 - 6.0).abs() < 1e-9);
        gliding.notch(3.0, start);
        let first = gliding.step(after(start, 10));
        assert!(first > 0.0);
        gliding.notch(-3.0, after(start, 10));
        assert!(gliding.step(after(start, 11)) < 0.0);
    }

    #[test]
    fn a_notch_loses_no_time_that_no_picture_was_drawn_for() {
        let (start, mut gliding) = (Instant::now(), Gliding::default());
        gliding.notch(3.0, start);
        gliding.notch(3.0, after(start, 45));
        let lines = gliding.step(after(start, 45));
        assert!((lines - 6.0 * (1.0 - (-1.0_f64).exp())).abs() < 1e-9, "{lines}");
    }

    #[test]
    fn fingers_that_let_go_while_they_move_throw_the_text() {
        let (start, mut gliding) = (Instant::now(), Gliding::default());
        (0..10).for_each(|n| gliding.followed(1.0, after(start, n * 8)));
        assert!(!gliding.moves(), "it follows the fingers and no more");
        gliding.released(after(start, 76));
        let (lines, ms) = run(&mut gliding, after(start, 76), 7);
        assert!((lines - 125.0 * 0.325).abs() < 0.5, "{lines} lines");
        assert!(ms < 3000, "{ms} ms");
    }

    #[test]
    fn fingers_that_rested_or_crept_leave_it_where_it_is() {
        let start = Instant::now();
        let mut rested = Gliding::default();
        (0..10).for_each(|n| rested.followed(1.0, after(start, n * 8)));
        rested.released(after(start, 72 + 50));
        assert!(!rested.moves());
        let mut crept = Gliding::default();
        (0..10).for_each(|n| crept.followed(0.02, after(start, n * 8)));
        crept.released(after(start, 73));
        assert!(!crept.moves());
        let mut once = Gliding::default();
        once.followed(5.0, start);
        once.released(start);
        assert!(!once.moves(), "one step tells no speed");
    }

    #[test]
    fn a_touch_a_key_or_a_click_ends_it() {
        let (start, mut gliding) = (Instant::now(), Gliding::default());
        gliding.notch(30.0, start);
        gliding.followed(0.5, after(start, 5));
        assert!(!gliding.moves(), "the fingers have it again");
        gliding.notch(30.0, start);
        gliding.stop();
        assert_eq!((gliding.moves(), gliding.step(after(start, 16))), (false, 0.0));
    }

    #[test]
    fn nonsense_from_a_device_neither_fills_the_memory_nor_runs_for_ever() {
        let (start, mut gliding) = (Instant::now(), Gliding::default());
        (0..100_000).for_each(|_| gliding.followed(1e300, start));
        assert!(gliding.steps.len() <= MOST);
        gliding.followed(f64::MAX, after(start, 1));
        gliding.released(after(start, 1));
        run(&mut gliding, after(start, 1), 16);
        for odd in [f64::NAN, f64::INFINITY, 0.0] {
            gliding.notch(odd, start);
            assert!(!gliding.moves());
        }
    }
}
