//! What stands in a plugin's `plugin.toml`, and which files make up a plugin.

use ori_core::{Id, Kind, Right, Schema, Setting};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const FILE: &str = "plugin.toml";

/// Someone may link a whole checkout into the folder; a plugin is not larger.
const MOST_FILES: usize = 512;
const DEEPEST: usize = 8;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Manifest {
    /// What its commands begin with, for one that is fetched from an address that ends
    /// in another name.
    pub name: String,
    pub title: String,
    pub description: String,
    pub version: String,
    /// The version of what plugins can do that it was written for.
    pub api: u32,
    /// What it asks for. What it gets, the person says.
    pub rights: BTreeSet<Right>,
    /// What it can use and does without if the person does not grant it.
    pub optional: BTreeSet<Right>,
    pub authors: Vec<String>,
    pub homepage: String,
    pub license: String,
    /// Commands it adds. With any of these or an event below, its code is loaded only
    /// once one is run or happens, and costs nothing before.
    pub commands: Vec<Promise>,
    pub events: Vec<Id>,
    /// Settings it adds, which stand on their page before its code is loaded.
    pub settings: Vec<Setting>,
}

/// A command as the manifest names it. What it does is in the code.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Promise {
    pub id: Id,
    pub title: String,
    #[serde(default = "category")]
    pub category: String,
    #[serde(default)]
    pub arguments: Schema,
}

fn category() -> String {
    "Plugins".into()
}

pub fn rights() -> Kind {
    Kind::choice(&["processes", "network", "files", "clipboard", "input", "screens"]).list()
}

/// Rights as the person reads them before granting any.
pub fn told<'a>(rights: impl IntoIterator<Item = &'a Right>) -> String {
    let one = |right: &Right| match right {
        Right::Files => "files (read, create, and change your files)".into(),
        Right::Input => "input (can type for you, even at a password prompt)".into(),
        other => json!(other).as_str().unwrap_or_default().to_string(),
    };
    rights.into_iter().map(one).collect::<Vec<_>>().join(", ")
}

fn schema() -> Schema {
    let words = |schema: Schema, name: &str| schema.with_default(name, Kind::Text, "", "");
    let schema = Schema::default().required("version", Kind::Text, "").required("api", Kind::Integer { min: 1, max: u32::MAX.into() }, "");
    let schema = schema.with_default("rights", rights(), json!([]), "").with_default("optional", rights(), json!([]), "").with_default("authors", Kind::Text.list(), json!([]), "");
    let tables = |schema: Schema, name: &str| schema.with_default(name, Kind::Map { of: Box::new(Kind::Any) }.list(), json!([]), "");
    let schema = ["commands", "settings"].into_iter().fold(schema, tables).with_default("events", Kind::Text.list(), json!([]), "");
    ["name", "title", "description", "homepage", "license"].into_iter().fold(schema, words)
}

impl Manifest {
    /// Reads it. A version we do not serve is a problem too, since what would come
    /// of running it is anyone's guess.
    pub fn read(directory: &Path) -> Result<Self, String> {
        let text = ori_config::load(&directory.join(FILE)).map_err(|p| format!("{FILE}, {p}"))?.ok_or_else(|| format!("The plugin folder is missing {FILE}. Add the file or reinstall the plugin."))?;
        Self::parse(&text)
    }

    /// Whether its code can wait until something in it is used.
    pub fn waits(&self) -> bool {
        !self.commands.is_empty() || !self.events.is_empty()
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut values = ori_config::table(text, &schema()).map_err(|p| format!("{FILE}, {p}"))?;
        // Most settings are for the whole app.
        for setting in values.get_mut("settings").and_then(Value::as_array_mut).into_iter().flatten().filter_map(Value::as_object_mut) {
            setting.entry("scope").or_insert(json!("global"));
        }
        let manifest: Self = serde_json::from_value(values.into()).map_err(|e| format!("{FILE}: {e}"))?;
        match manifest.api {
            api if api > ori_lua::API => Err(format!("This plugin needs a newer version of the app (plugin interface {api}; this app has {}). Update the app.", ori_lua::API)),
            api if api < ori_lua::OLDEST_API => Err(format!("This plugin is too old for this app (plugin interface {api}; oldest supported is {}). Update the plugin.", ori_lua::OLDEST_API)),
            _ => Ok(manifest),
        }
    }
}

/// Whether a directory's name can be that of a plugin, whose commands begin with it.
pub fn is_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// The plugins in a folder, by name.
pub fn installed(folder: &Path) -> Vec<(String, PathBuf)> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let named = entries.filter_map(|e| Some((e.file_name().into_string().ok().filter(|n| is_name(n))?, e.path())));
    let mut all: Vec<_> = named.filter(|(_, path)| path.is_dir()).collect();
    all.sort();
    all
}

/// The files of a plugin with when each was written and how long it is, by which a
/// change is known.
pub type Stamp = Vec<(PathBuf, Option<SystemTime>, u64)>;

pub fn stamp(directory: &Path) -> Stamp {
    fn walk(directory: &Path, depth: usize, out: &mut Stamp) {
        let mut entries: Vec<_> = std::fs::read_dir(directory).into_iter().flatten().flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if name.starts_with('.') || out.len() >= MOST_FILES {
                continue;
            }
            let Ok(about) = path.metadata() else { continue };
            if about.is_dir() && depth < DEEPEST {
                walk(&path, depth + 1, out);
            } else if about.is_file() && (name.ends_with(".lua") || name == FILE) {
                out.push((path, about.modified().ok(), about.len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(directory, 0, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> PathBuf {
        let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test/plugins").join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_manifest_says_what_is_wrong_with_it_and_where() {
        let root = place("manifest");
        let read = |text: &str| {
            std::fs::write(root.join(FILE), text).unwrap();
            Manifest::read(&root)
        };
        let more = read("version = \"1\"\napi = 1\nrights = [\"screens\"]\noptional = [\"input\"]\n").unwrap();
        assert_eq!((more.rights, more.optional.clone()), (BTreeSet::from([Right::Screens]), BTreeSet::from([Right::Input])));
        assert!(told(&more.optional).contains("password"));
        let good = read("title = \"Clock\"\nversion = \"1.2.0\"\napi = 1\nrights = [\"files\"]\n").unwrap();
        assert_eq!((good.title.as_str(), good.version.as_str(), good.rights), ("Clock", "1.2.0", BTreeSet::from([Right::Files])));
        for (text, problem) in [
            ("version = \"1\"\n", "api: required but missing"),
            ("version = \"1\"\napi = 1\nrihgts = []\n", "line 3"),
            ("version = \"1\"\napi = 1\nrights = [\"everything\"]\n", "line 3"),
            ("version = \n", "line 1"),
            ("version = \"1\"\napi = 999\n", "newer version of the app"),
            ("version = \"1\"\napi = 1\n[[commands]]\nid = \"a.b\"\n", "title"),
        ] {
            let said = read(text).unwrap_err();
            assert!(said.contains(problem), "{text}: {said}");
        }
        std::fs::remove_file(root.join(FILE)).unwrap();
        assert_eq!(Manifest::read(&root).unwrap_err(), "The plugin folder is missing plugin.toml. Add the file or reinstall the plugin.");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_plugin_is_its_code_and_nothing_else_beside_it() {
        let root = place("stamp");
        for file in ["one/init.lua", "one/plugin.toml", "one/lib/a.lua", "one/.git/b.lua", "one/readme.md", "Two/init.lua", ".three/init.lua", "loose.lua"] {
            std::fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            std::fs::write(root.join(file), "x").unwrap();
        }
        let found = installed(&root);
        assert_eq!(found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["one"]);
        let before = stamp(&found[0].1);
        let names: Vec<_> = before.iter().map(|f| f.0.strip_prefix(&found[0].1).unwrap().to_path_buf()).collect();
        assert_eq!(names, ["init.lua", "lib/a.lua", "plugin.toml"].map(PathBuf::from));
        std::fs::write(root.join("one/readme.md"), "other").unwrap();
        assert_eq!(stamp(&found[0].1), before);
        std::fs::write(root.join("one/lib/a.lua"), "longer").unwrap();
        assert_ne!(stamp(&found[0].1), before);
        assert!(installed(&root.join("gone")).is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
