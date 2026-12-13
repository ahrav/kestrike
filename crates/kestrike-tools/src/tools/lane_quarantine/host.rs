//! The surroundings of a quarantine run: the directory its commands start in, its environment,
//! the host's names and the start of a command with both of its streams captured.
//!
//! [`started`] hands each command the environment it is given, each name once with its first
//! value. On Linux it finds a program named without a `/` along the `PATH` of that environment,
//! one candidate path a try in the order of the entries, and a candidate the kernel refuses
//! with `ENOEXEC` fails the start.

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};

use crate::environ::Environ;
use crate::python::returncode;
use crate::text::Text;

/// A command to start: its words, the variables set over the environment it is handed, and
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
/// two streams. The child's environment is `environ` with the start's pinned variables set over
/// it. A start whose `defaults` is unset goes through [`crate::git::spawned`], and one whose
/// `defaults` is set through [`defaulted`].
///
/// # Errors
///
/// `started` returns the errors of [`crate::git::spawned`] and of [`defaulted`], which hold the
/// error of a program that cannot start, and the error of a failed read of a stream or of a
/// failed wait.
pub fn started(top: &Path, environ: &Environ, start: &Start<'_>) -> io::Result<Ended> {
    let set = |command: &mut Command| {
        command
            .args(&start.words[1..])
            .current_dir(top)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in start.pinned {
            command.env(name, value);
        }
        Ok(())
    };
    let program = &start.words[0];
    let child = if start.defaults {
        defaulted(environ, program, set)
    } else {
        crate::git::spawned(environ, program, set)
    };
    let output = child?.wait_with_output()?;
    Ok(Ended {
        code: returncode(output.status),
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

/// `defaulted` starts `program` with `environ` as its environment and the settings of `set`,
/// and the child sets SIGINT and SIGTERM to their default actions ahead of the program,
/// whatever actions this process holds for them. `set` gives the command its arguments, its
/// streams, its working directory and further variables, and leaves its `arg0` and the clearing
/// of its environment as they are.
///
/// The signal hook moves the standard library's start to `fork`, so on Linux the hook of
/// `process::exec_last` runs the program behind it: the child tries each candidate path of
/// `program` along the command's `PATH`, in the order of the entries, and reports a file the
/// kernel refuses with `ENOEXEC` as the start's error. While `set` leaves `PATH` as `environ`
/// holds it, these are the candidates [`crate::git::spawned`] tries for `program` in `environ`.
/// On another target the standard library runs the program behind the signal hook and searches
/// the child's `PATH`.
///
/// # Errors
///
/// `defaulted` returns the error of `set`, on Linux the errors of `process::exec_last`, and the
/// error of the start, which holds the error of a failed hook.
fn defaulted(
    environ: &Environ,
    program: &OsStr,
    set: impl FnOnce(&mut Command) -> io::Result<()>,
) -> io::Result<Child> {
    let mut command = Command::new(program);
    command.env_clear();
    crate::environ::give(&mut command, environ);
    set(&mut command)?;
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
    #[cfg(target_os = "linux")]
    crate::process::exec_last(&mut command, crate::process::Environment::Cleared)?;
    command.spawn()
}

/// The host's name and its machine, each decoded as a path is.
///
/// # Errors
///
/// `names` returns the error of a failed `uname`.
pub fn names() -> io::Result<(Text, Text)> {
    #[cfg(target_os = "linux")]
    {
        let [_, node, _, _, machine, _] = crate::hardware_host::Kernel::words()?;
        Ok((node, machine))
    }
    #[cfg(not(target_os = "linux"))]
    Err(io::ErrorKind::Unsupported.into())
}
