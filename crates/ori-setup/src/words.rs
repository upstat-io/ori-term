//! All that a person reads here.

/// The name of the app for texts that `concat!` puts together, which takes no constant.
macro_rules! name {
    () => {
        env!("ORI_NAME")
    };
}

pub const NAME: &str = name!();
pub const BROKEN: &str = "The downloaded file is incomplete or altered. Download it again.";
#[cfg(not(target_os = "macos"))]
pub const NOTHING_PACKED: &str = "This copy of the installer has no app and is only for uninstalling. Download the full installer to install the app.";
#[cfg(not(windows))]
pub const NO_HOME: &str = "HOME does not point to an existing folder. Set HOME to your home folder and run the installer again.";
#[cfg(windows)]
pub const NO_HOME: &str = "Could not find your Windows folders (APPDATA, LOCALAPPDATA), so nothing changed. Check your environment variables and try again.";
pub const BUSY: &str = "Another copy of the installer is already running. Wait for it to finish and try again.";
pub const NOT_INSTALLED: &str = "No installation from this installer was found. If you installed the app another way, remove it there.";
#[cfg(not(target_os = "macos"))]
pub const REMOVED: &str = "Removed. Nothing of the app is left except what you chose to keep.";
#[cfg(not(target_os = "macos"))]
pub const OPEN_WINDOW: &str = "Any open window is still running the previous version. Close and reopen the app to use the new version.";
#[cfg(target_os = "linux")]
pub const STILL_RUNS: &str = "Any open windows and their shells will keep running until you close them.";

pub const NO_KEY: &str = "This copy was built without the public key to verify updates, so it cannot check for them. Update it the way you installed it.";
pub const BROKEN_LIST: &str = concat!("The update list is incomplete, altered, or not signed by ", name!(), ". Nothing was changed. Try again later.");
pub const LATER_LIST: &str = "The update list uses a newer format that this version cannot read. Download the new version from the releases page.";
pub const OLD_LIST: &str = "The update list is older than one seen before and may be holding back updates. Nothing was changed. Try again later.";
pub const NO_PACKAGE: &str = "A new version is available, but there is no download for this operating system or processor. Check the releases page.";
pub const LEFT_ALONE: &str = "The update to the latest version was undone earlier, so it was not installed again.";
pub const NO_BEFORE: &str = "There is no previous version on this computer to restore. Nothing was changed.";
pub const UP_TO_DATE: &str = "You already have the latest version.";

pub fn no_curl(why: &str) -> String {
    format!("Could not start curl to download updates. Check that curl is installed. Error: {why}")
}

pub fn not_fetched(why: &str) -> String {
    format!("Could not download the update. Check your network connection and try again. {why}")
}

pub fn not_updated(why: &str) -> String {
    format!("Could not install the downloaded update. The previous version is still in use. {why}")
}

pub fn updated(version: &str) -> String {
    format!("Version {version} is now installed. It will be used on the next start, and open shells keep running.")
}

pub fn went_back(version: &str) -> String {
    format!("Version {version} has been restored. It takes effect on the next start, and open shells keep running.")
}

pub fn alone(word: &str) -> String {
    format!("{word} cannot be used with other options. Run it by itself.")
}

#[cfg(not(target_os = "macos"))]
pub const UPDATES: &str = "Check for and install updates automatically?";
#[cfg(not(target_os = "macos"))]
pub const UPDATES_TEXT: &str = "Each check requests a file from the GitHub releases page, so GitHub sees your IP address, as with any web page. No information about you or your version is sent.";

#[cfg(target_os = "linux")]
const MORE: &str = concat!("  --replace    Overwrite an existing file from another source instead of stopping\n  --default    Set ", name!(), " as the default terminal for the current desktop\n  --no-default Restore the previous default terminal for the current desktop");
#[cfg(windows)]
const MORE: &str = concat!("  --no-menu    Do not add ", name!(), " to the right-click menu for folders\n  --no-path    Do not add the ", name!(), " folder to PATH");

#[cfg(not(target_os = "macos"))]
pub fn usage() -> String {
    format!(
        "{}\n\n  --quiet      Continue without asking questions, for use in scripts\n  --remove     Remove the app instead of installing it\n  --settings   Delete all settings, plugins, and saved data (only with `--remove`)\n{MORE}\n  --update     Download and install a newer version if one is available\n  --back       Undo the last update and restore the previous version\n  --version    Print the version number in this installer",
        heading()
    )
}

#[cfg(target_os = "macos")]
pub fn usage() -> String {
    format!("{}\n\n  --update     Download and install a newer version if one is available\n  --back       Undo the last update and restore the previous version\n  --version    Print the version number of this program", heading())
}

/// The name with the version, above all else.
pub fn heading() -> String {
    format!("{NAME} {}", env!("CARGO_PKG_VERSION"))
}

pub fn unknown(word: &str) -> String {
    format!("This installer has no {word} option. Use one of the options below.\n\n{}", usage())
}

#[cfg(not(target_os = "macos"))]
pub fn title(old: Option<&str>) -> String {
    let new = env!("CARGO_PKG_VERSION");
    match old {
        None => format!("This will install version {new} for your account only, without administrator rights."),
        Some(old) => format!("This will replace version {old} with {new}. Open shells will keep running."),
    }
}

pub fn does_not_start(why: &str) -> String {
    format!("The new version could not run on this computer: {why}. Updating your system may help. Any previous version stays in use.")
}

#[cfg(not(target_os = "macos"))]
pub fn left(what: &str) -> String {
    format!("The app was removed, but these items could not be deleted. Delete them yourself: {what}")
}

#[cfg(windows)]
mod windows {
    use super::NAME;

    pub const CLOSE: &str = "Close";
    pub const CANCEL: &str = "Cancel";
    pub const YES: &str = "Yes";
    pub const NO: &str = "No";
    pub const INSTALL: &str = "Install";
    pub const REMOVE: &str = "Uninstall";
    pub const OPEN_HERE: &str = concat!("Open in ", name!());
    pub const OPEN_HERE_TOO: &str = concat!("Add ", name!(), " to the right-click menu for folders");
    pub const PATH_TOO: &str = concat!("Add ", name!(), " to PATH so ori-term works in any shell");
    pub const PATH_UNREADABLE: &str = "Windows PATH is not stored as text, so nothing was changed or installed. Fix PATH in Windows, or install without adding to PATH.";
    pub const DONE_TITLE: &str = concat!(name!(), " is installed");
    pub const NOT_DONE: &str = concat!("Could not install ", name!());
    pub const NOT_REMOVED: &str = concat!("Could not uninstall ", name!());
    pub const REMOVE_TITLE: &str = concat!("Uninstall ", name!(), "?");
    pub const REMOVED_TITLE: &str = concat!(name!(), " has been uninstalled");
    pub const REMOVE_SETTINGS_TOO: &str = "Delete all your settings, plugins, and saved data (cannot be undone)";

    pub fn places(root: &str) -> String {
        format!("{NAME} will be installed in {root}. It will appear in the Start menu and \"Installed apps\" in Windows settings.")
    }

    pub fn done(command: &str) -> String {
        format!("{NAME} is in the Start menu. To start it from a shell, run {command}.")
    }

    pub fn removed_open(folder: &str) -> String {
        format!("Open windows and shells keep working until you close them. Windows cannot delete files in use, so the folder {folder} stays on disk until Windows deletes it automatically the next time you sign in.")
    }

    pub fn removes(folder: &str) -> String {
        format!("This will remove {NAME} from {folder}, along with its entries in the Start menu, the folder right-click menu, and PATH.")
    }
}
#[cfg(windows)]
pub use windows::*;

#[cfg(target_os = "macos")]
mod mac {
    use super::NAME;

    pub fn by_hand(remove: bool) -> &'static str {
        if remove {
            concat!("This program does not remove ", name!(), " on macOS. Drag ", name!(), " from the Applications folder to the Trash.")
        } else {
            concat!("This program does not install ", name!(), " on macOS. Drag ", name!(), " into the Applications folder.")
        }
    }

    pub fn two_steps(old: &str, new: &str) -> String {
        format!("This disk requires replacing {NAME} in two steps. If the update is interrupted, the old version is at {old} and the new one is at {new}.")
    }

    pub fn not_writable(path: &str) -> String {
        format!("This account cannot change {path}. Nothing was updated. Move {NAME} to Applications or update from the account that installed it.")
    }
}
#[cfg(target_os = "macos")]
pub use mac::*;

#[cfg(target_os = "linux")]
mod linux {
    use super::NAME;

    pub const NO_FONTS: &str = concat!("Note: fontconfig is not installed. ", name!(), " will use only its built-in font, so characters it lacks, such as Chinese, appear as empty boxes. Install fontconfig or libfontconfig1 to use system fonts.");
    pub const NOT_YOURS: &str = "The home folder belongs to another user, usually because of sudo. Run the installer again without sudo.";
    pub const NOBODY_TO_ASK: &str = "This installer needs a terminal to ask questions. Run it again with `--quiet` to skip them.";
    pub const STOPPED: &str = "Canceled. Nothing was changed.";
    pub const GO_ON: &str = "Continue?";
    pub const REMOVE_SETTINGS: &str = "Delete all your settings, plugins, and saved data too? This cannot be undone.";

    pub const DEFAULT: &str = concat!("Make ", name!(), " your desktop's default terminal?");
    pub const DEFAULT_TEXT: &str = concat!("If yes, command-line programs from the menu open in ", name!(), ", as do terminals from file managers where supported. Switch later in desktop settings or with this installer; saying no still installs ", name!(), ".");
    pub const DEFAULT_BACK: &str = "Restored your desktop's previous default terminal.";
    pub const DEFAULT_NOT_OURS: &str = concat!("Nothing to restore: ", name!(), " is not your desktop's default terminal, so your current choice stays as it is.");
    pub const NO_DESKTOP: &str = concat!("Could not make ", name!(), " the default terminal: no desktop is running, or your desktop does not let programs set it. Nothing changed.");

    pub fn default_set(setup: &str) -> String {
        format!("{NAME} is now your desktop's default terminal. Run `{setup} --no-default` to restore the previous one.")
    }

    pub fn not_set(place: &str) -> String {
        format!("could not update {place}")
    }

    pub fn default_failed(why: &str) -> String {
        format!("Could not change your desktop's default terminal, though everything else succeeded. You can set it in desktop settings. Reason: {why}")
    }

    pub fn program(path: &str) -> String {
        format!("  App files: {path}")
    }

    pub fn command(path: &str) -> String {
        format!("  Command: {path}")
    }

    pub fn menu(path: &str) -> String {
        format!("  Desktop menu, icons, and manual page: {path}")
    }

    pub fn foreign(path: &str) -> String {
        format!("A file at {path} already exists and belongs to something else. Move it, or run again with `--replace`.")
    }

    pub fn not_on_path(folder: &str) -> String {
        format!("Shells do not look in {folder}, so they will not find the command until you add the line below to your shell's startup file. That file was not changed.\n\n  export PATH=\"{folder}:$PATH\"")
    }

    pub fn done(command: &str) -> String {
        format!("Installed. Open it from your desktop menu, or run {command} in a shell.")
    }

    pub fn removes(path: &str) -> String {
        format!("This will remove the app in {path}, its desktop menu entry, and its command.")
    }
}
#[cfg(target_os = "linux")]
pub use linux::*;
