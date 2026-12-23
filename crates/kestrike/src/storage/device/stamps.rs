//! A per-thread trace of processor counter readings at the calls a test's doubles receive.
//!
//! A double brackets each call with [`entered`] and [`left`]; a test brackets each turn of the code it measures
//! with [`turn`]. While the thread's trace is disarmed, [`entered`] returns `None` and [`left`] records nothing.

use std::cell::{Cell, RefCell};

/// Where a stamp was taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Point {
    /// The measured code's turn begins.
    TurnBegins,
    /// The measured code's turn ends.
    TurnEnds,
    /// The transport's `receive`: `count` datagrams, `detail` a bit for each frame kind among them.
    Receive,
    /// The transport's `reclaim`.
    Reclaim,
    /// The transport's `send`: `count` datagrams taken, `detail` a bit for each frame kind among them.
    Send,
    /// The disk's `submit_read`: `count` is 1 for an accepted command, `detail` its bytes.
    SubmitRead,
    /// The disk's `submit_write`.
    SubmitWrite,
    /// The disk's `pick_completions`: `count` completions pushed.
    Pick,
    /// A checksum kernel's call over `count` bytes.
    Crc,
    /// A checksum kernel's call that also copies its `count` bytes.
    CrcCopy,
    /// A data digest over `count` bytes.
    Digest,
    /// A SHA-256 kernel's call over `count` bytes of blocks.
    Sha,
}

/// One call of a double: the counter at its entry and at its return.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stamp {
    pub(crate) point: Point,
    pub(crate) count: u32,
    pub(crate) detail: u32,
    pub(crate) entered: u64,
    pub(crate) left: u64,
}

thread_local! {
    static ARMED: Cell<bool> = const { Cell::new(false) };
    static TRACE: RefCell<Vec<Stamp>> = const { RefCell::new(Vec::new()) };
}

/// The processor's virtual counter.
#[cfg(all(target_arch = "aarch64", not(miri)))]
#[inline(always)]
pub(crate) fn counter() -> u64 {
    let value: u64;
    // SAFETY: `mrs` of `cntvct_el0` writes one register and touches no memory.
    unsafe {
        core::arch::asm!("mrs {}, cntvct_el0", out(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}

/// The counter's ticks a second.
#[cfg(all(target_arch = "aarch64", not(miri)))]
pub(crate) fn frequency() -> u64 {
    let value: u64;
    // SAFETY: `mrs` of `cntfrq_el0` writes one register and touches no memory.
    unsafe {
        core::arch::asm!("mrs {}, cntfrq_el0", out(reg) value, options(nomem, nostack, preserves_flags));
    }
    value
}

/// Nanoseconds of the monotonic clock since the thread's first reading.
#[cfg(not(all(target_arch = "aarch64", not(miri))))]
pub(crate) fn counter() -> u64 {
    thread_local! {
        static ORIGIN: std::time::Instant = std::time::Instant::now();
    }
    ORIGIN.with(|origin| origin.elapsed().as_nanos() as u64)
}

/// The counter's ticks a second.
#[cfg(not(all(target_arch = "aarch64", not(miri))))]
pub(crate) fn frequency() -> u64 {
    1_000_000_000
}

/// Arms the thread's trace with room for `stamps` stamps and empties it.
pub(crate) fn arm(stamps: usize) {
    TRACE.with(|trace| {
        let mut trace = trace.borrow_mut();
        trace.clear();
        trace.reserve(stamps);
    });
    ARMED.with(|armed| armed.set(true));
}

/// Disarms the thread's trace and returns its stamps in the order their calls returned.
pub(crate) fn disarm() -> Vec<Stamp> {
    ARMED.with(|armed| armed.set(false));
    TRACE.with(|trace| std::mem::take(&mut *trace.borrow_mut()))
}

/// The counter at a double's entry while the thread's trace is armed.
#[inline]
pub(crate) fn entered() -> Option<u64> {
    ARMED.with(Cell::get).then(counter)
}

/// Records a double's call that began at `entered`; a trace at its reserved length keeps what it holds.
#[inline]
pub(crate) fn left(point: Point, count: u32, detail: u32, entered: Option<u64>) {
    let Some(entered) = entered else { return };
    let left = counter();
    TRACE.with(|trace| {
        let mut trace = trace.borrow_mut();
        if trace.len() < trace.capacity() {
            trace.push(Stamp {
                point,
                count,
                detail,
                entered,
                left,
            });
        }
    });
}

/// Records the begin or the end of a measured turn.
#[inline]
pub(crate) fn turn(point: Point) {
    let at = entered();
    if let Some(at) = at {
        TRACE.with(|trace| {
            let mut trace = trace.borrow_mut();
            if trace.len() < trace.capacity() {
                trace.push(Stamp {
                    point,
                    count: 0,
                    detail: 0,
                    entered: at,
                    left: at,
                });
            }
        });
    }
}

/// Records one pass of a kernel over `bytes` bytes while the thread's trace is armed.
#[inline]
pub(crate) fn passed(point: Point, bytes: usize) {
    let at = entered();
    left(point, u32::try_from(bytes).unwrap_or(u32::MAX), 0, at);
}
