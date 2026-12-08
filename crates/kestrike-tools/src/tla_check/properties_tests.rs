use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;

use super::document;
use crate::json::Value;
use crate::paths::tests::Scratch;
use crate::tla_check::Case;

const MODEL: &str = "---- MODULE Small ----\r\nSafe == TRUE\r\nRebound == TRUE\r\nSafety == Safe /\\ Rebound\r\nLive == TRUE\r\n====\r\n";
const CONFIG: &str = "SPECIFICATION Spec\nINVARIANTS Safety Rebound Missing\nPROPERTY Live\nCONSTANT Rebound <- Safe\n";

fn fixture() -> (Scratch, Case) {
    let scratch = Scratch::new("tla-properties");
    fs::create_dir(scratch.0.join("tla")).unwrap();
    fs::write(scratch.0.join("tla/Small.tla"), MODEL).unwrap();
    fs::write(scratch.0.join("tla/Small.cfg"), CONFIG).unwrap();
    let plan = Case::new("made", "Small.cfg", "Small", "Small.tla", &[]);
    (scratch, plan)
}

fn answer(top: &Path, case: Case) -> Value {
    document(top, OsStr::new("Small.tla"), &[case]).unwrap()
}

#[test]
fn the_checked_properties_are_bound_to_the_raw_model_bytes() {
    use crate::tla_check::recorded_support::{case_of, object_of, rows, text_of};

    let held = rows(
        "properties_recorded.json",
        include_str!("properties_recorded.json"),
    );
    assert_eq!(held.len(), 4);
    for row in held {
        assert_eq!(row.function, "properties");
        let [name, model, base, case] = row.arguments.as_slice() else {
            panic!("a properties row")
        };
        let (scratch, _) = fixture();
        fs::write(scratch.0.join("tla/Small.tla"), text_of(model)).unwrap();
        fs::write(scratch.0.join("tla/Small.cfg"), text_of(base)).unwrap();
        let actual = answer(&scratch.0, case_of(object_of(case)));
        assert_eq!(actual, row.result.unwrap(), "{}", text_of(name));
    }
}

#[test]
fn plural_rebinding_and_the_safety_selection_change_the_property_set() {
    let (scratch, plan) = fixture();
    let base = scratch.0.join("tla/Small.cfg");
    let plural = CONFIG.replace("CONSTANT ", "CONSTANTS ");
    for (config, expected) in [
        (plural.clone(), &["Live", "Safe", "Safety"][..]),
        (plural.replace("Safety Rebound", "Rebound"), &["Live"][..]),
    ] {
        fs::write(&base, config).expect("the base is written");
        let Value::Object(found) = answer(&scratch.0, plan.clone()) else {
            panic!("a properties document");
        };
        let wanted = Value::Array(
            expected
                .iter()
                .map(|name| Value::String((*name).into()))
                .collect(),
        );
        assert_eq!(found.get("properties"), Some(&wanted));
    }
}

#[test]
fn a_base_outside_the_models_is_an_unreadable_document() {
    let (scratch, plan) = fixture();
    let source = scratch.0.join("tla/Small.cfg");
    assert!(
        matches!(answer(&scratch.0, plan.clone()), Value::Object(value) if value.get("unreadable").is_none())
    );
    let outside = scratch.0.join("Small.cfg");
    fs::rename(&source, &outside).unwrap();
    symlink(&outside, &source).unwrap();
    let Value::Object(found) = answer(&scratch.0, plan) else {
        panic!("an unreadable document")
    };
    assert_eq!(found.len(), 1);
    let Some(Value::String(reason)) = found.get("unreadable") else {
        panic!("an unreadable reason")
    };
    assert!(reason.to_string().contains("resolves outside"));
}
