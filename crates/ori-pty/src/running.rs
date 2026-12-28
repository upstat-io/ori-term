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
    if let Some((program, arguments)) = told(foreground) {
        return Some(Running { name: at_work(&program, &arguments, first == Some(foreground))?, arguments: Some(arguments) });
    }
    // Nobody may be ended because the system does not say what it does. A Mac refuses that for a
    // program of another user, as sudo is, and for any that is just being started. A shell that
    // waits at its prompt is neither.
    if let Some(name) = name(foreground) {
        return Some(Running { name: stem(&name).into(), arguments: None });
    }
    // The first of a pipe has ended, and the others go by its number.
    let last = group(foreground).into_iter().max()?;
    Some(Running { name: stem(&name(last)?).into(), arguments: told(last).map(|(_, arguments)| arguments) })
}

/// The program that a process was started as, and its arguments, if the system says them.
#[cfg(unix)]
fn told(pid: u32) -> Option<(String, Vec<String>)> {
    let mut all = arguments(pid)?;
    (all.first().is_some_and(|program| !program.is_empty())).then(|| (all.remove(0), all))
}

/// The state of a process and all that follows it, and its name, which may have anything in it.
#[cfg(target_os = "linux")]
fn state(pid: u32) -> Option<(Vec<String>, String)> {
    let line = std::fs::read(format!("/proc/{pid}/stat")).ok()?;
    let (from, to) = (line.iter().position(|b| *b == b'(')?, line.iter().rposition(|b| *b == b')')?);
    let after = String::from_utf8_lossy(&line[to + 1..]).split_whitespace().map(String::from).collect();
    Some((after, String::from_utf8_lossy(line.get(from + 1..to)?).into_owned()))
}

/// The name of a process, if it has not ended.
#[cfg(target_os = "linux")]
fn name(pid: u32) -> Option<String> {
    let (after, name) = state(pid)?;
    (!matches!(after.first()?.as_str(), "Z" | "X")).then_some(name)
}

/// The processes of a group that have not ended.
#[cfg(target_os = "linux")]
fn group(id: u32) -> Vec<u32> {
    let all = std::fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok());
    let is_in = |pid: &u32| state(*pid).is_some_and(|(after, _)| after.get(2).is_some_and(|g| *g == id.to_string()));
    all.filter(is_in).filter(|pid| name(*pid).is_some()).collect()
}

/// The same from the short description, which a Mac gives for programs of others too.
#[cfg(target_os = "macos")]
fn name(pid: u32) -> Option<String> {
    // SAFETY: plain numbers and bytes, for which zeros are valid.
    let mut all: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
    let size = size_of_val(&all) as i32;
    // SAFETY: the system writes at most `size` bytes, and says how many it did.
    let wrote = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut all).cast(), size) };
    let name: Vec<u8> = all.pbsi_comm.iter().map(|c| *c as u8).take_while(|b| *b != 0).collect();
    (wrote == size && all.pbsi_status != libc::SZOMB).then(|| String::from_utf8_lossy(&name).into_owned())
}

#[cfg(target_os = "macos")]
fn group(id: u32) -> Vec<u32> {
    let mut all = vec![0_i32; 1024];
    // SAFETY: the system writes at most as many bytes as are said.
    let count = unsafe { libc::proc_listpgrppids(id as i32, all.as_mut_ptr().cast(), size_of_val(&all[..]) as i32) };
    all.truncate(usize::try_from(count).unwrap_or(0));
    all.into_iter().filter_map(|pid| u32::try_from(pid).ok()).filter(|pid| *pid > 0 && name(*pid).is_some()).collect()
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn name(_: u32) -> Option<String> {
    None
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn group(_: u32) -> Vec<u32> {
    Vec::new()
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
    began: Began<'a>,
    /// Whether it is known to have ended.
    has_ended: &'a dyn Fn(u32) -> bool,
}

/// When a process began, if it says that.
#[cfg(any(windows, test))]
type Began<'a> = &'a dyn Fn(u32) -> Option<u64>;

/// What a process has started, by its place among all of them. Windows soon gives a number again, so
/// one that names it as its parent may mean another that had it before and has ended.
///
/// That one is older than its parent, and is left out only if both its place in the list and the time
/// at which it began say so. Nobody promises the order of the list, and the clock may have been set
/// back since. In doubt it is kept: a stranger costs one question too many, and a child that is left
/// out would be ended without any.
#[cfg(any(windows, test))]
fn children<'a>(place: usize, all: &'a [Process], began: Began) -> impl DoubleEndedIterator<Item = (usize, &'a Process)> {
    let own = all[place].0;
    let is_older = move |number| began(number).zip(began(own)).is_some_and(|(one, other)| one < other);
    all.iter().enumerate().filter(move |(at, (number, parent, name))| *parent == own && !is_host(name) && !(*at < place && is_older(*number)))
}

/// Whether something runs at one place, or below it. A process that has ended stays in the list for as
/// long as anybody has it open, and others end just after the list was made. A shell of Git leaves
/// such a copy of itself behind for each program. What they started may run on.
#[cfg(any(windows, test))]
fn runs(place: usize, all: &[Process], asks: &Asks) -> bool {
    let (mut left, mut seen) = (vec![place], vec![place]);
    while let Some(place) = left.pop() {
        if !(asks.has_ended)(all[place].0) {
            return true;
        }
        for (next, _) in children(place, all, asks.began) {
            if !seen.contains(&next) {
                seen.push(next);
                left.push(next);
            }
        }
    }
    false
}

/// The number and the name of what runs in a terminal that was opened for `first`: what that
/// started last, or itself.
#[cfg(any(windows, test))]
fn started_by(first: u32, all: &[Process], asks: &Asks) -> Option<(u32, String)> {
    let Some(place) = all.iter().position(|(number, ..)| *number == first) else {
        // It has ended, and what it started may run on.
        let mut left = all.iter().enumerate().rev().filter(|(_, (_, parent, name))| *parent == first && !is_host(name));
        return left.find(|(at, _)| runs(*at, all, asks)).map(|(_, (number, _, name))| (*number, stem(name).to_string()));
    };
    let own = stem(&all[place].2);
    let found = below(place, first, all, asks);
    if found.is_some() || !is_one_of(&OF_UNIX, own) {
        return found;
    }
    // A shell of Git starts a copy of itself, and that starts the program. If the program is one
    // of Git too, as its vim and its ssh are, the copy ends at once and nobody seems to have started
    // it. It is still on the console of the shell.
    let console = (asks.console)(first)?;
    let others = all.iter().enumerate().rev().filter(|(at, _)| *at != place);
    others.filter(|(at, (number, parent, name))| {
        // A parent that was started later is another one with its number.
        let is_alone = !all[..*at].iter().any(|(number, ..)| number == parent);
        is_alone && !is_host(name) && (asks.console)(*number) == Some(console) && runs(*at, all, asks)
    })
    .find_map(|(at, (number, _, name))| {
        let name = stem(name);
        if is_shell(name) { below(at, first, all, asks) } else { Some((*number, name.to_string())) }
    })
}

/// The same for what descends from the process at one place, which is of that terminal. Shells that
/// started the same shell are passed over: Git's do so for each program, and a person may on purpose.
#[cfg(any(windows, test))]
fn below(mut place: usize, first: u32, all: &[Process], asks: &Asks) -> Option<(u32, String)> {
    let own = stem(&all[place].2);
    // The parents of parents can be a ring where one was kept that is no child.
    let mut seen = vec![place];
    while let Some((next, (number, _, name))) = children(place, all, asks.began).rev().find(|(next, _)| !seen.contains(next) && runs(*next, all, asks)) {
        let name = stem(name);
        if !is_shell(own) || !name.eq_ignore_ascii_case(own) {
            return Some((*number, name.to_string()));
        }
        place = next;
        seen.push(place);
    }
    let at = all[place].0;
    if at == first {
        return Some((at, at_work(own, &[], true)?));
    }
    // One that does not say whether it waits is taken to be at work, so that nobody ends it unasked.
    // It may have ended just now.
    let Some(arguments) = (asks.arguments)(at) else { return (!(asks.has_ended)(at)).then(|| (at, own.to_string())) };
    // A copy of the first was told the same.
    let is_first = !arguments.is_empty() && (asks.arguments)(first).as_ref() == Some(&arguments);
    Some((at, at_work(own, &arguments, is_first)?))
}

/// The names of a process and of all that descend from it, as told by all processes there are.
/// Empty if it is not among them.
#[cfg(any(windows, test))]
fn descent(first: u32, all: &[Process], began: Began) -> Vec<String> {
    let (mut names, mut left) = (Vec::new(), Vec::from_iter(all.iter().position(|(number, ..)| *number == first)));
    let mut seen = std::collections::BTreeSet::from_iter(left.iter().copied());
    while let Some(place) = left.pop() {
        names.push(stem(&all[place].2).to_string());
        left.extend(children(place, all, began).map(|(next, _)| next).filter(|next| seen.insert(*next)));
    }
    names
}

/// The names of a process and of all that descend from it, the first one before the others. Any of
/// them may read what is typed, as Windows does not say which. Empty if that cannot be known.
#[cfg(windows)]
pub fn family(first: u32) -> Vec<String> {
    processes().map(|listed| descent(first, &listed.all, &|number| began(number, listed.at))).unwrap_or_default()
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
        started_by(first, &self.all, &Asks {
            arguments: &|number| arguments(number, self.at),
            console: &|number| console(number, self.at),
            began: &|number| began(number, self.at),
            has_ended: &|number| has_ended(number, self.at),
        })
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

#[cfg(windows)]
fn now() -> u64 {
    let mut now = windows_sys::Win32::Foundation::FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    // SAFETY: it only writes the time there.
    unsafe { windows_sys::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime(&mut now) };
    counted(now)
}

/// Whether a process that is there now was not there yet at that time. When one began is told by the
/// clock on the wall, which the system corrects, by whole hours where another system has set it. One
/// that seems to begin later than now began before the clock was set back.
#[cfg(any(windows, test))]
fn is_later(began: u64, at: u64, now: u64) -> bool {
    began > at && began <= now
}

/// When a process began, if it was there at that time.
#[cfg(windows)]
fn began(number: u32, at: u64) -> Option<u64> {
    Opened::new(number, at).map(|process| process.began)
}

/// Whether a process that was there at that time has ended since, or had already.
#[cfg(windows)]
fn has_ended(number: u32, at: u64) -> bool {
    use windows_sys::Win32::Foundation::STILL_ACTIVE;
    use windows_sys::Win32::System::Threading::GetExitCodeProcess;
    let process = match Opened::open(number, at) {
        Ok(process) => process,
        Err(why) => return why == Shut::Gone,
    };
    let mut code = 0;
    // SAFETY: it is open, and the code is written to where it says.
    let told = unsafe { GetExitCodeProcess(process.handle, &mut code) } != 0;
    told && code != STILL_ACTIVE as u32
}

/// Why a process cannot be opened.
#[cfg(windows)]
#[derive(PartialEq)]
enum Shut {
    /// There is none with that number, or another one by now.
    Gone,
    Refused,
}

/// A process that is open to be asked what everybody may know.
#[cfg(windows)]
struct Opened {
    handle: windows_sys::Win32::Foundation::HANDLE,
    began: u64,
}

#[cfg(windows)]
impl Opened {
    /// None if it was not there at that time: its number may have gone to another since.
    fn new(number: u32, at: u64) -> Option<Self> {
        Self::open(number, at).ok()
    }

    fn open(number: u32, at: u64) -> Result<Self, Shut> {
        use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, FILETIME};
        use windows_sys::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        // SAFETY: no pointers are passed.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, number) };
        if handle.is_null() {
            let is_none = std::io::Error::last_os_error().raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32);
            return Err(if is_none { Shut::Gone } else { Shut::Refused });
        }
        let mut process = Self { handle, began: 0 };
        let [mut began, mut ended, mut kernel, mut user] = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
        // SAFETY: each is written once, and the process is open.
        let told = unsafe { GetProcessTimes(handle, &mut began, &mut ended, &mut kernel, &mut user) } != 0;
        process.began = counted(began);
        match told {
            false => Err(Shut::Refused),
            true if is_later(process.began, at, now()) => Err(Shut::Gone),
            true => Ok(process),
        }
    }
}

#[cfg(windows)]
impl Drop for Opened {
    fn drop(&mut self) {
        // SAFETY: opened above and closed once.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.handle) };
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
    let status = unsafe { NtQueryInformationProcess(process.handle, HOST, (&raw mut host).cast(), size_of::<usize>() as u32, std::ptr::null_mut()) };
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
    unsafe { NtQueryInformationProcess(process.handle, ProcessCommandLineInformation, std::ptr::null_mut(), 0, &mut size) };
    if !(size_of::<UNICODE_STRING>() as u32..=MOST).contains(&size) {
        return None;
    }
    // Numbers of this size stand where the system wants its own to stand.
    let mut answer = vec![0_u64; (size as usize).div_ceil(8)];
    // SAFETY: the system writes at most `size` bytes, for which there is room.
    let status = unsafe { NtQueryInformationProcess(process.handle, ProcessCommandLineInformation, answer.as_mut_ptr().cast(), size, &mut size) };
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
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
    // SAFETY: no pointers are passed.
    let all = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if all == INVALID_HANDLE_VALUE {
        return None;
    }
    let at = now();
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
    Some(Listed { all: found, at })
}

#[cfg(test)]
mod tests {
    use super::{Asks, Running, at_work, descent, is_later, split, started_by};

    #[test]
    fn a_process_from_before_the_clock_was_set_back_is_no_later_one() {
        // It began at 100. The list was made at 200, and is asked about at 203.
        assert!(!is_later(100, 200, 203));
        assert!(!is_later(200, 200, 203));
        assert!(is_later(201, 200, 203), "its number is another's by now");
        // Then the clock was set back by 150, before the list was made and between both.
        assert!(!is_later(100, 50, 53));
        assert!(!is_later(100, 200, 53));
    }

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
            let mut names = descent(1, &all.iter().map(|(n, p, name)| (*n, *p, name.to_string())).collect::<Vec<_>>(), &|_| None);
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

    /// A process that names the shell's number as its parent, and began at 100 or at 300 where the shell
    /// did at 200. In the list it stands before the shell or after it.
    #[test]
    fn who_has_the_number_of_a_shell_for_a_parent_is_no_child_only_if_list_and_clock_say_so() {
        let (shell, other) = ((1, 9, "cmd.exe".to_string()), (8, 1, "DismHost.exe".to_string()));
        for (first, began, is_child) in [
            (true, Some(100), false),
            (true, Some(300), true),
            (false, Some(100), true),
            (false, Some(300), true),
            // It does not say when.
            (true, None, true),
        ] {
            let all = if first { [other.clone(), shell.clone()] } else { [shell.clone(), other.clone()] };
            let began_at = |number| if number == 1 { Some(200) } else { began };
            let asks = Asks { arguments: &|_| None, console: &|_| None, began: &began_at, has_ended: &|_| false };
            assert_eq!(started_by(1, &all, &asks), is_child.then(|| (8, "DismHost".into())), "first: {first}, {began:?}");
            assert_eq!(descent(1, &all, &began_at).len(), 1 + usize::from(is_child), "first: {first}, {began:?}");
        }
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
        found_without(&[], all)
    }

    /// The same where some of them have ended.
    fn found_without(ended: &[u32], all: &[(u32, u32, &str, usize, Option<&str>)]) -> Option<(u32, String)> {
        let of = |number: u32| all.iter().find(|a| a.0 == number);
        let asks = Asks {
            arguments: &|number| of(number)?.4.map(|a| a.split_whitespace().map(String::from).collect()),
            console: &|number| of(number).map(|a| a.3).filter(|c| *c != 0),
            began: &|_| None,
            has_ended: &|number| ended.contains(&number),
        };
        started_by(1, &all.iter().map(|(n, p, name, ..)| (*n, *p, name.to_string())).collect::<Vec<_>>(), &asks)
    }

    #[test]
    fn what_has_ended_does_not_run_though_it_is_in_the_list_and_what_it_started_may() {
        let (first, copy) = ((1, 9, "bash.exe", 5, Some("-i")), (2, 1, "bash.exe", 5, None));
        assert_eq!(found_without(&[2], &[first, copy]), None, "a copy of the shell");
        assert_eq!(found_without(&[2], &[first, copy, (3, 2, "vim.exe", 5, None)]), Some((3, "vim".into())), "that program has lost its parent");
        assert_eq!(found_without(&[2, 3], &[first, copy, (3, 2, "vim.exe", 5, None)]), None);
        assert_eq!(found_without(&[3], &[first, (3, 7, "vim.exe", 5, None)]), None, "nobody seems to have started it");
        // The latest has ended, and one before it runs.
        let shell = (1, 9, "cmd.exe", 5, None);
        assert_eq!(found_without(&[3], &[shell, (2, 1, "ping.exe", 5, None), (3, 1, "node.exe", 5, None)]), Some((2, "ping".into())));
        assert_eq!(found_without(&[2], &[shell, (2, 1, "node.exe", 5, None), (3, 2, "esbuild.exe", 5, None)]), Some((2, "node".into())), "something of it runs");
        assert_eq!(found_without(&[2], &[(2, 1, "ping.exe", 5, None)]), None, "the shell has ended too");
        assert_eq!(found_without(&[2, 3], &[shell, (2, 3, "ping.exe", 5, None), (3, 2, "ping.exe", 5, None)]), None, "a ring");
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
        assert_eq!(found(&[(3, 2, "vim.exe", 5, None), (1, 9, "sh.exe", 5, None)]), Some((3, "vim".into())), "its console says enough, whatever the order");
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
        // The shell has ended, and what it started has not.
        assert_eq!(found(&[(5, 1, "conhost.exe", 0, None), (4, 1, "ping.exe", 5, None)]), Some((4, "ping".into())));
        // Nothing that lost its parent is looked for.
        assert_eq!(found(&[first, (4, 3, "vim.exe", 5, None)]), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_shell_in_a_shell_in_a_shell_is_found() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        assert_eq!(super::family(u32::MAX), [""; 0]);
        let shell = || Command::new("cmd").args(["/d", "/q", "/k", "prompt $g"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        with_numbers_of_its_own(shell, |shell| {
            // The innermost one answers, so the others are there too.
            let mut input = shell.stdin.take().unwrap();
            input.write_all(b"powershell -NoProfile -Command -\r\ncmd /d /q /k echo inner\r\n").unwrap();
            assert!(BufReader::new(shell.stdout.take().unwrap()).lines().any(|line| line.unwrap().contains("inner")));
            let question = super::Question::within(std::time::Duration::ZERO);
            numbers_are_its_own(shell.id(), &question)?;
            assert_eq!(super::family(shell.id()), ["cmd", "powershell", "cmd"]);
            let runs = || super::on(Some(shell.id()), 0, &question);
            assert_eq!(runs().as_deref(), Some("powershell"));
            // One question makes one list, however many terminals it is about.
            assert!(std::ptr::eq(question.processes().unwrap(), question.processes().unwrap()));
            drop(input);
            shell.wait().unwrap();
            // They are still in that list, and have ended.
            assert_eq!(super::on(Some(shell.id()), 0, &question), None);
            Some(())
        });
    }

    /// Tries this with one shell after the other, until one has numbers of its own.
    ///
    /// What started a process of the system, such as `wininit`, ended long ago, and a shell can have its
    /// number by now. If the clock was set back since, that process seems to be younger than the shell, and
    /// where it may not be opened nobody knows its time. Then it is taken for what runs there. That is
    /// known: it costs a question too many, and no work.
    #[cfg(windows)]
    fn with_numbers_of_its_own<T>(start: impl Fn() -> T, test: impl Fn(&mut T) -> Option<()>) {
        // They keep their numbers until the end, so that the next one gets others.
        let mut others = Vec::new();
        while others.len() < 9 {
            let mut shell = start();
            if test(&mut shell).is_some() {
                return;
            }
            others.push(shell);
        }
        panic!("nine shells in a row have the number of what started a process of the system");
    }

    /// None if in the list for this question a process that did not begin between the shell and now names
    /// the shell, or one that did, as its parent. That does not depend on what the answer will be.
    #[cfg(windows)]
    fn numbers_are_its_own(shell: u32, question: &super::Question) -> Option<()> {
        use super::{Opened, Shut};
        let listed = question.processes().unwrap();
        let since = Opened::new(shell, listed.at).expect("the shell has ended").began;
        let began_since = |number| match Opened::open(number, listed.at) {
            Ok(process) => (since..=super::now()).contains(&process.began),
            // One that has ended by now may have.
            Err(why) => why == Shut::Gone,
        };
        let is_listed = |number| number != 0 && listed.all.iter().any(|(other, ..)| *other == number);
        let is_other = |(number, parent, _): &super::Process| is_listed(*parent) && began_since(*parent) && !began_since(*number);
        (!listed.all.iter().any(is_other)).then_some(())
    }

    /// It is open here until this ends, so it stays in the list.
    #[cfg(windows)]
    #[test]
    fn a_process_that_has_ended_and_is_still_open_is_known_to_have_ended() {
        let mut child = std::process::Command::new("cmd").args(["/d", "/c", "exit 3"]).spawn().unwrap();
        child.wait().unwrap();
        assert!(super::has_ended(child.id(), u64::MAX));
        // One of the system may not be opened, and runs.
        let all = super::processes().unwrap().all;
        let of_the_system = all.iter().find(|(.., name)| name.eq_ignore_ascii_case("wininit.exe")).unwrap().0;
        assert!(!super::has_ended(std::process::id(), u64::MAX) && !super::has_ended(of_the_system, u64::MAX));
    }

    #[cfg(windows)]
    #[test]
    fn what_a_program_was_told_is_known_of_it_and_of_no_other() {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        let shell = || Command::new("cmd").args(["/d", "/q", "/k", "prompt $g"]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        with_numbers_of_its_own(shell, |shell| {
            let mut input = shell.stdin.take().unwrap();
            // What follows the `#` means nothing to it. It ends with its input.
            input.write_all(b"powershell -NoProfile -Command \"echo inner; $null = [Console]::In.ReadLine() #\" \"a b\" \"say \\\"hi\\\"\" \"C:\\a dir\\\\\" x\"y z\" \"\"\r\n").unwrap();
            let mut output = BufReader::new(shell.stdout.take().unwrap()).lines();
            assert!(output.any(|line| line.unwrap().contains("inner")));
            let question = super::Question::within(std::time::Duration::ZERO);
            numbers_are_its_own(shell.id(), &question)?;
            let runs = || super::with_arguments(Some(shell.id()), 0, &question).unwrap();
            let arguments = ["-NoProfile", "-Command", "echo inner; $null = [Console]::In.ReadLine() #", "a b", "say \"hi\"", r"C:\a dir\", "xy z", ""];
            assert_eq!((runs().name.as_str(), runs().arguments.unwrap()), ("powershell", arguments.map(String::from).into()));
            drop(input);
            shell.wait().unwrap();
            assert!(super::with_arguments(Some(shell.id()), 0, &question).is_none(), "it has ended");
            Some(())
        });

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
        let console = |number| super::console(number, u64::MAX);
        with_numbers_of_its_own(|| [(); 2].map(|()| Shell::new("cmd".as_ref(), &["/d", "/q", "/k"])), |shells| {
            shells.iter_mut().for_each(|s| s.until("powershell -NoProfile -Command \"echo in''ner; $null = [Console]::In.ReadLine()\"\r\n", "inner"));
            let of = |shell: &Shell| {
                let question = super::Question::within(std::time::Duration::ZERO);
                numbers_are_its_own(shell.child.id(), &question)?;
                let all = &question.processes().unwrap().all;
                let inner = all.iter().find(|(_, parent, name)| *parent == shell.child.id() && !super::is_host(name)).unwrap().0;
                Some([console(shell.child.id()).unwrap(), console(inner).unwrap()])
            };
            let [[one, inner], [other, _]] = [of(&shells[0])?, of(&shells[1])?];
            assert!(one == inner && one != other);
            Some(())
        });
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

        fn runs(&self, question: &super::Question) -> Option<Running> {
            super::with_arguments(Some(self.child.id()), 0, question)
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
            let runs = |shell: &Shell| {
                let question = super::Question::within(std::time::Duration::ZERO);
                numbers_are_its_own(shell.child.id(), &question)?;
                Some(shell.runs(&question).map(|r| (r.name, r.arguments.unwrap().join(" "))).unwrap_or_default())
            };
            with_numbers_of_its_own(|| Shell::new(&program, &["--login", "-i"]), |shell| {
                let nothing = Default::default();
                shell.until("echo it wai''ts\n", "it waits");
                assert_eq!(runs(shell)?, nothing, "{program:?}");
                shell.until("cmd //d //q //k echo of Windows\n", "of Windows");
                assert_eq!(runs(shell)?.0, "cmd", "{program:?}");
                shell.until("exit\r\necho ba''ck\n", "back");
                assert_eq!(runs(shell)?, nothing, "{program:?}");
                // Another in it, on purpose.
                shell.until("sh -i\necho in''ner\n", "inner");
                assert_eq!(runs(shell)?, nothing, "{program:?}");
                shell.until("cat -\nof Git\n", "of Git");
                assert_eq!(runs(shell)?, ("cat".into(), "-".into()), "{program:?}");
                Some(())
            });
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
            // A bound on a broken test, not a wait.
            let limit = std::time::Duration::from_secs(60);
            let start = || {
                let (sender, heard) = channel();
                (Session::spawn(&spec, Size { rows: 24, columns: 80, width: 640, height: 384 }, |w| Forward(sender, w)).unwrap(), heard)
            };
            with_numbers_of_its_own(start, |(session, heard)| {
                let until = |typed: &str, said: &str| {
                    session.writer().write(typed);
                    let mut seen = String::new();
                    while !seen.contains(said) {
                        seen.push_str(&String::from_utf8_lossy(&heard.recv_timeout(limit).unwrap()));
                    }
                };
                let runs = || {
                    let question = super::Question::within(limit);
                    numbers_are_its_own(session.pid().unwrap(), &question)?;
                    Some(session.running_within(&question).unwrap())
                };
                until("echo it wai''ts\r", "it waits");
                assert_eq!(runs()?, None, "{program:?} {systems_console}");
                until("echo of G''it | cat - /dev/tty\r", "of Git");
                assert_eq!(runs()?.as_deref(), Some("cat"), "{program:?} {systems_console}");
                Some(())
            });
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
            println!("{what}, {}: a list {:?}, 30 looks {:?}, longest {:?}: {:?}", program.display(), took[100][0], took[100][1], took[199][1], shells[0].runs(&super::Question::within(Duration::ZERO)).map(|r| r.name));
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
