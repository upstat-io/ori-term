//! What lies behind the program in the same file: the files to install, packed as one.
//!
//! The pack ends with its length and sum, so one that was cut short on its way is known
//! before anything is touched. The sum is against accidents; it says nothing of who made it.

use crate::Result;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

pub const MARK: &[u8; 8] = b"ORIPACK1";
/// The length packed, the sum of that, and the mark.
const END: u64 = 8 + 32 + 8;
/// More than any version will have, so that a broken length cannot fill the disk.
const MOST: u64 = 1 << 30;

pub struct Pack {
    file: File,
    start: u64,
    length: u64,
    /// Names what is in it, shortly.
    #[cfg(target_os = "linux")]
    pub sum: String,
}

impl Pack {
    /// Finds it at the end of a file and checks that it is whole. `None` if there is no mark.
    pub fn open(path: &Path) -> Result<Option<Self>> {
        let told = |e: std::io::Error| format!("{}: {e}", path.display());
        let mut file = File::open(path).map_err(told)?;
        let whole = file.seek(SeekFrom::End(0)).map_err(told)?;
        let whole = signature(&mut file).filter(|at| *at < whole).unwrap_or(whole);
        let Some(end) = whole.checked_sub(END) else { return Ok(None) };
        let mut last = [0; END as usize];
        file.seek(SeekFrom::Start(end)).and_then(|_| file.read_exact(&mut last)).map_err(told)?;
        if &last[40..] != MARK {
            return Ok(None);
        }
        let length = u64::from_le_bytes(last[..8].try_into().expect("eight bytes"));
        let broken = || format!("{}: {}", path.display(), crate::words::BROKEN);
        let start = end.checked_sub(length).ok_or_else(broken)?;
        file.seek(SeekFrom::Start(start)).map_err(told)?;
        let mut sum = Sha256::new();
        let mut piece = vec![0; 1 << 16];
        let mut rest = (&mut file).take(length);
        loop {
            match rest.read(&mut piece).map_err(told)? {
                0 => break,
                n => sum.update(&piece[..n]),
            }
        }
        if sum.finalize()[..] != last[8..40] {
            return Err(broken());
        }
        #[cfg(target_os = "linux")]
        let sum = last[8..12].iter().map(|b| format!("{b:02x}")).collect();
        Ok(Some(Self {
            file,
            start,
            length,
            #[cfg(target_os = "linux")]
            sum,
        }))
    }

    /// How long the program before it is.
    #[cfg(target_os = "linux")]
    pub fn program(&self) -> usize {
        self.start as usize
    }

    /// Writes all files into a folder and gives their names, each within that folder.
    pub fn unpack(&mut self, folder: &Path) -> Result<Vec<PathBuf>> {
        let told = |e: std::io::Error| format!("{}: {e}", folder.display());
        self.file.seek(SeekFrom::Start(self.start)).map_err(told)?;
        let packed = BufReader::new((&mut self.file).take(self.length));
        let mut plain = lzma_rust2::LzmaReader::new_mem_limit(packed, 1 << 17, None).map_err(|e| told(std::io::Error::other(e.to_string())))?;
        let (mut names, mut left) = (Vec::new(), MOST);
        loop {
            let mut length = [0; 2];
            plain.read_exact(&mut length).map_err(told)?;
            if length == [0, 0] {
                return Ok(names);
            }
            let mut head = vec![0; usize::from(u16::from_le_bytes(length)) + 9];
            plain.read_exact(&mut head).map_err(told)?;
            let (head, name) = head.split_at(9);
            let name = std::str::from_utf8(name).ok().map(PathBuf::from).filter(|n| is_within(n)).ok_or(crate::words::BROKEN)?;
            let size = u64::from_le_bytes(head[1..].try_into().expect("eight bytes"));
            left = left.checked_sub(size).ok_or(crate::words::BROKEN)?;
            let path = folder.join(&name);
            std::fs::create_dir_all(path.parent().unwrap_or(folder)).map_err(told)?;
            let mut file = crate::place::create(&path, head[0] == 1).map_err(told)?;
            if std::io::copy(&mut (&mut plain).take(size), &mut file).map_err(told)? != size {
                return Err(crate::words::BROKEN.into());
            }
            // On the disk before anything leads to it, or a power cut leaves an empty program.
            file.sync_all().map_err(told)?;
            names.push(name);
        }
    }
}

/// Where the signature of a program for Windows begins, if it has one. Signing puts it behind
/// all else in the file, so behind what is packed too.
fn signature(file: &mut File) -> Option<u64> {
    let mut read = |at: u64, into: &mut [u8]| file.seek(SeekFrom::Start(at)).and_then(|_| file.read_exact(into)).ok();
    let (mut two, mut four) = ([0; 2], [0; 4]);
    read(0, &mut two).filter(|()| two == *b"MZ")?;
    read(0x3c, &mut four)?;
    let head = u64::from(u32::from_le_bytes(four));
    read(head, &mut four).filter(|()| four == *b"PE\0\0")?;
    read(head + 24, &mut two)?;
    // The fifth of the tables in the head; those of 64 bits have a longer part before them.
    let tables = match u16::from_le_bytes(two) {
        0x20b => 112,
        0x10b => 96,
        _ => return None,
    };
    read(head + 24 + tables + 4 * 8, &mut four)?;
    Some(u64::from(u32::from_le_bytes(four))).filter(|at| *at != 0)
}

/// Whether a name leads nowhere but into the folder.
fn is_within(name: &Path) -> bool {
    name.components().next().is_some() && name.components().all(|c| matches!(c, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_behind_it_hides_nothing() {
        let folder = crate::Trial::new("signed");
        let path = folder.join("signed.exe");
        let mut program = vec![0; 512];
        program[..2].copy_from_slice(b"MZ");
        program[0x3c] = 0x80;
        program[0x80..0x84].copy_from_slice(b"PE\0\0");
        program[0x98..0x9a].copy_from_slice(&0x20b_u16.to_le_bytes());
        let packed = b"packed";
        let mut whole = [&program[..], packed, &(packed.len() as u64).to_le_bytes(), &Sha256::digest(packed)[..], MARK].concat();
        std::fs::write(&path, &whole).unwrap();
        assert!(Pack::open(&path).unwrap().is_some());
        let end = whole.len() as u32;
        whole[0x98 + 144..0x98 + 148].copy_from_slice(&end.to_le_bytes());
        whole.extend([7; 100]);
        std::fs::write(&path, &whole).unwrap();
        assert_eq!(Pack::open(&path).unwrap().map(|p| p.start), Some(512));
    }

    #[test]
    fn no_packed_file_is_put_outside_of_the_version() {
        assert!(is_within(Path::new("share/icons/a.png")));
        for name in ["", "..", "/etc/passwd", "a/../../b", "share/../../x"] {
            assert!(!is_within(Path::new(name)), "{name}");
        }
    }
}
