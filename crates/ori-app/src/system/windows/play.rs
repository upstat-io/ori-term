//! Sounds on Windows, which plays waves by itself. Nothing of ours holds a device open.

use crate::sounding::{Sound, wave};
use anyhow::{Result, ensure};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::Win32::Media::Audio::{SND_FILENAME, SND_MEMORY, SND_NODEFAULT};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows_sys::Win32::UI::WindowsAndMessaging::MB_OK;
use windows_sys::core::{BOOL, w};
use winit::window::Window;

type PlaySound = unsafe extern "system" fn(*const u16, *mut core::ffi::c_void, u32) -> BOOL;

/// The default beep of the person's sounds, which may be none.
pub fn ring(_: &Window) -> Option<PathBuf> {
    // SAFETY: it takes a number, and returns before anything is heard.
    unsafe { MessageBeep(MB_OK) };
    None
}

/// Returns when it was heard to its end.
pub fn play(sound: &Sound) -> Result<()> {
    // The library is not loaded before there is something to hear: every start would pay.
    // SAFETY: the names end in 0, and the function has had this shape since Windows 95.
    let play: PlaySound = unsafe {
        let library = LoadLibraryExW(w!("winmm.dll"), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        ensure!(!library.is_null(), "Windows has no winmm.dll");
        let Some(play) = GetProcAddress(library, c"PlaySoundW".as_ptr().cast()) else { anyhow::bail!("winmm.dll has no PlaySound") };
        std::mem::transmute(play)
    };
    // SAFETY: what is pointed to outlives the call, which waits for the end.
    let played = unsafe {
        match sound {
            Sound::File(path) => {
                let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                play(name.as_ptr(), null_mut(), SND_FILENAME | SND_NODEFAULT)
            }
            Sound::Samples(samples) => play(wave(samples).as_ptr().cast(), null_mut(), SND_MEMORY | SND_NODEFAULT),
        }
    };
    ensure!(played != 0, "the system rejected the sound file. Only WAV files work on Windows.");
    Ok(())
}
