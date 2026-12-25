//! The shells of Windows, and the systems of WSL. All of it is read from the registry and
//! the disk. No program is started for it: `wsl.exe --list` starts a service, and hangs if
//! that does.

use crate::installed::{Found, shown, shown_path};
use serde_json::Value;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW};

const SYSTEMS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
/// Systems that programs keep for themselves. Nobody works in them.
const KEPT: [&str; 3] = ["docker-desktop", "rancher-desktop", "podman-machine"];
/// More than anybody has. The registry is written by others.
const MOST: u32 = 200;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn text(root: HKEY, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut value = [0u16; 1024];
    let mut size = size_of_val(&value) as u32;
    // SAFETY: the names end with a zero, and it writes no more than `size` bytes.
    let code = unsafe { RegGetValueW(root, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), value.as_mut_ptr().cast(), &mut size) };
    let length = value.iter().position(|c| *c == 0)?;
    (code == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&value[..length])).filter(|t| !t.is_empty())
}

/// The names of the keys in one.
fn keys(root: HKEY, key: &str) -> Vec<String> {
    let (key, mut open) = (wide(key), std::ptr::null_mut());
    // SAFETY: the name ends with a zero, and one handle is written.
    if unsafe { RegOpenKeyExW(root, key.as_ptr(), 0, KEY_READ, &mut open) } != ERROR_SUCCESS {
        return Vec::new();
    }
    let mut names = Vec::new();
    for index in 0..MOST {
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        // SAFETY: it writes no more than `length` signs, and takes nothing for the rest.
        let code = unsafe { RegEnumKeyExW(open, index, name.as_mut_ptr(), &mut length, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
        if code != ERROR_SUCCESS {
            break;
        }
        names.push(String::from_utf16_lossy(&name[..length as usize]));
    }
    // SAFETY: opened above and closed once.
    unsafe { RegCloseKey(open) };
    names
}

fn variable(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute())
}

/// The folders that programs are looked for in. One that is not named whole would mean the
/// folder the app is in at that moment, where anybody may have put a program.
fn folders(path: &OsStr) -> Vec<PathBuf> {
    std::env::split_paths(path).filter(|p| p.is_absolute()).collect()
}

fn found(title: impl Into<String>, program: &Path, arguments: &[&str]) -> Option<Found> {
    let path = program.to_str()?.to_string();
    let command = std::iter::once(path.clone()).chain(arguments.iter().map(|a| a.to_string())).collect();
    Some(Found { title: title.into(), detail: shown_path(&path), command })
}

pub fn shells() -> Vec<Found> {
    let system = variable("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()).join("System32");
    let folders = folders(&std::env::var_os("PATH").unwrap_or_default());
    let named = |name: &str| folders.iter().map(|f| f.join(name)).find(|p| p.is_file());
    let mut all = powershells(&folders);
    let old = system.join(r"WindowsPowerShell\v1.0\powershell.exe");
    all.extend(found("Windows PowerShell", &old, &[]).filter(|_| old.is_file()));
    all.extend(found("Command Prompt", &system.join("cmd.exe"), &[]));
    all.extend(git(named("git.exe")).and_then(|bash| found("Git Bash", &bash, &["--login", "-i"])));
    all.extend(named("nu.exe").and_then(|nu| found("nu", &nu, &[])));
    // Named with its path, so that no other program of that name can take its place.
    let wsl = system.join("wsl.exe");
    let names = keys(HKEY_CURRENT_USER, SYSTEMS).into_iter().filter_map(|key| text(HKEY_CURRENT_USER, &format!(r"{SYSTEMS}\{key}"), "DistributionName"));
    let mut names: Vec<_> = names.filter(|n| is_wanted(n)).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    all.extend(names.iter().filter_map(|name| Some(Found { title: shown(name), detail: "WSL".into(), ..found("", &wsl, &["-d", name])? })));
    let instances = variable("ProgramData").map(|p| p.join(r"Microsoft\VisualStudio\Packages\_Instances"));
    all.extend(instances.map(|i| studios(&i, &old, &system.join("cmd.exe"))).unwrap_or_default());
    all
}

/// The prompts of each Visual Studio, which are the shells of Windows with its tools on the
/// path. They stay in the folder they start in, unlike those of its own menu.
fn studios(instances: &Path, powershell: &Path, cmd: &Path) -> Vec<Found> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(instances).into_iter().flatten().flatten() {
        let state = std::fs::File::open(entry.path().join("state.json")).ok().and_then(|f| {
            use std::io::Read;
            serde_json::from_reader::<_, Value>(f.take(1 << 20)).ok()
        });
        let id = entry.file_name().to_string_lossy().into_owned();
        // What was removed by hand may have left this behind.
        let state = state.filter(|s| s["installationPath"].as_str().is_some_and(|p| Path::new(p).is_dir()));
        all.extend(state.and_then(|s| studio(&id, &s, powershell, cmd)).into_iter().flatten());
    }
    all
}

fn studio(id: &str, state: &Value, powershell: &Path, cmd: &Path) -> Option<[Found; 2]> {
    let place = state["installationPath"].as_str()?;
    // Both shells read their command as code, in which these mean something.
    let harmless = place.as_bytes().get(1) == Some(&b':') && place.chars().all(|c| c.is_alphanumeric() || r" \:()_-.+".contains(c));
    if !harmless || id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let year = shown(state["catalogInfo"]["productLineVersion"].as_str().unwrap_or_default());
    let machine = if cfg!(target_arch = "aarch64") { "-arch=arm64 -host_arch=arm64" } else { "-arch=x64 -host_arch=x64" };
    let enter = format!(r"Import-Module '{place}\Common7\Tools\Microsoft.VisualStudio.DevShell.dll'; Enter-VsDevShell {id} -SkipAutomaticLocation -DevCmdArguments '{machine}'");
    // After a word, cmd leaves the quotes around a path with spaces and brackets alone.
    let batch = format!(r"{place}\Common7\Tools\VsDevCmd.bat");
    let mut call = vec!["/k", "call", &batch, "-startdir=none"];
    call.extend(machine.split(' '));
    let of = |title: &str, program, arguments: &[&str]| Some(Found { detail: shown_path(place), ..found(format!("{title} {year}").trim_end(), program, arguments)? });
    Some([of("Developer PowerShell", powershell, &["-NoExit", "-Command", &enter])?, of("Developer Command Prompt", cmd, &call)?])
}

/// Others are systems that a program keeps, or names that could be taken for an option.
fn is_wanted(name: &str) -> bool {
    let kept = KEPT.iter().any(|k| name.to_lowercase().starts_with(k));
    !kept && !name.starts_with('-') && !name.contains(|c: char| c.is_control() || c == '"')
}

/// The newest first, and those for trying out after the others.
fn powershells(folders: &[PathBuf]) -> Vec<Found> {
    let mut all: Vec<(bool, u32, String, PathBuf)> = Vec::new();
    for root in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].into_iter().filter_map(variable) {
        for entry in std::fs::read_dir(root.join("PowerShell")).into_iter().flatten().flatten() {
            let (folder, program) = (entry.file_name().to_string_lossy().into_owned(), entry.path().join("pwsh.exe"));
            let Ok(version) = folder.split('-').next().unwrap_or_default().parse() else { continue };
            if program.is_file() && !all.iter().any(|a| a.3 == program) {
                let early = folder.contains("preview");
                all.push((early, version, format!("PowerShell {version}{}", if early { " preview" } else { "" }), program));
            }
        }
    }
    let alias = variable("LOCALAPPDATA").map(|l| l.join(r"Microsoft\WindowsApps\pwsh.exe"));
    // The one from the store is an alias, which cannot be looked into.
    let alias = alias.filter(|a| std::fs::symlink_metadata(a).is_ok());
    let on_path = folders.iter().map(|f| f.join("pwsh.exe")).find(|p| p.is_file());
    if all.iter().all(|a| a.0) {
        all.extend(alias.or(on_path).map(|p| (false, 0, "PowerShell".into(), p)));
    }
    all.sort_by_key(|a| (a.0, std::cmp::Reverse(a.1)));
    all.iter().filter_map(|(_, _, title, program)| found(title.as_str(), program, &["-NoLogo"])).collect()
}

/// The bash of Git for Windows: the one that sets up its tools, and no window of its own.
fn git(on_path: Option<PathBuf>) -> Option<PathBuf> {
    let told = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].map(|root| text(root, r"Software\GitForWindows", "InstallPath").map(PathBuf::from));
    let usual = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"].map(|v| variable(v).map(|f| f.join("Git")));
    let own = variable("LOCALAPPDATA").map(|l| l.join(r"Programs\Git"));
    let scoop = variable("USERPROFILE").map(|u| u.join(r"scoop\apps\git\current"));
    // It stands in `cmd` or `bin`, and another may have been put on the path by hand.
    let beside = on_path.and_then(|g| Some(g.parent()?.parent()?.to_path_buf()));
    let all = told.into_iter().chain(usual).chain([own, scoop, beside]).flatten().filter(|f| f.is_absolute());
    all.map(|folder| folder.join(r"bin\bash.exe")).find(|bash| bash.is_file())
}

/// Nobody was found to work in containers of toolbox or distrobox here.
pub fn containers() -> Vec<Found> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn systems_that_programs_keep_are_left_out() {
        for name in ["docker-desktop", "docker-desktop-data", "rancher-desktop", "podman-machine-default", "-e", "a\"b", "a\nb"] {
            assert!(!is_wanted(name), "{name}");
        }
        assert!(is_wanted("Ubuntu-24.04") && is_wanted("docker"));
    }

    #[test]
    fn the_prompts_of_visual_studio_are_told_no_code_of_others() {
        let of = |place: &str, id: &str| studio(id, &json!({ "installationPath": place, "catalogInfo": { "productLineVersion": "2022" } }), Path::new("powershell.exe"), Path::new("cmd.exe"));
        let [shell, prompt] = of(r"C:\Program Files (x86)\VS\2022", "6dff5f18").unwrap();
        assert_eq!((shell.title.as_str(), prompt.title.as_str()), ("Developer PowerShell 2022", "Developer Command Prompt 2022"));
        assert_eq!(prompt.command[..4], ["cmd.exe", "/k", "call", r"C:\Program Files (x86)\VS\2022\Common7\Tools\VsDevCmd.bat"]);
        for bad in [r"C:\a'; calc; '", r"C:\a\u{2019}b", r"C:\a&calc", r"C:\%PATH%", r"\\host\share", r"C:\a^b", "C:\\a\nb", ""] {
            assert!(of(bad, "6dff5f18").is_none(), "{bad:?}");
        }
        assert!(of(r"C:\VS", "a b").is_none() && of(r"C:\VS", "").is_none());
    }

    #[test]
    fn a_visual_studio_is_found_in_a_folder_with_a_long_name() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/studios-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let root = PathBuf::from(root.canonicalize().unwrap().to_str().unwrap().trim_start_matches(r"\\?\"));
        let place = root.join("Microsoft Visual Studio and more words than are shown").join("2022");
        for (id, place) in [("6dff5f18", place.clone()), ("gone", root.join("gone"))] {
            std::fs::create_dir_all(root.join("told").join(id)).unwrap();
            std::fs::write(root.join("told").join(id).join("state.json"), json!({ "installationPath": place }).to_string()).unwrap();
        }
        std::fs::create_dir_all(&place).unwrap();
        let all = studios(&root.join("told"), Path::new("powershell.exe"), Path::new("cmd.exe"));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(all.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(), ["Developer PowerShell", "Developer Command Prompt"]);
        assert!(all.iter().all(|f| f.detail.ends_with(r"\2022")), "{all:?}");
    }

    #[test]
    fn what_comes_with_windows_is_found() {
        let titles: Vec<_> = shells().into_iter().map(|f| f.title).collect();
        assert!(["Windows PowerShell", "Command Prompt"].iter().all(|t| titles.iter().any(|f| f == t)), "{titles:?}");
    }

    #[test]
    fn every_program_is_named_by_its_whole_path() {
        let path = r#".;;bin;\tools;C:here;C:\Tools;"C:\one;two";"here";"C:here""#;
        assert_eq!(folders(OsStr::new(path)), [r"C:\Tools", r"C:\one;two"].map(PathBuf::from));
        for f in shells() {
            assert!(Path::new(&f.command[0]).is_absolute(), "{:?}", f.command);
        }
    }
}
