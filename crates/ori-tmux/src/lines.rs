//! Cuts what comes into lines, and finds where the talk ends.

/// More than any line of tmux: it cuts output into pieces far shorter than that.
const LONGEST: usize = 1 << 20;

#[derive(Debug, PartialEq)]
pub enum Found<'a> {
    /// All of it was taken, and no line is whole yet.
    Nothing,
    /// One line without its end, and how many bytes it took.
    Line(&'a [u8], usize),
    /// So many bytes were between the console and us, and are none of tmux's.
    Aside(usize),
    /// The talk is over. These bytes, and those after the number that was taken, are for
    /// whoever has the terminal now.
    End(Vec<u8>, usize),
}

#[derive(Default)]
pub struct Lines {
    kept: Vec<u8>,
    /// What is kept was given as a line, and goes with the next call.
    given: bool,
    /// Set where a console stands in between that asks for the cursor. See [`Lines::between`].
    between: Option<Between>,
}

/// The newer console of Windows passes on what tmux says, and puts a question of its own into it
/// once it no longer knows where the cursor is, as after a change of size. Then it repeats the
/// answer as if it moved the cursor there.
#[derive(Default)]
struct Between {
    /// Row and column of the cursor, from 1 on.
    cursor: (usize, usize),
    /// What the console is to be told.
    answer: Vec<u8>,
    /// How it repeats the last answer, until it did.
    repeats: Vec<u8>,
    /// The begin of one of these, whose rest did not come yet.
    begun: Vec<u8>,
}

const QUESTION: &[u8] = b"\x1b[6n";

/// How the start of some bytes compares with something.
#[derive(PartialEq)]
enum Start {
    Is,
    May,
    Not,
}

fn start(bytes: &[u8], of: &[u8]) -> Start {
    match () {
        _ if !of.is_empty() && bytes.starts_with(of) => Start::Is,
        _ if of.starts_with(bytes) => Start::May,
        _ => Start::Not,
    }
}

/// Whether a line is output of a pane. tmux writes every escape in it as a number.
fn is_output(line: &[u8]) -> bool {
    line.starts_with(b"%output ") || line.starts_with(b"%extended-output ")
}

/// Whether a line begins as a notice does. Prompts may begin with a percent sign too.
fn is_notice(kept: &[u8], part: &[u8]) -> bool {
    let mut line = kept.iter().chain(part);
    line.next() == Some(&b'%') && line.next().is_none_or(u8::is_ascii_lowercase)
}

impl Lines {
    /// Tells that such a console is there, and where the cursor stands now.
    pub fn between(&mut self, (row, column): (usize, usize)) {
        self.between.get_or_insert_default().cursor = (row + 1, column + 1);
    }

    /// What the console is to be told now.
    pub fn answer(&mut self) -> Vec<u8> {
        self.between.as_mut().map(|b| std::mem::take(&mut b.answer)).unwrap_or_default()
    }

    /// Takes what the console put before a line or into one that is output of a pane. Nothing if
    /// there is none, and `begun` is then in the line.
    ///
    /// It comes in both places, as a line can reach the console in two parts. tmux writes every
    /// byte below 32 in output as a number, so an escape there can only be the console's. A line of
    /// an answer may hold any byte and stays as it is: without a reply the console soon goes on.
    fn aside(&mut self, bytes: &[u8]) -> Option<Found<'static>> {
        let between = self.between.as_mut()?;
        let part = &bytes[..bytes.iter().position(|&b| b == b'\n').unwrap_or(bytes.len())];
        let had = between.begun.len();
        let mut from = 0;
        while let Some(at) = if had > 0 { Some(0) } else { part[from..].iter().position(|&b| b == 0x1b).map(|at| from + at) } {
            let before = self.kept.len() + at;
            // An output line is known by its first bytes, wherever these were cut.
            let first: Vec<u8> = self.kept.iter().chain(&part[..at]).take(20).copied().collect();
            if before > 0 && !is_output(&first) {
                return None;
            }
            let rest = &bytes[at..bytes.len().min(at + QUESTION.len().max(between.repeats.len()))];
            let whole = [&between.begun[..], rest].concat();
            let asks = start(&whole, QUESTION);
            if asks == Start::Is || start(&whole, &between.repeats) == Start::Is {
                let length = if asks == Start::Is { QUESTION.len() } else { between.repeats.len() };
                between.repeats.clear();
                if asks == Start::Is {
                    let (row, column) = between.cursor;
                    between.answer.extend_from_slice(format!("\x1b[{row};{column}R").as_bytes());
                    between.repeats = format!("\x1b[{row};{column}H").into_bytes();
                }
                between.begun.clear();
                self.kept.extend_from_slice(&part[..at]);
                return Some(Found::Aside(at + length - had));
            }
            if asks == Start::May || !between.repeats.is_empty() && start(&whole, &between.repeats) == Start::May {
                between.begun = whole;
                self.kept.extend_from_slice(&part[..at]);
                return Some(Found::Nothing);
            }
            if had > 0 {
                return None;
            }
            from = at + 1;
        }
        None
    }

    /// `inside` is whether the answer to a command is being read. That may hold any byte, such
    /// as an escape in a name that was refused. Elsewhere tmux writes those as numbers, so that
    /// one that is no notice's is the end, or comes from a shell that has the terminal again.
    pub fn next<'a>(&'a mut self, bytes: &'a [u8], inside: bool) -> Found<'a> {
        if std::mem::take(&mut self.given) {
            self.kept.clear();
        }
        if let Some(found) = self.aside(bytes) {
            return found;
        }
        if let Some(begun) = self.between.as_mut().map(|b| std::mem::take(&mut b.begun)).filter(|b| !b.is_empty()) {
            // It was not the console after all.
            let ends = !inside && self.kept.is_empty();
            self.kept.extend_from_slice(&begun);
            if ends && begun != b"\x1b" {
                return Found::End(std::mem::take(&mut self.kept), 0);
            }
        }
        let end = bytes.iter().position(|&b| b == b'\n');
        let part = &bytes[..end.unwrap_or(bytes.len())];
        if !inside {
            let begins = is_notice(&self.kept, part);
            // An escape that ended the last bytes waits for what comes after it.
            if self.kept.last() == Some(&0x1b) && !begins && !bytes.is_empty() {
                let whole = bytes[0] == b'\\';
                let mut kept = std::mem::take(&mut self.kept);
                if whole {
                    kept.pop();
                }
                return Found::End(kept, usize::from(whole));
            }
            if !begins && let Some(at) = part.iter().position(|&b| b == 0x1b) {
                if at + 1 == bytes.len() {
                    self.kept.extend_from_slice(part);
                    return Found::Nothing;
                }
                let whole = bytes[at + 1] == b'\\';
                let mut kept = std::mem::take(&mut self.kept);
                kept.extend_from_slice(&part[..at]);
                return Found::End(kept, if whole { at + 2 } else { at });
            }
        }
        if self.kept.len() + part.len() > LONGEST {
            return Found::End(Vec::new(), part.len());
        }
        let Some(end) = end else {
            self.kept.extend_from_slice(part);
            return Found::Nothing;
        };
        if self.kept.is_empty() {
            return Found::Line(part.strip_suffix(b"\r").unwrap_or(part), end + 1);
        }
        self.kept.extend_from_slice(part);
        self.given = true;
        Found::Line(self.kept.strip_suffix(b"\r").unwrap_or(&self.kept), end + 1)
    }

    /// What was kept of a line that nobody waits for any more.
    pub fn rest(&mut self) -> Vec<u8> {
        let begun = self.between.as_mut().map(|b| std::mem::take(&mut b.begun)).unwrap_or_default();
        if self.given { begun } else { [std::mem::take(&mut self.kept), begun].concat() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines, and what is left when it ended, with the input cut into pieces of a length.
    fn cut(input: &[u8], piece: usize, inside: bool) -> (Vec<String>, Option<String>) {
        let (found, left, _) = cut_by(Lines::default(), input, piece, inside);
        (found, left)
    }

    /// The same where such a console stands in between, the cursor in row 8 and column 1. With
    /// what it was told.
    fn cut_between(input: &[u8], piece: usize, inside: bool) -> (Vec<String>, Option<String>, String) {
        let mut lines = Lines::default();
        lines.between((7, 0));
        cut_by(lines, input, piece, inside)
    }

    fn cut_by(mut lines: Lines, input: &[u8], piece: usize, inside: bool) -> (Vec<String>, Option<String>, String) {
        let (mut found, mut told) = (Vec::new(), Vec::new());
        let mut at = 0;
        while at < input.len() {
            let until = (at + piece).min(input.len());
            let next = lines.next(&input[at..until], inside);
            match next {
                Found::Nothing => at = until,
                Found::Aside(taken) => {
                    at += taken;
                    told.extend(lines.answer());
                }
                Found::Line(line, taken) => {
                    found.push(String::from_utf8_lossy(line).into_owned());
                    at += taken;
                }
                Found::End(mut kept, taken) => {
                    kept.extend_from_slice(&input[at + taken..]);
                    return (found, Some(String::from_utf8_lossy(&kept).into_owned()), String::from_utf8(told).unwrap());
                }
            }
        }
        (found, None, String::from_utf8(told).unwrap())
    }

    const ANSWER: &str = "\x1b[8;1R";

    #[test]
    fn a_console_in_between_asks_and_is_told_without_ending_the_talk() {
        let cases: [(&[u8], bool, &[&str]); 5] = [
            (b"%a b\r\n\x1b[6n\x1b[8;1H%c\r\n", false, &["%a b", "%c"]),
            // It may repeat the answer only later, and asks within an answer of tmux as well.
            (b"\x1b[6n%a\r\n\x1b[8;1H%b\r\n", false, &["%a", "%b"]),
            (b"one\r\n\x1b[6n\x1b[8;1Htwo \x1b[31m\r\n", true, &["one", "two \x1b[31m"]),
            // What a pane prints comes in lines that can be written in two parts.
            (b"%output %0 ab\x1b[6n\x1b[8;1Hcd\r\n%x\n", false, &["%output %0 abcd", "%x"]),
            (b"%extended-output %0 1 : \x1b[6nab\x1b[8;1H\r\n", false, &["%extended-output %0 1 : ab"]),
        ];
        for (input, inside, wanted) in cases {
            for piece in 1..=input.len() {
                let (lines, left, told) = cut_between(input, piece, inside);
                assert_eq!((lines, left, told.as_str()), (wanted.iter().map(|s| s.to_string()).collect(), None, ANSWER), "{input:?} by {piece}");
            }
        }
    }

    #[test]
    fn without_such_a_console_the_same_bytes_end_the_talk() {
        let input = b"%a b\r\n\x1b[6n\x1b[8;1H%c\r\n";
        for piece in 1..=input.len() {
            assert_eq!(cut(input, piece, false), (vec!["%a b".into()], Some("\x1b[6n\x1b[8;1H%c\r\n".into())), "by {piece}");
        }
    }

    #[test]
    fn a_console_in_between_changes_nothing_else() {
        let cases: [(&[u8], bool, &[&str], _); 9] = [
            (b"%exit\r\n\x1b\\$ ls", false, &["%exit"], Some("$ ls")),
            (b"%a b\r\n\x1b[?2004h$ ", false, &["%a b"], Some("\x1b[?2004h$ ")),
            (b"% \x1b[mx", false, &[], Some("% \x1b[mx")),
            (b"Killed\r\nhost\x1b[6n$ ", false, &["Killed"], Some("host\x1b[6n$ ")),
            (b"%message a\x1b[31mb\x1b[6nc\n", false, &["%message a\x1b[31mb\x1b[6nc"], None),
            // A place that nobody asked for, and another than was told.
            (b"\x1b[8;1H%a\n", false, &[], Some("\x1b[8;1H%a\n")),
            (b"invalid name: \x1b[6n\x1b\\\r\n\x1bx\n", true, &["invalid name: \x1b[6n\x1b\\", "\x1bx"], None),
            // What a program in a pane prints itself.
            (b"%output %0 \\033[6n\\033[8;1H\r\n", false, &["%output %0 \\033[6n\\033[8;1H"], None),
            (b"%output %0 a\x1b[61\x1bb\r\n", false, &["%output %0 a\x1b[61\x1bb"], None),
        ];
        for (input, inside, wanted, rest) in cases {
            for piece in 1..=input.len() {
                let (lines, left, told) = cut_between(input, piece, inside);
                assert_eq!((lines, left.as_deref(), told.as_str()), (wanted.iter().map(|s| s.to_string()).collect(), rest, ""), "{input:?} by {piece}");
            }
        }
        for piece in 1..20 {
            let (lines, left, told) = cut_between(b"%a\n\x1b[6n\x1b[9;1H$ ", piece, false);
            assert_eq!((lines, left.as_deref(), told.as_str()), (vec!["%a".into()], Some("\x1b[9;1H$ "), ANSWER), "by {piece}");
        }
    }

    #[test]
    fn lines_and_the_end_are_the_same_however_they_are_cut() {
        let cases: [(&[u8], &[&str], Option<&str>); 7] = [
            (b"%exit\r\n\x1b\\$ ls", &["%exit"], Some("$ ls")),
            (b"%a\n\n%b\r\n", &["%a", "", "%b"], None),
            // The shell has the terminal again, and tells so by its prompt.
            (b"%a b\r\n\x1b[?2004h$ ", &["%a b"], Some("\x1b[?2004h$ ")),
            (b"Killed\r\nhost\x1b[m$ ", &["Killed"], Some("host\x1b[m$ ")),
            (b"% \x1b[mx", &[], Some("% \x1b[mx")),
            // A notice may carry one.
            (b"%message a\x1b[31mb\n%c\n", &["%message a\x1b[31mb", "%c"], None),
            (b"\x1b", &[], None),
        ];
        for (input, wanted, rest) in cases {
            for piece in 1..=input.len() {
                let (lines, left) = cut(input, piece, false);
                assert_eq!((lines.as_slice(), left.as_deref()), (wanted.iter().map(|s| s.to_string()).collect::<Vec<_>>().as_slice(), rest), "{input:?} by {piece}");
            }
        }
    }

    #[test]
    fn an_answer_may_hold_any_byte() {
        for piece in 1..20 {
            let (lines, left) = cut(b"invalid name: \x1b[31m\x1b\\\r\n\x1bx\n", piece, true);
            assert_eq!((lines, left), (vec!["invalid name: \x1b[31m\x1b\\".into(), "\x1bx".into()], None));
        }
    }

    #[test]
    fn a_line_that_never_ends_is_not_kept() {
        let mut lines = Lines::default();
        let piece = vec![b'%'; 64 << 10];
        let ended = (0..LONGEST / piece.len() + 1).any(|_| matches!(lines.next(&piece, true), Found::End(..)));
        assert!(ended && lines.kept.capacity() <= 2 * LONGEST);
    }
}
