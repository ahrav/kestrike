//! `ended` signals a child through the process descriptor that `Started::of` obtains for it.
//! `adopting` sets `PR_SET_CHILD_SUBREAPER`. When a descendant's parent exits, the kernel
//! reparents the descendant to the command if the command is its nearest living ancestor
//! subreaper.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::process::{Child, Stdio};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::image::Image;
use crate::environ::Environ;
use crate::process::{self, FIRST_PAUSE, Interrupt, POLL};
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
    handle: OwnedFd,
    reader: Option<io::Result<Reader>>,
}

type Open<'o> = &'o dyn Fn(u32) -> io::Result<OwnedFd>;
type Signal<'s> = &'s dyn Fn() -> io::Result<()>;

impl Started {
    /// `child` must retain its PID until `process::pidfd` returns so that a successful lookup
    /// identifies `child`.
    pub(super) fn of(child: Child, name: &str, patience: &Patience) -> Result<Started, String> {
        Started::opened(child, name, patience, &process::pidfd)
    }

    fn opened(
        mut child: Child,
        name: &str,
        patience: &Patience,
        open: Open<'_>,
    ) -> Result<Started, String> {
        let handle = match open(child.id()) {
            Ok(handle) => handle,
            Err(error) => {
                let end = match stopped_by_id(&mut child, name, patience) {
                    Ok(end) => end.to_owned(),
                    Err(end) => end,
                };
                return Err(format!(
                    "{name} gets no process descriptor ({error}), so the command stopped it by \
                     its id: {end}"
                ));
            }
        };
        let reader = child
            .stdout
            .take()
            .map(|pipe| process::drain(Some(pipe.take(LINES_MAX_BYTES + 1))));
        Ok(Started {
            name: name.to_owned(),
            child,
            handle,
            reader,
        })
    }
}

pub(super) struct Step<'s> {
    pub(super) name: &'s str,
    pub(super) seconds: u64,
    pub(super) words: &'s [&'s OsStr],
    pub(super) output: Output,
}

pub(super) fn started(
    image: &Image,
    top: &Path,
    home: &str,
    step: &Step<'_>,
    patience: &Patience,
) -> Result<Started, String> {
    let environ: Environ = std::env::vars_os().collect();
    let name = step.name;
    let child = crate::git::spawned(&environ, image.path(), |command| {
        command
            .arg(top)
            .arg(lane_supervise::NAME)
            .arg("--drain")
            .arg(step.seconds.to_string())
            .arg(IMAGE)
            .arg(top)
            .arg(measure_judge::NAME)
            .args(step.words)
            .current_dir(home)
            .stdin(Stdio::null());
        match step.output {
            Output::Kept => command.stdout(Stdio::piped()),
            Output::Passed => command.stdout(Stdio::from(io::stderr())),
        };
        Ok(())
    })
    .map_err(|error| format!("the supervisor of {name} does not start: {error}"))?;
    Started::of(child, name, patience)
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

fn sent(id: libc::pid_t, signal: libc::c_int) -> io::Result<()> {
    // SAFETY: `kill` takes two integers by value. `stopped_by_id` passes the positive id of a
    // child that this process holds unreaped.
    match unsafe { libc::kill(id, signal) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn stopped(
    child: &mut Child,
    name: &str,
    patience: &Patience,
    term: Signal<'_>,
    kill: Signal<'_>,
) -> Result<&'static str, String> {
    let unread = |error: io::Error| format!("the exit of {name} is not read: {error}; it may run");
    term().map_err(|error| format!("SIGTERM is not sent to {name}: {error}; it may still run"))?;
    if process::exited_within(child, patience.term, None)
        .map_err(unread)?
        .is_some()
    {
        return Ok("it ended behind SIGTERM");
    }
    kill().map_err(|error| format!("SIGKILL is not sent to {name}: {error}; it may still run"))?;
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

fn stopped_by_id(
    child: &mut Child,
    name: &str,
    patience: &Patience,
) -> Result<&'static str, String> {
    let id = libc::pid_t::try_from(child.id()).ok().filter(|id| *id > 0);
    let id = id.ok_or_else(|| {
        format!("the id of {name} names no one process, so it gets no signal and may still run")
    })?;
    let (term, kill) = (libc::SIGTERM, libc::SIGKILL);
    stopped(child, name, patience, &|| sent(id, term), &|| {
        sent(id, kill)
    })
}

pub(super) fn ignored(signal: libc::c_int) -> io::Result<bool> {
    let mut current = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: a null new action makes `sigaction` write the current disposition into `current`,
    // writable storage for one `sigaction` that outlives the call.
    if unsafe { libc::sigaction(signal, std::ptr::null(), current.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `sigaction` returned 0, so it filled `current`.
    let current = unsafe { current.assume_init() };
    Ok(current.sa_sigaction == libc::SIG_IGN)
}

pub(super) fn adopting() -> io::Result<()> {
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its arguments by value for `PR_SET_CHILD_SUBREAPER`.
    match unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

pub(super) fn childless() -> io::Result<bool> {
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live `c_int` that `waitpid` writes for a child it reaps.
        match unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) } {
            0 => return Ok(false),
            -1 => {
                let error = io::Error::last_os_error();
                match error.raw_os_error() {
                    Some(libc::ECHILD) => return Ok(true),
                    Some(libc::EINTR) => {}
                    _ => return Err(error),
                }
            }
            _ => {}
        }
    }
}

pub(super) fn alone(
    bound: Instant,
    interrupt: &Interrupt,
    grace: Duration,
) -> Result<usize, String> {
    let (mut reaped, mut cutoff, mut signal) = (0_usize, bound, None);
    let mut pause = FIRST_PAUSE;
    loop {
        let mut status: libc::c_int = 0;
        // SAFETY: `status` is a live `c_int` that `waitpid` writes for a child it reaps.
        match unsafe { libc::waitpid(-1, &mut status, libc::WNOHANG) } {
            0 => {}
            -1 => {
                let error = io::Error::last_os_error();
                match error.raw_os_error() {
                    Some(libc::ECHILD) => return Ok(reaped),
                    Some(libc::EINTR) => {}
                    _ => {
                        return Err(format!(
                            "the wait for the run's processes failed: {error}; the command \
                             reaped {reaped} of them, and a process of the run may still run"
                        ));
                    }
                }
            }
            _ => {
                reaped = reaped.saturating_add(1);
                continue;
            }
        }
        if signal.is_none() {
            signal = interrupt.recorded();
            let early = signal.and_then(|_| Instant::now().checked_add(grace));
            cutoff = early.map_or(cutoff, |early| early.min(cutoff));
        }
        let left = cutoff.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let cause = match signal {
                Some(signal) => format!("{} s behind signal {signal}", grace.as_secs()),
                None => "at the end of the wait that KESTRIKE_CELL_LIMIT_S leaves".to_owned(),
            };
            return Err(format!(
                "a process of the run outlived the bound: the command reaped {reaped} of the \
                 processes the run left to it, and one or more still run {cause}; the command \
                 holds no descriptor for them and sent them no signal"
            ));
        }
        std::thread::sleep(pause.min(left));
        pause = pause.saturating_mul(2).min(POLL);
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
        let handle = &started.handle;
        let (term, kill) = (|| termed(handle), || process::killed_through(handle));
        let end = stopped(&mut started.child, &name, patience, &term, &kill)
            .map_err(|left| format!("{cause}; {left}"))?;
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
