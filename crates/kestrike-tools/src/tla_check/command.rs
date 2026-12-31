//! `--case` and `--tier` intersect; selected cases retain their order in `available` regardless of `--case` argument order.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::documents::{STREAM_FAILED, emitted};
use super::run::{
    Java, LIMITS, Paths, at, check_interrupt, normalized, progress, read_limited, run_with,
    sole_entry, string, strings, write_created,
};
use super::{Case, PROFILES, RunFailure, cases, member};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Values, any, integer, integer_check};
use crate::environ::{self, Environ};
use crate::host_stop::civil_from_days;
use crate::json::{self, Integer, Object, Value};
use crate::ownership::PathError;
use crate::stream::{Unbuffered, writable};
use crate::temp_dir::{self, TempDirError};
use crate::text::Text;
use crate::{process, python};

const JAR_BOUND: u64 = 256 * 1024 * 1024;
const VERSION_LIMIT: Duration = Duration::from_secs(60);
macro_rules! usage {
    () => {
        "usage: tla-check [-h] [--jar JAR] [--workers WORKERS] [--case SELECTED]\n                 [--tier {pr,scheduled}] [--output OUTPUT]"
    };
}
const USAGE: &str = usage!();
const HELP: &str = concat!(
    usage!(),
    "\n\nCheck finite models, reachable scenarios, and named fault-injection outcomes.\n\noptional arguments:\n  -h, --help            show this help message and exit\n  --jar JAR\n  --workers WORKERS\n  --case SELECTED\n  --tier {pr,scheduled}\n                        Run only the cases of one profile; scheduled includes\n                        every pr case\n  --output OUTPUT       A new directory for inputs, logs, and results\n"
);

const fn value(names: &'static [&'static str], check: crate::args::Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value {
            required: false,
            check,
        },
    }
}
const OPTIONS: [Opt; 6] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    value(&["--jar"], any),
    value(&["--workers"], integer_check),
    Opt {
        names: &["--case"],
        kind: Kind::Repeated { check: any },
    },
    value(&["--tier"], profile),
    value(&["--output"], any),
];

fn profile(text: &crate::text::Text) -> Result<(), String> {
    if PROFILES.iter().any(|(name, _)| text == name) {
        Ok(())
    } else {
        Err(format!(
            "invalid choice: {} (choose from 'pr', 'scheduled')",
            text.repr()
        ))
    }
}

struct Selection<'a> {
    jar: PathBuf,
    workers: Integer,
    selected: Vec<&'a Case>,
    output: Option<PathBuf>,
}

enum Unselected {
    Usage(String),
    Lookup(RunFailure),
}

fn jar(values: &Values, environ: &Environ) -> Result<PathBuf, Unselected> {
    let absent =
        || Unselected::Usage("provide --jar or TLA_TOOLS_JAR pointing to tla2tools.jar".to_owned());
    let named = values
        .get("--jar")
        .or_else(|| environ::get(environ, "TLA_TOOLS_JAR").map(OsString::as_os_str))
        .ok_or_else(absent)?;
    class_path_entry(named)?.ok_or_else(absent)
}

fn class_path_entry(named: &OsStr) -> Result<Option<PathBuf>, Unselected> {
    let jar = pure(named);
    match crate::ownership::is_file(&jar) {
        Ok(true) => {}
        Ok(false) => return Ok(None),
        Err(error) => return Err(Unselected::Lookup(error.into())),
    }
    let resolved =
        crate::paths::resolve(&jar).map_err(|error| Unselected::Lookup(at(&jar)(error)))?;
    sole_entry(&resolved).map_err(|refusal| Unselected::Usage(refusal.to_string()))?;
    Ok(Some(resolved))
}

/// `environment_jar` returns the resolved path of the jar that `TLA_TOOLS_JAR` names in `environ`.
///
/// # Errors
///
/// `environment_jar` returns the reason as text when `environ` lacks `TLA_TOOLS_JAR`, when the
/// variable fails to name a regular file, when file lookup or path resolution fails, or when
/// `sole_entry` rejects the resolved path.
pub(crate) fn environment_jar(environ: &Environ) -> Result<PathBuf, String> {
    let absent = || "TLA_TOOLS_JAR names no tla2tools.jar".to_owned();
    let named = environ::get(environ, "TLA_TOOLS_JAR").ok_or_else(absent)?;
    match class_path_entry(named) {
        Ok(found) => found.ok_or_else(absent),
        Err(Unselected::Usage(reason)) => Err(reason),
        Err(Unselected::Lookup(failure)) => Err(failure.to_string()),
    }
}

fn pure(path: &OsStr) -> PathBuf {
    PathBuf::from(OsString::from_vec(crate::paths::pure_bytes(
        path.as_bytes(),
    )))
}

fn select<'a>(
    values: &'a Values,
    available: &'a [Case],
    environ: &'a Environ,
) -> Result<Selection<'a>, Unselected> {
    let jar = jar(values, environ)?;
    let workers = match values.get("--workers") {
        Some(value) => integer(&crate::text::Text::from_os(value)).map_err(Unselected::Usage)?,
        None => Integer::from(8_u64),
    };
    if workers <= Integer::from(0_u64) {
        return Err(Unselected::Usage("--workers must be positive".to_owned()));
    }
    let names = values.all("--case");
    let unknown = names
        .iter()
        .filter(|name| {
            !available
                .iter()
                .any(|case| name.as_os_str() == case.name.as_str())
        })
        .filter_map(|name| name.to_str())
        .collect::<BTreeSet<_>>();
    if !unknown.is_empty() {
        return Err(Unselected::Usage(format!(
            "unknown cases: {}",
            python::repr(&strings(unknown))
        )));
    }
    let tier = values
        .get("--tier")
        .and_then(|asked| PROFILES.iter().find(|(name, _)| asked == *name));
    let selected = available
        .iter()
        .filter(|case| {
            (names.is_empty()
                || names
                    .iter()
                    .any(|name| name.as_os_str() == case.name.as_str()))
                && tier.is_none_or(|(_, tiers)| tiers.contains(&case.tier.as_str()))
        })
        .collect();
    Ok(Selection {
        jar,
        workers,
        selected,
        output: values.get("--output").map(pure),
    })
}

fn output(path: Option<&Path>, environ: &Environ) -> Result<PathBuf, RunFailure> {
    if let Some(path) = path {
        created(path, 0o700)?;
        return path.canonicalize().map_err(at(path));
    }
    let temporary = temporary("kestrike-tlc-", environ).map_err(unmade)?;
    temporary.canonicalize().map_err(at(&temporary))
}

fn unmade(untaken: Untaken) -> RunFailure {
    match untaken {
        Untaken::Random { error, .. } => RunFailure::Step {
            step: "the draw of a temporary name".to_owned(),
            error,
        },
        Untaken::Exhausted { parent } => at(&parent)(io::Error::new(
            io::ErrorKind::AlreadyExists,
            TempDirError::Exhausted.to_string(),
        )),
        Untaken::Refused(parents) => RunFailure::Io(io::Error::new(
            io::ErrorKind::NotFound,
            refused_parents(&parents),
        )),
    }
}

/// `created` creates `path` with `mode` filtered by the umask. An existing entry at `path` causes an
/// error. Missing ancestors use the default directory mode, and `created` accepts existing ancestor
/// directories.
///
/// # Errors
///
/// The error holds the path whose creation failed: `path` or one of its ancestors.
pub(crate) fn created(path: &Path, mode: u32) -> Result<(), PathError> {
    let mut leaf = DirBuilder::new();
    leaf.mode(mode);
    let made = match leaf.create(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound && !path.ends_with("..") => {
            made_parents(path)?;
            leaf.create(path)
        }
        first => first,
    };
    made.map_err(|error| PathError::new(path, error))
}

fn above(path: &Path) -> Option<&Path> {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
}

/// `made_parents` retries ancestors whose creation returned `NotFound`, shallowest first, so
/// call-stack depth stays constant.
fn made_parents(path: &Path) -> Result<(), PathError> {
    let mut missing = Vec::new();
    let mut next = above(path);
    while let Some(parent) = next {
        match fs::create_dir(parent) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if parent.ends_with("..") {
                    return Err(PathError::new(parent, error));
                }
                missing.push(parent);
                next = above(parent);
            }
            made => {
                standing(parent, made)?;
                break;
            }
        }
    }
    missing
        .into_iter()
        .rev()
        .try_for_each(|parent| standing(parent, fs::create_dir(parent)))
}

/// `standing` accepts `AlreadyExists` for a `parent` that is a directory.
///
/// # Errors
///
/// The error names `parent`. It holds the status read's error when that read fails with a kind
/// other than `NotFound`, and the error of `made` otherwise.
fn standing(parent: &Path, made: io::Result<()>) -> Result<(), PathError> {
    let made = match made {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => match fs::metadata(parent) {
            Ok(status) if status.is_dir() => Ok(()),
            Err(unread) if unread.kind() != io::ErrorKind::NotFound => Err(unread),
            _ => Err(error),
        },
        made => made,
    };
    made.map_err(|error| PathError::new(parent, error))
}

/// The reason [`first_made`] returns no directory.
#[derive(Debug)]
pub(crate) enum Untaken {
    /// The draw of random bytes for a name under `parent` failed.
    Random { parent: PathBuf, error: io::Error },
    /// Each name drawn under `parent` was taken.
    Exhausted { parent: PathBuf },
    /// Each parent refused the creation of a directory. The parents are in the order asked.
    Refused(Vec<PathBuf>),
}

/// Both runners use the same diagnostic when every parent refuses directory creation.
pub(crate) fn refused_parents(parents: &[PathBuf]) -> String {
    let parents = parents.iter().map(|parent| parent.as_os_str());
    let listed = python::repr_3_9(&strings(parents.map(Text::from_os)));
    format!("No usable temporary directory found in {listed}")
}

/// When `--output` is absent, a runner tries these evidence-directory parents in order: each of
/// `TMPDIR`, `TEMP` and `TMP` that `environ` sets to one byte or more, then `/tmp`, `/var/tmp`,
/// `/usr/tmp` and the working directory.
///
/// The runner keeps a parent spelled `.` as written. For every other parent, it joins a relative
/// path to the working directory if the runner can determine that directory, then normalizes the
/// path text: it drops empty and `.` components, and it removes each `..` with the component
/// before it. `absent/../made` therefore names `made` whether or not `absent` exists.
fn scratch_parents(environ: &Environ) -> Vec<PathBuf> {
    let working = std::env::current_dir().ok();
    let named = ["TMPDIR", "TEMP", "TMP"]
        .into_iter()
        .filter_map(|name| environ::get(environ, name))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let fixed = ["/tmp", "/var/tmp", "/usr/tmp"].map(PathBuf::from);
    let here = working.clone().unwrap_or_else(|| PathBuf::from("."));
    named
        .chain(fixed)
        .chain([here])
        .map(|parent| {
            if parent.as_os_str() == "." {
                return parent;
            }
            let joined = match &working {
                Some(working) if parent.is_relative() => working.join(&parent),
                _ => parent,
            };
            PathBuf::from(OsString::from_vec(crate::paths::normalize(
                joined.as_os_str().as_bytes(),
            )))
        })
        .collect()
}

/// Returns the first directory `make` creates. If `make` fails to create a directory under one
/// parent, the search continues with the next parent.
///
/// # Errors
///
/// A failed draw of random bytes, or a parent whose drawn names are all taken, ends the search
/// at that parent. [`Untaken::Refused`] holds the parents when `make` created no directory
/// under any of them.
fn first_made(
    parents: impl IntoIterator<Item = PathBuf>,
    mut make: impl FnMut(&Path) -> Result<PathBuf, TempDirError>,
) -> Result<PathBuf, Untaken> {
    let mut refused = Vec::new();
    for parent in parents {
        match make(&parent) {
            Ok(made) => return Ok(made),
            Err(TempDirError::Create(_)) => refused.push(parent),
            Err(TempDirError::Random(error)) => return Err(Untaken::Random { parent, error }),
            Err(TempDirError::Exhausted) => return Err(Untaken::Exhausted { parent }),
        }
    }
    Err(Untaken::Refused(refused))
}

pub(crate) fn temporary(prefix: &str, environ: &Environ) -> Result<PathBuf, Untaken> {
    first_made(scratch_parents(environ), |parent| {
        temp_dir::make_temp_dir(prefix, parent)
    })
}

fn timestamp(now: SystemTime) -> Result<String, RunFailure> {
    let nanos = match now.duration_since(UNIX_EPOCH) {
        Ok(since) => i128::try_from(since.as_nanos()).expect("Duration fits signed nanoseconds"),
        Err(before) => {
            -i128::try_from(before.duration().as_nanos()).expect("Duration fits signed nanoseconds")
        }
    };
    let micros = nanos.div_euclid(1_000);
    let seconds = micros.div_euclid(1_000_000);
    if !(-62_135_596_800..253_402_300_800).contains(&seconds) {
        return Err(RunFailure::Invalid(
            "the UTC year is out of range".to_owned(),
        ));
    }
    let days =
        i64::try_from(seconds.div_euclid(86_400)).expect("a day of the years 1 to 9999 fits i64");
    let seconds = seconds.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let (hour, minute, second) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    let micros = micros.rem_euclid(1_000_000);
    let fraction = if micros == 0 {
        String::new()
    } else {
        format!(".{micros:06}")
    };
    Ok(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{fraction}+00:00"
    ))
}

struct Facts<'a> {
    available: &'a [Case],
    environ: &'a Environ,
    now: fn() -> SystemTime,
    jar_bound: u64,
    version_limit: Duration,
    interrupt: Option<&'a process::Interrupt>,
    close: fn(File) -> io::Result<()>,
}

fn runtime(facts: &Facts<'_>) -> Result<String, RunFailure> {
    let (status, log) = Java {
        args: &[OsStr::new("-version")],
        directory: None,
        environ: facts.environ,
        limit: facts.version_limit,
        interrupt: facts.interrupt,
        expiry: &format!(
            "java -version did not end within {} seconds",
            facts.version_limit.as_secs_f64()
        ),
    }
    .captured(LIMITS.log, "java -version output")?;
    if !status.success() {
        return Err(RunFailure::Runtime(format!(
            "java -version failed with exit {}",
            process::exit_code(status)
        )));
    }
    normalized(log, "java -version output")
}

fn record(jar: &Path, facts: &Facts<'_>) -> Result<Object, RunFailure> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(jar)
        .map_err(at(jar))?;
    if !file.metadata().map_err(at(jar))?.is_file() {
        return Err(RunFailure::Invalid("the jar is no regular file".to_owned()));
    }
    let bytes = read_limited(file, facts.jar_bound, &"the jar", jar)?;
    let manifest = member(&bytes, "META-INF/MANIFEST.MF")
        .map_err(|error| RunFailure::Invalid(error.to_string()))?;
    let manifest = String::from_utf8(manifest).map_err(|error| RunFailure::Decode {
        name: "the jar's manifest".to_owned(),
        error: error.utf8_error(),
    })?;
    let jar_digest = python::hexdigest(&bytes);
    drop(bytes);
    let runtime = runtime(facts)?;
    let mut result = Object::new();
    result.insert("date", string(timestamp((facts.now)())?));
    result.insert("jar_sha256", string(jar_digest));
    result.insert("jar_manifest", string(manifest));
    result.insert("runtime", string(runtime));
    Ok(result)
}

fn execute(
    top: &Path,
    selection: &Selection<'_>,
    facts: &Facts<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    created: &mut Option<PathBuf>,
) -> Result<(), RunFailure> {
    check_interrupt(facts.interrupt)?;
    let evidence = output(selection.output.as_deref(), facts.environ)?;
    let source = top.join("tla");
    let source = crate::paths::resolve(&source).map_err(at(&source))?;
    let jar = &selection.jar;
    out.write_all(b"Evidence: ")
        .and_then(|()| out.write_all(evidence.as_os_str().as_encoded_bytes()))
        .map_err(RunFailure::Stream)?;
    progress(out, "")?;
    let mut summary = record(jar, facts)?;
    let mut results = Vec::new();
    let ran = selection.selected.iter().try_for_each(|case| {
        let result = run_with(
            case,
            Paths {
                source: &source,
                output: &evidence,
                jar,
            },
            &selection.workers,
            facts.environ,
            out,
            LIMITS,
            facts.interrupt,
        )?;
        results.push(Value::Object(result));
        Ok::<(), RunFailure>(())
    });
    check_interrupt(facts.interrupt)?;
    #[cfg(test)]
    tests::encoding();
    let count = results.len();
    summary.insert("results", Value::Array(results));
    let mut bytes = json::indented_in_order(&Value::Object(summary));
    bytes.push('\n');
    #[cfg(test)]
    tests::encoded();
    check_interrupt(facts.interrupt)?;
    #[cfg(test)]
    tests::checked();
    let path = evidence.join("results.json");
    let mut made = false;
    let published = write_created(&path, bytes.as_bytes(), facts.close, &mut made);
    if made {
        *created = Some(path);
    }
    match (ran, published) {
        (Err(stream @ RunFailure::Stream(_)), Err(error)) => {
            progress(err, &format!("tla-check: {error}"))?;
            Err(stream)
        }
        (Err(case), Err(error)) => {
            progress(err, &format!("tla-check: {case}"))?;
            Err(error)
        }
        (Ok(()), Err(error)) | (Err(error), Ok(())) => Err(error),
        (Ok(()), Ok(())) => progress(out, &format!("All {count} expected outcomes verified.")),
    }
}

pub(crate) fn open_pipe(fd: BorrowedFd<'_>) -> io::Result<Option<File>> {
    let path = format!("/proc/thread-self/fd/{}", fd.as_raw_fd());
    let named = fs::metadata(&path)?;
    if !named.file_type().is_fifo() {
        return Ok(None);
    }
    let info = fs::read_to_string(format!("/proc/thread-self/fdinfo/{}", fd.as_raw_fd()))?;
    let flags = info
        .lines()
        .find_map(|line| line.strip_prefix("flags:"))
        .and_then(|word| i32::from_str_radix(word.trim(), 8).ok())
        .ok_or_else(|| io::Error::other("the stream has no access-mode record"))?;
    if flags & libc::O_PATH != 0 || flags & libc::O_ACCMODE == libc::O_RDONLY {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    let pipe = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let opened = pipe.metadata()?;
    if (opened.dev(), opened.ino()) != (named.dev(), named.ino()) {
        return Err(io::Error::other("the output pipe changed"));
    }
    if flags & libc::O_DIRECT != 0 {
        // SAFETY: The pipe owns the open descriptor, and F_SETFL takes an integer flag mask.
        let set = unsafe {
            libc::fcntl(
                pipe.as_raw_fd(),
                libc::F_SETFL,
                libc::O_NONBLOCK | libc::O_DIRECT,
            )
        };
        if set == -1 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(Some(pipe))
}

struct EntryStream<'a>(BorrowedFd<'a>, Option<Option<File>>);

impl Write for EntryStream<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let interrupted = || {
            process::INTERRUPT
                .check()
                .map_err(|_| io::Error::other("the entry was interrupted"))
        };
        let waiting = || {
            #[cfg(test)]
            tests::entry_waiting();
            interrupted()
        };
        interrupted()?;
        if self.1.is_none() {
            self.1 = Some(match open_pipe(self.0) {
                Err(error)
                    if matches!(
                        error.raw_os_error(),
                        Some(
                            libc::EACCES | libc::EPERM | libc::EMFILE | libc::ENFILE | libc::ENOENT
                        )
                    ) =>
                {
                    None
                }
                answer => answer?,
            });
        }
        let Some(Some(pipe)) = self.1.as_mut() else {
            writable(self.0, waiting)?;
            interrupted()?;
            return Unbuffered(self.0).write(&bytes[..bytes.len().min(crate::stream::SLICE)]);
        };
        loop {
            interrupted()?;
            match pipe.write(bytes) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    writable(pipe.as_fd(), waiting)?
                }
                outcome => return outcome,
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn signal_exit(signal: i32) -> u8 {
    u8::try_from(signal)
        .ok()
        .and_then(|signal| 128_u8.checked_add(signal))
        .unwrap_or(1)
}

fn command(
    top: &Path,
    args: &[OsString],
    facts: &Facts<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut created = None;
    let code = answer(top, args, facts, out, err, &mut created);
    let signal = facts.interrupt.and_then(process::Interrupt::recorded);
    #[cfg(test)]
    tests::settled();
    let Some(signal) = signal else {
        return code;
    };
    match created.map(|path| fs::remove_file(&path).map_err(at(&path))) {
        Some(Err(error)) => {
            let _ = emitted(err, format!("tla-check: {error}\n").as_bytes(), 1);
            1
        }
        Some(Ok(())) | None => signal_exit(signal),
    }
}

fn answer(
    top: &Path,
    args: &[OsString],
    facts: &Facts<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
    created: &mut Option<PathBuf>,
) -> u8 {
    let reader = Reader::new("tla-check", USAGE, HELP, Prefixes::Select, &OPTIONS);
    let parsed = if args.iter().any(|arg| arg.to_str().is_none()) {
        reader.refuse("an argument is not UTF-8".to_owned())
    } else {
        reader.parse(args)
    };
    let values = match parsed {
        Parsed::Run(values) => values,
        Parsed::Help(text) => return emitted(out, text.as_bytes(), 0),
        Parsed::Refused { code, text } => return emitted(err, text.as_bytes(), code),
    };
    let ran = match select(&values, facts.available, facts.environ) {
        Ok(selection) => execute(top, &selection, facts, out, err, created),
        Err(Unselected::Usage(error)) => {
            let Parsed::<()>::Refused { code, text } = reader.refuse(error) else {
                unreachable!("a usage fault always returns Refused");
            };
            return emitted(err, text.as_bytes(), code);
        }
        Err(Unselected::Lookup(error)) => Err(error),
    };
    match ran {
        Ok(()) => 0,
        Err(RunFailure::Stream(_)) => STREAM_FAILED,
        Err(RunFailure::Interrupted(signal)) => {
            let _ = emitted(
                err,
                format!("tla-check: interrupted by signal {signal}\n").as_bytes(),
                1,
            );
            signal_exit(signal)
        }
        Err(error) => {
            let code = match error {
                RunFailure::Expired(_) => 124,
                _ => 1,
            };
            emitted(err, format!("tla-check: {error}\n").as_bytes(), code)
        }
    }
}

/// A recorded signal takes precedence over exit 120 from a failed standard-stream write or flush.
///
/// The caller is the only waiter for the Java children a run starts and keeps SIGCHLD waitable
/// until `run` returns, the premise `run_case` of `tla_check/run.rs` states.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    run_at(
        top,
        args,
        &cases(),
        io::stdout().as_fd(),
        io::stderr().as_fd(),
    )
}

fn run_at(
    top: &Path,
    args: &[OsString],
    available: &[Case],
    out: BorrowedFd<'_>,
    err: BorrowedFd<'_>,
) -> u8 {
    if let Err(error) =
        crate::stream::catch_file_size_signal().and_then(|()| process::install_handlers())
    {
        return emitted(
            &mut Unbuffered(err),
            format!("tla-check: signal handlers could not be installed: {error}\n").as_bytes(),
            1,
        );
    }
    let facts = Facts {
        available,
        environ: &std::env::vars_os().collect(),
        now: SystemTime::now,
        jar_bound: JAR_BOUND,
        version_limit: VERSION_LIMIT,
        interrupt: Some(&process::INTERRUPT),
        close: crate::fixtures::close,
    };
    command(
        top,
        args,
        &facts,
        &mut EntryStream(out, None),
        &mut EntryStream(err, None),
    )
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
