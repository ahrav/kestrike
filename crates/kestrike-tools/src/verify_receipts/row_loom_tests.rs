use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use super::super::admit::{Checkout, WORKFLOW};
use super::super::command::Judged;
use super::super::credit::Refused;
use super::super::pointer_links::{Judge, Selection};
use super::super::pointer_sides::Tree;
use super::super::quint_cases::Runner;
use super::super::quint_declaration::QuintDeclaration;
use super::super::row::{Arm, Mutant, Run, verdict};
use super::super::row_copy::Scratch as ScratchCopy;
use super::super::row_copy_tests::Temporary;
use super::super::row_receipt::Outcome;
use super::super::row_workspace::unlocked;
use super::super::starts::Starts;
use super::super::unheld::LANE_SCRIPT;
use super::{
    BEHIND_THE_LANE, Build, HOSTED_STEPS, LANE_ENVIRONMENT_RECORD, LIBRARY, Loom, RERUN_BUILD,
    Rerun, WORKFLOW_VALUES, bound, bracketed, configured, library, overridden, rerun, reruns,
};
use crate::environ::{self, Environ};
use crate::json::{self, Text, Value};
use crate::measurement_frame::tracked_tree::{self, commit, repository};
use crate::ownership::foreign_toolchain_paths;
use crate::paths::tests::Scratch;
use crate::temp_dir::make_temp_dir;

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
const MODULE: &str = "route_model";
const PASSING: &str = "net::route_model::a_read_takes_one_binding";
const CONTROL: &str = "net::route_model::negative_control_a_read_tears";
const SEARCH: &str = "search loom v0.7.2: no LOOM_ variable in the lane's environment";
/// `EMPTY_RECORD` is the SHA-256 digest of an empty `loom-env.txt`.
const EMPTY_RECORD: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const KEPT_VARIABLE: &str = "LOOM_MAX_PERMUTATIONS=1\n";
/// `KEPT_RECORD` is the SHA-256 digest of [`KEPT_VARIABLE`].
const KEPT_RECORD: &str = "167e19fc515ff65d72df0532cdb3e8be91a15575acce7e17c2134dce51388f6e";

fn inventory() -> Value {
    let text = r#"{"loom": {"route_model": {"target": "replay"}, "twice_model": {"target": "shared"},
        "bare_model": {}},
        "ordinary": {"replay": {"targets": ["replay", "shared"]}, "other": {"targets": ["shared"]}}}"#;
    json::parse(text).expect("an inventory")
}

fn catalog() -> Value {
    let text = format!(
        r#"{{"records": [
        {{"id": "route-binds", "job": "loom", "module": "{MODULE}", "tests": ["{PASSING}"],
          "controls": [{{"test": "{CONTROL}", "violation": "torn binding"}}]}},
        {{"id": "controls-alone", "job": "loom", "module": "{MODULE}", "tests": [],
          "controls": [{{"test": "{CONTROL}", "violation": "torn binding"}}]}}]}}"#
    );
    json::parse(&text).expect("a catalog")
}

fn checkout(top: &Path) -> Checkout<'_> {
    Checkout {
        top,
        quint: Runner::new(Starts::own(top)),
        declaration: QuintDeclaration::new(top),
        catalog: catalog(),
        committed: Value::Null,
        inventory: inventory(),
        fuzz: Vec::new(),
        qualified: Vec::new(),
    }
}

fn judge(selection: Selection<'static>) -> Judge<'static> {
    Judge {
        ledger: "verification/e/ledger.json",
        project: None,
        row: "e-route-binds",
        job: "loom",
        module: Some(MODULE),
        selection,
    }
}

fn run<'a>(checkout: &'a Checkout<'a>, environ: &'a Environ, judge: &'a Judge<'a>) -> Run<'a> {
    Run {
        top: checkout.top,
        environ,
        checkout,
        commit: COMMIT,
        side: Tree::new(checkout.top, environ).at(COMMIT),
        judge,
        mutant: Mutant {
            path: "crates/replay/src/lib.rs",
            old: "a",
            new: "b",
            expect: "a torn binding",
        },
        reported: None,
    }
}

fn reason<T>(refused: Result<T, super::Fault>) -> String {
    let refused = refused.err().expect("a refusal");
    refused.reason().to_string()
}

#[test]
fn a_row_of_the_loom_lane_ends_in_each_outcome_by_the_lane_s_judgment() {
    let scratch = Scratch::new("row-loom-outcomes");
    let checkout = checkout(&scratch.0);
    let environ = Environ::new();
    let held = |id: &str| {
        let found = super::record(&checkout.catalog, id);
        found.ok().flatten().expect("the fixture's record").clone()
    };
    let refused = |code: &'static str, record: Option<&str>, reason: &str| Refused {
        code,
        record: record.map_or(Value::Null, |record| Value::String(record.into())),
        reason: Value::String(reason.into()),
    };
    let lane = |records: &[&str], refusals: Vec<Refused>| Judged {
        records: records.iter().map(|id| held(id)).collect(),
        refusals,
        receipt: Value::Null,
        imported_sha256: None,
        passed: Vec::new(),
        failed: Vec::new(),
        evidence: std::path::PathBuf::new(),
    };
    let own = judge(Selection::Record("route-binds"));
    let own = run(&checkout, &environ, &own);
    let ends = |shows: &str, lane: Judged, ends: (Outcome, &str, &str)| {
        let ended = verdict(&own, &Loom, &lane, &[], false);
        let ended = ended.unwrap_or_else(|fault| panic!("{shows}: {}", fault.reason()));
        let ended = (ended.outcome, ended.detail.as_str(), ended.said.as_str());
        assert_eq!(ended, ends, "{shows}");
    };
    let credited = format!(
        "route-binds: loom credited at {COMMIT}; {PASSING} ... ok; control {CONTROL} ... ok"
    );
    let judged = lane(&["route-binds"], Vec::new());
    ends("credited", judged, (Outcome::Credited, &credited, ""));
    let missing = format!("control {CONTROL} has no ok outcome");
    let failed = refused("missing-result", Some("route-binds"), &missing);
    let detail = format!("route-binds: loom missing-result: {missing}");
    let judged = lane(&[], vec![failed]);
    ends("mismatch", judged, (Outcome::Mismatch, &detail, ""));
    let stopped = "the run exited 124";
    ends(
        "incomplete",
        lane(&[], vec![refused("timeout", None, stopped)]),
        (Outcome::Incomplete, "route-binds: loom timeout", stopped),
    );
    ends(
        "tool failure",
        lane(&["controls-alone"], Vec::new()),
        (
            Outcome::Failure,
            "route-binds: loom unjudged",
            "the lane's run did not judge the record",
        ),
    );
    let exact = judge(Selection::Exact {
        package: "replay",
        target: "lib",
        tests: vec![PASSING],
    });
    let mut exact = run(&checkout, &environ, &exact);
    exact.reported = Some("replay".to_owned());
    let receipt = format!(r#"{{"executed": ["{PASSING}"]}}"#);
    let ran_under = |target: &str| Judged {
        receipt: json::parse(&receipt).expect("a receipt"),
        passed: vec![(Text::from(target), vec![Text::from(PASSING)])],
        ..lane(&[], Vec::new())
    };
    let ended = |target: &str| {
        let ended = verdict(&exact, &Loom, &ran_under(target), &[], false);
        let ended = ended.unwrap_or_else(|fault| panic!("{}", fault.reason()));
        (ended.outcome, ended.detail)
    };
    let credited = format!("replay lib: loom credited at {COMMIT}; {PASSING} ... ok");
    assert_eq!(ended("replay"), (Outcome::Credited, credited));
    let elsewhere = format!(
        "replay lib: loom missing-result: {PASSING} has no ok outcome under the target replay of the lane's run"
    );
    assert_eq!(ended("shared"), (Outcome::Mismatch, elsewhere));
    assert_eq!(Loom.jobs(), ["loom"]);
    assert!(Loom.exact());
}

#[test]
fn the_search_is_read_from_the_run_s_evidence_and_a_run_that_states_none_gives_no_verdict() {
    let scratch = Scratch::new("row-loom-search");
    let evidence = scratch.0.as_path();
    let bound = |pins: &str, digest: &str| {
        let text = format!(
            r#"{{"inputs": {{"loom-env.txt": "{digest}"}}, "tool": {{"name": "cargo test", "provenance": [{pins}]}}}}"#
        );
        json::parse(&text).expect("a receipt")
    };
    let receipt = |pins: &str| bound(pins, EMPTY_RECORD);
    let pins = r#""- rustc 1.99.0", "- loom v0.7.2", "- release codegen units 16""#;
    let pinned = receipt(pins);
    let unstated = "the lane run states no effective search of Loom, so it gives no verdict: ";
    let refused = |receipt: &Value, why: &str| {
        let reason = reason(Loom.search(evidence, receipt, false));
        assert_eq!(reason, format!("{unstated}{why}"));
    };
    let absent = "the evidence holds no loom-env.txt, in which the lane records the LOOM_ variables its environment kept";
    refused(&pinned, absent);
    let kept = evidence.join(LANE_ENVIRONMENT_RECORD);
    fs::write(&kept, KEPT_VARIABLE).expect("the lane's record");
    let overriding = "loom-env.txt holds a LOOM_ variable that the lane's environment kept, under which Loom searches otherwise than the models set";
    refused(&bound(pins, KEPT_RECORD), overriding);
    fs::write(&kept, "").expect("the lane's record");
    let stored = format!("{SEARCH}; Cargo's env table unread");
    let marker = evidence.join("loom-cargo-env.txt");
    for marked in [None, Some(""), Some("LOOM_MAX_DURATION\n")] {
        if let Some(text) = marked {
            fs::write(&marker, text).expect("a file of the recipe's former name");
        }
        let stated = Loom
            .search(evidence, &pinned, false)
            .expect("a stated search");
        assert_eq!(stated.as_deref(), Some(stored.as_str()), "{marked:?}");
        assert!(!stored.contains("bounds"), "a stored run claims no bounds");
    }
    let unpinned = "the receipt's tool provenance names no one version of Loom, the line `- loom v<version>` of pins.txt";
    for pins in [
        r#""- rustc 1.99.0""#,
        r#""- loom v0.7.2", "- loom v0.7.1""#,
        r#""- loom v""#,
        r#""- loom v0.7.2; /usr/lib""#,
    ] {
        refused(&receipt(pins), unpinned);
    }
    refused(&Value::Null, unpinned);
    let stated = Loom
        .search(evidence, &pinned, true)
        .expect("a stated search");
    let whole =
        format!("{SEARCH}, and none in Cargo's env table ahead of and behind the lane's steps");
    assert_eq!(stated.as_deref(), Some(whole.as_str()));
    fs::remove_file(&kept).expect("the lane's record goes");
    symlink(&marker, &kept).expect("a link at the lane's record");
    let linked = reason(Loom.search(evidence, &pinned, true));
    assert!(linked.ends_with("is a symbolic link"), "{linked}");
}

#[test]
fn a_record_added_replaced_or_cut_short_behind_the_receipt_states_no_search() {
    let scratch = Scratch::new("row-loom-record");
    let evidence = scratch.0.as_path();
    let receipt = |inputs: &str| {
        let text = format!(
            r#"{{"inputs": {inputs}, "tool": {{"name": "cargo test", "provenance": ["- loom v0.7.2"]}}}}"#
        );
        json::parse(&text).expect("a receipt")
    };
    let unstated = "the lane run states no effective search of Loom, so it gives no verdict: ";
    let unbound = "the lane's receipt binds no digest of loom-env.txt, so the record that the evidence holds is none that the receipt's run is held to";
    let changed = "loom-env.txt is not the file whose digest the lane's receipt binds: the record changed behind the receipt";
    let refused = |shows: &str, receipt: &Value, why: &str| {
        let reason = reason(Loom.search(evidence, receipt, false));
        assert_eq!(reason, format!("{unstated}{why}"), "{shows}");
    };
    let kept = evidence.join(LANE_ENVIRONMENT_RECORD);
    fs::write(&kept, "").expect("a record is added");
    for inputs in [r#"{"pins.txt": "0"}"#, "null", r#"["loom-env.txt"]"#] {
        refused("added", &receipt(inputs), unbound);
    }
    let held = receipt(&format!(r#"{{"loom-env.txt": "{KEPT_RECORD}"}}"#));
    fs::write(&kept, KEPT_VARIABLE).expect("the lane's record");
    let aside = evidence.join("aside");
    fs::write(&aside, "").expect("another record");
    fs::rename(&aside, &kept).expect("the record is replaced");
    refused("replaced", &held, changed);
    fs::write(&kept, KEPT_VARIABLE).expect("the lane's record");
    let opened = fs::OpenOptions::new().write(true).open(&kept);
    let cut = opened.and_then(|record| record.set_len(0));
    cut.expect("the record is cut short");
    refused("cut short", &held, changed);
    for digest in [
        "null",
        "7",
        r#""E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855""#,
    ] {
        let other = receipt(&format!(r#"{{"loom-env.txt": {digest}}}"#));
        refused(digest, &other, changed);
    }
    let own = receipt(&format!(r#"{{"loom-env.txt": "{EMPTY_RECORD}"}}"#));
    let stated = Loom.search(evidence, &own, false).expect("a stated search");
    let stored = format!("{SEARCH}; Cargo's env table unread");
    assert_eq!(stated.as_deref(), Some(stored.as_str()));
}

#[test]
fn a_cargo_configuration_that_sets_a_loom_variable_is_refused_ahead_of_the_lane() {
    let config = |env: &str| json::parse(&format!(r#"{{"build": {{}}{env}}}"#)).expect("a table");
    let set = config(
        r#", "env": {"RUST_LOG": "x", "LOOM_MAX_PERMUTATIONS": {"value": "1"}, "LOOM_LOG": "1"}"#,
    );
    let refused = overridden(&set).expect("a refusal");
    assert!(
        refused.starts_with("a Cargo configuration file in effect for the scratch copy sets 'LOOM_LOG', 'LOOM_MAX_PERMUTATIONS' in its env table"),
        "{refused}"
    );
    assert_eq!(overridden(&config("")), None);
    assert_eq!(overridden(&config(r#", "env": {"RUST_LOG": "x"}"#)), None);
    let formless = overridden(&config(r#", "env": "LOOM_LOG=1""#)).expect("a refusal");
    assert!(formless.contains("reads as no table"), "{formless}");
}

#[test]
fn a_module_s_library_is_the_one_package_that_lists_its_declared_target() {
    let inventory = inventory();
    assert_eq!(library(&inventory, MODULE), Ok(("replay", "replay")));
    let twice = "2 packages of scripts/test-inventory.json list the target shared of the Loom module twice_model, not one";
    assert_eq!(library(&inventory, "twice_model"), Err(twice.to_owned()));
    for module in ["bare_model", "no_model"] {
        let undeclared =
            format!("scripts/test-inventory.json declares no Loom module {module} with a target");
        assert_eq!(library(&inventory, module), Err(undeclared));
        assert!(library(&Value::Null, module).is_err());
    }
}

#[test]
fn a_judge_is_bound_to_the_module_s_package_and_library_by_cargo_s_metadata() {
    let listing = |library: &str| {
        let text = format!(
            r#"{{"packages": [{{"name": "replay", "targets": [
            {{"name": "{library}", "kind": ["lib"], "test": true}},
            {{"name": "replay_it", "kind": ["test"], "test": true}}]}}]}}"#
        );
        json::parse(&text).expect("Cargo's metadata")
    };
    let own = bound(&listing("replay"), "replay", "replay", MODULE);
    assert_eq!(own.ok().as_deref(), Some("replay"));
    let renamed = reason(bound(&listing("replayed"), "replay", "replay", MODULE));
    assert_eq!(
        renamed,
        "the library of the package replay reports its tests under the name replayed at the judged commit, and scripts/test-inventory.json declares the target replay for the Loom module route_model"
    );
    let absent = reason(bound(&listing("replay"), "other", "replay", MODULE));
    assert!(
        absent.contains("cargo metadata lists no package other"),
        "{absent}"
    );
    let scratch = Scratch::new("row-loom-plan");
    let checkout = checkout(&scratch.0);
    let environ = Environ::new();
    for (package, target) in [("other", "lib"), ("replay", "replay_it")] {
        let judge = judge(Selection::Exact {
            package,
            target,
            tests: vec![PASSING],
        });
        let refused = reason(Loom.planned(&run(&checkout, &environ, &judge), false));
        let named =
            format!("names --package replay --target lib, and this one names {package} {target}");
        assert!(refused.ends_with(&named), "{refused}");
    }
    let record = judge(Selection::Record("route-binds"));
    let planned = Loom.planned(&run(&checkout, &environ, &record), false);
    assert_eq!(
        planned.ok(),
        Some(Ok(None)),
        "a record's plan starts no child"
    );
}

#[test]
fn a_rerun_builds_as_the_lane_does_and_starts_under_no_loom_variable() {
    let mut environ: Environ = [
        ("LOOM_MAX_PERMUTATIONS", "1"),
        ("LOOM_CHECKPOINT_FILE", "x"),
        ("CARGO_ENCODED_RUSTFLAGS", "--cfg\u{1f}other"),
        ("RUSTFLAGS", "--cfg other"),
        ("PATH", "/usr/bin"),
    ]
    .map(|(name, value)| (OsString::from(name), OsString::from(value)))
    .into();
    (RERUN_BUILD.lane_variables)(&mut environ);
    let held: Vec<(&str, &str)> = environ
        .iter()
        .map(|(name, value)| (name.to_str().unwrap(), value.to_str().unwrap()))
        .collect();
    assert_eq!(held, [("PATH", "/usr/bin"), ("RUSTFLAGS", "--cfg loom")]);
    assert_eq!(environ::get(&environ, "LOOM_MAX_PERMUTATIONS"), None);
    assert_eq!(
        RERUN_BUILD.reproducer_words,
        ["--release", "--watchdog", "3600"]
    );
    let scratch = Scratch::new("row-loom-reruns");
    let checkout = checkout(&scratch.0);
    let caller = Environ::new();
    let record = judge(Selection::Record("route-binds"));
    let tests = reruns(&run(&checkout, &caller, &record), "replay").expect("a record's tests");
    let tests: Vec<_> = tests
        .iter()
        .map(|rerun| (rerun.package, rerun.target, rerun.test))
        .collect();
    assert_eq!(tests, [("replay", "lib", PASSING)]);
    let bare = judge(Selection::Record("controls-alone"));
    let unplanned = reason(Loom.planned(&run(&checkout, &caller, &bare), true));
    assert!(unplanned.ends_with("holds no test to rerun, so no run of it rejects a mutant"));
    let none = reason(reruns(&run(&checkout, &caller, &bare), "replay"));
    assert!(
        none.ends_with("holds no test to rerun, so no run of it rejects a mutant"),
        "{none}"
    );
}

#[test]
fn the_recipe_is_the_loom_job_s_steps_under_the_workflow_s_own_values() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = fs::read_to_string(top.join(WORKFLOW)).expect("the hosted workflow reads");
    let (shared, jobs) = workflow
        .split_once("\njobs:\n")
        .expect("the workflow's jobs");
    for name in WORKFLOW_VALUES {
        assert!(
            shared.contains(&format!("\n  {name}: \"")),
            "the workflow states {name}"
        );
    }
    let (_, job) = jobs.split_once("\n  loom:\n").expect("the loom job");
    let job = job.split("\n  fuzz:\n").next().unwrap_or_default();
    for name in ["CARGO_BUILD_JOBS", "RUST_TEST_THREADS"] {
        assert!(
            !job.contains(name),
            "the loom job sets {name} over the workflow's value"
        );
    }
    let words = job.split_whitespace().collect::<Vec<_>>().join(" ");
    let step = |step: &str| step.replace("\"$1\"", "\"$MODULE\"");
    let summary = step(
        HOSTED_STEPS[1]
            .strip_prefix("exec ")
            .expect("the summary step"),
    );
    let receipt = "run: >- bash scripts/tool.sh verify-receipts credit --job loom --module \"$MODULE\" --evidence evidence";
    let mut rest = words.as_str();
    for held in [
        format!("run: >- {}", step(HOSTED_STEPS[0])),
        format!("run: {summary}"),
        receipt.to_owned(),
    ] {
        let (_, behind) = rest
            .split_once(&held)
            .unwrap_or_else(|| panic!("the loom job holds, in order: {held}"));
        rest = behind;
    }
}

#[test]
fn the_cargo_configuration_is_read_ahead_of_the_lane_and_again_behind_its_steps() {
    let ran = |readings: &[bool], stopped: Option<&str>| {
        let (mut asked, mut started) = (Vec::new(), false);
        let ended = bracketed(
            |at| {
                asked.push(at.to_owned());
                match readings[asked.len() - 1] {
                    true => Ok(()),
                    false => Err(super::refusal(format!("{at}: a LOOM_ entry"))),
                }
            },
            || {
                started = true;
                Ok(stopped.map(str::to_owned))
            },
        );
        let ended = ended.map_err(|refused| refused.reason().to_string());
        (ended, asked.len(), started)
    };
    assert_eq!(ran(&[true, true], None), (Ok(None), 2, true));
    let behind = format!("{BEHIND_THE_LANE}: a LOOM_ entry");
    assert_eq!(ran(&[true, false], None), (Err(behind), 2, true));
    let ahead = "no lane run: a LOOM_ entry".to_owned();
    assert_eq!(ran(&[false, true], None), (Err(ahead), 1, false));
    let stopped = Some("signal 15 stopped the lane's run");
    let interrupted = Ok(stopped.map(str::to_owned));
    assert_eq!(ran(&[true, false], stopped), (interrupted, 1, true));
}

/// A mutant's rerun of the Loom lane starts neither of the workspace lane's two builds of
/// library tests. The Loom rerun's words for the reproducer name no selection over the
/// workspace's packages, so the reproducer builds the test's own package alone, under the
/// lane's `--cfg loom`: the two builds would compile the kernel library's and the tools
/// library's tests under that flag ahead of the rerun, and end the row at exit 2 where either
/// failed to build. The case drives `rerun` in a copy of a commit whose lane script states the
/// two selections, with a stand-in Cargo first on the search path that adds the words of each
/// call to the file `selections` of the build directory. Under the Loom arm's own build no
/// such file stands and the run reaches the reproducer; under a build whose words name the
/// workspace's selection, the control, the file holds the lane's two builds in the lane's
/// order. The reproducer is the test executable itself, which takes none of the reproducer's
/// words and gives no verdict, so each run ends in that refusal. A `rerun` that builds the
/// selections wherever a test of the selection is a library's writes the file under the Loom
/// arm's build as well.
#[test]
fn a_rerun_under_the_loom_arm_s_build_starts_neither_of_the_workspace_lane_s_two_builds() {
    let script = "library=(--exclude replay-guest --exclude replay-step)\n\
                  tools_library=(--exclude replay-step)\n";
    let workflow = "env:\n  STABLE: \"1.99.0\"\n\njobs:\n  workspace:\n";
    let source: &[u8] = b"pub fn held() -> u8 {\n    7\n}\n";
    let repository = repository(
        "row-loom-rerun",
        &[
            ("crates/replay/src/lib.rs", source),
            (WORKFLOW, workflow.as_bytes()),
            (LANE_SCRIPT, script.as_bytes()),
        ],
    );
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let Some(scratch) = Temporary::private("row-loom-rerun-tmp-") else {
        return;
    };
    let tools = Scratch::new("row-loom-rerun-tools");
    let cargo = tools.0.join("cargo");
    let stand_in = "#!/bin/sh\nmkdir -p \"$CARGO_TARGET_DIR\" || exit 9\n\
                    printf '%s\\n' \"$*\" >> \"$CARGO_TARGET_DIR/selections\"\n";
    fs::write(&cargo, stand_in).expect("the stand-in Cargo is written");
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).expect("it is executable");
    let mut environ = tracked_tree::environ();
    environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    let mut path = tools.0.clone().into_os_string();
    if let Some(caller) = environ::get(&environ, "PATH").cloned() {
        path.push(":");
        path.push(caller);
    }
    environ::set(&mut environ, "PATH", path);
    let checkout = checkout(top);
    let judge = judge(Selection::Record("route-binds"));
    let run = Run {
        top,
        environ: &environ,
        checkout: &checkout,
        commit: &head,
        side: Tree::new(top, &environ).at(&head),
        judge: &judge,
        mutant: Mutant {
            path: "crates/replay/src/lib.rs",
            old: "7",
            new: "8",
            expect: "a torn binding",
        },
        reported: None,
    };
    let tests = [Rerun {
        package: "replay",
        target: LIBRARY,
        test: PASSING,
    }];
    let workspace = Build {
        reproducer_words: &["--workspace"],
        lane_variables: |_| {},
    };
    let built = |build: &Build| {
        let mut selections = None;
        let ended = ScratchCopy::within(top, &environ, &head, |copy| {
            let ended = rerun(&run, copy, &tests, build);
            let written = copy.beside("target").join("selections");
            selections = Some(fs::read_to_string(written).ok());
            ended.map(|_| ())
        });
        (reason(ended), selections.expect("the copy was made"))
    };
    let unjudged = format!("the reproducer gave no verdict on {PASSING}: ");
    let (ended, selections) = built(&RERUN_BUILD);
    assert!(ended.starts_with(&unjudged), "{ended}");
    assert_eq!(selections, None, "the Loom rerun builds no selection");
    let (ended, selections) = built(&workspace);
    assert!(ended.starts_with(&unjudged), "{ended}");
    let lane = "test --locked --workspace --no-run --lib --exclude replay-guest --exclude replay-step\n\
                test --locked --workspace --no-run --lib --exclude replay-step\n";
    assert_eq!(selections.as_deref(), Some(lane), "the control builds both");
}

/// The two readings of Cargo's configuration start a Cargo in the copy's worktree, and files of
/// the command follow each, the lane's receipt behind the second. A stand-in Cargo moves the
/// worktree it runs in and leaves a link at its name, and each reading refuses the copy by that
/// name. One that fails has ended, and each reading then ends with its own
/// words and leaves no copy. The refusal is read of the reading itself: the copy's removal would
/// refuse the moved one in the same words, behind every file that the command had written by
/// then. The control is a Cargo that prints an empty table.
#[test]
fn a_reading_of_the_configuration_leaves_the_copy_as_it_was_or_is_refused() {
    let repository = repository("row-loom-config", &[("a.txt", b"a\n")]);
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let tools = Scratch::new("row-loom-config-tools");
    let cargo = tools.0.join("cargo");
    let mut path = tools.0.clone().into_os_string();
    path.push(":/usr/bin:/bin");
    let moves = "mv \"$PWD\" \"$PWD-aside\" && ln -s \"$PWD-aside\" \"$PWD\"\n";
    for (acts, said, kept) in [
        ("", None, 0),
        (
            moves,
            Some("/tree is not the directory that the run made there"),
            1,
        ),
        ("exit 7\n", Some("cannot be read, so no "), 0),
    ] {
        fs::write(&cargo, format!("#!/bin/sh\n{acts}echo '{{}}'\n")).expect("it is written");
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).expect("it is executable");
        for unlocks in [true, false] {
            let Some(scratch) = Temporary::private("row-loom-config-tmp-") else {
                return;
            };
            let mut environ = tracked_tree::environ();
            environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
            environ::set(&mut environ, "PATH", path.clone());
            let mut read = Ok(());
            let within = ScratchCopy::within(top, &environ, &head, |copy| {
                let ended = match unlocks {
                    true => unlocked(&environ, copy),
                    false => configured(&environ, copy, "behind the lane"),
                };
                read = match &ended {
                    Ok(()) => Ok(()),
                    Err(refused) => Err(refused.reason().to_string()),
                };
                ended
            });
            assert_eq!(within.is_ok(), read.is_ok(), "{acts:?}, {unlocks}");
            match (said, read) {
                (None, read) => assert_eq!(read, Ok(()), "{unlocks}"),
                (Some(said), Err(reason)) => {
                    let stays = reason.contains(" is kept");
                    assert!(reason.contains(said) && stays == (kept == 1), "{reason}");
                }
                (Some(said), Ok(())) => panic!("{unlocks}: no refusal says {said}"),
            }
            let left = fs::read_dir(&scratch.0).expect("it lists").count();
            assert_eq!(left, kept, "{acts:?}, {unlocks}: the copies that stay");
        }
    }
}

/// The recipe holds the copy to the judged commit behind its last child, the Cargo that reads the
/// configuration behind the lane's steps, ahead of the lane's receipt, which names that commit. A
/// stand-in Cargo that starts behind the lane rewrites a tracked file, or commits, and the recipe is
/// refused by that file and by that `HEAD`: the comparison behind the steps alone has passed by
/// then. Where a stand-in Git moves the copy during the comparison itself and leaves a link to it, the
/// recipe is refused by the copy's name. The control, a Cargo that changes nothing, ends at the
/// receipt step, for which the fixture's commit holds no inventory.
#[test]
fn the_copy_is_held_to_the_commit_behind_the_last_reading_of_the_configuration() {
    let stated: String = WORKFLOW_VALUES
        .iter()
        .map(|name| format!("  {name}: \"1\"\n"))
        .collect();
    let workflow = format!("env:\n{stated}\njobs:\n  loom:\n");
    let repository = repository(
        "row-loom-behind",
        &[
            (WORKFLOW, workflow.as_bytes()),
            (LANE_SCRIPT, b": > ../lane-ran\n"),
            ("held.txt", b"held\n"),
        ],
    );
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let tools = Scratch::new("row-loom-behind-tools");
    let cargo = tools.0.join("cargo");
    let moves = "#!/bin/sh\nPATH=/usr/bin:/bin git \"$@\" || exit\n\
         [ \"$1 $3 $4\" = '-C rev-parse HEAD' ] && [ -e \"$2/../armed\" ] && [ ! -h \"$2\" ] || exit 0\n\
         mv \"$2\" \"$2-aside\" && ln -s \"$2-aside\" \"$2\"\n";
    let stand_in = tools.0.join("git");
    fs::write(&stand_in, moves).expect("the stand-in Git is written");
    fs::set_permissions(&stand_in, fs::Permissions::from_mode(0o755)).expect("it is executable");
    let mut path = tools.0.clone().into_os_string();
    path.push(":/usr/bin:/bin");
    let (checkout, judge) = (checkout(top), judge(Selection::Record("route-binds")));
    let commits = "git -c user.name=a -c user.email=a@example.com commit -q --allow-empty -m a";
    for (acts, said) in [
        (
            "echo changed > held.txt",
            "the scratch copy holds \"held.txt\" otherwise than ",
        ),
        (commits, "the scratch copy's HEAD names "),
        (": > ../armed", "TMPDIR/verify-receipts-row-"),
        (":", "unreadable "),
    ] {
        let Some(scratch) = Temporary::private("row-loom-behind-tmp-") else {
            return;
        };
        let script =
            format!("#!/bin/sh\n[ ! -e ../lane-ran ] || {{ {acts}; }} || exit 9\necho '{{}}'\n");
        fs::write(&cargo, script).expect("the stand-in Cargo is written");
        fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).expect("it is executable");
        let mut environ = tracked_tree::environ();
        environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
        environ::set(&mut environ, "PATH", path.clone());
        let mut run = run(&checkout, &environ, &judge);
        run.commit = &head;
        run.side = Tree::new(top, &environ).at(&head);
        let ended = ScratchCopy::within(top, &environ, &head, |copy| {
            Loom.recipe(&run, copy, &copy.beside("evidence"))
        });
        let reason = ended.expect_err("no receipt is saved");
        let reason = reason.reason().to_string();
        let reason = reason.replace(&scratch.0.display().to_string(), "TMPDIR");
        assert!(reason.starts_with(said), "{acts}: {reason}");
    }
}

/// The recipe starts no step of the lane behind a home that an earlier step replaced. The
/// recipe makes the home beside the copy's worktree, and a step can leave a link at its name,
/// below which the next step would write outside the copy. The case runs the recipe in a copy
/// of a commit whose lane script is a stand-in. Called as the lane's first step with
/// `LINK_AT_HOME` set, the stand-in removes the empty home and leaves there a link to the
/// directory which that variable names, one of the case's own with no access for another user;
/// called as the summary step, it writes the file `reached` below its home. A stand-in Cargo,
/// first on the search path, prints an empty configuration table. The recipe ends in the
/// refusal of the home, and the linked directory holds no file. Under the control, the
/// stand-in with the variable unset, the home stays the recipe's own, the summary step runs
/// and the file stands in that home. A recipe that holds the home to no rule between its steps
/// writes the file below the link, and so does one that reads the home behind its last step
/// alone, or with the link followed, since the caller alone owns the linked directory. Where
/// the build's directory is one another user can write, no copy is made there, and the case
/// holds the copy's own refusal.
#[test]
fn the_recipe_starts_no_step_behind_a_home_that_an_earlier_step_replaced() {
    let stated: String = WORKFLOW_VALUES
        .iter()
        .map(|name| format!("  {name}: \"1\"\n"))
        .collect();
    let workflow = format!("env:\n{stated}\njobs:\n  loom:\n");
    let script = r#"case "$1" in
  loom) [ -z "${LINK_AT_HOME-}" ] || { rmdir "$HOME" && ln -s "$LINK_AT_HOME" "$HOME"; } ;;
  summary) : > "$HOME/reached" ;;
esac
"#;
    let repository = repository(
        "row-loom-home",
        &[
            (WORKFLOW, workflow.as_bytes()),
            (LANE_SCRIPT, script.as_bytes()),
        ],
    );
    let top = repository.0.as_path();
    let head = commit(top, "a commit");
    let beside = std::env::current_exe().expect("the test executable's path");
    let beside = beside.parent().expect("the executable's directory");
    let scratch = Temporary(make_temp_dir("row-loom-home-tmp-", beside).expect("a directory"));
    let tools = Scratch::new("row-loom-home-tools");
    let cargo = tools.0.join("cargo");
    fs::write(&cargo, "#!/bin/sh\necho '{}'\n").expect("the stand-in Cargo is written");
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).expect("it is executable");
    let mut environ = tracked_tree::environ();
    environ::set(&mut environ, "TMPDIR", scratch.0.clone().into());
    let mut path = tools.0.clone().into_os_string();
    if let Some(caller) = environ::get(&environ, "PATH").cloned() {
        path.push(":");
        path.push(caller);
    }
    environ::set(&mut environ, "PATH", path);
    let shared = foreign_toolchain_paths(&scratch.0).expect("the directory's owners read");
    if !shared.is_empty() {
        let refused = reason(ScratchCopy::within(top, &environ, &head, |_| Ok(())));
        assert!(
            refused.starts_with("no scratch copy: another user owns or can write "),
            "{refused}"
        );
        return;
    }
    let checkout = checkout(top);
    let judge = judge(Selection::Record("route-binds"));
    let ended = |link: Option<&Path>| {
        let mut environ = environ.clone();
        if let Some(link) = link {
            environ::set(&mut environ, "LINK_AT_HOME", link.into());
        }
        let mut run = run(&checkout, &environ, &judge);
        run.commit = &head;
        run.side = Tree::new(top, &environ).at(&head);
        let mut reached = false;
        let ended = ScratchCopy::within(top, &environ, &head, |copy| {
            let ended = Loom.recipe(&run, copy, &copy.beside("evidence"));
            let home = fs::symlink_metadata(copy.beside("home"));
            let own = home.is_ok_and(|home| home.is_dir());
            reached = own && copy.beside("home").join("reached").exists();
            ended.map(drop)
        });
        let ended = ended.map_err(|refused| refused.reason().to_string());
        (ended, reached)
    };
    let aside = Scratch::new("row-loom-home-aside");
    let (refused, _) = ended(Some(&aside.0));
    let written = aside.0.join("reached").exists();
    let home = "the entry home of the scratch copy is no directory of the caller's alone";
    assert!(
        refused.as_ref().is_err_and(|said| said.starts_with(home)) && !written,
        "the recipe ended with {refused:?}, and a file stands below the linked directory: {written}"
    );
    let (unjudged, reached) = ended(None);
    assert!(
        reached && !unjudged.as_ref().is_err_and(|said| said.starts_with(home)),
        "the control's summary step writes below the recipe's own home: {reached}, {unjudged:?}"
    );
}
