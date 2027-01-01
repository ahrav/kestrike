//! Per-thread heap counters for allocation-free hot-path tests.
//!
//! [`CountingAlloc`] forwards every call to the system allocator and counts
//! `alloc`, `alloc_zeroed` and `realloc` as allocations and `dealloc` as
//! frees, on the calling thread, with the bytes each call requests. The
//! crate's tests install it as the global allocator. A test build with debug
//! assertions on also compiles two refusals. One is one-shot: a thread arms
//! it, and its next `alloc`, `alloc_zeroed` or `realloc` returns null. The
//! other covers the process: while a case holds it set, each such call of
//! every thread returns null, behind the allocations the case said it
//! grants first. A test build with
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
    static REFUSE_NEXT: Cell<bool> = const { Cell::new(false) };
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
    REFUSE_NEXT.with(|armed| armed.set(true));
}

/// Disarms a pending refusal and returns the number of refusals that have
/// fired on the current thread.
#[cfg(test)]
#[cfg(debug_assertions)]
pub(crate) fn refusals() -> usize {
    REFUSE_NEXT.with(|armed| armed.set(false));
    REFUSALS.with(Cell::get)
}

#[cfg(test)]
#[cfg(debug_assertions)]
fn refused() -> bool {
    let fired = REFUSE_NEXT.with(|armed| armed.replace(false));
    let order = std::sync::atomic::Ordering::SeqCst;
    // The process's refusal grants what a case set ahead of it, one allocation a count. One update reads whether the refusal stands and takes the grant, so an allocation beside a lift is granted on either side of it.
    let spent = || {
        let grant = REFUSAL.try_update(order, order, |left| match left {
            LIFTED | 0 => None,
            left => Some(left - 1),
        });
        grant == Err(0)
    };
    let fired = fired || spent();
    if fired {
        REFUSALS.with(|count| count.set(count.get() + 1));
    }
    fired
}

/// The refusal of every thread's allocations as one word: [`LIFTED`] while
/// none stands ([`refuse_every`]), and else the allocations the refusal
/// still grants ahead of its first refused one ([`refuse_behind`]). An
/// allocation reads it and takes its grant in one update, and a case sets
/// or lifts it in one store, so no allocation reads a refusal that one
/// case set with the grants another left.
#[cfg(test)]
#[cfg(debug_assertions)]
static REFUSAL: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(LIFTED);

/// [`REFUSAL`]'s word while no refusal stands.
#[cfg(test)]
#[cfg(debug_assertions)]
const LIFTED: usize = usize::MAX;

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
    let word = if refused { 0 } else { LIFTED };
    REFUSAL.store(word, std::sync::atomic::Ordering::SeqCst);
}

/// Sets the refusal of every allocation of the process, as
/// [`refuse_every`] sets it, behind the next `granted` allocations of any
/// thread, which go through. A case that sets it with one count after
/// another meets the refusal at each allocation of a path in turn, and
/// lifts it with [`refuse_every`]. A lift with grants left refuses no
/// allocation.
#[cfg(test)]
#[cfg(all(debug_assertions, not(loom)))]
pub(crate) fn refuse_behind(granted: usize) {
    assert_ne!(granted, LIFTED, "a count of grants");
    REFUSAL.store(granted, std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// SAFETY: every method forwards its exact arguments to `System` and returns
// its result unchanged, with two exceptions in a test build with debug
// assertions on: after `refuse_next` arms a refusal, the thread's next call
// to `alloc`, `alloc_zeroed` or `realloc` returns null before reaching
// `System`, and while `refuse_every` holds its refusal set, each such call
// of every thread does, behind the allocations `refuse_behind` grants. Null is the `GlobalAlloc` contract's report of a failed
// allocation, and a `realloc` that returns null leaves its block valid. The
// counter and refusal updates touch only thread-local `Cell`s and one
// atomic and never allocate.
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

    /// A lift of the process's refusal with grants left refuses no
    /// allocation. In a child process of the case's own, one thread sets
    /// the refusal behind more grants than the case spends and lifts it,
    /// a million times, while a second thread asks the allocator for a
    /// byte again and again, each request one the allocator may refuse.
    /// Whichever side of a lift a request falls on, it is granted: ahead
    /// of the lift a grant is left, and behind it no refusal stands. The
    /// case is a stress: how many requests fell beside the lifts is the
    /// scheduler's, so it requires none, and a run in which none did
    /// holds nothing. The case behind this one holds the refusal's
    /// budget by a fixed order of its two threads.
    ///
    /// The case rejects a refusal kept as two words, a flag and a count of
    /// grants, whose lift clears the count ahead of the flag: a request
    /// between the two stores reads the flag set and no grant left, and is
    /// refused.
    ///
    /// The case runs in a child process, so its gate holds the operating
    /// system and the pointer width of the module that runs such a child,
    /// which this crate builds for 64-bit Linux alone.
    #[cfg(all(
        debug_assertions,
        not(loom),
        target_os = "linux",
        target_pointer_width = "64"
    ))]
    #[test]
    fn a_lift_of_the_process_s_refusal_with_grants_left_refuses_no_allocation() {
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        crate::exact_child::run(
            "instrument::tests::a_lift_of_the_process_s_refusal_with_grants_left_refuses_no_allocation",
            std::time::Duration::from_secs(60),
            || {
                let (lifting, asked) = (AtomicBool::new(true), AtomicU64::new(0));
                let (refused, during) = std::thread::scope(|scope| {
                    let asking = scope.spawn(|| {
                        let fired = super::refusals();
                        while lifting.load(Ordering::Acquire) {
                            let mut byte: Vec<u8> = Vec::new();
                            let _ = std::hint::black_box(byte.try_reserve_exact(1));
                            asked.fetch_add(1, Ordering::AcqRel);
                        }
                        super::refusals() - fired
                    });
                    while asked.load(Ordering::Acquire) == 0 {
                        std::thread::yield_now();
                    }
                    let began = asked.load(Ordering::Acquire);
                    for _ in 0..1_000_000 {
                        super::refuse_behind(usize::MAX / 2);
                        super::refuse_every(false);
                    }
                    let during = asked.load(Ordering::Acquire) - began;
                    lifting.store(false, Ordering::Release);
                    (asking.join().expect("the asking thread"), during)
                });
                assert_eq!(refused, 0, "of {during} requests beside the lifts");
            },
        );
    }

    /// The process's refusal is one budget for every thread: a grant that
    /// one thread spends is spent for the other, and a lift with a grant
    /// left grants both. In a child process of the case's own, two
    /// threads stand at steps that each writes and reads in one word,
    /// with nothing asked of the allocator between them. The first sets
    /// the refusal behind two grants. The second then makes two
    /// reservations, each one the allocator may refuse, and both are
    /// granted. The first makes one, with the two grants spent on the
    /// other thread, and it is refused. The first sets the refusal behind
    /// two grants again and lifts it, and then each thread makes a
    /// reservation, and both are granted.
    ///
    /// The case rejects a count of grants that is the setting thread's
    /// own, under which the second thread's two reservations are refused
    /// and the first thread's is granted, and a lift that leaves the
    /// refusal standing for a thread that did not lift it.
    #[cfg(all(
        debug_assertions,
        not(loom),
        target_os = "linux",
        target_pointer_width = "64"
    ))]
    #[test]
    fn a_grant_one_thread_spends_is_spent_for_the_other_and_a_lift_grants_both() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        /// One reservation of a byte that the allocator may refuse: whether it was granted.
        fn reserved() -> bool {
            let mut byte: Vec<u8> = Vec::new();
            std::hint::black_box(byte.try_reserve_exact(1)).is_ok()
        }
        crate::exact_child::run(
            "instrument::tests::a_grant_one_thread_spends_is_spent_for_the_other_and_a_lift_grants_both",
            std::time::Duration::from_secs(60),
            || {
                crate::native::harness_waits();
                // The step the two threads stand at, and what the second thread read: the count of its two reservations that were granted, and whether its reservation behind the lift was.
                let step = AtomicUsize::new(0);
                let (spent, behind) = (AtomicUsize::new(usize::MAX), AtomicUsize::new(usize::MAX));
                let reach = |at: usize| {
                    while step.load(Ordering::Acquire) != at {
                        std::thread::yield_now();
                    }
                };
                let (refused, granted) = std::thread::scope(|scope| {
                    scope.spawn(|| {
                        // The thread's start lies behind it where it writes its first step.
                        step.store(1, Ordering::Release);
                        reach(2);
                        let granted = usize::from(reserved()) + usize::from(reserved());
                        spent.store(granted, Ordering::Release);
                        step.store(3, Ordering::Release);
                        reach(4);
                        behind.store(usize::from(reserved()), Ordering::Release);
                        step.store(5, Ordering::Release);
                    });
                    reach(1);
                    super::refuse_behind(2);
                    step.store(2, Ordering::Release);
                    reach(3);
                    let refused = !reserved();
                    super::refuse_behind(2);
                    super::refuse_every(false);
                    let granted = reserved();
                    step.store(4, Ordering::Release);
                    reach(5);
                    (refused, granted)
                });
                assert_eq!(
                    spent.load(Ordering::Acquire),
                    2,
                    "the second thread's two reservations under the first thread's two grants"
                );
                assert!(
                    refused,
                    "the first thread's reservation, with the grants spent"
                );
                assert!(granted, "the first thread's reservation behind its lift");
                assert_eq!(
                    behind.load(Ordering::Acquire),
                    1,
                    "the second thread's reservation behind the first thread's lift"
                );
            },
        );
    }
}
