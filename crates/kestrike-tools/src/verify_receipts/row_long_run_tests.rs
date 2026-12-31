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

/// A workflow whose job is not the recipe that the hosted run takes gives none, by its own
/// ground: a line of the job that the reader does not know, a command that is more than plain
/// words, a step beside the job's own four, and a job with not one step of each of the two or
/// with the two in the other order. The workflow without the change is read, and so is one with
/// a note among the values of its `env`.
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
    needs:
      - workspace
    env:
      EVIDENCE: evidence
    steps:
      - uses: actions/checkout@v4
        with:
          persist-credentials: false
      - run: bash scripts/rust-lane.sh toolchains
      - name: Lane
        run: >-
          timeout 70m
          bash scripts/rust-lane.sh long-run

        timeout-minutes: 80
      - name: Summary
        if: always()
        run: bash scripts/rust-lane.sh summary long-run
  loom:
    env:
      RUST_TEST_THREADS: \"1\"
    steps:
      - run: bash scripts/rust-lane.sh loom route_model
";
    let lane = "timeout 70m bash scripts/rust-lane.sh long-run";
    let summary = "bash scripts/rust-lane.sh summary long-run";
    let receipt = "bash scripts/tool.sh verify-receipts credit --job long-run --evidence evidence";
    let heavy = "    env:\n      RUSTFLAGS: -g\n";
    let changed = |old: &str, new: &str| {
        assert_eq!(STATED.matches(old).count(), 1, "{old:?} stands once");
        STATED.replace(old, new)
    };
    let noted = "      # A note.\n      EVIDENCE: evidence\n";
    for workflow in [
        STATED.to_owned(),
        changed("      EVIDENCE: evidence\n", noted),
    ] {
        let read = steps(&workflow).unwrap_or_else(|fault| panic!("{}", fault.reason()));
        assert_eq!(read, [lane, summary]);
    }
    let folded =
        "        run: >-\n          timeout 70m\n          bash scripts/rust-lane.sh long-run\n";
    let own = format!("        run: {summary}\n");
    let swapped = STATED
        .replace(folded, "        run: SUMMARY\n")
        .replace(&own, &format!("        run: {lane}\n"))
        .replace("SUMMARY", summary);
    let line = "is none that the recipe knows";
    let words = "states a step whose command is more than plain words";
    let step = "states a step that the lane's recipe does not know";
    let two = "states 2 steps that end in `bash scripts/rust-lane.sh summary long-run`";
    let no_lane = "states 0 steps that end in `bash scripts/rust-lane.sh long-run`";
    let value = |text: &str, ground| (changed("      EVIDENCE: evidence\n", text), ground);
    let block = |text: &str| (changed("    env:\n      EVIDENCE: evidence\n", text), line);
    let ahead = |text: &str, ground| {
        let lane = "      - name: Lane\n";
        (changed(lane, &format!("{text}{lane}")), ground)
    };
    let within = |text: &str| {
        let lane = "      - name: Lane\n";
        (changed(lane, &format!("{lane}{text}")), line)
    };
    let last = |text: &str, ground| (changed(&own, text), ground);
    let long = "        run: >-\n          timeout 70m\n";
    for (workflow, ground) in [
        (
            changed("  long-run:\n", "  long-runs:\n"),
            "holds 0 of them, not one",
        ),
        (
            changed("  loom:\n", "  long-run:\n"),
            "holds 2 of them, not one",
        ),
        value("      CARGO_BUILD_JOBS: \"8\"\n", line),
        value("      EVIDENCE: evidence\n      RUSTFLAGS: -g\n", line),
        value(
            "      EVIDENCE: evidence\n# A note.\n      RUST_TEST_THREADS: \"1\"\n",
            line,
        ),
        value(
            "      EVIDENCE: evidence\n    env: {RUST_TEST_THREADS: \"2\"}\n",
            line,
        ),
        block("    env: *heavy\n"),
        block("    env: *heavy\n      EVIDENCE: evidence\n"),
        block("    \"env\" :\n      RUSTFLAGS: -g\n"),
        block("    container: image\n"),
        block("    defaults: {run: {working-directory: crates}}\n"),
        within("        env:\n          CARGO_BUILD_JOBS: \"1\"\n"),
        within("        working-directory: crates\n"),
        within("        shell: bash -l {0}\n"),
        within("        if: false\n"),
        ahead("      - {name: Note, shell: sh, run: 'true'}\n", line),
        ahead("      - uses: actions/setup-python@v5\n", line),
        ahead(
            "      - run: echo RUST_TEST_THREADS=2 >> \"$GITHUB_ENV\"\n",
            words,
        ),
        ahead(
            "      - run: echo RUST_TEST_THREADS=2 >> \"${{ github.env }}\"\n",
            words,
        ),
        ahead("      - run: bash scripts/other.sh\n", step),
        within("\t\n"),
        (
            changed("          timeout 70m\n", "          timeout 70m\u{a0}\n"),
            line,
        ),
        (
            changed(
                "          timeout 70m\n",
                "          timeout 70m\n          \tnice\n",
            ),
            line,
        ),
        (
            changed(
                "      - name: Lane\n",
                "      - name: Lane\r        env:\r          RUSTFLAGS: -g\n",
            ),
            line,
        ),
        ahead(&format!("      - run: {receipt} > Cargo.lock\n"), words),
        ahead(
            "      - run: BASH_ENV=other.sh bash scripts/rust-lane.sh toolchains\n",
            step,
        ),
        ahead(
            "      - run: env LIMIT=9m bash scripts/rust-lane.sh toolchains\n",
            step,
        ),
        ahead(
            "      - run: bash scripts/other.sh bash scripts/rust-lane.sh toolchains\n",
            step,
        ),
        ahead(
            "      - run: exec 9m/run bash scripts/rust-lane.sh toolchains\n",
            step,
        ),
        ahead(
            "      - run: LIMIT=bash scripts/rust-lane.sh toolchains\n",
            step,
        ),
        ahead("      - run: bash scripts/rust-lane.sh loom\n", step),
        (changed("timeout 70m", "timeout ${{ env.LIMIT }}"), words),
        (changed("timeout 70m", "timeout $LIMIT"), words),
        (changed("timeout 70m", "timeout `cat limit`"), words),
        (
            changed("timeout 70m\n", "timeout 70m\n          # the runner\n"),
            words,
        ),
        (changed("run: >-", "run: |"), line),
        (changed("timeout 70m\n", "timeout 70m\n\n"), line),
        (changed("timeout 70m\n", "timeout 70m\n          \n"), line),
        (changed("timeout 70m\n", "timeout 70m\n  "), line),
        (
            changed(
                &format!("{long}          bash scripts/rust-lane.sh long-run\n"),
                "        run: bash scripts/rust-lane.sh toolchains\n",
            ),
            no_lane,
        ),
        last(&format!("{own}          || true\n"), line),
        last(
            "        run: bash scripts/rust-lane.sh summary loom\n",
            step,
        ),
        last(&format!("        run: !!str {summary}\n"), line),
        last(&format!("        run: &told {summary}\n"), line),
        last(&format!("        run: {summary} # {summary}\n"), words),
        last(
            &format!(
                "        run: |\n          cat <<END\n          run: {summary}\n          END\n"
            ),
            line,
        ),
        last(&format!("{own}      - run: {summary}\n"), two),
        last(&format!("{own}        name: \"Own\ntext\"\n{heavy}"), line),
        last(
            &format!("{own}    needs: [workspace,\npreflight]\n{heavy}"),
            line,
        ),
        last(
            &format!("{own}    runs-on: {{group: heavy,\nlabels: x64}}\n{heavy}"),
            line,
        ),
        (swapped, "states the lane's summary ahead of the lane"),
    ] {
        let refused = steps(&workflow).err();
        let reason = refused.map(|fault| fault.reason().to_string());
        let reason = reason.unwrap_or_else(|| panic!("{ground}: the workflow is read: {workflow}"));
        assert!(reason.contains(ground), "{ground}: {reason}: {workflow}");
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
