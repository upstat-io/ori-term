//! What Windows knows us by. The taskbar puts a window with the entry of the start menu that
//! has the same name, and a window shows the icon that lies in the program.

use std::cell::OnceCell;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetCurrentProcessExplicitAppUserModelID, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{HICON, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_DEFAULTCOLOR, LoadImageW, SIZE_MINIMIZED, SendMessageW, WM_NCDESTROY, WM_PAINT, WM_SETICON, WM_SIZE};

/// The installer writes it into the entry of the start menu, and notices are shown under it.
pub const NAME: &str = "ElucidSoft.OriTerm";
/// The number of the icon in the program.
const ICON: u16 = 1;
/// Tells this listener from the others of a window.
const LISTENER: usize = 2;

thread_local! {
    /// The small and the large one, which all windows share.
    static ICONS: OnceCell<[HICON; 2]> = const { OnceCell::new() };
}

/// Before the first window, or that would be taken for another program.
pub fn tell() {
    let name = NAME.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: the name ends with a zero and outlives the call.
    unsafe { SetCurrentProcessExplicitAppUserModelID(name.as_ptr()) };
}

/// Gives a window of this thread its icon once its first picture is there. Before that it
/// would hold the picture up, as Windows reads the first icon slowly. One that begins minimized
/// has no picture for long, but a place in the taskbar.
pub fn dress(window: HWND) {
    // SAFETY: the window is alive and of this thread, and nothing is given along.
    unsafe { SetWindowSubclass(window, Some(heard), LISTENER, 0) };
}

fn icons() -> [HICON; 2] {
    let load = |size| {
        // SAFETY: a small number in place of a name is how a resource with a number is asked for.
        unsafe { LoadImageW(GetModuleHandleW(std::ptr::null()), ICON as usize as *const u16, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) }
    };
    // Larger than what the system asks for at usual sizes, so that it is sharp at others.
    ICONS.with(|icons| *icons.get_or_init(|| [load(32), load(64)]))
}

unsafe extern "system" fn heard(window: HWND, message: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
    // SAFETY: passes on a message of this window on its own thread. The window is painted
    // when this comes back from the message for that.
    let answer = unsafe { DefSubclassProc(window, message, w, l) };
    let seen = message == WM_PAINT || message == WM_SIZE && w == SIZE_MINIMIZED as WPARAM;
    if seen || message == WM_NCDESTROY {
        // SAFETY: a listener may take itself off, and nothing was given to it.
        unsafe { RemoveWindowSubclass(window, Some(heard), LISTENER) };
    }
    if seen {
        for (kind, icon) in [ICON_SMALL, ICON_BIG].into_iter().zip(icons()).filter(|(_, icon)| !icon.is_null()) {
            // SAFETY: the icon is never freed.
            unsafe { SendMessageW(window, WM_SETICON, kind as WPARAM, icon as LPARAM) };
        }
    }
    answer
}
