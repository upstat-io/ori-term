//! Terminals and interface alike, drawn as pixel-aligned quads on the GPU.
//!
//! [`screen::Screen`] copies a terminal's changed rows and turns them into
//! quads, with images from [`text::Text`]; [`gpu::Renderer`] draws a list of
//! quads in one call, and [`software`] draws them without a GPU.

#![forbid(unsafe_code)]

pub mod atlas;
pub mod capture;
pub mod effect;
pub mod folds;
pub mod gpu;
pub mod image;
mod line;
mod loaded;
mod paint;
pub mod quad;
mod rare;
pub mod screen;
pub mod software;
pub mod sprite;
pub mod text;
mod words;

pub use ori_font;
pub use wgpu;
