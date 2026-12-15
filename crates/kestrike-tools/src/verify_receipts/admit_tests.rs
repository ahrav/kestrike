//! The case reads a scratch top that holds the inventory and the registry of the checkout this
//! crate stands in, whose root is two directories above `CARGO_MANIFEST_DIR`, beside that
//! checkout's catalog with one more record.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use super::Checkout;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::verify_receipts::records::malformed;

const FILES: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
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

/// A record the catalog's shape rule fails gives the declared inventory no test, and the read
/// keeps it in the catalog, where the admission's judgment refuses it by the rule's sentence.
#[test]
fn a_record_of_the_wrong_shape_gives_the_declaration_no_test_and_stays_for_the_admission() {
    let top = checkout();
    let scratch = Scratch::new("verify-receipts-admit");
    let lacking =
        r#"{"id": "lacking", "job": "workspace", "tests": ["unit::a_test_no_record_cites"]}"#;
    for name in FILES {
        let mut text = fs::read_to_string(top.join(name)).expect("the checkout's file reads");
        if name == FILES[2] {
            let mut catalog = json::parse(&text).expect("the catalog is JSON");
            let Value::Object(members) = &mut catalog else {
                panic!("the catalog is an object");
            };
            let Some(Value::Array(records)) = members.get_mut("records") else {
                panic!("the catalog holds a list of records");
            };
            records.push(json::parse(lacking).expect("the record is JSON"));
            text = json::line(&catalog);
        }
        let path = scratch.0.join(name);
        fs::create_dir_all(path.parent().expect("a directory")).expect("the directory is made");
        let mut file = fs::File::create_new(&path).expect("the file is new");
        file.write_all(text.as_bytes())
            .expect("the file is written");
    }
    let committed = Checkout::read(&top).expect("the checkout reads");
    let read = Checkout::read(&scratch.0).expect("the scratch top reads");
    assert_eq!(read.inventory, committed.inventory);
    let (held, kept) = (records(&committed.catalog), records(&read.catalog));
    assert_eq!(kept.len(), held.len() + 1);
    let refused = malformed(held.len(), &kept[held.len()], &read.fuzz).expect("a refusal");
    assert_eq!(refused.code, "malformed-record");
    assert_eq!(json::line(&refused.record), r#""lacking""#);
    assert_eq!(
        refused.reason.to_string(),
        "needs the fields ['id', 'property', 'transition', 'invariant', 'job', 'tests', 'controls', 'reference']"
    );
}
