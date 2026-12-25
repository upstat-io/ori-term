//! Looking for a newer version, and fetching it. One small file on the release page says
//! what there is, and nothing of it counts before its signature is found good.

use crate::{Result, keys, place, words};
use minisign_verify::{PublicKey, Signature};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What lies in the folder of the update, beside the app: when the last list was signed that
/// was found good, the keys it named, and what the app has to tell once after an update.
const SEEN: &str = "seen";
const KEYS: &str = "keys";
const TOLD: &str = "news";
/// What the person said when the installer asked, for the app to take over.
#[cfg(not(target_os = "macos"))]
const ASKED: &str = "asked";
/// The version that the person went back from.
const LEFT: &str = "left";

/// The address and the keys are fixed when the program is built. A trial builds one of its own
/// with others; nothing that is set where the program runs can change them.
const OURS: Source = Source {
    from: match option_env!("ORI_UPDATE_FROM") {
        Some(from) => from,
        None => "https://github.com/upstat-io/ori-term/releases/latest/download/",
    },
    keys: keys::KEYS,
};

/// Looks, fetches and installs, without a question. What is fetched and remembered lies in
/// `folder`. `install` puts a package of a version in place, leaves the old one in use if
/// anything fails, and ends no shell. It gets no package that is not as signed. `itself` is
/// for a look that the person did not ask for just now.
pub fn run(folder: &Path, itself: bool, install: impl Fn(&Path, &str) -> Result<()>) -> Result<()> {
    let own = version(env!("CARGO_PKG_VERSION")).ok_or(words::BROKEN_LIST)?;
    if !keys::CAN {
        return Err(words::NO_KEY.into());
    }
    let told = |e: std::io::Error| format!("{}: {e}", folder.display());
    let lock = hold(folder)?;
    // The app reads from it when the last look was, whatever comes of this one.
    lock.set_modified(std::time::SystemTime::now()).map_err(told)?;
    let system = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let Some((news, package)) = look(&OURS, &system, own, folder)? else {
        println!("{}", words::UP_TO_DATE);
        return Ok(());
    };
    let new = news.version.map(|n| n.to_string()).join(".");
    if itself && fs::read_to_string(folder.join(LEFT)).is_ok_and(|left| left == new) {
        println!("{}", words::LEFT_ALONE);
        return Ok(());
    }
    let file = get(&OURS, &package, folder)?;
    let done = install(&file, &new);
    let _ = fs::remove_file(&file);
    done.map_err(|why| words::not_updated(&why))?;
    let lines: String = news.says.iter().map(|l| format!("says {l}\n")).collect();
    let text = format!("from {}\nto {new}\nsecurity {}\n{lines}", env!("CARGO_PKG_VERSION"), if news.security { "yes" } else { "no" });
    place::write(&folder.join(TOLD), text.as_bytes(), false).map_err(told)?;
    let _ = fs::remove_file(folder.join(LEFT));
    println!("{}", words::updated(&new));
    Ok(())
}

/// Lets no other update work here until it is dropped.
pub fn hold(folder: &Path) -> Result<File> {
    let told = |e: std::io::Error| format!("{}: {e}", folder.display());
    fs::create_dir_all(folder).map_err(told)?;
    // Windows locks no file that is open for appending alone.
    let lock = File::options().create(true).truncate(false).write(true).open(folder.join("lock")).map_err(told)?;
    lock.try_lock().map_err(|e| match e {
        fs::TryLockError::WouldBlock => words::BUSY.into(),
        fs::TryLockError::Error(e) => told(e),
    })?;
    Ok(lock)
}

/// After the version `to` took the place of this one. This one would come again within a day
/// if nothing said that the person has left it.
pub fn went_back(folder: &Path, to: &str) -> Result<()> {
    const OWN: &str = env!("CARGO_PKG_VERSION");
    let _ = fs::remove_file(folder.join(TOLD));
    let left = folder.join(LEFT);
    if version(to) < version(OWN) {
        place::write(&left, OWN.as_bytes(), false).map_err(|e| format!("{}: {e}", left.display()))?;
    } else {
        let _ = fs::remove_file(left);
    }
    println!("{}", words::went_back(to));
    Ok(())
}

/// Whether the installer has to ask about updates: only where they can work, and once.
#[cfg(not(target_os = "macos"))]
pub fn is_open(folder: &Path) -> bool {
    keys::CAN && !folder.join(ASKED).exists()
}

#[cfg(not(target_os = "macos"))]
pub fn answer(folder: &Path, yes: bool) -> Result<()> {
    let told = |e: std::io::Error| format!("{}: {e}", folder.display());
    fs::create_dir_all(folder).map_err(told)?;
    place::write(&folder.join(ASKED), if yes { b"yes\n" } else { b"no\n" }, false).map_err(told)
}

/// Starts a package that is an installer, the same that a person would start.
#[cfg(not(target_os = "macos"))]
pub fn start(package: &mut Command) -> Result<()> {
    let done = package.stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).trim().into()) }
}

/// Where a release is, and who has to have signed it.
pub struct Source<'a> {
    /// A folder on a server, with a slash at its end.
    pub from: &'a str,
    /// The public halves of the keys, a line each, as minisign writes them. Any one will do.
    pub keys: &'a str,
}

/// The name of the small file.
pub const NEWS: &str = "ori-term.latest";
/// Nobody can fill the disk with it.
const MOST: u64 = 64 * 1024;
/// More than any package of ours has.
const LARGEST: u64 = 200 * 1024 * 1024;

pub type Version = [u32; 3];

#[derive(Debug, PartialEq)]
pub struct Package {
    pub name: String,
    pub size: u64,
    pub sum: String,
}

/// What the file says to one kind of system.
#[derive(Debug, PartialEq)]
pub struct News {
    pub version: Version,
    /// Seconds since 1970 when it was signed.
    pub signed: u64,
    /// It mends a hole that others could use.
    pub security: bool,
    /// What is new, a line each.
    pub says: Vec<String>,
    /// Keys that count from now on beside those in the program.
    pub keys: Vec<String>,
    /// None if this version is not made for that system.
    pub package: Option<Package>,
}

pub fn version(text: &str) -> Option<Version> {
    let mut parts = text.split('.').map(|p| p.bytes().all(|b| b.is_ascii_digit()).then(|| p.parse().ok())?);
    let version = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(version)
}

/// How a key of the kind that is taken begins: Ed25519. Minisign has another since December
/// 2026, which is too young for programs that cannot take back what they trust.
const KIND: &str = "RW";

/// Reads the file: a signature, and what is signed behind it, from the line on that begins
/// with our name.
pub fn read(whole: &[u8], keys: &str, system: &str) -> Result<News> {
    const BROKEN: &str = words::BROKEN_LIST;
    const BEGINS: &[u8] = b"\nori-term ";
    let end = whole.windows(BEGINS.len()).position(|w| w == BEGINS).ok_or(BROKEN)? + 1;
    let (signature, signed) = whole.split_at(end);
    let signature = std::str::from_utf8(signature).ok().and_then(|s| Signature::decode(s).ok()).ok_or(BROKEN)?;
    // The older kind of signature is not among what we make, so it is not taken either.
    let mut keys = keys.lines().filter(|k| k.starts_with(KIND)).filter_map(|k| PublicKey::from_base64(k.trim()).ok());
    if !keys.any(|key| key.verify(signed, &signature, false).is_ok()) {
        return Err(BROKEN.into());
    }

    let text = std::str::from_utf8(signed).map_err(|_| BROKEN)?;
    let all = |word: &'static str| text.lines().filter_map(move |l| l.strip_prefix(word)?.strip_prefix(' '));
    // A later kind of file has another first line, and may mean other things by its words.
    if text.lines().next() != Some("ori-term 1") {
        return Err(words::LATER_LIST.into());
    }
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_');
    let package = |line: &str| {
        let mut parts = line.split(' ');
        let (size, sum, name) = (parts.next()?.parse().ok()?, parts.next()?, parts.next()?);
        let good = parts.next().is_none() && name.bytes().all(plain) && !name.starts_with(['.', '-']) && size <= LARGEST && sum.len() == 64;
        good.then(|| Package { name: name.into(), size, sum: sum.into() })
    };
    let package = all("file").find_map(|l| l.strip_prefix(system)?.strip_prefix(' ')).map(|l| package(l).ok_or(BROKEN)).transpose()?;
    Ok(News {
        version: all("version").next().and_then(version).ok_or(BROKEN)?,
        signed: all("signed").next().and_then(|s| s.parse().ok()).ok_or(BROKEN)?,
        security: all("security").next() == Some("yes"),
        says: all("says").map(String::from).collect(),
        keys: all("key").filter(|k| k.starts_with(KIND)).map(String::from).collect(),
        package,
    })
}

/// On Windows by its whole path: by the name alone, one that lies beside this program or in
/// the current folder could come first.
#[cfg(windows)]
fn program() -> Command {
    use std::os::windows::process::CommandExt;
    let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut curl = Command::new(system.join(r"System32\curl.exe"));
    curl.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    curl
}

#[cfg(not(windows))]
fn program() -> Command {
    Command::new("curl")
}

/// Has the system's own program for this fetch a file. It says nothing of us or the person:
/// no name of a program, no version, no referrer.
fn fetch(address: &str, to: &Path, most: u64) -> Result<()> {
    // Only a stand-in on this machine may be asked in the clear.
    let how = if address.starts_with("http://127.0.0.1:") { "=http" } else { "=https" };
    let most = most.to_string();
    let mut curl = program();
    // The first word has to be that: settings of the person for curl are for their own use.
    curl.args(["--disable", "--silent", "--show-error", "--fail", "--location", "--max-redirs", "5", "--proto", how, "--proto-redir", how]);
    curl.args(["--user-agent", "", "--connect-timeout", "30", "--speed-limit", "1000", "--speed-time", "60", "--max-filesize", &most, "--output"]);
    curl.arg(to).args(["--", address]).stdin(Stdio::null()).stdout(Stdio::null());
    let done = curl.output().map_err(|e| words::no_curl(&e.to_string()))?;
    if !done.status.success() {
        let said = String::from_utf8_lossy(&done.stderr);
        return Err(words::not_fetched(said.lines().next().unwrap_or_default().trim()));
    }
    Ok(())
}

/// A file as it is, unless it is larger than it may be.
fn within(path: &Path, most: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    File::open(path).and_then(|f| f.take(most + 1).read_to_end(&mut data)).map_err(|e| e.to_string())?;
    if data.len() as u64 > most { Err(words::BROKEN.into()) } else { Ok(data) }
}

/// What there is that is newer than `own`. A list older than the last one that was found good
/// is one that somebody kept, to hold us back.
pub fn look(source: &Source, system: &str, own: Version, folder: &Path) -> Result<Option<(News, Package)>> {
    let file = folder.join(NEWS);
    fetch(&format!("{}{NEWS}", source.from), &file, MOST)?;
    let mut news = read(&within(&file, MOST)?, &format!("{}\n{}", source.keys, learned(folder)), system)?;
    let _ = fs::remove_file(&file);
    let seen = fs::read_to_string(folder.join(SEEN)).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    if news.signed < seen {
        return Err(words::OLD_LIST.into());
    }
    let told = |e: std::io::Error| format!("{}: {e}", folder.display());
    place::write(&folder.join(SEEN), news.signed.to_string().as_bytes(), false).map_err(told)?;
    let keys: String = [env!("CARGO_PKG_VERSION")].into_iter().chain(news.keys.iter().map(String::as_str)).map(|l| format!("{l}\n")).collect();
    place::write(&folder.join(KEYS), keys.as_bytes(), false).map_err(told)?;
    if news.version <= own {
        return Ok(None);
    }
    let package = news.package.take().ok_or(words::NO_PACKAGE)?;
    Ok(Some((news, package)))
}

/// Keys that an earlier list named, so that one which is lost does not end all updates. They
/// count for this version alone: the next has its own, which may leave one out that was stolen.
fn learned(folder: &Path) -> String {
    let text = fs::read_to_string(folder.join(KEYS)).unwrap_or_default();
    text.strip_prefix(concat!(env!("CARGO_PKG_VERSION"), "\n")).unwrap_or_default().into()
}

/// Fetches the package into the folder. If anything about it is not as signed, it is gone.
pub fn get(source: &Source, package: &Package, folder: &Path) -> Result<PathBuf> {
    let file = folder.join(&package.name);
    let got = fetch(&format!("{}{}", source.from, package.name), &file, package.size).and_then(|()| {
        let data = within(&file, package.size)?;
        let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
        if data.len() as u64 != package.size || sum != package.sum { Err(words::BROKEN.into()) } else { Ok(()) }
    });
    got.inspect_err(|_| drop(fs::remove_file(&file)))?;
    Ok(file)
}

#[cfg(test)]
#[path = "../tests/update.rs"]
mod tests;
