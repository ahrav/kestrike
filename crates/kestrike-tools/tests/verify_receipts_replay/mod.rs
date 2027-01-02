#![cfg(target_os = "linux")]
//! `admit` and `credit` start the census, and the aggregate reads each artifact and judges each
//! lane again, in a child of the verifier's own image. These rows run the built tools binary as
//! the launcher starts it: the binary, the checkout's top, the tool's name and the row's
//! arguments. Each recorded file holds the frozen script's result on each row of one command, in
//! the form of the recorded files beside the library's replay.
//!
//! The rows hold the script's rules as they stood when it was frozen. A change that departs from
//! one of those rules by intent removes the rows that rule decides in the same change and names
//! them with its reason. The admit rows `violation-outside-expected-text` and
//! `unreadable-expected-text` state a rule the tool adds to the script's, as a difference. The
//! script left the tree before they were written, so each holds under `script` a copy, written
//! by hand, of the result of the row `committed`, which the script's rules give the row's
//! checkout, and says so in its `difference`. A case below holds each copy to that row.

use std::any::Any;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::{git, json, python};

use crate::pre_push_checks::push::{BINARY, Tool, finished};

mod catalog;
mod declaration;
mod pointer;
mod row;
mod row_selection;
mod runner;
mod stale_pins;
pub(crate) use runner::manifests;
use runner::{
    Seam, control, document, escaping, manifesting, planting, refusing, replayed, scanning,
};

/// Removes its directory on drop.
struct Removed(PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The command line's seam: the built binary in a process of its own, with the checkout as its
/// working directory and the row's variables as its whole environment.
struct CommandLine;

impl Seam for CommandLine {
    fn scratch(&self) -> (PathBuf, Box<dyn Any>) {
        let made = make_temp_dir(
            "verify-receipts-replay-",
            crate::scratch_support::scratch_root(),
        )
        .expect("the scratch directory is made");
        (made.clone(), Box::new(Removed(made)))
    }

    fn run(
        &self,
        top: &Path,
        args: &[OsString],
        environ: &[(OsString, OsString)],
    ) -> (u8, Vec<u8>, Vec<u8>) {
        let child = Command::new(BINARY)
            .arg(top)
            .arg("verify-receipts")
            .args(args)
            .env_clear()
            .envs(environ.iter().map(|(name, value)| (name, value)))
            .current_dir(top)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the tool starts");
        let run = finished(Tool::from(child));
        let code = run.code.and_then(|code| u8::try_from(code).ok());
        (
            code.unwrap_or_else(|| {
                panic!("the tool ended with no exit status of its own: {run:?}")
            }),
            run.stdout.into_bytes(),
            run.stderr.into_bytes(),
        )
    }
}

const ADMIT: &str = include_str!("admit_replay_recorded.json");

/// The name of the case below, by which another case runs it in a process of its own.
const ADMIT_CASE: &str =
    "verify_receipts_replay::admit_replays_its_recorded_rows_through_the_command_line";

#[test]
fn admit_replays_its_recorded_rows_through_the_command_line() {
    assert_eq!(replayed(&CommandLine, "admit", &document(ADMIT)), Ok(69));
}

#[test]
fn an_altered_admit_verdict_fails_the_command_line_replay() {
    control(&CommandLine, "admit", ADMIT, "base-changed-unnamed");
}

#[test]
fn the_runner_s_git_reads_maintenance_auto_as_false_over_the_repository_s_own_setting() {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    let said = |words: &[&str]| {
        let printed = runner::git(&top, words).unwrap_or_else(|failure| panic!("{failure}"));
        String::from_utf8(printed).expect("git prints UTF-8")
    };
    said(&["init", "-q", "-b", "main", "--template="]);
    said(&["config", "maintenance.auto", "true"]);
    assert_eq!(said(&["config", "--get", "maintenance.auto"]), "false\n");
}

/// The two admit rows of a rule the tool adds hold under `script` a copy, written by hand, of
/// the result of the row `committed`. The replay compares a run with the tool's stated result
/// alone, so this case holds each copy to that row: its whole `script` member equals the row's.
#[test]
fn a_hand_written_script_result_of_an_admit_row_is_the_committed_row_s() {
    let document = document(ADMIT);
    let script = |name: &str| {
        let json::Value::Object(document) = &document else {
            panic!("the recorded file is an object");
        };
        let Some(json::Value::Array(rows)) = document.get("rows") else {
            panic!("the recorded file holds its rows");
        };
        let quoted = format!("\"{name}\"");
        let found = rows.iter().find_map(|row| match row {
            json::Value::Object(row)
                if row.get("name").map(json::line).as_deref() == Some(quoted.as_str()) =>
            {
                row.get("script")
            }
            _ => None,
        });
        found.unwrap_or_else(|| panic!("the recorded file holds the row {name} with its script"))
    };
    for copied in [
        "violation-outside-expected-text",
        "unreadable-expected-text",
    ] {
        assert_eq!(script(copied), script("committed"), "{copied}");
    }
}

/// How the admission's `saved-join-only` notice opens on standard error.
const NOTICE: &str = "verify-receipts: saved-join-only: ";

/// How the line of a crash opens on standard error.
const CRASH: &str = "verify-receipts: crash: ";

/// `noticed` is the admission's `saved-join-only` notice over one Quint record that no gate
/// withholds. Its reason is what the admission read, the lines of the upload's path list
/// that it takes, and it states the aggregation's refusal for an artifact that holds no
/// such directory alone: the admission reads no artifact's files.
fn noticed() -> String {
    format!(
        "{NOTICE}the path list of the evidence-quint upload names no shards directory in the lines that the admission read of it; aggregation refuses the quint lane and credits none of its 1 records where the artifact holds no such directory"
    )
}

/// `unlisted` puts `names`, each a path below the join's evidence directory, in the place of
/// the directory of the shard runs in the path list of the `evidence-quint` upload, in the
/// workflow of the pointer cases' fixture at `top`: names of the join's saved files, or a
/// spelling of the directory that the admission reads as no name of it.
fn unlisted(top: &Path, names: &[&str]) {
    let workflow = fs::read_to_string(top.join(pointer::WORKFLOW)).expect("the workflow reads");
    let line = |name: &&str| format!("            ${{{{ env.EVIDENCE }}}}/{name}\n");
    let names: String = names.iter().map(line).collect();
    let unlisted = workflow.replace(&line(&"shards"), &names);
    assert_ne!(
        unlisted, workflow,
        "the fixture's upload lists the directory"
    );
    pointer::write(top, pointer::WORKFLOW, &unlisted);
}

/// Over the fixture's one Quint record, which no gate withholds, the admission prints the
/// `saved-join-only` notice and lists the record under that name in its report while the path
/// list of the workflow's `evidence-quint` upload names no shards directory, and does neither
/// while the list names one.
/// The checkout is the pointer cases' fixture, whose one Quint record is the binder's, with
/// the `blocked` mapping of its Quint declaration emptied, so no gate withholds that record.
/// Under the fixture's workflow, whose upload lists the directory, the run prints no such
/// notice and its report lists no record. With the upload's one listed path replaced by the
/// join's report, the run prints one notice line that counts the one record and its report
/// lists that record, under the same exit status. Under either upload, a `blocked` mapping that
/// names a case the declaration does not list ends the run at exit 2 with the crash line of
/// the lane's validation and no report of the records, so the command holds the mapping to
/// that validation whether or not the upload lists the directory.
#[test]
fn admit_prints_the_saved_join_only_notice_over_one_unwithheld_quint_record_while_the_upload_lists_no_shards_directory()
 {
    let (scratch, _removed) = CommandLine.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the checkout's directory is made");
    pointer::fixture(&top);
    let declare = |blocked: &str| {
        let declared = declaration::declaration(&[("blocked", blocked)]);
        pointer::write(&top, pointer::EXPECTED, &declared);
    };
    let admitted = || {
        let environ = [("PATH".into(), "/usr/bin:/bin".into())];
        let (code, stdout, stderr) = CommandLine.run(&top, &["admit".into()], &environ);
        let stdout = String::from_utf8(stdout).expect("the report is UTF-8");
        let stderr = String::from_utf8(stderr).expect("the notices are UTF-8");
        let Ok(json::Value::Object(report)) = json::parse(&stdout) else {
            panic!("the run prints a report: {stdout} {stderr}");
        };
        let listed = report.get("saved-join-only").map(json::line);
        let said = stderr
            .lines()
            .filter(|line| line.starts_with(NOTICE) || line.starts_with(CRASH));
        (code, listed, said.map(str::to_owned).collect::<Vec<_>>())
    };
    declare("{}");
    assert_eq!(admitted(), (0, Some("[]".to_owned()), Vec::new()));
    let crash = format!("{CRASH}{}", declaration::EMPTY_GATE);
    declare(r#"{"binder-no-such-case": "an external gate"}"#);
    assert_eq!(admitted(), (2, None, vec![crash.clone()]));
    unlisted(&top, &["report.json"]);
    assert_eq!(admitted(), (2, None, vec![crash]));
    declare("{}");
    let listed = format!(r#"["{}"]"#, pointer::RECORD);
    assert_eq!(admitted(), (0, Some(listed), vec![noticed()]));
}

const CREDIT: &str = include_str!("credit_replay_recorded.json");

#[test]
fn credit_replays_its_recorded_rows_through_the_command_line() {
    assert_eq!(replayed(&CommandLine, "credit", &document(CREDIT)), Ok(70));
}

#[test]
fn an_altered_credit_verdict_fails_the_command_line_replay() {
    control(&CommandLine, "credit", CREDIT, "import-stale-digest");
}

const CHILDREN: &str = include_str!("aggregate_children_recorded.json");

#[test]
fn aggregate_rows_with_an_artifact_replay_through_the_command_line() {
    assert_eq!(
        replayed(&CommandLine, "aggregate", &document(CHILDREN)),
        Ok(22)
    );
}

#[test]
fn an_altered_aggregate_verdict_fails_the_command_line_replay() {
    control(&CommandLine, "aggregate", CHILDREN, "other-revision");
}

#[test]
fn the_runner_refuses_a_document_it_cannot_vouch_for_before_it_starts_the_tool() {
    refusing(&CommandLine, "aggregate", CHILDREN);
}

#[test]
fn the_runner_plants_no_member_through_a_symbolic_link() {
    planting(&CommandLine, "aggregate", CHILDREN);
}

#[test]
fn the_runner_writes_no_manifest_through_a_symbolic_link() {
    manifesting(&CommandLine);
}

#[test]
fn the_runner_fails_where_it_cannot_list_the_crates_and_passes_a_checkout_without_them() {
    scanning(&CommandLine);
}

#[test]
fn the_command_line_rows_replay_in_a_directory_whose_name_a_report_escapes() {
    escaping(&CommandLine, "admit", ADMIT, 69);
    escaping(&CommandLine, "credit", CREDIT, 70);
    escaping(&CommandLine, "aggregate", CHILDREN, 22);
}

/// The fixture's Git commands read the environment of the process that starts them, so each run
/// here is the admit replay in a test process of its own. Each of the three settings changes the
/// id or the outcome of a commit that reads it: another object format, a commit encoding in the
/// commit's header, and a template whose `pre-commit` hook fails.
#[test]
fn the_admit_rows_replay_under_git_settings_of_the_caller_s_environment() {
    let template = make_temp_dir(
        "verify-receipts-template-",
        crate::scratch_support::scratch_root(),
    )
    .expect("the template directory is made");
    let _removed = Removed(template.clone());
    let hook = template.join("hooks").join("pre-commit");
    fs::create_dir(template.join("hooks")).expect("the hooks directory is made");
    crate::stand_in::executable(&hook, "#!/bin/sh\nexit 1\n");
    let settings: [&[(&str, &OsStr)]; 3] = [
        &[("GIT_DEFAULT_HASH", OsStr::new("sha256"))],
        &[
            ("GIT_CONFIG_COUNT", OsStr::new("1")),
            ("GIT_CONFIG_KEY_0", OsStr::new("i18n.commitEncoding")),
            ("GIT_CONFIG_VALUE_0", OsStr::new("ISO-8859-1")),
        ],
        &[("GIT_TEMPLATE_DIR", template.as_os_str())],
    ];
    for setting in settings {
        let mut child = Command::new(std::env::current_exe().expect("the test executable"));
        child
            .args(["--exact", ADMIT_CASE, "--nocapture", "--test-threads", "1"])
            .envs(setting.iter().copied());
        let run = crate::restart::bounded(child, Duration::from_secs(120));
        let shown = format!(
            "{}{}",
            String::from_utf8_lossy(&run.stdout),
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(run.status.code(), Some(0), "{setting:?}: {shown}");
        assert!(
            shown.contains("test result: ok. 1 passed;"),
            "{setting:?}: {shown}"
        );
    }
}
