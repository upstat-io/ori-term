//! The shells of Linux and macOS, and the containers that people work in.

use crate::system::{Found, shown, shown_path};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// What the list of login shells has that is none, or that enters a container by itself.
const OTHERS: [&str; 9] = ["nologin", "false", "true", "tmux", "screen", "git-shell", "systemd-home-fallback-shell", "toolbox", "sync"];
/// Shells that people install without a word to the system.
const KNOWN: [&str; 6] = ["zsh", "fish", "nu", "pwsh", "elvish", "xonsh"];
/// Those that start as for a login when told so. Others would take it for a mistake.
const LOGIN: [&str; 10] = ["sh", "bash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "nu", "xonsh"];

/// Those of the system, the person's own first.
pub fn shells() -> Vec<Found> {
    let list = std::fs::read_to_string("/etc/shells").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // An app that was not started from a shell does not know of these.
    folders.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
    if let Some(home) = crate::system::home() {
        folders.extend([".local/bin", ".cargo/bin", ".nix-profile/bin"].map(|f| home.join(f)));
    }
    among(&list, Path::new(&ori_pty::shell()), &folders)
}

fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    path.is_absolute() && std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

fn among(list: &str, own: &Path, folders: &[PathBuf]) -> Vec<Found> {
    let listed = list.lines().map(str::trim).filter(|l| l.starts_with('/')).map(PathBuf::from);
    let known = KNOWN.iter().filter_map(|name| folders.iter().map(|f| f.join(name)).find(|p| is_program(p)));
    // Each once, by the file it is in the end: folders are links to others, and `sh` is
    // often one to a shell that has a name of its own.
    let (mut found, mut places): (Vec<PathBuf>, HashMap<PathBuf, usize>) = Default::default();
    for path in std::iter::once(own.to_path_buf()).chain(listed).chain(known) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
        if OTHERS.contains(&name) || path.to_str().is_none_or(|p| p.contains(char::is_control)) || !is_program(&path) {
            continue;
        }
        let Ok(file) = path.canonicalize() else { continue };
        match places.get(&file) {
            Some(at) if found[*at].file_name() != file.file_name() && path.file_name() == file.file_name() => found[*at] = path,
            Some(_) => {}
            None => {
                places.insert(file, found.len());
                found.push(path);
            }
        }
    }
    let shell = |path: &PathBuf| {
        let (name, path) = (path.file_name()?.to_str()?, path.to_str()?);
        let login = LOGIN.contains(&name).then(|| "-l".to_string());
        Some(Found { title: shown(name), detail: shown_path(path), command: std::iter::once(path.to_string()).chain(login).collect() })
    };
    found.iter().filter_map(shell).collect()
}

/// The containers of toolbox and distrobox. Whoever has neither is asked nothing, and
/// starts nothing.
pub fn containers() -> Vec<Found> {
    let folders: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    // SELinux refuses containers to a process that can gain no rights, and tells the person.
    let bound = std::fs::read_to_string("/proc/self/status").is_ok_and(|s| s.lines().any(|l| l.starts_with("NoNewPrivs:") && l.ends_with('1')));
    if bound { Vec::new() } else { boxes(&folders) }
}

fn boxes(folders: &[PathBuf]) -> Vec<Found> {
    let program = |name: &str| folders.iter().map(|f| f.join(name)).find(|p| is_program(p));
    let (toolbox, distrobox) = (program("toolbox"), program("distrobox"));
    if toolbox.is_none() && distrobox.is_none() {
        return Vec::new();
    }
    let Some(podman) = program("podman") else { return Vec::new() };
    // Its own list has what both write into the containers they make.
    let told = ori_pty::program(podman).args(["ps", "--all", "--format", "json"]).stdin(Stdio::null()).stderr(Stdio::null()).output();
    let told = told.ok().filter(|o| o.status.success()).and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or(Value::Null);
    listed(&told, toolbox.as_deref(), distrobox.as_deref())
}

/// The name of one can be nothing else than a name to the program that is given it.
fn is_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
}

fn listed(told: &Value, toolbox: Option<&Path>, distrobox: Option<&Path>) -> Vec<Found> {
    let one = |container: &Value| {
        let name = container["Names"][0].as_str().filter(|n| is_name(n))?;
        let labels = &container["Labels"];
        let (kind, program) = if labels["com.github.containers.toolbox"] == "true" {
            ("toolbox", toolbox?)
        } else if labels["manager"] == "distrobox" {
            ("distrobox", distrobox?)
        } else {
            return None;
        };
        let image = container["Image"].as_str().unwrap_or_default();
        Some(Found { title: shown(name), detail: shown(format!("{kind}  {image}").trim_end()), command: vec![program.to_str()?.into(), "enter".into(), name.into()] })
    };
    told.as_array().into_iter().flatten().filter_map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// Has another process write a program that a test starts. A file that this one had open
    /// for writing is busy to whatever another test starts at that moment, and cannot be run.
    fn write_program(path: &Path, text: &str) {
        let write = std::process::Command::new("/bin/sh").args(["-c", "printf '%s\\n' \"$1\" > \"$0\"; chmod 755 \"$0\""]).arg(path).arg(text).status();
        assert!(write.unwrap().success());
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.local/test").join(format!("installed-{name}-{}", std::process::id()));
            std::fs::create_dir_all(path.join("bin")).unwrap();
            Self(path.canonicalize().unwrap())
        }

        fn program(&self, name: &str, text: &str) -> PathBuf {
            let path = self.0.join("bin").join(name);
            write_program(&path, text);
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn each_shell_is_there_once_by_its_own_name() {
        let folder = Folder::new("each");
        let (bash, fish) = (folder.program("bash", ""), folder.program("fish", ""));
        for other in ["nologin", "tmux", "nu", "elvish"] {
            folder.program(other, "");
        }
        std::fs::write(folder.0.join("bin/zsh"), "no program").unwrap();
        symlink("bash", folder.0.join("bin/sh")).unwrap();
        symlink("bin", folder.0.join("link")).unwrap();
        let at = |p: &str| folder.0.join(p).display().to_string();
        let list = ["# a word", "", &at("link/sh"), &at("link/bash"), &at("bin/bash"), &at("bin/nologin"), &at("bin/tmux"), &at("bin/zsh"), &at("bin/gone"), "bash", &at("link/fish")].join("\n");
        let found = among(&list, &fish, &[folder.0.join("bin")]);
        let lines: Vec<_> = found.iter().map(|f| f.command.join(" ")).collect();
        // The person's own path is kept as it is: what it leads to changes with each update.
        assert_eq!(lines, [format!("{} -l", fish.display()), format!("{} -l", at("link/bash")), format!("{} -l", at("bin/nu")), at("bin/elvish")]);
        assert_eq!(found.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(), ["fish", "bash", "nu", "elvish"]);
        assert_eq!(among(&list, &bash, &[])[0].command[0], bash.display().to_string());
    }

    #[test]
    fn containers_are_asked_for_only_where_they_are_worked_in() {
        let folder = Folder::new("boxes");
        let asked = folder.0.join("asked");
        let json = r#"[{"Names":["dev"],"Image":"fedora:44","Labels":{"com.github.containers.toolbox":"true"}},
            {"Names":["arch"],"Image":"arch","Labels":{"manager":"distrobox"}},
            {"Names":["database"],"Labels":{"a":"b"}},{"Names":["none"],"Labels":null},{"Names":[]},
            {"Names":["--root"],"Labels":{"manager":"distrobox"}},{"Names":["a b"],"Labels":{"manager":"distrobox"}}]"#;
        folder.program("podman", &format!("#!/bin/sh\necho \"$@\" >> '{}'\ncat <<'END'\n{json}\nEND\n", asked.display()));
        let bin = [folder.0.join("bin")];
        assert!(boxes(&bin).is_empty() && !asked.exists());
        folder.program("toolbox", "");
        let lines = |found: Vec<Found>| found.iter().map(|f| f.command[1..].join(" ")).collect::<Vec<_>>();
        assert_eq!(lines(boxes(&bin)), ["enter dev"]);
        folder.program("distrobox", "");
        assert_eq!(lines(boxes(&bin)), ["enter dev", "enter arch"]);
        assert_eq!(std::fs::read_to_string(&asked).unwrap(), "ps --all --format json\n".repeat(2));
        folder.program("podman", "#!/bin/sh\necho no; exit 1\n");
        assert!(boxes(&bin).is_empty());
    }
}
