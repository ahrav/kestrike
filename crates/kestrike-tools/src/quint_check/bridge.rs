//! Each Quint run starts `python3 quint/check.py` once. The script inherits the run's streams and
//! determines the output directory. On normal completion, the run returns the script's exit code.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Child, Command};
use std::time::Duration;

use crate::process::{
    Environment, INTERRUPT, exec_last, exit_code, exited_within, install_handlers,
    refuse_ignored_sigchld, session,
};

/// The script, as a path below the checkout's top.
const SCRIPT: &str = "quint/check.py";

// `run` starts the script for every case, so it requires an empty `RUN_TABLE`.
const _: () = assert!(
    super::RUN_TABLE.is_empty(),
    "a family of the run table runs through run_case, which the bridge does not call"
);

/// `run` starts `python3 <top>/quint/check.py` with `args`, in this process's working directory and
/// environment and with its three streams, as the leader of a new session, and returns the child's
/// exit code, or 128 plus the number of the signal that ended it. The first of SIGINT, SIGTERM and
/// SIGHUP that reaches this process goes to the child's process group while `run` holds the child
/// unreaped, and `run` then waits for the child indefinitely. If startup, handler installation,
/// signal delivery or waiting fails, `run` writes one line to standard error and returns 2.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    started(top, args).unwrap_or_else(|error| {
        let _ = writeln!(io::stderr(), "quint-check: error: {error}");
        2
    })
}

fn started(top: &Path, args: &[OsString]) -> Result<u8, String> {
    refuse_ignored_sigchld()?;
    install_handlers().map_err(|error| format!("the signal handlers: {error}"))?;
    let mut command = Command::new("python3");
    command.arg(top.join(SCRIPT)).args(args);
    session(&mut command);
    let start = |error: io::Error| format!("python3 cannot be started: {error}");
    exec_last(&mut command, Environment::Inherited).map_err(start)?;
    let mut child = command.spawn().map_err(start)?;
    let status = match exited_within(&mut child, Duration::MAX, Some(&INTERRUPT)) {
        Ok(Some(status)) => status,
        Ok(None) => {
            let signal = INTERRUPT.recorded().unwrap_or(libc::SIGTERM);
            let sent = group_signal(&child, signal);
            let ended = child
                .wait()
                .map_err(|error| format!("the wait for python3: {error}"))?;
            sent?;
            ended
        }
        Err(error) => {
            let _ = group_signal(&child, libc::SIGKILL);
            let _ = child.wait();
            return Err(format!("the wait for python3: {error}"));
        }
    };
    let code = exit_code(status);
    Ok(u8::try_from(if code < 0 { 128 - code } else { code }).unwrap_or(u8::MAX))
}

/// `group_signal` sends `signal` to the process group that `child` leads. The caller holds `child`
/// unreaped, so its id still names that group.
fn group_signal(child: &Child, signal: i32) -> Result<(), String> {
    let group = libc::pid_t::try_from(child.id()).map_err(|error| error.to_string())?;
    // SAFETY: `kill` takes two integers and touches no memory of the caller.
    if unsafe { libc::kill(-group, signal) } != 0 {
        return Err(format!(
            "signal {signal} cannot be sent to python3: {}",
            io::Error::last_os_error()
        ));
    }
    Ok(())
}
