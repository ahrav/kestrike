//! Runs one libtest case in a fresh process of the test executable and
//! credits it only from that process's completed one-test run.
//!
//! The parent re-executes its own executable with `--exact <id>
//! --test-threads=1 --nocapture` and the command-local marker set to the
//! ID, so the child runs exactly that case on one test thread and the case's
//! body runs only where the marker names it. A child started through
//! [`ExactChild::spawn_under_through`] runs under a wrapper program and also passes
//! `--include-ignored`, so it runs an ignored case. The parent owns the
//! child from spawn to reap: [`ExactChild::finish`] waits up to a deadline
//! and attempts to kill and reap a child still running at it. Dropping an
//! unsettled [`ExactChild`] attempts to kill and reap the child, including
//! during panic unwinding. Credit comes only from a child that exits after
//! completing its one test, and the parent's own test result is the
//! credited one. A signal that ends the parent without unwinding skips this
//! cleanup, and the child can outlive the parent.
//!
//! Before the spawn, `start` checks that `/proc` numbers processes in the
//! caller's PID namespace; where the check fails, `start` returns the error
//! before spawning a child.
//! `start` opens a process descriptor for the child with `pidfd_open`,
//! through the checks of [`crate::descriptor`], and
//! owns the value that call returns once `/proc` shows it as a process
//! descriptor of the child, so a start needs `/proc` mounted. A start reads
//! three `/proc` records, the caller's status, the descriptor's `fdinfo`
//! and the child's status, and fails unless `fstatfs` reports the process
//! file system for each opened record. It then calls
//! `try_wait` once. `signal` sends each `SIGKILL` through that descriptor
//! with `pidfd_send_signal`, so a `SIGKILL` to a child the kernel has
//! released fails with `ESRCH`. If the open, that check or that `try_wait`
//! fails, `start` returns the error and drops the child's handle, and a
//! child that is still running continues unsupervised. A value that fails
//! the check stays as it is: the supervisor neither owns nor closes it and
//! sends no signal.
//! A child can remain running after a wait error.
//!
//! A child's command starts through a [`Start`]: `Command::spawn` itself,
//! or a caller's function that holds what its crate needs held across the
//! spawn. Until the child executes it shares the parent's open files, so a
//! crate whose tests hold locks on files starts its children through a
//! function that waits until no test holds one.
//!
//! The two threads that read a child's pipes read in bounded pieces and
//! end when the pipes close, which a process the child started can put
//! off for as long as it lives, or at their first read behind the
//! supervisor's drop.
//! A child's end joins each reader whose pipe it found closed, so a child
//! that ended with its pipes closed leaves no thread unjoined. The handle
//! of a reader whose pipe stayed open past the drain, or whose child
//! dropped before its end, is kept in a list of this module, which joins
//! it at a later such handle's keeping once its thread has finished.

use std::cell::Cell;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::descriptor::{Word, open_descriptor, proc_numbers_caller, proc_root, raw, waited};
use crate::{Kept, forget_payload};

#[cfg(target_pointer_width = "32")]
compile_error!(
    "the `child` module builds for 64-bit targets alone: on 32-bit glibc `fstatfs` fills the C \
     library's own buffer through `fstatfs64`, so `in_proc` cannot read a type from storage it \
     zeroed"
);

/// Starts a child's command once it is fully built. A crate's own function
/// holds what that crate needs held across the spawn. The function returns
/// the child it spawned and opens no process descriptor for that child.
pub type Start = fn(&mut Command) -> io::Result<Child>;

/// The environment variable that names the one test ID whose body a child
/// runs. Only the child's command sets it.
const MARKER: &str = "EXACT_CHILD";

/// Prefixes every line a child reports, so the parent separates it from
/// libtest's own output.
const PREFIX: &str = "exact child: ";

/// [`DRAIN`] bounds each drain of one of a child's output pipes.
const DRAIN: Duration = Duration::from_secs(5);

/// [`DRAINS`] bounds the drains of both of a child's output pipes.
pub const DRAINS: Duration = Duration::from_secs(2 * DRAIN.as_secs());

/// The final line of a pipe's transcript that leaves lines out. A
/// transcript is cut for one of three reasons: its drain reached its
/// deadline with lines still queued or the pipe still open; a muted pipe's
/// next line passed what was left of its byte budget, [`KEPT_BYTES`] a
/// pipe; or a muted pipe closed behind bytes its reader discarded.
const CUT: &str = "the transcript was cut at the drain's bound";

/// [`KEPT_BYTES`] bounds the bytes of lines, each counted with its line
/// feed, that the outcome holds of each pipe of a child that remains
/// running after a refused `SIGKILL`.
const KEPT_BYTES: usize = 64 * 1024;

/// [`PIECE`] bounds the bytes one read of a child's pipe returns, and so
/// the bytes a muted reader holds from its first read that returns behind
/// the mute.
const PIECE: usize = 8 * 1024;

/// The threads that read the pipes of children and that their children's
/// ends did not join: a reader whose pipe stayed open past its drain, and
/// the readers of a child dropped before its end.
static READERS: Kept<()> = Kept::new();

/// [`GRACE`] bounds the wait for the child to exit after the kernel refuses
/// the supervisor's `SIGKILL` with an error other than `ESRCH`.
pub const GRACE: Duration = Duration::from_secs(5);

/// At startup, each supervisor tries to reap exited children from
/// [`UNREAPED`].
static UNREAPED: Mutex<Vec<Started>> = Mutex::new(Vec::new());

/// `reap_unreaped` returns `true` when `kept` stays in [`UNREAPED`].
fn reap_unreaped(kept: Option<Started>) -> bool {
    let mut unreaped = UNREAPED.lock().unwrap_or_else(PoisonError::into_inner);
    unreaped.retain(|started| !released(&started.descriptor));
    let kept = kept.filter(|started| !released(&started.descriptor));
    let keeps = kept.is_some();
    unreaped.extend(kept);
    keeps
}

/// `released` returns `true` when a `waitid` through `descriptor` with
/// `WNOHANG` reaps the process or fails with `ECHILD`, which the kernel
/// returns when the caller has no waitable child matching `descriptor`.
/// It returns `false` for a process that still runs and for every other
/// error.
fn released(descriptor: &OwnedFd) -> bool {
    match waited(descriptor.as_raw_fd(), libc::WEXITED | libc::WNOHANG) {
        Ok(written) => written.ended(),
        Err(error) => error.raw_os_error() == Some(libc::ECHILD),
    }
}

thread_local! {
    /// Counts each `SIGKILL` attempt by supervisors on this thread, including
    /// attempts that return an error.
    static SIGNALS: Cell<u64> = const { Cell::new(0) };
}

/// The number of `SIGKILL` attempts by supervisors on the calling thread.
pub fn signals_sent() -> u64 {
    SIGNALS.with(Cell::get)
}

/// Runs `body` as test `id` in a fresh child and panics unless that child
/// completes exactly one passing test, after entering `body`, before
/// `deadline` passes. The deadline starts once the child has spawned.
///
/// `id` is the calling test's own libtest ID, which libtest also gives the
/// test's thread as its name. Inside the child, where the marker names
/// `id`, it reports entry and runs `body`. The child's libtest skips
/// ignored tests, so an ignored test's child reports its one case ignored
/// and fails; [`ExactChild::spawn_under_through`] starts a child that
/// includes ignored tests.
///
/// # Panics
///
/// - If the calling thread's name differs from `id`, before any spawn.
/// - If the child fails to spawn.
/// - If polling the child's exit status fails.
/// - If [`credited`] rejects the child's [`Outcome`] for `id`.
pub fn run(id: &str, deadline: Duration, body: impl FnOnce()) {
    run_through(Command::spawn, id, deadline, body);
}

/// Runs `body` as [`run`] does, with the child's command started by
/// `start`.
///
/// # Panics
///
/// As [`run`].
pub fn run_through(start: Start, id: &str, deadline: Duration, body: impl FnOnce()) {
    if enters_through(start, id, deadline) {
        body();
    }
}

/// Whether the calling process is the child of test `id`, for a case that
/// returns at once where it is not. In the child it reports entry and
/// returns `true`, and the caller goes on to the case's body. In the
/// parent it runs the case in a fresh child, as [`run`] does with that
/// body, and returns `false` once the child's one test has passed.
///
/// # Panics
///
/// As [`run`].
#[must_use]
pub fn enters(id: &str, deadline: Duration) -> bool {
    enters_through(Command::spawn, id, deadline)
}

fn enters_through(start: Start, id: &str, deadline: Duration) -> bool {
    let caller = thread::current();
    assert_eq!(
        caller.name(),
        Some(id),
        "the test on this thread declares another ID"
    );
    if is_child(id) {
        report(&entered(id));
        return true;
    }
    let outcome = ExactChild::spawn_through(start, id, &[])
        .unwrap_or_else(|error| panic!("spawn {id}: {error}"))
        .finish(Instant::now() + deadline);
    assert!(credited(id, &outcome), "{id} in a fresh child: {outcome:?}");
    false
}

/// Whether the marker names `id`, which holds only in that case's child.
pub fn is_child(id: &str) -> bool {
    std::env::var_os(MARKER).is_some_and(|marker| marker == id)
}

/// Writes one report line for the supervising parent and flushes it, so the
/// parent sees it before the child stalls or dies.
pub fn report(line: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{PREFIX}{line}");
    let _ = out.flush();
}

/// The report a child writes on entering `id`'s body.
pub fn entered(id: &str) -> String {
    format!("entered {id}")
}

/// Whether `outcome` credits `id`: a completed one-test passing run whose
/// reports include the entry report for `id`.
pub fn credited(id: &str, outcome: &Outcome) -> bool {
    matches!(outcome, Outcome::Completed { reports } if reports.contains(&entered(id)))
}

/// How a supervised child ended.
pub enum Outcome {
    /// It exited zero after libtest ran one test, which passed.
    Completed { reports: Vec<String> },
    /// It exited with a status libtest's one-test success does not admit:
    /// a nonzero code, or zero with a summary other than one passing test.
    Failed {
        status: ExitStatus,
        stdout: Vec<String>,
        stderr: Vec<String>,
    },
    /// A signal ended it before the deadline.
    Crashed {
        signal: i32,
        stdout: Vec<String>,
        stderr: Vec<String>,
    },
    /// It was still running at the deadline, after reporting `reports`; the
    /// supervisor then attempted to kill and reap it. `stdout` holds the
    /// collected standard-output lines.
    Stalled {
        reports: Vec<String>,
        stdout: Vec<String>,
        stderr: Vec<String>,
    },
    /// The child was still running at the deadline, the kernel refused the
    /// supervisor's `SIGKILL` with an error other than `ESRCH`, and the
    /// child was still running when [`GRACE`] ended. The module keeps the
    /// child and reaps it at a later start, once it has exited. `stdout`
    /// and `stderr` hold the lines collected before `finish` returned, at
    /// most [`KEPT_BYTES`] of each pipe with each line counted with its
    /// line feed. Each ends with the line that names a cut where its
    /// drain reached its deadline, where a line passed what was left of
    /// those bytes, and where the pipe closed behind bytes its reader
    /// discarded.
    Unreaped {
        reports: Vec<String>,
        stdout: Vec<String>,
        stderr: Vec<String>,
    },
}

impl fmt::Debug for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (end, stdout, stderr): (String, &[String], &[String]) = match self {
            Self::Completed { reports } => ("completed".into(), reports, &[]),
            Self::Failed {
                status,
                stdout,
                stderr,
            } => (format!("failed with {status}"), stdout, stderr),
            Self::Crashed {
                signal,
                stdout,
                stderr,
            } => (format!("crashed by signal {signal}"), stdout, stderr),
            Self::Stalled { stdout, stderr, .. } => ("stalled".into(), stdout, stderr),
            Self::Unreaped { stdout, stderr, .. } => {
                ("left running behind a refused kill".into(), stdout, stderr)
            }
        };
        write!(
            f,
            "{end}\nstdout:\n{}\nstderr:\n{}",
            stdout.join("\n"),
            stderr.join("\n")
        )
    }
}

/// `Started` holds a child and the process descriptor that `start` opened
/// for it. If the child keeps its process ID from the spawn through the
/// first `try_wait` of `start`, `descriptor` names that child.
struct Started {
    child: Child,
    descriptor: OwnedFd,
}

/// One supervised child running one test ID. Dropping an unsettled
/// supervisor attempts to kill and reap its child.
pub struct ExactChild {
    /// `None` after a cleanup moves a child it could neither kill nor
    /// reap to [`UNREAPED`] with its process descriptor. That cleanup
    /// settles the supervisor.
    started: Option<Started>,
    pid: u32,
    /// True once a wait for the child returned its status or failed, a
    /// signal to the child failed with `ESRCH`, or a cleanup moved the
    /// child to [`UNREAPED`]. The supervisor signals the
    /// child through its process descriptor only while `settled` is false.
    settled: bool,
    stdout: Lines,
    stderr: Lines,
    seen: Vec<String>,
}

impl ExactChild {
    /// Starts the current test executable on test `id` alone, with the
    /// marker naming it and `env` added to the child's command.
    ///
    /// # Errors
    ///
    /// - If the current executable's path cannot be resolved.
    /// - If `/proc` numbers processes in a PID namespace other than the
    ///   caller's. `start` then returns before spawning a child.
    /// - If the child process fails to spawn.
    /// - If opening the child's process descriptor fails, if `/proc`
    ///   verification of the `pidfd_open` result as a process descriptor for
    ///   the child fails, if the `waitid` through that result fails, or if
    ///   the first wait for the child fails. `start` then drops the child's
    ///   handle and returns the error, and a child still running continues
    ///   unsupervised.
    pub fn spawn(id: &str, env: &[(&str, &str)]) -> io::Result<Self> {
        Self::spawn_through(Command::spawn, id, env)
    }

    /// Starts test `id` as [`Self::spawn`] does, with the child's command
    /// started by `start`.
    ///
    /// # Errors
    ///
    /// As [`Self::spawn`], with `start`'s error for a child that fails to
    /// spawn.
    pub fn spawn_through(start: Start, id: &str, env: &[(&str, &str)]) -> io::Result<Self> {
        let mut command = Command::new(std::env::current_exe()?);
        command.args(["--exact", id, "--test-threads=1", "--nocapture"]);
        Self::start(start, command, id, env)
    }

    /// Starts test `id` as [`Self::spawn_through`] does, through `program`
    /// and its `leading` arguments, which execute the test executable's
    /// command line after them, such as `unshare --net`. The child includes
    /// ignored tests, so an ignored case runs by its exact ID.
    ///
    /// # Errors
    ///
    /// As [`Self::spawn_through`].
    pub fn spawn_under_through(
        start: Start,
        program: &str,
        leading: &[&str],
        id: &str,
        env: &[(&str, &str)],
    ) -> io::Result<Self> {
        let mut command = Command::new(program);
        command.args(leading).arg(std::env::current_exe()?).args([
            "--exact",
            id,
            "--include-ignored",
            "--test-threads=1",
            "--nocapture",
        ]);
        Self::start(start, command, id, env)
    }

    fn start(
        start: Start,
        mut command: Command,
        id: &str,
        env: &[(&str, &str)],
    ) -> io::Result<Self> {
        command
            .env(MARKER, id)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (key, value) in env {
            command.env(key, value);
        }
        reap_unreaped(None);
        let root = proc_root()?;
        let numbered = proc_numbers_caller(&root)?;
        let mut child = start(&mut command)?;
        let pid = child.id();
        let descriptor = open_descriptor(pid, &root, numbered)
            .map_err(|error| setup_error("open a process descriptor for", pid, &error))?;
        let settled = child
            .try_wait()
            .map_err(|error| setup_error("make the first wait for", pid, &error))?
            .is_some();
        let mut supervised = Self {
            started: Some(Started { child, descriptor }),
            pid,
            settled,
            stdout: Lines::closed(),
            stderr: Lines::closed(),
            seen: Vec::new(),
        };
        supervised.stdout = Lines::of(supervised.child().stdout.take());
        supervised.stderr = Lines::of(supervised.child().stderr.take());
        Ok(supervised)
    }

    /// The child's process ID.
    pub fn id(&self) -> u32 {
        self.pid
    }

    fn child(&mut self) -> &mut Child {
        let started = self.started.as_mut();
        &mut started
            .expect("a supervisor holds its child until the cleanup that settles it")
            .child
    }

    fn descriptor(&self) -> &OwnedFd {
        let started = self.started.as_ref();
        &started
            .expect("a supervisor holds its descriptor until the cleanup that settles it")
            .descriptor
    }

    /// Waits until `until` for the child's next report line. Every line it
    /// reads stays in the transcript [`Self::finish`] classifies. Returns
    /// `None` once `until` passes or the child's stdout closes.
    pub fn next_report(&mut self, until: Instant) -> Option<String> {
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let line = self.stdout.lines.recv_timeout(left).ok()?;
            let report = report_in(&line).map(str::to_owned);
            self.seen.push(line);
            if report.is_some() {
                return report;
            }
        }
    }

    /// Waits until `deadline` for the child to exit and classifies its end.
    /// The supervisor attempts to kill and reap a child still running at the
    /// deadline. If `signal` returns an error and leaves the supervisor
    /// unsettled, and the child still runs when [`GRACE`] ends, `finish`
    /// returns [`Outcome::Unreaped`] after draining both pipes.
    ///
    /// # Panics
    ///
    /// If polling the child's exit status fails. On that error `finish`
    /// settles the supervisor before panicking, and the panic message names
    /// the child's ID.
    pub fn finish(self, deadline: Instant) -> Outcome {
        self.finish_observed(deadline).0
    }

    /// The returned stderr includes diagnostics when the outcome is `Outcome::Completed`.
    pub fn finish_observed(mut self, deadline: Instant) -> (Outcome, Vec<String>) {
        loop {
            match self.child().try_wait() {
                Ok(Some(status)) => {
                    self.settled = true;
                    return self.exited(status);
                }
                Ok(None) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => {
                    let reaped = self.kill_and_reap();
                    if !reaped {
                        self.stdout.mute(KEPT_BYTES);
                        self.stderr.mute(KEPT_BYTES);
                    }
                    let stdout = self.drain_stdout();
                    let stderr = self.stderr.drain();
                    let reports = reports(&stdout);
                    let outcome = if reaped {
                        Outcome::Stalled {
                            reports,
                            stdout,
                            stderr: stderr.clone(),
                        }
                    } else {
                        Outcome::Unreaped {
                            reports,
                            stdout,
                            stderr: stderr.clone(),
                        }
                    };
                    return (outcome, stderr);
                }
                Err(error) => {
                    self.settled = true;
                    panic!("wait for child {}: {error}", self.pid)
                }
            }
        }
    }

    /// `kill` sends `SIGKILL` to the child and reaps it before returning. The
    /// outcome carries the collected stdout and stderr; it is
    /// [`Outcome::Crashed`] by `SIGKILL` unless the child had already ended.
    ///
    /// # Panics
    ///
    /// If the kill or the wait fails. `kill` settles the supervisor before
    /// panicking on a failed wait and on a kill that fails with `ESRCH`.
    pub fn kill(mut self) -> Outcome {
        if !self.settled
            && let Err(error) = self.signal()
        {
            panic!("kill child {}: {error}", self.pid);
        }
        let waited = self.child().wait();
        self.settled = true;
        let status = waited.unwrap_or_else(|error| panic!("wait for child {}: {error}", self.pid));
        self.exited(status).0
    }

    fn exited(&mut self, status: ExitStatus) -> (Outcome, Vec<String>) {
        let stdout = self.drain_stdout();
        let stderr = self.stderr.drain();
        let outcome = if let Some(signal) = status.signal() {
            Outcome::Crashed {
                signal,
                stdout,
                stderr: stderr.clone(),
            }
        } else if status.success() && one_test_passed(&stdout) {
            Outcome::Completed {
                reports: reports(&stdout),
            }
        } else {
            Outcome::Failed {
                status,
                stdout,
                stderr: stderr.clone(),
            }
        };
        (outcome, stderr)
    }

    /// Returns `false` when `signal` returned an error and left the
    /// supervisor unsettled, the child was still running when [`GRACE`]
    /// ended, and the child moved to [`UNREAPED`].
    fn kill_and_reap(&mut self) -> bool {
        if self.settled {
            return true;
        }
        let sent = self.signal();
        if self.settled {
            return true;
        }
        self.settled = true;
        if sent.is_ok() {
            let _ = self.child().wait();
            return true;
        }
        let until = Instant::now() + GRACE;
        loop {
            let polled = waited(self.descriptor().as_raw_fd(), libc::WEXITED | libc::WNOHANG);
            match polled {
                Ok(written) if written.ended() => return true,
                Err(error) if error.raw_os_error() == Some(libc::ECHILD) => return true,
                Ok(_) if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
                Ok(_) | Err(_) => return !reap_unreaped(self.started.take()),
            }
        }
    }

    /// `signal` counts one attempt and sends `SIGKILL` through the child's
    /// process descriptor. A send that fails with `ESRCH` settles the
    /// supervisor.
    fn signal(&mut self) -> io::Result<()> {
        let sent = send_kill(self.descriptor());
        self.settled |= sent
            .as_ref()
            .is_err_and(|error| error.raw_os_error() == Some(libc::ESRCH));
        sent
    }

    fn drain_stdout(&mut self) -> Vec<String> {
        let seen = std::mem::take(&mut self.seen);
        self.stdout.drain_behind(seen)
    }
}

impl Drop for ExactChild {
    fn drop(&mut self) {
        self.kill_and_reap();
    }
}

fn setup_error(step: &str, pid: u32, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{step} child {pid}: {error}"))
}

/// Sends `SIGKILL` to the process `descriptor` names. `pidfd_send_signal`
/// needs Linux 5.1 or later.
///
/// # Errors
///
/// The `pidfd_send_signal` error, `ESRCH` once the kernel has released the
/// process.
fn send_kill(descriptor: &OwnedFd) -> io::Result<()> {
    send(descriptor.as_raw_fd(), libc::SIGKILL)
}

fn send(descriptor: RawFd, signal: libc::c_int) -> io::Result<()> {
    if signal == libc::SIGKILL {
        SIGNALS.with(|sent| sent.set(sent.get().saturating_add(1)));
    }
    // SAFETY: `pidfd_send_signal` takes the descriptor, the signal and the
    // flags by value and a null `siginfo_t` pointer, which it reads as
    // absent. The kernel validates the descriptor and answers `EBADF` for
    // a number that names no open file.
    let sent = unsafe {
        raw(
            libc::SYS_pidfd_send_signal,
            [Word::from(descriptor), Word::from(signal), 0, 0, 0, 0],
        )
    };
    if sent < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// The lines of one of a child's pipes, and the thread that reads them.
struct Lines {
    lines: Receiver<String>,
    /// The reader's handle until a drain has joined it. A handle still
    /// here when the child drops goes to [`READERS`].
    reader: Option<JoinHandle<()>>,
    /// Once `muted` is set, the reader keeps reading the pipe and discards
    /// what it reads.
    muted: Arc<AtomicBool>,
    /// The reader sets `discarded` when it discards bytes of a line.
    discarded: Arc<AtomicBool>,
    /// The drop sets `dropped`, and the reader ends at its next read.
    dropped: Arc<AtomicBool>,
    /// `budget` is the number of line bytes that later drains may collect.
    budget: usize,
}

impl Lines {
    /// The lines of no pipe.
    fn closed() -> Self {
        Self::queued(mpsc::channel().1)
    }

    fn queued(lines: Receiver<String>) -> Self {
        Self {
            lines,
            reader: None,
            muted: Arc::default(),
            discarded: Arc::default(),
            dropped: Arc::default(),
            budget: usize::MAX,
        }
    }

    /// Forwards each line of `pipe`, decoded lossily, from a thread that
    /// [`Reader::read`] runs: it ends when the pipe closes, and at its
    /// first read behind this value's drop. The child exists as an
    /// [`ExactChild`] before either thread starts, so a failed thread
    /// spawn still reaps it.
    fn of(pipe: Option<impl Read + Send + 'static>) -> Self {
        let Some(pipe) = pipe else {
            return Self::closed();
        };
        let (send, lines) = mpsc::channel();
        let muted = Arc::new(AtomicBool::new(false));
        let discarded = Arc::new(AtomicBool::new(false));
        let dropped = Arc::new(AtomicBool::new(false));
        let state = Reader {
            muted: Arc::clone(&muted),
            discarded: Arc::clone(&discarded),
            dropped: Arc::clone(&dropped),
        };
        let reader = thread::spawn(move || state.read(pipe, &send));
        Self {
            lines,
            reader: Some(reader),
            muted,
            discarded,
            dropped,
            budget: usize::MAX,
        }
    }

    /// `mute` makes the reader discard what it reads from then on, a line
    /// it has read in part included, and limits later drains to `budget`
    /// bytes of lines. The reader keeps draining the pipe to relieve
    /// backpressure on the child.
    fn mute(&mut self, budget: usize) {
        self.muted.store(true, Ordering::Relaxed);
        self.budget = budget;
    }

    fn drain_behind(&mut self, seen: Vec<String>) -> Vec<String> {
        let taken = seen.len();
        let mut lines: Vec<String> = seen
            .into_iter()
            .take_while(|line| self.admits(line))
            .collect();
        if lines.len() < taken {
            lines.push(CUT.to_owned());
        } else {
            lines.extend(self.drain());
        }
        lines
    }

    fn admits(&mut self, line: &str) -> bool {
        let cost = line.len().saturating_add(1);
        let fits = cost <= self.budget;
        if fits {
            self.budget -= cost;
        }
        fits
    }

    /// `drain` collects pipe lines for up to [`DRAIN`]. The lines end with
    /// [`CUT`] when the deadline ends the drain, when a line passes what is
    /// left of a muted pipe's byte budget, and when a muted pipe closes
    /// behind bytes its reader discarded. `drain` joins the reader when the
    /// pipe closes and retains the reader's handle if the pipe remains
    /// open when the drain ends.
    fn drain(&mut self) -> Vec<String> {
        let (mut drained, cut) = self.drain_until(Instant::now() + DRAIN);
        if cut {
            drained.push(CUT.to_owned());
        }
        drained
    }

    /// Returns the lines collected and whether the transcript is cut.
    /// When the loop observes the deadline, any remaining lines stay
    /// queued, and a line that passes the byte budget is dropped.
    fn drain_until(&mut self, until: Instant) -> (Vec<String>, bool) {
        let mut drained = Vec::new();
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return (drained, true);
            }
            match self.lines.recv_timeout(left) {
                Ok(line) if !self.admits(&line) => return (drained, true),
                Ok(line) => drained.push(line),
                Err(RecvTimeoutError::Timeout) => return (drained, true),
                Err(RecvTimeoutError::Disconnected) => {
                    if let Some(reader) = self.reader.take() {
                        forget_payload(reader.join());
                    }
                    return (drained, self.discarded.load(Ordering::Relaxed));
                }
            }
        }
    }
}

/// What the thread that reads one pipe shares with the pipe's [`Lines`].
struct Reader {
    muted: Arc<AtomicBool>,
    discarded: Arc<AtomicBool>,
    dropped: Arc<AtomicBool>,
}

impl Reader {
    /// Reads `pipe` in pieces of at most [`PIECE`] bytes until it closes
    /// or a read fails, and sends each line, decoded lossily and without
    /// its line feed, to `lines`. Bytes behind the last line feed at the
    /// pipe's close are a line.
    ///
    /// Behind each read the reader looks at its state before it keeps a
    /// byte of the piece: it returns once the [`Lines`] has dropped, an
    /// interrupted read included, and once muted it discards the piece
    /// with the part of a line it holds and sets `discarded`; a muted
    /// reader whose read fails sets it too where it holds part of a line.
    /// From its first read that returns behind the mute, a muted reader
    /// therefore holds at most one piece, whether or not the output has a
    /// line feed; a reader blocked in a read when the mute arrives keeps
    /// the part of a line it holds until that read returns. A reader that is
    /// not muted holds a line until its line feed arrives, with no bound
    /// on the line's length. It returns too when a send finds the
    /// receiver gone. Its return closes the pipe's read end.
    fn read(self, pipe: impl Read, lines: &mpsc::Sender<String>) {
        let mut pipe = BufReader::with_capacity(PIECE, pipe);
        let mut line = Vec::new();
        loop {
            let piece = match pipe.fill_buf() {
                Ok(piece) => piece,
                Err(_) if self.dropped.load(Ordering::Relaxed) => return,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    if self.muted.load(Ordering::Relaxed) && !line.is_empty() {
                        self.discarded.store(true, Ordering::Relaxed);
                    }
                    return;
                }
            };
            if self.dropped.load(Ordering::Relaxed) {
                return;
            }
            if self.muted.load(Ordering::Relaxed) {
                if piece.is_empty() && line.is_empty() {
                    return;
                }
                self.discarded.store(true, Ordering::Relaxed);
                line = Vec::new();
                if piece.is_empty() {
                    return;
                }
                let read = piece.len();
                pipe.consume(read);
                continue;
            }
            let end = piece.iter().position(|byte| *byte == b'\n');
            let taken = end.unwrap_or(piece.len());
            line.extend_from_slice(piece.get(..taken).unwrap_or_default());
            let closed = piece.is_empty();
            pipe.consume(end.map_or(taken, |end| end.saturating_add(1)));
            let whole = end.is_some() || (closed && !line.is_empty());
            if whole {
                let text = String::from_utf8_lossy(&line).into_owned();
                line.clear();
                if lines.send(text).is_err() {
                    return;
                }
            }
            if closed {
                return;
            }
        }
    }
}

impl Drop for Lines {
    /// Keeps the handle of a reader no drain joined in [`READERS`], whose
    /// finished threads it joins.
    fn drop(&mut self) {
        self.dropped.store(true, Ordering::Relaxed);
        if let Some(reader) = self.reader.take() {
            READERS.keep_and_join_finished([reader], forget_payload);
        }
    }
}

/// The report a stdout line carries. Under `--nocapture` libtest prints
/// `test NAME ... ` without a newline before a test's own output, so a
/// report can follow that prefix on one line.
fn report_in(line: &str) -> Option<&str> {
    line.split_once(PREFIX).map(|(_, report)| report)
}

fn reports(stdout: &[String]) -> Vec<String> {
    stdout
        .iter()
        .filter_map(|line| report_in(line))
        .map(str::to_owned)
        .collect()
}

/// Whether libtest's output records one selected test that passed: the
/// `running 1 test` header and a summary of one pass with no failure,
/// ignore or measurement.
fn one_test_passed(stdout: &[String]) -> bool {
    let summaries: Vec<&String> = stdout
        .iter()
        .filter(|line| line.starts_with("test result: "))
        .collect();
    stdout.iter().any(|line| line == "running 1 test")
        && matches!(
            summaries.as_slice(),
            [summary] if summary.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; ")
        )
}

#[cfg(test)]
#[path = "child_tests.rs"]
mod tests;
