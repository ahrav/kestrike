//! The verifier starts a tool of a tools binary through that binary's tool `bounded-start`, the
//! supervisor: the image, the top level, `bounded-start`, the limits of the start, `--`, the
//! tool's name and its words. The supervisor runs the tool in a session of its own under the
//! limit's seconds and passes on at most the limit's bytes of the tool's standard output.
//!
//! The supervisor leads a process group of its own, so a signal sent to this process's group
//! reaches this process and leaves the supervisor to stop the tool.
//!
//! The supervisor's standard input is a pipe whose write end this process alone holds, and
//! through which it writes nothing, from the start until both of the supervisor's streams are
//! read to their end and the supervisor is reaped, its state is unknown, or [`Starts::run`]
//! ends the start early. The supervisor stops the tool's session when that pipe closes, so the
//! end of this process ends the tool it started. A start waits for the supervisor itself for
//! the limit's seconds and [`SLACK`] more.
//!
//! [`Starts::run`] ends a start early at a signal that [`Terminations::recorded`] returns and at
//! the end of that wait. It then closes the write end of the supervisor's standard input, waits
//! up to [`SLACK`] for the supervisor's exit. A supervisor that still runs then has not stopped
//! its tool, so the start sends the supervisor SIGSTOP, waits until it reads as stopped, sends
//! SIGKILL to the process group of each of its children, the tool's session among them, then
//! to the supervisor, and waits up to [`GRACE`] for the supervisor's exit. A supervisor that
//! does not read as stopped gets the SIGKILL alone, and the crash says that no group was
//! killed.

use std::ffi::{OsStr, OsString};
use std::io;
use std::num::NonZeroU32;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::contract::untraced;
use super::register::try_strict_json;
use super::shared::Crash;
use super::terminations::Terminations;
use crate::bounded_start::{PREFIX, REAP, REFUSED};
use crate::environ::{self, Environ};
use crate::git::REPOSITORY_VARIABLES;
use crate::json::Value;
use crate::process::{self, FIRST_PAUSE, GRACE, POLL};
use crate::text::{Text, text};

/// The start-up files of a shell that a caller's environment may name. A Bash that is not
/// interactive runs the file `BASH_ENV` names ahead of its script's first line, and an
/// interactive `sh` the file `ENV` names. No tool of a start inherits them, and no child of
/// the command `row`: such a file can export each variable that a start or that command took
/// out or set.
pub(super) const STARTUP_FILES: [&str; 2] = ["BASH_ENV", "ENV"];

/// The link that names the image this process runs, also where a build replaced the file at the
/// image's path.
const SELF_IMAGE: &str = "/proc/self/exe";

const SUPERVISOR: &str = "bounded-start";

/// The wait for the supervisor behind the limit's seconds: the supervisor's reap of the tool's
/// session, which it bounds by [`REAP`], and as long again for its start and its writes.
/// `stopped` waits as long for the supervisor's exit after closing its standard input.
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

    /// `output` returns the standard output of this end where the tool exited 0 with an empty
    /// standard error. `tool` and `words` name the start in the crash.
    ///
    /// # Errors
    ///
    /// For a tool that exited with another code or wrote to standard error, the crash holds
    /// the exit code and the standard error.
    pub fn output(self, tool: &str, words: &[OsString]) -> Result<Vec<u8>, Crash> {
        if self.code != 0 || !self.stderr.is_empty() {
            let said = Text::from(String::from_utf8_lossy(&self.stderr).into_owned());
            let reason = format!(
                "ended with exit {} and standard error {}",
                self.code,
                said.repr()
            );
            return Err(crash(tool, words, &reason));
        }
        Ok(self.stdout)
    }

    /// `json` reads [`Ended::output`] as UTF-8 and as strict JSON through
    /// [`try_strict_json`], in one parse. The inner error is the reason the output is no such
    /// document.
    ///
    /// # Errors
    ///
    /// `json` returns the crash of [`Ended::output`], and the crash `<tool> <words> printed an
    /// output whose read found no room: <n> more bytes do not fit in memory` where the
    /// parser's allocator refuses a reservation, a crash of [`Crash::no_room`].
    pub fn json(self, tool: &str, words: &[OsString]) -> Result<Result<Value, String>, Crash> {
        let printed = self.output(tool, words)?;
        let no_room = |unfit| {
            let reason = format!("printed an output whose read found no room: {unfit}");
            Crash::no_room(worded(tool, words, &reason))
        };
        match str::from_utf8(&printed) {
            Ok(text) => try_strict_json(text).map_err(no_room),
            Err(error) => Ok(Err(error.to_string())),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Starts {
    image: PathBuf,
    top: PathBuf,
}

/// `Variable` pairs an environment variable's name with the value the supervisor sets, or `None`
/// for a variable the start removes. Every other variable is this process's, but for those
/// that [`Starts::run`] takes out or sets for every start.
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
    /// leads a new process group and inherits this process's working directory and its
    /// environment, with three changes ahead of those of `environment`. It holds no variable
    /// of [`REPOSITORY_VARIABLES`], so the tool and each Git child of it read the checkout
    /// that the start names and no repository, work tree, index or object store of a caller's
    /// naming. It holds no variable of [`STARTUP_FILES`], so a shell that a child of the tool
    /// starts runs no file of the caller's. And each target of Git's second tracing that this
    /// process leaves unset or empty is set off, by [`untraced`], so a Git child of the tool
    /// writes no trace to a target that a Git configuration names; a target that the
    /// process's environment names stays the caller's.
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
    /// - `Terminations::recorded` returns a signal: before the launch, where `run` then starts
    ///   nothing, or at a poll of `followed`.
    /// - `followed` returns `Cut::Late` after `limit.seconds()` seconds plus [`SLACK`].
    /// - `followed` returns `Cut::Readers`.
    /// - A poll of the supervisor fails. `run` then closes the write end of the supervisor's
    ///   standard input and returns immediately, so a supervisor that still runs stays unreaped
    ///   and stops its tool at that close.
    ///
    /// When `followed` returns `Cut::Signal`, `Cut::Late`, or `Cut::Readers`, `run`
    /// calls `stopped`, and the crash ends with where `stopped` left the supervisor: reaped at
    /// the close of its standard input ([`AT_CLOSE`]), reaped behind a SIGKILL, unreaped, or
    /// the error of the stop.
    pub fn run(
        &self,
        tool: &str,
        words: &[OsString],
        limit: Limit,
        environment: &[Variable<'_>],
    ) -> Result<Ended, Crash> {
        let crash = |reason: &str| crash(tool, words, reason);
        process::refuse_ignored_sigchld().map_err(|reason| crash(&reason))?;
        if let Some(signal) = Terminations::recorded() {
            return Err(crash(&Cut::Signal(signal).reason(limit)));
        }
        let mut inherited: Environ = std::env::vars_os().collect();
        for name in REPOSITORY_VARIABLES.iter().chain(&STARTUP_FILES) {
            environ::remove(&mut inherited, name);
        }
        untraced(&mut inherited);
        let mut command = Command::new(&self.image);
        command
            .env_clear()
            .envs(inherited.iter().map(|(name, value)| (name, value)))
            .arg(&self.top)
            .args([SUPERVISOR, "--seconds"])
            .arg(limit.seconds.to_string())
            .arg("--bytes")
            .arg(limit.bytes.to_string())
            .args(["--", tool])
            .args(words)
            .process_group(0)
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
        let followed = followed(&mut supervisor, wait);
        let output = match followed {
            Ok(output) => output,
            Err(cut @ Cut::Poll(_)) => return Err(crash(&cut.reason(limit))),
            Err(cut) => {
                let left = match stopped(&mut supervisor) {
                    Ok(Left::AtClose) => AT_CLOSE.to_owned(),
                    Ok(Left::AtKill) => format!(
                        "; its supervisor ended at a SIGKILL {} s behind that close",
                        SLACK.as_secs()
                    ),
                    Ok(Left::Unreaped) => format!(
                        "; its supervisor is unreaped {} s behind a SIGKILL",
                        GRACE.as_secs()
                    ),
                    Err(error) => format!("; its supervisor's stop failed: {error}"),
                };
                return Err(crash(&format!("{}{left}", cut.reason(limit))));
            }
        };
        // Dropping the handle closes the write end of the supervisor's standard input.
        drop(supervisor);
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
        self.run(tool, words, limit, environment)?
            .output(tool, words)
    }

    /// `json` reads the standard output of [`Starts::output`] as UTF-8 and as strict JSON
    /// through [`try_strict_json`], in one parse. The inner error is the reason the output is
    /// no such document, which the caller reports as what the tool printed.
    ///
    /// # Errors
    ///
    /// `json` returns the crashes of [`Starts::output`]. Where the parser's allocator refuses
    /// a reservation it returns the crash `<tool> <words> printed an output whose read found
    /// no room: <n> more bytes do not fit in memory`: such a read says nothing of what the
    /// tool printed, so no caller reports it as an output of another form.
    pub fn json(
        &self,
        tool: &str,
        words: &[OsString],
        limit: Limit,
        environment: &[Variable<'_>],
    ) -> Result<Result<Value, String>, Crash> {
        self.run(tool, words, limit, environment)?.json(tool, words)
    }
}

fn crash(tool: &str, words: &[OsString], reason: &str) -> Crash {
    Crash::new(worded(tool, words, reason))
}

/// `worded` is the sentence of a start's crash: the tool, its words and the reason.
fn worded(tool: &str, words: &[OsString], reason: &str) -> Text {
    let mut shown = Text::from(tool);
    for word in words {
        shown = text!(shown, " ", **word);
    }
    text!(shown, " ", *reason)
}

/// The tail of a crash whose supervisor exited at the close of its standard input, so it stopped
/// its tool.
pub const AT_CLOSE: &str = "; its supervisor ended at the close of its standard input";

/// Where [`stopped`] left the supervisor: reaped at the close of its standard input, reaped
/// behind the SIGKILL, or unreaped [`GRACE`] behind the SIGKILL.
enum Left {
    AtClose,
    AtKill,
    Unreaped,
}

/// Why [`followed`] returned without the supervisor's output.
enum Cut {
    /// The signal [`Terminations::recorded`] returned.
    Signal(i32),
    /// The wait passed.
    Late,
    /// Signal-mask setup or restoration, reader-thread startup, or a stream read failed.
    Readers(io::Error),
    /// `try_wait` failed, so the supervisor's state is unknown.
    Poll(io::Error),
}

impl Cut {
    fn reason(&self, limit: Limit) -> String {
        match self {
            Self::Signal(signal) => format!("was interrupted by signal {signal}"),
            Self::Late => format!(
                "ran past its {} s and its supervisor past {} s more",
                limit.seconds(),
                SLACK.as_secs()
            ),
            Self::Readers(error) | Self::Poll(error) => format!("cannot be followed: {error}"),
        }
    }
}

/// `followed` starts one reader thread for stdout and one for stderr, with
/// [`process::SIGNALS`] blocked in both threads, and polls until `try_wait` has reported the
/// supervisor's exit and both readers have finished. It keeps a reported status across polls.
/// Between polls it pauses for [`FIRST_PAUSE`], doubling up to [`POLL`].
///
/// # Errors
///
/// Each poll that finds the supervisor running or a reader unfinished returns
/// [`Cut::Signal`] if [`Terminations::recorded`] returns a signal, and otherwise [`Cut::Late`]
/// once `wait` has elapsed from the clock reading taken after reader setup; a `wait` that the
/// monotonic clock cannot add to its reading never passes. Both error paths drop the reader
/// handles, detaching any unfinished readers. `followed` returns [`Cut::Readers`] if a thread
/// cannot start, if the calling thread's mask cannot be changed or set back, or if a finished
/// reader returns a read error, and [`Cut::Poll`] if `try_wait` fails.
fn followed(supervisor: &mut Child, wait: Duration) -> Result<Output, Cut> {
    let (out, err) = process::blocked(|| {
        let out = process::drain(supervisor.stdout.take())?;
        Ok((out, process::drain(supervisor.stderr.take())?))
    })
    .and_then(|readers| readers)
    .map_err(Cut::Readers)?;
    let cutoff = Instant::now().checked_add(wait);
    let mut status = None;
    let mut pause = FIRST_PAUSE;
    loop {
        if status.is_none() {
            status = supervisor.try_wait().map_err(Cut::Poll)?;
        }
        if let Some(status) = status
            && out.is_finished()
            && err.is_finished()
        {
            let stdout = process::joined(out).map_err(Cut::Readers)?;
            let stderr = process::joined(err).map_err(Cut::Readers)?;
            return Ok(Output {
                status,
                stdout,
                stderr,
            });
        }
        if let Some(signal) = Terminations::recorded() {
            return Err(Cut::Signal(signal));
        }
        if cutoff.is_some_and(|cutoff| Instant::now() >= cutoff) {
            return Err(Cut::Late);
        }
        thread::sleep(pause);
        pause = (pause * 2).min(POLL);
    }
}

/// `stopped` closes the write end of `supervisor`'s standard input and polls for its exit for up
/// to [`SLACK`]. If the supervisor still runs then, `stopped` calls [`kill_tools`], sends the
/// supervisor SIGKILL and polls for up to [`GRACE`] more. It returns which poll reaped the
/// supervisor, or that none did. A supervisor that an earlier poll reaped makes `stopped` return
/// [`Left::AtClose`] at the first check because `try_wait` returns the stored status.
///
/// The caller must be the supervisor's only waiter, so the id that `kill` signals names the
/// supervisor until a poll of `stopped` reaps it.
///
/// # Errors
///
/// `stopped` returns the error of a failed poll or of the kill, and behind the supervisor's kill
/// and the poll for its exit the error of [`kill_tools`].
fn stopped(supervisor: &mut Child) -> io::Result<Left> {
    drop(supervisor.stdin.take());
    if process::exited_within(supervisor, SLACK, None)?.is_some() {
        return Ok(Left::AtClose);
    }
    let tools = kill_tools(supervisor.id());
    supervisor.kill()?;
    let reaped = process::exited_within(supervisor, GRACE, None)?.is_some();
    tools.map_err(|error| io::Error::other(format!("its tool may run on: {error}")))?;
    Ok(if reaped { Left::AtKill } else { Left::Unreaped })
}

/// The longest wait for a supervisor to read as stopped behind its SIGSTOP.
const STOPPING: Duration = Duration::from_secs(2);

/// `settled` polls for up to `bound` until every thread of the process `pid` reads as stopped or
/// exited: the state `T`, `Z` or `X` behind the command's closing parenthesis in each
/// `/proc/<pid>/task/<thread>/stat`. A stopped process reaps no child, so the ids of its
/// children name them while it stands stopped. It returns whether they all read so inside
/// `bound`.
///
/// # Errors
///
/// `settled` returns the error of the listing of the threads. A thread whose record is absent
/// has exited. A record that cannot be read for another reason, or that holds no state behind
/// a closing parenthesis, reads as a thread that runs.
pub(super) fn settled(pid: u32, bound: Duration) -> io::Result<bool> {
    settled_under(Path::new(&format!("/proc/{pid}/task")), bound)
}

/// `settled_under` is [`settled`] for the directory `tasks` of a process's threads.
pub(super) fn settled_under(tasks: &Path, bound: Duration) -> io::Result<bool> {
    let cutoff = Instant::now().checked_add(bound);
    loop {
        let mut stopped = true;
        for thread in std::fs::read_dir(tasks)? {
            stopped &= match std::fs::read_to_string(thread?.path().join("stat")) {
                Ok(record) => {
                    let state = record
                        .rsplit_once(") ")
                        .and_then(|(_, fields)| fields.chars().next());
                    matches!(state, Some('T' | 'Z' | 'X'))
                }
                Err(error) => error.kind() == io::ErrorKind::NotFound,
            };
        }
        if stopped {
            return Ok(true);
        }
        if cutoff.is_none_or(|cutoff| Instant::now() >= cutoff) {
            return Ok(false);
        }
        thread::sleep(FIRST_PAUSE);
    }
}

/// `kill_tools` sends SIGKILL to the process group of each child of the running `supervisor`,
/// which the caller holds unreaped. The supervisor starts its tool as the leader of a session,
/// and so of a process group, of its own, which a SIGKILL to the supervisor alone leaves
/// running. `kill_tools` first sends the supervisor SIGSTOP and waits up to [`STOPPING`] until
/// [`settled`] reads every thread of it as stopped, so the supervisor reaps no child and each
/// id read from `/proc/<supervisor>/task/<thread>/children` names that child at the kill. A
/// child that leads no group is left to the end of the supervisor.
///
/// # Errors
///
/// `kill_tools` returns the error of the SIGSTOP, of a read under `/proc` and of a kill other
/// than `ESRCH`. Where the supervisor does not read as stopped inside [`STOPPING`], it sends no
/// group a signal and returns an error that says so.
fn kill_tools(supervisor: u32) -> io::Result<()> {
    let sent = |id: libc::pid_t, signal: libc::c_int| {
        // SAFETY: `kill` takes two integers and reads no memory of this process.
        match unsafe { libc::kill(id, signal) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    };
    let id = libc::pid_t::try_from(supervisor).map_err(io::Error::other)?;
    sent(id, libc::SIGSTOP)?;
    if !settled(supervisor, STOPPING)? {
        return Err(io::Error::other(format!(
            "the supervisor did not read as stopped within {} s, so no group was killed",
            STOPPING.as_secs()
        )));
    }
    for thread in std::fs::read_dir(format!("/proc/{supervisor}/task"))? {
        let children = std::fs::read_to_string(thread?.path().join("children"))?;
        for child in children.split_ascii_whitespace() {
            let child: libc::pid_t = child.parse().map_err(io::Error::other)?;
            match sent(-child, libc::SIGKILL) {
                Err(error) if error.raw_os_error() != Some(libc::ESRCH) => return Err(error),
                _ => {}
            }
        }
    }
    Ok(())
}
