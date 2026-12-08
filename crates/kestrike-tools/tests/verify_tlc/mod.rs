#![cfg(target_os = "linux")]

use std::env;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::Path;
use std::process::Command;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;

use crate::judge_tlc::fixture::{
    BINARY, Fixture, REVISION, Ran, checkout, int, member, parsed, ran, text, texts,
};

/// The bytes a planted link's target holds before `judge` runs.
const PLANTED: &[u8] = b"bytes the link's target holds\n";

/// `created` writes `bytes` to a new file at `path` and sets `mode` after creation so that no umask
/// narrows it.
fn created(path: &Path, bytes: &[u8], mode: u32) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes).expect("the file is written");
    fs::set_permissions(path, Permissions::from_mode(mode)).expect("the mode is set");
}

fn is_regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|status| status.file_type().is_file())
}

/// For each of the judge's two outputs, a symbolic link at its name in the evidence directory makes
/// `judge` exit 2 with one refusal line that names the link's path, and leaves the link and its
/// target's bytes as they were. An evidence directory named through a link makes `judge` exit 2 with
/// a refusal containing `, a symbolic link`; both outputs stay absent from the target directory.
/// When `judge` uses the evidence directory directly, it writes both outputs as regular files.
#[test]
fn a_judge_output_through_a_link_is_refused_by_the_writer_and_leaves_the_target() {
    let mut fixture = Fixture::new();
    for name in ["report.json", "receipt.json"] {
        fixture.write();
        let output = fixture.evidence.join(name);
        let target = fixture.scratch(&format!("target-{name}"));
        created(&target, PLANTED, 0o600);
        symlink(&target, &output).expect("the link is planted");
        let ran = ran(&mut fixture.command(&fixture.words("judge")));
        let refusal = format!(
            "judge-tlc: --output {} names an existing entry that is not a regular file\n",
            python::repr(&text(output.to_str().expect("UTF-8")))
        );
        assert_eq!((ran.code, ran.err()), (Some(2), refusal), "{name}");
        assert!(
            fs::symlink_metadata(&output).is_ok_and(|status| status.file_type().is_symlink()),
            "{name} stays a link"
        );
        assert_eq!(
            fs::read(&target).expect("the target reads"),
            PLANTED,
            "{name}"
        );
    }
    fixture.write();
    let evidence = fixture.evidence.clone();
    let linked = fixture.scratch("linked-evidence");
    symlink(&evidence, &linked).expect("the link is planted");
    let through = ran(&mut fixture.command(&fixture.words_at("judge", &linked)));
    assert_eq!(through.code, Some(2), "{through}");
    assert!(
        through.err().contains(", a symbolic link"),
        "{}",
        through.err()
    );
    for name in ["report.json", "receipt.json"] {
        assert!(!evidence.join(name).exists(), "{name} is absent");
    }
    let judged = fixture.judge();
    assert_eq!(judged.ran.code, Some(0), "{}", judged.ran);
    for name in ["report.json", "receipt.json"] {
        assert!(is_regular(&evidence.join(name)), "{name} is a regular file");
    }
}

/// `credit` creates `<root>/bin` with mode 0700, writes `body` to `<root>/bin/bash` with mode 0755, and
/// runs `python3 scripts/verify-receipts.py credit` on the fixture's receipt for the module
/// `scheduled`, from the checkout's top, with `<root>/bin` first on `PATH`.
fn credit(fixture: &Fixture, body: &str) -> Ran {
    let bin = fixture.scratch("bin");
    DirBuilder::new()
        .mode(0o700)
        .create(&bin)
        .expect("the stand-in's directory is made");
    fs::set_permissions(&bin, Permissions::from_mode(0o700)).expect("the mode is set");
    created(&bin.join("bash"), body.as_bytes(), 0o755);
    let mut path = OsString::from(bin.as_os_str());
    if let Some(inherited) = env::var_os("PATH") {
        path.push(":");
        path.push(inherited);
    }
    let receipt = fixture.evidence.join("receipt.json");
    let mut command = Command::new("python3");
    command
        .current_dir(&checkout().top)
        .env("PATH", path)
        .arg("scripts/verify-receipts.py")
        .args([
            "credit",
            "--job",
            "tlc",
            "--module",
            "scheduled",
            "--receipt",
        ])
        .arg(&receipt)
        .arg("--evidence")
        .arg(&fixture.evidence)
        .args(["--revision", REVISION]);
    ran(&mut command)
}

/// `quoted` panics where `path` holds a single quote, which would end the shell's quoted word.
fn quoted(path: &Path) -> String {
    let path = path.to_str().expect("UTF-8");
    assert!(!path.contains('\''), "{path} holds no single quote");
    format!("'{path}'")
}

fn tlc_records() -> Vec<String> {
    let path = checkout().top.join("verification/obligations.json");
    let catalog = parsed(&fs::read(&path).expect("the catalog reads"));
    let Value::Array(records) = member(&catalog, "records") else {
        panic!("the catalog's records are a list");
    };
    records
        .iter()
        .filter(|record| member(record, "job") == &text("tlc"))
        .map(|record| python::str_of(member(record, "id")).to_string())
        .collect()
}

/// The verifier credits the `scheduled` receipt `judge` wrote: it exits 0 with no refusal, and its
/// `obligations` are the ids of the catalog's `tlc` records in catalog order. The stand-in `bash`
/// appends its third argument to `log`, drops its first, and execs [`BINARY`] on the checkout's top.
#[test]
fn a_scheduled_tlc_receipt_credits_every_record_its_run_judges() {
    let mut fixture = Fixture::new();
    fixture.scheduled();
    let judged = fixture.judge();
    assert_eq!(judged.ran.code, Some(0), "{}", judged.ran);
    let log = fixture.scratch("started");
    let body = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$3\" >> {}\nshift\nexec {} {} \"$@\"\n",
        quoted(&log),
        quoted(Path::new(BINARY)),
        quoted(&checkout().top)
    );
    let ran = credit(&fixture, &body);
    assert_eq!(ran.code, Some(0), "{ran}");
    let printed = parsed(&ran.stdout);
    assert_eq!(member(&printed, "refusals"), &Value::Array(Vec::new()));
    let records = tlc_records();
    assert!(!records.is_empty());
    let ids: Vec<&str> = records.iter().map(String::as_str).collect();
    assert_eq!(
        member(&printed, "obligations"),
        &texts(&ids),
        "{}",
        json::line(&printed)
    );
    let started = fs::read_to_string(&log).expect("the stand-in's log reads");
    assert_eq!(started, "derive\nprofile-cases\nmodel-files\n");
}

/// A stand-in `bash` that prints `line` on standard error and exits 1 makes the verifier exit 2 and
/// print an object whose `crash` holds `judge-tlc` and `line`. Its body is the one input that differs
/// from [`a_scheduled_tlc_receipt_credits_every_record_its_run_judges`].
#[test]
fn a_failed_start_of_the_tool_is_the_verifier_s_crash() {
    let mut fixture = Fixture::new();
    fixture.scheduled();
    let judged = fixture.judge();
    assert_eq!(judged.ran.code, Some(0), "{}", judged.ran);
    let line = "the stand-in refuses the start";
    let body = format!("#!/bin/sh\nprintf '%s\\n' '{line}' >&2\nexit 1\n");
    let ran = credit(&fixture, &body);
    assert_eq!(ran.code, Some(2), "{ran}");
    let printed = parsed(&ran.stdout);
    assert_eq!(member(&printed, "code"), &int(2));
    let crash = python::str_of(member(&printed, "crash")).to_string();
    assert_eq!(crash, format!("Crash: judge-tlc derive exited 1: {line}"));
}
