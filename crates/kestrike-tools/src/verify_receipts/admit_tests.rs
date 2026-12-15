//! Each case reads a scratch top that holds the registry of the checkout this crate stands in,
//! whose root is two directories above `CARGO_MANIFEST_DIR`, beside that checkout's inventory and
//! catalog with the case's edits.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::Checkout;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::selector::{load_inventory, read_committed};
use crate::verify_receipts::records::{keyed, malformed};

const INVENTORY: &str = "scripts/test-inventory.json";
const REGISTRY: &str = "scripts/test-registry.json";
const CATALOG: &str = "verification/obligations.json";

const NEEDS_FIELDS: &str = "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']";

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn text(name: &str) -> String {
    fs::read_to_string(checkout().join(name)).expect("the checkout's file reads")
}

fn records(catalog: &Value) -> &[Value] {
    match catalog {
        Value::Object(top) => match top.get("records") {
            Some(Value::Array(records)) => records,
            other => panic!("a list of records, not {other:?}"),
        },
        other => panic!("a catalog, not {other:?}"),
    }
}

/// The checkout's catalog with the records of `more` ahead of its own, so a filter that stops at
/// the first record it drops keeps none of the checkout's.
fn catalog_with(more: &[&str]) -> String {
    let mut catalog = json::parse(&text(CATALOG)).expect("the catalog is JSON");
    let Value::Object(members) = &mut catalog else {
        panic!("the catalog is an object");
    };
    let Some(Value::Array(records)) = members.get_mut("records") else {
        panic!("the catalog holds a list of records");
    };
    let more = more.iter().map(|record| json::parse(record));
    records.splice(0..0, more.map(|record| record.expect("the record is JSON")));
    json::line(&catalog)
}

/// The checkout's inventory with `target` as the target of the qualified lane `lane`, or with
/// that lane's target removed.
fn inventory_with(lane: &str, target: Option<&str>) -> String {
    let mut inventory = json::parse(&text(INVENTORY)).expect("the inventory is JSON");
    let declared = match &mut inventory {
        Value::Object(top) => match top.get_mut("qualified") {
            Some(Value::Object(lanes)) => lanes.get_mut(lane),
            _ => None,
        },
        _ => None,
    };
    let Some(Value::Object(declared)) = declared else {
        panic!("the inventory declares the qualified lane {lane}");
    };
    match target {
        Some(target) => declared.insert("target", Value::String(target.into())),
        None => assert!(declared.remove("target").is_some(), "{lane} holds a target"),
    }
    json::line(&inventory)
}

/// `planted` makes a scratch top with the checkout's registry, `inventory` and `catalog`.
fn planted(inventory: &str, catalog: &str) -> Scratch {
    let scratch = Scratch::new("verify-receipts-admit");
    let registry = text(REGISTRY);
    for (name, text) in [
        (INVENTORY, inventory),
        (REGISTRY, registry.as_str()),
        (CATALOG, catalog),
    ] {
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().expect("a directory")).expect("the directory is made");
        let mut file = fs::File::create_new(&path).expect("the file is new");
        file.write_all(text.as_bytes())
            .expect("the file is written");
    }
    scratch
}

/// Each record of `read`'s catalog the shape rule fails under `read`'s own fuzz lanes, as the
/// admission names it: the record and the rule's sentence.
fn refused(read: &Checkout) -> Vec<String> {
    let kept = records(&read.catalog).iter().enumerate();
    kept.filter_map(|(index, record)| malformed(index, record, &read.fuzz))
        .map(|refusal| format!("{}: {}", json::line(&refusal.record), refusal.reason))
        .collect()
}

/// A record the catalog's shape rule fails gives the declared inventory no test, and the read
/// keeps it in the catalog, where the admission's judgment refuses it by the rule's sentence.
#[test]
fn a_record_of_the_wrong_shape_gives_the_declaration_no_test_and_stays_for_the_admission() {
    let lacking =
        r#"{"id": "lacking", "job": "workspace", "tests": ["unit::a_test_no_record_cites"]}"#;
    let scratch = planted(&text(INVENTORY), &catalog_with(&[lacking]));
    let top = checkout();
    let committed = Checkout::read(&top).expect("the checkout reads");
    // The checkout's catalog holds admitted records alone, so the selector's own load, which
    // filters none, declares the same inventory.
    let [inventory, registry, catalog] = [INVENTORY, REGISTRY, CATALOG].map(|name| top.join(name));
    let loaded = load_inventory(&inventory, &registry, &catalog).expect("the checkout loads");
    assert_eq!(committed.inventory, loaded);
    let read = Checkout::read(&scratch.0).expect("the scratch top reads");
    assert_eq!(read.inventory, committed.inventory);
    let (held, kept) = (records(&committed.catalog), records(&read.catalog));
    assert_eq!(kept.len(), held.len() + 1);
    assert_eq!(refused(&read), [format!(r#""lacking": {NEEDS_FIELDS}"#)]);
}

/// The inventory the selector checked names the lanes of the filter, of the declaration and of
/// the judgments. The first read of the inventory lends them no lane: where it holds another
/// lane as a fuzz lane, or a fuzz lane as a test lane, the checkout reads as under the selector's
/// read alone. Each bare record of a fuzz lane stays admitted, and a bare record of a test lane
/// gives the declaration no refusal and stays for the admission.
#[test]
fn the_inventory_the_selector_checked_alone_names_the_lanes() {
    let top = checkout();
    let committed = Checkout::read(&top).expect("the checkout reads");
    assert!(committed.fuzz.contains(&"fuzz-smoke".into()));
    assert!(committed.qualified.contains(&"campaigns".into()));
    let bare = r#"{"id": "bare", "property": "p", "transition": "t", "invariant": "i", "job": "campaigns", "tests": [], "controls": [], "reference": "r"}"#;
    let catalog = catalog_with(&[bare]);
    let checked = top.join(INVENTORY);
    for (lane, target) in [("campaigns", None), ("fuzz-smoke", Some("kestrike"))] {
        let scratch = planted(&inventory_with(lane, target), &catalog);
        let read = Checkout::read_through(&scratch.0, |_, registry, catalog| {
            read_committed(&checked, registry, catalog)
        });
        let read = read.unwrap_or_else(|fault| panic!("{lane}: {fault}"));
        assert_eq!(read.fuzz, committed.fuzz, "{lane}");
        assert_eq!(read.qualified, committed.qualified, "{lane}");
        assert_eq!(read.inventory, committed.inventory, "{lane}");
        assert_eq!(
            refused(&read),
            [r#""bare": needs a test or a control"#],
            "{lane}"
        );
    }
}

/// `apart` reads the top of `strict`, whose catalog the strict parse reads, with the selector
/// reading the catalog of `other`.
fn apart<'a>(strict: &'a Scratch, other: &Scratch) -> Checkout<'a> {
    let other = other.0.join(CATALOG);
    let read = Checkout::read_through(&strict.0, |inventory, registry, _| {
        read_committed(inventory, registry, &other)
    });
    read.expect("the scratch top reads")
}

/// The declaration takes its records from the strict parse of the catalog, the one the admission
/// judges. Where the selector's parse reads a record apart from the strict parse, the strict
/// parse decides: a record it admits gives the declaration its test, and a record it fails gives
/// none and stays for the admission.
#[test]
fn the_strict_parse_of_the_catalog_decides_what_the_declaration_takes() {
    let cited = "unit::a_test_no_record_cites";
    let sound = format!(
        r#"{{"id": "apart", "property": "p", "transition": "t", "invariant": "i", "job": "workspace", "tests": ["{cited}"], "controls": [], "reference": "r"}}"#
    );
    let lacking = sound.replace(r#", "reference": "r""#, "");
    let inventory = text(INVENTORY);
    let admitted = planted(&inventory, &catalog_with(&[&sound]));
    let failed = planted(&inventory, &catalog_with(&[&lacking]));
    let read = apart(&admitted, &failed);
    let whole = Checkout::read(&admitted.0).expect("the scratch top reads");
    assert!(json::line(&whole.inventory).contains(cited));
    assert_eq!(read.inventory, whole.inventory);
    assert_eq!(refused(&read), [""; 0]);
    let read = apart(&failed, &admitted);
    let top = checkout();
    let committed = Checkout::read(&top).expect("the checkout reads");
    assert!(!json::line(&committed.inventory).contains(cited));
    assert_eq!(read.inventory, committed.inventory);
    assert_eq!(refused(&read), [format!(r#""apart": {NEEDS_FIELDS}"#)]);
}

#[test]
fn an_inventory_that_repeats_a_member_is_an_unreadable_checkout() {
    let inventory = json::parse(&text(INVENTORY)).expect("the inventory is JSON");
    let once = json::line(&inventory);
    let twice = once.replacen('{', r#"{"qualified": {}, "#, 1);
    let catalog = text(CATALOG);
    let sound = planted(&once, &catalog);
    assert!(Checkout::read(&sound.0).is_ok());
    let scratch = planted(&twice, &catalog);
    let crash = match Checkout::read(&scratch.0) {
        Ok(_) => panic!("the read returns a crash"),
        Err(crash) => crash.to_string(),
    };
    let read = scratch.0.join(INVENTORY);
    assert_eq!(
        crash,
        format!(
            "Crash: unreadable {}: repeats the member 'qualified'",
            read.display()
        )
    );
}

fn catalog_of(records: &str) -> String {
    let mut catalog = json::parse(&text(CATALOG)).expect("the catalog is JSON");
    let Value::Object(members) = &mut catalog else {
        panic!("the catalog is an object");
    };
    let records = json::parse(records).expect("the records are JSON");
    members.insert("records", records);
    json::line(&catalog)
}

#[test]
fn a_records_map_or_text_gives_the_declaration_no_record_and_stays_for_the_admission() {
    let inventory = text(INVENTORY);
    let empty = planted(&inventory, &catalog_of("[]"));
    let declared = Checkout::read(&empty.0).expect("the scratch top reads");
    for records in [r#"{"x": 1, "y": 2}"#, r#""ab""#] {
        let scratch = planted(&inventory, &catalog_of(records));
        let [inventory, registry, catalog] =
            [INVENTORY, REGISTRY, CATALOG].map(|name| scratch.0.join(name));
        let loaded = load_inventory(&inventory, &registry, &catalog);
        let refusal = loaded.expect_err("a target names a catalog job, so the selector refuses");
        let needs = format!("malformed catalog record 0: {NEEDS_FIELDS}");
        assert_eq!(refusal.to_string(), needs, "{records}");
        let read = Checkout::read(&scratch.0).expect("the scratch top reads");
        assert_eq!(read.inventory, declared.inventory, "{records}");
        let places: Vec<String> = keyed(&read.catalog, &read.fuzz)
            .map(|refusal| json::line(&refusal.record))
            .collect();
        assert_eq!(places, ["0", "1"], "{records}");
    }
}
