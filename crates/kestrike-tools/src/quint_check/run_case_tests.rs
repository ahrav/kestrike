use std::collections::BTreeMap;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use super::super::*;
use super::{gone, unhex};
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Value};
use crate::paths::tests::Scratch;
use crate::quint_check::case_tests::{array, object, text};
use crate::quint_check::{CaseFields, DISPATCH, Settings, recorded_tests};
use crate::red_green::tree::blob_id;

const DOCUMENT: &str = include_str!("run_case_recorded.json");

static ROWS: LazyLock<Vec<Value>> =
    LazyLock::new(|| recorded_tests::rows(DOCUMENT, "rows").unwrap());
static HEAD: LazyLock<json::Object> = LazyLock::new(|| {
    let Value::Object(document) = json::parse_unique(DOCUMENT).unwrap() else {
        panic!("the document is an object")
    };
    object(document.get("recorded").unwrap()).clone()
});
static SECONDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\d+\.\d+s\)").unwrap());

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../quint")
        .canonicalize()
        .unwrap()
}

fn row(name: &str) -> &'static json::Object {
    let found = ROWS
        .iter()
        .find(|row| text(object(row).get("name").unwrap()) == name);
    object(found.unwrap_or_else(|| panic!("no row {name}")))
}

fn command_of(word: &str) -> Command {
    match word {
        "tlc" => Command::Tlc,
        "typecheck" => Command::Typecheck,
        "replay" => Command::Replay,
        "simulate" => Command::Simulate,
        other => panic!("no command {other}"),
    }
}

/// The run of one row's case through `run_case`, with the stand-ins of the head, and the masked
/// texts it left.
struct Made {
    end: End,
    lines: String,
    tree: Option<Vec<String>>,
    files: BTreeMap<String, (Vec<u8>, u32)>,
    port: Option<u64>,
}

fn made(name: &str) -> Made {
    let row = row(name);
    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let fields = object(row.get("fields").unwrap());
    let wanted = text(row.get("case").unwrap());
    let settings = object(fields.get("settings").unwrap());
    let listed = loaded
        .cases()
        .iter()
        .find(|case| case.fields().name == wanted);
    let case = match listed {
        Some(case) if settings.is_empty() => case.clone(),
        _ => {
            let mut made = CaseFields::new(wanted);
            made.command = command_of(text(fields.get("command").unwrap()));
            let mut given = Settings::default();
            for (key, value) in settings.iter() {
                given.insert(key.to_string(), text(value).to_owned());
            }
            made.settings = given;
            Case::try_from(made).unwrap()
        }
    };
    let standins = Scratch::new("quint-standins");
    DirBuilder::new()
        .mode(0o700)
        .create(standins.0.join("bin"))
        .unwrap();
    for (file, body) in object(HEAD.get("standins").unwrap()).iter() {
        script(&standins.0.join(file.to_string()), text(body));
    }
    let output = Scratch::new("quint-output");
    if row.get("premade") == Some(&Value::Bool(true)) {
        DirBuilder::new()
            .mode(0o700)
            .create(output.0.join(wanted))
            .unwrap();
    }
    let mut environ: Environ = std::env::vars_os().collect();
    let mut path = standins.0.join("bin").into_os_string();
    path.push(":/usr/bin:/bin");
    environ::set(&mut environ, "PATH", path);
    environ::set(&mut environ, "TMPDIR", "/nonexistent-scratch".into());
    if row.get("path") == Some(&Value::Bool(false)) {
        environ::remove(&mut environ, "PATH");
    }
    let interrupt = Interrupt::new();
    let runner = Runner {
        environ: &environ,
        interrupt: &interrupt,
        seconds: CASE_SECONDS,
        grace: KILL_GRACE,
    };
    let quint = standins.0.join(text(row.get("quint").unwrap()));
    let mut out = Vec::new();
    let workers = Integer::from(3u64);
    let end = run_case(
        &runner,
        &loaded,
        &case,
        &source,
        &output.0,
        quint.as_os_str(),
        &workers,
        &mut out,
    );
    let port = match &end {
        End::Passed(Value::Object(result)) => match result.get("port") {
            Some(Value::Integer(port)) => Some(port.to_string().parse().unwrap()),
            _ => None,
        },
        _ => None,
    };
    let mask = masker(&output.0, &standins.0, source.parent().unwrap(), port);
    let directory = output.0.join(wanted);
    let tree = directory.exists().then(|| listed_tree(&directory));
    let mut files = BTreeMap::new();
    for entry in tree.iter().flatten().filter(|entry| !entry.ends_with('/')) {
        let path = directory.join(entry);
        let bytes = mask(&fs::read(&path).unwrap());
        let mode = fs::symlink_metadata(&path).unwrap().permissions().mode() & 0o7777;
        files.insert(entry.clone(), (bytes, mode));
    }
    let lines = String::from_utf8(mask(&out)).unwrap();
    if let End::Passed(Value::Object(result)) = &end {
        let seconds = crate::python::repr(result.get("seconds").unwrap());
        let shown = format!("PASS {wanted} ({seconds}s)\n");
        assert!(lines.ends_with(&shown), "{name}: {lines}");
    }
    let lines = SECONDS.replace_all(&lines, "(<seconds>s)").into_owned();
    let end = masked_end(end, &mask);
    Made {
        end,
        lines,
        tree,
        files,
        port,
    }
}

fn masker(
    output: &Path,
    standins: &Path,
    top: &Path,
    port: Option<u64>,
) -> impl Fn(&[u8]) -> Vec<u8> {
    let mut pairs: Vec<(Vec<u8>, &[u8])> = vec![
        (output.as_os_str().as_bytes().to_vec(), b"<output>"),
        (standins.as_os_str().as_bytes().to_vec(), b"<standins>"),
        (top.as_os_str().as_bytes().to_vec(), b"<top>"),
    ];
    if let Some(port) = port {
        pairs.push((
            format!("127.0.0.1:{port}").into_bytes(),
            b"127.0.0.1:<port>",
        ));
    }
    move |bytes: &[u8]| {
        let mut masked = bytes.to_vec();
        for (old, new) in &pairs {
            masked = replaced(&masked, old, new);
        }
        masked
    }
}

fn replaced(bytes: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(old) {
            out.extend_from_slice(new);
            at += old.len();
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

fn listed_tree(directory: &Path) -> Vec<String> {
    let mut names = Vec::new();
    let mut open = vec![directory.to_owned()];
    while let Some(at) = open.pop() {
        for entry in fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(directory).unwrap().display().to_string();
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                names.push(format!("{name}/"));
                open.push(path);
            } else {
                names.push(name);
            }
        }
    }
    names.sort();
    names
}

fn masked_end(end: End, mask: &dyn Fn(&[u8]) -> Vec<u8>) -> End {
    let masked = |sentence: String| String::from_utf8(mask(sentence.as_bytes())).unwrap();
    match end {
        End::Passed(Value::Object(mut result)) => {
            let Some(Value::Float(seconds)) = result.get("seconds") else {
                panic!("the seconds are a float")
            };
            assert!(*seconds >= 0.0);
            result.insert("seconds", Value::String("<seconds>".into()));
            if let Some(Value::Integer(port)) = result.get("port") {
                assert!(*port > Integer::from(0u64) && *port < Integer::from(65536u64));
                result.insert("port", Value::String("<port>".into()));
            }
            let shown = masked(json::dump(&Value::Object(result)));
            End::Passed(json::parse_unique(&shown).unwrap())
        }
        End::Incomplete(sentence) => End::Incomplete(masked(sentence)),
        End::Failed(sentence) => End::Failed(masked(sentence)),
        other => other,
    }
}

fn recorded_end(row: &json::Object) -> End {
    let end = object(row.get("end").unwrap());
    let sentence = || text(end.get("text").unwrap()).to_owned();
    match text(end.get("kind").unwrap()) {
        "passed" => End::Passed(row.get("result").unwrap().clone()),
        "incomplete" => End::Incomplete(sentence()),
        _ => End::Failed(sentence()),
    }
}

fn recorded_tree(row: &json::Object) -> Option<Vec<String>> {
    match row.get("tree").unwrap() {
        Value::Null => None,
        names => Some(
            array(names)
                .iter()
                .map(|name| text(name).to_owned())
                .collect(),
        ),
    }
}

fn compared(name: &str, made: &Made, lines: &str, tree: Option<Vec<String>>) {
    let row = row(name);
    assert_eq!(made.lines, lines, "{name}: lines");
    assert_eq!(made.tree, tree, "{name}: tree");
    let files = object(row.get("files").unwrap());
    let kept = |file: &String| made.tree.iter().flatten().any(|entry| entry == file);
    let recorded: Vec<_> = files
        .iter()
        .filter(|(file, _)| kept(&file.to_string()))
        .collect();
    assert_eq!(made.files.len(), recorded.len(), "{name}: files");
    for (file, recorded) in recorded {
        let recorded = object(recorded);
        let (bytes, mode) = &made.files[&file.to_string()];
        let want = unhex(text(recorded.get("bytes").unwrap()));
        assert_eq!(bytes, &want, "{name}: {file}");
        if *file == "bin/quint" {
            assert_eq!(text(recorded.get("mode").unwrap()), "0o755");
            assert_eq!(*mode, 0o755, "{name}: the shim's mode");
        }
    }
}

fn holds(name: &str) -> Made {
    let row = row(name);
    let made = made(name);
    compared(
        name,
        &made,
        text(row.get("lines").unwrap()),
        recorded_tree(row),
    );
    assert_eq!(made.end, recorded_end(row), "{name}: end");
    made
}

fn differs(name: &str, sentence: &str, class: &str) -> Made {
    let row = row(name);
    let made = made(name);
    compared(
        name,
        &made,
        text(row.get("lines").unwrap()),
        recorded_tree(row),
    );
    let end = object(row.get("end").unwrap());
    assert_eq!(
        text(end.get("class").unwrap()),
        class,
        "{name}: the script's class"
    );
    assert_eq!(made.end, End::Failed(sentence.to_owned()), "{name}: end");
    made
}

fn result(made: &Made) -> &json::Object {
    let End::Passed(result) = &made.end else {
        panic!("a passed case")
    };
    object(result)
}

#[test]
fn a_typecheck_a_tlc_case_and_the_connect_replay_write_the_script_s_files_lines_and_result() {
    for name in ["typecheck", "tlc", "replay"] {
        let made = holds(name);
        let members: Vec<String> = result(&made)
            .iter()
            .map(|(key, _)| key.to_string())
            .collect();
        assert_eq!(
            members[..7],
            [
                "case",
                "command",
                "expected",
                "returncode",
                "seconds",
                "port",
                "constants"
            ]
        );
        assert_eq!(members.last().map(String::as_str), Some("inputs"));
        assert_eq!(made.port.is_some(), name == "tlc");
    }
}

#[test]
fn each_incomplete_status_is_the_sentence_with_the_log_unread() {
    for status in [-15, -9, 124, 130, 137, 143] {
        let made = holds(&format!("exit{status}"));
        let sentence = format!("typecheck: incomplete command exit {status}");
        assert_eq!(made.end, End::Incomplete(sentence));
        assert!(!made.lines.contains("PASS"));
    }
}

#[test]
fn the_apalache_directory_is_removed_behind_a_pass_and_behind_an_incomplete_status() {
    for name in ["apalache", "apalache-incomplete"] {
        let made = holds(name);
        let tree = made.tree.unwrap();
        assert!(
            tree.iter().all(|entry| !entry.starts_with("_apalache-out")),
            "{name}"
        );
    }
}

#[test]
fn each_digest_is_of_the_input_as_it_stands_behind_the_run() {
    let changed = holds("changes-input");
    let plain = holds("typecheck");
    let digest = |made: &Made| {
        let inputs = object(result(made).get("inputs").unwrap());
        text(inputs.get("session.qnt").unwrap()).to_owned()
    };
    assert_ne!(digest(&changed), digest(&plain));
    let (written, _) = &changed.files["session.qnt"];
    assert_eq!(digest(&changed), crate::python::hexdigest(written));
}

#[test]
fn a_mismatch_and_the_dispatch_s_refusals_end_with_the_script_s_sentences() {
    for name in ["mismatch", "settings", "unknown-setting"] {
        holds(name);
    }
}

#[test]
fn the_stated_differences_end_with_one_sentence_where_the_script_raises() {
    differs(
        "undecoded",
        "typecheck: <output>/typecheck/quint.log: invalid utf-8 sequence of 1 bytes from index 1",
        "UnicodeDecodeError",
    );
    differs(
        "exists",
        "typecheck: <output>/typecheck: File exists (os error 17)",
        "FileExistsError",
    );
    differs(
        "no-path",
        "connect-replay: the environment holds no PATH",
        "KeyError",
    );
    differs(
        "unstarted",
        "typecheck: <standins>/absent cannot be started: No such file or directory (os error 2)",
        "FileNotFoundError",
    );
    let name = "simulate-no-invariant";
    let row = row(name);
    let made = made(name);
    let mut tree = recorded_tree(row).unwrap();
    tree.retain(|entry| entry != "quint.log");
    compared(name, &made, "", Some(tree));
    assert_eq!(
        text(object(row.get("end").unwrap()).get("class").unwrap()),
        "TypeError"
    );
    assert_eq!(
        made.end,
        End::Failed("sim: simulate needs an invariant".into())
    );
}

#[test]
fn the_recording_names_the_tree_s_runner_and_models() {
    assert_eq!(text(HEAD.get("python").unwrap()), "3.9.25");
    let blobs = recorded_tests::blobs(DOCUMENT).unwrap();
    let top = source().parent().unwrap().to_owned();
    for (path, blob) in &blobs {
        let bytes = fs::read(top.join(path)).unwrap();
        assert_eq!(&blob_id::<sha1::Sha1>(&bytes), blob, "{path}");
    }
    assert!(blobs.iter().any(|(path, _)| path == "quint/check.py"));
    assert!(!DOCUMENT.contains("/home/") && !DOCUMENT.contains("/data/"));
}

struct Own {
    end: End,
    lines: String,
    output: Scratch,
    _standins: Scratch,
}

fn own(case: &Case, quint: &str, seconds: u64, interrupt: &Interrupt) -> Own {
    let mut out = Vec::new();
    let (end, output, standins) = own_through(case, quint, seconds, interrupt, &mut out);
    Own {
        end,
        lines: String::from_utf8(out).unwrap(),
        output,
        _standins: standins,
    }
}

fn own_through(
    case: &Case,
    quint: &str,
    seconds: u64,
    interrupt: &Interrupt,
    out: &mut dyn io::Write,
) -> (End, Scratch, Scratch) {
    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let standins = Scratch::new("quint-standins");
    let program = standins.0.join("quint");
    script(&program, quint);
    let output = Scratch::new("quint-output");
    let environ: Environ = std::env::vars_os().collect();
    let runner = Runner {
        environ: &environ,
        interrupt,
        seconds,
        grace: Duration::from_secs(1),
    };
    let workers = Integer::from(1u64);
    let end = run_case(
        &runner,
        &loaded,
        case,
        &source,
        &output.0,
        program.as_os_str(),
        &workers,
        out,
    );
    (end, output, standins)
}

/// `Signals` records SIGTERM in `interrupt` whenever the buffer passed to `write` starts with the
/// prefix configured in `at`.
struct Signals<'a> {
    interrupt: &'a Interrupt,
    at: Option<&'static str>,
    lines: Vec<u8>,
}

impl io::Write for Signals<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.at.is_some_and(|at| bytes.starts_with(at.as_bytes())) {
            self.interrupt.record(libc::SIGTERM);
        }
        self.lines.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_signal_recorded_behind_the_command_s_end_stops_the_case_ahead_of_its_result() {
    let case = typecheck("late", None);
    let quint = "#!/bin/sh\nexit 0\n";
    let ended = |at| {
        let interrupt = Interrupt::new();
        let mut out = Signals {
            interrupt: &interrupt,
            at,
            lines: Vec::new(),
        };
        let (end, _output, _standins) = own_through(&case, quint, 600, &interrupt, &mut out);
        let lines = String::from_utf8(out.lines).unwrap();
        (
            end,
            SECONDS.replace_all(&lines, "(<seconds>s)").into_owned(),
        )
    };
    let lines = "RUN  late\nPASS late (<seconds>s)\n";
    let (quiet, said) = ended(None);
    assert!(matches!(quiet, End::Passed(_)), "{quiet:?}");
    assert_eq!(said, lines);
    assert_eq!(ended(Some("PASS")), (End::Stopped(143), lines.to_owned()));
}

fn listed(name: &str) -> Case {
    let loaded = DISPATCH.load_cases(&source()).unwrap();
    let found = loaded
        .cases()
        .iter()
        .find(|case| case.fields().name == name);
    found.unwrap().clone()
}

fn typecheck(name: &str, deadline: Option<Integer>) -> Case {
    let mut fields = CaseFields::new(name);
    fields.command = Command::Typecheck;
    fields.deadline = deadline;
    Case::try_from(fields).unwrap()
}

const SLEEPER: &str =
    "#!/bin/sh\necho \"$*\" > args\necho $$ > pids\nsleep 60 &\necho $! >> pids\nwait\n";

fn pids(directory: &Path) -> Vec<u32> {
    let read = fs::read_to_string(directory.join("pids")).unwrap();
    read.lines().map(|line| line.parse().unwrap()).collect()
}

#[test]
fn a_case_with_no_deadline_runs_under_the_runner_s_seconds_and_ends_as_the_sentence_with_124() {
    let case = typecheck("deadline", None);
    let ran = own(&case, SLEEPER, 1, &Interrupt::new());
    let sentence = "deadline: incomplete command exit 124".to_owned();
    assert_eq!(ran.end, End::Incomplete(sentence));
    assert_eq!(ran.lines, "RUN  deadline\n");
    let directory = ran.output.0.join("deadline");
    let started = pids(&directory);
    assert_eq!(started.len(), 2);
    assert!(started.into_iter().all(gone));
}

#[test]
fn a_declared_deadline_stands_in_the_place_of_the_runner_s_seconds() {
    let case = typecheck("declared", Some(Integer::from(1u64)));
    let at = std::time::Instant::now();
    let ran = own(&case, SLEEPER, 600, &Interrupt::new());
    assert_eq!(
        ran.end,
        End::Incomplete("declared: incomplete command exit 124".into())
    );
    assert!(at.elapsed() < Duration::from_secs(30));
    assert!(pids(&ran.output.0.join("declared")).into_iter().all(gone));
    let safety = listed("safety");
    assert_eq!(safety.fields().deadline, Some(Integer::from(5400u64)));
}

#[test]
fn the_deadline_s_states_read_as_the_script_s_timer() {
    let integer = |negative, digits| Integer::from_digits(negative, digits);
    let at = |declared| deadline(&typecheck("d", declared), 1100);
    assert_eq!(at(None), Duration::from_secs(1100));
    assert_eq!(at(integer(false, "0")), Duration::from_secs(1100));
    assert_eq!(at(integer(false, "1")), Duration::from_secs(1));
    assert_eq!(at(integer(false, "5400")), Duration::from_secs(5400));
    assert_eq!(at(integer(true, "1")), Duration::ZERO);
    let past = "1".repeat(30);
    assert_eq!(at(integer(false, &past)), Duration::from_secs(u64::MAX));
    let timer = Duration::from_secs(9_223_372_036);
    assert_eq!(at(integer(false, "9223372036")), timer);
    let unbounded = Duration::from_secs(u64::MAX);
    assert_eq!(at(integer(false, "9223372037")), unbounded);
    assert_eq!(deadline(&typecheck("d", None), 9_223_372_037), unbounded);
}

#[test]
fn a_deadline_below_zero_stops_the_case_at_its_start() {
    let case = typecheck("negative", Integer::from_digits(true, "5"));
    let ran = own(&case, "#!/bin/sh\nsleep 60\n", 600, &Interrupt::new());
    assert_eq!(
        ran.end,
        End::Incomplete("negative: incomplete command exit 124".into())
    );
}

#[test]
fn a_signal_ends_the_case_with_its_code_and_no_result() {
    let interrupt = Interrupt::new();
    let marks = Scratch::new("quint-marks");
    let args = marks.0.join("args");
    let quint = format!(
        "#!/bin/sh\nmkdir _apalache-out\necho \"$*\" > {0}.new\nmv {0}.new {0}\nsleep 60 &\nwait\n",
        quoted(args.as_os_str()).to_str().unwrap()
    );
    let case = listed("progress");
    let (ran, held) = std::thread::scope(|scope| {
        let held = scope.spawn(|| {
            let limit = std::time::Instant::now() + Duration::from_secs(30);
            while !args.exists() && std::time::Instant::now() < limit {
                std::thread::sleep(Duration::from_millis(10));
            }
            let port = endpoint(&args);
            let bound = std::net::UdpSocket::bind(("127.0.0.1", port));
            interrupt.record(libc::SIGTERM);
            bound.map(drop).map_err(|error| error.kind())
        });
        let ran = own(&case, &quint, 600, &interrupt);
        (ran, held.join().unwrap())
    });
    assert_eq!(ran.end, End::Stopped(143));
    assert_eq!(ran.lines, "RUN  progress\n");
    assert_eq!(held, Err(io::ErrorKind::AddrInUse));
    let directory = ran.output.0.join("progress");
    assert!(directory.join("quint.log").exists());
    assert!(directory.join("_apalache-out").is_dir());
    let port = endpoint(&args);
    assert_ne!(port, 0);
    // A child that another test thread forks holds a copy of the claim's socket until its `execve`
    // closes it, so `port` can remain bound after the case ends.
    let rebinds = (0..500).any(|_| {
        let bound = std::net::UdpSocket::bind(("127.0.0.1", port)).is_ok();
        if !bound {
            std::thread::sleep(Duration::from_millis(2));
        }
        bound
    });
    assert!(rebinds, "the claim on {port} is released at the case's end");
}

fn endpoint(args: &Path) -> u16 {
    let words = fs::read_to_string(args).unwrap();
    let endpoint = words
        .split(' ')
        .find_map(|word| word.strip_prefix("127.0.0.1:"));
    endpoint.unwrap().trim().parse().unwrap()
}

#[test]
fn an_incomplete_status_leaves_a_log_outside_utf8_unread_and_removes_the_apalache_directory() {
    let case = typecheck("undecoded", None);
    let quint = "#!/bin/sh\nmkdir _apalache-out\nprintf 'a\\377b'\nexit 124\n";
    let ran = own(&case, quint, 600, &Interrupt::new());
    let sentence = "undecoded: incomplete command exit 124".to_owned();
    assert_eq!(ran.end, End::Incomplete(sentence));
    let directory = ran.output.0.join("undecoded");
    assert_eq!(fs::read(directory.join("quint.log")).unwrap(), b"a\xffb");
    assert!(!directory.join("_apalache-out").exists());
}

#[test]
fn the_pass_line_shows_the_measured_seconds_of_the_result() {
    let case = typecheck("slept", None);
    let ran = own(&case, "#!/bin/sh\nsleep 0.3\n", 600, &Interrupt::new());
    let End::Passed(Value::Object(result)) = &ran.end else {
        panic!("a passed case: {:?}", ran.end)
    };
    let seconds = result.get("seconds").unwrap();
    let Value::Float(measured) = seconds else {
        panic!("the seconds are a float")
    };
    assert!((0.3..30.0).contains(measured), "{measured}");
    assert_eq!((measured * 100.0).round() / 100.0, *measured);
    let shown = crate::python::repr(seconds);
    assert_eq!(ran.lines, format!("RUN  slept\nPASS slept ({shown}s)\n"));
}

#[test]
fn a_family_s_replay_starts_through_the_two_line_shim() {
    let source = source();
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let mut fields = CaseFields::new("settle-replay");
    fields.command = Command::Replay;
    fields.family = "settle".to_owned();
    let case = Case::try_from(fields).unwrap();
    let environ: Environ = std::env::vars_os().collect();
    let interrupt = Interrupt::new();
    let runner = Runner {
        environ: &environ,
        interrupt: &interrupt,
        seconds: CASE_SECONDS,
        grace: KILL_GRACE,
    };
    let made = super::super::Made {
        runner: &runner,
        loaded: &loaded,
        case: &case,
        name: "settle-replay",
    };
    let output = Scratch::new("quint-output");
    let quint = OsStr::new("/opt/quint/bin/quint");
    let (started, _) = made.start(&source, quint, &output.0).unwrap();
    let shim = output.0.join("bin/quint");
    assert_eq!(fs::read(&shim).unwrap(), family_shim(quint).as_bytes());
    let mode = fs::metadata(&shim).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o755);
    let path = environ::get(&started, "PATH").unwrap().as_bytes().to_vec();
    assert!(path.starts_with(output.0.join("bin:").as_os_str().as_bytes()));
}

#[test]
fn a_case_name_other_than_one_plain_file_name_is_a_failure_with_nothing_made() {
    let ran = own(
        &typecheck("plain", None),
        "#!/bin/sh\nexit 0\n",
        600,
        &Interrupt::new(),
    );
    assert!(ran.output.0.join("plain").is_dir());
    let elsewhere = Scratch::new("quint-elsewhere");
    let absolute = elsewhere.0.join("abs").to_str().unwrap().to_owned();
    for name in ["..", "a/b", "../escaped", absolute.as_str()] {
        let ran = own(
            &typecheck(name, None),
            "#!/bin/sh\nexit 0\n",
            600,
            &Interrupt::new(),
        );
        let sentence = format!("{name}: the case name is no file name");
        assert_eq!(ran.end, End::Failed(sentence));
        assert_eq!(ran.lines, "");
        assert_eq!(fs::read_dir(&ran.output.0).unwrap().count(), 0, "{name}");
    }
    assert_eq!(fs::read_dir(&elsewhere.0).unwrap().count(), 0);
}

#[test]
fn a_link_at_the_apalache_directory_is_a_failure_with_its_path() {
    let case = typecheck("linked", None);
    let quint = "#!/bin/sh\nln -s /nonexistent _apalache-out\n";
    let ran = own(&case, quint, 600, &Interrupt::new());
    let path = ran.output.0.join("linked/_apalache-out");
    let sentence = format!("linked: {}: a link stands at the name", path.display());
    assert_eq!(ran.end, End::Failed(sentence));
}

#[test]
fn a_read_back_refuses_a_link_and_a_file_past_its_bound() {
    let scratch = Scratch::new("quint-read");
    let file = scratch.0.join("file");
    fs::write(&file, b"four").unwrap();
    assert_eq!(bounded_read(&file, 4).unwrap(), b"four");
    let over = bounded_read(&file, 3).unwrap_err();
    assert_eq!(over.to_string(), "the file holds more than 3 bytes");
    let link = scratch.0.join("link");
    std::os::unix::fs::symlink(&file, &link).unwrap();
    assert_eq!(
        bounded_read(&link, 4).unwrap_err().raw_os_error(),
        Some(libc::ELOOP)
    );
    let fifo = scratch.0.join("fifo");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .output()
        .unwrap();
    assert!(made.status.success());
    for entry in [fifo, scratch.0.clone()] {
        let refused = bounded_read(&entry, 4).unwrap_err();
        assert_eq!(refused.to_string(), "the entry is no regular file");
    }
}

#[test]
fn run_case_reads_the_log_and_each_input_back_under_their_bounds() {
    let log_bound = 256u64 << 20;
    let input_bound = 64u64 << 20;
    let grown = |name: &str, command: &str| {
        let quint = format!("#!/bin/sh\n{command}\n");
        own(&typecheck(name, None), &quint, 600, &Interrupt::new())
    };
    let log = grown("log", &format!("truncate -s {} quint.log", log_bound + 1));
    let path = log.output.0.join("log/quint.log");
    let over = format!("the file holds more than {log_bound} bytes");
    assert_eq!(
        log.end,
        End::Failed(format!("log: {}: {over}", path.display()))
    );
    assert_eq!(log.lines, "RUN  log\n");
    let size = input_bound + 1;
    let input = grown(
        "input",
        &format!("for f in *.qnt; do truncate -s {size} \"$f\"; done"),
    );
    let End::Failed(sentence) = &input.end else {
        panic!("a failed case: {:?}", input.end)
    };
    let over = format!(".qnt: the file holds more than {input_bound} bytes");
    assert!(sentence.ends_with(&over), "{sentence}");
    assert!(input.lines.starts_with("RUN  input\nPASS input ("));
    let linked = grown("linked-log", "rm quint.log\nln -s /dev/null quint.log");
    let End::Failed(sentence) = &linked.end else {
        panic!("a failed case: {:?}", linked.end)
    };
    let path = linked.output.0.join("linked-log/quint.log");
    assert!(sentence.starts_with(&format!("linked-log: {}: ", path.display())));
    assert_eq!(linked.lines, "RUN  linked-log\n");
}

#[test]
fn the_runner_s_seconds_and_grace_are_the_script_s() {
    let script = fs::read_to_string(source().join("check.py")).unwrap();
    assert!(script.contains("\nCASE_SECONDS, KILL_GRACE_SECONDS = 1100, 10\n"));
    assert_eq!(CASE_SECONDS, 1100);
    assert_eq!(KILL_GRACE, Duration::from_secs(10));
}
