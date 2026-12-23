//! Each thread tracks ACK counts alongside its client ACK settings.

use std::cell::Cell;

/// `receipt`, `grant_only`, `gap` and `repeat` count calls of [`sent`]; `moved`, `raised` and `unchanged` count
/// calls of [`taken`]. `held` records the maximum value passed to [`holds`] since the thread's last [`take`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) receipt: u32,
    pub(crate) grant_only: u32,
    pub(crate) gap: u32,
    pub(crate) repeat: u32,
    pub(crate) moved: u32,
    pub(crate) raised: u32,
    pub(crate) unchanged: u32,
    pub(crate) held: u32,
}

const ZERO: Counts = Counts {
    receipt: 0,
    grant_only: 0,
    gap: 0,
    repeat: 0,
    moved: 0,
    raised: 0,
    unchanged: 0,
    held: 0,
};

thread_local! {
    static STRICT: Cell<bool> = const { Cell::new(false) };
    static EVERY: Cell<u32> = const { Cell::new(1) };
    static COUNTS: Cell<Counts> = const { Cell::new(ZERO) };
}

/// Passing zero for `every` selects 1.
pub(crate) fn set(strict: bool, every: u32) {
    STRICT.with(|cell| cell.set(strict));
    EVERY.with(|cell| cell.set(every.max(1)));
}

#[inline]
pub(crate) fn strict() -> bool {
    STRICT.with(Cell::get)
}

#[inline]
pub(crate) fn every() -> u32 {
    EVERY.with(Cell::get)
}

pub(crate) fn take() -> Counts {
    COUNTS.with(|cell| cell.replace(ZERO))
}

fn count(change: impl FnOnce(&mut Counts)) {
    COUNTS.with(|cell| {
        let mut counts = cell.get();
        change(&mut counts);
        cell.set(counts);
    });
}

pub(crate) fn sent(moved: bool, raised: bool, mask: bool) {
    count(|counts| match (mask, moved, raised) {
        (true, _, _) => counts.gap += 1,
        (false, true, _) => counts.receipt += 1,
        (false, false, true) => counts.grant_only += 1,
        (false, false, false) => counts.repeat += 1,
    });
}

pub(crate) fn taken(moved: bool, raised: bool) {
    count(|counts| match (moved, raised) {
        (true, _) => counts.moved += 1,
        (false, true) => counts.raised += 1,
        (false, false) => counts.unchanged += 1,
    });
}

pub(crate) fn holds(held: u32) {
    count(|counts| counts.held = counts.held.max(held));
}
