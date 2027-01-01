use std::collections::{BTreeMap, BTreeSet};

use crate::failover::arbiter::Partition;
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::Pair;
use crate::failover::reconcile::{Binding as RecordBinding, Listing, Reconciler, StandbyGate};
use crate::failover::records::{
    AttachmentEvent, ERA, EventKind, Host, MAX_ATTACHED, RecordedPair, ShardRecord, VolumeId,
    VolumeRecord, attachment_key,
};
use crate::failover::report::Gauge;
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::{Census, Need, Zone};
use crate::failover::zone_loop::actuate::{Discard, Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::{Context, Debts, Moves, Step, Survey, Unit, plan};
use crate::failover::zone_loop::slot::Slots;
use crate::failover::zone_loop::sources::{Attacher, DetachReply, Witness};
use crate::failover::zone_loop::status::{Blocker, Exposure, ShardState};
use crate::storage::store::Key;
use crate::storage::store::sim::Arm;

use super::actuate::{
    After, Cell, Faults, Hook, census_of, changed_commits, hosts_of, keeps_volume, owner,
    plant_shard, plant_volume, reconciler_client, shard, stored,
};
use super::config::config_of;
use super::directory::instance;
use super::first_binding::{
    PARKED, bound, holder_poll, name, parked, parked_under, records_of as recorded, run_stray, slot,
};
use super::observe::{S, START, ZONE, volume};
use super::owed::writes;
use super::slot_host::tight_tick;
use super::world::{AttachFault, DetachFault, Event};

#[path = "stated.rs"]
mod stated;

#[path = "relisted_slot.rs"]
mod relisted_slot;

pub(super) fn gone(cell: &Cell, number: u32, host: Host) -> bool {
    let held = cell.volume(number);
    held.latest(host)
        .is_some_and(|(_, event)| event.kind == EventKind::Gone)
}

fn host_of(step: &Step) -> Option<Host> {
    match *step {
        Step::End { host, .. } | Step::Detach { host, .. } | Step::ReleaseAttach { host, .. } => {
            Some(host)
        }
        _ => None,
    }
}

pub(super) fn reclaims_of(seen: &[(u64, Outcome)], of: Host) -> Vec<(u64, Reclaim)> {
    let mine = seen
        .iter()
        .filter(|(_, outcome)| host_of(&outcome.step) == Some(of));
    mine.filter_map(|(at, outcome)| Some((*at, outcome.reclaim?)))
        .collect()
}

pub(super) fn kinds(reclaims: &[(u64, Reclaim)]) -> Vec<Reclaim> {
    reclaims.iter().map(|(_, reclaim)| *reclaim).collect()
}

pub(super) fn detaches(cell: &Cell) -> Vec<InstanceId> {
    let events = cell.fixture.world.events();
    let calls = events.iter().filter_map(|event| match *event {
        Event::Detach(_, instance) => Some(instance),
        _ => None,
    });
    calls.collect()
}

fn run(cell: &mut Cell, ticks: usize, done: impl Fn(&Cell) -> bool) -> Vec<(u64, Outcome)> {
    let mut seen = Vec::new();
    for _ in 0..ticks {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        for number in 1..=cell.fixture.shards {
            assert!(cell.volume(number).live_hosts().count() <= MAX_ATTACHED);
        }
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        if done(cell) {
            return seen;
        }
    }
    panic!("no fixpoint within {ticks} ticks: {seen:?}");
}

fn settled_releases(seen: &[(u64, Outcome)]) -> bool {
    let moved = Verdict::Wait(Reason::Moved);
    let releases = seen
        .iter()
        .filter(|(_, o)| matches!(o.step, Step::ReleaseAttach { .. }));
    releases
        .clone()
        .all(|(_, outcome)| outcome.verdict != moved)
}

fn record_third(cell: &Cell) -> Host {
    record_entry(cell, host(5))
}

/// Records an attach entry of `third` on shard 1's volume through another reconciler; no attachment follows.
pub(super) fn record_entry(cell: &Cell, third: Host) -> Host {
    record_on(cell, 1, third)
}

/// A separate `Reconciler` records an attach entry for `third` on shard `number`'s volume, leaving the
/// attachment state unchanged.
pub(super) fn record_on(cell: &Cell, number: u32, third: Host) -> Host {
    let gate = StandbyGate::qualified();
    let mut recorder = Reconciler::new(reconciler_client(cell.store()));
    let peers: Vec<crate::failover::attachments::Peer> = (1..=cell.fixture.hosts)
        .map(|n| crate::failover::attachments::Peer {
            host: host(n),
            instance: instance(n),
        })
        .collect();
    let binding = RecordBinding {
        instance: instance(third.get()),
        unbound: &peers,
        listing: None,
        stated: &[],
    };
    let bounds = *cell.bounds.bounds();
    let era = crate::failover::records::ERA;
    let (of, on) = (shard(number), volume(number));
    recorder
        .record_standby(&gate, of, on, third, era, &bounds, &binding)
        .unwrap();
    third
}

fn attach_third(cell: &mut Cell) -> Host {
    let third = record_third(cell);
    cell.fixture.world.attach(volume(1), instance(5));
    cell.tick();
    third
}

#[test]
fn a_replaced_lost_standby_is_ended_dropped_detached_and_released_after_two_settled_listings() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let before = cell.snapshot();
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, lost));
    let reclaims = reclaims_of(&seen, lost);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims), expected);
    assert!(settled_releases(&seen), "{seen:?}");
    let successor = cell.shard(1).standby.unwrap();
    assert_ne!(successor, lost);
    let designated = (seen.iter()).find(|(_, outcome)| {
        matches!(outcome.step, Step::Designate { host, .. } if host == successor)
            && outcome.verdict == Verdict::Advance
    });
    assert!(designated.unwrap().0 < reclaims[0].0);
    let config = cell.bounds.config();
    let (settle, tick) = (config.detach_settle_us, config.tick_us);
    let (detached, released) = (reclaims[1].0, reclaims[2].0);
    assert_eq!(released - detached, 2 * tick + 2 * settle, "{reclaims:?}");
    assert_eq!(detaches(&cell), [instance(lost.get())]);
    assert!(
        !cell
            .listed(1)
            .contains(&instance(lost.get()).as_str().to_owned())
    );
    assert!(keeps_volume(&cell, &before));
    cell.clean();
}

#[test]
fn a_later_detach_of_the_released_instance_restarts_the_release_settle() {
    use crate::failover::zone_loop::reclaim::Sent;
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    run(&mut cell, 200, |cell| !detaches(cell).is_empty());
    let config = cell.bounds.config();
    let settle = config.detach_settle_us;
    let later = cell.now_us + settle / 2;
    while cell.now_us < later {
        cell.tick();
    }
    let pair = (volume(1), instance(lost.get()));
    let resent = cell.now_us;
    let sent = Sent {
        at_us: resent,
        returned_us: None,
        undated: false,
    };
    cell.zone.detached.insert(pair, sent);
    cell.zone.clean.retain(|(_, held, _), _| *held != volume(1));
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, lost));
    let reclaims = reclaims_of(&seen, lost);
    let released = reclaims.last().map(|(at, _)| *at);
    assert!(
        released.is_some_and(|at| at >= resent + 2 * settle),
        "{released:?} {resent} {reclaims:?}"
    );
    cell.clean();
}

#[test]
fn a_lost_named_standby_is_replaced_at_the_pair_cap_floor_of_three() {
    let mut config = config_of(8);
    config.owner.registrant_max = 3;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, lost));
    let successor = cell.shard(1).standby.unwrap();
    assert_ne!(successor, lost);
    assert!(cell.volume(1).enrolled(successor).is_some());
    assert!(cell.volume(1).pairs.len() <= 3);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims_of(&seen, lost)), expected);
    cell.clean();
}

#[test]
fn a_detach_before_the_owners_pair_drop_fails_the_order_check() {
    let mut cell = Cell::new(6, 1);
    cell.drops = false;
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    cell.run_until(100, |cell| cell.volume(1).ended(lost));
    for _ in 0..40 {
        let (survey, _) = cell.tick();
        let unwinding = |step: &Step| matches!(step, Step::Detach { host, .. } | Step::ReleaseAttach { host, .. } if *host == lost);
        let planned = survey.plan().steps.iter().any(unwinding);
        assert!(!planned, "{:?}", survey.plan().steps);
    }
    let held = cell.volume(1);
    let (seq, _) = held.latest(lost).unwrap();
    assert!(held.pinned(lost, seq).is_some());
    assert!(detaches(&cell).is_empty());
    cell.clean();
    cell.fixture.world.detached(volume(1), instance(lost.get()));
    let breaks = cell.fixture.world.breaks.len();
    assert_eq!(breaks, 1, "a detach while the entry's pair is recorded");
    cell.fixture.world.breaks.clear();
    // A detach request that does not land is checked too: its witness is read with the pair dropped, and the record
    // holds the pair again when the request goes out.
    let pinned = cell.volume(1);
    cell.drop_ended_pairs();
    let mut reader = Reconciler::new(reconciler_client(cell.store()));
    let witness = reader
        .detachable(ZONE, &cell.shard(1), volume(1), lost, &[], &[])
        .unwrap();
    plant_volume(&cell, 1, |held| *held = pinned);
    cell.fault_next(Arm::Timeout { commit: false });
    let reply = cell.calls().detach(Witness::Ended(&witness));
    assert_eq!(reply, DetachReply::Unknown);
    let breaks = cell.fixture.world.breaks.len();
    assert_eq!(breaks, 1, "a detach request that does not land");
    cell.fixture.world.breaks.clear();
    cell.drops = true;
    run(&mut cell, 120, |cell| gone(cell, 1, lost));
    cell.clean();
}

#[test]
fn an_attach_that_never_enrolled_is_ended_detached_without_a_drop_and_released() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(stuck.get());
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, stuck));
    let reclaims = reclaims_of(&seen, stuck);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims), expected);
    assert!(reclaims[1].0 - reclaims[0].0 <= 2 * 10 * S, "{reclaims:?}");
    assert_eq!(detaches(&cell), [instance(stuck.get())]);
    let standby = cell.shard(1).standby;
    assert!(standby.is_some_and(|named| named != stuck), "{standby:?}");
    cell.clean();
}

#[test]
fn a_failed_attach_that_lands_late_is_detached_again_and_released_after_clean_listings() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.fixture
        .world
        .faults
        .attach
        .extend([AttachFault::Refuse; 4]);
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let late = hosts_of(&cell.volume(1))[1];
    let mut seen = run(&mut cell, 200, |cell| cell.volume(1).ended(late));
    for _ in 0..35 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
    }
    assert!(!gone(&cell, 1, late));
    cell.fixture.world.attach(volume(1), instance(late.get()));
    let landed = cell.now_us;
    seen.extend(run(&mut cell, 200, |cell| gone(cell, 1, late)));
    let reclaims = reclaims_of(&seen, late);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims), expected);
    let settle = cell.bounds.config().detach_settle_us;
    assert!(settled_releases(&seen), "{seen:?}");
    assert!(reclaims[1].0 >= landed);
    assert!(reclaims[2].0 - reclaims[1].0 >= 2 * settle, "{reclaims:?}");
    assert_eq!(detaches(&cell), [instance(late.get())]);
    cell.clean();
}

/// DETACH-RELISTED: an instance that lists again after its entry reads `Gone` takes a detach under a `Relisted`
/// witness, at most once per `detach_settle_us`, and its record keeps the gone entry. The gone entry stands at
/// sequence 1 in one case and at sequence 2, after an earlier candidate's entry, in the other.
#[test]
fn an_instance_that_lists_again_after_gone_is_detached() {
    for rounds in [1, 2] {
        relisted_after_gone(rounds);
    }
}

fn relisted_after_gone(rounds: usize) {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.fixture
        .world
        .faults
        .attach
        .extend(vec![AttachFault::Refuse; 4 * rounds]);
    cell.run_until(80, |cell| hosts_of(&cell.volume(1)).len() > rounds);
    let late = hosts_of(&cell.volume(1))[rounds];
    run(&mut cell, 400, |cell| gone(cell, 1, late));
    let seq = cell.volume(1).latest(late).map(|(seq, _)| seq);
    assert_eq!(seq, Some(rounds as u32));
    let before = detaches(&cell).len();
    let record = cell.volume(1);
    cell.fixture
        .world
        .faults
        .detach
        .push_back(DetachFault::Lingers);
    cell.fixture.world.attach(volume(1), instance(late.get()));
    let landed = cell.now_us;
    let seen = run(&mut cell, 200, |cell| {
        !cell
            .listed(1)
            .contains(&instance(late.get()).as_str().to_owned())
    });
    let requested: Vec<u64> = reclaims_of(&seen, late)
        .into_iter()
        .filter(|(_, reclaim)| *reclaim == Reclaim::DetachRequested)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(requested.len(), 2, "{seen:?}");
    assert!(requested[0] >= landed);
    let settle = cell.bounds.config().detach_settle_us;
    assert!(requested[1] - requested[0] >= settle, "{requested:?}");
    assert_eq!(detaches(&cell).len(), before + 2);
    assert_eq!(cell.volume(1).latest(late), record.latest(late));
    assert!(gone(&cell, 1, late));
    cell.clean();
}

/// DETACH-AFTER-DROP and DETACH-RELISTED treat an instance named by a live host's directory row as held by that
/// host. The directory binding keeps the standby's instance attached and preserves the reclaimed host's entry kind,
/// but when the reclaimed host's `Ended` entry names that host's own instance, the instance detaches and the host's
/// latest entry becomes `Gone`.
#[test]
fn a_reclaimed_entry_bound_to_an_instance_a_live_host_holds_through_the_directory_takes_no_detach()
{
    let cases = [
        (EventKind::Ended, true),
        (EventKind::Gone, true),
        (EventKind::Ended, false),
    ];
    for (kind, shared) in cases {
        let mut cell = Cell::new(6, 1);
        cell.fixture.waiting = true;
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let record = cell.shard(1);
        let standby = record.standby.unwrap();
        let named = [record.owner, standby];
        let reclaimed = (1..=6).map(host).find(|held| !named.contains(held));
        let reclaimed = reclaimed.unwrap();
        let bound = match shared {
            true => instance(standby.get()),
            false => instance(reclaimed.get()),
        };
        plant_volume(&cell, 1, |held| {
            let at = held.live(standby).unwrap();
            let standing = held.events.iter_mut().find(|entry| entry.seq == at);
            standing.unwrap().instance = None;
            let seq = held.push(EventKind::Attach, reclaimed, ERA);
            let entry = held.events.iter_mut().find(|entry| Some(entry.seq) == seq);
            let entry = entry.unwrap();
            (entry.kind, entry.instance) = (kind, Some(bound));
        });
        assert!(cell.volume(1).bound_by_lookup(standby));
        if !shared {
            cell.fixture.world.attach(volume(1), bound);
        }
        let listed = |cell: &Cell| cell.listed(1).contains(&bound.as_str().to_owned());
        assert!(listed(&cell), "{kind:?} {shared}");
        if shared {
            for _ in 0..30 {
                cell.tick();
            }
            assert!(
                !detaches(&cell).contains(&bound),
                "{kind:?}: a detach of the held instance"
            );
            let latest = cell
                .volume(1)
                .latest_entry(reclaimed)
                .map(|(_, entry)| entry.kind);
            assert_eq!(latest, Some(kind), "{kind:?}: the entry moved");
            assert!(listed(&cell));
        } else {
            run(&mut cell, 200, |cell| gone(cell, 1, reclaimed));
            assert_eq!(detaches(&cell), [bound]);
            assert!(!listed(&cell));
        }
        cell.clean();
    }
}

#[test]
fn an_entry_on_an_instance_a_live_host_holds_through_the_directory_stops_no_later_detach_of_its_shard()
 {
    for kind in [EventKind::Ended, EventKind::Gone] {
        let mut cell = Cell::new(6, 1);
        cell.fixture.waiting = true;
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let record = cell.shard(1);
        let standby = record.standby.unwrap();
        let named = [record.owner, standby];
        let mut free = (1..=6).map(host).filter(|held| !named.contains(held));
        let (first, later) = (free.next().unwrap(), free.next().unwrap());
        let (shared, own) = (instance(standby.get()), instance(later.get()));
        plant_volume(&cell, 1, |held| {
            let at = held.live(standby).unwrap();
            let standing = held.events.iter_mut().find(|entry| entry.seq == at);
            standing.unwrap().instance = None;
            for (of, kind, bound) in [(first, kind, shared), (later, EventKind::Ended, own)] {
                held.push(EventKind::Attach, of, ERA).unwrap();
                let entry = held.events.last_mut().unwrap();
                (entry.kind, entry.instance) = (kind, Some(bound));
            }
        });
        cell.fixture.world.attach(volume(1), own);
        run(&mut cell, 200, |cell| gone(cell, 1, later));
        assert_eq!(detaches(&cell), [own], "{kind:?}");
        let left = cell
            .volume(1)
            .latest_entry(first)
            .map(|(_, entry)| entry.kind);
        assert_eq!(left, Some(kind), "{kind:?}");
        cell.clean();
    }
}

#[test]
fn a_detach_step_asks_none_where_a_live_host_took_the_instance_behind_the_survey() {
    for kind in [EventKind::Ended, EventKind::Gone] {
        for taken in [true, false] {
            let row = format!("{kind:?}, taken {taken}");
            let mut cell = Cell::new(6, 1);
            cell.fixture.waiting = true;
            cell.run_until(40, |cell| cell.shard(1).standby.is_some());
            let record = cell.shard(1);
            let named = [Some(record.owner), record.standby];
            let mut free = (1..=6)
                .map(host)
                .filter(|&held| !named.contains(&Some(held)));
            let (reclaimed, taker) = (free.next().unwrap(), free.next().unwrap());
            let bound = instance(taker.get());
            plant_volume(&cell, 1, |held| {
                held.push(EventKind::Attach, reclaimed, ERA).unwrap();
                let entry = held.events.last_mut().unwrap();
                (entry.kind, entry.instance) = (kind, Some(bound));
            });
            cell.fixture.world.attach(volume(1), bound);
            let survey = cell.survey();
            let detach = Step::Detach {
                shard: record.shard,
                host: reclaimed,
            };
            assert!(survey.plan().steps.contains(&detach), "{row}");
            if taken {
                plant_volume(&cell, 1, |held| {
                    held.push(EventKind::Attach, taker, ERA).unwrap();
                });
                assert!(cell.volume(1).bound_by_lookup(taker), "{row}");
            }
            let outcomes = cell.actuate(&survey);
            let line = outcomes.iter().find(|outcome| outcome.step == detach);
            let (verdict, asked) = match taken {
                true => (Verdict::Wait(Reason::Moved), vec![]),
                false => (Verdict::Advance, vec![bound]),
            };
            assert_eq!(line.map(|outcome| outcome.verdict), Some(verdict), "{row}");
            assert_eq!(detaches(&cell), asked, "{row}");
            cell.clean();
        }
    }
}

fn recording(of: Host) -> impl Fn(&Step) -> bool {
    move |step| matches!(*step, Step::RecordAttach { host, .. } if host == of)
}

/// The verdicts of `of`'s `RecordAttach` steps in `seen`, each with its tick's time.
fn records_of(seen: &[(u64, Outcome)], of: Host) -> Vec<(u64, Verdict)> {
    let recording = recording(of);
    let records = seen.iter().filter(|(_, outcome)| recording(&outcome.step));
    records
        .map(|(at, outcome)| (*at, outcome.verdict))
        .collect()
}

/// Leaves the shard's owner and `only` as the zone's active hosts.
fn drain_others(cell: &mut Cell, only: Host) {
    let owner = cell.shard(1).owner;
    for number in 1..=cell.fixture.hosts {
        if ![only, owner].contains(&host(number)) {
            cell.drain(host(number));
        }
    }
}

/// A cell whose first candidate's entry was ended as stuck and reads gone, with that host.
fn gone_candidate() -> (Cell, Host) {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    let refused = vec![AttachFault::Refuse; 4];
    cell.fixture.world.faults.attach.extend(refused);
    cell.run_until(80, |cell| hosts_of(&cell.volume(1)).len() > 1);
    let late = hosts_of(&cell.volume(1))[1];
    run(&mut cell, 400, |cell| gone(cell, 1, late));
    (cell, late)
}

#[test]
fn a_host_detached_again_after_gone_records_no_new_attach_before_that_detach_settles() {
    let faults = [
        None,
        Some(DetachFault::Unknown { detached: true }),
        Some(DetachFault::Lingers),
    ];
    for (fault, exact) in faults.into_iter().zip([false, true, false]) {
        let (mut cell, late) = gone_candidate();
        let shown = instance(late.get()).as_str().to_owned();
        cell.fixture.world.faults.detach.extend(fault);
        cell.fixture.world.attach(volume(1), instance(late.get()));
        let seen = run(&mut cell, 200, |cell| !cell.listed(1).contains(&shown));
        let detached = reclaims_of(&seen, late).last().unwrap().0;
        let config = cell.bounds.config();
        let settled = detached + 2 * config.tick_us + config.detach_settle_us;
        drain_others(&mut cell, late);
        if let Some(standby) = cell.shard(1).standby {
            cell.lose(standby.get());
        }
        let waits = |verdict: &Verdict| *verdict == Verdict::Wait(Reason::Settling);
        if exact {
            let reserved = |cell: &Cell| cell.now_us >= settled - 20 * S;
            let seen = run(&mut cell, 400, reserved);
            assert!(records_of(&seen, late).iter().any(|(_, held)| waits(held)));
            cell.now_us = settled - 1;
            let survey = cell.survey();
            cell.now_us = settled;
            let early = outcome_of(&cell.actuate(&survey), recording(late));
            assert_eq!(early.verdict, Verdict::Wait(Reason::Settling), "{fault:?}");
            assert!(cell.volume(1).live(late).is_none());
        }
        let seen = run(&mut cell, 400, |cell| cell.volume(1).live(late).is_some());
        let records = records_of(&seen, late);
        let (recorded, last) = records.last().unwrap();
        assert_eq!((*recorded, *last), (settled, Verdict::Advance), "{fault:?}");
        let earlier = &records[..records.len() - 1];
        assert!(earlier.iter().all(|(_, held)| waits(held)), "{records:?}");
        assert_eq!(earlier.is_empty(), exact, "{fault:?} {records:?}");
        cell.clean();
    }
}

#[test]
fn a_new_attach_entry_settles_from_the_first_survey_after_the_detach() {
    let (mut cell, late) = gone_candidate();
    let shown = instance(late.get()).as_str().to_owned();
    cell.fixture.world.attach(volume(1), instance(late.get()));
    let seen = run(&mut cell, 200, |cell| !cell.listed(1).contains(&shown));
    let detached = reclaims_of(&seen, late).last().unwrap().0;
    let (tick_us, settle_us) = {
        let config = cell.bounds.config();
        (config.tick_us, config.detach_settle_us)
    };
    drain_others(&mut cell, late);
    let returned = detached + 3 * tick_us;
    cell.now_us = returned;
    let seen = run(&mut cell, 400, |cell| cell.volume(1).live(late).is_some());
    let records = records_of(&seen, late);
    let recorded = (returned + tick_us + settle_us, Verdict::Advance);
    assert_eq!(*records.last().unwrap(), recorded, "{records:?}");
    cell.clean();
}

/// RECORD-SETTLED at the attach step: the detached host's new entry is recorded by another reconciler while the
/// loop's detach of its instance is settling, as a record write that returned unknown and committed later would
/// leave it. The loop sends the entry's attach request no earlier than `detach_settle_us` after the detach's
/// return, and waits `Settling` before it.
#[test]
fn an_entry_recorded_while_its_instances_detach_settles_takes_no_attach_request_before_it() {
    let (mut cell, late) = gone_candidate();
    let shown = instance(late.get()).as_str().to_owned();
    cell.fixture.world.attach(volume(1), instance(late.get()));
    let seen = run(&mut cell, 200, |cell| !cell.listed(1).contains(&shown));
    let detached = reclaims_of(&seen, late).last().unwrap().0;
    let (tick_us, settle_us) = {
        let config = cell.bounds.config();
        (config.tick_us, config.detach_settle_us)
    };
    drain_others(&mut cell, late);
    let waits = |outcome: &Outcome| {
        recording(late)(&outcome.step) && outcome.verdict == Verdict::Wait(Reason::Settling)
    };
    let seen = cell.run_until(40, |cell| cell.zone.requests.is_empty());
    assert!(seen.iter().any(waits), "{seen:?}");
    record_entry(&cell, late);
    let calls = cell.attach_calls().len();
    let mut seen = Vec::new();
    let mut requested = None;
    for _ in 0..80 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes);
        if cell.attach_calls().len() > calls {
            requested = Some(at);
            break;
        }
    }
    let settled = detached + tick_us + settle_us;
    assert_eq!(requested, Some(settled), "{seen:?}");
    let settling = seen.iter().any(|outcome| {
        matches!(outcome.step, Step::Attach { host, .. } if host == late)
            && outcome.verdict == Verdict::Wait(Reason::Settling)
    });
    assert!(settling, "{seen:?}");
}

#[test]
fn a_new_loop_records_a_gone_hosts_next_entry_a_settle_time_after_its_first_survey() {
    for relisted in [false, true] {
        let (mut cell, late) = gone_candidate();
        let released = cell.now_us - cell.bounds.config().tick_us;
        let mut started = None;
        if relisted {
            let shown = instance(late.get()).as_str().to_owned();
            cell.fixture.world.attach(volume(1), instance(late.get()));
            run(&mut cell, 200, |cell| !cell.listed(1).contains(&shown));
            cell.restart();
            started = Some(cell.now_us);
        }
        drain_others(&mut cell, late);
        let seen = run(&mut cell, 400, |cell| cell.volume(1).live(late).is_some());
        let records = records_of(&seen, late);
        let config = cell.bounds.config();
        let found = started.unwrap_or(released + config.tick_us);
        let settled = found + 2 * config.tick_us + config.detach_settle_us;
        assert_eq!(records.last().unwrap().0, settled, "{records:?}");
        cell.clean();
    }
}

#[test]
fn a_detached_host_whose_gone_entry_a_full_record_shed_still_waits_for_the_detach_to_settle() {
    use crate::failover::records::{ERA, MAX_EVENTS};
    let mut cell = Cell::new(6, 1);
    let hold = |cell: &mut Cell, on: bool| {
        let mut held = cell.fixture.listing.clone().unwrap();
        held.version += 1;
        held.zone_hold = on;
        cell.fixture.listing = Some(held);
    };
    let any = |step: &Step| matches!(step, Step::RecordAttach { .. });
    let first = cell.planned(any);
    let detached = first.plan().steps.iter().find_map(|step| match *step {
        Step::RecordAttach { host, .. } => Some(host),
        _ => None,
    });
    let detached = detached.unwrap();
    hold(&mut cell, true);
    let span = {
        let config = cell.bounds.config();
        config.tick_us + config.detach_settle_us
    };
    while cell.now_us <= first.status().started_us + span {
        cell.tick();
    }
    let fillers = 40..40 + MAX_EVENTS as u64 - 2;
    plant_volume(&cell, 1, |held| {
        for n in std::iter::once(detached.get()).chain(fillers.clone()) {
            let seq = held.push(EventKind::Attach, host(n), ERA).unwrap();
            let event = held.events.iter_mut().find(|event| event.seq == seq);
            let event = event.unwrap();
            (event.kind, event.instance) = (EventKind::Gone, Some(instance(n)));
        }
    });
    assert_eq!(cell.volume(1).events.len(), MAX_EVENTS);
    let shown = instance(detached.get()).as_str().to_owned();
    cell.fixture
        .world
        .attach(volume(1), instance(detached.get()));
    let seen = run(&mut cell, 20, |cell| !cell.listed(1).contains(&shown));
    let requested = *reclaims_of(&seen, detached).last().unwrap();
    assert_eq!(requested.1, Reclaim::DetachRequested);
    let settled = requested.0 + cell.bounds.config().tick_us + span;
    let gate = StandbyGate::qualified();
    let mut peer = Reconciler::new(reconciler_client(cell.store()));
    let peers: Vec<crate::failover::attachments::Peer> = (1..=cell.fixture.hosts)
        .map(|n| crate::failover::attachments::Peer {
            host: host(n),
            instance: instance(n),
        })
        .collect();
    let owner = cell.shard(1).owner;
    let other = (1..=6)
        .map(host)
        .find(|&other| ![owner, detached].contains(&other));
    let other = other.unwrap();
    let listed = cell.listed(1);
    let binding = RecordBinding {
        instance: instance(other.get()),
        unbound: &peers,
        listing: Some(&listed),
        stated: &[],
    };
    let bounds = *cell.bounds.bounds();
    peer.record_standby(&gate, shard(1), volume(1), other, ERA, &bounds, &binding)
        .unwrap();
    assert!(cell.volume(1).latest(detached).is_none());
    assert_eq!(cell.volume(1).events.len(), MAX_EVENTS);
    hold(&mut cell, false);
    let seen = run(&mut cell, 400, |cell| {
        cell.volume(1).live(detached).is_some()
    });
    let records = records_of(&seen, detached);
    let waits = |(_, held): &(u64, Verdict)| *held == Verdict::Wait(Reason::Settling);
    assert!(records.iter().any(waits), "{records:?}");
    assert_eq!(*records.last().unwrap(), (settled, Verdict::Advance));
    cell.clean();
}

#[test]
fn a_new_loop_waits_a_settle_time_where_the_record_cannot_exclude_an_earlier_detach() {
    use crate::failover::records::ERA;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum History {
        Compacted,
        BindsCandidate,
        BindsOther,
    }
    for history in [
        History::Compacted,
        History::BindsCandidate,
        History::BindsOther,
    ] {
        let mut cell = Cell::new(6, 1);
        let any = |step: &Step| matches!(step, Step::RecordAttach { .. });
        let first = cell.planned(any);
        let candidate = first
            .plan()
            .steps
            .iter()
            .find_map(|step| match *step {
                Step::RecordAttach { host, .. } => Some(host),
                _ => None,
            })
            .unwrap();
        let found = cell.now_us;
        plant_volume(&cell, 1, |held| {
            for n in [40, 41] {
                let seq = held.push(EventKind::Attach, host(n), ERA).unwrap();
                let event = held.events.iter_mut().find(|event| event.seq == seq);
                let bound = match (history, n) {
                    (History::BindsCandidate, 40) => instance(candidate.get()),
                    _ => instance(n),
                };
                let event = event.unwrap();
                (event.kind, event.instance) = (EventKind::Gone, Some(bound));
            }
            if history == History::Compacted {
                held.events.remove(1);
            }
        });
        assert_eq!(cell.volume(1).uncompacted(), history != History::Compacted);
        let seen = run(&mut cell, 400, |cell| {
            cell.volume(1).live(candidate).is_some()
        });
        let records = records_of(&seen, candidate);
        let waited = records
            .iter()
            .any(|(_, held)| *held == Verdict::Wait(Reason::Settling));
        assert_eq!(waited, history != History::BindsOther, "{history:?}");
        let config = cell.bounds.config();
        let settled = found + 2 * config.tick_us + config.detach_settle_us;
        let recorded = records.last().unwrap().0;
        match history {
            History::BindsOther => assert!(recorded < settled, "{records:?}"),
            _ => assert_eq!(recorded, settled, "{history:?} {records:?}"),
        }
        cell.clean();
    }
}

#[test]
fn a_release_needs_two_settled_clean_listings_and_a_new_loop_starts_the_clock_again() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let seen = run(&mut cell, 200, |cell| !detaches(cell).is_empty());
    let settle = cell.bounds.config().detach_settle_us;
    let detached = reclaims_of(&seen, lost).last().unwrap().0;
    let mut seen = Vec::new();
    for _ in 0..15 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
    }
    assert!(kinds(&reclaims_of(&seen, lost)).is_empty());
    let restarted = cell.now_us;
    assert!(restarted - detached < 2 * settle);
    cell.restart();
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, lost));
    let released = reclaims_of(&seen, lost).last().unwrap().0;
    assert!(released - restarted >= 2 * settle, "{released} {restarted}");

    let gate = StandbyGate::qualified();
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    run(&mut cell, 200, |cell| !detaches(cell).is_empty());
    cell.run_until(10, |_| true);
    let before = cell.volume(1);
    let listed = cell.listed(1);
    let one = [Listing {
        at: cell.now_us,
        instances: &listed,
    }];
    let mut planted = Reconciler::new(reconciler_client(cell.store()));
    let witness = planted
        .detachable(ZONE, &cell.shard(1), volume(1), lost, &[], &[])
        .unwrap();
    let timing = crate::failover::reconcile::Settle {
        requested: 0,
        settle,
    };
    let early = planted.release_attach(
        &gate,
        &cell.shard(1),
        cell.shard(1).standby,
        &witness,
        &one,
        timing,
        &[],
        &[],
        || Err(crate::failover::attachments::Unlisted),
    );
    assert_eq!(
        early,
        Err(crate::failover::reconcile::ReconcileError::Conflict)
    );
    assert_eq!(cell.volume(1), before);
    let two = [
        one[0],
        Listing {
            at: cell.now_us + settle,
            instances: &listed,
        },
    ];
    planted
        .release_attach(
            &gate,
            &cell.shard(1),
            cell.shard(1).standby,
            &witness,
            &two,
            timing,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert!(gone(&cell, 1, lost));
}

#[test]
fn a_full_volume_ends_the_third_hosts_attach_before_it_records_the_candidate() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let (first, standby) = (cell.shard(1).owner, cell.shard(1).standby.unwrap());
    let third = attach_third(&mut cell);
    assert_eq!(first, host(2));
    assert!(cell.volume(1).enrolled(third).is_some());
    cell.lose(standby.get());
    let seen = run(&mut cell, 100, |cell| {
        cell.shard(1).standby.is_some_and(|named| named != standby)
    });
    let candidate = cell.shard(1).standby.unwrap();
    assert_ne!(candidate, third);
    let ended = reclaims_of(&seen, third);
    assert_eq!(kinds(&ended)[0], Reclaim::Ended);
    let recorded = (seen.iter()).find(|(_, outcome)| {
        matches!(outcome.step, Step::RecordAttach { host, .. } if host == candidate)
            && outcome.verdict == Verdict::Advance
    });
    assert!(ended[0].0 < recorded.unwrap().0);
    assert_eq!(
        hosts_of(&cell.volume(1)),
        [first, standby, third, candidate]
    );
    cell.clean();
}

#[test]
fn a_capacity_end_beside_an_owner_that_does_not_serve_ends_a_paired_attach() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    let third = attach_third(&mut cell);
    assert!(cell.volume(1).enrolled(third).is_some());
    (cell.drops, cell.fixture.owners_serve) = (false, false);
    cell.lose(standby.get());
    let ended = |cell: &Cell| cell.volume(1).ended(third);
    let seen = run(&mut cell, 100, ended);
    assert!(ended(&cell), "no capacity end");
    let end = Step::End {
        shard: shard(1),
        host: third,
        fenced: false,
    };
    let ends = seen.iter().filter(|(_, outcome)| outcome.step == end);
    let verdicts: Vec<Verdict> = ends.map(|(_, outcome)| outcome.verdict).collect();
    assert_eq!(verdicts, [Verdict::Advance]);
    assert!(cell.volume(1).records_pair_of(third), "the pair stays");
    cell.clean();
}

#[test]
fn the_owner_and_the_named_standby_keep_their_attaches_and_a_deposed_owner_ranks_first() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let (held, standby) = (cell.shard(1).owner, cell.shard(1).standby.unwrap());
    cell.lose(held.get());
    cell.lose(standby.get());
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        let record = cell.shard(1);
        let enrolled = |named: Host| cell.volume(1).enrolled(named).is_some();
        let fenced = record
            .standby
            .is_some_and(|named| named != standby && enrolled(named));
        for outcome in &outcomes {
            if let Step::End { host, .. } = outcome.step {
                assert!(host != record.owner || fenced, "{outcome:?}");
            }
        }
    }
    cell.clean();

    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let (deposed, successor) = (cell.shard(1).owner, cell.shard(1).standby.unwrap());
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client
        .take_over(&read, Target::of(read.value()), successor)
        .unwrap();
    let entries = hosts_of(&cell.volume(1));
    let calls = cell.fixture.world.events().len();
    let served = super::deposed::serving(&cell.shard(1));
    super::moves::round(&mut cell, successor, &[served]);
    let seen = run(&mut cell, 40, |cell| cell.shard(1).standby.is_some());
    assert_eq!(cell.shard(1).standby, Some(deposed));
    assert_eq!(hosts_of(&cell.volume(1)), entries);
    assert!(reclaims_of(&seen, deposed).is_empty());
    let attached = cell.fixture.world.events()[calls..]
        .iter()
        .any(|event| matches!(event, Event::Attach(..) | Event::Detach(..)));
    assert!(!attached);
    cell.clean();
}

#[test]
fn a_designation_that_races_the_end_write_replans_and_enrolls_another_host() {
    let mut cell = Cell::new(6, 1);
    cell.fixture.waiting = true;
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    let before = cell.snapshot();
    let third = attach_third(&mut cell);
    let mut draining = cell.fixture.listing.clone().unwrap();
    draining.version += 1;
    let at = draining.hosts.iter().position(|entry| entry.host == third);
    draining.hosts[at.unwrap()].state =
        crate::failover::zone_loop::directory::DirectoryState::Draining;
    cell.fixture.listing = Some(draining);
    let store = cell.store().clone();
    *cell.after.borrow_mut() = Some((
        Key::Volume(volume(1)),
        Box::new(move || {
            let mut client = owner(&store);
            let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
            client
                .designate(&read, Target::of(read.value()), third)
                .unwrap();
        }),
    ));
    let seen = run(&mut cell, 60, |cell| {
        cell.shard(1).standby.is_some_and(|named| named != third)
    });
    assert_eq!(cell.shard(1).standby, Some(standby));
    let refused = Some(Reclaim::RefusedStandby);
    let named = (seen.iter()).find(|(_, outcome)| outcome.reclaim == refused);
    assert_eq!(named.unwrap().1.verdict, Verdict::Wait(Reason::Moved));
    assert!(cell.volume(1).ended(third));
    assert!(keeps_volume(&cell, &before));
    cell.clean();
}

fn replace(cell: &mut Cell) {
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let replaced = |cell: &Cell| {
        cell.shard(1).standby.is_some_and(|named| named != lost) && cell.volume(1).ended(lost)
    };
    cell.run_until(200, replaced);
}

#[test]
fn a_volume_outlives_four_standby_replacements_and_a_takeover_at_its_generation() {
    let mut cell = Cell::new(16, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let before = cell.snapshot();
    for _ in 0..4 {
        replace(&mut cell);
    }
    let live = cell.shard(1).standby.unwrap();
    let attaches = hosts_of(&cell.volume(1)).len();
    assert!(
        attaches >= 6,
        "{attaches} attach entries in the volume's life"
    );
    let deposed = cell.shard(1).owner;
    cell.lose(deposed.get());
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client
        .take_over(&read, Target::of(read.value()), live)
        .unwrap();
    let entries = hosts_of(&cell.volume(1)).len();
    cell.run_until(100, |cell| {
        cell.shard(1).standby.is_some() && cell.volume(1).ended(deposed)
    });
    let after = cell.shard(1);
    assert_eq!(after.owner, live);
    let successor = after.standby.unwrap();
    assert_ne!(successor, deposed);
    let held = cell.volume(1);
    let (seq, _) = held.latest(successor).unwrap();
    let at = held.events.iter().position(|event| event.seq == seq);
    assert!(at.unwrap() >= entries, "{:?}", held.events);
    let was = before.shards[0].0;
    assert_eq!(
        (after.generation, after.active),
        (was.generation, was.active)
    );
    assert_eq!(
        cell.volume(1).state,
        crate::failover::records::VolumeState::Fresh
    );
    assert!(keeps_volume(&cell, &before));
    cell.clean();

    let mut cell = Cell::new(16, 1);
    cell.ends = false;
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let first = cell.shard(1).standby.unwrap();
    cell.lose(first.get());
    cell.run_until(60, |cell| {
        cell.shard(1).standby.is_some_and(|named| named != first)
    });
    let second = cell.shard(1).standby.unwrap();
    cell.lose(second.get());
    let mut closed = false;
    for _ in 0..60 {
        let (survey, _) = cell.tick();
        closed |= survey.plan().shards.iter().any(|plan| {
            (plan.state, plan.blocker) == (ShardState::Closed, Some(Blocker::AttachClosed))
        });
    }
    assert!(closed);
    assert_eq!(hosts_of(&cell.volume(1)).len(), 3);
}

fn settled(cell: &Cell, lost: Host) -> bool {
    gone(cell, 1, lost) && cell.shard(1).standby.is_some_and(|named| named != lost)
}

fn reclaim_converged(cell: &Cell, lost: Host, commits: usize) -> Result<(), String> {
    let held = cell.volume(1);
    let entries = held
        .events
        .iter()
        .filter(|event| event.host == lost)
        .count();
    if entries != 1 || !gone(cell, 1, lost) {
        return Err(format!("entries of {lost:?}: {:?}", held.events));
    }
    let named = cell.shard(1).standby.ok_or("no standby")?;
    let attached = cell.listed(1);
    let ours = attached
        .iter()
        .filter(|id| *id == instance(named.get()).as_str())
        .count();
    if ours != 1
        || attached
            .iter()
            .any(|id| id == instance(lost.get()).as_str())
    {
        return Err(format!("listing {attached:?}"));
    }
    let key = Key::Shard(shard(1));
    let shard_commits = changed_commits(cell.store(), key);
    if shard_commits != commits + 1 {
        return Err(format!("{shard_commits} shard record commits"));
    }
    if !cell.breaks.is_empty() || !cell.fixture.world.breaks.is_empty() {
        return Err(format!("{:?} {:?}", cell.breaks, cell.fixture.world.breaks));
    }
    let early = cell.fixture.early.borrow();
    if !early.is_empty() {
        return Err(format!("{early:?}"));
    }
    Ok(())
}

#[test]
fn a_crash_at_every_reclaim_effect_with_a_second_loop_releases_the_entry_once() {
    let mut config = config_of(8);
    config.detach_settle_us = 140 * S;
    let bounds = config.validate().unwrap();
    let prepared = |bounds: &crate::failover::zone_loop::config::ZoneBounds| {
        let mut cell = Cell::with(4, 1, true, bounds.clone());
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let lost = cell.shard(1).standby.unwrap();
        let commits = changed_commits(cell.store(), Key::Shard(shard(1)));
        cell.lose(lost.get());
        cell.faults.borrow_mut().sites.clear();
        (cell, lost, commits)
    };
    let (mut baseline, lost, commits) = prepared(&bounds);
    baseline.run_until(200, |cell| settled(cell, lost));
    reclaim_converged(&baseline, lost, commits).unwrap();
    let effects = baseline.faults.borrow().effects();
    assert!(effects >= 6, "{effects} effects");
    let arms = [
        crate::storage::store::sim::Arm::Pass,
        crate::storage::store::sim::Arm::Timeout { commit: true },
        crate::storage::store::sim::Arm::Timeout { commit: false },
    ];
    let mut failures = Vec::new();
    for at in 0..effects {
        for arm in arms {
            let (mut cell, lost, commits) = prepared(&bounds);
            cell.faults.borrow_mut().at = Some((at, arm));
            let quiet = Faults::default();
            let (hook, after) = (Hook::default(), After::default());
            let mut second = Cell::open(&cell.fixture, &quiet, &hook, &after, &cell.bounds);
            let gate = StandbyGate::qualified();
            let mut ticks = 0;
            while ticks < 300 && !(cell.restarts > 0 && settled(&cell, lost)) {
                cell.tick();
                if cell.restarts == 0 {
                    ticks += 1;
                    continue;
                }
                let directory = Ok(cell.fixture.directory());
                let now_us = cell.now_us - 5 * S;
                let theirs = second.survey(directory, &mut cell.fixture.world, now_us);
                let world = &mut cell.fixture.world;
                second.actuate(&gate, &theirs, now_us, world).unwrap();
                ticks += 1;
            }
            for _ in 0..4 {
                cell.tick();
            }
            let mut result = reclaim_converged(&cell, lost, commits);
            if result.is_ok() && cell.restarts != 1 {
                result = Err(format!("{} restarts", cell.restarts));
            }
            if let Err(why) = result {
                failures.push(format!("effect {at} under {arm:?}: {why}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_detach_that_lists_late_is_requested_again_after_the_settle_time_and_released_after_it() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.fixture.world.faults.detach.extend([
        DetachFault::Lingers,
        DetachFault::Unknown { detached: false },
        DetachFault::Unknown { detached: true },
    ]);
    cell.lose(lost.get());
    let seen = run(&mut cell, 300, |cell| gone(cell, 1, lost));
    let reclaims = reclaims_of(&seen, lost);
    let expected = [
        Reclaim::Ended,
        Reclaim::DetachRequested,
        Reclaim::DetachUnknown,
        Reclaim::DetachUnknown,
        Reclaim::Gone,
    ];
    assert_eq!(kinds(&reclaims), expected);
    let settle = cell.bounds.config().detach_settle_us;
    assert!(reclaims[2].0 - reclaims[1].0 >= settle, "{reclaims:?}");
    assert!(reclaims[3].0 - reclaims[2].0 >= settle, "{reclaims:?}");
    assert!(reclaims[4].0 - reclaims[3].0 >= 2 * settle, "{reclaims:?}");
    assert_eq!(detaches(&cell).len(), 3);
    cell.clean();
}

#[test]
fn a_repeat_detach_follows_the_return_of_the_last_request_by_the_settle_time() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.fixture.world.faults.detach.extend([
        DetachFault::Lingers,
        DetachFault::Unknown { detached: false },
        DetachFault::Unknown { detached: true },
    ]);
    cell.lose(lost.get());
    cell.call_us = S;
    let seen = run(&mut cell, 300, |cell| gone(cell, 1, lost));
    let reclaims = reclaims_of(&seen, lost);
    let expected = [
        Reclaim::Ended,
        Reclaim::DetachRequested,
        Reclaim::DetachUnknown,
        Reclaim::DetachUnknown,
        Reclaim::Gone,
    ];
    assert_eq!(kinds(&reclaims), expected);
    let settle = cell.bounds.config().detach_settle_us;
    assert!(reclaims[2].0 - reclaims[1].0 > settle, "{reclaims:?}");
    assert!(reclaims[3].0 - reclaims[2].0 > settle, "{reclaims:?}");
    cell.clean();
}

#[test]
fn a_release_s_second_listing_follows_the_survey_behind_its_first_listing_by_the_settle_time() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let config = cell.bounds.config();
    let (settle, tick) = (config.detach_settle_us, config.tick_us);
    cell.lag_us = tick / 2;
    let mut seen = Vec::new();
    let mut dated = None;
    for _ in 0..200 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        if dated.is_none() && !cell.zone.clean.is_empty() {
            cell.now_us += 2 * tick;
            dated = Some((at, cell.now_us));
        }
        if gone(&cell, 1, lost) {
            break;
        }
    }
    let reclaims = reclaims_of(&seen, lost);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims), expected);
    let (detached, released) = (reclaims[1].0, reclaims[2].0);
    let (first, next) = dated.unwrap();
    assert_eq!(first, detached + tick + settle, "{reclaims:?}");
    assert_eq!(next, first + 3 * tick);
    assert_eq!(released, next + settle, "{reclaims:?}");
    cell.clean();
}

#[test]
fn a_detach_planned_from_a_listing_that_cleared_before_the_step_makes_no_request() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let mut planned = None;
    for _ in 0..200 {
        let survey = cell.survey();
        let detaching = (survey.plan().steps.iter())
            .any(|step| matches!(step, Step::Detach { host, .. } if *host == lost));
        if detaching {
            cell.fixture.world.detach(volume(1), instance(lost.get()));
            planned = Some(cell.actuate(&survey));
            break;
        }
        cell.actuate(&survey);
        cell.enroll_listed();
        cell.drop_ended_pairs();
        cell.now_us += 10 * S;
    }
    let outcomes = planned.unwrap();
    let detach = outcomes
        .iter()
        .find(|o| matches!(o.step, Step::Detach { .. }));
    assert_eq!(
        detach.map(|o| (o.verdict, o.reclaim)),
        Some((Verdict::Advance, None))
    );
    assert!(detaches(&cell).is_empty());
}

#[test]
fn an_attach_whose_requests_never_land_is_ended_after_the_stuck_bound_and_its_slot_moves() {
    for fault in [
        AttachFault::Unknown { attached: false },
        AttachFault::Unlanded,
    ] {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let stuck_us = config.attach_stuck_us;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        cell.fixture.world.faults.attach.extend([fault; 64]);
        let mut requests = Vec::new();
        let mut ended = None;
        for _ in 0..200 {
            let at = cell.now_us;
            let (_, outcomes) = cell.tick();
            for outcome in &outcomes {
                if outcome.reply.is_some() && ended.is_none() {
                    requests.push(at);
                }
                if outcome.reclaim == Some(Reclaim::Ended) {
                    ended.get_or_insert(at);
                }
            }
            if ended.is_some() {
                cell.fixture.world.faults.attach.clear();
                if cell.shard(1).standby.is_some() {
                    break;
                }
            }
        }
        let ended = ended.unwrap_or_else(|| panic!("{fault:?}: no end"));
        let (first, last) = (requests[0], *requests.last().unwrap());
        assert!(last - first < stuck_us, "{fault:?}: {requests:?}");
        assert_eq!(ended - last, stuck_us, "{fault:?}: {ended} {requests:?}");
        let candidate = hosts_of(&cell.volume(1))[1];
        assert!(cell.volume(1).ended(candidate));
        let standby = cell.shard(1).standby.unwrap();
        assert_ne!(standby, candidate);
        cell.clean();
    }
}

#[test]
fn a_listed_unenrolled_attach_is_ended_after_the_stuck_bound_from_a_new_loops_first_survey() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(stuck.get());
    let listed = instance(stuck.get()).as_str().to_owned();
    cell.run_until(10, |cell| cell.listed(1).contains(&listed));
    cell.restart();
    let (restarted, calls) = (cell.now_us, cell.attach_calls().len());
    let seen = run(&mut cell, 100, |cell| cell.volume(1).ended(stuck));
    let ended = reclaims_of(&seen, stuck);
    assert_eq!(kinds(&ended)[0], Reclaim::Ended);
    assert_eq!(ended[0].0 - restarted, stuck_us, "{ended:?}");
    let again = cell.attach_calls()[calls..].to_vec();
    assert!(!again.iter().any(|(_, id)| *id == instance(stuck.get())));
    cell.run_until(60, |cell| cell.shard(1).standby.is_some());
    assert_ne!(cell.shard(1).standby, Some(stuck));
    cell.clean();
}

/// A survey that reads no volume listing cannot tell whether a listed, unenrolled entry is still attached, so it
/// keeps the entry's sighting: a new loop ends the entry `attach_stuck_us` after its first survey, which showed the
/// instance, though a survey between them read no listing.
#[test]
fn a_survey_without_a_volume_listing_keeps_the_sighting_of_a_listed_unenrolled_entry() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(stuck.get());
    let listed = instance(stuck.get()).as_str().to_owned();
    cell.run_until(10, |cell| cell.listed(1).contains(&listed));
    cell.restart();
    let restarted = cell.now_us;
    let mut seen = run(&mut cell, 10, |cell| cell.now_us - restarted == 40 * S);
    let entry = (volume(1), cell.volume(1).live(stuck).unwrap());
    assert!(cell.zone.sighted.contains_key(&entry));
    cell.fixture.world.faults.volumes = true;
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    cell.fixture.world.faults.volumes = false;
    let view = survey.observation().zone.as_ref().unwrap();
    assert!(view.listing(volume(1)).is_none());
    assert!(view.shards[0].records.as_ref().is_ok_and(Option::is_some));
    seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
    seen.extend(run(&mut cell, 100, |cell| cell.volume(1).ended(stuck)));
    let ended = reclaims_of(&seen, stuck);
    assert_eq!(kinds(&ended)[0], Reclaim::Ended);
    assert_eq!(ended[0].0 - restarted, stuck_us, "{ended:?}");
    cell.clean();
}

/// A census slot left at an earlier target than the record's is no slot the plan requests an attach on: the shard's
/// start goes back to `choose` with the slot host as its one candidate, and a refusal there plans no attach. So a
/// survey that finds the slot on the entry's host at that earlier target keeps the entry's sighting though its
/// readable listing omits the instance. A new loop's first survey shows the unenrolled instance of a slot host that
/// is no named standby, an owner bump moves the record's target past the slot's, the instance leaves the listing
/// and every host is refused for recovery headroom: the entry is ended `attach_stuck_us` after that first survey
/// with no attach request between them.
#[test]
fn a_slot_host_at_an_earlier_target_keeps_its_sighting_while_its_listing_omits_the_instance() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(stuck.get());
    let listed = instance(stuck.get()).as_str().to_owned();
    cell.run_until(10, |cell| cell.listed(1).contains(&listed));
    cell.restart();
    let restarted = cell.now_us;
    let mut seen = run(&mut cell, 10, |cell| cell.now_us - restarted == 40 * S);
    let entry = (volume(1), cell.volume(1).live(stuck).unwrap());
    assert!(cell.zone.sighted.contains_key(&entry));

    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    let bumped = cell.shard(1);
    assert_eq!(bumped.standby, None);
    let slot = census_of(cell.store()).unwrap().slot(shard(1)).unwrap();
    assert_eq!(slot.host, stuck);
    assert_ne!(slot.target, Target::of(&bumped));
    cell.fixture.world.detach(volume(1), instance(stuck.get()));
    cell.fixture.headroom.recovery = Gauge::known(2, 2);
    let calls = cell.attach_calls().len();

    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    for _ in 0..100 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        assert!(
            view.listing(volume(1))
                .is_some_and(|ids| !ids.contains(&listed))
        );
        let held = survey.plan().shards[0];
        assert_eq!((held.state, held.blocker), refused, "{at}");
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        if cell.volume(1).ended(stuck) {
            break;
        }
    }
    let ended = reclaims_of(&seen, stuck);
    assert_eq!(kinds(&ended).first(), Some(&Reclaim::Ended), "{seen:?}");
    assert_eq!(ended[0].0 - restarted, stuck_us, "{ended:?}");
    assert_eq!(cell.attach_calls().len(), calls);
    assert!(!cell.zone.requests.contains_key(&entry));
    cell.clean();
}

/// Replaces the instance that the live entry of `host` binds in shard 1's volume record with `to`. `None` gives
/// the entry of a retained format-2 record, which binds no instance.
pub(super) fn rebind(cell: &Cell, host: Host, to: Option<InstanceId>) {
    plant_volume(cell, 1, |held| {
        let attach = held.live(host).unwrap();
        let event = held.events.iter_mut().find(|event| event.seq == attach);
        event.unwrap().instance = to;
    });
}

/// Takes the instance out of the live entry of shard 1's owner, so the volume record fails BIND-AT-ATTACH as a
/// whole (`bindings_hold`) while every other entry binds its instance: the attach step then refuses every attach
/// request for the volume.
fn unbind_owner(cell: &Cell) {
    let owner = cell.shard(1).owner;
    rebind(cell, owner, None);
}

/// The scene of a slot host outside the record's roles whose entry can take no attach request. The loop records
/// the candidate's attach on its census slot, `change` alters the volume record, and the census loses its
/// entry for one survey, which starts the entry's sighting and reserves the candidate's slot again at the record's
/// target. From then on the plan plans the entry's attach on every tick and the step alarms `Binding` with no
/// request. Returns the cell behind that survey, the candidate, its entry and the survey's time.
fn unrequestable_slot_host(change: impl FnOnce(&Cell, Host)) -> (Cell, Host, (VolumeId, u32), u64) {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let candidate = hosts_of(&cell.volume(1))[1];
    assert_eq!(cell.shard(1).standby, None);
    assert!(cell.attach_calls().is_empty());
    change(&cell, candidate);
    let entry = (volume(1), cell.volume(1).live(candidate).unwrap());
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
    let sighted_us = cell.now_us;
    cell.tick();
    assert!(cell.zone.sighted.contains_key(&entry));
    let slot = census_of(cell.store()).unwrap().slot(shard(1)).unwrap();
    assert_eq!(
        (slot.host, slot.target),
        (candidate, Target::of(&cell.shard(1)))
    );
    (cell, candidate, entry, sighted_us)
}

/// A slot host's live entry that binds no instance, which a retained format-2 record can hold, keeps its sighting
/// judged on its own slot at the record's target: no listing shows or omits an instance the entry does not name,
/// the attach step refuses the entry and stamps no request, and `ZoneLoop::stuck` returns the entry
/// `attach_stuck_us` after its sighting. Until then the entry's signal is the attach step's `Binding` alarm on
/// every tick; the last survey here runs no step, so the entry is still live behind it.
#[test]
fn a_slot_host_whose_entry_binds_no_instance_keeps_its_sighting_judged() {
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let mut alarms = 0;
    while cell.now_us - sighted_us < stuck_us {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        assert!(view.listing(volume(1)).is_some());
        let stuck = cell.zone.stuck(survey.observation(), at);
        assert!(!stuck.contains(&entry), "{at}");
        let alarm = Verdict::Alarm(Reason::Binding);
        alarms += usize::from(outcomes.iter().any(|outcome| outcome.verdict == alarm));
    }
    assert!(alarms > 0);
    let survey = cell.survey();
    let stuck = cell.zone.stuck(survey.observation(), cell.now_us);
    assert!(stuck.contains(&entry), "{stuck:?}");
    assert!(cell.attach_calls().is_empty());
    assert!(!cell.zone.requests.contains_key(&entry));
    assert!(cell.volume(1).live(candidate).is_some());
}

/// A slot host's live entry that binds another instance than the directory lists for its host takes no attach
/// request, so a readable listing that omits the entry's instance does not end its sighting: the entry is ended
/// `attach_stuck_us` after the survey that sighted it, with no attach request between them.
#[test]
fn a_slot_host_whose_entry_binds_another_instance_is_ended_attach_stuck_us_after_its_first_sighting()
 {
    let other = |cell: &Cell, candidate: Host| rebind(cell, candidate, Some(instance(99)));
    unrequestable_slot_host_is_ended(unrequestable_slot_host(other));
}

/// A slot host whose own entry binds its instance takes no attach request while another live entry of the volume
/// record binds none: the attach step requires BIND-AT-ATTACH of the whole record. A readable listing that omits
/// the entry's instance does not end its sighting, and the entry is ended `attach_stuck_us` after the survey that
/// sighted it.
#[test]
fn a_slot_host_of_a_record_whose_other_binding_fails_is_ended_attach_stuck_us_after_its_first_sighting()
 {
    unrequestable_slot_host_is_ended(unrequestable_slot_host(|cell, _| unbind_owner(cell)));
}

/// A slot host of a volume that accepts no census reservation takes no attach request: the plan reads the shard
/// closed ahead of the slot, and the attach step refuses the record. A readable listing that omits the entry's
/// instance does not end its sighting, and the entry is ended `attach_stuck_us` after the survey that sighted it.
/// The volume loses its reservable state behind the reservation, by a lineage the provisioning path never writes.
#[test]
fn a_slot_host_of_a_volume_that_accepts_no_reservation_is_ended_attach_stuck_us_after_its_first_sighting()
 {
    let scene = unrequestable_slot_host(|_, _| ());
    unreservable(&scene.0);
    unrequestable_slot_host_is_ended(scene);
}

/// Gives shard 1's volume record a lineage, so `reconcile::reservable` refuses it.
fn unreservable(cell: &Cell) {
    use crate::failover::reconcile::reservable;
    use crate::failover::records::Lineage;
    plant_volume(cell, 1, |held| held.lineage = Lineage::Snapshot);
    assert!(!reservable(&cell.volume(1)));
}

/// Every refusal of the attach step is a state in which no entry waits for its first attach request. Each case
/// takes a sighted slot host whose record passes `requestable`, makes the record refuse by one [`Unrequestable`],
/// checks that `requestable` reads that refusal, and surveys once under a readable listing that omits the
/// instance. An entry the survey still finds live and unenrolled keeps its sighting, judged, where a waiting
/// entry's sighting ends, as the control with no refusal shows; an entry it no longer finds so has no clock.
/// `behind` matches the type with no wildcard arm, so a refusal added to the type does not compile here until it
/// has a place in the chain, and its place asks for its scene in the second match. A precondition of a request
/// therefore goes into `requestable` and never into the attach step beside it, which the control's last line
/// holds: a step that refused a record the function passes would send no request there.
#[test]
fn every_refusal_of_the_attach_step_is_a_state_in_which_no_entry_waits_for_its_first_request() {
    use crate::failover::zone_loop::actuate::{Unrequestable, requestable};

    fn behind(refusal: Option<Unrequestable>) -> Option<Unrequestable> {
        match refusal {
            None => Some(Unrequestable::Unreservable),
            Some(Unrequestable::Unreservable) => Some(Unrequestable::Unattached),
            Some(Unrequestable::Unattached) => Some(Unrequestable::Rebound),
            Some(Unrequestable::Rebound) => Some(Unrequestable::Enrolled),
            Some(Unrequestable::Enrolled) => Some(Unrequestable::Unbound),
            Some(Unrequestable::Unbound) => Some(Unrequestable::Bindings),
            Some(Unrequestable::Bindings) => None,
        }
    }

    // The control: with no refusal the entry waits, the survey ends its sighting and the tick's attach step
    // sends the request. The last line holds the step to the one function: a refusal written into the step
    // beside `requestable` sends no request on a record the function passes, and fails here.
    let (mut cell, candidate, entry, _) = unrequestable_slot_host(|_, _| ());
    let own = instance(candidate.get());
    assert!(requestable(&cell.volume(1), shard(1), candidate, own, false).is_ok());
    cell.tick();
    assert!(!cell.zone.sighted.contains_key(&entry));
    assert_eq!(cell.attach_calls(), [(volume(1), own)]);

    let mut refusal = behind(None);
    let mut cases = 0;
    while let Some(refused) = refusal {
        let (mut cell, candidate, entry, _) = unrequestable_slot_host(|_, _| ());
        assert!(requestable(&cell.volume(1), shard(1), candidate, own, false).is_ok());
        // Whether the survey still finds the entry live and unenrolled under the refusal.
        let tracked = match refused {
            Unrequestable::Unreservable => {
                unreservable(&cell);
                true
            }
            Unrequestable::Unattached => {
                plant_volume(&cell, 1, |held| {
                    let attach = held.live(candidate).unwrap();
                    let event = held.events.iter_mut().find(|event| event.seq == attach);
                    event.unwrap().kind = EventKind::Ended;
                });
                false
            }
            Unrequestable::Rebound => {
                rebind(&cell, candidate, Some(instance(99)));
                true
            }
            Unrequestable::Enrolled => {
                let bounds = *cell.bounds.bounds();
                plant_volume(&cell, 1, |held| {
                    let pair = Pair {
                        key: held.attach_key(candidate).unwrap(),
                        ..crate::failover::evidence_tests::pair(9, 9, 9)
                    };
                    *held = held.enroll(candidate, pair, &bounds).unwrap().unwrap();
                });
                false
            }
            Unrequestable::Unbound => {
                rebind(&cell, candidate, None);
                true
            }
            Unrequestable::Bindings => {
                unbind_owner(&cell);
                true
            }
        };
        assert_eq!(
            requestable(&cell.volume(1), shard(1), candidate, own, false),
            Err(refused)
        );
        let (survey, _) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        let listed = view.listing(volume(1)).expect("a readable listing");
        assert!(!listed.iter().any(|id| id == own.as_str()));
        let sighting = cell.zone.sighted.get(&entry);
        let judged = sighting.map(|(_, _, unjudged)| !unjudged);
        assert_eq!(judged, tracked.then_some(true), "{refused:?}");
        cases += 1;
        refusal = behind(refusal);
    }
    assert_eq!(cases, 6);
}

/// HOLD-UNDER-NAMED-SHARD at the attach step's last volume read. A slot host holds a recorded, bound, unenrolled
/// entry that waits for its first attach request, and the survey plans its `Attach`. Another shard's name then
/// lands on the volume record, behind the survey: the step reads the record, refuses it as `Unreservable` with
/// `Wait(Moved)` and sends the provider no attach request, and the volume record stays as the name's write left
/// it. With no name on the record, as a shard's first volume has it, and with the shard's own, the same step
/// sends the request for the entry's instance.
#[test]
fn a_recorded_bound_entry_takes_no_attach_request_behind_another_shard_s_name_on_the_volume_record()
{
    use crate::failover::zone_loop::actuate::{Unrequestable, requestable};
    for (named, requests) in [
        (None, true),
        (Some(shard(1)), true),
        (Some(shard(2)), false),
    ] {
        let (mut cell, candidate, _, _) = unrequestable_slot_host(|_, _| ());
        let own = instance(candidate.get());
        let survey = cell.survey();
        let attach = Step::Attach {
            shard: shard(1),
            host: candidate,
            target: Target::of(&cell.shard(1)),
        };
        assert!(survey.plan().steps.contains(&attach), "naming {named:?}");
        plant_volume(&cell, 1, |held| held.shard = named);
        let held = cell.volume(1);
        assert_eq!(
            requestable(&held, shard(1), candidate, own, false).err(),
            (!requests).then_some(Unrequestable::Unreservable),
            "naming {named:?}"
        );
        let outcomes = cell.actuate(&survey);
        let verdict = (outcomes.iter())
            .find(|outcome| outcome.step == attach)
            .map(|outcome| outcome.verdict);
        let calls = cell.attach_calls();
        match requests {
            true => assert_eq!(calls, [(volume(1), own)], "naming {named:?}"),
            false => {
                assert_eq!(
                    verdict,
                    Some(Verdict::Wait(Reason::Moved)),
                    "naming {named:?}"
                );
                assert!(calls.is_empty(), "naming {named:?}: {calls:?}");
                assert_eq!(cell.volume(1), held, "naming {named:?}: no volume write");
            }
        }
    }
}

/// HOLD-UNDER-NAMED-SHARD at the loop's end of an attach. A slot host's entry binds another instance than the
/// directory lists, so it takes no attach request and the loop ends it `attach_stuck_us` after its sighting; the
/// shard names the host in no role. With no name on the volume record, as a shard's first volume has it, and with
/// the shard's own, the entry is ended at that bound. Where the survey shows the record naming another shard, the
/// plan holds no `End`, no `Detach` and no `ReleaseAttach` through the same ticks: the entry stays live, the volume
/// record takes no write and the provider no detach. The other shard is one the cell holds no record of, so the
/// survey reads none and the exit of the shard's own candidate stays shut (`Zone::exits`). Where the name lands
/// behind the survey that planned the `End`, the step raises `Step(ForeignVolume)` and writes nothing, for the
/// same absent record.
#[test]
fn the_loop_ends_no_attach_of_a_volume_whose_record_names_another_shard() {
    use crate::failover::reconcile::ReconcileError;
    let other = |cell: &Cell, candidate: Host| rebind(cell, candidate, Some(instance(99)));
    for named in [None, Some(shard(1))] {
        let scene = unrequestable_slot_host(other);
        plant_volume(&scene.0, 1, |held| held.shard = named);
        unrequestable_slot_host_is_ended(scene);
    }

    let (mut cell, candidate, _, _) = unrequestable_slot_host(other);
    plant_volume(&cell, 1, |held| held.shard = Some(shard(2)));
    let held = cell.volume(1);
    // The controls end the entry twelve ticks after its sighting; these ticks run well past that bound.
    let mut seen = Vec::new();
    for _ in 0..30 {
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes);
    }
    let reclaiming: Vec<&Step> = (seen.iter())
        .map(|outcome| &outcome.step)
        .filter(|step| {
            matches!(
                step,
                Step::End { .. } | Step::Detach { .. } | Step::ReleaseAttach { .. }
            )
        })
        .collect();
    assert!(reclaiming.is_empty(), "{reclaiming:?}");
    assert_eq!(cell.volume(1), held, "the survey shows the name");
    assert!(cell.volume(1).live(candidate).is_some());
    assert!(detaches(&cell).is_empty());

    let (mut cell, candidate, _, _) = unrequestable_slot_host(other);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let mut planned = None;
    for _ in 0..100 {
        let survey = cell.survey();
        if survey.plan().steps.contains(&end) {
            planned = Some(survey);
            break;
        }
        cell.actuate(&survey);
        cell.after_actuate();
    }
    let survey = planned.expect("a survey that plans the end of the stuck entry");
    plant_volume(&cell, 1, |held| held.shard = Some(shard(2)));
    let held = cell.volume(1);
    let outcomes = cell.actuate(&survey);
    let verdict = (outcomes.iter())
        .find(|outcome| outcome.step == end)
        .map(|outcome| outcome.verdict);
    assert_eq!(
        verdict,
        Some(Verdict::Alarm(Reason::Step(ReconcileError::ForeignVolume)))
    );
    assert_eq!(cell.volume(1), held, "the name lands behind the survey");
    assert!(detaches(&cell).is_empty());
}

/// HOLD-UNDER-NAMED-SHARD at the stuck tracker: a volume whose record names a shard is that shard's to judge.
/// The named shard records a candidate's attach on its volume and the census holds the candidate's slot at the
/// record's target. No `Attach` step runs here, as a hold on new attaches leaves it, so the entry waits for its
/// first attach request while the volume's listing, read whole, omits its instance: a state in which the loop
/// keeps no sighting of the entry. The other shard's record then names the same volume active. That shard's
/// attach step refuses the volume, and its row is no state of the named shard's entry: through twice the stuck
/// bound the loop keeps no sighting of the entry, the named shard's plan holds no `End` of the candidate and the
/// entry stays live. The rows run the named shard as the first and as the second of the survey's two, with the
/// other shard's census slot on the candidate and with it on another host; the control leaves the other shard on
/// its own volume. In the second order the fixture's candidate is the other shard's owner, on which the census
/// holds no slot of that shard, so that order has no row of a slot on the candidate.
///
/// The overdue scan reads the same keys: where the other shard's record also names the candidate standby and the
/// entry's first attach request is a stuck bound old, the entry is overdue under a volume record that names no
/// shard and under one that names that other shard, whose standby it then is, and is not under one that names
/// the first shard.
#[test]
fn a_shard_the_volume_record_does_not_name_starts_no_stuck_clock_on_the_named_shard_s_waiting_entry()
 {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Other {
        OwnVolume,
        SlotOnTheCandidate,
        SlotElsewhere,
    }
    // One tick under a hold on new attaches: every planned step runs but an `Attach`.
    fn held_tick(cell: &mut Cell) -> Survey {
        let mut survey = cell.survey();
        let planned = survey.clone();
        let plan = survey.edit().plan;
        plan.steps
            .retain(|step| !matches!(step, Step::Attach { .. }));
        cell.actuate(&survey);
        cell.after_actuate();
        planned
    }
    let slot_of = |cell: &Cell, number: u32| {
        census_of(cell.store()).and_then(|census| census.slot(shard(number)))
    };
    let mut seen = Vec::new();
    let mut expected = Vec::new();
    for (named, unnamed) in [(1, 2), (2, 1)] {
        for other in [
            Other::OwnVolume,
            Other::SlotOnTheCandidate,
            Other::SlotElsewhere,
        ] {
            if (named, other) == (2, Other::SlotOnTheCandidate) {
                continue;
            }
            let row = (named, other);
            let mut config = config_of(8);
            config.attach_stuck_us = 120 * S;
            let stuck_us = config.attach_stuck_us;
            let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
            for _ in 0..60 {
                let recorded = hosts_of(&cell.volume(named)).len() == 2;
                if recorded && slot_of(&cell, unnamed).is_some() {
                    break;
                }
                held_tick(&mut cell);
            }
            let candidate = hosts_of(&cell.volume(named))[1];
            // FEASIBLE-SLOT: the census holds no slot of a shard on that shard's owner.
            assert_eq!(
                cell.shard(unnamed).owner == candidate,
                named == 2,
                "{row:?}"
            );
            let entry = (volume(named), cell.volume(named).live(candidate).unwrap());
            let shown = instance(candidate.get()).as_str().to_owned();
            let own = slot_of(&cell, named).expect("the named shard's slot");
            assert_eq!(
                (own.host, own.target),
                (candidate, Target::of(&cell.shard(named))),
                "{row:?}: the candidate's slot"
            );
            let elsewhere = slot_of(&cell, unnamed).expect("the other shard's slot");
            assert_ne!(elsewhere.host, candidate, "{row:?}: {elsewhere:?}");
            assert!(cell.attach_calls().is_empty(), "{row:?}");
            if other != Other::OwnVolume {
                plant_volume(&cell, named, |held| held.shard = Some(shard(named)));
                plant_shard(&cell, unnamed, |record| record.active = volume(named));
            }
            if other == Other::SlotOnTheCandidate {
                let mut census = reconciler_client(cell.store());
                let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
                let moved = crate::failover::standbys::tests::rehosted(
                    read.value(),
                    shard(unnamed),
                    candidate,
                );
                let moved = moved.expect("the candidate is not the other shard's owner");
                census.replace(&read, moved).unwrap();
                let both =
                    [slot_of(&cell, 1), slot_of(&cell, 2)].map(|slot| slot.map(|slot| slot.host));
                assert_eq!(
                    both,
                    [Some(candidate); 2],
                    "{row:?}: the two slots stand on the candidate"
                );
            }
            let from_us = cell.now_us;
            let mut sighting = None;
            let mut ends = Vec::new();
            let mut left = None;
            while cell.now_us - from_us < 2 * stuck_us {
                let at = cell.now_us - from_us;
                let moved = slot_of(&cell, named).is_none_or(|slot| slot.host != candidate);
                left = left.or(moved.then_some(at));
                let survey = held_tick(&mut cell);
                let view = survey.observation().zone.as_ref().unwrap();
                assert!(
                    (view.listing(volume(named))).is_some_and(|ids| !ids.contains(&shown)),
                    "{row:?} at {at}: the listing, read whole, omits the instance"
                );
                let plan = survey.plan();
                let ending = (plan.steps.iter().chain(&plan.refused))
                    .filter(|step| matches!(step, Step::End { host, .. } if *host == candidate));
                ends.extend(ending.map(|step| (at, *step)));
                let sighted = cell.zone.sighted.get(&entry).map(|&(by, _, _)| (at, by));
                let sighted = sighted.filter(|&(_, by)| by != shard(named));
                sighting = sighting.or(sighted);
            }
            let live = cell.volume(named).live(candidate).is_some();
            seen.push((row, sighting, ends, live, cell.attach_calls().len()));
            let exit = left.filter(|_| other == Other::SlotOnTheCandidate);
            assert_eq!(
                exit.is_some(),
                other == Other::SlotOnTheCandidate,
                "{row:?}"
            );
            let end = Step::End {
                shard: shard(unnamed),
                host: candidate,
                fenced: false,
            };
            let exits: Vec<(u64, Step)> = exit.map(|at| (at, end)).into_iter().collect();
            expected.push((row, None, exits, exit.is_none(), 0));
        }
    }
    assert_eq!(seen, expected);

    // The name on the volume's record, and whether the entry of the second shard's named standby is overdue.
    let scans = [
        (None, true),
        (Some(shard(1)), false),
        (Some(shard(2)), true),
    ];
    for (named, late) in scans {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let stuck_us = config.attach_stuck_us;
        let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
        cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
        let candidate = hosts_of(&cell.volume(1))[1];
        assert_ne!(cell.shard(2).owner, candidate);
        cell.unenrolled.push(candidate.get());
        let entry = (volume(1), cell.volume(1).live(candidate).unwrap());
        cell.run_until(10, |cell| cell.zone.requests.contains_key(&entry));
        assert!(cell.zone.requests.contains_key(&entry), "naming {named:?}");
        plant_volume(&cell, 1, |held| held.shard = named);
        plant_shard(&cell, 2, |record| {
            record.active = volume(1);
            record.standby = Some(candidate);
        });
        cell.now_us += stuck_us;
        let survey = cell.survey();
        assert!(cell.volume(1).live(candidate).is_some(), "naming {named:?}");
        let overdue = cell.zone.overdue(survey.observation(), cell.now_us);
        assert_eq!(
            overdue.contains(&entry),
            late,
            "naming {named:?}: the other shard's named standby in the overdue scan"
        );
    }
}

/// The scene of the exit under HOLD-UNDER-NAMED-SHARD: two shards, each on a volume of its own. The loop recorded
/// the attach of shard 1's candidate on its census slot and requested it, and the candidate holds its enrollment
/// back, so its entry of volume 1 is live and bound with no enrolled pair and the volume's listing shows its
/// instance. Shard 2's record names the candidate in no role and shard 2's census slot stands on another host.
/// Two hosts that no slot and no record names then take an entry of volume 1 as well, and the second one's is
/// ended, `change` alters the records and the census, and volume 1's record takes shard 2's name: the volume
/// that shard 1's record names active is one whose own record names shard 2, while shard 2's record stays on
/// volume 2 unless `change` moves it, and the survey reads both shards.
/// Returns the cell, the candidate, and those two hosts, the one with the live entry first.
fn candidate_under_another_shard_s_name(
    change: impl FnOnce(&Cell, Host),
) -> (Cell, Host, [Host; 2]) {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let candidate = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.extend(1..=cell.fixture.hosts);
    let entry = (volume(1), cell.volume(1).live(candidate).unwrap());
    cell.run_until(40, |cell| {
        cell.zone.requests.contains_key(&entry) && slot(cell, 2).is_some()
    });
    let slots = [1, 2].map(|number| slot(&cell, number).unwrap().host);
    assert_eq!(
        slots[0], candidate,
        "shard 1's slot stands on the candidate"
    );
    assert_ne!(slots[1], candidate, "shard 2's slot stands elsewhere");
    let (first, second) = (cell.shard(1), cell.shard(2));
    let named = [first.owner, second.owner]
        .into_iter()
        .chain(first.standby)
        .chain(second.standby);
    let named: Vec<Host> = named.chain(slots).collect();
    assert_eq!(named.iter().filter(|&&host| host == candidate).count(), 1);
    let held = cell.volume(1);
    assert_eq!(held.enrolled(candidate), None);
    let shown = instance(candidate.get());
    assert!(cell.listed(1).iter().any(|id| id == shown.as_str()));
    let unnamed = (1..=cell.fixture.hosts).map(host);
    let unnamed: Vec<Host> = unnamed.filter(|host| !named.contains(host)).collect();
    let ended = record_entry(&cell, unnamed[1]);
    let (seq, _) = cell.volume(1).latest(ended).unwrap();
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    other
        .end_attach(&gate, shard(1), volume(1), ended, seq)
        .unwrap();
    let third = record_entry(&cell, unnamed[0]);
    change(&cell, candidate);
    plant_volume(&cell, 1, |held| held.shard = Some(shard(2)));
    (cell, candidate, [third, ended])
}

/// The steps of shard 1 on an attach entry of `host` in `seen`, each with its verdict.
fn entry_steps(seen: &[(u64, Outcome)], host: Host) -> Vec<(Step, Verdict)> {
    let own = |step: &Step| match *step {
        Step::End { shard: of, .. }
        | Step::Detach { shard: of, .. }
        | Step::ReleaseAttach { shard: of, .. } => of == shard(1) && host_of(step) == Some(host),
        _ => false,
    };
    let steps = seen
        .iter()
        .map(|(_, outcome)| (outcome.step, outcome.verdict));
    steps.filter(|(step, _)| own(step)).collect()
}

/// The detach requests the provider took for `host`'s instance on shard `number`'s volume.
fn detach_requests(cell: &Cell, number: u32, host: Host) -> usize {
    let events = cell.fixture.world.events();
    let own = |event: &&Event| matches!(**event, Event::Detach(of, detached) if of == volume(number) && detached == instance(host.get()));
    events.iter().filter(own).count()
}

/// The exit under HOLD-UNDER-NAMED-SHARD: a shard ends, detaches and releases the attach entry of its own
/// candidate on an active volume whose record names another shard. That shard can never enroll the candidate
/// there, since each of its enrollment steps refuses the volume, and the other shard's record names another
/// volume active, so no step of that shard ends the entry: without the exit it holds one of the volume's attach
/// places for as long as the name stands. The census slot of the shard names the candidate, the other shard's
/// record names it in no role and the other shard's slot stands on another host, and the entry holds no
/// enrolled pair. The loop ends the entry at the first survey that shows the name, requests the detach of its
/// instance and marks the entry gone once two listings omit it. The entry of a host that no slot names stays
/// live through the same ticks, the ended entry of another such host stays ended, and no step of the shard names
/// either host: the exit is the candidate's alone. Behind the gone mark the candidate's instance is attached to
/// the volume again: the loop requests its detach once more, over the same gone entry, and the listing omits it.
#[test]
fn a_shard_ends_detaches_and_releases_its_own_candidate_s_entry_on_a_volume_whose_record_names_another_shard()
 {
    let (mut cell, candidate, [third, ended]) = candidate_under_another_shard_s_name(|_, _| ());
    let named_us = cell.now_us;
    let mut seen = Vec::new();
    for _ in 0..200 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        if gone(&cell, 1, candidate) {
            break;
        }
    }
    let reclaimed = kinds(&reclaims_of(&seen, candidate));
    assert_eq!(
        reclaimed,
        [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone],
        "the candidate's entry: {:?}",
        entry_steps(&seen, candidate)
    );
    let first = (seen.iter()).find(|(_, outcome)| host_of(&outcome.step) == Some(candidate));
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    assert_eq!(
        first.map(|(at, outcome)| (*at, outcome.step, outcome.verdict, outcome.reclaim)),
        Some((named_us, end, Verdict::Advance, Some(Reclaim::Ended))),
        "the end runs and ends the entry at the first survey that shows the name"
    );
    assert!(gone(&cell, 1, candidate));
    assert_eq!(detach_requests(&cell, 1, candidate), 1);
    assert_eq!(entry_steps(&seen, third), []);
    assert!(cell.volume(1).live(third).is_some());
    assert_eq!(entry_steps(&seen, ended), []);
    let left = cell.volume(1).latest(ended).map(|(_, event)| event.kind);
    assert_eq!(left, Some(EventKind::Ended));
    let marked = cell.volume(1).latest(candidate).map(|(seq, _)| seq);
    let shown = instance(candidate.get()).as_str().to_owned();
    cell.fixture
        .world
        .attach(volume(1), instance(candidate.get()));
    assert!(cell.listed(1).contains(&shown));
    let again = run(&mut cell, 200, |cell| !cell.listed(1).contains(&shown));
    let relisted = entry_steps(&again, candidate);
    assert!(!cell.listed(1).contains(&shown), "{relisted:?}");
    assert_eq!(detach_requests(&cell, 1, candidate), 2, "{relisted:?}");
    let detach = Step::Detach {
        shard: shard(1),
        host: candidate,
    };
    assert!(
        relisted.contains(&(detach, Verdict::Advance)),
        "{relisted:?}"
    );
    let entry = (cell.volume(1).latest(candidate)).map(|(seq, event)| (seq, event.kind));
    assert_eq!(entry, marked.map(|seq| (seq, EventKind::Gone)));
    assert_eq!(cell.volume(1).shard, Some(shard(2)), "the name stands");
    cell.clean();
}

/// The exit stands where both shard records name the volume active: the scene above with the other shard's
/// record moved onto volume 1 before the name lands, so the volume that shard 1's record names active is the
/// one that shard 2's record names active and that names shard 2. Shard 2's record names the candidate in no
/// role and shard 2's slot stands on another host, so the candidate's entry is still shard 1's own to end: shard
/// 1's steps end it at the first survey, request its detach once and mark it gone. The steps are told by their
/// shard, since shard 2's plan holds steps on the entries of the volume as well.
#[test]
fn the_exit_stands_where_the_other_shard_s_record_names_the_volume_active_as_well() {
    let both = |cell: &Cell, _: Host| plant_shard(cell, 2, |record| record.active = volume(1));
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(both);
    assert_eq!(
        [1, 2].map(|number| cell.shard(number).active),
        [volume(1); 2]
    );
    let named_us = cell.now_us;
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, candidate));
    assert!(gone(&cell, 1, candidate));
    let own = |(_, outcome): &&(u64, Outcome)| {
        outcome.step.shard() == shard(1) && host_of(&outcome.step) == Some(candidate)
    };
    let reclaimed: Vec<(u64, Reclaim)> = (seen.iter().filter(own))
        .filter_map(|(at, outcome)| Some((*at, outcome.reclaim?)))
        .collect();
    assert_eq!(
        kinds(&reclaimed),
        [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone],
        "shard 1's steps on the candidate's entry: {:?}",
        entry_steps(&seen, candidate)
    );
    assert_eq!(reclaimed[0].0, named_us, "the end at the first survey");
    assert_eq!(detach_requests(&cell, 1, candidate), 1);
    cell.clean();
}

/// The exit keeps the shard's census slot. The scene is the one above with the shard record's attempt count
/// moved on before the name lands, as an owner's restart moves it, so the slot stands reserved for a target the
/// record left and the record names no standby: the state in which a slot whose host's entry has ended is
/// released. The exit's detach and its gone mark prove the candidate's entry by that slot, so the loop holds
/// the release behind them: the entry is ended, its detach requested and the entry marked gone, and at every
/// tick up to the gone mark the census lists the shard's slot on the candidate. Behind the gone mark the ordinary
/// rule keeps the slot, through the three more ticks the case runs: the candidate does not read lost and holds
/// no ended entry, and its slot is what proves the detach of an instance that lists again behind the gone entry.
#[test]
fn the_exit_under_another_shard_s_name_keeps_the_shard_s_census_slot_until_the_candidate_s_entry_reads_gone()
 {
    let moved = |cell: &Cell, _: Host| plant_shard(cell, 1, |record| record.attempts += 1);
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(moved);
    let reserved = slot(&cell, 1).unwrap();
    assert_eq!(reserved.host, candidate);
    assert_ne!(reserved.target, Target::of(&cell.shard(1)));
    assert_eq!(cell.shard(1).standby, None);
    let mut seen = Vec::new();
    for _ in 0..200 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        if gone(&cell, 1, candidate) {
            break;
        }
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left ahead of the gone mark: {:?}",
            entry_steps(&seen, candidate)
        );
    }
    let reclaimed = kinds(&reclaims_of(&seen, candidate));
    assert_eq!(
        reclaimed,
        [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone],
        "the candidate's entry: {:?}",
        entry_steps(&seen, candidate)
    );
    for _ in 0..3 {
        cell.tick();
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left behind the gone mark"
        );
    }
    cell.clean();
}

/// The slot's hold starts with the plan that ends the live entry. The scene is the slot's scene above, and the
/// candidate is lost while its entry stands live, the state in which the ordinary rule releases a stale slot:
/// its host reads lost. The fixture strips the `End` from each plan, so the entry stays live through three
/// surveys that read the candidate lost, and behind each of them the census lists the shard's slot on the
/// candidate. A hold that starts at the ended entry releases the slot on the first of them, and the end, the
/// detach and the gone mark behind it would find no slot to prove the entry by. The ends then run, and the slot
/// stands at every tick up to the gone mark. Behind the gone mark the hold is over and the ordinary rule
/// decides: the candidate reads lost, so the plan releases its stale slot, and the census lists no slot of the
/// shard within twenty ticks, with the entry gone still. A hold that keeps every slot of a volume under another
/// shard's name keeps this one.
#[test]
fn the_exit_keeps_the_census_slot_of_a_lost_candidate_from_the_plan_that_ends_its_live_entry() {
    let moved = |cell: &Cell, _: Host| plant_shard(cell, 1, |record| record.attempts += 1);
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(moved);
    let reserved = slot(&cell, 1).unwrap();
    assert_ne!(reserved.target, Target::of(&cell.shard(1)));
    cell.ends = false;
    cell.lose(candidate.get());
    let lost = |survey: &Survey| {
        let view = survey.observation().zone.as_ref().unwrap();
        let found = view.hosts.iter().find(|view| view.entry.host == candidate);
        found.is_some_and(|view| view.verdict == HostEvidence::Lost)
    };
    let mut read_lost = 0;
    for _ in 0..60 {
        let (survey, _) = cell.tick();
        read_lost += usize::from(lost(&survey));
        assert!(cell.volume(1).live(candidate).is_some());
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left a live entry on the exit behind {read_lost} surveys that read its host lost"
        );
        if read_lost == 3 {
            break;
        }
    }
    assert_eq!(read_lost, 3, "the candidate reads lost on three surveys");
    cell.ends = true;
    for _ in 0..200 {
        cell.tick();
        if gone(&cell, 1, candidate) {
            break;
        }
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left ahead of the gone mark"
        );
    }
    assert!(gone(&cell, 1, candidate));
    let mut released = false;
    for _ in 0..20 {
        cell.tick();
        released = slot(&cell, 1).is_none();
        if released {
            break;
        }
    }
    assert!(
        released,
        "the stale slot of a lost candidate stands twenty ticks behind the gone mark"
    );
    assert!(gone(&cell, 1, candidate));
    cell.clean();
}

#[test]
fn a_relisted_detach_whose_write_back_failed_sends_ahead_of_the_release_of_its_shard_s_slot() {
    let moved = |cell: &Cell, _: Host| plant_shard(cell, 1, |record| record.attempts += 1);
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(moved);
    let reserved = slot(&cell, 1).unwrap();
    cell.lose(candidate.get());
    for _ in 0..260 {
        cell.tick();
        if gone(&cell, 1, candidate) {
            break;
        }
    }
    assert!(gone(&cell, 1, candidate));
    assert_eq!(slot(&cell, 1), Some(reserved));
    (cell.fixture.world).attach(volume(1), instance(candidate.get()));
    cell.restart();
    let record = Key::Shard(shard(1));
    cell.faults.borrow_mut().unwritten.push(record);
    let before = detach_requests(&cell, 1, candidate);
    let mut failed = 0;
    for _ in 0..60 {
        cell.tick();
        failed += usize::from(cell.zone.retried.contains_key(&(shard(1), volume(1))));
    }
    assert!(
        failed > 0,
        "the write-back ahead of the relisted detach fails"
    );
    assert_eq!(detach_requests(&cell, 1, candidate), before);
    cell.faults.borrow_mut().unwritten.clear();
    for _ in 0..4 {
        cell.tick();
    }
    assert_eq!(
        detach_requests(&cell, 1, candidate),
        before + 1,
        "slot: {:?}",
        slot(&cell, 1)
    );
}

/// While shard 2's record names the candidate standby, the census keeps shard 1's slot on the candidate and shard 1
/// defers the detach of the candidate's ended entry. When shard 2's record clears its standby, shard 1 requests one
/// detach of the candidate's instance and marks the entry gone.
#[test]
fn a_role_on_the_named_shard_leaves_the_exit_its_census_slot_and_the_exit_goes_on_behind_the_role()
{
    let moved = |cell: &Cell, _: Host| plant_shard(cell, 1, |record| record.attempts += 1);
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(moved);
    let reserved = slot(&cell, 1).unwrap();
    assert_ne!(reserved.target, Target::of(&cell.shard(1)));
    assert_eq!(cell.shard(1).standby, None);
    let kind = |cell: &Cell| (cell.volume(1).latest(candidate)).map(|(_, event)| event.kind);
    run(&mut cell, 20, |cell| kind(cell) == Some(EventKind::Ended));
    assert_eq!(slot(&cell, 1), Some(reserved));
    for _ in 0..3 {
        plant_shard(&cell, 2, |record| record.standby = Some(candidate));
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|step| (at, step)).collect();
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left under the role"
        );
        assert_eq!(entry_steps(&seen, candidate), []);
        assert_eq!(kind(&cell), Some(EventKind::Ended));
    }
    assert_eq!(detach_requests(&cell, 1, candidate), 0);
    plant_shard(&cell, 2, |record| record.standby = None);
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, candidate));
    let reclaimed = kinds(&reclaims_of(&seen, candidate));
    assert_eq!(reclaimed, [Reclaim::DetachRequested, Reclaim::Gone]);
    assert_eq!(detach_requests(&cell, 1, candidate), 1);
    cell.clean();
}

/// While the directory omits shard 1, each tick yields a `Release` outcome for shard 1's census entry, and the
/// census keeps the entry. When the directory lists shard 1 again, shard 1 marks the candidate's entry gone.
#[test]
fn a_shard_the_directory_omits_keeps_the_census_slot_of_its_exit_and_ends_it_once_listed_again() {
    for reached in [EventKind::Ended, EventKind::Attach] {
        let moved = |cell: &Cell, _: Host| plant_shard(cell, 1, |record| record.attempts += 1);
        let (mut cell, candidate, _) = candidate_under_another_shard_s_name(moved);
        let reserved = slot(&cell, 1).unwrap();
        assert_ne!(reserved.target, Target::of(&cell.shard(1)));
        let kind = |cell: &Cell| (cell.volume(1).latest(candidate)).map(|(_, event)| event.kind);
        match reached {
            EventKind::Ended => drop(run(&mut cell, 20, |cell| kind(cell) == Some(reached))),
            _ => cell.lose(candidate.get()),
        }
        let mut left = None;
        super::actuate::relist(&mut cell, |shards| left = Some(shards.remove(0)));
        let left = left.unwrap();
        assert_eq!(left.shard, shard(1));
        let release = Step::Release {
            shard: shard(1),
            host: candidate,
            target: reserved.target,
        };
        let mut lost = false;
        for at in 0..20 {
            let (survey, outcomes) = cell.tick();
            lost = super::takeover_fence::verdict_of(&survey, candidate) == HostEvidence::Lost;
            let asked = outcomes.iter().find(|outcome| outcome.step == release);
            let kept = Some(Verdict::Wait(Reason::Moved));
            let state = format!("{reached:?}, release {at}");
            assert_eq!(asked.map(|outcome| outcome.verdict), kept, "{state}");
            assert_eq!(slot(&cell, 1), Some(reserved), "{state}");
            assert_eq!(kind(&cell), Some(reached), "{state}");
        }
        assert_eq!(lost, reached == EventKind::Attach);
        super::actuate::relist(&mut cell, |shards| shards.insert(0, left));
        run(&mut cell, 200, |cell| gone(cell, 1, candidate));
        cell.clean();
    }
}

/// A survey that could not read the named shard plans no step of the candidate's entry and keeps the slot. The
/// scene is the slot's scene above. On the first tick, with the entry live, and again behind the end of the
/// entry, one tick's reads of the other shard's record fail. The survey of such a tick lists that shard unread,
/// so it shows no exit and its plan holds no step of the candidate's entry: on the first tick the entry stays
/// live, where a plan that takes an unread shard for an exit plans the end. The survey refutes no exit either,
/// and the census still lists the shard's slot on the candidate behind each of the two ticks, where a plan that
/// reads a failed read as no exit releases the slot of the ended entry. The surveys behind them read both shards
/// again: the entry is ended, its detach requested and the entry marked gone, each proved by that slot.
#[test]
fn a_survey_that_cannot_read_the_named_shard_keeps_the_census_slot_of_an_exit_under_way() {
    let moved = |cell: &Cell, _: Host| plant_shard(cell, 1, |record| record.attempts += 1);
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(moved);
    let reserved = slot(&cell, 1).unwrap();
    assert_ne!(reserved.target, Target::of(&cell.shard(1)));
    let kind = |cell: &Cell| (cell.volume(1).latest(candidate)).map(|(_, event)| event.kind);
    // One tick whose reads of the other shard's record fail, and the outcomes of its steps.
    let unread_tick = |cell: &mut Cell| {
        cell.faults.borrow_mut().unread = Some(Key::Shard(shard(2)));
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        cell.faults.borrow_mut().unread = None;
        let zone = survey.observation().zone.as_ref().unwrap();
        let read: Vec<bool> = (zone.shards.iter())
            .map(|view| view.records.is_ok())
            .collect();
        assert_eq!(read, [true, false], "the other shard alone is unread");
        let steps = outcomes.into_iter().map(|step| (at, step));
        steps.collect::<Vec<(u64, Outcome)>>()
    };
    for state in [EventKind::Attach, EventKind::Ended] {
        let unread = unread_tick(&mut cell);
        assert_eq!(
            entry_steps(&unread, candidate),
            [],
            "a step of the entry on a survey that could not read the named shard, over the {state:?} entry"
        );
        assert_eq!(kind(&cell), Some(state));
        assert_eq!(
            slot(&cell, 1),
            Some(reserved),
            "the slot left on the survey that could not read the named shard: {unread:?}"
        );
        if state == EventKind::Attach {
            let ended = run(&mut cell, 20, |cell| kind(cell) == Some(EventKind::Ended));
            assert_eq!(kind(&cell), Some(EventKind::Ended));
            assert_eq!(slot(&cell, 1), Some(reserved));
            let reclaimed = kinds(&reclaims_of(&ended, candidate));
            assert_eq!(reclaimed, [Reclaim::Ended]);
        }
    }
    let mut seen = Vec::new();
    seen.extend(run(&mut cell, 200, |cell| gone(cell, 1, candidate)));
    let reclaimed = kinds(&reclaims_of(&seen, candidate));
    assert_eq!(
        reclaimed,
        [Reclaim::DetachRequested, Reclaim::Gone],
        "the candidate's entry behind its end: {:?}",
        entry_steps(&seen, candidate)
    );
    assert_eq!(detach_requests(&cell, 1, candidate), 1);
    cell.clean();
}

/// The write-back ahead of a detach where two shards act on entries of one volume: the loop's kept confirmation
/// of an ended entry serves the shard whose record was written back and no other. The scene is the exit's with
/// the other shard's record naming the volume active as well, so the loop keeps that shard's confirmations of
/// the volume's entries. Behind the exit's end of the candidate's entry the kept confirmation of that entry is
/// put under the other shard alone, as it stands where that shard's own step ended the entry or wrote its record
/// back for it and the loop keeps no confirmation of the acting shard's. The case plants it in the loop's field,
/// by taking the acting shard's confirmation out and putting the other shard's in: with its record planted on
/// the volume, each step of the other shard waits behind its refused designation, so no step of the fixture
/// reaches it. The shard's detach of the entry then writes the shard's own record back, one commit of its key in
/// the tick of the one detach request, and the confirmation stands under the shard again. A loop that asks only
/// whether any shard confirmed the entry sends the request with no write-back. Among the tick's requests the
/// write of the shard's record stands ahead of the detach: a loop that sends the detach first and writes the
/// record back behind it in the same tick commits the same write and keeps the same confirmation.
#[test]
fn a_shard_s_detach_under_another_shard_s_name_writes_its_own_record_back_behind_the_other_shard_s_confirmation()
 {
    let both = |cell: &Cell, _: Host| plant_shard(cell, 2, |record| record.active = volume(1));
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(both);
    let kind = |cell: &Cell| (cell.volume(1).latest(candidate)).map(|(_, event)| event.kind);
    run(&mut cell, 20, |cell| kind(cell) == Some(EventKind::Ended));
    assert_eq!(kind(&cell), Some(EventKind::Ended));
    assert_eq!(detach_requests(&cell, 1, candidate), 0);
    let entry = cell.volume(1).latest(candidate).unwrap().0;
    let (own, other) = ((shard(1), volume(1), entry), (shard(2), volume(1), entry));
    assert!(cell.zone.confirmed.contains(&own));
    cell.zone.confirmed.remove(&own);
    cell.zone.confirmed.insert(other);
    let commits = |cell: &Cell| {
        let store = cell.store().0.borrow();
        store.commit_count(&Key::Shard(shard(1)))
    };
    let mut written = None;
    let mut requests = Vec::new();
    for _ in 0..20 {
        let before = commits(&cell);
        let earlier = cell.fixture.world.events().len();
        cell.tick();
        if detach_requests(&cell, 1, candidate) == 1 {
            written = Some(commits(&cell) - before);
            requests = cell.fixture.world.events().split_off(earlier);
            break;
        }
    }
    assert_eq!(
        written,
        Some(1),
        "the shard's own write-back in the tick of its detach request"
    );
    let at = |wanted: Event| requests.iter().position(|event| *event == wanted);
    let wrote = at(Event::Write(Key::Shard(shard(1))));
    let detached = at(Event::Detach(volume(1), instance(candidate.get())));
    assert!(
        wrote.is_some() && wrote < detached,
        "the write-back at {wrote:?} and the detach at {detached:?} of {requests:?}"
    );
    assert!(cell.zone.confirmed.contains(&own));
    cell.clean();
}

/// The plan's own pair test asks every entry of the host. The scene is the exit's with the candidate's entries
/// changed before the name lands: its live entry holds no pair, and an earlier entry of it, ended with no
/// instance, holds the pair the candidate enrolled. The fixture's owner drops the pair of an ended entry behind
/// each tick, and the case holds that drop back, so the pair stands through its ten ticks. No step of the shard
/// runs on the candidate's entry, the entry stays live and the provider takes no detach request for its
/// instance. A plan that asks the pair of the latest entry alone plans the end, which the step refuses.
#[test]
fn the_exit_leaves_a_candidate_for_which_an_earlier_entry_of_the_volume_holds_a_pair() {
    let pair_earlier = |cell: &Cell, candidate: Host| {
        let bounds = *cell.bounds.bounds();
        plant_volume(cell, 1, |held| {
            let pair = Pair {
                key: held.attach_key(candidate).unwrap(),
                ..crate::failover::evidence_tests::pair(9, 9, 9)
            };
            *held = held.enroll(candidate, pair, &bounds).unwrap().unwrap();
            let latest = held.latest(candidate).map(|(seq, event)| (seq, event.era));
            let (earlier, era) = latest.unwrap();
            let later = held.push(EventKind::Attach, candidate, era).unwrap();
            for event in held
                .events
                .iter_mut()
                .filter(|event| event.host == candidate)
            {
                event.instance = (event.seq == later).then(|| instance(candidate.get()));
                if event.seq == earlier {
                    event.kind = EventKind::Ended;
                }
            }
        });
    };
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(pair_earlier);
    cell.drops = false;
    let entry = cell.volume(1).live(candidate);
    let earlier_paired = |cell: &Cell| {
        let held = cell.volume(1);
        let unpinned = |seq| held.pinned(candidate, seq).is_none();
        (held.pairs.iter()).any(|recorded| recorded.host == candidate)
            && held.live(candidate).is_some_and(unpinned)
    };
    assert!(earlier_paired(&cell));
    let mut seen = Vec::new();
    for _ in 0..10 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        assert!(earlier_paired(&cell), "the earlier entry's pair left");
        seen.extend(outcomes.into_iter().map(|step| (at, step)));
    }
    assert_eq!(entry_steps(&seen, candidate), []);
    assert_eq!(cell.volume(1).live(candidate), entry);
    assert!(entry.is_some());
    assert_eq!(detach_requests(&cell, 1, candidate), 0);
    cell.clean();
}

/// The exit stays shut under the name of a shard that the directory lists and that has no record. The scene is
/// the exit's, and the directory then lists a third shard, for which the store holds no record, and the volume's
/// record takes that shard's name. Each of ten surveys lists the third shard with no record: none shows the
/// exit, since no record says that the named shard names the candidate in no role. No step of the shard runs on
/// the candidate's entry, the entry stays live and the provider takes no detach request for its instance. A plan
/// that takes a named shard with no record for one that names the host in no role plans the end, which the
/// step refuses.
#[test]
fn the_exit_stays_shut_under_the_name_of_a_listed_shard_that_has_no_record() {
    let (mut cell, candidate, _) = candidate_under_another_shard_s_name(|_, _| ());
    super::actuate::relist(&mut cell, |shards| {
        shards.push(super::directory::shard_entry(3));
    });
    plant_volume(&cell, 1, |held| held.shard = Some(shard(3)));
    let entry = cell.volume(1).live(candidate);
    let mut seen = Vec::new();
    for _ in 0..10 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let zone = survey.observation().zone.as_ref().unwrap();
        let third = zone.shards.iter().find(|view| view.shard == shard(3));
        assert!(
            matches!(third.map(|view| &view.records), Some(Ok(None))),
            "the survey lists the named shard with no record"
        );
        seen.extend(outcomes.into_iter().map(|step| (at, step)));
    }
    assert_eq!(entry_steps(&seen, candidate), []);
    assert_eq!(cell.volume(1).live(candidate), entry);
    assert!(entry.is_some());
    assert_eq!(detach_requests(&cell, 1, candidate), 0);
    assert_eq!(cell.volume(1).shard, Some(shard(3)));
    cell.clean();
}

/// What keeps an entry from the exit under HOLD-UNDER-NAMED-SHARD, each in a row of the scene above with one
/// thing changed before the name lands: the other shard's record names the candidate standby, or owner; the
/// other shard's census slot stands on the candidate too; the candidate's entry holds an enrolled pair, as an
/// owner's and a standby's attach does; the candidate's entry binds no instance, so its end would take one from
/// the directory's row for the host, which the fixture's directory lists; the shard's own record names the
/// candidate standby, an entry that no reclaim step of the shard takes. A row is judged through the ticks in
/// which its change still stands at the tick's start and at its end, thirty at the most and the first at the
/// least: the loop is free to move the other shard's slot or standby on, and the exit then opens. In those ticks
/// no end, no detach and no gone mark of the candidate's entry runs, the entry stays live, and the provider takes
/// no detach request for the candidate's instance on that volume. With `ends` set, each survey's plan takes an
/// `End` of the candidate's entry before it runs, as a plan that asks the exit of no name would hold it: the
/// planted control.
///
/// The three rows of the other shard's record and slot are judged behind the exit's own steps as well: the exit
/// ends the candidate's entry, or ends it, detaches it and marks it gone and the instance is then attached to the
/// volume again, and the change lands behind that. While it stands no `Detach` and no `ReleaseAttach` of the
/// shard runs on the entry, the entry keeps its kind and the provider takes no further detach request.
fn the_exit_leaves_an_entry_the_other_shard_names_or_that_holds_a_pair(ends: bool) {
    let standby = |cell: &Cell, candidate: Host| {
        plant_shard(cell, 2, |record| record.standby = Some(candidate));
    };
    let owner = |cell: &Cell, candidate: Host| {
        plant_shard(cell, 2, |record| record.owner = candidate);
    };
    let reslot = |cell: &Cell, candidate: Host| {
        let mut census = reconciler_client(cell.store());
        let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
        let moved = crate::failover::standbys::tests::rehosted(read.value(), shard(2), candidate);
        census.replace(&read, moved.unwrap()).unwrap();
    };
    let enrolled = |cell: &Cell, candidate: Host| {
        let bounds = *cell.bounds.bounds();
        plant_volume(cell, 1, |held| {
            let pair = Pair {
                key: held.attach_key(candidate).unwrap(),
                ..crate::failover::evidence_tests::pair(9, 9, 9)
            };
            *held = held.enroll(candidate, pair, &bounds).unwrap().unwrap();
        });
    };
    type Change<'a> = &'a dyn Fn(&Cell, Host);
    type Stands<'a> = &'a dyn Fn(&Cell, Host) -> bool;
    let named = |cell: &Cell, candidate: Host| cell.shard(2).standby == Some(candidate);
    let owned = |cell: &Cell, candidate: Host| cell.shard(2).owner == candidate;
    let slotted =
        |cell: &Cell, candidate: Host| slot(cell, 2).is_some_and(|slot| slot.host == candidate);
    let paired = |cell: &Cell, candidate: Host| cell.volume(1).enrolled(candidate).is_some();
    let unbind = |cell: &Cell, candidate: Host| {
        plant_volume(cell, 1, |held| {
            let entry = held
                .events
                .iter_mut()
                .rfind(|event| event.host == candidate);
            entry.unwrap().instance = None;
        });
    };
    let unbound = |cell: &Cell, candidate: Host| {
        let held = cell.volume(1);
        held.latest(candidate)
            .is_some_and(|(_, event)| event.instance.is_none())
    };
    let enlist = |cell: &Cell, candidate: Host| {
        plant_shard(cell, 1, |record| record.standby = Some(candidate));
    };
    let enlisted = |cell: &Cell, candidate: Host| cell.shard(1).standby == Some(candidate);
    let rows: [(&str, Change<'_>, Stands<'_>); 6] = [
        (
            "the other shard's record names it standby",
            &standby,
            &named,
        ),
        ("the other shard's record names it owner", &owner, &owned),
        ("the other shard's slot stands on it", &reslot, &slotted),
        ("the entry holds an enrolled pair", &enrolled, &paired),
        ("the entry binds no instance", &unbind, &unbound),
        (
            "the shard's own record names it standby",
            &enlist,
            &enlisted,
        ),
    ];
    for (row, change, stands) in rows {
        let (mut cell, candidate, _) = candidate_under_another_shard_s_name(change);
        let entry = cell.volume(1).live(candidate);
        let end = Step::End {
            shard: shard(1),
            host: candidate,
            fenced: false,
        };
        let mut seen = Vec::new();
        let mut judged = 0;
        for _ in 0..30 {
            let at = cell.now_us;
            let stood = stands(&cell, candidate);
            let mut survey = cell.survey();
            if ends {
                survey.edit().plan.steps.push(end);
            }
            let outcomes = cell.actuate(&survey);
            cell.after_actuate();
            if !(stood && stands(&cell, candidate)) {
                break;
            }
            judged += 1;
            seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        }
        assert!(judged >= 1, "{row}: the change stood through no tick");
        assert_eq!(
            entry_steps(&seen, candidate),
            [],
            "{row}: a step of the shard ran on the candidate's entry"
        );
        assert_eq!(cell.volume(1).live(candidate), entry, "{row}");
        assert!(entry.is_some(), "{row}");
        assert_eq!(detach_requests(&cell, 1, candidate), 0, "{row}");
        cell.clean();
    }
    for (row, change, stands) in &rows[..3] {
        for reached in [EventKind::Ended, EventKind::Gone] {
            let (mut cell, candidate, _) = candidate_under_another_shard_s_name(|_, _| ());
            let kind =
                |cell: &Cell| (cell.volume(1).latest(candidate)).map(|(_, event)| event.kind);
            run(&mut cell, 200, |cell| kind(cell) == Some(reached));
            if reached == EventKind::Gone {
                cell.fixture
                    .world
                    .attach(volume(1), instance(candidate.get()));
            }
            change(&cell, candidate);
            let requests = detach_requests(&cell, 1, candidate);
            let mut seen = Vec::new();
            let mut judged = 0;
            for _ in 0..30 {
                let at = cell.now_us;
                let stood = stands(&cell, candidate);
                let (_, outcomes) = cell.tick();
                if !(stood && stands(&cell, candidate)) {
                    break;
                }
                judged += 1;
                seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
            }
            let state = format!("{row}, behind the {reached:?} entry");
            assert!(judged >= 1, "{state}: the change stood through no tick");
            assert_eq!(
                entry_steps(&seen, candidate),
                [],
                "{state}: a step of the shard ran on the candidate's entry"
            );
            assert_eq!(kind(&cell), Some(reached), "{state}");
            let sent = detach_requests(&cell, 1, candidate);
            assert_eq!(sent, requests, "{state}");
            cell.clean();
        }
    }
}

#[test]
fn the_exit_under_another_shard_s_name_leaves_an_entry_that_the_other_shard_names_or_that_holds_a_pair()
 {
    the_exit_leaves_an_entry_the_other_shard_names_or_that_holds_a_pair(false);
}

/// Negative control for the rows of the exit: a plan that holds the end of the candidate's entry under another
/// shard's name whatever that shard's record names fails the first row, where the other shard's record names
/// the candidate standby, at the row's list of the steps that ran on the entry.
#[test]
#[should_panic(
    expected = "the other shard's record names it standby: a step of the shard ran on the candidate's entry"
)]
fn negative_control_a_plan_that_ends_the_candidate_s_entry_under_any_name_fails_the_row_of_the_other_shard_s_standby()
 {
    the_exit_leaves_an_entry_the_other_shard_names_or_that_holds_a_pair(true);
}

/// The end of the two tests above: the entry of [`unrequestable_slot_host`] is ended `attach_stuck_us` after its
/// sighting, with no attach request between them.
fn unrequestable_slot_host_is_ended(scene: (Cell, Host, (VolumeId, u32), u64)) {
    let (mut cell, candidate, entry, sighted_us) = scene;
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let seen = run(&mut cell, 100, |cell| cell.volume(1).ended(candidate));
    let ended = reclaims_of(&seen, candidate);
    assert_eq!(kinds(&ended)[0], Reclaim::Ended);
    assert_eq!(ended[0].0 - sighted_us, stuck_us, "{ended:?}");
    assert!(cell.attach_calls().is_empty());
    assert!(!cell.zone.requests.contains_key(&entry));
}

/// The scene of a slot host outside the record's roles whose entry never left its own slot: the loop records the
/// candidate's attach on its census slot and makes no attach request for it, so the entry has no request time
/// and, standing unlisted on its own slot at the record's target with its attach open, no sighting. Returns the
/// cell behind the attach record, the candidate and its entry.
fn recorded_slot_host() -> (Cell, Host, (VolumeId, u32)) {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let candidate = hosts_of(&cell.volume(1))[1];
    assert_eq!(cell.shard(1).standby, None);
    assert!(cell.attach_calls().is_empty());
    let entry = (volume(1), cell.volume(1).live(candidate).unwrap());
    assert!(!cell.zone.sighted.contains_key(&entry));
    let slot = census_of(cell.store()).unwrap().slot(shard(1)).unwrap();
    assert_eq!(
        (slot.host, slot.target),
        (candidate, Target::of(&cell.shard(1)))
    );
    (cell, candidate, entry)
}

/// An entry that can take no attach request ends by its clock though it brings no sighting: a slot left at an
/// earlier target. The loop records the candidate's attach on its census slot, and an owner bump moves the
/// record's target past the slot's before the entry's first request. The plan requests no attach on that slot
/// and starts the shard anew through `Zone::choose`, which a refusal of every host for recovery headroom stops.
/// The first survey behind the bump starts the entry's sighting on its own slot, and the entry is ended
/// `attach_stuck_us` after it with no attach request between them.
#[test]
fn a_slot_host_at_an_earlier_target_with_no_sighting_is_ended_at_the_stuck_bound() {
    let (mut cell, candidate, entry) = recorded_slot_host();
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    let slot = census_of(cell.store()).unwrap().slot(shard(1)).unwrap();
    assert_eq!(slot.host, candidate);
    assert_ne!(slot.target, Target::of(&cell.shard(1)));
    cell.fixture.headroom.recovery = Gauge::known(2, 2);
    let bumped_us = cell.now_us;

    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    let mut seen = Vec::new();
    for _ in 0..100 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let held = survey.plan().shards[0];
        assert_eq!((held.state, held.blocker), refused, "{at}");
        if at == bumped_us {
            let sighting = cell.zone.sighted.get(&entry);
            assert_eq!(sighting.map(|held| held.1), Some(bumped_us));
        }
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
        if cell.volume(1).ended(candidate) {
            break;
        }
    }
    let ended = reclaims_of(&seen, candidate);
    assert_eq!(kinds(&ended).first(), Some(&Reclaim::Ended), "{seen:?}");
    assert_eq!(ended[0].0 - bumped_us, stuck_us, "{ended:?}");
    assert!(cell.attach_calls().is_empty());
    assert!(!cell.zone.requests.contains_key(&entry));
}

/// An entry that can take no attach request ends by its clock though it never left its own slot. For each
/// refusal of the attach step ([`Unrequestable`]) that leaves the entry live and unenrolled, the candidate of
/// [`recorded_slot_host`] stands on its own slot at the record's target with its attach open and its instance
/// unlisted, where an entry that waits for its first request gets no sighting. The first survey that finds the
/// record refused starts the sighting, and the entry is ended `attach_stuck_us` after it with no attach request
/// between them. The match has no wildcard arm, so a refusal added to the type has no scene here until it is
/// given one. The entry that binds no instance takes its end with the instance the directory lists for its host
/// bound to it.
#[test]
fn a_slot_entry_that_can_take_no_request_is_sighted_on_its_own_slot() {
    use crate::failover::zone_loop::actuate::{Unrequestable, requestable};

    let refusals = [
        Unrequestable::Unreservable,
        Unrequestable::Unattached,
        Unrequestable::Rebound,
        Unrequestable::Enrolled,
        Unrequestable::Unbound,
        Unrequestable::Bindings,
    ];
    let mut cases = 0;
    for refused in refusals {
        let (mut cell, candidate, entry) = recorded_slot_host();
        let own = instance(candidate.get());
        assert!(requestable(&cell.volume(1), shard(1), candidate, own, false).is_ok());
        match refused {
            // The record holds no live, unenrolled entry of the host under these two: no entry to sight.
            Unrequestable::Unattached | Unrequestable::Enrolled => continue,
            Unrequestable::Unreservable => unreservable(&cell),
            Unrequestable::Rebound => rebind(&cell, candidate, Some(instance(99))),
            Unrequestable::Unbound => rebind(&cell, candidate, None),
            Unrequestable::Bindings => unbind_owner(&cell),
        }
        assert_eq!(
            requestable(&cell.volume(1), shard(1), candidate, own, false),
            Err(refused)
        );
        let refused_us = cell.now_us;
        let stuck_us = cell.bounds.config().attach_stuck_us;
        cell.tick();
        let sighting = cell.zone.sighted.get(&entry).copied();
        let started = sighting.map(|(_, at, unjudged)| (at, unjudged));
        assert_eq!(started, Some((refused_us, false)), "{refused:?}");
        let seen = run(&mut cell, 100, |cell| cell.volume(1).ended(candidate));
        let ended = reclaims_of(&seen, candidate);
        assert_eq!(kinds(&ended)[0], Reclaim::Ended, "{refused:?}");
        assert_eq!(ended[0].0 - refused_us, stuck_us, "{refused:?} {ended:?}");
        assert!(cell.attach_calls().is_empty(), "{refused:?}");
        assert!(!cell.zone.requests.contains_key(&entry), "{refused:?}");
        cases += 1;
    }
    assert_eq!(cases, 4);
}

/// An entry outside the record's roles that binds no instance, which a retained format-2 record can hold, ends
/// by its clock: the plan ends it once it is stuck, and the end's write binds the instance the directory lists
/// for its host to the ended entry. In the scene of [`unrequestable_slot_host`] the attach step alarms `Binding`
/// with no request until the bound, and the entry is ended `attach_stuck_us` after its sighting. The ended entry
/// names its instance, so the reclaim runs on as for any ended attach: with the host's instance attached, the
/// loop's detach goes to that instance; either way two settled listings without it mark the entry gone, and the
/// host's own entry closes no later attach of it (`Closed::OwnEntry`).
#[test]
fn a_sighted_slot_host_whose_entry_binds_no_instance_is_ended_at_the_stuck_bound_and_released() {
    use crate::failover::standbys::Closed;

    for attached in [false, true] {
        let (mut cell, candidate, entry, sighted_us) =
            unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
        let own = instance(candidate.get());
        if attached {
            cell.fixture.world.attach(volume(1), own);
        }
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let mut seen = run(&mut cell, 100, |cell| cell.volume(1).ended(candidate));
        let ended = reclaims_of(&seen, candidate);
        assert_eq!(kinds(&ended)[0], Reclaim::Ended, "{attached}");
        assert_eq!(ended[0].0 - sighted_us, stuck_us, "{attached} {ended:?}");
        let held = cell.volume(1);
        let event = held.event(entry.1).unwrap();
        assert_eq!((event.kind, event.instance), (EventKind::Ended, Some(own)));
        assert!(cell.attach_calls().is_empty());
        assert!(!cell.zone.requests.contains_key(&entry));

        seen.extend(run(&mut cell, 200, |cell| gone(cell, 1, candidate)));
        let reclaims = kinds(&reclaims_of(&seen, candidate));
        let expected: &[Reclaim] = match attached {
            true => &[Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone],
            false => &[Reclaim::Ended, Reclaim::Gone],
        };
        assert_eq!(reclaims, expected, "{attached}");
        let detached: &[InstanceId] = if attached { &[own] } else { &[] };
        assert_eq!(detaches(&cell), detached, "{attached}");
        let closed = Closed::of(&cell.volume(1), candidate, cell.bounds.bounds());
        assert_ne!(closed, Some(Closed::OwnEntry), "{attached}");
    }
}

/// The end of a stuck entry that binds no instance needs an instance it can bind: where another attach entry of
/// the volume record binds the instance the directory lists for the entry's host, the plan refuses the end,
/// since the ended entry's detach would go to an attachment that other entry admits. In the scene of
/// [`unrequestable_slot_host`] the owner's entry binds the candidate's instance: the candidate's entry is in the
/// stuck set from the bound on, and the plan holds no `End` step for it and names the candidate in
/// `Plan::refused`, so every tick from then on reads `Alarm(Binding)` on an `End` of the candidate with no
/// reclaim and no write, and the entry stays live and unbound. Until the bound the attach step's `Binding` alarm
/// is the entry's signal.
#[test]
fn a_stuck_slot_host_whose_entry_binds_no_instance_keeps_its_attach_while_another_entry_binds_its_instance()
 {
    let taken = |cell: &Cell, candidate: Host| {
        rebind(cell, candidate, None);
        let owner = cell.shard(1).owner;
        rebind(cell, owner, Some(instance(candidate.get())));
    };
    let (mut cell, candidate, entry, sighted_us) = unrequestable_slot_host(taken);
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let before = cell.volume(1);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let alarm = Verdict::Alarm(Reason::Binding);
    while cell.now_us - sighted_us < stuck_us + 50 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let stuck = cell.zone.stuck(survey.observation(), at);
        let due = at - sighted_us >= stuck_us;
        assert_eq!(stuck.contains(&entry), due, "{at}");
        assert!(!survey.plan().steps.contains(&end), "{at}");
        let refused = outcomes.iter().find(|outcome| outcome.step == end);
        let refused = refused.map(|outcome| (outcome.verdict, outcome.reclaim));
        assert_eq!(refused, due.then_some((alarm, None)), "{at}");
        assert!(outcomes.iter().any(|outcome| outcome.verdict == alarm));
    }
    assert_eq!(cell.volume(1), before);
    let event = before.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Attach, None));
    assert!(cell.attach_calls().is_empty());
}

/// The plan refuses the end of a stuck entry that binds no instance where the directory lists no entry for the
/// entry's host: the end has no instance to bind, and an entry ended with none could never be detached or marked
/// gone. A new loop's directory leaves the candidate of [`unrequestable_slot_host`] out, so its entry, which can
/// take no request, is sighted on that loop's first survey. From `attach_stuck_us` after it the plan holds no
/// `End` step for the entry and names the candidate in `Plan::refused`, so every tick reads `Alarm(Binding)` on
/// an `End` of the candidate, the line that names the host, with no reclaim and no write: the entry stays live
/// and unbound as it was.
#[test]
fn a_stuck_entry_that_binds_no_instance_of_a_host_the_directory_does_not_list_is_refused_its_end_by_name()
 {
    let (mut cell, candidate, entry, _) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.hosts.retain(|listed| listed.host != candidate);
    cell.fixture.listing = Some(listing);
    cell.silent.push(candidate.get());
    cell.restart();
    let restarted = cell.now_us;
    let before = cell.volume(1);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let alarm = Verdict::Alarm(Reason::Binding);
    let mut refusals = 0;
    while cell.now_us - restarted < stuck_us + 50 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        assert!(view.directory.host(candidate).is_none());
        assert!(!survey.plan().steps.contains(&end), "{at}");
        let due = at - restarted >= stuck_us;
        let refused = outcomes.iter().find(|outcome| outcome.step == end);
        let refused = refused.map(|outcome| (outcome.verdict, outcome.reclaim));
        assert_eq!(refused, due.then_some((alarm, None)), "{at}");
        refusals += usize::from(due);
    }
    assert_eq!(refusals, 5);
    assert_eq!(cell.volume(1), before);
    let event = before.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Attach, None));
}

/// Shard 1's volume and the next loop's directory identify different instances for `candidate`.
fn contradict(cell: &mut Cell, candidate: Host) -> InstanceId {
    let own = instance(candidate.get());
    cell.fixture.world.attach(volume(1), own);
    let stray = run_stray(cell);
    name(cell, candidate, stray);
    own
}

/// The candidate's entry is unbound, and shard 1's volume lists the candidate's own instance. A restarted loop's
/// directory lists a running stray for the candidate. From `attach_stuck_us` after restart each tick reads
/// `Alarm(Binding)` on an `End` of the candidate outside the plan's steps, the volume record stays unchanged and
/// the loop sends zero detach requests. After a restart under the row that names the candidate's own instance,
/// the loop ends the entry `attach_stuck_us` after restart, binds that instance, requests its detachment and
/// marks the entry gone.
#[test]
fn a_stuck_entry_that_binds_no_instance_is_refused_its_end_under_a_row_the_listing_contradicts() {
    use crate::failover::attachments::Peer;
    use crate::failover::poll;
    let (mut cell, candidate, entry, _) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let own = contradict(&mut cell, candidate);
    drain_others(&mut cell, candidate);
    let owner = cell.shard(1).owner;
    let looked_up = |cell: &Cell| -> Vec<Peer> {
        let holder = poll::Holder {
            volume: volume(1),
            host: owner,
            instance: instance(owner.get()),
        };
        let lookup = |host: Host| (host == candidate).then_some(own);
        crate::host::inputs::peers(&holder, &cell.volume(1), lookup).unwrap()
    };
    let clean = (Some(Ok(())), poll::Verdict::Continue);
    cell.restart();
    let restarted = cell.now_us;
    let before = cell.volume(1);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    while cell.now_us - restarted < stuck_us + 50 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert!(!survey.plan().steps.contains(&end), "{at}");
        let due = at - restarted >= stuck_us;
        let refused = outcomes.iter().find(|outcome| outcome.step == end);
        let refused = refused.map(|outcome| (outcome.verdict, outcome.reclaim));
        assert_eq!(refused, REFUSED.filter(|_| due), "{at}");
        assert_eq!(holder_poll(&cell, owner, &looked_up(&cell)), clean, "{at}");
    }
    assert_eq!(cell.volume(1), before);
    assert_eq!(detaches(&cell), []);

    let stray = cell.fixture.listing.as_ref().unwrap().hosts.iter();
    let stray = stray
        .clone()
        .find(|row| row.host == candidate)
        .unwrap()
        .instance;
    assert_ne!(stray, own);
    plant_volume(&cell, 1, |held| {
        let ended = held.events.iter_mut().find(|event| event.seq == entry.1);
        let ended = ended.unwrap();
        (ended.kind, ended.instance) = (EventKind::Ended, Some(stray));
    });
    assert!(cell.listed(1).contains(&own.as_str().to_owned()));
    let (listing, verdict) = holder_poll(&cell, owner, &looked_up(&cell));
    let foreign = crate::failover::attachments::Mismatch::Foreign(own.as_str().to_owned());
    assert_eq!(listing, Some(Err(foreign)));
    assert!(matches!(verdict, poll::Verdict::Retire(_)), "{verdict:?}");
    plant_volume(&cell, 1, |held| *held = before.clone());

    name(&mut cell, candidate, own);
    cell.restart();
    let corrected = cell.now_us;
    let seen = run(&mut cell, 300, |cell| gone(cell, 1, candidate));
    let reclaims = reclaims_of(&seen, candidate);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims), expected);
    assert_eq!(reclaims[0].0 - corrected, stuck_us, "{reclaims:?}");
    assert_eq!(detaches(&cell), [own]);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Gone, Some(own)));
}

#[test]
fn a_listed_instance_that_no_entry_accounts_for_holds_the_end_of_a_listed_stuck_entry() {
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let own = instance(candidate.get());
    let stray = run_stray(&mut cell);
    for attached in [own, stray] {
        cell.fixture.world.attach(volume(1), attached);
    }
    let before = cell.volume(1);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let mut refusals = 0;
    while cell.now_us - sighted_us < stuck_us + 50 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert!(!survey.plan().steps.contains(&end), "{at}");
        let due = at - sighted_us >= stuck_us;
        let refused = outcomes.iter().find(|outcome| outcome.step == end);
        let refused = refused.map(|outcome| (outcome.verdict, outcome.reclaim));
        assert_eq!(refused, REFUSED.filter(|_| due), "{at}");
        refusals += usize::from(due);
    }
    assert_eq!(refusals, 5);
    assert_eq!(cell.volume(1), before);
    assert_eq!(detaches(&cell), []);

    cell.fixture.world.detach(volume(1), stray);
    let detached = cell.now_us;
    let seen = run(&mut cell, 300, |cell| gone(cell, 1, candidate));
    let reclaims = reclaims_of(&seen, candidate);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims), expected);
    assert_eq!(reclaims[0].0, detached, "{reclaims:?}");
    assert_eq!(detaches(&cell), [own]);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Gone, Some(own)));
}

#[test]
fn a_listed_stuck_slot_host_ends_beside_an_owner_whose_attachment_left_the_listing() {
    for (bound, terminated) in [(true, true), (false, true), (true, false), (false, false)] {
        let scene = format!("bound {bound}, terminated {terminated}");
        let (mut cell, candidate, entry, sighted_us) =
            unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
        cell.fixture.waiting = true;
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let own = instance(candidate.get());
        cell.fixture.world.attach(volume(1), own);
        let owner = cell.shard(1).owner;
        if !bound {
            rebind(&cell, owner, None);
        }
        if terminated {
            cell.lose(owner.get());
        }
        cell.fixture.world.detach(volume(1), instance(owner.get()));
        assert_eq!(cell.listed(1), [own.as_str().to_owned()], "{scene}");
        let mut seen = Vec::new();
        let mut protected = false;
        for _ in 0..300 {
            let at = cell.now_us;
            let (survey, outcomes) = cell.tick();
            assert_eq!(survey.plan().refused, [], "{scene} {at}");
            seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
            protected = survey.plan().shards[0].state == ShardState::Protected;
            if protected && gone(&cell, 1, candidate) {
                break;
            }
        }
        assert!(protected, "{scene}");
        let reclaims = reclaims_of(&seen, candidate);
        let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
        assert_eq!(kinds(&reclaims), expected, "{scene}");
        assert_eq!(reclaims[0].0 - sighted_us, stuck_us, "{scene} {reclaims:?}");
        assert_eq!(detaches(&cell), [own], "{scene}");
        let held = cell.volume(1);
        let event = held.event(entry.1).unwrap();
        assert_eq!(
            (event.kind, event.instance),
            (EventKind::Gone, Some(own)),
            "{scene}"
        );
        let named = cell.shard(1).standby;
        assert!(
            named.is_some_and(|fresh| fresh != candidate && fresh != owner),
            "{scene}"
        );
        assert_eq!(slot(&cell, 1).map(|slot| slot.host), named, "{scene}");
        assert_eq!(
            bound_of(&cell, owner),
            Some(instance(owner.get())),
            "{scene}"
        );
    }
}

fn bound_of(cell: &Cell, host: Host) -> Option<InstanceId> {
    bound(cell, 1, host)
}

/// Why the end of a stuck entry that binds no instance has none to bind (END-BINDS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Refused {
    /// The directory lists no entry for the entry's host.
    Unlisted,
    /// The owner's entry binds the instance the directory lists for the entry's host.
    Taken,
    /// The volume lists the host's own instance; the directory lists a running stray for the same host.
    Contradicted,
}

/// The scene of a stuck entry whose end the plan refuses, off its slot. In the scene of
/// [`unrequestable_slot_host`] the candidate's entry binds no instance, and the end has none to bind to it for
/// the reason `refused` names. A new loop with `writes` store writes a tick sights the entry on its first survey
/// and ticks until the entry is stuck; then the census loses its entry, so the shard's slot is free for another
/// host. Returns the cell, the candidate's entry and the `End` of the candidate.
fn refused_end(refused: Refused, writes: u32) -> (Cell, (VolumeId, u32), Step) {
    let (mut cell, candidate, entry, _) = unrequestable_slot_host(|cell, candidate| {
        rebind(cell, candidate, None);
        if refused == Refused::Taken {
            let owner = cell.shard(1).owner;
            rebind(cell, owner, Some(instance(candidate.get())));
        }
    });
    if refused == Refused::Unlisted {
        let mut listing = cell.fixture.listing.clone().unwrap();
        listing.hosts.retain(|listed| listed.host != candidate);
        cell.fixture.listing = Some(listing);
        cell.silent.push(candidate.get());
    }
    if refused == Refused::Contradicted {
        contradict(&mut cell, candidate);
    }
    let mut config = cell.bounds.config().clone();
    config.writes_per_tick = writes;
    cell.bounds = config.validate().unwrap();
    cell.restart();
    let stuck = |cell: &mut Cell| {
        let survey = cell.survey();
        let stuck = cell.zone.stuck(survey.observation(), cell.now_us);
        stuck.contains(&entry)
    };
    for _ in 0..40 {
        if stuck(&mut cell) {
            break;
        }
        cell.tick();
    }
    assert!(stuck(&mut cell));
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    (cell, entry, end)
}

/// Adds an entry of `kind` to shard 1's volume record for the highest-numbered host that holds none, bound to
/// that host's instance with no pair, and returns the host.
pub(super) fn plant_entry(cell: &Cell, kind: EventKind) -> Host {
    let attached = hosts_of(&cell.volume(1));
    let mut hosts = (1..=cell.fixture.hosts).rev().map(host);
    let third = hosts.find(|host| !attached.contains(host)).unwrap();
    plant_entry_of(cell, kind, third)
}

fn plant_entry_of(cell: &Cell, kind: EventKind, third: Host) -> Host {
    plant_volume(cell, 1, |held| {
        held.events.push(AttachmentEvent {
            seq: held.next,
            kind,
            host: third,
            era: ERA,
            instance: Some(instance(third.get())),
        });
        held.next += 1;
    });
    third
}

/// The verdict and the reclaim that the tick at `at` reads for `step` in `seen`.
fn named(seen: &[(u64, Outcome)], at: u64, step: Step) -> Option<(Verdict, Option<Reclaim>)> {
    let found = seen
        .iter()
        .find(|(tick, outcome)| *tick == at && outcome.step == step);
    found.map(|(_, outcome)| (outcome.verdict, outcome.reclaim))
}

/// What a tick reads for an `End` the plan refused: the alarm that names the host, and no reclaim.
const REFUSED: Option<(Verdict, Option<Reclaim>)> = Some((Verdict::Alarm(Reason::Binding), None));

/// A stuck entry whose end is refused stops no release of its shard. In the scene of [`refused_end`] the volume
/// record takes a third host's ended entry with its pair dropped, bound to an instance the volume's listing
/// omits: two settled listings mark that entry gone, on a tick that names the candidate by its `End` and
/// `Alarm(Binding)`, and the candidate's entry stands live and unbound behind it.
fn release_beside(refused: Refused) {
    let (mut cell, entry, end) = refused_end(refused, 8);
    let third = plant_entry(&cell, EventKind::Ended);
    let seen = run(&mut cell, 60, |cell| gone(cell, 1, third));
    let released = reclaims_of(&seen, third);
    assert_eq!(kinds(&released), [Reclaim::Gone], "{refused:?}");
    assert_eq!(named(&seen, released[0].0, end), REFUSED, "{refused:?}");
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Attach, None));
}

#[test]
fn an_ended_entry_turns_gone_beside_a_refused_end_of_a_host_the_directory_does_not_list() {
    release_beside(Refused::Unlisted);
}

#[test]
fn an_ended_entry_turns_gone_beside_a_refused_end_whose_instance_another_entry_binds() {
    release_beside(Refused::Taken);
}

/// A stuck entry whose end is refused stops no reservation of its shard and takes no write of the tick. In the
/// scene of [`refused_end`] the shard's slot is free: the tick that names the candidate by its `End` and
/// `Alarm(Binding)` plans no step for it and reserves the slot for another host, also where the tick has one
/// store write, which the reservation takes.
fn reserve_beside(refused: Refused, writes: u32) {
    let (mut cell, _, end) = refused_end(refused, writes);
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    let reserve = |step: &Step| matches!(step, Step::Reserve { .. });
    let reserved = outcomes.iter().find(|outcome| reserve(&outcome.step));
    let reserved = reserved.map(|outcome| outcome.verdict);
    assert_eq!(reserved, Some(Verdict::Advance), "{refused:?} {outcomes:?}");
    assert!(!survey.plan().steps.contains(&end), "{refused:?}");
    let slot = census_of(cell.store()).unwrap().slot(shard(1)).unwrap();
    assert_ne!(
        Step::End {
            shard: shard(1),
            host: slot.host,
            fenced: false
        },
        end
    );
    let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|outcome| (at, outcome)).collect();
    assert_eq!(named(&seen, at, end), REFUSED, "{refused:?}");
    let before = cell.volume(1);
    for _ in 0..3 {
        let (survey, outcomes) = cell.tick();
        assert!(
            parked(&survey, 1),
            "{refused:?}: {:?}",
            survey.plan().shards
        );
        assert_eq!(recorded(&outcomes, 1), PARKED, "{refused:?}");
    }
    assert_eq!(cell.volume(1), before, "{refused:?}");
}

#[test]
fn a_slot_is_reserved_beside_a_refused_end_of_a_host_the_directory_does_not_list() {
    reserve_beside(Refused::Unlisted, 8);
}

#[test]
fn a_slot_is_reserved_beside_a_refused_end_whose_instance_another_entry_binds() {
    reserve_beside(Refused::Taken, 8);
}

#[test]
fn a_refused_end_of_a_host_the_directory_does_not_list_leaves_the_ticks_one_write_to_a_reservation()
{
    reserve_beside(Refused::Unlisted, 1);
}

#[test]
fn a_refused_end_whose_instance_another_entry_binds_leaves_the_ticks_one_write_to_a_reservation() {
    reserve_beside(Refused::Taken, 1);
}

#[test]
fn an_end_that_the_listing_refuses_leaves_the_ticks_one_write_to_a_reservation() {
    reserve_beside(Refused::Contradicted, 1);
}

#[test]
fn one_survey_refuses_or_runs_an_end_and_a_first_record_of_one_volume() {
    let (mut cell, entry, end) = refused_end(Refused::Contradicted, 8);
    let Step::End {
        host: candidate, ..
    } = end
    else {
        unreachable!()
    };
    let own = instance(candidate.get());
    cell.tick();
    let fresh = slot(&cell, 1).unwrap().host;
    assert_ne!(fresh, candidate);
    let before = cell.volume(1);
    for _ in 0..3 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert_eq!(survey.plan().refused, [end]);
        assert_eq!(recorded(&outcomes, 1), PARKED);
        let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|outcome| (at, outcome)).collect();
        assert_eq!(named(&seen, at, end), REFUSED);
    }
    assert_eq!(cell.volume(1), before);

    cell.fixture.world.detach(volume(1), own);
    let store = cell.store().clone();
    let first = std::rc::Rc::new(std::cell::RefCell::new(None));
    let written = first.clone();
    *cell.after.borrow_mut() = Some((
        Key::Volume(volume(1)),
        Box::new(move || {
            let held = stored::<VolumeRecord>(&store, Key::Volume(volume(1)));
            *written.borrow_mut() = Some(held);
        }),
    ));
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    let steps = &survey.plan().steps;
    let recording = |step: &Step| matches!(step, Step::RecordAttach { host, .. } if *host == fresh);
    let record = steps.iter().position(recording);
    let ending = steps.iter().position(|step| *step == end);
    assert!(record.is_some() && record < ending, "{steps:?}");
    assert_eq!(recorded(&outcomes, 1), [Verdict::Advance]);
    let first = first.borrow_mut().take().unwrap();
    assert!(first.live(fresh).is_some());
    let unended = first.event(entry.1).unwrap();
    assert_eq!(
        (unended.kind, unended.instance),
        (EventKind::Attach, Some(instance(99)))
    );
    let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|outcome| (at, outcome)).collect();
    let ended = Some((Verdict::Advance, Some(Reclaim::Ended)));
    assert_eq!(named(&seen, at, end), ended);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    let stray = instance(99);
    assert_eq!(
        (event.kind, event.instance),
        (EventKind::Ended, Some(stray))
    );
    assert_eq!(bound(&cell, 1, fresh), Some(instance(fresh.get())));
    assert_eq!(detaches(&cell), []);
}

#[test]
fn a_stuck_peer_whose_row_names_the_owner_s_listed_instance_is_refused_its_end() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    let first = cell.shard(1).owner;
    let peer = (1..=6).rev().map(host).find(|host| *host != first).unwrap();
    let (attached, own) = (instance(first.get()), instance(peer.get()));
    plant_volume(&cell, 1, |held| {
        held.push(EventKind::Attach, peer, ERA).unwrap();
    });
    cell.fixture.world.attach(volume(1), own);
    cell.drain(peer);
    let stray = run_stray(&mut cell);
    name(&mut cell, peer, stray);
    cell.run_until(40, |cell| slot(cell, 1).is_some());
    for _ in 0..5 {
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert_eq!(recorded(&outcomes, 1), PARKED);
    }
    assert_eq!(
        (bound(&cell, 1, first), bound(&cell, 1, peer)),
        (None, None)
    );

    name(&mut cell, first, stray);
    name(&mut cell, peer, attached);
    cell.restart();
    let restarted = cell.now_us;
    let before = cell.volume(1);
    let end = Step::End {
        shard: shard(1),
        host: peer,
        fenced: false,
    };
    let mut seen = Vec::new();
    while cell.now_us - restarted < stuck_us + 100 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let planned = survey.plan().steps.contains(&end);
        let refused = outcomes.iter().find(|outcome| outcome.step == end);
        seen.push((
            at,
            planned,
            refused.map(|outcome| (outcome.verdict, outcome.reclaim)),
        ));
    }
    assert_eq!(detaches(&cell), [], "{seen:?}");
    assert!(cell.listed(1).contains(&attached.as_str().to_owned()));
    assert_eq!(cell.volume(1), before, "{seen:?}");
    let due = seen.iter().find(|(_, _, refused)| refused.is_some());
    assert_eq!(
        due.map(|(at, _, _)| at - restarted),
        Some(stuck_us),
        "{seen:?}"
    );
    for (at, planned, refused) in &seen {
        let expected = REFUSED.filter(|_| at - restarted >= stuck_us);
        assert_eq!((*planned, *refused), (false, expected), "{at}");
    }
}

#[test]
fn an_end_of_an_unbound_entry_waits_unlisted_on_a_survey_without_a_volume_listing() {
    unbound_end_waits_unlisted(false);
}

#[test]
fn an_end_of_an_unbound_entry_waits_unlisted_on_a_survey_whose_volume_listing_comes_late() {
    unbound_end_waits_unlisted(true);
}

fn unbound_end_waits_unlisted(late: bool) {
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    while cell.now_us - sighted_us < stuck_us {
        cell.tick();
    }
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let before = cell.volume(1);
    let faults = &mut cell.fixture.world.faults;
    (faults.volumes, faults.late.1) = (!late, late);
    for _ in 0..3 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        assert_eq!(view.listing(volume(1)).is_some(), late);
        assert!(survey.plan().steps.contains(&end), "{at}");
        let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|outcome| (at, outcome)).collect();
        let waits = Some((Verdict::Wait(Reason::Unlisted), None));
        assert_eq!(named(&seen, at, end), waits, "{at}");
    }
    assert_eq!(cell.volume(1), before);

    let faults = &mut cell.fixture.world.faults;
    (faults.volumes, faults.late.1) = (false, false);
    let at = cell.now_us;
    let (_, outcomes) = cell.tick();
    let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|outcome| (at, outcome)).collect();
    let ended = Some((Verdict::Advance, Some(Reclaim::Ended)));
    assert_eq!(named(&seen, at, end), ended);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    let own = instance(candidate.get());
    assert_eq!((event.kind, event.instance), (EventKind::Ended, Some(own)));
}

#[test]
fn an_end_step_over_a_record_that_moved_behind_its_survey_alarms_binding_where_the_plan_refuses() {
    use crate::failover::report::alarm_tests::controls::slot as at;
    use crate::failover::report::status::{STEP_ERRORS, StepError};
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    while cell.now_us - sighted_us < stuck_us {
        cell.tick();
    }
    let third = plant_entry(&cell, EventKind::Ended);
    cell.fixture.world.attach(volume(1), instance(third.get()));
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let survey = cell.survey();
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    plant_volume(&cell, 1, |held| {
        held.events.last_mut().unwrap().kind = EventKind::Gone;
    });
    let before = cell.volume(1);
    let conflicts =
        |cell: &Cell| cell.zone.telemetry.events.errors[at(STEP_ERRORS, StepError::Conflict)];
    let counted = conflicts(&cell);
    let outcomes = cell.actuate(&survey);
    let found = outcomes.iter().find(|outcome| outcome.step == end);
    assert_eq!(
        found.map(|outcome| (outcome.verdict, outcome.reclaim)),
        REFUSED
    );
    assert_eq!(conflicts(&cell), counted + 1);
    assert_eq!(cell.volume(1), before);
    let event = before.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Attach, None));
    let (survey, _) = cell.tick();
    assert_eq!(survey.plan().refused, [end]);
}

#[test]
fn an_end_of_an_entry_that_binds_its_instance_advances_on_a_survey_without_a_volume_listing() {
    let stray = instance(99);
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, Some(stray)));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    while cell.now_us - sighted_us < stuck_us {
        cell.tick();
    }
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    cell.fixture.world.faults.volumes = true;
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    let view = survey.observation().zone.as_ref().unwrap();
    assert!(view.listing(volume(1)).is_none());
    let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|outcome| (at, outcome)).collect();
    let ended = Some((Verdict::Advance, Some(Reclaim::Ended)));
    assert_eq!(named(&seen, at, end), ended);
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!(
        (event.kind, event.instance),
        (EventKind::Ended, Some(stray))
    );
}

#[test]
fn two_wrong_facts_that_the_listing_cannot_contradict_detach_the_owner_and_the_shard_is_protected_again()
 {
    for owner_bound in [false, true] {
        let mut cell = Cell::with(6, 1, true, config_of(8).validate().unwrap());
        cell.fixture.waiting = true;
        let first = cell.shard(1).owner;
        let peer = (1..=6).rev().map(host).find(|host| *host != first).unwrap();
        let attached = instance(first.get());
        plant_volume(&cell, 1, |held| {
            held.push(EventKind::Attach, peer, ERA).unwrap();
        });
        cell.drain(peer);
        let stray = run_stray(&mut cell);
        name(&mut cell, first, stray);
        name(&mut cell, peer, attached);
        if owner_bound {
            rebind(&cell, first, Some(stray));
        }
        cell.unenrolled.push(peer.get());
        assert_eq!(cell.listed(1), [attached.as_str().to_owned()]);
        let mut seen = Vec::new();
        let (mut protected, mut detached) = (None, None);
        for tick in 0..40 {
            let at = cell.now_us;
            let (survey, outcomes) = cell.tick();
            assert_eq!(survey.plan().refused, [], "{owner_bound} {at}");
            let requested = |outcome: &Outcome| outcome.reclaim == Some(Reclaim::DetachRequested);
            detached = detached.or(outcomes.iter().any(requested).then_some(tick));
            seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
            let state = survey.plan().shards[0].state;
            protected = protected.or((state == ShardState::Protected).then_some(tick));
            let read = state == ShardState::Protected;
            assert_eq!(read, protected.is_some(), "{owner_bound} {tick}: {state:?}");
            assert_eq!(cell.volume(1).enrolled(peer), None, "{owner_bound} {tick}");
        }
        assert!(
            detached
                .zip(protected)
                .is_some_and(|(detached, read)| detached < read),
            "{owner_bound} {detached:?} {protected:?}"
        );
        let outcomes: Vec<Outcome> = seen.iter().map(|(_, outcome)| *outcome).collect();
        assert_eq!(recorded(&outcomes, 1), [Verdict::Advance], "{owner_bound}");
        assert_eq!(bound(&cell, 1, first), Some(stray), "{owner_bound}");
        let held = cell.volume(1);
        let (_, ended) = held.latest(peer).unwrap();
        let bound_to = (EventKind::Ended, Some(attached));
        assert_eq!((ended.kind, ended.instance), bound_to, "{owner_bound}");
        let reclaims = kinds(&reclaims_of(&seen, peer));
        let expected = [Reclaim::Ended, Reclaim::DetachRequested];
        assert_eq!(reclaims, expected, "{owner_bound}");
        assert_eq!(detaches(&cell), [attached], "{owner_bound}");
        let standby = cell.shard(1).standby;
        assert!(standby.is_some_and(|named| named != peer && named != first));
        let listed = [instance(standby.unwrap().get()).as_str().to_owned()];
        assert_eq!(cell.listed(1), listed, "{owner_bound}");
        assert!(
            protected.is_some_and(|tick| tick < 20),
            "{owner_bound} {protected:?}"
        );
    }
}

#[test]
fn two_stuck_entries_that_bind_no_instance_both_end_whichever_of_them_the_listing_shows() {
    for slot_host_listed in [true, false] {
        let third = host(6);
        let (mut cell, candidate, entry, sighted_us) =
            unrequestable_slot_host(|cell, candidate| {
                rebind(cell, candidate, None);
                assert_ne!(candidate, third);
                plant_volume(cell, 1, |held| {
                    held.push(EventKind::Attach, third, ERA).unwrap();
                });
            });
        cell.fixture.waiting = true;
        let stuck_us = cell.bounds.config().attach_stuck_us;
        let listed = if slot_host_listed { candidate } else { third };
        let shown = instance(listed.get());
        cell.fixture.world.attach(volume(1), shown);
        let done = |cell: &Cell| [candidate, third].iter().all(|host| gone(cell, 1, *host));
        let seen = run(&mut cell, 300, done);
        let ends = |host| {
            let reclaims = reclaims_of(&seen, host);
            let ended = reclaims
                .iter()
                .find(|(_, reclaim)| *reclaim == Reclaim::Ended);
            ended.map(|(at, _)| *at)
        };
        let due = Some(sighted_us + stuck_us);
        assert_eq!(
            (ends(candidate), ends(third)),
            (due, due),
            "{slot_host_listed}"
        );
        let refused = |(_, outcome): &&(u64, Outcome)| {
            let ending = matches!(outcome.step, Step::End { .. });
            ending && Some((outcome.verdict, outcome.reclaim)) == REFUSED
        };
        assert_eq!(seen.iter().filter(refused).count(), 0, "{slot_host_listed}");
        let held = cell.volume(1);
        let event = held.event(entry.1).unwrap();
        let own = instance(candidate.get());
        assert_eq!((event.kind, event.instance), (EventKind::Gone, Some(own)));
        let (_, other) = held.latest(third).unwrap();
        let bound = (EventKind::Gone, Some(instance(third.get())));
        assert_eq!((other.kind, other.instance), bound);
        assert_eq!(detaches(&cell), [shown], "{slot_host_listed}");
    }
}

fn peer_outside_the_zone(attached: bool) -> (Cell, Host, (VolumeId, u32), u64) {
    let (mut cell, candidate, entry, _) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    if attached {
        let own = instance(candidate.get());
        cell.fixture.world.attach(volume(1), own);
    }
    let mut listing = cell.fixture.listing.clone().unwrap();
    let row = listing.hosts.iter_mut().find(|row| row.host == candidate);
    row.unwrap().placement.zone = Zone(2);
    cell.fixture.listing = Some(listing);
    cell.restart();
    let restarted = cell.now_us;
    for _ in 0..3 {
        let (survey, _) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        assert!(view.directory.host(candidate).is_some());
        assert!(view.directory.zone_hosts().all(|row| row.host != candidate));
    }
    (cell, candidate, entry, restarted)
}

#[test]
fn an_end_binds_an_unbound_entry_by_the_row_of_a_host_the_directory_places_in_another_zone() {
    let (mut cell, candidate, entry, restarted) = peer_outside_the_zone(true);
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let own = instance(candidate.get());
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    loop {
        let at = cell.now_us;
        assert!(at - restarted < stuck_us + 50 * S, "{at}");
        let (survey, outcomes) = cell.tick();
        let plan = survey.plan();
        assert_eq!(plan.refused, [], "{at}");
        if plan.steps.contains(&end) {
            let ran = outcomes.iter().find(|outcome| outcome.step == end);
            let ran = ran.map(|outcome| (outcome.verdict, outcome.reclaim));
            let ended = Some((Verdict::Advance, Some(Reclaim::Ended)));
            assert_eq!(ran, ended, "{at}");
            break;
        }
    }
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Ended, Some(own)));
}

#[test]
fn a_first_record_binds_an_unbound_entry_by_the_row_of_a_host_the_directory_places_in_another_zone()
{
    for attached in [true, false] {
        let (mut cell, candidate, entry, _) = peer_outside_the_zone(attached);
        let own = instance(candidate.get());
        let mut census = reconciler_client(cell.store());
        let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
        census.replace(&read, Census::empty(ZONE)).unwrap();
        cell.tick();
        let fresh = slot(&cell, 1).unwrap().host;
        assert_ne!(fresh, candidate);
        let before = cell.volume(1);
        let unbound = before.event(entry.1).unwrap();
        assert_eq!((unbound.kind, unbound.instance), (EventKind::Attach, None));
        let (survey, outcomes) = cell.tick();
        let plan = survey.plan();
        assert!(!parked(&survey, 1), "{attached}: {:?}", plan.shards);
        assert_eq!(recorded(&outcomes, 1), [Verdict::Advance], "{attached}");
        let held = cell.volume(1);
        let event = held.event(entry.1).unwrap();
        let bound = (EventKind::Attach, Some(own));
        assert_eq!((event.kind, event.instance), bound, "{attached}");
        assert!(held.live(fresh).is_some(), "{attached}");
    }
}

#[test]
fn a_first_record_that_no_directory_row_can_fill_parks_its_slot_with_no_unit_and_no_record() {
    let (mut cell, candidate, entry, _) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let listing = cell.fixture.listing.as_mut().unwrap();
    listing.hosts.retain(|row| row.host != candidate);
    cell.restart();
    for _ in 0..3 {
        cell.tick();
    }
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
    cell.tick();
    let fresh = slot(&cell, 1).unwrap().host;
    assert_ne!(fresh, candidate);
    let before = cell.volume(1);
    let unbound = before.event(entry.1).unwrap();
    assert_eq!((unbound.kind, unbound.instance), (EventKind::Attach, None));
    for _ in 0..5 {
        let (survey, outcomes) = cell.tick();
        assert!(parked(&survey, 1), "{:?}", survey.plan().shards);
        assert_eq!(recorded(&outcomes, 1), [Verdict::Alarm(Reason::Binding)]);
        assert_eq!(cell.volume(1), before);
    }
}

fn stuck_beside_an_unnamed_shard() -> (Cell, Host, Step) {
    stuck_beside_unnamed_shards(2)
}

/// Shard 1 holds a stuck entry that binds no instance, and each shard from 2 to `shards` names no standby and
/// holds no census entry, under one write a tick.
fn stuck_beside_unnamed_shards(shards: u32) -> (Cell, Host, Step) {
    let mut config = config_of(8);
    config.attach_stuck_us = 600 * S;
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, shards, true, config.validate().unwrap());
    cell.run_until(200, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let candidate = hosts_of(&cell.volume(1))[1];
    rebind(&cell, candidate, None);
    cell.run_until(600, |cell| {
        (2..=shards).all(|number| cell.shard(number).standby.is_some())
    });
    let entry = (volume(1), cell.volume(1).live(candidate).unwrap());
    let stuck = |cell: &mut Cell| {
        let survey = cell.survey();
        let stuck = cell.zone.stuck(survey.observation(), cell.now_us);
        stuck.contains(&entry)
    };
    for _ in 0..100 {
        if stuck(&mut cell) {
            break;
        }
        cell.tick();
    }
    assert!(stuck(&mut cell));
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
    for number in 2..=shards {
        plant_shard(&cell, number, |record| record.standby = None);
    }
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    (cell, candidate, end)
}

fn reserved_second(outcomes: &[Outcome]) -> Option<Verdict> {
    reserved(outcomes, 2)
}

fn reserved(outcomes: &[Outcome], number: u32) -> Option<Verdict> {
    let reserving = |outcome: &&Outcome| matches!(outcome.step, Step::Reserve { shard: of, .. } if of == shard(number));
    outcomes
        .iter()
        .find(reserving)
        .map(|outcome| outcome.verdict)
}

#[test]
fn an_end_that_writes_nothing_returns_one_write_and_no_second() {
    let one_write = |cell: &mut Cell,
                     survey: &Survey,
                     end: Step,
                     verdict: Verdict,
                     order: [u32; 2]| {
        let from = cell.fixture.world.events().len();
        let outcomes = cell.actuate(survey);
        assert_eq!(
            writes(cell, from),
            [Key::Standbys(ZONE)],
            "{verdict:?}: the actuation's write requests at one write per tick, the census write of the \
             reservation that takes the write the end returned: {outcomes:?}"
        );
        let found = outcomes.iter().find(|outcome| outcome.step == end);
        let found = found.map(|outcome| (outcome.verdict, outcome.reclaim));
        assert_eq!(found, Some((verdict, None)), "{outcomes:?}");
        let reservations = order.map(|number| reserved(&outcomes, number));
        assert_eq!(
            reservations,
            [Some(Verdict::Advance), Some(Verdict::Wait(Reason::Budget))],
            "{verdict:?}: the reservations of the shards {order:?}, in the plan's order: {outcomes:?}"
        );
    };
    let (mut unlisted, _, end) = stuck_beside_unnamed_shards(3);
    let mut rows = unlisted.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == volume(1)).unwrap();
    row.attachments.push(String::new());
    let survey = unlisted.survey();
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    one_write(
        &mut unlisted,
        &survey,
        end,
        Verdict::Wait(Reason::Unlisted),
        [2, 3],
    );

    let (mut moved, candidate, end) = stuck_beside_unnamed_shards(3);
    let roles = |number: u32| [Some(moved.shard(number).owner), moved.shard(number).standby];
    let taken: Vec<Host> = (1..=3).flat_map(roles).flatten().collect();
    let mut hosts = (1..=8).rev().map(host);
    let third = hosts.find(|host| *host != candidate && !taken.contains(host));
    let third = third.unwrap();
    plant_volume(&moved, 1, |held| {
        held.events.push(AttachmentEvent {
            seq: held.next,
            kind: EventKind::Ended,
            host: third,
            era: ERA,
            instance: Some(instance(third.get())),
        });
        held.next += 1;
    });
    moved.fixture.world.attach(volume(1), instance(third.get()));
    let survey = moved.survey();
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    plant_volume(&moved, 1, |held| {
        held.events.last_mut().unwrap().kind = EventKind::Gone;
    });
    one_write(
        &mut moved,
        &survey,
        end,
        Verdict::Alarm(Reason::Binding),
        [2, 3],
    );

    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let bounds = config.validate().unwrap();
    let (silent_us, tick_us) = (bounds.silent_us(), bounds.config().tick_us);
    let mut late = Cell::with(8, 3, true, bounds);
    late.fixture.waiting = true;
    late.run_until(600, |cell| {
        (1..=3).all(|number| {
            let named = cell.shard(number).standby;
            named.is_some_and(|named| cell.volume(number).enrolled(named).is_some())
        })
    });
    let (owner, standby) = (late.shard(1).owner, late.shard(1).standby.unwrap());
    let mut census = reconciler_client(late.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
    for number in 2..=3 {
        plant_shard(&late, number, |record| record.standby = None);
    }
    let entry = super::takeover_fence::nomination(&late, Some(silent_us - tick_us / 2));
    let survey = late.survey_of(|number| match number == standby.get() {
        true => vec![entry],
        false => Vec::new(),
    });
    let end = Step::End {
        shard: shard(1),
        host: owner,
        fenced: true,
    };
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    late.stall_us = Some(tick_us);
    one_write(
        &mut late,
        &survey,
        end,
        Verdict::Wait(Reason::Overrun),
        [3, 2],
    );
}

#[test]
fn an_end_that_waits_unlisted_leaves_the_ticks_one_write_to_another_shard_s_reservation() {
    let (mut cell, _, end) = stuck_beside_an_unnamed_shard();
    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == volume(1)).unwrap();
    row.attachments.push(String::new());
    let before = cell.volume(1);
    let (survey, outcomes) = cell.tick();
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    let waited = outcomes.iter().find(|outcome| outcome.step == end);
    let waited = waited.map(|outcome| (outcome.verdict, outcome.reclaim));
    assert_eq!(waited, Some((Verdict::Wait(Reason::Unlisted), None)));
    assert_eq!(
        reserved_second(&outcomes),
        Some(Verdict::Advance),
        "{outcomes:?}"
    );
    assert_eq!(cell.volume(1), before);
}

#[test]
fn an_end_step_refused_over_a_record_that_moved_behind_its_survey_returns_its_write() {
    let (mut cell, candidate, end) = stuck_beside_an_unnamed_shard();
    let taken = [cell.shard(1).owner, cell.shard(2).owner, candidate];
    let named = cell.shard(2).standby;
    let mut hosts = (1..=8).rev().map(host);
    let third = hosts.find(|host| !taken.contains(host) && named != Some(*host));
    let third = third.unwrap();
    plant_volume(&cell, 1, |held| {
        held.events.push(AttachmentEvent {
            seq: held.next,
            kind: EventKind::Ended,
            host: third,
            era: ERA,
            instance: Some(instance(third.get())),
        });
        held.next += 1;
    });
    cell.fixture.world.attach(volume(1), instance(third.get()));
    let survey = cell.survey();
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    plant_volume(&cell, 1, |held| {
        held.events.last_mut().unwrap().kind = EventKind::Gone;
    });
    let before = cell.volume(1);
    let outcomes = cell.actuate(&survey);
    let found = outcomes.iter().find(|outcome| outcome.step == end);
    let found = found.map(|outcome| (outcome.verdict, outcome.reclaim));
    assert_eq!(found, REFUSED, "{outcomes:?}");
    assert_eq!(
        reserved_second(&outcomes),
        Some(Verdict::Advance),
        "{outcomes:?}"
    );
    assert_eq!(cell.volume(1), before);
}

#[test]
fn a_slot_whose_end_the_plan_refuses_takes_no_attach_and_moves_to_another_host_at_its_bound() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    config.enroll_inflight_max = 1;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    cell.run_until(100, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let candidate = hosts_of(&cell.volume(1))[1];
    rebind(&cell, candidate, None);
    let own = contradict(&mut cell, candidate);
    cell.restart();
    let restarted = cell.now_us;
    let of_candidate = |held: &VolumeRecord| {
        let entry = held
            .live(candidate)
            .and_then(|seq| held.event(seq).cloned());
        let pair = held.pairs.iter().find(|pair| pair.host == candidate);
        (entry, pair.cloned())
    };
    let before = of_candidate(&cell.volume(1));
    assert!(before.0.is_some());
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let attaching = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == candidate);
    let unit = |survey: &Survey| {
        let mut rows = survey.plan().shards.iter();
        rows.find(|row| row.shard == shard(1)).unwrap().unit
    };
    while cell.now_us - restarted < stuck_us + 300 * S {
        let at = cell.now_us;
        let kept = slot(&cell, 1).map(|slot| slot.host) == Some(candidate);
        let (survey, outcomes) = cell.tick();
        let plan = survey.plan();
        assert!(plan.inflight <= 1, "{at}: {:?}", plan.shards);
        if at - restarted >= stuck_us {
            assert_eq!(plan.refused, [end], "{at}");
            assert!(!plan.steps.iter().any(attaching), "{at}: {:?}", plan.steps);
            assert!(
                !kept || unit(&survey) == Unit::Absent,
                "{at}: {:?}",
                plan.shards
            );
            let ran = outcomes.iter().find(|outcome| outcome.step == end);
            let ran = ran.map(|outcome| (outcome.verdict, outcome.reclaim));
            assert_eq!(ran, REFUSED, "{at}");
        }
    }
    assert!(cell.shard(2).standby.is_some());
    let moved = slot(&cell, 1).map(|slot| slot.host);
    assert!(moved.is_some_and(|host| host != candidate), "{moved:?}");
    assert_eq!(of_candidate(&cell.volume(1)), before);

    cell.fixture.world.detach(volume(1), own);
    let (survey, outcomes) = cell.tick();
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    let ran = outcomes.iter().find(|outcome| outcome.step == end);
    let ran = ran.map(|outcome| (outcome.verdict, outcome.reclaim));
    assert_eq!(ran, Some((Verdict::Advance, Some(Reclaim::Ended))));
}

fn waiting_end_holds_no_unit(third: bool) {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    config.enroll_inflight_max = 1;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    cell.run_until(100, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let candidate = hosts_of(&cell.volume(1))[1];
    rebind(&cell, candidate, None);
    if third {
        let other = plant_entry_of(&cell, EventKind::Attach, host(7));
        cell.fixture.world.attach(volume(1), instance(other.get()));
        cell.tick();
        assert!(cell.volume(1).enrolled(other).is_some());
    }
    assert_eq!(cell.shard(2).standby, None);
    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == volume(1)).unwrap();
    row.attachments.push(String::new());
    let started = cell.now_us;
    let before = cell.volume(1);
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let unit = |survey: &Survey| {
        let mut rows = survey.plan().shards.iter();
        rows.find(|row| row.shard == shard(1)).unwrap().unit
    };
    let reserving =
        |step: &Step| matches!(step, Step::Reserve { shard: of, .. } if *of == shard(1));
    let mut waits = 0;
    while cell.now_us - started < stuck_us + 300 * S {
        let at = cell.now_us;
        let moved = slot(&cell, 1).map(|slot| slot.host) != Some(candidate);
        let (survey, outcomes) = cell.tick();
        let view = survey.observation().zone.as_ref().unwrap();
        assert!(view.listing(volume(1)).is_none(), "{at}");
        let plan = survey.plan();
        assert!(plan.inflight <= 1, "{at}: {:?}", plan.shards);
        if plan.steps.contains(&end) {
            let ran = outcomes.iter().find(|outcome| outcome.step == end);
            let ran = ran.map(|outcome| (outcome.verdict, outcome.reclaim));
            assert_eq!(ran, Some((Verdict::Wait(Reason::Unlisted), None)), "{at}");
            let failed = survey.failed().contains(&(shard(1), candidate));
            let waits_unit = unit(&survey) == Unit::Absent && !plan.steps.iter().any(reserving);
            let held = moved || failed || waits_unit;
            assert!(held, "{at}: {:?} {:?}", plan.shards, plan.steps);
            waits += 1;
        }
    }
    assert!(waits > 20, "{waits}");
    assert!(cell.shard(2).standby.is_some(), "{third}");
    match third {
        true => {
            assert_eq!(slot(&cell, 1).map(|slot| slot.host), Some(host(7)));
            assert_eq!(cell.shard(1).standby, Some(host(7)));
        }
        false => {
            assert_eq!(cell.volume(1), before);
            assert_eq!(slot(&cell, 1).map(|slot| slot.host), Some(candidate));
        }
    }

    let mut rows = cell.fixture.world.volumes.iter_mut();
    let row = rows.find(|row| row.volume == volume(1)).unwrap();
    row.attachments.retain(|id| !id.is_empty());
    let (survey, outcomes) = cell.tick();
    assert!(survey.plan().steps.contains(&end), "{:?}", survey.plan());
    let ran = outcomes.iter().find(|outcome| outcome.step == end);
    let ran = ran.map(|outcome| (outcome.verdict, outcome.reclaim));
    assert_eq!(ran, Some((Verdict::Advance, Some(Reclaim::Ended))));
    assert_eq!(cell.shard(1).standby, third.then(|| host(7)));
}

#[test]
fn a_slot_whose_end_waits_for_an_unread_listing_holds_no_unit() {
    waiting_end_holds_no_unit(false);
    waiting_end_holds_no_unit(true);
}

#[test]
fn an_ended_entry_turns_gone_beside_an_end_that_the_listing_refuses() {
    release_beside(Refused::Contradicted);
}

#[test]
fn a_slot_is_reserved_beside_an_end_that_the_listing_refuses() {
    reserve_beside(Refused::Contradicted, 8);
}

fn no_capacity_end_beside(refused: Refused) {
    let (mut cell, _, end) = refused_end(refused, 8);
    let third = plant_entry(&cell, EventKind::Attach);
    assert_eq!(cell.volume(1).live_hosts().count(), MAX_ATTACHED);
    let at = cell.now_us;
    let (survey, outcomes) = cell.tick();
    let plan = survey.plan().shards[0];
    let closed = (ShardState::Closed, Some(Blocker::AttachClosed));
    assert_eq!((plan.state, plan.blocker), closed, "{refused:?}");
    let ends = |step: &&Step| matches!(step, Step::End { .. });
    let planned: Vec<&Step> = survey.plan().steps.iter().filter(ends).collect();
    assert!(planned.is_empty(), "{refused:?}: {planned:?}");
    assert!(cell.volume(1).live(third).is_some(), "{refused:?}");
    let seen: Vec<(u64, Outcome)> = outcomes.into_iter().map(|outcome| (at, outcome)).collect();
    assert_eq!(named(&seen, at, end), REFUSED, "{refused:?}");
}

#[test]
fn no_capacity_end_is_planned_beside_a_refused_end_of_a_host_the_directory_does_not_list() {
    no_capacity_end_beside(Refused::Unlisted);
}

#[test]
fn no_capacity_end_is_planned_beside_a_refused_end_whose_instance_another_entry_binds() {
    no_capacity_end_beside(Refused::Taken);
}

#[test]
fn no_capacity_end_is_planned_beside_an_end_that_the_listing_refuses() {
    no_capacity_end_beside(Refused::Contradicted);
}

/// `Plan::refused` names the stuck entries whose end has no instance to bind by rising shard number and, within
/// a shard, by attach in entry order. On shard 1 two hosts outside the record's roles hold live entries
/// that bind no instance, the higher-numbered host's entry ahead of the lower's; on shard 2 a third host holds
/// one. The directory lists none of the three hosts, so no end has an instance to bind, and the context names
/// the three entries stuck. The plan holds no `End` step, and its list reads shard 1's two entries in entry
/// order, then shard 2's, each once.
#[test]
fn the_plan_names_its_refused_ends_by_shard_and_then_by_entry() {
    let mut cell = Cell::new(8, 2);
    let roles = [cell.shard(1), cell.shard(2)];
    let outside = |third: &Host| {
        (roles.iter()).all(|record| record.owner != *third && record.standby != Some(*third))
    };
    let free: Vec<Host> = (1..=8).map(host).filter(outside).collect();
    let (high, low, other) = (free[2], free[0], free[1]);
    let unbound = |number: u32, third: Host| {
        let mut seq = 0;
        plant_volume(&cell, number, |held| {
            seq = held.next;
            held.events.push(AttachmentEvent {
                seq,
                kind: EventKind::Attach,
                host: third,
                era: ERA,
                instance: None,
            });
            held.next += 1;
        });
        (volume(number), seq)
    };
    let entries = [unbound(1, high), unbound(1, low), unbound(2, other)];
    let mut listing = cell.fixture.listing.clone().unwrap();
    (listing.hosts).retain(|listed| ![high, low, other].contains(&listed.host));
    cell.fixture.listing = Some(listing);
    cell.silent.extend([high, low, other].map(Host::get));
    let observation = cell.survey().observation().clone();
    let stuck: BTreeSet<(VolumeId, u32)> = entries.into_iter().collect();
    let (starts, none, withheld) = (BTreeMap::new(), BTreeSet::new(), BTreeMap::new());
    let context = Context {
        bounds: &cell.bounds,
        now_us: cell.now_us,
        tick: 1,
        warming: false,
        starts: &starts,
        exposure: &Exposure::default(),
        stuck: &stuck,
        overdue: &none,
        silent: &BTreeSet::new(),
        orphaned: &BTreeSet::new(),
        due: &BTreeSet::new(),
        slots: &Slots::default(),
        units: &[],
        withheld: &withheld,
        unissued: &BTreeMap::new(),
        debts: &Debts::default(),
        moving: &Moves::NONE,
        unproven: &BTreeSet::new(),
        lapsed: &BTreeSet::new(),
        kept: &BTreeSet::new(),
        replacing: &BTreeSet::new(),
        stalled: &BTreeSet::new(),
        fenced: &BTreeSet::new(),
        taking: &BTreeSet::new(),
    };
    let planned = plan(&observation, &context);
    let end = |number: u32, host: Host| Step::End {
        shard: shard(number),
        host,
        fenced: false,
    };
    assert_eq!(planned.refused, [end(1, high), end(1, low), end(2, other)]);
    let ends = |step: &Step| matches!(step, Step::End { .. });
    assert!(!planned.steps.iter().any(ends), "{:?}", planned.steps);
}

/// The end step keeps its own refusal for a plan that hands it an entry with no instance to bind, which the
/// planner never does. In each scene of [`refused_end`] a survey's plan takes the candidate's `End` as its first
/// step: the step alarms `Binding` with no reclaim and writes nothing, and, as after any step's alarm, the
/// shard's reservation behind it waits `Moved`.
#[test]
fn an_end_step_handed_an_entry_with_no_instance_to_bind_alarms_and_writes_nothing() {
    for refused in [Refused::Unlisted, Refused::Taken, Refused::Contradicted] {
        let (mut cell, _, end) = refused_end(refused, 8);
        let before = cell.volume(1);
        let mut survey = cell.survey();
        assert_eq!(survey.plan().refused, [end], "{refused:?}");
        survey.edit().plan.refused.clear();
        survey.edit().plan.steps.insert(0, end);
        let outcomes = cell.actuate(&survey);
        let alarm = Verdict::Alarm(Reason::Binding);
        assert_eq!(
            (outcomes[0].step, outcomes[0].verdict, outcomes[0].reclaim),
            (end, alarm, None),
            "{refused:?}"
        );
        let reserve = |step: &Step| matches!(step, Step::Reserve { .. });
        let reserved = outcomes.iter().find(|outcome| reserve(&outcome.step));
        let reserved = reserved.map(|outcome| outcome.verdict);
        assert_eq!(reserved, Some(Verdict::Wait(Reason::Moved)), "{refused:?}");
        assert_eq!(cell.volume(1), before, "{refused:?}");
    }
}

/// Under warm-up the plan withholds the line of a refused end with every step. In the scene of
/// [`unrequestable_slot_host`] the candidate's entry binds no instance and a new loop's directory leaves the
/// candidate out. The new loop's volume listings fail, so it stays under warm-up past `attach_stuck_us`: the entry
/// is in the stuck set from the bound on, and still every tick's plan holds no step and no refused `End`, its
/// outcomes hold no `Alarm(Binding)`, and its status reads `holds.warm_up`. The first tick whose listings read
/// stands outside warm-up and reports `Alarm(Binding)` on an `End` of the candidate, with no step for it.
#[test]
fn a_plan_under_warm_up_withholds_a_refused_end_and_the_first_tick_outside_it_reports_the_alarm() {
    let (mut cell, candidate, entry, _) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let mut listing = cell.fixture.listing.clone().unwrap();
    listing.hosts.retain(|listed| listed.host != candidate);
    cell.fixture.listing = Some(listing);
    cell.silent.push(candidate.get());
    cell.fixture.world.faults.volumes = true;
    cell.restart();
    let restarted = cell.now_us;
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let alarm = Verdict::Alarm(Reason::Binding);
    let mut stuck_ticks = 0;
    while cell.now_us - restarted < stuck_us + 50 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        assert!(survey.plan().holds.warm_up, "{at}");
        assert!(survey.status().holds.warm_up, "{at}");
        assert!(survey.plan().steps.is_empty(), "{at}");
        assert!(survey.plan().refused.is_empty(), "{at}");
        assert!(!outcomes.iter().any(|outcome| outcome.verdict == alarm));
        let stuck = cell.zone.stuck(survey.observation(), at);
        stuck_ticks += usize::from(stuck.contains(&entry));
    }
    assert_eq!(stuck_ticks, 5);

    cell.fixture.world.faults.volumes = false;
    let (survey, outcomes) = cell.tick();
    assert!(!survey.plan().holds.warm_up);
    assert!(!survey.plan().steps.contains(&end));
    assert_eq!(survey.plan().refused, [end]);
    let refused = outcomes.iter().find(|outcome| outcome.step == end);
    let refused = refused.map(|outcome| (outcome.verdict, outcome.reclaim));
    assert_eq!(refused, REFUSED);
}

/// An end binds the instance the admitted survey's directory lists for the host.
/// At the attach-stuck bound, the survey plans an end for the candidate's unbound entry.
/// Because the candidate enters `Draining` after the survey plans the end,
/// `actuate` returns `Discard::Superseded`.
/// The next survey's end binds the candidate's instance.
#[test]
fn a_survey_that_plans_an_end_is_refused_behind_a_drain_of_its_host_and_the_next_survey_s_end_binds()
 {
    let (mut cell, candidate, entry, sighted_us) =
        unrequestable_slot_host(|cell, candidate| rebind(cell, candidate, None));
    let stuck_us = cell.bounds.config().attach_stuck_us;
    while cell.now_us - sighted_us < stuck_us {
        cell.tick();
    }
    let end = Step::End {
        shard: shard(1),
        host: candidate,
        fenced: false,
    };
    let before = cell.volume(1);
    let survey = cell.survey();
    assert!(
        survey.plan().steps.contains(&end),
        "{:?}",
        survey.plan().steps
    );
    cell.drain(candidate);
    let later = cell.fixture.directory();
    let observed = (cell.zone).observe(Ok(later), &mut cell.fixture.world, cell.now_us);
    let view = observed.zone.as_ref().unwrap();
    let row = view.directory.host(candidate).unwrap();
    let draining = crate::failover::zone_loop::directory::DirectoryState::Draining;
    assert_eq!(row.state, draining);
    let gate = StandbyGate::qualified();
    let world = &mut cell.fixture.world;
    let refused = cell.zone.actuate(&gate, &survey, cell.now_us, world);
    assert_eq!(refused.err(), Some(Discard::Superseded));
    assert_eq!(cell.volume(1), before);
    cell.after_actuate();

    let (_, outcomes) = cell.tick();
    let ended = outcomes.iter().find(|outcome| outcome.step == end).unwrap();
    assert_eq!(
        (ended.verdict, ended.reclaim),
        (Verdict::Advance, Some(Reclaim::Ended))
    );
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    let own = Some(instance(candidate.get()));
    assert_eq!((event.kind, event.instance), (EventKind::Ended, own));
}

/// An ended entry that names no instance, which a stored volume record can hold though no end leaves one, is read by
/// the plan's detach and release and by the slot rule, and none of them acts on an instance it does not name.
/// The candidate of [`recorded_slot_host`] holds such an entry: the plan plans no detach and no release of it on
/// any tick, the entry stays ended with no instance and never turns gone, its host's own entry closes its
/// attach (`Closed::OwnEntry`), so the census slot moves and another host becomes the shard's standby.
#[test]
fn an_ended_entry_that_names_no_instance_takes_no_detach_and_no_release_and_its_slot_moves() {
    use crate::failover::standbys::Closed;

    let (mut cell, candidate, entry) = recorded_slot_host();
    plant_volume(&cell, 1, |held| {
        let event = held.events.iter_mut().find(|event| event.seq == entry.1);
        let event = event.unwrap();
        (event.kind, event.instance) = (EventKind::Ended, None);
    });
    let seen = run(&mut cell, 100, |cell| cell.shard(1).standby.is_some());
    for _ in 0..40 {
        cell.tick();
    }
    assert!(reclaims_of(&seen, candidate).is_empty(), "{seen:?}");
    let unwinds = |step: &Step| matches!(step, Step::Detach { .. } | Step::ReleaseAttach { .. });
    assert!(!seen.iter().any(|(_, outcome)| unwinds(&outcome.step)));
    assert!(detaches(&cell).is_empty());
    let held = cell.volume(1);
    let event = held.event(entry.1).unwrap();
    assert_eq!((event.kind, event.instance), (EventKind::Ended, None));
    let closed = Closed::of(&held, candidate, cell.bounds.bounds());
    assert_eq!(closed, Some(Closed::OwnEntry));
    let standby = cell.shard(1).standby;
    assert!(standby.is_some_and(|named| named != candidate));
    assert_eq!(Some(slot_host(&cell)), standby);
}

/// A sighted entry of a slot host waits for its first attach request through the operator hold: one survey's row
/// shows the candidate's instance, which starts the entry's sighting, the next readable listing omits it, which
/// ends the sighting, and the hold stands for twice `attach_stuck_us`. The plan ends nothing under the hold, and
/// the attach request goes out on the tick the hold ends.
#[test]
fn a_sighted_slot_entry_under_the_operator_hold_keeps_its_slot_and_attaches_after_it() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let candidate = hosts_of(&cell.volume(1))[1];
    assert!(cell.attach_calls().is_empty());
    let hold = |cell: &mut Cell, on: bool| {
        let mut held = cell.fixture.listing.clone().unwrap();
        held.version += 1;
        held.zone_hold = on;
        cell.fixture.listing = Some(held);
    };
    hold(&mut cell, true);
    let held_at = cell.now_us;
    let entry = (volume(1), cell.volume(1).live(candidate).unwrap());
    cell.unenrolled.push(candidate.get());
    (cell.fixture.world).attach(volume(1), instance(candidate.get()));
    cell.tick();
    (cell.fixture.world).detach(volume(1), instance(candidate.get()));
    cell.unenrolled.clear();
    assert!(cell.zone.sighted.contains_key(&entry));
    let mut seen = Vec::new();
    while cell.now_us - held_at < 2 * stuck_us {
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes);
    }
    let ended = |outcome: &Outcome| outcome.reclaim == Some(Reclaim::Ended);
    assert!(!seen.iter().any(ended), "{seen:?}");
    assert!(cell.attach_calls().is_empty());
    assert!(cell.volume(1).live(candidate).is_some());
    hold(&mut cell, false);
    cell.tick();
    let requested = [(volume(1), instance(candidate.get()))];
    assert_eq!(cell.attach_calls(), requested);
    cell.clean();
}

/// A survey that reads no zone view touches no clock: the sighting of an entry outside the record's roles with no
/// census slot keeps its age through a survey whose directory read fails, and the entry is ended `attach_stuck_us`
/// after its first sighting all the same.
#[test]
fn a_survey_with_no_zone_view_keeps_every_clock() {
    use crate::failover::zone_loop::sources::Unreachable;

    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let third = record_third(&cell);
    let sighted = cell.now_us;
    cell.tick();
    let clocks = cell.zone.sighted.clone();
    assert!(!clocks.is_empty());
    let unread = (cell.zone).survey(Err(Unreachable), &mut cell.fixture.world, cell.now_us);
    assert!(unread.observation().zone.is_err());
    assert_eq!(cell.zone.sighted, clocks);
    cell.now_us += 10 * S;
    let seen = run(&mut cell, 100, |cell| cell.volume(1).ended(third));
    let ended = reclaims_of(&seen, third);
    assert_eq!(kinds(&ended)[0], Reclaim::Ended);
    assert_eq!(ended[0].0 - sighted, stuck_us, "{ended:?}");
    cell.clean();
}

#[test]
fn an_attached_host_that_never_enrolls_is_ended_enroll_stuck_us_after_its_first_listing_and_its_slot_moves()
 {
    for blink in [false, true] {
        let mut config = config_of(8);
        config.attach_stuck_us = 3_600 * S;
        config.enroll_stuck_us = 120 * S;
        let enroll_us = config.enroll_stuck_us;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
        let stuck = hosts_of(&cell.volume(1))[1];
        cell.unenrolled.push(stuck.get());
        let listed = instance(stuck.get()).as_str().to_owned();
        let active = cell.shard(1).active;
        let (mut first, mut shown, mut ended) = (None, None, None);
        for _ in 0..100 {
            let at = cell.now_us;
            if blink && first.is_some_and(|first| at == first + 60 * S) {
                cell.fixture.world.detach(active, instance(stuck.get()));
            }
            let (survey, outcomes) = cell.tick();
            let view = survey.observation().zone.as_ref().unwrap();
            let lists = view
                .listing(active)
                .is_some_and(|ids| ids.contains(&listed));
            match (lists, shown) {
                (true, None) => shown = Some(at),
                (false, _) => shown = None,
                (true, Some(_)) => {}
            }
            first = first.or(shown);
            let ends = outcomes.iter().any(|outcome| {
                matches!(outcome.step, Step::End { host, .. } if host == stuck)
                    && outcome.reclaim == Some(Reclaim::Ended)
            });
            if ends {
                ended = Some(at);
                break;
            }
            assert_eq!(cell.volume(1).enrolled(stuck), None);
            let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
            let held = slot.map(|slot| slot.host);
            assert_eq!(held, Some(stuck), "the slot stays before the bound");
        }
        let (first, shown, ended) = (first.unwrap(), shown.unwrap(), ended.unwrap());
        assert_eq!(ended - shown, enroll_us, "blink {blink}");
        assert_eq!(ended - first > enroll_us, blink, "blink {blink}");
        cell.run_until(60, |cell| cell.shard(1).standby.is_some());
        assert_ne!(cell.shard(1).standby, Some(stuck));
        cell.clean();
    }
}

/// A slot host whose live, unenrolled entry has a key that a recorded pair holds takes no attach request: the plan
/// reads the shard closed, the survey starts the entry's stuck clock at its first sighting, and `attach_stuck_us`
/// later the plan ends the entry and the slot moves to another host.
#[test]
fn a_slot_host_whose_entry_key_a_recorded_pair_holds_takes_no_attach_and_is_ended_attach_stuck_us_after_its_first_sighting()
 {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    config.enroll_stuck_us = 3_600 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.drops = false;
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    assert_eq!(cell.volume(1).enrolled(stuck), None);
    assert!(
        !cell
            .listed(1)
            .contains(&instance(stuck.get()).as_str().to_owned())
    );
    plant_volume(&cell, 1, |held| {
        let taken = attachment_key(held.live(stuck).unwrap()).unwrap();
        let other = held.push(EventKind::Attach, host(9), ERA).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == other);
        let entry = entry.unwrap();
        entry.kind = EventKind::Ended;
        entry.instance = Some(instance(9));
        let pair = Pair {
            key: taken,
            ..crate::failover::evidence_tests::pair(9, 1, 1)
        };
        held.pairs.push(RecordedPair {
            host: host(9),
            attach: other,
            pair,
            limits: None,
        });
    });
    let calls = cell.attach_calls().len();
    let first = cell.now_us;
    let mut ended = None;
    for _ in 0..100 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let ends = outcomes.iter().any(|outcome| {
            matches!(outcome.step, Step::End { host, .. } if host == stuck)
                && outcome.reclaim == Some(Reclaim::Ended)
        });
        if ends {
            ended = Some(at);
            break;
        }
        let plan = survey
            .plan()
            .shards
            .iter()
            .find(|plan| plan.shard == shard(1));
        let plan = plan.map(|plan| (plan.state, plan.blocker));
        assert_eq!(
            plan,
            Some((ShardState::Closed, Some(Blocker::AttachClosed)))
        );
        let attaching = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == stuck);
        assert!(
            !survey.plan().steps.iter().any(attaching),
            "{:?}",
            survey.plan().steps
        );
        let slot = census_of(cell.store()).and_then(|census| census.slot(shard(1)));
        assert_eq!(
            slot.map(|slot| slot.host),
            Some(stuck),
            "the slot stays before the bound"
        );
    }
    assert_eq!(ended.map(|ended| ended - first), Some(stuck_us));
    let requested = cell.attach_calls()[calls..].to_vec();
    assert!(
        !requested.iter().any(|(_, id)| *id == instance(stuck.get())),
        "{requested:?}"
    );
    cell.run_until(60, |cell| cell.shard(1).standby.is_some());
    assert_ne!(cell.shard(1).standby, Some(stuck));
    cell.clean();
}

#[test]
fn a_settling_release_leaves_the_write_budget_to_another_shards_end() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    let mut placed = cell.fixture.listing.clone().unwrap();
    for entry in &mut placed.hosts {
        let owner = matches!(entry.host.get(), 2 | 3);
        entry.placement.partition = Partition(if owner { 7 } else { entry.host.get() as u32 });
    }
    cell.fixture.listing = Some(placed);
    cell.run_until(120, |cell| cell.designated());
    let (first, second) = (
        cell.shard(1).standby.unwrap(),
        cell.shard(2).standby.unwrap(),
    );
    assert_ne!(first, second);
    assert!(first != cell.shard(2).owner && second != cell.shard(1).owner);
    cell.lose(first.get());
    let settling = |seen: &[Outcome]| {
        seen.iter().any(|outcome| {
            matches!(outcome.step, Step::ReleaseAttach { host, .. } if host == first)
                && outcome.verdict == Verdict::Wait(Reason::Settling)
        })
    };
    let mut waited = false;
    for _ in 0..100 {
        let (_, outcomes) = cell.tick();
        if settling(&outcomes) {
            waited = true;
            break;
        }
    }
    assert!(waited);
    cell.lose(second.get());
    let seen = run(&mut cell, 200, |cell| cell.volume(2).ended(second));
    assert!(!gone(&cell, 1, first), "{seen:?}");
}

#[test]
fn a_sighting_in_a_survey_with_no_actuation_restarts_the_release_pair() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    cell.run_until(300, |cell| !cell.zone.clean.is_empty());
    let settle = cell.bounds.config().detach_settle_us;
    cell.fixture.world.attach(volume(1), instance(lost.get()));
    drop(cell.survey());
    assert!(cell.zone.clean.is_empty());
    cell.now_us += 10 * S;
    cell.fixture.world.detach(volume(1), instance(lost.get()));
    let cleared = cell.now_us;
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, lost));
    let released = reclaims_of(&seen, lost).last().unwrap().0;
    assert!(released - cleared >= settle, "{released} {cleared}");
    cell.clean();
}

/// A survey whose directory omits the shard drops reclaim's kept listing of the shard's ended entry, also where the
/// loop actuates no survey of the gap: once the shard returns, the entry stays live until two settled listings
/// taken behind the return.
#[test]
fn a_directory_that_omits_the_shard_drops_the_kept_listing_and_the_release_waits_behind_the_return()
{
    use super::replace::list_shard_1;
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    cell.run_until(300, |cell| !cell.zone.clean.is_empty());
    let settle = cell.bounds.config().detach_settle_us;
    list_shard_1(&mut cell, false);
    drop(cell.survey());
    assert!(cell.zone.clean.is_empty(), "the omitting survey");
    assert!(!gone(&cell, 1, lost));
    cell.now_us += 10 * S;
    list_shard_1(&mut cell, true);
    let returned = cell.now_us;
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, lost));
    let released = reclaims_of(&seen, lost).last().unwrap().0;
    assert!(released - returned >= settle, "{released} {returned}");
    cell.clean();
}

/// A survey listing that omits the ended instance and holds an identifier that is no instance ID is kept for no
/// release: the plan holds no release step and the loop keeps no listing while the identifier is listed, and the
/// entry is released two settled listings after the identifier leaves.
#[test]
fn a_listing_with_an_unreadable_identifier_is_kept_for_no_release() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    run(&mut cell, 200, |cell| !detaches(cell).is_empty());
    let unreadable = |cell: &mut Cell, listed: bool| {
        let mut rows = cell.fixture.world.volumes.iter_mut();
        let row = rows.find(|row| row.volume == volume(1)).unwrap();
        row.attachments.retain(|id| id != "i-unreadable");
        if listed {
            row.attachments.push("i-unreadable".to_owned());
        }
    };
    unreadable(&mut cell, true);
    let (tick_us, settle_us) = {
        let config = cell.bounds.config();
        (config.tick_us, config.detach_settle_us)
    };
    let from = cell.now_us;
    while cell.now_us - from < 2 * (tick_us + 2 * settle_us) {
        let at = cell.now_us;
        let (survey, _) = cell.tick();
        assert!(!survey.plan().steps.iter().any(releasing), "{at}");
        assert!(cell.zone.clean.is_empty(), "{at}");
    }
    assert!(!gone(&cell, 1, lost));
    unreadable(&mut cell, false);
    let cleared = cell.now_us;
    let seen = run(&mut cell, 200, |cell| gone(cell, 1, lost));
    let released = reclaims_of(&seen, lost).last().unwrap().0;
    assert_eq!(released - cleared, tick_us + settle_us);
    cell.clean();
}

/// A malformed instance ID in a survey row or in the release step's own listing, and an empty one in a survey row,
/// drop the kept listing. The release then requires two new clean listings at least `detach_settle_us` apart.
#[test]
fn an_unreadable_identifier_between_the_two_clean_listings_restarts_the_release_pair() {
    let settle = config_of(6).detach_settle_us;
    let row = |entry: &'static str| {
        move |cell: &mut Cell| {
            let mut rows = cell.fixture.world.volumes.iter_mut();
            let row = rows.find(|row| row.volume == volume(1)).unwrap();
            row.attachments.push(entry.to_owned());
        }
    };
    let (malformed, empty) = (row("i-0BAD"), row(""));
    let own = |cell: &mut Cell| {
        let mut ids = cell.listed(1);
        ids.push("i-0BAD".to_owned());
        let scripted = std::iter::repeat_n(ids, 8).collect();
        cell.fixture
            .world
            .faults
            .listings
            .insert(volume(1), scripted);
    };
    let runs = [
        ("malformed", released_behind(malformed)),
        ("empty", released_behind(empty)),
        ("own", released_behind(own)),
    ];
    for (name, (cell, answered, released)) in runs {
        assert!(
            released >= answered + 10 * S + settle,
            "{name}: released {released}, the unread answer at {answered}"
        );
        cell.clean();
    }
}

#[test]
fn a_fresh_listing_with_an_unreadable_identifier_and_no_instance_makes_no_detach() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let mut planned = None;
    for _ in 0..200 {
        let survey = cell.survey();
        let detaching = (survey.plan().steps.iter())
            .any(|step| matches!(step, Step::Detach { host, .. } if *host == lost));
        if detaching {
            cell.fixture.world.detach(volume(1), instance(lost.get()));
            let mut rows = cell.fixture.world.volumes.iter_mut();
            let row = rows.find(|row| row.volume == volume(1)).unwrap();
            row.attachments.push(String::new());
            planned = Some(cell.actuate(&survey));
            break;
        }
        cell.actuate(&survey);
        cell.enroll_listed();
        cell.drop_ended_pairs();
        cell.now_us += 10 * S;
    }
    let outcomes = planned.unwrap();
    let detach = outcomes
        .iter()
        .find(|o| matches!(o.step, Step::Detach { .. }));
    let unlisted = (Verdict::Wait(Reason::Unlisted), None);
    assert_eq!(detach.map(|o| (o.verdict, o.reclaim)), Some(unlisted));
    assert!(detaches(&cell).is_empty());
}

fn ticks(cell: &mut Cell, ticks: usize) -> Vec<(u64, Outcome)> {
    let mut seen = Vec::new();
    for _ in 0..ticks {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes.into_iter().map(|outcome| (at, outcome)));
    }
    seen
}

fn released_behind(unread: impl FnOnce(&mut Cell)) -> (Cell, u64, u64) {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    run(&mut cell, 300, |cell| !cell.zone.clean.is_empty());
    let mut seen = ticks(&mut cell, 10);
    assert!(
        !cell.zone.clean.is_empty(),
        "ten clean listings keep the first one"
    );
    let snapshot = cell.fixture.world.volumes.clone();
    unread(&mut cell);
    let answered = cell.now_us;
    seen.extend(ticks(&mut cell, 1));
    let world = &mut cell.fixture.world;
    let read = world
        .faults
        .answers
        .values()
        .all(|queued| queued.is_empty());
    assert!(read, "the call reads every scripted answer");
    (world.faults.volumes, world.faults.sightings) = (false, Vec::new());
    world.faults.late = (false, false);
    world.faults.unlisted.clear();
    world.faults.listings.clear();
    world.faults.surveys.clear();
    world.faults.answers.clear();
    world.volumes = snapshot;
    assert!(!gone(&cell, 1, lost));
    seen.extend(run(&mut cell, 200, |cell| gone(cell, 1, lost)));
    let released = reclaims_of(&seen, lost).last().unwrap().0;
    (cell, answered, released)
}

/// A failed survey listing with no sighting, or the release step's `Unlisted` answer, drops the kept listing. The
/// release then requires two new clean listings at least `detach_settle_us` apart.
#[test]
fn an_unlisted_answer_between_the_two_clean_listings_restarts_the_release_pair() {
    let settle = config_of(6).detach_settle_us;
    let survey = |cell: &mut Cell| cell.fixture.world.faults.volumes = true;
    let late = |cell: &mut Cell| cell.fixture.world.faults.late.1 = true;
    let own = |cell: &mut Cell| {
        cell.fixture.world.faults.unlisted.insert(volume(1));
    };
    let runs = [
        ("survey", released_behind(survey)),
        ("late", released_behind(late)),
        ("own", released_behind(own)),
    ];
    for (name, (cell, answered, released)) in runs {
        assert!(
            released >= answered + 10 * S + settle,
            "{name}: released {released}, the unread answer at {answered}"
        );
        cell.clean();
    }
}

/// A whole survey listing that omits the volume's row or supplies another zone's rows counts as an unread answer
/// for the volume: it drops the kept listing, and the release follows two new clean listings at least
/// `detach_settle_us` apart.
#[test]
fn a_whole_listing_that_omits_the_volume_between_the_two_clean_listings_restarts_the_release_pair()
{
    let settle = config_of(6).detach_settle_us;
    let omitted = |cell: &mut Cell| {
        let rows = cell.fixture.world.omitting(volume(1));
        cell.fixture.world.faults.surveys.push_back(rows);
    };
    let elsewhere = |cell: &mut Cell| {
        let rows = cell.fixture.world.elsewhere();
        cell.fixture.world.faults.surveys.push_back(rows);
    };
    let runs = [
        ("omitted", released_behind(omitted)),
        ("elsewhere", released_behind(elsewhere)),
    ];
    for (name, (cell, answered, released)) in runs {
        assert!(
            released >= answered + 10 * S + settle,
            "{name}: released {released}, the unread answer at {answered}"
        );
        cell.clean();
    }
}

/// An `Unlisted` answer for the volume restarts the release's clean-listing pair within the same call. Two hosts
/// with no role hold ended entries whose instances the volume lists, so two `Detach` steps read the volume ahead of
/// the release: the first reads it clean and the second reads `Unlisted`. Although the release reuses the first
/// `Detach` read, it begins the new pair with a clean listing of a later call.
#[test]
fn a_release_behind_an_unread_answer_earlier_in_the_call_keeps_no_first_listing() {
    let settle = config_of(6).detach_settle_us;
    let behind = |cell: &mut Cell| {
        let record = cell.volume(1);
        let hosts = (1..=cell.fixture.hosts).map(host);
        let free: Vec<Host> = hosts.filter(|&at| record.latest(at).is_none()).collect();
        let ended = [free[0], free[1]];
        plant_volume(cell, 1, |held| {
            for at in ended {
                let seq = held.push(EventKind::Attach, at, ERA).unwrap();
                let entry = held.events.iter_mut().find(|entry| entry.seq == seq);
                let entry = entry.unwrap();
                entry.instance = Some(instance(at.get()));
                entry.kind = EventKind::Ended;
            }
        });
        for at in ended {
            cell.fixture.world.attach(volume(1), instance(at.get()));
        }
        let clean = Ok(cell.listed(1));
        let unlisted = Err(crate::failover::attachments::Unlisted);
        let answers = std::collections::VecDeque::from([clean, unlisted]);
        cell.fixture.world.faults.answers.insert(volume(1), answers);
    };
    let (cell, answered, released) = released_behind(behind);
    assert!(
        released >= answered + 10 * S + settle,
        "released {released}, the unread answer at {answered}"
    );
    cell.clean();
}

#[test]
fn one_call_per_tick_spaces_two_shards_detaches_and_each_waits_for_the_budget() {
    let config = config_of(8);
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap().with_calls(1));
    let mut placed = cell.fixture.listing.clone().unwrap();
    for entry in &mut placed.hosts {
        let owner = matches!(entry.host.get(), 2 | 3);
        entry.placement.partition = Partition(if owner { 7 } else { entry.host.get() as u32 });
    }
    cell.fixture.listing = Some(placed);
    cell.run_until(120, |cell| cell.designated());
    let (first, second) = (
        cell.shard(1).standby.unwrap(),
        cell.shard(2).standby.unwrap(),
    );
    assert_ne!(first, second);
    cell.drops = false;
    cell.lose(first.get());
    cell.lose(second.get());
    cell.run_until(100, |cell| {
        cell.volume(1).ended(first) && cell.volume(2).ended(second)
    });
    cell.drops = true;
    let mut budgeted = false;
    for _ in 0..300 {
        let calls = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        let sent = cell.fixture.world.events()[calls..]
            .iter()
            .filter(|event| matches!(event, Event::Attach(..) | Event::Detach(..)))
            .count();
        assert!(sent <= 1, "{sent} requests in one tick");
        budgeted |= outcomes.iter().any(|outcome| {
            matches!(outcome.step, Step::Detach { .. })
                && outcome.verdict == Verdict::Wait(Reason::Budget)
        });
        if gone(&cell, 1, first) && gone(&cell, 2, second) {
            break;
        }
    }
    assert!(budgeted);
    assert!(gone(&cell, 1, first) && gone(&cell, 2, second));
    assert_eq!(detaches(&cell).len(), 2);
    cell.clean();
}

/// One call per tick and an attach wait of one tick: a named standby whose new attach never lists is requested on
/// every tick, and another shard's detach, never requested before, takes the call of the first tick that plans it.
#[test]
fn a_detach_goes_out_while_a_named_standbys_attach_retries_every_tick() {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap().with_calls(1));
    cell.fixture.waiting = true;
    let mut placed = cell.fixture.listing.clone().unwrap();
    for entry in &mut placed.hosts {
        let owner = matches!(entry.host.get(), 2 | 3);
        entry.placement.partition = Partition(if owner { 7 } else { entry.host.get() as u32 });
    }
    cell.fixture.listing = Some(placed);
    cell.run_until(120, |cell| cell.designated());
    let (retrying, lost) = (
        cell.shard(1).standby.unwrap(),
        cell.shard(2).standby.unwrap(),
    );
    assert_ne!(retrying, lost);
    cell.drops = false;
    cell.lose(lost.get());
    cell.run_until(100, |cell| cell.volume(2).ended(lost));
    assert!(detaches(&cell).is_empty());

    release_through_others(&mut cell, retrying);
    let unlanded = vec![AttachFault::Unlanded; 400];
    cell.fixture.world.faults.attach.extend(unlanded);
    let retries = |cell: &Cell| {
        let sent = cell.attach_calls();
        let mine = sent
            .iter()
            .filter(|(_, id)| *id == instance(retrying.get()));
        mine.count()
    };
    let before = retries(&cell);
    cell.run_until(60, |cell| retries(cell) >= before + 2);

    cell.drops = true;
    let mut planned = None;
    for _ in 0..60 {
        let sent = retries(&cell);
        let (survey, outcomes) = cell.tick();
        if survey.plan().steps.iter().any(detaching) {
            let attached = survey.plan().steps.iter().any(attaching_step);
            let detach = outcome_of(&outcomes, detaching);
            planned = Some((attached, detach.reclaim, retries(&cell) - sent));
            break;
        }
    }
    let requested = Some(Reclaim::DetachRequested);
    assert_eq!(planned, Some((true, requested, 0)));
    assert_eq!(detaches(&cell), [instance(lost.get())]);
    let sent = retries(&cell);
    cell.tick();
    assert_eq!(retries(&cell), sent + 1);
}

/// CALL-ROTATION for a fresh need that already sent a request: with one call per tick and an attach wait of one
/// tick, a fresh need's attach returns unknown on every tick, and another shard's detach, never requested before,
/// takes the call of the first tick that plans it; the fresh attach goes out again on the next tick.
#[test]
fn a_detach_goes_out_while_a_fresh_needs_attach_retries_every_tick() {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    let mut cell = Cell::with(9, 3, true, config.validate().unwrap().with_calls(1));
    cell.fixture.waiting = true;
    cell.run_until(200, Cell::designated);
    let lost = cell.shard(1).standby.unwrap();
    cell.drops = false;
    cell.lose(lost.get());
    cell.run_until(100, |cell| cell.volume(1).ended(lost));
    cell.run_until(100, Cell::designated);
    assert!(detaches(&cell).is_empty());

    let fresh = cell.shard(3);
    cell.lose(fresh.owner.get());
    cell.lose(fresh.standby.unwrap().get());
    let unknown = vec![AttachFault::Unknown { attached: false }; 400];
    cell.fixture.world.faults.attach.extend(unknown);
    let retries = |cell: &Cell| {
        let sent = cell.attach_calls();
        sent.iter().filter(|(held, _)| *held == volume(3)).count()
    };
    let before = retries(&cell);
    cell.run_until(100, |cell| retries(cell) >= before + 2);

    cell.drops = true;
    let mut planned = None;
    for _ in 0..30 {
        let sent = retries(&cell);
        let (survey, outcomes) = cell.tick();
        if survey.plan().steps.iter().any(detaching) {
            let attached = survey.plan().steps.iter().any(attaching_step);
            let detach = outcome_of(&outcomes, detaching);
            planned = Some((attached, detach.reclaim, retries(&cell) - sent));
            break;
        }
    }
    let requested = Some(Reclaim::DetachRequested);
    assert_eq!(planned, Some((true, requested, 0)));
    let events = cell.fixture.world.events();
    let of_one = events.iter().filter_map(|event| match *event {
        Event::Detach(held, instance) if held == volume(1) => Some(instance),
        _ => None,
    });
    assert_eq!(of_one.collect::<Vec<_>>(), [instance(lost.get())]);
    let sent = retries(&cell);
    cell.tick();
    assert_eq!(retries(&cell), sent + 1);
}

/// A cell of two shards with one write a tick whose shard 2 plans a `RecordAttach`, that plan, and a lost host
/// that neither shard names.
fn contended() -> (Cell, Survey, Host) {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    spread_partitions(&mut cell);
    cell.run_until(120, |cell| cell.designated());
    let named: Vec<Host> = (1..=2)
        .flat_map(|n| [Some(cell.shard(n).owner), cell.shard(n).standby])
        .flatten()
        .collect();
    let third = (1..=8).map(host).find(|held| !named.contains(held));
    let third = third.unwrap();
    cell.lose(cell.shard(2).standby.unwrap().get());
    cell.lose(third.get());
    let survey = cell.planned(recording_second);
    (cell, survey, third)
}

fn recording_second(step: &Step) -> bool {
    matches!(step, Step::RecordAttach { shard: at, .. } if *at == shard(2))
}

/// One write per tick: shard 2's record write returns unknown on every tick and commits nothing, and the end of a
/// lost third host's attach on shard 1 takes the next tick's write. The record write is retried on a later tick.
#[test]
fn an_end_takes_a_write_while_another_shards_record_write_returns_unknown_every_tick() {
    let (mut cell, survey, third) = contended();
    let unknown = |cell: &Cell| {
        let store = cell.store().clone();
        let fault = move || store.schedule(Arm::Timeout { commit: false });
        *cell.hook.borrow_mut() = Some((Key::Volume(volume(2)), Box::new(fault)));
    };
    unknown(&cell);
    let outcomes = cell.actuate(&survey);
    let first = outcome_of(&outcomes, recording_second);
    assert_eq!(first.verdict, Verdict::Wait(Reason::Unknown));
    cell.now_us += 10 * S;
    record_entry(&cell, third);
    unknown(&cell);
    let (_, outcomes) = cell.tick();
    assert_eq!(outcome_of(&outcomes, ending).verdict, Verdict::Advance);
    assert_eq!(
        outcome_of(&outcomes, recording_second).verdict,
        Verdict::Wait(Reason::Budget)
    );
    assert!(cell.volume(1).ended(third));
    let mut retried = 0;
    for _ in 0..6 {
        unknown(&cell);
        let (_, outcomes) = cell.tick();
        let unknown =
            |o: &&Outcome| recording_second(&o.step) && o.verdict == Verdict::Wait(Reason::Unknown);
        retried += outcomes.iter().filter(unknown).count();
    }
    assert!(retried >= 1, "{retried} retries");
}

/// One write per tick: both shards' writes return unknown on every tick, and the one write goes to each shard in
/// turn.
#[test]
fn two_shards_whose_writes_return_unknown_every_tick_take_the_one_write_in_turn() {
    let (mut cell, survey, third) = contended();
    cell.fault_next(Arm::Timeout { commit: false });
    let outcomes = cell.actuate(&survey);
    let first = outcome_of(&outcomes, recording_second);
    assert_eq!(first.verdict, Verdict::Wait(Reason::Unknown));
    cell.now_us += 10 * S;
    record_entry(&cell, third);
    let mut charged = Vec::new();
    let keys = [1, 2].map(|number| Key::Volume(volume(number)));
    cell.faults.borrow_mut().unwritten.extend(keys);
    for _ in 0..6 {
        let (_, outcomes) = cell.tick();
        let unknown: Vec<_> = outcomes
            .iter()
            .filter(|o| o.verdict == Verdict::Wait(Reason::Unknown))
            .map(|o| o.step.shard())
            .collect();
        assert_eq!(unknown.len(), 1, "{outcomes:?}");
        charged.push(unknown[0]);
    }
    let turns = [shard(1), shard(2)].repeat(3);
    assert_eq!(charged, turns);
    assert!(!cell.volume(1).ended(third));
}

/// One write per tick: a shard that nothing serves keeps its place ahead of a standby need's write on the tick
/// after its record write returned unknown.
#[test]
fn a_fresh_needs_record_write_that_returned_unknown_takes_the_next_ticks_one_write() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    spread_partitions(&mut cell);
    cell.run_until(120, |cell| cell.designated());
    let fresh = cell.shard(1);
    cell.lose(fresh.owner.get());
    cell.lose(fresh.standby.unwrap().get());
    cell.lose(cell.shard(2).standby.unwrap().get());
    let recording =
        |step: &Step| matches!(step, Step::RecordAttach { shard: at, .. } if *at == shard(1));
    let second = |step: &Step| step.shard() == shard(2) && !attaching_step(step);
    let survey = cell.planned(recording);
    let store = cell.store().clone();
    let fault = move || store.schedule(Arm::Timeout { commit: false });
    *cell.hook.borrow_mut() = Some((Key::Volume(volume(1)), Box::new(fault)));
    let outcomes = cell.actuate(&survey);
    let first = outcome_of(&outcomes, recording);
    assert_eq!(first.verdict, Verdict::Wait(Reason::Unknown));
    cell.now_us += 10 * S;
    let (survey, outcomes) = cell.tick();
    let first = survey
        .plan()
        .shards
        .iter()
        .find(|plan| plan.shard == shard(1));
    let need = match first.map(|plan| plan.state) {
        Some(ShardState::Enrolling { need, .. }) => Some(need),
        _ => None,
    };
    assert_eq!(need, Some(Need::Fresh));
    assert_eq!(outcome_of(&outcomes, recording).verdict, Verdict::Advance);
    assert_eq!(
        outcome_of(&outcomes, second).verdict,
        Verdict::Wait(Reason::Budget)
    );
}

fn attaching_step(step: &Step) -> bool {
    matches!(step, Step::Attach { .. })
}

/// Ends `host`'s live entry of shard 1's volume, drops its pair, detaches its instance and marks the entry gone,
/// through an owner's client and a second reconciler.
fn release_through_others(cell: &mut Cell, host: Host) {
    let mut client = owner(cell.store());
    let read = client.read::<VolumeRecord>(Key::Volume(volume(1))).unwrap();
    let mut ended = read.value().clone();
    let seq = ended.live(host).unwrap();
    let entry = ended.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().kind = EventKind::Ended;
    let read = client.replace(&read, ended).unwrap();
    let mut dropped = read.value().clone();
    dropped.pairs.retain(|pair| pair.host != host);
    client.replace(&read, dropped).unwrap();
    cell.fixture.world.detach(volume(1), instance(host.get()));
    let listed = cell.listed(1);
    let settle = cell.bounds.config().detach_settle_us;
    let clean = |at: u64| Listing {
        at,
        instances: &listed,
    };
    let two = [clean(cell.now_us), clean(cell.now_us + settle)];
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let witness = other
        .detachable(ZONE, &cell.shard(1), volume(1), host, &[], &[])
        .unwrap();
    let timing = crate::failover::reconcile::Settle {
        requested: 0,
        settle,
    };
    other
        .release_attach(
            &gate,
            &cell.shard(1),
            cell.shard(1).standby,
            &witness,
            &two,
            timing,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert!(gone(cell, 1, host));
}

/// CALL-ROTATION within one shard: a named standby's attach returns unknown on every tick, which stops the shard's
/// later steps, and the shard's detach, never requested before, runs ahead of it and goes out.
#[test]
fn a_shards_detach_runs_ahead_of_its_named_standbys_attach_that_returns_unknown() {
    let mut config = config_of(8);
    config.attach_settle_us = config.tick_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    let third = record_third(&cell);
    assert_ne!(third, standby);
    let (seq, _) = cell.volume(1).latest(third).unwrap();
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    other
        .end_attach(&gate, shard(1), volume(1), third, seq)
        .unwrap();
    release_through_others(&mut cell, standby);
    let unknown = vec![AttachFault::Unknown { attached: false }; 400];
    cell.fixture.world.faults.attach.extend(unknown);
    let calls = cell.attach_calls().len();
    cell.run_until(40, |cell| cell.attach_calls().len() > calls);
    assert!(detaches(&cell).is_empty());
    cell.fixture.world.attach(volume(1), instance(third.get()));
    let mut planned = None;
    for _ in 0..80 {
        let (survey, outcomes) = cell.tick();
        let steps = &survey.plan().steps;
        if steps.iter().any(detaching) && steps.iter().any(attaching_step) {
            let attach = outcome_of(&outcomes, attaching_step);
            let detach = outcome_of(&outcomes, detaching);
            planned = Some((attach.verdict, detach.verdict, detach.reclaim));
            break;
        }
    }
    let unknown = Verdict::Wait(Reason::Unknown);
    let requested = Some(Reclaim::DetachRequested);
    assert_eq!(planned, Some((unknown, Verdict::Advance, requested)));
    assert_eq!(detaches(&cell), [instance(third.get())]);
}

#[test]
fn an_unrequested_slot_entry_under_the_operator_hold_keeps_its_slot_and_attaches_after_it() {
    for unread in [false, true] {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let stuck_us = config.attach_stuck_us;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        let mut recorded = false;
        for _ in 0..40 {
            let (_, outcomes) = cell.tick();
            recorded = outcomes.iter().any(|outcome| {
                matches!(outcome.step, Step::RecordAttach { .. })
                    && outcome.verdict == Verdict::Advance
            });
            if recorded {
                break;
            }
        }
        assert!(recorded);
        let candidate = hosts_of(&cell.volume(1))[1];
        assert!(cell.attach_calls().is_empty());
        let hold = |cell: &mut Cell, on: bool| {
            let mut held = cell.fixture.listing.clone().unwrap();
            held.version += 1;
            held.zone_hold = on;
            cell.fixture.listing = Some(held);
        };
        hold(&mut cell, true);
        let held_at = cell.now_us;
        if unread {
            cell.store().schedule(Arm::Unavailable);
            let survey = cell.survey();
            assert!(
                survey
                    .observation()
                    .zone
                    .as_ref()
                    .is_ok_and(|view| view.census.is_err())
            );
            assert!(cell.zone.sighted.is_empty());
        }
        let mut seen = Vec::new();
        while cell.now_us - held_at < 2 * stuck_us {
            let (_, outcomes) = cell.tick();
            seen.extend(outcomes);
        }
        assert!(
            !seen.iter().any(|o| o.reclaim == Some(Reclaim::Ended)),
            "{unread} {seen:?}"
        );
        assert!(cell.attach_calls().is_empty());
        assert!(cell.volume(1).live(candidate).is_some());
        hold(&mut cell, false);
        cell.run_until(10, |cell| !cell.attach_calls().is_empty());
        assert_eq!(cell.attach_calls()[0].1, instance(candidate.get()));
        assert!(cell.volume(1).live(candidate).is_some());
        cell.clean();
    }
}

#[test]
fn a_fresh_listing_that_shows_an_ended_instance_restarts_its_release_pair() {
    for detach in [false, true] {
        let mut cell = Cell::new(8, 1);
        cell.fixture.waiting = true;
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let first = cell.shard(1).standby.unwrap();
        cell.lose(first.get());
        cell.run_until(300, |cell| !cell.zone.clean.is_empty());
        let second = cell.shard(1).standby.unwrap();
        assert_ne!(second, first);
        cell.lose(second.get());
        let shown = instance(first.get());
        let (seq, _) = cell.volume(1).latest(first).unwrap();
        let mut cleared = None;
        for _ in 0..120 {
            let survey = cell.survey();
            let fresh = survey.plan().steps.iter().any(|step| match detach {
                true => matches!(step, Step::Detach { .. }),
                false => matches!(step, Step::Attach { .. }),
            });
            if fresh {
                assert!(
                    cell.zone.clean.contains_key(&(shard(1), volume(1), seq)),
                    "{detach}"
                );
                cell.fixture.world.attach(volume(1), shown);
            }
            cell.actuate(&survey);
            if fresh {
                cell.fixture.world.detach(volume(1), shown);
                assert!(
                    !cell.zone.clean.contains_key(&(shard(1), volume(1), seq)),
                    "{detach}"
                );
                cleared = Some(cell.now_us);
            }
            cell.enroll_listed();
            cell.drop_ended_pairs();
            cell.now_us += 10 * S;
            if cleared.is_some() {
                break;
            }
        }
        let cleared = cleared.unwrap();
        let settle = cell.bounds.config().detach_settle_us;
        let seen = run(&mut cell, 200, |cell| gone(cell, 1, first));
        let released = reclaims_of(&seen, first).last().unwrap().0;
        assert!(released - cleared >= settle, "{released} {cleared}");
    }
}

fn outcome_of(outcomes: &[Outcome], wanted: impl Fn(&Step) -> bool) -> Outcome {
    let found = outcomes.iter().find(|outcome| wanted(&outcome.step));
    *found.unwrap_or_else(|| panic!("{outcomes:?}"))
}

fn ending(step: &Step) -> bool {
    matches!(step, Step::End { .. })
}

fn detaching(step: &Step) -> bool {
    matches!(step, Step::Detach { .. })
}

fn releasing(step: &Step) -> bool {
    matches!(step, Step::ReleaseAttach { .. })
}

fn reserving(step: &Step) -> bool {
    matches!(step, Step::Reserve { .. })
}

fn slot_host(cell: &Cell) -> Host {
    let census = census_of(cell.store()).unwrap();
    census.slot(shard(1)).unwrap().host
}

#[test]
fn an_end_takes_the_ticks_one_write_and_the_next_ticks_reservation_moves_the_slot() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(60, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(stuck.get());
    let mut ended = None;
    for _ in 0..100 {
        let events = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        assert!(cell.writes_since(events) <= 1, "{outcomes:?}");
        if outcomes.iter().any(|o| o.reclaim == Some(Reclaim::Ended)) {
            ended = Some(outcomes);
            break;
        }
    }
    let outcomes = ended.expect("the stuck attach ends");
    let reserve = outcome_of(&outcomes, reserving);
    assert_eq!(reserve.verdict, Verdict::Wait(Reason::Budget));
    assert_eq!(slot_host(&cell), stuck);
    assert!(cell.volume(1).ended(stuck));
    let (_, outcomes) = cell.tick();
    let reserve = outcome_of(&outcomes, reserving);
    assert_eq!(reserve.verdict, Verdict::Advance, "{outcomes:?}");
    assert_ne!(slot_host(&cell), stuck);
    cell.clean();
}

#[test]
fn two_ready_releases_under_one_write_per_tick_are_recorded_in_two_ticks() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    let mut placed = cell.fixture.listing.clone().unwrap();
    for entry in &mut placed.hosts {
        let owner = matches!(entry.host.get(), 2 | 3);
        entry.placement.partition = Partition(if owner { 7 } else { entry.host.get() as u32 });
    }
    cell.fixture.listing = Some(placed);
    cell.run_until(200, |cell| cell.designated());
    let (first, second) = (
        cell.shard(1).standby.unwrap(),
        cell.shard(2).standby.unwrap(),
    );
    assert_ne!(first, second);
    cell.drops = false;
    cell.lose(first.get());
    cell.lose(second.get());
    cell.run_until(200, |cell| {
        cell.volume(1).ended(first) && cell.volume(2).ended(second)
    });
    assert!(detaches(&cell).is_empty());
    cell.drops = true;
    cell.drop_ended_pairs();
    let (_, outcomes) = cell.tick();
    let sent = outcomes
        .iter()
        .filter(|o| o.reclaim == Some(Reclaim::DetachRequested));
    assert_eq!(sent.count(), 2, "{outcomes:?}");
    let mut released = Vec::new();
    let mut budgeted = false;
    for _ in 0..200 {
        let (events, at) = (cell.fixture.world.events().len(), cell.now_us);
        let (_, outcomes) = cell.tick();
        assert!(cell.writes_since(events) <= 1, "{outcomes:?}");
        let gone = outcomes.iter().filter(|o| o.reclaim == Some(Reclaim::Gone));
        released.extend(gone.map(|_| at));
        budgeted |= outcomes
            .iter()
            .any(|o| releasing(&o.step) && o.verdict == Verdict::Wait(Reason::Budget));
        if released.len() == 2 {
            break;
        }
    }
    assert!(budgeted);
    assert_eq!(released.len(), 2);
    assert_eq!(released[1] - released[0], 10 * S);
    assert!(gone(&cell, 1, first) && gone(&cell, 2, second));
    cell.clean();
}

#[test]
fn an_end_with_an_unknown_outcome_stops_the_shards_reservation_for_the_tick() {
    for commit in [false, true] {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
        let lost = hosts_of(&cell.volume(1))[1];
        cell.unenrolled.push(lost.get());
        let survey = cell.planned(ending);
        assert!(survey.plan().steps.iter().any(reserving));
        let census = Key::Standbys(ZONE);
        let reserved = cell.store().0.borrow().commit_count(&census);
        cell.fault_next(Arm::Timeout { commit });
        let events = cell.fixture.world.events().len();
        let outcomes = cell.actuate(&survey);
        let end = outcome_of(&outcomes, ending);
        assert_eq!(
            (end.verdict, end.reclaim),
            (Verdict::Wait(Reason::Unknown), None)
        );
        let reserve = outcome_of(&outcomes, reserving);
        assert_eq!(reserve.verdict, Verdict::Wait(Reason::Moved));
        assert_eq!(cell.writes_since(events), 1);
        assert_eq!(cell.store().0.borrow().commit_count(&census), reserved);
        assert_eq!(slot_host(&cell), lost);
        assert_eq!(cell.volume(1).ended(lost), commit);
        cell.drop_ended_pairs();
        cell.now_us += 10 * S;
        let done = |cell: &Cell| {
            gone(cell, 1, lost) && cell.shard(1).standby.is_some_and(|named| named != lost)
        };
        run(&mut cell, 200, done);
        cell.clean();
    }
}

#[test]
fn an_end_of_a_host_the_record_names_after_the_survey_is_refused_under_its_role() {
    use crate::failover::report::alarm_tests::controls::slot as at;
    use crate::failover::report::status::{STEP_ERRORS, StepError};
    for owning in [false, true] {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let third = attach_third(&mut cell);
        assert!(cell.volume(1).enrolled(third).is_some());
        cell.drain(third);
        let mut survey = cell.planned(ending);
        let end = Step::End {
            shard: shard(1),
            host: third,
            fenced: false,
        };
        assert_eq!(survey.plan().steps, [end]);
        survey.edit().plan.steps.push(end);
        let mut client = owner(cell.store());
        let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        client
            .designate(&read, Target::of(read.value()), third)
            .unwrap();
        if owning {
            let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
            client
                .take_over(&read, Target::of(read.value()), third)
                .unwrap();
        }
        let before = cell.volume(1);
        let events = cell.fixture.world.events().len();
        let conflicts =
            |cell: &Cell| cell.zone.telemetry.events.errors[at(STEP_ERRORS, StepError::Conflict)];
        let counted = conflicts(&cell);
        let outcomes = cell.actuate(&survey);
        let ends: Vec<(Verdict, Option<Reclaim>)> = (outcomes.iter())
            .map(|outcome| (outcome.verdict, outcome.reclaim))
            .collect();
        let label = match owning {
            true => Reclaim::RefusedOwner,
            false => Reclaim::RefusedStandby,
        };
        let moved = Verdict::Wait(Reason::Moved);
        assert_eq!(ends, [(moved, Some(label)), (moved, None)], "{owning}");
        assert_eq!(
            conflicts(&cell) - counted,
            1,
            "the refused end counts one conflict"
        );
        assert_eq!(cell.writes_since(events), 0);
        assert_eq!(cell.volume(1), before);
        assert!(cell.volume(1).live(third).is_some());
    }
}

#[test]
fn a_failed_fresh_listing_holds_the_detach_request() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let mut planned = None;
    for _ in 0..200 {
        let survey = cell.survey();
        if survey.plan().steps.iter().any(detaching) {
            planned = Some(survey);
            break;
        }
        cell.actuate(&survey);
        cell.enroll_listed();
        cell.drop_ended_pairs();
        cell.now_us += 10 * S;
    }
    let survey = planned.expect("a survey plans the detach");
    cell.fixture.world.faults.attachments = true;
    let outcomes = cell.actuate(&survey);
    let held = outcome_of(&outcomes, detaching);
    assert_eq!(
        (held.verdict, held.reclaim),
        (Verdict::Wait(Reason::Unlisted), None)
    );
    assert!(detaches(&cell).is_empty());
    cell.fixture.world.faults.attachments = false;
    cell.drop_ended_pairs();
    cell.now_us += 10 * S;
    let (_, outcomes) = cell.tick();
    let sent = outcome_of(&outcomes, detaching);
    assert_eq!(sent.reclaim, Some(Reclaim::DetachRequested));
    assert_eq!(detaches(&cell), [instance(lost.get())]);
    cell.clean();
}

#[test]
fn a_repeat_detach_request_goes_out_at_the_settle_time_and_not_before() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.fixture
        .world
        .faults
        .detach
        .push_back(DetachFault::Lingers);
    cell.lose(lost.get());
    let seen = run(&mut cell, 200, |cell| !detaches(cell).is_empty());
    let detached = reclaims_of(&seen, lost).last().unwrap().0;
    let settle = cell.bounds.config().detach_settle_us;
    cell.now_us = detached + settle - 1;
    let survey = cell.survey();
    let early = outcome_of(&cell.actuate(&survey), detaching);
    assert_eq!(
        (early.verdict, early.reclaim),
        (Verdict::Wait(Reason::Settling), None)
    );
    assert_eq!(detaches(&cell).len(), 1);
    cell.now_us = detached + settle;
    let survey = cell.survey();
    let due = outcome_of(&cell.actuate(&survey), detaching);
    assert_eq!(
        (due.verdict, due.reclaim),
        (Verdict::Advance, Some(Reclaim::DetachRequested))
    );
    assert_eq!(detaches(&cell).len(), 2);
    cell.clean();
}

/// DETACH-LISTED's witness is the surveyed entry's by its sequence number and its instance. The loop requested
/// the detach of the lost standby's instance, which stays listed. A survey inside that request's settle time
/// reads the ended entry bound to another instance, one the listing also shows and the loop sent no request for,
/// and the stored record binds the entry to the first instance again ahead of the step. The step's witness so
/// holds the surveyed entry's number and the first instance. The step waits `Moved` and sends no second detach
/// of that instance inside its settle time.
#[test]
fn a_witness_that_binds_another_instance_than_the_surveyed_entry_sends_no_detach() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.fixture
        .world
        .faults
        .detach
        .push_back(DetachFault::Lingers);
    cell.lose(lost.get());
    let seen = run(&mut cell, 200, |cell| !detaches(cell).is_empty());
    let detached = reclaims_of(&seen, lost).last().unwrap().0;
    assert!(cell.now_us < detached + cell.bounds.config().detach_settle_us);
    let (seq, _) = cell.volume(1).latest(lost).unwrap();
    let (first, other) = (instance(lost.get()), instance(9));
    let bind = |cell: &Cell, to: InstanceId| {
        plant_volume(cell, 1, |held| {
            let entry = held.events.iter_mut().find(|event| event.seq == seq);
            entry.unwrap().instance = Some(to);
        });
    };
    cell.fixture.world.attach(volume(1), other);
    bind(&cell, other);
    let survey = cell.survey();
    bind(&cell, first);
    let outcome = outcome_of(&cell.actuate(&survey), detaching);
    assert_eq!(
        (outcome.verdict, outcome.reclaim),
        (Verdict::Wait(Reason::Moved), None)
    );
    assert_eq!(detaches(&cell), [first]);
}

/// DETACH-LISTED: a `Relisted` witness that binds another instance than the surveyed gone entry waits `Moved`.
#[test]
fn a_relisted_witness_that_binds_another_instance_than_the_surveyed_entry_sends_no_detach() {
    let (mut cell, lost) = lost_standby(true);
    cell.fixture
        .world
        .faults
        .detach
        .push_back(DetachFault::Lingers);
    let before = detaches(&cell).len();
    let seen = run(&mut cell, 200, |cell| detaches(cell).len() > before);
    let detached = reclaims_of(&seen, lost).last().unwrap().0;
    assert!(cell.now_us < detached + cell.bounds.config().detach_settle_us);
    let (seq, kind) = (cell.volume(1).latest(lost))
        .map(|(seq, entry)| (seq, entry.kind))
        .unwrap();
    assert_eq!(kind, EventKind::Gone);
    let (first, other) = (instance(lost.get()), instance(9));
    let bind = |cell: &Cell, to: InstanceId| {
        plant_volume(cell, 1, |held| {
            let entry = held.events.iter_mut().find(|event| event.seq == seq);
            entry.unwrap().instance = Some(to);
        });
    };
    cell.fixture.world.attach(volume(1), other);
    bind(&cell, other);
    let survey = cell.survey();
    bind(&cell, first);
    let outcome = outcome_of(&cell.actuate(&survey), detaching);
    assert_eq!(
        (outcome.verdict, outcome.reclaim),
        (Verdict::Wait(Reason::Moved), None)
    );
    assert_eq!(detaches(&cell)[before..], [first]);
}

#[test]
fn the_first_clean_listing_is_kept_at_the_settle_time_after_the_last_requests_tick_by_its_survey_time()
 {
    for (restarted, exact) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let lost = cell.shard(1).standby.unwrap();
        cell.lose(lost.get());
        let seen = run(&mut cell, 200, |cell| !detaches(cell).is_empty());
        let mut requested = reclaims_of(&seen, lost).last().unwrap().0;
        if restarted {
            cell.restart();
            requested = cell.now_us;
            let first = cell.survey();
            assert_eq!(first.status().started_us, requested);
        } else {
            cell.tick();
        }
        let config = cell.bounds.config();
        let returned = requested + config.tick_us;
        assert!(cell.zone.clean.is_empty());
        cell.now_us = returned + config.detach_settle_us - u64::from(!exact);
        let survey = cell.survey();
        if !exact {
            cell.now_us += 5 * S;
        }
        let waiting = outcome_of(&cell.actuate(&survey), releasing);
        assert_eq!(waiting.verdict, Verdict::Wait(Reason::Settling));
        let kept = usize::from(exact);
        assert_eq!(cell.zone.clean.len(), kept, "{restarted} {exact}");
    }
}

/// RELEASE-SETTLED counts from the first survey after the last request, which follows the request's return: the
/// caller's next survey comes three ticks after the call that sent the detach, and the first clean listing is kept
/// `detach_settle_us` after that survey and not one microsecond before.
#[test]
fn a_release_settles_from_the_first_survey_after_its_last_request() {
    for exact in [false, true] {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let lost = cell.shard(1).standby.unwrap();
        cell.lose(lost.get());
        let seen = run(&mut cell, 200, |cell| !detaches(cell).is_empty());
        let requested = reclaims_of(&seen, lost).last().unwrap().0;
        let (tick_us, settle_us) = {
            let config = cell.bounds.config();
            (config.tick_us, config.detach_settle_us)
        };
        let returned = requested + 3 * tick_us;
        cell.now_us = returned;
        let survey = cell.survey();
        let waiting = outcome_of(&cell.actuate(&survey), releasing);
        assert_eq!(waiting.verdict, Verdict::Wait(Reason::Settling));
        assert!(cell.zone.clean.is_empty());
        cell.now_us = returned + settle_us - u64::from(!exact);
        let survey = cell.survey();
        let waiting = outcome_of(&cell.actuate(&survey), releasing);
        assert_eq!(waiting.verdict, Verdict::Wait(Reason::Settling));
        assert_eq!(cell.zone.clean.len(), usize::from(exact), "{exact}");
    }
}

#[test]
fn a_shard_that_leaves_the_directory_keeps_its_request_times_one_tick_past_the_longer_bound() {
    for exact in [false, true] {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let lost = cell.shard(1).standby.unwrap();
        cell.lose(lost.get());
        let seen = run(&mut cell, 200, |cell| !detaches(cell).is_empty());
        let detached = reclaims_of(&seen, lost).last().unwrap().0;
        cell.tick();
        let config = cell.bounds.config();
        let longer = config.attach_stuck_us.max(config.detach_settle_us);
        cell.now_us = detached + longer + config.tick_us - u64::from(!exact);
        let mut delisted = cell.survey();
        delisted.edit().plan.steps.clear();
        delisted
            .edit()
            .observation
            .zone
            .as_mut()
            .unwrap()
            .shards
            .clear();
        cell.actuate(&delisted);
        let (seq, _) = cell.volume(1).latest(lost).unwrap();
        let held = cell.zone.requests.contains_key(&(volume(1), seq));
        assert_eq!(held, !exact, "{exact}");
    }
}

#[test]
fn an_entry_requested_after_its_first_sighting_is_stuck_from_the_request() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(stuck.get());
    let listed = instance(stuck.get()).as_str().to_owned();
    cell.run_until(10, |cell| cell.listed(1).contains(&listed));
    cell.restart();
    let restarted = cell.now_us;
    for _ in 0..6 {
        cell.tick();
    }
    cell.fixture.world.detach(volume(1), instance(stuck.get()));
    let calls = cell.attach_calls().len();
    let mut requested = None;
    for _ in 0..10 {
        let at = cell.now_us;
        cell.tick();
        if cell.attach_calls().len() > calls {
            requested = Some(at);
            break;
        }
    }
    let requested = requested.expect("the loop requests the unlisted entry's attach");
    assert!(requested - restarted >= 60 * S);
    let seen = run(&mut cell, 100, |cell| cell.volume(1).ended(stuck));
    let ended = reclaims_of(&seen, stuck);
    assert_eq!(kinds(&ended)[0], Reclaim::Ended);
    assert_eq!(ended[0].0 - requested, stuck_us, "{ended:?}");
    cell.clean();
}

#[test]
fn an_unlisted_entry_of_a_host_without_the_slot_ends_at_the_stuck_bound_after_its_first_sighting() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    let third = record_third(&cell);
    let sighted = cell.now_us;
    cell.tick();
    assert!(!cell.zone.sighted.is_empty());
    cell.store().schedule(Arm::Unavailable);
    let unread = cell.survey();
    assert!(
        unread
            .observation()
            .zone
            .as_ref()
            .is_ok_and(|view| view.census.is_err())
    );
    assert!(!cell.zone.sighted.is_empty());
    let seen = run(&mut cell, 100, |cell| cell.volume(1).ended(third));
    let ended = reclaims_of(&seen, third);
    assert_eq!(kinds(&ended)[0], Reclaim::Ended);
    assert_eq!(ended[0].0 - sighted, stuck_us, "{ended:?}");
    assert!(!cell.zone.sighted.is_empty());
    cell.tick();
    assert!(cell.zone.sighted.is_empty());
    assert_eq!(cell.shard(1).standby, Some(standby));
    let requested = cell.attach_calls();
    assert!(!requested.iter().any(|(_, id)| *id == instance(third.get())));
    cell.clean();
}

#[test]
fn a_draining_slot_host_keeps_its_slot_until_its_attach_is_ended() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let first = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(first.get());
    cell.drain(first);
    let survey = cell.planned(ending);
    let end = Step::End {
        shard: shard(1),
        host: first,
        fenced: false,
    };
    assert_eq!(survey.plan().steps[0], end);
    assert!(survey.plan().steps.iter().any(reserving));
    cell.store().schedule(Arm::Unavailable);
    let outcomes = cell.actuate(&survey);
    let unread = outcome_of(&outcomes, ending);
    assert_eq!(
        (unread.verdict, unread.reclaim),
        (Verdict::Wait(Reason::Store), None)
    );
    let taken = crate::failover::standbys::Refusal::Taken;
    let reserve = outcome_of(&outcomes, reserving);
    assert_eq!(reserve.verdict, Verdict::Wait(Reason::Population(taken)));
    assert_eq!(slot_host(&cell), first);
    assert!(cell.volume(1).live(first).is_some());
    cell.now_us += 10 * S;
    let (_, outcomes) = cell.tick();
    assert_eq!(outcome_of(&outcomes, ending).reclaim, Some(Reclaim::Ended));
    assert_eq!(outcome_of(&outcomes, reserving).verdict, Verdict::Advance);
    assert_ne!(slot_host(&cell), first);
    cell.clean();
}

pub(super) fn spread_partitions(cell: &mut Cell) {
    let mut placed = cell.fixture.listing.clone().unwrap();
    for entry in &mut placed.hosts {
        let owner = matches!(entry.host.get(), 2 | 3);
        entry.placement.partition = Partition(if owner { 7 } else { entry.host.get() as u32 });
    }
    cell.fixture.listing = Some(placed);
}

#[test]
fn a_detach_goes_out_in_a_tick_whose_one_write_a_designation_took() {
    let mut config = config_of(8);
    config.writes_per_tick = 1;
    let mut cell = Cell::with(8, 2, true, config.validate().unwrap());
    spread_partitions(&mut cell);
    cell.run_until(200, |cell| cell.designated());
    let (first, second) = (
        cell.shard(1).standby.unwrap(),
        cell.shard(2).standby.unwrap(),
    );
    assert_ne!(first, second);
    cell.drops = false;
    cell.lose(first.get());
    cell.run_until(200, |cell| cell.volume(1).ended(first));
    cell.lose(second.get());
    let designating =
        |step: &Step| matches!(step, Step::Designate { shard: at, .. } if *at == shard(2));
    drop(cell.planned(designating));
    cell.drop_ended_pairs();
    let survey = cell.survey();
    let detach = Step::Detach {
        shard: shard(1),
        host: first,
    };
    let steps = &survey.plan().steps;
    assert!(steps.iter().any(designating), "{steps:?}");
    assert!(steps.contains(&detach), "{steps:?}");
    let events = cell.fixture.world.events().len();
    let outcomes = cell.actuate(&survey);
    assert_eq!(outcome_of(&outcomes, designating).verdict, Verdict::Advance);
    let sent = outcome_of(&outcomes, detaching);
    assert_eq!(sent.reclaim, Some(Reclaim::DetachRequested), "{outcomes:?}");
    assert_eq!(cell.writes_since(events), 1);
    assert_eq!(detaches(&cell), [instance(first.get())]);
    cell.clean();
}

#[test]
fn an_unrequested_slot_entry_whose_instance_another_volume_lists_keeps_its_slot_under_the_hold() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.drain(host(1));
    let mut candidate = None;
    for _ in 0..40 {
        let (_, outcomes) = cell.tick();
        candidate = outcomes.iter().find_map(|outcome| match outcome.step {
            Step::RecordAttach {
                shard: at, host, ..
            } if at == shard(1) && outcome.verdict == Verdict::Advance => Some(host),
            _ => None,
        });
        if candidate.is_some() {
            break;
        }
    }
    let candidate = candidate.expect("shard 1 records its candidate's attach");
    assert_eq!(candidate, cell.shard(2).owner);
    let listed = instance(candidate.get()).as_str().to_owned();
    assert!(cell.listed(2).contains(&listed));
    let requested = |cell: &Cell| {
        let calls = cell.attach_calls();
        calls.iter().any(|(at, _)| *at == volume(1))
    };
    assert!(!requested(&cell));
    let hold = |cell: &mut Cell, on: bool| {
        let mut held = cell.fixture.listing.clone().unwrap();
        held.version += 1;
        held.zone_hold = on;
        cell.fixture.listing = Some(held);
    };
    hold(&mut cell, true);
    let held_at = cell.now_us;
    while cell.now_us - held_at < 2 * stuck_us {
        let (_, outcomes) = cell.tick();
        let ended = outcomes.iter().any(|o| o.reclaim == Some(Reclaim::Ended));
        assert!(!ended, "{outcomes:?}");
    }
    assert!(!requested(&cell));
    assert!(cell.volume(1).live(candidate).is_some());
    hold(&mut cell, false);
    cell.run_until(10, requested);
    assert!(cell.volume(1).live(candidate).is_some());
    cell.clean();
}

#[test]
fn an_ended_entry_of_a_host_attached_to_another_volume_is_released_on_its_own_volumes_listings() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.fixture.waiting = true;
    cell.run_until(200, |cell| cell.designated());
    let settle = cell.bounds.config().detach_settle_us;
    while cell.now_us < super::observe::START + 2 * settle {
        cell.tick();
    }
    let other = cell.shard(2).owner;
    let roles = cell.shard(1);
    assert!(other != roles.owner && Some(other) != roles.standby);
    record_entry(&cell, other);
    let unlanded = AttachFault::Unknown { attached: false };
    cell.fixture.world.faults.attach.extend([unlanded; 64]);
    cell.lose(cell.shard(2).standby.unwrap().get());
    let seen = run(&mut cell, 300, |cell| gone(cell, 1, other));
    let reclaims = reclaims_of(&seen, other);
    assert_eq!(kinds(&reclaims), [Reclaim::Ended, Reclaim::Gone]);
    let waited = reclaims[1].0 - reclaims[0].0;
    assert!(
        waited >= settle && waited <= settle + 2 * 10 * S,
        "{reclaims:?}"
    );
    let attached = instance(other.get());
    assert!(cell.listed(2).contains(&attached.as_str().to_owned()));
    assert!(!detaches(&cell).contains(&attached));
    let fresh = seen.iter().any(|(at, outcome)| {
        *at > reclaims[0].0
            && matches!(outcome.step, Step::Attach { shard: at, .. } if at == shard(2))
    });
    assert!(
        fresh,
        "an attach step reads volume 2's listing during the release wait"
    );
}

#[test]
fn a_fresh_listing_without_the_ended_instance_leaves_its_release_pair_in_place() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let mut cell = Cell::with(8, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let stuck = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(stuck.get());
    let mut seen = run(&mut cell, 100, |cell| !detaches(cell).is_empty());
    let unlanded = [AttachFault::Unlanded; 64];
    cell.fixture.world.faults.attach.extend(unlanded);
    seen.extend(run(&mut cell, 200, |cell| gone(cell, 1, stuck)));
    let reclaims = reclaims_of(&seen, stuck);
    let expected = [Reclaim::Ended, Reclaim::DetachRequested, Reclaim::Gone];
    assert_eq!(kinds(&reclaims), expected);
    let config = cell.bounds.config();
    let (settle, tick) = (config.detach_settle_us, config.tick_us);
    let (detached, released) = (reclaims[1].0, reclaims[2].0);
    assert_eq!(released - detached, 2 * tick + 2 * settle, "{reclaims:?}");
    let polls = seen.iter().filter(|(at, outcome)| {
        *at > detached + settle && matches!(outcome.step, Step::Attach { .. })
    });
    assert!(
        polls.count() > 0,
        "an attach step reads the listing afresh during the wait"
    );
}

#[test]
fn a_refused_end_whose_reread_withdraws_the_client_raises_its_alarm() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let third = attach_third(&mut cell);
    cell.drain(third);
    let survey = cell.planned(ending);
    let end = Step::End {
        shard: shard(1),
        host: third,
        fenced: false,
    };
    assert_eq!(survey.plan().steps, [end]);
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client
        .designate(&read, Target::of(read.value()), third)
        .unwrap();
    cell.store().schedule(Arm::Pass);
    cell.store().schedule(Arm::Pass);
    cell.store().schedule(Arm::StaleCurrentRead);
    let outcomes = cell.actuate(&survey);
    let refused = outcome_of(&outcomes, ending);
    assert_eq!(
        (refused.verdict, refused.reclaim),
        (Verdict::Alarm(Reason::Withdrawn), None)
    );
    assert!(cell.volume(1).live(third).is_some());
}

/// Ends the live attach of shard `number`'s named `standby`, drops its pair, detaches its instance and releases the
/// entry, so the record names a standby whose entry of the active volume reads gone.
pub(super) fn release_named(cell: &mut Cell, number: u32, standby: Host) {
    let mut client = owner(cell.store());
    let read = client
        .read::<VolumeRecord>(Key::Volume(volume(number)))
        .unwrap();
    let mut ended = read.value().clone();
    let seq = ended.live(standby).unwrap();
    let entry = ended.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().kind = EventKind::Ended;
    let read = client.replace(&read, ended).unwrap();
    let mut dropped = read.value().clone();
    dropped.pairs.retain(|pair| pair.host != standby);
    client.replace(&read, dropped).unwrap();
    cell.fixture
        .world
        .detach(volume(number), instance(standby.get()));
    let listed = cell.listed(number);
    let settle = cell.bounds.config().detach_settle_us;
    let clean = |at: u64| Listing {
        at,
        instances: &listed,
    };
    let two = [clean(cell.now_us), clean(cell.now_us + settle)];
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let witness = other
        .detachable(ZONE, &cell.shard(number), volume(number), standby, &[], &[])
        .unwrap();
    let timing = crate::failover::reconcile::Settle {
        requested: 0,
        settle,
    };
    other
        .release_attach(
            &gate,
            &cell.shard(number),
            cell.shard(number).standby,
            &witness,
            &two,
            timing,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert!(gone(cell, number, standby));
    let rested = instance(standby.get());
    cell.zone.rest(shard(number), rested, seq);
}

#[test]
fn a_named_standby_whose_new_attach_does_not_land_takes_requests_past_the_stuck_bound() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let (settle_us, stuck_us) = (config.attach_settle_us, config.attach_stuck_us);
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    release_named(&mut cell, 1, standby);

    let unlanded = [AttachFault::Unlanded; 6];
    cell.fixture.world.faults.attach.extend(unlanded);
    let calls = cell.attach_calls().len();
    let mut requests = Vec::new();
    let mut seen = Vec::new();
    for _ in 0..60 {
        let at = cell.now_us;
        let (_, outcomes) = cell.tick();
        let sent = outcomes.iter().filter(|outcome| outcome.reply.is_some());
        requests.extend(sent.map(|_| at));
        seen.extend(outcomes);
        if cell.volume(1).enrolled(standby).is_some() {
            break;
        }
    }
    assert!(cell.volume(1).enrolled(standby).is_some(), "{requests:?}");
    assert_eq!(requests.len(), 7, "{requests:?}");
    assert!(requests[6] - requests[0] >= stuck_us, "{requests:?}");
    let gaps = requests.windows(2).map(|pair| pair[1] - pair[0]);
    assert!(gaps.clone().all(|gap| gap == settle_us), "{requests:?}");
    let sent = cell.attach_calls()[calls..].to_vec();
    assert!(sent.iter().all(|(_, id)| *id == instance(standby.get())));
    assert!(
        !seen.iter().any(|outcome| outcome.reclaim.is_some()),
        "{seen:?}"
    );
    assert_eq!(cell.shard(1).standby, Some(standby));
    assert_eq!(slot_host(&cell), standby);
    let (survey, _) = cell.tick();
    assert_eq!(survey.plan().shards[0].state, ShardState::Protected);
    cell.clean();
}

/// A named standby whose new attach does not land holds its slot's in-flight unit until its first attach request is
/// `attach_stuck_us` old. From then on its entry is in the overdue set and the survey counts no unit for it, while
/// the entry stays outside the stuck set and the loop goes on requesting its attach, ends nothing and enrolls it
/// once a request lands.
#[test]
fn a_named_standby_whose_new_attach_does_not_land_returns_its_inflight_unit_at_the_stuck_bound() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    release_named(&mut cell, 1, standby);

    let unlanded = [AttachFault::Unlanded; 9];
    cell.fixture.world.faults.attach.extend(unlanded);
    let mut requests = Vec::new();
    let mut units = Vec::new();
    let mut seen = Vec::new();
    for _ in 0..80 {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let entry = cell.volume(1).live(standby).map(|seq| (volume(1), seq));
        let overdue = cell.zone.overdue(survey.observation(), at);
        let stuck = cell.zone.stuck(survey.observation(), at);
        assert!(entry.is_none_or(|entry| !stuck.contains(&entry)), "{at}");
        let waits = entry.is_some_and(|entry| overdue.contains(&entry));
        units.push((at, survey.plan().inflight, waits));
        let sent = outcomes.iter().filter(|outcome| outcome.reply.is_some());
        requests.extend(sent.map(|_| at));
        seen.extend(outcomes);
        if cell.volume(1).enrolled(standby).is_some() {
            break;
        }
    }
    assert!(cell.volume(1).enrolled(standby).is_some(), "{requests:?}");
    assert_eq!(requests.len(), 10, "{requests:?}");
    let bound = requests[0] + stuck_us;
    assert!(requests[9] > bound, "{requests:?}");
    let requested = units.iter().filter(|&&(at, ..)| at > requests[0]);
    let (after, before): (Vec<_>, Vec<_>) = requested.partition(|&&(at, ..)| at >= bound);
    assert!(before.len() > 1 && after.len() > 1, "{units:?}");
    assert!(
        before.iter().all(|&&(_, unit, waits)| unit == 1 && !waits),
        "{units:?}"
    );
    assert!(
        after.iter().all(|&&(_, unit, waits)| unit == 0 && waits),
        "{units:?}"
    );
    assert!(
        !seen.iter().any(|outcome| outcome.reclaim.is_some()),
        "{seen:?}"
    );
    assert_eq!(cell.shard(1).standby, Some(standby));
    assert_eq!(slot_host(&cell), standby);
    cell.clean();
}

#[test]
fn a_tick_that_fails_to_read_the_shard_keeps_its_volumes_first_clean_listing() {
    use crate::failover::zone_loop::observe::Source;
    use crate::storage::store::StoreError;
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    let mut seen = run(&mut cell, 300, |cell| !cell.zone.clean.is_empty());
    let mut survey = cell.survey();
    survey.edit().plan.steps.clear();
    let view = survey.edit().observation.zone.as_mut().unwrap();
    view.shards[0].records = Err(Source::Store(StoreError::Unavailable));
    cell.actuate(&survey);
    assert!(!cell.zone.clean.is_empty());
    cell.now_us += 10 * S;
    seen.extend(run(&mut cell, 200, |cell| gone(cell, 1, lost)));
    let reclaims = reclaims_of(&seen, lost);
    let config = cell.bounds.config();
    let (settle, tick) = (config.detach_settle_us, config.tick_us);
    let (detached, released) = (reclaims[1].0, reclaims[2].0);
    assert_eq!(released - detached, 2 * tick + 2 * settle, "{reclaims:?}");
}

/// A shard that a survey lists with a failed record read keeps its request times, also past the longer of
/// `attach_stuck_us` and `detach_settle_us` after its last request; a survey that omits the shard drops them.
#[test]
fn a_shard_listed_with_a_failed_record_read_keeps_its_request_times() {
    use crate::failover::zone_loop::observe::Source;
    use crate::storage::store::StoreError;
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| !cell.zone.requests.is_empty());
    cell.survey();
    let requested: Vec<(VolumeId, u32)> = cell.zone.requests.keys().copied().collect();
    let config = cell.bounds.config();
    let last = (cell.zone.requests.values())
        .map(|requested| requested.last_us)
        .max();
    let delisted = config.attach_stuck_us.max(config.detach_settle_us);
    cell.now_us = last.unwrap() + delisted + 10 * S;
    let mut survey = cell.survey();
    survey.edit().plan.steps.clear();
    let view = survey.edit().observation.zone.as_mut().unwrap();
    view.shards[0].records = Err(Source::Store(StoreError::Unavailable));
    cell.actuate(&survey);
    let kept: Vec<(VolumeId, u32)> = cell.zone.requests.keys().copied().collect();
    assert_eq!(kept, requested);
    cell.now_us += 10 * S;
    let mut survey = cell.survey();
    survey.edit().plan.steps.clear();
    survey
        .edit()
        .observation
        .zone
        .as_mut()
        .unwrap()
        .shards
        .clear();
    cell.actuate(&survey);
    assert!(cell.zone.requests.is_empty());
}

/// A lost standby's cell and host; with `relisted`, the host's entry is gone and its instance lists again.
fn lost_standby(relisted: bool) -> (Cell, Host) {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let lost = cell.shard(1).standby.unwrap();
    cell.lose(lost.get());
    if relisted {
        run(&mut cell, 300, |cell| gone(cell, 1, lost));
        cell.fixture.world.attach(volume(1), instance(lost.get()));
    }
    (cell, lost)
}

/// Marks `host`'s latest entry gone and appends a later entry of `host` that binds the same instance and reads
/// `kind`, so the host's latest entry moves to another sequence number.
fn plant_successor(cell: &Cell, host: Host, kind: EventKind) {
    plant_volume(cell, 1, |held| {
        let (seq, _) = held.latest(host).unwrap();
        let moved = held.events.iter_mut().find(|event| event.seq == seq);
        moved.unwrap().kind = EventKind::Gone;
        let next = held.push(EventKind::Attach, host, ERA).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == next);
        let entry = entry.unwrap();
        entry.kind = kind;
        entry.instance = Some(instance(host.get()));
    });
}

/// The detach of an ended entry, the detach of a relisted gone entry and the release of an ended entry each act only
/// on the entry the survey judged: when the step's reread finds the host's latest entry at another sequence number,
/// with the same instance, the step waits with `Moved` and makes no request or write.
#[test]
fn a_reclaim_step_whose_reread_finds_a_later_entry_of_the_host_waits_moved() {
    let arms = [
        (false, Reclaim::DetachRequested, EventKind::Ended),
        (true, Reclaim::DetachRequested, EventKind::Gone),
        (false, Reclaim::Gone, EventKind::Ended),
    ];
    for (relisted, reclaim, kind) in arms {
        let (mut cell, lost) = lost_standby(relisted);
        let seen = run(&mut cell, 300, |cell| {
            gone(cell, 1, lost)
                && !cell
                    .listed(1)
                    .contains(&instance(lost.get()).as_str().to_owned())
        });
        let at = reclaims_of(&seen, lost)
            .into_iter()
            .find(|(_, seen)| *seen == reclaim);
        let at = at.unwrap().0;
        let (mut cell, lost) = lost_standby(relisted);
        while cell.now_us < at {
            cell.tick();
        }
        assert_eq!(cell.now_us, at);
        let survey = cell.survey();
        let planned = |step: &&Step| host_of(step) == Some(lost);
        let step = *survey.plan().steps.iter().find(planned).unwrap();
        let control = cell.actuate(&survey);
        let control = control.iter().find(|outcome| outcome.step == step);
        assert_eq!(
            control.and_then(|outcome| outcome.reclaim),
            Some(reclaim),
            "{relisted} {kind:?}"
        );
        let (mut cell, lost) = lost_standby(relisted);
        while cell.now_us < at {
            cell.tick();
        }
        let survey = cell.survey();
        let detaches_before = detaches(&cell).len();
        plant_successor(&cell, lost, kind);
        let planted = cell.volume(1);
        let outcomes = cell.actuate(&survey);
        let outcome = outcomes
            .iter()
            .find(|outcome| outcome.step == step)
            .unwrap();
        assert_eq!(
            outcome.verdict,
            Verdict::Wait(Reason::Moved),
            "{relisted} {kind:?}"
        );
        assert_eq!(outcome.reclaim, None);
        assert_eq!(detaches(&cell).len(), detaches_before);
        assert_eq!(cell.volume(1), planted);
    }
}

#[test]
fn an_end_on_one_shard_is_no_loss_evidence_for_another_shards_slot() {
    let mut cell = Cell::with(6, 2, true, config_of(8).validate().unwrap());
    cell.drain(host(2));
    let recording =
        |step: &Step| matches!(step, Step::RecordAttach { shard: at, .. } if *at == shard(2));
    let planned = cell.planned(recording);
    let held = planned.plan().steps.iter().find_map(|step| match *step {
        Step::RecordAttach {
            shard: at, host, ..
        } if at == shard(2) => Some(host),
        _ => None,
    });
    let held = held.unwrap();
    let roles = cell.shard(1);
    assert!(held != roles.owner && Some(held) != roles.standby);
    assert!(cell.volume(1).live(held).is_none());
    record_entry(&cell, held);
    let other = (1..=6)
        .map(host)
        .find(|&h| h != held && h != cell.shard(2).owner && h != host(2));
    let mut survey = cell.survey();
    let end = Step::End {
        shard: shard(1),
        host: held,
        fenced: false,
    };
    let reserve = Step::Reserve {
        shard: shard(2),
        host: other.unwrap(),
        target: Target::of(&cell.shard(2)),
    };
    survey.edit().plan.steps = vec![end, reserve];
    let outcomes = cell.actuate(&survey);
    assert_eq!(outcome_of(&outcomes, ending).reclaim, Some(Reclaim::Ended));
    let taken = crate::failover::standbys::Refusal::Taken;
    let refused = outcome_of(&outcomes, reserving);
    assert_eq!(refused.verdict, Verdict::Wait(Reason::Population(taken)));
    let census = census_of(cell.store()).unwrap();
    assert_eq!(census.slot(shard(2)).unwrap().host, held);
}

#[test]
fn a_lost_slot_host_whose_pair_key_refuses_its_end_keeps_its_attach_and_is_replaced() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let lost = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(lost.get());
    cell.lose(lost.get());
    let end = Step::End {
        shard: shard(1),
        host: lost,
        fenced: false,
    };
    let mut planned = false;
    for _ in 0..200 {
        let survey = cell.survey();
        planned = survey.plan().steps.contains(&end);
        if planned {
            break;
        }
        cell.actuate(&survey);
        cell.now_us += 10 * S;
    }
    assert!(planned, "the plan ends the lost host's attach");
    plant_volume(&cell, 1, |held| {
        let attach = held.live(lost).unwrap();
        let pair = Pair {
            key: attachment_key(attach + 4).unwrap(),
            ..crate::failover::evidence_tests::pair(lost.get() as u8, 1, 1)
        };
        held.pairs.push(RecordedPair {
            host: lost,
            attach,
            pair,
            limits: None,
        });
    });
    cell.now_us += 10 * S;
    let mut seen = Vec::new();
    for _ in 0..60 {
        let (_, outcomes) = cell.tick();
        seen.extend(outcomes);
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    let standby = cell.shard(1).standby;
    assert!(standby.is_some_and(|named| named != lost), "{seen:?}");
    assert!(!seen.iter().any(|outcome| outcome.step == end), "{seen:?}");
    assert!(cell.volume(1).live(lost).is_some());
    cell.clean();
}

/// Runs the loop until shard 1's slot host holds a live, enrolled attach while the record names no standby, the
/// tick before its designation, and returns that host.
pub(super) fn enrolled_slot_host(cell: &mut Cell) -> Host {
    cell.run_until(40, |cell| {
        let held = cell.volume(1);
        let second = hosts_of(&held).get(1).copied();
        second.is_some_and(|host| held.enrolled(host).is_some())
    });
    let enrolled = hosts_of(&cell.volume(1))[1];
    assert_eq!(cell.shard(1).standby, None);
    assert_eq!(slot_host(cell), enrolled);
    enrolled
}

/// Ticks the loop until shard 1's record names a standby, 60 ticks at most, and returns the steps it planned and
/// their outcomes.
fn until_designated(cell: &mut Cell) -> (Vec<Step>, Vec<Outcome>) {
    let (mut planned, mut seen) = (Vec::new(), Vec::new());
    for _ in 0..60 {
        let (survey, outcomes) = cell.tick();
        planned.extend(survey.plan().steps.iter().copied());
        seen.extend(outcomes);
        if cell.shard(1).standby.is_some() {
            break;
        }
    }
    (planned, seen)
}

fn enrolls(step: &Step, of: Host) -> bool {
    match *step {
        Step::RecordAttach { host, .. }
        | Step::Attach { host, .. }
        | Step::Designate { host, .. } => host == of,
        _ => false,
    }
}

/// A draining slot host whose recorded pair is under a key other than its entry's and no spent key, which a retained
/// record can hold (KEY-PER-ATTACH), takes no designation: its attach takes no end and stays live, the reservation
/// moves its slot as it does for a lost host, and the loop designates the slot's new host.
#[test]
fn a_draining_slot_host_whose_pair_key_refuses_its_end_is_not_designated_and_its_slot_moves() {
    let mut cell = Cell::new(6, 1);
    let drained = enrolled_slot_host(&mut cell);
    plant_volume(&cell, 1, |held| {
        let attach = held.live(drained).unwrap();
        let recorded = held.pairs.iter_mut().find(|pair| pair.attach == attach);
        let older = crate::failover::evidence_tests::pair(drained.get() as u8, 3, 7).key;
        assert_ne!(Some(older), attachment_key(attach));
        recorded.unwrap().pair.key = older;
    });
    cell.drain(drained);
    let (planned, seen) = until_designated(&mut cell);
    let standby = cell.shard(1).standby;
    assert!(standby.is_some_and(|named| named != drained), "{seen:?}");
    let step = planned.iter().find(|step| enrolls(step, drained));
    assert_eq!(step, None, "a step enrolls the draining host");
    let end = Step::End {
        shard: shard(1),
        host: drained,
        fenced: false,
    };
    assert!(!planned.contains(&end), "{planned:?}");
    assert!(cell.volume(1).enrolled(drained).is_some());
    assert_eq!(Some(slot_host(&cell)), standby);
    cell.clean();
}

/// A draining slot host whose live entry binds no instance, which a retained format-2 record can hold, takes no
/// designation: the reservation moves its slot, the new host's attach record binds the entry in the same write, and
/// the loop then ends the drained host's attach and designates the slot's new host.
#[test]
fn a_draining_slot_host_whose_entry_binds_no_instance_yields_its_slot_and_is_ended_once_bound() {
    let mut cell = Cell::new(6, 1);
    let drained = enrolled_slot_host(&mut cell);
    plant_volume(&cell, 1, |held| {
        let attach = held.live(drained).unwrap();
        let entry = held.events.iter_mut().find(|event| event.seq == attach);
        entry.unwrap().instance = None;
    });
    cell.drain(drained);
    let (planned, seen) = until_designated(&mut cell);
    let standby = cell.shard(1).standby;
    assert!(standby.is_some_and(|named| named != drained), "{seen:?}");
    let step = planned.iter().find(|step| enrolls(step, drained));
    assert_eq!(step, None, "a step enrolls the draining host");
    let end = Step::End {
        shard: shard(1),
        host: drained,
        fenced: false,
    };
    let mut seen = seen;
    for _ in 0..40 {
        if cell.volume(1).ended(drained) {
            break;
        }
        seen.extend(cell.tick().1);
    }
    let ended = seen.iter().find(|outcome| outcome.step == end);
    assert_eq!(
        ended.and_then(|outcome| outcome.reclaim),
        Some(Reclaim::Ended)
    );
    assert!(cell.volume(1).ended(drained));
    assert_eq!(Some(slot_host(&cell)), standby);
    cell.clean();
}

#[test]
fn a_shard_that_leaves_the_directory_keeps_its_detach_time_for_the_settle_time() {
    for lingers in [false, true] {
        let mut config = config_of(8);
        config.attach_stuck_us = 120 * S;
        let (stuck, settle) = (config.attach_stuck_us, config.detach_settle_us);
        assert!(stuck < settle);
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        while cell.now_us < START + settle {
            cell.tick();
        }
        let lost = cell.shard(1).standby.unwrap();
        if lingers {
            let faults = &mut cell.fixture.world.faults.detach;
            faults.push_back(DetachFault::Lingers);
        }
        cell.lose(lost.get());
        let seen = run(&mut cell, 200, |cell| !detaches(cell).is_empty());
        let detached = reclaims_of(&seen, lost).last().unwrap().0;
        cell.now_us = detached + stuck;
        let mut delisted = cell.survey();
        delisted.edit().plan.steps.clear();
        delisted
            .edit()
            .observation
            .zone
            .as_mut()
            .unwrap()
            .shards
            .clear();
        cell.actuate(&delisted);
        cell.now_us += 10 * S;
        assert!(cell.now_us < detached + settle);
        let survey = cell.survey();
        let outcomes = cell.actuate(&survey);
        let early = match lingers {
            true => outcome_of(&outcomes, detaching),
            false => outcome_of(&outcomes, releasing),
        };
        assert_eq!(
            (early.verdict, early.reclaim),
            (Verdict::Wait(Reason::Settling), None),
            "lingers {lingers}"
        );
        assert_eq!(detaches(&cell).len(), 1, "lingers {lingers}");
        assert!(cell.zone.clean.is_empty(), "lingers {lingers}");
    }
}

#[test]
fn a_kept_listing_is_dropped_when_its_shard_reads_another_volume_or_leaves_the_directory() {
    let kept = || {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, |cell| cell.shard(1).standby.is_some());
        let lost = cell.shard(1).standby.unwrap();
        cell.lose(lost.get());
        run(&mut cell, 300, |cell| !cell.zone.clean.is_empty());
        cell
    };
    let next = |cell: &mut Cell, change: &dyn Fn(&mut Survey)| {
        let mut survey = cell.survey();
        survey.edit().plan.steps.clear();
        change(&mut survey);
        cell.actuate(&survey);
        cell.zone.clean.len()
    };
    let flipped = |survey: &mut Survey| {
        let view = survey.edit().observation.zone.as_mut().unwrap();
        let records = view.shards[0].records.as_mut().unwrap().as_mut().unwrap();
        records.active.volume = VolumeId::new("vol-0f1").unwrap();
    };
    let delisted = |survey: &mut Survey| {
        survey
            .edit()
            .observation
            .zone
            .as_mut()
            .unwrap()
            .shards
            .clear();
    };
    assert_eq!(next(&mut kept(), &flipped), 0);
    assert_eq!(next(&mut kept(), &delisted), 0);
}

#[test]
fn the_stuck_clocks_of_a_shard_that_leaves_the_directory_are_dropped_and_outlast_a_failed_read() {
    use crate::failover::zone_loop::observe::Source;
    use crate::storage::store::StoreError;
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, |cell| hosts_of(&cell.volume(1)).len() == 2);
    let waiting = hosts_of(&cell.volume(1))[1];
    cell.unenrolled.push(waiting.get());
    cell.run_until(20, |cell| !cell.zone.attached.is_empty());
    let clocks = |cell: &Cell| (cell.zone.sighted.len(), cell.zone.attached.len());
    assert_eq!(clocks(&cell), (1, 1));
    let mut survey = cell.survey();
    let view = survey.edit().observation.zone.as_mut().unwrap();
    view.shards[0].records = Err(Source::Store(StoreError::Unavailable));
    cell.zone.stuck(survey.observation(), cell.now_us);
    assert_eq!(clocks(&cell), (1, 1));
    survey
        .edit()
        .observation
        .zone
        .as_mut()
        .unwrap()
        .shards
        .clear();
    cell.zone.stuck(survey.observation(), cell.now_us);
    assert_eq!(clocks(&cell), (0, 0));
}

/// `enrolls` controls whether the third host enrolls a pair before the zone loss.
fn zone_lost_with_a_third_entry(enrolls: bool) -> (Cell, Host, Vec<(Survey, Vec<Outcome>)>) {
    let mut cell = Cell::new(6, 1);
    cell.drops = false;
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let record = cell.shard(1);
    let roles = [record.owner, record.standby.unwrap()];
    let third = (1..=6).map(host).find(|h| !roles.contains(h)).unwrap();
    if !enrolls {
        cell.unenrolled.push(third.get());
    }
    record_entry(&cell, third);
    cell.fixture.world.attach(volume(1), instance(third.get()));
    cell.tick();
    let held = cell.volume(1);
    assert!(held.live(third).is_some());
    assert_eq!(held.enrolled(third).is_some(), enrolls);
    if enrolls {
        cell.lose(third.get());
        cell.run_until(60, |cell| cell.volume(1).ended(third));
    }
    for n in (1..=6)
        .filter(|&n| !cell.silent.contains(&n))
        .collect::<Vec<_>>()
    {
        cell.lose(n);
    }
    let mut seen = Vec::new();
    for _ in 0..60 {
        let ticked = cell.tick();
        let held = zone_held(&ticked.0);
        seen.push(ticked);
        if cell.volume(1).ended(third) && held {
            return (cell, third, seen);
        }
    }
    panic!("no held zone with the third host's entry ended within 60 ticks");
}

/// Whether `survey` reads every host of its zone `Lost` or `Unknown` and plans under the zone host hold.
fn zone_held(survey: &Survey) -> bool {
    let view = survey.observation().zone.as_ref().unwrap();
    let bad = |verdict| matches!(verdict, HostEvidence::Lost | HostEvidence::Unknown);
    survey.plan().holds.zone_host && view.hosts.iter().all(|held| bad(held.verdict))
}

/// Under the zone host hold, with every host of the zone reading `Lost` or `Unknown`, the loop ends an unenrolled
/// non-role entry (`Zone::ends`), and on a later tick, still under the hold, `Zone::unwinds` plans its `Detach` and
/// the loop sends that request into the zone. The hold blocks the recording of a new attach.
#[test]
fn under_the_zone_host_hold_an_unenrolled_non_role_entry_is_ended_and_its_detach_is_sent() {
    let (mut cell, third, mut seen) = zone_lost_with_a_third_entry(false);
    let ending = |step: &Step| matches!(*step, Step::End { host, .. } if host == third);
    let (survey, outcomes) = seen.last().unwrap();
    assert!(zone_held(survey), "{:?}", survey.plan().holds);
    assert!(survey.plan().steps.iter().any(ending));
    assert_eq!(outcome_of(outcomes, ending).reclaim, Some(Reclaim::Ended));
    assert!(detaches(&cell).is_empty());
    let detaching = |step: &Step| matches!(*step, Step::Detach { host, .. } if host == third);
    for _ in 0..10 {
        seen.push(cell.tick());
        if !detaches(&cell).is_empty() {
            break;
        }
    }
    let (survey, outcomes) = seen.last().unwrap();
    assert!(zone_held(survey), "{:?}", survey.plan().holds);
    assert!(
        survey.plan().steps.iter().any(detaching),
        "{:?}",
        survey.plan().steps
    );
    let sent = outcome_of(outcomes, detaching);
    assert_eq!(sent.reclaim, Some(Reclaim::DetachRequested), "{sent:?}");
    assert_eq!(detaches(&cell), [instance(third.get())]);
    cell.clean();
}

/// Under the zone host hold, the loop ends an entry whose pair stays recorded, and `Zone::unwinds` holds its
/// `Detach` until a tenure drops the pair. A stopped zone retains the pair, so the entry stays attached.
#[test]
fn under_the_zone_host_hold_an_ended_entry_whose_pair_is_recorded_takes_no_detach() {
    let (mut cell, third, mut seen) = zone_lost_with_a_third_entry(true);
    let from = seen.len() - 1;
    assert!(cell.volume(1).ended(third));
    for _ in 0..30 {
        seen.push(cell.tick());
    }
    let unwinding = |step: &Step| matches!(*step, Step::Detach { host, .. } | Step::ReleaseAttach { host, .. } if host == third);
    for (survey, _) in &seen[from..] {
        assert!(zone_held(survey), "{:?}", survey.plan().holds);
        assert!(
            !survey.plan().steps.iter().any(unwinding),
            "{:?}",
            survey.plan().steps
        );
    }
    let held = cell.volume(1);
    let (seq, _) = held.latest(third).unwrap();
    assert!(held.pinned(third, seq).is_some());
    assert!(detaches(&cell).is_empty());
    cell.clean();
}

/// A named standby holds a live, unenrolled attach that this loop never requested, and its shard holds no census
/// entry, so it is the one host the shard reserves. While `Zone::choose` refuses it for its recovery headroom the
/// loop writes nothing, and the entry's sighting ages past `attach_stuck_us`. Once the refusal clears, the loop
/// reserves the standby, requests its attach, and the standby enrolls: nothing ends a named standby's attach, so its
/// stuck entry does not bar it.
#[test]
fn a_named_standby_without_a_census_entry_is_reserved_after_a_refusal_that_outlasts_the_stuck_bound()
 {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    let mut client = owner(cell.store());
    let read = client.read::<VolumeRecord>(Key::Volume(volume(1))).unwrap();
    let mut ended = read.value().clone();
    let seq = ended.live(standby).unwrap();
    let entry = ended.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().kind = EventKind::Ended;
    let read = client.replace(&read, ended).unwrap();
    let mut dropped = read.value().clone();
    dropped.pairs.retain(|pair| pair.host != standby);
    client.replace(&read, dropped).unwrap();
    cell.fixture
        .world
        .detach(volume(1), instance(standby.get()));
    let listed = cell.listed(1);
    let settle = cell.bounds.config().detach_settle_us;
    let clean_at = |at: u64| Listing {
        at,
        instances: &listed,
    };
    let two = [clean_at(cell.now_us), clean_at(cell.now_us + settle)];
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let witness = other
        .detachable(ZONE, &cell.shard(1), volume(1), standby, &[], &[])
        .unwrap();
    let timing = crate::failover::reconcile::Settle {
        requested: 0,
        settle,
    };
    other
        .release_attach(
            &gate,
            &cell.shard(1),
            cell.shard(1).standby,
            &witness,
            &two,
            timing,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert!(gone(&cell, 1, standby));

    // The loop records the standby's next entry at its census slot. The survey that plans the entry's first attach
    // request is not actuated, so the entry stays unrequested and its instance unattached.
    let requests = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == standby);
    cell.planned(requests);
    let entry = (volume(1), cell.volume(1).live(standby).unwrap());
    assert!(cell.volume(1).enrolled(standby).is_none());
    assert!(cell.zone.requests.is_empty());
    let unattached = instance(standby.get());
    assert!(cell.listed(1).iter().all(|id| id != unattached.as_str()));
    // The census loses the shard's entry, as under a store that returns an earlier census.
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
    assert!(census_of(cell.store()).unwrap().slot(shard(1)).is_none());

    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    cell.silent.push(standby.get());
    let sighted_us = cell.now_us;
    while cell.now_us - sighted_us < stuck_us {
        let (survey, outcomes) = tight_tick(&mut cell, standby);
        let held = survey.plan().shards[0];
        assert_eq!((held.state, held.blocker), refused);
        assert!(survey.plan().steps.is_empty(), "{:?}", survey.plan().steps);
        assert!(outcomes.is_empty(), "{outcomes:?}");
    }
    cell.silent.clear();
    let survey = cell.survey();
    let stuck = cell.zone.stuck(survey.observation(), cell.now_us);
    assert!(stuck.contains(&entry), "{stuck:?}");
    assert_eq!(cell.shard(1).standby, Some(standby));

    let reserve = Step::Reserve {
        shard: shard(1),
        host: standby,
        target: Target::of(&cell.shard(1)),
    };
    let calls = cell.attach_calls().len();
    let mut reserved = false;
    let mut seen = Vec::new();
    for _ in 0..60 {
        let (survey, _) = cell.tick();
        reserved |= survey.plan().steps.contains(&reserve);
        seen.push(survey.plan().shards[0]);
        if cell.volume(1).enrolled(standby).is_some() {
            break;
        }
    }
    assert!(reserved, "{seen:?}");
    assert!(cell.volume(1).enrolled(standby).is_some(), "{seen:?}");
    assert_eq!(slot_host(&cell), standby);
    let requested = [(volume(1), instance(standby.get()))];
    assert_eq!(cell.attach_calls()[calls..], requested);
    let (survey, _) = cell.tick();
    assert_eq!(survey.plan().shards[0].state, ShardState::Protected);
    cell.clean();
}

/// Two shards share one in-flight unit (`enroll_inflight_max = 1`). Each names a standby whose entry was released,
/// shard 1 first. Shard 1's standby holds its next entry, live, unenrolled and never requested by this loop, the
/// census loses both entries, and a refusal of every host for recovery headroom outlasts `attach_stuck_us`, so the
/// sighting of that entry ages past the bound while neither shard starts. Once the refusal clears, shard 1's
/// reservation takes the unit and keeps it on every tick until the standby enrolls, and the plan reserves no host
/// for shard 2 before then: the survey that finds the census entry on the standby, with its attach open and its
/// instance unlisted, ends the sighting, and the first attach request starts the entry's clock.
#[test]
fn a_named_standby_reserved_after_its_sighting_aged_keeps_its_inflight_unit_until_it_enrolls() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    config.enroll_inflight_max = 1;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.run_until(80, Cell::designated);
    let standby = cell.shard(1).standby.unwrap();
    release_named(&mut cell, 1, standby);
    let requests = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == standby);
    let reserves = |step: &Step| matches!(step, Step::Reserve { .. });
    cell.planned(requests);
    let entry = (volume(1), cell.volume(1).live(standby).unwrap());
    assert!(!cell.zone.requests.contains_key(&entry));
    let other = cell.shard(2).standby.unwrap();
    release_named(&mut cell, 2, other);
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();

    let refused = (ShardState::NoCandidate, Some(Blocker::Headroom));
    let roomy = cell.fixture.headroom;
    cell.fixture.headroom.recovery = Gauge::known(2, 2);
    let sighted_us = cell.now_us;
    while cell.now_us - sighted_us < stuck_us {
        let (survey, outcomes) = cell.tick();
        for held in &survey.plan().shards {
            assert_eq!((held.state, held.blocker), refused);
        }
        assert_eq!(survey.plan().inflight, 0);
        assert!(outcomes.is_empty(), "{outcomes:?}");
    }
    cell.fixture.headroom = roomy;
    let survey = cell.survey();
    let stuck = cell.zone.stuck(survey.observation(), cell.now_us);
    assert!(stuck.contains(&entry), "{stuck:?}");

    // The standby's instance attaches at the first request, and the host enrolls three ticks after its reservation.
    cell.unenrolled.push(standby.get());
    let reserve = Step::Reserve {
        shard: shard(1),
        host: standby,
        target: Target::of(&cell.shard(1)),
    };
    let calls = cell.attach_calls().len();
    let mut units = Vec::new();
    let mut reserved = None;
    for tick in 0..60 {
        let (survey, _) = cell.tick();
        if reserved.is_none() && survey.plan().steps.contains(&reserve) {
            reserved = Some(tick);
        }
        let started: Vec<_> = (survey.plan().steps.iter())
            .filter(|step| reserves(step))
            .map(Step::shard)
            .collect();
        units.push((tick, survey.plan().inflight, started));
        assert!(survey.plan().inflight <= 1, "{reserved:?} {units:?}");
        if reserved.is_some_and(|at| tick == at + 3) {
            cell.unenrolled.clear();
        }
        if cell.volume(1).enrolled(standby).is_some() {
            break;
        }
    }
    assert!(cell.volume(1).enrolled(standby).is_some(), "{units:?}");
    let waited = &units[reserved.unwrap()..];
    assert_eq!(waited.len(), 5, "{units:?}");
    assert_eq!(waited[0].2, [shard(1)], "{units:?}");
    let held = |(_, unit, started): &(usize, usize, Vec<_>)| *unit == 1 && started.is_empty();
    assert!(waited[1..].iter().all(held), "{units:?}");
    let requested = [(volume(1), instance(standby.get()))];
    assert_eq!(cell.attach_calls()[calls..], requested);

    let protected = |survey: &Survey| {
        let mut shards = survey.plan().shards.iter();
        shards.all(|held| held.state == ShardState::Protected)
    };
    let mut last = cell.tick().0;
    for _ in 0..60 {
        if protected(&last) {
            break;
        }
        assert!(last.plan().inflight <= 1, "{:?}", last.plan());
        last = cell.tick().0;
    }
    assert!(protected(&last), "{:?}", last.plan());
    assert_eq!(cell.shard(1).standby, Some(standby));
    cell.clean();
}

/// The scene the tests of a named standby's aged sighting share. Two shards share one in-flight unit
/// (`enroll_inflight_max = 1`) and each names a standby whose entry was released, shard 1's first. Shard 1's
/// standby holds its next entry, live, unenrolled and never requested by this loop, and `change` runs once that
/// entry stands. The census then loses both entries, and a refusal of every host for recovery headroom outlasts
/// `attach_stuck_us` (120 s), so the entry's sighting ages past the bound while neither shard starts. Returns the
/// cell with the refusal cleared and the entry in the stuck set, the standby and the entry.
pub(super) fn aged_standby(change: impl FnOnce(&Cell, Host)) -> (Cell, Host, (VolumeId, u32)) {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    config.enroll_inflight_max = 1;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    cell.run_until(80, Cell::designated);
    let standby = cell.shard(1).standby.unwrap();
    release_named(&mut cell, 1, standby);
    cell.planned(|step| matches!(step, Step::Attach { host, .. } if *host == standby));
    let entry = (volume(1), cell.volume(1).live(standby).unwrap());
    change(&cell, standby);
    let other = cell.shard(2).standby.unwrap();
    release_named(&mut cell, 2, other);
    let mut census = reconciler_client(cell.store());
    let read = census.read::<Census>(Key::Standbys(ZONE)).unwrap();
    census.replace(&read, Census::empty(ZONE)).unwrap();
    let roomy = cell.fixture.headroom;
    cell.fixture.headroom.recovery = Gauge::known(2, 2);
    let sighted_us = cell.now_us;
    while cell.now_us - sighted_us < stuck_us {
        let (_, outcomes) = cell.tick();
        assert!(outcomes.is_empty(), "{outcomes:?}");
    }
    cell.fixture.headroom = roomy;
    let survey = cell.survey();
    let stuck = cell.zone.stuck(survey.observation(), cell.now_us);
    assert!(stuck.contains(&entry), "{stuck:?}");
    (cell, standby, entry)
}

/// [`aged_standby`] with the entry as the loop recorded it, run on until the loop has reserved the standby's
/// census slot again at the record's target.
pub(super) fn reserved_aged_standby() -> (Cell, Host, (VolumeId, u32)) {
    let (mut cell, standby, entry) = aged_standby(|_, _| ());
    let reserve = Step::Reserve {
        shard: shard(1),
        host: standby,
        target: Target::of(&cell.shard(1)),
    };
    let reserved = cell.run_until(5, |cell| {
        let census = census_of(cell.store()).unwrap();
        census.slot(shard(1)).is_some()
    });
    assert_eq!(reserved.last().map(|outcome| outcome.step), Some(reserve));
    (cell, standby, entry)
}

/// The device-failure hold of a slot host withholds its attach request (`Zone::enroll`), and the survey that finds
/// the host's entry on its own slot at the record's target, with its attach open and its instance unlisted, ends
/// the entry's sighting all the same: the entry waits for its first attach request for the hold's length. Two
/// shards share one in-flight unit, and shard 1's named standby holds a never-requested entry whose sighting aged
/// past `attach_stuck_us` with no census entry, as in the test above. From the tick behind its reservation the
/// standby reports the hold for twice the stuck bound: on every held tick the plan requests no attach, the entry
/// has no sighting and no request time, the slot keeps its unit and no host is reserved for shard 2. The request
/// goes out on the tick the hold ends, and the plan counts at most one unit until the standby enrolls. A sighting
/// left to age under the hold would return the unit to shard 2, and the request behind the hold would take it
/// back.
#[test]
fn a_named_standby_under_its_device_hold_loses_its_sighting_and_keeps_its_inflight_unit() {
    use crate::failover::report::Phase as OwnerPhase;

    let (mut cell, standby, entry) = reserved_aged_standby();
    let stuck_us = cell.bounds.config().attach_stuck_us;
    let requests = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == standby);
    let reserves = |step: &Step| matches!(step, Step::Reserve { .. });

    // The owner reports its volume serving, so the plan reaches `Zone::enroll`, where the slot host's hold
    // withholds the step, and not the guard that stops a shard whose owner's entry is unresolved.
    let mut serving = super::observe::entry("vol-0a", 1, cell.shard(1).generation.get(), 1);
    serving.volume = volume(1);
    serving.phase = Some(OwnerPhase::Serving);
    let mut hold = serving;
    hold.phase = Some(OwnerPhase::Held);
    let (owner, holder) = (cell.shard(1).owner.get(), standby.get());
    let calls = cell.attach_calls().len();
    let held_from = cell.now_us;
    while cell.now_us - held_from < 2 * stuck_us {
        let survey = cell.survey_of(|number| match number {
            number if number == holder => vec![hold],
            number if number == owner => vec![serving],
            _ => Vec::new(),
        });
        let plan = survey.plan();
        let held = plan.shards[0];
        assert!(
            matches!(held.state, ShardState::Enrolling { host, .. } if host == standby),
            "{held:?}"
        );
        assert_eq!(held.blocker, Some(Blocker::DeviceFailureHold));
        assert!(!plan.steps.iter().any(requests), "{:?}", plan.steps);
        assert!(!plan.steps.iter().any(reserves), "{:?}", plan.steps);
        assert_eq!(plan.inflight, 1, "{:?}", plan.shards);
        assert!(!cell.zone.sighted.contains_key(&entry));
        assert!(!cell.zone.requests.contains_key(&entry));
        cell.actuate(&survey);
        cell.after_actuate();
    }
    assert_eq!(cell.attach_calls().len(), calls);

    let (survey, _) = cell.tick();
    assert!(
        survey.plan().steps.iter().any(requests),
        "{:?}",
        survey.plan()
    );
    assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
    let requested = [(volume(1), instance(standby.get()))];
    assert_eq!(cell.attach_calls()[calls..], requested);
    for _ in 0..60 {
        if cell.volume(1).enrolled(standby).is_some() {
            break;
        }
        let (survey, _) = cell.tick();
        assert!(survey.plan().inflight <= 1, "{:?}", survey.plan());
    }
    assert!(cell.volume(1).enrolled(standby).is_some());
    cell.clean();
}

/// A listing that cannot tell whether a waiting entry's instance is attached keeps the entry's sighting and keeps
/// the entry out of that survey's stuck set, so the slot holds its in-flight unit through the unread survey. Two
/// shards share one in-flight unit, and shard 1's named standby holds a never-requested entry whose sighting aged
/// past `attach_stuck_us` with no census entry, as in the tests above. On the tick behind its reservation the
/// row of shard 1's volume holds an identifier that does not parse, so the volume's listing reads unknown and the
/// plan requests no attach. The row reads again one tick later. The plan counts at most one unit on every tick and
/// reserves no host for shard 2 before the standby enrolls; with the entry left in the stuck set of the unread
/// survey, that tick reserves shard 2 and the next counts two units.
#[test]
fn a_named_standby_whose_listing_reads_unknown_behind_its_reservation_keeps_its_inflight_unit() {
    unread_behind_reservation(false);
}

/// The scene of the test above with the standby's own instance in the unreadable row, beside the identifier that
/// does not parse: a raw row shows the instance, and the listing, read whole as the plan reads it, still cannot
/// tell. The survey leaves the sighting unjudged as in the test above, so the slot keeps its unit; with the raw row
/// read as a show, the unread survey counts no unit and reserves shard 2, and the next counts two.
#[test]
fn a_named_standby_whose_instance_shows_beside_an_unreadable_identifier_behind_its_reservation_keeps_its_inflight_unit()
 {
    unread_behind_reservation(true);
}

/// The scene of the two tests above; with `beside`, the unreadable row also holds the standby's own instance.
fn unread_behind_reservation(beside: bool) {
    let (mut cell, standby, entry) = reserved_aged_standby();
    let requests = |step: &Step| matches!(step, Step::Attach { host, .. } if *host == standby);
    let reserves = |step: &Step| matches!(step, Step::Reserve { .. });

    let own = instance(standby.get());
    let unreadable = |cell: &mut Cell, listed: bool| {
        let mut rows = cell.fixture.world.volumes.iter_mut();
        let row = rows.find(|row| row.volume == volume(1)).unwrap();
        (row.attachments).retain(|id| id != "i-unreadable" && !(beside && id == own.as_str()));
        if listed {
            row.attachments.push("i-unreadable".to_owned());
        }
        if listed && beside {
            row.attachments.push(own.as_str().to_owned());
        }
    };
    // The fixture enrolls a host whose instance a raw row shows; the second case holds that back for its tick.
    if beside {
        cell.unenrolled.push(standby.get());
    }
    unreadable(&mut cell, true);
    let calls = cell.attach_calls().len();
    let (survey, _) = cell.tick();
    unreadable(&mut cell, false);
    cell.unenrolled.clear();
    let view = survey.observation().zone.as_ref().unwrap();
    assert!(view.listing(volume(1)).is_none());
    assert!(view.listing(volume(2)).is_some());
    let plan = survey.plan();
    assert!(!plan.steps.iter().any(requests), "{:?}", plan.steps);
    assert_eq!(plan.inflight, 1, "{beside}: {:?}", plan.shards);
    assert!(!plan.steps.iter().any(reserves), "{:?}", plan.steps);
    assert!(cell.zone.sighted.contains_key(&entry));
    assert_eq!(cell.attach_calls().len(), calls);

    let (survey, _) = cell.tick();
    assert!(
        survey.plan().steps.iter().any(requests),
        "{:?}",
        survey.plan()
    );
    assert_eq!(survey.plan().inflight, 1, "{:?}", survey.plan());
    assert!(!cell.zone.sighted.contains_key(&entry));
    let requested = [(volume(1), instance(standby.get()))];
    assert_eq!(cell.attach_calls()[calls..], requested);
    for _ in 0..60 {
        if cell.volume(1).enrolled(standby).is_some() {
            break;
        }
        let (survey, _) = cell.tick();
        assert!(survey.plan().inflight <= 1, "{:?}", survey.plan());
    }
    assert!(cell.volume(1).enrolled(standby).is_some());
    cell.clean();
}

/// A named standby whose entry can take no attach request keeps its aged sighting judged on its own slot: with the
/// volume record altered by `change` in the scene of [`aged_standby`], the survey behind the standby's reservation
/// reads the entry stuck, so its slot counts no unit and shard 2 starts on that tick. No request goes out, so
/// nothing takes the unit back: no tick counts two units, and shard 2 ends `Protected`. With `attached` false the
/// listing omits the standby's own instance and the attach step alarms `Binding`; with `attached` true the listing
/// shows that instance, and the plan reads the shard attached and plans no step for it.
fn unrequestable_standby_returns_its_unit(change: impl FnOnce(&Cell, Host), attached: bool) {
    let (mut cell, standby, entry) = aged_standby(change);
    if attached {
        (cell.fixture.world).attach(volume(1), instance(standby.get()));
    }
    let calls = cell.attach_calls().len();
    let reserve = Step::Reserve {
        shard: shard(1),
        host: standby,
        target: Target::of(&cell.shard(1)),
    };
    let starts =
        |step: &Step| matches!(step, Step::Reserve { shard: started, .. } if *started == shard(2));
    let mut reserved = None;
    let mut units = Vec::new();
    let mut protected = false;
    for tick in 0..40 {
        let (survey, _) = cell.tick();
        let plan = survey.plan();
        units.push((tick, plan.inflight));
        assert!(plan.inflight <= 1, "{units:?}");
        match reserved {
            None if plan.steps.contains(&reserve) => reserved = Some(tick),
            Some(at) if tick == at + 1 => {
                assert_eq!(plan.inflight, 0, "{:?}", plan.shards);
                assert!(plan.steps.iter().any(starts), "{:?}", plan.steps);
            }
            _ => {}
        }
        protected = plan.shards[1].state == ShardState::Protected;
        if protected {
            break;
        }
    }
    assert!(protected, "{reserved:?} {units:?}");
    assert!(cell.zone.sighted.contains_key(&entry));
    assert!(!cell.zone.requests.contains_key(&entry));
    let requested = cell.attach_calls()[calls..].to_vec();
    assert!(
        requested.iter().all(|(listed, _)| *listed == volume(2)),
        "{requested:?}"
    );
}

/// A named standby's entry that binds no instance, which a retained format-2 record can hold, returns its slot's
/// in-flight unit at the stuck bound: see [`unrequestable_standby_returns_its_unit`].
#[test]
fn a_named_standby_whose_entry_binds_no_instance_returns_its_inflight_unit_at_the_stuck_bound() {
    unrequestable_standby_returns_its_unit(|cell, standby| rebind(cell, standby, None), false);
}

/// A named standby's entry that binds another instance than the directory lists for its host returns its slot's
/// in-flight unit at the stuck bound, though a readable listing omits the entry's instance: see
/// [`unrequestable_standby_returns_its_unit`].
#[test]
fn a_named_standby_whose_entry_binds_another_instance_returns_its_inflight_unit_at_the_stuck_bound()
{
    let other = |cell: &Cell, standby: Host| rebind(cell, standby, Some(instance(99)));
    unrequestable_standby_returns_its_unit(other, false);
}

/// A named standby whose own entry binds its instance returns its slot's in-flight unit at the stuck bound while
/// another live entry of the volume record binds none: the attach step requires BIND-AT-ATTACH of the whole
/// record and alarms `Binding` with no request. See [`unrequestable_standby_returns_its_unit`].
#[test]
fn a_named_standby_of_a_record_whose_other_binding_fails_returns_its_inflight_unit_at_the_stuck_bound()
 {
    unrequestable_standby_returns_its_unit(|cell, _| unbind_owner(cell), false);
}

/// A named standby whose own instance the listing shows, under an entry that binds another instance or none,
/// returns its slot's in-flight unit at the stuck bound. The plan reads the shard attached and plans no step, so no
/// request and no alarm comes. Under an entry bound to another instance the host's enrollment is refused
/// (`StandbyRefusal::Binding`), and under an entry that binds none the host has not enrolled yet: either way the
/// aged sighting is read, as for any attached host that has not enrolled. See
/// [`unrequestable_standby_returns_its_unit`].
#[test]
fn a_named_standby_attached_under_an_entry_bound_to_another_instance_or_none_returns_its_inflight_unit()
 {
    for to in [Some(instance(99)), None] {
        unrequestable_standby_returns_its_unit(|cell, standby| rebind(cell, standby, to), true);
    }
}

/// A named standby whose entry can take no attach request returns its slot's in-flight unit by its clock though
/// the entry never left its own slot. The shard names a standby whose entry was released, so the standby holds
/// its next entry, live, unenrolled and never requested, on its own slot at the record's target, where an entry
/// that waits for its first request gets no sighting. Then the entry is bound to another instance than the
/// directory lists for its host: the attach step alarms `Binding` with no request, and the first survey that
/// finds the record so starts the entry's sighting. The slot counts its in-flight unit until that sighting is
/// `attach_stuck_us` old and none from the bound on, so the unit goes to the zone's other starts
/// (`Zone::holds_slot`). No request comes to take it back.
#[test]
fn a_named_standby_that_can_take_no_request_on_its_own_slot_returns_its_inflight_unit_at_the_stuck_bound()
 {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(80, Cell::designated);
    let standby = cell.shard(1).standby.unwrap();
    release_named(&mut cell, 1, standby);
    cell.planned(|step| matches!(step, Step::Attach { host, .. } if *host == standby));
    let entry = (volume(1), cell.volume(1).live(standby).unwrap());
    assert!(!cell.zone.sighted.contains_key(&entry));
    assert!(!cell.zone.requests.contains_key(&entry));
    rebind(&cell, standby, Some(instance(99)));
    let calls = cell.attach_calls().len();
    let refused_us = cell.now_us;

    let alarm = Verdict::Alarm(Reason::Binding);
    while cell.now_us - refused_us < stuck_us + 50 * S {
        let at = cell.now_us;
        let (survey, outcomes) = cell.tick();
        let units = usize::from(at - refused_us < stuck_us);
        assert_eq!(
            survey.plan().inflight,
            units,
            "{at}: {:?}",
            survey.plan().shards
        );
        assert!(outcomes.iter().any(|outcome| outcome.verdict == alarm));
    }
    let sighting = cell.zone.sighted.get(&entry);
    assert_eq!(sighting.map(|held| held.1), Some(refused_us));
    assert!(!cell.zone.requests.contains_key(&entry));
    assert_eq!(cell.attach_calls().len(), calls);
    assert_eq!(cell.shard(1).standby, Some(standby));
}

/// A named standby whose last attach request ages past `attach_stuck_us` under the operator hold takes its census
/// entry back at the target an owner bump sets, and its attach requests go on until it enrolls.
#[test]
fn a_named_standby_whose_last_attach_request_aged_takes_its_entry_back_after_an_owner_bump() {
    let mut config = config_of(8);
    config.attach_stuck_us = 120 * S;
    let stuck_us = config.attach_stuck_us;
    let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
    cell.run_until(40, |cell| cell.shard(1).standby.is_some());
    let standby = cell.shard(1).standby.unwrap();
    let mut client = owner(cell.store());
    let read = client.read::<VolumeRecord>(Key::Volume(volume(1))).unwrap();
    let mut ended = read.value().clone();
    let seq = ended.live(standby).unwrap();
    let entry = ended.events.iter_mut().find(|event| event.seq == seq);
    entry.unwrap().kind = EventKind::Ended;
    let read = client.replace(&read, ended).unwrap();
    let mut dropped = read.value().clone();
    dropped.pairs.retain(|pair| pair.host != standby);
    client.replace(&read, dropped).unwrap();
    cell.fixture
        .world
        .detach(volume(1), instance(standby.get()));
    let listed = cell.listed(1);
    let settle = cell.bounds.config().detach_settle_us;
    let clean = |at: u64| Listing {
        at,
        instances: &listed,
    };
    let two = [clean(cell.now_us), clean(cell.now_us + settle)];
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(cell.store()));
    let witness = other
        .detachable(ZONE, &cell.shard(1), volume(1), standby, &[], &[])
        .unwrap();
    let timing = crate::failover::reconcile::Settle {
        requested: 0,
        settle,
    };
    other
        .release_attach(
            &gate,
            &cell.shard(1),
            cell.shard(1).standby,
            &witness,
            &two,
            timing,
            &[],
            &[],
            || Err(crate::failover::attachments::Unlisted),
        )
        .unwrap();
    assert!(gone(&cell, 1, standby));

    let hold = |cell: &mut Cell, on: bool| {
        let mut held = cell.fixture.listing.clone().unwrap();
        held.version += 1;
        held.zone_hold = on;
        cell.fixture.listing = Some(held);
    };
    cell.fixture
        .world
        .faults
        .attach
        .extend([AttachFault::Unlanded; 3]);
    cell.run_until(40, |cell| !cell.zone.requests.is_empty());
    let entry = (volume(1), cell.volume(1).live(standby).unwrap());
    assert!(cell.volume(1).enrolled(standby).is_none());
    hold(&mut cell, true);
    let last = cell.zone.requests[&entry].last_us;
    cell.run_until(80, |cell| cell.now_us >= last + stuck_us);
    let survey = cell.survey();
    let stuck = cell.zone.stuck(survey.observation(), cell.now_us);
    assert!(stuck.contains(&entry), "{stuck:?}");
    assert_eq!(cell.zone.requests[&entry].last_us, last);

    let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    client.bump(&read).unwrap();
    let bumped = cell.shard(1);
    assert_eq!(bumped.standby, Some(standby));
    hold(&mut cell, false);
    let reserve = Step::Reserve {
        shard: shard(1),
        host: standby,
        target: Target::of(&bumped),
    };
    let mut reserved = false;
    let mut seen = Vec::new();
    for _ in 0..60 {
        let (survey, _) = cell.tick();
        reserved |= survey.plan().steps.contains(&reserve);
        seen.push(survey.plan().shards[0]);
        if cell.volume(1).enrolled(standby).is_some() {
            break;
        }
    }
    assert!(reserved, "{seen:?}");
    assert!(cell.volume(1).enrolled(standby).is_some(), "{seen:?}");
    assert_eq!(slot_host(&cell), standby);
    let (survey, _) = cell.tick();
    assert_eq!(survey.plan().shards[0].state, ShardState::Protected);
    cell.clean();
}

/// The counts of the runs of [`write_run`] one test makes.
#[derive(Default, Debug)]
struct Writes {
    /// New attach entries `record_standby` wrote.
    recorded: u64,
    /// New attaches `record_standby` refused on a record whose `Closed::of` names the pair cap for them.
    capped: u64,
    enrolled: u64,
    ended: u64,
    dropped: u64,
    gone: u64,
    designated: u64,
    takeovers: u64,
    /// Stored records in which a live attach awaiting enrollment reads `PairCap`.
    closed: u64,
    /// Those at `MAX_ATTACHED` live attaches beside an enrolled attach that `end_ready` admits, of a host the shard
    /// record names neither owner nor standby: an attach a capacity end could take.
    crowded: u64,
}

/// The pair cap the writers of one run of [`write_run`] read.
#[derive(Clone, Copy, PartialEq)]
enum Caps {
    /// Every writer reads 3.
    One,
    /// Every writer reads 5 until this draw of the run and 3 from it.
    Lowered(u64),
    /// The plant of the negative control: `record_standby` reads 5, and every other writer and the run's assertions
    /// read 3.
    WideRecorder,
}

/// One seeded run of the writers of shard 1's volume record, each draw one writer for one drawn host. Of 21 draws,
/// 6 call the reconciler's `record_standby`, 6 the host's `enroll_standby`, 3 the reconciler's `end_attach`, 1 the
/// owner's drop of ended pairs, 3 the reconciler's gone mark of an ended entry after its detach, and 2 a takeover by
/// the enrolled named standby or a designation of another enrolled host, so an ended pair outlasts several other
/// writes, as it does while its owner withholds the drop. The record's writers read the cell's pair cap as `caps`
/// states. Up to the draw that lowers the cap, and in every draw of a run that lowers none, it asserts after the draw
/// that the stored record's pairs and live attaches awaiting enrollment stay within the cell's cap and that no such
/// attach reads `PairCap`; from the lowering draw it asserts that no write adds to a record that stands at the cap
/// or above it.
fn write_run(seed: u64, draws: u64, caps: Caps, seen: &mut Writes) {
    use crate::failover::attachments::Peer;
    use crate::failover::reconcile::{Settle, end_ready};
    use crate::failover::standbys::Closed;
    use crate::storage::seeded::SplitMix64;

    let capped = |registrant_max| {
        let mut config = config_of(8);
        config.owner.registrant_max = registrant_max;
        config.validate().unwrap()
    };
    let hosts = 8;
    let peers: Vec<Peer> = (1..=hosts)
        .map(|n| Peer {
            host: host(n),
            instance: instance(n),
        })
        .collect();
    let mut rng = SplitMix64::new(seed);
    let lowered = matches!(caps, Caps::Lowered(_));
    let mut cell = Cell::with(hosts, 1, true, capped(if lowered { 5 } else { 3 }));
    let settle = cell.bounds.config().detach_settle_us;
    let gate = StandbyGate::qualified();
    for draw in 0..draws {
        if caps == Caps::Lowered(draw) {
            cell.bounds = capped(3);
        }
        let bounds = *cell.bounds.bounds();
        let (record, held) = (cell.shard(1), cell.volume(1));
        let n = 1 + rng.below(hosts);
        let drawn = host(n);
        let enrolled = |of: Host| held.enrolled(of).is_some();
        let awaiting = |of: &VolumeRecord| {
            let live = of.live_hosts();
            live.filter(|&live| of.enrolled(live).is_none()).count()
        };
        let before = held.pairs.len() + awaiting(&held);
        match rng.below(21) {
            0..=5 => {
                let listed = cell.listed(1);
                let binding = RecordBinding {
                    instance: instance(n),
                    unbound: &peers,
                    listing: Some(&listed),
                    stated: &[],
                };
                let live = held.live(drawn).is_some();
                let at_cap = Closed::of(&held, drawn, &bounds) == Some(Closed::PairCap);
                let wide = caps == Caps::WideRecorder;
                let read = if wide { *capped(5).bounds() } else { bounds };
                let mut recorder = Reconciler::new(reconciler_client(cell.store()));
                let wrote = recorder.record_standby(
                    &gate,
                    shard(1),
                    volume(1),
                    drawn,
                    ERA,
                    &read,
                    &binding,
                );
                if wrote.is_ok() && !live {
                    cell.fixture.world.attach(volume(1), instance(n));
                    seen.recorded += 1;
                }
                seen.capped += u64::from(wrote.is_err() && !live && at_cap);
            }
            6..=11 => {
                let pairs = held.pairs.len();
                cell.unenrolled = (1..=hosts).filter(|&other| other != n).collect();
                cell.enroll_listed();
                seen.enrolled += (cell.volume(1).pairs.len() - pairs) as u64;
            }
            12..=14 => {
                if let Some(seq) = held.live(drawn) {
                    let mut ender = Reconciler::new(reconciler_client(cell.store()));
                    let ended = ender.end_attach(&gate, shard(1), volume(1), drawn, seq);
                    seen.ended += u64::from(ended.is_ok());
                }
            }
            15 => {
                let pairs = held.pairs.len();
                cell.drop_ended_pairs();
                seen.dropped += (pairs - cell.volume(1).pairs.len()) as u64;
            }
            16..=18 => {
                let mut releaser = Reconciler::new(reconciler_client(cell.store()));
                if let Ok(witness) =
                    releaser.detachable(ZONE, &cell.shard(1), volume(1), drawn, &peers, &[])
                {
                    let reply = cell.fixture.world.detached(volume(1), instance(n));
                    assert_eq!(reply, DetachReply::Accepted);
                    let listed = cell.listed(1);
                    let clean = |at| Listing {
                        at,
                        instances: &listed,
                    };
                    let timing = Settle {
                        requested: 0,
                        settle,
                    };
                    let two = [clean(settle), clean(2 * settle)];
                    releaser
                        .release_attach(
                            &gate,
                            &cell.shard(1),
                            cell.shard(1).standby,
                            &witness,
                            &two,
                            timing,
                            &peers,
                            &[],
                            || Err(crate::failover::attachments::Unlisted),
                        )
                        .unwrap();
                    seen.gone += 1;
                }
            }
            _ => {
                let mut client = owner(cell.store());
                let read = client.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
                let target = Target::of(read.value());
                let takes = rng.below(3) == 0;
                match record.standby.filter(|&named| takes && enrolled(named)) {
                    Some(successor) => {
                        client.take_over(&read, target, successor).unwrap();
                        seen.takeovers += 1;
                    }
                    None if drawn != record.owner
                        && record.standby != Some(drawn)
                        && enrolled(drawn) =>
                    {
                        client.designate(&read, target, drawn).unwrap();
                        seen.designated += 1;
                    }
                    None => {}
                }
            }
        }
        let (record, held) = (cell.shard(1), cell.volume(1));
        let cap = bounds.pair_cap();
        let sum = held.pairs.len() + awaiting(&held);
        let closed: Vec<Host> = (held.live_hosts())
            .filter(|&live| Closed::of(&held, live, &bounds) == Some(Closed::PairCap))
            .collect();
        let shape = || {
            let pairs = held.pairs.iter().map(|pair| (pair.host.get(), pair.attach));
            let live = held.live_attaches().map(|(seq, live)| (live.get(), seq));
            format!(
                "seed {seed} draw {draw} at a pair cap of {cap}: pairs {:?}, live attaches {:?}",
                pairs.collect::<Vec<_>>(),
                live.collect::<Vec<_>>()
            )
        };
        if !matches!(caps, Caps::Lowered(at) if at <= draw) {
            let above = "pairs and awaiting attaches above the pair cap";
            assert!(sum <= cap, "{above}: {}", shape());
            assert!(closed.is_empty(), "{closed:?} read PairCap, {}", shape());
        } else {
            assert!(sum <= before.max(cap), "{before} before, {}", shape());
        }
        let full = held.live_hosts().count() == MAX_ATTACHED;
        let spare = |live: Host| {
            live != record.owner
                && record.standby != Some(live)
                && held.enrolled(live).is_some()
                && end_ready(&held, live).is_some()
        };
        seen.closed += u64::from(!closed.is_empty());
        seen.crowded += u64::from(!closed.is_empty() && full && held.live_hosts().any(spare));
    }
    cell.clean();
}

/// Under one pair cap the writers of a volume record keep its pairs and its live attaches awaiting enrollment within
/// the cap, so no live attach that awaits enrollment reads `PairCap`: a new attach is the one write that raises the
/// sum, and `record_standby` refuses it at the cap. The runs reach that refusal and a write of every writer.
#[test]
fn the_record_writers_under_one_pair_cap_reach_no_live_unenrolled_attach_at_pair_cap() {
    let mut seen = Writes::default();
    for seed in 1..=200 {
        write_run(seed, 600, Caps::One, &mut seen);
    }
    let wrote = [
        seen.recorded,
        seen.capped,
        seen.enrolled,
        seen.ended,
        seen.dropped,
        seen.gone,
        seen.designated,
        seen.takeovers,
    ];
    assert!(wrote.iter().all(|&count| count > 0), "{seen:?}");
}

/// The one-cap run with one planted writer: `record_standby` alone reads a pair cap of 5, so it adds an attach to a
/// record that stands at the cap of 3 every other writer and the run's assertions read. The run fails at its
/// assertion on the sum, which the unplanted run holds over the same seed.
#[test]
#[should_panic(expected = "pairs and awaiting attaches above the pair cap: seed 1 draw ")]
fn negative_control_a_recorder_that_reads_a_wider_pair_cap_fails_the_one_cap_run() {
    write_run(1, 600, Caps::WideRecorder, &mut Writes::default());
}

/// The same writers with the pair cap lowered from 5 to 3 at a draw of each run: a record they filled under the
/// first cap stands above the second, and there a live attach that awaits enrollment reads `PairCap`, on a full
/// volume beside an attach a capacity end could take. Each run holds the one-cap property up to that draw and adds
/// nothing to a record at the cap or above it from that draw, so the state comes from the lowered cap alone.
#[test]
fn the_record_writers_under_a_lowered_pair_cap_reach_it() {
    let mut seen = Writes::default();
    for seed in 1..=200 {
        write_run(seed, 600, Caps::Lowered(100 + (seed * 37) % 400), &mut seen);
    }
    let reads = "a live attach that awaits enrollment reads PairCap";
    assert!(seen.closed > 0, "{reads}: {seen:?}");
    assert!(seen.crowded > 0, "{reads} on a full volume: {seen:?}");
}

#[test]
fn a_first_record_reads_the_listing_a_step_of_its_tick_read_behind_the_survey() {
    for garbled in [false, true] {
        let mut cell = Cell::new(6, 2);
        let unlanded = [AttachFault::Unlanded; 64];
        cell.fixture.world.faults.attach.extend(unlanded);
        let stray = run_stray(&mut cell);
        cell.fixture.world.attach(volume(2), stray);
        let attaching =
            |step: &Step| matches!(*step, Step::Attach { shard: of, .. } if of == shard(1));
        let recording =
            |step: &Step| matches!(*step, Step::RecordAttach { shard: of, .. } if of == shard(2));
        cell.planned(attaching);
        assert!(parked(&cell.survey(), 2));
        let owner = cell.shard(2).owner;
        let taken: Vec<Host> = [1, 2]
            .iter()
            .flat_map(|&n| hosts_of(&cell.volume(n)))
            .collect();
        let third = (1..=6).map(host).find(|at| !taken.contains(at)).unwrap();
        cell.fixture.world.detach(volume(2), stray);
        plant_volume(&cell, 2, |held| {
            held.events.push(AttachmentEvent {
                seq: held.next,
                kind: EventKind::Ended,
                host: third,
                era: ERA,
                instance: Some(instance(third.get())),
            });
            held.next += 1;
        });
        cell.fixture.world.attach(volume(2), instance(third.get()));
        let survey = cell.survey();
        let steps = &survey.plan().steps;
        let detaching =
            |step: &Step| matches!(*step, Step::Detach { shard: of, .. } if of == shard(2));
        let found = |wanted: &dyn Fn(&Step) -> bool| steps.iter().position(wanted);
        assert!(found(&attaching) < found(&recording), "{steps:?}");
        assert!(
            found(&attaching).is_some() && found(&detaching).is_some(),
            "{steps:?}"
        );
        let waits = match garbled {
            false => {
                cell.fixture.world.attach(volume(2), stray);
                Verdict::Wait(Reason::RowUnlisted)
            }
            true => {
                let mut rows = cell.fixture.world.volumes.iter_mut();
                let row = rows.find(|row| row.volume == volume(2)).unwrap();
                row.attachments.push("no instance".to_owned());
                Verdict::Wait(Reason::Unlisted)
            }
        };
        let before = cell.volume(2);
        let outcomes = cell.actuate(&survey);
        assert_eq!(recorded(&outcomes, 2), [waits], "{outcomes:?}");
        assert_eq!(cell.volume(2), before);
        assert_eq!(bound(&cell, 2, owner), None);
    }
}

#[test]
fn an_end_of_an_unbound_entry_reads_the_listing_a_step_of_its_tick_read_behind_the_survey() {
    let mut config = config_of(8);
    (config.attach_stuck_us, config.enroll_inflight_max) = (120 * S, 1);
    let mut cell = Cell::with(6, 2, true, config.validate().unwrap());
    let unlanded = [AttachFault::Unlanded; 64];
    cell.fixture.world.faults.attach.extend(unlanded);
    let owners = [cell.shard(1).owner, cell.shard(2).owner];
    let mut others = (1..=6).map(host).filter(|at| !owners.contains(at));
    let (stuck, third) = (others.next().unwrap(), others.next().unwrap());
    cell.drain(stuck);
    cell.drain(third);
    let entry = |kind: EventKind, of: Host, instance: Option<InstanceId>| {
        move |held: &mut VolumeRecord| {
            let seq = held.next;
            held.events.push(AttachmentEvent {
                seq,
                kind,
                host: of,
                era: ERA,
                instance,
            });
            held.next += 1;
        }
    };
    plant_volume(&cell, 2, entry(EventKind::Attach, stuck, None));
    let seq = cell.volume(2).live(stuck).unwrap();
    let sighted_us = cell.now_us;
    let stuck_us = cell.bounds.config().attach_stuck_us;
    while cell.now_us < sighted_us + stuck_us {
        cell.tick();
    }
    let ended = Some(instance(third.get()));
    plant_volume(&cell, 2, entry(EventKind::Ended, third, ended));
    cell.fixture.world.attach(volume(2), instance(third.get()));
    let end = Step::End {
        shard: shard(2),
        host: stuck,
        fenced: false,
    };
    let survey = cell.survey();
    let steps = &survey.plan().steps;
    let attaching = |step: &Step| matches!(*step, Step::Attach { shard: of, .. } if of == shard(1));
    let detaching = |step: &Step| matches!(*step, Step::Detach { shard: of, .. } if of == shard(2));
    let ending = |step: &Step| *step == end;
    let found = |wanted: &dyn Fn(&Step) -> bool| steps.iter().position(wanted);
    assert!(found(&attaching) < found(&ending), "{steps:?}");
    assert!(found(&ending) < found(&detaching), "{steps:?}");
    assert!(found(&attaching).is_some(), "{steps:?}");
    let stray = run_stray(&mut cell);
    cell.fixture.world.attach(volume(2), stray);
    let before = cell.volume(2);
    let outcomes = cell.actuate(&survey);
    let refused = outcomes.iter().find(|outcome| outcome.step == end);
    let refused = refused.map(|outcome| (outcome.verdict, outcome.reclaim));
    assert_eq!(refused, REFUSED, "{outcomes:?}");
    assert_eq!(cell.volume(2).event(seq), before.event(seq));
}
