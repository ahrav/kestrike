use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::net::{TcpListener, UdpSocket};
use std::path::Path;
use std::process::Child;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::process::{self, GroupStop, GroupStopped, Interrupt, Leader, POLL};
use crate::python;
use crate::shell;
use crate::test_run::{Stop, start_opened};
use crate::text::Text;

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bounded {
    /// The leader's status as `python::returncode` gives it.
    Exited(i32),
    /// The caller reads this end as the status 124.
    Expired,
    /// The recorded signal's number, to which the caller adds 128.
    Signalled(i32),
}

/// When `run_bounded` reads `Leader::Exited` with `interrupt` clear, it reaps the leader and
/// returns `Bounded::Exited`. If the leader still runs at the read behind the cutoff or `interrupt`
/// holds a signal, `run_bounded` stops the group with `grace` through [`process::stop_group`]. If
/// `interrupt` already holds a signal at entry, `run_bounded` returns `Bounded::Signalled` before
/// starting a child.
///
/// # Errors
///
/// `run_bounded` returns a sentence if the start fails or is refused, the leader's state check
/// fails, the stop fails, or the leader was reaped elsewhere or outlived the stop.
pub(crate) fn run_bounded(
    argv: &[OsString],
    cwd: &Path,
    environ: &Environ,
    log: &File,
    deadline: Duration,
    grace: Duration,
    interrupt: &Interrupt,
) -> Result<Bounded, String> {
    bounded(
        argv,
        cwd,
        environ,
        log,
        (deadline, grace),
        interrupt,
        &mut |_| (),
    )
}

/// `bounded` is [`run_bounded`] with `started(&child)` called directly behind the spawn's return,
/// ahead of the clock's reading.
fn bounded(
    argv: &[OsString],
    cwd: &Path,
    environ: &Environ,
    log: &File,
    (deadline, grace): (Duration, Duration),
    interrupt: &Interrupt,
    started: &mut dyn FnMut(&Child),
) -> Result<Bounded, String> {
    if let Some(signal) = interrupt.recorded() {
        return Ok(Bounded::Signalled(signal));
    }
    let program = argv.first().map_or_else(OsString::new, Clone::clone);
    let unstarted = |error: &dyn std::fmt::Display| {
        format!(
            "{} cannot be started: {error}",
            Path::new(&program).display()
        )
    };
    let streams = log.try_clone().and_then(|out| Ok((out, log.try_clone()?)));
    let (out, err) = streams.map_err(|error| unstarted(&error))?;
    let mut child = match start_opened(argv, out, err, Some(cwd), environ) {
        Ok(Ok(child)) => child,
        Ok(Err(error)) => return Err(unstarted(&error)),
        Err(Stop::Fault(reason) | Stop::Refused { reason, .. }) => return Err(unstarted(&reason)),
    };
    started(&child);
    let cutoff = Instant::now().checked_add(deadline);
    let ended = || interrupt.recorded().is_some();
    let mut waited = process::leader_left_by(child.id(), cutoff, POLL, &ended);
    // The wait's last read can precede the cutoff, so expiry rests on one more read behind it.
    if matches!(waited, Ok(Leader::Running)) && !ended() {
        waited = process::leader(child.id());
    }
    let signal = interrupt.recorded();
    if matches!(waited, Ok(Leader::Exited)) && signal.is_none() {
        let status = child.wait().map_err(|error| reaped(&program, &error))?;
        return Ok(Bounded::Exited(python::returncode(status)));
    }
    let stopped = stopped(&mut child, grace);
    concluded(&program, waited, stopped, interrupt.recorded())
}

fn reaped(program: &OsStr, error: &io::Error) -> String {
    format!(
        "the leader {} cannot be reaped: {error}",
        Path::new(program).display()
    )
}

fn stopped(child: &mut Child, grace: Duration) -> io::Result<GroupStopped> {
    process::stop_group(child, &GroupStop::new(grace, None, None, POLL))
}

/// `concluded` gives the first that applies: a fault of the stop, a failed read of the leader's
/// state, a recorded signal, the deadline, then the status of the stop's reap.
fn concluded(
    program: &OsStr,
    waited: io::Result<Leader>,
    stopped: io::Result<GroupStopped>,
    signal: Option<i32>,
) -> Result<Bounded, String> {
    let name = Path::new(program).display();
    let status = match stopped {
        Ok(GroupStopped::Reaped(status)) => status,
        Ok(GroupStopped::ReapedElsewhere) => {
            return Err(format!("another waiter reaped the leader {name}"));
        }
        Ok(GroupStopped::Running) => return Err(format!("the leader {name} outlived its stop")),
        Err(error) => return Err(format!("the group of {name} cannot be stopped: {error}")),
    };
    let state = waited
        .map_err(|error| format!("the state of the leader {name} cannot be read: {error}"))?;
    if let Some(signal) = signal {
        return Ok(Bounded::Signalled(signal));
    }
    if state == Leader::Running {
        return Ok(Bounded::Expired);
    }
    Ok(Bounded::Exited(python::returncode(status)))
}

fn quoted(quint: &OsStr) -> OsString {
    let word = Text::from_os(quint);
    shell::join([&word])
        .to_os()
        .expect("a word read from bytes writes back to bytes")
}

/// `session_shim` returns a shell script that invokes `quint` with all arguments, appending
/// `--backend typescript` when the first argument is `run`.
pub(crate) fn session_shim(quint: &OsStr) -> OsString {
    let quoted = quoted(quint);
    let mut shim = OsString::from("#!/bin/sh\nif [ \"$1\" = run ]; then exec ");
    shim.push(&quoted);
    shim.push(" \"$@\" --backend typescript; fi\nexec ");
    shim.push(&quoted);
    shim.push(" \"$@\"\n");
    shim
}

pub(crate) fn family_shim(quint: &OsStr) -> OsString {
    let mut shim = OsString::from("#!/bin/sh\nexec ");
    shim.push(quoted(quint));
    shim.push(" \"$@\"\n");
    shim
}

/// `free_port` releases its TCP listener before it returns, so another process can bind the
/// port before the caller does.
pub(crate) fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// The returned UDP socket holds the claim on the number until the caller drops it.
///
/// # Errors
///
/// A draw fails, or the bind fails with an error other than `AddrInUse`.
pub(crate) fn claim_port() -> io::Result<(u16, UdpSocket)> {
    claim_drawn(&mut free_port)
}

fn claim_drawn(draw: &mut dyn FnMut() -> io::Result<u16>) -> io::Result<(u16, UdpSocket)> {
    loop {
        let port = draw()?;
        match UdpSocket::bind(("127.0.0.1", port)) {
            Ok(claim) => return Ok((port, claim)),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {}
            Err(error) => return Err(error),
        }
    }
}
