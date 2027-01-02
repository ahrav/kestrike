//! The cases of the command `row` at the command line: one table over one fixture family. Each
//! case builds a checkout from the recorded credit checkout with one verification ledger and
//! its project files, commits it, writes the recorded evidence of the workspace lane's credited
//! run into an evidence directory, changes that evidence as the case states, and runs the
//! lane's receipt step, the built tool's `credit`, which saves the lane's receipt there. Over
//! the one commit that holds the Quint declaration as a link, `credit` ends in the admission's
//! crash and saves none, and the case's row runs over the evidence directory as that leaves
//! it. It then
//! runs the built tool's `row` on a row of the ledger. A case states the need it shows or the
//! falsifier it refutes, the run's exit, a part of the detail line or of the refusal, and the
//! receipt the run leaves.
//!
//! The checkout's lane script is a stand-in of the lane's recipe: started as the lane in a
//! clean copy, it holds the copy to its commit, the home directory and the evidence directory
//! to the copy's own, and writes the recorded evidence. A stand-in Cargo on the search path
//! answers the reproducer, and the test executable it names passes or fails each test by the
//! text the mutant's target holds in the copy, so a mutant run is a function of the one line
//! the command changed. The cases of [`super::row_selection`] run on this fixture with a
//! workspace of three packages in the checkout and the host's Cargo in the stand-in's place.
//!
//! A row of the Quint lane builds its checkout over the checkout's own Quint models, the lane's
//! expected outcomes and three records of the catalog as well, so the built tool lists its
//! runner's cases as the tree declares them and a row's control is a case of the tree.
//!
//! Every case holds the run to its one write: the checkout's files, its index, the evidence
//! and the caller's home directory
//! stand as they stood, the temporary directory holds no scratch copy, the repository lists
//! its one worktree, and the receipts' directory holds the one receipt or nothing, or, where
//! the run refuses that directory, the file that stood there. The
//! repository's Git directory stands outside the checkout, so a place inside it is refused as
//! the Git directory's own. A stand-in Git first on the search path passes each call on to
//! Git, and can send the command a signal while it adds a scratch copy.

use std::any::Any;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use kestrike_tools::python::hexdigest;

use super::json::{self, Object, Value};
use super::pointer::{QUINT_JOB, REAL};
use super::runner::{Seam, beneath, document, git, manifests, plant, planted, snapshot};
use super::{CREDIT, CommandLine, row_long_run, row_selection};
use crate::pre_push_checks::push::BINARY;
use crate::stand_in::executable;

const LEDGER: &str = "verification/e/ledger.json";
const STATEMENT: &str = "verification/e/statements.md";
const TARGET: &str = "crates/replay/src/lib.rs";
/// The recorded row of `credit` whose evidence the fixture's lane run holds.
const RUN: &str = "credit-workspace";
const PEAK: (&str, &str, &str) = (
    "e/peak-rss.txt",
    "replay-0a1b2c3d4e5f6a7b\texit 0\t32768\n",
    "replay-0a1b2c3d4e5f6a7b\texit 0\t32768\t32768\n",
);
/// The lab step's log that the fixture's lane run holds beside the recorded evidence: the passing
/// line of the one case that the stand-in lane's `LAB_CASES` lists and, as its last line, the line
/// by which the lane says that each of its lab commands returned 0.
const LAB: (&str, &str) = (
    "e/lab-test.txt",
    "test lab::one ... ok\nlab commands ended: every command returned 0\n",
);
/// The words every judge of the fixture's ledger opens with.
const OPENING: &str = "scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json";
/// The mutant of the fixture's rows: the one line of the target that the stand-in test
/// executable reads, and the line that fails the first row's test with the row's text.
const OLD: &str = "fetch_add(1, Ordering::Relaxed)";
const NEW: &str = "fetch_add(2, Ordering::Relaxed)";
pub(super) const WORKFLOW: &str = ".github/workflows/agent-checks.yml";
/// The census's declaration, and the committed change of it under which its first surface
/// names a source that the judged commit lacks, [`SOURCE`]: the census then refuses the
/// surface for a commit's own files, and passes it where the checkout holds a file at the
/// path with the text [`SUPPLIED`].
const CENSUS: &str = "verification/atomics/census.json";
const SOURCE: &str = "crates/replay/src/later.rs";
const LATER_SOURCE: &[Edit] = &[(
    CENSUS,
    "\"surface\": \"bind/wc job dispenser\",\n      \"path\": \"crates/replay/src/lib.rs\"",
    "\"surface\": \"bind/wc job dispenser\",\n      \"path\": \"crates/replay/src/later.rs\"",
)];
const SUPPLIED: &str = "pub fn next() -> u64 {\n    COUNTER.fetch_add(1, Ordering::Relaxed)\n}\n";
/// The file of the work directory that a link of the judged commit leads to, outside the
/// commit.
const PART: &str = "part.sh";
/// The `env` block of the fixture's workflow: the lane's pins that are values, and a place of
/// the workflow's own host.
const PINS: &str = "env:\n  STABLE: \"1.99.0\"\n  NIGHTLY: \"nightly-2026-07-27\"\n  SPDK_COMMIT: 44b23be7\n  SPDK_VERSION: \"25.5.1\"\n  DPDK_COMMIT: cf36799c\n  DPDK_VERSION: \"25.03.0\"\n  SPDK_PKG_CONFIG_PATH: /opt/spdk/lib/pkgconfig\n";
/// What the caller's environment holds beside the fixture's own under a value of
/// `ROW_STANDIN`: under `caller-pins` a toolchain and a version of the native install that the
/// workflow does not state, and a place of the caller's host; under `long-run` counts of Cargo's
/// jobs and of test threads that the workflow does not state; under `startup-file` the
/// start-up file of a shell, [`STARTUP`], under both names by which a shell is given one;
/// under `lock-path` the path of a lock file outside every scratch copy; under
/// `build-directory` a build directory of Cargo's outside every scratch copy; under
/// `caller-build` a toolchain that the workflow does not state, a level of the dev profile
/// that the lane does not build at, and settings of the test profile, whose values Cargo takes
/// over the dev profile's for a test build, that turn the optimizer up and the debug
/// assertions and the overflow checks off; under `caller-terminal` the settings of Cargo's terminal
/// under which Cargo colors its lines, prints no header and no test name, and prints each
/// header as a command line; under `git-dir` the Git directory of another repository, a valid
/// one with a commit of its own, and under `git-stores` that repository's directory as the
/// common directory and its object store; under `tmp-in-evidence` a temporary directory that
/// stands inside the stored evidence directory, which the fixture makes there; under
/// `open-above-tmp` and `sticky-above-tmp` a temporary directory of the caller's alone in a
/// directory `open` of the work directory that every user can write, with no sticky bit and
/// with one; under `library-tmp-in-evidence` and `library-tmp-in-git` a temporary directory
/// inside the stored evidence directory and inside the repository's Git directory, in an
/// environment that the command is given through the library, in this process, whose own
/// temporary directory is another; under
/// `git-trace` and `git-events` a trace variable of Git's that names a file in the receipts'
/// directory, and under `git-trace-stderr` one that sends the trace to standard error; under
/// `xdg-trace` a directory of configuration files, below which the fixture writes a Git
/// configuration that names a file of the receipts' directory as the target of the event
/// trace, and so under `quint-traced`, which also holds what `quint-results` gives a stored
/// run.
const CALLER: [(&str, &str, &str); 33] = [
    ("long-run", "CARGO_BUILD_JOBS", "9"),
    ("long-run", "RUST_TEST_THREADS", "9"),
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
    ("build-directory", "CARGO_BUILD_BUILD_DIR", "{work}/build"),
    ("caller-build", "RUSTUP_TOOLCHAIN", "0.0.0"),
    ("caller-build", "CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
    ("caller-build", "CARGO_PROFILE_TEST_OPT_LEVEL", "3"),
    (
        "caller-build",
        "CARGO_PROFILE_TEST_DEBUG_ASSERTIONS",
        "false",
    ),
    (
        "caller-build",
        "CARGO_PROFILE_TEST_OVERFLOW_CHECKS",
        "false",
    ),
    ("caller-terminal", "CARGO_TERM_COLOR", "always"),
    ("caller-terminal", "CARGO_TERM_QUIET", "true"),
    ("caller-terminal", "CARGO_TERM_VERBOSE", "true"),
    ("git-dir", "GIT_DIR", "{work}/other/.git"),
    ("git-stores", "GIT_COMMON_DIR", "{work}/other/.git"),
    (
        "git-stores",
        "GIT_OBJECT_DIRECTORY",
        "{work}/other/.git/objects",
    ),
    ("tmp-in-evidence", "TMPDIR", "{work}/e/tmp"),
    ("open-above-tmp", "TMPDIR", "{work}/open/tmp"),
    ("sticky-above-tmp", "TMPDIR", "{work}/open/tmp"),
    ("library-tmp-in-evidence", "TMPDIR", "{work}/e/tmp"),
    ("library-tmp-in-git", "TMPDIR", "{git}/tmp"),
    ("git-trace", "GIT_TRACE", "{out}/trace.txt"),
    ("git-events", "GIT_TRACE2_EVENT", "{out}/events.json"),
    ("git-trace-stderr", "GIT_TRACE", "true"),
    ("xdg-trace", "XDG_CONFIG_HOME", "{work}/xdg"),
    ("quint-traced", "XDG_CONFIG_HOME", "{work}/xdg"),
    ("absent-evidence", "EVIDENCE", "{work}/none"),
    ("file-evidence", "EVIDENCE", "{work}/bin/git"),
    ("bare-evidence", "EVIDENCE", "{work}/bin"),
];
/// The start-up file of the caller's shell: a shell that runs it leaves a file in the
/// receipts' directory and exports the caller's step summary, which no child of the command
/// may hold.
const STARTUP: &str =
    ": > '{out}/a-child-ran-the-start-up-file'\nexport GITHUB_STEP_SUMMARY='{work}/summary.md'\n";
/// A Cargo configuration file whose `env` table holds the path of a lock file under Cargo's
/// own name for it, as a string.
const ENV_LOCK: &str = "[env]\nCARGO_RESOLVER_LOCKFILE_PATH = \"/elsewhere/Cargo.lock\"\n";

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
const ABSENT: &str = "e-names-a-record-the-catalog-lacks";
const ASSUMES: &str = "e-assumes-the-interpreter";
const ASSUMES_NONE: &str = "e-assumes-no-record";
const ASSUMES_PROVED: &str = "e-assumes-while-proved";
const ASSUMES_TEXT: &str = "e-assumes-in-a-text";
const ASSUMES_ENTRIES: &str = "e-assumes-an-id-of-two-entries";
const ASSUMES_ROOTED: &str = "e-assumes-an-id-with-a-rooted-part";
const ASSUMES_SLASH: &str = "e-assumes-an-id-that-opens-with-a-slash";
const NO_PROJECT: &str = "e-names-a-project-no-commit-holds";
const NO_MUTANT: &str = "e-holds-no-mutant";
const NAMED: &str = "e-names-its-project";
const UNFROZEN: &str = "e-names-an-unfrozen-project";
const UNTRACKED: &str = "e-states-an-untracked-file";
const OTHER_ARM: &str = "e-names-a-lane-with-no-arm";
const FORMLESS: &str = "e-holds-a-judge-of-no-form";
const SLASHED: &str = "e-names-a-directory-of-its-target-s-name";
const EXPECT_CONTROL: &str = "e-expects-a-control-character";
const EXPECT_LINE_SEPARATOR: &str = "e-expects-a-line-separator";
const EXPECT_PARAGRAPH_SEPARATOR: &str = "e-expects-a-paragraph-separator";
const EXPECT_PLACE: &str = "e-expects-a-place-in-the-copy";
const EXPECT_ID: &str = "e-expects-its-test-s-id";
const EXPECT_SPACED: &str = "e-expects-a-text-that-opens-with-a-space";
const EXPECT_REPLACED: &str = "e-expects-the-replacement-character";
const EXPECT_ROOTED: &str = "e-expects-a-text-that-opens-with-a-slash";
const EXPECT_OTHER: &str = "e-expects-another-test-s-id";
const OF_BINARY: &str = "e-selects-tests-of-a-binary";
const OF_OTHER: &str = "e-selects-a-test-that-another-target-passes";
const DASHED: &str = "e-names-a-target-with-a-dash";
const OF_MEMBER: &str = "e-selects-a-test-of-a-target-whose-name-a-second-package-bears";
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
const CHECKED_ROW: &str = "e-identity-gates-every-owner-mutation";
const CHECKED: &str = "exact-identity-gates-every-owner-mutation";
const CHECKED_FILES: [&str; 2] = ["tla/Identity.tla", TLC_REGISTRY];
/// The registry that declares the TLA+ tools jar, which the TLC lane's judge and the Quint lane's read.
const TLC_REGISTRY: &str = "verification/tlc/expected.json";
const CHECKED_JOB: &str = "  tlc:\n    timeout-minutes: 30\n    steps:\n      - name: Run the lane\n        run: timeout --kill-after=30s 10m bash scripts/rust-lane.sh tlc pr\n      - name: Credit the lane\n        if: always()\n        run: bash scripts/tool.sh verify-receipts credit --job tlc --module pr --receipt evidence/receipt.json --evidence evidence\n      - name: Upload the evidence\n        if: always()\n        uses: actions/upload-artifact@v4\n        with:\n          if-no-files-found: error\n";
const BINDER: &str = "binder-unlink-only-after-restores-model";
const COVERAGE: &str = "coverage-fence-and-acknowledgment-model";
const HANDSHAKE: &str = "q1-handshake-reachable-actions-and-outcomes";
pub(super) const CATALOG: &str = "verification/obligations.json";
/// The Quint lane's declaration of pins and blocked cases, which the lane's judge and the
/// admission read by this path in the checkout.
const EXPECTED: &str = "verification/quint/expected.json";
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
/// The values of the stand-in under which the judged commit holds three entries by names that
/// are no plain text of a path, in a directory of their own, [`ODD_DIRECTORY`]: a file whose
/// name holds a tab, a file whose name holds a byte that is no UTF-8 and a link under a name
/// with a tab. `odd-names` leaves the checkout as the commit has it, and `raw-names` has the
/// repository's Git print a name as its bytes, with no quoting. Three change one entry behind
/// the commit: `odd-bytes` rewrites the first file behind a clean filter that gives Git the
/// commit's bytes for it, `odd-mode` sets the execute bit of the second in a repository that
/// reads no such bit, and `odd-link` leads the link elsewhere.
const ODD: [&str; 5] = [
    "odd-names",
    "raw-names",
    "odd-bytes",
    "odd-mode",
    "odd-link",
];
const ODD_DIRECTORY: &str = "verification/e/odd";
const TABBED: &[u8] = b"a\tb.md";
const NO_TEXT: &[u8] = b"a\xffb.md";
const LINKED: &[u8] = b"l\tk";
const ASSUMED: &str = r#"["one caller", "verification/obligations.json, record ledger-one"]"#;
/// An assumption whose id holds a `/` behind a `:`, which the reading of a detail's words
/// takes as the start of an absolute path, and the catalog with the record of another job
/// under that id; and an assumption whose id opens with `/`.
const ROOTED: &str = r#"["verification/obligations.json, record ledger:/one"]"#;
const ROOTED_ID: &[Edit] = &[(
    "verification/obligations.json",
    "\"id\": \"ledger-one\"",
    "\"id\": \"ledger:/one\"",
)];
const SLASHED_ID: &str = r#"["verification/obligations.json, record /ledger-one"]"#;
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
/// another job and one on a record that the catalog lacks, three that assume a record, one whose assumptions are a text, one that
/// assumes an id of two entries, one that assumes an id with a rooted part behind a colon and
/// one that assumes an id that opens with `/`, one whose
/// mutant holds no expected text, two whose judge names its project file and one that names a
/// project file no commit holds, one whose statement file no commit holds, one of a lane no
/// arm serves, one whose judge holds a word that is none of the form, one whose project file
/// names a directory of the target's name, and eight whose mutant expects a text that no
/// rejection may rest on: one with a control character, one with the line separator and one
/// with the paragraph separator, one that the copy's own path completes,
/// one that is part of its test's id, one that opens with a space, one with the
/// replacement character and one that opens with a slash; one whose mutant expects the id of a test that the stand-in harness
/// runs beside the selected one; one that selects a test of the package's binary; one that
/// selects, in the package's integration test, a test that its library alone holds; one
/// that names that integration test with a `-` where its name holds a `_`; one that
/// selects the integration test's own test in it; and the two of [`row_selection`], whose
/// mutant's target is the step's source, under a project file of their own. Behind
/// them stand the rows of the Quint lane, each with its own mutant, the row of the TLC lane and
/// the three of [`row_long_run`].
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
        plain(ABSENT, record(ABSENT, "no-such-record")),
        assumes(ASSUMES, "sampled", ASSUMED),
        assumes(ASSUMES_NONE, "sampled", UNRESOLVED),
        assumes(ASSUMES_PROVED, "proved", ASSUMED),
        assumes(ASSUMES_TEXT, "sampled", r#""one caller""#),
        assumes(ASSUMES_ENTRIES, "sampled", TWO_ENTRIES),
        assumes(ASSUMES_ROOTED, "sampled", ROOTED),
        assumes(ASSUMES_SLASH, "sampled", SLASHED_ID),
        plain(NO_PROJECT, project(NO_PROJECT, "verification/none.yaml")),
        plain(NO_MUTANT, record(NO_MUTANT, "unit-one"))
            .replace(r#""expect": "the counter moved by 2""#, r#""expect": """#),
        plain(SLASHED, project(SLASHED, PROJECTS[3].0)),
        expects(EXPECT_CONTROL, r"moved\u0000by"),
        expects(EXPECT_LINE_SEPARATOR, r"moved\u2028by 2"),
        expects(EXPECT_PARAGRAPH_SEPARATOR, r"moved\u2029by 2"),
        expects(EXPECT_PLACE, "moved by 2 in /"),
        expects(EXPECT_ID, "unit::one"),
        expects(EXPECT_SPACED, " moved by 2"),
        expects(EXPECT_REPLACED, r"moved\ufffdby 2"),
        expects(EXPECT_ROOTED, "/src/lib.rs:6:5"),
        expects(EXPECT_OTHER, "unit::other"),
        plain(OF_BINARY, tests(OF_BINARY, "--test unit::one"))
            .replace("--target lib", "--target replay-tool"),
        plain(NAMED, project(NAMED, PROJECTS[1].0)),
        plain(UNFROZEN, project(UNFROZEN, PROJECTS[2].0)),
        plain(UNTRACKED, record(UNTRACKED, "unit-one")).replace(STATEMENT, LATER),
        plain(OTHER_ARM, record(OTHER_ARM, "unit-one"))
            .replace("--job workspace", "--job genmc --module pr"),
        plain(FORMLESS, record(FORMLESS, "unit-one;id")),
        plain(OF_OTHER, tests(OF_OTHER, "--test unit::one"))
            .replace("--target lib", "--target replay_it"),
        plain(DASHED, tests(DASHED, "--test it::binds"))
            .replace("--target lib", "--target replay-it"),
        plain(OF_MEMBER, tests(OF_MEMBER, "--test it::binds"))
            .replace("--target lib", "--target replay_it"),
        plain(
            row_selection::EXACT,
            format!(
                "--project {} {}",
                row_selection::PROJECT.0,
                tests(row_selection::EXACT, "--test unit::one")
            ),
        )
        .replace(TARGET, row_selection::STEP),
        plain(
            row_selection::RECORD,
            project(row_selection::RECORD, row_selection::PROJECT.0),
        )
        .replace(TARGET, row_selection::STEP),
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
        plain(CHECKED_ROW, record(CHECKED_ROW, CHECKED))
            .replace("--job workspace", "--job tlc --module pr"),
        plain(
            row_long_run::ROW,
            record(row_long_run::ROW, row_long_run::RECORD),
        )
        .replace("--job workspace", "--job long-run"),
        expects(row_long_run::WORDED, "endures")
            .replace("--job workspace", "--job long-run")
            .replace("--record unit-one", "--record long-run-holds"),
        plain(
            row_long_run::EXACT,
            tests(row_long_run::EXACT, "--test camp::endures"),
        )
        .replace("--job workspace", "--job long-run")
        .replace("--target lib", "--target replay_it"),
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
/// of the native install; with `ROW_STANDIN=caller-terminal` it requires Cargo's terminal
/// settings in the plain form under which the lane's listing and run read as the hosted
/// job's, where another value leaves a file that names the setting and the value; a lane that holds one of the five variables by which a caller points Git at another repository, or the path of a lock file or a build directory of
/// Cargo's in its environment leaves
/// a file in the receipts' directory that says so; a lane that is handed a value of a Cargo
/// profile leaves a file there that names the variable, and it then exports the three values
/// of the dev profile in the words of the lane's script and leaves a file where its
/// environment holds another value of a profile than those three; with `ROW_STANDIN=interrupt` it sends
/// SIGTERM to the command that started the lane's step, the parent of the `timeout` that runs
/// this script, and waits to be stopped, and with `ROW_STANDIN=edit-interrupt` it first adds a
/// line to the lane's script of the copy it runs in, and with `ROW_STANDIN=move-head-interrupt`
/// it first adds an empty commit to the checkout that the command judges; with `ROW_STANDIN=kill-lane` it writes
/// the evidence and then ends its own shell with SIGKILL, a signal that the command neither
/// sent nor recorded; with `ROW_STANDIN=link-tmp` it writes the evidence and puts a link to
/// another directory in the place of its temporary directory, and the lane's next step then
/// leaves a file in the receipts' directory, and so with `ROW_STANDIN=link-home` for its home
/// directory; with `ROW_STANDIN=move-copy` it writes the evidence, moves the worktree it runs in
/// out of the scratch copy and leaves a link to it at its name; with `ROW_STANDIN=trace` it leaves a file in the
/// receipts' directory, so a case that holds that directory to its one receipt shows that the
/// lane did not run, and so it does under `second-member`, and under `home-lock`, `ancestor-lock` and `unread-config`,
/// and under `home-env-lock`, `ancestor-env-lock`, `committed-env-lock` and `formless-env`,
/// the seven under which no lane may run; with `ROW_STANDIN=move-head` it adds an empty commit to the checkout the
/// command judges, which changes no file and no index entry, and writes the evidence; with
/// `ROW_STANDIN=move-copy-head` it adds such a commit to the scratch copy it runs in, and with
/// `ROW_STANDIN=move-receipts` it moves the receipts' directory aside and puts in its place a
/// link to the checkout, so that a path through that directory leads into the checkout from
/// then on; with
/// `ROW_STANDIN=edit-copy` it adds a line to the lane's script of that copy, a tracked file
/// that no receipt binds: a registry edited there is refused by the credit path already,
/// whose receipt binds the registries, so the case of the copy's tracked files edits the script.
/// Where the copy holds a link at `scripts/part.sh`, the stand-in sources it ahead of the
/// evidence and ends with no evidence where that fails, so a lane run through such a link
/// rests on the bytes that the link leads to.
/// With `ROW_STANDIN=move-receipts-inside` it moves the receipts' directory into a new
/// directory `moved` of the checkout that the command judges, and leaves a link to the moved
/// directory at the old name, so that a path through that name leads to the same directory,
/// now inside the checkout.
/// Behind its first two lines, the tree's bound and the list of the lab cases, it holds the two
/// arrays in which the lane's script holds what its
/// two builds of library test targets leave out, the first on two lines.
const LANE: &str = r#"LIBRARY_TREE_PEAK_MIB=128
LAB_CASES=lab::one
library=(--exclude replay-guest
  --exclude replay-step)
tools_library=(--exclude replay-step)
case "${1-}:${ROW_STANDIN-}" in
  workspace:trace | workspace:second-member) : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-ran" ;;
  workspace:home-lock | workspace:ancestor-lock | workspace:unread-config \
    | workspace:home-env-lock | workspace:ancestor-env-lock | workspace:committed-env-lock \
    | workspace:formless-env)
    : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-ran-under-a-configuration-it-did-not-rule-out" ;;
  summary:link-tmp) : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/a-step-ran-behind-the-linked-tmp" ;;
  summary:link-home) : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/a-step-ran-behind-the-linked-home" ;;
  workspace:interrupt)
    read -r _ _ _ judge _ < "/proc/$PPID/stat"
    kill -TERM "$judge"
    sleep 600 ;;
  workspace:edit-interrupt)
    printf '# a line behind the judged commit\n' >> scripts/rust-lane.sh || exit 1
    read -r _ _ _ judge _ < "/proc/$PPID/stat"
    kill -TERM "$judge"
    sleep 600 ;;
  workspace:move-head-interrupt)
    git -C "${PWD%/tmp/verify-receipts-row-*/tree}/checkout" -c user.name=lane -c user.email=lane@example.invalid \
      commit -q --allow-empty -m "a commit behind the run's start" || exit 1
    read -r _ _ _ judge _ < "/proc/$PPID/stat"
    kill -TERM "$judge"
    sleep 600 ;;
  tlc:stray-model)
    printf 'a model that no commit holds\n' > "${PWD%/tmp/verify-receipts-row-*/tree}/checkout/tla/Stray.tla" || exit 1
    kill -KILL "$$" ;;
  tlc:kill-tlc) kill -KILL "$$" ;;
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
    if [ "${ROW_STANDIN-}" = caller-terminal ]; then
      for setting in COLOR=never QUIET=false VERBOSE=false; do
        eval "held=\${CARGO_TERM_${setting%%=*}-}"
        [ "$held" = "${setting#*=}" ] && continue
        : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-held-CARGO_TERM_${setting%%=*}-as-$held"
        exit 1
      done
    fi
    [ -z "${GITHUB_STEP_SUMMARY-}" ] || exit 1
    [ -z "${GIT_DIR-}${GIT_WORK_TREE-}${GIT_INDEX_FILE-}${GIT_COMMON_DIR-}${GIT_OBJECT_DIRECTORY-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-held-a-repository-variable-of-git"
    [ -z "${CARGO_RESOLVER_LOCKFILE_PATH-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-held-the-path-of-a-lock-file"
    [ -z "${CARGO_BUILD_BUILD_DIR-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-held-a-build-directory-of-the-caller"
    for held in $(env | sed -n 's/^\(CARGO_PROFILE_[A-Z0-9_]*\)=.*/\1/p'); do
      : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-was-handed-$held"
    done
    export CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only
    export CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=$CARGO_PROFILE_DEV_DEBUG
    [ "$(env | grep '^CARGO_PROFILE_' | sort | tr '\n' ' ')" = "CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=line-tables-only CARGO_PROFILE_DEV_DEBUG=line-tables-only CARGO_PROFILE_DEV_OPT_LEVEL=1 " ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/the-lane-built-under-another-profile-than-its-own"
    [ -z "$(git status --porcelain)" ] || exit 1
    [ ! -L scripts/part.sh ] || . scripts/part.sh || exit 1
    mkdir -p "$EVIDENCE" && git rev-parse HEAD > "$EVIDENCE/commit.txt" && cp fixture/e/* "$EVIDENCE"/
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
    fi
    if [ "${ROW_STANDIN-}" = move-receipts ]; then
      out="${PWD%/tmp/verify-receipts-row-*/tree}/out"
      mv "$out" "$out-aside" && ln -s "${PWD%/tmp/verify-receipts-row-*/tree}/checkout" "$out" || exit 1
    fi
    if [ "${ROW_STANDIN-}" = move-receipts-inside ]; then
      out="${PWD%/tmp/verify-receipts-row-*/tree}/out"
      inside="${PWD%/tmp/verify-receipts-row-*/tree}/checkout/moved"
      mkdir "$inside" && mv "$out" "$inside/out" && ln -s "$inside/out" "$out" || exit 1
    fi
    [ "${ROW_STANDIN-}" != kill-lane ] || kill -KILL "$$"
    if [ "${ROW_STANDIN-}" = link-tmp ]; then
      rmdir "$TMPDIR" && ln -s "${PWD%/tmp/verify-receipts-row-*/tree}/work" "$TMPDIR" || exit 1
    fi
    if [ "${ROW_STANDIN-}" = link-home ]; then
      rmdir "$HOME" && ln -s "${PWD%/tmp/verify-receipts-row-*/tree}/work" "$HOME" || exit 1
    fi
    if [ "${ROW_STANDIN-}" = move-copy ]; then
      moved="${PWD%/tmp/verify-receipts-row-*/tree}/moved"
      mv "$PWD" "$moved" && ln -s "$moved" "$PWD" || exit 1
    fi ;;
esac
"#;

/// The stand-in Git: Git itself, behind a file that it leaves in the receipts' directory where
/// its environment holds the name of a shell's start-up file, and behind a SIGTERM to the command that starts it where
/// `ROW_STANDIN=interrupt-copy` and the call adds a worktree, or `ROW_STANDIN=interrupt-removal`
/// and the call removes one; under `interrupt-second-copy` and `interrupt-second-removal` it
/// sends the signal at the second such call of a run and not at the first, which leaves a
/// directory in the temporary directory that the second takes away; with `ROW_STANDIN=spoil-copy` it leaves a file in the worktree it
/// added, and with `ROW_STANDIN=standing-home` a directory `home` beside it, open to its owner
/// alone, where the lane's recipe makes its home; with `ROW_STANDIN=interrupt-closing` it
/// sends the SIGTERM at the second reading of the index's marks, which is the closing
/// comparison's: the first leaves a directory in the temporary directory, and the second
/// takes it away. At that second reading `ROW_STANDIN=cut-closing` sends the SIGTERM to the
/// command and then to the stand-in itself, which so ends as a Git that the same signal
/// reached, with no entry read, and `ROW_STANDIN=fail-closing` sends none and ends at exit 1.
/// `ROW_STANDIN=cut-listing` does what `cut-closing` does at the second listing of the
/// entries that Git does not track, which is the closing one.
/// With `ROW_STANDIN=interrupt-opening` it sends the SIGTERM where the command reads the commit
/// that `HEAD` names, ahead of every read of the checkout's files in a run, and
/// `ROW_STANDIN=cut-opening` sends it there to the command and then to the stand-in itself.
/// `ROW_STANDIN=cut-comparison` does the same where the command compares the `HEAD` of a scratch
/// copy with the judged commit.
const GIT: &str = r#"#!/bin/sh
git=$(PATH=/usr/bin:/bin command -v git)
[ -z "${BASH_ENV-}${ENV-}" ] || : > "${0%/work/bin/git}/out/git-held-a-start-up-file"
case "${ROW_STANDIN-}: $* " in
  interrupt-opening:*" rev-parse --verify HEAD^{commit} "*) kill -TERM "$PPID" ;;
  cut-opening:*" rev-parse --verify HEAD^{commit} "* | cut-comparison:*" rev-parse HEAD "*"^{commit} "*)
    kill -TERM "$PPID"; kill -TERM "$$" ;;
  interrupt-copy:*" worktree add "*) kill -TERM "$PPID" ;;
  interrupt-removal:*" worktree remove "*) kill -TERM "$PPID" ;;
  interrupt-second-copy:*" worktree add "* | interrupt-second-removal:*" worktree remove "*)
    mkdir "$TMPDIR/first" 2> /dev/null || { rmdir "$TMPDIR/first"; kill -TERM "$PPID"; } ;;
  spoil-copy:*" worktree add "*)
    "$git" "$@" || exit
    eval "place=\${$(($# - 1))}"
    : > "$place/stray.txt"
    exit 0 ;;
  standing-home:*" worktree add "*)
    "$git" "$@" || exit
    eval "place=\${$(($# - 1))}"
    mkdir -m 700 "${place%/tree}/home"
    exit 0 ;;
  interrupt-closing:*" ls-files -v "*)
    mkdir "$TMPDIR/closing" 2> /dev/null || { rmdir "$TMPDIR/closing"; kill -TERM "$PPID"; } ;;
  cut-closing:*" ls-files -v "* | cut-listing:*" ls-files --others "*)
    mkdir "$TMPDIR/closing" 2> /dev/null || { rmdir "$TMPDIR/closing"; kill -TERM "$PPID"; kill -TERM "$$"; } ;;
  fail-closing:*" ls-files -v "*)
    mkdir "$TMPDIR/closing" 2> /dev/null || { rmdir "$TMPDIR/closing"; exit 1; } ;;
esac
exec "$git" "$@"
"#;

/// The stand-in Cargo: its version, the one package of the working directory's tree with its
/// three targets (a library with its doctests off, a binary and an integration test), which
/// it lists under the toolchain that the fixture's workflow states as `STABLE` and under no
/// other, and a
/// build that requires the directory of its artifacts and the directory of its intermediate
/// units beside that tree, under both of Cargo's names, and the lane's build: the toolchain
/// that the fixture's workflow states as `STABLE` and the lane's three values of the dev
/// profile; it
/// fails where the target's line
/// holds the step 7, and else puts the stand-in test executable there; with
/// `ROW_STANDIN=trace` a build leaves a file in the receipts' directory, so a case that holds
/// that directory to its one receipt shows that no rerun was built. Three values of
/// `ROW_STANDIN` give the package other targets: `binary-alone` a binary of the package's name
/// and no library, `library-renamed` a library of another name beside an integration test of
/// the package's name, and `dashed-target` the integration test under a name with a `-`.
/// Under `library-renamed` and `dashed-target` a build is of the target its words name, as
/// Cargo takes them: `--lib` builds the library, under `library-renamed` the library
/// `replay_core` with a test executable of that name, `--test` with the integration test's
/// own name builds that test, and `--test` with another name, the underscored name of the
/// dashed test among them, fails as a target the package lacks.
/// Under `second-member` the workspace holds a second package, `replay-guest`, whose library
/// Cargo does not test and whose integration test bears the name of the first package's,
/// which the first package builds under a feature alone; under `second-member-apart` the
/// second package's integration test bears a name of its own, `guest_it`, and the first
/// package builds its own under no feature. Under `spoil-target` the second listing of a run that the
/// command
/// asks with no dependencies, the one in the mutant's own copy, adds a line to the target of the
/// fixture's mutant, in the copy
/// it runs in; the reproducer's own listing adds none. In a scratch copy that listing fails where
/// its build directory does not stand by then as one of the caller's alone. Under `link-target` that same listing
/// makes the target a second name of the checkout's own file. Under four values that listing
/// leaves an entry beside the copy's worktree, at a name that the command gives a later child:
/// under `link-output` a link to the checkout's lane script at the standard output of the
/// lane's first build, under `second-output` a second name of that script at the standard error
/// of the first rerun, under `link-run` a link to the evidence at that rerun's directory, and
/// under `link-build` a link to the caller's home directory at the build directory. Under
/// `link-tree` the second such listing of a run, the one in the mutant's own copy, moves the
/// worktree it runs in out of the copy and leaves a link to it at its name. Under
/// `swap-registration` the first such listing moves the directory that Git keeps for its
/// worktree out of the checkout's Git directory and leaves a copy of it at its name. Under
/// `lose-tree` that listing moves the worktree out of the copy and leaves nothing at its name.
/// A build is asked over the workspace's packages, with `--workspace` and no `-p`, and fails
/// otherwise; under `long-run`, the value of [`row_long_run`], it is asked by the one argument
/// list of a rerun over the package `replay` alone, held whole, and names that package's test executable
/// alone. Every other build names two test executables of the target's kind and name, each by
/// the identity of its package as the metadata states it: first that of a sibling package
/// `replay-guest`, a program that fails every call, and then the package's own, so a rerun
/// that took a test executable by its place, or by its target alone, ends with no verdict.
/// A build with no words for Cargo's messages is one of the lane's selections of library
/// tests: it adds its words as a line to the file `selections` of the build directory and
/// builds nothing. The reproducer's build of a library's test then requires that file to
/// hold the lane's two builds, in the lane's order, with the exclusions that the stand-in
/// lane script states, and its build of another target requires no such file; a file in the
/// receipts' directory says where either found otherwise.
/// Under `twice-built` the build names the package's own test executable twice, and under
/// `unnamed-package` the metadata states no identity of the package.
/// Started in a scratch copy
/// with the name of a shell's start-up file in its environment, or with one of the five
/// variables by which a caller points Git at another repository, it leaves a file in the
/// receipts' directory that says so. Started there with a value of a Cargo profile other than
/// the lane's three of the dev profile, it leaves a file that names the variable and the
/// value: the lane's recipe hands its reading of the configuration none, and the command's
/// own two children hold the lane's three alone. Its reading of the configuration in effect, which the
/// lane's recipe asks ahead of its steps as `-Zunstable-options config get --format json`,
/// prints the table of the files Cargo reads for the working directory, the
/// `.cargo/config.toml` of that directory and of each one above it and the `config.toml` of
/// the Cargo home: the `resolver` table with a lock file's path where one of them names one
/// there, the `env` table with an entry under Cargo's name for that path where one of them
/// holds that entry, as the file gives it (a string with a path, an empty string, or a table
/// with a relative value), the `env` table
/// with another variable where one of them names that variable, and a table without any of
/// them otherwise; with `ROW_STANDIN=unread-config` it fails, and with
/// `ROW_STANDIN=formless-env` it prints an `env` that is a text and no table. That call requires no path of a
/// lock file in its environment, as the lane's steps hold none. Every other call in a
/// scratch copy is one of the two children
/// that the command starts itself, the reading of the package's targets and the reproducer
/// with its build, and requires the path of the copy's own lock file under Cargo's name for
/// it: a file in the receipts' directory says which of the two a call held otherwise. Such a
/// call also requires, as its home directory, the directory `home` beside its copy's
/// worktree, open to its owner alone: a file in the receipts' directory names the call that
/// held another. With `ROW_STANDIN=caller-homes` it looks the caller's installs up as the
/// toolchain manager and Cargo do, in the home that each is given by its own name and else
/// below the home directory, and a file names the call that found none. So it does where
/// `ROW_STANDIN=linked-lock`, under which no Cargo may start. With
/// `ROW_STANDIN=metadata-edit` its first reading of the packages in a scratch copy adds a line to
/// the copy's file at the mutant's target, as a child that changes the tree it reads does. A
/// word that opens with `+`, by
/// which a caller names a toolchain, is stepped past.
const CARGO: &str = r#"#!/bin/sh
case "$1" in +*) shift ;; esac
case "$PWD" in
  */tmp/verify-receipts-row-*/tree)
    [ -z "${BASH_ENV-}${ENV-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-held-a-start-up-file"
    [ -z "${GIT_DIR-}${GIT_WORK_TREE-}${GIT_INDEX_FILE-}${GIT_COMMON_DIR-}${GIT_OBJECT_DIRECTORY-}" ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-held-a-repository-variable-of-git"
    for held in $(env | sed -n 's/^\(CARGO_PROFILE_[A-Z0-9_]*=[^ ]*\)$/\1/p'); do
      case "$held" in
        CARGO_PROFILE_DEV_OPT_LEVEL=1 | CARGO_PROFILE_DEV_DEBUG=line-tables-only) ;;
        CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG=line-tables-only) ;;
        *) : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-held-${held%%=*}-as-${held#*=}" ;;
      esac
    done
    case "$1" in
      -Zunstable-options)
        [ -z "${CARGO_RESOLVER_LOCKFILE_PATH-}" ] \
          || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-held-the-path-of-a-lock-file" ;;
      *)
        [ "${CARGO_RESOLVER_LOCKFILE_PATH-}" = "$PWD/Cargo.lock" ] \
          || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-held-no-lock-file-of-its-copy"
        [ "${HOME-}" = "${PWD%/tree}/home" ] && [ "$(stat -c %a "$HOME" 2> /dev/null)" = 700 ] \
          || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-$1-held-no-home-of-its-copy"
        if [ "${ROW_STANDIN-}" = caller-homes ]; then
          [ -d "${RUSTUP_HOME:-${HOME-}/.rustup}/toolchains/${RUSTUP_TOOLCHAIN-}" ] \
            && [ -d "${CARGO_HOME:-${HOME-}/.cargo}/registry" ] \
            || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-$1-found-no-install-of-the-caller"
        fi ;;
    esac
    [ "${ROW_STANDIN-}" != linked-lock ] \
      || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-ran-over-a-linked-lock-file" ;;
esac
case "$1" in
  -V) echo "cargo 1.99.0 (stand-in)" ;;
  -Zunstable-options)
    [ "$*" = "-Zunstable-options config get --format json" ] && [ "${RUSTC_BOOTSTRAP-}" = 1 ] || exit 9
    [ "${ROW_STANDIN-}" != unread-config ] || exit 101
    config=$(cat "${CARGO_HOME-}/config.toml" 2> /dev/null)
    directory=$PWD
    while [ -n "$directory" ]; do
      config="$config $(cat "$directory/.cargo/config.toml" 2> /dev/null)"
      directory=${directory%/*}
    done
    case "${ROW_STANDIN-}:$config" in
      formless-env:*) printf '{"env": "a text and no table"}\n' ;;
      *'lockfile-path = '*) printf '{"resolver": {"lockfile-path": "/elsewhere/Cargo.lock"}}\n' ;;
      *'CARGO_RESOLVER_LOCKFILE_PATH = ""'*) printf '{"env": {"CARGO_RESOLVER_LOCKFILE_PATH": ""}}\n' ;;
      *'CARGO_RESOLVER_LOCKFILE_PATH = "'*)
        printf '{"env": {"CARGO_RESOLVER_LOCKFILE_PATH": "/elsewhere/Cargo.lock"}}\n' ;;
      *'CARGO_RESOLVER_LOCKFILE_PATH = {'*)
        printf '{"env": {"CARGO_RESOLVER_LOCKFILE_PATH": {"relative": true, "value": "Cargo.lock"}}}\n' ;;
      *'ROW_FIXTURE_LOCK = '*) printf '{"env": {"ROW_FIXTURE_LOCK": "/elsewhere/Cargo.lock"}}\n' ;;
      *) printf '{"build": {"jobs": 2}}\n' ;;
    esac ;;
  metadata)
    [ "${RUSTUP_TOOLCHAIN-}" = 1.99.0 ] || exit 9
    case "$PWD: $* " in
      */tmp/verify-receipts-row-*/tree:*" --no-deps "*)
        [ "$(stat -c %a "${CARGO_TARGET_DIR-/none}")" = 700 ] || exit 9 ;;
    esac
    case "${ROW_STANDIN-}:$PWD" in
      metadata-edit:*/tmp/verify-receipts-row-*/tree)
        grep -q 'a line that the reading of the targets left' crates/replay/src/lib.rs \
          || printf '// a line that the reading of the targets left\n' >> crates/replay/src/lib.rs ;;
    esac
    case "${ROW_STANDIN-}: $* " in
      spoil-target:*" --no-deps "*)
        mkdir "${PWD%/tmp/verify-receipts-row-*/tree}/listed" 2> /dev/null \
          || echo '// A line of the listing.' >> crates/replay/src/lib.rs ;;
      link-target:*" --no-deps "*)
        ln -f "${PWD%/tmp/verify-receipts-row-*/tree}/checkout/crates/replay/src/lib.rs" crates/replay/src/lib.rs || exit 9 ;;
      link-output:*" --no-deps "*)
        ln -s "${PWD%/tmp/verify-receipts-row-*/tree}/checkout/scripts/rust-lane.sh" ../build-library.stdout || exit 9 ;;
      second-output:*" --no-deps "*)
        ln "${PWD%/tmp/verify-receipts-row-*/tree}/checkout/scripts/rust-lane.sh" ../reproduce-0.stderr || exit 9 ;;
      link-run:*" --no-deps "*)
        ln -s "${PWD%/tmp/verify-receipts-row-*/tree}/work/e" ../reproduce-0 || exit 9 ;;
      link-tree:*" --no-deps "*)
        base="${PWD%/tmp/verify-receipts-row-*/tree}"
        mkdir "$base/listed" 2> /dev/null \
          || { mv "$PWD" "$base/moved" && ln -s "$base/moved" "$PWD"; } || exit 9 ;;
      swap-registration:*" --no-deps "*)
        kept="$(sed -n 's/^gitdir: //p' .git)"
        aside="${PWD%/tmp/verify-receipts-row-*/tree}/registration"
        mv "$kept" "$aside" && cp -R "$aside" "$kept" || exit 9 ;;
      lose-tree:*" --no-deps "*) mv "$PWD" "${PWD%/tmp/verify-receipts-row-*/tree}/moved" || exit 9 ;;
      link-build:*" --no-deps "*)
        rmdir ../target 2> /dev/null
        ln -s "${PWD%/tmp/verify-receipts-row-*/tree}/home" ../target || exit 9 ;;
    esac
    library='{"kind": ["lib"], "name": "replay", "doctest": false}'
    guest='{"kind": ["lib"], "name": "replay_guest", "test": false, "doctest": false}'
    member=
    case "${ROW_STANDIN-}" in
      binary-alone) targets='{"kind": ["bin"], "name": "replay"}' ;;
      library-renamed) targets='{"kind": ["lib"], "name": "replay_core"}, {"kind": ["test"], "name": "replay"}' ;;
      dashed-target) targets="$library, "'{"kind": ["test"], "name": "replay-it"}' ;;
      second-member)
        targets="$library, "'{"kind": ["test"], "name": "replay_it", "required-features": ["slow"]}'
        member="$guest, "'{"kind": ["test"], "name": "replay_it"}' ;;
      second-member-apart)
        targets="$library, "'{"kind": ["test"], "name": "replay_it"}'
        member="$guest, "'{"kind": ["test"], "name": "guest_it"}' ;;
      *) targets="$library, "'{"kind": ["bin"], "name": "replay-tool"}, {"kind": ["test"], "name": "replay_it"}' ;;
    esac
    [ -z "$member" ] || member=$(printf ', {"name": "replay-guest", "version": "0.0.0", "id": "path+file://%s/crates/replay-guest#0.0.0", "manifest_path": "%s/crates/replay-guest/Cargo.toml", "source": null, "targets": [%s]}' "$PWD" "$PWD" "$member")
    id=$(printf '"id": "path+file://%s/crates/replay#0.0.0", ' "$PWD")
    [ "${ROW_STANDIN-}" != unnamed-package ] || id=
    printf '{"packages": [{"name": "replay", "version": "0.0.0", %s"manifest_path": "%s/crates/replay/Cargo.toml", "source": null, "targets": [%s]}%s]}\n' "$id" "$PWD" "$targets" "$member" ;;
  test)
    [ "${ROW_STANDIN-}" != trace ] || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/a-rerun-built"
    case "${ROW_STANDIN-}: $* " in
      "long-run: test -p replay --test replay_it --locked --no-run --message-format=json ") ;;
      long-run:*) exit 9 ;;
      *" -p "*) exit 9 ;;
      *" --workspace "*) ;;
      *) exit 9 ;;
    esac
    [ "${CARGO_TARGET_DIR-}" = "${PWD%/tree}/target" ] || exit 9
    [ "${CARGO_BUILD_BUILD_DIR-}" = "${PWD%/tree}/target" ] || exit 9
    [ "${RUSTUP_TOOLCHAIN-}" = 1.99.0 ] && [ "${CARGO_PROFILE_DEV_OPT_LEVEL-}" = 1 ] || exit 9
    [ "${CARGO_PROFILE_DEV_DEBUG-}" = line-tables-only ] || exit 9
    [ "${CARGO_PROFILE_DEV_BUILD_OVERRIDE_DEBUG-}" = line-tables-only ] || exit 9
    if grep -q 'fetch_add(7, Ordering::Relaxed)' crates/replay/src/lib.rs; then
      echo 'error: could not compile `replay` (lib test)' >&2
      exit 101
    fi
    mkdir -p "$CARGO_TARGET_DIR/debug/deps"
    case " $* " in
      *" --message-format=json "*)
        wanted='test --locked --workspace --no-run --lib --exclude replay-guest --exclude replay-step
test --locked --workspace --no-run --lib --exclude replay-step'
        case " $* " in *" --lib "*) ;; *) wanted= ;; esac
        [ "$(tail -n 2 "$CARGO_TARGET_DIR/selections" 2> /dev/null)" = "$wanted" ] \
          || : > "${PWD%/tmp/verify-receipts-row-*/tree}/out/cargo-built-a-test-behind-other-builds-than-the-lane-s-selections" ;;
      *)
        printf '%s\n' "$*" >> "$CARGO_TARGET_DIR/selections"
        exit 0 ;;
    esac
    kind=lib built=replay
    case "${ROW_STANDIN-}: $* " in
      library-renamed:*" --lib "*) built=replay_core ;;
      library-renamed:*" --test replay "*) kind=test ;;
      dashed-target:*" --test replay-it "*) kind=test built=replay-it ;;
      long-run:*" --test replay_it "*) kind=test built=replay_it ;;
      library-renamed:*" --test "* | dashed-target:*" --test "*)
        echo 'error: no test target of that name in `replay` package' >&2
        exit 101 ;;
    esac
    executable="$CARGO_TARGET_DIR/debug/deps/$(printf %s "$built" | tr - _)-0a1b2c3d4e5f6a7b"
    cp "${0%/*}/replay-tests" "$executable"
    guest="$CARGO_TARGET_DIR/debug/deps/replay_guest-0a1b2c3d4e5f6a7b"
    printf '#!/bin/sh\nexit 9\n' > "$guest" && chmod +x "$guest"
    [ "${ROW_STANDIN-}" = long-run ] || printf '{"reason": "compiler-artifact", "package_id": "path+file://%s/crates/replay-guest#0.0.0", "target": {"kind": ["%s"], "name": "%s"}, "profile": {"test": true}, "executable": "%s"}\n' "$PWD" "$kind" "$built" "$guest"
    own=$(printf '{"reason": "compiler-artifact", "package_id": "path+file://%s/crates/replay#0.0.0", "target": {"kind": ["%s"], "name": "%s"}, "profile": {"test": true}, "executable": "%s"}' "$PWD" "$kind" "$built" "$executable")
    printf '%s\n' "$own"
    [ "${ROW_STANDIN-}" != twice-built ] || printf '%s\n' "$own" ;;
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
/// row's text and the other passes. At 15 the first unit's test fails with the row's text, as
/// the one test its output names as failed, under a summary that counts two failed tests. At
/// 16 and 17 a lone carriage return, and no line feed, parts the failed test's own line from
/// the line the harness prints behind it: at 16 the row's text stands in the harness's line
/// alone, and at 17 in the test's own. At 18 the output reports the first unit's test as
/// ignored and then as failed with the row's text. At 19 it is a harness that captures no
/// output: it runs a second test, which passes, and the first unit's test fails with the
/// row's text on the standard error, under no header of a captured output. At 20, 21 and 22
/// the second unit's test, which a selection of both reruns first, leaves the copy changed,
/// and the first unit's test, where it starts, leaves a file in the receipts' directory that
/// says so: at 20 the change is a line added to a tracked file other than the target, which
/// the later test puts back, and at 21 an empty commit, which the later test takes off the
/// copy's `HEAD` again, both tests passing; at 22 the earlier test adds the line and fails
/// with the row's text. The
/// stand-in Cargo keeps 7. Started as the test executable of the library `replay_core`, it
/// passes each test at every step: that library's test of an id passes under a mutant that
/// the integration test of the id rejects. At 23 a vertical tab, which the parser of test outcomes ends a
/// line at, parts the failed test's own line from the line the harness prints behind it, which
/// alone holds the row's text. At 24, 25 and 26 it is the harness of 19 with another text of
/// the first unit's test on the standard error, and the id of the second test stands only in
/// the lines by which the harness reports that test as passed: at 24 its outcome line behind
/// a next-line character, at 25 that line behind a space, and at 26 the line that starts the
/// test, with the verdict on the next line. At 27 it is that harness again, and the second
/// test, which passes, prints the row's text in a line of its own on the standard output,
/// under no header. At 28 the first unit's test is the one test the output reports, in a
/// harness that captures no output: it fails with the row's text on the standard error. At 29
/// the first unit's test fails with the row's text beside the time it took, a figure that
/// differs from one run to the next: the clock's nanoseconds. At 30 each test leaves a file
/// below its home directory, as a test that keeps its state there does, and the first unit's
/// test then fails with the row's text. At 31 the second unit's test, which a selection of
/// both reruns first, puts a link to the caller's home directory in the place of its own home
/// directory, and the first unit's test, where it starts, leaves a file below its home
/// directory; both pass. At 32 the first unit's test is a case whose body does not run on
/// the host: it passes, and it fails, with a text of its own, where its environment holds
/// `KESTRIKE_REQUIRE_BODY`, under which a case that did not run its body fails. At 33 the second
/// unit's test moves the build directory out of the scratch copy and leaves a link to it at its
/// name, where the build of the first unit's rerun would write; both pass. At 34 the first unit's
/// test prints the row's text and then fails with another one. At 1 five values of `ROW_STANDIN`
/// change the run of a test with the old text in place: under `prints-passing` and
/// `prints-error-passing` the test, started under libtest's variable for the output of a passing
/// test, prints the row's text on its standard output or its standard error and passes; under
/// `fails-unchanged` it fails, under `edits-unchanged` it adds a line to a tracked file, and under
/// `stops-unchanged` it sends SIGTERM to the reproducer and waits. Under `long-run` it
/// lists its tests, the two cases of [`row_long_run`], as ignored ones, and at 2 fails the second
/// with the row's text where it is started with `--ignored`, and passes it otherwise.
const TESTS: &str = r#"#!/bin/sh
for id; do :; done
if [ "$1" = --list ]; then
  case "${ROW_STANDIN-}: $* " in
    long-run:*) printf '%s: test\n\n1 test, 0 benchmarks\n' "$id" ;;
    *" --ignored "*) printf '\n0 tests, 0 benchmarks\n' ;;
    *) printf '%s: test\n\n1 test, 0 benchmarks\n' "$id" ;;
  esac
  exit 0
fi
id=$2
failed() {
  printf '\nrunning 1 test\ntest %s ... FAILED\n\nfailures:\n\n---- %s stdout ----\n\n%b' "$id" "$id" "${ahead-}"
  printf "thread '%s' (1) panicked at %s/src/lib.rs:6:5:\n%s%b" "$id" "$PWD" "$1" "${part-\\n}"
  printf 'note: run with %s\n\n\n' "${2-\`RUST_BACKTRACE=1\` environment variable to display a backtrace}"
  printf 'failures:\n    %s\n\ntest result: FAILED. 0 passed; %s failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n' "$id" "${count-1}"
  exit 101
}
harness() {
  printf '\nrunning 2 tests\ntest %s ... ok\ntest %s ... FAILED\n\nfailures:\n\n---- %s stdout ----\n\n' "$1" "$2" "$2"
  printf "thread '%s' (1) panicked at %s/src/lib.rs:6:5:\nthe counter moved by 2\n" "$2" "$PWD"
  printf 'note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace\n\n\n'
  printf 'failures:\n    %s\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n\n' "$2"
  exit 101
}
uncaptured() {
  printf '\nrunning 2 tests\n%b\ntest %s ... FAILED\n\n' "$1" "$id"
  printf "thread '%s' (1) panicked at %s/src/lib.rs:6:5:\n%s\n" "$id" "$PWD" "$2" >&2
  printf 'failures:\n    %s\n\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 3 filtered out; finished in 0.00s\n\n' "$id"
  exit 101
}
step=$(sed -n 's/.*fetch_add(\([0-9]*\), Ordering::Relaxed).*/\1/p' src/lib.rs)
case "$0" in */replay_core-*) step=1 ;; esac
case "${ROW_STANDIN-}: $* " in
  long-run:*" --ignored "*) ;;
  long-run:*) step=1 ;;
esac
case "$step:$id" in
  2:camp::endures) failed "the counter moved by 2, the statement has 1" ;;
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
  15:unit::one) count=2; failed "the counter moved by 2, the statement has 1" ;;
  16:unit::one) part='\r'; failed "$id saw another step" "the counter moved by 2" ;;
  17:unit::one) part='\r'; failed "the counter moved by 2, the statement has 1" ;;
  18:unit::one)
    printf '\nrunning 1 test\ntest %s ... ignored\n' "$id"
    failed "the counter moved by 2, the statement has 1" ;;
  19:unit::one) uncaptured 'test unit::other ... ok' "the counter moved by 2" ;;
  20:unit::two) printf 'a line during the first rerun\n' >> ../../verification/e/statements.md ;;
  20:unit::one)
    : > "${PWD%/tmp/verify-receipts-row-*/tree/crates/replay}/out/a-second-rerun-started"
    git checkout -q -- ../../verification/e/statements.md || exit 9 ;;
  21:unit::two)
    git -c user.name=test -c user.email=test@example.invalid \
      commit -q --allow-empty -m "a commit during the first rerun" || exit 9 ;;
  21:unit::one)
    : > "${PWD%/tmp/verify-receipts-row-*/tree/crates/replay}/out/a-second-rerun-started"
    git reset -q --soft HEAD~1 || exit 9 ;;
  22:unit::two)
    printf 'a line during the first rerun\n' >> ../../verification/e/statements.md
    failed "the counter moved by 2, the statement has 1" ;;
  22:unit::one) : > "${PWD%/tmp/verify-receipts-row-*/tree/crates/replay}/out/a-second-rerun-started" ;;
  23:unit::one) part='\v'; failed "$id saw another step" "the counter moved by 2" ;;
  24:unit::one) uncaptured '\0302\0205test unit::other ... ok' "$id saw another step" ;;
  25:unit::one) uncaptured ' test unit::other ... ok' "$id saw another step" ;;
  26:unit::one) uncaptured 'test unit::other ...\nok' "$id saw another step" ;;
  27:unit::one) uncaptured 'the counter moved by 2\ntest unit::other ... ok' "$id saw another step" ;;
  28:unit::one)
    printf '\nrunning 1 test\ntest %s ... FAILED\n\n' "$id"
    printf "thread '%s' (1) panicked at %s/src/lib.rs:6:5:\nthe counter moved by 2\n" "$id" "$PWD" >&2
    printf 'failures:\n    %s\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n' "$id"
    exit 101 ;;
  29:unit::one) failed "the counter moved by 2 after $(date +%s%N) ns" ;;
  30:*)
    mkdir -p "$HOME/.tmp/replay-tests" && : > "$HOME/.tmp/replay-tests/$id" || exit 9
    [ "$id" != unit::one ] || failed "the counter moved by 2, the statement has 1" ;;
  31:unit::two)
    rmdir "$HOME" && ln -s "${PWD%/tmp/verify-receipts-row-*/tree/crates/replay}/home" "$HOME" || exit 9 ;;
  31:unit::one) : > "$HOME/a-file-of-a-later-rerun" || exit 9 ;;
  32:unit::one) [ -z "${KESTRIKE_REQUIRE_BODY-}" ] || failed "$id did not run its body" ;;
  33:unit::two)
    target="${PWD%/tree/crates/replay}/target"
    built="${PWD%/tmp/verify-receipts-row-*/tree/crates/replay}/built"
    mv "$target" "$built" && ln -s "$built" "$target" || exit 9 ;;
  34:unit::one) ahead='the counter moved by 2\n'; failed "$id saw another step" ;;
esac
printed=
case "$step:${ROW_STANDIN-}:${RUST_TEST_NOCAPTURE-}" in
  1:prints-passing:1) printed='the counter moved by 2\n' ;;
  1:prints-error-passing:1) echo 'the counter moved by 2' >&2 ;;
  1:fails-unchanged:*) failed "$id fails at the commit" ;;
  1:edits-unchanged:*) printf 'a line of the last run\n' >> ../../verification/e/statements.md ;;
  1:stops-unchanged:*) kill -TERM "$PPID"; sleep 600 ;;
esac
printf '\nrunning 1 test\ntest %s ... %bok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 4 filtered out; finished in 0.00s\n\n' "$id" "$printed"
"#;

pub(super) fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    match value {
        Value::Object(members) => members.get(name).unwrap_or(&Value::Null),
        _ => &Value::Null,
    }
}

pub(super) fn text(value: &Value) -> String {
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
pub(super) type Edit = (&'static str, &'static str, &'static str);

/// `edited` makes each of `edits` below `root`. It reads an edited file through [`beneath`] and
/// writes it through [`planted`], so a link that the recorded checkout or the recorded evidence
/// holds at an edited path, or above it, leads no edit out of the scratch directory.
pub(super) fn edited(root: &Path, edits: &[Edit]) {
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
pub(super) struct Case {
    pub(super) name: &'static str,
    /// The need the case shows or the falsifier it refutes.
    pub(super) shows: &'static str,
    /// Changes of the checkout ahead of its one commit.
    pub(super) committed: &'static [Edit],
    /// A change of a tracked file that the working tree holds behind the commit.
    pub(super) change: &'static [Edit],
    /// Changes of the lane's evidence ahead of the lane's receipt step.
    pub(super) evidence: &'static [Edit],
    /// Whether the fixture judges the selection again behind those changes, as the lane judges
    /// the suite's output: its report then states what the changed output holds.
    pub(super) judged: bool,
    /// The revision the lane's receipt step is given, and `None` for the checkout's head.
    pub(super) revision: Option<&'static str>,
    /// Whether `EVIDENCE` names the evidence directory; without it the command runs the lane.
    pub(super) stored: bool,
    /// The variable `ROW_STANDIN` of the run, which the stand-ins of the lane and of Git read,
    /// where not empty; `empty-evidence` sets no such variable and an empty `EVIDENCE`. Eight
    /// values change the fixture ahead of the run: `shared-tmp` lets every user write the
    /// temporary directory, and `sticky-tmp` does so with the sticky bit set, `shared-receipts` the receipts' directory, `shared-link` lets
    /// every user write the receipts' directory and puts there a link to a directory of the
    /// caller's alone that holds a file of the receipt's name, `move-receipts` makes the
    /// directory `scripts` in the receipts' directory, a name the checkout holds a directory
    /// under, `replace` puts the
    /// ledger's blob in the statement's place by a
    /// replace ref, `assume-unchanged` marks the statement file in the index,
    /// `quint-results` and `quint-traced` write a `results.json` into the evidence, as a runner of the Quint
    /// lane leaves one at its end, and `quint-stopped` the exit of such a runner that a
    /// deadline stopped, with no results. `quint-linked-shards` puts a link at the evidence's
    /// `shards`, behind the lane's receipt step, to a directory outside the evidence that
    /// holds one shard's directory with no results. Two write a
    /// Cargo configuration file that names a lock file: `home-lock` the one of the caller's
    /// Cargo home, and `ancestor-lock` one in a directory above the temporary directory. Four
    /// write one whose `env` table holds an entry: `home-env-lock` the Cargo home's, with the
    /// path of a lock file under Cargo's name for it as a string, `ancestor-env-lock` one
    /// above the temporary directory, with that entry as a table whose value is a relative
    /// path, `committed-env-lock` one
    /// that the judged commit holds, with that entry as an empty string, and `home-env-other` the Cargo home's,
    /// with that path under another variable's name. Under `formless-env` the stand-in Cargo
    /// gives an `env` that is no table. Five change
    /// the judged commit, by [`built`]: `untracked-catalog`, `untracked-pins`, `linked-lane`,
    /// `linked-lock` and `linked-pins`; `submodule` adds a submodule's entry to it. Under a
    /// value that opens with `modelled-`, a row of another lane than the Quint lane holds the
    /// checkout of [`modelled`], whose catalog names records of that lane: `modelled-catalog`
    /// as it stands, and `modelled-untracked-pins` and `modelled-linked-pins` with the change
    /// of the judged commit that the rest of the value names. Under
    /// `group-mask` the tool runs behind a file mode creation mask of 002, by [`masked`]. Under
    /// `caller-homes` the caller's home directory holds the caller's installs of the
    /// toolchain manager and of Cargo. Under `metadata-edit` the stand-in Cargo changes the
    /// mutant's target in the copy whose packages it lists. A value that
    /// [`CALLER`] lists adds its variables to the run's environment. Under a value that
    /// [`row_selection::shared`] takes, the checkout holds the workspace of
    /// [`row_selection::workspace`] and the run starts the host's Cargo and compiler.
    ///
    /// Further values change the judged commit, by [`built`]: `untracked-census` leaves the
    /// census's declaration in the checkout as a file that no commit holds, and `no-manifest`
    /// takes the root manifest out of the commit and the checkout. Three add a link at
    /// `scripts/part.sh`, which the stand-in lane sources where it stands as a link:
    /// `absolute-link` to the absolute path of a file in the work directory, `leaving-link`
    /// to that file by parent components that leave the tree, and `held-link` to a file of
    /// the commit. Three leave a file in the checkout that no commit holds, behind the commit:
    /// `untracked-source` a source under the package's `src` that the committed census names,
    /// `ignored-source` the same file under a rule by which Git ignores it, and
    /// `untracked-beside` a file in the package's directory beside `src`. Under
    /// `move-receipts-inside` the lane moves the receipts' directory into a new directory of
    /// the checkout and leaves a link to it at its old name. Under `configured-trace` the
    /// caller's own Git configuration, in the home directory, names a file of the receipts'
    /// directory as the target of Git's event trace. Under `xdg-trace` the configuration that
    /// names that target stands below the directory that the caller's `XDG_CONFIG_HOME`
    /// names, where a Git child reads it under any home directory.
    pub(super) standin: &'static str,
    /// The row the command names.
    pub(super) row: &'static str,
    /// The words behind `row` where they are not the row's own judge, with `{judge}` for it.
    pub(super) words: &'static [&'static str],
    /// The old and the new text of each row's mutant, and whether the run is asked for it.
    pub(super) mutant: [&'static str; 2],
    pub(super) mutated: bool,
    /// The receipt's place: `{out}`, `{top}`, `{git}` and `{work}` name the receipts'
    /// directory, the checkout, its repository's Git directory and the directory that holds
    /// the evidence directory `e`.
    pub(super) receipt: &'static str,
    /// Whether the run ends on the refusal of its words, ahead of its reading of the receipt's
    /// place: the file of an earlier run then stands at the place with its bytes.
    pub(super) kept: bool,
    pub(super) exit: u8,
    /// A part of the detail line, of the detail line with what the run says beside it, the
    /// two parted by `: ` as on standard error, or of the crash where the run refuses its
    /// request; `{head}` names the checkout's head.
    pub(super) said: &'static str,
    /// The outcome of the receipt the run leaves, and empty for a run that leaves none.
    pub(super) leaves: &'static str,
}

/// What a run of the tool left: its exit status, its report, its standard error, the checkout's
/// head, and the text of the receipt where one stands at the case's place.
#[derive(Debug)]
pub(super) struct Ran {
    pub(super) code: u8,
    pub(super) stdout: String,
    pub(super) stderr: String,
    pub(super) head: String,
    pub(super) receipt: Option<String>,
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
    let mut evidence = member(lane.expect("the recorded run"), "work").clone();
    let Value::Object(files) = &mut evidence else {
        panic!("the recorded run holds its evidence");
    };
    assert_eq!(files.get(PEAK.0).map(text).as_deref(), Some(PEAK.1));
    files.insert(PEAK.0, Value::String(PEAK.2.into()));
    files.insert(LAB.0, Value::String(LAB.1.into()));
    if row_long_run::holds(case.row) {
        *files = row_long_run::evidence();
    }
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
    write(EXPECTED, &own(EXPECTED));
    write(TLC_REGISTRY, &own(TLC_REGISTRY));
    adopted(top, &[BINDER, COVERAGE, HANDSHAKE]);
    let workflow = stands(WORKFLOW);
    let with_job = workflow.replace("  quint:\n    steps:\n", QUINT_JOB);
    let gated = with_job.replace("asan, qemu", "asan, qemu, quint");
    assert_ne!(
        with_job, workflow,
        "the recorded workflow holds a quint job"
    );
    assert_ne!(gated, with_job, "the recorded gate lists its needs");
    write(WORKFLOW, &gated);
}

fn adopted(top: &Path, ids: &[&str]) {
    let read = |path: &Path| {
        let text = fs::read_to_string(path).expect("a catalog reads");
        json::parse(&text).expect("a catalog is JSON")
    };
    let real = read(&Path::new(REAL).join(CATALOG));
    let mut catalog = read(&beneath(top, CATALOG, true));
    let Value::Array(records) = member(&real, "records") else {
        panic!("the checkout's catalog holds its records");
    };
    let Value::Object(members) = &mut catalog else {
        panic!("the recorded catalog is an object");
    };
    let Some(Value::Array(held)) = members.get_mut("records") else {
        panic!("the recorded catalog holds its records");
    };
    for id in ids {
        let record = records
            .iter()
            .find(|record| text(member(record, "id")) == *id);
        held.push(
            record
                .expect("the checkout's catalog holds the record")
                .clone(),
        );
    }
    planted(
        top,
        CATALOG,
        Value::String(json::line(&catalog).as_str().into()),
    );
}

/// `built` writes the case's checkout under `top` over the recorded `checkout` and commits it,
/// in a repository whose Git directory is `git`: the recorded checkout with the ledger, the
/// statement file, the project files, the recorded evidence `files` for the stand-in lane and
/// that stand-in behind the lane script's declarations, and for a row of [`MODELLED`], and
/// under a stand-in value that opens with `modelled-`, what
/// [`modelled`] adds. Behind the commit it writes a statement
/// file that no commit holds. It returns the commit. Each path it plants is written through
/// [`plant`] or [`planted`] and read through [`beneath`], so a link that a recorded checkout
/// holds leads no read and no write of the fixture out of the scratch checkout. The recorded
/// checkout's crate gets its manifest ahead of the commit, by which the verifier roots the
/// library that a record of a lane that runs one crate's library is read from. Where the case
/// commits [`IT_RECORD`], the checkout also holds [`IT_SOURCE`], the root that the verifier
/// reads the record's test of the integration test from.
fn built(
    case: &Case,
    top: &Path,
    git_directory: &Path,
    checkout: &Object,
    files: &Object,
) -> String {
    plant(top, checkout).expect("the recorded checkout is written");
    manifests(top).expect("the checkout's crate gets its manifest");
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
    write(
        "Cargo.lock",
        "# The lock file of the fixture's workspace.\nversion = 4\n",
    );
    write(
        "Cargo.toml",
        "# The manifest of the fixture's workspace.\n[workspace]\nmembers = [\"crates/replay\"]\n",
    );
    write(
        "nested/Cargo.lock",
        "# The lock file of a workspace of its own below the fixture's.\nversion = 4\n",
    );
    for (path, text) in PROJECTS {
        write(path, text);
    }
    if case.standin == "committed-env-lock" {
        write(
            ".cargo/config.toml",
            "[env]\nCARGO_RESOLVER_LOCKFILE_PATH = \"\"\n",
        );
    }
    if case.committed == IT_RECORD {
        write(IT_SOURCE.0, IT_SOURCE.1);
    }
    if let Some(shared) = row_selection::shared(case.standin) {
        row_selection::workspace(top, shared);
    }
    if row_long_run::holds(case.row) {
        row_long_run::laid(top);
    }
    if case.row == CHECKED_ROW {
        for path in CHECKED_FILES {
            let own = fs::read_to_string(Path::new(REAL).join(path));
            write(path, &own.expect("the checkout holds the file"));
        }
        adopted(top, &[CHECKED]);
        let jobs = fs::read_to_string(beneath(top, WORKFLOW, true)).expect("the workflow reads");
        let with_job = jobs.replace("  rust-gate:\n", &format!("{CHECKED_JOB}  rust-gate:\n"));
        let gated = with_job.replace("asan, qemu]", "asan, qemu, tlc]");
        assert_ne!(with_job, jobs, "the recorded workflow holds its gate");
        assert_ne!(gated, with_job, "the recorded gate lists its needs");
        write(WORKFLOW, &gated);
    }
    // Under a value that opens with `modelled-`, a row of another lane holds the checkout of
    // a row of the Quint lane, and the rest of the value changes the judged commit.
    let standin = case.standin.strip_prefix("modelled-");
    let (models, standin) = (standin.is_some(), standin.unwrap_or(case.standin));
    if models || MODELLED.contains(&case.row) {
        modelled(top);
    } else if standin == "untracked-pins" {
        // A row of another lane holds a file of the Quint lane's declaration's name, which its
        // lane's judge does not read.
        write(EXPECTED, "{}\n");
    }
    if ODD.contains(&case.standin) {
        let odd = beneath(top, ODD_DIRECTORY, true);
        fs::create_dir(&odd).expect("the directory of the odd names is made");
        for name in [TABBED, NO_TEXT] {
            let file = odd.join(OsStr::from_bytes(name));
            fs::write(file, "the statement\n").expect("a file of an odd name is written");
        }
        let link = odd.join(OsStr::from_bytes(LINKED));
        std::os::unix::fs::symlink(OsStr::from_bytes(TABBED), link).expect("the link is made");
    }
    // A link at a path that the stand-in lane sources: to a file outside the commit, by an
    // absolute path or by parent components that leave the tree, or to a file of the commit.
    let outside = top.parent().expect("the checkout stands in a directory");
    let outside = outside.join("work").join(PART);
    let outside = outside.to_str().expect("a scratch path is UTF-8");
    for (standin, target) in [
        ("absolute-link", outside),
        ("leaving-link", "../../work/part.sh"),
        ("held-link", "../scripts/part-of-the-lane.sh"),
    ] {
        if case.standin == standin {
            if standin == "held-link" {
                write("scripts/part-of-the-lane.sh", ":\n");
            }
            let link = beneath(top, "scripts/part.sh", false);
            std::os::unix::fs::symlink(target, link).expect("the link is made");
        }
    }
    edited(top, case.committed);
    // The row's one new file is held to the execute bit that the commit gives the target.
    if case.standin == "link-target" {
        let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        fs::set_permissions(beneath(top, TARGET, true), runs).expect("the execute bit is set");
    }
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
    // Four values of the stand-in leave a file that the admission or a lane's judge reads by
    // its path in the checkout as a file that no commit holds: the catalog, the census's
    // declaration, the Quint lane's declaration and the TLC registry. A fifth takes the root manifest out of
    // the commit and the checkout. Three more leave the judged commit with a declared input
    // as a link to the file's text: the lane's script, the lock file and the Quint lane's
    // declaration.
    for (value, path) in [
        ("untracked-catalog", CATALOG),
        ("untracked-census", CENSUS),
        ("untracked-pins", EXPECTED),
        ("untracked-tlc-pins", TLC_REGISTRY),
    ] {
        if standin == value {
            run(&["rm", "-q", "--cached", path]);
            run(&["commit", "-q", "-m", "a commit without a file it reads"]);
        }
    }
    if case.standin == "no-manifest" {
        run(&["rm", "-q", "Cargo.toml"]);
        run(&["commit", "-q", "-m", "a commit without the root manifest"]);
    }
    // A commit that lists a submodule's entry, over a directory that holds nothing: Git's
    // status of the checkout shows no change there.
    if case.standin == "submodule" {
        fs::create_dir(top.join("sub")).expect("the submodule's directory is made");
        let entry = format!("160000,{},sub", run(&["rev-parse", "HEAD"]));
        run(&["update-index", "--add", "--cacheinfo", &entry]);
        run(&["commit", "-q", "-m", "a commit with a submodule's entry"]);
    }
    for (value, path, aside) in [
        ("linked-lane", script, "scripts/lane.sh"),
        ("linked-lock", "Cargo.lock", "Cargo.lock.aside"),
        ("linked-pins", EXPECTED, "verification/quint/expected.aside"),
    ] {
        if standin == value {
            let (named, moved) = (beneath(top, path, true), beneath(top, aside, true));
            let target = moved.file_name().expect("the moved file's name").to_owned();
            fs::rename(&named, moved).expect("the file is moved");
            std::os::unix::fs::symlink(target, named).expect("the link is made");
            run(&["add", "-A"]);
            let told = "a commit with a declared input as a link";
            run(&["commit", "-q", "-m", told]);
        }
    }
    write(LATER, "unit one holds\n");
    // A file that no commit holds, behind the commit: a source under the package's `src`,
    // which the committed census of [`LATER_SOURCE`] names, the same file where a rule of the
    // repository's own has Git ignore it, or a file in the package's directory beside `src`.
    match case.standin {
        "untracked-source" | "ignored-source" => write(SOURCE, SUPPLIED),
        "untracked-beside" => write("crates/replay/later.rs", SUPPLIED),
        _ => {}
    }
    if case.standin == "ignored-source" {
        fs::create_dir_all(git_directory.join("info")).expect("the directory of the rules");
        fs::write(git_directory.join("info/exclude"), "later.rs\n").expect("the rule");
    }
    run(&["rev-parse", "HEAD"])
}

/// `masked` runs the verifier as [`CommandLine`] runs it, behind a shell that sets the file
/// mode creation mask to 002, under which a file made at mode 0666 is one its group can write.
fn masked(
    top: &Path,
    args: &[OsString],
    environ: &[(OsString, OsString)],
) -> (u8, Vec<u8>, Vec<u8>) {
    let mut shell = Command::new("/bin/sh");
    shell.args(["-c", "umask 002 && exec \"$@\"", "sh", BINARY]);
    shell.arg(top).arg("verify-receipts").args(args);
    shell.env_clear();
    shell.envs(environ.iter().map(|(name, value)| (name, value)));
    shell.current_dir(top).stdin(Stdio::null());
    let ran = shell.output().expect("the shell starts");
    let code = ran.status.code().and_then(|code| u8::try_from(code).ok());
    (
        code.expect("the tool ends with an exit status of its own"),
        ran.stdout,
        ran.stderr,
    )
}

/// `served` runs the verifier's command in this process, through the library's `serve`, with
/// `environ` as the command's environment, the last variable of a name as a child's
/// environment takes it. The process's own temporary directory is then the test's, and none
/// that `environ` names.
fn served(
    top: &Path,
    args: &[OsString],
    environ: &[(OsString, OsString)],
) -> (u8, Vec<u8>, Vec<u8>) {
    let mut given = kestrike_tools::environ::Environ::new();
    for (name, value) in environ {
        let name = name.to_str().expect("a variable's name is UTF-8");
        kestrike_tools::environ::set(&mut given, name, value.clone());
    }
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let code = kestrike_tools::verify_receipts::serve(top, args, &given, &mut stdout, &mut stderr);
    (code, stdout, stderr)
}

/// A case's fixture as [`laid`] leaves it, in the scratch directory `scratch`, with the head of
/// its checkout. The directory is removed when the fixture is dropped.
struct Laid {
    scratch: PathBuf,
    head: String,
    _removed: Box<dyn Any>,
}

/// `ran` lays the case's fixture and runs `row` on it once, by [`laid`] and [`row_over`].
pub(super) fn ran(case: &Case) -> Ran {
    row_over(case, &laid(case))
}

/// `laid` builds the case's checkout and the lane run's evidence, with the lane's receipt step
/// behind it, and the stand-ins of Git, of Cargo and of the compiler.
fn laid(case: &Case) -> Laid {
    let (scratch, removed) = CommandLine.scratch();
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
    let (mut head, evidence) = fixture(case, &top, &git_directory);
    // A target of Git's event trace in the caller's own configuration, a file in the receipts'
    // directory, with no trace variable in the environment: a Git child that reads the
    // configuration appends its events there. The home directory's configuration is read by
    // each Git child that runs under the caller's home, a rerun's reproducer's among them.
    // The one below the caller's directory of configuration files is read under any home, so
    // by a Git child of the lane as well, whose home is the recipe's own.
    for (standin, configuration) in [
        ("configured-trace", home.join(".gitconfig")),
        ("xdg-trace", work.join("xdg/git/config")),
        ("quint-traced", work.join("xdg/git/config")),
    ] {
        if case.standin == standin {
            let target = out.join("events.json");
            let target = format!("[trace2]\n\teventTarget = {}\n", target.display());
            let directory = configuration
                .parent()
                .expect("the configuration's directory");
            fs::create_dir_all(directory).expect("the configuration's directory is made");
            fs::write(configuration, target).expect("the caller's configuration");
        }
    }
    for (standin, directory) in [
        ("shared-tmp", &tmp),
        ("shared-receipts", &out),
        ("shared-link", &out),
    ] {
        if case.standin == standin {
            let shared = std::os::unix::fs::PermissionsExt::from_mode(0o777);
            fs::set_permissions(directory, shared).expect("the directory is shared");
        }
    }
    // A temporary directory that every user can write and in which an entry is renamed by its
    // owner alone, as in a plain `/tmp`; and a directory `open` of the work directory that
    // every user can write, without that bit and with it, which holds a temporary directory
    // of the caller's alone.
    let moded = |directory: &Path, mode: u32| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        fs::set_permissions(directory, mode).expect("a directory's mode is set");
    };
    if case.standin == "sticky-tmp" {
        moded(&tmp, 0o1777);
    }
    for (standin, mode) in [("open-above-tmp", 0o777), ("sticky-above-tmp", 0o1777)] {
        if case.standin == standin {
            // Mode 0700 keeps `work` private under every umask, so the run's check of the
            // directories above `TMPDIR` reaches `open`.
            moded(&work, 0o700);
            let open = work.join("open");
            for (directory, mode) in [(open.clone(), mode), (open.join("tmp"), 0o700)] {
                fs::create_dir(&directory).expect("a directory is made");
                moded(&directory, mode);
            }
        }
    }
    if case.standin == "shared-link" {
        let behind = work.join("behind");
        fs::create_dir(&behind).expect("the caller's own directory is made");
        fs::write(behind.join("r.json"), EARLIER).expect("a file behind the link is written");
        std::os::unix::fs::symlink(&behind, out.join("link")).expect("the link is made");
    }
    if case.standin == "move-receipts" {
        fs::create_dir(out.join("scripts")).expect("the receipt's directory is made");
    }
    // A Cargo configuration file that names a lock file, in its `resolver` table or by an
    // entry of its `env` table, or whose `env` table names another variable: in the Cargo home
    // that the caller's home directory holds, or in the scratch directory, which lies above
    // the temporary directory and so above every scratch copy of the run.
    let resolver = "[resolver]\nlockfile-path = \"/elsewhere/Cargo.lock\"\n";
    for (standin, above, named) in [
        ("home-lock", &home, resolver),
        ("ancestor-lock", &scratch, resolver),
        ("home-env-lock", &home, ENV_LOCK),
        (
            "ancestor-env-lock",
            &scratch,
            "[env]\nCARGO_RESOLVER_LOCKFILE_PATH = { value = \"Cargo.lock\", relative = true }\n",
        ),
        (
            "home-env-other",
            &home,
            "[env]\nROW_FIXTURE_LOCK = \"/elsewhere/Cargo.lock\"\n",
        ),
    ] {
        if case.standin == standin {
            let directory = above.join(".cargo");
            fs::create_dir(&directory).expect("the configuration's directory is made");
            fs::write(directory.join("config.toml"), named).expect("the configuration is written");
        }
    }
    // Another repository than the checkout's, with a commit of its own, which the caller's
    // environment names by Git's variables.
    if ["git-dir", "git-stores"].contains(&case.standin) {
        let other = work.join("other");
        fs::create_dir(&other).expect("the other repository's directory is made");
        git(&other, &["init", "-q", "-b", "main", "--template="]).expect("it is a repository");
        let told = "another repository's commit";
        git(&other, &["commit", "-q", "--allow-empty", "-m", told]).expect("it holds a commit");
    }
    // The caller's installs below the caller's home directory, where the toolchain manager
    // and Cargo look for them under a caller who names no home of theirs: the directory of the
    // toolchain that the fixture's workflow states, and Cargo's registry.
    if case.standin == "caller-homes" {
        for install in [".rustup/toolchains/1.99.0", ".cargo/registry"] {
            fs::create_dir_all(home.join(install)).expect("the caller's install is made");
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
    let ran_on = case.revision.map_or_else(|| head.clone(), str::to_owned);
    let record = Value::String(format!("{ran_on}\n").as_str().into());
    planted(&work, "e/commit.txt", record);
    if case.standin == "moved-checkout" {
        let told = "the checkout moves behind the lane's run";
        git(&top, &["commit", "-q", "--allow-empty", "-m", told]).expect("a later commit");
        let moved = git(&top, &["rev-parse", "HEAD"]).expect("the later commit's id");
        head = String::from_utf8_lossy(&moved).trim().to_owned();
        assert_ne!(head, ran_on, "{}", case.name);
    }
    // The file outside the commit that a link of the judged commit leads to: the caller's own.
    if ["absolute-link", "leaving-link"].contains(&case.standin) {
        planted(&work, PART, Value::String(":\n".into()));
    }
    edited(&work, case.evidence);
    // A stored run of the Quint lane states its revision in the results its runner writes at
    // its end, and the arm takes no stored run without them.
    match case.standin {
        "quint-results" | "quint-traced" => {
            planted(&work, "e/results.json", Value::String("{}\n".into()));
        }
        "quint-stopped" => planted(&work, "e/quint.exit", Value::String("124\n".into())),
        _ => {}
    }
    let path = |path: &Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
    let (job, selected) = match row_long_run::holds(case.row) {
        true => ("long-run", &["qualified", "--module", "long-run"][..]),
        false => ("workspace", &["ordinary"][..]),
    };
    // A file of the evidence is named through `beneath`, so the fixture reads none, and names
    // none to the tool, that a link of the recorded evidence leads to.
    let within = |name: &str| path(&beneath(&work, &format!("e/{name}"), true));
    if case.judged {
        let code = fs::read_to_string(within("exit.txt")).expect("the suite's exit");
        let (list, ignored, output) =
            (within("list.txt"), within("ignored.txt"), within("run.txt"));
        let judged = tool(
            &top,
            &[
                &["select-tests", "--cfg"][..],
                selected,
                &["--list", &list, "--ignored", &ignored],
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
        job,
        "--evidence",
        &directory,
    ];
    step.extend(
        case.revision
            .iter()
            .flat_map(|revision| ["--revision", *revision]),
    );
    let credited = tool(&top, &step);
    let receipt = within("receipt.json");
    let standin = case.standin.strip_prefix("modelled-");
    if standin.unwrap_or(case.standin) == "linked-pins" {
        // The admission ahead of a credit reads the Quint declaration through no link below the top: over a
        // commit that holds a link there and this fixture's catalog, whose Quint records are
        // shape-valid, `credit` ends in the crash that names the link and
        // leaves no entry at the receipt's name, so the evidence directory holds no receipt.
        let said = String::from_utf8_lossy(&credited.stdout);
        let link = "'verification/quint/expected.json' is a symbolic link";
        let refused = credited.status.code() == Some(2) && said.contains(link);
        let unsaved = fs::symlink_metadata(&receipt)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        let held = Path::new(&receipt).parent().is_some_and(Path::is_dir);
        assert!(refused && unsaved && held, "{}: {credited:?}", case.name);
    } else if case.standin == "moved-checkout" {
        let said = String::from_utf8_lossy(&credited.stdout);
        let moved = format!("and the receipt's revision is '{head}'");
        let named = said.contains("the evidence's commit.txt holds") && said.contains(&ran_on);
        let refused = credited.status.code() == Some(2) && named && said.contains(&moved);
        let unsaved = fs::symlink_metadata(&receipt)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound);
        assert!(refused && unsaved, "{}: {credited:?}", case.name);
    } else {
        let saved = Path::new(&receipt).is_file();
        assert!(saved, "{}: no receipt is saved: {credited:?}", case.name);
    }
    if case.standin == "rewritten-record" {
        let record = Value::String(format!("{head}\n").as_str().into());
        planted(&work, "e/commit.txt", record);
    }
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
    // The entries under the odd names, behind the commit: Git prints their names unquoted, or
    // one of them departs from the commit in a way that the status does not show (a clean
    // filter that gives the commit's bytes, a repository that reads no execute bit), or the
    // link leads elsewhere.
    let odd = |name: &[u8]| top.join(ODD_DIRECTORY).join(OsStr::from_bytes(name));
    match case.standin {
        "raw-names" => {
            git(&top, &["config", "core.quotePath", "false"]).expect("the quoting is set off");
        }
        "odd-bytes" => {
            let attributes = git_directory.join("info/attributes");
            fs::create_dir_all(git_directory.join("info")).expect("the attributes' directory");
            fs::write(attributes, format!("{ODD_DIRECTORY}/* filter=held\n")).expect("attributes");
            let clean = ["config", "filter.held.clean", "printf 'the statement\\n'"];
            git(&top, &clean).expect("the filter is set");
            fs::write(odd(TABBED), "the statemenT\n").expect("the file is rewritten");
        }
        "odd-mode" => {
            git(&top, &["config", "core.fileMode", "false"]).expect("the mode setting");
            let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
            fs::set_permissions(odd(NO_TEXT), runs).expect("the execute bit is set");
        }
        "odd-link" => {
            fs::remove_file(odd(LINKED)).expect("the link is taken away");
            std::os::unix::fs::symlink("other.md", odd(LINKED)).expect("the link is made anew");
        }
        // A temporary directory of the caller's alone inside the stored evidence directory,
        // made behind the lane's receipt step: the comparison of the evidence behind the run
        // shows what a run left in it. One inside the repository's Git directory is read
        // behind the run by itself.
        "tmp-in-evidence" | "library-tmp-in-evidence" | "library-tmp-in-git" => {
            let inside = match case.standin {
                "library-tmp-in-git" => git_directory.join("tmp"),
                _ => work.join("e/tmp"),
            };
            fs::create_dir(&inside).expect("the temporary directory is made");
            let private = std::os::unix::fs::PermissionsExt::from_mode(0o700);
            fs::set_permissions(&inside, private).expect("it is made private");
        }
        // A link at the stored run's `shards` to a directory outside the evidence, which holds
        // one shard's directory with no results: made behind the lane's receipt step, which
        // takes no evidence that holds a link.
        "quint-linked-shards" => {
            let behind = work.join("behind");
            fs::create_dir_all(behind.join("first")).expect("the shard behind the link is made");
            std::os::unix::fs::symlink(&behind, work.join("e/shards")).expect("the link is made");
        }
        _ => {}
    }
    // Under a value of `row_selection` the host's Cargo and its compiler stand in the places
    // of their stand-ins, and the run holds the homes that such a Cargo reads.
    let hosted = row_selection::shared(case.standin).is_some();
    for (name, text) in [
        ("bin/git", GIT),
        ("bin/cargo", CARGO),
        ("bin/replay-tests", TESTS),
        ("bin/rustc", "#!/bin/sh\necho 'rustc 1.99.0 (stand-in)'\n"),
    ] {
        let place = beneath(&work, name, true);
        match hosted && ["bin/cargo", "bin/rustc"].contains(&name) {
            true => row_selection::linked(&place),
            false => executable(&place, text),
        }
    }
    Laid {
        scratch,
        head,
        _removed: removed,
    }
}

/// `row_over` runs `row` over the case's fixture with the stand-ins of Git, of Cargo and of the
/// compiler first on the search path, a home
/// directory and a temporary directory of the case's own, a step summary named in the work
/// directory, which no run writes, and a workflow run's id that names a place in the receipts'
/// directory, where no rerun may make its run directory, and the variables that [`CALLER`]
/// lists for the case's stand-in value.
fn row_over(case: &Case, laid: &Laid) -> Ran {
    let scratch = &laid.scratch;
    let [top, work, out, tmp, home, git_directory, apart] =
        ["checkout", "work", "out", "tmp", "home", "git", "apart"].map(|name| scratch.join(name));
    let path = |path: &Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
    let directory = path(&work.join("e").join(""));
    let hosted = row_selection::shared(case.standin).is_some();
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
    if hosted {
        let host = row_selection::host().into_iter();
        environ.extend(host.map(|(name, value)| (name.into(), value.into())));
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
    let (code, stdout, stderr) = match case.standin {
        "group-mask" => masked(&top, &args, &environ),
        "library-tmp-in-evidence" | "library-tmp-in-git" => served(&top, &args, &environ),
        _ => CommandLine.run(&top, &args, &environ),
    };
    if case.standin == "library-tmp-in-git" {
        let held = fs::read_dir(git_directory.join("tmp")).expect("the directory lists");
        let held = held.count();
        assert_eq!(held, 0, "{}: the run left an entry there", case.name);
    }
    // The lane of `move-receipts-inside` moved the receipts' directory into a new directory of
    // the checkout and left a link to it at its old name. Both are taken back ahead of the
    // comparisons, which then read the directory that the run checked at its start: a receipt
    // there is one that the run published inside the checkout.
    if case.standin == "move-receipts-inside" {
        let inside = top.join("moved");
        fs::remove_file(&out).expect("the link is taken away");
        fs::rename(inside.join("out"), &out).expect("the directory is put back");
        fs::remove_dir(inside).expect("the directory of the checkout is taken away");
    }
    if case.standin == "stray-model" {
        fs::remove_file(top.join("tla/Stray.tla")).expect("the lane added its model");
    }
    let after = stands();
    assert!(
        before == after,
        "{}: the run changed the checkout, its index, the evidence or the home directory",
        case.name
    );
    // Under `move-copy`, `link-tree` and `lose-tree` a child moved the copy's worktree out of the
    // copy, and under the first two left a link at its name; under `swap-registration` it put
    // another directory in the place of the one that Git keeps for the worktree. The run leaves
    // its one copy as it stands, with the files of the worktree. The case then takes the link away
    // and removes the copy by the two commands that the refusal names, with the replaced
    // directory left where it is.
    let moved = ["move-copy", "link-tree", "lose-tree"].contains(&case.standin);
    if moved || case.standin == "swap-registration" {
        let listed = fs::read_dir(&tmp).expect("the temporary directory lists");
        let left: Vec<PathBuf> = listed.map(|left| left.expect("it reads").path()).collect();
        let [copy] = &left[..] else {
            panic!("{}: one copy stays, not {left:?}", case.name);
        };
        let tree = copy.join("tree");
        let target = match moved {
            true => scratch.join("moved").join(TARGET),
            false => tree.join(TARGET),
        };
        let held = fs::read_to_string(&target).ok();
        let committed = text(member(&recorded("checkout"), TARGET));
        assert_eq!(
            held,
            Some(committed),
            "{}: the run took {target:?}",
            case.name
        );
        if moved && case.standin != "lose-tree" {
            fs::remove_file(&tree).expect("the link is taken away");
        }
        let remove = ["worktree", "remove", "--force", "--force", &path(&tree)];
        git(&top, &remove).expect("the copy leaves the list");
        fs::remove_dir_all(copy).expect("the copy's directory is removed");
    }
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
    // The lane of `move-receipts` moved the receipts' directory aside and left a link to the
    // checkout in its place. The comparison above holds what the link leads to; the directory
    // that the run checked, taken back to its place, holds no receipt and no other entry.
    if case.standin == "move-receipts" {
        fs::remove_file(&out).expect("the link is taken away");
        fs::rename(scratch.join("out-aside"), &out).expect("the directory is put back");
        let checked = out.join("scripts");
        let held: Vec<_> = fs::read_dir(&checked).expect("it lists").collect();
        assert!(held.is_empty(), "{}: the run left {held:?}", case.name);
        fs::remove_dir(&checked).expect("the receipt's directory is taken away");
    }
    // The file behind the link of `shared-link` is held by the comparison above, and the link
    // is the fixture's own entry of the receipts' directory.
    if case.standin == "shared-link" {
        fs::remove_file(out.join("link")).expect("the link is taken away");
    }
    let left: Vec<_> = fs::read_dir(&out).expect("the receipts list").collect();
    // A place that the run refuses for its directory is left as it stood, and so is every
    // place where the run ends ahead of its reading of the place, as under a trace variable
    // of Git's that names a file and on the refusal of the command's words: the earlier receipt
    // stands there with its bytes. The case's own comparison then reads the directory without
    // it, as one that holds no receipt of this run.
    let untaken =
        ["shared-receipts", "git-trace", "git-events"].contains(&case.standin) || case.kept;
    if untaken {
        let kept = fs::read_to_string(&receipt).ok();
        assert_eq!(
            (kept.as_deref(), left.len()),
            (Some(EARLIER), 1),
            "{}: the run removed or wrote a file in a directory it refuses, or ahead of its reading of the place",
            case.name
        );
        fs::remove_file(&receipt).expect("the earlier receipt is taken away");
    }
    // Under a mask that leaves the group's write bit, the receipt is still one that its owner
    // alone can write: the place's check passed a directory, and says nothing of who may
    // write a file in it by the file's own mode.
    if case.standin == "group-mask" {
        let found = fs::metadata(&receipt).expect("the receipt stands");
        let mode = std::os::unix::fs::PermissionsExt::mode(&found.permissions());
        assert_eq!(mode & 0o022, 0, "{}: the mode is {mode:o}", case.name);
    }
    let receipt = fs::read_to_string(&receipt).ok();
    assert_eq!(
        left.len(),
        usize::from(receipt.is_some() || untaken),
        "{}: the run left {left:?}",
        case.name
    );
    Ran {
        code,
        stdout: String::from_utf8(stdout).expect("the report is UTF-8"),
        stderr: String::from_utf8(stderr).expect("the standard error is UTF-8"),
        head: laid.head.clone(),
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
/// standard error, names the lane run it judged as a stored one or its own from a clean tree, or
/// says that it judged none where a signal ended the reading of its plan,
/// and leaves the case's receipt: the row, the run's mode, the judge's words, the digests of
/// the row's statement file and mutant target at the commit, the verifier's name with a
/// digest, the report's outcome and detail, the head as the judged commit, the report's word
/// for the lane run, and a digest of the lane's saved receipt, which is `null` for a lane that a
/// signal stopped ahead of its receipt step and for no other run. A report's
/// detail holds one line and no word that opens with `/`. A report of a tool failure or of
/// an incomplete run ends its detail at the code, as `<subject>: <job> <code>`, and says the
/// case's text in that detail with what the run says beside it.
fn difference(case: &Case, run: &Ran) -> Option<String> {
    let report = json::parse(&run.stdout).unwrap_or(Value::Null);
    let said = case.said.replace("{head}", &run.head);
    let detail = text(member(&report, "detail"));
    let worded = format!("{detail}: {}", text(member(&report, "said")));
    let told = [&detail, &text(member(&report, "crash")), &run.stderr];
    let judged = member(&report, "outcome") != &Value::Null;
    let unkept = judged && matches!(case.exit, 2 | 3);
    let placed = detail.split_whitespace().any(|word| word.starts_with('/'));
    let outcome = OUTCOMES[usize::from(case.exit)];
    let planning = case.standin == "cut-comparison"
        || case.standin == "interrupt-copy" && case.said.contains(" stopped the reading of ");
    let evidence = match case.stored {
        _ if planning => "none",
        true => "stored",
        false => "clean-tree",
    };
    let mut holds = run.code == case.exit
        && told.iter().any(|told| told.contains(&said))
        && !placed
        && !detail.contains('\n')
        && (!unkept || detail.matches(": ").count() == 1 && worded.contains(&said))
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
        let run_of = member(&receipt, "run");
        let identity = match run_of {
            Value::Object(run) => run.get("lane_receipt_sha256"),
            _ => None,
        };
        let stopped = [
            " stopped the lane's run",
            " ended the lane's step ",
            " stopped the reading of ",
            " stopped the comparison of ",
        ];
        let stopped = stopped.iter().any(|stopped| case.said.contains(stopped));
        let digit = |digit: u8| matches!(digit, b'0'..=b'9' | b'a'..=b'f');
        let hexadecimal = |digest: &str| digest.len() == 64 && digest.bytes().all(digit);
        let identified = match identity {
            Some(Value::Null) => stopped,
            Some(digest @ Value::String(_)) => !stopped && hexadecimal(&text(digest)),
            _ => false,
        };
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
            && text(member(run_of, "commit")) == run.head
            && text(member(run_of, "evidence")) == evidence
            && identified
            && text(member(&report, "receipt")).ends_with("/out/r.json");
    }
    (!holds).then(|| format!("{} ({}): {run:?}", case.name, case.shows))
}

/// The credited run of the fixture's first row on the stored lane run, which each row of the
/// table starts from.
#[rustfmt::skip]
pub(super) const GOOD: Case = Case {
    name: "", shows: "", committed: &[], change: &[], evidence: &[], judged: false, revision: None, stored: true,
    standin: "", row: ONE, words: &[], mutant: [OLD, NEW], mutated: false, receipt: RECEIPT, kept: false, exit: 0, said: "",
    leaves: "credited",
};
/// A run that refuses its request: exit 2 and no receipt.
pub(super) const REFUSED: Case = Case {
    exit: 2,
    leaves: "",
    ..GOOD
};
/// A mutant run whose row's own check rejects the mutant, and one that leaves no receipt.
pub(super) const REJECTED: Case = Case {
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
/// The selection's saved report as a refused judgment whose reason names a place of the
/// lane's host.
const SELECTION_PLACED: &[Edit] = &[(
    "e/report.json",
    r#""credited": true, "module": null, "policy_gaps": [], "reason": null"#,
    r#""credited": false, "module": null, "policy_gaps": [], "reason": "the saved judgment refused at /srv/lane/report.json""#,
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
pub(super) const OTHER_REVISION: &str = "0123456789abcdef0123456789abcdef01234567";
/// The stand-in lane without its copy of the evidence, so the clean-tree run leaves none.
const NO_EVIDENCE: &[Edit] = &[("scripts/rust-lane.sh", "cp fixture/e/* \"$EVIDENCE\"/", ":")];
const NO_REPORT: &[Edit] = &[(
    "scripts/rust-lane.sh",
    "cp fixture/e/* \"$EVIDENCE\"/",
    "echo 'the lane starts' >&2\n    echo 'scripts/rust-lane.sh: line 594: SPDK_PKG_CONFIG_PATH: unbound variable' >&2\n    echo >&2\n    exit 1",
)];
/// The inventory with the package's integration test among its targets, and the lane's
/// listings and run with that target behind the library: it lists and passes one test of its
/// own, and none of the library's.
pub(super) const SECOND_TARGET: &[Edit] = &[(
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
/// The lane's listings and run where the second package's integration test alone ran under
/// the name `replay_it`, the first package's being built under a feature that the lane does
/// not turn on. Cargo names a test executable by its target's name and a hash, and its source
/// by a path below its package, so the header of the second package's executable names no
/// package, and the run reads as [`SECOND_RAN`] does.
const MEMBER_RAN: &[Edit] = SECOND_RAN;
/// The inventory with the first package's integration test among its targets and with the
/// second package, whose one target is its integration test of another name; and the lane's
/// listings and run with both integration tests behind the library, each with one test of
/// its own.
const APART_TARGETS: &[Edit] = &[
    SECOND_TARGET[0],
    (
        "scripts/test-inventory.json",
        "\"ordinary\": {\n    \"replay\": {",
        "\"ordinary\": {\n    \"replay-guest\": {\n      \"targets\": [\n        \"guest_it\"\n      ]\n    },\n    \"replay\": {",
    ),
];
/// The inventory with the package's integration test among its targets and with the second
/// record's test under it, and the catalog with that test, `it::binds`, as the second
/// record's one test. The inventory names the target by its test executable, `replay_it`,
/// whatever dash the target's own name holds.
const IT_RECORD: &[Edit] = &[
    SECOND_TARGET[0],
    (
        "scripts/test-inventory.json",
        "\"replay_it\"\n      ],\n      \"required\": {",
        "\"replay_it\"\n      ],\n      \"required\": {\n        \"replay_it\": {\n          \"modules\": [\n            \"it\"\n          ],\n          \"tests\": [\n            \"it::binds\"\n          ]\n        },",
    ),
    (
        "verification/obligations.json",
        "\"tests\": [\n        \"unit::two\"\n      ],",
        "\"tests\": [\n        \"it::binds\"\n      ],",
    ),
];
/// The source of the package's integration test, at the file that the lane's run of
/// [`SECOND_RAN`] names, with the one test that run reports and a record of [`IT_RECORD`]
/// cites. The verifier reads a cited test of the target `replay_it` from this file of the
/// crate, and refuses a catalog that cites one where the crate holds no such file.
const IT_SOURCE: (&str, &str) = (
    "crates/replay/tests/replay_it.rs",
    "mod it {\n    #[test]\n    fn binds() {}\n}\n",
);
const APART_RAN: &[Edit] = &[
    SECOND_RAN[0],
    SECOND_RAN[1],
    SECOND_RAN[2],
    (
        "e/list.txt",
        "it::binds: test\n\n1 test, 0 benchmarks\n",
        "it::binds: test\n\n1 test, 0 benchmarks\n\n     Running tests/guest_it.rs (target/debug/deps/guest_it-2b3c4d5e6f7a8b9c)\nit::guests: test\n\n1 test, 0 benchmarks\n",
    ),
    (
        "e/ignored.txt",
        "\n\n0 tests, 0 benchmarks\n",
        "\n\n0 tests, 0 benchmarks\n\n     Running tests/guest_it.rs (target/debug/deps/guest_it-2b3c4d5e6f7a8b9c)\n\n0 tests, 0 benchmarks\n",
    ),
    (
        "e/run.txt",
        "finished in 0.02s\n",
        "finished in 0.02s\n\n     Running tests/guest_it.rs (target/debug/deps/guest_it-2b3c4d5e6f7a8b9c)\n\nrunning 1 test\ntest it::guests ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.03s\n",
    ),
];
/// The workflow without its pin of DPDK's commit, with its pin of the nightly toolchain
/// behind a quote that nothing closes, and with its pin of SPDK's version bare in a form that
/// YAML reads as a number.
const NO_PIN: &[Edit] = &[(WORKFLOW, "  DPDK_COMMIT: cf36799c\n", "")];
const OPEN_PIN: &[Edit] = &[(WORKFLOW, "\"nightly-2026-07-27\"", "\"nightly-2026-07-27")];
const BARE_PIN: &[Edit] = &[(WORKFLOW, "SPDK_VERSION: \"25.5.1\"", "SPDK_VERSION: 25.10")];
/// The credited detail of the fixture's first row.
const CREDITED: &str = "unit-one: workspace credited at {head}; unit::one ... ok; control unit::negative_control ... ok";
/// The line by which the first unit's test rejects the fixture's mutant.
const REJECTION: &str =
    "unit::one FAILED: the counter moved by 2: the counter moved by 2, the statement has 1";

/// The table: the six needs every body of work has of the judge, each exit, and the falsifiers
/// of four properties, each named by the words that open a row's `shows`: no credit without a
/// judgment of the selection, equal keys for two runs of one row at one commit, a rejection
/// that is the row's own check's, and the receipt as the one write of a run.
#[rustfmt::skip]
const CASES: &[Case] = &[
    Case { name: "a record the lane's run credited",
        shows: "the selection, by one obligation record; exit 0",
        said: CREDITED, ..GOOD },
    Case { name: "exact tests of one cargo target",
        shows: "the selection, by exact tests; each holds an ok outcome in the lane's receipt",
        row: UNITS, said: "replay lib: workspace credited at {head}; unit::two ... ok; unit::one ... ok", ..GOOD },
    Case { name: "an exact test with no ok outcome",
        shows: "no credit without a judgment: exit 0 on a test the run did not pass; exit 1",
        row: GUEST, exit: 1, said: "replay lib: workspace missing-result: guest::binds has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "an exact test that failed in the lane's run",
        shows: "the selection: an exact test is held to the rule of a record's test, so its failure is exit 1 behind the passed-over refusals, as the record's is",
        evidence: FAILED, judged: true, row: UNITS, exit: 1,
        said: "replay lib: workspace missing-result: unit::one has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "a record's test with no ok outcome behind passed-over refusals",
        shows: "no credit without a judgment: exit 0 on a record the run refused; the refused selection and the failed raw run are passed over; exit 1",
        evidence: FAILED, judged: true, exit: 1,
        said: "unit-one: workspace missing-result: unit::one has no ok outcome", leaves: "mismatch", ..GOOD },
    Case { name: "refusals that are passed over or name another record",
        shows: "no credit without a judgment: exit 0 on passed-over refusals and refusals under other records alone",
        evidence: FAILED, judged: true, row: TWO,
        said: "no refusal names the row's selection, and a run with a refusal credits none", ..REFUSED },
    Case { name: "a passed-over refusal alone",
        shows: "no credit without a judgment: exit 0 on passed-over refusals alone",
        evidence: SELECTION,
        said: "unit-one: workspace selection-refused: the saved judgment refused; no refusal names the row's selection", ..REFUSED },
    Case { name: "a refusal of the lane's run whose reason names a place of the lane's host",
        shows: "equal keys: a report's detail that holds an absolute path: a tool failure's detail ends at the code, as an incomplete run's does, and the lane's own words stand beside it in what the run says; exit 2 and no receipt",
        evidence: SELECTION_PLACED,
        said: "unit-one: workspace selection-refused: the saved judgment refused at /srv/lane/report.json; no refusal names the row's selection", ..REFUSED },
    Case { name: "a run that executed nothing",
        shows: "no credit without a judgment: exit 0 on zero executions, which are passed over: the record's own refusal behind them decides; exit 1",
        evidence: NOTHING_RAN, judged: true, exit: 1,
        said: "unit-one: workspace missing-result: ", leaves: "mismatch", ..GOOD },
    Case { name: "a lane run that was cancelled",
        shows: "an interrupted run; exit 3",
        evidence: CANCELLED, exit: 3, said: "unit-one: workspace timeout: ", leaves: "incomplete", ..GOOD },
    Case { name: "a cancelled lane run whose marker names a place of its host",
        shows: "equal keys: an incomplete run's key holds the refusal's code and no text of the lane's own run, so the run stays exit 3 and its key holds no path",
        evidence: KILLED, exit: 3, said: "unit-one: workspace timeout: ", leaves: "incomplete", ..GOOD },
    Case { name: "a replaced object of the judged commit",
        shows: "one full commit: a replace ref of the repository gives the judgment no byte, so the receipt's digests are the commit's own",
        standin: "replace", said: CREDITED, ..GOOD },
    Case { name: "a signal at the run's read of the commit that HEAD names",
        shows: "an interrupted run: a signal that reaches the command while its first Git child reads the commit that HEAD names is recorded, where a command with no handler yet ends by the signal with no report; the run goes on to its end and ends as incomplete and not as the verdict it would give; exit 3 with an incomplete report and receipt",
        standin: "interrupt-opening", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the verdict", leaves: "incomplete", ..GOOD },
    Case { name: "a signal that also ends the Git child of the run's read of the commit that HEAD names",
        shows: "a step's failure under a signal: the signal reaches the command and the Git child that reads the commit that HEAD names, as a terminal's interrupt reaches both, so the command reads no commit and ends by that step's failure with its report, where a command with no handler yet ends by the signal with none; exit 2 and no receipt",
        standin: "cut-opening", said: "git rev-parse --verify HEAD^{commit} failed", ..REFUSED },
    Case { name: "a signal inside the closing comparison of the checkout",
        shows: "an interrupted run: the closing comparison reads the checkout's every entry, and a signal recorded during it is read behind it, ahead of the detail and the receipt: the run ends as incomplete and not as the verdict it interrupted; exit 3",
        row: UNITS, standin: "interrupt-closing", exit: 3,
        said: "replay lib: workspace interrupted: signal 15 ahead of the verdict", leaves: "incomplete", ..GOOD },
    Case { name: "a signal that also ends the Git child of the closing comparison",
        shows: "an interrupted run: a signal that reaches the command and the Git child of its closing comparison, as a terminal's interrupt reaches both, ends that child with no entry read, so no comparison holds the checkout to the judged commit: the run ends as incomplete, with the comparison's failure beside the signal, and not as a tool failure; exit 3 and no receipt, which would name a commit that no comparison held. The row above is the signal that reaches the command alone, and the row below the same failed read with no signal",
        row: UNITS, standin: "cut-closing", exit: 3,
        said: "replay lib: workspace interrupted: signal 15 ahead of the verdict, and the closing comparison of the checkout did not pass: git --work-tree=. ls-files -v failed", leaves: "", ..GOOD },
    Case { name: "a closing comparison whose Git child fails with no signal recorded",
        shows: "a tool failure stays one: the Git child of the closing comparison ends unsuccessfully and the command recorded no signal, so the run ends as the comparison's own refusal; exit 2 and no receipt",
        row: UNITS, standin: "fail-closing", said: "git --work-tree=. ls-files -v failed", ..REFUSED },
    Case { name: "a signal that also ends the Git child of the closing listing of untracked sources",
        shows: "an interrupted run: the closing comparison ends with a listing of the entries that Git does not track among a package's sources, and a signal that ends that listing's Git child ends the run as it ends one inside the comparison of the commit's entries; exit 3 and no receipt",
        row: UNITS, standin: "cut-listing", exit: 3,
        said: "replay lib: workspace interrupted: signal 15 ahead of the verdict, and the closing comparison of the checkout did not pass: git lists no whole set of the entries it does not track under crates: git ls-files failed", leaves: "", ..GOOD },
    Case { name: "a stored record's run under a signal inside the closing comparison of the checkout",
        shows: "an interrupted run: a run on a stored lane run that judges a record makes no scratch copy and holds the command's handlers all the same, so a signal inside its closing comparison is recorded and read behind it, as in a run of exact tests; exit 3 with an incomplete report and receipt, where a command with no handler would end by the signal and leave no report",
        standin: "interrupt-closing", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the verdict", leaves: "incomplete", ..GOOD },
    Case { name: "a stored record's run under a signal that also ends the Git child of the closing comparison",
        shows: "an interrupted run: the same run under the signal that reaches the command and the Git child of its closing comparison; exit 3 and no receipt, as in a run of exact tests",
        standin: "cut-closing", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the verdict, and the closing comparison of the checkout did not pass: git --work-tree=. ls-files -v failed", leaves: "", ..GOOD },
    Case { name: "a stored record's run under a signal that also ends the Git child of the closing listing of untracked sources",
        shows: "an interrupted run: the same run under the signal that ends the Git child of the closing listing; exit 3 and no receipt, as in a run of exact tests",
        standin: "cut-listing", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the verdict, and the closing comparison of the checkout did not pass: git lists no whole set of the entries it does not track under crates: git ls-files failed", leaves: "", ..GOOD },
    Case { name: "a temporary directory inside the stored evidence directory",
        shows: "the receipt is the one write: a file written into the stored evidence: the admission's census makes its directory under the process's temporary directory and writes two files there on every run, so a temporary directory inside the tree, its Git directories or the stored evidence is refused ahead of the census; exit 2 with no receipt and nothing made there. Every stored row of the table is the control with a temporary directory outside",
        standin: "tmp-in-evidence", said: "stands inside", ..REFUSED },
    Case { name: "a library caller whose environment names a temporary directory inside the stored evidence",
        shows: "the receipt is the one write: a file of the run's own inside the stored evidence: the tool's executable takes the command's environment from its process, and a caller of the library gives the command an environment of its own, whose TMPDIR a scratch copy stands under while the admission's census stages under the process's; the command resolves both ahead of the census and refuses two that differ, so that one check holds every file of the run's own; exit 2 with no receipt and nothing made in the evidence",
        standin: "library-tmp-in-evidence", said: "the command's environment names the temporary directory", ..REFUSED },
    Case { name: "a library caller whose environment names a temporary directory inside the Git directory",
        shows: "the receipt is the one write: the same for a temporary directory inside the repository's Git directory, which the making of a scratch copy does not refuse by itself; exit 2 with no receipt and nothing made there",
        standin: "library-tmp-in-git", said: "the command's environment names the temporary directory", ..REFUSED },
    Case { name: "a stored record's run under a temporary directory that every user can write",
        shows: "the receipt is the one write: files of the run's own under a name that another user can replace: the admission's census makes its directory under the temporary directory on every run, a run on a stored lane run that judges a record and makes no scratch copy among them; a temporary directory that its group or others can write, with no sticky bit, is refused ahead of the census; exit 2 with no receipt",
        standin: "shared-tmp", said: "is writable by its group or by other users and has no sticky bit", ..REFUSED },
    Case { name: "a stored record's run under a temporary directory in a directory that every user can write",
        shows: "the receipt is the one write: the same for a temporary directory of the caller's alone whose parent every user can write, with no sticky bit: the directory's own mode protects the files in it and not its name, which a writer of the parent can give to another directory; exit 2 with no receipt",
        standin: "open-above-tmp", said: "/work/open, which is writable by its group or by other users and has no sticky bit", ..REFUSED },
    Case { name: "a stored record's run under a temporary directory in a sticky directory that every user can write",
        shows: "the twin of the row above: in a directory with the sticky bit an entry is renamed by its owner alone, so a temporary directory of the caller's there keeps its name, as one under a plain /tmp does; exit 0 as before",
        standin: "sticky-above-tmp", said: CREDITED, ..GOOD },
    Case { name: "a stored record's run under a sticky temporary directory that every user can write",
        shows: "the twin of the rows above: a temporary directory with the sticky bit keeps the name of the census's own directory in it, so a run that makes no scratch copy is judged as before; exit 0. A run that makes a scratch copy there is refused by the copy's stronger rule, in the table's last row",
        standin: "sticky-tmp", said: CREDITED, ..GOOD },
    Case { name: "a caller whose Git appends its trace to a file",
        shows: "the receipt is the one write: a file that the command did not ask for: each Git child of a run would append its trace to the file that the caller's GIT_TRACE names, ahead of and behind the reading of the receipt's place; exit 2 ahead of any Git call, with nothing written and the earlier receipt as it stood",
        standin: "git-trace", said: "GIT_TRACE names a file", ..REFUSED },
    Case { name: "a caller whose Git writes its event trace to a file",
        shows: "the receipt is the one write: the same for a trace variable of the second trace library",
        standin: "git-events", said: "GIT_TRACE2_EVENT names a file", ..REFUSED },
    Case { name: "a caller whose Git sends its trace to standard error",
        shows: "a trace that names no file stays the caller's: the run is judged as before",
        standin: "git-trace-stderr", said: CREDITED, ..GOOD },
    Case { name: "a caller whose Git configuration names a file for the event trace",
        shows: "the receipt is the one write: a file that the command did not ask for: a target of the event trace in the caller's own Git configuration, with no trace variable set, has each Git child append its events to that file; the command's Git children run with the three targets of that trace set off where the caller's environment leaves them unset, so the run writes its receipt and nothing else; exit 0",
        standin: "configured-trace", said: CREDITED, ..GOOD },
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
    Case { name: "entries of the judged commit under names that are no plain text of a path",
        shows: "one full commit: a file whose name holds a tab, a file whose name is no UTF-8 and a link under a name with a tab are entries as every other: with a clean status and ordinary marks the stored judgment credits the row",
        standin: "odd-names", said: CREDITED, ..GOOD },
    Case { name: "entries under such names in a repository whose Git prints a name unquoted",
        shows: "one full commit: the command's probes of the status and of the index's marks need no name of UTF-8, whatever quoting the repository's configuration asks of Git",
        standin: "raw-names", said: CREDITED, ..GOOD },
    Case { name: "a change of bytes under a name with a tab, which a clean filter hides from Git's status",
        shows: "one full commit: an entry under such a name is held to the commit by its bytes as every other; exit 2 and no receipt",
        standin: "odd-bytes", said: "otherwise than the commit lists it", ..REFUSED },
    Case { name: "an execute bit under a name that is no UTF-8, which Git's status does not read",
        shows: "one full commit: an entry under such a name is held to the commit by its execute bit as every other; exit 2 and no receipt",
        standin: "odd-mode", said: "otherwise than the commit lists it", ..REFUSED },
    Case { name: "a link under a name with a tab that leads elsewhere than the commit's",
        shows: "one full commit: a link under such a name is held to the commit by its target; exit 2 and no receipt",
        standin: "odd-link", said: "the checkout holds a tracked change", ..REFUSED },
    Case { name: "a judged commit that lists a submodule's entry",
        shows: "one full commit: an entry that the comparison does not read: a submodule's files stand in a repository of their own and Git's status shows no change of them, so the command has compared nothing at that name and credits no row of the commit; exit 2 and no receipt",
        standin: "submodule",
        said: "the commit lists \"sub\", which is a submodule's entry, whose files no comparison reads: the command has not compared the entry with the checkout", ..REFUSED },
    Case { name: "a receipt behind a directory that does not stand",
        shows: "the receipt is the one write: a place that the system does not reach by the path as given resolves to no other place; exit 2 with nothing written",
        receipt: "{out}/none/../r.json", said: "names no file in a directory", ..REFUSED },
    Case { name: "a lane-level refusal",
        shows: "no credit without a judgment: exit 0 on a run the credit refuses; exit 2",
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
        shows: "no credit without a judgment: exit 0 on passed-over refusals alone, for exact tests as for a record",
        evidence: SELECTION, row: UNITS,
        said: "replay lib: workspace selection-refused: the saved judgment refused; no refusal names the row's selection", ..REFUSED },
    Case { name: "a record of another job than the judge's",
        shows: "no credit without a judgment: exit 0 on a record the run did not judge: the judge selects a record that the catalog holds under another job, which the lane's run judges under no name; exit 2 ahead of the live judgment",
        row: OTHER_JOB, said: "selects the record ledger-one, which is no record of the job workspace", ..REFUSED },
    Case { name: "a record of another job than the judge's, over a lane run that was cancelled",
        shows: "no credit without a judgment: an incomplete receipt for a row that names no record of its lane: the cancelled run's refusal names no record and stands ahead of the look into the records the run judged, so the row would end at exit 3 with a receipt; the record is held to the judge's job ahead of the live judgment; exit 2 and no receipt",
        row: OTHER_JOB, evidence: CANCELLED,
        said: "selects the record ledger-one, which is no record of the job workspace", ..REFUSED },
    Case { name: "a record that the catalog lacks, over a lane run that was cancelled",
        shows: "no credit without a judgment: an incomplete receipt for a row whose record no catalog holds: the judge's record is looked up ahead of the live judgment, for every arm; exit 2 and no receipt",
        row: ABSENT, evidence: CANCELLED,
        said: "selects the record no-such-record, which the catalog lacks", ..REFUSED },
    Case { name: "a lane run and a receipt of another revision",
        shows: "one full commit: the commit that the lane recorded and its receipt names is not the head",
        revision: Some(OTHER_REVISION),
        said: "the stored lane run is held to no commit that its tests ran on: its commit.txt holds \"0123456789abcdef0123456789abcdef01234567\\n\", and the judged commit is {head}", ..REFUSED },
    Case { name: "a commit record rewritten to the head behind a receipt of another revision",
        shows: "one full commit: the record names the head, and the receipt that the lane saved names another commit, so the comparison of the saved receipt with the derived one refuses the run",
        revision: Some(OTHER_REVISION), standin: "rewritten-record",
        said: "unit-one: workspace unbound-input: the imported receipt differs from the receipt derived from the evidence", ..REFUSED },
    Case { name: "a checkout that moved between the lane and the receipt step",
        shows: "one full commit: the lane ran on one commit and the receipt step read a later one; the receipt step refuses the record of the other commit and saves no receipt, so the row ends at the evidence that holds none",
        standin: "moved-checkout",
        said: "which holds no receipt.json: a stored lane run holds the receipt that the lane's receipt step, verify-receipts credit, saved in its evidence directory", ..REFUSED },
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
    Case { name: "a ledger path that names no file",
        shows: "exit 2 for a ledger argument that names no file of the judged commit, by the ledger's read",
        words: &["row", "--ledger", "verification/e/none.json", "--row", ONE, "--job", "workspace", "--record", "unit-one"],
        said: "verification/e/none.json is no verification ledger of the judged commit", ..REFUSED },
    Case { name: "a keyed job's judge with no module over a ledger path that names no file",
        shows: "the module's check stands ahead of the ledger's read: the words of the row above for a keyed job with no module end at exit 2 by the module's sentence, and an earlier receipt stays; a row that read the ledger ahead of the module's check would say that the path is no verification ledger",
        words: &["row", "--ledger", "verification/e/none.json", "--row", ONE, "--job", "loom", "--record", "unit-one"], kept: true,
        said: "row takes --module by the job: the job \"loom\" takes --module with a value, the module that keys its records, and the command's words name none", ..REFUSED },
    Case { name: "a statement file that no commit holds",
        shows: "one full commit: a row's file that the checkout holds and the judged commit lacks gives no receipt",
        row: UNTRACKED, said: "the row's statement.path verification/e/later.md is no regular file of the judged commit", ..REFUSED },
    Case { name: "a judge that is none of the form",
        shows: "exit 2 for a row whose judge the pointer rule refuses, told apart from other words",
        words: &["row", "--ledger", LEDGER, "--row", FORMLESS, "--job", "workspace", "--record", "unit-one"],
        said: "the judge of the row e-holds-a-judge-of-no-form is not `scripts/tool.sh verify-receipts row", ..REFUSED },
    Case { name: "words that are none of the form",
        shows: "exit 2 for words that no judge may hold, ahead of the place: an earlier receipt stays",
        row: FORMLESS, kept: true, said: "the command's words are not `scripts/tool.sh verify-receipts row", ..REFUSED },
    Case { name: "a word that is an absolute path",
        shows: "equal keys: exit 2 for a word that a second checkout would hold under another name; the words are refused ahead of the place, so an earlier receipt stays",
        words: &["row", "--ledger", LEDGER, "--row", ONE, "--job", "workspace", "--record", "/unit-one"], kept: true,
        said: "the command's words hold an absolute path, /unit-one", ..REFUSED },
    Case { name: "a job given twice",
        shows: "exit 2 for a shared option given twice: the last is not taken for the judge's; the receipt is the one write: the words are refused ahead of the place, so an earlier receipt at the place stays",
        words: &["{judge}", "--job", "workspace"], kept: true, said: "row takes --job once", ..REFUSED },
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
    Case { name: "a project file that no commit holds, over a catalog the admission refuses",
        shows: "the project file is read ahead of the admission in every run: a run with no mutant on a judge whose project file the judged commit lacks answers with that refusal, and not behind the admission's whole run with the admission's",
        committed: BASELINE, row: NO_PROJECT, said: "the project file verification/none.yaml is no file of the judged commit", ..REFUSED },
    Case { name: "assumptions that are no list",
        shows: "an assumed record: assumptions of another form are refused, not read as none",
        row: ASSUMES_TEXT, said: "the assumptions of the row e-assumes-in-a-text are no list of texts", ..REFUSED },
    Case { name: "a mutant of two lines",
        shows: "the mutant: one line; exit 2 for an old text that holds a line feed",
        mutant: ["fetch_add(1, Ordering::Relaxed)\\n", NEW], said: "holds a mutant whose mutant.old holds a line feed: a mutant is one line", ..REFUSED },
    Case { name: "a mutant whose new text is two lines",
        shows: "the mutant: one line; exit 2 for a new text that holds a line feed",
        mutant: [OLD, "fetch_add(2, Ordering::Relaxed)\\n"], said: "holds a mutant whose mutant.new holds a line feed: a mutant is one line", ..REFUSED },
    Case { name: "a lane no arm serves",
        shows: "exit 2 for a job with no arm: no fallback judge",
        row: OTHER_ARM, said: "no arm of row serves the job genmc", ..REFUSED },
    Case { name: "a keyed job's judge with no module",
        shows: "exit 2 and no receipt for words of a keyed job that name no module, ahead of the place, of the row's read and of the arm's lookup: an earlier receipt stays",
        words: &["row", "--ledger", LEDGER, "--row", OTHER_ARM, "--job", "loom", "--record", "unit-one"], kept: true,
        said: "row takes --module by the job: the job \"loom\" takes --module with a value, the module that keys its records, and the command's words name none", ..REFUSED },
    Case { name: "a keyed job's judge with an empty module",
        shows: "exit 2 and no receipt for an empty module, which names none: an earlier receipt stays",
        words: &["row", "--ledger", LEDGER, "--row", OTHER_ARM, "--job", "loom", "--module", "", "--record", "unit-one"], kept: true,
        said: "row takes --module by the job: the job \"loom\" takes --module with a value, the module that keys its records, and the command's words name none", ..REFUSED },
    Case { name: "a module given twice",
        shows: "exit 2 and no receipt for two modules: the last is not taken for the judge's, and an earlier receipt stays",
        row: OTHER_ARM, words: &["{judge}", "--module", "pr"], kept: true, said: "row takes --module once", ..REFUSED },
    Case { name: "a module other than the row's",
        shows: "exit 2 and no receipt for a module that the row's judge does not name: the row is judged on no run of another module",
        words: &["row", "--ledger", LEDGER, "--row", OTHER_ARM, "--job", "genmc", "--module", "scheduled", "--record", "unit-one"],
        said: "the judge of the row e-names-a-lane-with-no-arm is `scripts/tool.sh verify-receipts row --ledger verification/e/ledger.json --row e-names-a-lane-with-no-arm --job genmc --module pr --record unit-one`, not the command's words", ..REFUSED },
    Case { name: "a module for a record of the workspace lane",
        shows: "exit 2 and no receipt for a module on a job that no module keys, for a record: an earlier receipt stays",
        words: &["{judge}", "--module", "credit_model"], kept: true,
        said: "row takes --module by the job: the job \"workspace\" takes no --module, which keys the records of another job, and the command's words name the module \"credit_model\"", ..REFUSED },
    Case { name: "a module for exact tests of the workspace lane",
        shows: "exit 2 and no receipt for a module on a job that no module keys, for exact tests: an earlier receipt stays",
        row: UNITS, words: &["{judge}", "--module", "credit_model"], kept: true,
        said: "row takes --module by the job: the job \"workspace\" takes no --module, which keys the records of another job, and the command's words name the module \"credit_model\"", ..REFUSED },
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
    Case { name: "a mutant target no frozen path covers, over a catalog the admission refuses",
        shows: "the mutant's request is read ahead of the admission: a request that the row and the judged commit alone refuse answers with its own refusal, and not behind the admission's whole run with the admission's",
        committed: BASELINE, row: UNFROZEN,
        said: "no item of frozen_paths of the project file verification/unfrozen.yaml covers the mutant's target crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "an unapplied mutant over a catalog the admission refuses",
        shows: "the mutant's request is read ahead of the admission: an old text that does not stand once is refused by the judged commit's own file",
        committed: BASELINE, mutant: ["fetch_add(9, Ordering::Relaxed)", NEW],
        said: "the mutant's old text stands 0 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "an evidence directory that does not stand, over a catalog the admission refuses",
        shows: "the evidence directory is read ahead of the admission: a path at which nothing stands is the caller's slip, and the refusal names the variable in place of a crash on a receipt.json behind the admission's whole run",
        committed: BASELINE, stored: false, standin: "absent-evidence",
        said: "/none, which cannot be read as a directory: No such file or directory (os error 2); name the evidence directory of a stored lane run, or unset EVIDENCE to run the lane's recipe", ..REFUSED },
    Case { name: "an evidence path that names a file",
        shows: "the evidence directory is read ahead of the admission: a file at the path is no evidence directory, where a check that the path stands would pass it",
        committed: BASELINE, stored: false, standin: "file-evidence",
        said: "/bin/git, which is no directory; name the evidence directory of a stored lane run, or unset EVIDENCE to run the lane's recipe", ..REFUSED },
    Case { name: "an evidence directory that holds no receipt of the lane",
        shows: "the evidence directory is read ahead of the admission: a lane run whose receipt step did not run holds no receipt.json, and the refusal names the step that saves one",
        committed: BASELINE, stored: false, standin: "bare-evidence",
        said: "/bin, which holds no receipt.json: a stored lane run holds the receipt that the lane's receipt step, verify-receipts credit, saved in its evidence directory", ..REFUSED },
    Case { name: "a sampled row that assumes a record",
        shows: "an assumed record: resolved in the catalog and named at the detail's end",
        row: ASSUMES, said: "control unit::negative_control ... ok; assumes ledger-one", ..GOOD },
    Case { name: "an assumed record the catalog lacks",
        shows: "an assumed record that does not resolve; exit 2",
        row: ASSUMES_NONE, said: "assumes the record no-such-record, which the catalog lacks", ..REFUSED },
    Case { name: "an assumed record whose id holds the mark that parts a detail's entries",
        shows: "an assumed record: an id that a detail would hold as two entries, one of them a test's, is refused by its form ahead of the catalog; exit 2",
        row: ASSUMES_ENTRIES, said: "assumes a record whose id is no word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :, which a detail holds as one entry", ..REFUSED },
    Case { name: "an assumed record whose id opens with a slash",
        shows: "an assumed record: an id that opens with / is refused by its form, as the admission refuses it, ahead of the catalog and of any judgment: a detail that ends in it holds an absolute path; exit 2",
        row: ASSUMES_SLASH, said: "assumes a record whose id is no word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :", ..REFUSED },
    Case { name: "an assumed record whose id holds a rooted part behind a colon",
        shows: "equal keys: a detail with an absolute path: the part of the id behind the colon is one that the reader of a detail's absolute paths takes as a place outside the tree, so the id is refused by its form where the row is read, as the admission refuses it, though it resolves in the catalog; exit 2 ahead of any judgment",
        committed: ROOTED_ID, judged: true, row: ASSUMES_ROOTED,
        said: "assumes a record whose id is no word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :", ..REFUSED },
    Case { name: "an assumed record whose id holds a rooted part behind a colon, under --mutant",
        shows: "equal keys: a mutant's receipt behind a live judgment that no key holds: the same refusal where the row is read; exit 2, and no rerun is built, which would leave its trace",
        committed: ROOTED_ID, judged: true, row: ASSUMES_ROOTED, standin: "trace",
        said: "assumes a record whose id is no word of [A-Za-z0-9_./:-] that holds no absolute path, at its start or behind a :", ..UNJUDGED },
    Case { name: "an assumed record on a row that is not sampled",
        shows: "an assumed record: a row of strength sampled alone may name one",
        row: ASSUMES_PROVED, said: "which a row of strength sampled alone may", ..REFUSED },
    Case { name: "a row whose mutant holds no expected text",
        shows: "exit 2 for a row with no text of its own check to reject its mutant",
        row: NO_MUTANT, said: "holds a mutant with no expected text", ..REFUSED },
    Case { name: "a row whose expected text holds a control character",
        shows: "the rejection is the row's own check's: a mutant receipt with no line that holds the text: a NUL stands for each line the reader of an expected failure text leaves out, so such a text would match every failure",
        row: EXPECT_CONTROL, said: "holds a mutant whose expected text holds a control character", ..REFUSED },
    Case { name: "a row whose expected text holds the line separator",
        shows: "the rejection is the row's own check's: a rejection that rests on bytes which never stood together: the reader of a quoted output takes the quote mark out behind each line break, the two separators among them, and the arm parts a stream at the line feed alone, so a text with a separator could match across them; exit 2 where the row is read",
        row: EXPECT_LINE_SEPARATOR, said: "holds a mutant whose expected text holds a control character or a line separator", ..REFUSED },
    Case { name: "a row whose expected text holds the paragraph separator",
        shows: "the rejection is the row's own check's: the same for the second of the two separators",
        row: EXPECT_PARAGRAPH_SEPARATOR, said: "holds a mutant whose expected text holds a control character or a line separator", ..REFUSED },
    Case { name: "a row whose expected text opens with a space",
        shows: "the rejection is the row's own check's: a rejection's line is published without the white space at its ends, so a text with white space at an end is one no detail holds as the test printed it; exit 2 where the row is read",
        row: EXPECT_SPACED, said: "its mutant.expect, opens or ends with white space", ..REFUSED },
    Case { name: "a row whose expected text holds the replacement character",
        shows: "the rejection is the row's own check's: the reading of a line that is no UTF-8 writes that character, so such a text could stand in a published line where the test printed none; exit 2 where the row is read",
        row: EXPECT_REPLACED, said: "its mutant.expect, holds the replacement character", ..REFUSED },
    Case { name: "a row whose expected text opens with a slash",
        shows: "equal keys: a rejection that no key can hold: a rejection's detail holds the row's expected text as words of its own, and a word that opens with a slash is an absolute path to the reading of a key, though the test's line holds it inside a relative path; such a text is one no rejection rests on; exit 2 where the row is read",
        row: EXPECT_ROOTED, said: "its mutant.expect, holds an absolute path", ..REFUSED },
    Case { name: "an option of another command",
        shows: "exit 2 for words that are not the judge's, ahead of the reading of the receipt's place",
        words: &["{judge}", "--evidence", "e"], receipt: "", said: "--evidence is no option of row", ..REFUSED },
    Case { name: "a module with no operand",
        shows: "exit 2 for --module with no operand, ahead of the option that follows it: the tool's reader refuses the words ahead of row, so no place is read and an earlier receipt stays",
        words: &["{judge}", "--module"], kept: true, said: "argument --module: expected one argument", ..REFUSED },
    Case { name: "a receipt inside the tree",
        shows: "the receipt is the one write: a written file of the tree",
        receipt: "{top}/r.json", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt inside the Git directory",
        shows: "the receipt is the one write: the index removed and overwritten as a receipt",
        receipt: "{git}/index", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt inside the evidence",
        shows: "the receipt is the one write: a written file of the stored evidence",
        receipt: "{work}/e/r.json", said: "a receipt is written outside the tree", ..REFUSED },
    Case { name: "a receipt in no directory",
        shows: "exit 2 ahead of the judgment for a place that cannot be written",
        receipt: "{out}/none/r.json", said: "names no file in a directory", ..REFUSED },
    Case { name: "no receipt asked for",
        shows: "the verdict without a receipt: the run writes nothing",
        receipt: "", said: CREDITED, leaves: "", ..GOOD },
    Case { name: "a receipt under a directory that another user can write",
        shows: "the receipt is the one write: the place is resolved at a run's start and written at its end, so the receipt's directory is held to one the caller alone controls; exit 2, and the earlier receipt there is left as it stood",
        standin: "shared-receipts", said: "which another user owns or can write", ..REFUSED },
    Case { name: "a receipt named through a link in a directory that another user can write",
        shows: "the receipt is the one write: a file removed or written outside the place the caller controls: the supplied path looks a link up in a directory that another user can write, and the link leads to a directory of the caller's alone, whose lineage passes; exit 2 by the directory the path crosses, and the file of the receipt's name behind the link is left as it stood",
        standin: "shared-link", receipt: "{out}/link/r.json", said: "which another user owns or can write", ..REFUSED },
    Case { name: "a caller whose mask leaves the group's write bit",
        shows: "the receipt is the one write: a receipt that another user can change: under a file mode creation mask of 002 the receipt holds no write bit for the group or for others; exit 0",
        standin: "group-mask", said: CREDITED, ..GOOD },
    Case { name: "a catalog that the judged commit lacks and the checkout holds",
        shows: "one full commit: the declared inputs are the judged commit's own regular files; a catalog that the checkout holds and no commit names judges nothing; exit 2",
        standin: "untracked-catalog",
        said: "verification/obligations.json is no regular file of the judged commit", ..REFUSED },
    Case { name: "a census declaration that the judged commit lacks and the checkout holds",
        shows: "one full commit: the admission's census reads its declaration by the file's path in the checkout; the declaration is the judged commit's own regular file, and one that the checkout holds and no commit names judges nothing; exit 2",
        standin: "untracked-census",
        said: "verification/atomics/census.json is no regular file of the judged commit", ..REFUSED },
    Case { name: "a judged commit with no root manifest",
        shows: "one full commit: in a copy of a commit with no manifest at its top, Cargo describes a workspace that stands above the copy; the root manifest is a regular file of the judged commit; exit 2",
        standin: "no-manifest", said: "Cargo.toml is no regular file of the judged commit", ..REFUSED },
    Case { name: "a census that names a source the judged commit lacks",
        shows: "the control of the two rows below: for the commit's own files the admission refuses a census whose surface names a source that the commit does not hold; exit 2",
        committed: LATER_SOURCE, said: "the admission refuses the catalog: census: missing-source", ..REFUSED },
    Case { name: "a source of the checkout that no commit names, which the census reads",
        shows: "one full commit: an admission that passes on a file no commit holds: the census reads the sources it names and lists by their paths in the checkout, so a file there that Git does not track supplies what the commit lacks; exit 2 ahead of the admission, by the file's name",
        committed: LATER_SOURCE, standin: "untracked-source",
        said: "the checkout holds crates/replay/src/later.rs, which Git does not track", ..REFUSED },
    Case { name: "such a source under a rule by which Git ignores it",
        shows: "one full commit: the census opens a file whatever Git's rules say of it, so an ignored file among a package's sources is refused as any other that no commit names; exit 2",
        committed: LATER_SOURCE, standin: "ignored-source",
        said: "the checkout holds crates/replay/src/later.rs, which Git does not track", ..REFUSED },
    Case { name: "a file of the checkout that no commit names, beside a package's sources",
        shows: "the twin of the two rows above: a file that Git does not track in a package's directory beside its src, which no reader of the admission opens, refuses nothing; exit 0 as before",
        standin: "untracked-beside", said: CREDITED, ..GOOD },
    Case { name: "a link of the judged commit that leaves the tree by parent components",
        shows: "one full commit: a credit over a file outside the commit: a copy and each comparison hold a link by its own text and never by what it leads to, so a link whose target leaves the tree names bytes that the caller supplies; exit 2 ahead of a credit on a stored lane run",
        standin: "leaving-link",
        said: "the judged commit lists a link to a path that leaves the tree, scripts/part.sh to ../../work/part.sh", ..REFUSED },
    Case { name: "a row of the workspace lane at a commit that lacks the Quint lane's declaration, with a copy in the checkout",
        shows: "one interface a lane: the workspace arm declares no file beside the command's six, the manifest at the commit's top and the census's declaration, and the fixture's catalog names no record of the Quint lane, so the row is held to no file of that lane; over such a catalog a file of that declaration's name that the checkout holds and the judged commit lacks changes nothing of the row's judgment; exit 0",
        standin: "untracked-pins", said: CREDITED, ..GOOD },
    Case { name: "a row of the workspace lane at a commit whose catalog names records of the Quint lane",
        shows: "the control of the row below: the admission of a catalog that names a record of the Quint lane reads that lane's declaration for a row of every lane, and with the declaration a regular file of the judged commit the workspace row is credited; exit 0",
        standin: "modelled-catalog", said: CREDITED, ..GOOD },
    Case { name: "a row of the workspace lane over such a catalog, at a commit that lacks the Quint lane's declaration, with a copy in the checkout",
        shows: "one full commit: an admission that passes on a file no commit holds: the catalog's judgment reads the declaration of each checker job that a record names by the file's path in the checkout, for a row of every lane, so the copy that the checkout holds and the judged commit lacks would supply the Quint records' cases to the admission of a workspace row; exit 2 ahead of the admission, and no receipt",
        standin: "modelled-untracked-pins",
        said: "verification/quint/expected.json is no regular file of the judged commit", ..REFUSED },
    Case { name: "a row of the workspace lane over such a catalog, at a commit that holds the Quint lane's declaration as a link",
        shows: "one full commit: an admission that passes on a declaration behind a link: the row is held to the declaration as a regular file of the judged commit whatever its lane, ahead of the admission; the run is one from a clean tree, since the fixture's receipt step saves no receipt over such a commit, and the row below, over the regular file, is its control; exit 2 ahead of the admission and of the lane's start, and no receipt",
        stored: false, standin: "modelled-linked-pins",
        said: "verification/quint/expected.json is no regular file of the judged commit", ..REFUSED },
    Case { name: "a row of the workspace lane from a clean tree over such a catalog, at a commit that holds the declaration as a regular file",
        shows: "the control of the row above: the same row, from a clean tree as well, over the same catalog, is credited; exit 0",
        stored: false, standin: "modelled-catalog", said: CREDITED, ..GOOD },
    Case { name: "an exact test that another target of the lane's run alone passes",
        shows: "no credit without a judgment: exit 0 on a test that the run did not pass in the judge's own target: the library alone reports an ok outcome for the name, the row selects it in the integration test, and the lane's run credits otherwise; exit 1",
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
    Case { name: "a lib judge on a package that holds a binary alone",
        shows: "no credit without a judgment: exit 0 on a target the judged commit does not hold: the binary's test executable carries the package's name and passes the judge's tests in the lane's run, and Cargo's metadata of the judged commit lists no library of the package; exit 2",
        row: UNITS, standin: "binary-alone",
        said: "the lane's run names no one target for the judge's replay lib: the package holds no such target at the judged commit; it holds replay (bin)", ..REFUSED },
    Case { name: "a library named otherwise than its package, beside an integration test of the package's name",
        shows: "no credit without a judgment: exit 0 on another target's outcomes: the judge's lib is the library under its own name, which the lane's run does not report, and the integration test that carries the package's name credits nothing; exit 2",
        row: UNITS, standin: "library-renamed",
        said: "scripts/test-inventory.json lists no target replay_core for the package replay", ..REFUSED },
    Case { name: "a judge that names an underscored target with a dash",
        shows: "no credit without a judgment: exit 0 on a target the judged commit does not hold: Cargo takes a target by its literal name, and the package holds replay_it and no replay-it; exit 2",
        committed: SECOND_TARGET, evidence: SECOND_RAN, judged: true, row: DASHED,
        said: "the lane's run names no one target for the judge's replay replay-it: the package holds no such target at the judged commit; it holds replay (lib), replay-tool (bin), replay_it (test)", ..REFUSED },
    Case { name: "a target whose literal name holds a dash",
        shows: "the selection: a target that the judged commit holds under a name with a dash is asked under its executable's name, with _ for the dash, as the lane's run reports it; exit 0",
        committed: SECOND_TARGET, evidence: SECOND_RAN, judged: true, row: DASHED, standin: "dashed-target",
        said: "replay replay-it: workspace credited at {head}; it::binds ... ok", ..GOOD },
    Case { name: "an exact test that the target of its name in a second package alone passes",
        shows: "no credit without a judgment: exit 0 on a test that ran in another package: two packages of the workspace hold an integration test replay_it, the judge's package builds its own under a feature that the lane does not turn on, the inventory lists the name for the judge's package alone, which the lane's judge of its listing passes, and the lane's run reports the second package's executable under the name with no package; the executable's name is counted over every package that Cargo's metadata of the judged commit lists, and a name that a tested target of a second package bears is refused; exit 2 and no receipt",
        committed: SECOND_TARGET, evidence: MEMBER_RAN, judged: true, row: OF_MEMBER, standin: "second-member",
        said: "the lane's run names no one target for the judge's replay replay_it: the packages replay and replay-guest each hold a tested target whose executable bears the name replay_it", ..REFUSED },
    Case { name: "an exact test of a target beside a second package's target of another name",
        shows: "the selection: a second package whose tested targets bear other names than the judge's refuses no row: the lane's run reports the two packages' integration tests under two names, and the row is credited by its own package's target; exit 0",
        committed: APART_TARGETS, evidence: APART_RAN, judged: true, row: OF_MEMBER, standin: "second-member-apart",
        said: "replay replay_it: workspace credited at {head}; it::binds ... ok", ..GOOD },
    Case { name: "exact tests of a stored lane run under a temporary directory that another user can write",
        shows: "the selection: a run of exact tests reads the judged commit's targets from Cargo in a scratch copy, from a stored lane run as from a clean tree, and holds that copy's directory to the caller alone; exit 2, with no fall back to the inventory's names. The directory holds the sticky bit, under which the rule of every run's temporary directory admits it and the copy's own rule does not",
        row: UNITS, standin: "sticky-tmp", said: "no scratch copy: another user owns or can write", ..REFUSED },
];

/// The table of the runs in a scratch copy: the lane's own recipe from a clean tree, and the
/// mutant, each removed behind the run.
#[rustfmt::skip]
const SCRATCH: &[Case] = &[
    Case { name: "the lane's recipe in a clean scratch copy",
        shows: "live from a clean tree: a stand-in of the lane's recipe, judged through the credit path; the judged commit holds a second lock file, a nested workspace's own, which is no ground of a refusal",
        stored: false, said: CREDITED, ..GOOD },
    Case { name: "entries under names that are no plain text of a path, judged from a clean tree",
        shows: "one full commit: the scratch copy holds the commit's entries under such names, and the copy's comparison with the commit behind the lane's steps reads each by its name's own bytes",
        stored: false, standin: "odd-names", said: CREDITED, ..GOOD },
    Case { name: "a configuration file of the caller's Cargo home that names a lock file",
        shows: "one full commit: a lane whose Cargo resolves from a lock file outside its copy: the recipe reads the configuration in effect for the copy ahead of its first step and refuses one that names a lock file; exit 2 and no receipt, and no lane ran, which would leave its trace",
        stored: false, standin: "home-lock", said: "names a lock file", ..REFUSED },
    Case { name: "a configuration file above the scratch copy that names a lock file",
        shows: "one full commit: the same refusal for a configuration file in a directory above the copy, which Cargo reads for a build in the copy as it reads the Cargo home's",
        stored: false, standin: "ancestor-lock", said: "names a lock file", ..REFUSED },
    Case { name: "a configuration file of the caller's Cargo home whose env table names a lock file",
        shows: "one full commit: a lane whose Cargo hands the path of a lock file outside the copy to each process it starts: Cargo sets the variables of a configuration's env table for its build scripts and the processes it runs, so an entry there under Cargo's own name for a lock file's path gives a Cargo that such a process starts another lock file than the judged commit's; the configuration holds no resolver entry and the caller's environment no such variable, and the recipe refuses the entry by its presence, as it refuses the resolver's; exit 2 and no receipt, and no lane ran, which would leave its trace",
        stored: false, standin: "home-env-lock", said: "names a lock file, as env.CARGO_RESOLVER_LOCKFILE_PATH", ..REFUSED },
    Case { name: "a configuration file above the scratch copy whose env table names a lock file by a table",
        shows: "one full commit: the same refusal for the entry's other form, a table that holds a value, here a relative one, in a configuration file of a directory above the copy: the entry's presence is the ground, whatever its form",
        stored: false, standin: "ancestor-env-lock", said: "names a lock file, as env.CARGO_RESOLVER_LOCKFILE_PATH", ..REFUSED },
    Case { name: "a configuration file of the judged commit whose env table holds the lock file's name with no path",
        shows: "one full commit: the same refusal for a configuration file that the judged commit itself holds, which Cargo reads in the copy's worktree, with an empty string as the entry's value: the entry's presence is the ground, whatever path or text it holds",
        stored: false, standin: "committed-env-lock", said: "names a lock file, as env.CARGO_RESOLVER_LOCKFILE_PATH", ..REFUSED },
    Case { name: "a Cargo configuration whose env is no table",
        shows: "one full commit: a lane run under an env table that was not read: where Cargo gives an env that is no table, no entry of it is ruled out, and the refusal names that ground and no value of the configuration; exit 2 and no receipt ahead of the lane's first step",
        stored: false, standin: "formless-env", said: "the env table of the Cargo configuration in effect for the scratch copy reads as no table", ..REFUSED },
    Case { name: "a configuration file whose env table names another variable",
        shows: "the lane's own recipe: an env table that holds no entry under Cargo's name for a lock file's path is no ground of a refusal, whatever its values name, and the lane runs",
        stored: false, standin: "home-env-other", said: CREDITED, ..GOOD },
    Case { name: "a Cargo configuration that cannot be read",
        shows: "one full commit: a lane run under a configuration that was not read: where Cargo gives no table, no lock file outside the copy is ruled out; exit 2 and no receipt ahead of the lane's first step",
        stored: false, standin: "unread-config", said: "cannot be read", ..REFUSED },
    Case { name: "a clean-tree run whose lane leaves no evidence",
        shows: "no credit without a judgment: exit 0 on a lane run that judged nothing",
        committed: NO_EVIDENCE, stored: false, said: "unit-one: workspace skipped: ", ..REFUSED },
    Case { name: "a clean-tree run whose lane ends at an error ahead of its report",
        shows: "a first live judgment names its failure: the lane's own line stands in a file that goes with the scratch copy, so a refusal that says no more than that the lane wrote no report leaves the caller nothing to act on",
        committed: NO_REPORT, stored: false,
        said: "unit-one: workspace skipped: the lane wrote no report.json; the lane's first step ended its error stream with: \"scripts/rust-lane.sh: line 594: SPDK_PKG_CONFIG_PATH: unbound variable\"", ..REFUSED },
    Case { name: "a clean-tree run that a signal interrupts",
        shows: "an interrupted run: exit 3 behind the lane's stop and the copy's removal",
        stored: false, standin: "interrupt", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 stopped the lane's run", leaves: "incomplete", ..GOOD },
    Case { name: "a clean-tree run that a signal interrupts behind a change of the copy",
        shows: "one full commit: an interrupted lane's copy passes through the closing reads as a finished one's does, so a copy that was changed gives no incomplete receipt; exit 2",
        stored: false, standin: "edit-interrupt",
        said: "the scratch copy holds \"scripts/rust-lane.sh\" otherwise than the judged commit lists it", ..REFUSED },
    Case { name: "a lane step that a signal ends with none recorded by the command",
        shows: "no credit without a judgment: exit 0 on a lane run that a signal ended: the lane's shell is killed behind the suite's pass and leaves evidence that a judgment would credit; a step whose status says that a signal ended it is an interruption; exit 3",
        stored: false, standin: "kill-lane", exit: 3,
        said: "unit-one: workspace interrupted: a signal ended the lane's step lane-0", leaves: "incomplete", ..GOOD },
    Case { name: "a lane step that leaves a link in the place of the copy's temporary directory",
        shows: "the receipt is the one write: a child given an entry that is not the copy's own: the next child of the copy takes the standing entry as its temporary directory only where it reads, with no link followed, as a directory of the caller's alone; exit 2 ahead of the lane's next step",
        stored: false, standin: "link-tmp", said: "is no directory of the caller's alone", ..REFUSED },
    Case { name: "a lane step that leaves a link in the place of the copy's home directory",
        shows: "the receipt is the one write: a child given an entry that is not the copy's own: the lane's first step leaves a link to another directory at the home's name, under which its next step would run and write outside the copy; each step of the recipe takes the home only where it reads, with no link followed, as a directory of the caller's alone; exit 2 ahead of the lane's next step",
        stored: false, standin: "link-home", said: "the entry home of the scratch copy is no directory of the caller's alone", ..REFUSED },
    Case { name: "a lane step that moves the copy's worktree and leaves a link at its name",
        shows: "the receipt is the one write: a directory outside the copy emptied by the copy's removal, which goes through a link at the worktree's name: the removal asks whether the directory at each of the copy's two names is the one that the run made, and removes nothing where it is not; the lane's run would be credited, and a copy that was moved under a run is not the one that was judged; exit 2 behind the judgment, and no receipt",
        stored: false, standin: "move-copy", said: "/tree is not the directory that the run made there", ..REFUSED },
    Case { name: "a home directory that stands in the copy ahead of the lane's recipe",
        shows: "the receipt is the one write: a lane run under a home it did not make: the recipe makes the copy's home itself and takes no entry that stands there; exit 2 ahead of the lane's first step",
        stored: false, standin: "standing-home", said: "File exists: ", ..REFUSED },
    Case { name: "a signal while the scratch copy is added",
        shows: "the receipt is the one write: a scratch copy left behind by a signal ahead of the lane's first step; exit 3 behind the copy's removal",
        stored: false, standin: "interrupt-copy", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 stopped the lane's run", leaves: "incomplete", ..GOOD },
    Case { name: "a signal while the copy that reads an exact test's target is added",
        shows: "the receipt names the lane run that was judged: a signal in the plan of a row on a stored lane run ends the run ahead of that lane run's judgment, so the receipt of the incomplete run, and its report, say that none was judged; exit 3",
        row: UNITS, standin: "interrupt-copy", exit: 3,
        said: "replay lib: workspace interrupted: signal 15 stopped the reading of the package's targets", leaves: "incomplete", ..GOOD },
    Case { name: "a signal that ends the command and Git in the comparison of the plan's copy",
        shows: "a signal of a terminal reaches the comparison's Git too: the run ends as interrupted, with the comparison's failure behind the signal, and not as a Git that failed; exit 3",
        row: UNITS, standin: "cut-comparison", exit: 3,
        said: "replay lib: workspace interrupted: signal 15 stopped the comparison of the plan's copy with the judged commit: git rev-parse HEAD failed", leaves: "incomplete", ..GOOD },
    Case { name: "a mutant the row's own check rejects, by a record",
        shows: "the mutant: one line in a scratch copy, the record's tests rerun through the reproducer; the inventory lists the record's test under the executable replay, which Cargo's metadata of the judged commit gives as the package's library, and the test is rerun from the library; the home directory of that reading, which the command moves aside in the copy ahead of the rerun, is gone with the copy, and the temporary directory holds no entry behind the run; exit 1",
        said: REJECTION, ..REJECTED },
    Case { name: "a test that prints the row's text where it passes as well, and fails under the mutant for another reason",
        shows: "the rejection is the row's own check's: a line that the test prints on its way stands in the output of each of its failures: the test fails under the mutant at another check, behind that line; run once more with the old text in place, it passes and prints the line; exit 2, and no mismatch",
        mutant: [OLD, "fetch_add(34, Ordering::Relaxed)"], standin: "prints-passing",
        said: "unit::one prints the row's expected text on its stdout where it passes with the row's old text in place", ..UNJUDGED },
    Case { name: "a test that prints the row's text on its standard error where it passes",
        shows: "the rejection is the row's own check's: both streams of the passing run are read, as both of the failed one are; the failure itself holds the text in its panic, and the run still ends at exit 2, since the two lines are not told apart",
        standin: "prints-error-passing",
        said: "unit::one prints the row's expected text on its stderr where it passes with the row's old text in place", ..UNJUDGED },
    Case { name: "a test that fails at the judged commit as well",
        shows: "the mutant: a failure that the mutant did not make: the test fails under the mutant with the row's text, and it fails with the old text in place too; exit 2",
        standin: "fails-unchanged",
        said: "unit::one fails with the row's old text in place as well, so its failure is no rejection of the mutant", ..UNJUDGED },
    Case { name: "a copy that the run with the old text in place leaves changed",
        shows: "one full commit: the copy is held to the judged commit behind the last run as well, ahead of any use of what it said; exit 2",
        standin: "edits-unchanged",
        said: "the scratch copy differs from the judged commit at verification/e/statements.md, with the row's old text in place", ..UNJUDGED },
    Case { name: "a run with the old text in place that a signal stops",
        shows: "an interrupted run: the mismatch is not shown yet, so the run is incomplete; exit 3",
        standin: "stops-unchanged", mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: the rerun of unit::one stopped: ", leaves: "incomplete", ..GOOD },
    Case { name: "a mutant whose target a child of the copy made a second name of the checkout's own file",
        shows: "the receipt is the one write: a file of the checkout changed through a hard link that a child of the run left in the copy: the stand-in Cargo, started in the mutant's own copy to list the packages, makes the target there a second name of the checkout's file, which holds the commit's bytes, so no comparison of the copy tells the two apart; the mutant's text is a new file that takes the target's name, so the checkout's file keeps its bytes and the row's own check rejects the mutant in the copy; the judged commit gives the target its execute bit, which the comparison of the copy asks of the new file as well; exit 1",
        standin: "link-target", said: REJECTION, ..REJECTED },
    Case { name: "a child of the copy that leaves a link at the name of a later child's output",
        shows: "the receipt is the one write: a file of the checkout emptied through a link: the command itself opens the files that take a child's two streams, and an open that follows what an earlier child left at such a name truncates what it leads to; each stream is a new file, and the run ends at exit 2 ahead of the later child",
        standin: "link-output", said: "/build-library.stdout'", ..UNJUDGED },
    Case { name: "a child of the copy that leaves a second name of the checkout's file at the name of a later child's output",
        shows: "the receipt is the one write: a file of the checkout emptied under a second name, which an open that refuses links alone truncates: each stream is a new file, the standard error's as the standard output's; exit 2 ahead of the later child",
        standin: "second-output", said: "/reproduce-0.stderr'", ..UNJUDGED },
    Case { name: "a child of the copy that leaves a link at the name of a rerun's directory",
        shows: "the receipt is the one write: the reproducer's files written into the evidence through a link: the command makes the directory that it names to the reproducer itself and takes no entry that stands there; exit 2 ahead of the rerun",
        standin: "link-run", said: "/reproduce-0'", ..UNJUDGED },
    Case { name: "a child of the copy that moves the worktree and leaves a link at its name",
        shows: "the receipt is the one write: the mutant's text written outside the copy: a comparison with the judged commit passes through the link to any worktree that stands at the commit, so the command holds the worktree's name, behind each child, to the directory that it made; exit 2 ahead of the mutant's line, with the moved file as the commit has it, and no receipt",
        standin: "link-tree", said: "/tree is not the directory that the run made there", ..UNJUDGED },
    Case { name: "a child of the copy that puts another directory in the place of the one that Git keeps for the worktree",
        shows: "the receipt is the one write: files that Git's removal of the copy takes outside it: that removal empties the worktree's directory in the checkout's Git directory as well, so the command reads that directory behind the add and asks of it, behind each child, what it asks of the copy; exit 2 by that directory's name, with the copy left whole, and no receipt",
        standin: "swap-registration", said: "/git/worktrees/tree is not the directory that the run made there", ..UNJUDGED },
    Case { name: "a child of the copy that moves the worktree away and leaves nothing at its name",
        shows: "no credit without a judgment: a run that goes on where its copy stands no more, over what a child printed of it, and ends with the worktree still registered: the command holds that the worktree stands behind each child; exit 2, and no receipt",
        standin: "lose-tree", said: "/tree is gone, and the run still needs the directory", ..UNJUDGED },
    Case { name: "a child of the copy that leaves a link at the name of the build directory",
        shows: "the receipt is the one write: a build written into the caller's home directory through a link: the command holds the build directory beside the copy, as it holds the home directory there, to a directory of the caller's alone; exit 2 ahead of the next build",
        standin: "link-build", said: "the entry target of the scratch copy is no directory of the caller's alone", ..UNJUDGED },
    Case { name: "a test that leaves a link at the name of the build directory",
        shows: "the receipt is the one write: a later rerun's build written outside the copy through a link that an earlier rerun's test left: the build directory is held ahead of each rerun and not ahead of the first build alone; exit 2 ahead of the later rerun, where the run would report a surviving mutant",
        row: UNITS, mutant: [OLD, "fetch_add(33, Ordering::Relaxed)"],
        said: "the entry target of the scratch copy is no directory of the caller's alone", ..UNJUDGED },
    Case { name: "a record's test under an integration test of the package's name, beside a library of another name",
        shows: "the rejection is the row's own check's: a surviving mutant from another target's test: the inventory lists the record's test under the executable replay, which is the package's integration test, its library being replay_core; the library holds a test of that id which passes under the mutant, and a rerun that took the package's name for its library would report a surviving mutant at exit 0; the target is read of Cargo's metadata of the judged commit, the rerun is built from the integration test, and the record's own target rejects the mutant; exit 1",
        standin: "library-renamed", said: REJECTION, ..REJECTED },
    Case { name: "a record's test under an integration test whose name holds a dash",
        shows: "the mutant: the inventory lists the record's test under the executable replay_it, and the package holds the integration test replay-it, which Cargo takes by that name alone; the rerun names the target as the judged commit's manifest writes it, where the executable's name ends the run at exit 2 behind the live judgment; exit 1",
        committed: IT_RECORD, evidence: SECOND_RAN, judged: true, row: TWO, standin: "dashed-target",
        mutant: [OLD, "fetch_add(10, Ordering::Relaxed)"],
        said: "it::binds FAILED: the counter moved by 2", ..REJECTED },
    Case { name: "a record's test under a binary's test executable under --mutant, over a cancelled lane run",
        shows: "the mutant: a record's test whose inventory target is the package's binary is refused by the target's kind ahead of the live judgment, as an exact test of a binary is: exit 2 where the cancelled lane run alone is exit 3, and no receipt",
        evidence: CANCELLED, standin: "binary-alone",
        said: "the target replay of the package replay is a bin target", ..UNJUDGED },
    Case { name: "a mutant rejected behind another test's failure, by exact tests",
        shows: "the rejection is the row's own check's: a rejection from another test's failure; the detail names the first failed test whose output holds the text, and the report holds that test's own line beside it, with no absolute path",
        row: UNITS, mutant: [OLD, "fetch_add(4, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2: the counter moved by 2 in crates/replay/src/lib.rs", ..REJECTED },
    Case { name: "a mutant behind a clean-tree run",
        shows: "the mutant behind the lane's own run, each in a scratch copy of its own",
        stored: false, said: REJECTION, ..REJECTED },
    Case { name: "a clean-tree run of a caller whose directory of configuration files names a file for the event trace",
        shows: "the receipt is the one write: a file that the command did not ask for: the lane runs under a home directory of the recipe's own, and a Git child of the lane still reads the configuration below the directory that the caller's XDG_CONFIG_HOME names; the lane starts with the three targets set off, so a Git child that inherits them appends no event to the file named there; exit 0",
        stored: false, standin: "xdg-trace", said: CREDITED, ..GOOD },
    Case { name: "a mutant run of a caller whose Git configuration names a file for the event trace",
        shows: "the receipt is the one write: a file that the command did not ask for: the rerun's reproducer asks Git for the status and the revision of its copy under the caller's home directory, and each of those Git children would append its events to the file that the caller's own Git configuration names; the three targets of that trace are set off, where the caller's environment leaves them unset, in the environment that the reproducer starts in, so the run writes its receipt and nothing else; exit 1",
        standin: "configured-trace", said: REJECTION, ..REJECTED },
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
        shows: "the rejection is the row's own check's: a mutant receipt from an unapplied line",
        mutant: ["fetch_add(9, Ordering::Relaxed)", NEW],
        said: "the mutant's old text stands 0 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "an unapplied mutant with no stored lane run",
        shows: "the rejection is the row's own check's: an unapplied line is refused ahead of the lane's run, which would leave its trace",
        mutant: ["fetch_add(9, Ordering::Relaxed)", NEW], stored: false, standin: "trace",
        said: "the mutant's old text stands 0 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "an ambiguous mutant",
        shows: "the rejection is the row's own check's: a mutant receipt from an ambiguous line",
        mutant: ["Ordering", "Ordered"],
        said: "the mutant's old text stands 2 times in crates/replay/src/lib.rs, not once", ..UNJUDGED },
    Case { name: "a failure without the row's text",
        shows: "the rejection is the row's own check's: a mutant receipt with no line that holds the text: the text stands in a line the harness prints, which the reader of an expected failure text leaves out",
        mutant: [OLD, "fetch_add(3, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "a mutant that does not build",
        shows: "the mutant: a build failure is a tool failure, not an incomplete run; exit 2",
        mutant: [OLD, "fetch_add(7, Ordering::Relaxed)"],
        said: "the build of the lane's selection library of library tests gave no test executables: exit 101", ..UNJUDGED },
    Case { name: "a mutant of a library's test at a commit whose lane script states no selection of library tests",
        shows: "the mutant's build is the lane's: a rerun of a library's test that builds every member's library tests in one call of Cargo, where the lane builds them by two selections so that the kernel library's test compiler and the tools library's never run in one build: the judged commit's script holds its first array under another name, so the command reads no selection and runs no build; exit 2 and no receipt",
        committed: &[("scripts/rust-lane.sh", "\nlibrary=(", "\nlibraries=(")],
        said: "scripts/rust-lane.sh of the judged commit states no array library of --exclude and a member's name", ..UNJUDGED },
    Case { name: "a cancelled lane run under --mutant",
        shows: "a live exit 3 passes through under --mutant, and no mutant is run; the rejection is the row's own check's: a mutant receipt from an unapplied line, so the run leaves none",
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
        shows: "a live exit 1 becomes 2 under --mutant, and no mutant is run: a tool failure in a tool failure's form, its detail ending at the code",
        row: GUEST, said: "replay lib: workspace missing-result: guest::binds has no ok outcome", ..UNJUDGED },
    Case { name: "a rerun that a signal interrupts",
        shows: "an interrupted run: the reproducer's interruption is exit 3",
        mutant: [OLD, "fetch_add(5, Ordering::Relaxed)"], mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: the rerun of unit::one stopped: ", leaves: "incomplete", ..GOOD },
    Case { name: "a rerun that leaves a file in the copy",
        shows: "the rejection is the row's own check's: a mutant receipt where the copy differs from the commit in another file than the target",
        mutant: [OLD, "fetch_add(6, Ordering::Relaxed)"],
        said: "the scratch copy differs from the judged commit at stray.txt, beside crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a rerun that changes a tracked file of the copy, which the next rerun puts back",
        shows: "the rejection is the row's own check's: a mutant receipt over a copy that was not the mutated commit while a test ran: the copy is held to the judged commit and the mutant's one line behind each rerun, ahead of the next rerun's start, so a change that a later rerun undoes is still seen; exit 2 behind the first rerun, with no receipt, and the second rerun does not start, which would leave its trace",
        row: UNITS, mutant: [OLD, "fetch_add(20, Ordering::Relaxed)"],
        said: "the scratch copy differs from the judged commit at verification/e/statements.md, beside crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a rerun that moves the copy's head, which the next rerun moves back",
        shows: "one full commit: the copy's head is held to the judged commit behind each rerun, so a head that names another commit between two reruns alone is still seen; exit 2 behind the first rerun, with no receipt, and the second rerun does not start",
        row: UNITS, mutant: [OLD, "fetch_add(21, Ordering::Relaxed)"],
        said: "the scratch copy's HEAD names", ..UNJUDGED },
    Case { name: "a rerun that changes a tracked file of the copy and rejects the mutant",
        shows: "the rejection is the row's own check's: a mutant receipt where the copy differs from the commit in another file than the target: the comparison stands ahead of the use of a rerun's verdict as ahead of the next rerun, so a rejection over a changed copy is no verdict; exit 2 with no receipt, and the second rerun does not start",
        row: UNITS, mutant: [OLD, "fetch_add(22, Ordering::Relaxed)"],
        said: "the scratch copy differs from the judged commit at verification/e/statements.md, beside crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a rejection whose line names a place outside the copy",
        shows: "equal keys: a line with an absolute path, which a second run would hold under another name: a rejection's report holds the test's line beside the detail, and a line that names such a place is refused as a detail that names one is; exit 2",
        mutant: [OLD, "fetch_add(8, Ordering::Relaxed)"], said: "no receipt's key holds an absolute path", ..UNJUDGED },
    Case { name: "such a rejection with no receipt asked for",
        shows: "the exit does not turn on the receipt: the same line is exit 2 without one",
        mutant: [OLD, "fetch_add(8, Ordering::Relaxed)"], receipt: "",
        said: "no receipt's key holds an absolute path", ..UNJUDGED },
    Case { name: "a rejection whose line holds a control character",
        shows: "the report is one line: a control character of the test's line reads as a space",
        mutant: [OLD, "fetch_add(9, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2: the counter moved by 2 at step 9", ..REJECTED },
    Case { name: "two tests that reject the mutant",
        shows: "the mutant: the tests are rerun in the selection's order, and the run ends at the first that rejects",
        row: UNITS, mutant: [OLD, "fetch_add(10, Ordering::Relaxed)"],
        said: "unit::two FAILED: the counter moved by 2: the counter moved by 2", ..REJECTED },
    Case { name: "a scratch copy that differs from the commit",
        shows: "one full commit: a copy that holds a file the commit lacks is no copy; exit 2, and the copy is removed",
        stored: false, standin: "spoil-copy", said: "no scratch copy: it differs from {head} at stray.txt", ..REFUSED },
    Case { name: "a mutant that changes nothing",
        shows: "the rejection is the row's own check's: a mutant receipt from a line that was never applied: the new text is the old",
        mutant: [OLD, OLD], said: "holds a mutant whose mutant.new is its mutant.old, so it changes nothing", ..UNJUDGED },
    Case { name: "a signal while the copy that reads a record's targets under --mutant is added",
        shows: "the receipt is the one write: a mutant run on a stored lane run holds its handlers ahead of its first copy, in which it reads the targets of a record's tests from Cargo; exit 3 behind the copy's removal, ahead of the live judgment, and no receipt of a mutant that was never applied",
        standin: "interrupt-copy", mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: signal 15 stopped the reading of the package's targets", leaves: "", ..GOOD },
    Case { name: "a signal while the mutant's copy is added",
        shows: "the receipt is the one write: a scratch copy left behind by a signal behind the live judgment: the mutant's copy, the second of a record's mutant run on a stored lane run, reads the record's targets ahead of the mutant's line, and a signal there ends the run as incomplete; exit 3 behind the copy's removal, and no mutant receipt from a line that was never applied",
        standin: "interrupt-second-copy", mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: signal 15 stopped the reading of the package's targets", leaves: "", ..GOOD },
    Case { name: "a reading of a record's targets that changes the mutant's target in its copy",
        shows: "the rejection is the row's own check's: a rejection on other bytes than the commit's with the mutant's one line: the reading of a record's targets starts a child in the mutant's copy ahead of the mutant's line, and a child that changed the target there would hand the mutant another text to change; the copy is held to the judged commit behind that reading, the second of the run; exit 2 and no receipt",
        standin: "spoil-target", said: "the scratch copy differs from the judged commit at crates/replay/src/lib.rs behind the reading of the record's targets", ..UNJUDGED },
    Case { name: "a signal while the lane's copy is removed",
        shows: "an interrupted run: a signal recorded by the end of the live judgment ends the run ahead of the mutant's copy; exit 3, and no mutant receipt from a line that was never applied; the lane's copy is the second of a record's mutant run from a clean tree, behind the copy that reads the record's targets",
        stored: false, standin: "interrupt-second-removal", mutated: true, exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the mutant's run", leaves: "", ..GOOD },
    Case { name: "a project file whose item names a directory of the target's name",
        shows: "the mutant: the target is frozen by the pointer rule's own reading of the list, under which a directory's item freezes no file of its name; exit 2",
        row: SLASHED,
        said: "no item of frozen_paths of the project file verification/slashed.yaml covers the mutant's target crates/replay/src/lib.rs", ..UNJUDGED },
    Case { name: "a rejection whose published line loses the row's text",
        shows: "the rejection is the row's own check's: a mutant receipt with no line that holds the text: the text stands in the test's line only through the copy's own path, which the detail leaves out",
        row: EXPECT_PLACE, mutant: [OLD, "fetch_add(4, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "an expected text that is part of its test's id",
        shows: "the rejection is the row's own check's: a rejection from another failure: each line that names the failed test holds such a text, so the row's own check is not what rejects; exit 2 ahead of any run",
        row: EXPECT_ID, mutant: [OLD, "fetch_add(3, Ordering::Relaxed)"],
        said: "is part of the id of the test unit::one", ..UNJUDGED },
    Case { name: "a record that holds no test to rerun",
        shows: "the rejection is the row's own check's: a surviving mutant where no test ran: a record of controls alone is refused ahead of any run",
        committed: NO_TESTS, said: "holds no test to rerun", ..UNJUDGED },
    Case { name: "a failed test whose output passes the bound of a stream",
        shows: "the rejection is the row's own check's: a rejection read from a stream past the bound of what the command searches; exit 2 through the copy's removal, with no receipt",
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
        shows: "the selection: a live exact test is asked in the judge's own target: Cargo's metadata of the judged commit lists the binary, and the inventory lists no test target of the binary's name for the package, so the name's ok outcome in the library's target credits nothing; exit 2",
        row: OF_BINARY,
        said: "the lane's run names no one target for the judge's replay replay-tool: scripts/test-inventory.json lists no target replay_tool for the package replay", ..REFUSED },
    Case { name: "a checkout whose head moves during the lane's run",
        shows: "one full commit: the checkout's head is held to the judged commit behind the run as ahead of it; exit 2",
        stored: false, standin: "move-head", said: "HEAD names another commit than at the run's start", ..REFUSED },
    Case { name: "a checkout whose head moves during a lane's run that a signal interrupts",
        shows: "one full commit: an interrupted run whose closing comparison finds the checkout at another commit is no run that names the judged commit: it ends as incomplete, with what the comparison found beside the signal, and leaves no receipt, where a comparison that passed leaves an incomplete one; exit 3. The row above is the same finding with no signal; exit 2",
        stored: false, standin: "move-head-interrupt", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the verdict, and the closing comparison of the checkout did not pass: HEAD names another commit than at the run's start", leaves: "", ..GOOD },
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
        shows: "the receipt is the one write: a scratch copy under a directory another user can write, where a build reads that user's Cargo configuration; exit 2 ahead of the copy. The directory holds the sticky bit, under which the rule of every run's temporary directory admits it and the copy's own rule does not",
        stored: false, standin: "sticky-tmp", said: "no scratch copy: another user owns or can write", ..REFUSED },
    Case { name: "a clean-tree run under a temporary directory that every user can write, with no sticky bit",
        shows: "the receipt is the one write: a run from a clean tree is held to the rule of every run's temporary directory ahead of its census, as a run on a stored lane run is; exit 2 ahead of the census and of any copy",
        stored: false, standin: "shared-tmp", said: "is writable by its group or by other users and has no sticky bit", ..REFUSED },
    Case { name: "a signal while the lane's copy is removed, with no mutant asked",
        shows: "an interrupted run: a signal recorded by the end of the judgment ends the run as incomplete, not as the verdict it interrupted; exit 3",
        stored: false, standin: "interrupt-removal", exit: 3,
        said: "unit-one: workspace interrupted: signal 15 ahead of the verdict", leaves: "incomplete", ..GOOD },
    Case { name: "a caller whose environment holds other pins than the judged commit's workflow",
        shows: "the lane's own recipe: the lane runs under the toolchains and the versions of the native install that the judged commit's workflow states, whatever the caller's environment holds under those names, and under the caller's place of the install",
        stored: false, standin: "caller-pins", said: CREDITED, ..GOOD },
    Case { name: "a caller whose environment holds settings of Cargo's terminal",
        shows: "the lane's own recipe: a caller's CARGO_TERM_QUIET or CARGO_TERM_VERBOSE changes the headers and the test names that the lane's judgment of its own listing reads, which ends a row the hosted job credits at exit 2 behind the lane's whole run; the lane runs under the plain settings whatever the caller holds",
        stored: false, standin: "caller-terminal", said: CREDITED, ..GOOD },
    Case { name: "a workflow that states no pin of DPDK's commit",
        shows: "the lane's own recipe: a pin the judged commit's workflow lacks is no value the caller's environment supplies; exit 2 ahead of the lane's run, which would leave its trace",
        committed: NO_PIN, stored: false, standin: "trace",
        said: "the env block of .github/workflows/agent-checks.yml at the judged commit states no DPDK_COMMIT", ..REFUSED },
    Case { name: "a workflow that states a pin behind a quote that nothing closes",
        shows: "the lane's own recipe: a pin in a form the workflow's reader does not take is refused as a pin the workflow lacks; exit 2 ahead of the lane's run",
        committed: OPEN_PIN, stored: false, standin: "trace",
        said: "the env block of .github/workflows/agent-checks.yml at the judged commit states no NIGHTLY", ..REFUSED },
    Case { name: "a workflow that states a version pin bare, in a form YAML reads as a number",
        shows: "the lane's own recipe: a bare pin that the hosted workflow reads by YAML's types, as a number and no text, is no value the recipe hands its lane as the text written; exit 2 ahead of the lane's run, which would leave its trace",
        committed: BARE_PIN, stored: false, standin: "trace",
        said: "the env block of .github/workflows/agent-checks.yml at the judged commit states SPDK_VERSION as the bare value 25.10, which YAML reads as a number, a boolean or a null and not as the text written: write it in quotes", ..REFUSED },
    Case { name: "a caller whose shell names a start-up file, with no stored lane run",
        shows: "the lane's own recipe: the lane's script is run by a Bash that is not interactive, which runs the file BASH_ENV names ahead of the script's first line; no child of the lane inherits the name, so none runs the caller's file, which would give the lane the caller's step summary back",
        stored: false, standin: "startup-file", said: CREDITED, ..GOOD },
    Case { name: "a caller whose shell names a start-up file, under --mutant",
        shows: "the mutant: the children of a rerun inherit the name of no start-up file",
        standin: "startup-file", said: REJECTION, ..REJECTED },
    Case { name: "a caller whose environment names a lock file outside the copy",
        shows: "one full commit: the lane's child holds the path of no lock file, and the command's own two children, the reading of the package's targets and a rerun's Cargo, hold the path of their copy's lock file under Cargo's name for it, whatever path the caller holds there: no Cargo of a run resolves the dependencies of a build that a receipt names by the judged commit from a lock file outside its copy",
        stored: false, standin: "lock-path", said: REJECTION, ..REJECTED },
    Case { name: "a caller whose environment names another repository's Git directory",
        shows: "one full commit: a child that reads another repository than the checkout's: the lane, the reading of the package's targets and a rerun, whose reproducer asks Git for the tree's status and revision, inherit none of the five variables by which a caller points Git at another repository; the verdict is the checkout's own",
        stored: false, standin: "git-dir", said: REJECTION, ..REJECTED },
    Case { name: "a caller whose environment names another repository's common directory and object store",
        shows: "one full commit: the same for the two variables that name a repository's common directory and its object store",
        stored: false, standin: "git-stores", said: REJECTION, ..REJECTED },
    Case { name: "a caller whose environment names a build directory outside the copy",
        shows: "the receipt is the one write: a file written outside the copy: Cargo keeps a build's intermediate units, the test executable among them, in its build directory, which the caller's variable would place outside the copy; the lane's child holds no such variable and a rerun's Cargo holds the copy's own",
        stored: false, standin: "build-directory", said: REJECTION, ..REJECTED },
    Case { name: "a judge that names a target the package lacks, with no stored lane run",
        shows: "the selection: the judge's target is read of the judged commit ahead of the lane's run, which takes the lane's whole time from a clean tree and would leave its trace; exit 2 with no receipt",
        row: DASHED, stored: false, standin: "trace",
        said: "the package holds no such target at the judged commit", ..REFUSED },
    Case { name: "a target whose executable's name a second package bears, with no stored lane run",
        shows: "the selection: the executable's name is counted over the judged commit's packages ahead of the lane's run, which would leave its trace; exit 2 with no receipt",
        committed: SECOND_TARGET, row: OF_MEMBER, stored: false, standin: "second-member",
        said: "the packages replay and replay-guest each hold a tested target whose executable bears the name replay_it", ..REFUSED },
    Case { name: "a lane script that the judged commit holds as a link",
        shows: "one full commit: the lane's script is a regular file of the judged commit, and a link there is followed by no run; exit 2 ahead of the lane's start",
        stored: false, standin: "linked-lane",
        said: "scripts/rust-lane.sh is no regular file of the judged commit", ..REFUSED },
    Case { name: "a lock file that the judged commit holds as a link",
        shows: "one full commit: Cargo resolves a copy's build from the lock file it finds there, and a link compares equal by its text while Cargo follows it; the lock file is a regular file of the judged commit, or the run ends at exit 2 ahead of any Cargo child",
        standin: "linked-lock", said: "Cargo.lock is no regular file of the judged commit", ..UNJUDGED },
    Case { name: "a link of the judged commit to an absolute path, which the lane reads",
        shows: "one full commit: a lane that passes on a file outside the commit: the lane's script sources the link's referent, a file of the caller's that no commit holds; a link to an absolute path is refused at the copy's making; exit 2 ahead of the lane's start",
        stored: false, standin: "absolute-link",
        said: "no scratch copy: the judged commit lists a link to an absolute path, scripts/part.sh to /", ..REFUSED },
    Case { name: "a link of the judged commit to a file of the commit, which the lane reads",
        shows: "the twin of the row above: a link whose target, resolved from the link's own directory, is a regular file of the judged commit leads to that commit's bytes in every copy; the lane reads through it and the run credits as before",
        stored: false, standin: "held-link", said: CREDITED, ..GOOD },
    Case { name: "a receipt whose directory is moved into the checkout during the lane's run",
        shows: "the receipt is the one write: a receipt published inside the checkout: the lane moves the receipt's directory into a directory of the checkout that no commit names and leaves a link to it at the old name, so the supplied path still leads to the held directory; the directory is held to the place that the run checked at its start, so the run ends at exit 2 by the place that moved and leaves no receipt",
        stored: false, standin: "move-receipts-inside", said: "moved during the run", ..REFUSED },
    Case { name: "a receipt whose directory is moved aside during the lane's run",
        shows: "the receipt is the one write: a receipt written where a changed path leads: the lane, which runs the judged commit's code, moves a directory above the receipt aside and leaves a link to the checkout in its place; the receipt's directory is held from the place's check to the write, so no file enters the checkout, the checked directory holds no receipt, and the run ends at exit 2 by the place that moved",
        stored: false, standin: "move-receipts", receipt: "{out}/scripts/r.json",
        said: "moved during the run", ..REFUSED },
    Case { name: "a caller whose environment names another toolchain and other values of the dev and the test profile",
        shows: "the mutant: a rerun builds under the lane's compiler and profile, the stable toolchain that the judged commit's workflow states and the lane's three values of the dev profile, whatever the caller's environment holds under those names, and under no other variable of a Cargo profile: a caller's value of the test profile, which turns the debug assertions of a test build off, reaches no build, so the row's negative control is built as the lane builds",
        standin: "caller-build", said: REJECTION, ..REJECTED },
    Case { name: "such a caller with no stored lane run",
        shows: "the lane's own recipe: the lane's steps are handed no variable of a Cargo profile, so the lane builds under the three values that its script exports and under no value of the caller's, and the rerun behind the lane's run builds as the rerun on a stored run does",
        stored: false, standin: "caller-build", said: REJECTION, ..REJECTED },
    Case { name: "exact tests of a caller whose environment names another toolchain",
        shows: "the selection: the reading of the package's targets asks Cargo under the stable toolchain that the judged commit's workflow states, as a rerun builds under it, whatever the caller's environment holds under that name: the stand-in Cargo lists the package's targets under that toolchain alone, and exits 9 under another or under none",
        row: UNITS, standin: "caller-build", said: REJECTION, ..REJECTED },
    Case { name: "tests that keep their state below their home directory",
        shows: "the receipt is the one write: a file written into the caller's home directory: the reading of the package's targets and each rerun run under a home directory of their copy's own, made beside the copy's worktree for the caller alone, so a selected test that writes below its home writes beside the copy, what it wrote goes with the copy, and the caller's home stands as it stood; the homes of the toolchain manager and of Cargo stay the caller's, below the caller's home directory, where the stand-in Cargo of both children finds the caller's installs",
        row: UNITS, standin: "caller-homes", mutant: [OLD, "fetch_add(30, Ordering::Relaxed)"],
        said: REJECTION, ..REJECTED },
    Case { name: "a test that leaves a link to the caller's home in the place of its own home directory",
        shows: "the receipt is the one write: a file written into the caller's home directory through a link that an earlier rerun left: the reruns of one copy share the home directory beside the copy, and the command holds that entry, ahead of each rerun, to a directory of the caller's alone, as it holds the copy's temporary directory ahead of each child; the later test, which writes below its home, is not started, and the run ends at exit 2 with no receipt and the caller's home as it stood",
        row: UNITS, mutant: [OLD, "fetch_add(31, Ordering::Relaxed)"],
        said: "the entry home of the scratch copy is no directory of the caller's alone", ..UNJUDGED },
    Case { name: "a selected test whose body does not run on the host",
        shows: "the rejection is the row's own check's: a surviving mutant from a case that did not run: each rerun holds KESTRIKE_REQUIRE_BODY, under which a case whose body cannot run on the host fails, as the lane's own rerun of its mount cases holds it; the stand-in test passes without that variable and fails with it, with a text that is not the row's, so the run ends at exit 2 with no receipt, where it would report a surviving mutant at exit 0",
        mutant: [OLD, "fetch_add(32, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "a reading of the package's targets that changes a file of the plan's copy, under --mutant",
        shows: "one full commit: the plan of a mutant run reads where the record's targets stand in a copy of its own, which it drops, so that copy is held to the judged commit behind the reading; the stand-in Cargo adds a line to the mutant's target as it lists the packages, and the run ends at exit 2 ahead of the live judgment",
        standin: "metadata-edit",
        said: "the scratch copy holds \"crates/replay/src/lib.rs\" otherwise than the judged commit lists it, behind a child's run in it", ..UNJUDGED },
    Case { name: "a reading of an exact test's target that changes a file of the plan's copy",
        shows: "one full commit: the plan of a row of exact tests takes the target's place from what Cargo printed in a copy that it drops, and a file that a child changed there can place another target than the judged commit's: exit 2, where the stored lane run would credit the row at exit 0",
        row: UNITS, standin: "metadata-edit",
        said: "the scratch copy holds \"crates/replay/src/lib.rs\" otherwise than the judged commit lists it, behind a child's run in it", ..REFUSED },
    Case { name: "a failure of another test of the target's own harness, beside the selected test that passed",
        shows: "the rejection is the row's own check's: a rejection from another test's failure: the reproducer's exit states a failed attempt by its summary's count, whichever test failed, and the other test's line holds the row's text; the attempt's outcomes name the other test alone as failed; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(13, Ordering::Relaxed)"],
        said: "the rerun of unit::one ended as a failed attempt whose output reports unit::other as failed and unit::one as passed", ..UNJUDGED },
    Case { name: "the selected test alone failed in a harness that ran a second test",
        shows: "the mutant: a failed attempt whose outcomes name the selected test, and no other, as failed is that test's rejection as before",
        mutant: [OLD, "fetch_add(14, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2: the counter moved by 2\n", ..REJECTED },
    Case { name: "one failed test named under a summary that counts two",
        shows: "the rejection is the row's own check's: a rejection from another test's failure: the names of the failed tests and the summary's count are two readings of one attempt, and a count of two beside one name leaves a failure that no line names; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(15, Ordering::Relaxed)"],
        said: "the rerun of unit::one ended as a failed attempt whose output counts 2 failed tests in 1 summary", ..UNJUDGED },
    Case { name: "a failure whose framing holds the row's text behind a lone carriage return",
        shows: "the rejection is the row's own check's: a rejection read from the harness's own lines: the guard of the one failure parts the output at a lone carriage return and the search for the row's text parted it at line feeds alone, so a line the harness prints around a failure read as part of the test's own line; one parting serves both; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(16, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "a failure whose framing holds the row's text behind a vertical tab",
        shows: "the rejection is the row's own check's: a rejection read from the harness's own lines: the parser of test outcomes ends a line at a vertical tab as at each line break of its own, and a search that parts the output at line feeds reads the harness's line behind one as part of the test's own; the search reads the parser's lines; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(23, Ordering::Relaxed)"],
        said: "unit::one failed without the row's expected text in its stored output", ..UNJUDGED },
    Case { name: "a failure whose own line holds the row's text ahead of a lone carriage return",
        shows: "the mutant: the row's text in the failed test's own line is its rejection, with the line the harness prints behind a lone carriage return left out of the report",
        mutant: [OLD, "fetch_add(17, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2: the counter moved by 2, the statement has 1\n", ..REJECTED },
    Case { name: "a selected test that its failed attempt also reports as ignored",
        shows: "the rejection is the row's own check's: a rejection from an attempt that gives the selected test two outcomes: a test reported as ignored did not run, so its failure in the same output is not shown to be its own; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(18, Ordering::Relaxed)"],
        said: "as passed, and unit::one as ignored: the selected test is not the one test that failed", ..UNJUDGED },
    Case { name: "a row's text that stands in the outcome line of another test alone",
        shows: "the rejection is the row's own check's: a rejection from another test's line: the selected test alone failed in a harness that ran a second test, and the row's text stands only in the line by which the harness reports that the other test passed; where the attempt reports another test, the text counts inside the selected test's captured output alone; exit 2 with no receipt",
        row: EXPECT_OTHER, mutant: [OLD, "fetch_add(14, Ordering::Relaxed)"],
        said: "outside that test's own block", ..UNJUDGED },
    Case { name: "a row's text in another test's outcome line of a harness that captures no output",
        shows: "the rejection is the row's own check's: a rejection from another test's line: with no captured output of the selected test to search, the line by which the harness reports another test is passed over; exit 2 with no receipt",
        row: EXPECT_OTHER, mutant: [OLD, "fetch_add(19, Ordering::Relaxed)"],
        said: "outside that test's own block", ..UNJUDGED },
    Case { name: "a row's text in another test's outcome line behind a next-line character",
        shows: "the rejection is the row's own check's: a rejection from another test's line: the parser of test outcomes reads the line behind a next-line character as the other test's outcome, and a search that parts the output at line feeds reads it as a line that opens with that character and no outcome; the search reads the parser's lines; exit 2 with no receipt",
        row: EXPECT_OTHER, mutant: [OLD, "fetch_add(24, Ordering::Relaxed)"],
        said: "outside that test's own block", ..UNJUDGED },
    Case { name: "a row's text in another test's outcome line behind a space",
        shows: "the rejection is the row's own check's: a rejection from another test's line: the parser of test outcomes reads a line less the white space at its ends, so an outcome line behind a space reports the other test as passed; the search knows another test's line by that reading; exit 2 with no receipt",
        row: EXPECT_OTHER, mutant: [OLD, "fetch_add(25, Ordering::Relaxed)"],
        said: "outside that test's own block", ..UNJUDGED },
    Case { name: "a row's text in the line that starts another test, whose verdict stands on the next line",
        shows: "the rejection is the row's own check's: a rejection from another test's line: the parser of test outcomes reads a line that starts a test and a lone verdict behind it as that test's outcome; the search knows both lines as the other test's by that reading; exit 2 with no receipt",
        row: EXPECT_OTHER, mutant: [OLD, "fetch_add(26, Ordering::Relaxed)"],
        said: "outside that test's own block", ..UNJUDGED },
    Case { name: "a row's text on the standard error of a harness that ran a second test and captures no output",
        shows: "the rejection is the row's own check's: a rejection from a line that no header gives the selected test: where the attempt reports a second test, a line under no header of the selected test's captured output is one that either test can have printed, so it holds no rejection; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(19, Ordering::Relaxed)"],
        said: "the row's expected text stands in the stderr of the rerun of unit::one outside that test's own block", ..UNJUDGED },
    Case { name: "a row's text that another test prints in a harness that captures no output",
        shows: "the rejection is the row's own check's: a rejection from another test's line: the selected test alone failed, with another text, in a harness that ran a second test, which passed and printed the row's text in a line of its own under no header; where the attempt reports a second test, the text counts only inside the one block that the header of the selected test's captured output opens; exit 2 with no receipt",
        mutant: [OLD, "fetch_add(27, Ordering::Relaxed)"],
        said: "the row's expected text stands in the stdout of the rerun of unit::one outside that test's own block", ..UNJUDGED },
    Case { name: "a row's text on the standard error of a harness that ran the selected test alone and captures no output",
        shows: "the mutant: where the attempt reports the selected test alone, each line of its output is that test's, and its own line on the standard error, under no header, is its rejection",
        mutant: [OLD, "fetch_add(28, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2: the counter moved by 2\n", ..REJECTED },
    Case { name: "a rejection whose line holds a time of its own run",
        shows: "equal keys: a rejection's detail is the test's id and the row's expected text, which two runs of the row hold alike; the line that holds the text, with a time that the test measured, stands in the report beside it and in no key",
        mutant: [OLD, "fetch_add(29, Ordering::Relaxed)"],
        said: "unit::one FAILED: the counter moved by 2: the counter moved by 2 after ", ..REJECTED },
    Case { name: "a build of the workspace's packages that names the package's test executable twice",
        shows: "the rejection is the row's own check's: a rejection from a test executable that is not the one of the row's package and target: the rerun takes the executable that the build names for the package's identity and the target, and a build that names two of them leaves no verdict on either; exit 2 with no receipt",
        standin: "twice-built", said: "the build named 2 executables for lib", ..UNJUDGED },
    Case { name: "a package whose identity Cargo's metadata does not state",
        shows: "the rejection is the row's own check's: a rejection from a test executable taken by its place among those a build of the workspace's packages names: with no identity of the row's package, none of them is shown to be the package's own; exit 2 with no receipt",
        standin: "unnamed-package", said: "cargo metadata states no id of the package 'replay'", ..UNJUDGED },
];

/// The rows of the Quint lane at the command line, each over the checkout's own models and
/// records of the catalog, which the built tool lists its runner's cases over. The table's
/// fixture holds no run of the Quint lane, which the lane's own judge credits only with a
/// result of every case of the runner, so each row ends at exit 2: ahead of the lane's
/// judgment, where the arm refuses the row or a stored run that states no revision, where the
/// stored evidence holds a link, or where
/// the judged commit does not hold the lane's declaration as a regular file, or by
/// that judgment of a stored run of another lane, which holds a `results.json` and no more
/// of a Quint lane's run. The outcomes of a row over
/// a judged lane run stand in the arm's unit cases.
#[rustfmt::skip]
const QUINT: &[Case] = &[
    Case { name: "a row of the Quint lane that selects exact tests",
        shows: "one interface a lane: the arm of the Quint lane judges records alone, so a judge of the lane that selects exact tests is refused by that lane's arm; exit 2",
        row: MODEL_EXACT, said: "the judge selects exact tests, which the arm of the job quint does not judge", ..REFUSED },
    Case { name: "a row of the Quint lane with no stored lane run",
        shows: "the Quint arm: it runs no recipe of its lane in a clean copy, so a row of the lane is judged from a stored lane run's evidence alone; exit 2, with no scratch copy made",
        row: MODEL_ROW, stored: false,
        said: "the arm of the job quint runs no recipe of its lane: name the evidence directory of a stored lane run with EVIDENCE", ..REFUSED },
    Case { name: "a row of the Quint lane with no stored lane run, under a sticky temporary directory that every user can write",
        shows: "the Quint arm: it refuses a row with no stored lane run ahead of the scratch copy, so the refusal names EVIDENCE under a temporary directory in which the command makes no copy: one with the sticky bit, which the run's own check of its temporary directory passes and the copy's stronger rule refuses; exit 2",
        row: MODEL_ROW, stored: false, standin: "sticky-tmp",
        said: "the arm of the job quint runs no recipe of its lane: name the evidence directory of a stored lane run with EVIDENCE", ..REFUSED },
    Case { name: "the control selected, with no stored lane run",
        shows: "the Quint arm's mutant: the one control of the record that declares the row's replacement in the model at the mutant's path is the row's mutant, so the plan stands and the run ends at the next refusal, the recipe's; exit 2",
        row: MODEL_ROW, stored: false, said: "the arm of the job quint runs no recipe of its lane", ..UNJUDGED },
    Case { name: "the control selected, with no stored lane run, under a sticky temporary directory that every user can write",
        shows: "the Quint arm's mutant: a mutant run with no stored lane run makes no scratch copy either: under a temporary directory in which a copy's own rule refuses to stand, the refusal still names EVIDENCE and not the directory; exit 2",
        row: MODEL_ROW, stored: false, standin: "sticky-tmp",
        said: "the arm of the job quint runs no recipe of its lane: name the evidence directory of a stored lane run with EVIDENCE", ..UNJUDGED },
    Case { name: "the control of a check of what the model reaches selected, with no stored lane run",
        shows: "the Quint arm's mutant: the record's one control declares the row's replacement and, as its outcome, a check that passes, the search that ends with the witness unreached; that outcome is the rejection the row expects, so the plan stands and the run ends at the next refusal, the recipe's; exit 2",
        row: MODEL_REACH, stored: false, said: "the arm of the job quint runs no recipe of its lane", ..UNJUDGED },
    Case { name: "the control missing",
        shows: "the rejection is the row's own check's: a mutant receipt from a line that no control of the row's record declares: the line stands once in the model and is the replacement of a control of another record; exit 2 ahead of the lane's judgment",
        row: MODEL_MISSING, stored: false,
        said: "no control of the record binder-unlink-only-after-restores-model declares the replacement of the mutant's old text by its new text, and no other, in quint/binder.qnt", ..UNJUDGED },
    Case { name: "the control doubled",
        shows: "the rejection is the row's own check's: a mutant receipt from an ambiguous line: two controls of the row's record declare the row's replacement, and the arm takes neither; exit 2 ahead of the lane's judgment",
        row: MODEL_DOUBLED, stored: false,
        said: "2 controls of the record coverage-fence-and-acknowledgment-model declare the mutant's replacement in quint/coverage.qnt, coverage-mutant-fence-on-read and coverage-mutant-fence-on-read-order among them", ..UNJUDGED },
    Case { name: "an expected text that the control's line does not hold",
        shows: "the rejection is the row's own check's: a mutant receipt with no line that holds the text: the row expects another violation than the one its control declares; exit 2 ahead of the lane's judgment",
        row: MODEL_EXPECTS, stored: false,
        said: "does not stand in the line by which the lane's run rejects the mutant: control binder-mutant-release-skips-network: violation UnlinkOnlyAfterRestores", ..UNJUDGED },
    Case { name: "a row of the Quint lane over a stored run that is no run of its lane",
        shows: "no credit without a judgment: exit 0 on a record the run did not judge: the row is judged through the read-only path of credit with the lane's own judge, which derives no credit of the record from another lane's evidence; exit 2, a tool failure of the lane's judgment",
        row: MODEL_ROW, standin: "quint-results",
        said: "binder-unlink-only-after-restores-model: quint unbound-input: report.json differs from the report derived from the evidence", ..REFUSED },
    Case { name: "the control selected, over a stored run that is no run of its lane",
        shows: "the rejection is the row's own check's: a mutant receipt with no credited lane run under it: the plan stands, and the control is the mutant's rejection only behind a live judgment that credited the record; exit 2 and no receipt",
        row: MODEL_ROW, standin: "quint-results",
        said: "binder-unlink-only-after-restores-model: quint unbound-input: report.json differs from the report derived from the evidence", ..UNJUDGED },
    Case { name: "a stored run of the Quint lane that was stopped ahead of its results",
        shows: "one full commit: a run whose runner was stopped holds no results.json and states no revision, and the lane's judge ends it as incomplete at any commit whose bound files are the run's, so the arm refuses it ahead of the lane's judgment; exit 2 and no receipt",
        row: MODEL_ROW, standin: "quint-stopped",
        said: "the stored lane run states no revision: it holds no regular file results.json there, in which the lane's runner states its revision at its end", ..REFUSED },
    Case { name: "the control selected, over a stored run that was stopped ahead of its results",
        shows: "one full commit, under --mutant: the plan stands, and the run that states no revision is refused as the live run is; exit 2 and no receipt",
        row: MODEL_ROW, standin: "quint-stopped",
        said: "the stored lane run states no revision: it holds no regular file results.json there", ..UNJUDGED },
    Case { name: "a row of the Quint lane over a stored run, under a Git configuration that names a trace target",
        shows: "the receipt is the one write: a trace that a child of the lane's judge writes: the caller's directory of configuration files holds a Git configuration that names a file of the receipts' directory as the target of the event trace, with no trace variable in the environment; the lane's judge and the listings that the admission and the read-only path of credit start hold the three targets set off, so a Git process of theirs writes no such file; exit 2 by the judgment of a run that is none of the lane, and the receipts' directory holds nothing",
        row: MODEL_ROW, standin: "quint-traced",
        said: "binder-unlink-only-after-restores-model: quint unbound-input: report.json differs from the report derived from the evidence", ..REFUSED },
    Case { name: "a stored run of the Quint lane whose shards is a link",
        shows: "the Quint arm reads a stored run behind the structural check of its evidence: a link at shards leads to a directory outside the evidence, where an arm that lists through the link finds a shard with no results and refuses the run by that shard's name; the evidence is refused as a tree that holds a link, ahead of the arm's reading and with nothing listed behind the link; exit 2",
        row: MODEL_ROW, standin: "quint-linked-shards",
        said: "holds 'shards', a symbolic link or special file", ..REFUSED },
    Case { name: "a declaration of the Quint lane that the judged commit lacks and the checkout holds",
        shows: "one full commit: every declared input of a row is a regular file of the judged commit, the file of pins and blocked cases that the arm declares among them; the comparison of the checkout passes over a file that the commit does not name, so a copy that the checkout holds and the judged commit lacks would supply the pins to the admission, to the lane's judge and to the credit; exit 2 ahead of the checkout's read, and no receipt",
        row: MODEL_ROW, standin: "untracked-pins",
        said: "verification/quint/expected.json is no regular file of the judged commit", ..REFUSED },
    Case { name: "a declaration of the TLA+ tools jar that the judged commit lacks and the checkout holds",
        shows: "one full commit: the lane's judge holds each case with a temporal property to the jar that this file declares, so the arm declares it as well: a copy that the checkout holds and the judged commit lacks would supply the pin to the lane's judge; exit 2 ahead of the checkout's read, and no receipt",
        row: MODEL_ROW, standin: "untracked-tlc-pins",
        said: "verification/tlc/expected.json is no regular file of the judged commit", ..REFUSED },
    Case { name: "a declaration of the Quint lane that the judged commit holds as a link",
        shows: "one full commit: a link at the declaration's path compares equal by its text; the declaration is a regular file of the judged commit, or the run ends at exit 2 ahead of the checkout's read, with no receipt. The evidence directory that the run names holds no receipt of the lane: the admission ahead of a credit reads the declaration through no link below the top and ends the credit in its crash",
        row: MODEL_ROW, standin: "linked-pins",
        said: "verification/quint/expected.json is no regular file of the judged commit", ..REFUSED },
];

#[rustfmt::skip]
const TLC: &[Case] = &[
    Case { name: "a lane step of the TLC lane that a signal ends",
        shows: "the TLC arm's plan passes over the judged commit's own model, and a lane step that a signal ended is an interruption; exit 3",
        row: CHECKED_ROW, stored: false, standin: "kill-tlc", exit: 3,
        said: "exact-identity-gates-every-owner-mutation: tlc interrupted: a signal ended the lane's step lane-0", leaves: "incomplete", ..GOOD },
    Case { name: "a model added to the checkout behind a passed plan",
        shows: "one full commit: the lane adds a model that no commit holds to the checkout's models behind the arm's plan; the command's closing call of the arm refuses it, so the run that would end as the interruption above leaves no receipt; exit 2",
        row: CHECKED_ROW, stored: false, standin: "stray-model",
        said: "the checkout holds \"tla/Stray.tla\", which is no regular file of the judged commit, among the models under tla", ..REFUSED },
    Case { name: "a row of the TLC lane over a catalog that names records of two checkers, at a commit that holds the second one's declaration as a link",
        shows: "one full commit: an admission that passes on a declaration behind a link: the row is held to the declaration of each checker that the catalog names, the TLC lane's own first and then the Quint lane's, and not to its own lane's or to the first alone; exit 2 ahead of the admission and of the lane's start, and no receipt",
        row: CHECKED_ROW, stored: false, standin: "modelled-linked-pins",
        said: "verification/quint/expected.json is no regular file of the judged commit", ..REFUSED },
];

pub(super) fn differing(cases: &[Case]) -> Vec<String> {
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

#[test]
fn a_model_added_behind_a_passed_plan_of_the_tlc_arm_leaves_no_receipt() {
    let differing = differing(TLC);
    assert!(differing.is_empty(), "{}", differing.join("\n"));
}

/// Equal keys: a rejection's key holds the test's id and the row's expected text, and no word
/// of the line that holds the text. Two mutant runs of one row whose failed test prints the
/// time it took beside the row's text, a figure of its own run, both end at exit 1 and leave
/// receipts whose keys are equal, and each run's report and standard error hold that run's own
/// line, with its time, beside the detail.
#[test]
fn two_rejections_whose_lines_differ_in_a_time_hold_equal_keys() {
    let mut named = SCRATCH.iter();
    let named =
        named.find(|case| case.name == "a rejection whose line holds a time of its own run");
    let case = named.expect("the table holds the case");
    let runs = [ran(case), ran(case)];
    let read = |run: &Ran| {
        let receipt = run.receipt.as_deref().expect("the run leaves its receipt");
        let receipt = json::parse(receipt).expect("a receipt is JSON");
        let report = json::parse(&run.stdout).expect("the report is JSON");
        let key = member(&receipt, "key");
        let said = text(member(&report, "said"));
        let time = said.strip_prefix("the counter moved by 2 after ");
        let time = time.and_then(|rest| rest.strip_suffix(" ns"));
        let digits = time.is_some_and(|time| time.bytes().all(|byte| byte.is_ascii_digit()));
        assert!(digits, "the report holds the test's line: {said}");
        let told = format!("{}: {said}\n", text(member(&report, "detail")));
        assert!(run.stderr.ends_with(&told), "{}", run.stderr);
        assert_eq!(run.code, 1, "a rejection is exit 1");
        (json::line(key), text(member(key, "detail")), said)
    };
    let [(first, detail, said), (second, _, again)] = runs.each_ref().map(read);
    assert_eq!(
        runs[0].head, runs[1].head,
        "the fixture's commit is one commit"
    );
    assert_eq!(detail, "unit::one FAILED: the counter moved by 2");
    assert_eq!(first, second, "the keys of two rejections of one row");
    assert_ne!(said, again, "the two runs' lines differ in their time");
}

/// Equal keys: two runs of one row at one commit, each on a lane run in a directory of its own, leave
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

/// A row's receipt binds the lane run that it judged. The fixture of a credited record is laid
/// once and judged twice: both runs are credited with equal keys, and the `run` of each says
/// `stored` and holds the digest that the case itself takes of the lane receipt saved in the
/// evidence, so whoever compares the two receipts sees one lane run under two equal keys. No
/// key holds the digest. The case refuses a digest made anew for each judgment, one of the
/// evidence's path, and one that stands in the key.
#[test]
fn two_judgments_of_one_stored_lane_run_name_that_one_run() {
    let case = CASES.iter().find(|case| case.said == CREDITED);
    let case = case.expect("the table holds a credited record");
    let laid = laid(case);
    let runs = [row_over(case, &laid), row_over(case, &laid)];
    let saved = fs::read(laid.scratch.join("work/e/receipt.json")).expect("the lane's receipt");
    let saved = hexdigest(&saved);
    let keys = runs.each_ref().map(|run| {
        assert_eq!(difference(case, run), None);
        let receipt = run.receipt.as_deref().expect("the run leaves its receipt");
        let receipt = json::parse(receipt).expect("a receipt is JSON");
        let named = |name: &str| text(member(member(&receipt, "run"), name));
        assert_eq!(named("evidence"), "stored");
        assert_eq!(named("lane_receipt_sha256"), saved);
        json::line(member(&receipt, "key"))
    });
    assert_eq!(keys[0], keys[1]);
    assert!(!keys[0].contains(&saved), "{}", keys[0]);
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
