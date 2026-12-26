//! Large pieces of memory come from the system itself and go straight back. The system's
//! allocator keeps the last ones that were freed as ours, for good: 40 MB were left of the
//! first picture alone. It has a call to have them taken, and that does nothing.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::{copy_nonoverlapping, null_mut};

/// From here on a piece is rare, and worth two calls to the system.
const LARGE: usize = 1 << 20;
/// The smallest page of any Mac. The system aligns to at least that.
const PAGE: usize = 4 << 10;

struct Large;

fn is_large(layout: &Layout) -> bool {
    layout.size() >= LARGE && layout.align() <= PAGE
}

// SAFETY: which of the two a piece is from follows from its layout alone, and that is the same
// when it goes. Pieces do not overlap, since each is mapped or allocated for itself.
unsafe impl GlobalAlloc for Large {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !is_large(&layout) {
            // SAFETY: as the caller vouches.
            return unsafe { System.alloc(layout) };
        }
        // SAFETY: a mapping of its own, at a place that the system chooses.
        let piece = unsafe { libc::mmap(null_mut(), layout.size(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
        if piece == libc::MAP_FAILED { null_mut() } else { piece.cast() }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // What is mapped is zero, and takes nothing until it is written to.
        // SAFETY: as the caller vouches.
        if is_large(&layout) { unsafe { self.alloc(layout) } } else { unsafe { System.alloc_zeroed(layout) } }
    }

    unsafe fn dealloc(&self, piece: *mut u8, layout: Layout) {
        if is_large(&layout) {
            // SAFETY: it was mapped above with this size.
            unsafe { libc::munmap(piece.cast(), layout.size()) };
        } else {
            // SAFETY: as the caller vouches.
            unsafe { System.dealloc(piece, layout) }
        }
    }

    unsafe fn realloc(&self, piece: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller vouches for the size with this alignment.
        let wanted = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        if !is_large(&layout) && !is_large(&wanted) {
            // SAFETY: as the caller vouches.
            return unsafe { System.realloc(piece, layout, size) };
        }
        // SAFETY: both pieces hold at least what is copied, and the old one goes only then.
        unsafe {
            let new = self.alloc(wanted);
            if !new.is_null() {
                copy_nonoverlapping(piece, new, layout.size().min(size));
                self.dealloc(piece, layout);
            }
            new
        }
    }
}

#[global_allocator]
static ALLOCATOR: Large = Large;

#[cfg(test)]
mod tests {
    use super::*;

    /// What the system counts as ours, in bytes.
    fn ours() -> usize {
        // SAFETY: the system fills in what is of the size that the kind says.
        unsafe {
            let mut usage: libc::rusage_info_v2 = std::mem::zeroed();
            assert_eq!(libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, (&raw mut usage).cast()), 0);
            usage.ri_phys_footprint as usize
        }
    }

    #[test]
    fn a_large_piece_that_is_freed_is_ours_no_longer() {
        const SIZE: usize = 256 << 20;
        let before = ours();
        let piece = vec![1u8; SIZE];
        let with = ours();
        assert!(with > before + SIZE / 2, "{before} {with}");
        drop(piece);
        // Other tests run beside this one.
        assert!(ours() + SIZE / 2 < with, "{with} {}", ours());
    }

    #[test]
    fn what_grows_and_shrinks_past_the_limit_keeps_its_content() {
        let mut all: Vec<u32> = Vec::new();
        for i in 0..1_000_000 {
            all.push(i);
        }
        assert!(all.iter().copied().eq(0..1_000_000));
        all.truncate(1000);
        all.shrink_to_fit();
        assert!(all.iter().copied().eq(0..1000));
        assert!(vec![0u8; 3 * LARGE].iter().all(|b| *b == 0));
    }
}
