//! The font that Windows has for messages, which a person can set to another.

use crate::fonts::found::Wish;
use std::path::PathBuf;
use windows_sys::Win32::UI::WindowsAndMessaging::{NONCLIENTMETRICSW, SPI_GETNONCLIENTMETRICS, SystemParametersInfoW};

/// Its own fonts are files in one place.
pub const GUESSES_FONTS: bool = false;

/// None for terminals, since Windows has no such setting.
pub fn fonts() -> [Option<Wish>; 2] {
    // SAFETY: it is plain numbers, for which all zeros is a value.
    let mut told: NONCLIENTMETRICSW = unsafe { std::mem::zeroed() };
    told.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
    // SAFETY: it writes no more than the size that it is told, which is that of what it writes to.
    let done = unsafe { SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, told.cbSize, (&raw mut told).cast(), 0) } != 0;
    let name = &told.lfMessageFont.lfFaceName;
    let family = String::from_utf16_lossy(&name[..name.iter().position(|c| *c == 0).unwrap_or(name.len())]);
    // It has no weight at 0.
    let weight = if told.lfMessageFont.lfWeight > 0 { told.lfMessageFont.lfWeight.min(1000) as f32 } else { 400.0 };
    [None, (done && !family.is_empty()).then_some(Wish { family, weight })]
}

/// Which font stands for another is in the registry, and nobody changes it by hand.
pub fn font_rules() -> Vec<PathBuf> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    #[test]
    fn windows_names_the_font_of_its_messages() {
        let [fixed, plain] = super::fonts();
        assert_eq!(fixed, None);
        assert!(plain.is_some_and(|w| !w.family.is_empty() && w.weight >= 100.0));
    }
}
