use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

use super::*;
use crate::fixtures::tests::script;
use crate::json::parse_unique;
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{array, object, text, texts};
use crate::quint_check::dispatch::Module;
use crate::quint_check::{CaseFields, Family, InputTexts, Refusal, Traces, recorded_tests};
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("command_recorded.json");
const SCRIPT: &[u8] = include_bytes!("../../../../quint/check.py");
const MODEL: &str = "made.qnt";

static ROWS: LazyLock<Vec<Value>> = LazyLock::new(|| {
    recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(SCRIPT), "rows").unwrap()
});
static RANDOM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("kestrike-quint-[a-z0-9_]{8}").unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""date": "(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d{6})?\+00:00)""#).unwrap()
});

static MADE_MODULE: Module = Module {
    witness_model: Some(MODEL),
    cases: listed,
};
static MADE: Family = Family {
    constants: &[],
    module: &MADE_MODULE,
    inputs: no_inputs,
    argv: no_argv,
    binds_traces: Traces::None,
};
static MADE_DISPATCH: Dispatch = Dispatch(&[("burst", &MADE)]);

fn listed(model: Option<&str>) -> Result<Vec<Case>, Refusal> {
    model
        .unwrap_or_default()
        .lines()
        .map(|name| {
            let mut fields = CaseFields::new(name);
            fields.family = "burst".into();
            fields.command = super::super::Command::Typecheck;
            Case::try_from(fields)
        })
        .collect()
}

fn no_inputs(case: &Case, _: &Path) -> Result<InputTexts, Refusal> {
    Err(Refusal(format!(
        "{}: a made case has no inputs",
        case.fields().name
    )))
}

fn no_argv(
    case: &Case,
    _: &OsStr,
    _: &Path,
    _: Option<u16>,
    _: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    Err(Refusal(format!(
        "{}: a made case has no argv",
        case.fields().name
    )))
}

fn row(name: &str) -> &'static Value {
    ROWS.iter()
        .find(|row| text(member(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

fn member<'v>(row: &'v Value, key: &str) -> &'v Value {
    object(row)
        .get(key)
        .unwrap_or_else(|| panic!("the row holds {key}"))
}

/// One run of [`command`] under a row's arguments, environment, stand-ins and made ends, in a scratch
/// directory laid out as the recorder laid out its own.
struct Ran {
    exit: u8,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    scratch: Scratch,
    top: Scratch,
}

fn scratch_text(scratch: &Scratch) -> &str {
    scratch.0.to_str().expect("the scratch path is UTF-8")
}

fn made_run<'r>(
    ends: &'r Object,
    model: &'r str,
) -> impl FnMut(&LoadedCases<'_>, &Case, &Path, &Path, &OsStr, &Integer) -> End + 'r {
    move |loaded, case, source, output, quint, workers| {
        assert_eq!(loaded.model("burst"), Some(model));
        let name = case.fields().name.as_str();
        let end = array(ends.get(name).expect("the row names the case's end"));
        match text(&end[0]) {
            kind @ ("passed" | "blocked") => {
                if kind == "blocked" {
                    fs::create_dir(output.join("results.json")).unwrap();
                }
                let mut record = Object::new();
                record.insert("case", Value::String(Text::from(name)));
                for (key, path) in [("source", source), ("output", output)] {
                    record.insert(key, Value::String(Text::from_os(path.as_os_str())));
                }
                record.insert("quint", Value::String(Text::from_os(quint)));
                record.insert("workers", Value::Integer(workers.clone()));
                End::Passed(Value::Object(record))
            }
            "incomplete" => End::Incomplete(text(&end[1]).into()),
            "stopped" => {
                let Value::Integer(code) = &end[1] else {
                    panic!("a stopped end holds its code")
                };
                End::Stopped(code.to_string().parse().unwrap())
            }
            "failed" => End::Failed(text(&end[1]).into()),
            other => panic!("unknown end {other}"),
        }
    }
}

fn private_dir(path: &Path) {
    fs::DirBuilder::new().mode(0o700).create(path).unwrap();
}

fn laid_out(row: &Value) -> (Scratch, Scratch, String) {
    let scratch = Scratch::new("quint-command");
    let top = Scratch::new("quint-command-top");
    private_dir(&scratch.0.join("bin"));
    for (path, standin) in object(member(row, "standins")).iter() {
        let standin = text(standin).replace("{scratch}", scratch_text(&scratch));
        script(&scratch.0.join(path.to_str().unwrap()), &standin);
    }
    for (path, entry) in object(member(row, "entries")).iter() {
        let path = scratch.0.join(path.to_str().unwrap());
        match entry {
            Value::Null => private_dir(&path),
            entry => fs::write(&path, text(entry)).unwrap(),
        }
    }
    private_dir(&top.0.join("quint"));
    let mut model = String::new();
    if let Value::Array(names) = member(row, "cases") {
        for name in names {
            model.push_str(text(name));
            model.push('\n');
        }
        fs::write(top.0.join("quint").join(MODEL), &model).unwrap();
    }
    (scratch, top, model)
}

fn environ_of(row: &Value, scratch: &Scratch) -> Environ {
    let at = |value: &str| OsString::from(value.replace("{scratch}", scratch_text(scratch)));
    let mut environ = vec![
        (
            OsString::from("PATH"),
            OsString::from(scratch.0.join("bin")),
        ),
        (OsString::from("LC_ALL"), OsString::from("en_US.UTF-8")),
    ];
    for (name, value) in object(member(row, "environment")).iter() {
        environ.push((name.to_os().unwrap(), at(text(value))));
    }
    environ
}

fn ran_with(
    row: &Value,
    bound: Duration,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> (u8, Scratch, Scratch) {
    let (scratch, top, model) = laid_out(row);
    let args: Vec<OsString> = texts(member(row, "args"))
        .iter()
        .map(|arg| OsString::from(arg.replace("{scratch}", scratch_text(&scratch))))
        .collect();
    let environ = environ_of(row, &scratch);
    let setting = Setting {
        dispatch: &MADE_DISPATCH,
        environ: &environ,
        bound,
    };
    let ends = object(member(row, "ends"));
    let mut run = made_run(ends, &model);
    let exit = command(&setting, &top.0, &args, &mut run, out, err);
    (exit, scratch, top)
}

fn ran_within(row: &Value, bound: Duration) -> Ran {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let (exit, scratch, top) = ran_with(row, bound, &mut stdout, &mut stderr);
    Ran {
        exit,
        stdout,
        stderr,
        scratch,
        top,
    }
}

fn masked(ran: &Ran, bytes: &[u8]) -> String {
    let source = paths::resolve(&ran.top.0.join("quint")).unwrap();
    let written = String::from_utf8(bytes.to_vec()).expect("the entry writes UTF-8");
    let written = written
        .replace(scratch_text(&ran.scratch), "{scratch}")
        .replace(source.to_str().unwrap(), "{source}");
    RANDOM
        .replace_all(&written, "kestrike-quint-{random}")
        .into_owned()
}

fn tree(ran: &Ran) -> Vec<String> {
    let mut listed = Vec::new();
    let mut pending = vec![ran.scratch.0.clone()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(&ran.scratch.0).unwrap().to_str().unwrap();
            let relative = RANDOM.replace_all(relative, "kestrike-quint-{random}");
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                listed.push(format!("{relative}/"));
                pending.push(path);
            } else {
                listed.push(relative.into_owned());
            }
        }
    }
    listed.sort();
    listed
}

fn usage() -> &'static str {
    HELP.split_once("\n\n").unwrap().0
}

fn line(name: &str) -> &'static str {
    match name {
        "an-unreadable-model" | "an-unreadable-model-ahead-of-an-unknown-case" => {
            "{source}/made.qnt: No such file or directory (os error 2)"
        }
        "an-output-directory-that-exists" | "an-output-that-is-a-file" => {
            "{scratch}/out: File exists (os error 17)"
        }
        "an-empty-output" => ".: File exists (os error 17)",
        "quint-version-exits-3" => "{scratch}/quint --version returned exit status 3",
        "quint-version-ends-by-a-signal" => "{scratch}/quint --version returned exit status -15",
        "a-quint-path-that-names-nothing" => {
            "{scratch}/absent --version did not start: No such file or directory (os error 2)"
        }
        "no-java-on-the-path" => {
            "java -version did not start: No such file or directory (os error 2)"
        }
        "java-exits-1" => "java -version returned exit status 1",
        "no-git-on-the-path" => {
            "git -C {source} rev-parse HEAD did not start: No such file or directory (os error 2)"
        }
        "quint-version-that-is-no-utf-8" => {
            "the output of {scratch}/quint --version is no UTF-8: invalid utf-8 sequence of 1 bytes \
             from index 0"
        }
        "letters-outside-ascii-in-the-record" => "b: the log names no outcome \u{fc}ber",
        "a-failed-case-behind-a-passed-one" => "b: the log names no outcome",
        "a-results-file-that-cannot-be-written" => {
            "{scratch}/out/results.json: Is a directory (os error 21)"
        }
        other => panic!("no line for the row {other}"),
    }
}

fn holds(name: &str) -> Ran {
    let row = row(name);
    let differs = texts(member(row, "differs"));
    let differs = |kind: &str| differs.iter().any(|named| named == kind);
    let before = isoformat(SystemTime::now()).ok().unwrap();
    let ran = ran_within(row, START_BOUND);
    let after = isoformat(SystemTime::now()).ok().unwrap();
    let Value::Integer(exit) = member(row, "exit") else {
        panic!("{name}: the row records an exit")
    };
    assert_eq!(ran.exit.to_string(), exit.to_string(), "{name}: the exit");
    let stdout = masked(&ran, &ran.stdout);
    if differs("help") {
        assert_eq!(stdout, HELP, "{name}: the help");
    } else {
        assert_eq!(
            stdout,
            text(member(row, "stdout")),
            "{name}: standard output"
        );
    }
    let recorded = text(member(row, "stderr"));
    let stderr = masked(&ran, &ran.stderr);
    if differs("usage") {
        let (_, words) = recorded.rsplit_once("check.py: error: ").unwrap();
        let expected = format!("{}\n{TOOL}: error: {words}", usage());
        assert_eq!(stderr, expected, "{name}: the usage fault");
    } else if differs("traceback") {
        let at = recorded
            .find("Traceback (most recent call last):\n")
            .unwrap();
        let expected = format!("{}{TOOL}: {}\n", &recorded[..at], line(name));
        assert_eq!(
            stderr, expected,
            "{name}: the line in place of the traceback"
        );
    } else {
        assert_eq!(stderr, recorded, "{name}: standard error");
    }
    assert_eq!(
        tree(&ran),
        texts(member(row, "tree")),
        "{name}: the scratch listing"
    );
    let output = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Evidence: "))
        .map(str::to_owned);
    let recorded_output = match member(row, "output") {
        Value::Null => None,
        output => Some(text(output).to_owned()),
    };
    assert_eq!(output, recorded_output, "{name}: the output directory");
    let made = ran.stdout.split(|&byte| byte == b'\n').find_map(|line| {
        line.strip_prefix(b"Evidence: ")
            .map(|path| PathBuf::from(OsStr::from_bytes(path)))
    });
    if let Value::String(mode) = member(row, "mode") {
        let made = made.as_ref().unwrap();
        let found = fs::metadata(made).unwrap().permissions().mode() & 0o7777;
        assert_eq!(
            format!("{found:#o}"),
            mode.to_str().unwrap(),
            "{name}: the mode"
        );
    }
    let results = made
        .map(|made| made.join("results.json"))
        .filter(|path| path.is_file())
        .map(|path| fs::read(path).unwrap());
    let results = results.map(|bytes| {
        let written = String::from_utf8(bytes).unwrap();
        let captures = DATE.captures(&written).expect("the record holds a date");
        let date = &captures[1];
        assert!(
            before[..19] <= date[..19] && date[..19] <= after[..19],
            "{name}: the date {date} is a reading between {before} and {after}"
        );
        let undated = DATE.replace(&written, r#""date": "{date}""#).into_owned();
        masked(&ran, undated.as_bytes())
    });
    let recorded_results = match member(row, "results") {
        Value::Null => None,
        results => Some(text(results).to_owned()),
    };
    if differs("java-streams") {
        let results = results.unwrap();
        let swapped = results.replace(r#""runtime": "out\nerr\n""#, r#""runtime": "err\nout\n""#);
        assert_ne!(
            swapped, results,
            "{name}: the runtime holds standard output first"
        );
        assert_eq!(Some(swapped), recorded_results, "{name}: results.json");
    } else {
        assert_eq!(results, recorded_results, "{name}: results.json");
    }
    ran
}

fn hold_each(names: &[&str]) {
    for name in names {
        holds(name);
    }
}

#[test]
fn the_head_names_the_runner_and_each_file_it_loads() {
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    assert!(
        blobs
            .iter()
            .any(|(path, _)| path == "quint/tenure_check.py")
    );
    assert!(blobs.iter().all(|(path, _)| path != "quint/check.py"));
    let Value::Object(document) = parse_unique(DOCUMENT).unwrap() else {
        panic!("the document is an object")
    };
    let head = object(document.get("recorded").unwrap());
    assert_eq!(text(head.get("python").unwrap()), "3.9.25");
    assert_eq!(text(head.get("locale").unwrap()), "en_US.UTF-8");
}

#[test]
fn a_runner_of_another_blob_refuses_the_rows() {
    let mut edited = SCRIPT.to_vec();
    edited.push(b'\n');
    let refused = recorded_tests::rows(DOCUMENT, &blob_id::<sha1::Sha1>(&edited), "rows");
    assert!(refused.unwrap_err().starts_with("recorded.blob is "));
}

const OPTION_TABLE: &[&str] = &[
    "prefixes-and-attached-values",
    "the-last-of-a-repeated-option",
    "workers-in-other-digits-and-spaces",
    "help",
    "help-ahead-of-a-fault",
];

#[test]
fn the_option_table_reads_prefixes_attached_values_repeats_and_help() {
    hold_each(OPTION_TABLE);
}

const USAGE_FAULTS: &[&str] = &[
    "the-quint-option-is-required",
    "the-quint-option-takes-a-value",
    "the-workers-option-takes-a-value",
    "workers-that-int-refuses",
    "workers-written-as-a-fraction",
    "unrecognized-arguments",
    "a-fault-ahead-of-help",
];

#[test]
fn each_usage_fault_is_the_parser_s_words_with_exit_2_and_nothing_made() {
    hold_each(USAGE_FAULTS);
}

const REFUSALS: &[&str] = &[
    "negative-workers",
    "zero-workers",
    "zero-workers-ahead-of-an-unknown-case",
    "unknown-cases",
    "an-unreadable-model",
    "an-unreadable-model-ahead-of-an-unknown-case",
];

#[test]
fn the_workers_refusal_stands_ahead_of_the_cases_and_the_unknown_cases_behind_them() {
    hold_each(REFUSALS);
}

const SELECTION: &[&str] = &[
    "the-selection-keeps-the-cases-order",
    "no-case-option-selects-every-case",
    "no-cases",
];

#[test]
fn the_selection_keeps_the_cases_order_and_runs_a_name_once() {
    hold_each(SELECTION);
}

const EXISTING_OUTPUT: &[&str] = &[
    "an-output-directory-that-exists",
    "an-output-that-is-a-file",
    "an-empty-output",
];

#[test]
fn an_output_that_exists_ends_with_exit_1_and_stays_as_it_was() {
    hold_each(EXISTING_OUTPUT);
}

const SCRATCH_ROOTS: &[&str] = &["the-output-under-tmpdir", "the-first-usable-root"];

#[test]
fn the_output_is_made_with_mode_0700_under_the_first_usable_root() {
    hold_each(SCRATCH_ROOTS);
}

const FAILED_STARTS: &[&str] = &[
    "quint-version-exits-3",
    "quint-version-ends-by-a-signal",
    "a-quint-path-that-names-nothing",
    "no-java-on-the-path",
    "java-exits-1",
    "no-git-on-the-path",
    "quint-version-that-is-no-utf-8",
];

#[test]
fn a_failed_start_ends_with_exit_1_and_no_record() {
    hold_each(FAILED_STARTS);
}

const STREAMS: &[&str] = &[
    "quint-version-writes-standard-error",
    "java-writes-standard-output-then-standard-error",
    "java-writes-standard-error-then-standard-output",
    "git-reads-the-source",
    "carriage-returns-read-as-line-feeds",
];

#[test]
fn the_starts_streams_reach_the_record_and_standard_error() {
    hold_each(STREAMS);
}

const FAILING_GIT: &[&str] = &["a-failing-git"];

#[test]
fn a_failing_git_leaves_the_revision_empty() {
    hold_each(FAILING_GIT);
}

const ESCAPES: &[&str] = &["letters-outside-ascii-in-the-record"];

#[test]
fn the_record_escapes_each_letter_outside_ascii() {
    hold_each(ESCAPES);
}

const ENDS: &[&str] = &[
    "an-incomplete-case-behind-a-passed-one",
    "an-interrupted-case",
    "a-failed-case-behind-a-passed-one",
    "a-results-file-that-cannot-be-written",
];

#[test]
fn each_end_of_a_case_gives_its_exit_and_its_record() {
    hold_each(ENDS);
}

const STOPPED: &[&str] = &["a-stopped-run-records-the-case-it-was-running"];
const RUNS: &[&str] = &[
    "the-record-names-a-host-run",
    "the-record-names-a-github-run",
    "the-record-names-no-run",
];

fn record(ran: &Ran) -> Object {
    let output = ran
        .stdout
        .split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Evidence: "))
        .expect("the entry names its output");
    let path = Path::new(OsStr::from_bytes(output)).join("results.json");
    let Value::Object(record) = parse_unique(&fs::read_to_string(path).unwrap()).unwrap() else {
        panic!("results.json holds an object")
    };
    record
}

/// When a signal stops the runner during `typecheck`, the run exits 143 and records `typecheck` in
/// `failure.case`, with `complete` false and `results` empty.
#[test]
fn a_stopped_run_records_the_case_it_was_running() {
    let ran = holds(STOPPED[0]);
    assert_eq!(ran.exit, 143);
    let record = record(&ran);
    assert_eq!(record.get("complete"), Some(&Value::Bool(false)));
    assert_eq!(record.get("results"), Some(&Value::Array(Vec::new())));
    let failure = object(record.get("failure").unwrap());
    assert_eq!(text(failure.get("case").unwrap()), "typecheck");
    assert_eq!(
        text(failure.get("reason").unwrap()),
        "typecheck: the runner stopped on a signal (exit 143)"
    );
}

/// The record holds the two CI variables under `ci` and the host variable under `host`, each null
/// where the environment leaves it unset.
#[test]
fn the_runner_records_the_run_its_environment_names() {
    let null = Value::Null;
    let named = |value: &str| Value::String(Text::from(value));
    let expected = [
        [
            null.clone(),
            null.clone(),
            named("host-20261204T112307Z-9f2c61ab"),
        ],
        [named("42"), named("3"), null.clone()],
        [null.clone(), null.clone(), null.clone()],
    ];
    for (name, [id, attempt, host]) in RUNS.iter().zip(expected) {
        let record = record(&holds(name));
        let ci = object(record.get("ci").unwrap());
        assert_eq!(ci.get("GITHUB_RUN_ID"), Some(&id), "{name}");
        assert_eq!(ci.get("GITHUB_RUN_ATTEMPT"), Some(&attempt), "{name}");
        let held = object(record.get("host").unwrap());
        assert_eq!(held.get("QUINT_HOST_RUN"), Some(&host), "{name}");
        assert_eq!((ci.len(), held.len()), (2, 1), "{name}");
    }
}

#[test]
fn every_recorded_row_is_held_by_a_case() {
    let held: Vec<&str> = [
        OPTION_TABLE,
        USAGE_FAULTS,
        REFUSALS,
        SELECTION,
        EXISTING_OUTPUT,
        SCRATCH_ROOTS,
        FAILED_STARTS,
        STREAMS,
        FAILING_GIT,
        ESCAPES,
        ENDS,
        STOPPED,
        RUNS,
    ]
    .concat();
    let recorded: Vec<&str> = ROWS.iter().map(|row| text(member(row, "name"))).collect();
    let mut sorted = held.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), held.len(), "no row is held twice");
    let mut rows = recorded.clone();
    rows.sort_unstable();
    assert_eq!(sorted, rows);
}

#[test]
fn the_date_is_the_clock_s_utc_reading_with_its_microseconds_floored() {
    let at = |seconds: u64, nanos: u32| UNIX_EPOCH + Duration::new(seconds, nanos);
    let stamps = [
        (UNIX_EPOCH, "1970-01-01T00:00:00+00:00"),
        (at(0, 999), "1970-01-01T00:00:00+00:00"),
        (
            at(1_796_000_000, 120_999),
            "2026-11-30T00:53:20.000120+00:00",
        ),
        (
            at(1_835_395_199, 999_999_000),
            "2028-02-28T23:59:59.999999+00:00",
        ),
        (at(1_835_438_400, 0), "2028-02-29T12:00:00+00:00"),
        (
            UNIX_EPOCH - Duration::from_millis(1500),
            "1969-12-31T23:59:58.500000+00:00",
        ),
    ];
    for (time, stamp) in stamps {
        assert_eq!(isoformat(time).ok().unwrap(), stamp);
    }
}

fn with_standin(path: &str, standin: &str) -> Value {
    let mut row = row("the-record-names-no-run").clone();
    let Value::Object(fields) = &mut row else {
        panic!("a row is an object")
    };
    let Some(Value::Object(standins)) = fields.get_mut("standins") else {
        panic!("a row holds its stand-ins")
    };
    standins.insert(path, Value::String(Text::from(standin)));
    row
}

fn sleeper(path: &str, seconds: u32) -> Value {
    let sleep = format!("echo $$ > {{scratch}}/started; exec /bin/sleep {seconds}");
    let standin = match path {
        "rev-parse" | "status" => {
            format!("#!/bin/sh\ncase \"$3\" in\n{path}) {sleep} ;;\nesac\necho 0\n")
        }
        _ => format!("#!/bin/sh\n{sleep}\n"),
    };
    let file = match path {
        "quint" => "quint",
        "java" => "bin/java",
        _ => "bin/git",
    };
    with_standin(file, &standin)
}

#[test]
fn a_start_past_the_bound_is_killed_and_reaped_and_leaves_no_record() {
    let bound = Duration::from_secs(1);
    for (start, program) in [
        ("quint", "{scratch}/quint"),
        ("java", "java"),
        ("rev-parse", "git"),
        ("status", "git"),
    ] {
        let began = Instant::now();
        let ran = ran_within(&sleeper(start, 30), bound);
        assert!(
            began.elapsed() < Duration::from_secs(20),
            "{start}: the bound ends the wait"
        );
        assert_eq!(ran.exit, 1, "{start}");
        let line = format!("{TOOL}: {program} did not end within 1 seconds\n");
        assert_eq!(masked(&ran, &ran.stderr), line, "{start}");
        let output = ran.scratch.0.join("out");
        assert_eq!(
            fs::read_dir(&output).unwrap().count(),
            0,
            "{start}: no results.json"
        );
        let pid = fs::read_to_string(ran.scratch.0.join("started")).unwrap();
        let stat = fs::read_to_string(format!("/proc/{}/stat", pid.trim()));
        assert!(
            stat.is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
            "{start}: the killed child is reaped"
        );
        let control = ran_within(&sleeper(start, 0), bound);
        assert_eq!(control.exit, 0, "{start}: the control arm");
        assert!(
            control.scratch.0.join("out/results.json").is_file(),
            "{start}"
        );
    }
}

struct Watched<'p> {
    marker: &'p Path,
    saw: Vec<bool>,
    bytes: Vec<u8>,
}

impl Write for Watched<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.saw.push(self.marker.exists());
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Fault {
    Error,
    Short,
}

struct Refusing {
    from: &'static [u8],
    fault: Fault,
    bytes: Vec<u8>,
}

impl Write for Refusing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !bytes.starts_with(self.from) {
            self.bytes.extend_from_slice(bytes);
            return Ok(bytes.len());
        }
        match self.fault {
            Fault::Error => Err(io::Error::other("the stream is closed")),
            Fault::Short => Ok(0),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn marking(marks: &Scratch) -> (Value, PathBuf) {
    let marker = marks.0.join("started");
    let standin = format!(
        "#!/bin/sh\necho started > {}\necho 0.33.0\n",
        marker.display()
    );
    (with_standin("quint", &standin), marker)
}

#[test]
fn the_evidence_line_stands_first_and_is_written_ahead_of_every_start() {
    let marks = Scratch::new("quint-command-marks");
    let (marked, marker) = marking(&marks);
    let mut out = Watched {
        marker: &marker,
        saw: Vec::new(),
        bytes: Vec::new(),
    };
    let (exit, scratch, _top) = ran_with(&marked, START_BOUND, &mut out, &mut Vec::new());
    assert_eq!(exit, 0);
    let line = format!("Evidence: {}/out\n", scratch_text(&scratch));
    assert!(out.bytes.starts_with(line.as_bytes()));
    assert_eq!(
        out.saw.first(),
        Some(&false),
        "no start ran ahead of the line"
    );
    assert!(marker.exists(), "the stand-in marks its start");
}

#[test]
fn a_failed_or_short_write_of_a_stream_ends_with_120() {
    for fault in [Fault::Error, Fault::Short] {
        let marks = Scratch::new("quint-command-marks");
        let (marked, marker) = marking(&marks);
        let mut out = Refusing {
            from: b"Evidence: ",
            fault,
            bytes: Vec::new(),
        };
        let mut err = Vec::new();
        let (exit, _scratch, _top) = ran_with(&marked, START_BOUND, &mut out, &mut err);
        assert_eq!((exit, err.len()), (STREAM_FAILED, 0));
        assert!(!marker.exists(), "a failed evidence line starts nothing");
        let (exit, _scratch, _top) = ran_with(&marked, START_BOUND, &mut Vec::new(), &mut err);
        assert_eq!(exit, 0, "the control arm");
        assert!(
            marker.exists(),
            "the control arm's stand-in marks its start"
        );

        let mut out = Refusing {
            from: b"All ",
            fault,
            bytes: Vec::new(),
        };
        let (exit, scratch, _top) = ran_with(&marked, START_BOUND, &mut out, &mut Vec::new());
        assert_eq!(exit, STREAM_FAILED);
        assert!(scratch.0.join("out/results.json").is_file());

        let mut out = Refusing {
            from: b"usage: ",
            fault,
            bytes: Vec::new(),
        };
        let help = row("help");
        let (exit, _scratch, _top) = ran_with(help, START_BOUND, &mut out, &mut Vec::new());
        assert_eq!(exit, STREAM_FAILED);
        let mut err = Refusing {
            from: b"usage: ",
            fault,
            bytes: Vec::new(),
        };
        let fault_row = row("the-quint-option-is-required");
        let (exit, _scratch, _top) = ran_with(fault_row, START_BOUND, &mut Vec::new(), &mut err);
        assert_eq!(exit, STREAM_FAILED);
        let mut err = Refusing {
            from: b"quint-check: ",
            fault,
            bytes: Vec::new(),
        };
        let failed = row("java-exits-1");
        let (exit, _scratch, _top) = ran_with(failed, START_BOUND, &mut Vec::new(), &mut err);
        assert_eq!(exit, STREAM_FAILED);
    }
}
