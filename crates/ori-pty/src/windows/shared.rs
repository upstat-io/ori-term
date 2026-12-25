//! A few bytes that two processes have before them.

use super::{last, owned};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::io::{AsHandle, AsRawHandle, BorrowedHandle, OwnedHandle};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
use windows_sys::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_READ, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE, UnmapViewOfFile};

/// More than any program sets.
const MOST: usize = 64 << 10;

/// Which of the two places counts, and then the places, each with its length first.
const PLACE: usize = 4 + MOST;
const WHOLE: usize = 4 + 2 * PLACE;

/// How a terminal is set, written by the window and read by the daemon if the window dies.
pub struct Note {
    section: OwnedHandle,
    at: *mut u8,
}

// SAFETY: what is there is only reached by copying, and which place counts by one atomic number.
unsafe impl Send for Note {}
// SAFETY: as above.
unsafe impl Sync for Note {}

impl Note {
    /// One without a name, so that it goes with the last who has it.
    pub fn new() -> Result<Self> {
        // SAFETY: no pointers are passed. The system gives it out filled with zeros.
        Self::given(owned(unsafe { CreateFileMappingW(INVALID_HANDLE_VALUE, null(), PAGE_READWRITE, 0, WHOLE as u32, null()) })?)
    }

    /// One that another process has as well.
    pub fn given(section: OwnedHandle) -> Result<Self> {
        // SAFETY: it fails for whatever is no such memory, or is smaller.
        let view = unsafe { MapViewOfFile(section.as_raw_handle(), FILE_MAP_READ | FILE_MAP_WRITE, 0, 0, WHOLE) };
        if view.Value.is_null() { Err(last()) } else { Ok(Self { section, at: view.Value.cast() }) }
    }

    pub fn copy(&self) -> Result<Self> {
        Self::given(self.section.try_clone()?)
    }

    fn counts(&self) -> &AtomicU32 {
        // SAFETY: the memory begins at a page, is there for as long as `self`, and everybody
        // reaches this number like this.
        unsafe { AtomicU32::from_ptr(self.at.cast()) }
    }

    fn place(&self, which: u32) -> *mut u8 {
        // SAFETY: there are two places, and this is one of them.
        unsafe { self.at.add(4 + (which & 1) as usize * PLACE) }
    }

    /// All at once: whoever dies has written it or has not.
    pub fn write(&self, text: &[u8]) -> Result<()> {
        let text = if text.len() > MOST { b"" } else { text };
        let next = self.counts().load(Ordering::Acquire) ^ 1;
        let (place, length) = (self.place(next), (text.len() as u32).to_le_bytes());
        // SAFETY: a place has room for the length and so many bytes, and does not count yet.
        unsafe {
            std::ptr::copy_nonoverlapping(length.as_ptr(), place, length.len());
            std::ptr::copy_nonoverlapping(text.as_ptr(), place.add(length.len()), text.len());
        }
        self.counts().store(next, Ordering::Release);
        Ok(())
    }

    /// Nothing, if nothing was written.
    pub fn read(&self) -> Result<Vec<u8>> {
        let (place, mut length) = (self.place(self.counts().load(Ordering::Acquire)), [0; 4]);
        // SAFETY: a place begins with so many bytes.
        unsafe { std::ptr::copy_nonoverlapping(place, length.as_mut_ptr(), length.len()) };
        let length = u32::from_le_bytes(length) as usize;
        if length > MOST {
            return Err(Error::new(ErrorKind::InvalidData, "a broken note"));
        }
        let mut text = vec![0; length];
        // SAFETY: a place has room for that many after its length.
        unsafe { std::ptr::copy_nonoverlapping(place.add(4), text.as_mut_ptr(), length) };
        Ok(text)
    }
}

impl AsHandle for Note {
    fn as_handle(&self) -> BorrowedHandle<'_> {
        self.section.as_handle()
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        // SAFETY: it was put there by `given`, and is taken away once.
        unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.at.cast() }) };
        self.at = null_mut();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_one_wrote_last_the_other_reads() {
        let note = Note::new().unwrap();
        let other = note.copy().unwrap();
        assert_eq!(other.read().unwrap(), b"");
        for text in [&b"first"[..], b"a longer second", b""] {
            note.write(text).unwrap();
            assert_eq!(other.read().unwrap(), text);
        }
        note.write(&vec![b'x'; MOST + 1]).unwrap();
        assert_eq!(other.read().unwrap(), b"");
    }
}
