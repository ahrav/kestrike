use std::fs;
use std::path::Path;

use super::super::admit::{CATALOG as CATALOG_FILE, Checkout, INVENTORY, WORKFLOW};
use super::super::pointer_links::{Judge, Selection, held, record, texts};
use super::super::pointer_sides::Tree;
use super::super::quint_cases::Runner;
use super::super::quint_declaration::QuintDeclaration;
use super::super::row::{Arm, Mutant, Run};
use super::super::row_search_nightly::{SEARCH_NIGHTLY, SEARCH_NIGHTLY_LANE};
use super::super::row_workspace::entries;
use super::super::starts::Starts;
use super::super::unheld::LANE_SCRIPT;
use super::{
    COUNTS, LONG_RUN, LONG_RUN_LANE, Qualified, RERUN_BUILD, TOOLED, TOOLED_CASE, declared, reruns,
};
use crate::environ::Environ;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;

fn own(path: &str) -> String {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(top.join(path)).expect("a file of the checkout reads")
}

/// The recipe of each qualified lane is its hosted job as the checkout's workflow states it. The job's lines up to its
/// first step named `Evidence`, which saves the evidence, are held as they stand, but for the commit that its checkout
/// action is pinned at, and so are the workflow's own keys and the names of its `env` block: a
/// step, a condition, a runner or an environment that either gains fails here until the recipe
/// gives the lane the same. Of the block's names the recipe sets the toolchains, the native
/// install's versions, the color and the two counts; the place of the native install is the
/// caller's, and the others name tools of other lanes.
#[test]
fn the_recipe_is_the_hosted_job_and_neither_it_nor_the_workflow_states_more_for_the_lane() {
    let workflow = own(WORKFLOW);
    for (lane, gate) in [
        (&LONG_RUN_LANE, "Long-run gate"),
        (&SEARCH_NIGHTLY_LANE, "ServeCore search, nightly bounds"),
    ] {
        let name = lane.jobs[0];
        assert_eq!(hosted(&workflow, name), recipe(lane, gate), "{name}");
    }
    let keys = workflow
        .lines()
        .filter(|line| line.starts_with(|first: char| !first.is_whitespace() && first != '#'));
    let keys: Vec<&str> = keys.map(|line| line.split(':').next().unwrap()).collect();
    let known = ["name", "on", "permissions", "concurrency", "env", "jobs"];
    assert_eq!(keys, known, "the workflow's own keys");
    let entries = entries(&workflow).expect("the workflow's values read");
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    let tools = ["CARGO_FUZZ", "LOOM", "HERDTOOLS7", "LLVM", "KANI"];
    let native = ["SPDK_COMMIT", "SPDK_VERSION", "DPDK_COMMIT", "DPDK_VERSION"];
    let places = ["SPDK_PKG_CONFIG_PATH", "CARGO_TERM_COLOR"];
    let known = [
        &["STABLE", "NIGHTLY"][..],
        &tools,
        &native,
        &places,
        &COUNTS,
    ]
    .concat();
    assert_eq!(names, known, "the names of the workflow's env block");
}

/// The lines of the job `name` up to its first step named `Evidence`, without the commit of its checkout action.
fn hosted(workflow: &str, name: &str) -> String {
    let (_, job) = workflow
        .split_once(&format!("\n  {name}:\n"))
        .expect("the workflow holds the job");
    let (job, _) = job
        .split_once("      - name: Evidence\n")
        .expect("the job saves its evidence");
    let (ahead, behind) = job
        .split_once("actions/checkout@")
        .expect("the job checks its commit out");
    let behind = behind.trim_start_matches(|digit: char| digit.is_ascii_hexdigit());
    format!("{ahead}actions/checkout@{behind}")
}

/// The same lines as the recipe of `lane` has them, where the job names the lane's step `gate`.
fn recipe(lane: &Qualified, gate: &str) -> String {
    let name = lane.jobs[0];
    let [lane, summary] = lane.hosted_steps;
    let lane = lane.replacen(" bash ", "\n          bash ", 1);
    let summary = summary.strip_prefix("exec ").expect("the summary's step");
    format!(
        r#"    if: >-
      github.event_name == 'schedule' ||
      github.event_name == 'workflow_dispatch'
    needs: [preflight, workspace]
    runs-on: [self-hosted, linux, x64, kestrike-ci-heavy]
    timeout-minutes: 90
    env:
      EVIDENCE: ${{{{ github.workspace }}}}/evidence
    steps:
      - uses: actions/checkout@
        with:
          persist-credentials: false
      - name: Pinned toolchains
        run: >-
          exec timeout --kill-after=60s 10m
          bash scripts/rust-lane.sh toolchains
      - name: {gate}
        run: >-
          {lane}
      - name: Summary
        if: always()
        run: {summary}
      - name: Obligation receipt and credit
        if: always()
        run: bash scripts/tool.sh verify-receipts credit --job {name} --evidence evidence
"#
    )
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
/// lane's own entry, and in no other lane's, and no case of its controls is. A target that the entry
/// names as the crate, with `-` replaced by `_`, is the package's library, as the lane's script
/// selects it, whatever integration test shares the name.
/// A record whose rerun would show nothing of the lane is refused: one with no case, one whose
/// case's id holds the row's expected text, the one whose test needs tools that the lane's
/// script puts in place, whatever that test's id, each other record that lists that test, alone or
/// behind another and in whatever package and target, each record where the
/// lane runs an integration test that the reproducer takes for
/// the library, and every record under an inventory that gives the lane no target. A live judgment
/// asks for that target alone, ahead of a stored run as well, and for nothing that only a rerun
/// needs. The nightly searches' lane reserves no name, so the same records as its own are each rerun.
#[test]
fn a_record_s_cases_are_rerun_in_the_lane_s_one_target_or_refused_by_name() {
    const LANES: &str = r#"{"qualified": {
        "campaigns": {"crate": "other", "target": "other_it"},
        "long-run": {"crate": "replay", "target": "replay_it"}}}"#;
    const CATALOG: &str = r#"{"records": [
        {"id": "two", "job": "long-run", "tests": ["camp::third", "camp::first"],
         "controls": [{"test": "camp::control", "violation": "the third case is left out"}]},
        {"id": "bare", "job": "long-run", "tests": [], "controls": []},
        {"id": "grace-other-seed-traces-replay", "job": "long-run", "controls": [], "tests": [
         "grace::a_later_name"]},
        {"id": "tooled", "job": "long-run", "controls": [], "tests": [
         "grace::traces_of_sixteen_other_seeds_replay_against_the_grace_words"]},
        {"id": "cites-it-too", "job": "long-run", "controls": [], "tests": ["camp::first",
         "grace::traces_of_sixteen_other_seeds_replay_against_the_grace_words"]},
        {"id": "worded", "job": "long-run", "tests": ["camp::second"], "controls": []}]}"#;
    let scratch = Scratch::new("row-long-run-reruns");
    let top = scratch.0.as_path();
    let environ = Environ::new();
    let taken_in = |lane: &Qualified, inventory: &str, id: &'static str| {
        let checkout = Checkout {
            top,
            quint: Runner::new(Starts::own(top)),
            declaration: QuintDeclaration::new(top),
            catalog: json::parse(&CATALOG.replace(LONG_RUN, lane.jobs[0])).expect("a catalog"),
            committed: Value::Null,
            inventory: json::parse(inventory).expect("an inventory"),
            fuzz: Vec::new(),
            qualified: Vec::new(),
        };
        let judge = Judge {
            ledger: "verification/e/ledger.json",
            project: None,
            row: "e-row",
            job: lane.jobs[0],
            module: None,
            selection: Selection::Record(id),
        };
        let own =
            record(&checkout.catalog, id).unwrap_or_else(|fault| panic!("{}", fault.reason()));
        let job = own.and_then(|own| held(own, "job"));
        assert_eq!(job, Some(&Value::String(lane.jobs[0].into())), "{id}");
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
        let live = lane.planned(&run, false);
        let live = live.map_err(|fault| fault.reason().to_string());
        let own = reruns(lane, &run)
            .map(|tests| tests.iter().map(named).collect::<Vec<_>>())
            .map_err(|fault| fault.reason().to_string());
        (live, own)
    };
    let taken = |inventory: &str, id| taken_in(&LONG_RUN_LANE, inventory, id);
    let two = [
        "replay replay_it camp::third",
        "replay replay_it camp::first",
    ];
    let planned = (Ok(Ok(None)), Ok(two.map(str::to_owned).to_vec()));
    assert_eq!(taken(LANES, "two"), planned);
    let nightly = LANES.replace("\"campaigns\"", "\"search-nightly\"");
    for (id, tests) in [
        ("two", &["camp::third", "camp::first"][..]),
        (TOOLED, &["grace::a_later_name"]),
        ("tooled", &[TOOLED_CASE]),
        ("cites-it-too", &["camp::first", TOOLED_CASE]),
    ] {
        let own = tests.iter().map(|test| format!("other other_it {test}"));
        assert_eq!(
            taken_in(&SEARCH_NIGHTLY_LANE, &nightly, id),
            (Ok(Ok(None)), Ok(own.collect())),
            "{id}"
        );
    }
    let untargeted = LANES.replace(r#", "target": "replay_it""#, "");
    let named = |entry: &str| LANES.replace(r#""crate": "replay", "target": "replay_it""#, entry);
    for (entry, package) in [
        (r#""crate": "replay", "target": "replay""#, "replay"),
        (r#""crate": "re-play", "target": "re_play""#, "re-play"),
    ] {
        let own = ["camp::third", "camp::first"].map(|test| format!("{package} lib {test}"));
        assert_eq!(
            taken(&named(entry), "two"),
            (Ok(Ok(None)), Ok(own.to_vec()))
        );
    }
    for (package, target) in [
        ("replay", "replay_it"),
        ("kestrike", "sim_worker"),
        ("kestrike", "other_it"),
        ("other", "sim_worker"),
    ] {
        let lanes = named(&format!(r#""crate": "{package}", "target": "{target}""#));
        let own = ["camp::third", "camp::first"].map(|test| format!("{package} {target} {test}"));
        assert_eq!(taken(&lanes, "two"), (Ok(Ok(None)), Ok(own.to_vec())));
        for id in ["tooled", "cites-it-too"] {
            let (live, refused) = taken(&lanes, id);
            assert_eq!(live, Ok(Ok(None)), "{package} {target}: {id}");
            let refused = refused.expect_err(id);
            assert!(
                refused.contains("a name that is reserved"),
                "{package} {target}: {refused}"
            );
        }
    }
    let library = named(r#""crate": "replay", "target": "lib""#);
    assert_ne!(untargeted, LANES);
    for (inventory, id, ground) in [
        (LANES, "bare", "holds no test to rerun"),
        (
            LANES,
            "worded",
            "is part of the id of the test camp::second",
        ),
        (LANES, TOOLED, "the name is reserved"),
        (
            &library,
            "two",
            "the reproducer takes the word lib as the package's library",
        ),
        (
            &untargeted,
            "two",
            "declares no qualified lane long-run with a crate and a target",
        ),
    ] {
        let (live, refused) = taken(inventory, id);
        let refused = refused.expect_err(ground);
        assert!(refused.contains(ground), "{ground}: {refused}");
        let declared = inventory != untargeted;
        assert_eq!(live, if declared { Ok(Ok(None)) } else { Err(refused) });
    }
    // The checkout's own record and test bear the names that the refusal asks for, so a
    // change of one of them fails here.
    let catalog = json::parse(&own(CATALOG_FILE)).expect("the catalog is JSON");
    let tooled = record(&catalog, TOOLED).unwrap_or_else(|fault| panic!("{}", fault.reason()));
    let tooled = tooled.expect("the catalog holds the record");
    assert_eq!(held(tooled, "job"), Some(&Value::String(LONG_RUN.into())));
    assert!(texts(held(tooled, "tests")).is_some_and(|tests| tests.contains(&TOOLED_CASE)));
    let inventory = json::parse(&own(INVENTORY)).expect("the inventory is JSON");
    for job in [LONG_RUN, SEARCH_NIGHTLY] {
        let named = declared(&inventory, job);
        assert!(named.is_ok(), "{named:?}");
    }
    let lane = held(&inventory, "qualified").and_then(|lanes| held(lanes, LONG_RUN));
    let Some(Value::Array(rows)) = lane.and_then(|lane| held(lane, "rows")) else {
        panic!("the lane declares its rows");
    };
    let mut cases = rows.iter().filter_map(|row| texts(held(row, "tests")));
    assert!(
        cases.any(|cases| cases.contains(&TOOLED_CASE)),
        "{TOOLED_CASE}"
    );
}
