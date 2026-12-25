//! Font discovery, fallback, shaping and rasterising.
//!
//! IBM Plex Mono is built in, so text can be drawn before anything has looked
//! at the system's fonts. The system list loads on first need: a configured
//! family, or a character the current faces lack.

#![forbid(unsafe_code)]

pub mod canvas;
mod color;
mod drawing;
mod face;
mod image;
mod known;
mod library;
mod raster;
mod recent;
mod search;
mod system;

pub use drawing::Drawing;
pub use face::{Face, Variation};
pub use image::{Content, Raster};
pub use known::folders as places;
pub use library::{BUILT_IN, FaceId, Families, Files, Font, Fonts, Glyph, Metrics, Named, Options, Range, Style, installed, joins};
pub use raster::{Antialias, Rasterizer};
pub use recent::Recent;
pub use search::Apart;
pub use system::{Found, at_hand, find, find_named, folders, is_usable};
