//! A test that a required target of another crate lists belongs to that crate's target, for a
//! record of the `workspace` job. These
//! cases build an inventory, a registry and a catalog in a scratch directory and read what
//! [`load_inventory`] declares from them: the test stays out of the list of the target that holds the
//! `workspace` job, is runnable by its own target's `unbuilt` list, and is refused where a second required
//! target lists it; a holder of another job keeps such a test. One case holds the checkout's declared lists to the derivation that gives every
//! cited test to the holder's crate, less the tests it names, a second shows on planted lists that
//! the same comparison reports each test another crate lists and no other difference, and
//! [`checkout_with_tools_lists`] builds the inventory of the two lane cases.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::check::{at, entries, names, string};
use super::{
    CATALOG, Committed, Error, INVENTORY, INVENTORY_MISMATCH, REGISTRY, Refusal, Registry,
    TOOL_FAILURE, WORKSPACE, check_inventory, cited_tests, declare, load_inventory, read_committed,
};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::text::Text;

const BASELINE: &str = "c28658297028573b1523d2a334c548bac6eeade9";

/// An inventory whose crate `kernel` holds the targets `kernel` and `unit`, with the words
/// `KERNEL`, `UNIT` and `OTHERS` where a case writes those two targets' witnesses and the further
/// crates.
const TEMPLATE: &str = r#"{
  "baseline": "c28658297028573b1523d2a334c548bac6eeade9",
  "loom": {},
  "miri": {"crate": "kernel", "target": "kernel", "tests": ["k::one"]},
  "miri_sweep": {"seeds": 1, "tests": ["k::sweep"]},
  "ordinary": {
    "kernel": {"targets": ["kernel", "unit"], "required": {"kernel": KERNEL, "unit": UNIT}},
    OTHERS
  },
  "qemu": {"crate": "kernel", "target": "kernel", "tests": ["g::guest"]},
  "qualified": {"fuzz": {"tier": "pr", "rows": [
    {"id": "fuzz-frame", "target": "frame", "seconds": 1, "executions": 1},
    {"id": "fuzz-campaign", "target": "campaign", "seconds": 1, "executions": 1},
    {"id": "fuzz-record", "target": "record", "seconds": 1, "executions": 1},
    {"id": "fuzz-wire", "target": "wire", "seconds": 1, "executions": 1}
  ]}},
  "asan": {"targets": ["kernel"], "required": {"kernel": {"modules": ["k"], "tests": ["k::sanitized"]}}}
}"#;

/// The library of `kernel` holds the `workspace` job.
pub(crate) const KERNEL: &str =
    r#"{"modules": ["k"], "tests": ["k::control"], "catalog": "workspace"}"#;
pub(crate) const UNIT: &str = r#"{"modules": ["u"], "tests": ["u::listed"]}"#;

/// The crate `tools` requires one test of its library and one of its test executable.
pub(crate) const TOOLS: &str = r#""tools": {"targets": ["tools_lib", "cases"], "required": {
  "tools_lib": {"modules": ["tools"], "tests": ["tools::alpha::tests::holds"]},
  "cases": {"modules": ["words"], "tests": ["words::holds"]}}}"#;

/// The crate `tools` with no required list, as the committed inventory holds the tools crate.
const BARE: &str = r#""tools": {"targets": ["tools_lib", "cases"]}"#;

pub(crate) fn inventory(kernel: &str, unit: &str, others: &str) -> String {
    TEMPLATE
        .replace("KERNEL", kernel)
        .replace("UNIT", unit)
        .replace("OTHERS", others)
}

/// [`inventory`] with the target `unit` ahead of the target `kernel` in the crate's required map.
pub(crate) fn unit_first(kernel: &str, unit: &str, others: &str) -> String {
    let order = r#""required": {"kernel": KERNEL, "unit": UNIT}"#;
    let swapped = TEMPLATE.replace(order, r#""required": {"unit": UNIT, "kernel": KERNEL}"#);
    assert_ne!(swapped, TEMPLATE);
    swapped
        .replace("KERNEL", kernel)
        .replace("UNIT", unit)
        .replace("OTHERS", others)
}

/// A record of the `workspace` job that cites `tests` and, through a control each, `controls`.
pub(crate) fn record(id: &str, tests: &[&str], controls: &[&str]) -> String {
    let tests: Vec<String> = tests.iter().map(|test| format!("\"{test}\"")).collect();
    let controls: Vec<String> = controls
        .iter()
        .map(|test| format!(r#"{{"test": "{test}", "violation": "v"}}"#))
        .collect();
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "workspace",
            "tests": [{}], "controls": [{}], "reference": "r"}}"#,
        tests.join(", "),
        controls.join(", ")
    )
}

/// `loaded` is the declaration of `inventory` under a registry that ignores the guest entry's test
/// and each `(target, id)` of `ignored`, and a catalog of `records`.
pub(crate) fn loaded(
    inventory: &str,
    ignored: &[(&str, &str)],
    records: &[String],
) -> Result<Value, Error> {
    let (_scratch, paths) = written(inventory, ignored, records);
    load_inventory(&paths[0], &paths[1], &paths[2])
}

/// The three documents [`loaded`] declares from, written into a scratch directory that lives as
/// long as the first value: the inventory, the registry and the catalog.
fn written(
    inventory: &str,
    ignored: &[(&str, &str)],
    records: &[String],
) -> (Scratch, [PathBuf; 3]) {
    let scratch = Scratch::new("selector-other-crate");
    let rows: Vec<String> = [("kernel", "g::guest")]
        .iter()
        .chain(ignored)
        .map(|(target, id)| {
            format!(
                r#"{{"cfg": "ordinary", "target": "{target}", "id": "{id}", "class": "brittle-bound", "cause": "x"}}"#
            )
        })
        .collect();
    let registry = format!(
        r#"{{"baseline": "{BASELINE}", "rows": [{}]}}"#,
        rows.join(", ")
    );
    let catalog = format!(r#"{{"records": [{}]}}"#, records.join(", "));
    let paths = ["inventory", "registry", "catalog"].map(|kind| scratch.0.join(kind));
    for (path, text) in paths.iter().zip([inventory, &registry, &catalog]) {
        fs::write(path, text).expect("the document is written");
    }
    (scratch, paths)
}

pub(crate) fn tests(declared: &Value, krate: &str, target: &str) -> Vec<String> {
    names(declared, &["ordinary", krate, "required", target, "tests"])
}

fn mismatch(reason: &str) -> Error {
    Error::Refused(Refusal::new(INVENTORY_MISMATCH, Text::from(reason)))
}

/// The checkout's inventory, registry and catalog, as the selector's loader reads and checks them.
fn checkout() -> Committed {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let [inventory, registry, catalog]: [PathBuf; 3] =
        [INVENTORY, REGISTRY, CATALOG].map(|file| top.join(file));
    read_committed(&inventory, &registry, &catalog).expect("the checkout's documents load")
}

/// A unit test of a tool, which the tools crate's library builds.
pub(crate) const TOOL_TEST: &str =
    "tools::lane_read::tests::each_word_the_lane_script_starts_is_one_the_tool_serves";

/// The word check, a case of the tools crate's test executable `tools`.
pub(crate) const WORD_CHECK: &str = "readiness_words::walking::every_word_row_of_the_tables_holds";

/// `checkout_with_tools_lists` returns what [`declare`] makes of the checkout's inventory with a
/// required list on each target of the tools crate, [`TOOL_TEST`] for its library and [`WORD_CHECK`]
/// for its test executable `tools`, under the checkout's registry, which it also returns, and the
/// checkout's catalog with one more workspace record that cites the two tests. The two cases of the
/// lane's readers build their lists here, in the place of any list the entry holds, so they judge
/// the same two tests whatever the committed inventory requires of the tools crate. Each of the
/// two targets keeps the `unbuilt` map the committed entry holds for it, so the lane's readers
/// leave out the same ignores of a module one architecture does not build as the lane does.
pub(crate) fn checkout_with_tools_lists() -> (Value, Registry) {
    with_tools_lists(checkout())
}

/// What [`checkout_with_tools_lists`] makes of the checkout's documents, of `committed`.
fn with_tools_lists(committed: Committed) -> (Value, Registry) {
    let Committed {
        mut inventory,
        registry,
        mut catalog,
    } = committed;
    let required = format!(
        r#"{{"kestrike_tools": {{"modules": ["tools::lane_read"], "tests": ["{TOOL_TEST}"]}},
            "tools": {{"modules": ["readiness_words"], "tests": ["{WORD_CHECK}"]}}}}"#
    );
    let mut required = json::parse(&required).expect("JSON");
    let Some(Value::Object(tools)) = at_mut(&mut inventory, &["ordinary", "kestrike-tools"]) else {
        panic!("the inventory holds the tools crate's entry");
    };
    for target in ["kestrike_tools", "tools"] {
        let unbuilt = match tools.get("required") {
            Some(Value::Object(committed)) => match committed.get(target) {
                Some(Value::Object(witnesses)) => witnesses.get("unbuilt").cloned(),
                _ => None,
            },
            _ => None,
        };
        if let Some(unbuilt) = unbuilt
            && let Some(Value::Object(witnesses)) = at_mut(&mut required, &[target])
        {
            witnesses.insert("unbuilt", unbuilt);
        }
    }
    tools.insert("required", required);
    let Some(Value::Array(records)) = at_mut(&mut catalog, &["records"]) else {
        panic!("the catalog holds its records");
    };
    let cited = record("checks-of-the-tools-crate", &[TOOL_TEST, WORD_CHECK], &[]);
    records.push(json::parse(&cited).expect("JSON"));
    assert_eq!(check_inventory(&inventory), Ok(None));
    let declared = declare(&inventory, &registry, &catalog).expect("the inventory declares");
    (declared, registry)
}

fn at_mut<'v>(value: &'v mut Value, path: &[&str]) -> Option<&'v mut Value> {
    path.iter().try_fold(value, |value, name| match value {
        Value::Object(members) => members.get_mut(name),
        _ => None,
    })
}

/// The lists [`checkout_with_tools_lists`] installs keep the `unbuilt` map that the committed
/// entry holds for a target, and add none where it holds none: a planted entry of the tools
/// crate declares a module of its test executable unbuilt for one architecture.
#[test]
fn the_installed_tools_lists_keep_each_target_s_unbuilt_modules() {
    let tools = r#""kestrike-tools": {"targets": ["kestrike_tools", "tools"], "required": {
      "tools": {"modules": ["gated"], "tests": ["gated::t"], "unbuilt": {"aarch64": ["gated"]}}}}"#;
    let (_scratch, paths) = written(&inventory(KERNEL, UNIT, tools), &[], &[]);
    let committed = read_committed(&paths[0], &paths[1], &paths[2]).expect("the documents load");
    let (declared, _) = with_tools_lists(committed);
    let required = ["ordinary", "kestrike-tools", "required"];
    let unbuilt = [required.as_slice(), &["tools", "unbuilt", "aarch64"]].concat();
    assert_eq!(names(&declared, &unbuilt), ["gated"]);
    assert_eq!(tests(&declared, "kestrike-tools", "tools"), [WORD_CHECK]);
    let library = [required.as_slice(), &["kestrike_tools", "unbuilt"]].concat();
    assert!(at(&declared, &library).is_none());
    assert_eq!(
        tests(&declared, "kestrike-tools", "kestrike_tools"),
        [TOOL_TEST]
    );
}

/// Two workspace records: `mixed` cites a test no list holds, a test of the holder's second target
/// and, through a control, a case of the tools crate; `tool` cites a tool's test and a second test
/// no list holds.
fn mixed_and_tool() -> [String; 2] {
    [
        record("mixed", &["k::cited", "u::listed"], &["words::holds"]),
        record("tool", &["tools::alpha::tests::holds", "k::more"], &[]),
    ]
}

/// The records cite a test no list holds, a test another target of the holder's crate lists and
/// two tests the tools crate's targets list, one of them through a control. The holder's list
/// gains the first alone, and each other test stays in the one list that held it, also where the
/// target that lists it holds a catalog job of its own. A second target of the holder's crate
/// that holds another job keeps a cited test the tools crate lists: the rule
/// serves the `workspace` job alone. Where the tools crate requires nothing,
/// the same records put both of its tests into the holder's list. The `asan` entry takes no part:
/// a target of it that holds the job gains each cited test, the tools crate's among them.
#[test]
fn a_cited_test_that_another_crate_lists_stays_out_of_the_holder_s_list() {
    let records = mixed_and_tool();
    let jobbed = TOOLS.replace(
        r#""tests": ["words::holds"]"#,
        r#""tests": ["words::holds"], "catalog": "other""#,
    );
    for tools in [TOOLS, &jobbed] {
        let declared = loaded(&inventory(KERNEL, UNIT, tools), &[], &records).unwrap();
        assert_eq!(
            tests(&declared, "kernel", "kernel"),
            ["k::control", "k::cited", "k::more"]
        );
        assert_eq!(tests(&declared, "kernel", "unit"), ["u::listed"]);
        assert_eq!(tests(&declared, "tools", "cases"), ["words::holds"]);
        assert_eq!(
            tests(&declared, "tools", "tools_lib"),
            ["tools::alpha::tests::holds"]
        );
    }
    let scoped = UNIT.replace(r#"["u::listed"]"#, r#"["u::listed"], "catalog": "miri""#);
    let of_miri = record("scoped", &["words::holds", "k::cited"], &[])
        .replace(r#""job": "workspace""#, r#""job": "miri""#);
    let both = [records[0].clone(), records[1].clone(), of_miri];
    let declared = loaded(&inventory(KERNEL, &scoped, TOOLS), &[], &both).unwrap();
    assert_eq!(
        tests(&declared, "kernel", "kernel"),
        ["k::control", "k::cited", "k::more"]
    );
    assert_eq!(
        tests(&declared, "kernel", "unit"),
        ["u::listed", "words::holds"]
    );
    let sanitized = inventory(KERNEL, UNIT, TOOLS).replace(
        r#""tests": ["k::sanitized"]"#,
        r#""tests": ["k::sanitized"], "catalog": "workspace""#,
    );
    let declared = loaded(&sanitized, &[], &records).unwrap();
    assert_eq!(
        names(&declared, &["asan", "required", "kernel", "tests"]),
        [
            "k::sanitized",
            "k::cited",
            "u::listed",
            "words::holds",
            "tools::alpha::tests::holds",
            "k::more"
        ]
    );
    let declared = loaded(&inventory(KERNEL, UNIT, BARE), &[], &records).unwrap();
    assert_eq!(
        tests(&declared, "kernel", "kernel"),
        [
            "k::control",
            "k::cited",
            "words::holds",
            "tools::alpha::tests::holds",
            "k::more"
        ]
    );
}

/// A cited id that a target of another crate lists beside a second required target belongs to no
/// one target: a target of a third crate, a second target of the same crate and a target of the
/// holder's own crate each refuse it. With no record citing the id, two targets outside the
/// holder's crate that both list it are still refused, in words of their own, and a target
/// outside it beside one of the holder's crate declares.
#[test]
fn a_cited_id_that_a_second_required_target_lists_is_refused() {
    let third = r#""third": {"targets": ["spare"], "required": {"spare": {"modules": ["words"], "tests": ["words::holds"]}}}"#;
    let both = TOOLS.replace(
        r#"["tools::alpha::tests::holds"]"#,
        r#"["tools::alpha::tests::holds", "words::holds"]"#,
    );
    let unit = UNIT.replace(r#"["u::listed"]"#, r#"["u::listed", "words::holds"]"#);
    for (inventory, targets, outside) in [
        (
            inventory(KERNEL, UNIT, &format!("{TOOLS}, {third}")),
            "cases of crate tools and spare of crate third",
            true,
        ),
        (
            inventory(KERNEL, UNIT, &both),
            "tools_lib of crate tools and cases of crate tools",
            true,
        ),
        (
            inventory(KERNEL, &unit, TOOLS),
            "cases of crate tools and unit of crate kernel",
            false,
        ),
    ] {
        let cited = [record("word", &["k::cited", "words::holds"], &[])];
        let both = format!("the required targets {targets} both list words::holds");
        let reason = format!("{both}, which a catalog workspace record cites");
        assert_eq!(loaded(&inventory, &[], &cited), Err(mismatch(&reason)));
        let uncited = [record("other", &["k::cited"], &[])];
        let declared = loaded(&inventory, &[], &uncited);
        if outside {
            assert_eq!(declared, Err(mismatch(&both)));
        } else {
            let declared = declared.expect(targets);
            assert_eq!(
                tests(&declared, "kernel", "kernel"),
                ["k::control", "k::cited"]
            );
        }
        // The shape rule refuses a record ahead of the id that record or another cites.
        let lacking = r#"{"id": "lacking", "job": "workspace", "tests": ["words::holds"]}"#;
        let records = [cited[0].clone(), lacking.to_owned()];
        let shape = "malformed catalog record 1 with id 'lacking': needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";
        let refused = Error::Refused(Refusal::new(TOOL_FAILURE, Text::from(shape)));
        assert_eq!(loaded(&inventory, &[], &records), Err(refused));
    }
}

/// Several tests that two targets outside the holder's crate both list are refused by the least
/// of them in the order of their text, with its two targets in the inventory's order, whatever
/// order the lists are read in.
#[test]
fn the_least_of_the_doubly_listed_tests_is_the_one_refused() {
    let more = r#""words::holds", "e::fifth", "b::second", "d::fourth", "a::first", "c::third"]"#;
    let both = TOOLS
        .replace(
            r#"["tools::alpha::tests::holds"]"#,
            &format!(r#"["tools::alpha::tests::holds", {more}"#),
        )
        .replace(r#"["words::holds"]"#, &format!("[{more}"));
    let uncited = [record("other", &["k::cited"], &[])];
    let reason = "the required targets tools_lib of crate tools and cases of crate tools both \
                  list a::first";
    let declared = loaded(&inventory(KERNEL, UNIT, &both), &[], &uncited);
    assert_eq!(declared, Err(mismatch(reason)));
}

/// A second target of the holder's crate that holds another job gains a cited test the tools
/// crate lists, since the rule serves the `workspace` job alone. A test such a target gained from
/// the catalog is no list of the inventory: where that target stands ahead of the `workspace`
/// holder, the holder still leaves the test to the tools crate's target, and the declaration
/// holds the same lists in either order of the two targets. Where the second target's committed
/// list holds the test, the citation is refused in either order.
#[test]
fn the_order_of_two_holders_of_one_crate_decides_no_second_listing() {
    let unit = UNIT.replace(r#"["u::listed"]"#, r#"["u::listed"], "catalog": "other""#);
    let of_other = |record: String| record.replace(r#""job": "workspace""#, r#""job": "other""#);
    let records = [
        record("first", &["words::holds"], &[]),
        of_other(record("second", &["words::holds", "k::shared"], &[])),
    ];
    let orders = [
        inventory(KERNEL, &unit, TOOLS),
        unit_first(KERNEL, &unit, TOOLS),
    ];
    for inventory in &orders {
        let declared = loaded(inventory, &[], &records).unwrap();
        assert_eq!(tests(&declared, "kernel", "kernel"), ["k::control"]);
        assert_eq!(
            tests(&declared, "kernel", "unit"),
            ["u::listed", "words::holds", "k::shared"]
        );
        assert_eq!(tests(&declared, "tools", "cases"), ["words::holds"]);
    }
    let listing = unit.replace(r#"["u::listed"]"#, r#"["u::listed", "words::holds"]"#);
    let records = [
        record("first", &["words::holds"], &[]),
        of_other(record("second", &["k::shared"], &[])),
    ];
    let reason = "the required targets cases of crate tools and unit of crate kernel both list \
                  words::holds, which a catalog workspace record cites";
    for inventory in [
        inventory(KERNEL, &listing, TOOLS),
        unit_first(KERNEL, &listing, TOOLS),
    ] {
        assert_eq!(loaded(&inventory, &[], &records), Err(mismatch(reason)));
    }
}

/// A test another crate lists runs on an architecture by its own target's `unbuilt` list, and the
/// holder's list and ignores say nothing of it. A record whose one test its target declares
/// unbuilt has no runnable test there and is refused in that crate's name, and in both crates'
/// names where the holder's crate declares modules unbuilt for the architecture too. Where that
/// target declares another module unbuilt, the same record declares: the rule is of the test's
/// module and not of the whole target. The holder's
/// `unbuilt` list and ignore of the same name leave the declaration standing, and each refuses
/// the record where no other crate lists the test. A target that ignores a test it requires is
/// refused by its own crate.
#[test]
fn a_test_another_crate_lists_is_runnable_by_its_own_target_s_rules() {
    let only = [record("only", &["words::holds"], &[])];
    let bare = |krate: &str| {
        mismatch(&format!(
            "crate {krate} declares unbuilt for aarch64 every runnable test of the catalog workspace records ['only'] in kernel"
        ))
    };
    let unbuilt = |modules: &str| format!(r#""unbuilt": {{"aarch64": ["{modules}"]}}, "#);
    let tools_unbuilt = |modules: &str| {
        TOOLS.replace(
            r#""tests": ["words"#,
            &(unbuilt(modules) + r#""tests": ["words"#),
        )
    };
    let gated = inventory(KERNEL, UNIT, &tools_unbuilt("words"));
    assert_eq!(loaded(&gated, &[], &only), Err(bare("tools")));
    let beside = [record("beside", &["words::holds", "k::cited"], &[])];
    assert!(loaded(&gated, &[], &beside).is_ok());
    let apart = inventory(KERNEL, UNIT, &tools_unbuilt("simd"));
    let declared = loaded(&apart, &[], &only).unwrap();
    assert_eq!(tests(&declared, "kernel", "kernel"), ["k::control"]);
    assert_eq!(tests(&declared, "tools", "cases"), ["words::holds"]);
    let holder =
        |modules: &str| KERNEL.replace(r#""catalog""#, &(unbuilt(modules) + r#""catalog""#));
    let ignoring = [("kernel", "words::holds")];
    let own = inventory(&holder("words"), UNIT, TOOLS);
    let declared = loaded(&own, &ignoring, &only).unwrap();
    assert_eq!(tests(&declared, "kernel", "kernel"), ["k::control"]);
    let own = inventory(&holder("words"), UNIT, BARE);
    assert_eq!(loaded(&own, &[], &only), Err(bare("kernel")));
    let own = inventory(&holder("absent"), UNIT, BARE);
    assert_eq!(loaded(&own, &ignoring, &only), Err(bare("kernel")));
    let ignoring = [("cases", "words::holds")];
    let refused = loaded(&inventory(&holder("absent"), UNIT, TOOLS), &ignoring, &only);
    let controls = "crate tools requires controls it ignores in cases: ['words::holds']";
    assert_eq!(refused, Err(mismatch(controls)));
    // Both crates declare modules unbuilt for the architecture, and the refusal names both.
    let both = inventory(&holder("absent"), UNIT, &tools_unbuilt("words"));
    let reason = "crate kernel declares and crate tools declares unbuilt for aarch64 every runnable test of the catalog workspace records ['only'] in kernel";
    assert_eq!(loaded(&both, &[], &only), Err(mismatch(reason)));
}

/// The cited tests that a required target of another crate lists in the checkout, which the
/// declaration keeps out of a holder's list. A change that adds such a citation names its tests
/// here, once its review has read whether the holder's crate also holds a test function of the
/// id: the list alone places a cited test, so an id of both crates is the lister's and the
/// holder's test of that id is required by no list. The checkout case compares the two lists
/// sorted, so the names stand here in any order, each once.
const LISTED_BY_ANOTHER_CRATE: &[&str] = &[
    "hardware_run::the_reset_and_kill_packages_credit_only_the_whole_retained_set_under_a_supported_row",
    "classify_atomics::judge_tests::each_shape_rule_refuses_with_its_own_code",
    "hardware_run::run_files::a_receipt_whose_standard_error_transcript_was_removed_behind_the_run_is_refused",
    "hardware_run::run_files::a_receipt_whose_exit_event_s_status_was_changed_in_the_observer_s_log_is_refused",
    "hardware_run::run_files::a_whole_run_s_receipt_judged_alone_keeps_its_credit_beside_a_later_refusal_s_end_event",
    "hardware_run::run_files::a_release_s_two_events_written_into_the_receipt_alone_earn_no_credit",
    "hardware_run::run_files::a_release_keeps_its_credit_only_with_its_two_observations_in_their_place_in_the_log",
    "hardware_run::run_files::a_release_s_two_observations_of_an_earlier_run_earn_a_later_run_of_the_role_no_credit",
    "hardware_run::run_files::a_release_keeps_its_credit_only_with_each_of_its_two_lines_once_in_its_own_transcripts",
    "hardware_run::run_files::a_role_the_lane_ended_on_a_signal_behind_its_last_case_stays_refused_with_its_summary_rewritten",
    "hardware_run::run_files::a_receipt_whose_role_s_end_event_was_cut_from_the_observer_s_log_or_changed_there_is_refused",
    "hardware_run::run_files::a_credited_role_s_end_event_names_its_last_exit_event_and_the_judge_holds_it_to_that",
    "hardware_run::run_files::a_release_given_the_exit_event_and_the_word_of_a_later_run_of_the_role_earns_no_credit",
    "hardware_lane::judge::tests::a_whole_set_credits_with_the_files_of_each_run_beside_its_receipt",
    "hardware_lane::judge::tests::a_run_file_that_is_gone_or_says_otherwise_leaves_its_receipt_uncredited",
    "hardware_lane::judge::tests::a_receipt_handed_over_away_from_its_run_directory_is_uncredited",
    "hardware_lane::judge::tests::each_recorded_case_needs_files_of_its_own",
    "hardware_lane::judge::tests::receipts_of_two_runs_under_one_episode_earn_no_credit_together",
    "hardware_lane::judge::tests::exit_events_with_no_host_or_clock_reading_tie_no_receipts_to_one_run",
    "hardware_lane::judge::tests::a_log_that_holds_two_attempts_of_a_case_credits_no_pair",
    "hardware_lane::judge::tests::a_log_that_holds_two_starts_of_a_case_credits_no_pair",
    "hardware_lane::judge::tests::a_log_that_holds_another_attempt_s_start_alone_credits_no_pair",
    "hardware_lane::judge::tests::end_events_of_two_attempts_of_a_judged_role_credit_no_pair",
    "hardware_lane::judge::tests::an_exit_event_that_reads_ahead_of_its_case_s_start_credits_no_pair",
    "hardware_lane::judge::tests::one_run_s_pair_keeps_its_credit_under_two_directories_whose_logs_differ",
    "hardware_lane::judge::tests::a_log_kept_to_its_own_role_s_lines_leaves_its_receipt_alone_refused",
    "hardware_lane::judge::tests::each_log_is_held_on_its_own_to_a_peer_s_whole_exit_event",
    "hardware_lane::judge::tests::three_receipts_of_two_runs_earn_no_credit_and_one_with_a_defect_takes_no_part",
    "hardware_lane::judge::tests::a_log_is_held_to_every_case_a_peer_records",
    "hardware_lane::judge::tests::the_first_end_event_behind_a_role_s_last_case_decides_and_holds_the_status_0",
    "hardware_lane::judge::tests::the_recorded_exit_events_stand_in_the_receipt_s_order_within_one_run_of_the_role",
    "hardware_lane::judge::tests::a_receipt_judged_alone_whose_exit_event_reads_ahead_of_its_start_event_is_refused",
    "hardware_lane::judge::tests::a_closing_line_in_a_case_s_output_that_its_receipt_does_not_record_earns_no_credit",
    "hardware_lane::judge::tests::a_recorded_kill_of_a_case_whose_output_holds_a_custody_notice_earns_no_credit",
    "hardware_lane::judge::tests::the_judge_reads_a_custody_notice_by_the_words_the_kill_point_reads",
    "hardware_lane::judge::tests::a_recorded_kill_names_its_case_and_stands_in_the_log_within_the_case_s_run",
    "hardware_lane::judge::tests::a_log_that_holds_another_attempt_s_acknowledgement_credits_no_pair",
    "hardware_lane::judge::tests::the_events_a_chain_is_walked_over_stand_in_the_log_in_the_order_of_their_ordinals",
    "hardware_lane::judge::tests::a_copy_of_an_event_with_a_number_of_another_type_is_not_the_log_s_event",
    "hardware_lane::judge::tests::a_peer_s_log_that_ends_a_judged_role_otherwise_credits_no_pair",
    "hardware_lane::judge::tests::a_client_that_began_behind_its_owner_s_exit_event_earns_no_credit",
    "hardware_lane::order::tests::a_role_that_follows_a_closing_role_starts_ahead_of_that_role_s_exit_event",
    "hardware_lane::judge::tests::a_recorded_case_starts_behind_the_exit_event_of_the_case_recorded_before_it",
    "hardware_lane::judge::tests::two_exit_events_of_a_role_under_one_ordinal_leave_its_end_event_naming_neither",
    "hardware_lane::judge::tests::a_recorded_case_needs_its_start_event_in_the_log",
    "hardware_lane::judge::tests::a_peer_s_log_that_holds_a_start_event_behind_its_case_s_exit_event_credits_no_pair",
    "hardware_lane::judge::tests::a_case_that_records_a_mappings_digest_needs_the_outcome_of_the_lane_s_read_in_its_exit_event",
    "hardware_lane::judge::tests::a_recorded_start_event_and_its_exit_event_stand_in_one_run_of_the_role",
    "hardware_lane::judge::tests::exit_events_of_two_runs_with_no_end_event_between_them_earn_one_receipt_no_credit",
    "hardware_lane::judge::tests::a_recorded_start_event_behind_its_exit_event_in_the_log_earns_no_credit",
    "hardware_lane::judge::tests::the_end_event_behind_a_role_s_last_case_names_that_case_s_exit_event",
    "hardware_lane::judge::tests::an_end_event_of_another_attempt_earns_a_run_that_ended_otherwise_no_credit",
    "hardware_run::role::tests::a_signal_recorded_while_the_end_event_waits_on_the_log_s_lock_leaves_the_role_credited",
    "hardware_run::role::tests::an_append_that_failed_behind_its_whole_line_leaves_the_role_credited_by_its_end_event",
    "hardware_run::role::tests::a_last_write_of_the_receipt_that_fails_leaves_an_end_event_of_the_status_2",
    "hardware_host::launch::tests::a_mappings_file_at_the_byte_limit_gives_its_facts",
    "hardware_host::launch::tests::a_mappings_file_one_byte_past_the_limit_is_refused",
    "hardware_host::launch::tests::a_reader_that_returns_more_bytes_than_its_descriptor_reported_is_refused",
    "hardware_host::launch::tests::the_type_check_reads_the_opened_descriptor_and_not_the_name",
    "hardware_run::an_oversized_mappings_file_ahead_of_a_case_leaves_the_case_unstarted_and_the_stand_in_not_run",
    "hardware_run::a_mappings_file_that_grows_past_the_limit_while_its_case_runs_fails_the_case",
    "hardware_run::ways_out::a_release_the_lane_turned_down_behind_its_second_read_stays_refused_with_its_summary_rewritten",
    "hardware_run::ways_out::a_release_whose_path_holds_a_directory_behind_the_case_earns_no_credit",
    "hardware_run::ways_out::a_release_s_end_digest_set_to_the_recorded_one_beside_the_lane_s_word_earns_no_credit",
    "hardware_run::run_files::a_word_of_the_read_behind_a_case_changed_in_the_receipt_alone_earns_no_credit",
    "hardware_run::run_files::an_end_digest_set_back_in_the_receipt_alone_earns_no_credit_beside_the_exit_event_s_digest",
    "hardware_run::run_files::a_case_s_two_digests_changed_in_the_receipt_alone_earn_no_credit_beside_the_exit_event_s_digest",
    "hardware_run::run_files::a_release_given_the_events_of_an_observed_run_of_the_role_earns_no_credit_in_its_own_directory",
    "hardware_run::run_files::a_release_whose_two_observations_trade_their_ordinals_in_the_receipt_alone_earns_no_credit",
    "hardware_run::run_files::a_release_s_name_planted_under_ready_in_the_receipt_alone_earns_no_credit",
    "hardware_run::run_files::a_release_whose_one_transcript_prints_the_release_ahead_of_the_selection_earns_no_credit",
    "hardware_run::run_files::a_release_of_a_run_that_left_no_word_of_its_own_earns_no_credit",
    "hardware_run::run_files::a_release_whose_receipt_alone_gives_its_selection_another_word_earns_no_credit",
    "hardware_run::run_files::a_release_beside_a_file_of_its_word_in_another_form_earns_no_credit",
    "hardware_run::run_files::a_case_that_releases_nothing_earns_no_credit_over_a_log_with_no_observation",
    "hardware_run::run_files::a_release_s_name_planted_in_another_case_s_entry_in_the_receipt_alone_earns_no_credit",
    "hardware_run::run_files::a_chain_over_two_cases_of_a_role_is_met_by_the_events_that_the_log_holds_for_each",
    "hardware_run::run_files::a_refusal_that_stood_keeps_its_sentence_beside_a_release_s_name_in_another_case_s_entry",
    "hardware_lane::defects::tests::a_case_of_the_release_state_directory_alone_may_end_with_no_mappings_file",
    "hardware_host::launch::tests::the_reader_tells_a_path_with_no_entry_from_a_read_that_fails",
    "hardware_lane::defects::tests::a_mappings_digest_that_differs_at_the_case_s_end_is_the_defect",
    "hardware_run::case::tests::a_case_that_passes_fails_nothing_and_records_each_member_of_its_entry",
    "runbook_commands::every_command_word_of_a_failover_runbook_stands_in_its_program_s_source",
    "runbook_commands::a_fixture_runbook_that_names_an_absent_word_is_refused_by_its_step",
    "probe_fence::a_receipt_the_tool_writes_passes_the_validator_s_check_of_its_fence",
    "probe_fence::a_probe_that_is_not_refused_leaves_no_earlier_receipt",
    "probe_fence::an_unknown_fence_and_a_probe_that_exits_0_each_end_with_one_line_and_no_receipt",
    "probe_fence::a_command_that_cannot_start_and_an_identity_that_fails_each_end_with_no_receipt",
    "probe_fence::a_refusal_is_read_from_the_output_a_receipt_keeps",
    "probe_fence::a_fences_directory_that_is_a_link_or_absent_ends_the_tool_ahead_of_both_commands",
    "probe_fence::a_ledger_of_another_checkout_ends_the_tool_ahead_of_both_commands",
    "probe_fence::a_fence_id_that_stands_twice_ends_the_tool_ahead_of_both_commands",
    "probe_fence::a_command_that_a_signal_ended_ends_the_tool_with_no_receipt",
    "probe_fence::a_command_that_stops_under_the_tool_s_trace_ends_the_tool_with_no_receipt",
    "probe_fence::a_signal_to_the_tool_ends_the_command_it_started_and_leaves_no_receipt",
    "probe_fence::the_line_of_a_probe_that_is_not_refused_holds_both_streams_as_a_receipt_keeps_them",
    "probe_fence::the_earlier_receipt_is_gone_when_the_identity_starts",
    "probe_fence::an_unknown_fence_leaves_a_receipt_under_its_name_as_it_stands",
    "probe_fence::a_fences_directory_put_behind_a_link_while_the_probe_runs_takes_no_receipt",
    "probe_fence::each_fence_of_a_ledger_of_two_is_recorded_from_its_own_row",
    "probe_fence::an_id_held_twice_is_refused_and_a_fence_held_once_beside_it_is_recorded",
    "probe_fence::a_ledger_named_by_its_whole_path_in_another_tree_or_a_nested_checkout_ends_the_tool",
    "probe_fence::a_fences_directory_replaced_while_the_probe_runs_takes_no_receipt",
    "probe_fence::a_removal_that_cannot_be_synced_starts_no_command",
    "probe_fence::a_line_stays_one_line_where_the_fence_s_id_ends_in_a_line_feed",
    "probe_fence::a_string_that_can_never_start_ends_the_tool_ahead_of_its_removal",
    "probe_fence::a_write_that_fails_ends_the_tool_with_no_receipt",
    "probe_fence::each_ending_ahead_of_the_removal_leaves_the_receipt_s_path_and_starts_no_command",
    "probe_fence::a_signal_ends_the_tool_whose_line_waits_on_a_pipe_that_takes_nothing",
    "probe_fence::a_receipt_for_another_command_than_its_row_s_reads_stale",
    "tools::measure_pair::schedule::tests::each_point_of_the_driver_s_schedule_refuses_the_file_that_differs_in_it",
    "tools::measure_pair::schedule::tests::a_row_off_its_intended_send_prints_no_line",
    "tools::measure_pair::gate::tests::each_point_of_the_hit_gate_s_schedule_refuses_the_file_that_differs_in_it",
    "tools::measure_pair::schedule::tests::negative_control_an_intended_send_left_unchecked_prints_lines",
    "tools::measure_pair::command::tests::a_driver_s_file_ended_by_a_failed_line_prints_no_line_and_names_it",
    "tools::measure_pair::rows::tests::each_latency_line_stands_at_the_nearest_rank_between_the_interval_s_ranks",
    "tools::measure_pair::rows::tests::negative_control_a_floor_rank_stands_at_another_value",
    "tools::measure_compare::rows::tests::each_row_of_the_boundary_table_takes_its_word_and_a_row_that_is_not_clear_fails_the_run",
    "tools::measure_compare::rows::tests::each_drawn_row_takes_the_word_of_the_predicate_over_whole_thousandths",
    "tools::measure_compare::rows::tests::negative_control_a_comparison_with_above_rows_reversed_judges_a_worse_row_clear",
    "tools::measure_compare::rows::tests::negative_control_a_comparison_that_skips_a_missing_row_prints_no_word_for_it",
    "tools::measure_compare::record::tests::a_record_that_lacks_a_member_of_its_form_is_refused",
    "tools::measure_compare::record::tests::a_record_whose_member_is_unknown_or_of_another_type_or_off_its_runs_is_refused",
    "tools::measure_compare::record::tests::negative_control_a_reader_that_defaults_a_missing_member_takes_the_record",
    "verify_receipts_replay::pointer::the_pointer_rule_refuses_each_falsifier_by_name",
    "verify_receipts::pointer_tests::a_property_links_a_record_by_the_one_form_of_its_intent_ref",
    "verify_receipts::pointer_tests::a_row_is_compared_whole_without_its_status_member_by_member",
    "verify_receipts::pointer_tests::two_lists_of_items_differ_at_the_first_place_that_holds_another_item",
    "verify_receipts_replay::pointer::negative_control_a_run_that_leaves_the_rule_out_loses_the_refusal_of_a_row_s_link",
    "rust_lane_fuzz::a_failing_doctest_run_under_the_pinned_nightly_ends_each_fuzz_lane_ahead_of_the_frame_run",
    "rust_lane_fuzz::a_failing_doctest_run_leaves_no_runs_and_no_exit_of_an_earlier_attempt_in_the_evidence",
    "rust_lane_fuzz::negative_control_a_lane_script_without_its_doctest_step_runs_on_behind_a_failing_doctest_run",
    "rust_lane_text::the_doctest_step_names_exactly_the_packages_whose_sources_hold_a_compile_fail_block",
    "fixtures::pooled::tests::a_start_that_stays_out_is_reported_and_starts_no_job_once_released",
    "restart::a_failed_rerun_reports_blocks_that_red_green_reads_by_the_test_id_of_the_child",
    "restart::a_failed_rerun_reports_its_child_s_captured_lines_under_an_inherited_nocapture",
    "fixtures::pooled::tests::negative_control_a_role_whose_last_assertion_fails_fails_the_case_that_started_it",
    "readiness_words::walking::every_word_row_of_the_tables_holds",
    "readiness_words::controls::a_bind_runbook_without_the_first_form_of_step_1_s_read_fails_the_word_row_of_the_step_s_action",
    "readiness_words::controls::a_bind_runbook_that_orders_the_release_on_the_owner_s_end_alone_fails_the_word_row_of_that_sentence",
    "readiness_words::controls::a_bind_runbook_without_the_requirement_s_sentence_fails_the_word_row_of_the_entry_conditions",
    "tools::activation_records::check::tests::a_signer_passes_only_as_a_person_the_operator_file_lists_for_a_role_slot",
    "verify_receipts_replay::declaration::the_admission_refuses_a_declaration_that_repeats_a_member_as_unreadable",
    "verify_receipts_replay::declaration::a_fifo_where_the_declaration_stands_is_an_unreadable_declaration_and_holds_no_run",
    "verify_receipts_replay::declaration::a_run_with_no_quint_record_and_no_declaration_ends_with_no_error_under_a_glob_spelling",
    "verify_receipts_replay::admit_prints_the_saved_join_only_notice_over_one_unwithheld_quint_record_while_the_upload_lists_no_shards_directory",
    "verify_receipts_replay::declaration::an_absent_declaration_stays_absent_and_a_use_that_needs_the_file_ends_in_its_crash",
    "kani::judge::tests::the_committed_list_names_each_local_package_that_a_path_dependency_reaches",
    "kani::judge::tests::a_complete_run_credits_the_profile_and_its_receipt_binds_each_hashed_source_of_the_judge",
    "kani::surface::tests::a_kani_path_in_a_package_that_a_path_dependency_reaches_refuses",
    "kani::surface::tests::a_path_dependency_on_a_package_outside_the_judge_s_list_refuses_by_the_package",
    "kani::surface::tests::a_listed_package_with_tracked_files_that_no_path_dependency_reaches_refuses",
    "verify_receipts_replay::declaration::the_admission_passes_the_declaration_it_read_where_a_refused_one_replaces_it_behind_its_lookup",
    "pins::every_struct_of_the_header_has_one_layout_in_rust_c_cpp_and_the_committed_rows",
    "pins::the_committed_rows_hold_every_struct_and_member_of_the_header_s_text",
    "pins::the_shipped_library_defines_the_committed_names_and_no_other",
    "pins::the_shipped_library_holds_the_flag_and_stays_mapped_behind_a_close",
    "pins::control_the_layout_comparison_fails_on_a_changed_width_and_on_exchanged_offsets",
    "pins::control_the_probe_under_a_packing_of_one_byte_does_not_compile",
    "pins::control_each_closed_form_refuses_what_stands_outside_it",
    "pins::control_the_set_comparison_fails_on_an_added_name_a_stray_name_and_a_lost_export",
    "pins::control_the_flag_s_read_is_red_on_an_object_linked_without_it",
    "pins::control_a_member_retyped_at_an_equal_width_reads_red",
    "library::the_shipped_library_loads_both_ways_answers_its_version_and_holds_every_constructor",
    "library::control_each_check_fails_on_its_planted_defect",
    "ec2::volumes::tests::another_zone_s_rows_without_a_recorded_volume_are_no_listing",
    "ec2::volumes::tests::a_reply_whose_rows_name_another_zone_is_unlisted",
    "ec2::volumes::tests::a_row_of_another_zone_among_the_zone_s_own_leaves_the_zone_unlisted",
    "ec2::volumes::tests::a_status_row_of_another_zone_leaves_the_zone_unlisted",
    "ec2::volumes::tests::a_zone_field_that_reads_other_than_the_listing_s_name_leaves_the_zone_unlisted",
    "ec2::volumes::tests::a_listing_refused_for_a_row_of_another_zone_keeps_the_sightings_it_read",
    "ec2::volumes::tests::a_row_with_no_zone_field_lists",
    "ec2::volumes::tests::a_zone_listing_joins_every_volume_page_with_its_status_as_reported",
    "ec2::instances::tests::another_zone_s_rows_without_a_configured_host_s_instance_are_no_listing",
    "ec2::instances::tests::a_row_of_another_zone_among_the_zone_s_own_leaves_the_instances_unlisted",
    "ec2::instances::tests::a_zone_field_that_reads_other_than_the_listing_s_name_leaves_the_instances_unlisted",
    "ec2::instances::tests::a_row_with_no_zone_field_lists",
    "ec2::instances::tests::a_zone_listing_holds_every_instance_page_as_reported",
    "activation_records::a_record_an_agent_signed_is_refused_by_the_signers_name",
    "activation_records::a_record_with_a_step_ahead_absent_is_refused_by_that_step_under_the_strict_check",
    "activation_records::each_fixture_of_the_table_ends_with_its_status_and_names_its_step_or_its_signer",
    "activation_records::the_checkouts_runbook_marks_one_step_by_its_effect_item_and_binds_its_signers_by_the_operator_file",
    "rust_lane_native::an_install_at_its_record_s_prefix_digests_as_its_raw_bytes",
    "rust_lane_native::an_install_that_differs_in_one_further_define_digests_otherwise_and_is_refused",
    "rust_lane_native::negative_control_a_digest_of_the_raw_bytes_is_refused_at_the_second_prefix",
    "rust_lane_native::two_installs_that_differ_in_their_prefix_alone_digest_alike_and_record",
    "readiness_words::controls::the_walking_cases_hold_a_copy_of_the_committed_tree_and_fail_on_a_record_that_changes_a_word",
    "rust_lane_native::a_fixed_path_under_an_install_s_prefix_is_rewritten_and_the_install_refused",
    "rust_lane_native::an_include_root_that_gives_no_prefix_is_compared_by_its_raw_digest",
    "select_tests::the_build_and_the_tool_s_word_give_one_answer_for_each_row_of_the_prefix_rule",
    "tools::measure_drive::cases::schedule_tests::a_request_offered_while_the_client_is_busy_keeps_its_intended_time_and_shows_its_wait",
    "tools::measure_drive::cases::schedule_tests::control_an_intended_send_set_to_the_admitting_turn_s_time_fails_the_tape_check",
    "tools::measure_drive::cases::schedule_tests::a_request_held_for_many_turns_delays_no_later_send_and_moves_no_intended_time",
    "tools::measure_drive::cases::schedule_tests::control_a_send_loop_that_sends_only_while_nothing_is_in_flight_fails_the_send_check",
    "tools::measure_drive::cases::bytes_tests::a_wrong_byte_a_short_body_and_a_long_body_end_the_run_in_steady_and_in_saturation",
    "tools::measure_drive::cases::bytes_tests::the_first_of_two_differing_hits_of_one_turn_is_the_run_s_failed_line",
    "tools::measure_drive::cases::bytes_tests::control_a_comparison_that_is_a_constant_false_fails_the_stop_check",
    "tools::measure_drive::cases::read_back_tests::every_acknowledged_steady_fill_is_read_back_once_and_the_closing_line_counts_them",
    "tools::measure_drive::cases::read_back_tests::a_read_back_that_differs_misses_is_refused_or_fails_ends_the_run_behind_the_steady_phase",
    "tools::measure_drive::cases::read_back_tests::control_a_read_back_whose_comparison_is_a_constant_false_fails_the_stop_check",
    "tools::measure_drive::cases::bytes_tests::a_steady_hit_of_each_class_is_held_to_every_byte_and_to_both_lengths",
    "tools::measure_drive::cases::rows_tests::the_file_of_a_run_holds_the_three_phases_one_row_for_each_request_and_fill_and_its_counts",
    "tools::measure_drive::cases::read_back_tests::a_miss_of_a_loaded_key_is_filled_and_read_back_for_each_fill_and_a_failed_fill_is_not",
    "unit::the_unit_file_holds_the_supervisor_s_settings_and_no_limit_on_its_starts",
    "unit::control_a_unit_with_a_start_limit_fails_the_supervisor_s_settings",
    "dynamo::tests::a_shard_whose_page_cap_passes_the_table_s_budget_for_a_page_key_is_refused_with_no_request",
    "sources::tests::the_store_class_over_a_noting_exchange_states_the_limit_its_exchange_states_for_the_key",
    "refusal::a_default_build_asked_to_serve_exits_2_with_the_refusal_and_leaves_an_empty_state_directory_empty",
    "refusal::a_default_build_whose_standard_error_refuses_the_line_exits_2_and_writes_nothing",
    "refusal::the_refusal_s_check_fails_for_a_program_that_answers_with_a_print_or_another_status",
    "format_set::format_set_prints_the_reconciler_s_set_and_reads_no_configuration",
    "format_set::format_set_with_a_configuration_behind_it_exits_2_with_the_usage_and_no_set",
    "viewers::sealed::sealed_prints_the_part_of_the_configuration_s_zone_as_the_contract_s_view_gives_it",
    "viewers::sealed::a_named_field_prints_that_member_s_json_on_one_line",
    "viewers::sealed::each_field_the_contract_names_outside_the_rows_is_taken",
    "viewers::sealed::sealed_ends_1_for_an_absent_an_unread_and_a_refused_status_and_for_one_with_no_part_of_the_zone",
    "viewers::sealed::sealed_ends_2_for_a_refused_command_line_and_for_a_refused_configuration",
    "viewers::report::report_prints_each_sealed_case_as_the_contract_s_report_gives_it",
    "viewers::report::report_ends_1_for_an_absent_an_unread_and_a_refused_report_file",
    "viewers::report::report_ends_2_for_a_refused_command_line_and_for_a_refused_directory_file",
    "viewers::each_word_ends_0_beside_a_held_lock_of_the_state_directory",
    "viewers::each_word_ends_1_where_standard_output_refuses_its_report",
    "host_report::tests::each_label_field_prints_each_variant_as_the_contract_s_table_lists_it",
    "viewers::each_word_ends_1_with_the_stream_s_line_where_standard_output_takes_a_part_of_its_report",
    "viewers::sealed::sealed_under_a_configuration_of_zone_2_prints_that_zone_s_part_of_a_status_of_two_zones",
    "viewers::sealed::sealed_prints_the_seal_s_part_beside_a_status_json_that_disagrees_with_it",
    "viewers::sealed::a_refused_seal_prints_no_named_field_also_beside_a_status_json",
    "viewers::report::report_prints_each_entry_of_a_report_of_two_volumes_in_the_report_s_order",
    "viewers::tests::the_second_read_refuses_a_valid_directory_of_another_zone_put_there_behind_the_load",
    "build_record::a_whole_run_writes_the_fixture_s_record_byte_for_byte_and_prints_its_digest_and_path",
    "build_record::a_write_of_the_record_that_fails_leaves_no_entry_of_the_record_s_name",
    "build_record::an_output_that_prints_another_file_s_digest_is_refused_and_no_record_is_written",
    "build_record::a_reconciler_that_refuses_the_word_is_refused_and_the_inspector_s_print_does_not_stand_for_it",
    "build_record::an_owner_that_prints_a_set_is_refused_and_no_record_is_written",
    "build_record::a_print_that_differs_from_the_others_in_one_row_is_refused_and_no_record_is_written",
    "build_record::a_checkout_that_is_not_one_commit_s_tracked_files_is_refused_ahead_of_the_build_and_behind_it",
    "build_record::an_output_that_is_not_this_build_s_one_file_of_its_program_is_refused",
    "build_record::a_refused_command_line_directory_or_environment_ends_2_and_cargo_does_not_start",
    "build_record::the_fixture_s_outputs_are_the_binary_targets_cargo_lists_for_the_three_packages",
    "running_file::the_running_line_states_the_file_the_process_executes_and_the_unit_s_line_the_file_at_its_path",
    "running_file::replies_that_differ_in_the_invocation_alone_or_in_the_process_id_alone_bind_no_running_file",
    "running_file::a_unit_that_is_not_active_binds_no_running_file_also_where_its_process_lives",
    "running_file::a_process_that_ended_unreaped_reads_unread_and_every_file_is_still_read_at_status_1",
    "running_file::a_manager_that_fails_or_names_no_one_path_leaves_its_lines_unread_and_the_kept_file_read",
    "running_file::a_named_path_that_is_absent_a_link_or_no_regular_file_reads_unread_and_the_other_lines_stand",
    "running_file::the_word_starts_no_file_that_it_names",
    "running_file::two_runs_print_equal_lines_in_the_command_line_s_order_and_write_nothing",
    "running_file::the_word_ends_0_with_its_lines_and_1_where_standard_output_refuses_them",
    "running_file::a_refused_command_line_ends_2_with_the_usage_and_nothing_on_standard_output",
    "cli::tests::running_file_keeps_each_kept_path_in_the_command_line_s_order",
    "running_file::tests::the_manager_s_command_is_systemctl_by_its_absolute_path_with_the_unit_s_four_properties",
    "running_file::tests::the_manager_s_program_gets_an_empty_environment_and_no_standard_input",
    "running_file::tests::a_manager_that_does_not_start_that_fails_or_that_prints_no_utf_8_gives_its_cause_and_no_reply",
    "running_file::tests::the_module_s_text_names_one_command_and_manager_starts_it_for_the_constant_alone",
    "running_file::a_process_that_ends_at_the_second_ask_keeps_its_digest_on_the_running_line",
    "running_file::an_active_unit_with_no_process_id_or_no_invocation_of_32_digits_binds_no_running_file",
    "measure::judge::a_file_moved_onto_the_device_s_name_behind_the_check_takes_no_byte_of_fio_s",
    "measure::judge::a_shape_run_s_fio_writes_the_devices_fio_run_holds_and_no_byte_of_a_file_a_name_moves_to",
    "measure::judge::a_shape_run_whose_last_device_s_name_names_another_file_behind_fio_s_exit_is_refused",
    "measure::judge::a_held_device_whose_name_names_another_file_is_refused_with_both_identities",
    "measure::judge::a_job_directory_replaced_behind_its_open_gives_fio_no_other_job_text",
    "measure::judge::an_output_directory_replaced_behind_its_open_has_no_file_written_or_truncated",
    "measure::judge::a_receipt_directory_replaced_behind_its_open_gains_no_entry_and_the_held_one_keeps_no_stage",
    "measure::judge::a_receipt_directory_moved_away_behind_its_open_refuses_the_run_and_keeps_no_stage",
    "measure::judge::fio_run_leaves_no_receipt_where_fio_fails_or_a_step_is_refused",
];

/// The tests of [`LISTED_BY_ANOTHER_CRATE`] that a holder of another job behind the `workspace`
/// holder of the same crate gained in the checkout: the declaration gives such a holder a test
/// its job cites once the `workspace` holder no longer lists it. A change that names a test
/// above names it here too where a later holder gains it, once its review has read that the
/// later holder's target runs the test.
const GAINED_BY_A_LATER_HOLDER: [&str; 0] = [];

/// `given_to_the_holder` is the list of `target` of `krate` by the derivation that gives each cited
/// test to the holder's crate: the target's own tests and, for a target that holds a catalog job,
/// each test that job's records cite, once and in their order, without the tests another required
/// target of the crate lists and the ones the registry ignores for the target.
///
/// For each other target, an `earlier` entry takes precedence over the inventory's `tests` list.
fn given_to_the_holder(
    inventory: &Value,
    ignored: &HashSet<(String, String)>,
    catalog: &Value,
    (krate, target): (&str, &str),
    earlier: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let required = ["ordinary", krate, "required"];
    let mut tests = names(inventory, &[&required[..], &[target, "tests"]].concat());
    let Some(job) = at(inventory, &[&required[..], &[target, "catalog"]].concat()) else {
        return tests;
    };
    let mut others: HashSet<String> = HashSet::new();
    for (other, witnesses) in entries(inventory, &required) {
        match earlier.get(&other.to_string()) {
            _ if *other == target => {}
            Some(given) => others.extend(given.iter().cloned()),
            None => others.extend(names(witnesses, &["tests"])),
        }
    }
    let Some(Value::Array(records)) = at(catalog, &["records"]) else {
        panic!("the catalog holds its records");
    };
    let mut seen = HashSet::new();
    let held = records
        .iter()
        .filter(|record| at(record, &["job"]) == Some(job));
    for test in held.flat_map(cited_tests).map(|test| test.to_string()) {
        let ignores = ignored.contains(&(target.to_owned(), test.clone()));
        if seen.insert(test.clone()) && !others.contains(&test) && !ignores {
            tests.push(test);
        }
    }
    tests
}

/// `taken_from_holders` checks the declared list of each `required` target under the `ordinary`
/// member of `inventory`. The expected list is the one [`given_to_the_holder`] returns and, for
/// the target that holds the `workspace` job, that list less each test behind the target's own
/// that a `required` list of another crate names. A later target of the same crate receives, as
/// `earlier`, the lists [`given_to_the_holder`] returned for the targets ahead of it, and never
/// a declared list: the reference carries its own lists forward. A holder of another job behind
/// the `workspace` holder may hold, beyond its expected list, a test that holder lost, since the
/// declaration gives it the test once the `workspace` holder no longer lists it.
/// `taken_from_holders` returns the tests it left out of a `workspace` holder's list, in the
/// order it met them, then the tests a later holder gained that way, in that order, and the count
/// of tests `declared` holds behind the targets' own.
///
/// # Errors
///
/// For the first target whose declared list, less the tests it gained, differs from the expected
/// one, `taken_from_holders` returns the crate, the target, the first index at which the lists
/// differ and the test each list holds there (`None` for a list that ends at that index).
fn taken_from_holders(
    inventory: &Value,
    ignored: &HashSet<(String, String)>,
    catalog: &Value,
    declared: &Value,
) -> Result<(Vec<String>, Vec<String>, usize), String> {
    let (mut taken, mut gained, mut derived) = (Vec::new(), Vec::new(), 0);
    for (krate, _) in entries(inventory, &["ordinary"]) {
        let krate = krate.to_string();
        let elsewhere: HashSet<String> = entries(inventory, &["ordinary"])
            .into_iter()
            .filter(|(other, _)| **other != krate.as_str())
            .flat_map(|(_, entry)| entries(entry, &["required"]))
            .flat_map(|(_, witnesses)| names(witnesses, &["tests"]))
            .collect();
        let mut given_so_far = HashMap::new();
        let mut lost: HashSet<String> = HashSet::new();
        for (target, witnesses) in entries(inventory, &["ordinary", &krate, "required"]) {
            let (target, own) = (target.to_string(), names(witnesses, &["tests"]).len());
            let place = (krate.as_str(), target.as_str());
            let given = given_to_the_holder(inventory, ignored, catalog, place, &given_so_far);
            let job = at(witnesses, &["catalog"]).and_then(string);
            let ruled = job.as_deref() == Some(WORKSPACE);
            let (moved, expected): (Vec<_>, Vec<_>) = given
                .iter()
                .enumerate()
                .partition(|(at, test)| ruled && *at >= own && elsewhere.contains(*test));
            let expected: Vec<&String> = expected.into_iter().map(|(_, test)| test).collect();
            let listed = tests(declared, &krate, &target);
            let (more, found): (Vec<_>, Vec<_>) =
                listed.iter().enumerate().partition(|(at, test)| {
                    !ruled && *at >= own && lost.contains(*test) && !given.contains(*test)
                });
            let found: Vec<&String> = found.into_iter().map(|(_, test)| test).collect();
            if found != expected {
                let at = (0..found.len().min(expected.len()))
                    .find(|&at| found[at] != expected[at])
                    .unwrap_or(found.len().min(expected.len()));
                let (found, expected) = (found.get(at), expected.get(at));
                return Err(format!(
                    "{krate}/{target} at {at}: declared {found:?}, expected {expected:?}"
                ));
            }
            derived += listed.len() - own;
            gained.extend(more.into_iter().map(|(_, test)| test.clone()));
            let moved: Vec<String> = moved.into_iter().map(|(_, test)| test.clone()).collect();
            lost.extend(moved.iter().cloned());
            taken.extend(moved);
            given_so_far.insert(target, given);
        }
    }
    Ok((taken, gained, derived))
}

/// `sorted` is `tests` in the order of their bytes, with each repeat kept.
fn sorted<S: AsRef<str>>(tests: &[S]) -> Vec<&str> {
    let mut tests: Vec<&str> = tests.iter().map(AsRef::as_ref).collect();
    tests.sort_unstable();
    tests
}

/// The checkout's declared lists are those of the derivation that gives each cited test to the
/// holder's crate, less the tests a required list of another crate names: [`taken_from_holders`]
/// holds each target's whole list, in order, to that reference. The tests it finds taken are the
/// ones [`LISTED_BY_ANOTHER_CRATE`] names, and the tests a later holder gained by such a loss the
/// ones [`GAINED_BY_A_LATER_HOLDER`] names: no list of the committed catalog changes by the rule
/// until a record cites a test another crate lists, and the first such record fails this case
/// until its tests are named there.
#[test]
fn the_checkout_s_derived_lists_are_the_holder_s_less_the_named_tests_of_other_crates() {
    let Committed {
        inventory,
        registry,
        catalog,
    } = checkout();
    let ignored: HashSet<(String, String)> = registry
        .rows()
        .iter()
        .map(|row| row.key())
        .filter(|key| key.cfg == "ordinary")
        .map(|key| (key.target.to_string(), key.id.to_string()))
        .collect();
    let declared = declare(&inventory, &registry, &catalog);
    let declared = declared.expect("the checkout's inventory declares");
    let (taken, gained, derived) = taken_from_holders(&inventory, &ignored, &catalog, &declared)
        .unwrap_or_else(|difference| panic!("{difference}"));
    assert!(
        derived > 0,
        "a holder's list gains the tests its job's records cite"
    );
    assert_eq!(
        sorted(&gained),
        sorted(&GAINED_BY_A_LATER_HOLDER),
        "a holder of another job behind the workspace holder of its crate gained a test that a \
         required target of another crate took from the workspace holder. Check that the later \
         holder's target runs the test, then name it in GAINED_BY_A_LATER_HOLDER"
    );
    assert_eq!(
        sorted(&taken),
        sorted(LISTED_BY_ANOTHER_CRATE),
        "a workspace record cites a test that a required target of another crate lists, so the \
         test left the holder's list. Check whether the holder's crate also holds a test function \
         of that id and which of the two the record means: the rule gives the id to the crate \
         that lists it and reports no second function. Then name the test in \
         LISTED_BY_ANOTHER_CRATE"
    );
}

/// What [`taken_from_holders`] makes of `declared` for the planted `inventory` and a catalog of
/// `records`, under the one ignore the planted registry of [`loaded`] holds.
fn planted(
    inventory: &str,
    records: &[String],
    declared: &Value,
) -> Result<(Vec<String>, Vec<String>, usize), String> {
    let catalog = format!(r#"{{"records": [{}]}}"#, records.join(", "));
    let [inventory, catalog] = [inventory, &catalog].map(|text| json::parse(text).expect("JSON"));
    let ignored = HashSet::from([("kernel".to_owned(), "g::guest".to_owned())]);
    taken_from_holders(&inventory, &ignored, &catalog, declared)
}

/// `declared` with the list of `target` of `krate` replaced by `tests`.
fn relisted(declared: &Value, (krate, target): (&str, &str), tests: &[&str]) -> Value {
    let mut declared = declared.clone();
    let path = ["ordinary", krate, "required", target, "tests"];
    let Some(list) = at_mut(&mut declared, &path) else {
        panic!("the declaration lists the target's tests");
    };
    let tests = tests.iter().map(|test| Value::String(Text::from(*test)));
    *list = Value::Array(tests.collect());
    declared
}

/// The comparison of the checkout case, on planted lists. It reports exactly the two cited tests
/// the tools crate lists, in the order it meets them, and the sorted comparison takes them in
/// either order and no fewer and no repeat. It refuses a declaration that differs otherwise: a
/// cited test of the holder's that is missing, a test another crate lists that stayed in the
/// holder's list, a list in another order, and a list of the other crate that lost its test.
/// Where the tools crate requires nothing it reports no test. Two holders of one crate whose
/// records cite one test agree with the reference, which gives the test to the first of them.
/// A test of the tools crate that both cite is reported once as taken, for the holder of the
/// `workspace` job, and once as gained, for the holder of the other job behind it, whose list
/// the reference holds without it.
#[test]
fn the_comparison_reports_the_tests_another_crate_lists_and_refuses_another_difference() {
    let records = mixed_and_tool();
    let listed = inventory(KERNEL, UNIT, TOOLS);
    let declared = loaded(&listed, &[], &records).unwrap();
    let (taken, gained, derived) = planted(&listed, &records, &declared).unwrap();
    assert_eq!(taken, ["words::holds", "tools::alpha::tests::holds"]);
    assert_eq!(gained, Vec::<String>::new());
    assert_eq!(derived, 2);
    let named = ["tools::alpha::tests::holds", "words::holds"];
    assert_eq!(sorted(&taken), sorted(&named));
    assert_ne!(sorted(&taken), sorted(&named[..1]));
    assert_ne!(sorted(&[named[0], named[1], named[1]]), sorted(&named));
    let differs = |place: (&str, &str), tests: &[&str], difference: &str| {
        let wrong = relisted(&declared, place, tests);
        let found = planted(&listed, &records, &wrong);
        assert_eq!(found, Err(difference.to_owned()));
    };
    differs(
        ("kernel", "kernel"),
        &["k::control", "k::more"],
        r#"kernel/kernel at 1: declared Some("k::more"), expected Some("k::cited")"#,
    );
    differs(
        ("kernel", "kernel"),
        &["k::control", "k::cited", "words::holds", "k::more"],
        r#"kernel/kernel at 2: declared Some("words::holds"), expected Some("k::more")"#,
    );
    differs(
        ("kernel", "kernel"),
        &["k::control", "k::more", "k::cited"],
        r#"kernel/kernel at 1: declared Some("k::more"), expected Some("k::cited")"#,
    );
    differs(
        ("tools", "cases"),
        &[],
        r#"tools/cases at 0: declared None, expected Some("words::holds")"#,
    );
    let bare = inventory(KERNEL, UNIT, BARE);
    let declared = loaded(&bare, &[], &records).unwrap();
    let none = Vec::<String>::new;
    assert_eq!(planted(&bare, &records, &declared), Ok((none(), none(), 4)));
    let unit = UNIT.replace(r#"["u::listed"]"#, r#"["u::listed"], "catalog": "other""#);
    let twice = inventory(KERNEL, &unit, TOOLS);
    let of_other = |record: String| record.replace(r#""job": "workspace""#, r#""job": "other""#);
    let records = [
        record("first", &["k::shared"], &[]),
        of_other(record("second", &["k::shared"], &[])),
    ];
    let declared = loaded(&twice, &[], &records).unwrap();
    assert_eq!(
        tests(&declared, "kernel", "kernel"),
        ["k::control", "k::shared"]
    );
    assert_eq!(tests(&declared, "kernel", "unit"), ["u::listed"]);
    assert_eq!(
        planted(&twice, &records, &declared),
        Ok((none(), none(), 1))
    );
    let records = [
        record("first", &["words::holds"], &[]),
        of_other(record("second", &["words::holds", "k::shared"], &[])),
    ];
    let declared = loaded(&twice, &[], &records).unwrap();
    assert_eq!(tests(&declared, "kernel", "kernel"), ["k::control"]);
    assert_eq!(
        tests(&declared, "kernel", "unit"),
        ["u::listed", "words::holds", "k::shared"]
    );
    let moved = vec!["words::holds".to_owned()];
    let once = (moved.clone(), moved, 2);
    assert_eq!(planted(&twice, &records, &declared), Ok(once));
    // The gain is accepted for the test the workspace holder lost and for no other: a later
    // holder's list with one more test differs from the reference.
    let more = ["u::listed", "words::holds", "k::shared", "k::more"];
    let wrong = relisted(&declared, ("kernel", "unit"), &more);
    let difference = r#"kernel/unit at 2: declared Some("k::more"), expected None"#;
    assert_eq!(
        planted(&twice, &records, &wrong),
        Err(difference.to_owned())
    );
}
