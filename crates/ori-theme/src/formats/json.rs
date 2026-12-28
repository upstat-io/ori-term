//! JSON as people write it: with comments, trailing commas and names without quotes.
//! The object literals of JavaScript and of Rust (RON) differ little from that, so
//! Hyper's themes, which are scripts, are read as data too. Nothing in them is run:
//! constants are looked up, and what would need computing is left out.

use super::{Budget, DEPTH, Node};
use std::collections::HashMap;

pub fn read(text: &str) -> Result<Node, String> {
    let mut reader = Reader { text, at: 0, script: false, names: HashMap::new(), budget: Budget::default(), work: text.len() * 8 + 1000 };
    reader.space();
    if matches!(reader.peek(), Some(b'{' | b'[' | b'(')) {
        let node = reader.value(0)?;
        reader.space();
        // A scheme copied out of a longer file brings its comma along.
        while matches!(reader.peek(), Some(b',' | b';')) {
            reader.at += 1;
            reader.space();
        }
        return if reader.at == text.len() { Ok(node) } else { Err(reader.problem("there is extra text after the end of the file")) };
    }
    if ["module.exports", "exports.", "export "].iter().any(|word| text.contains(word)) {
        reader.script = true;
        return reader.script();
    }
    Err("a JSON file must start with a curly or square bracket".into())
}

struct Reader<'a> {
    text: &'a str,
    at: usize,
    script: bool,
    /// The constants of a script.
    names: HashMap<&'a str, Node>,
    budget: Budget,
    /// How much of a script may still be read a second time.
    work: usize,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn rest(&self) -> &'a [u8] {
        &self.text.as_bytes()[self.at.min(self.text.len())..]
    }

    fn problem(&self, what: &str) -> String {
        // A script goes on after a mistake, and nobody sees the line. Counting to it each time
        // would take the square of the file's length.
        if self.script {
            return what.to_string();
        }
        let line = self.text.as_bytes()[..self.at.min(self.text.len())].iter().filter(|b| **b == b'\n').count() + 1;
        format!("{what} on line {line}")
    }

    /// Past white space and comments.
    fn space(&mut self) {
        loop {
            let rest = self.rest();
            self.at += rest.iter().take_while(|b| b.is_ascii_whitespace()).count();
            let rest = self.rest();
            if rest.starts_with(b"//") {
                self.at += rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
            } else if rest.starts_with(b"/*") {
                self.at += rest.windows(2).skip(2).position(|w| w == b"*/").map_or(rest.len(), |i| i + 4);
            } else {
                return;
            }
        }
    }

    fn word(&mut self) -> &'a str {
        let count = self.rest().iter().take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$' | b'-' | b'.' | b'+') || **b >= 0x80).count();
        let start = self.at;
        self.at += count;
        // Bytes past ASCII are taken whole, so this never cuts a character.
        &self.text[start..self.at]
    }

    fn value(&mut self, depth: usize) -> Result<Node, String> {
        if depth > DEPTH {
            return Err(self.problem("the file has too many nested levels"));
        }
        self.budget.spend(1)?;
        self.space();
        match self.peek() {
            Some(b'{') => self.object(b'}', depth),
            Some(b'(') if !self.script => self.object(b')', depth),
            Some(b'[') => self.list(depth),
            Some(b'"' | b'\'' | b'`') => self.string().map(Node::Text),
            Some(_) if self.script => self.expression(),
            Some(_) => {
                let word = self.word();
                // `Some(…)` and named structures in Rust's notation.
                if !word.is_empty() && self.peek() == Some(b'(') {
                    return self.object(b')', depth);
                }
                if word.is_empty() { Err(self.problem("an entry has no value")) } else { Ok(Node::Text(word.to_string())) }
            }
            None => Err(self.problem("the file ends unexpectedly")),
        }
    }

    fn list(&mut self, depth: usize) -> Result<Node, String> {
        self.at += 1;
        let mut items = Vec::new();
        loop {
            self.space();
            match self.peek() {
                Some(b']') => {
                    self.at += 1;
                    return Ok(Node::List(items));
                }
                Some(b',') => self.at += 1,
                _ => {
                    items.push(self.value(depth + 1)?);
                    self.pass()?;
                }
            }
        }
    }

    fn object(&mut self, close: u8, depth: usize) -> Result<Node, String> {
        self.at += 1;
        let mut entries = Vec::new();
        loop {
            self.space();
            let name = match self.peek() {
                Some(b) if b == close => {
                    self.at += 1;
                    return Ok(Node::Map(entries));
                }
                Some(b',') => {
                    self.at += 1;
                    continue;
                }
                Some(b'"' | b'\'') => self.string()?,
                Some(b'.') if self.rest().starts_with(b"...") => {
                    self.pass()?;
                    continue;
                }
                Some(b'[') if self.script => {
                    self.pass()?;
                    continue;
                }
                _ => self.word().to_string(),
            };
            if name.is_empty() {
                return Err(self.problem("an entry has no name"));
            }
            self.space();
            let value = match self.peek() {
                Some(b':') => {
                    self.at += 1;
                    let value = self.value(depth + 1)?;
                    self.pass()?;
                    value
                }
                // `{ red }` is short for `{ red: red }`.
                Some(b) if self.script && (b == b',' || b == close) => match self.names.get(name.as_str()) {
                    Some(node) => self.budget.copy(node)?,
                    None => Node::Nothing,
                },
                _ => return Err(self.problem("a colon is missing")),
            };
            entries.push((name, value));
        }
    }

    /// Past what is left of an entry.
    fn pass(&mut self) -> Result<(), String> {
        self.space();
        if !self.script {
            return match self.peek() {
                Some(b',' | b'}' | b']' | b')' | b'"' | b'\'') => Ok(()),
                Some(b) if b.is_ascii_alphabetic() || b == b'_' => Ok(()),
                Some(b'{' | b'[') => Ok(()),
                _ => Err(self.problem("a comma is missing")),
            };
        }
        let mut open = 0usize;
        loop {
            self.space();
            match self.peek() {
                None => return Err(self.problem("the file ends unexpectedly")),
                Some(b',') if open == 0 => return Ok(()),
                Some(b'}' | b']' | b')') if open == 0 => return Ok(()),
                Some(b'}' | b']' | b')') => open -= 1,
                Some(b'{' | b'[' | b'(') => open += 1,
                Some(b'"' | b'\'' | b'`') => {
                    self.string()?;
                    continue;
                }
                Some(_) => {}
            }
            self.at += 1;
        }
    }

    fn string(&mut self) -> Result<String, String> {
        let quote = self.peek().unwrap_or_default();
        let (start, mut out) = (self.at + 1, Vec::new());
        self.at = start;
        loop {
            let byte = self.peek().ok_or_else(|| "quoted text is not closed".to_string())?;
            self.at += 1;
            match byte {
                b if b == quote => return Ok(String::from_utf8_lossy(&out).into_owned()),
                b'\\' => {
                    let escaped = self.peek().ok_or_else(|| "quoted text is not closed".to_string())?;
                    self.at += 1;
                    match escaped {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'u' => {
                            let code = self.rest().get(..4).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u32::from_str_radix(h, 16).ok());
                            self.at += if code.is_some() { 4 } else { 0 };
                            let c = code.and_then(char::from_u32).unwrap_or('\u{fffd}');
                            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
    }

    /// Of something to be computed, the name or number at its end: with
    /// `config.background || background` that is what the theme itself brings.
    fn expression(&mut self) -> Result<Node, String> {
        let mut last = "";
        loop {
            self.space();
            match self.peek() {
                None | Some(b',' | b'}' | b']' | b')' | b';') => break,
                Some(b'(' | b'{' | b'[' | b'"' | b'\'' | b'`') => return Ok(Node::Nothing),
                Some(_) => {
                    let word = self.word();
                    if word.is_empty() {
                        self.at += 1;
                    } else {
                        last = word;
                    }
                }
            }
        }
        match self.names.get(last) {
            Some(node) => self.budget.copy(node),
            None if last.starts_with(|c: char| c.is_ascii_digit()) => Ok(Node::Text(last.to_string())),
            None => Ok(Node::Nothing),
        }
    }

    /// All objects of a script, one after the other.
    fn script(&mut self) -> Result<Node, String> {
        let mut found = Vec::new();
        loop {
            self.space();
            let start = self.at;
            match self.peek() {
                None => return Ok(Node::List(found)),
                Some(b'"' | b'\'' | b'`') => {
                    if self.string().is_err() {
                        return Ok(Node::List(found));
                    }
                }
                Some(b'{') => match self.object(b'}', 0) {
                    Ok(node) => found.push(node),
                    Err(_) => self.back(start)?,
                },
                Some(_) => {
                    let word = self.word();
                    if matches!(word, "const" | "let" | "var") {
                        self.constant(&mut found)?;
                    } else if word.is_empty() {
                        self.at += 1;
                    }
                }
            }
        }
    }

    /// A bracket that opens no object is read again from inside, and a script may be
    /// written so that this never ends.
    fn back(&mut self, start: usize) -> Result<(), String> {
        self.work = self.work.checked_sub(self.at - start).ok_or("file is too complex to read")?;
        self.at = start + 1;
        Ok(())
    }

    fn constant(&mut self, found: &mut Vec<Node>) -> Result<(), String> {
        self.space();
        let name = self.word();
        self.space();
        if name.is_empty() || self.peek() != Some(b'=') {
            return Ok(());
        }
        self.at += 1;
        self.space();
        let start = self.at;
        if !matches!(self.peek(), Some(b'"' | b'\'' | b'`' | b'{' | b'[')) {
            return Ok(());
        }
        match self.value(0) {
            Ok(node) => {
                if let (Node::Map(_), Ok(copy)) = (&node, self.budget.copy(&node)) {
                    found.push(copy);
                }
                self.names.entry(name).or_insert(node);
            }
            Err(_) => self.back(start)?,
        }
        Ok(())
    }
}
