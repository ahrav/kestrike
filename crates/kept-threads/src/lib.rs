//! Keeps the handles of threads that their owner cannot join where it
//! stands, and joins each once its thread has finished.
//!
//! No handle kept here drops unjoined. A dropped `JoinHandle` detaches its
//! thread through `pthread_detach`, and in glibc 2.34 to 2.42 that call
//! reads the thread's descriptor after it has marked the thread detached,
//! when a thread that exits in between has already freed the descriptor. A
//! joined thread has exited before its join returns, and a joined handle
//! makes no detach. A path that must not wait for a thread hands the
//! thread's handle to a [`Kept`] list, which a static holds for the life of
//! the process: a static has no destructor, so the handles still in a list
//! when the process exits are never dropped either.
//!
//! [`Workers`] is an owner's set of long-lived helper threads on top of
//! one such list: its drop joins the workers that are idle and leaves the
//! ones inside a job to the list.
//!
//! [`descriptor`] opens a process descriptor for a process and owns the
//! value `pidfd_open` returns only once `/proc` shows it as a process
//! descriptor of that process. The campaign supervisor, the binder's tool
//! runner and the shell of the owner's supervisor open their process
//! descriptors through [`descriptor`]; the tools crate keeps opens of its
//! own. The binder's covering rule reads the answer of its own `openat2`
//! through [`descriptor::adopted`], which owns a returned number only
//! where a descriptor stands at it.
//!
//! Two features give the tests of the crates that keep threads here what
//! they share. `child` runs one case alone in a child process under a
//! deadline and defines no symbol of the C library. `test-support` adds
//! the rest: `detaches` counts the threads a test executable detaches,
//! `starts` holds a thread start or makes one fail, and `wait` polls for a
//! state another thread reaches. `detaches` and `starts` define
//! `pthread_detach` and `pthread_create` for the executable that links
//! them, so a crate whose test targets run under Miri or a sanitizer takes
//! `child` alone.

#[cfg(all(
    target_os = "linux",
    not(all(test, loom)),
    any(test, feature = "child")
))]
pub mod child;
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
pub mod descriptor;
#[cfg(all(not(all(test, loom)), any(test, feature = "test-support")))]
pub mod detaches;
mod kept;
#[cfg(all(test, loom))]
mod modeled;
#[cfg(all(
    target_os = "linux",
    target_env = "gnu",
    target_pointer_width = "64",
    not(all(test, loom)),
    any(test, feature = "test-support")
))]
pub mod starts;
#[cfg(all(not(all(test, loom)), any(test, feature = "test-support")))]
pub mod wait;
mod workers;

pub use kept::{Kept, forget_payload};
pub use workers::{LIVE_ORPHANS, Workers};
