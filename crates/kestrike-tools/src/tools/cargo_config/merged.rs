//! [`merged`] errors name `directory` and report the failure reason because Cargo's standard output
//! and standard error can hold a registry token or a URL with credentials.

use std::ffi::OsStr;
use std::io;
use std::process::Stdio;
use std::time::Duration;

use crate::environ::Environ;
use crate::git::spawned;
use crate::json::{self, Object, Value};
use crate::process::{Interrupt, captured_within, refuse_ignored_sigchld};
use crate::python::returncode;
use crate::text::Text;

/// Cargo has 60 seconds to print the configuration and close both streams.
pub(super) const LIMIT: Duration = Duration::from_secs(60);

/// `merged` returns the JSON table that `cargo [+TOOLCHAIN] -Zunstable-options config get --format
/// json` prints on standard output when started in `directory` under `environ` with
/// `RUSTC_BOOTSTRAP=1`, which makes a stable Cargo accept the `-Z` option.
///
/// # Errors
///
/// `merged` returns a sentence for an ignored SIGCHLD, a Cargo that fails to start, a failed
/// capture, a recorded signal, a run past `limit`, a nonzero exit or a signal death of Cargo, and
/// printed bytes that are invalid UTF-8, invalid JSON, JSON with a repeated key or a JSON value
/// other than a table. Each error names `directory` and reports the failure reason. If Cargo exits
/// unsuccessfully, the error includes its nonzero exit code or terminating signal.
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
            .stderr(Stdio::piped());
        Ok(())
    })
    .map_err(|error: io::Error| refused(format!("did not start: {error}")))?;
    let output = match captured_within(child, limit, &Interrupt::new()) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            return Err(refused(format!(
                "did not end within {} seconds",
                limit.as_secs_f64()
            )));
        }
        Ok(Err(error)) => return Err(refused(format!("was not captured: {error}"))),
        Err(stop) => return Err(refused(format!("was interrupted by signal {}", stop.0))),
    };
    let code = returncode(output.status);
    if code != 0 {
        let ended = if code < 0 {
            format!("died with signal {}", code.unsigned_abs())
        } else {
            format!("exited {code}")
        };
        return Err(refused(format!(
            "{ended}; its standard error is withheld, since it can quote a configuration value"
        )));
    }
    let printed = String::from_utf8(output.stdout)
        .map_err(|_| refused("printed bytes that are invalid UTF-8".to_owned()))?;
    match json::parse_unique(&printed) {
        Ok(Value::Object(config)) => Ok(config),
        Ok(_) => Err(refused(
            "printed a JSON value other than a table".to_owned(),
        )),
        Err(json::UniqueError::Repeated(..)) => {
            Err(refused("printed a table that repeats a key".to_owned()))
        }
        Err(json::UniqueError::Syntax(error)) => Err(refused(format!(
            "printed invalid JSON at byte {}: {}",
            error.offset(),
            error.reason()
        ))),
    }
}
