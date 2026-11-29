//! The handlers record the first signal from [`SIGNALS`] in [`RECORD`]. If the check leader is still
//! unreaped when the tool observes the record, the tool sends SIGKILL to the process group and its leader
//! before reaping the leader.
//!
//! Each of the four signals records into [`RECORD`], whatever disposition the tool inherited, and a later
//! signal changes nothing. A check leads a process group of its own, so the terminal's signals to the
//! foreground group reach the tool and not the check: while the check's leader is the tool's child and not
//! yet reaped, its process id cannot name another process, and on a record the group and the leader get
//! SIGKILL, and the reap comes last. Off Linux a process that a member forks while the group's SIGKILL is
//! delivered can run on. A
//! leader already reaped gets no signal. [`install`] sets SIGCHLD to its default disposition
//! before the tool starts any child, so the kernel keeps each ended child until the tool reaps it.
//!
//! [`install`] blocks [`SIGNALS`] while it registers their handlers. Unblocking [`SIGNALS`] permits
//! delivery of pending signals. [`RECORD`] retains the first signal a handler records.
//!
//! A check starts with [`SIGNALS`] at their default dispositions, since `execve` resets each caught signal
//! to its default, and with SIGCHLD at its default, which [`install`] set and `execve` keeps. It starts
//! with the signal mask of the thread that starts it, since `Command` passes that mask on: [`install`]
//! unblocked [`SIGNALS`] there, and any other signal the tool's starter blocked stays blocked in the check.

use std::io;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "cancel_tests.rs"]
mod tests;

const SIGNALS: [i32; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

const GROUP_WAIT: Duration = Duration::from_secs(1);

/// The first pause of the wait on a check; each later pause doubles, up to [`LONGEST_PAUSE`].
const FIRST_PAUSE: Duration = Duration::from_micros(500);
const LONGEST_PAUSE: Duration = Duration::from_millis(20);

/// The first handled signal, or 0 while none has arrived.
static RECORD: AtomicI32 = AtomicI32::new(0);

/// `install` blocks [`SIGNALS`] in the calling thread and registers a handler that records into
/// [`RECORD`] for every signal in [`SIGNALS`], including any previously ignored signal. It restores
/// SIGCHLD's default disposition before it unblocks [`SIGNALS`].
///
/// # Errors
///
/// `install` returns an error if a mask change, a handler registration or the SIGCHLD disposition change
/// fails. An error after the block can leave [`SIGNALS`] blocked in the calling thread.
pub(super) fn install() -> io::Result<()> {
    // SAFETY: `sigemptyset` initializes the all-zero set and `sigaddset` adds valid signal numbers to it.
    let set = unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        for signal in SIGNALS {
            libc::sigaddset(&mut set, signal);
        }
        set
    };
    mask(libc::SIG_BLOCK, &set)?;
    for signal in SIGNALS {
        // SAFETY: the action is one atomic compare-exchange on a static, which is async-signal-safe.
        unsafe {
            signal_hook::low_level::register(signal, move || {
                let _ = RECORD.compare_exchange(0, signal, Ordering::SeqCst, Ordering::SeqCst);
            })
        }?;
    }
    // SAFETY: `action` selects `SIG_DFL` with zero flags, `sigemptyset` initializes `action.sa_mask`, and
    // `sigaction` accepts a null old action.
    let status = unsafe {
        let mut action: libc::sigaction = std::mem::zeroed();
        action.sa_sigaction = libc::SIG_DFL;
        libc::sigemptyset(&mut action.sa_mask);
        libc::sigaction(libc::SIGCHLD, &action, std::ptr::null_mut())
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    mask(libc::SIG_UNBLOCK, &set)
}

fn mask(how: libc::c_int, set: &libc::sigset_t) -> io::Result<()> {
    // SAFETY: `pthread_sigmask` reads the set, which outlives the call, and accepts a null old set.
    let status = unsafe { libc::pthread_sigmask(how, set, std::ptr::null_mut()) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(status))
    }
}

/// `check` is `Err` with the exit code `128 + n` once the signal `n` is recorded.
pub(super) fn check() -> Result<(), u8> {
    match RECORD.load(Ordering::SeqCst) {
        0 => Ok(()),
        signal => Err(code(signal)),
    }
}

/// `code` is the exit code of the recorded `signal`, one of [`SIGNALS`].
fn code(signal: i32) -> u8 {
    u8::try_from(128 + signal).expect("each of SIGNALS is below 128")
}

/// Why a check gave no exit status.
pub(super) enum Unwaited {
    /// On a recorded signal, `wait` sent SIGKILL to the check's group and leader, then reaped the leader;
    /// the field is the exit code.
    Cancelled(u8),
    /// On a recorded signal, the SIGKILL or the reap failed, so the check's group may still run and its
    /// leader may stand unreaped; the fields are the exit code and the error.
    Unstopped(u8, io::Error),
    /// The `waitid` probe of the check or the final reap failed. A probe that fails with `ECHILD` finds the
    /// check no longer this process's child, and then its process id may name another process, so `wait`
    /// signals neither the leader nor its group. A probe that fails with another error leaves the leader
    /// the tool's unreaped child, so `wait` first sends SIGKILL to its group and leader and reaps it; the
    /// error then names the probe's failure and, where that stop failed too, the stop's.
    Failed(io::Error),
}

/// `wait` returns `child`'s status once `child` has ended and `done` holds, with `done` asked only after
/// `child` ended. `child` leads its own process group. Each poll keeps an exited leader waitable through
/// `check()`, preserving its process group id for [`stop`], so a signal recorded while `done` does not
/// hold still stops the group.
pub(super) fn wait(child: &mut Child, done: impl FnMut() -> bool) -> Result<ExitStatus, Unwaited> {
    waited(child, ended, done)
}

/// `kept` returns whether `child` exited with status 0 and leaves `child` unreaped, so its process
/// id stays reserved until `child` is reaped.
pub(super) fn kept(child: &mut Child) -> Result<bool, Unwaited> {
    watched(child, state, || true, Reap::AtGroupProbe)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reap {
    Now,
    AtGroupProbe,
}

/// `waited` is [`wait`] with `probe` in place of [`ended`].
fn waited(
    child: &mut Child,
    probe: impl Fn(&Child) -> io::Result<bool>,
    done: impl FnMut() -> bool,
) -> Result<ExitStatus, Unwaited> {
    let probe = |child: &Child| probe(child).map(|ended| ended.then_some(()));
    watched(child, probe, done, Reap::Now)?;
    child.wait().map_err(Unwaited::Failed)
}

fn watched<T>(
    child: &mut Child,
    probe: impl Fn(&Child) -> io::Result<Option<T>>,
    mut done: impl FnMut() -> bool,
    reap: Reap,
) -> Result<T, Unwaited> {
    let mut pause = FIRST_PAUSE;
    loop {
        let ended = match probe(child) {
            Ok(ended) => ended,
            Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
                return Err(Unwaited::Failed(error));
            }
            Err(error) => return Err(abandoned(child, error, reap)),
        };
        if let Err(code) = check() {
            return Err(match halt(child, ended.is_some(), reap) {
                Ok(()) => Unwaited::Cancelled(code),
                Err(error) => Unwaited::Unstopped(code, error),
            });
        }
        if let Some(ended) = ended
            && done()
        {
            return Ok(ended);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// `abandoned` stops `child`, still the tool's unreaped child, after its probe failed with `error`. A
/// signal recorded by then gives its exit code.
fn abandoned(child: &mut Child, error: io::Error, reap: Reap) -> Unwaited {
    let stopped = halt(child, false, reap);
    match (check(), stopped) {
        (Err(code), Ok(())) => Unwaited::Cancelled(code),
        (Err(code), Err(failed)) => Unwaited::Unstopped(code, failed),
        (Ok(()), Ok(())) => Unwaited::Failed(error),
        (Ok(()), Err(failed)) => Unwaited::Failed(io::Error::other(format!(
            "{error}; the stop that followed failed: {failed}"
        ))),
    }
}

/// `ended` holds once `child` has exited or died of a signal; a stopped or continued child reads as running.
/// `waitid` with `WNOWAIT` keeps the child waitable.
///
/// # Errors
///
/// `waitid` fails with `ECHILD` where `child` is no longer this process's child.
fn ended(child: &Child) -> io::Result<bool> {
    state(child).map(|state| state.is_some())
}

fn state(child: &Child) -> io::Result<Option<bool>> {
    polled(child, libc::WNOHANG)
}

fn polled(child: &Child, block: libc::c_int) -> io::Result<Option<bool>> {
    let pid = libc::id_t::from(child.id());
    loop {
        // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call; `waitid` writes it only where a
        // child changed state, so a zero `si_signo` reads as no change.
        let (status, info) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let status = libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOWAIT | block,
            );
            (status, info)
        };
        if status == 0 {
            if info.si_signo == 0 || !terminal(info.si_code) {
                return Ok(None);
            }
            // SAFETY: `waitid` filled `info` for a child that ended, so its status field is set.
            let status = unsafe { info.si_status() };
            return Ok(Some(info.si_code == libc::CLD_EXITED && status == 0));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// `terminal` holds for the `si_code` of a child that exited or died of a signal, and not for one that
/// stopped, was trapped or continued.
fn terminal(code: libc::c_int) -> bool {
    matches!(code, libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED)
}

/// `stop` sends SIGKILL to the group `child` leads and to the leader, which the caller has not reaped, so
/// its process id still names it and its group, and then reaps the leader. A leader that left its group
/// still ends, and `killpg` finding no process in the group reads as a group already ended. On Apple's
/// systems an `EPERM` beside a leader that has ended, as `ended` says before the call or a second probe
/// after it, also reads as a group already ended: those systems give it for a group holding only its ended
/// leader, and also for a group whose only live members the tool may not signal, which then run on. Linux
/// gives success in both cases. The reap waits only on a leader whose SIGKILL was sent.
///
/// # Errors
///
/// `killpg` fails otherwise, or the kill or the reap of the leader fails; the first error is returned.
pub(super) fn stop(child: &mut Child, exited: bool) -> io::Result<()> {
    halt(child, exited, Reap::Now)
}

fn halt(child: &mut Child, exited: bool, reap: Reap) -> io::Result<()> {
    let group = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    let grouped = if unsafe { libc::killpg(group, libc::SIGKILL) } == 0 {
        Ok(())
    } else {
        let error = io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::ESRCH) => Ok(()),
            Some(libc::EPERM)
                if cfg!(target_vendor = "apple") && (exited || ended(child).unwrap_or(false)) =>
            {
                Ok(())
            }
            _ => Err(error),
        }
    };
    let killed = child.kill();
    let ended = match reap {
        Reap::Now => killed.and_then(|()| child.wait().map(drop)),
        Reap::AtGroupProbe => killed.and_then(|()| polled(child, 0).map(drop)),
    };
    grouped.and(ended)
}

pub(super) fn lingering<T>(leaders: &mut [(Child, T)]) -> Option<usize> {
    let mut left = None;
    for (at, (leader, _)) in leaders.iter_mut().enumerate() {
        if left.is_some() {
            let _ = leader.try_wait();
        } else if !gone(leader) {
            left = Some(at);
        }
    }
    left
}

/// `gone` starts probing the group when `leader.try_wait()` returns `Ok(Some(_))` or `Err(_)`, and
/// returns `true` when the probe reports `ESRCH`. Otherwise, `gone` returns `false` at the first
/// elapsed-time check at or beyond [`GROUP_WAIT`].
pub(super) fn gone(leader: &mut Child) -> bool {
    probed(leader, |group| {
        // SAFETY: `killpg` with signal 0 sends nothing and touches no memory of the caller.
        if unsafe { libc::killpg(group, 0) } == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    })
}

fn probed(leader: &mut Child, probe: impl Fn(libc::pid_t) -> io::Result<()>) -> bool {
    let group = libc::pid_t::try_from(leader.id()).expect("a process id fits pid_t");
    let start = Instant::now();
    let mut pause = FIRST_PAUSE;
    let mut reaped = false;
    loop {
        reaped = reaped || !matches!(leader.try_wait(), Ok(None));
        let absent =
            reaped && probe(group).is_err_and(|error| error.raw_os_error() == Some(libc::ESRCH));
        if absent || start.elapsed() >= GROUP_WAIT {
            return absent;
        }
        thread::sleep(pause);
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}
