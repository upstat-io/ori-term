//! Cuts what comes into lines, and finds where the talk ends.

/// More than any line of tmux: it cuts output into pieces far shorter than that.
const LONGEST: usize = 1 << 20;

#[derive(Debug, PartialEq)]
pub enum Found<'a> {
    /// All of it was taken, and no line is whole yet.
    Nothing,
    /// One line without its end, and how many bytes it took.
    Line(&'a [u8], usize),
    /// The talk is over. These bytes, and those after the number that was taken, are for
    /// whoever has the terminal now.
    End(Vec<u8>, usize),
}

#[derive(Default)]
pub struct Lines {
    kept: Vec<u8>,
    /// What is kept was given as a line, and goes with the next call.
    given: bool,
}

/// Whether a line begins as a notice does. Prompts may begin with a percent sign too.
fn is_notice(kept: &[u8], part: &[u8]) -> bool {
    let mut line = kept.iter().chain(part);
    line.next() == Some(&b'%') && line.next().is_none_or(u8::is_ascii_lowercase)
}

impl Lines {
    /// `inside` is whether the answer to a command is being read. That may hold any byte, such
    /// as an escape in a name that was refused. Elsewhere tmux writes those as numbers, so that
    /// one that is no notice's is the end, or comes from a shell that has the terminal again.
    pub fn next<'a>(&'a mut self, bytes: &'a [u8], inside: bool) -> Found<'a> {
        if std::mem::take(&mut self.given) {
            self.kept.clear();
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
        if self.given { Vec::new() } else { std::mem::take(&mut self.kept) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The lines, and what is left when it ended, with the input cut into pieces of a length.
    fn cut(input: &[u8], piece: usize, inside: bool) -> (Vec<String>, Option<String>) {
        let (mut lines, mut found) = (Lines::default(), Vec::new());
        let mut at = 0;
        while at < input.len() {
            let until = (at + piece).min(input.len());
            match lines.next(&input[at..until], inside) {
                Found::Nothing => at = until,
                Found::Line(line, taken) => {
                    found.push(String::from_utf8_lossy(line).into_owned());
                    at += taken;
                }
                Found::End(mut kept, taken) => {
                    kept.extend_from_slice(&input[at + taken..]);
                    return (found, Some(String::from_utf8_lossy(&kept).into_owned()));
                }
            }
        }
        (found, None)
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
