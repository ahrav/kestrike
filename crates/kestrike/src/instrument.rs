//! Per-thread heap counters for allocation-free hot-path tests.
//!
//! [`CountingAlloc`] forwards every call to the system allocator and counts
//! `alloc`, `alloc_zeroed` and `realloc` as allocations and `dealloc` as
//! frees, on the calling thread, with the bytes each call requests. The
//! crate's tests install it as the global allocator. A test build with debug
//! assertions on also compiles two refusals. One is one-shot: a thread arms
//! it, and its next `alloc`, `alloc_zeroed` or `realloc` returns null, or the
//! one behind a count of such calls that the thread lets through first. The
//! other covers the process: while a case holds it set, each such call of
//! every thread returns null. Such a build also compiles a watch: while a
//! thread holds one, each of its frees reads one flag ahead of the free. A
//! test build with
//! debug assertions off forwards every call to the system allocator.
//!
//! Per-thread counters prevent concurrent tests from affecting one another.
//! A hit path is allocation-free when the count around it is unchanged on
//! the thread that ran it. An uninstalled allocator leaves every count zero.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// A system allocator that counts allocations per thread.
pub struct CountingAlloc;

thread_local! {
    // Const-initialized with types that have no destructor, so the first
    // access neither allocates nor registers a TLS destructor on a target
    // whose thread locals are native (`#[thread_local]`). A target that
    // emulates them through OS keys boxes the value on first access, but
    // `std` takes that box from `System` directly, not from the global
    // allocator, so the count is not re-entered there either.
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    static DEALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    static REALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    static ALLOCATED_BYTES: Cell<usize> = const { Cell::new(0) };
    static DEALLOCATED_BYTES: Cell<usize> = const { Cell::new(0) };
    static LIVE_BYTES: Cell<usize> = const { Cell::new(0) };
    static PEAK_BYTES: Cell<usize> = const { Cell::new(0) };
}

fn live(grown: usize, shrunk: usize) {
    LIVE_BYTES.with(|live| {
        let now = live.get().wrapping_add(grown).wrapping_sub(shrunk);
        live.set(now);
        PEAK_BYTES.with(|peak| peak.set(peak.get().max(now)));
    });
}

fn bump(bytes: usize) {
    ALLOCATIONS.with(|count| count.set(count.get() + 1));
    ALLOCATED_BYTES.with(|total| total.set(total.get().wrapping_add(bytes)));
}

/// Heap allocation calls (`alloc`, `alloc_zeroed`, `realloc`) made so far by
/// the current thread through [`CountingAlloc`]; zero if it is not the
/// global allocator. A call counts whether or not it succeeds, and a
/// `realloc` counts here and not in [`deallocations`].
pub fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

/// Heap `dealloc` calls made so far by the current thread through
/// [`CountingAlloc`]; zero if it is not the global allocator.
pub fn deallocations() -> usize {
    DEALLOCATIONS.with(Cell::get)
}

/// Reallocations, also counted as allocations.
pub fn reallocations() -> usize {
    REALLOCATIONS.with(Cell::get)
}

/// Bytes the current thread's allocations requested so far, a `realloc`
/// counting its new size; the count wraps at `usize::MAX`.
pub fn allocated_bytes() -> usize {
    ALLOCATED_BYTES.with(Cell::get)
}

/// Bytes the current thread's `dealloc` calls freed so far; the count wraps
/// at `usize::MAX`.
pub fn deallocated_bytes() -> usize {
    DEALLOCATED_BYTES.with(Cell::get)
}

/// Net bytes this thread's successful allocations and reallocations took
/// less those its frees returned, a `realloc` replacing its old size with its
/// new one; a block freed on another thread counts there. The count wraps at
/// `usize::MAX`, so two readings compare by `wrapping_sub`.
pub fn live_bytes() -> usize {
    LIVE_BYTES.with(Cell::get)
}

/// The most [`live_bytes`] reached on the current thread since the last
/// [`reset_peak`], or since the thread began. Live bytes compare as
/// unsigned values, so a thread that frees another thread's allocations
/// reads a wrapped peak; the measuring thread calls `reset_peak` first.
pub fn peak_bytes() -> usize {
    PEAK_BYTES.with(Cell::get)
}

/// Restarts [`peak_bytes`] at the current live bytes.
pub fn reset_peak() {
    PEAK_BYTES.with(|peak| peak.set(live_bytes()));
}

/// Runs `work` and leaves the current thread's allocation count as it was
/// before, so a test fixture standing in for a device keeps its own
/// allocations out of a measured path; the byte counters keep what `work`
/// allocates and frees.
#[cfg(test)]
pub(crate) fn unmeasured<R>(work: impl FnOnce() -> R) -> R {
    let before = allocations();
    let result = work();
    ALLOCATIONS.with(|count| count.set(before));
    result
}

/// Sets every counter of the current thread to zero. A forked child
/// inherits its parent's counts; resetting them before its first measured
/// window keeps the parent's prefix out of the child's readings.
#[cfg(test)]
pub(crate) fn rebaseline() {
    for counter in [
        &ALLOCATIONS,
        &DEALLOCATIONS,
        &REALLOCATIONS,
        &ALLOCATED_BYTES,
        &DEALLOCATED_BYTES,
        &LIVE_BYTES,
    ] {
        counter.with(|count| count.set(0));
    }
}

/// Runs `work` against `budget` and returns its result with the bytes it
/// charged and the bytes it allocated on this thread.
#[cfg(test)]
pub(crate) fn charged<R>(
    budget: &mut crate::storage::EngineBudget,
    work: impl FnOnce(&mut crate::storage::EngineBudget) -> R,
) -> (R, usize, usize) {
    let (used, bytes) = (budget.used(), allocated_bytes());
    let result = work(budget);
    (result, budget.used() - used, allocated_bytes() - bytes)
}

#[cfg(test)]
#[cfg(debug_assertions)]
thread_local! {
    /// The allocation calls the armed refusal lets through ahead of the one
    /// it refuses; `None` while no refusal is armed.
    static REFUSE_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
    static REFUSALS: Cell<usize> = const { Cell::new(0) };
}

/// Arms one refusal on the current thread: its next `alloc`, `alloc_zeroed`
/// or `realloc` through [`CountingAlloc`] returns null and disarms the
/// refusal. An infallible allocation that meets the refusal aborts the
/// process, so the caller arms it immediately before a fallible reservation
/// and calls [`refusals`] immediately after the reservation.
#[cfg(test)]
#[cfg(debug_assertions)]
pub(crate) fn refuse_next() {
    refuse_after(0);
}

/// Arms one refusal on the current thread behind `passed` allocation calls:
/// the thread's next `passed` calls of `alloc`, `alloc_zeroed` or `realloc`
/// through [`CountingAlloc`] reach the system allocator, and the call behind
/// them returns null and disarms the refusal. That holds unless the refusal
/// of the whole process is set ([`refuse_every`]): while it stands, each such
/// call returns null, the `passed` calls among them. The refused call is to
/// be a fallible reservation, as for [`refuse_next`], so the caller arms the
/// refusal immediately before a run of reservations whose count it knows and
/// calls [`refusals`] immediately after them, which disarms a refusal that
/// the run did not reach.
#[cfg(test)]
#[cfg(debug_assertions)]
pub(crate) fn refuse_after(passed: usize) {
    REFUSE_AFTER.with(|armed| armed.set(Some(passed)));
}

/// Disarms a pending refusal and returns the number of refusals that have
/// fired on the current thread.
#[cfg(test)]
#[cfg(debug_assertions)]
pub(crate) fn refusals() -> usize {
    REFUSE_AFTER.with(|armed| armed.set(None));
    REFUSALS.with(Cell::get)
}

#[cfg(test)]
#[cfg(debug_assertions)]
fn refused() -> bool {
    let fired = REFUSE_AFTER.with(|armed| match armed.get() {
        Some(0) => {
            armed.set(None);
            true
        }
        Some(passed) => {
            armed.set(Some(passed - 1));
            false
        }
        None => false,
    });
    let fired = fired || REFUSE_EVERY.load(std::sync::atomic::Ordering::SeqCst);
    if fired {
        REFUSALS.with(|count| count.set(count.get() + 1));
    }
    fired
}

/// Whether every thread's allocations are refused ([`refuse_every`]).
#[cfg(test)]
#[cfg(debug_assertions)]
static REFUSE_EVERY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Sets or lifts the refusal of every allocation of the process: while it
/// stands, each `alloc`, `alloc_zeroed` and `realloc` of every thread
/// through [`CountingAlloc`] returns null, and a free goes through as
/// ever. An infallible allocation that meets the refusal aborts the
/// process, so a case sets it in a child process of its own, around a path
/// on which no thread may allocate, and lifts it ahead of its own next
/// allocation.
#[cfg(test)]
#[cfg(debug_assertions)]
pub(crate) fn refuse_every(refused: bool) {
    REFUSE_EVERY.store(refused, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
#[cfg(debug_assertions)]
thread_local! {
    /// The flag each free of the current thread reads while a watch stands,
    /// with the frees the watch met so far and those of them that read the
    /// flag clear; `None` while no watch stands.
    static WATCH: Cell<Option<(&'static std::sync::atomic::AtomicBool, usize, usize)>> =
        const { Cell::new(None) };
}

/// Starts a watch on the current thread: until [`watched`] ends it, each
/// `dealloc` of the thread through [`CountingAlloc`] loads `flag` ahead of
/// its free and counts the free, and counts it again where the flag read
/// clear. A case holds the order of a drop by it: a flag that a drop clears
/// reads set at each free the drop makes ahead of the clear.
#[cfg(test)]
#[cfg(debug_assertions)]
pub(crate) fn watch_frees(flag: &'static std::sync::atomic::AtomicBool) {
    WATCH.with(|watch| watch.set(Some((flag, 0, 0))));
}

/// Ends the current thread's watch and returns the frees it met and how
/// many of them read its flag clear; two zeros where no watch stood.
#[cfg(test)]
#[cfg(debug_assertions)]
pub(crate) fn watched() -> (usize, usize) {
    let watch = WATCH.with(Cell::take);
    watch.map_or((0, 0), |(_, frees, clear)| (frees, clear))
}

#[cfg(test)]
#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// SAFETY: every method forwards its exact arguments to `System` and returns
// its result unchanged, with two exceptions in a test build with debug
// assertions on: after `refuse_next` or `refuse_after` arms a refusal, one
// call of the thread to `alloc`, `alloc_zeroed` or `realloc`, the next or the
// one behind the count the thread lets through, returns null before reaching
// `System`, and while `refuse_every` holds its refusal set, each such call
// of every thread does. Null is the `GlobalAlloc` contract's report of a failed
// allocation, and a `realloc` that returns null leaves its block valid. The
// counter, refusal and watch updates touch only thread-local `Cell`s and
// atomic flags, the watch's own by a load alone, and never
// allocate.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        bump(layout.size());
        #[cfg(test)]
        #[cfg(debug_assertions)]
        if refused() {
            return std::ptr::null_mut();
        }
        let block = unsafe { System.alloc(layout) };
        if !block.is_null() {
            live(layout.size(), 0);
        }
        block
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        bump(layout.size());
        #[cfg(test)]
        #[cfg(debug_assertions)]
        if refused() {
            return std::ptr::null_mut();
        }
        let block = unsafe { System.alloc_zeroed(layout) };
        if !block.is_null() {
            live(layout.size(), 0);
        }
        block
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        bump(new_size);
        REALLOCATIONS.with(|count| count.set(count.get() + 1));
        #[cfg(test)]
        #[cfg(debug_assertions)]
        if refused() {
            return std::ptr::null_mut();
        }
        let block = unsafe { System.realloc(ptr, layout, new_size) };
        if !block.is_null() {
            live(new_size, layout.size());
        }
        block
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        DEALLOCATIONS.with(|count| count.set(count.get() + 1));
        DEALLOCATED_BYTES.with(|total| total.set(total.get().wrapping_add(layout.size())));
        live(0, layout.size());
        #[cfg(test)]
        #[cfg(debug_assertions)]
        WATCH.with(|watch| {
            if let Some((flag, frees, clear)) = watch.get() {
                let set = flag.load(std::sync::atomic::Ordering::SeqCst);
                watch.set(Some((flag, frees + 1, clear + usize::from(!set))));
            }
        });
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn heap_allocation_advances_the_counter() {
        let before = super::allocations();
        // An optimized build may elide a heap allocation whose box escapes nowhere.
        let boxed = std::hint::black_box(Box::new(0u8));
        assert!(super::allocations() > before);
        drop(boxed);
    }

    #[test]
    fn a_free_advances_the_deallocation_counter_and_not_the_allocation_counter() {
        let boxed = std::hint::black_box(Box::new(0u8));
        let (allocated, freed) = (super::allocations(), super::deallocations());
        drop(boxed);
        assert_eq!(super::allocations(), allocated);
        assert_eq!(super::deallocations(), freed + 1);
    }

    #[test]
    fn a_spawned_thread_counts_its_own_allocations_and_frees() {
        std::thread::spawn(|| {
            let (allocated, freed) = (super::allocations(), super::deallocations());
            drop(std::hint::black_box(Box::new([0u8; 64])));
            assert!(super::allocations() > allocated && super::deallocations() > freed);
        })
        .join()
        .expect("the counting thread");
    }

    #[test]
    fn byte_counters_add_each_layout_s_size() {
        let (allocated, freed) = (super::allocated_bytes(), super::deallocated_bytes());
        let boxed = std::hint::black_box(Box::new([0u8; 40]));
        assert_eq!(super::allocated_bytes() - allocated, 40);
        drop(boxed);
        assert_eq!(super::deallocated_bytes() - freed, 40);
    }

    #[test]
    fn live_bytes_follow_allocations_reallocations_and_frees() {
        let before = super::live_bytes();
        let boxed = std::hint::black_box(Box::new([0u8; 40]));
        assert_eq!(super::live_bytes().wrapping_sub(before), 40);
        let mut grown: Vec<u8> = Vec::with_capacity(8);
        grown.reserve_exact(64);
        let grown = std::hint::black_box(grown);
        assert_eq!(
            super::live_bytes().wrapping_sub(before),
            40 + grown.capacity()
        );
        drop((boxed, grown));
        assert_eq!(super::live_bytes(), before);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn an_armed_refusal_fails_the_thread_s_next_allocation_or_growth_once_and_counts_it() {
        let mut bytes: Vec<u8> = Vec::new();
        let (calls, fired) = (super::allocations(), super::refusals());
        super::refuse_next();
        let refused = bytes.try_reserve_exact(64).is_err();
        assert_eq!(super::refusals(), fired + 1);
        assert!(refused && bytes.capacity() == 0);
        assert_eq!(super::allocations(), calls + 1);
        assert!(bytes.try_reserve_exact(64).is_ok());
        bytes.extend_from_slice(&[7; 64]);
        super::refuse_next();
        let refused = bytes.try_reserve_exact(256).is_err();
        assert_eq!(super::refusals(), fired + 2);
        assert!(refused && bytes.capacity() == 64 && bytes == [7; 64]);
        super::refuse_next();
        assert_eq!(super::refusals(), fired + 2);
        assert!(bytes.try_reserve_exact(256).is_ok());
        assert_eq!(super::refusals(), fired + 2);
        let (mut first, mut second): (Vec<u8>, Vec<u8>) = (Vec::new(), Vec::new());
        super::refuse_next();
        let refused = first.try_reserve_exact(64).is_err();
        let granted = second.try_reserve_exact(64).is_ok();
        assert_eq!(super::refusals(), fired + 3);
        assert!(refused && granted && second.capacity() == 64);
    }

    /// A refusal armed behind two calls lets two reservations through and
    /// fails the third, once. One armed behind as many calls as the run
    /// makes fails none of them, and the read of the count disarms it, so
    /// the reservation behind that read is granted.
    #[cfg(debug_assertions)]
    #[test]
    fn a_refusal_armed_behind_two_calls_fails_the_third_and_one_the_run_does_not_reach_fails_none()
    {
        let fired = super::refusals();
        let mut blocks: [Vec<u8>; 3] = Default::default();
        super::refuse_after(2);
        let refused = blocks
            .each_mut()
            .map(|block| block.try_reserve_exact(64).is_err());
        assert_eq!(super::refusals(), fired + 1);
        assert_eq!(refused, [false, false, true]);
        let mut blocks: [Vec<u8>; 3] = Default::default();
        super::refuse_after(3);
        let refused = blocks
            .each_mut()
            .map(|block| block.try_reserve_exact(64).is_err());
        assert_eq!(super::refusals(), fired + 1);
        assert_eq!(refused, [false, false, false]);
        let mut behind: Vec<u8> = Vec::new();
        assert!(behind.try_reserve_exact(64).is_ok());
        assert_eq!(super::refusals(), fired + 1);
    }

    /// A watch counts each free of its thread and, among them, those that
    /// read its flag clear: two frees under a set flag and one behind its
    /// clear read three and one. The read ends the watch, so a free behind
    /// it is counted by none, and a thread with no watch reads two zeros.
    #[cfg(debug_assertions)]
    #[test]
    fn a_watch_counts_its_thread_s_frees_and_those_that_read_its_flag_clear() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static FLAG: AtomicBool = AtomicBool::new(true);
        let boxes = [0u8; 3].map(|byte| std::hint::black_box(Box::new(byte)));
        let [first, second, third] = boxes;
        super::watch_frees(&FLAG);
        drop(first);
        drop(second);
        FLAG.store(false, Ordering::SeqCst);
        drop(third);
        assert_eq!(super::watched(), (3, 1));
        drop(std::hint::black_box(Box::new(0u8)));
        assert_eq!(super::watched(), (0, 0));
    }
}
