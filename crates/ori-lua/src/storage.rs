//! What a plugin keeps from one start of the app to the next: named values in a file of
//! its own. It is read and written on the plugin's thread, so nobody else waits.

use ori_config::file::{How, replace};
use ori_core::Values;
use serde_json::Value;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// More belongs in files, which need a right.
const MOST: usize = 1 << 20;

/// The file, which may not be there yet, or none if nothing can be kept.
pub struct Storage(pub Option<PathBuf>);

impl Storage {
    fn path(&self) -> Result<&Path, String> {
        self.0.as_deref().ok_or("The plugin has no folder to store data. Check that the app data folder exists and is writable.".into())
    }

    /// All of it, read anew each time: another window's app may have changed it.
    pub fn all(&self) -> Result<Values, String> {
        let path = self.path()?;
        let words = |e: String| format!("{}: {e}", path.display());
        match std::fs::read(path) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| words(e.to_string())),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Values::new()),
            Err(e) => Err(words(e.to_string())),
        }
    }

    /// Keeps a value, or forgets it if it is null.
    pub fn set(&self, key: &str, value: Value) -> Result<(), String> {
        let path = self.path()?;
        let mut all = self.all()?;
        if all.get(key).unwrap_or(&Value::Null) == &value {
            return Ok(());
        }
        if value.is_null() { drop(all.remove(key)) } else { drop(all.insert(key.into(), value)) }
        let text = serde_json::to_vec(&all).map_err(|e| e.to_string())?;
        if text.len() > MOST {
            return Err(format!("The plugin cannot store more than {MOST} bytes of data. Reduce the data size and try again."));
        }
        let folder = path.parent().map_or(Ok(()), std::fs::create_dir_all);
        folder.and_then(|()| replace(path, &text, How::default())).map_err(|e| format!("{}: {e}", path.display()))
    }
}
