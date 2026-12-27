// Changed for Ori Term: the table is read with the first key that needs it; see README.md.

//! XKB compose handling.

use std::env;
use std::ffi::CString;
use std::ops::Deref;
use std::os::unix::ffi::OsStringExt;
use std::path::Path;
use std::ptr::NonNull;

use super::{XkbContext, XKBCH};
use smol_str::SmolStr;
use xkbcommon_dl::{
    xkb_compose_compile_flags, xkb_compose_feed_result, xkb_compose_state, xkb_compose_state_flags,
    xkb_compose_status, xkb_compose_table, xkb_keysym_t,
};

/// What composes characters, and how far it is with it. Reading the table takes one to three
/// milliseconds and half a megabyte, which is why the start does without it.
#[derive(Debug)]
pub enum Compose {
    /// `own` is whether the user wrote their own sequences, once that was looked up.
    Unread { own: Option<bool> },
    Read(ComposeStates),
    /// There is no table, or it could not be read.
    Missing,
}

#[derive(Debug)]
pub struct ComposeStates {
    /// Follows what is typed.
    pub typed: XkbComposeState,
    /// Tells what a dead key would give by itself.
    pub alone: XkbComposeState,
    _table: XkbComposeTable,
}

impl ComposeStates {
    fn read(context: &XkbContext) -> Option<Self> {
        let table = XkbComposeTable::new(context)?;
        Some(Self { typed: table.new_state()?, alone: table.new_state()?, _table: table })
    }
}

impl Compose {
    pub fn new() -> Self {
        Self::Unread { own: None }
    }

    /// The states, if this key or one before it may have to do with composing.
    pub fn for_key(
        &mut self,
        keysym: xkb_keysym_t,
        context: &XkbContext,
    ) -> Option<&mut ComposeStates> {
        if let Self::Unread { own } = self {
            if starts_nothing(keysym) && !*own.get_or_insert_with(has_own_sequences) {
                return None;
            }
            *self = ComposeStates::read(context).map_or(Self::Missing, Self::Read);
        }
        self.states()
    }

    pub fn states(&mut self) -> Option<&mut ComposeStates> {
        match self {
            Self::Read(states) => Some(states),
            _ => None,
        }
    }
}

/// Whether no sequence of the system's tables begins with this key: the characters of Latin-1,
/// but for the backslash, which begins some in Amharic, and the keys that have no character,
/// but for Compose. While nothing is being composed, such a key changes nothing.
fn starts_nothing(keysym: xkb_keysym_t) -> bool {
    const BACKSLASH: xkb_keysym_t = 0x5c;
    const COMPOSE: xkb_keysym_t = 0xff20;
    match keysym {
        BACKSLASH | COMPOSE => false,
        0 | 0x20..=0x7e | 0xa0..=0xff | 0xff00..=0xffff => true,
        _ => false,
    }
}

/// In the places where libxkbcommon looks for them. They may begin with any key.
fn has_own_sequences() -> bool {
    let is_there = |variable: &str, file: &str| {
        env::var_os(variable).is_some_and(|folder| Path::new(&folder).join(file).exists())
    };
    env::var_os("XCOMPOSEFILE").is_some()
        || is_there("XDG_CONFIG_HOME", "XCompose")
        || is_there("HOME", ".config/XCompose")
        || is_there("HOME", ".XCompose")
}

#[derive(Debug)]
pub struct XkbComposeTable {
    table: NonNull<xkb_compose_table>,
}

impl XkbComposeTable {
    pub fn new(context: &XkbContext) -> Option<Self> {
        let locale = env::var_os("LC_ALL")
            .and_then(|v| if v.is_empty() { None } else { Some(v) })
            .or_else(|| env::var_os("LC_CTYPE"))
            .and_then(|v| if v.is_empty() { None } else { Some(v) })
            .or_else(|| env::var_os("LANG"))
            .and_then(|v| if v.is_empty() { None } else { Some(v) })
            .unwrap_or_else(|| "C".into());
        let locale = CString::new(locale.into_vec()).unwrap();

        let table = unsafe {
            (XKBCH.xkb_compose_table_new_from_locale)(
                context.as_ptr(),
                locale.as_ptr(),
                xkb_compose_compile_flags::XKB_COMPOSE_COMPILE_NO_FLAGS,
            )
        };

        let table = NonNull::new(table)?;
        Some(Self { table })
    }

    /// Create new state with the given compose table.
    pub fn new_state(&self) -> Option<XkbComposeState> {
        let state = unsafe {
            (XKBCH.xkb_compose_state_new)(
                self.table.as_ptr(),
                xkb_compose_state_flags::XKB_COMPOSE_STATE_NO_FLAGS,
            )
        };

        let state = NonNull::new(state)?;
        Some(XkbComposeState { state })
    }
}

impl Deref for XkbComposeTable {
    type Target = NonNull<xkb_compose_table>;

    fn deref(&self) -> &Self::Target {
        &self.table
    }
}

impl Drop for XkbComposeTable {
    fn drop(&mut self) {
        unsafe {
            (XKBCH.xkb_compose_table_unref)(self.table.as_ptr());
        }
    }
}

#[derive(Debug)]
pub struct XkbComposeState {
    state: NonNull<xkb_compose_state>,
}

impl XkbComposeState {
    pub fn get_string(&mut self, scratch_buffer: &mut Vec<u8>) -> Option<SmolStr> {
        super::make_string_with(scratch_buffer, |ptr, len| unsafe {
            (XKBCH.xkb_compose_state_get_utf8)(self.state.as_ptr(), ptr, len)
        })
    }

    #[inline]
    pub fn feed(&mut self, keysym: xkb_keysym_t) -> ComposeStatus {
        let feed_result = unsafe { (XKBCH.xkb_compose_state_feed)(self.state.as_ptr(), keysym) };
        match feed_result {
            xkb_compose_feed_result::XKB_COMPOSE_FEED_IGNORED => ComposeStatus::Ignored,
            xkb_compose_feed_result::XKB_COMPOSE_FEED_ACCEPTED => {
                ComposeStatus::Accepted(self.status())
            },
        }
    }

    #[inline]
    pub fn reset(&mut self) {
        unsafe {
            (XKBCH.xkb_compose_state_reset)(self.state.as_ptr());
        }
    }

    #[inline]
    pub fn status(&mut self) -> xkb_compose_status {
        unsafe { (XKBCH.xkb_compose_state_get_status)(self.state.as_ptr()) }
    }
}

impl Drop for XkbComposeState {
    fn drop(&mut self) {
        unsafe {
            (XKBCH.xkb_compose_state_unref)(self.state.as_ptr());
        };
    }
}

#[derive(Copy, Clone, Debug)]
pub enum ComposeStatus {
    Accepted(xkb_compose_status),
    Ignored,
    None,
}

#[cfg(test)]
mod tests {
    use super::starts_nothing;

    #[test]
    fn only_a_key_that_may_begin_a_sequence_needs_the_table() {
        // a, é, Return, F1, Shift.
        assert!([0x61, 0xe9, 0xff0d, 0xffbe, 0xffe1].into_iter().all(starts_nothing));
        // Compose, a dead acute, the backslash, and a character beyond Latin-1.
        assert!(![0xff20, 0xfe51, 0x5c, 0x100_17ff].into_iter().any(starts_nothing));
    }
}
