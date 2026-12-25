//! Where a process is, asked of the system, for shells that do not say it
//! themselves.

use std::path::PathBuf;

#[cfg(target_os = "linux")]
pub fn of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(target_os = "macos")]
pub fn of(pid: u32) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    // SAFETY: plain numbers, for which zeros are valid.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = size_of_val(&info) as i32;
    // SAFETY: the system writes at most `size` bytes to it.
    let got = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDVNODEPATHINFO, 0, (&raw mut info).cast(), size) };
    let path: Vec<u8> = info.pvi_cdir.vip_path.as_flattened().iter().map(|&c| c as u8).take_while(|&c| c != 0).collect();
    (got == size && !path.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&path)))
}

/// Windows keeps it in the memory of the process and has no call for it. This
/// reads the place where it has been since Windows Vista.
#[cfg(all(windows, target_pointer_width = "64"))]
pub fn of(pid: u32) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Wdk::System::Threading::{NtQueryInformationProcess, ProcessBasicInformation};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_BASIC_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ};

    /// From the process's block to its parameters, and from there to the
    /// directory: a length in bytes, and 8 bytes on, the address of the text.
    const PARAMETERS: usize = 0x20;
    const DIRECTORY: usize = 0x38;

    struct Process(HANDLE);
    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: opened below and closed once.
            unsafe { CloseHandle(self.0) };
        }
    }
    impl Process {
        fn read(&self, at: usize, into: &mut [u8]) -> Option<()> {
            let mut got = 0;
            // SAFETY: writes at most the length of `into`; a bad address fails.
            let ok = unsafe { ReadProcessMemory(self.0, at as *const _, into.as_mut_ptr().cast(), into.len(), &mut got) };
            (ok != 0 && got == into.len()).then_some(())
        }
        fn address(&self, at: usize) -> Option<usize> {
            let mut bytes = [0; 8];
            self.read(at, &mut bytes)?;
            Some(usize::from_ne_bytes(bytes))
        }
    }

    // SAFETY: no pointers are passed.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let process = Process(handle);
    // SAFETY: plain numbers and pointers, for which zeros are valid.
    let mut basic: PROCESS_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
    let size = size_of_val(&basic) as u32;
    // SAFETY: the system writes at most `size` bytes to it.
    let status = unsafe { NtQueryInformationProcess(process.0, ProcessBasicInformation, (&raw mut basic).cast(), size, std::ptr::null_mut()) };
    if status < 0 {
        return None;
    }
    let parameters = process.address(basic.PebBaseAddress as usize + PARAMETERS)?;
    let mut length = [0; 2];
    process.read(parameters + DIRECTORY, &mut length)?;
    let text = process.address(parameters + DIRECTORY + 8)?;
    let mut bytes = vec![0; u16::from_ne_bytes(length) as usize];
    process.read(text, &mut bytes)?;
    let wide: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_ne_bytes([b[0], b[1]])).collect();
    (!wide.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_wide(&wide)))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", all(windows, target_pointer_width = "64"))))]
pub fn of(_: u32) -> Option<PathBuf> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn our_own_directory_is_found() {
        let found = super::of(std::process::id()).unwrap();
        assert_eq!(found.canonicalize().unwrap(), std::env::current_dir().unwrap().canonicalize().unwrap());
    }
}
