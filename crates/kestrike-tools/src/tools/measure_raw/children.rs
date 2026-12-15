//! `stopped` signals a child through the process descriptor that `Started::of` obtains for it.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::process::{Child, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::image::Image;
use crate::environ::Environ;
use crate::process::{self, Interrupt, POLL};
use crate::tools::{lane_supervise, measure_judge};

const IMAGE: &str = "/proc/self/exe";
pub(super) const LINES_MAX_BYTES: u64 = 1 << 16;

type Word = libc::c_long;

type Reader = JoinHandle<io::Result<Vec<u8>>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
    Kept,
    Passed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Patience {
    pub(super) term: Duration,
    pub(super) kill: Duration,
    pub(super) drain: Duration,
}

pub(super) struct Started {
    name: String,
    child: Child,
    handle: io::Result<OwnedFd>,
    reader: Option<io::Result<Reader>>,
}

impl Started {
    /// `child` must retain its PID until `process::pidfd` returns so that a successful lookup
    /// identifies `child`.
    pub(super) fn of(mut child: Child, name: &str) -> Started {
        let handle = process::pidfd(child.id());
        let reader = child
            .stdout
            .take()
            .map(|pipe| process::drain(Some(pipe.take(LINES_MAX_BYTES + 1))));
        Started {
            name: name.to_owned(),
            child,
            handle,
            reader,
        }
    }
}

pub(super) fn started(
    image: &Image,
    top: &Path,
    name: &str,
    seconds: u64,
    words: &[&OsStr],
    output: Output,
) -> Result<Started, String> {
    let environ: Environ = std::env::vars_os().collect();
    let child = crate::git::spawned(&environ, image.path(), |command| {
        command
            .arg(top)
            .arg(lane_supervise::NAME)
            .arg("--drain")
            .arg(seconds.to_string())
            .arg(IMAGE)
            .arg(top)
            .arg(measure_judge::NAME)
            .args(words)
            .stdin(Stdio::null());
        match output {
            Output::Kept => command.stdout(Stdio::piped()),
            Output::Passed => command.stdout(Stdio::from(io::stderr())),
        };
        Ok(())
    })
    .map_err(|error| format!("the supervisor of {name} does not start: {error}"))?;
    Ok(Started::of(child, name))
}

fn termed(handle: &OwnedFd) -> io::Result<()> {
    let unused: Word = 0;
    // SAFETY: `handle` keeps the process descriptor valid throughout `pidfd_send_signal`, which
    // reads a zero word as an absent `siginfo_t` pointer.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            Word::from(handle.as_raw_fd()),
            Word::from(libc::SIGTERM),
            unused,
            unused,
            unused,
            unused,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn stopped(started: &mut Started, patience: &Patience) -> Result<&'static str, String> {
    let name = &started.name;
    let handle = started.handle.as_ref().map_err(|error| {
        format!(
            "{name} holds no process descriptor ({error}), so it gets no signal and may still run"
        )
    })?;
    let unread = |error: io::Error| format!("the exit of {name} is not read: {error}; it may run");
    termed(handle)
        .map_err(|error| format!("SIGTERM is not sent to {name}: {error}; it may still run"))?;
    let child = &mut started.child;
    if process::exited_within(child, patience.term, None)
        .map_err(unread)?
        .is_some()
    {
        return Ok("it ended behind SIGTERM");
    }
    process::killed_through(handle)
        .map_err(|error| format!("SIGKILL is not sent to {name}: {error}; it may still run"))?;
    match process::exited_within(child, patience.kill, None).map_err(unread)? {
        Some(_) => Ok(
            "its supervisor ended behind SIGKILL, so the step got no signal from it and may \
             still run",
        ),
        None => Err(format!(
            "{name} still runs {} s behind its SIGKILL",
            patience.kill.as_secs()
        )),
    }
}

fn drained(reader: io::Result<Reader>, patience: Duration, name: &str) -> Result<Vec<u8>, String> {
    let unread = |error: io::Error| format!("the standard output of {name} is not read: {error}");
    let reader = reader.map_err(unread)?;
    let begun = Instant::now();
    while !reader.is_finished() {
        if begun.elapsed() >= patience {
            return Err(format!(
                "the standard output of {name} stays open {} ms behind its exit: another \
                 process holds it",
                patience.as_millis()
            ));
        }
        std::thread::sleep(POLL);
    }
    let output = process::joined(reader).map_err(unread)?;
    match output.len() as u64 > LINES_MAX_BYTES {
        true => Err(format!(
            "{name} wrote more than {LINES_MAX_BYTES} bytes to standard output"
        )),
        false => Ok(output),
    }
}

pub(super) fn ended(
    mut started: Started,
    bound: Instant,
    interrupt: &Interrupt,
    patience: &Patience,
) -> Result<(u8, Vec<u8>), String> {
    let name = started.name.clone();
    let left = bound.saturating_duration_since(Instant::now());
    let waited = process::exited_within(&mut started.child, left, Some(interrupt))
        .map_err(|error| format!("the exit of {name} is not read: {error}; it may run"))?;
    let Some(status) = waited else {
        let cause = match interrupt.recorded() {
            Some(signal) => format!("signal {signal} arrived while {name} ran"),
            None => format!("{name} passed the bound the command holds it to"),
        };
        let end = stopped(&mut started, patience).map_err(|left| format!("{cause}; {left}"))?;
        return Err(format!("{cause}; {end}"));
    };
    let output = match started.reader.take() {
        Some(reader) => drained(reader, patience.drain, &name)?,
        None => Vec::new(),
    };
    match status.code().and_then(|code| u8::try_from(code).ok()) {
        Some(code) => Ok((code, output)),
        None => Err(format!("the supervisor of {name} ended with {status}")),
    }
}

#[cfg(test)]
#[path = "children_tests.rs"]
mod tests;
