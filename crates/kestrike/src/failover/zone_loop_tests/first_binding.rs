use crate::failover::attachments::{InstanceId, Mismatch};
use crate::failover::poll::{self, Holder, Reads, owner_listing};
use crate::failover::records::{Host, attachment_seq};
use crate::failover::retire::Target;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
use crate::failover::zone_loop::plan::Step;

use super::actuate::{Cell, shard, take_over};
use super::config::config_of;
use super::directory::instance;
use super::observe::volume;
use super::reclaim::{detaches, gone, kinds, reclaims_of};

/// The fixture models a stray by adding `instance(99)` only to `world.instances`.
fn run_stray(cell: &mut Cell) -> InstanceId {
    let stray = instance(99);
    cell.fixture.world.instances.push(Instance {
        instance: stray,
        state: InstanceState::Running,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    });
    stray
}

fn name(cell: &mut Cell, host: Host, named: InstanceId) {
    let mut listing = cell.fixture.listing.clone().unwrap();
    let row = listing.hosts.iter_mut().find(|entry| entry.host == host);
    row.unwrap().instance = named;
    cell.fixture.listing = Some(listing);
}

fn bound(cell: &Cell, number: u32, host: Host) -> Option<InstanceId> {
    let held = cell.volume(number);
    held.event(held.live(host).unwrap()).unwrap().instance
}

fn records_of(outcomes: &[Outcome], number: u32) -> Vec<Verdict> {
    let of = shard(number);
    let recording = |outcome: &&Outcome| matches!(outcome.step, Step::RecordAttach { shard, .. } if shard == of);
    (outcomes.iter().filter(recording))
        .map(|outcome| outcome.verdict)
        .collect()
}

/// The Report lists the successor's enrolled pair alone, as the holder.
fn successor_poll(cell: &Cell, successor: Host) -> (Option<Result<(), Mismatch>>, poll::Verdict) {
    use crate::failover::evidence_tests::{entry, report};
    let (record, held, rows) = (cell.shard(1), cell.volume(1), cell.listed(1));
    let holder = Holder {
        volume: volume(1),
        host: successor,
        instance: instance(successor.get()),
    };
    let reads = Reads {
        shard: Some(&record),
        volume: Some(&held),
        listed: Some(&rows[..]),
        peers: &[],
    };
    let own = held.enrolled(successor).unwrap();
    let registrants = [entry(1, own, true)];
    let verdict = poll::poll(
        &holder,
        Target::of(&record),
        own,
        attachment_seq(own.key),
        Ok(&report(&registrants)),
        &reads,
        cell.bounds.bounds(),
    );
    (owner_listing(&holder, &reads), verdict)
}

/// Each observed record step returns `Verdict::Wait(Reason::RowUnlisted)` while the directory names an
/// unattached instance for the shard's owner. The volume record remains unchanged, with the owner's entry
/// unbound. The shard's `standby` remains `None`, and the attach-call count for its volume stays at zero.
/// During those 60 ticks, the shard whose owner the directory names by its attached instance binds that
/// instance and names a standby.
#[test]
fn a_first_row_naming_an_unattached_instance_is_refused_and_a_true_row_binds() {
    let mut cell = Cell::new(6, 2);
    let (misnamed, control) = (cell.shard(1).owner, cell.shard(2).owner);
    let stray = run_stray(&mut cell);
    name(&mut cell, misnamed, stray);
    let before = cell.volume(1);
    let mut refused = Vec::new();
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        refused.extend(records_of(&outcomes, 1));
    }
    assert!(refused.len() > 1, "{refused:?}");
    let waits = Verdict::Wait(Reason::RowUnlisted);
    assert!(
        refused.iter().all(|&verdict| verdict == waits),
        "{refused:?}"
    );
    assert_eq!(cell.volume(1), before);
    assert_eq!(bound(&cell, 1, misnamed), None);
    assert_eq!(cell.shard(1).standby, None);
    let requested = cell.attach_calls();
    assert!(
        requested.iter().all(|(on, _)| *on != volume(1)),
        "{requested:?}"
    );
    assert_eq!(bound(&cell, 2, control), Some(instance(control.get())));
    assert!(cell.shard(2).standby.is_some());
    cell.clean();
}

/// A refused first record preserves the cleanup boundary: a restarted loop binds the owner's entry to the
/// attached instance, and after the standby's takeover reclaim detaches only that instance. The successor's
/// poll verdict remains `Continue` from takeover through `Reclaim::Gone`.
#[test]
fn a_refused_first_row_leaves_a_takeover_the_listed_instance_to_detach_and_no_foreign_one() {
    let mut cell = Cell::new(6, 1);
    let first = cell.shard(1).owner;
    let attached = instance(first.get());
    let stray = run_stray(&mut cell);
    name(&mut cell, first, stray);
    let mut refused = Vec::new();
    for _ in 0..40 {
        let (_, outcomes) = cell.tick();
        refused.extend(records_of(&outcomes, 1));
        if !refused.is_empty() {
            break;
        }
    }
    assert_eq!(refused, [Verdict::Wait(Reason::RowUnlisted)]);
    assert_eq!(bound(&cell, 1, first), None);

    name(&mut cell, first, attached);
    cell.restart();
    cell.run_until(80, |cell| cell.shard(1).standby.is_some());
    assert_eq!(bound(&cell, 1, first), Some(attached));

    let successor = take_over(&cell, 1);
    cell.lose(first.get());
    let clean = (Some(Ok(())), poll::Verdict::Continue);
    assert_eq!(successor_poll(&cell, successor), clean);
    let mut seen = Vec::new();
    for _ in 0..200 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        assert_eq!(successor_poll(&cell, successor), clean, "at {at}");
        if gone(&cell, 1, first) {
            break;
        }
    }
    assert!(gone(&cell, 1, first), "{seen:?}");
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims_of(&seen, first)), expected);
    assert_eq!(detaches(&cell), [attached]);
    assert!(!cell.listed(1).contains(&attached.as_str().to_owned()));
    cell.clean();
}

/// An empty volume listing after owner loss still permits the first standby record to bind the owner's
/// directory instance.
#[test]
fn an_owner_terminated_before_its_first_standby_record_still_gets_a_fresh_host() {
    let mut cell = Cell::new(6, 1);
    let first = cell.shard(1).owner;
    let attached = instance(first.get());
    cell.lose(first.get());
    cell.fixture.world.detach(volume(1), attached);
    assert!(cell.listed(1).is_empty());
    let mut recorded = Vec::new();
    for _ in 0..120 {
        let (_, outcomes) = cell.tick();
        recorded.extend(records_of(&outcomes, 1));
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    assert_eq!(recorded, [Verdict::Advance]);
    assert_eq!(bound(&cell, 1, first), Some(attached));
    assert!(cell.shard(1).standby.is_some_and(|fresh| fresh != first));
    cell.clean();
}

/// The owner's row names its own instance, the owner terminates, its attachment ends, and the volume lists
/// one instance that the volume record binds for no host. With `writes_per_tick` 1, each record step of
/// shard 1 waits `Reason::RowUnlisted` over an unchanged volume record. Shard 2 then loses its standby, and
/// in a tick whose record step of shard 1 waited, the tick's one write advances a later write step of
/// shard 2, which names another standby. Once the listed instance detaches, the same loop records the
/// owner's directory instance and names a fresh host for shard 1.
#[test]
fn a_refused_first_record_of_a_lost_owner_leaves_the_tick_its_write_and_ends_with_the_listing() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    let first = cell.shard(1).owner;
    let attached = instance(first.get());
    let stranger = run_stray(&mut cell);
    cell.lose(first.get());
    cell.fixture.world.detach(volume(1), attached);
    cell.fixture.world.attach(volume(1), stranger);
    let before = cell.volume(1);
    let waits = Verdict::Wait(Reason::RowUnlisted);
    let mut refused = Vec::new();
    for _ in 0..200 {
        let (_, outcomes) = cell.tick();
        refused.extend(records_of(&outcomes, 1));
        if !refused.is_empty() && cell.shard(2).standby.is_some() {
            break;
        }
    }
    assert!(!refused.is_empty(), "no record step of shard 1 ran");
    let lost = cell.shard(2).standby.unwrap();
    cell.lose(lost.get());
    let other = shard(2);
    let writes = |step: &Step| {
        matches!(
            *step,
            Step::Reserve { shard, .. } | Step::RecordAttach { shard, .. } | Step::Designate { shard, .. }
                if shard == other
        )
    };
    let mut shared = 0;
    for _ in 0..200 {
        let (_, outcomes) = cell.tick();
        refused.extend(records_of(&outcomes, 1));
        let refusal = (outcomes.iter()).position(|outcome| outcome.verdict == waits);
        let later = refusal.map_or(&[][..], |at| &outcomes[at..]);
        for outcome in later.iter().filter(|outcome| writes(&outcome.step)) {
            assert_ne!(
                outcome.verdict,
                Verdict::Wait(Reason::Budget),
                "{outcomes:?}"
            );
            shared += usize::from(outcome.verdict == Verdict::Advance);
        }
        if cell.shard(2).standby.is_some_and(|named| named != lost) {
            break;
        }
    }
    assert!(
        refused.iter().all(|&verdict| verdict == waits),
        "{refused:?}"
    );
    assert!(
        refused.len() > 1 && shared > 0,
        "{refused:?}, {shared} shared ticks"
    );
    assert!(cell.shard(2).standby.is_some_and(|named| named != lost));
    assert_eq!(cell.volume(1), before);
    assert_eq!(cell.shard(1).standby, None);

    cell.fixture.world.detach(volume(1), stranger);
    cell.run_until(200, |cell| cell.shard(1).standby.is_some());
    assert_eq!(bound(&cell, 1, first), Some(attached));
    assert!(cell.shard(1).standby.is_some_and(|fresh| fresh != first));
    cell.clean();
}
