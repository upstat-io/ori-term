//! Lines between processes of one person on this machine, by named pipes: who may open one,
//! and who is at the other end.

use super::{Event, last, owned, wide};
use std::io::{Error, ErrorKind, Read, Result, Write};
use std::net::Shutdown;
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_BROKEN_PIPE, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED,
    ERROR_IO_PENDING, ERROR_PIPE_NOT_CONNECTED, GENERIC_READ, GENERIC_WRITE, HANDLE, LocalFree, WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, PSECURITY_DESCRIPTOR, RevertToSelf, SECURITY_ATTRIBUTES, TOKEN_INFORMATION_CLASS,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenIntegrityLevel, TokenSessionId, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, PIPE_ACCESS_INBOUND, ReadFile, SECURITY_IDENTIFICATION,
    SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId, ImpersonateNamedPipeClient, PIPE_REJECT_REMOTE_CLIENTS,
    PIPE_UNLIMITED_INSTANCES, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, INFINITE, OpenProcess, OpenProcessToken, OpenThreadToken, PROCESS_DUP_HANDLE, PROCESS_QUERY_LIMITED_INFORMATION,
    WaitForMultipleObjects,
};

/// How much the system keeps of what was written and not read yet.
const ROOM: u32 = 64 << 10;

/// How long one waits for a place where another was let in at the same moment.
const PLACE: u32 = 5000;

/// What a program runs with that a person starts, unless they shut it in.
const ORDINARY: u32 = 0x2000;

/// From here on a program runs with the rights of an administrator.
const ELEVATED: u32 = 0x3000;

/// Whose a process is, and with which rights it runs.
#[derive(Debug, Clone, PartialEq)]
pub struct Who {
    /// The person, as the system writes it.
    pub user: String,
    /// One for each desktop, and another for what has none.
    pub session: u32,
    /// The more, the more it may do.
    pub level: u32,
}

impl Who {
    pub fn is_elevated(&self) -> bool {
        self.level >= ELEVATED
    }

    /// Whether it is the person of `other`, and may do at least as much.
    fn is_at_least(&self, other: &Self) -> bool {
        self.user == other.user && self.level >= other.level
    }

    /// Whether it is the person of `other`, and no program that was shut in more than `other` is.
    fn is_ordinary(&self, other: &Self) -> bool {
        self.user == other.user && self.level >= other.level.min(ORDINARY)
    }

    /// Those of this process.
    pub fn own() -> Result<Self> {
        // SAFETY: it is no handle that would have to be closed.
        Self::of(unsafe { GetCurrentProcess() })
    }

    fn of(process: HANDLE) -> Result<Self> {
        let mut token = null_mut();
        // SAFETY: the process is open, and the token is written to where it says.
        let done = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) };
        if done == 0 {
            return Err(last());
        }
        Self::told(&owned(token)?)
    }

    fn told(token: &OwnedHandle) -> Result<Self> {
        let user = asked(token, TokenUser)?;
        let label = asked(token, TokenIntegrityLevel)?;
        let session = asked(token, TokenSessionId)?;
        let mut text = null_mut();
        // SAFETY: the system wrote such a value there, which points into the same buffer.
        let done = unsafe { ConvertSidToStringSidW((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) };
        if done == 0 {
            return Err(last());
        }
        // SAFETY: it ends with a zero, and is let go of once, after it was copied.
        let user = unsafe {
            let length = (0..).take_while(|at| *text.add(*at) != 0).count();
            let user = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            LocalFree(text.cast());
            user
        };
        // SAFETY: as above. The last number of a label is its level.
        let level = unsafe {
            let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
            let count = *GetSidSubAuthorityCount(sid);
            *GetSidSubAuthority(sid, u32::from(count.saturating_sub(1)))
        };
        // SAFETY: it is one number.
        let session = unsafe { *session.as_ptr().cast::<u32>() };
        Ok(Self { user, session, level })
    }
}

/// One thing that is known of a token, in a buffer that suits every one of them.
fn asked(token: &OwnedHandle, what: TOKEN_INFORMATION_CLASS) -> Result<Vec<u64>> {
    let mut length = 0;
    // SAFETY: with no room it only says how much it needs.
    unsafe { GetTokenInformation(token.as_raw_handle(), what, null_mut(), 0, &mut length) };
    let mut buffer = vec![0_u64; (length as usize).div_ceil(8).max(1)];
    // SAFETY: there is room for as many bytes as it is told.
    let done = unsafe { GetTokenInformation(token.as_raw_handle(), what, buffer.as_mut_ptr().cast(), (buffer.len() * 8) as u32, &mut length) };
    if done == 0 { Err(last()) } else { Ok(buffer) }
}

/// Lets in this person alone, and none of their programs that may do less than this one.
struct Rights(PSECURITY_DESCRIPTOR);

// SAFETY: it is memory that nobody changes.
unsafe impl Send for Rights {}

impl Rights {
    fn new() -> Result<Self> {
        let Who { user, level, .. } = Who::own()?;
        Self::of(&user, level)
    }

    fn of(user: &str, level: u32) -> Result<Self> {
        // Without the last part a pipe of an administrator would be open to every program of theirs.
        let text = wide(format!("O:{user}D:P(A;;GA;;;{user})S:(ML;;NWNR;;;S-1-16-{level})"));
        let mut made = null_mut();
        // SAFETY: the text ends with a zero.
        let done = unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), SDDL_REVISION_1, &mut made, null_mut()) };
        if done == 0 { Err(last()) } else { Ok(Self(made)) }
    }

    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: self.0, bInheritHandle: 0 }
    }
}

impl Drop for Rights {
    fn drop(&mut self) {
        // SAFETY: made by the system for us, and let go of once.
        unsafe { LocalFree(self.0) };
    }
}

fn instance(name: &[u16], rights: &Rights, access: u32, most: u32) -> Result<OwnedHandle> {
    let attributes = rights.attributes();
    // SAFETY: the name ends with a zero, and both outlive the call.
    owned(unsafe { CreateNamedPipeW(name.as_ptr(), access | FILE_FLAG_OVERLAPPED, PIPE_REJECT_REMOTE_CLIENTS, most, ROOM, ROOM, 0, &attributes) })
}

/// Begins something that takes time, and waits for its end or for `over`, or so many milliseconds.
/// How many bytes it moved, or nothing if it was given up before it moved any.
pub(super) fn moved(file: &OwnedHandle, done: &Event, over: &Event, most: u32, begin: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32) -> Result<Option<usize>> {
    let file = file.as_raw_handle();
    // SAFETY: numbers and a pointer, for which zeros are valid.
    let mut state: OVERLAPPED = unsafe { std::mem::zeroed() };
    state.hEvent = done.raw();
    done.reset();
    if begin(file, &mut state) == 0 {
        let why = last();
        match why.raw_os_error().map(|e| e as u32) {
            Some(ERROR_IO_PENDING) => {}
            Some(ERROR_PIPE_CONNECTED) => return Ok(Some(0)),
            _ => return Err(why),
        }
    }
    let both = [done.raw(), over.raw()];
    // SAFETY: both are open.
    if unsafe { WaitForMultipleObjects(2, both.as_ptr(), 0, most) } != WAIT_OBJECT_0 {
        // SAFETY: it was begun above. If it has ended by now, that changes nothing.
        unsafe { CancelIoEx(file, &state) };
    }
    let mut bytes = 0;
    // SAFETY: the system uses `state` and what was given with it until this returns.
    if unsafe { GetOverlappedResult(file, &state, &mut bytes, 1) } != 0 {
        return Ok(Some(bytes as usize));
    }
    let why = last();
    if why.raw_os_error() == Some(ERROR_OPERATION_ABORTED as i32) { Ok(None) } else { Err(why) }
}

/// Whether the other end is gone, which is how a pipe ends.
fn is_end(why: &Error) -> bool {
    matches!(why.raw_os_error().map(|e| e as u32), Some(ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED | ERROR_NO_DATA))
}

pub(super) fn read(file: &OwnedHandle, done: &Event, over: &Event, into: &mut [u8]) -> Result<Option<usize>> {
    let (at, length) = (into.as_mut_ptr(), u32::try_from(into.len()).unwrap_or(u32::MAX));
    // SAFETY: there is room for so many, and `moved` returns only once the system is done with it.
    match moved(file, done, over, INFINITE, |file, state| unsafe { ReadFile(file, at, length, null_mut(), state) }) {
        Err(why) if is_end(&why) => Ok(Some(0)),
        other => other,
    }
}

/// One end of a line. Reading and writing go on at the same time.
pub struct Line {
    shared: Arc<Shared>,
    reading: Event,
    writing: Event,
}

struct Shared {
    /// Until it is shut.
    pipe: RwLock<Option<OwnedHandle>>,
    over: Event,
    /// So many milliseconds a write waits for the other side to take something.
    most: AtomicU32,
    /// The process that listened, for the one that came.
    server: Option<OwnedHandle>,
}

impl Line {
    fn new(pipe: OwnedHandle, server: Option<OwnedHandle>) -> Result<Self> {
        let shared = Shared { pipe: RwLock::new(Some(pipe)), over: Event::new()?, most: AtomicU32::new(INFINITE), server };
        Ok(Self { shared: Arc::new(shared), reading: Event::new()?, writing: Event::new()? })
    }

    /// Goes to whoever listens at `name`, if that is this person and may do at least as much as
    /// this program. A program with fewer rights could have taken the name first, and would read
    /// what is typed to one with more.
    pub fn connect(name: &str) -> Result<Self> {
        Self::to(name, |server, own| server.is_at_least(own))
    }

    /// The same, but whoever listens may have only those of an ordinary program. What comes from
    /// there is to be trusted as little as they are.
    pub fn connect_to_any_level(name: &str) -> Result<Self> {
        Self::to(name, Who::is_ordinary)
    }

    fn to(name: &str, suits: impl FnOnce(&Who, &Who) -> bool) -> Result<Self> {
        let wide = wide(name);
        // Whoever listens learns who we are, and can do nothing in our name.
        const FLAGS: u32 = FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION;
        let pipe = loop {
            // SAFETY: the name ends with a zero.
            match owned(unsafe { CreateFileW(wide.as_ptr(), GENERIC_READ | GENERIC_WRITE, 0, null(), OPEN_EXISTING, FLAGS, null_mut()) }) {
                Ok(pipe) => break pipe,
                // SAFETY: as above.
                Err(why) if why.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => match unsafe { WaitNamedPipeW(wide.as_ptr(), PLACE) } {
                    0 => return Err(last()),
                    _ => continue,
                },
                Err(why) => return Err(why),
            }
        };
        let mut number = 0;
        // SAFETY: the pipe is open.
        if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut number) } == 0 {
            return Err(last());
        }
        // SAFETY: no pointers are passed.
        let server = owned(unsafe { OpenProcess(PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION, 0, number) })?;
        if !suits(&Who::of(server.as_raw_handle())?, &Who::own()?) {
            return Err(Error::new(ErrorKind::PermissionDenied, "somebody else listens there, or a program with fewer rights"));
        }
        Self::new(pipe, Some(server))
    }

    pub fn try_clone(&self) -> Result<Self> {
        Ok(Self { shared: self.shared.clone(), reading: Event::new()?, writing: Event::new()? })
    }

    /// Has a write fail once the other side has taken nothing for so long, as with the sockets of
    /// other systems. Without one it waits.
    pub fn set_write_timeout(&self, most: Option<Duration>) -> Result<()> {
        let most = most.map_or(INFINITE, |m| u32::try_from(m.as_millis()).unwrap_or(INFINITE));
        self.shared.most.store(most, Ordering::Relaxed);
        Ok(())
    }

    /// Ends it for both sides, and for whoever reads or writes here.
    pub fn shutdown(&self, _: Shutdown) -> Result<()> {
        self.shared.over.set();
        drop(self.shared.pipe.write().unwrap_or_else(PoisonError::into_inner).take());
        Ok(())
    }

    /// Who came, for the one that listened. It is known once something of theirs was read.
    pub fn caller(&self) -> Result<Who> {
        let pipe = self.shared.pipe.read().unwrap_or_else(PoisonError::into_inner);
        let pipe = pipe.as_ref().ok_or(ErrorKind::NotConnected)?;
        // SAFETY: the pipe is open. This thread acts for them only until the next step.
        if unsafe { ImpersonateNamedPipeClient(pipe.as_raw_handle()) } == 0 {
            return Err(last());
        }
        let mut token = null_mut();
        // SAFETY: the token is written to where it says.
        let done = unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) };
        let why = last();
        // SAFETY: nothing is passed. A thread that cannot be itself again must not go on.
        if unsafe { RevertToSelf() } == 0 {
            std::process::abort();
        }
        if done == 0 { Err(why) } else { Who::told(&owned(token)?) }
    }

    /// Whether whoever came is this person, and may do at least as much as this program.
    pub fn is_ours(&self) -> bool {
        self.caller().and_then(|they| Ok((they, Who::own()?))).is_ok_and(|(they, own)| they.is_at_least(&own))
    }

    /// A copy of what the one who listened has open under that number.
    pub fn fetch(&self, number: u64) -> Result<OwnedHandle> {
        let server = self.shared.server.as_ref().ok_or(ErrorKind::Unsupported)?;
        let mut copy = null_mut();
        // SAFETY: the process is open. A number that means nothing there is an error.
        let done = unsafe { DuplicateHandle(server.as_raw_handle(), number as usize as HANDLE, GetCurrentProcess(), &mut copy, 0, 0, DUPLICATE_SAME_ACCESS) };
        if done == 0 { Err(last()) } else { owned(copy) }
    }
}

impl Read for &Line {
    fn read(&mut self, into: &mut [u8]) -> Result<usize> {
        let pipe = self.shared.pipe.read().unwrap_or_else(PoisonError::into_inner);
        let Some(pipe) = pipe.as_ref().filter(|_| !self.shared.over.is_set()) else { return Ok(0) };
        Ok(read(pipe, &self.reading, &self.shared.over, into)?.unwrap_or(0))
    }
}

impl Write for &Line {
    fn write(&mut self, bytes: &[u8]) -> Result<usize> {
        let pipe = self.shared.pipe.read().unwrap_or_else(PoisonError::into_inner);
        let pipe = pipe.as_ref().filter(|_| !self.shared.over.is_set()).ok_or(ErrorKind::BrokenPipe)?;
        let most = self.shared.most.load(Ordering::Relaxed);
        // The system says nothing of a part that was taken, so with a limit it is given no more at
        // once than it keeps. That way only one who takes nothing at all is given up.
        let length = u32::try_from(bytes.len()).unwrap_or(u32::MAX).min(if most == INFINITE { u32::MAX } else { ROOM });
        // SAFETY: there are so many, and `moved` returns only once the system is done with them.
        let written = moved(pipe, &self.writing, &self.shared.over, most, |file, state| unsafe { WriteFile(file, bytes.as_ptr(), length, null_mut(), state) })?;
        written.ok_or_else(|| if self.shared.over.is_set() { ErrorKind::BrokenPipe } else { ErrorKind::TimedOut }.into())
    }

    fn flush(&mut self) -> Result<()> {
        Ok(())
    }
}

/// Where others come to. There is always one more place than there are lines, so that nobody
/// else can take the name.
pub struct Listener {
    name: Vec<u16>,
    rights: Rights,
    free: Mutex<OwnedHandle>,
    came: Event,
}

impl Listener {
    /// Fails if anybody listens there already.
    pub fn bind(name: &str) -> Result<Self> {
        Self::with(name, Rights::new()?)
    }

    fn with(name: &str, rights: Rights) -> Result<Self> {
        let name = wide(name);
        let free = instance(&name, &rights, PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_UNLIMITED_INSTANCES)?;
        Ok(Self { name, rights, free: Mutex::new(free), came: Event::new()? })
    }

    /// Waits for the next who comes. None if `woken` was set, or if they are gone again.
    pub fn next(&self, woken: &Event) -> Result<Option<Line>> {
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: the pipe is open, and `moved` returns only once the system is done with the state.
        match moved(&free, &self.came, woken, INFINITE, |pipe, state| unsafe { ConnectNamedPipe(pipe, state) }) {
            Ok(Some(_)) => {
                if let Ok(next) = instance(&self.name, &self.rights, PIPE_ACCESS_DUPLEX, PIPE_UNLIMITED_INSTANCES) {
                    return Line::new(std::mem::replace(&mut free, next), None).map(Some);
                }
            }
            Ok(None) => {
                woken.reset();
                return Ok(None);
            }
            Err(why) if is_end(&why) => {}
            Err(why) => return Err(why),
        }
        // The place is used once more.
        // SAFETY: the pipe is open.
        unsafe { DisconnectNamedPipe(free.as_raw_handle()) };
        Ok(None)
    }
}

/// Whether anybody listens there.
pub fn is_there(name: &str) -> bool {
    let name = wide(name);
    // SAFETY: the name ends with a zero. One that is busy is there as well.
    unsafe { WaitNamedPipeW(name.as_ptr(), 1) != 0 || last().raw_os_error() != Some(windows_sys::Win32::Foundation::ERROR_FILE_NOT_FOUND as i32) }
}

/// A pipe of this process alone. Its first end can be read by several processes, one after the
/// other, and a read that waits in one does not hold up the rest.
pub(super) fn pair() -> Result<[OwnedHandle; 2]> {
    use std::sync::atomic::AtomicU64;
    static LAST: AtomicU64 = AtomicU64::new(0);
    let name = wide(format!(r"\\.\pipe\ori-output-{}-{}", std::process::id(), LAST.fetch_add(1, Ordering::Relaxed)));
    let ours = instance(&name, &Rights::new()?, PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, 1)?;
    // SAFETY: the name ends with a zero.
    let theirs = owned(unsafe { CreateFileW(name.as_ptr(), GENERIC_WRITE, 0, null(), OPEN_EXISTING, SECURITY_SQOS_PRESENT, null_mut()) })?;
    Ok([ours, theirs])
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Security::{
        DuplicateTokenEx, SID_AND_ATTRIBUTES, SID_IDENTIFIER_AUTHORITY, SecurityImpersonation, SetTokenInformation, TOKEN_ALL_ACCESS,
        TOKEN_DUPLICATE, TokenImpersonation,
    };
    use windows_sys::Win32::System::Threading::SetThreadToken;

    /// What the system calls low, below every program a person starts.
    const LOW: u32 = 0x1000;

    /// Does something with the rights of a program that may do less than this one.
    fn with_less<T: Send>(act: impl FnOnce() -> T + Send) -> T {
        std::thread::scope(|scope| {
            let acting = scope.spawn(|| {
                let (mut own, mut less) = (null_mut(), null_mut());
                // SAFETY: tokens are written to where it says, and the label is laid out as the
                // system wants it: one number after the authority of labels.
                unsafe {
                    assert_ne!(OpenProcessToken(GetCurrentProcess(), TOKEN_DUPLICATE | TOKEN_QUERY, &mut own), 0);
                    let own = owned(own).unwrap();
                    assert_ne!(DuplicateTokenEx(own.as_raw_handle(), TOKEN_ALL_ACCESS, null(), SecurityImpersonation, TokenImpersonation, &mut less), 0);
                    let less = owned(less).unwrap();
                    let mut sid = windows_sys::Win32::Security::SID {
                        Revision: 1,
                        SubAuthorityCount: 1,
                        IdentifierAuthority: SID_IDENTIFIER_AUTHORITY { Value: [0, 0, 0, 0, 0, 16] },
                        SubAuthority: [LOW],
                    };
                    const LABEL: u32 = 0x20;
                    let label = TOKEN_MANDATORY_LABEL { Label: SID_AND_ATTRIBUTES { Sid: (&raw mut sid).cast(), Attributes: LABEL } };
                    let length = (size_of_val(&label) + size_of_val(&sid)) as u32;
                    assert_ne!(SetTokenInformation(less.as_raw_handle(), TokenIntegrityLevel, (&raw const label).cast(), length), 0, "{}", last());
                    assert_ne!(SetThreadToken(null(), less.as_raw_handle()), 0);
                }
                // The thread ends with it.
                act()
            });
            acting.join().unwrap()
        })
    }

    fn name(of: &str) -> String {
        format!(r"\\.\pipe\ori-test-{of}-{}", std::process::id())
    }

    /// Lets one come who says a word, and tells whether it is let in.
    fn is_let_in(listener: &Listener, come: impl FnOnce() -> Result<std::fs::File> + Send) -> bool {
        std::thread::scope(|scope| {
            let coming = scope.spawn(come);
            let line = listener.next(&Event::new().unwrap()).unwrap().unwrap();
            (&line).read_exact(&mut [0]).unwrap();
            let ours = line.is_ours();
            drop(coming.join().unwrap().unwrap());
            ours
        })
    }

    #[test]
    fn a_program_with_fewer_rights_cannot_open_the_pipe() {
        let name = name("less");
        let _listener = Listener::bind(&name).unwrap();
        let refused = with_less(|| Line::connect(&name).err().unwrap());
        assert_eq!(refused.raw_os_error(), Some(5), "{refused}");
        // It was not that nobody could.
        Line::connect(&name).unwrap();
    }

    #[test]
    fn one_that_got_in_with_fewer_rights_is_still_known_by_them() {
        let (name, own) = (name("known"), Who::own().unwrap());
        let listener = Listener::with(&name, Rights::of(&own.user, LOW).unwrap()).unwrap();
        // A line of ours would not go on, as one with fewer rights finds out nothing about who
        // listens. The word is said with the same rights, as the system may go by either.
        let come = || {
            let mut line = std::fs::File::options().read(true).write(true).open(&name)?;
            line.write_all(b"x").map(|()| line)
        };
        assert!(is_let_in(&listener, come));
        assert!(!is_let_in(&listener, || with_less(come)));
    }

    #[test]
    fn who_listens_with_fewer_rights_is_not_taken_for_ours() {
        let own = Who { user: "S-1-5-21-1".into(), session: 1, level: ELEVATED };
        assert!(own.is_at_least(&own));
        assert!(!Who { level: 0x2000, ..own.clone() }.is_at_least(&own));
        assert!(!Who { user: "S-1-5-21-2".into(), ..own.clone() }.is_at_least(&own));
        assert!(Who { level: 0x2000, ..own.clone() }.is_ordinary(&own));
        assert!(!Who { level: LOW, ..own.clone() }.is_ordinary(&own));
        assert!(!Who { user: "S-1-5-21-2".into(), ..own.clone() }.is_ordinary(&own));
    }

    #[test]
    fn one_who_reads_nothing_is_given_up_and_the_line_stays() {
        let name = name("full");
        let listener = Listener::bind(&name).unwrap();
        let mut here = &Line::connect(&name).unwrap();
        let there = listener.next(&Event::new().unwrap()).unwrap().unwrap();
        here.set_write_timeout(Some(Duration::from_millis(1))).unwrap();
        let much = vec![7; 4 * ROOM as usize];
        assert_eq!(here.write_all(&much).unwrap_err().kind(), ErrorKind::TimedOut);
        // What was taken is there, and the other side can still speak.
        (&there).read_exact(&mut [0; ROOM as usize]).unwrap();
        (&there).write_all(b"x").unwrap();
        here.read_exact(&mut [0]).unwrap();
    }

    #[test]
    fn a_name_that_is_taken_is_not_shared() {
        let name = name("taken");
        let _first = Listener::bind(&name).unwrap();
        assert!(Listener::bind(&name).is_err());
    }
}
