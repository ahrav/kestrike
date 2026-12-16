use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use kestrike::failover::records::Host;
use kestrike::failover::zone_loop::directory::{DirectoryRefusal, SuccessionRefusal};
use serde_json::{Value, json};

use super::{Checked, Refused, check};
use crate::directory::DirectoryError;
use crate::file::FileError;
use crate::fixture::{DIRECTORY, Scratch};

/// The fixture directory after `edit`, written beside the configured one as `candidate.json` at mode 0600.
fn candidate(scratch: &Scratch, edit: impl FnOnce(&mut Value)) -> PathBuf {
    let mut directory: Value = serde_json::from_str(DIRECTORY).unwrap();
    edit(&mut directory);
    scratch.write("candidate.json", &directory.to_string())
}

fn host(number: u64) -> Host {
    Host::new(number).unwrap()
}

/// A key of 64 digits that no fixture holds.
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
    let Checked::Succeeds(phrases) = check(&config, &next).unwrap() else {
        panic!("the candidate succeeds the fixture");
    };
    assert_eq!(
        phrases,
        [
            "version 1 -> 6",
            "zone_hold false -> true",
            "host 11 partition 1 -> 9",
            "host 12 state active -> draining",
            "host 13 added, active",
            "host 11 report key replaced",
            "shard 3 added",
            "shard 2 removed",
        ]
    );
}

#[test]
fn a_candidate_equal_to_the_configured_file_repeats_it() {
    let scratch = Scratch::new("check-repeat");
    let config = scratch.config(|_| {});
    let same = candidate(&scratch, |_| {});
    assert_eq!(check(&config, &same).unwrap(), Checked::Repeats);
    let bumped = candidate(&scratch, |directory| directory["version"] = json!(2));
    assert_eq!(
        check(&config, &bumped).unwrap(),
        Checked::Succeeds(vec!["version 1 -> 2".to_owned()])
    );
}

/// Each refusal of `Directory::succeeds` that a file of the configuration's zone reaches, by the edit that
/// raises it over the fixture with host 12 retired at version 4.
#[test]
fn a_candidate_the_loop_refuses_by_succession_reads_the_loop_s_refusal() {
    let scratch = Scratch::new("check-succession");
    let config = scratch.config(|_| {});
    let retire = |directory: &mut Value| {
        directory["version"] = json!(4);
        directory["hosts"][1]["state"] = json!("retired");
    };
    scratch.directory(retire);
    type Edit = fn(&mut Value);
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
            SuccessionRefusal::Departed(Host::new(11).unwrap()),
        ),
        (
            |d| {
                d["version"] = json!(5);
                d["hosts"][1]["state"] = json!("active");
            },
            SuccessionRefusal::Unretired(Host::new(12).unwrap()),
        ),
        (
            |d| {
                d["version"] = json!(5);
                d["hosts"][0]["instance"] = json!("i-0000000000000000f");
            },
            SuccessionRefusal::Reassigned(Host::new(11).unwrap()),
        ),
        (
            |d| {
                d["version"] = json!(5);
                d["hosts"][0]["zone"] = json!(2);
            },
            SuccessionRefusal::Rezoned(Host::new(11).unwrap()),
        ),
    ];
    for (edit, expected) in cases {
        let next = candidate(&scratch, |directory| {
            retire(directory);
            edit(directory);
        });
        let refused = check(&config, &next).unwrap_err();
        let Refused::Succession(current, refusal) = &refused else {
            panic!("{expected:?}: {refused}");
        };
        assert_eq!(*refusal, expected);
        assert_eq!(*current, scratch.path().join("directory.json"));
        let text = refused.to_string();
        assert!(
            text.starts_with(&format!(
                "refused by succession ({expected:?}) over directory file "
            )),
            "{text}"
        );
        assert!(text.ends_with("and every retired host retired"), "{text}");
    }
}

#[test]
fn a_candidate_that_fails_a_directory_check_is_refused_by_that_check() {
    let scratch = Scratch::new("check-candidate");
    let config = scratch.config(|_| {});
    let short = &NEW_KEY[1..];
    let next = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["report_keys"][0]["key"] = json!(short);
    });
    let refused = check(&config, &next).unwrap_err();
    assert!(
        matches!(&refused, Refused::Candidate(DirectoryError::Value(field)) if field == "the report key of host 11"),
        "{refused}"
    );
    assert!(!refused.to_string().contains(short), "{refused}");

    let next = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["request_keys"].as_array_mut().unwrap().pop();
    });
    let refused = check(&config, &next).unwrap_err();
    let missing = DirectoryRefusal::MissingKey(host(12));
    assert!(
        matches!(&refused, Refused::Candidate(DirectoryError::Refused(refusal)) if *refusal == missing),
        "{refused}"
    );

    let next = candidate(&scratch, |directory| {
        directory["version"] = json!(2);
        directory["zone"] = json!(2);
    });
    let refused = check(&config, &next).unwrap_err();
    assert_eq!(refused.to_string(), "zone 2, the configuration's zone is 1");

    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    fs::set_permissions(&next, fs::Permissions::from_mode(0o644)).unwrap();
    let refused = check(&config, &next).unwrap_err();
    assert!(
        matches!(
            &refused,
            Refused::Candidate(DirectoryError::File(FileError::Shared))
        ),
        "{refused}"
    );
}

/// A configured directory file that fails a check leaves the comparison unmade: the candidate's own checks pass
/// and the result is a refusal that names the configured file's failed check.
#[test]
fn a_configured_file_that_fails_a_check_leaves_the_candidate_uncompared() {
    let scratch = Scratch::new("check-uncompared");
    let config = scratch.config(|_| {});
    let current = scratch.write("directory.json", "{}");
    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    let refused = check(&config, &next).unwrap_err();
    let Refused::Uncompared(path, error) = &refused else {
        panic!("{refused}");
    };
    assert_eq!(*path, current);
    assert_eq!(error, "missing field `format` at line 1 column 2");
    assert!(
        refused.to_string().starts_with(
            "it passes the directory file's checks and was compared with no directory: directory file "
        ),
        "{refused}"
    );
    let broken = scratch.write("candidate.json", "{}");
    let refused = check(&config, &broken).unwrap_err();
    assert!(
        matches!(&refused, Refused::Candidate(DirectoryError::Syntax(_))),
        "{refused}"
    );
}

#[test]
fn a_configuration_that_fails_its_read_is_refused_ahead_of_the_candidate() {
    let scratch = Scratch::new("check-config");
    let config = scratch.config(|_| {});
    let next = candidate(&scratch, |directory| directory["version"] = json!(2));
    fs::remove_file(&config).unwrap();
    let refused = check(&config, &next).unwrap_err();
    assert!(matches!(&refused, Refused::Config(_)), "{refused}");
    assert!(
        refused.to_string().starts_with("configuration file: "),
        "{refused}"
    );
}
