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

/// When the status is `None`, the returned string explains the timeout or error.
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
    let cleanup = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if cleanup.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(1))
            }
            Ok(None) => {
                return unavailable(format!(
                    "controller {} still runs after SIGKILL",
                    child.id()
                ));
            }
            Err(error) => return unavailable(error.to_string()),
        }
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
    let mut output = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let left = seconds - start.elapsed().as_secs_f64();
        if left <= 0.0 {
            return Ok(None);
        }
        let drained = pipes.iter().all(Option::is_none);
        if drained {
            match held(child.id())? {
                Held::Ended(code) => return Ok(Some((code, output))),
                Held::Gone => return Err(io::Error::from_raw_os_error(libc::ECHILD)),
                Held::Running => {}
            }
        }
        let mut fds = pipes.each_ref().map(|pipe| libc::pollfd {
            fd: pipe.as_ref().map_or(-1, AsRawFd::as_raw_fd),
            events: libc::POLLIN,
            revents: 0,
        });
        let millis = (left * 1000.0)
            .ceil()
            .min(if drained { 1.0 } else { f64::from(i32::MAX) }) as i32;
        // SAFETY: both poll entries are initialized and writable until the call returns.
        if unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) } < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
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
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}
