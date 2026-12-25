//! The clipboard of the desktop: by the window system's own protocol where it lets a program
//! that is not in front have the clipboard, and by way of X11 everywhere else.

use super::kinds;
use super::selection::{Selections, readable};
use crate::clipboard::MOST;
use ori_vt::terminal::clip::{Part, Trouble};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};
use wl_clipboard_rs::copy::{self, MimeSource, Options, Source};
use wl_clipboard_rs::paste::{self, Error, Seat, get_contents, get_mime_types_ordered};

/// How long the program that has it may be silent.
const PATIENCE: Duration = Duration::from_secs(5);
/// Under Wayland each name has the data once more. Those for which there is no more room
/// are left out.
const MOST_COPIES: usize = 2 * MOST;

pub enum Board {
    Wayland,
    X11(Box<Selections>),
}

fn trouble(error: Error) -> Trouble {
    match error {
        Error::PrimarySelectionUnsupported => Trouble::Missing,
        _ => Trouble::Failed,
    }
}

fn place(primary: bool) -> paste::ClipboardType {
    if primary { paste::ClipboardType::Primary } else { paste::ClipboardType::Regular }
}

/// Reads to the end, unless nothing comes for too long.
fn all(mut from: impl Read + AsRawFd, patience: Duration) -> Result<Vec<u8>, Trouble> {
    let mut data = Vec::new();
    let mut piece = vec![0; 64 << 10];
    loop {
        if !readable(from.as_raw_fd(), Instant::now() + patience) {
            return Err(Trouble::Busy);
        }
        match from.read(&mut piece).map_err(|_| Trouble::Failed)? {
            0 => return Ok(data),
            n if data.len() + n > MOST => return Err(Trouble::TooLarge),
            n => data.extend_from_slice(&piece[..n]),
        }
    }
}

/// Each name with its data, as far as there is room for them.
fn copies(parts: Vec<Part>) -> Vec<(String, Box<[u8]>)> {
    let mut room = MOST_COPIES;
    let mut all: Vec<(String, Box<[u8]>)> = Vec::new();
    for part in parts {
        for name in kinds::offered(&part.kinds) {
            let Some(left) = room.checked_sub(part.data.len()) else { break };
            room = left;
            all.push((name, part.data.clone().into()));
        }
    }
    all
}

impl Board {
    pub fn new() -> Option<Self> {
        let speaks = || !matches!(get_mime_types_ordered(paste::ClipboardType::Regular, Seat::Unspecified), Err(Error::MissingProtocol { .. } | Error::WaylandConnection(_) | Error::SocketOpenError(_)));
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|d| !d.is_empty()) && speaks();
        if wayland { Some(Self::Wayland) } else { Selections::new().ok().map(|s| Self::X11(Box::new(s))) }
    }

    fn names(&self, primary: bool) -> Result<Vec<String>, Trouble> {
        match self {
            Self::X11(selections) => selections.names(primary),
            Self::Wayland => match get_mime_types_ordered(place(primary), Seat::Unspecified) {
                Err(Error::ClipboardEmpty | Error::NoMimeType) => Ok(Vec::new()),
                other => other.map_err(trouble),
            },
        }
    }

    /// Which kinds of data there are.
    pub fn kinds(&self, primary: bool) -> Result<Vec<String>, Trouble> {
        self.names(primary).map(|names| kinds::told(&names))
    }

    /// Those of the kinds that there are.
    pub fn get(&self, primary: bool, wanted: &[String]) -> Result<Vec<(String, Vec<u8>)>, Trouble> {
        let names = self.names(primary)?;
        let (mut room, mut found) = (MOST, Vec::new());
        for kind in wanted {
            let Some(name) = kinds::asked(kind, &names) else { continue };
            let data = match self {
                Self::X11(selections) => selections.get(primary, name)?,
                Self::Wayland => all(get_contents(place(primary), Seat::Unspecified, paste::MimeType::Specific(name)).map_err(trouble)?.0, PATIENCE)?,
            };
            let data = kinds::read(name, data);
            room = room.checked_sub(data.len()).ok_or(Trouble::TooLarge)?;
            found.push((kind.clone(), data));
        }
        Ok(found)
    }

    pub fn put(&mut self, primary: bool, parts: Vec<Part>) -> Result<(), Trouble> {
        if let Self::X11(selections) = self {
            return selections.put(primary, parts);
        }
        let mut options = Options::new();
        options.clipboard(if primary { copy::ClipboardType::Primary } else { copy::ClipboardType::Regular });
        options.omit_additional_text_mime_types(true);
        let sources = copies(parts).into_iter().map(|(name, data)| MimeSource { source: Source::Bytes(data), mime_type: copy::MimeType::Specific(name) });
        options.copy_multi(sources.collect()).map_err(|error| match error {
            copy::Error::PrimarySelectionUnsupported => Trouble::Missing,
            _ => Trouble::Failed,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_program_that_stops_in_the_middle_is_given_up() {
        let (from, mut to) = std::io::pipe().unwrap();
        to.write_all(b"half").unwrap();
        assert_eq!(all(from, Duration::ZERO), Err(Trouble::Busy));
        let (from, mut to) = std::io::pipe().unwrap();
        to.write_all(b"whole").unwrap();
        drop(to);
        assert_eq!(all(from, Duration::from_secs(5)), Ok(b"whole".to_vec()));
    }

    #[test]
    fn many_names_for_much_data_do_not_fill_the_memory() {
        let part = Part { kinds: (0..256).map(|n| format!("a/{n}")).collect(), data: vec![0; 60 << 20] };
        assert_eq!(copies(vec![part]).len(), 2);
        let small = Part { kinds: vec!["text/plain".into(), "a/b".into()], data: b"x".to_vec() };
        assert_eq!(copies(vec![small]).len(), 5);
    }
}
