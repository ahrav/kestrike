//! These self-test cases call the hook's functions directly.

use std::fs;
#[cfg(target_os = "linux")]
use std::io::ErrorKind;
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
    checks_for(&[path], Some(&none), Some(&none), false, held)
}

fn argv(check: Check) -> Vec<&'static str> {
    check.row().argv.to_vec()
}

/// Each path under `chaos/` runs the contract check, and each input the judges' test reads also runs that
/// test; a path that only starts like such an input runs the contract check alone, and the controls run
/// the judges' test only at a tip that holds it.
#[test]
fn each_contract_input_selects_its_checks() {
    let contract = vec![Check::Contract];
    let both = vec![Check::Contract, Check::Judges];
    for (path, expected) in [
        ("chaos/READINESS.md", &contract),
        ("chaos/harness/run_scenario.py", &both),
        ("chaos/judges/core/common.py", &both),
        ("chaos/tests/test_judges.py", &both),
        ("chaos/tests/runs/fixture/run.json", &both),
        ("chaos/tools/validate_contract.py", &both),
        ("chaos/receipts/run/row.json", &both),
        ("chaos/ledger.json", &both),
        ("chaos/project.yaml", &both),
        ("chaos/approval-policy.md", &both),
        ("chaos/judges", &both),
        ("chaos/harness", &both),
        ("chaos", &contract),
        ("chaos/ledger.json.old", &contract),
        ("chaos/project.yaml.example", &contract),
        ("chaos/approval-policy.md.bak", &contract),
        ("chaos/survey.md", &contract),
        ("chaos/runs/run/run.json", &contract),
        ("crates/plain.rs", &vec![]),
        (CONTROLS, &vec![Check::Judges]),
        (
            &CONTROLS.replace("controls.rs", "controls_tests.rs"),
            &vec![],
        ),
    ] {
        assert_eq!(&selected(path, Held::default()), expected, "{path}");
    }
    let unheld = Held {
        judges: false,
        ..Held::default()
    };
    assert_eq!(selected(CONTROLS, unheld), []);
    assert_eq!(
        argv(Check::Contract),
        [
            "python3",
            "-I",
            "chaos/tools/validate_contract.py",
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

/// Each source the judges' test reads beside the controls runs it at a tip that holds it and not
/// elsewhere, and a file beside them that it does not read runs nothing.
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
            vec![Check::Judges],
        ),
        (format!("{crate_}/campaign/seeds.rs"), vec![Check::Judges]),
        (format!("{crate_}/protocol/summary.rs"), vec![Check::Judges]),
        (format!("{crate_}/campaign/seeds/pen.rs"), vec![]),
    ] {
        assert_eq!(selected(&path, Held::default()), held, "{path}");
        assert_eq!(selected(&path, unheld), [], "{path}");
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
/// cases run the tool over the committed selection judge, so the judge and each file it loads runs them at
/// a tip that holds them; the judge's own self-test, the lane script, a guide and a record the judge does
/// not load never do.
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
    let judge = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/select-tests.py"),
    )
    .expect("the selection judge reads");
    let loaded = [
        ("INVENTORY", "scripts/test-inventory.json"),
        ("REGISTRY", "scripts/test-registry.json"),
        ("CATALOG", "verification/obligations.json"),
    ];
    for (name, path) in loaded {
        let assigned: Vec<&str> = judge
            .lines()
            .filter_map(|line| line.strip_prefix(&format!("{name} = ")))
            .collect();
        assert_eq!(assigned.len(), 1, "{name}");
        let file = Path::new(path)
            .file_name()
            .and_then(|file| file.to_str())
            .expect("the path ends in a name");
        assert!(assigned[0].contains(&format!("\"{file}\")")), "{name}");
    }
    let inputs = [
        "scripts/select-tests.py",
        loaded[0].1,
        loaded[1].1,
        loaded[2].1,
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
        "scripts/test-select-tests.py",
        "scripts/rust-lane.sh",
        "docs/agents/ci.md",
        "verification/control-less.json",
        "crates/kestrike-tools/src/tools/suite_with_selection_other.rs",
        "crates/kestrike-tools/tests/suite_with_selection.rs.orig",
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::Suite),
            "{path}"
        );
    }
}

#[test]
fn a_mount_case_input_runs_the_mount_cases_at_a_tip_that_holds_them() {
    assert_eq!(
        argv(Check::MountCases),
        [
            "cargo",
            "test",
            "--locked",
            "--package",
            "kestrike-tools",
            "--test",
            "tools",
            "--",
            "mount_cases::",
        ]
    );
    let row = &kestrike_tools::hook::ORDER[Check::MountCases as usize];
    assert_eq!(row.check, Check::MountCases);
    assert!(row.tools_target);
    assert!(!row.image);
    assert_eq!(
        row.held,
        Some("crates/kestrike-tools/tests/mount_cases/mod.rs")
    );
    let own = [
        "crates/kestrike-tools/tests/mount_cases",
        "crates/kestrike-tools/tests/mount_cases/mod.rs",
        "crates/kestrike-tools/tests/mount_cases/lane.rs",
        "crates/kestrike-tools/tests/mount_cases/credit.rs",
    ];
    let lane = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/rust-lane.sh");
    let lane = fs::read_to_string(lane).expect("the lane script reads");
    let (_, listed) = lane
        .split_once("\nMOUNT_CASES=(\n")
        .expect("the lane script declares MOUNT_CASES");
    let (listed, _) = listed.split_once("\n)\n").expect("the declaration closes");
    let mut inputs: std::collections::BTreeSet<String> = listed
        .lines()
        .map(|case| {
            let (module, _) = case.trim().rsplit_once("::").expect("a case is a path");
            format!("crates/kestrike/src/{}.rs", module.replace("::", "/"))
        })
        .collect();
    for script in [
        "scripts/rust-lane.sh",
        "scripts/verify-receipts.py",
        "scripts/test-verify-receipts.py",
    ] {
        inputs.insert(script.to_owned());
    }
    let inputs: Vec<String> = inputs.into_iter().collect();
    assert_eq!(
        inputs,
        [
            "crates/kestrike/src/bind/configfs_pin_tests.rs",
            "crates/kestrike/src/bind/held_sysfs_tests.rs",
            "crates/kestrike/src/bind/identity_thread_view_tests.rs",
            "crates/kestrike/src/bind/walk_thread_capability_tests.rs",
            "scripts/rust-lane.sh",
            "scripts/test-verify-receipts.py",
            "scripts/verify-receipts.py",
        ]
    );
    for path in own.into_iter().chain(inputs.iter().map(String::as_str)) {
        assert!(
            selected(path, Held::default()).contains(&Check::MountCases),
            "{path}"
        );
    }
    let unheld = Held {
        mount_cases: false,
        ..Held::default()
    };
    for path in &inputs {
        assert!(
            !selected(path, unheld).contains(&Check::MountCases),
            "{path}"
        );
    }
    for path in own {
        assert_eq!(selected(path, unheld), [Check::MountCases], "{path}");
    }
    for path in [
        "scripts/test-rust-lane.py",
        "scripts/select-tests.py",
        "scripts/peak-rss.py",
        "docs/agents/ci.md",
        "crates/kestrike/src/bind/fixture.rs",
        "crates/kestrike/src/bind/configfs_pin_tests.rs.orig",
        "crates/kestrike-tools/tests/mount_cases.rs.orig",
        "crates/kestrike-tools/tests/mount_cases_other/mod.rs",
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::MountCases),
            "{path}"
        );
    }
}

/// The row of the TLC runner's library module runs the module's unit cases by a `cargo test` filter,
/// built into the launcher's target directory, and stands last in the run order. A change at or under
/// the module's directory runs them at any tip. The files the cases read from the tree run them at a tip
/// that holds them: the runner script and the inputs that the module's recorded documents name, the
/// base configuration of each declared case, and the checker's declaration, the one file the cases read
/// that no document names. The case pins those files as a literal list as well, so a document or a case
/// that names a new file fails here until both that list and the row's list hold it; a document that
/// names only files of the list changes nothing here. The models, the runner's guide, the Quint runner
/// and a library module the cases compile against never run the row.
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
            "--",
            "tla_check::",
        ]
    );
    let order = &kestrike_tools::hook::ORDER;
    assert_eq!(Check::TlaCheck as usize, order.len() - 1);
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
    ];
    let mut inputs = recorded_inputs();
    inputs.insert("verification/tlc/expected.json".to_owned());
    for case in kestrike_tools::tla_check::cases() {
        inputs.insert(format!("tla/{}", case.base));
    }
    let inputs: Vec<String> = inputs.into_iter().collect();
    assert_eq!(
        inputs,
        [
            "tla/Device.cfg",
            "tla/Identity.cfg",
            "tla/Lifecycle.cfg",
            "tla/Recovery.cfg",
            "tla/check.py",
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
    // A source of the tools crate also selects the links check, which reads the crate's library.
    for path in own {
        assert_eq!(
            selected(path, unheld),
            [Check::Links, Check::TlaCheck],
            "{path}"
        );
    }
    // The runner script selects the test selection and the receipt admission too.
    assert_eq!(
        selected("tla/check.py", Held::default()),
        [Check::SelectTests, Check::Admit, Check::TlaCheck]
    );
    for path in [
        "tla/Lifecycle.tla",
        "tla/LifecycleMC.tla",
        "tla/README.md",
        "tla/check.py.orig",
        "tla/Lifecycle.cfg.orig",
        "quint/check.py",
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
    ] {
        assert!(
            !selected(path, Held::default()).contains(&Check::TlaCheck),
            "{path}"
        );
    }
}

/// `recorded_inputs` returns the script and each input that a recorded document of the TLC runner's
/// library module names in its head. It reads every regular file of the module's directory whose name
/// ends in `_recorded.json`, so a document added there is read with no change here, and fails the case
/// where one is no JSON or its head is of another form.
fn recorded_inputs() -> std::collections::BTreeSet<String> {
    use kestrike_tools::json::{Value, parse_unique};

    let module = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tla_check");
    let mut named = std::collections::BTreeSet::new();
    for entry in fs::read_dir(&module).expect("the module's directory lists") {
        let path = entry.expect("the module's directory lists").path();
        let name = path.to_string_lossy().into_owned();
        let regular = fs::symlink_metadata(&path).is_ok_and(|found| found.is_file());
        if !regular || !name.ends_with("_recorded.json") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("the recorded document reads");
        let document = parse_unique(&text).unwrap_or_else(|error| panic!("{name}: {error}"));
        let head = match &document {
            Value::Object(members) => members.get("recorded"),
            _ => None,
        };
        let Some(Value::Object(head)) = head else {
            panic!("{name}: recorded is no object");
        };
        let Some(Value::String(script)) = head.get("script") else {
            panic!("{name}: script is no text");
        };
        let Some(Value::Object(read)) = head.get("inputs") else {
            panic!("{name}: inputs is no object");
        };
        for path in std::iter::once(script).chain(read.iter().map(|(path, _)| path)) {
            named.insert(path.to_str().expect("a recorded path is UTF-8").to_owned());
        }
    }
    named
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

/// `owning_paths` returns `scripts/<name>` for each name of `OWNING.scripts`, then `scripts/<key>.py`
/// for each key of `OWNING.judges` whose file exists and whose path is new to the list.
#[cfg(target_os = "linux")]
fn owning_paths() -> Vec<String> {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut owning: Vec<String> = OWNING
        .scripts
        .iter()
        .map(|name| format!("scripts/{name}"))
        .collect();
    for (key, _) in OWNING.judges {
        let path = format!("scripts/{key}.py");
        let held = match fs::metadata(top.join(&path)) {
            Ok(status) if status.is_file() => true,
            Err(error) if error.kind() == ErrorKind::NotFound => false,
            other => panic!("{path} is a file or absent, not {other:?}"),
        };
        if held && !owning.contains(&path) {
            owning.push(path);
        }
    }
    // An absent script adds no path, so the exact count is what fails when a held script drops out.
    assert_eq!(owning.len(), 5, "{owning:?}");
    owning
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
                        | Check::MountCases
                        | Check::TlaCheck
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
    for path in own {
        let expected: &[Check] = if path.starts_with("crates/kestrike-tools/src/") {
            &[Check::Links, Check::HostStop]
        } else if path.starts_with("crates/kestrike-tools/tests/restart/")
            || path.starts_with("crates/kestrike-tools/tests/process_support/")
        {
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
        "scripts/select-tests.py",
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

/// Each file of another case module that the links cases name selects the links cases' row. Each
/// such file that the host stop cases name selects the host stop row, apart from the three the guide
/// lists as exempt from `Check::HostStop`. One of those files, `pre_push_checks/push.rs`, selects
/// `Check::LinksSelfTest`. The scan reads `crate::` paths, grouped imports included, as [`placed`]
/// states.
#[test]
fn the_files_the_cargo_rows_cases_take_helpers_from_select_their_rows() {
    let unheld = Held {
        host_stop: false,
        gameday: false,
        ..Held::default()
    };
    let links = taken_from(&["links", "model_links"]);
    assert!(
        links.contains("crates/kestrike-tools/tests/pre_push_checks/push.rs"),
        "the scan finds the files the links cases name: {links:?}"
    );
    for path in &links {
        assert!(
            selected(path, unheld).contains(&Check::LinksSelfTest),
            "{path}"
        );
    }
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
            "crates/kestrike-tools/tests/chaos_receipt_replay/mod.rs",
            "crates/kestrike-tools/tests/pre_push_checks/push.rs",
            "crates/kestrike-tools/tests/scratch_support.rs",
        ]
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
