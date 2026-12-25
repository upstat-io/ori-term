//! On a Mac, where a person puts the app in place by dragging it, and takes it away the same
//! way. So this only brings a copy up to date. It lies in the bundle, beside the app.

use crate::{Result, place, words};
use std::ffi::CString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const BUNDLE: &str = "Ori Term.app";
const PROGRAM: &str = "Contents/MacOS/ori-term";
/// The version before, in the folder of the update.
const BEFORE: &str = "before";
const NEW: &str = "new";

fn told(path: &Path, why: impl std::fmt::Display) -> String {
    format!("{}: {why}", path.display())
}

/// The bundle that this program lies in, and the folder of its updates.
fn ours() -> Result<(PathBuf, PathBuf)> {
    let own = std::env::current_exe().and_then(fs::canonicalize).map_err(|e| e.to_string())?;
    let bundle = bundle(&own).ok_or(words::NOT_INSTALLED)?;
    if !replaceable(bundle) {
        return Err(words::not_writable(&bundle.display().to_string()));
    }
    let set = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
    let state = set("XDG_STATE_HOME").or_else(|| Some(set("HOME")?.join(".local/state"))).ok_or(words::NO_HOME)?;
    // Not beside the app: whoever drags that to the bin would leave this behind in the folder
    // of all applications.
    Ok((bundle.into(), state.join("ori-term/update")))
}

pub fn update(itself: bool) -> Result<()> {
    let (bundle, folder) = ours()?;
    crate::update::run(&folder, itself, |package, version| install(&bundle, &folder, package, version))
}

/// Exchanges the version in use for the one before it, which stays to come back to.
pub fn back() -> Result<()> {
    let (bundle, folder) = ours()?;
    let _update = crate::update::hold(&folder)?;
    let (new, before) = (folder.join(NEW), folder.join(BEFORE));
    if !before.join(BUNDLE).is_dir() {
        return Err(words::NO_BEFORE.into());
    }
    sealed(&before.join(BUNDLE))?;
    let to = place::says(&before.join(BUNDLE).join(PROGRAM))?;
    empty(&new)?;
    fs::rename(&before, &new).map_err(|e| told(&before, e))?;
    change(&bundle, &folder).inspect_err(|_| drop(fs::rename(&new, &before)))?;
    let _ = empty(&new);
    crate::update::went_back(&folder, &to)
}

/// The bundle that a program is in.
fn bundle(program: &Path) -> Option<&Path> {
    program.ancestors().nth(3).filter(|b| b.extension().is_some_and(|e| e == "app") && program.starts_with(b.join("Contents/MacOS")))
}

/// Whether this user may put another in its place, asked without writing anything. The system
/// runs an app that was downloaded and never moved from a copy that cannot be written, and one
/// on a disk image cannot be either.
fn replaceable(bundle: &Path) -> bool {
    [Some(bundle), bundle.parent()].into_iter().all(|path| {
        let path = path.and_then(|p| CString::new(p.as_os_str().as_bytes()).ok());
        // SAFETY: it is text that ends with a zero, and lives until the call is over.
        path.is_some_and(|p| unsafe { libc::access(p.as_ptr(), libc::W_OK) } == 0)
    })
}

/// Unpacks the new bundle, has the system check it and start it once, and exchanges the two.
fn install(bundle: &Path, folder: &Path, package: &Path, version: &str) -> Result<()> {
    let new = folder.join(NEW);
    empty(&new)?;
    let done = ditto(&["-x", "-k"], package, &new).and_then(|()| sealed(&new.join(BUNDLE))).and_then(|()| place::starts(&new.join(BUNDLE).join(PROGRAM), version)).and_then(|()| change(bundle, folder));
    let _ = empty(&new);
    done
}

/// Puts the unpacked bundle in the place of the one in use. Programs that run keep the files
/// of that one, which stays as the version before.
fn change(bundle: &Path, folder: &Path) -> Result<()> {
    let before = folder.join(BEFORE);
    let old = take_place(&folder.join(NEW).join(BUNDLE), bundle)?;
    // The new one is in place now, whether the old one can be kept or not.
    let kept = before.join(BUNDLE);
    let _ = empty(&before).and_then(|()| fs::create_dir(&before).map_err(|e| told(&before, e))).and_then(|()| fs::rename(&old, &kept).map_err(|e| told(&kept, e)).or_else(|_| ditto(&[], &old, &kept)));
    let _ = empty(&old);
    Ok(())
}

fn empty(path: &Path) -> Result<()> {
    match fs::remove_dir_all(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(told(path, e)),
        _ => Ok(()),
    }
}

/// The system's own program for copying and unpacking bundles.
fn ditto(how: &[&str], from: &Path, to: &Path) -> Result<()> {
    system(Command::new("/usr/bin/ditto").args(how).args([from, to]))
}

/// The system would not open a bundle in which something is not as it was signed.
fn sealed(bundle: &Path) -> Result<()> {
    system(Command::new("/usr/bin/codesign").args(["--verify", "--strict", "--deep"]).arg(bundle))
}

/// Runs a program of the system, which is named by its whole path.
fn system(program: &mut Command) -> Result<()> {
    let done = program.stdin(Stdio::null()).output().map_err(|e| told(Path::new(program.get_program()), e))?;
    if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).trim().into()) }
}

/// Puts the new bundle in the place of the old one, and says where the old one is then.
fn take_place(new: &Path, bundle: &Path) -> Result<PathBuf> {
    if exchange(new, bundle).is_ok() {
        return Ok(new.into());
    }
    // The app is on another volume than the person's files, or on one that cannot exchange.
    let (aside, old) = (place::beside(bundle), place::beside(&bundle.with_extension("old")));
    let done = ditto(&[], new, &aside).and_then(|()| {
        if exchange(&aside, bundle).is_ok() {
            return Ok(aside.clone());
        }
        // Two steps then. Only if this program is killed between them is the app missing.
        println!("{}", words::two_steps(&old.display().to_string(), &aside.display().to_string()));
        fs::rename(bundle, &old).map_err(|e| told(bundle, e))?;
        fs::rename(&aside, bundle).map(|()| old.clone()).map_err(|e| {
            let _ = fs::rename(&old, bundle);
            told(bundle, e)
        })
    });
    done.inspect_err(|_| drop(fs::remove_dir_all(&aside)))
}

/// Each takes the place of the other, whole or not at all.
fn exchange(a: &Path, b: &Path) -> io::Result<()> {
    let [a, b] = [a, b].map(|p| CString::new(p.as_os_str().as_bytes()));
    let (a, b) = (a?, b?);
    // SAFETY: both are text that ends with a zero, and live until the call is over.
    let done = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
    if done == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}
