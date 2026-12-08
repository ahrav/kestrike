//! The cases read the lanes of the checkout this crate stands in, whose root is two directories
//! above `CARGO_MANIFEST_DIR`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Domain, LaneKey, lane_domains};
use crate::json::{Integer, Text, Value};
use crate::selector;
use crate::verify_receipts::receipt::declared_lanes;
use crate::verify_receipts::shared::read_json;

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn inventories() -> (Vec<Text>, Value) {
    let top = checkout();
    let committed = read_json(&top.join(selector::INVENTORY)).unwrap();
    let committed: Vec<Text> = declared_lanes(&committed, true)
        .unwrap()
        .into_iter()
        .cloned()
        .collect();
    let declared = selector::load_inventory(
        &top.join(selector::INVENTORY),
        &top.join(selector::REGISTRY),
        &top.join(selector::CATALOG),
    )
    .unwrap();
    (committed, declared)
}

fn selected(event: &str) -> BTreeMap<LaneKey, Domain> {
    let (committed, declared) = inventories();
    lane_domains(event, &checkout(), &committed, &declared).unwrap()
}

fn lane<'a>(domains: &'a BTreeMap<LaneKey, Domain>, job: &str, module: Option<&str>) -> &'a Domain {
    domains
        .get(&(Text::from(job), module.map(Text::from)))
        .unwrap_or_else(|| panic!("no lane {job} {module:?}"))
}

#[test]
fn a_light_event_selects_the_fast_lanes_and_a_heavy_event_the_heavy_ones_too() {
    let light = selected("pull_request");
    assert_eq!(light, selected("push"));
    for job in ["workspace", "rc11", "campaigns", "search", "fuzz-smoke"] {
        lane(&light, job, None);
    }
    for (job, _) in light.keys() {
        let job = job.to_str().unwrap();
        assert!(
            ![
                "miri", "sweep", "loom", "genmc", "fuzz", "verus", "asan", "quint", "qemu", "kani",
                "tlc"
            ]
            .contains(&job),
            "a light event selects {job}"
        );
    }
    assert!(
        lane(&light, "rc11", None)
            .names
            .as_ref()
            .is_some_and(|names| !names.is_empty())
    );
    let heavy = selected("schedule");
    for (key, domain) in &light {
        assert_eq!(heavy.get(key), Some(domain), "{key:?}");
    }
    for job in ["miri", "sweep", "fuzz", "verus", "asan", "quint", "qemu"] {
        lane(&heavy, job, None);
    }
    assert!(
        heavy
            .keys()
            .any(|(job, module)| *job == "loom" && module.is_some())
    );
    // The schedule runs the scheduled profile and every other heavy event the pr profile.
    for job in ["genmc", "kani", "tlc"] {
        lane(&heavy, job, Some("scheduled"));
        lane(&selected("workflow_dispatch"), job, Some("pr"));
        assert!(!heavy.contains_key(&(Text::from(job), Some(Text::from("pr")))));
    }
    for job in ["fuzz", "verus", "asan", "kani", "tlc"] {
        let module = ["kani", "tlc"].contains(&job).then_some("scheduled");
        assert_eq!(*lane(&heavy, job, module), Domain::default(), "{job}");
    }
}

#[test]
fn a_counted_lane_declares_one_execution_for_each_test_and_seed() {
    let (_, declared) = inventories();
    let heavy = selected("schedule");
    let member = |value: &Value, name: &str| match value {
        Value::Object(members) => members.get(name).cloned().unwrap(),
        _ => panic!("no object"),
    };
    let sweep = member(&declared, "miri_sweep");
    let (Value::Array(tests), Value::Integer(seeds)) =
        (member(&sweep, "tests"), member(&sweep, "seeds"))
    else {
        panic!("the sweep's tests and seeds");
    };
    let seeds: usize = seeds.to_string().parse().unwrap();
    let domain = lane(&heavy, "sweep", None);
    assert_eq!(domain.count, Some(Integer::from(seeds * tests.len())));
    assert_eq!(
        domain.names.as_ref().map(|names| names.len()),
        Some(tests.len())
    );
    let Value::Array(tests) = member(&member(&declared, "qemu"), "tests") else {
        panic!("the qemu tests");
    };
    assert_eq!(
        lane(&heavy, "qemu", None).count,
        Some(Integer::from(tests.len()))
    );
    // A Loom module's domain leaves out its ignored tests, and the Quint lane's its blocked ones.
    let Value::Object(loom) = member(&declared, "loom") else {
        panic!("the loom modules");
    };
    for (module, row) in loom.iter() {
        let names = lane(&heavy, "loom", module.to_str()).names.clone().unwrap();
        let (Value::Array(tests), Value::Array(ignored)) =
            (member(row, "tests"), member(row, "ignored"))
        else {
            panic!("a loom module's tests and ignores");
        };
        assert_eq!(names.len(), tests.len() - ignored.len());
        for ignored in ignored {
            assert!(matches!(&ignored, Value::String(name) if !names.contains(name)));
        }
    }
    let quint = read_json(&checkout().join("verification/quint/expected.json")).unwrap();
    if let Value::Object(blocked) = member(&quint, "blocked") {
        let names = lane(&heavy, "quint", None).names.clone().unwrap();
        assert!(blocked.iter().all(|(name, _)| !names.contains(name)));
    }
}

#[test]
fn an_event_outside_the_policy_and_an_inventory_without_a_member_are_faults() {
    let (committed, declared) = inventories();
    let fault = lane_domains("release", &checkout(), &committed, &declared).unwrap_err();
    assert_eq!(fault.to_string(), "KeyError: 'release'");
    let Value::Object(mut pruned) = declared.clone() else {
        panic!("the declared inventory");
    };
    pruned.remove("miri_sweep");
    let pruned = Value::Object(pruned);
    assert!(lane_domains("push", &checkout(), &committed, &pruned).is_ok());
    let fault = lane_domains("schedule", &checkout(), &committed, &pruned).unwrap_err();
    assert_eq!(fault.to_string(), "KeyError: 'miri_sweep'");
    // A declaration that cannot be read below the given checkout is a crash, with no lane.
    let fault = lane_domains("push", Path::new("/nonexistent"), &committed, &declared).unwrap_err();
    assert!(
        fault
            .to_string()
            .starts_with("Crash: unreadable /nonexistent/verification/rc11/expected.json")
    );
}

#[test]
fn a_loom_module_s_ignored_test_is_outside_its_domain() {
    let (qualified, declared) = inventories();
    let Value::Object(mut declared) = declared else {
        panic!("the declared inventory");
    };
    let Some(Value::Object(loom)) = declared.get_mut("loom") else {
        panic!("the loom modules");
    };
    let module = loom.iter().next().unwrap().0.clone();
    let Some(Value::Object(row)) = loom.get_mut(module.to_str().unwrap()) else {
        panic!("a loom module");
    };
    let Some(Value::Array(tests)) = row.get("tests").cloned() else {
        panic!("a loom module's tests");
    };
    let Value::String(ignored) = tests[0].clone() else {
        panic!("a test's name");
    };
    row.insert("ignored", Value::Array(vec![tests[0].clone()]));
    let domains = lane_domains(
        "schedule",
        &checkout(),
        &qualified,
        &Value::Object(declared),
    )
    .unwrap();
    let names = lane(&domains, "loom", module.to_str())
        .names
        .clone()
        .unwrap();
    assert_eq!(names.len(), tests.len() - 1);
    assert!(!names.contains(&ignored));
}
