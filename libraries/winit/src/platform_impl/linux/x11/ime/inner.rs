// Changed for Ori Term: knows the thread that watches input methods, and which window has the keyboard; see README.md.

use std::collections::HashMap;
use std::mem;
use std::sync::Arc;

use super::{ffi, XConnection, XError};

use super::context::ImeContext;
use super::input_method::{InputMethod, PotentialInputMethods};
use super::watch::Watch;
use crate::platform_impl::platform::x11::ime::{ImeEvent, ImeEventSender};

pub(crate) unsafe fn close_im(xconn: &Arc<XConnection>, im: ffi::XIM) -> Result<(), XError> {
    unsafe { (xconn.xlib.XCloseIM)(im) };
    xconn.check_errors()
}

pub(crate) unsafe fn destroy_ic(xconn: &Arc<XConnection>, ic: ffi::XIC) -> Result<(), XError> {
    unsafe { (xconn.xlib.XDestroyIC)(ic) };
    xconn.check_errors()
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Wish {
    pub allowed: bool,
    pub spot: Option<ffi::XPoint>,
}

pub(crate) struct ImeInner {
    pub xconn: Arc<XConnection>,
    pub im: Option<InputMethod>,
    pub potential_input_methods: PotentialInputMethods,
    pub contexts: HashMap<ffi::Window, Option<ImeContext>>,
    // WARNING: this is initially zeroed!
    pub destroy_callback: ffi::XIMCallback,
    pub event_sender: ImeEventSender,
    // Indicates whether or not the input method was destroyed on the server end
    // (i.e. if ibus/fcitx/etc. was terminated/restarted), or that none was opened yet.
    pub is_destroyed: bool,
    /// What windows asked for while none was open.
    pub wishes: HashMap<ffi::Window, Wish>,
    pub is_fallback: bool,
    /// Only if another program is wanted as the input method.
    pub watch: Option<Watch>,
    pub focused: Option<ffi::Window>,
}

impl ImeInner {
    pub(crate) fn new(
        xconn: Arc<XConnection>,
        potential_input_methods: PotentialInputMethods,
        event_sender: ImeEventSender,
        watch: Option<Watch>,
    ) -> Self {
        ImeInner {
            xconn,
            im: None,
            potential_input_methods,
            contexts: HashMap::new(),
            destroy_callback: unsafe { mem::zeroed() },
            event_sender,
            is_destroyed: true,
            wishes: HashMap::new(),
            is_fallback: false,
            watch,
            focused: None,
        }
    }

    pub fn focus(&self) {
        let context = self.focused.and_then(|window| self.contexts.get(&window));
        if let Some(Some(context)) = context {
            let _ = context.focus(&self.xconn);
        }
    }

    /// The input method that was open has left. What it was given to compose is gone with it,
    /// and as long as that stood there, keys would not be for the app.
    pub fn lost(&self) {
        if let Some(window) = self.focused {
            let _ = self.event_sender.send((window, ImeEvent::End));
        }
        if let Some(watch) = &self.watch {
            watch.look();
        }
    }

    pub unsafe fn close_im_if_necessary(&self) -> Result<bool, XError> {
        match self.im.as_ref() {
            Some(im) if !self.is_destroyed => unsafe { close_im(&self.xconn, im.im).map(|_| true) },
            _ => Ok(false),
        }
    }

    pub unsafe fn destroy_ic_if_necessary(&self, ic: ffi::XIC) -> Result<bool, XError> {
        if !self.is_destroyed {
            unsafe { destroy_ic(&self.xconn, ic) }.map(|_| true)
        } else {
            Ok(false)
        }
    }

    pub unsafe fn destroy_all_contexts_if_necessary(&self) -> Result<bool, XError> {
        for context in self.contexts.values().flatten() {
            unsafe { self.destroy_ic_if_necessary(context.ic)? };
        }
        Ok(!self.is_destroyed)
    }
}
