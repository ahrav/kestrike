use std::fs;
use std::path::Path;

use super::super::admit::{Checkout, WORKFLOW};
use super::super::pointer_links::{Judge, Selection};
use super::super::pointer_sides::Tree;
use super::super::quint_cases::Runner;
use super::super::quint_declaration::QuintDeclaration;
use super::super::row::{Mutant, Run};
use super::super::row_workspace::{entries, pin};
use super::super::starts::Starts;
use super::super::unheld::LANE_SCRIPT;
use super::{COUNTS, LONG_RUN, RERUN_BUILD, reruns, steps};
use crate::environ::Environ;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

fn own(path: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(top.join(path)).expect("a file of the checkout reads")
}

/// The hosted job states its lane, its summary and its receipt step in that order, and the
/// recipe is the first two as the job's own text holds them, each behind its `run:`. The
/// workflow states both counts that the recipe sets, once and in a form the reader takes.
#[test]
fn the_recipe_is_the_checkout_s_own_two_steps_ahead_of_the_receipt_step() {
    let workflow = own(WORKFLOW);
    let [lane, summary] = steps(&workflow).unwrap_or_else(|fault| panic!("{}", fault.reason()));
    let (_, job) = workflow
        .split_once("\n  long-run:\n")
        .expect("the workflow holds the job");
    let job = job.split("\n  loom:\n").next().unwrap_or_default();
    let words: Vec<&str> = job.split_whitespace().collect();
    let words = words.join(" ");
    let receipt =
        "run: bash scripts/tool.sh verify-receipts credit --job long-run --evidence evidence";
    let mut rest = words.as_str();
    for step in [
        format!("run: >- {lane} - name:"),
        format!("run: {summary} - name:"),
        receipt.to_owned(),
    ] {
        let (_, behind) = rest
            .split_once(&step)
            .unwrap_or_else(|| panic!("the job holds, in order: {step}"));
        rest = behind;
    }
    let stated = entries(&workflow).expect("the workflow's values read");
    for name in COUNTS {
        assert!(pin(&stated, name).is_ok(), "the workflow states {name}");
    }
}

/// A workflow whose job is not the recipe that the hosted run takes gives none: each change of
/// one line is refused by its own ground, and the workflow without the change is read. A line that
/// opens with `#` inside the folded command is part of its text, as YAML reads it, so the shell
/// starts no lane under it here as it starts none in the hosted job.
#[test]
fn a_job_that_states_no_recipe_of_the_two_steps_is_refused_by_its_ground() {
    const STATED: &str = "env:
  STABLE: \"1\"
jobs:
  workspace:
    env:
      CARGO_BUILD_JOBS: \"2\"
    steps:
      - run: bash scripts/rust-lane.sh workspace
  long-run:
    # The lane of the long runs.
    env:
      EVIDENCE: evidence
    steps:
      - name: Lane
        run: >-
          timeout 70m
          bash scripts/rust-lane.sh long-run

        timeout-minutes: 80
      - name: Summary
        run: bash scripts/rust-lane.sh summary long-run
  loom:
    env:
      RUST_TEST_THREADS: \"1\"
    steps:
      - run: bash scripts/rust-lane.sh loom route_model
";
    let lane = "timeout 70m bash scripts/rust-lane.sh long-run";
    let summary = "bash scripts/rust-lane.sh summary long-run";
    let read = steps(STATED).unwrap_or_else(|fault| panic!("{}", fault.reason()));
    assert_eq!(read, [lane, summary]);
    let folded =
        "        run: >-\n          timeout 70m\n          bash scripts/rust-lane.sh long-run\n";
    let own = format!("        run: {summary}\n");
    let swapped = STATED
        .replace(folded, "        run: SUMMARY\n")
        .replace(&own, &format!("        run: {lane}\n"))
        .replace("SUMMARY", summary);
    let changed = |old: &str, new: &str| {
        assert_eq!(STATED.matches(old).count(), 1, "{old:?} stands once");
        STATED.replace(old, new)
    };
    let value = |line: &str| changed("      EVIDENCE: evidence\n", line);
    let noted = changed("timeout 70m\n", "timeout 70m\n          # the runner\n");
    let noted = steps(&noted).unwrap_or_else(|fault| panic!("{}", fault.reason()));
    assert_eq!(
        noted[0],
        "timeout 70m # the runner bash scripts/rust-lane.sh long-run"
    );
    let given = "gives a step what the recipe does not run under";
    let no_lane = "states 0 steps that end in `bash scripts/rust-lane.sh long-run`";
    let no_summary = "states 0 steps that end in `bash scripts/rust-lane.sh summary long-run`";
    for (workflow, ground) in [
        (
            changed("  long-run:\n", "  long-runs:\n"),
            "holds 0 of them, not one",
        ),
        (
            changed("  loom:\n", "  long-run:\n"),
            "holds 2 of them, not one",
        ),
        (value("      CARGO_BUILD_JOBS: \"8\"\n"), given),
        (
            value("      EVIDENCE: evidence\n      RUSTFLAGS: -g\n"),
            given,
        ),
        (
            value("      EVIDENCE: evidence\n# A note.\n      RUST_TEST_THREADS: \"1\"\n"),
            given,
        ),
        (
            value("      EVIDENCE: evidence\n    env: {RUST_TEST_THREADS: \"2\"}\n"),
            given,
        ),
        (
            changed("    env:\n      EVIDENCE: evidence\n", "    env: *heavy\n"),
            given,
        ),
        (
            changed(
                "    env:\n      EVIDENCE: evidence\n",
                "    \"env\" :\n      RUSTFLAGS: -g\n",
            ),
            given,
        ),
        (
            changed(
                "      - name: Lane\n",
                "      - name: Lane\n        env:\n          CARGO_BUILD_JOBS: \"1\"\n",
            ),
            given,
        ),
        (
            changed(
                "      - name: Lane\n",
                "      - run: echo RUST_TEST_THREADS=2 >> \"$GITHUB_ENV\"\n      - name: Lane\n",
            ),
            given,
        ),
        (
            changed(
                "      - name: Lane\n",
                "      - name: Lane\n        working-directory: crates\n",
            ),
            given,
        ),
        (
            changed(
                "      - name: Lane\n",
                "      - name: Lane\n        shell: bash -l {0}\n",
            ),
            given,
        ),
        (
            changed(
                "    env:\n      EVIDENCE: evidence\n",
                "    container: image\n    env:\n      EVIDENCE: evidence\n",
            ),
            given,
        ),
        (
            changed(
                "      - name: Lane\n",
                "      - run: echo /opt/x >> \"$GITHUB_PATH\"\n      - name: Lane\n",
            ),
            given,
        ),
        (
            changed("timeout 70m", "timeout ${{ env.LIMIT }}"),
            "states a step with an expression",
        ),
        (
            changed("timeout 70m", "timeout $LIMIT"),
            "states a step with an expression",
        ),
        (changed("run: >-", "run: |"), no_lane),
        (changed("timeout 70m\n", "timeout 70m\n\n"), no_lane),
        (
            changed("timeout 70m\n", "timeout 70m\n          \n"),
            no_lane,
        ),
        (changed("timeout 70m\n", "timeout 70m\n  "), no_lane),
        (
            changed(&own, &format!("{own}          || true\n")),
            no_summary,
        ),
        (
            changed(
                &own,
                "        run: bash scripts/rust-lane.sh summary loom\n",
            ),
            no_summary,
        ),
        (
            changed(&own, &format!("{own}      - run: {summary}\n")),
            "states 2 steps that end in `bash scripts/rust-lane.sh summary long-run`",
        ),
        (swapped, "states the lane's summary ahead of the lane"),
    ] {
        let refused = steps(&workflow).err();
        let reason = refused.map(|fault| fault.reason().to_string());
        let reason = reason.unwrap_or_else(|| panic!("{ground}: the workflow is read"));
        assert!(reason.contains(ground), "{ground}: {reason}");
    }
}

/// The watchdog of a rerun is the limit that the lane's script gives the lane's whole run, so no
/// case is cut in a rerun that the lane itself would have let end.
#[test]
fn the_watchdog_of_a_rerun_is_the_lane_script_s_limit_of_the_lane_s_run() {
    let script = own(LANE_SCRIPT);
    let (_, qualified) = script
        .split_once("\nqualified() {\n")
        .expect("the script holds the lanes' function");
    let (qualified, _) = qualified.split_once("\n}\n").expect("the function ends");
    let (_, limit) = qualified
        .split_once("\n  judge ")
        .expect("the lane's run has a limit");
    let (limit, words) = limit.split_once(' ').expect("the lane's words");
    assert!(
        words.starts_with("--cfg qualified --module \"$lane\""),
        "{words}"
    );
    let minutes = limit
        .strip_suffix('m')
        .and_then(|limit| limit.parse::<u32>().ok());
    let seconds = (minutes.expect("a limit in minutes") * 60).to_string();
    assert_eq!(RERUN_BUILD.reproducer_words, ["--watchdog", &seconds]);
}

/// A record's cases are rerun in the record's order under the package and the target of the
/// lane's own entry, and in no other lane's. A record whose rerun would show nothing of the
/// lane is refused: one with no case, one whose case's id holds the row's expected text, and
/// every record under an inventory that gives the lane no target.
#[test]
fn a_record_s_cases_are_rerun_in_the_lane_s_one_target_or_refused_by_name() {
    const LANES: &str = r#"{"qualified": {
        "campaigns": {"crate": "other", "target": "other_it"},
        "long-run": {"crate": "replay", "target": "replay_it"}}}"#;
    const CATALOG: &str = r#"{"records": [
        {"id": "two", "job": "long-run", "tests": ["camp::third", "camp::first"], "controls": []},
        {"id": "bare", "job": "long-run", "tests": [], "controls": []},
        {"id": "worded", "job": "long-run", "tests": ["camp::second"], "controls": []}]}"#;
    let scratch = Scratch::new("row-long-run-reruns");
    let top = scratch.0.as_path();
    let environ = Environ::new();
    let taken = |inventory: &str, id: &'static str| {
        let checkout = Checkout {
            top,
            quint: Runner::new(Starts::own(top)),
            declaration: QuintDeclaration::new(top),
            catalog: json::parse(CATALOG).expect("a catalog"),
            committed: Value::Null,
            inventory: json::parse(inventory).expect("an inventory"),
            fuzz: Vec::new(),
            qualified: Vec::new(),
        };
        let judge = Judge {
            ledger: "verification/e/ledger.json",
            project: None,
            row: "e-row",
            job: LONG_RUN,
            module: None,
            selection: Selection::Record(id),
        };
        let run = Run {
            top,
            environ: &environ,
            checkout: &checkout,
            commit: "0123456789abcdef0123456789abcdef01234567",
            side: Tree::new(top, &environ).at("0123456789abcdef0123456789abcdef01234567"),
            judge: &judge,
            mutant: Mutant {
                path: "crates/replay/src/lib.rs",
                old: "a",
                new: "b",
                expect: "second",
            },
            reported: None,
        };
        let named =
            |rerun: &super::Rerun<'_>| format!("{} {} {}", rerun.package, rerun.target, rerun.test);
        reruns(&run)
            .map(|tests| tests.iter().map(named).collect::<Vec<_>>())
            .map_err(|fault| fault.reason().to_string())
    };
    let two = [
        "replay replay_it camp::third",
        "replay replay_it camp::first",
    ];
    assert_eq!(taken(LANES, "two"), Ok(two.map(str::to_owned).to_vec()));
    let untargeted = LANES.replace(r#", "target": "replay_it""#, "");
    assert_ne!(untargeted, LANES);
    for (inventory, id, ground) in [
        (LANES, "bare", "holds no test to rerun"),
        (
            LANES,
            "worded",
            "is part of the id of the test camp::second",
        ),
        (
            &untargeted,
            "two",
            "declares no qualified lane long-run with a crate and a target",
        ),
    ] {
        let refused = taken(inventory, id).expect_err(ground);
        assert!(refused.contains(ground), "{ground}: {refused}");
    }
}
