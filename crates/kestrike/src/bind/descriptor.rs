//! The three calls a holder of a process descriptor makes through it: a signal, a wait and a poll. The binder's
//! tool runner (`tool`) and the supervisor's shell (`supervise`) are the holders of a child: each polls, waits
//! for and signals its child through these functions, and the runner's signal by process ID stays its own. The
//! kill of the lab exercise (`supervise::exercise`) holds a process that is no child of its caller: it polls
//! and signals through these functions and waits for nothing.
//!
//! Each call reads its result through `kept_threads::descriptor::wrapped`: a result that is neither the
//! call's success nor -1 beside an error number of the kernel's is refused as `InvalidData` with no OS code.
//! The poll reads it through `kept_threads::descriptor::answered`, the same reading with the failure as a
//! value ([`Unpolled`]): [`readiness`] returns that value and builds no text, and [`poll`] tells it as the
//! error.
//!
//! Invariants owned by this module:
//!
//! - DESCRIPTOR-NAMES-THE-PROCESS: [`signal`] and [`wait`] take the process as a descriptor their caller holds
//!   open across the call, so each reaches the process the descriptor was opened for, whatever a process ID
//!   names by then. The kernel resolves a descriptor's number in the descriptor table of the calling thread.
//!   The caller makes each call of this module, [`poll`] among them, and closes the descriptor on a thread
//!   that uses the table the descriptor was opened in; threads that share that table may share the handle. A
//!   thread with a table of its own, as after `unshare(CLONE_FILES)`, can hold another open file at the
//!   number: where that file is a process descriptor, a signal or a wait goes to its process, and a poll
//!   reads that file. A borrow keeps the owner alive and enforces none of this. [`wait`] and [`wait_by_pid`]
//!   are the two callers of the one `waitid` loop, [`waited`], which no other module reaches, so each wait
//!   names one process: by its descriptor, or by the process ID of a `Child` its caller holds, which names
//!   that child until a wait reaps it. The wait by process ID is the tool runner's alone, and this module
//!   sends no signal by process ID.
//! - THE-CALLER-NAMES-THE-SIGNAL: [`signal`] sends the signal it is given and chooses none.

use std::io;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::process::{Child, ExitStatus};
use std::time::Duration;

use super::tool::{Word, raw};

/// Sends `signal` to the process that `descriptor` names in the calling thread's descriptor table
/// (DESCRIPTOR-NAMES-THE-PROCESS). Success means the kernel accepted the signal;
/// [`wait`] observes the process's exit and reaps it. `pidfd_send_signal` needs Linux 5.1 or later.
///
/// # Errors
///
/// The error `pidfd_send_signal` reports, `ESRCH` among them once the kernel has released the process: a
/// wait reaped it, or it ended while its parent ignored `SIGCHLD` or set `SA_NOCLDWAIT`. A process that has
/// ended and awaits its reap takes the signal with success. A malformed result is refused as the module
/// text states.
pub(super) fn signal(descriptor: &OwnedFd, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `pidfd_send_signal` takes each argument by value: the
    // descriptor, the signal, a null `info` pointer, which it reads as
    // absent, and zero flags. The borrow keeps `descriptor` open across the
    // call, and the signal goes to the process `descriptor` names.
    // The kernel reads the number in the calling thread's descriptor table,
    // which the caller holds to be the table `descriptor` was opened in.
    kept_threads::descriptor::wrapped("pidfd_send_signal", || unsafe {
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
    })
}

/// One wait, through `descriptor`, for the exit of the process it names in the calling thread's descriptor
/// table (DESCRIPTOR-NAMES-THE-PROCESS): the exit status once the kernel gives it to this caller, which
/// reaps the process, and `None` while no status is there. `None` does not show that the process runs: a
/// traced child's descriptor reads ready while its tracer holds the status. With `block` the call returns
/// only with a status or an error. A wait through a process descriptor needs Linux 5.4 or later.
///
/// # Errors
///
/// The `waitid` error, `ECHILD` for a process the caller may not wait on or that the kernel has released
/// among them, and `EINTR` for a wait that does not block; and each refusal of [`waited`].
pub(super) fn wait(descriptor: &OwnedFd, block: bool) -> io::Result<Option<ExitStatus>> {
    let id = libc::id_t::try_from(descriptor.as_raw_fd()).map_err(io::Error::other)?;
    waited(libc::P_PIDFD, id, block)
}

/// One wait, by process ID, for the exit of `child`: the tool runner's wait where it passes no descriptor.
/// The ID names `child` while the kernel keeps it for its parent's wait, which is the runner's to hold. The
/// status and `block` are those of [`wait`].
///
/// # Errors
///
/// The `waitid` error, `ECHILD` among them for a child that another wait reaped or that the kernel has
/// released, and `EINTR` for a wait that does not block; and each refusal of [`waited`].
pub(super) fn wait_by_pid(child: &Child, block: bool) -> io::Result<Option<ExitStatus>> {
    waited(libc::P_PID, child.id(), block)
}

/// One `waitid` for the exit of the process that `kind` and `id` name, for [`wait`] and [`wait_by_pid`]
/// alone: a process descriptor the caller holds open across the call, in the descriptor table the calling
/// thread uses, or a process ID. A stop, trace or continue report is no exit: a wait that blocks waits on
/// behind one, and a wait that does not returns `None`.
///
/// # Errors
///
/// The `waitid` error; a wait that blocks retries `EINTR`. A `waitid` that returns 0 and leaves the
/// record's signal number unwritten, and a blocking `waitid` that returns 0 and reports no child, are each
/// refused with an error that carries no OS code, and so is a malformed result, as the module text states.
fn waited(kind: libc::idtype_t, id: libc::id_t, block: bool) -> io::Result<Option<ExitStatus>> {
    let options = if block {
        libc::WEXITED
    } else {
        libc::WEXITED | libc::WNOHANG
    };
    loop {
        // SAFETY: `siginfo_t` holds integers and pointers alone, so all-zero
        // bytes are a value of it.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        info.si_signo = kept_threads::descriptor::UNWRITTEN;
        // SAFETY: `info` is a `siginfo_t` that outlives the call, and
        // `waitid` writes only to it. A descriptor in `id` is one the caller
        // owns across the call. The fifth word is a null usage record, which
        // `waitid` reads as absent.
        // The kernel reads a descriptor's number in the calling thread's
        // descriptor table, which the caller holds to be the table the
        // descriptor was opened in. `wait` and `wait_by_pid` are the callers:
        // `wait` passes `P_PIDFD` with a descriptor it borrows across the
        // call, and `wait_by_pid` passes `P_PID` with a `Child`'s process ID.
        let waited = kept_threads::descriptor::wrapped("waitid", || unsafe {
            raw(
                libc::SYS_waitid,
                [
                    Word::from(kind),
                    Word::from(id),
                    (&raw mut info).expose_provenance() as Word,
                    Word::from(options),
                    0,
                    0,
                ],
            )
        });
        if let Err(error) = waited {
            if block && error.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(error);
        }
        if info.si_signo != 0 && info.si_signo != libc::SIGCHLD {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "`waitid` returned 0 and wrote no record",
            ));
        }
        // SAFETY: a `waitid` for `WEXITED` writes the child fields of the
        // record, and a zero `si_pid` shows that no child had a report.
        let (pid, status) = unsafe { (info.si_pid(), info.si_status()) };
        if pid == 0 && block {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a blocking `waitid` returned 0 and reported no child",
            ));
        }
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

/// `exit_status` converts `waitid` child status fields to the Unix wait
/// status encoding; `None` for a stop, trace or continue report.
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

/// `SLICE` is the longest `ppoll` timeout of [`readiness`], in milliseconds.
/// A `ppoll` that a stop of the process interrupts resumes with the
/// timeout it had left at the stop, at most `SLICE`.
const SLICE: libc::c_int = 1000;

/// Why a [`readiness`] gave no reading: a value and no text, so a caller that must ask the allocator for nothing
/// reads the failure whole. [`Unpolled::told`] is the error [`poll`] returns for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unpolled {
    /// The number of descriptors is above what one word of the call holds.
    Width(std::num::TryFromIntError),
    /// The `ppoll` failed so, with any error number but `EINTR` or with a malformed result.
    Failed(kept_threads::descriptor::Failed),
    /// The `ppoll` returned this count of ready entries, above the number of descriptors.
    Count(Word),
}

impl Unpolled {
    /// The error of a `ppoll` over `descriptors` entries that gave no reading so: the `ppoll` error, and for a
    /// count above the descriptors and a malformed result `InvalidData` with its text and no OS code. Each
    /// text asks the allocator for memory, and an error number asks for none.
    pub(super) fn told(self, descriptors: usize) -> io::Error {
        match self {
            Self::Width(error) => io::Error::other(error),
            Self::Failed(failed) => failed.told("ppoll"),
            Self::Count(count) => io::Error::new(
                io::ErrorKind::InvalidData,
                format!("`ppoll` returned {count} for {descriptors} descriptors"),
            ),
        }
    }
}

/// [`readiness`] with its failure told as an error ([`Unpolled::told`]).
///
/// # Errors
///
/// The `ppoll` error other than `EINTR`, which returns no descriptor ready; a count above the number of
/// descriptors, which is refused with an error that carries no OS code; and a malformed result, as the
/// module text states.
pub(super) fn poll<const N: usize>(
    fds: [(Option<RawFd>, libc::c_short); N],
    left: Duration,
) -> io::Result<[bool; N]> {
    readiness(fds, left).map_err(|unpolled| unpolled.told(N))
}

/// Waits for any of `fds` to be ready for its event, and returns which are ready. The timeout asked of
/// `ppoll` is `left` in whole milliseconds, at least one and at most [`SLICE`]: a `left` below a
/// millisecond, zero among them, asks for one millisecond. A closed or failed descriptor counts as ready, so
/// its next read or write does not wait, and a reader may take buffered bytes ahead of the end; an absent
/// descriptor never is ready. A process descriptor reads ready for `POLLIN` once its process has ended. The
/// caller holds each descriptor open across the call, and the kernel reads each number in the calling
/// thread's descriptor table (DESCRIPTOR-NAMES-THE-PROCESS). The call and the reading of its result ask the
/// allocator for nothing, on a failure as on a success.
///
/// # Errors
///
/// How the `ppoll` gave no reading, as [`Unpolled`] states, with no text built: `EINTR` is no error and
/// returns no descriptor ready.
pub(super) fn readiness<const N: usize>(
    fds: [(Option<RawFd>, libc::c_short); N],
    left: Duration,
) -> Result<[bool; N], Unpolled> {
    let mut polled = fds.map(|(fd, events)| libc::pollfd {
        fd: fd.unwrap_or(-1),
        events,
        revents: 0,
    });
    let millis =
        libc::c_int::try_from(left.as_millis().max(1)).map_or(SLICE, |millis| millis.min(SLICE));
    let mut timeout = libc::timespec {
        tv_sec: libc::time_t::from(millis / 1000),
        tv_nsec: libc::c_long::from(millis % 1000) * 1_000_000,
    };
    let descriptors = Word::try_from(N).map_err(Unpolled::Width)?;
    let mut count = 0;
    // SAFETY: `polled` is an initialized array of `N` `pollfd` records that
    // outlives the call, and `ppoll` writes only their `revents`. Each
    // nonnegative descriptor is one that the caller of this function
    // holds open across the call; `ppoll` skips a negative
    // one. `timeout` is a `timespec` that outlives the call, which reads it
    // and writes the time left to it. The fourth word is a null signal
    // mask, which `ppoll` reads as absent.
    // The kernel reads each number in the calling thread's descriptor table,
    // which the caller holds to be the table the descriptors were opened in.
    // `ppoll` returns a count of ready entries, and `answered` takes 0 as
    // success: `min(0)` maps each count to 0 and keeps a negative result.
    let decoded = kept_threads::descriptor::answered(|| unsafe {
        count = raw(
            libc::SYS_ppoll,
            [
                polled.as_mut_ptr().expose_provenance() as Word,
                descriptors,
                (&raw mut timeout).expose_provenance() as Word,
                0,
                0,
                0,
            ],
        );
        count.min(0)
    });
    match decoded {
        Ok(()) if count > descriptors => Err(Unpolled::Count(count)),
        Ok(()) => Ok(polled.map(|fd| fd.fd >= 0 && fd.revents != 0)),
        Err(kept_threads::descriptor::Failed::Errno(libc::EINTR)) => Ok([false; N]),
        Err(failed) => Err(Unpolled::Failed(failed)),
    }
}
