//! What is heard, and when: one sound at a time. Who plays it is the system's.

use crate::app::App;
use crate::settings::Bell;
use crate::system;
use anyhow::Result;
use ori_mux::WindowId;
use ori_vt::music::Note;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Enough for tones up to C8, and little to hand over.
pub const RATE: u32 = 22_050;
/// Of one tune, however long it is: programs that never end one must not fill the memory.
const LONGEST: usize = 60 * RATE as usize;
/// A tone that starts or stops at once clicks.
const EDGE: usize = RATE as usize / 200;

/// A program that sends its tune note by note gets it whole, but none can fill the memory.
const WAITING: usize = 4096;

/// Nothing says how long the desktop's own bell is, and each is a call to another program.
const RINGS: Duration = Duration::from_millis(200);

#[derive(Debug, PartialEq)]
pub enum Sound {
    File(PathBuf),
    /// One channel, of [`RATE`].
    Samples(Vec<i16>),
}

/// Nothing runs and no device is open while it is silent.
#[derive(Clone, Default)]
pub struct Speaker {
    /// While something is heard, the notes that come after it.
    waiting: Arc<Mutex<Option<Vec<Note>>>>,
}

impl Speaker {
    /// A bell that rings while something is heard is not heard again. A flood of them has
    /// brought other terminals to a stop, with a program for each.
    pub fn ring(&self, file: PathBuf, play: impl Fn(&Sound) -> Result<()> + Send + 'static, failed: impl FnOnce(anyhow::Error) + Send + 'static) {
        self.begin(Some(Sound::File(file)), Vec::new(), play, failed);
    }

    /// Notes come one after the other, as they were sent.
    pub fn sing(&self, notes: Vec<Note>, play: impl Fn(&Sound) -> Result<()> + Send + 'static, failed: impl FnOnce(anyhow::Error) + Send + 'static) {
        self.begin(None, notes, play, failed);
    }

    fn begin(&self, sound: Option<Sound>, notes: Vec<Note>, play: impl Fn(&Sound) -> Result<()> + Send + 'static, failed: impl FnOnce(anyhow::Error) + Send + 'static) {
        if sound.is_none() && notes.is_empty() {
            return;
        }
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(waiting) = &mut *waiting {
            let room = WAITING.saturating_sub(waiting.len());
            waiting.extend(notes.into_iter().take(room));
            return;
        }
        *waiting = Some(notes);
        let line = self.waiting.clone();
        let run = move || {
            let (mut next, mut result) = (sound, Ok(()));
            while result.is_ok() {
                let Some(sound) = next.take().or_else(|| more(&line)) else { return };
                result = play(&sound);
            }
            *line.lock().unwrap_or_else(PoisonError::into_inner) = None;
            result.unwrap_or_else(failed);
        };
        if std::thread::Builder::new().name("sound".into()).stack_size(1 << 17).spawn(run).is_err() {
            *waiting = None;
        }
    }
}

impl App {
    /// Rings as the person wants it, in the tone that the program gave its bell, if any.
    pub fn ring(&mut self, window: WindowId, tone: Option<Note>) {
        if self.settings.now.bell == Bell::None {
            return;
        }
        if let Some(tone) = tone {
            return self.sing(if tone.volume == 0 || tone.sounds == 0.0 { Vec::new() } else { vec![tone] });
        }
        let own = self.settings.now.bell_file.clone().filter(|_| self.settings.now.bell == Bell::File);
        let file = own.or_else(|| {
            let window = self.windows.iter().find(|w| w.id == window).or(self.windows.first())?;
            if self.rang.may(RINGS, Instant::now()) { system::ring(&window.handle) } else { None }
        });
        if let Some(file) = file {
            let failing = self.failing();
            self.speaker.ring(file, system::play, move |e| failing(format!("Could not play bell sound: {e:#}")));
        }
    }

    pub fn sing(&mut self, notes: Vec<Note>) {
        if self.settings.now.bell != Bell::None {
            let failing = self.failing();
            self.speaker.sing(notes, system::play, move |e| failing(format!("Could not play melody from a program: {e:#}")));
        }
    }
}

/// What came meanwhile. If nothing did it is silent from here on.
fn more(line: &Mutex<Option<Vec<Note>>>) -> Option<Sound> {
    let mut waiting = line.lock().unwrap_or_else(PoisonError::into_inner);
    let notes = waiting.take().filter(|n| !n.is_empty())?;
    *waiting = Some(Vec::new());
    Some(Sound::Samples(samples(&notes)))
}

/// As a file, for systems that play nothing else.
#[cfg(any(test, not(target_os = "linux")))]
pub fn wave(samples: &[i16]) -> Vec<u8> {
    let long = 2 * samples.len() as u32;
    let mut out = [b"RIFF", &(36 + long).to_le_bytes()[..], b"WAVEfmt ", &16u32.to_le_bytes(), &1u16.to_le_bytes(), &1u16.to_le_bytes()].concat();
    out.extend([RATE.to_le_bytes(), (2 * RATE).to_le_bytes()].concat());
    out.extend([2u16.to_le_bytes(), 16u16.to_le_bytes()].concat());
    out.extend([&b"data"[..], &long.to_le_bytes()].concat());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    out
}

/// One channel of 16 bits.
fn samples(notes: &[Note]) -> Vec<i16> {
    let long = |milliseconds: f32| (milliseconds * RATE as f32 / 1000.0) as usize;
    let mut out = Vec::new();
    for note in notes {
        let room = LONGEST - out.len();
        let (sounds, rests) = (long(note.sounds).min(room), long(note.rests));
        let turn = note.hertz().unwrap_or(0.0) * std::f32::consts::TAU / RATE as f32;
        let loud = note.volume.min(7) as f32 / 7.0 * i16::MAX as f32 / 4.0;
        out.extend((0..sounds).map(|n| {
            let edge = (n.min(sounds - 1 - n) as f32 / EDGE as f32).min(1.0);
            ((n as f32 * turn).sin() * loud * edge) as i16
        }));
        out.resize(out.len() + rests.min(room - sounds), 0);
        if out.len() == LONGEST {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_vt::music::{notes, tune};
    use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};

    /// Sounds that end when the test says so. Of each it is told how many samples it had.
    fn stage() -> (impl Fn(&Sound) -> Result<()> + Clone + Send + 'static, Ends) {
        let ((tell, told), (end, ends)) = (channel(), sync_channel::<Result<()>>(0));
        let ends = Arc::new(Mutex::new(ends));
        let play = move |sound: &Sound| {
            tell.send(match sound {
                Sound::File(_) => 0,
                Sound::Samples(samples) => samples.len(),
            })?;
            ends.lock().unwrap().recv()?
        };
        (play, Ends { told, end })
    }

    struct Ends {
        told: Receiver<usize>,
        end: SyncSender<Result<()>>,
    }

    fn unheard(error: anyhow::Error) {
        panic!("{error:#}");
    }

    #[test]
    fn a_flood_of_bells_is_heard_once_and_the_first_at_once() {
        let (speaker, (play, Ends { told, end })) = (Speaker::default(), stage());
        for _ in 0..10_000 {
            speaker.ring("bell".into(), play.clone(), unheard);
        }
        assert_eq!(told.recv().unwrap(), 0);
        end.send(Ok(())).unwrap();
        while speaker.waiting.lock().unwrap().is_some() {
            std::thread::yield_now();
        }
        assert!(told.try_recv().is_err(), "none of the others waited");
        speaker.ring("bell".into(), play, unheard);
        assert_eq!(told.recv().unwrap(), 0, "the next one is heard again");
        end.send(Ok(())).unwrap();
    }

    #[test]
    fn notes_that_come_one_by_one_are_one_tune() {
        let (speaker, (play, Ends { told, end })) = (Speaker::default(), stage());
        let note = || notes(7, 32, [1].into_iter());
        let one = samples(&note()).len();
        speaker.sing(note(), play.clone(), unheard);
        assert_eq!(told.recv().unwrap(), one);
        speaker.sing(note(), play.clone(), unheard);
        speaker.ring("bell".into(), play.clone(), unheard);
        speaker.sing(note(), play.clone(), unheard);
        end.send(Ok(())).unwrap();
        assert_eq!(told.recv().unwrap(), 2 * one, "and the bell does not come between");
        for _ in 0..2 * WAITING {
            speaker.sing(note(), play.clone(), unheard);
        }
        assert_eq!(speaker.waiting.lock().unwrap().as_ref().unwrap().len(), WAITING);
        speaker.waiting.lock().unwrap().as_mut().unwrap().clear();
        end.send(Ok(())).unwrap();
    }

    #[test]
    fn what_cannot_be_played_is_said_once() {
        let (speaker, (play, Ends { told, end })) = (Speaker::default(), stage());
        let (say, said) = channel();
        speaker.ring("gone".into(), play, move |e| say.send(e.to_string()).unwrap());
        told.recv().unwrap();
        end.send(Err(anyhow::anyhow!("no such file"))).unwrap();
        assert_eq!(said.recv().unwrap(), "no such file");
        assert!(speaker.waiting.lock().unwrap().is_none(), "and the next may try");
    }

    #[test]
    fn a_tone_has_its_pitch_and_length_and_no_click() {
        let all = samples(&tune(b"MLO2A1").unwrap());
        assert_eq!(all.len(), 2 * RATE as usize);
        let rises = all.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count();
        assert!((878..=880).contains(&rises), "{rises} in two seconds");
        let jump = all.windows(2).map(|w| (w[1] as i32 - w[0] as i32).abs()).max().unwrap();
        assert!(jump < 1000 && all[0] == 0 && all[all.len() - 1] == 0, "{jump}");
    }

    #[test]
    fn a_wave_is_as_long_as_it_says() {
        let wave = wave(&[1, -2]);
        let number = |at: usize| u32::from_le_bytes(wave[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!((wave.len(), number(4), number(24), number(40)), (48, 40, RATE as usize, 4));
        assert_eq!((&wave[36..40], &wave[44..]), (&b"data"[..], &[1, 0, 254, 255][..]));
    }

    #[test]
    fn silence_is_silent_and_a_tune_ends_at_a_minute() {
        assert!(samples(&notes(0, 32, [1].into_iter())).iter().all(|s| *s == 0));
        assert!(samples(&tune(b"P1").unwrap()).iter().all(|s| *s == 0));
        assert_eq!(samples(&tune(&b"T32C1".repeat(800)).unwrap()).len(), LONGEST);
        assert!(samples(&[]).is_empty());
    }
}
