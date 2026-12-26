//! The runner executes one TLC case.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::{
    Case, Error, configuration, ends_in_lasso, ends_with, exit_status, kill_basis, killing,
    needs_lasso, outcomes, parsed, state_counts, takes_step, uncovered,
};
use crate::environ::Environ;
use crate::fixtures::close;
use crate::json::{Integer, Object, Value};
use crate::text::Text;
use crate::{process, python};

pub(super) const LIMITS: Limits = Limits {
    sany: Duration::from_secs(600),
    tlc: Duration::from_secs(12_600),
    model: 16 * 1024 * 1024,
    log: 256 * 1024 * 1024,
};

#[derive(Clone, Copy)]
pub(super) struct Limits {
    sany: Duration,
    tlc: Duration,
    model: u64,
    pub(super) log: u64,
}

/// `RunFailure` covers failures in case processing, file operations, and Java execution.
#[derive(Debug)]
pub enum RunFailure {
    Io(io::Error),
    IoAt {
        path: PathBuf,
        error: io::Error,
    },
    Step {
        step: String,
        error: io::Error,
    },
    Case(Error),
    Decode {
        name: String,
        error: std::str::Utf8Error,
    },
    Invalid(String),
    Runtime(String),
    Limit(String),
    Sigchld(String),
    Interrupted(i32),
    Stream(io::Error),
}

impl RunFailure {
    pub fn class(&self) -> &'static str {
        match self {
            Self::Io(_)
            | Self::IoAt { .. }
            | Self::Step { .. }
            | Self::Case(Error::Os { .. })
            | Self::Stream(_) => "OSError",
            Self::Invalid(_) | Self::Case(Error::Refused(_)) => "ValueError",
            Self::Case(Error::NoStatus(_)) => "StopIteration",
            Self::Case(Error::Pattern(_)) => "error",
            Self::Case(Error::Type(_)) => "TypeError",
            Self::Decode { .. } => "UnicodeDecodeError",
            Self::Runtime(_) => "RuntimeError",
            Self::Limit(_) => "Limit",
            Self::Sigchld(_) => "Sigchld",
            Self::Interrupted(_) => "Interrupted",
        }
    }
}

impl fmt::Display for RunFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) | Self::Stream(error) => error.fmt(out),
            Self::IoAt { path, error } => write!(out, "{}: {error}", shown(path)),
            Self::Step { step, error } => write!(out, "{step}: {error}"),
            Self::Case(error) => error.fmt(out),
            Self::Decode { name, error } => write!(out, "{name} is not UTF-8: {error}"),
            Self::Interrupted(signal) => write!(out, "interrupted by signal {signal}"),
            Self::Invalid(text) | Self::Runtime(text) | Self::Limit(text) | Self::Sigchld(text) => {
                out.write_str(text)
            }
        }
    }
}

impl std::error::Error for RunFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error)
            | Self::IoAt { error, .. }
            | Self::Step { error, .. }
            | Self::Stream(error) => error.source(),
            Self::Case(error) => error.source(),
            _ => None,
        }
    }
}

impl From<Error> for RunFailure {
    fn from(error: Error) -> Self {
        Self::Case(error)
    }
}

impl From<crate::ownership::PathError> for RunFailure {
    fn from(error: crate::ownership::PathError) -> Self {
        Self::IoAt {
            path: error.path().to_owned(),
            error: error.into_error(),
        }
    }
}

fn shown(path: &Path) -> Text {
    Text::from_os(path.as_os_str())
}

pub(super) fn at(path: &Path) -> impl FnOnce(io::Error) -> RunFailure + '_ {
    |error| RunFailure::IoAt {
        path: path.to_owned(),
        error,
    }
}

fn during<'a>(step: &'a str, subject: &'a str) -> impl FnOnce(io::Error) -> RunFailure + 'a {
    move |error| RunFailure::Step {
        step: format!("{step} {subject}"),
        error,
    }
}

fn component(name: &str) -> Result<&Path, RunFailure> {
    let path = Path::new(name);
    if crate::paths::single(path.as_os_str()) {
        Ok(path)
    } else {
        Err(RunFailure::Invalid(format!("{name:?} is no file name")))
    }
}

/// Java on Linux splits the `-cp` operand at each colon, so a jar path that holds a colon names
/// other entries than the one file whose digest the run records.
pub(super) fn sole_entry(jar: &Path) -> Result<(), RunFailure> {
    let bytes = jar.as_os_str().as_encoded_bytes();
    if bytes.contains(&b':') {
        return Err(RunFailure::Invalid(format!(
            "the jar path {} holds a colon, which splits a Java class path",
            shown(jar)
        )));
    }
    if !bytes.is_ascii() {
        return Err(RunFailure::Invalid(format!(
            "the jar path {} holds a byte outside ASCII, which Java's decode of a class path can change",
            shown(jar)
        )));
    }
    Ok(())
}

/// # Errors
///
/// `read_limited` returns [`RunFailure::IoAt`] with `path` if the read fails and
/// [`RunFailure::Limit`] with `name` if the read yields more than `limit` bytes.
pub(super) fn read_limited(
    reader: impl Read,
    limit: u64,
    name: &dyn fmt::Display,
    path: &Path,
) -> Result<Vec<u8>, RunFailure> {
    let mut bytes = Vec::new();
    reader
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(at(path))?;
    if bytes.len() as u64 > limit {
        return Err(over_limit(name, limit));
    }
    Ok(bytes)
}

fn over_limit(name: &dyn fmt::Display, limit: u64) -> RunFailure {
    RunFailure::Limit(format!("{name} is larger than {limit} bytes"))
}

fn copied(case: &Case, source: &Path, directory: &Path, limit: u64) -> Result<Object, RunFailure> {
    let mut digests = BTreeMap::new();
    let mut target = None;
    for entry in fs::read_dir(source).map_err(at(source))? {
        let entry = entry.map_err(at(source))?;
        let name = entry.file_name();
        if !name.as_encoded_bytes().ends_with(b".tla") {
            continue;
        }
        let key = Text::from_os(&name);
        let path = entry.path();
        let input = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&path)
            .map_err(at(&path))?;
        let meta = input.metadata().map_err(at(&path))?;
        if !meta.is_file() {
            return Err(RunFailure::Invalid(format!("{key} is no regular file")));
        }
        let bytes = read_limited(input, limit, &key, &path)?;
        let output = directory.join(&name);
        let copy = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&output)
            .map_err(at(&output))?;
        let written = (&copy)
            .write_all(&bytes)
            .and_then(|()| copy.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777)));
        if written.is_ok() && case.mutation.is_some() && name == OsStr::new(&case.target) {
            target = Some((bytes, copy));
        } else {
            written.and(close(copy)).map_err(at(&output))?;
            digests.insert(key, string(python::hexdigest(&bytes)));
        }
    }
    if let Some((old, new)) = &case.mutation {
        let (bytes, copy) = target.ok_or_else(|| {
            RunFailure::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("{}: no copied mutation target", case.target),
            ))
        })?;
        let text = normalized(bytes, &case.target)?;
        if text.matches(old).count() != 1 {
            return Err(RunFailure::Invalid(format!(
                "{}: mutation target is not unique",
                case.name
            )));
        }
        let text = text.replace(old, new);
        let path = directory.join(&case.target);
        let rewritten = rewrite_copy(&path, &copy, text.as_bytes());
        rewritten.and(close(copy).map_err(at(&path)))?;
        digests.insert(
            Text::from(case.target.as_str()),
            string(python::hexdigest(text.as_bytes())),
        );
    }
    Ok(Object::from(digests))
}

fn rewrite_copy(path: &Path, copy: &File, bytes: &[u8]) -> Result<(), RunFailure> {
    let mut dst = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(at(path))?;
    let made = copy.metadata().map_err(at(path))?;
    let found = dst.metadata().map_err(at(path))?;
    if !found.is_file() || (made.dev(), made.ino()) != (found.dev(), found.ino()) {
        return Err(RunFailure::Invalid(format!(
            "{} is not the copied mutation target",
            shown(path)
        )));
    }
    dst.set_len(0)
        .and_then(|()| dst.write_all(bytes))
        .and(close(dst))
        .map_err(at(path))
}

pub(super) fn normalized(bytes: Vec<u8>, name: &str) -> Result<String, RunFailure> {
    String::from_utf8(bytes)
        .map(crate::text::newlines)
        .map_err(|error| RunFailure::Decode {
            name: name.to_owned(),
            error: error.utf8_error(),
        })
}

pub(super) fn new_file(path: &Path, data: &[u8]) -> Result<(), RunFailure> {
    write_with_close(path, data, close)
}

pub(super) fn write_with_close(
    path: &Path,
    data: &[u8],
    finish: impl FnOnce(File) -> io::Result<()>,
) -> Result<(), RunFailure> {
    write_created(path, data, finish, &mut false)
}

pub(super) fn write_created(
    path: &Path,
    data: &[u8],
    finish: impl FnOnce(File) -> io::Result<()>,
    created: &mut bool,
) -> Result<(), RunFailure> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| {
            *created = true;
            file.write_all(data).and(finish(file))
        })
        .map_err(at(path))
}

pub(super) fn string(value: impl Into<crate::text::Text>) -> Value {
    Value::String(value.into())
}

pub(super) fn strings<T: Into<crate::text::Text>>(values: impl IntoIterator<Item = T>) -> Value {
    Value::Array(values.into_iter().map(string).collect())
}

pub(super) fn check_interrupt(interrupt: Option<&process::Interrupt>) -> Result<(), RunFailure> {
    match interrupt.and_then(process::Interrupt::recorded) {
        Some(signal) => Err(RunFailure::Interrupted(signal)),
        None => Ok(()),
    }
}

pub(super) struct Java<'a> {
    pub(super) args: &'a [&'a OsStr],
    pub(super) directory: Option<&'a Path>,
    pub(super) environ: &'a Environ,
    pub(super) limit: Duration,
    pub(super) interrupt: Option<&'a process::Interrupt>,
    pub(super) expiry: &'a str,
}

const CAPTURE_JOIN: Duration = Duration::from_secs(1);
/// `REAP` bounds the polls for Java's exit status after SIGKILL.
const REAP: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Observed {
    Start,
    Exit,
    Deadline,
    EndOfFile,
    Cancelled,
    /// The capture reader uses `Failed` for every error `drain` returns.
    Failed,
    /// `capture_end` uses `Lost` for a reader that dropped its handle before publishing a result.
    Lost,
}

fn now(#[cfg_attr(not(test), expect(unused_variables))] observed: Observed) -> Instant {
    #[cfg(test)]
    if let Some(held) = tests::held_clock(observed) {
        return held;
    }
    Instant::now()
}

type CaptureEnd = (Instant, Result<Vec<u8>, RunFailure>);
type CaptureResult = Arc<Mutex<Option<CaptureEnd>>>;

struct Capture {
    cancel: Arc<AtomicBool>,
    task: JoinHandle<()>,
    result: CaptureResult,
}

impl Capture {
    fn start(
        reader: impl Read + AsRawFd + Send + 'static,
        limit: u64,
        name: String,
        before_read: impl FnOnce() + Send + 'static,
    ) -> io::Result<Self> {
        let cancel = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&cancel);
        let result: CaptureResult = Arc::default();
        let publish = Arc::clone(&result);
        let supervisor = thread::current();
        #[cfg(test)]
        let clock = tests::shared_clock();
        let task = thread::Builder::new().spawn(move || {
            #[cfg(test)]
            tests::adopt_clock(clock);
            before_read();
            let (observed, result) = match drain(reader, limit, &name, &stopped) {
                Ok((bytes, observed)) => (observed, Ok(bytes)),
                Err(error) => (Observed::Failed, Err(error)),
            };
            let finished = now(observed);
            *publish
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((finished, result));
            supervisor.unpark();
        })?;
        Ok(Self {
            cancel,
            task,
            result,
        })
    }

    fn cancel(self) -> bool {
        self.cancel.store(true, Ordering::Relaxed);
        let ended = process::polled(CAPTURE_JOIN, process::POLL, &|| false, || {
            Ok(self.task.is_finished().then_some(()))
        });
        if matches!(ended, Ok(Some(()))) {
            let _ = self.task.join();
            true
        } else {
            false
        }
    }
}

/// An empty acquired slot with one owner means the worker dropped its handle before publishing.
fn capture_end(result: &CaptureResult) -> Option<CaptureEnd> {
    let mut slot = match result.try_lock() {
        Ok(slot) => slot,
        Err(TryLockError::Poisoned(slot)) => slot.into_inner(),
        Err(TryLockError::WouldBlock) => return None,
    };
    slot.take().or_else(|| {
        (Arc::strong_count(result) == 1).then(|| {
            (
                now(Observed::Lost),
                Err(RunFailure::Io(io::Error::other(
                    "the Java capture reader exited without a result",
                ))),
            )
        })
    })
}

fn drain(
    mut reader: impl Read + AsRawFd,
    limit: u64,
    name: &str,
    cancel: &AtomicBool,
) -> Result<(Vec<u8>, Observed), RunFailure> {
    let mut bytes = Vec::new();
    let mut buf = [0; 8192];
    while !cancel.load(Ordering::Relaxed) {
        match reader.read(&mut buf) {
            Ok(0) => return Ok((bytes, Observed::EndOfFile)),
            Ok(count) if (bytes.len() as u64).saturating_add(count as u64) > limit => {
                return Err(over_limit(&name, limit));
            }
            Ok(count) => bytes.extend_from_slice(&buf[..count]),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                wait_for_pipe(&reader).map_err(during("the wait for", name))?;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(during("the read of", name)(error)),
        }
    }
    Ok((bytes, Observed::Cancelled))
}

fn wait_for_pipe(reader: &impl AsRawFd) -> io::Result<()> {
    let mut ready = libc::pollfd {
        fd: reader.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let time = poll_timeout(process::POLL)?;
    // SAFETY: ppoll gets one live writable pollfd, one live timespec, and a null sigmask.
    if unsafe { libc::ppoll(&mut ready, 1, &time, std::ptr::null()) } == -1 {
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    Ok(())
}

fn poll_timeout(pause: Duration) -> io::Result<libc::timespec> {
    // SAFETY: Every field of libc::timespec accepts zero as a valid integer value.
    let mut time: libc::timespec = unsafe { std::mem::zeroed() };
    time.tv_sec = pause.as_secs().try_into().map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "capture poll timeout is too long",
        )
    })?;
    time.tv_nsec = pause.subsec_nanos() as _;
    Ok(time)
}

struct LaunchedJava {
    child: Child,
    descriptor: OwnedFd,
    started: Instant,
}

impl LaunchedJava {
    /// `end` sends SIGKILL through `descriptor` because the descriptor identifies the launched
    /// Java process across PID reuse, then reaps Java through it. If the kernel refuses that
    /// signal while this process holds Java unreaped, `end` kills and reaps Java through `child`.
    /// If the kernel takes the signal and its `waitid` takes no process descriptor, as on Linux
    /// 5.3, `end` reaps the killed Java through `child`.
    ///
    /// After an accepted signal, `end` retains the first descriptor wait error for which
    /// [`java_ended`] and [`wait_unsupported`] are both false, reaps the killed Java through
    /// `child` in the same [`REAP`] poll, and returns an error.
    ///
    /// Each reap through `child` waits by Java's process id. The id names Java while this process
    /// is Java's only waiter, the premise [`run_case`] states for its caller; `end` checks no
    /// other waiter.
    ///
    /// # Errors
    ///
    /// After a signal failure for which [`java_ended`] is false, `end` returns the signal's
    /// error when the id names no child of this process, and otherwise an error of the kill or
    /// the reap of [`ended_by_id`].
    /// After [`process::killed_through`] succeeds, `end` propagates a [`reaped_by_id`] error if the
    /// poll has retained no descriptor wait error.
    /// With no retained descriptor wait error, `end` returns `TimedOut` if the final wait in
    /// [`reaped_within`] finds Java unreaped.
    /// With a retained descriptor wait error, `end` returns that error once `child` reaps Java,
    /// and the error of [`unreaped`] when that reap fails or times out.
    fn end(&mut self) -> io::Result<()> {
        self.end_by(REAP, reap_java)
    }

    /// [`reaped_within`] applies `limit` to the poll after an accepted signal and to the poll
    /// after a refused one. After a `reap` error for which [`wait_unsupported`] is true, the same
    /// step waits by Java's id and the next step calls `reap` again. After a retained error,
    /// each step waits by Java's id alone.
    fn end_by(
        &mut self,
        limit: Duration,
        reap: impl Fn(&OwnedFd) -> io::Result<Option<ExitStatus>>,
    ) -> io::Result<()> {
        match process::killed_through(&self.descriptor) {
            Err(error) if java_ended(&error) => return Ok(()),
            Err(error) => {
                return match process::answered(libc::P_PID, self.child.id(), libc::WNOHANG) {
                    Ok(process::Held::Gone) => Err(error),
                    _ => ended_by_id(&mut self.child, limit),
                };
            }
            Ok(()) => {}
        }
        let Self {
            child, descriptor, ..
        } = self;
        let mut failed = None;
        let ended = reaped_within(limit, || {
            if failed.is_none() {
                match reap(descriptor) {
                    Ok(status) => return Ok(status.map(drop)),
                    Err(error) if java_ended(&error) => return Ok(Some(())),
                    Err(error) if wait_unsupported(&error) => {}
                    Err(error) => failed = Some(error),
                }
            }
            reaped_by_id(child.id())
        });
        match (failed, ended) {
            (None, ended) => ended,
            (Some(error), Ok(())) => Err(error),
            (Some(error), Err(later)) => Err(unreaped(later, &error)),
        }
    }
}

/// `ended_by_id` sends SIGKILL to `child` by its process id and polls that id for the reap under
/// `limit`. The caller holds `child` unreaped, which keeps the id bound to it.
///
/// # Errors
///
/// Returns an error of the kill or the reap, or the `TimedOut` of [`reaped_within`].
fn ended_by_id(child: &mut Child, limit: Duration) -> io::Result<()> {
    child.kill()?;
    reaped_within(limit, || reaped_by_id(child.id()))
}

/// The poll's bound is `limit` or [`REAP`], whichever is shorter, so a `limit` that the monotonic
/// clock cannot add to its reading, such as `Duration::MAX`, polls for [`REAP`]. The poll measures
/// the bound from its start. The last `step` of [`process::polled`] can start before the bound
/// passes. If [`process::polled`] returns `None`, `reaped_within` calls `step` once more and
/// accepts a reap found after the bound.
///
/// # Errors
///
/// Returns an error of `step`, or `TimedOut` when that last call finds no reap.
fn reaped_within(
    limit: Duration,
    mut step: impl FnMut() -> io::Result<Option<()>>,
) -> io::Result<()> {
    let polled = process::polled(limit.min(REAP), process::POLL, &|| false, &mut step)?;
    match polled {
        Some(()) => Ok(()),
        None => step()?.ok_or_else(unended),
    }
}

/// For a positive `id` that fits `pid_t`, `reaped_by_id` calls `waitpid` once with `WNOHANG` and
/// returns `Some(())` when the call consumes the child's terminal status. It returns `None` when
/// `waitpid` returns zero, reports a stop, or fails with `EINTR`.
///
/// # Errors
///
/// `reaped_by_id` returns the conversion error for an `id` above `pid_t::MAX` and each `waitpid`
/// error other than `EINTR`.
fn reaped_by_id(id: u32) -> io::Result<Option<()>> {
    let id = libc::pid_t::try_from(id).map_err(io::Error::other)?;
    let mut status = 0;
    // SAFETY: `waitpid` writes the status through a pointer to a live local.
    let found = unsafe { libc::waitpid(id, &raw mut status, libc::WNOHANG) };
    if found == -1 {
        let error = io::Error::last_os_error();
        return match error.kind() {
            io::ErrorKind::Interrupted => Ok(None),
            _ => Err(error),
        };
    }
    let ended = libc::WIFEXITED(status) || libc::WIFSIGNALED(status);
    Ok((found == id && ended).then_some(()))
}

fn unended() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "Java did not end after SIGKILL")
}

/// `unreaped` combines a fallback wait failure or timeout (`later`) with the preceding
/// descriptor wait error (`wait`).
fn unreaped(later: io::Error, wait: &io::Error) -> io::Error {
    io::Error::new(
        later.kind(),
        format!("{later}, behind a failed wait through Java's process descriptor: {wait}"),
    )
}

fn reap_java(descriptor: &OwnedFd) -> io::Result<Option<ExitStatus>> {
    let id = libc::id_t::try_from(descriptor.as_raw_fd()).map_err(io::Error::other)?;
    // SAFETY: `descriptor` stays open for the call, and `info` is live writable `siginfo_t` storage.
    let (found, code, status) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(libc::P_PIDFD, id, &mut info, libc::WEXITED | libc::WNOHANG);
        (found, info.si_code, info.si_status())
    };
    if found == -1 {
        let error = io::Error::last_os_error();
        return match error.kind() {
            io::ErrorKind::Interrupted => Ok(None),
            _ => Err(error),
        };
    }
    let raw = match code {
        libc::CLD_EXITED => status << 8,
        libc::CLD_KILLED => status,
        libc::CLD_DUMPED => status | 0x80,
        _ => return Ok(None),
    };
    Ok(Some(ExitStatus::from_raw(raw)))
}

fn java_ended(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ESRCH | libc::ECHILD))
}

/// `wait_unsupported` holds for the error of a `waitid` that takes no process descriptor:
/// `EINVAL`, which Linux 5.3 returns for `P_PIDFD`, and `ENOSYS`.
fn wait_unsupported(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::EINVAL | libc::ENOSYS))
}

impl Java<'_> {
    fn spawn(&self, stdout: impl Fn() -> io::Result<Stdio>) -> Result<LaunchedJava, RunFailure> {
        self.spawn_with(stdout, process::pidfd)
    }

    fn spawn_with(
        &self,
        stdout: impl Fn() -> io::Result<Stdio>,
        pin: impl FnOnce(u32) -> io::Result<OwnedFd>,
    ) -> Result<LaunchedJava, RunFailure> {
        check_interrupt(self.interrupt)?;
        process::refuse_ignored_sigchld().map_err(RunFailure::Sigchld)?;
        let mut child = process::spawned(
            OsStr::new("java"),
            self.environ,
            process::Overlong::Refused,
            &mut |command| {
                command.args(self.args).stdout(stdout()?).stderr(stdout()?);
                if let Some(directory) = self.directory {
                    command.current_dir(directory);
                }
                Ok(())
            },
        )
        .map_err(at(Path::new("java")))?;
        let started = now(Observed::Start);
        let descriptor = match pin(child.id()) {
            Ok(descriptor) => descriptor,
            Err(error) => {
                ended_by_id(&mut child, REAP).map_err(during("the end of", "java"))?;
                return Err(at(Path::new("java"))(error));
            }
        };
        Ok(LaunchedJava {
            child,
            descriptor,
            started,
        })
    }

    fn execute(&self, stdout: impl Fn() -> io::Result<Stdio>) -> Result<ExitStatus, RunFailure> {
        self.supervise(&mut self.spawn(stdout)?, None)
            .map(|(status, _)| status)
    }

    fn supervise(
        &self,
        launched: &mut LaunchedJava,
        capture: Option<&CaptureResult>,
    ) -> Result<(ExitStatus, Option<Vec<u8>>), RunFailure> {
        self.supervise_with(launched, capture, LaunchedJava::end)
    }

    fn supervise_with(
        &self,
        launched: &mut LaunchedJava,
        capture: Option<&CaptureResult>,
        end: impl FnOnce(&mut LaunchedJava) -> io::Result<()>,
    ) -> Result<(ExitStatus, Option<Vec<u8>>), RunFailure> {
        let mut status = None;
        let outcome = self.observe(
            launched.started,
            &mut status,
            || reap_java(&launched.descriptor),
            capture,
            (now, |pending, pause| {
                if pending {
                    thread::park_timeout(pause);
                } else {
                    thread::sleep(pause);
                }
            }),
        );
        if outcome.is_err() {
            let ended = if status.is_none() {
                end(launched)
            } else {
                Ok(())
            };
            check_interrupt(self.interrupt)?;
            ended.map_err(during("the end of", "java"))?;
        }
        outcome
    }

    fn observe(
        &self,
        started: Instant,
        status: &mut Option<(ExitStatus, Instant)>,
        mut poll: impl FnMut() -> io::Result<Option<ExitStatus>>,
        capture: Option<&CaptureResult>,
        (mut now, mut wait): (impl FnMut(Observed) -> Instant, impl FnMut(bool, Duration)),
    ) -> Result<(ExitStatus, Option<Vec<u8>>), RunFailure> {
        let mut pause = process::FIRST_PAUSE;
        let mut bytes = None;
        loop {
            if status.is_none() {
                *status = poll()
                    .map_err(during("the wait for", "java"))?
                    .map(|status| (status, now(Observed::Exit)));
            }
            check_interrupt(self.interrupt)?;
            if let Some((_, observed)) = *status {
                self.completed_by(started, observed)?;
            }
            if bytes.is_none() {
                bytes = self.capture_bytes(capture, started)?;
                if bytes.is_some() {
                    pause = process::FIRST_PAUSE;
                }
            }
            let pending = capture.is_some() && bytes.is_none();
            if let Some((exit, _)) = *status
                && !pending
            {
                return Ok((exit, bytes));
            }
            let left = self
                .limit
                .saturating_sub(now(Observed::Deadline).saturating_duration_since(started));
            if left.is_zero() {
                break;
            }
            wait(pending, pause.min(left));
            pause = (pause * 2).min(process::POLL);
        }
        check_interrupt(self.interrupt)?;
        if bytes.is_none() {
            bytes = self.capture_bytes(capture, started)?;
        }
        if let (Some((exit, _)), Some(bytes)) = (*status, bytes) {
            return Ok((exit, Some(bytes)));
        }
        Err(RunFailure::Limit(self.expiry.to_owned()))
    }

    fn capture_bytes(
        &self,
        capture: Option<&CaptureResult>,
        started: Instant,
    ) -> Result<Option<Vec<u8>>, RunFailure> {
        let Some((finished, result)) = capture.and_then(capture_end) else {
            return Ok(None);
        };
        self.completed_by(started, finished)?;
        result.map(Some)
    }

    fn completed_by(&self, started: Instant, observed: Instant) -> Result<(), RunFailure> {
        if observed.saturating_duration_since(started) > self.limit {
            return Err(RunFailure::Limit(self.expiry.to_owned()));
        }
        Ok(())
    }

    pub(super) fn captured(
        &self,
        bytes: u64,
        name: &str,
    ) -> Result<(ExitStatus, Vec<u8>), RunFailure> {
        self.captured_with(bytes, name, std::convert::identity, drop)
    }

    fn captured_with<R: Read + AsRawFd + Send + 'static>(
        &self,
        bytes: u64,
        name: &str,
        wrap: impl FnOnce(io::PipeReader) -> R,
        release: impl FnOnce(io::PipeWriter) + Send + 'static,
    ) -> Result<(ExitStatus, Vec<u8>), RunFailure> {
        let (reader, writer) = io::pipe().map_err(during("the pipe of", name))?;
        // SAFETY: The new reader owns its descriptor, and F_SETFL takes an integer flag mask.
        if unsafe {
            libc::fcntl(
                reader.as_raw_fd(),
                libc::F_SETFL,
                libc::c_ulong::from(libc::O_NONBLOCK.cast_unsigned()),
            )
        } == -1
        {
            let error = io::Error::last_os_error();
            return Err(during("the pipe of", name)(error));
        }
        let (launching, handoff) = mpsc::channel::<()>();
        // Reverse drop order also releases the launcher's writer before the sender on unwind.
        let writer = Arc::new(writer);
        let held_writer = Arc::clone(&writer);
        let capture = Capture::start(wrap(reader), bytes, name.to_owned(), move || {
            let _ = handoff.recv();
            release(Arc::into_inner(held_writer).expect("the launcher released the writer"));
        })
        .map_err(during("the reader of", name))?;
        let launched = self.spawn(|| writer.try_clone().map(Stdio::from));
        drop(writer);
        drop(launching);
        match launched.and_then(|mut child| self.supervise(&mut child, Some(&capture.result))) {
            Ok((status, bytes)) => Ok((status, bytes.expect("a completed capture has bytes"))),
            Err(mut error) => {
                let joined = capture.cancel();
                if !joined && let RunFailure::Limit(text) = &mut error {
                    text.push_str("; Java capture reader did not stop after cancellation");
                }
                Err(error)
            }
        }
    }
}

fn checked_log<'a>(
    case: &Case,
    path: &Path,
    code: i32,
    bytes: &'a [u8],
    actions: Option<&[String]>,
) -> Result<&'a str, RunFailure> {
    let refuse =
        |reason| RunFailure::Runtime(format!("{}: {reason}; see {}", case.name, shown(path)));
    let log = std::str::from_utf8(bytes)
        .map_err(|error| refuse(format!("tlc.log is not UTF-8 ({error})")))?;
    if outcomes(log) != [case.expected.as_str()] || code != i32::from(exit_status(&case.expected)?)
    {
        return Err(refuse(format!("unexpected TLC outcome or exit {code}")));
    }
    if code == 0
        && let Some(action) = uncovered(case, log)?.first()
    {
        return Err(RunFailure::Runtime(format!(
            "{}: no coverage for {action}",
            case.name
        )));
    }
    if let Some(actions) = actions
        && !takes_step(log, actions)
    {
        return Err(refuse(format!(
            "the counterexample takes no step of {}",
            python::repr(&strings(actions.iter().map(String::as_str)))
        )));
    }
    if !case.ends.is_empty() && !ends_with(log, &case.ends) {
        return Err(refuse(format!(
            "the counterexample does not end with a step of {}",
            python::repr(&strings(case.ends.iter().map(String::as_str)))
        )));
    }
    if needs_lasso(case) && !ends_in_lasso(log) {
        return Err(refuse(
            "the temporal counterexample holds no back-to-state line".to_owned(),
        ));
    }
    Ok(log)
}

fn actions(case: &Case, source: &Path) -> Result<Option<Vec<String>>, RunFailure> {
    if killing(case)?.is_none() {
        return Ok(None);
    }
    let Some(Value::Array(values)) = kill_basis(case, source)?.remove("actions") else {
        unreachable!("a kill basis always supplies the actions array");
    };
    if values.is_empty() {
        return Err(RunFailure::Invalid(format!(
            "{}: no action of Next reaches the definition the mutation edits",
            case.name
        )));
    }
    Ok(Some(
        values
            .into_iter()
            .map(|value| match value {
                Value::String(action) => action
                    .to_str()
                    .expect("the action is a definition name")
                    .to_owned(),
                _ => unreachable!("a kill basis writes actions as names"),
            })
            .collect(),
    ))
}

pub(super) struct Paths<'a> {
    pub(super) source: &'a Path,
    pub(super) output: &'a Path,
    pub(super) jar: &'a Path,
}

/// `run_case` runs TLC with `model.cfg` only after SANY exits successfully and its output passes the case's parse check.
///
/// The caller is the only waiter for the Java children this call starts, a wait for any child
/// included, and keeps SIGCHLD at its default action or at a handler with `SA_NOCLDWAIT` clear,
/// from the call to its return. The runner reads the disposition once ahead of each start and
/// looks for no other waiter. Its cleanup waits for Java by process id on three paths, and the
/// id names Java only under that premise: a second waiter that reaps Java frees the id for
/// another child of this process.
pub fn run_case(
    case: &Case,
    source: &Path,
    output: &Path,
    jar: &Path,
    workers: &Integer,
    environ: &Environ,
    out: &mut dyn Write,
) -> Result<Object, RunFailure> {
    run_with(
        case,
        Paths {
            source,
            output,
            jar,
        },
        workers,
        environ,
        out,
        LIMITS,
        None,
    )
}

pub(super) fn run_with(
    case: &Case,
    paths: Paths<'_>,
    workers: &Integer,
    environ: &Environ,
    out: &mut dyn Write,
    limits: Limits,
    interrupt: Option<&process::Interrupt>,
) -> Result<Object, RunFailure> {
    check_interrupt(interrupt)?;
    sole_entry(paths.jar)?;
    case.clone().checked()?;
    let directory = paths.output.join(component(&case.name)?);
    component(&case.module)?;
    if case.mutation.is_some() {
        component(&case.target)?;
    }
    DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .map_err(at(&directory))?;
    let mut inputs = copied(case, paths.source, &directory, limits.model)?;
    let actions = actions(case, paths.source)?;
    let config = configuration(case, paths.source)?;
    new_file(&directory.join("model.cfg"), config.as_bytes())?;
    inputs.insert("model.cfg", string(python::hexdigest(config.as_bytes())));

    let module = format!("{}.tla", case.module);
    let base = [
        OsStr::new("-Xmx4g"),
        OsStr::new("-XX:+UseParallelGC"),
        OsStr::new("-cp"),
        paths.jar.as_os_str(),
    ];
    let sany = base
        .into_iter()
        .chain(["tla2sany.SANY", module.as_str()].map(OsStr::new))
        .collect::<Vec<_>>();
    let (status, sany) = Java {
        args: &sany,
        directory: Some(&directory),
        environ,
        limit: limits.sany,
        interrupt,
        expiry: &format!(
            "{}: tla2sany.SANY did not end within {} seconds",
            case.name,
            limits.sany.as_secs_f64()
        ),
    }
    .captured(limits.log, "SANY output")?;
    let sany = normalized(sany, "SANY output")?;
    let sany_log = directory.join("sany.log");
    new_file(&sany_log, sany.as_bytes())?;
    if !status.success() || !parsed(case, &sany) {
        return Err(RunFailure::Runtime(format!(
            "{}: SANY failed; see {}",
            case.name,
            shown(&sany_log)
        )));
    }

    let sany_digest = python::hexdigest(sany.as_bytes());
    drop(sany);
    let workers = workers.to_string();
    let tail = [
        "tlc2.TLC",
        "-workers",
        workers.as_str(),
        "-fp",
        "0",
        "-seed",
        "1",
        "-coverage",
        "1",
    ]
    .into_iter()
    .chain(
        case.liveness
            .then_some(["-lncheck", "final"])
            .into_iter()
            .flatten(),
    )
    .chain(["-config", "model.cfg", module.as_str()]);
    let tlc = base
        .into_iter()
        .chain(tail.map(OsStr::new))
        .collect::<Vec<_>>();
    let started = Instant::now();
    progress(out, &format!("RUN  {}", case.name))?;
    let path = directory.join("tlc.log");
    let mut log = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(&path)
        .map_err(at(&path))?;
    let status = Java {
        args: &tlc,
        directory: Some(&directory),
        environ,
        limit: limits.tlc,
        interrupt,
        expiry: &format!(
            "{}: tlc2.TLC did not end within {} seconds; see {}",
            case.name,
            limits.tlc.as_secs_f64(),
            shown(&path)
        ),
    }
    .execute(|| log.try_clone().map(Stdio::from))?;
    let created = log.metadata().map_err(at(&path))?;
    let named = fs::symlink_metadata(&path).map_err(at(&path))?;
    if (created.dev(), created.ino()) != (named.dev(), named.ino()) {
        return Err(RunFailure::Invalid(format!(
            "{} is not the created TLC log",
            shown(&path)
        )));
    }
    log.seek(SeekFrom::Start(0)).map_err(at(&path))?;
    let bytes = read_limited(&log, limits.log, &"tlc.log", &path);
    let closed = close(log).map_err(at(&path));
    let bytes = bytes.and_then(|bytes| closed.map(|()| bytes))?;
    let code = process::exit_code(status);
    let validated = checked_log(case, &path, code, &bytes, actions.as_deref())?;
    let Some(Value::Float(seconds)) =
        python::round(&Value::Float(started.elapsed().as_secs_f64()), 2)
    else {
        unreachable!("rounding elapsed seconds returns a float");
    };
    progress(
        out,
        &format!("PASS {} ({}s)", case.name, python::repr_float(seconds)),
    )?;

    let mut logs = Object::new();
    logs.insert("sany.log", string(sany_digest));
    logs.insert("tlc.log", string(python::hexdigest(&bytes)));
    let mut result = Object::new();
    for (name, value) in [
        ("case", string(case.name.as_str())),
        ("tier", string(case.tier.as_str())),
        ("expected", string(case.expected.as_str())),
        (
            "returncode",
            Value::Integer(
                Integer::from_digits(code.is_negative(), &code.unsigned_abs().to_string())
                    .expect("an exit code fits the JSON integer"),
            ),
        ),
        (
            "coverage",
            strings(case.coverage.iter().map(String::as_str)),
        ),
        ("liveness", Value::Bool(case.liveness)),
        ("seconds", Value::Float(seconds)),
        (
            "command",
            strings(
                [OsStr::new("java")]
                    .into_iter()
                    .chain(tlc)
                    .map(Text::from_os),
            ),
        ),
        (
            "states",
            state_counts(validated).map_or(Value::Null, strings),
        ),
        ("inputs", Value::Object(inputs)),
        ("logs", Value::Object(logs)),
    ] {
        result.insert(name, value);
    }
    Ok(result)
}

pub(super) fn progress(out: &mut dyn Write, line: &str) -> Result<(), RunFailure> {
    writeln!(out, "{line}")
        .and_then(|()| out.flush())
        .map_err(RunFailure::Stream)
}

#[cfg(test)]
#[path = "run_tests.rs"]
pub(super) mod tests;
