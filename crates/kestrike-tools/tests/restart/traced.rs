//! A traced process stops with SIGTRAP at its next `execve`, and its tracer reads that stop as a
//! report of `waitpid` or `waitid`. A blocked SIGTRAP stays pending instead, so [`trace_me`]
//! unblocks it in the calling thread, whose signal mask an `execve` keeps.

use std::io;

/// `trace_me` unblocks SIGTRAP in the calling thread and names this process's parent as the
/// tracer of that thread.
///
/// # Panics
///
/// `trace_me` panics if `pthread_sigmask` returns a nonzero status or the kernel refuses
/// `PTRACE_TRACEME`.
pub(crate) fn trace_me() {
    // SAFETY: `sigemptyset` initializes the set before `sigaddset` and `pthread_sigmask` read it,
    // and a null old set makes `pthread_sigmask` write nothing back.
    let unblocked = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, libc::SIGTRAP);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut())
    };
    assert_eq!(unblocked, 0, "SIGTRAP is unblocked");
    let none = std::ptr::null_mut::<libc::c_void>();
    let own: libc::pid_t = 0;
    // SAFETY: the wrapper reads a process id and two pointers behind the request. The kernel uses
    // none of the three for `PTRACE_TRACEME`.
    let traced = unsafe { libc::ptrace(libc::PTRACE_TRACEME, own, none, none) };
    assert_eq!(traced, 0, "ptrace: {}", io::Error::last_os_error());
}
