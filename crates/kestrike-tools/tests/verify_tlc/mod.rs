#![cfg(target_os = "linux")]

use std::env;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;

use crate::judge_tlc::fixture::{
    BINARY, Fixture, REVISION, Ran, checkout, int, member, parsed, ran, text, texts,
};
use crate::restart::{executable, nonblocking, read_once, waitable};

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

fn is_absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/// For each of the judge's two outputs, a symbolic link at its name in the evidence directory makes
/// `judge` exit 2 with one refusal line that names the link's path, and leaves the link and its
/// target's bytes as they were. A refused `report.json` leaves `receipt.json` absent; a refused
/// `receipt.json` leaves `report.json` a regular file whose bytes equal the report of the healthy
/// `judge` at the end. An evidence directory named through a link makes `judge` exit 2 with a
/// refusal containing `, a symbolic link`; both outputs stay absent from the target directory.
/// When `judge` uses the evidence directory directly, it writes both outputs as regular files.
#[test]
fn a_judge_output_through_a_link_is_refused_by_the_writer_and_leaves_the_target() {
    let mut fixture = Fixture::new();
    let mut beside = Vec::new();
    for (name, other) in [
        ("report.json", "receipt.json"),
        ("receipt.json", "report.json"),
    ] {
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
        let other = fixture.evidence.join(other);
        if name == "report.json" {
            assert!(is_absent(&other), "a refused {name} leaves no receipt");
        } else {
            assert!(
                is_regular(&other),
                "a refused {name} leaves a regular report"
            );
            beside = fs::read(&other).expect("the report reads");
        }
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
    assert_eq!(
        fs::read(evidence.join("report.json")).expect("the report reads"),
        beside,
        "the report beside a refused receipt is the whole report"
    );
}

const VERIFIER_WITHIN: Duration = Duration::from_secs(1500);

/// `made` creates the directory `path` with mode 0700 and sets that mode so that no umask narrows it.
fn made(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    fs::set_permissions(path, Permissions::from_mode(0o700)).expect("the mode is set");
}

/// `builder` makes `<root>/<label>` and writes to it, through the writer child, a stand-in `bash`
/// with `body` below its `#!/bin/sh` line. If the caller supplies `tool`, `builder` writes `tool` to
/// `<root>/<label>/tool`, and `bash` first links `$3/host/debug/kestrike-tools` to that file, `$3`
/// being the directory the launcher's `--fresh-build` names. `builder` returns `<root>/<label>`,
/// which belongs first on the verifier's `PATH`. The stand-in runs census checks with the test build.
fn builder(fixture: &Fixture, label: &str, tool: Option<&str>, body: &str) -> PathBuf {
    let dir = fixture.scratch(label);
    made(&dir);
    let mut script = format!(
        "#!/bin/sh\nif [ \"$2\" = bounded-start ] && [ \"$8\" = classify-atomics ]; then\n    top=${{1%/scripts/tool.sh}}\n    shift\n    exec {} \"$top\" \"$@\"\nfi\n[ \"$2\" = --fresh-build ] && [ \"$4\" = scan-tag-compare ] && [ \"$5\" = limits ] || exit 66\n",
        quoted(Path::new(BINARY)),
    );
    if let Some(tool) = tool {
        let path = dir.join("tool");
        executable(&path, &format!("#!/bin/sh\n{tool}\n"));
        script.push_str(&format!(
            "mkdir -m 700 \"$3/host\" \"$3/host/debug\" && ln -s {} \"$3/host/debug/kestrike-tools\" || exit 1\n",
            quoted(&path)
        ));
    }
    script.push_str(body);
    script.push('\n');
    executable(&dir.join("bash"), &script);
    dir
}

/// `credit` runs `python3 scripts/verify-receipts.py credit` on the fixture's receipt for the module
/// `scheduled` from the checkout's top. The child's environment unsets `GITHUB_STEP_SUMMARY`, sets
/// `TMPDIR` to a new directory under the fixture's root, and puts `bin` first on `PATH` when
/// supplied. Dropping the fixture removes its temporary directory. The verifier keeps its fresh
/// build under the checkout's target directory and removes it on exit.
/// The child's standard output and standard error are pipes. If the child exceeds
/// [`VERIFIER_WITHIN`], `credit` kills and reaps the child, then panics.
fn credit(fixture: &Fixture, label: &str, bin: Option<&Path>) -> Ran {
    let temp = fixture.scratch(&format!("tmp-{label}"));
    made(&temp);
    let receipt = fixture.evidence.join("receipt.json");
    let mut command = Command::new("python3");
    command
        .current_dir(&checkout().top)
        .env_remove("GITHUB_STEP_SUMMARY")
        .env("TMPDIR", &temp)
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
    if let Some(bin) = bin {
        let mut path = OsString::from(bin.as_os_str());
        if let Some(inherited) = env::var_os("PATH") {
            path.push(":");
            path.push(inherited);
        }
        command.env("PATH", path);
    }
    capture(&mut command, VERIFIER_WITHIN)
}

pub(crate) fn capture(command: &mut Command, limit: Duration) -> Ran {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    waitable().unwrap_or_else(|reason| panic!("the command is not started: {reason}"));
    let mut child = command.spawn().expect("the command starts");
    let (mut stdout, mut stderr) = (child.stdout.take(), child.stderr.take());
    nonblocking(stdout.as_ref().unwrap()).expect("stdout is nonblocking");
    nonblocking(stderr.as_ref().unwrap()).expect("stderr is nonblocking");
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let deadline = Instant::now() + limit;
    let mut ended = None;
    let status = loop {
        read_once(&mut stdout, &mut out).expect("stdout reads");
        read_once(&mut stderr, &mut err).expect("stderr reads");
        if ended.is_none() {
            ended = child.try_wait().expect("the command is waited on");
        }
        if let Some(status) = ended
            && stdout.is_none()
            && stderr.is_none()
        {
            break status;
        }
        if Instant::now() >= deadline {
            if ended.is_none() {
                let _ = child.kill();
            }
            let _ = child.wait();
            panic!("the command ends and closes its streams within {limit:?}");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(child.wait().expect("the child is reaped"), status);
    Ran {
        code: status.code(),
        stdout: out,
        stderr: err,
    }
}

#[test]
#[should_panic(expected = "the command ends and closes its streams")]
fn a_pipe_held_after_exit_stops_capture_at_its_deadline() {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "/bin/sleep 1 & exit 0"]);
    capture(&mut command, Duration::from_millis(100));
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

fn judged_scheduled() -> Fixture {
    let mut fixture = Fixture::new();
    fixture.scheduled();
    let judged = fixture.judge();
    assert_eq!(judged.ran.code, Some(0), "{}", judged.ran);
    fixture
}

fn crash(ran: &Ran) -> String {
    assert_eq!(ran.code, Some(2), "{ran}");
    let printed = parsed(&ran.stdout);
    assert_eq!(
        member(&printed, "code"),
        &int(2),
        "{}",
        json::line(&printed)
    );
    python::str_of(member(&printed, "crash")).to_string()
}

/// The verifier builds the tools binary afresh before each start. On the `scheduled` receipt
/// `judge` wrote, the verifier exits 0 with empty `refusals` and reports in `obligations` the ids of
/// the catalog's `tlc` records in catalog order.
#[test]
fn a_scheduled_tlc_receipt_credits_every_record_its_run_judges() {
    let fixture = judged_scheduled();
    let ran = credit(&fixture, "built", None);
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
}

/// A stand-in `bash` that prints `line` on standard error and exits 127 fails the verifier's build
/// of the tools binary, which makes the verifier exit 2 with a `crash` that carries `line`.
#[test]
fn a_failed_build_of_the_tool_is_the_verifier_s_crash() {
    let fixture = judged_scheduled();
    let line = "the stand-in fails the build";
    let bin = builder(
        &fixture,
        "failed",
        None,
        &format!("printf '%s\\n' '{line}' >&2\nexit 127"),
    );
    let ran = credit(&fixture, "failed", Some(&bin));
    assert_eq!(
        crash(&ran),
        format!("Crash: the tools binary is not built: {line}")
    );
}

#[test]
fn a_start_credits_only_at_exit_0_with_an_empty_standard_error_and_one_document() {
    let fixture = judged_scheduled();
    let binary = quoted(Path::new(BINARY));
    let rows = [
        (
            "byte",
            format!("{binary} \"$@\" && printf x >&2"),
            Some("Crash: judge-tlc exited 0: x"),
        ),
        (
            "silent",
            format!("{binary} \"$@\" && exit 3"),
            Some("Crash: judge-tlc exited 3: "),
        ),
        (
            "text",
            "printf 'no document\\n'".to_owned(),
            Some(
                "Crash: judge-tlc gave no JSON document: Expecting value: line 1 column 1 (char 0); ",
            ),
        ),
        ("clean", format!("exec {binary} \"$@\""), None),
    ];
    for (label, tool, expected) in rows {
        let tool = format!("if [ \"$2\" = tla-check ]; then exec {binary} \"$@\"; fi\n{tool}");
        let bin = builder(&fixture, label, Some(&tool), "exit 0");
        let ran = credit(&fixture, label, Some(&bin));
        match expected {
            None => assert_eq!(ran.code, Some(0), "{label}: {ran}"),
            Some(expected) => assert_eq!(crash(&ran), expected, "{label}"),
        }
    }
}

#[test]
fn credit_refuses_a_runner_document_that_is_not_one_clean_typed_line() {
    let fixture = judged_scheduled();
    let binary = quoted(Path::new(BINARY));
    for (label, planted, expected) in [
        ("failure", "exit 125", "exited 125"),
        (
            "stderr",
            "printf '[]\\n'; printf noise >&2",
            "exited 0: noise",
        ),
        (
            "long-stderr",
            "/usr/bin/head -c 2097152 /dev/zero >&2; printf '\\nlauncher failed\\n' >&2; exit 127",
            "exited 127: launcher failed",
        ),
        ("truncated", "printf '{}'", "exited 0:"),
        ("extra-line", "printf '{}\\n{}\\n'", "exited 0:"),
        (
            "dupe",
            "printf '%s\\n' '{\"put\":\"first\",\"put\":\"second\"}'",
            "repeats the member 'put'",
        ),
        ("type", "printf '%s\\n' '{\"put\":true}'", "wrong shape"),
    ] {
        let tool = format!(
            "if [ \"$2\" = tla-check ] && [ \"$3\" = cases ]; then {planted}; else exec {binary} \"$@\"; fi"
        );
        let bin = builder(&fixture, label, Some(&tool), "exit 0");
        let failure = crash(&credit(&fixture, label, Some(&bin)));
        assert!(
            failure.contains(expected) && failure.contains("tla-check"),
            "{label}: {failure}"
        );
    }
}

#[test]
fn credit_refuses_a_missing_or_changed_runner_source_digest() {
    let fixture = judged_scheduled();
    let path = fixture.evidence.join("receipt.json");
    let pristine = fs::read(&path).expect("the receipt reads");
    let bin = builder(
        &fixture,
        "source-builder",
        Some(&format!("exec {} \"$@\"", quoted(Path::new(BINARY)))),
        "exit 0",
    );
    let control = credit(&fixture, "source-control", Some(&bin));
    assert_eq!(control.code, Some(0), "{control}");
    let name = "crates/kestrike-tools/src/tla_check/command.rs";
    for (label, reason) in [
        ("missing", format!("the receipt binds no digest for {name}")),
        (
            "changed",
            format!("{name} changed since the receipt or is missing"),
        ),
    ] {
        let mut receipt = parsed(&pristine);
        let Value::Object(outer) = &mut receipt else {
            panic!("a receipt object")
        };
        let Some(Value::Object(inputs)) = outer.get_mut("inputs") else {
            panic!("receipt inputs")
        };
        assert!(inputs.remove(name).is_some());
        if label == "changed" {
            inputs.insert(name, text(&"0".repeat(64)));
        }
        fs::write(&path, json::line(&receipt)).expect("the altered receipt is written");
        let run = credit(&fixture, label, Some(&bin));
        assert_eq!(run.code, Some(1), "{run}");
        assert!(run.out().contains(&reason), "{run}");
    }
}

#[test]
fn an_exit_changed_behind_the_judgment_unbinds_the_report_and_the_receipt() {
    let fixture = judged_scheduled();
    fs::write(fixture.evidence.join("tlc.exit"), b"1\n").expect("the exit is written");
    let ran = credit(&fixture, "changed", None);
    assert_eq!(ran.code, Some(1), "{ran}");
    let printed = parsed(&ran.stdout);
    let Value::Array(refusals) = member(&printed, "refusals") else {
        panic!("the refusals are a list: {}", json::line(&printed));
    };
    let reasons: Vec<String> = refusals
        .iter()
        .filter(|refusal| member(refusal, "code") == &text("unbound-input"))
        .map(|refusal| python::str_of(member(refusal, "reason")).to_string())
        .collect();
    for reason in [
        "report.json differs from the report derived from the evidence",
        "the imported receipt differs from the receipt derived from the evidence",
    ] {
        assert!(
            reasons.iter().any(|held| held == reason),
            "{reason}: {reasons:?}"
        );
    }
}
