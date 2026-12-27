//! On Windows. The program keeps its place in `%LOCALAPPDATA%\Programs\Ori Term`, as a pin on
//! the taskbar holds that path. All else that is written lies in the person's own part of the
//! registry and their start menu.

mod registry;
mod screen;
mod shortcut;

use crate::folder::BESIDE;
use crate::pack::Pack;
use crate::place::{self, consoles, exchange};
use crate::{Asked, Result, words};
use screen::Page;
use std::fs::{self, File};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify};
use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};

const APP: &str = "ori-term.exe";
const SETUP: &str = "ori-setup.exe";
const FILES: [&str; 3] = [APP, "ori-term.com", SETUP];
/// The licences of what others made. Not one of the files above: a version that came without it
/// can still be gone back to.
const LICENCES: &str = "LICENSES.txt";
/// The name that the app gives itself for notices and the taskbar.
const IDENTITY: &str = "ElucidSoft.OriTerm";
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\OriTerm";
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
    link: PathBuf,
    /// What the app wrote for the person.
    own: [PathBuf; 2],
}

impl Places {
    fn new() -> Result<Self> {
        let set = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_dir()).ok_or(words::NO_HOME);
        let (local, roaming) = (set("LOCALAPPDATA")?, set("APPDATA")?);
        Ok(Self {
            root: local.join(r"Programs\Ori Term"),
            link: roaming.join(r"Microsoft\Windows\Start Menu\Programs\Ori Term.lnk"),
            own: [roaming.join("ori-term"), local.join("ori-term")],
        })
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
    println!("{}", words::done("ori-term"));
    if !asked.quiet {
        tell(words::DONE_TITLE, &words::done("ori-term"));
    }
    Ok(())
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
    shortcut::write(&places.link, &places.root.join(APP))?;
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
    if places.link.exists() {
        fs::remove_file(&places.link).map_err(|e| told(&places.link, e))?;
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
