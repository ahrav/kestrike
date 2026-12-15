//! A test that a required target of another crate lists belongs to that crate's target. These
//! cases build an inventory, a registry and a catalog in a scratch directory and read what
//! [`load_inventory`] declares from them: the test stays out of the list of the target that holds the
//! catalog job, is runnable by its own target's `unbuilt` list, and is refused where a second required
//! target lists it. One case holds the checkout's declared lists to the derivation that gives every
//! cited test to the holder's crate, less the tests it names, and [`checkout_with_tools_lists`] builds
//! the inventory of the two lane cases.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::check::{at, entries, names, string};
use super::{
    CATALOG, Error, INVENTORY, INVENTORY_MISMATCH, REGISTRY, Refusal, Registry, TOOL_FAILURE,
    check_inventory, cited_tests, declare, load_inventory, load_registry,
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
    load_inventory(&paths[0], &paths[1], &paths[2])
}

pub(crate) fn tests(declared: &Value, krate: &str, target: &str) -> Vec<String> {
    names(declared, &["ordinary", krate, "required", target, "tests"])
}

fn mismatch(reason: &str) -> Error {
    Error::Refused(Refusal::new(INVENTORY_MISMATCH, Text::from(reason)))
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn committed(file: &str) -> Value {
    let text = fs::read_to_string(top().join(file)).expect("the document reads");
    json::parse(&text).expect("the document is JSON")
}

fn checkout_registry(inventory: &Value) -> Registry {
    let baseline = at(inventory, &["baseline"]).and_then(string).unwrap();
    load_registry(&top().join(REGISTRY), &baseline).expect("the registry loads")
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
/// the same two tests whatever the committed inventory requires of the tools crate.
pub(crate) fn checkout_with_tools_lists() -> (Value, Registry) {
    let (mut inventory, mut catalog) = (committed(INVENTORY), committed(CATALOG));
    let required = format!(
        r#"{{"kestrike_tools": {{"modules": ["tools::lane_read"], "tests": ["{TOOL_TEST}"]}},
            "tools": {{"modules": ["readiness_words"], "tests": ["{WORD_CHECK}"]}}}}"#
    );
    let Some(Value::Object(tools)) = at_mut(&mut inventory, &["ordinary", "kestrike-tools"]) else {
        panic!("the inventory holds the tools crate's entry");
    };
    tools.insert("required", json::parse(&required).expect("JSON"));
    let Some(Value::Array(records)) = at_mut(&mut catalog, &["records"]) else {
        panic!("the catalog holds its records");
    };
    let cited = record("checks-of-the-tools-crate", &[TOOL_TEST, WORD_CHECK], &[]);
    records.push(json::parse(&cited).expect("JSON"));
    assert_eq!(check_inventory(&inventory), Ok(None));
    let registry = checkout_registry(&inventory);
    let declared = declare(&inventory, &registry, &catalog).expect("the inventory declares");
    (declared, registry)
}

fn at_mut<'v>(value: &'v mut Value, path: &[&str]) -> Option<&'v mut Value> {
    path.iter().try_fold(value, |value, name| match value {
        Value::Object(members) => members.get_mut(name),
        _ => None,
    })
}

/// The records cite a test no list holds, a test another target of the holder's crate lists and
/// two tests the tools crate's targets list, one of them through a control. The holder's list
/// gains the first alone, and each other test stays in the one list that held it, also where the
/// target that lists it holds a catalog job of its own. Where the tools crate requires nothing,
/// the same records put both of its tests into the holder's list. The `asan` entry takes no part:
/// a target of it that holds the job gains each cited test, the tools crate's among them.
#[test]
fn a_cited_test_that_another_crate_lists_stays_out_of_the_holder_s_list() {
    let records = [
        record("mixed", &["k::cited", "u::listed"], &["words::holds"]),
        record("tool", &["tools::alpha::tests::holds", "k::more"], &[]),
    ];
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
/// holder's own crate each refuse it. With no record citing the id, the same lists declare.
#[test]
fn a_cited_id_that_a_second_required_target_lists_is_refused() {
    let third = r#""third": {"targets": ["spare"], "required": {"spare": {"modules": ["words"], "tests": ["words::holds"]}}}"#;
    let both = TOOLS.replace(
        r#"["tools::alpha::tests::holds"]"#,
        r#"["tools::alpha::tests::holds", "words::holds"]"#,
    );
    let unit = UNIT.replace(r#"["u::listed"]"#, r#"["u::listed", "words::holds"]"#);
    for (inventory, targets) in [
        (
            inventory(KERNEL, UNIT, &format!("{TOOLS}, {third}")),
            "cases of crate tools and spare of crate third",
        ),
        (
            inventory(KERNEL, UNIT, &both),
            "tools_lib of crate tools and cases of crate tools",
        ),
        (
            inventory(KERNEL, &unit, TOOLS),
            "cases of crate tools and unit of crate kernel",
        ),
    ] {
        let cited = [record("word", &["k::cited", "words::holds"], &[])];
        let reason = format!(
            "the required targets {targets} both list words::holds, which a catalog workspace record cites"
        );
        assert_eq!(loaded(&inventory, &[], &cited), Err(mismatch(&reason)));
        let uncited = [record("other", &["k::cited"], &[])];
        let declared = loaded(&inventory, &[], &uncited).expect(targets);
        assert_eq!(
            tests(&declared, "kernel", "kernel"),
            ["k::control", "k::cited"]
        );
        // The shape rule refuses a record ahead of the id that record or another cites.
        let lacking = r#"{"id": "lacking", "job": "workspace", "tests": ["words::holds"]}"#;
        let records = [cited[0].clone(), lacking.to_owned()];
        let shape = "malformed catalog record 1 with id 'lacking': needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";
        let refused = Error::Refused(Refusal::new(TOOL_FAILURE, Text::from(shape)));
        assert_eq!(loaded(&inventory, &[], &records), Err(refused));
    }
}

/// A test another crate lists runs on an architecture by its own target's `unbuilt` list, and the
/// holder's list and ignores say nothing of it. A record whose one test its target declares
/// unbuilt has no runnable test there and is refused in that crate's name, and in both crates'
/// names where the holder's crate declares modules unbuilt for the architecture too. The holder's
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
/// holder's test of that id is required by no list.
const LISTED_BY_ANOTHER_CRATE: [&str; 0] = [];

/// `given_to_the_holder` is the list of `target` of `krate` by the derivation that gives each cited
/// test to the holder's crate: the target's own tests and, for a target that holds a catalog job,
/// each test that job's records cite, once and in their order, without the tests another required
/// target of the crate lists and the ones the registry ignores for the target.
fn given_to_the_holder(
    inventory: &Value,
    ignored: &HashSet<(String, String)>,
    catalog: &Value,
    (krate, target): (&str, &str),
) -> Vec<String> {
    let required = ["ordinary", krate, "required"];
    let mut tests = names(inventory, &[&required[..], &[target, "tests"]].concat());
    let Some(job) = at(inventory, &[&required[..], &[target, "catalog"]].concat()) else {
        return tests;
    };
    let others: HashSet<String> = entries(inventory, &required)
        .into_iter()
        .filter(|(other, _)| **other != target)
        .flat_map(|(_, witnesses)| names(witnesses, &["tests"]))
        .collect();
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

/// The checkout's declared lists are those of the derivation that gives each cited test to the
/// holder's crate, less the tests of [`LISTED_BY_ANOTHER_CRATE`]: no list of the committed catalog
/// changes by the rule until a record cites a test another crate lists, and such a record takes
/// exactly its named tests out of the holder's list.
#[test]
fn the_checkout_s_derived_lists_are_the_holder_s_less_the_named_tests_of_other_crates() {
    let (inventory, catalog) = (committed(INVENTORY), committed(CATALOG));
    let registry = checkout_registry(&inventory);
    let ignored: HashSet<(String, String)> = registry
        .rows()
        .iter()
        .map(|row| row.key())
        .filter(|key| key.cfg == "ordinary")
        .map(|key| (key.target.to_string(), key.id.to_string()))
        .collect();
    let top = top();
    let declared = load_inventory(
        &top.join(INVENTORY),
        &top.join(REGISTRY),
        &top.join(CATALOG),
    );
    let declared = declared.expect("the checkout's inventory declares");
    let (mut derived, mut taken) = (0, Vec::new());
    for (krate, _) in entries(&inventory, &["ordinary"]) {
        let krate = krate.to_string();
        for (target, witnesses) in entries(&inventory, &["ordinary", &krate, "required"]) {
            let (target, own) = (target.to_string(), names(witnesses, &["tests"]));
            let given = given_to_the_holder(&inventory, &ignored, &catalog, (&krate, &target));
            let found = tests(&declared, &krate, &target);
            derived += found.len() - own.len();
            taken.extend(given.iter().filter(|test| !found.contains(test)).cloned());
            let kept: Vec<&String> = given.iter().filter(|test| found.contains(test)).collect();
            assert_eq!(found.iter().collect::<Vec<_>>(), kept, "{krate}/{target}");
        }
    }
    assert!(
        derived > 0,
        "a holder's list gains the tests its job's records cite"
    );
    assert_eq!(
        taken, LISTED_BY_ANOTHER_CRATE,
        "a workspace record cites a test that a required target of another crate lists, so the \
         test left the holder's list. Check whether the holder's crate also holds a test function \
         of that id and which of the two the record means: the rule gives the id to the crate \
         that lists it and reports no second function. Then name the test in \
         LISTED_BY_ANOTHER_CRATE"
    );
}
