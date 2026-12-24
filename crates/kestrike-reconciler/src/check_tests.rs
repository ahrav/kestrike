use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use kestrike::failover::records::Host;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;
use serde_json::{Value, json};

use super::{Change, Checked, Refused, Unread, check};
use crate::directory::DirectoryError;
use crate::file::FileError;
use crate::fixture::{DIRECTORY, Scratch};

type Edit = fn(&mut Value);

fn written(scratch: &Scratch, name: &str, edit: impl FnOnce(&mut Value)) -> PathBuf {
    let mut directory: Value = serde_json::from_str(DIRECTORY).unwrap();
    edit(&mut directory);
    scratch.write(name, &directory.to_string())
}

fn candidate(scratch: &Scratch, edit: impl FnOnce(&mut Value)) -> PathBuf {
    written(scratch, "candidate.json", edit)
}

const NEW_KEY: &str = "9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c9c";

#[test]
fn a_successor_is_admitted_with_one_phrase_for_each_change() {
    let scratch = Scratch::new("check-successor");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |directory| {
        directory["version"] = json!(6);
        directory["zone_hold"] = json!(true);
        directory["hosts"][0]["partition"] = json!(9);
        directory["hosts"][1]["state"] = json!("draining");
        directory["hosts"].as_array_mut().unwrap().push(json!({
            "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 0, "state": "active"
        }));
        directory["report_keys"][0]["key"] = json!(NEW_KEY);
        for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
            let key = json!({ "host": 13, "key": digit.repeat(64) });
            directory[list].as_array_mut().unwrap().push(key);
        }
        directory["shards"][1]["shard"] = json!(3);
    });
    let phrases = [
        "version 1 -> 6",
        "zone_hold false -> true",
        "host 11 partition 1 -> 9",
        "host 12 state active -> draining",
        "host 13 added, active, instance i-0000000000000000d, zone 1, partition 3, color 0",
        "host 11 report key replaced",
        "shard 3 added",
        "shard 2 removed",
    ];
    let expected = Checked {
        compared: scratch.path().join("directory.json"),
        change: Change::Succeeds(phrases.map(str::to_owned).to_vec()),
    };
    assert_eq!(check(&config, &next, None).unwrap(), expected);
}

#[test]
fn a_candidate_equal_to_the_compared_file_repeats_it() {
    let scratch = Scratch::new("check-repeat");
    let config = scratch.config(|_| {});
    let same = candidate(&scratch, |_| {});
    let checked = check(&config, &same, None).unwrap();
    assert_eq!(checked.change, Change::Repeats(1));
    assert_eq!(
        checked.to_string(),
        format!(
            "a loop that last admitted directory file {} admits it: it repeats version 1, with the same listing \
             and keys",
            scratch.path().join("directory.json").display()
        )
    );
    let bumped = candidate(&scratch, |directory| directory["version"] = json!(2));
    assert_eq!(
        check(&config, &bumped, None).unwrap().change,
        Change::Succeeds(vec!["version 1 -> 2".to_owned()])
    );
}

#[test]
fn a_candidate_the_loop_refuses_by_succession_reads_the_loop_s_refusal() {
    let scratch = Scratch::new("check-succession");
    let config = scratch.config(|_| {});
    let retire = |directory: &mut Value| {
        directory["version"] = json!(4);
        directory["hosts"][1]["state"] = json!("retired");
    };
    let compared = scratch.directory(retire);
    let host = |number| Host::new(number).unwrap();
    let cases: [(Edit, SuccessionRefusal); 6] = [
        (|d| d["zone_hold"] = json!(true), SuccessionRefusal::Version),
        (|d| d["version"] = json!(3), SuccessionRefusal::Version),
        (
            |d| {
                d["version"] = json!(5);
                d["hosts"].as_array_mut().unwrap().remove(0);
                d["report_keys"].as_array_mut().unwrap().remove(0);
                d["request_keys"].as_array_mut().unwrap().remove(0);
            },
            SuccessionRefusal::Departed(host(11)),
        ),
        (
            |d| {
                d["version"] = json!(5);
                d["hosts"][1]["state"] = json!("active");
            },
            SuccessionRefusal::Unretired(host(12)),
        ),
        (
            |d| {
                d["version"] = json!(5);
                d["hosts"][0]["instance"] = json!("i-0000000000000000f");
            },
            SuccessionRefusal::Reassigned(host(11)),
        ),
        (
            |d| {
                d["version"] = json!(5);
                d["hosts"][0]["zone"] = json!(2);
            },
            SuccessionRefusal::Rezoned(host(11)),
        ),
    ];
    for (edit, expected) in cases {
        let next = candidate(&scratch, |directory| {
            retire(directory);
            edit(directory);
        });
        let refused = check(&config, &next, None).unwrap_err();
        assert!(
            matches!(&refused, Refused::Succession(over, refusal) if *over == compared && *refusal == expected),
            "{expected:?}: {refused}"
        );
        let text = refused.to_string();
        let opens = format!("refused by succession ({expected:?}) over directory file ");
        assert!(text.starts_with(&opens), "{text}");
        assert!(text.ends_with("and every retired host retired"), "{text}");
    }
}

#[test]
fn a_candidate_that_fails_a_directory_check_is_refused_by_that_check() {
    let scratch = Scratch::new("check-candidate");
    let config = scratch.config(|_| {});
    let cases: [(Edit, &str); 4] = [
        (
            |d| d["report_keys"][0]["key"] = json!(&NEW_KEY[1..]),
            "the report key of host 11: expected 64 lowercase hexadecimal digits",
        ),
        (
            |d| {
                d["request_keys"].as_array_mut().unwrap().pop();
            },
            "refused: MissingKey(Host(12)): host 12 lacks a report key or a request key",
        ),
        (
            |d| d["zone"] = json!(2),
            "zone 2, the configuration's zone is 1",
        ),
        (|d| d["format"] = json!(1), "format 1, expected 2"),
    ];
    for (edit, expected) in cases {
        let refused = check(&config, &candidate(&scratch, edit), None).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("failed a check of the directory file: {expected}")
        );
    }
    let shared = candidate(&scratch, |directory| directory["version"] = json!(2));
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o644)).unwrap();
    let relative = PathBuf::from("candidate.json");
    for (path, expected) in [
        (&shared, FileError::Shared.to_string()),
        (&relative, "the path is not absolute".to_owned()),
    ] {
        let refused = check(&config, path, None).unwrap_err();
        assert_eq!(
            refused.to_string(),
            format!("failed a check of the directory file: {expected}")
        );
    }
}

#[test]
fn a_compared_file_that_fails_a_check_leaves_the_candidate_uncompared() {
    let scratch = Scratch::new("check-uncompared");
    let config = scratch.config(|_| {});
    let configured = scratch.write("directory.json", "{}");
    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    let refused = check(&config, &next, None).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "uncompared: it passes the directory file's checks, and directory file {} fails one: missing field \
             `format` at line 1 column 2",
            configured.display()
        )
    );
    let broken = scratch.write("candidate.json", "{}");
    let refused = check(&config, &broken, None).unwrap_err();
    assert!(matches!(&refused, Refused::Candidate(_)), "{refused}");
}

#[test]
fn a_configuration_that_fails_its_read_is_refused_ahead_of_the_candidate() {
    let scratch = Scratch::new("check-config");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    fs::remove_file(&config).unwrap();
    let refused = check(&config, &next, None).unwrap_err();
    assert!(matches!(&refused, Refused::Config(_)), "{refused}");
    let text = refused.to_string();
    assert!(text.starts_with("configuration file: "), "{text}");
}

#[test]
fn a_repair_of_a_reassigned_host_is_admitted_over_the_kept_copy_and_refused_over_the_refused_file()
{
    let scratch = Scratch::new("check-prior");
    let config = scratch.config(|_| {});
    let kept = written(&scratch, "kept.json", |d| d["version"] = json!(4));
    let refused_file = scratch.directory(|d| {
        d["version"] = json!(5);
        d["hosts"][0]["instance"] = json!("i-0000000000000000f");
    });
    let repair = candidate(&scratch, |d| d["version"] = json!(6));
    let expected = Checked {
        compared: kept.clone(),
        change: Change::Succeeds(vec!["version 4 -> 6".to_owned()]),
    };
    assert_eq!(check(&config, &repair, Some(&kept)).unwrap(), expected);
    let refused = check(&config, &repair, None).unwrap_err();
    assert!(
        matches!(
            &refused,
            Refused::Succession(compared, SuccessionRefusal::Reassigned(host))
                if *compared == refused_file && host.get() == 11
        ),
        "{refused}"
    );
}

#[test]
fn a_prior_of_another_zone_or_one_that_fails_its_read_leaves_the_candidate_uncompared() {
    let scratch = Scratch::new("check-prior-zone");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |d| d["version"] = json!(2));
    let other = written(&scratch, "kept.json", |d| d["zone"] = json!(2));
    let refused = check(&config, &next, Some(&other)).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "uncompared: it passes the directory file's checks, and directory file {} fails one: zone 2, the \
             configuration's zone is 1",
            other.display()
        )
    );
    fs::remove_file(&other).unwrap();
    let refused = check(&config, &next, Some(&other)).unwrap_err();
    assert!(
        matches!(
            &refused,
            Refused::Uncompared(compared, Unread::File(DirectoryError::File(FileError::Io(_))))
                if *compared == other
        ),
        "{refused}"
    );
}
