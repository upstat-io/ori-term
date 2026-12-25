//! Terminal state machine: parser, grid, scrollback and modes.
//!
//! No I/O and no GPU, so all of it is testable from bytes alone.

#![forbid(unsafe_code)]

pub mod bidi;
pub mod block;
pub mod cell;
mod charsets;
pub mod graphics;
pub mod grid;
pub mod input;
mod line;
mod keytext;
pub mod loaded;
mod macros;
pub mod mode;
pub mod music;
mod packed;
pub mod palette;
mod parser;
pub mod picture;
mod sgr;
pub mod terminal;
pub mod unseen;
mod width;

pub use terminal::{Event, Terminal};
