//! `reproduce-test` parses its arguments and checks them before calling [`Run::open`]; each run then
//! ends when [`finish`] writes the outcome.
//!
//! Callers of [`reproduce`] use [`Process`] to supply the environment, the signal record, an action
//! that ignores the handled signals, the default run ID and the host. [`reproduce`] checks the signal
//! record before each step and before the ending, so a signal recorded while no child runs interrupts
//! the run at that check.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;

use super::build::unchanged;
use super::{
    Host, Reproduction, Request, Run, Stop, attempt, build, finish, release_settings, select,
};
use super::{INTERRUPTED, REJECTED, STREAM_FAILED};
use crate::args::{self, Kind, Opt, Parsed, Prefixes, Reader, any};
use crate::environ::Environ;
use crate::json::{self, Integer, Object, Value};
use crate::kani::top::{LEVEL, below, unredirected};
use crate::process::{self, INTERRUPT, Interrupt, Overlong};
use crate::python;
use crate::red_green::runner::{self, NOT_REPRODUCED, RESULTS};
use crate::text::{Text, text};

pub const TOOL: &str = "reproduce-test";

const USAGE: &str =
    "usage: reproduce-test [-h] --package PACKAGE (--target TARGET | --bin BIN) --test TEST
                      --attempts ATTEMPTS [--watchdog WATCHDOG]
                      [--artifacts ARTIFACTS] [--run-id RUN_ID] [--lane LANE]
                      [--cargo CARGO] [--workspace] [--release] [--registry-key]";

const OPTIONS: &str = "options:
  -h, --help            show this help message and exit
  --package PACKAGE
  --target TARGET       lib or an integration test target name
  --bin BIN             a binary of PACKAGE, by Cargo's name of it, whose own
                        unit tests hold TEST; in the place of --target
  --test TEST           the full test ID as the harness lists it
  --attempts ATTEMPTS
  --watchdog WATCHDOG   seconds per attempt (default 1500)
  --artifacts ARTIFACTS
                        default target/reproduce
  --run-id RUN_ID
  --lane LANE
  --cargo CARGO
  --workspace           build the target over the workspace's packages, as
                        the workspace lane builds its tests, and run the
                        test executable of PACKAGE's own target
  --release             build the release profile, as the loom lane does
  --registry-key        print the test registry's key of the test and the
                        reported exits as one JSON object, and run nothing
";

const WATCHDOG: f64 = 1500.0;
const ARTIFACTS: &str = "target/reproduce";
const LANE: &str = "local";
const CARGO: &str = "cargo";

const fn value(names: &'static [&'static str], required: bool, check: args::Check) -> Opt {
    Opt {
        names,
        kind: Kind::Value { required, check },
    }
}

const TABLE: [Opt; 14] = [
    Opt {
        names: &["-h", "--help"],
        kind: Kind::Help,
    },
    value(&["--package"], true, any),
    value(&["--target"], false, any),
    value(&["--bin"], false, any),
    value(&["--test"], true, any),
    value(&["--attempts"], true, args::integer_check),
    value(&["--watchdog"], false, float_check),
    value(&["--artifacts"], false, any),
    value(&["--run-id"], false, any),
    value(&["--lane"], false, any),
    value(&["--cargo"], false, any),
    Opt {
        names: &["--workspace"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--release"],
        kind: Kind::Flag,
    },
    Opt {
        names: &["--registry-key"],
        kind: Kind::Flag,
    },
];

/// The opening words of the fault of a supervised group that cannot be stopped.
const UNSTOPPED: &str = "supervise: the group of ";

/// `unstopped` holds for a fault of a supervised group that cannot be stopped.
fn unstopped(stopped: &Result<(), Stop>) -> bool {
    matches!(stopped, Err(Stop::Fault(words)) if words.starts_with(&Text::from(UNSTOPPED)))
}

const BOUNDS: &str =
    "--attempts must be positive and --watchdog a positive finite number of seconds";

const BOTH: &str = "argument --bin: not allowed with argument --target";
const NEITHER: &str = "one of the arguments --target --bin is required";

static DOC_TEST: LazyLock<Regex> =
    LazyLock::new(|| crate::classes::compiled(&format!(r" - .*\(line {}+\)", *python::DIGIT)));

/// The process facts [`reproduce`] reads.
pub struct Process<'a> {
    pub environ: &'a Environ,
    /// The record into which the handled signals write.
    pub interrupt: &'a Interrupt,
    /// [`reproduce`] calls `quiet` before each ending to make the process ignore the handled signals.
    pub quiet: &'a dyn Fn() -> io::Result<()>,
    /// `fallback` supplies the run ID when neither `--run-id` nor `GITHUB_RUN_ID` provides one.
    pub fallback: &'a dyn Fn() -> Text,
    /// `host` returns the record's host information or an error message describing the read failure.
    pub host: &'a dyn Fn() -> Result<Host, Text>,
    /// `below` returns the refusal for a working directory below its repository's top level.
    pub below: &'a dyn Fn() -> Option<Text>,
}

/// `run` installs the crate's handlers of SIGINT, SIGTERM and SIGHUP and ignores SIGXFSZ, then runs
/// [`reproduce`] with the process's environment, [`INTERRUPT`], standard output and standard error.
/// `run` uses the working directory as the tree root.
pub fn run(_top: &Path, args: &[OsString]) -> u8 {
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let installed = process::install_handlers().and_then(|()| process::ignore_file_size_signal());
    if let Err(error) = installed {
        let line = text!(rejected(), "the signal handlers: ", error.to_string());
        return written(&mut out, &format!("{line}\n")).map_or(STREAM_FAILED as u8, |()| 2);
    }
    let environ: Environ = std::env::vars_os().collect();
    let process = Process {
        environ: &environ,
        interrupt: &INTERRUPT,
        quiet: &process::ignore_signals,
        fallback: &local,
        host: &host,
        below: &|| below_top(&environ, &INTERRUPT),
    };
    reproduce(args, &process, &mut out, &mut err)
}

const LEVEL_LIMIT: Duration = Duration::from_secs(60);

/// `below_top` returns the refusal for a working directory below its repository's top level, which
/// Git names from that directory with the repository variables removed. A Git that fails to start,
/// exits nonzero or runs past [`LEVEL_LIMIT`] gives `None`, and so does a recorded signal.
fn below_top(environ: &Environ, interrupt: &Interrupt) -> Option<Text> {
    let here = std::env::current_dir().ok()?;
    let mut set = |git: &mut Command| {
        unredirected(git.env("GIT_NO_REPLACE_OBJECTS", "1"));
        process::session(git);
        git.args(LEVEL)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    };
    let git = process::spawned_hooked(OsStr::new("git"), environ, Overlong::Refused, &mut set);
    match process::captured_within(git.ok()?, LEVEL_LIMIT, interrupt) {
        Ok(Ok(Some(found))) => below(&here, &found).map(Text::from),
        _ => None,
    }
}

fn local() -> Text {
    let seconds = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(since) => i128::from(since.as_secs()),
        Err(before) => -i128::from(before.duration().as_secs()),
    };
    Text::from(format!("local-{seconds}-{}", std::process::id()))
}

fn host() -> Result<Host, Text> {
    let [_, _, release, _, machine, processor] = crate::hardware_host::Kernel::words()
        .map_err(|error| text!("the host's uname: ", error.to_string()))?;
    let cpu = crate::cpuinfo::cpu_model(None, Path::new("/proc"), &machine, &processor)
        .map_err(|error| text!("/proc/cpuinfo: ", error.to_string()))?;
    Ok(Host {
        kernel: release,
        architecture: machine,
        processors: crate::cpuinfo::online().map(std::num::NonZeroUsize::get),
        cpu,
    })
}

fn written(stream: &mut dyn Write, text: &str) -> io::Result<()> {
    stream.write_all(text.as_bytes())?;
    stream.flush()
}

fn rejected() -> Text {
    text!(RESULTS[REJECTED as usize], ": ")
}

/// For `-h`, `reproduce` returns 0 after writing and flushing the help to `out`, or [`STREAM_FAILED`]
/// if either operation fails. If the reader refuses the arguments, `reproduce` attempts to write the
/// refusal to `err` and returns the reader's code. With `--registry-key` `reproduce` writes one
/// JSON object and a line feed to `out`, the key and the reported exits that `--help` describes,
/// and returns 0, or [`STREAM_FAILED`] where the write or the flush fails. Otherwise `reproduce`
/// runs one reproduction, of the one package's build or with `--workspace` of the build over the
/// workspace's packages, by [`Run::workspace`], and
/// returns the exit [`finish`] gives.
pub fn reproduce(
    args: &[OsString],
    process: &Process<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let help = format!("{USAGE}\n\n{}\n{OPTIONS}", include_str!("help.md"));
    let reader = Reader::new(TOOL, USAGE, &help, Prefixes::Select, &TABLE);
    let parsed = match reader.parse(args) {
        Parsed::Run(values) => match (values.get("--target"), values.get("--bin")) {
            (Some(_), Some(_)) => reader.refuse(BOTH.to_owned()),
            (None, None) => reader.refuse(NEITHER.to_owned()),
            _ => Parsed::Run(values),
        },
        other => other,
    };
    let values = match parsed {
        Parsed::Run(values) => values,
        Parsed::Help(help) => return written(out, &help).map_or(STREAM_FAILED as u8, |()| 0),
        Parsed::Refused { code, text } => {
            let _ = written(err, &text);
            return code;
        }
    };
    let given = |name| values.get(name).map(Text::from_os);
    let required = |name| given(name).expect("the reader holds each required option");
    let binary = given("--bin");
    let target = binary.clone().unwrap_or_else(|| required("--target"));
    if values.flag("--registry-key") {
        let dashed = |name: &Text| name.replace(&Text::from("-"), &Text::from("_"));
        let named = match &binary {
            Some(binary) => dashed(binary),
            None if target == "lib" => dashed(&required("--package")),
            None => target,
        };
        return registry_key(named, required("--test"), out);
    }
    let attempts = args::integer(&required("--attempts")).expect("the reader checked --attempts");
    let watchdog = given("--watchdog").map_or(WATCHDOG, |value| {
        float(&value).expect("the reader checked --watchdog")
    });
    let lane = given("--lane").unwrap_or_else(|| Text::from(LANE));
    let release = values.flag("--release");
    let request = Request {
        test: required("--test"),
        package: required("--package"),
        cargo: values
            .get("--cargo")
            .map_or_else(|| OsString::from(CARGO), ToOwned::to_owned),
        artifacts: PathBuf::from(values.get("--artifacts").unwrap_or(ARTIFACTS.as_ref())),
        run_id: given("--run-id"),
        lane: lane.to_str().unwrap_or_default().to_owned(),
    };
    let test = request.test.clone();
    let reproduction = Reproduction {
        target,
        attempts: attempts.clone(),
        watchdog,
        release,
    };
    let released;
    let environ = if release {
        released = release_settings(process.environ);
        &released
    } else {
        process.environ
    };
    let mut run = Run::reproducing(request, reproduction, process.interrupt, environ).locked();
    if values.flag("--workspace") {
        run = run.workspace();
    }
    if binary.is_some() {
        run = run.binary();
    }
    let stopped = if attempts < Integer::from(1u64) || !(watchdog.is_finite() && watchdog > 0.0) {
        Err(Stop::Refused {
            code: REJECTED,
            reason: Text::from(BOUNDS),
        })
    } else if doc_test(&test) {
        Err(Stop::Refused {
            code: REJECTED,
            reason: text!(
                test.repr(),
                " is a doc-test ID; doc tests have no executable to repeat"
            ),
        })
    } else if lane.to_str().is_none() {
        Err(Stop::Fault(text!(
            "the lane ",
            lane.repr(),
            " is no UTF-8 text"
        )))
    } else {
        steps(&mut run, process, &attempts, watchdog)
    };
    let fault = unstopped(&stopped);
    let (code, message) = match stopped {
        Ok(()) => (
            NOT_REPRODUCED,
            text!("not reproduced in ", &attempts, " attempts"),
        ),
        Err(Stop::Refused { code, reason }) => (code, text!(result(code), ": ", reason)),
        Err(Stop::Fault(words)) => (REJECTED, text!(rejected(), words)),
    };
    ending(&mut run, process, (code, fault), &message, out, err)
}

/// `steps` runs `open`, `resolve`, `build`, `select` and then the attempts from 1 to `attempts`, each
/// behind a read of the signal record, and stops at the first step that refuses.
fn steps(
    run: &mut Run<'_>,
    process: &Process<'_>,
    attempts: &Integer,
    watchdog: f64,
) -> Result<(), Stop> {
    let checked = || {
        process
            .interrupt
            .recorded()
            .map_or(Ok(()), |signal| Err(Stop::interrupted(signal)))
    };
    checked()?;
    if let Some(refusal) = (process.below)() {
        return Err(Stop::refused(REJECTED, refusal));
    }
    checked()?;
    let host = (process.host)().map_err(Stop::Fault)?;
    run.open(&(process.fallback)(), host)?;
    checked()?;
    run.resolve()?;
    checked()?;
    let executable = build(run)?;
    let started = |run: &mut Run<'_>| {
        checked()?;
        let ignored = select(run, &executable)?;
        let mut number: usize = 1;
        while Integer::from(number) <= *attempts {
            checked()?;
            attempt(run, &executable, number, ignored, watchdog)?;
            number = number
                .checked_add(1)
                .ok_or_else(|| Stop::Fault(text!("the count of attempts passes ", usize::MAX)))?;
        }
        checked()
    };
    match started(run) {
        ended @ Err(Stop::Fault(_))
        | ended @ Err(Stop::Refused {
            code: INTERRUPTED, ..
        }) => ended,
        ended => unchanged(run, &executable).and(ended),
    }
}

/// `ending` reads the signal record after `quiet` returns. It passes [`REJECTED`] to [`finish`] if
/// `quiet` fails; if `quiet` succeeds, a recorded signal overrides the supplied code and message
/// only when `code != INTERRUPTED` and `fault` is false, so a group-stop fault keeps its code 2 and
/// the stop's words.
fn ending(
    run: &mut Run<'_>,
    process: &Process<'_>,
    (code, fault): (i32, bool),
    message: &Text,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let (code, message) = match ((process.quiet)(), process.interrupt.recorded()) {
        (Err(error), _) => (
            REJECTED,
            text!(
                rejected(),
                "the handled signals cannot be ignored: ",
                error.to_string()
            ),
        ),
        (Ok(()), Some(signal)) if code != INTERRUPTED && !fault => (
            INTERRUPTED,
            text!(result(INTERRUPTED), ": interrupted by signal ", signal),
        ),
        (Ok(()), _) => (code, message.clone()),
    };
    let exit = finish(run, code, &message, out, err);
    u8::try_from(exit).unwrap_or(STREAM_FAILED as u8)
}

fn result(code: i32) -> &'static str {
    usize::try_from(code)
        .ok()
        .and_then(|at| RESULTS.get(at))
        .expect("a step refuses with a code of the results")
}

/// `registry_key` writes one JSON object and a line feed to `out`: `target`, the registry's name of
/// the run's target; `id`, the test; and `reported`, each exit of
/// a reported result as a decimal text beside that result's opening words. It returns 0, or
/// [`STREAM_FAILED`] where the write or the flush fails.
fn registry_key(target: Text, test: Text, out: &mut dyn Write) -> u8 {
    let mut reported = Object::new();
    for (code, words) in (0..).zip(RESULTS) {
        if runner::reported(code, &Text::from(words)) {
            reported.insert(code.to_string(), Value::String(Text::from(words)));
        }
    }
    let mut key = Object::new();
    key.insert("target", Value::String(target));
    key.insert("id", Value::String(test));
    key.insert("reported", Value::Object(reported));
    written(out, &json::dump(&Value::Object(key))).map_or(STREAM_FAILED as u8, |()| 0)
}

/// `doc_test` searches the ID with each surrogate read as U+FFFD, a non-digit that `.` matches.
fn doc_test(test: &Text) -> bool {
    let spelled: String = test
        .code_points()
        .map(|code| char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    DOC_TEST.is_match(&spelled)
}

fn float_check(value: &Text) -> Result<(), String> {
    float(value)
        .map(drop)
        .ok_or_else(|| format!("invalid float value: {}", value.repr()))
}

/// `float` reads `value` as Python's `float` reads a text: a non-ASCII white space code point as a
/// space and a decimal digit of Unicode 13.0 as its ASCII digit, each `_` only between two digits,
/// ASCII white space around the number, and then the decimal, `inf`, `infinity` and `nan` forms with
/// an optional sign.
fn float(value: &Text) -> Option<f64> {
    let mut spelled = String::with_capacity(value.len());
    for code in value.code_points() {
        let c = char::from_u32(code)?;
        if c.is_ascii() {
            spelled.push(c);
        } else if python::int_space(code) {
            spelled.push(' ');
        } else {
            spelled.push(char::from_digit(python::digit_value(c)?, 10)?);
        }
    }
    if spelled.contains('_') {
        spelled = underscored(&spelled)?;
    }
    spelled
        .trim_matches(|c| matches!(c, ' ' | '\t'..='\r'))
        .parse()
        .ok()
}

/// `underscored` drops each `_` of `spelled` that stands between two ASCII digits, and refuses the
/// text where any other `_` stands.
fn underscored(spelled: &str) -> Option<String> {
    let mut kept = String::with_capacity(spelled.len());
    let mut previous = None;
    for c in spelled.chars() {
        if c == '_' {
            if !previous.is_some_and(|before: char| before.is_ascii_digit()) {
                return None;
            }
        } else {
            if previous == Some('_') && !c.is_ascii_digit() {
                return None;
            }
            kept.push(c);
        }
        previous = Some(c);
    }
    (previous != Some('_')).then_some(kept)
}

#[cfg(test)]
#[path = "command_tests.rs"]
mod tests;
