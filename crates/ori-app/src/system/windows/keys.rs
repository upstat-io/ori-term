//! A key that counts whatever program has the keyboard.

use crate::keys::Chord;
use anyhow::{Context, Result, bail};
use ori_vt::input::{Key, Mods, Named};
use std::sync::mpsc::sync_channel;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, VK_DELETE, VK_END, VK_ESCAPE, VK_F1, VK_HOME, VK_INSERT, VK_NEXT, VK_PRIOR, VK_RETURN, VK_TAB, VkKeyScanW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, PostThreadMessageW, WM_HOTKEY, WM_QUIT};

/// Told of each press. The system refuses a key at once if it does.
pub type Tell = Box<dyn Fn(Result<Option<String>, String>) + Send>;

fn code(key: Key) -> Option<u16> {
    match key {
        Key::Char(c) | Key::Keypad(c) => {
            let mut units = [0; 2];
            let &mut [unit] = c.encode_utf16(&mut units) else { return None };
            // SAFETY: takes and gives a number.
            let found = unsafe { VkKeyScanW(unit) };
            (found != -1).then_some(found as u16 & 0xff)
        }
        Key::Named(key) => Some(match key {
            Named::Enter => VK_RETURN,
            Named::Tab => VK_TAB,
            Named::Escape => VK_ESCAPE,
            Named::Insert => VK_INSERT,
            Named::Delete => VK_DELETE,
            Named::Home => VK_HOME,
            Named::End => VK_END,
            Named::PageUp => VK_PRIOR,
            Named::PageDown => VK_NEXT,
            key => VK_F1 + key.name().strip_prefix('f')?.parse::<u16>().ok().filter(|n| (1..=24).contains(n))? - 1,
        }),
    }
}

/// Lets go of the key when it goes.
pub struct Claim {
    /// The thread that hears of it.
    thread: u32,
}

impl Claim {
    pub fn new(chord: Chord, tell: Tell) -> Result<Self> {
        if chord.key() == Some(Key::Named(Named::F12)) {
            // The system takes it without a word, and nobody hears of it again.
            bail!("Windows reserves F12 for debugging tools");
        }
        let key = chord.key().and_then(code).context("not in the current keyboard layout")?;
        let names = [(Mods::CTRL, MOD_CONTROL), (Mods::ALT, MOD_ALT), (Mods::SHIFT, MOD_SHIFT), (Mods::SUPER, MOD_WIN)];
        let mods = names.iter().filter(|(m, _)| chord.mods().has(*m)).fold(MOD_NOREPEAT, |all, (_, mask)| all | mask);
        let (said, begun) = sync_channel(1);
        std::thread::Builder::new().name("key".into()).stack_size(1 << 17).spawn(move || {
            // SAFETY: without a window, the presses are told to this thread, which reads its
            // messages into a struct of its own.
            unsafe {
                let taken = RegisterHotKey(std::ptr::null_mut(), 1, mods, key.into()) != 0;
                let _ = said.send(taken.then(|| GetCurrentThreadId()));
                let mut message = MSG::default();
                while taken && GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    if message.message == WM_HOTKEY {
                        tell(Ok(None));
                    }
                }
            }
        })?;
        match begun.recv() {
            Ok(Some(thread)) => Ok(Self { thread }),
            _ => bail!("already used system-wide by another program"),
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        // SAFETY: takes numbers. The key goes with the thread.
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
    }
}
