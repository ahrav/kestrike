use std::cell::Cell;
use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::*;
use crate::clients_closed_tests::{REACHED, reached, reached_outside, reaching};
use crate::failover::assignment::{self, AssignmentError};
use crate::failover::evidence::{NotSole, Pair};
use crate::failover::records::{Ancestry, EventKind, RecordedPair, Suffix};
use crate::failover::serving::{Denial, ReportTrigger};
use crate::failover::sim::host;
use crate::net::owner_tenure_tests::{observe, serve_at, shard_at, token, volume_record};
use crate::net::put_tests::{Scene, scene};
use crate::storage::device::Operation;
use crate::storage::store::{Key as StoreKey, sim::Shared};
use crate::storage::store_tests::{OWNER, SPARE};

const KEY: [u8; 32] = [0xA5; 32];
const BOOT: [u8; 16] = [0x5A; 16];
const PERIOD: NonZeroU64 = NonZeroU64::new(1_000).unwrap();
/// The fixtures' seal time in wall-clock microseconds since the Unix epoch.
const SEALED: u64 = 1_750_000_000_000_000;
const WRITER_HOST: u64 = 0x0102_0304_0506_0708;
const STATED: &str = "i-0123456789abcdef0";
const CONTRACT: &str = include_str!("contract.json");
const FLIPS: [&str; 6] = [
    "report",
    "force-detach",
    "attachment",
    "modification",
    "restart-check",
    "exhausted",
];

fn volume(name: &str) -> VolumeId {
    VolumeId::new(name).unwrap()
}

/// `used` of `limit` as a `Gauge::Known` built from its fields alone, so an expected gauge stated with it holds the
/// stated counts whatever `Gauge::known` returns for the pair. Panics when `limit` is 0.
pub(crate) fn known(used: u64, limit: u64) -> Gauge {
    Gauge::Known {
        used,
        limit: NonZeroU64::new(limit).unwrap(),
    }
}

pub(crate) fn unavailable_headroom() -> Headroom {
    Headroom {
        ram: Gauge::Unavailable,
        cpu_load: Gauge::Unavailable,
        iops: Gauge::Unavailable,
        bandwidth: Gauge::Unavailable,
        attachments: Gauge::Unavailable,
        workers: Gauge::Unavailable,
        recovery: Gauge::Unavailable,
    }
}

fn unavailable_pressure() -> Pressure {
    Pressure {
        frontier: Gauge::Unavailable,
        ancestry: Gauge::Unavailable,
        quarantine: Gauge::Unavailable,
        full: Gauge::Unavailable,
    }
}

fn operation(byte: u8) -> ExitOperation {
    ExitOperation::new([byte; 16]).unwrap()
}

pub(crate) fn bare(name: &str, role: RecordedRole) -> VolumeEntry {
    VolumeEntry {
        volume: volume(name),
        shard: Shard::new(7).unwrap(),
        role: Some(role),
        tenure: None,
        volume_state: None,
        serving: None,
        withheld: false,
        quarantine: false,
        flip: false,
        spent: false,
        withdrawal: None,
        refusal: None,
        enumeration: Enumeration::Unavailable,
        watermark: Watermark::Unavailable,
        report_age_us: None,
        own_records: None,
        checkpoint: None,
        checkpoint_age_us: None,
        captures: Captures {
            refused: None,
            abandoned: None,
            side_list: false,
        },
        exit: None,
        ended_exit: None,
        witness: None,
        pressure: unavailable_pressure(),
        registrants: None,
        hold: None,
        readiness: None,
        metadata: None,
        load_refusal: None,
        load_cause: None,
        clock_class: None,
        recovery: Recovery::UNAVAILABLE,
        phase: None,
        ended: None,
        named: None,
        roll_due: None,
        roll_active: None,
        publication_due: None,
        times: RecoveryTimes::UNAVAILABLE,
        retention: None,
        suffix: Backlog::UNAVAILABLE,
        recovery_io: RecoveryIo::UNAVAILABLE,
        attaches: Gauge::Unavailable,
        store: StoreOutcomes::UNAVAILABLE,
        coverage: Coverage::UNAVAILABLE,
        invalidations: Gauge::Unavailable,
        read_defects: None,
        served: None,
        absent_pairs: None,
        missed: None,
        evicted: None,
        reports_late: None,
        read_errors: None,
        write_errors: None,
        read_failed: None,
        write_failed: None,
        holds_refused: None,
        holdings: crate::failover::report::Holdings::UNAVAILABLE,
        connect_us: None,
        put_refusals: PutRefusals::UNAVAILABLE,
        fills_waiting: None,
        store_silent: None,
        exceeded: None,
        grown_bytes: None,
        unanswered: None,
        get_refusals: GetRefusals::UNAVAILABLE,
    }
}

/// A host part with the given build and headroom whose health, detector, producer and recovery I/O fields read
/// unavailable.
pub(crate) fn unobserved(build: BuildIdentity, headroom: Headroom) -> HostState {
    HostState {
        build,
        headroom,
        health: None,
        detector: Detector::UNAVAILABLE,
        producer_missing: Members::Unavailable,
        recovery_io: Gauge::Unavailable,
        instance: None,
        entries_refused: None,
        other_version_frames: None,
        other_version_statuses: None,
        unstarted_owners: None,
    }
}

fn owner_serving() -> (HostState, Vec<VolumeEntry>) {
    let host = HostState {
        build: BuildIdentity {
            era: records::ERA,
            digest: Some([0x3C; 32]),
        },
        headroom: Headroom {
            ram: known(6 << 30, 16 << 30),
            cpu_load: known(150, 800),
            iops: known(12_000, 64_000),
            bandwidth: known(400 << 20, 1 << 30),
            attachments: known(3, 128),
            workers: known(2, 8),
            recovery: known(1, 2),
        },
        health: Some(Health::Unhealthy),
        detector: Detector {
            peers: Members::Known { used: 1, limit: 12 },
            self_suspect_us: Some(0),
            nominations: Some(2),
            clock: Some(ClockTrust::Untrusted),
        },
        producer_missing: Members::Known { used: 0, limit: 1 },
        recovery_io: known(1 << 20, 128 << 20),
        instance: InstanceId::new(STATED),
        entries_refused: Some(1),
        other_version_frames: Some(7),
        other_version_statuses: Some(4),
        unstarted_owners: Some(2),
    };
    let entry = VolumeEntry {
        tenure: Some((
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(4).unwrap(),
        )),
        volume_state: Some(VolumeState::Active),
        serving: Some(serving::State::Serving),
        withheld: false,
        quarantine: false,
        flip: false,
        withdrawal: None,
        refusal: Some(Refusal::ReportTimeout),
        enumeration: Enumeration::Matches,
        watermark: Watermark::Clear,
        report_age_us: Some(1_500),
        own_records: Some(1),
        checkpoint: Some(NamedCheckpoint {
            slot: 1,
            session: (3 << 32) | 4,
            capture: 9,
            units: 40,
        }),
        checkpoint_age_us: Some(600_000_000),
        captures: Captures {
            refused: Some(2),
            abandoned: Some(1),
            side_list: false,
        },
        exit: Some(Exit {
            operation: operation(0x77),
            status: ExitStatus::Received,
        }),
        ended_exit: Some(EndedExit {
            exit: Exit {
                operation: operation(0x55),
                status: ExitStatus::Restarting(Restart::Planned),
            },
            tenure: (
                ShardGeneration::new(3).unwrap(),
                ActivatedEpoch::new(2).unwrap(),
            ),
            withdrawal: Some(Withdrawal::Planned),
        }),
        witness: Some(true),
        pressure: Pressure {
            frontier: known(10, 64),
            ancestry: known(2, 4),
            quarantine: known(1, 32),
            full: known(1, 3),
        },
        registrants: Some(Registrants::Recorded),
        hold: Some(Hold::Clear),
        readiness: Some(Readiness::Live),
        metadata: Some(Metadata::Open),
        load_refusal: None,
        load_cause: None,
        recovery: Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Completed),
            attempts: Some(3),
            age_us: Some(900_000_000),
            ..Recovery::UNAVAILABLE
        },
        phase: Some(Phase::Serving),
        ended: Some(Ended::Rerun),
        named: Some(false),
        roll_due: Some(true),
        roll_active: Some(false),
        publication_due: Some(true),
        times: RecoveryTimes {
            loaded_us: Some(40_000),
            live_us: Some(90_000),
            first_hit_us: Some(95_000),
            retained_us: Some(90_000),
            fill_us: Some(120_000),
        },
        retention: Some(Retention {
            first_damage: Some(Damage::Chunk),
            installed: Some(37),
            omitted: Some(2),
            expired: Some(1),
            held_units: 40,
            failed_units: 1,
            unread_units: 0,
            disputed_units: Some(0),
            disputed_blocks: Some(0),
            suffix_damage: 0,
            suffix_tails: 4,
            suffix_dropped: 3,
            suffix_unread: 0,
            suffix_wide: Some(5),
            slot_superseded: 4,
            slot_withheld: 0,
        }),
        suffix: Backlog {
            blocks: known(2, 8),
            flush_lag_us: Some(750),
        },
        recovery_io: RecoveryIo {
            peak: known(1 << 20, 4 << 20),
            saturated: Some(1),
        },
        attaches: known(2, 3),
        store: StoreOutcomes {
            unknown: Some(1),
            unavailable: Some(4),
            refused: Some(3),
            log: Some(2),
        },
        coverage: Coverage {
            saturated: known(1, 16),
            largest: known(3_000, 4_096),
        },
        invalidations: known(5, 64),
        read_defects: Some(1),
        served: Some(12_345),
        absent_pairs: Some(6),
        missed: Some(77),
        evicted: Some(9),
        reports_late: Some(2),
        read_errors: Some(3),
        write_errors: Some(1),
        read_failed: Some(3),
        write_failed: Some(1),
        holds_refused: Some(2),
        holdings: Holdings {
            members: Some(1_200),
            free_slots: Some(88),
            free_units: known(5_000, 262_144),
            slots_floor: Some(false),
        },
        connect_us: Some(118_000),
        put_refusals: PutRefusals {
            journal: Some(21),
            class: Some(22),
            slots: Some(23),
            runs: Some(24),
            retired: Some(25),
            client: Some(26),
            other: Some(27),
        },
        fills_waiting: Some(28),
        store_silent: Some(29),
        exceeded: Some(Exceeded {
            volume_iops_us: 31_000,
            volume_throughput_us: 32_000,
            instance_iops_us: 33_000,
            instance_throughput_us: 34_000,
        }),
        grown_bytes: Some(1 << 40),
        unanswered: Some(35),
        get_refusals: GetRefusals {
            busy: Some(36),
            peer: Some(37),
            table: Some(38),
            reads: Some(39),
            deadline: Some(40),
            followers: Some(41),
        },
        ..bare("vol-0a", RecordedRole::Owner)
    };
    (host, vec![entry])
}

/// The fixture models the owner's reservation state during a record-basis tenure.
fn record_basis(entry: VolumeEntry) -> VolumeEntry {
    VolumeEntry {
        report_age_us: None,
        own_records: None,
        registrants: None,
        hold: Some(Hold::Clear),
        refusal: Some(Refusal::Admission),
        ..entry
    }
}

fn standby_unavailable() -> (HostState, Vec<VolumeEntry>) {
    let build = BuildIdentity {
        era: records::ERA,
        digest: None,
    };
    let host = unobserved(build, unavailable_headroom());
    let entry = VolumeEntry {
        enumeration: Enumeration::Matches,
        named: Some(false),
        ..bare("vol-0b", RecordedRole::Standby)
    };
    (host, vec![entry])
}

pub(crate) fn replacement_restarting() -> (HostState, Vec<VolumeEntry>) {
    let (host, _) = standby_unavailable();
    let entry = VolumeEntry {
        serving: Some(serving::State::Withdrawn),
        withdrawal: Some(Withdrawal::Flipped),
        enumeration: Enumeration::Duplicate,
        watermark: Watermark::Regression,
        exit: Some(Exit {
            operation: operation(0x42),
            status: ExitStatus::Restarting(Restart::Refused(Stale::Volume)),
        }),
        recovery: Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Unheld),
            next: Some(RecoveryNext::Hold),
            attempts: Some(1),
            age_us: Some(10),
            ..Recovery::UNAVAILABLE
        },
        phase: Some(Phase::Parked),
        ended: Some(Ended::Retire),
        named: Some(false),
        ..bare("vol-1c", RecordedRole::Replacement)
    };
    (host, vec![entry])
}

type Case = (&'static str, u64, (HostState, Vec<VolumeEntry>));

fn cases() -> [Case; 3] {
    [
        ("owner-serving", 5, owner_serving()),
        ("standby-unavailable", 1, standby_unavailable()),
        ("replacement-restarting", 9, replacement_restarting()),
    ]
}

/// A writer under the report key of `KEY` whose next report carries `next`.
fn fixed(host: Host, boot: [u8; 16], next: u64) -> Writer {
    let mut envelope = Envelope::new(WriterId { host, boot }, PERIOD);
    envelope.next = next;
    Writer {
        key: ReportKey::derive(&KEY),
        envelope,
        carried: Vec::new(),
    }
}

/// A writer of `host` under the report key of `host_key`, with the boot nonce `boot`.
pub(crate) fn writer_for(
    host: Host,
    host_key: &[u8; 32],
    boot: [u8; 16],
    period_us: core::num::NonZeroU64,
) -> Writer {
    Writer {
        key: ReportKey::derive(host_key),
        envelope: Envelope::new(WriterId { host, boot }, period_us),
        carried: Vec::new(),
    }
}

fn writer(next: u64) -> Writer {
    fixed(host(WRITER_HOST), BOOT, next)
}

pub(crate) fn carried(host: Host, entries: &[VolumeEntry]) -> Vec<Carried> {
    let mut writer = writer_for(host, &KEY, BOOT, PERIOD);
    let state = owner_serving().0;
    writer.seal(&state, entries, SEALED, 0).expect("a report");
    writer.carried().to_vec()
}

fn sealed(next: u64, host: &HostState, entries: &[VolumeEntry]) -> Vec<u8> {
    writer(next).seal(host, entries, SEALED, 0).unwrap()
}

fn key_of(_: Host) -> Option<ReportKey> {
    Some(ReportKey::derive(&KEY))
}

/// The boots `reader` keeps for `host`, in their slots.
fn boots(reader: &Reader, host: Host) -> &[KeptBoot] {
    reader.seen.get(&host).map_or(&[], Vec::as_slice)
}

fn retagged(bytes: Vec<u8>) -> Vec<u8> {
    tagged(bytes, &KEY)
}

fn tagged(mut bytes: Vec<u8>, host_key: &[u8; 32]) -> Vec<u8> {
    let body = bytes.len() - TAG_LEN;
    let tag = hmac(&ReportKey::derive(host_key).0, &[DOMAIN, &bytes[..body]]);
    bytes[body..].copy_from_slice(&tag);
    bytes
}

/// The sealed report `bytes` with its clock label one code above [`CLOCK_TRUST`], tagged under `host_key`: the
/// report of a build whose table of that label is one entry longer than the reader's.
pub(crate) fn mislabelled(mut bytes: Vec<u8>, host_key: &[u8; 32]) -> Vec<u8> {
    bytes[CLOCK_AT] = u8::try_from(CLOCK_TRUST.len()).unwrap() + 1;
    tagged(bytes, host_key)
}

/// The body `writer` encodes for `host` and `entries` at its next sequence, sealed at `sealed_at_us`.
fn body(writer: &Writer, host: &HostState, entries: &[VolumeEntry], sealed_at_us: u64) -> Vec<u8> {
    let slot = Slot {
        sequence: writer.envelope.next,
        sealed_at_us,
        next_due: 0,
    };
    writer.encode(host, entries, &[], slot)
}

/// The body `report` encodes to.
fn encoded(report: &HostReport) -> Vec<u8> {
    let writer = fixed(report.writer.host, report.writer.boot, report.sequence);
    body(&writer, &report.host, &report.entries, report.sealed_at_us)
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn role_label(role: RecordedRole) -> &'static str {
    match role {
        RecordedRole::Owner => "owner",
        RecordedRole::Standby => "standby",
        RecordedRole::Replacement => "replacement",
        RecordedRole::Unrecorded => "unrecorded",
    }
}

fn volume_state_label(state: VolumeState) -> &'static str {
    match state {
        VolumeState::Provisioning => "provisioning",
        VolumeState::Fresh => "fresh",
        VolumeState::Active => "active",
        VolumeState::Retired => "retired",
        VolumeState::Deleted => "deleted",
    }
}

fn serving_label(state: serving::State) -> &'static str {
    match state {
        serving::State::PreBoundary => "pre-boundary",
        serving::State::Recovering => "recovering",
        serving::State::Serving => "serving",
        serving::State::Withdrawn => "withdrawn",
        serving::State::Closed => "closed",
    }
}

fn withdrawal_label(cause: Withdrawal) -> &'static str {
    match cause {
        Withdrawal::Report => "report",
        Withdrawal::RecordedHolder => "recorded-holder",
        Withdrawal::Unheld => "unheld",
        Withdrawal::Conflict => "conflict",
        Withdrawal::PreemptAborted => "preempt-aborted",
        Withdrawal::ForceDetach => "force-detach",
        Withdrawal::Attachment => "attachment",
        Withdrawal::Modification => "modification",
        Withdrawal::RestartCheck => "restart-check",
        Withdrawal::ActivationRecord => "activation-record",
        Withdrawal::Exhausted => "exhausted",
        Withdrawal::Planned => "planned",
        Withdrawal::Flipped => "flipped",
        Withdrawal::NewerFence => "newer-fence",
        Withdrawal::LaterTenure => "later-tenure",
        Withdrawal::Regression => "regression",
        Withdrawal::Unverified => "unverified",
        Withdrawal::HolderVolume => "holder-volume",
        Withdrawal::Suspend => "suspend",
    }
}

fn refusal_label(cause: Refusal) -> &'static str {
    match cause {
        Refusal::Admission => "admission",
        Refusal::ReportMalformed => "report-malformed",
        Refusal::ReportTimeout => "report-timeout",
        Refusal::ForeignLower => "foreign-lower",
        Refusal::ForeignEqual => "foreign-equal",
        Refusal::ForeignHigher => "foreign-higher",
        Refusal::Conflict => "conflict",
        Refusal::PreemptAborted => "preempt-aborted",
        Refusal::OwnHostId => "own-host-id",
        Refusal::Clock => "clock",
        Refusal::Boundary => "boundary",
    }
}

fn enumeration_label(result: Enumeration) -> &'static str {
    match result {
        Enumeration::Unavailable => "unavailable",
        Enumeration::Matches => "matches",
        Enumeration::Missing => "missing",
        Enumeration::Foreign => "foreign",
        Enumeration::Duplicate => "duplicate",
        Enumeration::Unlisted => "unlisted",
    }
}

fn watermark_label(alarm: Watermark) -> &'static str {
    match alarm {
        Watermark::Unavailable => "unavailable",
        Watermark::Clear => "clear",
        Watermark::Regression => "regression",
        Watermark::Log => "log",
        Watermark::Checkpoint => "checkpoint",
        Watermark::Namespace => "namespace",
    }
}

pub(crate) fn exit_label(status: ExitStatus) -> &'static str {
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
        ExitStatus::Restarting(Restart::Deadline) => "restarting-deadline",
        ExitStatus::Restarting(Restart::Refused(Stale::Target)) => "restarting-refused-target",
        ExitStatus::Restarting(Restart::Refused(Stale::Volume)) => "restarting-refused-volume",
        ExitStatus::Restarting(Restart::Planned) => "restarting-planned",
        ExitStatus::Restarting(Restart::TransferRefused) => "restarting-transfer-refused",
        ExitStatus::Restarting(Restart::TransferUnknown) => "restarting-transfer-unknown",
        ExitStatus::Overtaken => "overtaken",
        ExitStatus::Resumed(Resume::Target) => "resumed-target",
    }
}

/// The report and status contracts use each fieldless variant's kebab-case name as its label.
pub(crate) fn kebab(value: impl core::fmt::Debug) -> String {
    let name = format!("{value:?}");
    let mut label = String::new();
    for (at, c) in name.char_indices() {
        if c.is_ascii_uppercase() && at > 0 {
            label.push('-');
        }
        label.push(c.to_ascii_lowercase());
    }
    label
}

fn members(members: Members) -> Value {
    match members {
        Members::Unavailable => json!("unavailable"),
        Members::Known { used, limit } => json!({ "used": used, "limit": limit }),
    }
}

fn gauge(gauge: Gauge) -> Value {
    match gauge {
        Gauge::Unavailable => json!("unavailable"),
        Gauge::Known { used, limit } => json!({ "used": used, "limit": limit.get() }),
    }
}

fn entry_view(e: &VolumeEntry) -> Value {
    let authority = json!({
        "volume": e.volume.as_str(),
        "shard": e.shard.get(),
        "role": e.role.map(role_label),
        "tenure": e.tenure.map(|(g, a)| json!({ "g": g.get(), "a": a.get() })),
        "volume_state": e.volume_state.map(volume_state_label),
        "serving": e.serving.map(serving_label),
        "withheld": e.withheld,
        "quarantine": e.quarantine,
        "flip": e.flip,
        "spent": e.spent,
        "withdrawal": e.withdrawal.map(withdrawal_label),
        "refusal": e.refusal.map(refusal_label),
        "enumeration": enumeration_label(e.enumeration),
        "watermark": watermark_label(e.watermark),
        "report_age_us": e.report_age_us,
        "own_records": e.own_records,
        "checkpoint": e.checkpoint.map(|ck| json!({
            "slot": ck.slot, "session": ck.session, "capture": ck.capture, "units": ck.units,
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
            "withdrawal": ended.withdrawal.map(withdrawal_label),
        })),
        "witness": e.witness,
        "pressure": {
            "frontier": gauge(e.pressure.frontier),
            "ancestry": gauge(e.pressure.ancestry),
            "quarantine": gauge(e.pressure.quarantine),
            "full": gauge(e.pressure.full),
        },
    });
    let r = e.recovery;
    let t = e.times;
    let recovery = json!({
        "registrants": e.registrants.map(kebab),
        "hold": e.hold.map(kebab),
        "readiness": e.readiness.map(kebab),
        "metadata": e.metadata.map(kebab),
        "load_refusal": e.load_refusal.map(kebab),
        "load_cause": e.load_cause.map(kebab),
        "clock_class": e.clock_class.map(kebab),
        "recovery": {
            "kind": r.kind.map(kebab), "outcome": r.outcome.map(kebab), "check": r.check.map(kebab),
            "next": r.next.map(kebab), "store": r.store.map(kebab), "attempts": r.attempts, "age_us": r.age_us,
        },
        "phase": e.phase.map(kebab),
        "ended": e.ended.map(kebab),
        "named": e.named,
        "roll_due": e.roll_due,
        "roll_active": e.roll_active,
        "publication_due": e.publication_due,
        "times": {
            "loaded_us": t.loaded_us, "live_us": t.live_us, "first_hit_us": t.first_hit_us,
            "retained_us": t.retained_us, "fill_us": t.fill_us,
        },
    });
    let retention = e.retention.map(|k| {
        json!({
            "first_damage": k.first_damage.map(kebab), "installed": k.installed, "omitted": k.omitted,
            "expired": k.expired,
            "held_units": k.held_units, "failed_units": k.failed_units, "unread_units": k.unread_units,
            "disputed_units": k.disputed_units, "disputed_blocks": k.disputed_blocks,
            "suffix_damage": k.suffix_damage, "suffix_tails": k.suffix_tails,
            "suffix_dropped": k.suffix_dropped, "suffix_unread": k.suffix_unread,
            "suffix_wide": k.suffix_wide,
            "slot_superseded": k.slot_superseded, "slot_withheld": k.slot_withheld,
        })
    });
    let s = e.store;
    let counts = json!({
        "retention": retention,
        "suffix": { "blocks": gauge(e.suffix.blocks), "flush_lag_us": e.suffix.flush_lag_us },
        "recovery_io": { "peak": gauge(e.recovery_io.peak), "saturated": e.recovery_io.saturated },
        "attaches": gauge(e.attaches),
        "store": {
            "unknown": s.unknown, "unavailable": s.unavailable, "refused": s.refused, "log": s.log,
        },
        "coverage": { "saturated": gauge(e.coverage.saturated), "largest": gauge(e.coverage.largest) },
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
        "holdings": {
            "members": e.holdings.members, "free_slots": e.holdings.free_slots,
            "free_units": gauge(e.holdings.free_units), "slots_floor": e.holdings.slots_floor,
        },
    });
    let (p, g) = (e.put_refusals, e.get_refusals);
    let latest = json!({
        "connect_us": e.connect_us,
        "put_refusals": {
            "journal": p.journal, "class": p.class, "slots": p.slots, "runs": p.runs, "retired": p.retired,
            "client": p.client, "other": p.other,
        },
        "fills_waiting": e.fills_waiting,
        "store_silent": e.store_silent,
        "exceeded": e.exceeded.map(|x| json!({
            "volume_iops_us": x.volume_iops_us, "volume_throughput_us": x.volume_throughput_us,
            "instance_iops_us": x.instance_iops_us, "instance_throughput_us": x.instance_throughput_us,
        })),
        "grown_bytes": e.grown_bytes,
        "unanswered": e.unanswered,
        "get_refusals": {
            "busy": g.busy, "peer": g.peer, "table": g.table, "reads": g.reads, "deadline": g.deadline,
            "followers": g.followers,
        },
    });
    let mut view = authority;
    for part in [recovery, counts, latest] {
        let Value::Object(part) = part else {
            unreachable!("each part is an object")
        };
        view.as_object_mut().unwrap().extend(part);
    }
    view
}

pub(crate) fn view(report: &HostReport) -> Value {
    let (h, d) = (report.host.headroom, report.host.detector);
    json!({
        "schema": report.schema,
        "writer": { "host": report.writer.host.get(), "boot": hex(&report.writer.boot) },
        "sequence": report.sequence,
        "sealed_at_us": report.sealed_at_us,
        "build": {
            "era": report.host.build.era,
            "digest": report.host.build.digest.map(|digest| hex(&digest)),
        },
        "headroom": {
            "ram": gauge(h.ram), "cpu_load": gauge(h.cpu_load), "iops": gauge(h.iops),
            "bandwidth": gauge(h.bandwidth), "attachments": gauge(h.attachments),
            "workers": gauge(h.workers), "recovery": gauge(h.recovery),
        },
        "health": report.host.health.map(kebab),
        "detector": {
            "peers": members(d.peers), "self_suspect_us": d.self_suspect_us, "nominations": d.nominations,
            "clock": d.clock.map(kebab),
        },
        "producer": { "missing": members(report.host.producer_missing) },
        "recovery_io": gauge(report.host.recovery_io),
        "instance": report.host.instance.map(|id| id.as_str().to_owned()),
        "entries_refused": report.host.entries_refused,
        "other_version_frames": report.host.other_version_frames,
        "other_version_statuses": report.host.other_version_statuses,
        "unstarted_owners": report.host.unstarted_owners,
        "entries": report.entries.iter().map(entry_view).collect::<Vec<_>>(),
        "second_owners": report.second_owners.iter().map(|second| json!({
            "entry": second.entry, "ranges": second.ranges, "index": second.index,
            "reading": entry_view(&second.reading),
        })).collect::<Vec<_>>(),
    })
}

pub(crate) fn paths(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                paths(value, &path, out);
                out.insert(path);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| paths(item, prefix, out)),
        _ => {}
    }
}

/// The paths of `value` whose value is null.
fn nulls(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Null => {
            out.insert(prefix.to_owned());
        }
        Value::Object(map) => {
            for (key, value) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                nulls(value, &path, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| nulls(item, prefix, out)),
        _ => {}
    }
}

fn contract() -> Value {
    serde_json::from_str(CONTRACT).unwrap()
}

/// Each label field of the contract with the offset of its byte in a report of one entry: the host part's health
/// label, then the labels of the entry.
const LABEL_BYTES: [(&str, usize); 25] = [
    ("health", HEALTH_AT),
    ("clock", CLOCK_AT),
    ("role", ENTRY + 26),
    ("volume_state", ENTRY + 35),
    ("serving", ENTRY + 36),
    ("load_cause", ENTRY + 37),
    ("clock_class", ENTRY + 37),
    ("withdrawal", ENTRY + 38),
    ("refusal", ENTRY + 39),
    ("enumeration", ENTRY + 40),
    ("watermark", ENTRY + 41),
    ("exit", ENTRY + 104),
    ("registrants", ENTRY + 189),
    ("hold", ENTRY + 190),
    ("readiness", ENTRY + 191),
    ("metadata", ENTRY + 192),
    ("load_refusal", ENTRY + 193),
    ("recovery.kind", ENTRY + 194),
    ("recovery.outcome", ENTRY + 195),
    ("recovery.check", ENTRY + 196),
    ("recovery.next", ENTRY + 197),
    ("recovery.store", ENTRY + 198),
    ("phase", ENTRY + 199),
    ("ended", ENTRY + 200),
    ("retention.first_damage", ENTRY + 262),
];

fn label_offset(field: &str) -> usize {
    let listed = LABEL_BYTES.iter().find(|(name, _)| *name == field);
    listed
        .map(|&(_, at)| at)
        .unwrap_or_else(|| panic!("no label {field}"))
}

fn label_of(report: &HostReport, field: &str) -> Option<String> {
    let e = &report.entries[0];
    let r = e.recovery;
    match field {
        "health" => report.host.health.map(kebab),
        "clock" => report.host.detector.clock.map(kebab),
        "role" => e.role.map(role_label).map(str::to_owned),
        "volume_state" => e.volume_state.map(volume_state_label).map(str::to_owned),
        "serving" => e.serving.map(serving_label).map(str::to_owned),
        "withdrawal" => e.withdrawal.map(withdrawal_label).map(str::to_owned),
        "refusal" => e.refusal.map(refusal_label).map(str::to_owned),
        "enumeration" => Some(enumeration_label(e.enumeration).to_owned()),
        "watermark" => Some(watermark_label(e.watermark).to_owned()),
        "exit" => e.exit.map(|exit| exit_label(exit.status).to_owned()),
        "registrants" => e.registrants.map(kebab),
        "hold" => e.hold.map(kebab),
        "readiness" => e.readiness.map(kebab),
        "metadata" => e.metadata.map(kebab),
        "load_refusal" => e.load_refusal.map(kebab),
        "load_cause" => e.load_cause.map(kebab),
        "clock_class" => e.clock_class.map(kebab),
        "recovery.kind" => r.kind.map(kebab),
        "recovery.outcome" => r.outcome.map(kebab),
        "recovery.check" => r.check.map(kebab),
        "recovery.next" => r.next.map(kebab),
        "recovery.store" => r.store.map(kebab),
        "phase" => e.phase.map(kebab),
        "ended" => e.ended.map(kebab),
        "retention.first_damage" => e.retention.and_then(|k| k.first_damage).map(kebab),
        other => panic!("no label {other}"),
    }
}

/// Every label byte of the owner-serving fixture decodes to the label at its position in the contract's list,
/// offset by the contract's first code, code 0 naming an absent value for a table whose first code is 1, and every
/// other byte refuses with `Flag`.
fn assert_labels_match(
    contract: &Value,
    base: &[u8],
    held: &dyn Fn(&str) -> Option<usize>,
    read: &dyn Fn(Vec<u8>) -> Result<HostReport, ReportError>,
) {
    let schema = u16::from_be_bytes([base[4], base[5]]);
    for (field, labels) in contract["labels"].as_object().unwrap() {
        let Some(held) = held(field) else {
            continue;
        };
        let labels: Vec<&str> = labels
            .as_array()
            .unwrap()
            .iter()
            .take(held)
            .map(|label| label.as_str().unwrap())
            .collect();
        let first = contract["label_first_code"][field].as_u64().unwrap() as usize;
        let code_of = |table: &str, label: &str| {
            let listed = contract["labels"][table].as_array().unwrap();
            let at = listed.iter().position(|named| named == label).unwrap();
            let first = contract["label_first_code"][table].as_u64().unwrap() as usize;
            (at + first) as u8
        };
        for code in 0..=255u8 {
            let listed = usize::from(code)
                .checked_sub(first)
                .and_then(|at| labels.get(at).copied());
            let mut bytes = base.to_vec();
            if field == "load_cause" {
                // The cause's codes 0 to 3 stand in bits 3 and 4 of the flags byte with bit 7 clear; code 3 reads the
                // cause `clock` with its first class.
                if code > 3 {
                    break;
                }
                bytes[ENTRY + 37] = bytes[ENTRY + 37] & 7 | code << 3;
                bytes[label_offset("load_refusal")] = 1;
            } else if field == "clock_class" {
                // The class's codes 1 to 4 are the values 3 to 6 of the three-bit code that bits 3, 4 and 7 hold,
                // bit 7 its high bit; code 0 reads the fixture, which names no cause.
                if code > 4 {
                    break;
                }
                if code > 0 {
                    let value = code + 2;
                    bytes[ENTRY + 37] =
                        bytes[ENTRY + 37] & 7 | (value & 3) << 3 | (value >> 2) << 7;
                    bytes[label_offset("load_refusal")] = 1;
                }
            } else {
                bytes[label_offset(field)] = code;
            }
            if field == "exit" && listed.is_none() {
                bytes[label_offset(field) + 1..][..16].fill(0);
            }
            if field == "serving" && code == 0 {
                bytes[label_offset(field) + 1] = 0;
            }
            if field == "recovery.kind" && code == 0 {
                // The outcome, the three refusal labels and the age need a kind; the attempt count does not.
                bytes[ENTRY + 195..ENTRY + 199].fill(0);
                bytes[ENTRY + 207..ENTRY + 216].fill(0);
            }
            if ["recovery.check", "recovery.next", "recovery.store"].contains(&field.as_str()) {
                // A check, a next step and a store class need a refused or unavailable outcome.
                bytes[ENTRY + 195] = 3;
            }
            if field == "recovery.store" {
                // A store class names the error its refusing check carries.
                bytes[ENTRY + 196] = 24;
            }
            if field == "withdrawal"
                && let Some(label) = listed
            {
                bytes[label_offset("serving")] = code_of("serving", "withdrawn");
                let flags = &mut bytes[label_offset("serving") + 1];
                *flags = *flags & !4 | u8::from(FLIPS.contains(&label)) << 2;
            }
            if field == "withdrawal" && listed == Some("holder-volume") {
                // The fixture models the owner's reservation state during a record-basis tenure.
                bytes[ENTRY + 42..ENTRY + 56].fill(0);
                bytes[label_offset("registrants")] = 0;
                bytes[label_offset("hold")] = code_of("hold", "clear");
                bytes[label_offset("refusal")] = code_of("refusal", "admission");
            }
            if field == "retention.first_damage" && [0, 5].contains(&code) {
                // No damage reads no failed or unread unit, and an unread first damage reads unread units alone.
                bytes[ENTRY + 287..ENTRY + 295].fill(0);
                bytes[ENTRY + 294] = u8::from(code == 5);
            }
            let decoded = read(bytes);
            match (decoded, listed) {
                (Ok(report), Some(label)) => {
                    assert_eq!(
                        label_of(&report, field).as_deref(),
                        Some(label),
                        "schema {schema}: {field} {code}"
                    );
                    let entry = report.entries[0];
                    if label == "holder-volume" {
                        assert_eq!(entry, record_basis(entry), "{field} {code}");
                    }
                }
                (Ok(report), None) if code == 0 => assert_eq!(label_of(&report, field), None),
                (Err(ReportError::Flag), None) if code != 0 => {}
                (result, listed) => {
                    panic!("schema {schema}: {field} {code}: {result:?} against {listed:?}")
                }
            }
        }
    }
}

/// The count fields of the contract and the reset identity their field documentation gives each: the writer boot for
/// the sequence, the detector's nominations and the recovery attempts, and the tenure for the other entry counts.
const COUNTS: [(&str, &str); 39] = [
    ("sequence", "writer.boot"),
    ("detector.nominations", "writer.boot"),
    ("other_version_frames", "writer.boot"),
    ("other_version_statuses", "writer.boot"),
    ("entries.recovery.attempts", "writer.boot"),
    ("entries.captures.refused", "tenure"),
    ("entries.captures.abandoned", "tenure"),
    ("entries.retention", "tenure"),
    ("entries.recovery_io.saturated", "tenure"),
    ("entries.store.unknown", "tenure"),
    ("entries.store.unavailable", "tenure"),
    ("entries.store.refused", "tenure"),
    ("entries.store.log", "tenure"),
    ("entries.read_defects", "tenure"),
    ("entries.served", "tenure"),
    ("entries.absent_pairs", "tenure"),
    ("entries.missed", "tenure"),
    ("entries.evicted", "tenure"),
    ("entries.reports_late", "tenure"),
    ("entries.read_errors", "tenure"),
    ("entries.write_errors", "tenure"),
    ("entries.read_failed", "tenure"),
    ("entries.write_failed", "tenure"),
    ("entries.holds_refused", "tenure"),
    ("entries.put_refusals.journal", "tenure"),
    ("entries.put_refusals.class", "tenure"),
    ("entries.put_refusals.slots", "tenure"),
    ("entries.put_refusals.runs", "tenure"),
    ("entries.put_refusals.retired", "tenure"),
    ("entries.put_refusals.client", "tenure"),
    ("entries.put_refusals.other", "tenure"),
    ("entries.store_silent", "tenure"),
    ("entries.unanswered", "tenure"),
    ("entries.get_refusals.busy", "tenure"),
    ("entries.get_refusals.peer", "tenure"),
    ("entries.get_refusals.table", "tenure"),
    ("entries.get_refusals.reads", "tenure"),
    ("entries.get_refusals.deadline", "tenure"),
    ("entries.get_refusals.followers", "tenure"),
];

/// `base` with each value of each recovery-part table in turn.
fn recovery_labelled(base: VolumeEntry) -> Vec<VolumeEntry> {
    let r = base.recovery;
    let refused = Recovery {
        outcome: Some(RecoveryOutcome::Refused),
        ..r
    };
    let with = |recovery| VolumeEntry { recovery, ..base };
    let retention = base.retention.unwrap();
    let account = |first_damage: Option<Damage>| match first_damage {
        None => Retention {
            failed_units: 0,
            unread_units: 0,
            ..retention
        },
        Some(Damage::Unread) => Retention {
            failed_units: 0,
            unread_units: 1,
            ..retention
        },
        Some(_) => retention,
    };
    let mut out: Vec<VolumeEntry> = Vec::new();
    out.extend(REGISTRANTS.iter().map(|&v| VolumeEntry {
        registrants: Some(v),
        ..base
    }));
    out.extend(HOLDS.iter().map(|&v| VolumeEntry {
        hold: Some(v),
        ..base
    }));
    out.extend(READINESS.iter().map(|&v| VolumeEntry {
        readiness: Some(v),
        ..base
    }));
    out.extend(METADATA.iter().map(|&v| VolumeEntry {
        metadata: Some(v),
        ..base
    }));
    out.extend(LOAD_REFUSALS.iter().map(|&v| VolumeEntry {
        load_refusal: Some(v),
        ..base
    }));
    let caused = |cause, clock_class| VolumeEntry {
        load_refusal: Some(LoadRefusal::Limits),
        load_cause: Some(cause),
        clock_class,
        ..base
    };
    out.extend([LoadCause::Saved, LoadCause::Limit].map(|cause| caused(cause, None)));
    out.extend(
        CLOCK_CLASSES
            .iter()
            .map(|&class| caused(LoadCause::Clock, Some(class))),
    );
    out.extend(KINDS.iter().map(|&v| with(Recovery { kind: Some(v), ..r })));
    out.extend(OUTCOMES.iter().map(|&v| {
        with(Recovery {
            outcome: Some(v),
            ..r
        })
    }));
    out.extend(CHECKS.iter().map(|&v| {
        with(Recovery {
            check: Some(v),
            ..refused
        })
    }));
    out.extend(NEXTS.iter().map(|&v| {
        with(Recovery {
            next: Some(v),
            ..refused
        })
    }));
    out.extend(STORE_CLASSES.iter().map(|&v| {
        with(Recovery {
            check: Some(RecoveryCheck::TakeOver),
            store: Some(v),
            ..refused
        })
    }));
    out.extend(PHASES.iter().map(|&v| VolumeEntry {
        phase: Some(v),
        ..base
    }));
    out.extend(ENDINGS.iter().map(|&v| VolumeEntry {
        ended: Some(v),
        ..base
    }));
    out.extend(
        DAMAGES
            .iter()
            .map(|&v| Some(v))
            .chain([None])
            .map(|first_damage| VolumeEntry {
                retention: Some(Retention {
                    first_damage,
                    ..account(first_damage)
                }),
                ..base
            }),
    );
    out
}

/// The value the bytes of wire-table `row` read in `scope`, a case's report view or one of its entry views, checked
/// against the view: a row under a null field holds zero bytes, and every other row reads the view's value at its
/// field by the row's encoding.
fn assert_wire_row(contract: &Value, row: &Value, bytes: &[u8], scope: &Value) {
    let field = row["field"].as_str().unwrap();
    let encoding = row["encoding"].as_str().unwrap();
    let width = match encoding {
        "u8" | "known_u8" | "count" | "label" | "flags" | "known_flags" | "presence"
        | "presence_bits" | "account" => Some(1),
        "u16" | "known_u16" => Some(2),
        "u32" | "known_u32" | "magic" => Some(4),
        "u64" | "present_u64" => Some(8),
        "flagged_u32" => Some(5),
        "flagged_u64" => Some(9),
        "gauge" | "members" => Some(GAUGE),
        "hmac" => Some(TAG_LEN),
        _ => None,
    };
    assert!(
        width.is_none_or(|width| width == bytes.len()),
        "{field}: {encoding} is {width:?} bytes"
    );
    let at = |path: &str| {
        let path = (path.strip_prefix("entries."))
            .or(path.strip_prefix("second_owners."))
            .unwrap_or(path);
        path.split('.').try_fold(scope, |value, key| value.get(key))
    };
    let mut above = std::iter::successors(field.rsplit_once('.'), |(parent, _)| {
        parent.rsplit_once('.')
    });
    if above.any(|(parent, _)| at(parent) == Some(&Value::Null)) {
        assert!(
            bytes.iter().all(|&byte| byte == 0),
            "{field} under a null field"
        );
        return;
    }
    let be = |bytes: &[u8]| bytes.iter().fold(0u64, |n, &byte| n << 8 | u64::from(byte));
    let flagged = |value: Value| match bytes[0] {
        0 if bytes[1..].iter().all(|&byte| byte == 0) => Value::Null,
        1 => value,
        flag => panic!("{field}: flag byte {flag}"),
    };
    let bits = || {
        row["bits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|bit| bit.as_str().unwrap())
    };
    let got = match encoding {
        "magic" => return assert_eq!(bytes, MAGIC),
        "zeros" => return assert!(bytes.iter().all(|&byte| byte == 0), "{field}"),
        "account" => {
            let witness = row["witness"].as_str().unwrap();
            assert_eq!(bytes[0] >> 2, 0, "{field}");
            let present = bytes[0] & 1 == 1;
            assert_eq!(at(field) != Some(&Value::Null), present, "{field}");
            let set = (bytes[0] & 2 != 0).then_some(true);
            return assert_eq!(at(witness), Some(&json!(set)), "{witness}");
        }
        "known_u32" => match be(bytes) {
            unknown if unknown == u64::from(u32::MAX) => Value::Null,
            count => json!(count),
        },
        "count" => {
            let listed = at(field).and_then(Value::as_array).map(Vec::len);
            return assert_eq!(Some(usize::from(bytes[0])), listed, "{field}");
        }
        "presence" => {
            return assert_eq!(
                bytes,
                [u8::from(at(field) != Some(&Value::Null))],
                "{field}"
            );
        }
        "flags" => {
            let count = bits().count();
            let (label, class) = (&row["label"], &row["class"]);
            let after = row["after"].as_array().map_or(&[][..], Vec::as_slice);
            // The row's bits from the lowest: the flag bits, the label's two bits where the row names a label, the
            // after bits and, where the row names a class, the byte's highest bit; every other bit is clear.
            let low = count + if label["field"].is_string() { 2 } else { 0 };
            for (bit, name) in bits().enumerate() {
                assert_eq!(at(name), Some(&json!(bytes[0] >> bit & 1 == 1)), "{name}");
            }
            for (bit, name) in after.iter().enumerate() {
                let name = name.as_str().unwrap();
                let set = bytes[0] >> (low + bit) & 1 == 1;
                assert_eq!(at(name), Some(&json!(set)), "{name}");
            }
            let (used, top) = (
                low + after.len(),
                if class["field"].is_string() { 7 } else { 8 },
            );
            let unused = (u16::from(bytes[0]) >> used) & ((1 << (top - used)) - 1);
            assert_eq!(unused, 0, "{field}");
            let Some(name) = label["field"].as_str() else {
                return;
            };
            let labels = |table: &Value| contract["labels"][table.as_str().unwrap()].clone();
            let first = contract["label_first_code"][label["table"].as_str().unwrap()]
                .as_u64()
                .unwrap() as usize;
            let listed = labels(&label["table"]);
            let two = usize::from(bytes[0] >> count & 3);
            // A class row reads the highest bit as the high bit of one value over the label's two bits: a value
            // below the code of the label the class stands beside is the label's own code with a null class, and
            // each value from that code on is that label with the next class, up to the last class.
            let (code, classed) = match class["field"].as_str() {
                None => (two, None),
                Some(class_name) => {
                    let value = two | usize::from(bytes[0] >> 7) << 2;
                    let classes = labels(&class["table"]);
                    let beside = listed
                        .as_array()
                        .unwrap()
                        .iter()
                        .position(|label| label == &class["beside"])
                        .unwrap()
                        + first;
                    let named = value.checked_sub(beside);
                    assert!(
                        named.is_none_or(|at| at < classes.as_array().unwrap().len()),
                        "{field}: the value {value} names no pair"
                    );
                    let class_label = named.map_or(Value::Null, |at| classes[at].clone());
                    (value.min(beside), Some((class_name, class_label)))
                }
            };
            let value = code
                .checked_sub(first)
                .map_or(Value::Null, |at| listed[at].clone());
            assert_eq!(at(name), Some(&value), "{name}");
            if let Some((class_name, class_label)) = classed {
                assert_eq!(at(class_name), Some(&class_label), "{class_name}");
            }
            return;
        }
        "known_flags" => {
            for (bit, name) in bits().enumerate() {
                let value = (bytes[0] >> (bit + 4) & 1 == 1).then_some(bytes[0] >> bit & 1 == 1);
                assert_eq!(at(name), Some(&json!(value)), "{name}");
            }
            return;
        }
        "known_u16" => match be(bytes) {
            unknown if unknown == u64::from(u16::MAX) => Value::Null,
            count => json!(count),
        },
        "known_u8" => match bytes[0] {
            u8::MAX => Value::Null,
            count => json!(count),
        },
        "presence_bits" => {
            let present = |name: &str| at(name).is_some_and(|value| !value.is_null());
            let byte = (bits().enumerate())
                .map(|(bit, name)| u8::from(present(name)) << bit)
                .sum::<u8>();
            return assert_eq!(bytes, [byte], "{field}");
        }
        "present_u64" if at(field) == Some(&Value::Null) => {
            return assert_eq!(bytes, [0; 8], "{field}");
        }
        "u8" | "u16" | "u32" | "u64" | "present_u64" => json!(be(bytes)),
        "hex" => json!(hex(bytes)),
        "volume" => {
            let len = usize::from(bytes[0]);
            assert!(bytes[1 + len..].iter().all(|&byte| byte == 0), "{field}");
            json!(std::str::from_utf8(&bytes[1..1 + len]).unwrap())
        }
        "instance" => {
            let len = usize::from(bytes[0]);
            assert!(bytes[1 + len..].iter().all(|&byte| byte == 0), "{field}");
            let name = std::str::from_utf8(&bytes[1..1 + len]).unwrap();
            if len == 0 { Value::Null } else { json!(name) }
        }
        "label" => {
            let table = row["table"].as_str().unwrap();
            let first = contract["label_first_code"][table].as_u64().unwrap() as usize;
            let code = usize::from(bytes[0]);
            match code.checked_sub(first) {
                None => Value::Null,
                Some(at) => contract["labels"][table][at].clone(),
            }
        }
        "flagged_u32" | "flagged_u64" => flagged(json!(be(&bytes[1..]))),
        "flagged_hex" => flagged(json!(hex(&bytes[1..]))),
        "gauge" | "members" => match bytes[0] {
            0 => json!("unavailable"),
            _ => json!({ "used": be(&bytes[1..9]), "limit": be(&bytes[9..]) }),
        },
        other => panic!("{field}: no encoding {other}"),
    };
    assert_eq!(at(field), Some(&got), "{field}");
}

#[test]
fn the_contract_s_volume_of_two_owners_reads_as_its_view_and_reseals_to_its_bytes() {
    let contract = contract();
    let case = &contract["cases"]["volume-of-two-owners"];
    let bytes = unhex(case["bytes"].as_str().unwrap());
    let report = Reader::default().accept(&bytes, key_of).unwrap();
    let (host, entries) = owner_serving();
    let second = SecondOwner {
        entry: 0,
        ranges: 2,
        index: 1,
        reading: VolumeEntry {
            shard: Shard::new(entries[0].shard.get() + 1).unwrap(),
            unanswered: Some(7),
            ..entries[0]
        },
    };
    assert_eq!((report.host, &report.entries), (host, &entries));
    assert_eq!(report.second_owners, [second]);
    assert_eq!(view(&report), case["report"]);
    let mut writer = writer(report.sequence);
    let resealed = writer.seal_owners(&host, &entries, &[second], SEALED, 0);
    assert_eq!(resealed.unwrap(), bytes);
}

/// The decoder refuses a volume field whose length byte counts the digits alone, so the contract's identity rule
/// must give the length with `vol-` included.
fn assert_volume_rule(contract: &Value) {
    let rule = contract["unavailable"]["identities"].as_str().unwrap();
    let admitted: Vec<(usize, [u8; VOLUME])> = (0..VOLUME)
        .filter_map(|digits| {
            let name = format!("vol-{}", "a".repeat(digits));
            VolumeId::new(&name).map(|volume| (digits, volume.field()))
        })
        .collect();
    for &(digits, field) in &admitted {
        assert_eq!(usize::from(field[0]), "vol-".len() + digits);
        let mut counted = field;
        counted[0] = digits as u8;
        assert!(
            VolumeId::from_field(&counted).is_none(),
            "a length byte of {digits} for {digits} digits"
        );
    }
    let (fewest, shortest) = admitted.first().map(|(n, field)| (*n, field[0])).unwrap();
    let (most, longest) = admitted.last().map(|(n, field)| (*n, field[0])).unwrap();
    assert_eq!(admitted.len(), most - fewest + 1);
    for text in [
        format!("vol- followed by {fewest} to {most} lowercase hexadecimal digits"),
        format!(
            "its length byte giving the identifier's length with vol- included, {shortest} to {longest},"
        ),
    ] {
        assert!(rule.contains(&text), "the identity rule states: {text}");
    }
}

/// The contract's wire table: its rows tile the header, the host part, an entry and the tag, each leaf of the
/// contract's fields is a row, a bit of a flags row or a part of a gauge row, and each case's bytes at every row read
/// the case view's value at that row's field, with the tag the HMAC of the body under the fixture's report key.
fn assert_wire_table(contract: &Value) {
    let wire = &contract["wire"];
    let rows = |part: &str| wire[part].as_array().unwrap().clone();
    let width = |part: &str| -> usize {
        rows(part)
            .iter()
            .map(|row| row["bytes"].as_u64().unwrap() as usize)
            .sum()
    };
    for (part, len) in [
        ("header", HEADER_LEN),
        ("host", HOST_LEN),
        ("entry", ENTRY_LEN),
        ("tag", TAG_LEN),
    ] {
        assert_eq!(width(part), len, "the {part} rows tile the {part}");
    }
    assert_eq!(width("second_owner") + ENTRY_LEN - VOLUME, SECOND_LEN);
    let mut named = BTreeSet::new();
    for row in ["header", "host", "entry"].into_iter().flat_map(rows) {
        named.insert(row["field"].as_str().unwrap().to_owned());
        for bit in row["bits"].as_array().into_iter().flatten() {
            named.insert(bit.as_str().unwrap().to_owned());
        }
        for bit in row["after"].as_array().into_iter().flatten() {
            named.insert(bit.as_str().unwrap().to_owned());
        }
        if let Some(witness) = row["witness"].as_str() {
            named.insert(witness.to_owned());
        }
        for part in ["label", "class"] {
            if let Some(label) = row[part]["field"].as_str() {
                named.insert(label.to_owned());
            }
        }
    }
    for field in contract["fields"].as_array().unwrap() {
        let field = field.as_str().unwrap();
        let gauge_part = field.rsplit_once('.').is_some_and(|(parent, leaf)| {
            matches!(leaf, "used" | "limit") && named.contains(parent)
        });
        let group = named
            .iter()
            .any(|row| row.starts_with(&format!("{field}.")));
        assert!(
            named.contains(field) || gauge_part || group,
            "{field} has no row"
        );
    }
    assert_eq!(
        rows("tag"),
        [json!({ "field": "tag", "bytes": TAG_LEN, "encoding": "hmac" })]
    );
    for (name, case) in contract["cases"].as_object().unwrap() {
        let bytes = unhex(case["bytes"].as_str().unwrap());
        assert_wire_report(contract, &bytes, &case["report"], name);
    }
}

/// The sealed report `bytes` read, through the contract's wire table, the values its view `view` holds at every row,
/// and its tag is the HMAC of its body under the fixture's report key.
fn assert_wire_report(contract: &Value, bytes: &[u8], view: &Value, name: &str) {
    let rows = |part: &str| contract["wire"][part].as_array().unwrap().clone();
    let mut at = 0;
    let mut read = |rows: &[Value], scope: &Value| {
        for row in rows {
            let len = row["bytes"].as_u64().unwrap() as usize;
            assert_wire_row(contract, row, &bytes[at..at + len], scope);
            at += len;
        }
    };
    read(&rows("header"), view);
    read(&rows("host"), view);
    let entry_rows = rows("entry");
    for entry in view["entries"].as_array().unwrap() {
        read(&entry_rows, entry);
    }
    assert_eq!(entry_rows[0]["field"], "entries.volume");
    for second in view["second_owners"].as_array().unwrap() {
        read(&rows("second_owner"), second);
        read(&entry_rows[1..], &second["reading"]);
        let own = &view["entries"][second["entry"].as_u64().unwrap() as usize];
        assert_eq!(second["reading"]["volume"], own["volume"], "{name}");
    }
    assert_eq!(at + TAG_LEN, bytes.len(), "{name}");
    let tag = hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, &bytes[..at]]);
    assert_eq!(tag, bytes[at..], "{name}'s tag");
}

/// An entry whose rows of one encoding hold distinct values: a refused takeover carrying its check, next step and
/// store class, a known `live_us` with no retained time, and distinct counts, gauges and unit counts.
fn distinct() -> VolumeEntry {
    let base = owner_serving().1[0];
    VolumeEntry {
        checkpoint_age_us: Some(600_000_000),
        captures: Captures {
            refused: Some(2),
            abandoned: Some(1),
            side_list: false,
        },
        recovery: Recovery {
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::TakeOver),
            next: Some(RecoveryNext::Restart),
            store: Some(StoreClass::Unknown),
            ..base.recovery
        },
        times: RecoveryTimes {
            retained_us: None,
            ..base.times
        },
        retention: Some(Retention {
            failed_units: 8,
            unread_units: 2,
            suffix_damage: 5,
            suffix_tails: 6,
            suffix_unread: 5,
            suffix_wide: None,
            slot_withheld: 6,
            ..base.retention.unwrap()
        }),
        recovery_io: RecoveryIo {
            saturated: Some(7),
            ..base.recovery_io
        },
        store: StoreOutcomes {
            unknown: Some(11),
            unavailable: Some(4),
            refused: Some(3),
            log: Some(9),
        },
        read_defects: Some(13),
        absent_pairs: Some(17),
        ..base
    }
}

/// CLOSED-LABELS, NO-KEY-MATERIAL and NO-INVENTED-VALUES at the operator contract: each fixture decodes to its Rust
/// value and view and reseals to its bytes, the full case carries every listed field and the contract pins a unit
/// for each, every label byte decodes exactly to the contract's labels, each owner cause converts to its own
/// label, the owner's producer fills each field from its source or marks it unavailable, ages the checkpoint from
/// the first read naming it and derives each recorded role from the last shard and own-volume records, and the
/// headroom sampler reads RAM and the load average from procfs and leaves the other gauges unavailable.
#[test]
fn fields_and_fixtures() {
    let contract = contract();
    let nullable = contract["nullable"].as_array().unwrap();
    assert_eq!(contract["schema"], json!(SCHEMA));
    assert_eq!(contract["reads"], json!([READS.0, READS.1]));
    let layout = &contract["layout"];
    for (name, value) in [
        ("header", HEADER_LEN),
        ("host", HOST_LEN),
        ("entry", ENTRY_LEN),
        ("entry_authority", AUTHORITY_LEN),
        ("entry_recovery", RECOVERY_LEN),
        ("entry_ended_exit", ENDED_EXIT),
        ("entry_disputed", DISPUTED),
        ("entry_counts", OWNER_COUNTS),
        ("entry_volume", VOLUME_COUNTS),
        ("entry_connect", CONNECT),
        ("entry_uploads", UPLOAD_COUNTS),
        ("entry_device", DEVICE_COUNTS),
        ("entry_unanswered", UNANSWERED),
        ("entry_gets", GET_COUNTS),
        ("second_owner", SECOND_LEN),
        ("tag", TAG_LEN),
        ("max_entries", MAX_ENTRIES),
        ("max_len", report_len(MAX_ENTRIES, SCHEMA).unwrap()),
    ] {
        assert_eq!(
            layout[name],
            json!(value),
            "the contract pins the {name} length"
        );
    }
    assert_eq!(contract["key"].as_str().unwrap(), hex(&KEY));
    assert_eq!(
        contract["report_key"].as_str().unwrap(),
        hex(&ReportKey::derive(&KEY).0)
    );
    for (name, next, (host, entries)) in cases() {
        let case = &contract["cases"][name];
        let bytes = unhex(case["bytes"].as_str().unwrap());
        let report = Reader::default().accept(&bytes, key_of).unwrap();
        let expected = HostReport {
            schema: SCHEMA,
            writer: writer(next).envelope.id,
            sequence: next,
            sealed_at_us: SEALED,
            host,
            entries: entries.clone(),
            second_owners: Vec::new(),
        };
        assert_eq!(report, expected, "{name} decodes to its value");
        assert_eq!(view(&report), case["report"], "{name}'s view");
        assert_eq!(sealed(next, &host, &entries), bytes, "{name} reseals");
        let body = &bytes[..bytes.len() - TAG_LEN];
        let report_key = ReportKey::derive(&KEY).0;
        assert!(
            !body
                .windows(32)
                .any(|window| window == KEY || window == report_key)
        );
        let mut null = BTreeSet::new();
        nulls(&case["report"], "", &mut null);
        for path in null {
            assert!(
                nullable.contains(&json!(path)),
                "{name}: {path} is not nullable"
            );
        }
    }
    let mut fields = BTreeSet::new();
    paths(
        &contract["cases"]["owner-serving"]["report"],
        "",
        &mut fields,
    );
    let listed: BTreeSet<String> = contract["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(fields, listed);
    let units = contract["units"].as_object().unwrap();
    for field in &fields {
        let mut prefixes = std::iter::successors(Some(field.as_str()), |path| {
            path.rsplit_once('.').map(|(parent, _)| parent)
        });
        let leaf = !fields
            .iter()
            .any(|other| other.starts_with(&format!("{field}.")));
        assert!(
            !leaf || prefixes.any(|path| units.contains_key(path)),
            "{field} has no unit"
        );
    }
    assert!(units.keys().all(|path| fields.contains(path)));
    let resets = contract["resets"].as_object().unwrap();
    let counted: BTreeSet<&str> = resets.keys().map(String::as_str).collect();
    assert_eq!(counted, COUNTS.map(|(field, _)| field).into());
    for (field, identity) in COUNTS {
        assert!(fields.contains(field), "{field}");
        assert_eq!(resets[field], json!(identity), "{field}'s reset identity");
        let rule = &contract["reset_identities"][identity];
        assert!(rule["rule"].is_string(), "{identity}");
        let key = rule["key"].as_array().unwrap();
        let pinned = match identity {
            "tenure" => json!(["entries.shard", "entries.tenure.g", "entries.tenure.a"]),
            _ => json!(["writer.host", "writer.boot"]),
        };
        assert_eq!(rule["key"], pinned, "{identity}'s key");
        for path in key {
            assert!(
                fields.contains(path.as_str().unwrap()),
                "{identity}: {path}"
            );
        }
    }
    // Two shards may each activate a tenure `(g, a)`, so the tenure identity's key tells their entries apart.
    let tenure_key = |entry: &VolumeEntry| -> Vec<Value> {
        let key = contract["reset_identities"]["tenure"]["key"]
            .as_array()
            .unwrap();
        key.iter()
            .map(|path| {
                let path = path.as_str().unwrap().strip_prefix("entries.").unwrap();
                path.split('.')
                    .fold(entry_view(entry), |value, name| value[name].clone())
            })
            .collect()
    };
    let entry = owner_serving().1[0];
    let neighbour = VolumeEntry {
        shard: Shard::new(entry.shard.get() + 1).unwrap(),
        ..entry
    };
    assert!(entry.tenure.is_some() && entry.tenure == neighbour.tenure);
    assert_ne!(tenure_key(&entry), tenure_key(&neighbour));
    for listing in ["labels", "label_first_code"] {
        let tables: BTreeSet<&str> = contract[listing]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let fields: BTreeSet<&str> = LABEL_BYTES.iter().map(|&(name, _)| name).collect();
        assert_eq!(tables, fields, "the contract's {listing}");
    }
    assert_wire_table(&contract);
    assert_volume_rule(&contract);
    assert!(!contract["omitted"].as_array().unwrap().is_empty());
    assert!(
        nullable
            .iter()
            .all(|path| fields.contains(path.as_str().unwrap()))
    );
    let debug = format!("{:?}", writer(1));
    for key in [KEY, ReportKey::derive(&KEY).0] {
        let prefix = format!("{:?}", &key[..3]);
        assert!(!debug.contains(&prefix[1..prefix.len() - 1]), "{debug}");
    }
    assert!(!debug.contains("key"));
    let fixture = unhex(
        contract["cases"]["owner-serving"]["bytes"]
            .as_str()
            .unwrap(),
    );
    let accept = |bytes| Reader::default().accept(&retagged(bytes), key_of);
    assert_labels_match(&contract, &fixture, &|_| Some(usize::MAX), &accept);
    // The check table's standing labels keep their places, so `driver` and `ready` keep the codes 10 and 11, and
    // the label of a changed size stands behind the last of them as code 49.
    let checks = contract["labels"]["recovery.check"].as_array().unwrap();
    let placed = [9, 10, 47, 48].map(|at| checks[at].as_str().unwrap());
    assert_eq!(
        (checks.len(), placed),
        (49, ["driver", "ready", "window", "geometry-mismatch"])
    );
    assert_eq!(contract["label_first_code"]["recovery.check"], 1);
    let (state, entries) = owner_serving();
    let base = entries[0];
    let labelled = STATES
        .iter()
        .map(|&v| VolumeEntry {
            volume_state: Some(v),
            ..base
        })
        .chain(SERVING.iter().map(|&v| VolumeEntry {
            serving: Some(v),
            ..base
        }))
        .chain(EXITS.iter().map(|&status| VolumeEntry {
            exit: Some(Exit {
                operation: operation(0x31),
                status,
            }),
            ..base
        }))
        .chain(ROLES.iter().map(|&v| VolumeEntry {
            role: Some(v),
            ..base
        }))
        .chain(WITHDRAWALS.iter().map(|&v| {
            let withdrawn = VolumeEntry {
                withdrawal: Some(v),
                serving: Some(serving::State::Withdrawn),
                flip: FLIPS.contains(&withdrawal_label(v)),
                ..base
            };
            match v {
                Withdrawal::HolderVolume => record_basis(withdrawn),
                _ => withdrawn,
            }
        }))
        .chain(REFUSALS.iter().map(|&v| VolumeEntry {
            refusal: Some(v),
            ..base
        }))
        .chain(ENUMERATIONS.iter().map(|&v| VolumeEntry {
            enumeration: v,
            ..base
        }))
        .chain(WATERMARKS.iter().map(|&v| VolumeEntry {
            watermark: v,
            ..base
        }))
        .chain(recovery_labelled(base));
    // Every table value and the distinct entries read through the wire table from the bytes the codec seals.
    let flagged = Captures {
        side_list: true,
        ..distinct().captures
    };
    let probes = [
        distinct(),
        VolumeEntry {
            captures: flagged,
            ..distinct()
        },
        VolumeEntry {
            retention: None,
            witness: None,
            ..distinct()
        },
    ];
    for entry in labelled.chain(probes) {
        let bytes = sealed(1, &state, &[entry]);
        let report = Reader::default().accept(&bytes, key_of).unwrap();
        assert_wire_report(&contract, &bytes, &view(&report), "a table value");
        let got = report.entries;
        assert_eq!(got, [entry], "every table value decodes to itself");
        assert_eq!(
            entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
            Ok(entry)
        );
    }
    for health in HEALTH.iter().copied().map(Some).chain([None]) {
        let host = HostState { health, ..state };
        let bytes = sealed(1, &host, &entries);
        assert_eq!(Reader::default().accept(&bytes, key_of).unwrap().host, host);
    }
    for (withheld, quarantine, flip, spent, byte) in [
        (true, false, false, false, 1u8),
        (false, true, false, false, 2),
        (false, false, true, false, 4),
        (false, false, false, true, 0x20),
    ] {
        let entry = VolumeEntry {
            withheld,
            quarantine,
            flip,
            spent,
            ..entries[0]
        };
        let bytes = sealed(1, &state, &[entry]);
        assert_eq!(bytes[ENTRY + 37], byte, "each flag owns its bit");
        let report = Reader::default().accept(&bytes, key_of).unwrap();
        assert_wire_report(&contract, &bytes, &view(&report), "a first-byte flag");
        let got = report.entries[0];
        assert_eq!(
            (got.withheld, got.quarantine, got.flip, got.spent),
            (withheld, quarantine, flip, spent)
        );
    }
    let causes = [
        (
            Cause::Report(ReportTrigger::new(NotSole::Excess).unwrap()),
            "report",
        ),
        (Cause::RecordedHolder, "recorded-holder"),
        (Cause::Unheld, "unheld"),
        (Cause::Unverified, "unverified"),
        (Cause::Status(Deposing::Conflict), "conflict"),
        (Cause::Status(Deposing::PreemptAborted), "preempt-aborted"),
        (Cause::ForceDetach, "force-detach"),
        (Cause::Attachment, "attachment"),
        (Cause::Modification, "modification"),
        (Cause::RestartCheck, "restart-check"),
        (Cause::ActivationRecord, "activation-record"),
        (Cause::Exhausted, "exhausted"),
        (Cause::Planned, "planned"),
        (Cause::Flipped, "flipped"),
        (Cause::NewerFence { page: 3, fence: 9 }, "newer-fence"),
        (Cause::LaterTenure, "later-tenure"),
        (Cause::Regression, "regression"),
        (Cause::HolderVolume, "holder-volume"),
        (Cause::Suspend, "suspend"),
    ];
    let refusals = [
        (
            AuthorityRefusal::Admission(Denial::WindowExpired),
            "admission",
        ),
        (AuthorityRefusal::ReportMalformed, "report-malformed"),
        (AuthorityRefusal::ReportTimeout, "report-timeout"),
        (AuthorityRefusal::ForeignLower, "foreign-lower"),
        (AuthorityRefusal::ForeignEqual, "foreign-equal"),
        (AuthorityRefusal::ForeignHigher, "foreign-higher"),
        (AuthorityRefusal::Conflict, "conflict"),
        (AuthorityRefusal::PreemptAborted, "preempt-aborted"),
        (AuthorityRefusal::OwnHostId, "own-host-id"),
        (AuthorityRefusal::Clock, "clock"),
        (AuthorityRefusal::Boundary, "boundary"),
    ];
    for (cause, label) in causes {
        assert_eq!(withdrawal_label(Withdrawal::from(cause)), label);
    }
    for (refusal, label) in refusals {
        assert_eq!(refusal_label(Refusal::from(refusal)), label);
    }
    let judgments = [
        (NotSole::Excess, "excess"),
        (NotSole::Unreadable, "unreadable"),
        (NotSole::ReservationType, "reservation-type"),
        (NotSole::DuplicateOwnRecord, "duplicate-own-record"),
        (NotSole::ForeignHolder, "foreign-holder"),
        (NotSole::ForeignRegistrant, "foreign-registrant"),
        (NotSole::NotHolder, "not-holder"),
    ];
    for (refusal, label) in judgments {
        assert_eq!(kebab(Registrants::from(refusal)), label);
    }
    let outcomes = [
        (MetadataOutcome::Bootstrapping, "bootstrapping"),
        (MetadataOutcome::Unformatted, "unformatted"),
        (MetadataOutcome::Open, "open"),
        (MetadataOutcome::FormatMismatch, "format-mismatch"),
        (MetadataOutcome::TiedRoots, "tied-roots"),
        (MetadataOutcome::StaleSession, "stale-session"),
        (
            MetadataOutcome::Unfenced(crate::storage::GateRefusal::AuthorityLost),
            "unfenced",
        ),
        (MetadataOutcome::EntropyUnavailable, "entropy-unavailable"),
        (MetadataOutcome::MetadataFailed, "metadata-failed"),
        (
            MetadataOutcome::SlotUnreadable {
                slot: crate::storage::Slot::B,
            },
            "slot-unreadable",
        ),
        (
            MetadataOutcome::Unsupported {
                slot: crate::storage::Slot::A,
                version: 9,
            },
            "unsupported",
        ),
        (
            MetadataOutcome::ForeignFormat {
                slot: crate::storage::Slot::A,
                version: 0x8003,
            },
            "foreign-format",
        ),
        (MetadataOutcome::OtherDevice, "other-device"),
        (MetadataOutcome::BlankDevice, "blank-device"),
        (MetadataOutcome::Collided, "collided"),
        (
            MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
            "unloadable",
        ),
    ];
    for (outcome, label) in outcomes {
        assert_eq!(kebab(Metadata::from(&outcome)), label);
    }
    let errors = [
        (StoreError::Unavailable, "unavailable"),
        (
            StoreError::Refused(crate::storage::store::Refusal::Condition),
            "refused",
        ),
        (StoreError::Unknown, "unknown"),
        (StoreError::Absent, "absent"),
        (StoreError::Codec(CodecError::Length), "codec"),
        (
            StoreError::Successor(records::SuccessorRule::Identity),
            "successor",
        ),
        (
            StoreError::Flip(crate::failover::flip::FlipRefusal::NoSpare),
            "flip",
        ),
        (StoreError::Stale(Stale::Target), "stale"),
        (StoreError::AttemptsExhausted, "attempts-exhausted"),
        (
            StoreError::Regression(crate::storage::store::Regression::Value(StoreKey::Shard(
                Shard::new(7).unwrap(),
            ))),
            "regression",
        ),
        (StoreError::Withdrawn, "withdrawn"),
        (StoreError::Namespace, "namespace"),
        (StoreError::Log, "log"),
    ];
    for (error, label) in errors {
        assert_eq!(kebab(StoreClass::from(&error)), label);
    }

    scene(&[], |mut scene| {
        serve_at(&mut scene, 3, 1);
        assert_eq!(
            scene.owner.report_entry(0, &Observed::UNAVAILABLE),
            None,
            "no entry before a view"
        );
        let token = token(&scene);
        let attempts = token.epoch.get() / 2;
        let suffix = |epoch: u64, start, end| Suffix {
            session: (3 << 32) | epoch,
            start,
            certified: end,
            end,
        };
        let checkpoint = NamedCheckpoint {
            slot: 1,
            session: (3 << 32) | 2,
            capture: 4,
            units: 8,
        };
        let record = ShardRecord {
            checkpoint: Some(checkpoint),
            cut: 10,
            ancestry: Ancestry::new(&[suffix(2, 5, 20), suffix(4, 20, 30)]).unwrap(),
            ..shard_at(token, 3, attempts)
        };
        let active = volume_record("vol-0a", VolumeState::Active);
        let observed = scene.turn * 100;
        observe(&mut scene, Some(record), Some(active.clone()), token.exhid);
        scene.turn += 3;
        observe(&mut scene, Some(record), Some(active.clone()), token.exhid);
        let owner = &scene.owner;
        let authority = owner.authority_report();
        let entry = owner
            .report_entry(observed + 800, &Observed::UNAVAILABLE)
            .unwrap();
        let expected = VolumeEntry {
            volume: volume("vol-0a"),
            shard: token.shard,
            role: Some(RecordedRole::Owner),
            tenure: Some(authority.tenure),
            volume_state: Some(VolumeState::Active),
            serving: Some(authority.state),
            withheld: authority.withheld,
            quarantine: false,
            flip: authority.flip.is_some(),
            withdrawal: authority.withdrawal.map(Withdrawal::from),
            refusal: authority.refusal.map(Refusal::from),
            enumeration: Enumeration::Unavailable,
            watermark: Watermark::Unavailable,
            report_age_us: authority.report_age_us,
            own_records: authority.own_records,
            checkpoint: Some(checkpoint),
            checkpoint_age_us: Some(800),
            captures: Captures {
                refused: None,
                abandoned: None,
                side_list: false,
            },
            exit: None,
            pressure: Pressure {
                ancestry: known(2, 4),
                frontier: known(20, 49),
                full: known(0, 3),
                ..unavailable_pressure()
            },
            named: Some(false),
            // The owner's own state of a cold tenure live at its first tick, with no Report judged, no warm load,
            // no suffix and no coverage fencing. The scene's host share gives its one owner 2^40 bytes a tick, and
            // the bucket capacity clamps to that part.
            hold: Some(Hold::Clear),
            readiness: Some(crate::storage::Readiness::Live),
            metadata: Some(Metadata::Open),
            times: RecoveryTimes {
                loaded_us: Some(0),
                live_us: Some(0),
                fill_us: Some(0),
                ..RecoveryTimes::UNAVAILABLE
            },
            recovery_io: RecoveryIo {
                peak: known(0, 1 << 41),
                saturated: Some(0),
            },
            attaches: known(0, 3),
            invalidations: known(0, 4096),
            read_defects: Some(0),
            served: Some(0),
            absent_pairs: Some(0),
            missed: Some(0),
            evicted: Some(0),
            reports_late: Some(0),
            read_errors: Some(0),
            write_errors: Some(0),
            read_failed: Some(0),
            write_failed: Some(0),
            holds_refused: Some(0),
            // The object uses one of the fixture's eight slots and one of its 128 units. The seven free slots
            // exceed `min_free_slots` (1).
            holdings: Holdings {
                members: Some(1),
                free_slots: Some(7),
                free_units: known(127, 128),
                slots_floor: Some(false),
            },
            put_refusals: PutRefusals {
                journal: Some(0),
                class: Some(0),
                slots: Some(0),
                runs: Some(0),
                retired: Some(0),
                client: Some(0),
                other: Some(0),
            },
            fills_waiting: Some(0),
            get_refusals: GetRefusals {
                busy: Some(0),
                peer: Some(0),
                table: Some(0),
                reads: Some(0),
                deadline: Some(0),
                followers: Some(0),
            },
            ..bare("vol-0a", RecordedRole::Owner)
        };
        assert_eq!(
            entry, expected,
            "the driver's fields read unavailable with an empty part and the owner's own state gives the rest"
        );
        assert_eq!(
            entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
            Ok(entry)
        );
        assert_eq!(
            (authority.tenure.0, authority.withdrawal),
            (token.generation, None)
        );
        let (state, _) = owner_serving();
        let bytes = writer(1).seal(&state, &[entry], 0, 0).unwrap();
        let body = &bytes[..bytes.len() - TAG_LEN];
        let decoded = Reader::default().accept(&bytes, key_of).unwrap();
        assert_eq!(
            encoded(&decoded),
            body,
            "the body holds only decoded fields"
        );
        assert!(!body.windows(16).any(|window| window == token.exhid.bytes()));
        let moved = NamedCheckpoint {
            capture: 5,
            ..checkpoint
        };
        scene.turn += 1;
        let renamed = scene.turn * 100;
        let next = ShardRecord {
            checkpoint: Some(moved),
            ..record
        };
        observe(&mut scene, Some(next), Some(active.clone()), token.exhid);
        let entry = scene
            .owner
            .report_entry(renamed + 10, &Observed::UNAVAILABLE)
            .unwrap();
        assert_eq!(
            (entry.checkpoint, entry.checkpoint_age_us),
            (Some(moved), Some(10)),
            "a newly named checkpoint ages from its first read"
        );
        let early = scene
            .owner
            .report_entry(renamed - 1, &Observed::UNAVAILABLE)
            .unwrap();
        assert_eq!(
            (early.checkpoint, early.checkpoint_age_us),
            (Some(moved), None),
            "a clock reading before the first read gives no age"
        );
        let unnamed = shard_at(token, 3, attempts);
        observe(&mut scene, Some(unnamed), Some(active), token.exhid);
        let entry = scene
            .owner
            .report_entry(renamed + 20, &Observed::UNAVAILABLE)
            .unwrap();
        assert_eq!((entry.checkpoint, entry.checkpoint_age_us), (None, None));

        let local = host(OWNER);
        let replacement = ShardRecord {
            owner: host(SPARE),
            active: volume("vol-0b"),
            spare: Some((volume("vol-0a"), local)),
            ..record
        };
        let deposed = ShardRecord {
            spare: None,
            ..replacement
        };
        let standby = ShardRecord {
            owner: host(SPARE),
            spare: None,
            standby: Some(local),
            ..record
        };
        let mut registrant = volume_record("vol-0a", VolumeState::Active);
        let attach = registrant
            .push(EventKind::Attach, local, records::ERA)
            .unwrap();
        registrant.pairs.push(RecordedPair {
            host: local,
            pair: Pair {
                exhid: token.exhid,
                key: token.key,
            },
            attach,
            limits: None,
        });
        let unlisted = volume_record("vol-0a", VolumeState::Fresh);
        // The local host's attach ended in place with its pair still recorded (ENDED-GRANTS-NOTHING keeps the pair).
        let mut ended = registrant.clone();
        (ended.events.iter_mut())
            .filter(|event| event.seq == attach)
            .for_each(|event| event.kind = EventKind::Ended);
        let (active, fresh) = (VolumeState::Active, VolumeState::Fresh);
        let remote = ShardRecord {
            standby: Some(host(SPARE + 1)),
            ..standby
        };
        let elsewhere = ShardRecord {
            active: volume("vol-0b"),
            ..standby
        };
        let mut last_active_own = true;
        // The role reads the last accepted shard record and the last own-volume read, so an observation carrying
        // one of the two keeps what the other last gave. Owner and replacement rank above a listed pair, and a
        // listed pair reads as standby only on the volume the shard record names active, a pair that pins the local
        // host's ended entry included. `named` needs the local host named standby on the own volume: a remote standby
        // there and the local standby on another volume read false.
        for (shard, volume, role, state, named) in [
            (
                Some(record),
                Some(registrant.clone()),
                RecordedRole::Owner,
                active,
                false,
            ),
            (
                Some(replacement),
                None,
                RecordedRole::Replacement,
                active,
                false,
            ),
            (Some(deposed), None, RecordedRole::Unrecorded, active, false),
            (Some(standby), None, RecordedRole::Standby, active, true),
            (Some(remote), None, RecordedRole::Standby, active, false),
            (
                Some(elsewhere),
                None,
                RecordedRole::Unrecorded,
                active,
                false,
            ),
            (Some(standby), None, RecordedRole::Standby, active, true),
            (None, Some(unlisted), RecordedRole::Unrecorded, fresh, true),
            (
                Some(standby),
                Some(registrant),
                RecordedRole::Standby,
                active,
                true,
            ),
            (
                Some(standby),
                Some(ended),
                RecordedRole::Standby,
                active,
                true,
            ),
        ] {
            let active_own = shard.map(|record| record.active == VolumeId::new("vol-0a").unwrap());
            last_active_own = active_own.unwrap_or(last_active_own);
            observe(&mut scene, shard, volume, token.exhid);
            let entry = scene.owner.report_entry(0, &Observed::UNAVAILABLE).unwrap();
            assert_eq!((entry.role, entry.volume_state), (Some(role), Some(state)));
            assert_eq!(
                entry.named,
                Some(named),
                "{role:?}: named reads the shard record's standby"
            );
            // The history gauges read the own volume's region only while the record names that volume active.
            assert_eq!(
                entry.pressure.frontier != Gauge::Unavailable,
                last_active_own,
                "{role:?}"
            );
        }
        let entry = scene.owner.report_entry(0, &Observed::UNAVAILABLE).unwrap();
        assert_eq!(entry.withdrawal, Some(Withdrawal::Flipped));
        // A later record whose chain holds `MAX_CHAIN` suffixes reads the ancestry at its bound through the entry.
        let chained = ShardRecord {
            ancestry: Ancestry::new(&[(2, 10, 12), (4, 12, 14), (6, 14, 16), (8, 16, 18)].map(
                |(epoch, start, end)| Suffix {
                    session: (3 << 32) | epoch,
                    start,
                    certified: end,
                    end,
                },
            ))
            .unwrap(),
            attempts: attempts + 4,
            ..record
        };
        observe(&mut scene, Some(chained), None, token.exhid);
        let entry = scene.owner.report_entry(0, &Observed::UNAVAILABLE).unwrap();
        assert_eq!(
            (
                entry.pressure.ancestry,
                entry.pressure.frontier,
                entry.pressure.full
            ),
            (known(4, 4), known(8, 49), known(1, 3)),
            "a full chain reads full through the owner's entry"
        );
        // A refused charge in the share's window open at the report adds the share to `full`; the next window,
        // with no later charge, reads it clear again.
        let at = renamed + 1_000;
        scene.owner.refuse_recovery_io(at);
        let saturated = scene
            .owner
            .report_entry(at, &Observed::UNAVAILABLE)
            .unwrap();
        assert_eq!(
            (entry.recovery_io.saturated, saturated.recovery_io.saturated),
            (Some(0), Some(1)),
            "the refused window counts once"
        );
        assert_eq!(
            saturated.pressure,
            Pressure {
                full: known(2, 3),
                ..entry.pressure
            }
        );
        let later = scene
            .owner
            .report_entry(at + 1, &Observed::UNAVAILABLE)
            .unwrap();
        assert_eq!(later.pressure, entry.pressure, "the share's window closed");
        assert_eq!(
            later.recovery_io.saturated,
            Some(1),
            "the count keeps the closed window"
        );
    });
    // A first observation gives the role and the volume state only from the records it carries: a shard record
    // naming neither the owner nor the replacement role gives no role without an own-volume read, and a volume
    // read alone gives no role, ancestry or checkpoint.
    for (shard, volume, expected) in [
        (true, false, (None, None, known(0, 4))),
        (
            false,
            true,
            (None, Some(VolumeState::Active), Gauge::Unavailable),
        ),
    ] {
        scene(&[], |mut scene| {
            serve_at(&mut scene, 3, 1);
            let token = token(&scene);
            let foreign = ShardRecord {
                owner: host(SPARE),
                ..shard_at(token, 3, token.epoch.get() / 2)
            };
            let volume = volume.then(|| volume_record("vol-0a", VolumeState::Active));
            observe(&mut scene, shard.then_some(foreign), volume, token.exhid);
            let entry = scene.owner.report_entry(0, &Observed::UNAVAILABLE).unwrap();
            let got = (entry.role, entry.volume_state, entry.pressure.ancestry);
            assert_eq!((got, entry.checkpoint), (expected, None));
            // `named` reads an accepted shard record, which the volume-only observation lacks.
            assert_eq!(entry.named, shard.then_some(false));
        });
    }

    let meminfo = "MemTotal:       16000 kB\nMemFree:         1000 kB\nMemAvailable:    4000 kB\n";
    assert_eq!(ram(meminfo), known(12_000 * 1024, 16_000 * 1024));
    assert_eq!(
        ram("MemTotal: 4 kB\nMemAvailable: 8 kB\n"),
        Gauge::Unavailable
    );
    assert_eq!(ram("MemTotal: 4 kB\n"), Gauge::Unavailable);
    assert_eq!(
        ram("MemTotal: 4 kB\nMemTotal: 8 kB\nMemAvailable: 0 kB\n"),
        Gauge::Unavailable,
        "a gauge that keeps the first or the last of two MemTotal lines reads a limit"
    );
    assert_eq!(
        ram("MemTotal: 4 kB\nMemAvailable: 0 kB\n"),
        known(4096, 4096)
    );
    assert_eq!(cpu_load("inf 1 1", "0-3"), Gauge::Unavailable);
    assert_eq!(
        cpu_load("1.50 0.80 0.40 2/300 12345\n", "0-3,6,8-10\n"),
        known(150, 800)
    );
    assert_eq!(cpu_load("12.00 1 1 1/1 1", "0-3"), known(400, 400));
    assert_eq!(cpu_load("x 1 1", "0-3"), Gauge::Unavailable);
    for overlapping in ["0-3,2-5", "1,1", "4,0-1"] {
        assert_eq!(
            cpu_load("1.0", overlapping),
            Gauge::Unavailable,
            "{overlapping}"
        );
    }
    assert_eq!(cpu_load("1.0", "3-1"), Gauge::Unavailable);
    assert_eq!(
        cpu_load("1.0", "0-18446744073709551615"),
        Gauge::Unavailable
    );
    let sampled = Headroom::sample(&HeadroomInputs::UNAVAILABLE);
    assert!(matches!(sampled.ram, Gauge::Known { used, limit } if used <= limit.get()));
    assert!(matches!(sampled.cpu_load, Gauge::Known { limit, .. } if limit.get() % 100 == 0));
    let sourceless = Headroom {
        ram: Gauge::Unavailable,
        cpu_load: Gauge::Unavailable,
        ..sampled
    };
    assert_eq!(sourceless, unavailable_headroom());
}

/// The helper applies `edit` to a copy of `bytes` and retags the copy under the fixture key.
fn edited(bytes: &[u8], edit: impl FnOnce(&mut [u8])) -> Vec<u8> {
    let mut bytes = bytes.to_vec();
    edit(&mut bytes);
    retagged(bytes)
}

type Edit = Box<dyn FnOnce(&mut [u8])>;

/// A decoder that checks the body field by field and returns at the first failing check, the form the entry check
/// mask must agree with on every value and first error.
mod field_by_field {
    use super::*;

    fn optional<T: Copy>(r: &mut Bytes<'_>, table: &[T]) -> Result<Option<T>, ReportError> {
        match usize::from(r.u8()?) {
            0 => Ok(None),
            at => table
                .get(at - 1)
                .copied()
                .map(Some)
                .ok_or(ReportError::Flag),
        }
    }
    fn flagged<T: Default + PartialEq>(present: u8, value: T) -> Result<Option<T>, ReportError> {
        match present {
            1 => Ok(Some(value)),
            0 if value == T::default() => Ok(None),
            _ => Err(ReportError::Flag),
        }
    }
    fn take_u64(r: &mut Bytes<'_>) -> Result<Option<u64>, ReportError> {
        flagged(r.u8()?, r.u64()?)
    }
    fn take_members(r: &mut Bytes<'_>) -> Result<Members, ReportError> {
        match flagged(r.u8()?, (r.u64()?, r.u64()?))? {
            None => Ok(Members::Unavailable),
            Some((used, limit)) if used <= limit => Ok(Members::Known { used, limit }),
            Some(_) => Err(ReportError::Field),
        }
    }
    fn take_gauge(r: &mut Bytes<'_>) -> Result<Gauge, ReportError> {
        match flagged(r.u8()?, (r.u64()?, r.u64()?))? {
            None => Ok(Gauge::Unavailable),
            Some((used, limit)) => match Gauge::known(used, limit) {
                Gauge::Unavailable => Err(ReportError::Field),
                known => Ok(known),
            },
        }
    }
    pub(super) fn decode_body(body: &[u8]) -> Result<HostReport, ReportError> {
        let count = layout(body, 0)?;
        let mut r = Bytes::open(body, MAGIC, SCHEMA)?;
        let writer = take_writer(&mut r)?;
        let sequence = Some(r.u64()?)
            .filter(|sequence| *sequence >= 1)
            .ok_or(ReportError::Field)?;
        let sealed_at_us = r.u64()?;
        let [_, seconds] = r.take()?;
        let build = BuildIdentity {
            era: r.u32()?,
            digest: flagged(r.u8()?, r.take()?)?,
        };
        let mut gauge = || take_gauge(&mut r);
        let headroom = Headroom {
            ram: gauge()?,
            cpu_load: gauge()?,
            iops: gauge()?,
            bandwidth: gauge()?,
            attachments: gauge()?,
            workers: gauge()?,
            recovery: gauge()?,
        };
        let health = optional(&mut r, HEALTH)?;
        let (peers, self_suspect_us, nominations) =
            (take_members(&mut r)?, take_u64(&mut r)?, take_u64(&mut r)?);
        let (producer_missing, recovery_io) = (take_members(&mut r)?, take_gauge(&mut r)?);
        let stated = r.take::<20>()?;
        let len = usize::from(stated[0]);
        let instance = match stated.get(1..1 + len) {
            _ if stated == [0; 20] => None,
            Some(name) if stated[1 + len..] == [0; 20][1 + len..] => {
                let name = std::str::from_utf8(name).ok();
                Some(name.and_then(InstanceId::new).ok_or(ReportError::Field)?)
            }
            _ => return Err(ReportError::Field),
        };
        let detector = Detector {
            peers,
            self_suspect_us,
            nominations,
            clock: optional(&mut r, CLOCK_TRUST)?,
        };
        let entries_refused = take_u64(&mut r)?;
        let other_version_frames = take_u64(&mut r)?;
        let other_version_statuses = take_u64(&mut r)?;
        let unstarted_owners = take_u64(&mut r)?;
        let mut entries: Vec<VolumeEntry> = Vec::with_capacity(count);
        for _ in 0..count {
            let entry = take_entry(&mut r)?;
            if entries.iter().any(|seen| seen.volume == entry.volume) {
                return Err(ReportError::Field);
            }
            entries.push(entry);
        }
        Ok(HostReport {
            schema: SCHEMA,
            writer,
            sequence,
            sealed_at_us,
            host: HostState {
                build,
                headroom,
                health,
                detector,
                producer_missing,
                recovery_io,
                instance,
                entries_refused,
                other_version_frames,
                other_version_statuses,
                unstarted_owners,
            },
            second_owners: take_seconds(&mut r, seconds, &entries)?,
            entries,
        })
    }
    fn take_seconds(
        r: &mut Bytes<'_>,
        count: u8,
        entries: &[VolumeEntry],
    ) -> Result<Vec<SecondOwner>, ReportError> {
        let refused = |refusal| Err(ReportError::SecondOwner(refusal));
        let mut shards: BTreeSet<u32> = entries.iter().map(|entry| entry.shard.get()).collect();
        let mut seconds: Vec<SecondOwner> = Vec::new();
        for _ in 0..count {
            let (entry, ranges, index) = (r.u8()?, r.u8()?, r.u8()?);
            let Some(own) = entries.get(usize::from(entry)) else {
                return refused(SecondOwnerRefusal::Entry);
            };
            match seconds.last() {
                Some(before) if before.entry >= entry => return refused(SecondOwnerRefusal::Order),
                _ if ranges != 2 => return refused(SecondOwnerRefusal::Ranges),
                _ if index != 1 => return refused(SecondOwnerRefusal::Index),
                _ => {}
            }
            let behind = r.take::<{ ENTRY_LEN - VOLUME }>()?;
            let shard = u32::from_be_bytes([behind[0], behind[1], behind[2], behind[3]]);
            if !shards.insert(shard) {
                return refused(SecondOwnerRefusal::Shard);
            }
            let whole = [&own.volume.field()[..], &behind[..]].concat();
            let reading = take_entry(&mut Bytes(&whole))?;
            seconds.push(SecondOwner {
                entry,
                ranges,
                index,
                reading,
            });
        }
        Ok(seconds)
    }
    fn take_entry(r: &mut Bytes<'_>) -> Result<VolumeEntry, ReportError> {
        let volume = VolumeId::from_field(&r.take()?).ok_or(ReportError::Field)?;
        let shard = Shard::new(r.u32()?).ok_or(ReportError::Field)?;
        let role = optional(r, ROLES)?;
        let tenure = match (r.u32()?, r.u32()?) {
            (0, 0) => None,
            (g, a) => Some(
                ShardGeneration::new(g.into())
                    .zip(ActivatedEpoch::new(a))
                    .ok_or(ReportError::Field)?,
            ),
        };
        let (volume_state, serving) = (optional(r, &STATES)?, optional(r, SERVING)?);
        let flags = r.u8()?;
        // Bit 7 and bits 4 and 3, read as one number from the high bit down, name the cause and the class.
        let (load_cause, clock_class) = match (flags >> 7, (flags >> 3) & 3) {
            (0, 0) => (None, None),
            (0, 1) => (Some(LoadCause::Saved), None),
            (0, 2) => (Some(LoadCause::Limit), None),
            (0, _) => (Some(LoadCause::Clock), Some(ClockClass::MissingInput)),
            (_, 0) => (Some(LoadCause::Clock), Some(ClockClass::WriterOrder)),
            (_, 1) => (Some(LoadCause::Clock), Some(ClockClass::Contract)),
            (_, 2) => (Some(LoadCause::Clock), Some(ClockClass::Other)),
            _ => return Err(ReportError::Flag),
        };
        if serving.is_none() && flags & 0x27 != 0 {
            return Err(ReportError::Flag);
        }
        let withdrawal = optional(r, WITHDRAWALS)?;
        let withdrawn = matches!(
            serving,
            Some(serving::State::Withdrawn | serving::State::Closed)
        );
        let paired = withdrawal.is_none_or(|label| {
            withdrawn && FLIPS.contains(&withdrawal_label(label)) == (flags & 4 != 0)
        });
        if !paired {
            return Err(ReportError::Field);
        }
        let refusal = optional(r, REFUSALS)?;
        let (enumeration, watermark) = (r.pick(ENUMERATIONS)?, r.pick(WATERMARKS)?);
        let (report_age_us, own_records) = (take_u64(r)?, flagged(r.u8()?, r.u32()?)?);
        let (checkpoint, checkpoint_age_us) = (r.checkpoint()?, take_u64(r)?);
        if checkpoint.is_none() && checkpoint_age_us.is_some() {
            return Err(ReportError::Field);
        }
        let captures = Captures {
            refused: take_u64(r)?,
            abandoned: take_u64(r)?,
            side_list: flags & 0x40 != 0,
        };
        if captures.side_list && !captures.abandoned.is_some_and(|count| count > 0) {
            return Err(ReportError::Flag);
        }
        let exit = take_exit(r)?;
        let pressure = Pressure {
            frontier: take_gauge(r)?,
            ancestry: take_gauge(r)?,
            quarantine: take_gauge(r)?,
            full: take_gauge(r)?,
        };
        if matches!(pressure.full, Gauge::Known { limit, .. } if limit.get() != HISTORY_RESOURCES) {
            return Err(ReportError::Field);
        }
        let registrants = optional(r, REGISTRANTS)?;
        let hold = optional(r, HOLDS)?;
        let readiness = optional(r, READINESS)?;
        let metadata = optional(r, METADATA)?;
        let load_refusal = optional(r, LOAD_REFUSALS)?;
        if load_cause.is_some() && load_refusal.is_none() {
            return Err(ReportError::Field);
        }
        let (kind, outcome) = (optional(r, KINDS)?, optional(r, OUTCOMES)?);
        let (check, next, store) = (
            optional(r, CHECKS)?,
            optional(r, NEXTS)?,
            optional(r, STORE_CLASSES)?,
        );
        let settled = matches!(
            outcome,
            Some(RecoveryOutcome::Running | RecoveryOutcome::Completed)
        );
        if settled && (check, next, store) != (None, None, None) {
            return Err(ReportError::Field);
        }
        if store.is_some() && check.is_none() {
            return Err(ReportError::Field);
        }
        let (phase, ended) = (optional(r, PHASES)?, optional(r, ENDINGS)?);
        let more = r.u8()?;
        let known = |bit: u8| match (more >> (bit + 4) & 1, more >> bit & 1) {
            (0, 0) => Ok(None),
            (0, _) => Err(ReportError::Flag),
            (_, value) => Ok(Some(value == 1)),
        };
        let (named, roll_due, roll_active, publication_due) =
            (known(0)?, known(1)?, known(2)?, known(3)?);
        let attempts = flagged(r.u8()?, r.u32()?)?;
        let age_us = take_u64(r)?;
        let recovery = Recovery {
            kind,
            outcome,
            check,
            next,
            store,
            attempts,
            age_us,
        };
        let labelled = Recovery {
            attempts: None,
            ..recovery
        } != Recovery::UNAVAILABLE;
        if kind.is_none() && labelled {
            return Err(ReportError::Field);
        }
        let times = RecoveryTimes {
            loaded_us: take_u64(r)?,
            live_us: take_u64(r)?,
            first_hit_us: take_u64(r)?,
            retained_us: take_u64(r)?,
            fill_us: take_u64(r)?,
        };
        let live = times.live_us.or(times.retained_us);
        let before = |early: Option<u64>, later: Option<u64>| match (early, later) {
            (Some(early), Some(later)) => early <= later,
            _ => true,
        };
        let retained = match (times.live_us, times.retained_us) {
            (Some(live), Some(retained)) => live == retained,
            _ => true,
        };
        let ordered = before(times.loaded_us, live)
            && before(live, times.first_hit_us)
            && before(live, times.fill_us);
        if !(ordered && retained) {
            return Err(ReportError::Field);
        }
        let counted = |count: u32| (count != u32::MAX).then_some(u64::from(count));
        let (retention, witness) = match (r.u8()?, r.take::<{ RETENTION - 1 }>()?) {
            (0, rest) if rest == [0; RETENTION - 1] => (None, None),
            (first @ (1 | 3), rest) => {
                let mut rest = Bytes(&rest);
                let first_damage = optional(&mut rest, DAMAGES)?;
                let (installed, omitted, expired) = (rest.u32()?, rest.u32()?, rest.u32()?);
                let suffix_wide = counted(rest.u32()?);
                let retention = Retention {
                    first_damage,
                    installed: counted(installed),
                    omitted: counted(omitted),
                    expired: counted(expired),
                    held_units: rest.u64()?,
                    failed_units: rest.u32()?,
                    unread_units: rest.u32()?,
                    disputed_units: None,
                    disputed_blocks: None,
                    suffix_damage: rest.u32()?,
                    suffix_tails: rest.u32()?,
                    suffix_dropped: rest.u64()?,
                    suffix_unread: rest.u64()?,
                    suffix_wide,
                    slot_superseded: rest.u64()?,
                    slot_withheld: rest.u64()?,
                };
                let (failed, unread) = (retention.failed_units, retention.unread_units);
                let consistent = match retention.first_damage {
                    None => failed == 0 && unread == 0,
                    Some(Damage::Content) => true,
                    Some(Damage::Unread) => unread != 0,
                    Some(_) => failed != 0,
                };
                if !consistent {
                    return Err(ReportError::Field);
                }
                (Some(retention), (first == 3).then_some(true))
            }
            _ => return Err(ReportError::Flag),
        };
        let suffix = Backlog {
            blocks: take_gauge(r)?,
            flush_lag_us: take_u64(r)?,
        };
        let empty = matches!(suffix.blocks, Gauge::Known { used: 0, .. });
        if empty && suffix.flush_lag_us.is_some_and(|lag| lag > 0) {
            return Err(ReportError::Field);
        }
        let recovery_io = RecoveryIo {
            peak: take_gauge(r)?,
            saturated: take_u64(r)?,
        };
        let attaches = take_gauge(r)?;
        let store = StoreOutcomes {
            unknown: take_u64(r)?,
            unavailable: take_u64(r)?,
            refused: take_u64(r)?,
            log: take_u64(r)?,
        };
        let coverage = Coverage {
            saturated: take_gauge(r)?,
            largest: take_gauge(r)?,
        };
        let invalidations = take_gauge(r)?;
        let (read_defects, served) = (take_u64(r)?, take_u64(r)?);
        let absent_pairs = take_u64(r)?;
        let ended_exit = take_ended_exit(r)?;
        let disputed = [r.take()?, r.take()?].map(u16::from_be_bytes);
        let retention = match retention {
            Some(kept) => {
                let [disputed_units, disputed_blocks] =
                    disputed.map(|count| (count != u16::MAX).then_some(count));
                let above = disputed_units
                    .is_some_and(|count| u32::from(count) > kept.unread_units)
                    || disputed_blocks.is_some_and(|count| u64::from(count) > kept.suffix_unread);
                if above {
                    return Err(ReportError::Field);
                }
                Some(Retention {
                    disputed_units,
                    disputed_blocks,
                    ..kept
                })
            }
            None if disputed == [0, 0] => None,
            None => return Err(ReportError::Flag),
        };
        let (missed, evicted) = (take_u64(r)?, take_u64(r)?);
        let reports_late = flagged(r.u8()?, r.u32()?)?;
        let known = |count: u8| (count != u8::MAX).then_some(count);
        let (read_errors, write_errors) = (known(r.u8()?), known(r.u8()?));
        let wide = |count: u32| (count != u32::MAX).then_some(count);
        let (read_failed, write_failed) = (wide(r.u32()?), wide(r.u32()?));
        let holds_refused = wide(r.u32()?);
        let (members, free_slots) = (wide(r.u32()?), wide(r.u32()?));
        let level = |byte: Option<u8>, count: Option<u32>| match (byte, count) {
            (Some(byte), Some(count)) => u32::from(byte) == count.min(254),
            _ => true,
        };
        if !(level(read_errors, read_failed) && level(write_errors, write_failed)) {
            return Err(ReportError::Field);
        }
        let free_units = take_gauge(r)?;
        let slots_floor = match r.u8()? {
            0x00 => None,
            0x10 => Some(false),
            0x11 => Some(true),
            _ => return Err(ReportError::Flag),
        };
        let connect_us = take_u64(r)?;
        let (journal, class) = (wide(r.u32()?), wide(r.u32()?));
        let (slots, runs) = (wide(r.u32()?), wide(r.u32()?));
        let (retired, client) = (wide(r.u32()?), wide(r.u32()?));
        let (other, fills_waiting) = (wide(r.u32()?), wide(r.u32()?));
        let store_silent = wide(r.u32()?);
        let over = [r.u64()?, r.u64()?, r.u64()?, r.u64()?];
        let grown = r.u64()?;
        let present = r.u8()?;
        let exceeded = match (present % 2, over) {
            (
                1,
                [
                    volume_iops_us,
                    volume_throughput_us,
                    instance_iops_us,
                    instance_throughput_us,
                ],
            ) => Some(Exceeded {
                volume_iops_us,
                volume_throughput_us,
                instance_iops_us,
                instance_throughput_us,
            }),
            (_, [0, 0, 0, 0]) => None,
            _ => return Err(ReportError::Flag),
        };
        let grown_bytes = match (present / 2, grown) {
            (1, grown) => Some(grown),
            (0, 0) => None,
            _ => return Err(ReportError::Flag),
        };
        let (unanswered, busy) = (wide(r.u32()?), wide(r.u32()?));
        let (peer, table) = (wide(r.u32()?), wide(r.u32()?));
        let (reads, deadline) = (wide(r.u32()?), wide(r.u32()?));
        let followers = wide(r.u32()?);
        Ok(VolumeEntry {
            volume,
            shard,
            role,
            tenure,
            volume_state,
            serving,
            withheld: flags & 1 != 0,
            quarantine: flags & 2 != 0,
            flip: flags & 4 != 0,
            spent: flags & 0x20 != 0,
            withdrawal,
            refusal,
            enumeration,
            watermark,
            report_age_us,
            own_records,
            checkpoint,
            checkpoint_age_us,
            captures,
            exit,
            ended_exit,
            witness,
            pressure,
            registrants,
            hold,
            readiness,
            metadata,
            load_refusal,
            load_cause,
            clock_class,
            recovery,
            phase,
            ended,
            named,
            roll_due,
            roll_active,
            publication_due,
            times,
            retention,
            suffix,
            recovery_io,
            attaches,
            store,
            coverage,
            invalidations,
            read_defects,
            served,
            absent_pairs,
            missed,
            evicted,
            reports_late,
            read_errors,
            write_errors,
            read_failed,
            write_failed,
            holds_refused,
            holdings: Holdings {
                members,
                free_slots,
                free_units,
                slots_floor,
            },
            connect_us,
            put_refusals: PutRefusals {
                journal,
                class,
                slots,
                runs,
                retired,
                client,
                other,
            },
            fills_waiting,
            store_silent,
            exceeded,
            grown_bytes,
            unanswered,
            get_refusals: GetRefusals {
                busy,
                peer,
                table,
                reads,
                deadline,
                followers,
            },
        })
    }
    fn take_exit(r: &mut Bytes<'_>) -> Result<Option<Exit>, ReportError> {
        match (optional(r, EXITS)?, r.take::<16>()?) {
            (None, operation) => (operation == [0; 16])
                .then_some(None)
                .ok_or(ReportError::Flag),
            (Some(status), operation) => {
                let operation = ExitOperation::new(operation).ok_or(ReportError::Field)?;
                Ok(Some(Exit { operation, status }))
            }
        }
    }
    fn take_ended_exit(r: &mut Bytes<'_>) -> Result<Option<EndedExit>, ReportError> {
        let status = optional(r, EXITS)?;
        let operation = r.take::<16>()?;
        let (g, a) = (r.u32()?, r.u32()?);
        let withdrawal = optional(r, WITHDRAWALS)?;
        let Some(status) = status else {
            let zero = operation == [0; 16] && (g, a) == (0, 0) && withdrawal.is_none();
            return zero.then_some(None).ok_or(ReportError::Flag);
        };
        let operation = ExitOperation::new(operation).ok_or(ReportError::Field)?;
        let tenure = ShardGeneration::new(g.into())
            .zip(ActivatedEpoch::new(a))
            .ok_or(ReportError::Field)?;
        let ahead = matches!(
            status,
            ExitStatus::Received | ExitStatus::Draining | ExitStatus::Resumed(_)
        );
        if ahead {
            return Err(ReportError::Field);
        }
        Ok(Some(EndedExit {
            exit: Exit { operation, status },
            tenure,
            withdrawal,
        }))
    }
}

/// The offset of the first entry.
const ENTRY: usize = HEADER_LEN + HOST_LEN;
/// The offset of the host part's health label.
const HEALTH_AT: usize = 204;
const CLOCK_AT: usize = 294;
/// The flag and zero bytes of the header and host part: the zero byte, the digest flag and the gauge flags.
const HOST: [usize; 18] = [
    47, 52, 85, 102, 119, 136, 153, 170, 187, 204, 205, 222, 231, 240, 257, 294, 295, 304,
];
/// The label and flag bytes of an entry, from its start: role, the seven label bytes, the flags of the Report age,
/// own-record count, checkpoint, checkpoint age and capture counts, the exit code and the four gauge flags; then the
/// twelve label bytes and the second flags byte of the recovery part, the flags of the attempt count, the age and
/// the five times, the retention flag and its first-damage label, and the flags of the remaining gauges and counts.
const LABELS: [usize; 61] = [
    26, 35, 36, 37, 38, 39, 40, 41, 42, 51, 56, 77, 86, 95, 104, 121, 138, 155, 172, 189, 190, 191,
    192, 193, 194, 195, 196, 197, 198, 199, 200, 201, 202, 207, 216, 225, 234, 243, 252, 261, 262,
    335, 352, 361, 378, 387, 404, 413, 422, 431, 440, 457, 474, 491, 500, 509, 518, 543, 548, 557,
    566,
];

/// REPORT-AUTHENTICATED and REPORT-BOUNDED: a flipped bit refuses with `Magic`, `Schema` or `Length` in the header
/// bytes those checks read and with `Tag` everywhere else; a zero writer host or boot refuses with `Writer` before
/// the key lookup; a wrong key, the host key in place of its report key, a length off by one, a count above
/// `MAX_ENTRIES` and an oversized buffer refuse at the reader; a retagged body decodes only to the bytes its
/// encoder produces, and each field rule refuses with its own error; the report key authenticates no assignment;
/// a writer from `Writer::new` seals sequence 1 under a fresh boot; an empty report seals at its minimum length;
/// the writer paces on its elapsed clock, whatever the wall stamp, and refuses too many entries, an early seal, an
/// exhausted sequence or due time without changing state, and any value the decoder would refuse or alter.
#[test]
fn mac_and_bounds() {
    let (state, entries) = owner_serving();
    let bytes = sealed(1, &state, &entries);
    let report_key = ReportKey::derive(&KEY);
    assert_ne!(report_key.0, KEY);
    let mut created = Writer::new(host(WRITER_HOST), &KEY, PERIOD).unwrap();
    assert_eq!(
        created.key.0, report_key.0,
        "the writer holds the derived key"
    );
    let first = created.seal(&state, &entries, SEALED, 0).unwrap();
    let first = Reader::default().accept(&first, key_of).unwrap();
    assert_eq!((first.sequence, first.writer.host), (1, host(WRITER_HOST)));
    let again = Writer::new(host(WRITER_HOST), &KEY, PERIOD).unwrap();
    assert!(first.writer.boot != [0; 16] && again.envelope.id.boot != first.writer.boot);
    let assignment = crate::failover::assignment_tests::sample()
        .sign(&KEY)
        .unwrap();
    assert!(assignment::verify(&assignment, &KEY).is_ok());
    assert_eq!(
        assignment::verify(&assignment, &report_key.0),
        Err(AssignmentError::Tag),
        "a verifier's key authenticates no assignment"
    );
    let host_keyed = Reader::default().accept(&bytes, |_| Some(ReportKey(KEY)));
    assert_eq!(host_keyed, Err(ReportError::Tag));
    for at in 0..bytes.len() {
        let mut flipped = bytes.clone();
        flipped[at] ^= 1;
        let expected = match at {
            0..4 => ReportError::Magic,
            4 => ReportError::Schema { found: 0x0110 },
            5 => ReportError::Schema { found: 17 },
            _ if at == HEADER_LEN - 2 || at == HEADER_LEN - 1 => ReportError::Length,
            _ => ReportError::Tag,
        };
        let refused = Reader::default().accept(&flipped, key_of);
        assert_eq!(refused, Err(expected), "offset {at}");
    }
    for (at, len) in [(6, 8), (14, 16)] {
        for retag in [false, true] {
            let mut zeroed = bytes.clone();
            zeroed[at..at + len].fill(0);
            let zeroed = if retag { retagged(zeroed) } else { zeroed };
            let calls = Cell::new(0);
            let refused = Reader::default().accept(&zeroed, |_| {
                calls.set(calls.get() + 1);
                Some(ReportKey::derive(&KEY))
            });
            assert_eq!((refused, calls.get()), (Err(ReportError::Writer), 0));
        }
    }
    let wrong = Reader::default().accept(&bytes, |_| Some(ReportKey([0x5B; 32])));
    assert_eq!(wrong, Err(ReportError::Tag));
    let mut longer = bytes.clone();
    longer.push(0);
    for resized in [&bytes[..bytes.len() - 1], &longer[..]] {
        let refused = Reader::default().accept(resized, key_of);
        assert_eq!(refused, Err(ReportError::Length));
    }
    for count in [2, MAX_ENTRIES as u8 + 1] {
        let mut counted = bytes.clone();
        counted[HEADER_LEN - 2] = count;
        let refused = Reader::default().accept(&retagged(counted), key_of);
        assert_eq!(refused, Err(ReportError::Length));
    }
    let mut oversized = bytes.clone();
    oversized.resize(MAX_LEN + 1, 0xEE);
    let refused = Reader::default().accept(&oversized, key_of);
    assert_eq!(refused, Err(ReportError::Length));

    let full: Vec<VolumeEntry> = (0..=MAX_ENTRIES)
        .map(|at| VolumeEntry {
            volume: volume(&format!("vol-{at:x}")),
            ..entries[0]
        })
        .collect();
    let mut w = writer(1);
    let refused = w.seal(&state, &full, 0, 0);
    assert_eq!(refused, Err(SealError::Entries));
    let mut counted = body(&writer(1), &state, &full, SEALED);
    counted.extend([0; TAG_LEN]);
    assert_eq!(Some(counted.len()), report_len(MAX_ENTRIES + 1, SCHEMA));
    let calls = Cell::new(0);
    let refused = Reader::default().accept(&retagged(counted), |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Length), 0),
        "the reader's entry cap"
    );
    let largest = w.seal(&state, &full[..MAX_ENTRIES], 0, 0).unwrap();
    assert_eq!(Some(largest.len()), report_len(MAX_ENTRIES, SCHEMA));
    let mut reader = Reader::default();
    assert_eq!(
        reader.accept(&largest, key_of).unwrap().entries.len(),
        MAX_ENTRIES
    );
    let refused = w.seal(&state, &entries, u64::MAX, PERIOD.get() - 1);
    assert_eq!(
        refused,
        Err(SealError::Early),
        "a wall-clock step paces nothing"
    );
    assert_eq!(
        w.seal(&state, &full, 0, PERIOD.get() - 1),
        Err(SealError::Early),
        "an early seal of too many entries refuses as early"
    );
    let next = w.seal(&state, &entries, 0, PERIOD.get()).unwrap();
    assert_eq!(reader.accept(&next, key_of).unwrap().sequence, 2);
    let empty = w.seal(&state, &[], 0, 2 * PERIOD.get()).unwrap();
    assert_eq!(empty.len(), HEADER_LEN + HOST_LEN + TAG_LEN);
    let empty = reader.accept(&empty, key_of).unwrap();
    assert_eq!((empty.sequence, empty.entries.len()), (3, 0));
    let refused = writer(u64::MAX).seal(&state, &entries, 0, 0);
    assert_eq!(refused, Err(SealError::Exhausted));
    let mut late = writer(1);
    let refused = late.seal(&state, &entries, 0, u64::MAX);
    assert_eq!(
        refused,
        Err(SealError::Exhausted),
        "the due time does not fit"
    );
    assert_eq!((late.envelope.next, late.envelope.next_due), (1, 0));

    let over = VolumeEntry {
        pressure: Pressure {
            full: Gauge::Known {
                used: 5,
                limit: NonZeroU64::new(4).unwrap(),
            },
            ..entries[0].pressure
        },
        ..entries[0]
    };
    for refused in [&[over][..], &[entries[0], entries[0]]] {
        let mut refusing = writer(1);
        let sealed = refusing.seal(&state, refused, 7, 0);
        assert_eq!(sealed, Err(SealError::Field(ReportError::Field)));
        let kept = &refusing.envelope;
        assert_eq!(
            (kept.next, kept.next_due, kept.sealed_at_us),
            (1, 0, 0),
            "a body the decoder refuses advances nothing"
        );
    }
    let mut forged = body(&writer(1), &state, &[entries[0], entries[0]], SEALED);
    forged.extend([0; TAG_LEN]);
    let refused = Reader::default().accept(&retagged(forged), key_of);
    assert_eq!(refused, Err(ReportError::Field));

    let contract = contract();
    let fixture = |case: &str| unhex(contract["cases"][case]["bytes"].as_str().unwrap());
    let (full, bare) = (fixture("owner-serving"), fixture("standby-unavailable"));
    for case in [&full, &bare] {
        let body_len = case.len() - TAG_LEN;
        for at in 0..body_len {
            for mask in [0x01, 0x80, 0xFF] {
                let bytes = edited(case, |bytes| bytes[at] ^= mask);
                if let Ok(report) = Reader::default().accept(&bytes, key_of) {
                    assert_eq!(encoded(&report), bytes[..body_len], "{at} {mask}");
                }
            }
        }
    }
    let u64_at = |at: usize, value: u64| {
        move |b: &mut [u8]| b[at..at + 8].copy_from_slice(&value.to_be_bytes())
    };
    let (full, bare) = (&full[..], &bare[..]);
    let rules: [(&[u8], Edit, ReportError); 49] = [
        (
            full,
            Box::new(|b| b[HEADER_LEN - 1] = 1),
            ReportError::Length,
        ),
        (full, Box::new(u64_at(30, 0)), ReportError::Field),
        (full, Box::new(|b| b[52] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[53] = 1), ReportError::Flag),
        (full, Box::new(|b| b[85] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[86] = 1), ReportError::Flag),
        (full, Box::new(u64_at(94, 0)), ReportError::Field),
        (full, Box::new(u64_at(86, u64::MAX)), ReportError::Field),
        (
            full,
            Box::new(|b| b[ENTRY..ENTRY + 22].fill(0xFF)),
            ReportError::Field,
        ),
        (
            full,
            Box::new(|b| b[ENTRY + 22..ENTRY + 26].fill(0)),
            ReportError::Field,
        ),
        (
            full,
            Box::new(|b| b[ENTRY + 27..ENTRY + 31].fill(0)),
            ReportError::Field,
        ),
        (full, Box::new(|b| b[ENTRY + 34] = 1), ReportError::Field),
        (full, Box::new(|b| b[ENTRY + 34] = 5), ReportError::Field),
        (
            full,
            Box::new(|b| b[ENTRY + 31..ENTRY + 35].fill(0xFF)),
            ReportError::Field,
        ),
        (bare, Box::new(|b| b[ENTRY + 37] = 0x40), ReportError::Flag),
        (full, Box::new(|b| b[ENTRY + 37] = 0x80), ReportError::Field),
        (full, Box::new(|b| b[ENTRY + 37] = 0x98), ReportError::Flag),
        (bare, Box::new(|b| b[ENTRY + 37] = 0x20), ReportError::Flag),
        (full, Box::new(|b| b[ENTRY + 37] = 0x08), ReportError::Field),
        (bare, Box::new(|b| b[ENTRY + 37] = 1), ReportError::Flag),
        (bare, Box::new(|b| b[ENTRY + 43] = 1), ReportError::Flag),
        (full, Box::new(|b| b[ENTRY + 51] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[ENTRY + 77] = 1), ReportError::Field),
        (bare, Box::new(|b| b[ENTRY + 105] = 1), ReportError::Flag),
        (
            full,
            Box::new(|b| b[ENTRY + 105..ENTRY + 121].fill(0)),
            ReportError::Field,
        ),
        (full, Box::new(|b| b[ENTRY + 121] = 2), ReportError::Flag),
        (full, Box::new(|b| b[HEALTH_AT] = 3), ReportError::Flag),
        (full, Box::new(|b| b[CLOCK_AT] = 3), ReportError::Flag),
        (full, Box::new(|b| b[CLOCK_AT + 1] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[CLOCK_AT + 9] = 1), ReportError::Flag),
        (full, Box::new(|b| b[CLOCK_AT + 10] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[CLOCK_AT + 18] = 1), ReportError::Flag),
        (bare, Box::new(|b| b[223] = 1), ReportError::Flag),
        (full, Box::new(u64_at(241, 2)), ReportError::Field),
        (full, Box::new(u64_at(258, u64::MAX)), ReportError::Field),
        (full, Box::new(|b| b[ENTRY + 201] = 0x01), ReportError::Flag),
        (full, Box::new(|b| b[ENTRY + 202] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[ENTRY + 206] = 1), ReportError::Flag),
        (full, Box::new(|b| b[ENTRY + 194] = 0), ReportError::Field),
        (full, Box::new(|b| b[ENTRY + 196] = 1), ReportError::Field),
        (bare, Box::new(|b| b[ENTRY + 207] = 1), ReportError::Field),
        (full, Box::new(|b| b[ENTRY + 261] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[ENTRY + 270] = 1), ReportError::Flag),
        (bare, Box::new(|b| b[ENTRY + 262] = 1), ReportError::Flag),
        (full, Box::new(|b| b[ENTRY + 262] = 6), ReportError::Flag),
        (full, Box::new(|b| b[ENTRY + 262] = 0), ReportError::Field),
        (
            full,
            Box::new(u64_at(ENTRY + 336, u64::MAX)),
            ReportError::Field,
        ),
        (full, Box::new(|b| b[ENTRY + 500] = 2), ReportError::Flag),
        (bare, Box::new(|b| b[ENTRY + 508] = 1), ReportError::Flag),
    ];
    for (at, (case, edit, error)) in rules.into_iter().enumerate() {
        let refused = Reader::default().accept(&edited(case, edit), key_of);
        assert_eq!(refused, Err(error), "rule {at}");
    }

    // Every pair of edits to the label, flag and checked value bytes of one entry, and random edits of up to three
    // bytes past the magic and schema of sealed bodies: the accepted report or the first error equals the
    // field-by-field decoder's, so the check mask keeps the decoder's order.
    let (state, entries) = owner_serving();
    let kinds = [
        entries[0],
        standby_unavailable().1[0],
        replacement_restarting().1[0],
    ];
    let compare = |bytes: Vec<u8>, case: &str| {
        let bytes = retagged(bytes);
        let expected = field_by_field::decode_body(&bytes[..bytes.len() - TAG_LEN]);
        assert_eq!(Reader::default().accept(&bytes, key_of), expected, "{case}");
    };
    let checked = LABELS.iter().chain(&[
        0, 25, 34, 50, 55, 60, 85, 94, 103, 120, 129, 137, 206, 215, 224, 266, 270, 274, 275, 278,
        343, 351, 412, 508, 510, 525, 529, 533, 576, 580, 593, 610,
    ]);
    // Three more edits write the flip bit and the codes of `unverified` and `suspend`. Each kind then pairs each
    // label with every serving, flag and refusal byte, and the withdrawn kind pairs it with the flip bit.
    let code = |label| {
        let at = WITHDRAWALS.iter().position(|&listed| listed == label);
        at.expect("a listed label") as u8 + 1
    };
    let no_flip =
        [Withdrawal::Unverified, Withdrawal::Suspend].map(|label| (ENTRY + 38, code(label)));
    let edits: Vec<(usize, u8)> = checked
        .flat_map(|&at| [0, 1, 2, u8::MAX].map(|value| (ENTRY + at, value)))
        .chain([(ENTRY + 37, 4)])
        .chain(no_flip)
        .collect();
    for (kind, entry) in kinds.iter().enumerate() {
        let body = sealed(1, &state, &[*entry]);
        for (first, &(a, x)) in edits.iter().enumerate() {
            for &(b, y) in &edits[first + 1..] {
                let mut bytes = body.clone();
                (bytes[a], bytes[b]) = (x, y);
                compare(bytes, &format!("kind {kind} {a}={x} {b}={y}"));
            }
        }
    }
    let bodies: Vec<Vec<u8>> = [2usize, 5]
        .iter()
        .map(|&count| {
            let mixed: Vec<VolumeEntry> = (0..count)
                .map(|at| VolumeEntry {
                    volume: volume(&format!("vol-{:x}", 0xa + at)),
                    ..kinds[at % kinds.len()]
                })
                .collect();
            sealed(1, &state, &mixed)
        })
        .collect();
    let mut seed = 0x2545_F491_4F6C_DD1D_u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for case in 0..20_000 {
        let mut bytes = bodies[case % bodies.len()].clone();
        let body_len = bytes.len() - TAG_LEN;
        let count = (body_len - ENTRY) / ENTRY_LEN;
        for _ in 0..=next() % 3 {
            let at = match next() % 3 {
                0 => 6 + next() as usize % (body_len - 6),
                1 => HOST[next() as usize % HOST.len()],
                _ => {
                    ENTRY
                        + next() as usize % count * ENTRY_LEN
                        + LABELS[next() as usize % LABELS.len()]
                }
            };
            bytes[at] = match next() % 4 {
                0 => (next() % 4) as u8,
                1 => u8::MAX,
                2 => bytes[at] ^ 1 << (next() % 8),
                _ => next() as u8,
            };
        }
        compare(bytes, &format!("case {case}"));
    }
}

/// A report checks each entry's own fields before it compares the entry's volume with the earlier entries', so the
/// first failing check in layout order is the one reported. Two entries that name one volume refuse with `Field`
/// at the second entry's volume comparison; when the second entry's role byte is also one past its table, that
/// byte's `Flag` comes first. A reader that compared the volume before decoding the entry would return `Field` for
/// both bodies.
#[test]
fn a_repeated_volume_refuses_after_the_entry_s_own_checks() {
    let (state, entries) = owner_serving();
    let body = body(&writer(1), &state, &[entries[0], entries[0]], SEALED);
    let accept = |body: &[u8]| {
        let mut bytes = body.to_vec();
        bytes.extend([0; TAG_LEN]);
        Reader::default().accept(&retagged(bytes), key_of)
    };
    assert_eq!(accept(&body), Err(ReportError::Field));
    let role = ENTRY + ENTRY_LEN + 26;
    assert_eq!(body[role], body[ENTRY + 26], "the second entry's role byte");
    let mut past = body.clone();
    past[role] = ROLES.len() as u8 + 1;
    assert_eq!(accept(&past), Err(ReportError::Flag));
}

type Snapshot = (
    [usize; 2],
    std::collections::BTreeMap<StoreKey, usize>,
    crate::storage::VolumeReport,
    crate::net::OwnerReport,
    crate::net::PutReport,
    AuthorityReport,
    [u64; 2],
    [usize; 4],
);

fn snapshot(scene: &Scene<'_, '_>, store: &Shared, keys: &[StoreKey; 2]) -> Snapshot {
    let sim = store.0.borrow();
    let control = &scene.control;
    (
        keys.each_ref().map(|key| sim.commit_count(key)),
        sim.replied.clone(),
        scene.owner.volume_report(),
        scene.owner.report(),
        scene.owner.put_report(),
        scene.owner.authority_report(),
        [control.logged(), control.capture().accepted],
        [
            control.driver_calls(),
            control.accepted(Operation::Read),
            control.accepted(Operation::Write),
            control.pending(),
        ],
    )
}

/// REPORTS-CONFER-NO-AUTHORITY: producing, sealing and accepting reports, including foreign reports that name the
/// owner's shard under a later owner or a flipped standby, and a reconciler status that rows the shard as cold,
/// leaves the owner's reports and authority and the device double's command counters unchanged, and the report
/// module's lines other than whole-line comments, its status files included, name no write path and no `Reconciler`
/// handle, which a handle planted in the status builder shows. The loop holds no store handle, so the store double's
/// commits and replies stay unchanged with it; one store write and one authority event afterwards each change the
/// snapshot, so the snapshot detects both kinds of change.
#[test]
fn report_grants_no_authority() {
    scene(&[], |mut scene| {
        serve_at(&mut scene, 3, 1);
        let token = token(&scene);
        let store = Shared::new();
        let mut client = crate::storage::store_tests::client(&store);
        let record = shard_at(token, 3, token.epoch.get() / 2);
        let shard = client.create_shard(record).unwrap();
        let key = StoreKey::Volume(volume("vol-0a"));
        let own = client
            .create(key, volume_record("vol-0a", VolumeState::Active))
            .unwrap();
        let binding = Some((record.owner, token.exhid));
        let now = scene.turn * 100;
        let owner = &mut scene.owner;
        owner.observe_shard_view(volume("vol-0a"), Some(&shard), Some(&own), binding, now);
        let keys = [StoreKey::Shard(record.shard), key];
        let before = snapshot(&scene, &store, &keys);
        let (state, _) = owner_serving();
        let mut writer = fixed(host(1), BOOT, 1);
        let mut foreign = fixed(host(2), BOOT, 1);
        let mut reader = Reader::default();
        // A filled driver part on alternate cycles, beside the empty one: every part present, the recovery status
        // before any attempt included. Its count of unanswered commands reads 1, so a producer that acted on a
        // count above zero would change the snapshot.
        let filled = Observed {
            enumeration: Enumeration::Matches,
            alarm: Some(crate::storage::store::Alarm::Clear),
            store: Some(crate::storage::store::Tally::default()),
            store_silent: Some(0),
            recovery: Some(RecoveryStatus::NO_ATTEMPT),
            captures: Captures {
                refused: Some(0),
                abandoned: Some(0),
                side_list: false,
            },
            quarantine: Gauge::known(0, 3),
            publication_due: Some(false),
            roll_due: Some(false),
            roll_active: Some(false),
            spent: false,
            unanswered: Some(1),
        };
        for cycle in 0..64 {
            let at = cycle * PERIOD.get();
            let observed = [Observed::UNAVAILABLE, filled][(cycle % 2) as usize];
            let entry = scene.owner.report_entry(at, &observed).unwrap();
            let sealed = writer.seal(&state, &[entry], at, at).unwrap();
            assert_eq!(reader.accept(&sealed, key_of).unwrap().entries, [entry]);
            let claimed = VolumeEntry {
                volume: entry.volume,
                shard: entry.shard,
                ..owner_serving().1[0]
            };
            let later = VolumeEntry {
                role: Some(RecordedRole::Owner),
                tenure: Some((
                    ShardGeneration::new(4).unwrap(),
                    ActivatedEpoch::new(2).unwrap(),
                )),
                exit: Some(Exit {
                    operation: operation(9),
                    status: ExitStatus::Exited,
                }),
                watermark: Watermark::Clear,
                recovery: Recovery {
                    kind: Some(RecoveryKind::Takeover),
                    outcome: Some(RecoveryOutcome::Completed),
                    ..claimed.recovery
                },
                named: Some(false),
                ..claimed
            };
            let flipped = VolumeEntry {
                volume: volume("vol-0b"),
                role: Some(RecordedRole::Standby),
                serving: Some(serving::State::Withdrawn),
                withdrawal: Some(Withdrawal::Flipped),
                named: Some(true),
                ..claimed
            };
            let sealed = foreign.seal(&state, &[later, flipped], at, at).unwrap();
            reader.accept(&sealed, key_of).unwrap();
        }
        // A sealed reconciler status that rows the owner's shard as cold, as if a replacement served it.
        let mut part = status::tests::sample(1, 0);
        part.rows = vec![status::ExceptionRow {
            shard: record.shard,
            class: status::Class::Cold,
            standby: status::Standby::Past,
            age_us: 1,
        }];
        let sealed = status::tests::sealed(&[part.clone()]);
        let accepted = status::StatusReader::default().accept(&sealed, status::tests::key_of);
        assert_eq!(accepted.unwrap().zones, [part]);
        assert_eq!(snapshot(&scene, &store, &keys), before);
        client
            .replace(&own, volume_record("vol-0a", VolumeState::Retired))
            .unwrap();
        let written = snapshot(&scene, &store, &keys);
        assert_ne!(written, before, "a store write changes the snapshot");
        let withdraw = crate::failover::serving::Event::Withdraw(Cause::Planned);
        scene.owner.authority_event(withdraw, now);
        assert_ne!(
            snapshot(&scene, &store, &keys),
            written,
            "an authority event changes it"
        );
    });
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = vec![(
        "failover/report.rs".to_owned(),
        include_str!("../report.rs").to_owned(),
    )];
    crate::oracle::guard_tests::sources(&root, &root.join("failover/report"), &mut sources);
    sources.retain(|(path, _)| !test_source(path));
    let recovery = "failover/report/recovery.rs";
    for child in [recovery, "failover/report/observed.rs"] {
        assert!(
            sources.iter().any(|(path, _)| path == child),
            "{child} is scanned"
        );
    }
    for status in ["mod.rs", "part.rs", "build.rs", "events.rs", "codec.rs"] {
        let path = format!("failover/report/status/{status}");
        assert!(sources.iter().any(|(held, _)| *held == path), "{path}");
    }
    assert_eq!(write_paths(&sources), []);
    let found = PLANTS.map(|plant| {
        let planted: Vec<(String, String)> = sources
            .iter()
            .filter(|(path, _)| path == recovery)
            .map(|(path, text)| (path.clone(), format!("{text}\n{plant}")))
            .collect();
        write_paths(&planted)
    });
    assert_eq!(found, PLANTS.map(|_| vec![(recovery.to_owned(), "Device")]));
    let build = "failover/report/status/build.rs";
    let planted: Vec<(String, String)> = sources
        .iter()
        .filter(|(path, _)| path == build)
        .map(|(path, text)| (path.clone(), format!("{text}\n{RECONCILER_PLANT}")))
        .collect();
    assert_eq!(write_paths(&planted), [(build.to_owned(), "Reconciler")]);
}

/// A status source that takes the reconciler's handle and retires a volume through `Reconciler::retire`, an entry
/// point no gate guards and whose call matches no write spelling, so the guard must report the handle itself.
const RECONCILER_PLANT: &str = "fn planted<S: Store, L: WatermarkLog>(reconciler: &mut Reconciler<S, L>, shard: Shard, volume: VolumeId) {\n    let _ = reconciler.retire(shard, volume);\n}\n";

/// Inside a block comment or string literal, `//` leaves the closing delimiter active, so the guard must report the
/// `Device` use in the following function signature.
const PLANTS: [&str; 3] = [
    "// Device\nfn planted(_: &mut dyn Device) {}\n",
    "/*\n// */\nfn planted(_: &mut dyn Device) {}\n",
    "const PLANTED: &str = \"\n// \";\nfn planted(_: &mut dyn Device) {}\n",
];

fn write_paths(sources: &[(String, String)]) -> Vec<(String, &'static str)> {
    const SPELLINGS: [&str; 16] = [
        "Client",
        "Write::",
        "submit",
        "authority_event",
        "Event::",
        "Retirement",
        "Disk",
        "&mut self.volume",
        "StandbyGate",
        "OperatorRelease",
        "Provider",
        "ControlPlane",
        "take_over",
        "bump(",
        "designate",
        ".run(",
    ];
    const HANDLES: [&str; 4] = ["Device", "LocalRecords", "LocalSource", "Reconciler"];
    let mut found = Vec::new();
    for (path, text) in sources {
        let code: Vec<&str> = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .collect();
        let code = code.join("\n");
        let tokens = crate::oracle::guard_tests::tokens(text);
        for spelling in SPELLINGS
            .into_iter()
            .filter(|spelling| code.contains(spelling))
        {
            found.push((path.clone(), spelling));
        }
        for handle in HANDLES.into_iter().filter(|handle| tokens.contains(handle)) {
            found.push((path.clone(), handle));
        }
    }
    found
}

/// The non-test sources that name `HostReport` or `VolumeEntry`, each by its path from the workspace's root: the
/// report module, the readers that take a candidate host, its headroom or its entries from an accepted report, the
/// owner that builds an entry, the population proofs that build a candidate's report, the host agent and link that
/// build and carry a host's entries, the standby's wait that builds its own entry, the deploy gate and its phase,
/// which grade admitted actions from accepted reports, and the reconciler's renderer, which prints the report that
/// its word `report` accepted.
const READERS: [&str; 21] = [
    "crates/kestrike/src/failover/report.rs",
    "crates/kestrike/src/failover/report/status/build.rs",
    "crates/kestrike/src/failover/standbys.rs",
    "crates/kestrike/src/failover/standbys/population_kani.rs",
    "crates/kestrike/src/failover/loss.rs",
    "crates/kestrike/src/failover/loss_kani.rs",
    "crates/kestrike/src/failover/reconcile.rs",
    "crates/kestrike/src/net/owner.rs",
    "crates/kestrike/src/failover/zone_loop/evidence.rs",
    "crates/kestrike/src/failover/zone_loop/observe.rs",
    "crates/kestrike/src/failover/zone_loop/plan.rs",
    "crates/kestrike/src/failover/zone_loop/actuate.rs",
    "crates/kestrike/src/host/link.rs",
    "crates/kestrike/src/host/gone.rs",
    "crates/kestrike/src/host/agent.rs",
    "crates/kestrike/src/host/recover.rs",
    "crates/kestrike/src/host/incarnation.rs",
    "crates/kestrike/src/failover/rollout/gate.rs",
    "crates/kestrike/src/failover/rollout/grade.rs",
    "crates/kestrike/src/failover/zone_loop/deploy.rs",
    "crates/kestrike-reconciler/src/host_report.rs",
];

/// Whether the tokens of `text` include `HostReport` or `VolumeEntry`. A token is a slice of its source, so a source
/// that holds neither name as text skips the tokenizer.
fn names_report(text: &str) -> bool {
    (text.contains("HostReport") || text.contains("VolumeEntry"))
        && crate::oracle::guard_tests::tokens(text)
            .into_iter()
            .any(|token| matches!(token, "HostReport" | "VolumeEntry"))
}

/// The non-test sources of `sources`, given by their path from the workspace's root, outside [`READERS`] whose
/// tokens include `HostReport` or `VolumeEntry`.
fn unlisted_readers<'a>(sources: impl IntoIterator<Item = &'a (String, String)>) -> Vec<String> {
    sources
        .into_iter()
        .filter(|(path, text)| {
            !test_source(in_crate(path)) && !READERS.contains(&path.as_str()) && names_report(text)
        })
        .map(|(path, _)| path.clone())
        .collect()
}

/// The readers of a report type that stand in no list: the unlisted readers ([`unlisted_readers`]) among
/// `workspace`, the sources of the workspace's `src` trees, and behind them those among `outside`, the files that
/// a binary takes from outside those trees. The guard judges the tree through this function and each of its
/// controls plants its reader through it, in one arm or the other.
fn unlisted<'a>(
    workspace: impl IntoIterator<Item = &'a (String, String)>,
    outside: &[(String, String)],
) -> Vec<String> {
    [unlisted_readers(workspace), unlisted_readers(outside)].concat()
}

/// The paths of [`READERS`] that `sources` lacks, holds as a test source or holds with no `HostReport` or
/// `VolumeEntry` token.
fn stale_readers(sources: &[(String, String)]) -> Vec<&'static str> {
    let reads = |listed: &str| {
        sources.iter().any(|(path, text)| {
            path == listed && !test_source(in_crate(path)) && names_report(text)
        })
    };
    READERS
        .into_iter()
        .filter(|listed| !reads(listed))
        .collect()
}

/// Whether `path`, under the crate's `src`, is a test source: a `tests.rs`, a `*_tests.rs` or a file under a
/// `*_tests` directory.
fn test_source(path: &str) -> bool {
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    name == "tests.rs" || name.ends_with("_tests.rs") || parts.any(|dir| dir.ends_with("_tests"))
}

/// The part of `path`, a source's path from the workspace's root, below its crate's directory `crates/<member>`:
/// for a source of a `src` tree, `src` and the path below it. The convention on test paths ([`test_source`]) is
/// asked of this part, so the name of a crate, which the workspace admits with any ending, makes none of its
/// sources a test source. A path that names no file below a crate's directory is returned whole.
fn in_crate(path: &str) -> &str {
    let mut parts = path.splitn(3, '/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some("crates"), Some(_), Some(below)) => below,
        _ => path,
    }
}

/// REPORTS-CONFER-NO-AUTHORITY at the readers: among the workspace's `src` trees no non-test source outside the
/// allowlist names `HostReport` or `VolumeEntry` as a token, so a new source that names a report type joins the
/// list in review, and every listed source names one, so the list holds exactly the sources that do. The scan
/// reads every crate's `src`: it holds the reconciler's renderer, and a planted reader in a sibling crate's `src`
/// fails the check, also at the path that a listed reader has under the kernel crate's, which a scan of the
/// kernel crate's `src` alone passes. A comment and a longer identifier name no type, a planted source that names
/// `VolumeEntry` outside the list fails the check, and a listed source that is absent or names a type only in a
/// comment reads as stale. A file that a binary takes from outside the `src` trees by a followed `path` attribute
/// (`clients_closed_tests::reached`) is read as a source outside the list. The tree and each planted reader are
/// judged by one function ([`unlisted`]): a reader planted among the kernel crate's sources, one among a sibling
/// crate's and one among the files outside the `src` trees are each found by it, so a check that dropped either
/// arm fails. A source is a test source by its path below its crate's directory: the scan of a workspace that the
/// case writes finds the reader in the `src` of a crate named `example_tests` and passes the test sources beside
/// it. The check reads type names, so a source that holds an accepted report through an inferred type passes it,
/// as the source of the reconciler's word `report` does.
#[test]
fn report_types_appear_only_in_the_allowed_readers() {
    let _memory = crate::host::plan::tests::holding_mib(350);
    let sources = crate::oracle::guard_tests::workspace();
    // The scan holds the report module, the reconciler's renderer and this file, a test source that names both
    // types and stands in no list.
    for read in [
        "crates/kestrike/src/failover/report.rs",
        "crates/kestrike-reconciler/src/host_report.rs",
        "crates/kestrike/src/failover/report/tests.rs",
    ] {
        assert!(
            sources
                .iter()
                .any(|(path, text)| path == read && names_report(text)),
            "the scan reads {read}, which names a report type"
        );
    }
    let reader = "fn plan(entry: &VolumeEntry) {}";
    assert_eq!(unlisted(sources, reached()), Vec::<String>::new());
    assert_eq!(
        unlisted(sources, &reached_outside(&reaching(reader))),
        [REACHED],
        "control: a reader that a binary takes from outside `src`, which a check of the `src` trees alone passes"
    );
    assert_eq!(stale_readers(sources), Vec::<&str>::new());
    let plant = |path: &str, text: &str| [(path.to_owned(), text.to_owned())];
    let planted = "crates/kestrike/src/failover/zone_loop/unlisted.rs";
    for named in [
        "// a VolumeEntry in prose",
        "fn count(entries: VolumeEntryCount) {}",
    ] {
        assert_eq!(
            unlisted(sources.iter().chain(&plant(planted, named)), reached()),
            Vec::<String>::new(),
            "{named}"
        );
    }
    let owner = "crates/kestrike/src/net/owner.rs";
    let standbys = "crates/kestrike/src/failover/standbys.rs";
    let unread: Vec<_> = (sources.iter())
        .filter(|(path, _)| READERS.contains(&path.as_str()) && path != owner)
        .map(|(path, text)| match path == standbys {
            true => (path.clone(), "// a HostReport in prose".to_owned()),
            false => (path.clone(), text.clone()),
        })
        .collect();
    assert_eq!(
        stale_readers(&unread),
        [standbys, owner],
        "control: a listed source that names no report type, and one that is absent"
    );
    let child = "crates/kestrike/src/failover/report/publish.rs";
    assert_eq!(
        unlisted(sources.iter().chain(&plant(child, reader)), reached()),
        [child],
        "control: a production child of the report module is outside the allowlist"
    );
    for sibling in [
        "crates/kestrike-reconciler/src/unlisted.rs",
        "crates/kestrike-reconciler/src/failover/report.rs",
    ] {
        assert_eq!(
            unlisted(sources.iter().chain(&plant(sibling, reader)), reached()),
            [sibling],
            "control: a reader in a sibling crate's `src`, which a check of the kernel crate's `src` alone passes"
        );
    }
    assert_eq!(
        unlisted(sources.iter().chain(&plant(planted, reader)), reached()),
        [planted],
        "control: a reader outside the allowlist"
    );
    // A workspace of one crate, whose name ends as a test directory's does. Below its `src` stand a reader and
    // three test sources that name the type, and outside its `src` a reader and a test source of a binary.
    let root = crate::scratch::own_dir(&std::env::temp_dir(), "report-readers", 0o700);
    let member = "crates/example_tests";
    let inner = "crates/example_tests/src/cases_tests";
    std::fs::create_dir_all(root.join(inner)).unwrap();
    std::fs::write(root.join(member).join("Cargo.toml"), "[package]").unwrap();
    for source in ["src/lib.rs", "src/tests.rs", "src/plan_tests.rs"] {
        std::fs::write(root.join(member).join(source), reader).unwrap();
    }
    std::fs::write(root.join(inner).join("plan.rs"), reader).unwrap();
    let scanned = crate::oracle::guard_tests::workspace_within(&root);
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(scanned.len(), 4, "the scan reads each source of the crate");
    let beside = [
        plant("crates/example_tests/tests/support/plan.rs", reader),
        plant("crates/example_tests/tests/support/plan_tests.rs", reader),
    ]
    .concat();
    assert_eq!(
        unlisted(&scanned, &beside),
        [
            "crates/example_tests/src/lib.rs",
            "crates/example_tests/tests/support/plan.rs"
        ],
        "control: a reader in the `src` of a crate whose name ends in `_tests`, which the scan itself finds, and \
         one that a binary of that crate takes from outside `src`, each beside the test sources of its arm"
    );
}

/// Every non-test source that names `other_version_frames` appears in `FRAME_COUNTERS`, and every listed source
/// names it.
const FRAME_COUNTERS: [&str; 6] = [
    "failover/report.rs",
    "failover/standbys/population_kani.rs",
    "host/agent.rs",
    "host/duties_status.rs",
    "host/link.rs",
    "net/owner.rs",
];

fn frame_counters(sources: &[(String, String)]) -> Vec<&str> {
    let names = |text: &str| {
        text.contains("other_version_frames")
            && crate::oracle::guard_tests::tokens(text)
                .into_iter()
                .any(|token| token == "other_version_frames")
    };
    let mut named: Vec<&str> = (sources.iter())
        .filter(|(_, text)| names(text))
        .map(|(path, _)| path.as_str())
        .collect();
    named.sort_unstable();
    named
}

#[test]
fn the_count_of_frames_of_another_version_is_a_ticket_s_and_no_other_source_names_it() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&root, &root, &mut sources);
    sources.retain(|(path, _)| !test_source(path));
    assert_eq!(frame_counters(&sources), FRAME_COUNTERS);
    for decides in [
        "failover/zone_loop/plan.rs",
        "failover/rollout/gate.rs",
        "failover/takeover.rs",
    ] {
        assert!(sources.iter().any(|(path, _)| path == decides), "{decides}");
        let plant = |text: &str| (decides.to_owned(), text.to_owned());
        for prose in [
            "// other_version_frames in prose",
            "let other_version_frames_seen = 0;",
        ] {
            assert_eq!(frame_counters(&[plant(prose)]), [""; 0], "{prose}");
        }
        let read = plant("let frames = report.host.other_version_frames;");
        assert_eq!(
            frame_counters(&[read]),
            [decides],
            "control: a source that reads it"
        );
    }
    let catalog: Value = serde_json::from_str(crate::failover::report::alarm_tests::CATALOG)
        .expect("the catalog is JSON");
    let rows: Vec<_> = (catalog["rows"].as_array().unwrap().iter())
        .filter(|row| row["signal"] == "other_version_frames")
        .map(|row| (&row["id"], &row["severity"], &row["route"]))
        .collect();
    assert_eq!(
        rows,
        [(
            &json!("frames-other-version"),
            &json!("ticket"),
            &json!("deploy")
        )]
    );
}

fn status_readers<'a>(sources: impl IntoIterator<Item = &'a (String, String)>) -> Vec<String> {
    let names_status = |text: &str| {
        (text.contains("StatusReader") || text.contains("ReconcilerStatus"))
            && crate::oracle::guard_tests::tokens(text)
                .into_iter()
                .any(|token| matches!(token, "StatusReader" | "ReconcilerStatus"))
    };
    sources
        .into_iter()
        .filter(|(path, text)| {
            !test_source(in_crate(path))
                && !path.starts_with("crates/kestrike/src/failover/report/status/")
                && names_status(text)
        })
        .map(|(path, _)| path.clone())
        .collect()
}

/// REPORTS-CONFER-NO-AUTHORITY at the status's readers: outside the status module's files, no non-test source names
/// `StatusReader` or `ReconcilerStatus` as a token, so production code accepts no status and holds no decoded one.
/// A comment and a longer identifier name neither type, a planted source that accepts a status fails the check, and
/// the status module's own files are outside it. A file that a binary takes from outside the `src` trees by a
/// followed `path` attribute (`clients_closed_tests::reached`) is read as a source outside the status module. The
/// check reads type names, so a source that holds a decoded status through an inferred type passes it. The module
/// gives out two things of an accepted status, each through a function of `StatusKey` whose reader keeps nothing:
/// its seal stamp (`sealed_at`) and one zone's part (`sealed_part`). One non-test source outside the module names
/// either, the reconciler's status file, among the workspace's `src` trees and the files that a binary takes from
/// outside them alike: a planted call of each in such a file is found, which a scan of the `src` trees alone
/// passes. That file hands the part on under one name, `zone_part`, and one further source names it, the
/// reconciler's `viewers.rs`, which holds the word `sealed`: a planted second caller is found. A planted reader
/// among the workspace's sources goes through the scan that judges the tree, so a scan that dropped those
/// sources fails. A source is a test source by its path below its crate's directory ([`in_crate`]): one in the
/// `src` of a crate named `example_tests` that accepts a status and calls `zone_part` is found by each check.
#[test]
fn no_production_source_outside_the_status_module_reads_a_status() {
    let _memory = crate::host::plan::tests::holding_mib(350);
    let sources = crate::oracle::guard_tests::workspace();
    let codec = "crates/kestrike/src/failover/report/status/codec.rs";
    assert!(
        sources
            .iter()
            .any(|(path, text)| path == codec && text.contains("pub struct StatusReader")),
        "the scan reads the file that defines the reader"
    );
    let run = "crates/kestrike-reconciler/src/run.rs";
    for fleet in [run, "crates/kestrike-aws/src/bin/kestrike-owner/main.rs"] {
        assert!(
            sources.iter().any(|(path, _)| path == fleet),
            "the scan reads {fleet}"
        );
    }
    // The non-test sources outside the status module, among the workspace's sources and `outside`, that name
    // `function` as a token, sorted.
    let callers = |function: &str, outside: &[(String, String)]| -> Vec<String> {
        let names = |(path, text): &&(String, String)| {
            let module = path.starts_with("crates/kestrike/src/failover/report/status/");
            let named = || {
                let mut tokens = crate::oracle::guard_tests::tokens(text).into_iter();
                tokens.any(|token| token == function)
            };
            !test_source(in_crate(path)) && !module && text.contains(function) && named()
        };
        let mut found: Vec<String> = (sources.iter().chain(outside).filter(names))
            .map(|(path, _)| path.clone())
            .collect();
        found.sort_unstable();
        found
    };
    let status = "crates/kestrike-reconciler/src/status.rs";
    let accessors = [
        (
            "sealed_at",
            "the reconciler's read of the last seal stamp in its state directory is the one production call of \
             StatusKey::sealed_at",
        ),
        (
            "sealed_part",
            "the reconciler's read of one zone's part of the status in its state directory is the one production \
             call of StatusKey::sealed_part",
        ),
    ];
    for (accessor, one) in accessors {
        assert_eq!(callers(accessor, reached()), [status], "{one}");
        let call = format!(
            "fn read(key: StatusKey, bytes: &[u8]) {{ let _ = key.{accessor}(writer, bytes); }}"
        );
        assert_eq!(
            callers(accessor, &reached_outside(&reaching(&call))),
            [status, REACHED],
            "control: {accessor} in a file that a binary takes from outside `src`, which a scan of the `src` trees alone passes"
        );
    }
    let viewers = "crates/kestrike-reconciler/src/viewers.rs";
    assert_eq!(
        callers("zone_part", reached()),
        [status, viewers],
        "the reconciler's status file hands a zone's part on under the name zone_part, and the source of the \
         word sealed is its one caller"
    );
    let second = "fn tick(state: &Path) { let _ = status::zone_part(state, writer, key, zone); }";
    assert_eq!(
        callers("zone_part", &[(run.to_owned(), second.to_owned())]),
        [run, status, viewers],
        "control: a second caller of zone_part"
    );
    // A source in the `src` of a crate whose name ends as a test directory's does: it accepts a status and calls
    // `zone_part`.
    let named_tests = "crates/example_tests/src/lib.rs";
    let reads = "fn tick(reader: &mut StatusReader, state: &Path) { let _ = status::zone_part(state, writer, key, zone); }";
    let in_tests_crate = [(named_tests.to_owned(), reads.to_owned())];
    assert_eq!(
        callers("zone_part", &in_tests_crate),
        [named_tests, status, viewers],
        "control: a caller of zone_part in the `src` of a crate whose name ends in `_tests`"
    );
    // Each name stands once in each source that holds it: the status file calls each accessor at one place and
    // declares `zone_part` once, and the source of the word `sealed` calls `zone_part` at one place. A second
    // call inside either file, as a tick's or the word `report`'s would be, names the function a second time.
    let named = |path: &str, function: &str| {
        let text = sources.iter().find(|(held, _)| held == path);
        let text = text.map(|(_, text)| text.as_str()).unwrap_or_default();
        let tokens = crate::oracle::guard_tests::tokens(text).into_iter();
        tokens.filter(|token| *token == function).count()
    };
    for (path, function) in [
        (status, "sealed_at"),
        (status, "sealed_part"),
        (status, "zone_part"),
        (viewers, "zone_part"),
    ] {
        assert_eq!(named(path, function), 1, "{function} in {path}");
    }
    // The status readers among the workspace's sources with `planted` among them, and behind them those among
    // `outside`, the files that a binary takes from outside the `src` trees.
    let scan = |planted: &[(String, String)], outside: &[(String, String)]| {
        let workspace = sources.iter().chain(planted);
        [status_readers(workspace), status_readers(outside)].concat()
    };
    assert_eq!(scan(&[], reached()), Vec::<String>::new());
    let plant = |text: &str| (run.to_owned(), text.to_owned());
    for named in [
        "// a StatusReader in prose",
        "fn count(readers: StatusReaderCount) {}",
    ] {
        assert_eq!(
            scan(&[plant(named)], reached()),
            Vec::<String>::new(),
            "{named}"
        );
    }
    for reader in [
        "fn zones(reader: &mut StatusReader, bytes: &[u8]) {}",
        "fn zones(status: &ReconcilerStatus) -> usize { status.zones.len() }",
    ] {
        assert_eq!(
            scan(&[plant(reader)], reached()),
            [run],
            "control: {reader}"
        );
        let elsewhere = "crates/kestrike-aws/src/failover/report/status/codec.rs";
        assert_eq!(
            scan(&[(elsewhere.to_owned(), reader.to_owned())], reached()),
            [elsewhere],
            "control: {reader} under the status module's path in another crate"
        );
        assert_eq!(
            scan(&[], &reached_outside(&reaching(reader))),
            [REACHED],
            "control: {reader} in a file that a binary takes from outside `src`, which a scan of the `src` trees alone passes"
        );
    }
    assert_eq!(
        scan(&in_tests_crate, reached()),
        [named_tests],
        "control: a reader in the `src` of a crate whose name ends in `_tests`"
    );
}

/// The schema gate: the contract's sealed schema-2 report refuses with `Schema { found: 2 }` before the key lookup,
/// and the reader keeps the state it had.
#[test]
fn a_sealed_schema_2_report_refuses_by_schema() {
    let contract = contract();
    let refusal = &contract["refusals"]["schema-2"];
    assert_eq!(refusal["error"], "schema 2");
    let bytes = unhex(refusal["bytes"].as_str().unwrap());
    // The fixture is a sealed schema-2 report of one entry: a 48-byte header, a 156-byte host part and a 189-byte
    // entry, tagged under the fixture's report key.
    assert_eq!(
        (&bytes[..6], bytes.len()),
        (&b"HRPT\0\x02"[..], 48 + 156 + 189 + 32)
    );
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    assert_eq!(hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, body]), tag);
    let (state, entries) = owner_serving();
    let mut reader = Reader::default();
    reader.accept(&sealed(1, &state, &entries), key_of).unwrap();
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    let calls = Cell::new(0);
    let refused = reader.accept(&bytes, |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Schema { found: 2 }), 0)
    );
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(reader.seen.len(), 1);
}

/// The reader rejects the contract's sealed schema-3 report with `Schema { found: 3 }` before the key lookup, and keeps
/// the writer host's boot list and `reader.seen.len()` unchanged.
#[test]
fn a_sealed_schema_3_report_refuses_by_schema() {
    let contract = contract();
    let refusal = &contract["refusals"]["schema-3"];
    assert_eq!(refusal["error"], "schema 3");
    let bytes = unhex(refusal["bytes"].as_str().unwrap());
    assert_eq!(
        (&bytes[..6], bytes.len()),
        (&b"HRPT\0\x03"[..], 48 + 226 + 509 + 32)
    );
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    assert_eq!(hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, body]), tag);
    let (state, entries) = owner_serving();
    let mut reader = Reader::default();
    reader.accept(&sealed(1, &state, &entries), key_of).unwrap();
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    let calls = Cell::new(0);
    let refused = reader.accept(&bytes, |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Schema { found: 3 }), 0)
    );
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(reader.seen.len(), 1);
}

/// The reader rejects the contract's sealed schema-4 report with `Schema { found: 4 }` before the key lookup, and keeps
/// the writer host's boot list and `reader.seen.len()` unchanged.
#[test]
fn a_sealed_schema_4_report_refuses_by_schema() {
    let contract = contract();
    let refusal = &contract["refusals"]["schema-4"];
    assert_eq!(refusal["error"], "schema 4");
    let bytes = unhex(refusal["bytes"].as_str().unwrap());
    assert_eq!(
        (&bytes[..6], bytes.len()),
        (&b"HRPT\0\x04"[..], 48 + 226 + 509 + 32)
    );
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    assert_eq!(hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, body]), tag);
    let (state, entries) = owner_serving();
    let mut reader = Reader::default();
    reader.accept(&sealed(1, &state, &entries), key_of).unwrap();
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    let calls = Cell::new(0);
    let refused = reader.accept(&bytes, |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Schema { found: 4 }), 0)
    );
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(reader.seen.len(), 1);
}

#[test]
fn a_sealed_schema_8_report_refuses_by_schema() {
    let contract = contract();
    let refusal = &contract["refusals"]["schema-8"];
    assert_eq!(refusal["error"], "schema 8");
    let bytes = unhex(refusal["bytes"].as_str().unwrap());
    assert_eq!(
        (&bytes[..6], bytes.len()),
        (&b"HRPT\0\x08"[..], 48 + 246 + 518 + 32)
    );
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    assert_eq!(hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, body]), tag);
    let (state, entries) = owner_serving();
    let mut reader = Reader::default();
    reader.accept(&sealed(1, &state, &entries), key_of).unwrap();
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    let calls = Cell::new(0);
    let refused = reader.accept(&bytes, |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Schema { found: 8 }), 0)
    );
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(reader.seen.len(), 1);
}

#[test]
fn a_sealed_schema_6_report_refuses_by_schema() {
    let contract = contract();
    let refusal = &contract["refusals"]["schema-6"];
    assert_eq!(refusal["error"], "schema 6");
    let bytes = unhex(refusal["bytes"].as_str().unwrap());
    assert_eq!(
        (&bytes[..6], bytes.len()),
        (&b"HRPT\0\x06"[..], 48 + 226 + 509 + 32)
    );
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    assert_eq!(hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, body]), tag);
    let (state, entries) = owner_serving();
    let mut reader = Reader::default();
    reader.accept(&sealed(1, &state, &entries), key_of).unwrap();
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    let calls = Cell::new(0);
    let refused = reader.accept(&bytes, |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Schema { found: 6 }), 0)
    );
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(reader.seen.len(), 1);
}

#[test]
fn the_stated_instance_round_trips_and_a_field_that_is_no_instance_id_refuses() {
    let (state, entries) = owner_serving();
    let at = HEADER_LEN + HOST_LEN - 57;
    assert_eq!(at, 48 + 226);
    for stated in [Some(STATED), Some("i-01234567"), None] {
        let host = HostState {
            instance: stated.and_then(InstanceId::new),
            ..state
        };
        assert_eq!(host.instance.is_some(), stated.is_some());
        let bytes = sealed(1, &host, &entries);
        let name = stated.unwrap_or_default().as_bytes();
        let mut field = [0; 20];
        field[0] = name.len() as u8;
        field[1..1 + name.len()].copy_from_slice(name);
        assert_eq!(bytes[at..at + 20], field, "{stated:?}");
        let report = Reader::default().accept(&bytes, key_of).unwrap();
        assert_eq!(report.host, host, "{stated:?}");
    }
    let bytes = sealed(1, &state, &entries);
    for (offset, byte, what) in [
        (0, 18, "a length one short of the ID"),
        (0, 0, "a zero length ahead of the ID's bytes"),
        (0, 20, "a length past the field"),
        (3, b'A', "an uppercase digit"),
        (1, b'j', "another prefix"),
    ] {
        let mut planted = bytes.clone();
        planted[at + offset] = byte;
        let refused = Reader::default().accept(&retagged(planted), key_of);
        assert_eq!(refused, Err(ReportError::Field), "{what}");
    }
    let short = HostState {
        instance: InstanceId::new("i-01234567"),
        ..state
    };
    let mut padded = sealed(1, &short, &entries);
    padded[at + 19] = 1;
    let refused = Reader::default().accept(&retagged(padded), key_of);
    assert_eq!(refused, Err(ReportError::Field), "a byte behind a short ID");
}

/// Setting `spent` on a serving entry changes only bit 5 of the flags byte. Without a serving state the encoder and
/// the reader return `Flag` when bit 5 is set. For a serving entry with no load refusal, the reader returns `Field`
/// when bit 7 is set, since the bit then names a load cause beside no refusal.
#[test]
fn the_spent_flag_reads_bit_5_under_a_serving_state_and_bit_7_refuses() {
    let (state, entries) = owner_serving();
    let spent = VolumeEntry {
        spent: true,
        ..entries[0]
    };
    let bytes = spent
        .encode()
        .expect("a spent entry under a serving state encodes");
    let base = entries[0].encode().unwrap();
    let changed: Vec<usize> = (0..ENTRY_LEN).filter(|&at| bytes[at] != base[at]).collect();
    assert_eq!((changed, bytes[37] ^ base[37]), (vec![37], 0x20));
    assert_eq!(VolumeEntry::decode(&bytes), Ok(spent));
    let report = Reader::default().accept(&sealed(1, &state, &[spent]), key_of);
    assert_eq!(report.map(|report| report.entries), Ok(vec![spent]));
    let unserved = VolumeEntry {
        serving: None,
        ..bare("vol-0b", RecordedRole::Standby)
    };
    assert_eq!(unserved.encode().map(|_| ()), Ok(()));
    let unserved_spent = VolumeEntry {
        spent: true,
        ..unserved
    };
    assert_eq!(unserved_spent.encode(), Err(ReportError::Flag));
    let at = HEADER_LEN + HOST_LEN + 37;
    let unserved_bytes = sealed(1, &state, &[unserved]);
    let refused = edited(&unserved_bytes, |b| b[at] |= 0x20);
    assert_eq!(
        Reader::default().accept(&refused, key_of),
        Err(ReportError::Flag)
    );
    let served = sealed(1, &state, &[spent]);
    let refused = edited(&served, |b| b[at] |= 0x80);
    assert_eq!(
        Reader::default().accept(&refused, key_of),
        Err(ReportError::Field)
    );
}

/// Setting `captures.side_list` beside an abandoned count of 1 changes only bit 6 of the flags byte, and the entry
/// round-trips both standalone and in a sealed report. When `captures.abandoned` is `Some(0)` or `None`, the
/// encoder and the reader return `Flag` when bit 6 is set. The reader returns `Field` when bit 7 is set on an
/// entry with no load refusal, since the bit then names a load cause beside no refusal.
#[test]
fn the_side_list_flag_reads_bit_6_beside_an_abandoned_count_and_bit_7_refuses() {
    let (state, entries) = owner_serving();
    assert_eq!(entries[0].captures.abandoned, Some(1));
    let marked = VolumeEntry {
        captures: Captures {
            side_list: true,
            ..entries[0].captures
        },
        ..entries[0]
    };
    let bytes = marked
        .encode()
        .expect("a side-list flag beside an abandoned count encodes");
    let base = entries[0].encode().unwrap();
    let changed: Vec<usize> = (0..ENTRY_LEN).filter(|&at| bytes[at] != base[at]).collect();
    assert_eq!((changed, bytes[37] ^ base[37]), (vec![37], 0x40));
    assert_eq!(VolumeEntry::decode(&bytes), Ok(marked));
    let report = Reader::default().accept(&sealed(1, &state, &[marked]), key_of);
    assert_eq!(report.map(|report| report.entries), Ok(vec![marked]));
    let unserved = VolumeEntry {
        captures: Captures {
            refused: None,
            abandoned: Some(1),
            side_list: true,
        },
        ..bare("vol-0c", RecordedRole::Owner)
    };
    let bytes = unserved
        .encode()
        .expect("a side-list flag with no serving state encodes");
    assert_eq!(bytes[37], 0x40);
    assert_eq!(VolumeEntry::decode(&bytes), Ok(unserved));
    let report = Reader::default().accept(&sealed(1, &state, &[unserved]), key_of);
    assert_eq!(report.map(|report| report.entries), Ok(vec![unserved]));
    let at = HEADER_LEN + HOST_LEN + 37;
    for abandoned in [Some(0), None] {
        let counts = Captures {
            abandoned,
            ..entries[0].captures
        };
        let clear = VolumeEntry {
            captures: counts,
            ..entries[0]
        };
        assert_eq!(clear.encode().map(|_| ()), Ok(()), "{abandoned:?}");
        let set = VolumeEntry {
            captures: Captures {
                side_list: true,
                ..counts
            },
            ..clear
        };
        assert_eq!(set.encode(), Err(ReportError::Flag), "{abandoned:?}");
        let refused = edited(&sealed(1, &state, &[clear]), |b| b[at] |= 0x40);
        assert_eq!(
            Reader::default().accept(&refused, key_of),
            Err(ReportError::Flag),
            "{abandoned:?}"
        );
    }
    let refused = edited(&sealed(1, &state, &[marked]), |b| b[at] |= 0x80);
    assert_eq!(
        Reader::default().accept(&refused, key_of),
        Err(ReportError::Field)
    );
}

/// The reader rejects the contract's sealed schema-5 report with `Schema { found: 5 }` before the key lookup, and keeps
/// the writer host's boot list and `reader.seen.len()` unchanged.
#[test]
fn a_sealed_schema_5_report_refuses_by_schema() {
    let contract = contract();
    let refusal = &contract["refusals"]["schema-5"];
    assert_eq!(refusal["error"], "schema 5");
    let bytes = unhex(refusal["bytes"].as_str().unwrap());
    assert_eq!(
        (&bytes[..6], bytes.len()),
        (&b"HRPT\0\x05"[..], 48 + 226 + 509 + TAG_LEN)
    );
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    assert_eq!(hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, body]), tag);
    let (state, entries) = owner_serving();
    let mut reader = Reader::default();
    reader.accept(&sealed(1, &state, &entries), key_of).unwrap();
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    let calls = Cell::new(0);
    let refused = reader.accept(&bytes, |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Schema { found: 5 }), 0)
    );
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(reader.seen.len(), 1);
}

#[test]
fn a_sealed_schema_7_report_refuses_by_schema() {
    let contract = contract();
    let refusal = &contract["refusals"]["schema-7"];
    assert_eq!(refusal["error"], "schema 7");
    let bytes = unhex(refusal["bytes"].as_str().unwrap());
    assert_eq!(
        (&bytes[..6], bytes.len()),
        (&b"HRPT\0\x07"[..], 48 + 226 + 518 + TAG_LEN)
    );
    let (body, tag) = bytes.split_at(bytes.len() - TAG_LEN);
    assert_eq!(hmac(&ReportKey::derive(&KEY).0, &[DOMAIN, body]), tag);
    let (state, entries) = owner_serving();
    let mut reader = Reader::default();
    reader.accept(&sealed(1, &state, &entries), key_of).unwrap();
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    let calls = Cell::new(0);
    let refused = reader.accept(&bytes, |host| {
        calls.set(calls.get() + 1);
        key_of(host)
    });
    assert_eq!(
        (refused, calls.get()),
        (Err(ReportError::Schema { found: 7 }), 0)
    );
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(reader.seen.len(), 1);
}

/// The four classes with the label the contract view gives each and the bits each sets among bits 3, 4 and 7 of the
/// flags byte, written out by hand. The three bits hold one number, bit 7 its high bit: 3 for `missing-input`, the
/// first class of the cause `clock`, then 4, 5 and 6 in the order `writer-order`, `contract`, `other`.
const CLASSES: [(ClockClass, &str, u8); 4] = [
    (ClockClass::MissingInput, "missing-input", 0x18),
    (ClockClass::WriterOrder, "writer-order", 0x80),
    (ClockClass::Contract, "contract", 0x88),
    (ClockClass::Other, "other", 0x90),
];

/// The owner-serving fixture's entry with a load the clock refused for a reason of `class`.
fn clocked(class: Option<ClockClass>) -> VolumeEntry {
    VolumeEntry {
        load_refusal: Some(LoadRefusal::Unrestorable),
        load_cause: Some(LoadCause::Clock),
        clock_class: class,
        ..owner_serving().1[0]
    }
}

/// An entry whose load cause is `clock` carries each of the four classes through the codec: bits 3, 4 and 7 of its
/// flags byte hold the class's number, it differs from the entry with no refusal in that byte and the refusal label
/// alone, it decodes to itself from its bytes and from a sealed report, and the report's view reads the cause
/// `clock` beside the class's label. An entry of cause `saved` or `limit` and an entry with no cause keep bit 7
/// clear and read no class. A codec that drops the class, or that reads one beside every cause, fails the
/// comparison of the byte or of the decoded entry.
#[test]
fn a_clock_cause_carries_each_of_the_four_classes_in_bits_3_4_and_7_and_no_other_cause_carries_one()
{
    let (state, entries) = owner_serving();
    let base = entries[0].encode().unwrap();
    for (class, label, bits) in CLASSES {
        let entry = clocked(Some(class));
        let bytes = entry.encode().expect("a clock cause with a class encodes");
        let changed: Vec<usize> = (0..ENTRY_LEN).filter(|&at| bytes[at] != base[at]).collect();
        assert_eq!(
            (changed, bytes[37] ^ base[37]),
            (vec![37, 193], bits),
            "{label}"
        );
        assert_eq!(VolumeEntry::decode(&bytes), Ok(entry), "{label}");
        let report = Reader::default()
            .accept(&sealed(1, &state, &[entry]), key_of)
            .expect("the sealed report is accepted");
        assert_eq!(report.entries, [entry], "{label}");
        let seen = &view(&report)["entries"][0];
        assert_eq!(
            (&seen["load_cause"], &seen["clock_class"]),
            (&json!("clock"), &json!(label))
        );
    }
    let others = [
        (None, 0),
        (Some(LoadCause::Saved), 0x08),
        (Some(LoadCause::Limit), 0x10),
    ];
    for (cause, bits) in others {
        let entry = VolumeEntry {
            load_cause: cause,
            clock_class: None,
            ..clocked(None)
        };
        let bytes = entry.encode().expect("a cause other than clock encodes");
        assert_eq!(bytes[37] ^ base[37], bits, "{cause:?}");
        assert_eq!(VolumeEntry::decode(&bytes), Ok(entry), "{cause:?}");
        let report = Reader::default()
            .accept(&sealed(1, &state, &[entry]), key_of)
            .expect("the sealed report is accepted");
        assert_eq!(view(&report)["entries"][0]["clock_class"], Value::Null);
    }
}

/// The codec refuses both forms that break the class rule. The cause `clock` with no class, and each class beside
/// the cause `saved`, the cause `limit` and no cause, refuse with `Flag` at the entry's encoder and at the writer's
/// seal, so no such entry reaches the wire. Neither form has bytes of its own: the one number that bits 3, 4 and 7
/// can hold beyond the seven pairs is 7, all three set, and a sealed body that holds it refuses with `Flag` at the
/// reader, beside a refusal label and whatever the bits read before. Each of the seven other numbers decodes to
/// its pair: 0 to no cause, 1 and 2 to `saved` and `limit` with no class, and 3 to 6 to the cause `clock` with one
/// class each. A decoder that reads a class under any cause, or an encoder that writes a class beside `saved` as
/// `saved` alone, fails here.
#[test]
fn a_class_beside_another_cause_and_a_clock_cause_with_no_class_refuse() {
    let (state, _) = owner_serving();
    let unclassed = clocked(None);
    let mut invalid = vec![("clock with no class".to_owned(), unclassed)];
    for cause in [None, Some(LoadCause::Saved), Some(LoadCause::Limit)] {
        for (class, label, _) in CLASSES {
            let entry = VolumeEntry {
                load_cause: cause,
                ..clocked(Some(class))
            };
            invalid.push((format!("{label} beside {cause:?}"), entry));
        }
    }
    assert_eq!(invalid.len(), 13);
    for (name, entry) in invalid {
        assert_eq!(entry.encode(), Err(ReportError::Flag), "{name}");
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&entry)),
            Err(ReportError::Flag),
            "{name}"
        );
        let refused = writer(1).seal(&state, &[entry], 0, 0);
        assert_eq!(refused, Err(SealError::Field(ReportError::Flag)), "{name}");
    }
    let at = HEADER_LEN + HOST_LEN + 37;
    let pairs = [
        (None, None, 0),
        (Some(LoadCause::Saved), None, 0x08),
        (Some(LoadCause::Limit), None, 0x10),
        (Some(LoadCause::Clock), Some(ClockClass::MissingInput), 0x18),
        (Some(LoadCause::Clock), Some(ClockClass::WriterOrder), 0x80),
        (Some(LoadCause::Clock), Some(ClockClass::Contract), 0x88),
        (Some(LoadCause::Clock), Some(ClockClass::Other), 0x90),
    ];
    let plain = sealed(
        1,
        &state,
        &[clocked(None)].map(|entry| VolumeEntry {
            load_cause: None,
            ..entry
        }),
    );
    for (cause, class, bits) in pairs {
        let carried = edited(&plain, |bytes| bytes[at] |= bits);
        let expected = VolumeEntry {
            load_cause: cause,
            clock_class: class,
            ..clocked(None)
        };
        let report = Reader::default().accept(&carried, key_of);
        assert_eq!(
            report.map(|report| report.entries),
            Ok(vec![expected]),
            "{cause:?} {class:?}"
        );
        let refused = edited(&carried, |bytes| bytes[at] |= 0x98);
        assert_eq!(
            Reader::default().accept(&refused, key_of),
            Err(ReportError::Flag),
            "all three bits over {cause:?} {class:?}"
        );
    }
}

/// The schema of the build before the class: its reader passes this number to `authenticated`, and its flags rule
/// refuses a set bit 7.
const SCHEMA_BEFORE_THE_CLASS: u16 = 5;

/// A reader of the schema before the class refuses the sealed report of each class at the schema field, with
/// `Schema` and the number this build seals, before the key lookup and before any entry byte is read. The flags
/// rule of that schema refuses a set bit 7, and the class `missing-input` leaves it clear, so the schema field is
/// the one check that keeps such a reader from reading that entry as a clock cause with nothing beside it; the
/// other three classes set the bit. A report of the new form sealed under the earlier schema number fails the
/// first comparison.
#[test]
fn a_reader_of_the_schema_before_the_class_refuses_each_class_s_report_at_the_schema_field() {
    let (state, _) = owner_serving();
    for (class, label, bits) in CLASSES {
        let entry = clocked(Some(class));
        let bytes = sealed(1, &state, &[entry]);
        let calls = Cell::new(0);
        let refused = authenticated(
            &bytes,
            (
                MAGIC,
                (SCHEMA_BEFORE_THE_CLASS, SCHEMA_BEFORE_THE_CLASS),
                DOMAIN,
            ),
            |bytes| layout(bytes, TAG_LEN).map(drop),
            |host| {
                calls.set(calls.get() + 1);
                key_of(host).map(|key| key.0)
            },
        );
        assert_eq!(
            (refused, calls.get()),
            (Err(ReportError::Schema { found: SCHEMA }), 0),
            "{label}"
        );
        let flags = bytes[HEADER_LEN + HOST_LEN + 37];
        assert_eq!(flags & 0x98, bits, "{label}");
        assert_eq!(
            flags >> 7 == 0,
            class == ClockClass::MissingInput,
            "{label}: only the first class leaves bit 7 clear"
        );
    }
}

/// An entry with every field at its largest encodable value: the last label of each table, every flag set, the
/// largest counts, times and identities, and every gauge at `u64::MAX` of `u64::MAX`.
fn largest(at: usize) -> VolumeEntry {
    fn last<T: Copy>(table: &[T]) -> Option<T> {
        table.last().copied()
    }
    let top = known(u64::MAX, u64::MAX);
    let most = Some(u64::MAX);
    VolumeEntry {
        volume: volume(&format!("vol-{at:017x}")),
        shard: Shard::new(u32::MAX).unwrap(),
        role: last(ROLES),
        tenure: Some((
            ShardGeneration::new(u32::MAX.into()).unwrap(),
            ActivatedEpoch::new(ActivatedEpoch::MAX).unwrap(),
        )),
        volume_state: last(&STATES),
        serving: last(SERVING),
        withheld: true,
        quarantine: true,
        flip: true,
        spent: true,
        withdrawal: Some(Withdrawal::Exhausted),
        refusal: last(REFUSALS),
        enumeration: last(ENUMERATIONS).unwrap(),
        watermark: last(WATERMARKS).unwrap(),
        report_age_us: most,
        own_records: Some(u32::MAX),
        checkpoint: Some(NamedCheckpoint {
            slot: u32::MAX,
            session: u64::MAX,
            capture: u32::MAX,
            units: u32::MAX,
        }),
        checkpoint_age_us: most,
        captures: Captures {
            refused: most,
            abandoned: most,
            side_list: true,
        },
        exit: Some(Exit {
            operation: operation(0xFF),
            status: *EXITS.last().unwrap(),
        }),
        ended_exit: Some(EndedExit {
            exit: Exit {
                operation: operation(0xFF),
                status: ExitStatus::Overtaken,
            },
            tenure: (
                ShardGeneration::new(u32::MAX.into()).unwrap(),
                ActivatedEpoch::new(ActivatedEpoch::MAX).unwrap(),
            ),
            withdrawal: last(WITHDRAWALS),
        }),
        witness: Some(true),
        pressure: Pressure {
            frontier: top,
            ancestry: top,
            quarantine: top,
            full: known(3, 3),
        },
        registrants: last(REGISTRANTS),
        hold: last(HOLDS),
        readiness: last(READINESS),
        metadata: last(METADATA),
        load_refusal: last(LOAD_REFUSALS),
        load_cause: last(LOAD_CAUSES),
        clock_class: last(CLOCK_CLASSES),
        recovery: Recovery {
            kind: last(KINDS),
            outcome: last(OUTCOMES),
            check: last(CHECKS),
            next: last(NEXTS),
            store: last(STORE_CLASSES),
            attempts: Some(u32::MAX),
            age_us: most,
        },
        phase: last(PHASES),
        ended: last(ENDINGS),
        named: Some(true),
        roll_due: Some(true),
        roll_active: Some(true),
        publication_due: Some(true),
        times: RecoveryTimes {
            loaded_us: most,
            live_us: most,
            first_hit_us: most,
            retained_us: most,
            fill_us: most,
        },
        retention: Some(Retention {
            first_damage: Some(Damage::Content),
            installed: Some(u64::from(u32::MAX - 1)),
            omitted: Some(u64::from(u32::MAX - 1)),
            expired: Some(u64::from(u32::MAX - 1)),
            held_units: u64::MAX,
            failed_units: u32::MAX,
            unread_units: u32::MAX,
            disputed_units: Some(DISPUTED_MOST),
            disputed_blocks: Some(DISPUTED_MOST),
            suffix_damage: u32::MAX,
            suffix_tails: u32::MAX,
            suffix_dropped: u64::MAX,
            suffix_unread: u64::MAX,
            suffix_wide: None,
            slot_superseded: u64::MAX,
            slot_withheld: u64::MAX,
        }),
        suffix: Backlog {
            blocks: top,
            flush_lag_us: most,
        },
        recovery_io: RecoveryIo {
            peak: top,
            saturated: most,
        },
        attaches: top,
        store: StoreOutcomes {
            unknown: most,
            unavailable: most,
            refused: most,
            log: most,
        },
        coverage: Coverage {
            saturated: top,
            largest: top,
        },
        invalidations: top,
        read_defects: most,
        served: most,
        absent_pairs: most,
        missed: most,
        evicted: most,
        reports_late: Some(u32::MAX),
        read_errors: Some(254),
        write_errors: Some(254),
        read_failed: None,
        write_failed: None,
        holds_refused: None,
        holdings: crate::failover::report::Holdings::UNAVAILABLE,
        connect_us: None,
        put_refusals: PutRefusals::UNAVAILABLE,
        fills_waiting: None,
        store_silent: None,
        exceeded: None,
        grown_bytes: None,
        unanswered: None,
        get_refusals: GetRefusals::UNAVAILABLE,
    }
}

#[test]
fn a_maximum_report_seals_and_accepts_at_max_len() {
    let top = known(u64::MAX, u64::MAX);
    let host = HostState {
        build: BuildIdentity {
            era: u32::MAX,
            digest: Some([0xFF; 32]),
        },
        headroom: Headroom {
            ram: top,
            cpu_load: top,
            iops: top,
            bandwidth: top,
            attachments: top,
            workers: top,
            recovery: top,
        },
        health: HEALTH.last().copied(),
        detector: Detector {
            peers: Members::Known {
                used: u64::MAX,
                limit: u64::MAX,
            },
            self_suspect_us: Some(u64::MAX),
            nominations: Some(u64::MAX),
            clock: CLOCK_TRUST.last().copied(),
        },
        producer_missing: Members::Known {
            used: u64::MAX,
            limit: u64::MAX,
        },
        recovery_io: top,
        instance: InstanceId::new(STATED),
        entries_refused: Some(u64::MAX),
        other_version_frames: Some(u64::MAX),
        other_version_statuses: Some(u64::MAX),
        unstarted_owners: Some(u64::MAX),
    };
    let entries: Vec<VolumeEntry> = (0..MAX_ENTRIES).map(largest).collect();
    let flipped = largest(0);
    let admitted = WITHDRAWALS.iter().rposition(|&label| {
        VolumeEntry {
            withdrawal: Some(label),
            ..flipped
        }
        .encode()
        .is_ok()
    });
    assert_eq!(
        admitted.map(|at| WITHDRAWALS[at]),
        flipped.withdrawal,
        "the largest entry carries the last withdrawal label the codec encodes beside the set flip bit"
    );
    assert_eq!(
        admitted.map(|at| &WITHDRAWALS[at + 1..]),
        Some(
            &[
                Withdrawal::Planned,
                Withdrawal::Flipped,
                Withdrawal::NewerFence,
                Withdrawal::LaterTenure,
                Withdrawal::Regression,
                Withdrawal::Unverified,
                Withdrawal::HolderVolume,
                Withdrawal::Suspend
            ][..]
        ),
        "the labels after it take no flip request"
    );
    let bytes = writer(u64::MAX - 1)
        .seal(&host, &entries, u64::MAX, 0)
        .unwrap();
    assert_eq!(bytes.len(), report_len(MAX_ENTRIES, SCHEMA).unwrap());
    let report = Reader::default().accept(&bytes, key_of).unwrap();
    let expected = HostReport {
        schema: SCHEMA,
        writer: writer(1).envelope.id,
        sequence: u64::MAX - 1,
        sealed_at_us: u64::MAX,
        host,
        entries: entries.clone(),
        second_owners: Vec::new(),
    };
    assert_eq!(report, expected);
    let widest: Vec<VolumeEntry> = (entries.iter())
        .map(|entry| VolumeEntry {
            read_failed: Some(COUNT_MOST),
            write_failed: Some(COUNT_MOST),
            holds_refused: Some(COUNT_MOST),
            holdings: Holdings {
                members: Some(COUNT_MOST),
                free_slots: Some(COUNT_MOST),
                free_units: top,
                slots_floor: Some(true),
            },
            retention: entry.retention.map(|kept| Retention {
                suffix_wide: Some(u64::from(COUNT_MOST)),
                ..kept
            }),
            connect_us: Some(u64::MAX),
            put_refusals: PutRefusals {
                journal: Some(COUNT_MOST),
                class: Some(COUNT_MOST),
                slots: Some(COUNT_MOST),
                runs: Some(COUNT_MOST),
                retired: Some(COUNT_MOST),
                client: Some(COUNT_MOST),
                other: Some(COUNT_MOST),
            },
            fills_waiting: Some(COUNT_MOST),
            store_silent: Some(COUNT_MOST),
            exceeded: Some(Exceeded {
                volume_iops_us: u64::MAX,
                volume_throughput_us: u64::MAX,
                instance_iops_us: u64::MAX,
                instance_throughput_us: u64::MAX,
            }),
            grown_bytes: Some(u64::MAX),
            unanswered: Some(COUNT_MOST),
            get_refusals: GetRefusals {
                busy: Some(COUNT_MOST),
                peer: Some(COUNT_MOST),
                table: Some(COUNT_MOST),
                reads: Some(COUNT_MOST),
                deadline: Some(COUNT_MOST),
                followers: Some(COUNT_MOST),
            },
            ..*entry
        })
        .collect();
    let id = (expected.writer.host, &KEY, expected.writer.boot);
    // Schema 13 holds the recovery checks up to `Window`, and schema 14 the label behind it.
    for (schema, check) in [
        (13, RecoveryCheck::Window),
        (14, RecoveryCheck::GeometryMismatch),
        (15, RecoveryCheck::GeometryMismatch),
        (16, RecoveryCheck::GeometryMismatch),
    ] {
        let widest: Vec<VolumeEntry> = (widest.iter())
            .map(|entry| VolumeEntry {
                recovery: Recovery {
                    check: Some(check),
                    ..entry.recovery
                },
                ..*entry
            })
            .collect();
        let slot = (u64::MAX - 1, u64::MAX);
        use super::form_tests::sealed_as;
        let (sealed, len) = match schema {
            16 => (sealed_as::<ENTRY_16>(16, id, &host, &widest, slot), MAX_LEN),
            15 => (sealed_as::<ENTRY_15>(15, id, &host, &widest, slot), 89_579),
            _ => (
                sealed_as::<ENTRY_13>(schema, id, &host, &widest, slot),
                78_562,
            ),
        };
        assert_eq!((sealed.len(), MAX_LEN), (len, 93_163), "schema {schema}");
        let report = Reader::default().accept(&sealed, key_of).unwrap();
        let expected = HostReport {
            schema,
            host: HostState {
                unstarted_owners: host.unstarted_owners.filter(|_| schema >= 15),
                ..host
            },
            entries: match schema {
                16 => widest,
                15 => (widest.into_iter())
                    .map(super::form_tests::fifteenth)
                    .collect(),
                _ => (widest.into_iter())
                    .map(super::form_tests::fourteenth)
                    .collect(),
            },
            ..expected.clone()
        };
        assert_eq!(report, expected, "schema {schema}");
    }
}

#[test]
fn a_withdrawal_label_decodes_only_withdrawn_or_closed_beside_the_flip_bit_its_cause_requests() {
    use serving::State::{Closed, PreBoundary, Recovering, Serving, Withdrawn};
    let rows = [
        (
            Cause::Report(ReportTrigger::new(NotSole::Excess).unwrap()),
            Withdrawal::Report,
            true,
        ),
        (Cause::RecordedHolder, Withdrawal::RecordedHolder, false),
        (Cause::Unheld, Withdrawal::Unheld, false),
        (
            Cause::Status(Deposing::Conflict),
            Withdrawal::Conflict,
            false,
        ),
        (
            Cause::Status(Deposing::PreemptAborted),
            Withdrawal::PreemptAborted,
            false,
        ),
        (Cause::ForceDetach, Withdrawal::ForceDetach, true),
        (Cause::Attachment, Withdrawal::Attachment, true),
        (Cause::Modification, Withdrawal::Modification, true),
        (Cause::RestartCheck, Withdrawal::RestartCheck, true),
        (Cause::ActivationRecord, Withdrawal::ActivationRecord, false),
        (Cause::Exhausted, Withdrawal::Exhausted, true),
        (Cause::Planned, Withdrawal::Planned, false),
        (Cause::Flipped, Withdrawal::Flipped, false),
        (
            Cause::NewerFence { page: 3, fence: 9 },
            Withdrawal::NewerFence,
            false,
        ),
        (Cause::LaterTenure, Withdrawal::LaterTenure, false),
        (Cause::Regression, Withdrawal::Regression, false),
        (Cause::Unverified, Withdrawal::Unverified, false),
        (Cause::HolderVolume, Withdrawal::HolderVolume, false),
        (Cause::Suspend, Withdrawal::Suspend, false),
    ];
    let listed: Vec<Withdrawal> = rows.iter().map(|&(_, label, _)| label).collect();
    assert_eq!(listed, WITHDRAWALS, "the rows hold every label once");
    let (state, entries) = owner_serving();
    let mut failed = Vec::new();
    for (cause, label, flip) in rows {
        let name = withdrawal_label(label);
        let mut hold = |held: bool, row: String| {
            if !held {
                failed.push(format!("{name}: {row}"));
            }
        };
        hold(Withdrawal::from(cause) == label, "the cause's label".into());
        hold(cause.requests_flip() == flip, "the cause's request".into());
        hold(FLIPS.contains(&name) == flip, "the list of flips".into());
        let base = match label {
            Withdrawal::HolderVolume => record_basis(entries[0]),
            _ => entries[0],
        };
        let entry = |serving, flip| VolumeEntry {
            serving,
            flip,
            withdrawal: Some(label),
            ..base
        };
        let mut invalid = Vec::new();
        for serving in [Withdrawn, Closed] {
            let valid = entry(Some(serving), flip);
            let read = valid.encode().map(|bytes| VolumeEntry::decode(&bytes));
            hold(read == Ok(Ok(valid)), format!("{serving:?} decodes"));
            let read = (writer(1).seal(&state, &[valid], 0, 0))
                .map(|bytes| Reader::default().accept(&bytes, key_of));
            let read = read.map(|report| report.map(|report| report.entries));
            hold(read == Ok(Ok(vec![valid])), format!("{serving:?} seals"));
            invalid.push(entry(Some(serving), !flip));
        }
        // A set flag under no serving state refuses with `Flag`, so that row carries a clear flip bit.
        for serving in [None, Some(PreBoundary), Some(Recovering), Some(Serving)] {
            invalid.push(entry(serving, flip && serving.is_some()));
        }
        for invalid in invalid {
            let row = format!("{:?} flip {}", invalid.serving, invalid.flip);
            let twin = VolumeEntry {
                withdrawal: None,
                ..invalid
            };
            let read = twin.encode().map(|bytes| VolumeEntry::decode(&bytes));
            hold(read == Ok(Ok(twin)), format!("{row}: the twin decodes"));
            let refused = Err(ReportError::Field);
            hold(invalid.encode() == refused, format!("{row}: encode"));
            let decoded = VolumeEntry::decode(&entry_bytes(&invalid));
            hold(decoded == Err(ReportError::Field), format!("{row}: decode"));
            let sealed = writer(1).seal(&state, &[invalid], 0, 0);
            let refused = Err(SealError::Field(ReportError::Field));
            hold(sealed == refused, format!("{row}: seal"));
        }
    }
    let (checks, lines) = (failed.len(), failed.join("\n"));
    assert!(failed.is_empty(), "{checks} checks failed:\n{lines}");
}

#[test]
fn a_holder_volume_entry_beside_each_reservation_report_field_decodes_as_it_stands() {
    let (state, entries) = owner_serving();
    let clean = record_basis(VolumeEntry {
        withdrawal: Some(Withdrawal::HolderVolume),
        flip: false,
        ..entries[0]
    });
    let evidence = [
        VolumeEntry {
            report_age_us: entries[0].report_age_us,
            ..clean
        },
        VolumeEntry {
            own_records: entries[0].own_records,
            ..clean
        },
        VolumeEntry {
            registrants: entries[0].registrants,
            ..clean
        },
    ];
    for evidenced in evidence {
        assert_ne!(
            evidenced,
            record_basis(evidenced),
            "premise: the entry carries one reservation Report field"
        );
        for serving in [serving::State::Withdrawn, serving::State::Closed] {
            let entry = VolumeEntry {
                serving: Some(serving),
                ..evidenced
            };
            let bytes = entry.encode().unwrap();
            assert_eq!(VolumeEntry::decode(&bytes), Ok(entry), "{entry:?}");
            let sealed = writer(1)
                .seal(&state, &[entry], 0, 0)
                .unwrap_or_else(|refused| panic!("the writer seals {entry:?}: {refused:?}"));
            let report = Reader::default()
                .accept(&sealed, key_of)
                .unwrap_or_else(|refused| panic!("the reader accepts {entry:?}: {refused:?}"));
            assert_eq!(
                report.entries,
                [entry],
                "the authenticated reader takes the sealed entry as the writer was given it"
            );
        }
    }
}

/// The public entry codec: `VolumeEntry::encode` returns only bytes `VolumeEntry::decode` accepts, so an entry with a
/// checkpoint age and no checkpoint, or with a gauge above its limit, refuses at both and at `Writer::seal` with
/// `Field`, and a label byte one past its table refuses at the decoder with `Flag`.
#[test]
fn the_entry_codec_refuses_what_its_decoder_refuses() {
    let (state, entries) = owner_serving();
    let base = entries[0];
    let aged = VolumeEntry {
        checkpoint: None,
        ..base
    };
    let over = VolumeEntry {
        attaches: Gauge::Known {
            used: 4,
            limit: NonZeroU64::new(3).unwrap(),
        },
        ..base
    };
    for invalid in [aged, over] {
        assert_eq!(invalid.encode(), Err(ReportError::Field));
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&invalid)),
            Err(ReportError::Field)
        );
        let refused = writer(1).seal(&state, &[invalid], 0, 0);
        assert_eq!(refused, Err(SealError::Field(ReportError::Field)));
    }
    let mut past = base.encode().unwrap();
    past[label_offset("role") - ENTRY] = ROLES.len() as u8 + 1;
    assert_eq!(VolumeEntry::decode(&past), Err(ReportError::Flag));
    let unserved = VolumeEntry {
        serving: None,
        withheld: true,
        ..base
    };
    assert_eq!(unserved.encode(), Err(ReportError::Flag));
    let refused = writer(1).seal(&state, &[unserved], 0, 0);
    assert_eq!(refused, Err(SealError::Field(ReportError::Flag)));
}

/// Each second-byte flag owns a value bit and a known bit four above it, so it reads unavailable, false or true
/// through the codec and the contract's wire table, and a value bit without its known bit refuses with `Flag`.
#[test]
fn second_byte_flags_distinguish_unknown_false_and_true() {
    let contract = contract();
    let (state, entries) = owner_serving();
    for at in 0..4 {
        for (value, byte) in [
            (None, 0u8),
            (Some(false), 0x10 << at),
            (Some(true), 0x11 << at),
        ] {
            let flag = |bit: usize| if bit == at { value } else { None };
            let entry = VolumeEntry {
                named: flag(0),
                roll_due: flag(1),
                roll_active: flag(2),
                publication_due: flag(3),
                ..entries[0]
            };
            let bytes = sealed(1, &state, &[entry]);
            assert_eq!(bytes[ENTRY + 201], byte, "flag {at} {value:?}");
            let report = Reader::default().accept(&bytes, key_of).unwrap();
            assert_wire_report(&contract, &bytes, &view(&report), "a second-byte flag");
            assert_eq!(report.entries, [entry]);
            if value == Some(true) {
                let unknown = edited(&bytes, |bytes| bytes[ENTRY + 201] = 1 << at);
                let refused = Reader::default().accept(&unknown, key_of);
                assert_eq!(
                    refused,
                    Err(ReportError::Flag),
                    "flag {at} without its known bit"
                );
            }
        }
    }
}

/// The member counts of the host part read a known empty population as 0 of 0, apart from an unavailable one, and
/// refuse a count above its population with `Field`.
#[test]
fn member_counts_tell_an_empty_population_from_a_missing_one() {
    let (state, entries) = owner_serving();
    let empty = Members::Known { used: 0, limit: 0 };
    for counts in [empty, Members::Unavailable] {
        let host = HostState {
            detector: Detector {
                peers: counts,
                ..state.detector
            },
            producer_missing: counts,
            ..state
        };
        let bytes = sealed(1, &host, &[]);
        assert_eq!(Reader::default().accept(&bytes, key_of).unwrap().host, host);
    }
    let sealed_empty = |counts| {
        let host = HostState {
            producer_missing: counts,
            ..state
        };
        sealed(1, &host, &entries)
    };
    assert_ne!(sealed_empty(empty), sealed_empty(Members::Unavailable));
    let over = HostState {
        producer_missing: Members::Known { used: 1, limit: 0 },
        ..state
    };
    let refused = writer(1).seal(&over, &entries, 0, 0);
    assert_eq!(refused, Err(SealError::Field(ReportError::Field)));
}

/// The recovery part's field rules: a known attempt count of zero with no kind seals, accepts beside other entries
/// and round-trips; with no kind, an outcome, a check, a next step, a store class or an age refuses with `Field`; a
/// check, a next step or a store class beside a running or completed outcome refuses with `Field`, while a refused
/// or unavailable outcome carries all three; and a retention account whose failed or unread units carry no first
/// damage refuses with `Field`, while one with a damage and no failed unit accepts.
#[test]
fn recovery_fields_follow_their_kind_outcome_and_damage() {
    let (state, entries) = owner_serving();
    let blank = standby_unavailable().1[0];
    let unattempted = VolumeEntry {
        recovery: Recovery {
            attempts: Some(0),
            ..Recovery::UNAVAILABLE
        },
        ..blank
    };
    let unavailable = VolumeEntry {
        volume: volume("vol-0c"),
        ..blank
    };
    let report = [unattempted, entries[0], unavailable];
    let bytes = sealed(1, &state, &report);
    assert_eq!(
        Reader::default().accept(&bytes, key_of).unwrap().entries,
        report
    );
    assert_eq!(
        unattempted
            .encode()
            .and_then(|bytes| VolumeEntry::decode(&bytes)),
        Ok(unattempted)
    );
    let refusing = Recovery {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::TakeOver),
        next: Some(RecoveryNext::Restart),
        store: Some(StoreClass::Unknown),
        attempts: Some(1),
        age_us: Some(5),
    };
    let unkinded = Recovery::UNAVAILABLE;
    let with = |recovery| VolumeEntry { recovery, ..blank };
    let refused = [
        Recovery {
            outcome: Some(RecoveryOutcome::Running),
            ..unkinded
        },
        Recovery {
            check: refusing.check,
            ..unkinded
        },
        Recovery {
            next: refusing.next,
            ..unkinded
        },
        Recovery {
            store: refusing.store,
            ..unkinded
        },
        Recovery {
            age_us: Some(0),
            ..unkinded
        },
    ]
    .into_iter()
    .chain(
        [RecoveryOutcome::Running, RecoveryOutcome::Completed]
            .into_iter()
            .flat_map(|outcome| {
                let settled = Recovery {
                    outcome: Some(outcome),
                    check: None,
                    next: None,
                    store: None,
                    ..refusing
                };
                [
                    Recovery {
                        check: refusing.check,
                        ..settled
                    },
                    Recovery {
                        next: refusing.next,
                        ..settled
                    },
                    Recovery {
                        store: refusing.store,
                        ..settled
                    },
                ]
            }),
    );
    for recovery in refused {
        assert_eq!(
            with(recovery).encode(),
            Err(ReportError::Field),
            "{recovery:?}"
        );
        let sealed = writer(1).seal(&state, &[with(recovery)], 0, 0);
        assert_eq!(sealed, Err(SealError::Field(ReportError::Field)));
    }
    for outcome in [Some(RecoveryOutcome::Refused), None] {
        let entry = with(Recovery {
            outcome,
            ..refusing
        });
        let bytes = sealed(1, &state, &[entry]);
        assert_eq!(
            Reader::default().accept(&bytes, key_of).unwrap().entries,
            [entry]
        );
    }
    let account = entries[0].retention.unwrap();
    for (failed_units, unread_units) in [(1, 0), (0, 1)] {
        let entry = VolumeEntry {
            retention: Some(Retention {
                first_damage: None,
                failed_units,
                unread_units,
                ..account
            }),
            ..blank
        };
        assert_eq!(
            entry.encode(),
            Err(ReportError::Field),
            "{failed_units} {unread_units}"
        );
    }
    let cross = |first_damage, units| VolumeEntry {
        retention: Some(Retention {
            first_damage: Some(first_damage),
            failed_units: units,
            unread_units: units,
            ..account
        }),
        ..blank
    };
    for (first_damage, units) in [(Damage::Content, 0), (Damage::Unread, 1)] {
        let entry = cross(first_damage, units);
        assert_eq!(
            entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
            Ok(entry),
            "{first_damage:?}"
        );
    }
    // `Unread` requires `unread_units > 0`; `Header`, `Chunk` and `Units` require `failed_units > 0`.
    for (first_damage, failed_units, unread_units) in [
        (Damage::Unread, 1, 0),
        (Damage::Unread, 0, 0),
        (Damage::Header, 0, 1),
        (Damage::Chunk, 0, 0),
        (Damage::Units, 0, 2),
    ] {
        let entry = VolumeEntry {
            retention: Some(Retention {
                first_damage: Some(first_damage),
                failed_units,
                unread_units,
                ..account
            }),
            ..blank
        };
        assert_eq!(entry.encode(), Err(ReportError::Field), "{first_damage:?}");
    }
    // A store class names the error of a refusing check, so it needs one.
    let unchecked = with(Recovery {
        check: None,
        ..refusing
    });
    assert_eq!(unchecked.encode(), Err(ReportError::Field));
    let sealed_unchecked = writer(1).seal(&state, &[unchecked], 0, 0);
    assert_eq!(sealed_unchecked, Err(SealError::Field(ReportError::Field)));
    // A completed attempt with a check fails before a later malformed phase byte.
    let mut both = with(Recovery {
        outcome: Some(RecoveryOutcome::Completed),
        next: None,
        store: None,
        ..refusing
    })
    .encode()
    .unwrap_err();
    assert_eq!(both, ReportError::Field);
    let mut bytes = with(refusing).encode().unwrap();
    bytes[label_offset("recovery.outcome") - ENTRY] = 2;
    bytes[label_offset("phase") - ENTRY] = u8::MAX;
    both = VolumeEntry::decode(&bytes).unwrap_err();
    assert_eq!(
        both,
        ReportError::Field,
        "the outcome rule sits at the store label"
    );
    // Known milestone times follow the recorder's order, equal ticks included, and the retained time is the live
    // time; a fill or first hit before live, a load after live and a retained time apart from live refuse.
    let timed = |times| VolumeEntry { times, ..blank };
    let ordered = RecoveryTimes {
        loaded_us: Some(40),
        live_us: Some(90),
        first_hit_us: Some(90),
        retained_us: Some(90),
        fill_us: Some(120),
    };
    assert_eq!(
        timed(ordered)
            .encode()
            .and_then(|bytes| VolumeEntry::decode(&bytes)),
        Ok(timed(ordered))
    );
    for times in [
        RecoveryTimes {
            first_hit_us: Some(89),
            ..ordered
        },
        RecoveryTimes {
            fill_us: Some(89),
            ..ordered
        },
        RecoveryTimes {
            loaded_us: Some(91),
            ..ordered
        },
        RecoveryTimes {
            retained_us: Some(91),
            ..ordered
        },
        RecoveryTimes {
            live_us: None,
            first_hit_us: Some(89),
            ..ordered
        },
    ] {
        assert_eq!(timed(times).encode(), Err(ReportError::Field), "{times:?}");
    }
    // A known empty suffix backlog reads no lag, and the history pressure counts three resources.
    let backlog = |blocks, flush_lag_us| VolumeEntry {
        suffix: Backlog {
            blocks,
            flush_lag_us,
        },
        ..blank
    };
    assert!(backlog(known(0, 8), Some(0)).encode().is_ok());
    assert!(backlog(known(1, 8), Some(0)).encode().is_ok());
    assert!(backlog(Gauge::Unavailable, Some(5)).encode().is_ok());
    assert_eq!(
        backlog(known(0, 8), Some(1)).encode(),
        Err(ReportError::Field)
    );
    let full = |gauge| VolumeEntry {
        pressure: Pressure {
            full: gauge,
            ..blank.pressure
        },
        ..blank
    };
    for used in 0..=3 {
        assert!(full(known(used, 3)).encode().is_ok(), "{used} of 3");
    }
    for limit in [1, 4] {
        assert_eq!(
            full(known(1, limit)).encode(),
            Err(ReportError::Field),
            "1 of {limit}"
        );
        let sealed_full = writer(1).seal(&state, &[full(known(1, limit))], 0, 0);
        assert_eq!(sealed_full, Err(SealError::Field(ReportError::Field)));
    }
}

/// CLOSED-LABELS at each table's end: a label byte one past its table refuses with `Flag`, and so does a label byte
/// replaced by each byte of a volume identifier that lies past its table, so such an identity byte passes as no
/// label.
#[test]
fn label_bytes_refuse_past_their_tables_and_identity_bytes() {
    let contract = contract();
    let base = unhex(
        contract["cases"]["owner-serving"]["bytes"]
            .as_str()
            .unwrap(),
    );
    let identity = b"vol-0123456789abcdef";
    for (field, labels) in contract["labels"].as_object().unwrap() {
        let first = contract["label_first_code"][field].as_u64().unwrap() as usize;
        if ["load_cause", "clock_class"].contains(&field.as_str()) {
            // The cause and the class share the three-bit code of bits 3, 4 and 7, whose one value past both
            // tables is 7: all three bits set.
            let bytes = edited(&base, |bytes| {
                bytes[ENTRY + 37] |= 0x98;
                bytes[label_offset("load_refusal")] = 1;
            });
            let refused = Reader::default().accept(&bytes, key_of);
            assert_eq!(refused, Err(ReportError::Flag), "{field}");
            continue;
        }
        let past = first + labels.as_array().unwrap().len();
        let codes = [u8::try_from(past).unwrap()].into_iter().chain(
            identity
                .iter()
                .copied()
                .filter(|&code| usize::from(code) >= past),
        );
        for code in codes {
            let bytes = edited(&base, |bytes| bytes[label_offset(field)] = code);
            let refused = Reader::default().accept(&bytes, key_of);
            assert_eq!(refused, Err(ReportError::Flag), "{field} {code}");
        }
    }
}

/// The recorded-holder and no-holder holds and the unverified withdrawal read labels of their own beside the Report-triggered causes, and a
/// conversion that folds the recorded-holder hold into `report` fails the check.
#[test]
fn the_hold_causes_read_their_own_withdrawal_labels() {
    let split = |convert: fn(Cause) -> Withdrawal| {
        let causes = [
            Cause::Report(ReportTrigger::new(NotSole::ForeignHolder).unwrap()),
            Cause::RecordedHolder,
            Cause::Unheld,
            Cause::Unverified,
        ];
        causes.map(|cause| withdrawal_label(convert(cause)))
            == ["report", "recorded-holder", "unheld", "unverified"]
    };
    assert!(split(Withdrawal::from));
    let folded: fn(Cause) -> Withdrawal = |cause| match cause {
        Cause::RecordedHolder => Withdrawal::Report,
        cause => Withdrawal::from(cause),
    };
    assert!(
        !split(folded),
        "control: the recorded-holder hold folded into report"
    );
}

/// The contract's sentence for `entries.registrants` names the Reports the parser refuses that read
/// `foreign-registrant`. Each row holds one parser refusal and the words the sentence names it by, `None` for a
/// refusal that reads another label: the refusals whose sole-registrant refusal converts to the label are the rows
/// with words, and the sentence names those words and no others.
#[test]
fn the_registrants_sentence_names_the_parser_refusals_that_read_foreign_registrant() {
    use crate::failover::identity::IdentityError;
    use crate::storage::device::ReportError as Parse;
    let label = "foreign-registrant";
    let contract = contract();
    let text = contract["units"]["entries.registrants"].as_str().unwrap();
    let named: BTreeSet<&str> = text
        .split_once("a Report the parser refuses for ")
        .and_then(|(_, rest)| rest.split_once(&format!(" reads {label}")))
        .map(|(refusals, _)| refusals.split(" or for ").collect())
        .unwrap_or_default();
    let mut reading = BTreeSet::new();
    for (refusal, words) in [
        (Parse::Truncated, None),
        (Parse::ExhidLength, None),
        (
            Parse::Identity(IdentityError::ExhidZero),
            Some("a key or host ID outside the ownership identity codec"),
        ),
        (Parse::DuplicateKey, Some("one key under two host IDs")),
        (Parse::DuplicateOwnHostId { records: 2 }, None),
        (Parse::OwnHostIdKey, None),
        (Parse::ReservationType(1), None),
        (Parse::ReservationType(7), None),
        (Parse::Inconclusive { regctl: 9 }, None),
        (Parse::OutputShort, None),
        (Parse::Unchecked, None),
    ] {
        assert_eq!(
            kebab(Registrants::from(refusal.refusal())) == label,
            words.is_some(),
            "{refusal:?}"
        );
        reading.extend(words);
    }
    assert_eq!(named, reading);
}

/// WRITER-SEQUENCE, the key binding and the schema gate: a sequence at or below its writer's high-water is dropped,
/// a forged report moves no high-water, the key lookup receives the header's host and a report naming another host
/// under this host's key refuses, boots are separate writers, the boot with the lowest highest seal time leaves the
/// window, an evicted boot's replay drops, a full window rejects another boot sealed at or below its lowest kept
/// seal time, and an input under 6 bytes or an unknown schema of any length refuses before the key lookup or any
/// later field, leaving the reader unchanged.
#[test]
fn writer_sequence_and_schema() {
    let (state, entries) = standby_unavailable();
    let report = |boot: [u8; 16], next, at| {
        fixed(host(WRITER_HOST), boot, next)
            .seal(&state, &entries, at, 0)
            .unwrap()
    };
    let writer_host = host(WRITER_HOST);
    let asked = Cell::new(None);
    let bound = |host: Host| {
        asked.set(Some(host));
        let key = if host == writer_host { KEY } else { [0x6C; 32] };
        Some(ReportKey::derive(&key))
    };
    assert!(Reader::default().accept(&report(BOOT, 1, 0), bound).is_ok());
    assert_eq!(asked.get(), Some(writer_host));
    let impostor = fixed(host(2), BOOT, 1)
        .seal(&state, &entries, 0, 0)
        .unwrap();
    assert_eq!(
        Reader::default().accept(&impostor, bound),
        Err(ReportError::Tag),
        "a report naming another host verifies only under that host's key"
    );
    assert_eq!(asked.get(), Some(host(2)));
    let mut reader = Reader::default();
    for (next, accepted) in [(1, true), (2, true), (2, false), (1, false), (3, true)] {
        let result = reader.accept(&report(BOOT, next, 0), key_of);
        match accepted {
            true => assert_eq!(result.unwrap().sequence, next),
            false => assert_eq!(result, Err(ReportError::Duplicate)),
        }
    }
    let mut forged = report(BOOT, 100, 0);
    let last = forged.len() - 1;
    forged[last] ^= 1;
    assert_eq!(reader.accept(&forged, key_of), Err(ReportError::Tag));
    assert_eq!(
        reader.accept(&report(BOOT, 4, 0), key_of).unwrap().sequence,
        4
    );
    let keyless = reader.accept(&report(BOOT, 5, 0), |_| None);
    assert_eq!(keyless, Err(ReportError::Writer));
    assert!(reader.accept(&report([0x11; 16], 1, 10), key_of).is_ok());
    assert!(reader.accept(&report(BOOT, 5, 20), key_of).is_ok());
    for (boot, at) in [(0x12, 30), (0x13, 40), (0x14, 50)] {
        assert!(reader.accept(&report([boot; 16], 1, at), key_of).is_ok());
    }
    let kept = |reader: &Reader| -> Vec<[u8; 16]> {
        boots(reader, writer_host)
            .iter()
            .map(|kept| kept.boot)
            .collect()
    };
    let window = [BOOT, [0x14; 16], [0x12; 16], [0x13; 16]];
    assert_eq!(kept(&reader), window, "the lowest seal leaves");
    for (boot, next, at) in [(0x11, 1, 10), (0x11, 2, 10), (0x21, 1, 5), (0x22, 1, 9)] {
        assert_eq!(
            reader.accept(&report([boot; 16], next, at), key_of),
            Err(ReportError::Duplicate),
            "a boot outside the window sealed at or below the lowest kept seal time drops: {boot:x} {next}"
        );
    }
    assert_eq!(kept(&reader), window);
    assert!(reader.accept(&report([0x15; 16], 1, 60), key_of).is_ok());
    let window = [[0x15; 16], [0x14; 16], [0x12; 16], [0x13; 16]];
    assert_eq!(kept(&reader), window);
    assert_eq!(
        reader.accept(&report(BOOT, 5, 20), key_of),
        Err(ReportError::Duplicate),
        "the evicted boot's replay drops"
    );
    // A boot sealed at or before the lowest kept seal time drops and the kept set stays.
    for at in [25, 30] {
        let dropped = reader.accept(&report([0x31; 16], 1, at), key_of);
        assert_eq!(dropped, Err(ReportError::Duplicate), "sealed at {at}");
    }
    assert_eq!(kept(&reader), window);
    // The lowest seal leaves even when its boot reported last, so acceptance order evicts nothing.
    assert!(reader.accept(&report([0x12; 16], 2, 31), key_of).is_ok());
    assert!(reader.accept(&report([0x40; 16], 1, 35), key_of).is_ok());
    assert_eq!(
        kept(&reader),
        [[0x15; 16], [0x14; 16], [0x40; 16], [0x13; 16]]
    );
    let replay = reader.accept(&report([0x12; 16], 3, 31), key_of);
    assert_eq!(replay, Err(ReportError::Duplicate));
    // A kept boot keeps its highest seal time, so after a boot whose clock stepped back leaves, the lowest kept seal
    // time still covers its earlier report.
    let mut stepped = Reader::default();
    let high = report([0x51; 16], 1, 100);
    for bytes in [&high, &report([0x51; 16], 2, 50)] {
        assert!(stepped.accept(bytes, key_of).is_ok());
    }
    for (boot, at) in [(0x52, 200), (0x53, 300), (0x54, 400), (0x55, 500)] {
        assert!(stepped.accept(&report([boot; 16], 1, at), key_of).is_ok());
    }
    assert_eq!(stepped.accept(&high, key_of), Err(ReportError::Duplicate));
    // A boot whose clock stepped back keeps its highest seal time in a full window, so the boot that leaves for a
    // newer one is the boot with the lowest highest seal time.
    let mut full = Reader::default();
    for (boot, next, at) in [
        (0x61, 1, 100),
        (0x61, 2, 50),
        (0x62, 1, 80),
        (0x63, 1, 90),
        (0x64, 1, 95),
        (0x65, 1, 96),
    ] {
        assert!(full.accept(&report([boot; 16], next, at), key_of).is_ok());
    }
    assert_eq!(
        kept(&full),
        [[0x61; 16], [0x65; 16], [0x63; 16], [0x64; 16]],
        "the boot sealed at 80 leaves, and the boot that sealed at 100 and then at 50 stays"
    );
    let kept = boots(&reader, writer_host).to_vec();

    for found in [0, 1, 0xFFFF] {
        let mut garbled = report(BOOT, 6, 0);
        garbled[4..6].copy_from_slice(&u16::to_be_bytes(found));
        garbled[6..].fill(0xEE);
        let mut oversized = garbled.clone();
        oversized.resize(MAX_LEN + 1, 0xEE);
        for bytes in [&garbled[..], &garbled[..6], &oversized[..]] {
            let calls = Cell::new(0);
            let refused = reader.accept(bytes, |_| {
                calls.set(calls.get() + 1);
                Some(ReportKey::derive(&KEY))
            });
            assert_eq!(refused, Err(ReportError::Schema { found }));
            assert_eq!(calls.get(), 0);
        }
    }
    let calls = Cell::new(0);
    for len in [0, 1, 5] {
        let refused = reader.accept(&report(BOOT, 7, 0)[..len], |_| {
            calls.set(calls.get() + 1);
            None
        });
        assert_eq!(refused, Err(ReportError::Length), "{len} bytes");
    }
    assert_eq!(calls.get(), 0);
    assert_eq!(boots(&reader, writer_host), kept);
}

/// WRITER-SEQUENCE for a boot outside a full window: the reader admits it once its seal time exceeds the oldest
/// kept boot's, and a kept boot's lower sequences drop by its high-water.
#[test]
fn a_boot_outside_the_window_drops_until_its_clock_passes_the_oldest_kept_boot() {
    let (state, entries) = standby_unavailable();
    let report = |boot: u8, next, at| {
        fixed(host(WRITER_HOST), [boot; 16], next)
            .seal(&state, &entries, at, 0)
            .unwrap()
    };
    let mut reader = Reader::default();
    for (boot, at) in [(0x52, 200), (0x53, 300), (0x54, 400), (0x55, 500)] {
        assert!(reader.accept(&report(boot, 1, at), key_of).is_ok());
    }
    let kept = boots(&reader, host(WRITER_HOST)).to_vec();
    for (next, at) in [(2, 150), (1, 160), (2, 150)] {
        assert_eq!(
            reader.accept(&report(0x61, next, at), key_of),
            Err(ReportError::Duplicate),
            "sequence {next} sealed at {at} before every kept boot"
        );
    }
    assert_eq!(boots(&reader, host(WRITER_HOST)), kept);
    assert_eq!(
        reader
            .accept(&report(0x61, 3, 250), key_of)
            .unwrap()
            .sequence,
        3
    );
    assert_eq!(
        reader.accept(&report(0x61, 1, 260), key_of),
        Err(ReportError::Duplicate),
        "a kept boot drops a lower sequence sealed later"
    );
    assert_eq!(
        reader.accept(&report(0x52, 2, 210), key_of),
        Err(ReportError::Duplicate),
        "the evicted boot's later seal time is below the new oldest kept boot"
    );
}

/// `accept_boot` names the slot of each accepted report's boot: a new boot takes the next slot until [`BOOTS`] are
/// kept, then the slot of the lowest seal time, the first on a tie, and a kept boot's higher sequence keeps its slot.
#[test]
fn accept_boot_names_the_slot_the_reader_keeps_the_boot_in() {
    let (state, entries) = standby_unavailable();
    let report = |boot: u8, next, at| {
        fixed(host(WRITER_HOST), [boot; 16], next)
            .seal(&state, &entries, at, 0)
            .unwrap()
    };
    let mut reader = Reader::default();
    let mut admitted = |bytes: Vec<u8>| reader.accept_boot(&bytes, key_of).unwrap().1;
    let new = |slot| BootAdmission::New { slot };
    let kept = |slot| BootAdmission::Kept { slot };
    for (slot, (boot, at)) in [(0x52, 300), (0x53, 200), (0x54, 400), (0x55, 200)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(admitted(report(boot, 1, at)), new(slot));
    }
    assert_eq!(
        admitted(report(0x56, 1, 500)),
        new(1),
        "the first of two slots sealed at 200"
    );
    assert_eq!(admitted(report(0x57, 1, 600)), new(3));
    assert_eq!(admitted(report(0x54, 2, 410)), kept(2));
    assert_eq!(admitted(report(0x52, 2, 310)), kept(0));
    assert_eq!(admitted(report(0x58, 1, 700)), new(0));
}

#[test]
fn two_boots_of_one_writer_that_both_seal_are_each_admitted_at_their_own_sequence() {
    let (state, entries) = standby_unavailable();
    let (older, newer) = ([0xA1; 16], [0xB2; 16]);
    let new = |slot| Ok(BootAdmission::New { slot });
    let kept = |slot| Ok(BootAdmission::Kept { slot });
    let replay = Err(ReportError::Duplicate);
    let schedule = [
        (older, 1, 100, new(0)),
        (older, 2, 110, kept(0)),
        (newer, 1, 120, new(1)),
        (older, 3, 130, kept(0)),
        (newer, 2, 140, kept(1)),
        (older, 3, 130, replay),
        (newer, 1, 120, replay),
        (older, 4, 150, kept(0)),
    ];
    let statuses_of = |boot: [u8; 16]| -> Vec<Vec<u8>> {
        let mut writer = status::tests::writer_at(boot);
        let first = schedule
            .iter()
            .filter(|(of, .., answer)| *of == boot && answer.is_ok());
        first
            .map(|&(_, sequence, at, _)| {
                let (zones, elapsed) = ([status::tests::sample(1, 3)], sequence * PERIOD.get());
                writer.seal(&zones, SEALED + at, elapsed).unwrap()
            })
            .collect()
    };
    let statuses = [statuses_of(older), statuses_of(newer)];
    let (mut reports, mut status_reader) = (Reader::default(), status::StatusReader::default());
    for (boot, sequence, at, answer) in schedule {
        let named = (boot, sequence);
        let report = fixed(host(WRITER_HOST), boot, sequence)
            .seal(&state, &entries, SEALED + at, 0)
            .unwrap();
        let admitted = reports.accept_boot(&report, key_of);
        assert_eq!(
            admitted.map(|(report, slot)| ((report.writer.boot, report.sequence), slot)),
            answer.map(|slot| (named, slot)),
            "the report of sequence {sequence} sealed at {at}"
        );
        let status = &statuses[usize::from(boot == newer)][sequence as usize - 1];
        let admitted = status_reader.accept(status, status::tests::key_of);
        assert_eq!(
            admitted.map(|status| (status.writer.boot, status.sequence)),
            answer.map(|_| named),
            "the status of sequence {sequence} sealed at {at}"
        );
    }
    let held = |boot, sequence, at| KeptBoot {
        boot,
        sequence,
        sealed_at_us: SEALED + at,
    };
    assert_eq!(
        boots(&reports, host(WRITER_HOST)),
        [held(older, 4, 150), held(newer, 2, 140)],
        "each boot keeps its own high-waters"
    );
}

/// A boot's `sealed_at_us` stays nondecreasing across wall-clock steps, so a delayed lower sequence of a kept boot
/// drops by its high-water, and after the boot leaves the window its earlier reports, including a replay of an
/// accepted one, drop by the lowest kept seal time.
#[test]
fn an_evicted_boot_s_earlier_reports_drop_after_a_wall_clock_step() {
    let (state, entries) = standby_unavailable();
    let writer_host = host(WRITER_HOST);
    let mut stepped = fixed(writer_host, [0x51; 16], 1);
    let first = stepped.seal(&state, &entries, 1_000, 0).unwrap();
    let second = stepped.seal(&state, &entries, 100, PERIOD.get()).unwrap();
    let report = |boot: u8, at| {
        fixed(writer_host, [boot; 16], 1)
            .seal(&state, &entries, at, 0)
            .unwrap()
    };
    let mut reader = Reader::default();
    let accepted = reader.accept(&second, key_of).unwrap();
    for at in [200, 300, 400, 500] {
        assert!(reader.accept(&report(at as u8, at), key_of).is_ok());
    }
    assert_eq!(
        reader.accept(&first, key_of),
        Err(ReportError::Duplicate),
        "the delayed lower sequence"
    );
    assert_eq!(
        (accepted.sequence, accepted.sealed_at_us),
        (2, 1_000),
        "a backward step repeats the previous stamp"
    );
    for at in [1_100, 1_200, 1_300, 1_400] {
        assert!(reader.accept(&report((at / 100) as u8, at), key_of).is_ok());
    }
    let kept = |reader: &Reader| -> BTreeSet<[u8; 16]> {
        boots(reader, writer_host)
            .iter()
            .map(|kept| kept.boot)
            .collect()
    };
    assert_eq!(
        kept(&reader),
        [[11; 16], [12; 16], [13; 16], [14; 16]].into()
    );
    for replay in [&first, &second] {
        assert_eq!(reader.accept(replay, key_of), Err(ReportError::Duplicate));
    }
    let third = stepped
        .seal(&state, &entries, 1_500, 2 * PERIOD.get())
        .unwrap();
    let accepted = reader.accept(&third, key_of).unwrap();
    assert_eq!((accepted.sequence, accepted.sealed_at_us), (3, 1_500));
    assert_eq!(
        kept(&reader),
        [[0x51; 16], [12; 16], [13; 16], [14; 16]].into()
    );
    assert_eq!(reader.accept(&second, key_of), Err(ReportError::Duplicate));
}

pub(crate) fn authority(
    state: serving::State,
    epoch: u32,
    withdrawal: Option<Cause>,
) -> AuthorityReport {
    AuthorityReport {
        state,
        tenure: (
            ShardGeneration::new(3).unwrap(),
            ActivatedEpoch::new(epoch).unwrap(),
        ),
        report_age_us: None,
        basis: Some(crate::storage::Basis::Report),
        freshness_age_us: None,
        withdrawal,
        flip: None,
        refusal: None,
        withheld: false,
        own_records: None,
        pending: false,
        registrants: None,
        hold: crate::storage::HoldState::Clear,
    }
}

fn shard_record(generation: u64) -> ShardRecord {
    ShardRecord {
        generation: ShardGeneration::new(generation).unwrap(),
        ..crate::storage::store_tests::record()
    }
}

/// The exit status is an observation keyed by operation identity: one request moves through withdrawal, waiting
/// and exit, ignoring records of another shard or a lower generation; another waits at its receipt tenure through
/// repeated views, a restarted authority's included, until a refusal that names it restarts it, and a successor
/// record and a later refusal leave the restart in place; a third restarts on a refusal that
/// names it; a fourth stays received under a later generation while its authority serves,
/// then exits on a withdrawal, since a successor ranks first; a fifth ignores a same-generation record under
/// another owner with no more attempts than the receipt's and exits on one with more; a closed authority withdraws
/// a sixth, which stays withdrawn with no record; a serving authority keeps a seventh received; a refusal restarts
/// an eighth from waiting; a new operation replaces a withdrawn ninth, and a refusal restarts it from withdrawn; a
/// resumed tenth keeps its status through a withdrawal and a refusal; each status, the `restarting-deadline` label
/// included, crosses seal and accept with its identity, and the build identity is the running executable's.
#[test]
fn exit_status_and_build_identity() {
    let (state, entries) = standby_unavailable();
    let mut reader = Reader::default();
    let mut next = 1;
    let mut carried = |exit: Option<Exit>| {
        let entry = VolumeEntry { exit, ..entries[0] };
        let sealed = sealed(next, &state, &[entry]);
        next += 1;
        reader.accept(&sealed, key_of).unwrap().entries[0].exit
    };
    let tracked = shard_record(3);
    let mut tracker = ExitTracker::new(tracked.shard, tracked.owner);
    let other_shard = ShardRecord {
        shard: Shard::new(tracked.shard.get() + 1).unwrap(),
        ..shard_record(9)
    };
    let serving3 = authority(serving::State::Serving, 2, None);
    let planned = authority(serving::State::Withdrawn, 2, Some(Cause::Planned));
    let a = operation(0xA1);
    let status = |tracker: &ExitTracker| tracker.last().map(|exit| exit.status);
    tracker.received(a, &serving3);
    let steps = [
        (serving3, None, ExitStatus::Received),
        (planned, None, ExitStatus::Withdrawn),
        (planned, Some(other_shard), ExitStatus::Withdrawn),
        (planned, Some(shard_record(2)), ExitStatus::Withdrawn),
        (planned, Some(shard_record(3)), ExitStatus::Waiting),
        (planned, Some(shard_record(4)), ExitStatus::Exited),
        (serving3, Some(shard_record(3)), ExitStatus::Exited),
    ];
    for (step, (authority, shard, expected)) in steps.into_iter().enumerate() {
        tracker.observe(&authority, shard.as_ref());
        tracker.received(a, &authority);
        assert_eq!(status(&tracker), Some(expected), "step {step}");
        assert_eq!(carried(tracker.last()), tracker.last());
        assert_eq!(tracker.last().unwrap().operation, a);
    }

    let b = operation(0xB2);
    tracker.received(b, &serving3);
    tracker.observe(&planned, None);
    tracker.observe(&planned, Some(&shard_record(3)));
    assert_eq!(status(&tracker), Some(ExitStatus::Waiting));
    let restarted = authority(serving::State::Serving, 4, None);
    for (authority, shard) in [
        (planned, Some(shard_record(3))),
        (planned, None),
        (restarted, Some(shard_record(3))),
    ] {
        tracker.observe(&authority, shard.as_ref());
        let waiting = Some(ExitStatus::Waiting);
        assert_eq!(status(&tracker), waiting, "a waiting request stays");
    }
    let volume = Some(ExitStatus::Restarting(Restart::Refused(Stale::Volume)));
    tracker.refused(b, Stale::Volume);
    assert_eq!(status(&tracker), volume, "a refusal from waiting");
    tracker.observe(&planned, Some(&shard_record(4)));
    tracker.refused(b, Stale::Target);
    assert_eq!(status(&tracker), volume, "a restart has ended");
    assert_eq!(carried(tracker.last()), tracker.last());
    let reserved = Some(Exit {
        operation: b,
        status: ExitStatus::Restarting(Restart::Deadline),
    });
    assert_eq!(carried(reserved), reserved, "the reserved deadline label");

    let c = operation(0xC3);
    tracker.received(c, &serving3);
    tracker.refused(a, Stale::Target);
    assert_eq!(status(&tracker), Some(ExitStatus::Received));
    tracker.refused(c, Stale::Target);
    tracker.refused(c, Stale::Volume);
    let refused = Some(ExitStatus::Restarting(Restart::Refused(Stale::Target)));
    assert_eq!(status(&tracker), refused);
    assert_eq!(carried(tracker.last()), tracker.last());
    assert_eq!(carried(tracker.last()).unwrap().operation, c);
    let d = operation(0xD4);
    tracker.received(d, &serving3);
    for view in 0..2 {
        tracker.observe(&serving3, Some(&shard_record(4)));
        let received = Some(ExitStatus::Received);
        assert_eq!(
            status(&tracker),
            received,
            "a serving owner has not exited: view {view}"
        );
    }
    tracker.observe(&planned, Some(&shard_record(4)));
    assert_eq!(status(&tracker), Some(ExitStatus::Exited));
    let [predecessor, handed] = [1, 2].map(|attempts| ShardRecord {
        owner: host(SPARE),
        attempts,
        ..shard_record(3)
    });
    tracker.received(operation(0xE5), &serving3);
    tracker.observe(&planned, Some(&predecessor));
    let withdrawn = Some(ExitStatus::Withdrawn);
    assert_eq!(
        status(&tracker),
        withdrawn,
        "no more attempts than the receipt's"
    );
    tracker.observe(&planned, Some(&handed));
    assert_eq!(
        status(&tracker),
        Some(ExitStatus::Exited),
        "a same-generation successor"
    );
    let closed = authority(serving::State::Closed, 2, None);
    tracker.received(operation(0xF6), &serving3);
    for view in 0..2 {
        tracker.observe(&closed, None);
        let withdrawn = Some(ExitStatus::Withdrawn);
        assert_eq!(status(&tracker), withdrawn, "closed, view {view}");
    }
    tracker.received(operation(0x17), &serving3);
    tracker.observe(&serving3, None);
    assert_eq!(
        status(&tracker),
        Some(ExitStatus::Received),
        "a serving authority keeps a received request"
    );
    let h = operation(0x28);
    tracker.received(h, &serving3);
    tracker.observe(&planned, None);
    tracker.observe(&planned, Some(&shard_record(3)));
    tracker.refused(h, Stale::Volume);
    assert_eq!(status(&tracker), volume, "a refusal from waiting");
    let (i, j) = (operation(0x39), operation(0x4A));
    tracker.received(i, &serving3);
    tracker.observe(&planned, None);
    tracker.received(j, &serving3);
    let replaced = Exit {
        operation: j,
        status: ExitStatus::Received,
    };
    assert_eq!(tracker.last(), Some(replaced));
    tracker.observe(&planned, None);
    tracker.refused(j, Stale::Target);
    assert_eq!(status(&tracker), refused, "a refusal from withdrawn");
    // A resumed request has ended, so neither a withdrawal nor a refusal replaces it.
    let k = operation(0x5B);
    tracker.received(k, &serving3);
    let resumed = Exit {
        operation: k,
        status: ExitStatus::Resumed(Resume::Cut),
    };
    tracker.last = tracker.last.map(|(_, receipt)| (resumed, receipt));
    tracker.observe(&planned, None);
    assert_eq!(tracker.last(), Some(resumed), "after a withdrawal");
    tracker.refused(k, Stale::Target);
    assert_eq!(tracker.last(), Some(resumed), "after a refusal");

    let running = std::thread::spawn(BuildIdentity::running);
    let mut exe =
        std::io::BufReader::new(std::fs::File::open(std::env::current_exe().unwrap()).unwrap());
    let mut hash = Sha256::new();
    loop {
        let chunk = std::io::BufRead::fill_buf(&mut exe).unwrap();
        if chunk.is_empty() {
            break;
        }
        hash.update(chunk);
        let read = chunk.len();
        std::io::BufRead::consume(&mut exe, read);
    }
    let digest: [u8; 32] = hash.finalize().into();
    let build = running.join().expect("the build reads its own executable");
    assert_eq!(
        build,
        BuildIdentity {
            era: records::ERA,
            digest: Some(digest)
        }
    );
    let running = HostState { build, ..state };
    let sealed = writer(1).seal(&running, &entries, 0, 0).unwrap();
    assert_eq!(
        Reader::default()
            .accept(&sealed, key_of)
            .unwrap()
            .host
            .build,
        build
    );
}

/// The history pressure counts the record's suffixes of `MAX_CHAIN` and the delta blocks its replay requires, from
/// the floor to the last suffix's end, of the region's `J`; `full` counts how many of the chain, the delta history
/// and the share's open window stand at their bound, of three, so a chain at its cap, a history filling the region
/// and a refused share window each add one, a history past the region reads `J` of `J`, a layout with no delta
/// region reads no frontier and counts its history at bound, and an input the producer lacks leaves its gauges
/// unavailable.
#[test]
fn the_history_pressure_reads_the_chain_and_the_required_delta_history() {
    let layout = crate::failover::records::Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 3 * 2 + 16,
        slots: 3,
        slot_units: 2,
        entries: 41,
    };
    let suffix = |epoch: u64, start, end| Suffix {
        session: (3 << 32) | epoch,
        start,
        certified: start,
        end,
    };
    let record = |cut, chain: &[Suffix]| ShardRecord {
        cut,
        ancestry: Ancestry::new(chain).unwrap(),
        ..crate::storage::store_tests::record()
    };
    let cases = [
        (
            record(7, &[]),
            (0, 0, 0),
            "no suffix requires nothing above the cut",
        ),
        (
            record(4, &[suffix(2, 2, 9), suffix(4, 9, 12)]),
            (2, 8, 0),
            "the floor is the cut above the first suffix's start",
        ),
        (
            record(3, &[suffix(2, 3, 19)]),
            (1, 16, 1),
            "a history filling the region reads full",
        ),
        (
            record(
                0,
                &[
                    suffix(2, 0, 2),
                    suffix(4, 2, 4),
                    suffix(6, 4, 6),
                    suffix(8, 6, 8),
                ],
            ),
            (4, 8, 1),
            "a chain at its cap reads full",
        ),
        (
            record(
                0,
                &[
                    suffix(2, 0, 4),
                    suffix(4, 4, 8),
                    suffix(6, 8, 12),
                    suffix(8, 12, 16),
                ],
            ),
            (4, 16, 2),
            "both at their bound",
        ),
    ];
    for (record, (chain, history, full), case) in cases {
        let pressure = Pressure::recorded(Some(&record), Some(&layout), false);
        assert_eq!(
            (pressure.ancestry, pressure.frontier, pressure.full),
            (known(chain, 4), known(history, 16), known(full, 3)),
            "{case}"
        );
        assert_eq!(pressure.quarantine, Gauge::Unavailable);
        let saturated = Pressure::recorded(Some(&record), Some(&layout), true);
        assert_eq!(
            saturated.full,
            known(full + 1, 3),
            "{case}: a full share window"
        );
    }
    let record = record(3, &[suffix(2, 3, 19)]);
    let unlaid = Pressure::recorded(Some(&record), None, false);
    assert_eq!(
        (unlaid.ancestry, unlaid.frontier, unlaid.full),
        (known(1, 4), Gauge::Unavailable, Gauge::Unavailable),
        "without the own volume's layout only the chain is known"
    );
    assert_eq!(
        Pressure::recorded(None, Some(&layout), false),
        unavailable_pressure()
    );
    let narrow = crate::failover::records::Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 3 * 2 + 8,
        ..layout
    };
    let past = Pressure::recorded(Some(&record), Some(&narrow), false);
    assert_eq!(
        (past.frontier, past.full),
        (known(8, 8), known(1, 3)),
        "a history past the region saturates the frontier and counts as full"
    );
    let regionless = crate::failover::records::Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 3 * 2,
        ..layout
    };
    let at_rest = ShardRecord {
        cut: 7,
        ancestry: Ancestry::new(&[]).unwrap(),
        ..crate::storage::store_tests::record()
    };
    let empty = Pressure::recorded(Some(&at_rest), Some(&regionless), false);
    assert_eq!(
        (empty.frontier, empty.full),
        (Gauge::Unavailable, known(1, 3)),
        "a layout with no delta region reads no frontier and holds its history at bound"
    );
}

/// The unresolved-history gauge counts the slots a tenure's possibly-named set holds quarantined or names for a
/// Publish no success settled: none at the tenure's start over a named slot, then one for each unknown Publish, with
/// a pending write naming the named slot and a second write to a counted slot adding nothing.
#[test]
fn the_unresolved_history_gauge_counts_quarantined_and_unsettled_slots() {
    use crate::storage::checkpoint::PossiblyNamed;
    let layout = crate::failover::records::Layout {
        units: crate::failover::records::FIRST_SLOT_UNIT + 3 * 2,
        slots: 3,
        slot_units: 2,
        entries: 41,
    };
    let named = NamedCheckpoint {
        slot: 0,
        session: 2,
        capture: 1,
        units: 1,
    };
    let mut possible = PossiblyNamed::new((Shard::new(7).unwrap(), 2), layout, Some(named));
    assert_eq!(
        Pressure::unresolved(&possible),
        known(0, 3),
        "the named slot is resolved"
    );
    possible.submit(Some(1));
    assert_eq!(
        Pressure::unresolved(&possible),
        known(1, 3),
        "an unknown Publish"
    );
    possible.submit(Some(2));
    assert_eq!(
        Pressure::unresolved(&possible),
        known(2, 3),
        "two unknown Publishes fill the free slots"
    );
    possible.submit(Some(0));
    possible.submit(Some(1));
    assert_eq!(
        Pressure::unresolved(&possible),
        known(2, 3),
        "the named slot and a repeated slot count once at most"
    );
}

#[test]
fn a_draining_exit_withdraws_and_a_resumed_one_keeps_its_reason() {
    let tracked = shard_record(3);
    let serving3 = authority(serving::State::Serving, 2, None);
    let planned = authority(serving::State::Withdrawn, 2, Some(Cause::Planned));
    let status = |tracker: &ExitTracker| tracker.last().map(|exit| exit.status);
    let mut tracker = ExitTracker::new(tracked.shard, tracked.owner);
    tracker.draining();
    assert_eq!(status(&tracker), None, "no request, no status");
    tracker.received(operation(0xA1), &serving3);
    tracker.draining();
    assert_eq!(status(&tracker), Some(ExitStatus::Draining));
    tracker.observe(&serving3, None);
    assert_eq!(status(&tracker), Some(ExitStatus::Draining));
    tracker.observe(&planned, None);
    assert_eq!(status(&tracker), Some(ExitStatus::Withdrawn));
    tracker.resumed(Resume::Cut);
    tracker.draining();
    assert_eq!(
        status(&tracker),
        Some(ExitStatus::Withdrawn),
        "a withdrawn exit stays"
    );
    let mut resumed = ExitTracker::new(tracked.shard, tracked.owner);
    resumed.received(operation(0xB2), &serving3);
    resumed.draining();
    resumed.resumed(Resume::Store);
    let store = Some(ExitStatus::Resumed(Resume::Store));
    assert_eq!(status(&resumed), store);
    resumed.draining();
    resumed.observe(&planned, None);
    assert_eq!(status(&resumed), store, "a resumed exit has ended");
}

#[test]
fn a_later_tenure_reads_overtaken_behind_a_first_answer_that_refused_and_ahead_of_every_answer() {
    type Observe = fn(&mut ExitTracker, &AuthorityReport, Option<&ShardRecord>);
    let serving = authority(serving::State::Serving, 2, None);
    let planned = authority(serving::State::Withdrawn, 2, Some(Cause::Planned));
    let later = ShardRecord {
        attempts: 2,
        ..shard_record(3)
    };
    let status = |tracker: &ExitTracker| tracker.last().map(|exit| exit.status);
    let rows: [(&[bool], ExitStatus, ExitStatus); 5] = [
        (&[], ExitStatus::Exited, ExitStatus::Overtaken),
        (&[false], ExitStatus::Exited, ExitStatus::Exited),
        (&[true], ExitStatus::Overtaken, ExitStatus::Overtaken),
        (&[false, true], ExitStatus::Exited, ExitStatus::Exited),
        (&[true, false], ExitStatus::Overtaken, ExitStatus::Overtaken),
    ];
    for (answers, committed, outstanding) in rows {
        let modes: [(&str, Observe, ExitStatus); 2] = [
            ("committed", ExitTracker::observe_handoff, committed),
            ("outstanding", ExitTracker::observe_outstanding, outstanding),
        ];
        for (mode, observe, expected) in modes {
            let mut tracker = ExitTracker::new(later.shard, later.owner);
            tracker.received(operation(0xC3), &serving);
            observe(&mut tracker, &planned, None);
            for &refused in answers {
                tracker.transfer_answered(refused);
            }
            let withdrawn = Some(ExitStatus::Withdrawn);
            assert_eq!(status(&tracker), withdrawn, "{mode} {answers:?}");
            observe(&mut tracker, &planned, Some(&later));
            assert_eq!(status(&tracker), Some(expected), "{mode} {answers:?}");
            tracker.transfer_answered(true);
            observe(&mut tracker, &planned, Some(&later));
            assert_eq!(status(&tracker), Some(expected), "{mode} {answers:?}");
            tracker.received(operation(0xD4), &serving);
            tracker.observe_handoff(&planned, Some(&later));
            assert_eq!(
                status(&tracker),
                Some(ExitStatus::Exited),
                "a second request"
            );
        }
    }
}

/// Under a handoff a record of the tracked shard at the receipt's generation and owner but a later `E` supersedes the
/// withdrawn tenure and exits the request, and only the receipt's own `(g, owner, E)` sets it waiting. Outside a
/// handoff the same later record of this host sets the withdrawn request waiting, as a same-host restart's does.
#[test]
fn a_handoff_exits_on_a_later_tenure_of_the_same_host_and_waits_only_at_the_receipt_tenure() {
    let serving = authority(serving::State::Serving, 2, None);
    let planned = authority(serving::State::Withdrawn, 2, Some(Cause::Planned));
    let at = |attempts| ShardRecord {
        attempts,
        ..shard_record(3)
    };
    let status = |tracker: &ExitTracker| tracker.last().map(|exit| exit.status);
    let receipt = at(1);
    let withdrawn = || {
        let mut tracker = ExitTracker::new(receipt.shard, receipt.owner);
        tracker.received(operation(0xC3), &serving);
        tracker.observe_handoff(&planned, None);
        assert_eq!(status(&tracker), Some(ExitStatus::Withdrawn));
        tracker
    };
    let mut later = withdrawn();
    later.observe_handoff(&planned, Some(&at(2)));
    assert_eq!(
        status(&later),
        Some(ExitStatus::Exited),
        "a later E of the same host"
    );
    let mut own = withdrawn();
    own.observe_handoff(&planned, Some(&receipt));
    assert_eq!(
        status(&own),
        Some(ExitStatus::Waiting),
        "the receipt's own tenure"
    );
    own.restarting(Restart::TransferUnknown);
    assert_eq!(
        status(&own),
        Some(ExitStatus::Restarting(Restart::TransferUnknown))
    );
    let mut ordinary = withdrawn();
    ordinary.observe(&planned, Some(&at(2)));
    assert_eq!(
        status(&ordinary),
        Some(ExitStatus::Waiting),
        "outside a handoff a same-host restart is no successor"
    );
}

/// An observation moves an exit by the authority and the record it reads: from each status that has not ended, a
/// successor record under a withdrawn or closed authority exits it, a withdrawn or closed authority withdraws a
/// received or draining exit, the receipt's record sets a withdrawn exit waiting, and every other pair keeps the
/// status, so no observation sets a `restarting` status: [`ExitTracker::restarting`] and [`ExitTracker::refused`]
/// record one.
#[test]
fn an_observation_moves_an_exit_by_its_authority_and_record() {
    use ExitStatus::{Draining, Exited, Received, Waiting, Withdrawn};
    let tracked = shard_record(3);
    let serving3 = authority(serving::State::Serving, 2, None);
    let planned = authority(serving::State::Withdrawn, 2, Some(Cause::Planned));
    let closed = authority(serving::State::Closed, 2, None);
    let other_shard = ShardRecord {
        shard: Shard::new(tracked.shard.get() + 1).unwrap(),
        ..shard_record(9)
    };
    let records = [
        (None, "none"),
        (Some(tracked), "own"),
        (Some(shard_record(4)), "successor"),
        (Some(other_shard), "other shard"),
    ];
    for start in [Received, Draining, Withdrawn, Waiting] {
        for (authority, stopped) in [(serving3, false), (planned, true), (closed, true)] {
            for (record, name) in &records {
                let mut tracker = ExitTracker::new(tracked.shard, tracked.owner);
                tracker.received(operation(0xA1), &serving3);
                match start {
                    Draining => tracker.draining(),
                    Withdrawn => tracker.withdrawn(),
                    Waiting => {
                        tracker.withdrawn();
                        tracker.observe(&planned, Some(&tracked));
                    }
                    _ => {}
                }
                assert_eq!(tracker.last().unwrap().status, start);
                tracker.observe(&authority, record.as_ref());
                let expected = match (start, stopped, *name) {
                    (_, true, "successor") => Exited,
                    (Received | Draining, true, _) => Withdrawn,
                    (Withdrawn, _, "own") => Waiting,
                    _ => start,
                };
                let after = tracker.last().unwrap().status;
                assert_eq!(after, expected, "{start:?}, stopped {stopped}, {name}");
            }
        }
    }
}

#[test]
fn a_held_unknown_bump_entry_decodes_only_in_the_held_restart_s_shape() {
    let read = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let held = crate::host::agent::tests::held_final(&read, crate::host::link::tests::run(7))
        .entry
        .expect("the held restart's entry");
    assert!(held.held_restart());
    assert_eq!(VolumeEntry::decode(&entry_bytes(&held)), Ok(held));
    let operation = ExitOperation::new([7; 16]).unwrap();
    let of_kind = |kind| VolumeEntry {
        recovery: Recovery {
            kind: Some(kind),
            ..held.recovery
        },
        ..held
    };
    let departures = [
        (
            "served",
            VolumeEntry {
                served: Some(0),
                ..held
            },
        ),
        (
            "read defects",
            VolumeEntry {
                read_defects: Some(0),
                ..held
            },
        ),
        (
            "absent pairs",
            VolumeEntry {
                absent_pairs: Some(0),
                ..held
            },
        ),
        (
            "report age",
            VolumeEntry {
                report_age_us: Some(0),
                ..held
            },
        ),
        (
            "exit request",
            VolumeEntry {
                exit: Some(Exit {
                    operation,
                    status: ExitStatus::Received,
                }),
                ..held
            },
        ),
        (
            "role",
            VolumeEntry {
                role: Some(RecordedRole::Standby),
                ..held
            },
        ),
        ("kind takeover", of_kind(RecoveryKind::Takeover)),
        ("kind fresh", of_kind(RecoveryKind::Fresh)),
        ("kind lineage at check bump", of_kind(RecoveryKind::Lineage)),
    ];
    let untenured = VolumeEntry {
        tenure: None,
        served: Some(0),
        ..held
    };
    assert!(!untenured.held_restart());
    assert_eq!(
        VolumeEntry::decode(&entry_bytes(&untenured)),
        Ok(untenured),
        "an entry with no tenure joins no tenure and decodes"
    );
    for (name, departed) in departures {
        assert!(!departed.held_restart(), "{name}");
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&departed)),
            Err(ReportError::Field),
            "{name}"
        );
        assert_eq!(departed.encode(), Err(ReportError::Field), "{name}");
        let other_phase = VolumeEntry {
            phase: Some(Phase::Parked),
            ..departed
        };
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&other_phase)),
            Ok(other_phase),
            "{name} under phase parked"
        );
        let other_class = VolumeEntry {
            recovery: Recovery {
                store: Some(StoreClass::Unavailable),
                ..departed.recovery
            },
            ..departed
        };
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&other_class)),
            Err(ReportError::Field),
            "{name} under store class unavailable"
        );
        let other_recovery = VolumeEntry {
            recovery: Recovery {
                next: Some(RecoveryNext::Restart),
                ..departed.recovery
            },
            ..departed
        };
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&other_recovery)),
            Ok(other_recovery),
            "{name} beside the next step restart"
        );
    }
}

#[test]
fn a_held_refused_bump_entry_decodes_only_in_the_unsent_hold_s_shape() {
    let read = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let run = crate::host::link::tests::run(7);
    let held = crate::host::agent::tests::held_unsent_final(&read, run)
        .entry
        .expect("the unsent hold's entry");
    assert!(held.held_unsent() && !held.held_restart() && !held.held_load());
    assert!(held.recovery.refused_bump_hold() && !held.recovery.unknown_bump_hold());
    assert_eq!(
        held.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
        Ok(held)
    );
    let unknown = crate::host::agent::tests::held_final(&read, run)
        .entry
        .expect("the held restart's entry");
    assert!(!unknown.held_unsent());
    let departures = [
        (
            "served",
            VolumeEntry {
                served: Some(0),
                ..held
            },
        ),
        (
            "role",
            VolumeEntry {
                role: Some(RecordedRole::Standby),
                ..held
            },
        ),
        (
            "metadata",
            VolumeEntry {
                metadata: Some(Metadata::Unloadable),
                ..held
            },
        ),
    ];
    for (name, departed) in departures {
        assert!(!departed.held_unsent(), "{name}");
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&departed)),
            Err(ReportError::Field),
            "{name}"
        );
        let other_phase = VolumeEntry {
            phase: Some(Phase::Parked),
            ..departed
        };
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&other_phase)),
            Ok(other_phase),
            "{name} under phase parked"
        );
    }
    let untenured = VolumeEntry {
        tenure: None,
        served: Some(0),
        ..held
    };
    assert_eq!(
        VolumeEntry::decode(&entry_bytes(&untenured)),
        Ok(untenured),
        "an entry with no tenure decodes"
    );
}

/// HELD-SHAPE for the lineage arm: the decoder takes the diagnostic entry of a restart that the arm refused at a full
/// registrant table, at the tenure `(3, 4)` of the fixture's record, and the same entry with no tenure. It refuses
/// each entry below, one field off that shape, that keeps the tenure, the phase and the refusal and matches no other
/// held shape. The rule reads a refusal whose next step is `hold` and no kind by itself: a completed part of kind
/// `lineage` decodes under phase held beside a tenure, in the shape of a held load's final entry and in no held
/// shape at all.
#[test]
fn a_held_lineage_refusal_decodes_only_in_the_arm_s_shape() {
    use crate::failover::restart::{Check, Lineage};
    let read = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let run = crate::host::link::tests::run(7);
    let held = crate::host::agent::tests::refused_final(&read, run, Check::Lineage(Lineage::Full))
        .entry
        .expect("the lineage refusal's entry");
    let part = Recovery {
        kind: Some(RecoveryKind::Lineage),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::RecordedHolder),
        next: Some(RecoveryNext::Hold),
        store: None,
        attempts: Some(1),
        age_us: Some(5),
    };
    assert_eq!(held.recovery, part);
    let (generation, epoch) = held.tenure.expect("the entry's tenure");
    assert_eq!((generation.get(), epoch.get()), (3, 4));
    assert_eq!(held.held_shape(), Some(HeldShape::Lineage));
    assert_eq!(VolumeEntry::decode(&entry_bytes(&held)), Ok(held));
    let untenured = VolumeEntry {
        tenure: None,
        ..held
    };
    assert_eq!(untenured.held_shape(), None);
    assert_eq!(
        VolumeEntry::decode(&entry_bytes(&untenured)),
        Ok(untenured),
        "an entry with no tenure joins no tenure and decodes"
    );
    let operation = ExitOperation::new([7; 16]).unwrap();
    let beside = |recovery: Recovery| VolumeEntry { recovery, ..held };
    let departures = [
        (
            "served",
            VolumeEntry {
                served: Some(0),
                ..held
            },
        ),
        (
            "read defects",
            VolumeEntry {
                read_defects: Some(0),
                ..held
            },
        ),
        (
            "absent pairs",
            VolumeEntry {
                absent_pairs: Some(0),
                ..held
            },
        ),
        (
            "report age",
            VolumeEntry {
                report_age_us: Some(0),
                ..held
            },
        ),
        (
            "exit request",
            VolumeEntry {
                exit: Some(Exit {
                    operation,
                    status: ExitStatus::Received,
                }),
                ..held
            },
        ),
        (
            "role",
            VolumeEntry {
                role: Some(RecordedRole::Standby),
                ..held
            },
        ),
        (
            "no exit label",
            VolumeEntry {
                ended: None,
                ..held
            },
        ),
        (
            "a metadata outcome",
            VolumeEntry {
                metadata: Some(Metadata::Open),
                ..held
            },
        ),
        (
            "check bump",
            beside(Recovery {
                check: Some(RecoveryCheck::Bump),
                ..part
            }),
        ),
        (
            "no check",
            beside(Recovery {
                check: None,
                ..part
            }),
        ),
        (
            "kind takeover",
            beside(Recovery {
                kind: Some(RecoveryKind::Takeover),
                ..part
            }),
        ),
        (
            "kind fresh",
            beside(Recovery {
                kind: Some(RecoveryKind::Fresh),
                ..part
            }),
        ),
    ];
    for (name, departed) in departures {
        assert_eq!(departed.held_shape(), None, "{name}");
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&departed)),
            Err(ReportError::Field),
            "{name}"
        );
        assert_eq!(departed.encode(), Err(ReportError::Field), "{name}");
    }
    let load = crate::host::agent::tests::held_load_final(&read, run)
        .entry
        .expect("the held load's entry");
    let completed = VolumeEntry {
        recovery: Recovery {
            kind: Some(RecoveryKind::Lineage),
            outcome: Some(RecoveryOutcome::Completed),
            check: None,
            next: None,
            store: None,
            attempts: Some(1),
            age_us: None,
        },
        ..load
    };
    assert_eq!(completed.held_shape(), Some(HeldShape::Load));
    assert_eq!(VolumeEntry::decode(&entry_bytes(&completed)), Ok(completed));
    let unloaded = VolumeEntry {
        recovery: completed.recovery,
        ..held
    };
    assert_eq!(unloaded.held_shape(), None, "a completed part and no load");
    assert_eq!(VolumeEntry::decode(&entry_bytes(&unloaded)), Ok(unloaded));
}

/// A held load's final entry carries the recovery of the sequence that acquired its tenure, which completed, so a held
/// load's shape never carries a refused recovery. An entry of metadata `unloadable` with the load's
/// refusal has no held shape beside a part refused at a named check, by the lineage arm or by a plain restart, and
/// neither the codec nor a seal takes it. Beside a completed part of either kind, or one that still runs, the same
/// entry is a held load's: the predicate leaves out a refusal and asks for no completion.
/// Beside a refused part whose next step is a rerun it has no held shape either, and it decodes, since the decoder
/// reserves a refusal whose next step is `hold` alone.
#[test]
fn a_held_load_s_shape_carries_no_refused_recovery() {
    let wrote = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let run = crate::host::link::tests::run(7);
    let load = crate::host::agent::tests::held_load_final(&wrote, run)
        .entry
        .expect("the held load's entry");
    let part = |kind, outcome, check: Option<RecoveryCheck>| Recovery {
        kind: Some(kind),
        outcome: Some(outcome),
        check,
        next: check.map(|_| RecoveryNext::Hold),
        store: None,
        attempts: Some(1),
        age_us: None,
    };
    for (kind, check) in [
        (RecoveryKind::Lineage, RecoveryCheck::RecordedHolder),
        (RecoveryKind::Restart, RecoveryCheck::FirstReport),
    ] {
        let completed = VolumeEntry {
            recovery: part(kind, RecoveryOutcome::Completed, None),
            ..load
        };
        assert_eq!(completed.held_shape(), Some(HeldShape::Load), "{kind:?}");
        assert_eq!(
            completed
                .encode()
                .and_then(|bytes| VolumeEntry::decode(&bytes)),
            Ok(completed),
            "{kind:?}"
        );
        let both = VolumeEntry {
            recovery: part(kind, RecoveryOutcome::Refused, Some(check)),
            ..load
        };
        assert_eq!(both.held_shape(), None, "{kind:?}");
        assert!(!both.held_load(), "{kind:?}");
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&both)),
            Err(ReportError::Field),
            "{kind:?}"
        );
        assert_eq!(both.encode(), Err(ReportError::Field), "{kind:?}");
        let state = owner_serving().0;
        assert_eq!(
            writer(1).seal(&state, &[both], SEALED, 0),
            Err(SealError::Field(ReportError::Field)),
            "{kind:?}"
        );
        assert!(writer(1).seal(&state, &[completed], SEALED, 0).is_ok());
    }
    let rerun = VolumeEntry {
        recovery: Recovery {
            next: Some(RecoveryNext::Restart),
            ..part(
                RecoveryKind::Restart,
                RecoveryOutcome::Refused,
                Some(RecoveryCheck::FirstReport),
            )
        },
        ..load
    };
    assert_eq!(rerun.held_shape(), None, "a refusal that reruns");
    assert!(!rerun.held_load(), "a refusal that reruns");
    assert_eq!(VolumeEntry::decode(&entry_bytes(&rerun)), Ok(rerun));
    let running = VolumeEntry {
        recovery: part(RecoveryKind::Restart, RecoveryOutcome::Running, None),
        ..load
    };
    assert!(running.held_load(), "a recovery that runs is not refused");
    assert_eq!(running.held_shape(), Some(HeldShape::Load));
    assert_eq!(VolumeEntry::decode(&entry_bytes(&running)), Ok(running));
}

#[test]
fn a_waiting_entry_carries_its_takeovers_target_as_its_tenure_and_decodes() {
    use crate::failover::takeover::tests::{c_host, holder_of, shard_record, with_c};
    let record = shard_record();
    let target = crate::failover::retire::Target::of(&record);
    let part = Recovery {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        attempts: Some(1),
        age_us: Some(5),
        ..Recovery::UNAVAILABLE
    };
    let run = crate::host::link::tests::run(7);
    let sealed = |refused: bool| {
        let key = (&holder_of(c_host()), record.shard, run);
        let attempt = Some((part, target));
        let status = crate::host::recover::standing(key, (&with_c(), &record), attempt, refused);
        VolumeEntry {
            phase: Some(status.phase),
            ..status.entry.unwrap()
        }
    };
    let waiting = sealed(false);
    assert_eq!(waiting.phase, Some(Phase::Standby));
    assert!(waiting.waiting_takeover(), "{waiting:?}");
    assert_eq!(waiting.tenure, held_tenure(target));
    assert_eq!(VolumeEntry::decode(&entry_bytes(&waiting)), Ok(waiting));
    let refusing = sealed(true);
    let local = Recovery {
        kind: Some(RecoveryKind::Takeover),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Local),
        next: Some(RecoveryNext::Stop),
        ..Recovery::UNAVAILABLE
    };
    assert_eq!(
        (refusing.role, refusing.named, refusing.tenure),
        (Some(RecordedRole::Unrecorded), Some(true), None)
    );
    assert_eq!(refusing.recovery, local);
    assert!(!refusing.waiting_takeover(), "{refusing:?}");
    assert_eq!(VolumeEntry::decode(&entry_bytes(&refusing)), Ok(refusing));
    let unactivated = (waiting.tenure.unwrap().0, ActivatedEpoch::new(0).unwrap());
    let departures = [
        (
            "restart",
            VolumeEntry {
                recovery: Recovery {
                    kind: Some(RecoveryKind::Restart),
                    ..part
                },
                ..waiting
            },
        ),
        (
            "owner",
            VolumeEntry {
                role: Some(RecordedRole::Owner),
                ..waiting
            },
        ),
        (
            "serving",
            VolumeEntry {
                serving: Some(serving::State::Withdrawn),
                ..waiting
            },
        ),
        (
            "unactivated",
            VolumeEntry {
                tenure: Some(unactivated),
                ..waiting
            },
        ),
    ];
    for (name, departed) in departures {
        assert!(!departed.waiting_takeover(), "{name}");
    }
    let untenured = VolumeEntry {
        tenure: None,
        ..waiting
    };
    assert!(!untenured.waiting_takeover());
    assert_eq!(VolumeEntry::decode(&entry_bytes(&untenured)), Ok(untenured));
}

/// HELD-LOAD: the final entry of a bring-up held on a refused warm load is role owner at an activated tenure, phase
/// and exit label held, metadata unloadable with the load's refusal, a served count of zero, the retention account
/// when the load's stage recorded one, and a recovery part that reads no refusal, with every other field
/// absent or unavailable but the recovery's age and the exit that an earlier incarnation ended with. The codec
/// carries it, with and without an account. Each departure from the shape fails the
/// predicate, and the held restart's diagnostic entry is none.
#[test]
fn a_held_load_entry_is_one_closed_shape_the_codec_carries() {
    let wrote = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let run = crate::host::link::tests::run(7);
    let held = crate::host::agent::tests::held_load_final(&wrote, run)
        .entry
        .expect("the held load's entry");
    assert!(held.held_load() && !held.held_restart());
    assert_eq!(
        held.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
        Ok(held)
    );
    let account = Retention {
        first_damage: None,
        installed: Some(0),
        omitted: Some(0),
        expired: Some(0),
        held_units: 0,
        failed_units: 0,
        unread_units: 0,
        disputed_units: Some(0),
        disputed_blocks: Some(0),
        suffix_damage: 1,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 1,
        suffix_wide: None,
        slot_superseded: 0,
        slot_withheld: 0,
    };
    let accounted = VolumeEntry {
        retention: Some(account),
        ..held
    };
    assert!(accounted.held_load());
    assert_eq!(
        accounted
            .encode()
            .and_then(|bytes| VolumeEntry::decode(&bytes)),
        Ok(accounted)
    );
    let restart = crate::host::agent::tests::held_final(&wrote, run)
        .entry
        .expect("the held restart's entry");
    assert!(!restart.held_load(), "the held restart's diagnostic entry");
    let unactivated = ActivatedEpoch::new(0).unwrap();
    let departures = [
        (
            "no refusal",
            VolumeEntry {
                load_refusal: None,
                ..held
            },
        ),
        (
            "a served count above zero",
            VolumeEntry {
                served: Some(1),
                ..held
            },
        ),
        (
            "no served count",
            VolumeEntry {
                served: None,
                ..held
            },
        ),
        (
            "another metadata outcome",
            VolumeEntry {
                metadata: Some(Metadata::Open),
                ..held
            },
        ),
        (
            "no metadata outcome",
            VolumeEntry {
                metadata: None,
                ..held
            },
        ),
        (
            "another role",
            VolumeEntry {
                role: Some(RecordedRole::Standby),
                ..held
            },
        ),
        (
            "another phase",
            VolumeEntry {
                phase: Some(Phase::Parked),
                ..held
            },
        ),
        (
            "no exit label",
            VolumeEntry {
                ended: None,
                ..held
            },
        ),
        (
            "no tenure",
            VolumeEntry {
                tenure: None,
                ..held
            },
        ),
        (
            "a tenure no session activated",
            VolumeEntry {
                tenure: Some((wrote.generation, unactivated)),
                ..held
            },
        ),
        (
            "the unknown-bump hold",
            VolumeEntry {
                recovery: restart.recovery,
                ..held
            },
        ),
        (
            "a serving state",
            VolumeEntry {
                serving: Some(crate::failover::serving::State::Recovering),
                ..held
            },
        ),
        (
            "a read-defect count",
            VolumeEntry {
                read_defects: Some(0),
                ..held
            },
        ),
        (
            "an absent-pair count",
            VolumeEntry {
                absent_pairs: Some(0),
                ..held
            },
        ),
    ];
    for (name, departed) in departures {
        assert!(!departed.held_load(), "{name}");
    }
}

/// A retention account that names no damage and `omitted` omitted entries.
pub(crate) fn undamaged(omitted: u64) -> Retention {
    Retention {
        first_damage: None,
        installed: Some(0),
        omitted: Some(omitted),
        expired: Some(0),
        held_units: 0,
        failed_units: 0,
        unread_units: 0,
        disputed_units: Some(0),
        disputed_blocks: Some(0),
        suffix_damage: 0,
        suffix_tails: 0,
        suffix_dropped: 0,
        suffix_unread: 0,
        suffix_wide: None,
        slot_superseded: 0,
        slot_withheld: 0,
    }
}

/// The final entry of a bring-up held on a warm load that ended `ending`, `collided` or `metadata-failed`, for the
/// volume, shard, tenure and recovery part of `at`: the held load's shape with no refusal, no cause and an account
/// that names no damage and no omission.
pub(crate) fn held_unrefused(at: &VolumeEntry, ending: Metadata) -> VolumeEntry {
    let held = VolumeEntry {
        role: Some(RecordedRole::Owner),
        tenure: at.tenure,
        phase: Some(Phase::Held),
        ended: Some(Ended::Held),
        metadata: Some(ending),
        retention: Some(undamaged(0)),
        recovery: at.recovery,
        served: Some(0),
        ..VolumeEntry::unobserved(at.volume, at.shard)
    };
    assert!(held.held_unrefused_load(), "{held:?}");
    held
}

/// The final entry of a bring-up held on a warm load refused `unreadable`, for the volume, shard, tenure and
/// recovery part of `at`: [`held_unrefused`]'s entry with the label `unloadable` and the refusal.
pub(crate) fn held_unloadable(at: &VolumeEntry) -> VolumeEntry {
    let held = VolumeEntry {
        metadata: Some(Metadata::Unloadable),
        load_refusal: Some(LoadRefusal::Unreadable),
        ..held_unrefused(at, Metadata::Collided)
    };
    assert!(held.held_load() && !held.held_unrefused_load(), "{held:?}");
    held
}

/// [`held_unrefused`]'s entry beside a recovery part of `outcome`, `refused` or `running`, which the hand-over
/// never writes and the report's codec carries: kind `restart`, and beside a refusal the check `ready` and the
/// next step `restart`. The codec keeps an entry of phase held beside a tenure and a refusal whose next step is
/// `hold` for the held shapes (HELD-SHAPE), so the helper's refusal names the next step `restart`.
pub(crate) fn held_beside(
    at: &VolumeEntry,
    ending: Metadata,
    outcome: RecoveryOutcome,
) -> VolumeEntry {
    let held = held_unrefused(at, ending);
    let refused = outcome == RecoveryOutcome::Refused;
    let beside = VolumeEntry {
        recovery: Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(outcome),
            check: refused.then_some(RecoveryCheck::Ready),
            next: refused.then_some(RecoveryNext::Restart),
            ..held.recovery
        },
        ..held
    };
    assert!(beside.encode().is_ok(), "{beside:?}");
    beside
}

/// HELD-LOAD for a load that ended with no refusal: metadata `collided` or `metadata-failed` beside no refusal, no
/// cause and the retention account is a held load's final entry, the codec carries it, and
/// [`VolumeEntry::held_unrefused_load`] holds for it alone. Neither ending is the shape beside a refusal or with no
/// account, or beside a recovery part that reads `refused` or `running` or names a check, a next step or a store
/// class, no
/// other label and no absent one is the shape with no refusal, and the unloadable shape, with an account
/// or without one, is a held load's entry that the second predicate refuses. The shape holds beside a recovery
/// part that names no attempt, whose outcome is absent, as beside a completed one: a form that asked a completed
/// outcome would refuse it.
#[test]
fn a_held_load_entry_of_a_collided_or_metadata_failed_load_carries_its_account_and_no_refusal() {
    let wrote = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let run = crate::host::link::tests::run(7);
    let unloadable = crate::host::agent::tests::held_load_final(&wrote, run)
        .entry
        .expect("the held load's entry");
    let account = undamaged(2);
    for accounted in [None, Some(account)] {
        let refused = VolumeEntry {
            retention: accounted,
            ..unloadable
        };
        assert!(
            refused.held_load() && !refused.held_unrefused_load(),
            "the unloadable shape, account {accounted:?}"
        );
    }
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let held = VolumeEntry {
            metadata: Some(ending),
            load_refusal: None,
            load_cause: None,
            retention: Some(account),
            ..unloadable
        };
        assert!(held.held_load() && held.held_unrefused_load(), "{ending:?}");
        assert_eq!(
            held.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
            Ok(held),
            "{ending:?}"
        );
        let unattempted = VolumeEntry {
            recovery: Recovery {
                attempts: held.recovery.attempts,
                ..Recovery::UNAVAILABLE
            },
            ..held
        };
        assert!(
            unattempted.held_load() && unattempted.held_unrefused_load(),
            "{ending:?}: a recovery part that names no attempt"
        );
        let departures = [
            (
                "a refusal",
                VolumeEntry {
                    load_refusal: Some(LoadRefusal::Unreadable),
                    ..held
                },
            ),
            (
                "a refusal and its cause",
                VolumeEntry {
                    load_refusal: Some(LoadRefusal::Unreadable),
                    load_cause: Some(LoadCause::Saved),
                    ..held
                },
            ),
            (
                "a cause",
                VolumeEntry {
                    load_cause: Some(LoadCause::Saved),
                    ..held
                },
            ),
            (
                "a clock class beside no cause",
                VolumeEntry {
                    clock_class: Some(ClockClass::WriterOrder),
                    ..held
                },
            ),
            (
                "no account",
                VolumeEntry {
                    retention: None,
                    ..held
                },
            ),
            (
                "a served count above zero",
                VolumeEntry {
                    served: Some(1),
                    ..held
                },
            ),
            (
                "another phase",
                VolumeEntry {
                    phase: Some(Phase::Parked),
                    ..held
                },
            ),
            (
                "another label",
                VolumeEntry {
                    metadata: Some(Metadata::Open),
                    ..held
                },
            ),
            (
                "no label",
                VolumeEntry {
                    metadata: None,
                    ..held
                },
            ),
            (
                "a refused recovery",
                VolumeEntry {
                    recovery: Recovery {
                        outcome: Some(RecoveryOutcome::Refused),
                        ..held.recovery
                    },
                    ..held
                },
            ),
            (
                "a running recovery",
                VolumeEntry {
                    recovery: Recovery {
                        outcome: Some(RecoveryOutcome::Running),
                        ..held.recovery
                    },
                    ..held
                },
            ),
            (
                "a check",
                VolumeEntry {
                    recovery: Recovery {
                        outcome: None,
                        check: Some(RecoveryCheck::Ready),
                        ..held.recovery
                    },
                    ..held
                },
            ),
            (
                "a next step",
                VolumeEntry {
                    recovery: Recovery {
                        outcome: None,
                        next: Some(RecoveryNext::Hold),
                        ..held.recovery
                    },
                    ..held
                },
            ),
            (
                "a store class",
                VolumeEntry {
                    recovery: Recovery {
                        store: Some(StoreClass::Unavailable),
                        ..held.recovery
                    },
                    ..held
                },
            ),
        ];
        for (name, departed) in departures {
            assert!(
                !departed.held_load() && !departed.held_unrefused_load(),
                "{ending:?}: {name}"
            );
            // The codec carries each departure on the recovery part, so a report can hold it, but a store class
            // with no check, which a typed status alone can hold.
            let carried = departed.recovery == held.recovery || departed.recovery.store.is_some();
            assert!(carried || departed.encode().is_ok(), "{ending:?}: {name}");
        }
    }
}

#[test]
fn an_entry_with_no_cause_keeps_the_flags_byte_of_a_writer_of_the_base_and_decodes_to_itself() {
    let (state, entries) = owner_serving();
    let mut checked = 0;
    for entry in recovery_labelled(entries[0]).into_iter().chain(entries) {
        if entry.load_cause.is_some() {
            continue;
        }
        let bytes = entry.encode().expect("the entry encodes");
        assert_eq!(bytes[37] >> 3, 0, "{entry:?}");
        assert_eq!(VolumeEntry::decode(&bytes), Ok(entry));
        let sealed = sealed(1, &state, &[entry]);
        let report = Reader::default().accept(&sealed, key_of).unwrap();
        assert_eq!(report.entries, [entry]);
        checked += 1;
    }
    assert!(checked > 50, "{checked}");
    let contract = contract();
    for (name, case) in contract["cases"].as_object().unwrap() {
        let bytes = unhex(case["bytes"].as_str().unwrap());
        let report = Reader::default().accept(&bytes, key_of).unwrap();
        assert!(
            report
                .entries
                .iter()
                .all(|entry| entry.load_cause.is_none()),
            "{name}"
        );
    }
}

#[test]
fn an_account_s_disputed_counts_stand_in_the_entry_s_last_four_bytes_and_the_largest_value_reads_unknown()
 {
    let entry = |units, blocks| VolumeEntry {
        retention: Some(Retention {
            first_damage: Some(Damage::Unread),
            unread_units: 70_000,
            suffix_unread: 70_000,
            suffix_wide: None,
            disputed_units: units,
            disputed_blocks: blocks,
            ..undamaged(0)
        }),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    let rows = [
        (Some(0), Some(0), [0, 0, 0, 0]),
        (Some(2), Some(0x0103), [0, 2, 1, 3]),
        (Some(65_534), None, [0xFF, 0xFE, 0xFF, 0xFF]),
        (None, Some(7), [0xFF, 0xFF, 0, 7]),
    ];
    for (units, blocks, last) in rows {
        let entry = entry(units, blocks);
        let bytes = entry.encode().unwrap();
        assert_eq!(bytes[ENTRY_11 - 4..ENTRY_11], last, "{units:?} {blocks:?}");
        assert_eq!(VolumeEntry::decode(&bytes), Ok(entry));
    }
    let over = entry(Some(u16::MAX), Some(u16::MAX));
    let bytes = over.encode().unwrap();
    assert_eq!(bytes[ENTRY_11 - 4..ENTRY_11], [0xFF, 0xFE, 0xFF, 0xFE]);
    assert_eq!(
        VolumeEntry::decode(&bytes),
        Ok(entry(Some(65_534), Some(65_534)))
    );
    let plain = bare("vol-0a", RecordedRole::Owner);
    let bytes = plain.encode().unwrap();
    assert_eq!(bytes[ENTRY_11 - 4..ENTRY_11], [0; 4]);
    for at in ENTRY_11 - 4..ENTRY_11 {
        let mut edited = bytes;
        edited[at] = 1;
        assert_eq!(
            VolumeEntry::decode(&edited),
            Err(ReportError::Flag),
            "byte {at} beside no account"
        );
    }
}

#[test]
fn the_two_earlier_forms_carry_no_disputed_count_and_read_each_as_unknown() {
    let entry = |units, blocks| VolumeEntry {
        retention: Some(Retention {
            first_damage: Some(Damage::Unread),
            unread_units: 9,
            suffix_unread: 9,
            suffix_wide: None,
            disputed_units: units,
            disputed_blocks: blocks,
            expired: None,
            ..undamaged(0)
        }),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    let unknown = entry(None, None);
    let sealed = unknown.encode_as::<ENTRY_12>().unwrap();
    assert_eq!(sealed[ENTRY_10..ENTRY_11], [0xFF; 4]);
    let ten = unknown.encode_as::<ENTRY_10>().unwrap();
    let nine = unknown.encode_as::<ENTRY_9>().unwrap();
    assert_eq!(ten[..], sealed[..ENTRY_10]);
    assert_eq!(VolumeEntry::decode_as(&ten), Ok(unknown));
    assert_eq!(VolumeEntry::decode_as(&nine), Ok(unknown));
    for known in [
        entry(Some(0), None),
        entry(None, Some(0)),
        entry(Some(2), Some(3)),
    ] {
        assert_eq!(known.encode_as::<ENTRY_10>(), Err(ReportError::Field));
        assert_eq!(known.encode_as::<ENTRY_9>(), Err(ReportError::Field));
        assert_eq!(
            known.encode().map(|bytes| VolumeEntry::decode(&bytes)),
            Ok(Ok(known))
        );
    }
}

#[test]
fn the_withdrawal_suspend_stands_in_the_schema_11_table_alone() {
    let earlier = super::form_tests::fourteenth(owner_serving().1[0]);
    let withdrawn = |label| VolumeEntry {
        serving: Some(serving::State::Withdrawn),
        withdrawal: Some(label),
        retention: None,
        ended_exit: None,
        witness: None,
        missed: None,
        evicted: None,
        reports_late: None,
        read_errors: None,
        write_errors: None,
        read_failed: None,
        write_failed: None,
        holds_refused: None,
        holdings: Holdings::UNAVAILABLE,
        ..earlier
    };
    let suspended = withdrawn(Withdrawal::Suspend);
    let unverified = withdrawn(Withdrawal::Unverified);
    let sealed = suspended.encode().unwrap();
    assert_eq!(VolumeEntry::decode(&sealed), Ok(suspended));
    assert_eq!(suspended.encode_as::<ENTRY_10>(), Err(ReportError::Flag));
    assert_eq!(suspended.encode_as::<ENTRY_9>(), Err(ReportError::Flag));
    let other = unverified.encode().unwrap();
    let at = (sealed.iter().zip(&other))
        .position(|(suspend, unverified)| suspend != unverified)
        .expect("the two labels differ in one byte");
    assert_eq!((other[at], sealed[at]), (17, 19));
    let mut ten = unverified.encode_as::<ENTRY_10>().unwrap();
    let mut nine = unverified.encode_as::<ENTRY_9>().unwrap();
    assert_eq!(VolumeEntry::decode_as(&ten), Ok(unverified));
    assert_eq!(VolumeEntry::decode_as(&nine), Ok(unverified));
    (ten[at], nine[at]) = (19, 19);
    assert_eq!(VolumeEntry::decode_as(&ten), Err(ReportError::Flag));
    assert_eq!(VolumeEntry::decode_as(&nine), Err(ReportError::Flag));
}

#[test]
fn a_disputed_count_above_the_unread_count_that_holds_it_refuses() {
    let (state, _) = owner_serving();
    let entry = |unread_units: u32, suffix_unread: u64, units, blocks| VolumeEntry {
        retention: Some(Retention {
            first_damage: (unread_units != 0).then_some(Damage::Unread),
            unread_units,
            suffix_unread,
            disputed_units: units,
            disputed_blocks: blocks,
            ..undamaged(0)
        }),
        ..bare("vol-0a", RecordedRole::Owner)
    };
    let held = [
        entry(0, 0, Some(0), Some(0)),
        entry(3, 0, Some(3), Some(0)),
        entry(0, 3, Some(0), Some(3)),
        entry(65_534, 65_534, Some(65_534), Some(65_534)),
        entry(0, 0, None, None),
    ];
    for entry in held {
        let bytes = entry.encode().expect("the entry encodes");
        assert_eq!(VolumeEntry::decode(&bytes), Ok(entry));
    }
    let above = [
        entry(0, 0, Some(1), Some(0)),
        entry(0, 0, Some(0), Some(1)),
        entry(3, 9, Some(4), Some(0)),
        entry(9, 3, Some(0), Some(4)),
        entry(65_533, 70_000, Some(65_534), Some(0)),
        entry(70_000, 65_533, Some(0), Some(65_534)),
    ];
    for invalid in above {
        assert_eq!(invalid.encode(), Err(ReportError::Field), "{invalid:?}");
        assert_eq!(
            VolumeEntry::decode(&entry_bytes(&invalid)),
            Err(ReportError::Field)
        );
        let refused = writer(1).seal(&state, &[invalid], 0, 0);
        assert_eq!(refused, Err(SealError::Field(ReportError::Field)));
    }
}

/// Entries whose one-bit edits reach the decoder's field rules, with a retention account of each first damage and
/// one of none among them.
fn answer_bases() -> Vec<VolumeEntry> {
    let serving = owner_serving().1[0];
    let read = crate::host::agent::tests::record(1, crate::host::agent::tests::OWN, None);
    let run = crate::host::link::tests::run(7);
    let restart = crate::host::agent::tests::held_final(&read, run).entry;
    let distinct = distinct();
    let checked = Recovery {
        check: Some(CHECKS[0]),
        ..distinct.recovery
    };
    let mut bases = vec![
        serving,
        standby_unavailable().1[0],
        replacement_restarting().1[0],
        distinct,
        VolumeEntry {
            recovery: checked,
            ..distinct
        },
        largest(0),
        restart.expect("the held restart's entry"),
        held_unloadable(&serving),
        held_unrefused(&serving, Metadata::Collided),
    ];
    bases.extend(CLASSES.iter().map(|(class, ..)| clocked(Some(*class))));
    let firsts = [None].into_iter().chain(DAMAGES.iter().copied().map(Some));
    bases.extend(firsts.map(|first_damage| VolumeEntry {
        retention: Some(Retention {
            first_damage,
            failed_units: u32::from(first_damage.is_some_and(|first| first != Damage::Unread)),
            unread_units: u32::from(first_damage == Some(Damage::Unread)),
            ..undamaged(0)
        }),
        ..bare("vol-0a", RecordedRole::Owner)
    }));
    bases
}

fn answers() -> (String, [usize; 3]) {
    let mut hash = Sha256::new();
    let mut counts = [0; 3];
    for (base, entry) in answer_bases().iter().enumerate() {
        let bytes = entry.encode().expect("a base entry encodes");
        assert_eq!(VolumeEntry::decode(&bytes), Ok(*entry), "base {base}");
        for at in 0..ENTRY_LEN {
            for bit in 0..8 {
                let mut edited = bytes;
                edited[at] ^= 1 << bit;
                let (kind, answer) = match VolumeEntry::decode(&edited) {
                    Ok(entry) => (0, entry_view(&entry).to_string()),
                    Err(ReportError::Field) => (1, "field".to_owned()),
                    Err(ReportError::Flag) => (2, "flag".to_owned()),
                    Err(other) => panic!("base {base} byte {at} bit {bit}: {other:?}"),
                };
                counts[kind] += 1;
                hash.update(format!("{base} {at} {bit} {answer}\n"));
            }
        }
    }
    let (state, entries) = owner_serving();
    let sealed = sealed(5, &state, &entries);
    let body = &sealed[..sealed.len() - TAG_LEN];
    for at in 0..HEADER_LEN + HOST_LEN {
        for bit in 0..8 {
            let mut edited = body.to_vec();
            edited[at] ^= 1 << bit;
            let answer = match decode_body(&edited) {
                Ok(report) => view(&report).to_string(),
                Err(refusal) => format!("{refusal:?}"),
            };
            hash.update(format!("host {at} {bit} {answer}\n"));
        }
    }
    let sum = hash.finalize();
    let digest = sum.iter().map(|byte| format!("{byte:02x}"));
    (digest.collect(), counts)
}

/// The digest moves alone where [`answer_bases`] changes and the decoder does not. The case below states when a
/// changed answer moves it.
const ANSWERS: (u16, u16, u16, &str) = (
    16,
    16,
    17,
    "1c279ac02176456a1fb55618ea3f63e9880f508236da509c5c39b56179ca032f",
);

#[test]
fn the_reader_s_answer_to_each_one_bit_edit_of_the_base_entries_is_pinned_beside_the_schema_and_the_link_version()
 {
    let (digest, counts) = answers();
    assert!(counts.iter().all(|count| *count != 0), "{counts:?}");
    assert_eq!(
        (SCHEMA, READS.1, crate::host::link::VERSION, digest.as_str()),
        ANSWERS,
        "the reader answers an encoded entry otherwise than it did ({counts:?}): this pin moves with the report's \
         schema, the newest schema the reader takes and the link's version, or alone while no production build \
         has sealed a report, where the decoder newly refuses encodings that no entry builder writes and \
         accepts none that it refused before"
    );
}

/// [`VolumeEntry::in_service`] reads the phase ahead of the serving state. The serving state is present service
/// under no phase and under each phase but `Held` and `Parked`, whose entry is one a hold or a park kept. No phase
/// makes service of another serving state or of none, the serving phase included.
#[test]
fn an_entry_serves_from_its_serving_state_under_no_phase_and_under_each_phase_but_held_and_parked()
{
    use Phase::{Closing, Held, Parked, Recovering, Serving, Standby, Starting, Withdrawn};
    use serving::State;
    let rows = [
        (None, true),
        (Some(Starting), true),
        (Some(Recovering), true),
        (Some(Held), false),
        (Some(Standby), true),
        (Some(Serving), true),
        (Some(Withdrawn), true),
        (Some(Closing), true),
        (Some(Parked), false),
    ];
    let listed: Vec<_> = rows.iter().filter_map(|(phase, _)| *phase).collect();
    assert_eq!(listed, PHASES, "the rows hold every phase");
    let entry = |phase, serving| VolumeEntry {
        phase,
        serving,
        ..bare("vol-0a", RecordedRole::Owner)
    };
    let read = rows.map(|(phase, _)| (phase, entry(phase, Some(State::Serving)).in_service()));
    assert_eq!(read, rows);
    let idle = [
        None,
        Some(State::PreBoundary),
        Some(State::Recovering),
        Some(State::Withdrawn),
        Some(State::Closed),
    ];
    for (phase, _) in rows {
        for state in idle {
            assert!(!entry(phase, state).in_service(), "{phase:?} {state:?}");
        }
    }
}

/// The digest of `contract`'s label tables, their first codes and its wire table, in that order.
pub(crate) fn tables_digest(contract: &Value) -> String {
    let text: String = ["labels", "label_first_code", "wire"]
        .iter()
        .map(|part| {
            let mut part = contract[*part].clone();
            part.sort_all_objects();
            part.to_string()
        })
        .collect();
    hex(&Sha256::digest(text.as_bytes()))
}

const TABLES: (u16, &str) = (
    16,
    "ef14208d0d00290c4f8c72d1856dc8ff6d35946c65bdb626d47be650afad9f1f",
);

#[test]
fn the_label_tables_and_the_wire_table_change_only_with_the_schema() {
    let contract = contract();
    let digest = tables_digest(&contract);
    assert_eq!(
        (SCHEMA, digest.as_str()),
        TABLES,
        "a label table, a first code or a wire row of the report changed: the schema's number moves with it, and \
         this pin moves with the schema"
    );
    let mut added = contract.clone();
    let checks = added["labels"]["recovery.check"].as_array_mut().unwrap();
    checks.push("a-later-label".into());
    assert_ne!(tables_digest(&added), digest, "a label added to one table");
    let mut widened = contract.clone();
    let flags = widened["wire"]["entry"].as_array_mut().unwrap();
    flags.swap(0, 1);
    assert_ne!(
        tables_digest(&widened),
        digest,
        "two wire rows in another order"
    );
}

/// A pin holds the table's label count and the first eight bytes of the SHA-256 of its label names in code order.
/// In the SHA-256 input, one line feed follows each name.
#[rustfmt::skip]
const HELD: [(&str, [(usize, &str); 8]); 25] = [
    ("role", [(4, "bbbe0a03197d8837"), (4, "bbbe0a03197d8837"), (4, "bbbe0a03197d8837"), (4, "bbbe0a03197d8837"), (4, "bbbe0a03197d8837"), (4, "bbbe0a03197d8837"), (4, "bbbe0a03197d8837"), (4, "bbbe0a03197d8837")]),
    ("volume_state", [(5, "48ba0e2b03c2aad6"), (5, "48ba0e2b03c2aad6"), (5, "48ba0e2b03c2aad6"), (5, "48ba0e2b03c2aad6"), (5, "48ba0e2b03c2aad6"), (5, "48ba0e2b03c2aad6"), (5, "48ba0e2b03c2aad6"), (5, "48ba0e2b03c2aad6")]),
    ("serving", [(5, "cdec48ac6aefc947"), (5, "cdec48ac6aefc947"), (5, "cdec48ac6aefc947"), (5, "cdec48ac6aefc947"), (5, "cdec48ac6aefc947"), (5, "cdec48ac6aefc947"), (5, "cdec48ac6aefc947"), (5, "cdec48ac6aefc947")]),
    ("withdrawal", [(18, "c520ec7fd1287cad"), (18, "c520ec7fd1287cad"), (19, "982c94f2389d701c"), (19, "982c94f2389d701c"), (19, "982c94f2389d701c"), (19, "982c94f2389d701c"), (19, "982c94f2389d701c"), (19, "982c94f2389d701c")]),
    ("refusal", [(11, "36d022f18f545005"), (11, "36d022f18f545005"), (11, "36d022f18f545005"), (11, "36d022f18f545005"), (11, "36d022f18f545005"), (11, "36d022f18f545005"), (11, "36d022f18f545005"), (11, "36d022f18f545005")]),
    ("enumeration", [(6, "e1ac4d42da2db424"), (6, "e1ac4d42da2db424"), (6, "e1ac4d42da2db424"), (6, "e1ac4d42da2db424"), (6, "e1ac4d42da2db424"), (6, "e1ac4d42da2db424"), (6, "e1ac4d42da2db424"), (6, "e1ac4d42da2db424")]),
    ("watermark", [(6, "5bd4230cc81dc9d8"), (6, "5bd4230cc81dc9d8"), (6, "5bd4230cc81dc9d8"), (6, "5bd4230cc81dc9d8"), (6, "5bd4230cc81dc9d8"), (6, "5bd4230cc81dc9d8"), (6, "5bd4230cc81dc9d8"), (6, "5bd4230cc81dc9d8")]),
    ("exit", [(15, "f9499377ca779dfa"), (16, "e46a93d4c76480c3"), (16, "e46a93d4c76480c3"), (17, "5a6056551e9ba34a"), (17, "5a6056551e9ba34a"), (17, "5a6056551e9ba34a"), (17, "5a6056551e9ba34a"), (17, "5a6056551e9ba34a")]),
    ("registrants", [(10, "00b99ff598c29f7c"), (10, "00b99ff598c29f7c"), (10, "00b99ff598c29f7c"), (10, "00b99ff598c29f7c"), (10, "00b99ff598c29f7c"), (10, "00b99ff598c29f7c"), (10, "00b99ff598c29f7c"), (10, "00b99ff598c29f7c")]),
    ("hold", [(4, "4f8b5e15b0fcc25d"), (4, "4f8b5e15b0fcc25d"), (4, "4f8b5e15b0fcc25d"), (4, "4f8b5e15b0fcc25d"), (4, "4f8b5e15b0fcc25d"), (4, "4f8b5e15b0fcc25d"), (4, "4f8b5e15b0fcc25d"), (4, "4f8b5e15b0fcc25d")]),
    ("readiness", [(7, "408a706c7a762317"), (7, "408a706c7a762317"), (7, "408a706c7a762317"), (7, "408a706c7a762317"), (7, "408a706c7a762317"), (7, "408a706c7a762317"), (7, "408a706c7a762317"), (7, "408a706c7a762317")]),
    ("metadata", [(16, "9a22e664ec520067"), (16, "9a22e664ec520067"), (16, "9a22e664ec520067"), (16, "9a22e664ec520067"), (16, "9a22e664ec520067"), (16, "9a22e664ec520067"), (16, "9a22e664ec520067"), (16, "9a22e664ec520067")]),
    ("load_refusal", [(12, "e9bd20332a3b7d7b"), (12, "e9bd20332a3b7d7b"), (12, "e9bd20332a3b7d7b"), (12, "e9bd20332a3b7d7b"), (12, "e9bd20332a3b7d7b"), (12, "e9bd20332a3b7d7b"), (12, "e9bd20332a3b7d7b"), (12, "e9bd20332a3b7d7b")]),
    ("load_cause", [(3, "e9932d6a6043a799"), (3, "e9932d6a6043a799"), (3, "e9932d6a6043a799"), (3, "e9932d6a6043a799"), (3, "e9932d6a6043a799"), (3, "e9932d6a6043a799"), (3, "e9932d6a6043a799"), (3, "e9932d6a6043a799")]),
    ("clock_class", [(4, "1b94125005e3a98f"), (4, "1b94125005e3a98f"), (4, "1b94125005e3a98f"), (4, "1b94125005e3a98f"), (4, "1b94125005e3a98f"), (4, "1b94125005e3a98f"), (4, "1b94125005e3a98f"), (4, "1b94125005e3a98f")]),
    ("recovery.kind", [(4, "343df07fb14e501f"), (4, "343df07fb14e501f"), (4, "343df07fb14e501f"), (4, "343df07fb14e501f"), (4, "343df07fb14e501f"), (4, "343df07fb14e501f"), (4, "343df07fb14e501f"), (4, "343df07fb14e501f")]),
    ("recovery.outcome", [(3, "ff01842eeec25f76"), (3, "ff01842eeec25f76"), (3, "ff01842eeec25f76"), (3, "ff01842eeec25f76"), (3, "ff01842eeec25f76"), (3, "ff01842eeec25f76"), (3, "ff01842eeec25f76"), (3, "ff01842eeec25f76")]),
    ("recovery.check", [(48, "fb8350552233cde3"), (48, "fb8350552233cde3"), (48, "fb8350552233cde3"), (48, "fb8350552233cde3"), (48, "fb8350552233cde3"), (49, "346eda700a7e53b2"), (49, "346eda700a7e53b2"), (49, "346eda700a7e53b2")]),
    ("recovery.next", [(4, "3dfc0d1677f5d6fb"), (4, "3dfc0d1677f5d6fb"), (4, "3dfc0d1677f5d6fb"), (4, "3dfc0d1677f5d6fb"), (4, "3dfc0d1677f5d6fb"), (4, "3dfc0d1677f5d6fb"), (4, "3dfc0d1677f5d6fb"), (4, "3dfc0d1677f5d6fb")]),
    ("recovery.store", [(13, "22a0b6b926f3e9ff"), (13, "22a0b6b926f3e9ff"), (13, "22a0b6b926f3e9ff"), (13, "22a0b6b926f3e9ff"), (13, "22a0b6b926f3e9ff"), (13, "22a0b6b926f3e9ff"), (13, "22a0b6b926f3e9ff"), (13, "22a0b6b926f3e9ff")]),
    ("phase", [(8, "a03efb5d4fe7b2f7"), (8, "a03efb5d4fe7b2f7"), (8, "a03efb5d4fe7b2f7"), (8, "a03efb5d4fe7b2f7"), (8, "a03efb5d4fe7b2f7"), (8, "a03efb5d4fe7b2f7"), (8, "a03efb5d4fe7b2f7"), (8, "a03efb5d4fe7b2f7")]),
    ("ended", [(8, "968a224afc16ccd7"), (10, "83aad84ef3e5d9ea"), (10, "83aad84ef3e5d9ea"), (10, "83aad84ef3e5d9ea"), (10, "83aad84ef3e5d9ea"), (10, "83aad84ef3e5d9ea"), (10, "83aad84ef3e5d9ea"), (10, "83aad84ef3e5d9ea")]),
    ("retention.first_damage", [(5, "d4c407eb88f7d70d"), (5, "d4c407eb88f7d70d"), (5, "d4c407eb88f7d70d"), (5, "d4c407eb88f7d70d"), (5, "d4c407eb88f7d70d"), (5, "d4c407eb88f7d70d"), (5, "d4c407eb88f7d70d"), (5, "d4c407eb88f7d70d")]),
    ("health", [(2, "6a328f6b5578d1d9"), (2, "6a328f6b5578d1d9"), (2, "6a328f6b5578d1d9"), (2, "6a328f6b5578d1d9"), (2, "6a328f6b5578d1d9"), (2, "6a328f6b5578d1d9"), (2, "6a328f6b5578d1d9"), (2, "6a328f6b5578d1d9")]),
    ("clock", [(2, "a7bfa5de1b4465f4"), (2, "a7bfa5de1b4465f4"), (2, "a7bfa5de1b4465f4"), (2, "a7bfa5de1b4465f4"), (2, "a7bfa5de1b4465f4"), (2, "a7bfa5de1b4465f4"), (2, "a7bfa5de1b4465f4"), (2, "a7bfa5de1b4465f4")]),
];

/// `label_digest` returns the digest that [`HELD`] pins for `names`.
fn label_digest(names: &[&str]) -> String {
    let mut hash = Sha256::new();
    for name in names {
        hash.update(name.as_bytes());
        hash.update(b"\n");
    }
    hex(&hash.finalize()[..8])
}

/// `held_labels` returns the prefix of `table` whose length [`HELD`] pins in `column`.
fn held_labels<'a>(contract: &'a Value, table: &str, column: usize) -> Vec<&'a str> {
    let (_, pins) = HELD.iter().find(|(name, _)| *name == table).unwrap();
    let listed = contract["labels"][table].as_array().unwrap().iter();
    (listed.take(pins[column].0))
        .map(|label| label.as_str().unwrap())
        .collect()
}

/// `pinned` compares each label list of `contract` with [`HELD`]: the whole list with the written schema's pin, and
/// its prefix with each earlier schema's.
///
/// # Errors
///
/// `pinned` names the first table and schema that differ, and the schema and link version that a new label takes.
fn pinned(contract: &Value) -> Result<(), String> {
    let next = format!(
        "a label joins a table under a new number alone: the report takes schema {} and the link version {}, and \
         `Tables::at` and `HELD` state each table at that schema",
        READS.1 + 1,
        crate::host::link::READS.1 + 1
    );
    for (table, pins) in HELD {
        let listed = contract["labels"][table].as_array().unwrap().iter();
        let names: Vec<&str> = listed.map(|label| label.as_str().unwrap()).collect();
        for (schema, (len, digest)) in (READS.0..).zip(pins) {
            if schema == SCHEMA && names.len() != len {
                let found = names.len();
                return Err(format!(
                    "`{table}` lists {found} labels where schema {schema} holds {len}; {next}"
                ));
            }
            if names.get(..len).map(label_digest).as_deref() != Some(digest) {
                return Err(format!(
                    "the first {len} labels of `{table}` are not the labels that schema {schema} holds; {next}"
                ));
            }
        }
    }
    Ok(())
}

/// The reader of each schema decodes each label [`HELD`] pins for it at its code and refuses every other code, so
/// an entry of schema 9 refuses a label that schema 10 added. A status of the link version beside each schema reads
/// its phase and its end label the same way, and refuses its entry one code past each table. A label appended to
/// any one table under the written numbers fails [`pinned`] with the two numbers to raise, and two labels in
/// another order fail it at schema 9.
#[test]
fn each_label_table_holds_its_pinned_labels_at_each_schema_and_link_version_this_build_reads() {
    use super::form_tests::sealed_as;
    use crate::host::link::{self, LinkError, Message, Status};
    let contract = contract();
    assert_eq!(
        (READS, SCHEMA, link::READS, link::VERSION),
        ((9, 16), 16, (10, 17), 17),
        "HELD states schemas 9 to 16, which statuses of link versions 10 to 17 carry"
    );
    let listed = contract["labels"].as_object().unwrap().keys();
    assert_eq!(
        listed.map(String::as_str).collect::<BTreeSet<_>>(),
        HELD.iter().map(|(table, _)| *table).collect(),
        "HELD states every label table of the contract"
    );
    assert_eq!(pinned(&contract), Ok(()));
    let fixture = unhex(
        contract["cases"]["owner-serving"]["bytes"]
            .as_str()
            .unwrap(),
    );
    let report = Reader::default().accept(&fixture, key_of).unwrap();
    let counted = |kept: Retention| Retention {
        expired: None,
        disputed_units: None,
        disputed_blocks: None,
        ..kept
    };
    let plain = VolumeEntry {
        ended_exit: None,
        witness: None,
        retention: report.entries[0].retention.map(counted),
        missed: None,
        evicted: None,
        reports_late: None,
        ..report.entries[0]
    };
    let entries = [plain];
    let forms = (READS.0..=READS.1).zip(link::READS.0..=link::READS.1);
    for (column, (schema, version)) in forms.enumerate() {
        let held = |table: &str| held_labels(&contract, table, column);
        let form = (
            schema,
            (report.writer.host, &KEY, report.writer.boot),
            &report.host,
            &entries[..],
            (report.sequence, report.sealed_at_us),
        );
        let sealed = match schema {
            9 => sealed_as::<ENTRY_9>(form.0, form.1, form.2, form.3, form.4),
            10 => sealed_as::<ENTRY_10>(form.0, form.1, form.2, form.3, form.4),
            11 => sealed_as::<ENTRY_11>(form.0, form.1, form.2, form.3, form.4),
            12 => sealed_as::<ENTRY_12>(form.0, form.1, form.2, form.3, form.4),
            13 | 14 => sealed_as::<ENTRY_13>(form.0, form.1, form.2, form.3, form.4),
            15 => sealed_as::<ENTRY_15>(form.0, form.1, form.2, form.3, form.4),
            _ => sealed_as::<ENTRY_16>(form.0, form.1, form.2, form.3, form.4),
        };
        let first = HEADER_LEN + host_len(schema).unwrap();
        let host = first.min(ENTRY);
        let behind = sealed[host..first].to_vec();
        let pad = vec![0; ENTRY - host];
        let sealed = [&sealed[..host], &pad[..], &sealed[first..]].concat();
        let accept = |bytes: Vec<u8>| {
            let report = [&bytes[..host], &behind[..], &bytes[ENTRY..]].concat();
            Reader::default().accept(&retagged(report), key_of)
        };
        let whole = match schema {
            SCHEMA => &fixture,
            _ => &sealed,
        };
        assert_labels_match(&contract, whole, &|table| Some(held(table).len()), &accept);
        let run = (1, link::Incarnation::new(1).unwrap());
        let status = Status {
            entry: Some(plain),
            ..Status::idle(plain.shard, plain.volume, run, Phase::Serving)
        };
        let mut carried = vec![0; link::STATUS_LEN];
        link::encode_status(&status, &mut carried).unwrap();
        let entry_at = link::STATUS_LEN - ENTRY_LEN - 8;
        let last = match version {
            12.. => carried.split_off(entry_at + ENTRY_LEN),
            _ => Vec::new(),
        };
        carried.truncate(entry_at);
        carried[..2].copy_from_slice(&version.to_be_bytes());
        carried.extend(&sealed[ENTRY..sealed.len() - TAG_LEN]);
        carried.extend(&last);
        let through = |bytes: Vec<u8>| {
            let entry = &bytes[ENTRY..bytes.len() - TAG_LEN];
            match link::decode(&[&carried[..entry_at], entry, &last[..]].concat()) {
                Ok(Message::Status(status)) => Ok(HostReport {
                    entries: vec![status.entry.expect("the status carries its entry")],
                    ..report.clone()
                }),
                Err(LinkError::Entry(refusal)) => Err(refusal),
                other => panic!("link version {version}: {other:?}"),
            }
        };
        let carries = |table: &str| !matches!(table, "health" | "clock");
        let in_entry = |table: &str| carries(table).then(|| held(table).len());
        assert_labels_match(&contract, &sealed, &in_entry, &through);
        let changed = |at: usize, code: usize| {
            let mut bytes = carried.clone();
            bytes[at] = u8::try_from(code).unwrap();
            link::decode(&bytes)
        };
        for (table, at) in [("phase", 3), ("ended", 5)] {
            let names = held(table);
            for code in 0..=255 {
                let read = changed(at, code).map(|message| match message {
                    Message::Status(status) if table == "phase" => Some(kebab(status.phase)),
                    Message::Status(status) => status.ended.map(kebab),
                    Message::Inbound(inbound) => panic!("{inbound:?}"),
                });
                let named = code.checked_sub(1).and_then(|at| names.get(at));
                let expected = match named {
                    Some(name) => Ok(Some((*name).to_owned())),
                    None if (table, code) == ("ended", 0) => Ok(None),
                    None => Err(LinkError::Field),
                };
                assert_eq!(read, expected, "link version {version}: {table} {code}");
            }
        }
        let mut packed = carried.clone();
        packed[entry_at + label_offset("load_cause") - ENTRY] |= 0x98;
        packed[entry_at + label_offset("load_refusal") - ENTRY] = 1;
        let refused = Err(LinkError::Entry(ReportError::Flag));
        assert_eq!(link::decode(&packed), refused, "link version {version}");
    }
    for (table, pins) in HELD {
        let mut planted = contract.clone();
        let labels = planted["labels"][table].as_array_mut().unwrap();
        labels.push("a-later-label".into());
        let (held, found) = (pins[7].0, pins[7].0 + 1);
        let refusal = format!(
            "`{table}` lists {found} labels where schema 16 holds {held}; a label joins a table under a new number \
             alone: the report takes schema 17 and the link version 18, and `Tables::at` and `HELD` state each \
             table at that schema"
        );
        assert_eq!(pinned(&planted), Err(refusal));
    }
    let mut reordered = contract.clone();
    let exits = reordered["labels"]["exit"].as_array_mut().unwrap();
    exits.swap(0, 1);
    let refusal = pinned(&reordered).unwrap_err();
    assert!(
        refusal.starts_with("the first 15 labels of `exit` are not the labels that schema 9 holds"),
        "{refusal}"
    );
}

/// A named pipe with no writer where the executable's file is read gives a build with no digest, inside three
/// seconds: `of` reads a regular file alone, so its open of the pipe returns at once. A read that opens whatever
/// stands at the path waits in that open for a writer that never comes, and a program's word `format-set` does
/// not end. The read runs on a thread. Behind the wait the case opens the pipe for writing and closes it, so a
/// read that did wait ends at the pipe's end.
#[test]
fn a_named_pipe_with_no_writer_where_the_executable_is_read_gives_no_digest_inside_three_seconds() {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "report-exe-pipe", 0o700);
    let pipe = dir.join("exe");
    crate::bind::fixture::make_fifo(&pipe);
    let (sent, read) = std::sync::mpsc::channel();
    let path = pipe.clone();
    let reader = std::thread::spawn(move || {
        let _ = sent.send(BuildIdentity::of(&path));
    });
    let build = read.recv_timeout(std::time::Duration::from_secs(3));
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&pipe);
    drop(writer);
    reader.join().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        build,
        Ok(BuildIdentity {
            era: records::ERA,
            digest: None
        }),
        "a read that waits for the pipe's writer gives no build inside three seconds"
    );
}

/// A device node where the executable's file is read gives a build with no digest: `/dev/null` opens at once
/// and reads as a file of no bytes, and `of` takes a regular file alone. A read that refused a pipe alone
/// would state for it the digest of no bytes.
#[test]
fn a_device_node_where_the_executable_is_read_gives_no_digest() {
    assert_eq!(
        BuildIdentity::of(std::path::Path::new("/dev/null")),
        BuildIdentity {
            era: records::ERA,
            digest: None
        },
        "a read that takes a device node states the digest of the bytes it read there"
    );
}

/// `executable_sha256` gives the SHA-256 of the bytes of the regular file at its path, and the error that kept
/// a digest from being read: the three bytes `abc` give the digest that FIPS 180-4 lists for them, a path with
/// no entry gives `NotFound`, and `/dev/null` gives an error. The device opens at once and reads as a file of
/// no bytes, so a read that took a device node would state the digest of no bytes for it.
#[test]
fn a_file_s_bytes_give_their_sha_256_and_a_file_that_gives_none_gives_its_error() {
    const ABC: [u8; 32] = [
        0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22,
        0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00,
        0x15, 0xad,
    ];
    let dir = crate::scratch::own_dir(&std::env::temp_dir(), "report-exe-digest", 0o700);
    let file = dir.join("abc");
    std::fs::write(&file, b"abc").unwrap();
    let read = executable_sha256(&file).map_err(|error| error.kind());
    let absent = executable_sha256(&dir.join("absent")).map_err(|error| error.kind());
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(read, Ok(ABC));
    assert_eq!(absent, Err(std::io::ErrorKind::NotFound));
    let device = executable_sha256(std::path::Path::new("/dev/null"));
    assert!(
        device.is_err(),
        "a read that takes a device node states the digest of the bytes it read there: {device:?}"
    );
}
