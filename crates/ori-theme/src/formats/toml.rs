//! TOML.

use super::Node;
use toml::de::{DeTable, DeValue};

pub fn read(text: &str) -> Result<Node, String> {
    let table = DeTable::parse(text).map_err(|e| {
        let line = e.span().map(|s| text.as_bytes()[..s.start.min(text.len())].iter().filter(|b| **b == b'\n').count() + 1);
        let what = e.message();
        line.map_or(what.into(), |line| format!("{what} on line {line}"))
    })?;
    Ok(from_table(table.get_ref()))
}

fn from_table(table: &DeTable) -> Node {
    Node::Map(table.iter().map(|(key, value)| (key.get_ref().to_string(), node(value.get_ref()))).collect())
}

fn node(value: &DeValue) -> Node {
    match value {
        DeValue::String(text) => Node::Text(text.to_string()),
        DeValue::Integer(number) => Node::Text(number.to_string()),
        DeValue::Float(number) => Node::Text(number.to_string()),
        DeValue::Boolean(yes) => Node::Text(yes.to_string()),
        DeValue::Datetime(_) => Node::Nothing,
        DeValue::Array(items) => Node::List(items.iter().map(|i| node(i.get_ref())).collect()),
        DeValue::Table(table) => from_table(table),
    }
}
