//! Libraries come from the system's own folder and no other. Windows would look beside the
//! program and in its current folder first, and whoever can put a file there, as a page can
//! in the folder for downloads, would have it run in here.

use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};

/// For what is loaded while the program runs, by the drivers of the GPU among others.
/// Whatever is asked for by its whole path is still found.
pub fn only_of_the_system() {
    // SAFETY: it takes a number, and changes nothing if it fails.
    unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

/// As the linker lays it out: its size is first.
#[cfg(all(target_env = "gnu", target_pointer_width = "64"))]
#[repr(C, align(8))]
struct Loading([u32; 40]);

/// For what the program is linked to, which is loaded before any code of ours runs. The
/// linker finds this by its name and tells the system where it is.
#[cfg(all(target_env = "gnu", target_pointer_width = "64"))]
#[used]
// SAFETY: nothing else in the program has this name, which only that linker knows.
#[unsafe(no_mangle)]
static _load_config_used: Loading = {
    let mut fields = [0; 40];
    fields[0] = size_of::<Loading>() as u32;
    // The upper half of this one says where to look.
    fields[19] = LOAD_LIBRARY_SEARCH_SYSTEM32 << 16;
    Loading(fields)
};

#[cfg(test)]
mod tests {
    use std::os::windows::ffi::OsStrExt;

    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::LoadLibraryW;

    use super::*;

    fn loads(name: &str) -> bool {
        let name: Vec<u16> = std::ffi::OsStr::new(name).encode_wide().chain([0]).collect();
        // SAFETY: the name ends with a zero, and what was loaded is let go once.
        unsafe {
            let library = LoadLibraryW(name.as_ptr());
            !library.is_null() && FreeLibrary(library) != 0
        }
    }

    #[test]
    fn a_library_beside_the_program_is_not_taken() {
        let name = format!("planted-{}.dll", std::process::id());
        let planted = std::env::current_exe().unwrap().with_file_name(&name);
        std::fs::copy("C:/Windows/System32/version.dll", &planted).unwrap();
        let before = loads(&name);
        only_of_the_system();
        let after = (loads(&name), loads("version.dll"));
        std::fs::remove_file(&planted).unwrap();
        assert!(before, "Windows would not have taken it anyway, so nothing was tried");
        assert_eq!(after, (false, true));
    }
}
