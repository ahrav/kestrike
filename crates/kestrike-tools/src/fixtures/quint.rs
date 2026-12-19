//! [`run`] starts one `quint run` and waits for it, under a time limit where the caller gives one.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(50);
const REAP_LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum Failure {
    Start(io::Error),
    Wait(io::Error),
    Exit(ExitStatus),
    Signal {
        limit: Duration,
        error: io::Error,
        status: io::Result<Option<ExitStatus>>,
    },
    /// The limit passed and the child was sent SIGKILL. `status` records the status the reap returned,
    /// including a natural exit between the last poll and the signal.
    Limit {
        limit: Duration,
        status: Option<ExitStatus>,
    },
    /// `cause` led the pool to stop a job's process group or to cut the job's start. `end`
    /// records the result: `Ok(Some(status))` for a reaped leader, `Ok(None)` for a leader that
    /// a read behind [`REAP_LIMIT`] after SIGKILL found running, and `Err` for a stop that
    /// failed and for a start that stayed out behind its cut.
    Group {
        cause: Cause,
        end: io::Result<Option<ExitStatus>>,
    },
}

/// The event that leads the pool to stop a job's process group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The job's start was still out at a read behind this duration.
    Start(Duration),
    /// A read of the leader that began at or behind this duration of the run found it running.
    Limit(Duration),
    /// The writer recorded this signal while the job started or ran.
    Signal(i32),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Start(error) => write!(f, "Quint did not start: {error}"),
            Self::Wait(error) => write!(f, "waiting for Quint failed: {error}"),
            Self::Exit(status) => write!(f, "Quint ended with {status}"),
            Self::Signal {
                limit,
                error,
                status,
            } => {
                write!(
                    f,
                    "Quint reached the {} second limit; SIGKILL failed: {error}",
                    limit.as_secs_f64()
                )?;
                match status {
                    Ok(Some(status)) => write!(f, "; child ended with {status}"),
                    Ok(None) => f.write_str("; child still running after the refused signal"),
                    Err(error) => write!(f, "; checking the child failed: {error}"),
                }
            }
            Self::Limit { limit, .. } => write!(
                f,
                "Quint ran past {} seconds and was sent SIGKILL",
                limit.as_secs_f64()
            ),
            Self::Group { cause, end } => {
                match cause {
                    Cause::Start(limit) => {
                        write!(
                            f,
                            "Quint did not start within {} seconds",
                            limit.as_secs_f64()
                        )?;
                    }
                    Cause::Limit(limit) => {
                        write!(f, "Quint ran past {} seconds", limit.as_secs_f64())?;
                    }
                    Cause::Signal(signal) => {
                        write!(f, "the writer took signal {signal} while Quint ran")?;
                    }
                }
                match end {
                    Ok(Some(_)) => f.write_str("; its process group was stopped"),
                    Ok(None) => write!(
                        f,
                        "; its process group was sent SIGKILL and its leader is unreaped after {} \
                         seconds",
                        REAP_LIMIT.as_secs()
                    ),
                    Err(error) => write!(f, "; stopping its process group failed: {error}"),
                }
            }
        }
    }
}

/// `run` starts the clock of `limit` after the child is spawned. Before `limit` passes, a failed
/// read of the child's status returns [`Failure::Wait`] at once and sends the child no signal. At
/// `limit`, `run` sends SIGKILL: behind a sent signal a failed read of the status also returns
/// [`Failure::Wait`], and behind a refused signal the read's result, an error included, is the
/// `status` of [`Failure::Signal`].
///
/// The caller is the child's only waiter until it is reaped. The caller keeps SIGCHLD at its default
/// disposition or a handler and keeps `SA_NOCLDWAIT` clear.
///
/// On Linux, `run` and the pool's job start search the `PATH` of the process environment, or the
/// C library's default search path where the environment holds none, for a bare Quint name by
/// one rule. Each entry shorter than `PATH_MAX` bytes gives one candidate, in the order of the
/// entries; an empty entry gives `./` and the name. The search skips each entry of
/// at least `PATH_MAX` bytes. The kernel reads a relative candidate against `directory`. Quint is
/// the first candidate the kernel starts. The search passes on to the next candidate after
/// `ENOENT`, `ENOTDIR`, `EACCES`, `ESTALE`, `ENODEV` and `ETIMEDOUT`, and every other error ends
/// it at its candidate: `ELOOP` for a link to itself, `ENOEXEC` for an executable text file
/// without a `#!` line. A search that runs out of candidates fails with `EACCES` where a
/// candidate returned it, else with the last candidate's error.
/// On Linux, an empty Quint name fails with `ENOENT`, whatever `PATH` holds.
/// On Linux, a bare Quint name of more than `NAME_MAX` bytes fails with `ENAMETOOLONG` for every
/// `PATH`, and a `PATH` whose entries all hold at least `PATH_MAX` bytes fails a bare name with
/// `ENAMETOOLONG` before the launcher calls `stdout_factory`.
/// It uses a program name containing `/` as the executable path.
/// The Linux launcher snapshots the process environment.
/// The launcher calls `stdout_factory` during command configuration.
/// With `limit` as `None`, `run` waits until the child exits or the wait fails, and a failed wait
/// returns [`Failure::Wait`].
///
/// An ignored SIGCHLD is a Linux startup error.
/// On Linux, `run` also fails at startup if the SIGCHLD disposition has `SA_NOCLDWAIT` set.
#[cfg_attr(
    not(target_os = "linux"),
    doc = "On other targets, `run` follows the platform contract of `Command::spawn`."
)]
pub fn run(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: impl Into<Option<Duration>>,
) -> Result<(), Failure> {
    start(
        program,
        args,
        directory,
        stdout_factory,
        limit.into(),
        false,
    )
}

/// A read of the signal the writer recorded: `None` until a signal is recorded.
type Recorded<'a> = &'a dyn Fn() -> Option<i32>;

/// `recorded` returns the first signal the writer's handlers recorded in `process::INTERRUPT`.
pub(super) fn recorded() -> Option<i32> {
    #[cfg(target_os = "linux")]
    let signal = crate::process::INTERRUPT.recorded();
    #[cfg(not(target_os = "linux"))]
    let signal = None;
    signal
}

/// `run_with_limit` starts one job of the pool and waits for it as [`run`] does. On Linux it
/// searches `PATH` for a bare `program` by the rule of [`run`], and the child starts with
/// descriptors 0, 1 and 2 alone.
///
/// On Linux, a job with a `limit` leads a process group of its own and passes through three
/// bounded phases, each of which also ends when [`recorded`] returns a signal:
///
/// - The start, on a thread of its own, has `limit` to return. [`launched`] cuts a start that is
///   still out then: it sends SIGKILL to the child the start forked and returns
///   [`Failure::Group`] with [`Cause::Start`] or [`Cause::Signal`].
/// - The run has `limit` from the start's return. [`led`] returns the leader's own status for a
///   leader that ended with no signal recorded, and stops the job's group otherwise.
/// - The stop, [`stopped`], sends SIGTERM and then SIGKILL to the group, reaps the leader for up
///   to [`REAP_LIMIT`] and is the `end` of the [`Failure::Group`] that `run_with_limit` returns.
///
/// A job without a `limit` runs in the writer's process group, and `run_with_limit` waits for
/// its exit.
///
/// The caller is the child's only waiter, with the SIGCHLD conditions of [`run`], and may signal
/// each member of the job's process group.
pub(super) fn run_with_limit(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio + Send + 'static,
    limit: Option<Duration>,
) -> Result<(), Failure> {
    #[cfg(target_os = "linux")]
    if let Some(limit) = limit {
        let (args, directory) = (args.to_vec(), directory.to_path_buf());
        let set = move |command: &mut Command| {
            command
                .args(&args)
                .current_dir(&directory)
                .stdout(stdout_factory());
        };
        let mut job = launched(program, set, limit, &recorded)?;
        return led(&mut job.child, limit, &recorded, &mut crate::process::pidfd);
    }
    start(program, args, directory, stdout_factory, limit, true)
}

/// `start` starts `program` in the caller's process group and waits for it. At `limit` it ends
/// the child alone, as [`run`] states. `pooled` selects the start of a job of the pool in
/// [`spawned`].
fn start(
    program: &OsStr,
    args: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio,
    limit: Option<Duration>,
    pooled: bool,
) -> Result<(), Failure> {
    let configure = |command: &mut Command| {
        command
            .args(args)
            .current_dir(directory)
            .stdout(stdout_factory());
    };
    let mut child = spawned(program, pooled, configure).map_err(Failure::Start)?;
    let Some(limit) = limit else {
        let status = child.wait().map_err(Failure::Wait)?;
        return if status.success() {
            Ok(())
        } else {
            Err(Failure::Exit(status))
        };
    };
    match observed(limit, || child.try_wait()).map_err(Failure::Wait)? {
        Some(status) if status.success() => Ok(()),
        Some(status) => Err(Failure::Exit(status)),
        None => Err(expired(&mut child, limit, std::process::Child::kill)),
    }
}

/// `spawned` starts `program` with the settings of `configure`. A `pooled` start also marks the
/// child's descriptors above 2 close-on-exec, in a `pre_exec` hook, and so goes through
/// `process::spawned_hooked`; every other start goes through `process::spawned`. Both search
/// under `Overlong::Skipped` with a snapshot of the process environment.
#[cfg(target_os = "linux")]
fn spawned(
    program: &OsStr,
    pooled: bool,
    configure: impl Fn(&mut Command),
) -> io::Result<std::process::Child> {
    use crate::process::{self, Overlong};
    process::refuse_ignored_sigchld().map_err(io::Error::other)?;
    let environ: crate::environ::Environ = std::env::vars_os().collect();
    if pooled {
        process::spawned_hooked(program, &environ, Overlong::Skipped, &mut |command| {
            configure(command);
            crate::bounded_start::closed_above_2(command);
            Ok(())
        })
    } else {
        process::spawned(program, &environ, Overlong::Skipped, &mut |command| {
            configure(command);
            Ok(())
        })
    }
}

#[cfg(not(target_os = "linux"))]
fn spawned(
    program: &OsStr,
    _pooled: bool,
    configure: impl Fn(&mut Command),
) -> io::Result<std::process::Child> {
    let mut command = Command::new(program);
    configure(&mut command);
    command.spawn()
}

#[cfg(target_os = "linux")]
fn permit() -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::FromRawFd;

    // SAFETY: `eventfd` takes two integers and touches no memory of the caller.
    let made = unsafe { libc::eventfd(1, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if made < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `eventfd` returned an open descriptor that this value alone owns.
    Ok(unsafe { std::os::fd::OwnedFd::from_raw_fd(made) })
}

#[cfg(target_os = "linux")]
fn took(permit: std::os::fd::RawFd) -> bool {
    let mut count = [0_u8; size_of::<u64>()];
    // SAFETY: `read` writes at most `count.len()` bytes into `count`, which lives through the
    // call.
    let read = unsafe { libc::read(permit, count.as_mut_ptr().cast(), count.len()) };
    usize::try_from(read) == Ok(count.len()) && u64::from_ne_bytes(count) == 1
}

/// `reporting` registers on `command` a hook that writes the child's process id to `report`,
/// the write end of a pipe that the caller holds open through the start. The caller registers
/// the hook ahead of every hook that can block, so the id is read while the child still searches.
/// The standard library has put the child in its process group by then.
#[cfg(target_os = "linux")]
fn reporting(command: &mut Command, permit: &std::os::fd::OwnedFd, report: &std::os::fd::OwnedFd) {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;

    let (permit, report) = (permit.as_raw_fd(), report.as_raw_fd());
    // SAFETY: the hook runs in the forked child ahead of `execve` and calls `read`, `getpid` and
    // `write`, all async-signal-safe. It allocates nothing and its errors hold a raw code alone.
    // `permit` and `report` are the child's copies of descriptors the caller keeps open through
    // the fork.
    unsafe {
        command.pre_exec(move || {
            if !took(permit) {
                return Err(io::Error::from_raw_os_error(libc::ECANCELED));
            }
            let id = libc::getpid().to_ne_bytes();
            let wrote = libc::write(report, id.as_ptr().cast(), id.len());
            if usize::try_from(wrote) == Ok(id.len()) {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(libc::EIO))
            }
        });
    }
}

/// `pinned` reads the process id a start reported and opens a process descriptor on it. It
/// keeps the descriptor where a state read through it answers for a child of this process, so
/// the descriptor names the start's child whatever process the id names later. `None` covers a
/// report that has yet to arrive, an id the start has reaped, and a refused open or read.
#[cfg(target_os = "linux")]
fn pinned(mut report: &std::fs::File) -> Option<std::os::fd::OwnedFd> {
    use crate::process::{self, Held};
    use std::io::Read;
    use std::os::fd::AsRawFd;

    let mut id = [0; size_of::<libc::pid_t>()];
    if report.read(&mut id).ok()? != id.len() {
        return None;
    }
    let pid = u32::try_from(libc::pid_t::from_ne_bytes(id)).ok()?;
    let descriptor = process::pidfd(pid).ok()?;
    let through = libc::id_t::try_from(descriptor.as_raw_fd()).ok()?;
    match process::answered(libc::P_PIDFD, through, libc::WNOHANG) {
        Ok(Held::Gone) | Err(_) => None,
        Ok(_) => Some(descriptor),
    }
}

/// A job that [`launched`] started: its leader, and the hold on the thread that forked it. That
/// thread ends when the hold drops. The kernel sends a child the signal it requested for its
/// parent's death when the thread that forked it ends, so the caller keeps the `Started` through
/// the leader's reap.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub(super) struct Started {
    pub(super) child: std::process::Child,
    _held: std::sync::mpsc::Sender<()>,
}

/// `launched` starts `program` as the leader of a process group of its own, on a thread of its
/// own, and waits for the start's return for up to `limit` or until `recorded` returns a signal.
/// `set` gives the command its arguments, streams and working directory. The start returns once
/// the kernel has closed the child's close-on-exec descriptors inside `execve`, so a child whose
/// search of `PATH` blocks ahead of that point holds that thread alone.
///
/// The wait takes one more read of the start behind `limit`, and a start that has returned by
/// that read is the result. For a start that is still out, `launched` cuts it: the child
/// reported its process id ahead of its search, `launched` sends it SIGKILL through a process
/// descriptor on that id and waits up to [`REAP_LIMIT`] for the start's return. A child the
/// start then hands back is stopped as [`stopped`] states.
///
/// # Errors
///
/// [`Failure::Start`] with the start's own error, or with the error of the pipe or the thread.
/// [`Failure::Group`] for a start that was cut, with [`Cause::Signal`] where a signal is
/// recorded and [`Cause::Start`] otherwise. Its `end` is the result of [`stopped`] on the child
/// the start handed back, or an error of kind `TimedOut` for a start that stayed out, which
/// says whether the child was sent SIGKILL.
/// The start's thread stops and reaps the child its start returns.
#[cfg(target_os = "linux")]
pub(super) fn launched(
    program: &OsStr,
    set: impl Fn(&mut Command) + Send + 'static,
    limit: Duration,
    recorded: Recorded<'_>,
) -> Result<Started, Failure> {
    use crate::process::{self, polled};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::{Arc, mpsc};

    let mut ends = [0; 2];
    // SAFETY: `pipe2` writes two descriptors into `ends`, which lives through the call.
    if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(Failure::Start(io::Error::last_os_error()));
    }
    // SAFETY: `pipe2` returned two open descriptors that these two values alone own.
    let (report, reported) = unsafe {
        (
            std::fs::File::from_raw_fd(ends[0]),
            OwnedFd::from_raw_fd(ends[1]),
        )
    };
    let permit = Arc::new(permit().map_err(Failure::Start)?);
    let granted = Arc::clone(&permit);
    let (handed, taken) = mpsc::channel();
    let (held, dropped) = mpsc::channel::<()>();
    let program = program.to_owned();
    let starter = move || {
        let configure = |command: &mut Command| {
            std::os::unix::process::CommandExt::process_group(command, 0);
            reporting(command, &granted, &reported);
            set(command);
        };
        let started = spawned(&program, true, configure);
        match handed.send(started) {
            // The thread lives until the job's worker drops its hold.
            Ok(()) => drop(dropped.recv()),
            // The job's worker has left, so this thread stops the child its start returned.
            Err(mpsc::SendError(Ok(mut child))) => {
                drop(stopped(&mut child, &mut process::pidfd));
            }
            Err(mpsc::SendError(Err(_))) => {}
        }
    };
    thread::Builder::new()
        .spawn(starter)
        .map_err(Failure::Start)?;
    let returned = || match taken.try_recv() {
        Ok(started) => Some(started),
        Err(mpsc::TryRecvError::Empty) => None,
        Err(mpsc::TryRecvError::Disconnected) => Some(Err(io::Error::other(
            "the thread that starts Quint ended with no answer",
        ))),
    };
    let signalled = || recorded().is_some();
    let waited = polled(limit, POLL, &signalled, || Ok(returned()));
    if let Some(started) = waited.ok().flatten().or_else(returned) {
        let child = started.map_err(Failure::Start)?;
        return Ok(Started { child, _held: held });
    }
    let cause = recorded().map_or(Cause::Start(limit), Cause::Signal);
    let (mut pin, mut killed) = (None, false);
    let handed_back = polled(REAP_LIMIT, POLL, &|| false, || {
        pin = pin.take().or_else(|| pinned(&report));
        if let Some(child) = pin.as_ref().filter(|_| !killed) {
            killed = process::killed_through(child).is_ok();
        }
        Ok(returned())
    });
    let end = match handed_back.ok().flatten().or_else(returned) {
        Some(Ok(mut child)) => stopped(&mut child, &mut process::pidfd),
        Some(Err(error)) => return Err(Failure::Start(error)),
        None => {
            let child = if killed {
                "its child was sent SIGKILL"
            } else if took(permit.as_raw_fd()) {
                "its permit was taken from it, so it starts no Quint"
            } else {
                "its child could not be held, so Quint may start"
            };
            Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!(
                    "the start stayed out {} seconds behind its cut; {child}",
                    REAP_LIMIT.as_secs()
                ),
            ))
        }
    };
    Err(Failure::Group { cause, end })
}

/// `watched` polls `ended`, a read of a job's leader that leaves the leader unreaped, until it
/// holds, `limit` passes or `recorded` returns a signal. Behind a poll that ends with the leader
/// running it takes one more read of the leader, which begins at or behind the limit, and then
/// reads the signal record once. It returns the cause of a stop, or `None` for a leader that
/// ended with no signal recorded, whose status the caller then reaps.
///
/// A signal recorded by that last read outranks the leader's end, so the caller stops the group
/// of a leader that ended behind a signal while the leader is still unreaped.
/// [`Cause::Limit`] rests on the read behind the limit finding the leader running.
///
/// # Errors
///
/// The error of `ended`.
#[cfg(target_os = "linux")]
fn watched(
    limit: Duration,
    recorded: Recorded<'_>,
    mut ended: impl FnMut() -> io::Result<bool>,
) -> io::Result<Option<Cause>> {
    let signalled = || recorded().is_some();
    let step = || ended().map(|ended| ended.then_some(()));
    let mut exited = crate::process::polled(limit, POLL, &signalled, step)?.is_some();
    if !exited {
        exited = ended()?;
    }
    Ok(match recorded() {
        Some(signal) => Some(Cause::Signal(signal)),
        None if exited => None,
        None => Some(Cause::Limit(limit)),
    })
}

/// `led` waits for the group leader `child` as [`watched`] states. It reaps a leader that ended
/// with no signal recorded and returns its status. For every other outcome it stops the group
/// through [`stopped`] with `open` while the leader is unreaped and returns [`Failure::Group`].
#[cfg(target_os = "linux")]
pub(super) fn led(
    child: &mut std::process::Child,
    limit: Duration,
    recorded: Recorded<'_>,
    open: &mut dyn FnMut(u32) -> io::Result<std::os::fd::OwnedFd>,
) -> Result<(), Failure> {
    use crate::process::{self, Held};
    let pid = child.id();
    let ended = || match process::held(pid)? {
        Held::Running => Ok(false),
        Held::Ended(_) => Ok(true),
        Held::Gone => Err(io::Error::from_raw_os_error(libc::ECHILD)),
    };
    let Some(cause) = watched(limit, recorded, ended).map_err(Failure::Wait)? else {
        let status = child.wait().map_err(Failure::Wait)?;
        return if status.success() {
            Ok(())
        } else {
            Err(Failure::Exit(status))
        };
    };
    let end = stopped(child, open);
    Err(Failure::Group { cause, end })
}

/// `stopped` stops the process group that `child` leads, held unreaped by the calling thread,
/// through `process::stop_opened` with [`job_stop`], and returns the leader's status or `None`
/// for a leader that is unreaped [`REAP_LIMIT`] behind SIGKILL. `open` opens the process
/// descriptor of the stop, for which the pool passes `process::pidfd`. Behind a reap that ran
/// to its bound, `stopped` reads the leader once more, so `None` rests on a read behind the
/// bound.
///
/// A stop that fails can have sent no signal, as where the kernel refuses the process
/// descriptor. `stopped` then reads the leader once and, where that read finds it unreaped,
/// sends SIGKILL to its group by its id and to the leader through the handle, and reaps the
/// leader for up to [`REAP_LIMIT`]. The calling thread is the leader's only waiter, so the id
/// of an unreaped leader names it and the group it leads. The read depends on what the stop
/// did:
///
/// - `open` failed with an error other than `EMFILE`, `ENFILE` and `ENOMEM`. The stop then made
///   no wait and sent no signal, so the leader is as the caller held it, and `stopped` reads it
///   through `process::held`, which leaves it unreaped: a leader that runs and one that has
///   ended both have their group ended.
/// - Every other failure can stand behind a wait of the stop, so `stopped` reads the handle,
///   whose answer is the leader's own: a leader that runs has its group ended.
///
/// The stop's error stays the result.
///
/// # Errors
///
/// The error of the stop, or an error of kind `Other` where another waiter reaped the leader.
#[cfg(target_os = "linux")]
pub(super) fn stopped(
    child: &mut std::process::Child,
    open: &mut dyn FnMut(u32) -> io::Result<std::os::fd::OwnedFd>,
) -> io::Result<Option<ExitStatus>> {
    use crate::process::{self, GroupStopped, Held};
    let mut untouched = false;
    let mut opened = |pid: u32| {
        let opened = open(pid);
        untouched = opened.as_ref().is_err_and(|error| {
            !matches!(
                error.raw_os_error(),
                Some(libc::EMFILE | libc::ENFILE | libc::ENOMEM)
            )
        });
        opened
    };
    match process::stop_opened(child, &job_stop(), &mut opened) {
        Ok(GroupStopped::Reaped(status)) => Ok(Some(status)),
        Ok(GroupStopped::Running) => child.try_wait(),
        Ok(GroupStopped::ReapedElsewhere) => {
            Err(io::Error::other("another waiter reaped the job's leader"))
        }
        Err(error) => {
            let unreaped = if untouched {
                matches!(
                    process::held(child.id()),
                    Ok(Held::Running | Held::Ended(_))
                )
            } else {
                matches!(child.try_wait(), Ok(None))
            };
            if unreaped {
                let group = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
                // SAFETY: `killpg` takes two integers and touches no memory of the caller.
                unsafe { libc::killpg(group, libc::SIGKILL) };
                let _ = child.kill();
                let _ = observed(REAP_LIMIT, || child.try_wait());
            }
            Err(error)
        }
    }
}

#[cfg(target_os = "linux")]
fn job_stop() -> crate::process::GroupStop<'static> {
    use crate::process::{GroupStop, POLL};
    GroupStop::new(Duration::ZERO, None, Some(REAP_LIMIT), POLL).with_leader_kill()
}

/// `observed` polls `read` until it returns a status or `limit` passes. Behind the limit it
/// takes one more read, so `None` rests on a read that began at or behind the limit.
fn observed(
    limit: Duration,
    mut read: impl FnMut() -> io::Result<Option<ExitStatus>>,
) -> io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    let mut pause = Duration::from_micros(500);
    loop {
        if let Some(status) = read()? {
            return Ok(Some(status));
        }
        let elapsed = start.elapsed();
        if elapsed >= limit {
            return read();
        }
        pause = (pause * 2).min(limit - elapsed).min(POLL);
        thread::sleep(pause);
    }
}

pub(super) fn expired(
    child: &mut std::process::Child,
    limit: Duration,
    kill: impl FnOnce(&mut std::process::Child) -> io::Result<()>,
) -> Failure {
    if let Err(error) = kill(child) {
        let status = child.try_wait();
        return Failure::Signal {
            limit,
            error,
            status,
        };
    }
    match observed(REAP_LIMIT, || child.try_wait()) {
        Ok(status) => Failure::Limit { limit, status },
        Err(error) => Failure::Wait(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_still_running_at_the_reap_limit_has_no_status() {
        let mut reads = 0;
        let limit = Duration::from_millis(2);
        let at = Instant::now();
        let status = observed(limit, || {
            reads += 1;
            assert!(at.elapsed() < Duration::from_secs(1));
            Ok(None)
        });
        assert!(status.unwrap().is_none());
        assert!(at.elapsed() >= limit);
        assert!(reads >= 1);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_job_stop_bounds_the_reap_and_signals_the_leader_itself() {
        let stop = job_stop();
        assert_eq!(stop.reap(), Some(REAP_LIMIT));
        assert!(stop.kills_leader());
    }

    #[test]
    fn a_stopped_group_names_its_cause_and_where_the_stop_left_the_leader() {
        use std::os::unix::process::ExitStatusExt;

        let shown = |cause, end| Failure::Group { cause, end }.to_string();
        let limit = Cause::Limit(Duration::from_millis(1500));
        assert_eq!(
            shown(limit, Ok(Some(ExitStatus::from_raw(libc::SIGKILL)))),
            "Quint ran past 1.5 seconds; its process group was stopped"
        );
        assert_eq!(
            shown(limit, Ok(None)),
            "Quint ran past 1.5 seconds; its process group was sent SIGKILL and its leader is \
             unreaped after 10 seconds"
        );
        assert_eq!(
            shown(
                Cause::Signal(libc::SIGHUP),
                Err(io::Error::other("refused"))
            ),
            "the writer took signal 1 while Quint ran; stopping its process group failed: refused"
        );
    }

    #[test]
    fn a_status_read_behind_the_limit_is_the_result_of_the_poll() {
        use std::os::unix::process::ExitStatusExt;

        let limit = Duration::from_millis(20);
        let mut reads = 0;
        let status = observed(limit, || {
            reads += 1;
            if reads == 1 {
                thread::sleep(limit * 2);
                return Ok(None);
            }
            Ok(Some(ExitStatus::from_raw(0)))
        });
        assert!(status.unwrap().is_some_and(|status| status.success()));
        assert_eq!(reads, 2);
    }

    /// The first read of the leader begins ahead of the limit and finds it running, and the
    /// limit passes inside that read. In the first row the leader has ended by the read behind
    /// the limit, which is its own end and no stop. In the second row that read finds it
    /// running, which is the limit's stop.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_leader_that_ends_between_the_last_poll_and_the_limit_keeps_its_own_end() {
        let limit = Duration::from_millis(20);
        for (ends, cause) in [(true, None), (false, Some(Cause::Limit(limit)))] {
            let mut reads = 0;
            let watched = watched(limit, &|| None, || {
                reads += 1;
                if reads == 1 {
                    thread::sleep(limit * 2);
                    return Ok(false);
                }
                Ok(ends)
            });
            assert_eq!(watched.unwrap(), cause);
            assert_eq!(reads, 2, "one read stands behind the limit");
        }
    }

    /// A signal that the record returns at the decision outranks a leader that has ended, with
    /// either status, and a leader that runs: each row is the signal's stop.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_recorded_signal_outranks_the_leaders_end() {
        let limit = Duration::from_secs(60);
        for ended in [true, false] {
            let cause = watched(limit, &|| Some(libc::SIGINT), || Ok(ended)).unwrap();
            assert_eq!(cause, Some(Cause::Signal(libc::SIGINT)), "ended {ended}");
        }
        let failed = watched(limit, &|| None, || {
            Err(io::Error::from_raw_os_error(libc::ECHILD))
        });
        assert_eq!(failed.unwrap_err().raw_os_error(), Some(libc::ECHILD));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn one_read_takes_a_starts_permit_and_every_other_read_takes_none() {
        use std::os::fd::AsRawFd;

        let permit = permit().expect("the permit is made");
        let copy = permit.try_clone().expect("the permit is copied");
        assert!(took(copy.as_raw_fd()), "the first read takes the permit");
        assert!(!took(permit.as_raw_fd()), "a second read took the permit");
        assert!(!took(copy.as_raw_fd()), "a third read took the permit");
        assert!(!took(-1), "a failed read took a permit");
    }
}
