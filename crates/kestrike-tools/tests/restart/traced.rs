//! A traced process stops with SIGTRAP at its next `execve`, and its tracer reads that stop as a
//! report of `waitpid` or `waitid`. A blocked SIGTRAP stays pending instead, so [`try_trace_me`]
//! unblocks it in the calling thread, whose signal mask an `execve` keeps. A host can refuse the
//! request, which [`untraceable`] reads ahead of a case that needs a traced process.

use std::io::{self, Read, Write};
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
    traced_by_parent()
}

/// Asks that this process's parent trace the calling thread, by `ptrace` alone.
///
/// # Errors
///
/// The kernel refuses the request.
fn traced_by_parent() -> io::Result<()> {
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
/// process, and for nothing else. It returns the error of a request the kernel refused, as under a
/// tracer of this process's children, the Yama scope 3, a security module's policy or a system call
/// filter, and `None` where the request passed. The hook writes the number of a refusal to a pipe and fails
/// the start with `ECANCELED` either way, so an error of the start's other steps is told from the request's. The
/// probe uses anonymous pipes for all three standard streams.
///
/// # Panics
///
/// The child's start fails ahead of the hook's end.
pub(crate) fn untraceable() -> Option<io::Error> {
    let (mut told, tell) = io::pipe().expect("the pipe of the probe's answer is made");
    let mut probe = Command::new("/bin/sh");
    probe
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: between fork and exec the child calls `ptrace` and `write` alone, which are
    // async-signal-safe, and builds its error from an error number.
    unsafe {
        probe.pre_exec(move || {
            if let Err(refusal) = traced_by_parent() {
                let number = refusal.raw_os_error().unwrap_or_default().to_ne_bytes();
                (&tell).write_all(&number)?;
            }
            Err(io::Error::from_raw_os_error(libc::ECANCELED))
        });
    }
    let error = refused_start(probe);
    assert_eq!(
        error.raw_os_error(),
        Some(libc::ECANCELED),
        "the probe of the trace request: {error}"
    );
    // The probe held the pipe's one write end, so the read ends with the number or with nothing.
    let mut number = Vec::new();
    told.read_to_end(&mut number)
        .expect("the probe's answer is read");
    let number = <[u8; size_of::<i32>()]>::try_from(number).ok()?;
    Some(io::Error::from_raw_os_error(i32::from_ne_bytes(number)))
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
