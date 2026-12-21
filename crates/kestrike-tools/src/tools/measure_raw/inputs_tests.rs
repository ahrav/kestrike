use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;

use super::*;

pub(in super::super) const COMMIT: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f901a2b3c4";

pub(in super::super) fn complete() -> BTreeMap<&'static str, OsString> {
    [
        ("KESTRIKE_CELL_RUN", "noise-01"),
        ("KESTRIKE_CELL_CLASS", "noise"),
        ("KESTRIKE_CELL_COMMIT", COMMIT),
        ("KESTRIKE_CELL_DEVICE", "/dev/nvme1n1"),
        ("KESTRIKE_CELL_BYTES", "1073741824"),
        ("KESTRIKE_CELL_STATE", "/var/lib/cell/state"),
        ("KESTRIKE_CELL_LIMIT_S", "3600"),
        ("KESTRIKE_CELL_WORKLOAD", "/cell/workload.json"),
        ("KESTRIKE_CELL_FIO", "/usr/bin/fio"),
        ("KESTRIKE_CELL_TOOLS", "/cell/kestrike-tools"),
    ]
    .into_iter()
    .map(|(name, value)| (name, OsString::from(value)))
    .collect()
}

pub(in super::super) fn read(
    variables: &BTreeMap<&'static str, OsString>,
) -> Result<Inputs, String> {
    Inputs::read(&|name| variables.get(name).cloned())
}

fn refusal(change: impl FnOnce(&mut BTreeMap<&'static str, OsString>)) -> String {
    let mut variables = complete();
    change(&mut variables);
    read(&variables).expect_err("the changed environment is refused")
}

#[test]
fn a_complete_environment_reads_as_the_values_it_holds() {
    let inputs = read(&complete()).expect("the environment is read");
    assert_eq!(inputs.run(), "noise-01");
    assert_eq!(inputs.class(), "noise");
    assert_eq!(inputs.commit(), COMMIT);
    assert_eq!(inputs.device(), "/dev/nvme1n1");
    assert_eq!(inputs.bytes(), 1 << 30);
    assert_eq!(inputs.state(), "/var/lib/cell/state");
    assert_eq!(inputs.limit_s(), 3600);
    assert_eq!(inputs.workload(), "/cell/workload.json");
    assert_eq!(inputs.fio(), "/usr/bin/fio");
    assert_eq!(inputs.tools(), "/cell/kestrike-tools");
    assert_eq!(inputs.targets(), None);
}

#[test]
fn each_unset_variable_is_refused_by_its_name() {
    for name in complete().into_keys() {
        let reason = refusal(|variables| {
            variables.remove(name);
        });
        assert_eq!(reason, format!("{name} is unset"));
    }
}

/// Where several variables are unset, one refusal names each of them in the order the usage text
/// lists the variables, so one start tells every variable that is still to set; a read that
/// names the first of them alone is refused. The unset variables are named ahead of a value of
/// another form.
#[test]
fn several_unset_variables_are_refused_together_by_their_names() {
    let none = read(&BTreeMap::new()).expect_err("an empty environment is refused");
    assert_eq!(
        none,
        "KESTRIKE_CELL_RUN, KESTRIKE_CELL_CLASS, KESTRIKE_CELL_COMMIT, KESTRIKE_CELL_DEVICE, \
         KESTRIKE_CELL_BYTES, KESTRIKE_CELL_STATE, KESTRIKE_CELL_LIMIT_S, \
         KESTRIKE_CELL_WORKLOAD, KESTRIKE_CELL_FIO and KESTRIKE_CELL_TOOLS are unset"
    );
    let two = refusal(|variables| {
        variables.remove("KESTRIKE_CELL_TOOLS");
        variables.remove("KESTRIKE_CELL_CLASS");
        variables.insert("KESTRIKE_CELL_RUN", OsString::from("two words"));
    });
    assert_eq!(two, "KESTRIKE_CELL_CLASS and KESTRIKE_CELL_TOOLS are unset");
}

#[test]
fn a_value_that_is_not_utf_8_is_refused_by_its_variable_s_name() {
    for name in complete().into_keys().chain(["KESTRIKE_CELL_TARGETS"]) {
        let reason = refusal(|variables| {
            variables.insert(name, OsString::from_vec(vec![b'/', 0xff]));
        });
        assert_eq!(reason, format!("{name} is not UTF-8"));
    }
}

#[test]
fn each_path_variable_takes_an_absolute_path_alone() {
    for name in [
        "KESTRIKE_CELL_DEVICE",
        "KESTRIKE_CELL_STATE",
        "KESTRIKE_CELL_WORKLOAD",
        "KESTRIKE_CELL_FIO",
        "KESTRIKE_CELL_TOOLS",
    ] {
        let reason = refusal(|variables| {
            variables.insert(name, OsString::from("relative/name"));
        });
        assert_eq!(
            reason,
            format!("{name} \"relative/name\" is no absolute path")
        );
    }
}

#[test]
fn a_value_of_another_form_is_refused_with_its_variable_and_its_rule() {
    let set = |name: &'static str, value: &str| {
        let value = OsString::from(value);
        refusal(move |variables| {
            variables.insert(name, value);
        })
    };
    let long = "r".repeat(65);
    for (name, value, rule) in [
        ("KESTRIKE_CELL_RUN", "", "is not 1 to 64 of"),
        ("KESTRIKE_CELL_RUN", long.as_str(), "is not 1 to 64 of"),
        ("KESTRIKE_CELL_RUN", "a/b", "is not 1 to 64 of"),
        ("KESTRIKE_CELL_CLASS", "Noise", "is none of"),
        (
            "KESTRIKE_CELL_COMMIT",
            &COMMIT[1..],
            "is not 40 lowercase hexadecimal digits",
        ),
        (
            "KESTRIKE_CELL_COMMIT",
            &COMMIT.to_uppercase(),
            "is not 40 lowercase hexadecimal digits",
        ),
        (
            "KESTRIKE_CELL_DEVICE",
            "/dev/a;b",
            "gives fio no word that names one device",
        ),
        ("KESTRIKE_CELL_BYTES", "", "is no whole number of 64 bits"),
        ("KESTRIKE_CELL_BYTES", "+1", "is no whole number of 64 bits"),
        (
            "KESTRIKE_CELL_BYTES",
            "18446744073709551616",
            "is no whole number of 64 bits",
        ),
        ("KESTRIKE_CELL_LIMIT_S", "0", "is outside 1 to 604800"),
        ("KESTRIKE_CELL_LIMIT_S", "604801", "is outside 1 to 604800"),
        (
            "KESTRIKE_CELL_LIMIT_S",
            "60s",
            "is no whole number of 64 bits",
        ),
    ] {
        let reason = set(name, value);
        assert!(
            reason.starts_with(name) && reason.contains(rule),
            "{name}={value}: {reason}"
        );
    }
    assert_eq!(read(&complete()).map(|inputs| inputs.limit_s()), Ok(3600));
    let mut widest = complete();
    widest.insert(
        "KESTRIKE_CELL_BYTES",
        OsString::from("18446744073709551615"),
    );
    widest.insert("KESTRIKE_CELL_LIMIT_S", OsString::from("604800"));
    widest.insert("KESTRIKE_CELL_RUN", OsString::from("r".repeat(64)));
    let inputs = read(&widest).expect("the widest values are read");
    assert_eq!(inputs.bytes(), u64::MAX);
    assert_eq!(inputs.limit_s(), LIMIT_MAX_S);
    assert_eq!(inputs.run().len(), 64);
    let mut padded = complete();
    padded.insert("KESTRIKE_CELL_BYTES", OsString::from("0001073741824"));
    padded.insert("KESTRIKE_CELL_LIMIT_S", OsString::from("01"));
    let inputs = read(&padded).expect("leading zeros are read");
    assert_eq!((inputs.bytes(), inputs.limit_s()), (1 << 30, 1));
}

#[test]
fn a_targets_file_stands_with_the_class_candidate_and_no_other() {
    let targets = OsString::from("/cell/targets.json");
    let with = targets.clone();
    let reason = refusal(move |variables| {
        variables.insert("KESTRIKE_CELL_TARGETS", with);
    });
    assert_eq!(
        reason,
        "KESTRIKE_CELL_TARGETS is set, and the class noise takes no targets file"
    );
    let reason = refusal(|variables| {
        variables.insert("KESTRIKE_CELL_CLASS", OsString::from("candidate"));
    });
    assert_eq!(
        reason,
        "KESTRIKE_CELL_TARGETS is unset, and the class candidate takes a targets file"
    );
    let mut variables = complete();
    variables.insert("KESTRIKE_CELL_CLASS", OsString::from("candidate"));
    variables.insert("KESTRIKE_CELL_TARGETS", targets);
    let inputs = read(&variables).expect("a candidate with a targets file is read");
    assert_eq!(inputs.targets(), Some("/cell/targets.json"));
    let reason = refusal(|variables| {
        variables.insert("KESTRIKE_CELL_CLASS", OsString::from("candidate"));
        variables.insert("KESTRIKE_CELL_TARGETS", OsString::from("targets.json"));
    });
    assert_eq!(
        reason,
        "KESTRIKE_CELL_TARGETS \"targets.json\" is no absolute path"
    );
}
