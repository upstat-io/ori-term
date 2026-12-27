//! What macOS opens with a terminal: files with commands in them, and ssh links. There is no
//! choice of a terminal as such, only of the app for each of these. The bundle's Info.plist
//! names both, or the system would not take us for either.

use crate::system::{News, Tell};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::sel;
use objc2_foundation::{NSArray, NSBundle, NSString, NSURL};
use std::path::PathBuf;
use std::sync::Mutex;

/// What the system calls files that end in `.command` or `.tool`.
const SCRIPT: &str = "com.apple.terminal.shell-script";
const LINK: &str = "ssh";
/// The app that comes with the system, for where none is known.
pub const USUAL: &str = "com.apple.Terminal";

/// Whatever is done with a file: shown, changed or run.
const ALL_ROLES: u32 = u32::MAX;

// The newer way needs macOS 12, and tells of an app by its place instead of its name.
#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C-unwind" {
    fn LSCopyDefaultRoleHandlerForContentType(kind: &NSString, role: u32) -> *mut NSString;
    fn LSSetDefaultRoleHandlerForContentType(kind: &NSString, role: u32, app: &NSString) -> i32;
    fn LSCopyDefaultHandlerForURLScheme(scheme: &NSString) -> *mut NSString;
    fn LSSetDefaultHandlerForURLScheme(scheme: &NSString, app: &NSString) -> i32;
}

/// Our own name for the system, if we run as an app that stays where it is. From the disk image,
/// or the place that the system copies a new app to until it is moved, nobody can write, and what
/// is told of an app there leads nowhere later.
pub fn in_place() -> Option<String> {
    let bundle = NSBundle::mainBundle();
    let place = rustix::fs::statvfs(bundle.bundlePath().to_string()).ok()?;
    if place.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY) {
        return None;
    }
    Some(bundle.bundleIdentifier()?.to_string())
}

/// The app that each is opened with now. The system may give its name in other capitals than ours.
pub fn openers() -> [String; 2] {
    let (script, link) = (NSString::from_str(SCRIPT), NSString::from_str(LINK));
    // SAFETY: a string of either kind is one of the other, and what is copied is ours to let go.
    let found = unsafe { [Retained::from_raw(LSCopyDefaultRoleHandlerForContentType(&script, ALL_ROLES)), Retained::from_raw(LSCopyDefaultHandlerForURLScheme(&link))] };
    found.map(|app| app.map_or(USUAL.into(), |app| app.to_string()))
}

/// Has each opened with an app from now on. The number is what the system says went wrong.
pub fn open_with(apps: &[String; 2]) -> Result<(), i32> {
    let [script, link] = [SCRIPT, LINK].map(NSString::from_str);
    let [first, second] = apps.each_ref().map(|app| NSString::from_str(app));
    // SAFETY: a string of either kind is one of the other, and all live through the calls.
    let said = unsafe { [LSSetDefaultRoleHandlerForContentType(&script, ALL_ROLES, &first), LSSetDefaultHandlerForURLScheme(&link, &second)] };
    said.into_iter().find(|code| *code != 0).map_or(Ok(()), Err)
}

/// What the person opened with us.
#[derive(Debug, Clone, PartialEq)]
pub enum Handed {
    File(PathBuf),
    Link(String),
}

struct Waiting {
    tell: Option<Tell>,
    handed: Vec<Handed>,
    /// Whether there was ever anything.
    any: bool,
}

/// Filled by the system on its own terms, also before there is a window.
static WAITING: Mutex<Waiting> = Mutex::new(Waiting { tell: None, handed: Vec::new(), any: false });

fn waiting() -> std::sync::MutexGuard<'static, Waiting> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// The oldest of them that is one of these.
pub fn handed(is_one: impl Fn(&Handed) -> bool) -> Option<Handed> {
    let handed = &mut waiting().handed;
    handed.iter().position(is_one).map(|at| handed.remove(at))
}

pub fn was_handed() -> bool {
    waiting().any
}

extern "C-unwind" fn open_urls(_: &AnyObject, _: Sel, _: &AnyObject, urls: &NSArray<NSURL>) {
    let read = |url: Retained<NSURL>| if url.isFileURL() { Some(Handed::File(url.path()?.to_string().into())) } else { Some(Handed::Link(url.absoluteString()?.to_string())) };
    let new: Vec<_> = urls.to_vec().into_iter().filter_map(read).collect();
    let mut waiting = waiting();
    waiting.any = true;
    waiting.handed.extend(new);
    if let Some(tell) = &waiting.tell {
        // It fails only if the app is ending.
        tell(News::Handed);
    }
}

/// Teaches the window library's delegate, of this class, to take files and links.
pub fn take(class: &AnyClass, proxy: &Tell) {
    waiting().tell = Some(proxy.clone());
    let method: extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>) = open_urls;
    // SAFETY: the function takes and gives what the types say, and what the system expects under
    // this name. A method that is there already stays.
    unsafe {
        let method = std::mem::transmute::<extern "C-unwind" fn(&AnyObject, Sel, &AnyObject, &NSArray<NSURL>), Imp>(method);
        objc2::ffi::class_addMethod(std::ptr::from_ref(class).cast_mut(), sel!(application:openURLs:), method, c"v@:@@".as_ptr());
    }
}
