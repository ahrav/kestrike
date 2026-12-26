//! A run of one recorded row through the native `run_case`, with its files, its child's status and both of
//! its output streams.

use std::fs::{self, DirBuilder, File};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;

use super::super::super::run::{CASE_SECONDS, Runner};
use super::super::super::{Case, End, LoadedCases};
use super::{Evidence, recorded_status};
use crate::environ::Environ;
use crate::fixtures::tests::script;
use crate::json::{self, Integer, Object, Value};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::quint_check::case_tests::text;
use crate::restart::{rerun, started_again};

#[path = "loss_run_tests.rs"]
mod loss;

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
                let text = std::str::from_utf8(&bytes).unwrap();
                Value::String(masked(text, scratch, top).into())
            }
        };
        files.insert(name.as_str(), value);
    }
    files
}

fn isolated_in(module: &str, name: &str) -> bool {
    const START: &str = "KESTRIKE_QUINT_NATIVE_STDERR";
    if started_again(START).is_some() {
        return true;
    }
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.arg("--nocapture");
    rerun(child, module, name, START);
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

/// `native` runs `case` through `run_case` with the document's stand-ins of Quint and of Cargo under the
/// row's probe and report, and masks the paths and the port in what it leaves.
fn native(
    document: &Object,
    row: &Object,
    case: &Case,
    loaded: &LoadedCases<'_>,
    source: &Path,
) -> (End, Evidence) {
    let top = source.parent().unwrap();
    let name = case.fields().name.clone();
    let scratch = Scratch::new("quint-run-native");
    let out = scratch.0.join("out");
    let mode = |path: &Path| DirBuilder::new().mode(0o700).create(path).unwrap();
    mode(&out);
    mode(&scratch.0.join("tools"));
    let stand_in = |key| text(document.get(key).unwrap());
    let quint = scratch.0.join("quint 'stub");
    script(&quint, stand_in("quint"));
    script(&scratch.0.join("tools/cargo"), stand_in("cargo"));
    fs::write(scratch.0.join("report"), text(row.get("report").unwrap())).unwrap();
    let at = |tail: &str| scratch.0.join(tail).into_os_string();
    let environ: Environ = vec![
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
    let seconds = match row.get("start").unwrap() {
        Value::Object(start) if case.fields().deadline.is_none() => {
            text_count(start.get("seconds").unwrap())
        }
        _ => CASE_SECONDS,
    };
    let interrupt = Interrupt::new();
    let mut lines = Vec::new();
    let workers = Integer::from(2u64);
    let ((end, status), stderr) = observed_stderr(&scratch.0.join("stderr"), || {
        let mut runner = Runner::new(&environ, &interrupt, &mut lines)
            .with_bounds(seconds, Duration::from_secs(1));
        let end = runner.run_case(loaded, case, source, &out, quint.as_os_str(), &workers);
        (end, recorded_status(runner.child_status()))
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
        status,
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
