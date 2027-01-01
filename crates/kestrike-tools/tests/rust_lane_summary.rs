//! Each case writes its evidence files into the evidence directory of a [`Lane`], starts
//! `bash scripts/rust-lane.sh summary <words>` through [`Lane::run`] under the lane's limit, and
//! asserts on the `summary.md` that the lane appends to. The evidence directory and `summary.md`
//! stand in the `Lane`'s scratch directory for every case. The working directory is where the lane
//! finds its scripts, inventory files and crate sources: the checkout for seven cases, and for the
//! two loom source cases and the filled-registry control a scratch root from [`checkout`] that holds
//! copies of [`COPIED`] beside the Rust sources the case writes.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

use kestrike_tools::json::{Value, parse};
use rustix::fs::{CWD, FileType, Mode, mknodat};

use crate::mount_cases::lane::entry;
use crate::pre_push_checks::push::{Run, top};
use crate::restart::shell_word;
use crate::rust_lane::Lane;
use crate::suite_with_selection::{committed, member, texts};

const SCRIPT: &str = "scripts/rust-lane.sh";

const BASELINE: &str = "0123456789abcdef0123456789abcdef01234567";

/// The scratch root needs these files because the `loom` summary starts `bash scripts/tool.sh select-tests
/// inventory` from its working directory, and the tool reads the inventory and registry in `scripts/` and the
/// obligations in `verification/`.
const COPIED: [&str; 4] = [
    "scripts/rust-lane.sh",
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

/// `launcher` returns the shell source for the scratch root's `scripts/tool.sh`: the script execs the binary
/// Cargo built for the cases, with `root` as its top and its own arguments behind.
fn launcher(root: &Path) -> String {
    let binary = Path::new(env!("CARGO_BIN_EXE_kestrike-tools"));
    format!("exec {} {} \"$@\"\n", shell_word(binary), shell_word(root))
}

/// `evidence_dir` panics where `evidence` already stands in the scratch directory, so each case's
/// evidence files lie in a directory that the case made.
fn evidence_dir(lane: &Lane) -> PathBuf {
    let path = lane.path("evidence");
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    path
}

fn write(path: &Path, text: &str) {
    fs::write(path, text).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
}

fn unlink(path: &Path, missing_ok: bool) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if missing_ok && error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

fn started(lane: &Lane, cwd: &Path, words: &[&str]) -> Run {
    let mut all = vec!["summary"];
    all.extend_from_slice(words);
    let mut command = lane.lane(cwd, Path::new(SCRIPT), &all);
    if cwd != top() {
        scrubbed(&mut command);
    }
    lane.run(command)
}

/// `scrubbed` removes from `command` each name beginning `GIT_` that the test process or `command`
/// carries, so Git takes the repository from the command's working directory.
fn scrubbed(command: &mut Command) {
    let own: Vec<OsString> = command
        .get_envs()
        .map(|(name, _)| name.to_owned())
        .collect();
    for name in std::env::vars_os().map(|(name, _)| name).chain(own) {
        if name.as_encoded_bytes().starts_with(b"GIT_") {
            command.env_remove(name);
        }
    }
}

fn summarized(lane: &Lane, cwd: &Path, words: &[&str]) -> String {
    summarized_as(lane, cwd, words, "")
}

/// `row` names the table row in the panic message, since every row of a loop shares one caller.
#[track_caller]
fn summarized_as(lane: &Lane, cwd: &Path, words: &[&str], row: &str) -> String {
    let step = started(lane, cwd, words);
    assert_eq!(step.code, Some(0), "{row} {words:?}: {step:?}");
    lane.read("summary.md")
}

#[track_caller]
fn failed(lane: &Lane, cwd: &Path, words: &[&str], reason: &str) {
    let step = started(lane, cwd, words);
    assert_eq!(step.code, Some(1), "{words:?}: {step:?}");
    assert!(step.stderr.contains(reason), "{reason:?}: {step:?}");
    absent(&lane.path("evidence/failure.txt"));
}

/// `absent` returns only for `NotFound` and panics for an existing entry, including a dangling
/// symlink, or any other lookup error.
#[track_caller]
fn absent(path: &Path) {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        other => panic!("{}: {other:?}", path.display()),
    }
}

#[track_caller]
fn revision(lane: &Lane, root: &Path) -> String {
    let mut command = lane.command("git");
    command.args(["rev-parse", "HEAD"]).current_dir(root);
    scrubbed(&mut command);
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{step:?}");
    step.stdout.trim().to_owned()
}

#[track_caller]
fn committed_checkout(lane: &Lane, sources: &[(&str, &str)]) -> PathBuf {
    committed_checkout_under(lane, sources, &[])
}

/// `committed_checkout_under` sets `runner` on each Git command ahead of [`scrubbed`], as the
/// environment a test runner hands the case.
#[track_caller]
fn committed_checkout_under(
    lane: &Lane,
    sources: &[(&str, &str)],
    runner: &[(&str, &Path)],
) -> PathBuf {
    let root = checkout(lane, sources);
    for words in [
        &["init", "-q"][..],
        &["add", "-A"][..],
        &[
            "-c",
            "user.name=case",
            "-c",
            "user.email=case@example.invalid",
            "commit",
            "-q",
            "-m",
            "case",
        ][..],
    ] {
        let mut command = lane.command("git");
        crate::git_support::unmaintained(&mut command)
            .args(words)
            .current_dir(&root)
            .envs(runner.iter().copied());
        scrubbed(&mut command);
        command
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null");
        let step = lane.run(command);
        assert_eq!(step.code, Some(0), "{words:?}: {step:?}");
    }
    root
}

/// `checkout`'s root name holds a space and a single quote, so each case that starts the root's launcher
/// reads both paths of [`launcher`] as single shell words.
fn checkout(lane: &Lane, sources: &[(&str, &str)]) -> PathBuf {
    let root = lane.path("the case's checkout");
    let made = |path: &Path| {
        let parent = path.parent().expect("a file of the root has a parent");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .unwrap_or_else(|error| panic!("{}: {error}", parent.display()));
    };
    for name in COPIED {
        let destination = root.join(name);
        made(&destination);
        fs::copy(top().join(name), &destination)
            .unwrap_or_else(|error| panic!("{}: {error}", destination.display()));
    }
    write(&root.join("scripts/tool.sh"), &launcher(&root));
    for (name, text) in sources {
        let destination = root.join(name);
        made(&destination);
        write(&destination, text);
    }
    root
}

#[track_caller]
fn holds(summary: &str, line: &str) {
    assert!(
        summary.contains(line),
        "{line:?} is missing from:\n{summary}"
    );
}

#[track_caller]
fn lacks(summary: &str, text: &str) {
    assert!(!summary.contains(text), "{text:?} stands in:\n{summary}");
}

/// `whole` asserts that `line` is one complete line of `summary`, so text appended to it fails.
#[track_caller]
fn whole(summary: &str, line: &str) {
    assert!(
        summary.lines().any(|found| found == line),
        "{line:?} is no whole line of:\n{summary}"
    );
}

fn count(summary: &str, line: &str) -> usize {
    summary.lines().filter(|found| *found == line).count()
}

/// `git_in` removes every inherited `GIT_` name with [`scrubbed`] and then sets `runner`, so the names
/// in `runner` reach Git; both Git configuration paths point at `/dev/null`.
#[track_caller]
fn git_in(lane: &Lane, cwd: &Path, words: &[&str], runner: &[(&str, &Path)]) -> String {
    let mut command = lane.command("git");
    crate::git_support::unmaintained(&mut command)
        .args(words)
        .current_dir(cwd);
    scrubbed(&mut command);
    command
        .envs(runner.iter().copied())
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null");
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{words:?}: {step:?}");
    step.stdout
}

#[test]
fn a_scratch_checkout_leaves_the_runner_s_repository_as_it_stands() {
    for stale in [false, true] {
        let lane = Lane::new();
        let other = lane.path("runner's repository");
        let elsewhere = lane.path("stale work tree");
        for directory in [&other, &elsewhere] {
            DirBuilder::new()
                .mode(0o700)
                .create(directory)
                .expect("the directory is made");
        }
        write(&other.join("kept"), "kept\n");
        write(&elsewhere.join("stale"), "stale\n");
        let author = [
            "-c",
            "user.name=case",
            "-c",
            "user.email=case@example.invalid",
        ];
        for words in [
            &["init", "-q"][..],
            &["add", "kept"][..],
            &[&author[..], &["commit", "-q", "-m", "kept"]].concat()[..],
        ] {
            git_in(&lane, &other, words, &[]);
        }
        let state = || {
            let head = git_in(&lane, &other, &["symbolic-ref", "HEAD"], &[]);
            let tip = git_in(&lane, &other, &["rev-parse", "HEAD"], &[]);
            let index = fs::read(other.join(".git/index")).expect("the index reads");
            (head, tip, index)
        };
        let before = state();
        let (git_dir, index) = (other.join(".git"), other.join(".git/index"));
        let mut runner = vec![
            ("GIT_DIR", git_dir.as_path()),
            ("GIT_INDEX_FILE", index.as_path()),
        ];
        if stale {
            runner.push(("GIT_WORK_TREE", elsewhere.as_path()));
        }
        let root = committed_checkout_under(&lane, &[], &runner);
        assert_eq!(state(), before, "stale work tree: {stale}");
        assert_ne!(revision(&lane, &root), before.1.trim());
        let own = fs::read(root.join(".git/index")).expect("the checkout's index reads");
        git_in(&lane, &root, &["add", "-A"], &runner);
        let after = state();
        assert_ne!(
            after.2, before.2,
            "the control arm's add reaches the runner's index; stale work tree: {stale}"
        );
        assert_eq!((&after.0, &after.1), (&before.0, &before.1));
        assert_eq!(fs::read(root.join(".git/index")).expect("it reads"), own);
    }
}

/// A credited Quint report prints the replay case's traces and actions and the progress case's
/// blocking issue.
#[test]
fn quint_summary_accepts_core_replay_and_blocked_cases() {
    let lane = Lane::new();
    let evidence = evidence_dir(&lane);
    write(
        &evidence.join("report.json"),
        concat!(
            r#"{"credited": true, "cases": {"#,
            r#""detect-replay": {"command": "replay", "traces": 2, "actions": 45}, "#,
            r#""detect-progress": {"command": "tlc", "distinct": 10, "depth": 7, "seconds": 1, "#,
            r#""blocked": "AQ-15"}}}"#,
        ),
    );
    let summary = summarized(&lane, top(), &["quint"]);
    holds(&summary, "detect-replay: core replay, 2 traces, 45 actions");
    holds(&summary, "detect-progress: withheld at AQ-15; no credit");
}

/// A credited TLC report prints one line per unreached span, the one empty-span line when every
/// list is empty, and a model's refusal text in place of its spans.
#[test]
fn tlc_summary_prints_each_unreached_span_or_the_one_empty_line() {
    let lane = Lane::new();
    let evidence = evidence_dir(&lane);
    let unreached = |lifecycle: &str, identity: &str| {
        format!(
            r#"{{"tla/Recovery.tla": [], "tla/Lifecycle.tla": {lifecycle}, "tla/Identity.tla": {identity}}}"#
        )
    };
    let stale = r#"{"section": "CReturnStale", "at": "333:27-333:41", "text": "UNCHANGED board"}"#;
    let line = "no listed span is unreached: 24 cases and 12854 span lines read";
    let rows = [
        (
            "one span",
            unreached("[]", &format!("[{stale}]")),
            "- tla/Identity.tla: unreached span of CReturnStale at 333:27-333:41: `UNCHANGED board`"
                .to_owned(),
            line,
        ),
        (
            "no span",
            unreached("[]", "[]"),
            format!("- {line}"),
            "unreached span of",
        ),
        (
            "a refused log",
            unreached(r#""put: tlc.log has no complete coverage report""#, "[]"),
            "- tla/Lifecycle.tla: unreached spans unread: put: tlc.log has no complete coverage report"
                .to_owned(),
            line,
        ),
    ];
    let report = |unreached: &str| {
        format!(
            concat!(
                r#"{{"credited": true, "cases": {{"put": {{"distinct": 5255, "seconds": 1.0, "#,
                r#""liveness": false}}}}, "unreached": {}, "#,
                r#""unreached_read": {{"cases": 24, "span_lines": 12854}}}}"#,
            ),
            unreached
        )
    };
    let mut summaries = Vec::new();
    for (name, unreached, present, absent) in rows {
        write(&evidence.join("report.json"), &report(&unreached));
        unlink(&lane.path("summary.md"), true);
        let summary = summarized_as(&lane, top(), &["tlc", "pr"], name);
        assert!(
            summary.contains(&present),
            "{name}: {present:?} in:\n{summary}"
        );
        assert!(
            !summary.contains(absent),
            "{name}: {absent:?} in:\n{summary}"
        );
        summaries.push(summary);
    }
    assert_eq!(
        count(&summaries[1], &format!("- {line}")),
        1,
        "{}",
        summaries[1]
    );
    let fresh = r#"{"section": "CReturnFresh", "at": "340:5-340:20", "text": "UNCHANGED tape"}"#;
    write(
        &evidence.join("report.json"),
        &report(&unreached("[]", &format!("[{stale}, {fresh}]"))),
    );
    unlink(&lane.path("summary.md"), false);
    let summary = summarized_as(&lane, top(), &["tlc", "pr"], "two spans");
    for span in [
        "- tla/Identity.tla: unreached span of CReturnStale at 333:27-333:41: `UNCHANGED board`",
        "- tla/Identity.tla: unreached span of CReturnFresh at 340:5-340:20: `UNCHANGED tape`",
    ] {
        assert_eq!(count(&summary, span), 1, "{span:?} in:\n{summary}");
    }
    lacks(&summary, line);
}

/// `put_tests` is the executed count of `net::put_tests` under `executed_modules`, which the
/// report omits when `put_tests` is `None`; `runnable_modules` always lists 36 for `net::put_tests`.
fn workspace_report(verdict: &str, reason: &str, put_tests: Option<u32>) -> String {
    let executed = put_tests
        .map(|count| {
            format!(r#", "executed_modules": {{"net::put_tests": {count}, "oracle": 249}}"#)
        })
        .unwrap_or_default();
    format!(
        concat!(
            r#"{{"baseline": "{}", "verdict": "{}", "reason": {}, "targets": {{"kestrike": {{"#,
            r#""executed": 1696, "observed_ignored": 15, "witnesses": {{"#,
            r#""controls": ["net::put_tests::one", "net::upload_tests::two"], "#,
            r#""runnable_modules": {{"net::put_tests": 36, "oracle": 249}}{}}}}}}}}}"#,
        ),
        BASELINE, verdict, reason, executed
    )
}

/// A saved run prints as credited from a checkout of its own commit. At a later commit of that checkout
/// the summary ends with exit 1, names both commits and gives no line of the run.
#[test]
fn a_saved_run_is_printed_from_a_checkout_of_its_own_commit_alone() {
    let lane = Lane::new();
    let root = committed_checkout(&lane, &[]);
    let evidence = evidence_dir(&lane);
    let ran = revision(&lane, &root);
    write(&evidence.join("commit.txt"), &format!("{ran}\n"));
    write(
        &evidence.join("report.json"),
        &workspace_report("credited", "null", Some(36)),
    );
    let own = summarized(&lane, &root, &["workspace"]);
    holds(&own, "### Workspace suite: selection credited");
    holds(&own, "- 1696 executed; ");
    let later = [
        "-c",
        "user.name=case",
        "-c",
        "user.email=case@example.invalid",
        "commit",
        "-q",
        "--allow-empty",
        "-m",
        "a later commit",
    ];
    git_in(&lane, &root, &later, &[]);
    let here = revision(&lane, &root);
    unlink(&lane.path("summary.md"), false);
    let step = started(&lane, &root, &["workspace"]);
    assert_eq!(step.code, Some(1), "{step:?}");
    let other = lane.read("summary.md");
    let red = format!(
        "### workspace: red\n- revision {ran}\n- reason: the run recorded that commit, and this checkout \
         stands at {here}; print the summary from a checkout of the run's commit\n"
    );
    assert!(other.starts_with(&red), "{other}");
    lacks(&other, "credited");
    lacks(&other, "executed");
}

/// A credited report prints the per-crate ignores, the revision and the executed witnesses; a
/// refused report keeps its verdict in the heading; a missing report prints the listing's state.
#[test]
fn the_workspace_summary_names_the_executed_witnesses() {
    let lane = Lane::new();
    let root = committed_checkout(&lane, &[]);
    let evidence = evidence_dir(&lane);
    let report = evidence.join("report.json");
    let revision = revision(&lane, &root);
    write(&evidence.join("commit.txt"), &format!("{revision}\n"));
    write(&report, &workspace_report("credited", "null", Some(36)));
    let credited = summarized(&lane, &root, &["workspace"]);
    holds(&credited, "### Workspace suite: selection credited");
    let per_crate = concat!(
        "- 1696 executed; ignored per crate: 0 campaign-monitor, 0 campaign-supervisor, ",
        "0 sim-host, 15 kestrike, 0 kestrike-aws, 0 kestrike-c, 0 kestrike-reconciler, ",
        "0 kestrike-tools, 0 kept-threads, 0 no-python, 0 source-anchors, 0 spdk-sys",
    );
    holds(&credited, per_crate);
    let census = format!("- revision {revision}; census baseline {BASELINE}");
    holds(&credited, &census);
    let witnessed = concat!(
        "- kestrike witnesses: 2 required controls executed; tests executed per required ",
        "module: net::put_tests 36, oracle 249",
    );
    holds(&credited, witnessed);
    let mismatch = r#""kestrike executed 2 of 3 runnable tests""#;
    write(
        &report,
        &workspace_report("execution mismatch", mismatch, None),
    );
    let failure = evidence.join("failure.txt");
    let trap = "rust-lane.sh failed at line 246: bash scripts/tool.sh select-tests run";
    write(&failure, &format!("{trap}\n"));
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, &root, &["workspace"]);
    holds(
        &summary,
        "### Workspace suite: selection execution mismatch",
    );
    holds(&summary, &census);
    holds(
        &summary,
        "- reason: kestrike executed 2 of 3 runnable tests",
    );
    lacks(&summary, "rust-lane.sh failed at line");
    lacks(&summary, "witnesses");
    unlink(&report, false);
    unlink(&failure, false);
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, &root, &["workspace"]);
    holds(
        &summary,
        &format!("### Workspace suite: red\n- revision {revision}\n- listing not reached"),
    );
    whole(&credited, per_crate);
    whole(&credited, witnessed);
    write(&failure, &format!("{trap}\n"));
    write(&report, &workspace_report("credited", "null", None));
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, &root, &["workspace"]);
    holds(&summary, "### Workspace suite: red\n");
    whole(&summary, &format!("- reason: {trap}"));
    write(
        &report,
        &workspace_report("execution mismatch", r#""the run exited 101""#, Some(35)),
    );
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, &root, &["workspace"]);
    holds(
        &summary,
        "### Workspace suite: selection execution mismatch",
    );
    whole(
        &summary,
        concat!(
            "- kestrike witnesses: 2 required controls executed; tests executed per required ",
            "module: net::put_tests 35, oracle 249",
        ),
    );
    unlink(&report, false);
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, &root, &["workspace"]);
    holds(
        &summary,
        &format!(
            "### Workspace suite: red\n- revision {revision}\n\
             - listing not reached; run not judged; reason: {trap}\n"
        ),
    );
}

fn loom_report(module: &str, count: u32) -> String {
    format!(
        concat!(
            r#"{{"baseline": "{}", "verdict": "credited", "reason": null, "targets": "#,
            r#"{{"{}": {{"listed": {}, "executed": {}, "observed_ignored": 0}}}}}}"#,
        ),
        BASELINE, module, count, count
    )
}

/// The fence line lists the tests that registry rows of cfg `loom` add to the module's ignores,
/// and reads `none` where the registry adds none.
#[test]
fn the_loom_summary_names_the_registry_ignores() {
    let lane = Lane::new();
    let credit_model =
        fs::read_to_string(top().join("crates/kestrike/src/storage/credit_model.rs"))
            .expect("the module reads");
    let root = committed_checkout(
        &lane,
        &[("crates/kestrike/src/storage/credit_model.rs", &credit_model)],
    );
    let evidence = evidence_dir(&lane);
    write(
        &evidence.join("report.json"),
        &loom_report("credit_model", 8),
    );
    let summary = summarized(&lane, &root, &["loom", "credit_model"]);
    let ignored = member(committed(), "loom")
        .and_then(|loom| member(loom, "credit_model"))
        .and_then(|module| member(module, "ignored"))
        .expect("the inventory declares the ignores of loom credit_model");
    let fences = texts(Some(ignored));
    holds(&summary, "### Loom credit_model: selection credited");
    holds(&summary, "- 8 listed, 8 executed, 0 ignored");
    let listed = if fences.is_empty() {
        "none".to_owned()
    } else {
        fences.join(", ")
    };
    holds(&summary, &format!("- excluded fence controls: {listed}"));
    let filled = Lane::new();
    let fences = [
        "storage::credit_model::dropping_both_fences_hides_a_credit",
        "storage::credit_model::dropping_the_return_fence_hides_a_credit",
    ];
    let registry = top().join("scripts/test-registry.json");
    let committed_rows = fs::read_to_string(&registry)
        .unwrap_or_else(|error| panic!("{}: {error}", registry.display()));
    let rows: String = fences
        .iter()
        .map(|id| {
            format!(
                r#"    {{"cfg": "loom", "target": "credit_model", "id": "{id}", "class": "brittle-bound", "cause": "a fence control"}},"#
            ) + "\n"
        })
        .collect();
    let planted = committed_rows.replacen("\"rows\": [\n", &format!("\"rows\": [\n{rows}"), 1);
    assert_ne!(
        planted,
        committed_rows,
        "{} holds no rows list",
        registry.display()
    );
    let root = checkout(
        &filled,
        &[(
            "crates/kestrike/src/storage/credit_model.rs",
            "fn credit() {\n    loom::model(|| {});\n}\n",
        )],
    );
    write(&root.join("scripts/test-registry.json"), &planted);
    let evidence = evidence_dir(&filled);
    write(
        &evidence.join("report.json"),
        &loom_report("credit_model", 8),
    );
    let summary = summarized(&filled, &root, &["loom", "credit_model"]);
    whole(
        &summary,
        &format!("- excluded fence controls: {}, {}", fences[0], fences[1]),
    );
}

/// The inline `mod authority_model` block is the module's one source, so the bounds count its own
/// `loom::model` call; a second such block makes two sources and the lane exits 1.
#[test]
fn the_loom_summary_reads_inline_models_without_sibling_bounds() {
    let lane = Lane::new();
    let root = checkout(
        &lane,
        &[(
            "crates/kestrike/src/storage/readiness.rs",
            concat!(
                "mod authority_model {\n    loom::model(|| {});\n}\n",
                "mod other_model {\n    loom::model(|| {});\n}\n",
            ),
        )],
    );
    let evidence = evidence_dir(&lane);
    write(
        &evidence.join("report.json"),
        &loom_report("authority_model", 2),
    );
    let summary = summarized(&lane, &root, &["loom", "authority_model"]);
    holds(&summary, "### Loom authority_model: selection credited");
    holds(
        &summary,
        "preemption bounds: unbounded (loom::model) at 1 sites",
    );
    holds(&summary, "- 2 listed, 2 executed, 0 ignored");
    absent(&evidence.join("failure.txt"));
    assert!(
        summary
            .lines()
            .any(|line| line.ends_with("preemption bounds: unbounded (loom::model) at 1 sites")),
        "{summary}"
    );
    write(
        &root.join("crates/kestrike/src/storage/second.rs"),
        "mod authority_model {\n    loom::model(|| {});\n}\n",
    );
    failed(
        &lane,
        &root,
        &["loom", "authority_model"],
        "expected one source for Loom authority_model, found 2",
    );
}

/// `names` returns directory names that, nested and each behind one `/`, hold `bytes` bytes.
fn names(bytes: usize) -> Vec<String> {
    assert_ne!(bytes, 1, "a name holds a byte behind its `/`");
    let mut names = Vec::new();
    let mut left = bytes;
    while left > 0 {
        let taken = if left == 257 { 255 } else { left.min(256) };
        names.push("d".repeat(taken - 1));
        left -= taken;
    }
    names
}

/// `nested` creates `under/<names in order>/<file>` with contents `text`. It builds the chain
/// from its last directory outward by renames, so each path it passes to a call holds the path
/// of the lane's scratch directory or of `under` and at most one name of `names` behind it.
fn nested(lane: &Lane, under: &Path, names: &[String], file: &str, text: &str) {
    let private = |path: &Path| {
        DirBuilder::new()
            .mode(0o700)
            .create(path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    };
    let moved = |from: &Path, to: &Path| {
        fs::rename(from, to).unwrap_or_else(|error| panic!("{}: {error}", to.display()));
    };
    let (inner, outer) = (lane.path("inner"), lane.path("outer"));
    private(&inner);
    write(&inner.join(file), text);
    for name in names.iter().rev() {
        private(&outer);
        moved(&inner, &outer.join(name));
        moved(&outer, &inner);
    }
    let first = names.first().expect("a chain holds a directory");
    moved(&inner.join(first), &under.join(first));
    fs::remove_dir(&inner).unwrap_or_else(|error| panic!("{}: {error}", inner.display()));
}

/// The summary names the module's tree `crates/<crate>/src` from its working directory. It reads
/// a source whose path from there holds one or two bytes fewer than `PATH_MAX`. For a source
/// path of `PATH_MAX` bytes, the summary command fails with `File name too long`.
#[test]
fn the_loom_summary_reads_a_source_whose_path_from_the_checkout_is_the_longest_a_lookup_takes() {
    const TREE: &str = "crates/kestrike/src";
    const FILE: &str = "authority_model.rs";
    let most = usize::try_from(libc::PATH_MAX).expect("a length fits");
    for length in [most - 2, most - 1, most] {
        let lane = Lane::new();
        let root = checkout(&lane, &[]);
        let chain = names(length - TREE.len() - 1 - FILE.len());
        let source: PathBuf = [TREE]
            .into_iter()
            .chain(chain.iter().map(String::as_str))
            .chain([FILE])
            .collect();
        assert_eq!(source.as_os_str().len(), length);
        let tree = root.join(TREE);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&tree)
            .unwrap_or_else(|error| panic!("{}: {error}", tree.display()));
        let model = "builder.preemption_bound = Some(2);\n";
        nested(&lane, &tree, &chain, FILE, model);
        let evidence = evidence_dir(&lane);
        write(
            &evidence.join("report.json"),
            &loom_report("authority_model", 2),
        );
        let words = ["loom", "authority_model"];
        if length == most {
            failed(&lane, &root, &words, "File name too long");
            continue;
        }
        let summary = summarized_as(&lane, &root, &words, &format!("{length} bytes"));
        holds(&summary, "### Loom authority_model: selection credited");
        holds(&summary, "preemption bounds: 2 at 1 sites");
        absent(&evidence.join("failure.txt"));
    }
}

fn report(lane: &Lane, root: &Path, words: &[&str]) -> Run {
    let mut command = lane.command(env!("CARGO_BIN_EXE_kestrike-tools"));
    command
        .arg(root)
        .args(["lane-summary", "report"])
        .args(words)
        .current_dir(root);
    lane.run(command)
}

/// All three `EVIDENCE` spellings must produce the same credited summary. The `.` and doubled
/// `/` spellings push the raw `report.json` path past `PATH_MAX - 1` bytes.
#[test]
fn the_summary_reads_an_evidence_directory_spelled_with_a_dot_component_at_the_lookup_limit() {
    const FILE: &str = "report.json";
    let most = usize::try_from(libc::PATH_MAX).expect("a length fits");
    let lane = Lane::new();
    let root = lane.path("root");
    for directory in [&root, &root.join("e")] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    }
    let chain = names(most - 1 - "e".len() - 1 - FILE.len());
    let credited = concat!(
        r#"{"credited": true, "tests": {"t": {"outcome": "allowed", "positive": 1, "#,
        r#""negative": 0}}}"#,
    );
    nested(&lane, &root.join("e"), &chain, FILE, credited);
    let below = chain.join("/");
    let plain = format!("e/{below}");
    assert_eq!(plain.len() + 1 + FILE.len(), most - 1);
    let mut printed = Vec::new();
    for evidence in [plain, format!("e/./{below}"), format!("e//{below}/.")] {
        let step = report(&lane, &root, &["rc11", &evidence, ""]);
        let spelling = &evidence[..4];
        assert_eq!(step.code, Some(0), "{spelling}: {}", step.stderr);
        holds(&step.stdout, "### RC11 litmus oracle: credited\n");
        holds(&step.stdout, "\n- t: allowed (1 positive, 0 negative)\n");
        printed.push(step.stdout);
    }
    assert!(printed.iter().all(|stdout| *stdout == printed[0]));
}

/// The GenMC diagnostic identifies the registry by its working-directory-relative path,
/// `verification/genmc/expected.json`.
#[test]
fn the_genmc_summary_names_its_registry_from_the_working_directory() {
    let lane = Lane::new();
    let root = lane.path("root");
    for directory in [&root, &root.join("evidence")] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    }
    write(
        &root.join("evidence/report.json"),
        r#"{"credited": true, "cases": {}}"#,
    );
    let step = report(&lane, &root, &["genmc", "evidence", "pr"]);
    assert_eq!(step.code, Some(1), "{step:?}");
    assert!(
        step.stderr
            .starts_with("lane-summary: verification/genmc/expected.json: "),
        "{step:?}"
    );
}

#[test]
fn the_genmc_summary_names_the_records_its_receipt_credits() {
    let lane = Lane::new();
    let evidence = evidence_dir(&lane);
    write(
        &evidence.join("report.json"),
        r#"{"credited": true, "cases": {}}"#,
    );
    for (profile, credited) in [
        ("scheduled", "the pr and scheduled records"),
        ("pr", "the pr records only"),
    ] {
        let summary = summarized_as(&lane, top(), &["genmc", profile], profile);
        holds(&summary, &format!("### GenMC {profile} profile: credited"));
        holds(&summary, &format!("; this receipt credits {credited}\n"));
        unlink(&lane.path("summary.md"), false);
    }
}

#[test]
fn the_miri_summary_states_its_detectors_and_limits() {
    let lane = Lane::new();
    let root = committed_checkout(&lane, &[]);
    let evidence = evidence_dir(&lane);
    let inventory = top().join("scripts/test-inventory.json");
    let text = fs::read_to_string(&inventory)
        .unwrap_or_else(|error| panic!("{}: {error}", inventory.display()));
    let parsed = parse(&text).expect("the inventory is JSON");
    let selected = match member(&parsed, "miri").and_then(|miri| member(miri, "tests")) {
        Some(Value::Array(tests)) => tests.len(),
        other => panic!("the inventory's miri tests are {other:?}"),
    };
    write(
        &evidence.join("report.json"),
        &format!(
            concat!(
                r#"{{"baseline": "{}", "verdict": "credited", "reason": null, "targets": "#,
                r#"{{"kestrike": {{"executed": {}, "interpreter_ignored": 46}}}}}}"#,
            ),
            BASELINE, selected
        ),
    );
    let pins = "- miri 0.1.0 (stub); MIRIFLAGS=-Zmiri-seed=0 -Zmiri-permissive-provenance";
    write(&evidence.join("pins.txt"), &format!("{pins}\n"));
    let control = "storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter";
    let controls = evidence.join("controls.txt");
    write(&controls, &format!("{control}\t1\tfound\n"));
    let credited = summarized(&lane, &root, &["miri"]);
    for line in [
        "### Miri ownership corpus: selection credited".to_owned(),
        format!(
            "- {selected} of {selected} selected IDs executed at seed 0 on one test thread; \
             46 interpreter ignores reconciled"
        ),
        format!("- control `{control}`: exit 1, diagnostic found"),
        "with isolation enabled; no detector is disabled".to_owned(),
        "- limit: one sampled schedule at seed 0; weak-memory emulation bounds store buffers and \
         is incomplete"
            .to_owned(),
        "- limit: integer-to-pointer casts are accepted without warning across the run".to_owned(),
        pins.to_owned(),
    ] {
        holds(&credited, &line);
    }
    write(&controls, &format!("{control}\t124\tfound\n"));
    write(
        &evidence.join("failure.txt"),
        &format!(
            "the Miri control {control} exited 124 without the diagnostic 'Data race detected'; \
             see control-1.txt\n"
        ),
    );
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, &root, &["miri"]);
    holds(&summary, "### Miri ownership corpus: red");
    holds(
        &summary,
        &format!("- reason: the Miri control {control} exited 124 without the diagnostic"),
    );
    holds(
        &summary,
        &format!("- control `{control}`: exit 124, diagnostic found"),
    );
    let heading = summary.split('\n').next().unwrap_or_default();
    lacks(heading, "credited");
    whole(
        &credited,
        "- detectors: Stacked Borrows aliasing (the default model), data races, weak memory and \
         leaks, all at their defaults, with isolation enabled; no detector is disabled",
    );
    unlink(&evidence.join("failure.txt"), false);
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, &root, &["miri"]);
    let heading = summary.split('\n').next().unwrap_or_default();
    holds(heading, "credited");
}

const CAMPAIGN: &str = concat!(
    r#"{"seeds": 4, "runs": 400, "seconds": 120, "executed": 400, "pass": 390, "failure": 0, "#,
    r#""nonseed_pass": 11}"#,
);

const PARSER: &str = concat!(
    r#"{"seeds": 9, "runs": 9000, "seconds": 60, "executed": 9000, "pass": 8000, "failure": 0, "#,
    r#""nonseed_pass": 7900}"#,
);

fn fuzz_record(runs: u32, campaign: bool, parsers: Option<&[&str]>) -> String {
    let mut record = format!(r#"{{"seeds": 22, "runs": {runs}, "seconds": 61"#);
    if campaign {
        record.push_str(&format!(r#", "campaign": {CAMPAIGN}"#));
    }
    if let Some(names) = parsers {
        let members: Vec<String> = names
            .iter()
            .map(|name| format!(r#""{name}": {PARSER}"#))
            .collect();
        record.push_str(&format!(r#", "parsers": {{{}}}"#, members.join(", ")));
    }
    record.push('}');
    record
}

#[test]
fn the_fuzz_summary_names_the_revision_on_both_verdicts() {
    let lane = Lane::new();
    let root = committed_checkout(&lane, &[]);
    let evidence = evidence_dir(&lane);
    let revision = revision(&lane, &root);
    write(&evidence.join("commit.txt"), &format!("{revision}\n"));
    let both: &[&str] = &["record", "wire"];
    let full = fuzz_record(1000, true, Some(both));
    let unfinished = "- reason: the run did not finish";
    let exited = "- reason: the fuzz run exited 1";
    let rows = [
        (
            "passed",
            full.clone(),
            "- cargo-fuzz 0.13.2, sanitizer address, 22 seed files",
        ),
        (
            "passed",
            full.clone(),
            concat!(
                "- campaign: instrumented worker, 4 seeds each passed, wrong-byte control audited ",
                "before its abort, 400 runs in 120 s, none failed, 11 generated passes",
            ),
        ),
        (
            "passed",
            full.clone(),
            concat!(
                "- wire: instrumented worker, 9 seeds each passed, 9000 runs in 60 s, none failed, ",
                "7900 generated passes; the real path against its literal reference",
            ),
        ),
        ("red", fuzz_record(1000, false, None), unfinished),
        (
            "passed",
            full.clone(),
            concat!(
                "- record: instrumented worker, 9 seeds each passed, 9000 runs in 60 s, none failed, ",
                "7900 generated passes; the real path against its literal reference",
            ),
        ),
        ("red", fuzz_record(1000, true, None), unfinished),
        ("red", fuzz_record(23, true, Some(both)), unfinished),
        (
            "red",
            fuzz_record(1000, true, Some(&["record"])),
            unfinished,
        ),
        ("red", full, exited),
    ];
    for (index, (verdict, record, line)) in rows.into_iter().enumerate() {
        let row = format!("row {index}");
        write(&evidence.join("fuzz.json"), &record);
        if line == exited {
            write(&evidence.join("failure.txt"), "the fuzz run exited 1\n");
        }
        unlink(&lane.path("summary.md"), true);
        let summary = summarized_as(&lane, &root, &["fuzz"], &row);
        let heading =
            format!("### Frame, campaign and parser fuzz: {verdict}\n- revision {revision}\n");
        assert!(
            summary.contains(&heading),
            "{row}, {verdict}, {line}:\n{summary}"
        );
        assert!(
            summary.contains(line),
            "{row}, {verdict}, {line}:\n{summary}"
        );
    }
}

#[test]
fn the_loom_summary_reads_the_sources_of_the_modules_own_crate() {
    let lane = Lane::new();
    let own = concat!(
        "fn bounded(preemptions: usize, kernel: impl Fn()) {\n",
        "    model.preemption_bound = Some(preemptions);\n}\n",
        "fn first() {\n    bounded(2, || {});\n}\n",
        "fn second() {\n    bounded(2, || {});\n}\n",
    );
    let decoy = "fn decoy() {\n    loom::model(|| {});\n}\n";
    let root = checkout(
        &lane,
        &[
            ("crates/kept-threads/src/kept_model.rs", own),
            ("crates/kestrike/src/kept_model.rs", decoy),
        ],
    );
    let evidence = evidence_dir(&lane);
    write(&evidence.join("report.json"), &loom_report("kept_model", 9));
    let summary = summarized(&lane, &root, &["loom", "kept_model"]);
    holds(&summary, "### Loom kept_model: selection credited");
    holds(&summary, "preemption bounds: 2 at 2 sites\n");
    absent(&evidence.join("failure.txt"));
    let moved = root.join("crates/kept-threads/src/decoy");
    DirBuilder::new()
        .mode(0o700)
        .create(&moved)
        .unwrap_or_else(|error| panic!("{}: {error}", moved.display()));
    let decoy = root.join("crates/kestrike/src/kept_model.rs");
    fs::rename(&decoy, moved.join("kept_model.rs"))
        .unwrap_or_else(|error| panic!("{}: {error}", decoy.display()));
    failed(
        &lane,
        &root,
        &["loom", "kept_model"],
        "expected one source for Loom kept_model, found 2",
    );
}

#[test]
fn a_summary_whose_inventory_read_fails_is_red_with_the_launcher_s_reason() {
    let lane = Lane::new();
    let root = committed_checkout(&lane, &[]);
    let refusing =
        "if [ \"$1\" = select-tests ]; then echo 'the launcher failed' >&2; exit 127; fi\n";
    write(
        &root.join("scripts/tool.sh"),
        &format!("{refusing}{}", launcher(&root)),
    );
    evidence_dir(&lane);
    let step = started(&lane, &root, &["workspace"]);
    assert_ne!(step.code, Some(0), "{step:?}");
    let shown = format!("{}{}", step.stdout, lane.read("summary.md"));
    assert!(shown.contains("### workspace: red"), "{step:?}");
    assert!(
        shown.contains("- reason: the declared inventory was not read: the launcher failed"),
        "{step:?}"
    );
}

#[test]
fn a_failure_txt_that_is_a_fifo_or_a_link_ends_the_summary_with_its_line_within_the_limit() {
    let lane = Lane::new();
    let root = lane.path("root");
    let evidence = root.join("evidence");
    for directory in [&root, &evidence] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    }
    let outside = lane.path("outside.txt");
    write(&outside, "a refusal the writer did not make\n");
    let credited = lane.path("outside.json");
    write(&credited, CREDITED);
    let report_json = evidence.join("report.json");
    write(&report_json, CREDITED);
    let unpinned = report(&lane, &root, &["rc11", "evidence", ""]);
    assert_eq!(unpinned.code, Some(0), "{unpinned:?}");
    holds(&unpinned.stdout, ": credited\n");
    unlink(&report_json, false);
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for (name, word) in [
        ("failure.txt", "miri"),
        ("report.json", "rc11"),
        ("pins.txt", "rc11"),
    ] {
        let named = evidence.join(name);
        let lead = format!("lane-summary: evidence/{name}: ");
        if name == "pins.txt" {
            write(&report_json, CREDITED);
        }
        let rows = [
            "a FIFO",
            "a symbolic link to a file outside the evidence",
            "a symbolic link to the null device",
            "a socket",
        ];
        let rows = if name == "failure.txt" {
            &rows[..]
        } else {
            &rows[..3]
        };
        for &row in rows {
            unlink(&named, true);
            let mode = Mode::from_raw_mode(0o600);
            match row {
                "a FIFO" => mknodat(CWD, &named, FileType::Fifo, mode, 0).map_err(io::Error::from),
                "a socket" => {
                    mknodat(CWD, &named, FileType::Socket, mode, 0).map_err(io::Error::from)
                }
                "a symbolic link to the null device" => symlink("/dev/null", &named),
                _ if name == "report.json" => symlink(&credited, &named),
                _ => symlink(&outside, &named),
            }
            .unwrap_or_else(|error| panic!("{name}, {row}: {error}"));
            let step = report(&lane, &root, &[word, "evidence", ""]);
            let refused = if matches!(row, "a FIFO" | "a socket") {
                step.stderr == format!("{lead}it is no regular file\n")
            } else {
                step.stderr.starts_with(&lead) && step.stderr.lines().count() == 1
            };
            ended.push((name, row, step.code, step.stdout, refused));
            expected.push((name, row, Some(1), String::new(), true));
        }
        unlink(&named, false);
    }
    assert_eq!(ended, expected);
    unlink(&report_json, false);
    let root = checkout(&lane, &[]);
    let evidence = root.join("evidence");
    DirBuilder::new()
        .mode(0o700)
        .create(&evidence)
        .unwrap_or_else(|error| panic!("{}: {error}", evidence.display()));
    write(&evidence.join("failure.txt"), "the lane's refusal\n");
    let step = report(&lane, &root, &["miri", "evidence", ""]);
    assert_eq!((step.code, step.stderr.as_str()), (Some(0), ""), "{step:?}");
    holds(&step.stdout, "### Miri ownership corpus: red\n");
    holds(
        &step.stdout,
        "\n- listing not reached; run not judged; reason: the lane's refusal\n",
    );
}

const REASON_LIMIT: usize = 1 << 16;

const CREDITED: &str = concat!(
    r#"{"credited": true, "tests": {"t": {"outcome": "allowed", "positive": 1, "#,
    r#""negative": 0}}}"#,
);

#[test]
fn a_summary_whose_reader_refuses_failure_txt_ends_with_the_reader_s_line_and_leaves_the_entry() {
    let lane = Lane::new();
    let root = checkout(&lane, &[]);
    let evidence = evidence_dir(&lane);
    let outside = lane.path("outside.txt");
    let written = "a refusal the writer did not make\n";
    write(&outside, written);
    let named = evidence.join("failure.txt");
    let lead = format!("lane-summary: {}: ", named.display());
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for row in [
        "a FIFO",
        "a symbolic link to outside.txt",
        "a symbolic link to the null device",
    ] {
        unlink(&named, true);
        match row {
            "a FIFO" => mknodat(CWD, &named, FileType::Fifo, Mode::from_raw_mode(0o600), 0)
                .map_err(io::Error::from),
            "a symbolic link to outside.txt" => symlink(&outside, &named),
            _ => symlink("/dev/null", &named),
        }
        .unwrap_or_else(|error| panic!("{row}: {error}"));
        let step = started(&lane, &root, &["miri"]);
        let (refused, planted) = match row {
            "a FIFO" => (
                step.stderr == format!("{lead}it is no regular file\n"),
                "a FIFO".to_owned(),
            ),
            _ => (
                step.stderr.starts_with(&lead) && step.stderr.lines().count() == 1,
                if row == "a symbolic link to outside.txt" {
                    format!("a link to {}", outside.display())
                } else {
                    "a link to /dev/null".to_owned()
                },
            ),
        };
        let mut names: Vec<String> = fs::read_dir(&evidence)
            .expect("the evidence lists")
            .map(|name| {
                let name = name.expect("an evidence entry reads").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        ended.push((
            row,
            step.code,
            step.stdout,
            refused,
            entry(&named),
            fs::read_to_string(&outside).ok(),
            names,
        ));
        expected.push((
            row,
            Some(1),
            String::new(),
            true,
            planted,
            Some(written.to_owned()),
            vec!["failure.txt".to_owned()],
        ));
    }
    assert_eq!(ended, expected);
}

#[test]
fn an_evidence_path_that_names_no_directory_ends_the_summary_with_the_open_s_line() {
    let lane = Lane::new();
    let root = lane.path("root");
    let made = |directory: &Path| {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    };
    made(&root);
    let named = root.join("evidence");
    let mut ended = Vec::new();
    let mut expected = Vec::new();
    for (row, error) in [
        ("no entry", "No such file or directory (os error 2)"),
        ("a regular file", "Not a directory (os error 20)"),
        (
            "a symbolic link to an absent name",
            "No such file or directory (os error 2)",
        ),
    ] {
        unlink(&named, true);
        match row {
            "no entry" => Ok(()),
            "a regular file" => fs::write(&named, ""),
            _ => symlink(root.join("absent"), &named),
        }
        .unwrap_or_else(|error| panic!("{row}: {error}"));
        let step = report(&lane, &root, &["rc11", "evidence", ""]);
        ended.push((row, step.code, step.stdout, step.stderr));
        expected.push((
            row,
            Some(1),
            String::new(),
            format!("lane-summary: evidence/failure.txt: {error}\n"),
        ));
    }
    assert_eq!(ended, expected);
    unlink(&named, false);
    made(&named);
    write(&named.join("report.json"), CREDITED);
    write(&root.join("report.json"), CREDITED);
    for evidence in ["evidence", "."] {
        let step = report(&lane, &root, &["rc11", evidence, ""]);
        assert_eq!(
            (step.code, step.stderr.as_str()),
            (Some(0), ""),
            "{evidence}: {step:?}"
        );
        holds(&step.stdout, "### RC11 litmus oracle: credited\n");
    }
}

#[test]
fn a_failure_txt_past_the_reason_s_limit_prints_its_reason_cut_at_the_limit_with_a_mark() {
    let lane = Lane::new();
    let root = lane.path("root");
    for directory in [&root, &root.join("evidence")] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
    }
    write(&root.join("evidence/report.json"), CREDITED);
    let named = root.join("evidence/failure.txt");
    let reason = "r".repeat(REASON_LIMIT - 1);
    write(&named, &format!("{reason}\n"));
    let step = report(&lane, &root, &["rc11", "evidence", ""]);
    assert_eq!(
        (step.code, step.stderr.as_str()),
        (Some(0), ""),
        "a file of the limit's length"
    );
    holds(&step.stdout, ": red\n");
    holds(&step.stdout, &format!("\n- reason: {reason}\n"));
    let mark = |held: usize| {
        format!(
            " [the reason is cut here: failure.txt holds {held} bytes, and the summary prints at most \
             its first 65536]"
        )
    };
    for (row, written, shown) in [
        (
            "one byte past the limit",
            format!("{reason}r\n"),
            format!("{reason}r{}", mark(REASON_LIMIT + 1)),
        ),
        (
            "a character of two bytes across the limit",
            format!("{reason}\u{e9} and a tail\n"),
            format!("{reason}{}", mark(REASON_LIMIT + 13)),
        ),
        (
            "white space ahead of the limit",
            format!("{}   rr and a tail\n", &reason[2..]),
            format!("{}{}", &reason[2..], mark(REASON_LIMIT + 14)),
        ),
    ] {
        write(&named, &written);
        let step = report(&lane, &root, &["rc11", "evidence", ""]);
        assert_eq!((step.code, step.stderr.as_str()), (Some(0), ""), "{row}");
        holds(&step.stdout, ": red\n");
        holds(&step.stdout, &format!("\n- reason: {shown}\n"));
    }
}
