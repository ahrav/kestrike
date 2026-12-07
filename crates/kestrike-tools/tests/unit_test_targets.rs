use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::json::{self, Value};
use regex::Regex;

use crate::pre_push_checks::push::top;

const STORAGE_LIBRARY: [(&str, &str); 34] = [
    ("barrier_tests.rs", "storage::barrier_tests::"),
    ("churn_tests.rs", "storage::churn_tests::"),
    ("credit_model.rs", "storage::credit_model::"),
    ("device/arena_tests.rs", "storage::device::arena_tests::"),
    ("device/nic_tests.rs", "storage::device::nic_tests::"),
    ("device/pool_tests.rs", "storage::device::pool_tests::"),
    (
        "device/spdk/hardware_tests.rs",
        "storage::device::spdk::hardware_tests::",
    ),
    (
        "device/spdk/staging_tests.rs",
        "storage::device::spdk::staging_tests::",
    ),
    (
        "device/spdk/statistics/statistics_model.rs",
        "storage::device::spdk::statistics::statistics_model::",
    ),
    ("durable_prefix_model.rs", "storage::durable_prefix_model::"),
    ("escrow_model.rs", "storage::escrow_model::"),
    ("fill_model.rs", "storage::fill_model::"),
    ("gate.rs", "storage::gate::tests::"),
    ("grace_model.rs", "storage::grace_model::"),
    ("init.rs", "storage::init::tests::"),
    ("keyops_replay_tests.rs", "storage::keyops_replay_tests::"),
    ("lease.rs", "storage::lease::tests::"),
    ("litmus_tests.rs", "storage::litmus_tests::"),
    ("lookup_model.rs", "storage::lookup_model::"),
    ("lookup_tests.rs", "storage::lookup_tests::"),
    ("parked_model.rs", "storage::parked_model::"),
    ("policy_model.rs", "storage::policy_model::"),
    (
        "portable/segment_v2_barrier_tests.rs",
        "storage::portable::segment_v2_barrier_tests::",
    ),
    (
        "portable/segment_v2_tests.rs",
        "storage::portable::segment_v2_tests::",
    ),
    ("publication_model.rs", "storage::publication_model::"),
    ("publication_tests.rs", "storage::publication_tests::"),
    ("readiness.rs", "storage::readiness::authority_model::"),
    ("record/crc32c_tests.rs", "storage::record::crc32c_tests::"),
    (
        "volume/helpers_model.rs",
        "storage::volume::helpers_model::",
    ),
    (
        "volume/lifecycle_tests.rs",
        "storage::volume::lifecycle_tests::",
    ),
    ("volume/warm_model.rs", "storage::volume::warm_model::"),
    ("weak_memory_tests.rs", "storage::weak_memory_tests::"),
    ("writable_model.rs", "storage::writable_model::"),
    ("writable_tests.rs", "storage::writable_tests::"),
];

const FAILOVER_LIBRARY: [(&str, &str); 7] = [
    (
        "creation_replay_tests.rs",
        "failover::reconcile_tests::creation_replay::",
    ),
    (
        "detect_route_replay_tests.rs",
        "failover::detect_route_replay_tests::",
    ),
    (
        "loss_replay_tests.rs",
        "failover::reconcile_tests::loss_replay::",
    ),
    (
        "planned/request_tests.rs",
        "failover::planned::request::tests::",
    ),
    ("report/sha256_tests.rs", "failover::report::sha256_tests::"),
    (
        "standbys_replay_tests.rs",
        "failover::reconcile_tests::standbys_replay::",
    ),
    ("tenure_replay_tests.rs", "failover::tenure_replay_tests::"),
];

const OWN: &str = "macro_rules! unit_test {";
const SOURCE: &str = "crates/kestrike/src";

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn document(path: &str) -> Value {
    json::parse(&read(&top().join(path))).unwrap_or_else(|error| panic!("{path}: {error:?}"))
}

fn member<'v>(value: &'v Value, key: &str) -> &'v Value {
    match value {
        Value::Object(members) => members
            .get(key)
            .unwrap_or_else(|| panic!("the object holds no member {key}")),
        other => panic!("{other:?} holds no member {key}"),
    }
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text
            .to_str()
            .expect("a JSON string of the checkout is UTF-8"),
        other => panic!("{other:?} is no string"),
    }
}

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    items(value).iter().map(text)
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in
        fs::read_dir(directory).unwrap_or_else(|error| panic!("{}: {error}", directory.display()))
    {
        let path = entry.expect("a source directory lists").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

fn own_macros(directory: &Path) -> BTreeSet<String> {
    let mut found = Vec::new();
    sources(directory, &mut found);
    found
        .into_iter()
        .filter(|path| path != &directory.join("mod.rs") && read(path).contains(OWN))
        .map(|path| {
            let relative = path
                .strip_prefix(directory)
                .expect("a source lies under its directory");
            relative
                .to_str()
                .expect("a source path is UTF-8")
                .to_owned()
        })
        .collect()
}

fn prefixes(table: &[(&'static str, &'static str)]) -> Vec<&'static str> {
    table.iter().map(|&(_, prefix)| prefix).collect()
}

fn cited() -> BTreeSet<String> {
    let catalog = document("verification/obligations.json");
    let mut cited = BTreeSet::new();
    for record in items(member(&catalog, "records")) {
        if text(member(record, "job")) == "workspace" {
            cited.extend(strings(member(record, "tests")).map(str::to_owned));
            for control in items(member(record, "controls")) {
                cited.insert(text(member(control, "test")).to_owned());
            }
        }
    }
    cited
}

fn net_library() -> BTreeSet<String> {
    let net = top().join(SOURCE).join("net");
    let text = read(&net.join("mod.rs"));
    let (above, _) = text
        .split_once(OWN)
        .expect("net/mod.rs defines its `unit_test!`");
    let declared =
        Regex::new(r"(?m)^(?:pub(?:\([^)]*\))? )?mod (\w+);").expect("the pattern compiles");
    let mut stays: BTreeSet<String> = declared
        .captures_iter(above)
        .map(|found| format!("net::{}::", &found[1]))
        .collect();
    for entry in fs::read_dir(&net).expect("net lists") {
        let path = entry.expect("net lists").path();
        let stem = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_owned();
        if path.extension().is_some_and(|extension| extension == "rs")
            && stem != "mod"
            && read(&path).contains(OWN)
        {
            stays.insert(format!("net::{stem}::"));
        }
    }
    stays
}

fn named_storage_tests() -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    let registry = document("scripts/test-registry.json");
    for row in items(member(&registry, "rows")) {
        if text(member(row, "cfg")) == "ordinary" && text(member(row, "target")) == "kestrike" {
            named.insert(text(member(row, "id")).to_owned());
        }
    }
    let inventory = document("scripts/test-inventory.json");
    if let Value::Object(models) = member(&inventory, "loom") {
        for (_, model) in models.iter() {
            if text(member(model, "target")) == "kestrike" {
                named.extend(strings(member(model, "tests")).map(str::to_owned));
            }
        }
    }
    let miri = member(&inventory, "miri");
    named.extend(strings(member(miri, "tests")).map(str::to_owned));
    for control in items(member(miri, "controls")) {
        named.insert(text(member(control, "test")).to_owned());
    }
    named.extend(strings(member(member(&inventory, "miri_sweep"), "tests")).map(str::to_owned));
    if let Value::Object(lanes) = member(&inventory, "qualified") {
        for (_, lane) in lanes.iter() {
            let Value::Object(fields) = lane else {
                panic!("a qualified lane is an object")
            };
            if fields.get("target").map(text) == Some("kestrike") {
                for row in items(member(lane, "rows")) {
                    named.extend(strings(member(row, "tests")).map(str::to_owned));
                }
            }
        }
    }
    let profiles = read(&top().join("scripts/hardware-profiles.json"));
    let case = Regex::new(r#""case": "(storage::[^"]+)""#).expect("the pattern compiles");
    named.extend(
        case.captures_iter(&profiles)
            .map(|found| found[1].to_owned()),
    );
    let token = Regex::new(r"\bstorage::\w+(?:::\w+)+").expect("the pattern compiles");
    for path in [
        "scripts/rust-lane.sh",
        "verification/barriers/expected.json",
        "verification/orderings/expected.json",
        "quint/keyops_check.py",
    ] {
        named.extend(
            token
                .find_iter(&read(&top().join(path)))
                .map(|found| found.as_str().to_owned()),
        );
    }
    named.retain(|test| test.starts_with("storage::"));
    named
}

#[test]
fn the_modules_of_storage_that_keep_their_tests_in_the_library_are_the_ones_a_lane_names_there() {
    let source = top().join(SOURCE).join("storage");
    let text_of_mod = read(&source.join("mod.rs"));
    let (above, below) = text_of_mod
        .split_once(OWN)
        .expect("storage/mod.rs defines the `unit_test!` of the modules declared below it");
    assert!(
        below.starts_with(
            "\n    ($($test:tt)*) => { $crate::storage_unit_test! { $($test)* } };\n}\n"
        ),
        "the `unit_test!` of storage/mod.rs hands its tests to `storage_unit_test!`"
    );
    let declared =
        Regex::new(r"(?m)^(?:pub(?:\([^)]*\))? )?mod \w+;").expect("the pattern compiles");
    assert!(
        !declared.is_match(above),
        "storage/mod.rs declares no module above its `unit_test!`"
    );
    let expected: BTreeSet<String> = STORAGE_LIBRARY
        .iter()
        .map(|&(file, _)| file.to_owned())
        .collect();
    assert_eq!(
        own_macros(&source),
        expected,
        "the modules of storage that define their own `unit_test!`"
    );
    for (file, _) in STORAGE_LIBRARY {
        assert!(
            read(&source.join(file))
                .contains("($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };"),
            "{file} hands its tests to `library_unit_test!`"
        );
    }
    let library = prefixes(&STORAGE_LIBRARY);
    let named = named_storage_tests();
    let strays: Vec<&String> = named
        .iter()
        .filter(|test| !library.iter().any(|prefix| test.starts_with(prefix)))
        .collect();
    assert_eq!(
        strays,
        Vec::<&String>::new(),
        "a test of storage that a lane runs in the library's target by name builds in storage_unit"
    );
    let registry = document("scripts/test-registry.json");
    let misplaced: Vec<&str> = items(member(&registry, "rows"))
        .iter()
        .filter(|row| text(member(row, "target")) == "kestrike")
        .map(|row| text(member(row, "id")))
        .filter(|id| {
            id.starts_with("storage::") && !library.iter().any(|prefix| id.starts_with(prefix))
        })
        .collect();
    assert_eq!(
        misplaced,
        Vec::<&str>::new(),
        "a registry row of any cfg binds a test of storage_unit to the library's target"
    );
    let idle: Vec<&&str> = library
        .iter()
        .filter(|prefix| !named.iter().any(|test| test.starts_with(**prefix)))
        .collect();
    assert_eq!(
        idle,
        Vec::<&&str>::new(),
        "a module of storage keeps its tests in the library's target and no lane names one there"
    );
    let inventory = document("scripts/test-inventory.json");
    let required = member(
        member(member(&inventory, "ordinary"), "kestrike"),
        "required",
    );
    let entry = member(required, "storage_unit");
    assert_eq!(
        strings(member(entry, "modules")).collect::<Vec<_>>(),
        ["storage", "storage::oracle_custody_tests"]
    );
    let declared: BTreeSet<&str> = strings(member(entry, "tests")).collect();
    let moved = |test: &str| {
        let path = format!("{test}::");
        path.starts_with("storage::") && !library.iter().any(|prefix| path.starts_with(prefix))
    };
    let cited = cited();
    let missing: Vec<&String> = cited
        .iter()
        .filter(|test| moved(test) && !declared.contains(test.as_str()))
        .collect();
    assert_eq!(
        missing,
        Vec::<&String>::new(),
        "a cited test of storage_unit is missing from its entry"
    );
    let unbuilt: Vec<&&str> = declared.iter().filter(|test| !moved(test)).collect();
    assert_eq!(
        unbuilt,
        Vec::<&&str>::new(),
        "storage_unit's entry names a test the target does not build"
    );
    assert!(
        declared.iter().any(|test| !cited.contains(*test)),
        "storage_unit's entry holds its anchors"
    );
    let kept: Vec<&str> = strings(member(member(required, "kestrike"), "tests"))
        .chain(strings(member(member(required, "kestrike"), "modules")))
        .filter(|test| moved(test))
        .collect();
    assert_eq!(
        kept,
        Vec::<&str>::new(),
        "the library's entry names a test or module of storage_unit"
    );
}

#[test]
fn each_stored_plant_names_the_test_target_that_builds_its_proof() {
    let failover = top().join(SOURCE).join("failover");
    let expected: BTreeSet<String> = FAILOVER_LIBRARY
        .iter()
        .map(|&(file, _)| file.to_owned())
        .collect();
    assert_eq!(
        own_macros(&failover),
        expected,
        "the modules of failover that define their own `unit_test!`"
    );
    let mut stays: Vec<String> = net_library().into_iter().collect();
    stays.extend(prefixes(&FAILOVER_LIBRARY).into_iter().map(str::to_owned));
    stays.extend(prefixes(&STORAGE_LIBRARY).into_iter().map(str::to_owned));
    let builds_in = |proof: &str| -> Option<&'static str> {
        if stays
            .iter()
            .any(|prefix| proof.starts_with(prefix.as_str()))
        {
            return None;
        }
        match proof.split_once("::").map(|(first, _)| first) {
            Some("net") => Some("net_unit"),
            Some("failover") => Some("failover_unit"),
            Some("storage") => Some("storage_unit"),
            _ => None,
        }
    };
    assert_eq!(
        [
            "net::put_tests::a_case",
            "net::client::tests::a_case",
            "failover::route_tests::a_case",
            "failover::report::sha256_tests::a_case",
            "storage::hit_tests::a_case",
            "storage::publication_tests::a_case",
            "bind::eni_tests::a_case",
        ]
        .map(builds_in),
        [
            Some("net_unit"),
            None,
            Some("failover_unit"),
            None,
            Some("storage_unit"),
            None,
            None
        ]
    );
    let store = top().join("verification/plants");
    let mut net = false;
    let mut count = 0;
    for entry in fs::read_dir(&store).expect("the plant store lists") {
        let record = entry
            .expect("the plant store lists")
            .path()
            .join("plant.json");
        if !record.is_file() {
            continue;
        }
        count += 1;
        let plant = json::parse(&read(&record))
            .unwrap_or_else(|error| panic!("{}: {error:?}", record.display()));
        let Value::Object(fields) = &plant else {
            panic!("{} holds an object", record.display())
        };
        let proof = text(member(&plant, "proof"));
        let named = fields.get("target").map(text);
        assert_eq!(
            named,
            builds_in(proof),
            "{} names another test target than the one that builds its proof {proof}",
            record.display()
        );
        net |= proof.starts_with("net::");
    }
    assert!(count > 0, "the plant store holds records");
    assert!(net, "the plant store holds a proof of net");
}
