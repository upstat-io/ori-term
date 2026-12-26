//! Windows.

mod board;
mod folder;
mod font;
mod frame;
mod identity;
mod keys;
mod libraries;
mod notices;
mod play;
mod shells;

pub use board::Board;
pub use folder::{Folder, permissions, read_same, settle_file};
pub use super::bare::{OWN_FRAME, direct, reveal};
pub use frame::Native;
pub use keys::Claim;
pub use notices::Service;
pub use play::{play, ring};
pub use shells::{containers, shells};
pub use font::{GUESSES_FONTS, font_rules, fonts};
pub use super::without::{Adapter, Carrier, Gift, READERS_ASK, SHOWN_AT_ONCE, SurfaceId, ask_for_token, mixes, raise};

use super::{Area, without};
use crate::app::Signal;
use crate::buttons::Controls;
use crate::workspace::Shown;
use anyhow::Result;
use std::fs::OpenOptions;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow};
use windows_sys::Win32::Graphics::Gdi::{BLACKNESS, CreateRectRgn, DeleteObject, GetDC, GetMonitorInfoW, MONITORINFO, PatBlt, ReleaseDC};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, GetCurrentProcess, GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW, TerminateProcess};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, GetCursorPos, SPI_GETWORKAREA, SW_MINIMIZE, SW_SHOWMAXIMIZED, SW_SHOWMINIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNORMAL, ShowWindow, SystemParametersInfoW};
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::monitor::MonitorHandle;
use winit::platform::windows::{BackdropType, WindowExtWindows};
use winit::raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use winit::window::{Fullscreen, Window, WindowAttributes, WindowLevel};

/// Each new window is set a little lower than the last, though it may reach below the bars
/// of the desktop there.
pub const LOWERS_WINDOWS: bool = true;
/// Whether text that fingers let go of goes on only if the app sees to it. Windows
/// sees to it.
pub const FINGERS_STOP: bool = false;
pub const STRETCHES: bool = false;
pub const DRAWS_ANYWHERE: bool = true;

/// Before anything else, as it says where libraries may come from.
///
/// Lets what is printed show in the console the program was started from. Output that goes
/// to a file or another program does so without this.
pub fn start() {
    libraries::only_of_the_system();
    identity::tell();
    // SAFETY: it takes no pointers, and fails harmlessly without a console.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

pub fn leave(code: i32) -> ! {
    // SAFETY: the handle always means this process, of which nothing is left to be done.
    unsafe { TerminateProcess(GetCurrentProcess(), code as u32) };
    std::process::exit(code)
}

pub struct Desktop;

impl Desktop {
    pub fn watch(_: &EventLoopProxy<Signal>) -> Self {
        Self
    }

    pub fn is_light(&mut self, event_loop: &ActiveEventLoop) -> Option<bool> {
        without::is_light(event_loop)
    }

    /// The buttons that windows have there.
    pub fn controls(&self) -> Option<Controls> {
        frame::controls()
    }
}

/// How whoever started us wants the windows, as a shortcut says under "Run".
pub fn asked_for() -> Shown {
    let mut told = STARTUPINFOW::default();
    // SAFETY: it fills in the struct.
    unsafe { GetStartupInfoW(&mut told) };
    let how = if told.dwFlags & STARTF_USESHOWWINDOW == 0 { SW_SHOWNORMAL } else { told.wShowWindow.into() };
    Shown { minimized: [SW_SHOWMINIMIZED, SW_MINIMIZE, SW_SHOWMINNOACTIVE].contains(&how), maximized: how == SW_SHOWMAXIMIZED }
}

/// Shows a window for the first time.
pub fn show(window: &Window, minimized: bool) {
    if minimized && let Some(handle) = handle(window) {
        // The window library would show it first, or give it the keyboard.
        // SAFETY: the window lives.
        unsafe { ShowWindow(handle, SW_SHOWMINNOACTIVE) };
    }
    window.set_visible(true);
}

/// A window can begin in full screen.
pub const FILLS_LATER: bool = false;

pub fn attributes(attributes: WindowAttributes, full_screen: bool) -> WindowAttributes {
    attributes.with_fullscreen(full_screen.then_some(Fullscreen::Borderless(None)))
}

/// The part of the first screen that the bars of the system leave free.
pub fn free(_: &MonitorHandle) -> (PhysicalPosition<f64>, PhysicalSize<f64>) {
    let mut area = RECT::default();
    // SAFETY: this question is answered with one rectangle.
    unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, (&raw mut area).cast(), 0) };
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    (PhysicalPosition::new(area.left as f64, area.top as f64), PhysicalSize::new(width as f64, height as f64))
}

/// The part of any screen that the bars of the system leave free.
fn free_of(screen: &MonitorHandle) -> (PhysicalPosition<f64>, PhysicalSize<f64>) {
    use winit::platform::windows::MonitorHandleExtWindows;
    let mut told = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: the struct says how large it is, and is filled in.
    if unsafe { GetMonitorInfoW(screen.hmonitor() as _, &mut told) } == 0 {
        return (screen.position().cast(), screen.size().cast());
    }
    let area = told.rcWork;
    (PhysicalPosition::new(area.left as f64, area.top as f64), PhysicalSize::new((area.right - area.left) as f64, (area.bottom - area.top) as f64))
}

pub fn area(event_loop: &ActiveEventLoop, wanted: &str) -> Option<Area> {
    super::pointed(event_loop, wanted, free_of)
}

/// It ends when this goes.
pub struct Blur(Arc<Window>);

impl Drop for Blur {
    fn drop(&mut self) {
        self.0.set_system_backdrop(BackdropType::None);
    }
}

fn handle(window: &Window) -> Option<HWND> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

/// Lets what is behind the window show where nothing is drawn, or not.
pub fn let_through(window: &Window, on: bool) {
    let Some(handle) = handle(window) else { return };
    // SAFETY: the window is there as long as it is borrowed, and the system copies the
    // region, which is empty, as nothing is to be blurred by this.
    unsafe {
        let region = CreateRectRgn(0, 0, -1, -1);
        let asked = DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION, fEnable: on.into(), hRgnBlur: region, fTransitionOnMaximized: 0 };
        DwmEnableBlurBehindWindow(handle, &raw const asked);
        DeleteObject(region);
    }
}

/// Wipes what the processor drew, which stays under the pictures of the GPU and would
/// show where those are see-through.
pub fn taken_over(window: &Window) {
    let (Some(handle), size) = (handle(window), window.inner_size()) else { return };
    // SAFETY: the window is there as long as it is borrowed, and what was got is given back.
    unsafe {
        let context = GetDC(handle);
        PatBlt(context, 0, 0, size.width as i32, size.height as i32, BLACKNESS);
        ReleaseDC(handle, context);
    }
}

/// Has the system blur what is behind the window, which Windows 11 can.
pub fn blur(window: &Arc<Window>) -> Option<Blur> {
    window.set_system_backdrop(BackdropType::TransientWindow);
    Some(Blur(window.clone()))
}

pub fn dropping(attributes: WindowAttributes, _: Option<String>) -> WindowAttributes {
    use winit::platform::windows::WindowAttributesExtWindows;
    attributes.with_skip_taskbar(true).with_window_level(WindowLevel::AlwaysOnTop)
}

/// What the system has to be told of a window that drops down. It begins at its place.
pub struct Hung;

pub fn hung(_: &Window, _: (f64, f64)) -> Option<Hung> {
    None
}

/// Lets another app of ours bring its window forward, which only the one that the person
/// is at may do.
pub fn let_forward() {
    // SAFETY: takes a number.
    unsafe { AllowSetForegroundWindow(ASFW_ANY) };
}

/// Whether nobody can see the window, though the system goes on taking pictures of it.
pub fn is_minimized(window: &Window) -> bool {
    window.is_minimized() == Some(true)
}

/// The window library gives the handle only on the thread of the window.
pub fn drawable(window: &Window) -> Result<WindowHandle<'_>, HandleError> {
    // SAFETY: drawing on a window is allowed from any thread, and the window is kept for as
    // long as the surface.
    unsafe { window.window_handle_any_thread() }
}

pub struct Pointer;

impl Pointer {
    pub fn new() -> Self {
        Self
    }

    pub fn place(&self) -> Option<PhysicalPosition<i32>> {
        let mut at = POINT::default();
        // SAFETY: writes one point.
        (unsafe { GetCursorPos(&mut at) } != 0).then(|| PhysicalPosition::new(at.x, at.y))
    }
}

pub fn hand_over(what: &str, _: crate::opening::Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (what, verb) = (wide(what), wide(if Path::new(what).is_absolute() { "explore" } else { "open" }));
    // It can take seconds until a browser answers.
    std::thread::Builder::new().name("opened".into()).spawn(move || {
        // SAFETY: both texts end with a zero and outlive the call.
        let code = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), what.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) } as usize;
        if code <= 32 {
            failed(format!("Could not open the link: Windows refused it (error code {code})"));
        }
    })?;
    Ok(())
}

/// What the person's own folders hold is for them alone already.
pub fn keep_private(_: &mut OpenOptions) {}

/// Has a program open no window of its own. A console window would come up for each.
pub fn silence(command: &mut Command) {
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Whether a path is on a drive of this machine. Windows signs in to the server of
/// a network path as soon as anyone looks at it, so one that was only printed
/// would give the person's password hash away (mintty's CVE-2024-45301). `\\?\C:\` is how
/// Windows itself writes a path once all links are followed.
pub fn is_local(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)))
}

/// What tells this computer from others, as programs know it.
pub fn machine() -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (key, name) = (wide(r"SOFTWARE\Microsoft\Cryptography"), wide("MachineGuid"));
    let mut id = [0u16; 64];
    let mut size = size_of_val(&id) as u32;
    // SAFETY: the names end with a zero, and it writes no more than `size` bytes.
    let failed = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY, std::ptr::null_mut(), id.as_mut_ptr().cast(), &mut size) } != 0;
    let length = id.iter().position(|c| *c == 0)?;
    (!failed).then(|| String::from_utf16_lossy(&id[..length]))
}

/// Where the person keeps files that came from elsewhere. It can be on any drive.
pub fn downloads() -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Downloads, SHGetKnownFolderPath};
    let mut path = std::ptr::null_mut();
    // SAFETY: the text it returns ends with a zero, and is freed once and after it was copied.
    let found = unsafe {
        let failed = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, std::ptr::null_mut(), &mut path) != 0;
        let found = (!failed && !path.is_null()).then(|| {
            let length = (0..).take_while(|n| *path.add(*n) != 0).count();
            std::ffi::OsString::from_wide(std::slice::from_raw_parts(path, length))
        });
        CoTaskMemFree(path.cast());
        found
    };
    found.map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_that_leads_to_another_machine_is_never_local() {
        for own in [r"C:\Users\me", "c:/Users/me", r"\\?\C:\Users\me", r"\\?\d:\"] {
            assert!(is_local(Path::new(own)), "{own}");
        }
        for other in [
            r"\\server\share\a", "//server/share/a", r"\/server\share", r"\\?\UNC\server\share\a", r"\\?\unc\server\share\a", "//?/UNC/server/share/a",
            r"\\.\UNC\server\share\a", r"\??\UNC\server\share\a", r"\\?\GLOBALROOT\Device\Mup\server\share", r"\\?\Global\UNC\server\share",
            r"\\.\pipe\x", r"\\.\C:\a", r"\\server@SSL@443\DavWWWRoot\a", r"\Users\me", "Users", "",
        ] {
            assert!(!is_local(Path::new(other)), "{other}");
        }
    }
}
