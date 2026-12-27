//! Terminals of Windows, by ConPTY, and what processes there pass on to each other.

mod console;
mod host;
pub mod pipe;
pub mod screen;
pub mod shared;

use crate::{Master, Session, Sink, Size, Variables, Writer};
use anyhow::{Result, bail};
use console::{Console, Process};
pub use console::{has_only_cmd, until_closed};
use portable_pty::Child;
pub(crate) use portable_pty::CommandBuilder as Command;
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Error, ErrorKind, Read};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle};
use std::ptr::null;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, Once, PoisonError};
use windows_sys::Win32::Foundation::{HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_PIPE, GetFileType};
use windows_sys::Win32::System::Console::{FreeConsole, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCtrlHandler, SetStdHandle};
use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent, WaitForSingleObject};

/// Text as the system takes it, with a zero at its end.
fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

fn last() -> Error {
    Error::last_os_error()
}

/// What the system just opened, or why it did not.
fn owned(handle: HANDLE) -> std::io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(last());
    }
    // SAFETY: it was opened for the caller, who gives it away here.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Something that happens once, and is known from then on until it is taken back.
#[derive(Debug)]
pub struct Event(OwnedHandle);

impl Event {
    pub fn new() -> std::io::Result<Self> {
        // SAFETY: no pointers are passed.
        Ok(Self(owned(unsafe { CreateEventW(null(), 1, 0, null()) })?))
    }

    fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    pub fn set(&self) {
        // SAFETY: it is open.
        unsafe { SetEvent(self.raw()) };
    }

    pub fn reset(&self) {
        // SAFETY: it is open.
        unsafe { ResetEvent(self.raw()) };
    }

    pub fn is_set(&self) -> bool {
        // SAFETY: it is open.
        unsafe { WaitForSingleObject(self.raw(), 0) == WAIT_OBJECT_0 }
    }
}

/// Keeps what this process prints to from programs that it starts and that outlive it: who
/// waits for the end of that would wait for them.
pub fn keep_own_streams() {
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: one that is not there is an error, which changes nothing.
        unsafe { SetHandleInformation(GetStdHandle(which), HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Sends what this process prints from now on nowhere, and leaves the console it may have come
/// to by whoever started it. Whoever read it may be gone, and then printing a word would end
/// this process, as would the end of that console.
pub fn hush_own_streams() -> std::io::Result<()> {
    use std::os::windows::io::IntoRawHandle;
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        let nothing = File::options().read(true).write(true).open("NUL")?;
        // SAFETY: it is open, and stays so for as long as this process runs.
        if unsafe { SetStdHandle(which, nothing.into_raw_handle()) } == 0 {
            return Err(last());
        }
    }
    // SAFETY: no pointers are passed. Without a console it fails, and changes nothing.
    unsafe { FreeConsole() };
    Ok(())
}

/// The variables a program would begin with now: those of this process, and what the person
/// or an installer has set since it began.
pub fn variables() -> Variables {
    Command::new("").iter_full_env_as_str().map(|(name, value)| (name.into(), value.into())).collect()
}

/// What reads and writes a terminal has to go on with, or to end.
pub(crate) struct Hold {
    /// Ends the reading.
    stop: Arc<Event>,
    /// Ends when it has ended.
    reading: Option<Receiver<()>>,
    /// If it is ours, what runs in it ends with it. Whoever waits for the first program has it too.
    console: Option<Arc<Console>>,
}

impl Hold {
    pub fn let_go(&mut self) {
        if let Some(console) = &self.console {
            console.close();
        }
        self.stop.set();
    }
}

/// Our end of a terminal. Any process may have a copy to read from and write to. What runs
/// there ends with the last that has its console.
pub struct Terminal {
    output: Arc<OwnedHandle>,
    input: Arc<OwnedHandle>,
    console: Option<Arc<Console>>,
    /// Nobody can be asked for it.
    size: Arc<Mutex<Size>>,
    redraws: bool,
    clears: bool,
}

/// The first program on a terminal, which goes on when this is dropped.
pub(crate) struct First(Process);

impl First {
    pub fn pid(&self) -> Option<u32> {
        self.0.process_id()
    }

    pub fn wait(&mut self) -> u32 {
        self.0.wait().map_or(1, |status| status.exit_code())
    }
}

/// Has the programs that this process starts end by Ctrl+C. Whoever started it may ignore that key,
/// as a launcher or an updater does that was begun in a process group of its own. That passes on to
/// all that comes after, and then nothing in a terminal could be stopped.
fn let_programs_hear() {
    static ONCE: Once = Once::new();
    // SAFETY: no function is passed, which means that the key is not ignored any more.
    ONCE.call_once(|| unsafe {
        SetConsoleCtrlHandler(None, 0);
    });
}

/// Starts a program on a new one.
pub(crate) fn start(command: Command, size: Size, systems: bool) -> Result<(First, Terminal)> {
    let_programs_hear();
    let (console, [output, input]) = Console::start(&command, size, systems)?;
    let first = First(console.first.copy()?);
    let (redraws, clears) = (console.redraws(), console.clears());
    Ok((first, Terminal { output: Arc::new(output), input: Arc::new(input), console: Some(Arc::new(console)), size: Arc::new(Mutex::new(size)), redraws, clears }))
}

impl Terminal {
    /// One whose console another process has.
    pub fn given(output: OwnedHandle, input: OwnedHandle, size: Size) -> Result<Self> {
        for end in [&output, &input] {
            // SAFETY: it is open.
            if unsafe { GetFileType(end.as_raw_handle()) } != FILE_TYPE_PIPE {
                bail!("what was handed over is no terminal");
            }
        }
        Ok(Self { output: Arc::new(output), input: Arc::new(input), console: None, size: Arc::new(Mutex::new(size)), redraws: true, clears: false })
    }

    pub fn copy(&self) -> Result<Self> {
        Ok(Self { output: self.output.clone(), input: self.input.clone(), console: self.console.clone(), size: self.size.clone(), redraws: self.redraws, clears: self.clears })
    }

    /// Whether its console draws the screen again whenever it is told of a size.
    pub fn redraws(&self) -> bool {
        self.redraws
    }

    /// What the process that has the console says of that.
    pub fn that_redraws(self, redraws: bool) -> Self {
        Self { redraws, ..self }
    }

    /// Whether its console can drop its copy of the screen.
    pub fn clears(&self) -> bool {
        self.clears
    }

    /// What the process that has the console says of that.
    pub fn that_clears(self, clears: bool) -> Self {
        Self { clears, ..self }
    }

    /// Has its console drop its copy of the screen, but for the row with the cursor, where nothing
    /// but `cmd` runs. Without its console it does nothing.
    pub fn clear(&self) -> Result<()> {
        let size = self.size()?;
        self.console.as_ref().map_or(Ok(()), |c| c.clear(size))
    }

    /// What another process needs to read and write it.
    pub fn ends(&self) -> [BorrowedHandle<'_>; 2] {
        [self.output.as_handle(), self.input.as_handle()]
    }

    /// Without its console this only remembers it.
    pub fn resize(&self, size: Size) -> Result<()> {
        if let Some(console) = &self.console {
            console.resize(size)?;
        }
        *self.size.lock().unwrap_or_else(PoisonError::into_inner) = size;
        Ok(())
    }

    /// The size that its programs are told.
    pub fn size(&self) -> Result<Size> {
        Ok(*self.size.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// There is no such thing, so it is the first one.
    pub fn foreground(&self, first: Option<u32>) -> Option<u32> {
        first
    }
}

/// Reads until the last program is gone, or until it is told to stop.
pub(crate) struct Reader {
    from: Arc<OwnedHandle>,
    came: Event,
    stop: Arc<Event>,
}

impl Read for Reader {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        // A program that never pauses must not keep it from stopping.
        if self.stop.is_set() {
            return Err(ErrorKind::BrokenPipe.into());
        }
        pipe::read(&self.from, &self.came, &self.stop, into)?.ok_or_else(|| ErrorKind::BrokenPipe.into())
    }
}

pub(crate) type Ends = (Hold, Reader, Writer);

fn ends(terminal: &Terminal) -> Result<Ends> {
    let stop = Arc::new(Event::new()?);
    let reader = Reader { from: terminal.output.clone(), came: Event::new()?, stop: stop.clone() };
    Ok((Hold { stop, reading: None, console: None }, reader, Writer::to(File::from(terminal.input.try_clone()?))?))
}

/// The ends to read from and to write to.
pub(crate) fn open(terminal: &Terminal, _: &First) -> Result<Ends> {
    let (mut hold, reader, writer) = ends(terminal)?;
    hold.console = terminal.console.clone();
    Ok((hold, reader, writer))
}

/// Says when nobody reads any more.
struct Until<S>(S, #[allow(dead_code)] Sender<()>);

impl<S: Sink> Sink for Until<S> {
    fn output(&mut self, bytes: &[u8]) {
        self.0.output(bytes);
    }

    fn exited(&mut self, code: u32) {
        self.0.exited(code);
    }

    fn lost(&mut self) {
        self.0.lost();
    }
}

impl Session {
    /// Reads and writes a terminal whose program belongs to somebody else, who sends what
    /// it ended with. It ends once nobody has its console any more.
    pub fn over<S: Sink>(terminal: Terminal, pid: Option<u32>, code: Receiver<u32>, sink: impl FnOnce(Writer) -> S) -> Result<Self> {
        let (mut hold, reader, writer) = ends(&terminal)?;
        let (reads, reading) = channel();
        hold.reading = Some(reading);
        Self::with(terminal, (hold, reader, writer), pid, code, |writer| Until(sink(writer), reads))
    }

    /// Reads no more. All that was read has gone to the sink when this returns, and what
    /// comes after that is for whoever reads next.
    pub fn stop(mut self) {
        let reading = self.hold.reading.take();
        drop(self);
        // It never says anything, and is gone with the one who reads.
        let _ = reading.map(|r| r.recv());
    }
}

/// The output goes on until the console is closed, so that follows the last program.
pub(crate) struct Ended(Master);

impl Ended {
    pub fn of(master: &Master) -> Self {
        Self(master.clone())
    }

    pub fn told(self) {
        let last = self.0.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(console) = last.and_then(|t| t.console) {
            console.close();
        }
    }
}

pub(crate) fn usual() -> Command {
    Command::new(shell())
}

/// The newest PowerShell there is, as in Windows Terminal; the system has no
/// setting for the shell a person prefers.
pub fn shell() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let installed = |name: &&str| std::env::split_paths(&path).any(|d| d.join(name).is_file());
    let found = ["pwsh.exe", "powershell.exe"].iter().find(|n| installed(n));
    found.map(Into::into).or_else(|| std::env::var_os("ComSpec")).unwrap_or_else(|| "cmd.exe".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Program, Spec};
    use std::time::Duration;

    const SIZE: Size = Size { rows: 24, columns: 80, width: 640, height: 384 };
    /// A bound on a broken test, not a wait: every receive is woken by an event.
    const LIMIT: Duration = Duration::from_secs(60);

    enum Got {
        Output(Vec<u8>),
        Exited(u32),
    }

    struct Forward(Sender<Got>, Writer);

    impl Sink for Forward {
        fn output(&mut self, bytes: &[u8]) {
            // The console begins with asking where the cursor is, and waits for that. The newer one
            // asks what this is as well.
            for (asked, answer) in [(&b"\x1b[6n"[..], &b"\x1b[1;1R"[..]), (b"\x1b[c", b"\x1b[?62c")] {
                if bytes.windows(asked.len()).any(|w| w == asked) {
                    self.1.answer(answer.to_vec());
                }
            }
            let _ = self.0.send(Got::Output(bytes.into()));
        }
        fn exited(&mut self, code: u32) {
            let _ = self.0.send(Got::Exited(code));
        }
    }

    fn cmd(line: &str) -> Spec {
        Spec { command: ["cmd.exe", "/d", "/q", "/c", line].map(String::from).into(), ..Spec::default() }
    }

    fn until(heard: &Receiver<Got>, seen: &mut String, wanted: &str) {
        while !seen.contains(wanted) {
            match heard.recv_timeout(LIMIT).unwrap() {
                Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
                Got::Exited(code) => panic!("exited with {code} before {wanted:?}; saw {seen:?}"),
            }
        }
    }

    fn finish(heard: &Receiver<Got>) -> (String, u32) {
        let mut seen = String::new();
        loop {
            match heard.recv_timeout(LIMIT).unwrap() {
                Got::Output(bytes) => seen.push_str(&String::from_utf8_lossy(&bytes)),
                Got::Exited(code) => return (seen, code),
            }
        }
    }

    #[test]
    fn a_console_passes_output_environment_directory_and_exit_code() {
        for systems_console in host::to_try() {
            let mut spec = Spec { systems_console, ..cmd("echo [%TERM%] [%ADDED%]& cd & exit 7") };
            spec.environment = [("ADDED".into(), Some("yes".into()))].into();
            spec.directory = Some(r"C:\Windows".into());
            let (sender, heard) = channel();
            let session = Session::spawn(&spec, SIZE, |w| Forward(sender, w)).unwrap();
            assert_eq!(crate::Source::redraws(&session), systems_console, "it is not the console that was asked for");
            let (seen, code) = finish(&heard);
            assert!(seen.contains("[xterm-256color] [yes]") && seen.contains("C:\\Windows\r\n"), "{seen:?}");
            assert_eq!(code, 7);
        }
    }

    #[test]
    fn a_missing_program_is_an_error_of_the_console_too() {
        let spec = Spec { command: vec!["not-there-at-all".into()], ..Spec::default() };
        assert!(Session::spawn(&spec, SIZE, |w| Forward(channel().0, w)).is_err());
    }

    /// What a program ends with that is told that its console closes.
    const CLOSED: u32 = 0xc000_013a;
    /// What one ends with that is not asked.
    const ENDED: u32 = 1;

    fn console_of(session: &Session) -> Arc<Console> {
        session.master.lock().unwrap().as_ref().unwrap().console.clone().unwrap()
    }

    /// A bound on a broken test, not a wait: the end of a process is an event.
    const MOST: u32 = 60_000;

    #[test]
    fn closing_a_session_ends_its_program() {
        for (just_begun, code, systems_console) in [(true, ENDED, true), (false, CLOSED, true), (true, ENDED, false), (false, CLOSED, false)] {
            let (sender, heard) = channel();
            let session = Session::spawn(&Spec { systems_console, ..cmd("echo ready& pause") }, SIZE, |w| Forward(sender, w)).unwrap();
            until(&heard, &mut String::new(), "ready");
            let console = console_of(&session);
            console.close_as(just_begun);
            drop(session);
            assert_eq!(console.first.ended(MOST).unwrap().unwrap().exit_code(), code);
        }
    }

    const SAYS: &str = "ORI_TEST_SAYS";
    /// A Sixel, a picture of kitty and the beginning of tmux in control mode, with text around.
    const PICTURES: &str = "one\x1bPq#0;2;0;0;0#0~~-\x1b\\two\x1b_Gf=24,s=1,v=1,a=T;AAAA\x1b\\three\x1bP1000p%begin 1 1 0\r\n%end 1 1 0\r\n%exit\r\n\x1b\\four";

    /// Not a test by itself, as the next one.
    #[test]
    fn says() {
        use std::io::Write;
        use windows_sys::Win32::System::Console::{ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, SetConsoleMode};
        if std::env::var_os(SAYS).is_some() {
            // SAFETY: the mode is written to where it says, and is there for the second.
            unsafe {
                let (to, mut mode) = (GetStdHandle(STD_OUTPUT_HANDLE), 0);
                assert_ne!(GetConsoleMode(to, &mut mode), 0);
                assert_ne!(SetConsoleMode(to, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING), 0);
            }
            let mut to = std::io::stdout().lock();
            to.write_all(PICTURES.as_bytes()).unwrap();
            to.flush().unwrap();
        }
    }

    #[test]
    fn pictures_and_tmux_arrive_as_they_were_printed() {
        if !host::to_try().contains(&false) {
            return;
        }
        let own = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let command = [&own, "--exact", "windows::tests::says", "--nocapture"].map(String::from).into();
        let spec = Spec { command, environment: [(SAYS.into(), Some("yes".into()))].into(), ..Spec::default() };
        let (sender, heard) = channel();
        let _session = Session::spawn(&spec, SIZE, |w| Forward(sender, w)).unwrap();
        let (seen, code) = finish(&heard);
        assert!(seen.contains(PICTURES), "{seen:?}");
        assert_eq!(code, 0);
    }

    const DEAF: &str = "ORI_TEST_DEAF";

    /// Not a test by itself: another starts this program again, and this is what runs then.
    #[test]
    fn deaf() {
        unsafe extern "system" fn hears(_: u32) -> i32 {
            loop {
                std::thread::park();
            }
        }
        if std::env::var_os(DEAF).is_some() {
            // SAFETY: it is a function, which is there for as long as this process.
            assert_ne!(unsafe { SetConsoleCtrlHandler(Some(hears), 1) }, 0);
            println!("ready");
            loop {
                std::thread::park();
            }
        }
    }

    #[test]
    fn closing_a_session_ends_a_program_that_does_not_listen() {
        let own = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let command = [&own, "--exact", "windows::tests::deaf", "--nocapture"].map(String::from).into();
        let spec = Spec { command, environment: [(DEAF.into(), Some("yes".into()))].into(), ..Spec::default() };
        let (sender, heard) = channel();
        let session = Session::spawn(&spec, SIZE, |w| Forward(sender, w)).unwrap();
        until(&heard, &mut String::new(), "ready");
        let console = console_of(&session);
        // As one that has been there for long.
        console.close_as(false);
        drop(session);
        assert!(console.first.ended(MOST).unwrap().is_some());
    }

    /// The system promises this nowhere. If it fails, a window that takes up a shell after a
    /// crash stays empty until something is printed.
    #[test]
    fn the_console_of_the_system_that_is_told_the_size_it_has_draws_its_screen_again() {
        let (sender, heard) = channel();
        let session = Session::spawn(&Spec { systems_console: true, ..cmd("echo shown& set /p x=") }, SIZE, |w| Forward(sender, w)).unwrap();
        until(&heard, &mut String::new(), "shown");
        crate::Source::resize(&session, SIZE).unwrap();
        let mut again = String::new();
        until(&heard, &mut again, "shown");
        assert!(again.contains("\x1b[H") && !again.contains("\x1b[8;"), "{again:?}");
    }

    #[test]
    fn who_reads_can_change_in_the_middle_and_nothing_is_lost() {
        let (program, terminal) = Program::start(&cmd("for /L %i in (1,1,3000) do @echo n%i.& if %i==3000 set /p x="), SIZE, None).unwrap();
        let mut seen = String::new();
        for wanted in ["n100.", "n500.", "n900.", "n3000."] {
            let (sender, heard) = channel();
            let session = Session::over(terminal.copy().unwrap(), program.pid(), channel().1, |w| Forward(sender, w)).unwrap();
            until(&heard, &mut seen, wanted);
            session.stop();
            while let Ok(Got::Output(bytes)) = heard.try_recv() {
                seen.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
        let numbers: Vec<u32> = seen.split('n').filter_map(|part| part.split_once('.')?.0.parse().ok()).collect();
        assert_eq!(numbers, (1..=3000).collect::<Vec<_>>());
        terminal.resize(Size { rows: 30, columns: 100, ..SIZE }).unwrap();
        assert_eq!(terminal.size().unwrap().columns, 100);
        // As one that has been there for long, however quick it was.
        terminal.console.as_ref().unwrap().close_as(false);
        drop(terminal);
        assert_eq!(program.wait(), CLOSED);
    }

    #[test]
    fn a_line_carries_both_ways_at_once_and_knows_who_came() {
        use std::io::Write;
        let name = format!(r"\\.\pipe\ori-test-{}", std::process::id());
        assert!(!pipe::is_there(&name));
        let (listener, woken) = (pipe::Listener::bind(&name).unwrap(), Event::new().unwrap());
        assert!(pipe::is_there(&name));
        assert!(pipe::Listener::bind(&name).is_err(), "the name is taken");
        let far = name.clone();
        let theirs = std::thread::spawn(move || {
            let line = pipe::Line::connect(&far).unwrap();
            // Waits for an answer while it writes more than there is room for.
            let reads = line.try_clone().unwrap();
            let reading = std::thread::spawn(move || {
                let mut all = Vec::new();
                (&reads).read_to_end(&mut all).unwrap();
                all
            });
            (&line).write_all(&vec![7; 1 << 20]).unwrap();
            reading.join().unwrap()
        });
        let line = loop {
            if let Some(line) = listener.next(&woken).unwrap() {
                break line;
            }
        };
        let mut much = vec![0; 1 << 20];
        (&line).read_exact(&mut much).unwrap();
        assert!(line.is_ours() && line.caller().unwrap() == pipe::Who::own().unwrap());
        (&line).write_all(b"answer").unwrap();
        line.shutdown(std::net::Shutdown::Both).unwrap();
        assert_eq!(theirs.join().unwrap(), b"answer");
        woken.set();
        assert!(listener.next(&woken).unwrap().is_none());
        drop((listener, line));
        assert!(!pipe::is_there(&name));
    }
}
