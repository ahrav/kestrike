//! The allocator of the library's unit-test executable and the count it keeps.
//!
//! Every unit test of the library allocates through [`Counting`], which passes each call to the system
//! allocator and adds the bytes of a request to a count of the thread that made it. [`asked`] reads that
//! count around a piece of work, so a case reads what its own calls asked for whatever the cases on other
//! threads do. The module is compiled for tests alone: the binary and the executable of `tests/` allocate
//! from the system allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    // A constant initializer of a type with no destructor: a read or an update of the count asks
    // nothing of this allocator.
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

/// The system allocator with a count, for each thread, of the bytes the thread has requested.
struct Counting;

#[global_allocator]
static COUNTING: Counting = Counting;

/// Adds `bytes` to the thread's count, which wraps at the largest `usize`. An allocator must not unwind,
/// and neither `try_with` nor the wrapping sum panics; a request made where the thread's count cannot be
/// reached goes uncounted.
fn ask(bytes: usize) {
    let _ = ASKED.try_with(|asked| asked.set(asked.get().wrapping_add(bytes)));
}

// SAFETY: each method passes its arguments to `System` unchanged and returns `System`'s result. The
// layout a caller must give an allocation, the live block and its layout that a release or a
// reallocation takes, and the new size of a reallocation are therefore those of `System`'s contract, and
// so is the block a caller gets. No method unwinds: the count's update cannot panic and asks nothing of
// this allocator.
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

/// The result of `work` and the bytes its calls on this thread asked of the allocator: the sizes of its
/// allocations and the new size of each reallocation, whether or not `work` freed them. The count is
/// exact while `work` asks for fewer bytes than a `usize` holds.
pub(crate) fn asked<R>(work: impl FnOnce() -> R) -> (R, usize) {
    let before = ASKED.get();
    let result = work();
    (result, ASKED.get().wrapping_sub(before))
}

mod tests {
    use super::{ASKED, COUNTING, asked};
    use std::alloc::{GlobalAlloc, Layout};

    /// Each entry point of the allocator that hands out bytes adds what it was asked for: an allocation
    /// and a zeroed allocation their layout's size, a reallocation its whole new size. A release adds
    /// nothing.
    #[test]
    fn each_entry_point_counts_the_bytes_it_is_asked_for() {
        let layout = Layout::from_size_align(96, 8).unwrap();
        // SAFETY: the layout's size is not zero, and the block of each call is released once, by the
        // layout it was last given.
        unsafe {
            let (block, bytes) = asked(|| COUNTING.alloc(layout));
            assert!(!block.is_null());
            assert_eq!(bytes, 96, "an allocation");
            let (block, bytes) = asked(|| COUNTING.realloc(block, layout, 160));
            assert!(!block.is_null());
            assert_eq!(bytes, 160, "a reallocation");
            let grown = Layout::from_size_align(160, 8).unwrap();
            let ((), bytes) = asked(|| COUNTING.dealloc(block, grown));
            assert_eq!(bytes, 0, "a release");
            let (block, bytes) = asked(|| COUNTING.alloc_zeroed(layout));
            assert!(!block.is_null());
            assert_eq!(bytes, 96, "a zeroed allocation");
            COUNTING.dealloc(block, layout);
        }
    }

    /// A buffer that the work frees before it returns is counted: the count is of bytes requested, and a
    /// release takes nothing from it.
    #[test]
    fn a_buffer_freed_inside_the_window_is_counted() {
        let size = 1 << 20;
        let ((), bytes) = asked(|| drop(std::hint::black_box(Vec::<u8>::with_capacity(size))));
        assert!(
            bytes >= size,
            "{bytes} bytes counted for a buffer of {size}"
        );
    }

    /// The library's executable allocates through the counting allocator: a vector the work keeps is
    /// counted at its capacity or more.
    #[test]
    fn an_allocation_of_the_library_is_counted() {
        let (kept, bytes) = asked(|| std::hint::black_box(vec![7_u8; 4096]));
        assert!(
            bytes >= kept.capacity(),
            "{bytes} bytes counted for a vector of {}",
            kept.capacity()
        );
    }

    /// A window that starts 8 bytes under the largest count and asks for 96 reads 96: the count wraps and
    /// the window's difference wraps back. The case sets the count of a thread of its own.
    #[test]
    fn a_window_across_the_counts_wrap_reads_its_bytes() {
        let read = std::thread::spawn(|| {
            ASKED.set(usize::MAX - 7);
            let layout = Layout::from_size_align(96, 8).unwrap();
            // SAFETY: the layout's size is not zero, and the block is released once by that layout.
            let bytes = unsafe {
                let (block, bytes) = asked(|| COUNTING.alloc(layout));
                assert!(!block.is_null());
                COUNTING.dealloc(block, layout);
                bytes
            };
            (bytes, ASKED.get())
        })
        .join()
        .expect("the thread ends");
        assert_eq!(read, (96, 88));
    }
}
