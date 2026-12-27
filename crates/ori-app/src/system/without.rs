//! For systems that have no such thing, or do it by themselves.

use crate::system::Tell;
use crate::giving::{Giving, Hears};
use crate::system::Shows;
#[cfg(windows)]
use anyhow::Result;
use accesskit::{ActionHandler, ActivationHandler, DeactivationHandler, TreeUpdate};
use std::sync::Arc;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial};
use winit::raw_window_handle::{HasDisplayHandle, RawWindowHandle};
use winit::window::Window;

/// The system hides what it has not shown yet, so windows can wait until readers find them.
pub const SHOWN_AT_ONCE: bool = false;
/// Readers ask the window itself, so there may always be one.
pub const READERS_ASK: bool = true;

/// The system lets a window say where it is, so none has to be carried. There is never one.
pub enum Carrier {}

impl Carrier {
    pub fn new(_: &impl HasDisplayHandle, _: Tell) -> Option<Self> {
        None
    }

    pub fn listen(&mut self) {
        match *self {}
    }

    pub fn heed(&mut self, _: bool) {
        match *self {}
    }

    pub fn heed_keys(&mut self, _: bool) {
        match *self {}
    }

    pub fn token(&mut self, _: &Window) -> Option<String> {
        match *self {}
    }

    pub fn begin(&mut self, _: &Window) -> bool {
        match *self {}
    }

    pub fn is_running(&self) -> bool {
        match *self {}
    }

    pub fn attach(&mut self, _: &Window, _: (i32, i32)) -> bool {
        match *self {}
    }

    pub fn end(&mut self) {
        match *self {}
    }

    pub fn give(&mut self, _: &Window, _: Arc<Giving>, _: Hears) -> Option<super::Gift> {
        match *self {}
    }
}

/// Nothing goes out of a window yet.
#[cfg(windows)]
pub enum Gift {}

#[cfg(windows)]
impl Gift {
    pub fn is_for(_: &Window) -> bool {
        false
    }

    pub fn begin(_: &Window, _: Arc<Giving>, _: Hears) -> Result<Option<Self>> {
        Ok(None)
    }

    pub fn shows(&self, _: u32) {
        match *self {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceId(());

impl SurfaceId {
    pub fn of(_: &Window) -> Option<Self> {
        None
    }
}

/// Here a driver that can have a window mixed with what is behind it says so.
pub fn mixes(_: RawWindowHandle) -> Shows {
    Shows::No
}

/// Brings a window forward, a minimized one too. No token is needed.
pub fn raise(window: &Window, _: Option<String>) -> bool {
    // Asked for the keyboard, the window library leaves one where it is that is not on the screen.
    let minimized = window.is_minimized() == Some(true);
    #[cfg(windows)]
    if minimized {
        window.set_minimized(false);
    }
    // A Mac counts it as minimized until it has come all the way, and can hide the whole app.
    #[cfg(target_os = "macos")]
    if minimized || objc2::MainThreadMarker::new().is_some_and(|m| objc2_app_kit::NSApplication::sharedApplication(m).isHidden()) {
        super::call_up(window);
    }
    window.focus_window();
    true
}

/// What opens comes forward by itself.
pub fn ask_for_token(_: &Window) -> Option<AsyncRequestSerial> {
    None
}

pub struct Adapter(accesskit_winit::Adapter);

impl Adapter {
    pub fn new(event_loop: &ActiveEventLoop, window: &Window, relay: impl ActivationHandler + ActionHandler + DeactivationHandler + Clone + Send + 'static) -> Self {
        Self(accesskit_winit::Adapter::with_direct_handlers(event_loop, window, relay.clone(), relay.clone(), relay))
    }

    /// The window's events say so.
    pub fn focus(&mut self, _: bool) {}

    pub fn event(&mut self, window: &Window, event: &WindowEvent) {
        self.0.process_event(window, event);
    }

    pub fn update(&mut self, tree: impl FnOnce() -> TreeUpdate) {
        self.0.update_if_active(tree);
    }
}

/// Whether the desktop is light, as the window library knows it.
pub fn is_light(event_loop: &ActiveEventLoop) -> Option<bool> {
    event_loop.system_theme().map(|t| t == winit::window::Theme::Light)
}
