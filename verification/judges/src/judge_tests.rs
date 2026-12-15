use std::fs;
use std::path::PathBuf;

use super::*;
use crate::lanes::{LOOM, WORKSPACE};
use crate::phase::tests::{Scratch, fresh};
use crate::verdict::tests::{EMPTY, PATH, failed, out, passed};

const ROW: &str = "sample-geometry";
const LOOM_ROW: &str = "sample-prefix";
const LOOM_PATH: &str = "storage::durable_prefix_model::a_return_follows_the_persistence";
const LOOM_RAN: &str = "\
    Finished `release` profile [optimized] target(s) in 0.40s
     Running unittests src/lib.rs (target/release/deps/kestrike-0c9a1d2e3f405162)
";
const CARGO: &str = "cargo 1.99.0 (5f94df478 2026-08-27)\n";
const RUSTC: &str = "rustc 1.99.0 (b940084d7 2026-09-28)\n";
const LOOM_TREE: &str = "loom v0.7.2\n[dev-dependencies]\n";
const FINISHED: &str = "    Finished `test` profile [optimized + debuginfo] target(s) in 0.31s\n";
const METADATA: &str = r#"{"packages": [{"name": "kestrike", "targets": [{"name": "kestrike", "kind": ["lib"]}, {"name": "storage_unit", "kind": ["test"]}]}, {"name": "kestrike-tools", "targets": [{"name": "kestrike_tools", "kind": ["lib"]}, {"name": "tools", "kind": ["test"]}]}], "version": 1}"#;

fn split(words: &str) -> Vec<String> {
    words.split(' ').map(str::to_owned).collect()
}

fn workspace_words() -> Vec<String> {
    split(&format!(
        "{ROW} --package kestrike --target lib --test {PATH}"
    ))
}

fn with_id(id: &str, mut words: Vec<String>) -> Vec<String> {
    words[0] = id.to_owned();
    words
}

fn unknown_words() -> Vec<String> {
    let mut words = with_id("unknown-word", workspace_words());
    words.extend(split("--jobs 4"));
    words
}

fn unit_words() -> Vec<String> {
    split(
        "sample-unit --package kestrike --target test:storage_unit --test storage::fill_tests::a_fill_holds",
    )
}

fn elsewhere_words() -> Vec<String> {
    split(
        "unit-elsewhere --package kestrike-tools --target test:storage_unit --test storage::fill_tests::a_fill_holds",
    )
}

fn loom_words() -> Vec<String> {
    let words =
        format!("{LOOM_ROW} --package kestrike --module durable_prefix_model --test {LOOM_PATH}");
    words.split(' ').map(str::to_owned).collect()
}

struct Fixture {
    scratch: Scratch,
    root: PathBuf,
}

fn ledger_row(lane: &str, words: &[String]) -> Value {
    json!({
        "id": words[0],
        "judge": format!("verification/judges/{lane}-judge {}", words.join(" ")),
        "mutant": {"path": "crates/kestrike/src/lib.rs", "old": "a", "new": "b"},
        "status": "open",
    })
}

impl Fixture {
    fn new() -> Fixture {
        let scratch = fresh();
        let root = scratch.path().join("root");
        fs::create_dir_all(root.join("verification")).expect("the root");
        let root = root.canonicalize().expect("the root's canonical path");
        let rows = json!([
            ledger_row("workspace", &workspace_words()),
            ledger_row("loom", &loom_words()),
            ledger_row("workspace", &with_id("twice", workspace_words())),
            ledger_row("workspace", &with_id("twice", workspace_words())),
            ledger_row("workspace", &unknown_words()),
            ledger_row("workspace", &unit_words()),
            ledger_row("workspace", &elsewhere_words()),
            {
                "id": "other-launcher",
                "judge": format!("verification/judges/workspace {}", with_id("other-launcher", workspace_words()).join(" ")),
            },
        ]);
        let ledger = json!({"schema": 1, "system": "kestrike", "rows": rows, "excluded": []});
        fs::write(root.join(LEDGER), ledger.to_string()).expect("the ledger");
        let project =
            "system: kestrike\ntools:\n  - cargo 1.99.0\n  - rustc 1.99.0\n  - loom 0.7.2\n";
        fs::write(root.join(PROJECT), project).expect("the project");
        Fixture { scratch, root }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    fn evidence(
        &self,
        lane: &Lane,
        words: &[String],
        phases: &[(&str, &str, &str, &str)],
    ) -> PathBuf {
        let parsed = words::parse(
            lane.selectors,
            ["judge", "launcher"].iter().map(OsString::from).chain(
                words
                    .iter()
                    .chain(&["--receipt".to_owned(), "r".to_owned()])
                    .map(OsString::from),
            ),
        )
        .expect("the words parse");
        let plan = (lane.plan)(&parsed.selected).expect("a plan");
        let dir = self.path(&format!("evidence-{}", phases.len()));
        fs::create_dir(&dir).expect("the evidence directory");
        let record = json!({
            "row": words[0],
            "mode": "live",
            "command": plan.command(),
            "inputs": {"Cargo.toml": tree::sha256(b"[workspace]\n")},
            "starts": {"cargo": tree::sha256(b"cargo"), "rustc": tree::sha256(b"rustc")},
        });
        fs::write(dir.join("record.json"), record.to_string()).expect("the record");
        for (name, out, err, status) in phases {
            fs::write(dir.join(format!("{name}.out")), out).expect("a stream");
            fs::write(dir.join(format!("{name}.err")), err).expect("a stream");
            fs::write(dir.join(format!("{name}.status")), status).expect("a status");
        }
        dir
    }

    fn judge(&self, lane: &Lane, words: &[String], tail: &[&str]) -> i32 {
        let launcher = format!("verification/judges/{}-judge", lane.name);
        let args = [lane.name, launcher.as_str()]
            .into_iter()
            .map(OsString::from)
            .chain(words.iter().map(OsString::from))
            .chain(tail.iter().map(OsString::from));
        judge(lane, &self.root, args, &AtomicI32::new(0))
    }
}

fn replayed(lane: &Lane, words: &[String], phases: &[(&str, &str, &str, &str)]) -> (i32, Value) {
    let fixture = Fixture::new();
    let dir = fixture.evidence(lane, words, phases);
    let receipt = fixture.path("receipt.json");
    let code = fixture.judge(
        lane,
        words,
        &[
            "--evidence",
            dir.to_str().expect("a UTF-8 path"),
            "--receipt",
            receipt.to_str().expect("a UTF-8 path"),
        ],
    );
    let written = ledger::json(&receipt).expect("the receipt is written");
    let key = &written["key"];
    for field in [
        "row", "mode", "command", "inputs", "judge", "tool", "outcome", "detail",
    ] {
        assert!(key.get(field).is_some(), "the receipt's key lacks {field}");
    }
    assert_eq!(key["mode"], "replay");
    assert_eq!(key["row"], words[0].as_str());
    assert_eq!(key["inputs"]["Cargo.toml"], tree::sha256(b"[workspace]\n"));
    (code, key.clone())
}

fn probes<'a>(lane: &Lane) -> Vec<(&'a str, &'a str, &'a str, &'a str)> {
    let mut phases = vec![
        ("cargo-version", CARGO, "", "exit 0\n"),
        ("rustc-version", RUSTC, "", "exit 0\n"),
    ];
    if lane.name == "loom" {
        phases.push(("loom-tree", LOOM_TREE, "", "exit 0\n"));
    }
    phases.push((BINDING, METADATA, "", "exit 0\n"));
    phases
}

type Recorded<'a> = Vec<(&'a str, String, String, &'a str)>;

fn lane_cases(lane: &Lane, words: &[String], path: &str, ran: &str, stem: &str) {
    let pass = passed("body ran");
    let fail = failed().replace(PATH, path);
    let pass = pass.replace(PATH, path);
    let zero = out(EMPTY);
    let ignored = out(&format!(
        "\nrunning 1 test\ntest {path} ... ignored\n\nsuccesses:\n\nsuccesses:\n\ntest result: ok. \
         0 passed; 0 failed; 1 ignored; 0 measured; 5849 filtered out; finished in 0.00s\n\n"
    ));
    let not_run = passed("not run: root searches a directory of mode 0o000").replace(PATH, path);
    let single = |text: &str| -> String {
        if lane.name == "loom" {
            let inner = text
                .strip_prefix(EMPTY)
                .and_then(|text| text.strip_suffix(EMPTY));
            inner.expect("a block between two empty ones").to_owned()
        } else {
            text.to_owned()
        }
    };
    let built = ("build", "", FINISHED, "exit 0\n");
    let cases: Vec<(&str, Recorded, i32, &str)> = vec![
        (
            "credited",
            vec![("run", single(&pass), ran.to_owned(), "exit 0\n")],
            0,
            "... ok in",
        ),
        (
            "failed",
            vec![("run", single(&fail), ran.to_owned(), "exit 101\n")],
            1,
            "FAILED: panicked at",
        ),
        (
            "zero",
            vec![("run", single(&zero), ran.to_owned(), "exit 0\n")],
            1,
            "unmet witness",
        ),
        (
            "ignored",
            vec![("run", single(&ignored), ran.to_owned(), "exit 0\n")],
            1,
            "unmet witness",
        ),
        (
            "not run",
            vec![("run", single(&not_run), ran.to_owned(), "exit 0\n")],
            1,
            "not run:",
        ),
        (
            "unparsed",
            vec![("run", "garbage\n".to_owned(), ran.to_owned(), "exit 0\n")],
            2,
            "unparsed",
        ),
    ];
    for (case, run, code, shown) in cases {
        let mut phases = probes(lane);
        phases.push(built);
        let run: Vec<(&str, &str, &str, &str)> = run
            .iter()
            .map(|(name, out, err, status)| (*name, out.as_str(), err.as_str(), *status))
            .collect();
        phases.extend(run);
        let (got, key) = replayed(lane, words, &phases);
        let detail = key["detail"].as_str().unwrap_or_default();
        assert_eq!(got, code, "{} {case}: {detail}", lane.name);
        assert!(detail.contains(shown), "{} {case}: {detail}", lane.name);
        if code == 0 {
            assert!(detail.contains(stem), "{detail}");
            assert_eq!(key["tool"]["cargo"]["line"], CARGO.trim_end());
        }
    }
    let mut drift = probes(lane);
    drift[0] = (
        "cargo-version",
        "cargo 1.98.0 (0d3a1b2c3 2026-07-02)\n",
        "",
        "exit 0\n",
    );
    let (got, key) = replayed(lane, words, &drift);
    assert_eq!(got, 2, "{} drift: {}", lane.name, key["detail"]);
    assert!(
        key["detail"]
            .as_str()
            .is_some_and(|detail| detail.starts_with("drift: cargo"))
    );
    if lane.name == "loom" {
        let mut drift = probes(lane);
        drift[2] = (
            "loom-tree",
            "loom v0.7.3\n[dev-dependencies]\n",
            "",
            "exit 0\n",
        );
        let (got, key) = replayed(lane, words, &drift);
        assert_eq!(got, 2, "loom drift: {}", key["detail"]);
        assert!(
            key["detail"]
                .as_str()
                .is_some_and(|detail| detail.starts_with("drift: loom"))
        );
    }
    let mut broken = probes(lane);
    broken.push((
        "build",
        "",
        "error[E0425]: cannot find value `depth` in this scope\n",
        "exit 101\n",
    ));
    let (got, key) = replayed(lane, words, &broken);
    assert_eq!(got, 2, "{} build: {}", lane.name, key["detail"]);
    assert!(
        key["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("error[E0425]"))
    );
}

#[test]
fn the_workspace_lane_decides_each_recorded_case() {
    lane_cases(
        &WORKSPACE,
        &workspace_words(),
        PATH,
        crate::verdict::tests::RAN,
        "kestrike",
    );
}

#[test]
fn the_loom_lane_decides_each_recorded_case() {
    lane_cases(&LOOM, &loom_words(), LOOM_PATH, LOOM_RAN, "kestrike");
}

#[test]
fn each_recorded_stop_is_incomplete_and_an_unsent_sigsegv_a_tool_failure() {
    let cases = [
        ("sent 124\n", 3, "(124)"),
        ("sent 130\n", 3, "(130)"),
        ("signal 9\n", 3, "(137)"),
        ("sent 143\n", 3, "(143)"),
        ("signal 11\n", 2, "signal 11 the judge did not send (139)"),
    ];
    for (status, code, shown) in cases {
        let mut phases = probes(&WORKSPACE);
        phases.push(("build", "", FINISHED, status));
        let (got, key) = replayed(&WORKSPACE, &workspace_words(), &phases);
        let detail = key["detail"].as_str().unwrap_or_default();
        assert_eq!(got, code, "{status:?}: {detail}");
        assert!(detail.contains(shown), "{status:?}: {detail}");
    }
}

#[test]
fn a_test_target_row_is_judged_in_that_targets_binary() {
    let path = "storage::fill_tests::a_fill_holds";
    let ran =
        "     Running src/storage_unit.rs (target/debug/deps/storage_unit-0123456789abcdef)\n";
    let pass = passed("body ran").replace(PATH, path);
    let pass = pass
        .strip_prefix(EMPTY)
        .and_then(|text| text.strip_suffix(EMPTY));
    let mut phases = probes(&WORKSPACE);
    phases.push(("build", "", FINISHED, "exit 0\n"));
    phases.push(("run", pass.expect("one block"), ran, "exit 0\n"));
    let (got, key) = replayed(&WORKSPACE, &unit_words(), &phases);
    assert_eq!(got, 0, "{}", key["detail"]);
    assert!(
        key["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("in storage_unit"))
    );
    assert_eq!(
        key["command"]["phases"][BINDING][2], "metadata",
        "the key names the binding probe"
    );
    let fixture = Fixture::new();
    let dir = fixture.evidence(&WORKSPACE, &unit_words(), &phases);
    let kept = fs::read_to_string(dir.join("cargo-metadata.out")).expect("the probe's output");
    assert_eq!(kept, METADATA);
    let mut probe = phases.clone();
    probe.retain(|(name, ..)| *name != BINDING);
    let (got, key) = replayed(&WORKSPACE, &unit_words(), &probe);
    assert_eq!(got, 2, "a run with no binding probe: {}", key["detail"]);
}

#[test]
fn a_test_target_of_another_package_or_of_two_members_is_refused() {
    let path = "storage::fill_tests::a_fill_holds";
    let ran =
        "     Running src/storage_unit.rs (target/debug/deps/storage_unit-0123456789abcdef)\n";
    let pass = passed("body ran").replace(PATH, path);
    let pass = pass
        .strip_prefix(EMPTY)
        .and_then(|text| text.strip_suffix(EMPTY))
        .expect("one block")
        .to_owned();
    let mut phases = probes(&WORKSPACE);
    phases.push(("build", "", FINISHED, "exit 0\n"));
    phases.push(("run", &pass, ran, "exit 0\n"));
    let (got, key) = replayed(&WORKSPACE, &elsewhere_words(), &phases);
    assert_eq!(got, 2, "{}", key["detail"]);
    assert!(
        key["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("belongs to kestrike, not kestrike-tools")),
        "{}",
        key["detail"]
    );
    let twice = METADATA.replace(
        r#"{"name": "tools", "kind": ["test"]}"#,
        r#"{"name": "storage_unit", "kind": ["test"]}"#,
    );
    let mut shared = phases.clone();
    for phase in &mut shared {
        if phase.0 == BINDING {
            phase.1 = &twice;
        }
    }
    let (got, key) = replayed(&WORKSPACE, &unit_words(), &shared);
    assert_eq!(got, 2, "{}", key["detail"]);
    assert!(
        key["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("2 targets answer")),
        "{}",
        key["detail"]
    );
}

#[test]
fn each_lane_runs_the_contracts_commands() {
    let plan = |lane: &Lane, words: &[String]| {
        let parsed = words::parse(lane.selectors, launched(words, &["--receipt", "r"]));
        (lane.plan)(&parsed.expect("the words parse").selected)
            .expect("a plan")
            .command()
    };
    let path = PATH;
    let workspace = json!({
        "env": {
            "CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG": "line-tables-only",
            "CARGO_PROFILE_DEV_DEBUG": "line-tables-only",
            "CARGO_PROFILE_DEV_OPT_LEVEL": "1",
            "KESTRIKE_REQUIRE_BODY": "1",
        },
        "phases": {
            "cargo-version": ["cargo", "+1.99.0", "--version"],
            "rustc-version": ["rustc", "+1.99.0", "--version"],
            "cargo-metadata": ["cargo", "+1.99.0", "metadata", "--locked", "--no-deps", "--format-version", "1"],
            "build": ["cargo", "+1.99.0", "test", "--locked", "--workspace", "--lib", "--no-run"],
            "run": ["cargo", "+1.99.0", "test", "--locked", "--workspace", "--lib", "--", "--exact", path,
                "--test-threads=1", "--show-output"],
        },
    });
    assert_eq!(plan(&WORKSPACE, &workspace_words()), workspace);
    let unit = plan(&WORKSPACE, &unit_words());
    assert_eq!(
        unit["phases"]["build"],
        json!([
            "cargo",
            "+1.99.0",
            "test",
            "--locked",
            "--workspace",
            "--test",
            "storage_unit",
            "--no-run"
        ])
    );
    let module = "durable_prefix_model";
    let loom = json!({
        "env": {"CARGO_PROFILE_RELEASE_CODEGEN_UNITS": "16", "RUSTFLAGS": "--cfg loom"},
        "phases": {
            "cargo-version": ["cargo", "+1.99.0", "--version"],
            "rustc-version": ["rustc", "+1.99.0", "--version"],
            "loom-tree": ["cargo", "+1.99.0", "tree", "--locked", "-p", "kestrike", "-i", "loom", "--target",
                "all", "--depth", "0"],
            "cargo-metadata": ["cargo", "+1.99.0", "metadata", "--locked", "--no-deps", "--format-version", "1"],
            "build": ["cargo", "+1.99.0", "test", "--locked", "-p", "kestrike", "--lib", "--release", module,
                "--no-run"],
            "run": ["cargo", "+1.99.0", "test", "--locked", "-p", "kestrike", "--lib", "--release", module, "--",
                "--exact", LOOM_PATH, "--show-output"],
        },
    });
    assert_eq!(plan(&LOOM, &loom_words()), loom);
}

fn launched(words: &[String], tail: &[&str]) -> Vec<OsString> {
    let head = ["judge", "verification/judges/workspace-judge"];
    let words = words.iter().map(String::as_str);
    head.into_iter()
        .chain(words)
        .chain(tail.iter().copied())
        .map(OsString::from)
        .collect()
}

fn refused(fixture: &Fixture, lane: &Lane, words: &[String], tail: &[&str], reason: &str) {
    let receipt = fixture.path("refused.json");
    let mut tail = tail.to_vec();
    let shown = receipt.to_str().expect("a UTF-8 path");
    tail.extend(["--receipt", shown]);
    let prepared = prepare(lane, &fixture.root, launched(words, &tail));
    let detail = prepared
        .err()
        .map(|verdict| verdict.detail)
        .unwrap_or_default();
    assert!(detail.contains(reason), "{words:?} {tail:?}: {detail}");
    assert_eq!(fixture.judge(lane, words, &tail), 2, "{words:?} {tail:?}");
    assert!(
        fs::symlink_metadata(&receipt).is_err(),
        "a refusal writes no receipt"
    );
    assert!(fs::symlink_metadata(fixture.path("refused.json.evidence")).is_err());
}

#[test]
fn each_refusal_exits_2_with_no_receipt() {
    let fixture = Fixture::new();
    refused(
        &fixture,
        &WORKSPACE,
        &unknown_words(),
        &[],
        "unknown word --jobs",
    );
    let mut unlike = workspace_words();
    unlike[6] = "index::geometry::tests::another_case".to_owned();
    refused(&fixture, &WORKSPACE, &unlike, &[], "differ from row");
    let mut reordered = workspace_words();
    reordered.swap(1, 3);
    reordered.swap(2, 4);
    refused(&fixture, &WORKSPACE, &reordered, &[], "differ from row");
    refused(
        &fixture,
        &WORKSPACE,
        &with_id("no-such-row", workspace_words()),
        &[],
        "no row no-such-row",
    );
    refused(
        &fixture,
        &WORKSPACE,
        &with_id("twice", workspace_words()),
        &[],
        "2 rows twice",
    );
    let other = with_id("other-launcher", workspace_words());
    refused(
        &fixture,
        &WORKSPACE,
        &other,
        &[],
        "names the judge verification/judges/workspace,",
    );
    refused(
        &fixture,
        &WORKSPACE,
        &loom_words(),
        &[],
        "unknown word --module",
    );
    refused(
        &fixture,
        &LOOM,
        &workspace_words(),
        &[],
        "unknown word --target",
    );
    refused(
        &fixture,
        &WORKSPACE,
        &workspace_words(),
        &["--mutant", "--mutant"],
        "--mutant occurs twice",
    );
    let both = ["--mutant", "--evidence", "/"];
    refused(
        &fixture,
        &WORKSPACE,
        &workspace_words(),
        &both,
        "exclude each other",
    );
}

#[test]
fn a_receipt_path_that_exists_or_lies_in_the_root_is_refused() {
    let fixture = Fixture::new();
    fs::write(fixture.path("refused.json"), "{}").expect("a taken receipt");
    let shown = fixture.path("refused.json");
    let tail = ["--receipt", shown.to_str().expect("a UTF-8 path")];
    let taken = prepare(
        &WORKSPACE,
        &fixture.root,
        launched(&workspace_words(), &tail),
    );
    assert!(
        taken
            .err()
            .is_some_and(|verdict| verdict.detail.ends_with("refused.json exists"))
    );
    assert_eq!(fixture.judge(&WORKSPACE, &workspace_words(), &tail), 2);
    assert_eq!(fs::read_to_string(&shown).expect("the taken receipt"), "{}");
    assert!(fs::symlink_metadata(fixture.path("refused.json.evidence")).is_err());
    let inside = fixture.root.join("receipt.json");
    let tail = ["--receipt", inside.to_str().expect("a UTF-8 path")];
    let prepared = prepare(
        &WORKSPACE,
        &fixture.root,
        launched(&workspace_words(), &tail),
    );
    assert!(
        prepared
            .err()
            .is_some_and(|verdict| verdict.detail.contains("lies in the root"))
    );
    assert_eq!(fixture.judge(&WORKSPACE, &workspace_words(), &tail), 2);
    assert!(fs::symlink_metadata(&inside).is_err());
    fs::create_dir(fixture.path("held.json.evidence")).expect("a taken evidence directory");
    let held = fixture.path("held.json");
    let tail = ["--receipt", held.to_str().expect("a UTF-8 path")];
    let prepared = prepare(
        &WORKSPACE,
        &fixture.root,
        launched(&workspace_words(), &tail),
    );
    assert!(
        prepared
            .err()
            .is_some_and(|verdict| verdict.detail.contains("held.json.evidence"))
    );
    assert_eq!(fixture.judge(&WORKSPACE, &workspace_words(), &tail), 2);
    assert!(fs::symlink_metadata(&held).is_err());
}

#[test]
fn evidence_of_another_row_or_command_is_refused() {
    let fixture = Fixture::new();
    let pass = passed("body ran").replace(PATH, LOOM_PATH);
    let pass = pass
        .strip_prefix(EMPTY)
        .and_then(|text| text.strip_suffix(EMPTY));
    let mut phases = probes(&LOOM);
    phases.push(("build", "", FINISHED, "exit 0\n"));
    phases.push(("run", pass.expect("one block"), LOOM_RAN, "exit 0\n"));
    let dir = fixture.evidence(&LOOM, &loom_words(), &phases);
    let dir_word = dir.to_str().expect("a UTF-8 path");
    let control = fixture.path("control.json");
    let tail = [
        "--evidence",
        dir_word,
        "--receipt",
        control.to_str().expect("a UTF-8 path"),
    ];
    assert_eq!(
        fixture.judge(&LOOM, &loom_words(), &tail),
        0,
        "the unchanged record credits"
    );
    let record = fs::read_to_string(dir.join("record.json")).expect("the record");
    let cases = [
        ("row", record.replace(LOOM_ROW, ROW), "another row"),
        (
            "command",
            record.replace("--release", "--debug"),
            "another command",
        ),
        (
            "repeated",
            record.replacen('{', &format!("{{\"row\":\"{LOOM_ROW}\","), 1),
            "occurs twice",
        ),
    ];
    for (case, text, shown) in cases {
        fs::write(dir.join("record.json"), text).expect("a changed record");
        let receipt = fixture.path(&format!("{case}.json"));
        let tail = [
            "--evidence",
            dir.to_str().expect("a UTF-8 path"),
            "--receipt",
            receipt.to_str().expect("a UTF-8 path"),
        ];
        assert_eq!(fixture.judge(&LOOM, &loom_words(), &tail), 2, "{case}");
        let key = &ledger::json(&receipt).expect("a refused replay writes its receipt")["key"];
        assert_eq!(key["outcome"], "tool-failure", "{case}");
        let detail = key["detail"].as_str().unwrap_or_default();
        assert!(detail.contains(shown), "{case}: {detail}");
    }
}

#[test]
fn a_mutant_applies_only_where_its_old_text_occurs_once() {
    let scratch = fresh();
    fs::write(
        scratch.path().join("lib.rs"),
        "let a = 1;\nlet a = 1;\nlet b = 2;\n",
    )
    .expect("a source");
    let mutant = |old: &str, new: &str| ledger::Mutant {
        path: "lib.rs".to_owned(),
        old: old.to_owned(),
        new: new.to_owned(),
    };
    for (old, new) in [
        ("let a = 1;", "let a = 2;"),
        ("let c", "let d"),
        ("", "x"),
        ("b", "b"),
    ] {
        assert!(
            tree::mutate(scratch.path(), &mutant(old, new)).is_err(),
            "{old:?}"
        );
    }
    let inner = scratch.path().join("inner");
    fs::create_dir(&inner).expect("an inner tree");
    let outside = ledger::Mutant {
        path: "../lib.rs".to_owned(),
        ..mutant("let b = 2;", "let b = 4;")
    };
    assert!(tree::mutate(&inner, &outside).is_err());
    let unchanged = fs::read_to_string(scratch.path().join("lib.rs")).expect("the source");
    assert_eq!(unchanged, "let a = 1;\nlet a = 1;\nlet b = 2;\n");
    tree::mutate(scratch.path(), &mutant("let b = 2;", "let b = 3;"))
        .expect("a mutant that occurs once");
    let mutated = fs::read_to_string(scratch.path().join("lib.rs")).expect("the mutated source");
    assert_eq!(mutated, "let a = 1;\nlet a = 1;\nlet b = 3;\n");
}

#[test]
fn the_judges_digest_covers_every_source_it_builds() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = vec!["Cargo.lock".to_owned(), "Cargo.toml".to_owned()];
    for dir in ["src", "src/bin"] {
        for entry in fs::read_dir(crate_dir.join(dir)).expect("the source directory") {
            let name = entry
                .expect("an entry")
                .file_name()
                .into_string()
                .expect("a UTF-8 name");
            if name.ends_with(".rs") && !name.ends_with("_tests.rs") {
                found.push(format!("{dir}/{name}"));
            }
        }
    }
    found.sort();
    let listed: Vec<&str> = SOURCES.iter().map(|(path, _)| *path).collect();
    assert_eq!(listed, found);
    for (path, bytes) in SOURCES {
        assert_eq!(
            fs::read(crate_dir.join(path)).expect("a source"),
            bytes,
            "{path}"
        );
    }
    assert_eq!(judge_digest().len(), 64);
}
