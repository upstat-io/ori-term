//! What a window that drops down does beyond others on a Mac.

use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSApplicationActivationOptions, NSRunningApplication, NSView, NSWindowCollectionBehavior, NSWorkspace};
use winit::event_loop::EventLoopBuilder;
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// How the app begins. There for one key only, it takes nobody's keyboard.
pub fn beginning<T>(mut builder: EventLoopBuilder<T>, quiet: bool) -> EventLoopBuilder<T> {
    if quiet {
        builder.with_activation_policy(ActivationPolicy::Accessory).with_activate_ignoring_other_apps(false);
    }
    builder
}

/// Whether the app is in the Dock and the switcher. One that is not may show its windows over
/// other programs in full screen.
pub fn list(on: bool) {
    let Some(marker) = MainThreadMarker::new() else { return };
    let (app, wanted) = (NSApplication::sharedApplication(marker), if on { NSApplicationActivationPolicy::Regular } else { NSApplicationActivationPolicy::Accessory });
    if app.activationPolicy() != wanted {
        app.setActivationPolicy(wanted);
    }
}

/// The program that the person was in. The system gives the keyboard to another window of
/// ours, or to none, when this one goes, so it is given back here.
pub struct Hung(Option<Retained<NSRunningApplication>>);

impl Drop for Hung {
    fn drop(&mut self) {
        let ours = MainThreadMarker::new().is_some_and(|m| NSApplication::sharedApplication(m).isActive());
        // Someone who went elsewhere meanwhile stays there.
        if let Some(before) = self.0.as_ref().filter(|_| ours) {
            before.activateWithOptions(NSApplicationActivationOptions::empty());
        }
    }
}

/// Has the window come to the space that the person is on, over a program in full screen too.
pub fn hung(window: &Window, _: (f64, f64)) -> Option<Hung> {
    let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
    // SAFETY: the view is that of the window that is borrowed here, on the main thread.
    let own = unsafe { handle.ns_view.cast::<NSView>().as_ref() }.window()?;
    own.setCollectionBehavior(NSWindowCollectionBehavior::MoveToActiveSpace | NSWindowCollectionBehavior::FullScreenAuxiliary);
    // Its place is reckoned from the screen, so the system is not to arrange it.
    own.setMovable(false);
    let before = NSWorkspace::sharedWorkspace().frontmostApplication();
    Some(Hung(before.filter(|b| b.processIdentifier() != std::process::id() as i32)))
}
