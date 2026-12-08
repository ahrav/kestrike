//! The child a plant run starts beside Git: a command with its output in two new log files.
//!
//! The run resolves each child's name through the supplied `PATH` and passes the supplied environment
//! unchanged. In each child it resets SIGINT, SIGTERM and SIGHUP from a handler to their default action,
//! keeping one that is ignored, but for SIGINT and SIGTERM in a child that leads a session of its own,
//! unblocks the three, and sets SIGXFSZ to its default action. A logged
//! command inherits standard input. The run reads the signal record before it starts a logged command
//! and while it waits for one. If the signal record changes during startup, the run acts on the signal
//! once it holds the child's handle.
//! When the signal record changes while a logged command is running, the run uses the child's handle to
//! send SIGTERM to that child alone and waits indefinitely for the child to exit.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Read, Seek};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use super::ending::{Halt, Stopped};
use super::files::strerror;
use super::verdict::NoVerdict;
use crate::environ::Environ;
use crate::process::{
    Environment, Interrupt, child_defaults, exec_last, exit_code, exited_within,
    file_size_signal_default, handled_set,
};
use crate::text::{newlines, text};

/// `defaults` makes the child reset each handled signal that has a handler to its default action,
/// unblock the three and set SIGXFSZ to its default action, whatever `session` is. When `session` is
/// true, the child also starts the program as a new session leader with SIGINT and SIGTERM at their
/// default actions, even where the run inherited them as ignored: no signal to the run's group reaches
/// such a child, so the SIGTERM of [`terminate`] is its one stop, and a program that installs its
/// handlers of the two only where they are not ignored then installs both and starts its own children
/// with the two at their defaults.
fn defaults(command: &mut Command, session: bool) {
    let handled = handled_set();
    // SAFETY: the hook runs in the forked child before `exec` and calls only `setsid` and `signal`,
    // then `child_defaults` and `file_size_signal_default`, whose contracts state that they call only
    // async-signal-safe functions (`sigaction`, `sigprocmask` and `signal`); the error path reads
    // `errno` alone. The closure owns its initialized `handled` set.
    unsafe {
        command.pre_exec(move || {
            if session && libc::setsid() == -1 {
                return Err(io::Error::last_os_error());
            }
            if session {
                for signal in [libc::SIGINT, libc::SIGTERM] {
                    if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                        return Err(io::Error::last_os_error());
                    }
                }
            }
            child_defaults(&handled)?;
            file_size_signal_default()
        });
    }
}

/// `terminate` sends SIGTERM to the child, which is held unreaped, and waits for it with no limit.
///
/// # Errors
///
/// The signal cannot be sent, which leaves the child unwaited, or the wait fails.
fn terminate(child: &mut Child) -> Result<(), Halt> {
    let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    let failed =
        |error: io::Error| Halt::Failed(text!("a child cannot be stopped: ", strerror(&error)));
    // SAFETY: `kill` takes two integers and touches no memory of the caller.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err(failed(io::Error::last_os_error()));
    }
    child.wait().map(drop).map_err(failed)
}

/// A command the run starts with its output in two log files.
pub struct Logged<'a> {
    /// The logs' path without `.out` and `.err`.
    pub log: &'a Path,
    pub argv: &'a [OsString],
    /// The command's name in a reason.
    pub what: &'a str,
    pub cwd: Option<&'a Path>,
    pub env: &'a Environ,
    /// Whether the child leads a session of its own, so a signal to the run's process group reaches it
    /// through the run alone. Such a child starts with SIGINT and SIGTERM at their default actions
    /// where the run inherited them as ignored; a child without a session of its own keeps an inherited
    /// ignore of SIGINT, SIGTERM and SIGHUP.
    pub session: bool,
    /// The work directory, from which a reason names the logs.
    pub work: &'a Path,
}

/// `suffixed` is `log` with `suffix` after its last component's name.
pub(super) fn suffixed(log: &Path, suffix: &str) -> PathBuf {
    let mut name = log.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn did_not_run(what: &str, error: &io::Error) -> Stopped {
    Stopped::NoVerdict(NoVerdict::plain(text!(
        "`",
        what,
        "` did not run: ",
        strerror(error)
    )))
}

/// `logged` runs the command with its standard output in `LOG.out` and its error output in `LOG.err`.
/// It creates each log exclusively and returns the child's exit code or the negated terminating signal
/// number, with the child's standard output as UTF-8 text, `\r\n` and `\r` read as `\n`.
/// The output is the log as it stands when `logged` reads it, from its start to its end, through the
/// open file description the child was given: the read returns what any holder of that description
/// or of the log's name wrote, and leaves the description's offset, which a descendant can share, at
/// the end of what it read.
/// SIGTERM goes to the child by its process id, which is sound only while `logged` holds the child
/// unreaped and is its one waiter: no other code of the process waits for any child, and SIGCHLD is
/// neither ignored nor set with `SA_NOCLDWAIT`.
///
/// # Errors
///
/// `Stopped::NoVerdict`: an empty `argv`, before either log is created; a log that cannot be created;
/// a child that cannot be started or waited for; standard output that is no UTF-8. A wait that fails
/// leaves the child as it stands, since its state is unknown.
///
/// `Stopped::Halt`: `Halt::Interrupted` for a signal recorded at the check just before the spawn, when
/// both logs exist and no child has started, or for one recorded while the child runs, once SIGTERM
/// has gone to the child and the child has exited; `Halt::Failed` when that SIGTERM cannot be sent or
/// the wait after it fails.
pub fn logged(started: &Logged<'_>, interrupt: &Interrupt) -> Result<(i32, String), Stopped> {
    let what = started.what;
    let Some((program, args)) = started.argv.split_first() else {
        let error = io::Error::new(io::ErrorKind::InvalidInput, "the command names no program");
        return Err(did_not_run(what, &error));
    };
    let create = |suffix| {
        OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(suffixed(started.log, suffix))
    };
    let mut out = create(".out").map_err(|error| did_not_run(what, &error))?;
    let err = create(".err").map_err(|error| did_not_run(what, &error))?;
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(started.env.iter().cloned())
        .stdin(Stdio::inherit())
        .stdout(out.try_clone().map_err(|error| did_not_run(what, &error))?)
        .stderr(err);
    if let Some(cwd) = started.cwd {
        command.current_dir(cwd);
    }
    defaults(&mut command, started.session);
    interrupt.check()?;
    let mut child = exec_last(&mut command, Environment::Cleared)
        .and_then(|()| command.spawn())
        .map_err(|error| did_not_run(what, &error))?;
    let status = match exited_within(&mut child, Duration::MAX, Some(interrupt)) {
        Ok(Some(status)) => status,
        Ok(None) => {
            terminate(&mut child)?;
            interrupt.check()?;
            unreachable!("a wait ends early only on a recorded signal");
        }
        Err(error) => return Err(did_not_run(what, &error)),
    };
    let code = exit_code(status);
    let mut bytes = Vec::new();
    out.rewind()
        .and_then(|()| out.read_to_end(&mut bytes))
        .map_err(|error| did_not_run(what, &error))?;
    match String::from_utf8(bytes) {
        Ok(read) => Ok((code, newlines(read))),
        Err(error) => {
            let log = started
                .log
                .strip_prefix(started.work)
                .unwrap_or(started.log);
            Err(Stopped::NoVerdict(NoVerdict::plain(text!(
                "`",
                what,
                "` exited ",
                code,
                " and printed no UTF-8 text (",
                error.utf8_error().to_string(),
                "); its output is in ",
                log,
                ".out"
            ))))
        }
    }
}

#[cfg(test)]
#[path = "child_tests.rs"]
mod tests;
