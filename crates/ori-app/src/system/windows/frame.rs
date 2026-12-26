//! The buttons of a window as Windows 11 has them, and word to the system of where the
//! middle one is. Only so does it offer its places for windows there, and what it then says
//! of the pointer goes on to the window as if nothing was between.

use crate::app::Signal;
use crate::buttons::{Controls, Face, Faces, Ink, Layer, Order};
use crate::chrome::Buttons;
use crate::system::bare;
use ori_mux::WindowId;
use ori_render::ori_font::Drawing;
use ori_render::quad::{Rect, Rgba};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMNCRP_ENABLED, DWMWA_NCRENDERING_POLICY, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetClientRect, GetCursorPos, GetWindowLongW, GetWindowPlacement, GetWindowRect, HTMAXBUTTON, IsIconic, IsZoomed, STYLESTRUCT, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, WINDOWPLACEMENT, WM_DPICHANGED, WM_EXITSIZEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOVING, WM_NCCALCSIZE,
    WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_SETTINGCHANGE, WM_STYLECHANGING, WS_MINIMIZE, WS_OVERLAPPEDWINDOW, WindowFromPoint,
};
use winit::event_loop::EventLoopProxy;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Signs of ten pixels, drawn in the middle of a square of twelve.
const MINIMIZE: &str = r#"<svg viewBox="0 0 12 12"><rect x="1" y="6" width="10" height="1"/></svg>"#;
const MAXIMIZE: &str = r##"<svg viewBox="0 0 12 12"><rect x="1.5" y="1.5" width="9" height="9" rx="1" fill="none" stroke="#000"/></svg>"##;
const RESTORE: &str = r##"<svg viewBox="0 0 12 12"><g fill="none" stroke="#000"><rect x="1.5" y="3.5" width="7" height="7" rx="1"/><path d="M3.5 1.5h5a2 2 0 0 1 2 2v5"/></g></svg>"##;
const CLOSE: &str = r##"<svg viewBox="0 0 12 12"><path d="M1.5 1.5l9 9M10.5 1.5l-9 9" fill="none" stroke="#000"/></svg>"##;

/// Red is the one colour that Windows gives the button that closes, whatever the theme.
const RED: Rgba = [0xc4, 0x2b, 0x1c, 255];
const WHITE: Rgba = [255; 4];

pub fn controls() -> Option<Controls> {
    let face = |svg: &str, behind, over| {
        let drawing = Arc::new(Drawing::parse(svg)?);
        let layer = |ink| vec![Layer { drawing: drawing.clone(), side: 12.0, ink }];
        Some(Face { plain: layer(Ink::Text(255)), hovered: layer(over), behind: Some(behind) })
    };
    let plain = |svg| face(svg, Ink::Text(22), Ink::Text(255));
    let faces = Faces { minimize: plain(MINIMIZE)?, maximize: plain(MAXIMIZE)?, restore: plain(RESTORE)?, close: face(CLOSE, Ink::Exactly(RED), Ink::Exactly(WHITE))?, width: 46.0, margin: 0.0 };
    Some(Controls { order: Order::default(), faces: Some(faces) })
}

/// What is shared with what hears the system on the same thread.
#[derive(Default)]
struct Shared {
    /// Where the button is.
    place: Cell<Option<Rect>>,
    /// Whether an edge of the system's is to be dark.
    dark: Cell<bool>,
    /// Where the button of the pointer last went down.
    press: Cell<Option<Grip>>,
    /// What the pointer holds the window by while it moves it.
    grip: Cell<Option<Grip>>,
    /// Whether the system asked where the window goes since that began.
    followed: Cell<bool>,
}

/// A place in a window by which the pointer holds it.
#[derive(Clone, Copy)]
struct Grip {
    /// As a part of the width, which changes when a maximized window is pulled off its place.
    across: f64,
    /// In pixels from the top.
    down: f64,
    /// Pixels for each inch where the window was, as `down` counts them.
    dpi: f64,
}

/// Where the system has a window: all of it, the width of what is ours, and how far that is
/// from the corner.
struct Laid {
    whole: RECT,
    width: i32,
    inset: POINT,
}

impl Laid {
    fn of(window: HWND) -> Self {
        let (mut whole, mut own, mut corner) = (RECT::default(), RECT::default(), POINT::default());
        // SAFETY: each writes one structure.
        unsafe {
            GetWindowRect(window, &mut whole);
            GetClientRect(window, &mut own);
            ClientToScreen(window, &mut corner);
        }
        Self { whole, width: own.right, inset: POINT { x: corner.x - whole.left, y: corner.y - whole.top } }
    }

    /// Whether it lies free: neither maximized nor at the side of a screen, where its size is
    /// not its own.
    fn is_free(&self, window: HWND) -> bool {
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        // SAFETY: writes one structure, whose size it is told.
        let known = unsafe { IsZoomed(window) == 0 && GetWindowPlacement(window, &mut place) != 0 };
        let size = |r: &RECT| (r.right - r.left, r.bottom - r.top);
        known && size(&place.rcNormalPosition) == size(&self.whole)
    }

    /// The corner of a window that is `width` wide in all, for the grip to be under the pointer.
    fn held(&self, grip: Grip, width: i32, pointer: POINT) -> POINT {
        let own = width - (self.whole.right - self.whole.left - self.width);
        POINT { x: pointer.x - (grip.across * f64::from(own)).round() as i32 - self.inset.x, y: pointer.y - grip.down.round() as i32 - self.inset.y }
    }
}

pub struct Native {
    bare: bare::Native,
    shared: Rc<Shared>,
    /// Whether the edge of the window was the system's when it was last drawn.
    framed: Cell<bool>,
}

/// Has the compositor draw the edge at all times. It stops for a window that fills the screen,
/// and when that gets its edge back, the system draws one of old Windows itself, beneath our
/// picture, where it shows for good if that is see-through.
fn compose_edge(window: HWND) {
    let always = DWMNCRP_ENABLED;
    // SAFETY: reads one number, and does nothing for a window that is gone.
    unsafe { DwmSetWindowAttribute(window, DWMWA_NCRENDERING_POLICY as u32, (&raw const always).cast(), size_of_val(&always) as u32) };
}

/// The system draws the edge dark or light.
fn shade(window: HWND, dark: bool) {
    let on = i32::from(dark);
    // SAFETY: reads one number, and does nothing for a window that is gone.
    unsafe { DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const on).cast(), size_of::<i32>() as u32) };
}

/// Whether bright text is what can be read on it.
fn is_dark([r, g, b, _]: Rgba) -> bool {
    0.2126 * f64::from(r) + 0.7152 * f64::from(g) + 0.0722 * f64::from(b) < 127.5
}

fn handle(window: &Window) -> Option<HWND> {
    match window.window_handle().map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

impl Native {
    pub fn new(window: &Window, id: WindowId, proxy: &EventLoopProxy<Signal>, ground: Rgba) -> Self {
        let shared = Rc::new(Shared::default());
        if let Some(handle) = handle(window) {
            compose_edge(handle);
            super::identity::dress(handle);
            let given = Rc::into_raw(shared.clone());
            // SAFETY: the window is of this thread and alive. `heard` gives the count back when
            // the window is destroyed.
            if unsafe { SetWindowSubclass(handle, Some(heard), 1, given as usize) } == 0 {
                // SAFETY: nobody else got it.
                drop(unsafe { Rc::from_raw(given) });
            }
        }
        let native = Self { bare: bare::Native::new(window, id, proxy, ground), shared, framed: Cell::new(window.is_decorated()) };
        native.color(window, ground);
        native
    }

    pub fn buttons(&self, window: &Window, ours: bool) -> Buttons {
        let framed = window.is_decorated();
        // What was beneath the system's edge is ours now, with what was last drawn there.
        if self.framed.replace(framed) && !framed {
            super::taken_over(window);
        }
        self.bare.buttons(window, ours)
    }

    pub fn covered(&self) -> f64 {
        self.bare.covered()
    }

    pub fn double_click(&self) -> Option<&'static str> {
        self.bare.double_click()
    }

    /// The system moves the window from where the pointer is once it gets to it. Until then the
    /// pointer went on, so the window is held by where the press was.
    pub fn drag(&self, window: &Window) {
        let dpi = window.scale_factor() * 96.0;
        self.shared.grip.set(self.shared.press.take().map(|p| Grip { dpi, ..p }));
        self.shared.followed.set(false);
        self.bare.drag(window);
    }

    /// The system's title bar goes by the colour of ours, not by what the system has for other
    /// apps. Told through the window library it would no longer say when that changes.
    pub fn color(&self, window: &Window, ground: Rgba) {
        self.shared.dark.set(is_dark(ground));
        if let Some(handle) = handle(window) {
            shade(handle, is_dark(ground));
        }
    }

    /// Where our button for maximizing is, in pixels of the window.
    pub fn maximizes_at(&self, place: Option<Rect>) {
        self.shared.place.set(place);
    }
}

/// A place on the desktop, as messages about the edge of a window have it, as one of the window.
fn within(window: HWND, at: LPARAM) -> POINT {
    let mut point = POINT { x: at as i16 as i32, y: (at >> 16) as i16 as i32 };
    // SAFETY: changes one point.
    unsafe { ScreenToClient(window, &mut point) };
    point
}

/// Whether the window has the whole screen. It has none of the marks of an edge then.
fn fills_screen(window: HWND) -> bool {
    // SAFETY: reads a number of the window.
    unsafe { GetWindowLongW(window, GWL_STYLE) as u32 & WS_OVERLAPPEDWINDOW == 0 }
}

/// Whether a button of the pointer is down. Which of them counts as the left one is the person's
/// choice, and this knows them by where they are.
fn is_pressed() -> bool {
    // SAFETY: reads the state of two keys.
    unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) < 0 || GetAsyncKeyState(i32::from(VK_RBUTTON)) < 0 }
}

fn is_over(place: &Cell<Option<Rect>>, at: POINT) -> bool {
    place.get().is_some_and(|r| (r.x..r.x + r.width).contains(&at.x) && (r.y..r.y + r.height).contains(&at.y))
}

/// Hears the messages to a window before the window library does.
unsafe extern "system" fn heard(window: HWND, message: u32, w: WPARAM, l: LPARAM, id: usize, shared: usize) -> LRESULT {
    // SAFETY: it is alive until the last message, below, and only this thread uses it.
    let Shared { place, dark, press, grip, followed } = unsafe { &*(shared as *const Shared) };
    let on = |message: u32, w: WPARAM, at: LPARAM| {
        // SAFETY: passes on a message of this window on its own thread.
        unsafe { DefSubclassProc(window, message, w, at) }
    };
    let pass = |message: u32| {
        let at = within(window, l);
        on(message, 0, (at.y as u16 as LPARAM) << 16 | at.x as u16 as LPARAM);
        0
    };
    // Asks to hear once the pointer leaves the edge or the rest, which is not told by itself.
    let watch = |what| {
        let mut event = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | what, hwndTrack: window, dwHoverTime: 0 };
        // SAFETY: reads one structure.
        unsafe { TrackMouseEvent(&mut event) };
    };
    let ours = w == HTMAXBUTTON as WPARAM;
    match message {
        // The window library learns only from its button that a window is minimized. After
        // anything else, as Win+D, its next change takes the mark away, and nothing opens the
        // window any more.
        WM_STYLECHANGING if w as i32 == GWL_STYLE => {
            // SAFETY: with this message comes a struct that may be changed, and the window lives.
            unsafe {
                if IsIconic(window) != 0 {
                    (*(l as *mut STYLESTRUCT)).styleNew |= WS_MINIMIZE;
                }
            }
            on(message, w, l)
        }
        // The window library cuts a maximized window to what the taskbar leaves free, also when
        // it was given the whole screen since. All of it is ours then.
        WM_NCCALCSIZE if w != 0 && fills_screen(window) => 0,
        // The window library goes back to what the system has for all apps.
        WM_SETTINGCHANGE => {
            let answer = on(message, w, l);
            shade(window, dark.get());
            answer
        }
        WM_LBUTTONDOWN => {
            let width = Laid::of(window).width.max(1);
            press.set(Some(Grip { across: f64::from(l as i16) / f64::from(width), down: f64::from((l >> 16) as i16), dpi: 96.0 }));
            // One that the system never took up.
            grip.set(None);
            on(message, w, l)
        }
        WM_DPICHANGED => {
            let dpi = f64::from(w as u16);
            grip.set(grip.get().map(|g| Grip { down: g.down * dpi / g.dpi, dpi, ..g }));
            on(message, w, l)
        }
        WM_MOVING => {
            // A move that we did not begin is the system's alone.
            let Some(held) = grip.get() else { return on(message, w, l) };
            let mut at = POINT::default();
            // SAFETY: with this message comes a rectangle that may be changed, and the other
            // call writes one point.
            unsafe {
                let to = &mut *(l as *mut RECT);
                if GetCursorPos(&mut at) != 0 {
                    let (width, height) = (to.right - to.left, to.bottom - to.top);
                    let corner = Laid::of(window).held(held, width, at);
                    *to = RECT { left: corner.x, top: corner.y, right: corner.x + width, bottom: corner.y + height };
                }
            }
            followed.set(true);
            1
        }
        WM_EXITSIZEMOVE => {
            let answer = on(message, w, l);
            // A quick hand is done before the system asks once. Whoever took the move back still
            // holds the button.
            if let Some(held) = grip.take()
                && !followed.get()
                && !is_pressed()
            {
                let (laid, mut at) = (Laid::of(window), POINT::default());
                // SAFETY: writes one point, and moves a window of this thread.
                unsafe {
                    if laid.is_free(window) && GetCursorPos(&mut at) != 0 {
                        let corner = laid.held(held, laid.whole.right - laid.whole.left, at);
                        SetWindowPos(window, std::ptr::null_mut(), corner.x, corner.y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
            }
            answer
        }
        WM_NCHITTEST if is_over(place, within(window, l)) => HTMAXBUTTON as LRESULT,
        WM_NCMOUSEMOVE if ours => {
            watch(TME_NONCLIENT);
            pass(WM_MOUSEMOVE)
        }
        // The pointer went from what is ours to what the system takes for the edge.
        WM_MOUSELEAVE => {
            let mut at = POINT::default();
            // SAFETY: writes one point, and changes it to one of the window.
            let known = unsafe { GetCursorPos(&mut at) != 0 && ScreenToClient(window, &mut at) != 0 };
            if known && is_over(place, at) {
                watch(TME_NONCLIENT);
                return 0;
            }
            on(message, w, l)
        }
        WM_NCMOUSELEAVE => {
            let mut at = POINT::default();
            // SAFETY: writes one point, and asks which window is there.
            let stays = unsafe { GetCursorPos(&mut at) != 0 && WindowFromPoint(at) == window };
            // It may be at another button already, which was told before this.
            if stays {
                watch(0);
            } else {
                on(WM_MOUSELEAVE, 0, 0);
            }
            on(message, w, l)
        }
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if ours => pass(WM_LBUTTONDOWN),
        WM_NCLBUTTONUP if ours => pass(WM_LBUTTONUP),
        WM_NCDESTROY => {
            // SAFETY: no message follows this one, so the count that was given away comes back.
            unsafe {
                RemoveWindowSubclass(window, Some(heard), id);
                drop(Rc::from_raw(shared as *const Shared));
            }
            on(message, w, l)
        }
        _ => on(message, w, l),
    }
}
