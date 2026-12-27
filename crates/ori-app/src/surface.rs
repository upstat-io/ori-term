//! Everything others rely on, compared with what it was: what commands, settings and
//! events there are, what they take and tell, what a plugin needs for them, how lists
//! offer them, and what the keys do. Plugins, scripts and people's settings notice every
//! change to `surface.json`. Only the keys differ on a Mac, so one system is enough.

use crate::{bindings, commands, overlay, plugins};
use ori_core::Values;
use serde_json::{Value, json};
use std::fmt::Write;
use std::path::Path;

fn surface() -> Vec<(&'static str, Vec<Value>)> {
    let registry = commands::registry();
    let command = |c: &ori_core::Command<commands::Handler>| {
        let mut told = json!(c);
        let traits = c.handler.traits();
        told["rights"] = json!(plugins::needed(&registry, &traits, &Values::new(), None).collect::<Vec<_>>());
        told["listed"] = json!(overlay::ways(c));
        told["ends"] = json!(traits.ends);
        told
    };
    let key = |b: &bindings::Binding| json!([b.keys(), b.command, b.arguments, b.when.to_string()]);
    vec![
        ("commands", registry.commands().map(|(_, c)| command(c)).collect()),
        ("settings", registry.settings_as_declared().into_iter().map(|s| json!(s)).collect()),
        ("events", registry.events().map(|(_, e)| json!(e)).collect()),
        ("keys", bindings::defaults().iter().map(key).collect()),
    ]
}

/// One thing a line, so that a difference shows what changed.
fn written(surface: &[(&str, Vec<Value>)]) -> String {
    let mut out = String::from("{\n");
    for (at, (name, rows)) in surface.iter().enumerate() {
        let rows: Vec<_> = rows.iter().map(Value::to_string).collect();
        let end = if at + 1 < surface.len() { "," } else { "" };
        writeln!(out, "\"{name}\": [\n{}\n]{end}", rows.join(",\n")).unwrap();
    }
    out + "}\n"
}

#[test]
fn what_others_rely_on_changes_only_on_purpose() {
    let is = written(&surface());
    let same = |text: &str| serde_json::from_str::<Value>(text).ok();
    if same(&is) != same(include_str!("surface.json")) {
        let now = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test/surface.json");
        std::fs::create_dir_all(now.parent().unwrap()).unwrap();
        std::fs::write(&now, is).unwrap();
        panic!("this is not what surface.json says; if it is meant, put {} in its place", now.display());
    }
}
