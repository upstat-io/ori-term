//! What runs on a terminal besides a shell that waits for a command, for asking before
//! it is ended.

const SHELLS: [&str; 17] = ["sh", "bash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "csh", "tcsh", "nu", "elvish", "xonsh", "ion", "pwsh", "powershell", "cmd"];

/// The name of a program, of the path or the name it was started by. Login shells have
/// a dash before it.
fn stem(program: &str) -> &str {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).trim_start_matches('-');
    let end = name.len().saturating_sub(4);
    if name.get(end..).is_some_and(|e| [".exe", ".com"].iter().any(|ending| e.eq_ignore_ascii_case(ending))) { &name[..end] } else { name }
}

/// The name of the program, unless it is a shell that waits. `first` is the one the
/// terminal was opened for, and may have been told where its settings are.
fn at_work(name: &str, arguments: &[String], first: bool) -> Option<String> {
    let name = stem(name);
    let waits = SHELLS.iter().any(|s| s.eq_ignore_ascii_case(name)) && !arguments.iter().skip(1).any(|a| a == "-c" || !first && !a.starts_with('-'));
    (!waits && !name.is_empty()).then(|| name.to_string())
}

/// What is in the foreground, where `first` is what the terminal was opened for.
#[cfg(unix)]
pub fn on(first: Option<u32>, foreground: u32) -> Option<String> {
    let arguments = arguments(foreground)?;
    at_work(arguments.first()?, &arguments, first == Some(foreground))
}

#[cfg(target_os = "linux")]
fn arguments(pid: u32) -> Option<Vec<String>> {
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let line = line.strip_suffix(&[0]).unwrap_or(&line);
    Some(line.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
}

#[cfg(target_os = "macos")]
fn arguments(pid: u32) -> Option<Vec<String>> {
    let mut name = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    let mut line = vec![0_u8; 1 << 20];
    let mut size = line.len();
    // SAFETY: the system writes at most `size` bytes, and says how many it did.
    let failed = unsafe { libc::sysctl(name.as_mut_ptr(), name.len() as u32, line.as_mut_ptr().cast(), &mut size, std::ptr::null_mut(), 0) };
    if failed != 0 {
        return None;
    }
    // Their number, the path of the program, zeros, and then each with a zero after it.
    let (count, rest) = line.get(..size)?.split_first_chunk::<4>()?;
    let path = rest.iter().position(|b| *b == 0)?;
    let start = path + rest[path..].iter().position(|b| *b != 0)?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    Some(rest[start..].split(|b| *b == 0).take(count).map(|a| String::from_utf8_lossy(a).into_owned()).collect())
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn arguments(_: u32) -> Option<Vec<String>> {
    None
}

/// The name of what a program started last, of all processes with their number, their
/// parent's and their name. Only children count: numbers are used again there, so the
/// parents of parents can be a ring.
#[cfg(any(windows, test))]
fn started_by(first: u32, all: impl Iterator<Item = (u32, u32, String)>) -> Option<String> {
    let (mut own, mut child) = (None, None);
    for (number, parent, name) in all {
        if number == first {
            own = Some(name);
        } else if parent == first && !name.eq_ignore_ascii_case("conhost.exe") {
            child = Some(name);
        }
    }
    child.map(|name| stem(&name).to_string()).or_else(|| at_work(&own?, &[], true))
}

/// Windows has no foreground: whatever the first program has started and still runs is
/// taken for it, the latest if there are several.
#[cfg(windows)]
pub fn on(first: Option<u32>, _: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    let first = first?;
    // SAFETY: no pointers are passed.
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if all == INVALID_HANDLE_VALUE {
        return None;
    }
    // SAFETY: plain numbers, for which zeros are valid.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut found = Vec::new();
    // SAFETY: the entry says how large it is, and the snapshot is open.
    let mut more = unsafe { Process32FirstW(all, &mut entry) } != 0;
    while more {
        let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
        if [entry.th32ProcessID, entry.th32ParentProcessID].contains(&first) {
            found.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..end])));
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(all, &mut entry) } != 0;
    }
    // SAFETY: opened above and closed once.
    unsafe { CloseHandle(all) };
    started_by(first, found.into_iter())
}

#[cfg(test)]
mod tests {
    use super::{at_work, started_by};

    #[test]
    fn processes_whose_parents_are_a_ring_are_no_trouble() {
        let of = |all: &[(u32, u32, &str)]| started_by(1, all.iter().map(|(n, p, name)| (*n, *p, name.to_string())));
        assert_eq!(of(&[(1, 3, "cmd.exe"), (2, 1, "python.exe"), (3, 2, "node.exe")]).as_deref(), Some("python"));
        // One that is its own parent, and one that lost its shell.
        assert_eq!(of(&[(1, 1, "cmd.exe"), (5, 1, "conhost.exe")]), None);
        assert_eq!(of(&[(7, 7, "vim.exe")]), None);
    }

    #[test]
    fn a_shell_that_waits_is_nothing_at_work() {
        let on = |line: &str, first| {
            let arguments: Vec<String> = line.split(' ').map(String::from).collect();
            at_work(&arguments[0], &arguments, first)
        };
        for waits in ["-zsh", "/bin/bash", "bash --norc", "C:\\Windows\\System32\\cmd.exe", "PowerShell.EXE", "bash --rcfile /etc/x"] {
            assert_eq!(on(waits, true), None, "{waits}");
        }
        assert_eq!(on("fish", false), None);
        for (line, name) in [("vim notes", "vim"), ("/usr/bin/ssh host", "ssh"), ("bash -c work", "bash"), ("cargo.exe build", "cargo"), ("more.com a.txt", "more"), ("-", "")] {
            assert_eq!(on(line, true).unwrap_or_default(), name, "{line}");
        }
        assert_eq!(on("bash build.sh", false).as_deref(), Some("bash"));
    }

    #[cfg(unix)]
    #[test]
    fn what_runs_is_named() {
        let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        // It answers once it is the program it says it is.
        use std::io::{Read, Write};
        child.stdin.as_mut().unwrap().write_all(b"x").unwrap();
        child.stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();
        assert_eq!(super::on(None, child.id()).as_deref(), Some("cat"));
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
