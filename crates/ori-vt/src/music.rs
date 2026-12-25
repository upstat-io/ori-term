//! Tunes that programs send: the `PLAY` language of BASIC, as bulletin boards use it, and the
//! single notes of a VT520. What they mean is worked out here; whether anything is heard is for
//! others to say.

/// One tone or pause of a tune.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Note {
    /// Semitones above C0, which is 16.35 Hz. None for a pause.
    pub key: Option<u8>,
    /// How long it is heard, in milliseconds.
    pub sounds: f32,
    /// And how long nothing is, before the next.
    pub rests: f32,
    /// From 0, which is silent, to 7.
    pub volume: u8,
}

impl Note {
    pub fn hertz(&self) -> Option<f32> {
        self.key.map(|k| 440.0 * ((k as f32 - A440) / 12.0).exp2())
    }
}

/// The key of the tone that others are tuned by.
const A440: f32 = 57.0;
/// A tune comes in a string that a program may never end.
pub const LONGEST: usize = 4096;
/// Tunes have no volume of their own.
const PLAIN: u8 = 5;
/// The C of octave 0 there.
const LOWEST: u8 = 24;

/// Reads a tune. None if anything in it is no music, or it is too long.
pub fn tune(text: &[u8]) -> Option<Vec<Note>> {
    if text.len() > LONGEST {
        return None;
    }
    let mut left = Reader(text);
    let (mut notes, mut length, mut octave, mut tempo, mut share) = (Vec::new(), 4, 4, 120, 7.0 / 8.0);
    while let Some(letter) = left.next() {
        let key = match letter {
            b'C' => Some(0),
            b'D' => Some(2),
            b'E' => Some(4),
            b'F' => Some(5),
            b'G' => Some(7),
            b'A' => Some(9),
            b'B' => Some(11),
            b'N' => {
                let key = Some(LOWEST + left.number()?.min(71) as u8);
                notes.push(note(key, whole(tempo) / length as f32, share));
                continue;
            }
            b'P' => None,
            b'L' => {
                length = left.number()?.clamp(1, 64);
                continue;
            }
            b'O' => {
                octave = left.number()?.min(6);
                continue;
            }
            b'T' => {
                tempo = left.number()?.clamp(32, 255);
                continue;
            }
            b'<' => {
                octave = octave.saturating_sub(1);
                continue;
            }
            b'>' => {
                octave = (octave + 1).min(6);
                continue;
            }
            b'M' => {
                match left.next()? {
                    // Whether output waits for the music. It never does: a tune could hold it for minutes.
                    b'F' | b'B' => {}
                    b'N' => share = 7.0 / 8.0,
                    b'L' => share = 1.0,
                    b'S' => share = 3.0 / 4.0,
                    _ => return None,
                }
                continue;
            }
            _ => return None,
        };
        let (mut step, mut own, mut longer) = (0i16, length, 1.0);
        loop {
            match left.peek() {
                Some(b'+' | b'#') => step += 1,
                Some(b'-') => step -= 1,
                Some(b'.') => longer = f32::min(longer * 1.5, 8.0),
                Some(b'0'..=b'9') => {
                    own = left.number()?.clamp(1, 64);
                    continue;
                }
                _ => break,
            }
            left.next();
        }
        let key = key.map(|k: i16| (LOWEST as i16 + octave as i16 * 12 + k + step.clamp(-12, 12)) as u8);
        notes.push(note(key, whole(tempo) / own as f32 * longer, share));
    }
    Some(notes)
}

/// The key of a tone, or none if nobody hears that.
pub fn nearest(hertz: u16) -> Option<u8> {
    (20..20_000).contains(&hertz).then(|| ((hertz as f32 / 440.0).log2() * 12.0 + A440).round() as u8)
}

/// Whether a tune can have it.
pub fn is_of_tunes(byte: u8) -> bool {
    matches!(byte.to_ascii_uppercase(), b'A'..=b'G' | b'L'..=b'P' | b'S' | b'T' | b'0'..=b'9' | b'+' | b'#' | b'-' | b'.' | b'<' | b'>' | b' ')
}

/// How long a whole note takes, in milliseconds.
fn whole(tempo: u32) -> f32 {
    240_000.0 / tempo as f32
}

fn note(key: Option<u8>, takes: f32, share: f32) -> Note {
    let sounds = if key.is_some() { takes * share } else { 0.0 };
    Note { key, sounds, rests: takes - sounds, volume: PLAIN }
}

/// The notes of `CSI volume ; duration ; note … , ~`. 1 to 25 are C5 to C7, and mintty has C0 to C8
/// from 41 on.
pub fn notes(volume: u16, duration: u16, keys: impl Iterator<Item = u16>) -> Vec<Note> {
    let takes = duration.min(255) as f32 * 1000.0 / 32.0;
    let key = |k| match k {
        1..=25 => Some(59 + k as u8),
        41..=137 => Some(k as u8 - 41),
        _ => None,
    };
    keys.take(16).map(|k| Note { volume: volume.min(7) as u8, ..note(key(k), takes, 1.0) }).collect()
}

/// Letters of either case, without the blanks.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn peek(&mut self) -> Option<u8> {
        while let [b' ', rest @ ..] = self.0 {
            self.0 = rest;
        }
        self.0.first().map(u8::to_ascii_uppercase)
    }

    fn next(&mut self) -> Option<u8> {
        let next = self.peek()?;
        self.0 = &self.0[1..];
        Some(next)
    }

    fn number(&mut self) -> Option<u32> {
        let mut number = None;
        while let Some(digit @ b'0'..=b'9') = self.peek() {
            number = Some((number.unwrap_or(0) * 10 + (digit - b'0') as u32).min(9999));
            self.next();
        }
        number
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str) -> Vec<Option<u8>> {
        tune(text.as_bytes()).unwrap().iter().map(|n| n.key).collect()
    }

    fn takes(text: &str) -> Vec<f32> {
        tune(text.as_bytes()).unwrap().iter().map(|n| n.sounds + n.rests).collect()
    }

    #[test]
    fn a_tune_of_basic_is_read() {
        assert_eq!(keys("O2 a"), [Some(57)]);
        assert_eq!(tune(b"O2A").unwrap()[0].hertz(), Some(440.0));
        assert_eq!(keys("c d-e+ >c< b p n0 n71"), [72, 73, 77, 84, 83].map(Some).into_iter().chain([None, Some(24), Some(95)]).collect::<Vec<_>>());
        assert_eq!(takes("c c8 c8. l2 c p1 t60 c"), [500.0, 250.0, 375.0, 1000.0, 2000.0, 2000.0]);
        let sounds = |text: &str| tune(text.as_bytes()).unwrap()[0].sounds;
        assert_eq!((sounds("c"), sounds("mlc"), sounds("mb ms c"), sounds("p")), (437.5, 500.0, 375.0, 0.0));
    }

    #[test]
    fn a_tone_is_the_nearest_key() {
        assert_eq!([440, 750, 16, 0, 60_000].map(nearest), [Some(57), Some(66), None, None, None]);
    }

    #[test]
    fn what_is_no_music_is_none_at_all() {
        for bad in ["cx", "m", "mq", "n", "l", "o", "t", "c;d", "\u{1b}", "é"] {
            assert_eq!(tune(bad.as_bytes()), None, "{bad:?}");
        }
        assert_eq!(tune(b""), Some(Vec::new()));
    }

    #[test]
    fn numbers_and_length_have_bounds() {
        assert_eq!(keys("o99 b++++++++++++++++++++ o0 c-----------------------------"), [Some(119), Some(12)]);
        assert_eq!(keys("n99999999999999999999999"), [Some(95)]);
        assert_eq!(keys(">>>>>>>>>>>>c<<<<<<<<<<<<<c"), [Some(96), Some(24)]);
        assert_eq!(takes("t1 l1 c.........................")[0], 60_000.0);
        assert!(takes("t9999 l9999 c")[0] > 0.0);
        assert_eq!(tune(&[b'c'; LONGEST]).unwrap().len(), LONGEST);
        assert_eq!(tune(&[b'c'; LONGEST + 1]), None);
    }

    #[test]
    fn single_notes_are_those_of_a_vt520_and_of_mintty() {
        let all = notes(7, 32, [1, 25, 41, 137, 0, 30, 999].into_iter());
        assert_eq!(all.iter().map(|n| n.key).collect::<Vec<_>>(), [Some(60), Some(84), Some(0), Some(96), None, None, None]);
        assert!(all.iter().all(|n| n.sounds + n.rests == 1000.0 && n.volume == 7));
        assert_eq!(notes(99, u16::MAX, std::iter::repeat(1)).len(), 16);
    }
}
