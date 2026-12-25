//! A lock that lets waiters in turn. A plain one may be retaken by the thread
//! that let go of it, so a program printing without pause could keep the
//! renderer from ever seeing the grid.

use std::sync::{Mutex, MutexGuard, PoisonError};

#[derive(Default)]
pub struct Fair<T> {
    next: Mutex<()>,
    value: Mutex<T>,
}

impl<T> Fair<T> {
    pub fn new(value: T) -> Self {
        Self { next: Mutex::new(()), value: Mutex::new(value) }
    }

    pub fn lock(&self) -> MutexGuard<'_, T> {
        // Whoever waits for the value holds this, and the one before cannot
        // queue again until they have it. A panic elsewhere leaves a grid that
        // is still worth showing.
        let _turn = self.next.lock().unwrap_or_else(PoisonError::into_inner);
        self.value.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
