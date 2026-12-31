//! [`view`] renders a `ZonePart` as a JSON object under the field names and labels of the reconciler status
//! contract, `failover/report/status_contract.json` in `kestrike`.
//!
//! A field the contract names `zones.<path>` stands at `<path>` of the view. Each count table holds one member per
//! label. Each label uses its variant's kebab-case name. [`stamp`] renders the stamp of a sealed status under the
//! five names the contract holds outside `zones.`. [`Field`] takes a name of either kind and gives the member it
//! names.

use std::fmt::Debug;

use kestrike::failover::loss::Health;
use kestrike::failover::report::Members;
use kestrike::failover::report::status::{
    ALARMS, ATTACHES, Budgets, CLASSES, CREATES, DECISIONS, ENROLLMENTS, RECEIPTS, RECLAIMS,
    REFUSED, RESERVATIONS, STANDBYS, STEP_ERRORS, Stamp, ZonePart, closed_at, health_at, need_at,
    verdict_at,
};
use kestrike::failover::standbys::{Closed, Need, Zone};
use kestrike::failover::zone_loop::evidence::HostEvidence;
use kestrike::failover::zone_loop::status::Blocker;
use serde_json::{Map, Value, json};

/// The names of the store outcome counts, in the order `StoreState::outcomes` holds them.
const OUTCOMES: [&str; 4] = ["unknown", "unavailable", "refused", "log"];

/// A fieldless variant's label: `CensusFull` reads `census-full`.
pub(crate) fn kebab(value: impl Debug) -> String {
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

/// A known gauge reads `used` and `limit`, and an unavailable gauge reads `null`.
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

/// Callers must supply `counts` in `table` order.
///
/// # Panics
///
/// `labelled` panics when `table` and `counts` differ in length, because `zip` would drop trailing labels or counts.
fn labelled<T: Debug + Copy>(table: &[T], counts: &[u32]) -> Value {
    assert_eq!(
        table.len(),
        counts.len(),
        "a count array holds one count for each label of its table"
    );
    counted(
        table
            .iter()
            .map(|&label| kebab(label))
            .zip(counts.iter().copied()),
    )
}

/// An absent deploy gate reads state `absent` and reason `none`.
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
            "lsn": members(part.budgets.lsn),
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
            "alarms": labelled(ALARMS, &events.alarms),
            "begun": labelled(ALARMS, &events.begun),
        },
        "omitted": part.omitted,
        "gate": {
            "state": part.gate_state.map_or_else(|| "absent".to_owned(), kebab),
            "reason": part.gate_reason.map_or_else(|| "none".to_owned(), kebab),
            "hold_alarm": kebab(part.gate_hold_alarm),
        },
        "owners_ended": part.owners_ended,
        "enrolling_past": part.enrolling_past,
        "owners_lost_unfenced": part.owners_lost_unfenced,
        "owners_lost_unfenced_replaced": part.owners_lost_unfenced_replaced,
        "moved_unserved": part.moved_unserved,
        "surveys_late": part.surveys_late,
        "rows": rows,
    })
}

/// The members of a stamp under the names the contract holds outside `zones.`: `sealed_at_us`, `sequence` and
/// `writer`, the object of `boot`, the nonce in hexadecimal digits, and `host`.
fn stamped(host: u64, boot: &[u8; 16], sequence: u64, sealed_at_us: u64) -> Value {
    json!({
        "sealed_at_us": sealed_at_us,
        "sequence": sequence,
        "writer": { "boot": crate::status::hex(boot), "host": host },
    })
}

/// The view of `stamp`, the stamp of a sealed status, under the contract's names for its members.
pub fn stamp(stamp: &Stamp) -> Value {
    let writer = &stamp.writer;
    stamped(
        writer.host.get(),
        &writer.boot,
        stamp.sequence,
        stamp.sealed_at_us,
    )
}

/// One member of a sealed status under the name the contract and the runbooks write for it: `zones.` and the
/// path of a member of a zone part's view, its names joined by `.`, or one of the five names of the stamp.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field(Vec<String>);

impl Field {
    /// The field `name` names, or `None` for a name of no member. The members of a part are those of [`view`]
    /// over `ZonePart::blank` with each gauge known, so `used` and `limit` below a gauge are names. Each name can
    /// be selected on the view of any part, and not every part's view holds a member at it: a gauge that reads
    /// `null` holds no `used`, and [`Field::of`] gives `null` for a member below it. A blank part has no row,
    /// and a name leads through objects alone, so no name stands below `zones.rows`. `zones` alone names no
    /// member: it is the whole part. The members of the stamp are those of [`stamp`].
    pub fn named(name: &str) -> Option<Self> {
        let path: Vec<String> = name.split('.').map(str::to_owned).collect();
        let (shape, members) = match path.split_first()? {
            (first, members) if first == "zones" => {
                let known = Members::Known { used: 0, limit: 0 };
                let mut part = ZonePart::blank(Zone(0));
                part.census = known;
                part.attaches.pairs = known;
                part.hosts.silent = known;
                part.budgets = Budgets {
                    attempts: known,
                    generation: known,
                    lsn: known,
                };
                (view(&part), members)
            }
            _ => (stamped(0, &[0; 16], 0, 0), &path[..]),
        };
        if members.is_empty() {
            return None;
        }
        members
            .iter()
            .try_fold(&shape, |at, member| at.as_object()?.get(member))?;
        Some(Self(path))
    }

    /// The member this field names of a status: of `part`, the view of its zone part, for a name under `zones.`,
    /// and of `stamp`, the view of its stamp, for every other. A member below a gauge that reads `null` reads
    /// `null`.
    pub fn of<'a>(&self, stamp: &'a Value, part: &'a Value) -> &'a Value {
        let (root, members) = match self.0.split_first() {
            Some((first, members)) if first == "zones" => (part, members),
            _ => (stamp, &self.0[..]),
        };
        members.iter().fold(root, |at, member| match at {
            Value::Null => at,
            _ => &at[member.as_str()],
        })
    }
}

#[cfg(test)]
#[path = "part_tests.rs"]
mod tests;
