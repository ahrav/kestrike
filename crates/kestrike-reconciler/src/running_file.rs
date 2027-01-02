//! The read-only word `running-file`: which file the unit's main process executes at the word's read, and the
//! SHA-256 of each executable the deployment can start, the file at the unit's path and each kept file the
//! command line names.
//!
//! [`lines`] makes the word's whole text and its status, [`word`] hands both to standard output, and
//! [`manager`] asks the service manager, which is the one program the word starts.
//!
//! ```text
//! running invocation=<id> pid=<n> executable-sha256=<digest>
//! can-start from=unit executable-sha256=<digest> path=<path>
//! can-start from=kept executable-sha256=<digest> path=<path>
//! ```
//!
//! A digest is 64 lowercase hexadecimal digits, and a path is spelled by `kestrike::bind::escaped_path`. A
//! digest that was not read reads `executable-sha256=unread cause=<cause>`, the cause on one line, with the
//! path behind it where the word knows one. No line holds a time, so a second run prints equal lines while the
//! same invocation runs, its main process executes the same file and no file changes.
//!
//! RUNNING-BOUND: the word asks the manager twice and reads `/proc/<pid>/exe`, the file that the unit's main
//! process executes at the read, between the two replies. It prints that digest, the invocation and the process
//! ID only where the two replies are equal byte for byte and read an active unit, a process ID above 0 and an
//! invocation of 32 lowercase hexadecimal digits. For a unit whose main process is the program itself, as the
//! shipped unit's is, that file is the one the service was started from: the shipped unit is of `Type=exec`,
//! which the manager reads as active only behind the main process's `execve` of the program, and the word
//! binds an active unit alone. The sentence rests on that reading and on no start that counted: a start that
//! the manager did not count as made, of a file that could not be executed or of a program that ended before
//! the manager read its `execve`, leaves the unit in another state, which the word refuses. A unit of
//! `Type=simple` reads active from the manager's fork on, so in the instant ahead of the `execve` its main
//! process can still execute the manager's own file, and the line then states that file at status 0. Both
//! types are stated as `systemd.service(5)` and the manager's source at its tag `v252` give them: no case
//! starts a unit under a service manager. Where the main process executed
//! another file under the same invocation the line states that file, and where it is a wrapper that runs the
//! program as its child the line states the wrapper's file, or its interpreter's. Two equal replies bind the
//! running file alone: the file at a path can be replaced between a reply and its read.
//!
//! STARTS-NOTHING-IT-NAMES: the word opens each file it names for reading and starts none. A named path is
//! pinned with its last name unfollowed (`file::named`) and read through the pin, so a link there and an entry
//! that is no regular file read `unread`. The word writes no file, takes no lock, opens neither the
//! configuration nor the state directory and sends no request to the store. Behind a line that reads `unread`
//! it still reads every other file it can name.

use std::io;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike::bind::escaped_path;
use kestrike::failover::report::executable_sha256;
use kestrike::failover::rollout::print::Entry;

use crate::{cli, file};

/// The service manager's program, by its absolute path: the word searches no `PATH`.
pub(crate) const MANAGER: &str = "/usr/bin/systemctl";

/// The unit's name, which the service's user and its group bear as well.
pub(crate) const NAME: &str = "kestrike-reconciler";

/// The words behind [`MANAGER`]: the four properties of the unit that the word reads, in one reply.
const SHOW: [&str; 10] = [
    "show",
    "-p",
    "ActiveState",
    "-p",
    "MainPID",
    "-p",
    "InvocationID",
    "-p",
    "ExecStart",
    NAME,
];

/// A digest that was read, or the cause that kept it from being read.
type Digest = Result<[u8; 32], String>;

/// The command that gives `program` its `words`: an empty environment, no standard input, and the standard
/// error of the word itself, so a line of the program's own stands beside the word's. Its caller sets the
/// standard output.
pub(crate) fn asking(program: &str, words: &[&str]) -> Command {
    let mut command = Command::new(program);
    command
        .args(words)
        .env_clear()
        .stdin(Stdio::null())
        .stderr(Stdio::inherit());
    command
}

/// The reply `program` printed, from how its run `ended`, or the cause that kept a reply from being read, which
/// names the program: the system's error for a run that returned no output, a status other than 0 and a reply
/// outside UTF-8. A run returns no output where the program did not start and, behind a start that held, where
/// the read of its output or the wait for its end failed, as the wait does in a process that ignores `SIGCHLD`:
/// the cause states the error and not which of them it was.
pub(crate) fn replied(program: &str, ended: io::Result<Output>) -> Result<String, String> {
    let output = ended.map_err(|error| format!("{program}: {error}"))?;
    if !output.status.success() {
        return Err(format!("{program} ended with {}", output.status));
    }
    String::from_utf8(output.stdout).map_err(|_| format!("{program} printed a reply outside UTF-8"))
}

/// One reply of the service manager for the unit `kestrike-reconciler`: what `/usr/bin/systemctl show` prints
/// for its `ActiveState`, `MainPID`, `InvocationID` and `ExecStart` ([`asking`]). The call waits for the
/// program's end and sets no bound on its time.
///
/// # Errors
///
/// The cause that kept a reply from being read ([`replied`]).
pub fn manager() -> Result<String, String> {
    replied(MANAGER, asking(MANAGER, &SHOW).output())
}

/// The value of the one line `<name>=<value>` of `reply`, or none where no line or more than one opens so.
pub(crate) fn value<'a>(reply: &'a str, name: &str) -> Option<&'a str> {
    let mut values = (reply.lines()).filter_map(|line| line.strip_prefix(name)?.strip_prefix('='));
    match (values.next(), values.next()) {
        (Some(value), None) => Some(value),
        _ => None,
    }
}

/// Whether `id` is an invocation as the service manager names one: 32 lowercase hexadecimal digits.
pub(crate) fn invocation(id: &str) -> bool {
    let digit = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    id.len() == 32 && id.bytes().all(digit)
}

/// The invocation and the process ID that `reply` states for a unit that runs (RUNNING-BOUND).
///
/// # Errors
///
/// The cause for which the reply names no running process: the first of its `ActiveState`, `MainPID` and
/// `InvocationID` that reads otherwise, as the reply's line states it.
fn bound(reply: &str) -> Result<(&str, u32), String> {
    let stated = |name: &str| {
        let none = format!("the service manager's reply holds no single {name}= line");
        value(reply, name).ok_or(none)
    };
    let state = stated("ActiveState")?;
    if state != "active" {
        return Err(format!("ActiveState={state}"));
    }
    let pid = stated("MainPID")?;
    let number = pid.parse::<u32>().ok();
    let Some(number) = number.filter(|number| *number > 0 && number.to_string() == pid) else {
        return Err(format!("MainPID={pid}"));
    };
    let id = stated("InvocationID")?;
    if !invocation(id) {
        return Err(format!("InvocationID={id}"));
    }
    Ok((id, number))
}

/// The path of the unit's executable as `reply` states it: the text between `ExecStart={ path=` and
/// ` ; argv[]=`, where the reply holds `path=` exactly once. A unit that the manager does not hold prints no
/// `ExecStart=` line, and one with several commands prints `path=` for each.
fn unit_path(reply: &str) -> Option<&Path> {
    if reply.matches("path=").count() != 1 {
        return None;
    }
    let (_, rest) = reply.split_once("ExecStart={ path=")?;
    let (path, _) = rest.split_once(" ; argv[]=")?;
    Some(Path::new(path))
}

/// The SHA-256 of the regular file at the named `path`, pinned with its last name unfollowed and read through
/// the pin (STARTS-NOTHING-IT-NAMES).
fn named(path: &Path) -> Digest {
    let pin = file::named(path).map_err(|error| error.to_string())?;
    let through = format!("/proc/thread-self/fd/{}", pin.as_raw_fd());
    executable_sha256(Path::new(&through)).map_err(|error| error.to_string())
}

/// The digest's field of a line: `executable-sha256=` and the digest, or `unread` there with the cause on one
/// line, each control character of it as a blank.
fn stated(digest: &Digest) -> String {
    match digest {
        Ok(digest) => {
            let (digest, rows) = (*digest, Vec::new());
            Entry { digest, rows }.digest_line()
        }
        Err(cause) => {
            let blank = |c: char| if c.is_control() { ' ' } else { c };
            let cause: String = cause.chars().map(blank).collect();
            format!("executable-sha256=unread cause={cause}")
        }
    }
}

/// The line of an executable the deployment can start, from the unit or from the kept files, with whether its
/// digest was read.
fn can_start(from: &str, path: &Path) -> (String, bool) {
    let digest = named(path);
    let line = format!(
        "can-start from={from} {} path={}\n",
        stated(&digest),
        escaped_path(path)
    );
    (line, digest.is_ok())
}

/// The word's whole text and its status over the kept files `kept`, in the command line's order. `ask` returns
/// one reply of the service manager, or the cause that kept it from being read, and is called twice: ahead of
/// the read of the running file and behind it, also where the first reply names no running process
/// (RUNNING-BOUND). The unit's path is taken from the second reply.
///
/// The status is `cli::EXIT_OK` where every digest was read and `cli::EXIT_OPEN` where one reads `unread`.
pub fn lines(kept: &[PathBuf], mut ask: impl FnMut() -> Result<String, String>) -> (String, u8) {
    let first = ask();
    let image = first.as_deref().map_err(String::clone).and_then(|reply| {
        let (invocation, pid) = bound(reply)?;
        let read = executable_sha256(Path::new(&format!("/proc/{pid}/exe")));
        let named = format!(" invocation={invocation} pid={pid}");
        Ok((named, read.map_err(|error| error.to_string())))
    });
    let second = ask();
    let unbound = |cause: String| (String::new(), Err(cause));
    let (named, running) = match (&first, &second) {
        (Ok(_), Err(cause)) => unbound(cause.clone()),
        (Ok(first), Ok(second)) if first != second => {
            unbound("the service manager's two replies differ".to_owned())
        }
        _ => image.unwrap_or_else(unbound),
    };
    let mut read = running.is_ok();
    let mut text = format!("running{named} {}\n", stated(&running));
    let unit = second.as_deref().map_err(String::clone).and_then(|reply| {
        unit_path(reply).ok_or("the service manager's reply names no single path".to_owned())
    });
    let unit = match unit {
        Ok(path) => can_start("unit", path),
        Err(cause) => {
            let line = format!("can-start from=unit {}\n", stated(&Err(cause)));
            (line, false)
        }
    };
    let kept = kept.iter().map(|path| can_start("kept", path));
    for (line, digest) in [unit].into_iter().chain(kept) {
        text.push_str(&line);
        read &= digest;
    }
    let code = if read { cli::EXIT_OK } else { cli::EXIT_OPEN };
    (text, code)
}

/// Runs the word: writes the text of [`lines`] to standard output and returns the status to end with, which
/// is that of [`lines`], or `cli::EXIT_OPEN` where standard output refused the text (`cli::reported`).
pub fn word(kept: &[PathBuf], ask: impl FnMut() -> Result<String, String>) -> u8 {
    let (text, code) = lines(kept, ask);
    cli::reported(text.as_bytes(), code, format_args!(""))
}

#[cfg(test)]
#[path = "running_file_tests.rs"]
mod tests;
