//! Who makes a console: the system, or the newer one of Microsoft that comes with the app. That
//! passes on what a program prints as it is, where the one of the system leaves out pictures and
//! all else that it does not know.

use super::{last, wide};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE};
use windows_sys::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::core::{BOOL, HRESULT};

/// Which one comes with the app. Its files lie in a folder of that name, so that those of
/// another version never have to be replaced while they run.
pub const VERSION: &str = "1.25.261221001";
const LIBRARY: &str = "conpty.dll";
const PROGRAM: &str = "OpenConsole.exe";

type Create = unsafe extern "system" fn(COORD, HANDLE, HANDLE, u32, *mut HPCON) -> HRESULT;
type Resize = unsafe extern "system" fn(HPCON, COORD) -> HRESULT;
type Close = unsafe extern "system" fn(HPCON);
type Clear = unsafe extern "system" fn(HPCON, BOOL) -> HRESULT;
type Process = unsafe extern "system" fn(HPCON, u32, *mut HANDLE) -> HRESULT;

/// What a console is made, changed and closed with. One made by the one is nothing to the other.
#[derive(Clone, Copy)]
pub struct Host {
    pub create: Create,
    pub resize: Resize,
    pub close: Close,
    /// Drops its copy of the screen but for the row with the cursor, which goes to the top. The
    /// system has nothing to ask for that.
    pub clear: Option<Clear>,
    /// Gives a handle to the process of one. The system has nothing to ask for that.
    pub process: Option<Process>,
    /// It is that of the system, and not the newer one.
    pub systems: bool,
}

/// The one of the system, which is always there.
pub const SYSTEM: Host = Host { create: CreatePseudoConsole, resize: ResizePseudoConsole, close: ClosePseudoConsole, clear: None, process: None, systems: true };

#[derive(Default)]
struct Newer {
    loaded: Option<Host>,
    /// One of them ended by itself.
    fails: bool,
}

static NEWER: Mutex<Newer> = Mutex::new(Newer { loaded: None, fails: false });

impl Newer {
    fn get(&mut self, load: impl FnOnce() -> Option<Host>) -> Option<Host> {
        if self.fails {
            return None;
        }
        self.loaded = self.loaded.or_else(load);
        self.loaded
    }
}

/// The newer one, if its files are where they belong and none of it failed. Nothing is loaded
/// before the first is asked for, and one that was loaded stays.
pub fn newer() -> Option<Host> {
    NEWER.lock().unwrap_or_else(PoisonError::into_inner).get(|| load(&folder()?).ok())
}

/// Has no more of the newer one made by this process. All that ran in one that ends by itself is
/// lost, as where a processor lacks what it needs or something here does not let it run, and
/// the next would go the same way.
pub fn newer_failed() {
    NEWER.lock().unwrap_or_else(PoisonError::into_inner).fails = true;
}

/// Beside this program and nowhere else: whatever lies in the folder where it was started or in
/// PATH may be anybody's.
fn folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join("console").join(VERSION))
}

fn load(folder: &Path) -> std::io::Result<Host> {
    // Without its program the library would quietly take the one of the system.
    for name in [LIBRARY, PROGRAM] {
        if !std::fs::metadata(folder.join(name))?.is_file() {
            return Err(std::io::ErrorKind::NotFound.into());
        }
    }
    let path = wide(folder.join(LIBRARY));
    // SAFETY: the text ends with a zero. The path is a whole one, and what the library needs
    // itself comes from the system alone.
    let library = unsafe { LoadLibraryExW(path.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) };
    if library.is_null() {
        return Err(last());
    }
    // SAFETY: the names end with a zero, and the functions have the forms that inc/conpty.h of
    // the package says. The library is never let go of once they were found.
    unsafe {
        let find = |name: &std::ffi::CStr| GetProcAddress(library, name.as_ptr().cast());
        let (Some(create), Some(resize), Some(close), Some(process)) =
            (find(c"ConptyCreatePseudoConsole"), find(c"ConptyResizePseudoConsole"), find(c"ConptyClosePseudoConsole"), find(c"ConptyDuplicateHostProcessHandle"))
        else {
            let why = last();
            FreeLibrary(library);
            return Err(why);
        };
        let clear = find(c"ConptyClearPseudoConsole");
        Ok(Host {
            create: std::mem::transmute::<unsafe extern "system" fn() -> isize, Create>(create),
            resize: std::mem::transmute::<unsafe extern "system" fn() -> isize, Resize>(resize),
            close: std::mem::transmute::<unsafe extern "system" fn() -> isize, Close>(close),
            clear: clear.map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Clear>(f)),
            process: Some(std::mem::transmute::<unsafe extern "system" fn() -> isize, Process>(process)),
            systems: false,
        })
    }
}

/// Which consoles can be tried: that of the system, and the newer one if it lies beside this
/// program. Its files are not among the sources, so whoever only has those has none. With
/// `ORI_TEST_NEWER_CONSOLE` set it has to be there.
#[cfg(test)]
pub fn to_try() -> Vec<bool> {
    use std::io::Write;
    let there = folder().is_some_and(|f| f.is_dir());
    if there || std::env::var_os("ORI_TEST_NEWER_CONSOLE").is_some() {
        assert!(newer().is_some(), "the newer console does not lie beside this program, or does not load");
    } else {
        // Straight to it, or it is only shown where a test fails.
        let _ = writeln!(std::io::stderr(), "no newer console beside this program; only that of the system is tried");
    }
    if there { vec![true, false] } else { vec![true] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_looked_for_beside_this_program_alone() {
        let folder = folder().unwrap();
        assert!(folder.is_absolute() && folder.starts_with(std::env::current_exe().unwrap().parent().unwrap()));
    }

    #[test]
    fn after_a_newer_one_failed_there_is_none() {
        let mut newer = Newer::default();
        assert!(newer.get(|| None).is_none() && newer.get(|| Some(SYSTEM)).is_some(), "files may come later");
        assert!(newer.get(|| unreachable!("it is loaded once")).is_some());
        newer.fails = true;
        assert!(newer.get(|| Some(SYSTEM)).is_none());
    }

    #[test]
    fn a_newer_one_that_is_not_whole_is_not_taken() {
        let own = std::env::current_exe().unwrap().with_file_name(format!("console-{}", std::process::id()));
        assert!(load(&own).is_err(), "no folder");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join(LIBRARY), "not a library").unwrap();
        assert_eq!(load(&own).err().unwrap().kind(), std::io::ErrorKind::NotFound, "its program is missing");
        std::fs::write(own.join(PROGRAM), "not a program").unwrap();
        assert!(load(&own).is_err(), "it is no library");
        std::fs::remove_dir_all(&own).unwrap();
    }
}
