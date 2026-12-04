//! `Kept` is a list of thread handles that are joined once their threads
//! have finished and are never dropped while the list lives.
//!
//! The list never waits for a thread that still runs. A handle goes in
//! under the list's lock, and a join takes the handles of finished threads
//! out under that lock and joins them outside it, so a join holds off no
//! other caller of the list. A join of a finished thread waits only for
//! that thread's exit, its thread-local destructors included.
//!
//! The list decides nothing about a thread's result: each join's outcome
//! goes to the caller, which drops it or passes it to [`forget_payload`].

use std::mem;
use std::sync::PoisonError;
use std::thread;
use std::vec;
#[cfg(not(all(test, loom)))]
use std::{
    sync::{Mutex, MutexGuard},
    thread::JoinHandle,
};

#[cfg(all(test, loom))]
use crate::modeled::{Mutex, MutexGuard, thread::JoinHandle};

/// The handles of threads that return a `T`, kept until their threads have
/// finished. A static holds a list, so the list is never dropped.
#[derive(Debug)]
pub struct Kept<T> {
    handles: Mutex<Vec<JoinHandle<T>>>,
}

impl<T> Kept<T> {
    /// An empty list.
    #[cfg(not(all(test, loom)))]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            handles: Mutex::new(Vec::new()),
        }
    }

    /// An empty list. The model's lock is made at run time, so this `new`
    /// is no `const fn`.
    #[cfg(all(test, loom))]
    pub(crate) fn new() -> Self {
        Self {
            handles: Mutex::new(Vec::new()),
        }
    }

    fn handles(&self) -> MutexGuard<'_, Vec<JoinHandle<T>>> {
        self.handles.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds `handles` without waiting for any thread and returns the
    /// number of handles the list then holds, read in the same hold of the
    /// lock. `handles` is iterated under the lock.
    pub fn keep(&self, handles: impl IntoIterator<Item = JoinHandle<T>>) -> usize {
        let mut kept = self.handles();
        kept.extend(handles);
        kept.len()
    }

    /// Joins every kept handle whose thread has finished, outside the
    /// list's lock, and gives each join's result to `outcome`. The handle
    /// of the calling thread is never among them, since that thread has
    /// not finished.
    pub fn join_finished(&self, outcome: impl FnMut(thread::Result<T>)) {
        self.keep_and_join_finished([], outcome);
    }

    /// Adds `handles` and takes out the handles of finished threads in one
    /// hold of the lock, then joins those outside it and gives each join's
    /// result to `outcome`. When `outcome` panics, the handles taken out
    /// and not yet joined go back into the list ahead of the unwind, so
    /// the panic drops none of them and a later join takes them.
    pub fn keep_and_join_finished(
        &self,
        handles: impl IntoIterator<Item = JoinHandle<T>>,
        mut outcome: impl FnMut(thread::Result<T>),
    ) {
        let finished: Vec<JoinHandle<T>> = {
            let mut kept = self.handles();
            kept.extend(handles);
            kept.extract_if(.., |handle| handle.is_finished()).collect()
        };
        let mut finished = finished.into_iter();
        let taken = Taken {
            list: self,
            handles: &mut finished,
        };
        for handle in taken.handles.by_ref() {
            outcome(handle.join());
        }
        // Every handle is joined, so the guard has nothing to put back and
        // a join that ends here runs none of its code.
        mem::forget(taken);
    }

    /// The number of kept handles whose threads have not finished.
    pub fn unfinished(&self) -> usize {
        let kept = self.handles();
        kept.iter().filter(|handle| !handle.is_finished()).count()
    }
}

/// The handles a join has taken out of `list` and not yet joined. Its drop
/// puts those that are left back into the list, and runs only when a panic
/// of the caller's `outcome` unwinds the join, which leaves each handle
/// behind the one it was joining. A join that ends normally forgets the
/// guard.
struct Taken<'a, T> {
    list: &'a Kept<T>,
    handles: &'a mut vec::IntoIter<JoinHandle<T>>,
}

impl<T> Drop for Taken<'_, T> {
    fn drop(&mut self) {
        self.list.handles().extend(self.handles.by_ref());
    }
}

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(any(test, feature = "test-support"))]
impl<T> Kept<T> {
    /// The number of handles the list holds.
    pub fn held(&self) -> usize {
        self.handles().len()
    }

    /// Holds the list's lock until the returned guard drops: a `keep` or a
    /// join on another thread waits at the list meanwhile.
    pub fn hold(&self) -> impl Sized + '_ {
        self.handles()
    }
}

#[cfg(all(not(all(test, loom)), any(test, feature = "test-support")))]
impl<T> Kept<T> {
    /// Whether the list holds the handle of `thread`. A join takes only
    /// finished threads, so the answer for a thread that still runs is the
    /// same under every interleaving of other joins.
    pub fn holds(&self, thread: thread::ThreadId) -> bool {
        let kept = self.handles();
        kept.iter().any(|handle| handle.thread().id() == thread)
    }

    /// Whether the list holds the handle of `thread` and that thread has
    /// not finished.
    pub fn holds_unfinished(&self, thread: thread::ThreadId) -> bool {
        let kept = self.handles();
        kept.iter()
            .any(|handle| handle.thread().id() == thread && !handle.is_finished())
    }

    /// The number of kept handles whose threads are named `name`.
    pub fn named(&self, name: &str) -> usize {
        let kept = self.handles();
        kept.iter()
            .filter(|handle| handle.thread().name() == Some(name))
            .count()
    }
}

/// Drops what a joined thread returned and forgets the payload of a panic
/// that ended it. A payload's destructor is the thread's own code: it
/// could block the joining thread, or panic and unwind through the code
/// that still holds other handles, which that unwind would drop.
pub fn forget_payload<T>(outcome: thread::Result<T>) {
    if let Err(payload) = outcome {
        mem::forget(payload);
    }
}

#[cfg(all(test, not(loom)))]
#[path = "kept_tests.rs"]
mod tests;
