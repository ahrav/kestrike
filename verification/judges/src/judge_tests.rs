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
        let plan = (lane.plan)(
            &parsed.selected,
            &self.root,
            &crate::judge::CONTRACT,
            &|_| None,
        )
        .expect("a plan");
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
        let ended = json!({"starts": record["starts"]});
        fs::write(dir.join("ended.json"), ended.to_string()).expect("the end record");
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
        judge(lane, &self.root, args, &AtomicI32::new(0), &|key| {
            std::env::var_os(key)
        })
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
    let mut other = probes(lane);
    other[1] = (
        "rustc-version",
        "rustdoc 1.99.0 (b940084d7 2026-09-28)\n",
        "",
        "exit 0\n",
    );
    let (got, key) = replayed(lane, words, &other);
    assert_eq!(
        got, 2,
        "{} another tool's line: {}",
        lane.name, key["detail"]
    );
    assert!(
        key["detail"]
            .as_str()
            .is_some_and(|detail| detail.contains("unparsed rustc-version probe output")),
        "{}",
        key["detail"]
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

fn launched(words: &[String], tail: &[&str]) -> Vec<OsString> {
    let head = ["judge", "verification/judges/workspace-judge"];
    let words = words.iter().map(String::as_str);
    head.into_iter()
        .chain(words)
        .chain(tail.iter().copied())
        .map(OsString::from)
        .collect()
}

#[test]
fn one_search_names_the_file_the_judge_hashes_and_the_phase_starts() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = fresh();
    let (first, second) = (scratch.path().join("first"), scratch.path().join("second"));
    for (dir, text) in [
        (&first, "#!/nonexistent/interpreter\n"),
        (&second, "#!/bin/sh\n"),
    ] {
        fs::create_dir(dir).expect("a tool directory");
        for tool in ["cargo", "rustc"] {
            fs::write(dir.join(tool), text).expect("a stand-in");
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(dir.join(tool), mode).expect("its mode");
        }
    }
    let parsed = words::parse(
        WORKSPACE.selectors,
        launched(&workspace_words(), &["--receipt", "r"]),
    )
    .expect("the words parse");
    let contract = &crate::judge::CONTRACT;
    let plan = (WORKSPACE.plan)(&parsed.selected, scratch.path(), contract, &|_| None);
    let plan = plan.expect("a plan");
    let path = OsString::from(format!("{}:{}", first.display(), second.display()));
    let (starts, located) = found(&plan, Some(&path), true).expect("the tools");
    for tool in ["cargo", "rustc"] {
        assert_eq!(located[tool], first.join(tool), "{tool}");
        let held = tree::sha256(b"#!/nonexistent/interpreter\n");
        assert_eq!(starts[tool], held, "{tool}");
    }
}

fn refused(fixture: &Fixture, lane: &Lane, words: &[String], tail: &[&str], reason: &str) {
    let receipt = fixture.path("refused.json");
    let mut tail = tail.to_vec();
    let shown = receipt.to_str().expect("a UTF-8 path");
    tail.extend(["--receipt", shown]);
    let prepared = prepare(lane, &fixture.root, launched(words, &tail), &|key| {
        std::env::var_os(key)
    });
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
        &|key| std::env::var_os(key),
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
        &|key| std::env::var_os(key),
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
        &|key| std::env::var_os(key),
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

fn shared(dir: &Path) -> bool {
    dir.ancestors().any(|dir| scratch::private(dir).is_err())
}

#[test]
fn a_cargo_configuration_above_the_copy_or_in_the_cargo_home_is_refused() {
    let scratch = fresh();
    if shared(scratch.path()) {
        let detail = unshaped(scratch.path(), &scratch.path().join("home"))
            .expect_err("a Cargo home under a shared TMPDIR")
            .detail;
        assert!(detail.contains("is writable by another user"), "{detail}");
        return;
    }
    let tree = scratch.path().join("a/b/tree");
    fs::create_dir_all(&tree).expect("a tree");
    let home = scratch.path().join("home");
    fs::create_dir(&home).expect("a cargo home");
    unshaped(&tree, &home).expect("no configuration outside the copy");
    fs::create_dir_all(tree.join(".cargo")).expect("the copy's own configuration");
    fs::write(tree.join(".cargo/config.toml"), "[build]\n").expect("a configuration");
    unshaped(&tree, &home).expect("the copy's own configuration is the tree's");
    fs::create_dir_all(scratch.path().join("a/.cargo")).expect("a directory");
    fs::write(scratch.path().join("a/.cargo/config"), "[build]\n").expect("a configuration");
    let detail = unshaped(&tree, &home)
        .expect_err("an ancestor's configuration")
        .detail;
    assert!(
        detail.contains("a/.cargo/config lies outside the copy"),
        "{detail}"
    );
    fs::remove_file(scratch.path().join("a/.cargo/config")).expect("the file goes");
    fs::write(home.join("config.toml"), "[build]\n").expect("a configuration");
    let detail = unshaped(&tree, &home)
        .expect_err("the cargo home's configuration")
        .detail;
    assert!(
        detail.contains("home/config.toml lies outside the copy"),
        "{detail}"
    );
}

#[test]
fn a_tracked_link_is_refused_and_a_mutant_never_passes_through_one() {
    let scratch = fresh();
    let (root, tree) = (scratch.path().join("root"), scratch.path().join("tree"));
    let outside = scratch.path().join("outside");
    for dir in [&root, &tree, &outside] {
        fs::create_dir(dir).expect("a directory");
    }
    fs::write(outside.join("lib.rs"), "let b = 2;\n").expect("a source");
    std::os::unix::fs::symlink(outside.join("lib.rs"), root.join("link.rs")).expect("a link");
    let detail = tree::copy_one(&root, &tree, "link.rs", &|| Ok(1))
        .expect_err("a tracked link")
        .detail;
    assert!(detail.contains("tracked symbolic link"), "{detail}");
    std::os::unix::fs::symlink(&outside, tree.join("dir")).expect("a directory link");
    let mutant = ledger::Mutant {
        path: "dir/lib.rs".to_owned(),
        old: "let b = 2;".to_owned(),
        new: "let b = 3;".to_owned(),
    };
    let detail = tree::mutate(&tree, &mutant)
        .expect_err("a mutant through a link")
        .detail;
    assert!(
        detail.contains("passes through a symbolic link"),
        "{detail}"
    );
    let kept = fs::read_to_string(outside.join("lib.rs")).expect("the outside source");
    assert_eq!(kept, "let b = 2;\n");
}

#[test]
fn a_file_copy_checks_its_bound_between_chunks() {
    let scratch = fresh();
    let (root, tree) = (scratch.path().join("root"), scratch.path().join("tree"));
    fs::create_dir(&root).expect("a root");
    fs::create_dir(&tree).expect("a tree");
    fs::write(root.join("large"), vec![7u8; (3 << 20) + 1]).expect("a large file");
    let calls = std::cell::Cell::new(0);
    let check = || {
        calls.set(calls.get() + 1);
        match calls.get() {
            1 | 2 => Ok(1),
            _ => Err(Verdict::new(
                crate::Outcome::Incomplete,
                "the tree copy reached its deadline (124)",
            )),
        }
    };
    let verdict = tree::copy_one(&root, &tree, "large", &check).expect_err("a copy stopped");
    assert_eq!(
        verdict.outcome,
        crate::Outcome::Incomplete,
        "{}",
        verdict.detail
    );
    assert_eq!(calls.get(), 3);
    let written = fs::metadata(tree.join("large"))
        .expect("the partial copy")
        .len();
    assert_eq!(written, 2 << 20);
}

#[test]
fn a_git_step_stopped_before_its_output_is_incomplete() {
    let scratch = fresh();
    let stop = AtomicI32::new(libc::SIGINT);
    let context = Context {
        dir: scratch.path(),
        grace: 10,
        stop: &stop,
        path: None,
    };
    let verdict = tree::git(&["status"], scratch.path(), &context, 60).expect_err("a stop");
    assert_eq!(
        verdict.outcome,
        crate::Outcome::Incomplete,
        "{}",
        verdict.detail
    );
}

#[test]
fn a_copy_stopped_before_its_record_replays_as_incomplete() {
    let fixture = Fixture::new();
    let stopped = [("git-ls-files", "", "", "sent 130\n")];
    let replay = |words: &[String], dir: &Path, name: &str| {
        let receipt = fixture.path(name);
        let tail = [
            "--evidence",
            dir.to_str().expect("a UTF-8 path"),
            "--receipt",
            receipt.to_str().expect("a UTF-8 path"),
        ];
        let code = fixture.judge(&WORKSPACE, words, &tail);
        let written = ledger::json(&receipt).expect("the receipt");
        (
            code,
            written["key"]["detail"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
    };
    let dir = fixture.evidence(&WORKSPACE, &workspace_words(), &stopped);
    fs::rename(dir.join("record.json"), dir.join("identity.json")).expect("an early record");
    let (code, detail) = replay(&workspace_words(), &dir, "stopped.json");
    assert_eq!(code, 3, "{detail}");
    assert!(detail.contains("(130)"), "{detail}");
    let (code, detail) = replay(&unit_words(), &dir, "other.json");
    assert_eq!(code, 2, "another row's early record: {detail}");
    assert!(detail.contains("another row"), "{detail}");
    let indexed = [
        ("git-init", "", "", "exit 0\n"),
        ("git-add", "", "", "sent 143\n"),
    ];
    let dir = fixture.evidence(&WORKSPACE, &workspace_words(), &indexed);
    let (code, detail) = replay(&workspace_words(), &dir, "indexed.json");
    assert_eq!(code, 3, "a stop of the copy's index: {detail}");
    assert!(detail.contains("(143)"), "{detail}");
    let written = ledger::json(&fixture.path("indexed.json")).expect("the receipt");
    assert_eq!(
        written["key"]["inputs"]["Cargo.toml"],
        tree::sha256(b"[workspace]\n"),
        "the replay keeps the recorded inputs"
    );
}

#[test]
fn a_build_process_killed_by_sigkill_is_incomplete() {
    let mut phases = probes(&WORKSPACE);
    let killed = "error: could not compile `kestrike`\n\nCaused by:\n  process didn't exit \
                  successfully: `/usr/bin/rustc --crate-name kestrike` (signal: 9, SIGKILL: kill)\n";
    phases.push(("build", "", killed, "exit 101\n"));
    let (got, key) = replayed(&WORKSPACE, &workspace_words(), &phases);
    assert_eq!(got, 3, "{}", key["detail"]);
}

#[test]
fn a_tool_is_found_on_absolute_path_entries_alone() {
    let scratch = fresh();
    let bin = scratch.path().join("bin");
    fs::create_dir(&bin).expect("a directory");
    let tool = bin.join("tool");
    fs::write(&tool, "#!/bin/true\n").expect("a tool");
    let path = std::ffi::OsString::from(format!("relative:{}", bin.display()));
    assert!(
        tools::located("tool", Some(&path), true).is_err(),
        "a tool that does not execute"
    );
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(&tool, fs::Permissions::from_mode(0o700)).expect("an executable");
    let found = tools::located("tool", Some(&path), true).expect("the tool");
    assert_eq!(found, tool);
    let digest = tools::digest(&found).expect("the tool's digest");
    assert_eq!(digest, tree::sha256(b"#!/bin/true\n"));
    let relative = std::ffi::OsString::from("relative");
    assert!(tools::located("tool", Some(&relative), true).is_err());
}

#[test]
fn a_mutant_scan_stops_at_its_second_occurrence() {
    let scratch = fresh();
    let text = format!("{}b\n", "a".repeat(16 << 20));
    fs::write(scratch.path().join("lib.rs"), &text).expect("a source");
    let mutant = ledger::Mutant {
        path: "lib.rs".to_owned(),
        old: format!("{}b", "a".repeat(16 << 10)),
        new: "c".to_owned(),
    };
    let began = std::time::Instant::now();
    tree::mutate(scratch.path(), &mutant).expect("a mutant that occurs once");
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "{:?}",
        began.elapsed()
    );
    let overlapping = ledger::Mutant {
        path: "lib.rs".to_owned(),
        old: "aa".to_owned(),
        new: "x".to_owned(),
    };
    let detail = tree::mutate(scratch.path(), &overlapping)
        .expect_err("an old text that occurs twice")
        .detail;
    assert!(detail.contains("twice or more"), "{detail}");
}

#[test]
fn a_tracked_path_in_the_target_directory_is_refused() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir_all(root.join("target/debug")).expect("a root");
    fs::write(root.join("Cargo.toml"), "[workspace]\n").expect("a manifest");
    fs::write(root.join("target/debug/stale"), "x\n").expect("a tracked build file");
    for args in [&["init", "--quiet"][..], &["add", "--force", "--all"]] {
        let ran = std::process::Command::new("git")
            .envs(tree::GIT_ENV)
            .args(args)
            .current_dir(&root)
            .status()
            .expect("git");
        assert!(ran.success(), "git {args:?}");
    }
    let evidence = scratch.path().join("evidence");
    fs::create_dir(&evidence).expect("an evidence directory");
    let stop = AtomicI32::new(0);
    let copier = tree::Copier {
        context: Context {
            dir: &evidence,
            grace: 10,
            stop: &stop,
            path: None,
        },
        scratch: scratch.path(),
        probe: 60,
        until: Instant::now() + Duration::from_secs(600),
    };
    let detail = copier
        .copy(&root)
        .err()
        .map(|verdict| verdict.detail)
        .unwrap_or_default();
    assert!(
        detail.contains("target/debug/stale stands in the build's target"),
        "{detail}"
    );
    assert!(
        evidence.join("git-ls-files.status").is_file(),
        "the step's record"
    );
}

fn copied_inputs(scratch: &Scratch, name: &str, readme: &str) -> BTreeMap<String, String> {
    let root = scratch.path().join(name);
    fs::create_dir_all(root.join("verification")).expect("a root");
    fs::create_dir_all(root.join("scripts")).expect("a scripts directory");
    fs::write(root.join("Cargo.toml"), "[workspace]\n").expect("a manifest");
    fs::write(root.join("scripts/fixture.txt"), readme).expect("a file the lane reads");
    fs::write(root.join("verification/ledger.json"), name).expect("the ledger");
    fs::write(root.join("verification/CLAIM.md"), name).expect("the claim");
    for args in [&["init", "--quiet"][..], &["add", "--force", "--all"]] {
        let ran = std::process::Command::new("git")
            .envs(tree::GIT_ENV)
            .args(args)
            .current_dir(&root)
            .status()
            .expect("git");
        assert!(ran.success(), "git {args:?}");
    }
    let evidence = scratch.path().join(format!("{name}.evidence"));
    fs::create_dir(&evidence).expect("an evidence directory");
    let stop = AtomicI32::new(0);
    let copier = tree::Copier {
        context: Context {
            dir: &evidence,
            grace: 10,
            stop: &stop,
            path: None,
        },
        scratch: &evidence,
        probe: 60,
        until: Instant::now() + Duration::from_secs(600),
    };
    copier.copy(&root).expect("the copy").inputs
}

#[test]
fn a_tracked_file_outside_crates_that_changes_makes_the_inputs_differ() {
    let scratch = fresh();
    let first = copied_inputs(&scratch, "first", "one\n");
    let second = copied_inputs(&scratch, "second", "two\n");
    assert_eq!(first["scripts/fixture.txt"], tree::sha256(b"one\n"));
    assert_ne!(
        first, second,
        "a changed fixture makes a receipt's key stale"
    );
    assert_eq!(first["Cargo.toml"], second["Cargo.toml"]);
    for rewritten in ["verification/ledger.json", "verification/CLAIM.md"] {
        assert!(!first.contains_key(rewritten), "{rewritten}");
    }
    assert_eq!(first.len(), 2, "the manifest and the fixture: {first:?}");
}

const COPY_HELPER: &str = "KESTRIKE_JUDGES_COPY_HELPER";

#[test]
fn copy_helper() {
    let Some(scratch) = std::env::var_os(COPY_HELPER) else {
        return;
    };
    let scratch = PathBuf::from(scratch);
    let evidence = scratch.join("evidence");
    fs::create_dir(&evidence).expect("an evidence directory");
    let stop = AtomicI32::new(0);
    let copier = tree::Copier {
        context: Context {
            dir: &evidence,
            grace: 10,
            stop: &stop,
            path: None,
        },
        scratch: &evidence,
        probe: 60,
        until: Instant::now() + Duration::from_secs(600),
    };
    match copier.copy(&scratch.join("root")) {
        Ok(copied) => println!("helper: copied {} inputs", copied.inputs.len()),
        Err(verdict) => println!("helper: refused: {}", verdict.detail),
    }
}

#[test]
fn a_global_git_configuration_leaves_the_copys_listing_unchanged() {
    let scratch = fresh();
    let root = scratch.path().join("root");
    fs::create_dir(&root).expect("a root");
    fs::write(root.join("Cargo.toml"), "[workspace]\n").expect("a manifest");
    for args in [&["init", "--quiet"][..], &["add", "--force", "--all"]] {
        let ran = std::process::Command::new("git")
            .envs(tree::GIT_ENV)
            .args(args)
            .current_dir(&root)
            .status()
            .expect("git");
        assert!(ran.success(), "git {args:?}");
    }
    let home = scratch.path().join("home");
    fs::create_dir(&home).expect("a home");
    fs::write(home.join(".gitconfig"), "[core\n\tbroken = \n").expect("a broken configuration");
    let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
        .args(["--exact", "judge::tests::copy_helper", "--nocapture"])
        .env(COPY_HELPER, scratch.path())
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", &home)
        .output()
        .expect("the helper");
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(printed.contains("helper: copied 1 inputs"), "{printed}");
}

#[test]
fn a_scratch_base_under_a_directory_another_user_may_write_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = fresh();
    let (root, base) = (scratch.path().join("root"), scratch.path().join("base"));
    for dir in [&root, &base] {
        fs::create_dir_all(dir).expect("a directory");
    }
    let refused = |base: &Path| {
        let detail = scratch::scratch_in(&root, base)
            .err()
            .expect("a refused base")
            .detail;
        assert!(detail.contains("is writable by another user"), "{detail}");
        assert!(
            detail.ends_with("; set TMPDIR to a directory of the grader's own"),
            "{detail}"
        );
    };
    if shared(scratch.path()) {
        refused(&base);
        return;
    }
    let made = scratch::scratch_in(&root, &base).expect("a scratch directory");
    assert!(
        made.path()
            .starts_with(base.canonicalize().expect("the base"))
    );
    drop(made);
    for mode in [0o1777, 0o770, 0o702] {
        let open = base.join(format!("open-{mode:o}"));
        fs::create_dir(&open).expect("a directory");
        fs::set_permissions(&open, fs::Permissions::from_mode(mode)).expect("its mode");
        fs::create_dir(open.join("below")).expect("a directory below");
        refused(&open.join("below"));
    }
    let cargo = base.join(".cargo");
    fs::create_dir(&cargo).expect("a Cargo directory");
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o777)).expect("its mode");
    refused(&base);
    let home = scratch.path().join("home");
    fs::create_dir(&home).expect("a Cargo home");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o775)).expect("its mode");
    let detail = unshaped(&root, &home)
        .expect_err("a Cargo home a group may write")
        .detail;
    assert!(detail.contains("is writable by another user"), "{detail}");
    assert!(
        detail.ends_with("; set CARGO_HOME to a directory of the grader's own"),
        "{detail}"
    );
    let open = base.join("open");
    fs::create_dir(&open).expect("a directory");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o777)).expect("its mode");
    fs::create_dir(open.join("home")).expect("a Cargo home");
    for home in [open.join("home"), open.join("absent")] {
        let detail = unshaped(&root, &home)
            .expect_err("a Cargo home under a directory others may write")
            .detail;
        assert!(
            detail.contains("open is writable by another user"),
            "{detail}"
        );
    }
    fs::remove_dir_all(&cargo).expect("the Cargo directory");
    fs::create_dir(open.join("target")).expect("a link's target");
    std::os::unix::fs::symlink(open.join("target"), &cargo).expect("a linked Cargo directory");
    refused(&base);
    fs::remove_file(&cargo).expect("the link");
    std::os::unix::fs::symlink(open.join("none"), &cargo).expect("a dangling link");
    let detail = scratch::scratch_in(&root, &base)
        .err()
        .expect("a dangling .cargo link")
        .detail;
    assert!(
        detail.contains("is a link that does not resolve: No such file"),
        "{detail}"
    );
    fs::remove_file(&cargo).expect("the link");
    let dangling = base.join("dangling-home");
    std::os::unix::fs::symlink(base.join("none"), &dangling).expect("a dangling link");
    let detail = unshaped(&root, &dangling)
        .expect_err("a dangling Cargo home")
        .detail;
    assert!(
        detail.contains("is a link that does not resolve: No such file"),
        "{detail}"
    );
    let detail = scratch::scratch_in(&root, &root.join("inner"))
        .err()
        .expect("a base that does not exist")
        .detail;
    assert!(detail.contains("the scratch base"), "{detail}");
}
