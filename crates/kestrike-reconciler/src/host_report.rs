//! [`view`] renders a `HostReport` as a JSON object in the form of the cases of the host report contract,
//! `failover/report/contract.json` in `kestrike`: the header, the host part, one object for each entry and one for
//! each second owner.
//!
//! A field the contract names `<path>` stands at `<path>` of the view, and one it names `entries.<path>` at
//! `<path>` of each entry. Each label is its variant's kebab-case name, the label the contract's table lists at
//! the variant's place; an exit status with a reason joins the two. An unavailable gauge or member count reads
//! `"unavailable"`, where the zone part's view reads `null`, and an absent value reads `null`. A view holds no
//! key: a report carries none.

use kestrike::failover::report::{
    ExitStatus, Gauge, HostReport, Members, Restart, Resume, VolumeEntry,
};
use kestrike::failover::retire::Stale;
use serde_json::{Map, Value, json};

use crate::part::kebab;
use crate::status::hex;

fn gauge(gauge: Gauge) -> Value {
    match gauge {
        Gauge::Unavailable => json!("unavailable"),
        Gauge::Known { used, limit } => json!({ "used": used, "limit": limit.get() }),
    }
}

fn members(members: Members) -> Value {
    match members {
        Members::Unavailable => json!("unavailable"),
        Members::Known { used, limit } => json!({ "used": used, "limit": limit }),
    }
}

/// The label of an exit status. The match names every status and reason, so a new one compiles only with a
/// label.
fn exit_label(status: ExitStatus) -> &'static str {
    match status {
        ExitStatus::Received => "received",
        ExitStatus::Draining => "draining",
        ExitStatus::Withdrawn => "withdrawn",
        ExitStatus::Waiting => "waiting",
        ExitStatus::Exited => "exited",
        ExitStatus::Resumed(Resume::Deadline) => "resumed-deadline",
        ExitStatus::Resumed(Resume::Cut) => "resumed-cut",
        ExitStatus::Resumed(Resume::Standby) => "resumed-standby",
        ExitStatus::Resumed(Resume::Store) => "resumed-store",
        ExitStatus::Resumed(Resume::Target) => "resumed-target",
        ExitStatus::Restarting(Restart::Deadline) => "restarting-deadline",
        ExitStatus::Restarting(Restart::Refused(Stale::Target)) => "restarting-refused-target",
        ExitStatus::Restarting(Restart::Refused(Stale::Volume)) => "restarting-refused-volume",
        ExitStatus::Restarting(Restart::Planned) => "restarting-planned",
        ExitStatus::Restarting(Restart::TransferRefused) => "restarting-transfer-refused",
        ExitStatus::Restarting(Restart::TransferUnknown) => "restarting-transfer-unknown",
        ExitStatus::Overtaken => "overtaken",
    }
}

/// The members of `parts`, each a JSON object, in one object.
fn joined(parts: impl IntoIterator<Item = Value>) -> Value {
    let members = parts.into_iter().flat_map(|part| match part {
        Value::Object(members) => members,
        _ => unreachable!("each part of a view is written here as an object"),
    });
    Value::Object(members.collect::<Map<_, _>>())
}

/// The fields of an entry that state its authority: who holds the volume, in which tenure, and what the owner
/// last read.
fn authority(e: &VolumeEntry) -> Value {
    json!({
        "volume": e.volume.as_str(),
        "shard": e.shard.get(),
        "role": e.role.map(kebab),
        "tenure": e.tenure.map(|(g, a)| json!({ "g": g.get(), "a": a.get() })),
        "volume_state": e.volume_state.map(kebab),
        "serving": e.serving.map(kebab),
        "withheld": e.withheld,
        "quarantine": e.quarantine,
        "flip": e.flip,
        "spent": e.spent,
        "withdrawal": e.withdrawal.map(kebab),
        "refusal": e.refusal.map(kebab),
        "enumeration": kebab(e.enumeration),
        "watermark": kebab(e.watermark),
        "report_age_us": e.report_age_us,
        "own_records": e.own_records,
        "checkpoint": e.checkpoint.map(|named| json!({
            "slot": named.slot,
            "session": named.session,
            "capture": named.capture,
            "units": named.units,
        })),
        "checkpoint_age_us": e.checkpoint_age_us,
        "captures": {
            "refused": e.captures.refused,
            "abandoned": e.captures.abandoned,
            "side_list": e.captures.side_list,
        },
        "exit": e.exit.map(|exit| json!({
            "operation": hex(&exit.operation.bytes()),
            "status": exit_label(exit.status),
        })),
        "ended_exit": e.ended_exit.map(|ended| json!({
            "operation": hex(&ended.exit.operation.bytes()),
            "status": exit_label(ended.exit.status),
            "tenure": { "g": ended.tenure.0.get(), "a": ended.tenure.1.get() },
            "withdrawal": ended.withdrawal.map(kebab),
        })),
        "witness": e.witness,
        "pressure": {
            "frontier": gauge(e.pressure.frontier),
            "ancestry": gauge(e.pressure.ancestry),
            "quarantine": gauge(e.pressure.quarantine),
            "full": gauge(e.pressure.full),
        },
    })
}

/// The fields of an entry that state its recovery: the labels of its last attempt, its phase and its times.
fn recovery(e: &VolumeEntry) -> Value {
    let (r, t) = (e.recovery, e.times);
    json!({
        "registrants": e.registrants.map(kebab),
        "hold": e.hold.map(kebab),
        "readiness": e.readiness.map(kebab),
        "metadata": e.metadata.map(kebab),
        "load_refusal": e.load_refusal.map(kebab),
        "load_cause": e.load_cause.map(kebab),
        "clock_class": e.clock_class.map(kebab),
        "recovery": {
            "kind": r.kind.map(kebab),
            "outcome": r.outcome.map(kebab),
            "check": r.check.map(kebab),
            "next": r.next.map(kebab),
            "store": r.store.map(kebab),
            "attempts": r.attempts,
            "age_us": r.age_us,
        },
        "phase": e.phase.map(kebab),
        "ended": e.ended.map(kebab),
        "named": e.named,
        "roll_due": e.roll_due,
        "roll_active": e.roll_active,
        "publication_due": e.publication_due,
        "times": {
            "loaded_us": t.loaded_us,
            "live_us": t.live_us,
            "first_hit_us": t.first_hit_us,
            "retained_us": t.retained_us,
            "fill_us": t.fill_us,
        },
        "connect_us": e.connect_us,
    })
}

/// The fields of an entry that count: its retention, its backlog, its recovery I/O, its store outcomes, its
/// refused uploads and its volume's holdings.
fn counts(e: &VolumeEntry) -> Value {
    let retention = e.retention.map(|kept| {
        json!({
            "first_damage": kept.first_damage.map(kebab),
            "installed": kept.installed,
            "omitted": kept.omitted,
            "expired": kept.expired,
            "held_units": kept.held_units,
            "failed_units": kept.failed_units,
            "unread_units": kept.unread_units,
            "disputed_units": kept.disputed_units,
            "disputed_blocks": kept.disputed_blocks,
            "suffix_damage": kept.suffix_damage,
            "suffix_tails": kept.suffix_tails,
            "suffix_dropped": kept.suffix_dropped,
            "suffix_unread": kept.suffix_unread,
            "suffix_wide": kept.suffix_wide,
            "slot_superseded": kept.slot_superseded,
            "slot_withheld": kept.slot_withheld,
        })
    });
    let (store, puts, gets) = (e.store, e.put_refusals, e.get_refusals);
    json!({
        "retention": retention,
        "suffix": { "blocks": gauge(e.suffix.blocks), "flush_lag_us": e.suffix.flush_lag_us },
        "recovery_io": { "peak": gauge(e.recovery_io.peak), "saturated": e.recovery_io.saturated },
        "attaches": gauge(e.attaches),
        "store": {
            "unknown": store.unknown,
            "unavailable": store.unavailable,
            "refused": store.refused,
            "log": store.log,
        },
        "coverage": {
            "saturated": gauge(e.coverage.saturated),
            "largest": gauge(e.coverage.largest),
        },
        "invalidations": gauge(e.invalidations),
        "read_defects": e.read_defects,
        "served": e.served,
        "absent_pairs": e.absent_pairs,
        "missed": e.missed,
        "evicted": e.evicted,
        "reports_late": e.reports_late,
        "read_errors": e.read_errors,
        "write_errors": e.write_errors,
        "read_failed": e.read_failed,
        "write_failed": e.write_failed,
        "holds_refused": e.holds_refused,
        "put_refusals": {
            "journal": puts.journal,
            "class": puts.class,
            "slots": puts.slots,
            "runs": puts.runs,
            "retired": puts.retired,
            "client": puts.client,
            "other": puts.other,
        },
        "fills_waiting": e.fills_waiting,
        "store_silent": e.store_silent,
        "holdings": {
            "members": e.holdings.members,
            "free_slots": e.holdings.free_slots,
            "free_units": gauge(e.holdings.free_units),
            "slots_floor": e.holdings.slots_floor,
        },
        "exceeded": e.exceeded.map(|over| json!({
            "volume_iops_us": over.volume_iops_us,
            "volume_throughput_us": over.volume_throughput_us,
            "instance_iops_us": over.instance_iops_us,
            "instance_throughput_us": over.instance_throughput_us,
        })),
        "grown_bytes": e.grown_bytes,
        "unanswered": e.unanswered,
        "get_refusals": {
            "busy": gets.busy,
            "peer": gets.peer,
            "table": gets.table,
            "reads": gets.reads,
            "deadline": gets.deadline,
            "followers": gets.followers,
        },
    })
}

/// The view of `report`: its header, its host part and, under `entries`, each entry in the report's order.
pub fn view(report: &HostReport) -> Value {
    let (host, writer) = (&report.host, report.writer);
    let (headroom, detector) = (host.headroom, host.detector);
    let reading = |e: &VolumeEntry| joined([authority(e), recovery(e), counts(e)]);
    let entries = report.entries.iter().map(reading);
    let second_owners = report.second_owners.iter().map(|second| {
        json!({
            "entry": second.entry,
            "ranges": second.ranges,
            "index": second.index,
            "reading": reading(&second.reading),
        })
    });
    let mut view = json!({
        "schema": report.schema,
        "writer": { "host": writer.host.get(), "boot": hex(&writer.boot) },
        "sequence": report.sequence,
        "sealed_at_us": report.sealed_at_us,
        "build": {
            "era": host.build.era,
            "digest": host.build.digest.map(|digest| hex(&digest)),
        },
        "headroom": {
            "ram": gauge(headroom.ram),
            "cpu_load": gauge(headroom.cpu_load),
            "iops": gauge(headroom.iops),
            "bandwidth": gauge(headroom.bandwidth),
            "attachments": gauge(headroom.attachments),
            "workers": gauge(headroom.workers),
            "recovery": gauge(headroom.recovery),
        },
        "health": host.health.map(kebab),
        "detector": {
            "peers": members(detector.peers),
            "self_suspect_us": detector.self_suspect_us,
            "nominations": detector.nominations,
            "clock": detector.clock.map(kebab),
        },
        "producer": { "missing": members(host.producer_missing) },
        "recovery_io": gauge(host.recovery_io),
        "instance": host.instance.map(|instance| instance.as_str().to_owned()),
        "entries_refused": host.entries_refused,
        "other_version_frames": host.other_version_frames,
        "other_version_statuses": host.other_version_statuses,
        "unstarted_owners": host.unstarted_owners,
        "entries": entries.collect::<Vec<_>>(),
        "second_owners": second_owners.collect::<Vec<_>>(),
    });
    if report.schema >= 17 {
        view["detector"]["declared"] = gauge(detector.declared);
    }
    view
}

#[cfg(test)]
#[path = "host_report_tests.rs"]
mod tests;
