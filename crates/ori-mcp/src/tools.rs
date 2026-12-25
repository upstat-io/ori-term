//! The terminal's commands as tools, and what they gave as content.

use ori_core::{Effect, Field, Kind, Schema};
use serde::Deserialize;
use serde_json::{Map, Value, json};

/// A command as the terminal describes it.
#[derive(Debug, Deserialize)]
pub struct Command {
    pub id: String,
    pub title: String,
    pub effect: Effect,
    pub arguments: Schema,
}

impl Command {
    /// Clients take no dots in the name of a tool.
    pub fn name(&self) -> String {
        self.id.replace('.', "_")
    }

    pub fn has(&self, argument: &str) -> bool {
        self.arguments.0.iter().any(|f| f.name == argument)
    }

    pub fn tool(&self) -> Value {
        let mut schema = table(&self.arguments);
        if !self.has(WINDOW) {
            schema["properties"][WINDOW] = json!({ "type": "integer", "description": "ID of the pane or tab. Defaults to the most recently used one." });
        }
        json!({
            "name": self.name(),
            "title": self.title,
            "description": self.title,
            "inputSchema": schema,
            "annotations": {
                "readOnlyHint": self.effect == Effect::Reads,
                "destructiveHint": self.effect == Effect::Risks,
                // What runs in a terminal may reach anything.
                "openWorldHint": self.effect == Effect::Risks,
            },
        })
    }
}

/// Says to every command which window it is for.
pub const WINDOW: &str = "window";

fn table(fields: &Schema) -> Value {
    let properties: Map<String, Value> = fields.0.iter().map(|f| (f.name.clone(), property(f))).collect();
    let required: Vec<_> = fields.0.iter().filter(|f| f.default.is_none()).map(|f| &f.name).collect();
    // Some models are refused an empty list here.
    let mut out = json!({ "type": "object", "properties": properties, "additionalProperties": false });
    if !required.is_empty() {
        out["required"] = json!(required);
    }
    out
}

fn property(field: &Field) -> Value {
    let mut out = shape(&field.kind);
    out["description"] = json!(field.help);
    if let Some(default) = field.default.as_ref().filter(|d| !d.is_null()) {
        out["default"] = default.clone();
    }
    out
}

fn shape(kind: &Kind) -> Value {
    match kind {
        Kind::Bool => json!({ "type": "boolean" }),
        Kind::Integer { min, max } => json!({ "type": "integer", "minimum": min, "maximum": max }),
        Kind::Number { min, max } => json!({ "type": "number", "minimum": min, "maximum": max }),
        Kind::Text | Kind::Path | Kind::Keys => json!({ "type": "string" }),
        Kind::Color => json!({ "type": "string", "pattern": "^#([0-9a-fA-F]{6}|[0-9a-fA-F]{8})$" }),
        Kind::Choice { options } => json!({ "type": "string", "enum": options }),
        Kind::List { of } => json!({ "type": "array", "items": shape(of) }),
        Kind::Map { of } => json!({ "type": "object", "additionalProperties": shape(of) }),
        Kind::Record { fields } => table(fields),
        // Leaving it out means the same as null.
        Kind::Optional { of } => shape(of),
        Kind::Any => json!({}),
    }
}

/// What a command gave, for a model to read. Rows of text stay as they are on the
/// screen. A picture comes with words, since some clients drop it without a word.
pub fn content(value: Value) -> Vec<Value> {
    let text = |text: String| json!({ "type": "text", "text": text });
    match value {
        Value::Null => vec![text("Done.".into())],
        Value::String(whole) => vec![text(whole)],
        Value::Array(rows) if !rows.is_empty() && rows.iter().all(Value::is_string) => {
            vec![text(rows.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))]
        }
        Value::Object(mut fields) if fields.get("png").is_some_and(Value::is_string) => {
            let picture = fields.remove("png");
            vec![text(format!("Image attached ({})", Value::Object(fields))), json!({ "type": "image", "mimeType": "image/png", "data": picture })]
        }
        other => vec![text(other.to_string())],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_says_what_it_takes_and_what_it_may_do() {
        let arguments = Schema::default()
            .required("keys", Kind::Keys, "Which")
            .with_default("pane", Kind::Integer { min: 0, max: 9 }.optional(), Value::Null, "Where")
            .with_default("mods", Kind::choice(&["ctrl"]).list(), json!([]), "Held");
        let tool = Command { id: "input.key".into(), title: "Press a key".into(), effect: Effect::Risks, arguments }.tool();
        assert_eq!(tool["name"], "input_key");
        assert_eq!(tool["annotations"], json!({ "readOnlyHint": false, "destructiveHint": true, "openWorldHint": true }));
        let schema = &tool["inputSchema"];
        assert_eq!(schema["required"], json!(["keys"]));
        assert_eq!(schema["properties"]["pane"], json!({ "type": "integer", "minimum": 0, "maximum": 9, "description": "Where" }));
        assert_eq!(schema["properties"]["mods"], json!({ "type": "array", "items": { "type": "string", "enum": ["ctrl"] }, "default": [], "description": "Held" }));
        assert_eq!(schema["properties"][WINDOW]["type"], "integer");
    }

    #[test]
    fn a_screen_is_given_as_it_stands_and_a_picture_with_words() {
        let rows = json!(["<a href=\"x\">&amp;</a>", "", "  漢字 $(x)"]);
        assert_eq!(content(rows), [json!({ "type": "text", "text": "<a href=\"x\">&amp;</a>\n\n  漢字 $(x)" })]);
        let shown = content(json!({ "width": 8, "height": 4, "png": "AAAA" }));
        assert_eq!(shown[0]["text"], "Image attached ({\"height\":4,\"width\":8})");
        assert_eq!(shown[1], json!({ "type": "image", "mimeType": "image/png", "data": "AAAA" }));
        assert_eq!(content(json!([]))[0]["text"], "[]");
    }
}
