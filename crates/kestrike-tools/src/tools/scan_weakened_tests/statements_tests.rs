use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use super::{asserted, functions};
use crate::json::{self, Value};

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn document(path: &str) -> Value {
    let text = fs::read_to_string(checkout().join(path)).expect("the committed file reads");
    json::parse(&text).expect("the committed file is JSON")
}

fn object(value: &Value) -> &json::Object {
    let Value::Object(object) = value else {
        panic!("{value:?} is no object")
    };
    object
}

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("the directory is listed") {
        let path = entry.expect("the entry reads").path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|kind| kind == "rs") {
            found.push(path);
        }
    }
}

/// The names come from the lanes' own lists: the cases of the inventory's `loom` map, and the harnesses and
/// the band checks of the Kani declaration. Each stands in a function that the scan reads as a proof's and
/// that asserts, so the scan sees each of them lose its statement. A control whose statement is a
/// `kani::cover!` alone asserts nothing, and the declaration counts its covers.
#[test]
fn each_loom_case_and_each_kani_harness_of_the_checkout_is_read_with_its_assertions() {
    let (inventory, declared) = (
        document("scripts/test-inventory.json"),
        document("verification/kani/expected.json"),
    );
    let mut named: BTreeSet<String> = BTreeSet::new();
    for (_, module) in object(object(&inventory).get("loom").expect("the Loom map")).iter() {
        let Some(Value::Array(tests)) = object(module).get("tests") else {
            panic!("the module lists its tests")
        };
        named.extend(tests.iter().map(|test| match test {
            Value::String(test) => test.to_string(),
            other => panic!("{other:?} is no name"),
        }));
    }
    let singles = object(object(&declared).get("singles").expect("the singles"));
    named.extend(singles.iter().map(|(name, _)| name.to_string()));
    for (_, family) in object(object(&declared).get("families").expect("the families")).iter() {
        match object(family).get("check") {
            Some(Value::String(check)) => named.insert(check.to_string()),
            other => panic!("{other:?} is no check"),
        };
    }
    let mut read = BTreeSet::new();
    let mut paths = Vec::new();
    for package in ["kestrike", "kept-threads"] {
        sources(
            &checkout().join("crates").join(package).join("src"),
            &mut paths,
        );
    }
    for path in paths {
        let text = fs::read_to_string(&path).expect("the source reads");
        if text.contains("kani") || text.contains("loom") {
            let covered: BTreeSet<String> = functions(&text)
                .into_iter()
                .filter(|function| text[function.body.clone()].contains("kani::cover!"))
                .map(|function| function.name)
                .collect();
            let proofs = asserted("crates/a/src/a.rs", &text)
                .into_iter()
                .filter(|stated| {
                    stated.proof && (stated.count > 0 || covered.contains(&stated.name))
                });
            read.extend(proofs.map(|stated| super::last(&stated.name).to_owned()));
        }
    }
    let unread: Vec<&String> = named
        .iter()
        .filter(|name| !read.contains(super::last(name)))
        .collect();
    assert!(named.len() > 200, "{}", named.len());
    assert_eq!(unread, Vec::<&String>::new());
}
