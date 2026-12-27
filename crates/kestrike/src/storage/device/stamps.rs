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
    /// A data digest over `count` bytes. For a timed pass, `detail` holds the thread's label at the pass's drop;
    /// [`passed`] sets `detail` to 0.
    Digest,
    /// A SHA-256 kernel's call over `count` bytes of blocks.
    Sha,
    Copy,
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
    static TIMED: Cell<bool> = const { Cell::new(false) };
    static PASSING: Cell<bool> = const { Cell::new(false) };
    static LABEL: Cell<u32> = const { Cell::new(0) };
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

/// Enables or disables timing of the thread's outermost kernel passes from [`pass`] to the guard's drop.
pub(crate) fn time_passes(timed: bool) {
    TIMED.with(|cell| cell.set(timed));
}

/// If [`pass`] read the counter, dropping `Pass` records a stamp spanning that read to the drop.
pub(crate) struct Pass {
    point: Point,
    bytes: u32,
    entered: Option<u64>,
}

/// With timing enabled, an armed trace and no pass open on the thread, the guard's drop records a stamp from
/// this call to the drop, with the thread's label as `detail`. With timing disabled, a build with debug
/// assertions calls [`passed`] and a build without them records nothing.
#[inline]
pub(crate) fn pass(point: Point, bytes: usize) -> Pass {
    let mut entered = None;
    if TIMED.with(Cell::get) {
        if !PASSING.with(|open| open.replace(true)) {
            entered = self::entered();
            if entered.is_none() {
                PASSING.with(|open| open.set(false));
            }
        }
    } else if cfg!(debug_assertions) {
        passed(point, bytes);
    }
    Pass {
        point,
        bytes: u32::try_from(bytes).unwrap_or(u32::MAX),
        entered,
    }
}

impl Drop for Pass {
    #[inline]
    fn drop(&mut self) {
        if self.entered.is_some() {
            left(self.point, self.bytes, LABEL.with(Cell::get), self.entered);
            PASSING.with(|open| open.set(false));
        }
    }
}

/// Dropping `Labelled` restores the label the thread held when [`labelled`] was called.
pub(crate) struct Labelled(u32);

/// Sets the thread's label to `label` until the guard drops.
#[inline]
pub(crate) fn labelled(label: u32) -> Labelled {
    Labelled(LABEL.with(|cell| cell.replace(label)))
}

impl Drop for Labelled {
    #[inline]
    fn drop(&mut self) {
        LABEL.with(|cell| cell.set(self.0));
    }
}
