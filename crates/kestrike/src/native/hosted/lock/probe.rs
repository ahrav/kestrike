//! The wake probe of the lock's cases: where a publish call made its wakes, read on the thread that made them.
//!
//! In the test build [`Shared::publish`](super::Shared::publish) tells the probe of the release of its section's guard, from the one call by which every build releases that guard and with the table unlocked, and of each wake it is about to make. A case arms its thread with room for the record and reads it behind the call: the release and the wakes, in the order the thread made them. A wake that stands ahead of the release was made with the table locked, and a record with no release is of a call whose guard was dropped another way.
//!
//! The record is the calling thread's own: another thread's hold of the mutex at a wake changes nothing in it, and an armed thread alone notes. The probe reads the wakes a call tells it of and the one release that call tells it of; a wake the call makes untold, and a second guard of the table, are outside it. The test build compiles it, Loom's build leaves it out.

use std::cell::RefCell;

/// What an armed thread notes. The order of the notes is the record: a case reads it as the thread made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Noted {
    /// The publish section's guard of the table was dropped, which unlocked the table.
    Released,
    /// A wake of the waiters of this entry.
    Woke(u32),
    /// A wake of the first-of-several condition.
    WokeFirst,
}

thread_local! {
    /// What the calling thread noted since it was armed, in order. `None` while the thread is not armed.
    static NOTED: RefCell<Option<Vec<Noted>>> = const { RefCell::new(None) };
}

/// Notes `what` where the calling thread is armed.
fn note(what: Noted) {
    NOTED.with_borrow_mut(|noted| {
        if let Some(noted) = noted {
            noted.push(what);
        }
    });
}

/// Notes that the calling thread dropped the publish section's guard of the table.
pub(crate) fn released() {
    note(Noted::Released);
}

/// Notes a wake of the waiters of `entry` that the calling thread is about to make.
pub(crate) fn woke(entry: u32) {
    note(Noted::Woke(entry));
}

/// Notes a wake of the first-of-several condition that the calling thread is about to make.
pub(crate) fn woke_first() {
    note(Noted::WokeFirst);
}

/// Arms the calling thread with room for one release and `wakes` wakes, so that a call which notes no more allocates nothing for the probe.
pub(crate) fn arm(wakes: usize) {
    NOTED.set(Some(Vec::with_capacity(wakes + 1)));
}

/// Disarms the calling thread and returns what it noted, in order.
pub(crate) fn noted() -> Vec<Noted> {
    NOTED.take().unwrap_or_default()
}
