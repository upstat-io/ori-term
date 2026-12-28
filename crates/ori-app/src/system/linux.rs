//! Linux, on Wayland and X11.

mod blur;
mod board;
mod bus;
mod buttons;
mod dropdown;
mod font;
mod foreign;
mod forward;
mod gift;
mod grab;
mod icon;
mod keys;
mod kinds;
mod loaded;
mod mixed;
mod notices;
mod play;
mod ring;
mod scopes;
mod selection;
mod tearoff;
mod xforward;
mod xgift;

pub use super::bare::{OWN_FRAME, direct, reveal};
pub use super::unix::{Folder, containers, drawable, free, is_local, is_minimized, keep_private, leave, let_through, permissions, read_same, settle_file, shells, silence};
pub use blur::{Blur, blur};
pub use board::Board;
pub use dropdown::{Hung, area, dropping, free_of, hung, raise};
pub use font::{GUESSES_FONTS, font_rules, fonts};
pub use icon::Native;
pub use keys::Claim;
pub use mixed::mixes;
pub use xforward::{end_startup, has_keyboard};
pub use notices::Service;
pub use play::play;
pub use ring::ring;
pub use scopes::{has_printed, keep_apart, set_apart};
pub use tearoff::{SurfaceId, TearOff as Carrier};

use super::News;
use crate::system::Tell;
use crate::buttons::{Controls, Order};
use crate::giving::{Giving, Hears};
use ori_render::ori_font::Font;
use accesskit::{ActionHandler, ActivationHandler, DeactivationHandler, TreeUpdate};
use anyhow::Result;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use winit::dpi::PhysicalPosition;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, AsyncRequestSerial};
use winit::platform::startup_notify::WindowAttributesExtStartupNotify;
use winit::window::{ActivationToken, Fullscreen, Window, WindowAttributes};

/// What a program gives away, on its way. Letting go of it ends the drag.
pub enum Gift {
    Wayland(gift::Gift),
    X11(xgift::Gift),
}

impl Gift {
    /// Whether windows of this kind can have one without a [`Carrier`].
    pub fn is_for(window: &Window) -> bool {
        xgift::Gift::is_for(window)
    }

    /// From a window in which a button is held, without a [`Carrier`]. None if it is not.
    pub fn begin(from: &Window, giving: Arc<Giving>, hears: Hears) -> Result<Option<Self>> {
        Ok(xgift::Gift::begin(from, giving, hears)?.map(Self::X11))
    }

    /// Has another picture hang at the pointer, or none if there is no such.
    pub fn shows(&self, number: u32) {
        match self {
            Self::Wayland(gift) => gift.shows(number),
            Self::X11(gift) => gift.shows(number),
        }
    }
}

pub const SHOWN_AT_ONCE: bool = true;
/// The bus says when a reader comes, and until then there is none.
pub const READERS_ASK: bool = false;
pub const LOWERS_WINDOWS: bool = false;
/// Whether text that fingers let go of goes on only if the app sees to it. Wayland says
/// that they left; X11 does not, and there nothing goes on.
pub const FINGERS_STOP: bool = true;
pub const STRETCHES: bool = false;
pub const DRAWS_ANYWHERE: bool = true;

/// What the processor drew is gone once the GPU has drawn.
pub fn taken_over(_: &Window) {}

/// Nobody who starts a program can say it here. Desktops have rules of their own for windows.
pub fn asked_for() -> crate::system::Shown {
    crate::system::Shown::default()
}

/// Every window is on show from the start.
pub fn show(_: &Window, _: bool) {}

/// A window had a picture: now is the time for what must not hold up the first ones.
pub fn was_drawn(window: &Window, native: &Native) {
    native.was_drawn(window);
    scopes::was_drawn();
}

/// The longest that the first window waits to hear whether the desktop is light.
const FIRST_LIGHT: Duration = Duration::from_millis(20);

/// Gives back what only the loader needed, and has freed memory go back to the system. glibc
/// raises its limits for that each time a large piece is freed, until every closed tab leaves
/// its lines behind. Limits that are set stay as they are.
pub fn start() {
    // Each pane takes several files here and in the daemon.
    ori_pty::open_more();
    loaded::give_back();
    #[cfg(target_env = "gnu")]
    // SAFETY: these change numbers in the allocator, before other threads start.
    unsafe {
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 << 10);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 << 10);
    }
}

/// Hears from the desktop, first of all whether it is light.
pub struct Desktop {
    light: Option<Receiver<Option<bool>>>,
    /// Where it has the buttons of windows, if it said so.
    order: Arc<Mutex<Option<Order>>>,
}

impl Desktop {
    pub fn watch(proxy: &Tell) -> Self {
        let proxy = proxy.clone();
        let (first, light) = sync_channel(1);
        let order = Arc::new(Mutex::new(None));
        let said = order.clone();
        bus::watch(move |word| {
            let news = match word {
                bus::Desktop::Reader(on) => News::Reader(on),
                bus::Desktop::Light(on) => {
                    let _ = first.try_send(Some(on));
                    News::Light(on)
                }
                bus::Desktop::Unknown => {
                    // Nothing to wait for.
                    let _ = first.try_send(None);
                    return true;
                }
                bus::Desktop::Buttons(order) => {
                    *said.lock().unwrap_or_else(PoisonError::into_inner) = Some(order);
                    News::Buttons
                }
                bus::Desktop::Interface(name) => News::Font(Font::Interface, font::wish(&name)),
                bus::Desktop::Fixed(name) => News::Font(Font::Mono, font::wish(&name)),
            };
            proxy(news)
        });
        Self { light: Some(light), order }
    }

    /// Waits for it the first time only. Later word of it comes by itself.
    pub fn is_light(&mut self, _: &ActiveEventLoop) -> Option<bool> {
        self.light.take()?.recv_timeout(FIRST_LIGHT).ok()?
    }

    /// The buttons that windows have there, as far as it is known.
    pub fn controls(&self) -> Option<Controls> {
        buttons::controls(*self.order.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// A window can begin in full screen.
pub const FILLS_LATER: bool = false;

pub fn attributes(attributes: WindowAttributes, full_screen: bool) -> WindowAttributes {
    use winit::platform::wayland::WindowAttributesExtWayland;
    // Also the name of the desktop file, which gives the icon where the app is installed.
    let attributes = attributes.with_fullscreen(full_screen.then_some(Fullscreen::Borderless(None))).with_name("ori-term", "ori-term");
    static TAKEN: AtomicBool = AtomicBool::new(false);
    let first = !TAKEN.swap(true, Ordering::Relaxed);
    match start_name(|name| std::env::var(name).ok()).filter(|_| first) {
        Some(name) => attributes.with_activation_token(ActivationToken::from_raw(name)),
        None => attributes,
    }
}

/// What a menu gave this start, for its first window. It tells the desktop that the person chose
/// the entry, by which the window gets the keyboard, and ends the sign of waiting. A desktop passes
/// over one that it does not know, as a shell may still hold that of the terminal it runs in.
/// Under Wayland the older name counts for nothing: only X11 gives it a meaning.
fn start_name(variable: impl Fn(&str) -> Option<String>) -> Option<String> {
    let given = |name| variable(name).filter(|value| !value.is_empty());
    given(if given("WAYLAND_DISPLAY").is_some() { "XDG_ACTIVATION_TOKEN" } else { "DESKTOP_STARTUP_ID" })
}

/// Tells where the pointer is on the desktop, where that is told: Wayland does not.
pub struct Pointer(Option<(x11rb::rust_connection::RustConnection, u32)>);

impl Pointer {
    pub fn new() -> Self {
        use x11rb::connection::Connection;
        Self(x11rb::connect(None).ok().map(|(connection, screen)| {
            let root = connection.setup().roots[screen].root;
            (connection, root)
        }))
    }

    pub fn place(&self) -> Option<PhysicalPosition<i32>> {
        use x11rb::protocol::xproto::ConnectionExt;
        let (connection, root) = self.0.as_ref()?;
        let at = connection.query_pointer(*root).ok()?.reply().ok()?;
        Some(PhysicalPosition::new(at.root_x.into(), at.root_y.into()))
    }
}

/// Lets another app of ours bring its window forward. Here that takes a token.
pub fn let_forward() {}

fn bring(window: &Window, token: Option<String>) -> bool {
    token.is_some_and(|token| forward::bring(window, token))
}

pub fn hand_over(what: &str, token: crate::system::Token, failed: impl FnOnce(String) + Send + 'static) -> Result<()> {
    crate::system::set_off(vec!["xdg-open".into(), what.into()], token, failed)
}

/// Asks the desktop for what lets another program come before this window. It comes as an event.
pub fn ask_for_token(window: &Window) -> Option<AsyncRequestSerial> {
    use winit::platform::startup_notify::WindowExtStartupNotify;
    window.request_activation_token().ok()
}

pub struct Adapter(accesskit_unix::Adapter);

impl Adapter {
    pub fn new(_: &ActiveEventLoop, _: &Window, relay: impl ActivationHandler + ActionHandler + DeactivationHandler + Clone + Send + 'static) -> Self {
        Self(accesskit_unix::Adapter::new(relay.clone(), relay.clone(), relay))
    }

    pub fn focus(&mut self, focused: bool) {
        self.0.update_window_focus_state(focused);
    }

    /// Only word of the keyboard matters, which it is given.
    pub fn event(&mut self, _: &Window, _: &WindowEvent) {}

    pub fn update(&mut self, tree: impl FnOnce() -> TreeUpdate) {
        self.0.update_if_active(tree);
    }
}

/// What tells this computer from others, as programs know it.
pub fn machine() -> Option<String> {
    std::fs::read_to_string("/etc/machine-id").ok().map(|id| id.trim_end().to_string())
}

/// Where the person keeps files that came from elsewhere, if the desktop knows.
pub fn downloads() -> Option<std::path::PathBuf> {
    let home = crate::system::home()?;
    let set = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty());
    let file = set.map_or_else(|| home.join(".config"), Into::into).join("user-dirs.dirs");
    let named = std::fs::read_to_string(file).ok().and_then(|dirs| chosen(&dirs, &home));
    named.or_else(|| Some(home.join("Downloads")).filter(|d| d.is_dir()))
}

/// The folder in the lines that `xdg-user-dirs-update` writes. One without such a folder has
/// the home directory there.
fn chosen(dirs: &str, home: &std::path::Path) -> Option<std::path::PathBuf> {
    let value = dirs.lines().filter_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")).next_back()?.trim().trim_matches('"').replace('\\', "");
    let path = match value.strip_prefix("$HOME") {
        Some(rest) => home.join(rest.trim_start_matches('/')),
        None => value.into(),
    };
    (path.is_absolute() && path.components().ne(home.components())).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that is made in another way has as many files open as we allowed ourselves.
    #[test]
    fn every_program_is_started_in_the_one_way() {
        fn look(folder: &std::path::Path, bare: &mut Vec<String>) {
            for file in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
                if file.is_dir() {
                    look(&file, bare);
                    continue;
                }
                let text = std::fs::read_to_string(&file).unwrap();
                // Tests stand at the end of a file, and what they start is their own.
                let app = text.split("\nmod tests").next().unwrap_or_default();
                let lines = app.lines().enumerate().filter(|(_, line)| line.contains("Command::new("));
                bare.extend(lines.map(|(n, line)| format!("{}:{}: {}", file.display(), n + 1, line.trim())));
            }
        }
        let mut bare = Vec::new();
        look(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut bare);
        assert!(bare.is_empty(), "these have to use `ori_pty::program`:\n{}", bare.join("\n"));
    }

    #[test]
    fn the_first_window_comes_forward_by_what_its_desktop_gave() {
        let name = |given: &[(&str, &str)]| start_name(|name| given.iter().find(|(n, _)| *n == name).map(|(_, value)| value.to_string()));
        let both = [("XDG_ACTIVATION_TOKEN", "token"), ("DESKTOP_STARTUP_ID", "menu_TIME5")];
        let on = |wayland| name(&[both[0], both[1], ("WAYLAND_DISPLAY", wayland)]);
        assert_eq!(on("wayland-0").as_deref(), Some("token"));
        assert_eq!([on(""), name(&both)], ["menu_TIME5"; 2].map(|id| Some(id.into())));
        assert_eq!(name(&[both[1], ("WAYLAND_DISPLAY", "wayland-0")]), None);
        assert_eq!(name(&[("XDG_ACTIVATION_TOKEN", ""), ("WAYLAND_DISPLAY", "wayland-0")]), None);
        assert_eq!(name(&both[..1]), None);
    }

    #[test]
    fn the_desktop_says_where_downloads_go() {
        let chosen = |line: &str| chosen(&format!("# XDG_DOWNLOAD_DIR=\"/no\"\nXDG_DESKTOP_DIR=\"$HOME/x\"\n{line}\n"), "/home/me".as_ref());
        assert_eq!(chosen("XDG_DOWNLOAD_DIR=\"$HOME/Téléchargements\""), Some("/home/me/Téléchargements".into()));
        assert_eq!(chosen("XDG_DOWNLOAD_DIR=\"/big/new files\""), Some("/big/new files".into()));
        for line in ["XDG_DOWNLOAD_DIR=\"$HOME/\"", "XDG_DOWNLOAD_DIR=\"$HOME\"", "XDG_DOWNLOAD_DIR=\"here\"", ""] {
            assert_eq!(chosen(line), None, "{line}");
        }
    }
}
