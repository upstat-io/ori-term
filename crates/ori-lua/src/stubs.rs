//! Type information for editors: the registry as annotations that the Lua
//! language server reads, so that names, arguments and help show while typing.

use ori_core::{Kind, Registry, Schema};
use std::collections::BTreeSet;
use std::fmt::Write;

fn kind(k: &Kind) -> String {
    match k {
        Kind::Bool => "boolean".into(),
        Kind::Integer { .. } => "integer".into(),
        Kind::Number { .. } => "number".into(),
        Kind::Text | Kind::Color | Kind::Path | Kind::Keys => "string".into(),
        Kind::Choice { options } => options.iter().map(|o| format!("{o:?}")).collect::<Vec<_>>().join("|"),
        Kind::List { of } => format!("({})[]", kind(of)),
        Kind::Map { of } => format!("table<string, {}>", kind(of)),
        Kind::Record { fields } => record(fields),
        Kind::Optional { of } => format!("({})?", kind(of)),
        Kind::Any => "any".into(),
    }
}

fn record(schema: &Schema) -> String {
    let field = |f: &ori_core::Field| format!("{}{}: {}", f.name, if f.default.is_some() { "?" } else { "" }, kind(&f.kind));
    format!("{{ {} }}", schema.0.iter().map(field).collect::<Vec<_>>().join(", "))
}

pub fn stubs<H>(registry: &Registry<H>) -> String {
    let mut out = String::from(include_str!("stubs.lua"));
    let mut groups = BTreeSet::new();
    for (_, command) in registry.commands() {
        let parts: Vec<&str> = command.id.split('.').collect();
        for end in 1..parts.len() {
            groups.insert(parts[..end].join("."));
        }
    }
    for g in &groups {
        let _ = writeln!(out, "ori.{g} = {{}}");
    }
    for (_, c) in registry.commands() {
        let _ = write!(out, "\n---{}\n", c.title);
        let fields = &c.arguments.0;
        for f in fields.iter().filter(|f| !f.help.is_empty()) {
            let _ = writeln!(out, "--- * `{}`: {}", f.name, f.help);
        }
        if !fields.is_empty() {
            let optional = if fields.iter().all(|f| f.default.is_some()) { "?" } else { "" };
            let _ = writeln!(out, "---@param arguments{optional} {}", record(&c.arguments));
        }
        let _ = writeln!(out, "---@return any\nfunction ori.{}({}) end", c.id, if fields.is_empty() { "" } else { "arguments" });
    }
    let events: Vec<_> = registry.events().map(|(_, e)| e).collect();
    for e in events {
        let _ = write!(out, "\n---{}\n---@overload fun(event: {:?}, run: fun(payload: {})): fun()\n", e.help, e.id, record(&e.payload));
    }
    out + "function ori.on(event, run) end\n"
}
