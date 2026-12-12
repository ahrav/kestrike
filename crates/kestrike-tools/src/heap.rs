//! The allocator of the library's unit-test executable and the count it keeps.
//!
//! Every unit test of the library allocates through [`Counting`], which passes each call to the system
//! allocator and adds the bytes of a request to a count of the thread that made it. [`asked`] reads that
//! count around a piece of work, so a case reads what its own calls asked for whatever the cases on other
//! threads do. Each thread has a limit, `usize::MAX` unless a case sets it with [`limited`]: [`Counting`]
//! returns null for a request above the thread's limit and forwards every other request to the system
//! allocator. The module is compiled for tests alone: the binary and the executable of `tests/`
//! allocate from the system allocator.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr::null_mut;

use crate::tools::chaos_validate_contract::Refusing;

thread_local! {
    // A constant initializer of a type with no destructor: a read or an update of the count asks
    // nothing of this allocator.
    static ASKED: Cell<usize> = const { Cell::new(0) };
    // Reading `LIMIT` must not allocate: `Counting` checks it during allocation.
    static LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
    // `REFUSED` counts requests that `Counting` refuses under this thread's `LIMIT`.
    static REFUSED: Cell<usize> = const { Cell::new(0) };
}

thread_local! {
    static REAL: Cell<Option<Refusals>> = const { Cell::new(None) };
}

#[derive(Clone, Copy, Default)]
struct Refusals {
    count: usize,
    first: [usize; 2],
    planted: [Option<Plant>; 2],
}

/// `Observed` returns null for a request of `size` bytes while `left` is above zero. A `left`
/// of `usize::MAX` stays as it is; any other `left` decreases by one with each refused request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plant {
    pub(crate) size: usize,
    pub(crate) left: usize,
}

/// Thread states that prevent entry into a retry scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Occupied {
    /// The thread runs under a limit of [`limited`].
    Limit,
    /// A retry scope stands on the thread.
    Scope,
}

struct Observed;

/// `planted` returns `true` when a plant in the thread's retry scope refuses a request of
/// `size` bytes. Each refusal decrements `left` if `left < usize::MAX`. `planted` uses only
/// allocation-free, panic-free operations.
fn planted(size: usize) -> bool {
    let taken = REAL.try_with(|slot| {
        let Some(mut seen) = slot.get() else {
            return false;
        };
        let mut plants = seen.planted.iter_mut().flatten();
        let Some(plant) = plants.find(|plant| plant.size == size) else {
            return false;
        };
        if plant.left == 0 {
            return false;
        }
        if plant.left != usize::MAX {
            plant.left -= 1;
        }
        slot.set(Some(seen));
        true
    });
    taken.unwrap_or(false)
}

fn observed(ptr: *mut u8, size: usize) -> *mut u8 {
    if ptr.is_null() {
        let _ = REAL.try_with(|slot| {
            if let Some(mut seen) = slot.get() {
                if let Some(saved) = seen.first.get_mut(seen.count) {
                    *saved = size;
                }
                seen.count = seen.count.saturating_add(1);
                slot.set(Some(seen));
            }
        });
    }
    ptr
}

// SAFETY: Observed returns null for a request that a plant of the thread's retry scope refuses
// and forwards each
// other request to System with its original arguments. Null is the contract's result of a
// failed allocation, and a reallocation that returns null leaves the old block live. Its allocation
// and reallocation methods return System's pointer unchanged. Recording a null result uses
// the calling thread's fixed-size Refusals state: a count and the first two request sizes.
unsafe impl GlobalAlloc for Observed {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if planted(layout.size()) {
            return observed(null_mut(), layout.size());
        }
        observed(unsafe { System.alloc(layout) }, layout.size())
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if planted(layout.size()) {
            return observed(null_mut(), layout.size());
        }
        observed(unsafe { System.alloc_zeroed(layout) }, layout.size())
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if planted(size) {
            return observed(null_mut(), size);
        }
        observed(unsafe { System.realloc(ptr, layout, size) }, size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
    }
}

fn allocator() -> &'static dyn GlobalAlloc {
    if REAL.try_with(Cell::get).ok().flatten().is_some() {
        &Refusing(Observed)
    } else {
        &System
    }
}

/// A retry scope's count of null results from `Observed` and the sizes of the first two
/// requests that received one.
pub(crate) type Seen = (usize, [usize; 2]);

/// In an isolated judge case, this thread uses the binary's retrying allocator over System
/// for the duration of work. The result includes the number of null returns from System and
/// the first two refused request sizes. Other library tests use their usual System path.
///
/// # Errors
///
/// `with_real_retries` returns [`Occupied`] without running `work` when the thread runs under
/// a limit of [`limited`] or inside a retry scope. The refused entry requests nothing from the
/// allocator and preserves the standing scope's plants and counts.
pub(crate) fn with_real_retries<T>(work: impl FnOnce() -> T) -> Result<(T, Seen), Occupied> {
    with_retries_planting([None, None], work)
}

/// `with_retries_refusing` runs `work` as [`with_real_retries`] does, with `Observed`
/// returning null for each request of `size` bytes.
///
/// # Errors
///
/// `with_retries_refusing` returns [`Occupied`] under the conditions of [`with_real_retries`].
pub(crate) fn with_retries_refusing<T>(
    size: usize,
    work: impl FnOnce() -> T,
) -> Result<(T, Seen), Occupied> {
    let left = usize::MAX;
    with_retries_planting([Some(Plant { size, left }), None], work)
}

/// `with_retries_planting` runs `work` as [`with_real_retries`] does. The first plant of
/// `plants` whose `size` equals a request's size controls that request: `left > 0` forces a
/// null result, and `left == 0` passes the request to `System`.
///
/// # Errors
///
/// `with_retries_planting` returns [`Occupied`] under the conditions of [`with_real_retries`].
pub(crate) fn with_retries_planting<T>(
    plants: [Option<Plant>; 2],
    work: impl FnOnce() -> T,
) -> Result<(T, Seen), Occupied> {
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            REAL.set(None);
        }
    }
    if LIMIT.get() != usize::MAX {
        return Err(Occupied::Limit);
    }
    if REAL.get().is_some() {
        return Err(Occupied::Scope);
    }
    let start = Refusals {
        planted: plants,
        ..Refusals::default()
    };
    REAL.set(Some(start));
    let restore = Restore;
    let result = work();
    let seen = REAL.get();
    drop(restore);
    let seen = seen.expect("the scope's record stands until the scope ends");
    Ok((result, (seen.count, seen.first)))
}

/// `limit_address_space` sets the soft `RLIMIT_AS` limit of the process to `soft` bytes.
///
/// # Panics
///
/// `limit_address_space` panics if `getrlimit` or `setrlimit` fails, as `setrlimit` does for
/// a `soft` above the hard limit.
#[cfg(target_os = "linux")]
pub(crate) fn limit_address_space(soft: libc::rlim_t) {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which names `limit`.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_AS, &raw mut limit) };
    assert_eq!(read, 0, "the address-space limit is read");
    limit.rlim_cur = soft;
    // SAFETY: `setrlimit` reads one `rlimit` through the pointer, which names `limit`.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_AS, &raw const limit) };
    let hard = limit.rlim_max;
    assert_eq!(set, 0, "a soft limit of {soft} under the hard {hard}");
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

/// `refused` returns `true` when `bytes` exceeds the thread's limit. The check cannot panic. If
/// `LIMIT` is inaccessible, `refused` returns `false` and `System` handles the request.
fn refused(bytes: usize) -> bool {
    let refused = LIMIT.try_with(|limit| bytes > limit.get()).unwrap_or(false);
    if refused {
        let _ = REFUSED.try_with(|count| count.set(count.get().wrapping_add(1)));
    }
    refused
}

// SAFETY: `alloc`, `alloc_zeroed`, and `realloc` return null for requests above the thread's limit.
// Every other call passes its arguments to `System` unchanged and returns `System`'s result. Null is
// the contract's result of a failed allocation, and a reallocation that returns null leaves the old
// block live under its layout, whether `Counting` refuses the request or `System.realloc` returns
// null. For every delegated call the layout a caller must give an allocation, the live block and its
// layout that a release or a reallocation takes, and the new size of a reallocation are those of
// `System`'s contract, and so is the block a caller gets. No method unwinds: the count's update and
// the limit's read cannot panic and ask nothing of this allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ask(layout.size());
        if refused(layout.size()) {
            return null_mut();
        }
        unsafe { allocator().alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ask(layout.size());
        if refused(layout.size()) {
            return null_mut();
        }
        unsafe { allocator().alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ask(size);
        if refused(size) {
            return null_mut();
        }
        unsafe { allocator().realloc(block, layout, size) }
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

/// The result of `work`, run with `limit` as this thread's limit: [`Counting`] returns null for each
/// request of this thread above `limit` bytes, so a fallible reservation of that size returns its
/// error and an infallible one ends the test executable through the allocation error handler.
/// `limited` restores the previous limit on return or unwind. Other threads, those `work` starts
/// included, keep their own limits. If panic handling makes an infallible allocation request
/// above `limit`, the allocation error handler runs inside the panic, and the executable ends or
/// blocks. Run test assertions after `limited` returns.
pub(crate) fn limited<R>(limit: usize, work: impl FnOnce() -> R) -> R {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) {
            LIMIT.set(self.0);
        }
    }
    let _restore = Restore(LIMIT.replace(limit));
    work()
}

/// `refusals` returns the result of `work` and the number of this thread's requests that
/// [`Counting`] refused under the thread's limit while `work` ran.
pub(crate) fn refusals<R>(work: impl FnOnce() -> R) -> (R, usize) {
    let before = REFUSED.get();
    let result = work();
    (result, REFUSED.get().wrapping_sub(before))
}

mod tests {
    use super::{ASKED, COUNTING, LIMIT, asked, limited};
    use std::alloc::{GlobalAlloc, Layout};
    use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

    #[test]
    fn an_entry_under_a_limit_is_refused_and_runs_no_work() {
        let ran = std::cell::Cell::new(false);
        let (entries, bytes) = limited(1 << 20, || {
            asked(|| {
                (
                    super::with_real_retries(|| ran.set(true)).map(drop),
                    super::with_retries_refusing(64, || ran.set(true)).map(drop),
                )
            })
        });
        let limit = Err(super::Occupied::Limit);
        assert_eq!((entries, bytes, ran.get()), ((limit, limit), 0, false));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_refused_nested_retry_scope_leaves_the_outer_scope_as_it_stood() {
        use super::{Occupied, with_real_retries, with_retries_refusing};

        const NAME: &str = "a_refused_nested_retry_scope_leaves_the_outer_scope_as_it_stood";
        const ROLE: &str = "KESTRIKE_HEAP_NESTED_SCOPE";
        const ENTERED: &str = "KESTRIKE_HEAP_NESTED_SCOPE_ENTERED";
        if crate::restart::started_again(ROLE).is_none() {
            let launcher = || {
                let own = std::env::current_exe().expect("the test executable is named");
                let mut launcher = std::process::Command::new(own);
                launcher
                    .env("RUST_BACKTRACE", "full")
                    .env_remove("RUST_TEST_NOCAPTURE")
                    .env_remove(ENTERED);
                launcher
            };
            crate::restart::rerun(launcher(), module_path!(), NAME, ROLE);
            let mut entered = launcher();
            entered.env(ENTERED, "1");
            let (stdout, stderr, report) =
                crate::restart::rerun_failed(entered, module_path!(), NAME, ROLE);
            let read = "left: Ok(((true, Err(Scope), Err(Scope), Err(Limit), true, false, 0), \
                        (2, [8192, 8192])))";
            assert!(
                stdout.contains(read),
                "the report holds the scope:\n{report}"
            );
            assert!(
                !stderr.contains("memory allocation of"),
                "the report asks nothing under the planted refusal:\n{report}"
            );
            return;
        }
        let refused = || Vec::<u8>::new().try_reserve_exact(8192).is_err();
        let ran = std::cell::Cell::new(false);
        let scope = with_retries_refusing(8192, || {
            let before = refused();
            let ((nested, planting, under), bytes) = asked(|| {
                (
                    with_real_retries(|| ran.set(true)).map(drop),
                    with_retries_refusing(64, || ran.set(true)).map(drop),
                    limited(1 << 20, || with_real_retries(|| ran.set(true)).map(drop)),
                )
            });
            (before, nested, planting, under, refused(), ran.get(), bytes)
        });
        let nested = match std::env::var_os(ENTERED) {
            Some(_) => Ok(()),
            None => Err(Occupied::Scope),
        };
        assert_eq!(
            scope,
            Ok((
                (true, nested, nested, Err(Occupied::Limit), true, false, 0),
                (2, [8192, 8192])
            ))
        );
        assert!(!refused(), "behind the scope the request is granted");
        assert_eq!(with_real_retries(|| ()), Ok(((), (0, [0; 2]))));
    }

    /// Under the 96-byte limit, `alloc` and `alloc_zeroed` grant 96-byte requests. All three entry
    /// points return null for a request of 97 bytes. After `realloc` returns null, the closure
    /// releases the first block once by its first layout. The control is the same request of 97
    /// bytes with the limit lifted, which each entry point grants. The closure returns the results
    /// as `Nulls` and the assertions run after `limited` returns: panic handling can invoke the
    /// allocation error handler if it makes an infallible request larger than 96 bytes.
    #[test]
    fn a_request_above_the_threads_limit_returns_null() {
        /// Whether each result of the entry points was null, in the order the case calls them.
        /// `grown` is `None` where the first allocation gave no block to grow.
        #[derive(Debug, PartialEq)]
        struct Nulls {
            at: bool,
            grown: Option<bool>,
            above: bool,
            zeroed_above: bool,
            zeroed_at: bool,
        }
        let (at, above) = (
            Layout::from_size_align(96, 8).unwrap(),
            Layout::from_size_align(97, 8).unwrap(),
        );
        // SAFETY: each layout's size is not zero, and each block is released once, by the layout it
        // was last given: a refused reallocation leaves the block under its first layout. The
        // closure passes only non-null pointers to `realloc` and `dealloc`.
        let entries = || unsafe {
            let null_or_released = |block: *mut u8, layout: Layout| {
                let null = block.is_null();
                if !null {
                    COUNTING.dealloc(block, layout);
                }
                null
            };
            let block = COUNTING.alloc(at);
            let grown = (!block.is_null()).then(|| {
                let grown = COUNTING.realloc(block, at, 97);
                if grown.is_null() {
                    COUNTING.dealloc(block, at);
                }
                null_or_released(grown, above)
            });
            let (plain, zeroed) = (COUNTING.alloc(above), COUNTING.alloc_zeroed(above));
            Nulls {
                at: block.is_null(),
                grown,
                above: null_or_released(plain, above),
                zeroed_above: null_or_released(zeroed, above),
                zeroed_at: null_or_released(COUNTING.alloc_zeroed(at), at),
            }
        };
        let expected = |refused: bool| Nulls {
            at: false,
            grown: Some(refused),
            above: refused,
            zeroed_above: refused,
            zeroed_at: false,
        };
        let under = limited(96, entries);
        assert_eq!(under, expected(true), "under the limit of 96 bytes");
        assert_eq!(entries(), expected(false), "with the limit lifted");
    }

    /// A refused request is counted: the count is of bytes requested.
    #[test]
    fn a_refused_request_is_counted() {
        let mut room: Vec<u8> = Vec::new();
        let (reserved, bytes) = limited(4096, || asked(|| room.try_reserve_exact(8192)));
        assert!(reserved.is_err(), "a reservation above the limit");
        assert_eq!(bytes, 8192);
        assert_eq!(room.capacity(), 0);
    }

    /// The returning arm allocates nothing under its 64 bytes; the unwinding arm runs under 64 KiB
    /// because the panic runtime allocates the exception it unwinds with under the thread's limit.
    #[test]
    fn the_limit_before_a_call_stands_again_behind_it() {
        assert_eq!(LIMIT.get(), usize::MAX, "a thread starts with no limit");
        let seen = limited(1 << 20, || {
            let inner = limited(64, || LIMIT.get());
            let behind = LIMIT.get();
            let unwound = catch_unwind(AssertUnwindSafe(|| {
                limited(64 << 10, || resume_unwind(Box::new(())))
            }));
            (inner, behind, unwound.is_err(), LIMIT.get())
        });
        assert_eq!(seen, (64, 1 << 20, true, 1 << 20));
        assert_eq!(LIMIT.get(), usize::MAX, "behind the outer call");
        assert!(Vec::<u8>::new().try_reserve_exact(8192).is_ok());
    }

    #[test]
    fn another_thread_keeps_its_own_limit() {
        let reserved = limited(4096, || {
            let here = Vec::<u8>::new().try_reserve_exact(8192).is_ok();
            let there = std::thread::Builder::new()
                .spawn(|| Vec::<u8>::new().try_reserve_exact(8192).is_ok());
            (here, there.ok().and_then(|there| there.join().ok()))
        });
        assert_eq!(reserved, (false, Some(true)));
    }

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
