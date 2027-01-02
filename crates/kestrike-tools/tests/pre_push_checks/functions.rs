//! These self-test cases call the hook's functions directly.

use std::fs;
use std::path::Path;

use kestrike_tools::hook::{
    Check, Held, Members, account_number, checks_for, destination_refs, ignored_tests,
    record_values,
};
#[cfg(target_os = "linux")]
use kestrike_tools::readiness::OWNING;
use kestrike_tools::text::Text;

const CONTROLS: &str = "crates/campaign-supervisor/src/campaign/calibration/controls.rs";

/// `selected` is `checks_for` of one path with no Verus source, no links input and `held`.
fn selected(path: &str, held: Held) -> Vec<Check> {
    let none = Members::default();
    checks_for(&[path], Some(&none), Some(&none), false, false, held)
}

#[test]
fn each_shared_input_alone_selects_contract_and_judges() {
    let project = fs::read_to_string(super::push::top().join("chaos/project.yaml"))
        .expect("the project reads");
    let frozen =
        kestrike_tools::chaos_contract::yaml_list(&Text::from(project), "frozen_paths", None);
    let mut paths = std::collections::BTreeSet::new();
    for library in ["chaos_harness", "chaos_judges"] {
        for file in kestrike_tools::judges::files(library).expect("the build lists the inputs") {
            paths.insert(kestrike_tools::judges::below_top(file));
        }
    }
    for entry in &frozen {
        let path = entry.to_str().expect("a project path is UTF-8");
        paths.insert(path.trim_end_matches('/').to_owned());
        if path.ends_with('/') {
            paths.insert(format!("{path}coverage-fixture.rs"));
        }
    }
    paths.extend(
        [
            ".cargo/config",
            "chaos/ledger.json",
            "chaos/READINESS.md",
            "chaos/runs/example/run.json",
            "chaos/receipts/example/row.json",
            "chaos/tests/runs/example/run.json",
            "crates/kestrike-tools/tests/chaos_recorded/judges_limit_command_recorded.json",
            "crates/kestrike-tools/tests/chaos_contract_streams/recorded.json",
            CONTROLS,
            "crates/campaign-supervisor/src/campaign/seeds/required.rs",
            "crates/campaign-supervisor/src/campaign/seeds.rs",
            "crates/campaign-supervisor/src/protocol/summary.rs",
        ]
        .map(str::to_owned),
    );
    for entry in &paths {
        let path = entry.as_str();
        let changed =
            kestrike_tools::hook::validator_change(&[path], &frozen).expect("the build inventory");
        let none = Members::default();
        let checks = checks_for(
            &[path],
            Some(&none),
            Some(&none),
            false,
            changed,
            Held {
                replay: true,
                ..Held::default()
            },
        );
        assert!(
            checks.contains(&Check::Contract) && checks.contains(&Check::Judges),
            "{path}: {checks:?}"
        );
        assert_eq!(
            checks.contains(&Check::Replay),
            path.starts_with("chaos/"),
            "{path}"
        );
        println!("{path}: {checks:?}");
    }
}

fn argv(check: Check) -> Vec<&'static str> {
    check.row().argv.to_vec()
}

fn on_contract(path: &str, held: Held) -> Vec<Check> {
    let none = Members::default();
    let affected = kestrike_tools::hook::validator_change(&[path], &[]).expect("the build inputs");
    checks_for(&[path], Some(&none), Some(&none), false, affected, held)
}

/// The cases that read the checkout's own files through `top` read the checkout of the run, also where
/// another checkout built this executable: with the run's package directory in a checkout whose chaos
/// project freezes one path more, the case above takes that path in.
#[test]
fn a_case_reads_the_checkout_of_the_run() {
    const FROZEN: &str = "crates/planted/src/of_the_run.rs";
    let checkout = crate::paths::tests::Scratch::new("checkout-of-the-run");
    let package = checkout.0.join("crates/kestrike-tools");
    fs::create_dir_all(&package).expect("the package's directory is made");
    fs::create_dir(checkout.0.join("chaos")).expect("the project's directory is made");
    let project = format!("frozen_paths:\n  - {FROZEN}\n");
    fs::write(checkout.0.join("chaos/project.yaml"), project).expect("the project is written");
    let case = crate::case_id(
        module_path!(),
        "each_shared_input_alone_selects_contract_and_judges",
    );
    let run = std::process::Command::new(std::env::current_exe().expect("the test executable"))
        .args(["--exact", &case, "--nocapture"])
        .env("CARGO_MANIFEST_DIR", &package)
        .output()
        .expect("the test executable starts");
    let said = [run.stdout, run.stderr].concat();
    let said = String::from_utf8_lossy(&said);
    assert!(said.contains("1 passed"), "{said}");
    let selected = format!("{FROZEN}: ");
    assert!(
        said.lines().any(|line| line.starts_with(&selected)),
        "{FROZEN}: {said}"
    );
}

#[test]
fn each_contract_input_selects_its_checks() {
    let contract = vec![Check::Contract];
    let both = vec![Check::Contract, Check::Judges];
    let judges = "crates/kestrike-tools/src/chaos_judges/core/forms.rs";
    let judged = vec![Check::Links, Check::Contract, Check::Judges];
    for (path, expected) in [
        ("chaos/READINESS.md", &both),
        (judges, &judged),
        ("crates/kestrike-tools/src/chaos_judges", &judged),
        ("crates/kestrike-tools/src/chaos_harness/run.rs", &judged),
        ("crates/kestrike-tools/src/chaos_contract/run.rs", &judged),
        ("crates/kestrike-tools/src/chaos_contracts/run.rs", &judged),
        ("chaos/tests/runs/fixture/run.json", &both),
        ("chaos/receipts/run/row.json", &both),
        ("chaos/ledger.json", &both),
        ("chaos/project.yaml", &both),
        ("chaos/approval-policy.md", &both),
        ("chaos", &contract),
        ("chaos/ledger.json.old", &contract),
        ("chaos/project.yaml.example", &contract),
        ("chaos/READINESS.md.bak", &contract),
        ("chaos/survey.md", &contract),
        ("chaos/runs/run/run.json", &both),
        ("crates/plain.rs", &vec![]),
        (CONTROLS, &both),
        (
            &CONTROLS.replace("controls.rs", "controls_tests.rs"),
            &vec![],
        ),
    ] {
        assert_eq!(&on_contract(path, Held::default()), expected, "{path}");
    }
    let unheld = Held {
        judges: false,
        ..Held::default()
    };
    assert_eq!(on_contract(CONTROLS, unheld), [Check::Contract]);
    assert_eq!(
        argv(Check::Contract),
        [
            "bash",
            "scripts/tool.sh",
            "chaos-validate-contract",
            "chaos/ledger.json",
            "--root",
            ".",
            "--project",
            "chaos/project.yaml",
            "--receipts",
            "chaos/receipts",
            "--check-claim",
            "chaos/READINESS.md",
        ]
    );
}

#[test]
fn each_rust_source_beside_the_controls_runs_the_judges_test_of_a_tip_that_holds_it() {
    let crate_ = "crates/campaign-supervisor/src";
    let unheld = Held {
        judges: false,
        ..Held::default()
    };
    for (path, held) in [
        (
            format!("{crate_}/campaign/seeds/required.rs"),
            vec![Check::Contract, Check::Judges],
        ),
        (
            format!("{crate_}/campaign/seeds.rs"),
            vec![Check::Contract, Check::Judges],
        ),
        (
            format!("{crate_}/protocol/summary.rs"),
            vec![Check::Contract, Check::Judges],
        ),
        (format!("{crate_}/campaign/seeds/pen.rs"), vec![]),
    ] {
        assert_eq!(on_contract(&path, Held::default()), held, "{path}");
        assert_eq!(
            on_contract(&path, unheld),
            held.into_iter()
                .filter(|c| *c != Check::Judges)
                .collect::<Vec<_>>(),
            "{path}"
        );
    }
}

#[test]
fn a_game_day_judge_input_runs_its_self_test_at_a_tip_that_holds_it() {
    assert_eq!(
        argv(Check::Gameday),
        [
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
        ]
    );
    let row = &kestrike_tools::hook::ORDER[Check::Gameday as usize];
    assert!(row.tools_target);
    assert_eq!(
        row.held,
        Some("crates/kestrike-tools/tests/gameday_judge.rs")
    );
    let no_host_stop = Held {
        host_stop: false,
        ..Held::default()
    };
    let inputs = [
        "crates/kestrike-tools/src/gameday",
        "crates/kestrike-tools/src/gameday/read.rs",
        "crates/kestrike-tools/src/gameday/record_tests.rs",
        "crates/kestrike-tools/src/restart",
        "crates/kestrike-tools/src/restart/guard.rs",
        "crates/kestrike-tools/tests/restart",
        "crates/kestrike-tools/tests/restart/token.rs",
        "crates/kestrike/src/restart/token.rs",
        "crates/kestrike-tools/src/host_stop/files.rs",
        "crates/kestrike-tools/src/tools/gameday_judge.rs",
        "crates/kestrike-tools/tests/gameday_judge.rs",
        "scripts/fis-profiles.json",
        "verification/readiness/gamedays.json",
        "scripts/gameday-fixtures/held/package.json",
    ];
    for path in inputs {
        assert!(
            selected(path, no_host_stop).contains(&Check::Gameday),
            "{path}"
        );
    }
    let neither = Held {
        gameday: false,
        host_stop: false,
        ..Held::default()
    };
    for path in inputs {
        assert!(!selected(path, neither).contains(&Check::Gameday), "{path}");
    }
    let no_gameday = Held {
        gameday: false,
        ..Held::default()
    };
    for path in fleet_bound_paths() {
        for (test, unheld) in [
            (Check::Gameday, no_gameday),
            (Check::HostStop, no_host_stop),
        ] {
            assert!(selected(&path, Held::default()).contains(&test), "{path}");
            assert!(!selected(&path, unheld).contains(&test), "{path}");
        }
    }
    let names = ["tool.sh"];
    for path in owning_paths()
        .into_iter()
        .chain(names.map(|name| format!("scripts/{name}")))
    {
        assert!(
            !selected(&path, Held::default()).contains(&Check::Gameday),
            "{path}"
        );
    }
    for path in [
        "verification/readiness/failover.json",
        "crates/kestrike-tools/src/gameday_other.rs",
        "crates/kestrike-tools/src/host_stop/mark.rs",
        "crates/kestrike-tools/tests/gameday_judge.rs.orig",
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::Gameday),
            "{path}"
        );
    }
}

/// The suite tool's row runs its cases by a `cargo test` filter, built into the launcher's target
/// directory. A change at or under the tool's directory or the cases' directory runs them at any tip. The
/// cases run the tool over the committed inventory, registry and catalog, so a change of one of the
/// three runs them at a tip that holds them; the lane script, a guide and a record outside the three
/// leave the row unselected.
#[test]
fn a_suite_tool_input_runs_its_cases_at_a_tip_that_holds_them() {
    assert_eq!(
        argv(Check::Suite),
        [
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "suite_with_selection::",
        ]
    );
    let row = &kestrike_tools::hook::ORDER[Check::Suite as usize];
    assert_eq!(row.check, Check::Suite);
    assert!(row.tools_target);
    assert_eq!(
        row.held,
        Some("crates/kestrike-tools/tests/suite_with_selection/mod.rs")
    );
    let own = [
        "crates/kestrike-tools/src/tools/suite_with_selection",
        "crates/kestrike-tools/src/tools/suite_with_selection/mod.rs",
        "crates/kestrike-tools/tests/suite_with_selection",
        "crates/kestrike-tools/tests/suite_with_selection/mod.rs",
    ];
    let inputs = [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ];
    for path in own.into_iter().chain(inputs) {
        assert!(
            selected(path, Held::default()).contains(&Check::Suite),
            "{path}"
        );
    }
    let unheld = Held {
        suite: false,
        ..Held::default()
    };
    for path in [
        "crates/kestrike-tools/tests/stand_in",
        "crates/kestrike-tools/tests/stand_in/mod.rs",
        "crates/kestrike-tools/tests/restart/sigchld.rs",
    ] {
        assert!(selected(path, unheld).contains(&Check::Suite), "{path}");
    }
    for path in inputs {
        assert!(!selected(path, unheld).contains(&Check::Suite), "{path}");
    }
    // A source of the tools crate also selects the links check, which reads the crate's library.
    for path in own {
        let expected: &[Check] = if path.starts_with("crates/kestrike-tools/src/") {
            &[Check::Links, Check::Suite]
        } else {
            &[Check::Suite]
        };
        assert_eq!(selected(path, unheld), expected, "{path}");
    }
    for path in [
        "scripts/rust-lane.sh",
        "docs/agents/ci.md",
        "verification/control-less.json",
        "crates/kestrike-tools/src/tools/suite_with_selection_other.rs",
        "crates/kestrike-tools/tests/suite_with_selection.rs.orig",
        "crates/kestrike-tools/tests/stand_ins/mod.rs",
        "crates/kestrike-tools/tests/restart/token.rs",
        "crates/kestrike-tools/tests/restart/sigchld.rs.orig",
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::Suite),
            "{path}"
        );
    }
}

/// `Check::TlaCheck` runs the unit cases of `tla_check` and `judge_tlc` by two `cargo test` filters,
/// built into the launcher's target directory. A change at or under
/// either module's directory selects the check at any tip. A change to a file the cases read from the
/// tree selects it where the tip holds `crates/kestrike-tools/src/tla_check/mod.rs`: the runner script
/// and the inputs that the runner module's recorded documents name, the base configuration of each
/// declared case, and the checker's declaration. The case reads the runner documents' `inputs` and adds
/// the declaration and the bases itself. It pins those files as a literal list as well, so a runner
/// document or a case that names a new file fails here until both that list and the row's list hold it.
#[test]
fn a_tlc_library_input_runs_its_cases_at_a_tip_that_holds_them() {
    assert_eq!(
        argv(Check::TlaCheck),
        [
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
        ]
    );
    let order = &kestrike_tools::hook::ORDER;
    assert_eq!(Check::TlaCheck as usize, order.len() - 2);
    assert_eq!(Check::CellStarts as usize, order.len() - 1);
    let row = &order[Check::TlaCheck as usize];
    assert_eq!(row.check, Check::TlaCheck);
    assert!(row.tools_target);
    assert!(!row.image);
    assert_eq!(row.held, Some("crates/kestrike-tools/src/tla_check/mod.rs"));
    let own = [
        "crates/kestrike-tools/src/tla_check",
        "crates/kestrike-tools/src/tla_check/mod.rs",
        "crates/kestrike-tools/src/tla_check/log.rs",
        "crates/kestrike-tools/src/tla_check/log_tests.rs",
        "crates/kestrike-tools/src/tla_check/case_recorded.json",
        "crates/kestrike-tools/src/tla_check/configuration_recorded.json",
        "crates/kestrike-tools/src/tla_check/log_recorded.json",
        "crates/kestrike-tools/src/judge_tlc",
        "crates/kestrike-tools/src/judge_tlc/mod.rs",
        "crates/kestrike-tools/src/judge_tlc/registry_tests.rs",
        "crates/kestrike-tools/src/judge_tlc/registry_recorded.json",
    ];
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut inputs: Vec<_> = fs::read_dir(top.join("tla"))
        .expect("the models list")
        .map(|entry| {
            let name = entry
                .expect("a model entry")
                .file_name()
                .into_string()
                .expect("a model name");
            format!("tla/{name}")
        })
        .filter(|name| name.ends_with(".tla") || name.ends_with(".cfg"))
        .collect();
    inputs.push("verification/tlc/expected.json".to_owned());
    inputs.sort_unstable();
    assert_eq!(
        inputs,
        [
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
            "verification/tlc/expected.json",
        ]
    );
    for path in own.into_iter().chain(inputs.iter().map(String::as_str)) {
        assert!(
            selected(path, Held::default()).contains(&Check::TlaCheck),
            "{path}"
        );
    }
    let unheld = Held {
        tla_check: false,
        ..Held::default()
    };
    for path in &inputs {
        assert!(!selected(path, unheld).contains(&Check::TlaCheck), "{path}");
    }
    // A source of the tools crate also selects the links check, which reads the crate's library, and
    // a source of the TLC runner's library the test selection and the receipt admission, which
    // reads that library's cases.
    for path in own {
        assert_eq!(
            selected(path, unheld),
            if path.starts_with("crates/kestrike-tools/src/tla_check") {
                vec![
                    Check::SelectTests,
                    Check::Admit,
                    Check::Links,
                    Check::TlaCheck,
                ]
            } else {
                vec![Check::Links, Check::TlaCheck]
            },
            "{path}"
        );
    }
    for path in [
        "crates/kestrike-tools/src/tools/tla_check.rs",
        "crates/kestrike-tools/tests/tla_check.rs",
        "crates/kestrike-tools/src/tools/judge_tlc.rs",
        "crates/kestrike-tools/tests/judge_tlc",
        "crates/kestrike-tools/tests/judge_tlc/mod.rs",
        "crates/kestrike-tools/tests/restart/bounded.rs",
        "crates/kestrike-tools/tests/verify_tlc",
        "crates/kestrike-tools/tests/verify_tlc/mod.rs",
    ] {
        assert!(selected(path, unheld).contains(&Check::TlaCheck), "{path}");
    }
    assert!(selected("verification/obligations.json", Held::default()).contains(&Check::TlaCheck));
    assert!(!selected("verification/obligations.json", unheld).contains(&Check::TlaCheck));
    for path in [
        "tla/Lifecycle.tla.orig",
        "tla/OtherMC.tla",
        "tla/README.md",
        "tla/check.py",
        "tla/check.py.orig",
        "tla/Lifecycle.cfg.orig",
        "quint/session.qnt",
        "verification/quint/expected.json",
        "verification/tlc",
        "scripts/rust-lane.sh",
        "docs/agents/ci.md",
        "crates/kestrike-tools/src/json.rs",
        "crates/kestrike-tools/src/python.rs",
        "crates/kestrike-tools/src/tla_check.rs",
        "crates/kestrike-tools/src/tla_check_other/mod.rs",
        "crates/kestrike-tools/src/tools/tla_check/mod.rs",
        "crates/kestrike-tools/tests/tla_check/mod.rs",
        "crates/kestrike-tools/src/judge_tlc.rs",
        "crates/kestrike-tools/src/tools/judge_tlc/mod.rs",
        "crates/kestrike-tools/tests/judge_tlc.rs",
        "crates/kestrike-tools/tests/verify_tlc_other/mod.rs",
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::TlaCheck),
            "{path}"
        );
    }
}

#[test]
fn a_cell_start_scan_input_runs_its_cases_at_a_tip_that_holds_them() {
    assert_eq!(
        argv(Check::CellStarts),
        [
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "cell_start_scan::",
        ]
    );
    let row = &kestrike_tools::hook::ORDER[Check::CellStarts as usize];
    assert_eq!(row.check, Check::CellStarts);
    assert!(row.tools_target);
    assert!(!row.image);
    assert_eq!(
        row.held,
        Some("crates/kestrike-tools/tests/cell_start_scan/mod.rs")
    );
    let own = [
        "crates/kestrike-tools/tests/cell_start_scan",
        "crates/kestrike-tools/tests/cell_start_scan/mod.rs",
        "crates/kestrike-tools/tests/cell_start_scan/scan.rs",
    ];
    let cell = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell";
    let cases = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/cell_start_scan/mod.rs"),
    )
    .expect("the module of the scan's cases reads");
    let joined = cell
        .strip_prefix("crates/")
        .expect("the cell's directory stands under crates/");
    assert!(
        cases.contains(&format!("\"../{joined}\"")),
        "the directory case reads {cell}"
    );
    let spawner = "crates/kestrike/src/exact_child.rs";
    let joined = spawner
        .strip_prefix("crates/")
        .expect("the spawner stands under crates/");
    assert!(
        cases.contains(&format!("\"../{joined}\"")),
        "the spawner's case reads {spawner}"
    );
    let inputs = [
        cell.to_owned(),
        format!("{cell}/tools.rs"),
        format!("{cell}/binding/kinds_tests.rs"),
        spawner.to_owned(),
    ];
    for path in own.iter().copied().chain(inputs.iter().map(String::as_str)) {
        assert_eq!(
            selected(path, Held::default()),
            [Check::CellStarts],
            "{path}"
        );
    }
    let unheld = Held {
        cell_starts: false,
        ..Held::default()
    };
    for path in own {
        assert_eq!(selected(path, unheld), [Check::CellStarts], "{path}");
    }
    for path in &inputs {
        assert_eq!(selected(path, unheld), [], "{path}");
    }
    for path in [
        "crates/kestrike/src/storage/device/spdk/hardware_tests/cell_other.rs",
        "crates/kestrike/src/storage/device/spdk/hardware_tests/warm_cycle.rs",
        "crates/kestrike/src/exact_child_tests.rs",
        "crates/kestrike-tools/tests/cell_start_scan.rs.orig",
        "docs/agents/ci.md",
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::CellStarts),
            "{path}"
        );
    }
}

fn fleet_bound_paths() -> Vec<String> {
    let path = "crates/kestrike-tools/src/gameday/constants.rs";
    let text =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/gameday/constants.rs"))
            .expect("the constants read");
    let starts: Vec<usize> = text
        .match_indices("const FLEET_BOUNDS:")
        .map(|(at, _)| at)
        .collect();
    assert_eq!(starts.len(), 1, "{path} declares FLEET_BOUNDS once");
    let declaration = &text[starts[0]..];
    let body = &declaration[declaration.find("= [").expect("an array")
        ..declaration.find("];").expect("the array closes")];
    let strings: Vec<&str> = body.split('"').skip(1).step_by(2).collect();
    assert!(
        !strings.is_empty() && strings.len().is_multiple_of(3),
        "each bound is a key, a path and a constant: {strings:?}"
    );
    let mut paths: Vec<String> = strings
        .iter()
        .skip(1)
        .step_by(3)
        .map(|path| (*path).to_owned())
        .collect();
    paths.sort_unstable();
    paths.dedup();
    paths
}

/// `owning_paths` returns, for each judge of `OWNING.judges`, its script's path, its module's
/// directory and every entry below that directory.
#[cfg(target_os = "linux")]
fn owning_paths() -> Vec<String> {
    let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut owning = Vec::new();
    for (key, module) in OWNING.judges {
        let directory = format!("crates/kestrike-tools/src/{module}");
        let mut entries = Vec::new();
        entries_below(&sources.join(module), &directory, &mut entries);
        assert!(
            entries.contains(&format!("{directory}/mod.rs")),
            "{directory} holds the judge's module"
        );
        owning.push(format!("scripts/{key}.py"));
        owning.push(directory);
        owning.append(&mut entries);
    }
    assert!(!owning.is_empty(), "OWNING.judges names a judge");
    owning.sort_unstable();
    let listed = owning.len();
    owning.dedup();
    assert_eq!(
        owning.len(),
        listed,
        "a path stands for one judge: {owning:?}"
    );
    owning
}

#[cfg(target_os = "linux")]
fn entries_below(directory: &Path, prefix: &str, found: &mut Vec<String>) {
    let entries = fs::read_dir(directory).unwrap_or_else(|error| panic!("{prefix}: {error}"));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("{prefix}: {error}"));
        let name = entry
            .file_name()
            .into_string()
            .unwrap_or_else(|name| panic!("{prefix}: {name:?}"));
        let path = format!("{prefix}/{name}");
        let kind = entry
            .file_type()
            .unwrap_or_else(|error| panic!("{path}: {error}"));
        if kind.is_dir() {
            entries_below(&entry.path(), &path, found);
        }
        found.push(path);
    }
}

/// `OWNING` is Linux-only, so `owning_paths` returns an empty vector on other targets.
#[cfg(not(target_os = "linux"))]
fn owning_paths() -> Vec<String> {
    Vec::new()
}

/// The host stop controller's row runs its Rust cases by a `cargo test` filter, built into the launcher's
/// target directory. A change at or under a directory of its Rust modules, its tool root, its cases or
/// the helper they start a test executable through runs them at any tip; each file the cases read from
/// the tree runs them at a tip that holds them; the Python files the cases do not read, the game-day
/// judge among them, and unrelated paths never do.
#[test]
fn a_host_stop_controller_input_runs_its_self_test_at_a_tip_that_holds_it() {
    assert_eq!(
        argv(Check::HostStop),
        [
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
        ]
    );
    let row = &kestrike_tools::hook::ORDER[Check::HostStop as usize];
    assert!(row.tools_target);
    assert_eq!(
        row.held,
        Some("crates/kestrike-tools/tests/host_stop_controller/mod.rs")
    );
    assert!(
        kestrike_tools::hook::ORDER
            .iter()
            .all(|other| other.tools_target
                == matches!(
                    other.check,
                    Check::HostStop
                        | Check::Gameday
                        | Check::Suite
                        | Check::LinksSelfTest
                        | Check::TlaCheck
                        | Check::CellStarts
                        | Check::Judges
                ))
    );
    let own = [
        "crates/kestrike-tools/src/host_stop/launch.rs",
        "crates/kestrike-tools/src/host_stop",
        "crates/kestrike-tools/src/host_stop_controller/run.rs",
        "crates/kestrike-tools/src/gameday/read.rs",
        "crates/kestrike-tools/src/tools/host_stop_controller/mod.rs",
        "crates/kestrike-tools/src/tools/host_stop_controller/help.txt",
        "crates/kestrike-tools/tests/host_stop/launch.rs",
        "crates/kestrike-tools/tests/host_stop_checks/run.rs",
        "crates/kestrike-tools/tests/host_stop_controller/mod.rs",
        "crates/kestrike-tools/tests/host_stop_support/mod.rs",
        "crates/kestrike-tools/tests/process_support/mod.rs",
        "crates/kestrike-tools/tests/fis_support/window.rs",
        "crates/kestrike-tools/tests/restart/mod.rs",
        "crates/kestrike-tools/tests/restart/run.rs",
    ];
    let inputs = [
        "scripts/host-stop-fixtures/operator.json",
        "scripts/host-stop-fixtures/snapshot/shards.jsonl",
        "scripts/gameday-fixtures/held/package.json",
        "verification/readiness/gamedays.json",
        "crates/kestrike/src/failover/zone_loop/directory.rs",
        "crates/kestrike/src/failover/standbys.rs",
    ];
    let unheld = Held {
        host_stop: false,
        gameday: false,
        ..Held::default()
    };
    for path in own.iter().chain(&inputs) {
        assert!(
            selected(path, Held::default()).contains(&Check::HostStop),
            "{path}"
        );
    }
    let hashed = |path: &str| {
        ["chaos_harness", "chaos_judges"].into_iter().any(|judge| {
            kestrike_tools::judges::files(judge)
                .expect("a chaos judge of the build")
                .iter()
                .any(|file| kestrike_tools::judges::below_top(file) == path)
        })
    };
    for path in own {
        let expected: &[Check] = if path.starts_with("crates/kestrike-tools/src/") {
            if hashed(path) {
                &[Check::Links, Check::Contract, Check::HostStop]
            } else {
                &[Check::Links, Check::HostStop]
            }
        } else if path.starts_with("crates/kestrike-tools/tests/restart/") {
            &[
                Check::LinksSelfTest,
                Check::Judges,
                Check::HostStop,
                Check::TlaCheck,
            ]
        } else if path.starts_with("crates/kestrike-tools/tests/process_support/") {
            &[Check::LinksSelfTest, Check::HostStop]
        } else {
            &[Check::HostStop]
        };
        assert_eq!(selected(path, unheld), expected, "{path}");
    }
    for path in inputs {
        assert!(!selected(path, unheld).contains(&Check::HostStop), "{path}");
    }
    for path in [
        "scripts/host-stop-controller.py",
        "scripts/test-host-stop-controller.py",
        "crates/kestrike-tools/src/tools/gameday_judge.rs",
        "scripts/hardware-lane.py",
        "scripts/reproduce-test.py",
        "scripts/hit-gate.py",
        "scripts/verify-receipts.py",
        "scripts/fis-profiles.json",
        "verification/readiness/failover.json",
        "crates/kestrike-tools/src/host_stops.rs",
        "crates/kestrike-tools/src/json.rs",
        "crates/kestrike-tools/src/tools/host_stop_controllers.rs",
        "crates/kestrike-tools/tests/host_stop_x/mod.rs",
        "crates/kestrike-tools/tests/process_supports/mod.rs",
        "crates/kestrike-tools/tests/fis_controller/mod.rs",
        "crates/kestrike-tools/tests/chaos_receipt_replay/mod.rs",
        "crates/kestrike-tools/tests/pre_push_checks/push.rs",
        "docs/agents/ci.md",
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::HostStop),
            "{path}"
        );
    }
    assert_eq!(row.check, Check::HostStop);
}

/// Each case directory of the host stop controller under `crates/kestrike-tools/tests/` has a filter
/// of its own in the row's argument vector and selects the row, and each filter names such a
/// directory, so a case directory added or renamed changes the row with it.
#[test]
fn each_host_stop_case_directory_has_its_filter_in_the_row() {
    let tests = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut directories: Vec<String> = std::fs::read_dir(&tests)
        .expect("tests/ lists")
        .map(|entry| {
            entry
                .expect("tests/ lists")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with("host_stop"))
        .collect();
    directories.sort();
    let argv = argv(Check::HostStop);
    let at = argv
        .iter()
        .position(|word| *word == "--")
        .expect("the filters follow --");
    let mut filters: Vec<String> = argv[at + 1..]
        .iter()
        .map(|filter| {
            filter
                .strip_suffix("::")
                .expect("a filter ends with ::")
                .to_owned()
        })
        .collect();
    filters.sort();
    assert_eq!(filters, directories);
    for directory in &directories {
        let path = format!("crates/kestrike-tools/tests/{directory}/mod.rs");
        let unheld = Held {
            host_stop: false,
            ..Held::default()
        };
        assert_eq!(selected(&path, unheld), [Check::HostStop], "{path}");
    }
}

/// `paths` returns each path that `rest`, the text behind one `crate::`, spells: one path of names
/// joined by `::`, or each path of a braced group, a group inside a path and a group inside a group
/// included. A group with no closing brace fails the case.
fn paths(rest: &str) -> Vec<Vec<String>> {
    let rest = rest.trim_start();
    if let Some(inner) = rest.strip_prefix('{') {
        let (mut depth, mut start, mut found) = (0usize, 0, Vec::new());
        for (at, letter) in inner.char_indices() {
            match letter {
                '{' => depth += 1,
                '}' if depth == 0 => {
                    found.extend(paths(&inner[start..at]));
                    return found;
                }
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    found.extend(paths(&inner[start..at]));
                    start = at + 1;
                }
                _ => {}
            }
        }
        panic!("the braced group has no end: {rest:.80}");
    }
    let first: String = rest
        .chars()
        .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '_')
        .collect();
    if first.is_empty() {
        return Vec::new();
    }
    let below = match rest[first.len()..].strip_prefix("::") {
        Some(behind) => paths(behind),
        None => Vec::new(),
    };
    if below.is_empty() {
        return vec![vec![first]];
    }
    below
        .into_iter()
        .map(|path| std::iter::once(first.clone()).chain(path).collect())
        .collect()
}

/// `placed` scans `text` for `crate::` and takes up to two leading names from each path behind it, the
/// paths of a braced group included, where the first name is none of `cases`. It returns the file
/// each names under `crates/kestrike-tools/tests/`: `<module>/<name>.rs`
/// where that file exists, else `<module>/mod.rs`, else `<module>.rs`. A reference that names no such
/// file contributes no path. The text scan matches references inside comments and string literals.
fn placed(text: &str, cases: &[&str]) -> std::collections::BTreeSet<String> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut taken = std::collections::BTreeSet::new();
    for (at, _) in text.match_indices("crate::") {
        for path in paths(&text[at + "crate::".len()..]) {
            let module = &path[0];
            if cases.contains(&module.as_str()) {
                continue;
            }
            let named = path.get(1).map(|name| format!("{module}/{name}.rs"));
            let candidates = [
                named,
                Some(format!("{module}/mod.rs")),
                Some(format!("{module}.rs")),
            ];
            let held = candidates
                .into_iter()
                .flatten()
                .find(|candidate| tests.join(candidate).is_file());
            if let Some(held) = held {
                taken.insert(format!("crates/kestrike-tools/tests/{held}"));
            }
        }
    }
    taken
}

/// `taken_from` is [`placed`] over each `.rs` file under the case directories `cases` of the `tools`
/// test executable.
fn taken_from(cases: &[&str]) -> std::collections::BTreeSet<String> {
    fn sources(directory: &Path, found: &mut Vec<std::path::PathBuf>) {
        for entry in fs::read_dir(directory).expect("the case directory lists") {
            let path = entry.expect("the case directory lists").path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files = Vec::new();
    for case in cases {
        sources(&tests.join(case), &mut files);
    }
    let mut taken = std::collections::BTreeSet::new();
    for file in files {
        let text = fs::read_to_string(&file).expect("the case file reads");
        taken.extend(placed(&text, cases));
    }
    taken
}

#[test]
fn the_scan_places_each_name_of_a_grouped_import() {
    let grouped = "use crate::{\n    chaos_receipt_replay::streams::{polling, watchable},\n    \
                   pre_push_checks::{file_size::started, push::{Run, Tool}},\n};\n\
                   use crate::pre_push_checks::{exits, row_unit::start};\n";
    let single = "use crate::chaos_receipt_replay::streams::polling;\n\
                  use crate::pre_push_checks::file_size::started;\n\
                  use crate::pre_push_checks::push::Run;\n\
                  use crate::pre_push_checks::exits;\n\
                  use crate::pre_push_checks::row_unit::start;\n";
    let expected: Vec<String> = [
        "chaos_receipt_replay/streams.rs",
        "pre_push_checks/exits.rs",
        "pre_push_checks/file_size.rs",
        "pre_push_checks/push.rs",
        "pre_push_checks/row_unit.rs",
    ]
    .iter()
    .map(|file| format!("crates/kestrike-tools/tests/{file}"))
    .collect();
    for text in [grouped, single] {
        let found: Vec<String> = placed(text, &["links"]).into_iter().collect();
        assert_eq!(found, expected, "{text}");
    }
}

/// Returns the helper paths that `docs/agents/ci.md` lists for manual runs of `row`.
///
/// # Panics
///
/// - If `fs::read_to_string` returns an error for `docs/agents/ci.md`.
/// - If the guide, after whitespace normalization, holds `selects no row for the <row> cases: `
///   zero times or more than once.
fn by_hand(row: &str) -> std::collections::BTreeSet<String> {
    let guide =
        fs::read_to_string(super::push::top().join("docs/agents/ci.md")).expect("the guide reads");
    let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    let opening = format!("selects no row for the {row} cases: ");
    let mut behind = guide.split(opening.as_str()).skip(1);
    let (Some(sentence), None) = (behind.next(), behind.next()) else {
        panic!("docs/agents/ci.md holds the words {opening:?} once");
    };
    let sentence = sentence
        .split_once(". ")
        .map_or(sentence, |(sentence, _)| sentence);
    sentence
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// Each file of another case module that a links case or a host stop case names by a `crate::` path
/// selects that row, or stands in the row's list here: the files whose change runs the row by hand,
/// which are the checked scratch helper's place for both rows and five more files for the host stop
/// row. The helper's place stands in the lists as `tests/paths/mod.rs`, the file the scan resolves
/// `crate::paths::tests` to; the helper's text is `tests/paths/scratch.rs` beside it, which selects
/// neither row either.
/// The pre-push guide names each `mod.rs` by its directory.
#[test]
fn the_files_the_cargo_rows_cases_take_helpers_from_select_their_rows() {
    let unheld = Held {
        host_stop: false,
        gameday: false,
        ..Held::default()
    };
    let place = |file: &str| match file.strip_suffix("/mod.rs") {
        Some(directory) => format!("{directory}/"),
        None => file.to_owned(),
    };
    let links = taken_from(&["links", "model_links"]);
    assert!(
        links.contains("crates/kestrike-tools/tests/pre_push_checks/push.rs"),
        "the scan finds the files the links cases name: {links:?}"
    );
    let unselected: Vec<&String> = links
        .iter()
        .filter(|path| !selected(path, unheld).contains(&Check::LinksSelfTest))
        .collect();
    assert_eq!(unselected, ["crates/kestrike-tools/tests/paths/mod.rs"]);
    let places: std::collections::BTreeSet<String> =
        unselected.iter().map(|file| place(file)).collect();
    assert_eq!(
        by_hand("links"),
        places,
        "the guide's sentence for the links row"
    );
    let text = selected("crates/kestrike-tools/tests/paths/scratch.rs", unheld);
    assert!(!text.contains(&Check::LinksSelfTest) && !text.contains(&Check::HostStop));
    let cases = [
        "host_stop",
        "host_stop_checks",
        "host_stop_controller",
        "host_stop_support",
    ];
    let unselected: Vec<String> = taken_from(&cases)
        .into_iter()
        .filter(|path| !selected(path, unheld).contains(&Check::HostStop))
        .collect();
    assert_eq!(
        unselected,
        [
            "crates/kestrike-tools/tests/bounded_start/support.rs",
            "crates/kestrike-tools/tests/chaos_receipt_replay/mod.rs",
            "crates/kestrike-tools/tests/measure/mod.rs",
            "crates/kestrike-tools/tests/paths/mod.rs",
            "crates/kestrike-tools/tests/pre_push_checks/push.rs",
            "crates/kestrike-tools/tests/scratch_support.rs",
        ]
    );
    let places: std::collections::BTreeSet<String> =
        unselected.iter().map(|file| place(file)).collect();
    assert_eq!(
        by_hand("host stop"),
        places,
        "the guide's sentence for the host stop row"
    );
}

/// `matched` holds when a decoded value of the record `text` holds what may be an account number, and
/// fails the case unless `text` reads as JSON.
fn matched(text: &str) -> bool {
    record_values(text)
        .unwrap_or_else(|| panic!("{text} reads as JSON"))
        .iter()
        .any(account_number)
}

/// A match is 12 digits, or three groups of 4 joined by `-`, with no letter or digit beside them (and for
/// the groups no `-`), in each decoded key, string and integer, nested or not; a float, a digit run inside
/// a digest or a longer number, and an escape that decodes to a letter make none, and a text that is no
/// JSON reads as none at all.
#[test]
fn the_account_number_match_reads_each_decoded_key_string_and_integer() {
    let digest = format!("ab123456789012{}", "cd".repeat(25));
    for (text, refused) in [
        (
            r#"{"arn": "arn:aws:sts::123456789012:assumed-role/r"}"#.to_owned(),
            true,
        ),
        (r#"{"output": "account 1234-5678-9012"}"#.to_owned(), true),
        (r#"{"account": 123456789012}"#.to_owned(), true),
        (r#"{"account": -123456789012}"#.to_owned(), true),
        (r#"{"123456789012": "key"}"#.to_owned(), true),
        (
            r#"{"bucket": "assets-123456789012-us-east-1"}"#.to_owned(),
            true,
        ),
        (r#"{"output": "line\n123456789012"}"#.to_owned(), true),
        (r#"{"output": "cell\t1234-5678-9012"}"#.to_owned(), true),
        (r#"{"output": "x\u0020123456789012"}"#.to_owned(), true),
        (
            r#"{"nested": [[{"deep": "123456789012"}]]}"#.to_owned(),
            true,
        ),
        (
            format!(r#"{{"judge": "{digest}", "runs": [12345678901, 1234567890123]}}"#),
            false,
        ),
        (
            r#"{"head": "123456789012cdcd", "tail": "abab123456789012"}"#.to_owned(),
            false,
        ),
        (
            r#"{"before": "x1234-5678-9012", "after": "1234-5678-9012y"}"#.to_owned(),
            false,
        ),
        (
            r#"{"card": "1234-5678-9012-3456", "lead": "0-1234-5678-9012"}"#.to_owned(),
            false,
        ),
        (r#"{"b": 0.000244140625}"#.to_owned(), false),
        (r#"{"output": "x\u0041123456789012"}"#.to_owned(), false),
        (r#"{"output": "x\\n123456789012"}"#.to_owned(), false),
    ] {
        assert_eq!(matched(&text), refused, "{text}");
    }
    let deep = "[".repeat(100_000);
    for text in [
        "not json: account 123456789012",
        r#"{"a": "\n123456789012""#,
        "\u{feff}{}",
        deep.as_str(),
    ] {
        assert_eq!(record_values(text), None, "{}", &text[..text.len().min(40)]);
    }
}

/// A destination name selects its own remote-tracking refs, excluding the refs of each remote whose name
/// extends it with `/`; an empty name, a glob character, and a name that extends another remote's name
/// with `/` select none.
#[test]
fn the_destination_refs_come_only_from_a_remote_name_without_a_glob() {
    let texts = |names: &[&str]| {
        names
            .iter()
            .map(|name| Text::from(*name))
            .collect::<Vec<_>>()
    };
    let remotes = texts(&["origin", "team/fork", "team", "teammate"]);
    for (name, expected) in [
        ("origin", texts(&["--remotes=origin"])),
        ("group/fork", texts(&["--remotes=group/fork"])),
        ("team/fork", Vec::new()),
        ("", Vec::new()),
        ("*", Vec::new()),
        ("orig?n", Vec::new()),
        ("[o]rigin", Vec::new()),
        ("o\\rigin", Vec::new()),
    ] {
        assert_eq!(
            destination_refs(&Text::from(name), &remotes),
            expected,
            "{name}"
        );
    }
    let remotes = texts(&["team/fork", "team", "teammate", "team/fork/deep"]);
    assert_eq!(
        destination_refs(&Text::from("team"), &remotes),
        texts(&[
            "--exclude=team/fork/*",
            "--exclude=team/fork/deep/*",
            "--remotes=team"
        ])
    );
}

/// Three thousand ignore attributes before one fn each take that fn's name, past the struct between them.
#[test]
fn the_ignore_spans_reuse_a_search_that_still_holds() {
    let text = "#[ignore]\n".repeat(3000) + "struct S;\nfn f() {}\n";
    let spans = ignored_tests(&text);
    assert_eq!(spans.len(), 3000);
    assert!(spans.iter().all(|span| span.ends_with("fn f")));
}

/// A path at or under the Quint runner's library directory selects the test selection and the receipt
/// admission beside the links check, as the runner script selects the first two; a file whose name only
/// starts like that directory selects the links check alone.
#[test]
fn the_quint_runner_s_library_and_models_select_the_admission() {
    let admission = [Check::SelectTests, Check::Admit, Check::Links];
    for path in [
        "crates/kestrike-tools/src/quint_check",
        "crates/kestrike-tools/src/quint_check/command.rs",
        "crates/kestrike-tools/src/quint_check/added_cases.json",
    ] {
        assert_eq!(selected(path, Held::default()), admission, "{path}");
    }
    assert_eq!(
        selected("crates/kestrike-tools/src/quint_check.rs", Held::default()),
        [Check::Links]
    );
    assert_eq!(
        selected("quint/session.qnt", Held::default()),
        [Check::SelectTests, Check::Admit]
    );
}

/// A path at or under the Quint judge's library directory selects the test selection and the receipt
/// admission beside the links check; a file whose name only starts like that directory selects the
/// links check alone.
#[test]
fn the_quint_judge_s_library_selects_the_admission() {
    for path in [
        "crates/kestrike-tools/src/judge_quint",
        "crates/kestrike-tools/src/judge_quint/command.rs",
        "crates/kestrike-tools/src/judge_quint/registry_tests.rs",
    ] {
        assert_eq!(
            selected(path, Held::default()),
            [Check::SelectTests, Check::Admit, Check::Links],
            "{path}"
        );
    }
    assert_eq!(
        selected("crates/kestrike-tools/src/judge_quint.rs", Held::default()),
        [Check::Links]
    );
}
