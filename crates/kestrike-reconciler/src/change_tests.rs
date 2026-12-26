use serde_json::{Value, json};

use super::{Keyed, phrases};
use crate::directory::read_keyed;
use crate::fixture::{DIRECTORY, Scratch};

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
        ]
    );
    for phrase in &phrases {
        assert!(!phrase.contains(NEW_KEY), "NO-KEY-TEXT: {phrase}");
    }
}

#[test]
fn a_listing_that_changes_nothing_but_the_version_has_the_version_s_phrase_alone() {
    let scratch = Scratch::new("change-version");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let next = keyed(&scratch, "next.json", |directory| {
        directory["version"] = json!(9)
    });
    assert_eq!(phrases(&next, &prior), ["version 1 -> 9"]);
    assert_eq!(phrases(&prior, &prior), ["version 1 -> 1"]);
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

#[test]
fn each_changed_field_of_a_disk_gets_a_phrase_under_its_volume() {
    let scratch = Scratch::new("change-disks");
    let list = |disks: Value| {
        move |directory: &mut Value| {
            directory["format"] = json!(3);
            directory["disks"] = disks;
        }
    };
    let disk = |host: u64, volume: &str, reach: &str, units: u64| json!({ "host": host, "volume": volume, "reach": reach, "units": units });
    let prior = list(json!([
        disk(11, "vol-0a", "instance", 8),
        disk(11, "vol-0b", "instance", 8),
        disk(11, "vol-0c", "instance", 8),
        disk(11, "vol-0d", "instance", 8),
        disk(11, "vol-0e", "instance", 8),
    ]));
    let next = list(json!([
        disk(12, "vol-0f", "attached", 9),
        disk(11, "vol-0e", "instance", 8),
        disk(11, "vol-0d", "instance", 9),
        disk(11, "vol-0c", "attached", 8),
        disk(12, "vol-0b", "instance", 8),
    ]));
    let prior = keyed(&scratch, "prior.json", prior);
    let next = keyed(&scratch, "next.json", next);
    assert_eq!(
        phrases(&next, &prior),
        [
            "version 1 -> 1",
            "disk vol-0b host 11 -> 12",
            "disk vol-0c reach instance -> attached",
            "disk vol-0d units 8 -> 9",
            "disk vol-0f added, host 12, reach attached, units 9",
            "disk vol-0a removed",
        ]
    );
}
