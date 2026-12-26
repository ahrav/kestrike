//! `ended` signals a child through the process descriptor that `Started::of` obtains for it.
//! `adopting` sets `PR_SET_CHILD_SUBREAPER`. When a descendant's parent exits, the kernel
//! reparents the descendant to the command if the command is its nearest living ancestor
//! subreaper.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::path::Path;
use std::process::{Child, ExitStatus, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::bounded::until;
use super::image::Image;
use crate::environ::Environ;
use crate::process::{self, FIRST_PAUSE, Held, Interrupt, POLL};
use crate::tools::{lane_supervise, measure_judge};

const IMAGE: &str = "/proc/self/exe";
pub(super) const LINES_MAX_BYTES: u64 = 1 << 16;

type Word = libc::c_long;

type Reader = JoinHandle<io::Result<Vec<u8>>>;

/// What `stopped` returns for a child that ended behind its SIGTERM.
const TERMED: &str = "it ended behind SIGTERM";
const KILLED: &str = "its supervisor ended behind the command's SIGKILL, so the supervisor's own \
                      stop of the step may be unfinished and the step may still run";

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
    /// The thread that forked `child` lives until this sender drops.
    alive: Option<Sender<()>>,
    killed: &'static str,
}

type Open<'o> = &'o dyn Fn(u32) -> io::Result<OwnedFd>;
type Signal<'s> = &'s dyn Fn() -> io::Result<()>;

impl Started {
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
            alive: None,
            killed: KILLED,
        })
    }
}

pub(super) struct Step<'s> {
    pub(super) name: &'s str,
    pub(super) seconds: u64,
    pub(super) words: &'s [&'s OsStr],
    pub(super) output: Output,
}

enum Slot {
    Waiting,
    Handed(io::Result<Child>),
    Left,
}

/// `Starts` holds the worker threads for which `launched` set `Slot::Left`. Each thread ends
/// after its start returns and, for a child the start hands back, after `stopped_late` returns.
/// A thread's result is what the command says of its `stopped_late`: the reason of a stop that
/// failed, or the outcome of a stop that ended otherwise than behind SIGTERM.
#[derive(Default)]
pub(super) struct Starts(Mutex<Vec<JoinHandle<Option<String>>>>);

impl Starts {
    fn left(&self, start: JoinHandle<Option<String>>) {
        let mut threads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        threads.push(start);
    }

    fn out(&self) -> bool {
        let threads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        threads.iter().any(|start| !start.is_finished())
    }

    /// `unstopped` takes each thread that has ended out of `self` and returns the result of
    /// each one that has one, and one line for a thread that ended with no result. A thread
    /// that still runs stays in `self`.
    pub(super) fn unstopped(&self) -> Vec<String> {
        let mut threads = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (ended, out): (Vec<_>, Vec<_>) = std::mem::take(&mut *threads)
            .into_iter()
            .partition(JoinHandle::is_finished);
        *threads = out;
        drop(threads);
        let lost = || {
            "the thread of a start the command left ended with no answer, so a supervisor that \
             start handed back may run"
                .to_owned()
        };
        let reasons = ended
            .into_iter()
            .filter_map(|start| start.join().unwrap_or_else(|_| Some(lost())));
        reasons.collect()
    }
}

/// `stopped_late` stops the supervisor that a left start hands back. Its thread holds `child`
/// unreaped, and `reaped_to` calls no wait while that thread runs, so the id of `child` names
/// the supervisor until `stopped_late` returns. Where `open` gives no descriptor, or the
/// descriptor gives no answer, the stop goes to that id. A descriptor that answers
/// `Held::Gone` names no child of the command, and its process gets no signal.
fn stopped_late(
    mut child: Child,
    name: &str,
    patience: &Patience,
    open: Open<'_>,
) -> Result<&'static str, String> {
    let answered = open(child.id()).and_then(|handle| {
        let through = libc::id_t::try_from(handle.as_raw_fd()).map_err(io::Error::other)?;
        let held = process::answered(libc::P_PIDFD, through, libc::WNOHANG)?;
        Ok((handle, held))
    });
    match answered {
        Ok((_, Held::Gone)) => Ok("the command holds no such child, so it got no signal"),
        Ok((handle, Held::Running | Held::Ended(_))) => {
            let (term, kill) = (|| termed(&handle), || process::killed_through(&handle));
            stopped(&mut child, name, patience, &term, &kill)
        }
        Err(error) => stopped_by_id(&mut child, name, patience).map_err(|left| {
            format!(
                "{name} gets no process descriptor that answers ({error}), and its stop by \
                 its id failed: {left}"
            )
        }),
    }
}

/// `launched` is `launched_by` with the kernel's open of a process descriptor.
fn launched(
    start: impl FnOnce() -> io::Result<Child> + Send + 'static,
    name: &str,
    bound: Instant,
    interrupt: &Interrupt,
    patience: &Patience,
    starts: &Starts,
) -> Result<(Child, Sender<()>), String> {
    let open = process::pidfd;
    launched_by(start, name, bound, interrupt, patience, starts, open)
}

/// A worker runs `start`; the caller waits for its result until `bound` or a recorded signal.
/// If the caller sets `Slot::Left` before the worker hands off the child, the worker passes
/// the child to `stopped_late` with `open`, and the caller adds the worker's thread to
/// `starts`. The thread's result is `None` for a supervisor that ended behind SIGTERM and the
/// outcome of every other late stop.
fn launched_by(
    start: impl FnOnce() -> io::Result<Child> + Send + 'static,
    name: &str,
    bound: Instant,
    interrupt: &Interrupt,
    patience: &Patience,
    starts: &Starts,
    open: impl Fn(u32) -> io::Result<OwnedFd> + Send + 'static,
) -> Result<(Child, Sender<()>), String> {
    let unstarted = |error: io::Error| format!("the supervisor of {name} does not start: {error}");
    let slot = Arc::new(Mutex::new(Slot::Waiting));
    let (alive, ended) = mpsc::channel::<()>();
    let (handed, label, late) = (Arc::clone(&slot), name.to_owned(), *patience);
    let worker = thread::Builder::new()
        .spawn(move || {
            let started = start();
            let mut slot = handed.lock().unwrap_or_else(PoisonError::into_inner);
            match (&*slot, started) {
                (Slot::Left, Ok(child)) => {
                    drop(slot);
                    let handed =
                        format!("the supervisor that the left start of {label} handed back");
                    match stopped_late(child, &label, &late, &open) {
                        Ok(TERMED) => None,
                        Ok(end) => Some(format!("{handed}: {end}")),
                        Err(left) => Some(format!("{handed} is not stopped: {left}")),
                    }
                }
                (_, started) => {
                    *slot = Slot::Handed(started);
                    drop(slot);
                    let _ = ended.recv();
                    None
                }
            }
        })
        .map_err(unstarted)?;
    let taken = |leave: bool| {
        let mut slot = slot.lock().unwrap_or_else(PoisonError::into_inner);
        let next = match leave {
            true => Slot::Left,
            false => Slot::Waiting,
        };
        match std::mem::replace(&mut *slot, next) {
            Slot::Handed(started) => Some(started),
            _ => None,
        }
    };
    let recorded = || interrupt.recorded().is_some();
    let waited = until(bound, &recorded, || Ok(taken(false)));
    let started = match waited {
        Ok(Some(started)) => Some(started),
        Ok(None) | Err(_) => taken(true),
    };
    match started {
        Some(Ok(child)) => Ok((child, alive)),
        Some(Err(error)) => Err(unstarted(error)),
        None => {
            starts.left(worker);
            let cause = match interrupt.recorded() {
                Some(signal) => format!("ahead of signal {signal}"),
                None => format!("by the bound the command holds {name} to"),
            };
            Err(format!(
                "the start of the supervisor of {name} did not return {cause}; the command \
                 left the start on its thread, which stops a supervisor that the start still \
                 hands back"
            ))
        }
    }
}

pub(super) fn started(
    image: &Image,
    top: &Path,
    home: &str,
    step: &Step<'_>,
    (bound, interrupt): (Instant, &Interrupt),
    patience: &Patience,
    starts: &Starts,
) -> Result<Started, String> {
    let environ: Environ = std::env::vars_os().collect();
    let name = step.name;
    let (program, top, home) = (image.path(), top.to_owned(), home.to_owned());
    let (seconds, output) = (step.seconds.to_string(), step.output);
    let words: Vec<OsString> = step.words.iter().map(|word| (*word).to_owned()).collect();
    let start = move || {
        crate::git::spawned(&environ, &program, |command| {
            command
                .arg(&top)
                .arg(lane_supervise::NAME)
                .arg("--drain")
                .arg(&seconds)
                .arg(IMAGE)
                .arg(&top)
                .arg(measure_judge::NAME)
                .args(&words)
                .current_dir(&home)
                .stdin(Stdio::null());
            match output {
                Output::Kept => command.stdout(Stdio::piped()),
                Output::Passed => command.stdout(Stdio::from(io::stderr())),
            };
            Ok(())
        })
    };
    let (child, alive) = launched(start, name, bound, interrupt, patience, starts)?;
    let mut started = Started::of(child, name, patience)?;
    started.alive = Some(alive);
    Ok(started)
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

/// `stopped` sends `term`, waits `patience.term` for the exit of `child`, sends `kill` to a
/// child that still runs and waits `patience.kill`. Where `term` fails, `stopped` returns with
/// no `kill`: a supervisor that got no SIGTERM has not stopped its step, and while it lives it
/// ends the step at the step's limit. Where the wait behind `term` fails, `stopped` returns
/// with no `kill` as well: it then holds no reading of the child for a second signal.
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
        return Ok(TERMED);
    }
    kill().map_err(|error| format!("SIGKILL is not sent to {name}: {error}; it may still run"))?;
    match process::exited_within(child, patience.kill, None).map_err(unread)? {
        Some(_) => Ok(KILLED),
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
    let read = current.as_ptr();
    // SAFETY: `read` points at the storage the call filled, and the handler is an integer the
    // call wrote. This read covers the handler's bytes alone.
    let handler = unsafe { std::ptr::addr_of!((*read).sa_sigaction).read() };
    Ok(handler == libc::SIG_IGN)
}

/// `owner_unmasked` clears the owner's three bits of the process's file mode creation mask and
/// keeps the six others, so a file that a process of the run creates keeps the owner's bits of
/// the mode asked for. The mask is the whole process's and each child inherits it: callers run
/// `owner_unmasked` while the process has one thread.
pub(super) fn owner_unmasked() {
    // SAFETY: `umask` takes a mode by value and always succeeds.
    unsafe {
        let found = libc::umask(0o077);
        libc::umask(found & 0o077);
    }
}

pub(super) fn adopting() -> io::Result<()> {
    let (on, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` reads its arguments by value for `PR_SET_CHILD_SUBREAPER`.
    match unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, unused, unused, unused) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Wait {
    Reaped,
    Running,
    Childless,
}

/// `__WALL` includes children that `clone` creates with any exit signal.
fn any_child() -> io::Result<Wait> {
    let mut status: libc::c_int = 0;
    let options = libc::WNOHANG | libc::__WALL;
    // SAFETY: `status` is a live `c_int` that `waitpid` writes for a child it reaps.
    match unsafe { libc::waitpid(-1, &mut status, options) } {
        0 => Ok(Wait::Running),
        -1 => {
            let error = io::Error::last_os_error();
            match error.raw_os_error() {
                Some(libc::ECHILD) => Ok(Wait::Childless),
                _ => Err(error),
            }
        }
        _ => Ok(Wait::Reaped),
    }
}

pub(super) fn childless() -> io::Result<bool> {
    loop {
        match any_child()? {
            Wait::Childless => return Ok(true),
            Wait::Running => return Ok(false),
            Wait::Reaped => {}
        }
    }
}

/// `alone` waits for any child once every thread of `starts` has ended, so each such thread is
/// the sole waiter for the child its start hands back. A thread of `starts` that runs at the
/// cutoff is an error: its start can still hand back a supervisor.
pub(super) fn alone(
    bound: Instant,
    interrupt: &Interrupt,
    (grace, late): (Duration, Duration),
    starts: &Starts,
) -> Result<usize, String> {
    reaped_to(bound, interrupt, (grace, late), starts, &mut any_child)
}

fn reaped_to(
    bound: Instant,
    interrupt: &Interrupt,
    (grace, late): (Duration, Duration),
    starts: &Starts,
    wait: &mut dyn FnMut() -> io::Result<Wait>,
) -> Result<usize, String> {
    let settle = Instant::now().checked_add(late);
    let settle = settle.map_or(bound, |settle| settle.min(bound));
    let _ = until(settle, &|| false, || Ok((!starts.out()).then_some(())));
    let (mut reaped, mut cutoff, mut signal) = (0_usize, bound, None);
    let mut pause = FIRST_PAUSE;
    loop {
        let out = starts.out();
        let found = match out {
            true => Wait::Running,
            false => wait().map_err(|error| {
                format!(
                    "the wait for the run's processes failed: {error}; the command reaped \
                     {reaped} of them, and a process of the run may still run"
                )
            })?,
        };
        match found {
            Wait::Childless => return Ok(reaped),
            Wait::Reaped => reaped = reaped.saturating_add(1),
            Wait::Running => {}
        }
        if signal.is_none() {
            signal = interrupt.recorded();
            let early = signal.and_then(|_| Instant::now().checked_add(grace));
            cutoff = early.map_or(cutoff, |early| early.min(cutoff));
        }
        let left = cutoff.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let last = match found {
                Wait::Reaped => wait().ok(),
                _ => None,
            };
            match last {
                Some(Wait::Childless) => return Ok(reaped),
                Some(Wait::Reaped) => reaped = reaped.saturating_add(1),
                _ => {}
            }
            let cause = match signal {
                Some(signal) => format!("{} s behind signal {signal}", grace.as_secs()),
                None => "at the end of the wait that KESTRIKE_CELL_LIMIT_S leaves".to_owned(),
            };
            return Err(match out {
                true => format!(
                    "the thread of a start the command left still runs {cause}: the start has \
                     not returned, or the thread still stops the supervisor the start handed \
                     back, so that supervisor may run; the command reaped no process of the run"
                ),
                false => format!(
                    "a process of the run outlived the bound: the command reaped {reaped} of \
                     the processes the run left to it, and one or more still run {cause}; the \
                     wait holds no descriptor for them and sent them no signal"
                ),
            });
        }
        if found == Wait::Running {
            std::thread::sleep(pause.min(left));
            pause = pause.saturating_mul(2).min(POLL);
        }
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
    started: Started,
    bound: Instant,
    interrupt: &Interrupt,
    patience: &Patience,
) -> Result<(u8, Vec<u8>), String> {
    let name = started.name.clone();
    let (status, output) = finished(started, bound, interrupt, patience)?;
    match status.code().and_then(|code| u8::try_from(code).ok()) {
        Some(code) => Ok((code, output)),
        None => Err(format!("the supervisor of {name} ended with {status}")),
    }
}

fn finished(
    mut started: Started,
    bound: Instant,
    interrupt: &Interrupt,
    patience: &Patience,
) -> Result<(ExitStatus, Vec<u8>), String> {
    let name = started.name.clone();
    let recorded = || interrupt.recorded().is_some();
    let waited = until(bound, &recorded, || started.child.try_wait())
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
        let end = match end == KILLED {
            true => started.killed,
            false => end,
        };
        return Err(format!("{cause}; {end}"));
    };
    let output = match started.reader.take() {
        Some(reader) => drained(reader, patience.drain, &name)?,
        None => Vec::new(),
    };
    Ok((status, output))
}

pub(super) fn asked(
    program: &str,
    word: &str,
    home: &str,
    name: &str,
    (bound, interrupt): (Instant, &Interrupt),
    patience: &Patience,
) -> Result<Vec<u8>, String> {
    let environ: Environ = std::env::vars_os().collect();
    let child = crate::git::spawned(&environ, program, |command| {
        command
            .arg(word)
            .current_dir(home)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        Ok(())
    });
    let child = child.map_err(|error| format!("{name} does not start: {error}"))?;
    let mut started = Started::of(child, name, patience)?;
    started.killed = "it ended behind the command's SIGKILL";
    match finished(started, bound, interrupt, patience)? {
        (status, output) if status.success() => Ok(output),
        (status, _) => Err(format!("{name} ended with {status}")),
    }
}

#[cfg(test)]
#[path = "children_tests.rs"]
pub(super) mod tests;
