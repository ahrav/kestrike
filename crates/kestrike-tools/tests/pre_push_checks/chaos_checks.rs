#[cfg(target_os = "linux")]
use std::fs;
#[cfg(target_os = "linux")]
use std::os::unix::fs::PermissionsExt;
#[cfg(target_os = "linux")]
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
use super::file_size::{ROOM, started};
use super::push::{ADMIT, Fixture, ZERO};
#[cfg(target_os = "linux")]
use super::push::{directory, finished, masked, spawn_with_input};
use super::sent::tracks_an_unrelated_root;

pub const CONTRACT_CHECK: &str = "chaos-validate-contract chaos/ledger.json --root . --project chaos/project.yaml --receipts chaos/receipts --check-claim chaos/READINESS.md";

/// The contract check's command, as the hook announces it and lists it among a push's failures.
pub fn contract_command() -> String {
    format!("bash scripts/tool.sh {CONTRACT_CHECK}")
}
pub fn paired_lines(head: &str, base: &str, argv: &[&str]) -> String {
    let command = argv.join(" ");
    let head = &head[..12];
    let base = &base[..12];
    let pair = format!("{command}: refs/heads/x: remote base {base}");
    format!(
        "pre-push: {head}: {command}\npre-push: {head}: {command}: N s\npre-push: {head}: {pair}\npre-push: {pair}: N s\npre-push: {pair}: findings: tip 0, base 0\n"
    )
}

/// A Rust source the judges' cases read: its change runs them at a tip that holds [`JUDGES`].
pub const CONTROLS: &str = "crates/campaign-supervisor/src/campaign/calibration/controls.rs";

/// The root of the chaos judges' library; a tip that holds it holds their cases.
pub const JUDGES: &str = "crates/kestrike-tools/src/chaos_judges/mod.rs";

/// The root of the contract validator's tool. The hook starts the contract check at a base whose
/// tree holds the ledger only where that tree also holds an entry at this path.
pub const VALIDATOR_ROOT: &str = "crates/kestrike-tools/src/tools/chaos_validate_contract.rs";

/// The line the stand-in `cargo` logs for the judges' row.
pub const JUDGES_RUN: &str = "cargo test --locked --package kestrike-tools --lib -- chaos_";

/// The stand-in of `scripts/tool.sh` in a fixture's contract: it appends its arguments as one line to
/// the file `STUB_LOG` names and exits with `STUB_<TOOL>`, the tool's name in capitals with `_` for
/// `-`, or with 0 where that variable is unset.
pub const TOOL: &str = "printf '%s\\n' \"$*\" >> \"$STUB_LOG\"\n\
var=$(printf '%s' \"$1\" | tr 'abcdefghijklmnopqrstuvwxyz-' 'ABCDEFGHIJKLMNOPQRSTUVWXYZ_')\n\
eval \"code=\\${STUB_$var:-0}\"\n\
exit \"$code\"\n";

pub const PROJECT: &str = "out_of_scope:\n  - p\nfrozen_paths:\n  - chaos/project.yaml\n";

pub const RUN: &str =
    "{\"system_build\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"}\n";

/// `contract` commits a chaos contract with the tools launcher as [`TOOL`] and stubs at the judges'
/// library root and at the validator's tool root, and returns the commit.
pub fn contract(fx: &Fixture) -> String {
    fx.commit(&[
        ("chaos/ledger.json", "{}\n"),
        ("chaos/READINESS.md", "r\n"),
        ("scripts/tool.sh", TOOL),
        (JUDGES, "j\n"),
        (VALIDATOR_ROOT, "v\n"),
        ("chaos/receipts/fences/row.json", "{}\n"),
        ("chaos/runs/run/run.json", RUN),
        ("chaos/project.yaml", PROJECT),
        ("chaos/approval-policy.md", "a\n"),
        ("chaos/survey.md", "s\n"),
    ])
}

#[test]
fn a_build_change_before_the_contract_exists_runs_neither_chaos_check() {
    let fx = Fixture::new();
    let head = fx.commit(&[("crates/kestrike-tools/build.rs", "build input\n")]);
    let run = fx.push(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert!(!run.stderr.contains("chaos-validate-contract") && !run.stderr.contains(JUDGES_RUN));
}

#[test]
fn an_unreadable_or_malformed_freeze_refuses_the_push_before_checks_start() {
    let fx = Fixture::new();
    let base = contract(&fx);
    fx.git(&["rm", "-q", "--", "chaos/project.yaml"]);
    let missing = fx.commit(&[("unrelated", "missing project\n")]);
    let run = fx.push(&[(&missing, &base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("the contract requires a regular project file"),
        "{}",
        run.stderr
    );
    for source in [
        "p\n",
        "frozen_paths:\n",
        "frozen_paths: []\n",
        "frozen_paths:\n  - ../outside\n",
        "frozen_paths:\n  - dir/\n    continuation\n",
        "frozen_paths:\n  - one/\nfrozen_paths:\n  - two/\n",
    ] {
        let head = fx.commit(&[("chaos/project.yaml", source)]);
        let run = fx.push(&[(&head, &base)]);
        assert_eq!(run.code, Some(2), "{}", run.stderr);
        let reason = format!(
            "pre-push: chaos/project.yaml at {}: frozen_paths must be one nonempty block list of paths inside the repository",
            &head[..12]
        );
        assert!(run.stderr.contains(&reason), "{}", run.stderr);
    }
    let head = fx.commit(&[("chaos/project.yaml", PROJECT), ("other", "shared input\n")]);
    fx.wrap_git_around("case \"$3:$4:$5\" in cat-file:blob:*:chaos/project.yaml) echo cannot-read-project >&2; exit 1;; esac");
    let run = fx.push(&[(&head, &base)]);
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(run.stderr.contains("cannot-read-project"), "{}", run.stderr);
    assert!(fx.ran().is_empty());
}

#[test]
fn a_launcher_change_runs_each_chaos_check_whose_marker_the_tip_holds() {
    let fx = Fixture::new();
    let base = contract(&fx);
    for (removed, expected) in [
        (
            None,
            vec![CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN],
        ),
        (Some(JUDGES), vec![CONTRACT_CHECK; 2]),
        (Some("chaos/ledger.json"), vec![JUDGES_RUN; 2]),
    ] {
        fx.git(&["checkout", "-q", "--detach", &base]);
        let before = match removed {
            None => base.clone(),
            Some(path) => {
                fx.git(&["rm", "-q", "--", path]);
                fx.commit(&[])
            }
        };
        let head = fx.commit(&[("scripts/tool.sh", &format!("# launch\n{TOOL}"))]);
        fx.clear();
        let run = fx.push(&[(&head, &before)]);
        assert_eq!(run.code, Some(0), "{}", run.stderr);
        assert_eq!(fx.ran(), expected, "{removed:?}");
        assert!(
            !run.stderr.contains("chaos-receipt-replay"),
            "{}",
            run.stderr
        );
    }
}

#[test]
fn a_claim_change_runs_the_validator_and_the_judges_test() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let head = fx.commit(&[("chaos/READINESS.md", "r\n\n")]);
    let run = fx.push(&[(&head, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN]
    );
}

/// The controls select each chaos row whose marker the pushed tip holds.
#[cfg(target_os = "linux")]
#[test]
fn a_change_to_the_calibration_controls_runs_the_judges_test_of_a_tip_that_holds_it() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let held = fx.commit(&[(CONTROLS, "depth, n and k\n")]);
    fx.git(&["checkout", "-q", "--detach", &base]);
    fx.git(&["rm", "-q", "--", JUDGES]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let start = fx.git(&["rev-parse", "HEAD"]);
    let lacking = fx.commit(&[(CONTROLS, "depth, n and k\n")]);
    let run = fx.push(&[(&held, &base), (&lacking, &start)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [
            CONTRACT_CHECK,
            CONTRACT_CHECK,
            JUDGES_RUN,
            JUDGES_RUN,
            CONTRACT_CHECK,
            CONTRACT_CHECK
        ]
    );
}

/// A chaos change at a tip that holds `chaos/ledger.json` runs the replay after the contract check, and
/// a replay refusal blocks the push and reports its reason on standard output. Deleting the ledger runs
/// the contract check and the judges' test only.
#[cfg(target_os = "linux")]
#[test]
fn a_chaos_change_at_a_tip_that_holds_the_receipt_replay_runs_it_and_its_failure_blocks() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let head = fx.commit(&[("chaos/survey.md", "s\n\n")]);
    let run = fx.push(&[(&head, &base)]);
    let short = &head[..12];
    let started = format!("pre-push: {short}: bash scripts/tool.sh chaos-receipt-replay\n");
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains(&started), "{}", run.stderr);
    assert_eq!(run.stdout, "", "{}", run.stderr);
    assert_eq!(fx.ran(), [CONTRACT_CHECK; 2]);
    let refused = fx.commit(&[("chaos/runs/run/run.json", "{}\n")]);
    fx.clear();
    let run = fx.push(&[(&refused, &head)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN]
    );
    assert_eq!(
        run.stdout,
        "chaos-receipt-replay: chaos/runs/run/run.json has system_build None, not 64 lowercase \
         hexadecimal digits\n"
    );
    assert!(
        run.stderr
            .contains("pre-push: failed: bash scripts/tool.sh chaos-receipt-replay\n"),
        "{}",
        run.stderr
    );
    fx.git(&["rm", "-q", "--", "chaos/ledger.json"]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let removed = fx.git(&["rev-parse", "HEAD"]);
    fx.clear();
    let run = fx.push(&[(&removed, &head)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        fx.ran(),
        [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN, JUDGES_RUN]
    );
    assert!(
        !run.stderr.contains("chaos-receipt-replay"),
        "{}",
        run.stderr
    );
}

/// `cargo_runs` lists the lines the stand-in `cargo` logged, in the log's order.
#[cfg(target_os = "linux")]
fn cargo_runs(fx: &Fixture) -> Vec<String> {
    fx.ran()
        .into_iter()
        .filter(|line| line.starts_with("cargo"))
        .collect()
}

/// The line the stand-in `cargo` logs for the game-day judge's row.
#[cfg(target_os = "linux")]
pub const GAMEDAY_RUN: &str =
    "cargo test --locked --package kestrike-tools --lib --test tools -- gameday:: gameday_judge::";

#[cfg(target_os = "linux")]
#[test]
fn a_game_day_input_push_runs_the_isolated_self_test_and_its_failure_blocks() {
    let fx = Fixture::new();
    let cases = "crates/kestrike-tools/tests/gameday_judge.rs";
    let target = fs::canonicalize(&fx.top)
        .expect("the checkout's top resolves")
        .join("target/tools")
        .to_string_lossy()
        .into_owned();
    let head = fx.commit(&[("verification/readiness/gamedays.json", "{}\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert!(
        !fx.ran().iter().any(|line| line.starts_with("cargo")),
        "{:?}",
        fx.ran()
    );
    let held = fx.commit(&[(cases, "")]);
    let tip = fx.commit(&[("verification/readiness/gamedays.json", "{}\n\n")]);
    for remote in [held.as_str(), ZERO] {
        fx.clear();
        if remote == ZERO {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            tracks_an_unrelated_root(|args| fx.git(args));
        }
        let run = fx.push_with(&[(&tip, remote)], &[("cargo", 1)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(cargo_runs(&fx), [GAMEDAY_RUN]);
        assert_eq!(fx.targets(), [target.as_str()]);
        let own = fs::canonicalize(fx.top.join("target/pre-push.d"))
            .expect("the tool's directory under the checkout resolves");
        let dirs = fx.cargo_dirs();
        assert_eq!(dirs.len(), 1, "{dirs:?}");
        let dir = Path::new(&dirs[0]);
        assert_eq!(dir.parent(), Some(own.as_path()), "{dirs:?}");
        assert!(
            dir.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("kestrike-pre-push-")),
            "{dirs:?}"
        );
        assert!(
            run.stderr.contains(&format!("failed: {GAMEDAY_RUN}")),
            "{}",
            run.stderr
        );
        assert_eq!(
            run.stderr.contains("no comparison base"),
            remote == ZERO,
            "{}",
            run.stderr
        );
    }
    fx.git(&["rm", "-q", "--", cases]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let removed = fx.git(&["rev-parse", "HEAD"]);
    fx.clear();
    let run = fx.push(&[(&removed, &tip)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("blocks case-removed:crates/kestrike-tools/tests/gameday_judge.rs"),
        "{}",
        run.stderr
    );
    assert!(
        !fx.ran().iter().any(|line| line.starts_with("cargo")),
        "{:?}",
        fx.ran()
    );
}

/// The module of the suite tool's cases, whose presence at a tip says the tip holds them.
#[cfg(target_os = "linux")]
const SUITE_CASES: &str = "crates/kestrike-tools/tests/suite_with_selection/mod.rs";

/// The line the stand-in `cargo` logs for the suite tool's row.
#[cfg(target_os = "linux")]
const SUITE_RUN: &str =
    "cargo test --locked --package kestrike-tools --test tools -- suite_with_selection::";

/// A push that changes a file the selection judge loads runs the suite tool's cases only at a tip that
/// holds them, with a base or with none, in the launcher's target directory under the checkout's top, and
/// their failure fails the push. A push that removes the cases runs the row, whose filter then matches no
/// case, and the weakened-test scan blocks the removal.
#[cfg(target_os = "linux")]
#[test]
fn a_suite_tool_input_push_runs_its_cases_and_their_failure_blocks() {
    let fx = Fixture::new();
    let input = "scripts/test-registry.json";
    let target = fs::canonicalize(&fx.top)
        .expect("the checkout's top resolves")
        .join("target/tools")
        .to_string_lossy()
        .into_owned();
    let head = fx.commit(&[(input, "{}\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert_eq!(cargo_runs(&fx), Vec::<String>::new());
    let held = fx.commit(&[(SUITE_CASES, "")]);
    let tip = fx.commit(&[(input, "{}\n\n")]);
    for remote in [held.as_str(), ZERO] {
        fx.clear();
        if remote == ZERO {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            tracks_an_unrelated_root(|args| fx.git(args));
        }
        let run = fx.push_with(&[(&tip, remote)], &[("cargo", 1)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(cargo_runs(&fx), [SUITE_RUN]);
        assert_eq!(fx.targets(), [target.as_str()]);
        assert!(
            run.stderr.contains(&format!("failed: {SUITE_RUN}")),
            "{}",
            run.stderr
        );
        assert_eq!(
            run.stderr.contains("no comparison base"),
            remote == ZERO,
            "{}",
            run.stderr
        );
    }
    fx.git(&["rm", "-q", "--", SUITE_CASES]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let removed = fx.git(&["rev-parse", "HEAD"]);
    fx.clear();
    let run = fx.push(&[(&removed, &tip)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), [SUITE_RUN]);
    assert_eq!(fx.targets(), [target.as_str()]);
    assert!(
        run.stderr
            .contains("blocks case-removed:crates/kestrike-tools/tests/suite_with_selection"),
        "{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains(&format!("failed: {SUITE_RUN}")),
        "{}",
        run.stderr
    );
}

/// The root of the TLC runner's library module, whose presence at a tip says the tip holds its cases.
#[cfg(target_os = "linux")]
const TLA_CHECK_CASES: &str = "crates/kestrike-tools/src/tla_check/mod.rs";

/// The line the stand-in `cargo` logs for the row of the TLC runner library's cases.
#[cfg(target_os = "linux")]
const TLA_CHECK_RUN: &str = "cargo test --locked --package kestrike-tools --lib --test tools -- tla_check:: judge_tlc:: verify_tlc::";

#[cfg(target_os = "linux")]
#[test]
fn only_the_judges_change_capture_when_cargo_rows_share_their_build() {
    let mut fx = Fixture::new();
    fx.set("CARGO_PROFILE_DEV_OPT_LEVEL", "0");
    fx.set("CARGO_PROFILE_DEV_DEBUG", "full");
    fx.set("CARGO_TERM_QUIET", "true");
    fx.set("RUST_TEST_NOCAPTURE", "1");
    contract(&fx);
    let base = fx.commit(&[(SUITE_CASES, ""), (TLA_CHECK_CASES, "")]);
    let tip = fx.commit(&[
        (CONTROLS, "changed\n"),
        (SUITE_CASES, "changed\n"),
        ("tla/Lifecycle.cfg", "changed\n"),
    ]);
    let run = fx.push(&[(&tip, &base)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        cargo_runs(&fx),
        [JUDGES_RUN, JUDGES_RUN, SUITE_RUN, TLA_CHECK_RUN]
    );
    let targets = fx.targets();
    assert_eq!(targets[0], targets[2]);
    assert_eq!(targets[0], targets[3]);
    assert_ne!(targets[0], targets[1]);
    assert_eq!(
        fx.lines(".profile"),
        [
            "1 line-tables-only false unset",
            "1 line-tables-only false unset",
            "1 line-tables-only true 1",
            "1 line-tables-only true 1",
        ]
    );
    fx.clear();
    let next = fx.commit(&[("tla/Lifecycle.cfg", "another\n")]);
    let run = fx.push(&[(&next, &tip)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
    assert_eq!(fx.lines(".profile"), ["0 full true 1"]);
}

#[cfg(target_os = "linux")]
fn ended(stderr: &str, tip: &str) -> usize {
    let line = format!("pre-push: {}: {TLA_CHECK_RUN}: N s\n", &tip[..12]);
    masked(stderr).matches(&line).count()
}

#[cfg(target_os = "linux")]
#[test]
fn a_runner_script_push_runs_the_library_s_cases_and_their_failure_names_the_recording() {
    let fx = Fixture::new();
    let script = "tla/Lifecycle.cfg";
    let target = fs::canonicalize(&fx.top)
        .expect("the checkout's top resolves")
        .join("target/tools")
        .to_string_lossy()
        .into_owned();
    let head = fx.commit(&[(script, "# a\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert_eq!(cargo_runs(&fx), Vec::<String>::new());
    fx.clear();
    let document = "crates/kestrike-tools/src/tla_check/case_recorded.json";
    let lacking = fx.commit(&[(document, "{}\n")]);
    let run = fx.push(&[(&lacking, &head)]);
    assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
    assert!(
        !run.stderr.contains(&format!("failed: {TLA_CHECK_RUN}")),
        "{}",
        run.stderr
    );
    let held = fx.commit(&[(TLA_CHECK_CASES, "")]);
    let tip = fx.commit(&[(script, "# b\n")]);
    fx.git(&["checkout", "-q", "--detach", &head]);
    let advice =
        "check the TLC registry, model inputs and recorded answers against the runner and judge";
    for (remote, selected) in [
        (held.as_str(), "selected by tla/Lifecycle.cfg"),
        (ZERO, "selected with no comparison base"),
    ] {
        fx.clear();
        if remote == ZERO {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            tracks_an_unrelated_root(|args| fx.git(args));
        }
        let run = fx.push_with(&[(&tip, remote)], &[("cargo", 1)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
        assert_eq!(fx.targets(), [target.as_str()]);
        let last = run.stderr.lines().last().unwrap_or_default();
        let failed = format!(
            "pre-push: failed: {TLA_CHECK_RUN}: {selected}; its output holds no test summary: {advice}"
        );
        assert_eq!(last, failed, "{}", run.stderr);
        assert_eq!(ended(&run.stderr, &tip), 1, "{}", run.stderr);
        assert_eq!(
            run.stderr.contains("no comparison base"),
            remote == ZERO,
            "{}",
            run.stderr
        );
    }
    fx.clear();
    let run = fx.push(&[(&tip, &held)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
    assert!(!run.stderr.contains("failed:"), "{}", run.stderr);
    assert_eq!(ended(&run.stderr, &tip), 1, "{}", run.stderr);
    fx.git(&["checkout", "-q", "--detach", &tip]);
    let mut parent = tip;
    for input in [
        "tla/Device.cfg",
        "tla/Device.tla",
        "tla/DeviceMC.tla",
        "tla/Identity.cfg",
        "tla/Identity.tla",
        "tla/IdentityMC.tla",
        "tla/Lifecycle.cfg",
        "tla/Lifecycle.tla",
        "tla/LifecycleMC.tla",
        "tla/Recovery.cfg",
        "tla/Recovery.tla",
        "tla/RecoveryMC.tla",
        "verification/tlc/expected.json",
    ] {
        fx.clear();
        let changed = fx.commit(&[(input, "{}\n")]);
        let run = fx.push(&[(&changed, &parent)]);
        assert_eq!(run.code, Some(0), "{input}: {}", run.stderr);
        assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN], "{input}");
        parent = changed;
    }
    fx.clear();
    fx.git(&["checkout", "-q", "--detach", &head]);
    let model = fx.commit(&[("tla/Lifecycle.tla", "{}\n")]);
    let run = fx.push(&[(&model, &head)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), Vec::<String>::new());
}

#[cfg(target_os = "linux")]
#[test]
fn a_refused_row_counts_each_selecting_path_once_across_two_bases() {
    let fx = Fixture::new();
    let first = fx.commit(&[
        (TLA_CHECK_CASES, ""),
        ("tla/Device.cfg", "a\n"),
        ("tla/Lifecycle.cfg", "a\n"),
    ]);
    let second = fx.commit(&[("tla/Device.cfg", "b\n")]);
    let tip = fx.commit(&[("tla/Lifecycle.cfg", "b\n")]);
    for (bases, first_path) in [
        ([&first, &second], "tla/Device.cfg"),
        ([&second, &first], "tla/Lifecycle.cfg"),
    ] {
        fx.clear();
        let pairs = bases.map(|base| (tip.as_str(), base.as_str()));
        let run = fx.push_with(&pairs, &[("cargo", 1)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
        let failed = format!(
            "{TLA_CHECK_RUN}: selected by {first_path} and 1 more; its output holds no test summary: check the TLC registry, model inputs and recorded answers against the runner and judge"
        );
        assert_eq!(run.failures(), [failed], "{}", run.stderr);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_cargo_row_s_report_reaches_standard_output_and_its_refusal_names_the_failed_cases() {
    let fx = Fixture::new();
    let held = fx.commit(&[(TLA_CHECK_CASES, ""), ("tla/Lifecycle.cfg", "a\n")]);
    fx.commit(&[("tla/Lifecycle.cfg", "b\n")]);
    let report = |failed: &[&str]| {
        let lines: String = failed
            .iter()
            .map(|name| format!("test {name} ... FAILED\n"))
            .collect();
        let count = failed.len();
        format!(
            "\nrunning {} tests\ntest tla_check::passes ... ok\n{lines}\ntest result: FAILED. 1 passed; {count} failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.02s\n\n",
            count + 1
        )
    };
    let two = report(&["tla_check::a", "judge_tlc::b"]);
    let five = report(&["a", "b", "c", "d", "e"]);
    let passed = "running 1 test\ntest tla_check::passes ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.02s\n";
    let cut = "running 2 tests\ntest tla_check::passes ... ok\n";
    for (output, code, cases) in [
        (
            two.as_str(),
            101,
            Some("failed: tla_check::a, judge_tlc::b"),
        ),
        (five.as_str(), 101, Some("failed: a, b, c and 2 more")),
        (cut, 101, Some("its output holds no test summary")),
        (passed, 101, Some("its output names no failed case")),
        (passed, 0, None),
    ] {
        let tip = fx.commit(&[("row-output", output), ("mark", cases.unwrap_or("passes"))]);
        fx.clear();
        let run = fx.push_with(&[(&tip, &held)], &[("cargo", code)]);
        assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
        assert_eq!(run.stdout, output, "{}", run.stderr);
        let failed: Vec<String> = cases
            .iter()
            .map(|cases| {
                format!(
                    "{TLA_CHECK_RUN}: selected by tla/Lifecycle.cfg; {cases}: check the TLC registry, model inputs and recorded answers against the runner and judge"
                )
            })
            .collect();
        assert_eq!(run.failures(), failed, "{}", run.stderr);
        assert_eq!(run.code, Some(i32::from(cases.is_some())), "{}", run.stderr);
    }
}

/// The paired rows capture into `.pre-push-output` of their worktree. The TLC row runs at a tip
/// whose tree holds that name, and its own exit decides the push.
#[cfg(target_os = "linux")]
#[test]
fn a_plain_cargo_row_runs_at_a_tip_that_tracks_the_paired_rows_capture_name() {
    let fx = Fixture::new();
    let held = fx.commit(&[(TLA_CHECK_CASES, ""), ("tla/Lifecycle.cfg", "a\n")]);
    let output = "running 1 test\ntest tla_check::passes ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.02s\n";
    let tracked = fx.commit(&[
        ("tla/Lifecycle.cfg", "b\n"),
        (".pre-push-output", "the tip's own file\n"),
        ("row-output", output),
    ]);
    for code in [0, 101] {
        fx.clear();
        let run = fx.push_with(&[(&tracked, &held)], &[("cargo", code)]);
        assert_eq!(run.code, Some(i32::from(code != 0)), "{}", run.stderr);
        assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
        assert_eq!(run.stdout, output, "{}", run.stderr);
        assert_eq!(
            run.failures().len(),
            usize::from(code != 0),
            "{}",
            run.stderr
        );
        assert_eq!(ended(&run.stderr, &tracked), 1, "{}", run.stderr);
    }
}

/// Each check inherits the tool's soft file size limit of `ROOM` bytes. The TLC row prints more
/// than that and exits 0: the push passes and standard output holds every byte.
#[cfg(target_os = "linux")]
#[test]
fn a_plain_cargo_row_that_prints_past_the_soft_file_size_limit_passes() {
    let fx = Fixture::new();
    let held = fx.commit(&[(TLA_CHECK_CASES, ""), ("tla/Lifecycle.cfg", "a\n")]);
    let line = "test tla_check::passes ... ok\n";
    let limit = usize::try_from(ROOM).expect("the limit fits usize");
    let part = line.repeat(limit / 2 / line.len() + 1);
    let tip = fx.commit(&[("tla/Lifecycle.cfg", "b\n"), ("row-output", &part)]);
    let mut command = fx.tool();
    command.env("STUB_PRINTS", "2");
    started(&mut command, libc::SIG_DFL, Some(ROOM));
    let input = Fixture::input(&[(&tip, &held)]);
    let run = finished(spawn_with_input(&mut command, input));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
    assert!(part.len() < limit && 2 * part.len() > limit);
    assert!(run.stdout == part.repeat(2), "{} bytes", run.stdout.len());
    assert_eq!(run.failures(), Vec::<&str>::new(), "{}", run.stderr);
}

#[cfg(target_os = "linux")]
#[test]
fn a_plain_cargo_row_s_part_of_carriage_returns_is_read_within_a_memory_bound() {
    use std::os::unix::process::CommandExt;

    const LINES: usize = 1 << 25;
    let fx = Fixture::new();
    let held = fx.commit(&[(TLA_CHECK_CASES, ""), ("tla/Lifecycle.cfg", "a\n")]);
    let owned = LINES * std::mem::size_of::<Vec<u8>>();
    let bound = libc::rlim_t::try_from(owned).expect("the bound fits the limit's type");
    let mut inherited = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `inherited` is writable for one `rlimit`, which `getrlimit` fills.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_AS, &mut inherited) },
        0
    );
    let limit = libc::rlimit {
        rlim_cur: inherited.rlim_cur.min(bound),
        rlim_max: inherited.rlim_max,
    };
    let failed = format!(
        "{TLA_CHECK_RUN}: selected by tla/Lifecycle.cfg; failed: tla_check::fails: check the TLC registry, model inputs and recorded answers against the runner and judge"
    );
    for (first, code, failures) in [
        ("", 0, vec![]),
        (
            "test tla_check::fails ... FAILED",
            101,
            vec![failed.as_str()],
        ),
    ] {
        fx.clear();
        let part = format!("{first}{}\n", "\r".repeat(LINES));
        let tip = fx.commit(&[("tla/Lifecycle.cfg", "b\n"), ("row-output", &part)]);
        let mut command = fx.tool();
        command.env("STUB_CARGO", code.to_string());
        // SAFETY: The closure runs in the child before `execve`, so it relies on the target libc's
        // `setrlimit` implementation being async-signal-safe. The error path reads `errno` into a
        // value that needs no allocation.
        unsafe {
            command.pre_exec(move || {
                if libc::setrlimit(libc::RLIMIT_AS, &limit) == 0 {
                    Ok(())
                } else {
                    Err(std::io::Error::last_os_error())
                }
            });
        }
        let input = Fixture::input(&[(&tip, &held)]);
        let run = finished(spawn_with_input(&mut command, input));
        assert_eq!(run.code, Some(i32::from(code != 0)), "{}", run.stderr);
        assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
        assert!(run.stdout == part, "{} bytes", run.stdout.len());
        assert_eq!(run.failures(), failures, "{}", run.stderr);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_plain_cargo_row_s_output_to_a_standard_output_opened_for_reading_exits_120() {
    use std::io::Write;
    use std::process::Stdio;

    let fx = Fixture::new();
    let held = fx.commit(&[(TLA_CHECK_CASES, ""), ("tla/Lifecycle.cfg", "a\n")]);
    let passed = "running 1 test\ntest tla_check::passes ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.02s\n";
    let tip = fx.commit(&[("tla/Lifecycle.cfg", "b\n"), ("row-output", passed)]);
    let mut child = fx
        .tool()
        .stdin(Stdio::piped())
        .stdout(fs::File::open("/dev/null").expect("the null device opens for reading"))
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tool starts");
    child
        .stdin
        .take()
        .expect("standard input is piped")
        .write_all(Fixture::input(&[(&tip, &held)]).as_bytes())
        .expect("the ref lines are written");
    let run = finished(child.into());
    assert_eq!(run.code, Some(120), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), [TLA_CHECK_RUN]);
    assert_eq!(run.failures(), Vec::<&str>::new(), "{}", run.stderr);
    assert_eq!(ended(&run.stderr, &tip), 0, "{}", run.stderr);
}

/// `root_reads` pushes `tip` over `base` and checks the exit status against `code`. It returns the
/// number of built-in Git trace lines that contain `root` and the lines the stand-in
/// `cargo` logged. The trace holds the tool's other Git commands, which the helper asserts.
#[cfg(target_os = "linux")]
fn root_reads(
    fx: &mut Fixture,
    root: &str,
    tip: &str,
    base: &str,
    code: i32,
) -> (usize, Vec<String>) {
    let trace = fx.temp.join("trace.log");
    let _ = fs::remove_file(&trace);
    fx.clear();
    fx.set("GIT_TRACE", trace.clone());
    let run = fx.push(&[(tip, base)]);
    assert_eq!(run.code, Some(code), "{}", run.stderr);
    fx.unset("GIT_TRACE");
    let text = fs::read_to_string(&trace).expect("the trace reads");
    let lookups: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("trace: built-in: git "))
        .collect();
    assert!(
        !lookups.is_empty(),
        "the trace records the tool's other lookups"
    );
    let reads = lookups.iter().filter(|line| line.contains(root)).count();
    (reads, cargo_runs(fx))
}

#[cfg(target_os = "linux")]
#[test]
fn a_push_asks_git_for_the_library_s_root_only_where_a_file_its_cases_read_changed_alone() {
    let mut fx = Fixture::new();
    let held = fx.commit(&[(TLA_CHECK_CASES, ""), ("tla/Lifecycle.cfg", "a\n")]);
    let script = fx.commit(&[("tla/Lifecycle.cfg", "b\n")]);
    assert_eq!(
        root_reads(&mut fx, TLA_CHECK_CASES, &script, &held, 0),
        (1, vec![TLA_CHECK_RUN.to_owned()])
    );
    let unrelated = fx.commit(&[("docs/notes.md", "n\n")]);
    assert_eq!(
        root_reads(&mut fx, TLA_CHECK_CASES, &unrelated, &script, 0),
        (0, Vec::new())
    );
    let both = fx.commit(&[
        ("tla/Lifecycle.cfg", "c\n"),
        (
            "crates/kestrike-tools/src/tla_check/case_recorded.json",
            "{}\n",
        ),
    ]);
    assert_eq!(
        root_reads(&mut fx, TLA_CHECK_CASES, &both, &unrelated, 1),
        (0, vec![TLA_CHECK_RUN.to_owned()])
    );
}

#[cfg(target_os = "linux")]
const CELL_STARTS_CASES: &str = "crates/kestrike-tools/tests/cell_start_scan/mod.rs";

#[cfg(target_os = "linux")]
const CELL_STARTS_RUN: &str =
    "cargo test --locked --package kestrike-tools --test tools -- cell_start_scan::";

#[cfg(target_os = "linux")]
#[test]
fn a_cell_source_push_runs_the_cell_start_scan_s_cases_and_their_failure_blocks() {
    let fx = Fixture::new();
    let input = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/tools.rs";
    let target = fs::canonicalize(&fx.top)
        .expect("the checkout's top resolves")
        .join("target/tools")
        .to_string_lossy()
        .into_owned();
    let head = fx.commit(&[(input, "fn ran() {}\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert_eq!(cargo_runs(&fx), Vec::<String>::new());
    let held = fx.commit(&[(CELL_STARTS_CASES, "")]);
    let tip = fx.commit(&[(input, "fn ran() {}\n\n")]);
    for remote in [held.as_str(), ZERO] {
        fx.clear();
        if remote == ZERO {
            fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
            tracks_an_unrelated_root(|args| fx.git(args));
        }
        let run = fx.push_with(&[(&tip, remote)], &[("cargo", 1)]);
        assert_eq!(run.code, Some(1), "{}", run.stderr);
        assert_eq!(cargo_runs(&fx), [CELL_STARTS_RUN]);
        assert_eq!(fx.targets(), [target.as_str()]);
        assert!(
            run.stderr.contains(&format!("failed: {CELL_STARTS_RUN}")),
            "{}",
            run.stderr
        );
        assert_eq!(
            run.stderr.contains("no comparison base"),
            remote == ZERO,
            "{}",
            run.stderr
        );
    }
    fx.git(&["rm", "-q", "--", CELL_STARTS_CASES]);
    fx.git(&["commit", "-q", "-m", "remove"]);
    let removed = fx.git(&["rev-parse", "HEAD"]);
    fx.clear();
    let run = fx.push(&[(&removed, &tip)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), [CELL_STARTS_RUN]);
    assert_eq!(fx.targets(), [target.as_str()]);
    assert!(
        run.stderr
            .contains("blocks case-removed:crates/kestrike-tools/tests/cell_start_scan"),
        "{}",
        run.stderr
    );
    assert!(
        !run.stderr.contains(&format!("failed: {CELL_STARTS_RUN}")),
        "{}",
        run.stderr
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_push_with_no_base_runs_no_cell_start_scan_at_a_tip_that_lacks_its_cases() {
    let fx = Fixture::new();
    let input = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/tools.rs";
    let head = fx.commit(&[(input, "fn ran() {}\n")]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    let run = fx.push(&[(&head, ZERO)]);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(run.stderr.contains("no comparison base"), "{}", run.stderr);
    assert_eq!(cargo_runs(&fx), Vec::<String>::new());
}

#[cfg(target_os = "linux")]
#[test]
fn a_push_asks_git_for_the_cell_start_scan_s_cases_only_where_a_source_they_read_changed_alone() {
    let mut fx = Fixture::new();
    let input = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/tools.rs";
    let held = fx.commit(&[(CELL_STARTS_CASES, ""), (input, "fn a() {}\n")]);
    let source = fx.commit(&[(input, "fn b() {}\n")]);
    assert_eq!(
        root_reads(&mut fx, CELL_STARTS_CASES, &source, &held, 0),
        (1, vec![CELL_STARTS_RUN.to_owned()])
    );
    let unrelated = fx.commit(&[("docs/notes.md", "n\n")]);
    assert_eq!(
        root_reads(&mut fx, CELL_STARTS_CASES, &unrelated, &source, 0),
        (0, Vec::new())
    );
    let both = fx.commit(&[
        (input, "fn c() {}\n"),
        (
            "crates/kestrike-tools/tests/cell_start_scan/notes.md",
            "n\n",
        ),
    ]);
    assert_eq!(
        root_reads(&mut fx, CELL_STARTS_CASES, &both, &unrelated, 0),
        (0, vec![CELL_STARTS_RUN.to_owned()])
    );
}

/// The module of the host stop controller's cases, whose presence at a tip says the tip holds them.
#[cfg(target_os = "linux")]
pub const HOST_STOP_CASES: &str = "crates/kestrike-tools/tests/host_stop_controller/mod.rs";

/// The line the stand-in `cargo` logs for the host stop controller's row.
#[cfg(target_os = "linux")]
pub const HOST_STOP_RUN: &str = "cargo test --locked --package kestrike-tools --test tools -- host_stop:: host_stop_checks:: host_stop_controller:: host_stop_support::";

/// The words the stand-in `cargo` gets for the host stop controller's row, one argument each.
#[cfg(target_os = "linux")]
const HOST_STOP_ARGS: [&str; 11] = [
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
];

/// A push that changes no input of the host stop controller's cases asks Git nothing about them, though the
/// trace records the tool's other lookups; the control, a push that changes a fixture they read, asks
/// Git for their module and runs them.
#[cfg(target_os = "linux")]
#[test]
fn an_unrelated_push_asks_git_nothing_about_the_host_stop_self_test() {
    let mut fx = Fixture::new();
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    let head = fx.commit(&[("docs/notes.md", "n\n")]);
    let trace = fx.temp.join("trace.log");
    fx.set("GIT_TRACE", trace.clone());
    assert_eq!(fx.push(&[(&head, &held)]).code, Some(0));
    fx.unset("GIT_TRACE");
    let text = fs::read_to_string(&trace).expect("the trace reads");
    let lookups: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("trace: built-in: git "))
        .collect();
    assert!(
        !lookups.is_empty(),
        "the trace records the tool's other lookups"
    );
    assert!(
        !lookups.iter().any(|line| line.contains(HOST_STOP_CASES)),
        "{lookups:?}"
    );
    assert!(!fx.ran().iter().any(|line| line.starts_with("cargo")));
    let fixture = fx.commit(&[("scripts/host-stop-fixtures/operator.json", "{}\n")]);
    fx.set("GIT_TRACE", trace.clone());
    let _ = fs::remove_file(&trace);
    assert_eq!(fx.push(&[(&fixture, &head)]).code, Some(0));
    fx.unset("GIT_TRACE");
    let text = fs::read_to_string(&trace).expect("the trace reads");
    assert!(
        text.lines()
            .any(|line| line.contains("ls-tree") && line.contains(HOST_STOP_CASES)),
        "a push that changes a file the cases read asks Git for the cases' module: {text}"
    );
    assert!(fx.ran().iter().any(|line| line.starts_with("cargo")));
}

/// The host stop controller's cases run for a fixture they read only at a tip that holds them, with a base
/// or with none, in the launcher's target directory under the checkout's top, and their failure fails the
/// push. A tip that holds another file of the cases' directory and not their root file runs nothing for the
/// row; that file enters in the commit that is its pair's base, outside the pair's changed paths, since a
/// change under the cases' directory runs the row at any tip. A change to the Rust module runs the row at
/// a tip that lacks the cases, where its filter matches no case, and the weakened-test scan blocks the
/// removal.
#[cfg(target_os = "linux")]
#[test]
fn the_hook_runs_the_host_stop_self_test_only_at_a_tip_that_holds_it() {
    let fx = Fixture::new();
    let fixture = "scripts/host-stop-fixtures/operator.json";
    let target = fs::canonicalize(&fx.top)
        .expect("the checkout's top resolves")
        .join("target/tools")
        .to_string_lossy()
        .into_owned();
    let head = fx.commit(&[(fixture, "{}\n")]);
    assert_eq!(fx.push(&[(&head, &fx.base)]).code, Some(0));
    assert!(!fx.ran().iter().any(|line| line.starts_with("cargo")));
    let sibling = fx.commit(&[(
        "crates/kestrike-tools/tests/host_stop_controller/started.rs",
        "",
    )]);
    let head = fx.commit(&[(fixture, "{\"y\": 1}\n")]);
    assert_eq!(fx.push(&[(&head, &sibling)]).code, Some(0));
    assert_eq!(fx.ran(), Vec::<String>::new());
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    fx.clear();
    let head = fx.commit(&[(fixture, "{\"x\": 1}\n")]);
    assert_eq!(fx.push(&[(&head, &held)]).code, Some(0));
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    assert_eq!(fx.targets(), [target.as_str()]);
    assert_eq!(fx.builds(), [format!("{target} 0 checkout")]);
    let mut words = vec![HOST_STOP_ARGS.len().to_string()];
    words.extend(HOST_STOP_ARGS.iter().map(|word| (*word).to_owned()));
    assert_eq!(fx.cargo_args(), words);
    let own = fs::canonicalize(fx.top.join("target/pre-push.d"))
        .expect("the tool's directory under the checkout resolves");
    let dirs = fx.cargo_dirs();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    let dir = Path::new(&dirs[0]);
    assert_eq!(dir.parent(), Some(own.as_path()), "{dirs:?}");
    assert!(
        dir.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("kestrike-pre-push-")),
        "{dirs:?}"
    );
    fx.clear();
    let run = fx.push_with(&[(&head, &held)], &[("cargo", 1)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains(&format!("failed: {HOST_STOP_RUN}")),
        "{}",
        run.stderr
    );
    fx.git(&["rm", "-q", "--", HOST_STOP_CASES]);
    let lacking = fx.commit(&[("crates/kestrike-tools/src/host_stop/launch.rs", "l\n")]);
    fx.clear();
    let run = fx.push(&[(&lacking, &head)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr
            .contains("blocks case-removed:crates/kestrike-tools/tests/host_stop_controller"),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains(&format!("failed: {HOST_STOP_RUN}")));
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    fx.clear();
    assert_eq!(fx.push(&[(&head, ZERO)]).code, Some(0));
    assert!(
        fx.ran().iter().any(|line| line == HOST_STOP_RUN),
        "{:?}",
        fx.ran()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_failing_contract_check_or_judges_test_fails_the_push() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let head = fx.commit(&[(JUDGES, "edited\n"), ("chaos/READINESS.md", "r\n\n")]);
    let run = fx.push_with(
        &[(&head, &base)],
        &[("chaos-validate-contract", 1), ("cargo", 1)],
    );
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(fx.ran(), [CONTRACT_CHECK, JUDGES_RUN]);
    let listed: Vec<usize> = [
        "bash scripts/tool.sh chaos-validate-contract",
        "cargo test --locked --package kestrike-tools --lib -- chaos_",
    ]
    .iter()
    .map(|failed| {
        run.stderr
            .find(&format!("failed: {failed}"))
            .unwrap_or_else(|| panic!("{failed} is listed: {}", run.stderr))
    })
    .collect();
    assert!(listed[0] < listed[1], "{}", run.stderr);
}

/// Without `origin/main`, each tip runs every check and the contract check and judges' test it holds.
/// The receipt admission of each tip is one of those checks, and the tool's image refuses the
/// fixture's tree, so the admissions are the push's failures. The image reconciles each tip once.
#[cfg(target_os = "linux")]
#[test]
fn a_new_branch_without_origin_main_runs_the_contract_checks_its_tip_holds() {
    let fx = Fixture::admitting();
    let base = contract(&fx);
    let mut tips = vec![base.clone()];
    let mut expected = vec![CONTRACT_CHECK.to_owned(), JUDGES_RUN.to_owned()];
    for (removed, checks) in [
        (JUDGES, [CONTRACT_CHECK]),
        ("chaos/ledger.json", [JUDGES_RUN]),
    ] {
        fx.git(&["checkout", "-q", "--detach", &base]);
        fx.git(&["rm", "-q", "--", removed]);
        fx.git(&["commit", "-q", "-m", "remove"]);
        tips.push(fx.git(&["rev-parse", "HEAD"]));
        expected.extend(checks.iter().map(|line| (*line).to_owned()));
    }
    fx.git(&["update-ref", "-d", "refs/remotes/origin/main"]);
    tracks_an_unrelated_root(|args| fx.git(args));
    let run = fx.push(&[(&tips[0], ZERO), (&tips[1], ZERO), (&tips[2], ZERO)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    run.admitted(&[ADMIT; 3]);
    assert_eq!(
        run.failures()
            .iter()
            .filter(|line| line.ends_with("merge base unavailable"))
            .count(),
        expected.len(),
        "{}",
        run.stderr
    );
    assert_eq!(run.failures().len(), 3 + expected.len());
    assert_eq!(fx.ran(), expected);
    for tip in &tips {
        let line = super::push::reconcile_line(tip);
        assert_eq!(
            run.stderr.matches(&line).count(),
            1,
            "{tip}: {}",
            run.stderr
        );
    }
}

/// The host stop controller's row runs with a sticky, world-writable `TMPDIR` because the row's worktree is under the checkout.
/// A checkout below such a directory fails the row before `cargo` starts, and the failure names the directory.
#[cfg(target_os = "linux")]
#[test]
fn the_host_stop_row_runs_with_a_shared_tmpdir_and_fails_in_a_checkout_below_a_shared_directory() {
    let mut fx = Fixture::new();
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    let head = fx.commit(&[("scripts/host-stop-fixtures/operator.json", "{}\n")]);
    assert_eq!(fx.push(&[(&head, &held)]).code, Some(0));
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    fx.clear();
    let shared = fx.temp.join("shared");
    directory(&shared, 0o700);
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o1777))
        .expect("the shared directory's mode is set");
    fx.set("TMPDIR", shared.clone());
    assert_eq!(fx.push(&[(&head, &held)]).code, Some(0));
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    fx.clear();
    fx.top = shared.join("top");
    directory(&fx.top, 0o700);
    let run = fx.push(&[(&head, &held)]);
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.contains(&format!(
            "failed: {HOST_STOP_RUN}: another user owns or can write {}, and so can configure Cargo \
             or rustup in the tip's worktree or replace its build; clear the group and other write \
             bits of each named path that you own, or push from a checkout below directories that \
             only you can write\n",
            fs::canonicalize(&shared)
                .expect("the shared directory resolves")
                .display()
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    assert_eq!(fx.worktrees(), 1);
}

/// A tool that refuses before it reads its standard input closes that pipe. Ref lines longer than the
/// pipe holds then end the fixture's write in `BrokenPipe`, and the run still reports the refusal's exit
/// code and its line.
#[test]
fn a_refusal_ahead_of_standard_input_is_reported_whatever_the_ref_lines_hold() {
    let fx = Fixture::new();
    let input = "refs/heads/x\n".repeat(1 << 18);
    let mut command = fx.command(super::push::BINARY);
    command.arg("").args(["pre-push-checks", "origin", "url"]);
    let run = super::push::finished(super::push::spawn_with_input(&mut command, &input));
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr
            .starts_with("pre-push-checks: the checkout's top : "),
        "{}",
        run.stderr
    );
}

/// A tip that tracks its own `Cargo.lock` keeps it for the host stop controller's row, where a tip without
/// one gets the checkout's.
#[cfg(target_os = "linux")]
#[test]
fn a_tip_that_tracks_a_lock_keeps_it_for_the_host_stop_row() {
    let fx = Fixture::new();
    let held = fx.commit(&[(HOST_STOP_CASES, ""), ("Cargo.lock", "# own\n")]);
    let head = fx.commit(&[("scripts/host-stop-fixtures/operator.json", "{}\n")]);
    assert_eq!(fx.push(&[(&head, &held)]).code, Some(0));
    assert_eq!(fx.ran(), [HOST_STOP_RUN]);
    let builds = fx.builds();
    assert_eq!(builds.len(), 1, "{builds:?}");
    assert!(builds[0].ends_with(" 0 own"), "{builds:?}");
}

/// A relative checkout top is made absolute against the tool's working directory before the row names
/// its target directory; an empty top, which cannot be made absolute, exits 2 before any check.
#[cfg(target_os = "linux")]
#[test]
fn the_checkout_top_is_made_absolute_and_an_empty_one_is_refused() {
    let fx = Fixture::new();
    let held = fx.commit(&[(HOST_STOP_CASES, "")]);
    let head = fx.commit(&[("scripts/host-stop-fixtures/operator.json", "{}\n")]);
    let repo = fs::canonicalize(&fx.repo).expect("the repository resolves");
    let top = fs::canonicalize(&fx.top).expect("the checkout's top resolves");
    let ups = repo.components().count() - 1;
    let mut relative = PathBuf::new();
    for _ in 0..ups {
        relative.push("..");
    }
    relative.push(top.strip_prefix("/").expect("the top is absolute"));
    let input = format!("refs/heads/x {head} refs/heads/x {held}\n");
    let mut command = fx.command(super::push::BINARY);
    command
        .arg(&relative)
        .args(["pre-push-checks", "origin", "url"]);
    let run = super::push::finished(super::push::spawn_with_input(&mut command, &input));
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    let target =
        fs::canonicalize(fx.top.join("target/tools")).expect("the build directory resolves");
    let target = target.to_string_lossy().into_owned();
    assert_eq!(fx.targets(), [target.as_str()]);
    assert_eq!(fx.builds(), [format!("{target} 0 checkout")]);
    fx.clear();
    let lock = fx.top.join("target/tools/pre-push.lock");
    fs::remove_file(&lock).expect("the lock file is removed");
    directory(&lock, 0o700);
    let mut command = fx.command(super::push::BINARY);
    command
        .arg(&relative)
        .args(["pre-push-checks", "origin", "url"]);
    let run = super::push::finished(super::push::spawn_with_input(&mut command, &input));
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert!(
        run.stderr.ends_with(&format!(
            "pre-push: failed: {HOST_STOP_RUN}: the lock {} is no regular file\n",
            repo.join(&relative)
                .join("target/tools/pre-push.lock")
                .display()
        )),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
    fs::remove_dir(&lock).expect("the directory is removed");
    fx.clear();
    let mut command = fx.command(super::push::BINARY);
    command.arg("").args(["pre-push-checks", "origin", "url"]);
    let run = super::push::finished(super::push::spawn_with_input(&mut command, &input));
    assert_eq!(run.code, Some(2), "{}", run.stderr);
    assert!(
        run.stderr
            .starts_with("pre-push-checks: the checkout's top : "),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), Vec::<String>::new());
}

#[cfg(target_os = "linux")]
#[test]
fn the_replay_row_runs_the_image_the_hook_runs_after_a_build_replaced_its_file() {
    let mut fx = Fixture::new();
    let base = contract(&fx);
    let head = fx.commit(&[
        ("chaos/runs/run/run.json", "{}\n"),
        (
            "scripts/tool.sh",
            "if [ \"$1\" = chaos-validate-contract ]; then /bin/mv \"$REPLACEMENT\" \"$IMAGE\"; fi\nexit 0\n",
        ),
    ]);
    let place = fx.temp.join("image");
    fs::create_dir(&place).expect("the image's directory is made");
    let (image, replacement) = (place.join("kestrike-tools"), place.join("replacement"));
    let copied = std::process::Command::new("/bin/cp")
        .arg(super::push::BINARY)
        .arg(&image)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("cp starts");
    assert!(copied.success(), "the image is copied: {copied}");
    super::push::executable(
        &replacement,
        "#!/bin/sh\nprintf 'the replacement ran\\n'\nexit 97\n",
    );
    fx.set("REPLACEMENT", replacement.clone());
    fx.set("IMAGE", image.clone());
    let mut command = fx.command(&image);
    command
        .arg(&fx.top)
        .args(["pre-push-checks", "origin", "url"]);
    let input = Fixture::input(&[(&head, &base)]);
    let run = super::push::finished(super::push::spawn_with_input(&mut command, &input));
    assert_eq!(run.code, Some(1), "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "chaos-receipt-replay: chaos/runs/run/run.json has system_build None, not 64 lowercase \
         hexadecimal digits\n"
    );
    let contract = run
        .stderr
        .find("bash scripts/tool.sh chaos-validate-contract")
        .expect("the contract check's start line");
    let replay = run
        .stderr
        .find("bash scripts/tool.sh chaos-receipt-replay")
        .expect("the replay's start line");
    assert!(
        contract < replay,
        "the contract check, whose stand-in replaces the image's file, starts ahead of the replay: {}",
        run.stderr
    );
    assert!(!replacement.exists());
    let replaced = fx
        .command(&image)
        .output()
        .expect("the replaced file starts");
    assert_eq!(
        (replaced.status.code(), replaced.stdout.as_slice()),
        (Some(97), &b"the replacement ran\n"[..])
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_sigterm_to_the_hook_while_the_contract_check_s_child_runs_exits_143_and_leaves_no_child() {
    use crate::chaos_receipt_replay::{Judge, WAIT};
    let mut fx = Fixture::new();
    let base = contract(&fx);
    fx.set("MARK", fx.logged(".judge"));
    let head = fx.commit(&[
        ("chaos/wait.sh", WAIT),
        ("scripts/tool.sh", "/bin/sh chaos/wait.sh &\nwait\n"),
    ]);
    let judge;
    let tool = fx.start(&Fixture::input(&[(&head, &base)]));
    judge = Judge::published(&fx.logged(".judge"));
    let pid = judge.pid;
    let record = |of: libc::pid_t| {
        crate::process_support::Stat::read(of)
            .expect("the record reads")
            .expect("the process stands")
    };
    let group = record(pid).group;
    assert_ne!(group, pid, "the judge stays in the row's process group");
    assert_eq!(
        record(pid).parent,
        group,
        "the judge's parent is the row that leads the group"
    );
    assert_eq!(
        u32::try_from(record(group).parent).ok(),
        Some(tool.id()),
        "the row's parent is the hook"
    );
    super::push::signal(tool.id(), libc::SIGTERM);
    let run = super::push::finished(tool);
    assert_eq!(run.code, Some(143), "{}", run.stderr);
    assert!(
        super::push::group_ended(group),
        "the row's group {group} ends"
    );
    assert!(judge.reaped(), "the judge {pid} is gone");
}
