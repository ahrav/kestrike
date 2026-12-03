//! A traced process stops with SIGTRAP at its next `execve`, and its tracer reads that stop as a
//! report of `waitpid` or `waitid`. A blocked SIGTRAP stays pending instead, so [`try_trace_me`]
//! unblocks it in the calling thread, whose signal mask an `execve` keeps.

use std::io;

/// `try_trace_me` unblocks SIGTRAP in the calling thread and names this process's parent as the
/// tracer of that thread. Its calls into libc are `sigemptyset`, `sigaddset`, `pthread_sigmask`
/// and `ptrace`, each async-signal-safe, and it builds its errors from an error number, so a
/// child may call it between `fork` and `execve`.
///
/// # Errors
///
/// `try_trace_me` returns the error whose number `pthread_sigmask` returns, or the error of a
/// refused `PTRACE_TRACEME`.
pub(crate) fn try_trace_me() -> io::Result<()> {
    // SAFETY: `sigemptyset` initializes the set before `sigaddset` and `pthread_sigmask` read it,
    // and a null old set makes `pthread_sigmask` write nothing back.
    let unblocked = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, libc::SIGTRAP);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut())
    };
    if unblocked != 0 {
        return Err(io::Error::from_raw_os_error(unblocked));
    }
    let none = std::ptr::null_mut::<libc::c_void>();
    let own: libc::pid_t = 0;
    // SAFETY: the wrapper reads a process id and two pointers behind the request. The kernel uses
    // none of the three for `PTRACE_TRACEME`.
    if unsafe { libc::ptrace(libc::PTRACE_TRACEME, own, none, none) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// `trace_me` makes this process's parent the tracer of the calling thread through
/// [`try_trace_me`].
///
/// # Panics
///
/// `trace_me` panics if `pthread_sigmask` fails to unblock SIGTRAP or `ptrace` refuses
/// `PTRACE_TRACEME`.
pub(crate) fn trace_me() {
    if let Err(error) = try_trace_me() {
        panic!("SIGTRAP is unblocked and the parent traces this thread: {error}");
    }
}
