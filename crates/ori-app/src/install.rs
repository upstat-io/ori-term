//! Fetches plugins and newer versions of them. Nothing here runs unless the person
//! asks, and each plugin stays at its version until they ask for another.
//!
//! It is git that fetches, so there is no network code of ours. It is run without the
//! person's settings for it, which may rewrite addresses or ask for a key.

use crate::system;
use crate::manifest::{self, Manifest};
use ori_core::{Kind, Schema};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, PoisonError};

/// Beside a plugin's code: where that came from. Its name keeps it out of the code.
const ORIGIN: &str = ".origin.toml";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub from: String,
    /// The tag it was taken from, or empty if there was none.
    pub tag: String,
    pub commit: String,
    /// Sums up the files as they came, which tells whether someone changed them since.
    pub sum: String,
}

fn schema() -> Schema {
    ["from", "tag", "commit", "sum"].into_iter().fold(Schema::default(), |s, name| s.required(name, Kind::Text, ""))
}

/// Where a plugin came from, if it was fetched.
pub fn origin(directory: &Path) -> Option<Origin> {
    let text = ori_config::load(&directory.join(ORIGIN)).ok()??;
    serde_json::from_value(ori_config::table(&text, &schema()).ok()?.into()).ok()
}

const MISSING: &str = "Could not find git, which is needed to download plugins. Install git and try again.";

fn git(arguments: &[&str]) -> Result<String, String> {
    let mut command = Command::new("git");
    // Files stay as they were written, a link is a file that names its goal, and what
    // stands still is given up.
    let settings = ["core.symlinks=false", "core.autocrlf=false", "advice.detachedHead=false", "http.lowSpeedLimit=100", "http.lowSpeedTime=30"];
    command.args(settings.iter().flat_map(|s| ["-c", s])).args(arguments).stdin(Stdio::null());
    for (name, _) in std::env::vars_os().filter(|(name, _)| name.to_string_lossy().starts_with("GIT_")) {
        command.env_remove(name);
    }
    command.envs([("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", "/dev/null"), ("GIT_TERMINAL_PROMPT", "0"), ("GIT_ALLOW_PROTOCOL", "https:ssh:file"), ("GIT_TEMPLATE_DIR", "")]);
    // It may start ssh, or what the person has for passwords.
    ori_pty::as_before(&mut command);
    system::silence(&mut command);
    let done = command.output().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => MISSING.to_string(),
        _ => format!("git: {e}"),
    })?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).into_owned());
    }
    let said = String::from_utf8_lossy(&done.stderr);
    // A Mac without git has a program of that name, which offers to fetch it.
    if cfg!(target_os = "macos") && said.contains("xcode-select") {
        return Err(MISSING.into());
    }
    let why = said.lines().rev().find(|l| l.starts_with("fatal:") || l.starts_with("error:")).or_else(|| said.lines().last());
    Err(format!("git: {}", why.unwrap_or("Git failed without giving a reason. Try again.").trim_start_matches("fatal: ")))
}

/// The numbers of a tag such as `v1.2.3`. Others are no versions, and neither is one
/// that is only a try, such as `v2.0.0-beta`.
fn version(tag: &str) -> Option<[u64; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut next = || parts.next()?.parse().ok();
    let found = [next()?, next()?, next()?];
    parts.next().is_none().then_some(found)
}

/// The newest version at an address: its tag, or an empty one if none is tagged, and
/// the commit.
pub fn newest(from: &str) -> Result<(String, String), String> {
    let all = git(&["ls-remote", "--", from])?;
    let lines = || all.lines().filter_map(|l| l.split_once('\t'));
    let tagged = lines().filter_map(|(commit, name)| {
        // A tag with words of its own is named twice; the second leads to the commit.
        let (tag, leads) = name.strip_prefix("refs/tags/").map(|t| t.strip_suffix("^{}").map_or((t, false), |t| (t, true)))?;
        Some((version(tag)?, leads, tag, commit))
    });
    if let Some((_, _, tag, commit)) = tagged.max() {
        return Ok((tag.into(), commit.into()));
    }
    let head = lines().find(|l| l.1 == "HEAD").ok_or("The git address exists, but it has no versions yet. Check the address and try again.")?;
    Ok((String::new(), head.0.into()))
}

/// A number for the names and contents of all files (FNV-1a). It guards against
/// overwriting someone's work, not against an attacker.
fn sum(directory: &Path) -> Result<String, String> {
    fn walk(directory: &Path, inside: &str, out: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(directory)? {
            let entry = entry?;
            let name = format!("{inside}{}", entry.file_name().to_string_lossy());
            match entry.file_type()? {
                kind if kind.is_dir() => walk(&entry.path(), &format!("{name}/"), out)?,
                _ if name != ORIGIN => out.push((name, entry.path())),
                _ => {}
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(directory, "", &mut files).map_err(|e| e.to_string())?;
    files.sort();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut add = |bytes: &[u8]| bytes.iter().chain(&[0]).for_each(|b| hash = (hash ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3));
    for (name, path) in files {
        add(name.as_bytes());
        add(&std::fs::read(&path).map_err(|e| format!("{name}: {e}"))?);
    }
    Ok(format!("{hash:016x}"))
}

/// What a plugin is called if it does not say so: the end of its address.
fn called(from: &str) -> String {
    let last = from.trim_end_matches(['/', '\\']).rsplit(['/', '\\', ':']).next().unwrap_or_default();
    let name = last.strip_suffix(".git").unwrap_or(last).to_lowercase().replace(['-', '.'], "_");
    name.strip_prefix("ori_term_").map_or(name.clone(), String::from)
}

/// `user/name` stands for a repository on GitHub, as people write it everywhere.
fn address(from: &str) -> String {
    let plain = |part: &str| !part.is_empty() && !part.starts_with('.') && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    match from.split_once('/') {
        Some((user, name)) if plain(user) && plain(name) => format!("https://github.com/{from}"),
        _ => from.into(),
    }
}

/// One change to the folder at a time.
static ONE: Mutex<()> = Mutex::new(());

/// A directory for what is not whole yet, that goes away with this.
struct Fresh(PathBuf);

impl Fresh {
    fn new(folder: &Path) -> Result<Self, String> {
        let place = folder.join(format!(".new-{}", std::process::id()));
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let fresh = Self(place);
        fresh.clear();
        Ok(fresh)
    }

    fn clear(&self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Drop for Fresh {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Fetches a version into a directory of its own and looks whether it is a plugin.
fn fetch(folder: &Path, from: &str, tag: &str) -> Result<(Fresh, Manifest), String> {
    let fresh = Fresh::new(folder)?;
    let place = fresh.0.to_str().ok_or("the folder for plugins has a name that is no text")?;
    let mut arguments = vec!["clone", "--quiet", "--depth", "1"];
    if !tag.is_empty() {
        arguments.extend(["--branch", tag]);
    }
    arguments.extend(["--", from, place]);
    git(&arguments)?;
    let commit = git(&["-C", place, "rev-parse", "HEAD"])?.trim().to_string();
    std::fs::remove_dir_all(fresh.0.join(".git")).map_err(|e| e.to_string())?;
    let manifest = Manifest::read(&fresh.0)?;
    if !fresh.0.join("init.lua").is_file() {
        return Err("the downloaded folder is missing the main file `init.lua`, so it is not a plugin".into());
    }
    let sum = sum(&fresh.0)?;
    let quoted = |text: &str| serde_json::Value::from(text).to_string();
    let text = format!("from = {}\ntag = {}\ncommit = {}\nsum = {}\n", quoted(from), quoted(tag), quoted(&commit), quoted(&sum));
    std::fs::write(fresh.0.join(ORIGIN), text).map_err(|e| e.to_string())?;
    Ok((fresh, manifest))
}

/// Puts a plugin into the folder. Gives its name.
pub fn install(folder: &Path, from: &str) -> Result<String, String> {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let from = address(from);
    let (tag, _) = newest(&from)?;
    let (fresh, manifest) = fetch(folder, &from, &tag)?;
    let name = if manifest.name.is_empty() { called(&from) } else { manifest.name };
    if !manifest::is_name(&name) {
        return Err(format!("Plugin name {name} is not allowed. Use only lowercase letters a to z, digits, and underscores."));
    }
    let place = folder.join(&name);
    if place.symlink_metadata().is_ok() {
        return Err(format!("A plugin named {name} already exists. Update or remove it first."));
    }
    std::fs::rename(&fresh.0, &place).map_err(|e| format!("{}: {e}", place.display()))?;
    Ok(name)
}

/// The origin of a plugin that may be replaced or removed without losing work.
fn untouched(directory: &Path) -> Result<Origin, String> {
    let linked = directory.symlink_metadata().map_err(|_| "The plugin is not installed. Check the name or list installed plugins.".to_string())?.is_symlink();
    let origin = origin(directory).filter(|_| !linked).ok_or("This plugin was added manually, not installed by the app, so the app will not change it. Update or remove it yourself.")?;
    if sum(directory)? != origin.sum {
        return Err("Plugin files were edited after installation. Continuing would lose those edits, so nothing was changed. Save or undo them.".into());
    }
    Ok(origin)
}

/// Brings one plugin to its newest version. Gives its tag or commit, or none if it is
/// there already.
pub fn update(folder: &Path, name: &str) -> Result<Option<String>, String> {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let place = folder.join(name);
    let old = untouched(&place)?;
    let (tag, commit) = newest(&old.from)?;
    if commit == old.commit {
        return Ok(None);
    }
    let (fresh, manifest) = fetch(folder, &old.from, &tag)?;
    if !manifest.name.is_empty() && manifest.name != name {
        return Err(format!("Update stopped because the newer version is named {}, a different plugin. Check the source or install it separately.", manifest.name));
    }
    let aside = folder.join(format!(".old-{name}"));
    let _ = std::fs::remove_dir_all(&aside);
    std::fs::rename(&place, &aside).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&fresh.0, &place) {
        // Back to how it was.
        std::fs::rename(&aside, &place).map_err(|again| format!("Update failed: {e}. The previous version was moved to {} and could not be restored: {again}. Move it back manually.", aside.display()))?;
        return Err(e.to_string());
    }
    let _ = std::fs::remove_dir_all(&aside);
    Ok(Some(if tag.is_empty() { commit } else { tag }))
}

/// Takes a plugin that was fetched out of the folder.
pub fn remove(folder: &Path, name: &str) -> Result<(), String> {
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let place = folder.join(name);
    untouched(&place)?;
    std::fs::remove_dir_all(&place).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Stage {
        root: PathBuf,
        repository: String,
        folder: PathBuf,
    }

    impl Stage {
        fn new(name: &str) -> Self {
            let root = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../.local/test/install").join(format!("{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.join("ori-term-clock.git")).unwrap();
            // Not with links followed: Windows then writes it in a way that git cannot read.
            let root = std::path::absolute(root).unwrap();
            let stage = Self { repository: root.join("ori-term-clock.git").to_str().unwrap().into(), folder: root.join("plugins"), root };
            stage.git(&["init", "--quiet"]);
            stage
        }

        fn git(&self, arguments: &[&str]) {
            self.tried(arguments).unwrap();
        }

        fn tried(&self, arguments: &[&str]) -> Result<String, String> {
            // Named, as git would otherwise look in the folders around it, once this one is gone.
            let who = ["-C", &self.repository, "--git-dir=.git", "--work-tree=.", "-c", "user.name=t", "-c", "user.email=t@example.org"];
            git(&[&who[..], arguments].concat())
        }

        /// Writes a version and commits it, with a tag unless that is empty.
        fn release(&self, manifest: &str, tag: &str) {
            let place = Path::new(&self.repository);
            std::fs::write(place.join(manifest::FILE), manifest).unwrap();
            std::fs::write(place.join("init.lua"), format!("-- {tag}\n")).unwrap();
            self.git(&["add", "."]);
            self.git(&["commit", "--quiet", "--allow-empty", "-m", "x"]);
            if !tag.is_empty() {
                self.git(&["tag", "-a", tag, "-m", tag]);
            }
        }

        fn code(&self) -> String {
            std::fs::read_to_string(self.folder.join("clock/init.lua")).unwrap()
        }

        /// What lies in the folder, hidden or not.
        fn names(&self) -> Vec<String> {
            let mut all: Vec<_> = std::fs::read_dir(&self.folder).into_iter().flatten().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            all.sort();
            all
        }
    }

    impl Drop for Stage {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    /// A new Mac has none, and says so. Elsewhere a test without it fails.
    fn lacks_git() -> bool {
        let lacks = cfg!(target_os = "macos") && git(&["--version"]).is_err_and(|why| why == MISSING);
        if lacks {
            eprintln!("skipped: this Mac has no git");
        }
        lacks
    }

    const GOOD: &str = "version = \"1\"\napi = 1\n";

    #[test]
    fn a_trial_whose_repository_is_gone_touches_none_around_it() {
        if lacks_git() {
            return;
        }
        let s = Stage::new("gone");
        std::fs::remove_dir_all(Path::new(&s.repository).join(".git")).unwrap();
        // Only asked, so that nothing is written should it reach one after all.
        assert!(s.tried(&["rev-parse", "HEAD"]).is_err());
    }

    #[test]
    fn a_plugin_is_fetched_updated_when_asked_and_removed() {
        if lacks_git() {
            return;
        }
        let s = Stage::new("whole");
        s.release(GOOD, "v1.9.0");
        assert_eq!(install(&s.folder, &s.repository).unwrap(), "clock");
        assert_eq!((s.code().as_str(), s.names()), ("-- v1.9.0\n", vec!["clock".to_string()]));
        assert!(install(&s.folder, &s.repository).unwrap_err().contains("already"));
        assert_eq!(update(&s.folder, "clock").unwrap(), None);
        // Ten is more than nine, and a try is no version.
        s.release(GOOD, "v1.10.0");
        s.release(GOOD, "v2.0.0-beta");
        assert_eq!(update(&s.folder, "clock").unwrap().as_deref(), Some("v1.10.0"));
        assert_eq!(s.code(), "-- v1.10.0\n");
        assert_eq!(origin(&s.folder.join("clock")).unwrap().tag, "v1.10.0");
        remove(&s.folder, "clock").unwrap();
        assert!(s.names().is_empty());
    }

    #[test]
    fn what_someone_changed_or_made_is_left_alone() {
        if lacks_git() {
            return;
        }
        let s = Stage::new("changed");
        s.release(GOOD, "v1.0.0");
        install(&s.folder, &s.repository).unwrap();
        s.release(GOOD, "v1.1.0");
        std::fs::write(s.folder.join("clock/init.lua"), "-- mine\n").unwrap();
        assert!(update(&s.folder, "clock").unwrap_err().contains("edited"));
        assert!(remove(&s.folder, "clock").unwrap_err().contains("edited"));
        assert_eq!(s.code(), "-- mine\n");
        std::fs::create_dir(s.folder.join("own")).unwrap();
        assert!(remove(&s.folder, "own").unwrap_err().contains("manually"));
        assert_eq!(s.names(), ["clock", "own"]);
    }

    #[test]
    fn a_version_that_is_no_plugin_changes_nothing() {
        if lacks_git() {
            return;
        }
        let s = Stage::new("broken");
        s.release("version = \"1\"\napi = 999\n", "");
        assert!(install(&s.folder, &s.repository).unwrap_err().contains("newer version of the app"));
        assert!(s.names().is_empty());
        s.release(GOOD, "");
        install(&s.folder, &s.repository).unwrap();
        s.release("nonsense", "");
        assert!(update(&s.folder, "clock").is_err());
        s.release("version = \"1\"\napi = 1\nname = \"other\"\n", "");
        assert!(update(&s.folder, "clock").unwrap_err().contains("named other"));
        assert_eq!(s.names(), ["clock"]);
        assert!(install(&s.folder, s.root.join("gone").to_str().unwrap()).is_err());
        assert!(install(&s.folder, "ext::sh -c whoami").is_err());
        assert_eq!(s.names(), ["clock"]);
    }

    #[test]
    fn addresses_and_names() {
        assert_eq!(address("someone/ori-term-clock"), "https://github.com/someone/ori-term-clock");
        for own in ["https://example.org/a/b", "/home/x/y", "../x", "./x", "git@example.org:a/b", "C:\\x\\y"] {
            assert_eq!(address(own), own);
        }
        assert_eq!(["https://example.org/a/Ori-Term-Clock.git/", "git@example.org:my-clock", "/x/clock"].map(called), ["clock", "my_clock", "clock"]);
        assert_eq!(["v1.2.3", "1.2.3", "v1.2", "v1.2.3.4", "v1.2.3-rc1", "nightly"].map(version), [Some([1, 2, 3]), Some([1, 2, 3]), None, None, None, None]);
    }
}
