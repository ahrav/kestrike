//! Research arm of bet 43 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! Switch 16 runs a DATA frame's digest behind the two header blocks of its tag. Switch 15 asks the second-level cache for sixteen lines of that body ahead of the first block and behind each of the two. Switch 17 has the digest of a body ask for its own lines three steps ahead.

use std::cell::Cell;

thread_local! {
    pub(crate) static LATE43: Cell<u64> = const { Cell::new(0) };
    pub(crate) static STATIONS43: Cell<u64> = const { Cell::new(0) };
    pub(crate) static TAILS43: Cell<u64> = const { Cell::new(0) };
    pub(crate) static TOP43: Cell<usize> = const { Cell::new(0) };
}

#[inline(always)]
fn block16(address: usize) {
    // SAFETY: `prfm` takes `address` as a hint alone.
    unsafe {
        core::arch::asm!(
            "prfm pldl2keep, [{p}]",
            "prfm pldl2keep, [{p}, #64]",
            "prfm pldl2keep, [{p}, #128]",
            "prfm pldl2keep, [{p}, #192]",
            "prfm pldl2keep, [{p}, #256]",
            "prfm pldl2keep, [{p}, #320]",
            "prfm pldl2keep, [{p}, #384]",
            "prfm pldl2keep, [{p}, #448]",
            "prfm pldl2keep, [{p}, #512]",
            "prfm pldl2keep, [{p}, #576]",
            "prfm pldl2keep, [{p}, #640]",
            "prfm pldl2keep, [{p}, #704]",
            "prfm pldl2keep, [{p}, #768]",
            "prfm pldl2keep, [{p}, #832]",
            "prfm pldl2keep, [{p}, #896]",
            "prfm pldl2keep, [{p}, #960]",
            p = in(reg) address,
            options(nostack, preserves_flags, readonly)
        )
    };
}

/// Zero, known to the processor once `x` is.
#[inline(always)]
fn after(x: u32) -> usize {
    let zero: u64;
    // SAFETY: two shifts of a register.
    unsafe {
        core::arch::asm!("lsr {z}, {x}, #63", "lsr {z}, {z}, #1", x = in(reg) u64::from(x), z = out(reg) zero, options(nomem, nostack, pure))
    };
    zero as usize
}

/// Station `k` of `body`: sixteen lines from `body + 1024 * k`, issued behind `x`, when the body holds them.
#[inline(always)]
pub(crate) fn station(body: &[u8], k: usize, x: u32) {
    let k = k + usize::from(TOP43.get() == body.as_ptr().addr());
    if super::arm13::on(15) && body.len() >= (k + 1) * 1024 && knobs().1 >> k & 1 == 1 {
        let behind = if knobs().3 == 1 { after(x) } else { 0 };
        block16(body.as_ptr().addr() + k * 1024 + behind);
        STATIONS43.set(STATIONS43.get() + 1);
    }
}

/// The distance at which a body's digest asks for its own lines, or zero.
#[inline(always)]
pub(crate) fn own_tail(body: &[u8]) -> usize {
    if super::arm13::on(17) && body.len() >= 4096 {
        TAILS43.set(TAILS43.get() + 1);
        super::arm23::LIMIT.set(body.as_ptr().addr() + body.len());
        knobs().0
    } else {
        0
    }
}

pub(crate) fn take() -> String {
    let line = format!("late={} stations={} tails={}", LATE43.get(), STATIONS43.get(), TAILS43.get());
    LATE43.set(0);
    STATIONS43.set(0);
    TAILS43.set(0);
    line
}

/// `E43_TAIL` (bytes, default 3072) and `E43_STATIONS` (a mask of the three stations, default 7).
fn knobs() -> (usize, usize, usize, usize) {
    static KNOBS: std::sync::OnceLock<(usize, usize, usize, usize)> = std::sync::OnceLock::new();
    *KNOBS.get_or_init(|| {
        let number = |name: &str, default: usize| {
            std::env::var(name).ok().and_then(|text| text.parse().ok()).unwrap_or(default)
        };
        (number("E43_TAIL", 3072), number("E43_STATIONS", 7), number("E43_TOP", 0), number("E43_DEP", 1))
    })
}

/// With `E43_TOP=1`: sixteen lines of the batch's first body of 1,024 bytes or more, at the batch's top; that body's stations then ask for the lines behind these.
pub(crate) fn top(bytes: &[u8], header: usize) {
    if knobs().2 == 1 && bytes.len() >= header + 1024 {
        block16(bytes.as_ptr().addr() + header);
        TOP43.set(bytes.as_ptr().addr() + header);
        STATIONS43.set(STATIONS43.get() + 1);
    }
}
