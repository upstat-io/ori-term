//! How programs write words in their commands, and what is kept of them.

/// Longer than any real title, path or address. Without a bound, one sequence
/// could make every cell or event carry megabytes.
const MAX_TEXT: usize = 8 << 10;

/// The number under which iTerm2 has its own commands, some of which others took over.
pub(super) const ITERM2: &[u8] = b"1337;";

/// Fields such as `key=value` with a character between them. What has no `=` is passed over.
/// Protocols differ in which counts if a key comes twice, the first or the last.
#[derive(Clone, Copy)]
pub(super) struct Pairs<'a> {
    text: &'a str,
    between: char,
}

impl<'a> Pairs<'a> {
    pub fn new(text: &'a str, between: char) -> Self {
        Self { text, between }
    }

    pub fn iter(self) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.text.split(self.between).filter_map(|field| field.split_once('='))
    }

    #[inline(always)]
    pub fn first(self, key: &str) -> Option<&'a str> {
        self.text.split(self.between).find_map(|field| value(field, key))
    }

    pub fn last(self, key: &str) -> Option<&'a str> {
        self.text.rsplit(self.between).find_map(|field| value(field, key))
    }
}

#[inline(always)]
fn value<'a>(field: &'a str, key: &str) -> Option<&'a str> {
    field.strip_prefix(key)?.strip_prefix('=')
}

/// Text that may later reach a shell, a title bar or a file must not carry
/// controls: they have turned titles and paths into commands in other
/// terminals (CVE-2024-56803, CVE-2026-54057).
pub(super) fn plain(text: &str) -> String {
    let mut out: String = text.chars().filter(|c| !c.is_control()).collect();
    if out.len() > MAX_TEXT {
        out.truncate(out.floor_char_boundary(MAX_TEXT));
    }
    out
}

/// `%20` for a space, and so on.
pub(super) fn percent_decoded(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let code = if byte == b'%' { hexadecimal(after) } else { None };
        rest = if code.is_some() { &after[2..] } else { after };
        out.push(code.unwrap_or(byte));
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The byte that the first two digits stand for.
pub(super) fn hexadecimal(text: &[u8]) -> Option<u8> {
    let digit = |b: u8| (b as char).to_digit(16);
    Some((digit(*text.first()?)? * 16 + digit(*text.get(1)?)?) as u8)
}

/// `\x3b` for a semicolon and `\\` for a backslash, as VS Code and systemd write them.
pub(super) fn unescaped(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        let (byte, after) = match after {
            [b'x', code @ ..] if byte == b'\\' => hexadecimal(code).map_or((byte, after), |b| (b, &code[2..])),
            [b'\\', after @ ..] if byte == b'\\' => (byte, after),
            _ => (byte, after),
        };
        out.push(byte);
        rest = after;
    }
    plain(&String::from_utf8_lossy(&out))
}

/// Without the quotes that a shell puts around a word so that it could read it again:
/// `a\ b`, `'a b'` and `$'a\nb'`.
pub(super) fn unquoted(text: &str) -> String {
    let mut out = Vec::with_capacity(text.len());
    let (mut rest, mut within) = (text.as_bytes(), None);
    while let Some((&byte, after)) = rest.split_first() {
        rest = after;
        match (byte, within) {
            (b'$', None) if after.first() == Some(&b'\'') => (within, rest) = (Some(b'$'), &after[1..]),
            (b'\'', None) => within = Some(b'\''),
            (b'\'', Some(_)) => within = None,
            (b'\\', None) => {
                out.extend(after.first());
                rest = after.get(1..).unwrap_or_default();
            }
            (b'\\', Some(b'$')) => {
                let octal = after.iter().take(3).take_while(|b| (b'0'..=b'7').contains(b)).count();
                let (code, length) = match after.first() {
                    Some(b'x') if hexadecimal(&after[1..]).is_some() => (hexadecimal(&after[1..]).unwrap_or(0), 3),
                    Some(_) if octal > 0 => (after[..octal].iter().fold(0, |code: u32, b| code * 8 + (b - b'0') as u32) as u8, octal),
                    Some(b'n') => (b'\n', 1),
                    Some(b't') => (b'\t', 1),
                    Some(&other) => (other, 1),
                    None => break,
                };
                out.push(code);
                rest = &after[length..];
            }
            _ => out.push(byte),
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A place on a machine, as OSC 7 has it.
pub(super) fn address(host: Option<&str>, path: &str) -> String {
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"/-_.~:".contains(&b);
    let mut out = format!("file://{}", host.unwrap_or("").replace('/', ""));
    for byte in path.bytes() {
        if safe(byte) { out.push(byte as char) } else { out.push_str(&format!("%{byte:02X}")) }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_that_comes_twice_is_found_from_either_end() {
        let pairs = Pairs::new("a=1:b:=x:a=2=3:ab=4:c=", ':');
        assert_eq!((pairs.first("a"), pairs.last("a")), (Some("1"), Some("2=3")));
        assert_eq!((pairs.first("b"), pairs.last("c"), pairs.first("")), (None, Some(""), Some("x")));
        assert_eq!(pairs.iter().count(), 5);
        assert_eq!(Pairs::new("", ';').iter().count(), 0);
    }
}
