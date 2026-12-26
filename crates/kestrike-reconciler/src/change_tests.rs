use serde_json::{Value, json};

use super::{Keyed, phrases};
use crate::directory::{DirectoryError, read_keyed};
use crate::fixture::{DIRECTORY, Scratch};
use kestrike::failover::zone_loop::directory::DirectoryRefusal;

/// The fixture directory after `edit`, read from a file of its own.
fn keyed(scratch: &Scratch, name: &str, edit: impl FnOnce(&mut Value)) -> Keyed {
    let mut directory: Value = serde_json::from_str(DIRECTORY).unwrap();
    edit(&mut directory);
    read_keyed(&scratch.write(name, &directory.to_string())).unwrap()
}

/// A key of 64 digits that no fixture holds.
const NEW_KEY: &str = "7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e";

#[test]
fn each_changed_field_gets_a_phrase_of_numbers_and_the_file_s_words() {
    let scratch = Scratch::new("change-fields");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let next = keyed(&scratch, "next.json", |directory| {
        directory["version"] = json!(2);
        directory["host_roles_max"] = json!(12);
        directory["hosts"][0]["color"] = json!(2);
        directory["hosts"][1]["state"] = json!("retired");
        directory["request_keys"][1]["key"] = json!(NEW_KEY);
        directory["shards"][0]["layout"]["units"] = json!(128);
    });
    let phrases = phrases(&next, &prior);
    assert_eq!(
        phrases,
        [
            "version 1 -> 2",
            "host_roles_max 10 -> 12",
            "host 11 color 0 -> 2",
            "host 12 state active -> retired",
            "host 12 request key replaced",
            "shard 1 layout changed",
            "2 of at most 4096 hosts listed",
        ]
    );
    for phrase in &phrases {
        assert!(!phrase.contains(NEW_KEY), "NO-KEY-TEXT: {phrase}");
    }
}

#[test]
fn a_listing_that_changes_nothing_but_the_version_has_the_version_s_phrase_and_the_host_count() {
    let scratch = Scratch::new("change-version");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let next = keyed(&scratch, "next.json", |directory| {
        directory["version"] = json!(9)
    });
    let count = "2 of at most 4096 hosts listed";
    assert_eq!(phrases(&next, &prior), ["version 1 -> 9", count]);
    assert_eq!(phrases(&prior, &prior), ["version 1 -> 1", count]);
}

/// `Keys::replaced` compares the keys of the hosts both files list: a host that only one file lists is in neither
/// list, and a key that changes by its last digit is found.
#[test]
fn replaced_keys_are_those_of_hosts_both_files_list() {
    let scratch = Scratch::new("change-keys");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let next = keyed(&scratch, "next.json", |directory| {
        let last = |key: &Value| {
            let text = key.as_str().unwrap();
            json!(format!("{}0", &text[..63]))
        };
        let key = last(&directory["report_keys"][1]["key"]);
        directory["report_keys"][1]["key"] = key;
        directory["hosts"].as_array_mut().unwrap().push(json!({
            "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 0, "state": "active"
        }));
        for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
            let key = json!({ "host": 13, "key": digit.repeat(64) });
            directory[list].as_array_mut().unwrap().push(key);
        }
    });
    let (reports, requests) = next.1.replaced(&prior.1);
    assert_eq!(
        reports.iter().map(|host| host.get()).collect::<Vec<_>>(),
        [12]
    );
    assert!(requests.is_empty());
    let (reports, requests) = prior.1.replaced(&next.1);
    assert_eq!(
        reports.iter().map(|host| host.get()).collect::<Vec<_>>(),
        [12]
    );
    assert!(requests.is_empty());
}

#[test]
fn an_added_host_s_phrase_tells_its_instance_and_its_placement_apart() {
    let scratch = Scratch::new("change-added");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let added = |name: &str, instance: &str, zone: u16, partition: u32| {
        let next = keyed(&scratch, name, |directory| {
            directory["version"] = json!(2);
            directory["hosts"].as_array_mut().unwrap().push(json!({
                "host": 13, "instance": instance, "zone": zone, "partition": partition, "color": 4,
                "state": "draining"
            }));
            for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
                let key = json!({ "host": 13, "key": digit.repeat(64) });
                directory[list].as_array_mut().unwrap().push(key);
            }
        });
        phrases(&next, &prior).swap_remove(1)
    };
    let first = added("first.json", "i-0000000000000000d", 1, 3);
    let expected =
        "host 13 added, draining, instance i-0000000000000000d, zone 1, partition 3, color 4";
    assert_eq!(first, expected);
    assert_eq!(
        added("partition.json", "i-0000000000000000d", 1, 7),
        "host 13 added, draining, instance i-0000000000000000d, zone 1, partition 7, color 4"
    );
    assert_ne!(added("zone.json", "i-0000000000000000d", 2, 3), first);
    assert_ne!(added("instance.json", "i-0000000000000000e", 1, 3), first);
}

fn list(directory: &mut Value, host: u64, zone: u16) {
    directory["hosts"].as_array_mut().unwrap().push(json!({
        "host": host, "instance": format!("i-{host:017x}"), "zone": zone, "partition": 3, "color": 0,
        "state": "active"
    }));
    for (list, kind) in [("report_keys", 0), ("request_keys", 0x1_0000)] {
        let key = json!({ "host": host, "key": format!("{:064x}", host + kind) });
        directory[list].as_array_mut().unwrap().push(key);
    }
}

#[test]
fn the_last_phrase_counts_every_listed_host_against_the_bound_of_4096() {
    let scratch = Scratch::new("change-count");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let last = |next: &Keyed| phrases(next, &prior).pop().unwrap();
    assert_eq!(last(&prior), "2 of at most 4096 hosts listed");
    let small = keyed(&scratch, "small.json", |directory| {
        directory["version"] = json!(2);
        directory["hosts"][1]["state"] = json!("retired");
        list(directory, 13, 2);
    });
    assert_eq!(last(&small), "3 of at most 4096 hosts listed");
    let filled = |hosts: u64| {
        move |directory: &mut Value| {
            directory["version"] = json!(2);
            (13..=hosts + 10).for_each(|host| list(directory, host, 1));
        }
    };
    let full = keyed(&scratch, "full.json", filled(4096));
    assert_eq!(
        full.0.hosts().len(),
        4096,
        "premise: the file lists 4,096 hosts"
    );
    assert_eq!(last(&full), "4096 of at most 4096 hosts listed");
    let mut past: Value = serde_json::from_str(DIRECTORY).unwrap();
    filled(4097)(&mut past);
    let refused = read_keyed(&scratch.write("past.json", &past.to_string()));
    assert!(
        matches!(
            refused,
            Err(DirectoryError::Refused(DirectoryRefusal::TooMany))
        ),
        "a file of 4,097 hosts is refused `TooMany`"
    );
}
