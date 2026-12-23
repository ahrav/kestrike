use kestrike::failover::records::Host;
use kestrike::failover::zone_loop::directory::DirectoryRefusal;
use kestrike::net::ownership::Shard;
use serde_json::{Value, json};

use super::{DirectoryError, read};
use crate::fixture::Scratch;

fn refused(scratch: &Scratch, edit: impl FnOnce(&mut Value)) -> String {
    read(&scratch.directory(edit)).unwrap_err().to_string()
}

/// A key value distinct from every key of the fixture directory.
const NEW_KEY: &str = "3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d3d";

/// `read` formats listing refusals as `refused: <Debug>: <condition>`.
#[test]
fn a_listing_refusal_keeps_its_debug_form_and_states_the_condition() {
    type Edit = fn(&mut Value);
    let layout = "the layout of shard 1 has fewer than 3 slots, a `slot_units` other than its `entries` require, \
                  or `units` below the floor of its slots";
    let cases: [(Edit, String); 11] = [
        (
            |d| d["host_roles_max"] = json!(0),
            "refused: RolesMax: `host_roles_max` is 0 or above 128".to_owned(),
        ),
        (
            |d| d["host_roles_max"] = json!(129),
            "refused: RolesMax: `host_roles_max` is 0 or above 128".to_owned(),
        ),
        (
            |d| d["hosts"][1]["host"] = json!(11),
            "refused: DuplicateHost(Host(11)): host 11 is listed more than once".to_owned(),
        ),
        (
            |d| d["hosts"][1]["instance"] = json!("i-0000000000000000b"),
            "refused: DuplicateInstance(Host(12)): host 12 names the instance of a lower-numbered host"
                .to_owned(),
        ),
        (
            |d| d["shards"][1]["shard"] = json!(1),
            "refused: DuplicateShard(Shard(1)): shard 1 is listed more than once".to_owned(),
        ),
        (
            |d| d["shards"][0]["layout"]["slots"] = json!(2),
            format!("refused: Layout(Shard(1), TooFewSlots {{ slots: 2 }}): {layout}"),
        ),
        (
            |d| d["shards"][0]["layout"]["units"] = json!(17),
            format!("refused: Layout(Shard(1), BelowFloor {{ units: 17, floor: 18 }}): {layout}"),
        ),
        (
            |d| {
                d["request_keys"].as_array_mut().unwrap().pop();
            },
            "refused: MissingKey(Host(12)): host 12 lacks a report key or a request key".to_owned(),
        ),
        (
            |d| {
                let second = json!({ "host": 11, "key": NEW_KEY });
                d["report_keys"].as_array_mut().unwrap().push(second);
            },
            "refused: DuplicateKey(Host(11)): host 11 has two report keys or two request keys"
                .to_owned(),
        ),
        (
            |d| {
                let reported = d["report_keys"][1]["key"].clone();
                d["request_keys"][0]["key"] = reported;
            },
            "refused: SharedKey(Host(11)): a key of host 11 holds the value of an earlier entry of \
             `report_keys` or `request_keys`"
                .to_owned(),
        ),
        (
            |d| {
                for (list, digit) in [("report_keys", "3"), ("request_keys", "4")] {
                    let key = json!({ "host": 13, "key": digit.repeat(64) });
                    d[list].as_array_mut().unwrap().push(key);
                }
            },
            "refused: UnlistedKey(Host(13)): a key names host 13, which `hosts` does not list"
                .to_owned(),
        ),
    ];
    let scratch = Scratch::new("listing-refusals");
    for (edit, expected) in cases {
        assert_eq!(refused(&scratch, edit), expected);
    }
    let at_the_bound = scratch.directory(|d| d["host_roles_max"] = json!(128));
    read(&at_the_bound).expect("`host_roles_max` of 128 is admitted");
}

/// `read` assigns each shard the file's zone and creates keys from `report_keys` and `request_keys`, so the test
/// constructs the foreign-shard and foreign-key refusals directly.
#[test]
fn a_refusal_of_a_foreign_shard_or_key_states_its_condition() {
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

#[test]
fn a_shape_error_reads_as_its_kind_at_line_3_and_its_column() {
    let scratch = Scratch::new("shape-kinds");
    let cases = [
        (r#""role": "owner", "state": "active""#, "an unknown field"),
        (r#""state": "idle""#, "an unknown variant"),
        (
            r#""state": "active", "color": "red""#,
            "a value of the wrong type",
        ),
        (
            r#""state": "active", "color": 70000"#,
            "a value its field does not take",
        ),
    ];
    for (edit, kind) in cases {
        let color = if edit.contains("color") {
            ""
        } else {
            r#""color": 0, "#
        };
        let file = format!(
            "{{\"format\": 2, \"version\": 1, \"zone\": 1, \"zone_hold\": false, \"host_roles_max\": 10,\n\
             \"hosts\": [{{\"host\": 11, \"instance\": \"i-0000000000000000b\", \"zone\": 1, \"partition\": 1, {color}\n\
             {edit}}}], \"shards\": [], \"report_keys\": [], \"request_keys\": []}}\n"
        );
        let text = read(&scratch.write("directory.json", &file))
            .unwrap_err()
            .to_string();
        let column = text
            .strip_prefix(&format!("{kind} at line 3 column "))
            .unwrap_or_else(|| panic!("{kind}: {text}"));
        assert!(column.parse::<usize>().is_ok(), "{kind}: {text}");
        let quoted = ["role", "idle", "red", "70000"];
        assert!(!quoted.iter().any(|word| text.contains(word)), "{text}");
    }
}
