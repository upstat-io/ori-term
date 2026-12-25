//! The windows of the installer: one plain page after another. Everything on them that can be
//! used is a control of the system that we only draw, so keys and screen readers work.

use super::wide;
use std::cell::RefCell;
use windows_sys::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    CreateFontIndirectW, CreateSolidBrush, DT_CALCRECT, DT_CENTER, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER, DT_WORDBREAK, DeleteObject, DrawTextW, FW_SEMIBOLD, FillRect,
    GetDC, HBRUSH, HDC, HFONT, InvalidateRect, LOGFONTW, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{BST_CHECKED, CDDS_PREPAINT, CDIS_FOCUS, CDIS_HOT, CDIS_SELECTED, CDRF_SKIPDEFAULT, NM_CUSTOMDRAW, NMCUSTOMDRAW, NMHDR};
use windows_sys::Win32::UI::HiDpi::{GetDpiForSystem, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const GROUND: COLORREF = colour(0x0e0e12);
const RAISED: COLORREF = colour(0x1c1c24);
const HOVER: COLORREF = colour(0x24242e);
const BORDER: COLORREF = colour(0x3a3a48);
const TEXT: COLORREF = colour(0xd4d4dc);
const BRIGHT: COLORREF = colour(0xeeeeef);
const ACCENT: COLORREF = colour(0x6d9be0);
const ACCENT_HOVER: COLORREF = colour(0x85ade8);

/// Windows has red last.
const fn colour(rgb: u32) -> COLORREF {
    (rgb & 0xff) << 16 | (rgb & 0xff00) | rgb >> 16
}

const WIDTH: i32 = 560;
const EDGE: i32 = 24;
/// The first choice; the others follow.
const CHOICES: i32 = 100;

pub struct Page<'a> {
    pub title: &'a str,
    pub text: &'a str,
    pub choices: Vec<(&'a str, bool)>,
    /// With a choice taken, Enter leaves instead of going on: what it does is not to be undone.
    pub careful: bool,
    /// The main action, which Enter does, and the way out, which Escape does.
    pub yes: &'a str,
    pub no: Option<&'a str>,
}

#[derive(Default)]
struct State {
    answer: Option<bool>,
    ground: HBRUSH,
    title: HWND,
    scale: i32,
    careful: bool,
    boxes: Vec<HWND>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn px(value: i32) -> i32 {
    STATE.with_borrow(|s| value * s.scale / 96)
}

fn fill(dc: HDC, area: RECT, colour: COLORREF) {
    // SAFETY: the brush is made, used and let go here.
    unsafe {
        let brush = CreateSolidBrush(colour);
        FillRect(dc, &area, brush);
        DeleteObject(brush);
    }
}

fn inside(area: RECT, by: i32) -> RECT {
    RECT { left: area.left + by, top: area.top + by, right: area.right - by, bottom: area.bottom - by }
}

/// Whether something was chosen that cannot be undone.
fn is_risky() -> bool {
    let (careful, boxes) = STATE.with_borrow(|s| (s.careful, s.boxes.clone()));
    // SAFETY: the boxes live as long as their window, which asks here.
    careful && boxes.into_iter().any(|b| unsafe { SendMessageW(b, BM_GETCHECK, 0, 0) } == BST_CHECKED as LRESULT)
}

/// A square box or a button, flat and in our colours.
fn draw(about: &NMCUSTOMDRAW) {
    let (window, dc, area) = (about.hdr.hwndFrom, about.hdc, about.rc);
    let (hot, pressed, focus) = (about.uItemState & CDIS_HOT != 0, about.uItemState & CDIS_SELECTED != 0, about.uItemState & CDIS_FOCUS != 0);
    let id = about.hdr.idFrom as i32;
    let mut text = [0u16; 256];
    // SAFETY: the control is alive while it asks to be drawn, and the text has the room given.
    let length = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
    fill(dc, area, GROUND);
    let (mut label, how, ink) = if id >= CHOICES {
        let side = px(16);
        let top = area.top + (area.bottom - area.top - side) / 2;
        let square = RECT { left: area.left + px(2), top, right: area.left + px(2) + side, bottom: top + side };
        fill(dc, square, if focus { ACCENT } else { BORDER });
        fill(dc, inside(square, px(2)), if hot { HOVER } else { GROUND });
        // SAFETY: as above.
        if unsafe { SendMessageW(window, BM_GETCHECK, 0, 0) } == BST_CHECKED as LRESULT {
            fill(dc, inside(square, px(4)), ACCENT);
        }
        (RECT { left: square.right + px(10), ..area }, DT_LEFT, TEXT)
    } else {
        let main = id == IDOK;
        fill(dc, area, if focus { BRIGHT } else if main { ACCENT } else { BORDER });
        let ground = match (main, hot && !pressed) {
            (true, false) => ACCENT,
            (true, true) => ACCENT_HOVER,
            (false, false) => RAISED,
            (false, true) => HOVER,
        };
        fill(dc, inside(area, px(2)), ground);
        (area, DT_CENTER, if main { GROUND } else { BRIGHT })
    };
    // SAFETY: the text is as long as was told, and the font is that of the control.
    unsafe {
        let old = SelectObject(dc, SendMessageW(window, WM_GETFONT, 0, 0) as _);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, ink);
        DrawTextW(dc, text.as_ptr(), length, &mut label, how | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
        SelectObject(dc, old);
    }
}

unsafe extern "system" fn hear(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        WM_COMMAND => {
            let id = (w & 0xffff) as i32;
            if id == IDOK || id == IDCANCEL {
                STATE.with_borrow_mut(|s| s.answer = Some(id == IDOK));
            } else if is_risky() {
                // SAFETY: the window has the button if it is careful, and else this does nothing.
                unsafe { SetFocus(GetDlgItem(window, IDCANCEL)) };
            }
            0
        }
        // What Enter does: the button with the focus, or else the usual one.
        DM_GETDEFID => {
            // SAFETY: it takes no pointers, and no window at all has the number 0.
            let id = match unsafe { GetDlgCtrlID(GetFocus()) } {
                id @ (IDOK | IDCANCEL) => id,
                _ if is_risky() => IDCANCEL,
                _ => IDOK,
            };
            (DC_HASDEFID << 16 | id as u32) as LRESULT
        }
        WM_CLOSE => {
            STATE.with_borrow_mut(|s| s.answer = Some(false));
            0
        }
        WM_NOTIFY => {
            // SAFETY: with this message comes such a head, and with that code the longer one.
            let head = unsafe { &*(l as *const NMHDR) };
            if head.code == NM_CUSTOMDRAW {
                // SAFETY: as above.
                let about = unsafe { &*(l as *const NMCUSTOMDRAW) };
                if about.dwDrawStage == CDDS_PREPAINT {
                    draw(about);
                    return CDRF_SKIPDEFAULT as LRESULT;
                }
            }
            0
        }
        WM_CTLCOLORSTATIC => {
            let (ground, title) = STATE.with_borrow(|s| (s.ground, s.title));
            // SAFETY: the system gives the place that is drawn on.
            unsafe {
                SetBkMode(w as HDC, TRANSPARENT as i32);
                SetTextColor(w as HDC, if l as HWND == title { BRIGHT } else { TEXT });
            }
            ground as LRESULT
        }
        // SAFETY: all else is what every window does.
        _ => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

/// The font that the system writes its own messages in, for a title or for all else.
fn font(title: bool) -> HFONT {
    // SAFETY: all of it is numbers, for which zeroes are valid, and the size says which
    // version of the structure this is.
    unsafe {
        let mut said: NONCLIENTMETRICSW = std::mem::zeroed();
        said.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, said.cbSize, (&raw mut said).cast(), 0, GetDpiForSystem());
        let mut font: LOGFONTW = said.lfMessageFont;
        if title {
            font.lfHeight = font.lfHeight * 3 / 2;
            font.lfWeight = FW_SEMIBOLD as i32;
        }
        CreateFontIndirectW(&font)
    }
}

/// How tall a text is in this width.
fn height(text: &[u16], font: HFONT, width: i32) -> i32 {
    let mut area = RECT { left: 0, top: 0, right: width, bottom: 0 };
    // SAFETY: the text ends with a zero, and what is taken is given back.
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let old = SelectObject(dc, font as _);
        DrawTextW(dc, text.as_ptr(), -1, &mut area, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX);
        SelectObject(dc, old);
        ReleaseDC(std::ptr::null_mut(), dc);
    }
    area.bottom
}

/// Shows a page until it is answered, and puts what was chosen into it.
pub fn show(page: &mut Page) -> bool {
    let class = wide("OriSetup");
    // SAFETY: every name ends with a zero and outlives its call, handles are those just made,
    // and all of it happens on this thread.
    unsafe {
        STATE.with_borrow_mut(|s| *s = State { ground: CreateSolidBrush(GROUND), scale: GetDpiForSystem() as i32, careful: page.careful, ..State::default() });
        let own = GetModuleHandleW(std::ptr::null());
        let icon = LoadIconW(own, 1 as _);
        let kind = WNDCLASSW { lpfnWndProc: Some(hear), hInstance: own, hIcon: icon, hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW), hbrBackground: STATE.with_borrow(|s| s.ground), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
        RegisterClassW(&kind);

        let (large, plain) = (font(true), font(false));
        let (title, text) = (wide(page.title), wide(page.text));
        let room = px(WIDTH - 2 * EDGE);
        let (tall, long) = (height(&title, large, room), height(&text, plain, room));
        let choices = page.choices.len() as i32;
        let inner = px(EDGE) + tall + px(16) + long + px(16) + choices * px(32) + px(16) + px(36) + px(EDGE);

        let style = WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        let mut outer = RECT { left: 0, top: 0, right: px(WIDTH), bottom: inner };
        AdjustWindowRect(&mut outer, style, 0);
        let (width, tall_outer) = (outer.right - outer.left, outer.bottom - outer.top);
        let (left, top) = ((GetSystemMetrics(SM_CXSCREEN) - width) / 2, (GetSystemMetrics(SM_CYSCREEN) - tall_outer) / 2);
        let name = wide(crate::words::NAME);
        let window = CreateWindowExW(0, class.as_ptr(), name.as_ptr(), style, left, top, width, tall_outer, std::ptr::null_mut(), std::ptr::null_mut(), own, std::ptr::null());
        let dark: i32 = 1;
        DwmSetWindowAttribute(window, DWMWA_USE_IMMERSIVE_DARK_MODE as u32, (&raw const dark).cast(), 4);

        let add = |class: &str, text: &[u16], style: u32, area: [i32; 4], id: i32, font: HFONT| {
            let class = wide(class);
            let control = CreateWindowExW(0, class.as_ptr(), text.as_ptr(), WS_CHILD | WS_VISIBLE | style, area[0], area[1], area[2], area[3], window, id as usize as _, own, std::ptr::null());
            SendMessageW(control, WM_SETFONT, font as WPARAM, 0);
            control
        };
        const SS_NOPREFIX: u32 = 0x80;
        let mut at = px(EDGE);
        let head = add("STATIC", &title, SS_NOPREFIX, [px(EDGE), at, room, tall], 0, large);
        STATE.with_borrow_mut(|s| s.title = head);
        at += tall + px(16);
        add("STATIC", &text, SS_NOPREFIX, [px(EDGE), at, room, long], 0, plain);
        at += long + px(16);
        let mut boxes = Vec::new();
        for (n, (label, on)) in page.choices.iter().enumerate() {
            let control = add("BUTTON", &wide(label), WS_TABSTOP | BS_AUTOCHECKBOX as u32, [px(EDGE), at, room, px(32)], CHOICES + n as i32, plain);
            SendMessageW(control, BM_SETCHECK, usize::from(*on), 0);
            boxes.push(control);
            at += px(32);
        }
        STATE.with_borrow_mut(|s| s.boxes = boxes.clone());
        at += px(16);
        let size = px(150);
        let main = add("BUTTON", &wide(page.yes), WS_TABSTOP | BS_DEFPUSHBUTTON as u32, [px(EDGE) + room - size, at, size, px(36)], IDOK, plain);
        if let Some(no) = page.no {
            add("BUTTON", &wide(no), WS_TABSTOP | BS_PUSHBUTTON as u32, [px(EDGE) + room - 2 * size - px(12), at, size, px(36)], IDCANCEL, plain);
        }
        InvalidateRect(head, std::ptr::null(), 1);
        ShowWindow(window, SW_SHOW);
        SetFocus(main);

        let mut message: MSG = std::mem::zeroed();
        while STATE.with_borrow(|s| s.answer.is_none()) && GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(window, &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        for (control, (_, on)) in boxes.into_iter().zip(&mut page.choices) {
            *on = SendMessageW(control, BM_GETCHECK, 0, 0) == BST_CHECKED as LRESULT;
        }
        DestroyWindow(window);
        UnregisterClassW(class.as_ptr(), own);
        DeleteObject(large as _);
        DeleteObject(plain as _);
        STATE.with_borrow(|s| DeleteObject(s.ground as _));
    }
    STATE.with_borrow(|s| s.answer == Some(true))
}
