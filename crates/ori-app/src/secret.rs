//! When other programs are kept from reading what is typed here: while a password is asked
//! for, always, or never. The system does it for the whole desktop, and the person's tools
//! for shortcuts and text stand still meanwhile. So it is held only as long as a window of
//! ours has the keyboard, and what is said here is asked anew after everything that happens.

use crate::keys::Private;
use ori_mux::ContentId;
use ori_vt::input::{Key, Kind, Mods, Named};
use std::time::{Duration, Instant};

/// A program takes a moment to show again what is typed, and may be silent after that: sudo
/// ends the line first.
const MOMENT: Duration = Duration::from_millis(100);

/// What is held, and for which pane.
struct Held<T> {
    content: ContentId,
    /// Given back when this goes.
    _lock: T,
}

/// `T` is what the system gives.
pub struct Privacy<T> {
    held: Option<Held<T>>,
    /// When to look once more though nothing happened.
    pub look: Option<Instant>,
}

impl<T> Default for Privacy<T> {
    fn default() -> Self {
        Self { held: None, look: None }
    }
}

impl<T> Privacy<T> {
    /// Holds it for the pane with the keyboard, or gives it back. `keyboard` is none while no
    /// window of ours has it. `hides` says whether the program there reads a line without
    /// showing it, and is asked only where that counts. Says whether anything changed.
    pub fn settle(&mut self, private: Private, keyboard: Option<ContentId>, hides: impl FnOnce(ContentId) -> bool, keep: impl FnOnce() -> Option<T>) -> bool {
        let wanted = keyboard.filter(|c| match private {
            Private::Off => false,
            Private::Always => true,
            Private::Passwords => hides(*c),
        });
        let before = self.held();
        if wanted == before {
            return false;
        }
        self.held = match (wanted, self.held.take()) {
            // It goes on for another pane, without a gap in which somebody could read.
            (Some(content), Some(held)) => Some(Held { content, ..held }),
            (Some(content), None) => keep().map(|lock| Held { content, _lock: lock }),
            (None, _) => None,
        };
        if self.held.is_none() {
            self.look = None;
        }
        self.held() != before
    }

    /// The pane that it is held for.
    pub fn held(&self) -> Option<ContentId> {
        self.held.as_ref().map(|h| h.content)
    }

    /// A key went to the program. After one that may end the line there is one look, and none
    /// after that before something happens again.
    pub fn stir(&mut self, private: Private, ends: bool, now: Instant) {
        if ends && self.held.is_some() && private == Private::Passwords {
            self.look = Some(now + MOMENT);
        }
    }
}

/// Whether a key may end a line that is read: Enter, or Ctrl with a letter.
pub fn ends(key: Key, mods: Mods, kind: Kind) -> bool {
    kind == Kind::Press && (matches!(key, Key::Named(Named::Enter | Named::KeypadEnter)) || mods.has(Mods::CTRL) && matches!(key, Key::Char(_)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Counts as the system does.
    struct Lock(Rc<Cell<i32>>);

    impl Drop for Lock {
        fn drop(&mut self) {
            self.0.set(self.0.get() - 1);
        }
    }

    struct Trial {
        privacy: Privacy<Lock>,
        count: Rc<Cell<i32>>,
    }

    impl Trial {
        fn new() -> Self {
            Self { privacy: Privacy::default(), count: Rc::default() }
        }

        /// How often it is held once this is so.
        fn then(&mut self, private: Private, keyboard: Option<u64>, hides: bool) -> i32 {
            let count = self.count.clone();
            self.privacy.settle(private, keyboard.map(ContentId), |_| hides, || {
                count.set(count.get() + 1);
                Some(Lock(count.clone()))
            });
            self.count.get()
        }
    }

    #[test]
    fn it_is_held_while_a_password_is_read_and_given_back_after() {
        let mut t = Trial::new();
        let private = Private::Passwords;
        assert_eq!([t.then(private, Some(1), false), t.then(private, Some(1), true), t.then(private, Some(1), true)], [0, 1, 1], "once, however often it is asked");
        assert_eq!(t.then(private, Some(1), false), 0);
    }

    #[test]
    fn it_is_given_back_with_the_keyboard() {
        for private in [Private::Passwords, Private::Always] {
            let mut t = Trial::new();
            assert_eq!(t.then(private, Some(1), true), 1);
            // Another program has the keyboard, the window closed, or the program in the pane died.
            assert_eq!(t.then(private, None, true), 0);
            assert_eq!(t.then(private, Some(1), true), 1, "and it is back with it");
            // The app ends.
            let count = t.count.clone();
            drop(t);
            assert_eq!(count.get(), 0);
        }
    }

    #[test]
    fn another_tab_has_its_own_answer() {
        let mut t = Trial::new();
        assert_eq!(t.then(Private::Passwords, Some(1), true), 1);
        assert_eq!(t.then(Private::Passwords, Some(2), false), 0, "a tab that asks nothing");
        assert_eq!(t.then(Private::Passwords, Some(1), true), 1);
        assert_eq!(t.then(Private::Passwords, Some(2), true), 1, "not twice for two that ask");
        assert_eq!(t.privacy.held(), Some(ContentId(2)));
    }

    #[test]
    fn the_setting_counts_at_once() {
        let mut t = Trial::new();
        assert_eq!([t.then(Private::Always, Some(1), false), t.then(Private::Passwords, Some(1), false), t.then(Private::Always, Some(1), false), t.then(Private::Off, Some(1), true)], [1, 0, 1, 0]);
    }

    #[test]
    fn there_is_one_look_after_a_line_and_only_while_it_is_held() {
        let (mut t, now) = (Trial::new(), Instant::now());
        t.privacy.stir(Private::Passwords, true, now);
        assert_eq!(t.privacy.look, None);
        t.then(Private::Passwords, Some(1), true);
        t.privacy.stir(Private::Passwords, false, now);
        assert_eq!(t.privacy.look, None, "a letter ends nothing");
        t.privacy.stir(Private::Passwords, true, now);
        assert_eq!(t.privacy.look, Some(now + MOMENT));
        // Seen to be over before that, there is nothing left to look for.
        t.then(Private::Passwords, Some(1), false);
        assert_eq!(t.privacy.look, None);
        // Nothing can end it while it is always so.
        t.then(Private::Always, Some(1), true);
        t.privacy.stir(Private::Always, true, now);
        assert_eq!(t.privacy.look, None);
    }

    #[test]
    fn enter_and_control_may_end_a_line_and_letters_do_not() {
        let char = |c, mods| ends(Key::Char(c), mods, Kind::Press);
        let enter = |kind| ends(Key::Named(Named::Enter), Mods::default(), kind);
        assert_eq!([enter(Kind::Press), enter(Kind::Release), char('c', Mods::CTRL), char('c', Mods::default())], [true, false, true, false]);
    }
}
