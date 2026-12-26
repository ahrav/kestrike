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
//! leader already reaped gets no signal. A row's `cargo` stays unreaped behind its SIGKILL: [`kept`] polls
//! for its end for at most [`KILL_WAIT`] and reports a leader that still runs then as not stopped.
//! [`comparison`] polls its leader to the same bound and reaps it after its exit. [`install`] sets
//! SIGCHLD to its default disposition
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

use super::clock::{Clock, Monotonic};

#[cfg(test)]
#[path = "cancel_tests.rs"]
pub(super) mod tests;

const SIGNALS: [i32; 4] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT];

const GROUP_WAIT: Duration = Duration::from_secs(1);

/// The longest [`kept`] and [`comparison`] poll behind a SIGKILL for the leader's end: ten seconds. A
/// process ends on
/// SIGKILL when it next leaves the kernel, within milliseconds on an idle host, and ten seconds cover a
/// host whose load delays that by seconds. A leader held in an uninterruptible kernel wait, as on a file
/// system whose server gives no answer, ends only when that wait does, which no bound of the tool's
/// covers: at this bound [`kept`] and [`comparison`] return [`Unwaited::Unstopped`] and the
/// person who interrupted the push
/// has the prompt back.
const KILL_WAIT: Duration = Duration::from_secs(10);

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
    /// On a recorded signal, `wait` sent SIGKILL to the check's group and leader, then reaped the leader,
    /// [`kept`] sent both and then saw the leader's end, and [`comparison`] sent
    /// both, saw the leader's end and reaped it; the field is the exit code.
    Cancelled(u8),
    /// The SIGKILL or the wait behind it failed, or the wait of [`kept`] or of [`comparison`] reached
    /// [`KILL_WAIT`], so the
    /// check's group may still run and its leader may stand unreaped. The fields are the exit code,
    /// `128 + n` for a recorded signal and 1 for a stop that followed a failed probe with no signal
    /// recorded, and the error, which then names the probe's failure before the stop's.
    Unstopped(u8, io::Error),
    /// The `waitid` probe of the check or the final reap failed. A probe that fails with `ECHILD` finds the
    /// check no longer this process's child, and then its process id may name another process, so `wait`
    /// signals neither the leader nor its group. A probe that fails with another error leaves the leader
    /// the tool's unreaped child, so `wait` first sends SIGKILL to its group and leader and waits for the
    /// leader's end; the error names the probe's failure.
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
/// id stays reserved until `child` is reaped. On a recorded signal `kept` sends SIGKILL to `child`'s
/// group and to `child` and then polls for `child`'s end, neither blocking nor reaping, for at most
/// [`KILL_WAIT`].
///
/// # Errors
///
/// [`Unwaited::Cancelled`] where a recorded signal's stop ended `child`. [`Unwaited::Unstopped`] where
/// `child` has not ended [`KILL_WAIT`] after its SIGKILL, and where the SIGKILL or a poll behind it
/// fails. [`Unwaited::Failed`] where the probe fails with `ECHILD`, and where it fails otherwise with
/// no signal recorded and the stop behind it succeeds.
pub(super) fn kept(
    child: &mut Child,
    read: impl Fn() -> io::Result<()>,
    done: impl FnMut() -> bool,
) -> Result<bool, Unwaited> {
    let probe = |child: &Child| {
        read()?;
        state(child)
    };
    kept_by(child, probe, done, killed, || Monotonic(Instant::now()))
}

/// Whom a stop sends SIGKILL: the process group a leader leads, or the leader itself, which the
/// caller holds unreaped.
enum Target<'a> {
    Group(libc::pid_t),
    Leader(&'a mut Child),
}

/// `killed` sends SIGKILL to `target`.
fn killed(target: Target<'_>) -> io::Result<()> {
    match target {
        Target::Group(group) => signal_group(group, libc::SIGKILL),
        Target::Leader(leader) => leader.kill(),
    }
}

/// `kept_by` is [`kept`] with `probe` in place of [`state`], `kill` in place of the two SIGKILLs, and a
/// clock that `clock` starts once the leader's SIGKILL is sent. It returns what `probe` reads of the
/// ended leader.
fn kept_by<T, C: Clock>(
    child: &mut Child,
    probe: impl Fn(&Child) -> io::Result<Option<T>>,
    done: impl FnMut() -> bool,
    kill: impl Fn(Target<'_>) -> io::Result<()>,
    clock: impl Fn() -> C,
) -> Result<T, Unwaited> {
    let stop = |child: &mut Child, exited: bool| {
        halt(child, exited, &kill, |child| {
            within(child, &probe, KILL_WAIT, &mut clock())
        })
    };
    watched(child, &probe, done, stop)
}

/// `waited` is [`wait`] with `probe` in place of [`ended`].
fn waited(
    child: &mut Child,
    probe: impl Fn(&Child) -> io::Result<bool>,
    done: impl FnMut() -> bool,
) -> Result<ExitStatus, Unwaited> {
    let probe = |child: &Child| probe(child).map(|ended| ended.then_some(()));
    watched(child, probe, done, stop)?;
    child.wait().map_err(Unwaited::Failed)
}

/// `within` polls `probe` until it reports that `child` has ended, pausing as [`watched`] does, and
/// leaves `child` unreaped.
///
/// # Errors
///
/// The probe's error, or one of the kind `TimedOut` where `probe` reports `child` as running at its first
/// reading at or beyond `limit` on `clock`.
fn within<T>(
    child: &Child,
    probe: impl Fn(&Child) -> io::Result<Option<T>>,
    limit: Duration,
    clock: &mut impl Clock,
) -> io::Result<()> {
    let mut pause = FIRST_PAUSE;
    loop {
        let last = clock.elapsed() >= limit;
        if probe(child)?.is_some() {
            return Ok(());
        }
        if last {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the process {} has not ended {} seconds after its SIGKILL",
                    child.id(),
                    limit.as_secs()
                ),
            ));
        }
        clock.pause(pause.min(limit.saturating_sub(clock.elapsed())));
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// `watched` polls `probe` until it reports `child` as ended and `done` holds. On a recorded signal, and
/// on a probe that fails while `child` is still this process's child, `stop` ends `child`; its second
/// argument is whether `child` had ended by the last probe.
fn watched<T>(
    child: &mut Child,
    probe: impl Fn(&Child) -> io::Result<Option<T>>,
    mut done: impl FnMut() -> bool,
    stop: impl Fn(&mut Child, bool) -> io::Result<()>,
) -> Result<T, Unwaited> {
    let mut pause = FIRST_PAUSE;
    loop {
        let ended = match probe(child) {
            Ok(ended) => ended,
            Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
                return Err(Unwaited::Failed(error));
            }
            Err(error) => return Err(abandoned(error, stop(child, false))),
        };
        let mut finished = false;
        let recorded = check().and_then(|()| {
            finished = ended.is_some() && done();
            check()
        });
        if let Err(code) = recorded {
            return Err(match stop(child, ended.is_some()) {
                Ok(()) => Unwaited::Cancelled(code),
                Err(error) => Unwaited::Unstopped(code, error),
            });
        }
        if let Some(ended) = ended
            && finished
        {
            return Ok(ended);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}

/// `abandoned` is how a wait ends whose probe failed with `error` on a leader that was still the tool's
/// unreaped child, where the stop that followed gave `stopped`. A signal recorded by then gives its exit
/// code.
fn abandoned(error: io::Error, stopped: io::Result<()>) -> Unwaited {
    match (check(), stopped) {
        (Err(code), Ok(())) => Unwaited::Cancelled(code),
        (Err(code), Err(failed)) => Unwaited::Unstopped(code, failed),
        (Ok(()), Ok(())) => Unwaited::Failed(error),
        (Ok(()), Err(failed)) => Unwaited::Unstopped(
            1,
            io::Error::other(format!("{error}; the stop that followed failed: {failed}")),
        ),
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

/// `state` is whether `child` has ended and, where it has, whether it exited with status 0. The poll
/// neither blocks nor reaps. A poll that a signal interrupts reads as a child that runs, so the
/// caller reads its deadline before the next poll.
fn state(child: &Child) -> io::Result<Option<bool>> {
    Ok(status(child)?.map(|code| code == 0))
}

/// The exit code or negated signal of a waitable leader. The probe preserves its process ID.
fn status(child: &Child) -> io::Result<Option<i32>> {
    let pid = libc::id_t::from(child.id());
    // SAFETY: `info` is a zeroed `siginfo_t` that outlives the call; `waitid` writes it only where a
    // child changed state, so a zero `si_signo` reads as no change.
    let (status, info) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let status = libc::waitid(
            libc::P_PID,
            pid,
            &mut info,
            libc::WEXITED | libc::WNOWAIT | libc::WNOHANG,
        );
        (status, info)
    };
    if status == 0 {
        if info.si_signo == 0 || !terminal(info.si_code) {
            return Ok(None);
        }
        // SAFETY: `waitid` filled `info` for a child that ended, so its status field is set.
        let status = unsafe { info.si_status() };
        return Ok(Some(if info.si_code == libc::CLD_EXITED {
            status
        } else {
            -status
        }));
    }
    let error = io::Error::last_os_error();
    if error.kind() == io::ErrorKind::Interrupted {
        Ok(None)
    } else {
        Err(error)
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
/// gives success in both cases. The reap blocks until the leader has ended, with no limit, and waits only
/// on a leader whose SIGKILL was sent.
///
/// # Errors
///
/// `killpg` fails otherwise, or the kill or the reap of the leader fails; the first error is returned.
pub(super) fn stop(child: &mut Child, exited: bool) -> io::Result<()> {
    halt(child, exited, killed, |child| child.wait().map(drop))
}

/// `comparison` reads a comparison leader's exit while its PID is reserved, then sends SIGKILL to
/// that leader and its group, reaps the leader and returns its exit code or negated signal. After
/// the reap, the system may reuse the leader's PID. On a recorded signal, `comparison` sends both
/// SIGKILLs and polls for up to [`KILL_WAIT`]. It reaps the leader if the poll observes its exit.
///
/// # Errors
///
/// `comparison` returns [`Unwaited::Cancelled`] when it reaps the leader in response to a recorded
/// signal. It returns [`Unwaited::Unstopped`] when the leader still runs [`KILL_WAIT`] after its
/// SIGKILL, which leaves the leader unreaped, and when a SIGKILL, a poll or the reap fails; the
/// code is 1 when the failure follows the leader's own exit. It returns [`Unwaited::Failed`] as
/// [`kept`] does.
pub(super) fn comparison(child: &mut Child) -> Result<i32, Unwaited> {
    comparison_by(child, status, killed, || Monotonic(Instant::now()))
}

/// After the leader's SIGKILL, `clock` starts the [`KILL_WAIT`] deadline for polling the leader's
/// exit. A leader that `probe` reports as running at that deadline stays unreaped.
fn comparison_by<C: Clock>(
    child: &mut Child,
    probe: impl Fn(&Child) -> io::Result<Option<i32>>,
    kill: impl Fn(Target<'_>) -> io::Result<()>,
    clock: impl Fn() -> C,
) -> Result<i32, Unwaited> {
    let stop = |child: &mut Child, exited: bool| {
        halt(child, exited, &kill, |child| {
            within(child, &probe, KILL_WAIT, &mut clock())?;
            child.wait().map(drop)
        })
    };
    let code = watched(child, &probe, || true, stop)?;
    stop(child, true).map_err(|error| Unwaited::Unstopped(1, error))?;
    Ok(code)
}

/// `kept_comparison` reads a comparison leader's exit as [`comparison`] does and sends SIGKILL to
/// its group and to the leader, and leaves the leader unreaped as [`kept`] does. The leader's
/// process id therefore names the leader and its group until [`lingering`] reaps the leader.
///
/// # Errors
///
/// Those of [`kept`], and [`Unwaited::Unstopped`] with the code 1 where a SIGKILL behind the
/// leader's exit returns an error that [`halt`] propagates.
pub(super) fn kept_comparison(child: &mut Child) -> Result<i32, Unwaited> {
    let code = kept_by(child, status, || true, killed, || Monotonic(Instant::now()))?;
    halt(child, true, killed, |_| Ok(())).map_err(|error| Unwaited::Unstopped(1, error))?;
    Ok(code)
}

fn signal_group(group: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    if unsafe { libc::killpg(group, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// `halt` is [`stop`] with `kill` in place of the two SIGKILLs and `behind` in place of the reap:
/// `behind` runs only on a leader whose SIGKILL was sent.
fn halt(
    child: &mut Child,
    exited: bool,
    kill: impl Fn(Target<'_>) -> io::Result<()>,
    behind: impl FnOnce(&mut Child) -> io::Result<()>,
) -> io::Result<()> {
    let group = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    let grouped = match kill(Target::Group(group)) {
        Ok(()) => Ok(()),
        Err(error) => match error.raw_os_error() {
            Some(libc::ESRCH) => Ok(()),
            Some(libc::EPERM)
                if cfg!(target_vendor = "apple") && (exited || ended(child).unwrap_or(false)) =>
            {
                Ok(())
            }
            _ => Err(error),
        },
    };
    let ended = kill(Target::Leader(child)).and_then(|()| behind(child));
    grouped.and(ended)
}

/// What [`lingering`] found among a row's leaders.
#[derive(Debug)]
pub(super) struct Lingering {
    /// The index of the first leader whose group may still hold a process: its probe did not report the
    /// group gone within [`GROUP_WAIT`], or its reap failed.
    pub(super) left: Option<usize>,
    /// The process id of each leader whose reap failed, with the error. Such a leader may no longer be
    /// this process's child, so its group gets no probe.
    pub(super) unreaped: Vec<(u32, io::Error)>,
}

/// `lingering` reaps each of `leaders` that has ended and probes the groups in order up to the first
/// one that may still hold a process; for each subsequent leader
/// it makes one reap attempt that returns immediately and leaves a running leader in place.
pub(super) fn lingering<T>(leaders: &mut [(Child, T)]) -> Lingering {
    lingering_by(leaders, Child::try_wait, absent, || {
        Monotonic(Instant::now())
    })
}

/// `lingering_by` is [`lingering`] with `reap` in place of `Child::try_wait`, `probe` in place of
/// the signal 0 that [`absent`] sends, and a clock that `clock` starts for each group's probe.
fn lingering_by<T, C: Clock>(
    leaders: &mut [(Child, T)],
    reap: impl Fn(&mut Child) -> io::Result<Option<ExitStatus>>,
    probe: impl Fn(libc::pid_t) -> io::Result<()>,
    clock: impl Fn() -> C,
) -> Lingering {
    let mut found = Lingering {
        left: None,
        unreaped: Vec::new(),
    };
    for (at, (leader, _)) in leaders.iter_mut().enumerate() {
        let gone = if found.left.is_some() {
            reap(leader).map(|_| true)
        } else {
            probed(leader, &reap, &probe, &mut clock())
        };
        match gone {
            Ok(true) => {}
            Ok(false) => found.left = found.left.or(Some(at)),
            Err(error) => {
                found.left = found.left.or(Some(at));
                found.unreaped.push((leader.id(), error));
            }
        }
    }
    found
}

/// `absent` sends the process group `group` the signal 0, which reaches no process and reports whether
/// the group holds one.
fn absent(group: libc::pid_t) -> io::Result<()> {
    signal_group(group, 0)
}

/// `probed` reaps `leader` with `reap` once it has ended, then probes its group with `probe`, and
/// returns `true` when the probe reports `ESRCH`. It cuts each pause to the time left in
/// [`GROUP_WAIT`] and reads `clock` ahead of each poll: the poll behind the first reading at or
/// beyond [`GROUP_WAIT`] is the last, and `probed` returns `false` where that poll finds the group.
///
/// # Errors
///
/// The reap of `leader` fails; `probed` then sends its group no probe.
fn probed(
    leader: &mut Child,
    reap: impl Fn(&mut Child) -> io::Result<Option<ExitStatus>>,
    probe: impl Fn(libc::pid_t) -> io::Result<()>,
    clock: &mut impl Clock,
) -> io::Result<bool> {
    let group = libc::pid_t::try_from(leader.id()).expect("a process id fits pid_t");
    let mut pause = FIRST_PAUSE;
    let mut reaped = false;
    loop {
        let last = clock.elapsed() >= GROUP_WAIT;
        if !reaped {
            reaped = reap(leader)?.is_some();
        }
        let absent =
            reaped && probe(group).is_err_and(|error| error.raw_os_error() == Some(libc::ESRCH));
        if absent || last {
            return Ok(absent);
        }
        clock.pause(pause.min(GROUP_WAIT.saturating_sub(clock.elapsed())));
        pause = (pause * 2).min(LONGEST_PAUSE);
    }
}
