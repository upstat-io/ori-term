//! Settings files that take in others.

use ori_config::{Gathered, gather, problem_among};
use ori_core::{Kind, Owner, Registry, Setting, SettingScope};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn registry() -> Registry<()> {
    let mut registry = Registry::default();
    let map = Kind::Map { of: Box::new(Kind::Any) };
    for (id, scope, kind, default) in [
        ("text.size", SettingScope::Global, Kind::Integer { min: 5, max: 200 }, json!(15)),
        ("text.family", SettingScope::Global, Kind::Text.list(), json!([])),
        ("shell.directory", SettingScope::Profile, Kind::Path.optional(), Value::Null),
        ("input.keys", SettingScope::Global, map, json!({})),
        ("app.trusts", SettingScope::Hand, Kind::Bool, json!(false)),
    ] {
        let setting = Setting { id: id.into(), title: id.into(), help: String::new(), docs: String::new(), page: "Test".into(), scope, kind, default, unit: String::new(), options: Vec::new(), also: String::new(), systems: Vec::new(), later: None, secret: false };
        registry.add_setting(&Owner::App, setting).unwrap();
    }
    registry
}

/// A directory of its own that goes with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("include-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        let scratch = Self(path.canonicalize().unwrap());
        files.iter().for_each(|(name, text)| scratch.write(name, text));
        scratch
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, text: &str) -> Gathered {
        gather(&self.0.join("settings.toml"), text, &registry(), &[], Some(&self.0.join("home"))).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn value(found: &Gathered, id: &str, profile: Option<&str>) -> Value {
    let registry = registry();
    let (_, setting) = registry.settings().find(|(_, s)| s.id == id).unwrap();
    found.settings.get(setting, profile).clone()
}

/// Which file each problem is in, by its name, and its line there.
fn places(found: &Gathered) -> Vec<(Option<&str>, usize)> {
    found.problems.iter().map(|p| (p.file.as_deref().map(|f| f.file_name().unwrap().to_str().unwrap()), p.line)).collect()
}

#[test]
fn the_nearer_file_wins_and_the_later_of_two() {
    let a = "[text]\nsize = 10\nfamily = ['A']\n[input.keys]\nf1 = 'a'\nf2 = 'a'\n[profiles.work.shell]\ndirectory = '/a'\n";
    let scratch = Scratch::new("order", &[("a.toml", a), ("b.toml", "text.size = 11\ninput.keys.f2 = 'b'\n")]);
    let found = scratch.read("include = ['a.toml', 'b.toml']\n[input.keys]\nf3 = 'own'\n");
    assert_eq!(found.problems, []);
    assert_eq!((value(&found, "text.size", None), value(&found, "text.family", None)), (json!(11), json!(["A"])));
    assert_eq!(value(&found, "input.keys", None), json!({ "f1": "a", "f2": "b", "f3": "own" }), "maps are joined by their keys");
    assert_eq!(value(&found, "shell.directory", Some("work")), json!("/a"));
    assert_eq!(found.files, [scratch.0.join("a.toml"), scratch.0.join("b.toml")]);
    let among = |path: &[&str]| problem_among("text.size = 1", &found.files, path, "").file;
    assert_eq!([among(&["text", "size"]), among(&["input", "keys", "f2"]), among(&["input", "keys", "f1"]), among(&["shell", "directory"])], [None, Some(scratch.0.join("b.toml")), Some(scratch.0.join("a.toml")), None]);
    // Where the word stands makes no difference, and one name needs no list.
    let found = scratch.read("text.size = 12\ntext.family = ['B']\ninclude = 'a.toml'\n");
    assert_eq!((value(&found, "text.size", None), value(&found, "text.family", None)), (json!(12), json!(["B"])));
}

#[test]
fn a_name_counts_from_the_file_that_says_it() {
    let scratch = Scratch::new("place", &[("sub/a.toml", "include = ['./b.toml', '../c.toml']"), ("sub/b.toml", "text.size = 20"), ("c.toml", "text.family = ['C']"), ("home/d.toml", "input.keys.f1 = 'd'")]);
    let found = scratch.read("include = ['sub/a.toml', '~/d.toml']");
    assert_eq!(found.problems, []);
    assert_eq!((value(&found, "text.size", None), value(&found, "text.family", None), value(&found, "input.keys", None)), (json!(20), json!(["C"]), json!({ "f1": "d" })));
    let whole = scratch.0.join("c.toml");
    assert_eq!(value(&scratch.read(&format!("include = [{whole:?}]")), "text.family", None), json!(["C"]));
}

#[cfg(unix)]
#[test]
fn beside_a_link_and_not_beside_what_it_leads_to() {
    let scratch = Scratch::new("link", &[("dotfiles/a.toml", "include = 'b.toml'"), ("dotfiles/b.toml", "text.size = 30"), ("b.toml", "text.size = 31")]);
    std::os::unix::fs::symlink(scratch.0.join("dotfiles/a.toml"), scratch.0.join("a.toml")).unwrap();
    assert_eq!(value(&scratch.read("include = 'a.toml'"), "text.size", None), json!(31));
}

#[test]
fn what_is_missing_stops_nothing_and_is_told_with_its_line() {
    let scratch = Scratch::new("missing", &[("a.toml", "text.size = 10")]);
    let text = "# mine\ninclude = ['gone.toml', 'a.toml']\ntext.family = ['own']\n";
    let found = scratch.read(text);
    assert_eq!((places(&found), found.whole), (vec![(None, 2)], true));
    assert!(found.problems[0].what.contains("gone.toml"), "{}", found.problems[0]);
    assert_eq!((value(&found, "text.size", None), value(&found, "text.family", None)), (json!(10), json!(["own"])));
    assert!(found.files.contains(&scratch.0.join("gone.toml")), "it is watched, to be there once it comes");
    scratch.write("gone.toml", "input.keys.f1 = 'came'");
    assert_eq!(value(&scratch.read(text), "input.keys", None), json!({ "f1": "came" }));
}

#[test]
fn a_circle_is_told_and_not_followed() {
    let scratch = Scratch::new("circle", &[("settings.toml", ""), ("a.toml", "\ninclude = 'b.toml'\ntext.size = 10"), ("b.toml", "include = ['a.toml', 'settings.toml']\ntext.family = ['B']")]);
    let found = scratch.read("include = ['a.toml']");
    assert_eq!(places(&found), [(Some("b.toml"), 1); 2]);
    assert_eq!((value(&found, "text.size", None), value(&found, "text.family", None)), (json!(10), json!(["B"])));
    assert_eq!(places(&scratch.read("include = 'settings.toml'")), [(None, 1)]);
}

#[test]
fn there_is_an_end_to_how_many_and_how_deep() {
    let chain: Vec<_> = (0..20).map(|n| (format!("{n}.toml"), format!("include = '{}.toml'\ntext.size = {}", n + 1, n + 10))).collect();
    let scratch = Scratch::new("end", &chain.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect::<Vec<_>>());
    let found = scratch.read("include = '0.toml'");
    assert_eq!((places(&found), found.files.len()), (vec![(Some("7.toml"), 1)], 8));
    assert_eq!(value(&found, "text.size", None), json!(10));
    // Each takes in the next twice, which would be read without end.
    for n in 0..8 {
        scratch.write(&format!("{n}.toml"), &format!("include = ['{0}.toml', '{0}.toml']", n + 1));
    }
    scratch.write("8.toml", "text.size = 99");
    assert!(!scratch.read("include = ['0.toml', '0.toml']").problems.is_empty());
    // Together they may be no larger than one.
    let large = format!("text.size = 40\n#{}", "x".repeat(3 << 20));
    scratch.write("large.toml", &large);
    scratch.write("larger.toml", &large);
    let found = scratch.read("include = ['large.toml', 'larger.toml']");
    assert_eq!((places(&found), found.whole), (vec![(Some("larger.toml"), 1)], false));
}

#[test]
fn what_is_wrong_in_another_file_is_told_with_its_name() {
    let scratch = Scratch::new("wrong", &[("a.toml", "\ntext.size = 'large'\napp.trusts = true\n"), ("broken.toml", "text.size = 10\n\ntext = = 5")]);
    let found = scratch.read("text.sise = 5\ninclude = 'a.toml'");
    assert_eq!((places(&found), found.whole), (vec![(None, 1), (Some("a.toml"), 2), (Some("a.toml"), 3)], true));
    assert_eq!(value(&found, "app.trusts", None), json!(false), "no file may say that");
    assert!(found.problems[1].to_string().contains("a.toml, line 2, column"), "{}", found.problems[1]);
    // One that is half written counts for nothing, and the rest does.
    let found = scratch.read("include = 'broken.toml'\ntext.family = ['own']");
    assert_eq!((places(&found), found.whole), (vec![(Some("broken.toml"), 3)], false));
    assert_eq!((value(&found, "text.size", None), value(&found, "text.family", None)), (json!(15), json!(["own"])));
    for wrong in ["include = 5", "include = ['a.toml', 5]", "include = ['']", "[include]\na = 1"] {
        assert!(places(&scratch.read(wrong)).contains(&(None, 1)), "{wrong}");
    }
    assert!(gather(&scratch.0.join("settings.toml"), "= 5", &registry(), &[], None).is_err());
}
