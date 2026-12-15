//! A test that a required target of another crate lists belongs to that crate's target. These
//! cases build an inventory, a registry and a catalog in a scratch directory and read what
//! [`load_inventory`] declares from them: the test stays out of the list of the target that holds the
//! catalog job, is runnable by its own target's rules, and is refused where a second required target
//! lists it. One case restates the derivation as it stood before that rule and holds the checkout's
//! declared lists to it, and [`checkout_with_tools_lists`] builds the inventory of the two lane cases.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::check::{at, names, string};
use super::{
    CATALOG, Error, INVENTORY, INVENTORY_MISMATCH, REGISTRY, Refusal, Registry, check_inventory,
    cited_tests, declare, load_inventory, load_registry,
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
const KERNEL: &str = r#"{"modules": ["k"], "tests": ["k::control"], "catalog": "workspace"}"#;
const UNIT: &str = r#"{"modules": ["u"], "tests": ["u::listed"]}"#;

/// The crate `tools` requires one test of its library and one of its test executable.
const TOOLS: &str = r#""tools": {"targets": ["tools_lib", "cases"], "required": {
  "tools_lib": {"modules": ["tools"], "tests": ["tools::alpha::tests::holds"]},
  "cases": {"modules": ["words"], "tests": ["words::holds"]}}}"#;

/// The crate `tools` with no required list, as the committed inventory holds the tools crate.
const BARE: &str = r#""tools": {"targets": ["tools_lib", "cases"]}"#;

fn inventory(kernel: &str, unit: &str, others: &str) -> String {
    TEMPLATE
        .replace("KERNEL", kernel)
        .replace("UNIT", unit)
        .replace("OTHERS", others)
}

/// A record of the `workspace` job that cites `tests`, with each field the catalog's shape rule asks.
fn record(id: &str, tests: &[&str]) -> String {
    let tests: Vec<String> = tests.iter().map(|test| format!("\"{test}\"")).collect();
    format!(
        r#"{{"id": "{id}", "property": "p", "transition": "t", "invariant": "i", "job": "workspace",
            "tests": [{}], "controls": [], "reference": "r"}}"#,
        tests.join(", ")
    )
}

/// `loaded` is the declaration of `inventory` under a registry that ignores the guest entry's test
/// and each `(target, id)` of `ignored`, and a catalog of `records`.
fn loaded(inventory: &str, ignored: &[(&str, &str)], records: &[String]) -> Result<Value, Error> {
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

fn tests(declared: &Value, krate: &str, target: &str) -> Vec<String> {
    names(declared, &["ordinary", krate, "required", target, "tests"])
}

fn mismatch(reason: &str) -> Error {
    Error::Refused(Refusal::new(INVENTORY_MISMATCH, Text::from(reason)))
}

/// A unit test of a tool, which the tools crate's library builds.
pub(crate) const TOOL_TEST: &str =
    "tools::lane_read::tests::each_word_the_lane_script_starts_is_one_the_tool_serves";

/// The word check, a case of the tools crate's test executable `tools`.
pub(crate) const WORD_CHECK: &str = "readiness_words::walking::every_word_row_of_the_tables_holds";

/// `checkout_with_tools_lists` returns what [`declare`] makes of the checkout's inventory with a
/// required list on each target of the tools crate, [`TOOL_TEST`] for its library and [`WORD_CHECK`]
/// for its test executable `tools`, under the checkout's registry, which it also returns, and the
/// checkout's catalog with one more workspace record that cites the two tests. The committed
/// inventory holds no such list, so the two cases of the lane's readers build theirs here.
pub(crate) fn checkout_with_tools_lists() -> (Value, Registry) {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |file: &str| {
        let text = fs::read_to_string(top.join(file)).expect("the document reads");
        json::parse(&text).expect("the document is JSON")
    };
    let (mut committed, mut catalog) = (read(INVENTORY), read(CATALOG));
    let required = format!(
        r#"{{"kestrike_tools": {{"modules": ["tools::lane_read"], "tests": ["{TOOL_TEST}"]}},
            "tools": {{"modules": ["readiness_words"], "tests": ["{WORD_CHECK}"]}}}}"#
    );
    let Some(Value::Object(tools)) = at_mut(&mut committed, &["ordinary", "kestrike-tools"]) else {
        panic!("the inventory holds the tools crate's entry");
    };
    assert!(tools.get("required").is_none());
    tools.insert("required", json::parse(&required).expect("JSON"));
    let record = record("checks-of-the-tools-crate", &[TOOL_TEST, WORD_CHECK]);
    let Some(Value::Array(records)) = at_mut(&mut catalog, &["records"]) else {
        panic!("the catalog holds its records");
    };
    records.push(json::parse(&record).expect("JSON"));
    assert_eq!(check_inventory(&committed), Ok(None));
    let baseline = at(&committed, &["baseline"]).and_then(string).unwrap();
    let registry = load_registry(&top.join(REGISTRY), &baseline).expect("the registry loads");
    let declared = declare(&committed, &registry, &catalog).expect("the inventory declares");
    (declared, registry)
}

fn at_mut<'v>(value: &'v mut Value, path: &[&str]) -> Option<&'v mut Value> {
    path.iter().try_fold(value, |value, name| match value {
        Value::Object(members) => members.get_mut(name),
        _ => None,
    })
}

/// The records cite a test no list holds, a test another target of the holder's crate lists and
/// two tests the tools crate's targets list. The holder's list gains the first alone, and each
/// other test stays in the one list that held it. Where the tools crate requires nothing, the
/// same records put both of its tests into the holder's list.
#[test]
fn a_cited_test_that_another_crate_lists_stays_out_of_the_holder_s_list() {
    let records = [
        record("mixed", &["k::cited", "u::listed", "words::holds"]),
        record("tool", &["tools::alpha::tests::holds", "k::more"]),
    ];
    let declared = loaded(&inventory(KERNEL, UNIT, TOOLS), &[], &records).unwrap();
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
        let cited = [record("word", &["k::cited", "words::holds"])];
        let reason = format!(
            "the required targets {targets} both list words::holds, which a catalog workspace record cites"
        );
        assert_eq!(loaded(&inventory, &[], &cited), Err(mismatch(&reason)));
        let uncited = [record("other", &["k::cited"])];
        let declared = loaded(&inventory, &[], &uncited).expect(targets);
        assert_eq!(
            tests(&declared, "kernel", "kernel"),
            ["k::control", "k::cited"]
        );
    }
}

/// A test another crate lists runs on an architecture by its own target's `unbuilt` list and
/// ignores, and the holder's say nothing of it. A record whose one test its target declares
/// unbuilt, or ignores, has no runnable test there and is refused; the holder's `unbuilt` list and
/// ignore of the same name leave the record standing, where they refuse it once no other crate
/// lists the test.
#[test]
fn a_test_another_crate_lists_is_runnable_by_its_own_target_s_rules() {
    let only = [record("only", &["words::holds"])];
    let bare = mismatch(
        "crate kernel declares unbuilt for aarch64 every runnable test of the catalog workspace records ['only'] in kernel",
    );
    let listed = r#""tests": ["words::holds"]"#;
    let gated = TOOLS.replace(
        listed,
        r#""tests": ["words::holds"], "unbuilt": {"aarch64": ["words"]}"#,
    );
    let gated = inventory(KERNEL, UNIT, &gated);
    assert_eq!(loaded(&gated, &[], &only), Err(bare.clone()));
    let beside = [record("beside", &["words::holds", "k::cited"])];
    assert!(loaded(&gated, &[], &beside).is_ok());
    let elsewhere = KERNEL.replace(
        r#""catalog""#,
        r#""unbuilt": {"aarch64": ["absent"]}, "catalog""#,
    );
    let ignoring = [("cases", "words::holds")];
    let refused = loaded(&inventory(&elsewhere, UNIT, TOOLS), &ignoring, &only);
    assert_eq!(refused, Err(bare.clone()));
    let own = KERNEL.replace(
        r#""catalog""#,
        r#""unbuilt": {"aarch64": ["words"]}, "catalog""#,
    );
    let ignoring = [("kernel", "words::holds")];
    let declared = loaded(&inventory(&own, UNIT, TOOLS), &ignoring, &only).unwrap();
    assert_eq!(tests(&declared, "kernel", "kernel"), ["k::control"]);
    assert_eq!(loaded(&inventory(&own, UNIT, BARE), &[], &only), Err(bare));
    // A target that ignores a test it requires is refused by its own crate's rule, as before.
    let ignoring = [("cases", "words::holds")];
    let refused = loaded(&inventory(KERNEL, UNIT, TOOLS), &ignoring, &only);
    let controls = "crate tools requires controls it ignores in cases: ['words::holds']";
    assert_eq!(refused, Err(mismatch(controls)));
}

fn members<'v>(value: &'v Value, path: &[&str]) -> Vec<(String, &'v Value)> {
    match at(value, path) {
        Some(Value::Object(members)) => members
            .iter()
            .map(|(name, member)| (name.to_string(), member))
            .collect(),
        _ => Vec::new(),
    }
}

/// `former` is the list of `target` of `krate` by the derivation as it stood before a record could
/// cite another crate's test: the target's own tests and, for a target that holds a catalog job,
/// each test that job's records cite, once and in their order, without the tests another required
/// target of the crate lists and the ones the registry ignores for the target.
fn former(
    committed: &Value,
    ignored: &HashSet<(String, String)>,
    catalog: &Value,
    krate: &str,
    target: &str,
) -> Vec<String> {
    let required = ["ordinary", krate, "required"];
    let mut tests = names(committed, &[&required[..], &[target, "tests"]].concat());
    let Some(job) = at(committed, &[&required[..], &[target, "catalog"]].concat()) else {
        return tests;
    };
    let others: HashSet<String> = members(committed, &required)
        .into_iter()
        .filter(|(other, _)| other != target)
        .flat_map(|(_, witnesses)| names(witnesses, &["tests"]))
        .collect();
    let Some(Value::Array(records)) = at(catalog, &["records"]) else {
        panic!("the catalog holds its records");
    };
    let mut seen = HashSet::new();
    for record in records
        .iter()
        .filter(|record| at(record, &["job"]) == Some(job))
    {
        for test in cited_tests(record).iter().map(ToString::to_string) {
            let ignores = ignored.contains(&(target.to_owned(), test.clone()));
            if seen.insert(test.clone()) && !others.contains(&test) && !ignores {
                tests.push(test);
            }
        }
    }
    tests
}

/// The checkout's declared lists are the former derivation's, less each test that a required
/// target of another crate lists: no list changes while no record cites such a test, and a record
/// that does takes exactly that test out of the holder's list.
#[test]
fn the_checkout_s_derived_lists_are_the_former_filter_s_less_the_tests_other_crates_list() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |file: &str| {
        let text = fs::read_to_string(top.join(file)).expect("the document reads");
        json::parse(&text).expect("the document is JSON")
    };
    let (committed, catalog) = (read(INVENTORY), read(CATALOG));
    let baseline = at(&committed, &["baseline"]).and_then(string).unwrap();
    let registry = load_registry(&top.join(REGISTRY), &baseline).expect("the registry loads");
    let ignored: HashSet<(String, String)> = registry
        .rows()
        .iter()
        .map(|row| row.key())
        .filter(|key| key.cfg == "ordinary")
        .map(|key| (key.target.to_string(), key.id.to_string()))
        .collect();
    let declared = load_inventory(
        &top.join(INVENTORY),
        &top.join(REGISTRY),
        &top.join(CATALOG),
    );
    let declared = declared.expect("the checkout's inventory declares");
    let mut derived = 0;
    for (krate, _) in members(&committed, &["ordinary"]) {
        let elsewhere: HashSet<String> = members(&committed, &["ordinary"])
            .into_iter()
            .filter(|(other, _)| *other != krate)
            .flat_map(|(_, entry)| members(entry, &["required"]))
            .flat_map(|(_, witnesses)| names(witnesses, &["tests"]))
            .collect();
        for (target, witnesses) in members(&committed, &["ordinary", &krate, "required"]) {
            let own = names(witnesses, &["tests"]);
            let mut expected = former(&committed, &ignored, &catalog, &krate, &target);
            let added = expected.split_off(own.len());
            derived += added.len();
            expected.extend(added.into_iter().filter(|test| !elsewhere.contains(test)));
            assert_eq!(
                tests(&declared, &krate, &target),
                expected,
                "{krate}/{target}"
            );
        }
    }
    assert!(
        derived > 0,
        "a holder's list gains the tests its job's records cite"
    );
    assert_eq!(
        at(&declared, &["asan", "required"]),
        at(&committed, &["asan", "required"])
    );
}
