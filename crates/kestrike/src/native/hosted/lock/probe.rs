//! The wake probe of the lock's cases: where a publish call made its wakes, which calls stored the lock's word of the polling side's work, and which calls signalled the polling condition, read on the thread that made them.
//!
//! In the test build [`Shared::publish`](super::Shared::publish) tells the probe of the release of its section's guard, from the one call by which every build releases that guard and with the table unlocked, and of each wake it is about to make. A case arms its thread with room for the record and reads it behind the call: the release and the wakes, in the order the thread made them. A wake that stands ahead of the release was made with the table locked, and a record with no release is of a call whose guard was dropped another way, or of a call with no report, which takes no guard.
//!
//! The word. In the test build the lock's word is this module's [`Word`], the standard atomic under a `store` that makes the store and notes it, with the value stored, in one method. So a case reads each store of the word its thread made, by whichever line of the lock made it, and a line that stores where the lock's rule has none is noted as any other. Which calls store is the writer's rule. A section that writes through the lock's conditional writer stores where it changed the table's answer and nowhere else, so such a section that left the answer as it stood notes no store. The close, the stop, a containment and a turn's own section write through the unconditional writer, and each notes one store whatever the word was: a second close, a stop behind a close, a containment of a closed table and a turn that left the table's answer as it stood among them.
//!
//! The polling condition. The lock tells the probe of each signal of its polling condition that it is about to make, beside that signal, so a case reads on the signalling thread that its call signalled. A section signals where it read the polling thread parked, so a call that found no sleeper notes none.
//!
//! The record is the calling thread's own: another thread's hold of the mutex at a wake changes nothing in it, and an armed thread alone notes. The probe reads the wakes and the signals a call tells it of, the one release that call tells it of and each store through the test build's word; a wake or a signal the call makes untold and a second guard of the table are outside it. The test build compiles it, Loom's build leaves it out.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};

/// What an armed thread notes. The order of the notes is the record: a case reads it as the thread made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Noted {
    /// The publish section's guard of the table was dropped, which unlocked the table.
    Released,
    /// A wake of the waiters of this entry.
    Woke(u32),
    /// A store of the lock's word of the polling side's work, with the value stored.
    Stored(bool),
    /// A signal of the polling condition.
    Signalled,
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

/// The lock's word of the polling side's work in the test build: the standard atomic, read and written with the orderings the lock names at each call, under a store that notes itself.
pub(crate) struct Word(AtomicBool);

impl Word {
    pub(crate) fn new(has: bool) -> Self {
        Self(AtomicBool::new(has))
    }

    pub(crate) fn load(&self, order: Ordering) -> bool {
        self.0.load(order)
    }

    /// Stores `has` and notes the store on the calling thread. The store and its note are this one method's, so no line of the lock stores the word unnoted.
    pub(crate) fn store(&self, has: bool, order: Ordering) {
        self.0.store(has, order);
        note(Noted::Stored(has));
    }
}

/// Notes that the calling thread dropped the publish section's guard of the table.
pub(crate) fn released() {
    note(Noted::Released);
}

/// Notes a wake of the waiters of `entry` that the calling thread is about to make.
pub(crate) fn woke(entry: u32) {
    note(Noted::Woke(entry));
}

/// Notes a signal of the polling condition that the calling thread is about to make.
pub(crate) fn signalled() {
    note(Noted::Signalled);
}

/// Arms the calling thread with room for `wakes` notes and one more, as one release and `wakes` wakes are, so that a call which notes no more allocates nothing for the probe.
pub(crate) fn arm(wakes: usize) {
    NOTED.set(Some(Vec::with_capacity(wakes + 1)));
}

/// Disarms the calling thread and returns what it noted, in order.
pub(crate) fn noted() -> Vec<Noted> {
    NOTED.take().unwrap_or_default()
}
