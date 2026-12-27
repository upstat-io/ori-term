// Changed for Ori Term: an input method is opened only once it answers, and may leave; see README.md.

use std::collections::HashMap;
use std::os::raw::c_char;
use std::ptr;
use std::sync::Arc;

use super::{ffi, XConnection, XError};

use super::context::{ImeContext, ImeContextCreationError};
use super::inner::{close_im, ImeInner};
use super::input_method::PotentialInputMethods;

pub(crate) unsafe fn xim_set_callback(
    xconn: &Arc<XConnection>,
    xim: ffi::XIM,
    field: *const c_char,
    callback: *mut ffi::XIMCallback,
) -> Result<(), XError> {
    // It's advisable to wrap variadic FFI functions in our own functions, as we want to minimize
    // access that isn't type-checked.
    unsafe { (xconn.xlib.XSetIMValues)(xim, field, callback, ptr::null_mut::<()>()) };
    xconn.check_errors()
}

pub(crate) unsafe fn set_destroy_callback(
    xconn: &Arc<XConnection>,
    im: ffi::XIM,
    inner: &ImeInner,
) -> Result<(), XError> {
    unsafe {
        xim_set_callback(
            xconn,
            im,
            ffi::XNDestroyCallback_0.as_ptr() as *const _,
            &inner.destroy_callback as *const _ as *mut _,
        )
    }
}

#[derive(Debug)]
#[allow(clippy::enum_variant_names)]
pub(crate) enum ReplaceImError {
    // Boxed to prevent large error type
    MethodOpenFailed(#[allow(dead_code)] Box<PotentialInputMethods>),
    ContextCreationFailed(#[allow(dead_code)] ImeContextCreationError),
    SetDestroyCallbackFailed(#[allow(dead_code)] XError),
}

// Attempt to replace current IM (which may or may not be presently valid) with a new one. This
// includes replacing all existing input contexts and free'ing resources as necessary. This only
// modifies existing state if all operations succeed.
//
// `asks` allows another program, and with it waiting: see `PotentialInputMethods::open_im`.
pub(crate) unsafe fn replace_im(inner: *mut ImeInner, asks: bool) -> Result<(), ReplaceImError> {
    let xconn = unsafe { &(*inner).xconn };
    // An error from talking to the input method before would be taken for a failure of the new
    // one. It may still be on its way, as for a key that was sent to a window that is gone, so
    // this waits until the X server has answered all. The input method has no part in that.
    let _ = xconn.sync_with_server();

    let (new_im, is_fallback) = {
        let new_im = unsafe { (*inner).potential_input_methods.open_im(xconn, asks) };
        let is_fallback = new_im.is_fallback();
        if asks && is_fallback && unsafe { !(*inner).is_destroyed } {
            // That is what there is already.
            if let Some(im) = new_im.ok() {
                let _ = unsafe { close_im(xconn, im.im) };
            }
            return Err(ReplaceImError::MethodOpenFailed(Box::new(unsafe {
                (*inner).potential_input_methods.clone()
            })));
        }
        (
            new_im.ok().ok_or_else(|| {
                ReplaceImError::MethodOpenFailed(Box::new(unsafe {
                    (*inner).potential_input_methods.clone()
                }))
            })?,
            is_fallback,
        )
    };

    // It's important to always set a destroy callback, since there's otherwise potential for us
    // to try to use or free a resource that's already been destroyed on the server.
    {
        let result = unsafe { set_destroy_callback(xconn, new_im.im, &*inner) };
        if result.is_err() {
            let _ = unsafe { close_im(xconn, new_im.im) };
        }
        result
    }
    .map_err(ReplaceImError::SetDestroyCallbackFailed)?;

    let mut new_contexts = HashMap::new();
    for (window, old_context) in unsafe { (*inner).contexts.iter() } {
        let wish = unsafe { (*inner).wishes.get(window).copied().unwrap_or_default() };
        let spot = old_context.as_ref().map(|old_context| old_context.ic_spot).or(wish.spot);

        // Check if the IME was allowed on that context.
        let is_allowed =
            old_context.as_ref().map_or(wish.allowed, |old_context| old_context.is_allowed());

        let new_context = {
            let result = unsafe {
                ImeContext::new(
                    xconn,
                    &new_im,
                    *window,
                    spot,
                    (*inner).event_sender.clone(),
                    is_allowed,
                )
            };
            if result.is_err() {
                let _ = unsafe { close_im(xconn, new_im.im) };
            }
            result.map_err(ReplaceImError::ContextCreationFailed)?
        };
        new_contexts.insert(*window, Some(new_context));
    }

    // If we've made it this far, everything succeeded.
    unsafe {
        let _ = (*inner).destroy_all_contexts_if_necessary();
        let _ = (*inner).close_im_if_necessary();
        (*inner).im = Some(new_im);
        (*inner).contexts = new_contexts;
        (*inner).wishes = HashMap::new();
        (*inner).is_destroyed = false;
        (*inner).is_fallback = is_fallback;
        // The new context does not know yet that its window has the keyboard. Without that it
        // hears no key, or not where the cursor is.
        (*inner).focus();
    }
    Ok(())
}

// This callback is triggered when the input method is closed on the server end. When this
// happens, XCloseIM/XDestroyIC doesn't need to be called, as the resources have already been
// free'd (attempting to do so causes our connection to freeze).
pub unsafe extern "C" fn xim_destroy_callback(
    xim: ffi::XIM,
    client_data: ffi::XPointer,
    // This field is unsupplied.
    _call_data: ffi::XPointer,
) {
    let inner: *mut ImeInner = client_data as _;
    // One that was let go of already may tell of its end later.
    if !inner.is_null() && unsafe { (*inner).im.as_ref().is_some_and(|im| im.im == xim) } {
        unsafe { (*inner).is_destroyed = true };
        if unsafe { !(*inner).is_fallback } {
            // Attempt to open fallback input method.
            match unsafe { replace_im(inner, false) } {
                Ok(()) => unsafe { (*inner).lost() },
                // Keys come without one too, and libxkbcommon composes. libX11 calls this, so a
                // panic could not unwind and would end the app at once.
                Err(err) => {
                    tracing::warn!("nothing took the place of the input method: {err:?}");
                    unsafe { (*inner).lost() };
                },
            }
        }
    }
}
