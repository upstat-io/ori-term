//! The public halves of the keys that sign updates. The installer and the app both read this,
//! so that neither offers what the other cannot do.

/// Each on a line of its own, as minisign writes them. Any one will do. A trial builds with
/// one of its own; nothing that is set where the program runs can change them.
pub const KEYS: &str = match option_env!("ORI_UPDATE_KEY") {
    Some(keys) => keys,
    None => include_str!("../update.pub"),
};

/// Whether this build can take an update at all.
pub const CAN: bool = !KEYS.trim_ascii().is_empty();
