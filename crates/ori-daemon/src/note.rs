//! A few bytes that a window and the daemon both have before them. The window writes there
//! how its terminal is set, so that this is known if it dies, and nobody has to wake for it.

use anyhow::{Context, Result};
use std::fs::File;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::path::Path;

/// More than any program sets.
const MOST: usize = 64 << 10;

pub struct Note(File);

impl Note {
    /// One without a name, so that it goes with the last who has it. The folder is where the
    /// socket is, which the system keeps in memory where it can.
    pub fn new(folder: &Path, name: u64) -> Result<Self> {
        let path = folder.join(format!("note-{name}"));
        let file = File::options().read(true).write(true).create(true).truncate(true).open(&path)?;
        std::fs::remove_file(&path)?;
        Ok(Self(file))
    }

    pub fn copy(&self) -> Result<Self> {
        Ok(Self(self.0.try_clone()?))
    }

    /// All at once: whoever dies has written it or has not.
    pub fn write(&self, text: &[u8]) -> Result<()> {
        let text = if text.len() > MOST { b"" } else { text };
        let whole = [&(text.len() as u32).to_le_bytes(), text].concat();
        Ok(self.0.write_all_at(&whole, 0)?)
    }

    /// Nothing, if nothing was written.
    pub fn read(&self) -> Result<Vec<u8>> {
        let mut length = [0; 4];
        if self.0.read_at(&mut length, 0)? < length.len() {
            return Ok(Vec::new());
        }
        let length = u32::from_le_bytes(length) as usize;
        let mut text = vec![0; Some(length).filter(|l| *l <= MOST).context("a broken note")?];
        self.0.read_exact_at(&mut text, 4)?;
        Ok(text)
    }
}

impl AsFd for Note {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

/// One that another process handed over.
impl From<OwnedFd> for Note {
    fn from(handed: OwnedFd) -> Self {
        Self(handed.into())
    }
}
