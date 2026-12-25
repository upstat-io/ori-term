//! Work that takes long and needs nothing of the terminal. The terminal hands it out
//! and takes the result back, so that others can look at it in the meantime.

use super::Machine;
use crate::parser::Parser;
use std::sync::Arc;

type Then = Box<dyn FnOnce(&mut Machine) + Send>;

/// Something to be done before the terminal takes more bytes.
pub struct Work(Box<dyn FnOnce() -> Then + Send>);

/// What came of it.
pub struct Done(Then);

impl Work {
    /// Does it. The terminal need not be held for that.
    pub fn run(self) -> Done {
        Done((self.0)())
    }
}

/// The macros that are called.
pub(super) struct Calls {
    /// Which one is being printed, by a number of its own, or 0.
    now: u64,
    last: u64,
    /// Bytes that those called in one read may still print.
    left: usize,
}

impl Default for Calls {
    fn default() -> Self {
        Self { now: 0, last: 0, left: Self::MOST }
    }
}

impl Calls {
    /// Four bytes call as much as all of them may hold. Without a limit, what was read already
    /// could be printed for minutes after the program that wrote it is gone.
    const MOST: usize = 1 << 20;

    pub fn begin(&mut self) {
        self.left = Self::MOST;
    }

    pub fn is_printing(&self) -> bool {
        self.now != 0
    }
}

/// What a macro still has to print. It is read by itself, so nothing that it began is left open.
struct Called {
    number: u64,
    text: Arc<[u8]>,
    at: usize,
    parser: Parser,
}

impl Machine {
    /// Prints a macro (DECINVM). One of them calls no other, or a few bytes could ask for more
    /// than anybody can wait for.
    pub(super) fn call_macro(&mut self, number: u16) {
        let Some(text) = self.macros.as_ref().and_then(|m| m.text(number)).filter(|_| !self.calls.is_printing()) else { return };
        let Some(left) = self.calls.left.checked_sub(text.len()) else { return };
        let number = self.calls.last + 1;
        self.calls = Calls { now: number, last: number, left };
        self.aside(|| (), move |machine, ()| machine.print_called(Called { number, text, at: 0, parser: Parser::default() }));
    }

    /// Nothing more is printed of the macro that was called.
    pub(super) fn end_call(&mut self) {
        if self.calls.is_printing() {
            self.calls.now = 0;
            // Whoever reads it stops for that, and sees that it has ended.
            self.aside(|| (), |_, ()| ());
        }
    }

    /// Prints as much as nobody notices, and leaves the rest as work, with the work that this
    /// made before it. So the terminal is free in between.
    fn print_called(&mut self, mut called: Called) {
        const PIECE: usize = 4096;
        if self.work.is_none() && self.calls.now == called.number {
            let end = called.text.len().min(called.at + PIECE);
            called.at += called.parser.advance_some(self, &called.text[called.at..end]);
        }
        if self.calls.now != called.number {
            return;
        }
        if called.at == called.text.len() {
            // It ends what is open, as pictures come in part.
            called.parser.advance_some(self, b"\x18");
            self.calls.now = 0;
            return;
        }
        let before = self.work.take();
        self.work = Some(Work(Box::new(move || {
            let done = before.map(Work::run);
            Box::new(move |machine| {
                done.into_iter().for_each(|done| machine.finish(done));
                machine.print_called(called);
            })
        })));
    }

    /// Has `long` done by whoever feeds the terminal, and then goes on with its result.
    pub(super) fn aside<T: Send + 'static>(&mut self, long: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(&mut Self, T) + Send + 'static) {
        self.work = Some(Work(Box::new(move || {
            let result = long();
            Box::new(move |machine| then(machine, result))
        })));
    }

    /// Has something large given back likewise, once it is no longer needed.
    pub(super) fn let_go(&mut self, large: impl Send + 'static) {
        self.gone.push(Box::new(large));
    }

    /// What there is to do, if only to give memory back.
    pub(super) fn take_work(&mut self) -> Option<Work> {
        self.work.take().or_else(|| {
            let gone = self.take_gone();
            if gone.is_empty() {
                return None;
            }
            Some(Work(Box::new(move || {
                drop(gone);
                Box::new(|_| {})
            })))
        })
    }

    /// Everything that is no longer needed.
    pub(super) fn take_gone(&mut self) -> Vec<Box<dyn Send>> {
        let mut gone = std::mem::take(&mut self.gone);
        for screen in self.screens_mut() {
            let pictures = screen.graphics.let_go();
            if !pictures.is_empty() {
                gone.push(Box::new(pictures));
            }
        }
        gone
    }

    pub(super) fn finish(&mut self, done: Done) {
        (done.0)(self);
    }
}
