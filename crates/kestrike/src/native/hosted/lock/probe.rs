//! The wake probe of the lock's cases: where a publish call made its wakes, read on the thread that made them.
//!
//! In the test build [`Shared::publish`](super::Shared::publish) takes the table through [`watch`], whose guard tells the probe of its own drop, which releases the lock, and the call tells the probe of each wake it is about to make. A case arms its thread with room for the record and reads it behind the call: the release and the wakes, in the order the thread made them. A wake that stands ahead of the release was made with the table locked, and a record with no release is of a call that watched no guard.
//!
//! The record is the calling thread's own: another thread's hold of the mutex at a wake changes nothing in it, and an armed thread alone notes. The probe reads the wakes a call tells it of and the one guard the call watched; a wake the call makes untold, and a second guard of the table, are outside it. The test build compiles it, Loom's build leaves it out.

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::sync::MutexGuard;

use crate::net::driver::table::Table;

/// What an armed thread notes. The order of the notes is the record: a case reads it as the thread made it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Noted {
    /// A watched guard of the table dropped and released the lock.
    Released,
    /// A wake of the waiters of this entry.
    Woke(u32),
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

/// A guard of the table that notes its own drop, and stands for the guard it wraps wherever its holder borrows it.
pub(crate) struct Watched<'a>(MutexGuard<'a, Table>);

/// Wraps `table` in a guard that notes its drop.
pub(crate) fn watch(table: MutexGuard<'_, Table>) -> Watched<'_> {
    Watched(table)
}

impl Drop for Watched<'_> {
    /// Notes the release; the wrapped guard unlocks right behind it, with no statement of its holder between.
    fn drop(&mut self) {
        note(Noted::Released);
    }
}

impl<'a> Deref for Watched<'a> {
    type Target = MutexGuard<'a, Table>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Watched<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// Notes a wake of the waiters of `entry` that the calling thread is about to make.
pub(crate) fn woke(entry: u32) {
    note(Noted::Woke(entry));
}

/// Arms the calling thread with room for one watched guard's release and `wakes` wakes, so that a call which notes no more allocates nothing for the probe.
pub(crate) fn arm(wakes: usize) {
    NOTED.set(Some(Vec::with_capacity(wakes + 1)));
}

/// Disarms the calling thread and returns what it noted, in order.
pub(crate) fn noted() -> Vec<Noted> {
    NOTED.take().unwrap_or_default()
}
