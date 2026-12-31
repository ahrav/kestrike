use core::num::NonZeroU64;
use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::codec::tests::fixed;
use super::*;
use crate::failover::records::{ATTEMPTS_MAX, Host};
use crate::failover::report::tests::{hex, kebab, paths, unhex};
use crate::failover::report::{Members, ReportError, ReportKey, SealError};
use crate::failover::sim::host;
use crate::failover::standbys::Zone;
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::status::Blocker;
use crate::net::ownership::Shard;
use crate::storage::LSN_LIMIT;

const CONTRACT: &str = include_str!("status_contract.json");
const KEY: [u8; 32] = [0xC3; 32];
const BOOT: [u8; 16] = [0x3C; 16];
const PERIOD: NonZeroU64 = NonZeroU64::new(1_000).unwrap();
const SEALED: u64 = 1_750_000_000_000_000;
const IDENTITY: u64 = 0x0A0B_0C0D_0E0F_1011;

pub(crate) fn status_key() -> StatusKey {
    StatusKey::derive(&KEY)
}

pub(crate) fn key_of(_: Host) -> Option<StatusKey> {
    Some(status_key())
}

pub(crate) fn writer() -> StatusWriter {
    writer_at(BOOT)
}

/// The fixtures' writer under the boot nonce `boot`.
pub(crate) fn writer_at(boot: [u8; 16]) -> StatusWriter {
    fixed(host(IDENTITY), boot, status_key(), PERIOD)
}

/// A writer of the reconciler `identity` under [`status_key`], with the boot nonce `boot` and the seal period
/// `period_us`.
pub(crate) fn writer_of(identity: Host, boot: [u8; 16], period_us: NonZeroU64) -> StatusWriter {
    fixed(identity, boot, status_key(), period_us)
}

fn shard(number: u32) -> Shard {
    Shard::new(number).unwrap()
}

fn known(used: u64, limit: u64) -> Members {
    Members::Known { used, limit }
}

/// A part of `zone` whose count slots hold values that differ within each table, and `rows` exception rows aged
/// 10,000 s, 9,999 s and so on.
pub(crate) fn sample(zone: u16, rows: usize) -> ZonePart {
    let from = |base: u32| move |at: usize| base + at as u32;
    let events = Events {
        refused: core::array::from_fn(from(100)),
        reservations: core::array::from_fn(from(110)),
        enrollments: core::array::from_fn(from(120)),
        decisions: core::array::from_fn(from(130)),
        errors: core::array::from_fn(from(140)),
        creates: core::array::from_fn(from(160)),
        attaches: core::array::from_fn(from(170)),
        reclaims: core::array::from_fn(from(180)),
        alarms: core::array::from_fn(from(190)),
        begun: core::array::from_fn(from(195)),
    };
    let classes = [
        Class::Recovering,
        Class::Withdrawn,
        Class::Blocked,
        Class::Silent,
        Class::Cold,
    ];
    let standbys = [
        Standby::Within,
        Standby::Past,
        Standby::Enrolling,
        Standby::Unknown,
    ];
    ZonePart {
        zone: Zone(zone),
        tick: 77,
        flags: Flags {
            reports: true,
            instances: true,
            volumes: false,
            store: true,
            warm_up: false,
            zone_host: false,
            operator: true,
            cap_below: true,
        },
        classes: core::array::from_fn(from(1)),
        stale_serving: 2,
        stale_oldest_us: Some(45_000_000),
        standby: core::array::from_fn(from(10)),
        needs: [3, 4],
        blockers: core::array::from_fn(from(20)),
        census: known(40, 64),
        attaches: Attaches {
            live: 5,
            ended_paired: 6,
            ended_unpaired: 7,
            gone: 8,
            pairs: known(9, 64),
            closed: [1, 2, 3, 4, 5],
        },
        receipts: [11, 12, 13, 14],
        volumes: [15, 16, 17, 18],
        unnamed_volumes: Some(28),
        hosts: Hosts {
            verdicts: [19, 20, 21, 22],
            silent: known(2, 61),
            self_suspect: 23,
        },
        budgets: Budgets {
            attempts: known(9, u64::from(ATTEMPTS_MAX)),
            generation: known(4, u64::from(u32::MAX) - 1),
            lsn: known(30, LSN_LIMIT + 1),
        },
        store: StoreState {
            alarm: StoreAlarm::Namespace,
            outcomes: [24, 25, 26, 27],
        },
        events,
        omitted: if rows == MAX_ROWS { 3 } else { 0 },
        gate_state: Some(crate::failover::rollout::State::Halted),
        gate_reason: Some(crate::failover::rollout::Reason::ProgressUnverified),
        gate_hold_alarm: HoldAlarm::Clear,
        owners_ended: 29,
        enrolling_past: 11,
        owners_lost_unfenced: 5,
        owners_lost_unfenced_replaced: 2,
        moved_unserved: 12,
        surveys_late: 13,
        rows: (0..rows)
            .map(|at| ExceptionRow {
                shard: shard(1_000 + at as u32),
                class: classes[at % classes.len()],
                standby: standbys[at % standbys.len()],
                age_us: 10_000_000_000 - 1_000_000 * at as u64,
            })
            .collect(),
    }
}

fn members(members: Members) -> Value {
    match members {
        Members::Unavailable => Value::Null,
        Members::Known { used, limit } => json!({"used": used, "limit": limit}),
    }
}

fn of<T: core::fmt::Debug>(table: &[T]) -> Vec<String> {
    table.iter().map(kebab).collect()
}

/// Per count table and label field, its label names: name `k` labels slot `k` or wire code `k`.
pub(crate) fn tables() -> Value {
    let blockers = Blocker::ALL;
    use crate::failover::loss::Health;
    use crate::failover::standbys::{Closed, Need};
    let positions = [
        [need_at(Need::Standby), need_at(Need::Fresh)].to_vec(),
        [
            HostEvidence::Live,
            HostEvidence::Lost,
            HostEvidence::Conflict,
            HostEvidence::Unknown,
        ]
        .map(verdict_at)
        .to_vec(),
        [
            Some(Health::Available),
            Some(Health::Impaired),
            Some(Health::Lost),
            None,
        ]
        .map(health_at)
        .to_vec(),
        [
            Closed::LiveCap,
            Closed::EntryCap,
            Closed::PairCap,
            Closed::OwnEntry,
            Closed::KeyTaken,
        ]
        .map(closed_at)
        .to_vec(),
    ];
    for listed in positions {
        assert_eq!(
            listed,
            (0..listed.len()).collect::<Vec<_>>(),
            "each value has its own slot"
        );
    }
    json!({
        "class": of(CLASSES),
        "standby": of(STANDBYS),
        "standby.counts": of(&STANDBYS[..STANDBYS.len() - 1]),
        "blockers": of(&blockers),
        "needs": ["standby", "fresh"],
        "receipts": of(RECEIPTS),
        "volumes": ["available", "impaired", "lost", "unknown"],
        "verdicts": ["live", "lost", "conflict", "unknown"],
        "closed": ["live-cap", "entry-cap", "pair-cap", "own-entry", "key-taken"],
        "store.alarm": of(STORE_ALARMS),
        "store.outcomes": ["unknown", "unavailable", "refused", "log"],
        "events.refused": of(REFUSED),
        "events.reservations": of(RESERVATIONS),
        "events.enrollments": of(ENROLLMENTS),
        "events.decisions": of(DECISIONS),
        "events.errors": of(STEP_ERRORS),
        "events.creates": of(CREATES),
        "events.attaches": of(ATTACHES),
        "events.reclaims": of(RECLAIMS),
        "events.alarms": of(ALARMS),
        "events.begun": of(ALARMS),
        "flags": [
            "reports", "instances", "volumes", "store", "warm-up", "zone-host", "operator", "cap-below",
        ],
        "gate.state": ([&["absent".to_owned()][..], &of(&crate::failover::rollout::State::ALL)].concat()),
        "gate.reason": ([&["none".to_owned()][..], &of(&crate::failover::rollout::Reason::ALL)].concat()),
        "gate.hold_alarm": of(HOLD_ALARMS),
    })
}

fn named(tables: &Value, table: &str, counts: &[u32]) -> Value {
    let listed = tables[table].as_array().unwrap();
    assert_eq!(listed.len(), counts.len(), "{table}");
    let names = listed.iter().map(|name| name.as_str().unwrap().to_owned());
    Value::Object(names.zip(counts.iter().map(|&n| json!(n))).collect())
}

/// The contract view of one part.
pub(crate) fn part_view(p: &ZonePart) -> Value {
    static TABLES: std::sync::LazyLock<Value> = std::sync::LazyLock::new(tables);
    let t = &*TABLES;
    let f = p.flags;
    let flags = [
        f.reports,
        f.instances,
        f.volumes,
        f.store,
        f.warm_up,
        f.zone_host,
        f.operator,
        f.cap_below,
    ];
    let flag_names = t["flags"].as_array().unwrap().iter();
    let flag_names = flag_names.map(|name| name.as_str().unwrap().to_owned());
    let e = &p.events;
    json!({
        "zone": p.zone.0,
        "tick": p.tick,
        "flags": Value::Object(flag_names.zip(flags.map(Value::Bool)).collect()),
        "classes": named(t, "class", &p.classes),
        "stale_serving": p.stale_serving,
        "stale_oldest_us": p.stale_oldest_us,
        "standby": named(t, "standby.counts", &p.standby),
        "needs": named(t, "needs", &p.needs),
        "blockers": named(t, "blockers", &p.blockers),
        "census": members(p.census),
        "attaches": {
            "live": p.attaches.live,
            "ended_paired": p.attaches.ended_paired,
            "ended_unpaired": p.attaches.ended_unpaired,
            "gone": p.attaches.gone,
            "pairs": members(p.attaches.pairs),
            "closed": named(t, "closed", &p.attaches.closed),
        },
        "receipts": named(t, "receipts", &p.receipts),
        "volumes": named(t, "volumes", &p.volumes),
        "unnamed_volumes": p.unnamed_volumes,
        "hosts": {
            "verdicts": named(t, "verdicts", &p.hosts.verdicts),
            "silent": members(p.hosts.silent),
            "self_suspect": p.hosts.self_suspect,
        },
        "budgets": {
            "attempts": members(p.budgets.attempts),
            "generation": members(p.budgets.generation),
            "lsn": members(p.budgets.lsn),
        },
        "store": {
            "alarm": kebab(p.store.alarm),
            "outcomes": named(t, "store.outcomes", &p.store.outcomes),
        },
        "events": {
            "refused": named(t, "events.refused", &e.refused),
            "reservations": named(t, "events.reservations", &e.reservations),
            "enrollments": named(t, "events.enrollments", &e.enrollments),
            "decisions": named(t, "events.decisions", &e.decisions),
            "errors": named(t, "events.errors", &e.errors),
            "creates": named(t, "events.creates", &e.creates),
            "attaches": named(t, "events.attaches", &e.attaches),
            "reclaims": named(t, "events.reclaims", &e.reclaims),
            "alarms": named(t, "events.alarms", &e.alarms),
            "begun": named(t, "events.begun", &e.begun),
        },
        "omitted": p.omitted,
        "gate": {
            "state": p.gate_state.map_or("absent".to_owned(), kebab),
            "reason": p.gate_reason.map_or("none".to_owned(), kebab),
            "hold_alarm": kebab(p.gate_hold_alarm),
        },
        "owners_ended": p.owners_ended,
        "enrolling_past": p.enrolling_past,
        "owners_lost_unfenced": p.owners_lost_unfenced,
        "owners_lost_unfenced_replaced": p.owners_lost_unfenced_replaced,
        "moved_unserved": p.moved_unserved,
        "surveys_late": p.surveys_late,
        "rows": p.rows.iter().map(|row| json!({
            "shard": row.shard.get(),
            "class": kebab(row.class),
            "standby": kebab(row.standby),
            "age_us": row.age_us,
        })).collect::<Vec<_>>(),
    })
}

/// The contract view of a status.
pub(crate) fn view(status: &ReconcilerStatus) -> Value {
    json!({
        "writer": {"host": status.writer.host.get(), "boot": hex(&status.writer.boot)},
        "sequence": status.sequence,
        "sealed_at_us": status.sealed_at_us,
        "zones": status.zones.iter().map(part_view).collect::<Vec<_>>(),
    })
}

fn cases() -> Vec<(&'static str, Vec<ZonePart>)> {
    use crate::failover::rollout::{Reason, State};
    let mut quiet = sample(1, 0);
    quiet.census = Members::Unavailable;
    quiet.stale_serving = 0;
    quiet.stale_oldest_us = None;
    quiet.unnamed_volumes = None;
    quiet.store.alarm = StoreAlarm::Clear;
    let mut held = quiet.clone();
    (held.gate_state, held.gate_reason) = (Some(State::Held), Some(Reason::Authorization));
    held.gate_hold_alarm = HoldAlarm::Raised;
    vec![
        ("empty", Vec::new()),
        ("one-zone", vec![quiet]),
        ("two-zones", vec![sample(1, 3), sample(2, MAX_ROWS)]),
        ("held-raised", vec![held]),
    ]
}

pub(crate) fn sealed(zones: &[ZonePart]) -> Vec<u8> {
    writer().seal(zones, SEALED, 0).unwrap()
}

fn at_code<T: PartialEq>(table: &[T], value: T) -> usize {
    table.iter().position(|listed| *listed == value).unwrap()
}

/// The contract pins the layout, the label tables, the view's field paths and sealed fixtures: each case seals to
/// its bytes and accepts to its view, the widths of each wire table add to its part's length, every field has a
/// unit, and each refusal fixture refuses with its error.
#[test]
fn status_fields_and_fixtures() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    assert_eq!(contract["schema"], SCHEMA);
    assert_eq!(contract["key"], hex(&KEY));
    assert_eq!(contract["status_key"], hex(&status_key().0));
    let layout = &contract["layout"];
    for (name, value) in [
        ("header", 48),
        ("part", PART_LEN),
        ("row", ROW_LEN),
        ("tag", 32),
        ("max_zones", MAX_ZONES),
        ("max_rows", MAX_ROWS),
        ("max_len", MAX_LEN),
    ] {
        assert_eq!(layout[name], value, "{name}");
    }
    assert_eq!(
        layout["bound"],
        format!(
            "a status is {} + sum over its parts of ({PART_LEN} + {ROW_LEN} * rows) bytes; at {MAX_ZONES} parts of \
             {MAX_ROWS} rows it is {},{:03} bytes, within {} KiB",
            48 + 32,
            MAX_LEN / 1000,
            MAX_LEN % 1000,
            MAX_LEN.div_ceil(1024)
        ),
        "the bound text states the layout constants"
    );
    assert_eq!(contract["labels"], tables());
    let widths = |part: &str| -> usize {
        let rows = contract["wire"][part].as_array().unwrap();
        rows.iter()
            .map(|row| row[1].as_u64().unwrap() as usize)
            .sum()
    };
    assert_eq!(
        (widths("header"), widths("part"), widths("row")),
        (48, PART_LEN, ROW_LEN)
    );
    let mut fields = BTreeSet::new();
    for (name, zones) in cases() {
        let case = &contract["cases"][name];
        let bytes = sealed(&zones);
        assert_eq!(case["bytes"], hex(&bytes), "{name}");
        let accepted = StatusReader::default().accept(&bytes, key_of).unwrap();
        assert_eq!(accepted.zones, zones, "{name}");
        assert_eq!(case["view"], view(&accepted), "{name}");
        paths(&view(&accepted), "", &mut fields);
    }
    let listed: BTreeSet<String> = (contract["fields"].as_array().unwrap().iter())
        .map(|path| path.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(listed, fields);
    let units = contract["units"].as_object().unwrap();
    let missing: Vec<&String> = (fields.iter())
        .filter(|path| !units.contains_key(*path))
        .collect();
    assert!(missing.is_empty(), "fields without a unit: {missing:?}");
    assert_eq!(LSN_END_MAX, LSN_LIMIT + 1);
    assert_eq!(part::LSN_END_LIMITS, [(1 << 32) - 1, (1 << 48) - 1]);
    let own = "a reader refuses any other limit";
    let either = "a reader admits this limit and 2^32 - 1, the limit of a status sealed by a build whose journal \
                  ends at 2^32 - 2, and refuses any other limit";
    for (budget, name, limit, readers) in [
        ("attempts", "ATTEMPTS_MAX", u64::from(ATTEMPTS_MAX), own),
        ("generation", "GENERATION_MAX", part::GENERATION_MAX, own),
        ("lsn", "LSN_LIMIT + 1", LSN_END_MAX, either),
    ] {
        let above = limit.checked_next_power_of_two().unwrap();
        let below = above.checked_sub(limit).unwrap();
        assert_eq!(
            units[&format!("zones.budgets.{budget}.limit")],
            format!("{name}, 2^{} - {below}; {readers}", above.trailing_zeros()),
            "the unit of the {budget} limit names its constant and states its value"
        );
    }
    let opening = "the highest attempt counter, generation and next LSN among the zone's shard records, the \
                   generation capped at GENERATION_MAX; ";
    assert!(
        (units["zones.budgets"].as_str()).is_some_and(|unit| unit.starts_with(opening)),
        "the unit of zones.budgets opens with the three maxima and the cap on the generation"
    );
    let above = part::GENERATION_MAX.checked_next_power_of_two().unwrap();
    let below = above.checked_sub(part::GENERATION_MAX).unwrap();
    assert_eq!(
        units["zones.budgets.generation"],
        format!(
            "the highest generation, capped at GENERATION_MAX = 2^{} - {below}, the last a replacement can \
             activate: a record past that generation reads GENERATION_MAX",
            above.trailing_zeros()
        ),
        "the unit of the generation budget states the cap and its value"
    );
    assert_eq!(
        units["zones.budgets.generation.used"],
        "the highest generation, capped at GENERATION_MAX"
    );
    let next = "the highest next LSN, of LSN_LIMIT + 1 = 2^48 - 1: per shard record the end of its last suffix, or \
                its cut where it holds none, ";
    assert!(
        (units["zones.budgets.lsn"].as_str()).is_some_and(|unit| unit.starts_with(next)),
        "the unit of zones.budgets.lsn opens with the highest next LSN and a record's next LSN"
    );
    assert_eq!(
        units["zones.budgets.lsn.used"],
        "the highest next LSN, capped at the limit; it passes 2^32 - 1, the limit of a status sealed by a build \
         whose journal ends at 2^32 - 2, once a record's chain does"
    );
    for (name, refusal) in contract["refusals"].as_object().unwrap() {
        let bytes = unhex(refusal["bytes"].as_str().unwrap());
        let error = StatusReader::default().accept(&bytes, key_of).unwrap_err();
        assert_eq!(format!("{error:?}"), refusal["error"], "{name}");
    }
    let mut forged = sealed(&[sample(1, 3)]);
    forged[60] ^= 1;
    assert_eq!(
        contract["refusals"]["forged-tag"]["bytes"],
        hex(&forged),
        "the forged tag is a sealed status of the current layout with one body bit flipped"
    );
    assert_eq!(
        StatusReader::default().accept(&forged, key_of),
        Err(ReportError::Tag)
    );
}

#[test]
fn a_sealed_status_of_each_earlier_schema_refuses_by_schema() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    let mut writer = writer();
    let first = writer.seal(&[sample(1, 3)], SEALED, 0).unwrap();
    let next = (writer.seal(&[sample(1, 3)], SEALED + 1, PERIOD.get())).unwrap();
    let mut reader = StatusReader::default();
    reader.accept(&first, key_of).unwrap();
    let kept = format!("{reader:?}");
    // Each fixture has two zone parts and 35 rows total. `part` gives the fixed byte count per zone for that schema.
    for (found, part) in [
        (3u8, 587),
        (4, 595),
        (5, 599),
        (6, 619),
        (7, 627),
        (8, 631),
        (9, 639),
        (10, 640),
        (11, 640),
        (12, 648),
    ] {
        let fixture = &contract["refusals"][format!("schema-{found}")];
        let bytes = unhex(fixture["bytes"].as_str().unwrap());
        assert_eq!(
            (&bytes[..6], bytes.len()),
            (
                &[b'R', b'S', b'T', b'S', 0, found][..],
                48 + 2 * part + 35 * ROW_LEN + 32
            )
        );
        assert_eq!(retagged(bytes.clone()), bytes, "the fixture's tag");
        let mut later = bytes.clone();
        later[30..46].copy_from_slice(&next[30..46]);
        let later = retagged(later);
        for (refusal, why) in [(&bytes, "the sealed status"), (&later, "the next sequence")] {
            let calls = std::cell::Cell::new(0);
            let refused = reader.accept(refusal, |host| {
                calls.set(calls.get() + 1);
                key_of(host)
            });
            assert_eq!(
                (refused, calls.get()),
                (
                    Err(ReportError::Schema {
                        found: found.into()
                    }),
                    0
                ),
                "schema {found}: {why}"
            );
            assert_eq!(format!("{reader:?}"), kept, "schema {found}: {why}");
        }
    }
    let accepted = reader.accept(&next, key_of).unwrap();
    assert_eq!((accepted.sequence, accepted.sealed_at_us), (2, SEALED + 1));
}

#[test]
fn a_schema_12_reader_refuses_the_status_by_schema_and_a_schema_13_reader_reads_the_hold_alarm() {
    use crate::failover::rollout::{Reason, State};
    let mut part = sample(1, 3);
    part.events.alarms = [7, 9, 11];
    part.events.begun = [1, 2, 3];
    (part.gate_state, part.gate_reason) = (Some(State::Held), Some(Reason::Authorization));
    part.gate_hold_alarm = HoldAlarm::Raised;
    let bytes = sealed(core::slice::from_ref(&part));
    let calls = std::cell::Cell::new(0);
    let twelve = crate::failover::report::authenticated(
        &bytes,
        (b"RSTS", (12, 12), b"ebs-recon-status"),
        |_| Ok(()),
        |host| {
            calls.set(calls.get() + 1);
            key_of(host).map(|key| key.0)
        },
    );
    assert_eq!(
        (twelve.err(), calls.get()),
        (Some(ReportError::Schema { found: 13 }), 0)
    );
    let read = StatusReader::default().accept(&bytes, key_of).unwrap();
    assert_eq!(read.zones, [part]);
    let view = part_view(&read.zones[0]);
    assert_eq!(
        view["events"]["alarms"],
        json!({"foreign": 7, "fence": 9, "unserved": 11})
    );
    assert_eq!(
        view["events"]["begun"],
        json!({"foreign": 1, "fence": 2, "unserved": 3})
    );
    let held = json!({"state": "held", "reason": "authorization", "hold_alarm": "raised"});
    assert_eq!(view["gate"], held);
    let hold = 48 + PART_LEN - 1 - 4 - 4 - 8 - 8 * ALARMS.len() - 4 - 4 - 1;
    assert_eq!(
        bytes[hold - 2..=hold],
        [4, 3, 1],
        "held, authorization, raised"
    );
    let mut clear = bytes.clone();
    clear[hold] = 0;
    let read = StatusReader::default().accept(&retagged(clear), key_of);
    assert_eq!(read.unwrap().zones[0].gate_hold_alarm, HoldAlarm::Clear);
    for (state, reason, taken) in [
        (1, 2, false),
        (5, 33, false),
        (6, 0, false),
        (0, 0, false),
        (2, 0, true),
        (3, 0, true),
        (3, 9, true),
    ] {
        let mut beside = bytes.clone();
        (beside[hold - 2], beside[hold - 1]) = (state, reason);
        let read = StatusReader::default().accept(&retagged(beside), key_of);
        let raised = read.map(|status| status.zones[0].gate_hold_alarm);
        let wanted = match taken {
            true => Ok(HoldAlarm::Raised),
            false => Err(ReportError::Field),
        };
        assert_eq!(raised, wanted, "raised beside state {state}");
    }
    let mut past = bytes.clone();
    past[hold] = 2;
    let refused = StatusReader::default().accept(&retagged(past), key_of);
    assert_eq!(
        refused,
        Err(ReportError::Flag),
        "a hold alarm past its table"
    );
}

/// The field at the dotted `path` of `scope`, `None` when a key is missing.
fn at_path<'a>(scope: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(scope, |value, key| value.get(key))
}

/// Reads `bytes` through the contract's wire tables alone, with no use of the codec, and compares every field with
/// `view` by the encoding its width names: 2, 4 and 8 bytes an integer, 9 a flagged value, 17 a flag, `used` and
/// `limit`, and 1 the flags bitfield, the row count or a label of the table of the same name. The tag follows the
/// last part.
fn walk(contract: &Value, bytes: &[u8], view: &Value) -> Result<(), String> {
    let mut at = 0;
    let mut take = |width: usize| -> Result<&[u8], String> {
        let field = bytes
            .get(at..at + width)
            .ok_or("the bytes end inside a field")?;
        at += width;
        Ok(field)
    };
    let int = |field: &[u8]| field.iter().fold(0u64, |n, &b| (n << 8) | u64::from(b));
    let labels = &contract["labels"];
    let mut zones = 0;
    for entry in contract["wire"]["header"].as_array().unwrap() {
        let (name, width) = (
            entry[0].as_str().unwrap(),
            entry[1].as_u64().unwrap() as usize,
        );
        let field = take(width)?;
        let held = match name {
            "magic" => json!(String::from_utf8_lossy(field)),
            "writer.boot" => json!(hex(field)),
            _ => json!(int(field)),
        };
        let expected = match name {
            "magic" => json!("RSTS"),
            "schema" => json!(SCHEMA),
            "zones" => json!(view["zones"].as_array().map_or(0, Vec::len)),
            "zero" => json!(0),
            _ => at_path(view, name)
                .cloned()
                .ok_or(format!("no view field {name}"))?,
        };
        if name == "zones" {
            zones = int(field) as usize;
        }
        if held != expected {
            return Err(format!("header {name}: bytes {held}, view {expected}"));
        }
    }
    for zone in 0..zones {
        let part = &view["zones"][zone];
        for entry in contract["wire"]["part"].as_array().unwrap() {
            let (name, width) = (
                entry[0].as_str().unwrap(),
                entry[1].as_u64().unwrap() as usize,
            );
            let field = take(width)?;
            let expected = at_path(part, name).ok_or(format!("no view field zones.{name}"))?;
            let held = match (name, width) {
                ("flags", 1) => {
                    let names = labels["flags"].as_array().unwrap();
                    let bits = (names.iter().enumerate()).map(|(bit, flag)| {
                        (
                            flag.as_str().unwrap().to_owned(),
                            json!(field[0] & (1 << bit) != 0),
                        )
                    });
                    Value::Object(bits.collect())
                }
                ("rows", 1) => json!(int(field)),
                (_, 1) => labels[name][usize::from(field[0])].clone(),
                (_, 9) => match field[0] {
                    1 => json!(int(&field[1..])),
                    _ => Value::Null,
                },
                (_, 17) => match field[0] {
                    1 => json!({"used": int(&field[1..9]), "limit": int(&field[9..])}),
                    _ => Value::Null,
                },
                _ => json!(int(field)),
            };
            let expected = match name {
                "rows" => json!(expected.as_array().map_or(0, Vec::len)),
                _ => expected.clone(),
            };
            if held != expected {
                return Err(format!(
                    "zones[{zone}].{name}: bytes {held}, view {expected}"
                ));
            }
        }
        for (index, row) in part["rows"].as_array().unwrap().iter().enumerate() {
            for entry in contract["wire"]["row"].as_array().unwrap() {
                let (name, width) = (
                    entry[0].as_str().unwrap(),
                    entry[1].as_u64().unwrap() as usize,
                );
                let field = take(width)?;
                let held = match width {
                    1 => labels[name][usize::from(field[0])].clone(),
                    _ => json!(int(field)),
                };
                if held != row[name] {
                    return Err(format!(
                        "zones[{zone}].rows[{index}].{name}: bytes {held}, view {}",
                        row[name]
                    ));
                }
            }
        }
    }
    match bytes.len() - at {
        32 => Ok(()),
        left => Err(format!(
            "{left} bytes after the last part, where the tag's 32 belong"
        )),
    }
}

/// Each fixture's bytes, read through the contract's wire tables by name and width alone, give the fixture's
/// view field by field. Swapping two equal-width wire entries whose values differ fails the walk.
#[test]
fn each_fixture_reads_its_view_through_the_wire_tables() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    for (name, case) in contract["cases"].as_object().unwrap() {
        let bytes = unhex(case["bytes"].as_str().unwrap());
        assert_eq!(walk(&contract, &bytes, &case["view"]), Ok(()), "{name}");
    }
    let mut swapped = contract.clone();
    let part = swapped["wire"]["part"].as_array_mut().unwrap();
    let position =
        |part: &[Value], name: &str| part.iter().position(|entry| entry[0] == name).unwrap();
    let unknown = position(part, "store.outcomes.unknown");
    let unavailable = position(part, "store.outcomes.unavailable");
    part.swap(unknown, unavailable);
    let case = &contract["cases"]["two-zones"];
    let bytes = unhex(case["bytes"].as_str().unwrap());
    assert!(
        walk(&swapped, &bytes, &case["view"]).is_err(),
        "a swapped wire entry fails"
    );
}

fn retagged(mut bytes: Vec<u8>) -> Vec<u8> {
    let body = bytes.len() - 32;
    let label: &[u8] = b"ebs-recon-status";
    let tag = crate::failover::assignment::hmac(&status_key().0, &[label, &bytes[..body]]);
    bytes[body..].copy_from_slice(&tag);
    bytes
}

#[test]
fn a_status_at_sixteen_zones_of_thirty_two_rows_round_trips_within_18_kib() {
    let lsn = LSN_LIMIT + 1;
    let zones: Vec<ZonePart> = (1..=MAX_ZONES as u16)
        .map(|zone| {
            let mut part = sample(zone, MAX_ROWS);
            let at = u64::from(zone);
            let none = Members::Unavailable;
            let (attempts, generation, next) = (
                known(at, u64::from(ATTEMPTS_MAX)),
                known(100 + at, u64::from(u32::MAX) - 1),
                known(1_000 * at, lsn),
            );
            part.budgets = match zone {
                1 => Budgets {
                    attempts: none,
                    generation: none,
                    lsn: none,
                },
                2 => Budgets {
                    lsn: known(0, lsn),
                    ..part.budgets
                },
                3 => Budgets {
                    lsn: known(lsn, lsn),
                    ..part.budgets
                },
                4 => Budgets {
                    attempts,
                    generation: none,
                    lsn: none,
                },
                5 => Budgets {
                    attempts: none,
                    generation,
                    lsn: none,
                },
                6 => Budgets {
                    attempts: none,
                    generation: none,
                    lsn: next,
                },
                7 => Budgets {
                    attempts,
                    generation,
                    lsn: none,
                },
                8 => Budgets {
                    attempts,
                    generation: none,
                    lsn: next,
                },
                9 => Budgets {
                    attempts: none,
                    generation,
                    lsn: next,
                },
                _ => Budgets {
                    attempts,
                    generation,
                    lsn: next,
                },
            };
            part
        })
        .collect();
    let bytes = writer()
        .seal(&zones, SEALED, 0)
        .expect("each budget member seals known or unavailable beside either state of the others");
    assert_eq!(bytes.len(), MAX_LEN);
    assert_eq!(bytes.len(), 17_616);
    assert!(bytes.len() <= 18 * 1024, "STATUS-BOUNDED");
    let accepted = StatusReader::default().accept(&bytes, key_of).unwrap();
    assert_eq!(accepted.zones, zones);
    assert_eq!((accepted.sequence, accepted.sealed_at_us), (1, SEALED));
    let mut more = zones.clone();
    more.push(sample(17, 0));
    assert_eq!(writer().seal(&more, SEALED, 0), Err(SealError::Entries));
    let one_more = |sealed_zones: u16| {
        let small: Vec<ZonePart> = (1..=sealed_zones).map(|zone| sample(zone, 3)).collect();
        let mut bytes = sealed(&small);
        let (each, body) = (PART_LEN + 3 * ROW_LEN, bytes.len() - 32);
        let mut part = bytes[body - each..body].to_vec();
        part[..2].copy_from_slice(&(sealed_zones + 1).to_be_bytes());
        bytes.splice(body..body, part);
        bytes[46] += 1;
        assert!(bytes.len() < MAX_LEN);
        StatusReader::default()
            .accept(&retagged(bytes), key_of)
            .map(|status| status.zones.len())
    };
    assert_eq!(
        one_more(15),
        Ok(MAX_ZONES),
        "a sixteenth part under a valid tag"
    );
    assert_eq!(
        one_more(16),
        Err(ReportError::Length),
        "a seventeenth part under a valid tag"
    );
    let mut long = zones;
    long[3].rows.push(ExceptionRow {
        shard: shard(9),
        class: Class::Cold,
        standby: Standby::Past,
        age_us: 0,
    });
    assert_eq!(writer().seal(&long, SEALED, 0), Err(SealError::Entries));
}

/// Asserts that a reader whose key is the host report key of the reconciler's secret refuses `status` at its tag.
fn refuses_under_the_host_report_key(status: &[u8]) {
    let host_key = |_: Host| Some(StatusKey(ReportKey::derive(&KEY).0));
    match StatusReader::default().accept(status, host_key) {
        Ok(_) => panic!("a host report key verifies no status"),
        Err(error) => assert_eq!(error, ReportError::Tag),
    }
}

/// The planted writer seals under the host report key, as one whose key derivation had no domain of its own would.
#[test]
#[should_panic(expected = "a host report key verifies no status")]
fn negative_control_a_status_sealed_under_the_host_report_key_verifies_under_it() {
    let key = StatusKey(ReportKey::derive(&KEY).0);
    let mut planted = fixed(host(IDENTITY), BOOT, key, PERIOD);
    refuses_under_the_host_report_key(&planted.seal(&[sample(1, 3)], SEALED, 0).unwrap());
}

/// STATUS-AUTHENTICATED: a flipped bit refuses with `Magic` or `Schema` in the bytes those checks read and with
/// `Tag` in every other byte, the bytes whose decoder rules the flip breaks included, so the tag verifies before the
/// decoder reads a field.
///
/// CLOSED-LABELS and the decoder's rules: a label byte one past its table refuses as a flag, an unknown schema
/// refuses by name before any later field is read, a host report key refuses as a tag, a replay
/// refuses as a duplicate, and the writer refuses as fields a served row within its standby target, unordered or
/// repeated rows, unordered or repeated zones, a stale count without its age, an omitted count beside fewer than
/// 32 rows and more shards enrolling past the stuck bound than shards that read enrolling. Rows are ordered by
/// descending age and, within one age, ascending shard. A census longer than a cap
/// lowered below it seals and accepts.
#[test]
fn label_bytes_past_their_tables_and_unknown_schemas_refuse() {
    let bytes = sealed(&[sample(1, 3)]);
    let alarm_at =
        48 + PART_LEN - 1 - 4 - 4 - 8 - 8 * ALARMS.len() - 4 - 4 - 3 - 4 - 4 * 50 - 16 - 1;
    assert_eq!(
        usize::from(bytes[alarm_at]),
        at_code(STORE_ALARMS, StoreAlarm::Namespace)
    );
    let edited = |at: usize, code: u8| {
        let mut edited = bytes.clone();
        edited[at] = code;
        StatusReader::default().accept(&retagged(edited), key_of)
    };
    let alarms = STORE_ALARMS.len() as u8;
    assert_eq!(edited(alarm_at, alarms), Err(ReportError::Flag));
    assert!(edited(alarm_at, alarms - 1).is_ok());
    let row = 48 + PART_LEN;
    assert_eq!(edited(row + 4, CLASSES.len() as u8), Err(ReportError::Flag));
    assert_eq!(edited(row + 4, 0), Err(ReportError::Field), "a served row");
    assert_eq!(sample(1, 3).rows[1].standby, Standby::Past);
    assert!(
        edited(row + ROW_LEN + 4, 0).is_ok(),
        "a served row past its standby target"
    );
    assert_eq!(
        edited(row + 5, STANDBYS.len() as u8),
        Err(ReportError::Flag)
    );
    for found in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14] {
        let mut schema = bytes.clone();
        schema[5] = found;
        let mut oversized = schema.clone();
        oversized.resize(MAX_LEN + 1, 0);
        schema.truncate(8);
        for input in [&schema, &oversized] {
            let calls = std::cell::Cell::new(0);
            let refused = StatusReader::default().accept(input, |host| {
                calls.set(calls.get() + 1);
                key_of(host)
            });
            assert_eq!(
                (refused, calls.get()),
                (
                    Err(ReportError::Schema {
                        found: found.into()
                    }),
                    0
                ),
                "schema {found}, {} bytes",
                input.len()
            );
        }
    }
    for at in 0..bytes.len() {
        let mut flipped = bytes.clone();
        flipped[at] ^= 1;
        let expected = match at {
            0..4 => ReportError::Magic,
            4..6 => ReportError::Schema {
                found: u16::from_be_bytes([flipped[4], flipped[5]]),
            },
            _ => ReportError::Tag,
        };
        assert_eq!(
            StatusReader::default().accept(&flipped, key_of),
            Err(expected),
            "offset {at}"
        );
    }
    refuses_under_the_host_report_key(&bytes);
    let mut reader = StatusReader::default();
    reader.accept(&bytes, key_of).unwrap();
    assert_eq!(reader.accept(&bytes, key_of), Err(ReportError::Duplicate));
    let refused = |change: fn(&mut Vec<ZonePart>)| {
        let mut zones = vec![sample(1, 3), sample(2, 2)];
        change(&mut zones);
        writer().seal(&zones, SEALED, 0)
    };
    let field = Err(SealError::Field(ReportError::Field));
    assert_eq!(refused(|z| z[0].rows[0].class = Class::Served), field);
    assert!(refused(|z| z[0].rows[1].class = Class::Served).is_ok());
    assert_eq!(refused(|z| z[0].rows.swap(0, 1)), field);
    assert_eq!(refused(|z| z[0].rows[1].shard = z[0].rows[0].shard), field);
    assert_eq!(
        refused(|z| {
            let rows = &mut z[0].rows;
            (rows[0].age_us, rows[1].age_us) = (rows[1].age_us, rows[0].age_us);
        }),
        field,
        "a younger row before an older one, their shards ascending"
    );
    assert_eq!(
        refused(|z| {
            let rows = &mut z[0].rows;
            rows[1].age_us = rows[0].age_us;
            (rows[0].shard, rows[1].shard) = (rows[1].shard, rows[0].shard);
        }),
        field,
        "two rows of one age, their shards descending"
    );
    let tied = refused(|z| z[0].rows[1].age_us = z[0].rows[0].age_us);
    assert!(tied.is_ok(), "two rows of one age, their shards ascending");
    assert_eq!(refused(|z| z.swap(0, 1)), field);
    assert_eq!(refused(|z| z[1].zone = z[0].zone), field);
    assert_eq!(refused(|z| z[0].stale_serving = 0), field);
    assert_eq!(refused(|z| z[0].omitted = 1), field);
    assert!(refused(|_| {}).is_ok());
    assert_eq!(
        refused(|z| z[0].budgets.attempts = known(9, 10)),
        field,
        "an attempt budget whose limit is not ATTEMPTS_MAX"
    );
    assert_eq!(
        refused(|z| z[0].budgets.generation = known(4, 5)),
        field,
        "a generation budget whose limit is not GENERATION_MAX"
    );
    assert_eq!(
        refused(|z| z[0].budgets.lsn = known(30, LSN_LIMIT)),
        field,
        "an LSN budget of limit LSN_LIMIT"
    );
    assert_eq!(
        refused(|z| z[0].budgets.lsn = known(30, LSN_LIMIT + 2)),
        field,
        "an LSN budget of limit LSN_LIMIT + 2"
    );
    assert_eq!(
        refused(|z| z[0].budgets.lsn = known(LSN_LIMIT + 2, LSN_LIMIT + 1)),
        field,
        "an LSN budget whose next LSN passes its limit"
    );
    let spent = refused(|z| z[0].budgets.lsn = known(LSN_LIMIT + 1, LSN_LIMIT + 1));
    let accepted = StatusReader::default()
        .accept(&spent.unwrap(), key_of)
        .unwrap();
    assert_eq!(
        accepted.zones[0].budgets.lsn,
        known(LSN_LIMIT + 1, LSN_LIMIT + 1),
        "a spent sequence seals and accepts at its limit"
    );
    assert_eq!(
        accepted.zones[1].budgets.lsn,
        known(30, LSN_LIMIT + 1),
        "the second zone keeps its own LSN budget"
    );
    const NARROW_END: u64 = (1 << 32) - 1;
    const READ_END: u64 = (1 << 48) - 1;
    for (used, why) in [(NARROW_END, "at its limit"), (30, "below it")] {
        let mut zones = vec![sample(1, 3), sample(2, 2)];
        zones[1].budgets.lsn = known(used, NARROW_END);
        assert_eq!(
            writer().seal(&zones, SEALED, 0),
            field,
            "the writer seals the limit LSN_LIMIT + 1 alone: a budget of limit 2^32 - 1, {why}"
        );
    }
    let crossed = refused(|z| z[0].budgets.lsn = known(NARROW_END + 9, READ_END));
    let accepted = StatusReader::default()
        .accept(&crossed.unwrap(), key_of)
        .unwrap();
    assert_eq!(
        accepted.zones[0].budgets.lsn,
        known(NARROW_END + 9, READ_END),
        "a next LSN past 2^32 - 1 seals and accepts under the limit 2^48 - 1"
    );
    for (limit, why) in [
        (READ_END + 1, "an LSN budget of limit 2^48"),
        (READ_END - 1, "an LSN budget of limit 2^48 - 2"),
        (1 << 32, "an LSN budget of limit 2^32"),
    ] {
        let mut zones = vec![sample(1, 3), sample(2, 2)];
        zones[0].budgets.lsn = known(30, limit);
        assert_eq!(writer().seal(&zones, SEALED, 0), field, "{why}");
    }
    assert_eq!(
        refused(|z| z[0].census = known(4097, 64)),
        field,
        "a census past MAX_SLOTS"
    );
    assert_eq!(
        refused(|z| z[0].hosts.silent = known(2, 4097)),
        field,
        "a host population past MAX_HOSTS"
    );
    assert_eq!(
        refused(|z| z[0].owners_ended = 4097),
        field,
        "an ended-owner count past MAX_SLOTS"
    );
    assert!(refused(|z| z[0].owners_ended = 4096).is_ok());
    assert_eq!(
        refused(|z| z[0].moved_unserved = 4097),
        field,
        "a count of moved, unserved shards past MAX_SLOTS"
    );
    assert!(refused(|z| z[0].moved_unserved = 4096).is_ok());
    let enrolling = sample(1, 3).standby[at_code(STANDBYS, Standby::Enrolling)];
    assert_eq!(sample(1, 3).enrolling_past, enrolling);
    assert_eq!(
        refused(|z| z[0].enrolling_past += 1),
        field,
        "more shards enrolling past the stuck bound than shards that read enrolling"
    );
    assert!(refused(|z| z[0].enrolling_past -= 1).is_ok());
    assert_eq!(
        refused(|z| {
            z[0].classes[at_code(CLASSES, Class::Fresh)] = 4097;
            z[0].owners_lost_unfenced = 4097;
        }),
        field,
        "a count of lost owners at unfenced generations past MAX_SLOTS"
    );
    assert!(
        refused(|z| {
            z[0].classes = [0; CLASSES.len()];
            z[0].classes[at_code(CLASSES, Class::Fresh)] = 4096;
            z[0].owners_lost_unfenced = 4096;
        })
        .is_ok()
    );
    assert_eq!(sample(1, 3).classes.iter().sum::<u32>(), 28);
    assert_eq!(
        refused(|z| z[0].classes[at_code(CLASSES, Class::Fresh)] = 4076),
        field,
        "classes that sum to one shard more than MAX_SLOTS"
    );
    assert!(refused(|z| z[0].classes[at_code(CLASSES, Class::Fresh)] = 4075).is_ok());
    const LOST: HostEvidence = HostEvidence::Lost;
    assert_eq!(
        refused(|z| z[0].hosts.verdicts[verdict_at(LOST)] = 0),
        field,
        "a lost owner at an unfenced generation beside no host that reads lost"
    );
    assert!(refused(|z| z[0].hosts.verdicts[verdict_at(LOST)] = 1).is_ok());
    assert!(
        refused(|z| {
            z[0].hosts.verdicts[verdict_at(LOST)] = 0;
            z[0].owners_lost_unfenced = 0;
            z[0].owners_lost_unfenced_replaced = 0;
        })
        .is_ok(),
        "no lost host beside no counted shard"
    );
    let classed = |part: &ZonePart| {
        part.classes[at_code(CLASSES, Class::Fresh)]
            + part.classes[at_code(CLASSES, Class::Blocked)]
    };
    assert_eq!(classed(&sample(1, 3)), 11);
    assert_eq!(
        refused(|z| z[0].owners_lost_unfenced = 12),
        field,
        "more lost owners at unfenced generations than fresh and blocked shards together"
    );
    assert!(refused(|z| z[0].owners_lost_unfenced = 11).is_ok());
    assert_eq!(
        refused(|z| {
            z[0].classes[at_code(CLASSES, Class::Fresh)] = 0;
            z[0].classes[at_code(CLASSES, Class::Blocked)] = 0;
            z[0].owners_lost_unfenced = 1;
            z[0].owners_lost_unfenced_replaced = 0;
        }),
        field,
        "a counted shard in a part with no fresh and no blocked shard"
    );
    assert!(
        refused(|z| {
            z[0].classes[at_code(CLASSES, Class::Fresh)] = 0;
            z[0].owners_lost_unfenced = 4;
        })
        .is_ok(),
        "a blocked shard carries a count"
    );
    assert!(
        refused(|z| z[0].classes[at_code(CLASSES, Class::Blocked)] = 0).is_ok(),
        "a fresh shard carries a count"
    );
    let counted = sample(1, 3).owners_lost_unfenced;
    assert!(sample(1, 3).owners_lost_unfenced_replaced < counted);
    assert_eq!(
        refused(|z| z[0].owners_lost_unfenced_replaced = z[0].owners_lost_unfenced + 1),
        field,
        "more shards behind a replacement than shards counted"
    );
    assert!(refused(|z| z[0].owners_lost_unfenced_replaced = z[0].owners_lost_unfenced).is_ok());
    let pairs = refused(|z| z[0].attaches.pairs = known(3, 1)).expect("pairs past the cap seal");
    let accepted = StatusReader::default().accept(&pairs, key_of).unwrap();
    assert_eq!(accepted.zones[0].attaches.pairs, known(3, 1));
    let over = refused(|z| z[0].census = known(65, 64)).expect("a census past a lowered cap seals");
    let accepted = StatusReader::default().accept(&over, key_of).unwrap();
    assert_eq!(accepted.zones[0].census, known(65, 64));
}

/// The decoder accepts exactly the encodings its encoder produces: each byte edit below, retagged so the tag
/// verifies, refuses with the error its rule names, at the first field it breaks. A flag byte of 2, a clear flag with
/// a value, a gauge flag of 2 beside zero values, a clear gauge flag beside one nonzero value, silent hosts above
/// their population, a census or a host population past its bound, a budget whose limit
/// is not its maximum, a count of shards enrolling past the stuck bound above the count of shards that read
/// enrolling, a nonzero header pad, a zero sequence, a zone count past the bound, bytes after the last part,
/// a zero row shard and an omitted count beside fewer than 32 rows each refuse. Recorded pairs above the summed pair
/// cap accept.
#[test]
fn each_non_canonical_byte_refuses_with_its_rule() {
    let bytes = sealed(&[sample(1, 3)]);
    let part = 48;
    // The stale age's flag, then the census pair's flag and value, then the pairs, the flagged count of unnamed
    // volumes, the silent hosts and the budgets, each pair a flag byte, `used` and `limit`.
    let stale = part + 2 + 8 + 1 + 4 * CLASSES.len() + 4;
    let census = stale + 9 + 4 * (STANDBYS.len() - 1) + 4 * 2 + 4 * BLOCKERS;
    let pairs = census + 17 + 4 * 4;
    let unnamed = pairs + 17 + 4 * (super::part::CLOSED + RECEIPTS.len() + 4);
    let silent = unnamed + 9 + 4 * 4;
    let attempts = silent + 17 + 4;
    let generation = attempts + 17;
    let lsn = generation + 17;
    let row = part + PART_LEN;
    let late = row - 1 - 4;
    let unfenced = late - 4 - 8;
    let alarms = unfenced - 8 * ALARMS.len();
    let omitted = alarms - 15;
    let gate = alarms - 11;
    let edited = |edits: &[(usize, u8)], cut: usize| {
        let mut edited = bytes.clone();
        for &(at, byte) in edits {
            edited[at] = byte;
        }
        let body = edited.len() - 32 - cut;
        edited.drain(body..body + cut);
        StatusReader::default().accept(&retagged(edited), key_of)
    };
    type Edit<'a> = (&'a str, &'a [(usize, u8)], usize, ReportError);
    use crate::failover::rollout::{Reason, State};
    let states = State::COUNT as u8;
    let reasons = Reason::COUNT as u8;
    let code = |reason: Reason| reason.position() as u8 + 1;
    let verifying = State::Verifying.position() as u8 + 1;
    let ended = alarms - 8;
    let enrolling = alarms - 4;
    let fresh = part + 2 + 8 + 1 + 4 * at_code(CLASSES, Class::Fresh);
    let blocked = part + 2 + 8 + 1 + 4 * at_code(CLASSES, Class::Blocked);
    let lost = unnamed + 9 + 4 * verdict_at(HostEvidence::Lost);
    let cases: [Edit<'_>; 43] = [
        ("a flag byte of 2", &[(stale, 2)], 0, ReportError::Flag),
        (
            "classes that sum to one shard more than the census bound",
            &[(fresh + 2, 0x0F), (fresh + 3, 0xEC)],
            0,
            ReportError::Field,
        ),
        (
            "a lost owner at an unfenced generation beside no host that reads lost",
            &[(lost + 3, 0)],
            0,
            ReportError::Field,
        ),
        (
            "a count of lost owners at unfenced generations past the census bound",
            &[
                (fresh + 2, 0x10),
                (fresh + 3, 0x01),
                (unfenced + 2, 0x10),
                (unfenced + 3, 0x01),
            ],
            0,
            ReportError::Field,
        ),
        (
            "one more lost owner at an unfenced generation than fresh and blocked shards together",
            &[(unfenced + 3, 12)],
            0,
            ReportError::Field,
        ),
        (
            "a lost owner at an unfenced generation in a part with no fresh and no blocked shard",
            &[(fresh + 3, 0), (blocked + 3, 0)],
            0,
            ReportError::Field,
        ),
        (
            "one more shard behind a replacement than lost owners at unfenced generations",
            &[(unfenced + 7, 6)],
            0,
            ReportError::Field,
        ),
        (
            "one more late survey in a row than the part's tick",
            &[(late + 3, 78)],
            0,
            ReportError::Field,
        ),
        (
            "one more shard enrolling past the stuck bound than shards that read enrolling",
            &[(enrolling + 3, 12)],
            0,
            ReportError::Field,
        ),
        (
            "an ended-owner count past the census bound",
            &[(ended + 2, 0x10), (ended + 3, 0x01)],
            0,
            ReportError::Field,
        ),
        (
            "a gate state past its table",
            &[(gate, states + 1)],
            0,
            ReportError::Flag,
        ),
        (
            "a gate reason past its table",
            &[(gate + 1, reasons + 1)],
            0,
            ReportError::Flag,
        ),
        (
            "the gate reason host-move, a command's decision",
            &[(gate + 1, code(Reason::HostMove))],
            0,
            ReportError::Field,
        ),
        (
            "the gate reason owns, a command's decision",
            &[(gate + 1, code(Reason::Owns))],
            0,
            ReportError::Field,
        ),
        (
            "the gate reason overtaken, a command's decision",
            &[(gate + 1, code(Reason::Overtaken))],
            0,
            ReportError::Field,
        ),
        (
            "the gate reason inventory beside halted",
            &[(gate + 1, code(Reason::Inventory))],
            0,
            ReportError::Field,
        ),
        (
            "the gate reason operator-hold beside halted",
            &[(gate + 1, code(Reason::OperatorHold))],
            0,
            ReportError::Field,
        ),
        (
            "the gate reason operator-hold beside verifying",
            &[(gate, verifying), (gate + 1, code(Reason::OperatorHold))],
            0,
            ReportError::Field,
        ),
        (
            "the gate reason own-build beside halted",
            &[(gate + 1, code(Reason::OwnBuild))],
            0,
            ReportError::Field,
        ),
        (
            "the gate reason own-build beside verifying",
            &[(gate, verifying), (gate + 1, code(Reason::OwnBuild))],
            0,
            ReportError::Field,
        ),
        (
            "a gate reason without a gate state",
            &[(gate, 0)],
            0,
            ReportError::Field,
        ),
        (
            "an unnamed-volumes flag byte of 2",
            &[(unnamed, 2)],
            0,
            ReportError::Flag,
        ),
        (
            "a clear unnamed-volumes flag with a value",
            &[(unnamed, 0)],
            0,
            ReportError::Flag,
        ),
        (
            "a clear census flag with a value",
            &[(census, 0)],
            0,
            ReportError::Flag,
        ),
        (
            "a census flag byte of 2 beside a zero length and cap",
            &[(census, 2), (census + 8, 0), (census + 16, 0)],
            0,
            ReportError::Flag,
        ),
        (
            "a clear pairs flag beside a count and a zero cap",
            &[(pairs, 0), (pairs + 16, 0)],
            0,
            ReportError::Flag,
        ),
        (
            "silent hosts above their population",
            &[(silent + 8, 0xFF)],
            0,
            ReportError::Field,
        ),
        (
            "a census past the census bound",
            &[(census + 7, 0x10), (census + 8, 0x01)],
            0,
            ReportError::Field,
        ),
        (
            "a host population past the directory bound",
            &[(silent + 15, 0x10), (silent + 16, 0x01)],
            0,
            ReportError::Field,
        ),
        (
            "an attempt budget below its maximum",
            &[(attempts + 16, 0xFD)],
            0,
            ReportError::Field,
        ),
        (
            "a generation budget below its maximum",
            &[(generation + 16, 0xFD)],
            0,
            ReportError::Field,
        ),
        (
            "an LSN budget of limit LSN_LIMIT",
            &[(lsn + 16, 0xFE)],
            0,
            ReportError::Field,
        ),
        (
            "an LSN budget of limit 2^32 - 1 + 2^40",
            &[(lsn + 11, 0x01), (lsn + 12, 0x00)],
            0,
            ReportError::Field,
        ),
        (
            "an LSN budget of limit 2^40 - 1",
            &[(lsn + 11, 0x00)],
            0,
            ReportError::Field,
        ),
        (
            "an LSN budget of limit 2^49 - 1",
            &[(lsn + 10, 0x01)],
            0,
            ReportError::Field,
        ),
        (
            "an LSN budget whose next LSN, 2^48 + 30, passes its limit",
            &[(lsn + 2, 0x01)],
            0,
            ReportError::Field,
        ),
        (
            "an LSN budget whose next LSN, 2^32 + 30, passes the limit 2^32 - 1",
            &[(lsn + 11, 0x00), (lsn + 12, 0x00), (lsn + 4, 0x01)],
            0,
            ReportError::Field,
        ),
        ("a nonzero header pad", &[(47, 1)], 0, ReportError::Flag),
        ("a zero sequence", &[(37, 0)], 0, ReportError::Field),
        (
            "a zone count past the bound",
            &[(46, 17)],
            0,
            ReportError::Length,
        ),
        (
            "a zero row shard",
            &[(row, 0), (row + 1, 0), (row + 2, 0), (row + 3, 0)],
            0,
            ReportError::Field,
        ),
        (
            "an omitted count beside three rows",
            &[(omitted + 3, 1)],
            0,
            ReportError::Field,
        ),
        ("a row cut short", &[], 1, ReportError::Length),
    ];
    assert_eq!(bytes[37], 1, "the sequence's low byte");
    assert_eq!(
        (bytes[census], bytes[census + 8], bytes[census + 16]),
        (1, 40, 64),
        "the census gauge's flag and the low bytes of its length and cap"
    );
    assert_eq!(
        (bytes[pairs], bytes[pairs + 8], bytes[pairs + 16]),
        (1, 9, 64),
        "the pair gauge's flag and the low bytes of its count and cap"
    );
    assert_eq!(
        (
            bytes[lsn],
            &bytes[lsn + 1..lsn + 9],
            &bytes[lsn + 9..lsn + 17]
        ),
        (
            1,
            &30u64.to_be_bytes()[..],
            &(LSN_LIMIT + 1).to_be_bytes()[..]
        ),
        "the LSN budget's flag, next LSN and limit"
    );
    for (name, edits, cut, error) in cases {
        assert_eq!(edited(edits, cut), Err(error), "{name}");
    }
    let mut longer = bytes.clone();
    let body = longer.len() - 32;
    longer.insert(body, 0);
    assert_eq!(
        StatusReader::default().accept(&retagged(longer), key_of),
        Err(ReportError::Length),
        "bytes after the last part"
    );
    assert!(edited(&[], 0).is_ok());
    let narrow = edited(&[(lsn + 11, 0x00), (lsn + 12, 0x00)], 0)
        .expect("an LSN budget of limit 2^32 - 1 accepts");
    assert_eq!(narrow.zones[0].budgets.lsn, known(30, (1 << 32) - 1));
    let crossed = edited(&[(lsn + 4, 0x01)], 0)
        .expect("a next LSN of 2^32 + 30 under the limit 2^48 - 1 accepts");
    assert_eq!(
        crossed.zones[0].budgets.lsn,
        known((1 << 32) + 30, (1 << 48) - 1)
    );
    let low: Vec<(usize, u8)> = (3..9).map(|at| (lsn + at, 0xFF)).collect();
    let spent = edited(&low, 0).expect("an LSN budget at the limit 2^48 - 1 accepts");
    let end = (1 << 48) - 1;
    assert_eq!(spent.zones[0].budgets.lsn, known(end, end));
    assert_eq!(
        edited(&[(lsn + 2, 0x01), (lsn + 8, 0x00)], 0),
        Err(ReportError::Field),
        "a next LSN of 2^48 under the limit 2^48 - 1"
    );
    let over = edited(&[(pairs + 8, 0xFF)], 0).expect("pairs above the summed pair cap accept");
    assert_eq!(over.zones[0].attaches.pairs, known(0xFF, 64));
    assert_eq!(
        bytes[ended..ended + 4],
        29u32.to_be_bytes(),
        "the ended-owner count"
    );
    let most = edited(&[(ended + 2, 0x10), (ended + 3, 0x00)], 0)
        .expect("an ended-owner count at the census bound accepts");
    assert_eq!(most.zones[0].owners_ended, 4096);
    assert_eq!(
        bytes[enrolling..enrolling + 4],
        11u32.to_be_bytes(),
        "the count of shards enrolling past the stuck bound"
    );
    assert_eq!(
        bytes[stale + 9 + 4..stale + 9 + 8],
        11u32.to_be_bytes(),
        "the count of shards that read enrolling"
    );
    let fewer = edited(&[(enrolling + 3, 10)], 0).expect(
        "fewer shards enrolling past the stuck bound than shards that read enrolling accept",
    );
    assert_eq!(fewer.zones[0].enrolling_past, 10);
    assert_eq!(
        (
            &bytes[unfenced..unfenced + 4],
            &bytes[unfenced + 4..unfenced + 8]
        ),
        (&5u32.to_be_bytes()[..], &2u32.to_be_bytes()[..]),
        "the count of lost owners at unfenced generations, then those behind a replacement"
    );
    assert_eq!(
        bytes[late..late + 4],
        13u32.to_be_bytes(),
        "the late surveys"
    );
    let every_tick = edited(&[(late + 3, 77)], 0).expect("a late survey on each tick accepts");
    assert_eq!(
        (every_tick.zones[0].surveys_late, every_tick.zones[0].tick),
        (77, 77)
    );
    let all =
        edited(&[(unfenced + 7, 5)], 0).expect("every counted shard behind a replacement accepts");
    assert_eq!(all.zones[0].owners_lost_unfenced_replaced, 5);
    let others = CLASSES.iter().filter(|class| **class != Class::Fresh);
    let mut bound: Vec<(usize, u8)> = others
        .map(|class| (part + 2 + 8 + 1 + 4 * at_code(CLASSES, *class) + 3, 0))
        .collect();
    bound.extend([(fresh + 2, 0x10), (fresh + 3, 0x00)]);
    bound.extend([(unfenced + 2, 0x10), (unfenced + 3, 0x00)]);
    let most = edited(&bound, 0).expect("a count at the census bound accepts");
    assert_eq!(most.zones[0].owners_lost_unfenced, 4096);
    assert_eq!(
        bytes[fresh..fresh + 4],
        7u32.to_be_bytes(),
        "the fresh class"
    );
    let classes = sample(1, 3).classes.iter().sum::<u32>();
    assert_eq!(classes, 28, "the sample's shards");
    let full = edited(&[(fresh + 2, 0x0F), (fresh + 3, 0xEB)], 0)
        .expect("classes that sum to the census bound accept");
    assert_eq!(full.zones[0].classes.iter().sum::<u32>(), 4096);
    assert_eq!(
        bytes[lost..lost + 4],
        20u32.to_be_bytes(),
        "the lost verdicts"
    );
    let one = edited(&[(lost + 3, 1)], 0).expect("one lost host carries the count");
    assert_eq!(one.zones[0].owners_lost_unfenced, 5);
    let none = edited(&[(lost + 3, 0), (unfenced + 3, 0), (unfenced + 7, 0)], 0)
        .expect("no lost host beside no counted shard accepts");
    assert_eq!(none.zones[0].owners_lost_unfenced, 0);
    let every =
        edited(&[(unfenced + 3, 11)], 0).expect("a count of every fresh and blocked shard accepts");
    assert_eq!(every.zones[0].owners_lost_unfenced, 11);
    let held = edited(&[(fresh + 3, 0), (unfenced + 3, 4)], 0)
        .expect("a count of every blocked shard accepts beside no fresh shard");
    assert_eq!(held.zones[0].owners_lost_unfenced, 4);
}

/// WRITER-SEQUENCE: a seal the decoder refuses advances nothing. The writer's next status carries sequence 1, the
/// stamp of its own seal and no pacing delay, and the status after it is early by the period. An early seal of too
/// many zones refuses as early, and the same zones at the due time refuse as entries.
#[test]
fn a_refused_seal_leaves_the_writer_s_sequence_stamp_and_pacing() {
    let mut writer = writer();
    let mut unordered = sample(1, 3);
    unordered.rows.swap(0, 1);
    assert_eq!(
        writer.seal(&[unordered], SEALED + 5, 0),
        Err(SealError::Field(ReportError::Field))
    );
    let first = writer
        .seal(&[sample(1, 3)], SEALED, 0)
        .expect("the refused seal set no due time");
    let accepted = StatusReader::default().accept(&first, key_of).unwrap();
    assert_eq!((accepted.sequence, accepted.sealed_at_us), (1, SEALED));
    assert_eq!(
        writer.seal(&[sample(1, 3)], SEALED, PERIOD.get() - 1),
        Err(SealError::Early)
    );
    let seventeen: Vec<ZonePart> = (1..=MAX_ZONES as u16 + 1)
        .map(|zone| sample(zone, 0))
        .collect();
    assert_eq!(
        writer.seal(&seventeen, SEALED, PERIOD.get() - 1),
        Err(SealError::Early),
        "an early seal of too many zones refuses as early"
    );
    assert_eq!(
        writer.seal(&seventeen, SEALED, PERIOD.get()),
        Err(SealError::Entries)
    );
    let second = writer.seal(&[sample(1, 3)], SEALED, PERIOD.get()).unwrap();
    let mut reader = StatusReader::default();
    reader.accept(&first, key_of).unwrap();
    assert_eq!(reader.accept(&second, key_of).unwrap().sequence, 2);
}

/// The writers' `Debug` text names the envelope and holds no key: the status writer's and the report writer's each
/// open with the type and its envelope's fields and end as a struct with a field left out.
#[test]
fn a_writer_s_debug_text_shows_its_envelope_and_no_key() {
    let status = format!("{:?}", writer());
    let report_writer = crate::failover::report::Writer::new(host(IDENTITY), &KEY, PERIOD).unwrap();
    let report = format!("{report_writer:?}");
    for (text, name) in [(status, "StatusWriter"), (report, "Writer")] {
        let open = format!("{name} {{ envelope: Envelope {{ id: WriterId {{ host: ");
        assert!(text.starts_with(&open), "{text}");
        assert!(
            text.contains("next: 1, next_due: 0, sealed_at_us: 0"),
            "{text}"
        );
        assert!(text.ends_with("}, .. }"), "{text}");
        assert!(!text.contains("key"), "{text}");
    }
}

/// Each flag of the contract's table travels in its own bit: a part with only flag `k` set seals a flags byte of
/// `1 << k` at the part's third byte past the zone and tick.
#[test]
fn each_flag_seals_its_own_wire_bit() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    let names = contract["labels"]["flags"].as_array().unwrap();
    assert_eq!(names.len(), 8);
    for (k, name) in names.iter().enumerate() {
        let mut part = sample(1, 0);
        part.flags = Flags::default();
        let flags = &mut part.flags;
        let bit = match name.as_str().unwrap() {
            "reports" => &mut flags.reports,
            "instances" => &mut flags.instances,
            "volumes" => &mut flags.volumes,
            "store" => &mut flags.store,
            "warm-up" => &mut flags.warm_up,
            "zone-host" => &mut flags.zone_host,
            "operator" => &mut flags.operator,
            "cap-below" => &mut flags.cap_below,
            other => panic!("flag {other} has no field"),
        };
        *bit = true;
        let bytes = sealed(&[part]);
        assert_eq!(bytes[48 + 2 + 8], 1 << k, "{name}");
    }
}

/// Each gauge bound is inclusive: a census and its cap at 4096 and a silent-host population of 4096 seal and accept,
/// and a census cap of 4097 refuses at seal and, retagged, at accept.
#[test]
fn each_gauge_bound_is_inclusive() {
    let mut part = sample(1, 0);
    part.census = known(4096, 4096);
    part.hosts.silent = known(4096, 4096);
    let bytes = sealed(std::slice::from_ref(&part));
    let accepted = StatusReader::default().accept(&bytes, key_of).unwrap();
    assert_eq!(
        (accepted.zones[0].census, accepted.zones[0].hosts.silent),
        (part.census, part.hosts.silent)
    );
    part.census = known(40, 4097);
    assert_eq!(
        writer().seal(std::slice::from_ref(&part), SEALED, 0),
        Err(SealError::Field(ReportError::Field))
    );
    let mut edited = sealed(&[sample(1, 0)]);
    let census = 48
        + 2
        + 8
        + 1
        + 4 * CLASSES.len()
        + 4
        + 9
        + 4 * (STANDBYS.len() - 1)
        + 4 * 2
        + 4 * BLOCKERS;
    edited[census + 15] = 0x10;
    edited[census + 16] = 0x01;
    assert_eq!(
        StatusReader::default()
            .accept(&retagged(edited), key_of)
            .unwrap_err(),
        ReportError::Field
    );
}

/// Asserts that a reader refuses `bytes` for its length and looks up no key.
fn refuses_its_length_ahead_of_the_key(bytes: &[u8]) {
    let no_key =
        |_: Host| -> Option<StatusKey> { panic!("the length check runs before the key lookup") };
    assert_eq!(
        StatusReader::default().accept(bytes, no_key),
        Err(ReportError::Length),
        "{} bytes",
        bytes.len()
    );
}

/// The planted input is as long as the bound, as an input one byte past it is under a bound one byte longer: its length
/// passes and the reader looks up the key.
#[test]
#[should_panic(expected = "the length check runs before the key lookup")]
fn negative_control_a_status_at_the_length_bound_reaches_the_key_lookup() {
    let mut bytes = sealed(&[]);
    bytes.resize(MAX_LEN, 0);
    refuses_its_length_ahead_of_the_key(&bytes);
}

/// A status shorter than its header and tag, or longer than [`MAX_LEN`], refuses as a length before the reader looks
/// up a key: each prefix of a sealed empty status from 6 bytes up to one byte short, and an input one byte past the
/// bound with a valid writer header.
#[test]
fn a_status_outside_its_length_bounds_refuses_before_the_key() {
    let bytes = sealed(&[]);
    assert_eq!(bytes.len(), 80, "an empty status is its header and tag");
    for len in 6..bytes.len() {
        refuses_its_length_ahead_of_the_key(&bytes[..len]);
    }
    let mut long = bytes.clone();
    long.resize(MAX_LEN + 1, 0);
    refuses_its_length_ahead_of_the_key(&long);
    assert!(StatusReader::default().accept(&bytes, key_of).is_ok());
}

#[test]
fn the_gate_state_seals_only_beside_a_reason_it_can_carry() {
    use crate::failover::rollout::{Reason as R, State};
    let seal = |state, reason| {
        let mut part = sample(1, 0);
        part.gate_state = state;
        part.gate_reason = reason;
        writer().seal(std::slice::from_ref(&part), SEALED, 0)
    };
    let waits = [R::Busy, R::HostCap, R::HandoffCap, R::Spacing, R::Canary];
    let holds = [
        R::Rebuilding,
        R::Authorization,
        R::Busy,
        R::NoStandby,
        R::Enrolling,
        R::StandbyInFlight,
        R::Headroom,
        R::Placement,
        R::OwnerInFlight,
        R::OwnerNotServing,
        R::Roll,
        R::Stale,
        R::Store,
        R::ControlPlane,
        R::Hosts,
        R::Resumed,
        R::Moved,
        R::Inventory,
        R::Digest,
        R::Incompatible,
        R::Receipts,
        R::OperatorHold,
        R::HostUnhealthy,
        R::OwnBuild,
    ];
    let halts = [
        R::Digest,
        R::Incompatible,
        R::RestartRefused,
        R::Takeover,
        R::Withdrawal,
        R::LoadDamage,
        R::StoreRegression,
        R::ReplacementHeld,
        R::ProgressUnverified,
        R::ResumedTwice,
        R::Halted,
        R::OwnerEnded,
        R::HitsLost,
    ];
    let beside = |state, reasons: &[R]| -> Vec<(Option<State>, Option<R>)> {
        let pairs = reasons.iter().map(|&reason| (Some(state), Some(reason)));
        pairs.collect()
    };
    let mut published = vec![
        (Some(State::Idle), Some(R::NoWave)),
        (Some(State::Admitting), None),
        (Some(State::Verifying), None),
        (Some(State::Done), None),
        (Some(State::Done), Some(R::HitsUnread)),
    ];
    published.extend(beside(State::Verifying, &waits));
    published.extend(beside(State::Held, &holds));
    published.extend(beside(State::Halted, &halts));
    assert_eq!(published.len(), 47, "the pairs a gate tick publishes");
    let states = std::iter::once(None).chain(State::ALL.map(Some));
    let mut sealed = 0;
    for state in states {
        for reason in std::iter::once(None).chain(R::ALL.map(Some)) {
            let pair = (state, reason);
            let read = seal(state, reason).map(|bytes| {
                let accepted = StatusReader::default().accept(&bytes, key_of);
                accepted.map(|status| (status.zones[0].gate_state, status.zones[0].gate_reason))
            });
            if published.contains(&pair) || pair == (None, None) {
                assert_eq!(read, Ok(Ok(pair)), "{pair:?}");
                sealed += 1;
            } else {
                let refused = Err(SealError::Field(ReportError::Field));
                assert_eq!(read, refused, "{pair:?}");
            }
        }
    }
    assert_eq!(sealed, 48, "the 47 pairs and the closed phase");
}

const TABLES: (u16, &str) = (
    13,
    "b4912232b3942335c757ecb5f63fddcad7482172f20bcb4667970fc84a3a1612",
);

#[test]
fn the_status_s_label_tables_and_wire_table_change_only_with_its_schema() {
    use crate::failover::report::tests::tables_digest;
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    assert!(contract["label_first_code"].is_null());
    let digest = tables_digest(&contract);
    assert_eq!(
        (SCHEMA, digest.as_str()),
        TABLES,
        "a label table or a wire row of the status changed: the schema's number moves with it, and this pin moves \
         with the schema"
    );
}
