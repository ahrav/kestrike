use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::{REJECTED, Stop};
use crate::environ::{self, Environ};
use crate::process::{self, Environment, GroupStop, GroupStopped, Interrupt, Leader, POLL};
use crate::text::text;

/// Each group-stop grace period starts when `stop_group` sends the corresponding signal and uses the
/// monotonic clock.
const GRACE: Duration = Duration::from_secs(10);

#[derive(Debug)]
pub enum Supervised {
    /// The child's exit status, or the negated number of the signal that ended it.
    Exited(i32),
    Unstarted(io::Error),
}

/// `supervise` truncates `stdout`, then `stderr`, starts `argv` in `cwd` as the leader of a new session
/// with inherited stdin, output redirected to `stdout` and `stderr`, and exactly `environ` as its
/// environment, and waits indefinitely for the leader to exit without reaping it. It then stops the
/// remaining group members via [`process::stop_group`] with SIGTERM, then SIGKILL, each followed by a
/// grace of up to [`GRACE`], then a final SIGKILL, reaps the leader within a further grace of the same
/// length and returns its status.
///
/// The caller must remain the child's sole waiter until `supervise` returns and use `SIG_DFL` or a
/// handler for SIGCHLD with `SA_NOCLDWAIT` clear. The leader's PID then identifies its group throughout
/// shutdown. The caller's process must be permitted to signal the child and every member of its group.
/// Where the kernel refuses the group's signal or the leader's own SIGKILL, as for a leader under
/// another user ID, the stop returns the first error as a fault. The leader's own SIGKILL goes
/// through a process descriptor that [`process::stop_group`] opens on the leader's PID at its
/// entry. Where that open fails with an error other than `EMFILE`, `ENFILE` or `ENOMEM`, the stop
/// returns before signaling the group and its fault leaves the group running; where the open fails
/// with one of the three, the stop requests SIGKILL for the group by the leader's PID, or
/// withholds it where the kernel answers that the PID names no child of this process, and its
/// fault says which. If cleanup's SIGKILL to the leader returns `ESRCH`, cleanup ends with no
/// wait; after another error, [`process::stop_group`] calls `try_wait` once to reap the leader if
/// it has exited. A group member
/// the caller lacks permission to signal can outlive the call.
///
/// A spawn that fails, or an environment name that holds `=` after its first byte, gives
/// `Ok(Supervised::Unstarted(error))` with both files truncated and no child started. A program the
/// kernel refuses with `ENOEXEC`, as it refuses an executable text file with no `#!` line, is such a
/// failed spawn: `Exec format error`.
///
/// # Errors
///
/// If `supervise` cannot open `stdout` or `stderr`, it returns `the artifact directory refused <path>:
/// <error>` with code [`REJECTED`] before spawning a child. If `supervise` finds a signal in `interrupt`
/// after acquiring the child, on any wait iteration, or after stopping the group, it returns the refusal
/// `interrupted by signal <n>`. An empty `argv`, an ignored SIGCHLD, a failed read of the leader's
/// state, a failed stop, a leader that outlives the reap's bound while `interrupt` holds no signal
/// and a leader that another waiter reaped are faults.
pub fn supervise(
    interrupt: &Interrupt,
    argv: &[OsString],
    stdout: &Path,
    stderr: &Path,
    cwd: Option<&Path>,
    environ: &Environ,
) -> Result<Supervised, Stop> {
    supervised(interrupt, argv, stdout, stderr, cwd, environ, &mut |_| ())
}

/// `supervised` behaves like [`supervise()`] but calls `held(&child)` immediately after a successful
/// spawn.
pub(crate) fn supervised(
    interrupt: &Interrupt,
    argv: &[OsString],
    stdout: &Path,
    stderr: &Path,
    cwd: Option<&Path>,
    environ: &Environ,
    held: &mut dyn FnMut(&Child),
) -> Result<Supervised, Stop> {
    match timed(interrupt, argv, stdout, stderr, cwd, environ, None, held)? {
        Timed::Within(supervised) => Ok(supervised),
        Timed::Expired => unreachable!("timed reports expiry only under a limit"),
    }
}

/// The outcome of [`timed`]. `Within` holds what [`supervised`] would return; a wait whose read of the
/// leader's state behind the limit finds it ended gives `Within` whatever the clock reads by then.
#[derive(Debug)]
pub(crate) enum Timed {
    Within(Supervised),
    /// The wait reached its limit and a read of the leader's state behind the limit found it running;
    /// `timed` then stopped the group and reaped the leader, or left unreaped a leader that outlived
    /// the stop's reap.
    Expired,
}

/// `timed` behaves like [`supervised`] with the wait for the leader's exit bounded by `limit`, counted
/// on the monotonic clock from the reading taken once the spawn returns the child. `None`, or a limit
/// the clock cannot add to that reading, leaves the wait unbounded.
///
/// # Errors
///
/// As [`supervise()`]: the stop's fault, a failed read of the leader's state and a recorded signal each
/// come ahead of [`Timed::Expired`], save that a leader that outlives the stop's reap behind an expired
/// wait gives [`Timed::Expired`] where `interrupt` holds no signal.
#[allow(clippy::too_many_arguments)]
pub(crate) fn timed(
    interrupt: &Interrupt,
    argv: &[OsString],
    stdout: &Path,
    stderr: &Path,
    cwd: Option<&Path>,
    environ: &Environ,
    limit: Option<Duration>,
    held: &mut dyn FnMut(&Child),
) -> Result<Timed, Stop> {
    timed_with(
        interrupt,
        argv,
        stdout,
        stderr,
        cwd,
        environ,
        limit,
        held,
        &mut process::leader,
        &mut process::stop_group,
    )
}

/// `timed_with` is [`timed`] with `reread` as the read of the leader's state that follows a bounded
/// wait whose last read found the leader running, and `halt` as the stop of the leader's group.
///
/// The stop bounds the reap behind its closing SIGKILL at [`GRACE`]. Where `halt` returns
/// `GroupStopped::Running`, the leader stays unreaped, and `timed_with` returns the interruption
/// where `interrupt` records a signal, else [`Timed::Expired`] for an expired wait.
#[allow(clippy::too_many_arguments)]
fn timed_with(
    interrupt: &Interrupt,
    argv: &[OsString],
    stdout: &Path,
    stderr: &Path,
    cwd: Option<&Path>,
    environ: &Environ,
    limit: Option<Duration>,
    held: &mut dyn FnMut(&Child),
    reread: &mut dyn FnMut(u32) -> io::Result<Leader>,
    halt: &mut dyn FnMut(&mut Child, &GroupStop<'_>) -> io::Result<GroupStopped>,
) -> Result<Timed, Stop> {
    let mut child = match start_leader(argv, stdout, stderr, cwd, environ)? {
        Ok(child) => child,
        Err(error) => return Ok(Timed::Within(Supervised::Unstarted(error))),
    };
    let cutoff = limit.and_then(|limit| Instant::now().checked_add(limit));
    // A successful `start_leader` call guarantees that `argv.first()` holds the program name.
    let program = argv.first().map(OsString::as_os_str).unwrap_or_default();
    held(&child);
    let ended = || interrupt.recorded().is_some();
    let mut waited = process::leader_left_by(child.id(), cutoff, POLL, &ended);
    // The wait's last read can come ahead of the cutoff; a leader that exits between that read and
    // the cutoff is an exit, so expiry rests on a read taken once the wait has returned.
    if cutoff.is_some() && matches!(waited, Ok(Leader::Running)) && !ended() {
        waited = reread(child.id());
    }
    let expired = cutoff.is_some() && matches!(waited, Ok(Leader::Running));
    let stop = GroupStop::new(GRACE, None, Some(GRACE), POLL)
        .with_second_grace()
        .with_leader_kill();
    let stopped = halt(&mut child, &stop);
    concluded(interrupt, program, waited, stopped, expired)
}

/// `concluded` returns the first applicable outcome of a supervised run. A leader that `stopped`
/// reports running gives the signal recorded in `interrupt`, else [`Timed::Expired`] where
/// `expired` holds, else the fault that the leader outlived the stop. Otherwise the outcome is a
/// group-stop fault from `stopped`; then a failed read of the leader's state in `waited`; then a
/// signal recorded in `interrupt`; then [`Timed::Expired`] where `expired` holds; then the exit
/// code of the status that `stopped` carries. `program` is the command's name in both faults.
fn concluded(
    interrupt: &Interrupt,
    program: &OsStr,
    waited: io::Result<Leader>,
    stopped: io::Result<GroupStopped>,
    expired: bool,
) -> Result<Timed, Stop> {
    let failed = |error: &dyn std::fmt::Display| {
        Stop::Fault(text!(
            "supervise: the group of ",
            program,
            " cannot be stopped: ",
            error.to_string()
        ))
    };
    let status = match stopped {
        Ok(GroupStopped::Reaped(status)) => status,
        Ok(GroupStopped::ReapedElsewhere) => {
            return Err(failed(&"another waiter reaped its leader"));
        }
        Ok(GroupStopped::Running) => {
            if let Some(signal) = interrupt.recorded() {
                return Err(Stop::interrupted(signal));
            }
            if expired {
                return Ok(Timed::Expired);
            }
            return Err(failed(&"its leader outlived the stop"));
        }
        Err(error) => return Err(failed(&error)),
    };
    waited.map_err(|error| {
        Stop::Fault(text!(
            "supervise: the state of the leader ",
            program,
            " cannot be read: ",
            error.to_string()
        ))
    })?;
    if let Some(signal) = interrupt.recorded() {
        return Err(Stop::interrupted(signal));
    }
    Ok(if expired {
        Timed::Expired
    } else {
        Timed::Within(Supervised::Exited(process::exit_code(status)))
    })
}

/// `start_leader` truncates `stdout`, then `stderr`, and starts `argv` in `cwd` as the leader of a new
/// session, with inherited stdin, output redirected to the two files and exactly `environ` as its
/// environment: one entry a name, each with its first value. It returns the started child unwaited,
/// or `Ok(Err(error))` where the spawn fails, [`process::exec_last`] refuses the command or an
/// environment name holds `=` after its first byte, with both files truncated and no child started.
///
/// `start_leader` calls [`process::exec_last`] behind its session hook, directly ahead of the spawn.
/// That call registers the crate's last hook, and the child then
/// searches a program named without a `/` along the `PATH` of `environ`, or along the C library's
/// default path where `environ` holds none, and reads a relative entry against `cwd`. A file the
/// kernel refuses with `ENOEXEC`, as it refuses an executable text file with no `#!` line, ends the
/// search and fails the spawn with `Exec format error`. A program with a `#!` line that the search
/// finds gets as its script operand the candidate the search tried: a relative path for a relative
/// entry, `./` and the name for an empty entry and, for an entry that ends in a `/`, that entry
/// and the name with no second `/`, as `/a/name` for the entry `/a/`.
/// [`process::exec_last`] also refuses, before the
/// spawn, a NUL byte in a variable's name or value, a searched program of more than `NAME_MAX`
/// bytes and a `PATH` entry of `PATH_MAX` bytes or more ahead of the last. Such an error comes back as `Ok(Err(error))`.
///
/// The child's PID names its process group while the caller holds the child unreaped. A caller that
/// signals that group must be permitted to signal the child and every member of its group, and must
/// remain the child's sole waiter with `SIG_DFL` or a handler for SIGCHLD and `SA_NOCLDWAIT` clear.
///
/// # Errors
///
/// `the artifact directory refused <path>: <error>` with code [`REJECTED`] where `stdout` or `stderr`
/// cannot be opened; an empty `argv` and an ignored SIGCHLD are faults whose sentences open with
/// `supervise: `.
pub(crate) fn start_leader(
    argv: &[OsString],
    stdout: &Path,
    stderr: &Path,
    cwd: Option<&Path>,
    environ: &Environ,
) -> Result<io::Result<Child>, Stop> {
    let out = truncated(stdout)?;
    let err = truncated(stderr)?;
    start_leader_on(argv, out, err, cwd, environ)
}

/// [`start_leader`] behind its two truncations: `out` and `err` are the files [`truncated`] made
/// of the two paths, in that order. A caller that keeps a duplicate of each holds the files the
/// child writes, whatever stands at their names later.
pub(crate) fn start_leader_on(
    argv: &[OsString],
    out: File,
    err: File,
    cwd: Option<&Path>,
    environ: &Environ,
) -> Result<io::Result<Child>, Stop> {
    start_session(argv, out, err, cwd, environ, |_| ())
}

/// The child ownership and SIGCHLD conditions of [`start_leader`] apply.
pub(crate) fn start_with_files(
    argv: &[OsString],
    out: File,
    err: File,
    cwd: Option<&Path>,
    environ: &Environ,
) -> Result<io::Result<Child>, Stop> {
    start_session(
        argv,
        out,
        err,
        cwd,
        environ,
        crate::bounded_start::closed_above_2,
    )
}

fn start_session(
    argv: &[OsString],
    out: File,
    err: File,
    cwd: Option<&Path>,
    environ: &Environ,
    additional_hook: impl FnOnce(&mut Command),
) -> Result<io::Result<Child>, Stop> {
    let Some((program, args)) = argv.split_first() else {
        return Err(Stop::Fault(text!(
            "supervise: the command names no program"
        )));
    };
    process::refuse_ignored_sigchld()
        .map_err(|reason| Stop::Fault(text!("supervise: ", reason)))?;
    if let Err(error) = environ::check(environ) {
        return Ok(Err(error));
    }
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::inherit())
        .stdout(out)
        .stderr(err)
        .env_clear();
    environ::give(&mut command, environ);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    process::session(&mut command);
    additional_hook(&mut command);
    if let Err(error) = process::exec_last(&mut command, Environment::Cleared) {
        return Ok(Err(error));
    }
    Ok(command.spawn())
}

/// `truncated` makes the file at `path`, or truncates the regular file that stands there, and
/// opens it for writing, through [`output`]: the open waits for no reader of a FIFO and gives a
/// regular file alone. It follows no link at the name, but for the one path that [`output`]
/// follows: `/proc/self/fd/<number>`, the path of a descriptor that this process holds.
///
/// # Errors
///
/// `the artifact directory refused <path>: <error>` with code [`REJECTED`] where the open fails
/// or the entry at `path` is no regular file.
pub(crate) fn truncated(path: &Path) -> Result<File, Stop> {
    output(path).map_err(|error| {
        Stop::refused(
            REJECTED,
            text!(
                "the artifact directory refused ",
                path,
                ": ",
                error.to_string()
            ),
        )
    })
}

/// The open of a file that a run writes under a name it composes, in a directory the run or its
/// caller made for it: an output of a step, a transcript of a case, the run's record. The file
/// is made with mode 0666 under the umask where no entry stands at `path`, and a regular file
/// that stands there is truncated, as `File::create` does both.
///
/// The open holds the rule of the crate's opener for an open that writes. `O_NONBLOCK`: a FIFO
/// with no reader at the name fails the open at once with `ENXIO`, where a plain open waits for
/// a reader. `O_NOFOLLOW`: a link at the name fails it with `ELOOP`, where a plain open
/// truncates the file the link names; the function takes its caller's path, and each command of
/// the crate that reaches it hands in a name it composed in a directory the run made, or, as
/// the row judge does, the path of its own descriptor of a file it made, so in such a run a
/// link at a name was put there behind the directory's making. The public `supervise` and a
/// `Start` of the lane's supervision pass on the paths they were given.
///
/// One path is opened with no `O_NOFOLLOW`: `/proc/self/fd/<number>`, the path of one of the
/// descriptors this process holds, by [`own_descriptor`]. It is the kernel's link to the file
/// that descriptor names, and a caller that made a file itself hands it in so that no name can be
/// put in the file's place. The open follows that one link and holds what it opens to a regular
/// file, as for every path. The rule gives up the refusal of a link for that spelling alone: it
/// takes `/proc` for the kernel's own, whose listing of this process's descriptors holds the
/// descriptors this process holds, whether it opened, inherited or received them, and no entry
/// that a write into a run's directory puts there. [`own_descriptor`] reads the spelling and no
/// descriptor, so the caller answers for what its descriptor names. Every other spelling of a
/// descriptor's path, `/dev/fd/<number>` and `/proc/<pid>/fd/<number>` among them, keeps
/// `O_NOFOLLOW` on its last component: it is a link at a name and refused as one.
///
/// `O_NOCTTY`: a terminal at the name does not become the controlling terminal. The opened
/// descriptor decides what stands at the name: a FIFO with a reader and a device are refused.
/// A socket at the name fails the open itself, with or without the flags.
/// `O_NONBLOCK` stays set on the open file description, which a child that gets the file as its
/// standard output or error inherits; the descriptor names a regular file then, which reads and
/// writes the same with the flag. An open with `O_NONBLOCK` fails at once with `EWOULDBLOCK`
/// where another process holds a lease on the file, where a plain open waits for the lease's
/// holder.
///
/// The flags end those two waits, for a FIFO's other end and for a lease's holder. They set no
/// deadline on a filesystem's or a device driver's own open, which this open waits out as any
/// open does, and what stands at the name is read from the descriptor, behind the open.
///
/// # Errors
///
/// The open's error, the error of the opened descriptor's status, and an error whose text is
/// `the entry is no regular file` for a descriptor that names none.
pub(super) fn output(path: &Path) -> io::Result<File> {
    let links = if own_descriptor(path) {
        0
    } else {
        libc::O_NOFOLLOW
    };
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .custom_flags(links | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(io::Error::other("the entry is no regular file"))
    }
}

/// Whether `path` is `/proc/self/fd/<number>` with a number of decimal digits alone: the path
/// of one of the descriptors this process holds, as the kernel's listing of them spells it. The
/// function reads the spelling and no descriptor: it does not ask whether the number is open.
fn own_descriptor(path: &Path) -> bool {
    let number = path.as_os_str().as_bytes().strip_prefix(b"/proc/self/fd/");
    number.is_some_and(|number| !number.is_empty() && number.iter().all(u8::is_ascii_digit))
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
