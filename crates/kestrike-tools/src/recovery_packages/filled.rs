//! The committed manifest with the owner inputs an approved campaign supplies, and the open items that
//! the check still lists for each package of that manifest.

use crate::hit_gate::test_support::document;
use crate::json::{Integer, Object, Value};
use crate::text::Text;

pub(crate) const CUSTODY: &str = "no repeat binds the host's reservation and a clear custody check at \
                                  its start, so a direct lane run establishes no host exclusion";
pub(crate) const PROFILES: [&str; 2] = ["cr1-controller-reset", "pk1-process-kill"];

fn object(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn member<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    object(value)
        .get_mut(key)
        .unwrap_or_else(|| panic!("the manifest holds {key}"))
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Object(object) => object
            .iter()
            .map(|(key, _)| key.to_str().expect("a manifest key is UTF-8").to_owned())
            .collect(),
        other => panic!("an object, not {other:?}"),
    }
}

fn string(text: &str) -> Value {
    Value::String(Text::from(text))
}

/// The committed manifest with every platform row supported, both package profiles running on every
/// row, a repeat count of 2, the legs `restart` and `fenced`, and each package's injection approved by
/// `the platform owner`.
pub(crate) fn filled() -> Value {
    let mut document = document();
    let rows = keys(member(&mut document, "platforms"));
    for row in &rows {
        let platform = member(member(&mut document, "platforms"), row);
        object(platform).insert("supported", Value::Bool(true));
    }
    for profile in PROFILES {
        let mut runs = Object::new();
        for row in &rows {
            runs.insert(row.as_str(), string("runs"));
        }
        let profile = member(member(&mut document, "profiles"), profile);
        object(profile).insert("platforms", Value::Object(runs));
    }
    let p = member(&mut document, "packages");
    let interface = object(member(p, "interface"));
    interface.insert("repeats", Value::Integer(Integer::from(2u64)));
    let mut legs = Object::new();
    legs.insert("authority", string("restart"));
    legs.insert("coverage", string("fenced"));
    interface.insert("legs", Value::Object(legs));
    let packages = member(p, "packages");
    for name in keys(packages) {
        let package = object(member(packages, &name));
        let injection = package
            .get("injection")
            .cloned()
            .expect("a package names its injection");
        let mut authority = Object::new();
        authority.insert("approver", string("the platform owner"));
        authority.insert("injection", injection);
        package.insert("authority", Value::Object(authority));
    }
    document
}

/// The open items of package `name` of [`filled`], in the order the check lists them, beside its
/// unrun legs.
pub(crate) fn open_filled(name: &str) -> Vec<Text> {
    let document = document();
    let Value::Object(manifest) = &document else {
        panic!("the manifest is an object");
    };
    let Some(Value::Object(p)) = manifest.get("packages") else {
        panic!("the manifest holds its packages");
    };
    let Some(Value::String(owner)) = p.get("owner") else {
        panic!("the packages name their owner");
    };
    let restoration = match name {
        "CR-1" => "package CR-1 binds no record of each repeat's restoration outcome",
        "PK-1" => {
            "package PK-1 binds no record of each repeat's restoration outcome or of the deployment \
             owner's containment of the killed child's DMA"
        }
        other => panic!("{other} names no committed package"),
    };
    let mut native = Text::from("no native class and credit interface: ");
    native.push_text(owner);
    vec![native, Text::from(restoration), Text::from(CUSTODY)]
}
