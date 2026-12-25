//! What tmux says between its answers.

#[derive(Debug, PartialEq)]
pub enum Note<'a> {
    /// The text is as it was sent, with its numbers for bytes.
    Output { pane: u64, text: &'a [u8] },
    Begin(Mark),
    Layout { window: u64, whole: &'a str, shown: &'a str },
    /// Windows came, or have other names.
    Windows,
    Closed(u64),
    Session(&'a str),
    ActiveWindow(u64),
    ActivePane { window: u64, pane: u64 },
    Paused(u64),
    /// Another program runs in a pane, or its shell again.
    Runs { pane: u64, name: &'a str },
    Exit(&'a str),
    /// tmux has something to say to the person.
    Message(&'a str),
    /// One that is known and changes nothing here, or that a later tmux has.
    Other,
    /// No notice at all.
    Stray,
}

/// By what the end of an answer is told from a line that only looks like it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    time: u64,
    number: u64,
    /// It answers a command that came over this line.
    pub ours: bool,
}

impl Mark {
    fn of(rest: &[u8]) -> Option<Self> {
        let mut words = rest.split(|&b| b == b' ').map(number);
        Some(Self { time: words.next()??, number: words.next()??, ours: words.next()?? & 1 == 1 })
    }

    /// Whether this line ends the answer that began so, and whether it says that all went well.
    pub fn is_ended_by(&self, line: &[u8]) -> Option<bool> {
        let (well, rest) = line.strip_prefix(b"%end ").map(|r| (true, r)).or_else(|| line.strip_prefix(b"%error ").map(|r| (false, r)))?;
        (Self::of(rest) == Some(*self)).then_some(well)
    }
}

pub fn number(digits: &[u8]) -> Option<u64> {
    let is = !digits.is_empty() && digits.len() < 19 && digits.iter().all(u8::is_ascii_digit);
    is.then(|| digits.iter().fold(0, |n, d| n * 10 + u64::from(d - b'0')))
}

/// A number of tmux with the sign of its kind before it.
pub fn id(sign: u8, word: &[u8]) -> Option<u64> {
    word.strip_prefix(&[sign]).and_then(number)
}

/// The first word, and what comes after the space behind it.
pub fn word(line: &[u8]) -> (&[u8], &[u8]) {
    line.iter().position(|&b| b == b' ').map_or((line, &[]), |at| (&line[..at], &line[at + 1..]))
}

pub fn read(line: &[u8]) -> Note<'_> {
    if line.first() != Some(&b'%') || !line.get(1).is_some_and(u8::is_ascii_lowercase) {
        return Note::Stray;
    }
    known(line).unwrap_or(Note::Other)
}

/// One of a known name whose rest makes no sense is none that can be used.
fn known(line: &[u8]) -> Option<Note<'_>> {
    let (name, rest) = word(line);
    let (first, after) = word(rest);
    let text = |bytes| std::str::from_utf8(bytes).unwrap_or("");
    Some(match name {
        b"%output" => Note::Output { pane: id(b'%', first)?, text: after },
        b"%extended-output" => {
            // More may stand before the colon in a later tmux.
            let at = after.windows(3).position(|w| w == b" : ")?;
            Note::Output { pane: id(b'%', first)?, text: &after[at + 3..] }
        }
        b"%begin" => Note::Begin(Mark::of(rest)?),
        b"%layout-change" => {
            let (whole, after) = word(after);
            let shown = word(after).0;
            Note::Layout { window: id(b'@', first)?, whole: text(whole), shown: text(if shown.is_empty() { whole } else { shown }) }
        }
        b"%window-add" | b"%window-renamed" => Note::Windows,
        b"%subscription-changed" if first == b"edges" => Note::Windows,
        // tmux says the second when the window has left the session before it is gone.
        b"%window-close" | b"%unlinked-window-close" => Note::Closed(id(b'@', first)?),
        b"%session-changed" => Note::Session(text(after)),
        b"%session-renamed" => Note::Session(text(if id(b'$', first).is_some() { after } else { rest })),
        b"%session-window-changed" => Note::ActiveWindow(id(b'@', word(after).0)?),
        b"%window-pane-changed" => Note::ActivePane { window: id(b'@', first)?, pane: id(b'%', word(after).0)? },
        b"%pause" => Note::Paused(id(b'%', first)?),
        b"%subscription-changed" if first == b"does" => {
            let at = after.windows(3).position(|w| w == b" : ")?;
            Note::Runs { pane: after[..at].split(|&b| b == b' ').find_map(|w| id(b'%', w))?, name: text(&after[at + 3..]) }
        }
        b"%exit" => Note::Exit(text(rest)),
        b"%message" | b"%config-error" => Note::Message(text(rest)),
        _ => return None,
    })
}

/// Writes out text in which some bytes stand as a backslash and three digits, as in output, or
/// as two backslashes, as in what is captured.
pub fn plain(text: &[u8], out: &mut Vec<u8>) {
    let mut rest = text;
    while let Some(at) = rest.iter().position(|&b| b == b'\\') {
        out.extend_from_slice(&rest[..at]);
        rest = &rest[at..];
        let taken = match rest {
            [_, a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', ..] => {
                out.push((a - b'0') << 6 | (b - b'0') << 3 | (c - b'0'));
                4
            }
            [_, b'\\', ..] => {
                out.push(b'\\');
                2
            }
            _ => {
                out.push(b'\\');
                1
            }
        };
        rest = &rest[taken..];
    }
    out.extend_from_slice(rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_is_read_in_both_forms() {
        assert_eq!(read(b"%output %0 a b"), Note::Output { pane: 0, text: b"a b" });
        assert_eq!(read(b"%output %12 "), Note::Output { pane: 12, text: b"" });
        assert_eq!(read(b"%extended-output %3 120 : x : y"), Note::Output { pane: 3, text: b"x : y" });
        assert_eq!(read(b"%extended-output %3 120 later things : x"), Note::Output { pane: 3, text: b"x" });
        for bad in [&b"%output 0 a"[..], b"%output %", b"%output %-1 a", b"%output %99999999999999999999 a", b"%extended-output %3 a"] {
            assert_eq!(read(bad), Note::Other, "{bad:?}");
        }
    }

    #[test]
    fn numbers_for_bytes_become_bytes() {
        let of = |text: &[u8]| {
            let mut out = Vec::new();
            plain(text, &mut out);
            out
        };
        assert_eq!(of(b"a\\033[1m\\134n\\015\\012"), b"a\x1b[1m\\n\r\n");
        assert_eq!(of("é\\303\\251\\377".as_bytes()), b"\xc3\xa9\xc3\xa9\xff");
        assert_eq!(of(b"back\\\\slash"), b"back\\slash");
        // Whatever is no such number stays as it is.
        assert_eq!(of(b"\\9 \\400 \\03"), b"\\9 \\400 \\03");
    }

    #[test]
    fn windows_and_sessions_are_told_of() {
        assert_eq!(read(b"%window-add @1"), Note::Windows);
        assert_eq!(read(b"%window-renamed @0 a b c"), Note::Windows);
        assert_eq!(read(b"%window-close @1"), Note::Closed(1));
        assert_eq!(read(b"%unlinked-window-close @1"), Note::Closed(1));
        assert_eq!(read(b"%session-changed $0 my work"), Note::Session("my work"));
        assert_eq!(read(b"%session-renamed $0 my work"), Note::Session("my work"));
        assert_eq!(read(b"%session-renamed my work"), Note::Session("my work"), "as the manual has it");
        assert_eq!(read(b"%session-window-changed $0 @4"), Note::ActiveWindow(4));
        assert_eq!(read(b"%window-pane-changed @0 %4"), Note::ActivePane { window: 0, pane: 4 });
        assert_eq!(read(b"%layout-change @0 a,1 b,2 *Z"), Note::Layout { window: 0, whole: "a,1", shown: "b,2" });
        assert_eq!(read(b"%layout-change @0 a,1"), Note::Layout { window: 0, whole: "a,1", shown: "a,1" }, "an old one says it once");
        assert_eq!(read(b"%pause %4"), Note::Paused(4));
        assert_eq!(read(b"%subscription-changed does $0 @0 0 %3 : vim : %9"), Note::Runs { pane: 3, name: "vim : %9" });
        assert_eq!(read(b"%subscription-changed does $0 @0 0 %3 : "), Note::Runs { pane: 3, name: "" });
        assert_eq!(read(b"%subscription-changed edges $0 @0 0 - : top on width=1,pad=0"), Note::Windows);
        assert_eq!((read(b"%exit"), read(b"%exit lost server")), (Note::Exit(""), Note::Exit("lost server")));
        assert_eq!(read(b"%message hello there"), Note::Message("hello there"));
        assert_eq!(read(b"%config-error file:1: bad"), Note::Message("file:1: bad"));
    }

    #[test]
    fn what_changes_nothing_here_is_known_as_a_notice() {
        for name in [
            "%unlinked-window-add @1", "%unlinked-window-renamed @1 x", "%sessions-changed", "%client-session-changed /dev/pts/1 $0 a", "%client-detached /dev/pts/1",
            "%paste-buffer-changed buffer0", "%paste-buffer-deleted buffer0", "%pane-mode-changed %0", "%continue %0", "%subscription-changed t $0 @0 0 %0 : x",
            "%subscription-changed t $0 - - - : x", "%of-a-later-tmux 1 2 3",
        ] {
            assert_eq!(read(name.as_bytes()), Note::Other, "{name}");
        }
        for none in ["", "Connection to host closed.", "% ", "%", "%%", "%Q"] {
            assert_eq!(read(none.as_bytes()), Note::Stray, "{none:?}");
        }
    }

    #[test]
    fn an_answer_ends_where_time_number_and_flags_are_the_same() {
        let Note::Begin(mark) = read(b"%begin 1798087987 336 1") else { panic!("not a beginning") };
        assert!(mark.ours);
        assert_eq!(mark.is_ended_by(b"%end 1798087987 336 1"), Some(true));
        assert_eq!(mark.is_ended_by(b"%error 1798087987 336 1"), Some(false));
        for text in [&b"%end 1 2 1"[..], b"%end 1798087987 335 1", b"%end 1798087987 336 0", b"%end", b"%end hello", b" %end 1798087987 336 1"] {
            assert_eq!(mark.is_ended_by(text), None, "{text:?}");
        }
    }
}
