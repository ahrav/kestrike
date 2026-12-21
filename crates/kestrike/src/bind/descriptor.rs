//! The three calls a holder of a process descriptor makes through it: a signal, a wait and a poll. The binder's
//! tool runner (`tool`) and the supervisor's shell (`supervise`) are the two holders, and each reads its
//! child's exit and signals it through these functions.
//!
//! Invariants owned by this module:
//!
//! - DESCRIPTOR-NAMES-THE-PROCESS: [`signal`] and [`wait`] take the process as a descriptor their caller holds
//!   open across the call, so each reaches the process the descriptor was opened for, whatever a process ID
//!   names by then. [`waited`] is the one wait both forms share; the wait by process ID is the tool runner's
//!   alone, and this module sends no signal by process ID.
//! - THE-CALLER-NAMES-THE-SIGNAL: [`signal`] sends the signal it is given and chooses none.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::ExitStatus;
use std::time::Duration;

use super::tool::{Word, raw};

/// Sends `signal` to the process that `descriptor` names. Success means the kernel accepted the signal;
/// [`wait`] observes the process's exit and reaps it. `pidfd_send_signal` needs Linux 5.1 or later.
///
/// # Errors
///
/// The error `pidfd_send_signal` reports, `ESRCH` for a process that has already ended among them.
pub(super) fn signal(descriptor: &OwnedFd, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `pidfd_send_signal` takes each argument by value: the descriptor, the signal, a null `info`
    // pointer, which it reads as absent, and zero flags. The borrow keeps `descriptor` open across the call,
    // and the signal goes to the process `descriptor` names.
    let sent = unsafe {
        raw(
            libc::SYS_pidfd_send_signal,
            [
                Word::from(descriptor.as_raw_fd()),
                Word::from(signal),
                0,
                0,
                0,
                0,
            ],
        )
    };
    if sent < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// One wait, through `descriptor`, for the exit of the process it names: the exit status once the process
/// has ended, which reaps it, and `None` while it runs. With `block` the call returns only with a status or
/// an error. A wait through a process descriptor needs Linux 5.4 or later.
///
/// # Errors
///
/// The `waitid` error, `ECHILD` for a process the caller may not wait on or that the kernel has released
/// among them, and `EINTR` for a wait that does not block.
pub(super) fn wait(descriptor: &OwnedFd, block: bool) -> io::Result<Option<ExitStatus>> {
    let id = libc::id_t::try_from(descriptor.as_raw_fd()).map_err(io::Error::other)?;
    waited(libc::P_PIDFD, id, block)
}

/// One `waitid` for the exit of the process that `kind` and `id` name: a process descriptor the caller
/// holds open across the call, or a process ID. A stop, trace or continue report is no exit: a wait that
/// blocks waits on behind one, and a wait that does not returns `None`.
///
/// # Errors
///
/// The `waitid` error; a wait that blocks retries `EINTR`.
pub(super) fn waited(
    kind: libc::idtype_t,
    id: libc::id_t,
    block: bool,
) -> io::Result<Option<ExitStatus>> {
    let options = if block {
        libc::WEXITED
    } else {
        libc::WEXITED | libc::WNOHANG
    };
    loop {
        let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
        // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call, and `waitid` writes only to it. A
        // descriptor in `id` is one the caller owns across the call.
        let waited = unsafe { libc::waitid(kind, id, info.as_mut_ptr(), options) };
        if waited < 0 {
            let error = io::Error::last_os_error();
            if block && error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(error);
        }
        // SAFETY: `info` was zeroed, and `waitid` filled it or left it so.
        let info = unsafe { info.assume_init() };
        // SAFETY: a `waitid` for `WEXITED` writes the child fields of the record, and a zero `si_pid` shows
        // that no child had a report.
        let (pid, status) = unsafe { (info.si_pid(), info.si_status()) };
        if pid == 0 {
            return Ok(None);
        }
        match exit_status(info.si_code, status) {
            Some(status) => return Ok(Some(status)),
            None if block => {}
            None => return Ok(None),
        }
    }
}

/// Converts `waitid` child status fields to the Unix wait status encoding; `None` for a stop, trace or
/// continue report.
fn exit_status(code: libc::c_int, status: libc::c_int) -> Option<ExitStatus> {
    use std::os::unix::process::ExitStatusExt;
    let raw = match code {
        libc::CLD_EXITED => status << 8,
        libc::CLD_KILLED => status,
        libc::CLD_DUMPED => status | 0x80,
        _ => return None,
    };
    Some(ExitStatus::from_raw(raw))
}

/// Waits up to `left` for any of `fds` to be ready for its event, and returns which are ready; a closed or
/// failed descriptor counts as ready, so its next read or write reports it, and an absent one never is. A
/// process descriptor reads ready for `POLLIN` once its process has ended.
///
/// # Errors
///
/// The `poll` error other than `EINTR`, which returns no descriptor ready.
pub(super) fn poll<const N: usize>(
    fds: [(Option<RawFd>, libc::c_short); N],
    left: Duration,
) -> io::Result<[bool; N]> {
    let mut polled = fds.map(|(fd, events)| libc::pollfd {
        fd: fd.unwrap_or(-1),
        events,
        revents: 0,
    });
    let millis = libc::c_int::try_from(left.as_millis().max(1)).unwrap_or(libc::c_int::MAX);
    // SAFETY: `polled` is an initialized array of `N` `pollfd` records that outlives the call, and `poll`
    // writes only their `revents`. Each nonnegative descriptor is one the caller holds open across the call;
    // `poll` skips a negative one.
    let count = unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, millis) };
    if count < 0 {
        let error = io::Error::last_os_error();
        return match error.kind() {
            io::ErrorKind::Interrupted => Ok([false; N]),
            _ => Err(error),
        };
    }
    Ok(polled.map(|fd| fd.fd >= 0 && fd.revents != 0))
}
