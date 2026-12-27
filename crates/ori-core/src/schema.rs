//! Types for arguments, settings and event payloads.
//!
//! Values are JSON, which every front end already speaks. A [`Kind`] says which
//! values are allowed, and carries enough for a settings screen to choose a
//! control for it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fmt;

pub type Values = Map<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "type")]
pub enum Kind {
    Bool,
    Integer { min: i64, max: i64 },
    Number { min: f64, max: f64 },
    Text,
    /// `#rrggbb` or `#rrggbbaa`
    Color,
    Path,
    /// A key chord such as `ctrl+shift+t`.
    Keys,
    Choice { options: Vec<String> },
    List { of: Box<Kind> },
    /// Free-form keys, all with the same kind of value.
    Map { of: Box<Kind> },
    Record { fields: Schema },
    /// Null, or a value of the inner kind.
    Optional { of: Box<Kind> },
    Any,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Invalid {
    /// Where in the value the problem is, such as `font.size`.
    pub path: String,
    pub reason: String,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.path.is_empty() { f.write_str(&self.reason) } else { write!(f, "{}: {}", self.path, self.reason) }
    }
}

impl std::error::Error for Invalid {}

impl Invalid {
    fn new(reason: impl Into<String>) -> Self {
        Self { path: String::new(), reason: reason.into() }
    }

    fn inside(mut self, segment: &str) -> Self {
        self.path = if self.path.is_empty() { segment.into() } else { format!("{segment}.{}", self.path) };
        self
    }
}

impl Kind {
    pub fn choice(options: &[&str]) -> Self {
        Self::Choice { options: options.iter().map(|s| s.to_string()).collect() }
    }

    pub fn optional(self) -> Self {
        Self::Optional { of: Box::new(self) }
    }

    pub fn list(self) -> Self {
        Self::List { of: Box::new(self) }
    }

    /// Checks a value, filling in the defaults of absent record fields.
    pub fn check(&self, value: &mut Value) -> Result<(), Invalid> {
        let ok = match self {
            Self::Any => true,
            Self::Bool => value.is_boolean(),
            Self::Text | Self::Path | Self::Keys => value.is_string(),
            Self::Color => value.as_str().is_some_and(is_color),
            Self::Integer { min, max } => match value.as_i64() {
                Some(n) if (*min..=*max).contains(&n) => true,
                Some(n) => return Err(Invalid::new(format!("value {n} is out of range; use a number from {min} to {max}"))),
                None => false,
            },
            Self::Number { min, max } => match value.as_f64() {
                Some(n) if (*min..=*max).contains(&n) => true,
                Some(n) => return Err(Invalid::new(format!("value {n} is out of range; use a number from {min} to {max}"))),
                None => false,
            },
            Self::Choice { options } => match value.as_str() {
                Some(s) if options.iter().any(|o| o == s) => true,
                _ => return Err(Invalid::new(format!("unknown value {value}; use one of: {}", options.join(", ")))),
            },
            // Lua has one empty table for both.
            Self::List { .. } if value.as_object().is_some_and(Map::is_empty) => {
                *value = Value::Array(Vec::new());
                true
            }
            Self::List { of } => match value.as_array_mut() {
                Some(items) => {
                    for (i, item) in items.iter_mut().enumerate() {
                        of.check(item).map_err(|e| e.inside(&i.to_string()))?;
                    }
                    true
                }
                None => false,
            },
            Self::Map { of } => match value.as_object_mut() {
                Some(entries) => {
                    for (key, entry) in entries {
                        of.check(entry).map_err(|e| e.inside(key))?;
                    }
                    true
                }
                None => false,
            },
            Self::Record { fields } => match value.as_object_mut() {
                Some(values) => return fields.check(values),
                None => false,
            },
            Self::Optional { of } => return if value.is_null() { Ok(()) } else { of.check(value) },
        };
        // Where any text may stand, a password may, and such a message is shown and handed on.
        let any_text = matches!(self, Self::Text | Self::Path | Self::Keys | Self::List { .. } | Self::Map { .. } | Self::Record { .. });
        let told = |kind| if any_text { format!("value must be {kind}") } else { format!("value {value} is the wrong type; needs {kind}") };
        if ok { Ok(()) } else { Err(Invalid::new(told(self.name()))) }
    }

    fn name(&self) -> &'static str {
        match self {
            Self::Bool => "true or false",
            Self::Integer { .. } => "a whole number",
            Self::Number { .. } => "a number",
            Self::Text => "text in quotes",
            Self::Color => "a hex color like \"#1a2b3c\"",
            Self::Path => "a file or folder location",
            Self::Keys => "a shortcut",
            Self::Choice { .. } => "one of the allowed values",
            Self::List { .. } => "a list in square brackets",
            Self::Map { .. } | Self::Record { .. } => "named entries in braces or a section",
            Self::Optional { .. } | Self::Any => "any value",
        }
    }
}

fn is_color(s: &str) -> bool {
    s.strip_prefix('#').is_some_and(|h| matches!(h.len(), 6 | 8) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    /// Absent means the field is required.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    pub help: String,
    /// What the command is called with each word of a choice, in their order, where a
    /// list has a row for each. Of anything else, with each of `values`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ways: Vec<String>,
    /// The few values that have a row, where it is no choice. The others are allowed too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<Value>,
}

/// The arguments of a command, or what an event brings.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Schema(pub Vec<Field>);

impl Schema {
    pub fn required(mut self, name: &str, kind: Kind, help: &str) -> Self {
        self.0.push(Field { name: name.into(), kind, default: None, help: help.into(), ways: Vec::new(), values: Vec::new() });
        self
    }

    pub fn with_default(mut self, name: &str, kind: Kind, default: impl Into<Value>, help: &str) -> Self {
        self.0.push(Field { name: name.into(), kind, default: Some(default.into()), help: help.into(), ways: Vec::new(), values: Vec::new() });
        self
    }

    /// Names the command for each word of its choice.
    pub fn called(mut self, ways: &[&str]) -> Self {
        if let Some(field) = self.0.iter_mut().find(|f| matches!(f.kind, Kind::Choice { .. })) {
            field.ways = ways.iter().map(|w| (*w).into()).collect();
        }
        self
    }

    /// Names the command for some values of the argument that was declared last.
    pub fn named_for<const N: usize>(mut self, rows: [(&str, Value); N]) -> Self {
        if let Some(field) = self.0.last_mut() {
            (field.ways, field.values) = rows.into_iter().map(|(name, value)| (name.to_string(), value)).unzip();
        }
        self
    }

    /// Checks named values: unknown names are refused, so a typo is reported
    /// and not ignored.
    pub fn check(&self, values: &mut Values) -> Result<(), Invalid> {
        if let Some(unknown) = values.keys().find(|k| !self.0.iter().any(|f| f.name == **k)) {
            let known: Vec<_> = self.0.iter().map(|f| f.name.as_str()).collect();
            let known = if known.is_empty() { "none".into() } else { known.join(", ") };
            return Err(Invalid::new(format!("unknown name; use one of: {known}")).inside(unknown));
        }
        for field in &self.0 {
            match (values.get_mut(&field.name), &field.default) {
                (Some(value), _) => field.kind.check(value).map_err(|e| e.inside(&field.name))?,
                (None, Some(default)) => drop(values.insert(field.name.clone(), default.clone())),
                (None, None) => return Err(Invalid::new("required but missing").inside(&field.name)),
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn check(schema: &Schema, value: Value) -> Result<Value, String> {
        let Value::Object(mut values) = value else { panic!("not a table") };
        schema.check(&mut values).map(|()| values.into()).map_err(|e| e.to_string())
    }

    #[test]
    fn defaults_fill_in_and_errors_name_the_place() {
        let font = Schema::default().with_default("size", Kind::Number { min: 4.0, max: 144.0 }, 12, "").required("family", Kind::Text, "");
        let schema = Schema::default().required("font", Kind::Record { fields: font }, "").with_default("tags", Kind::Text.list(), json!([]), "");
        assert_eq!(check(&schema, json!({"font": {"family": "Mono"}})), Ok(json!({"font": {"family": "Mono", "size": 12}, "tags": []})));
        for (value, error) in [
            (json!({}), "font: required but missing"),
            (json!({"font": {"family": 3}}), "font.family: value must be text in quotes"),
            (json!({"font": {"family": "a"}, "tags": {"a": 1}}), "tags: value must be a list in square brackets"),
            (json!({"font": {"family": "a", "size": true}}), "font.size: value true is the wrong type; needs a number"),
            (json!({"font": {"family": "a", "size": 1}}), "font.size: value 1 is out of range; use a number from 4 to 144"),
            (json!({"font": {"family": "a"}, "tags": ["a", 1]}), "tags.1: value must be text in quotes"),
            (json!({"font": {"family": "a"}, "tag": 1}), "tag: unknown name; use one of: font, tags"),
        ] {
            assert_eq!(check(&schema, value), Err(error.to_string()));
        }
    }

    #[test]
    fn names_for_some_values_can_be_declared_as_data_and_leave_the_others_allowed() {
        let schema = Schema::default().with_default("by", Kind::Integer { min: -9, max: 9 }, 1, "").named_for([("Next", json!(1)), ("Previous", json!(-1))]);
        let told = json!([{ "name": "by", "kind": { "type": "integer", "min": -9, "max": 9 }, "default": 1, "help": "", "ways": ["Next", "Previous"], "values": [1, -1] }]);
        assert_eq!(serde_json::to_value(&schema).unwrap(), told);
        assert_eq!(serde_json::from_value::<Schema>(told).unwrap(), schema);
        assert_eq!(check(&schema, json!({ "by": 3 })), Ok(json!({ "by": 3 })));
    }

    #[test]
    fn choices_colours_and_optionals() {
        let good = |k: &Kind, v: Value| k.check(&mut v.clone()).is_ok();
        assert!(good(&Kind::Color, json!("#1e2030")) && !good(&Kind::Color, json!("red")) && !good(&Kind::Color, json!("#12345")));
        let side = Kind::choice(&["left", "right"]);
        assert!(good(&side, json!("left")) && !good(&side, json!("up")) && !good(&side, Value::Null));
        assert!(good(&side.optional(), Value::Null));
    }
}
