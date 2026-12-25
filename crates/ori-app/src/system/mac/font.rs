//! The fonts of a Mac, which no person can set to others.

use crate::fonts::found::Wish;
use std::path::PathBuf;

/// They are files in one place.
pub const GUESSES_FONTS: bool = false;

pub fn fonts() -> [Option<Wish>; 2] {
    [None, None]
}

pub fn font_rules() -> Vec<PathBuf> {
    Vec::new()
}
