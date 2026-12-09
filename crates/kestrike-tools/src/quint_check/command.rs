//! Native and legacy cases run in the selected roster's order.
//!
//! `command` trusts the directory `--output` names and the directories `TMPDIR`, `TEMP` and `TMP`
//! name. It creates the output directory and writes `results.json` by name inside that directory.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::bridge::{self, LegacyCase, LookupError};
use super::run::Runner;
use super::{Case, DISPATCH, Dispatch, LoadedCases, RUN_TABLE};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Values, any, integer, integer_check};
use crate::environ::{self, Environ};
use crate::json::{self, Integer, Object, Value};
use crate::judge_quint::{CI_RUN, HOST_RUN};
use crate::paths;
use crate::process::{self, Interrupt, Interrupted};
use crate::python;
use crate::stream::Unbuffered;
use crate::temp_dir::{TempDirError, make_temp_dir};
use crate::text::{Text, newlines, text};

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;

const TOOL: &str = "quint-check";
const STREAM_FAILED: u8 = 120;
const INCOMPLETE: u8 = 124;
/// The limit [`main`] gives each of the four starts, on the monotonic clock.
pub const START_BOUND: Duration = Duration::from_secs(60);
const PREFIX: &str = "kestrike-quint-";

const HELP: &str = concat!(
    "usage: quint-check [-h] --quint QUINT [--workers WORKERS] [--case SELECTED] [--output OUTPUT]\n\n",
    "Run the Quint runner's cases and record their results in results.json.\n\n",
    "optional arguments:\n",
    "  -h, --help         show this help message and exit\n",
    "  --quint QUINT      the pinned quint executable\n",
    "  --workers WORKERS\n",
    "  --case SELECTED\n",
    "  --output OUTPUT    A new directory for inputs, logs, and results\n",
);

const OPTIONS: [Opt; 5] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    Opt {
        names: &["--quint"],
        kind: Kind::Value {
            required: true,
            check: any,
        },
    },
    Opt {
        names: &["--workers"],
        kind: Kind::Value {
            required: false,
            check: integer_check,
        },
    },
    Opt {
        names: &["--case"],
        kind: Kind::Repeated { check: any },
    },
    Opt {
        names: &["--output"],
        kind: Kind::Value {
            required: false,
            check: any,
        },
    },
];

/// The end of one case. [`command`] appends a `Passed` record to `results` and runs the next case;
/// every other end stops the loop, leaves `complete` false and sets `failure` to the case's name and
/// a reason. The reason of `Incomplete` and `Failed` is the sentence as given, so the run of the case
/// puts the case's name in it; `Stopped` gets `<name>: the runner stopped on a signal (exit <code>)`.
#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// The case's result record, appended to `results`.
    Passed(Value),
    /// The failure's reason; `command` returns 124.
    Incomplete(String),
    /// The code `command` returns for a signal that stopped the run during the case.
    Stopped(u8),
    /// The failure's reason, which `command` writes on `err` behind `quint-check: `.
    Failed(String),
}

/// The run of one case: the listing its case came from, the case, the source directory, the output
/// directory, the resolved Quint path and the workers.
pub type RunCase<'r> =
    dyn FnMut(&LoadedCases<'_>, &Case, &Path, &Path, &OsStr, &Integer) -> End + 'r;

/// The dispatch whose `load_cases` gives [`command`] its cases, the environment its starts and its
/// record read, the limit of each start, and the real-time clock the record's `date` reads once.
pub struct Setting<'a> {
    pub dispatch: &'a Dispatch,
    pub environ: &'a Environ,
    pub bound: Duration,
    pub now: fn() -> SystemTime,
}

enum Stop {
    Refused(u8, String),
    Stopped(Interrupted),
    Failed(Text),
    Output(io::Error),
    Stream,
}

/// The caller remains the only waiter for the children started during the invocation.
/// If signal handler installation fails, `main` returns 1 when the diagnostic write succeeds
/// and `STREAM_FAILED` when the write fails.
pub fn main(top: &Path, args: &[OsString]) -> u8 {
    let environ: Environ = std::env::vars_os().collect();
    let setting = Setting {
        dispatch: &DISPATCH,
        environ: &environ,
        bound: START_BOUND,
        now: SystemTime::now,
    };
    let (stdout, stderr) = (io::stdout(), io::stderr());
    let mut out = Unbuffered(stdout.as_fd());
    let mut err = Unbuffered(stderr.as_fd());
    if let Err(error) = process::install_handlers() {
        let line = format!("{TOOL}: signal handlers cannot be installed: {error}\n");
        return written(&mut err, line.as_bytes()).map_or(STREAM_FAILED, |()| 1);
    }
    invoke(
        &setting,
        top,
        args,
        Execution {
            table: RUN_TABLE,
            callback: None,
        },
        &mut out,
        &mut err,
    )
}

/// `command` returns 0 after help or after `All <n> expected outcomes verified.`, 2 for a usage fault
/// or a refusal, 124 for an incomplete case, a stopped case's code, 120 where a write to `out` or
/// `err` fails, and 1 after one line `quint-check: <sentence>` on `err` for every other failure. A
/// failed write to `out` writes `quint-check: standard output: <error>` on `err` ahead of the 120.
/// An attached `--`, as in `--workers=--`, is the value `--`, and `-h=` is a usage fault with exit 2.
///
/// A write past the soft file size limit returns `EFBIG` where the process catches SIGXFSZ with the
/// handler of [`crate::stream::catch_file_size_signal`], and `command` returns 1 for `results.json`
/// and 120 for a stream; under SIGXFSZ's default action that write ends the process. The caller
/// leaves `command` the sole waiter of each child it starts until `command` reaps it, since the kill
/// at the bound and the kill behind a failed capture signal the child by its id, and keeps SIGCHLD
/// at `SIG_DFL` or a handler, with `SA_NOCLDWAIT` clear, from each start to its reap; the SIGCHLD
/// check ahead of the first start reads the disposition alone. A clock reading outside the years 1
/// to 9999 ends with exit 1 ahead of the first case.
pub fn command(
    setting: &Setting<'_>,
    top: &Path,
    args: &[OsString],
    run_case: &mut RunCase<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    invoke(
        setting,
        top,
        args,
        Execution {
            table: RUN_TABLE,
            callback: Some(run_case),
        },
        out,
        err,
    )
}

struct Execution<'a, 'r> {
    table: &'a [&'a str],
    callback: Option<&'a mut RunCase<'r>>,
}

fn invoke(
    setting: &Setting<'_>,
    top: &Path,
    args: &[OsString],
    execution: Execution<'_, '_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let usage = HELP.split_once("\n\n").map_or(HELP, |(usage, _)| usage);
    let reader = Reader::new(TOOL, usage, HELP, Prefixes::Select, &OPTIONS);
    let values = match reader.parse(args) {
        Parsed::Run(values) => values,
        Parsed::Help(help) => {
            return match written(out, help.as_bytes()) {
                Ok(()) => 0,
                Err(error) => unwritten(err, &error),
            };
        }
        Parsed::Refused { code, text } => {
            return written(err, text.as_bytes()).map_or(STREAM_FAILED, |()| code);
        }
    };
    match run(setting, top, &reader, &values, execution, out, err) {
        Ok(code) => code,
        Err(Stop::Refused(code, refusal)) => {
            written(err, refusal.as_bytes()).map_or(STREAM_FAILED, |()| code)
        }
        Err(Stop::Failed(sentence)) => {
            let line = text!(TOOL, ": ", sentence, "\n")
                .to_os()
                .unwrap_or_default();
            written(err, line.as_bytes()).map_or(STREAM_FAILED, |()| 1)
        }
        Err(Stop::Stopped(Interrupted(signal))) => bridge::signal_exit(signal),
        Err(Stop::Output(error)) => unwritten(err, &error),
        Err(Stop::Stream) => STREAM_FAILED,
    }
}

fn unwritten(err: &mut dyn Write, error: &io::Error) -> u8 {
    let line = format!("{TOOL}: standard output: {error}\n");
    let _ = written(err, line.as_bytes());
    STREAM_FAILED
}

fn refused(reader: &Reader<'_>, message: String) -> Stop {
    match reader.refuse::<()>(message) {
        Parsed::Refused { code, text } => Stop::Refused(code, text),
        Parsed::Run(()) | Parsed::Help(_) => unreachable!("Reader::refuse returns Parsed::Refused"),
    }
}

fn failed(path: &Path, error: &io::Error) -> Stop {
    Stop::Failed(text!(path, ": ", error.to_string()))
}

fn written(stream: &mut dyn Write, bytes: &[u8]) -> io::Result<()> {
    stream.write_all(bytes)?;
    stream.flush()
}

fn run(
    setting: &Setting<'_>,
    top: &Path,
    reader: &Reader<'_>,
    values: &Values,
    Execution {
        table,
        mut callback,
    }: Execution<'_, '_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, Stop> {
    let workers = match values.get("--workers") {
        Some(given) => integer(&Text::from_os(given)).expect("integer_check admits --workers"),
        None => Integer::from(8u64),
    };
    if workers < Integer::from(1u64) {
        return Err(refused(reader, "--workers must be positive".into()));
    }
    let named = top.join("quint");
    let source = paths::resolve(&named).map_err(|error| failed(&named, &error))?;
    let loaded = setting
        .dispatch
        .load_cases(&source)
        .map_err(|refusal| Stop::Failed(Text::from(refusal.0)))?;
    let chosen = values.all("--case");
    let roster = roster(&loaded, chosen, callback.is_some(), table, || {
        bridge::roster(top, &process::INTERRUPT, table)
    })?;
    let selected = selected(reader, chosen, roster)?;
    let made = match values.get("--output") {
        Some(given) => {
            let path = pure(given);
            created(&path).map_err(|error| failed(&path, &error))?;
            path
        }
        None => scratch(setting.environ)?,
    };
    let output = paths::resolve(&made).map_err(|error| failed(&made, &error))?;
    let given = pure(values.get("--quint").unwrap_or_default());
    let quint = paths::resolve(&given)
        .map_err(|error| failed(&given, &error))?
        .into_os_string();
    let evidence = [b"Evidence: ", output.as_os_str().as_bytes(), b"\n"].concat();
    written(out, &evidence).map_err(Stop::Output)?;
    let mut record = heading(setting, err, &quint, &source)?;
    let mut results = Vec::new();
    let mut ended = None;
    let mut progress_fault = None;
    for plan in &selected {
        let name = plan.key().0;
        let outcome = match plan {
            Planned::Native(case) => match &mut callback {
                Some(callback) => Ok(callback(&loaded, case, &source, &output, &quint, &workers)),
                None => Runner::new(setting.environ, &process::INTERRUPT, out)
                    .cli_case(&loaded, case, &source, &output, &quint, &workers),
            },
            Planned::Legacy(case) => {
                let runner = Runner::new(setting.environ, &process::INTERRUPT, out);
                Ok(case.run(&runner, &source, &output, &quint, &workers))
            }
        };
        let end = match outcome {
            Ok(end) => end,
            Err(error) => {
                ended = Some((
                    name,
                    format!("{name}: standard output: {error}"),
                    Ok(STREAM_FAILED),
                ));
                progress_fault = Some(error);
                break;
            }
        };
        let (reason, exit) = match end {
            End::Passed(result) => {
                results.push(result);
                continue;
            }
            End::Stopped(code) => (signal_reason(name, code), Ok(code)),
            End::Incomplete(sentence) => (sentence, Ok(INCOMPLETE)),
            End::Failed(sentence) => (sentence.clone(), Err(sentence)),
        };
        ended = Some((name, reason, exit));
        break;
    }
    if ended.is_none() {
        ended = before_publication(
            selected.last().map(|plan| plan.key().0),
            &mut results,
            &process::INTERRUPT,
        );
    }
    record.insert("results", Value::Array(results));
    record.insert("complete", Value::Bool(ended.is_none()));
    let failure = ended.as_ref().map_or(Value::Null, |(name, reason, _)| {
        let mut failure = Object::new();
        failure.insert("case", Value::String(Text::from(*name)));
        failure.insert("reason", Value::String(Text::from(reason.as_str())));
        Value::Object(failure)
    });
    record.insert("failure", failure);
    let variable = |name: &str| {
        environ::get(setting.environ, name)
            .map_or(Value::Null, |value| Value::String(Text::from_os(value)))
    };
    let mut ci = Object::new();
    for name in CI_RUN {
        ci.insert(name, variable(name));
    }
    let mut host = Object::new();
    host.insert(HOST_RUN, variable(HOST_RUN));
    record.insert("ci", Value::Object(ci));
    record.insert("host", Value::Object(host));
    let path = output.join("results.json");
    let mut document = json::indented_in_order(&Value::Object(record));
    document.push('\n');
    let stored = fs::File::create(&path).and_then(|mut file| {
        let wrote = file.write_all(document.as_bytes());
        wrote.and(crate::fixtures::close(file))
    });
    stored.map_err(|error| failed(&path, &error))?;
    if let Some(error) = progress_fault {
        return Err(Stop::Output(error));
    }
    match ended {
        None => {
            let last = format!("All {} expected outcomes verified.\n", selected.len());
            written(out, last.as_bytes()).map_err(Stop::Output)?;
            Ok(0)
        }
        Some((_, _, exit)) => exit.map_err(|sentence| Stop::Failed(Text::from(sentence))),
    }
}

type CaseStop<'a> = (&'a str, String, Result<u8, String>);

fn signal_reason(name: &str, code: u8) -> String {
    format!("{name}: the runner stopped on a signal (exit {code})")
}

fn before_publication<'a>(
    last: Option<&'a str>,
    results: &mut Vec<Value>,
    interrupt: &Interrupt,
) -> Option<CaseStop<'a>> {
    let name = last?;
    let code = bridge::signal_exit(interrupt.recorded()?);
    results.pop();
    Some((name, signal_reason(name, code), Ok(code)))
}

enum Planned<'a> {
    Native(&'a Case),
    Legacy(Box<LegacyCase>),
}

impl Planned<'_> {
    fn key(&self) -> (&str, &str) {
        match self {
            Self::Native(case) => (&case.fields().name, &case.fields().family),
            Self::Legacy(case) => case.key(),
        }
    }

    fn named(&self, name: &OsStr) -> bool {
        OsStr::new(self.key().0) == name
    }
}

fn roster<'a>(
    loaded: &'a LoadedCases<'_>,
    chosen: &[OsString],
    library_only: bool,
    run_table: &[&str],
    legacy: impl FnOnce() -> Result<Vec<LegacyCase>, LookupError>,
) -> Result<Vec<Planned<'a>>, Stop> {
    let native: Vec<_> = loaded
        .cases()
        .iter()
        .filter(|case| library_only || run_table.contains(&case.fields().family.as_str()))
        .map(Planned::Native)
        .collect();
    let cases = if library_only
        || super::run_table::all_native(run_table)
        || (!chosen.is_empty()
            && chosen
                .iter()
                .all(|name| native.iter().any(|case| case.named(name))))
    {
        native
    } else {
        let error = |sentence: String| Stop::Failed(sentence.into());
        let legacy = legacy()
            .map_err(|error| match error {
                LookupError::Stopped(signal) => Stop::Stopped(signal),
                LookupError::Fault(reason) => {
                    Stop::Refused(2, format!("{TOOL}: error: {reason}\n"))
                }
            })?
            .into_iter()
            .map(|case| Planned::Legacy(Box::new(case)))
            .collect();
        super::listing::merged_by(legacy, native, run_table, Planned::key).map_err(error)?
    };
    let mut names = std::collections::BTreeSet::new();
    for case in &cases {
        let name = case.key().0;
        if !names.insert(name) {
            return Err(Stop::Failed(format!("duplicate case {name}").into()));
        }
    }
    Ok(cases)
}

fn selected<'a>(
    reader: &Reader<'_>,
    chosen: &[OsString],
    loaded: Vec<Planned<'a>>,
) -> Result<Vec<Planned<'a>>, Stop> {
    let mut unknown: Vec<Text> = chosen
        .iter()
        .filter(|name| !loaded.iter().any(|case| case.named(name)))
        .map(|name| Text::from_os(name))
        .collect();
    unknown.sort();
    unknown.dedup();
    if !unknown.is_empty() {
        let listed = Value::Array(unknown.into_iter().map(Value::String).collect());
        let message = format!("unknown cases: {}", python::repr_3_9(&listed));
        return Err(refused(reader, message));
    }
    Ok(loaded
        .into_iter()
        .filter(|case| chosen.is_empty() || chosen.iter().any(|name| case.named(name)))
        .collect())
}

fn heading(
    setting: &Setting<'_>,
    err: &mut dyn Write,
    quint: &OsStr,
    source: &Path,
) -> Result<Object, Stop> {
    process::refuse_ignored_sigchld().map_err(|sentence| Stop::Failed(Text::from(sentence)))?;
    let version = probe(setting, err, quint, &["--version".as_ref()], Streams::Apart)?;
    let java = OsStr::new("java");
    let runtime = probe(setting, err, java, &["-version".as_ref()], Streams::Joined)?;
    let git = OsStr::new("git");
    let at = ["-C".as_ref(), source.as_os_str()];
    let head = [&at[..], &["rev-parse".as_ref(), "HEAD".as_ref()]].concat();
    let revision = probe(setting, err, git, &head, Streams::Git)?;
    let flags = ["status", "--porcelain", "--untracked-files=no"].map(OsStr::new);
    let dirty = probe(setting, err, git, &[&at[..], &flags].concat(), Streams::Git)?;
    let lines = Text::from(dirty).splitlines();
    let mut record = Object::new();
    record.insert(
        "date",
        Value::String(Text::from(isoformat((setting.now)())?)),
    );
    record.insert("revision", Value::String(Text::from(revision).strip()));
    record.insert(
        "dirty",
        Value::Array(lines.into_iter().map(Value::String).collect()),
    );
    record.insert("quint", Value::String(Text::from(version).strip()));
    record.insert("runtime", Value::String(Text::from(runtime)));
    Ok(record)
}

#[derive(Clone, Copy)]
enum Streams {
    Apart,
    Joined,
    Git,
}

fn probe(
    setting: &Setting<'_>,
    err: &mut dyn Write,
    program: &OsStr,
    args: &[&OsStr],
    streams: Streams,
) -> Result<String, Stop> {
    let described = args
        .iter()
        .fold(Text::from_os(program), |line, arg| text!(line, " ", *arg));
    let set = &mut |command: &mut Command| {
        command
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    };
    let started = match streams {
        Streams::Git => crate::git::spawned(setting.environ, program, set),
        Streams::Apart | Streams::Joined => process::spawned(program, setting.environ, set),
    };
    let mut child = started
        .map_err(|error| Stop::Failed(text!(described, " did not start: ", error.to_string())))?;
    let unrecorded = Interrupt::new();
    let output = match process::captured_from(&mut child, setting.bound, &unrecorded) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            let seconds = setting.bound.as_secs_f64().to_string();
            let line = text!(program, " did not end within ", seconds, " seconds");
            return Err(Stop::Failed(line));
        }
        Ok(Err(error)) => return Err(Stop::Failed(abandoned(&mut child, &described, &error))),
        Err(Interrupted(signal)) => {
            return Err(Stop::Failed(text!(described, " took signal ", signal)));
        }
    };
    let bytes = match streams {
        Streams::Joined => [output.stdout, output.stderr].concat(),
        Streams::Apart | Streams::Git => {
            written(err, &output.stderr).map_err(|_| Stop::Stream)?;
            output.stdout
        }
    };
    let decoded = String::from_utf8(bytes).map_err(|error| {
        Stop::Failed(text!(
            "the output of ",
            described,
            " is no UTF-8: ",
            error.to_string()
        ))
    })?;
    match streams {
        Streams::Git => Ok(newlines(decoded)),
        Streams::Apart | Streams::Joined => {
            succeeded(&described, output.status).map(|()| newlines(decoded))
        }
    }
}

fn abandoned(child: &mut Child, described: &Text, error: &io::Error) -> Text {
    let line = text!("the capture of ", described, " failed: ", error.to_string());
    // ECHILD and ESRCH say the child is reaped, so its id may name another process.
    if matches!(error.raw_os_error(), Some(libc::ECHILD | libc::ESRCH)) {
        return line;
    }
    let ended = match child.try_wait() {
        Ok(Some(_)) => Ok(()),
        Ok(None) => child.kill().and_then(|()| child.wait()).map(drop),
        Err(error) => Err(error),
    };
    match ended {
        Ok(()) => line,
        Err(end) => text!(line, ", and its end failed: ", end.to_string()),
    }
}

fn succeeded(described: &Text, status: ExitStatus) -> Result<(), Stop> {
    if status.success() {
        return Ok(());
    }
    let code = python::returncode(status);
    Err(Stop::Failed(text!(
        described,
        " returned exit status ",
        code
    )))
}

fn pure(given: &OsStr) -> PathBuf {
    PathBuf::from(OsStr::from_bytes(&paths::pure_os(given.as_bytes())))
}

fn created(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = pure(OsStr::from_bytes(&paths::parent_os(
                path.as_os_str().as_bytes(),
            )));
            if parent == path {
                return Err(error);
            }
            fs::create_dir_all(&parent)?;
            fs::create_dir(path)
        }
        made => made,
    }
}

fn scratch(environ: &Environ) -> Result<PathBuf, Stop> {
    let named = ["TMPDIR", "TEMP", "TMP"]
        .into_iter()
        .filter_map(|name| environ::get(environ, name))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let fixed = ["/tmp", "/var/tmp", "/usr/tmp"].map(PathBuf::from);
    let working = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let mut tried = Vec::new();
    for directory in named.chain(fixed).chain([working]) {
        let directory = if directory == Path::new(".") {
            directory
        } else {
            let joined = if directory.is_relative() {
                std::env::current_dir().map_or(directory.clone(), |at| at.join(&directory))
            } else {
                directory
            };
            PathBuf::from(OsStr::from_bytes(&paths::normalize(
                joined.as_os_str().as_bytes(),
            )))
        };
        match make_temp_dir(PREFIX, &directory) {
            Ok(made) => return Ok(made),
            Err(TempDirError::Create(_)) => {
                tried.push(Value::String(Text::from_os(directory.as_os_str())));
            }
            Err(error) => return Err(Stop::Failed(text!(directory, ": ", error.to_string()))),
        }
    }
    let listed = python::repr_3_9(&Value::Array(tried));
    Err(Stop::Failed(text!(
        "No usable temporary directory found in ",
        listed
    )))
}

fn isoformat(now: SystemTime) -> Result<String, Stop> {
    let nanos = match now.duration_since(UNIX_EPOCH) {
        Ok(after) => i128::try_from(after.as_nanos()),
        Err(before) => i128::try_from(before.duration().as_nanos()).map(|nanos| -nanos),
    };
    let unread = || Stop::Failed(Text::from("the clock's reading has no UTC date"));
    let micros = nanos.map_err(|_| unread())?.div_euclid(1000);
    let (seconds, micro) = (micros.div_euclid(1_000_000), micros.rem_euclid(1_000_000));
    let seconds = libc::time_t::try_from(seconds).map_err(|_| unread())?;
    let mut civil = libc::tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    // SAFETY: `gmtime_r` reads the local `seconds` and writes the local `civil`, both of which outlive
    // the call; glibc's `gmtime_r` also reads `TZ` from the environment under its own lock.
    if unsafe { libc::gmtime_r(&raw const seconds, &raw mut civil) }.is_null() {
        return Err(unread());
    }
    if !(1..=9999).contains(&(i64::from(civil.tm_year) + 1900)) {
        return Err(unread());
    }
    Ok(stamp(&civil, micro))
}

/// `stamp` writes `civil` and `micro` as `isoformat()` writes a UTC reading, with a leap second's
/// `tm_sec` of 60 as 59.
fn stamp(civil: &libc::tm, micro: i128) -> String {
    let year = i64::from(civil.tm_year) + 1900;
    let mut stamp = format!(
        "{year:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        civil.tm_mon + 1,
        civil.tm_mday,
        civil.tm_hour,
        civil.tm_min,
        civil.tm_sec.min(59)
    );
    if micro != 0 {
        stamp.push_str(&format!(".{micro:06}"));
    }
    stamp.push_str("+00:00");
    stamp
}
