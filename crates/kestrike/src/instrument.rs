//! Per-thread heap counters for allocation-free hot-path tests.
//!
//! [`CountingAlloc`] forwards every call to the system allocator and counts
//! `alloc`, `alloc_zeroed` and `realloc` as allocations and `dealloc` as
//! frees, on the calling thread, with the bytes each call requests. The
//! crate's tests install it as the global allocator. A test build with debug
//! assertions on also compiles two refusals. One is one-shot: a thread arms
//! it, and its next `alloc`, `alloc_zeroed` or `realloc` returns null. The
//! other covers the process: while a case holds it set, each such call of
//! every thread returns null. A test build with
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
#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// SAFETY: every method forwards its exact arguments to `System` and returns
// its result unchanged, with two exceptions in a test build with debug
// assertions on: after `refuse_next` arms a refusal, the thread's next call
// to `alloc`, `alloc_zeroed` or `realloc` returns null before reaching
// `System`, and while `refuse_every` holds its refusal set, each such call
// of every thread does. Null is the `GlobalAlloc` contract's report of a failed
// allocation, and a `realloc` that returns null leaves its block valid. The
// counter and refusal updates touch only thread-local `Cell`s and one
// atomic flag and never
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
            #[cfg(test)]
            census::note(block, layout.size(), false);
            #[cfg(test)]
            sites::note(layout.size(), 0);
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
            #[cfg(test)]
            census::note(block, layout.size(), true);
            #[cfg(test)]
            sites::note(layout.size(), 1);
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
            #[cfg(test)]
            census::end(ptr, layout.size());
            #[cfg(test)]
            census::note(block, new_size, false);
            #[cfg(test)]
            sites::note(new_size, 2);
        }
        block
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        DEALLOCATIONS.with(|count| count.set(count.get() + 1));
        DEALLOCATED_BYTES.with(|total| total.set(total.get().wrapping_add(layout.size())));
        live(0, layout.size());
        #[cfg(test)]
        census::end(ptr, layout.size());
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// Bet 24: a census of the blocks of 4,096 bytes and more that a window of a run takes from the allocator, each with the return addresses of its call chain.
#[cfg(test)]
pub(crate) mod census {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    pub(crate) const ROOM: usize = 8192;
    pub(crate) const FRAMES: usize = 16;
    const LEAST: usize = 4096;

    #[derive(Clone, Copy)]
    pub(crate) struct Block {
        pub(crate) ptr: usize,
        pub(crate) size: usize,
        pub(crate) zeroed: bool,
        pub(crate) live: bool,
        pub(crate) frames: [usize; FRAMES],
    }

    const EMPTY: Block = Block {
        ptr: 0,
        size: 0,
        zeroed: false,
        live: false,
        frames: [0; FRAMES],
    };
    static ON: AtomicBool = AtomicBool::new(false);
    static LOCK: AtomicBool = AtomicBool::new(false);
    static LEN: AtomicUsize = AtomicUsize::new(0);
    static DROPPED: AtomicUsize = AtomicUsize::new(0);
    static mut BLOCKS: [Block; ROOM] = [EMPTY; ROOM];

    fn lock() {
        while LOCK
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
    }

    fn unlock() {
        LOCK.store(false, Ordering::Release);
    }

    /// Sets whether the allocator records the blocks it hands out.
    pub(crate) fn set(on: bool) {
        ON.store(on, Ordering::SeqCst);
    }

    /// Records a block the allocator handed out, with the frame-pointer chain of the call.
    #[inline(never)]
    pub(super) fn note(ptr: *mut u8, size: usize, zeroed: bool) {
        if size < LEAST || ptr.is_null() || !ON.load(Ordering::Relaxed) {
            return;
        }
        let mut frames = [0usize; FRAMES];
        let mut fp: usize;
        // SAFETY: the instruction copies the frame pointer register.
        unsafe {
            core::arch::asm!("mov {fp}, x29", fp = out(reg) fp, options(nomem, nostack, preserves_flags))
        };
        for frame in &mut frames {
            if fp == 0 || !fp.is_multiple_of(16) {
                break;
            }
            // SAFETY: a frame record holds the caller's frame pointer and the return address, and the walk ends at a record that does not lie above the one before it within a megabyte.
            let (next, lr) = unsafe { (*(fp as *const usize), *((fp + 8) as *const usize)) };
            *frame = lr;
            if next <= fp || next - fp > (1 << 20) {
                break;
            }
            fp = next;
        }
        lock();
        let at = LEN.load(Ordering::Relaxed);
        if at < ROOM {
            // SAFETY: the lock gives this thread the array alone.
            let all: &mut [Block; ROOM] = unsafe { &mut *std::ptr::addr_of_mut!(BLOCKS) };
            all[at] = Block {
                ptr: ptr as usize,
                size,
                zeroed,
                live: true,
                frames,
            };
            LEN.store(at + 1, Ordering::Relaxed);
        } else {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
        unlock();
    }

    /// Marks the recorded block at `ptr` as returned.
    #[inline(never)]
    pub(super) fn end(ptr: *mut u8, size: usize) {
        if size < LEAST || LEN.load(Ordering::Relaxed) == 0 {
            return;
        }
        lock();
        let len = LEN.load(Ordering::Relaxed);
        // SAFETY: the lock gives this thread the array alone.
        let blocks = unsafe { &mut *std::ptr::addr_of_mut!(BLOCKS) };
        for block in blocks[..len].iter_mut().rev() {
            if block.live && block.ptr == ptr as usize {
                block.live = false;
                break;
            }
        }
        unlock();
    }

    /// A copy of the recorded blocks and the count of blocks the array had no room for.
    pub(crate) fn blocks() -> (Vec<Block>, usize) {
        let mut copy = Vec::with_capacity(ROOM);
        lock();
        let len = LEN.load(Ordering::Relaxed);
        // SAFETY: the lock gives this thread the array alone, and the copy's capacity holds every block.
        let all: &[Block; ROOM] = unsafe { &*std::ptr::addr_of!(BLOCKS) };
        copy.extend_from_slice(&all[..len]);
        unlock();
        (copy, DROPPED.load(Ordering::Relaxed))
    }
}

/// Bet 25: the call chains of the allocator's calls that a thread makes inside a poll of the owner and outside the link's and the device's stand-ins, one entry a chain, a kind and a stage.
#[cfg(test)]
pub(crate) mod sites {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    pub(crate) const ROOM: usize = 512;
    pub(crate) const FRAMES: usize = 12;

    #[derive(Clone, Copy)]
    pub(crate) struct Site {
        pub(crate) frames: [usize; FRAMES],
        pub(crate) stage: usize,
        /// 0 for `alloc`, 1 for `alloc_zeroed`, 2 for `realloc`.
        pub(crate) kind: u8,
        pub(crate) calls: u64,
        pub(crate) bytes: u64,
        pub(crate) largest: usize,
    }

    const EMPTY: Site = Site {
        frames: [0; FRAMES],
        stage: 0,
        kind: 0,
        calls: 0,
        bytes: 0,
        largest: 0,
    };
    static ON: AtomicBool = AtomicBool::new(false);
    static LOCK: AtomicBool = AtomicBool::new(false);
    static LEN: AtomicUsize = AtomicUsize::new(0);
    static DROPPED: AtomicUsize = AtomicUsize::new(0);
    static mut SITES: [Site; ROOM] = [EMPTY; ROOM];

    fn lock() {
        while LOCK
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            std::hint::spin_loop();
        }
    }

    fn unlock() {
        LOCK.store(false, Ordering::Release);
    }

    /// Sets whether the allocator records the chains of its calls.
    pub(crate) fn set(on: bool) {
        ON.store(on, Ordering::SeqCst);
    }

    /// Records one call of `size` bytes with the frame-pointer chain of the call.
    #[inline(never)]
    pub(super) fn note(size: usize, kind: u8) {
        if !ON.load(Ordering::Relaxed) {
            return;
        }
        let stage = crate::turnclock::current();
        if crate::turnclock::stand_in()
            || stage == crate::turnclock::OUTSIDE
            || stage == crate::turnclock::LOCAL
        {
            return;
        }
        let mut frames = [0usize; FRAMES];
        let mut fp: usize;
        // SAFETY: the instruction copies the frame pointer register.
        unsafe {
            core::arch::asm!("mov {fp}, x29", fp = out(reg) fp, options(nomem, nostack, preserves_flags))
        };
        for frame in &mut frames {
            if fp == 0 || !fp.is_multiple_of(16) {
                break;
            }
            // SAFETY: a frame record holds the caller's frame pointer and the return address, and the walk ends at a record that does not lie above the one before it within a megabyte.
            let (next, lr) = unsafe { (*(fp as *const usize), *((fp + 8) as *const usize)) };
            *frame = lr;
            if next <= fp || next - fp > (1 << 20) {
                break;
            }
            fp = next;
        }
        lock();
        let len = LEN.load(Ordering::Relaxed);
        // SAFETY: the lock gives this thread the array alone.
        let all: &mut [Site; ROOM] = unsafe { &mut *std::ptr::addr_of_mut!(SITES) };
        let found = all[..len]
            .iter_mut()
            .find(|site| site.kind == kind && site.stage == stage && site.frames == frames);
        match found {
            Some(site) => {
                site.calls += 1;
                site.bytes += size as u64;
                site.largest = site.largest.max(size);
            }
            None if len < ROOM => {
                all[len] = Site {
                    frames,
                    stage,
                    kind,
                    calls: 1,
                    bytes: size as u64,
                    largest: size,
                };
                LEN.store(len + 1, Ordering::Relaxed);
            }
            None => {
                DROPPED.fetch_add(1, Ordering::Relaxed);
            }
        }
        unlock();
    }

    /// Takes the recorded chains and the count of calls the array had no room for, and clears both.
    pub(crate) fn take() -> (Vec<Site>, usize) {
        let mut copy = Vec::with_capacity(ROOM);
        lock();
        let len = LEN.load(Ordering::Relaxed);
        // SAFETY: the lock gives this thread the array alone, and the copy's capacity holds every entry.
        let all: &[Site; ROOM] = unsafe { &*std::ptr::addr_of!(SITES) };
        copy.extend_from_slice(&all[..len]);
        LEN.store(0, Ordering::Relaxed);
        let dropped = DROPPED.swap(0, Ordering::Relaxed);
        unlock();
        (copy, dropped)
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
}
