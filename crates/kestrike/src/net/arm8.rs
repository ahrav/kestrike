//! Research switches for the frames of a GET whose content its DATA frames also hold.
//!
//! `NO_START`: the owner stages no START and the client binds the manifest from the first authenticated DATA header.
//! `NO_COMPLETE`: the client decides the GET when its receipt base reaches the manifest's count and its last ACK was handed to the transport, and the owner ends the request on that ACK and stages no COMPLETE.
//! `BIND_DATA`: the client binds the manifest from the first authenticated DATA header of a request with none bound, and the owner sends every frame as the tree does.
//! `NETCOLD`: the simulated link leaves each delivered datagram out of the processor's caches; its flush and its copy are timed apart.
//! The research form runs under a link with no loss.

use std::cell::Cell;

const LINE: usize = 64;

thread_local! {
    pub(crate) static NO_START: Cell<bool> = const { Cell::new(false) };
    pub(crate) static NO_COMPLETE: Cell<bool> = const { Cell::new(false) };
    pub(crate) static BIND_DATA: Cell<bool> = const { Cell::new(false) };
    pub(crate) static NETCOLD: Cell<bool> = const { Cell::new(false) };
    pub(crate) static NET_FLUSH_NS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static NET_COPY_NS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static NET_FLUSHED: Cell<u64> = const { Cell::new(0) };
    /// Bet 40: the flush time and the flushed datagrams by the end a datagram was delivered to, 0 the client and 1 the owner.
    pub(crate) static NET_FLUSH_SIDE: [Cell<u64>; 6] = const { [Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0)] };
    /// Manifests the owner bound, STARTs it left unstaged, requests it ended on the last ACK.
    pub(crate) static OWNER_BOUND: Cell<u64> = const { Cell::new(0) };
    pub(crate) static STARTS_FOLDED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static ENDED_AT_ACK: Cell<u64> = const { Cell::new(0) };
    /// Manifests the client bound from a DATA header, GETs it decided at its last ACK.
    pub(crate) static BOUND_BY_DATA: Cell<u64> = const { Cell::new(0) };
    pub(crate) static DECIDED_AT_ACK: Cell<u64> = const { Cell::new(0) };
    /// Frames the client admitted as a response, by kind: START, DATA, COMPLETE.
    pub(crate) static SEEN_START: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SEEN_DATA: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SEEN_COMPLETE: Cell<u64> = const { Cell::new(0) };
}

/// The environment's standing values, read once: `KESTRIKE_ARM8_NO_START=1`, `KESTRIKE_ARM8_NO_COMPLETE=1` and `KESTRIKE_ARM8_BIND_DATA=1` set a switch for every thread.
static STANDING: std::sync::OnceLock<(bool, bool, bool)> = std::sync::OnceLock::new();

#[inline]
fn standing() -> (bool, bool, bool) {
    *STANDING.get_or_init(|| {
        let set = |name| std::env::var(name).is_ok_and(|value| value == "1");
        (
            set("KESTRIKE_ARM8_NO_START"),
            set("KESTRIKE_ARM8_NO_COMPLETE"),
            set("KESTRIKE_ARM8_BIND_DATA"),
        )
    })
}

#[inline]
pub(crate) fn bind_data() -> bool {
    BIND_DATA.get() || standing().2
}

#[inline]
pub(crate) fn no_start() -> bool {
    NO_START.get() || standing().0
}

#[inline]
pub(crate) fn no_complete() -> bool {
    NO_COMPLETE.get() || standing().1
}

#[inline]
pub(crate) fn count(sum: &'static std::thread::LocalKey<Cell<u64>>) {
    sum.set(sum.get() + 1);
}

#[inline(always)]
pub(crate) fn ticks() -> u64 {
    let value: u64;
    // SAFETY: the counter read and the barrier touch no memory.
    unsafe {
        core::arch::asm!("isb", "mrs {0}, cntvct_el0", out(reg) value, options(nostack, nomem, preserves_flags))
    };
    value
}

/// Adds the counter's ticks since `from` to `sum`.
#[inline(always)]
pub(crate) fn spent(sum: &'static std::thread::LocalKey<Cell<u64>>, from: u64) {
    sum.set(sum.get() + (ticks() - from));
}

/// Cleans and invalidates every line of a delivered datagram when `NETCOLD` is set, and counts the time it took.
#[inline(never)]
pub(crate) fn nic_wrote(start: *const u8, len: usize) {
    if !NETCOLD.get() {
        return;
    }
    let from = ticks();
    let (mut at, end) = (start.addr() & !(LINE - 1), start.addr() + len);
    while at < end {
        // SAFETY: `at` lies in the receive buffer the link just wrote; the instruction changes no byte of it.
        unsafe { core::arch::asm!("dc civac, {0}", in(reg) at, options(nostack, preserves_flags)) };
        at += LINE;
    }
    // SAFETY: a barrier.
    unsafe { core::arch::asm!("dsb ish", options(nostack, preserves_flags)) };
    // Bet 40: the write is `SETTLE40` ns old before the poll reads the datagram; the wait is booked with the flush.
    let settle = settle40();
    while settle > 0 && ticks() - from < settle {}
    NET_FLUSH_NS.set(NET_FLUSH_NS.get() + (ticks() - from));
    NET_FLUSHED.set(NET_FLUSHED.get() + 1);
}

/// Zeroes the counters, between passes.
pub(crate) fn reset() {
    NET_FLUSH_SIDE.with(|sides| sides.iter().for_each(|side| side.set(0)));
    for sum in [
        &NET_FLUSH_NS,
        &NET_COPY_NS,
        &NET_FLUSHED,
        &OWNER_BOUND,
        &STARTS_FOLDED,
        &ENDED_AT_ACK,
        &BOUND_BY_DATA,
        &DECIDED_AT_ACK,
        &SEEN_START,
        &SEEN_DATA,
        &SEEN_COMPLETE,
    ] {
        sum.set(0);
    }
}

/// Bet 40: books `ticks` of flush time and one datagram to the end `side` it was delivered to.
#[inline]
pub(crate) fn flushed_toward(side: usize, ticks: u64) {
    if ticks == 0 {
        return;
    }
    NET_FLUSH_SIDE.with(|sides| {
        sides[side & 1].set(sides[side & 1].get() + ticks);
        sides[2 + (side & 1)].set(sides[2 + (side & 1)].get() + 1);
    });
}

/// Bet 40: books `ticks` of the link's delivery copy to the end `side` the datagram was delivered to.
#[inline]
pub(crate) fn copied_toward(side: usize, ticks: u64) {
    NET_FLUSH_SIDE.with(|sides| sides[4 + (side & 1)].set(sides[4 + (side & 1)].get() + ticks));
}

/// Bet 40: `SETTLE40`, the ns a flushed datagram's write lies behind the poll that reads it; 0 where unset.
#[inline]
fn settle40() -> u64 {
    static SETTLE: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *SETTLE.get_or_init(|| {
        std::env::var("SETTLE40")
            .ok()
            .and_then(|text| text.parse().ok())
            .unwrap_or(0)
    })
}
