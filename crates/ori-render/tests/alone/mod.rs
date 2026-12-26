//! The GPU for tests that draw, which run at once: one test at a time has it.

use ori_render::gpu::Gpu;
use ori_render::wgpu;
use std::cell::RefCell;
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// One for all tests: the loader of the drivers does not always live through being started by
/// several threads. Whoever has it is the only one with a device, as the software GPU of
/// Windows (`d3d10warp.dll`) at times reads memory that is not its own, and ends the program,
/// when several devices of a process are at work at once.
static ONE: Mutex<Option<wgpu::Instance>> = Mutex::new(None);

/// What is made with its device has to go before it, so it stands last wherever it is kept.
pub struct Alone {
    gpu: Gpu,
    _one: MutexGuard<'static, Option<wgpu::Instance>>,
}

impl Deref for Alone {
    type Target = Gpu;

    fn deref(&self) -> &Gpu {
        &self.gpu
    }
}

/// Whether there is nothing to draw with, which is so on a Mac in a virtual machine. It says so
/// and why, and the test is left out. Any other system has to have a device, if only one that the
/// processor plays, and its tests fail without.
pub fn is_missing() -> bool {
    if !cfg!(target_os = "macos") {
        return false;
    }
    let mut one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    let instance = one.get_or_insert_with(|| wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()));
    let Err(why) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return false };
    eprintln!("skipped: this Mac has no graphics device ({why})");
    true
}

/// Waits until no other test has it. A test that asks again while it has it gets the same, or it
/// would wait for itself; `failed` is then the one it gave first.
pub fn gpu(failed: impl Fn() + Send + Sync + 'static) -> Rc<Alone> {
    thread_local! {
        static MINE: RefCell<Weak<Alone>> = const { RefCell::new(Weak::new()) };
    }
    MINE.with_borrow_mut(|mine| {
        mine.upgrade().unwrap_or_else(|| {
            let mut one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
            let instance = one.get_or_insert_with(|| wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()));
            let alone = Rc::new(Alone { gpu: Gpu::new(instance, None, failed).unwrap(), _one: one });
            *mine = Rc::downgrade(&alone);
            alone
        })
    })
}
