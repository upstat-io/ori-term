// Changed for Ori Term: input methods join later, and calls to them have a limit; see README.md.

// Important: all XIM calls need to happen from the same thread!

mod callbacks;
mod context;
mod inner;
mod input_method;
mod watch;

use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use calloop::ping::Ping;
use x11rb::connection::Connection;

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

use self::callbacks::*;
use self::context::ImeContext;
pub use self::context::ImeContextCreationError;
use self::inner::{close_im, ImeInner};
use self::input_method::PotentialInputMethods;
use self::watch::{Limit, Watch};
use super::{ffi, util, XConnection, XError};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum ImeEvent {
    Enabled,
    Start,
    Update(String, usize),
    End,
    Disabled,
}

pub type ImeReceiver = Receiver<ImeRequest>;
pub type ImeSender = Sender<ImeRequest>;
pub type ImeEventReceiver = Receiver<(ffi::Window, ImeEvent)>;
pub type ImeEventSender = Sender<(ffi::Window, ImeEvent)>;

/// Request to control XIM handler from the window.
pub enum ImeRequest {
    /// Set IME spot position for given `window_id`.
    Position(ffi::Window, i16, i16),

    /// Allow IME input for the given `window_id`.
    Allow(ffi::Window, bool),
}

#[derive(Debug)]
pub(crate) enum ImeCreationError {
    // Boxed to prevent large error type
    OpenFailure(Box<PotentialInputMethods>),
    SetDestroyCallbackFailed(#[allow(dead_code)] XError),
}

pub(crate) struct Ime {
    xconn: Arc<XConnection>,
    // The actual meat of this struct is boxed away, since it needs to have a fixed location in
    // memory so we can pass a pointer to it around.
    inner: Box<ImeInner>,
}

impl Ime {
    pub fn new(
        xconn: Arc<XConnection>,
        event_sender: ImeEventSender,
        waker: Ping,
    ) -> Result<Self, ImeCreationError> {
        let potential_input_methods = PotentialInputMethods::new(&xconn);
        let named = watch::named(std::env::var("XMODIFIERS").ok().as_deref());
        let asks = named.is_none();
        let watch = named.and_then(|name| {
            let setup = xconn.xcb_connection().setup();
            Watch::new(name, setup.resource_id_base, setup.resource_id_mask, waker)
                .map_err(|error| tracing::warn!("no input method can be used: {error}"))
                .ok()
        });

        let mut inner = {
            let mut inner =
                Box::new(ImeInner::new(xconn, potential_input_methods, event_sender, watch));
            let inner_ptr = Box::into_raw(inner);
            let client_data = inner_ptr as _;
            let destroy_callback =
                ffi::XIMCallback { client_data, callback: Some(xim_destroy_callback) };
            inner = unsafe { Box::from_raw(inner_ptr) };
            inner.destroy_callback = destroy_callback;
            inner
        };

        let xconn = Arc::clone(&inner.xconn);

        // Another program joins once it has shown that it answers: see `join`.
        let input_method = inner.potential_input_methods.open_im(&xconn, asks);

        let is_fallback = input_method.is_fallback();
        if let Some(input_method) = input_method.ok() {
            inner.is_fallback = is_fallback;
            unsafe {
                let result = set_destroy_callback(&xconn, input_method.im, &inner)
                    .map_err(ImeCreationError::SetDestroyCallbackFailed);
                if result.is_err() {
                    let _ = close_im(&xconn, input_method.im);
                }
                result?;
            }
            inner.im = Some(input_method);
            Ok(Ime { xconn, inner })
        } else {
            Err(ImeCreationError::OpenFailure(Box::new(inner.potential_input_methods)))
        }
    }

    /// While this is there, a call to the input method ends in time. None if no other program is
    /// asked.
    pub fn limit(&self) -> Option<Limit> {
        self.inner.watch.as_ref().filter(|_| !self.inner.is_fallback).map(Watch::limit)
    }

    /// Opens the input method that has shown that it answers, if there is one.
    pub fn join(&mut self) {
        // Not before a window has the keyboard: it is of no use until then, and one that stops
        // in the middle would keep the window from the screen.
        if self.inner.focused.is_none() {
            return;
        }
        let Some(watch) = self.inner.watch.as_ref().filter(|watch| watch.answers()) else { return };
        if !self.inner.is_fallback && !self.inner.is_destroyed {
            return;
        }
        // Several may have answered, and each of them may stop answering.
        if !watch.tries() {
            return;
        }
        let limit = watch.limit();
        let inner: *mut ImeInner = &mut *self.inner;
        // SAFETY: it is there, and nothing else uses it until this is done.
        let joined = unsafe { replace_im(inner, true) };
        drop(limit);
        match joined {
            // One that stopped answering in the middle is of no use.
            Ok(()) => {
                if let Some(watch) = &self.inner.watch {
                    watch.has_one();
                }
                self.settle();
            },
            // It may only have been slow, and answers once it goes on.
            Err(error) => {
                tracing::warn!("the input method was not opened: {error:?}");
                if let Some(watch) = &self.inner.watch {
                    watch.refused();
                    watch.look();
                }
            },
        }
    }

    /// Goes back to what is built in if a call was ended by its limit. Keys would wait each time.
    pub fn settle(&mut self) {
        let refused = self.inner.watch.as_ref().is_some_and(Watch::refused);
        if refused && !self.inner.is_fallback && !self.inner.is_destroyed {
            self.leave();
        }
    }

    fn leave(&mut self) {
        if let Some(watch) = &self.inner.watch {
            watch.leaves(true);
        }
        let limit = self.limit();
        let inner: *mut ImeInner = &mut *self.inner;
        // SAFETY: as in `join`.
        let replaced = unsafe { replace_im(inner, false) };
        drop(limit);
        if let Some(watch) = &self.inner.watch {
            watch.leaves(false);
            watch.refused();
        }
        match replaced {
            Ok(()) => self.inner.lost(),
            Err(error) => tracing::warn!("nothing took the place of the input method: {error:?}"),
        }
    }

    pub fn is_destroyed(&self) -> bool {
        self.inner.is_destroyed
    }

    // This pattern is used for various methods here:
    // Ok(_) indicates that nothing went wrong internally
    // Ok(true) indicates that the action was actually performed
    // Ok(false) indicates that the action is not presently applicable
    pub fn create_context(
        &mut self,
        window: ffi::Window,
        with_ime: bool,
    ) -> Result<bool, ImeContextCreationError> {
        let context = if self.is_destroyed() {
            // Create empty entry in map, so that when IME is rebuilt, this window has a context.
            None
        } else {
            let im = self.inner.im.as_ref().unwrap();

            // As in `replace_im`: a late error would be taken for one of this context.
            let _ = self.inner.xconn.sync_with_server();
            let limit = self.limit();
            let context = unsafe {
                ImeContext::new(
                    &self.inner.xconn,
                    im,
                    window,
                    None,
                    self.inner.event_sender.clone(),
                    with_ime,
                )
            };
            drop(limit);
            let context = match context {
                Ok(context) => context,
                // The input method has just left. A window opens without one too.
                Err(_) if !self.inner.is_fallback => {
                    self.leave();
                    if !self.inner.is_fallback {
                        return Ok(false);
                    }
                    return self.create_context(window, with_ime);
                },
                Err(error) => return Err(error),
            };

            let event = if context.is_allowed() { ImeEvent::Enabled } else { ImeEvent::Disabled };
            self.inner.event_sender.send((window, event)).expect("Failed to send enabled event");

            Some(context)
        };

        self.inner.contexts.insert(window, context);
        Ok(!self.is_destroyed())
    }

    pub fn get_context(&self, window: ffi::Window) -> Option<ffi::XIC> {
        if self.is_destroyed() {
            return None;
        }
        if let Some(Some(context)) = self.inner.contexts.get(&window) {
            Some(context.ic)
        } else {
            None
        }
    }

    pub fn remove_context(&mut self, window: ffi::Window) -> Result<bool, XError> {
        if let Some(Some(context)) = self.inner.contexts.remove(&window) {
            let limit = self.limit();
            // One that has just left may answer with an error. The context is gone all the same.
            let _ = unsafe { self.inner.destroy_ic_if_necessary(context.ic) };
            drop(limit);
            self.settle();
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn focus(&mut self, window: ffi::Window) -> Result<bool, XError> {
        self.inner.focused = Some(window);
        self.with_context(window, |context, xconn| {
            let _ = context.focus(xconn);
        })
    }

    pub fn unfocus(&mut self, window: ffi::Window) -> Result<bool, XError> {
        if self.inner.focused == Some(window) {
            self.inner.focused = None;
        }
        self.with_context(window, |context, xconn| {
            let _ = context.unfocus(xconn);
        })
    }

    /// An input method that has just left may answer with an error, which is no reason to end.
    fn with_context(
        &mut self,
        window: ffi::Window,
        does: impl FnOnce(&mut ImeContext, &Arc<XConnection>),
    ) -> Result<bool, XError> {
        if self.is_destroyed() {
            return Ok(false);
        }
        let limit = self.limit();
        let found = match self.inner.contexts.get_mut(&window) {
            Some(Some(context)) => {
                does(context, &self.xconn);
                true
            },
            _ => false,
        };
        drop(limit);
        self.settle();
        Ok(found)
    }

    pub fn send_xim_spot(&mut self, window: ffi::Window, x: i16, y: i16) {
        let _ = self.with_context(window, |context, xconn| context.set_spot(xconn, x as _, y as _));
    }

    pub fn set_ime_allowed(&mut self, window: ffi::Window, allowed: bool) {
        if self.is_destroyed() {
            return;
        }

        if let Some(&mut Some(ref mut context)) = self.inner.contexts.get_mut(&window) {
            if allowed == context.is_allowed() {
                return;
            }
        }

        // Remove context for that window.
        let _ = self.remove_context(window);

        // Create new context supporting IME input.
        let _ = self.create_context(window, allowed);
    }

    pub fn is_ime_allowed(&self, window: ffi::Window) -> bool {
        if self.is_destroyed() {
            false
        } else if let Some(Some(context)) = self.inner.contexts.get(&window) {
            context.is_allowed()
        } else {
            false
        }
    }
}

impl Drop for Ime {
    fn drop(&mut self) {
        let _limit = self.limit();
        unsafe {
            let _ = self.inner.destroy_all_contexts_if_necessary();
            let _ = self.inner.close_im_if_necessary();
        }
    }
}
