//! Reads the colour schemes of other terminals and writes them in our format.
//!
//! What a file is, its content decides: each format is a table of the names it uses
//! (`formats/registry.rs`), and the one that finds most colours has it right. The
//! file's name only settles a tie. Files come from strangers, so sizes, depths and
//! work have limits, nothing in them is run outside a sandbox, and no other file
//! that one names is opened.

#![forbid(unsafe_code)]

pub mod color;
mod derive;
mod detect;
mod export;
mod formats;
mod scheme;

pub use color::Rgb;
pub use derive::{Chrome, READABLE, derive};
pub use export::{export, export_set};
pub use formats::registry::Format;
pub use scheme::{Scheme, Shade};

use std::fmt;

/// Larger files are no themes.
pub const MOST_BYTES: usize = 4 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    TooBig,
    /// It cannot be read as what it was said, or seems, to be.
    Broken { what: &'static str, why: String },
    /// It can be read, and holds too few colours for a scheme.
    NoColors { hint: Option<String> },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::TooBig => write!(f, "The file is too large for a color scheme. Check that it is a color scheme file."),
            Self::Broken { what, why } => write!(f, "The file is damaged or not {what}: {why}. Check the file and try again."),
            Self::NoColors { hint: None } => write!(f, "The file has no colors in any known terminal format. Choose a color scheme file from a supported terminal app."),
            Self::NoColors { hint: Some(hint) } => write!(f, "The file has no colors: {hint}. Choose a file that contains colors."),
        }
    }
}

impl std::error::Error for Error {}

/// Every scheme in a file. Two that follow each other under one name are its light
/// and its dark half.
pub fn import(name: Option<&str>, bytes: &[u8]) -> Result<Vec<Scheme>, Error> {
    detect::read(None, name, bytes)
}

/// The same for a file whose format the person named. Fewer colours will do.
pub fn import_as(format: Format, name: Option<&str>, bytes: &[u8]) -> Result<Vec<Scheme>, Error> {
    detect::read(Some(format), name, bytes)
}

/// A folder's worth of files, by name or path. Each has an outcome of its own.
pub fn import_all<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Vec<(&'a str, Result<Vec<Scheme>, Error>)> {
    files.into_iter().map(|(name, bytes)| (name, import(Some(name), bytes))).collect()
}
