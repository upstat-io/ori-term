//! Another app on this Mac: whose it is, whether it is open, and its way to the Trash, from where
//! the person can put it back.

use objc2_app_kit::NSRunningApplication;
use objc2_foundation::{NSBundle, NSFileManager, NSString, NSURL};
use std::path::{Path, PathBuf};

/// The app that this program runs from.
pub fn own_app() -> PathBuf {
    NSBundle::mainBundle().bundlePath().to_string().into()
}

/// What an app calls itself for the system.
pub fn identifier(app: &Path) -> Option<String> {
    Some(NSBundle::bundleWithPath(&NSString::from_str(app.to_str()?))?.bundleIdentifier()?.to_string())
}

/// Whether the app at this place has windows, or could have some. What it left to keep shells is
/// no app for the system, and runs on wherever its file goes.
pub fn is_open(app: &Path) -> bool {
    let Some(name) = identifier(app) else { return false };
    let all = NSRunningApplication::runningApplicationsWithBundleIdentifier(&NSString::from_str(&name));
    all.iter().filter_map(|one| one.bundleURL()?.path()).any(|path| Path::new(&path.to_string()) == app)
}

/// Says why if the system does not do it.
pub fn trash(app: &Path) -> Result<(), String> {
    let place = NSURL::fileURLWithPath(&NSString::from_str(&app.to_string_lossy()));
    NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&place, None).map_err(|why| why.localizedDescription().to_string())
}
