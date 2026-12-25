//! The person's own part of the registry, and nothing beyond it.

use super::wide;
use crate::Result;
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RRF_NOEXPAND, RRF_RT_ANY, RegCloseKey, RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW, RegGetValueW, RegOpenKeyExW, RegQueryInfoKeyW, RegSetKeyValueW};

fn told(key: &str, code: u32) -> Result<()> {
    match code {
        ERROR_SUCCESS => Ok(()),
        code => Err(format!("{key}: {}", std::io::Error::from_raw_os_error(code as i32))),
    }
}

fn put(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<()> {
    let (path, entry) = (wide(key), wide(name));
    // SAFETY: both names end with a zero, and the data is as long as it is said to be.
    told(key, unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), entry.as_ptr(), kind, data.as_ptr().cast(), data.len() as u32) })
}

fn bytes(text: &str) -> Vec<u8> {
    wide(text).into_iter().flat_map(u16::to_le_bytes).collect()
}

/// An empty name is the value of the key itself.
pub fn text(key: &str, name: &str, value: &str) -> Result<()> {
    put(key, name, REG_SZ, &bytes(value))
}

pub fn number(key: &str, name: &str, value: u32) -> Result<()> {
    put(key, name, REG_DWORD, &value.to_le_bytes())
}

/// A text as it is written there, with its kind: names of variables in it stay names.
pub fn read(key: &str, name: &str) -> Option<(String, REG_VALUE_TYPE)> {
    let (path, entry) = (wide(key), wide(name));
    let (mut size, mut kind) = (0, 0);
    let mut data: Vec<u16> = Vec::new();
    for _ in 0..2 {
        data.resize(size as usize / 2 + 1, 0);
        size = (data.len() * 2) as u32;
        // The first time it tells the size.
        let into = if data.len() == 1 { std::ptr::null_mut() } else { data.as_mut_ptr().cast() };
        // SAFETY: the names end with a zero, and `size` says how much room there is.
        let code = unsafe { RegGetValueW(HKEY_CURRENT_USER, path.as_ptr(), entry.as_ptr(), RRF_RT_ANY | RRF_NOEXPAND, &mut kind, into, &mut size) };
        if code != ERROR_SUCCESS {
            return None;
        }
    }
    data.truncate(size as usize / 2);
    let end = data.iter().position(|c| *c == 0).unwrap_or(data.len());
    matches!(kind, REG_SZ | REG_EXPAND_SZ).then(|| (String::from_utf16_lossy(&data[..end]), kind))
}

pub fn remove(key: &str) -> Result<()> {
    let path = wide(key);
    // SAFETY: the name ends with a zero.
    match unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, path.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        code => told(key, code),
    }
}

/// Deletes the keys above this one that hold nothing, up to those that the system made.
pub fn prune(key: &str, until: &str) {
    let mut above = key;
    while let Some((parent, _)) = above.rsplit_once('\\').filter(|(p, _)| p.len() > until.len() && is_empty(p)) {
        let path = wide(parent);
        // SAFETY: the name ends with a zero.
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, path.as_ptr()) };
        above = parent;
    }
}

fn is_empty(key: &str) -> bool {
    use std::ptr::{null, null_mut};
    let path = wide(key);
    let (mut open, mut keys, mut values): (HKEY, u32, u32) = (null_mut(), 0, 0);
    // SAFETY: the name ends with a zero, what is not asked for may be missing, and the key is
    // closed again.
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, path.as_ptr(), 0, KEY_READ, &mut open) != ERROR_SUCCESS {
            return false;
        }
        let told = RegQueryInfoKeyW(open, null_mut(), null_mut(), null(), &mut keys, null_mut(), null_mut(), &mut values, null_mut(), null_mut(), null_mut(), null_mut());
        RegCloseKey(open);
        told == ERROR_SUCCESS && keys == 0 && values == 0
    }
}

/// Deletes one value, if it is there.
pub fn forget(key: &str, name: &str) -> Result<()> {
    let (path, entry) = (wide(key), wide(name));
    // SAFETY: both names end with a zero.
    match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, path.as_ptr(), entry.as_ptr()) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        code => told(key, code),
    }
}

const VARIABLES: &str = "Environment";

/// Whether a folder is one of those in a PATH, however it is written.
fn has(path: &str, folder: &str) -> bool {
    path.split(';').any(|p| p.trim_end_matches('\\').eq_ignore_ascii_case(folder.trim_end_matches('\\')))
}

fn without(path: &str, folder: &str) -> String {
    path.split(';').filter(|p| p.is_empty() || !has(p, folder)).collect::<Vec<_>>().join(";")
}

fn with(path: &str, folder: &str) -> String {
    if path.is_empty() || path.ends_with(';') { format!("{path}{folder}") } else { format!("{path};{folder}") }
}

pub fn on_path(folder: &str) -> bool {
    read(VARIABLES, "Path").is_some_and(|(path, _)| has(&path, folder))
}

/// The person's PATH, if it can be read as text or is not there.
fn path() -> Result<(String, REG_VALUE_TYPE)> {
    match read(VARIABLES, "Path") {
        Some(found) => Ok(found),
        None if exists(VARIABLES, "Path") => Err(crate::words::PATH_UNREADABLE.into()),
        None => Ok((String::new(), REG_EXPAND_SZ)),
    }
}

/// Whether `set_path` can do its work, to be asked before anything is changed.
pub fn can_set_path() -> Result<()> {
    path().map(drop)
}

/// Puts a folder at the end of the person's PATH or takes it out. All else in it stays as it
/// is written.
pub fn set_path(folder: &str, wanted: bool) -> Result<()> {
    let (path, kind) = path()?;
    if has(&path, folder) == wanted {
        return Ok(());
    }
    let new = if wanted { with(&path, folder) } else { without(&path, folder) };
    if new.is_empty() {
        return forget(VARIABLES, "Path");
    }
    put(VARIABLES, "Path", kind, &bytes(&new))
}

fn exists(key: &str, name: &str) -> bool {
    let (path, entry) = (wide(key), wide(name));
    // SAFETY: the names end with a zero, and nothing is asked for but whether it is there.
    let code = unsafe { RegGetValueW(HKEY_CURRENT_USER, path.as_ptr(), entry.as_ptr(), RRF_RT_ANY | RRF_NOEXPAND, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
    code != ERROR_FILE_NOT_FOUND
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_keeps_all_that_is_not_ours() {
        let (old, own) = (r"%USERPROFILE%\bin;C:\a b\;;D:\x", r"C:\Users\me\AppData\Local\Programs\Ori Term");
        let new = with(old, own);
        assert!(has(&new, own) && has(&new, &format!("{}\\", own.to_uppercase())) && !has(old, own));
        assert_eq!(without(&new, own), old);
        assert_eq!(without(&with("", own), own), "");
        assert_eq!(with(r"C:\a;", own), format!(r"C:\a;{own}"));
    }
}
