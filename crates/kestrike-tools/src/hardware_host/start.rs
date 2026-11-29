//! Before a spawn, [`admitted`] checks that descriptors 0, 1 and 2 are open and that the SIGCHLD
//! action permits a wait for the child.

use std::io;
use std::os::fd::AsFd;

use crate::process::refuse_ignored_sigchld;

/// `admitted` returns `Ok(())` when all three duplications succeed and [`refuse_ignored_sigchld`]
/// succeeds. It duplicates each of descriptors 0, 1 and 2 once at 3 or above, close-on-exec, and
/// closes each duplicate after all three duplication attempts; `EBADF` marks the source descriptor
/// vacant. The caller must keep descriptors 0, 1 and 2 open from the check through the spawn.
///
/// # Errors
///
/// If every duplication failure is `EBADF`, `admitted` reports all vacant standard descriptors
/// together. Any other duplication error takes precedence. After all three duplications succeed,
/// `admitted` maps any error from [`refuse_ignored_sigchld`] to `io::ErrorKind::Other`.
pub(super) fn admitted() -> io::Result<()> {
    let streams = [
        io::stdin().as_fd().try_clone_to_owned(),
        io::stdout().as_fd().try_clone_to_owned(),
        io::stderr().as_fd().try_clone_to_owned(),
    ];
    let mut vacant = Vec::new();
    for (number, duplicate) in streams.into_iter().enumerate() {
        match duplicate {
            Ok(_) => {}
            Err(error) if error.raw_os_error() == Some(libc::EBADF) => {
                vacant.push(number.to_string());
            }
            Err(error) => return Err(error),
        }
    }
    if !vacant.is_empty() {
        return Err(io::Error::other(format!(
            "the standard descriptors are not all open (closed: {}), so a child's pipes would take a \
             standard stream's number",
            vacant.join(", ")
        )));
    }
    refuse_ignored_sigchld().map_err(io::Error::other)
}
