//! `cleared -- COMMAND [ARGUMENT ...]` replaces the tool's process with COMMAND. COMMAND inherits
//! only the [`KEPT`] variables set in the tool's environment.
//!
//! COMMAND keeps the tool's working directory and its three streams, and its exit code is the
//! one the tool's caller reads. `Command::exec` restores the default SIGPIPE action.

use std::env;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use crate::process::{Environment, exec_last};
use crate::tools::json_field::document::Stop;

/// The variables `cleared` passes from its own environment to its command.
pub const KEPT: [&str; 7] = [
    "PATH",
    "HOME",
    "TMPDIR",
    "PIP_CONFIG_FILE",
    "CC",
    "CFLAGS",
    "LDFLAGS",
];

/// `cleared` returns where the start of `command` fails.
///
/// # Errors
///
/// The `Stop` holds exit code 127 where the start fails with `ENOENT` and 126 for every other
/// error. The diagnostic names `command` and includes the OS error.
pub fn cleared(command: &OsStr, arguments: &[OsString]) -> Result<String, Stop> {
    let mut start = Command::new(command);
    start.args(arguments).env_clear();
    for name in KEPT {
        if let Some(value) = env::var_os(name) {
            start.env(name, value);
        }
    }
    let error = match exec_last(&mut start, Environment::Cleared) {
        Ok(()) => start.exec(),
        Err(error) => error,
    };
    let code = if error.kind() == io::ErrorKind::NotFound {
        127
    } else {
        126
    };
    let reason = format!(
        "{} cannot be started: {error}",
        Path::new(command).display()
    );
    Err(Stop {
        code,
        ..Stop::refused(reason)
    })
}
