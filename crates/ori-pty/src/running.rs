//! What runs on a terminal besides a shell that waits for a command, for asking before
//! it is ended.

#[cfg(windows)]
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The number of a process, that of its parent, and its name.
#[cfg(any(windows, test))]
type Process = (u32, u32, String);

/// All processes there were at one time, which is counted as Windows counts it.
#[cfg(windows)]
#[derive(Debug)]
struct Listed {
    all: Vec<Process>,
    at: u64,
}

/// A program at work, and what it was told when it was started.
#[derive(Clone, PartialEq, Eq)]
pub struct Running {
    pub name: String,
    /// Each by itself, without the name before them. None if the system does not say.
    pub arguments: Option<Vec<String>>,
}

/// Arguments can hold secrets, so nothing prints them.
impl std::fmt::Debug for Running {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(out, "{} with {:?} arguments", self.name, self.arguments.as_ref().map(Vec::len))
    }
}

/// Asks what runs, on one terminal or on several, for somebody who does not wait longer than this
/// for all of them together. Windows can only list every process there is, and does so once for
/// each question.
#[derive(Debug, Clone)]
pub struct Question {
    until: Instant,
    #[cfg(windows)]
    all: Arc<OnceLock<Option<Listed>>>,
}

impl Question {
    pub fn within(limit: Duration) -> Self {
        Self {
            until: Instant::now() + limit,
            #[cfg(windows)]
            all: Arc::default(),
        }
    }

    pub fn left(&self) -> Duration {
        self.until.saturating_duration_since(Instant::now())
    }

    #[cfg(windows)]
    fn processes(&self) -> Option<&Listed> {
        self.all.get_or_init(processes).as_ref()
    }
}

/// Shells of Unix. On Windows they come with Git, MSYS2 and Cygwin.
const OF_UNIX: [&str; 10] = ["sh", "bash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "csh", "tcsh"];
const OTHERS: [&str; 7] = ["nu", "elvish", "xonsh", "ion", "pwsh", "powershell", "cmd"];

fn is_one_of(shells: &[&str], name: &str) -> bool {
    shells.iter().any(|s| s.eq_ignore_ascii_case(name))
}

fn is_shell(name: &str) -> bool {
    is_one_of(&OF_UNIX, name) || is_one_of(&OTHERS, name)
}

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
    let has_work = if name.eq_ignore_ascii_case("cmd") {
        // What follows one of these is a command, and after the last of them it waits for more.
        let does = arguments.iter().filter_map(|a| a.get(..2)).find(|a| ["/c", "/r", "/k"].iter().any(|d| d.eq_ignore_ascii_case(a)));
        does.is_some_and(|d| !d.eq_ignore_ascii_case("/k"))
    } else {
        arguments.iter().any(|a| a == "-c" || !first && !a.starts_with('-'))
    };
    ((has_work || !is_shell(name)) && !name.is_empty()).then(|| name.to_string())
}

/// What is in the foreground, where `first` is what the terminal was opened for.
#[cfg(unix)]
pub fn on(first: Option<u32>, foreground: u32, question: &Question) -> Option<String> {
    with_arguments(first, foreground, question).map(|r| r.name)
}

/// The same with what it was told.
#[cfg(unix)]
pub fn with_arguments(first: Option<u32>, foreground: u32, _: &Question) -> Option<Running> {
    let mut arguments = arguments(foreground)?;
    let program = (!arguments.is_empty()).then(|| arguments.remove(0))?;
    Some(Running { name: at_work(&program, &arguments, first == Some(foreground))?, arguments: Some(arguments) })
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

/// The arguments in a command line, which on Windows is one text that each program takes apart
/// itself. These are the rules of Microsoft's C library ("Parsing C command-line arguments"), which
/// most programs go by. `CommandLineToArgvW` differs only in two quotes inside quotes, and would
/// need another part of Windows loaded.
#[cfg(any(windows, test))]
fn split(line: &str) -> Vec<String> {
    let is_space = |c: &char| matches!(c, ' ' | '\t');
    let mut signs = line.chars().peekable();
    // A backslash means nothing more in the name of the program.
    let mut quoted = false;
    while signs.next_if(|c| quoted || !is_space(c)).is_some_and(|c| {
        quoted ^= c == '"';
        true
    }) {}
    let mut all = Vec::new();
    loop {
        while signs.next_if(is_space).is_some() {}
        if signs.peek().is_none() {
            return all;
        }
        let (mut argument, mut quoted) = (String::new(), false);
        while let Some(c) = signs.next_if(|c| quoted || !is_space(c)) {
            let mut slashes = usize::from(c == '\\');
            if slashes > 0 {
                while signs.next_if_eq(&'\\').is_some() {
                    slashes += 1;
                }
                // They are plain letters unless a quote follows.
                let before_quote = signs.peek() == Some(&'"');
                argument.extend(std::iter::repeat_n('\\', if before_quote { slashes / 2 } else { slashes }));
                if before_quote && slashes % 2 == 1 {
                    argument.extend(signs.next());
                }
            } else if c != '"' {
                argument.push(c);
            } else if quoted && signs.next_if_eq(&'"').is_some() {
                argument.push('"');
            } else {
                quoted = !quoted;
            }
        }
        all.push(argument);
    }
}

#[cfg(any(windows, test))]
fn is_host(name: &str) -> bool {
    name.eq_ignore_ascii_case("conhost.exe")
}

/// What single processes are asked, which costs more than to look at the list of all.
#[cfg(any(windows, test))]
struct Asks<'a> {
    /// What it was told when it was started, without its name.
    arguments: &'a dyn Fn(u32) -> Option<Vec<String>>,
    /// Which console it is on.
    console: &'a dyn Fn(u32) -> Option<usize>,
}

/// The number and the name of what runs in a terminal that was opened for `first`: what that
/// started last, or itself. All processes come in the order in which they were started.
#[cfg(any(windows, test))]
fn started_by(first: u32, all: &[Process], asks: &Asks) -> Option<(u32, String)> {
    let place = all.iter().position(|(number, ..)| *number == first);
    let own = place.map_or("", |at| stem(&all[at].2));
    let found = below(first, own, first, all, asks);
    if found.is_some() || !is_one_of(&OF_UNIX, own) {
        return found;
    }
    // A shell of Git starts a copy of itself, and that starts the program. If the program is one
    // of Git too, as its vim and its ssh are, the copy ends at once and nobody seems to have started
    // it. It is still on the console of the shell.
    let console = (asks.console)(first)?;
    let later = all.iter().enumerate().skip(place? + 1).rev();
    later.filter(|(at, (number, parent, name))| {
        // A parent that was started later is another one with its number.
        let is_alone = !all[..*at].iter().any(|(number, ..)| number == parent);
        is_alone && !is_host(name) && (asks.console)(*number) == Some(console)
    })
    .find_map(|(_, (number, _, name))| {
        let name = stem(name);
        if is_shell(name) { below(*number, name, first, all, asks) } else { Some((*number, name.to_string())) }
    })
}

/// The same for what descends from one process of that terminal. Shells that started the same
/// shell are passed over: Git's do so for each program, and a person may on purpose.
#[cfg(any(windows, test))]
fn below(from: u32, own: &str, first: u32, all: &[Process], asks: &Asks) -> Option<(u32, String)> {
    // Numbers are used again, so the parents of parents can be a ring.
    let (mut at, mut seen) = (from, vec![from]);
    while let Some((number, _, name)) = all.iter().rev().find(|(number, parent, name)| *parent == at && !seen.contains(number) && !is_host(name)) {
        let name = stem(name);
        if !is_shell(own) || !name.eq_ignore_ascii_case(own) {
            return Some((*number, name.to_string()));
        }
        at = *number;
        seen.push(at);
    }
    if at == first {
        return Some((at, at_work(own, &[], true)?));
    }
    // One that does not say whether it waits is taken to be at work, so that nobody ends it unasked.
    let Some(arguments) = (asks.arguments)(at) else { return Some((at, own.to_string())) };
    // A copy of the first was told the same.
    let is_first = !arguments.is_empty() && (asks.arguments)(first).as_ref() == Some(&arguments);
    Some((at, at_work(own, &arguments, is_first)?))
}

/// The names of a process and of all that descend from it, as told by all processes there are.
/// Empty if it is not among them.
#[cfg(any(windows, test))]
fn descent(first: u32, all: &[Process]) -> Vec<String> {
    let (mut names, mut left, mut seen) = (Vec::new(), vec![first], std::collections::BTreeSet::from([first]));
    while let Some(next) = left.pop() {
        match all.iter().find(|(number, ..)| *number == next) {
            Some((.., name)) => names.push(stem(name).to_string()),
            None => return Vec::new(),
        }
        let children = all.iter().filter(|(_, parent, name)| *parent == next && !is_host(name));
        left.extend(children.map(|(number, ..)| *number).filter(|n| seen.insert(*n)));
    }
    names
}

/// The names of a process and of all that descend from it, the first one before the others. Any of
/// them may read what is typed, as Windows does not say which. Empty if that cannot be known.
#[cfg(windows)]
pub fn family(first: u32) -> Vec<String> {
    processes().map(|listed| descent(first, &listed.all)).unwrap_or_default()
}

/// Elsewhere the system says which program is in the foreground.
#[cfg(not(windows))]
pub fn family(_: u32) -> Vec<String> {
    Vec::new()
}

/// Windows has no foreground: whatever the first program has started and still runs is
/// taken for it, the latest if there are several.
#[cfg(windows)]
pub fn on(first: Option<u32>, _: u32, question: &Question) -> Option<String> {
    question.processes()?.started_by(first?).map(|(_, name)| name)
}

/// The same with what it was told, for which that one process is asked.
#[cfg(windows)]
pub fn with_arguments(first: Option<u32>, _: u32, question: &Question) -> Option<Running> {
    let listed = question.processes()?;
    let (number, name) = listed.started_by(first?)?;
    Some(Running { name, arguments: arguments(number, listed.at) })
}

#[cfg(windows)]
impl Listed {
    fn started_by(&self, first: u32) -> Option<(u32, String)> {
        started_by(first, &self.all, &Asks { arguments: &|number| arguments(number, self.at), console: &|number| console(number, self.at) })
    }
}

#[cfg(windows)]
fn arguments(number: u32, at: u64) -> Option<Vec<String>> {
    command_line(number, at).map(|line| split(&line))
}

#[cfg(windows)]
fn counted(time: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// A process that is open to be asked what everybody may know.
#[cfg(windows)]
struct Opened(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Opened {
    /// None if it was not there at that time: its number may have gone to another since.
    fn new(number: u32, at: u64) -> Option<Self> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY: no pointers are passed.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, number) };
        if handle.is_null() {
            return None;
        }
        let process = Self(handle);
        let [mut began, mut ended, mut kernel, mut user] = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        // SAFETY: each is written once, and the process is open.
        let told = unsafe { GetProcessTimes(process.0, &mut began, &mut ended, &mut kernel, &mut user) } != 0;
        (told && counted(began) <= at).then_some(process)
    }
}

#[cfg(windows)]
impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: opened above and closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

/// The console a process is on, by the number of the program that serves it. Microsoft documents
/// this nowhere. `GetConsoleProcessList` is, but tells only of the console one is on oneself.
#[cfg(windows)]
fn console(number: u32, at: u64) -> Option<usize> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
    const HOST: PROCESSINFOCLASS = 49;
    let (process, mut host) = (Opened::new(number, at)?, 0_usize);
    // SAFETY: it writes one number of this size.
    let status = unsafe { NtQueryInformationProcess(process.0, HOST, (&raw mut host).cast(), size_of::<usize>() as u32, std::ptr::null_mut()) };
    // The two lowest bits are no part of the number. Without the first it is that of the parent, and
    // a program that has let go of its console, as those that wait in the background do, has none.
    (status >= 0 && host & 1 == 1 && host > 3).then_some(host)
}

/// How a process was started, if it was there at that time. The system is asked for the text, as
/// it has allowed since Windows 8.1. To read it from the memory of the process would take more
/// rights than one has over many of them.
#[cfg(windows)]
fn command_line(number: u32, at: u64) -> Option<String> {
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
    use windows_sys::Win32::Foundation::UNICODE_STRING;

    /// Its length is told in 16 bits, and what tells it comes before it.
    const MOST: u32 = 1 << 17;

    let process = Opened::new(number, at)?;
    let mut size = 0;
    // SAFETY: there is no room to write to, so only the size that it takes is told.
    unsafe { NtQueryInformationProcess(process.0, ProcessCommandLineInformation, std::ptr::null_mut(), 0, &mut size) };
    if !(size_of::<UNICODE_STRING>() as u32..=MOST).contains(&size) {
        return None;
    }
    // Numbers of this size stand where the system wants its own to stand.
    let mut answer = vec![0_u64; (size as usize).div_ceil(8)];
    // SAFETY: the system writes at most `size` bytes, for which there is room.
    let status = unsafe { NtQueryInformationProcess(process.0, ProcessCommandLineInformation, answer.as_mut_ptr().cast(), size, &mut size) };
    if status < 0 {
        return None;
    }
    // SAFETY: it is large enough, stands where it may, and any numbers are valid.
    let text = unsafe { answer.as_ptr().cast::<UNICODE_STRING>().read() };
    // The text comes behind it. Its address is only reckoned with, so that a wrong one does no harm.
    let start = (text.Buffer as usize).checked_sub(answer.as_ptr() as usize)?;
    let bytes: Vec<u8> = answer.iter().flat_map(|n| n.to_ne_bytes()).collect();
    let text = bytes.get(start..start.checked_add(text.Length as usize)?)?;
    let wide: Vec<u16> = text.chunks_exact(2).map(|b| u16::from_ne_bytes([b[0], b[1]])).collect();
    Some(String::from_utf16_lossy(&wide))
}

#[cfg(windows)]
fn processes() -> Option<Listed> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    use windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
    // SAFETY: no pointers are passed.
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if all == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut at = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: it only writes the time there.
    unsafe { GetSystemTimePreciseAsFileTime(&mut at) };
    // SAFETY: plain numbers, for which zeros are valid.
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut found = Vec::new();
    // SAFETY: the entry says how large it is, and the snapshot is open.
    let mut more = unsafe { Process32FirstW(all, &mut entry) } != 0;
    while more {
        let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
        found.push((entry.th32ProcessID, entry.th32ParentProcessID, String::from_utf16_lossy(&entry.szExeFile[..end])));
        // SAFETY: as above.
        more = unsafe { Process32NextW(all, &mut entry) } != 0;
    }
    // SAFETY: opened above and closed once.
    unsafe { CloseHandle(all) };
    Some(Listed { all: found, at: counted(at) })
}

#[cfg(test)]
mod tests {
    use super::{Asks, Running, at_work, descent, split, started_by};

    #[test]
    fn a_command_line_of_windows_is_taken_apart_as_programs_do() {
        for (line, arguments) in [
            // Those of Microsoft's table.
            (r#"x "a b c" d e"#, &["a b c", "d", "e"][..]),
            (r#"x "ab\"c" "\\" d"#, &["ab\"c", "\\", "d"]),
            (r#"x a\\\b d"e f"g h"#, &[r"a\\\b", "de fg", "h"]),
            (r#"x a\\\"b c d"#, &[r#"a\"b"#, "c", "d"]),
            (r#"x a\\\\"b c" d e"#, &[r"a\\b c", "d", "e"]),
            (r#"x a"b"" c d"#, &[r#"ab" c d"#]),
            // The name of the program goes by rules of its own.
            (r#""C:\a b\" -l ann"#, &["-l", "ann"]),
            (r#"C:\"a b"\x.exe host"#, &["host"]),
            ("x  \t host \t", &["host"]),
            (r#"x "" "a"#, &["", "a"]),
            (r"x C:\dir\ é日", &[r"C:\dir\", "é日"]),
            ("x", &[]),
            ("", &[]),
            (r#"" x"#, &[]),
        ] {
            assert_eq!(split(line), arguments, "{line}");
        }
    }

    #[test]
    fn what_a_program_was_told_is_not_printed() {
        let running = Running { name: "ssh".into(), arguments: Some(vec!["hush".into()]) };
        assert_eq!(format!("{running:?}"), "ssh with Some(1) arguments");
    }

    #[test]
    fn all_that_descend_from_a_process_are_found_however_deep() {
        let of = |all: &[(u32, u32, &str)]| {
            let mut names = descent(1, &all.iter().map(|(n, p, name)| (*n, *p, name.to_string())).collect::<Vec<_>>());
            // Only the place of the first is told.
            names.get_mut(1..).unwrap_or_default().sort();
            names.join(" ")
        };
        assert_eq!(of(&[(1, 9, "powershell.exe"), (2, 1, "cmd.exe"), (3, 2, "powershell.exe"), (4, 1, "conhost.exe"), (9, 0, "explorer.exe")]), "powershell cmd powershell");
        assert_eq!(of(&[(3, 2, "cmd.exe"), (2, 1, "bash.exe"), (1, 9, "bash.exe")]), "bash bash cmd");
        assert_eq!(of(&[(1, 9, "cmd.exe"), (2, 1, "vim.exe"), (3, 1, "node.exe")]), "cmd node vim");
        // Numbers are used again, so the first may seem to descend from its own child or itself.
        assert_eq!(of(&[(1, 3, "cmd.exe"), (2, 1, "python.exe"), (3, 2, "node.exe")]), "cmd node python");
        assert_eq!(of(&[(1, 1, "cmd.exe")]), "cmd");
        assert_eq!(of(&[(2, 1, "cmd.exe")]), "", "the first has ended");
        assert_eq!(of(&[]), "");
    }

    #[test]
    fn processes_whose_parents_are_a_ring_are_no_trouble() {
        let of = |all: &[(u32, u32, &'static str)]| found(&all.iter().map(|(n, p, name)| (*n, *p, *name, 5, Some(""))).collect::<Vec<_>>());
        assert_eq!(of(&[(1, 3, "bash.exe"), (2, 1, "bash.exe"), (3, 2, "bash.exe")]), None);
        assert_eq!(of(&[(1, 3, "cmd.exe"), (2, 1, "python.exe"), (3, 2, "node.exe")]), Some((2, "python".into())));
        assert_eq!(of(&[(1, 9, "ssh.exe")]), Some((1, "ssh".into())));
        // One that is its own parent, and one that lost its shell.
        assert_eq!(of(&[(1, 1, "cmd.exe"), (5, 1, "conhost.exe")]), None);
        assert_eq!(of(&[(7, 7, "vim.exe")]), None);
    }

    #[test]
    fn a_shell_that_waits_is_nothing_at_work() {
        let on = |line: &str, first| {
            let arguments: Vec<String> = line.split(' ').map(String::from).collect();
            at_work(&arguments[0], &arguments[1..], first)
        };
        for waits in ["-zsh", "/bin/bash", "bash --norc", "C:\\Windows\\System32\\cmd.exe", "PowerShell.EXE", "bash --rcfile /etc/x"] {
            assert_eq!(on(waits, true), None, "{waits}");
        }
        assert_eq!(on("fish", false), None);
        for (line, name) in [("vim notes", "vim"), ("/usr/bin/ssh host", "ssh"), ("bash -c work", "bash"), ("cargo.exe build", "cargo"), ("more.com a.txt", "more"), ("-", "")] {
            assert_eq!(on(line, true).unwrap_or_default(), name, "{line}");
        }
        assert_eq!(on("bash build.sh", false).as_deref(), Some("bash"));
        for (line, name) in [("cmd /d /q", None), ("cmd.exe /q /K prompt /c", None), ("cmd /d /C build.bat", Some("cmd")), ("cmd /cbuild", Some("cmd"))] {
            assert_eq!(on(line, false).as_deref(), name, "{line}");
        }
    }

    /// What runs in the terminal of process 1, where each process is told with its console and with
    /// what follows its name, if it says that.
    fn found(all: &[(u32, u32, &str, usize, Option<&str>)]) -> Option<(u32, String)> {
        let of = |number: u32| all.iter().find(|a| a.0 == number);
        let asks = Asks {
            arguments: &|number| of(number)?.4.map(|a| a.split_whitespace().map(String::from).collect()),
            console: &|number| of(number).map(|a| a.3).filter(|c| *c != 0),
        };
        started_by(1, &all.iter().map(|(n, p, name, ..)| (*n, *p, name.to_string())).collect::<Vec<_>>(), &asks)
    }

    #[test]
    fn what_a_shell_of_git_runs_is_found_below_the_copies_of_that_shell() {
        let (first, real) = ((1, 9, "bash.exe", 5, Some("--login -i")), (2, 1, "bash.exe", 5, Some("--login -i")));
        let copy = (3, 2, "bash.exe", 5, Some("--login -i"));
        let with = |more: &[(u32, u32, &'static str, usize, Option<&'static str>)]| found(&[&[first, (8, 1, "conhost.exe", 0, None), real], more].concat()).map(|(number, name)| format!("{name} {number}")).unwrap_or_default();
        assert_eq!(with(&[]), "");
        // Programs of Windows keep the copy that started them, and those of Git lose it.
        assert_eq!(with(&[copy, (4, 3, "ping.exe", 5, Some("-t host"))]), "ping 4");
        assert_eq!(with(&[(4, 3, "vim.exe", 5, Some("notes"))]), "vim 4");
        assert_eq!(with(&[(4, 3, "less.exe", 5, None), (6, 5, "ssh.exe", 5, None)]), "ssh 6", "the latest");
        assert_eq!(with(&[(4, 3, "vim.exe", 5, None), (3, 4, "node.exe", 5, None)]), "vim 4", "its child has the number of the copy");
        // Those of other terminals, and those without any.
        assert_eq!(with(&[(4, 3, "vim.exe", 6, None), (6, 5, "ssh-agent.exe", 0, None)]), "");
        // A copy that starts nothing cannot be told from a shell that waits.
        assert_eq!(with(&[copy]), "");
        // One in another, on purpose, that waits, has a script or runs a program.
        assert_eq!(with(&[(4, 3, "bash.exe", 5, Some(""))]), "");
        assert_eq!(with(&[(4, 3, "bash.exe", 5, Some("-i")), (6, 5, "vim.exe", 5, None)]), "vim 6");
        assert_eq!(with(&[(4, 3, "bash.exe", 5, Some("")), (6, 4, "bash.exe", 5, Some("")), (7, 6, "ping.exe", 5, None)]), "ping 7");
        assert_eq!(with(&[(4, 3, "bash.exe", 5, Some("build.sh"))]), "bash 4");
        assert_eq!(with(&[(4, 3, "vim.exe", 5, None), (6, 5, "sh.exe", 5, Some(""))]), "vim 4", "a shell that waits in an editor");
        assert_eq!(with(&[(4, 3, "bash.exe", 5, None)]), "bash 4", "it does not say what it does");
        // Without the launcher before it.
        assert_eq!(found(&[(1, 9, "sh.exe", 5, None), (3, 2, "vim.exe", 5, None)]), Some((3, "vim".into())));
        assert_eq!(found(&[(1, 9, "sh.exe", 0, None), (3, 2, "vim.exe", 0, None)]), None, "no console is not one that both are on");
    }

    #[test]
    fn a_shell_of_windows_in_the_same_shell_waits_too() {
        let first = (1, 9, "cmd.exe", 5, None);
        assert_eq!(found(&[first, (2, 1, "CMD.EXE", 5, Some(""))]), None);
        assert_eq!(found(&[first, (2, 1, "cmd.exe", 5, Some("/c build.bat"))]), Some((2, "cmd".into())));
        assert_eq!(found(&[first, (2, 1, "cmd.exe", 5, Some("")), (3, 2, "ssh.exe", 5, None)]), Some((3, "ssh".into())));
        // Programs that are no shells are not passed over, though they start themselves too.
        assert_eq!(found(&[first, (2, 1, "python.exe", 5, None), (3, 2, "python.exe", 5, None)]), Some((2, "python".into())));
        // Nothing that lost its parent is looked for.
        assert_eq!(found(&[first, (4, 3, "vim.exe", 5, None)]), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_shell_in_a_shell_in_a_shell_is_found() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        let mut shell = Command::new("cmd").args(["/d", "/q", "/k", "prompt $g"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        // The innermost one answers, so the others are there too.
        let mut input = shell.stdin.take().unwrap();
        input.write_all(b"powershell -NoProfile -Command -\r\ncmd /d /q /k echo inner\r\n").unwrap();
        assert!(BufReader::new(shell.stdout.take().unwrap()).lines().any(|line| line.unwrap().contains("inner")));
        assert_eq!(super::family(shell.id()), ["cmd", "powershell", "cmd"]);
        assert_eq!(super::family(u32::MAX), [""; 0]);
        let question = super::Question::within(std::time::Duration::ZERO);
        let runs = || super::on(Some(shell.id()), 0, &question);
        assert_eq!(runs().as_deref(), Some("powershell"));
        drop(input);
        // One question has one answer, however many terminals it is about.
        assert_eq!(runs().as_deref(), Some("powershell"));
        shell.wait().unwrap();
        assert_eq!(super::on(Some(shell.id()), 0, &question).as_deref(), Some("powershell"));
    }

    #[cfg(windows)]
    #[test]
    fn what_a_program_was_told_is_known_of_it_and_of_no_other() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        let mut shell = Command::new("cmd").args(["/d", "/q", "/k", "prompt $g"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut input = shell.stdin.take().unwrap();
        // What follows the `#` means nothing to it. It ends with its input.
        input.write_all(b"powershell -NoProfile -Command \"echo inner; $null = [Console]::In.ReadLine() #\" \"a b\" \"say \\\"hi\\\"\" \"C:\\a dir\\\\\" x\"y z\" \"\"\r\n").unwrap();
        let mut output = BufReader::new(shell.stdout.take().unwrap()).lines();
        assert!(output.any(|line| line.unwrap().contains("inner")));
        let question = super::Question::within(std::time::Duration::ZERO);
        let runs = || super::with_arguments(Some(shell.id()), 0, &question).unwrap();
        let arguments = ["-NoProfile", "-Command", "echo inner; $null = [Console]::In.ReadLine() #", "a b", "say \"hi\"", r"C:\a dir\", "xy z", ""];
        assert_eq!((runs().name.as_str(), runs().arguments.unwrap()), ("powershell", arguments.map(String::from).into()));
        drop(input);
        shell.wait().unwrap();
        let gone = super::with_arguments(Some(shell.id()), 0, &question).unwrap();
        assert_eq!((gone.name.as_str(), gone.arguments), ("powershell", None));

        // As the standard library reads our own, and nothing if the number was another's before.
        let own = std::process::id();
        assert_eq!(split(&super::command_line(own, u64::MAX).unwrap()), std::env::args().skip(1).collect::<Vec<_>>());
        assert_eq!(super::command_line(own, 1), None);
    }

    #[cfg(windows)]
    #[test]
    fn programs_on_one_console_are_known_by_it() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        use windows_sys::Win32::System::Threading::DETACHED_PROCESS;
        let mut shells = [(); 2].map(|()| Shell::new("cmd".as_ref(), &["/d", "/q", "/k"]));
        shells.iter_mut().for_each(|s| s.until("powershell -NoProfile -Command \"echo in''ner; $null = [Console]::In.ReadLine()\"\r\n", "inner"));
        let console = |number| super::console(number, u64::MAX);
        let of = |shell: &Shell| {
            let all = super::processes().unwrap().all;
            let inner = all.iter().find(|(_, parent, name)| *parent == shell.child.id() && !super::is_host(name)).unwrap().0;
            [console(shell.child.id()).unwrap(), console(inner).unwrap()]
        };
        let [[one, inner], [other, _]] = [of(&shells[0]), of(&shells[1])];
        assert!(one == inner && one != other);
        // It waits for its input, on no console.
        let mut without = Command::new("powershell").args(["-NoProfile", "-Command", "-"]).stdin(Stdio::piped()).stdout(Stdio::null()).creation_flags(DETACHED_PROCESS).spawn().unwrap();
        assert_eq!(console(without.id()), None);
        drop(without.stdin.take());
        without.wait().unwrap();
    }

    /// A shell with a console of its own and no window. It ends with its input.
    #[cfg(windows)]
    struct Shell {
        child: std::process::Child,
        output: std::io::Lines<std::io::BufReader<std::process::ChildStdout>>,
    }

    #[cfg(windows)]
    impl Shell {
        fn new(program: &std::path::Path, arguments: &[&str]) -> Self {
            use std::os::windows::process::CommandExt;
            use std::process::{Command, Stdio};
            let mut command = Command::new(program);
            command.args(arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            let mut child = command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW).spawn().unwrap();
            let output = std::io::BufRead::lines(std::io::BufReader::new(child.stdout.take().unwrap()));
            Self { child, output }
        }

        /// Types this, until a line says so much.
        fn until(&mut self, typed: &str, said: &str) {
            std::io::Write::write_all(self.child.stdin.as_mut().unwrap(), typed.as_bytes()).unwrap();
            assert!(self.output.any(|line| line.unwrap().contains(said)), "{typed:?} never says {said}");
        }

        fn runs(&self) -> Option<Running> {
            super::with_arguments(Some(self.child.id()), 0, &super::Question::within(std::time::Duration::ZERO))
        }
    }

    #[cfg(windows)]
    impl Drop for Shell {
        fn drop(&mut self) {
            drop(self.child.stdin.take());
            let _ = self.child.wait();
        }
    }

    /// The shells of Git for Windows that are here: the one that sets up its tools and starts
    /// another, and that other.
    #[cfg(windows)]
    fn of_git() -> Vec<std::path::PathBuf> {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let beside = std::env::split_paths(&path).filter(|f| f.join("git.exe").is_file()).filter_map(|f| Some(f.parent()?.to_path_buf()));
        let folders: Vec<_> = beside.chain(std::env::var_os("ProgramFiles").map(|p| std::path::Path::new(&p).join("Git"))).collect();
        let found = |name: &str| folders.iter().map(|f| f.join(name)).find(|p| p.is_file());
        [r"bin\bash.exe", r"usr\bin\sh.exe"].into_iter().filter_map(found).collect()
    }

    #[cfg(windows)]
    #[test]
    fn what_runs_in_a_shell_of_git_is_found() {
        let all = of_git();
        if all.is_empty() {
            eprintln!("skipped: Git for Windows is not here");
        }
        for program in all {
            let mut shell = Shell::new(&program, &["--login", "-i"]);
            let runs = |shell: &Shell| shell.runs().map(|r| (r.name, r.arguments.unwrap().join(" "))).unwrap_or_default();
            let nothing = Default::default();
            shell.until("echo it wai''ts\n", "it waits");
            assert_eq!(runs(&shell), nothing, "{program:?}");
            shell.until("cmd //d //q //k echo of Windows\n", "of Windows");
            assert_eq!(runs(&shell).0, "cmd", "{program:?}");
            shell.until("exit\r\necho ba''ck\n", "back");
            assert_eq!(runs(&shell), nothing, "{program:?}");
            // Another in it, on purpose.
            shell.until("sh -i\necho in''ner\n", "inner");
            assert_eq!(runs(&shell), nothing, "{program:?}");
            shell.until("cat -\nof Git\n", "of Git");
            assert_eq!(runs(&shell), ("cat".into(), "-".into()), "{program:?}");
        }
    }

    /// The same in the consoles that a window has it in.
    #[cfg(windows)]
    #[test]
    fn what_runs_in_a_shell_of_git_is_found_in_a_terminal() {
        use crate::{Session, Sink, Size, Source, Spec, Writer};
        use std::sync::mpsc::{Sender, channel};
        struct Forward(Sender<Vec<u8>>, Writer);
        impl Sink for Forward {
            fn output(&mut self, bytes: &[u8]) {
                // What the consoles ask before they go on.
                for (asked, answer) in [(&b"\x1b[6n"[..], &b"\x1b[1;1R"[..]), (b"\x1b[c", b"\x1b[?62c")] {
                    if bytes.windows(asked.len()).any(|w| w == asked) {
                        self.1.answer(answer.to_vec());
                    }
                }
                let _ = self.0.send(bytes.into());
            }
            fn exited(&mut self, _: u32) {}
        }
        for (program, systems_console) in of_git().into_iter().flat_map(|p| [true, false].map(|c| (p.clone(), c))) {
            let spec = Spec { command: vec![program.display().to_string(), "--login".into(), "-i".into()], systems_console, ..Spec::default() };
            let (sender, heard) = channel();
            let session = Session::spawn(&spec, Size { rows: 24, columns: 80, width: 640, height: 384 }, |w| Forward(sender, w)).unwrap();
            let until = |typed: &str, said: &str| {
                session.writer().write(typed);
                let mut seen = String::new();
                while !seen.contains(said) {
                    seen.push_str(&String::from_utf8_lossy(&heard.recv_timeout(std::time::Duration::from_secs(60)).unwrap()));
                }
            };
            until("echo it wai''ts\r", "it waits");
            assert_eq!(session.running(), None, "{program:?} {systems_console}");
            until("echo of G''it | cat - /dev/tty\r", "of Git");
            assert_eq!(session.running().as_deref(), Some("cat"), "{program:?} {systems_console}");
        }
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "a measurement"]
    fn thirty_shells() {
        use std::time::{Duration, Instant};
        let mut kinds = vec![("cmd that waits", std::path::PathBuf::from("cmd"), "echo re^ady\r\n")];
        for shell in of_git() {
            kinds.push(("Git's that waits", shell.clone(), "echo re''ady\n"));
            kinds.push(("Git's with a program", shell, "cat -\nready\n"));
        }
        for (what, program, typed) in kinds {
            let arguments = if program.is_absolute() { &["--login", "-i"][..] } else { &["/d", "/q", "/k"] };
            let mut shells: Vec<_> = (0..30).map(|_| Shell::new(&program, arguments)).collect();
            shells.iter_mut().for_each(|s| s.until(typed, "ready"));
            let mut took: Vec<[Duration; 2]> = (0..200).map(|_| {
                let question = super::Question::within(Duration::ZERO);
                let began = Instant::now();
                question.processes().unwrap();
                let listed = began.elapsed();
                for shell in &shells {
                    std::hint::black_box(super::on(Some(shell.child.id()), 0, &question));
                }
                [listed, began.elapsed() - listed]
            }).collect();
            took.sort_by_key(|t| t[1]);
            println!("{what}, {}: a list {:?}, 30 looks {:?}, longest {:?}: {:?}", program.display(), took[100][0], took[100][1], took[199][1], shells[0].runs().map(|r| r.name));
        }
    }

    #[cfg(unix)]
    #[test]
    fn what_runs_is_named() {
        let mut child = std::process::Command::new("cat").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        // It answers once it is the program it says it is.
        use std::io::{Read, Write};
        child.stdin.as_mut().unwrap().write_all(b"x").unwrap();
        child.stdout.as_mut().unwrap().read_exact(&mut [0]).unwrap();
        let question = super::Question::within(std::time::Duration::ZERO);
        assert_eq!(super::on(None, child.id(), &question).as_deref(), Some("cat"));
        child.kill().unwrap();
        child.wait().unwrap();
    }
}
