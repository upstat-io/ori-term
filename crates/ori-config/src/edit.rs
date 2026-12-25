//! Changes to the file that touch nothing else in it.

use crate::file::{How, replace};
use crate::{PROFILES, Problem};
use ori_core::{Registry, SettingScope};
use serde_json::Value;
use std::fmt::Write as _;
use std::path::Path;
use toml_edit::{Array, DocumentMut, InlineTable, Item, Table, TableLike};

/// A setting to write, or to leave to its default if it has no value.
#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub id: String,
    pub profile: Option<String>,
    pub value: Option<Value>,
}

/// The text of a settings file with some changes made. Comments, order and blank
/// lines stay as they are.
pub fn change(text: &str, changes: &[Change]) -> Result<String, Problem> {
    let mut document: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| Problem::new(text, e.span(), e.message()))?;
    for change in changes {
        let mut path: Vec<&str> = change.profile.iter().flat_map(|p| [PROFILES, p]).collect();
        path.extend(change.id.split('.'));
        match change.value.as_ref().and_then(toml) {
            Some(value) => put(document.as_table_mut(), &path, value).ok_or_else(|| Problem::new(text, None, format!("Setting `{}` cannot be saved because the settings file has a plain value where a table belongs. Replace it with a table.", change.id)))?,
            None => drop(take(document.as_table_mut(), &path)),
        }
    }
    let changed = document.to_string();
    // Editors on Windows put it there, and some then read the file by it.
    let mark = if text.starts_with('\u{feff}') { "\u{feff}" } else { "" };
    // The writer knows one kind of line end only.
    let windows = text.contains("\r\n");
    let changed = if windows { changed.replace("\r\n", "\n").replace('\n', "\r\n") } else { changed };
    Ok(format!("{mark}{}", changed.trim_start_matches('\u{feff}')))
}

fn put(table: &mut dyn TableLike, path: &[&str], mut value: toml_edit::Value) -> Option<()> {
    let (key, rest) = path.split_first()?;
    if !rest.is_empty() {
        if !table.contains_key(key) {
            let mut made = Table::new();
            // Only the last one gets a heading of its own.
            made.set_implicit(rest.len() > 1);
            table.insert(key, Item::Table(made));
        }
        return put(table.get_mut(key)?.as_table_like_mut()?, rest, value);
    }
    match table.get_mut(key) {
        Some(Item::Value(old)) => {
            // With the comment behind it.
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        _ => drop(table.insert(key, Item::Value(value))),
    }
    Some(())
}

fn take(table: &mut dyn TableLike, path: &[&str]) -> Option<()> {
    let (key, rest) = path.split_first()?;
    if rest.is_empty() {
        return table.remove(key).map(drop);
    }
    take(table.get_mut(key)?.as_table_like_mut()?, rest)
}

/// `None` for null, which TOML does not have: the default says it.
fn toml(value: &Value) -> Option<toml_edit::Value> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(b) => (*b).into(),
        Value::String(s) => s.as_str().into(),
        Value::Number(n) => n.as_i64().map_or_else(|| n.as_f64().unwrap_or_default().into(), Into::into),
        Value::Array(items) => items.iter().filter_map(toml).collect::<Array>().into(),
        Value::Object(entries) => entries.iter().filter_map(|(k, v)| Some((k.as_str(), toml(v)?))).collect::<InlineTable>().into(),
    })
}

/// Every setting with its default and what it is for, all of it as comments: a
/// file that changes nothing until a line is made to count.
pub fn print<H>(registry: &Registry<H>) -> String {
    let mut out = String::from("# These are the defaults. Remove # from the start of a line to apply it.\n");
    let mut group = "";
    let mut settings: Vec<_> = registry.settings().map(|(_, s)| s).filter(|s| s.scope != SettingScope::Hand).collect();
    // A group stays together, whatever else its name begins like.
    settings.sort_by_key(|s| s.id.rsplit_once('.'));
    for setting in settings {
        let Some((table, key)) = setting.id.rsplit_once('.') else { continue };
        if table != group {
            group = table;
            let _ = write!(out, "\n# [{table}]\n");
        }
        let scope = if setting.scope == SettingScope::Profile { " Each profile can have its own value." } else { "" };
        out.push('\n');
        remark(&mut out, &format!("{}. {}{scope}", setting.title, setting.about()));
        let _ = match toml(&setting.default) {
            Some(value) => writeln!(out, "# {key} = {value}"),
            None => writeln!(out, "# {key} (empty by default)"),
        };
    }
    out
}

/// Adds a comment, broken between words where a line gets long.
fn remark(out: &mut String, text: &str) {
    const WIDTH: usize = 80;
    let mut width = 0;
    for word in text.split_whitespace() {
        let length = word.chars().count();
        if width == 0 || width + 1 + length > WIDTH {
            out.push_str(if width == 0 { "#" } else { "\n#" });
            width = 1;
        }
        out.push(' ');
        out.push_str(word);
        width += 1 + length;
    }
    out.push('\n');
}

/// Puts the file in its place whole, so that nobody ever reads half of it. A link
/// stays one, and what it leads to is written.
pub fn save(path: &Path, text: &str) -> std::io::Result<()> {
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
    std::fs::create_dir_all(target.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
    // The person wrote it, and there is no other copy.
    replace(&target, text.as_bytes(), How { synced: true, ..How::default() })
}
