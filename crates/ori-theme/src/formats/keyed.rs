//! Lines of a name and a value without `=`: kitty's settings and X's resources. And
//! the escape sequences that set colours, bare or in the scripts that print them.

use super::ini::unquote;
use super::{Budget, Node, weight};
use std::collections::HashMap;

/// kitty: `color0 #000000`
pub fn spaced(text: &str) -> Result<Node, String> {
    let mut budget = Budget::default();
    let mut entries = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        if let Some((name, value)) = line.split_once(char::is_whitespace) {
            budget.spend(1)?;
            entries.push((name.to_string(), Node::Text(unquote(value.trim()).to_string())));
        }
    }
    Ok(Node::Map(entries))
}

/// X: `URxvt*color0: base03`, where `#define base03 #002b36` came before.
pub fn resources(text: &str) -> Result<Node, String> {
    let mut budget = Budget::default();
    let mut defined: HashMap<&str, &str> = HashMap::new();
    // By program. What is for all of them has no name.
    let mut programs: Vec<(&str, Vec<(&str, &str)>)> = vec![("", Vec::new())];
    let mut entries = Vec::new();
    let mut constants = Vec::new();
    for line in text.lines().map(str::trim) {
        budget.spend(1)?;
        if let Some(rest) = line.strip_prefix('#') {
            let mut words = rest.trim_start().splitn(3, char::is_whitespace);
            match (words.next(), words.next(), words.next()) {
                (Some("define"), Some(name), Some(value)) => {
                    let value = value.trim();
                    defined.insert(name, value);
                    constants.push((name.to_string(), Node::Text(value.to_string())));
                }
                (Some("include"), Some(file), _) => entries.push(("include".into(), Node::Text(unquote(file).to_string()))),
                _ => {}
            }
            continue;
        }
        let Some((name, value)) = line.split_once(':').filter(|_| !line.starts_with('!')) else { continue };
        let name = name.trim();
        let (before, last) = name.rfind(['.', '*']).map_or(("", name), |i| (&name[..i], &name[i + 1..]));
        let program = before.split(['.', '*']).next().unwrap_or_default();
        let mut value = value.trim();
        // A name may stand for another. Eight steps are more than anyone writes.
        for _ in 0..8 {
            match defined.get(value) {
                Some(next) => value = next,
                None => break,
            }
            budget.spend(weight(value))?;
        }
        match programs.iter().position(|(p, _)| *p == program) {
            Some(i) => programs[i].1.push((last, value)),
            // Few programs are terminals; a file that names hundreds is made to be slow.
            None if programs.len() < 100 => programs.push((program, vec![(last, value)])),
            None => {}
        }
    }
    // Some files hold definitions only, for others to use.
    if programs.iter().all(|(_, found)| found.is_empty()) {
        entries.append(&mut constants);
    }
    let common = programs.remove(0).1;
    let colors = |found: &[(&str, &str)]| found.iter().filter(|(name, _)| name.starts_with("color") || name.ends_with("ground")).count();
    let best = programs.iter().max_by_key(|(_, found)| colors(found));
    let own = best.map(|(_, found)| found.as_slice()).unwrap_or_default();
    entries.extend(common.iter().chain(own).map(|(name, value)| (name.to_string(), Node::Text(value.to_string()))));
    // xterm has a switch for the colour of bold text. rxvt has none and always shows it.
    if best.is_some_and(|(program, _)| program.to_ascii_lowercase().contains("rxvt")) {
        entries.push(("colorBDMode".into(), Node::Text("true".into())));
    }
    Ok(Node::Map(entries))
}

/// `ESC ] 4 ; 1 ; #ff0000 BEL`, the same as `\033]4;1;#ff0000\007` in a script, the
/// `ESC ] P 1 ff0000` of Linux and iTerm2, and the calls in base16's scripts.
pub fn sequences(text: &str) -> Result<Node, String> {
    let mut entries: Vec<(String, Node)> = Vec::new();
    let mut set = |name: &str, value: &str| {
        if value.len() <= 40 && value.contains(|c: char| c.is_ascii_hexdigit()) {
            entries.push((name.to_string(), Node::Text(value.to_string())));
        }
    };
    let mut budget = Budget::default();
    for (at, _) in text.match_indices(']') {
        budget.spend(1)?;
        let rest = &text[at + 1..];
        if let Some(rest) = rest.strip_prefix('P') {
            if let (Some(what), Some(value)) = (rest.get(..1), rest.get(1..7)) {
                let name = match what {
                    "g" => "foreground",
                    "h" => "background",
                    "j" => "selectionbackground",
                    "k" => "selectionforeground",
                    "l" => "cursor",
                    "m" => "cursortext",
                    digit => &u8::from_str_radix(digit, 16).map(|i| i.to_string()).unwrap_or_default(),
                };
                set(name, value);
            }
            continue;
        }
        // To the end of the sequence, or of what can be one.
        let body = &rest[..rest.find([']', '\x1b', '\x07', '\\', '"', '\'', '\n']).unwrap_or(rest.len())];
        if !body.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let mut parts = body.split(';');
        let number = parts.next().unwrap_or_default();
        if number == "4" {
            while let (Some(index), Some(value)) = (parts.next(), parts.next()) {
                budget.spend(1)?;
                set(index, value);
            }
        } else if let Ok(first) = number.parse::<u8>() {
            // Several values belong to numbers that follow each other.
            for (number, value) in (u32::from(first)..).zip(parts).take(10) {
                match number {
                    10 => set("foreground", value),
                    11 => set("background", value),
                    12 => set("cursor", value),
                    17 => set("selectionbackground", value),
                    19 => set("selectionforeground", value),
                    _ => {}
                }
            }
        }
    }
    for line in text.lines().map(str::trim) {
        budget.spend(1)?;
        if let Some((index, value)) = line.strip_prefix("put_template ").and_then(|l| l.trim_start().split_once(char::is_whitespace)) {
            set(index, unquote(value.trim()));
        } else if let Some((name, value)) = line.strip_prefix("color").and_then(|l| l.split_once('=')) {
            // Base16 counts `color00` to `color21`.
            let name = name.trim_start_matches('_');
            set(&name.parse::<u8>().map_or(name.to_string(), |i| i.to_string()), unquote(value));
        }
    }
    if entries.is_empty() { Err("file is a shell script, but does not set any colors with escape sequences".into()) } else { Ok(Node::Map(entries)) }
}
