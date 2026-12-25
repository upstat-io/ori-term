//! What was worked out for a text, kept for as long as it is asked for again.

use std::collections::HashMap;

/// What an entry takes besides its text and what belongs to it: its place in the table and
/// the blocks of memory.
const EACH: usize = 96;

struct Kept<V, const KINDS: usize> {
    /// By kind.
    texts: [HashMap<Box<str>, V>; KINDS],
    bytes: usize,
}

impl<V, const KINDS: usize> Default for Kept<V, KINDS> {
    fn default() -> Self {
        Self { texts: std::array::from_fn(|_| HashMap::new()), bytes: 0 }
    }
}

/// Holds up to twice `MOST` bytes. When the new ones fill their share they become the old
/// ones, and the old ones go. One that is asked for again before that is new again, so what is
/// in use stays, and nothing has to be put in order when it is.
pub struct Recent<V, const KINDS: usize, const MOST: usize> {
    new: Kept<V, KINDS>,
    old: Kept<V, KINDS>,
}

impl<V, const KINDS: usize, const MOST: usize> Default for Recent<V, KINDS, MOST> {
    fn default() -> Self {
        Self { new: Kept::default(), old: Kept::default() }
    }
}

impl<V: Clone, const KINDS: usize, const MOST: usize> Recent<V, KINDS, MOST> {
    /// `size` says how many bytes belong to a value besides itself.
    pub fn get(&mut self, kind: usize, text: &str, size: impl Fn(&V) -> usize) -> Option<V> {
        if let Some(value) = self.new.texts[kind].get(text) {
            return Some(value.clone());
        }
        let (text, value) = self.old.texts[kind].remove_entry(text)?;
        let size = size(&value);
        self.keep(kind, text, value.clone(), size);
        Some(value)
    }

    pub fn keep(&mut self, kind: usize, text: Box<str>, value: V, size: usize) {
        let bytes = text.len() + size + EACH;
        if self.new.bytes + bytes > MOST {
            self.old = std::mem::take(&mut self.new);
        }
        self.new.bytes += bytes;
        self.new.texts[kind].insert(text, value);
    }

    /// How many are kept, and in how many bytes.
    pub fn size(&self) -> (usize, usize) {
        let count = [&self.new, &self.old].into_iter().flat_map(|k| &k.texts).map(HashMap::len).sum();
        (count, self.new.bytes + self.old.bytes)
    }
}
