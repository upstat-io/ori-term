//! What a window on a Mac has that the window library does not offer: the
//! system's own buttons within our bar, and word of changes to full screen before
//! they are drawn.

use super::menu;
use crate::app::Signal;
use crate::chrome::BAR;
use crate::system::News;
use block2::RcBlock;
use objc2::{AnyThread, ClassType, DefinedClass, class, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, NSObject, Sel, NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSApplication, NSButton, NSColor, NSEvent, NSEventMask, NSEventType, NSScreen, NSTitlebarAccessoryViewController, NSTitlebarSeparatorStyle, NSToolbar, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWindow, NSWindowButton, NSWindowDidExitFullScreenNotification, NSWindowStyleMask,
    NSWindowToolbarStyle, NSWindowWillEnterFullScreenNotification, NSWindowWillExitFullScreenNotification,
};
use objc2_foundation::{NSKeyValueObservingOptions, NSNotification, NSNotificationCenter, NSNotificationName, NSObjectNSKeyValueObserverRegistration, NSPoint, NSRect, NSSize, NSString, NSUserDefaults};
use ori_mux::WindowId;
use ori_render::quad::Rgba;
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::EventLoopProxy;
use winit::monitor::MonitorHandle;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Theme, Window, WindowAttributes};

/// A titled window, so that the system resizes, zooms and animates it, with a
/// title bar that lets ours show through.
pub fn attributes(attributes: WindowAttributes) -> WindowAttributes {
    use winit::platform::macos::WindowAttributesExtMacOS;
    attributes.with_decorations(true).with_titlebar_transparent(true).with_title_hidden(true).with_fullsize_content_view(true)
}

pub struct Frame {
    window: Retained<NSWindow>,
    /// From when the window begins to fill the screen until it begins to leave it.
    full: Rc<Cell<bool>>,
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    presses: Option<Retained<AnyObject>>,
    pressed: Pressed,
    reveal: Retained<Reveal>,
}

/// The press in the window that is still held. Not only one on the title bar moves it: the
/// tabs may be at a side or at the bottom.
type Pressed = Rc<RefCell<Option<Retained<NSEvent>>>>;

const BUTTONS: [NSWindowButton; 3] = [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton];

/// Logical pixels within the window by which the system resizes it.
const EDGE: f64 = 4.0;

/// What a double click on the bar does, which people set for all programs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubleClick {
    Zoom,
    Minimize,
    Nothing,
}

impl Frame {
    pub fn new(handle: &Window, id: WindowId, proxy: &EventLoopProxy<Signal>, ground: Rgba) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let RawWindowHandle::AppKit(view) = handle.window_handle().ok()?.as_raw() else { return None };
        // SAFETY: the view is that of a window that is borrowed here.
        let view = unsafe { view.ns_view.cast::<NSView>().as_ref() };
        let window = view.window()?;
        // Our bar starts moving it by itself, where there is no tab. The system arranges only
        // windows that can be moved, so that is given up only where a tab would move it too.
        if !keep_title_bar(view.class()) {
            window.setMovable(false);
        }
        menu::offer(mtm);
        // Without anything in it, it only makes the title bar as tall as ours,
        // and the system puts its buttons in the middle of that.
        window.setToolbar(Some(&NSToolbar::new(mtm)));
        window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
        window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
        let full = Rc::new(Cell::new(false));
        let pressed = Pressed::default();
        let presses = take_presses(&window, view.retain(), full.clone(), pressed.clone());
        let reveal = Reveal::new(mtm, &window, id, proxy);
        let mut frame = Self { window, full, observers: Vec::new(), presses, pressed, reveal };
        // SAFETY: these are names that the system defines.
        let (enters, leaves, left) = unsafe {
            (NSWindowWillEnterFullScreenNotification, NSWindowWillExitFullScreenNotification, NSWindowDidExitFullScreenNotification)
        };
        for (name, full) in [(enters, true), (leaves, false), (left, false)] {
            frame.on(name, full, id, proxy.clone());
        }
        frame.color(handle, ground);
        Some(frame)
    }

    /// Goes by the colour of our bar. The system's shows where the window grew and
    /// nothing is drawn yet, and its strip that comes with the menu bar in full screen has
    /// only a dark and a light look.
    pub fn color(&self, handle: &Window, ground: Rgba) {
        let [r, g, b, _] = ground.map(|part| f64::from(part) / 255.0);
        // It would cover the desktop where the window lets that through.
        if self.window.isOpaque() {
            self.window.setBackgroundColor(Some(&NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, 1.0)));
        }
        handle.set_theme(Some(if 0.2126 * r + 0.7152 * g + 0.0722 * b < 0.5 { Theme::Dark } else { Theme::Light }));
    }

    /// In full screen the buttons come and go with the menu bar, and an empty
    /// toolbar would stay over ours.
    fn on(&mut self, name: &NSNotificationName, full: bool, id: WindowId, proxy: EventLoopProxy<Signal>) {
        let (window, state, reveal) = (self.window.clone(), self.full.clone(), self.reveal.clone());
        let block = RcBlock::new(move |_: NonNull<NSNotification>| {
            state.set(full);
            if let Some(toolbar) = window.toolbar() {
                toolbar.setVisible(!full);
            }
            reveal.follow(full);
            let _ = proxy.send_event(Signal::System(News::Reframed(id)));
        });
        // SAFETY: without a queue it is called on the thread that posts it, which
        // for windows is this one.
        let observer = unsafe { NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(Some(name), Some(&self.window), None, &block) };
        self.observers.push(observer);
    }

    /// The width at each end of the bar that is not ours.
    pub fn taken(&self) -> (f64, f64) {
        if !self.full.get() {
            return taken(&self.window);
        }
        let watch = self.reveal.ivars();
        let ((left, right), amount) = (watch.room.get(), watch.amount.get());
        ((left * amount).round(), (right * amount).round())
    }

    /// Has the system move the window with the pointer. It wants the press that began this: with
    /// a later movement it follows only for a part of the way, or not at all.
    pub fn drag(&self) {
        // The system may call us back before this returns.
        let press = self.pressed.borrow().clone();
        if let Some(press) = press {
            self.window.performWindowDragWithEvent(&press);
        }
    }

    /// How far the menu bar reaches into the window, in logical pixels.
    pub fn covered(&self) -> f64 {
        self.reveal.ivars().covered.get()
    }

    pub fn double_click(&self) -> DoubleClick {
        let set = NSUserDefaults::standardUserDefaults().stringForKey(&NSString::from_str("AppleActionOnDoubleClick"));
        match set.map(|s| s.to_string()).as_deref() {
            Some("Minimize") => DoubleClick::Minimize,
            Some("None") => DoubleClick::Nothing,
            _ => DoubleClick::Zoom,
        }
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        self.reveal.follow(false);
        if let Some(presses) = &self.presses {
            // SAFETY: it was given out for this.
            unsafe { NSEvent::removeMonitor(presses) };
        }
        for observer in &self.observers {
            // SAFETY: each was given out by the same center.
            unsafe { NSNotificationCenter::defaultCenter().removeObserver(observer.as_ref()) };
        }
    }
}

extern "C-unwind" fn whole(view: &NSView, _: Sel) -> NSRect {
    view.bounds()
}

/// The system moves a window by its title bar before the app hears of the press, also
/// where a view lies over that. It leaves out what views claim under this name. No document
/// tells of it, but browsers with tabs up there rely on it.
///
/// Has the views of a class claim all of themselves, and says whether the system will heed it.
fn keep_title_bar(class: &AnyClass) -> bool {
    let name = sel!(_opaqueRectForWindowMoveWhenInTitlebar);
    // Where its own views do not know the name any more, nobody asks for it.
    if NSView::class().instance_method(name).is_none() {
        return false;
    }
    let method: extern "C-unwind" fn(&NSView, Sel) -> NSRect = whole;
    // SAFETY: the function takes and gives what the types say, and what the system
    // expects under this name.
    let method = unsafe { std::mem::transmute::<extern "C-unwind" fn(&NSView, Sel) -> NSRect, Imp>(method) };
    // SAFETY: as above. A class that has it from an earlier window stays as it is.
    unsafe { objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), name, method, c"{CGRect={CGPoint=dd}{CGSize=dd}}@:".as_ptr()) };
    class.instance_method(name).is_some_and(|m| std::ptr::fn_addr_eq(m.implementation(), method))
}

/// The empty toolbar takes every press over our bar for the start of moving the
/// window, and keeps what follows. So presses there go to our view directly, with all
/// that comes until the button is let go. Those on the system's buttons and on the
/// edge, by which the window is resized, stay with the system.
fn take_presses(window: &Retained<NSWindow>, view: Retained<NSView>, full: Rc<Cell<bool>>, pressed: Pressed) -> Option<Retained<AnyObject>> {
    let (window, held) = (window.clone(), Cell::new(false));
    let handle = move |event: NonNull<NSEvent>| -> *mut NSEvent {
        // SAFETY: the system lends the event for the length of this call.
        let given = unsafe { event.as_ref() };
        let ours = given.windowNumber() == window.windowNumber();
        match given.r#type() {
            NSEventType::LeftMouseDown if ours => drop(pressed.replace(Some(given.retain()))),
            NSEventType::LeftMouseUp => drop(pressed.take()),
            _ => {}
        }
        match given.r#type() {
            NSEventType::LeftMouseDown => {
                let (at, size) = (given.locationInWindow(), window.frame().size);
                let (left, right) = taken(&window);
                let over = (size.height - BAR..size.height - EDGE).contains(&at.y) && (left.max(EDGE)..size.width - right.max(EDGE)).contains(&at.x);
                // In full screen there is no toolbar.
                held.set(ours && over && !full.get());
                if !held.get() {
                    return event.as_ptr();
                }
                if !window.isKeyWindow() {
                    window.makeKeyAndOrderFront(None);
                }
                view.mouseDown(given);
            }
            NSEventType::LeftMouseDragged if held.get() => view.mouseDragged(given),
            NSEventType::LeftMouseUp if held.replace(false) => view.mouseUp(given),
            _ => return event.as_ptr(),
        }
        std::ptr::null_mut()
    };
    let mask = NSEventMask::LeftMouseDown | NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp;
    // SAFETY: what it returns is the event it was given, or nothing.
    unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &RcBlock::new(handle)) }
}

define_class!(
    // SAFETY: an NSObject may be subclassed freely, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = EventLoopProxy<Signal>]
    struct Shade;

    impl Shade {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(&self, _: Option<&NSString>, _: Option<&AnyObject>, _: Option<&AnyObject>, _: *mut c_void) {
            let _ = self.ivars().send_event(Signal::System(News::Turned));
        }
    }
);

/// Tells when the system turns light or dark. The windows do not hear of it, since their
/// own look is set to that of our colours.
pub fn watch_shade(proxy: &EventLoopProxy<Signal>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let this = Shade::alloc(mtm).set_ivars(proxy.clone());
    // SAFETY: this is how an NSObject is made.
    let this: Retained<Shade> = unsafe { msg_send![super(this), init] };
    let key = NSString::from_str("effectiveAppearance");
    // SAFETY: the application has the key, and the observer is never freed.
    unsafe { NSApplication::sharedApplication(mtm).addObserver_forKeyPath_options_context(&this, &key, NSKeyValueObservingOptions::New, std::ptr::null_mut()) };
    // It is for as long as the app runs.
    std::mem::forget(this);
}

thread_local! {
    static QUITS: RefCell<Option<EventLoopProxy<Signal>>> = const { RefCell::new(None) };
}

/// Why an app is asked to quit by the system, if it is: `why?` in its events.
const REASON: u32 = u32::from_be_bytes(*b"why?");

/// Whether the app may end now. The menu, its keys and the Dock come here, and are told
/// no, for the app ends by its own command, which may ask the person first. Who logs out
/// or turns the machine off has said so to the system, and is not held up.
extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
    // SAFETY: the methods exist with these types since the first systems, and give
    // nothing where there is nothing.
    let reason: Option<Retained<AnyObject>> = unsafe {
        let events: Retained<AnyObject> = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
        let event: Option<Retained<AnyObject>> = msg_send![&events, currentAppleEvent];
        event.and_then(|event| msg_send![&event, attributeDescriptorForKeyword: REASON])
    };
    let told = reason.is_none() && QUITS.with_borrow(|q| q.as_ref().is_some_and(|q| q.send_event(Signal::System(News::Quit)).is_ok()));
    usize::from(!told)
}

/// Brings every way to quit to our own command. The window library's delegate says
/// nothing on this, so it is taught to.
pub fn watch_quitting(proxy: &EventLoopProxy<Signal>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    let Some(delegate) = app.delegate() else { return };
    QUITS.set(Some(proxy.clone()));
    let object: &AnyObject = (*delegate).as_ref();
    let method: extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize = should_terminate;
    // SAFETY: the function takes and gives what the types say, and what the system
    // expects under this name. A method that is there already stays.
    unsafe {
        let method = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize, Imp>(method);
        objc2::ffi::class_addMethod(std::ptr::from_ref(object.class()).cast_mut(), sel!(applicationShouldTerminate:), method, c"Q@:@".as_ptr());
    }
    // The system looks at what a delegate answers to when it is set.
    app.setDelegate(None);
    app.setDelegate(Some(&delegate));
}

/// Brings a window before the person from the Dock, from behind other programs and out of an
/// app that is hidden. The window library leaves it where it is in the first and the last case.
pub fn call_up(window: &Window) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = NSApplication::sharedApplication(mtm);
    app.unhide(None);
    // What came instead asks the program in front for leave, which knows nothing of us.
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    window.set_minimized(false);
    window.set_visible(true);
}

/// The system says nowhere in public how far the menu bar has come into a window
/// that fills the screen. Its title bar accessories know it, and browsers read it
/// there too. Where that is missing the menu bar covers our bar while it is out.
const AMOUNT: &str = "revealAmount";

pub struct Watch {
    window: Retained<NSWindow>,
    accessory: Retained<NSTitlebarAccessoryViewController>,
    follows: Cell<bool>,
    /// From 0 to 1, how far the menu bar is out.
    amount: Cell<f64>,
    covered: Cell<f64>,
    /// The room the buttons take in a window, and those that stand in for them.
    room: Cell<(f64, f64)>,
    buttons: RefCell<Option<Retained<Buttons>>>,
    /// The system's own. While others are in the window, it gives out those.
    close: Option<Retained<NSButton>>,
    /// What the system draws of its title bar.
    strip: RefCell<Option<Retained<NSView>>>,
    id: WindowId,
    proxy: EventLoopProxy<Signal>,
}

define_class!(
    // SAFETY: an NSObject may be subclassed freely, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Watch]
    struct Reveal;

    impl Reveal {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(&self, _: Option<&NSString>, _: Option<&AnyObject>, _: Option<&AnyObject>, _: *mut c_void) {
            self.read();
        }
    }
);

impl Reveal {
    fn new(mtm: MainThreadMarker, window: &Retained<NSWindow>, id: WindowId, proxy: &EventLoopProxy<Signal>) -> Retained<Self> {
        let accessory = NSTitlebarAccessoryViewController::new(mtm);
        accessory.setView(&NSView::new(mtm));
        accessory.setHidden(true);
        let watch = Watch { window: window.clone(), accessory, follows: Cell::new(false), amount: Cell::new(0.0), covered: Cell::new(0.0), room: Cell::default(), buttons: RefCell::default(), close: window.standardWindowButton(NSWindowButton::CloseButton), strip: RefCell::default(), id, proxy: proxy.clone() };
        let this = Self::alloc(mtm).set_ivars(watch);
        // SAFETY: this is how an NSObject is made.
        unsafe { msg_send![super(this), init] }
    }

    /// Follows the menu bar in full screen only: elsewhere the accessory would
    /// change the title bar.
    fn follow(&self, follow: bool) {
        let watch = self.ivars();
        if watch.follows.replace(follow) == follow || !watch.accessory.respondsToSelector(sel!(revealAmount)) {
            return;
        }
        let key = NSString::from_str(AMOUNT);
        if follow {
            watch.room.set(taken(&watch.window));
            watch.buttons.replace(Some(Buttons::new(self.mtm(), &watch.window)));
            watch.window.addTitlebarAccessoryViewController(&watch.accessory);
            // SAFETY: the accessory has the key, and the observer leaves before
            // either is gone.
            unsafe { watch.accessory.addObserver_forKeyPath_options_context(self, &key, NSKeyValueObservingOptions::New, std::ptr::null_mut()) };
        } else {
            // SAFETY: it was added above.
            unsafe { watch.accessory.removeObserver_forKeyPath(self, &key) };
            watch.accessory.removeFromParentViewController();
            watch.amount.set(0.0);
            watch.covered.set(0.0);
            if let Some(strip) = watch.strip.take() {
                strip.setHidden(false);
                if let Some(overlay) = strip.window() {
                    overlay.setIgnoresMouseEvents(false);
                }
            }
            if let Some(buttons) = watch.buttons.take() {
                buttons.removeFromSuperview();
            }
        }
    }

    fn read(&self) {
        let watch = self.ivars();
        // SAFETY: it was asked whether it has this, which is a CGFloat.
        let amount: f64 = unsafe { msg_send![&*watch.accessory, revealAmount] };
        let amount = amount.clamp(0.0, 1.0);
        if watch.amount.replace(amount) == amount {
            return;
        }
        watch.covered.set((amount * self.menu()).round());
        self.clear();
        let _ = watch.proxy.send_event(Signal::System(News::Reframed(watch.id)));
    }

    /// In full screen the system's title bar is in a window of its own, which comes
    /// with the menu bar and would be a second bar above ours. It is not shown, and
    /// buttons like its own come within our bar.
    fn clear(&self) {
        let watch = self.ivars();
        // The system may give the window other buttons than those that were asked for at first, and
        // only what is ours is sure to be where the title bar is now.
        let overlay = [watch.accessory.view().window(), watch.close.as_ref().and_then(|b| b.window())];
        if let Some(overlay) = overlay.into_iter().flatten().find(|w| w.windowNumber() != watch.window.windowNumber()) {
            // It lies over our bar, and would take the presses that are meant for that.
            overlay.setIgnoresMouseEvents(true);
            if let Some(strip) = overlay.contentView() {
                strip.setHidden(true);
                watch.strip.replace(Some(strip));
            }
        }
        if let Some(buttons) = &*watch.buttons.borrow() {
            let ((left, right), size) = (watch.room.get(), watch.window.frame().size);
            // They slide in from the side, as the tabs make room.
            let (width, away) = (left.max(right), 1.0 - watch.amount.get());
            let x = if right > 0.0 { size.width - width * (1.0 - away) } else { -width * away };
            // Our view counts from the top.
            buttons.setFrame(NSRect::new(NSPoint::new(x.round(), watch.covered.get()), NSSize::new(width, BAR)));
            buttons.setHidden(watch.amount.get() == 0.0);
            buttons.look();
        }
    }

    /// What the menu bar covers of the window. It has a place of its own beside a
    /// camera, and above the window where people keep it in view.
    fn menu(&self) -> f64 {
        let window = &self.ivars().window;
        let Some(screen) = window.screen() else { return 0.0 };
        let (frame, whole) = (window.frame(), screen.frame());
        let below = whole.origin.y + whole.size.height - frame.origin.y - frame.size.height;
        if below > 0.0 || screen.safeAreaInsets().top > 0.0 {
            return 0.0;
        }
        NSApplication::sharedApplication(self.mtm()).mainMenu().map_or(0.0, |menu| menu.menuBarHeight())
    }
}

/// The system's buttons within our bar in full screen.
struct Group {
    hovered: Cell<bool>,
    /// From the first to the last of them.
    extent: Cell<(f64, f64)>,
}

define_class!(
    // SAFETY: an NSView may be subclassed, and this has no Drop.
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[ivars = Group]
    struct Buttons;

    impl Buttons {
        /// Each button asks what it is in whether to show its symbol, which all do
        /// when the pointer is on one of them.
        #[unsafe(method(_mouseInGroup:))]
        fn in_group(&self, _: Option<&AnyObject>) -> bool {
            self.ivars().hovered.get()
        }

        #[unsafe(method(mouseEntered:))]
        fn entered(&self, _: &NSEvent) {
            self.hover(true);
        }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, _: &NSEvent) {
            self.hover(false);
        }
    }
);

impl Buttons {
    fn new(mtm: MainThreadMarker, window: &NSWindow) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Group { hovered: Cell::new(false), extent: Cell::default() });
        // SAFETY: this is how an NSView is made.
        let this: Retained<Self> = unsafe { msg_send![super(this), init] };
        this.setHidden(true);
        let (width, (_, right)) = (window.frame().size.width, taken(window));
        let (mut from, mut to) = (f64::MAX, f64::MIN);
        for kind in BUTTONS {
            let Some(theirs) = window.standardWindowButton(kind) else { continue };
            let Some(button) = NSWindow::standardWindowButton_forStyleMask(kind, window.styleMask(), mtm) else { continue };
            let place = theirs.convertRect_toView(theirs.bounds(), None);
            let x = if right > 0.0 { place.origin.x - (width - right) } else { place.origin.x };
            button.setFrameOrigin(NSPoint::new(x, (BAR - button.frame().size.height) / 2.0));
            // A window that fills the screen cannot be minimized.
            button.setEnabled(kind != NSWindowButton::MiniaturizeButton);
            // A button made this way has no target, and reaches our window only where the system
            // passes on what it does. So it is told.
            let action = if kind == NSWindowButton::CloseButton { sel!(performClose:) } else { sel!(toggleFullScreen:) };
            // SAFETY: a window has both methods, and it outlives the buttons in it.
            unsafe {
                button.setTarget(Some(window));
                button.setAction(Some(action));
            }
            this.addSubview(&button);
            let frame = button.frame();
            (from, to) = (from.min(frame.origin.x), to.max(frame.origin.x + frame.size.width));
        }
        if from < to {
            this.ivars().extent.set((from, to));
            let around = NSRect::new(NSPoint::new(from, 0.0), NSSize::new(to - from, BAR));
            let options = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveAlways;
            // SAFETY: the area goes with the view, which is what it tells.
            let area = unsafe { NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), around, options, Some(&this), None) };
            this.addTrackingArea(&area);
        }
        this.setWantsLayer(true);
        if let Some(view) = window.contentView() {
            view.addSubview(&this);
        }
        // Over what we draw, whenever that began.
        if let Some(layer) = this.layer() {
            layer.setZPosition(1.0);
        }
        this
    }

    /// Nobody tells of a pointer that they moved to or away from.
    fn look(&self) {
        let Some(window) = self.window() else { return };
        let (at, (from, to)) = (self.convertPoint_fromView(window.mouseLocationOutsideOfEventStream(), None), self.ivars().extent.get());
        self.hover(!self.isHidden() && (from..to).contains(&at.x) && (0.0..BAR).contains(&at.y));
    }

    fn hover(&self, on: bool) {
        if self.ivars().hovered.replace(on) == on {
            return;
        }
        for button in self.subviews().to_vec() {
            button.setNeedsDisplay(true);
        }
    }
}

/// The width at each end of the bar that belongs to the system's buttons, in logical
/// pixels.
fn taken(window: &NSWindow) -> (f64, f64) {
    if !window.styleMask().contains(NSWindowStyleMask::Titled) {
        return (0.0, 0.0);
    }
    let place = |button| window.standardWindowButton(button).filter(|b| !b.isHidden()).map(|b| b.convertRect_toView(b.bounds(), None));
    let (Some(close), Some(zoom)) = (place(NSWindowButton::CloseButton), place(NSWindowButton::ZoomButton)) else { return (0.0, 0.0) };
    let (from, to) = (close.origin.x.min(zoom.origin.x), (close.origin.x + close.size.width).max(zoom.origin.x + zoom.size.width));
    let width = window.frame().size.width;
    // They are on the right where people read from there.
    if from + to < width { (from + to, 0.0) } else { (0.0, 2.0 * width - from - to) }
}

/// The part of a screen that the menu bar and the Dock leave free.
pub fn free(screen: &MonitorHandle) -> (PhysicalPosition<f64>, PhysicalSize<f64>) {
    use winit::platform::macos::MonitorHandleExtMacOS;
    let (corner, size, scale) = (screen.position().cast::<f64>(), screen.size().cast::<f64>(), screen.scale_factor());
    // SAFETY: the system keeps the objects of its screens, and this is one of them.
    let Some(own) = screen.ns_screen().and_then(|s| unsafe { Retained::retain(s.cast::<NSScreen>()) }) else { return (corner, size) };
    let (whole, free) = (own.frame(), own.visibleFrame());
    // Heights are counted from the bottom.
    let above = whole.origin.y + whole.size.height - free.origin.y - free.size.height;
    let corner = PhysicalPosition::new(corner.x + (free.origin.x - whole.origin.x) * scale, corner.y + above * scale);
    (corner, PhysicalSize::new(free.size.width * scale, free.size.height * scale))
}

/// Where the pointer is on the desktop.
pub fn pointer() -> Option<PhysicalPosition<i32>> {
    // The system may change its own list, which ends the app if that is being walked through.
    let screens = NSScreen::screens(MainThreadMarker::new()?).to_vec();
    // Heights are counted from the bottom of the first screen.
    let NSRect { size, .. } = screens.first()?.frame();
    let at = NSEvent::mouseLocation();
    let holds = |s: &NSScreen| {
        let f = s.frame();
        (f.origin.x..=f.origin.x + f.size.width).contains(&at.x) && (f.origin.y..=f.origin.y + f.size.height).contains(&at.y)
    };
    let scale = screens.iter().find(|s| holds(s)).map_or(1.0, |s| s.backingScaleFactor());
    Some(PhysicalPosition::new((at.x * scale) as i32, ((size.height - at.y) * scale) as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    define_class!(
        // SAFETY: an NSView may be subclassed, and this has no Drop.
        #[unsafe(super(NSView))]
        #[thread_kind = MainThreadOnly]
        struct Plain;
    );

    fn claimed(view: &NSView) -> NSRect {
        // SAFETY: the system's views have the method, and it gives a rectangle.
        unsafe { msg_send![view, _opaqueRectForWindowMoveWhenInTitlebar] }
    }

    #[test]
    fn a_view_claims_all_of_the_title_bar_for_every_window() {
        // SAFETY: the views are in no window, and nothing else knows them.
        let mtm = unsafe { MainThreadMarker::new_unchecked() };
        let place = NSRect::new(NSPoint::new(3.0, 4.0), NSSize::new(200.0, 100.0));
        // SAFETY: this is how an NSView is made.
        let view: Retained<Plain> = unsafe { msg_send![Plain::alloc(mtm), initWithFrame: place] };
        assert_ne!(claimed(&view), view.bounds(), "the system claims it by itself");
        for _ in 0..2 {
            assert!(keep_title_bar(Plain::class()), "the system knows the name no more");
            assert_eq!(claimed(&view), NSRect::new(NSPoint::ZERO, place.size));
        }
        let other = NSView::initWithFrame(NSView::alloc(mtm), place);
        assert_ne!(claimed(&other), other.bounds(), "views of the system's were changed too");
    }
}
