//! `--case` and `--tier` intersect; selected cases retain their order in `available` regardless of `--case` argument order.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::run::{
    Java, LIMITS, Paths, at, check_interrupt, new_file, normalized, progress, read_limited,
    run_with, string, strings,
};
use super::{Case, PROFILES, RunFailure, cases, member};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Values, any, integer, integer_check};
use crate::environ::{self, Environ};
use crate::json::{self, Integer, Object, Value};
use crate::stream::{Unbuffered, writable};
use crate::{process, python, temp_dir};

const JAR_BOUND: u64 = 256 * 1024 * 1024;
const VERSION_LIMIT: Duration = Duration::from_secs(60);
const USAGE: &str = "usage: tla-check [-h] [--jar JAR] [--workers WORKERS] [--case SELECTED]\n                 [--tier {pr,scheduled}] [--output OUTPUT]";
const HELP: &str = "usage: tla-check [-h] [--jar JAR] [--workers WORKERS] [--case SELECTED]\n                 [--tier {pr,scheduled}] [--output OUTPUT]\n\nCheck finite models, reachable scenarios, and named fault-injection outcomes.\n\noptional arguments:\n  -h, --help            show this help message and exit\n  --jar JAR\n  --workers WORKERS\n  --case SELECTED\n  --tier {pr,scheduled}\n                        Run only the cases of one profile; scheduled includes\n                        every pr case\n  --output OUTPUT       A new directory for inputs, logs, and results\n";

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
    jar: &'a Path,
    workers: Integer,
    selected: Vec<&'a Case>,
    output: Option<&'a Path>,
}

fn select<'a>(
    values: &'a Values,
    available: &'a [Case],
    environ: &'a Environ,
) -> Result<Selection<'a>, String> {
    let jar = values
        .get("--jar")
        .or_else(|| environ::get(environ, "TLA_TOOLS_JAR").map(OsString::as_os_str))
        .map(Path::new)
        .filter(|path| path.is_file())
        .ok_or("provide --jar or TLA_TOOLS_JAR pointing to tla2tools.jar")?;
    let workers = match values.get("--workers") {
        Some(value) => integer(&crate::text::Text::from_os(value))?,
        None => Integer::from(8_u64),
    };
    if workers <= Integer::from(0_u64) {
        return Err("--workers must be positive".to_owned());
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
        return Err(format!(
            "unknown cases: {}",
            python::repr(&strings(unknown))
        ));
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
        output: values.get("--output").map(Path::new),
    })
}

fn output(path: Option<&Path>, environ: &Environ) -> io::Result<PathBuf> {
    if let Some(path) = path {
        let path = if path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            path
        };
        if let Some(parent) = path.parent().filter(|path| !path.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        DirBuilder::new().mode(0o700).create(path)?;
        return path.canonicalize();
    }
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    ["TMPDIR", "TEMP", "TMP"]
        .into_iter()
        .filter_map(|var| environ::get(environ, var))
        .filter(|value| !value.is_empty())
        .map(Path::new)
        .chain([
            Path::new("/tmp"),
            Path::new("/var/tmp"),
            Path::new("/usr/tmp"),
            &here,
        ])
        .find_map(|parent| temp_dir::make_temp_dir("kestrike-tlc-", parent).ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no usable temporary directory"))?
        .canonicalize()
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
    let days = seconds.div_euclid(86_400) + 719_468;
    let seconds = seconds.rem_euclid(86_400);
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let in_year = day - (365 * year + year / 4 - year / 100);
    let march = (5 * in_year + 2) / 153;
    let day = in_year - (153 * march + 2) / 5 + 1;
    let month = (march + 2) % 12 + 1;
    let year = year + era * 400 + i128::from(month <= 2);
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
    let log = normalized(log)?;
    if !status.success() {
        return Err(RunFailure::Runtime(format!(
            "java -version failed with exit {}",
            process::exit_code(status)
        )));
    }
    Ok(log)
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
    let bytes = read_limited(file, facts.jar_bound, "the jar")?;
    let manifest = member(&bytes, "META-INF/MANIFEST.MF")
        .map_err(|error| RunFailure::Invalid(error.to_string()))?;
    let manifest =
        String::from_utf8(manifest).map_err(|error| RunFailure::Decode(error.utf8_error()))?;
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
) -> Result<(), RunFailure> {
    check_interrupt(facts.interrupt)?;
    let evidence = output(selection.output, facts.environ).map_err(at(selection
        .output
        .unwrap_or(Path::new("temporary output"))))?;
    let source = top.join("tla");
    let source = crate::paths::resolve(&source).map_err(at(&source))?;
    let jar = crate::paths::resolve(selection.jar).map_err(at(selection.jar))?;
    out.write_all(b"Evidence: ")
        .and_then(|()| out.write_all(evidence.as_os_str().as_encoded_bytes()))
        .map_err(RunFailure::Stream)?;
    progress(out, "")?;
    let mut summary = record(&jar, facts)?;
    let mut results = Vec::new();
    let ran = selection.selected.iter().try_for_each(|case| {
        let result = run_with(
            case,
            Paths {
                source: &source,
                output: &evidence,
                jar: &jar,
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
    let count = results.len();
    summary.insert("results", Value::Array(results));
    let mut bytes = json::indented_in_order(&Value::Object(summary));
    bytes.push('\n');
    check_interrupt(facts.interrupt)?;
    if let Err(error) = new_file(&evidence.join("results.json"), bytes.as_bytes()) {
        if matches!(ran, Err(RunFailure::Stream(_))) {
            progress(err, &format!("tla-check: {error}"))?;
            return ran;
        }
        if let Err(ref case) = ran {
            progress(err, &format!("tla-check: {case}"))?;
        }
        return Err(error);
    }
    ran?;
    progress(out, &format!("All {count} expected outcomes verified."))
}

fn emitted(stream: &mut dyn Write, bytes: &[u8], code: u8) -> u8 {
    if stream
        .write_all(bytes)
        .and_then(|()| stream.flush())
        .is_ok()
    {
        code
    } else {
        120
    }
}

fn open_pipe(fd: BorrowedFd<'_>) -> io::Result<Option<File>> {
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
    if flags & libc::O_ACCMODE == libc::O_RDONLY {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    let pipe = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | (flags & libc::O_DIRECT))
        .open(path)?;
    let opened = pipe.metadata()?;
    if (opened.dev(), opened.ino()) != (named.dev(), named.ino()) {
        return Err(io::Error::other("the output pipe changed"));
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
            writable(self.0, interrupted)?;
            interrupted()?;
            return Unbuffered(self.0).write(&bytes[..bytes.len().min(crate::stream::SLICE)]);
        };
        loop {
            interrupted()?;
            match pipe.write(bytes) {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    writable(pipe.as_fd(), interrupted)?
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
    if let Some(word @ ("profiles" | "cases" | "properties")) =
        args.first().and_then(|arg| arg.to_str())
    {
        return print_document(top, word, &args[1..], facts.available, out, err);
    }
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
    let selection = match select(&values, facts.available, facts.environ) {
        Ok(selection) => selection,
        Err(error) => {
            let Parsed::<()>::Refused { code, text } = reader.refuse(error) else {
                unreachable!("a usage fault always returns Refused");
            };
            return emitted(err, text.as_bytes(), code);
        }
    };
    match execute(top, &selection, facts, out, err) {
        Ok(()) => 0,
        Err(RunFailure::Stream(_)) => 120,
        Err(RunFailure::Interrupted(signal)) => {
            let _ = emitted(
                err,
                format!("tla-check: interrupted by signal {signal}\n").as_bytes(),
                1,
            );
            signal_exit(signal)
        }
        Err(error) => emitted(err, format!("tla-check: {error}\n").as_bytes(), 1),
    }
}

fn print_document(
    top: &Path,
    word: &str,
    args: &[OsString],
    available: &[Case],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let result = match (word, args) {
        ("profiles", []) => Ok(Value::Array(
            PROFILES.iter().map(|(name, _)| string(*name)).collect(),
        )),
        ("cases", []) => {
            let mut outcomes = Object::new();
            for case in available {
                outcomes.insert(case.name.as_str(), string(case.expected.as_str()));
            }
            Ok(Value::Object(outcomes))
        }
        ("properties", [name]) => super::properties::document(top, name, available),
        ("properties", _) => Err("properties needs one .tla file name".to_owned()),
        _ => Err(format!("{word} takes no arguments")),
    };
    match result {
        Ok(value) => emitted(out, format!("{}\n", json::line(&value)).as_bytes(), 0),
        Err(error) => emitted(err, format!("tla-check: {error}\n").as_bytes(), 2),
    }
}

/// `run` returns 120 if a standard-stream write or flush fails.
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
    };
    let code = command(
        top,
        args,
        &facts,
        &mut EntryStream(out, None),
        &mut EntryStream(err, None),
    );
    if code == 120
        && let Some(signal) = process::INTERRUPT.recorded()
    {
        return signal_exit(signal);
    }
    code
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
