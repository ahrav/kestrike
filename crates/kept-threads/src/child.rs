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
//! and attempts to kill and reap a child that one more wait, made behind
//! the deadline's passing, finds still running. Dropping an
//! unsettled [`ExactChild`] attempts to kill and reap the child, including
//! during panic unwinding. Credit comes only from a child that exits after
//! completing its one test, and the parent's own test result is the
//! credited one. A signal that ends the parent without unwinding skips this
//! cleanup, and the child can outlive the parent.
//!
//! Cleanup attempts `SIGKILL` if the supervisor is unsettled.
//! If the supervisor remains unsettled after the `SIGKILL` attempt, cleanup polls for the child's exit until a deadline of [`GRACE`], which it checks between waits.
//! After a refused `SIGKILL` and a poll that leaves the child unreaped, the handoff to `UNREAPED` makes one more nonblocking reap attempt.
//! Cleanup moves a child that it leaves unreaped to `UNREAPED`, and
//! [`ExactChild::finish`] returns [`Outcome::Unreaped`] for that child.
//!
//! A start creates its child through a [`Launch`], which takes the child's
//! process descriptor from the word that `clone3` writes at the child's
//! creation, so the descriptor names that child whatever its process ID
//! names later. The standard library resolves the test executable's path
//! through `/proc/self/exe`. Each wait goes through that descriptor with
//! `waitid`, and `signal` sends each `SIGKILL` through it with
//! `pidfd_send_signal`, so a `SIGKILL` to a child the kernel has released
//! fails with `ESRCH`. [`ExactChild::terminate`] sends a `SIGTERM` the same
//! way, for a case whose child takes that signal. The launch takes ownership of that descriptor once
//! a wait on the descriptor has found a process and the launch has read
//! the child's thread ID from the report pipe. A launch that
//! reads the complete thread ID within 60 seconds confirms the child: the
//! launch owns the descriptor and then reads the child's setup report. A
//! failed launch takes ownership only to kill the child before
//! the launch returns its error. That kill reaps the child or keeps it in
//! the module's list of unreaped children. The cleanup happens in these
//! cases: the launch reads the complete thread ID after the 60 seconds,
//! the launch reads the complete thread ID and then encounters a clock read failure,
//! or the launch's poll, clock read
//! or read of the report fails and a second read of the report returns
//! the thread ID. During confirmation and cleanup, a descriptor
//! that the kernel's `PIDFD_GET_INFO` request names as another process
//! stays open and unowned, as does a descriptor for which that request
//! fails with `ESRCH` or `EBADF`, or through which a second wait fails.
//! If the launch's read of the report
//! ends, times
//! out or fails with an incomplete thread ID, the descriptor also stays
//! open and unowned, and the child can keep running: the launch and the
//! supervisor send signals only through descriptors they own. A launch
//! that owns the descriptor of a child that
//! executes nothing inside 60
//! seconds kills and reaps it, and keeps it in the module's list of
//! unreaped children where the kernel refuses the kill or where the
//! post-kill polling loop checks its [`GRACE`] deadline between waits and
//! finds it expired before an exit record arrives. If the launch
//! fails, `start` returns its error. If the first wait for the child
//! fails, `start` waits for it once more at the handoff to that list,
//! keeps the child there where that wait returns `Ok(None)` or an error
//! other than `ECHILD`, and returns the first wait's error. A child can
//! remain running after a wait error.
//!
//! A child's process descriptor is a number in the descriptor table of
//! the thread that ran [`Launch::spawn`]. Each thread resolves the
//! descriptor number in its own table. From the launch until the
//! descriptor closes, these threads must use one descriptor table: the
//! launching thread, including when a [`Start`] calls [`Launch::spawn`];
//! each thread that waits for, signals, finishes, kills or drops the
//! supervisor; and each thread that adds a child to the list of unreaped
//! children or sweeps that list. A handle may move between threads that
//! share the table. The caller upholds this rule.
//! Each supervisor sweeps the list at startup. A failed launch and a
//! cleanup add a child they left unreaped. A thread with a private table,
//! as after `unshare(CLONE_FILES)`, and a thread of the shared table can
//! each resolve a number of the other to a different open file. A wait
//! then goes through that file and can take another child's exit record.
//! A sweep closes the number where `Launched::released` reports the entry
//! released and keeps the entry otherwise.
//!
//! A start needs Linux 5.4 and a seccomp policy that admits `clone3`. The
//! default profiles of Docker and containerd answer `clone3` with `ENOSYS`
//! for a process without `CAP_SYS_ADMIN`, and every start fails there with
//! that error.
//!
//! A child's launch starts through a [`Start`]: `Launch::spawn` itself,
//! or a caller's function that holds what its crate needs held across the
//! spawn. Until the child executes it shares the parent's open files and
//! maps the parent's private memory copy-on-write, so a start's cost grows
//! with the memory the parent has mapped, and a page the parent writes in
//! that window is copied. A crate whose tests hold locks on files starts
//! its children through a function that waits until no test holds one,
//! and a process starts no child while a device or a direct read writes
//! private memory of it that is not advised `MADV_DONTFORK`.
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

use std::ffi::OsStr;
use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::ExitStatus;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::{Kept, forget_payload};

mod launch;

use launch::paused;
pub use launch::{Launch, Launched, signals_sent};

/// The supervisor calls a `Start` with the child's finished [`Launch`]. A
/// crate-specific `Start` holds the crate's resources across one call of
/// [`Launch::spawn`] and returns that call's result. An `Ok` return hands
/// the child's cleanup to the supervisor; a [`Launched`] that the `Start`
/// drops instead neither kills nor reaps its child.
///
/// The thread on which a `Start` calls [`Launch::spawn`] is the launching
/// thread of the module's descriptor-table rule.
pub type Start = fn(&mut Launch) -> io::Result<Launched>;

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

/// After a `SIGKILL` attempt, [`Outcome::Unreaped`] retains at most
/// [`KEPT_BYTES`] of lines per pipe, counting each line's line feed.
const KEPT_BYTES: usize = 64 * 1024;

/// [`PIECE`] bounds the bytes one read of a child's pipe returns, and so
/// the bytes a muted reader holds from its first read that returns behind
/// the mute.
const PIECE: usize = 8 * 1024;

/// The threads that read the pipes of children and that their children's
/// ends did not join: a reader whose pipe stayed open past its drain, and
/// the readers of a child dropped before its end.
static READERS: Kept<()> = Kept::new();

/// [`ExactChild::finish`] and the drop of an unsettled [`ExactChild`] wait
/// up to [`GRACE`] for the child to exit after a `SIGKILL` attempt,
/// whether the kernel accepted or refused it. A launch's kill waits up to
/// [`GRACE`] only after a `SIGKILL` the kernel accepted.
/// [`ExactChild::kill`] uses a blocking `waitid`, which returns once the
/// child's exit record exists.
pub const GRACE: Duration = Duration::from_secs(5);

/// [`UNREAPED`] holds each [`Launched`] that a failed launch, a failed wait
/// or a cleanup left unreaped, with the process descriptor it owns.
///
/// At startup, each supervisor tries to reap exited children from
/// [`UNREAPED`].
///
/// The sweeping thread resolves each stored descriptor in its own table
/// and drops each entry that `Launched::released` reports released. The
/// sweeping thread must share the launching thread's descriptor table.
static UNREAPED: Mutex<Vec<Launched>> = Mutex::new(Vec::new());

/// `reap_unreaped` returns `true` when `kept` stays in [`UNREAPED`]. It
/// calls `Launched::released` outside the [`UNREAPED`] lock.
/// Each call makes one nonblocking reap attempt per child taken from [`UNREAPED`] and one for the child in `kept`, if present.
/// [`UNREAPED`] keeps a child that still runs, a traced child at a stop, and a child whose attempt fails with an error other than
/// `ECHILD`, so a later call repeats the attempt.
fn reap_unreaped(kept: Option<Launched>) -> bool {
    let mut held = std::mem::take(&mut *UNREAPED.lock().unwrap_or_else(PoisonError::into_inner));
    held.retain_mut(|launched| !launched.released());
    let kept = kept.and_then(|mut launched| (!launched.released()).then_some(launched));
    let keeps = kept.is_some();
    held.extend(kept);
    let mut unreaped = UNREAPED.lock().unwrap_or_else(PoisonError::into_inner);
    unreaped.extend(held);
    keeps
}

/// `keep` transfers ownership of `launched` to [`UNREAPED`] for deferred
/// reaping.
fn keep(launched: Launched) {
    let mut unreaped = UNREAPED.lock().unwrap_or_else(PoisonError::into_inner);
    unreaped.push(launched);
}

/// Runs `body` as test `id` in a fresh child and panics unless that child
/// completes exactly one passing test, after entering `body`, by the last
/// wait of [`ExactChild::finish`], which stands behind `deadline`'s
/// passing. The deadline starts once the child has spawned.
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
    run_through(Launch::spawn, id, deadline, body);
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
    enters_through(Launch::spawn, id, deadline)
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

pub fn is_child(id: &str) -> bool {
    std::env::var_os(MARKER).is_some_and(|marker| marker == id)
}

/// `marked()` returns `true` when `MARKER` is set and the process's own arguments satisfy
/// `selects_one`, including when the process inherits `MARKER`.
pub fn marked() -> bool {
    std::env::var_os(MARKER).is_some() && selects_one(std::env::args_os().skip(1))
}

fn selects_one(args: impl Iterator<Item = std::ffi::OsString>) -> bool {
    let (mut exact, mut single, mut named) = (false, false, 0_u32);
    for arg in args {
        match arg.to_str() {
            Some("--exact") => exact = true,
            Some("--test-threads=1") => single = true,
            Some("--include-ignored" | "--nocapture") => {}
            Some(name) if !name.starts_with('-') => named = named.saturating_add(1),
            _ => return false,
        }
    }
    exact && single && named == 1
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
    /// A signal ended it ahead of the supervisor's last wait for it.
    Crashed {
        signal: i32,
        stdout: Vec<String>,
        stderr: Vec<String>,
    },
    /// The child was still running after reporting `reports`; the
    /// supervisor then attempted to kill the child and reaped it within
    /// [`GRACE`].
    /// `stdout` holds the
    /// collected standard-output lines.
    Stalled {
        reports: Vec<String>,
        stdout: Vec<String>,
        stderr: Vec<String>,
    },
    /// The child was still running at the deadline, and behind the
    /// supervisor's `SIGKILL`, accepted or refused, no wait reaped it
    /// before [`GRACE`] ended, `try_wait` returned an error other than
    /// `ECHILD`, `paused` returned false, or a clock read of the wait
    /// failed. The module keeps the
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
                ("left unreaped behind its kill".into(), stdout, stderr)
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

/// One supervised child running one test ID. Dropping an unsettled
/// supervisor attempts to kill and reap its child.
pub struct ExactChild {
    /// `None` after a cleanup moves a child it could not
    /// reap to [`UNREAPED`] with its process descriptor. That cleanup
    /// settles the supervisor.
    started: Option<Launched>,
    pid: u32,
    /// True once a wait for the child returned its status or failed, a
    /// signal to the child failed with `ESRCH` and `released` returned `true`, or a cleanup moved the
    /// child to [`UNREAPED`]. The supervisor signals the
    /// child through its process descriptor only while `settled` is false.
    settled: bool,
    stdout: Lines,
    stderr: Lines,
    seen: Vec<String>,
}

impl ExactChild {
    /// Starts the current test executable on test `id` alone, with the
    /// marker naming it and `env` added to the child's command. The selected
    /// ID takes precedence over a marker entry in `env`.
    ///
    /// # Errors
    ///
    /// - If the current executable's path cannot be resolved.
    /// - If the child process fails to spawn.
    /// - If the first wait for the child fails. The module then waits once
    ///   more at the handoff, and [`UNREAPED`] keeps the child where that
    ///   wait returns `Ok(None)` or an error other than `ECHILD`; a later
    ///   start reaps a kept child once a wait returns its exit record.
    pub fn spawn(id: &str, env: &[(&str, &OsStr)]) -> io::Result<Self> {
        Self::spawn_through(Launch::spawn, id, env)
    }

    /// Starts test `id` as [`Self::spawn`] does, with the child's command
    /// started by `start`.
    ///
    /// # Errors
    ///
    /// As [`Self::spawn`], with `start`'s error for a child that fails to
    /// spawn.
    pub fn spawn_through(start: Start, id: &str, env: &[(&str, &OsStr)]) -> io::Result<Self> {
        let mut launch = Launch::of(std::env::current_exe()?);
        launch.args(["--exact", id, "--test-threads=1", "--nocapture"]);
        Self::start(start, launch, id, env)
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
        env: &[(&str, &OsStr)],
    ) -> io::Result<Self> {
        let mut launch = Launch::of(program);
        launch.args(leading);
        launch.args([std::env::current_exe()?]);
        launch.args([
            "--exact",
            id,
            "--include-ignored",
            "--test-threads=1",
            "--nocapture",
        ]);
        Self::start(start, launch, id, env)
    }

    fn start(
        start: Start,
        mut launch: Launch,
        id: &str,
        env: &[(&str, &OsStr)],
    ) -> io::Result<Self> {
        for (key, value) in env {
            launch.env(key, value);
        }
        launch.env(MARKER, id);
        reap_unreaped(None);
        let mut launched = start(&mut launch)?;
        let pid = launched.id();
        let settled = match launched.try_wait() {
            Ok(status) => status.is_some(),
            // The child may still run. The module's list retains it with
            // its descriptor where the handoff's wait returns `Ok(None)` or
            // an error other than `ECHILD`.
            Err(error) => {
                drop(launched.pipes());
                reap_unreaped(Some(launched));
                return Err(io::Error::new(
                    error.kind(),
                    format!("make the first wait for child {pid}: {error}"),
                ));
            }
        };
        let (stdout, stderr) = launched.pipes();
        let mut supervised = Self {
            started: Some(launched),
            pid,
            settled,
            stdout: Lines::closed(),
            stderr: Lines::closed(),
            seen: Vec::new(),
        };
        supervised.stdout = Lines::of(stdout);
        supervised.stderr = Lines::of(stderr);
        Ok(supervised)
    }

    /// The child's process ID.
    pub fn id(&self) -> u32 {
        self.pid
    }

    /// Sends `SIGTERM` to the child through its process descriptor, for a
    /// case whose child takes the signal. The descriptor names the child
    /// whatever its process ID names by then. A settled supervisor makes no
    /// call: its child is reaped or stands in [`UNREAPED`].
    ///
    /// # Errors
    ///
    /// `ESRCH` for a settled supervisor, and otherwise the
    /// `pidfd_send_signal` error, `ESRCH` once the kernel has released the
    /// child.
    pub fn terminate(&self) -> io::Result<()> {
        match &self.started {
            Some(launched) if !self.settled => launched.terminate(),
            _ => Err(io::Error::from_raw_os_error(libc::ESRCH)),
        }
    }

    fn child(&mut self) -> &mut Launched {
        let started = self.started.as_mut();
        started.expect("a supervisor holds its child until the cleanup that settles it")
    }

    /// Waits until `until` for the child's next report line. Every line it
    /// reads stays in the transcript [`Self::finish`] classifies, within the
    /// byte budget of [`Outcome::Unreaped`]. Returns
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
    /// Where a reading of the clock finds `deadline` reached, `finish` makes
    /// one more wait, at once and with no pause, and takes what it finds:
    /// the child's status, the wait's error, or a child still running,
    /// which the supervisor attempts to kill and reap. The supervising
    /// thread can be held between a wait and that reading until the
    /// deadline has passed, and a child that ended in the hold can have
    /// ended inside its deadline. Where the supervisor's waits behind the
    /// `SIGKILL`, accepted or refused,
    /// end at [`GRACE`] or fail with the child unreaped, `finish`
    /// returns [`Outcome::Unreaped`]. If `paused`
    /// fails before `deadline`, the supervisor immediately attempts
    /// `SIGKILL`.
    /// If the clock read for [`GRACE`] fails after the `SIGKILL` attempt, `reaped_within` returns the result of one `released` call.
    /// For [`Outcome::Unreaped`], `finish` mutes both pipes with a budget of 64 KiB of lines per pipe.
    ///
    /// # Panics
    ///
    /// If polling the child's exit status fails, in the wait behind the
    /// deadline's passing as in each wait ahead of it. On that error `finish`
    /// settles the supervisor before panicking, and the panic message names
    /// the child's ID.
    pub fn finish(self, deadline: Instant) -> Outcome {
        self.finish_observed(deadline).0
    }

    /// Waits for the child and classifies its end as [`finish`](Self::finish)
    /// does, and returns the lines of its standard error beside the outcome.
    /// The returned stderr includes diagnostics when the outcome is `Outcome::Completed`.
    ///
    /// # Panics
    ///
    /// As [`finish`](Self::finish).
    pub fn finish_observed(mut self, deadline: Instant) -> (Outcome, Vec<String>) {
        // Whether the wait at hand stands behind a reading that found the deadline reached.
        let mut passed = false;
        loop {
            match self.child().try_wait() {
                Ok(Some(status)) => {
                    self.settled = true;
                    return self.exited(status);
                }
                Ok(None) if !passed && Instant::now() >= deadline => {
                    // The wait ahead of this reading can stand ahead of the deadline, and the child's
                    // end between the two: one more wait follows at once, and only a child that wait
                    // finds running is killed.
                    passed = true;
                }
                Ok(None) if !passed && paused(Duration::from_millis(10)) => {}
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
                Err(error) => self.wait_failed(&error),
            }
        }
    }

    /// `kill` sends `SIGKILL` to the child and reaps it before returning. The
    /// outcome carries the collected stdout and stderr; it is
    /// [`Outcome::Crashed`] by `SIGKILL` unless the child had already ended.
    /// `kill` uses a blocking `waitid`, which returns once the child's exit
    /// record exists.
    ///
    /// # Panics
    ///
    /// If the kill or the wait fails. A failed wait moves the child to
    /// [`UNREAPED`] with its process descriptor first.
    pub fn kill(mut self) -> Outcome {
        if !self.settled
            && let Err(error) = self.signal()
        {
            panic!("kill child {}: {error}", self.pid);
        }
        let waited = self.child().wait();
        self.settled = true;
        let status = match waited {
            Ok(status) => status,
            Err(error) => self.wait_failed(&error),
        };
        self.exited(status).0
    }

    fn wait_failed(&mut self, error: &io::Error) -> ! {
        self.settled = true;
        if let Some(launched) = self.started.take() {
            keep(launched);
        }
        panic!("wait for child {}: {error}", self.pid)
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

    /// Returns `false` when the child is still unreaped behind its kill,
    /// accepted or refused, at the [`GRACE`] deadline, or `try_wait`
    /// returned an error other than `ECHILD`, `paused` returned false, or
    /// a clock read failed,
    /// and the child moved to [`UNREAPED`].
    /// If a refused kill leaves `self.settled` false and `reaped_within(GRACE)` returns `false`, `reap_unreaped` makes one nonblocking reap attempt for the child in `self.started`, if present.
    /// For that child, `kill_and_reap` returns the result of `Launched::released`.
    fn kill_and_reap(&mut self) -> bool {
        if self.settled {
            return true;
        }
        let accepted = self.signal().is_ok();
        if self.settled {
            return true;
        }
        self.settled = true;
        if self.child().reaped_within(GRACE) {
            return true;
        }
        if accepted {
            if let Some(launched) = self.started.take() {
                keep(launched);
            }
            return false;
        }
        !reap_unreaped(self.started.take())
    }

    /// `signal` settles the supervisor when the kill fails with `ESRCH` and
    /// `released` confirms that a wait reaped the child or found it released.
    fn signal(&mut self) -> io::Result<()> {
        let sent = self.child().kill();
        let gone = sent
            .as_ref()
            .is_err_and(|error| error.raw_os_error() == Some(libc::ESRCH));
        self.settled |= gone && self.child().released();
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

    /// The caller retains responsibility for feeding `lines`.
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
                    // The reader thread's closure owns the channel's `Sender`, so
                    // `Disconnected` means `state.read` has finished and the closure has dropped `send`, so
                    // the join waits for the thread's exit alone.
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
