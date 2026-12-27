//! A pseudo console and the first program in it.

use super::host::{self, Host};
use super::{last, owned, pipe, wide};
use crate::Size;
use anyhow::{Context, Result, bail};
use portable_pty::{Child, ChildKiller, CommandBuilder, ExitStatus};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, OwnedHandle, RawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, PROCESSINFOCLASS};
use windows_sys::Win32::Foundation::{DuplicateHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Console::{COORD, HPCON};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, GetExitCodeProcess, GetProcessId, GetProcessTimes, GetThreadTimes, INFINITE,
    InitializeProcThreadAttributeList, OpenProcess, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, QueryFullProcessImageNameW, STARTF_USESTDHANDLES, STARTUPINFOEXW, THREAD_QUERY_LIMITED_INFORMATION, THREAD_SYNCHRONIZE, TerminateProcess,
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
    pub fn of(process: OwnedHandle) -> Self {
        Self(process)
    }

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
    host: Host,
    begun: Instant,
    pub first: Process,
}

/// What a program in it prints is read from the first, and what is written to the second is
/// typed there.
pub type Ours = [OwnedHandle; 2];

impl Console {
    /// The one of the system is taken if `systems` says so, and where the newer one is missing
    /// or does not begin.
    pub fn start(command: &CommandBuilder, size: Size, systems: bool) -> Result<(Self, Ours)> {
        if let Some(newer) = (!systems).then(host::newer).flatten()
            && let Some(made) = Self::on(newer, command, size)?
        {
            return Ok(made);
        }
        Self::on(host::SYSTEM, command, size)?.context("open a pseudo-terminal")
    }

    /// None if it is the console that did not begin and not the program. The system's own says why.
    fn on(host: Host, command: &CommandBuilder, size: Size) -> Result<Option<(Self, Ours)>> {
        let [output, prints] = pipe::pair().context("open a pipe")?;
        let (mut typed, mut input) = (null_mut(), null_mut());
        // SAFETY: both are written to where it says.
        if unsafe { CreatePipe(&mut typed, &mut input, null(), 0) } == 0 {
            return Err(last()).context("open a pipe");
        }
        let (typed, input) = (owned(typed)?, owned(input)?);
        let mut console = 0;
        // SAFETY: both ends are open, and the console has copies of its own.
        let made = unsafe { (host.create)(cells(size), typed.as_raw_handle(), prints.as_raw_handle(), FLAGS, &mut console) };
        if made != 0 {
            if host.systems {
                bail!("open a pseudo-terminal: {:#x}", made);
            }
            return Ok(None);
        }
        // If the other end stayed open here as well, the output would never end.
        drop((typed, prints));
        if !host.systems
            && let Some(process) = process(host, console)
        {
            until_ready(&process);
        }
        match run(command, console) {
            Ok(first) => Ok(Some((Self { console: Mutex::new(Some(console)), host, begun: Instant::now(), first }, [output, input]))),
            Err(why) => {
                drop((output, input));
                let gone = process(host, console).is_some_and(|p| has_ended(&p));
                close(host, console, None, false);
                if gone && !host.systems {
                    host::newer_failed();
                    return Ok(None);
                }
                Err(why)
            }
        }
    }

    /// Whether it draws its screen again when it is told of a size. The newer one asks where the
    /// cursor is instead, and leaves the rest to the terminal.
    pub fn redraws(&self) -> bool {
        self.host.systems
    }

    /// One that is closed keeps its last size.
    pub fn resize(&self, size: Size) -> Result<()> {
        let console = self.console.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(console) = *console else { return Ok(()) };
        // SAFETY: the console is open, and is not closed while it is locked.
        let done = unsafe { (self.host.resize)(console, cells(size)) };
        if done != 0 {
            bail!("a size of {}x{}: {done:#x}", size.columns, size.rows);
        }
        Ok(())
    }

    /// Whether it can drop its copy of the screen.
    pub fn clears(&self) -> bool {
        self.host.clear.is_some()
    }

    /// Drops its copy of the screen but for the row with the cursor. Only where nothing but `cmd`
    /// runs.
    ///
    /// A line that is being typed is drawn at the row where it began. To `cmd` one types in the
    /// editor of the console, which looks for that row at another size, and finds the first if
    /// there is no other for a moment. Every other editor keeps a row of its own that it cannot be
    /// told of, and a program that puts the cursor somewhere at that moment fails.
    ///
    /// What was printed before may still be on its way to the terminal, whose cursor is then
    /// further down than the console takes it to be. After another size the console asks where
    /// it is before a program is told, and the answer comes behind all of that.
    pub fn clear(&self, size: Size) -> Result<()> {
        let Some(clear) = self.host.clear else { bail!("this console cannot be cleared") };
        let console = self.console.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(console) = *console else { return Ok(()) };
        // SAFETY: the process is open.
        if !process(self.host, console).is_some_and(|p| is_of_cmd(unsafe { GetProcessId(p.as_raw_handle()) })) {
            bail!("something else than cmd runs in the console");
        }
        let one = Size { rows: 1, ..size };
        // SAFETY: the console is open, and is not closed while it is locked.
        let done = unsafe { [(self.host.resize)(console, cells(one)), clear(console, 1), (self.host.resize)(console, cells(size))] };
        if done != [0; 3] {
            bail!("the console was not cleared: {done:x?}");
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
        let Some(console) = console else { return };
        if !self.host.systems && process(self.host, console).is_some_and(|p| failed(&p, &self.first.0)) {
            host::newer_failed();
        }
        close(self.host, console, self.first.copy().ok(), just_begun);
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
fn close(by: Host, console: HPCON, first: Option<Process>, at_once: bool) {
    let host = process(by, console);
    if at_once && let Some(host) = &host {
        clear(host, first.as_ref());
    }
    // Some systems wait here until it has ended.
    // SAFETY: it is closed once.
    let end = move || unsafe { (by.close)(console) };
    if thread("console", end).is_err() {
        // SAFETY: as above, as the thread never came about.
        unsafe { (by.close)(console) };
    }
    let Some(host) = host.filter(|_| !at_once) else { return };
    *CLOSING.lock().unwrap_or_else(PoisonError::into_inner) += 1;
    let watch = move || {
        // SAFETY: the process is open.
        let ended = unsafe { WaitForSingleObject(host.as_raw_handle(), MOST) } == WAIT_OBJECT_0;
        // The console does not wait for a program that it never had.
        if !ended || first.as_ref().is_some_and(never_began) {
            clear(&host, first.as_ref());
        }
        done();
    };
    if thread("console-end", watch).is_err() {
        done();
    }
}

fn has_ended(process: &OwnedHandle) -> bool {
    // SAFETY: the process is open.
    unsafe { WaitForSingleObject(process.as_raw_handle(), 0) == WAIT_OBJECT_0 }
}

/// When a process ended, in the count of the system. None if it runs.
fn end_of(process: &OwnedHandle) -> Option<u64> {
    if !has_ended(process) {
        return None;
    }
    let [mut begin, mut end, mut inside, mut outside] = [FILETIME::default(); 4];
    // SAFETY: the process is open, and there is room for each.
    let done = unsafe { GetProcessTimes(process.as_raw_handle(), &mut begin, &mut end, &mut inside, &mut outside) };
    (done != 0).then(|| u64::from(end.dwHighDateTime) << 32 | u64::from(end.dwLowDateTime))
}

/// Whether a console ended by itself. It may also end once its programs have, so it only did if
/// its first program ran on. That one mostly ends then, as it lost its console.
fn failed(host: &OwnedHandle, first: &OwnedHandle) -> bool {
    end_of(host).is_some_and(|host| end_of(first).is_none_or(|first| host < first))
}

/// Whether a program hangs before it has the console that it was started in. Nothing tells it
/// that its console closes, and it is not among the programs of that. One that let go of its
/// console, or that has a window of its own and never takes one, is meant to go on: there may be
/// something in it to save. So whatever cannot be told goes on too.
fn never_began(first: &Process) -> bool {
    // Until it has a console, the system gives the number of whoever started it.
    console_of(&first.0) == Some(std::process::id()) && file_of(&first.0).is_some_and(|file| is_for_console(&file).unwrap_or(false))
}

/// Whether the header of a program says that it runs in a console, and not in windows of its own.
fn is_for_console(file: &Path) -> std::io::Result<bool> {
    const WHERE: u64 = 0x3c;
    const BEGINS: &[u8] = b"PE\0\0";
    const KIND: usize = 92;
    const CONSOLE: [u8; 2] = [3, 0];
    let (mut file, mut at, mut header) = (File::open(file)?, [0; 4], [0; KIND + 2]);
    file.seek(SeekFrom::Start(WHERE))?;
    file.read_exact(&mut at)?;
    file.seek(SeekFrom::Start(u32::from_le_bytes(at).into()))?;
    file.read_exact(&mut header)?;
    Ok(header.starts_with(BEGINS) && header[KIND..] == CONSOLE)
}

/// Ends all that is in a console, and then its process. The programs would not end with that.
fn clear(host: &OwnedHandle, first: Option<&Process>) {
    // Before the others are looked for, as it may get its console just now and is one of them then.
    if let Some(first) = first.filter(|first| never_began(first)) {
        // SAFETY: the process is open.
        unsafe { TerminateProcess(first.0.as_raw_handle(), 1) };
    }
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

/// Waits until the newer console has set itself up. It lets programs in a moment before that, and
/// where one is quicker, the console never reads what is typed: the program shows its prompt and
/// hears nothing. The console tells nobody when it is done, but the thread that it begins with
/// does all of that and nothing else, and then ends. If it is not found, it has ended already.
fn until_ready(host: &OwnedHandle) {
    /// In milliseconds. Usually it takes some tens. With a console that hangs, or one that keeps
    /// that thread, the program starts after this all the same, which would be felt with every
    /// shell. The console comes with this program, so a test sees that before anybody has it.
    const MOST: u32 = 3_000;
    if let Some(first) = first_thread(host) {
        // SAFETY: the thread is open.
        unsafe { WaitForSingleObject(first.as_raw_handle(), MOST) };
    }
}

#[link(name = "ntdll")]
unsafe extern "system" {
    /// Gives the thread of a process that began after another, or the oldest. The library has no
    /// name for it. A list of all threads there are would take longer than a console to begin.
    fn NtGetNextThread(process: HANDLE, after: HANDLE, rights: u32, attributes: u32, flags: u32, thread: *mut HANDLE) -> i32;
}

/// The thread with which a process began, if that still runs.
fn first_thread(process: &OwnedHandle) -> Option<OwnedHandle> {
    // It begins within microseconds of its process, and all others milliseconds later. In the
    // count of the system, which is of 100 nanoseconds.
    const NEAR: u64 = 10_000;
    let mut oldest = null_mut();
    // SAFETY: the process is open, and the handle is written to where it says.
    let done = unsafe { NtGetNextThread(process.as_raw_handle(), null_mut(), THREAD_SYNCHRONIZE | THREAD_QUERY_LIMITED_INFORMATION, 0, 0, &mut oldest) };
    let oldest = (done == 0).then(|| owned(oldest).ok())??;
    let begin_of = |of: unsafe extern "system" fn(HANDLE, *mut FILETIME, *mut FILETIME, *mut FILETIME, *mut FILETIME) -> i32, whose: &OwnedHandle| {
        let [mut begin, mut end, mut inside, mut outside] = [FILETIME::default(); 4];
        // SAFETY: it is open, and there is room for each.
        let done = unsafe { of(whose.as_raw_handle(), &mut begin, &mut end, &mut inside, &mut outside) };
        (done != 0).then(|| u64::from(begin.dwHighDateTime) << 32 | u64::from(begin.dwLowDateTime))
    };
    let (process, thread) = (begin_of(GetProcessTimes, process)?, begin_of(GetThreadTimes, &oldest)?);
    (thread.saturating_sub(process) < NEAR).then_some(oldest)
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

/// The process of a console, to wait for and to end.
fn process(by: Host, console: HPCON) -> Option<OwnedHandle> {
    const RIGHTS: u32 = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_QUERY_INFORMATION;
    let Some(ask) = by.process else { return kept(console, RIGHTS) };
    let mut whose = null_mut();
    // SAFETY: the console is open and of that library, and the handle is written to where it says.
    let done = unsafe { ask(console, RIGHTS, &mut whose) };
    (done == 0).then(|| owned(whose).ok())?
}

/// The same for one of the system. It tells it to nobody, but keeps it as the third of the
/// handles that a console consists of. It does not promise that. Where it is not so, this finds
/// none, a console that hangs is not ended, and all else goes on as before.
fn kept(console: HPCON, rights: u32) -> Option<OwnedHandle> {
    let mut whose = null_mut();
    // SAFETY: a console is a pointer to at least three handles, which are only read. A number
    // that is no handle is an error, and the copy is written to where it says.
    let done = unsafe {
        let third = *(console as *const HANDLE).add(2);
        let own = GetCurrentProcess();
        DuplicateHandle(own, third, own, &mut whose, rights, 0, 0)
    };
    if done == 0 {
        return None;
    }
    let host = owned(whose).ok()?;
    file_of(&host)?.file_name()?.eq_ignore_ascii_case("conhost.exe").then_some(host)
}

/// The file that a process runs.
fn file_of(process: &OwnedHandle) -> Option<PathBuf> {
    let (mut path, mut length) = ([0_u16; 1024], 1024);
    // SAFETY: there is room for as many letters as it is told.
    let done = unsafe { QueryFullProcessImageNameW(process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length) };
    (done != 0).then(|| OsString::from_wide(&path[..length as usize]).into())
}

/// The number of a program that runs in a console: the first, or another if that has ended.
pub fn somebody_in(console: &Console) -> Option<u32> {
    if matches!(console.first.ended(0), Ok(None)) {
        return console.first.process_id();
    }
    let open = console.console.lock().unwrap_or_else(PoisonError::into_inner);
    let host = process(console.host, (*open)?)?;
    // SAFETY: the processes are open.
    unsafe { programs(GetProcessId(host.as_raw_handle())).first().map(|p| GetProcessId(p.as_raw_handle())) }.filter(|id| *id != 0)
}

/// Whether nothing but `cmd` runs in the console that this program has.
pub fn has_only_cmd(program: u32) -> bool {
    // SAFETY: no pointers are passed.
    let program = owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, program) });
    program.is_ok_and(|p| console_of(&p).is_some_and(is_of_cmd))
}

/// The same of a console, by the number of its process.
fn is_of_cmd(host: u32) -> bool {
    let inside = programs(host);
    let is_cmd = |p| file_of(p).is_some_and(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case("cmd.exe")));
    !inside.is_empty() && inside.iter().all(is_cmd)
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
    let (program, mut line) = line_for(program, &words[1..])?;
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

/// The program to start and the line that it is given, so that `program` gets the words as they are.
fn line_for(program: PathBuf, words: &[OsString]) -> Result<(PathBuf, Vec<u16>)> {
    // As the system sees it, which drops blanks and dots at the end of a name.
    let whole = std::path::absolute(&program)?;
    let mut line = Vec::new();
    if is_batch(&whole) {
        // The outer quotes are for the shell, which takes off the first and the last of the line.
        line.extend("cmd.exe /e:ON /v:OFF /d /c \"\"".encode_utf16());
        batch_letters(whole.as_os_str(), &mut line)?;
        line.push(b'"'.into());
        for word in words {
            line.push(b' '.into());
            batch_quote(word, &mut line)?;
        }
        line.push(b'"'.into());
        return Ok((system_folder()?.join("cmd.exe"), line));
    }
    quote(program.as_os_str(), &mut line)?;
    for word in words {
        line.push(b' '.into());
        quote(word, &mut line)?;
    }
    Ok((program, line))
}

/// Whether the system has its shell run that file, which reads the line by rules of its own.
fn is_batch(program: &Path) -> bool {
    program.extension().is_some_and(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
}

/// Asked of the system, as a variable for it may say anything.
fn system_folder() -> Result<PathBuf> {
    let mut path = [0_u16; 1024];
    // SAFETY: there is room for as many letters as it is told.
    let length = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if length == 0 || length > path.len() {
        return Err(last()).context("the folder of the system");
    }
    Ok(OsString::from_wide(&path[..length]).into())
}

/// Writes a word so that a batch file gets it as it is, and the shell that runs that finds nothing
/// in it to act on. The same way as in the standard library of Rust. One that holds nothing but
/// what is known to be harmless stays without quotes, as batch files compare such words.
fn batch_quote(word: &OsStr, line: &mut Vec<u16>) -> Result<()> {
    const PLAIN: &[u8] = b"#$*+-./:?@\\_";
    // One at the end would take away the meaning of a quote that the file itself puts behind it.
    let ends_so = word.encode_wide().last().is_none_or(|l| l == u16::from(b'\\'));
    let is_plain = |letter: u16| match u8::try_from(letter) {
        Ok(l) if l.is_ascii() => l.is_ascii_alphanumeric() || PLAIN.contains(&l),
        Ok(l) => l > 0x9f,
        Err(_) => true,
    };
    if !ends_so && word.encode_wide().all(is_plain) {
        return batch_letters(word, line);
    }
    line.push(b'"'.into());
    batch_letters(word, line)?;
    let slashes = word.encode_wide().collect::<Vec<_>>().iter().rev().take_while(|l| **l == u16::from(b'\\')).count();
    line.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
    line.push(b'"'.into());
    Ok(())
}

/// The letters of a word that stands in quotes, or that needs none.
fn batch_letters(word: &OsStr, line: &mut Vec<u16>) -> Result<()> {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    const PERCENT: u16 = b'%' as u16;
    let mut slashes = 0;
    for letter in word.encode_wide() {
        if [0, u16::from(b'\r'), u16::from(b'\n')].contains(&letter) {
            bail!("a batch file cannot be given a word with a zero or a line break in it: {word:?}");
        }
        if letter == QUOTE {
            line.extend(std::iter::repeat_n(SLASH, slashes));
            line.push(QUOTE);
        }
        if letter == PERCENT {
            // Names a part of a variable that is always there, and none of its letters. What
            // follows then begins no name of another one.
            line.extend("%%cd:~,".encode_utf16());
        }
        slashes = if letter == SLASH { slashes + 1 } else { 0 };
        line.push(letter);
    }
    Ok(())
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

    #[test]
    fn a_batch_file_gets_a_line_that_its_shell_does_not_act_on() {
        let of = |program: &str, words: &[&str]| {
            let (program, line) = line_for(program.into(), &words.iter().map(OsString::from).collect::<Vec<_>>()).unwrap();
            (program.file_name().unwrap().to_ascii_lowercase(), String::from_utf16(&line).unwrap())
        };
        for name in ["a.cmd", "a.BAT", "a.cMd", "a.cmd. ", "a.bat ."] {
            let (program, line) = of(&format!(r"C:\b c\{name}"), &["x"]);
            let written = format!(r#"cmd.exe /e:ON /v:OFF /d /c ""C:\b c\{}" x""#, name.trim_end_matches([' ', '.']));
            assert_eq!((program, line), ("cmd.exe".into(), written));
        }
        for name in ["a.exe", "a.cmd.exe", "cmd", "a.cmdx"] {
            let whole = format!(r"C:\{name}");
            assert_eq!(of(&whole, &["x&y"]), (name.into(), format!("{whole} x&y")));
        }
        for (word, written) in [
            ("plain-1.txt", "plain-1.txt"),
            (r"C:\a\b", r"C:\a\b"),
            ("ü日", "ü日"),
            ("", r#""""#),
            (r"C:\a\", r#""C:\a\\""#),
            ("a&b", r#""a&b""#),
            ("a|b^c!(d)", r#""a|b^c!(d)""#),
            ("%PATH%", r#""%%cd:~,%PATH%%cd:~,%""#),
            (r#"a"b"#, r#""a""b""#),
            (r#"a\"b"#, r#""a\\""b""#),
        ] {
            assert_eq!(of(r"C:\a.cmd", &[word]).1, format!(r#"cmd.exe /e:ON /v:OFF /d /c ""C:\a.cmd" {written}""#));
        }
        for bad in ["a\0b", "a\nb", "a\rb"] {
            assert!(line_for(r"C:\a.cmd".into(), &[bad.into()]).is_err());
        }
    }

    const TOLD: &str = "ORI_TEST_TOLD";
    const OWN: &str = "ORI_TEST_OWN";

    /// Not a test by itself: a batch file starts this program again, and this writes down the
    /// words that came.
    #[test]
    fn tells_its_words() {
        if let Some(file) = std::env::var_os(TOLD) {
            let words: Vec<_> = std::env::args().skip_while(|word| word != "--").skip(1).collect();
            std::fs::write(file, words.join("\n")).unwrap();
        }
    }

    #[test]
    fn words_reach_a_batch_file_as_they_are_and_nothing_else_runs() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../.local/test/batch & %PATH% {}", std::process::id()));
        let folder = std::path::absolute(folder).unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        let (script, told) = (folder.join("run (it).cmd"), folder.join("told"));
        std::fs::write(&script, format!("@\"%{OWN}%\" --exact windows::console::tests::tells_its_words -- %*\r\n")).unwrap();
        let words = ["plain", "", "a b", "a&echo x>ran", "a|b", "a^b", "%PATH%", "%", "!PATH!", "a\"b", "a\"&echo x>ran&\"b", "(a) [b]", r"C:\a b\", "a<b", "ü日"];
        for systems in host::to_try() {
            let mut command = CommandBuilder::new(&script);
            command.args(words);
            command.cwd(&folder);
            command.env(TOLD, &told);
            command.env(OWN, std::env::current_exe().unwrap());
            let (console, [_output, input]) = Console::start(&command, SIZE, systems).unwrap();
            std::io::Write::write_all(&mut std::fs::File::from(input.try_clone().unwrap()), b"\x1b[1;1R\x1b[?62c").unwrap();
            assert_eq!(console.first.ended(BOUND).unwrap().unwrap().exit_code(), 0);
            assert_eq!(std::fs::read_to_string(&told).unwrap().split('\n').collect::<Vec<_>>(), words);
            std::fs::remove_file(&told).unwrap();
            let left: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|f| f.unwrap().file_name()).collect();
            assert_eq!(left, ["run (it).cmd"], "something else ran");
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }

    const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };

    fn more() -> CommandBuilder {
        let mut command = CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "more"]);
        command
    }

    fn host_of(console: &Console) -> Option<Process> {
        process(console.host, console.console.lock().unwrap().unwrap()).map(Process)
    }

    /// If this fails, the system keeps it elsewhere by now, and consoles that hang stay.
    #[test]
    fn the_process_of_a_console_is_found() {
        for systems in host::to_try() {
            let (console, _ends) = Console::start(&more(), SIZE, systems).unwrap();
            assert_eq!(console.host.systems, systems);
            let host = host_of(&console).expect("the process of the console");
            assert!(host.ended(0).unwrap().is_none());
            console.close();
            assert!(host.ended(BOUND).unwrap().is_some());
        }
    }

    /// On a broken test, not a wait: the end of a process is an event.
    const BOUND: u32 = 60_000;

    /// Consoles that are closed while their programs begin are those that hang.
    #[test]
    fn nothing_stays_of_consoles_that_are_closed_as_soon_as_they_began() {
        for (young, systems) in [true, false].into_iter().flat_map(|young| host::to_try().into_iter().map(move |systems| (young, systems))) {
            let mut all = Vec::new();
            for _ in 0..20 {
                let (console, ends) = Console::start(&more(), SIZE, systems).unwrap();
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

    /// Is ended with the test, whatever comes of that.
    struct Frozen(Process);

    impl Drop for Frozen {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }

    #[link(name = "ntdll")]
    unsafe extern "system" {
        /// The library has no name for it.
        fn NtSuspendProcess(process: HANDLE) -> i32;
    }

    /// A console whose first program hangs before it has it.
    fn frozen(program: &str, systems: bool) -> (Console, Ours, Frozen) {
        loop {
            let (console, ends) = Console::start(&CommandBuilder::new(program), SIZE, systems).unwrap();
            let first = Frozen(console.first.copy().unwrap());
            // SAFETY: the process is open.
            assert_eq!(unsafe { NtSuspendProcess(first.0.0.as_raw_handle()) }, 0);
            // On a loaded machine it can have been quicker.
            if console_of(&first.0.0) == Some(std::process::id()) {
                return (console, ends, first);
            }
        }
    }

    /// Each console, closed at once and as one that has been there for long.
    fn both_ways() -> impl Iterator<Item = (bool, bool)> {
        host::to_try().into_iter().flat_map(|systems| [(systems, true), (systems, false)])
    }

    #[test]
    fn a_program_that_hangs_before_it_has_its_console_ends_with_it() {
        let all: Vec<_> = both_ways().map(|(systems, at_once)| (frozen("cmd.exe", systems), systems, at_once)).collect();
        for ((console, _, first), _, at_once) in &all {
            assert!(never_began(&first.0));
            console.close_as(*at_once);
        }
        for ((_, _, first), systems, at_once) in &all {
            assert!(first.0.ended(BOUND).unwrap().is_some(), "of the system: {systems}, at once: {at_once}");
        }
    }

    /// It is frozen here as well, so that no window comes up.
    #[test]
    fn a_program_with_windows_of_its_own_outlives_its_console() {
        const OURS: u32 = 7;
        let all: Vec<_> = both_ways().map(|(systems, at_once)| (frozen("explorer.exe", systems), systems, at_once)).collect();
        all.iter().for_each(|((console, ..), _, at_once)| console.close_as(*at_once));
        until_closed();
        for ((_, _, first), systems, at_once) in &all {
            // SAFETY: the process is open.
            unsafe { TerminateProcess(first.0.0.as_raw_handle(), OURS) };
            // Whoever ended it first said with what.
            assert_eq!(first.0.ended(BOUND).unwrap().unwrap().exit_code(), OURS, "of the system: {systems}, at once: {at_once}");
        }
    }

    #[test]
    fn a_program_says_whether_it_runs_in_a_console() {
        assert!(is_for_console(&std::env::current_exe().unwrap()).unwrap());
        let explorer = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("explorer.exe");
        assert!(!is_for_console(&explorer).unwrap());
        // No program, and one that is not there.
        assert!(!is_for_console(Path::new("Cargo.toml")).unwrap_or(false));
        assert!(is_for_console(Path::new("not-there-at-all")).is_err());
    }

    /// Whether the newer one would be given up for this. It is put away as one of the system, so
    /// that the other tests still have it.
    fn fails(console: &Console, host: &OwnedHandle) -> bool {
        let fails = failed(host, &console.first.0);
        let made = console.console.lock().unwrap().take().unwrap();
        close(Host { systems: true, ..console.host }, made, console.first.copy().ok(), false);
        fails
    }

    /// With what only the newer one can be asked.
    fn newer(command: &CommandBuilder) -> (Console, Ours, OwnedHandle) {
        let (console, ends) = Console::start(command, SIZE, false).unwrap();
        assert!(!console.host.systems);
        let host = process(console.host, console.console.lock().unwrap().unwrap()).unwrap();
        (console, ends, host)
    }

    /// One that came sooner would now and then hear nothing of what is typed.
    #[test]
    fn a_program_comes_when_the_newer_console_has_set_itself_up() {
        if !host::to_try().contains(&false) {
            return;
        }
        for _ in 0..20 {
            let (console, _ends, host) = newer(&more());
            // The program waits for a key, so the thread it began with is there to be found.
            assert!(first_thread(&console.first.0).is_some(), "threads are not found any more");
            // SAFETY: the thread is open.
            let ended = |thread: OwnedHandle| unsafe { WaitForSingleObject(thread.as_raw_handle(), 0) == WAIT_OBJECT_0 };
            assert!(first_thread(&host).is_none_or(ended), "the console still sets itself up");
        }
    }

    #[test]
    fn a_program_that_ends_or_crashes_is_not_taken_for_a_console_that_did() {
        if !host::to_try().contains(&false) {
            return;
        }
        const CRASH: u32 = 0xC000_0005;
        let mut command = CommandBuilder::new("cmd.exe");
        command.args(["/d", "/c", "exit 3"]);
        for _ in 0..20 {
            let (console, _ends, host) = newer(&command);
            assert_eq!(console.first.ended(BOUND).unwrap().unwrap().exit_code(), 3);
            assert!(!fails(&console, &host), "it ended");
            // As soon as it was made, before it has the console or just as it gets it.
            let (console, _ends, host) = newer(&more());
            // SAFETY: the process is open.
            unsafe { TerminateProcess(console.first.0.as_raw_handle(), CRASH) };
            assert_eq!(console.first.ended(BOUND).unwrap().unwrap().exit_code(), CRASH);
            assert!(!fails(&console, &host), "it crashed");
        }
        let (console, _ends, host) = newer(&more());
        assert!(!fails(&console, &host), "it runs");
        until_closed();
    }

    #[test]
    fn a_console_that_ended_before_its_program_is_known() {
        if !host::to_try().contains(&false) {
            return;
        }
        for _ in 0..20 {
            let (console, _ends, host) = newer(&more());
            // SAFETY: the process is open.
            unsafe { TerminateProcess(host.as_raw_handle(), 1) };
            assert!(Process(host.try_clone().unwrap()).ended(BOUND).unwrap().is_some());
            assert!(failed(&host, &console.first.0), "its program may still run");
            assert!(console.first.ended(BOUND).unwrap().is_some());
            assert!(fails(&console, &host));
        }
    }

    #[test]
    fn a_program_that_is_missing_is_an_error_of_either() {
        for systems in host::to_try() {
            assert!(Console::start(&CommandBuilder::new("not-there-at-all"), SIZE, systems).is_err());
        }
    }

    /// If this fails, the system tells it otherwise by now, and the programs of a console that
    /// hangs stay.
    #[test]
    fn the_programs_in_a_console_are_found_and_end_with_it() {
        host::to_try().into_iter().for_each(found_and_end);
    }

    fn found_and_end(systems: bool) {
        let (console, [_output, input]) = Console::start(&more(), SIZE, systems).unwrap();
        // It asks where the cursor is before it lets anybody in, and the newer one what this is.
        std::io::Write::write_all(&mut std::fs::File::from(input.try_clone().unwrap()), b"\x1b[1;1R\x1b[?62c").unwrap();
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
        clear(&host.0, None);
        // A program may take longer to end than its console, which looks like one that failed.
        fails(&console, &host.0);
        for one in inside.into_iter().map(Process).chain([host]) {
            assert!(one.ended(BOUND).unwrap().is_some());
        }
    }
}
