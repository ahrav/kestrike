#![cfg(target_os = "linux")]

use std::env;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use kestrike_tools::json::{self, Value};
use kestrike_tools::python;

use crate::judge_tlc::fixture::{
    BINARY, Fixture, REVISION, Ran, checkout, int, member, parsed, ran, text, texts,
};
use crate::restart::{bounded, executable, shell_word};
use crate::scratch_support::executable_on;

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
/// that stands in for the verifier's build of the tools binary alone: a start whose second word is
/// `--fresh-build` runs `body`, and every other start, the verifier's census start among them, runs
/// the `bash` this process's `PATH` names, by its whole path, with the same words. If the caller
/// supplies `tool`, `builder` writes `tool` to `<root>/<label>/tool`, and the build first links
/// `$3/host/debug/kestrike-tools` to that file, `$3` being the directory the launcher's
/// `--fresh-build` names. `builder` returns `<root>/<label>`, which belongs first on the verifier's
/// `PATH`.
fn builder(fixture: &Fixture, label: &str, tool: Option<&str>, body: &str) -> PathBuf {
    let dir = fixture.scratch(label);
    made(&dir);
    let bash = executable_on("bash", &env::var_os("PATH").expect("PATH is set"));
    let mut script = format!(
        "#!/bin/sh\n[ \"$2\" = --fresh-build ] || exec {} \"$@\"\n",
        shell_word(&bash)
    );
    if let Some(tool) = tool {
        let path = dir.join("tool");
        executable(&path, &format!("#!/bin/sh\n{tool}\n"));
        script.push_str(&format!(
            "mkdir -m 700 \"$3/host\" \"$3/host/debug\" && ln -s {} \"$3/host/debug/kestrike-tools\" || exit 1\n",
            shell_word(&path)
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
/// supplied. Dropping the fixture removes that directory and any builds the verifier leaves there.
/// The child's standard output and standard error are pipes. [`bounded`] runs the child in a process
/// group of its own and stops that group past [`VERIFIER_WITHIN`].
fn credit(fixture: &Fixture, label: &str, bin: Option<&Path>) -> Ran {
    capture(credit_command(fixture, label, bin), VERIFIER_WITHIN)
}

fn credit_command(fixture: &Fixture, label: &str, bin: Option<&Path>) -> Command {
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
    command
}

pub(crate) fn capture(command: Command, limit: Duration) -> Ran {
    let output = bounded(command, limit);
    Ran {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: output.stderr,
    }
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

/// `stopped` starts the verifier on a stand-in build that writes its process id and sleeps 8
/// seconds, waits for the id, sends `number` to the verifier it holds unreaped, reaps it, and
/// returns whether the stand-in's process stands then.
fn stopped(number: libc::c_int) -> bool {
    let fixture = judged_scheduled();
    let label = format!("stopped-{number}");
    let marker = fixture.scratch(&format!("{label}.pid"));
    let bin = builder(
        &fixture,
        &label,
        None,
        &format!("echo $$ > {}\nexec sleep 8", shell_word(&marker)),
    );
    let mut command = credit_command(&fixture, &label, Some(&bin));
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    crate::restart::waitable().unwrap_or_else(|reason| panic!("no verifier starts: {reason}"));
    let mut child = command.spawn().expect("the verifier starts");
    let deadline = std::time::Instant::now() + VERIFIER_WITHIN;
    let pid = loop {
        if let Some(pid) = fs::read_to_string(&marker)
            .ok()
            .and_then(|text| text.trim().parse::<libc::pid_t>().ok())
        {
            break pid;
        }
        if std::time::Instant::now() >= deadline || child.try_wait().ok().flatten().is_some() {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the stand-in build writes no process id");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let verifier = libc::pid_t::try_from(child.id()).expect("a process id");
    // SAFETY: `verifier` is the id of `child`, which this process holds unreaped.
    assert_eq!(
        unsafe { libc::kill(verifier, number) },
        0,
        "the signal is sent"
    );
    child.wait().expect("the verifier is reaped");
    let standing = running(pid);
    while std::time::Instant::now() < deadline && running(pid) {
        std::thread::sleep(Duration::from_millis(50));
    }
    standing
}

/// `running` reads whether `pid` names a process that has not exited. A zombie counts as exited:
/// this test process adopts orphans while another case holds it as a child subreaper, and reaps
/// none of them.
fn running(pid: libc::pid_t) -> bool {
    // SAFETY: a signal of 0 checks that `pid` names a process and sends nothing.
    let named = unsafe { libc::kill(pid, 0) } == 0;
    named
        && !fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|stat| {
            stat.rsplit_once(") ")
                .is_some_and(|(_, rest)| rest.starts_with('Z'))
        })
}

/// A verifier handling SIGTERM or SIGINT during a build kills the build's process group and reaps
/// the launcher, so the stand-in is gone once the verifier is; the control arm ends the verifier by
/// SIGKILL, which no handler sees, and finds the stand-in standing.
#[test]
fn a_verifier_ended_by_sigterm_or_sigint_stops_its_build_and_one_killed_leaves_it() {
    assert!(!stopped(libc::SIGTERM), "SIGTERM");
    assert!(!stopped(libc::SIGINT), "SIGINT");
    assert!(stopped(libc::SIGKILL), "SIGKILL");
}

#[test]
fn a_start_credits_only_at_exit_0_with_an_empty_standard_error_and_one_document() {
    let fixture = judged_scheduled();
    let binary = shell_word(Path::new(BINARY));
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
    let binary = shell_word(Path::new(BINARY));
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
fn admission_binds_a_model_citation_through_an_alias_to_the_bytes_the_runner_reads() {
    let fixture = Fixture::new();
    let tree = fixture.scratch("citation-tree");
    made(&tree);
    let mut archive = Command::new("bash");
    archive
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| "/usr/bin:/bin".into()),
        )
        .args([
            "-o",
            "pipefail",
            "-c",
            "git -C \"$1\" archive HEAD | tar -xf - -C \"$2\"",
            "archive",
        ])
        .arg(&checkout().top)
        .arg(&tree);
    let copied = capture(archive, Duration::from_secs(30));
    assert_eq!(copied.code, Some(0), "{copied}");
    for parent in ["scripts", "tla", "verification", "verification/intake"] {
        assert!(
            fs::symlink_metadata(tree.join(parent)).unwrap().is_dir(),
            "{parent} is a directory in the fixture"
        );
    }
    assert!(
        fs::symlink_metadata(tree.join("tla/Lifecycle.tla"))
            .unwrap()
            .is_file()
    );
    let temp = fixture.scratch("citation-temp");
    made(&temp);

    symlink("Lifecycle.tla", tree.join("tla/Alias.fixture.tla"))
        .expect("the in-tree alias is made");
    let citation = tree.join("verification/intake/contract-change-made-tlc-citation.json");
    let declaration = |property| {
        format!(
            r#"{{
      "id": "contract-change-made-tlc-citation", "kind": "contract-change", "pull_request": 1,
      "changed": "An intake fixture names a model property.",
      "property_action": {{"action": "added", "place": "model", "model": "tla/Alias.fixture.tla",
                           "reference": "{property}", "reason": "The model has a completing case."}}
    }}"#
        )
    };
    let launcher = tree.join("scripts/tool.sh");
    fs::remove_file(&launcher).expect("replace the scratch checkout's launcher");
    let program = format!(
        "#!/bin/bash\nset -eu\nroot=$(cd -- \"$(dirname -- \"$0\")/..\" && pwd)\nbinary={}\n\
        if [ \"${{CITATION_DRIFT-}}\" = yes ] && [ \"$*\" = 'tla-check properties Alias.fixture.tla' ]; then\n\
          printf '\\n' >> \"$root/tla/Lifecycle.tla\"\n\
        fi\n\
        exec \"$binary\" \"$root\" \"$@\"\n",
        shell_word(Path::new(BINARY))
    );
    created(&launcher, program.as_bytes(), 0o700);
    let admit = |drift| {
        let mut command = Command::new("python3");
        command
            .current_dir(&tree)
            .env_remove("GITHUB_STEP_SUMMARY")
            .env_remove("KESTRIKE_ADMIT_TOOLS_TARGET")
            .env("CITATION_DRIFT", drift)
            .env("TMPDIR", &temp)
            .args(["-B", "scripts/verify-receipts.py", "admit"]);
        capture(command, Duration::from_secs(120))
    };
    let model = fs::read_to_string(tree.join("tla/Lifecycle.tla")).unwrap();
    let mut unknown = String::from("FixtureNotAProperty");
    while model.contains(&unknown) {
        unknown.push('X');
    }
    let missing = format!("'{unknown}' is no invariant of the model 'tla/Alias.fixture.tla'");
    for (property, drift, reason) in [
        ("ReadHeld", "no", None),
        (unknown.as_str(), "no", Some(missing.as_str())),
        (
            "ReadHeld",
            "yes",
            Some("tla/Alias.fixture.tla changed between the verifier and runner reads"),
        ),
    ] {
        created(&citation, declaration(property).as_bytes(), 0o600);
        let run = admit(drift);
        let report = parsed(&run.stdout);
        let Value::Array(refusals) = member(&report, "refusals") else {
            panic!("admission refusal list: {run}")
        };
        let matching: Vec<_> = refusals
            .iter()
            .filter(|row| member(row, "record") == &text("contract-change-made-tlc-citation"))
            .collect();
        if let Some(reason) = reason {
            assert_eq!(run.code, Some(1), "{run}");
            assert_eq!(matching.len(), 1, "{run}");
            assert_eq!(member(matching[0], "code"), &text("intake"), "{run}");
            assert!(
                python::str_of(member(matching[0], "reason"))
                    .to_string()
                    .contains(reason),
                "{run}"
            );
        } else {
            assert_eq!(run.code, Some(0), "{run}");
            assert!(matching.is_empty(), "{run}");
        }
        fs::remove_file(&citation).expect("the citation is removed");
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
        Some(&format!("exec {} \"$@\"", shell_word(Path::new(BINARY)))),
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
