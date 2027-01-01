use std::fs;

use serde_json::{Value, json};

use super::{Keyed, listing, phrases, retired};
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
            "host 12 request key replaced, SHA-256 of its 32 bytes \
             3af805c48a2c0ebeed554ca823ab935ac1be570533b651122cf517791fa1561c",
            "shard 1 layout changed, units 64 -> 128",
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
    let keys = "report key SHA-256 of its 32 bytes deb0e38ced1e41de6f92e70e80c418d2d356afaaa99e26f5939dbc7d3ef4772a, \
                request key SHA-256 of its 32 bytes \
                bb391415c05e39d77ca17381d3be3f7d0cd5e5332e5a579311adaa0aa62106e9";
    let expected = |partition: u32| {
        format!(
            "host 13 added, draining, instance i-0000000000000000d, zone 1, partition {partition}, color 4, {keys}"
        )
    };
    assert_eq!(first, expected(3));
    assert_eq!(
        added("partition.json", "i-0000000000000000d", 1, 7),
        expected(7)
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
            "2 of at most 4096 hosts listed",
        ]
    );
}
/// The digests that `sha256sum` prints for the texts `start decision of release 41`, `rollback decision of release 41`,
/// `start decision of release 42` and `rollback decision of release 42`, each with its line feed.
const START_41: &str = "aeaf6e811576e954eca46847f90dfab5e93dabbc574b89cc7a49ad8963285491";
const ROLLBACK_41: &str = "64d50de44d1d464330b013e8e58d2033eeab52b17d8ba95e652f58e6c13969cb";
const START_42: &str = "9bc71c3b441733e6373352d4f1296b70c5727e96ab242409eccc9d24082279d8";
const ROLLBACK_42: &str = "bdfa32ea8eb636d3a731f468fb5dad33a4bd1b4b6166bb817c53f5381ec1d47e";

#[test]
fn each_decision_named_dropped_or_replaced_gets_a_phrase_of_its_own_with_the_file_s_digits() {
    let scratch = Scratch::new("change-decisions");
    type Named<'a> = [Option<&'a str>; 2];
    let directory = |name: &str, version: u64, named: Named, beside: bool| {
        keyed(&scratch, name, |directory| {
            directory["format"] = json!(4);
            directory["version"] = json!(version);
            if beside {
                directory["host_roles_max"] = json!(version + 9);
                directory["hosts"][0]["color"] = json!(version);
            }
            for (field, digest) in ["start_decision", "rollback_decision"].iter().zip(named) {
                if let Some(digest) = digest {
                    directory[*field] = json!(digest);
                }
            }
        })
    };
    let (start, rollback) = (Some(START_41), Some(ROLLBACK_41));
    let cases: [(Named, Named, Vec<String>); 8] = [
        (
            [None, rollback],
            [start, rollback],
            vec![format!("start_decision named, {START_41}")],
        ),
        (
            [start, None],
            [start, rollback],
            vec![format!("rollback_decision named, {ROLLBACK_41}")],
        ),
        (
            [start, rollback],
            [None, rollback],
            vec![format!("start_decision dropped, {START_41}")],
        ),
        (
            [start, rollback],
            [start, None],
            vec![format!("rollback_decision dropped, {ROLLBACK_41}")],
        ),
        (
            [start, rollback],
            [Some(START_42), rollback],
            vec![format!("start_decision replaced, {START_41} -> {START_42}")],
        ),
        (
            [start, rollback],
            [start, Some(ROLLBACK_42)],
            vec![format!(
                "rollback_decision replaced, {ROLLBACK_41} -> {ROLLBACK_42}"
            )],
        ),
        (
            [start, None],
            [None, Some(ROLLBACK_42)],
            vec![
                format!("start_decision dropped, {START_41}"),
                format!("rollback_decision named, {ROLLBACK_42}"),
            ],
        ),
        ([start, rollback], [start, rollback], vec![]),
    ];
    for (from, to, expected) in cases {
        let prior = directory("prior.json", 1, from, false);
        let next = directory("next.json", 2, to, false);
        let mut alone = vec!["version 1 -> 2".to_owned()];
        alone.extend(expected.clone());
        alone.push("2 of at most 4096 hosts listed".to_owned());
        assert_eq!(phrases(&next, &prior), alone);
        let prior = directory("prior.json", 1, from, true);
        let next = directory("next.json", 2, to, true);
        let mut lines = vec![
            "version 1 -> 2".to_owned(),
            "host_roles_max 10 -> 11".to_owned(),
        ];
        lines.extend(expected);
        lines.push("host 11 color 1 -> 2".to_owned());
        lines.push("2 of at most 4096 hosts listed".to_owned());
        assert_eq!(phrases(&next, &prior), lines);
    }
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

#[test]
fn a_replaced_key_s_phrase_tells_one_key_from_another() {
    let scratch = Scratch::new("change-key-values");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let replaced = |name: &str, list: &str, key: &str| {
        let next = keyed(&scratch, name, |directory| {
            directory["version"] = json!(2);
            directory[list][1]["key"] = json!(key);
        });
        phrases(&next, &prior).swap_remove(1)
    };
    let other = format!("{}0", &NEW_KEY[..63]);
    let digests = [
        "3af805c48a2c0ebeed554ca823ab935ac1be570533b651122cf517791fa1561c",
        "2e97eb68857106d20a4831dd76b0e495fef66e13880150870e42ee38820d0ac6",
    ];
    for (list, kind) in [("report_keys", "report"), ("request_keys", "request")] {
        let lines = [
            replaced("approved.json", list, NEW_KEY),
            replaced("other.json", list, &other),
        ];
        let expected = digests
            .map(|digest| format!("host 12 {kind} key replaced, SHA-256 of its 32 bytes {digest}"));
        assert_eq!(lines, expected, "{list}");
    }
}

#[test]
fn an_added_host_s_phrase_tells_its_keys_apart_and_which_list_holds_which() {
    let scratch = Scratch::new("change-added-keys");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let added = |name: &str, report: &str, request: &str| {
        let next = keyed(&scratch, name, |directory| {
            directory["version"] = json!(2);
            directory["hosts"].as_array_mut().unwrap().push(json!({
                "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 4, "state": "active"
            }));
            for (list, key) in [("report_keys", report), ("request_keys", request)] {
                let key = json!({ "host": 13, "key": key });
                directory[list].as_array_mut().unwrap().push(key);
            }
        });
        phrases(&next, &prior).swap_remove(1)
    };
    let (threes, fours) = ("3".repeat(64), "4".repeat(64));
    let approved = added("approved.json", &threes, &fours);
    let tail = "report key SHA-256 of its 32 bytes deb0e38ced1e41de6f92e70e80c418d2d356afaaa99e26f5939dbc7d3ef4772a, \
                request key SHA-256 of its 32 bytes \
                bb391415c05e39d77ca17381d3be3f7d0cd5e5332e5a579311adaa0aa62106e9";
    assert!(approved.ends_with(tail), "{approved}");
    assert_ne!(added("other.json", &threes, NEW_KEY), approved);
    assert_ne!(added("exchanged.json", &fours, &threes), approved);
}

#[test]
fn a_shard_s_phrase_tells_one_layout_from_another() {
    let scratch = Scratch::new("change-layouts");
    let prior = keyed(&scratch, "prior.json", |_| {});
    let changed = |name: &str, units: u64, slots: u32| {
        let next = keyed(&scratch, name, |directory| {
            directory["version"] = json!(2);
            directory["shards"][0]["layout"]["units"] = json!(units);
            directory["shards"][0]["layout"]["slots"] = json!(slots);
        });
        phrases(&next, &prior).swap_remove(1)
    };
    assert_eq!(
        [changed("wide.json", 128, 3), changed("wider.json", 1280, 9)],
        [
            "shard 1 layout changed, units 64 -> 128",
            "shard 1 layout changed, units 64 -> 1280, slots 3 -> 9"
        ]
    );
    let added = |name: &str, units: u64, slots: u32| {
        let next = keyed(&scratch, name, |directory| {
            directory["version"] = json!(2);
            directory["shards"].as_array_mut().unwrap().push(json!({
                "shard": 3, "layout": { "units": units, "slots": slots, "slot_units": 3, "entries": 64 }
            }));
        });
        phrases(&next, &prior).swap_remove(1)
    };
    assert_eq!(
        [added("third.json", 64, 3), added("other.json", 640, 5)],
        [
            "shard 3 added, units 64, slots 3, slot_units 3, entries 64",
            "shard 3 added, units 640, slots 5, slot_units 3, entries 64"
        ]
    );
    let deeper = json!({ "units": 64, "slots": 3, "slot_units": 4, "entries": 100 });
    let resized = keyed(&scratch, "resized.json", |directory| {
        directory["version"] = json!(2);
        directory["shards"][0]["layout"] = deeper.clone();
    });
    let joined = keyed(&scratch, "joined.json", |directory| {
        directory["version"] = json!(2);
        let shard = json!({ "shard": 3, "layout": deeper });
        directory["shards"].as_array_mut().unwrap().push(shard);
    });
    assert_eq!(
        [&resized, &joined].map(|next| phrases(next, &prior).swap_remove(1)),
        [
            "shard 1 layout changed, slot_units 3 -> 4, entries 64 -> 100",
            "shard 3 added, units 64, slots 3, slot_units 4, entries 100"
        ]
    );
}

#[test]
fn a_listing_names_every_value_of_a_directory_and_each_key_by_its_digest() {
    let scratch = Scratch::new("change-listing");
    let first = keyed(&scratch, "first.json", |directory| {
        directory["hosts"][1]["state"] = json!("retired");
        directory["format"] = json!(4);
        directory["start_decision"] = json!(START_41);
        directory["rollback_decision"] = json!(ROLLBACK_41);
        directory["disks"] =
            json!([{ "host": 11, "volume": "vol-0a", "reach": "instance", "units": 8 }]);
    });
    let key = "SHA-256 of its 32 bytes";
    let expected = [
        "version 1".to_owned(),
        "zone_hold false".to_owned(),
        "host_roles_max 10".to_owned(),
        format!("start_decision {START_41}, not compared"),
        format!("rollback_decision {ROLLBACK_41}, not compared"),
        format!(
            "host 11 listed, active, instance i-0000000000000000b, zone 1, partition 1, color 0, report key {key} \
             02d449a31fbb267c8f352e9968a79e3e5fc95c1bbeaa502fd6454ebde5a4bedc, request key {key} \
             52fe6094743bfd4f9be4321d98adc7e23c1ab622b0ba830e271d1ee1cbfd7850"
        ),
        format!(
            "host 12 listed, retired, instance i-0000000000000000c, zone 1, partition 2, color 1, report key {key} \
             b6acca81a0939a856c35e4c4188e95b91731aab1d4629a4cee79dd09ded4fc94, request key {key} \
             ce09bf69797db85e32328576dd1899c740ccd67e537a114a30d38fa3171109ab"
        ),
        "shard 1 listed, units 64, slots 3, slot_units 3, entries 64".to_owned(),
        "shard 2 listed, units 64, slots 3, slot_units 3, entries 64".to_owned(),
        "disk vol-0a listed, host 11, reach instance, units 8".to_owned(),
    ];
    assert_eq!(listing(&first), expected);
    let text = fs::read_to_string(scratch.path().join("first.json")).unwrap();
    let keys: Value = serde_json::from_str(&text).unwrap();
    for list in ["report_keys", "request_keys"] {
        for entry in keys[list].as_array().unwrap() {
            let key = entry["key"].as_str().unwrap();
            assert!(
                listing(&first).iter().all(|line| !line.contains(key)),
                "{list}"
            );
        }
    }
}

#[test]
fn the_retired_hosts_of_a_change_are_those_it_newly_lists_retired() {
    let scratch = Scratch::new("change-retired");
    let numbers = |hosts: Vec<kestrike::failover::records::Host>| {
        hosts.iter().map(|host| host.get()).collect::<Vec<_>>()
    };
    let prior = keyed(&scratch, "prior.json", |directory| {
        directory["hosts"][0]["state"] = json!("retired");
    });
    let next = keyed(&scratch, "next.json", |directory| {
        directory["version"] = json!(2);
        directory["hosts"][0]["state"] = json!("retired");
        directory["hosts"][1]["state"] = json!("retired");
        directory["hosts"].as_array_mut().unwrap().push(json!({
            "host": 13, "instance": "i-0000000000000000d", "zone": 1, "partition": 3, "color": 4, "state": "retired"
        }));
        for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
            let key = json!({ "host": 13, "key": digit.repeat(64) });
            directory[list].as_array_mut().unwrap().push(key);
        }
    });
    assert_eq!(numbers(retired(&next, Some(&prior))), [12, 13]);
    assert_eq!(numbers(retired(&next, None)), [11, 12, 13]);
    assert!(retired(&prior, Some(&prior)).is_empty());
}
