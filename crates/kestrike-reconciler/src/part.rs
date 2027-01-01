//! [`view`] renders a `ZonePart` as a JSON object under the field names and labels of the reconciler status
//! contract, `failover/report/status_contract.json` in `kestrike`.
//!
//! A field the contract names `zones.<path>` stands at `<path>` of the view. Each count table holds one member per
//! label. Each label uses its variant's kebab-case name. [`Field`] takes such a name and gives the member it
//! names.

use std::fmt::Debug;

use kestrike::failover::loss::Health;
use kestrike::failover::report::Members;
use kestrike::failover::report::status::{
    ALARMS, ATTACHES, Budgets, CLASSES, CREATES, DECISIONS, ENROLLMENTS, RECEIPTS, RECLAIMS,
    REFUSED, RESERVATIONS, STANDBYS, STEP_ERRORS, ZonePart, closed_at, health_at, need_at,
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
        "blocked_oldest_us": part.blocked_oldest_us,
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

/// One member of a zone part's view under the name the contract and the runbooks write for it: `zones.` and the
/// member's path, its names joined by `.`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field(Vec<String>);

impl Field {
    /// The field `name` names, or `None` for a name of no member. The members are those of [`view`] over
    /// `ZonePart::blank` with each gauge known, so `used` and `limit` below a gauge are names. Each name can be
    /// selected on the view of any part, and not every part's view holds a member at it: a gauge that reads
    /// `null` holds no `used`, and [`Field::of`] gives `null` for a member below it. A blank part has no row,
    /// and a name leads through objects alone, so no name stands below `zones.rows`.
    pub fn named(name: &str) -> Option<Self> {
        let path: Vec<String> = (name.strip_prefix("zones.")?.split('.'))
            .map(str::to_owned)
            .collect();
        let known = Members::Known { used: 0, limit: 0 };
        let mut shape = ZonePart::blank(Zone(0));
        shape.census = known;
        shape.attaches.pairs = known;
        shape.hosts.silent = known;
        shape.budgets = Budgets {
            attempts: known,
            generation: known,
            lsn: known,
        };
        let shape = view(&shape);
        path.iter()
            .try_fold(&shape, |at, member| at.as_object()?.get(member))?;
        Some(Self(path))
    }

    /// The member this field names in `view`, the view of a part. A member below a gauge that reads `null`
    /// reads `null`.
    pub fn of<'a>(&self, view: &'a Value) -> &'a Value {
        self.0.iter().fold(view, |at, member| match at {
            Value::Null => at,
            _ => &at[member.as_str()],
        })
    }
}

#[cfg(test)]
#[path = "part_tests.rs"]
mod tests;
