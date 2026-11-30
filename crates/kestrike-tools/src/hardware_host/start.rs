//! Before a spawn, [`admitted`] checks that descriptors 0, 1 and 2 are open and inheritable and that
//! the SIGCHLD action permits a wait for the child.

use std::io;

use crate::process::refuse_ignored_sigchld;

/// `admitted` returns `Ok(())` when each of descriptors 0, 1 and 2 is open without `FD_CLOEXEC` and
/// [`refuse_ignored_sigchld`] succeeds. `F_GETFD` preserves the descriptor table. The caller must
/// keep descriptors 0, 1 and 2 open and inheritable from the check through the spawn.
///
/// # Errors
///
/// `admitted` reports every descriptor that `F_GETFD` finds closed (`EBADF`) or close-on-exec in one
/// refusal. Any other `F_GETFD` error takes precedence. After all three descriptors pass, `admitted`
/// maps any error from [`refuse_ignored_sigchld`] to `io::ErrorKind::Other`.
pub(super) fn admitted() -> io::Result<()> {
    let mut closed = Vec::new();
    let mut close_on_exec = Vec::new();
    for number in [libc::STDIN_FILENO, libc::STDOUT_FILENO, libc::STDERR_FILENO] {
        match descriptor_flags(number) {
            Ok(flags) if flags & libc::FD_CLOEXEC != 0 => close_on_exec.push(number.to_string()),
            Ok(_) => {}
            Err(error) if error.raw_os_error() == Some(libc::EBADF) => {
                closed.push(number.to_string());
            }
            Err(error) => return Err(error),
        }
    }
    let found: Vec<String> = [("closed", closed), ("close-on-exec", close_on_exec)]
        .into_iter()
        .filter(|(_, numbers)| !numbers.is_empty())
        .map(|(state, numbers)| format!("{state}: {}", numbers.join(", ")))
        .collect();
    if !found.is_empty() {
        return Err(io::Error::other(format!(
            "the standard descriptors are not all open and inheritable ({}), so no child is started",
            found.join("; ")
        )));
    }
    refuse_ignored_sigchld().map_err(io::Error::other)
}

fn descriptor_flags(number: i32) -> io::Result<i32> {
    // SAFETY: `fcntl` with `F_GETFD` takes a descriptor number by value and reads or writes no
    // memory of the caller. For a number with no open descriptor it returns -1 with `EBADF`.
    let flags = unsafe { libc::fcntl(number, libc::F_GETFD) };
    if flags < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(flags)
    }
}
