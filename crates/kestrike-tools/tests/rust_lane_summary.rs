//! Each case writes its evidence files into the evidence directory of a [`Lane`], starts
//! `bash scripts/rust-lane.sh summary <words>` through [`Lane::run`] under the lane's limit, and
//! asserts on the `summary.md` that the lane appends to. The lane reads the evidence files, the
//! inventory files and the crate sources under its working directory: the checkout for seven cases,
//! and for the two loom source cases a scratch root that holds copies of [`COPIED`] beside the Rust
//! sources the case writes.

#![cfg(target_os = "linux")]

use std::fs::{self, DirBuilder};
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{Value, parse};

use crate::pre_push_checks::push::{Run, top};
use crate::rust_lane::Lane;
use crate::suite_with_selection::{committed, member, texts};

const SCRIPT: &str = "scripts/rust-lane.sh";

const BASELINE: &str = "0123456789abcdef0123456789abcdef01234567";

/// The scratch root needs these files because the `loom` summary loads the selector from its working
/// directory, and the selector reads the inventory and registry in `scripts/` and the obligations in
/// `verification/`.
const COPIED: [&str; 5] = [
    "scripts/rust-lane.sh",
    "scripts/select-tests.py",
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

/// `evidence` panics where `evidence` already stands in the scratch directory, so each case's
/// evidence files lie in a directory that the case made.
fn evidence(lane: &Lane) -> PathBuf {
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
    lane.run(lane.lane(cwd, Path::new(SCRIPT), &all))
}

fn summarized(lane: &Lane, cwd: &Path, words: &[&str]) -> String {
    let step = started(lane, cwd, words);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    lane.read("summary.md")
}

fn failed(lane: &Lane, cwd: &Path, words: &[&str], reason: &str) {
    let step = started(lane, cwd, words);
    assert_eq!(step.code, Some(1), "{}", step.stderr);
    assert!(step.stderr.contains(reason), "{reason:?}: {}", step.stderr);
    let failure = lane.path("evidence/failure.txt");
    assert!(failure.exists(), "{}", step.stderr);
}

fn revision(lane: &Lane) -> String {
    let mut command = lane.command("git");
    command.args(["rev-parse", "HEAD"]).current_dir(top());
    let step = lane.run(command);
    assert_eq!(step.code, Some(0), "{}", step.stderr);
    step.stdout.trim().to_owned()
}

fn checkout(lane: &Lane, sources: &[(&str, &str)]) -> PathBuf {
    let root = lane.path("checkout");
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

#[test]
fn quint_summary_accepts_core_replay_and_blocked_cases() {
    let lane = Lane::new();
    let evidence = evidence(&lane);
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

#[test]
fn tlc_summary_prints_each_unreached_span_or_the_one_empty_line() {
    let lane = Lane::new();
    let evidence = evidence(&lane);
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
    for (name, unreached, present, absent) in rows {
        write(
            &evidence.join("report.json"),
            &format!(
                concat!(
                    r#"{{"credited": true, "cases": {{"put": {{"distinct": 5255, "seconds": 1.0, "#,
                    r#""liveness": false}}}}, "unreached": {}, "#,
                    r#""unreached_read": {{"cases": 24, "span_lines": 12854}}}}"#,
                ),
                unreached
            ),
        );
        unlink(&lane.path("summary.md"), true);
        let summary = summarized(&lane, top(), &["tlc", "pr"]);
        assert!(
            summary.contains(&present),
            "{name}: {present:?} in:\n{summary}"
        );
        assert!(
            !summary.contains(absent),
            "{name}: {absent:?} in:\n{summary}"
        );
    }
}

fn workspace_report(verdict: &str, reason: &str, executed_modules: bool) -> String {
    let executed = if executed_modules {
        r#", "executed_modules": {"net::put_tests": 36, "oracle": 249}"#
    } else {
        ""
    };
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

#[test]
fn the_workspace_summary_names_the_executed_witnesses() {
    let lane = Lane::new();
    let evidence = evidence(&lane);
    let report = evidence.join("report.json");
    write(&report, &workspace_report("credited", "null", true));
    let summary = summarized(&lane, top(), &["workspace"]);
    holds(&summary, "### Workspace suite: selection credited");
    holds(
        &summary,
        concat!(
            "- 1696 executed; ignored per crate: 0 campaign-monitor, 0 campaign-supervisor, ",
            "0 sim-host, 15 kestrike, 0 kestrike-aws, 0 kestrike-reconciler, 0 kestrike-tools, ",
            "0 kept-threads, 0 source-anchors, 0 spdk-sys",
        ),
    );
    let revision = revision(&lane);
    let census = format!("- revision {revision}; census baseline {BASELINE}");
    holds(&summary, &census);
    holds(
        &summary,
        concat!(
            "- kestrike witnesses: 2 required controls executed; tests executed per required ",
            "module: net::put_tests 36, oracle 249",
        ),
    );
    let mismatch = r#""kestrike executed 2 of 3 runnable tests""#;
    write(
        &report,
        &workspace_report("execution mismatch", mismatch, false),
    );
    let failure = evidence.join("failure.txt");
    write(
        &failure,
        "rust-lane.sh failed at line 246: python3 scripts/select-tests.py run\n",
    );
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, top(), &["workspace"]);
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
    let summary = summarized(&lane, top(), &["workspace"]);
    holds(
        &summary,
        &format!("### Workspace suite: red\n- revision {revision}\n- listing not reached"),
    );
    write(
        &failure,
        "rust-lane.sh failed at line 246: python3 scripts/select-tests.py run\n",
    );
    write(&report, &workspace_report("credited", mismatch, false));
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, top(), &["workspace"]);
    holds(&summary, "### Workspace suite: red\n");
    holds(
        &summary,
        "- reason: rust-lane.sh failed at line 246: python3 scripts/select-tests.py run",
    );
    write(
        &report,
        &workspace_report("execution mismatch", mismatch, true),
    );
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, top(), &["workspace"]);
    holds(
        &summary,
        "### Workspace suite: selection execution mismatch",
    );
    holds(
        &summary,
        "- kestrike witnesses: 2 required controls executed",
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

#[test]
fn the_loom_summary_names_the_registry_ignores() {
    let lane = Lane::new();
    let evidence = evidence(&lane);
    write(
        &evidence.join("report.json"),
        &loom_report("credit_model", 8),
    );
    let summary = summarized(&lane, top(), &["loom", "credit_model"]);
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
}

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
    let evidence = evidence(&lane);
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
    assert!(!evidence.join("failure.txt").exists(), "{summary}");
    let control = Lane::new();
    let root = checkout(
        &control,
        &[
            (
                "crates/kestrike/src/storage/readiness.rs",
                concat!(
                    "mod authority_model {\n    loom::model(|| {});\n}\n",
                    "mod other_model {\n    loom::model(|| {});\n}\n",
                ),
            ),
            (
                "crates/kestrike/src/storage/second.rs",
                "mod authority_model {\n    loom::model(|| {});\n}\n",
            ),
        ],
    );
    let evidence = self::evidence(&control);
    write(
        &evidence.join("report.json"),
        &loom_report("authority_model", 2),
    );
    failed(
        &control,
        &root,
        &["loom", "authority_model"],
        "expected one source for Loom authority_model, found 2",
    );
}

#[test]
fn the_genmc_summary_names_the_records_its_receipt_credits() {
    let lane = Lane::new();
    let evidence = evidence(&lane);
    write(
        &evidence.join("report.json"),
        r#"{"credited": true, "cases": {}}"#,
    );
    for (profile, credited) in [
        ("scheduled", "the pr and scheduled records"),
        ("pr", "the pr records only"),
    ] {
        let summary = summarized(&lane, top(), &["genmc", profile]);
        holds(&summary, &format!("### GenMC {profile} profile: credited"));
        holds(&summary, &format!("; this receipt credits {credited}\n"));
        unlink(&lane.path("summary.md"), false);
    }
}

#[test]
fn the_miri_summary_states_its_detectors_and_limits() {
    let lane = Lane::new();
    let evidence = evidence(&lane);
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
    let summary = summarized(&lane, top(), &["miri"]);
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
        holds(&summary, &line);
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
    let summary = summarized(&lane, top(), &["miri"]);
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
    unlink(&evidence.join("failure.txt"), false);
    unlink(&lane.path("summary.md"), false);
    let summary = summarized(&lane, top(), &["miri"]);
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
    let evidence = evidence(&lane);
    let revision = revision(&lane);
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
    for (verdict, record, line) in rows {
        write(&evidence.join("fuzz.json"), &record);
        if line == exited {
            write(&evidence.join("failure.txt"), "the fuzz run exited 1\n");
        }
        unlink(&lane.path("summary.md"), true);
        let summary = summarized(&lane, top(), &["fuzz"]);
        let heading =
            format!("### Frame, campaign and parser fuzz: {verdict}\n- revision {revision}\n");
        assert!(summary.contains(&heading), "{verdict}, {line}:\n{summary}");
        assert!(summary.contains(line), "{verdict}, {line}:\n{summary}");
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
    let evidence = evidence(&lane);
    write(&evidence.join("report.json"), &loom_report("kept_model", 9));
    let summary = summarized(&lane, &root, &["loom", "kept_model"]);
    holds(&summary, "### Loom kept_model: selection credited");
    holds(&summary, "preemption bounds: 2 at 2 sites\n");
    assert!(!evidence.join("failure.txt").exists(), "{summary}");
    let control = Lane::new();
    let root = checkout(
        &control,
        &[
            ("crates/kept-threads/src/kept_model.rs", own),
            ("crates/kept-threads/src/decoy/kept_model.rs", decoy),
        ],
    );
    let evidence = self::evidence(&control);
    write(&evidence.join("report.json"), &loom_report("kept_model", 9));
    failed(
        &control,
        &root,
        &["loom", "kept_model"],
        "expected one source for Loom kept_model, found 2",
    );
}
