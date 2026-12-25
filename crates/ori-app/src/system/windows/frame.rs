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
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_STYLE, GetCursorPos, HTMAXBUTTON, IsIconic, STYLESTRUCT, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_STYLECHANGING, WS_MINIMIZE, WindowFromPoint,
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

/// Where the button is, shared with what hears the system on the same thread.
type Place = Cell<Option<Rect>>;

pub struct Native {
    bare: bare::Native,
    place: Rc<Place>,
}

impl Native {
    pub fn new(window: &Window, id: WindowId, proxy: &EventLoopProxy<Signal>, ground: Rgba) -> Self {
        let place = Rc::new(Place::default());
        if let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|h| h.as_raw()) {
            super::identity::dress(handle.hwnd.get() as HWND);
            let shared = Rc::into_raw(place.clone());
            // SAFETY: the window is of this thread and alive. `heard` gives the count back when
            // the window is destroyed.
            if unsafe { SetWindowSubclass(handle.hwnd.get() as HWND, Some(heard), 1, shared as usize) } == 0 {
                // SAFETY: nobody else got it.
                drop(unsafe { Rc::from_raw(shared) });
            }
        }
        Self { bare: bare::Native::new(window, id, proxy, ground), place }
    }

    pub fn buttons(&self, window: &Window, ours: bool) -> Buttons {
        self.bare.buttons(window, ours)
    }

    pub fn covered(&self) -> f64 {
        self.bare.covered()
    }

    pub fn double_click(&self) -> Option<&'static str> {
        self.bare.double_click()
    }

    pub fn color(&self, window: &Window, ground: Rgba) {
        self.bare.color(window, ground);
    }

    /// Where our button for maximizing is, in pixels of the window.
    pub fn maximizes_at(&self, place: Option<Rect>) {
        self.place.set(place);
    }
}

/// A place on the desktop, as messages about the edge of a window have it, as one of the window.
fn within(window: HWND, at: LPARAM) -> POINT {
    let mut point = POINT { x: at as i16 as i32, y: (at >> 16) as i16 as i32 };
    // SAFETY: changes one point.
    unsafe { ScreenToClient(window, &mut point) };
    point
}

fn is_over(place: &Place, at: POINT) -> bool {
    place.get().is_some_and(|r| (r.x..r.x + r.width).contains(&at.x) && (r.y..r.y + r.height).contains(&at.y))
}

/// Hears the messages to a window before the window library does.
unsafe extern "system" fn heard(window: HWND, message: u32, w: WPARAM, l: LPARAM, id: usize, shared: usize) -> LRESULT {
    // SAFETY: it is alive until the last message, below, and only this thread uses it.
    let place = unsafe { &*(shared as *const Place) };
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
                drop(Rc::from_raw(shared as *const Place));
            }
            on(message, w, l)
        }
        _ => on(message, w, l),
    }
}
