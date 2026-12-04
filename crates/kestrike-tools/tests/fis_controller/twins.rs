use kestrike_tools::json::Value;
use kestrike_tools::python::equal;

use crate::fis_support::{member, profiles};

#[test]
fn each_multi_attach_profile_is_its_single_twin_with_another_attachment_mode() {
    let profiles = profiles();
    let Value::Object(declared) = member(&profiles, &["profiles"]) else {
        panic!("the checked-in profiles are an object");
    };
    let mut twins = Vec::new();
    for (name, profile) in declared.iter() {
        if member(profile, &["attachment"]) != &Value::String("multi-attach-one".into()) {
            continue;
        }
        let name = name.to_string();
        let twin = name
            .strip_suffix("-multi-attach")
            .unwrap_or_else(|| panic!("{name} ends in -multi-attach"));
        let single = declared
            .get(twin)
            .unwrap_or_else(|| panic!("{name} has a single twin"));
        let Value::Object(mut changed) = profile.clone() else {
            panic!("{name} is an object");
        };
        changed.insert("attachment", Value::String("single".into()));
        assert!(equal(&Value::Object(changed), single), "{name}");
        twins.push(twin.to_owned());
    }
    twins.sort();
    assert_eq!(
        twins,
        ["fis-family-stop", "fis-read-latency", "fis-write-latency"]
    );
}
