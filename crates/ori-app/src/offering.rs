//! A command that waits for the prompt of a shell that was opened again. Most shells say when
//! they have one. Where none is told of, the person hears of the command and puts it in by a
//! key: what is typed before a shell reads can be lost, or be the answer to a question.

pub mod asking;

use ori_vt::unseen::is_unseen;

/// How many letters of a command a notice shows.
const ROOM: usize = 25;

#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    /// As it was typed.
    line: String,
    /// Whether it runs at the first prompt that is told of.
    runs: bool,
    /// Whether the shell was started so that it tells of its prompts.
    tells: bool,
    /// Something was entered there, so the shell reads, and yet it told of none.
    silent: bool,
}

/// What typing does to a command that waits.
#[derive(Debug, PartialEq)]
enum After {
    Same,
    /// The person hears of it from now on.
    Shown,
    /// They went on without it.
    Gone,
}

impl Offer {
    pub fn new(line: String, runs: bool, tells: bool) -> Self {
        Self { line, runs, tells, silent: false }
    }

    pub fn line(&self) -> &str {
        &self.line
    }

    /// As a notice has room for it: on one line, with nothing in it that does not show or that
    /// turns the letters around.
    pub fn brief(&self) -> String {
        let words = self.line.split_whitespace().collect::<Vec<_>>().join(" ");
        let shown: String = words.chars().filter(|c| !is_unseen(*c)).collect();
        match shown.char_indices().nth(ROOM) {
            Some((end, _)) => format!("{}…", shown[..end].trim_end()),
            None => shown,
        }
    }

    /// What is typed at a prompt that the shell told of.
    pub fn told(self) -> String {
        if self.runs { self.line + "\r" } else { self.line }
    }

    /// Whether nothing but the person can put it in.
    pub fn is_stuck(&self) -> bool {
        !self.tells || self.silent
    }

    /// A shell that should tell may only be slow, so nothing but an Enter says that it is not.
    fn typed(&mut self, bytes: &[u8]) -> After {
        if !self.tells {
            return After::Gone;
        }
        if self.silent || !bytes.contains(&b'\r') {
            return After::Same;
        }
        self.silent = true;
        After::Shown
    }
}

/// Something was typed where this waits, or nothing does. Says whether the person sees a change.
pub fn typed(offer: &mut Option<Offer>, bytes: &[u8]) -> bool {
    let Some(waits) = offer.as_mut().filter(|_| !bytes.is_empty()) else { return false };
    let after = waits.typed(bytes);
    if after == After::Gone {
        *offer = None;
    }
    after != After::Same
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_runs_only_at_a_prompt_that_was_told_of() {
        assert_eq!(Offer::new("make".into(), true, false).told(), "make\r");
        assert_eq!(Offer::new("make".into(), false, true).told(), "make");
        assert_eq!(Offer::new("make".into(), true, false).line(), "make");
    }

    #[test]
    fn a_notice_shows_a_command_on_one_line_and_says_when_there_is_more() {
        let brief = |line: &str| Offer::new(line.into(), true, false).brief();
        assert_eq!(brief("make -j8"), "make -j8");
        assert_eq!(brief("cargo test --workspace --no-run"), "cargo test --workspace --…");
        assert_eq!(brief("for i in 1 2; do\n  ls\ndone"), "for i in 1 2; do ls done");
        assert_eq!(brief("rm \u{202e}txt.a\u{200b}b"), "rm txt.ab");
        assert_eq!(brief(&"é".repeat(25)), "é".repeat(25));
    }

    #[test]
    fn where_no_prompt_will_be_told_of_it_shows_at_once_and_goes_with_the_first_letter() {
        let mut offer = Some(Offer::new("make".into(), true, false));
        assert!(offer.as_ref().unwrap().is_stuck());
        assert!(!typed(&mut offer, b"") && offer.is_some());
        assert!(typed(&mut offer, b"l") && offer.is_none());
        assert!(!typed(&mut offer, b"s"));
    }

    #[test]
    fn a_shell_that_should_tell_and_does_not_is_known_by_an_enter() {
        let mut offer = Some(Offer::new("make".into(), true, true));
        let mut then = |bytes: &[u8]| (typed(&mut offer, bytes), offer.as_ref().unwrap().is_stuck());
        assert_eq!(then(b"ls"), (false, false), "it may be slow");
        assert_eq!(then(b"\r"), (true, true));
        assert_eq!(then(b"l\r"), (false, true), "it stays, and nothing changes");
    }
}
