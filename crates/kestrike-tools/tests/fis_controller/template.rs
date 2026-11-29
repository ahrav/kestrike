//! The experiment template and the binding of an observed experiment, on the rows of `rows.json`.

use kestrike_tools::fis_controller::{
    Binding, Failure, Opening, Section, Template, check_operator, least_latency,
};
use kestrike_tools::json::{Object, Text, Value};
use kestrike_tools::python::equal;

use crate::fis_support::rows::{ABSENT, RAISES, changed, rows, text};
use crate::fis_support::{VOLUME, member, operator, profiles, value};

fn section() -> Section {
    Section::new(Opening {
        profile: Text::from("fis-read-latency"),
        episode: Text::from("unit"),
        action: Value::Null,
        attachment: Value::Null,
        targets: Value::Null,
        test_timeout_io_us: Value::Null,
        production_timeout_io_us: Value::Null,
        kernel_nvme_io_timeout: None,
    })
}

fn built(function: &str, row: &Object) -> Value {
    let contract = changed(&operator("2"), row, "operator");
    let operator = check_operator(&contract).expect("the row's contract is admitted");
    let file = changed(&profiles(), row, "profiles");
    let name = row.get("profile").map_or("fis-read-latency", text);
    let profile = member(&file, &["profiles", name]);
    let profile_name = Text::from(name);
    let episode = Text::from(row.get("episode").map_or("unit", text));
    let default = least_latency(&profiles()).expect("the checked-in file holds the default");
    let least = row.get("least").unwrap_or(&default);
    let template = Template::new(&operator, profile, &profile_name, &episode);
    match function {
        "template" => {
            let request = Text::from(text(row.get("request").expect("the row's request")));
            match template.document(&request, least) {
                Ok(document) => document,
                Err(Failure::Unreadable(_)) => Value::String(RAISES.into()),
                Err(other) => panic!("the template ends with {other}"),
            }
        }
        "bound" => Value::Bool(template.bound(least, row.get("experiment").expect("a sample"))),
        "unbound" => {
            let Some(Value::Array(experiments)) = row.get("experiments") else {
                panic!("the row holds its samples");
            };
            let (mut binding, mut section) = (Binding::new(), section());
            let answers = experiments
                .iter()
                .map(|sample| Value::Bool(binding.unbound(&mut section, &template, least, sample)))
                .collect();
            let mut got = Object::new();
            got.insert("answers", Value::Array(answers));
            let recorded = section.get("unbound_targets").cloned();
            got.insert("targets", recorded.unwrap_or(Value::String(ABSENT.into())));
            got.insert("checked", Value::Bool(binding.checked()));
            Value::Object(got)
        }
        other => panic!("no function {other}"),
    }
}

fn hold(function: &str, case: &str) -> Vec<(usize, Value)> {
    rows(function, case)
        .into_iter()
        .map(|(at, row)| {
            let (got, want) = (
                built(function, &row),
                row.get("want").expect("the row's value"),
            );
            let same = if function == "template" {
                got == *want
            } else {
                equal(&got, want)
            };
            assert!(same, "row {at}: {got:?} is not {want:?}");
            (at, got)
        })
        .collect()
}

#[test]
fn the_disabled_direction_takes_the_target_type_s_least_latency() {
    for (at, document) in hold("template", "least") {
        let parameters = member(&document, &["actions", "fault", "parameters"]);
        let read = |key| text(member(parameters, &[key])).to_owned();
        assert_eq!(
            (
                read("readIOLatencyMilliseconds"),
                read("writeIOPercentage"),
                read("writeIOLatencyMilliseconds")
            ),
            ("1".to_owned(), "0.1".to_owned(), "1".to_owned()),
            "row {at}"
        );
    }
}

#[test]
fn the_target_arns_take_the_partition_of_the_operator_s_role() {
    for (at, document) in hold("template", "partition") {
        assert_eq!(
            *member(&document, &["targets", "Volumes", "resourceArns"]),
            value(&format!(
                r#"["arn:aws-us-gov:ec2:us-gov-west-1:111122223333:volume/{VOLUME}"]"#
            )),
            "row {at}"
        );
    }
}

#[test]
fn the_template_holds_the_contract_the_profile_the_episode_and_the_request() {
    let held = hold("template", "template");
    let refused = held
        .iter()
        .filter(|(_, got)| *got == Value::String(RAISES.into()))
        .count();
    assert_eq!(refused, 4, "a profile without a member the template reads");
    assert!(held.len() > refused);
}

#[test]
fn an_experiment_is_bound_by_its_action_its_targets_its_role_and_its_stop_conditions() {
    let held = hold("bound", "binding");
    let bound = held
        .iter()
        .filter(|(_, got)| *got == Value::Bool(true))
        .count();
    assert!(bound >= 4, "each template binds its own experiment");
    assert!(
        held.len() > 4 * bound,
        "most rows change one member and are unbound"
    );
}

#[test]
fn the_binding_is_made_once_and_every_later_call_answers_from_the_record() {
    assert!(hold("unbound", "binding").len() > 10);
}

#[test]
fn unbound_targets_that_are_arrays_are_recorded_as_an_empty_list() {
    let contract = operator("2");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let file = profiles();
    let (profile_name, episode) = (Text::from("fis-read-latency"), Text::from("unit"));
    let profile = member(&file, &["profiles", "fis-read-latency"]);
    let template = Template::new(&operator, profile, &profile_name, &episode);
    let least = least_latency(&file).expect("the file holds the default");
    let sample = value(r#"{"targets": {"Volumes": {"resourceArns": [["b"], ["a"]]}}}"#);
    let (mut binding, mut section) = (Binding::new(), section());
    assert!(binding.unbound(&mut section, &template, &least, &sample));
    assert_eq!(section.get("unbound_targets"), Some(&value("[]")));
}

/// A profile whose action is the number 1 binds an observed `actionId` that Python counts equal to
/// 1, the boolean `true` and the float 1.0 included, and no other value.
#[test]
fn an_action_id_binds_by_its_value_across_numbers_and_booleans() {
    let contract = operator("2");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let file = profiles();
    let Value::Object(mut profile) = member(&file, &["profiles", "fis-pause"]).clone() else {
        panic!("a profile is an object");
    };
    profile.insert("action", value("1"));
    let profile = Value::Object(profile);
    let (profile_name, episode) = (Text::from("fis-pause"), Text::from("unit"));
    let template = Template::new(&operator, &profile, &profile_name, &episode);
    let least = least_latency(&file).expect("the file holds the default");
    let own = template
        .document(&Text::new(), &least)
        .expect("the template is built");
    assert!(template.bound(&least, &own));
    for (observed, bound) in [
        (Value::Bool(true), true),
        (value("1.0"), true),
        (value("2"), false),
        (Value::Bool(false), false),
        (value("\"1\""), false),
    ] {
        let Value::Object(mut other) = own.clone() else {
            panic!("a template is an object");
        };
        let Some(Value::Object(actions)) = other.get_mut("actions") else {
            panic!("a template holds its actions");
        };
        let Some(Value::Object(fault)) = actions.get_mut("fault") else {
            panic!("a template holds its fault");
        };
        fault.insert("actionId", observed.clone());
        assert_eq!(
            template.bound(&least, &Value::Object(other)),
            bound,
            "{observed:?}"
        );
    }
}

#[test]
fn the_binding_compares_with_the_least_latency_it_is_given() {
    let contract = operator("2");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let file = profiles();
    let (profile_name, episode) = (Text::from("fis-read-latency"), Text::from("unit"));
    let profile = member(&file, &["profiles", "fis-read-latency"]);
    let template = Template::new(&operator, profile, &profile_name, &episode);
    let (created, later) = (value("10"), value("1"));
    let sent = template
        .document(&Text::from("request"), &created)
        .expect("the template is built");
    let edited = template
        .document(&Text::from("request"), &later)
        .expect("the template is built");
    assert_ne!(sent, edited);
    assert!(template.bound(&created, &sent));
    assert!(!template.bound(&later, &sent));
    assert!(template.bound(&later, &edited));
    for (sample, unbound) in [(&sent, true), (&edited, false)] {
        let (mut binding, mut section) = (Binding::new(), section());
        assert_eq!(
            binding.unbound(&mut section, &template, &later, sample),
            unbound
        );
    }
}

#[test]
fn a_template_member_the_profile_lacks_fails_the_step_with_its_sentence() {
    let contract = operator("2");
    let operator = check_operator(&contract).expect("the contract is admitted");
    let file = profiles();
    let (name, episode) = (Text::from("fis-read-latency"), Text::from("unit"));
    let least = least_latency(&file).expect("the checked-in file holds the default");
    for key in ["duration_seconds", "action", "read", "write", "latency_ms"] {
        let Value::Object(mut profile) = member(&file, &["profiles", "fis-read-latency"]).clone()
        else {
            panic!("a profile is an object");
        };
        profile
            .remove(key)
            .unwrap_or_else(|| panic!("the profile holds {key}"));
        let profile = Value::Object(profile);
        let template = Template::new(&operator, &profile, &name, &episode);
        assert_eq!(
            template.document(&Text::from("request"), &least),
            Err(Failure::Unreadable(Text::from(format!(
                "the FIS profile holds no {key}"
            )))),
            "{key}"
        );
    }
}
