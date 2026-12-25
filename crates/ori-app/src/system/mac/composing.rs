//! What input methods hand over and the window library loses or tells twice.
//!
//! A Korean one ends a syllable with the key that comes after it, hands the syllable over,
//! and then the sign of that key by itself. The library takes the whole key for spent by
//! then, so the 5 of 가5 never comes. A space between words it composes and hands over at
//! once, and the library tells of the key as well.

use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{msg_send, sel};
use objc2_foundation::{NSRange, NSString};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

/// A key that is Alt with Option: what it gives alone, and whether Shift is held too.
pub type Chord = (char, bool);

/// What the last key had an input method hand over.
#[derive(Default)]
struct Given {
    /// What it had composed, which the library tells of.
    whole: Option<String>,
    /// What came after that, which it does not.
    left: String,
    /// What the key is if it is no text.
    chord: Option<Chord>,
    /// The same of keys before it. More of them may come before anybody asks.
    before: VecDeque<(String, Option<Chord>)>,
}

impl Given {
    fn begin(&mut self, chord: Option<Chord>) {
        let last = self.last();
        self.before.extend(last);
        (self.whole, self.chord) = (None, chord);
    }

    fn last(&mut self) -> Option<(String, Option<Chord>)> {
        (!self.left.is_empty()).then(|| (std::mem::take(&mut self.left), self.chord.take()))
    }

    fn insert(&mut self, text: &str, composed: bool) {
        if composed {
            self.whole = Some(text.into());
        } else if self.whole.is_some() && !text.chars().any(char::is_control) {
            self.left.push_str(text);
        }
    }

    fn has(&self, text: &str) -> bool {
        self.whole.as_deref() == Some(text) || !self.left.is_empty() && self.left == text
    }

    fn take(&mut self) -> Option<(String, Option<Chord>)> {
        self.before.pop_front().or_else(|| self.last())
    }
}

thread_local! {
    /// The system tells of text on the main thread alone.
    static GIVEN: RefCell<Given> = RefCell::default();
    static LIBRARY: Cell<Option<Imp>> = const { Cell::new(None) };
}

type Insert = unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject, NSRange);

/// Listens to what the views of the library are given.
pub fn listen() {
    let Some(method) = AnyClass::get(c"WinitView").and_then(|c| c.instance_method(sel!(insertText:replacementRange:))) else { return };
    // SAFETY: ours takes what the method takes, and hands all of it on.
    let library = unsafe { method.set_implementation(std::mem::transmute::<Insert, Imp>(insert)) };
    LIBRARY.set(Some(library));
}

unsafe extern "C-unwind" fn insert(view: *mut AnyObject, name: Sel, text: *mut AnyObject, range: NSRange) {
    // SAFETY: the system gives a live view and a string, plain or with attributes. Only the
    // second kind has a string inside.
    unsafe {
        let composed: bool = msg_send![view, hasMarkedText];
        let dressed: bool = msg_send![text, respondsToSelector: sel!(string)];
        let plain: *const NSString = if dressed { msg_send![text, string] } else { text.cast() };
        let plain = (*plain).to_string();
        GIVEN.with_borrow_mut(|g| g.insert(&plain, composed));
        if let Some(library) = LIBRARY.get() {
            std::mem::transmute::<Imp, Insert>(library)(view, name, text, range);
        }
    }
}

/// Another key is pressed.
pub fn begin(chord: Option<Chord>) {
    GIVEN.with_borrow_mut(|g| g.begin(chord));
}

/// Whether this key press only says again what an input method has handed over for it.
pub fn was_given(text: &str) -> bool {
    GIVEN.with_borrow(|g| g.has(text))
}

/// What the library did not tell of, and the key instead of it if Option is Alt. Each comes once, the oldest first.
pub fn left_over() -> Option<(String, Option<Chord>)> {
    GIVEN.with_borrow_mut(Given::take)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sign_after_a_syllable_is_not_lost() {
        let mut g = Given::default();
        g.insert("가", true);
        assert_eq!(g.take(), None);
        g.insert("5", false);
        assert_eq!(g.take(), Some(("5".into(), None)));
        assert_eq!(g.take(), None, "it comes once");
    }

    #[test]
    fn keys_that_follow_at_once_do_not_push_it_out() {
        let mut g = Given::default();
        for (key, chord) in [("5", None), ("b", Some(('b', true)))] {
            g.begin(chord);
            g.insert("가", true);
            g.insert(key, false);
        }
        g.begin(None);
        assert!(!g.has("b"), "that was another key");
        assert_eq!([g.take(), g.take(), g.take()], [Some(("5".into(), None)), Some(("b".into(), Some(('b', true)))), None]);
    }

    #[test]
    fn a_space_between_words_comes_once() {
        let mut g = Given::default();
        g.insert(" ", true);
        assert!(g.has(" ") && !g.has("a") && g.take().is_none());
    }

    #[test]
    fn plain_keys_are_left_to_the_library() {
        let mut g = Given::default();
        g.insert("a", false);
        assert!(!g.has("a") && g.take().is_none());
        g.insert("가", true);
        g.insert("\r", false);
        assert_eq!(g.take(), None, "a key that is no text comes as a key");
    }

    #[test]
    fn option_as_alt_ends_a_syllable_too() {
        let mut g = Given { chord: Some(('b', false)), ..Given::default() };
        g.insert("가", true);
        g.insert("b", false);
        assert_eq!(g.take(), Some(("b".into(), Some(('b', false)))));
    }
}
