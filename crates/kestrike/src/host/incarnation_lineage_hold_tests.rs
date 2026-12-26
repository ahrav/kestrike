//! A restart refused in its lineage arm, read where an operator reads it. The arm's own hold is a refusal at the
//! full registrant table ahead of its bump, or at its Register, its preempt or its Report #2 behind that bump.
//! Each case drives such an end through [`incarnate`], takes the status the link's cell holds behind it into a
//! turn of the host's agent, reads the report that turn seals through the report's reader, and judges the entry
//! by the alarm row `hold-recorded-holder` of the shipped catalog. The holds beside them, a restart's plain
//! recorded-holder hold and a hold at a device check, are driven the same way and leave the report no entry.

use std::collections::BTreeMap;

use super::early_end::{MISSING, Sealed, sealed_behind};
use super::*;
use crate::failover::evidence::RESERVATION_CONFLICT;
use crate::failover::identity::Exhid;
use crate::failover::records::{AttachmentEvent, attachment_key};
use crate::failover::report::alarm_tests::{catalog, fired_on_entries, row};
use crate::failover::report::tests::{bare, kebab};
use crate::failover::report::{
    Health, RecordedRole, Recovery as Part, RecoveryCheck, RecoveryNext, RecoveryOutcome,
    VolumeEntry,
};
use crate::failover::sim::instance_of_host;
use crate::storage::DeviceStatus;

/// The row whose page the lineage arm's own hold raises.
const ROW: &str = "hold-recorded-holder";

/// The warm volume as a handoff leaves it to its target: the shard record names this host owner at `E = 4`, and
/// C's recorded pair holds the reservation. The table lists the own pair, holding nothing, where `registered`.
fn held_by_c(registered: bool) -> World {
    let mut rows = vec![registrant(c_pair(), 2, true)];
    if registered {
        rows.push(registrant(own(), 1, false));
    }
    World {
        registry: shared_table(rows),
        ..World::warm(false)
    }
}

/// [`held_by_c`] with no row of the own pair and the table at its bound: C's recorded pair holds beside one
/// registration under the key of an ended attach for each remaining row, each of a host of its own, which the
/// volume record lists as ended.
fn full_table() -> World {
    let world = held_by_c(false);
    let bound = limits().registrants();
    rewrite_volume(&world.store, |volume| {
        for at in 0..u8::try_from(bound - 1).unwrap() {
            let seq = volume.next;
            volume.next += 1;
            let host = Host::new(u64::from(at) + 40).unwrap();
            volume.events.push(AttachmentEvent {
                seq,
                kind: EventKind::Ended,
                host,
                era: ERA,
                instance: Some(instance_of_host(host)),
            });
            let pair = Pair {
                exhid: Exhid::new([0x70 + at; 16]).unwrap(),
                key: attachment_key(seq).unwrap(),
            };
            let mut registry = world.registry.borrow_mut();
            registry
                .entries
                .push(registrant(pair, 3 + u16::from(at), false));
        }
    });
    assert_eq!(world.registry.borrow().entries.len(), bound as usize);
    world
}

/// The values the row [`ROW`] names, by the field of the report contract each stands for: the values of its
/// condition under its signal, and those of each of its filters under the filter's field.
fn row_words() -> BTreeMap<String, Vec<String>> {
    let row = row(&catalog(), ROW);
    let values = |list: &serde_json::Value| -> Vec<String> {
        let list = list.as_array().expect("a list of labels");
        (list.iter())
            .map(|label| label.as_str().expect("a label").to_owned())
            .collect()
    };
    let signal = row["signal"].as_str().expect("the row's signal");
    let mut words = BTreeMap::from([(signal.to_owned(), values(&row["condition"]["values"]))]);
    for filter in row["where"].as_array().expect("the row's filters") {
        let field = filter["field"].as_str().expect("a filter's field");
        words.insert(field.to_owned(), values(&filter["in"]));
    }
    words
}

/// The labels of `part` under the fields the row [`ROW`] reads, in the form [`row_words`] gives the row's: a
/// field the part leaves null holds no label.
fn read_by_row(part: &Part) -> BTreeMap<String, Vec<String>> {
    let labels = [
        ("entries.recovery.check", part.check.map(kebab)),
        ("entries.recovery.kind", part.kind.map(kebab)),
        ("entries.recovery.outcome", part.outcome.map(kebab)),
    ];
    BTreeMap::from(labels.map(|(field, label)| (field.to_owned(), label.into_iter().collect())))
}

/// What a restart that held in its lineage arm at `target` leaves its host, where an operator reads it. The
/// incarnation ends held at `target` and hands over one final status, which the cell takes: phase `held`, the
/// label `held`, `target`, and no tenure, so that the agent draws no heartbeat entry and no progress from it.
/// The agent seals that status's entry: the role `owner`, the phase and the label, the `(g, 2E)` of `target`,
/// where the shard record stands, and the refusal's recovery part with the next step `hold`, one attempt, and
/// the 100 microseconds from the turn clock's first reading, which dates the start, to its second, which dates
/// the status. Every other field reads absent. Under the fields the row reads, the sealed entry's labels are
/// the row's own words, and the row fires once on it. The entry credits no owned role, and the host reads
/// unhealthy, since the record names a standby on another host and the process holds.
fn held_and_paged(sealed: (Ran, Status, Sealed), target: Target) {
    let (ran, last, sealed) = sealed;
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Held { recovery: target });
    assert_eq!(ending.left, None, "a held end does not park");
    assert!(
        ending.unpublished.is_none(),
        "the cell took the final status"
    );
    let fixed = inputs();
    let volume = fixed.holder().volume;
    let held = Part {
        kind: Some(RecoveryKind::Lineage),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::RecordedHolder),
        next: Some(RecoveryNext::Hold),
        store: None,
        attempts: Some(1),
        age_us: Some(100),
    };
    let epoch = ActivatedEpoch::new(2 * target.attempts).expect("the epoch of an attempt count");
    let entry = VolumeEntry {
        volume,
        shard: fixed.shard(),
        tenure: Some((target.generation, epoch)),
        phase: Some(Phase::Held),
        ended: Some(Label::Held),
        recovery: held,
        ..bare(volume.as_str(), RecordedRole::Owner)
    };
    let handed = Status {
        target: Some(target),
        entry: Some(entry),
        ended: Some(Label::Held),
        ..Status::idle(entry.shard, volume, run(2), Phase::Held)
    };
    assert_eq!(last, handed, "the final status names no tenure");
    assert_eq!(sealed.entries, [entry]);
    assert_eq!(
        read_by_row(&sealed.entries[0].recovery),
        row_words(),
        "the sealed entry reads the words of the row {ROW}"
    );
    assert_eq!(fired_on_entries(ROW, &sealed.entries), 1);
    assert_eq!(sealed.missing, MISSING, "the entry credits no owned role");
    assert_eq!(sealed.health, Some(Health::Unhealthy));
}

/// A Register of the lineage arm that the device refuses, behind the arm's acknowledged bump, pages
/// `hold-recorded-holder`. C's recorded pair holds and the table lists no row of the own pair, so the restart
/// takes the arm, bumps `E` and registers; the Register completes with a reservation conflict. The restart
/// holds at the bumped target, where the record stands, with Report #1 and the Register as its two commands.
#[test]
fn a_refused_register_of_the_lineage_arm_reaches_the_report_and_the_recorded_holder_row() {
    let world = held_by_c(false);
    world.registry.borrow_mut().mutation_status =
        Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1));
    let read = shard_now(&world.store);
    let sealed = sealed_behind(&world, Drive::plain());
    let bumped = Target {
        attempts: read.attempts + 1,
        ..Target::of(&read)
    };
    assert_eq!(Target::of(&shard_now(&world.store)), bumped);
    assert_eq!(commands(&world.registry), ["report", "register"]);
    held_and_paged(sealed, bumped);
}

/// A full registrant table that the lineage arm refuses to register into, ahead of its bump, pages
/// `hold-recorded-holder`. C's recorded pair holds, the table lists no row of the own pair and stands at its
/// bound, every row admitted. The restart holds at the target it read, with Report #1 as its one command and
/// the record as it stood.
#[test]
fn a_full_registrant_table_ahead_of_the_bump_reaches_the_report_and_the_recorded_holder_row() {
    let world = full_table();
    let read = shard_now(&world.store);
    let sealed = sealed_behind(&world, Drive::plain());
    assert_eq!(shard_now(&world.store), read, "no bump");
    assert_eq!(commands(&world.registry), ["report"]);
    held_and_paged(sealed, Target::of(&read));
}

/// [`held_by_c`] with the own pair registered, where C's holding pair pins an ended attach of C beside a later
/// live attach of C under another pair: a recorded holder the lineage arm does not preempt.
fn held_by_an_ended_attach_of_c() -> World {
    let world = held_by_c(true);
    rewrite_volume(&world.store, |volume| {
        let ended = volume.live(c_host()).expect("C's live attach");
        let entry = volume.events.iter_mut().find(|event| event.seq == ended);
        let entry = entry.expect("the entry of C's attach");
        (entry.kind, entry.instance) = (EventKind::Ended, None);
        volume.push(EventKind::Attach, c_host(), ERA);
        volume.events.last_mut().unwrap().instance = Some(instance_of(c_host()));
        let again = Pair {
            exhid: Exhid::new([0x6b; 16]).unwrap(),
            key: volume.attach_key(c_host()).unwrap(),
        };
        let bounds = crate::storage::gate_fixture::bounds_of(limits());
        *volume = volume.enroll(c_host(), again, &bounds).unwrap().unwrap();
        assert_eq!(
            volume.enrolled(c_host()),
            Some(again),
            "C's later attach holds its own pair"
        );
    });
    world
}

/// The holds beside the lineage arm's own hand over no final status, so the host's report holds no entry of
/// the shard and the row has nothing to read. Three restarts end held and leave the cell their `Starting`
/// status whole, as the incarnation published it at its start: no entry, no target and no exit label. The report
/// the agent seals holds no entry and counts the owned role missing, and the host reads healthy, since a
/// `Starting` status that names no held end reports no hold and is fresh.
/// The first refuses `recorded-holder` at Report #1, its one command, over a holder the arm does not preempt,
/// ahead of its bump. The second takes the arm, and its Report #2 still shows C's recorded pair holding, since
/// the preempt completed and removed nothing: it refuses `recorded-holder` behind its bump. Both read kind
/// `restart`, which the row's kind filter leaves out. The third holds at a device check: its Report #1, its one
/// command, completes with a reservation conflict.
#[test]
fn a_plain_recorded_holder_hold_and_a_hold_at_a_device_check_hand_over_no_final_status() {
    let unpreempted = held_by_c(true);
    unpreempted.registry.borrow_mut().mutation_status = Some(DeviceStatus::Nvme(0));
    let unreported = World::warm(false);
    unreported.registry.borrow_mut().report_status =
        Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1));
    let plain = (RecoveryKind::Restart, RecoveryCheck::RecordedHolder);
    let rows = [
        ("Report #1", held_by_an_ended_attach_of_c(), plain, 0, 1),
        ("Report #2", unpreempted, plain, 1, 3),
        (
            "a device check",
            unreported,
            (RecoveryKind::Restart, RecoveryCheck::FirstReport),
            0,
            1,
        ),
    ];
    let issued = ["report", "lineage", "report"];
    for (name, world, (kind, check), bumps, commanded) in rows {
        let read = shard_now(&world.store);
        let (ran, last, sealed) = sealed_behind(&world, Drive::plain());
        let ending = ran.ending.expect("a restart role runs its sequence");
        let target = Target {
            attempts: read.attempts + bumps,
            ..Target::of(&read)
        };
        assert_eq!(ending.exit, Exit::Held { recovery: target }, "{name}");
        assert_eq!(Target::of(&shard_now(&world.store)), target, "{name}");
        assert_eq!(commands(&world.registry), issued[..commanded], "{name}");
        let part = ran.status.recovery(0);
        assert_eq!(
            (part.kind, part.outcome, part.check, part.next),
            (
                Some(kind),
                Some(RecoveryOutcome::Refused),
                Some(check),
                Some(RecoveryNext::Hold)
            ),
            "{name}"
        );
        assert!(ending.unpublished.is_none(), "{name}");
        let fixed = inputs();
        let starting = Status::idle(
            fixed.shard(),
            fixed.holder().volume,
            run(2),
            Phase::Starting,
        );
        assert_eq!(last, starting, "{name}: the cell holds the start's status");
        assert_eq!(sealed.entries, [], "{name}");
        assert_eq!(sealed.missing, MISSING, "{name}");
        assert_eq!(sealed.health, Some(Health::Healthy), "{name}");
    }
}
