//! The Window menu, which the window library's menu bar lacks. The system adds to it what it
//! offers for arranging windows, and a list of them.

use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSApplication, NSMenu, NSMenuItem};
use objc2_foundation::NSString;

/// Adds it to the menu bar, which is there from when the app runs, if it is not in it yet.
pub fn offer(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    let (None, Some(bar)) = (app.windowsMenu(), app.mainMenu()) else { return };
    let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("Window"));
    let none = NSString::new();
    for (title, action) in [("Minimize", sel!(performMiniaturize:)), ("Zoom", sel!(performZoom:))] {
        // SAFETY: every window has both methods. Without a target they go to the one in use.
        unsafe { menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(title), Some(action), &none) };
    }
    let item = NSMenuItem::new(mtm);
    item.setSubmenu(Some(&menu));
    bar.addItem(&item);
    app.setWindowsMenu(Some(&menu));
}
