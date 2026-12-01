//! Joins the scoped threads a call started before the call's scope ends.
//!
//! A scoped thread's handle that drops unjoined detaches the thread. The C
//! library's detach reads the thread's descriptor after it has published
//! the detached state, and a thread that is exiting may free that
//! descriptor by then. A joined thread has exited before its join returns,
//! and a joined handle makes no detach. [`joined`] therefore lets no handle
//! go before its thread has exited, whether the calling thread's own share
//! of the work returns or panics.

use std::panic::{self, AssertUnwindSafe};
use std::thread::ScopedJoinHandle;

/// Runs `own` on the calling thread beside the scoped threads `started`,
/// joins every one of them and returns what `own` returned.
///
/// # Panics
///
/// With the first panic among them, `own`'s ahead of a thread's, once every
/// thread of `started` has exited. A panic of `own` is caught only to be
/// resumed behind the joins, so nothing reads the state `own` left.
pub(super) fn joined<T>(started: Vec<ScopedJoinHandle<'_, ()>>, own: impl FnOnce() -> T) -> T {
    let own = panic::catch_unwind(AssertUnwindSafe(own));
    let ended: Vec<_> = started.into_iter().map(ScopedJoinHandle::join).collect();
    let own = own.unwrap_or_else(|panic| panic::resume_unwind(panic));
    if let Some(panic) = ended.into_iter().find_map(Result::err) {
        panic::resume_unwind(panic);
    }
    own
}
