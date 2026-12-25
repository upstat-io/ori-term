//! A key that counts whatever program has the keyboard, and what Option does to the others.
//! The system's older interface is the one that does the first without asking to watch
//! everything that is typed.

use super::composing;
use crate::keys::{Chord, OptionKeys, needs_no_option};
use anyhow::{Context, Result, bail};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};
use objc2_foundation::{NSArray, NSData, NSString};
use ori_vt::input::{Key, Mods, Named};
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, Weak};
use winit::platform::macos::{OptionAsAlt, WindowExtMacOS};
use winit::window::Window;

/// Told of each press. The system refuses a key at once if it does.
pub type Tell = Box<dyn Fn(Result<Option<String>, String>) + Send>;

#[repr(C)]
struct EventType {
    class: u32,
    kind: u32,
}

#[repr(C)]
struct KeyId {
    signature: u32,
    id: u32,
}

type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(target: *mut c_void, handler: Handler, count: usize, types: *const EventType, data: *mut c_void, out: *mut *mut c_void) -> i32;
    fn RemoveEventHandler(handler: *mut c_void) -> i32;
    fn RegisterEventHotKey(code: u32, mods: u32, id: KeyId, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
    fn UnregisterEventHotKey(key: *mut c_void) -> i32;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut AnyObject;
    fn TISGetInputSourceProperty(source: *mut AnyObject, key: *const NSString) -> *mut c_void;
    fn UCKeyTranslate(layout: *const c_void, code: u16, action: u16, mods: u32, keyboard: u32, options: u32, dead: *mut u32, room: usize, length: *mut usize, out: *mut u16) -> i32;
    fn LMGetKbdType() -> u8;
    static kTISPropertyInputSourceID: *const NSString;
    static kTISPropertyInputSourceLanguages: *const NSString;
    static kTISPropertyUnicodeKeyLayoutData: *const NSString;
}

const KEYBOARD: u32 = u32::from_be_bytes(*b"keyb");
const PRESSED: u32 = 5;

/// By their place on a US keyboard, as the system numbers them.
const PLACES: &[(char, u32)] = &[
    ('a', 0), ('s', 1), ('d', 2), ('f', 3), ('h', 4), ('g', 5), ('z', 6), ('x', 7), ('c', 8), ('v', 9), ('b', 11), ('q', 12), ('w', 13), ('e', 14), ('r', 15), ('y', 16), ('t', 17),
    ('1', 18), ('2', 19), ('3', 20), ('4', 21), ('6', 22), ('5', 23), ('=', 24), ('9', 25), ('7', 26), ('-', 27), ('8', 28), ('0', 29), (']', 30), ('o', 31), ('u', 32), ('[', 33), ('i', 34),
    ('p', 35), ('l', 37), ('j', 38), ('\'', 39), ('k', 40), (';', 41), ('\\', 42), (',', 43), ('/', 44), ('n', 45), ('m', 46), ('.', 47), (' ', 49), ('`', 50),
];
const FUNCTIONS: [u32; 20] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79, 80, 90];

fn code(key: Key) -> Option<u32> {
    match key {
        Key::Char(c) | Key::Keypad(c) => PLACES.iter().find(|p| p.0 == c).map(|p| p.1),
        Key::Named(key) => Some(match key {
            Named::Enter => 36,
            Named::Tab => 48,
            Named::Escape => 53,
            Named::Delete => 117,
            Named::Home => 115,
            Named::End => 119,
            Named::PageUp => 116,
            Named::PageDown => 121,
            key => *FUNCTIONS.get(key.name().strip_prefix('f')?.parse::<usize>().ok()?.checked_sub(1)?)?,
        }),
    }
}

extern "C" fn pressed(_: *mut c_void, _: *mut c_void, tell: *mut c_void) -> i32 {
    // SAFETY: it is what the handler was installed with, which outlives the handler.
    let tell = unsafe { &*tell.cast::<Tell>() };
    tell(Ok(None));
    0
}

/// Lets go of the key when it goes.
pub struct Claim {
    key: *mut c_void,
    handler: *mut c_void,
    tell: *mut Tell,
}

impl Claim {
    pub fn new(chord: Chord, tell: Tell) -> Result<Self> {
        let code = chord.key().and_then(code).context("not in the current keyboard layout")?;
        let names = [(Mods::SUPER, 0x100), (Mods::SHIFT, 0x200), (Mods::ALT, 0x800), (Mods::CTRL, 0x1000)];
        let mods = names.iter().filter(|(m, _)| chord.mods().has(*m)).fold(0, |all, (_, mask)| all | mask);
        let mut claim = Self { key: std::ptr::null_mut(), handler: std::ptr::null_mut(), tell: Box::into_raw(Box::new(tell)) };
        let kind = EventType { class: KEYBOARD, kind: PRESSED };
        // SAFETY: this runs on the main thread, where the handler is called as well. What it is
        // called with is freed only after it was removed.
        let taken = unsafe {
            let target = GetApplicationEventTarget();
            InstallEventHandler(target, pressed, 1, &kind, claim.tell.cast(), &mut claim.handler) == 0
                && RegisterEventHotKey(code, mods, KeyId { signature: u32::from_be_bytes(*b"orit"), id: 1 }, target, 0, &mut claim.key) == 0
        };
        if !taken {
            bail!("already used system-wide by another program");
        }
        Ok(claim)
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // SAFETY: each was given by the system, and is let go of once.
        unsafe {
            if !self.key.is_null() {
                UnregisterEventHotKey(self.key);
            }
            if !self.handler.is_null() {
                RemoveEventHandler(self.handler);
            }
            drop(Box::from_raw(self.tell));
        }
    }
}

/// All keys that type, by the numbers the system has for their places.
const TYPING: std::ops::RangeInclusive<u16> = 0..=50;

/// The layout that is chosen now.
struct Layout(Retained<AnyObject>);

impl Layout {
    fn now() -> Option<Self> {
        // SAFETY: what is given belongs to the caller, or is null.
        unsafe { Retained::from_raw(TISCopyCurrentKeyboardLayoutInputSource()) }.map(Self)
    }

    /// What is asked for must be of the type that the key stands for.
    fn property<T: objc2::Message>(&self, key: *const NSString) -> Option<Retained<T>> {
        // SAFETY: the source is alive, and what it gives stays its own, so it is retained.
        unsafe { Retained::retain(TISGetInputSourceProperty(Retained::as_ptr(&self.0).cast_mut(), key).cast()) }
    }

    fn name(&self) -> String {
        // SAFETY: the key is one of the system's, for a string.
        self.property::<NSString>(unsafe { kTISPropertyInputSourceID }).map(|n| n.to_string()).unwrap_or_default()
    }

    fn language(&self) -> String {
        // SAFETY: the key is one of the system's, for a list of strings.
        let all = self.property::<NSArray<NSString>>(unsafe { kTISPropertyInputSourceLanguages });
        all.and_then(|l| l.firstObject()).map(|l| l.to_string()).unwrap_or_default()
    }

    /// What the key at a place gives, alone or with Shift.
    fn typed(&self, data: &NSData, code: u16, shift: bool) -> Option<char> {
        const DOWN: u16 = 0;
        const NO_DEAD_KEYS: u32 = 1;
        let (mut out, mut length, mut dead) = ([0u16; 8], 0, 0);
        // SAFETY: the data is that of the layout, and all else lives through the call.
        let failed = unsafe { UCKeyTranslate(data.as_bytes_unchecked().as_ptr().cast(), code, DOWN, if shift { 2 } else { 0 }, LMGetKbdType().into(), NO_DEAD_KEYS, &mut dead, out.len(), &mut length, out.as_mut_ptr()) } != 0;
        let mut chars = char::decode_utf16(out[..length.min(out.len())].iter().copied());
        if failed { None } else { chars.next()?.ok() }
    }

    fn data(&self) -> Option<Retained<NSData>> {
        // SAFETY: the key is one of the system's, for data.
        self.property(unsafe { kTISPropertyUnicodeKeyLayoutData })
    }

    fn needs_no_option(&self, name: &str) -> bool {
        let Some(data) = self.data() else { return false };
        let typed: Vec<char> = TYPING.flat_map(|code| [false, true].map(|shift| self.typed(&data, code, shift))).flatten().collect();
        needs_no_option(name, &self.language(), &typed)
    }
}

/// What Option is to do to the keys of the window that has the keyboard.
struct Rule {
    window: Weak<Window>,
    keys: OptionKeys,
    /// The keys that run commands of ours with it, which would else begin an accent. Each is
    /// what it gives alone, and whether Shift is held too.
    bound: Vec<(char, bool)>,
    composing: bool,
    /// The last layout asked about, and the answer.
    free: Option<(String, bool)>,
}

impl Rule {
    /// The layout may be another for each key.
    fn settled(&mut self) -> OptionKeys {
        let free = &mut self.free;
        self.keys.settled(|| {
            let Some(layout) = Layout::now() else { return false };
            let name = layout.name();
            if free.as_ref().is_none_or(|f| f.0 != name) {
                *free = Some((name.clone(), layout.needs_no_option(&name)));
            }
            free.as_ref().is_some_and(|f| f.1)
        })
    }

    /// The key that this is if Option is Alt with it. An input method gets it as text, since
    /// it has to end what it was at.
    fn chord(&mut self, code: u16, flags: NSEventModifierFlags) -> Option<(char, bool)> {
        if flags.intersects(NSEventModifierFlags::Control | NSEventModifierFlags::Command) {
            return None;
        }
        let layout = Layout::now()?;
        let key = (layout.typed(&*layout.data()?, code, false)?, flags.contains(NSEventModifierFlags::Shift));
        // Which side it is, is told beside the names that the system has for them.
        let down = |side| flags.0 & side != 0;
        let alt = match self.settled() {
            OptionKeys::Layout | OptionKeys::None => false,
            OptionKeys::Left => down(0x20),
            OptionKeys::Right => down(0x40),
            OptionKeys::Both => true,
        };
        (alt || self.bound.contains(&key)).then_some(key)
    }

    /// The library settles this for a whole window, so it is told anew before each key.
    fn before(&mut self, code: u16, flags: NSEventModifierFlags, pressed: bool) {
        let shift = flags.contains(NSEventModifierFlags::Shift);
        let Some(window) = self.window.upgrade() else { return };
        if self.composing && pressed {
            composing::begin(self.chord(code, flags));
        }
        let bound = || {
            let layout = Layout::now()?;
            let c = layout.typed(&*layout.data()?, code, false)?;
            Some(self.bound.contains(&(c, shift)))
        };
        let alt = if self.composing {
            // An input method that does not see Option forgets what it was at.
            OptionAsAlt::None
        } else if !self.bound.is_empty() && bound() == Some(true) {
            OptionAsAlt::Both
        } else {
            match self.settled() {
                OptionKeys::Layout | OptionKeys::None => OptionAsAlt::None,
                OptionKeys::Left => OptionAsAlt::OnlyLeft,
                OptionKeys::Right => OptionAsAlt::OnlyRight,
                OptionKeys::Both => OptionAsAlt::Both,
            }
        };
        if window.option_as_alt() != alt {
            window.set_option_as_alt(alt);
        }
    }
}

thread_local! {
    /// The system tells of keys on the main thread alone.
    static RULE: RefCell<Option<Rule>> = const { RefCell::new(None) };
}

/// Has Option do this to the keys of a window, from the next one on. `bound` are those that
/// are ours with it whatever it does to others.
pub fn heed_option(window: &Arc<Window>, keys: OptionKeys, bound: Vec<(char, bool)>, composing: bool) {
    RULE.with_borrow_mut(|rule| {
        let free = match rule.take() {
            Some(before) => before.free,
            None => {
                watch_option();
                None
            }
        };
        *rule = Some(Rule { window: Arc::downgrade(window), keys, bound, composing, free });
    });
}

/// Which Option keys are Alt on the layout of this moment.
pub fn option_keys() -> Option<OptionKeys> {
    RULE.with_borrow_mut(|rule| rule.as_mut().map(Rule::settled))
}

/// Sees each key before the window does, for as long as the app runs.
fn watch_option() {
    let seen = |event: NonNull<NSEvent>| {
        // SAFETY: the system gives a live event.
        let (flags, code) = unsafe { (event.as_ref().modifierFlags(), event.as_ref().keyCode()) };
        // SAFETY: as above.
        let pressed = unsafe { event.as_ref().r#type() } == NSEventType::KeyDown;
        if pressed {
            composing::begin(None);
        }
        if flags.contains(NSEventModifierFlags::Option) {
            RULE.with_borrow_mut(|rule| rule.iter_mut().for_each(|r| r.before(code, flags, pressed)));
        }
        event.as_ptr()
    };
    // SAFETY: the handler gives back the event it was given. It is never removed.
    let watch = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown | NSEventMask::KeyUp, &RcBlock::new(seen)) };
    std::mem::forget(watch);
    composing::listen();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_that_is_chosen_can_be_read() {
        let layout = Layout::now().unwrap();
        let data = layout.data().unwrap();
        assert!(layout.name().starts_with("com.apple.keylayout."), "{}", layout.name());
        let typed = |shift| layout.typed(&data, 18, shift).unwrap();
        assert_ne!(typed(false), typed(true));
        println!("{} {} {}", layout.name(), layout.language(), layout.needs_no_option(&layout.name()));
    }
}
