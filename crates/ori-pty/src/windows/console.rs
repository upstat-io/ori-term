//! A pseudo console and the first program in it.

use super::{last, owned, pipe, wide};
use crate::Size;
use anyhow::{Context, Result, bail};
use portable_pty::{Child, ChildKiller, CommandBuilder, ExitStatus};
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
use windows_sys::Win32::Foundation::{DuplicateHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, GetProcessId, INFINITE,
    InitializeProcThreadAttributeList, OpenProcess, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess,
    UpdateProcThreadAttribute, WaitForSingleObject,
};

/// Begins below what the window shows already, does not wrap lines anew by itself at another
/// size, and takes keys as they were pressed.
const FLAGS: u32 = 1 | 2 | 4;

/// How long a console that is closed may take to end, in milliseconds. Programs that do not
/// listen are given about five seconds by the system.
const MOST: u32 = 10_000;

/// For how long a program counts as just begun. It has nothing to save by then, and Windows
/// often hangs over telling it that its console closes.
const YOUNG: Duration = Duration::from_secs(3);

/// A program that was started here.
#[derive(Debug)]
pub struct Process(OwnedHandle);

impl Process {
    pub fn copy(&self) -> std::io::Result<Self> {
        Ok(Self(self.0.try_clone()?))
    }

    /// What it ended with, after so many milliseconds at most.
    pub fn ended(&self, most: u32) -> std::io::Result<Option<ExitStatus>> {
        let mut code = 0;
        // SAFETY: the process is open, and the code is written to where it says.
        unsafe {
            if WaitForSingleObject(self.0.as_raw_handle(), most) != WAIT_OBJECT_0 {
                return Ok(None);
            }
            if GetExitCodeProcess(self.0.as_raw_handle(), &mut code) == 0 {
                return Err(last());
            }
        }
        Ok(Some(ExitStatus::with_exit_code(code)))
    }
}

impl ChildKiller for Process {
    fn kill(&mut self) -> std::io::Result<()> {
        // It may already have ended.
        // SAFETY: the process is open.
        unsafe { TerminateProcess(self.0.as_raw_handle(), 1) };
        Ok(())
    }

    fn clone_killer(&self) -> Box<dyn ChildKiller + Send + Sync> {
        Box::new(self.copy().expect("a handle of ours can be copied"))
    }
}

impl Child for Process {
    fn try_wait(&mut self) -> std::io::Result<Option<ExitStatus>> {
        self.ended(0)
    }

    fn wait(&mut self) -> std::io::Result<ExitStatus> {
        self.ended(INFINITE)?.ok_or_else(last)
    }

    fn process_id(&self) -> Option<u32> {
        // SAFETY: the process is open.
        Some(unsafe { GetProcessId(self.0.as_raw_handle()) }).filter(|id| *id != 0)
    }

    fn as_raw_handle(&self) -> Option<RawHandle> {
        Some(self.0.as_raw_handle())
    }
}

/// Whoever has it decides over the size, and ends what runs in it by letting go.
pub struct Console {
    /// Until it is closed.
    console: Mutex<Option<HPCON>>,
    begun: Instant,
    pub first: Process,
}

/// What a program in it prints is read from the first, and what is written to the second is
/// typed there.
pub type Ours = [OwnedHandle; 2];

impl Console {
    pub fn start(command: &CommandBuilder, size: Size) -> Result<(Self, Ours)> {
        let [output, prints] = pipe::pair().context("open a pipe")?;
        let (mut typed, mut input) = (null_mut(), null_mut());
        // SAFETY: both are written to where it says.
        if unsafe { CreatePipe(&mut typed, &mut input, null(), 0) } == 0 {
            return Err(last()).context("open a pipe");
        }
        let (typed, input) = (owned(typed)?, owned(input)?);
        let mut console = 0;
        // SAFETY: both ends are open, and the console has copies of its own.
        let made = unsafe { CreatePseudoConsole(cells(size), typed.as_raw_handle(), prints.as_raw_handle(), FLAGS, &mut console) };
        if made != 0 {
            bail!("open a pseudo-terminal: {:#x}", made);
        }
        // If the other end stayed open here as well, the output would never end.
        drop((typed, prints));
        match run(command, console) {
            Ok(first) => Ok((Self { console: Mutex::new(Some(console)), begun: Instant::now(), first }, [output, input])),
            Err(why) => {
                drop((output, input));
                close(console, false);
                Err(why)
            }
        }
    }

    /// One that is closed keeps its last size.
    pub fn resize(&self, size: Size) -> Result<()> {
        let console = self.console.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(console) = *console else { return Ok(()) };
        // SAFETY: the console is open, and is not closed while it is locked.
        let done = unsafe { ResizePseudoConsole(console, cells(size)) };
        if done != 0 {
            bail!("a size of {}x{}: {done:#x}", size.columns, size.rows);
        }
        Ok(())
    }

    /// Asks every program in it to end. The system ends one that does not listen after about
    /// five seconds. The first is not ended here before that: a console that loses a program
    /// just as it is closed often hangs. One that has only just begun is not asked.
    pub fn close(&self) {
        // The last that a program said before it ended by itself must still arrive.
        let runs = !matches!(self.first.ended(0), Ok(Some(_)));
        self.close_as(runs && self.begun.elapsed() < YOUNG);
    }

    pub(super) fn close_as(&self, just_begun: bool) {
        let console = self.console.lock().unwrap_or_else(PoisonError::into_inner).take();
        console.into_iter().for_each(|c| close(c, just_begun));
    }
}

impl Drop for Console {
    fn drop(&mut self) {
        self.close();
    }
}

/// How many are closed and have not ended yet.
static CLOSING: Mutex<usize> = Mutex::new(0);
static CLOSED: Condvar = Condvar::new();

/// Waits until each console that was closed has ended, which takes some seconds at most. If this
/// process ends before that, nobody sees to one that hangs.
pub fn until_closed() {
    let mut closing = CLOSING.lock().unwrap_or_else(PoisonError::into_inner);
    while *closing > 0 {
        closing = CLOSED.wait(closing).unwrap_or_else(PoisonError::into_inner);
    }
}

/// Closes a console, and sees to it that it ends: one that is closed while a program in it
/// begins or ends can hang, and would stay for ever with what runs in it. Nobody waits for
/// that here: it is seen to by two threads that are gone once the console is.
fn close(console: HPCON, at_once: bool) {
    let host = host(console);
    if at_once && let Some(host) = &host {
        clear(host);
    }
    // Some systems wait here until it has ended.
    // SAFETY: it is closed once.
    let end = move || unsafe { ClosePseudoConsole(console) };
    if thread("console", end).is_err() {
        // SAFETY: as above, as the thread never came about.
        unsafe { ClosePseudoConsole(console) };
    }
    let Some(host) = host.filter(|_| !at_once) else { return };
    *CLOSING.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    let watch = move || {
        // SAFETY: the process is open.
        if unsafe { WaitForSingleObject(host.as_raw_handle(), MOST) } != WAIT_OBJECT_0 {
            clear(&host);
        }
        done();
    };
    if thread("console-end", watch).is_err() {
        done();
    }
}

/// Ends all that is in a console, and then its process. The programs would not end with that.
fn clear(host: &OwnedHandle) {
    // SAFETY: the process is open.
    let number = unsafe { GetProcessId(host.as_raw_handle()) };
    // One of them may start another while they are looked for.
    const ROUNDS: usize = 5;
    for _ in 0..ROUNDS {
        let inside = programs(number);
        for one in &inside {
            // SAFETY: it is open.
            unsafe { TerminateProcess(one.as_raw_handle(), 1) };
        }
        if inside.is_empty() {
            break;
        }
    }
    // SAFETY: as above.
    unsafe { TerminateProcess(host.as_raw_handle(), 1) };
}

/// Every program whose console is that process, and that still runs.
fn programs(host: u32) -> Vec<OwnedHandle> {
    let mut numbers = vec![0_u32; 4096];
    let mut length = 0;
    // SAFETY: there is room for as many bytes as it is told.
    if unsafe { K32EnumProcesses(numbers.as_mut_ptr(), size_of_val(&*numbers) as u32, &mut length) } == 0 {
        return Vec::new();
    }
    numbers.truncate(length as usize / size_of::<u32>());
    let open = |number: u32| {
        // SAFETY: no pointers are passed.
        owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, 0, number) }).ok()
    };
    // SAFETY: each is open.
    let runs = |p: &OwnedHandle| unsafe { WaitForSingleObject(p.as_raw_handle(), 0) } != WAIT_OBJECT_0;
    numbers.into_iter().filter_map(open).filter(|p| console_of(p) == Some(host) && runs(p)).collect()
}

/// The number of the process whose console a program has.
fn console_of(program: &OwnedHandle) -> Option<u32> {
    // The system has a name for it only in its own headers. The two lowest bits are flags.
    const CONSOLE_HOST: PROCESSINFOCLASS = 49;
    const FLAGS: usize = 3;
    let mut number = 0_usize;
    // SAFETY: the process is open, and there is room for the one number.
    let status = unsafe { NtQueryInformationProcess(program.as_raw_handle(), CONSOLE_HOST, (&raw mut number).cast(), size_of::<usize>() as u32, null_mut()) };
    (status == 0).then_some(())?;
    u32::try_from(number & !FLAGS).ok().filter(|n| *n != 0)
}

fn done() {
    *CLOSING.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
    CLOSED.notify_all();
}

fn thread(name: &str, act: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    std::thread::Builder::new().name(name.into()).stack_size(64 << 10).spawn(act).map(drop)
}

/// The process of a console. The system tells it to nobody, but keeps it as the third of the
/// handles that a console consists of. It does not promise that. Where it is not so, this finds
/// none, a console that hangs is not ended, and all else goes on as before.
fn host(console: HPCON) -> Option<OwnedHandle> {
    let mut whose = null_mut();
    // SAFETY: a console is a pointer to at least three handles, which are only read. A number
    // that is no handle is an error, and the copy is written to where it says.
    let done = unsafe {
        let third = *(console as *const HANDLE).add(2);
        let own = GetCurrentProcess();
        DuplicateHandle(own, third, own, &mut whose, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, 0)
    };
    if done == 0 {
        return None;
    }
    let host = owned(whose).ok()?;
    let (mut path, mut length) = ([0_u16; 1024], 1024);
    // SAFETY: there is room for as many letters as it is told.
    if unsafe { QueryFullProcessImageNameW(host.as_raw_handle(), 0, path.as_mut_ptr(), &mut length) } == 0 {
        return None;
    }
    let path = String::from_utf16_lossy(&path[..length as usize]).to_lowercase();
    path.ends_with(r"\conhost.exe").then_some(host)
}

fn cells(size: Size) -> COORD {
    let of = |cells: u16| cells.clamp(1, i16::MAX as u16) as i16;
    COORD { X: of(size.columns), Y: of(size.rows) }
}

/// The words with which a program is started, one of which is the console.
struct Attributes(Vec<u64>);

impl Attributes {
    fn new(console: HPCON) -> Result<Self> {
        let mut length = 0;
        // SAFETY: without a list it only says how much room it needs.
        unsafe { InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut length) };
        let mut list = vec![0_u64; length.div_ceil(8)];
        // SAFETY: there is as much room as it asked for.
        if unsafe { InitializeProcThreadAttributeList(list.as_mut_ptr().cast(), 1, 0, &mut length) } == 0 {
            return Err(last().into());
        }
        let mut made = Self(list);
        // SAFETY: the list was begun above. For this word the value itself takes the place of a pointer.
        let done = unsafe {
            UpdateProcThreadAttribute(made.0.as_mut_ptr().cast(), 0, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize, console as *const _, size_of::<HPCON>(), null_mut(), null())
        };
        if done == 0 { Err(last().into()) } else { Ok(made) }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: it was begun, and is ended once.
        unsafe { DeleteProcThreadAttributeList(self.0.as_mut_ptr().cast()) };
    }
}

fn run(command: &CommandBuilder, console: HPCON) -> Result<Process> {
    let words = command.get_argv();
    let program = found(words.first().context("no program was named")?, command);
    let mut line = Vec::new();
    quote(program.as_os_str(), &mut line)?;
    for word in &words[1..] {
        line.push(b' '.into());
        quote(word, &mut line)?;
    }
    line.push(0);
    let mut variables: Vec<u16> = command.iter_full_env_as_str().flat_map(|(name, value)| wide(format!("{name}={value}"))).collect();
    variables.push(0);
    let folder = [command.get_cwd().map(OsString::as_os_str), command.get_env("USERPROFILE")].into_iter().flatten().find(|d| Path::new(d).is_dir()).map(wide);
    let mut attributes = Attributes::new(console)?;
    // SAFETY: numbers and pointers, for which zeros are valid.
    let (mut begin, mut begun): (STARTUPINFOEXW, PROCESS_INFORMATION) = unsafe { (std::mem::zeroed(), std::mem::zeroed()) };
    begin.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    // Otherwise it may get what this process prints to instead of the console.
    begin.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    (begin.StartupInfo.hStdInput, begin.StartupInfo.hStdOutput, begin.StartupInfo.hStdError) = (INVALID_HANDLE_VALUE, INVALID_HANDLE_VALUE, INVALID_HANDLE_VALUE);
    begin.lpAttributeList = attributes.0.as_mut_ptr().cast();
    let program_text = wide(&program);
    // SAFETY: all texts end with a zero, the variables with two, and all of it outlives the call.
    let done = unsafe {
        CreateProcessW(
            program_text.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            0,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            variables.as_ptr().cast(),
            folder.as_ref().map_or(null(), |f| f.as_ptr()),
            &begin.StartupInfo,
            &mut begun,
        )
    };
    if done == 0 {
        return Err(last()).with_context(|| program.display().to_string());
    }
    drop(owned(begun.hThread)?);
    Ok(Process(owned(begun.hProcess)?))
}

/// Looks for a program as shells do, in the folders that the one who starts it has.
fn found(name: &OsStr, command: &CommandBuilder) -> PathBuf {
    let own = PathBuf::from(name);
    let endings = command.get_env("PATHEXT").unwrap_or(OsStr::new(".COM;.EXE;.BAT;.CMD")).to_string_lossy().into_owned();
    // A file without an ending is a script for another system that lies beside ours.
    let of = |path: PathBuf| {
        let exact = path.extension().is_some() && path.is_file();
        let with = |ending: &str| PathBuf::from([path.as_os_str(), OsStr::new(ending)].into_iter().collect::<OsString>());
        if exact { Some(path) } else { endings.split(';').filter(|e| !e.is_empty()).map(with).find(|p| p.is_file()).or_else(|| path.is_file().then(|| path.clone())) }
    };
    if own.components().count() > 1 {
        return of(own.clone()).unwrap_or(own);
    }
    let folders = command.get_env("PATH").unwrap_or_default();
    std::env::split_paths(folders).filter(|f| f.is_absolute()).find_map(|f| of(f.join(&own))).unwrap_or(own)
}

/// Writes a word so that programs read it as it is.
fn quote(word: &OsStr, line: &mut Vec<u16>) -> Result<()> {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    let letters: Vec<u16> = word.encode_wide().collect();
    if letters.contains(&0) {
        bail!("a word with a zero in it: {word:?}");
    }
    if !letters.is_empty() && !letters.iter().any(|l| [b' ', b'\t', b'\n', 0x0b, b'"'].iter().any(|c| u16::from(*c) == *l)) {
        line.extend(letters);
        return Ok(());
    }
    line.push(QUOTE);
    let mut slashes = 0;
    for letter in letters {
        // Only before a quote do they mean anything else than themselves.
        if letter == QUOTE {
            line.extend(std::iter::repeat_n(SLASH, slashes + 1));
        }
        slashes = if letter == SLASH { slashes + 1 } else { 0 };
        line.push(letter);
    }
    line.extend(std::iter::repeat_n(SLASH, slashes));
    line.push(QUOTE);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_reach_a_program_as_they_are() {
        let of = |word: &str| {
            let mut line = Vec::new();
            quote(word.as_ref(), &mut line).unwrap();
            String::from_utf16(&line).unwrap()
        };
        for (word, written) in [("plain", "plain"), ("", "\"\""), ("a b", "\"a b\""), (r"C:\a b\", r#""C:\a b\\""#), (r#"say "x""#, r#""say \"x\"""#), (r#"a\"b"#, r#""a\\\"b""#)] {
            assert_eq!(of(word), written);
        }
        assert!(quote("a\0b".as_ref(), &mut Vec::new()).is_err());
    }

    const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };

    fn more() -> CommandBuilder {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "more"]);
        command
    }

    fn host_of(console: &Console) -> Option<Process> {
        host(console.console.lock().unwrap().unwrap()).map(Process)
    }

    /// If this fails, the system keeps it elsewhere by now, and consoles that hang stay.
    #[test]
    fn the_process_of_a_console_is_found() {
        let (console, _ends) = Console::start(&more(), SIZE).unwrap();
        let host = host_of(&console).expect("the process of the console");
        assert!(host.ended(0).unwrap().is_none());
        console.close();
        assert!(host.ended(BOUND).unwrap().is_some());
    }

    /// On a broken test, not a wait: the end of a process is an event.
    const BOUND: u32 = 60_000;

    /// Consoles that are closed while their programs begin are those that hang.
    #[test]
    fn nothing_stays_of_consoles_that_are_closed_as_soon_as_they_began() {
        for young in [true, false] {
            let mut all = Vec::new();
            for _ in 0..20 {
                let (console, ends) = Console::start(&more(), SIZE).unwrap();
                all.push((host_of(&console).unwrap(), console.first.copy().unwrap()));
                // The other way is the one with the net.
                console.close_as(young);
                drop((console, ends));
            }
            until_closed();
            for (host, first) in all {
                assert!(host.ended(BOUND).unwrap().is_some() && first.ended(BOUND).unwrap().is_some());
            }
        }
    }

    /// If this fails, the system tells it otherwise by now, and the programs of a console that
    /// hangs stay.
    #[test]
    fn the_programs_in_a_console_are_found_and_end_with_it() {
        let (console, [_output, input]) = Console::start(&more(), SIZE).unwrap();
        // It asks where the cursor is before it lets anybody in.
        std::io::Write::write_all(&mut std::fs::File::from(input.try_clone().unwrap()), b"\x1b[1;1R").unwrap();
        let host = host_of(&console).unwrap();
        // SAFETY: the process is open.
        let number = unsafe { GetProcessId(host.0.as_raw_handle()) };
        // The shell and what it started.
        let inside = loop {
            let inside = programs(number);
            if inside.len() >= 2 {
                break inside;
            }
            std::thread::yield_now();
        };
        clear(&host.0);
        for one in inside.into_iter().map(Process).chain([host]) {
            assert!(one.ended(BOUND).unwrap().is_some());
        }
    }
}
