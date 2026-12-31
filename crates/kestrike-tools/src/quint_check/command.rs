//! Cases run in the selected roster's order.
//!
//! `command` trusts the directory `--output` names and the directories `TMPDIR`, `TEMP` and `TMP`
//! name. `command` creates the output directory, then uses `O_EXCL` to create `results.json` inside
//! it, so an entry a case left at that name fails the run and stays unopened.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::dispatch::named;
use super::run::{Runner, ToolsJar};
use super::{Case, DISPATCH, Dispatch, LoadedCases, RUN_TABLE};
use crate::args::{Kind, Opt, Parsed, Prefixes, Reader, Values, any, integer, integer_check};
use crate::environ::{self, Environ};
use crate::json::{self, Integer, Object, Value};
use crate::judge_quint::{CI_RUN, HOST_RUN, REGISTRY, declared_versions};
use crate::kani::top::{CEILING, LEVEL, below, ceiling, unredirected};
use crate::paths;
use crate::process::{self, Interrupt, Interrupted, Overlong};
use crate::python;
use crate::stream::Unbuffered;
use crate::temp_dir::TempDirError;
use crate::text::{Text, newlines, text};
use crate::tla_check::command::{Untaken, created, refused_parents, temporary};

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;

const TOOL: &str = "quint-check";
/// The exit of a run in which a write to standard output or standard error failed. A case
/// whose progress line could not be written is named as the run's failure under this exit.
pub const STREAM_FAILED: u8 = 120;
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

/// [`command`] passes the `--case` values to `dispatch.load_chosen` and builds the roster from the result.
/// [`command`] uses `environ` to launch starts and read the record.
/// `bound` limits each start, and [`command`] calls `now` once for the record's `date`.
pub struct Setting<'a> {
    pub dispatch: &'a Dispatch,
    pub environ: &'a Environ,
    pub bound: Duration,
    pub now: fn() -> SystemTime,
    /// Each startup probe checks the signal record before launch, after a launch failure, while
    /// waiting for the child, and after capture.
    /// A recorded signal ends the run with 128 plus its number. [`main`] installs the handlers and
    /// hands this record to its native case runner. `command` installs no handler, and a
    /// [`RunCase`] callback receives no record.
    pub interrupt: &'a Interrupt,
}

enum Stop {
    Refused(u8, String),
    Failed(Text),
    Output(io::Error),
    Stream,
    Signal(u8),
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
        interrupt: &process::INTERRUPT,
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
/// A signal recorded ahead of a startup probe's start, or by the time the probe's child is killed
/// and reaped or its captured standard error is forwarded, makes `command` return 128 plus the
/// signal number. A failed kill or reap of a probe's child is a capture failure with exit 1,
/// whatever the record holds.
/// A recorded signal takes precedence over a write or flush error during that forwarding.
/// A failed, incomplete or stopped case returns its own exit even if a signal is recorded.
/// Each startup probe checks the signal record after a launch failure, and a signal recorded by
/// then makes `command` return 128 plus the signal number.
/// When the probes end with a signal recorded and no case selected, `command` returns 128 plus the
/// signal number before opening `results.json`.
///
/// The open of `results.json` uses `O_EXCL`. A directory, named pipe, symbolic link or file that a
/// case left at that name fails the open with `EEXIST`, and `command` returns 1.
///
/// A write past the soft file size limit returns `EFBIG` where the process catches SIGXFSZ with the
/// handler of [`crate::stream::catch_file_size_signal`], and `command` returns 1 for `results.json`
/// and 120 for a stream; under SIGXFSZ's default action that write ends the process. The caller
/// leaves `command` the sole waiter of each child it starts until `command` reaps it, since the kill
/// at the bound, the kill at a recorded signal and the kill behind a failed capture signal the
/// child by its id, and keeps SIGCHLD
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
        Err(Stop::Output(error)) => unwritten(err, &error),
        Err(Stop::Stream) => STREAM_FAILED,
        Err(Stop::Signal(code)) => code,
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
    let chosen = values.all("--case");
    let loaded = setting
        .dispatch
        .load_chosen(&source, chosen)
        .map_err(|refusal| Stop::Failed(Text::from(refusal.0)))?;
    let roster = roster(&loaded)?;
    let selected = selected(reader, chosen, roster)?;
    registered(&selected, callback.is_some(), table)?;
    let made = match values.get("--output") {
        Some(given) => {
            let path = pure(given);
            created(&path, 0o777).map_err(|error| failed(error.path(), error.error()))?;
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
    unsignalled(setting.interrupt)?;
    found(values.get("--quint").unwrap_or_default(), &quint)?;
    let mut record = heading(setting, err, &quint, top)?;
    let temporal = selected
        .iter()
        .any(|case| case.fields().temporal().is_some());
    let jar = (temporal && callback.is_none())
        .then(|| ToolsJar::copied(top, setting.environ, &output))
        .transpose()
        .map_err(|refusal| Stop::Failed(Text::from(refusal)))?;
    let mut results = Vec::new();
    let mut ended = None;
    let mut progress_fault = None;
    for case in &selected {
        let name = case.fields().name.as_str();
        let outcome = match &mut callback {
            Some(callback) => Ok(callback(&loaded, case, &source, &output, &quint, &workers)),
            None => Runner::new(setting.environ, setting.interrupt, out)
                .with_jar(jar.as_ref())
                .cli_case(&loaded, case, &source, &output, &quint, &workers),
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
        if selected.is_empty() {
            unsignalled(setting.interrupt)?;
        }
        ended = before_publication(
            selected.last().map(|case| case.fields().name.as_str()),
            &mut results,
            setting.interrupt,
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
    let stored = published(&path).and_then(|mut file| {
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

fn published(path: &Path) -> io::Result<fs::File> {
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

fn signal_reason(name: &str, code: u8) -> String {
    format!("{name}: the runner stopped on a signal (exit {code})")
}

fn before_publication<'a>(
    last: Option<&'a str>,
    results: &mut Vec<Value>,
    interrupt: &Interrupt,
) -> Option<CaseStop<'a>> {
    let name = last?;
    let code = signal_exit(interrupt.recorded()?);
    results.pop();
    Some((name, signal_reason(name, code), Ok(code)))
}

fn signal_exit(signal: i32) -> u8 {
    u8::try_from(signal.saturating_add(128)).unwrap_or(u8::MAX)
}

fn roster<'a>(loaded: &'a LoadedCases<'_>) -> Result<Vec<&'a Case>, Stop> {
    let cases: Vec<_> = loaded.cases().iter().collect();
    let mut names = std::collections::BTreeSet::new();
    for case in &cases {
        let name = &case.fields().name;
        if !names.insert(name) {
            return Err(Stop::Failed(format!("duplicate case {name}").into()));
        }
    }
    Ok(cases)
}

/// `registered` refuses the first case of `selected` whose family `run_table` leaves out, naming the
/// case and its family; `library_only` admits every family.
fn registered(selected: &[&Case], library_only: bool, run_table: &[&str]) -> Result<(), Stop> {
    match selected
        .iter()
        .map(|case| case.fields())
        .find(|f| !library_only && !run_table.contains(&f.family.as_str()))
    {
        Some(f) => Err(Stop::Refused(
            2,
            format!(
                "{TOOL}: error: {}: family {} is in no row of the run table\n",
                f.name, f.family
            ),
        )),
        None => Ok(()),
    }
}

/// `unknown` returns `unknown cases: <names>` for the names of `chosen` that no case of `loaded`
/// holds, sorted and each once, or `None` where every name is a case's.
pub(super) fn unknown<N: AsRef<OsStr>, C: std::borrow::Borrow<Case>>(
    chosen: &[N],
    loaded: &[C],
) -> Option<String> {
    let mut unknown: Vec<Text> = chosen
        .iter()
        .map(AsRef::as_ref)
        .filter(|name| !loaded.iter().any(|case| named(case.borrow(), name)))
        .map(Text::from_os)
        .collect();
    unknown.sort();
    unknown.dedup();
    if unknown.is_empty() {
        return None;
    }
    let listed = Value::Array(unknown.into_iter().map(Value::String).collect());
    Some(format!("unknown cases: {}", python::repr_3_9(&listed)))
}

fn selected<'a>(
    reader: &Reader<'_>,
    chosen: &[OsString],
    loaded: Vec<&'a Case>,
) -> Result<Vec<&'a Case>, Stop> {
    if let Some(message) = unknown(chosen, &loaded) {
        return Err(refused(reader, message));
    }
    Ok(loaded
        .into_iter()
        .filter(|case| chosen.is_empty() || chosen.iter().any(|name| named(case, name)))
        .collect())
}

fn found(given: &OsStr, quint: &OsStr) -> Result<(), Stop> {
    let unfound = |path: &OsStr, reason: &str| {
        Stop::Failed(text!(
            "Quint was not found at ",
            Text::from_os(path).repr(),
            ": ",
            reason
        ))
    };
    if given.is_empty() {
        return Err(unfound(given, "the path is empty"));
    }
    match fs::metadata(Path::new(quint)) {
        Err(error) => Err(unfound(quint, &error.to_string())),
        Ok(entry) if entry.is_dir() => Err(unfound(quint, "it is a directory")),
        Ok(entry) if !entry.is_file() || entry.permissions().mode() & 0o111 == 0 => {
            Err(unfound(quint, "it is no executable file"))
        }
        Ok(_) => Ok(()),
    }
}

fn release(version: &str) -> Option<u64> {
    let digits = version.bytes().take_while(u8::is_ascii_digit).count();
    version[..digits].parse().ok()
}

fn released(runtime: &str, declared: &Text) -> Result<(), Stop> {
    let floor = declared.to_str().and_then(release).ok_or_else(|| {
        Stop::Failed(text!(
            REGISTRY,
            " declares the Java version ",
            declared.repr(),
            ", which opens with no release number"
        ))
    })?;
    let Some((_, behind)) = runtime.split_once("version \"") else {
        return Ok(());
    };
    let stated = behind.split(['"', '\n']).next().unwrap_or_default();
    let closed = behind[stated.len()..].starts_with('"');
    match release(stated).filter(|_| closed) {
        Some(found) if found >= floor => Ok(()),
        _ => Err(Stop::Failed(text!(
            "java reports version ",
            Text::from(stated).repr(),
            " and ",
            REGISTRY,
            " declares ",
            declared,
            ": the models run under Java ",
            floor.to_string(),
            " or later"
        ))),
    }
}

fn housed(setting: &Setting<'_>, err: &mut dyn Write) -> Result<(), Stop> {
    if environ::get(setting.environ, "QUINT_HOME").is_some() {
        return Ok(());
    }
    let place = match environ::get(setting.environ, "HOME").filter(|home| !home.is_empty()) {
        Some(home) => Text::from_os(Path::new(home).join(".quint").as_os_str()),
        None => Text::from(".quint of the home directory"),
    };
    let line = text!(
        TOOL,
        ": QUINT_HOME is unset, so Quint keeps Apalache in ",
        place,
        " and downloads it there where it is absent\n"
    );
    let line = line.to_os().unwrap_or_default();
    written(err, line.as_bytes()).map_err(|_| Stop::Stream)
}

/// Both Git probes use the resolved `top` as their work tree, under a [`Pin`].
fn heading(
    setting: &Setting<'_>,
    err: &mut dyn Write,
    quint: &OsStr,
    top: &Path,
) -> Result<Object, Stop> {
    process::refuse_ignored_sigchld().map_err(|sentence| Stop::Failed(Text::from(sentence)))?;
    let [pinned, java_pinned] =
        declared_versions(top).map_err(|error| Stop::Failed(Text::from(error.to_string())))?;
    let version = probe(setting, err, quint, &["--version".as_ref()], Streams::Apart)?;
    let reported = Text::from(version).strip();
    if reported != pinned {
        return Err(Stop::Failed(text!(
            quint,
            " reports version ",
            reported.repr(),
            " and ",
            REGISTRY,
            " declares ",
            pinned
        )));
    }
    let java = OsStr::new("java");
    let runtime = probe(setting, err, java, &["-version".as_ref()], Streams::Joined)?;
    released(&runtime, &java_pinned)?;
    housed(setting, err)?;
    let git = OsStr::new("git");
    let tree = paths::resolve(top).map_err(|error| failed(top, &error))?;
    let ceiling =
        ceiling(&tree, setting.environ).map_err(|words| Stop::Failed(Text::from(words)))?;
    let pinned = Streams::Git(Pin {
        tree: &tree,
        ceiling: ceiling.as_deref(),
    });
    // Starting in `quint`, Git finds `quint/.git` before `top/.git`.
    let at = ["-C".as_ref(), tree.as_os_str()];
    // `show-ref --verify` reads the ref `HEAD` by its exact name and fails for an unborn HEAD.
    let exact = ["show-ref", "--verify", "--hash", "HEAD"].map(OsStr::new);
    let revision = probe(setting, err, git, &[&at[..], &exact].concat(), pinned)?;
    let flags = ["status", "--porcelain", "--untracked-files=no"].map(OsStr::new);
    let dirty = probe(setting, err, git, &[&at[..], &flags].concat(), pinned)?;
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
    record.insert("quint", Value::String(reported));
    record.insert("runtime", Value::String(Text::from(runtime)));
    Ok(record)
}

#[derive(Clone, Copy)]
enum Streams<'a> {
    Apart,
    Joined,
    Git(Pin<'a>),
}

/// A Git probe's child gets `tree` as `GIT_WORK_TREE`, which overrides `core.worktree`, and
/// `ceiling`, when present, as `GIT_CEILING_DIRECTORIES`, which limits Git's upward search for
/// the repository.
#[derive(Clone, Copy)]
struct Pin<'a> {
    tree: &'a Path,
    ceiling: Option<&'a OsStr>,
}

type Launch<'a> =
    dyn FnMut(&mut dyn FnMut(&mut Command) -> io::Result<()>) -> io::Result<Child> + 'a;

fn probe(
    setting: &Setting<'_>,
    err: &mut dyn Write,
    program: &OsStr,
    args: &[&OsStr],
    streams: Streams<'_>,
) -> Result<String, Stop> {
    let launch = &mut |set: &mut dyn FnMut(&mut Command) -> io::Result<()>| match streams {
        Streams::Git(pin) => crate::git::spawned(setting.environ, program, |git: &mut Command| {
            set(git)?;
            unredirected(git);
            git.env("GIT_WORK_TREE", pin.tree);
            if let Some(ceiling) = pin.ceiling {
                git.env(CEILING, ceiling);
            }
            Ok(())
        }),
        Streams::Apart | Streams::Joined => {
            process::spawned(program, setting.environ, Overlong::Refused, set)
        }
    };
    probed(setting, err, program, args, streams, launch)
}

fn probed(
    setting: &Setting<'_>,
    err: &mut dyn Write,
    program: &OsStr,
    args: &[&OsStr],
    streams: Streams<'_>,
    launch: &mut Launch<'_>,
) -> Result<String, Stop> {
    let (output, described) = captured(setting, program, args, launch)?;
    let (bytes, forwarded) = match streams {
        Streams::Joined => ([output.stdout, output.stderr].concat(), Ok(())),
        Streams::Apart | Streams::Git(_) => (output.stdout, written(err, &output.stderr)),
    };
    // A recorded signal outranks a failed forward.
    unsignalled(setting.interrupt)?;
    forwarded.map_err(|_| Stop::Stream)?;
    if let Streams::Git(pin) = streams
        && !output.status.success()
    {
        level(setting, program, pin)?;
        succeeded(&described, output.status)?;
    }
    let decoded = String::from_utf8(bytes).map_err(|error| {
        Stop::Failed(text!(
            "the output of ",
            described,
            " is no UTF-8: ",
            error.to_string()
        ))
    })?;
    match streams {
        Streams::Git(_) => Ok(newlines(decoded)),
        Streams::Apart | Streams::Joined => {
            succeeded(&described, output.status).map(|()| newlines(decoded))
        }
    }
}

fn captured(
    setting: &Setting<'_>,
    program: &OsStr,
    args: &[&OsStr],
    launch: &mut Launch<'_>,
) -> Result<(Output, Text), Stop> {
    unsignalled(setting.interrupt)?;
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
    let mut child = match launch(set) {
        Ok(child) => child,
        Err(error) => return Err(unstarted(setting.interrupt, &described, &error)),
    };
    match process::captured_from(&mut child, setting.bound, setting.interrupt) {
        Ok(Ok(Some(output))) => Ok((output, described)),
        Ok(Ok(None)) => Err(overdue(setting.interrupt, program, setting.bound)),
        Ok(Err(error)) => Err(Stop::Failed(abandoned(&mut child, &described, &error))),
        Err(Interrupted(signal)) => Err(Stop::Signal(signal_exit(signal))),
    }
}

fn level(setting: &Setting<'_>, git: &OsStr, pin: Pin<'_>) -> Result<(), Stop> {
    let args = ["-C".as_ref(), pin.tree.as_os_str()];
    let args = [&args[..], &LEVEL.map(OsStr::new)].concat();
    let launch = &mut |set: &mut dyn FnMut(&mut Command) -> io::Result<()>| {
        crate::git::spawned(setting.environ, git, |command: &mut Command| {
            set(command)?;
            unredirected(command);
            Ok(())
        })
    };
    let (found, described) = captured(setting, git, &args, launch)?;
    unsignalled(setting.interrupt)?;
    succeeded(&described, found.status)?;
    match below(pin.tree, &found) {
        Some(refusal) => Err(Stop::Failed(Text::from(refusal))),
        None => Ok(()),
    }
}

fn unsignalled(interrupt: &Interrupt) -> Result<(), Stop> {
    match interrupt.recorded() {
        Some(signal) => Err(Stop::Signal(signal_exit(signal))),
        None => Ok(()),
    }
}

fn unstarted(interrupt: &Interrupt, described: &Text, error: &io::Error) -> Stop {
    if let Err(stop) = unsignalled(interrupt) {
        return stop;
    }
    Stop::Failed(text!(described, " did not start: ", error.to_string()))
}

/// The end of a probe whose child the capture killed and reaped at `bound`. The capture reads the
/// record ahead of that kill alone, so a signal recorded during the kill or the reap ends the probe
/// here, ahead of the timeout sentence.
fn overdue(interrupt: &Interrupt, program: &OsStr, bound: Duration) -> Stop {
    if let Err(stop) = unsignalled(interrupt) {
        return stop;
    }
    let seconds = bound.as_secs_f64().to_string();
    Stop::Failed(text!(program, " did not end within ", seconds, " seconds"))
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

fn scratch(environ: &Environ) -> Result<PathBuf, Stop> {
    temporary(PREFIX, environ).map_err(unmade)
}

fn unmade(untaken: Untaken) -> Stop {
    match untaken {
        Untaken::Random { parent, error } => failed(&parent, &error),
        Untaken::Exhausted { parent } => {
            Stop::Failed(text!(parent, ": ", TempDirError::Exhausted.to_string()))
        }
        Untaken::Refused(tried) => Stop::Failed(Text::from(refused_parents(&tried))),
    }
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
