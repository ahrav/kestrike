use kestrike::failover::report::status::{
    CLASSES, ExceptionRow, STANDBYS, STORE_ALARMS, StatusKey, StatusReader, ZonePart,
};
use kestrike::failover::rollout::{Reason, State};
use kestrike::failover::standbys::Zone;
use kestrike::net::ownership::Shard;
use serde_json::Value;

use super::view;

const CONTRACT: &str = include_str!("../../kestrike/src/failover/report/status_contract.json");
const CATALOG: &str = include_str!("../../kestrike/src/failover/report/alarms.json");

fn contract() -> Value {
    serde_json::from_str(CONTRACT).unwrap()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn parts(contract: &Value, case: &str) -> Vec<ZonePart> {
    let key: [u8; 32] = unhex(contract["key"].as_str().unwrap()).try_into().unwrap();
    let key = StatusKey::derive(&key);
    let bytes = unhex(contract["cases"][case]["bytes"].as_str().unwrap());
    StatusReader::default()
        .accept(&bytes, |_| Some(key))
        .unwrap()
        .zones
}

fn labels(contract: &Value, table: &str) -> Vec<String> {
    (contract["labels"][table].as_array().unwrap().iter())
        .map(|label| label.as_str().unwrap().to_owned())
        .collect()
}

fn blank() -> ZonePart {
    ZonePart::blank(Zone(1))
}

#[test]
fn each_sealed_fixture_of_the_contract_reads_the_view_the_contract_gives_it() {
    let contract = contract();
    let mut compared = 0;
    for (name, case) in contract["cases"].as_object().unwrap() {
        let expected = case["view"]["zones"].as_array().unwrap();
        let parts = parts(&contract, name);
        assert_eq!(parts.len(), expected.len(), "{name}");
        for (part, expected) in parts.iter().zip(expected) {
            assert_eq!(&view(part), expected, "{name}");
            compared += 1;
        }
    }
    assert!(compared > 0, "the contract's fixtures hold no part");
}

#[test]
fn each_label_value_reads_the_name_the_contract_s_table_gives_its_code() {
    let contract = contract();
    let gate = |part: &ZonePart, member: &str| view(part)["gate"][member].clone();
    let states = labels(&contract, "gate.state");
    assert_eq!(states.len(), State::COUNT + 1);
    assert_eq!(gate(&blank(), "state"), states[0].as_str());
    for (at, state) in State::ALL.into_iter().enumerate() {
        let part = ZonePart {
            gate_state: Some(state),
            ..blank()
        };
        assert_eq!(gate(&part, "state"), states[at + 1].as_str());
    }
    let reasons = labels(&contract, "gate.reason");
    assert_eq!(reasons.len(), Reason::COUNT + 1);
    assert_eq!(gate(&blank(), "reason"), reasons[0].as_str());
    for (at, reason) in Reason::ALL.into_iter().enumerate() {
        let part = ZonePart {
            gate_reason: Some(reason),
            ..blank()
        };
        assert_eq!(gate(&part, "reason"), reasons[at + 1].as_str());
    }
    let alarms = labels(&contract, "store.alarm");
    assert_eq!(alarms.len(), STORE_ALARMS.len());
    for (at, &alarm) in STORE_ALARMS.iter().enumerate() {
        let mut part = blank();
        part.store.alarm = alarm;
        assert_eq!(view(&part)["store"]["alarm"], alarms[at].as_str());
    }
    let classes = labels(&contract, "class");
    let standbys = labels(&contract, "standby");
    assert_eq!(
        (classes.len(), standbys.len()),
        (CLASSES.len(), STANDBYS.len())
    );
    for (class_at, &class) in CLASSES.iter().enumerate() {
        for (standby_at, &standby) in STANDBYS.iter().enumerate() {
            let row = ExceptionRow {
                shard: Shard::new(7).unwrap(),
                class,
                standby,
                age_us: 9,
            };
            let part = ZonePart {
                rows: vec![row],
                ..blank()
            };
            let rendered = &view(&part)["rows"][0];
            assert_eq!(rendered["class"], classes[class_at].as_str());
            assert_eq!(rendered["standby"], standbys[standby_at].as_str());
        }
    }
}

#[test]
fn every_status_signal_and_filter_of_the_alarm_catalog_stands_at_its_path_of_the_view() {
    let contract = contract();
    let view = view(&parts(&contract, "two-zones")[0]);
    let catalog: Value = serde_json::from_str(CATALOG).unwrap();
    let mut rows = 0;
    for row in catalog["rows"].as_array().unwrap() {
        if row["source"] != "status" {
            continue;
        }
        rows += 1;
        let filters = (row["where"].as_array().unwrap().iter())
            .chain(row["guard"].as_array().unwrap())
            .map(|filter| &filter["field"]);
        for field in std::iter::once(&row["signal"]).chain(filters) {
            let path = field.as_str().unwrap();
            let path = path
                .strip_prefix("zones.")
                .unwrap_or_else(|| panic!("{path}"));
            let member = path.split('.').try_fold(&view, |at, name| at.get(name));
            assert!(member.is_some(), "{} reads {path}", row["id"]);
        }
    }
    assert!(rows > 0, "the catalog holds no status row");
}

#[test]
fn each_flag_of_the_part_reads_true_at_its_own_name_of_the_contract_s_table_alone() {
    let names = labels(&contract(), "flags");
    let sets: [fn(&mut ZonePart); 8] = [
        |part| part.flags.reports = true,
        |part| part.flags.instances = true,
        |part| part.flags.volumes = true,
        |part| part.flags.store = true,
        |part| part.flags.warm_up = true,
        |part| part.flags.zone_host = true,
        |part| part.flags.operator = true,
        |part| part.flags.cap_below = true,
    ];
    assert_eq!(names.len(), sets.len());
    for (at, set) in sets.into_iter().enumerate() {
        let mut part = blank();
        set(&mut part);
        let flags = view(&part)["flags"].clone();
        let read = flags.as_object().unwrap();
        assert_eq!(read.len(), names.len(), "{flags}");
        for (place, name) in names.iter().enumerate() {
            assert_eq!(
                flags[name.as_str()],
                place == at,
                "{name} with flag {at} set"
            );
        }
    }
}
