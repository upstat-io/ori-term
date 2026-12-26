//! The entry of the Finder's Services menu that opens a window at a folder. The bundle's
//! Info.plist names it with the method below, and the system starts the app for it if need be.

use crate::app::Signal;
use crate::system::News;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSApplication, NSPasteboard};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSNotificationQueue, NSPostingStyle, NSString, NSURL};
use winit::event_loop::EventLoopProxy;

define_class!(
    // SAFETY: an NSObject may be subclassed freely, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = EventLoopProxy<Signal>]
    struct Provider;

    impl Provider {
        #[unsafe(method(openHere:userData:error:))]
        fn open_here(&self, board: &NSPasteboard, _: Option<&NSString>, _: *mut *mut NSString) {
            for folder in folders(board) {
                // It fails only if the app is ending.
                let _ = self.ivars().send_event(Signal::System(News::Open(folder)));
            }
        }

        #[unsafe(method(atRest:))]
        fn at_rest(&self, _: &NSNotification) {
            let this: &AnyObject = self;
            // SAFETY: the provider has the method that the Info.plist names, and is never freed.
            unsafe { NSApplication::sharedApplication(self.mtm()).setServicesProvider(Some(this)) };
            // SAFETY: it is taken off a list, and what the list is of is alive.
            unsafe { NSNotificationCenter::defaultCenter().removeObserver(this) };
        }
    }
);

/// The paths of what was chosen.
fn folders(board: &NSPasteboard) -> Vec<String> {
    let kind = NSString::from_str("public.file-url");
    // The system may change its own list, which ends the app if that is being walked through.
    let items = board.pasteboardItems().map(|all| all.to_vec()).unwrap_or_default();
    let paths = items.iter().filter_map(|item| {
        let url = NSURL::URLWithString(&*item.stringForType(&kind)?)?;
        Some(url.path()?.to_string())
    });
    paths.collect()
}

/// What is posted once the app has nothing else to do.
const REST: &str = "OriTermAtRest";

/// Tells the system who answers to the entry, once the app is at rest: that takes a while, and
/// would hold up the first window. Where the system has started the app for the entry, it waits
/// for this.
pub fn offer(proxy: &EventLoopProxy<Signal>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let this = Provider::alloc(mtm).set_ivars(proxy.clone());
    // SAFETY: this is how an NSObject is made.
    let this: Retained<Provider> = unsafe { msg_send![super(this), init] };
    let rest = NSString::from_str(REST);
    // SAFETY: it has the method, which takes a notification, and is never freed.
    unsafe { NSNotificationCenter::defaultCenter().addObserver_selector_name_object(&this, sel!(atRest:), Some(&rest), None) };
    // SAFETY: it is about nothing, so there is no object of a wrong kind.
    let notification = unsafe { NSNotification::notificationWithName_object(&rest, None) };
    NSNotificationQueue::defaultQueue().enqueueNotification_postingStyle(&notification, NSPostingStyle::PostWhenIdle);
    std::mem::forget(this);
}
