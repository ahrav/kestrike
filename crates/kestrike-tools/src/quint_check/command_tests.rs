use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ffi::{CString, OsString};
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

use super::*;
use crate::fixtures::tests::script;
use crate::json::parse_unique;
use crate::measurement_frame::test_support::{Opens, counts, shell_word};
use crate::paths::tests::Scratch;
use crate::process::Held;
use crate::quint_check::case_tests::{array, object, text, texts};
use crate::quint_check::dispatch::{Module, WitnessModel};
use crate::quint_check::{CaseFields, Family, InputTexts, Refusal, Traces, recorded_tests};

const DOCUMENT: &str = include_str!("command_recorded.json");
const MODEL: &str = "made.qnt";
const USAGE: &str =
    "usage: quint-check [-h] --quint QUINT [--workers WORKERS] [--case SELECTED] [--output OUTPUT]";
const HELP_TEXT: &str = concat!(
    "usage: quint-check [-h] --quint QUINT [--workers WORKERS] [--case SELECTED] [--output OUTPUT]\n\n",
    "Run the Quint runner's cases and record their results in results.json.\n\n",
    "optional arguments:\n",
    "  -h, --help         show this help message and exit\n",
    "  --quint QUINT      the pinned quint executable\n",
    "  --workers WORKERS\n",
    "  --case SELECTED\n",
    "  --output OUTPUT    A new directory for inputs, logs, and results\n",
);
/// Every row run uses `READING` as `now`: seconds since `UNIX_EPOCH` and subsecond nanoseconds, in
/// that order.
const READING: (u64, u32) = (1_796_000_000, 120_999);

fn reading() -> SystemTime {
    UNIX_EPOCH + Duration::new(READING.0, READING.1)
}

static ROWS: LazyLock<Vec<Value>> =
    LazyLock::new(|| recorded_tests::rows(DOCUMENT, "rows").unwrap());
static RANDOM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("kestrike-quint-[a-z0-9_]{8}").unwrap());
static DATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""date": "(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d{6})?\+00:00)""#).unwrap()
});

static MADE_MODULE: Module = Module {
    witness_model: Some(WitnessModel {
        file: MODEL,
        bare_names: true,
    }),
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
    calls: Vec<String>,
    scratch: Scratch,
    top: Scratch,
}

fn scratch_text(scratch: &Scratch) -> &str {
    scratch.0.to_str().expect("the scratch path is UTF-8")
}

fn made_run<'r>(
    ends: &'r Object,
    model: &'r str,
    calls: &'r RefCell<Vec<String>>,
) -> impl FnMut(&LoadedCases<'_>, &Case, &Path, &Path, &OsStr, &Integer) -> End + 'r {
    move |loaded, case, source, output, quint, workers| {
        assert_eq!(loaded.model("burst"), Some(model));
        let name = case.fields().name.as_str();
        calls.borrow_mut().push(name.to_owned());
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

/// Each row's Git stand-in expects `git -C <source> rev-parse HEAD` and
/// `git -C <source> status --porcelain --untracked-files=no`. `head_read` gives each stand-in a
/// prologue that logs the tool's Git arguments to `words` and passes on the arguments the
/// stand-in expects.
fn head_read(standin: &str, words: &Path) -> String {
    let body = standin
        .strip_prefix("#!/bin/sh\n")
        .expect("a stand-in is a script of /bin/sh");
    let read = HEAD_READ.replace("{words}", &shell_word(words));
    format!("#!/bin/sh\n{read}\n{body}")
}

const HEAD_READ: &str = concat!(
    "if [ \"$#\" -eq 6 ] && [ \"$1 $3 $4 $5 $6\" = \"-C show-ref --verify --hash HEAD\" ]; then ",
    "printf '%s\\n' \"$*\" >> {words}; set -- -C \"$2/quint\" rev-parse HEAD; ",
    "elif [ \"$#\" -eq 5 ] && [ \"$1 $3 $4 $5\" = \"-C status --porcelain --untracked-files=no\" ]; ",
    "then printf '%s\\n' \"$*\" >> {words}; set -- -C \"$2/quint\" \"$3\" \"$4\" \"$5\"; fi",
);

const GIT_WORDS: &str = "git-words";

fn git_reads(top: &Path) -> [String; 2] {
    let top = paths::resolve(top).unwrap();
    [
        format!("-C {} show-ref --verify --hash HEAD\n", top.display()),
        format!(
            "-C {} status --porcelain --untracked-files=no\n",
            top.display()
        ),
    ]
}

fn private_dir(path: &Path) {
    fs::DirBuilder::new().mode(0o700).create(path).unwrap();
}

/// `placed` writes only after [`paths::plain`] accepts every `standins` and `entries` key of `row`.
///
/// # Errors
///
/// `placed` reports the first key that [`paths::plain`] rejects, checking `standins` before
/// `entries`. `scratch` is unchanged.
fn placed(scratch: &Path, words: &Path, row: &Value) -> Result<(), String> {
    let standins = object(member(row, "standins"));
    let entries = object(member(row, "entries"));
    for (kind, keys) in [("stand-in", standins), ("entry", entries)] {
        for (key, _) in keys.iter() {
            paths::plain(Path::new(key.to_str().unwrap()))
                .map_err(|outside| format!("{kind} key {outside}"))?;
        }
    }
    private_dir(&scratch.join("bin"));
    for (path, standin) in standins.iter() {
        let standin = text(standin).replace("{scratch}", &shell_word(scratch));
        script(
            &scratch.join(path.to_str().unwrap()),
            &head_read(&standin, words),
        );
    }
    for (path, entry) in entries.iter() {
        let path = scratch.join(path.to_str().unwrap());
        match entry {
            Value::Null => private_dir(&path),
            entry => fs::write(&path, text(entry)).unwrap(),
        }
    }
    Ok(())
}

const PINS: &str =
    "{\"quint\": {\"version\": \"0.33.0\"}, \"java\": {\"version\": \"21.0.12.1\"}}\n";

fn registry(top: &Path) {
    let directory = top.join("verification/quint");
    fs::create_dir_all(&directory).unwrap();
    fs::write(directory.join("expected.json"), PINS).unwrap();
}

fn laid_out(row: &Value) -> (Scratch, Scratch, String) {
    let scratch = Scratch::new("quint-command");
    crate::paths::tests::clear_default_list(&scratch.0);
    let top = Scratch::new("quint-command-top");
    placed(&scratch.0, &top.0.join(GIT_WORDS), row)
        .unwrap_or_else(|refusal| panic!("{}: {refusal}", text(member(row, "name"))));
    private_dir(&top.0.join("quint"));
    registry(&top.0);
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
        (
            OsString::from("QUINT_HOME"),
            OsString::from(scratch.0.join("quint-home")),
        ),
    ];
    for (name, value) in object(member(row, "environment")).iter() {
        let name = name.to_str().unwrap();
        match value {
            Value::Null => environ::remove(&mut environ, name),
            value => environ::set(&mut environ, name, at(text(value))),
        }
    }
    environ
}

fn ran_with(
    row: &Value,
    bound: Duration,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> (u8, Scratch, Scratch, Vec<String>) {
    let layout = laid_out(row);
    let (exit, calls) = ran_on(row, &layout, bound, &Interrupt::new(), out, err);
    (exit, layout.0, layout.1, calls)
}

/// The exit and the case calls of `command` on `row`, in a layout [`laid_out`] made of it.
fn ran_on(
    row: &Value,
    layout: &(Scratch, Scratch, String),
    bound: Duration,
    interrupt: &Interrupt,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> (u8, Vec<String>) {
    let ends = object(member(row, "ends"));
    let calls = RefCell::new(Vec::new());
    let mut run = made_run(ends, &layout.2, &calls);
    let exit = ran_by(row, layout, bound, interrupt, &mut run, out, err);
    (exit, calls.take())
}

fn args_of(row: &Value, scratch: &Scratch) -> Vec<OsString> {
    texts(member(row, "args"))
        .iter()
        .map(|arg| OsString::from(arg.replace("{scratch}", scratch_text(scratch))))
        .collect()
}

fn ran_by(
    row: &Value,
    (scratch, top, _): &(Scratch, Scratch, String),
    bound: Duration,
    interrupt: &Interrupt,
    run: &mut RunCase<'_>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let args = args_of(row, scratch);
    let environ = environ_of(row, scratch);
    let setting = Setting {
        dispatch: &MADE_DISPATCH,
        environ: &environ,
        bound,
        now: reading,
        interrupt,
    };
    command(&setting, &top.0, &args, run, out, err)
}

fn ran_within(row: &Value, bound: Duration) -> Ran {
    ran_in(row, laid_out(row), bound)
}

fn ran_in(row: &Value, layout: (Scratch, Scratch, String), bound: Duration) -> Ran {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let interrupt = Interrupt::new();
    let (exit, calls) = ran_on(row, &layout, bound, &interrupt, &mut stdout, &mut stderr);
    let (scratch, top, _) = layout;
    Ran {
        exit,
        stdout,
        stderr,
        calls,
        scratch,
        top,
    }
}

fn masked(ran: &Ran, bytes: &[u8]) -> String {
    let source = paths::resolve(&ran.top.0.join("quint")).unwrap();
    let top = paths::resolve(&ran.top.0).unwrap();
    let written = String::from_utf8(bytes.to_vec()).expect("the entry writes UTF-8");
    let written = written
        .replace(scratch_text(&ran.scratch), "{scratch}")
        .replace(source.to_str().unwrap(), "{source}")
        .replace(top.to_str().unwrap(), "{top}");
    RANDOM
        .replace_all(&written, "kestrike-quint-{random}")
        .into_owned()
}

fn tree(scratch: &Path) -> Vec<String> {
    let mut listed = Vec::new();
    let mut pending = vec![scratch.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(scratch).unwrap().to_str().unwrap();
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
            "Quint was not found at '{scratch}/absent': No such file or directory (os error 2)"
        }
        "no-java-on-the-path" => {
            "java -version did not start: No such file or directory (os error 2)"
        }
        "java-exits-1" => "java -version returned exit status 1",
        "no-git-on-the-path" => {
            "git -C {top} show-ref --verify --hash HEAD did not start: No such file or directory \
             (os error 2)"
        }
        "quint-version-that-is-no-utf-8" => {
            "the output of {scratch}/quint --version is no UTF-8: invalid utf-8 sequence of 1 bytes \
             from index 0"
        }
        "letters-outside-ascii-in-the-record" => "b: the log names no outcome \u{fc}ber",
        "a-failed-case-behind-a-passed-one" => "b: the log names no outcome",
        "a-results-file-that-cannot-be-written" => {
            "{scratch}/out/results.json: File exists (os error 17)"
        }
        other => panic!("no line for the row {other}"),
    }
}

fn holds(name: &str) -> Ran {
    let row = row(name);
    let differs = texts(member(row, "differs"));
    let differs = |kind: &str| differs.iter().any(|named| named == kind);
    let ran = ran_within(row, START_BOUND);
    let Value::Integer(exit) = member(row, "exit") else {
        panic!("{name}: the row records an exit")
    };
    assert_eq!(ran.exit.to_string(), exit.to_string(), "{name}: the exit");
    let stdout = masked(&ran, &ran.stdout);
    if differs("help") {
        assert_eq!(stdout, HELP_TEXT, "{name}: the help");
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
        let expected = format!("{USAGE}\nquint-check: error: {words}");
        assert_eq!(stderr, expected, "{name}: the usage fault");
    } else if differs("traceback") {
        let at = recorded
            .find("Traceback (most recent call last):\n")
            .unwrap();
        let expected = format!("{}quint-check: {}\n", &recorded[..at], line(name));
        assert_eq!(
            stderr, expected,
            "{name}: the line in place of the traceback"
        );
    } else {
        assert_eq!(stderr, recorded, "{name}: standard error");
    }
    assert_eq!(
        tree(&ran.scratch.0),
        texts(member(row, "tree")),
        "{name}: the scratch listing"
    );
    for (path, entry) in object(member(row, "entries")).iter() {
        if let Value::String(kept) = entry {
            let held = fs::read(ran.scratch.0.join(path.to_str().unwrap())).unwrap();
            assert_eq!(held, kept.to_str().unwrap().as_bytes(), "{name}: {path}");
        }
    }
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
    match member(row, "mode") {
        Value::String(mode) => {
            let made = made.as_ref().unwrap();
            let found = fs::metadata(made).unwrap().permissions().mode() & 0o7777;
            assert_eq!(
                format!("{found:#o}"),
                mode.to_str().unwrap(),
                "{name}: the mode"
            );
        }
        Value::Null => {
            assert!(
                !recorded_output
                    .as_deref()
                    .is_some_and(|output| output.contains("kestrike-quint-{random}")),
                "{name}: a made scratch directory records its mode"
            );
            if let Some(made) = &made {
                let masked = 0o777 & !crate::plants::umask().unwrap();
                let found = fs::metadata(made).unwrap().permissions().mode() & 0o7777;
                assert_eq!(found, masked, "{name}: an explicit output's mode");
            }
        }
        other => panic!("{name}: the mode {other:?} is a string or null"),
    }
    let results = made
        .map(|made| made.join("results.json"))
        .filter(|path| path.is_file())
        .map(|path| fs::read(path).unwrap());
    let results = results.map(|bytes| {
        let written = String::from_utf8(bytes).unwrap();
        let captures = DATE.captures(&written).expect("the record holds a date");
        let read_date = isoformat(reading()).ok().unwrap();
        assert_eq!(
            &captures[1], read_date,
            "{name}: the date is the clock's one reading"
        );
        let undated = DATE.replace(&written, r#""date": "{date}""#).into_owned();
        masked(&ran, undated.as_bytes())
    });
    let recorded_results = match member(row, "results") {
        Value::Null => None,
        results => Some(text(results).to_owned()),
    };
    let written = results.is_some();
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
    let started = fs::read_to_string(ran.top.0.join(GIT_WORDS)).unwrap_or_default();
    let reads = git_reads(&ran.top.0);
    let both = reads.concat();
    if written {
        assert_eq!(started, both, "{name}: the words of the tool's Git reads");
    } else {
        let part = started.is_empty() || started == reads[0] || started == both;
        assert!(part, "{name}: the words of the tool's Git reads: {started}");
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
    for loaded in ["quint/tenure_check.py", "quint/session.qnt"] {
        assert!(blobs.iter().any(|(path, _)| path == loaded), "{loaded}");
    }
    assert_eq!(blobs.len(), 58);
    assert!(blobs.iter().all(|(path, _)| path != "quint/check.py"));
    assert!(!DOCUMENT.contains("/home/") && !DOCUMENT.contains("/data/"));
    let Value::Object(document) = parse_unique(DOCUMENT).unwrap() else {
        panic!("the document is an object")
    };
    let head = object(document.get("recorded").unwrap());
    let members: Vec<String> = head.iter().map(|(key, _)| key.to_string()).collect();
    let expected = ["commit", "blob", "python", "locale", "blobs", "command"];
    assert_eq!(members, expected);
    assert_eq!(text(head.get("python").unwrap()), "3.9.25");
    assert_eq!(text(head.get("locale").unwrap()), "en_US.UTF-8");
}

#[test]
fn the_rows_hold_the_recording_to_its_own_head() {
    assert!(recorded_tests::rows(DOCUMENT, "rows").is_ok());
    let recorded = "\"blob\": \"8747df080ea10438b2836b802fe1524cc37038d0\"";
    assert_eq!(DOCUMENT.matches(recorded).count(), 1);
    let short = DOCUMENT.replace(recorded, "\"blob\": \"8747df080ea1\"");
    assert_eq!(
        recorded_tests::rows(&short, "rows").unwrap_err(),
        "recorded.blob must be a Git object id"
    );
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
    let mut unreadable = row("zero-workers").clone();
    let Value::Object(fields) = &mut unreadable else {
        panic!("a row is an object")
    };
    fields.insert("cases", Value::Null);
    let ran = ran_within(&unreadable, START_BOUND);
    assert_eq!(ran.exit, 2);
    let refusal = format!("{USAGE}\nquint-check: error: --workers must be positive\n");
    assert_eq!(masked(&ran, &ran.stderr), refusal);
    assert!(ran.stdout.is_empty());
    assert!(!ran.scratch.0.join("out").exists());
}

const SELECTION: &[&str] = &[
    "the-selection-keeps-the-cases-order",
    "no-case-option-selects-every-case",
    "no-cases",
];

#[test]
fn the_selection_keeps_the_cases_order_and_runs_a_name_once() {
    let calls: [&[&str]; 3] = [&["a", "c"], &["a", "b", "c"], &[]];
    assert_eq!(calls.len(), SELECTION.len());
    for (name, calls) in SELECTION.iter().zip(calls) {
        assert_eq!(holds(name).calls, calls, "{name}: the cases run");
    }
    let mut unsorted = row("the-selection-keeps-the-cases-order").clone();
    let Value::Object(fields) = &mut unsorted else {
        panic!("a row is an object")
    };
    let names = |names: &[&str]| {
        Value::Array(
            names
                .iter()
                .map(|name| Value::String(Text::from(*name)))
                .collect(),
        )
    };
    fields.insert("cases", names(&["c", "b", "a"]));
    let args = [
        "--quint",
        "{scratch}/quint",
        "--case",
        "a",
        "--case",
        "c",
        "--case",
        "a",
        "--output",
        "{scratch}/out",
    ];
    fields.insert("args", names(&args));
    let mut ends = Object::new();
    for name in ["a", "b", "c"] {
        ends.insert(name, names(&["passed"]));
    }
    fields.insert("ends", Value::Object(ends));
    let ran = ran_within(&unsorted, START_BOUND);
    assert_eq!((ran.exit, ran.calls), (0, vec!["c".into(), "a".into()]));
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
    let noted = with_standin("quint", "#!/bin/sh\necho 'a note' >&2\nexit 3\n");
    let git = "#!/bin/sh\ncase \"$3\" in\nrev-parse) echo 0; /bin/rm \"$0\" ;;\nesac\n";
    let status = "git -C {top} status --porcelain --untracked-files=no did not start: No such \
                  file or directory (os error 2)";
    for (row, stderr) in [
        (
            noted,
            "a note\nquint-check: {scratch}/quint --version returned exit status 3\n".to_owned(),
        ),
        (
            with_standin("bin/git", git),
            format!("quint-check: {status}\n"),
        ),
    ] {
        let ran = ran_within(&row, START_BOUND);
        assert_eq!(ran.exit, 1);
        assert_eq!(masked(&ran, &ran.stderr), stderr);
        let output = ran.scratch.0.join("out");
        assert_eq!(fs::read_dir(&output).unwrap().count(), 0, "no results.json");
    }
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

/// `Hosted` runs a row with the host's Git. The ceiling in its environment ends Git's search at
/// the top's directory.
struct Hosted {
    scratch: Scratch,
    top: Scratch,
    model: String,
    environ: Environ,
}

impl Hosted {
    fn new(row: &Value) -> Self {
        let (scratch, top, model) = laid_out(row);
        fs::remove_file(scratch.0.join("bin/git")).unwrap();
        let mut path = scratch.0.join("bin").into_os_string();
        path.push(":/usr/bin:/bin");
        let above = top.0.parent().expect("a scratch top has a parent");
        let environ: Environ = [
            ("PATH", path),
            ("HOME", scratch.0.clone().into_os_string()),
            ("GIT_CEILING_DIRECTORIES", above.into()),
            ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
            ("GIT_CONFIG_GLOBAL", OsString::from("/dev/null")),
            ("LC_ALL", OsString::from("en_US.UTF-8")),
        ]
        .map(|(name, value)| (OsString::from(name), value))
        .to_vec();
        Self {
            scratch,
            top,
            model,
            environ,
        }
    }

    fn git(&self, directory: &Path, args: &[&str]) -> String {
        let output = std::process::Command::new("/usr/bin/git")
            .args([
                "-c",
                "user.name=case",
                "-c",
                "user.email=case@example.invalid",
            ])
            .args(["-c", "commit.gpgsign=false", "-C"])
            .arg(directory)
            .args(args)
            .env_clear()
            .envs(self.environ.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .output()
            .expect("git starts");
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).expect("git prints UTF-8")
    }

    fn committed(&self) -> String {
        let top = &self.top.0;
        self.git(top, &["init", "--quiet", "--template="]);
        self.git(top, &["add", "--", "quint"]);
        self.git(top, &["commit", "--quiet", "-m", "one"]);
        self.git(top, &["rev-parse", "HEAD"]).trim_end().to_owned()
    }

    fn ran(self, row: &Value, top: &Path) -> Ran {
        let interrupt = Interrupt::new();
        let setting = Setting {
            dispatch: &MADE_DISPATCH,
            environ: &self.environ,
            bound: START_BOUND,
            now: reading,
            interrupt: &interrupt,
        };
        let calls = RefCell::new(Vec::new());
        let mut run = made_run(object(member(row, "ends")), &self.model, &calls);
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let args = args_of(row, &self.scratch);
        let exit = command(&setting, top, &args, &mut run, &mut stdout, &mut stderr);
        drop(run);
        Ran {
            exit,
            stdout,
            stderr,
            calls: calls.take(),
            scratch: self.scratch,
            top: self.top,
        }
    }
}

const STATUS: [&str; 3] = ["status", "--porcelain", "--untracked-files=no"];

#[test]
fn the_record_s_dirty_list_reads_the_top_under_a_core_worktree_that_names_a_clean_second_tree() {
    let row = row("git-reads-the-source");
    let hosted = Hosted::new(row);
    let top = hosted.top.0.clone();
    let other = top.join("quint/other.qnt");
    fs::write(&other, "one\n").unwrap();
    let head = hosted.committed();
    let clone = hosted.scratch.0.join("clone");
    let second = clone.to_str().expect("the scratch path is UTF-8");
    hosted.git(&top, &["clone", "--quiet", "--template=", ".", second]);
    hosted.git(&top, &["config", "core.worktree", second]);
    fs::write(&other, "two\n").unwrap();
    assert_eq!(
        hosted.git(&top.join("quint"), &STATUS),
        "",
        "a status without a pinned work tree reads the second tree"
    );
    let ran = hosted.ran(row, &top);
    assert_eq!(ran.exit, 0, "{}", String::from_utf8_lossy(&ran.stderr));
    let record = record(&ran);
    assert_eq!(text(record.get("revision").unwrap()), head);
    assert_eq!(texts(record.get("dirty").unwrap()), [" M quint/other.qnt"]);
}

#[test]
fn the_record_s_dirty_list_is_empty_under_a_core_worktree_above_a_clean_top() {
    let row = row("git-reads-the-source");
    let hosted = Hosted::new(row);
    let top = hosted.top.0.clone();
    let head = hosted.committed();
    let above = top.parent().expect("a scratch top has a parent");
    let above = above.to_str().expect("the scratch path is UTF-8");
    hosted.git(&top, &["config", "core.worktree", above]);
    assert_eq!(
        hosted.git(&top.join("quint"), &STATUS),
        format!(" D quint/{MODEL}\n"),
        "a status without a pinned work tree reads the tree above the top"
    );
    let ran = hosted.ran(row, &top);
    assert_eq!(ran.exit, 0, "{}", String::from_utf8_lossy(&ran.stderr));
    let record = record(&ran);
    assert_eq!(text(record.get("revision").unwrap()), head);
    assert_eq!(texts(record.get("dirty").unwrap()), [""; 0]);
}

#[test]
fn a_top_below_its_repository_s_top_level_ends_with_exit_1_and_no_record() {
    let row = row("git-reads-the-source");
    let hosted = Hosted::new(row);
    let level = hosted.top.0.clone();
    hosted.committed();
    let top = level.join("below");
    private_dir(&top);
    private_dir(&top.join("quint"));
    registry(&top);
    fs::copy(
        level.join("quint").join(MODEL),
        top.join("quint").join(MODEL),
    )
    .unwrap();
    let ran = hosted.ran(row, &top);
    let stderr = String::from_utf8(ran.stderr).expect("the run writes UTF-8");
    assert_eq!(ran.exit, 1, "{stderr}");
    let refusal = format!(
        "quint-check: {} is not the top level of its repository, {}\n",
        top.display(),
        level.display()
    );
    assert!(stderr.ends_with(&refusal), "{stderr}");
    let output = ran.scratch.0.join("out");
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0, "no results.json");
    assert_eq!(ran.calls, Vec::<String>::new());
}

fn refused_with(ran: Ran, refusal: &str) {
    let stderr = String::from_utf8(ran.stderr).expect("the run writes UTF-8");
    assert_eq!(ran.exit, 1, "{stderr}");
    let line = format!("quint-check: {refusal}\n");
    assert!(stderr.ends_with(&line), "{stderr}");
    let output = ran.scratch.0.join("out");
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0, "no results.json");
    assert_eq!(ran.calls, Vec::<String>::new());
}

fn status_of(top: &Path) -> String {
    let top = paths::resolve(top).unwrap();
    format!(
        "git -C {} status --porcelain --untracked-files=no",
        top.display()
    )
}

#[test]
fn a_status_that_fails_on_an_index_of_11_bytes_ends_with_exit_1_and_no_record() {
    let row = row("git-reads-the-source");
    let hosted = Hosted::new(row);
    let top = hosted.top.0.clone();
    hosted.committed();
    fs::write(top.join(".git/index"), b"eleven byte").unwrap();
    let refusal = format!("{} returned exit status 128", status_of(&top));
    refused_with(hosted.ran(row, &top), &refusal);
}

#[test]
fn a_status_that_a_signal_ends_ends_with_exit_1_and_no_record() {
    let row = row("git-reads-the-source");
    let hosted = Hosted::new(row);
    let top = hosted.top.0.clone();
    hosted.committed();
    script(
        &hosted.scratch.0.join("bin/git"),
        "#!/bin/sh\ncase \"$3\" in status) kill -9 $$ ;; esac\nexec /usr/bin/git \"$@\"\n",
    );
    let refusal = format!("{} returned exit status -9", status_of(&top));
    refused_with(hosted.ran(row, &top), &refusal);
}

#[test]
fn a_top_that_the_core_worktree_of_the_repository_above_names_ends_with_exit_1_and_no_record() {
    let row = row("git-reads-the-source");
    let hosted = Hosted::new(row);
    let level = hosted.top.0.clone();
    hosted.committed();
    let top = level.join("below");
    private_dir(&top);
    private_dir(&top.join("quint"));
    registry(&top);
    fs::copy(
        level.join("quint").join(MODEL),
        top.join("quint").join(MODEL),
    )
    .unwrap();
    let named = top.to_str().expect("the scratch path is UTF-8");
    hosted.git(&level, &["config", "core.worktree", named]);
    assert_eq!(
        hosted
            .git(&top, &["rev-parse", "--show-toplevel"])
            .trim_end(),
        named
    );
    let resolved = paths::resolve(&top).unwrap();
    let refusal = format!(
        "git -C {} show-ref --verify --hash HEAD returned exit status 128",
        resolved.display()
    );
    refused_with(hosted.ran(row, &top), &refusal);
}

#[test]
fn the_record_reads_the_top_s_repository_under_the_repository_variables_of_another() {
    let row = row("git-reads-the-source");
    let mut hosted = Hosted::new(row);
    let top = hosted.top.0.clone();
    let head = hosted.committed();
    let clone = hosted.scratch.0.join("clone");
    let second = clone.to_str().expect("the scratch path is UTF-8");
    hosted.git(&top, &["clone", "--quiet", "--template=", ".", second]);
    fs::write(clone.join("quint/other.qnt"), "one\n").unwrap();
    hosted.git(&clone, &["add", "--", "quint"]);
    hosted.git(&clone, &["commit", "--quiet", "-m", "two"]);
    let foreign = hosted.git(&clone, &["rev-parse", "HEAD"]);
    assert_ne!(foreign.trim_end(), head);
    for (name, value) in [
        ("GIT_DIR", clone.join(".git")),
        ("GIT_INDEX_FILE", clone.join(".git/index")),
    ] {
        environ::set(&mut hosted.environ, name, value.into());
    }
    let ran = hosted.ran(row, &top);
    assert_eq!(ran.exit, 0, "{}", String::from_utf8_lossy(&ran.stderr));
    let record = record(&ran);
    assert_eq!(text(record.get("revision").unwrap()), head);
    assert_eq!(texts(record.get("dirty").unwrap()), [""; 0]);
}

/// Starting in `quint`, Git finds `quint/.git` before `top/.git`.
#[test]
fn the_record_reads_the_top_s_repository_beside_one_nested_at_the_model_directory() {
    let row = row("git-reads-the-source");
    let hosted = Hosted::new(row);
    let top = hosted.top.0.clone();
    let head = hosted.committed();
    let nested = top.join("quint");
    hosted.git(&nested, &["init", "--quiet", "--template="]);
    hosted.git(
        &nested,
        &["commit", "--quiet", "--allow-empty", "-m", "nested"],
    );
    let inner = hosted.git(&nested, &["rev-parse", "HEAD"]);
    assert_ne!(inner.trim_end(), head);
    let ran = hosted.ran(row, &top);
    assert_eq!(ran.exit, 0, "{}", String::from_utf8_lossy(&ran.stderr));
    let record = record(&ran);
    assert_eq!(text(record.get("revision").unwrap()), head);
    assert_eq!(texts(record.get("dirty").unwrap()), [""; 0]);
}

const FAILING_GIT: &[&str] = &["a-failing-git"];

/// Git's revision lookup resolves `HEAD` to `refs/tags/HEAD` while HEAD is unborn.
#[test]
fn an_unborn_head_ends_with_exit_1_and_no_record_beside_a_tag_named_head() {
    let row = row("git-reads-the-source");
    for tagged in [false, true] {
        let hosted = Hosted::new(row);
        let top = hosted.top.0.clone();
        let head = hosted.committed();
        if tagged {
            hosted.git(&top, &["update-ref", "refs/tags/HEAD", &head]);
        }
        hosted.git(&top, &["symbolic-ref", "HEAD", "refs/heads/none"]);
        if tagged {
            let looked_up = hosted.git(&top, &["rev-parse", "--verify", "HEAD"]);
            assert_eq!(looked_up.trim_end(), head);
        }
        let resolved = paths::resolve(&top).unwrap();
        let refusal = format!(
            "git -C {} show-ref --verify --hash HEAD returned exit status 128",
            resolved.display()
        );
        refused_with(hosted.ran(row, &top), &refusal);
    }
}

#[test]
fn a_failing_git_ends_with_exit_1_and_no_record_where_the_script_left_the_revision_empty() {
    let row = row(FAILING_GIT[0]);
    assert_eq!(texts(member(row, "differs")), ["git-refusal"]);
    let ran = ran_within(row, START_BOUND);
    assert_eq!(masked(&ran, &ran.stdout), "Evidence: {scratch}/out\n");
    let listed: Vec<String> = texts(member(row, "tree"))
        .into_iter()
        .filter(|entry| entry != "out/results.json")
        .collect();
    assert_eq!(tree(&ran.scratch.0), listed);
    let top = paths::resolve(&ran.top.0).unwrap();
    let stderr = String::from_utf8(ran.stderr.clone()).expect("the run writes UTF-8");
    assert_eq!(
        stderr,
        format!(
            "fatal: not a git repository\nquint-check: git -C {} rev-parse --show-toplevel returned \
             exit status 128\n",
            top.display()
        )
    );
    refused_with(
        ran,
        &format!(
            "git -C {} rev-parse --show-toplevel returned exit status 128",
            top.display()
        ),
    );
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
    let calls: [&[&str]; 4] = [&["a", "b"], &["a", "b"], &["a", "b"], &["a"]];
    assert_eq!(calls.len(), ENDS.len());
    for (name, calls) in ENDS.iter().zip(calls) {
        assert_eq!(holds(name).calls, calls, "{name}: the cases run");
    }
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
        (
            UNIX_EPOCH - Duration::from_nanos(1),
            "1969-12-31T23:59:59.999999+00:00",
        ),
    ];
    for (time, stamp) in stamps {
        assert_eq!(isoformat(time).ok().unwrap(), stamp);
    }
    let mut leap = libc::tm {
        tm_sec: 60,
        tm_min: 59,
        tm_hour: 23,
        tm_mday: 31,
        tm_mon: 11,
        tm_year: 116,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    assert_eq!(stamp(&leap, 5), "2016-12-31T23:59:59.000005+00:00");
    leap.tm_sec = 58;
    assert_eq!(stamp(&leap, 0), "2016-12-31T23:59:58+00:00");
    assert_eq!(START_BOUND, Duration::from_secs(60));
    for beyond in [
        UNIX_EPOCH + Duration::from_secs(253_402_300_800),
        UNIX_EPOCH - Duration::from_secs(62_135_596_801),
    ] {
        assert!(isoformat(beyond).is_err(), "{beyond:?}");
    }
    let last = UNIX_EPOCH + Duration::from_secs(253_402_300_799);
    assert_eq!(isoformat(last).ok().unwrap(), "9999-12-31T23:59:59+00:00");
}

fn keyed(row: &Value, of: &str, key: &str, value: Value) -> Value {
    let mut row = row.clone();
    let Value::Object(fields) = &mut row else {
        panic!("a row is an object")
    };
    let Some(Value::Object(keys)) = fields.get_mut(of) else {
        panic!("a row holds {of}")
    };
    keys.insert(key, value);
    row
}

fn with_standin(path: &str, standin: &str) -> Value {
    let standin = Value::String(Text::from(standin));
    keyed(row("the-record-names-no-run"), "standins", path, standin)
}

#[test]
fn a_recorded_key_that_leaves_the_scratch_directory_is_refused_before_a_file_is_written() {
    let recorded = row("an-output-directory-that-exists");
    let parent = Scratch::new("quint-command-refused");
    let scratch = parent.0.join("scratch");
    private_dir(&scratch);
    let escaped = parent.0.join("escaped");
    let absolute = escaped.to_str().unwrap();
    let words = parent.0.join(GIT_WORDS);
    let members = [
        ("standins", "stand-in", Value::String("#!/bin/sh\n".into())),
        ("entries", "entry", Value::String("kept\n".into())),
        ("entries", "entry", Value::Null),
    ];
    for (of, kind, value) in members {
        for (key, reason) in [
            (absolute, "is absolute"),
            ("../escaped", "holds a .. component"),
        ] {
            let found = placed(&scratch, &words, &keyed(recorded, of, key, value.clone()));
            assert_eq!(
                (found, tree(&parent.0)),
                (
                    Err(format!("{kind} key {key} {reason}")),
                    vec!["scratch/".to_owned()]
                )
            );
        }
    }
    assert_eq!(placed(&scratch, &words, recorded), Ok(()));
    let written = [
        "scratch/",
        "scratch/bin/",
        "scratch/bin/git",
        "scratch/bin/java",
        "scratch/out/",
        "scratch/out/kept",
        "scratch/quint",
    ];
    assert_eq!(tree(&parent.0), written);
}

/// The stand-in of [`sleeper`] writes this file once its one-second sleeps end.
const FINISHED: &str = "finished";

fn sleeper(path: &str, seconds: u32) -> Value {
    let second = "/bin/sleep 1 < /dev/null > /dev/null 2>&1";
    let slept = format!("n=0; while [ \"$n\" -lt {seconds} ]; do {second}; n=$((n + 1)); done");
    let stated = if path == "quint" { "echo 0.33.0; " } else { "" };
    let ended = format!("echo > {{scratch}}/{FINISHED}; {stated}exit");
    let sleep = format!("echo $$ > {{scratch}}/started; {slept}; {ended}");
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
    // One bound holds for every start of the run, so it leaves the starts ahead of the stand-in's five seconds each.
    let bound = Duration::from_secs(5);
    for (start, program) in [
        ("quint", "{scratch}/quint"),
        ("java", "java"),
        ("rev-parse", "git"),
        ("status", "git"),
    ] {
        let row = sleeper(start, 30);
        let layout = laid_out(&row);
        let began = Instant::now();
        let ran = ran_in(&row, layout, bound);
        let waited = began.elapsed();
        assert_eq!(ran.exit, 1, "{start}");
        let line = format!(
            "quint-check: {program} did not end within {} seconds\n",
            bound.as_secs()
        );
        assert_eq!(masked(&ran, &ran.stderr), line, "{start}");
        assert!(
            bound <= waited,
            "{start}: the run of command lasts the bound, and it lasted {waited:?}"
        );
        assert_eq!(ran.calls, Vec::<String>::new(), "{start}: no case runs");
        let output = ran.scratch.0.join("out");
        assert_eq!(
            fs::read_dir(&output).unwrap().count(),
            0,
            "{start}: no results.json"
        );
        assert_reaped(&ran.scratch, start);
        assert!(
            !ran.scratch.0.join(FINISHED).try_exists().unwrap(),
            "{start}: the bound ends the wait ahead of the stand-in's own end"
        );
        let control = ran_within(&sleeper(start, 1), START_BOUND);
        assert_eq!(control.exit, 0, "{start}: the control arm");
        assert!(
            control.scratch.0.join("out/results.json").is_file(),
            "{start}"
        );
        assert!(
            control.scratch.0.join(FINISHED).is_file(),
            "{start}: the control arm's stand-in ends"
        );
    }
}

/// The child whose id the stand-in of [`sleeper`] wrote is reaped: `/proc` holds no entry of it.
fn assert_reaped(scratch: &Scratch, start: &str) {
    let pid = fs::read_to_string(scratch.0.join("started")).unwrap();
    let pid: u32 = pid.trim().parse().expect("the stand-in writes its id");
    let stat = fs::read_to_string(format!("/proc/{pid}/stat"));
    assert!(
        stat.is_err_and(|error| error.kind() == io::ErrorKind::NotFound),
        "{start}: the ended child is reaped"
    );
}

#[derive(Clone, Copy)]
enum Sent {
    /// SIGINT is recorded ahead of the call of `command`.
    AheadOfTheFirstStart,
    /// SIGTERM is recorded once the stand-in of [`sleeper`] has written its id.
    DuringAStart,
}

fn signalled(row: &Value, sent: Sent) -> (u8, Vec<u8>, Scratch, Vec<String>) {
    let layout = laid_out(row);
    let interrupt = Interrupt::new();
    let mut err = Vec::new();
    let mut ran = |bound| {
        let out = &mut Vec::new();
        ran_on(row, &layout, bound, &interrupt, out, &mut err)
    };
    let (exit, calls) = match sent {
        Sent::AheadOfTheFirstStart => {
            interrupt.record(libc::SIGINT);
            ran(START_BOUND)
        }
        Sent::DuringAStart => {
            let started = layout.0.0.join("started");
            let ready = || fs::read_to_string(&started).is_ok_and(|id| id.ends_with('\n'));
            std::thread::scope(|scope| {
                // If the run ignores SIGTERM, it waits until the stand-in exits.
                let run = scope.spawn(|| ran(Duration::from_secs(3600)));
                while !run.is_finished() {
                    if ready() {
                        interrupt.record(libc::SIGTERM);
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                run.join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
        }
    };
    (exit, err, layout.0, calls)
}

#[test]
fn a_recorded_signal_ends_a_stalled_start_with_the_signal_s_exit_and_leaves_no_record() {
    for start in ["quint", "java", "rev-parse", "status"] {
        let (exit, err, scratch, calls) = signalled(&sleeper(start, 30), Sent::DuringAStart);
        assert_eq!((exit, err), (128 + 15, Vec::new()), "{start}");
        assert_eq!(calls, Vec::<String>::new(), "{start}: no case runs");
        let output = scratch.0.join("out");
        assert_eq!(
            fs::read_dir(&output).unwrap().count(),
            0,
            "{start}: no results.json"
        );
        assert_reaped(&scratch, start);
        assert!(
            !scratch.0.join(FINISHED).try_exists().unwrap(),
            "{start}: the signal ends the wait ahead of the stand-in's own end"
        );
        let control = ran_within(&sleeper(start, 1), START_BOUND);
        assert_eq!(control.exit, 0, "{start}: the control arm");
        assert!(
            control.scratch.0.join(FINISHED).is_file(),
            "{start}: the control arm's stand-in ends"
        );
    }
}

#[test]
fn a_run_that_panics_ahead_of_its_stand_in_ends_the_wait_for_the_stand_in_s_id() {
    let mut row = sleeper("quint", 30);
    let Value::Object(members) = &mut row else {
        panic!("a row is an object")
    };
    members.insert("ends", Value::Null);
    let unwound = std::panic::catch_unwind(|| signalled(&row, Sent::DuringAStart));
    let panic = unwound.err().expect("the run panics");
    let message = panic.downcast_ref::<String>().map(String::as_str);
    assert_eq!(message, Some("expected object: Null"));
}

/// A launch of the stand-in at `quint` opens that file: the kernel opens a program it executes, and
/// the watch of the scratch directory queues that open, also for a child killed and reaped at once.
/// The watch counts the opens of every process, so the case needs a host where no other program
/// opens the files of its scratch directory.
#[test]
fn a_signal_recorded_ahead_of_the_first_start_starts_no_program() {
    let absent = row("a-quint-path-that-names-nothing");
    let unsignalled = ran_within(absent, START_BOUND);
    assert_eq!(unsignalled.exit, 1);
    assert!(masked(&unsignalled, &unsignalled.stderr).contains("Quint was not found at "));
    let (exit, err, scratch, calls) = signalled(absent, Sent::AheadOfTheFirstStart);
    assert_eq!((exit, err), (128 + 2, Vec::new()));
    assert_eq!(calls, Vec::<String>::new());
    assert_eq!(fs::read_dir(scratch.0.join("out")).unwrap().count(), 0);

    let present = sleeper("quint", 0);
    let watched = |interrupt: &Interrupt| {
        let layout = laid_out(&present);
        let mut opens = Opens::of(&layout.0.0);
        let mut err = Vec::new();
        let (exit, calls) = ran_on(
            &present,
            &layout,
            START_BOUND,
            interrupt,
            &mut Vec::new(),
            &mut err,
        );
        let launched = opens.opened().iter().any(|name| name == "quint");
        (exit, err, calls, launched, layout.0)
    };
    let (exit, _, _, launched, scratch) = watched(&Interrupt::new());
    assert_eq!(exit, 0, "the control arm");
    assert!(launched, "the control arm's launch opens the stand-in");
    assert!(
        scratch.0.join("started").is_file(),
        "the control arm starts the stand-in"
    );
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGINT);
    let (exit, err, calls, launched, scratch) = watched(&interrupt);
    assert_eq!((exit, err), (128 + 2, Vec::new()));
    assert_eq!(calls, Vec::<String>::new());
    assert!(!launched, "no launch opened the stand-in");
    assert!(
        !scratch.0.join("started").try_exists().unwrap(),
        "the stand-in wrote no id"
    );
    assert_eq!(fs::read_dir(scratch.0.join("out")).unwrap().count(), 0);
}

/// A stream that records SIGTERM in the call its fault fails: the write for [`Fault::Error`] and
/// [`Fault::Short`], the flush for [`Fault::Flush`]. With no fault it records in each write of bytes.
struct Signalling<'i> {
    interrupt: &'i Interrupt,
    bytes: Vec<u8>,
    fault: Option<Fault>,
}

impl Write for Signalling<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !bytes.is_empty() && !matches!(self.fault, Some(Fault::Flush)) {
            self.interrupt.record(libc::SIGTERM);
        }
        match self.fault {
            Some(Fault::Error) => Err(io::Error::from_raw_os_error(libc::EPIPE)),
            Some(Fault::Short) => Ok(0),
            Some(Fault::Flush) | None => {
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.fault {
            Some(Fault::Flush) if !self.bytes.is_empty() => {
                self.interrupt.record(libc::SIGTERM);
                Err(io::Error::from_raw_os_error(libc::EPIPE))
            }
            _ => Ok(()),
        }
    }
}

/// The record-less row with a stand-in at `start` that writes `warned` to its standard error and
/// ends with exit 0.
fn warner(start: &str) -> Value {
    match start {
        "quint" => with_standin("quint", "#!/bin/sh\necho warned >&2\necho 0.33.0\n"),
        _ => {
            let standin =
                format!("#!/bin/sh\ncase \"$3\" in\n{start}) echo warned >&2 ;;\nesac\necho 0\n");
            with_standin("bin/git", &standin)
        }
    }
}

#[test]
fn a_signal_recorded_while_a_probe_s_standard_error_is_forwarded_ends_the_run_ahead_of_the_cases() {
    for start in ["quint", "rev-parse", "status"] {
        let row = warner(start);
        let control = ran_within(&row, START_BOUND);
        assert_eq!((control.exit, control.stderr), (0, b"warned\n".to_vec()));
        assert_eq!(
            control.calls.len(),
            1,
            "{start}: the control arm runs its case"
        );
        let layout = laid_out(&row);
        let interrupt = Interrupt::new();
        let mut err = Signalling {
            interrupt: &interrupt,
            bytes: Vec::new(),
            fault: None,
        };
        let out = &mut Vec::new();
        let (exit, calls) = ran_on(&row, &layout, START_BOUND, &interrupt, out, &mut err);
        assert_eq!(
            (exit, err.bytes),
            (128 + 15, b"warned\n".to_vec()),
            "{start}"
        );
        assert_eq!(calls, Vec::<String>::new(), "{start}: no case runs");
        let output = layout.0.0.join("out");
        assert_eq!(
            fs::read_dir(&output).unwrap().count(),
            0,
            "{start}: no results.json"
        );
    }
}

#[test]
fn a_signal_recorded_while_a_probe_s_forward_fails_outranks_the_stream_s_120() {
    for start in ["quint", "rev-parse", "status"] {
        let row = warner(start);
        for fault in [Fault::Error, Fault::Short, Fault::Flush] {
            let at = format!("{start}, fault {}", fault as u8);
            let mut unsignalled = refusing(b"warned", fault);
            let (exit, _scratch, _top, _) =
                ran_with(&row, START_BOUND, &mut Vec::new(), &mut unsignalled);
            assert_eq!(exit, 120, "{at}: the failed forward without a signal");

            let layout = laid_out(&row);
            let interrupt = Interrupt::new();
            let mut err = Signalling {
                interrupt: &interrupt,
                bytes: Vec::new(),
                fault: Some(fault),
            };
            let out = &mut Vec::new();
            let (exit, calls) = ran_on(&row, &layout, START_BOUND, &interrupt, out, &mut err);
            assert_eq!(interrupt.recorded(), Some(libc::SIGTERM), "{at}");
            assert_eq!(exit, 128 + 15, "{at}");
            assert_eq!(calls, Vec::<String>::new(), "{at}: no case runs");
            let output = layout.0.0.join("out");
            assert_eq!(
                fs::read_dir(&output).unwrap().count(),
                0,
                "{at}: no results.json"
            );
        }
    }
}

#[test]
fn a_signal_recorded_by_the_end_of_the_bound_s_cleanup_outranks_the_timeout_sentence() {
    let (interrupt, bound) = (Interrupt::new(), Duration::from_secs(1));
    let unsignalled = overdue(&interrupt, "java".as_ref(), bound);
    let sentence = "java did not end within 1 seconds";
    assert!(matches!(&unsignalled, Stop::Failed(line) if *line == sentence));
    interrupt.record(libc::SIGHUP);
    let signalled = overdue(&interrupt, "java".as_ref(), bound);
    assert!(matches!(signalled, Stop::Signal(129)));
}

struct Watched<'p> {
    marker: &'p Path,
    saw: Vec<bool>,
    flushed: Vec<bool>,
    bytes: Vec<u8>,
}

impl Write for Watched<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.saw.push(self.marker.exists());
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushed.push(self.marker.exists());
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Fault {
    Error,
    Short,
    Flush,
}

struct Refusing {
    from: &'static [u8],
    fault: Fault,
    seen: bool,
    skip: usize,
}

impl Write for Refusing {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !bytes.starts_with(self.from) {
            return Ok(bytes.len());
        }
        if self.skip > 0 {
            self.skip -= 1;
            return Ok(bytes.len());
        }
        self.seen = true;
        match self.fault {
            Fault::Error => Err(io::Error::other("the stream is closed")),
            Fault::Short => Ok(0),
            Fault::Flush => Ok(bytes.len()),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.seen && matches!(self.fault, Fault::Flush) {
            return Err(io::Error::other("the stream is closed"));
        }
        Ok(())
    }
}

fn refusing(from: &'static [u8], fault: Fault) -> Refusing {
    Refusing {
        from,
        fault,
        seen: false,
        skip: 0,
    }
}

fn marking(marks: &Scratch) -> (Value, PathBuf) {
    let marker = marks.0.join("started");
    let standin = format!(
        "#!/bin/sh\necho started > {}\necho 0.33.0\n",
        shell_word(&marker)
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
        flushed: Vec::new(),
        bytes: Vec::new(),
    };
    let (exit, scratch, _top, _) = ran_with(&marked, START_BOUND, &mut out, &mut Vec::new());
    assert_eq!(exit, 0);
    let line = format!("Evidence: {}/out\n", scratch_text(&scratch));
    assert!(out.bytes.starts_with(line.as_bytes()));
    assert_eq!(
        out.saw.first(),
        Some(&false),
        "no start ran ahead of the line"
    );
    assert_eq!(
        out.flushed.first(),
        Some(&false),
        "the line is flushed ahead of every start"
    );
    assert!(marker.exists(), "the stand-in marks its start");
}

#[test]
fn a_failed_or_short_write_of_a_stream_ends_with_120() {
    for (fault, error) in [
        (Fault::Error, "the stream is closed"),
        (Fault::Short, "failed to write whole buffer"),
        (Fault::Flush, "the stream is closed"),
    ] {
        let unwritten = format!("quint-check: standard output: {error}\n");
        let marks = Scratch::new("quint-command-marks");
        let (marked, marker) = marking(&marks);
        let mut out = refusing(b"Evidence: ", fault);
        let mut err = Vec::new();
        let (exit, _scratch, _top, _) = ran_with(&marked, START_BOUND, &mut out, &mut err);
        assert_eq!((exit, err), (120, unwritten.clone().into_bytes()));
        assert!(!marker.exists(), "a failed evidence line starts nothing");
        let mut err = Vec::new();
        let (exit, _scratch, _top, _) = ran_with(&marked, START_BOUND, &mut Vec::new(), &mut err);
        assert_eq!(exit, 0, "the control arm");
        assert!(
            marker.exists(),
            "the control arm's stand-in marks its start"
        );

        let mut out = refusing(b"All ", fault);
        let mut err = Vec::new();
        let (exit, scratch, _top, _) = ran_with(&marked, START_BOUND, &mut out, &mut err);
        assert_eq!((exit, err), (120, unwritten.clone().into_bytes()));
        assert!(scratch.0.join("out/results.json").is_file());

        let mut out = refusing(b"usage: ", fault);
        let mut err = Vec::new();
        let help = row("help");
        let (exit, _scratch, _top, _) = ran_with(help, START_BOUND, &mut out, &mut err);
        assert_eq!((exit, err), (120, unwritten.into_bytes()));
        for (from, name) in [
            (&b"usage: "[..], "the-quint-option-is-required"),
            (b"usage: ", "zero-workers"),
            (b"quint-check: ", "java-exits-1"),
            (b"a note", "quint-version-writes-standard-error"),
        ] {
            let mut err = refusing(from, fault);
            let (exit, _scratch, _top, _) =
                ran_with(row(name), START_BOUND, &mut Vec::new(), &mut err);
            assert_eq!(exit, 120, "{name}");
            let (exit, _scratch, _top, _) =
                ran_with(row(name), START_BOUND, &mut Vec::new(), &mut Vec::new());
            assert_ne!(exit, 120, "{name}: the control arm");
        }
    }
}

#[test]
fn a_native_progress_fault_keeps_the_earlier_result_and_exits_120() {
    for (fault, error) in [
        (Fault::Error, "the stream is closed"),
        (Fault::Short, "failed to write whole buffer"),
        (Fault::Flush, "the stream is closed"),
    ] {
        for (prefix, started) in [
            (&b"RUN "[..], "typecheck\n"),
            (b"PASS ", "typecheck\nverify\n"),
        ] {
            let marks = Scratch::new("quint-progress-marks");
            let marker = marks.0.join("started");
            let marker_word = shell_word(&marker);
            let row = with_standin(
                "quint",
                &format!(
                    "#!/bin/sh\ncase \"$1\" in\n--version) echo 0.33.0;;\ntypecheck) echo typecheck >> {marker_word};;\nverify) echo verify >> {marker_word}; printf '%s\\n' '[ok] No violation found' 'Model checking completed. No error has been found.' '8 states generated, 5 distinct states found, 0 states left on queue';;\n*) exit 99;;\nesac\n"
                ),
            );
            let (scratch, _top, _) = laid_out(&row);
            let environ = environ_of(&row, &scratch);
            let interrupt = Interrupt::new();
            let setting = Setting {
                dispatch: &DISPATCH,
                environ: &environ,
                bound: START_BOUND,
                now: reading,
                interrupt: &interrupt,
            };
            let output = scratch.0.join("out");
            let args = [
                "--quint".into(),
                scratch.0.join("quint").into_os_string(),
                "--case".into(),
                "typecheck".into(),
                "--case".into(),
                "safety".into(),
                "--output".into(),
                output.clone().into_os_string(),
            ];
            let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let mut out = refusing(prefix, fault);
            out.skip = 1;
            let mut err = Vec::new();
            let exit = invoke(
                &setting,
                &top,
                &args,
                Execution {
                    table: &["session"],
                    callback: None,
                },
                &mut out,
                &mut err,
            );
            assert!(out.seen);
            assert_eq!(exit, 120);
            assert_eq!(
                err,
                format!("quint-check: standard output: {error}\n").into_bytes()
            );
            assert_eq!(fs::read_to_string(marker).unwrap(), started);
            let record =
                parse_unique(&fs::read_to_string(output.join("results.json")).unwrap()).unwrap();
            let record = object(&record);
            assert_eq!(record.get("complete"), Some(&Value::Bool(false)));
            let results = array(record.get("results").unwrap());
            assert_eq!(results.len(), 1);
            assert_eq!(text(object(&results[0]).get("case").unwrap()), "typecheck");
            let failure = object(record.get("failure").unwrap());
            assert_eq!(text(failure.get("case").unwrap()), "safety");
            assert_eq!(
                text(failure.get("reason").unwrap()),
                format!("safety: standard output: {error}")
            );
        }
    }
}

#[test]
fn the_four_starts_run_in_order_and_a_failed_start_ends_them() {
    let order = "{scratch}/order";
    let traced = |quint: &str| {
        let mut row = with_standin("quint", quint);
        let Value::Object(fields) = &mut row else {
            panic!("a row is an object")
        };
        let Some(Value::Object(standins)) = fields.get_mut("standins") else {
            panic!("a row holds its stand-ins")
        };
        let java = format!("#!/bin/sh\necho java >> {order}\necho v >&2\n");
        let git = format!("#!/bin/sh\necho \"$3\" >> {order}\necho 0\n");
        standins.insert("bin/java", Value::String(Text::from(java.as_str())));
        standins.insert("bin/git", Value::String(Text::from(git.as_str())));
        row
    };
    for (quint, exit, trace) in [
        ("echo 0.33.0", 0, "quint\njava\nrev-parse\nstatus\n"),
        ("exit 3", 1, "quint\n"),
    ] {
        let row = traced(&format!("#!/bin/sh\necho quint >> {order}\n{quint}\n"));
        let ran = ran_within(&row, START_BOUND);
        assert_eq!(ran.exit, exit, "{quint}");
        let held = fs::read_to_string(ran.scratch.0.join("order")).unwrap();
        assert_eq!(held, trace, "{quint}");
    }
}

#[test]
fn the_source_the_output_and_the_quint_path_are_resolved() {
    let row = row("the-record-names-no-run");
    let (scratch, top, model) = laid_out(row);
    symlink(".", scratch.0.join("alias")).unwrap();
    symlink(&top.0, scratch.0.join("top")).unwrap();
    let alias = scratch.0.join("alias");
    let args = [
        OsString::from("--quint"),
        alias.join("quint").into_os_string(),
        OsString::from("--output"),
        alias.join("out").into_os_string(),
    ];
    let environ = environ_of(row, &scratch);
    let interrupt = Interrupt::new();
    let setting = Setting {
        dispatch: &MADE_DISPATCH,
        environ: &environ,
        bound: START_BOUND,
        now: reading,
        interrupt: &interrupt,
    };
    let calls = RefCell::new(Vec::new());
    let mut run = made_run(object(member(row, "ends")), &model, &calls);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let linked_top = scratch.0.join("top");
    let exit = command(&setting, &linked_top, &args, &mut run, &mut out, &mut err);
    assert_eq!((exit, err), (0, Vec::new()));
    let physical = fs::canonicalize(&scratch.0).unwrap();
    let output = physical.join("out");
    let evidence = format!("Evidence: {}\n", output.display());
    assert!(out.starts_with(evidence.as_bytes()));
    let Value::Object(record) =
        parse_unique(&fs::read_to_string(output.join("results.json")).unwrap()).unwrap()
    else {
        panic!("results.json holds an object")
    };
    let results = array(record.get("results").unwrap());
    let passed = object(&results[0]);
    let source = fs::canonicalize(&top.0).unwrap().join("quint");
    for (key, path) in [
        ("source", source),
        ("output", output),
        ("quint", physical.join("quint")),
    ] {
        let held = text(passed.get(key).unwrap());
        assert_eq!(held, path.to_str().unwrap(), "{key}");
    }
}

/// A dangling symlink occupies an ancestor of `--output`, so `mkdir` returns `EEXIST` for the
/// symlink's path.
#[test]
fn an_output_parent_that_cannot_be_made_is_named_and_stays_as_it_was() {
    let row = row("the-record-names-no-run");
    for below in ["out", "gap/out"] {
        let (scratch, top, model) = laid_out(row);
        let dangling = scratch.0.join("dangling");
        symlink(scratch.0.join("gone"), &dangling).unwrap();
        let args = [
            OsString::from("--quint"),
            scratch.0.join("quint").into_os_string(),
            OsString::from("--output"),
            dangling.join(below).into_os_string(),
        ];
        let environ = environ_of(row, &scratch);
        let interrupt = Interrupt::new();
        let setting = Setting {
            dispatch: &MADE_DISPATCH,
            environ: &environ,
            bound: START_BOUND,
            now: reading,
            interrupt: &interrupt,
        };
        let calls = RefCell::new(Vec::new());
        let mut run = made_run(object(member(row, "ends")), &model, &calls);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let exit = command(&setting, &top.0, &args, &mut run, &mut out, &mut err);
        let refusal = format!(
            "quint-check: {}: File exists (os error 17)\n",
            dangling.display()
        );
        assert_eq!(
            (exit, String::from_utf8(err).unwrap()),
            (1, refusal),
            "{below}"
        );
        assert!(out.is_empty(), "{below}: no evidence line");
        assert!(calls.borrow().is_empty(), "{below}: no case ran");
        assert_eq!(
            fs::read_link(&dangling).unwrap(),
            scratch.0.join("gone"),
            "{below}"
        );
        assert!(!scratch.0.join("gone").exists(), "{below}");
    }
}

fn root_taken(roots: &[(&str, &str)], made: &[&str]) -> PathBuf {
    let scratch = Scratch::new("quint-command-roots");
    for name in made {
        private_dir(&scratch.0.join(name));
    }
    let at = |name: &str| OsString::from(format!("{}/{name}", scratch_text(&scratch)));
    let environ: Environ = roots
        .iter()
        .map(|(variable, name)| (OsString::from(variable), at(name)))
        .collect();
    let Ok(taken) = super::scratch(&environ) else {
        panic!("a named root admits the directory")
    };
    let parent = taken.parent().unwrap();
    parent
        .strip_prefix(&scratch.0)
        .expect("the directory stands under a named root")
        .to_owned()
}

#[test]
fn the_named_roots_are_tried_in_their_order_with_dot_dot_read_by_its_text() {
    let all = [("TMPDIR", "a"), ("TEMP", "b"), ("TMP", "c")];
    assert_eq!(root_taken(&all, &["a", "b", "c"]), Path::new("a"));
    assert_eq!(root_taken(&all[1..], &["b", "c"]), Path::new("b"));
    assert_eq!(root_taken(&all[1..], &["c"]), Path::new("c"));
    let behind_absent = [("TMPDIR", "missing/../a"), ("TEMP", "b")];
    assert_eq!(root_taken(&behind_absent, &["a", "b"]), Path::new("a"));
}

#[test]
fn an_unmade_scratch_names_the_parent_that_ended_the_search_or_lists_each_refused_parent() {
    let sentence = |untaken: Untaken| match unmade(untaken) {
        Stop::Failed(sentence) => sentence.to_string(),
        _ => panic!("an unmade scratch fails the run"),
    };
    let first = || PathBuf::from("/first");
    let drawn = Untaken::Random {
        parent: first(),
        error: io::Error::from_raw_os_error(libc::EIO),
    };
    assert_eq!(sentence(drawn), "/first: Input/output error (os error 5)");
    assert_eq!(
        sentence(Untaken::Exhausted { parent: first() }),
        "/first: no usable temporary directory name found"
    );
    assert_eq!(
        sentence(Untaken::Refused(vec![first(), PathBuf::from("/second")])),
        "No usable temporary directory found in ['/first', '/second']"
    );
}

fn sleeping() -> Child {
    let environ: Environ = Vec::new();
    process::spawned(
        OsStr::new("/bin/sleep"),
        &environ,
        process::Overlong::Refused,
        &mut |command| {
            command
                .arg("30")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            Ok(())
        },
    )
    .unwrap()
}

#[test]
fn a_failed_capture_ends_the_child_only_while_it_is_held() {
    let described = Text::from("/bin/sleep 30");
    for errno in [libc::ECHILD, libc::ESRCH] {
        let mut lost = sleeping();
        let reaped = io::Error::from_raw_os_error(errno);
        let line = abandoned(&mut lost, &described, &reaped);
        let expected = format!("the capture of /bin/sleep 30 failed: {reaped}");
        assert_eq!(line.to_os().unwrap(), expected.as_str());
        assert!(matches!(process::held(lost.id()), Ok(Held::Running)));
        lost.kill().unwrap();
        lost.wait().unwrap();
    }

    let mut held = sleeping();
    let pid = held.id();
    let line = abandoned(&mut held, &described, &io::Error::other("lost"));
    assert_eq!(
        line.to_os().unwrap(),
        "the capture of /bin/sleep 30 failed: lost"
    );
    assert!(matches!(process::held(pid), Ok(Held::Gone)));
}

#[test]
fn a_signal_after_the_last_result_refuses_run_completion() {
    let interrupt = Interrupt::new();
    let mut results = vec![Value::Bool(false), Value::Bool(true)];
    assert!(before_publication(Some("last"), &mut results, &interrupt).is_none());
    assert_eq!(results.len(), 2);
    interrupt.record(libc::SIGTERM);
    let end = before_publication(Some("last"), &mut results, &interrupt).unwrap();
    assert_eq!(
        end,
        (
            "last",
            "last: the runner stopped on a signal (exit 143)".into(),
            Ok(143)
        )
    );
    assert_eq!(results, vec![Value::Bool(false)]);
}

/// `row` run with a case runner that calls `ended` on the output directory as each case ends.
fn ran_ending(row: &Value, interrupt: &Interrupt, ended: &dyn Fn(&Path)) -> Ran {
    let layout = laid_out(row);
    let calls = RefCell::new(Vec::new());
    let mut made = made_run(object(member(row, "ends")), &layout.2, &calls);
    let mut run = |loaded: &LoadedCases<'_>,
                   case: &Case,
                   source: &Path,
                   output: &Path,
                   quint: &OsStr,
                   workers: &Integer| {
        let end = made(loaded, case, source, output, quint, workers);
        ended(output);
        end
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = ran_by(
        row,
        &layout,
        START_BOUND,
        interrupt,
        &mut run,
        &mut stdout,
        &mut stderr,
    );
    drop(made);
    let (scratch, top, _) = layout;
    Ran {
        exit,
        stdout,
        stderr,
        calls: calls.take(),
        scratch,
        top,
    }
}

/// `row` run with a case runner that records SIGTERM as each case ends.
fn signalled_by_each_case(row: &Value) -> Ran {
    let interrupt = Interrupt::new();
    ran_ending(row, &interrupt, &|_| interrupt.record(libc::SIGTERM))
}

/// The names of the cases whose results the record of `ran` holds, in order.
fn passed(ran: &Ran) -> Vec<String> {
    let record = record(ran);
    array(record.get("results").unwrap())
        .iter()
        .map(|result| text(object(result).get("case").unwrap()).to_owned())
        .collect()
}

#[test]
fn a_signal_recorded_as_a_case_ends_is_read_where_every_case_passed_alone() {
    let failure = |ran: &Ran| record(ran).get("failure").cloned().unwrap();
    for name in [
        "an-incomplete-case-behind-a-passed-one",
        "an-interrupted-case",
        "a-failed-case-behind-a-passed-one",
    ] {
        let unsignalled = holds(name);
        let signalled = signalled_by_each_case(row(name));
        assert_ne!(unsignalled.exit, 0, "{name}");
        assert_eq!(signalled.exit, unsignalled.exit, "{name}");
        assert_eq!(signalled.calls, unsignalled.calls, "{name}");
        assert_eq!(signalled.stderr, unsignalled.stderr, "{name}");
        assert_eq!(failure(&signalled), failure(&unsignalled), "{name}");
        assert_eq!(passed(&unsignalled), ["a"], "{name}: the control arm");
        assert_eq!(
            passed(&signalled),
            ["a"],
            "{name}: the earlier result stays"
        );
    }
    let name = "the-record-names-no-run";
    let unsignalled = holds(name);
    assert_eq!(
        (unsignalled.exit, failure(&unsignalled)),
        (0, Value::Null),
        "the control arm"
    );
    let signalled = signalled_by_each_case(row(name));
    assert_eq!(signalled.exit, 128 + 15);
    assert_eq!(signalled.calls, ["a"]);
    let record = record(&signalled);
    assert_eq!(record.get("results"), Some(&Value::Array(Vec::new())));
    let failure = object(record.get("failure").unwrap());
    assert_eq!(
        text(failure.get("reason").unwrap()),
        "a: the runner stopped on a signal (exit 143)"
    );

    let name = "no-case-option-selects-every-case";
    assert_eq!(passed(&holds(name)), ["a", "b", "c"], "the control arm");
    let signalled = signalled_by_each_case(row(name));
    assert_eq!(signalled.exit, 128 + 15);
    assert_eq!(signalled.calls, ["a", "b", "c"]);
    assert_eq!(
        passed(&signalled),
        ["a", "b"],
        "the results ahead of the last stay"
    );
    let stopped = self::record(&signalled);
    assert_eq!(stopped.get("complete"), Some(&Value::Bool(false)));
    let failure = object(stopped.get("failure").unwrap());
    assert_eq!(text(failure.get("case").unwrap()), "c");
}

static LATE: Interrupt = Interrupt::new();

/// The clock's reading with SIGTERM recorded in [`LATE`]. `command` reads the clock once, behind
/// its last startup probe.
fn late_reading() -> SystemTime {
    LATE.record(libc::SIGTERM);
    reading()
}

#[test]
fn a_signal_recorded_behind_the_last_probe_ends_a_run_of_no_case_with_its_exit_and_no_record() {
    let name = "no-cases";
    let unsignalled = holds(name);
    assert_eq!(unsignalled.exit, 0, "the control arm");
    let complete = record(&unsignalled).get("complete").cloned();
    assert_eq!(complete, Some(Value::Bool(true)), "the control arm");

    let row = row(name);
    let layout = laid_out(row);
    let calls = RefCell::new(Vec::new());
    let mut run = made_run(object(member(row, "ends")), &layout.2, &calls);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    assert_eq!(LATE.recorded(), None, "no signal ahead of the run");
    let environ = environ_of(row, &layout.0);
    let setting = Setting {
        dispatch: &MADE_DISPATCH,
        environ: &environ,
        bound: START_BOUND,
        now: late_reading,
        interrupt: &LATE,
    };
    let args = args_of(row, &layout.0);
    let top = &layout.1.0;
    let exit = command(&setting, top, &args, &mut run, &mut out, &mut err);
    assert_eq!(LATE.recorded(), Some(libc::SIGTERM));
    assert_eq!((exit, err), (128 + 15, Vec::new()));
    let evidence = format!("Evidence: {}/out\n", scratch_text(&layout.0));
    assert_eq!(String::from_utf8(out).unwrap(), evidence);
    assert_eq!(calls.take(), Vec::<String>::new());
    let output = layout.0.0.join("out");
    assert_eq!(fs::read_dir(&output).unwrap().count(), 0, "no results.json");
}

#[test]
fn a_signal_recorded_during_a_failed_launch_outranks_the_start_s_sentence() {
    let environ = Environ::new();
    let interrupt = Interrupt::new();
    let setting = Setting {
        dispatch: &MADE_DISPATCH,
        environ: &environ,
        bound: START_BOUND,
        now: reading,
        interrupt: &interrupt,
    };
    let absent = || Err(io::Error::from_raw_os_error(libc::ENOENT));
    let launches = Cell::new(0);
    let probed_by = |launch: &dyn Fn()| {
        let args = ["-version".as_ref()];
        let mut err = Vec::new();
        let launch = &mut |_: &mut dyn FnMut(&mut Command) -> io::Result<()>| {
            launches.set(launches.get() + 1);
            launch();
            absent()
        };
        let ended = probed(
            &setting,
            &mut err,
            "java".as_ref(),
            &args,
            Streams::Joined,
            launch,
        );
        assert_eq!(err, Vec::<u8>::new());
        ended
    };
    let sentence = "java -version did not start: No such file or directory (os error 2)";
    let unsignalled = probed_by(&|| ());
    assert!(matches!(&unsignalled, Err(Stop::Failed(line)) if *line == sentence));
    let signalled = probed_by(&|| interrupt.record(libc::SIGTERM));
    assert!(matches!(signalled, Err(Stop::Signal(143))));
    assert_eq!(launches.get(), 2);
    let ahead = probed_by(&|| ());
    assert!(matches!(ahead, Err(Stop::Signal(143))));
    assert_eq!(launches.get(), 2, "a recorded signal launches nothing");
}

const RESULTS_TAKEN: &str = "quint-check: {scratch}/out/results.json: File exists (os error 17)\n";

/// The type of the entry at the results' name behind `ran`.
fn results_entry(ran: &Ran) -> fs::FileType {
    let path = ran.scratch.0.join("out/results.json");
    fs::symlink_metadata(path).unwrap().file_type()
}

#[test]
fn a_named_pipe_a_case_left_at_the_results_name_is_refused_and_stays_unopened() {
    let row = row("the-record-names-no-run");
    let control = ran_ending(row, &Interrupt::new(), &|_| ());
    assert_eq!(control.exit, 0, "the control arm");
    assert!(results_entry(&control).is_file(), "the control arm");

    // The read end held here lets an open of the pipe for writing return at once, so a run that
    // opens the pipe ends with its record in the pipe.
    let reader = RefCell::new(None);
    let piped = ran_ending(row, &Interrupt::new(), &|output| {
        let path = output.join("results.json");
        let name = CString::new(path.as_os_str().as_bytes()).unwrap();
        // SAFETY: `mkfifo` reads the NUL-terminated `name`, which outlives the call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0, "mkfifo: {}", io::Error::last_os_error());
        let mut nonblocking = fs::OpenOptions::new();
        nonblocking.read(true).custom_flags(libc::O_NONBLOCK);
        *reader.borrow_mut() = Some(nonblocking.open(&path).unwrap());
    });
    assert_eq!(piped.exit, 1);
    assert_eq!(masked(&piped, &piped.stderr), RESULTS_TAKEN);
    assert!(results_entry(&piped).is_fifo());
    let mut written = Vec::new();
    let mut reader = reader.take().expect("the case made the pipe");
    reader.read_to_end(&mut written).unwrap();
    assert_eq!(written, Vec::<u8>::new(), "the pipe holds no byte");
}

#[test]
fn a_link_a_case_left_at_the_results_name_is_refused_and_its_target_stays_as_it_was() {
    let row = row("the-record-names-no-run");
    let control = ran_ending(row, &Interrupt::new(), &|_| ());
    assert_eq!(control.exit, 0, "the control arm");
    assert!(results_entry(&control).is_file(), "the control arm");

    for kept in [Some("kept"), None] {
        let linked = ran_ending(row, &Interrupt::new(), &|output| {
            let target = output.with_file_name("elsewhere");
            if let Some(kept) = kept {
                fs::write(&target, kept).unwrap();
            }
            symlink(&target, output.join("results.json")).unwrap();
        });
        assert_eq!(linked.exit, 1, "target {kept:?}");
        assert_eq!(masked(&linked, &linked.stderr), RESULTS_TAKEN, "{kept:?}");
        assert!(results_entry(&linked).is_symlink(), "{kept:?}");
        let target = fs::read_to_string(linked.scratch.0.join("elsewhere")).ok();
        assert_eq!(target.as_deref(), kept, "the link's target stays as it was");
    }
}

#[test]
fn a_case_of_a_family_the_run_table_leaves_out_is_refused_by_name() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let loaded = DISPATCH.load_cases(&top.join("quint")).unwrap();
    let cases = roster(&loaded).unwrap_or_else(|_| panic!("the roster loads"));
    let [first, .., last] = cases.as_slice() else {
        panic!("the roster holds two cases")
    };
    let (first, last) = (first.fields(), last.fields());
    assert_ne!(first.family, last.family);
    let selected = [cases[0], cases[cases.len() - 1]];
    let table = [first.family.as_str(), last.family.as_str()];
    assert!(registered(&selected, false, &table).is_ok());
    let line = format!(
        "quint-check: error: {}: family {} is in no row of the run table\n",
        last.name, last.family
    );
    assert!(matches!(
        registered(&selected, false, &table[..1]),
        Err(Stop::Refused(2, text)) if text == line
    ));
    assert!(registered(&selected, true, &table[..1]).is_ok());
}

fn free(_: Option<&str>) -> Result<Vec<Case>, Refusal> {
    let mut fields = CaseFields::new("free");
    fields.family = "board".into();
    fields.command = super::super::Command::Typecheck;
    Ok(vec![Case::try_from(fields)?])
}

static FREE_MODULE: Module = Module {
    witness_model: None,
    cases: free,
};
static FREE: Family = Family {
    constants: &[],
    module: &FREE_MODULE,
    inputs: no_inputs,
    argv: no_argv,
    binds_traces: Traces::None,
};
static MIXED_DISPATCH: Dispatch = Dispatch(&[("board", &FREE), ("burst", &MADE)]);

const PREFIXED: &str = "prefixed.qnt";
static PREFIXED_MODULE: Module = Module {
    witness_model: Some(WitnessModel {
        file: PREFIXED,
        bare_names: false,
    }),
    cases: |_| Ok(Vec::new()),
};
static CLAIMS: Family = Family {
    constants: &[],
    module: &PREFIXED_MODULE,
    inputs: no_inputs,
    argv: no_argv,
    binds_traces: Traces::None,
};
static THREE_DISPATCH: Dispatch =
    Dispatch(&[("board", &FREE), ("burst", &MADE), ("claims", &CLAIMS)]);

/// `Witness` selects the contents of a model file for [`run_beside`].
#[derive(Clone, Copy)]
enum Witness {
    File(&'static str),
    Committed,
}

/// `Beside` holds the exit code, stderr, case calls and witness opens of a [`run_beside`].
type Beside = (u8, String, Vec<(String, bool)>, BTreeMap<String, usize>);

fn mixed_run(chosen: &[&str], witness: Witness) -> Beside {
    run_beside(&MIXED_DISPATCH, chosen, &[(MODEL, witness)])
}

fn run_beside(dispatch: &Dispatch, chosen: &[&str], models: &[(&str, Witness)]) -> Beside {
    let row = row("the-selection-keeps-the-cases-order");
    let (scratch, top, _) = laid_out(row);
    let source = top.0.join("quint");
    fs::remove_file(source.join(MODEL)).unwrap();
    for &(file, witness) in models {
        match witness {
            Witness::File(text) => fs::write(source.join(file), text).unwrap(),
            Witness::Committed => {
                let committed = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
                crate::quint_check::sweep_tests::restaged(&committed, file, &source).unwrap();
            }
        }
    }
    // The watch counts opens from the end of witness setup through the return of `command`.
    let mut opens = Opens::own(&source);
    let environ = environ_of(row, &scratch);
    let interrupt = Interrupt::new();
    let setting = Setting {
        dispatch,
        environ: &environ,
        bound: START_BOUND,
        now: reading,
        interrupt: &interrupt,
    };
    let at = |arg: &str| OsString::from(arg.replace("{scratch}", scratch_text(&scratch)));
    let cases = chosen.iter().flat_map(|&name| ["--case", name]);
    let args = ["--quint", "{scratch}/quint"].into_iter().chain(cases);
    let args = args.chain(["--output", "{scratch}/out"]);
    let args: Vec<OsString> = args.map(at).collect();
    let mut calls = Vec::new();
    let mut run =
        |loaded: &LoadedCases<'_>, case: &Case, _: &Path, _: &Path, _: &OsStr, _: &Integer| {
            let read = loaded.model("burst").is_some();
            calls.push((case.fields().name.clone(), read));
            End::Passed(Value::Null)
        };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = command(&setting, &top.0, &args, &mut run, &mut out, &mut err);
    (
        exit,
        String::from_utf8(err).unwrap(),
        calls,
        opens.counted(),
    )
}

#[track_caller]
fn assert_unknown(beside: Beside, name: &str, opens: &[(&str, usize)]) {
    let (exit, stderr, calls, opened) = beside;
    assert_eq!(exit, 2, "{stderr}");
    let refusal = format!("quint-check: error: unknown cases: ['{name}']\n");
    assert!(stderr.ends_with(&refusal), "{stderr}");
    assert_eq!(calls, []);
    assert_eq!(opened, counts(opens));
}

#[test]
fn a_run_that_names_no_case_of_a_witness_family_opens_no_witness_file() {
    let (exit, stderr, calls, opened) = mixed_run(&["free"], Witness::File("a\nb\n"));
    assert_eq!(exit, 0, "{stderr}");
    assert_eq!(calls, [("free".to_owned(), false)]);
    assert_eq!(opened, counts(&[]));

    // The control names a case of the witness family, and its load opens the model once.
    let (exit, stderr, calls, opened) = mixed_run(&["b"], Witness::File("a\nb\n"));
    assert_eq!(exit, 0, "{stderr}");
    assert_eq!(calls, [("b".to_owned(), true)]);
    assert_eq!(opened, counts(&[(MODEL, 1)]));
}

#[test]
fn a_misspelt_case_of_a_family_without_a_model_is_refused_and_opens_no_witness_file() {
    let model = Witness::File("a\nb\n");
    let refused = mixed_run(&["free", "board-typo"], model);
    assert_unknown(refused, "board-typo", &[]);
    let control = mixed_run(&["free", "burst-typo"], model);
    assert_unknown(control, "burst-typo", &[(MODEL, 1)]);
}

#[test]
fn a_misspelt_bare_case_is_refused_once_the_models_that_declare_bare_names_are_read() {
    let models = [
        (MODEL, Witness::File("a\nb\n")),
        (PREFIXED, Witness::File("")),
    ];
    let refused = run_beside(&THREE_DISPATCH, &["free", "typo"], &models);
    assert_unknown(refused, "typo", &[(MODEL, 1)]);
    let control = run_beside(&THREE_DISPATCH, &["claims-typo"], &models);
    assert_unknown(control, "claims-typo", &[(PREFIXED, 1)]);
}

#[test]
fn a_misspelt_bare_case_beside_the_committed_models_is_refused_once_the_session_model_is_read() {
    let file = |(_, family): &(&str, &Family)| Some(family.module.witness_model?.file);
    let committed = |file| (file, Witness::Committed);
    let models: Vec<_> = DISPATCH.0.iter().filter_map(file).map(committed).collect();
    let chosen = &["tenure-typecheck", "reach-witnessNope"];
    let refused = run_beside(&DISPATCH, chosen, &models);
    assert_unknown(refused, "reach-witnessNope", &[("session.qnt", 1)]);
    let control = run_beside(&DISPATCH, &["extent-typo"], &models);
    assert_unknown(control, "extent-typo", &[("extent.qnt", 1)]);
}

#[test]
fn a_case_name_that_two_listed_modules_generate_is_refused_and_a_run_of_one_holder_runs_it() {
    // The witness model and `board` both supply the case `free`.
    let shared = Witness::File("free\nb\n");
    for chosen in [&[][..], &["free", "b"], &["b"]] {
        let (exit, stderr, calls, opened) = mixed_run(chosen, shared);
        assert_eq!(exit, 1, "{chosen:?}: {stderr}");
        assert!(
            stderr.ends_with("duplicate case free\n"),
            "{chosen:?}: {stderr}"
        );
        assert_eq!(calls, [], "{chosen:?}");
        assert_eq!(opened, counts(&[(MODEL, 1)]), "{chosen:?}");
    }
    let (exit, stderr, calls, opened) = mixed_run(&["free"], shared);
    assert_eq!(exit, 0, "{stderr}");
    assert_eq!(calls, [("free".to_owned(), false)]);
    assert_eq!(opened, counts(&[]));
}

fn with_quint(given: &str) -> Value {
    let mut row = row("the-record-names-no-run").clone();
    let Value::Object(fields) = &mut row else {
        panic!("a row is an object")
    };
    let args = ["--quint", given, "--output", "{scratch}/out"];
    let args = args.map(|word| Value::String(Text::from(word)));
    fields.insert("args", Value::Array(args.to_vec()));
    row
}

fn refused_ahead_of_the_first_case(row: &Value, layout: (Scratch, Scratch, String), wanted: &str) {
    let ran = ran_in(row, layout, START_BOUND);
    assert_eq!(ran.exit, 1, "{wanted}");
    assert_eq!(
        masked(&ran, &ran.stderr),
        format!("quint-check: {wanted}\n")
    );
    assert_eq!(ran.calls, Vec::<String>::new(), "{wanted}: no case starts");
    let output = ran.scratch.0.join("out");
    let left = fs::read_dir(&output).unwrap().count();
    assert_eq!(left, 0, "{wanted}: no results.json");
}

const DECLARES: &str = "verification/quint/expected.json declares";

#[test]
fn a_program_that_reports_no_pinned_version_is_refused_ahead_of_the_first_case() {
    for (answer, reported) in [
        (
            "echo 'true (GNU coreutils) 8.32'",
            "true (GNU coreutils) 8.32",
        ),
        ("echo 0.32.0", "0.32.0"),
        ("echo 0.33.0-rc.1", "0.33.0-rc.1"),
        (":", ""),
    ] {
        let row = with_standin("quint", &format!("#!/bin/sh\n{answer}\n"));
        let wanted =
            format!("{{scratch}}/quint reports version '{reported}' and {DECLARES} 0.33.0");
        refused_ahead_of_the_first_case(&row, laid_out(&row), &wanted);
    }
}

#[test]
fn a_program_of_the_pinned_version_runs_its_cases_under_any_file_name() {
    let quint = member(member(row("the-record-names-no-run"), "standins"), "quint");
    let named = with_quint("{scratch}/bin/checker");
    let row = keyed(&named, "standins", "bin/checker", quint.clone());
    let ran = ran_within(&row, START_BOUND);
    assert_eq!((ran.exit, masked(&ran, &ran.stderr)), (0, String::new()));
    assert_eq!(ran.calls, ["a"]);
    let results = fs::read_to_string(ran.scratch.0.join("out/results.json")).unwrap();
    let Ok(Value::Object(results)) = parse_unique(&results) else {
        panic!("the results are a JSON object")
    };
    assert_eq!(results.get("complete"), Some(&Value::Bool(true)));
    assert_eq!(results.get("quint"), Some(&Value::String("0.33.0".into())));
}

#[test]
fn a_path_that_names_no_executable_file_is_refused_with_the_sentence_on_quint() {
    let plain = Value::String("#!/bin/sh\necho 0.33.0\n".into());
    let plain = keyed(&with_quint("{scratch}/plain"), "entries", "plain", plain);
    for (row, reason) in [
        (with_quint(""), "'': the path is empty"),
        (
            with_quint("{scratch}/bin"),
            "'{scratch}/bin': it is a directory",
        ),
        (plain, "'{scratch}/plain': it is no executable file"),
    ] {
        let wanted = format!("Quint was not found at {reason}");
        refused_ahead_of_the_first_case(&row, laid_out(&row), &wanted);
    }
}

#[test]
fn java_is_held_to_the_declared_release_by_its_number() {
    let declared = Text::from("21.0.12.1");
    let answer = |version: &str| {
        format!("openjdk version \"{version}\" 2026-01-20 LTS\nOpenJDK Runtime Environment\n")
    };
    for version in ["21", "21.0.4", "21.0.12.1", "25", "25.0.1", "100.0.2"] {
        assert!(released(&answer(version), &declared).is_ok(), "{version}");
    }
    let refused = |runtime: &str, version: &str| {
        let Err(Stop::Failed(sentence)) = released(runtime, &declared) else {
            panic!("{version} is refused")
        };
        let wanted = format!(
            "java reports version '{version}' and {DECLARES} 21.0.12.1: the models run under \
             Java 21 or later"
        );
        assert_eq!(sentence.to_str(), Some(wanted.as_str()));
    };
    for version in ["17.0.12", "9.0.4", "1.8.0_402", "20.0.2", "", "abc", "-21"] {
        refused(&answer(version), version);
    }
    refused("openjdk version \"21.0.4\n", "21.0.4");
    let noted = "Picked up JAVA_TOOL_OPTIONS: -Xmx1g\nopenjdk version \"17.0.12\" 2024-07-16\n";
    refused(noted, "17.0.12");
}

#[test]
fn a_java_below_the_declared_release_is_refused_ahead_of_the_first_case() {
    let java = |line: &str| with_standin("bin/java", &format!("#!/bin/sh\necho '{line}' >&2\n"));
    let old = java("openjdk version \"17.0.12\" 2024-07-16 LTS");
    let wanted = format!(
        "java reports version '17.0.12' and {DECLARES} 21.0.12.1: the models run under Java 21 \
         or later"
    );
    refused_ahead_of_the_first_case(&old, laid_out(&old), &wanted);
    let new = java("openjdk version \"25\" 2025-09-16 LTS");
    let ran = ran_within(&new, START_BOUND);
    assert_eq!((ran.exit, masked(&ran, &ran.stderr)), (0, String::new()));
    assert_eq!(ran.calls, ["a"]);
}

#[test]
fn a_registry_that_declares_no_version_is_refused_ahead_of_the_first_case() {
    let row = row("the-record-names-no-run");
    let unread = "unreadable {top}/verification/quint/expected.json: No such file or directory \
                  (os error 2)";
    for (held, wanted) in [
        (None, unread.to_owned()),
        (
            Some("{\"quint\": {\"version\": \"0.33.0\"}, \"java\": {}}\n"),
            format!("{DECLARES} no version of java as a string"),
        ),
        (
            Some("{\"quint\": {\"version\": 0.33}, \"java\": {\"version\": \"21\"}}\n"),
            format!("{DECLARES} no version of quint as a string"),
        ),
        (
            Some(
                "{\"quint\": {\"version\": \"0.33.0\\ud800\"}, \"java\": {\"version\": \"21\"}}\n",
            ),
            format!("{DECLARES} no version of quint as a string"),
        ),
        (
            Some("{\"quint\": {\"version\": \"0.33.0\"}, \"java\": {\"version\": \"v21\"}}\n"),
            format!("{DECLARES} the Java version 'v21', which opens with no release number"),
        ),
    ] {
        let layout = laid_out(row);
        let registry = layout.1.0.join("verification/quint/expected.json");
        match held {
            None => fs::remove_file(&registry).unwrap(),
            Some(text) => fs::write(&registry, text).unwrap(),
        }
        refused_ahead_of_the_first_case(row, layout, &wanted);
    }
}

#[test]
fn the_versions_a_run_is_held_to_are_the_ones_the_registry_declares() {
    let declared = "{\"quint\": {\"version\": \"0.34.1\"}, \"java\": {\"version\": \"25.0.1\"}}\n";
    let declaring = |row: &Value| {
        let layout = laid_out(row);
        fs::write(
            layout.1.0.join("verification/quint/expected.json"),
            declared,
        )
        .unwrap();
        layout
    };
    let pinned = row("the-record-names-no-run");
    let wanted = format!("{{scratch}}/quint reports version '0.33.0' and {DECLARES} 0.34.1");
    refused_ahead_of_the_first_case(pinned, declaring(pinned), &wanted);
    let quint = with_standin("quint", "#!/bin/sh\necho 0.34.1\n");
    let wanted = format!(
        "java reports version '21.0.12' and {DECLARES} 25.0.1: the models run under Java 25 or \
         later"
    );
    refused_ahead_of_the_first_case(&quint, declaring(&quint), &wanted);
    let java = "#!/bin/sh\necho 'openjdk version \"25.0.1\" 2025-10-21 LTS' >&2\n";
    let both = keyed(&quint, "standins", "bin/java", Value::String(java.into()));
    let ran = ran_in(&both, declaring(&both), START_BOUND);
    assert_eq!((ran.exit, masked(&ran, &ran.stderr)), (0, String::new()));
    assert_eq!(ran.calls, ["a"]);
    let results = fs::read_to_string(ran.scratch.0.join("out/results.json")).unwrap();
    let Ok(Value::Object(results)) = parse_unique(&results) else {
        panic!("the results are a JSON object")
    };
    assert_eq!(results.get("quint"), Some(&Value::String("0.34.1".into())));
}

#[test]
fn a_run_without_quint_home_names_the_place_of_quint_s_download_on_standard_error() {
    let held = row("the-record-names-no-run");
    let unset = keyed(held, "environment", "QUINT_HOME", Value::Null);
    let home = Value::String("{scratch}/home".into());
    let homed = keyed(&unset, "environment", "HOME", home);
    for (row, place) in [
        (&homed, "{scratch}/home/.quint"),
        (&unset, ".quint of the home directory"),
    ] {
        let ran = ran_within(row, START_BOUND);
        let wanted = format!(
            "quint-check: QUINT_HOME is unset, so Quint keeps Apalache in {place} and downloads \
             it there where it is absent\n"
        );
        assert_eq!((ran.exit, masked(&ran, &ran.stderr)), (0, wanted));
        assert_eq!(ran.calls, ["a"]);
    }
    let ran = ran_within(held, START_BOUND);
    assert_eq!((ran.exit, ran.stderr), (0, Vec::new()));
}
