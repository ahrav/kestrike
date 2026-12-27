//! This module lists the hook's checks in run order and selects checks based on which paths changed.
//! [`checks_for`] names rows of [`ORDER`] and no command's words, so a check that changes its command
//! changes its row and the path lists that name its script.

use std::collections::HashSet;
use std::sync::{LazyLock, OnceLock};

use regex::Regex;

use crate::classes::{WORD, compiled};

use super::{Failure, Members};
use crate::chaos_contract::under;
use crate::text::Text;

/// A check of [`ORDER`]; its order is the run order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Check {
    SelectTests,
    Admit,
    Reconcile,
    Links,
    LinksSelfTest,
    Contract,
    Replay,
    Judges,
    Gameday,
    HostStop,
    Suite,
    TlaCheck,
    CellStarts,
}

/// One check: its argument vector, run in a worktree of the tip, the path whose presence at the tip the
/// selection asks for where it asks, and whether its Cargo build goes to [`TOOLS_TARGET`] under the
/// checkout's top level in place of the worktree's own target directory.
/// Where the plan names a base for `Check::Admit`, `--base` and that commit follow the row's argument
/// vector.
/// A row with `image` set starts the hook's own running image with the worktree's path and the words
/// that follow [`LAUNCHER`] in its argument vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub check: Check,
    pub argv: &'static [&'static str],
    pub held: Option<&'static str>,
    pub tools_target: bool,
    pub image: bool,
}

/// The directory under the checkout's top level that `scripts/tool.sh` builds into, which a row with
/// `tools_target` names to Cargo as `CARGO_TARGET_DIR`, so its build outlasts the tip's worktree.
pub const TOOLS_TARGET: &str = "target/tools";

pub const LAUNCHER: [&str; 2] = ["bash", "scripts/tool.sh"];

const CONTRACT: &str = "chaos/ledger.json";
const PROJECT: &str = "chaos/project.yaml";
const RECEIPTS: &str = "chaos/receipts";
const CLAIM: &str = "chaos/READINESS.md";
const JUDGES: &str = "crates/kestrike-tools/src/chaos_judges/mod.rs";
const GAMEDAY: &str = "crates/kestrike-tools/tests/gameday_judge.rs";
/// The module of the host stop controller's cases, whose presence at a tip says the tip holds them.
const HOST_STOP: &str = "crates/kestrike-tools/tests/host_stop_controller/mod.rs";
/// The module of the suite tool's cases, whose presence at a tip says the tip holds them.
const SUITE: &str = "crates/kestrike-tools/tests/suite_with_selection/mod.rs";
const CELL_STARTS: &str = "crates/kestrike-tools/tests/cell_start_scan/mod.rs";
/// The committed test inventory, whose presence at a tip runs the test selection's check there.
const INVENTORY: &str = "scripts/test-inventory.json";

/// The root of the tool `verify-receipts`, whose presence at a tip runs the receipt admission there.
/// The file arrives with the tool and with the workflow whose credit steps start it, so a tip cut
/// ahead of them runs no admission of this image.
pub(super) const ADMISSION: &str = "crates/kestrike-tools/src/tools/verify_receipts.rs";
/// The root of the TLC runner's library module, whose presence at a tip says the tip holds the module's
/// unit cases.
const TLA_CHECK: &str = "crates/kestrike-tools/src/tla_check/mod.rs";
/// The root of the links tool, whose presence at a tip with no comparison base and no registry runs the
/// links check.
const LINKS_TOOL: &str = "crates/kestrike-tools/src/tools/model_links/mod.rs";
/// The module of the links tool's cases, whose presence at a tip without a base runs the links cases.
const LINKS_CASES: &str = "crates/kestrike-tools/tests/model_links/mod.rs";

/// The checks in run order; the row of `check` stands at index `check as usize`.
pub const ORDER: [Row; 13] = [
    Row {
        check: Check::SelectTests,
        argv: &["bash", "scripts/tool.sh", "select-tests", "check"],
        held: Some(INVENTORY),
        tools_target: false,
        image: true,
    },
    Row {
        check: Check::Admit,
        argv: &["bash", "scripts/tool.sh", "verify-receipts", "admit"],
        held: Some(ADMISSION),
        tools_target: false,
        image: true,
    },
    Row {
        check: Check::Reconcile,
        argv: &["bash", "scripts/tool.sh", "judge-verus", "reconcile"],
        held: None,
        tools_target: false,
        image: true,
    },
    Row {
        check: Check::Links,
        argv: &["bash", "scripts/tool.sh", "model-links", "check"],
        held: Some(LINKS_TOOL),
        tools_target: false,
        image: true,
    },
    Row {
        check: Check::LinksSelfTest,
        argv: &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--test",
            "tools",
            "--",
            "links::",
            "model_links::",
        ],
        held: Some(LINKS_CASES),
        tools_target: true,
        image: false,
    },
    Row {
        check: Check::Contract,
        argv: &[
            "bash",
            "scripts/tool.sh",
            "chaos-validate-contract",
            CONTRACT,
            "--root",
            ".",
            "--project",
            PROJECT,
            "--receipts",
            RECEIPTS,
            "--check-claim",
            CLAIM,
        ],
        held: Some(CONTRACT),
        tools_target: false,
        image: false,
    },
    Row {
        check: Check::Replay,
        argv: &["bash", "scripts/tool.sh", "chaos-receipt-replay"],
        held: Some(CONTRACT),
        tools_target: false,
        image: true,
    },
    Row {
        check: Check::Judges,
        argv: &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--",
            "chaos_",
        ],
        held: Some(JUDGES),
        tools_target: true,
        image: false,
    },
    Row {
        check: Check::Gameday,
        argv: &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--test",
            "tools",
            "--",
            "gameday::",
            "gameday_judge::",
        ],
        held: Some(GAMEDAY),
        tools_target: true,
        image: false,
    },
    Row {
        check: Check::HostStop,
        argv: &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "host_stop::",
            "host_stop_checks::",
            "host_stop_controller::",
            "host_stop_support::",
        ],
        held: Some(HOST_STOP),
        tools_target: true,
        image: false,
    },
    Row {
        check: Check::Suite,
        argv: &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "suite_with_selection::",
        ],
        held: Some(SUITE),
        tools_target: true,
        image: false,
    },
    Row {
        check: Check::TlaCheck,
        argv: &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--lib",
            "--test",
            "tools",
            "--",
            "tla_check::",
            "judge_tlc::",
            "verify_tlc::",
        ],
        held: Some(TLA_CHECK),
        tools_target: true,
        image: false,
    },
    Row {
        check: Check::CellStarts,
        argv: &[
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "cell_start_scan::",
        ],
        held: Some(CELL_STARTS),
        tools_target: true,
        image: false,
    },
];

const _: () = {
    let mut at = 0;
    while at < ORDER.len() {
        assert!(
            ORDER[at].check as usize == at,
            "each row stands at its check's index"
        );
        at += 1;
    }
};

impl Check {
    /// `row` is the row of this check in [`ORDER`].
    pub fn row(self) -> &'static Row {
        &ORDER[self as usize]
    }
}

/// The links registry, which the links check reads at the tip.
pub(super) use crate::links::REGISTRY as LINKS_REGISTRY;

/// The paths whose change selects the test selection and the receipt admission, beside
/// [`SELECTION_PATTERN`], [`INTAKE_PREFIX`], [`SELECTOR_PREFIX`], [`CENSUS_DIRS`], [`CENSUS_READS`],
/// [`QUINT_CHECK_PREFIX`], [`VERIFIER_PREFIXES`], [`ADMISSION_MODULES`] and [`TLA_INPUT_PREFIX`].
const SELECTION_INPUTS: [&str; 7] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
    "verification/control-less.json",
    ".github/workflows/agent-checks.yml",
    "verification/atomics/census.json",
    "verification/verus/inventory.json",
];

const INTAKE_PREFIX: &str = "verification/intake/";
const TLA_INPUT_PREFIX: &str = "tla/";

const SELECTOR_PREFIX: &str = "crates/kestrike-tools/src/selector/";

const CENSUS_DIRS: [&str; 2] = [
    "crates/kestrike-tools/src/classify_atomics/",
    "crates/kestrike-tools/src/control_text/",
];

/// The files outside [`CENSUS_DIRS`] that the census reads or starts through: the classifier's tool
/// root, the two readers of Rust source, and the supervisor `bounded-start` with its tool root,
/// through which the admission starts the classifier.
const CENSUS_READS: [&str; 5] = [
    "crates/kestrike-tools/src/tools/classify_atomics.rs",
    "crates/kestrike-tools/src/production_text.rs",
    "crates/kestrike-tools/src/rust_text.rs",
    "crates/kestrike-tools/src/bounded_start.rs",
    "crates/kestrike-tools/src/tools/bounded_start.rs",
];

const QUINT_CHECK_PREFIX: &str = "crates/kestrike-tools/src/quint_check/";

/// The receipt verifier's sources by the start of their paths: its two library directories and its
/// two tool roots, `tools/verify_receipts.rs` and `tools/verify_receipts_child.rs`.
const VERIFIER_PREFIXES: [&str; 3] = [
    "crates/kestrike-tools/src/verify_receipts/",
    "crates/kestrike-tools/src/control_text/",
    "crates/kestrike-tools/src/tools/verify_receipts",
];

/// The directories of the crate's modules outside [`VERIFIER_PREFIXES`] whose rules the receipt
/// admission takes from its own image: the Kani judge's library, whose `profiles` the admission
/// reads from a start of `judge-kani`; the TLC runner's library, whose cases and model readers
/// give the admission each TLC control text and the intake register's model rule; and the Quint
/// judge's library, whose `blocked_cases` gives it the blocked Quint cases.
const ADMISSION_MODULES: [&str; 3] = [
    "crates/kestrike-tools/src/kani/",
    "crates/kestrike-tools/src/tla_check/",
    "crates/kestrike-tools/src/judge_quint/",
];

/// A judge script or a checker's `expected.json`. A name part is one or more word characters or `-`, and
/// the match may end before one final line feed.
static SELECTION_PATTERN: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\A(?:scripts/judge-(?:{WORD}|-)+\.py|verification/(?:{WORD}|-)+/expected\.json)\n?\z"
    ))
});

/// The directories of the links module, its tool root and their cases, a change at or under which runs
/// the links cases at any tip, beside [`LINKS_UNIT_CASES`], [`RESTART`] and [`LINKS_SUPPORT`].
const LINKS_OWN: [&str; 5] = [
    "crates/kestrike-tools/src/links/",
    "crates/kestrike-tools/src/tools/model_links/",
    "crates/kestrike-tools/tests/links/",
    "crates/kestrike-tools/tests/model_links/",
    "crates/kestrike-tools/tests/process_support/",
];

/// The links cases import helpers from these files in other case modules. Changing any listed file
/// runs the links cases at any tip. A listed file matches by its whole path.
const LINKS_SUPPORT: [&str; 3] = [
    "crates/kestrike-tools/tests/chaos_receipt_replay/streams.rs",
    "crates/kestrike-tools/tests/pre_push_checks/file_size.rs",
    "crates/kestrike-tools/tests/pre_push_checks/push.rs",
];

/// The file of the links module's unit cases, which the links cases' row runs with `--lib`.
const LINKS_UNIT_CASES: &str = "crates/kestrike-tools/src/links_tests.rs";

/// The `tools` tests use the helper in this directory to restart their test executable.
const RESTART_CASES: &str = "crates/kestrike-tools/tests/restart/";

const RESTART_CORE: &str = "crates/kestrike/src/restart/";

/// The tools library test build and the `tools` test executable both include `stand_in`.
const STAND_IN: &str = "crates/kestrike-tools/tests/stand_in/";

const STAND_IN_SIGCHLD: &str = "crates/kestrike-tools/tests/restart/sigchld.rs";

/// The tools library’s restart module, the tools test executable’s restart module and their shared token code.
const RESTART: [&str; 4] = [
    "crates/kestrike-tools/src/restart/",
    RESTART_CASES,
    RESTART_CORE,
    STAND_IN,
];

/// The directory of the tools crate's library sources, which holds the links module, its tool root and
/// every crate module they call. A change at or under it runs the links check on the tip's tree.
const LINKS_RULES: [&str; 1] = ["crates/kestrike-tools/src/"];

const VALIDATOR: &str = "crates/kestrike-tools/src/tools/chaos_validate_contract.rs";

/// The directories whose change, at or under them, selects the judges' test.
const JUDGES_DIRS: [&str; 10] = [
    "chaos/receipts/",
    "crates/kestrike-tools/src/chaos_contract/",
    "crates/kestrike-tools/src/chaos_harness/",
    "crates/kestrike-tools/src/chaos_judges/",
    "crates/kestrike-tools/src/chaos_replay/",
    "crates/kestrike-tools/src/chaos_replay_tests.rs",
    RESTART[0],
    RESTART_CASES,
    RESTART_CORE,
    STAND_IN,
];

const JUDGES_FILES: [&str; 7] = [
    CONTRACT,
    PROJECT,
    "chaos/approval-policy.md",
    "chaos/READINESS.md",
    "crates/kestrike-tools/src/tools/chaos_run_scenario.rs",
    "crates/kestrike-tools/src/tools/chaos_reach_probe.rs",
    VALIDATOR,
];

/// The Rust sources that the judges' test reads, which select it only at a tip that holds it.
pub(super) const JUDGES_SOURCES: [&str; 4] = [
    "crates/campaign-supervisor/src/campaign/calibration/controls.rs",
    "crates/campaign-supervisor/src/campaign/seeds/required.rs",
    "crates/campaign-supervisor/src/campaign/seeds.rs",
    "crates/campaign-supervisor/src/protocol/summary.rs",
];

const JUDGE_DIRS: [&str; 1] = ["crates/kestrike-tools/src/gameday/"];

const JUDGE_READS: [&str; 7] = [
    "crates/kestrike-tools/src/host_stop/files.rs",
    "crates/kestrike-tools/src/tools/gameday_judge.rs",
    GAMEDAY,
    "scripts/fis-profiles.json",
    "verification/readiness/gamedays.json",
    "crates/kestrike/src/failover/zone_loop/directory.rs",
    "crates/kestrike/src/failover/standbys.rs",
];

const GAMEDAY_FIXTURES: &str = "scripts/gameday-fixtures/";

/// These directories cover the host stop controller's Rust modules, tool root, cases, and test
/// support, including the helper that launches the test executable. A change at or under any listed
/// directory runs the host stop cases at any tip.
const HOST_STOP_OWN: [&str; 13] = [
    "crates/kestrike-tools/src/host_stop/",
    "crates/kestrike-tools/src/host_stop_controller/",
    "crates/kestrike-tools/src/gameday/",
    "crates/kestrike-tools/src/tools/host_stop_controller/",
    "crates/kestrike-tools/tests/host_stop/",
    "crates/kestrike-tools/tests/host_stop_checks/",
    "crates/kestrike-tools/tests/host_stop_controller/",
    "crates/kestrike-tools/tests/host_stop_support/",
    "crates/kestrike-tools/tests/process_support/",
    "crates/kestrike-tools/tests/fis_support/",
    RESTART_CASES,
    RESTART_CORE,
    STAND_IN,
];

/// The files of the tree the host stop controller's cases read: its fixtures, the held fixture, the
/// catalog and the two files that declare the package's list bounds.
const HOST_STOP_FIXTURES: [&str; 2] = ["scripts/host-stop-fixtures/", GAMEDAY_FIXTURES];
const HOST_STOP_READS: [&str; 3] = [
    "verification/readiness/gamedays.json",
    "crates/kestrike/src/failover/zone_loop/directory.rs",
    "crates/kestrike/src/failover/standbys.rs",
];

/// A change at or under the suite tool's directory, its cases' directory, the selector library that
/// judges the suite's run or the stand-in writer the cases use selects the suite's cases at any tip.
const SUITE_OWN: [&str; 4] = [
    SELECTOR_PREFIX,
    "crates/kestrike-tools/src/tools/suite_with_selection/",
    "crates/kestrike-tools/tests/suite_with_selection/",
    STAND_IN,
];

/// The files of the tree the suite tool's cases read: the inventory, the registry and the catalog.
const SUITE_READS: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

const TLA_RUNNER: &str = "crates/kestrike-tools/src/tla_check/";

/// A change to a TLC library, tool root or case, the restart helper or the stand-in writer selects
/// the runner, judge and verifier tests.
const TLA_CHECK_OWN: [&str; 10] = [
    "crates/kestrike-tools/src/judge_tlc/",
    TLA_RUNNER,
    "crates/kestrike-tools/src/tools/judge_tlc.rs",
    "crates/kestrike-tools/src/tools/tla_check.rs",
    "crates/kestrike-tools/tests/judge_tlc/",
    "crates/kestrike-tools/tests/tla_check.rs",
    RESTART_CASES,
    RESTART_CORE,
    STAND_IN,
    "crates/kestrike-tools/tests/verify_tlc/",
];

/// The TLC tests read these declarations, modules and configurations from the working tree. The
/// verifier's cases also start the receipt verifier, whose sources [`VERIFIER_PREFIXES`] names.
const TLA_CHECK_READS: [&str; 18] = [
    "tla/Device.cfg",
    "tla/Device.tla",
    "tla/DeviceMC.tla",
    "tla/Identity.cfg",
    "tla/Identity.tla",
    "tla/IdentityMC.tla",
    "tla/Lifecycle.cfg",
    "tla/Lifecycle.tla",
    "tla/LifecycleMC.tla",
    "tla/LossFence.cfg",
    "tla/LossFence.tla",
    "tla/LossFenceMC.tla",
    "tla/Recovery.cfg",
    "tla/Recovery.tla",
    "tla/RecoveryMC.tla",
    "verification/obligations.json",
    "verification/tlc/expected.json",
    "scripts/tool.sh",
];

/// `tla_check_own` holds for a path at or under a directory of [`TLA_CHECK_OWN`], a change to which
/// runs the cases of both modules at any tip.
pub(super) fn tla_check_own(path: &str) -> bool {
    at_or_under(&TLA_CHECK_OWN, path)
}

/// `tla_check_input` holds for a path the module's cases read from the tree, whose change runs them at a
/// tip that holds them.
pub(super) fn tla_check_input(path: &str) -> bool {
    TLA_CHECK_READS.contains(&path)
        || VERIFIER_PREFIXES
            .iter()
            .any(|prefix| path.starts_with(prefix))
}

/// `selection_input` holds for a path whose change selects the test selection and the receipt admission.
pub(super) fn selection_input(path: &str) -> bool {
    SELECTION_INPUTS.contains(&path)
        || path.starts_with(TLA_INPUT_PREFIX)
        || at_or_under(&CENSUS_DIRS, path)
        || CENSUS_READS.contains(&path)
        || SELECTION_PATTERN.is_match(path)
        || at_or_under(&ADMISSION_MODULES, path)
        || path.starts_with(INTAKE_PREFIX)
        || path.starts_with(SELECTOR_PREFIX)
        || at_or_under(&[QUINT_CHECK_PREFIX], path)
        || VERIFIER_PREFIXES
            .iter()
            .any(|prefix| path.starts_with(prefix))
        || path
            .strip_prefix("quint/")
            .is_some_and(|name| name.ends_with(".qnt") && !name.contains('/'))
}

/// `suite_own` holds for a path at or under a directory of [`SUITE_OWN`] and for [`STAND_IN_SIGCHLD`].
/// A change to such a path runs the suite tool's cases at any tip.
pub(super) fn suite_own(path: &str) -> bool {
    at_or_under(&SUITE_OWN, path) || path == STAND_IN_SIGCHLD
}

/// `suite_input` holds for a path the suite tool's cases read from the tree, whose change runs them at a
/// tip that holds them.
pub(super) fn suite_input(path: &str) -> bool {
    SUITE_READS.contains(&path)
}

/// A change at or under this directory runs the cell start scan's cases at any tip.
const CELL_STARTS_OWN: [&str; 1] = ["crates/kestrike-tools/tests/cell_start_scan/"];

const CELL_STARTS_SOURCES: [&str; 1] =
    ["crates/kestrike/src/storage/device/spdk/hardware_tests/cell/"];

const CELL_STARTS_SPAWNER: &str = "crates/kestrike/src/exact_child.rs";

/// When `cell_starts_own` holds for a changed path, the cell start scan's cases run at any tip.
pub(super) fn cell_starts_own(path: &str) -> bool {
    at_or_under(&CELL_STARTS_OWN, path)
}

pub(super) fn cell_starts_input(path: &str) -> bool {
    at_or_under(&CELL_STARTS_SOURCES, path) || path == CELL_STARTS_SPAWNER
}

pub(super) fn gameday_input(path: &str) -> bool {
    at_or_under(&JUDGE_DIRS, path)
        || at_or_under(&RESTART, path)
        || JUDGE_READS.contains(&path)
        || path.starts_with(GAMEDAY_FIXTURES)
}

/// `host_stop_own` holds for a path at or under a directory of [`HOST_STOP_OWN`], a change to which runs
/// the host stop controller's cases at any tip.
pub(super) fn host_stop_own(path: &str) -> bool {
    at_or_under(&HOST_STOP_OWN, path)
}

/// A change to a path for which `links_own` holds runs the links cases at any tip.
fn links_own(path: &str) -> bool {
    at_or_under(&LINKS_OWN, path)
        || at_or_under(&RESTART, path)
        || path == LINKS_UNIT_CASES
        || LINKS_SUPPORT.contains(&path)
}

/// `at_or_under` holds for `path` where it names one of `dirs`, each written with its final `/`, or an
/// entry under one.
fn at_or_under(dirs: &[&str], path: &str) -> bool {
    dirs.iter()
        .any(|dir| path.starts_with(dir) || dir.strip_suffix('/') == Some(path))
}

/// `host_stop_input` holds for a path the host stop controller's cases read from the tree, whose change
/// runs them at a tip that holds them.
pub(super) fn host_stop_input(path: &str) -> bool {
    HOST_STOP_READS.contains(&path)
        || HOST_STOP_FIXTURES
            .iter()
            .any(|prefix| path.starts_with(prefix))
}

/// `chaos_change` holds when a path is `chaos` or lies under `chaos/`.
pub(super) fn chaos_change<S: AsRef<str>>(paths: &[S]) -> bool {
    paths
        .iter()
        .any(|path| path.as_ref() == "chaos" || path.as_ref().starts_with("chaos/"))
}

type BuildInputs = Result<HashSet<String>, &'static str>;
pub(super) static SHARED_INPUTS: OnceLock<BuildInputs> = OnceLock::new();

pub(super) fn digest_inputs(harness: &str, judges: &str) -> BuildInputs {
    let inputs = crate::judges::TOOL_BUILD_INPUTS;
    if inputs.is_empty() {
        return Err("the build lists no inputs for the contract validator");
    }
    let mut paths: HashSet<_> = inputs
        .iter()
        .map(|path| path.trim_end_matches('/').to_owned())
        .collect();
    for (name, missing) in [
        (
            harness,
            "the build lists no source files for the chaos harness digest",
        ),
        (
            judges,
            "the build lists no source files for the chaos judges digest",
        ),
    ] {
        let files = crate::judges::files(name)
            .filter(|files| !files.is_empty())
            .ok_or(missing)?;
        paths.extend(files.iter().map(|path| crate::judges::below_top(path)));
    }
    Ok(paths)
}

pub(super) fn build_inputs() -> Result<&'static HashSet<String>, Failure> {
    SHARED_INPUTS
        .get_or_init(|| digest_inputs("chaos_harness", "chaos_judges"))
        .as_ref()
        .map_err(|message| Failure::Refused((*message).to_owned()))
}

/// Build-time inputs include the tools build and both chaos digests. Directory entries cover
/// files added or removed at the pushed tip. The tip's project supplies the frozen paths.
///
/// # Errors
///
/// The push requires each build inventory to be present and nonempty.
pub fn validator_change<S: AsRef<str>>(paths: &[S], frozen: &[Text]) -> Result<bool, Failure> {
    let inputs = build_inputs()?;
    if frozen.iter().any(|entry| entry.as_bytes() == b".") {
        return Ok(!paths.is_empty());
    }
    let evidence =
        crate::chaos_contract::receipt_files::evidence_root(std::path::Path::new(RECEIPTS));
    Ok(paths.iter().any(|path| {
        let path = path.as_ref();
        if [CONTRACT, PROJECT, CLAIM].contains(&path)
            || std::path::Path::new(path).starts_with(RECEIPTS)
            || std::path::Path::new(path).starts_with(&evidence)
            || at_or_under(
                &[
                    "chaos/tests/",
                    "crates/kestrike-tools/tests/chaos_recorded/",
                    "crates/kestrike-tools/tests/chaos_contract_streams/",
                ],
                path,
            )
            || JUDGES_SOURCES.contains(&path)
            || under(&Text::from(path), frozen)
        {
            return true;
        }
        let mut prefix = Some(path);
        while let Some(at) = prefix {
            if inputs.contains(at) {
                return true;
            }
            prefix = at.rsplit_once('/').map(|(parent, _)| parent);
        }
        false
    }))
}

/// Whether the tip holds the script of a check that a change to one of its inputs runs only where it is
/// held. [`super::Plan`] reads each field from the tip, and a field may be
/// `false` wherever none of its check's inputs changed, since the selection then asks nothing of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub contract: bool,
    pub select_tests: bool,
    pub admit: bool,
    pub judges: bool,
    pub replay: bool,
    pub gameday: bool,
    pub host_stop: bool,
    pub suite: bool,
    pub tla_check: bool,
    pub cell_starts: bool,
}

impl Default for Held {
    fn default() -> Self {
        Self {
            contract: true,
            select_tests: true,
            admit: true,
            judges: true,
            replay: false,
            gameday: true,
            host_stop: true,
            suite: true,
            tla_check: true,
            cell_starts: true,
        }
    }
}

/// `checks_for` returns the checks that the changed `paths` require, in run order.
///
/// `sources` are the paths the Verus inventory names and `links` the paths whose change needs the links
/// check; `None` for `sources` indicates a decoding or iteration failure for the inventory bytes Git
/// printed, and `None` for `links` indicates a registry parse failure, a registry dependency whose entry
/// in one listing of the tip is missing or of another type than a regular blob, or a missing registry
/// beneath a symbolic link, and
/// then any change runs that check, which reports the defect. `ignore_changed` says an ignore attribute of a Rust test, or the name of the fn it
/// marks, changed. `validator_changed` is [`validator_change`] for a tip with a project and false
/// for a pre-contract tip. It selects the contract and judges' rows where the tip holds their files.
/// The replay runs on a chaos-tree change at a tip that holds `chaos/ledger.json`. A
/// change at or under a directory of the host stop controller's Rust modules or cases runs its cases at
/// any tip, where a tip that lacks them matches no case and the weakened-test scan reports the removal.
/// The suite tool's cases run at any tip when a changed path matches [`suite_own`], and at a tip that
/// holds them when a changed path matches [`suite_input`]. The cell start scan's cases run at any tip
/// for [`cell_starts_own`] and at a tip that holds them for [`cell_starts_input`].
/// The cases of the TLC runner's and the TLC judge's library modules run the same way: at any tip for a
/// change at or under either module's directory, and at a tip that holds them for a change to a file
/// they read.
/// A changed path for which [`links_own`] holds selects `Check::LinksSelfTest` at any tip, and a changed
/// path at or under the directory of [`LINKS_RULES`] selects `Check::Links`.
pub fn checks_for<S: AsRef<str>>(
    paths: &[S],
    sources: Option<&Members>,
    links: Option<&Members>,
    ignore_changed: bool,
    validator_changed: bool,
    held: Held,
) -> Vec<Check> {
    let any = |test: &dyn Fn(&str) -> bool| paths.iter().any(|path| test(path.as_ref()));
    let mut checks = Vec::new();
    if ignore_changed || any(&selection_input) {
        if held.select_tests {
            checks.push(Check::SelectTests);
        }
        if held.admit {
            checks.push(Check::Admit);
        }
    }
    let named = |members: Option<&Members>, path: &str| members.is_some_and(|set| set.holds(path));
    if (!paths.is_empty() && sources.is_none())
        || any(&|path| path.starts_with("verification/verus/") || named(sources, path))
    {
        checks.push(Check::Reconcile);
    }
    if (!paths.is_empty() && links.is_none())
        || any(&|path| named(links, path) || at_or_under(&LINKS_RULES, path))
    {
        checks.push(Check::Links);
    }
    if any(&links_own) {
        checks.push(Check::LinksSelfTest);
    }
    let chaos = chaos_change(paths);
    if chaos
        || (validator_changed && held.contract)
        || any(&|path| {
            path == VALIDATOR
                || path == "crates/kestrike-tools/src/tools/chaos_reach_probe.rs"
                || path == "crates/kestrike-tools/src/tools/chaos_run_scenario.rs"
                || at_or_under(
                    &[
                        "crates/kestrike-tools/src/chaos_contract/",
                        "crates/kestrike-tools/src/chaos_judges/",
                        "crates/kestrike-tools/src/chaos_harness/",
                    ],
                    path,
                )
        })
    {
        checks.push(Check::Contract);
    }
    if held.replay && chaos {
        checks.push(Check::Replay);
    }
    if any(&|path| at_or_under(&JUDGES_DIRS, path) || JUDGES_FILES.contains(&path))
        || held.judges && (validator_changed || any(&|path| JUDGES_SOURCES.contains(&path)))
    {
        checks.push(Check::Judges);
    }
    if held.gameday && any(&gameday_input) {
        checks.push(Check::Gameday);
    }
    if any(&host_stop_own) || held.host_stop && any(&host_stop_input) {
        checks.push(Check::HostStop);
    }
    if any(&suite_own) || held.suite && any(&suite_input) {
        checks.push(Check::Suite);
    }
    if any(&tla_check_own) || held.tla_check && any(&tla_check_input) {
        checks.push(Check::TlaCheck);
    }
    if any(&cell_starts_own) || held.cell_starts && any(&cell_starts_input) {
        checks.push(Check::CellStarts);
    }
    checks
}
