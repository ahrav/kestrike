//! [`merged`] and [`printed`] errors report the failure reason without a byte of Cargo's output,
//! because Cargo's standard output and standard error can hold a registry token or a URL with
//! credentials.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::Environ;
use crate::git::spawned;
use crate::json::{self, Object, Value};
use crate::process::{
    FIRST_PAUSE, Interrupt, Interrupted, POLL, captured_within, refuse_ignored_sigchld,
};
use crate::python::returncode;
use crate::text::Text;

/// [`printed`] gives Cargo 60 seconds from its own entry, which follows Cargo's start, to exit
/// and to end its standard output.
pub(crate) const LIMIT: Duration = Duration::from_secs(60);

/// [`printed`] reads at most one byte more than this many bytes of Cargo's standard output and
/// refuses an output longer than this.
pub(crate) const CEILING: u64 = 1 << 20;

/// `merged` returns the JSON table that `cargo [+TOOLCHAIN] -Zunstable-options config get --format
/// json` prints on standard output when started in `directory` under `environ` with
/// `RUSTC_BOOTSTRAP=1`, which makes a stable Cargo accept the `-Z` option.
///
/// # Errors
///
/// `merged` returns a sentence for an ignored SIGCHLD, a Cargo that fails to start and each error
/// of [`printed`], a recorded signal included. Each error names `directory` and reports the
/// failure reason.
pub(super) fn merged(
    environ: &Environ,
    directory: &OsStr,
    toolchain: Option<&OsStr>,
    limit: Duration,
) -> Result<Object, String> {
    let shown = Text::from_os(directory).repr();
    let refused = |words: String| format!("cargo config get in {shown} {words}");
    refuse_ignored_sigchld().map_err(|words| refused(format!("was not started: {words}")))?;
    let child = spawned(environ, "cargo", |cargo| {
        if let Some(toolchain) = toolchain {
            let mut selector = std::ffi::OsString::from("+");
            selector.push(toolchain);
            cargo.arg(selector);
        }
        cargo
            .args(["-Zunstable-options", "config", "get", "--format", "json"])
            .current_dir(directory)
            .env("RUSTC_BOOTSTRAP", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        Ok(())
    })
    .map_err(|error: io::Error| refused(format!("did not start: {error}")))?;
    match printed(child, limit, &Interrupt::new()) {
        Ok(read) => read.map_err(refused),
        Err(stop) => Err(refused(format!("was interrupted by signal {}", stop.0))),
    }
}

/// `printed` returns the JSON table that `child`, a started `cargo config get --format json`,
/// prints on standard output. The caller starts `child` with standard output on a pipe and
/// standard error on the null device, and holds the rights [`captured_within`] asks of its
/// caller. A reader thread takes the output up to one byte past [`CEILING`] and then closes the
/// pipe. [`captured_within`] waits for Cargo's exit under `limit` and `interrupt`, and the reader
/// has until `limit` after the entry of `printed` to reach the output's end or that byte.
///
/// While it waits for the reader's result, `printed` checks `interrupt` after each pause of at
/// most [`POLL`] and again when the result arrives.
///
/// # Errors
///
/// The outer error is a signal recorded in `interrupt`. The inner error is the rest of a sentence
/// that opens `cargo config get in DIR`: a reader thread that fails to start or ends without a
/// result, a failed capture or read, a run or an output past `limit`, an output of more than
/// [`CEILING`] bytes, a nonzero exit or a signal death of Cargo with its code or signal, and
/// printed bytes that are invalid UTF-8, invalid JSON, JSON with a repeated key or a JSON value
/// other than a table. Behind a reader thread that fails to start, `printed` sends Cargo SIGKILL
/// and waits for it with no bound.
pub(crate) fn printed(
    mut child: Child,
    limit: Duration,
    interrupt: &Interrupt,
) -> Result<Result<Object, String>, Interrupted> {
    let uncaptured = |error: &dyn std::fmt::Display| format!("was not captured: {error}");
    let late = || format!("did not end within {} seconds", limit.as_secs_f64());
    let cutoff = Instant::now().checked_add(limit);
    let (send, receive) = mpsc::channel();
    let stdout = child.stdout.take();
    let reader = thread::Builder::new().spawn(move || {
        let mut bytes = Vec::new();
        let read = match stdout {
            Some(stdout) => stdout
                .take(CEILING.saturating_add(1))
                .read_to_end(&mut bytes)
                .map(|_| bytes),
            None => Ok(bytes),
        };
        let _ = send.send(read);
    });
    if let Err(error) = reader {
        return match child.kill().and_then(|()| child.wait()) {
            Ok(_) => interrupt.check().map(|()| Err(uncaptured(&error))),
            Err(cleanup) => Ok(Err(uncaptured(&cleanup))),
        };
    }
    let output = match captured_within(child, limit, interrupt)? {
        Ok(Some(output)) => output,
        Ok(None) => return Ok(Err(late())),
        Err(error) => return Ok(Err(uncaptured(&error))),
    };
    let mut pause = FIRST_PAUSE;
    let read = loop {
        let left = cutoff.map(|cutoff| cutoff.saturating_duration_since(Instant::now()));
        let read = receive.recv_timeout(left.map_or(pause, |left| pause.min(left)));
        interrupt.check()?;
        match read {
            Err(RecvTimeoutError::Timeout) if left != Some(Duration::ZERO) => {
                pause = pause.saturating_mul(2).min(POLL);
            }
            read => break read,
        }
    };
    let bytes = match read {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(error)) => return Ok(Err(uncaptured(&error))),
        Err(RecvTimeoutError::Timeout) => return Ok(Err(late())),
        Err(RecvTimeoutError::Disconnected) => {
            return Ok(Err(uncaptured(
                &"the reader of its standard output ended without a result",
            )));
        }
    };
    if u64::try_from(bytes.len()).map_or(true, |read| read > CEILING) {
        return Ok(Err(format!(
            "printed more than {CEILING} bytes on standard output"
        )));
    }
    Ok(table(output.status, bytes))
}

/// `table` reads `printed`, the whole standard output of a Cargo that ended with `status`, as one
/// JSON table.
fn table(status: ExitStatus, printed: Vec<u8>) -> Result<Object, String> {
    let code = returncode(status);
    if code != 0 {
        let ended = if code < 0 {
            format!("died with signal {}", code.unsigned_abs())
        } else {
            format!("exited {code}")
        };
        return Err(format!(
            "{ended}; its standard error is withheld, since it can quote a configuration value"
        ));
    }
    let printed = String::from_utf8(printed)
        .map_err(|_| "printed bytes that are invalid UTF-8".to_owned())?;
    match json::parse_unique(&printed) {
        Ok(Value::Object(config)) => Ok(config),
        Ok(_) => Err("printed a JSON value other than a table".to_owned()),
        Err(json::UniqueError::Repeated(..)) => {
            Err("printed a table that repeats a key".to_owned())
        }
        Err(json::UniqueError::Syntax(error)) => Err(format!(
            "printed invalid JSON at byte {}: {}",
            error.offset(),
            error.reason()
        )),
    }
}
