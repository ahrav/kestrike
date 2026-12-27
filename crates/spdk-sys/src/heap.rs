//! Per-thread counts of the bytes the crate's unit tests request from the allocator.
//!
//! The unit-test executable allocates through [`Counting`], which forwards each call to the system
//! allocator and adds the requested bytes to a count of the calling thread. [`asked`] reads that
//! count around a piece of work, so a case's reading holds the requests of its own thread alone.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

std::thread_local! {
    // Const initialization and the trivial drop of `Cell<usize>` keep `ASKED` access allocation-free.
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

struct Counting;

#[global_allocator]
static COUNTING: Counting = Counting;

/// `ask` counts the request when `ASKED.try_with` can access the calling thread's `ASKED`.
fn ask(bytes: usize) {
    let _ = ASKED.try_with(|asked| asked.set(asked.get().wrapping_add(bytes)));
}

// SAFETY: every method passes its arguments to `System` unchanged and returns `System`'s result, so
// each layout, block and size a caller gives or receives falls under `System`'s contract. The count's
// update uses allocation-free thread-local access and wrapping arithmetic, so counter overflow cannot
// unwind through the allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ask(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ask(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ask(size);
        unsafe { System.realloc(block, layout, size) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { System.dealloc(block, layout) }
    }
}

/// `asked` returns the result of `work` and the bytes `work` requested on this thread: the size of
/// each allocation and the new size of each reallocation. Bytes that `work` frees stay in the count.
pub(crate) fn asked<R>(work: impl FnOnce() -> R) -> (R, usize) {
    let before = ASKED.get();
    let result = work();
    (result, ASKED.get().wrapping_sub(before))
}
