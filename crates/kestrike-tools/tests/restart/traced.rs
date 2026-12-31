//! A traced process stops with SIGTRAP at its next `execve`, and its tracer reads that stop as a
//! report of `waitpid` or `waitid`. A blocked SIGTRAP stays pending instead, so [`try_trace_me`]
//! unblocks it in the calling thread, whose signal mask an `execve` keeps. A host can refuse the
//! request, which [`untraceable`] reads ahead of a case that needs a traced process.

use std::io;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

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

/// `untraceable` starts a child whose hook between `fork` and `execve` asks to be traced by this
/// process. If the request succeeds, the hook returns `ECANCELED` before `execve`. `untraceable`
/// returns the error of a request the kernel refused with `EPERM`, `EACCES` or `ENOSYS`, as under a
/// tracer of this process's children, the Yama scope 3, a security module's policy or a system call
/// filter, and `None` where the request passed. The probe uses anonymous pipes for all three
/// standard streams.
///
/// # Panics
///
/// The child's start fails with another error.
pub(crate) fn untraceable() -> Option<io::Error> {
    let mut probe = Command::new("/bin/sh");
    probe
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: between fork and exec the child calls `try_trace_me` alone, whose calls are
    // async-signal-safe, and builds its error from an error number.
    unsafe {
        probe.pre_exec(|| {
            try_trace_me()?;
            Err(io::Error::from_raw_os_error(libc::ECANCELED))
        });
    }
    let error = refused_start(probe);
    match error.raw_os_error() {
        Some(libc::ECANCELED) => None,
        Some(libc::EPERM | libc::EACCES | libc::ENOSYS) => Some(error),
        _ => panic!("the probe of the trace request: {error}"),
    }
}

/// `not_run` says in one line that the host cannot run a case's body, for the reason `why`. The case then
/// returns and libtest counts it as passed.
///
/// # Panics
///
/// `not_run` panics where `KESTRIKE_REQUIRE_BODY` is set: a run that asks for the body takes no pass from
/// a host that did not run it.
pub(crate) fn not_run(why: &str) {
    assert!(
        std::env::var_os("KESTRIKE_REQUIRE_BODY").is_none(),
        "not run where KESTRIKE_REQUIRE_BODY requires the case's body: {why}"
    );
    println!("not run: {why}");
}

/// `refused_start` returns the error with which the start of `probe`, whose hook between `fork` and
/// `execve` always fails, ends.
///
/// # Panics
///
/// `refused_start` panics where the start returns a child, which it ends and waits for first.
pub(crate) fn refused_start(mut probe: Command) -> io::Error {
    match probe.spawn() {
        Err(error) => error,
        Ok(mut child) => {
            let _ = child.kill();
            let ended = child.wait();
            panic!("the probe's hook fails its start, and a child ended: {ended:?}");
        }
    }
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
