//! Writes a scheme in the format of `assets/themes`.

use crate::color::{Rgb, hex};
use crate::derive::derive;
use crate::scheme::{Scheme, Shade};
use serde_json::{Value, json};
use std::fmt::Write;

/// The scheme with chrome colours made to fit it. Only names that a scheme needs are
/// always there; `variant`, `author`, `extras` and the like come when it has them.
pub fn export(scheme: &Scheme) -> String {
    let mut chrome = derive(scheme);
    write(scheme, chrome.named().map(|(name, rgb)| (name, *rgb)).to_vec())
}

/// The scheme with only the chrome colours that were set, so that the others go on
/// following the scheme.
pub fn export_set(scheme: &Scheme) -> String {
    let mut chrome = derive(scheme);
    write(scheme, chrome.named().into_iter().filter(|(name, _)| scheme.chrome.contains_key(*name)).map(|(name, rgb)| (name, *rgb)).collect())
}

fn write(scheme: &Scheme, chrome: Vec<(&str, Rgb)>) -> String {
    let mut top: Vec<(&str, Value)> = vec![("name", scheme.name.as_str().into())];
    if let Some(author) = &scheme.author {
        top.push(("author", author.as_str().into()));
    }
    top.push(("variant", if scheme.shade == Shade::Light { "light" } else { "dark" }.into()));

    let color = |rgb: Rgb| Value::String(hex(rgb));
    let chrome: Vec<_> = chrome.into_iter().map(|(name, rgb)| (name, color(rgb))).collect();

    let mut terminal = vec![("foreground", color(scheme.foreground)), ("background", color(scheme.background)), ("cursor", color(scheme.cursor))];
    terminal.extend(scheme.cursor_text.map(|c| ("cursor_text", color(c))));
    terminal.push(("selection_background", color(scheme.selection_background)));
    terminal.extend(scheme.selection_foreground.map(|c| ("selection_foreground", color(c))));
    terminal.push(("palette", scheme.palette.iter().map(|c| color(*c)).collect()));
    for (name, colors) in [("indexed", &scheme.indexed), ("dim", &scheme.dim)] {
        if !colors.is_empty() {
            terminal.push((name, colors.iter().map(|(i, c)| (i.to_string(), color(*c))).collect()));
        }
    }
    terminal.extend(scheme.opacity.map(|o| ("opacity", json!((o * 1000.0).round() / 1000.0))));
    if !scheme.extras.is_empty() {
        terminal.push(("extras", scheme.extras.iter().map(|(name, c)| (name.clone(), color(*c))).collect()));
    }

    // By hand, since the order of the names is for people.
    let mut out = String::from("{\n");
    for (name, value) in top {
        let _ = writeln!(out, "  \"{name}\": {value},");
    }
    for (name, group, end) in [("chrome", &chrome[..], ","), ("terminal", &terminal[..], "")] {
        if group.is_empty() {
            continue;
        }
        let lines: Vec<String> = group.iter().map(|(name, value)| format!("    \"{name}\": {value}")).collect();
        let _ = writeln!(out, "  \"{name}\": {{\n{}\n  }}{end}", lines.join(",\n"));
    }
    out + "}\n"
}
