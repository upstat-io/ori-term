//! What the app can do, be configured with, and report, declared once as data.
//!
//! Key bindings, the palette, the settings screen, the control API and Lua all
//! read these declarations; none keeps a list of its own.

#![forbid(unsafe_code)]

mod registry;
mod schema;

pub use registry::{Command, Effect, Event, Hears, Id, Later, Meaning, Owner, Registry, RegistryError, Right, Setting, SettingScope, System};
pub use schema::{Field, Invalid, Kind, Schema, Values};
