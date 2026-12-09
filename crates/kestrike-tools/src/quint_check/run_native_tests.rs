use std::fs::{self, DirBuilder, File};
use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;

use super::super::super::run::{CASE_SECONDS, Runner};
use super::super::super::{Case, DISPATCH, End, LoadedCases};
use super::live::compare;
use super::{DOCUMENT, Evidence, check_provenance, compare_evidence, read_rows};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::quint_check::case_tests::{fields, object, text};
use crate::restart::{rerun, started_again};

static ENDPOINT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"127\.0\.0\.1:[0-9]+").unwrap());

fn masked(text: &str, scratch: &Path, top: &Path) -> String {
    let real = top.canonicalize().unwrap();
    let text = text
        .replace(scratch.to_str().unwrap(), "{scratch}")
        .replace(top.to_str().unwrap(), "{top}")
        .replace(real.to_str().unwrap(), "{top}");
    ENDPOINT.replace_all(&text, "127.0.0.1:{port}").into_owned()
}

fn listing(directory: &Path, scratch: &Path, top: &Path) -> Object {
    let mut files = Object::new();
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
    for name in names {
        let path = directory.join(&name);
        let value = if name.ends_with('/') {
            Value::Null
        } else {
            let bytes = fs::read(&path).unwrap();
            let mut entry = Object::new();
            if name.ends_with(".qnt") {
                let digest = crate::python::hexdigest(&bytes);
                entry.insert("sha256", Value::String(digest.into()));
                Value::Object(entry)
            } else if name == "bin/quint" {
                let text = masked(std::str::from_utf8(&bytes).unwrap(), scratch, top);
                let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
                entry.insert("text", Value::String(text.into()));
                entry.insert("mode", Value::Integer(Integer::from(u64::from(mode))));
                Value::Object(entry)
            } else {
                match std::str::from_utf8(&bytes) {
                    Ok(text) => Value::String(masked(text, scratch, top).into()),
                    Err(error) => {
                        let (head, tail) = bytes.split_at(error.valid_up_to());
                        let head = masked(std::str::from_utf8(head).unwrap(), scratch, top);
                        entry.insert("text", Value::String(head.into()));
                        let tail = crate::python::hex(tail);
                        entry.insert("tail_hex", Value::String(tail.into()));
                        Value::Object(entry)
                    }
                }
            }
        };
        files.insert(name.as_str(), value);
    }
    files
}

fn isolated(name: &str) -> bool {
    const START: &str = "KESTRIKE_QUINT_NATIVE_STDERR";
    if started_again(START).is_some() {
        return true;
    }
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.arg("--nocapture");
    rerun(child, module_path!(), name, START);
    false
}

fn observed_stderr<T>(path: &Path, call: impl FnOnce() -> T) -> (T, String) {
    let output = File::create_new(path).unwrap();
    // SAFETY: the isolated process runs one test. Its stderr is open and the new descriptor is ours.
    let old = unsafe { libc::fcntl(libc::STDERR_FILENO, libc::F_DUPFD_CLOEXEC, 3) };
    assert!(old >= 3);
    // SAFETY: `old` names the owned duplicate returned by fcntl.
    let old = unsafe { OwnedFd::from_raw_fd(old) };
    let redirect = |descriptor: &dyn AsRawFd| {
        // SAFETY: the reference holds its descriptor open through the call. The child owns stderr.
        let status = unsafe { libc::dup2(descriptor.as_raw_fd(), libc::STDERR_FILENO) };
        assert_eq!(status, libc::STDERR_FILENO, "stderr is redirected");
    };
    redirect(&output);
    let result = call();
    redirect(&old);
    drop(output);
    (result, fs::read_to_string(path).unwrap())
}

fn native(row: &Object, loaded: &LoadedCases<'_>, source: &Path) -> (End, Evidence) {
    let top = source.parent().unwrap();
    let parsed = json::parse_unique(DOCUMENT).unwrap();
    let document = object(&parsed);
    let case = Case::try_from(fields(row.get("case").unwrap())).unwrap();
    let name = case.fields().name.clone();
    let scratch = Scratch::new("quint-run-native");
    let out = scratch.0.join("out");
    let mode = |path: &Path| DirBuilder::new().mode(0o700).create(path).unwrap();
    mode(&out);
    mode(&scratch.0.join("tools"));
    let fault = text(row.get("fault").unwrap());
    let quint = scratch.0.join("quint 'stub");
    if fault != "missing-quint" {
        script(&quint, text(document.get("quint").unwrap()));
    }
    script(
        &scratch.0.join("tools/cargo"),
        text(document.get("cargo").unwrap()),
    );
    fs::write(scratch.0.join("report"), text(row.get("report").unwrap())).unwrap();
    if fault == "occupied" {
        mode(&out.join(&name));
        fs::write(out.join(&name).join("kept"), "untouched\n").unwrap();
    }
    let at = |tail: &str| scratch.0.join(tail).into_os_string();
    let mut environ: Environ = vec![
        ("LC_ALL".into(), "C.UTF-8".into()),
        ("PATH".into(), {
            let mut path = at("tools");
            path.push(":/usr/bin:/bin");
            path
        }),
        ("TMPDIR".into(), scratch.0.clone().into_os_string()),
        ("PROBE".into(), text(row.get("probe").unwrap()).into()),
        ("REPORT".into(), at("report")),
    ];
    if fault == "missing-path" {
        crate::environ::remove(&mut environ, "PATH");
    }
    let seconds = match row.get("start").unwrap() {
        Value::Object(start) if case.fields().deadline.is_none() => {
            text_count(start.get("seconds").unwrap())
        }
        _ => CASE_SECONDS,
    };
    let interrupt = Interrupt::new();
    let signal = match text(row.get("probe").unwrap()) {
        "signal-TERM" => Some(libc::SIGTERM),
        "signal-INT" => Some(libc::SIGINT),
        _ => None,
    };
    let log = out.join(&name).join("quint.log");
    let mut lines = Vec::new();
    let workers = Integer::from(2u64);
    let (end, stderr) = observed_stderr(&scratch.0.join("stderr"), || {
        std::thread::scope(|scope| {
            if let Some(signal) = signal {
                let (log, interrupt) = (&log, &interrupt);
                scope.spawn(move || {
                    let limit = Instant::now() + Duration::from_secs(30);
                    let ready =
                        || fs::read_to_string(log).is_ok_and(|t| t.contains("signal-ready"));
                    while !ready() && Instant::now() < limit {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    interrupt.record(signal);
                });
            }
            Runner::new(&environ, &interrupt, &mut lines)
                .with_bounds(seconds, Duration::from_secs(1))
                .run_case(loaded, &case, source, &out, quint.as_os_str(), &workers)
        })
    });
    let directory = out.join(&name);
    let mut files = if directory.exists() {
        listing(&directory, &scratch.0, top)
    } else {
        Object::new()
    };
    let cargo = match row.get("start").unwrap() {
        Value::Object(start) => {
            text(&crate::quint_check::case_tests::array(start.get("argv").unwrap())[0]) == "cargo"
        }
        _ => false,
    };
    if let (true, Some(Value::String(log))) = (cargo, files.get("quint.log")) {
        let log = log.to_str().unwrap();
        assert!(
            log.contains("arg=test\narg=--locked\narg="),
            "{name}: {log}"
        );
        let declared = log.replacen("arg=test\narg=--locked\n", "arg=test\n", 1);
        files.insert("quint.log", Value::String(declared.into()));
    }
    let evidence = Evidence {
        stdout: masked(&String::from_utf8(lines).unwrap(), &scratch.0, top),
        stderr: masked(&stderr, &scratch.0, top),
        made: directory.exists(),
        files,
    };
    let end = match end {
        End::Failed(sentence) => End::Failed(masked(&sentence, &scratch.0, top)),
        End::Incomplete(sentence) => End::Incomplete(masked(&sentence, &scratch.0, top)),
        End::Passed(result) => {
            let shown = masked(&json::dump(&result), &scratch.0, top);
            End::Passed(json::parse_unique(&shown).unwrap())
        }
        other => other,
    };
    (end, evidence)
}

fn text_count(value: &Value) -> u64 {
    let Value::Integer(count) = value else {
        panic!("a count")
    };
    count.to_string().parse().unwrap()
}

const STATED: &[&str] = &[
    "lasso-missing-state",
    "missing-input",
    "missing-quint",
    "occupied",
    "unreadable-log",
];

const DISPATCH_REFUSALS: &[&str] = &[
    "after-pass",
    "binder-replay",
    "binder-safety",
    "binder-typecheck",
    "core-replay-actions",
    "core-replay-exit",
    "core-replay-report",
    "core-replay-test",
    "core-replay-traces",
    "creation-replay",
    "detect-replay",
    "detect-safety",
    "detect-typecheck",
    "detect-witness-replay",
    "drifted-trace",
    "keyops-replay",
    "keyops-safety",
    "keyops-typecheck",
    "loss-replay",
    "malformed-trace",
    "missing-trace",
    "mutant-recipe-pass",
    "route-replay",
    "route-safety",
    "route-typecheck",
    "short-trace",
    "standbys-replay",
    "suffix-safety",
    "suffix-typecheck",
    "tenure-replay",
    "unreadable-trace",
    "violation-after",
    "violation-bound",
    "violation-recipe",
];

#[test]
fn every_row_ends_through_the_native_run_case_as_recorded_or_as_a_stated_difference() {
    if !isolated("every_row_ends_through_the_native_run_case_as_recorded_or_as_a_stated_difference")
    {
        return;
    }
    let top = super::top();
    check_provenance(DOCUMENT, &top).unwrap();
    let source = top.join("quint");
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let (mut whole, mut refused, mut stated) = (0, Vec::new(), Vec::new());
    for value in read_rows(DOCUMENT).unwrap() {
        let row = object(&value);
        let label = text(row.get("label").unwrap()).to_owned();
        let case = Case::try_from(fields(row.get("case").unwrap())).unwrap();
        let (end, evidence) = native(row, &loaded, &source);
        if DISPATCH_REFUSALS.contains(&label.as_str()) {
            let refusal = DISPATCH.inputs(&case, &source).expect_err(&label);
            assert_eq!(end, End::Failed(refusal.to_string()), "{label}");
            assert!(evidence.made && evidence.files.is_empty(), "{label}");
            assert!(
                evidence.stdout.is_empty() && evidence.stderr.is_empty(),
                "{label}"
            );
            refused.push(label);
        } else {
            compare(row, &end).unwrap_or_else(|error| panic!("{label}: {error}: {end:?}"));
            compare_evidence(row, evidence).unwrap_or_else(|error| panic!("{label}: {error}"));
            if STATED.contains(&label.as_str()) {
                stated.push(label);
            } else {
                whole += 1;
            }
        }
    }
    refused.sort_unstable();
    assert_eq!(refused, DISPATCH_REFUSALS);
    stated.sort_unstable();
    assert_eq!(stated, STATED);
    assert_eq!(whole + refused.len() + stated.len(), 170);
}

#[test]
fn the_observed_stderr_refuses_extra_output_from_a_case() {
    if !isolated("the_observed_stderr_refuses_extra_output_from_a_case") {
        return;
    }
    let top = super::top();
    let source = top.join("quint");
    let loaded = DISPATCH.load_cases(&source).unwrap();
    let rows = read_rows(DOCUMENT).unwrap();
    let row = object(&rows[0]);
    assert_eq!(text(row.get("label").unwrap()), "typecheck");
    let (end, mut evidence) = native(row, &loaded, &source);
    compare(row, &end).unwrap();
    assert_eq!(evidence.stderr, "");
    let scratch = Scratch::new("quint-stderr-control");
    let (_, stderr) = observed_stderr(&scratch.0.join("stderr"), || {
        std::io::stderr().write_all(b"case diagnostic\n").unwrap();
    });
    assert_eq!(stderr, "case diagnostic\n");
    evidence.stderr = stderr;
    assert_eq!(
        compare_evidence(row, evidence),
        Err("stderr differs".into())
    );
}
