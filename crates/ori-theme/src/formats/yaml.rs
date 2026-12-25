//! YAML. Scalars stay as they are written: `090300` is a colour here, though a
//! number to YAML.

use super::{Budget, DEPTH, Node};
use saphyr_parser::{Event, Parser};
use std::collections::HashMap;

pub fn read(text: &str) -> Result<Node, String> {
    let mut reader = Reader { parser: Parser::new_from_str(text), anchors: HashMap::new(), budget: Budget::default() };
    loop {
        match reader.next()? {
            // Of several documents the first is the theme.
            Event::DocumentStart(_) => {
                let event = reader.next()?;
                return reader.node(event, 0);
            }
            Event::StreamEnd => return Ok(Node::Nothing),
            _ => {}
        }
    }
}

struct Reader<'a, I: saphyr_parser::Input> {
    parser: Parser<'a, I>,
    /// What a file named with `&`, for its uses with `*`.
    anchors: HashMap<usize, Node>,
    budget: Budget,
}

impl<'a, I: saphyr_parser::Input> Reader<'a, I> {
    fn next(&mut self) -> Result<Event<'a>, String> {
        match self.parser.next_event() {
            Some(Ok((event, _))) => Ok(event),
            Some(Err(e)) => Err(format!("{} on line {}", e.info(), e.marker().line())),
            None => Err("the file ends unexpectedly".into()),
        }
    }

    fn node(&mut self, event: Event<'a>, depth: usize) -> Result<Node, String> {
        if depth > DEPTH {
            return Err("the file has too many nested levels".into());
        }
        self.budget.spend(1)?;
        let (node, anchor) = match event {
            Event::Scalar(text, _, anchor, _) => (Node::Text(text.into_owned()), anchor),
            Event::Alias(anchor) => {
                let node = self.anchors.get(&anchor).ok_or("an entry refers to itself")?;
                return self.budget.copy(node);
            }
            Event::SequenceStart(anchor, _) => {
                let mut items = Vec::new();
                loop {
                    match self.next()? {
                        Event::SequenceEnd => break,
                        event => items.push(self.node(event, depth + 1)?),
                    }
                }
                (Node::List(items), anchor)
            }
            Event::MappingStart(anchor, _) => (self.map(depth)?, anchor),
            _ => return Err("the file ends unexpectedly".into()),
        };
        if anchor > 0 {
            let copy = self.budget.copy(&node)?;
            self.anchors.insert(anchor, copy);
        }
        Ok(node)
    }

    fn map(&mut self, depth: usize) -> Result<Node, String> {
        let (mut merged, mut entries) = (Vec::new(), Vec::new());
        loop {
            let key = match self.next()? {
                Event::MappingEnd => break,
                event => self.node(event, depth + 1)?,
            };
            let event = self.next()?;
            let value = self.node(event, depth + 1)?;
            match (key, value) {
                (Node::Text(key), Node::Map(inner)) if key == "<<" => merged.extend(inner),
                (Node::Text(key), value) => entries.push((key, value)),
                _ => {}
            }
        }
        // What the map itself says comes later and so wins.
        merged.append(&mut entries);
        Ok(Node::Map(merged))
    }
}
