//! Signals and child processes.
//!
//! The handlers of SIGINT, SIGTERM and SIGHUP record the first of them in [`INTERRUPT`]; a later signal
//! changes nothing. The run reads the record between its steps and while it waits for a child, so a signal
//! that arrives while a child is being started is acted on once that child has started. A supervised child
//! leads a new session and group, starts with the three signals unblocked and each handled one at its
//! default action, and receives SIGTERM when the thread that started it ends; the run starts every child
//! from its main thread. The run catches SIGXFSZ, so a write past the soft file size limit returns
//! `EFBIG`, and every child it starts takes SIGXFSZ at its default action.

use std::ffi::{OsStr, OsString};
use std::fs::OpenOptions;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::environ::Environ;
use crate::process::captured;
pub(super) use crate::process::exit_code;
use crate::process::{
    Environment, GroupStop, GroupStopped, Interrupted, Leader, POLL, child_defaults, exec_last,
    file_size_signal_default, handled_set, leader_left_within, stop_group,
};
pub use crate::process::{INTERRUPT, Interrupt, ignore_signals, install_handlers};

use super::stop::{Fault, Stop};

impl From<Interrupted> for Stop {
    fn from(Interrupted(signal): Interrupted) -> Self {
        Self::interrupted(signal)
    }
}

/// The stop of a supervised child's group: two graces of 10 s, a reap of up to 10 s and pauses of up to
/// [`POLL`] between two reads of the leader's state.
const STOP: GroupStop<'static> = GroupStop::new(
    Duration::from_secs(10),
    None,
    Some(Duration::from_secs(10)),
    POLL,
)
.with_second_grace();

/// `started_in` starts `program` with `args` through [`crate::git::spawned`], with standard input
/// inherited and both output streams piped. The child receives the last value of each name `env`
/// holds more than once, and the start searches for `program` along the `PATH` that child receives.
pub(super) fn started_in(
    program: &OsStr,
    args: &[&OsStr],
    env: &[(OsString, OsString)],
) -> io::Result<Child> {
    let last_first: Environ = env.iter().rev().cloned().collect();
    crate::git::spawned(&last_first, program, |command| {
        command
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
}

/// `captured_in` is [`captured`] of a child of [`started_in`], whose error reads as the start's.
///
/// # Errors
///
/// The outer error is a recorded signal; the inner one a start, a read or a wait that fails.
pub(super) fn captured_in(
    program: &OsStr,
    args: &[&OsStr],
    env: &[(OsString, OsString)],
    interrupt: &Interrupt,
) -> Result<io::Result<std::process::Output>, Interrupted> {
    match started_in(program, args, env) {
        Ok(child) => captured(child, interrupt),
        Err(error) => Ok(Err(error)),
    }
}

/// `lead_new_session` makes the child started by `command` lead a new session, return each of [`SIGNALS`](crate::process::SIGNALS)
/// that has a handler and SIGXFSZ to their default actions, unblock the three and receive SIGTERM when the
/// starting thread ends. A failed `setsid`, signal-mask change or `prctl` fails the start; a child whose parent already
/// changed exits 1 before it runs the program.
fn lead_new_session(command: &mut Command) {
    // SAFETY: `getpid` takes no argument and cannot fail.
    let parent = unsafe { libc::getpid() };
    let handled = handled_set();
    // SAFETY: the hook runs in the forked child before `exec` and calls only `setsid`, then
    // `child_defaults` and `file_size_signal_default`, whose contracts state that they call only
    // async-signal-safe functions (`sigaction`, `sigprocmask` and `signal`), then `prctl`, `getppid`
    // and `_exit`, which are async-signal-safe. It reads `handled`, its own copy of an initialized set.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            child_defaults(&handled)?;
            file_size_signal_default()?;
            let (death, unused): (libc::c_ulong, libc::c_ulong) =
                (libc::SIGTERM as libc::c_ulong, 0);
            if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

/// `supervise` runs `argv` with standard input from `/dev/null`, standard output and standard error written
/// to the two files, each created new, and the environment `env`, in a new session, and returns its exit code as
/// [`exit_code`] gives it. A signal recorded in `interrupt` before the child started or while it runs
/// stops the child's group and returns the interruption. Once the leader has exited, the members of its
/// group it left behind are stopped. The run reads the leader's state while it waits and reaps the leader
/// only after the group's last signal, and the exit code is that reap's. The reap waits up to 10 s after
/// the closing SIGKILL; a leader that still runs then stays unreaped. The run passes [`INTERRUPT`].
///
/// The stop signals the group by its leader's id, which names that group alone only while the caller is
/// the child's only waiter from its start until `supervise` returns: no other code of the process waits
/// for this child or for any child, and SIGCHLD is neither ignored nor set with `SA_NOCLDWAIT`. A wait
/// elsewhere is seen only after it has reaped the leader, and the stop then sends no further signal.
///
/// # Errors
///
/// An empty `argv`, a recorded signal, or an output file, the start, the wait or a stop of the group that
/// fails; a leader that a wait outside the run reaped fails as a wait with `ECHILD`, and a leader that
/// outlives the reap's bound fails as a wait that timed out, unless a recorded signal or a failed wait
/// came first. An empty `argv` fails before either output file is opened.
pub fn supervise(
    interrupt: &Interrupt,
    argv: &[&OsStr],
    stdout: &Path,
    stderr: &Path,
    cwd: Option<&Path>,
    env: &[(OsString, OsString)],
) -> Result<i32, Stop> {
    let create = |path: &Path| {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| Stop::failed(&Fault::os(&error, Some(path.as_os_str()))))
    };
    let Some((&program, args)) = argv.split_first() else {
        let error = io::Error::new(io::ErrorKind::InvalidInput, "an empty command");
        return Err(Stop::failed(&Fault::os(&error, None)));
    };
    let (out, err) = (create(stdout)?, create(stderr)?);
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .env_clear()
        .envs(env.iter().cloned());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    lead_new_session(&mut command);
    let mut child = exec_last(&mut command, Environment::Cleared)
        .and_then(|()| command.spawn())
        .map_err(|error| Stop::failed(&Fault::os(&error, Some(program))))?;
    let recorded = || interrupt.recorded().is_some();
    let ended = interrupt.check().map_err(Stop::from).and_then(|()| {
        match leader_left_within(child.id(), Duration::MAX, POLL, &recorded) {
            Ok(Leader::Exited | Leader::Reaped) => Ok(()),
            Ok(Leader::Running) => interrupt
                .check()
                .map_err(Stop::from)
                .map(|()| unreachable!("a wait ends early only on a signal")),
            Err(error) => Err(Stop::failed(&Fault::os(&error, None))),
        }
    });
    concluded(ended, stop_group(&mut child, &STOP))
}

/// `concluded` is the result of a supervised run whose wait ended as `ended` and whose stop ended as
/// `stopped`: a failed stop first, then the wait's error, then the stop's outcome.
pub(super) fn concluded(
    ended: Result<(), Stop>,
    stopped: io::Result<GroupStopped>,
) -> Result<i32, Stop> {
    let stopped = stopped.map_err(|error| Stop::failed(&Fault::os(&error, None)))?;
    ended?;
    match stopped {
        GroupStopped::Reaped(status) => Ok(exit_code(status)),
        GroupStopped::ReapedElsewhere => {
            let error = io::Error::from_raw_os_error(libc::ECHILD);
            Err(Stop::failed(&Fault::os(&error, None)))
        }
        GroupStopped::Running => {
            let error = io::Error::new(io::ErrorKind::TimedOut, "the child outlived its stop");
            Err(Stop::failed(&Fault::os(&error, None)))
        }
    }
}
