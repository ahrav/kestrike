//! Each row tests how the gate grades a standby outcome after a planned transfer names the standby as owner.
//! Each row pairs a standby outcome's shard record with its report entry.
//! The gate admitted the handoff of shard 1 from host 1 to host 3 and read host 1's planned exit.
//! The test reads the grade on the first tick after the observation window. It reads the gate's state and
//! reason on that tick, on a tick with a new standby enrolled, and on a tick past the progress bound.
//!
//! The test constructs the report entry for each standby outcome. `VolumeEntry::held_restart`, `held_unsent`,
//! `held_load` and `fell_back` check the held entries and the cold fallback's entry.
//! The expected values follow `graded` and the gate's transfer-release rule.

use super::rules::handoff;
use super::*;
use crate::failover::report::{
    Ended, Hold, Metadata, Phase, RecoveryCheck, RecoveryNext, StoreClass,
};
use crate::failover::rollout::grade::graded;
use crate::net::ownership::ShardGeneration;
use crate::storage::{LoadCause, LoadRefusal};

/// The gate's state, reason and unreleased action count after a tick.
type Read = (State, Option<Reason>, usize);

const WAITING: Read = (State::Verifying, None, 1);
const RELEASED: Read = (State::Idle, Some(Reason::NoWave), 0);
const UNVERIFIED: Read = (State::Halted, Some(Reason::ProgressUnverified), 1);

const fn halted(reason: Reason) -> Read {
    (State::Halted, Some(reason), 1)
}

/// Host 1 owns shard 1 and host 3 is its standby when the gate admits the handoff. On the next tick, the gate
/// reads host 1's `ExitStatus::Withdrawn` and `Withdrawal::Planned`.
fn handed() -> (World, Gate, Action) {
    let mut world = World::new();
    world.records.remove(&shard(5));
    world.entries.remove(&shard(5));
    world.states.remove(&shard(5));
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    assert_eq!(action.kind, ActionKind::Transfer { target: host(3) });
    world.later(1);
    let entry = world.entry(1);
    entry.exit = exit(action.id, ExitStatus::Withdrawn);
    entry.serving = Some(Serving::Withdrawn);
    entry.withdrawal = Some(Withdrawal::Planned);
    let withdrawn = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (withdrawn.state, withdrawn.reason, gate.halt()),
        (State::Verifying, None, None)
    );
    (world, gate, action)
}

/// `named` promotes host 3 from standby to owner of shard 1, clears the standby assignment, and sets the
/// attempt count to the admitted count plus `above`. The survey reads the shard as enrolling.
fn named(world: &mut World, above: u32) -> ShardRecord {
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += above;
    record.standby = None;
    let record = *record;
    world.states.insert(shard(1), (enrolling(2), None));
    record
}

fn tenure_at(record: &ShardRecord, attempts: u32) -> Option<(ShardGeneration, ActivatedEpoch)> {
    Some((
        record.generation,
        ActivatedEpoch::new(attempts * 2).unwrap(),
    ))
}

/// Host 3 serves shard 1 at the record's tenure after a completed recovery of `kind`.
fn serves(world: &mut World, above: u32, kind: RecoveryKind) -> &mut VolumeEntry {
    let record = named(world, above);
    let mut entry = serving_entry(&record);
    entry.recovery.kind = Some(kind);
    world.entries.insert(shard(1), entry);
    world.entry(1)
}

/// `held_bump` constructs the final entry for a restart held on its bump, using attempt count `read` for the
/// entry's tenure. `StoreClass::Unknown` gives the unknown reply and `StoreClass::Refused` the unsent bump.
fn held_bump(record: &ShardRecord, read: u32, store: StoreClass) -> VolumeEntry {
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        tenure: tenure_at(record, read),
        phase: Some(Phase::Held),
        ended: Some(Ended::Held),
        recovery: Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Bump),
            next: Some(RecoveryNext::Hold),
            store: Some(store),
            ..Recovery::UNAVAILABLE
        },
        ..VolumeEntry::unobserved(record.active, record.shard)
    };
    assert!(entry.held_restart() || entry.held_unsent(), "{entry:?}");
    entry
}

fn waits(_: &mut World, _: u32) {}

fn written(world: &mut World, _: u32) {
    named(world, 1);
    world.unreported.push(shard(1));
}

fn bumped(world: &mut World, _: u32) {
    named(world, 2);
    world.unreported.push(shard(1));
}

fn took_over(world: &mut World, _: u32) {
    serves(world, 1, RecoveryKind::Takeover);
}

fn taking_over(world: &mut World, _: u32) {
    serves(world, 1, RecoveryKind::Takeover).serving = Some(Serving::Recovering);
}

fn took_over_above(world: &mut World, _: u32) {
    serves(world, 2, RecoveryKind::Takeover);
}

fn lineage(world: &mut World, _: u32) {
    serves(world, 2, RecoveryKind::Lineage);
}

fn bumped_again(world: &mut World, _: u32) {
    serves(world, 3, RecoveryKind::Restart);
}

fn bump_unknown(world: &mut World, admitted: u32) {
    let record = named(world, 1);
    let entry = held_bump(&record, admitted + 1, StoreClass::Unknown);
    world.entries.insert(shard(1), entry);
}

fn bump_unknown_committed(world: &mut World, admitted: u32) {
    let record = named(world, 2);
    let entry = held_bump(&record, admitted + 1, StoreClass::Unknown);
    world.entries.insert(shard(1), entry);
}

fn bump_unsent(world: &mut World, admitted: u32) {
    let record = named(world, 1);
    let entry = held_bump(&record, admitted + 1, StoreClass::Refused);
    world.entries.insert(shard(1), entry);
}

fn held_load(world: &mut World, _: u32) {
    let record = named(world, 2);
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        tenure: tenure_at(&record, record.attempts),
        phase: Some(Phase::Held),
        ended: Some(Ended::Held),
        metadata: Some(Metadata::Unloadable),
        load_refusal: Some(LoadRefusal::Limits),
        load_cause: Some(LoadCause::Limit),
        recovery: Recovery {
            kind: Some(RecoveryKind::Lineage),
            outcome: Some(RecoveryOutcome::Completed),
            ..Recovery::UNAVAILABLE
        },
        served: Some(0),
        ..VolumeEntry::unobserved(record.active, record.shard)
    };
    assert!(entry.held_load(), "{entry:?}");
    world.entries.insert(shard(1), entry);
}

fn fell_back(world: &mut World, _: u32) {
    let entry = serves(world, 3, RecoveryKind::Restart);
    entry.metadata = Some(Metadata::Open);
    entry.load_refusal = Some(LoadRefusal::Limits);
    entry.load_cause = Some(LoadCause::Limit);
    assert!(entry.fell_back().is_some(), "{entry:?}");
}

fn unread(world: &mut World, _: u32) {
    serves(world, 2, RecoveryKind::Lineage).served = Some(0);
}

fn withdrew(world: &mut World, _: u32) {
    let entry = serves(world, 2, RecoveryKind::Lineage);
    entry.serving = Some(Serving::Withdrawn);
    entry.withdrawal = Some(Withdrawal::Report);
}

fn authority_held(world: &mut World, _: u32) {
    serves(world, 2, RecoveryKind::Lineage).hold = Some(Hold::Held);
}

fn damaged_load(world: &mut World, _: u32) {
    serves(world, 2, RecoveryKind::Lineage).retention = damaged();
}

fn written_waiting(world: &mut World, _: u32) {
    let before = world.records[&shard(1)];
    named(world, 1);
    world.unreported.push(shard(1));
    world.departed.push((host(3), standby_entry(&before)));
}

fn early_end(
    world: &mut World,
    phase: Phase,
    ended: Ended,
    observed: (Option<Metadata>, Recovery),
) {
    let record = named(world, 2);
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        metadata: observed.0,
        recovery: observed.1,
        phase: Some(phase),
        ended: Some(ended),
        ..VolumeEntry::unobserved(record.active, record.shard)
    };
    world.entries.insert(shard(1), entry);
}

fn setup_fault(world: &mut World, _: u32) {
    early_end(
        world,
        Phase::Starting,
        Ended::Fault,
        (None, Recovery::UNAVAILABLE),
    );
}

fn unsupported_root(world: &mut World, _: u32) {
    let recovery = Recovery {
        kind: Some(RecoveryKind::Lineage),
        outcome: Some(RecoveryOutcome::Completed),
        ..Recovery::UNAVAILABLE
    };
    let observed = (Some(Metadata::Unsupported), recovery);
    early_end(world, Phase::Recovering, Ended::Held, observed);
}

struct Row {
    name: &'static str,
    set: fn(&mut World, u32),
    enrolls: bool,
    grade: (Grade, bool),
    first: Read,
    enrolled: Option<Read>,
    past: Read,
}

const fn row(
    name: &'static str,
    set: fn(&mut World, u32),
    grade: (Grade, bool),
    first: Read,
    past: Read,
) -> Row {
    Row {
        name,
        set,
        enrolls: false,
        grade,
        first,
        enrolled: None,
        past,
    }
}

const fn enrolling_row(
    name: &'static str,
    set: fn(&mut World, u32),
    grade: (Grade, bool),
    reads: [Read; 3],
) -> Row {
    Row {
        name,
        set,
        enrolls: true,
        grade,
        first: reads[0],
        enrolled: Some(reads[1]),
        past: reads[2],
    }
}

const OPEN: (Grade, bool) = (Grade::Inconclusive, false);
const LINEAGE: (Grade, bool) = (Grade::Inconclusive, true);

const fn unhealthy(reason: Reason, lineage: bool) -> (Grade, bool) {
    (Grade::Unhealthy(reason), lineage)
}

fn rows() -> Vec<Row> {
    use Reason::{LoadDamage, RestartRefused, Takeover};
    let withdrawal = Reason::Withdrawal;
    vec![
        row("wait/record-unchanged", waits, OPEN, WAITING, UNVERIFIED),
        row("write/no-entry", written, OPEN, WAITING, UNVERIFIED),
        row(
            "write/standby-entry-kept",
            written_waiting,
            OPEN,
            WAITING,
            UNVERIFIED,
        ),
        row("bump/no-entry", bumped, OPEN, WAITING, UNVERIFIED),
        row(
            "bring-up/setup-fault",
            setup_fault,
            OPEN,
            WAITING,
            UNVERIFIED,
        ),
        row(
            "bring-up/unsupported-root",
            unsupported_root,
            OPEN,
            WAITING,
            UNVERIFIED,
        ),
        row(
            "takeover/serving-at-the-write",
            took_over,
            unhealthy(Takeover, false),
            halted(Takeover),
            halted(Takeover),
        ),
        row(
            "takeover/recovering-at-the-write",
            taking_over,
            unhealthy(Takeover, false),
            halted(Takeover),
            halted(Takeover),
        ),
        row(
            "takeover/at-the-bump-count",
            took_over_above,
            unhealthy(Takeover, false),
            halted(Takeover),
            halted(Takeover),
        ),
        enrolling_row(
            "lineage/serving",
            lineage,
            LINEAGE,
            [WAITING, RELEASED, RELEASED],
        ),
        row(
            "lineage/standby-absent",
            lineage,
            LINEAGE,
            WAITING,
            UNVERIFIED,
        ),
        enrolling_row(
            "restart/first-read-above-the-bump",
            bumped_again,
            OPEN,
            [WAITING, WAITING, UNVERIFIED],
        ),
        row(
            "bump/unknown-reply",
            bump_unknown,
            unhealthy(RestartRefused, false),
            halted(RestartRefused),
            halted(RestartRefused),
        ),
        row(
            "bump/unknown-reply-committed",
            bump_unknown_committed,
            unhealthy(RestartRefused, false),
            halted(RestartRefused),
            halted(RestartRefused),
        ),
        row(
            "bump/unsent",
            bump_unsent,
            unhealthy(RestartRefused, false),
            halted(RestartRefused),
            halted(RestartRefused),
        ),
        row(
            "load/held-refused",
            held_load,
            unhealthy(LoadDamage, true),
            halted(LoadDamage),
            halted(LoadDamage),
        ),
        row(
            "load/fell-back-cold",
            fell_back,
            unhealthy(LoadDamage, false),
            halted(LoadDamage),
            halted(LoadDamage),
        ),
        enrolling_row(
            "serving/no-read-completed",
            unread,
            LINEAGE,
            [WAITING, WAITING, UNVERIFIED],
        ),
        row(
            "serving/withdrawn-for-a-report",
            withdrew,
            unhealthy(withdrawal, true),
            halted(withdrawal),
            halted(withdrawal),
        ),
        row(
            "serving/authority-held",
            authority_held,
            unhealthy(RestartRefused, true),
            halted(RestartRefused),
            halted(RestartRefused),
        ),
        row(
            "serving/retention-damage",
            damaged_load,
            unhealthy(LoadDamage, true),
            halted(LoadDamage),
            halted(LoadDamage),
        ),
    ]
}

#[test]
fn each_outcome_of_a_transfer_s_target_reads_its_grade_and_its_gate_state() {
    let mut read = Vec::new();
    let mut expected = Vec::new();
    for row in rows() {
        let (mut world, mut gate, action) = handed();
        let (_, _, admitted) = action.shard;
        world.later(20);
        (row.set)(&mut world, admitted);
        let grade = graded(&action, &world.observation(), &bounds());
        let outcome = tick(&mut gate, &mut world, Vec::new());
        let first = (outcome.state, outcome.reason, gate.unreleased().count());
        let enrolled = row.enrolls.then(|| {
            world.later(20);
            world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
            world.states.insert(shard(1), (ShardState::Protected, None));
            let outcome = tick(&mut gate, &mut world, Vec::new());
            (outcome.state, outcome.reason, gate.unreleased().count())
        });
        world.later(10_001);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        let past = (outcome.state, outcome.reason, gate.unreleased().count());
        println!("{}\t{grade:?}\t{first:?}\t{enrolled:?}\t{past:?}", row.name);
        read.push((row.name, grade, first, enrolled, past));
        expected.push((row.name, row.grade, row.first, row.enrolled, row.past));
    }
    assert_eq!(read, expected);
}
