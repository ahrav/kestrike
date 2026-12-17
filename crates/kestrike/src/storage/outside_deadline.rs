//! [`KEEP`] and [`RENEW`] specify deadline adjustments in clock ticks for probes on the calling thread.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::os::Platform;
use super::owner::Storage;
use super::slot::{Record, deadline_seconds, expired};
use super::tables::SlotState;
use super::word;

thread_local! {
    /// The expiry sweep retains a resident for `KEEP` ticks past its deadline.
    pub(crate) static KEEP: Cell<u64> = const { Cell::new(0) };
    /// When `RENEW` is positive, `renew` measures the new lifetime in ticks from `now`.
    pub(crate) static RENEW: Cell<u64> = const { Cell::new(0) };
    /// A sweep that ends a pass starts its next pass `REST` ticks later or more.
    pub(crate) static REST: Cell<u64> = const { Cell::new(0) };
    static RENEWED: Cell<u64> = const { Cell::new(0) };
}

pub(crate) fn set(keep: u64, renew: u64, rest: u64) {
    KEEP.with(|cell| cell.set(keep));
    RENEW.with(|cell| cell.set(renew));
    REST.with(|cell| cell.set(rest));
}

pub(super) fn rested(bound: u32, sample: u64) -> u32 {
    match REST.with(Cell::get) {
        0 => bound,
        rest => bound.max(deadline_seconds(sample.saturating_add(rest))),
    }
}

pub(super) fn kept(sample: u64) -> u64 {
    sample.saturating_sub(KEEP.with(Cell::get))
}

pub(super) fn renew(record: &Record, now: u64) {
    let lifetime = RENEW.with(Cell::get);
    if lifetime == 0 {
        return;
    }
    record.set_expires_at_s(deadline_seconds(now.saturating_add(lifetime)));
    RENEWED.with(|count| count.set(count.get() + 1));
}

pub(crate) fn take_renewed() -> u64 {
    RENEWED.with(Cell::take)
}

pub(crate) fn standing<P: Platform>(storage: &Storage<P>, now: u64) -> (u64, u64) {
    let Some(live) = storage.live_pool() else {
        return (0, 0);
    };
    let (mut residents, mut gone) = (0, 0);
    for record in live.records() {
        if word::state(record.ident.load(Ordering::Relaxed)) == SlotState::Resident {
            residents += 1;
            gone += u64::from(expired(now, record.expires_at_s()));
        }
    }
    (residents, gone)
}

pub(crate) fn gone<P: Platform>(storage: &Storage<P>, slot: usize, now: u64) -> bool {
    let record = storage
        .live_pool()
        .and_then(|live| live.records().get(slot));
    record.is_some_and(|record| expired(now, record.expires_at_s()))
}
