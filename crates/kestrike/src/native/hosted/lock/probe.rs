//! The wake probe of the lock's cases: where a publish call made its wakes, and which sections stored the lock's word of the polling side's work, read on the thread that made them.
//!
//! In the test build [`Shared::publish`](super::Shared::publish) tells the probe of the release of its section's guard, from the one call by which every build releases that guard and with the table unlocked, and of each wake it is about to make. A case arms its thread with room for the record and reads it behind the call: the release and the wakes, in the order the thread made them. A wake that stands ahead of the release was made with the table locked, and a record with no release is of a call whose guard was dropped another way, or of a call with no report, which takes no guard. The lock's two stores of its word tell the probe as well, each behind its store and with the value stored, so a case reads which of its calls wrote the word: a section that changed nothing of the table's answer notes no store.
//!
//! The record is the calling thread's own: another thread's hold of the mutex at a wake changes nothing in it, and an armed thread alone notes. The probe reads the wakes a call tells it of, the one release that call tells it of and the stores the lock's two writers of the word tell it of; a wake the call makes untold, a second guard of the table and a store of the word made another way are outside it. The test build compiles it, Loom's build leaves it out.

use std::cell::RefCell;

/// What an armed thread notes. The order of the notes is the record: a case reads it as the thread made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Noted {
    /// The publish section's guard of the table was dropped, which unlocked the table.
    Released,
    /// A wake of the waiters of this entry.
    Woke(u32),
    /// A store of the lock's word of the polling side's work, with the value stored.
    Stored(bool),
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

/// Notes a store of `has` to the lock's word of the polling side's work, which the calling thread made inside its section.
pub(crate) fn stored(has: bool) {
    note(Noted::Stored(has));
}

/// Arms the calling thread with room for `wakes` notes and one more, as one release and `wakes` wakes are, so that a call which notes no more allocates nothing for the probe.
pub(crate) fn arm(wakes: usize) {
    NOTED.set(Some(Vec::with_capacity(wakes + 1)));
}

/// Disarms the calling thread and returns what it noted, in order.
pub(crate) fn noted() -> Vec<Noted> {
    NOTED.take().unwrap_or_default()
}
