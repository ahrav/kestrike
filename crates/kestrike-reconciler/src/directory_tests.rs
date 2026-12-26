use kestrike::failover::records::Host;
use kestrike::failover::zone_loop::directory::{DirectoryRefusal, DirectoryState};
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
