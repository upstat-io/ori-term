//! What Linux and macOS do alike.

mod folder;
mod shells;

pub use folder::{Folder, permissions, read_same, settle_file};
pub use shells::{containers, shells};

use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::monitor::MonitorHandle;
use winit::raw_window_handle::{HandleError, HasWindowHandle, WindowHandle};
use winit::window::Window;

pub fn leave(code: i32) -> ! {
    // SAFETY: nothing of ours is left to be done, and nothing after this runs.
    unsafe { libc::_exit(code) }
}

/// The part of a screen that the bars of the desktop leave free. Their size is not told,
/// so some room is left for them.
pub fn free(screen: &MonitorHandle) -> (PhysicalPosition<f64>, PhysicalSize<f64>) {
    let (corner, size) = (screen.position().cast::<f64>(), screen.size().cast::<f64>());
    (PhysicalPosition::new(corner.x, corner.y + 0.05 * size.height), PhysicalSize::new(size.width, 0.85 * size.height))
}

pub fn is_minimized(_: &Window) -> bool {
    false
}

pub fn drawable(window: &Window) -> Result<WindowHandle<'_>, HandleError> {
    window.window_handle()
}

/// Has a file that is made be for this user alone.
pub fn keep_private(file: &mut OpenOptions) {
    file.mode(0o600);
}

/// Has a program open no window of its own. None does here.
pub fn silence(_: &mut Command) {}

/// Whether a path is on a drive of this machine. Looking at another gives nothing away.
pub fn is_local(_: &Path) -> bool {
    true
}

/// Lets what is behind the window show where nothing is drawn, or not.
pub fn let_through(window: &Window, on: bool) {
    window.set_transparent(on);
}

/// What the processor drew is gone once the GPU has drawn.
pub fn taken_over(_: &Window) {}
