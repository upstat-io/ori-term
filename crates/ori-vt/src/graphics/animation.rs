//! Pictures that move: which frame is on show at a time, and when the next is due.
//!
//! Nothing here looks at a clock. Whoever shows the pictures says what time it is, and
//! only of those that are seen, so that one out of sight neither moves nor wakes anybody.

use super::{Fault, Graphics, Image, serial};
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

/// How long a frame shows if its program does not say, in milliseconds.
pub(super) const USUAL: u32 = 40;
/// After a longer pause a film goes on from where it was, and does not make up for it.
const STALL: Duration = Duration::from_millis(250);
/// Nobody is woken sooner than after this, which is faster than most screens.
const LEAST: Duration = Duration::from_millis(4);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Pace {
    #[default]
    Still,
    /// Waits at the last frame for more of them.
    Awaiting,
    Looping,
}

/// What a program changes about a film. Zero, or none, leaves it as it is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Direction {
    pub pace: Option<Pace>,
    pub current: usize,
    /// A frame, and for how many milliseconds it shows. Less than zero is not at all.
    pub gap: (usize, i32),
    /// One more than how often it plays, where one is for ever.
    pub loops: u32,
}

#[derive(Debug, Default)]
pub(super) struct Motion {
    pub(super) pace: Pace,
    /// How often it plays, or zero for ever, and how often it has.
    loops: u32,
    done: u32,
    /// Since when the current frame shows, once it was seen.
    since: Option<Instant>,
}

impl Image {
    fn moves(&self) -> bool {
        let motion = &self.motion;
        motion.pace != Pace::Still && (self.frames.len() > 1 || self.film.is_some()) && (motion.loops == 0 || motion.done < motion.loops) && (self.film.is_some() || self.frames.iter().any(|f| f.gap > 0))
    }

    fn shows_until(&self, since: Instant) -> Instant {
        let gap = self.film.as_ref().map_or(self.frames[self.current].gap, |f| f.gap());
        since + Duration::from_millis(gap as u64)
    }

    /// Goes to the next frame that shows for any time. Says no if it has come to its end.
    fn step(&mut self) -> bool {
        let (mut at, count) = self.film.as_ref().map_or((self.current, self.frames.len()), |f| (f.now(), f.count()));
        loop {
            let next = (at + 1) % count;
            if next == 0 {
                if self.motion.pace == Pace::Awaiting {
                    return false;
                }
                self.motion.done = self.motion.done.saturating_add(1);
                if self.motion.loops > 0 && self.motion.done >= self.motion.loops {
                    return false;
                }
            }
            if let Some(film) = &mut self.film {
                let frame = &mut self.frames[0];
                frame.serial = serial();
                film.next(&mut frame.pixels, self.width);
                return true;
            }
            (at, self.current) = (next, next);
            if self.frames[next].gap > 0 {
                return true;
            }
        }
    }

    /// Brings it to the frame of this time. Returns when the next is due, if one is.
    fn play(&mut self, now: Instant) -> Option<Instant> {
        let mut since = *self.motion.since.get_or_insert(now);
        while self.moves() {
            let due = self.shows_until(since);
            if due > now {
                break;
            }
            if !self.step() {
                // More frames may come, which then follow at once.
                self.motion.since = Some(since);
                return None;
            }
            since = if now - due > STALL { now } else { due };
        }
        self.motion.since = Some(since);
        self.moves().then(|| self.shows_until(since))
    }
}

impl Graphics {
    /// Changes how a film plays. Frames that there are not are passed over.
    pub fn direct(&mut self, id: u32, direction: Direction) -> Result<(), Fault> {
        let image = self.images.get_mut(&id).ok_or(Fault::Missing)?;
        let (frame, gap) = direction.gap;
        if gap != 0
            && let Some(frame) = frame.checked_sub(1).and_then(|f| image.frames.get_mut(f))
        {
            frame.gap = gap.max(0) as u32;
        }
        if let Some(index) = direction.current.checked_sub(1).filter(|i| *i < image.frames.len() && *i != image.current) {
            (image.current, image.motion.since) = (index, None);
            self.revision += 1;
        }
        if let Some(pace) = direction.pace {
            if image.motion.pace == Pace::Still {
                image.motion.since = None;
            }
            (image.motion.pace, image.motion.done) = (pace, 0);
            self.moving |= pace != Pace::Still;
        }
        if direction.loops > 0 {
            image.motion.loops = direction.loops - 1;
        }
        Ok(())
    }

    /// Whether any picture may move, seen or not.
    pub fn is_moving(&self) -> bool {
        self.moving
    }

    /// Brings the films among the pictures with these ids to the frame of this time, and
    /// returns when the next one is due.
    pub fn play(&mut self, seen: &BTreeSet<u32>, now: Instant) -> Option<Instant> {
        self.moving = self.images.values().any(Image::moves);
        let mut first: Option<Instant> = None;
        for (_, image) in self.images.iter_mut().filter(|(id, image)| image.moves() && seen.contains(id)) {
            let before = image.frame().serial;
            let due = image.play(now).map(|due| due.max(now + LEAST));
            first = first.into_iter().chain(due).min();
            self.revision += (image.frame().serial != before) as u64;
        }
        first
    }

    /// Takes one frame away. Zero is the first, as is any before it. Says whether there was
    /// no other, so that the picture itself would have to go.
    pub(crate) fn delete_frame(&mut self, id: u32, frame: usize) -> bool {
        let Some(image) = self.images.get_mut(&id) else { return false };
        if image.frames.len() == 1 {
            return true;
        }
        let index = frame.clamp(1, image.frames.len()) - 1;
        let gone = image.frames.remove(index);
        if index < image.current || image.current == image.frames.len() {
            image.current -= 1;
        }
        self.held -= gone.pixels.len();
        self.gone.push(gone.pixels);
        self.revision += 1;
        false
    }
}
