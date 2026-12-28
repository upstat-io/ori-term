//! Apple's property lists, as XML and in their binary form. Entities that a file
//! defines itself are not expanded, for that is how a small file becomes a huge one.

use super::{Budget, DEPTH, Node, weight};
use crate::color::Space;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

pub fn read(bytes: &[u8], text: &str) -> Result<Node, String> {
    if bytes.starts_with(b"bplist00") {
        return Binary::read(bytes, true, &mut Budget::default());
    }
    if !text.trim_start().starts_with('<') || !text.contains("<plist") {
        return Err("file looks like a macOS property list, but is missing the outer `plist` element".into());
    }
    let mut reader = Xml { rest: text, budget: Budget::default() };
    while let Some((tag, _)) = reader.tag()? {
        if tag != "plist" && !tag.starts_with(['?', '!']) {
            return reader.value(tag, 0);
        }
    }
    Err("the file is empty".into())
}

struct Xml<'a> {
    rest: &'a str,
    budget: Budget,
}

impl<'a> Xml<'a> {
    /// The next tag and the text before it. Attributes mean nothing in these files.
    fn tag(&mut self) -> Result<Option<(&'a str, &'a str)>, String> {
        let Some(open) = self.rest.find('<') else { return Ok(None) };
        let (before, rest) = self.rest.split_at(open);
        for (start, end) in [("<!--", "-->"), ("<![CDATA[", "]]>")] {
            if let Some(inner) = rest.strip_prefix(start) {
                let length = inner.find(end).ok_or("a tag or comment is not closed")?;
                self.rest = &inner[length + end.len()..];
                self.budget.spend(1)?;
                return Ok(Some(("!", before)));
            }
        }
        // A document type may hold declarations of its own in brackets.
        let mut close = rest.find('>').ok_or("a tag or comment is not closed")?;
        if rest.starts_with("<!") && rest[..close].contains('[') {
            close = rest.find("]>").ok_or("a tag or comment is not closed")? + 1;
        }
        self.rest = &rest[close + 1..];
        let inside = &rest[1..close];
        Ok(Some((inside.split(char::is_whitespace).next().unwrap_or_default(), before)))
    }

    /// The text up to the end of an element that holds nothing else.
    fn text(&mut self) -> Result<String, String> {
        let mut out = String::new();
        loop {
            let (tag, before) = self.tag()?.ok_or("the file ends unexpectedly")?;
            unescape(before, &mut out);
            if tag.starts_with('/') {
                return Ok(out);
            }
        }
    }

    fn value(&mut self, tag: &str, depth: usize) -> Result<Node, String> {
        if depth > DEPTH {
            return Err("the file has too many nested levels".into());
        }
        self.budget.spend(1)?;
        match tag {
            "dict" => {
                let (mut entries, mut name) = (Vec::new(), None);
                loop {
                    match self.tag()?.ok_or("the file ends unexpectedly")?.0 {
                        "/dict" => return Ok(Node::Map(entries)),
                        "key" => name = Some(self.text()?),
                        "!" => {}
                        tag => {
                            let value = self.value(tag, depth + 1)?;
                            if let Some(name) = name.take() {
                                entries.push((name, value));
                            }
                        }
                    }
                }
            }
            "array" => {
                let mut items = Vec::new();
                loop {
                    match self.tag()?.ok_or("the file ends unexpectedly")?.0 {
                        "/array" => return Ok(Node::List(items)),
                        "!" => {}
                        tag => items.push(self.value(tag, depth + 1)?),
                    }
                }
            }
            "string" | "real" | "integer" | "date" => self.text().map(Node::Text),
            "data" => {
                let mut code = self.text()?;
                code.retain(|c| !c.is_whitespace());
                Ok(STANDARD.decode(code).map_or(Node::Nothing, |bytes| data(&bytes, &mut self.budget)))
            }
            "true/" | "true" => Ok(Node::Text("true".into())),
            "false/" | "false" => Ok(Node::Text("false".into())),
            tag if tag.is_empty() || tag.ends_with('/') => Ok(Node::Nothing),
            tag => Err(format!("the file has {:?} in the wrong place", tag.chars().take(20).collect::<String>())),
        }
    }
}

fn unescape(text: &str, out: &mut String) {
    let mut parts = text.split('&');
    out.push_str(parts.next().unwrap_or_default());
    for part in parts {
        let Some((name, rest)) = part.split_once(';') else {
            out.push_str(part);
            continue;
        };
        let code = |digits: &str, radix| u32::from_str_radix(digits, radix).ok().and_then(char::from_u32);
        let c = match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name.strip_prefix("#x").map(|d| code(d, 16)).or(name.strip_prefix('#').map(|d| code(d, 10))).flatten(),
        };
        out.extend(c);
        out.push_str(rest);
    }
}

/// Bytes inside a list are a colour that Apple's Terminal archived, or plain text. An archive is
/// paid for by the file that it is in, which may name the same one thousands of times.
fn data(bytes: &[u8], budget: &mut Budget) -> Node {
    if bytes.starts_with(b"bplist00") {
        return Binary::read(bytes, false, budget).ok().and_then(|archive| archived(&archive)).unwrap_or_default();
    }
    if bytes.get(2..13) == Some(b"streamtyped") {
        return streamed(bytes).unwrap_or_default();
    }
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]);
    Node::Text(text.trim_end_matches('\0').to_string())
}

/// An `NSColor` as `NSArchiver` stored it before: four numbers, each behind a mark.
fn streamed(bytes: &[u8]) -> Option<Node> {
    let start = bytes.windows(5).position(|w| w == b"ffff\x83")? + 4;
    let number = |i: usize| match bytes.get(start + i * 5..start + i * 5 + 5)? {
        [0x83, value @ ..] => Some(f32::from_le_bytes(value.try_into().ok()?) as f64).filter(|n| n.is_finite()),
        _ => None,
    };
    Some(Node::Color([number(0)?, number(1)?, number(2)?], 1.0, Space::Generic))
}

/// An `NSColor`, as `NSKeyedArchiver` stores it.
fn archived(archive: &Node) -> Option<Node> {
    let get = |node: &Node, name: &str| match node {
        Node::Map(entries) => entries.iter().find(|(k, _)| k == name).map(|(_, n)| n.clone()),
        _ => None,
    };
    let Some(Node::List(objects)) = get(archive, "$objects") else { return None };
    let numbers = |node: Node| match node {
        Node::Text(text) => text.split_whitespace().map(|n| n.parse::<f64>().ok().filter(|n| n.is_finite())).collect::<Option<Vec<_>>>(),
        _ => None,
    };
    objects.iter().find_map(|object| {
        // 1 and 3 are the "calibrated" spaces, 2, 4 and 5 those of the device.
        let kind = numbers(get(object, "NSColorSpace")?)?.first().copied()? as u8;
        let space = if matches!(kind, 1 | 3) { Space::Generic } else { Space::Srgb };
        let of = |name: &str| get(object, name).and_then(numbers);
        let (parts, alpha) = match (of("NSRGB").as_deref(), of("NSWhite").as_deref(), of("NSCMYK").as_deref()) {
            (Some([r, g, b, rest @ ..]), _, _) => ([*r, *g, *b], rest.first().copied()),
            (_, Some([white, rest @ ..]), _) => ([*white; 3], rest.first().copied()),
            (_, _, Some([c, m, y, k, rest @ ..])) => ([c, m, y].map(|ink| (1.0 - ink) * (1.0 - k)), rest.first().copied()),
            _ => return None,
        };
        Some(Node::Color(parts, alpha.unwrap_or(1.0).clamp(0.0, 1.0), space))
    })
}

struct Binary<'a, 'b> {
    bytes: &'a [u8],
    /// Where the table of places begins, and how wide its numbers are.
    table: usize,
    wide: usize,
    /// How wide the number of an object is.
    reference: usize,
    count: usize,
    /// Whether bytes in it may be a list again. One level of that is enough.
    outer: bool,
    budget: &'b mut Budget,
}

impl<'a, 'b> Binary<'a, 'b> {
    fn read(bytes: &'a [u8], outer: bool, budget: &'b mut Budget) -> Result<Node, String> {
        let end = bytes.len().checked_sub(32).ok_or("the file ends unexpectedly")?;
        let number = |at: usize| big(&bytes[at..at + 8]);
        let mut reader = Self {
            bytes,
            wide: bytes[end + 6] as usize,
            reference: bytes[end + 7] as usize,
            count: number(end + 8),
            table: number(end + 24),
            outer,
            budget,
        };
        reader.object(number(end + 16), 0)
    }

    fn slice(&self, at: usize, length: usize) -> Result<&'a [u8], String> {
        at.checked_add(length).and_then(|end| self.bytes.get(at..end)).ok_or_else(|| "an entry refers to something that is not in the file".to_string())
    }

    fn object(&mut self, id: usize, depth: usize) -> Result<Node, String> {
        if depth > DEPTH {
            return Err("the file has too many nested levels".into());
        }
        self.budget.spend(1)?;
        if id >= self.count || !(1..=8).contains(&self.wide) || !(1..=8).contains(&self.reference) {
            return Err("an entry refers to something that is not in the file".into());
        }
        let place = id.checked_mul(self.wide).and_then(|i| i.checked_add(self.table)).ok_or("an entry refers to something that is not in the file")?;
        let at = big(self.slice(place, self.wide)?);
        let mark = self.slice(at, 1)?[0];
        let (kind, low) = (mark >> 4, (mark & 15) as usize);
        let mut at = at + 1;
        let mut length = low;
        if low == 15 && matches!(kind, 4..=6 | 10 | 12 | 13) {
            let size = 1 << (self.slice(at, 1)?[0] & 3);
            length = big(self.slice(at + 1, size)?);
            at += 1 + size;
        }
        Ok(match kind {
            0 => match low {
                8 => Node::Text("false".into()),
                9 => Node::Text("true".into()),
                _ => Node::Nothing,
            },
            1 if low <= 3 => Node::Text((big(self.slice(at, 1 << low)?) as i64).to_string()),
            2 if low == 2 => Node::Text(f32::from_bits(big(self.slice(at, 4)?) as u32).to_string()),
            2 if low == 3 => Node::Text(f64::from_bits(big(self.slice(at, 8)?) as u64).to_string()),
            4 => {
                let bytes = self.slice(at, length)?;
                if self.outer || !bytes.starts_with(b"bplist") { data(bytes, self.budget) } else { Node::Nothing }
            }
            5 => self.string(String::from_utf8_lossy(self.slice(at, length)?).into_owned())?,
            6 => {
                let units = self.slice(at, length.checked_mul(2).ok_or("an entry refers to something that is not in the file")?)?;
                self.string(char::decode_utf16(units.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]]))).map(|c| c.unwrap_or('\u{fffd}')).collect())?
            }
            10 | 12 => {
                let ids = self.references(at, length)?;
                Node::List(ids.into_iter().map(|id| self.object(id, depth + 1)).collect::<Result<_, _>>()?)
            }
            13 => {
                let names = self.references(at, length)?;
                let values = self.references(at + length * self.reference, length)?;
                let mut entries = Vec::with_capacity(length);
                for (name, value) in names.into_iter().zip(values) {
                    if let Node::Text(name) = self.object(name, depth + 1)? {
                        entries.push((name, self.object(value, depth + 1)?));
                    }
                }
                Node::Map(entries)
            }
            _ => Node::Nothing,
        })
    }

    /// Many objects may point to one long text, so its length counts each time.
    fn string(&mut self, text: String) -> Result<Node, String> {
        self.budget.spend(weight(&text))?;
        Ok(Node::Text(text))
    }

    fn references(&self, at: usize, length: usize) -> Result<Vec<usize>, String> {
        let bytes = self.slice(at, length.checked_mul(self.reference).ok_or("an entry refers to something that is not in the file")?)?;
        Ok(bytes.chunks_exact(self.reference).map(big).collect())
    }
}

fn big(bytes: &[u8]) -> usize {
    bytes.iter().fold(0u64, |n, b| n << 8 | *b as u64) as usize
}
