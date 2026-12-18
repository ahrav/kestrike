//! The cases of the command `row` at the command line: one table over one fixture family. Each
//! case builds a checkout from the recorded credit checkout with one verification ledger and
//! its project files, commits it, writes the recorded evidence of the workspace lane's credited
//! run into an evidence directory, changes that evidence as the case states, and runs the
//! lane's receipt step, the built tool's `credit`, which saves the lane's receipt there. It then
//! runs the built tool's `row` on a row of the ledger. A case states the need it shows or the
//! falsifier it refutes, the run's exit, a part of the detail line or of the refusal, and the
//! receipt the run leaves.
//!
//! The checkout's lane script is a stand-in of the lane's recipe: started as the lane in a
//! clean copy, it holds the copy to its commit, the home directory and the evidence directory
//! to the copy's own, and writes the recorded evidence. A stand-in Cargo on the search path
//! answers the reproducer, and the test executable it names passes or fails each test by the
//! text the mutant's target holds in the copy, so a mutant run is a function of the one line
//! the command changed.
//!
//! A row of the Quint lane builds its checkout over the checkout's own Quint models, the lane's
//! expected outcomes and three records of the catalog as well, so the built tool lists its
//! runner's cases as the tree declares them and a row's control is a case of the tree.
//!
//! Every case holds the run to its one write: the checkout's files, its index and the evidence
//! stand as they stood, the temporary directory holds no scratch copy, the repository lists
//! its one worktree, and the receipts' directory holds the one receipt or nothing, or, where
//! the run refuses that directory, the file that stood there. The
//! repository's Git directory stands outside the checkout, so a place inside it is refused as
//! the Git directory's own. A stand-in Git first on the search path passes each call on to
//! Git, and can send the command a signal while it adds a scratch copy.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use kestrike_tools::python::hexdigest;

use super::json::{self, Object, Value};
use super::pointer::{QUINT_JOB, REAL};
use super::runner::{Seam, beneath, document, git, plant, planted, snapshot};
use super::{CREDIT, CommandLine};
use crate::pre_push_checks::push::BINARY;
use crate::stand_in::executable;

const LEDGER: &str = "verification/e/ledger.json";
const STATEMENT: &str = "verification/e/statements.md";
const TARGET: &str = "crates/replay/src/lib.rs";
/// The recorded row of `credit` whose evidence the fixture's lane run holds.
const RUN: &str = "credit-workspace";
/// The words every judge of the fixture's ledger opens with.
const OPENING: &str = "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json";
/// The mutant of the fixture's rows: the one line of the target that the stand-in test
/// executable reads, and the line that fails the first row's test with the row's text.
const OLD: &str = "fetch_add(1, Ordering::Relaxed)";
const NEW: &str = "fetch_add(2, Ordering::Relaxed)";
const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
/// The `env` block of the fixture's workflow: the lane's pins that are values, and a place of
/// the workflow's own host.
const PINS: &str = "env:\n  STABLE: \"1.99.0\"\n  NIGHTLY: \"nightly-2026-07-27\"\n  SPDK_COMMIT: 44b23be7\n  SPDK_VERSION: \"25.5.1\"\n  DPDK_COMMIT: cf36799c\n  DPDK_VERSION: \"25.03.0\"\n  SPDK_PKG_CONFIG_PATH: /opt/spdk/lib/pkgconfig\n";
/// What the caller's environment holds beside the fixture's own under a value of
/// `ROW_STANDIN`: under `caller-pins` a toolchain and a version of the native install that the
/// workflow does not state, and a place of the caller's host; under `startup-file` the
/// start-up file of a shell, [`STARTUP`], under both names by which a shell is given one;
/// under `lock-path` the path of a lock file outside every scratch copy.
const CALLER: [(&str, &str, &str); 6] = [
    ("caller-pins", "STABLE", "0.0.0"),
    ("caller-pins", "SPDK_VERSION", "0.0.0"),
    ("caller-pins", "SPDK_PKG_CONFIG_PATH", "/caller/pkgconfig"),
    ("startup-file", "BASH_ENV", "{work}/startup.sh"),
    ("startup-file", "ENV", "{work}/startup.sh"),
    (
        "lock-path",
        "CARGO_RESOLVER_LOCKFILE_PATH",
        "{work}/Cargo.lock",
    ),
];
/// The start-up file of the caller's shell: a shell that runs it leaves a file in the
/// receipts' directory and exports the caller's step summary, which no child of the command
/// may hold.
const STARTUP: &str =
    ": > '{out}/a-child-ran-the-start-up-file'\nexport GITHUB_STEP_SUMMARY='{work}/summary.md'\n";

/// `row` is one row of the fixture's ledger: its id, the words of its judge behind the ledger's
/// path, its strength, its assumptions as a JSON array, and its mutant's old and new text.
fn row(id: &str, judge: &str, strength: &str, assumptions: &str, mutant: [&str; 2]) -> String {
    let [old, new] = mutant;
    format!(
        r#"{{"id": "{id}", "status": "open", "judge": "{OPENING} {judge}", "strength": "{strength}",
  "assumptions": {assumptions}, "statement": {{"path": "{STATEMENT}", "text": "unit one holds"}},
  "witness": {{"check": "the test's line", "expect": "unit::one ... ok"}},
  "mutant": {{"path": "{TARGET}", "old": "{old}", "new": "{new}",
    "expect": "the counter moved by 2"}}}}"#
    )
}

const ONE: &str = "e-unit-one-holds";
const TWO: &str = "e-unit-two-holds";
const UNITS: &str = "e-units-pass";
const GUEST: &str = "e-guest-binds";
const OTHER_JOB: &str = "e-ledger-one";
const ASSUMES: &str = "e-assumes-the-interpreter";
const ASSUMES_NONE: &str = "e-assumes-no-record";
const ASSUMES_PROVED: &str = "e-assumes-while-proved";
const ASSUMES_TEXT: &str = "e-assumes-in-a-text";
const ASSUMES_ENTRIES: &str = "e-assumes-an-id-of-two-entries";
const NO_PROJECT: &str = "e-names-a-project-no-commit-holds";
const NO_MUTANT: &str = "e-holds-no-mutant";
const NAMED: &str = "e-names-its-project";
const UNFROZEN: &str = "e-names-an-unfrozen-project";
const UNTRACKED: &str = "e-states-an-untracked-file";
const OTHER_ARM: &str = "e-names-a-lane-with-no-arm";
const FORMLESS: &str = "e-holds-a-judge-of-no-form";
const SLASHED: &str = "e-names-a-directory-of-its-target-s-name";
const EXPECT_CONTROL: &str = "e-expects-a-control-character";
const EXPECT_PLACE: &str = "e-expects-a-place-in-the-copy";
const EXPECT_ID: &str = "e-expects-its-test-s-id";
const EXPECT_SPACED: &str = "e-expects-a-text-that-opens-with-a-space";
const EXPECT_REPLACED: &str = "e-expects-the-replacement-character";
const OF_BINARY: &str = "e-selects-tests-of-a-binary";
const OF_OTHER: &str = "e-selects-a-test-that-another-target-passes";
/// The rows of the Quint lane: three over the binder's record of the checkout's own catalog,
/// whose mutant is the replacement of one control of that record, a line that no control of
/// the record declares, and the first with another expected text; one over the coverage
/// record, whose mutant is a replacement that two controls of that record declare; one over
/// the handshake's record of what its model reaches, whose mutant is the replacement of that
/// record's one control; and one that selects exact tests.
const MODEL_ROW: &str = "e-release-restores-the-network";
const MODEL_MISSING: &str = "e-names-a-line-no-control-declares";
const MODEL_EXPECTS: &str = "e-expects-another-violation";
const MODEL_DOUBLED: &str = "e-names-a-line-two-controls-declare";
const MODEL_REACH: &str = "e-the-handshake-reaches-a-reboot";
const MODEL_EXACT: &str = "e-selects-exact-tests-of-the-quint-lane";
/// The rows whose checkout holds the checkout's own Quint models and records, by [`modelled`].
const MODELLED: [&str; 5] = [
    MODEL_ROW,
    MODEL_MISSING,
    MODEL_EXPECTS,
    MODEL_DOUBLED,
    MODEL_REACH,
];
const BINDER: &str = "binder-unlink-only-after-restores-model";
const COVERAGE: &str = "coverage-fence-and-acknowledgment-model";
const HANDSHAKE: &str = "q1-handshake-reachable-actions-and-outcomes";
const CATALOG: &str = "verification/obligations.json";
/// The project file the rows of the Quint lane name, which freezes the models' directory.
const MODELS: &str = "verification/models.yaml";
/// The replacement of the binder's control `binder-mutant-release-skips-network`, and a
/// replacement that a control of another record of the binder's model declares.
const SKIPS_NETWORK: [&str; 2] = [
    "else if (st.requests.nth(a).contains(1)) 34 else 35",
    "else 35",
];
const ROLLBACK: [&str; 2] = [
    "else if (st.moved.nth(a).contains(1)) 48 else 49",
    "else 49",
];
/// The replacement that the coverage record's controls `coverage-mutant-fence-on-read` and
/// `coverage-mutant-fence-on-read-order` both declare.
const READ_ADOPTS: [&str; 2] = ["val readAdopts = false", "val readAdopts = true"];
/// The replacement of the handshake record's one control, `mutant-step-drops-reboot`, whose
/// declared outcome is a check that passes: with no reboot among the model's steps the search
/// ends with the reboot's witness unreached.
const DROPS_REBOOT: [&str; 2] = [
    "          reboot(peer), reopen(peer) },",
    "          reopen(peer) },",
];
/// A statement file that the checkout holds behind its commit, in no commit.
const LATER: &str = "verification/e/later.md";
const ASSUMED: &str = r#"["one caller", "verification/obligations.json, record ledger-one"]"#;
const UNRESOLVED: &str = r#"["verification/obligations.json, record no-such-record"]"#;
/// An assumption whose id holds the mark that parts a detail's entries, behind which it spells
/// an entry of a test.
const TWO_ENTRIES: &str =
    r#"["verification/obligations.json, record ledger-one; unit::two ... ok"]"#;
/// The project files: the one beside the ledger, whose item names the mutant's target alone;
/// one a judge names, whose item is a directory above the target; one that covers the
/// ledger's directory and no file of the crate; one whose item is a directory of the
/// target's own name, which freezes no file of that name; and the one the rows of the Quint
/// lane name, which freezes the models' directory.
const PROJECTS: [(&str, &str); 5] = [
    (
        "verification/e/project.yaml",
        "frozen_paths:\n  - crates/replay/src/lib.rs\n",
    ),
    (
        "verification/named.yaml",
        "frozen_paths:\n  - crates/replay/\n",
    ),
    (
        "verification/unfrozen.yaml",
        "frozen_paths:\n  - verification/e/\n",
    ),
    (
        "verification/slashed.yaml",
        "frozen_paths:\n  - crates/replay/src/lib.rs/\n",
    ),
    (MODELS, "frozen_paths:\n  - quint/\n"),
];

/// `model_row` is a row of the Quint lane over `record`: its judge names the project file that
/// freezes the models, its mutant is the replacement `mutant` in the file `model`, and
/// `expect` is the text it expects of the line by which the lane rejects the mutant.
fn model_row(id: &str, record: &str, model: &str, mutant: [&str; 2], expect: &str) -> String {
    let judge = format!("--project {MODELS} --row {id} --job quint --record {record}");
    let target = format!(r#""path": "{TARGET}""#);
    let expected = r#""expect": "the counter moved by 2""#;
    row(id, &judge, "exhaustive-within-bounds", "[]", mutant)
        .replace(&target, &format!(r#""path": "{model}""#))
        .replace(expected, &format!(r#""expect": "{expect}""#))
}

/// `ledger` is the fixture's ledger with `mutant` as each row's old and new text: two rows on
/// records of the workspace lane, two on exact tests of the library target, one on a record of
/// another job, three that assume a record, one whose assumptions are a text and one that
/// assumes an id of two entries, one whose
/// mutant holds no expected text, two whose judge names its project file and one that names a
/// project file no commit holds, one whose statement file no commit holds, one of a lane no
/// arm serves, one whose judge holds a word that is none of the form, one whose project file
/// names a directory of the target's name, and five whose mutant expects a text that no
/// rejection may rest on: one with a control character, one that the copy's own path completes,
/// one that is part of its test's id, one that opens with a space and one with the
/// replacement character; one that selects a test of the package's binary; and one that
/// selects, in the package's integration test, a test that its library alone holds. Behind
/// them stand the rows of the Quint lane, each with its own mutant.
fn ledger(mutant: [&str; 2]) -> String {
    let record = |id: &str, record: &str| format!("--row {id} --job workspace --record {record}");
    let tests = |id: &str, tests: &str| {
        format!("--row {id} --job workspace --package replay --target lib {tests}")
    };
    let project = |id: &str, file: &str| format!("--project {file} {}", record(id, "unit-one"));
    let within = "exhaustive-within-bounds";
    let plain = |id: &str, judge: String| row(id, &judge, within, "[]", mutant);
    let assumes = |id: &str, strength: &str, assumed: &str| {
        row(id, &record(id, "unit-one"), strength, assumed, mutant)
    };
    let expects = |id: &str, expect: &str| {
        let own = r#""expect": "the counter moved by 2""#;
        plain(id, record(id, "unit-one")).replace(own, &format!(r#""expect": "{expect}""#))
    };
    let rows = [
        plain(ONE, record(ONE, "unit-one")),
        plain(TWO, record(TWO, "unit-two")),
        plain(UNITS, tests(UNITS, "--test unit::two --test unit::one")),
        plain(GUEST, tests(GUEST, "--test unit::one --test guest::binds")),
        plain(OTHER_JOB, record(OTHER_JOB, "ledger-one")),
        assumes(ASSUMES, "sampled", ASSUMED),
        assumes(ASSUMES_NONE, "sampled", UNRESOLVED),
        assumes(ASSUMES_PROVED, "proved", ASSUMED),
        assumes(ASSUMES_TEXT, "sampled", r#""one caller""#),
        assumes(ASSUMES_ENTRIES, "sampled", TWO_ENTRIES),
        plain(NO_PROJECT, project(NO_PROJECT, "verification/none.yaml")),
        plain(NO_MUTANT, record(NO_MUTANT, "unit-one"))
            .replace(r#""expect": "the counter moved by 2""#, r#""expect": """#),
        plain(SLASHED, project(SLASHED, PROJECTS[3].0)),
        expects(EXPECT_CONTROL, r"moved\u0000by"),
        expects(EXPECT_PLACE, "moved by 2 in /"),
        expects(EXPECT_ID, "unit::one"),
        expects(EXPECT_SPACED, " moved by 2"),
        expects(EXPECT_REPLACED, r"moved\ufffdby 2"),
        plain(OF_BINARY, tests(OF_BINARY, "--test unit::one"))
            .replace("--target lib", "--target replay-tool"),
        plain(NAMED, project(NAMED, PROJECTS[1].0)),
        plain(UNFROZEN, project(UNFROZEN, PROJECTS[2].0)),
        plain(UNTRACKED, record(UNTRACKED, "unit-one")).replace(STATEMENT, LATER),
        plain(OTHER_ARM, record(OTHER_ARM, "unit-one")).replace("--job workspace", "--job loom"),
        plain(FORMLESS, record(FORMLESS, "unit-one;id")),
        plain(OF_OTHER, tests(OF_OTHER, "--test unit::one"))
            .replace("--target lib", "--target replay_it"),
        model_row(
            MODEL_ROW,
            BINDER,
            "quint/binder.qnt",
            SKIPS_NETWORK,
            "violation UnlinkOnlyAfterRestores",
        ),
        model_row(
            MODEL_MISSING,
            BINDER,
            "quint/binder.qnt",
            ROLLBACK,
            "violation UnlinkOnlyAfterRestores",
        ),
        model_row(
            MODEL_EXPECTS,
            BINDER,
            "quint/binder.qnt",
            SKIPS_NETWORK,
            "violation RollbackOnlyMoved",
        ),
        model_row(
            MODEL_DOUBLED,
            COVERAGE,
            "quint/coverage.qnt",
            READ_ADOPTS,
            "violation FencedCoverageComplete",
        ),
        model_row(
            MODEL_REACH,
            HANDSHAKE,
            "quint/session.qnt",
            DROPS_REBOOT,
            "ok unreached",
        ),
        plain(MODEL_EXACT, tests(MODEL_EXACT, "--test unit::one"))
            .replace("--job workspace", "--job quint"),
    ];
    format!(r#"{{"schema": 1, "rows": [{}]}}"#, rows.join(",\n"))
}

/// The stand-in of the lane's recipe, behind the declarations the verifier reads from the lane
/// script. Started as the lane, it requires a clean worktree in a directory `tree` of a scratch
/// copy under the case's temporary directory, the home directory, the evidence directory and
/// a temporary directory of its own beside it, the home and the temporary directory open to
/// their owner alone, the workflow's count of Cargo's jobs and of
/// test threads and no step summary, and writes the recorded evidence; with `ROW_STANDIN=caller-pins` it requires each
/// pin of the fixture's workflow as the workflow states it, where a pin of another value leaves
/// a file in the receipts' directory that names the pin and the value, and the caller's place
/// of the native install; a lane that holds the path of a lock file in its environment leaves
/// a file in the receipts' directory that says so; with `ROW_STANDIN=interrupt` it sends
/// SIGTERM to the command that started the lane's step, the parent of the `timeout` that runs
/// this script, and waits to be stopped; with `ROW_STANDIN=trace` it leaves a file in the
/// receipts' directory, so a case that holds that directory to its one receipt shows that the
/// lane did not run; with `ROW_STANDIN=move-head` it adds an empty commit to the checkout the
/// command judges, which changes no file and no index entry, and writes the evidence; with
/// `ROW_STANDIN=move-copy-head` it adds such a commit to the scratch copy it runs in, and with
/// `ROW_STANDIN=edit-copy` it adds a line to the lane's script of that copy, a tracked file
/// that no receipt binds: a registry edited there is refused by the credit path already,
/// whose receipt binds the registries, so the case of the copy's tracked files edits the script.
const LANE: &str = r#"
case "${1-}:${ROW_STANDIN-}" in
  workspace:trace) : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-ran" ;;
  workspace:interrupt)
    read -r _ _ _ judge _ < "/proc/$PPID/stat"
    kill -TERM "$judge"
    sleep 600 ;;
  workspace:*)
    [ "$HOME" = "${PWD%/tree}/home" ] && [ "$EVIDENCE" = "${PWD%/tree}/evidence" ] || exit 1
    [ "$TMPDIR" = "${PWD%/tree}/tmp" ] && [ -d "$TMPDIR" ] || exit 1
    [ "$(stat -c %a "$HOME")" = 700 ] && [ "$(stat -c %a "$TMPDIR")" = 700 ] || exit 1
    case "$PWD" in */tmp/verify-receipts-row-*/tree) ;; *) exit 1 ;; esac
    [ "${CARGO_BUILD_JOBS-}" = 2 ] && [ "${RUST_TEST_THREADS-}" = 4 ] || exit 1
    if [ "${ROW_STANDIN-}" = caller-pins ]; then
      for pin in STABLE=1.99.0 NIGHTLY=nightly-2026-07-27 SPDK_VERSION=25.5.1 DPDK_VERSION=25.03.0 \
        SPDK_COMMIT=44b23be7 DPDK_COMMIT=cf36799c; do
        eval "held=\${${pin%%=*}-}"
        [ "$held" = "${pin#*=}" ] && continue
        : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-held-${pin%%=*}-as-$held"
        exit 1
      done
      [ "${SPDK_PKG_CONFIG_PATH-}" = /caller/pkgconfig ] || exit 1
    fi
    [ -z "${GITHUB_STEP_SUMMARY-}" ] || exit 1
    [ -z "${CARGO_RESOLVER_LOCKFILE_PATH-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-held-the-path-of-a-lock-file"
    [ -z "$(git status --porcelain)" ] || exit 1
    mkdir -p "$EVIDENCE" && cp fixture/e/* "$EVIDENCE"/
    if [ "${ROW_STANDIN-}" = move-head ]; then
      git -C "${PWD%/tmp/verify-receipts-row-*/tree}/checkout" -c user.name=lane -c user.email=lane@example.invalid \
        commit -q --allow-empty -m "a commit behind the run's start" || exit 1
    fi
    if [ "${ROW_STANDIN-}" = move-copy-head ]; then
      git -c user.name=lane -c user.email=lane@example.invalid \
        commit -q --allow-empty -m "a commit in the scratch copy" || exit 1
    fi
    if [ "${ROW_STANDIN-}" = edit-copy ]; then
      printf '# a line behind the judged commit\n' >> scripts/rust-lane.sh || exit 1
    fi ;;
esac
"#;

/// The stand-in Git: Git itself, behind a SIGTERM to the command that starts it where
/// `ROW_STANDIN=interrupt-copy` and the call adds a worktree, or `ROW_STANDIN=interrupt-removal`
/// and the call removes one; with `ROW_STANDIN=spoil-copy` it leaves a file in the worktree it
/// added.
const GIT: &str = r#"#!/bin/sh
git=$(PATH=/usr/bin:/bin command -v git)
case "${ROW_STANDIN-}: $* " in
  interrupt-copy:*" worktree add "*) kill -TERM "$PPID" ;;
  interrupt-removal:*" worktree remove "*) kill -TERM "$PPID" ;;
  spoil-copy:*" worktree add "*)
    "$git" "$@" || exit
    eval "place=\${$(($# - 1))}"
    : > "$place/stray.txt"
    exit 0 ;;
esac
exec "$git" "$@"
"#;

/// The stand-in Cargo: its version, the one package of the working directory's tree with its
/// three targets (a library, a binary and an integration test), and a
/// build that requires the build directory beside that tree, fails where the target's line
/// holds the step 7, and else puts the stand-in test executable there; with
/// `ROW_STANDIN=trace` a build leaves a file in the receipts' directory, so a case that holds
/// that directory to its one receipt shows that no rerun was built. Started in a scratch copy
/// with the name of a shell's start-up file or the path of a lock file in its environment, it
/// leaves a file in the receipts' directory that says which.
const CARGO: &str = r#"#!/bin/sh
case "$PWD" in
  */tmp/verify-receipts-row-*/tree)
    [ -z "${BASH_ENV-}${ENV-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-held-a-start-up-file"
    [ -z "${CARGO_RESOLVER_LOCKFILE_PATH-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-held-the-path-of-a-lock-file" ;;
esac
case "$1" in
  -V) echo "cargo 1.99.0 (stand-in)" ;;
  metadata)
    printf '{"packages": [{"name": "replay", "version": "0.0.0", "manifest_path": "%s/crates/replay/Cargo.toml", "source": null, "targets": [{"kind": ["lib"], "name": "replay"}, {"kind": ["bin"], "name": "replay-tool"}, {"kind": ["test"], "name": "replay_it"}]}]}\n' "$PWD" ;;
  test)
    [ "${ROW_STANDIN-}" != trace ] || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/a-rerun-built"
    [ "${CARGO_TARGET_DIR-}" = "${PWD%/tree}/target" ] || exit 9
    if grep -q 'fetch_add(7, Ordering::Relaxed)' crates/replay/src/lib.rs; then
      echo 'error: could not compile `replay` (lib test)' >&2
      exit 101
    fi
    mkdir -p "$CARGO_TARGET_DIR/debug/deps"
    cp "${0%/*}/replay-tests" "$CARGO_TARGET_DIR/debug/deps/replay-0a1b2c3d4e5f6a7b"
    printf '{"reason": "compiler-artifact", "target": {"kind": ["lib"], "name": "replay"}, "profile": {"test": true}, "executable": "%s/debug/deps/replay-0a1b2c3d4e5f6a7b"}\n' "$CARGO_TARGET_DIR" ;;
esac
"#;

/// The stand-in test executable, started in the package's directory. It lists the one test it
/// is asked for, and passes or fails that test by the step the target's line holds: 1, the
/// commit's own, passes; 2 fails the first unit's test with the row's text; 3 fails it with
/// another text, the row's text standing in a line the harness prints around a failure; 4
/// fails the second unit's test with another text and the first with the row's text beside
/// the target's absolute path; 5 sends SIGTERM to the reproducer and waits; 6 fails the first
/// unit's test with the row's text and leaves a file in the tree; 8 fails it with the row's
/// text beside a path outside the copy; 9 fails it with a tab in the row's line; 10 fails
/// every test with the row's text; 11 fails the first unit's test with the row's text behind
/// more output than the command reads of one stream; 12 fails it with the row's text behind
/// an empty commit that it adds to the copy. At 13 and 14 it is a harness of the target's own
/// that runs a second test beside the one it is asked for: at 13 the first unit's test passes
/// and the other fails with the row's text, and at 14 the first unit's test fails with the
/// row's text and the other passes. The stand-in Cargo keeps 7.
const TESTS: &str = r#"#!/bin/sh
for id; do :; done
if [ "$1" = --list ]; then
  case " $* " in
    *" --ignored "*) printf '\n0 tests, 0 benchmarks\n' ;;
    *) printf '%s: test\n\n1 test, 0 benchmarks\n' "$id" ;;
  esac
  exit 0
fi
id=$2
failed() {
  printf '\nrunning 1 test\ntest %s ... FAILED\n\nfailures:\n\n---- %s stdout ----\n\n' "$id" "$id"
  printf "thread '%s' (1) panicked at %s/src/lib.rs:6:5:\n%s\n" "$id" "$PWD" "$1"
  printf 'note: run with %s\n\n\n' "${2-\`RUST_BACKTRACE=1\` environment variable to display a backtrace}"
  printf 'failures:\n    %s\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n' "$id"
  exit 101
}
harness() {
  printf '\nrunning 2 tests\ntest %s ... ok\ntest %s ... FAILED\n\nfailures:\n\n---- %s stdout ----\n\n' "$1" "$2" "$2"
  printf "thread '%s' (1) panicked at %s/src/lib.rs:6:5:\nthe counter moved by 2\n" "$2" "$PWD"
  printf 'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n\n'
  printf 'failures:\n    %s\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n\n' "$2"
  exit 101
}
step=$(sed -n 's/.*fetch_add(\([0-9]*\), Ordering::Relaxed).*/\1/p' src/lib.rs)
case "$step:$id" in
  2:unit::one) failed "the counter moved by 2, the statement has 1" ;;
  3:unit::one) failed "$id saw another step" "the counter moved by 2" ;;
  4:unit::two) failed "$id saw another step" ;;
  4:unit::one) failed "the counter moved by 2 in $PWD/src/lib.rs" ;;
  5:*) kill -TERM "$PPID"; sleep 600 ;;
  6:unit::one) : > ../../stray.txt; failed "the counter moved by 2" ;;
  8:unit::one) failed "the counter moved by 2 in /outside/the/copy.rs" ;;
  9:unit::one) failed "$(printf 'the counter moved by 2\tat step 9')" ;;
  10:*) failed "the counter moved by 2" ;;
  11:unit::one) head -c 17000000 /dev/zero | tr '\0' 'x'; failed "the counter moved by 2" ;;
  12:unit::one)
    git -c user.name=test -c user.email=test@example.invalid \
      commit -q --allow-empty -m "a commit during the rerun" || exit 9
    failed "the counter moved by 2" ;;
  13:unit::one) harness "$id" unit::other ;;
  14:unit::one) harness unit::other "$id" ;;
esac
printf '\nrunning 1 test\ntest %s ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n' "$id"
"#;

fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    match value {
        Value::Object(members) => members.get(name).unwrap_or(&Value::Null),
        _ => &Value::Null,
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.to_str().unwrap_or_default().to_owned(),
        other => json::line(other),
    }
}

/// The member `name` of the recorded credit document.
fn recorded(name: &str) -> Value {
    member(&document(CREDIT), name).clone()
}

/// One change of a file of the checkout, ahead of its commit, or of the lane's evidence, ahead
/// of its receipt step: the file with its second text in the place of its first, which stands
/// once.
type Edit = (&'static str, &'static str, &'static str);

/// `edited` makes each of `edits` below `root`. It reads an edited file through [`beneath`] and
/// writes it through [`planted`], so a link that the recorded checkout or the recorded evidence
/// holds at an edited path, or above it, leads no edit out of the scratch directory.
fn edited(root: &Path, edits: &[Edit]) {
    for (path, old, new) in edits {
        let file = beneath(root, path, true);
        let before = fs::read_to_string(file).expect("an edited file reads");
        assert_eq!(before.matches(old).count(), 1, "{path} holds {old:?} once");
        let after = before.replace(old, new);
        planted(root, path, Value::String(after.as_str().into()));
    }
}

/// One row of the table.
#[derive(Clone, Copy)]
struct Case {
    name: &'static str,
    /// The need the case shows or the falsifier it refutes.
    shows: &'static str,
    /// Changes of the checkout ahead of its one commit.
    committed: &'static [Edit],
    /// A change of a tracked file that the working tree holds behind the commit.
    change: &'static [Edit],
    /// Changes of the lane's evidence ahead of the lane's receipt step.
    evidence: &'static [Edit],
    /// Whether the fixture judges the selection again behind those changes, as the lane judges
    /// the suite's output: its report then states what the changed output holds.
    judged: bool,
    /// The revision the lane's receipt step is given, and `None` for the checkout's head.
    revision: Option<&'static str>,
    /// Whether `EVIDENCE` names the evidence directory; without it the command runs the lane.
    stored: bool,
    /// The variable `ROW_STANDIN` of the run, which the stand-ins of the lane and of Git read,
    /// where not empty; `empty-evidence` sets no such variable and an empty `EVIDENCE`. Six
    /// values change the fixture ahead of the run: `shared-tmp` lets every user write the
    /// temporary directory, `shared-receipts` the receipts' directory, `replace` puts the
    /// ledger's blob in the statement's place by a
    /// replace ref, `assume-unchanged` marks the statement file in the index,
    /// `quint-results` writes a `results.json` into the evidence, as a runner of the Quint
    /// lane leaves one at its end, and `quint-stopped` the exit of such a runner that a
    /// deadline stopped, with no results. A value that
    /// [`CALLER`] lists adds its variables to the run's environment.
    standin: &'static str,
    /// The row the command names.
    row: &'static str,
    /// The words behind `row` where they are not the row's own judge, with `{judge}` for it.
    words: &'static [&'static str],
    /// The old and the new text of each row's mutant, and whether the run is asked for it.
    mutant: [&'static str; 2],
    mutated: bool,
    /// The receipt's place: `{out}`, `{top}`, `{git}` and `{work}` name the receipts'
    /// directory, the checkout, its repository's Git directory and the directory that holds
    /// the evidence directory `e`.
    receipt: &'static str,
    exit: u8,
    /// A part of the detail line, or of the crash where the run refuses its request; `{head}`
    /// names the checkout's head.
    said: &'static str,
    /// The outcome of the receipt the run leaves, and empty for a run that leaves none.
    leaves: &'static str,
}

/// What a run of the tool left: its exit status, its report, its standard error, the checkout's
/// head, and the text of the receipt where one stands at the case's place.
#[derive(Debug)]
struct Ran {
    code: u8,
    stdout: String,
    stderr: String,
    head: String,
    receipt: Option<String>,
}

fn tool(top: &Path, words: &[&str]) -> std::process::Output {
    let mut tool = Command::new(BINARY);
    tool.arg(top).args(words).current_dir(top).env_clear();
    tool.env("PATH", "/usr/bin:/bin").stdin(Stdio::null());
    tool.output().expect("the tool starts")
}

/// `judge_of` is the words of the judge of the row `id` of the fixture's ledger behind the
/// tool's name: `row` and its options.
fn judge_of(id: &str) -> Vec<String> {
    let ledger = json::parse(&ledger([OLD, NEW])).expect("the fixture's ledger is JSON");
    let Value::Array(rows) = member(&ledger, "rows") else {
        panic!("the fixture's ledger holds rows");
    };
    let row = rows.iter().find(|row| text(member(row, "id")) == id);
    let judge = text(member(row.expect("the fixture holds the row"), "judge"));
    judge.split(' ').skip(2).map(str::to_owned).collect()
}

/// `fixture` writes the case's checkout under `top` and commits it, in a repository whose Git
/// directory is `git`, by [`built`] over the recorded credit checkout and the recorded evidence
/// of the lane's run. It returns the commit and the recorded evidence.
fn fixture(case: &Case, top: &Path, git_directory: &Path) -> (String, Value) {
    let (Value::Object(checkout), Value::Array(rows)) = (recorded("checkout"), recorded("rows"))
    else {
        panic!("the recorded file holds its checkout and its rows");
    };
    let lane = rows.iter().find(|row| text(member(row, "name")) == RUN);
    let evidence = member(lane.expect("the recorded run"), "work").clone();
    let Value::Object(files) = &evidence else {
        panic!("the recorded run holds its evidence");
    };
    let head = built(case, top, git_directory, &checkout, files);
    (head, evidence)
}

/// `modelled` adds to the checkout under `top` what a row of the Quint lane reads of the
/// checkout's own tree: the Quint models, the lane's expected outcomes, and the binder's, the
/// coverage and the handshake record of the catalog behind the recorded ones, with the steps of the
/// workflow's `quint` job by which the gate takes the job. The built tool lists the runner's
/// cases from its own declarations over those models, so a control of such a row is a case as
/// the tree declares it, with the replacement the tree's runner makes.
fn modelled(top: &Path) {
    let real = Path::new(REAL);
    let own =
        |path: &str| fs::read_to_string(real.join(path)).expect("the checkout holds the file");
    let write = |path: &str, text: &str| planted(top, path, Value::String(text.into()));
    let stands =
        |path: &str| fs::read_to_string(beneath(top, path, true)).expect("the planted file reads");
    for entry in fs::read_dir(real.join("quint")).expect("the models list") {
        let name = entry.expect("the models list").file_name();
        let name = name.to_str().expect("a model's name is UTF-8").to_owned();
        if name.ends_with(".qnt") {
            let path = format!("quint/{name}");
            write(&path, &own(&path));
        }
    }
    let expected = "verification/quint/expected.json";
    write(expected, &own(expected));
    let read = |text: &str| json::parse(text).expect("a catalog is JSON");
    let (mut catalog, real) = (read(&stands(CATALOG)), read(&own(CATALOG)));
    let Value::Array(records) = member(&real, "records") else {
        panic!("the checkout's catalog holds its records");
    };
    let Value::Object(members) = &mut catalog else {
        panic!("the recorded catalog is an object");
    };
    let Some(Value::Array(held)) = members.get_mut("records") else {
        panic!("the recorded catalog holds its records");
    };
    for id in [BINDER, COVERAGE, HANDSHAKE] {
        let record = records
            .iter()
            .find(|record| text(member(record, "id")) == id);
        held.push(
            record
                .expect("the checkout's catalog holds the record")
                .clone(),
        );
    }
    write(CATALOG, &json::line(&catalog));
    let workflow = stands(WORKFLOW);
    let with_job = workflow.replace("  quint:\n    steps:\n", QUINT_JOB);
    let gated = with_job.replace("asan, qemu]", "asan, qemu, quint]");
    assert_ne!(
        with_job, workflow,
        "the recorded workflow holds a quint job"
    );
    assert_ne!(gated, with_job, "the recorded gate lists its needs");
    write(WORKFLOW, &gated);
}

/// `built` writes the case's checkout under `top` over the recorded `checkout` and commits it,
/// in a repository whose Git directory is `git`: the recorded checkout with the ledger, the
/// statement file, the project files, the recorded evidence `files` for the stand-in lane and
/// that stand-in behind the lane script's declarations, and for a row of [`MODELLED`] what
/// [`modelled`] adds. Behind the commit it writes a statement
/// file that no commit holds. It returns the commit. Each path it plants is written through
/// [`plant`] or [`planted`] and read through [`beneath`], so a link that a recorded checkout
/// holds leads no read and no write of the fixture out of the scratch checkout.
fn built(
    case: &Case,
    top: &Path,
    git_directory: &Path,
    checkout: &Object,
    files: &Object,
) -> String {
    plant(top, checkout).expect("the recorded checkout is written");
    let evidence = beneath(top, "fixture", true);
    plant(&evidence, files).expect("the stand-in lane's evidence is written");
    let write = |path: &str, text: &str| planted(top, path, Value::String(text.into()));
    let script = "scripts/rust-lane.sh";
    let declared = fs::read_to_string(beneath(top, script, true)).expect("the lane script reads");
    write(script, &(declared + LANE));
    let jobs = fs::read_to_string(beneath(top, WORKFLOW, true)).expect("the workflow reads");
    assert_eq!(jobs.matches("\njobs:\n").count(), 1, "the workflow's jobs");
    write(
        WORKFLOW,
        &jobs.replace("\njobs:\n", &format!("\n{PINS}jobs:\n")),
    );
    write(LEDGER, &ledger(case.mutant));
    write(STATEMENT, "unit one holds\n");
    for (path, text) in PROJECTS {
        write(path, text);
    }
    if MODELLED.contains(&case.row) {
        modelled(top);
    }
    edited(top, case.committed);
    let run = |words: &[&str]| {
        let printed = git(top, words).unwrap_or_else(|failure| panic!("{}: {failure}", case.name));
        String::from_utf8(printed)
            .expect("git prints UTF-8")
            .trim()
            .to_owned()
    };
    let separate = format!("--separate-git-dir={}", git_directory.display());
    run(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
        &separate,
    ]);
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "the judged commit"]);
    write(LATER, "unit one holds\n");
    run(&["rev-parse", "HEAD"])
}

/// `ran` builds the case's checkout and the lane run's evidence, and runs `row` on them with
/// the stand-ins of Git, of Cargo and of the compiler first on the search path, a home
/// directory and a temporary directory of the case's own, a step summary named in the work
/// directory, which no run writes, and a workflow run's id that names a place in the receipts'
/// directory, where no rerun may make its run directory, and the variables that [`CALLER`]
/// lists for the case's stand-in value.
fn ran(case: &Case) -> Ran {
    let (scratch, _removed) = CommandLine.scratch();
    let [top, work, out, tmp, home] =
        ["checkout", "work", "out", "tmp", "home"].map(|name| scratch.join(name));
    for directory in [&top, &work, &out, &tmp, &home, &work.join("bin")] {
        fs::create_dir(directory).expect("a scratch directory is made");
    }
    // The temporary directory and the receipts' directory are the caller's alone whatever umask
    // the cases run under, as the command asks of the directory it makes its scratch copies in
    // and of the directory of a receipt.
    for directory in [&tmp, &out] {
        let private = std::os::unix::fs::PermissionsExt::from_mode(0o700);
        fs::set_permissions(directory, private).expect("a directory is made private");
    }
    let git_directory = scratch.join("git");
    let (head, evidence) = fixture(case, &top, &git_directory);
    for (standin, directory) in [("shared-tmp", &tmp), ("shared-receipts", &out)] {
        if case.standin == standin {
            let shared = std::os::unix::fs::PermissionsExt::from_mode(0o777);
            fs::set_permissions(directory, shared).expect("the directory is shared");
        }
    }
    if case.standin == "replace" {
        let blob = |path: &str| {
            let id = git(&top, &["rev-parse", &format!("HEAD:{path}")]).expect("a blob's id");
            String::from_utf8_lossy(&id).trim().to_owned()
        };
        git(&top, &["replace", &blob(STATEMENT), &blob(LEDGER)]).expect("a replace ref");
    }
    let Value::Object(evidence) = evidence else {
        panic!("the recorded run holds its evidence");
    };
    plant(&work, &evidence).expect("the recorded evidence is written");
    edited(&work, case.evidence);
    // A stored run of the Quint lane states its revision in the results its runner writes at
    // its end, and the arm takes no stored run without them.
    match case.standin {
        "quint-results" => planted(&work, "e/results.json", Value::String("{}\n".into())),
        "quint-stopped" => planted(&work, "e/quint.exit", Value::String("124\n".into())),
        _ => {}
    }
    let path = |path: &Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
    // A file of the evidence is named through `beneath`, so the fixture reads none, and names
    // none to the tool, that a link of the recorded evidence leads to.
    let within = |name: &str| path(&beneath(&work, &format!("e/{name}"), true));
    if case.judged {
        let code = fs::read_to_string(within("exit.txt")).expect("the suite's exit");
        let (list, ignored, output) =
            (within("list.txt"), within("ignored.txt"), within("run.txt"));
        let judge = [
            "select-tests",
            "--cfg",
            "ordinary",
            "--list",
            &list,
            "--ignored",
            &ignored,
        ];
        let judged = tool(
            &top,
            &[
                &judge[..],
                &["--output", &output, "--exit", code.trim(), "run"],
            ]
            .concat(),
        );
        let report = String::from_utf8(judged.stdout).expect("the report is UTF-8");
        let report = Value::String(report.as_str().into());
        planted(&work, "e/report.json", report);
    }
    let directory = path(&work.join("e").join(""));
    let mut step = vec![
        "verify-receipts",
        "credit",
        "--job",
        "workspace",
        "--evidence",
        &directory,
    ];
    step.extend(
        case.revision
            .iter()
            .flat_map(|revision| ["--revision", *revision]),
    );
    tool(&top, &step);
    assert!(
        Path::new(&within("receipt.json")).is_file(),
        "{}: the lane's receipt is saved",
        case.name
    );
    edited(&top, case.change);
    // A work tree apart from the checkout, with the judged commit's files as the index records
    // them: named in the tool's environment, it shows Git no change of the checkout's files.
    let apart = scratch.join("apart");
    if case.standin == "named-work-tree" {
        fs::create_dir(&apart).expect("the work tree apart is made");
        let place = apart.to_str().expect("a scratch path is UTF-8");
        let filled = ["--work-tree", place, "checkout", "-f", "HEAD", "--", "."];
        git(&top, &filled).expect("the work tree apart takes the commit's files");
    }
    if case.standin == "assume-unchanged" {
        let marked = ["update-index", "--assume-unchanged", STATEMENT];
        git(&top, &marked).expect("the index marks the file");
    }
    // Two ways in which Git's status shows no change of a changed tracked file: a clean filter
    // that gives the commit's bytes for the statement file whatever it holds, and a
    // repository that reads no execute bit, with that bit set on the file.
    if case.standin == "filtered-change" {
        let attributes = git_directory.join("info/attributes");
        fs::create_dir_all(git_directory.join("info")).expect("the attributes' directory");
        fs::write(attributes, format!("{STATEMENT} filter=held\n")).expect("the attributes");
        let clean = ["config", "filter.held.clean", "printf 'unit one holds\\n'"];
        git(&top, &clean).expect("the filter is set");
    }
    if case.standin == "mode-change" {
        git(&top, &["config", "core.fileMode", "false"]).expect("the mode setting");
        let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        fs::set_permissions(top.join(STATEMENT), runs).expect("the execute bit is set");
    }
    for (name, text) in [
        ("bin/git", GIT),
        ("bin/cargo", CARGO),
        ("bin/replay-tests", TESTS),
        ("bin/rustc", "#!/bin/sh\necho 'rustc 1.99.0 (stand-in)'\n"),
    ] {
        executable(&beneath(&work, name, true), text);
    }
    let placed = |text: &str| {
        text.replace("{out}", &path(&out))
            .replace("{top}", &path(&top))
            .replace("{git}", &path(&git_directory))
            .replace("{work}", &path(&work))
    };
    planted(
        &work,
        "startup.sh",
        Value::String(placed(STARTUP).as_str().into()),
    );
    let receipt = out.join("r.json");
    if case.receipt == RECEIPT {
        fs::write(&receipt, EARLIER).expect("the stale receipt is written");
    }
    let judge = judge_of(case.row);
    let mut args: Vec<String> = match case.words {
        [] => judge,
        words => words
            .iter()
            .flat_map(|word| match *word {
                "{judge}" => judge.clone(),
                word => vec![word.to_owned()],
            })
            .collect(),
    };
    if !case.receipt.is_empty() {
        args.extend(["--receipt".to_owned(), placed(case.receipt)]);
    }
    args.extend(case.mutated.then(|| "--mutant".to_owned()));
    let args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
    let search = format!("{}/bin:/usr/bin:/bin", path(&work));
    let mut environ: Vec<(OsString, OsString)> = vec![
        ("PATH".into(), search.into()),
        ("HOME".into(), home.clone().into()),
        ("TMPDIR".into(), tmp.clone().into()),
        ("GITHUB_STEP_SUMMARY".into(), work.join("summary.md").into()),
        ("GITHUB_RUN_ID".into(), out.join("run").into()),
        ("GITHUB_RUN_ATTEMPT".into(), "2".into()),
    ];
    if case.stored {
        environ.push(("EVIDENCE".into(), directory.clone().into()));
    }
    let held = CALLER
        .iter()
        .filter(|(standin, ..)| *standin == case.standin);
    environ.extend(held.map(|(_, name, value)| (name.into(), placed(value).into())));
    if case.standin == "empty-evidence" {
        environ.push(("EVIDENCE".into(), OsString::new()));
    } else if case.standin == "named-work-tree" {
        environ.push(("GIT_WORK_TREE".into(), apart.clone().into()));
    } else if !case.standin.is_empty() {
        environ.push(("ROW_STANDIN".into(), case.standin.into()));
    }
    let index = || fs::read(git_directory.join("index")).expect("the index reads");
    let stands = || (snapshot(&top), snapshot(&work), snapshot(&home), index());
    let before = stands();
    let (code, stdout, stderr) = CommandLine.run(&top, &args, &environ);
    let after = stands();
    assert!(
        before == after,
        "{}: the run changed the checkout, its index, the evidence or the home directory",
        case.name
    );
    let listed = git(&top, &["worktree", "list", "--porcelain"]).expect("the worktrees list");
    let worktrees = String::from_utf8_lossy(&listed)
        .matches("worktree ")
        .count();
    let kept = fs::read_dir(&tmp)
        .expect("the temporary directory lists")
        .count();
    assert_eq!(
        (worktrees, kept),
        (1, 0),
        "{}: the run left a scratch copy",
        case.name
    );
    let left: Vec<_> = fs::read_dir(&out).expect("the receipts list").collect();
    // A place that the run refuses for its directory is left as it stood: the earlier receipt
    // stands there with its bytes. The case's own comparison then reads the directory without
    // it, as one that holds no receipt of this run.
    if case.standin == "shared-receipts" {
        let kept = fs::read_to_string(&receipt).ok();
        assert_eq!(
            (kept.as_deref(), left.len()),
            (Some(EARLIER), 1),
            "{}: the run removed or wrote a file in a directory it refuses",
            case.name
        );
        fs::remove_file(&receipt).expect("the earlier receipt is taken away");
    }
    let receipt = fs::read_to_string(&receipt).ok();
    assert_eq!(
        left.len(),
        usize::from(receipt.is_some() || case.standin == "shared-receipts"),
        "{}: the run left {left:?}",
        case.name
    );
    Ran {
        code,
        stdout: String::from_utf8(stdout).expect("the report is UTF-8"),
        stderr: String::from_utf8(stderr).expect("the standard error is UTF-8"),
        head,
        receipt,
    }
}

/// The place of a case's receipt in the receipts' directory, outside the tree and the evidence.
const RECEIPT: &str = "{out}/r.json";
/// What stands at that place ahead of a run: a file of an earlier run, which a run that takes
/// the place removes.
const EARLIER: &str = "a receipt of an earlier run";
/// The exits of `row` with the outcome of each.
const OUTCOMES: [&str; 4] = ["credited", "mismatch", "tool-failure", "incomplete"];

/// `difference` says how a run of `case` departs from what the case states, and `None` where
/// it ends with the case's exit, says the case's text in its detail line, its crash or its
/// standard error, names the lane run it judged as a stored one or its own from a clean tree,
/// and leaves the case's receipt: the row, the run's mode, the judge's words, the digests of
/// the row's statement file and mutant target at the commit, the verifier's name with a
/// digest, the report's outcome and detail, and the head as the judged commit.
fn difference(case: &Case, run: &Ran) -> Option<String> {
    let report = json::parse(&run.stdout).unwrap_or(Value::Null);
    let said = case.said.replace("{head}", &run.head);
    let detail = text(member(&report, "detail"));
    let told = [&detail, &text(member(&report, "crash")), &run.stderr];
    let judged = member(&report, "outcome") != &Value::Null;
    let outcome = OUTCOMES[usize::from(case.exit)];
    let evidence = if case.stored { "stored" } else { "clean-tree" };
    let mut holds = run.code == case.exit
        && told.iter().any(|told| told.contains(&said))
        && (!judged || text(member(&report, "outcome")) == outcome)
        && (!judged || text(member(&report, "evidence")) == evidence)
        && (case.exit == 2 || judged)
        && run.receipt.is_some() != case.leaves.is_empty();
    if let Some(receipt) = &run.receipt {
        let receipt = json::parse(receipt).unwrap_or(Value::Null);
        let key = member(&receipt, "key");
        let named = |name: &str| text(member(key, name));
        let digest = |path: &str| {
            let text = match path {
                STATEMENT => "unit one holds\n".to_owned(),
                _ => text(member(&recorded("checkout"), path)),
            };
            format!(r#""{path}": "{}""#, hexdigest(text.as_bytes()))
        };
        let inputs = format!("{{{}, {}}}", digest(STATEMENT), digest(TARGET));
        let words = judge_of(case.row).join(r#"", ""#);
        let command = format!(r#"["scripts/tool.sh", "verify-receipts", "{words}"]"#);
        let tool = member(key, "tool");
        let mode = if case.mutated { "mutant" } else { "live" };
        holds &= named("outcome") == case.leaves
            && case.leaves == outcome
            && named("row") == case.row
            && named("mode") == mode
            && text(member(&report, "mode")) == mode
            && named("detail") == detail
            && named("command") == command
            && named("inputs") == inputs
            && text(member(tool, "name")) == "verify-receipts"
            && text(member(tool, "sha256")).len() == 64
            && text(member(member(&receipt, "run"), "commit")) == run.head
            && text(member(&report, "receipt")).ends_with("/out/r.json");
    }
    (!holds).then(|| format!("{} ({}): {run:?}", case.name, case.shows))
}

/// The credited run of the fixture's first row on the stored lane run, which each row of the
/// table starts from.
#[rustfmt::skip]
const GOOD: Case = Case {
    name: "", shows: "", committed: &[], change: &[], evidence: &[], judged: false, revision: None, stored: true,
    standin: "", row: ONE, words: &[], mutant: [OLD, NEW], mutated: false, receipt: RECEIPT, exit: 0, said: "",
    leaves: "credited",
};
/// A run that refuses its request: exit 2 and no receipt.
const REFUSED: Case = Case {
    exit: 2,
    leaves: "",
    ..GOOD
};
/// A mutant run whose row's own check rejects the mutant, and one that leaves no receipt.
const REJECTED: Case = Case {
    mutated: true,
    exit: 1,
    leaves: "mismatch",
    ..GOOD
};
const UNJUDGED: Case = Case {
    mutated: true,
    ..REFUSED
};
/// The suite's output with the first row's test failed, and the suite's exit behind it.
const FAILED: &[Edit] = &[
    (
        "e/run.txt",
        "test unit::one ... ok",
        "test unit::one ... FAILED",
    ),
    (
        "e/run.txt",
        "test result: ok. 4 passed; 0 failed",
        "test result: FAILED. 3 passed; 1 failed",
    ),
    ("e/exit.txt", "0", "101"),
];
/// The suite's output with no test run.
const NOTHING_RAN: &[Edit] = &[(
    "e/run.txt",
    "running 5 tests\ntest camp::runs ... ok\ntest guest::binds ... ignored\ntest unit::negative_control - should panic ... ok\ntest unit::one ... ok\ntest unit::two ... ok\n\ntest result: ok. 4 passed; 0 failed; 1 ignored",
    "running 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored",
)];
/// The selection's saved report as a refused judgment.
const SELECTION: &[Edit] = &[(
    "e/report.json",
    r#""credited": true, "module": null, "policy_gaps": [], "reason": null"#,
    r#""credited": false, "module": null, "policy_gaps": [], "reason": "the saved judgment refused""#,
)];
const CANCELLED: &[Edit] = &[(
    "e/run.txt",
    "finished in 0.01s\n",
    "finished in 0.01s\nTerminated\n",
)];
/// The suite's output with a marker of a killed run that names a place of the lane's host.
const KILLED: &[Edit] = &[(
    "e/run.txt",
    "finished in 0.01s\n",
    "finished in 0.01s\n  process didn't exit successfully: /work/target/debug/deps/replay-0a1b (signal: 9, SIGKILL: kill)\n",
)];
const CONTRACT: &[Edit] = &[(
    "e/contract.txt",
    "test unit::one ... ok",
    "test unit::one ... FAILED",
)];
/// The suite's output with the first row's test failed and the lane's protocol contract case
/// failed beside it.
const FAILED_CONTRACT: &[Edit] = &[FAILED[0], FAILED[1], FAILED[2], CONTRACT[0]];
/// The inventory with the tests of its library target left to the catalog: the target names
/// the catalog's job and lists none of the tests that the job's records cite.
const DERIVED: &[Edit] = &[(
    "scripts/test-inventory.json",
    r#""tests": [
            "unit::one",
            "unit::two",
            "unit::negative_control"
          ]"#,
    r#""tests": [], "catalog": "workspace""#,
)];
const BASELINE: &[Edit] = &[(
    "verification/obligations.json",
    r#""baseline": "1111111111111111111111111111111111111111""#,
    r#""baseline": "2222222222222222222222222222222222222222""#,
)];
const TRACKED: &[Edit] = &[(STATEMENT, "unit one holds", "unit one held")];
/// A change of the statement file that keeps its size: Git reads a file of another size as
/// changed with no reading of its bytes, and a file of the same size through its clean filter.
const TRACKED_ALIKE: &[Edit] = &[(STATEMENT, "unit one holds", "unit two holds")];
/// The catalog with the first record's test taken out, so that the record holds its control
/// alone.
const NO_TESTS: &[Edit] = &[(
    "verification/obligations.json",
    "\"tests\": [\n        \"unit::one\"\n      ],\n      \"controls\": [\n        {",
    "\"tests\": [],\n      \"controls\": [\n        {",
)];
const OTHER_REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
/// The stand-in lane without its copy of the evidence, so the clean-tree run leaves none.
const NO_EVIDENCE: &[Edit] = &[("scripts/rust-lane.sh", "cp fixture/e/* \"$EVIDENCE\"/", ":")];
/// The inventory with the package's integration test among its targets, and the lane's
/// listings and run with that target behind the library: it lists and passes one test of its
/// own, and none of the library's.
const SECOND_TARGET: &[Edit] = &[(
    "scripts/test-inventory.json",
    "\"ordinary\": {\n    \"replay\": {\n      \"targets\": [\n        \"replay\"\n      ],",
    "\"ordinary\": {\n    \"replay\": {\n      \"targets\": [\n        \"replay\",\n        \"replay_it\"\n      ],",
)];
const SECOND_RAN: &[Edit] = &[
    (
        "e/list.txt",
        "5 tests, 0 benchmarks\n",
        "5 tests, 0 benchmarks\n\n     Running tests/replay_it.rs (target/debug/deps/replay_it-1a2b3c4d5e6f7a8b)\nit::binds: test\n\n1 test, 0 benchmarks\n",
    ),
    (
        "e/ignored.txt",
        "1 test, 0 benchmarks\n",
        "1 test, 0 benchmarks\n\n     Running tests/replay_it.rs (target/debug/deps/replay_it-1a2b3c4d5e6f7a8b)\n\n0 tests, 0 benchmarks\n",
    ),
    (
        "e/run.txt",
        "finished in 0.01s\n",
        "finished in 0.01s\n\n     Running tests/replay_it.rs (target/debug/deps/replay_it-1a2b3c4d5e6f7a8b)\n\nrunning 1 test\ntest it::binds ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s\n",
    ),
];
/// The workflow without its pin of DPDK's commit, and with its pin of the nightly toolchain
/// behind a quote that nothing closes.
const NO_PIN: &[Edit] = &[(WORKFLOW, "  DPDK_COMMIT: cf36799c\n", "")];
const OPEN_PIN: &[Edit] = &[(WORKFLOW, "\"nightly-2026-07-27\"", "\"nightly-2026-07-27")];
/// The credited detail of the fixture's first row.
const CREDITED: &str = "unit-one: workspace credited at {head}; unit::one ... ok; control unit::negative_control ... ok";
/// The line by which the first unit's test rejects the fixture's mutant.
const REJECTION: &str = "unit::one FAILED: the counter moved by 2, the statement has 1";

/// The table: the six needs every body of work has of the judge, each exit, and the falsifiers
/// of the verdict (RW1), of the mutant's rejection (RW3) and of the one write (RW4).
#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "a record the lane's run credited",
        shows: "the selection, by one obligation record; exit 0",
        said: CREDITED, ..GOOD },
    Case { name: "exact tests of one cargo target",
        shows: "the selection, by exact tests; each holds an ok outcome in the lane's receipt",
        row: UNITS, said: "replay lib: workspace credited at {head}; unit::two ... ok; unit::one ... ok", ..GOOD },
    Case { name: "an exact test with no ok outcome",
        shows: "RW1: exit 0 on a test the run did not pass; exit 1",
        row: GUEST, exit: 1, said: "replay lib: workspace missing-result: guest::binds has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "an exact test that failed in the lane's run",
        shows: "the selection: an exact test is held to the rule of a record's test, so its failure is exit 1 behind the passed-over refusals, as the record's is",
        evidence: FAILED, judged: true, row: UNITS, exit: 1,
        said: "replay lib: workspace missing-result: unit::one has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "a record's test with no ok outcome behind passed-over refusals",
        shows: "RW1: exit 0 on a record the run refused; the refused selection and the failed raw run are passed over; exit 1",
        evidence: FAILED, judged: true, exit: 1,
        said: "unit-one: workspace missing-result: unit::one has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "refusals that are passed over or name another record",
        shows: "RW1: exit 0 on passed-over refusals and refusals under other records alone",
        evidence: FAILED, judged: true, row: TWO,
        said: "no refusal names the row's selection, and a run with a refusal credits none", ..REFUSED },
    Case { name: "a passed-over refusal alone",
        shows: "RW1: exit 0 on passed-over refusals alone",
        evidence: SELECTION,
        said: "unit-one: workspace selection-refused: the saved judgment refused; no refusal names the row's selection", ..REFUSED },
    Case { name: "a run that executed nothing",
        shows: "RW1: exit 0 on zero executions, which are passed over: the record's own refusal behind them decides; exit 1",
        evidence: NOTHING_RAN, judged: true, exit: 1,
        said: "unit-one: workspace missing-result: ", leaves: "mismatch", ..GOOD },
    Case { name: "a lane run that was cancelled",
        shows: "an interrupted run; exit 3",
        evidence: CANCELLED, exit: 3, said: "unit-one: workspace timeout: ", leaves: "incomplete", ..GOOD },
    Case { name: "a cancelled lane run whose marker names a place of its host",
        shows: "RW2: an incomplete run's key holds the refusal's code and no text of the lane's own run, so the run stays exit 3 and its key holds no path",
        evidence: KILLED, exit: 3, said: "unit-one: workspace timeout: ", leaves: "incomplete", ..GOOD },
    Case { name: "a replaced object of the judged commit",
        shows: "one full commit: a replace ref of the repository gives the judgment no byte, so the receipt's digests are the commit's own",
        standin: "replace", said: CREDITED, ..GOOD },
    Case { name: "a tracked change behind an index mark",
        shows: "one full commit: Git's status shows no change of a file the index marks as unchanged; exit 2",
        change: TRACKED, standin: "assume-unchanged", said: "the index marks an entry as other than a plain tracked file", ..REFUSED },
    Case { name: "a tracked change behind a work tree named in the environment",
        shows: "one full commit: Git's status is asked of the checkout's own work tree, whatever work tree the caller's environment names, as a hook of Git names one; exit 2",
        change: TRACKED, standin: "named-work-tree", said: "the checkout holds a tracked change", ..REFUSED },
    Case { name: "a tracked change that a clean filter hides from Git's status",
        shows: "one full commit: each entry of the commit is held to the checkout's file by its bytes, with no filter of Git's; exit 2",
        change: TRACKED_ALIKE, standin: "filtered-change",
        said: "the checkout holds \"verification/e/statements.md\" otherwise than the commit lists it", ..REFUSED },
    Case { name: "an execute bit that Git's status does not read",
        shows: "one full commit: each entry of the commit is held to the checkout's file by its execute bit, whatever the repository reads of a mode; exit 2",
        standin: "mode-change",
        said: "the checkout holds \"verification/e/statements.md\" otherwise than the commit lists it", ..REFUSED },
    Case { name: "a receipt behind a directory that does not stand",
        shows: "RW4: a place that the system does not reach by the path as given resolves to no other place; exit 2 with nothing written",
        receipt: "{out}/none/../r.json", said: "names no file in a directory", ..REFUSED },
    Case { name: "a lane-level refusal",
        shows: "RW1: exit 0 on a run the credit refuses; exit 2",
        evidence: CONTRACT, said: "unit-one: workspace missing-result: the protocol contract case", ..REFUSED },
    Case { name: "a lane-level refusal ahead of the record's own",
        shows: "the first refusal that is lane-level or names the record decides; exit 2, not the record's mismatch",
        evidence: FAILED_CONTRACT, judged: true,
        said: "unit-one: workspace missing-result: the protocol contract case", ..REFUSED },
    Case { name: "a lane-level refusal ahead of a failed exact test",
        shows: "the selection: a lane-level refusal decides ahead of an exact test's own, as ahead of a record's; exit 2",
        evidence: FAILED_CONTRACT, judged: true, row: UNITS,
        said: "replay lib: workspace missing-result: the protocol contract case", ..REFUSED },
    Case { name: "exact tests that passed behind a passed-over refusal",
        shows: "RW1: exit 0 on passed-over refusals alone, for exact tests as for a record",
        evidence: SELECTION, row: UNITS,
        said: "replay lib: workspace selection-refused: the saved judgment refused; no refusal names the row's selection", ..REFUSED },
    Case { name: "a record the run did not judge",
        shows: "RW1: exit 0 on a record the run did not judge",
        row: OTHER_JOB, said: "ledger-one: workspace unjudged: the lane's run did not judge the record", ..REFUSED },
    Case { name: "a receipt of another revision",
        shows: "one full commit: the evidence's revision is not the head",
        revision: Some(OTHER_REVISION),
        said: "unit-one: workspace unbound-input: the imported receipt differs from the receipt derived from the evidence", ..REFUSED },
    Case { name: "a tracked change in the checkout",
        shows: "one full commit: the checkout's files are not the commit's",
        change: TRACKED, said: "the checkout holds a tracked change", ..REFUSED },
    Case { name: "an unknown row",
        shows: "exit 2 for a row the ledger lacks",
        words: &["row", "--ledger", LEDGER, "--row", "e-no-such-row", "--job", "workspace", "--record", "unit-one"],
        said: "verification/e/ledger.json holds no row e-no-such-row", ..REFUSED },
    Case { name: "a judge that differs from the command's words",
        shows: "exit 2 for a command that names another record than the row's judge",
        words: &["row", "--ledger", LEDGER, "--row", ONE, "--job", "workspace", "--record", "unit-two"],
        said: "the judge of the row e-unit-one-holds is `scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-unit-one-holds --job workspace --record unit-one`, not the command's words", ..REFUSED },
    Case { name: "a file that is no verification ledger",
        shows: "exit 2 for a ledger argument that names another file",
        words: &["row", "--ledger", STATEMENT, "--row", ONE, "--job", "workspace", "--record", "unit-one"],
        said: "verification/e/statements.md is no verification ledger of the judged commit", ..REFUSED },
    Case { name: "a statement file that no commit holds",
        shows: "one full commit: a row's file that the checkout holds and the judged commit lacks gives no receipt",
        row: UNTRACKED, said: "verification/e/later.md is no regular file of the judged commit", ..REFUSED },
    Case { name: "a judge that is none of the form",
        shows: "exit 2 for a row whose judge the pointer rule refuses, told apart from other words",
        words: &["row", "--ledger", LEDGER, "--row", FORMLESS, "--job", "workspace", "--record", "unit-one"],
        said: "the judge of the row e-holds-a-judge-of-no-form is not `scripts/tool.sh verify-receipts row", ..REFUSED },
    Case { name: "words that are none of the form",
        shows: "exit 2 for words that no judge may hold",
        row: FORMLESS, receipt: "", said: "the command's words are not `scripts/tool.sh verify-receipts row", ..REFUSED },
    Case { name: "a word that is an absolute path",
        shows: "equal keys: exit 2 for a word that a second checkout would hold under another name",
        words: &["row", "--ledger", LEDGER, "--row", ONE, "--job", "workspace", "--record", "/unit-one"], receipt: "",
        said: "the command's words hold an absolute path, /unit-one", ..REFUSED },
    Case { name: "a job given twice",
        shows: "exit 2 for a shared option given twice: the last is not taken for the judge's; RW4: an earlier receipt at the place is cleared ahead of the refusal of the words",
        words: &["{judge}", "--job", "workspace"], said: "row takes --job once", ..REFUSED },
    Case { name: "a receipt named twice",
        shows: "exit 2 for two receipts: the last is not taken for the place",
        words: &["{judge}", "--receipt", "a.json", "--receipt", "b.json"], receipt: "",
        said: "row takes --receipt once", ..REFUSED },
    Case { name: "an evidence variable that is set and empty",
        shows: "exit 2 for an empty EVIDENCE, which would start the lane's whole run unasked; the place is cleared first",
        stored: false, standin: "empty-evidence", said: "EVIDENCE is set and names no directory", ..REFUSED },
    Case { name: "a project file that no commit holds",
        shows: "exit 2 in the live mode for a judge whose project file the judged commit lacks",
        row: NO_PROJECT, said: "the project file verification/none.yaml is no file of the judged commit", ..REFUSED },
    Case { name: "assumptions that are no list",
        shows: "an assumed record: assumptions of another form are refused, not read as none",
        row: ASSUMES_TEXT, said: "the assumptions of the row e-assumes-in-a-text are no list of texts", ..REFUSED },
    Case { name: "a mutant of two lines",
        shows: "the mutant: one line; exit 2 for an old text that holds a line feed",
        mutant: ["fetch_add(1, Ordering::Relaxed)\\n", NEW], said: "a mutant is one line", ..REFUSED },
    Case { name: "a mutant whose new text is two lines",
        shows: "the mutant: one line; exit 2 for a new text that holds a line feed",
        mutant: [OLD, "fetch_add(2, Ordering::Relaxed)\\n"], said: "a mutant is one line", ..REFUSED },
    Case { name: "a lane no arm serves",
        shows: "exit 2 for a job with no arm: no fallback judge",
        row: OTHER_ARM, said: "no arm of row serves the job loom", ..REFUSED },
    Case { name: "the judge's words in another order, one abbreviated",
        shows: "equal keys: the key holds the judge's words in their one order, however the command line spells them",
        words: &["row", "--record=unit-one", "--job", "workspace", "--row", ONE, "--ledg", LEDGER],
        said: CREDITED, ..GOOD },
    Case { name: "words without a ledger",
        shows: "exit 2 ahead of any read for words that name no ledger",
        words: &["row", "--row", ONE, "--job", "workspace", "--record", "unit-one"], receipt: "",
        said: "row takes --ledger with a value", ..REFUSED },
    Case { name: "a word of the judge given twice",
        shows: "exit 2 for words that name two rows: the last is not taken for the judge's",
        words: &["{judge}", "--row", TWO], receipt: "", said: "row takes --row once", ..REFUSED },
    Case { name: "two selections",
        shows: "exit 2 for words that select a record and a package",
        words: &["{judge}", "--package", "replay"], receipt: "", said: "row takes one selection", ..REFUSED },
    Case { name: "an empty receipt path",
        shows: "exit 2 for a receipt asked for at no place, not a verdict without its receipt",
        words: &["{judge}", "--receipt", ""], receipt: "", said: "row takes --receipt once, with the path of a file", ..REFUSED },
    Case { name: "a catalog the admission refuses",
        shows: "exit 2 for a catalog the admission refuses",
        committed: BASELINE, said: "the admission refuses the catalog: baseline-mismatch", ..REFUSED },
    Case { name: "a sampled row that assumes a record",
        shows: "an assumed record: resolved in the catalog and named at the detail's end",
        row: ASSUMES, said: "control unit::negative_control ... ok; assumes ledger-one", ..GOOD },
    Case { name: "an assumed record the catalog lacks",
        shows: "an assumed record that does not resolve; exit 2",
        row: ASSUMES_NONE, said: "assumes the record no-such-record, which the catalog lacks", ..REFUSED },
    Case { name: "an assumed record whose id holds the mark that parts a detail's entries",
        shows: "an assumed record: an id that a detail would hold as two entries, one of them a test's, is refused by its form ahead of the catalog; exit 2",
        row: ASSUMES_ENTRIES, said: "assumes a record whose id is no word of [A-Za-z0-9_./:-], which a detail holds as one entry", ..REFUSED },
    Case { name: "an assumed record on a row that is not sampled",
        shows: "an assumed record: a row of strength sampled alone may name one",
        row: ASSUMES_PROVED, said: "which a row of strength sampled alone may", ..REFUSED },
    Case { name: "a row whose mutant holds no expected text",
        shows: "exit 2 for a row with no text of its own check to reject its mutant",
        row: NO_MUTANT, said: "holds a mutant with no expected text", ..REFUSED },
    Case { name: "a row whose expected text holds a control character",
        shows: "RW3: a mutant receipt with no line that holds the text: a NUL stands for each line the reader of an expected failure text leaves out, so such a text would match every failure",
        row: EXPECT_CONTROL, said: "holds a mutant whose expected text holds a control character", ..REFUSED },
    Case { name: "a row whose expected text opens with a space",
        shows: "RW3: a rejection's line is published without the white space at its ends, so a text with white space at an end is one no detail holds as the test printed it; exit 2 where the row is read",
        row: EXPECT_SPACED, said: "its mutant.expect, opens or ends with white space", ..REFUSED },
    Case { name: "a row whose expected text holds the replacement character",
        shows: "RW3: the reading of a line that is no UTF-8 writes that character, so such a text could stand in a published line where the test printed none; exit 2 where the row is read",
        row: EXPECT_REPLACED, said: "its mutant.expect, holds the replacement character", ..REFUSED },
    Case { name: "an option of another command",
        shows: "exit 2 for words that are not the judge's, ahead of the reading of the receipt's place",
        words: &["{judge}", "--evidence", "e"], receipt: "", said: "--evidence is no option of row", ..REFUSED },
    Case { name: "a receipt inside the tree",
        shows: "RW4: a written file of the tree",
        receipt: "{top}/r.json", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt inside the Git directory",
        shows: "RW4: the index removed and overwritten as a receipt",
        receipt: "{git}/index", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt inside the evidence",
        shows: "RW4: a written file of the stored evidence",
        receipt: "{work}/e/r.json", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt in no directory",
        shows: "exit 2 ahead of the judgment for a place that cannot be written",
        receipt: "{out}/none/r.json", said: "names no file in a directory", ..REFUSED },
    Case { name: "no receipt asked for",
        shows: "the verdict without a receipt: the run writes nothing",
        receipt: "", said: CREDITED, leaves: "", ..GOOD },
    Case { name: "a receipt under a directory that another user can write",
        shows: "RW4: the place is resolved at a run's start and written at its end, so the receipt's directory is held to one the caller alone controls; exit 2, and the earlier receipt there is left as it stood",
        standin: "shared-receipts", said: "which another user owns or can write", ..REFUSED },
    Case { name: "an exact test that another target of the lane's run alone passes",
        shows: "RW1: exit 0 on a test that the run did not pass in the judge's own target: the library alone reports an ok outcome for the name, the row selects it in the integration test, and the lane's run credits otherwise; exit 1",
        committed: SECOND_TARGET, evidence: SECOND_RAN, judged: true, row: OF_OTHER, exit: 1,
        said: "replay replay_it: workspace missing-result: unit::one has no ok outcome under the target replay_it of the lane's run",
        leaves: "mismatch", ..GOOD },
    Case { name: "a record of a lane's run with two targets",
        shows: "the selection: the same run credits a record, whose tests the inventory binds to their target, and exact tests in the target that passed them",
        committed: SECOND_TARGET, evidence: SECOND_RAN, judged: true, said: CREDITED, ..GOOD },
    Case { name: "exact tests of the library in a lane's run with two targets",
        shows: "the selection: the library's tests are asked under the library's name, the package's, for the target lib",
        committed: SECOND_TARGET, evidence: SECOND_RAN, judged: true, row: UNITS,
        said: "replay lib: workspace credited at {head}; unit::two ... ok; unit::one ... ok", ..GOOD },
];

/// The table of the runs in a scratch copy: the lane's own recipe from a clean tree, and the
/// mutant, each removed behind the run.
#[rustfmt::skip]
const SCRATCH: &[Case] = &[
    Case { name: "the lane's recipe in a clean scratch copy",
        shows: "live from a clean tree: a stand-in of the lane's recipe, judged through the credit path",
        stored: false, said: CREDITED, ..GOOD },
    Case { name: "a clean-tree run whose lane leaves no evidence",
        shows: "RW1: exit 0 on a lane run that judged nothing",
        committed: NO_EVIDENCE, stored: false, said: "unit-one: workspace skipped: ", ..REFUSED },
    Case { name: "a clean-tree run that a signal interrupts",
        shows: "an interrupted run: exit 3 behind the lane's stop and the copy's removal",
        stored: false, standin: "interrupt", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 stopped the lane's run", leaves: "incomplete", ..GOOD },
    Case { name: "a signal while the scratch copy is added",
        shows: "RW4: a scratch copy left behind by a signal ahead of the lane's first step; exit 3 behind the copy's removal",
        stored: false, standin: "interrupt-copy", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 stopped the lane's run", leaves: "incomplete", ..GOOD },
    Case { name: "a mutant the row's own check rejects, by a record",
        shows: "the mutant: one line in a scratch copy, the record's tests rerun through the reproducer; exit 1",
        said: REJECTION, ..REJECTED },
    Case { name: "a mutant rejected behind another test's failure, by exact tests",
        shows: "RW3: a rejection from another test's failure; the detail names the first failed test whose output holds the text, with that test's own line and no absolute path",
        row: UNITS, mutant: [OLD, "fetch_add(4, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2 in crates/replay/src/lib.rs", ..REJECTED },
    Case { name: "a mutant behind a clean-tree run",
        shows: "the mutant behind the lane's own run, each in a scratch copy of its own",
        stored: false, said: REJECTION, ..REJECTED },
    Case { name: "a named project file whose directory covers the target",
        shows: "the mutant: a named path of the project file",
        row: NAMED, said: REJECTION, ..REJECTED },
    Case { name: "a record whose test the inventory derives from the catalog",
        shows: "the mutant: a record's test is rerun by the target of the declared inventory, which holds the tests the catalog adds",
        committed: DERIVED, said: REJECTION, ..REJECTED },
    Case { name: "a surviving mutant",
        shows: "exit 0 under --mutant: every test passes with the line changed",
        mutant: ["AtomicU64::new(0)", "AtomicU64::new(7)"], mutated: true,
        said: "the mutant survived at {head}; unit::one ... ok", ..GOOD },
    Case { name: "an unapplied mutant",
        shows: "RW3: a mutant receipt from an unapplied line",
        mutant: ["fetch_add(9, Ordering::Relaxed)", NEW],
        said: "the mutant's old text stands 0 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "an unapplied mutant with no stored lane run",
        shows: "RW3: an unapplied line is refused ahead of the lane's run, which would leave its trace",
        mutant: ["fetch_add(9, Ordering::Relaxed)", NEW], stored: false, standin: "trace",
        said: "the mutant's old text stands 0 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "an ambiguous mutant",
        shows: "RW3: a mutant receipt from an ambiguous line",
        mutant: ["Ordering", "Ordered"],
        said: "the mutant's old text stands 2 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "a failure without the row's text",
        shows: "RW3: a mutant receipt with no line that holds the text: the text stands in a line the harness prints, which the reader of an expected failure text leaves out",
        mutant: [OLD, "fetch_add(3, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "a mutant that does not build",
        shows: "the mutant: a build failure is a tool failure, not an incomplete run; exit 2",
        mutant: [OLD, "fetch_add(7, Ordering::Relaxed)"],
        said: "the reproducer gave no verdict on unit::one: exit ", ..UNJUDGED },
    Case { name: "a cancelled lane run under --mutant",
        shows: "a live exit 3 passes through under --mutant, and no mutant is run; RW3: a mutant receipt from an unapplied line, so the run leaves none",
        evidence: CANCELLED, mutated: true, exit: 3, said: "unit-one: workspace timeout: ", leaves: "", ..GOOD },
    Case { name: "an unfrozen target with no stored lane run",
        shows: "the mutant: what refuses a mutant run is read ahead of the lane's run, which would leave its trace",
        row: UNFROZEN, stored: false, standin: "trace",
        said: "no item of frozen_paths of the project file verification/unfrozen.yaml covers the mutant's target crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a mutant target no frozen path covers",
        shows: "the mutant: an unfrozen target; exit 2",
        row: UNFROZEN,
        said: "no item of frozen_paths of the project file verification/unfrozen.yaml covers the mutant's target crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a live mismatch under --mutant",
        shows: "a live exit 1 becomes 2 under --mutant, and no mutant is run",
        row: GUEST, said: "replay lib: workspace missing-result: guest::binds has no ok outcome", ..UNJUDGED },
    Case { name: "a rerun that a signal interrupts",
        shows: "an interrupted run: the reproducer's interruption is exit 3",
        mutant: [OLD, "fetch_add(5, Ordering::Relaxed)"], mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: the rerun of unit::one stopped: ", leaves: "incomplete", ..GOOD },
    Case { name: "a rerun that leaves a file in the copy",
        shows: "RW3: a mutant receipt where the copy differs from the commit in another file than the target",
        mutant: [OLD, "fetch_add(6, Ordering::Relaxed)"],
        said: "the scratch copy differs from the judged commit at stray.txt, beside crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a rejection whose line names a place outside the copy",
        shows: "RW2: a detail with an absolute path, which a second run would hold under another name; exit 2",
        mutant: [OLD, "fetch_add(8, Ordering::Relaxed)"], said: "no receipt's key holds an absolute path", ..UNJUDGED },
    Case { name: "such a rejection with no receipt asked for",
        shows: "the exit does not turn on the receipt: the same detail is exit 2 without one",
        mutant: [OLD, "fetch_add(8, Ordering::Relaxed)"], receipt: "",
        said: "no receipt's key holds an absolute path", ..UNJUDGED },
    Case { name: "a rejection whose line holds a control character",
        shows: "the detail is one line: a control character of the test's line reads as a space",
        mutant: [OLD, "fetch_add(9, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2 at step 9", ..REJECTED },
    Case { name: "two tests that reject the mutant",
        shows: "the mutant: the tests are rerun in the selection's order, and the run ends at the first that rejects",
        row: UNITS, mutant: [OLD, "fetch_add(10, Ordering::Relaxed)"],
        said: "unit::two FAILED: the counter moved by 2", ..REJECTED },
    Case { name: "a scratch copy that differs from the commit",
        shows: "one full commit: a copy that holds a file the commit lacks is no copy; exit 2, and the copy is removed",
        stored: false, standin: "spoil-copy", said: "no scratch copy: it differs from {head} at stray.txt", ..REFUSED },
    Case { name: "a mutant that changes nothing",
        shows: "RW3: a mutant receipt from a line that was never applied: the new text is the old",
        mutant: [OLD, OLD], said: "the mutant changes nothing of crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a signal while the mutant's copy is added",
        shows: "RW4: a mutant run on a stored lane run holds its handlers ahead of its copy; exit 3 behind the copy's removal",
        standin: "interrupt-copy", mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: the rerun of unit::one stopped: signal 15", leaves: "incomplete", ..GOOD },
    Case { name: "a signal while the lane's copy is removed",
        shows: "an interrupted run: a signal recorded by the end of the live judgment ends the run ahead of the mutant's copy; exit 3, and no mutant receipt from a line that was never applied",
        stored: false, standin: "interrupt-removal", mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the mutant's run", leaves: "", ..GOOD },
    Case { name: "a project file whose item names a directory of the target's name",
        shows: "the mutant: the target is frozen by the pointer rule's own reading of the list, under which a directory's item freezes no file of its name; exit 2",
        row: SLASHED,
        said: "no item of frozen_paths of the project file verification/slashed.yaml covers the mutant's target crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a rejection whose published line loses the row's text",
        shows: "RW3: a mutant receipt with no line that holds the text: the text stands in the test's line only through the copy's own path, which the detail leaves out",
        row: EXPECT_PLACE, mutant: [OLD, "fetch_add(4, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "an expected text that is part of its test's id",
        shows: "RW3: a rejection from another failure: each line that names the failed test holds such a text, so the row's own check is not what rejects; exit 2 ahead of any run",
        row: EXPECT_ID, mutant: [OLD, "fetch_add(3, Ordering::Relaxed)"],
        said: "is part of the id of the test unit::one", ..UNJUDGED },
    Case { name: "a record that holds no test to rerun",
        shows: "RW3: a surviving mutant where no test ran: a record of controls alone is refused ahead of any run",
        committed: NO_TESTS, said: "holds no test to rerun", ..UNJUDGED },
    Case { name: "a failed test whose output passes the bound of a stream",
        shows: "RW3: a rejection read from a stream past the bound of what the command searches; exit 2 through the copy's removal, with no receipt",
        mutant: [OLD, "fetch_add(11, Ordering::Relaxed)"], said: "it holds more than 16777216 bytes", ..UNJUDGED },
    Case { name: "exact tests of a binary under --mutant, over a cancelled lane run",
        shows: "the mutant: the reproducer reruns a test of a library or of an integration test alone, so a binary's test target is refused by its kind ahead of the live judgment: exit 2 where the cancelled lane run alone is exit 3, and no receipt",
        row: OF_BINARY, evidence: CANCELLED,
        said: "the target replay-tool of the package replay is a bin target", ..UNJUDGED },
    Case { name: "exact tests of a binary under --mutant, with no stored lane run",
        shows: "the mutant: the target's kind is read ahead of the lane's run and of any rerun, each of which would leave its trace",
        row: OF_BINARY, stored: false, standin: "trace",
        said: "the target replay-tool of the package replay is a bin target", ..UNJUDGED },
    Case { name: "exact tests of a binary with no mutant asked",
        shows: "the selection: a live exact test is asked in the judge's own target, with Cargo asked nothing: the inventory lists no test target of the binary's name for the package, so the name's ok outcome in the library's target credits nothing; exit 2",
        row: OF_BINARY,
        said: "the lane's run names no one target for the judge's replay replay-tool: scripts/test-inventory.json lists no target replay_tool for the package replay", ..REFUSED },
    Case { name: "a checkout whose head moves during the lane's run",
        shows: "one full commit: the checkout's head is held to the judged commit behind the run as ahead of it; exit 2",
        stored: false, standin: "move-head", said: "HEAD names another commit than at the run's start", ..REFUSED },
    Case { name: "a scratch copy whose head moves during the lane's run",
        shows: "one full commit: the copy's head is held to the judged commit behind the lane's steps, with its files as they stood; exit 2",
        stored: false, standin: "move-copy-head", said: "the scratch copy's HEAD names", ..REFUSED },
    Case { name: "a lane that rewrites a tracked file of its scratch copy that no receipt binds",
        shows: "one full commit: the copy's tracked files are held to the judged commit behind the lane's steps, ahead of the receipt step, which reads the lane's script there; exit 2",
        stored: false, standin: "edit-copy",
        said: "the scratch copy holds \"scripts/rust-lane.sh\" otherwise than the judged commit lists it", ..REFUSED },
    Case { name: "a scratch copy whose head moves during a mutant's rerun",
        shows: "one full commit: the copy's head is held to the judged commit behind a rerun, with its files as the mutant left them; exit 2",
        mutant: [OLD, "fetch_add(12, Ordering::Relaxed)"], said: "the scratch copy's HEAD names", ..UNJUDGED },
    Case { name: "a temporary directory that another user can write",
        shows: "RW4: a scratch copy under a directory another user can write, where a build reads that user's Cargo configuration and the removal goes by a name that user can replace; exit 2 ahead of the copy",
        stored: false, standin: "shared-tmp", said: "no scratch copy: another user owns or can write", ..REFUSED },
    Case { name: "a signal while the lane's copy is removed, with no mutant asked",
        shows: "an interrupted run: a signal recorded by the end of the judgment ends the run as incomplete, not as the verdict it interrupted; exit 3",
        stored: false, standin: "interrupt-removal", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the verdict", leaves: "incomplete", ..GOOD },
    Case { name: "a caller whose environment holds other pins than the judged commit's workflow",
        shows: "the lane's own recipe: the lane runs under the toolchains and the versions of the native install that the judged commit's workflow states, whatever the caller's environment holds under those names, and under the caller's place of the install",
        stored: false, standin: "caller-pins", said: CREDITED, ..GOOD },
    Case { name: "a workflow that states no pin of DPDK's commit",
        shows: "the lane's own recipe: a pin the judged commit's workflow lacks is no value the caller's environment supplies; exit 2 ahead of the lane's run, which would leave its trace",
        committed: NO_PIN, stored: false, standin: "trace",
        said: "the env block of .github/workflows/agent-checks.yml at the judged commit states no DPDK_COMMIT", ..REFUSED },
    Case { name: "a workflow that states a pin behind a quote that nothing closes",
        shows: "the lane's own recipe: a pin in a form the workflow's reader does not take is refused as a pin the workflow lacks; exit 2 ahead of the lane's run",
        committed: OPEN_PIN, stored: false, standin: "trace",
        said: "the env block of .github/workflows/agent-checks.yml at the judged commit states no NIGHTLY", ..REFUSED },
    Case { name: "a caller whose shell names a start-up file, with no stored lane run",
        shows: "the lane's own recipe: the lane's script is run by a Bash that is not interactive, which runs the file BASH_ENV names ahead of the script's first line; no child of the lane inherits the name, so none runs the caller's file, which would give the lane the caller's step summary back",
        stored: false, standin: "startup-file", said: CREDITED, ..GOOD },
    Case { name: "a caller whose shell names a start-up file, under --mutant",
        shows: "the mutant: the children of a rerun inherit the name of no start-up file",
        standin: "startup-file", said: REJECTION, ..REJECTED },
    Case { name: "a caller whose environment names a lock file outside the copy",
        shows: "one full commit: neither the lane's child nor a rerun's Cargo holds the path of another lock file than its copy's, from which Cargo would resolve the dependencies of a build that a receipt names by the judged commit",
        stored: false, standin: "lock-path", said: REJECTION, ..REJECTED },
    Case { name: "a failure of another test of the target's own harness, beside the selected test that passed",
        shows: "RW3: a rejection from another test's failure: the reproducer's exit states a failed attempt by its summary's count, whichever test failed, and the other test's line holds the row's text; the attempt's outcomes name the other test alone as failed; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(13, Ordering::Relaxed)"],
        said: "the rerun of unit::one ended as a failed attempt whose output reports unit::other as failed and unit::one as passed", ..UNJUDGED },
    Case { name: "the selected test alone failed in a harness that ran a second test",
        shows: "the mutant: a failed attempt whose outcomes name the selected test, and no other, as failed is that test's rejection as before",
        mutant: [OLD, "fetch_add(14, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2", ..REJECTED },
];

/// The rows of the Quint lane at the command line, each over the checkout's own models and
/// records of the catalog, which the built tool lists its runner's cases over. The table's
/// fixture holds no run of the Quint lane, which the lane's own judge credits only with a
/// result of every case of the runner, so each row ends at exit 2: ahead of the lane's
/// judgment, where the arm refuses the row or a stored run that states no revision, or by
/// that judgment of a stored run of another lane, which holds a `results.json` and no more
/// of a Quint lane's run. The outcomes of a row over
/// a judged lane run stand in the arm's unit cases.
#[rustfmt::skip]
const QUINT: &[Case] = &[
    Case { name: "a row of the Quint lane that selects exact tests",
        shows: "one interface a lane: the arm of the Quint lane judges records alone, so a judge of the lane that selects exact tests is refused by that lane's arm; exit 2",
        row: MODEL_EXACT, said: "the judge selects exact tests, which the arm of the job quint does not judge", ..REFUSED },
    Case { name: "a row of the Quint lane with no stored lane run",
        shows: "the Quint arm: it runs no recipe of its lane in a clean copy, so a row of the lane is judged from a stored lane run's evidence alone; exit 2, with the scratch copy removed",
        row: MODEL_ROW, stored: false,
        said: "the arm of the job quint runs no recipe of its lane: name the evidence directory of a stored lane run with EVIDENCE", ..REFUSED },
    Case { name: "the control selected, with no stored lane run",
        shows: "the Quint arm's mutant: the one control of the record that declares the row's replacement in the model at the mutant's path is the row's mutant, so the plan stands and the run ends at the next refusal, the recipe's; exit 2",
        row: MODEL_ROW, stored: false, said: "the arm of the job quint runs no recipe of its lane", ..UNJUDGED },
    Case { name: "the control of a check of what the model reaches selected, with no stored lane run",
        shows: "the Quint arm's mutant: the record's one control declares the row's replacement and, as its outcome, a check that passes, the search that ends with the witness unreached; that outcome is the rejection the row expects, so the plan stands and the run ends at the next refusal, the recipe's; exit 2",
        row: MODEL_REACH, stored: false, said: "the arm of the job quint runs no recipe of its lane", ..UNJUDGED },
    Case { name: "the control missing",
        shows: "RW3: a mutant receipt from a line that no control of the row's record declares: the line stands once in the model and is the replacement of a control of another record; exit 2 ahead of the lane's judgment",
        row: MODEL_MISSING, stored: false,
        said: "no control of the record binder-unlink-only-after-restores-model declares the replacement of the mutant's old text by its new text, and no other, in quint/binder.qnt", ..UNJUDGED },
    Case { name: "the control doubled",
        shows: "RW3: a mutant receipt from an ambiguous line: two controls of the row's record declare the row's replacement, and the arm takes neither; exit 2 ahead of the lane's judgment",
        row: MODEL_DOUBLED, stored: false,
        said: "2 controls of the record coverage-fence-and-acknowledgment-model declare the mutant's replacement in quint/coverage.qnt, coverage-mutant-fence-on-read and coverage-mutant-fence-on-read-order among them", ..UNJUDGED },
    Case { name: "an expected text that the control's line does not hold",
        shows: "RW3: a mutant receipt with no line that holds the text: the row expects another violation than the one its control declares; exit 2 ahead of the lane's judgment",
        row: MODEL_EXPECTS, stored: false,
        said: "does not stand in the line by which the lane's run rejects the mutant: control binder-mutant-release-skips-network: violation UnlinkOnlyAfterRestores", ..UNJUDGED },
    Case { name: "a row of the Quint lane over a stored run that is no run of its lane",
        shows: "RW1: exit 0 on a record the run did not judge: the row is judged through the read-only path of credit with the lane's own judge, which derives no credit of the record from another lane's evidence; exit 2, a tool failure of the lane's judgment",
        row: MODEL_ROW, standin: "quint-results",
        said: "binder-unlink-only-after-restores-model: quint unbound-input: report.json differs from the report derived from the evidence", ..REFUSED },
    Case { name: "the control selected, over a stored run that is no run of its lane",
        shows: "RW3: a mutant receipt with no credited lane run under it: the plan stands, and the control is the mutant's rejection only behind a live judgment that credited the record; exit 2 and no receipt",
        row: MODEL_ROW, standin: "quint-results",
        said: "binder-unlink-only-after-restores-model: quint unbound-input: report.json differs from the report derived from the evidence", ..UNJUDGED },
    Case { name: "a stored run of the Quint lane that was stopped ahead of its results",
        shows: "one full commit: a run whose runner was stopped holds no results.json and states no revision, and the lane's judge ends it as incomplete at any commit whose bound files are the run's, so the arm refuses it ahead of the lane's judgment; exit 2 and no receipt",
        row: MODEL_ROW, standin: "quint-stopped",
        said: "the stored lane run states no revision: it holds no results.json there, which the lane's runner writes at its end", ..REFUSED },
    Case { name: "the control selected, over a stored run that was stopped ahead of its results",
        shows: "one full commit, under --mutant: the plan stands, and the run that states no revision is refused as the live run is; exit 2 and no receipt",
        row: MODEL_ROW, standin: "quint-stopped",
        said: "the stored lane run states no revision: it holds no results.json there", ..UNJUDGED },
];

fn differing(cases: &[Case]) -> Vec<String> {
    let ended = cases.iter().filter_map(|case| difference(case, &ran(case)));
    ended.collect()
}

#[test]
fn each_case_of_the_row_table_ends_as_it_states() {
    let differing = differing(CASES);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

#[test]
fn each_run_in_a_scratch_copy_ends_as_it_states_and_leaves_no_copy() {
    let differing = differing(SCRATCH);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

#[test]
fn each_row_of_the_quint_lane_ends_as_it_states() {
    let differing = differing(QUINT);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

/// RW2: two runs of one row at one commit, each on a lane run in a directory of its own, leave
/// receipts with equal keys, so a key holds no evidence path, time or host; the receipts differ
/// in their `run` alone, and each names the commit. The same holds for two runs from a clean
/// tree, each in a scratch copy of its own, and for two mutant runs.
#[test]
fn two_runs_of_one_row_at_one_commit_hold_equal_keys() {
    let named = |name: &str| {
        let cases = CASES.iter().chain(SCRATCH);
        let mut named = cases.filter(|case| case.name == name);
        let (Some(case), None) = (named.next(), named.next()) else {
            panic!("the tables hold one case named {name}");
        };
        case
    };
    for case in [
        "a record the lane's run credited",
        "exact tests of one cargo target",
        "the lane's recipe in a clean scratch copy",
        "a mutant rejected behind another test's failure, by exact tests",
    ] {
        let case = named(case);
        let runs = [ran(case), ran(case)];
        let receipts = runs.each_ref().map(|run| {
            let receipt = run.receipt.as_deref().expect("the run leaves its receipt");
            json::parse(receipt).expect("a receipt is JSON")
        });
        let key = |receipt: &Value| json::line(member(receipt, "key"));
        assert_eq!(
            runs[0].head, runs[1].head,
            "the fixture's commit is one commit"
        );
        assert_eq!(key(&receipts[0]), key(&receipts[1]), "{}", case.name);
        assert!(!key(&receipts[0]).contains("/tmp/"), "{}", case.name);
        for receipt in &receipts {
            let run = member(receipt, "run");
            assert_eq!(text(member(run, "commit")), runs[0].head);
            assert_eq!(
                text(member(run, "started")).len(),
                "2026-01-01T00:00:00Z".len()
            );
            assert!(matches!(member(run, "seconds"), Value::Float(_)), "{run:?}");
        }
    }
}

/// The comparison tells a run from the case it does not hold: another exit, another text,
/// another receipt, another row or mode, and a receipt whose key holds another detail than
/// the report's.
#[test]
fn a_run_that_departs_from_its_case_differs() {
    let case = CASES[0];
    let run = ran(&case);
    assert_eq!(difference(&case, &run), None);
    for other in [
        Case { exit: 1, ..case },
        Case {
            said: "unit-two: workspace credited",
            ..case
        },
        Case { leaves: "", ..case },
        Case {
            leaves: "mismatch",
            ..case
        },
        Case { row: TWO, ..case },
        Case {
            mutated: true,
            ..case
        },
    ] {
        assert!(difference(&other, &run).is_some(), "{}", other.said);
    }
    let receipt = run.receipt.as_deref().expect("the run leaves its receipt");
    let receipt = Some(receipt.replace("unit::one ... ok", "unit::one ... FAILED"));
    let altered = Ran { receipt, ..run };
    assert!(difference(&case, &altered).is_some());
    let refused = CASES.iter().find(|case| case.name == "an unknown row");
    let refused = refused.expect("the table holds a refused request");
    let run = ran(refused);
    assert_eq!(difference(refused, &run), None);
    assert!(
        difference(
            &Case {
                leaves: "tool-failure",
                ..*refused
            },
            &run
        )
        .is_some()
    );
    assert!(
        difference(
            &Case {
                exit: 0,
                leaves: "credited",
                ..*refused
            },
            &run
        )
        .is_some()
    );
}

/// The fixture follows no link that its recorded input holds. A recorded checkout with a link
/// to a place outside the scratch checkout at a path the fixture reads, at a directory above a
/// path it writes or at the directory of the stand-in lane's evidence ends the fixture at that
/// path; a link at a path the fixture writes is replaced as the entry there; and an edit of
/// recorded evidence whose file is such a link ends at that file. Behind each, the directory
/// outside holds its one file with that file's bytes.
#[test]
fn the_fixture_follows_no_link_of_its_recorded_input() {
    let (Value::Object(checkout), Value::Array(rows)) = (recorded("checkout"), recorded("rows"))
    else {
        panic!("the recorded file holds its checkout and its rows");
    };
    let lane = rows.iter().find(|row| text(member(row, "name")) == RUN);
    let Value::Object(files) = member(lane.expect("the recorded run"), "work") else {
        panic!("the recorded run holds its evidence");
    };
    let link = |target: &str| json::parse(&format!(r#"{{"link": "{target}"}}"#)).expect("a link");
    // The linked path of the checkout, the link's target, and the panic the fixture ends with,
    // `None` for a fixture that replaces the link and stands.
    let linked = [
        (
            "scripts/rust-lane.sh",
            "../../outside/kept",
            Some("scripts/rust-lane.sh is reached through the symbolic link"),
        ),
        (
            "verification/e",
            "../../outside",
            Some("verification/e/ledger.json lies below the symbolic link verification/e"),
        ),
        (
            "fixture",
            "../outside",
            Some("fixture is reached through the symbolic link"),
        ),
        (LEDGER, "../../../outside/kept", None),
    ];
    let scratched = || {
        let (scratch, removed) = CommandLine.scratch();
        let [top, work, outside] = ["checkout", "work", "outside"].map(|name| scratch.join(name));
        for directory in [&top, &work, &outside] {
            fs::create_dir(directory).expect("a scratch directory is made");
        }
        fs::write(outside.join("kept"), "kept\n").expect("the file outside is written");
        (scratch, removed, top, work, outside)
    };
    let untouched = |outside: &Path, path: &str| {
        let held: Vec<_> = fs::read_dir(outside)
            .expect("the directory outside lists")
            .map(|entry| entry.expect("the directory lists").file_name())
            .collect();
        assert_eq!(held, ["kept"], "{path}");
        let kept = fs::read(outside.join("kept")).expect("the file outside reads");
        assert_eq!(kept, b"kept\n", "{path}");
    };
    let ended = |building: &dyn Fn()| {
        let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(building));
        ended.err().map(|refused| {
            let said = refused.downcast_ref::<String>().cloned();
            said.unwrap_or_else(|| "a panic with no sentence".to_owned())
        })
    };
    for (path, target, refusal) in linked {
        let (scratch, _removed, top, _, outside) = scratched();
        let mut checkout = checkout.clone();
        checkout.insert(path, link(target));
        let said = ended(&|| {
            built(&GOOD, &top, &scratch.join("git"), &checkout, files);
        });
        match (refusal, &said) {
            (Some(refusal), Some(said)) => assert!(said.contains(refusal), "{path}: {said}"),
            (None, None) => {
                let written = fs::symlink_metadata(top.join(path)).expect("the entry stands");
                assert!(written.is_file(), "{path}: a file replaces the link");
            }
            _ => panic!("{path}: the fixture ended with {said:?}"),
        }
        untouched(&outside, path);
    }
    let (_scratch, _removed, _, work, outside) = scratched();
    let mut files = files.clone();
    files.insert("e/run.txt", link("../../outside/kept"));
    plant(&work, &files).expect("the recorded evidence is written");
    let said = ended(&|| edited(&work, FAILED)).expect("an edit through a link is refused");
    let by_read = said.contains("e/run.txt is reached through the symbolic link");
    assert!(by_read, "the edit refuses the link: {said}");
    untouched(&outside, "e/run.txt");
}
