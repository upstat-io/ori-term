//! Bytes that an address has as `%41`.

/// The bytes that are meant. A sign that no two digits follow stands for itself.
pub fn decoded(text: &str) -> Vec<u8> {
    let (mut bytes, mut rest) = (Vec::with_capacity(text.len()), text.as_bytes());
    while let Some((&byte, after)) = rest.split_first() {
        let code = after.first_chunk::<2>().filter(|d| byte == b'%' && d.iter().all(u8::is_ascii_hexdigit)).and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 16).ok());
        bytes.push(code.unwrap_or(byte));
        rest = if code.is_some() { &after[2..] } else { after };
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_no_code_stays() {
        for (text, bytes) in [("a%20b", &b"a b"[..]), ("%fF%00", b"\xff\0"), ("%", b"%"), ("%4", b"%4"), ("%zz%41", b"%zzA"), ("%2541", b"%41"), ("%+4%-4% 4", b"%+4%-4% 4"), ("%\u{fc}", "%\u{fc}".as_bytes())] {
            assert_eq!(decoded(text), bytes, "{text}");
        }
    }
}
