//! What a program gives away, as a drag of the system.
//!
//! Many programs here look at the files as soon as something is over them, and a target asks for
//! data on the thread of our windows, which must not wait for a program. So all of it is asked
//! for as the drag begins, and the drag goes up once the files are known. What has not come when
//! a target wants it is not there for it, and then the drag counts as cancelled.
//!
//! The system does not say what a target would do, only what was done.

use crate::giving::{Giving, Hears};
use anyhow::{Context, Result, bail};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSBitmapImageRep, NSDeviceRGBColorSpace, NSDragOperation, NSDraggingContext, NSDraggingItem, NSDraggingItemEnumerationOptions, NSDraggingSession, NSDraggingSource, NSEvent, NSEventModifierFlags, NSEventType, NSImage, NSPasteboard, NSPasteboardItem, NSPasteboardItemDataProvider, NSView, NSWorkspace};
use objc2_foundation::{NSArray, NSData, NSDictionary, NSInteger, NSOperationQueue, NSPoint, NSProcessInfo, NSRect, NSSize, NSString, NSURL};
use ori_vt::picture::Pixels;
use ori_vt::terminal::drags::Tell;
use std::cell::{Cell, RefCell};
use std::io::Write;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// The kind of a list of files, which the system takes one by one.
const FILES: &str = "text/uri-list";
const FILE: &str = "public.file-url";
const ADDRESS: &str = "public.url";
/// What is held of one kind, in bytes. A program that has more can give a file.
const MOST: usize = 64 << 20;
/// Of the buttons that are down.
const LEFT: usize = 1;
/// The key that ends a drag.
const ESCAPE: u16 = 53;
/// So far from the pointer, both ways, its picture does not hide what it points at.
const ASIDE: f64 = 8.0;
/// The side of a file's sign where the program has no picture.
const SIGN: f64 = 32.0;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCounterForEventType(state: i32, kind: u32) -> u32;
}

/// How often the left button went down since the person logged in.
fn presses() -> u32 {
    // SAFETY: it takes two numbers, here for the state of the whole session and for that button.
    unsafe { CGEventSourceCounterForEventType(0, 1) }
}

/// What has come of one kind.
#[derive(Default)]
struct Kind {
    data: Vec<u8>,
    whole: bool,
    /// The drag ended before all had come, so what has come is only a part.
    cut: bool,
}

#[derive(Default)]
struct Store(Mutex<Vec<Kind>>);

impl Store {
    fn all(&self) -> MutexGuard<'_, Vec<Kind>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn whole(&self, place: usize) -> Option<Vec<u8>> {
        self.all().get(place).filter(|k| k.whole && !k.data.is_empty()).map(|k| k.data.clone())
    }

    /// Lets go of what has not come. The rest stays for a target that reads after the end.
    fn cut(&self) {
        self.all().iter_mut().filter(|k| !k.whole).for_each(|k| *k = Kind { cut: true, ..Kind::default() });
    }
}

/// The end at which the data of a kind comes in.
struct Mouth {
    store: Arc<Store>,
    place: usize,
    spoiled: bool,
    /// The drag that waits for this kind.
    waits: Option<u64>,
}

impl Write for Mouth {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut all = self.store.all();
        let kind = all.get_mut(self.place).filter(|k| !k.cut && k.data.len() + bytes.len() <= MOST);
        let Some(kind) = kind else {
            self.spoiled = true;
            return Err(std::io::ErrorKind::BrokenPipe.into());
        };
        kind.data.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Drop for Mouth {
    fn drop(&mut self) {
        if let Some(kind) = self.store.all().get_mut(self.place) {
            kind.whole = !self.spoiled && !kind.cut;
            if self.spoiled {
                kind.data = Vec::new();
            }
        }
        if let Some(number) = self.waits {
            goes_up(number);
        }
    }
}

/// Has a drag start on the thread of the windows, from any thread.
fn goes_up(number: u64) {
    let start = RcBlock::new(move || {
        let source = UP.with_borrow(|up| up.iter().find(|s| s.ivars().number == number).cloned());
        source.iter().for_each(|s| s.start());
    });
    // SAFETY: the block has only a number in it.
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&start) };
}

thread_local! {
    /// The system does not hold the source of a drag, so all that go on are kept here.
    static UP: RefCell<Vec<Retained<Source>>> = const { RefCell::new(Vec::new()) };
    static LAST: Cell<u64> = const { Cell::new(0) };
}

struct Course {
    number: u64,
    view: Retained<NSView>,
    giving: Arc<Giving>,
    hears: Hears,
    store: Arc<Store>,
    /// What targets may ask for besides the files, by its name here and its place.
    kinds: Vec<(Retained<NSString>, usize)>,
    files: Option<usize>,
    may: NSDragOperation,
    /// The press that it began with. The person may have let go and pressed something else.
    press: u32,
    shown: Cell<u32>,
    session: RefCell<Option<Retained<NSDraggingSession>>>,
    over: Cell<bool>,
    /// What a target asked for last had not come.
    missed: Cell<bool>,
    /// Nobody can ask for more: something else is on the board.
    finished: Cell<bool>,
}

define_class!(
    // SAFETY: an NSObject may be subclassed freely, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Course]
    struct Source;

    // SAFETY: nothing is asked of it.
    unsafe impl NSObjectProtocol for Source {}

    // SAFETY: the methods have the types that the system gives them.
    unsafe impl NSDraggingSource for Source {
        #[unsafe(method(draggingSession:sourceOperationMaskForDraggingContext:))]
        fn may(&self, _: &NSDraggingSession, _: NSDraggingContext) -> NSDragOperation {
            self.ivars().may
        }

        #[unsafe(method(draggingSession:endedAtPoint:operation:))]
        fn ended(&self, _: &NSDraggingSession, _: NSPoint, done: NSDragOperation) {
            self.ends(done);
        }
    }

    // SAFETY: as above.
    unsafe impl NSPasteboardItemDataProvider for Source {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, _: Option<&NSPasteboard>, item: &NSPasteboardItem, name: &NSString) {
            let of = self.ivars();
            let place = of.kinds.iter().find(|k| k.0.isEqualToString(name)).map(|k| k.1);
            let data = place.and_then(|p| of.store.whole(p));
            of.missed.set(data.is_none());
            if let Some(data) = data {
                item.setData_forType(&NSData::with_bytes(&data), name);
            }
        }

        #[unsafe(method(pasteboardFinishedWithDataProvider:))]
        fn finished(&self, _: &NSPasteboard) {
            self.ivars().finished.set(true);
            if self.ivars().over.get() {
                self.leaves();
            }
        }
    }
);

/// The name that the system has for a kind, or makes up for it.
fn name(kind: &str) -> Option<Retained<NSString>> {
    // Else it would be text of any encoding.
    if kind == "text/plain" || kind.eq_ignore_ascii_case("text/plain;charset=utf-8") {
        return Some(NSString::from_str("public.utf8-plain-text"));
    }
    let types = AnyClass::get(c"UTType")?;
    // SAFETY: the class has the methods with these types since macOS 11, the oldest we run on.
    unsafe {
        let found: Option<Retained<AnyObject>> = msg_send![types, typeWithMIMEType: &*NSString::from_str(kind)];
        msg_send![&*found?, identifier]
    }
}

/// The addresses in a list, without its remarks.
fn listed(list: &[u8]) -> Vec<String> {
    let lines = String::from_utf8_lossy(list);
    lines.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_string).collect()
}

/// What is told in the end. A target that takes files as a move moves them by itself, and may
/// still be at it, so a program that then deletes them would take them from under it. Files are
/// there from the start, whatever else was missing.
fn told(done: NSDragOperation, files: bool, missed: bool) -> Vec<Tell<'static>> {
    if done.is_empty() || (missed && !files) {
        return vec![Tell::Cancelled];
    }
    let how = if done.contains(NSDragOperation::Move) { 2 } else { 1 };
    vec![Tell::Dropped, Tell::Done((!files).then_some(how))]
}

impl Source {
    fn leaves(&self) {
        self.ivars().store.all().clear();
        UP.with_borrow_mut(|up| up.retain(|s| s.ivars().number != self.ivars().number));
    }

    fn ends(&self, done: NSDragOperation) {
        let of = self.ivars();
        if of.over.replace(true) {
            return self.leaves();
        }
        let all = told(done, of.files.is_some(), of.missed.get());
        // Browsers read only after this, in another of their processes.
        if all == [Tell::Cancelled] || of.kinds.is_empty() || of.finished.get() {
            self.leaves();
        } else {
            of.store.cut();
        }
        all.into_iter().for_each(|t| (of.hears)(t));
    }

    fn start(&self) {
        let of = self.ivars();
        if of.over.get() || of.session.borrow().is_some() {
            return;
        }
        if NSEvent::pressedMouseButtons() & LEFT == 0 || presses() != of.press || self.try_start().is_none() {
            self.ends(NSDragOperation::None);
        }
    }

    fn try_start(&self) -> Option<()> {
        let of = self.ivars();
        let window = of.view.window()?;
        let at = window.mouseLocationOutsideOfEventStream();
        let list = of.files.and_then(|f| of.store.whole(f)).map(|l| listed(&l)).unwrap_or_default();
        let mut items = Vec::new();
        for address in &list {
            let url = NSURL::URLWithString(&NSString::from_str(address))?;
            let item = NSPasteboardItem::new();
            item.setString_forType(&NSString::from_str(address), &NSString::from_str(if url.isFileURL() { FILE } else { ADDRESS }));
            items.push(item);
        }
        if items.is_empty() {
            items.push(NSPasteboardItem::new());
        }
        let names: Vec<&NSString> = of.kinds.iter().map(|k| &*k.0).collect();
        if !names.is_empty() {
            items[0].setDataProvider_forTypes(ProtocolObject::from_ref(self), &NSArray::from_slice(&names));
        } else if list.is_empty() {
            return None;
        }
        let first = list.first().and_then(|a| NSURL::URLWithString(&NSString::from_str(a))?.path());
        let (frame, picture) = self.look(first.as_deref());
        let place = |(at, item): (usize, Retained<NSPasteboardItem>)| {
            let item = NSDraggingItem::initWithPasteboardWriter(NSDraggingItem::alloc(), ProtocolObject::from_ref(&*item));
            let contents: Option<&AnyObject> = picture.as_deref().filter(|_| at == 0).map(|p| p as &AnyObject);
            // SAFETY: a picture is what may be shown.
            unsafe { item.setDraggingFrame_contents(frame, contents) };
            item
        };
        let items: Vec<_> = items.into_iter().enumerate().map(place).collect();
        // The one that the button went down with is long gone.
        let now = NSProcessInfo::processInfo().systemUptime();
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            NSEventType::LeftMouseDragged, at, NSEventModifierFlags::empty(), now, window.windowNumber(), None, 0, 1, 1.0,
        )?;
        let session = of.view.beginDraggingSessionWithItems_event_source(&NSArray::from_retained_slice(&items), &event, ProtocolObject::from_ref(self));
        *of.session.borrow_mut() = Some(session);
        // What was on the board before is gone from it.
        UP.with_borrow_mut(|up| up.retain(|s| s.ivars().number == of.number || !s.ivars().over.get()));
        Some(())
    }

    /// The picture, and its place beside the pointer in the view.
    fn look(&self, file: Option<&NSString>) -> (NSRect, Option<Retained<NSImage>>) {
        let of = self.ivars();
        let window = of.view.window();
        let scale = window.as_ref().map_or(1.0, |w| w.backingScaleFactor()).max(1.0);
        let at = window.map_or(NSPoint::ZERO, |w| of.view.convertPoint_fromView(w.mouseLocationOutsideOfEventStream(), None));
        let own = of.giving.picture(of.shown.get()).and_then(|p| drawn(&p, scale));
        let sign = || {
            let sign = NSWorkspace::sharedWorkspace().iconForFile(file?);
            sign.setSize(NSSize::new(SIGN, SIGN));
            Some(sign)
        };
        let picture = own.or_else(sign);
        let size = picture.as_ref().map_or(NSSize::new(1.0, 1.0), |p| p.size());
        let y = if of.view.isFlipped() { at.y + ASIDE } else { at.y - ASIDE - size.height };
        (NSRect::new(NSPoint::new(at.x + ASIDE, y), size), picture)
    }

    fn shows(&self, number: u32) {
        let of = self.ivars();
        of.shown.set(number);
        let session = of.session.borrow();
        let Some(session) = session.as_ref().filter(|_| !of.over.get()) else { return };
        let (frame, picture) = self.look(None);
        let change = |item: NonNull<NSDraggingItem>, at: NSInteger, _: NonNull<Bool>| {
            let contents: Option<&AnyObject> = picture.as_deref().filter(|_| at == 0).map(|p| p as &AnyObject);
            // SAFETY: the item is there while it is told of, and a picture is what may be shown.
            unsafe { item.as_ref().setDraggingFrame_contents(frame, contents) };
        };
        let classes = NSArray::from_slice(&[NSPasteboardItem::class()]);
        // SAFETY: the class can be read from a board, and nothing is searched for.
        unsafe { session.enumerateDraggingItemsWithOptions_forView_classes_searchOptions_usingBlock(NSDraggingItemEnumerationOptions(0), Some(&of.view), &classes, &NSDictionary::new(), &RcBlock::new(change)) };
    }
}

fn drawn(picture: &Pixels, scale: f64) -> Option<Retained<NSImage>> {
    let (width, height) = (picture.width as NSInteger, picture.height as NSInteger);
    // SAFETY: it makes room by itself for the size that it is told here.
    let map = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(), std::ptr::null_mut(), width, height, 8, 4, true, false, NSDeviceRGBColorSpace, width * 4, 32,
        )
    }?;
    let room = NonNull::new(map.bitmapData())?;
    // Its colours are held as they look over black.
    let over_black = picture.data.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2], 255].map(|c| (u16::from(c) * u16::from(p[3]) / 255) as u8));
    // SAFETY: the room is as large as was asked for, and nobody else has it yet.
    let room = unsafe { std::slice::from_raw_parts_mut(room.as_ptr(), picture.width as usize * picture.height as usize * 4) };
    room.iter_mut().zip(over_black).for_each(|(to, from)| *to = from);
    let image = NSImage::initWithSize(NSImage::alloc(), NSSize::new(f64::from(picture.width) / scale, f64::from(picture.height) / scale));
    image.addRepresentation(&map);
    Some(image)
}

/// Ends a drag that is up. The system has no call for that, and asks only once whether a target
/// may take it, so it gets the key by which a person ends one. Once the button is up that key
/// would go to a window instead, and the target finds an empty board.
fn cuts(session: &NSDraggingSession) {
    session.draggingPasteboard().clearContents();
    let Some(main) = MainThreadMarker::new().filter(|_| NSEvent::pressedMouseButtons() & LEFT != 0) else { return };
    let (key, now) = (NSString::from_str("\u{1b}"), NSProcessInfo::processInfo().systemUptime());
    let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        NSEventType::KeyDown, NSPoint::ZERO, NSEventModifierFlags::empty(), now, 0, None, &key, &key, false, ESCAPE,
    );
    event.iter().for_each(|e| NSApplication::sharedApplication(main).postEvent_atStart(e, true));
}

/// Letting go of it ends the drag, wherever it is.
pub struct Gift(Retained<Source>);

impl Gift {
    pub fn is_for(_: &Window) -> bool {
        true
    }

    /// From a window in which a button is held. None if it is not.
    pub fn begin(from: &Window, giving: Arc<Giving>, hears: Hears) -> Result<Option<Self>> {
        let main = MainThreadMarker::new().context("this is not the thread of the windows")?;
        if NSEvent::pressedMouseButtons() & LEFT == 0 {
            return Ok(None);
        }
        let RawWindowHandle::AppKit(handle) = from.window_handle()?.as_raw() else { bail!("the window has no view") };
        // SAFETY: the view is that of the window that is borrowed here, on the main thread.
        let view = unsafe { Retained::retain(handle.ns_view.cast::<NSView>().as_ptr()) }.context("the window has no view")?;
        let (offered, copies, moves) = giving.offer();
        let mine: Vec<(usize, &String)> = offered.iter().enumerate().filter(|(_, k)| giving.hands(k)).collect();
        let files = mine.iter().find(|k| k.1 == FILES).map(|k| k.0);
        let kinds = mine.iter().filter(|k| k.1 != FILES).filter_map(|(place, k)| Some((name(k)?, *place))).collect();
        let mut may = NSDragOperation::empty();
        may.set(NSDragOperation::Copy, copies || !moves);
        may.set(NSDragOperation::Move, moves);
        let store = Arc::new(Store(Mutex::new(offered.iter().map(|_| Kind::default()).collect())));
        let number = LAST.replace(LAST.get() + 1);
        let course = Course { number, view, giving: giving.clone(), hears, store: store.clone(), kinds, files, may, press: presses(), shown: Cell::new(0), session: RefCell::new(None), over: Cell::new(false), missed: Cell::new(false), finished: Cell::new(false) };
        // SAFETY: this is how an NSObject is made.
        let source: Retained<Source> = unsafe { msg_send![super(Source::alloc(main).set_ivars(course)), init] };
        UP.with_borrow_mut(|up| up.push(source.clone()));
        for (place, _) in mine {
            let waits = (files == Some(place)).then_some(number);
            giving.give(place as u32, Box::new(Mouth { store: store.clone(), place, spoiled: false, waits }));
        }
        if files.is_none() {
            goes_up(number);
        }
        Ok(Some(Self(source)))
    }

    /// Has another picture hang at the pointer, or none if there is no such.
    pub fn shows(&self, number: u32) {
        self.0.shows(number);
    }
}

impl Drop for Gift {
    fn drop(&mut self) {
        let of = self.0.ivars();
        // One that is up is kept until the system is through with it.
        if of.over.replace(true) {
            return;
        }
        of.store.all().clear();
        match of.session.borrow().as_ref() {
            Some(session) => cuts(session),
            None => self.0.leaves(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_has_its_addresses_only() {
        assert_eq!(listed(b"# files\r\nfile:///a%20b\r\n\r\nhttps://c.example/\r\n"), ["file:///a%20b", "https://c.example/"]);
        assert!(listed(b"").is_empty());
    }

    #[test]
    fn files_are_never_said_to_be_moved() {
        assert_eq!(told(NSDragOperation::Move, true, false), [Tell::Dropped, Tell::Done(None)]);
        assert_eq!(told(NSDragOperation::Move, false, false), [Tell::Dropped, Tell::Done(Some(2))]);
        assert_eq!(told(NSDragOperation::Copy, false, false), [Tell::Dropped, Tell::Done(Some(1))]);
        assert_eq!(told(NSDragOperation::None, false, false), [Tell::Cancelled]);
        assert_eq!(told(NSDragOperation::Copy, false, true), [Tell::Cancelled], "the target got nothing");
        assert_eq!(told(NSDragOperation::Copy, true, true), [Tell::Dropped, Tell::Done(None)], "the target got the files");
    }

    #[test]
    fn what_is_too_large_is_not_there_at_all() {
        let store = Arc::new(Store(Mutex::new(vec![Kind::default(), Kind::default()])));
        let mouth = |place| Mouth { store: store.clone(), place, spoiled: false, waits: None };
        mouth(0).write_all(b"abc").unwrap();
        let mut large = mouth(1);
        large.write_all(&vec![0; MOST]).unwrap();
        assert!(store.whole(1).is_none(), "it has not ended");
        assert!(large.write_all(b"a").is_err());
        drop(large);
        assert_eq!((store.whole(0), store.whole(1)), (Some(b"abc".to_vec()), None));
    }

    #[test]
    fn after_the_end_there_is_what_was_whole_and_no_part_of_the_rest() {
        let store = Arc::new(Store(Mutex::new(vec![Kind::default(), Kind::default()])));
        let mouth = |place| Mouth { store: store.clone(), place, spoiled: false, waits: None };
        mouth(0).write_all(b"abc").unwrap();
        let mut part = mouth(1);
        part.write_all(b"a").unwrap();
        store.cut();
        assert!(part.write_all(b"b").is_err());
        drop(part);
        drop(mouth(1));
        assert_eq!((store.whole(0), store.whole(1)), (Some(b"abc".to_vec()), None));
    }
}
