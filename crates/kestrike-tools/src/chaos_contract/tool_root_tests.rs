//! The cases run [`Refusing`] over the process's registered allocator, which in this test
//! executable is `heap::Counting`: under `heap::limited` it returns null for a request above the
//! thread's limit before it reaches the system allocator.

use std::alloc::{GlobalAlloc, Layout};
use std::io::Read as _;

use super::{EXHAUSTED, Refusing, arm};
use crate::heap::limited;

/// `Registered` forwards `GlobalAlloc` calls to the test executable's registered allocator.
struct Registered;

// SAFETY: each method passes its arguments to the function of `std::alloc` of the same name, whose
// contract is that of the registered allocator.
unsafe impl GlobalAlloc for Registered {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { std::alloc::alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { std::alloc::alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        unsafe { std::alloc::realloc(block, layout, size) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { std::alloc::dealloc(block, layout) }
    }
}

fn page() -> Layout {
    Layout::from_size_align(4096, 8).expect("a layout")
}

/// The armed case calls [`arm`] only in a forked child, so the parent stays unarmed. Each result
/// passes through `black_box`, so the optimizer keeps the call it comes from.
#[test]
fn an_unarmed_allocator_gives_its_caller_the_null_of_each_entry_point() {
    use std::hint::black_box;

    let heap = Refusing(Registered);
    let small = Layout::from_size_align(16, 8).expect("a layout");
    // SAFETY: each layout has a nonzero size; the one block the calls grant is released once by
    // the allocator using the original layout. A null `realloc` result leaves the block live.
    let nulls = limited(64, || unsafe {
        let block = black_box(heap.alloc(small));
        let nulls = [
            block.is_null(),
            black_box(heap.alloc(black_box(page()))).is_null(),
            black_box(heap.alloc_zeroed(black_box(page()))).is_null(),
            black_box(heap.realloc(block, small, black_box(4096))).is_null(),
        ];
        heap.dealloc(block, small);
        nulls
    });
    assert_eq!(nulls, [false, true, true, true]);
    // SAFETY: as above, with the granted block of a page released once.
    let granted = unsafe {
        let block = black_box(heap.alloc(black_box(page())));
        let granted = !block.is_null();
        heap.dealloc(block, page());
        granted
    };
    assert!(granted, "the same request is granted with the limit lifted");
}

/// `ended` forks, and the child puts `sink` on descriptor 2, arms the allocator and asks a
/// [`Refusing`] for a page under a limit of 64 bytes. `ended` gives the child's exit status.
fn ended(sink: &impl std::os::fd::AsRawFd) -> Option<i32> {
    let heap = Refusing(Registered);
    // SAFETY: the child of the fork calls `dup2`, `arm` (one `OnceLock` store of a constant),
    // the allocator, which handles the over-limit request on the armed refusal path before it
    // reaches the system allocator, and `_exit`. Each is safe in the child of a process with
    // other threads.
    let status = limited(64, || unsafe {
        let child = libc::fork();
        if child == 0 {
            libc::dup2(sink.as_raw_fd(), libc::STDERR_FILENO);
            arm(EXHAUSTED);
            let block = std::hint::black_box(heap.alloc(std::hint::black_box(page())));
            libc::_exit(if block.is_null() { 98 } else { 99 });
        }
        assert!(child > 0, "the fork");
        let mut status = 0;
        assert_eq!(libc::waitpid(child, &raw mut status, 0), child);
        status
    });
    libc::WIFEXITED(status).then(|| libc::WEXITSTATUS(status))
}

/// Under a limit of address space the frozen script ends with [`EXHAUSTED`] on standard error and
/// the exit status 2 (Python 3.9.25, a ledger of 120 MiB under 150,000 and 300,000 KiB).
#[test]
fn an_armed_allocator_ends_the_process_with_the_script_s_line_at_a_null() {
    let (mut reader, writer) = std::io::pipe().expect("a pipe");
    assert_eq!(ended(&writer), Some(2));
    drop(writer);
    let mut line = String::new();
    reader.read_to_string(&mut line).expect("the line is read");
    assert_eq!(line, EXHAUSTED);
    assert_eq!(
        EXHAUSTED,
        "validate_contract: the check itself failed and decided nothing: MemoryError: \n"
    );
}

#[test]
fn an_armed_allocator_whose_line_cannot_be_written_ends_120() {
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .expect("/dev/full opens");
    assert_eq!(ended(&full), Some(120));
}
