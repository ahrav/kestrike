//! [`launch`] runs the one `aws` child of a host stop call, and [`output`] runs one command its caller
//! prepared; each kills its child at a limit counted on the monotonic clock from the spawn's return.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs;
use std::io::{self, PipeReader, PipeWriter, Read, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::record::{Interrupted, Record, SLICE, left_at};
use crate::environ;
use crate::process::refuse_ignored_sigchld;
use crate::python::returncode;
use crate::text::{newlines, strip_str};

/// The program a call starts, found on the given `PATH`.
pub const AWS: &str = "aws";

/// The characters of a failed child's standard error that its failed call keeps.
const TAIL: usize = 400;

/// The readers of one call, one for each output pipe of the child.
const READERS: usize = 2;

/// The block the wait requests between two looks at a child whose readers have both finished and
/// whose exit is not yet visible. The system closes an exiting process's pipes before it makes the
/// exit visible, so the exit can be the last event of a reply, and the wait finds it by looking.
/// The time from the exit to the look that sees it is this block and the host's delay in ending the
/// block and running the thread.
const EXIT_PAUSE: Duration = Duration::from_millis(1);

/// The time `output` waits behind a cancel for its readers to end. A reader in its poll leaves at the
/// cancel. A read and the close of a stream each take the pipe's lock in the kernel, which a process
/// with a copy of the stream's write end holds across a write that stalls; a reader that waits for
/// that lock past `LEAVE` can outlive `output`.
const LEAVE: Duration = Duration::from_secs(2);

/// `argv` follows `aws` on the command line; `retry` controls whether the AWS CLI applies its own
/// retries.
#[derive(Clone, Copy)]
pub struct Call<'a> {
    pub argv: &'a [&'a str],
    pub retry: bool,
    pub cut: Duration,
    pub env: &'a [(OsString, OsString)],
}

/// A call whose outcome is unknown. `what` is the call's first two arguments joined by a space; its
/// sentence is `<what> gave no answer: <reason>` or `<what> exited <code>: <tail>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallFailed {
    what: String,
    failure: Failure,
}

/// How a call failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The call reports `NoAnswer` for a refusal before the start, a failed start, a failed setup of
    /// its readers, the cut, a failed wait or read, a reader that panicked, and output other than
    /// UTF-8. The text is the reason that follows `gave no answer: ` in the call's sentence.
    NoAnswer(String),
    /// The child exited other than 0. `code` is negative for a child a signal ended, and `tail` is the
    /// last 400 characters of its standard error, stripped of Python's whitespace.
    Exited { code: i32, tail: String },
}

impl CallFailed {
    /// A call of `argv` that gave no answer for `reason`.
    pub fn no_answer(argv: &[&str], reason: impl fmt::Display) -> Self {
        Self {
            what: what(argv),
            failure: Failure::NoAnswer(reason.to_string()),
        }
    }

    /// A call of `argv` whose child exited with `code` and wrote `stderr`.
    pub fn exited(argv: &[&str], code: i32, stderr: &str) -> Self {
        Self {
            what: what(argv),
            failure: Failure::Exited {
                code,
                tail: tail(strip_str(stderr)).to_owned(),
            },
        }
    }

    pub fn what(&self) -> &str {
        &self.what
    }

    pub fn failure(&self) -> &Failure {
        &self.failure
    }
}

impl fmt::Display for CallFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.failure {
            Failure::NoAnswer(reason) => write!(f, "{} gave no answer: {reason}", self.what),
            Failure::Exited { code, tail } => write!(f, "{} exited {code}: {tail}", self.what),
        }
    }
}

impl std::error::Error for CallFailed {}

/// Why a call returned no output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    Failed(CallFailed),
    Interrupted(Interrupted),
}

/// The first two arguments of a call, joined by a space.
fn what(argv: &[&str]) -> String {
    argv[..argv.len().min(2)].join(" ")
}

type Reader = JoinHandle<io::Result<Vec<u8>>>;

/// Runs the call's `aws` child and returns its standard output, read as UTF-8 with `\r\n` and `\r`
/// as `\n`. The child can start only after both record reads around `find` succeed, and `finish`
/// reads the record once more whatever `run` returned.
///
/// # Errors
///
/// [`Ended::Interrupted`] for a signal the record raised; [`Ended::Failed`] for an environment
/// [`environ::check`] refuses, no `aws` on the `PATH`, and each failure [`output`] states.
pub fn launch(record: &mut Record<'_>, call: &Call<'_>) -> Result<String, Ended> {
    let ended = run(record, call, |env| find(env, AWS));
    finish(record, ended)
}

/// If the final `record.read()` returns an error, `Ended::Interrupted` takes precedence over `ended`.
fn finish(record: &mut Record<'_>, ended: Result<String, Ended>) -> Result<String, Ended> {
    record.read().map_err(Ended::Interrupted)?;
    ended
}

fn run(
    record: &mut Record<'_>,
    call: &Call<'_>,
    find: impl FnOnce(&[(OsString, OsString)]) -> Option<PathBuf>,
) -> Result<String, Ended> {
    let no_answer =
        |reason: &dyn fmt::Display| Ended::Failed(CallFailed::no_answer(call.argv, reason));
    record.read().map_err(Ended::Interrupted)?;
    environ::check(call.env).map_err(|error| no_answer(&error))?;
    readable_exit(call.argv)?;
    let command = find(call.env).map(|program| command(program, call));
    record.read().map_err(Ended::Interrupted)?;
    let Some(command) = command else {
        return Err(no_answer(&"no directory of PATH holds an executable aws"));
    };
    output(record, command, call.argv, call.cut)
}

/// `output` spawns `command` with piped standard output and standard error and leaves its standard input as the caller set it.
/// It returns the child's standard output, read as UTF-8 with `\r\n` and `\r` as `\n`.
/// The caller reads `record` before the call; `output` reads it in each turn of the wait.
/// `output` drops `command` after the spawn, which releases the caller's copy of a pipe end given as standard input.
/// `argv` names the call in a failure.
/// `cut` bounds the wait for the child's exit and both streams, counted from the spawn's return.
/// At the cut or a raised signal, `output` sends the child SIGKILL and waits for its exit with no bound,
/// so `output` can return after the cut. A failed wait ends child handling: `output` proceeds directly
/// to reader cancellation. Killing by process ID requires the caller to remain the child's sole waiter
/// from spawn to return. Throughout that interval, the caller handles all child waits in the process,
/// and SIGCHLD must retain its default disposition or an installed handler, with `SA_NOCLDWAIT` clear.
/// `output` checks the disposition once at entry.
///
/// Invariant: `output` returns with every reader thread it started joined and with its ends of the
/// child's two pipes and of the cancel pipe closed, but for a reader held in the kernel for two
/// seconds behind a cancel. Once the child has started, `output` makes the cancel pipe and sets its
/// two read ends of the child's pipes non-blocking. Each reader polls its stream beside the cancel
/// pipe's read end and leaves its poll once `output` cancels, whatever its stream does. The cut, a
/// raised signal and a failed wait cancel, and `output` then waits up to two seconds (`LEAVE`) on the
/// monotonic clock for both readers to close their streams and count themselves finished. Once both
/// are counted it joins them, which waits for each thread's exit. Otherwise it returns without a
/// join, and a failure says that a reader did not end; an interruption carries its signal alone. A
/// reader left behind owns its buffer, its stream's read end and a handle of the cancel pipe's read
/// end, and closes them when it ends. `output` targets only the child, so a descendant that holds a
/// stream can keep running. Once all copies of the stream's read end close, the descendant's next
/// write fails.
///
/// # Errors
///
/// [`Ended::Interrupted`] for a signal the record raised in the wait; [`Ended::Failed`] for a SIGCHLD
/// with an ignored disposition or `SA_NOCLDWAIT`, a spawn failure, or a failure to create the cancel
/// pipe or configure a stream's read end. If cancel-pipe creation or non-blocking setup fails, `output`
/// attempts to kill the child and then calls `wait` even if `kill` fails. [`Ended::Failed`] also
/// reports a reader thread, a wait or a read that fails, output other than UTF-8, the cut, or an exit
/// other than 0. Where the cancel pipe, a stream's setup or a reader thread's start fails, `output`
/// closes each read end that no reader holds on the calling thread, ahead of the kill. That close
/// takes the pipe's lock and can wait with no bound for a writer that stalls while holding it.
pub fn output(
    record: &mut Record<'_>,
    mut command: Command,
    argv: &[&str],
    cut: Duration,
) -> Result<String, Ended> {
    let no_answer = |reason: &dyn fmt::Display| Ended::Failed(CallFailed::no_answer(argv, reason));
    readable_exit(argv)?;
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|error| no_answer(&error))?;
    let started = Instant::now();
    // `command` owns the parent's copy of a pipe end given as the child's standard input. Dropping it
    // releases that copy. Once all read ends close, the next write signals a broken pipe.
    drop(command);
    // The command above asks for both streams as pipes, so a spawned child holds both handles.
    let stdout = child.stdout.take().expect("a piped standard output");
    let stderr = child.stderr.take().expect("a piped standard error");
    let finished = Arc::new(Finished::default());
    let prepared = Cancel::pipe().and_then(|cancel| {
        nonblocking(stdout.as_fd())?;
        nonblocking(stderr.as_fd())?;
        Ok(cancel)
    });
    let mut cancel = match prepared {
        Ok(cancel) => cancel,
        Err(error) => {
            drop((stdout, stderr));
            return Err(unready(&mut child, None, [], &finished, argv, error));
        }
    };
    let out = match read_all(stdout, cancel.reader(), Arc::clone(&finished)) {
        Ok(out) => out,
        Err(error) => {
            drop(stderr);
            let cancel = Some(&mut cancel);
            return Err(unready(&mut child, cancel, [], &finished, argv, error));
        }
    };
    let err = match read_all(stderr, cancel.reader(), Arc::clone(&finished)) {
        Ok(err) => err,
        Err(error) => {
            let cancel = Some(&mut cancel);
            return Err(unready(&mut child, cancel, [out], &finished, argv, error));
        }
    };
    let waited = wait(
        record,
        &mut child,
        &mut cancel,
        &finished,
        started,
        cut,
        Instant::now,
        Finished::wait,
    );
    let status = match waited {
        Ok(status) => status,
        Err(end) => {
            let readers = [out, err];
            return Err(unanswered(end, readers, &finished, argv, cut, Instant::now));
        }
    };
    let (out, err) = (out.join(), err.join());
    let stdout = decoded(out).map_err(|error| no_answer(&error))?;
    let stderr = decoded(err).map_err(|error| no_answer(&error))?;
    let code = returncode(status);
    if code != 0 {
        return Err(Ended::Failed(CallFailed::exited(argv, code, &stderr)));
    }
    Ok(stdout)
}

/// `readable_exit` refuses, before any spawn, a process whose SIGCHLD is ignored or carries
/// `SA_NOCLDWAIT`: under either the kernel reaps each child as it ends, so the child's exit status
/// cannot be read. It judges one read of the action and gives the sentence of
/// [`refuse_ignored_sigchld`].
fn readable_exit(argv: &[&str]) -> Result<(), Ended> {
    refuse_ignored_sigchld().map_err(|reason| Ended::Failed(CallFailed::no_answer(argv, reason)))
}

fn unstopped(reason: impl fmt::Display, stopped: io::Result<()>) -> String {
    match stopped {
        Ok(()) => reason.to_string(),
        Err(error) => format!("{reason}, and the child was not stopped: {error}"),
    }
}

/// `unready` handles a setup error after the child starts. It calls [`stop`] with the cancel pipe
/// where one was made, then [`join_within`] on `readers`, and returns `Ended::Failed` with `error` as
/// the initial reason. The failure reason includes any error from stopping the child and reports the
/// `LEAVE` timeout if [`join_within`] returns `false`.
fn unready<const N: usize>(
    child: &mut Child,
    cancel: Option<&mut Cancel>,
    readers: [Reader; N],
    finished: &Finished,
    argv: &[&str],
    error: io::Error,
) -> Ended {
    let reason = unstopped(error, stop(child, cancel));
    let joined = join_within(readers, finished, Instant::now);
    Ended::Failed(CallFailed::no_answer(argv, unjoined(reason, joined)))
}

/// `unanswered` builds the wait error for `output` behind the cancel. It calls [`join_within`] with
/// the clock `now`. If that returns false, the timeout or wait-failure message reports a reader that
/// did not end. An interruption carries its signal alone.
fn unanswered(
    end: Waited,
    readers: [Reader; READERS],
    finished: &Finished,
    argv: &[&str],
    cut: Duration,
    now: impl FnMut() -> Instant,
) -> Ended {
    let joined = join_within(readers, finished, now);
    let reason = match end {
        Waited::Raised(raised) => return Ended::Interrupted(raised),
        Waited::Cut(stopped) => unstopped(format_args!("timed out after {cut:?}"), stopped),
        Waited::Failed(error) => error.to_string(),
    };
    Ended::Failed(CallFailed::no_answer(argv, unjoined(reason, joined)))
}

/// Waits behind a cancel until `finished` counts every one of `readers`, joins them and returns true.
/// Each turn reads the clock `now` and then the count. It returns false, with no join, when a reader
/// is uncounted at a look that follows a reading of [`LEAVE`] or more past the first; dropping the
/// handles lets that reader end by itself. The bound covers the wait for the count, which each reader
/// adds to once its stream is closed; the joins behind a full count wait for each thread's exit.
fn join_within<const N: usize>(
    readers: [Reader; N],
    finished: &Finished,
    mut now: impl FnMut() -> Instant,
) -> bool {
    let begun = now();
    loop {
        let rest = LEAVE.saturating_sub(now().saturating_duration_since(begun));
        let seen = finished.count();
        if seen >= N {
            readers.into_iter().for_each(|reader| drop(reader.join()));
            return true;
        }
        if rest.is_zero() {
            return false;
        }
        finished.wait(seen, rest);
    }
}

fn unjoined(reason: String, joined: bool) -> String {
    if joined {
        return reason;
    }
    format!("{reason}, and a reader of the child's output did not end within {LEAVE:?}")
}

/// `program` selects the executable; the child receives `aws` as `argv[0]`. `command` uses the first
/// value for each name in `call.env`.
fn command(program: PathBuf, call: &Call<'_>) -> Command {
    let cut = whole_seconds(call.cut).to_string();
    let mut command = Command::new(program);
    command
        .arg0(AWS)
        .args(call.argv)
        .args([
            "--no-paginate",
            "--output",
            "json",
            "--cli-read-timeout",
            &cut,
            "--cli-connect-timeout",
            &cut,
        ])
        .env_clear();
    environ::give(&mut command, call.env);
    command
        .env("AWS_PAGER", "")
        .env("AWS_CLI_AUTO_PROMPT", "off")
        .env("AWS_IGNORE_CONFIGURED_ENDPOINT_URLS", "true");
    if !call.retry {
        command
            .env("AWS_MAX_ATTEMPTS", "1")
            .env("AWS_RETRY_MODE", "standard");
    }
    command.stdin(Stdio::null());
    command
}

/// The last [`TAIL`] characters of `text`, counted in Unicode scalar values.
fn tail(text: &str) -> &str {
    let start = text
        .char_indices()
        .rev()
        .nth(TAIL - 1)
        .map_or(0, |(at, _)| at);
    &text[start..]
}

enum Waited {
    Raised(Interrupted),
    Cut(io::Result<()>),
    Failed(io::Error),
}

/// The count of a call's readers that have finished. Each finish wakes the thread blocked in
/// [`Finished::wait`].
#[derive(Default)]
struct Finished {
    count: Mutex<usize>,
    woken: Condvar,
}

impl Finished {
    /// The count is a plain number that every holder of the lock leaves whole, so a poisoned lock
    /// still reads true.
    fn lock(&self) -> MutexGuard<'_, usize> {
        self.count.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn count(&self) -> usize {
        *self.lock()
    }

    fn add(&self) {
        *self.lock() += 1;
        self.woken.notify_all();
    }

    /// Blocks until the count differs from `seen` or `timeout` passes. The count is compared under
    /// the lock before the thread blocks, so a reader that finished after the caller read `seen` ends
    /// the block at once.
    fn wait(&self, seen: usize, timeout: Duration) {
        self.wait_locked(self.lock(), seen, timeout);
    }

    /// [`Finished::wait`] for a caller that holds the lock, which the block releases.
    fn wait_locked(&self, count: MutexGuard<'_, usize>, seen: usize, timeout: Duration) {
        let _ = self
            .woken
            .wait_timeout_while(count, timeout, |count| *count == seen);
    }
}

/// Counts its reader as finished when the reader's thread drops it, at a return and at a panic alike.
/// The thread drops it after the value it returns is whole and its stream is closed, so a counted
/// reader has read its stream's end, failed, panicked, or observed cancellation, and holds its stream
/// no longer.
struct Notice(Arc<Finished>);

impl Drop for Notice {
    fn drop(&mut self) {
        self.0.add();
    }
}

/// Waits for the reply of `child`, which is its exit and the finish of both readers, until the limit
/// `cut` after `started` on the clock `now`. Each turn looks at the exit and at the count of
/// `finished`, then reads the record, then reads the clock. A reply is the answer when the clock,
/// read after the look that saw it, stands before the limit. A turn whose reading stands at or after
/// the limit is a cut, whatever its look saw. A signal the record raises takes precedence over both.
///
/// A turn that continues calls `pause` with `finished`, the count its look read and the time
/// [`block`] gives. `output` passes [`Finished::wait`], which blocks until a reader finishes or that
/// time has passed. A block that the host ends late is followed by a turn like any other, whose
/// reading decides between the answer and the cut.
///
/// Every `Err` return has closed `cancel`: the failed poll closes it, and the cut and a raised signal
/// close it in [`stop`]. `output` reports the failure without a second close.
#[expect(clippy::too_many_arguments, reason = "the wait's parts and its block")]
fn wait(
    record: &mut Record<'_>,
    child: &mut Child,
    cancel: &mut Cancel,
    finished: &Finished,
    started: Instant,
    cut: Duration,
    mut now: impl FnMut() -> Instant,
    mut pause: impl FnMut(&Finished, usize, Duration),
) -> Result<ExitStatus, Waited> {
    let end = started.checked_add(cut);
    loop {
        let seen = finished.count();
        let status = match child.try_wait() {
            Ok(status) => status,
            Err(error) => {
                cancel.close();
                return Err(Waited::Failed(error));
            }
        };
        if let Err(raised) = record.read() {
            let _ = stop(child, Some(cancel));
            return Err(Waited::Raised(raised));
        }
        let left = left_at(end, now());
        if left.is_zero() {
            return Err(Waited::Cut(stop(child, Some(cancel))));
        }
        if let Some(status) = status
            && seen == READERS
        {
            return Ok(status);
        }
        pause(finished, seen, block(seen, left));
    }
}

/// The longest block of a turn that found `finished` readers done and no reply, with `left` to the
/// limit: one [`EXIT_PAUSE`] once both readers have finished, when the exit alone is missing and no
/// notice will come, one [`SLICE`] before that, and `left` where it is shorter.
fn block(finished: usize, left: Duration) -> Duration {
    let pause = if finished == READERS {
        EXIT_PAUSE
    } else {
        SLICE
    };
    left.min(pause)
}

/// `stop` attempts to send SIGKILL to an unreaped child, closes `cancel` where one is given, at which
/// a reader in its poll leaves, and waits for the child. `child.wait()` can block indefinitely.
fn stop(child: &mut Child, cancel: Option<&mut Cancel>) -> io::Result<()> {
    let killed = child.kill();
    if let Some(cancel) = cancel {
        cancel.close();
    }
    let reaped = child.wait();
    killed.and(reaped.map(drop))
}

/// The cancel pipe of one call. Each reader polls the read end beside its stream. [`Cancel::close`]
/// attempts a one-byte write before dropping the write end on the first call. A reader exits when its
/// poll reports the byte or the closed end. The byte reaches the readers while a child that another
/// thread forked still holds a copy of the write end ahead of its `exec`. `Cancel` keeps a handle of
/// the read end for its own life, so the pipe has a reader when `close` writes.
struct Cancel {
    write: Option<PipeWriter>,
    read: Arc<PipeReader>,
}

impl Cancel {
    fn pipe() -> io::Result<Self> {
        let (read, write) = io::pipe()?;
        Ok(Self {
            write: Some(write),
            read: Arc::new(read),
        })
    }

    fn reader(&self) -> Arc<PipeReader> {
        Arc::clone(&self.read)
    }

    fn close(&mut self) {
        if let Some(mut write) = self.write.take() {
            let _ = write.write_all(&[0]);
        }
    }
}

/// A thread that reads `stream` to its end. Before each read it blocks until the stream has bytes or
/// its end to give or `cancelled` reports the call's cancel; from the cancel on the thread returns no
/// bytes and drops the stream, which closes it. A read that would block, as on a non-blocking stream
/// whose poll reported bytes that the read does not find, leads back to the poll. The thread closes
/// its stream and then counts itself in `finished`, at each of its ends.
fn read_all(
    stream: impl Read + AsFd + Send + 'static,
    cancelled: Arc<PipeReader>,
    finished: Arc<Finished>,
) -> io::Result<Reader> {
    thread::Builder::new().spawn(move || {
        let _notice = Notice(finished);
        // Locals drop in reverse order of declaration, at a return and at an unwind alike, so this
        // binding closes the stream ahead of the notice above. `join_within` joins a counted reader
        // with no bound and rests on that order.
        let mut stream = stream;
        let mut bytes = Vec::new();
        let mut buffer = [0; 8192];
        while readable(stream.as_fd(), cancelled.as_fd())? {
            match stream.read(&mut buffer) {
                Ok(0) => return Ok(bytes),
                Ok(read) => bytes.extend_from_slice(&buffer[..read]),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock
                    ) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(Vec::new())
    })
}

/// `readable` blocks until a read of `stream` would return or `cancelled` holds a byte or has lost its
/// write end. It returns false for a cancel, also when the stream is ready beside it.
///
/// # Errors
///
/// The poll fails other than by an interruption, after which it runs again.
fn readable(stream: BorrowedFd<'_>, cancelled: BorrowedFd<'_>) -> io::Result<bool> {
    let mut polled = [
        libc::pollfd {
            fd: cancelled.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        // SAFETY: `polled` holds two initialized `pollfd` values that outlive the call, and the count
        // is 2. Each names a descriptor its borrow keeps open.
        if unsafe { libc::poll(polled.as_mut_ptr(), 2, -1) } >= 0 {
            return Ok(polled[0].revents == 0);
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// `nonblocking` sets `O_NONBLOCK` on the open file description of `fd`, this call's read end of a
/// pipe, and keeps the description's other flags. The child's write end is another description and
/// stays blocking.
fn nonblocking(fd: BorrowedFd<'_>) -> io::Result<()> {
    let fd = fd.as_raw_fd();
    // SAFETY: The `BorrowedFd` keeps the descriptor open during `fcntl`, and `F_GETFL` accesses no
    // caller memory.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags == -1 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fcntl` with `F_SETFL` takes the same descriptor and an integer.
    if unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn decoded(joined: thread::Result<io::Result<Vec<u8>>>) -> io::Result<String> {
    let bytes =
        joined.map_err(|_| io::Error::other("a reader of the child's output panicked"))??;
    let text = String::from_utf8(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(newlines(text))
}

pub(crate) fn find(env: &[(OsString, OsString)], program: &str) -> Option<PathBuf> {
    let (_, path) = env.iter().find(|(name, _)| name == "PATH")?;
    path.as_bytes()
        .split(|&byte| byte == b':')
        .map(|directory| match directory {
            b"" => PathBuf::from("."),
            directory => PathBuf::from(OsStr::from_bytes(directory)),
        })
        .map(|directory| directory.join(program))
        .find(|candidate| {
            fs::metadata(candidate)
                .is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0)
        })
}

fn whole_seconds(cut: Duration) -> u128 {
    (u128::from(cut.as_secs()) + u128::from(cut.subsec_nanos() > 0)).max(1)
}

#[cfg(test)]
#[path = "launch_tests.rs"]
mod tests;
