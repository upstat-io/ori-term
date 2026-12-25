//! What the machine is called, and the language of the person at it.

/// What this machine is called.
pub fn host() -> Option<String> {
    name().map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

#[cfg(target_os = "linux")]
fn name() -> Option<String> {
    std::fs::read_to_string("/proc/sys/kernel/hostname").ok()
}

#[cfg(windows)]
fn name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

#[cfg(target_os = "macos")]
fn name() -> Option<String> {
    let mut buffer = [0u8; 256];
    // SAFETY: it writes no more than it is told there is room for.
    let known = unsafe { libc::gethostname(buffer.as_mut_ptr().cast(), buffer.len()) } == 0;
    std::ffi::CStr::from_bytes_until_nul(&buffer).ok().filter(|_| known).and_then(|n| n.to_str().ok()).map(String::from)
}

/// A variable that tells programs the language, where nothing has told us of it.
#[cfg(not(target_os = "macos"))]
pub fn language() -> Option<(&'static str, String)> {
    None
}

/// What is started from the Dock is told no language, and a shell without one takes
/// accents for bytes. This is the person's, if programs know it, or at least UTF-8.
#[cfg(target_os = "macos")]
pub fn language() -> Option<(&'static str, String)> {
    use std::ffi::{CStr, c_char, c_void};
    if ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty())) {
        return None;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFLocaleCopyCurrent() -> *const c_void;
        fn CFLocaleGetIdentifier(locale: *const c_void) -> *const c_void;
        fn CFStringGetCString(string: *const c_void, buffer: *mut c_char, size: isize, encoding: u32) -> u8;
        fn CFRelease(object: *const c_void);
    }
    const UTF8: u32 = 0x0800_0100;
    let mut buffer = [0u8; 64];
    // SAFETY: the locale is released once, after the last use of its name, which is
    // written within the buffer and ended with a zero.
    let known = unsafe {
        let locale = CFLocaleCopyCurrent();
        let written = !locale.is_null() && CFStringGetCString(CFLocaleGetIdentifier(locale), buffer.as_mut_ptr().cast(), buffer.len() as isize, UTF8) != 0;
        if !locale.is_null() {
            CFRelease(locale);
        }
        written
    };
    let name = CStr::from_bytes_until_nul(&buffer).ok().filter(|_| known).and_then(|n| n.to_str().ok()).unwrap_or_default();
    // Settings that differ from the region's follow an @.
    let name = format!("{}.UTF-8", name.split('@').next().unwrap_or_default());
    Some(if std::path::Path::new("/usr/share/locale").join(&name).is_dir() { ("LANG", name) } else { ("LC_CTYPE", "UTF-8".into()) })
}
