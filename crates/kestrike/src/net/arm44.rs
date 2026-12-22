//! Research arm of bet 44 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! Switch 18: `verify` runs the DATA digests of a command's whole fragments ahead of its chunk folds and keeps them here by address and length; the owner's delivery takes each from here. Switch 19: those digests ask for their own lines `E44_AHEAD` bytes ahead (default 4096), up to the end of the command's handed-off bytes. Switch 20: three requests of sixteen lines for the first 3,072 handed-off bytes, at the start of the header's fold.

use std::cell::{Cell, RefCell};
use std::ops::Range;

use super::auth::KeyRing;
use super::datagram::PeerId;
use super::geometry::FRAGMENT_LEN;

#[derive(Clone, Copy)]
struct Session {
    ring: *const KeyRing,
    peer: PeerId,
    endpoint: u32,
    nonces: ([u8; 16], [u8; 16]),
}

thread_local! {
    static SESSION: Cell<Option<Session>> = const { Cell::new(None) };
    static MEMO: RefCell<Vec<(usize, usize, [u8; 16])>> = const { RefCell::new(Vec::new()) };
    pub(crate) static AHEAD44: Cell<u64> = const { Cell::new(0) };
    pub(crate) static TAKEN44: Cell<u64> = const { Cell::new(0) };
    pub(crate) static MISSED44: Cell<u64> = const { Cell::new(0) };
    pub(crate) static TOPS44: Cell<u64> = const { Cell::new(0) };
    static LAST: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    static NEXT: Cell<u64> = const { Cell::new(0) };
    static DUE: Cell<u64> = const { Cell::new(0) };
}

fn distance() -> usize {
    static AHEAD: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *AHEAD.get_or_init(|| std::env::var("E44_AHEAD").ok().and_then(|text| text.parse().ok()).unwrap_or(4096))
}

#[inline]
pub(crate) fn on() -> bool {
    super::arm13::on(18)
}

/// The session whose data key the owner's delivery digests under.
#[inline]
pub(crate) fn session(ring: &KeyRing, peer: PeerId, endpoint: u32, nonces: ([u8; 16], [u8; 16])) {
    if on() {
        SESSION.set(Some(Session { ring, peer, endpoint, nonces }));
    }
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

/// Station `k` of a command's bytes behind its header: sixteen lines from `bytes + from + 1024 * k`, when the buffer holds them.
#[inline]
pub(crate) fn top(bytes: &[u8], from: usize, k: usize) {
    if super::arm13::on(20) && bytes.len() >= from + (k + 1) * 1024 {
        block16(bytes.as_ptr().addr() + from + k * 1024);
        TOPS44.set(TOPS44.get() + 1);
    }
}

/// Digests each whole fragment of `handed`, the bytes a command hands off, which hold bytes `range` of a transfer of `total` bytes, and keeps the digests for [`taken`].
#[inline(never)]
pub(crate) fn ahead(handed: &[u8], range: Range<u64>, total: u64, first: bool, upto: u64, whole: bool) {
    let Some(session) = SESSION.get() else {
        return;
    };
    let base = handed.as_ptr().addr();
    MEMO.with_borrow_mut(|memo| {
        let held = |at: usize| at >= base && at < base + handed.len();
        let fragment = u64::from(FRAGMENT_LEN);
        if first {
            if LAST.get() == (base, handed.len()) && memo.iter().any(|&(at, _, _)| held(at)) {
                return;
            }
            LAST.set((base, handed.len()));
            NEXT.set(range.start.div_ceil(fragment));
            memo.retain(|&(at, _, _)| !held(at));
        } else if LAST.get() != (base, handed.len()) {
            return;
        }
        let own = super::arm13::on(19);
        let was = (super::arm23::AHEAD.get(), super::arm23::LIMIT.get());
        if own {
            super::arm23::AHEAD.set(distance());
            super::arm23::LIMIT.set(base + handed.len());
        }
        let mut index = NEXT.get();
        loop {
            let start = index * fragment;
            let end = (start + fragment).min(total);
            if start >= end || end > range.end || start >= upto || (whole && end > upto) {
                break;
            }
            let bytes = &handed[(start - range.start) as usize..(end - range.start) as usize];
            // SAFETY: the owner's key ring stands where it stood when the delivery named it, for the whole of the pair's loop.
            let ring = unsafe { &*session.ring };
            if let Some(digest) = ring.data_digest(session.peer, session.endpoint, session.nonces, [bytes, &[]]) {
                memo.push((bytes.as_ptr().addr(), bytes.len(), digest));
                AHEAD44.set(AHEAD44.get() + 1);
            }
            index += 1;
        }
        NEXT.set(index);
        let start = index * fragment;
        DUE.set(if start >= (start + fragment).min(total) || (start + fragment).min(total) > range.end { u64::MAX } else { start });
        if own {
            super::arm23::AHEAD.set(was.0);
            super::arm23::LIMIT.set(was.1);
        }
    });
}

/// The digest [`ahead`] kept for exactly `bytes`, taken out.
#[inline]
pub(crate) fn taken(bytes: &[u8]) -> Option<[u8; 16]> {
    if !on() {
        return None;
    }
    let key = (bytes.as_ptr().addr(), bytes.len());
    let found = MEMO.with_borrow_mut(|memo| {
        let at = memo.iter().position(|&(at, len, _)| (at, len) == key)?;
        Some(memo.swap_remove(at).2)
    });
    let count = if found.is_some() { &TAKEN44 } else { &MISSED44 };
    count.set(count.get() + 1);
    found
}

pub(crate) fn take() -> String {
    let line = format!(
        "ahead={} taken={} missed={} tops={} kept={}",
        AHEAD44.get(),
        TAKEN44.get(),
        MISSED44.get(),
        TOPS44.get(),
        MEMO.with_borrow(|memo| memo.len())
    );
    for count in [&AHEAD44, &TAKEN44, &MISSED44, &TOPS44] {
        count.set(0);
    }
    line
}

/// Whether a fragment the current command has not digested starts before `upto`, a transfer offset.
#[inline(always)]
pub(crate) fn due(upto: u64) -> bool {
    DUE.get() < upto
}
