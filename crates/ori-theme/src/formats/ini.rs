//! Lines of `name = value`, in sections or without: the settings of most terminals
//! on Linux, exports of the Windows registry, dconf's dumps and plain shell variables.

use super::{Budget, Node};

pub fn read(text: &str) -> Result<Node, String> {
    let mut budget = Budget::default();
    let mut top = Vec::new();
    // The sections that are open, each inside the one before: `[[name]]` is one
    // level below `[name]`.
    let mut open: Vec<(String, Vec<(String, Node)>)> = Vec::new();
    let mut found = false;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(['#', ';', '!']) || line.starts_with("//") {
            continue;
        }
        budget.spend(1)?;
        if let Some((level, name)) = section(line) {
            close(&mut top, &mut open, level - 1);
            open.push((name, Vec::new()));
            continue;
        }
        let Some((name, value)) = assignment(line).or_else(|| portable(line)) else { continue };
        found = true;
        // Ghostty: `palette = 3=#f0c000`
        let (name, value) = match value.split_once('=') {
            Some((number, color)) if name == "palette" => match index(number.trim()) {
                Some(i) => (format!("palette.{i}"), color.trim()),
                None => continue,
            },
            _ => (name.to_string(), value),
        };
        let node = dword(value).unwrap_or_else(|| Node::Text(unquote(value).to_string()));
        open.last_mut().map_or(&mut top, |(_, entries)| entries).push((name, node));
    }
    close(&mut top, &mut open, 0);
    if found { Ok(Node::Map(top)) } else { Err("the file has no lines with a name, an equals sign, and a value".into()) }
}

fn close(top: &mut Vec<(String, Node)>, open: &mut Vec<(String, Vec<(String, Node)>)>, level: usize) {
    while open.len() > level {
        if let Some((name, entries)) = open.pop() {
            open.last_mut().map_or(&mut *top, |(_, outer)| outer).push((name, Node::Map(entries)));
        }
    }
}

fn section(line: &str) -> Option<(usize, String)> {
    let level = line.bytes().take_while(|b| *b == b'[').count().min(super::DEPTH);
    let name = &line.get(level..line.rfind(']')?)?;
    // A list on a line of its own is no heading.
    if level == 0 || line[line.find(']')?..].contains('=') || name.contains('"') {
        return None;
    }
    let name = name.trim_end_matches(']').trim();
    // The registry has whole paths, and escapes the names that PuTTY gave its sessions.
    match name.strip_prefix("HKEY_") {
        Some(path) => Some((level, percent(path.rsplit('\\').next()?))),
        None => Some((level, name.to_string())),
    }
}

fn assignment(line: &str) -> Option<(&str, &str)> {
    let line = line.strip_prefix("export ").unwrap_or(line);
    let (name, value) = match line.strip_prefix('"') {
        Some(rest) => {
            let (name, rest) = rest.split_once('"')?;
            (name, rest.trim_start().strip_prefix('=')?)
        }
        // Java's property files, which Termux has, allow either.
        None => line.split_once('=').or_else(|| line.split_once(':'))?,
    };
    let name = name.trim();
    // Spaces occur in names, but such a line is more likely code.
    (!name.is_empty() && name.matches(' ').count() < 3).then_some((name, value.trim()))
}

/// KiTTY without a registry writes `Colour0\248,248,242\`.
fn portable(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.strip_suffix('\\')?.split_once('\\')?;
    name.starts_with("Colour").then_some((name, value))
}

fn index(number: &str) -> Option<u8> {
    let radix = |digits, radix| u8::from_str_radix(digits, radix).ok();
    match number.get(..2) {
        Some("0x") => radix(&number[2..], 16),
        Some("0o") => radix(&number[2..], 8),
        Some("0b") => radix(&number[2..], 2),
        _ => radix(number, 10),
    }
}

/// Windows stores colours as numbers with red in the lowest byte.
fn dword(value: &str) -> Option<Node> {
    let number = u32::from_str_radix(value.strip_prefix("dword:")?, 16).ok()?;
    let [r, g, b, _] = number.to_le_bytes();
    Some(Node::Text(format!("#{r:02x}{g:02x}{b:02x}")))
}

/// The value without its quotes, or without the comment behind it.
pub fn unquote(value: &str) -> &str {
    if let Some(quote @ ('"' | '\'')) = value.chars().next()
        && let Some(end) = value[1..].find(quote)
    {
        return &value[1..=end];
    }
    let comment = value.match_indices(['#', ';']).find(|(i, _)| {
        let before = value[..*i].chars().next_back();
        let after = value[i + 1..].chars().next();
        before.is_some_and(char::is_whitespace) && after.is_none_or(char::is_whitespace)
    });
    value[..comment.map_or(value.len(), |(i, _)| i)].trim_end()
}

fn percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::with_capacity(bytes.len()), 0);
    while i < bytes.len() {
        let code = (bytes[i] == b'%').then(|| text.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}
