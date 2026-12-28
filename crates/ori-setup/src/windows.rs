//! On Windows. The program keeps its place in `%LOCALAPPDATA%\Programs\Ori Term`, as a pin on
//! the taskbar, PATH and the updater of every copy that is out hold that path. That is why the
//! folder has another name than the app. All else that is written lies in the person's own part
//! of the registry and their start menu.

mod registry;
mod screen;
mod shortcut;

use crate::folder::BESIDE;
use crate::pack::Pack;
use crate::place::{self, consoles, exchange};
use crate::{Asked, Result, words};
use screen::Page;
use std::fs::{self, File};
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, HWND_BROADCAST, IsWindowVisible, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
use windows_sys::core::BOOL;

const APP: &str = "ori-term.exe";
const SETUP: &str = "ori-setup.exe";
const FILES: [&str; 3] = [APP, "ori-term.com", SETUP];
/// The licences of what others made. Not one of the files above: a version that came without it
/// can still be gone back to.
const LICENCES: &str = "LICENSES.txt";
/// The name that the app gives itself for notices and the taskbar.
const IDENTITY: &str = "ElucidSoft.OriTerm";
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\OriTerm";
/// The first version whose installer knows the entry in the start menu by the name of today.
const RENAMED: crate::update::Version = [0, 12, 0];
const CLASSES: &str = r"Software\Classes";
/// Folders, the empty space in one, and drives.
const HERE: [&str; 3] = [r"Software\Classes\Directory\shell\OriTerm", r"Software\Classes\Directory\Background\shell\OriTerm", r"Software\Classes\Drive\shell\OriTerm"];

/// As the linker lays it out: its size is first.
#[cfg(all(target_env = "gnu", target_pointer_width = "64"))]
#[repr(C, align(8))]
struct Loading([u32; 40]);

/// Libraries come from the system's folder and no other. This is started in the folder for
/// downloads, where any page can put a file with the name of one. The linker finds this by its
/// name and tells the system, which loads them before any code of ours runs.
#[cfg(all(target_env = "gnu", target_pointer_width = "64"))]
#[used]
// SAFETY: nothing else in the program has this name, which only that linker knows.
#[unsafe(no_mangle)]
static _load_config_used: Loading = {
    let mut fields = [0; 40];
    fields[0] = size_of::<Loading>() as u32;
    // The upper half of this one says where to look.
    fields[19] = LOAD_LIBRARY_SEARCH_SYSTEM32 << 16;
    Loading(fields)
};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct Places {
    root: PathBuf,
    /// The entry in the start menu.
    link: PathBuf,
    /// What that is called for versions before `RENAMED`.
    older_link: PathBuf,
    /// What the app wrote for the person.
    own: [PathBuf; 2],
}

impl Places {
    fn new() -> Result<Self> {
        let set = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_dir()).ok_or(words::NO_HOME);
        let (local, roaming) = (set("LOCALAPPDATA")?, set("APPDATA")?);
        let menu = roaming.join(r"Microsoft\Windows\Start Menu\Programs");
        Ok(Self {
            root: local.join(r"Programs\Ori Term"),
            link: menu.join(concat!(env!("ORI_NAME"), ".lnk")),
            older_link: menu.join("Ori Term.lnk"),
            own: [roaming.join("ori-term"), local.join("ori-term")],
        })
    }

    /// The entry in the start menu for a version, and the one that must not be there beside it.
    /// An older version has the name that its own installer takes away again.
    fn links(&self, version: &str) -> [&Path; 2] {
        let knows = version == env!("CARGO_PKG_VERSION") || crate::update::version(version).is_some_and(|v| v >= RENAMED);
        if knows { [&self.link, &self.older_link] } else { [&self.older_link, &self.link] }
    }

    /// Lets nobody else work here until it is dropped.
    fn lock(&self) -> Result<File> {
        File::options().create(true).append(true).share_mode(0).open(self.root.join(".lock")).map_err(|_| words::BUSY.into())
    }
}

fn told(path: &Path, why: impl std::fmt::Display) -> String {
    format!("{}: {why}", path.display())
}

pub fn start() {
    // SAFETY: no call takes a pointer to read from, and each changes nothing if it fails.
    unsafe {
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        // Whoever started this may have given it a file or a pipe to write to, and the console
        // would take their place.
        let given = [STD_OUTPUT_HANDLE, STD_ERROR_HANDLE].map(|which| (which, GetStdHandle(which)));
        AttachConsole(ATTACH_PARENT_PROCESS);
        for (which, to) in given.into_iter().filter(|(_, to)| !to.is_null() && *to != INVALID_HANDLE_VALUE) {
            SetStdHandle(which, to);
        }
    }
}

pub fn run(asked: &Asked) -> Result<()> {
    let done = Places::new().and_then(|places| if asked.remove { remove(&places, asked) } else { install(&places, asked) });
    if let (Err(why), false) = (&done, asked.quiet) {
        tell(if asked.remove { words::NOT_REMOVED } else { words::NOT_DONE }, why);
    }
    done
}

/// Only the copy that was installed updates itself. One that something else put there is for
/// that to update.
fn ours() -> Result<Places> {
    let places = Places::new()?;
    let root = &places.root;
    let (there, own) = (root.join(SETUP).canonicalize(), std::env::current_exe().and_then(|p| p.canonicalize()));
    if there.is_ok_and(|there| own.is_ok_and(|own| own == there)) { Ok(places) } else { Err(words::NOT_INSTALLED.into()) }
}

/// Exchanges the version in use for the one before it, which stays to come back to.
pub fn back() -> Result<()> {
    let places = ours()?;
    let (root, folder) = (&places.root, places.root.join(BESIDE));
    let (_update, _lock) = (crate::update::hold(&folder)?, places.lock()?);
    let before = exchange::last(root, &FILES).ok_or(words::NO_BEFORE)?;
    let to = place::says(&before.join(APP))?;
    let (here, path) = chosen(root);
    // Copied, as a program that still runs from there keeps its files.
    let fill = |new: &Path| FILES.iter().try_for_each(|name| fs::copy(before.join(name), new.join(name)).map(drop).map_err(|e| told(new, e)));
    let done = put(&places, fill, &to, here, path);
    if done.is_err() {
        exchange::undo(root, &FILES).map_err(|e| told(root, e))?;
    }
    tidy(root);
    done?;
    crate::update::went_back(&folder, &to)
}

pub fn update(itself: bool) -> Result<()> {
    let root = ours()?.root;
    crate::update::run(&root.join(BESIDE), itself, |package, _| crate::update::start(Command::new(package).arg("--quiet")))
}

fn tell(title: &str, text: &str) {
    screen::show(&mut Page { title, text, choices: Vec::new(), careful: false, yes: words::CLOSE, no: None });
}

/// Whether a copy of the app is left, of this version or an older one. After all was deleted
/// that could be, it is one that runs.
fn runs(root: &Path) -> bool {
    let older = fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path());
    older.chain([root.to_path_buf()]).any(|f| f.join(APP).exists())
}

/// Whether the entry in the file manager's menu and the folder in PATH are there.
fn chosen(root: &Path) -> (bool, bool) {
    (registry::read(HERE[0], "").is_some(), registry::on_path(&root.display().to_string()))
}

fn install(places: &Places, asked: &Asked) -> Result<()> {
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut pack = Pack::open(asked.from.as_ref().unwrap_or(&own))?.ok_or(words::NOTHING_PACKED)?;
    let root = places.root.display().to_string();
    let old = registry::read(ENTRY, "DisplayVersion").map(|(v, _)| v);
    // What was chosen before stays so.
    let (had_here, had_path) = chosen(&places.root);
    let mut here = !asked.no_menu && (old.is_none() || had_here);
    let mut path = !asked.no_path && (old.is_none() || had_path);
    let (folder, mut updates) = (places.root.join(BESIDE), None);
    if !asked.quiet {
        let text = format!("{}\n\n{}", words::title(old.as_deref()), words::places(&root));
        let mut page = Page { title: &words::heading(), text: &text, choices: vec![(words::OPEN_HERE_TOO, here), (words::PATH_TOO, path)], careful: false, yes: words::INSTALL, no: Some(words::CANCEL) };
        if !screen::show(&mut page) {
            return Ok(());
        }
        (here, path) = (page.choices[0].1, page.choices[1].1);
        if crate::update::is_open(&folder) {
            let mut page = Page { title: words::UPDATES, text: words::UPDATES_TEXT, choices: Vec::new(), careful: false, yes: words::YES, no: Some(words::NO) };
            updates = Some(screen::show(&mut page));
        }
    }
    if path {
        registry::can_set_path()?;
    }
    let first = !places.root.exists();
    fs::create_dir_all(&places.root).map_err(|e| told(&places.root, e))?;
    let lock = places.lock()?;
    let done = put(places, |new| pack.unpack(new).map(drop), env!("CARGO_PKG_VERSION"), here, path);
    if done.is_err() {
        exchange::undo(&places.root, &FILES).map_err(|e| told(&places.root, e))?;
    }
    tidy(&places.root);
    drop(lock);
    if done.is_err() && first {
        let _ = unlist(places);
        exchange::clear(&places.root, false);
        consoles::clear(&places.root, &[]);
        let _ = fs::remove_file(places.root.join(".lock"));
        let _ = fs::remove_dir(&places.root);
    }
    done?;
    if let Some(yes) = updates {
        crate::update::answer(&folder, yes)?;
    }
    let mut said = words::done("ori-term");
    if !asked.quiet && old.is_some() && has_window(&places.root) {
        said = format!("{}\n\n{said}", words::OPEN_WINDOW);
    }
    println!("{said}");
    if !asked.quiet {
        tell(words::DONE_TITLE, &said);
    }
    Ok(())
}

/// Looks for a window that the person sees, of the app in this folder or in one below it, where the
/// files lie that were put aside while they ran. What keeps shells is the same program, without one.
fn has_window(root: &Path) -> bool {
    struct Search {
        root: PathBuf,
        found: bool,
    }

    /// Goes on to the next window until one is found.
    unsafe extern "system" fn look(window: HWND, search: LPARAM) -> BOOL {
        // SAFETY: it is what `has_window` gave, which waits for the last of these calls.
        let search = unsafe { &mut *(search as *mut Search) };
        // SAFETY: a window that is gone meanwhile is none that shows.
        if unsafe { IsWindowVisible(window) } != 0 && let Some(file) = file_of(window) {
            search.found = file.file_name().is_some_and(|n| n.eq_ignore_ascii_case(APP)) && file.canonicalize().unwrap_or(file).starts_with(&search.root);
        }
        BOOL::from(!search.found)
    }

    let mut search = Search { root: root.canonicalize().unwrap_or_else(|_| root.into()), found: false };
    // SAFETY: the search outlives the call. It says that it failed when it was ended early too.
    unsafe { EnumWindows(Some(look), &raw mut search as LPARAM) };
    search.found
}

/// The program that a window belongs to.
fn file_of(window: HWND) -> Option<PathBuf> {
    let (mut number, mut name, mut length) = (0, vec![0_u16; 32 << 10], 32 << 10);
    // SAFETY: the system writes a number, and at most as many letters as there is room for. What was
    // opened is closed again.
    let done = unsafe {
        GetWindowThreadProcessId(window, &mut number);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, number);
        if process.is_null() {
            return None;
        }
        let done = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut length);
        CloseHandle(process);
        done
    };
    (done != 0).then(|| std::ffi::OsString::from_wide(&name[..length as usize]).into())
}

/// Deletes what neither the version in use nor the one before it needs, nor one that runs.
fn tidy(root: &Path) {
    exchange::clear(root, true);
    consoles::clear(root, &exchange::all(root, APP));
}

/// `fill` writes the files of that version into a folder.
fn put(places: &Places, fill: impl FnOnce(&Path) -> Result<()>, version: &str, here: bool, path: bool) -> Result<()> {
    let root = &places.root;
    // One that broke off earlier.
    exchange::undo(root, &FILES).map_err(|e| told(root, e))?;
    exchange::clear(root, true);
    let new = root.join(format!("{}{}", exchange::NEW, std::process::id()));
    fs::create_dir(&new).map_err(|e| told(&new, e))?;
    fill(&new)?;
    place::starts(&new.join(APP), version)?;
    // First, so that the new one finds it from its first moment on.
    consoles::put(root, &new).map_err(|e| told(root, e))?;
    exchange::swap(root, &new, &FILES).map_err(|e| told(root, e))?;
    list(places, version, here, path)?;
    exchange::keep(root).map_err(|e| told(root, e))?;
    // The app runs without it, so this is no reason to take the new version back.
    let _ = fs::rename(new.join(LICENCES), root.join(LICENCES));
    Ok(())
}

/// Tells the system of the program: start menu, "Installed apps", file manager and PATH.
fn list(places: &Places, version: &str, here: bool, path: bool) -> Result<()> {
    let of = |name: &str| places.root.join(name).display().to_string();
    let (root, app, setup) = (places.root.display().to_string(), of(APP), of(SETUP));
    // A removal that was to go on at the next login would take the new files.
    registry::forget(ONCE, IDENTITY)?;
    let [link, other] = places.links(version);
    shortcut::write(link, &places.root.join(APP))?;
    // Only now, so that the menu has the app at every moment. One that cannot be deleted is no
    // reason to take the new version back, and the next installation tries again.
    let _ = fs::remove_file(other);
    let size: u64 = FILES.iter().filter_map(|f| fs::metadata(places.root.join(f)).ok()).map(|m| m.len()).sum();
    let size = size + consoles::size(&places.root);
    for (name, value) in [("DisplayName", words::NAME), ("DisplayVersion", version), ("Publisher", "Elucid Soft"), ("DisplayIcon", &app), ("InstallLocation", &root), ("UninstallString", &format!("\"{setup}\" --remove")), ("QuietUninstallString", &format!("\"{setup}\" --remove --quiet"))] {
        registry::text(ENTRY, name, value)?;
    }
    for (name, value) in [("EstimatedSize", (size / 1024) as u32), ("NoModify", 1), ("NoRepair", 1)] {
        registry::number(ENTRY, name, value)?;
    }
    for key in HERE {
        if here {
            registry::text(key, "", words::OPEN_HERE)?;
            registry::text(key, "Icon", &app)?;
            // A drive ends with a backslash, which would take the quote after it for a letter.
            registry::text(&format!(r"{key}\command"), "", &format!("\"{app}\" --directory \"%V\\.\""))?;
        } else {
            registry::remove(key)?;
            registry::prune(key, CLASSES);
        }
    }
    if path || registry::on_path(&root) {
        registry::set_path(&root, path)?;
    }
    changed();
    Ok(())
}

/// Takes back all that `list` wrote, and the name that the app gives itself for notices.
fn unlist(places: &Places) -> Result<()> {
    for link in [&places.link, &places.older_link].into_iter().filter(|l| l.exists()) {
        fs::remove_file(link).map_err(|e| told(link, e))?;
    }
    let root = places.root.display().to_string();
    if registry::on_path(&root) {
        registry::set_path(&root, false)?;
    }
    let notices = format!(r"Software\Classes\AppUserModelId\{IDENTITY}");
    for key in HERE.into_iter().chain([&*notices]) {
        registry::remove(key)?;
        registry::prune(key, CLASSES);
    }
    // The system keeps these for whoever has shown a notification, and never takes them away.
    for place in [r"Notifications\Settings", r"PushNotifications\Backup"] {
        let _ = registry::remove(&format!(r"Software\Microsoft\Windows\CurrentVersion\{place}\{IDENTITY}"));
    }
    registry::remove(ENTRY)?;
    changed();
    Ok(())
}

/// Lets programs that are open know: the file manager of the menu, and all of the variables.
fn changed() {
    let what = wide("Environment");
    // SAFETY: the text ends with a zero and outlives the call, which waits a second at most
    // for each window and not at all for one that hangs.
    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, std::ptr::null(), std::ptr::null());
        SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, 0, what.as_ptr() as isize, SMTO_ABORTIFHUNG, 1000, std::ptr::null_mut());
    }
}

const ONCE: &str = r"Software\Microsoft\Windows\CurrentVersion\RunOnce";

fn remove(places: &Places, asked: &Asked) -> Result<()> {
    let root = &places.root;
    if !root.join(SETUP).is_file() {
        return Err(words::NOT_INSTALLED.into());
    }
    let own: Vec<&PathBuf> = places.own.iter().filter(|p| p.exists()).collect();
    let mut settings = asked.settings;
    if !asked.quiet {
        let text = words::removes(&root.display().to_string());
        let choices = if own.is_empty() { Vec::new() } else { vec![(words::REMOVE_SETTINGS_TOO, settings)] };
        let mut page = Page { title: words::REMOVE_TITLE, text: &text, choices, careful: true, yes: words::REMOVE, no: Some(words::CANCEL) };
        if !screen::show(&mut page) {
            return Ok(());
        }
        settings = page.choices.first().is_some_and(|c| c.1);
    }
    let lock = places.lock()?;
    unlist(places)?;
    let mut left = Vec::new();
    for folder in own.into_iter().filter(|_| settings) {
        if let Err(e) = fs::remove_dir_all(folder) {
            left.push(told(folder, e));
        }
    }
    let _ = exchange::undo(root, &FILES);
    exchange::clear(root, false);
    for name in FILES.into_iter().chain([LICENCES]) {
        let _ = fs::remove_file(root.join(name));
    }
    consoles::clear(root, &exchange::all(root, APP));
    drop(lock);
    let open = runs(root) || consoles::are_left(root);
    rest(root, open)?;
    if !left.is_empty() {
        return Err(words::left(&left.join(", ")));
    }
    let said = if open { words::removed_open(&root.display().to_string()) } else { words::REMOVED.into() };
    println!("{said}");
    if !asked.quiet {
        tell(words::REMOVED_TITLE, &said);
    }
    Ok(())
}

/// No program can delete its own file. The system's own shell does it: it waits for a line that
/// never comes, so until this program has ended. What a shell that is still open keeps from
/// being deleted goes at the next login.
fn rest(root: &Path, open: bool) -> Result<()> {
    let shell = PathBuf::from(std::env::var_os("SystemRoot").ok_or(words::NO_HOME)?).join(r"System32\cmd.exe");
    let folder = root.display().to_string();
    if open {
        registry::text(ONCE, IDENTITY, &format!("\"{}\" /d /c rd /s /q \"{folder}\"", shell.display()))?;
    }
    let line = format!("/d /v:off /c \"set /p _= & for /l %i in (1,1,200) do @if exist \"{folder}\\{SETUP}\" (rd /s /q \"{folder}\") 2>nul\"");
    let mut waits = Command::new(shell);
    waits.raw_arg(line).current_dir(std::env::temp_dir()).creation_flags(CREATE_NO_WINDOW);
    let child = waits.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| told(root, e))?;
    // Its end closes with this program, and that is what the other waits for.
    std::mem::forget(child);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_POPUP, WS_VISIBLE};

    /// Says to a copy of this program what it is to show.
    const SHOWS: &str = "ORI_SETUP_TEST_SHOWS";

    /// Stands for the app where it runs, and does nothing among the other tests.
    #[test]
    fn another_process() {
        let Ok(shows) = std::env::var(SHOWS) else { return };
        let (class, seen) = (wide("STATIC"), if shows == "window" { WS_VISIBLE } else { 0 });
        // SAFETY: the texts end with a zero and outlive the call. The window goes with the process.
        let window = unsafe { CreateWindowExW(0, class.as_ptr(), class.as_ptr(), WS_POPUP | seen, 0, 0, 9, 9, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        assert!(!window.is_null());
        println!("\nready");
        let _ = std::io::stdin().read(&mut [0]);
    }

    /// Whether windows show where this runs. What a service starts is in a session without a
    /// desktop that anybody sees, and there no window counts as one that shows.
    fn has_desktop() -> bool {
        const UOI_FLAGS: i32 = 1;
        const WSF_VISIBLE: u32 = 1;

        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetProcessWindowStation() -> *mut std::ffi::c_void;
            fn GetUserObjectInformationW(object: *mut std::ffi::c_void, index: i32, out: *mut u32, length: u32, needed: *mut u32) -> BOOL;
        }

        // Whether it is inherited, one that is reserved, and the flags.
        let mut told = [0_u32; 3];
        // SAFETY: the system writes no more than the length says. The station is the process's own
        // and is not to be closed.
        let done = unsafe { GetUserObjectInformationW(GetProcessWindowStation(), UOI_FLAGS, told.as_mut_ptr(), size_of_val(&told) as u32, std::ptr::null_mut()) };
        assert!(done != 0, "{}", std::io::Error::last_os_error());
        told[2] & WSF_VISIBLE != 0
    }

    #[test]
    fn the_app_has_a_window_only_where_one_shows() {
        let desktop = has_desktop();
        if !desktop {
            println!("no window shows here, so only what must not be found is looked at");
        }
        let root = crate::Trial::new("window");
        let older = root.join("older");
        fs::create_dir_all(&older).unwrap();
        fs::create_dir_all(root.join("beside")).unwrap();
        for (place, name, shows, found) in [(root.join(""), APP, "nothing", false), (root.join(""), SETUP, "window", false), (root.join(""), APP, "window", true), (older, APP, "window", true)] {
            let program = place.join(name);
            fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
            let mut runs = Command::new(&program).args(["--exact", "windows::tests::another_process", "--nocapture"]).env(SHOWS, shows).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let ready = BufReader::new(runs.stdout.take().unwrap()).lines().map_while(std::result::Result::ok).any(|line| line == "ready");
            let (there, beside) = (has_window(&root), has_window(&root.join("beside")));
            // It ends once its input does.
            drop(runs.stdin.take());
            runs.wait().unwrap();
            assert!(ready);
            assert_eq!((there, beside), (found && desktop, false), "{} shows {shows}", program.display());
            assert!(!has_window(&root), "it is closed");
        }
    }

    #[test]
    fn an_older_version_gets_the_entry_that_it_can_take_away() {
        let places = Places { root: "root".into(), link: "new".into(), older_link: "old".into(), own: Default::default() };
        let (new, old) = ([Path::new("new"), Path::new("old")], [Path::new("old"), Path::new("new")]);
        for (version, links) in [(env!("CARGO_PKG_VERSION"), new), ("0.12.0", new), ("1.0.0", new), ("0.11.0", if env!("CARGO_PKG_VERSION") == "0.11.0" { new } else { old }), ("0.9.1", old)] {
            assert_eq!(places.links(version), links, "{version}");
        }
    }
}
