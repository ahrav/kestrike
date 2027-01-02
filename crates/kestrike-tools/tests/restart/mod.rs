//! A restarted test executable claims a token to identify itself as the child.
//!
//! A parent case creates a token file that holds its process id, in a directory of its own, and
//! names the directory in an environment variable of the process it starts. A started process
//! whose parent has that id removes the token, and that removal makes it the child. A process
//! whose variable names a directory without such a token runs the case's own rows.
//!
//! Test cases use [`executable`] to write executable stand-ins.

#[cfg(target_os = "linux")]
mod beside;
#[cfg(target_os = "linux")]
mod bounded;
#[cfg(target_os = "linux")]
mod holder;
#[cfg(target_os = "linux")]
mod limits;
mod operands;
#[cfg(target_os = "linux")]
#[path = "../../../kestrike/src/restart/own.rs"]
mod own;
#[cfg(target_os = "linux")]
mod ran;
#[cfg(target_os = "linux")]
mod run;
#[path = "../../../kestrike/src/restart/token.rs"]
mod token;
#[cfg(target_os = "linux")]
mod traced;
#[cfg(target_os = "linux")]
#[path = "../../src/restart/watched.rs"]
mod watched;
#[cfg(target_os = "linux")]
mod work;
#[cfg(target_os = "linux")]
mod writer;

use std::fs;
use std::path::Path;

pub use crate::stand_in::executable;
#[cfg(target_os = "linux")]
pub(crate) use crate::stand_in::waitable;
#[cfg(target_os = "linux")]
pub(crate) use beside::install_beside;
#[cfg(target_os = "linux")]
pub(crate) use bounded::{bounded, bounded_started, nonblocking, read_once};
#[cfg(target_os = "linux")]
pub(crate) use holder::Holder;
#[cfg(target_os = "linux")]
pub(crate) use run::{
    Start, own_proc, role_needs_its_token, shell_token, shell_word, started_by_shell,
    without_token, without_token_under, without_token_with, wrapper_starts_its_role,
};
#[cfg(target_os = "linux")]
pub(crate) use token::{TOKEN, claimed, claimed_by};
pub(crate) use token::{expect_child, started_again, unclaimed};
#[cfg(target_os = "linux")]
pub(crate) use traced::try_trace_me;
#[cfg(target_os = "linux")]
use watched::passed;
#[cfg(target_os = "linux")]
pub(crate) use work::bounded_by_work;

/// `watch` starts the watcher of this process and keeps the owner's end of its record socket,
/// through which [`bounded`] hands over each child it starts. Its caller is the function of
/// `.init_array` in `tools.rs`, which runs before `main` on the process's one thread. Where no
/// watcher answers, the socket stays unset and [`bounded`] refuses each start.
#[cfg(target_os = "linux")]
pub(crate) fn watch() {
    // SAFETY: `getpid` takes no operand and reads no memory of the caller.
    let own = unsafe { libc::getpid() };
    if let Some(([report, spare], _answer)) = watched::watched(own) {
        watched::REPORT.store(report, std::sync::atomic::Ordering::SeqCst);
        // SAFETY: `watched` gave this caller the descriptor `spare`, a second copy of the
        // socket's end that no fork handler of this executable takes, and nothing else holds
        // its number.
        unsafe { libc::close(spare) };
    }
}

#[test]
fn a_relative_directory_takes_no_token() {
    let payload =
        std::panic::catch_unwind(|| expect_child(Path::new("kestrike-tools-relative-start")))
            .expect_err("a relative directory is refused");
    let message = payload
        .downcast_ref::<String>()
        .expect("the panic carries a formatted message");
    assert_eq!(
        message,
        "kestrike-tools-relative-start names a directory from the working directory"
    );
    assert!(fs::symlink_metadata("kestrike-tools-relative-start").is_err());
}
