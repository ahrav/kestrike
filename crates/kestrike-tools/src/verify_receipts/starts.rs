//! The verifier starts a tool of a tools binary through that binary's tool `bounded-start`, the
//! supervisor: the image, the top level, `bounded-start`, the limits of the start, `--`, the
//! tool's name and its words. The supervisor runs the tool in a session of its own under the
//! limit's seconds and passes on at most the limit's bytes of the tool's standard output.
//!
//! The supervisor's standard input is a pipe whose write end this process alone holds, and
//! through which it writes nothing, from the start until both of the supervisor's streams are
//! read to their end and the supervisor is reaped or its state is unknown. The supervisor stops
//! the tool's session when that pipe closes, so the end of this process ends the tool it started.
//! A start waits for the supervisor itself for the limit's seconds and [`SLACK`] more.

use std::ffi::{OsStr, OsString};
use std::num::NonZeroU32;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use super::shared::Crash;
use crate::bounded_start::{PREFIX, REAP, REFUSED};
use crate::process::{self, Interrupt, Interrupted};
use crate::text::{Text, text};

/// The link that names the image this process runs, also where a build replaced the file at the
/// image's path.
const SELF_IMAGE: &str = "/proc/self/exe";

const SUPERVISOR: &str = "bounded-start";

/// The wait for the supervisor behind the limit's seconds: the supervisor's reap of the tool's
/// session, which it bounds by [`REAP`], and as long again for its start and its writes.
pub const SLACK: Duration = Duration::from_secs(2 * REAP.as_secs());

/// The bounds of one start: the whole seconds the tool may run and the most bytes of its standard
/// output. Both fit the ranges the supervisor admits for `--seconds` and `--bytes` on a 64-bit
/// host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    seconds: NonZeroU32,
    bytes: u32,
}

impl Limit {
    pub const fn new(seconds: NonZeroU32, bytes: u32) -> Self {
        Self { seconds, bytes }
    }

    pub const fn seconds(self) -> u32 {
        self.seconds.get()
    }

    pub const fn bytes(self) -> u32 {
        self.bytes
    }
}

/// The bounds of one judgment of a lane's evidence: 300 seconds and a result of 64 MiB.
pub const REJUDGE: Limit = Limit::new(NonZeroU32::new(300).unwrap(), 64 << 20);

/// The end of a tool that exited by itself inside its bounds, as the supervisor passed it on: the
/// tool's exit code, its standard output, and its standard error, empty or one line of at most
/// [`crate::bounded_start::LINE`] bytes. Under exit 0 the standard output is whole. Exit 2 with
/// more than one line is the supervisor's refusal of its own arguments, and exit 125 is the
/// tool's own or a write of the supervisor that failed part way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ended {
    code: u8,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

impl Ended {
    pub fn code(&self) -> u8 {
        self.code
    }

    pub fn stdout(&self) -> &[u8] {
        &self.stdout
    }

    pub fn stderr(&self) -> &[u8] {
        &self.stderr
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Starts {
    image: PathBuf,
    top: PathBuf,
}

/// `Variable` pairs an environment variable's name with the value the supervisor sets, or `None`
/// for a variable the start removes. Every other variable is this process's.
pub type Variable<'a> = (&'a str, Option<&'a OsStr>);

impl Starts {
    /// `own` stores the kernel's link to the image this process runs, so [`Starts::run`] launches
    /// the verifier's own build even after the file at the image's path was replaced or removed.
    pub fn own(top: &Path) -> Self {
        Self::of(Path::new(SELF_IMAGE), top)
    }

    /// `of` stores `image` for [`Starts::run`] to launch with `top` as its first argument.
    pub fn of(image: &Path, top: &Path) -> Self {
        Self {
            image: image.to_owned(),
            top: top.to_owned(),
        }
    }

    pub fn top(&self) -> &Path {
        &self.top
    }

    /// `run` launches the supervisor for `tool` with `words` under `limit`, reads both supervisor
    /// output streams to EOF, reaps the supervisor and returns the tool's end. The supervisor
    /// inherits this process's working directory and its environment, changed by `environment`.
    /// The calling thread must be the only waiter that can reap the supervisor until `run`
    /// returns.
    ///
    /// # Errors
    ///
    /// Each crash opens with the tool and its words. `run` returns a crash in these cases:
    ///
    /// - If the calling process ignores `SIGCHLD` or sets `SA_NOCLDWAIT`, `run` returns before
    ///   spawning the supervisor.
    /// - The launch of the supervisor fails.
    /// - The supervisor exits with status 125 and a standard error that begins with
    ///   `bounded-start: `. The supervisor ends that way when the tool runs past
    ///   `limit.seconds()`, writes more than `limit.bytes()` to standard output, writes a second
    ///   line or a line of more than [`crate::bounded_start::LINE`] bytes to standard error,
    ///   leaves a stream open in a descendant, or a signal ends the tool. The supervisor also
    ///   reports a refused start this way.
    /// - A signal ends the supervisor.
    /// - The supervisor passes on more than `limit.bytes()` of standard output.
    /// - The supervisor still runs after `limit.seconds()` seconds plus [`SLACK`]. `run` kills
    ///   and reaps the supervisor; the tool's session can outlive that kill.
    /// - A poll of the supervisor, a read of one of its streams, the start of a reader thread, or
    ///   the kill or the wait at that deadline fails. `run` then closes the write end of the
    ///   supervisor's standard input and returns; a supervisor that still runs stops its tool at
    ///   that close, and stays unreaped behind a failed poll.
    pub fn run(
        &self,
        tool: &str,
        words: &[OsString],
        limit: Limit,
        environment: &[Variable<'_>],
    ) -> Result<Ended, Crash> {
        let crash = |reason: &str| crash(tool, words, reason);
        process::refuse_ignored_sigchld().map_err(|reason| crash(&reason))?;
        let mut command = Command::new(&self.image);
        command
            .arg(&self.top)
            .args([SUPERVISOR, "--seconds"])
            .arg(limit.seconds.to_string())
            .arg("--bytes")
            .arg(limit.bytes.to_string())
            .args(["--", tool])
            .args(words)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (name, value) in environment {
            match value {
                Some(value) => command.env(name, value),
                None => command.env_remove(name),
            };
        }
        let mut supervisor = command
            .spawn()
            .map_err(|error| crash(&format!("cannot start: {error}")))?;
        let wait = Duration::from_secs(u64::from(limit.seconds())).saturating_add(SLACK);
        let captured = process::captured_from(&mut supervisor, wait, &Interrupt::new());
        // Dropping the handle closes the write end of the supervisor's standard input.
        drop(supervisor);
        let output = match captured {
            Ok(Ok(Some(output))) => output,
            Ok(Ok(None)) => {
                return Err(crash(&format!(
                    "ran past its {} s and its supervisor past {} s more",
                    limit.seconds(),
                    SLACK.as_secs()
                )));
            }
            Ok(Err(error)) => return Err(crash(&format!("cannot be followed: {error}"))),
            Err(Interrupted(signal)) => {
                return Err(crash(&format!("was interrupted by signal {signal}")));
            }
        };
        let Some(code) = output.status.code() else {
            let signal = output.status.signal().unwrap_or_default();
            return Err(crash(&format!(
                "has no end: signal {signal} ended its supervisor"
            )));
        };
        let code = u8::try_from(code).map_err(|_| crash(&format!("has no exit code in {code}")))?;
        if code == REFUSED && output.stderr.starts_with(PREFIX.as_bytes()) {
            let reason = String::from_utf8_lossy(&output.stderr[PREFIX.len()..]);
            return Err(crash(&format!("was stopped: {}", reason.trim_end())));
        }
        if output.stdout.len() as u64 > u64::from(limit.bytes) {
            return Err(crash(&format!(
                "has no end: its supervisor passed on more than {} bytes",
                limit.bytes
            )));
        }
        Ok(Ended {
            code,
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    /// `output` returns the standard output of a [`Starts::run`] whose tool exited 0 with an
    /// empty standard error.
    ///
    /// # Errors
    ///
    /// `output` returns the crashes of [`Starts::run`]. For a tool that exits with another code
    /// or writes to standard error, the crash holds the exit code and the standard error.
    pub fn output(
        &self,
        tool: &str,
        words: &[OsString],
        limit: Limit,
        environment: &[Variable<'_>],
    ) -> Result<Vec<u8>, Crash> {
        let ended = self.run(tool, words, limit, environment)?;
        if ended.code != 0 || !ended.stderr.is_empty() {
            let said = Text::from(String::from_utf8_lossy(&ended.stderr).into_owned());
            let reason = format!(
                "ended with exit {} and standard error {}",
                ended.code,
                said.repr()
            );
            return Err(crash(tool, words, &reason));
        }
        Ok(ended.stdout)
    }
}

fn crash(tool: &str, words: &[OsString], reason: &str) -> Crash {
    let mut shown = Text::from(tool);
    for word in words {
        shown = text!(shown, " ", **word);
    }
    Crash::new(text!(shown, " ", *reason))
}
