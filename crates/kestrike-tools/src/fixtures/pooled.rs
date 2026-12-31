//! Parallel Quint trace generation. Each trace records the model digest in `model_sha256` and the digest of each further
//! model file of its writer under that file's member.
//!
//! Each job starts Quint in its trace directory. On Linux,
//! `quint::run_with_limit` and `quint::run` use the same `PATH` search for a bare `--quint` name.
//! The pool resolves a `--quint` value that holds a `/` once, against the writer's working
//! directory.
//!
//! On Linux, each job with a `limit` leads its own process group and starts on a thread of its
//! own. Each limited start needs a permit to run Quint.
//!
//! A writer whose jobs have a limit records SIGINT, SIGTERM and SIGHUP. [`publish`] reads that
//! record once, behind its check of the staged traces and ahead of its first install. A signal
//! recorded by that read publishes nothing, and the writer exits with 128 plus the signal's
//! number. A run that passed that read publishes every trace or fails by its own error.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
#[cfg(target_os = "linux")]
use std::process::Command;
use std::process::Stdio;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use super::args::{PooledOptions, parse_pooled};
use super::quint::Failure;
use super::write::{self, Model, Trace, at, close};
use crate::json::{self, Integer, Object, Text, Value};
use crate::paths;
use crate::python::{FLOAT_TEXT_BYTES, with_float_text};
use crate::quint_check::{FIXTURE_LIMIT, Source};

#[derive(Clone, Copy)]
pub enum OutputPolicy {
    Existing,
    Empty,
    EmptyResolved,
}

#[derive(Clone, Copy)]
pub enum PoolStyle {
    Standard,
    Tenure,
}

pub struct Pooled<'a> {
    pub model: &'a Model,
    pub output: OutputPolicy,
    pub style: PoolStyle,
    /// The model files that the case text imports beside the model. The writer reads each once and lays an unchanged
    /// copy beside the model's in every work directory.
    pub sources: &'a [Source],
    /// What Quint checks in every state of a trace's run, and `safety` where it is `None`: a name or an expression over
    /// the trace's case text.
    pub invariant: Option<fn(&Trace) -> String>,
}

pub type Validate = fn(&Object, &Trace) -> Result<(), String>;

pub fn accept(_: &Object, _: &Trace) -> Result<(), String> {
    Ok(())
}

/// `write_pooled` runs one pooled writer and returns its exit code: 0 for a published batch and
/// the code `write::options` gives a refused option list. `build` gets the text of the model, from the one read that the
/// recorded digest and every copy come from.
/// A failure of the install loop of [`publish`] exits 1. Every other failure exits with 128 plus the number of a signal the
/// handlers have recorded by then, and 1 where they recorded none. A report that cannot be
/// written to standard error turns the code into 120.
///
/// On Linux, where the jobs have a limit, `write_pooled` installs the handlers of
/// `process::install_handlers` for the whole process and leaves them installed at its return,
/// with the signal they recorded. A process calls it once, as each writer's tool does.
///
/// The caller is the only waiter of the jobs' children until `write_pooled` returns. It keeps
/// SIGCHLD at its default disposition or at a handler, with `SA_NOCLDWAIT` clear.
pub fn write_pooled(
    pool: &Pooled<'_>,
    top: &Path,
    args: &[OsString],
    build: impl FnOnce(&str) -> Result<Vec<Trace>, String>,
    validate: Validate,
) -> u8 {
    let model = pool.model;
    let opts = match write::options(
        model.tool,
        parse_pooled(model.tool, model.about, args, model.limit),
    ) {
        Ok(options) => options,
        Err(code) => return code,
    };
    if let Err(error) = record_signals(opts.limit) {
        return write::fail(model.tool, &format!("the signal handlers: {error}"), 1);
    }
    match generate(pool, top, &opts, build, validate) {
        Ok(()) => 0,
        Err(fault) => {
            let code = if fault.committed {
                1
            } else {
                signal_code().unwrap_or(1)
            };
            write::fail(model.tool, &fault.text, code)
        }
    }
}

/// A failed run of a pooled writer. `committed` marks a failure of the install loop of
/// [`publish`], which runs after `recorded` has returned `None` there. The writer exits 1 for a
/// committed failure and with 128 plus a recorded signal for every other failure.
#[derive(Debug, PartialEq, Eq)]
struct Fault {
    committed: bool,
    text: String,
}

impl From<String> for Fault {
    fn from(text: String) -> Self {
        Self {
            committed: false,
            text,
        }
    }
}

/// On Linux, each job with a `limit` leads its own process group, and a signal sent to the
/// writer's process group targets that group's members.
fn record_signals(limit: Option<Duration>) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    if limit.is_some() {
        return crate::process::install_handlers();
    }
    let _ = limit;
    Ok(())
}

fn signal_code() -> Option<u8> {
    let signal = u8::try_from(super::quint::recorded()?).ok()?;
    signal.checked_add(128)
}

fn empty(path: &Path, resolved: bool) -> Result<(), String> {
    match fs::read_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(at(path)(error)),
        Ok(mut entries) => match entries.next().transpose().map_err(at(path))? {
            None => Ok(()),
            Some(_) if resolved => Err(at(path)("the output directory holds entries")),
            Some(_) => Err("the output directory holds entries".into()),
        },
    }
}

fn output(policy: OutputPolicy, path: &Path) -> Result<PathBuf, String> {
    let path = if path.as_os_str().is_empty() {
        Path::new(".")
    } else {
        path
    };
    let at = paths::resolve(path).map_err(|error| format!("--output: {error}"))?;
    if matches!(policy, OutputPolicy::Empty) {
        empty(&at, false)?;
    }
    Ok(at)
}

/// The pool resolves a `quint` that holds a `/` against the writer's working directory before
/// starting jobs.
fn program(quint: &OsStr) -> Result<OsString, String> {
    if quint.as_bytes().contains(&b'/') {
        return paths::resolve(Path::new(quint))
            .map(PathBuf::into_os_string)
            .map_err(at(Path::new(quint)));
    }
    Ok(quint.to_owned())
}

fn generate(
    pool: &Pooled<'_>,
    top: &Path,
    options: &PooledOptions,
    build: impl FnOnce(&str) -> Result<Vec<Trace>, String>,
    validate: Validate,
) -> Result<(), Fault> {
    let recorded = &super::quint::recorded;
    let (out, traces, staged) = staged(pool, top, options, build, validate, recorded)?;
    publish(pool.output, &out, &traces, staged, recorded)
}

/// On success, `staged` returns the output directory with the traces and their staged files,
/// paired by declaration order.
fn staged(
    pool: &Pooled<'_>,
    top: &Path,
    options: &PooledOptions,
    build: impl FnOnce(&str) -> Result<Vec<Trace>, String>,
    validate: Validate,
    recorded: &(dyn Fn() -> Option<i32> + Sync),
) -> Result<(PathBuf, Vec<Trace>, Vec<Staged>), String> {
    let out = output(pool.output, Path::new(&options.paths.output))?;
    if matches!(pool.output, OutputPolicy::EmptyResolved) {
        empty(&out, true)?;
    }
    let quint = program(&options.paths.quint)?;
    let source = write::model_path(top, pool.model);
    let (bytes, _) = bounded_file(&source).map_err(at(&source))?;
    let text = std::str::from_utf8(&bytes).map_err(at(&source))?;
    let traces = build(text)?;
    if traces.is_empty() {
        return Err("the writer declares no traces".into());
    }
    let mut names = BTreeSet::new();
    for trace in &traces {
        if !names.insert(trace.name()) {
            return Err(format!("{}: declared twice", trace.name()));
        }
        let destination = out.join(leaf(trace));
        match destination.symlink_metadata() {
            Ok(status) if status.is_dir() => {
                return Err(at(&destination)("the trace destination is a directory"));
            }
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(at(&destination)(error)),
        }
    }
    for trace in &traces {
        let leaf = leaf(trace);
        if names.contains(leaf.as_str()) {
            return Err(format!(
                "{leaf}: a work directory and trace destination share this name"
            ));
        }
    }
    let read = |source: &Source| {
        let path = top.join("quint").join(source.file);
        let (bytes, _) = bounded_file(&path).map_err(at(&path))?;
        std::str::from_utf8(&bytes).map_err(at(&path))?;
        let digest = crate::python::hexdigest(&bytes);
        Ok((*source, bytes, digest))
    };
    let sources = pool.sources.iter().map(read);
    let job = Job {
        pool,
        out: &out,
        quint: &quint,
        limit: options.limit,
        text,
        digest: crate::python::hexdigest(&bytes),
        sources: sources.collect::<Result<_, String>>()?,
        validate,
        recorded,
    };
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&out)
        .map_err(at(&out))?;
    let staged = scheduled(&traces, options.jobs, |trace| job.one(trace))?;
    Ok((out, traces, staged))
}

struct Queue<'a, T> {
    pending: std::iter::Enumerate<std::slice::Iter<'a, Trace>>,
    done: Vec<(usize, Result<T, String>)>,
    stopped: bool,
}

impl<'a, T> Queue<'a, T> {
    fn claim(&mut self) -> Option<(usize, &'a Trace)> {
        if self.stopped {
            None
        } else {
            self.pending.next()
        }
    }

    fn complete(&mut self, at: usize, result: Result<T, String>) {
        self.stopped |= result.is_err();
        self.done.push((at, result));
    }
}

fn scheduled<T: Send>(
    traces: &[Trace],
    jobs: usize,
    one: impl Fn(&Trace) -> Result<T, String> + Sync,
) -> Result<Vec<T>, String> {
    scheduled_with(traces, jobs, one, || Ok(thread::Builder::new()))
}

fn scheduled_with<T: Send>(
    traces: &[Trace],
    jobs: usize,
    one: impl Fn(&Trace) -> Result<T, String> + Sync,
    mut worker: impl FnMut() -> io::Result<thread::Builder>,
) -> Result<Vec<T>, String> {
    let queue = Mutex::new(Queue {
        pending: traces.iter().enumerate(),
        done: Vec::with_capacity(traces.len()),
        stopped: false,
    });
    let run = || loop {
        let next = queue.lock().expect("queue operations do not panic").claim();
        let Some((at, trace)) = next else { return };
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(trace)));
        let result = match result {
            Ok(result) => result,
            Err(panic) => {
                queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .stopped = true;
                std::panic::resume_unwind(panic);
            }
        };
        queue
            .lock()
            .expect("queue operations do not panic")
            .complete(at, result);
    };
    thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut start_failed = None;
        for _ in 0..jobs.min(traces.len()) {
            match worker().and_then(|builder| builder.spawn_scoped(scope, run)) {
                Ok(handle) => handles.push(handle),
                Err(error) => {
                    queue.lock().expect("queue operations do not panic").stopped = true;
                    start_failed = Some(error);
                    break;
                }
            }
        }
        let mut panics = Vec::new();
        for handle in handles {
            if let Err(payload) = handle.join() {
                panics.push(payload);
            }
        }
        let result = if let Some(error) = start_failed {
            Err(format!("a Quint worker did not start: {error}"))
        } else if !panics.is_empty() {
            Err("a Quint worker panicked".to_owned())
        } else {
            Ok(())
        };
        // Dropping a panic payload can run a destructor that panics.
        for payload in panics {
            std::mem::forget(payload);
        }
        result
    })?;
    let Queue { mut done, .. } = queue.into_inner().expect("queue operations do not panic");
    done.sort_unstable_by_key(|(at, _)| *at);
    let written = done
        .into_iter()
        .map(|(_, result)| result)
        .collect::<Result<Vec<_>, _>>()?;
    if written.len() != traces.len() {
        return Err("the pool did not run every trace".into());
    }
    Ok(written)
}

fn leaf(trace: &Trace) -> String {
    format!("{}.itf.json", trace.name())
}
struct Job<'a> {
    pool: &'a Pooled<'a>,
    out: &'a Path,
    quint: &'a OsStr,
    limit: Option<Duration>,
    text: &'a str,
    digest: String,
    /// Each of the pool's sources with its bytes and their digest.
    sources: Vec<(Source, Vec<u8>, String)>,
    validate: Validate,
    /// The read of the writer's signal record. `one` calls it at its entry and again ahead of the
    /// job's start, so a signal recorded while the job prepares its directory starts no Quint.
    recorded: &'a (dyn Fn() -> Option<i32> + Sync),
}

struct Staged {
    states: String,
    path: Option<PathBuf>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(path) = &self.path {
            let _ = fs::remove_file(path);
        }
    }
}

impl Job<'_> {
    fn one(&self, trace: &Trace) -> Result<Staged, String> {
        let unsignalled = || match (self.recorded)() {
            Some(signal) => Err(format!("{}: the writer took signal {signal}", trace.name())),
            None => Ok(()),
        };
        unsignalled()?;
        let model = self.pool.model;
        let directory = self.out.join(trace.name());
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .map_err(at(&directory))?;
        write::write_inputs(model, trace, &directory, self.text, close)?;
        for (source, bytes, _) in &self.sources {
            let path = directory.join(source.file);
            laid(&path, bytes).map_err(at(&path))?;
        }
        let (main, init) = match self.pool.style {
            PoolStyle::Standard => (None, None),
            PoolStyle::Tenure => (Some("coreCase"), Some("caseInit")),
        };
        let raw = Path::new("quint.itf.json");
        let mut argv = write::arguments_with_frame(model, trace, raw, main, init);
        if let Some(invariant) = self.pool.invariant {
            let flag = argv.iter().position(|word| word == "--invariant");
            argv[flag.expect("the arguments name an invariant") + 1] = invariant(trace).into();
        }
        unsignalled()?;
        started(self.quint, &argv, &directory, Stdio::null, self.limit)
            .map_err(|error| format!("{}: {}", trace.name(), told(&error)))?;
        let (mut data, format, mode) = read_trace(&directory.join(raw))
            .map_err(|error| format!("{}: Quint wrote no readable trace: {error}", trace.name()))?;
        let Some(Value::Array(states)) = data.get("states") else {
            unreachable!("read_trace checked the states")
        };
        write::check_length(trace, states.len())?;
        (self.validate)(&data, trace).map_err(|error| format!("{}: {error}", trace.name()))?;
        let path = directory.join(format!("{}.new", leaf(trace)));
        let mut meta = Object::new();
        meta.insert("format", format);
        meta.insert(model.name, Value::Object(self.record(trace)));
        data.insert("#meta", Value::Object(meta));
        let data = Value::Object(data);
        // The trace's text embeds the text of `states`, and sorting members preserves its byte length.
        // A trace within the limit therefore has a sorted states text within the limit.
        admitted(&data).map_err(at(&path))?;
        let states = match &data {
            Value::Object(members) => members.get("states"),
            _ => None,
        };
        let states = states.expect("read_trace checked the states");
        let states = json::try_text_sorted(states).map_err(at(&path))?;
        let text = json::dump(&data);
        check_size(text.len()).map_err(at(&path))?;
        write::stage(&path, mode, &text)?;
        Ok(Staged {
            states,
            path: Some(path),
        })
    }

    fn record(&self, trace: &Trace) -> Object {
        let mut record = Object::new();
        record.insert("model_sha256", Value::String(self.digest.as_str().into()));
        for (source, _, digest) in &self.sources {
            record.insert(source.member, Value::String(digest.as_str().into()));
        }
        trace_fields(&mut record, self.pool.style, trace);
        record
    }
}

/// `laid` writes `bytes` to a new file at `path`.
fn laid(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write::fits(bytes.len())?;
    let mut new = fs::File::create_new(path)?;
    let written = new.write_all(bytes);
    written.and(close(new))
}

/// `told` formats `failure` for the job report.
fn told(failure: &Failure) -> String {
    #[cfg(target_os = "linux")]
    if let Failure::Group {
        cause,
        end: Err(error),
    } = failure
        && error.get_ref().is_some_and(|inner| inner.is::<StayedOut>())
    {
        use super::quint::Cause;
        return match cause {
            Cause::Signal(signal) => format!("the writer took signal {signal}; {error}"),
            Cause::Start(limit) | Cause::Limit(limit) => format!(
                "Quint did not start within {} seconds; {error}",
                limit.as_secs_f64()
            ),
        };
    }
    failure.to_string()
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
struct StayedOut;

#[cfg(target_os = "linux")]
impl std::fmt::Display for StayedOut {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "the start stayed out behind its cut; its permit is taken, so it starts no Quint",
        )
    }
}

#[cfg(target_os = "linux")]
impl std::error::Error for StayedOut {}

#[cfg(target_os = "linux")]
fn permit() -> io::Result<std::os::fd::OwnedFd> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    // SAFETY: `eventfd` takes two integers and touches no memory of the caller.
    let made = unsafe { libc::eventfd(1, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if made < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `eventfd` returned an open descriptor that this value alone owns.
    let made = unsafe { OwnedFd::from_raw_fd(made) };
    if made.as_raw_fd() > libc::STDERR_FILENO {
        return Ok(made);
    }
    // A child's stream settings replace its descriptors 0 to 2 ahead of its hooks, so the hook
    // reads the permit through a copy above them. The copy shares the count and the
    // nonblocking mode of `made`, which closes at this return.
    // SAFETY: `F_DUPFD_CLOEXEC` uses only the open descriptor of `made` and its integer minimum.
    let copy = unsafe {
        libc::fcntl(
            made.as_raw_fd(),
            libc::F_DUPFD_CLOEXEC,
            libc::STDERR_FILENO + 1,
        )
    };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fcntl` returned a new descriptor that this value alone owns.
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

#[cfg(target_os = "linux")]
fn took(permit: std::os::fd::BorrowedFd<'_>) -> bool {
    use std::os::fd::AsRawFd;

    let mut count = [0_u8; size_of::<u64>()];
    // SAFETY: `read` writes at most `count.len()` bytes into `count`, which lives through the
    // call.
    let read = unsafe { libc::read(permit.as_raw_fd(), count.as_mut_ptr().cast(), count.len()) };
    usize::try_from(read) == Ok(count.len()) && u64::from_ne_bytes(count) == 1
}

#[cfg(target_os = "linux")]
struct Cut<'a> {
    permit: std::os::fd::BorrowedFd<'a>,
    limit: Duration,
    recorded: &'a dyn Fn() -> Option<i32>,
    clock: &'a dyn Fn() -> std::time::Instant,
    began: std::cell::OnceCell<std::time::Instant>,
    cause: std::cell::Cell<Option<super::quint::Cause>>,
    refused: std::cell::Cell<bool>,
}

#[cfg(target_os = "linux")]
impl<'a> Cut<'a> {
    const AT_LIMIT: i32 = 0;

    fn new(
        permit: std::os::fd::BorrowedFd<'a>,
        limit: Duration,
        recorded: &'a dyn Fn() -> Option<i32>,
        clock: &'a dyn Fn() -> std::time::Instant,
    ) -> Self {
        Self {
            permit,
            limit,
            recorded,
            clock,
            began: std::cell::OnceCell::new(),
            cause: std::cell::Cell::new(None),
            refused: std::cell::Cell::new(false),
        }
    }

    fn read(&self) -> Option<i32> {
        use super::quint::Cause;

        let cause = match ((self.recorded)(), self.cause.get()) {
            (Some(signal), _) => Cause::Signal(signal),
            (None, Some(cause)) => cause,
            (None, None) => {
                let now = (self.clock)();
                let began = *self.began.get_or_init(|| now);
                if now.saturating_duration_since(began) < self.limit {
                    return None;
                }
                Cause::Start(self.limit)
            }
        };
        if self.cause.replace(Some(cause)).is_none() {
            self.refused.set(took(self.permit));
        }
        Some(match cause {
            Cause::Signal(signal) => signal,
            Cause::Start(_) | Cause::Limit(_) => Self::AT_LIMIT,
        })
    }

    fn reported(&self, failure: Failure) -> Failure {
        let Some(cause) = self.cause.get() else {
            return failure;
        };
        let refused = self.refused.get();
        let refusal = || Err(io::Error::new(io::ErrorKind::TimedOut, StayedOut));
        let end = match failure {
            Failure::Start(error) if refused && error.raw_os_error() == Some(libc::ECANCELED) => {
                refusal()
            }
            Failure::Group {
                end: Err(error), ..
            } if refused && error.kind() == io::ErrorKind::TimedOut => refusal(),
            Failure::Group { end, .. } => end,
            failure => return failure,
        };
        Failure::Group { cause, end }
    }
}

#[cfg(target_os = "linux")]
fn limited(
    program: &OsStr,
    set: impl Fn(&mut Command) + Send + 'static,
    limit: Duration,
    recorded: &dyn Fn() -> Option<i32>,
) -> Result<(), Failure> {
    limited_with(program, set, limit, recorded, &std::time::Instant::now)
}

#[cfg(target_os = "linux")]
fn limited_with(
    program: &OsStr,
    set: impl Fn(&mut Command) + Send + 'static,
    limit: Duration,
    recorded: &dyn Fn() -> Option<i32>,
    clock: &dyn Fn() -> std::time::Instant,
) -> Result<(), Failure> {
    use std::os::fd::AsFd;
    use std::os::unix::process::CommandExt;
    use std::sync::Arc;

    let permit = Arc::new(permit().map_err(Failure::Start)?);
    let granted = Arc::downgrade(&permit);
    let permitted = move |command: &mut Command| {
        let permit = granted.upgrade();
        // SAFETY: the hook runs in the forked child ahead of `execve` and calls `read` alone,
        // which is async-signal-safe. It allocates nothing and its error holds a raw code alone.
        unsafe {
            command.pre_exec(move || {
                if permit.as_ref().is_some_and(|permit| took(permit.as_fd())) {
                    Ok(())
                } else {
                    Err(io::Error::from_raw_os_error(libc::ECANCELED))
                }
            });
        }
        set(command);
    };
    let cut = Cut::new(permit.as_fd(), limit, recorded, clock);
    match super::quint::launched(program, permitted, Duration::MAX, &|| cut.read()) {
        Ok(mut job) => {
            drop(permit);
            super::quint::led(&mut job.child, limit, recorded, &mut crate::process::pidfd)
        }
        Err(failure) => Err(cut.reported(failure)),
    }
}

pub(super) fn started(
    quint: &OsStr,
    argv: &[OsString],
    directory: &Path,
    stdout_factory: impl Fn() -> Stdio + Send + 'static,
    limit: Option<Duration>,
) -> Result<(), Failure> {
    #[cfg(target_os = "linux")]
    if let Some(limit) = limit {
        let (argv, directory) = (argv.to_vec(), directory.to_path_buf());
        let set = move |command: &mut Command| {
            command
                .args(&argv)
                .current_dir(&directory)
                .stdout(stdout_factory());
        };
        return limited(quint, set, limit, &super::quint::recorded);
    }
    super::quint::run_with_limit(quint, argv, directory, stdout_factory, limit)
}

/// `admitted` counts the trailing line feed toward `FIXTURE_LIMIT`.
/// The finiteness check runs first, so a trace with both faults gets the non-finite refusal.
fn admitted(data: &Value) -> Result<(), String> {
    fn finite(value: &Value) -> bool {
        match value {
            Value::Float(number) => number.is_finite(),
            Value::Array(items) => items.iter().all(finite),
            Value::Object(object) => object.iter().all(|(_, value)| finite(value)),
            _ => true,
        }
    }
    if !finite(data) {
        return Err("the trace contains a non-finite number".into());
    }
    check_size(text_bytes(data).saturating_add(1))
}

/// `text_bytes` returns the byte count of the text `json::text` and `json::text_sorted` write for `value`.
/// The count saturates at `usize::MAX`, and the call allocates nothing.
fn text_bytes(value: &Value) -> usize {
    let listed = |count: usize, items: usize| items.saturating_add(count.max(1) + 1);
    match value {
        Value::Object(object) => {
            let member = |(key, value): &(Text, Value)| {
                let key = string_bytes(key).saturating_add(1);
                key.saturating_add(text_bytes(value))
            };
            let members = object.iter().map(member);
            listed(object.len(), members.fold(0, usize::saturating_add))
        }
        Value::Array(items) => {
            let sum = items.iter().map(text_bytes);
            listed(items.len(), sum.fold(0, usize::saturating_add))
        }
        Value::String(text) => string_bytes(text),
        Value::Integer(integer) => {
            let (negative, digits) = integer.parts();
            digits.len() + usize::from(negative)
        }
        Value::Float(float) if float.is_finite() => {
            with_float_text(*float, str::len).unwrap_or(FLOAT_TEXT_BYTES)
        }
        Value::Float(float) if float.is_nan() => "NaN".len(),
        Value::Float(float) if *float > 0.0 => "Infinity".len(),
        Value::Float(_) => "-Infinity".len(),
        Value::Bool(false) => "false".len(),
        Value::Bool(true) | Value::Null => "null".len(),
    }
}

/// `string_bytes` counts the bytes in the writers' ASCII encoding of `text`, including both quotes.
/// A quote, a backslash and the five short escapes take two bytes.
/// Every other code point outside U+0020 to U+007E takes one `\uXXXX` escape of six bytes, or two from U+10000.
fn string_bytes(text: &Text) -> usize {
    let width = |code: u32| match code {
        0x22 | 0x5c | 0x08 | 0x09 | 0x0a | 0x0c | 0x0d => 2,
        0x20..=0x7e => 1,
        ..0x1_0000 => 6,
        _ => 12,
    };
    text.code_points().map(width).fold(2, usize::saturating_add)
}

fn oversize() -> String {
    format!("the file exceeds {FIXTURE_LIMIT} bytes")
}

fn check_size(size: usize) -> Result<(), String> {
    if size as u64 > FIXTURE_LIMIT {
        return Err(oversize());
    }
    Ok(())
}

fn bounded_file(path: &Path) -> Result<(Vec<u8>, u32), String> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY)
        .open(path)
        .map_err(|error| error.to_string())?;
    let read = (|| {
        let status = opened.metadata().map_err(|error| error.to_string())?;
        if !status.is_file() {
            return Err("the file is no regular file".into());
        }
        if status.len() > FIXTURE_LIMIT {
            return Err(oversize());
        }
        let bytes = write::sized(&opened, status.len()).map_err(|error| error.to_string())?;
        Ok((bytes, status.permissions().mode() & 0o777))
    })();
    let closed = close(opened).map_err(|error| error.to_string());
    read.and_then(|read| closed.map(|()| read))
}

fn read_trace(path: &Path) -> Result<(Object, Value, u32), String> {
    let (bytes, mode) = bounded_file(path)?;
    let text = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
    let decoded =
        json::try_parse_unique(text).map_err(|_| "the parsed trace does not fit in memory")?;
    let Value::Object(data) = decoded.map_err(|error| error.to_string())? else {
        return Err("the trace is not an object".into());
    };
    let format = match data.get("#meta") {
        Some(Value::Object(meta)) => meta.get("format"),
        _ => None,
    };
    let Some(format @ Value::String(_)) = format else {
        return Err("the ITF format is not a string".into());
    };
    if !matches!(data.get("states"), Some(Value::Array(states)) if states.iter().all(|state| matches!(state, Value::Object(_))))
    {
        return Err("the states are not a list of objects".into());
    }
    let format = format.clone();
    Ok((data, format, mode))
}

pub(crate) fn trace_fields(record: &mut Object, style: PoolStyle, trace: &Trace) {
    for (key, value) in &trace.meta {
        record.insert(*key, value.clone());
    }
    record.insert("seed", Value::String(format!("{:#x}", trace.seed).into()));
    let steps = Value::Integer(Integer::from(trace.steps));
    let recipe = trace.recipe().map(write::actions);
    let steps = Some(("steps", steps));
    let recipe = recipe.map(|value| ("recipe", value));
    let suffix = match style {
        PoolStyle::Standard => [steps, recipe],
        PoolStyle::Tenure => [recipe, steps],
    };
    for (key, value) in suffix.into_iter().flatten() {
        record.insert(key, value);
    }
}

/// `publish` checks that the staged traces hold distinct states, then calls `recorded` once,
/// then installs every trace. A signal that `recorded` returns publishes nothing and drops the
/// stages. Once `recorded` has returned `None`, the install loop runs to its end whatever signal
/// follows, so a batch is published whole or fails on its own error.
///
/// # Errors
///
/// Only install-loop errors set `committed` in the [`Fault`].
fn publish(
    policy: OutputPolicy,
    output: &Path,
    traces: &[Trace],
    staged: Vec<Staged>,
    recorded: &dyn Fn() -> Option<i32>,
) -> Result<(), Fault> {
    if traces.len() != staged.len() {
        let (held, declared) = (staged.len(), traces.len());
        return Err(
            format!("the writer holds {held} staged traces for {declared} declared").into(),
        );
    }
    let mut seen = BTreeMap::new();
    for (trace, job) in traces.iter().zip(&staged) {
        if let Some(earlier) = seen.insert(&job.states, trace.name()) {
            return Err(format!("{}: its states equal those of {earlier}", trace.name()).into());
        }
    }
    if let Some(signal) = recorded() {
        return Err(format!("the writer took signal {signal} ahead of publication").into());
    }
    let committed = |text| Fault {
        committed: true,
        text,
    };
    for (at, (trace, mut job)) in traces.iter().zip(staged).enumerate() {
        let path = output.join(leaf(trace));
        let source = job
            .path
            .as_ref()
            .expect("staged path is owned until publication");
        let publish = |error| {
            committed(format!(
                "{}: publishing after {at} traces: {error}",
                path.display()
            ))
        };
        match policy {
            OutputPolicy::Existing => fs::rename(source, &path).map_err(publish)?,
            OutputPolicy::Empty | OutputPolicy::EmptyResolved => {
                fs::hard_link(source, &path).map_err(publish)?;
                fs::remove_file(source).map_err(|error| {
                    committed(format!(
                        "{}: published trace {at}, removing the stage: {error}",
                        path.display()
                    ))
                })?;
            }
        }
        job.path = None;
    }
    Ok(())
}

#[cfg(test)]
#[path = "pooled_tests.rs"]
mod tests;
