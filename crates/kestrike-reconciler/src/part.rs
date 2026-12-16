//! The view maps a tick's `ZonePart` to a JSON object using the field names and labels of the reconciler status
//! contract, `failover/report/status_contract.json` in `kestrike`.
//!
//! The view exposes each contract field `zones.<path>` at `<path>`. Each count table has one member per label, and
//! a label is its variant's name in kebab case. The alarm catalog names each status signal by its contract path,
//! so a signal `zones.<path>` reads at `<path>` of the view.

use std::fmt::Debug;

use kestrike::failover::loss::Health;
use kestrike::failover::report::Members;
use kestrike::failover::report::status::{
    ATTACHES, CLASSES, CREATES, DECISIONS, ENROLLMENTS, RECEIPTS, RECLAIMS, REFUSED, RESERVATIONS,
    STANDBYS, STEP_ERRORS, ZonePart, closed_at, health_at, need_at, verdict_at,
};
use kestrike::failover::standbys::{Closed, Need};
use kestrike::failover::zone_loop::evidence::HostEvidence;
use kestrike::failover::zone_loop::status::Blocker;
use serde_json::{Map, Value, json};

/// The names of the store outcome counts, in the order `StoreState::outcomes` holds them.
const OUTCOMES: [&str; 4] = ["unknown", "unavailable", "refused", "log"];

/// A fieldless variant's contract label: `CensusFull` reads `census-full`.
fn kebab(value: impl Debug) -> String {
    let name = format!("{value:?}");
    let mut label = String::with_capacity(name.len() + 4);
    for (at, letter) in name.char_indices() {
        if letter.is_ascii_uppercase() && at > 0 {
            label.push('-');
        }
        label.push(letter.to_ascii_lowercase());
    }
    label
}

/// An unavailable gauge reads `null`.
fn members(members: Members) -> Value {
    match members {
        Members::Unavailable => Value::Null,
        Members::Known { used, limit } => json!({ "used": used, "limit": limit }),
    }
}

fn counted(pairs: impl IntoIterator<Item = (String, u32)>) -> Value {
    Value::Object(
        pairs
            .into_iter()
            .map(|(name, count)| (name, json!(count)))
            .collect::<Map<_, _>>(),
    )
}

/// Callers supply `counts` in the code order of `table`.
fn labelled<T: Debug + Copy>(table: &[T], counts: &[u32]) -> Value {
    debug_assert_eq!(table.len(), counts.len());
    counted(
        table
            .iter()
            .map(|&label| kebab(label))
            .zip(counts.iter().copied()),
    )
}

/// An absent gate has state `absent` and reason `none`.
pub fn view(part: &ZonePart) -> Value {
    let flags = part.flags;
    let events = &part.events;
    let healths = [
        ("available", Some(Health::Available)),
        ("impaired", Some(Health::Impaired)),
        ("lost", Some(Health::Lost)),
        ("unknown", None),
    ];
    let verdicts = [
        HostEvidence::Live,
        HostEvidence::Lost,
        HostEvidence::Conflict,
        HostEvidence::Unknown,
    ];
    let closed = [
        Closed::LiveCap,
        Closed::EntryCap,
        Closed::PairCap,
        Closed::OwnEntry,
        Closed::KeyTaken,
    ];
    let rows: Vec<Value> = (part.rows.iter())
        .map(|row| {
            json!({
                "shard": row.shard.get(),
                "class": kebab(row.class),
                "standby": kebab(row.standby),
                "age_us": row.age_us,
            })
        })
        .collect();
    json!({
        "zone": part.zone.0,
        "tick": part.tick,
        "flags": {
            "reports": flags.reports,
            "instances": flags.instances,
            "volumes": flags.volumes,
            "store": flags.store,
            "warm-up": flags.warm_up,
            "zone-host": flags.zone_host,
            "operator": flags.operator,
            "cap-below": flags.cap_below,
        },
        "classes": labelled(CLASSES, &part.classes),
        "stale_serving": part.stale_serving,
        "stale_oldest_us": part.stale_oldest_us,
        "standby": labelled(&STANDBYS[..part.standby.len()], &part.standby),
        "needs": counted(
            [Need::Standby, Need::Fresh].map(|need| (kebab(need), part.needs[need_at(need)])),
        ),
        "blockers": counted(
            Blocker::ALL.map(|blocker| (kebab(blocker), part.blockers[blocker.position()])),
        ),
        "census": members(part.census),
        "attaches": {
            "live": part.attaches.live,
            "ended_paired": part.attaches.ended_paired,
            "ended_unpaired": part.attaches.ended_unpaired,
            "gone": part.attaches.gone,
            "pairs": members(part.attaches.pairs),
            "closed": counted(
                closed.map(|bound| (kebab(bound), part.attaches.closed[closed_at(bound)])),
            ),
        },
        "receipts": labelled(RECEIPTS, &part.receipts),
        "volumes": counted(
            healths.map(|(name, health)| (name.to_owned(), part.volumes[health_at(health)])),
        ),
        "unnamed_volumes": part.unnamed_volumes,
        "hosts": {
            "verdicts": counted(
                verdicts.map(|verdict| (kebab(verdict), part.hosts.verdicts[verdict_at(verdict)])),
            ),
            "silent": members(part.hosts.silent),
            "self_suspect": part.hosts.self_suspect,
        },
        "budgets": {
            "attempts": members(part.budgets.attempts),
            "generation": members(part.budgets.generation),
        },
        "store": {
            "alarm": kebab(part.store.alarm),
            "outcomes": counted(
                OUTCOMES.iter().map(|name| (*name).to_owned()).zip(part.store.outcomes),
            ),
        },
        "events": {
            "refused": labelled(REFUSED, &events.refused),
            "reservations": labelled(RESERVATIONS, &events.reservations),
            "enrollments": labelled(ENROLLMENTS, &events.enrollments),
            "decisions": labelled(DECISIONS, &events.decisions),
            "errors": labelled(STEP_ERRORS, &events.errors),
            "creates": labelled(CREATES, &events.creates),
            "attaches": labelled(ATTACHES, &events.attaches),
            "reclaims": labelled(RECLAIMS, &events.reclaims),
        },
        "omitted": part.omitted,
        "gate": {
            "state": part.gate_state.map_or_else(|| "absent".to_owned(), kebab),
            "reason": part.gate_reason.map_or_else(|| "none".to_owned(), kebab),
        },
        "owners_ended": part.owners_ended,
        "enrolling_past": part.enrolling_past,
        "rows": rows,
    })
}

#[cfg(test)]
#[path = "part_tests.rs"]
mod tests;
