//! One request per controller session. The caller reserves the child's wait status until cleanup.

use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::held::{Held, held};
use crate::hardware_host::{Leader, send};
use crate::json::{self, Object, Value};
use crate::process::{self, Environment};
use crate::python::repr_float;
use crate::shell;
use crate::text::Text;

const REAP: Duration = Duration::from_secs(10);
const PIPE_READ_BYTES: usize = 32_768;

#[derive(Debug, Default)]
pub(super) struct Gate {
    pub(super) closing: Mutex<bool>,
}

#[derive(Clone, Debug)]
#[expect(dead_code)]
pub(super) struct Marks {
    pub(super) directory: PathBuf,
    pub(super) boot: PathBuf,
    pub(super) episode: Text,
    pub(super) profile: Text,
    pub(super) role: Text,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Left {
    pub(super) custody: Text,
    pub(super) failure: Option<Text>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Asked {
    pub(super) code: Option<i32>,
    pub(super) out: String,
    pub(super) left: Option<Left>,
}

pub(super) fn ask_marked(
    controller: Text,
    seconds: f64,
    verb: Text,
    request: Object,
    marks: &Marks,
    gate: Option<&Gate>,
) -> Asked {
    let _ = marks;
    if let Some(gate) = gate
        && *gate.closing.lock().unwrap_or_else(PoisonError::into_inner)
    {
        return Asked {
            code: None,
            out: "not relayed: the lane had begun to close the case".to_owned(),
            left: None,
        };
    }
    let (code, out) = ask(controller, seconds, verb, request);
    Asked {
        code,
        out,
        left: None,
    }
}

/// `ask` splits `controller` and runs the command in a new session with `verb` and the JSON
/// request as trailing arguments. The caller supplies a request within the JSON nesting limit
/// and reserves the child's wait status until cleanup, including against any-child waits on other
/// threads. SIGCHLD must keep the child waitable throughout the call. A controller that splits
/// to zero words, malformed quoting, an unencodable word or a non-waitable SIGCHLD action
/// gives `unavailable` before spawn.
///
/// The finite, nonnegative window starts after `spawn` returns successfully. A helper can keep a
/// pipe open past the leader's exit. A reply carries the signed status and replacement-decoded
/// stdout; a timeout or failure carries `None` and its reason. A remaining pipe window above
/// `i32::MAX` milliseconds fails after spawn. Loss of the wait status ends ownership immediately.
/// Otherwise cleanup signals the group with the pipe readers open. A successful send allows ten
/// seconds for the reap; a failed send allows one status sample. A cleanup error withholds the reply.
pub fn ask(controller: Text, seconds: f64, verb: Text, request: Object) -> (Option<i32>, String) {
    let unavailable = |reason: String| (None, format!("unavailable: {reason}"));
    if !seconds.is_finite() || seconds < 0.0 {
        return unavailable("the controller window must be finite and nonnegative".into());
    }
    let mut words = match shell::split(&controller) {
        Ok(words) => words,
        Err(error) => {
            return unavailable(
                match error {
                    shell::Error::UnclosedQuotation => "No closing quotation",
                    shell::Error::TrailingBackslash => "No escaped character",
                }
                .into(),
            );
        }
    };
    if words.is_empty() {
        return unavailable("the controller command has no words".into());
    }
    words.push(verb);
    let Some(argv) = words.iter().map(Text::to_os).collect::<Option<Vec<_>>>() else {
        return unavailable("a controller word cannot be encoded".into());
    };
    if let Err(reason) = process::refuse_ignored_sigchld() {
        return unavailable(reason);
    }
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .arg(json::line(&Value::Object(request)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let handled = process::handled_set();
    // SAFETY: `handled` is initialized before the fork. The hook calls async-signal-safe functions
    // on the child's session and signal state and reads errno if `setsid` fails.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            process::child_defaults(&handled)?;
            process::file_size_signal_default()
        });
    }
    let mut child = match process::exec_last(&mut command, Environment::Inherited)
        .and_then(|()| command.spawn())
    {
        Ok(child) => child,
        Err(error) => return unavailable(error.to_string()),
    };
    let start = Instant::now();
    let answer = collect(
        &mut child,
        || seconds - start.elapsed().as_secs_f64(),
        held,
        std::thread::sleep,
    );
    reply(
        answer,
        || {
            let observed = held(child.id());
            cleanup(&mut child, observed, kill_controller, |child, limit| {
                process::exited_within(child, limit, None).map(|status| status.is_some())
            })
        },
        seconds,
    )
}

pub(super) fn reply(
    answer: io::Result<Option<(i32, Vec<u8>)>>,
    clean: impl FnOnce() -> Result<(), String>,
    seconds: f64,
) -> (Option<i32>, String) {
    if let Err(error) = &answer
        && error.raw_os_error() == Some(libc::ECHILD)
    {
        return (None, format!("unavailable: {error}"));
    }
    if let Err(reason) = clean() {
        let details = match &answer {
            Ok(Some(_)) => reason,
            Ok(None) => format!("no answer within {} s; {reason}", repr_float(seconds)),
            Err(error) => format!("{error}; {reason}"),
        };
        return (None, format!("unavailable: {details}"));
    }
    match answer {
        Ok(Some((status, bytes))) => (
            Some(status),
            String::from_utf8(bytes)
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
        ),
        Ok(None) => (None, format!("no answer within {} s", repr_float(seconds))),
        Err(error) => (None, format!("unavailable: {error}")),
    }
}

pub(super) fn kill_controller(child: &Child) -> Result<(), String> {
    Leader::new(child)
        .and_then(|leader| send(&leader, libc::SIGKILL))
        .map_err(|error| match error {
            crate::hardware_host::StopError::Signal(_, cause) => {
                format!("SIGKILL to the controller's process group failed: {cause}")
            }
            other => other.to_string(),
        })
}

pub(super) fn cleanup(
    child: &mut Child,
    observed: io::Result<Held>,
    stop: impl FnOnce(&Child) -> Result<(), String>,
    wait: impl FnOnce(&mut Child, Duration) -> io::Result<bool>,
) -> Result<(), String> {
    if matches!(observed, Ok(Held::Gone)) {
        return Err(io::Error::from_raw_os_error(libc::ECHILD).to_string());
    }
    let mut errors = Vec::new();
    if let Err(error) = observed {
        errors.push(error.to_string());
    }
    let limit = match stop(child) {
        Ok(()) => REAP,
        Err(reason) => {
            errors.push(reason);
            Duration::ZERO
        }
    };
    match wait(child, limit) {
        Ok(true) => {}
        Ok(false) if limit == REAP => errors.push(format!(
            "controller {} still runs after SIGKILL",
            child.id()
        )),
        Ok(false) => errors.push(format!("controller {} is still unreaped", child.id())),
        Err(error) => errors.push(format!("wait: {error}")),
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

pub(super) fn collect(
    child: &mut Child,
    left: impl Fn() -> f64,
    mut status: impl FnMut(u32) -> io::Result<Held>,
    pause: impl Fn(Duration),
) -> io::Result<Option<(i32, Vec<u8>)>> {
    let stdout = child.stdout.as_mut().expect("controller stdout was piped");
    let stderr = child.stderr.as_mut().expect("controller stderr was piped");
    let mut fds = [stdout.as_raw_fd(), stderr.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    let mut output = Vec::new();
    let mut buf = [0; PIPE_READ_BYTES];
    while fds.iter().any(|fd| fd.fd >= 0) {
        let remaining = left();
        if remaining < 0.0 {
            return Ok(None);
        }
        let millis = poll_millis(remaining)?;
        // SAFETY: both poll entries are initialized and writable until the call returns.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if left() < 0.0 {
            return Ok(None);
        }
        for (index, fd) in fds.iter_mut().enumerate() {
            if fd.revents == 0 {
                continue;
            }
            let read = if index == 0 {
                stdout.read(&mut buf)
            } else {
                stderr.read(&mut buf)
            };
            match read {
                Ok(0) => fd.fd = -1,
                Ok(n) if index == 0 => output.extend_from_slice(&buf[..n]),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
    let mut interval = 0.001_f64;
    loop {
        match status(child.id())? {
            Held::Ended(code) => return Ok(Some((code, output))),
            Held::Gone => return Err(io::Error::from_raw_os_error(libc::ECHILD)),
            Held::Running => {}
        }
        let remaining = left();
        if remaining <= 0.0 {
            return Ok(None);
        }
        pause(Duration::from_secs_f64(remaining.min(interval)));
        interval = (interval * 2.0).min(0.05);
    }
}

pub(super) fn poll_millis(left: f64) -> io::Result<i32> {
    let millis = (left * 1000.0).ceil();
    if millis > f64::from(i32::MAX) {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the controller window exceeds the poll limit",
        ))
    } else {
        Ok(millis as i32)
    }
}
