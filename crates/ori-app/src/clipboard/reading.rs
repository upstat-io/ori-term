//! Which programs may have the clipboard. Whatever is printed can ask for it, so without the
//! leave of the person nobody gets it. A question never opens by itself: a key that was meant
//! for the program would answer it.

use crate::choice::words;
use ori_vt::terminal::clip::Asker;
use ori_vt::unseen::is_unseen;
use std::collections::VecDeque;
use std::hash::{BuildHasher, RandomState};
use std::time::{Duration, Instant};

words! {
    /// What the person said of all programs.
    pub enum Leave {
        Ask = "ask",
        Always = "always",
        Never = "never",
    }
}

words! {
    /// What the person says of one that asks.
    pub enum Answer {
        Once = "once",
        /// Until its pane closes.
        Always = "always",
        Refused = "refuse",
        Never = "never",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deed {
    Read,
    Write,
}

/// Requests of one pane that wait for an answer. A program that asks on and on is refused.
const MOST_WAITING: usize = 8;
/// Programs of one pane that an answer is remembered for.
const MOST_KNOWN: usize = 32;
/// How long after a paste its word is good.
const FRESH: Duration = Duration::from_secs(30);

/// What a word says that is good for one read.
#[derive(Debug)]
struct Paste {
    word: String,
    primary: bool,
    until: Instant,
}

/// What one of them was told: `None` stands for all that give no word.
#[derive(Debug, PartialEq)]
struct Known {
    word: Option<String>,
    deed: Deed,
    may: bool,
}

#[derive(Debug)]
struct Waiting<T> {
    /// An answer names it, since another may have come first meanwhile.
    number: u64,
    deed: Deed,
    asker: Asker,
    what: T,
}

/// What the programs of a pane asked for, `T` being what is done then.
#[derive(Debug)]
pub struct Asked<T> {
    waiting: VecDeque<Waiting<T>>,
    /// What the next one is called.
    next: u64,
    known: VecDeque<Known>,
    paste: Option<Paste>,
}

impl<T> Default for Asked<T> {
    fn default() -> Self {
        Self { waiting: VecDeque::new(), next: 0, known: VecDeque::new(), paste: None }
    }
}

/// What becomes of a request.
#[derive(Debug, PartialEq)]
pub enum Ruling<T> {
    Allowed(T),
    Refused(T),
    /// Too many wait already.
    Busy(T),
    Waits,
}

fn word(asker: &Asker) -> Option<&str> {
    asker.known_by.as_ref().map(|(word, _)| word.as_str())
}

impl<T> Asked<T> {
    /// A word for a paste that the program is told of, good for one read of what was pasted.
    pub fn pastes(&mut self, primary: bool, now: Instant) -> String {
        let part = |n: u8| RandomState::new().hash_one(n);
        let word = format!("{:016x}{:016x}", part(0), part(1));
        self.paste = Some(Paste { word: word.clone(), primary, until: now + FRESH });
        word
    }

    pub fn rule(&mut self, leave: Leave, deed: Deed, asker: Asker, what: T, now: Instant) -> Ruling<T> {
        // The person has pasted already, whatever was said of programs that ask.
        let pasted = |p: &mut Paste| deed == Deed::Read && word(&asker) == Some(&p.word) && p.primary == asker.primary;
        if let Some(paste) = self.paste.take_if(pasted) && now <= paste.until {
            return Ruling::Allowed(what);
        }
        match leave {
            Leave::Always => return Ruling::Allowed(what),
            Leave::Never => return Ruling::Refused(what),
            Leave::Ask => {}
        }
        if let Some(known) = self.known.iter().find(|k| k.deed == deed && k.word.as_deref() == word(&asker)) {
            return if known.may { Ruling::Allowed(what) } else { Ruling::Refused(what) };
        }
        // A write takes the place of one from before that was not decided yet.
        if deed == Deed::Write {
            self.waiting.retain(|w| w.deed != Deed::Write);
        }
        if self.waiting.len() == MOST_WAITING {
            return Ruling::Busy(what);
        }
        self.waiting.push_back(Waiting { number: self.next, deed, asker, what });
        self.next += 1;
        Ruling::Waits
    }

    /// Who waits longest, and for what.
    pub fn first(&self) -> Option<(u64, Deed, &Asker)> {
        self.waiting.front().map(|w| (w.number, w.deed, &w.asker))
    }

    /// Takes the answer for the one that waits longest, and for all that it holds for as well.
    /// Returns what is allowed or not: nothing if the answer was meant for another.
    pub fn answer(&mut self, answer: Answer, number: Option<u64>) -> Vec<(bool, T)> {
        if number.is_some_and(|n| self.first().is_none_or(|(first, ..)| first != n)) {
            return Vec::new();
        }
        let Some(Waiting { deed, asker, what, .. }) = self.waiting.pop_front() else { return Vec::new() };
        let may = matches!(answer, Answer::Once | Answer::Always);
        let mut done = vec![(may, what)];
        if matches!(answer, Answer::Always | Answer::Never) {
            let word = word(&asker).map(String::from);
            let same = |w: &Waiting<T>| w.deed == deed && w.asker.known_by.as_ref().map(|k| &k.0) == word.as_ref();
            for waiting in std::mem::take(&mut self.waiting) {
                if same(&waiting) { done.push((may, waiting.what)) } else { self.waiting.push_back(waiting) }
            }
            self.known.push_back(Known { word, deed, may });
            if self.known.len() > MOST_KNOWN {
                self.known.pop_front();
            }
        }
        done
    }
}

/// The question, for one that calls itself so or is known to run there.
pub fn question(deed: Deed, asker: &Asker, running: Option<&str>) -> String {
    let named = asker.known_by.as_ref().map(|k| k.1.trim()).or(running).unwrap_or_default();
    let seen: String = named.chars().filter(|c| !is_unseen(*c)).take(40).collect();
    let who = if seen.trim().is_empty() { "an unknown program" } else { &seen };
    match (deed == Deed::Read, asker.primary) {
        (true, false) => format!("Allow {who} to read the clipboard?"),
        (true, true) => format!("Allow {who} to read the selection from any program?"),
        (false, false) => format!("Allow {who} to replace what is on the clipboard?"),
        (false, true) => format!("Allow {who} to replace the middle-click selection?"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known(word: &str) -> Asker {
        Asker { known_by: Some((word.into(), "Vim".into())), ..Asker::default() }
    }

    fn asks(asked: &mut Asked<u8>, asker: Asker, what: u8) -> Ruling<u8> {
        asked.rule(Leave::Ask, Deed::Read, asker, what, Instant::now())
    }

    #[test]
    fn nobody_reads_before_the_person_said_so() {
        let mut asked = Asked::default();
        assert_eq!(asks(&mut asked, Asker::default(), 1), Ruling::Waits);
        assert_eq!(asks(&mut asked, Asker::default(), 2), Ruling::Waits);
        assert_eq!(asked.answer(Answer::Once, None), [(true, 1)]);
        assert_eq!(asked.answer(Answer::Refused, None), [(false, 2)]);
        assert_eq!(asks(&mut asked, Asker::default(), 3), Ruling::Waits, "once is once");
        assert_eq!(asked.answer(Answer::Once, None).len() + asked.answer(Answer::Once, None).len(), 1);
    }

    #[test]
    fn an_answer_that_lasts_is_for_that_program_and_that_deed() {
        let mut asked = Asked::default();
        assert_eq!(asks(&mut asked, known("a"), 1), Ruling::Waits);
        assert_eq!(asks(&mut asked, Asker::default(), 2), Ruling::Waits);
        assert_eq!(asks(&mut asked, known("a"), 3), Ruling::Waits);
        assert_eq!(asked.answer(Answer::Always, None), [(true, 1), (true, 3)]);
        assert_eq!(asked.answer(Answer::Never, None), [(false, 2)]);
        assert_eq!(asks(&mut asked, known("a"), 4), Ruling::Allowed(4));
        assert_eq!(asks(&mut asked, Asker::default(), 5), Ruling::Refused(5));
        assert_eq!(asks(&mut asked, known("b"), 6), Ruling::Waits);
        assert_eq!(asked.rule(Leave::Ask, Deed::Write, known("a"), 7, Instant::now()), Ruling::Waits);
    }

    #[test]
    fn an_answer_goes_to_no_other_request_than_the_one_that_was_shown() {
        let mut asked = Asked::default();
        let write = |asked: &mut Asked<u8>, what| asked.rule(Leave::Ask, Deed::Write, Asker::default(), what, Instant::now());
        write(&mut asked, 1);
        asks(&mut asked, Asker::default(), 2);
        let shown = asked.first().unwrap().0;
        write(&mut asked, 3);
        assert_eq!(asked.answer(Answer::Always, Some(shown)), [], "it would have let it read");
        let shown = asked.first().unwrap().0;
        assert_eq!(asked.answer(Answer::Once, Some(shown)), [(true, 2)]);
    }

    #[test]
    fn what_is_set_needs_no_question() {
        let mut asked = Asked::default();
        assert_eq!(asked.rule(Leave::Always, Deed::Read, Asker::default(), 1, Instant::now()), Ruling::Allowed(1));
        assert_eq!(asked.rule(Leave::Never, Deed::Write, Asker::default(), 2, Instant::now()), Ruling::Refused(2));
        assert!(asked.first().is_none());
    }

    #[test]
    fn a_paste_may_be_read_once_and_soon_and_from_where_it_came() {
        let (mut asked, now) = (Asked::default(), Instant::now());
        let word = asked.pastes(false, now);
        assert_eq!(word.len(), 32);
        let never = |asked: &mut Asked<u8>, asker, at| asked.rule(Leave::Never, Deed::Read, asker, 1, at);
        assert_eq!(never(&mut asked, Asker { primary: true, ..known(&word) }, now), Ruling::Refused(1));
        assert_eq!(never(&mut asked, known("other"), now), Ruling::Refused(1));
        assert_eq!(asked.rule(Leave::Never, Deed::Write, known(&word), 1, now), Ruling::Refused(1));
        assert_eq!(never(&mut asked, known(&word), now), Ruling::Allowed(1));
        assert_eq!(never(&mut asked, known(&word), now), Ruling::Refused(1));
        let word = asked.pastes(false, now);
        assert_eq!(never(&mut asked, known(&word), now + FRESH + Duration::from_secs(1)), Ruling::Refused(1));
        assert_ne!(asked.pastes(false, now), asked.pastes(false, now));
    }

    #[test]
    fn a_program_that_asks_on_and_on_is_put_off() {
        let mut asked = Asked::default();
        (0..8).for_each(|n| assert_eq!(asks(&mut asked, Asker::default(), n), Ruling::Waits));
        assert_eq!(asks(&mut asked, Asker::default(), 9), Ruling::Busy(9));
        // Of writes only the last counts, and it may be long.
        let mut asked = Asked::default();
        for n in 0..100 {
            asked.rule(Leave::Ask, Deed::Write, Asker::default(), n, Instant::now());
        }
        assert_eq!((asked.waiting.len(), asked.waiting[0].what), (1, 99));
        for n in 0..100 {
            asks(&mut asked, known(&n.to_string()), 0);
            asked.answer(Answer::Always, None);
        }
        assert_eq!(asked.known.len(), MOST_KNOWN);
    }

    #[test]
    fn the_question_names_who_asks_and_no_more_than_fits() {
        assert_eq!(question(Deed::Read, &known("a"), Some("bash")), "Allow Vim to read the clipboard?");
        let primary = Asker { primary: true, ..Asker::default() };
        assert_eq!(question(Deed::Write, &primary, None), "Allow an unknown program to replace the middle-click selection?");
        for (called, shown) in [("V\u{202e}i\u{ad}m", "Vim"), ("\u{200b}", "an unknown program")] {
            assert_eq!(question(Deed::Read, &Asker { known_by: Some(("a".into(), called.into())), ..Asker::default() }, None), format!("Allow {shown} to read the clipboard?"));
        }
        assert_eq!(question(Deed::Read, &Asker::default(), Some(&"x\u{1b}".repeat(99))).len(), 40 + "Allow  to read the clipboard?".len());
    }
}
