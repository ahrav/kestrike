//! Joins the scoped threads a call started before the call's scope ends.
//!
//! A scoped thread's handle that drops unjoined detaches the thread. The C
//! library's detach reads the thread's descriptor after it has published
//! the detached state, and a thread that is exiting may free that
//! descriptor by then. A joined thread has exited before its join returns,
//! and a joined handle makes no detach. [`joined`] therefore lets no handle
//! go before its thread has exited, whether the calling thread's own share
//! of the work returns or panics.
//!
//! A call keeps its handles in an array of its own frame and lends
//! [`joined`] the slots it filled, so keeping and joining its threads asks
//! the allocator for nothing.

use std::mem;
use std::panic;
use std::thread::{self, ScopedJoinHandle};

/// A scoped thread a call started: `None` where none started, and once the
/// thread is joined.
pub(super) type Started<'scope> = Option<ScopedJoinHandle<'scope, ()>>;

/// Runs `own` on the calling thread beside the scoped threads `started`,
/// joins every one of them, leaving each slot `None`, and returns what
/// `own` returned.
///
/// # Panics
///
/// With the first panic among them, `own`'s ahead of a thread's, once every
/// thread of `started` has exited. A panic of `own` unwinds past the joins,
/// so nothing reads the state `own` left.
pub(super) fn joined<T>(started: &mut [Started<'_>], own: impl FnOnce() -> T) -> T {
    let mut unjoined = Unjoined(started);
    let own = own();
    let ended = unjoined.join();
    // Every thread is joined, so the guard has no join left to make.
    mem::forget(unjoined);
    if let Err(panic) = ended {
        panic::resume_unwind(panic);
    }
    own
}

/// Threads that are joined before this value goes, so a panic that unwinds
/// past it leaves once each of them has exited. The unwinding panic stays
/// the one that leaves: a panic of a thread joined on the way is dropped.
struct Unjoined<'started, 'scope>(&'started mut [Started<'scope>]);

impl Unjoined<'_, '_> {
    /// Joins every thread still held and returns the first panic among them.
    fn join(&mut self) -> thread::Result<()> {
        let mut ended = Ok(());
        for thread in self.0.iter_mut().filter_map(Option::take) {
            let thread = thread.join();
            if ended.is_ok() {
                ended = thread;
            }
        }
        ended
    }
}

impl Drop for Unjoined<'_, '_> {
    fn drop(&mut self) {
        drop(self.join());
    }
}
