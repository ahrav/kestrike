use kestrike::failover::records::{Host, Reach};
use kestrike::failover::zone_loop::directory::{DirectoryRefusal, DirectoryState};
use kestrike::net::ownership::Shard;
use serde_json::{Value, json};

use super::{DirectoryError, read};
use crate::fixture::{DIRECTORY, Scratch};

fn refused(scratch: &Scratch, edit: impl FnOnce(&mut Value)) -> String {
    read(&scratch.directory(edit)).unwrap_err().to_string()
}

/// A key value distinct from every key of the fixture directory.
const NEW_KEY: &str = "3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d";

/// `read` formats listing refusals as `refused: <Debug>: <condition>`.
#[test]
fn a_listing_refusal_keeps_its_debug_form_and_states_the_condition() {
    let layout = "the layout of shard 1 has fewer than 3 slots, a `slot_units` other than its `entries` require, \
                  or `units` below the floor of its slots";
    let roles = "refused: RolesMax: `host_roles_max` is 0 or above 128";
    let set: [(&str, Value, String); 8] = [
        ("/host_roles_max", json!(0), roles.to_owned()),
        ("/host_roles_max", json!(129), roles.to_owned()),
        (
            "/hosts/1/host",
            json!(11),
            "refused: DuplicateHost(Host(11)): host 11 is listed more than once".to_owned(),
        ),
        (
            "/hosts/1/instance",
            json!("i-0000000000000000b"),
            "refused: DuplicateInstance(Host(12)): host 12 names the instance of a lower-numbered host"
                .to_owned(),
        ),
        (
            "/shards/1/shard",
            json!(1),
            "refused: DuplicateShard(Shard(1)): shard 1 is listed more than once".to_owned(),
        ),
        (
            "/shards/0/layout/slots",
            json!(2),
            format!("refused: Layout(Shard(1), TooFewSlots {{ slots: 2 }}): {layout}"),
        ),
        (
            "/shards/0/layout/units",
            json!(17),
            format!("refused: Layout(Shard(1), BelowFloor {{ units: 17, floor: 18 }}): {layout}"),
        ),
        (
            "/request_keys/0/key",
            json!("1212121212121212121212121212121212121212121212121212121212121212"),
            "refused: SharedKey(Host(11)): a key of host 11 holds the value of an earlier entry of \
             `report_keys` or `request_keys`"
                .to_owned(),
        ),
    ];
    let scratch = Scratch::new("listing-refusals");
    for (field, value, expected) in set {
        let edit = |d: &mut Value| *d.pointer_mut(field).unwrap() = value;
        assert_eq!(refused(&scratch, edit), expected);
    }
    let entry = |host: u64, digit: &str| json!({ "host": host, "key": digit.repeat(64) });
    let push = |d: &mut Value, list: &str, key: Value| d[list].as_array_mut().unwrap().push(key);
    let missing = |d: &mut Value| drop(d["request_keys"].as_array_mut().unwrap().pop());
    assert_eq!(
        refused(&scratch, missing),
        "refused: MissingKey(Host(12)): host 12 lacks a report key or a request key"
    );
    assert_eq!(
        refused(&scratch, |d| push(d, "report_keys", entry(11, "3"))),
        "refused: DuplicateKey(Host(11)): host 11 has two report keys or two request keys"
    );
    let unlisted = |d: &mut Value| {
        push(d, "report_keys", entry(13, "3"));
        push(d, "request_keys", entry(13, "4"));
    };
    assert_eq!(
        refused(&scratch, unlisted),
        "refused: UnlistedKey(Host(13)): a key names host 13, which `hosts` does not list"
    );
    let at_the_bound = scratch.directory(|d| d["host_roles_max"] = json!(128));
    read(&at_the_bound).expect("`host_roles_max` of 128 is admitted");
    let foreign = |refusal: DirectoryRefusal| DirectoryError::Refused(refusal).to_string();
    assert_eq!(
        foreign(DirectoryRefusal::ForeignShard(Shard::new(7).unwrap())),
        "refused: ForeignShard(Shard(7)): shard 7 belongs to another zone than the directory's"
    );
    assert_eq!(
        foreign(DirectoryRefusal::ForeignKey(Host::new(9).unwrap())),
        "refused: ForeignKey(Host(9)): a key of host 9 is of a kind the reconciler's key lists do not hold"
    );
}

/// The combined limit for `report_keys` and `request_keys` is 8192 entries. At 8193 entries, `read` reports
/// `TooMany` with all three bounds.
#[test]
fn a_key_list_past_twice_the_host_bound_reads_too_many_with_each_bound() {
    let scratch = Scratch::new("too-many");
    let keys = |count: usize| {
        move |directory: &mut Value| {
            let entry = json!({ "host": 11, "key": NEW_KEY });
            directory["report_keys"] = Value::Array(vec![entry; count]);
            directory["request_keys"] = json!([]);
        }
    };
    assert_eq!(
        refused(&scratch, keys(8193)),
        "refused: TooMany: the file lists more than 4096 hosts, more than 8192 keys in `report_keys` and \
         `request_keys` together, or more than 4096 shards"
    );
    let at_the_bound = refused(&scratch, keys(8192));
    assert!(
        at_the_bound.starts_with("refused: DuplicateKey(Host(11)): "),
        "{at_the_bound}"
    );
}

#[test]
fn a_malformed_key_names_its_entry_and_the_digits_a_key_holds() {
    let scratch = Scratch::new("key-digits");
    let short = &NEW_KEY[1..];
    let upper = NEW_KEY.to_uppercase();
    let cases = [
        ("report_keys", 0, short, "the report key of host 11"),
        (
            "request_keys",
            1,
            upper.as_str(),
            "the request key of host 12",
        ),
    ];
    for (list, at, key, named) in cases {
        let text = refused(&scratch, |d| d[list][at]["key"] = json!(key));
        assert_eq!(
            text,
            format!("{named}: expected 64 lowercase hexadecimal digits")
        );
        assert!(!text.contains(key), "NO-KEY-TEXT: {text}");
    }
}

/// `host` starts line 3 at column 1, so a reported column is a byte position within `host`.
fn with_line_3(host: &str) -> String {
    let opens =
        r#"{ "format": 2, "version": 1, "zone": 1, "zone_hold": false, "host_roles_max": 10,"#;
    let key = |digit: &str| format!(r#"[{{ "host": 11, "key": "{}" }}]"#, digit.repeat(64));
    let (report, request) = (key("1"), key("2"));
    let closes = format!(r#""shards": [], "report_keys": {report}, "request_keys": {request} }}"#);
    format!("{opens}\n\"hosts\": [\n{host}\n],\n{closes}\n")
}

#[test]
fn a_shape_error_reads_as_its_kind_at_its_line_and_column() {
    let scratch = Scratch::new("shape-kinds");
    let cases = [
        (
            r#"{ "role": "owner" }"#,
            "an unknown field at line 3 column 8",
        ),
        (
            r#"{ "state": "idle" }"#,
            "an unknown variant at line 3 column 17",
        ),
        (
            r#"{ "color": "red" }"#,
            "a value of the wrong type at line 3 column 16",
        ),
        (
            r#"{ "color": 70000 }"#,
            "a value its field does not take at line 3 column 16",
        ),
    ];
    for (host, expected) in cases {
        let path = scratch.write("directory.json", &with_line_3(host));
        let text = read(&path).unwrap_err().to_string();
        assert_eq!(text, expected);
        let quoted = ["role", "idle", "red", "70000"];
        assert!(!quoted.iter().any(|word| text.contains(word)), "{text}");
    }
}

#[test]
fn a_host_s_state_is_read_from_a_string_alone() {
    let scratch = Scratch::new("state-string");
    let loaded = |state: &str| {
        let rest = r#""host": 11, "instance": "i-0000000000000000b", "zone": 1, "partition": 1, "color": 0"#;
        let host = format!("{{ \"state\": {state}, {rest} }}");
        read(&scratch.write("directory.json", &with_line_3(&host)))
            .map(|directory| {
                directory
                    .host(Host::new(11).unwrap())
                    .map(|entry| entry.state)
            })
            .map_err(|error| error.to_string())
    };
    let wrong_type = |column: u32| {
        Err(format!(
            "a value of the wrong type at line 3 column {column}"
        ))
    };
    let states = [
        ("active", DirectoryState::Active),
        ("draining", DirectoryState::Draining),
        ("retired", DirectoryState::Retired),
    ];
    for (name, state) in states {
        assert_eq!(loaded(&format!("\"{name}\"")), Ok(Some(state)), "{name}");
        let object = format!("{{\"{name}\": null}}");
        assert_eq!(loaded(&object), wrong_type(11), "{name}");
    }
    for (value, column) in [("5", 12), ("true", 15), ("null", 15)] {
        assert_eq!(loaded(value), wrong_type(column), "{value}");
    }
}

fn disk(host: u64, volume: &str, reach: &str, units: u64) -> Value {
    json!({ "host": host, "volume": volume, "reach": reach, "units": units })
}

/// The fixture at format 3 with `disks` as its list.
fn listing(disks: Value) -> impl FnOnce(&mut Value) {
    move |directory| {
        directory["format"] = json!(3);
        directory["disks"] = disks;
    }
}

#[test]
fn formats_2_and_3_read_the_same_directory_where_no_disk_is_listed() {
    let scratch = Scratch::new("disks-none");
    let earlier = read(&scratch.directory(|_| {})).unwrap();
    assert_eq!(earlier.disks(), []);
    let bare = read(&scratch.directory(|d| d["format"] = json!(3))).unwrap();
    assert!(bare.repeats(&earlier));
    let empty = read(&scratch.directory(listing(json!([])))).unwrap();
    assert!(empty.repeats(&earlier));
}

#[test]
fn a_file_of_format_3_lists_a_disk_of_each_single_host_reach() {
    let scratch = Scratch::new("disks-read");
    let disks = json!([
        disk(12, "vol-0123456789abcdef0", "attached", 26_214_400),
        disk(11, "vol-0a", "instance", 1),
    ]);
    let directory = read(&scratch.directory(listing(disks))).unwrap();
    let read: Vec<_> = (directory.disks().iter())
        .map(|disk| {
            (
                disk.host.get(),
                disk.volume.as_str(),
                disk.reach,
                disk.units,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            (11, "vol-0a", Reach::Instance, 1),
            (12, "vol-0123456789abcdef0", Reach::Attached, 26_214_400),
        ]
    );
}

#[test]
fn a_list_of_disks_under_format_2_is_refused_with_the_format_to_raise() {
    let scratch = Scratch::new("disks-format-2");
    for disks in [json!([disk(11, "vol-0a", "instance", 1)]), json!([])] {
        assert_eq!(
            refused(&scratch, |d| d["disks"] = disks),
            "`disks` in a file of format 2: raise `format` to 3 once every loop of the zone runs a build that reads \
             format 3"
        );
    }
}

#[test]
fn a_format_outside_2_to_4_is_refused_ahead_of_the_shape() {
    let scratch = Scratch::new("format-range");
    for format in [0, 1, 5] {
        let text = refused(&scratch, |d| {
            d["format"] = json!(format);
            d["disks"] = json!("none");
        });
        assert_eq!(text, format!("format {format}, expected 2 to 4"));
    }
}

/// The SHA-256 that `sha256sum` prints for the text `start decision of release 41` with its line feed.
const START: &str = "aeaf6e811576e954eca46847f90dfab5e93dabbc574b89cc7a49ad8963285491";
const START_BYTES: [u8; 32] = [
    0xae, 0xaf, 0x6e, 0x81, 0x15, 0x76, 0xe9, 0x54, 0xec, 0xa4, 0x68, 0x47, 0xf9, 0x0d, 0xfa, 0xb5,
    0xe9, 0x3d, 0xab, 0xbc, 0x57, 0x4b, 0x89, 0xcc, 0x7a, 0x49, 0xad, 0x89, 0x63, 0x28, 0x54, 0x91,
];
/// The SHA-256 that `sha256sum` prints for the text `rollback decision of release 41` with its line feed.
const ROLLBACK: &str = "64d50de44d1d464330b013e8e58d2033eeab52b17d8ba95e652f58e6c13969cb";
const ROLLBACK_BYTES: [u8; 32] = [
    0x64, 0xd5, 0x0d, 0xe4, 0x4d, 0x1d, 0x46, 0x43, 0x30, 0xb0, 0x13, 0xe8, 0xe5, 0x8d, 0x20, 0x33,
    0xee, 0xab, 0x52, 0xb1, 0x7d, 0x8b, 0xa9, 0x5e, 0x65, 0x2f, 0x58, 0xe6, 0xc1, 0x39, 0x69, 0xcb,
];
const DECISIONS: [(&str, &str); 2] = [("start_decision", START), ("rollback_decision", ROLLBACK)];

#[test]
fn a_file_of_format_4_names_each_decision_by_itself_and_an_absent_field_names_none() {
    let scratch = Scratch::new("decisions-read");
    let (start, rollback) = (Some(START_BYTES), Some(ROLLBACK_BYTES));
    let cases = [
        (&DECISIONS[..], (start, rollback)),
        (&DECISIONS[..1], (start, None)),
        (&DECISIONS[1..], (None, rollback)),
        (&[], (None, None)),
    ];
    for (fields, expected) in cases {
        let edit = |d: &mut Value| {
            d["format"] = json!(4);
            (fields.iter()).for_each(|(field, digest)| d[*field] = json!(digest));
        };
        let directory = read(&scratch.directory(edit)).unwrap();
        let named = (directory.start_decision(), directory.rollback_decision());
        assert_eq!(named, expected, "{fields:?}");
    }
}

/// The format is checked ahead of the digits, so a decision of another form reads the same refusal.
#[test]
fn a_decision_below_format_4_is_refused_by_its_field_with_the_format_to_raise() {
    let scratch = Scratch::new("decisions-format");
    for format in [2, 3] {
        for ((field, digest), cut) in DECISIONS.into_iter().flat_map(|row| [(row, 64), (row, 2)]) {
            let text = refused(&scratch, |d| {
                d["format"] = json!(format);
                d[field] = json!(digest[..cut]);
            });
            assert_eq!(
                text,
                format!(
                    "`{field}` in a file of format {format}: raise `format` to 4 once every loop of the zone runs a \
                     build that reads format 4"
                ),
                "{cut} digits"
            );
        }
    }
}

/// NO-KEY-TEXT: each refusal is compared whole, so it holds no text of the file.
#[test]
fn a_decision_of_another_form_is_refused_by_its_field_s_name_alone() {
    let scratch = Scratch::new("decisions-digits");
    for (field, digest) in DECISIONS {
        let malformed = [
            format!("{}B", &digest[..63]),
            digest[..63].to_owned(),
            format!("{digest}0"),
            String::new(),
        ];
        let with = |value: Value| {
            refused(&scratch, |d| {
                d["format"] = json!(4);
                d[field] = value;
            })
        };
        for digits in malformed {
            let expected = format!("`{field}`: expected 64 lowercase hexadecimal digits");
            assert_eq!(with(json!(digits)), expected, "{digits:?}");
        }
    }
}

/// NO-KEY-TEXT for a decision that is no text, and for a repeated one. The field stands first on the file's second
/// line, so each column is the count of the characters up to the end of what the parser read there.
#[test]
fn a_decision_that_is_no_text_is_refused_by_its_place_and_a_repeated_one_by_its_field_s_name() {
    let scratch = Scratch::new("decisions-shape");
    let mut directory: Value = serde_json::from_str(DIRECTORY).unwrap();
    directory["format"] = json!(4);
    let rest = directory.to_string().split_off(1);
    let with = |line: String| {
        let path = scratch.write("directory.json", &format!("{{\n{line},\n{rest}"));
        read(&path).unwrap_err().to_string()
    };
    for ((field, digest), [null, number, repeated]) in
        DECISIONS.into_iter().zip([[21, 24, 100], [24, 27, 106]])
    {
        let wrong = "a value of the wrong type at line 2 column";
        let named = |value: &str| format!("\"{field}\":{value}");
        assert_eq!(with(named("null")), format!("{wrong} {null}"));
        assert_eq!(with(named("8675309")), format!("{wrong} {number}"));
        let quoted = named(&format!("\"{digest}\""));
        assert_eq!(
            with(format!("{quoted},{quoted}")),
            format!("duplicate field `{field}` at line 2 column {repeated}")
        );
    }
}

#[test]
fn each_unsound_disk_reads_the_check_that_refuses_it() {
    let scratch = Scratch::new("disk-refusals");
    let sound = disk(11, "vol-0a", "instance", 1);
    let set = [
        (
            disk(13, "vol-0b", "instance", 1),
            "refused: UnlistedDisk(Host(13)): a disk names host 13, which `hosts` does not list",
        ),
        (
            disk(12, "vol-0b", "shared", 1),
            "refused: SharedDisk(Host(12)): a disk of host 12 has the reach `shared`, and `disks` takes `instance` \
             or `attached`",
        ),
        (
            disk(12, "vol-0b", "attached", 0),
            "refused: EmptyDisk(Host(12)): a disk of host 12 has 0 `units`",
        ),
        (
            disk(12, "vol-0a", "attached", 1),
            "refused: DuplicateDisk(Host(12)): a disk of host 12 names the volume of an earlier entry of `disks`",
        ),
        (disk(0, "vol-0b", "instance", 1), "host 0"),
        (
            disk(12, "vol-0B", "instance", 1),
            "the volume of a disk of host 12: expected `vol-` and 1 to 17 lowercase hexadecimal digits",
        ),
    ];
    for (second, expected) in set {
        assert_eq!(refused(&scratch, listing(json!([sound, second]))), expected);
    }
    let foreign = |d: &mut Value| {
        listing(json!([sound, disk(12, "vol-0b", "instance", 1)]))(d);
        d["hosts"][1]["zone"] = json!(2);
    };
    assert_eq!(
        refused(&scratch, foreign),
        "refused: ForeignDisk(Host(12)): a disk names host 12, which `hosts` lists in another zone than the \
         directory's"
    );
    let many: Vec<Value> = (1..=4097)
        .map(|at| disk(11, &format!("vol-{at:08x}"), "instance", 1))
        .collect();
    assert_eq!(
        refused(&scratch, listing(json!(many))),
        "refused: TooManyDisks: the file lists more than 4096 disks"
    );
    read(&scratch.directory(listing(json!(many[1..])))).expect("4096 disks are admitted");
}

#[test]
fn a_disk_of_another_shape_is_refused_by_its_place_alone() {
    let scratch = Scratch::new("disk-shapes");
    let with = |field: &str, value: Value| {
        let mut entry = disk(11, "vol-0a", "instance", 1);
        entry[field] = value;
        json!([entry])
    };
    let mut bare = disk(11, "vol-0a", "instance", 1);
    bare.as_object_mut().unwrap().remove("units");
    let wrong = "a value of the wrong type at ";
    let cases = [
        (Value::Null, wrong),
        (json!([[11, "vol-0a", "instance", 1]]), wrong),
        (with("reach", json!({ "instance": null })), wrong),
        (with("units", json!("1")), wrong),
        (
            with("units", json!(-1)),
            "a value its field does not take at ",
        ),
        (with("reach", json!("local")), "an unknown variant at "),
        (with("serial", json!("AWS0")), "an unknown field at "),
        (json!([bare]), "missing field `units` at "),
    ];
    for (disks, opens) in cases {
        let shown = disks.to_string();
        let text = refused(&scratch, listing(disks));
        assert!(text.starts_with(opens), "{shown}: {text}");
        for quoted in ["vol-0a", "local", "serial", "AWS0"] {
            assert!(!text.contains(quoted), "{shown}: {text}");
        }
    }
}
