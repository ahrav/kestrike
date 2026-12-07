//! One request per controller session. The caller reserves the child's wait status until cleanup.

use std::fs::File;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::held::{Held, held};
use crate::hardware_host::{Leader, send};
use crate::json::{self, Object, Value};
use crate::process::{self, Environment};
use crate::python::repr_float;
use crate::shell;
use crate::text::Text;

const REAP: Duration = Duration::from_secs(10);

/// `ask` splits `controller` and runs the command in a new session with `verb` and the JSON
/// request as trailing arguments. The caller supplies a request within the JSON nesting limit
/// and reserves the child's wait status until cleanup, including against any-child waits on other
/// threads. SIGCHLD must keep the child waitable throughout the call.
///
/// The finite, nonnegative window starts after `spawn` returns successfully. A helper can keep a
/// pipe open past the leader's exit. A reply carries the signed status and replacement-decoded
/// stdout; a timeout or failure carries `None` and its reason. Cleanup signals the group and waits
/// for the leader. A failed cleanup invalidates a collected reply.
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
    let answer = collect(&mut child, start, seconds);
    let stopped = match held(child.id()) {
        Ok(Held::Gone) => {
            return unavailable(io::Error::from_raw_os_error(libc::ECHILD).to_string());
        }
        Err(error) => return unavailable(error.to_string()),
        Ok(_) => Leader::new(&child).and_then(|leader| send(&leader, libc::SIGKILL)),
    };
    if let Err(error) = stopped {
        return match child.try_wait() {
            Ok(_) => unavailable(error.to_string()),
            Err(wait) => unavailable(format!("{error}; wait: {wait}")),
        };
    }
    match process::exited_within(&mut child, REAP, None) {
        Ok(Some(_)) => {}
        Ok(None) => {
            return unavailable(format!(
                "controller {} still runs after SIGKILL",
                child.id()
            ));
        }
        Err(error) => return unavailable(error.to_string()),
    }
    match answer {
        Ok(Some((status, bytes))) => (Some(status), String::from_utf8_lossy(&bytes).into_owned()),
        Ok(None) => (None, format!("no answer within {} s", repr_float(seconds))),
        Err(error) => unavailable(error.to_string()),
    }
}

fn collect(child: &mut Child, start: Instant, seconds: f64) -> io::Result<Option<(i32, Vec<u8>)>> {
    let stdout = OwnedFd::from(child.stdout.take().expect("controller stdout was piped"));
    let stderr = OwnedFd::from(child.stderr.take().expect("controller stderr was piped"));
    let mut pipes = [Some(File::from(stdout)), Some(File::from(stderr))];
    for reader in pipes.iter().flatten() {
        let enabled: libc::c_int = 1;
        // SAFETY: FIONBIO takes a pointer to an initialized integer and borrows the open descriptor.
        if unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONBIO, &enabled) } == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    let mut output = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let drained = pipes.iter().all(Option::is_none);
        if drained {
            match held(child.id())? {
                Held::Ended(code) => return Ok(Some((code, output))),
                Held::Gone => return Err(io::Error::from_raw_os_error(libc::ECHILD)),
                Held::Running => {}
            }
        }
        let left = seconds - start.elapsed().as_secs_f64();
        if left <= 0.0 {
            return Ok(None);
        }
        let mut fds = pipes.each_ref().map(|pipe| libc::pollfd {
            fd: pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
            events: libc::POLLIN,
            revents: 0,
        });
        let millis = if drained { 1 } else { poll_millis(left)? };
        // SAFETY: both poll entries are initialized and writable until the call returns.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        if !drained && start.elapsed().as_secs_f64() >= seconds {
            return Ok(None);
        }
        for (index, fd) in fds.iter().enumerate() {
            if fd.revents == 0 {
                continue;
            }
            let reader = pipes[index].as_mut().expect("poll ignores closed entries");
            match reader.read(&mut buf) {
                Ok(0) => pipes[index] = None,
                Ok(n) if index == 0 => output.extend_from_slice(&buf[..n]),
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(error) => return Err(error),
            }
        }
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
