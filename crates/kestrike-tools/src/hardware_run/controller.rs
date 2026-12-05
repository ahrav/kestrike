//! [`ask`] runs the containment controller once and reads its answer within the controller's
//! window, read on the [`Clocks`] value the caller passes. Each call starts, signals and reaps its own
//! child, so two threads may ask at once.
//!
//! Each call to [`ask`] is its controller's sole waiter. Each signal to the controller's group
//! requires a [`Leader`], which admits only an unreaped child of this process.

use std::ffi::OsString;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::held::{Held, held};
use super::lane::Error;
use crate::hardware_host::{Clocks, GroupSignal, Leader, POLL, send};
use crate::host_stop::{Delivered, Record};
use crate::json::{self, Value};
use crate::process;
use crate::python::repr_float;
use crate::shell;
use crate::text::{Text, text};

/// The bound on the controller's reap behind the SIGKILL to its group.
const REAP: Duration = Duration::from_secs(10);

#[derive(Clone, Debug)]
pub struct Controller {
    program: OsString,
    words: Vec<OsString>,
    seconds: f64,
    window: Duration,
}

impl Controller {
    /// `new` splits `command` into words as `shlex.split` does and keeps `seconds` as the window.
    ///
    /// # Errors
    ///
    /// A `REJECTED` refusal where `command` ends inside a quotation or behind a backslash, holds no
    /// word or a word that `Text::to_os` refuses, or where `seconds` is no finite count of 0 or more.
    pub fn new(command: &Text, seconds: f64) -> Result<Self, Error> {
        let words = shell::split(command).map_err(|error| {
            let reason = match error {
                shell::Error::UnclosedQuotation => "No closing quotation",
                shell::Error::TrailingBackslash => "No escaped character",
            };
            Error::refused(text!("--controller is not a shell command: ", reason))
        })?;
        if words.is_empty() {
            return Err(Error::refused(Text::from("--controller names no command")));
        }
        let mut words = words
            .iter()
            .map(Text::to_os)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| {
                let encodes = "--controller holds a word that no byte string encodes";
                Error::refused(Text::from(encodes))
            })?;
        let program = words.remove(0);
        let window = Duration::try_from_secs_f64(seconds).map_err(|_| {
            Error::refused(text!(
                repr_float(seconds),
                " is not a finite duration of zero or more seconds"
            ))
        })?;
        Ok(Self {
            program,
            words,
            seconds,
            window,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Asked {
    /// The controller exited with `code`, or the negated number of the signal that ended it, and its
    /// standard output decodes to `output`, each invalid UTF-8 sequence replaced by U+FFFD.
    Answer { code: i32, output: Text },
    /// `unavailable: <reason>` or `no answer within <seconds> s`.
    Unanswered(Text),
}

/// `ask` starts the controller's words with `verb` and the request's `json::line` as its last two
/// arguments, as a new session leader, with both outputs piped and the caller's environment,
/// directory and standard input. It reads both pipes until both end and the leader has exited, or
/// until `controller`'s window expires; `ask` measures the window on `clocks` starting after `spawn`
/// returns. It then sends SIGKILL to the controller's group and reaps the controller within
/// [`REAP`] on the standard library's monotonic clock. With SIGCHLD ignored or set with
/// `SA_NOCLDWAIT`, or where the spawn fails, it starts nothing and gives `unavailable: <reason>`.
///
/// # Errors
///
/// A clock reading, a sleep, a `poll`, a read of a pipe, the status read, the SIGKILL or the reap
/// fails, or the controller still runs at the reap deadline. `ask` returns the first error after
/// attempting the SIGKILL and the reap.
pub fn ask(
    controller: &Controller,
    verb: &str,
    request: &Value,
    clocks: &mut impl Clocks,
) -> Result<Asked, Error> {
    if let Err(reason) = process::refuse_ignored_sigchld() {
        return Ok(Asked::Unanswered(text!("unavailable: ", reason)));
    }
    let mut command = Command::new(&controller.program);
    command
        .args(&controller.words)
        .arg(verb)
        .arg(json::line(request))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    session(&mut command);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Ok(Asked::Unanswered(text!("unavailable: ", error.to_string())));
        }
    };
    let mut started = Started { child, armed: true };
    let answer = answered(&mut started.child, controller, clocks);
    started.armed = false;
    let answer = match answer {
        Ok(Capture::Gone) => {
            return Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD)));
        }
        Ok(Capture::Asked(asked)) => Ok(asked),
        Err(error) => Err(error),
    };
    let ended = ended(&mut started.child);
    answer.and_then(|answer| ended.map(|()| answer))
}

/// `answered` gives `Gone` where `held` reads the controller as reaped by another waiter; `ask` then
/// returns `ECHILD` at once, since the kernel can give the reaped controller's PID to another
/// process.
enum Capture {
    Asked(Asked),
    Gone,
}

/// While `armed`, dropping `Started` calls [`ended`] even if the caller's clock unwinds. `ended`
/// attempts to send SIGKILL to the controller's group and then attempts to reap the controller.
struct Started {
    child: Child,
    armed: bool,
}

impl Drop for Started {
    fn drop(&mut self) {
        if self.armed {
            let _ = ended(&mut self.child);
        }
    }
}

fn session(command: &mut Command) {
    let handled = process::handled_set();
    // SAFETY: the hook runs in the forked child before `exec` and calls `setsid`, `child_defaults`
    // and `file_size_signal_default`, which are async-signal-safe; the error path reads `errno`
    // alone. The closure owns its initialized `handled` set.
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

fn answered(
    child: &mut Child,
    controller: &Controller,
    clocks: &mut impl Clocks,
) -> Result<Capture, Error> {
    let start = clocks.monotonic_ns().map_err(Error::Clock)?;
    let deadline = u128::from(start).saturating_add(controller.window.as_nanos());
    let delivered = Delivered::new();
    let mut record = Record::new(&delivered);
    let mut out = child.stdout.take();
    let mut err = child.stderr.take();
    for end in [fd(out.as_ref()), fd(err.as_ref())] {
        nonblocking(end).map_err(|error| {
            let reason = format!("the controller's pipe could not be made nonblocking: {error}");
            Error::Process(io::Error::new(error.kind(), reason))
        })?;
    }
    let unanswered = || {
        let seconds = repr_float(controller.seconds);
        Capture::Asked(Asked::Unanswered(text!("no answer within ", seconds, " s")))
    };
    let mut output = Vec::new();
    loop {
        let open = out.is_some() || err.is_some();
        if !open {
            match held(child.id()).map_err(Error::Process)? {
                Held::Ended(code) => {
                    let output = Text::from(String::from_utf8_lossy(&output).into_owned());
                    return Ok(Capture::Asked(Asked::Answer { code, output }));
                }
                Held::Gone => return Ok(Capture::Gone),
                Held::Running => {}
            }
        }
        let now = clocks.monotonic_ns().map_err(Error::Clock)?;
        let left = deadline.saturating_sub(u128::from(now));
        if left == 0 {
            return Ok(unanswered());
        }
        let pause = POLL.min(Duration::from_nanos(
            u64::try_from(left).unwrap_or(u64::MAX),
        ));
        if !open {
            clocks.sleep(&mut record, pause).map_err(Error::Sleep)?;
            continue;
        }
        let fds = [fd(out.as_ref()), fd(err.as_ref())];
        let [from_out, from_err] = readable(fds, pause).map_err(Error::Process)?;
        let now = clocks.monotonic_ns().map_err(Error::Clock)?;
        if u128::from(now) >= deadline {
            return Ok(unanswered());
        }
        if from_out {
            pull(&mut out, Some(&mut output)).map_err(Error::Process)?;
        }
        if from_err {
            pull(&mut err, None).map_err(Error::Process)?;
        }
    }
}

fn fd(stream: Option<&impl AsRawFd>) -> RawFd {
    stream.map_or(-1, AsRawFd::as_raw_fd)
}

/// `nonblocking` adds `O_NONBLOCK` to the open file description of a read end, so a read behind a
/// `poll` returns `WouldBlock` when the pipe is empty and a writer remains open. An empty pipe at
/// EOF returns zero bytes.
fn nonblocking(end: RawFd) -> io::Result<()> {
    if end < 0 {
        return Ok(());
    }
    // SAFETY: `F_GETFL` takes no third argument; `F_SETFL` takes integer flags. Neither call accesses
    // memory of the caller, and `end` is a pipe end this function's caller holds open.
    let set = unsafe {
        let flags = libc::fcntl(end, libc::F_GETFL);
        flags >= 0 && libc::fcntl(end, libc::F_SETFL, flags | libc::O_NONBLOCK) == 0
    };
    if set {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn readable(fds: [RawFd; 2], pause: Duration) -> io::Result<[bool; 2]> {
    let mut polled = fds.map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let timeout = libc::c_int::try_from(pause.as_millis().max(1)).unwrap_or(libc::c_int::MAX);
    // SAFETY: `polled` holds two initialized `pollfd` values and outlives the call, whose count is
    // that length.
    if unsafe { libc::poll(polled.as_mut_ptr(), 2, timeout) } < 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok([false; 2]);
        }
        return Err(error);
    }
    Ok(polled.map(|polled| polled.revents != 0))
}

fn pull(stream: &mut Option<impl Read>, into: Option<&mut Vec<u8>>) -> io::Result<()> {
    let Some(reader) = stream else {
        return Ok(());
    };
    let mut chunk = [0; 65536];
    match reader.read(&mut chunk) {
        Ok(0) => *stream = None,
        Ok(read) => {
            if let Some(into) = into {
                into.extend_from_slice(&chunk[..read]);
            }
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
            ) => {}
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Where `held` reads the controller as reaped, `ended` returns `ECHILD` before any signal or wait,
/// since the kernel can give a reaped controller's PID to another process.
fn ended(child: &mut Child) -> Result<(), Error> {
    if matches!(held(child.id()), Ok(Held::Gone)) {
        return Err(Error::Process(io::Error::from_raw_os_error(libc::ECHILD)));
    }
    let sent = Leader::new(child)
        .and_then(|leader| send(&leader, GroupSignal::Kill))
        .map_err(Error::Custody);
    if sent.is_err() {
        let _ = child.kill();
    }
    let deadline = Instant::now() + REAP;
    loop {
        if child.try_wait().map_err(Error::Process)?.is_some() {
            return sent;
        }
        if Instant::now() >= deadline {
            let outlived = "the controller outlived the SIGKILL to its group";
            return sent.and(Err(Error::Process(io::Error::other(outlived))));
        }
        thread::sleep(POLL);
    }
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod tests;
