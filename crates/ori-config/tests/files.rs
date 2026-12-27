//! Settings files as people write them, change them and break them.

use ori_config::{Change, Problem, Watch, change, load, print, problem_at, read, save};
use ori_core::{Kind, Meaning, Owner,Registry, Setting, SettingScope};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

fn registry() -> Registry<()> {
    let mut registry = Registry::default();
    for (id, scope, kind, default) in [
        ("text.size", SettingScope::Global, Kind::Number { min: 5.0, max: 200.0 }, json!(15)),
        ("text.family", SettingScope::Global, Kind::Text.list(), json!([])),
        ("shell.command", SettingScope::Profile, Kind::Text.list(), json!([])),
        ("shell.directory", SettingScope::Profile, Kind::Path.optional(), Value::Null),
        ("input.keys", SettingScope::Global, Kind::Map { of: Box::new(Kind::Any) }, json!({})),
    ] {
        let setting = Setting { id: id.into(), title: id.into(), help: "What it is for, in more words than one line of a file should have, so that it goes on in the next.".into(), docs: String::new(), page: "Test".into(), scope, kind, default, unit: String::new(), options: Vec::new(), also: String::new(), systems: Vec::new(), later: None, secret: false };
        registry.add_setting(&Owner::App, setting).unwrap();
    }
    registry
}

fn value(settings: &ori_config::Settings, id: &str, profile: Option<&str>) -> Value {
    let registry = registry();
    let (_, setting) = registry.settings().find(|(_, s)| s.id == id).unwrap();
    settings.get(setting, profile).clone()
}

fn set(id: &str, value: Value) -> Change {
    Change { id: id.into(), profile: None, value: Some(value) }
}

/// A directory of its own that goes with the test.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let path = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test").join(format!("config-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_profile_differs_only_where_it_says_so() {
    let text = "shell.command = ['fish']\n[text]\nsize = 12.5\n[profiles.work.shell]\ndirectory = '/srv'\n";
    let (settings, problems) = read(text, &registry(), &[]).unwrap();
    assert_eq!(problems, []);
    assert_eq!((value(&settings, "text.size", None), value(&settings, "text.family", None)), (json!(12.5), json!([])));
    assert_eq!((value(&settings, "shell.directory", Some("work")), value(&settings, "shell.directory", None)), (json!("/srv"), Value::Null));
    assert_eq!(value(&settings, "shell.command", Some("work")), json!(["fish"]));
    assert_eq!(settings.profiles().collect::<Vec<_>>(), ["work"]);
}

#[test]
fn one_bad_value_costs_only_itself() {
    let text = "[text]\nsize = 900\nfamily = ['Iosevka']\nfamliy = 1\n\n[shel]\ncommand = 1\n[profiles]\nhome = 3\n[profiles.work.text]\nsize = 9\n";
    let (settings, problems) = read(text, &registry(), &[]).unwrap();
    assert_eq!((value(&settings, "text.size", None), value(&settings, "text.family", None)), (json!(15), json!(["Iosevka"])));
    let told: Vec<_> = problems.iter().map(Problem::to_string).collect();
    assert_eq!(told, [
        "line 2, column 8: `text.size`: value 900.0 is out of range; use a number from 5 to 200".replace("900.0", "900"),
        "line 4, column 1: Unknown setting `text.famliy`. Check the spelling, or try `text.family`.".into(),
        "line 6, column 2: Unknown setting `shel`. Check the spelling, or try `shell`.".into(),
        "line 9, column 8: Profile `home` must be a table. Put its settings under a heading such as `[profiles.home]`.".into(),
        "line 11, column 1: Setting `text.size` cannot be set per profile. Move it out of the profile.".into(),
    ]);
}

#[test]
fn an_earlier_word_is_read_as_the_present_one_and_told_to_nobody() {
    let mut registry = registry();
    let setting = Setting {
        scope: SettingScope::Profile,
        kind: Kind::Choice { options: vec!["cover".into(), "center".into()] },
        default: json!("cover"),
        options: vec![Meaning { word: "center".into(), title: "In the middle".into(), help: String::new(), docs: String::new(), earlier: Some("centre".into()) }],
        id: "picture.fit".into(),
        ..registry.setting("text.size").unwrap().clone()
    };
    registry.add_setting(&Owner::App, setting.clone()).unwrap();
    let (settings, problems) = read("picture.fit = 'centre'\n[profiles.work]\npicture.fit = 'centre'\n", &registry, &[]).unwrap();
    assert_eq!(problems, []);
    assert_eq!([None, Some("work")].map(|p| settings.get(&setting, p).clone()), [json!("center"), json!("center")]);
    let (_, problems) = read("picture.fit = 'middle'\n", &registry, &[]).unwrap();
    let told = problems[0].to_string() + &print(&registry) + &serde_json::to_string(&setting).unwrap();
    assert!(told.contains("center") && !told.contains("centre"), "{told}");
}

#[test]
fn a_broken_file_is_told_with_its_place() {
    for (text, line) in [("[text]\nsize = 'open\n", 2), ("[text\n", 1), ("a = 1\na = 2\n", 2), ("[text]\nsize = 1e999e\n", 2), ("\u{0}", 1), ("[[[[[[", 1)] {
        assert_eq!(read(text, &registry(), &[]).unwrap_err().line, line, "{text:?}");
    }
    // As deep as anyone cares to write, and as long.
    let deep = format!("a = {}", "[".repeat(200_000));
    assert!(read(&deep, &registry(), &[]).is_err());
    let (_, problems) = read(&format!("{} = 1", "x".repeat(1 << 20)), &registry(), &[]).unwrap();
    assert_eq!(problems.len(), 1);
    // What an editor on Windows puts before the text.
    let (settings, _) = read("\u{feff}[text]\r\nsize = 20\r\n", &registry(), &[]).unwrap();
    assert_eq!(value(&settings, "text.size", None), json!(20));
}

#[test]
fn what_others_find_wrong_gets_its_place_too() {
    let text = "[input.keys]\n\"f1\" = 'x'\n[profiles.work.shell]\ncommand = []\n";
    let at = |path: &[&str]| problem_at(text, path, "").line;
    assert_eq!([at(&["input", "keys", "f1"]), at(&["profiles", "work", "shell", "command"]), at(&["input", "keys", "f2"]), at(&["gone"])], [2, 4, 1, 1]);
}

#[test]
fn a_change_touches_one_line() {
    let text = "# Mine.\n\n[text]   # letters\n  size   =  12 # large enough\n\n# Kept.\nfamily = [ 'A',\n  'B' ]\n[profiles.work]\nshell.command = ['fish']\n";
    let changed = change(text, &[set("text.size", json!(14.5))]).unwrap();
    assert_eq!(changed, text.replace("12 #", "14.5 #"));
    let windows = format!("\u{feff}{}", text.replace('\n', "\r\n"));
    assert_eq!(change(&windows, &[set("text.size", json!(14.5))]).unwrap(), format!("\u{feff}{}", changed.replace('\n', "\r\n")));
    // Back to the default, and it is gone.
    let gone = Change { value: None, ..set("text.size", json!(0)) };
    assert_eq!(change(text, std::slice::from_ref(&gone)).unwrap(), text.replace("  size   =  12 # large enough\n", ""));
    assert_eq!(change("", &[gone]).unwrap(), "");
    // What was not there yet joins its group, or makes one at the end.
    let more = change(text, &[set("input.keys", json!({ "ctrl+shift+t": false })), Change { profile: Some("work".into()), ..set("shell.directory", json!("/srv")) }]).unwrap();
    assert!(more.starts_with(text.trim_end()), "{more}");
    let (settings, problems) = read(&more, &registry(), &[]).unwrap();
    assert_eq!(problems, []);
    assert_eq!((value(&settings, "shell.directory", Some("work")), value(&settings, "input.keys", None)), (json!("/srv"), json!({ "ctrl+shift+t": false })));
    assert_eq!(change("", &[set("text.size", json!(9))]).unwrap(), "[text]\nsize = 9\n");
    assert!(change("text = 1\n", &[set("text.size", json!(9))]).is_err() && change("[", &[]).is_err());
}

#[test]
fn the_printed_defaults_change_nothing_and_are_all_there() {
    let all = print(&registry());
    assert_eq!(read(&all, &registry(), &[]).unwrap(), Default::default());
    assert!(all.lines().all(|l| l.len() <= 80) && all.contains("\n# text.size. What it is for, "), "{all}");
    // Each counts as soon as its mark is gone.
    let live: String = all.lines().filter(|l| l.starts_with("# [") || l.contains(" = ")).map(|l| format!("{}\n", &l[2..])).collect();
    let (settings, problems) = read(&live, &registry(), &[]).unwrap();
    assert_eq!(problems, []);
    assert!(settings.is_set("text.size", None) && settings.is_set("input.keys", None) && all.contains("directory (empty by default)"));
}

#[test]
fn files_that_cannot_be_read_are_told() {
    let scratch = Scratch::new("load");
    let path = scratch.0.join("settings.toml");
    assert_eq!(load(&path), Ok(None));
    std::fs::write(&path, b"# one\n# \xff\n").unwrap();
    assert_eq!(load(&path).unwrap_err().to_string(), "line 2, column 3: The settings file contains an unreadable character. Save it with UTF-8 encoding.");
    std::fs::File::create(&path).unwrap().set_len(5 << 20).unwrap();
    assert!(load(&path).is_err() && load(&scratch.0).is_err());
}

#[cfg(unix)]
#[test]
fn a_link_stays_a_link_and_a_private_file_private() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new("save");
    let (real, link) = (scratch.0.join("dotfiles/ori.toml"), scratch.0.join("settings.toml"));
    save(&real, "a").unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink("dotfiles/ori.toml", &link).unwrap();
    save(&link, "b").unwrap();
    assert!(link.is_symlink());
    assert_eq!((std::fs::read_to_string(&real).unwrap().as_str(), std::fs::metadata(&real).unwrap().permissions().mode() & 0o777), ("b", 0o600));
    assert_eq!(std::fs::read_dir(real.parent().unwrap()).unwrap().count(), 1);
}

/// Waits for the word that something changed.
fn heard(changes: &Receiver<()>) -> bool {
    let first = changes.recv_timeout(Duration::from_secs(10)).is_ok();
    while changes.try_recv().is_ok() {}
    first
}

#[test]
fn changes_are_heard_however_they_are_made() {
    let scratch = Scratch::new("watch");
    let path = scratch.0.join("ori-term/settings.toml");
    let (tell, changes) = channel();
    let mut watch = Watch::new(move || tell.send(()).unwrap_or_default()).unwrap();
    // Neither the file nor its directory is there yet.
    watch.follow([path.as_path()]).unwrap();
    std::fs::create_dir(path.parent().unwrap()).unwrap();
    assert!(heard(&changes), "the directory came");
    watch.follow([path.as_path()]).unwrap();
    std::fs::write(&path, "a").unwrap();
    assert!(heard(&changes), "the file came");
    save(&path, "b").unwrap();
    assert!(heard(&changes), "another took its place");
    std::fs::remove_file(&path).unwrap();
    assert!(heard(&changes), "it went");
}

#[cfg(unix)]
#[test]
fn what_a_link_leads_to_is_watched_too() {
    let scratch = Scratch::new("links");
    let (link, one, two) = (scratch.0.join("settings.toml"), scratch.0.join("one/ori.toml"), scratch.0.join("two/ori.toml"));
    save(&one, "a").unwrap();
    save(&two, "a").unwrap();
    std::os::unix::fs::symlink(&one, &link).unwrap();
    let (tell, changes) = channel();
    let mut watch = Watch::new(move || tell.send(()).unwrap_or_default()).unwrap();
    watch.follow([link.as_path()]).unwrap();
    std::fs::write(&one, "b").unwrap();
    assert!(heard(&changes), "the target changed");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&two, &link).unwrap();
    assert!(heard(&changes), "it leads elsewhere");
    watch.follow([link.as_path()]).unwrap();
    // A neighbour is nobody's business; the next word is about the file itself.
    std::fs::write(two.with_file_name("other"), "x").unwrap();
    std::fs::write(&two, "b").unwrap();
    assert!(heard(&changes), "the new target changed");
    // A ring of links ends.
    std::fs::remove_file(&two).unwrap();
    std::os::unix::fs::symlink(&link, &two).unwrap();
    assert!(watch.follow([link.as_path()]).is_ok() && load(&link).is_err());
}

/// Behind a link at the root of the system, which only its owner can make: the real path is then
/// one on the volume for data, and that every folder has.
#[cfg(target_os = "macos")]
#[test]
fn settings_whose_real_path_is_on_the_volume_for_data_are_heard() {
    let scratch = Scratch::new("volume");
    let volume = Path::new("/System/Volumes/Data");
    let place = if scratch.0.starts_with(volume) { scratch.0.clone() } else { volume.join(scratch.0.strip_prefix("/").unwrap()) };
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&place, &link).unwrap();
    for (n, path) in [place.join("own/settings.toml"), link.join("linked/settings.toml")].into_iter().enumerate() {
        let (mut watch, changes) = watched(&path);
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        assert!(heard(&changes), "{n}: the directory came");
        watch.follow([path.as_path()]).unwrap();
        // Neither a neighbour nor what lies deeper is anybody's business; the next word is about the file.
        std::fs::create_dir(path.with_file_name("deeper")).unwrap();
        std::fs::write(path.with_file_name("deeper").join("settings.toml"), "x").unwrap();
        for text in ["a", "b"] {
            std::fs::write(&path, text).unwrap();
            assert!(heard_as(&changes, &path, text), "{n}: written in place");
        }
        save(&path, "c").unwrap();
        assert!(heard_as(&changes, &path, "c"), "{n}: another took its place");
        drop(watch);
        // Whoever told is gone with the watch, and does not tell of this.
        std::fs::write(&path, "d").unwrap();
        assert!(changes.iter().all(|()| true), "{n}: it still tells");
    }
}

fn watched(path: &Path) -> (Watch, Receiver<()>) {
    let (tell, changes) = channel();
    let mut watch = Watch::new(move || tell.send(()).unwrap_or_default()).unwrap();
    watch.follow([path]).unwrap();
    (watch, changes)
}

/// Whether a word comes at which the file reads so. There may be others before it.
fn heard_as(changes: &Receiver<()>, path: &Path, whole: &str) -> bool {
    std::iter::from_fn(|| changes.recv_timeout(Duration::from_secs(10)).ok()).any(|()| std::fs::read_to_string(path).is_ok_and(|t| t == whole))
}

/// Each with a watch of its own, so that no word left from the one before stands in for it.
#[test]
fn a_change_is_heard_with_no_other_beside_it() {
    let scratch = Scratch::new("alone");
    let path = scratch.0.join("settings.toml");
    save(&path, "a").unwrap();
    let alone = |change: &dyn Fn()| {
        let (_watch, changes) = watched(&path);
        change();
        heard(&changes)
    };
    assert!(alone(&|| std::fs::write(&path, "b").unwrap()), "written in place");
    // One that could not be read may be readable now.
    #[cfg(unix)]
    assert!(alone(&|| std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap()), "let be read");
    assert!(alone(&|| std::fs::remove_file(&path).unwrap()), "taken away");
}

#[test]
fn a_file_that_another_program_renames_into_place_is_heard() {
    let scratch = Scratch::new("renamed");
    let path = scratch.0.join("settings.toml");
    save(&path, "a").unwrap();
    let elsewhere = scratch.0.join("made/new.toml");
    save(&elsewhere, "b").unwrap();
    let (_watch, changes) = watched(&path);
    std::fs::rename(&elsewhere, &path).unwrap();
    assert!(heard_as(&changes, &path, "b"), "it came from another directory");
    let beside = path.with_file_name(".settings.toml.swp");
    std::fs::write(&beside, "c").unwrap();
    std::fs::rename(&beside, &path).unwrap();
    assert!(heard_as(&changes, &path, "c"), "it came from beside it");
}

#[test]
fn an_editor_that_saves_in_steps_is_heard_when_all_is_there() {
    use std::io::Write;
    let scratch = Scratch::new("steps");
    let path = scratch.0.join("settings.toml");
    save(&path, "old").unwrap();
    let (_watch, changes) = watched(&path);
    // The old one goes aside, a new one is written bit by bit, and the old one goes.
    let aside = path.with_file_name("settings.toml~");
    std::fs::rename(&path, &aside).unwrap();
    let mut file = std::fs::File::create(&path).unwrap();
    for part in ["one ", "two ", "three"] {
        file.write_all(part.as_bytes()).unwrap();
        file.sync_all().unwrap();
    }
    drop(file);
    std::fs::remove_file(&aside).unwrap();
    assert!(heard_as(&changes, &path, "one two three"));
}

#[cfg(unix)]
#[test]
fn settings_kept_in_a_directory_of_dotfiles_are_heard_as_git_changes_them() {
    let scratch = Scratch::new("dotfiles");
    let kept = scratch.0.join("dotfiles/ori/settings.toml");
    save(&kept, "a").unwrap();
    std::fs::create_dir(scratch.0.join("config")).unwrap();
    // The file may be the link, or the directory that it is in.
    let file = scratch.0.join("config/settings.toml");
    std::os::unix::fs::symlink("../dotfiles/ori/settings.toml", &file).unwrap();
    let directory = scratch.0.join("config/ori");
    std::os::unix::fs::symlink("../dotfiles/ori", &directory).unwrap();
    for (path, new) in [(file, "b"), (directory.join("settings.toml"), "c")] {
        let (_watch, changes) = watched(&path);
        // Git takes the old one away before it writes the new one.
        std::fs::remove_file(&kept).unwrap();
        std::fs::write(&kept, new).unwrap();
        assert!(heard_as(&changes, &path, new), "{}", path.display());
    }
}
