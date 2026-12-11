//! The surroundings of a quarantine run: the directory its commands start in, its environment,
//! the host's names and the start of a command with both of its streams captured.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::python::returncode;
use crate::text::Text;

/// A command to start: its words, the variables set over the inherited environment, and
/// whether the child starts with SIGINT and SIGTERM at their default actions.
pub struct Start<'s> {
    pub words: &'s [OsString],
    pub pinned: &'s [(String, OsString)],
    pub defaults: bool,
}

/// How a started command ended.
pub struct Ended {
    /// The exit code, or a signal's number below zero.
    pub code: i32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// The surroundings of a quarantine run.
pub struct Host<'h> {
    /// The directory the lane's relative paths start from.
    pub top: &'h Path,
    pub env: &'h dyn Fn(&str) -> Option<OsString>,
    /// Starts a command and waits for it.
    pub start: &'h dyn Fn(&Start<'_>) -> io::Result<Ended>,
    /// The host's name and its machine, as `uname` gives them.
    pub names: &'h dyn Fn() -> io::Result<(Text, Text)>,
}

/// `started` runs `start` in `top` with the null device as its standard input and captures its
/// two streams. The child's environment is this process's, or `environment` alone where one is
/// given, with the start's pinned variables set over it.
///
/// # Errors
///
/// `started` returns the error of a program that cannot start or of a failed wait.
pub fn started(
    top: &Path,
    start: &Start<'_>,
    environment: Option<&[(OsString, OsString)]>,
) -> io::Result<Ended> {
    let mut command = Command::new(&start.words[0]);
    command
        .args(&start.words[1..])
        .current_dir(top)
        .stdin(Stdio::null());
    if let Some(environment) = environment {
        command.env_clear();
        command.envs(environment.iter().map(|(name, value)| (name, value)));
    }
    for (name, value) in start.pinned {
        command.env(name, value);
    }
    if start.defaults {
        // SAFETY: the hook runs in the forked child ahead of `exec` and calls `signal` alone,
        // which is async-signal-safe, with constant arguments; it allocates nothing and takes
        // no lock.
        unsafe {
            command.pre_exec(|| {
                for signal in [libc::SIGINT, libc::SIGTERM] {
                    if libc::signal(signal, libc::SIG_DFL) == libc::SIG_ERR {
                        return Err(io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }
    let output = command.output()?;
    Ok(Ended {
        code: returncode(output.status),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

/// The host's name and its machine, each decoded as a path is.
///
/// # Errors
///
/// `names` returns the error of a failed `uname`.
pub fn names() -> io::Result<(Text, Text)> {
    // SAFETY: all-zero bytes are a valid `utsname`, which `uname` fills; it outlives the call.
    let mut name: libc::utsname = unsafe { std::mem::zeroed() };
    // SAFETY: `name` is a writable `utsname` that outlives the call.
    if unsafe { libc::uname(&mut name) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let word = |field: &[libc::c_char]| {
        let bytes: Vec<u8> = field
            .iter()
            .take_while(|&&byte| byte != 0)
            .map(|&byte| u8::from_ne_bytes(byte.to_ne_bytes()))
            .collect();
        Text::from_os(OsStr::from_bytes(&bytes))
    };
    Ok((word(&name.nodename), word(&name.machine)))
}
