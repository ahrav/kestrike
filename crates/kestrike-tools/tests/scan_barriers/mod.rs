#![cfg(target_os = "linux")]
//! The tools binary runs each command of `scan-barriers` once on files a case writes, and `-h`. The
//! stand-in demangler answers `--version` by writing the value of `SCAN_BARRIERS_CASE` to the file
//! `RECORD` names, so a case reads what the tool handed its child. Each run starts in the case's
//! scratch directory through [`bounded`], with the test process's environment less each `GIT_`
//! variable.

use std::fs::{self, DirBuilder};
use std::mem::ManuallyDrop;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use kestrike_tools::red_green::tree::blob_id;
use kestrike_tools::text::Text;
use sha1::Sha1;

use crate::hit_gate::{LIMIT, headroom, ran as ran_help, sized};
use crate::paths::tests::Scratch;
use crate::restart::{bounded, executable};
use crate::scratch_support::scratch_root;

mod command_replay;
mod recorder;
mod replay;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
/// `WITHIN` bounds one run of the binary.
const WITHIN: Duration = Duration::from_secs(120);

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `Stage` owns a directory under the scratch root. On drop, it attempts to unlink each file
/// named in [`WRITTEN`], then attempts to remove the subdirectory `-run` and the directory. Any
/// remaining entry keeps its directory in place.
struct Stage(PathBuf);

const WRITTEN: [&str; 14] = [
    "demangler",
    "kestrike-1",
    "kestrike-\u{e9}",
    "build.json",
    "pins.txt",
    "identity.json",
    "record",
    "report.json",
    "extents.json",
    "-run/extents.json",
    "limited",
    "limited.err",
    "control",
    "control.err",
];

impl Stage {
    fn new() -> Self {
        // The helper checks the parent and makes the directory. `Stage` takes the path out of it
        // and the helper's drop never runs, so `Stage`'s drop alone decides what is removed.
        let mut made = ManuallyDrop::new(Scratch::within(scratch_root(), "scan-barriers"));
        Self(std::mem::take(&mut made.0))
    }

    fn arg(&self, name: &str) -> String {
        self.0
            .join(name)
            .to_str()
            .expect("a scratch path is UTF-8")
            .to_owned()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        for name in WRITTEN {
            let _ = fs::remove_file(self.0.join(name));
        }
        let _ = fs::remove_dir(self.0.join("-run"));
        let _ = fs::remove_dir(&self.0);
    }
}

#[test]
fn a_dropped_scratch_keeps_an_unexpected_directory_and_its_contents() {
    let scratch = Stage::new();
    let top = scratch.0.clone();
    fs::write(top.join("report.json"), "{}").expect("the written file is made");
    fs::create_dir(top.join("sentinel")).expect("the sentinel directory is made");
    fs::write(top.join("sentinel/kept"), "kept").expect("the sentinel file is made");
    drop(scratch);
    let kept = fs::read(top.join("sentinel/kept"));
    let written = top.join("report.json").exists();
    fs::remove_file(top.join("sentinel/kept")).expect("the sentinel file is removed");
    fs::remove_dir(top.join("sentinel")).expect("the sentinel directory is removed");
    fs::remove_dir(&top).expect("the scratch directory is removed");
    assert_eq!((kept.ok(), written), (Some(b"kept".to_vec()), false));
    let control = Stage::new();
    let top = control.0.clone();
    fs::write(top.join("report.json"), "{}").expect("the written file is made");
    drop(control);
    assert!(!top.exists(), "the scratch directory stayed");
}

/// `ran` starts `kestrike-tools <checkout> scan-barriers <args>` in the scratch directory, with
/// `prefix` (as `env --ignore-signal=CHLD`) ahead of the binary where it is not empty, and with
/// `RECORD` naming the file the stand-in writes. It returns the exit code and both streams.
fn ran(
    scratch: &Stage,
    prefix: &[&str],
    env: &[(&str, &str)],
    args: &[&str],
) -> (Option<i32>, String, String) {
    let mut words = prefix.iter().copied();
    let mut command = Command::new(words.next().unwrap_or(BINARY));
    if !prefix.is_empty() {
        command.args(words).arg(BINARY);
    }
    command
        .arg(tree())
        .arg("scan-barriers")
        .args(args)
        .env_clear()
        .envs(
            std::env::vars_os().filter(|(name, _)| {
                !name.as_bytes().starts_with(b"GIT_") && name != "XDG_CONFIG_HOME"
            }),
        )
        .env("HOME", &scratch.0)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("RECORD", scratch.0.join("record"))
        .env("SCAN_BARRIERS_CASE", "handed on")
        .envs(env.iter().copied())
        .current_dir(&scratch.0);
    let output = bounded(command, WITHIN);
    let status = output.status;
    assert_eq!(status.signal(), None, "a signal ended the run: {status}");
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("a stream is UTF-8");
    (status.code(), text(output.stdout), text(output.stderr))
}

fn member<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object
            .get(key)
            .unwrap_or_else(|| panic!("the member {key} stands in the document")),
        other => panic!("an object, not {other:?}"),
    }
}

fn parsed(path: &Path) -> Value {
    let text = fs::read_to_string(path).expect("the document reads");
    json::parse(&text).expect("the document is JSON")
}

const STAND_IN: &str = "#!/bin/sh\nif [ \"$1\" = --version ]; then printf '%s' \"$SCAN_BARRIERS_CASE\" > \"$RECORD\"; printf 'stand-in 1.0\\n  second line\\nthird line\\n'; exit 0; fi\nexec cat\n";

#[test]
fn each_command_runs_through_the_binary_with_the_caller_s_environment() {
    let scratch = Stage::new();
    let none: &[(&str, &str)] = &[];
    executable(&scratch.0.join("demangler"), STAND_IN);
    let (code, out, _) = ran(&scratch, &[], none, &["-h"]);
    assert_eq!(code, Some(0));
    assert!(out.starts_with("usage: scan-barriers [-h] {limits,select,identity,scan,judge} ...\n"));
    let (code, out, _) = ran(&scratch, &[], none, &["limits"]);
    assert_eq!((code, out.lines().count()), (Some(0), 2));
    let executable_path = scratch.0.join("kestrike-1");
    fs::write(&executable_path, b"MZ").expect("the executable is written");
    let quoted = json::text(&Value::String(Text::from_os(executable_path.as_os_str())));
    let message = format!(
        r#"{{"reason": "compiler-artifact", "executable": {quoted}, "profile": {{"test": true}}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#
    );
    fs::write(scratch.0.join("build.json"), format!("{message}\n")).expect("written");
    fs::write(scratch.0.join("pins.txt"), "- rustc 1.99.0\n").expect("written");
    let (code, out, err) = ran(
        &scratch,
        &[],
        none,
        &["select", "--cargo-json", "build.json"],
    );
    assert_eq!(
        (code, out, err),
        (
            Some(0),
            format!("{}\n", executable_path.display()),
            String::new()
        )
    );
    let lane = [
        ("CARGO_PROFILE_DEV_LTO", "false"),
        ("GITHUB_RUN_ID", "7"),
        ("GITHUB_RUN_ATTEMPT", "1"),
        ("GITHUB_JOB", "barriers"),
    ];
    let (code, _, err) = ran(
        &scratch,
        &[],
        &lane,
        &[
            "identity",
            "--cargo-json",
            "build.json",
            "--target-features",
            "neon",
            "--pins",
            "pins.txt",
            "--output",
            "identity.json",
        ],
    );
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let identity = parsed(&scratch.0.join("identity.json"));
    assert_eq!(
        json::text(member(&identity, "ci")),
        r#"{"GITHUB_RUN_ID":"7","GITHUB_RUN_ATTEMPT":"1","GITHUB_JOB":"barriers"}"#
    );
    assert_eq!(json::text(member(&identity, "lto")), r#""false""#);
    let executable_arg = scratch.arg("kestrike-1");
    let (code, _, err) = ran(
        &scratch,
        &[],
        &lane,
        &[
            "scan",
            "--executable",
            &executable_arg,
            "--output",
            "report.json",
            "--demangler",
            "./demangler",
            "--identity",
            "identity.json",
        ],
    );
    assert_eq!(
        (code, err.as_str()),
        (Some(2), "scan-barriers: refused: not an ELF file\n")
    );
    let record = fs::read(scratch.0.join("record")).expect("the stand-in wrote its record");
    assert!(
        record == b"handed on",
        "the version query got another value of SCAN_BARRIERS_CASE"
    );
    let report = parsed(&scratch.0.join("report.json"));
    assert_eq!(
        json::text_sorted(member(&report, "identity")),
        json::text_sorted(&identity)
    );
    let ci = |document: &Value| json::text_sorted(member(document, "ci"));
    assert_eq!(ci(&report), ci(&identity));
    let demangler = member(&report, "demangler");
    assert_eq!(
        json::text(member(demangler, "command")),
        r#"["./demangler"]"#
    );
    assert_eq!(
        json::text(member(demangler, "version")),
        r#"["stand-in 1.0","  second line"]"#
    );
    let digest = "e".repeat(64);
    fs::write(
        scratch.0.join("extents.json"),
        format!(r#"{{"machine": "aarch64", "sha256": "{digest}", "sites": {{}}}}"#),
    )
    .expect("written");
    let extents = scratch.arg("extents.json");
    let (code, out, _) = ran(&scratch, &[], none, &["judge", "--extents", &extents]);
    assert_eq!(code, Some(0));
    assert!(
        out.starts_with(r#"{"credited":false,"sha256":"eeee"#),
        "{out}"
    );
    let missing = scratch.arg("missing.json");
    let (code, _, err) = ran(&scratch, &[], none, &["select", "--cargo-json", &missing]);
    assert_eq!(code, Some(2));
    assert!(
        err.starts_with("scan-barriers: refused: [Errno 2] No such file or directory: "),
        "{err}"
    );
}

/// Each row of `scripts/scan-tool-fixtures/barrier-judgments.json` holds an extents record with the
/// exit and the document of `judge` under the committed declaration, whose Git blob id the file
/// names. The binary judges each record from the relative path `extents.json`, the spelling of the
/// recorded `unread` documents.
#[test]
fn judge_prints_the_recorded_document_for_each_recorded_extents_record() {
    let recorded = parsed(&tree().join("scripts/scan-tool-fixtures/barrier-judgments.json"));
    let declaration = fs::read(tree().join("verification/barriers/expected.json"))
        .expect("the committed declaration reads");
    assert_eq!(
        json::text(member(member(&recorded, "recorded"), "declaration")),
        format!("\"{}\"", blob_id::<Sha1>(&declaration))
    );
    let Value::Array(rows) = member(&recorded, "rows") else {
        panic!("the rows are a list")
    };
    assert_eq!(rows.len(), 7);
    let none: &[(&str, &str)] = &[];
    for row in rows {
        let scratch = Stage::new();
        let extents = member(row, "extents");
        let text = match extents {
            Value::String(text) => text.to_str().expect("a recorded text").to_owned(),
            record => json::text(record),
        };
        if text != "absent" {
            fs::write(scratch.0.join("extents.json"), &text).expect("the record is written");
        }
        let (code, out, err) = ran(&scratch, &[], none, &["judge", "--extents", "extents.json"]);
        assert_eq!(err, "", "{text}");
        assert_eq!(
            code.map(|code| code.to_string()),
            Some(json::text(member(row, "exit"))),
            "{text}"
        );
        let document = json::parse(&out).expect("judge prints one JSON document");
        assert_eq!(
            json::text_sorted(&document),
            json::text_sorted(member(row, "document")),
            "{text}"
        );
    }
}

#[test]
fn judge_reads_a_dash_path_attached_to_its_option_and_refuses_it_as_the_next_word() {
    let recorded = parsed(&tree().join("scripts/scan-tool-fixtures/barrier-judgments.json"));
    let Value::Array(rows) = member(&recorded, "rows") else {
        panic!("the rows are a list")
    };
    let row = rows
        .iter()
        .find(|row| {
            matches!(member(row, "document"), Value::Object(document)
                if document.get("credited") == Some(&Value::Bool(true)))
        })
        .expect("a recorded row is credited");
    let scratch = Stage::new();
    DirBuilder::new()
        .mode(0o700)
        .create(scratch.0.join("-run"))
        .expect("the directory -run is made");
    fs::write(
        scratch.0.join("-run/extents.json"),
        json::text(member(row, "extents")),
    )
    .expect("the record is written");
    let none: &[(&str, &str)] = &[];
    let (code, out, err) = ran(
        &scratch,
        &[],
        none,
        &["judge", "--extents=-run/extents.json"],
    );
    assert_eq!((code, err.as_str()), (Some(0), ""));
    let document = json::parse(&out).expect("judge prints one JSON document");
    assert_eq!(
        json::text_sorted(&document),
        json::text_sorted(member(row, "document"))
    );
    let (code, out, err) = ran(
        &scratch,
        &[],
        none,
        &["judge", "--extents", "-run/extents.json"],
    );
    assert_eq!((code, out.as_str()), (Some(2), ""), "{err}");
}

#[test]
fn select_writes_a_non_ascii_path_as_its_bytes_whatever_the_encoding_names() {
    let scratch = Stage::new();
    let executable_path = scratch.0.join("kestrike-\u{e9}");
    fs::write(&executable_path, b"MZ").expect("the executable is written");
    let quoted = json::text(&Value::String(Text::from_os(executable_path.as_os_str())));
    let message = format!(
        r#"{{"reason": "compiler-artifact", "executable": {quoted}, "profile": {{"test": true}}, "target": {{"name": "kestrike", "kind": ["lib"]}}}}"#
    );
    fs::write(scratch.0.join("build.json"), format!("{message}\n")).expect("written");
    let mut expected = executable_path.as_os_str().as_bytes().to_vec();
    expected.push(b'\n');
    for env in [
        [("LC_ALL", "C"), ("PYTHONIOENCODING", "ascii")],
        [("LC_ALL", "C.UTF-8"), ("PYTHONIOENCODING", "latin-1")],
    ] {
        let (code, out, err) = ran(
            &scratch,
            &[],
            &env,
            &["select", "--cargo-json", "build.json"],
        );
        assert_eq!(
            (code, out.into_bytes(), err),
            (Some(0), expected.clone(), String::new()),
            "{env:?}"
        );
    }
}

/// The limited arm gives the binary a soft file size limit of [`LIMIT`] and a standard output of that
/// length opened for append; the control arm keeps the test process's limit.
#[test]
fn help_past_the_file_size_limit_exits_120_and_without_a_limit_exits_0() {
    headroom();
    let scratch = Stage::new();
    let limited = scratch.0.join("limited");
    let (status, err) = ran_help(
        "scan-barriers",
        sized(&limited),
        &scratch.0.join("limited.err"),
        Some(LIMIT),
    );
    assert_eq!(
        (status.code(), String::from_utf8_lossy(&err).into_owned()),
        (
            Some(120),
            "scan-barriers: standard output: File too large (os error 27)\n".to_owned()
        )
    );
    let control = scratch.0.join("control");
    let (status, err) = ran_help(
        "scan-barriers",
        sized(&control),
        &scratch.0.join("control.err"),
        None,
    );
    assert_eq!((status.code(), err), (Some(0), Vec::new()));
    let written = fs::read(&control).expect("the control arm's output file reads");
    let at = usize::try_from(LIMIT).expect("LIMIT fits a usize");
    assert!(written[at..].starts_with(b"usage: scan-barriers [-h] "));
}

/// A start with SIGCHLD ignored exits 2 with the refusal line before any command runs; the control
/// arm starts with SIGCHLD at its default action and prints the limits with exit 0.
#[test]
fn a_start_with_sigchld_ignored_is_refused() {
    let scratch = Stage::new();
    let none: &[(&str, &str)] = &[];
    let (code, out, err) = ran(
        &scratch,
        &["env", "--ignore-signal=CHLD"],
        none,
        &["limits"],
    );
    assert_eq!((code, out.as_str()), (Some(2), ""));
    assert!(err.starts_with("scan-barriers: refused: SIGCHLD"), "{err}");
    let (code, out, _) = ran(
        &scratch,
        &["env", "--default-signal=CHLD"],
        none,
        &["limits"],
    );
    assert_eq!((code, out.lines().count()), (Some(0), 2));
}
