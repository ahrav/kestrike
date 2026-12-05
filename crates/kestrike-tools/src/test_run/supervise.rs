use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::{REJECTED, Stop};
use crate::environ::{self, Environ};
use crate::process::{self, Environment, GroupStop, GroupStopped, Interrupt, POLL};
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
/// grace of up to [`GRACE`], then a final SIGKILL, reaps the leader with no bound and returns its status.
///
/// The caller must remain the child's sole waiter until `supervise` returns and use `SIG_DFL` or a
/// handler for SIGCHLD with `SA_NOCLDWAIT` clear. The leader's PID then identifies its group throughout
/// shutdown. The caller's process must be permitted to signal the child and every member of its group.
/// Where the kernel refuses the group's signal or the leader's own SIGKILL, as for a leader under
/// another user ID, the stop returns the first error as a fault. If cleanup cannot send SIGKILL
/// directly to the leader, it calls `try_wait` once, which can reap an exited leader. A group member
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
/// state, a failed stop and a leader that another waiter reaped are faults.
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
    let stop = &mut process::stop_group;
    supervised_with(interrupt, argv, stdout, stderr, cwd, environ, held, stop)
}

/// [`supervised`] calls `supervised_with` with [`process::stop_group`]. For a started child,
/// `supervised_with` calls `stop_group` once, after the wait for the leader's exit returns, and
/// drops the `Child` handle after `stop_group` returns. `stop_group` must stop the child's group,
/// reap the child and return its status as [`GroupStopped::Reaped`]; every other result is a fault.
#[expect(
    clippy::too_many_arguments,
    reason = "the arguments of `supervised` and its stop"
)]
fn supervised_with(
    interrupt: &Interrupt,
    argv: &[OsString],
    stdout: &Path,
    stderr: &Path,
    cwd: Option<&Path>,
    environ: &Environ,
    held: &mut dyn FnMut(&Child),
    stop_group: &mut dyn FnMut(&mut Child, &GroupStop<'_>) -> io::Result<GroupStopped>,
) -> Result<Supervised, Stop> {
    let mut child = match start_leader(argv, stdout, stderr, cwd, environ)? {
        Ok(child) => child,
        Err(error) => return Ok(Supervised::Unstarted(error)),
    };
    // A successful `start_leader` call guarantees that `argv.first()` holds the program name.
    let program = argv.first().map(OsString::as_os_str).unwrap_or_default();
    held(&child);
    let ended = || interrupt.recorded().is_some();
    let waited = process::leader_left_by(child.id(), None, POLL, &ended);
    let stop = GroupStop::new(GRACE, None, None, POLL).with_second_grace();
    let failed = |error: &dyn std::fmt::Display| {
        Stop::Fault(text!(
            "supervise: the group of ",
            program,
            " cannot be stopped: ",
            error.to_string()
        ))
    };
    let status = match stop_group(&mut child, &stop) {
        Ok(GroupStopped::Reaped(status)) => status,
        Ok(GroupStopped::ReapedElsewhere) => {
            return Err(failed(&"another waiter reaped its leader"));
        }
        Ok(GroupStopped::Running) => return Err(failed(&"its leader outlived the stop")),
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
    Ok(Supervised::Exited(process::exit_code(status)))
}

/// `start_leader` truncates `stdout`, then `stderr`, and starts `argv` in `cwd` as the leader of a new
/// session, with inherited stdin, output redirected to the two files and exactly `environ` as its
/// environment: one entry a name, each with its first value. It returns the started child unwaited,
/// or `Ok(Err(error))` where the spawn fails, [`process::exec_last`] refuses the command or an
/// environment name holds `=` after its first byte, with both files truncated and no child started.
///
/// `start_leader` calls [`process::exec_last`] behind its session hook, directly ahead of the spawn.
/// On every C library but musl that call registers the crate's last hook, and the child then
/// searches a program named without a `/` along the `PATH` of `environ`, or along the C library's
/// default path where `environ` holds none, and reads a relative entry against `cwd`. A file the
/// kernel refuses with `ENOEXEC`, as it refuses an executable text file with no `#!` line, ends the
/// search and fails the spawn with `Exec format error`. A program with a `#!` line that the search
/// finds gets as its script operand the candidate the search tried: a relative path for a relative
/// entry, the name alone for an empty entry and, for an entry that ends in a `/`, that entry, a
/// second `/` and the name, as `/a//name` for the entry `/a/`. The second `/` counts toward the
/// kernel's bound on a path's length, `PATH_MAX`: a candidate that fits the bound only without
/// that `/` ends the search at that candidate and fails the spawn with
/// `ENAMETOOLONG`. On every C library but musl, [`process::exec_last`] also refuses, before the
/// spawn, a NUL byte in a variable's name or value and a searched program of more than `NAME_MAX`
/// bytes. Under musl, whose `execvp` starts no shell, the call registers no hook: the standard
/// library starts the program with musl's search, a file the kernel refuses with `ENOEXEC` fails
/// the spawn there as well, and a NUL byte and an over-long name are errors of the standard
/// library's own start. On each C library such an error comes back as `Ok(Err(error))`.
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
    session(&mut command);
    if let Err(error) = process::exec_last(&mut command, Environment::Cleared) {
        return Ok(Err(error));
    }
    Ok(command.spawn())
}

fn truncated(path: &Path) -> Result<File, Stop> {
    File::create(path).map_err(|error| {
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

/// `session` makes the child lead its own session, sets each of SIGINT, SIGTERM and SIGHUP that has a
/// handler to its default action, keeps an ignored one ignored, unblocks the three, and sets SIGXFSZ to
/// its default action.
fn session(command: &mut Command) {
    let handled = process::handled_set();
    // SAFETY: the hook runs in the forked child before `exec` and calls `setsid`, `child_defaults` and
    // `file_size_signal_default`, which their contracts state are async-signal-safe; the error path
    // reads `errno` alone. The closure owns its initialized `handled` set.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            process::child_defaults(&handled)?;
            process::file_size_signal_default()
        });
    }
}

#[cfg(test)]
#[path = "supervise_tests.rs"]
mod tests;
