//! The cases of the arm of the job `long-run`: the fixture of [`super::row`] with that job in the
//! workflow, its `qualified` entry in the inventory, one record of the lane in the catalog, and
//! the lane's own run in the place of the recorded one.
//!
//! The lane's target is the package's integration test, whose two cases are ignored, as the
//! repository's own lane has its own. A rerun that builds another target, or builds over the
//! workspace's packages, ends with no verdict on the mutant. In a rerun that leaves `--ignored`
//! out the second case passes, so the mutant reads as survived.

use std::fs;
use std::path::Path;

use super::json::{Object, Value};
use super::row::{
    CATALOG, Case, Edit, GOOD, OTHER_REVISION, REFUSED, REJECTED, SECOND_TARGET, WORKFLOW,
    differing, edited,
};
use super::runner::{beneath, planted};

/// The row over the lane's record, and the row that selects the record's case by its target.
pub(super) const ROW: &str = "e-a-long-run-holds";
pub(super) const EXACT: &str = "e-selects-an-exact-case-of-the-long-run-lane";
pub(super) const RECORD: &str = "long-run-holds";
/// The row over the lane's record whose expected text is part of a case's id.
pub(super) const WORDED: &str = "e-expects-a-word-of-its-long-run-case-s-id";
/// The value of the stand-ins under which Cargo builds the lane's one target by its package and
/// the test executable holds its cases as ignored ones.
const LANE: &str = "long-run";

/// The changes of the recorded checkout, ahead of its commit.
const CHECKOUT: &[Edit] = &[
    SECOND_TARGET[0],
    (
        "scripts/test-registry.json",
        "\"rows\": [",
        r#""rows": [
    {"cfg": "ordinary", "target": "replay_it", "id": "camp::begins", "class": "search-bound",
      "cause": "a long run; the long-run lane runs it with --ignored"},
    {"cfg": "ordinary", "target": "replay_it", "id": "camp::endures", "class": "search-bound",
      "cause": "a long run; the long-run lane runs it with --ignored"},"#,
    ),
    (
        "scripts/test-inventory.json",
        "\"qualified\": {",
        r#""qualified": {
    "long-run": {"crate": "replay", "target": "replay_it", "ignored": true, "tier": "nightly", "rows": [
      {"id": "begins", "kind": "campaign", "tests": ["camp::begins"], "witnesses": ["^began$"]},
      {"id": "endures", "kind": "campaign", "tests": ["camp::endures"], "witnesses": ["^endured [1-9][0-9]* rounds$"]}]},"#,
    ),
    (
        CATALOG,
        "\"records\": [",
        r#""records": [
    {"id": "long-run-holds", "property": "the property of long-run-holds",
      "transition": "the transition of long-run-holds", "invariant": "the invariant of long-run-holds",
      "job": "long-run", "tests": ["camp::begins", "camp::endures"], "controls": [],
      "reference": "the reference of long-run-holds"},"#,
    ),
    (
        WORKFLOW,
        "\nenv:\n",
        "\nenv:\n  CARGO_BUILD_JOBS: \"3\"\n  RUST_TEST_THREADS: \"5\"\n",
    ),
    (WORKFLOW, "  rust-gate:\n    needs: [workspace,", JOB),
];
/// The job of the workflow, with the gate behind it.
const JOB: &str = "  long-run:
    runs-on: [self-hosted, linux, x64]
    timeout-minutes: 30
    steps:
      - name: Run the lane
        run: bash scripts/rust-lane.sh long-run
      - name: Summary
        if: always()
        run: bash scripts/rust-lane.sh summary long-run
      - name: Credit the lane
        if: always()
        run: bash scripts/tool.sh verify-receipts credit --job long-run --evidence evidence
      - name: Upload the evidence
        if: always()
        uses: actions/upload-artifact@v4
        with:
          if-no-files-found: error
  rust-gate:
    needs: [long-run, workspace,";
/// The source of the lane's target, which the verifier reads the record's cases from.
const SOURCE: (&str, &str) = (
    "crates/replay/tests/replay_it.rs",
    "mod camp {\n    #[test]\n    #[ignore = \"a long run\"]\n    fn begins() {}\n\n    #[test]\n    #[ignore = \"a long run\"]\n    fn endures() {}\n}\n",
);
/// The stand-in of the lane, behind the stand-in of the other lanes: it holds its environment to
/// the values that the workflow states and to Cargo's plain terminal settings, holds the copy to
/// its commit, and leaves the lane's evidence; under `link-home` it then leaves a link in the place of its home directory, and under
/// `kill-long-run` it ends its own shell with SIGKILL in the place of all this.
const SCRIPT: &str = r#"case "${1-}:${ROW_STANDIN-}" in
  long-run:kill-long-run) kill -KILL "$$" ;;
  long-run:*)
    [ "$HOME" = "${PWD%/tree}/home" ] && [ "$EVIDENCE" = "${PWD%/tree}/evidence" ] || exit 1
    [ "${STABLE-}:${NIGHTLY-}" = 1.99.0:nightly-2026-07-27 ] || exit 1
    [ "${CARGO_BUILD_JOBS-}:${RUST_TEST_THREADS-}" = 3:5 ] || exit 1
    [ "${SPDK_VERSION-}:${DPDK_VERSION-}:${SPDK_COMMIT-}:${DPDK_COMMIT-}" = 25.5.1:25.03.0:44b23be7:cf36799c ] || exit 1
    [ "${CARGO_TERM_COLOR-}:${CARGO_TERM_QUIET-}:${CARGO_TERM_VERBOSE-}" = never:false:false ] || exit 1
    [ -z "${GITHUB_STEP_SUMMARY-}$(git status --porcelain)" ] || exit 1
    mkdir -p "$EVIDENCE" && git rev-parse HEAD > "$EVIDENCE/commit.txt" && cp fixture/e/* "$EVIDENCE"/ || exit 1
    if [ "${ROW_STANDIN-}" = link-home ]; then
      rmdir "$HOME" && ln -s "${PWD%/tmp/verify-receipts-row-*/tree}/work" "$HOME" || exit 1
    fi ;;
esac
"#;
/// The list of the target's cases, all of them ignored ones.
const LISTED: &str = "     Running tests/replay_it.rs (target/debug/deps/replay_it-0a1b2c3d4e5f6a7b)\ncamp::begins: test\ncamp::endures: test\n\n2 tests, 0 benchmarks\n";
/// The lane's evidence beside its commit and its receipt.
const EVIDENCE: [(&str, &str); 6] = [
    ("e/list.txt", LISTED),
    ("e/ignored.txt", LISTED),
    (
        "e/run.txt",
        "     Running tests/replay_it.rs (target/debug/deps/replay_it-0a1b2c3d4e5f6a7b)\n\nrunning 2 tests\ntest camp::begins ... began\nok\ntest camp::endures ... endured 9 rounds\nok\n\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n",
    ),
    ("e/exit.txt", "0\n"),
    ("e/pins.txt", "- rustc 1.99.0\n"),
    ("e/report.json", REPORT),
];
/// What the selection's judge prints of that run.
const REPORT: &str = r#"{"baseline": "1111111111111111111111111111111111111111", "cfg": "qualified", "code": 0, "credited": true, "module": "long-run", "policy_gaps": [], "reason": null, "rows": [{"credited": true, "id": "begins", "kind": "campaign", "reasons": []}, {"credited": true, "id": "endures", "kind": "campaign", "reasons": []}], "targets": {"replay_it": {"declared_ignored": 0, "executed": 2, "failed": 0, "filtered": 0, "listed": 2, "observed_ignored": 0, "runnable": 2, "selected": 2}}, "verdict": "credited"}
"#;

/// `holds` says whether the row `id` is one of these cases'.
pub(super) fn holds(id: &str) -> bool {
    [ROW, EXACT, WORDED].contains(&id)
}

/// `laid` changes the checkout under `top`, ahead of its commit, into one that runs the lane.
pub(super) fn laid(top: &Path) {
    edited(top, CHECKOUT);
    let write = |path: &str, text: &str| planted(top, path, Value::String(text.into()));
    let script = "scripts/rust-lane.sh";
    let stands = fs::read_to_string(beneath(top, script, true)).expect("the lane script reads");
    write(script, &(stands + SCRIPT));
    write(SOURCE.0, SOURCE.1);
}

/// `evidence` is the files of the lane's run, below the work directory.
pub(super) fn evidence() -> Object {
    let mut files = Object::new();
    for (path, text) in EVIDENCE {
        files.insert(path, Value::String(text.into()));
    }
    files
}

/// The detail of a credited run.
const CREDITED: &str =
    "long-run-holds: long-run credited at {head}; camp::begins ... ok; camp::endures ... ok";
#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "a row of the long-run lane over a stored run",
        shows: "one interface a lane: the lane's own judge credits a record of the job from a stored run's evidence, with each case's outcome in the detail; exit 0",
        row: ROW, standin: LANE, said: CREDITED, ..GOOD },
    Case { name: "a row of the long-run lane with no stored run",
        shows: "the recipe: the hosted job's two steps, run in a clean copy under the workflow's toolchains and its counts of Cargo's jobs and of test threads, which differ from the workspace arm's; exit 0",
        row: ROW, standin: LANE, stored: false, said: CREDITED, ..GOOD },
    Case { name: "a row of the long-run lane whose target no rerun could start",
        shows: "the live judgment rests on the lane's run alone: what only a rerun needs is asked for a mutant and for no live run; exit 0",
        row: ROW, standin: "dashed-target", said: CREDITED, ..GOOD },
    Case { name: "a row of the long-run lane over a stored run of another commit",
        shows: "one full commit: the commit that the lane recorded is not the head; exit 2",
        revision: Some(OTHER_REVISION),
        row: ROW, standin: LANE, said: "its commit.txt holds \"0123456789abcdef0123456789abcdef01234567\\n\", and the judged commit is {head}", ..REFUSED },
    Case { name: "a stored run of the long-run lane whose case failed",
        shows: "the lane's outcome is the row's: one case with no `ok` outcome is a mismatch under its record; exit 1",
        evidence: FAILED, judged: true,
        row: ROW, standin: LANE, exit: 1, said: "long-run-holds: long-run missing-result", leaves: "mismatch", ..GOOD },
    Case { name: "a lane step of the long-run lane that a signal ends",
        shows: "a stopped run is no verdict: a signal that ended the lane's step is an interruption; exit 3",
        row: ROW, standin: "kill-long-run", stored: false, exit: 3,
        said: "long-run-holds: long-run interrupted: a signal ended the lane's step lane-0", leaves: "incomplete", ..GOOD },
    Case { name: "a lane step of the long-run lane that leaves a link in the place of its home",
        shows: "the recipe: the summary's step runs behind the lane's, under a home that is the copy's own directory or not at all; exit 2",
        row: ROW, standin: "link-home", stored: false,
        said: "the entry home of the scratch copy is no directory of the caller's alone", ..REFUSED },
    Case { name: "a stored run of the long-run lane that the inventory declares under another name",
        shows: "the live judgment rests on the lane's own rule: with no qualified entry of the lane the catalog admits the record over ordinary tests, whose run a receipt of the lane would credit; exit 2",
        committed: UNDECLARED,
        row: ROW, standin: LANE, said: "declares no qualified lane long-run with a crate and a target", ..REFUSED },
    Case { name: "a row of the long-run lane under a configuration that names a lock file",
        shows: "one full commit: the lane resolves from the judged commit's lock file alone; exit 2 ahead of its first step",
        row: ROW, standin: "home-lock", stored: false, said: "names a lock file", ..REFUSED },
    Case { name: "a mutant of a long-run row whose target the judged commit does not hold",
        shows: "the mutant: a rerun that cannot start is refused ahead of the live judgment, which this run would lose to its failed case; exit 2",
        evidence: FAILED, judged: true, mutated: true,
        row: ROW, standin: "dashed-target", said: "the package replay holds no integration test replay_it", ..REFUSED },
    Case { name: "a mutant of a long-run row whose expected text is part of a case's id",
        shows: "the mutant: a selection that no rerun can judge is refused ahead of the live judgment, which this run would lose to its failed case; exit 2",
        evidence: FAILED, judged: true, mutated: true,
        row: WORDED, standin: LANE, said: "is part of the id of the test camp::endures", ..REFUSED },
    Case { name: "a row of the long-run lane that selects an exact case",
        shows: "one interface a lane: the arm judges records alone, so a judge of the lane that selects exact tests is refused; exit 2",
        row: EXACT, standin: LANE, said: "the judge selects exact tests, which the arm of the job long-run does not judge", ..REFUSED },
    Case { name: "a stored run of the long-run lane whose case passed without its witness line",
        shows: "no credit without the lane's own rule: each case is ok and one witness line does not match, so the selection's judge blocks that row and the lane credits no record; exit 2",
        evidence: &[("e/run.txt", "endured 9 rounds\n", "endured 0 rounds\n")], judged: true,
        row: ROW, standin: LANE, said: "selection-refused", ..REFUSED },
    Case { name: "a mutant that no case of the long-run lane's record rejects",
        shows: "the mutant: a changed line under which each case passes survives, with no witness line judged; exit 0",
        mutant: ["AtomicU64::new(0)", "AtomicU64::new(7)"], mutated: true,
        row: ROW, standin: LANE, said: "the mutant survived at {head}; camp::begins ... ok; camp::endures ... ok", ..GOOD },
    Case { name: "a mutant that the long-run lane's case rejects",
        shows: "the mutant: each case of the record is rerun in the lane's one target, built by its package alone and run among the ignored cases, and the second fails with the row's text; exit 1",
        row: ROW, standin: LANE, said: "camp::endures FAILED: the counter moved by 2", ..REJECTED },
];
/// The lane's qualified entry under another name, and the lane's cases as ordinary ones that every
/// run of the package's tests holds.
const UNDECLARED: &[Edit] = &[
    (
        "scripts/test-inventory.json",
        "\"required\": {\n        \"replay\": {\n          \"modules\"",
        "\"required\": {\n        \"replay_it\": {\"modules\": [\"camp\"], \"tests\": [\"camp::begins\", \"camp::endures\"]},\n        \"replay\": {\n          \"modules\"",
    ),
    (
        "scripts/test-inventory.json",
        "\"long-run\": {\"crate\": \"replay\", \"target\": \"replay_it\", \"ignored\": true",
        "\"another\": {\"crate\": \"replay\", \"target\": \"replay_it\", \"ignored\": false",
    ),
    (
        "scripts/test-registry.json",
        "\"id\": \"camp::begins\"",
        "\"id\": \"camp::other\"",
    ),
    (
        "scripts/test-registry.json",
        "\"id\": \"camp::endures\"",
        "\"id\": \"camp::another\"",
    ),
    (
        SOURCE.0,
        "#[ignore = \"a long run\"]\n    fn begins",
        "fn begins",
    ),
    (
        SOURCE.0,
        "#[ignore = \"a long run\"]\n    fn endures",
        "fn endures",
    ),
];
/// The lane's run with its case failed.
const FAILED: &[Edit] = &[
    ("e/run.txt", "rounds\nok\n", "rounds\nFAILED\n"),
    (
        "e/run.txt",
        "test result: ok. 2 passed; 0 failed",
        "test result: FAILED. 1 passed; 1 failed",
    ),
    ("e/exit.txt", "0", "101"),
];

#[test]
fn each_row_of_the_long_run_lane_ends_as_it_states() {
    let differing = differing(CASES);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}
