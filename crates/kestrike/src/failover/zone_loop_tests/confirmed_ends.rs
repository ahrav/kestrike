//! A shard write-back advances the version even when the record is unchanged, so the parked flip fails its
//! `Write::Exact` condition on release.

use crate::failover::evidence::Pair;
use crate::failover::flip::{designated, flipped};
use crate::failover::reconcile::{Reconciler, StandbyGate};
use crate::failover::records::{
    EventKind, Host, Record, ShardRecord, VolumeId, VolumeRecord, attachment_key,
};
use crate::failover::report::alarm_tests::fired_on_parts;
use crate::failover::report::{Phase, VolumeEntry};
use crate::failover::retire::Target;
use crate::failover::sim::host;
use crate::failover::standbys::Population;
use crate::failover::standbys::tests::roomy;
use crate::failover::takeover::Check;
use crate::failover::takeover::tests::shard_record;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Reclaim, Verdict};
use crate::failover::zone_loop::config::WRITES_PER_TICK;
use crate::failover::zone_loop::directory::DirectoryState;
use crate::failover::zone_loop::evidence::InstanceState;
use crate::failover::zone_loop::plan::{Step, Survey};
use crate::host::duties::tests::rewrite;
use crate::host::lane::admits_transfer;
use crate::storage::Session;
use crate::storage::store::sim::{Arm, Shared};
use crate::storage::store::{Key, Outcome as Written, Outgoing, Refusal, Store, StoreError, Write};
use crate::storage::store_tests::target_now;

use super::actuate::{Cell, Site, owner, plant_volume, reconciler_client, shard, stored};
use super::config::config_of;
use super::directory::instance;
use super::observe::{ZONE, volume};
use super::reclaim::{detaches, enrolled_slot_host, plant_entry, record_entry};
use super::slot_host::publishing_tick;
use super::takeover_detach::{Table, local_of, take_over};
use super::takeover_fence::{FRESH_US, fenced_cell, marked, nomination};
use super::world::{Event, ListingHook};

fn tenure() -> Key {
    Key::Shard(shard(1))
}

fn end(host: Host) -> Step {
    let shard = shard(1);
    Step::End {
        shard,
        host,
        fenced: false,
    }
}

fn detach(host: Host) -> Step {
    let shard = shard(1);
    Step::Detach { shard, host }
}

fn detached(host: Host) -> Event {
    Event::Detach(volume(1), instance(host.get()))
}

fn park_flip(cell: &Cell) {
    let spare = VolumeId::new("vol-0f00000000000000f").unwrap();
    let named = ShardRecord {
        spare: Some((spare, host(2))),
        ..cell.shard(1)
    };
    let mut store = cell.store().clone();
    let expect = store.0.borrow().current(&tenure()).unwrap().version;
    let value = flipped(&named).unwrap().encode();
    store.schedule(Arm::Hold);
    let parked = store.write(&tenure(), &Write::Exact { expect, value });
    assert_eq!(parked, Written::Unknown);
}

fn refuses_the_parked_flip(cell: &Cell) {
    let released = cell.store().release();
    assert_eq!(released, [Written::NotCommitted(Refusal::Condition)]);
    assert_eq!(cell.shard(1).active, volume(1));
}

fn peer_writes_the_shard_first(cell: &Cell) {
    let store = cell.store().clone();
    let peer = move || {
        let mut peer = reconciler_client(&store);
        let read = peer.read::<ShardRecord>(tenure()).unwrap();
        peer.replace(&read, *read.value()).unwrap();
    };
    *cell.hook.borrow_mut() = Some((tenure(), Box::new(peer)));
}

fn planned_end() -> (Cell, Host, Survey) {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, Cell::designated);
    let third = record_entry(&cell, host(5));
    cell.fixture.world.attach(volume(1), instance(5));
    cell.lose(5);
    let survey = cell.planned(|step| *step == end(third));
    (cell, third, survey)
}

fn step_of(outcomes: &[Outcome], step: Step) -> Outcome {
    *outcomes.iter().find(|held| held.step == step).unwrap()
}

fn writes_and_detaches(cell: &Cell, from: usize) -> Vec<Event> {
    let events = cell.fixture.world.events();
    let kept =
        |event: &&Event| **event == Event::Write(tenure()) || matches!(event, Event::Detach(..));
    events[from..].iter().filter(kept).copied().collect()
}

fn detach_tick(cell: &mut Cell, of: Host) -> (Vec<Event>, Outcome) {
    for _ in 0..10 {
        let from = cell.fixture.world.events().len();
        let (_, outcomes) = cell.tick();
        if let Some(outcome) = outcomes.iter().find(|held| held.step == detach(of)) {
            return (writes_and_detaches(cell, from), *outcome);
        }
    }
    panic!("no tick plans the detach");
}

#[test]
fn a_restart_between_an_ends_two_writes_writes_the_shard_back_ahead_of_the_detach() {
    let (mut cell, third, survey) = planned_end();
    park_flip(&cell);
    let effects = cell.faults.borrow().effects();
    cell.faults.borrow_mut().at = Some((effects + 1, Arm::Timeout { commit: false }));
    let ended = step_of(&cell.actuate(&survey), end(third)).verdict;
    assert_eq!(ended, Verdict::Wait(Reason::Unknown));
    let cut = cell.faults.borrow().sites[effects..effects + 2].to_vec();
    let volume_write = Site::Write(Key::Volume(volume(1)));
    assert_eq!(cut, [volume_write, Site::Write(tenure())]);
    assert!(cell.volume(1).ended(third));
    cell.after_actuate();
    assert_eq!(cell.restarts, 1);
    let (seen, outcome) = detach_tick(&mut cell, third);
    assert_eq!(outcome.reclaim, Some(Reclaim::DetachRequested));
    assert_eq!(seen, [Event::Write(tenure()), detached(third)]);
    refuses_the_parked_flip(&cell);
    cell.clean();
}

#[test]
fn a_detach_behind_a_refused_end_writes_the_shard_back_and_behind_a_returned_end_writes_nothing() {
    for refused in [false, true] {
        let (mut cell, third, survey) = planned_end();
        match refused {
            true => peer_writes_the_shard_first(&cell),
            false => park_flip(&cell),
        }
        let ended = step_of(&cell.actuate(&survey), end(third)).verdict;
        let (verdict, expected) = match refused {
            true => (
                Verdict::Wait(Reason::Moved),
                vec![Event::Write(tenure()), detached(third)],
            ),
            false => (Verdict::Advance, vec![detached(third)]),
        };
        assert_eq!(ended, verdict, "refused {refused}");
        assert!(cell.volume(1).ended(third), "refused {refused}");
        if refused {
            park_flip(&cell);
        }
        cell.after_actuate();
        let (seen, _) = detach_tick(&mut cell, third);
        assert_eq!(seen, expected, "refused {refused}");
        refuses_the_parked_flip(&cell);
        cell.clean();
    }
}

#[test]
fn one_write_back_confirms_every_ended_entry_the_survey_shows() {
    let mut cell = Cell::new(6, 1);
    cell.run_until(40, Cell::designated);
    let ended = [(); 2].map(|()| plant_entry(&cell, EventKind::Ended));
    for host in ended {
        cell.fixture.world.attach(volume(1), instance(host.get()));
    }
    cell.restart();
    park_flip(&cell);
    let from = cell.fixture.world.events().len();
    drop(detach_tick(&mut cell, ended[0]));
    let seen = writes_and_detaches(&cell, from);
    assert_eq!(seen.len(), 3, "{seen:?}");
    assert_eq!(seen[0], Event::Write(tenure()));
    assert!(ended.iter().all(|host| seen.contains(&detached(*host))));
    refuses_the_parked_flip(&cell);
}

#[test]
fn an_unconfirmed_detach_waits_where_no_write_is_left_or_the_write_back_is_refused() {
    for moved in [false, true] {
        let mut config = config_of(8);
        config.writes_per_tick = 1;
        let mut cell = Cell::with(6, 1, true, config.validate().unwrap());
        cell.run_until(60, Cell::designated);
        let ended = plant_entry(&cell, EventKind::Ended);
        let live = plant_entry(&cell, EventKind::Attach);
        for host in [ended, live] {
            cell.fixture.world.attach(volume(1), instance(host.get()));
        }
        cell.restart();
        let mut survey = cell.survey();
        let (steps, reason) = match moved {
            true => (vec![detach(ended)], Reason::Moved),
            false => (vec![end(live), detach(ended)], Reason::Budget),
        };
        if moved {
            peer_writes_the_shard_first(&cell);
        }
        survey.edit().plan.steps = steps;
        let from = cell.fixture.world.events().len();
        let held = step_of(&cell.actuate(&survey), detach(ended)).verdict;
        assert_eq!(held, Verdict::Wait(reason), "moved {moved}");
        let seen = writes_and_detaches(&cell, from);
        assert!(!seen.contains(&detached(ended)), "moved {moved}: {seen:?}");
        cell.after_actuate();
        let (seen, _) = detach_tick(&mut cell, ended);
        let at = |event: Event| seen.iter().position(|held| *held == event);
        let (wrote, sent) = (at(Event::Write(tenure())), at(detached(ended)));
        assert!(wrote.is_some() && wrote < sent, "moved {moved}: {seen:?}");
    }
}

#[test]
fn a_detach_whose_write_back_gets_no_reply_waits_unknown_and_the_next_tick_writes_it_again() {
    for commit in [false, true] {
        let mut cell = Cell::new(6, 1);
        cell.run_until(40, Cell::designated);
        let ended = plant_entry(&cell, EventKind::Ended);
        cell.fixture.world.attach(volume(1), instance(ended.get()));
        cell.restart();
        let mut survey = cell.survey();
        survey.edit().plan.steps = vec![detach(ended)];
        let effects = cell.faults.borrow().effects();
        cell.faults.borrow_mut().at = Some((effects, Arm::Timeout { commit }));
        let from = cell.fixture.world.events().len();
        let held = step_of(&cell.actuate(&survey), detach(ended)).verdict;
        assert_eq!(held, Verdict::Wait(Reason::Unknown), "commit {commit}");
        let seen = writes_and_detaches(&cell, from);
        assert!(
            !seen.contains(&detached(ended)),
            "commit {commit}: {seen:?}"
        );
        cell.after_actuate();
        let (seen, _) = detach_tick(&mut cell, ended);
        assert_eq!(
            seen,
            [Event::Write(tenure()), detached(ended)],
            "commit {commit}"
        );
    }
}

#[test]
fn an_owners_end_whose_write_back_gets_no_reply_is_written_back_ahead_of_its_detach() {
    for commit in [false, true] {
        let (mut cell, owner) = fenced_cell();
        cell.lose(owner.get());
        let standby = cell.shard(1).standby.unwrap();
        let from = cell.fixture.world.events().len();
        let end = Step::End {
            shard: shard(1),
            host: owner,
            fenced: true,
        };
        let mut armed = false;
        let mut unknown = false;
        for _ in 0..200 {
            let entry = nomination(&cell, FRESH_US);
            let survey = cell.survey_of(|number| match number == standby.get() {
                true => vec![entry],
                false => Vec::new(),
            });
            if !armed && survey.plan().steps.contains(&end) {
                armed = true;
                let effects = cell.faults.borrow().effects();
                cell.faults.borrow_mut().at = Some((effects + 1, Arm::Timeout { commit }));
            }
            let outcomes = cell.actuate(&survey);
            unknown |= outcomes
                .iter()
                .any(|held| held.step == end && held.verdict == Verdict::Wait(Reason::Unknown));
            cell.after_actuate();
            if marked(&cell.volume(1), owner) {
                break;
            }
        }
        assert!(unknown, "commit {commit}");
        assert!(marked(&cell.volume(1), owner), "commit {commit}");
        let seen = writes_and_detaches(&cell, from);
        let write = Event::Write(tenure());
        assert_eq!(seen, [write, write, detached(owner)], "commit {commit}");
    }
}

/// Parks a peer's designation of `named`, decided over the shard record as it stands.
fn park_designation(cell: &Cell, named: Host) {
    let read = cell.shard(1);
    let mut store = cell.store().clone();
    let expect = store.0.borrow().current(&tenure()).unwrap().version;
    let value = designated(&read, Target::of(&read), named)
        .unwrap()
        .encode();
    store.schedule(Arm::Hold);
    let parked = store.write(&tenure(), &Write::Exact { expect, value });
    assert_eq!(parked, Written::Unknown);
}

/// A cell of `hosts` hosts whose slot host is lost and ended while a peer's designation of it is in flight, with the
/// end's shard write-back lost, and that host.
fn crossed_end(hosts: u64) -> (Cell, Host) {
    let mut cell = Cell::new(hosts, 1);
    let ended = enrolled_slot_host(&mut cell);
    park_designation(&cell, ended);
    cell.lose(ended.get());
    let mut survey = cell.planned(|step| *step == end(ended));
    survey.edit().plan.steps = vec![end(ended)];
    let effects = cell.faults.borrow().effects();
    cell.faults.borrow_mut().at = Some((effects + 1, Arm::Timeout { commit: false }));
    let unknown = step_of(&cell.actuate(&survey), end(ended)).verdict;
    assert_eq!(unknown, Verdict::Wait(Reason::Unknown));
    cell.after_actuate();
    assert!(cell.volume(1).ended(ended));
    assert_eq!(cell.shard(1).standby, None);
    (cell, ended)
}

/// The parked designation lands behind the volume's next attachment listing.
fn lands_behind_the_listing(cell: &mut Cell) {
    let store = cell.store().clone();
    let lands = move || {
        let landed = store.release();
        assert!(matches!(landed[..], [Written::Committed(_)]), "{landed:?}");
    };
    cell.fixture.world.faults.listed = Some(ListingHook(volume(1), Box::new(lands)));
}

/// The slot host ends while a peer's designation of it is in flight, the end's shard write-back is lost and the
/// designation lands behind the first listing of the detach tick. The write-back ahead of the host's detach reads
/// the host as the named standby, so the step waits with no request. `beside`, another host's ended entry of the
/// volume takes its detach first in that tick, and its write-back confirms its own entry alone. A write-back that
/// checks the shard's reach and active volume detaches the standby in the first form, and one that confirms every
/// ended entry of the volume detaches it in the second.
#[test]
fn a_detach_whose_write_back_reads_its_host_as_the_named_standby_waits_with_no_request() {
    for beside in [false, true] {
        let (mut cell, ended) = crossed_end(6);
        let other = beside.then(|| plant_entry(&cell, EventKind::Ended));
        if let Some(other) = other {
            (cell.fixture.world).attach(volume(1), instance(other.get()));
        }
        let mut survey = cell.planned(|step| *step == detach(ended));
        let steps = other.into_iter().chain([ended]).map(detach);
        survey.edit().plan.steps = steps.collect();
        lands_behind_the_listing(&mut cell);
        let from = cell.fixture.world.events().len();
        let held = step_of(&cell.actuate(&survey), detach(ended));
        assert_eq!(cell.shard(1).standby, Some(ended), "beside {beside}");
        let sent = other.map(|other| [Event::Write(tenure()), detached(other)]);
        let expected: Vec<Event> = sent.into_iter().flatten().collect();
        assert_eq!(
            writes_and_detaches(&cell, from),
            expected,
            "beside {beside}"
        );
        let read = (held.verdict, held.reclaim);
        assert_eq!(
            read,
            (Verdict::Wait(Reason::Moved), None),
            "beside {beside}"
        );
    }
}

/// The record names a standby whose entry has ended, behind the tick on which the designation landed.
fn ended_standby(hosts: u64) -> (Cell, Host) {
    let (mut cell, ended) = crossed_end(hosts);
    let survey = cell.planned(|step| *step == detach(ended));
    lands_behind_the_listing(&mut cell);
    let held = step_of(&cell.actuate(&survey), detach(ended)).verdict;
    assert_eq!(held, Verdict::Wait(Reason::Moved));
    cell.after_actuate();
    assert_eq!(cell.shard(1).standby, Some(ended));
    assert!(cell.volume(1).ended(ended));
    (cell, ended)
}

pub(super) fn comes_back(cell: &mut Cell, host: Host) {
    let mut found = cell.fixture.world.instances.iter_mut();
    let row = found.find(|row| row.instance == instance(host.get()));
    row.unwrap().state = InstanceState::Running;
    cell.silent.retain(|silent| *silent != host.get());
}

/// Ticks the loop until shard 1's record names a standby with a live, enrolled attach, `ticks` ticks at most. Returns
/// that tick and the tick on which the row `no-standby-past-target` first fires.
fn until_usable(cell: &mut Cell, ticks: usize) -> (Option<usize>, Option<usize>) {
    let mut parts = Vec::new();
    let mut usable = None;
    for tick in 1..=ticks {
        let seen = publishing_tick(cell, None);
        cell.actuate(&seen.survey);
        cell.after_actuate();
        parts.push(seen.part);
        let named = cell.shard(1).standby;
        if named.is_some_and(|host| cell.volume(1).enrolled(host).is_some()) {
            usable = Some(tick);
            break;
        }
    }
    let silent = |ticks: &usize| fired_on_parts("no-standby-past-target", &parts[..*ticks]) == 0;
    let ticks: Vec<usize> = (1..=parts.len()).collect();
    (usable, ticks.get(ticks.partition_point(silent)).copied())
}

/// The ticks within which an ended entry goes gone and its host attaches again: three settle times, for the two
/// listings of the release and the detach behind which the host takes a new entry, and ten ticks of steps.
fn reattach_ticks(cell: &Cell) -> usize {
    let config = cell.bounds.config();
    (3 * config.detach_settle_us / config.tick_us) as usize + 10
}

fn latest(cell: &Cell, host: Host) -> Option<EventKind> {
    let held = cell.volume(1);
    held.latest_entry(host).map(|(_, entry)| entry.kind)
}

/// ENDED-STANDBY in a zone of two hosts: the named standby's entry has ended and its host is back in health. The
/// entry leaves by the detach and two settled listings, and the host attaches again under the name it holds. The
/// alarm fires meanwhile. A plan that reclaims no entry of the named standby leaves the shard with none for good.
#[test]
fn a_named_standby_whose_entry_ended_attaches_again_where_no_other_host_can_be_named() {
    let (mut cell, ended) = ended_standby(2);
    comes_back(&mut cell, ended);
    let bound = reattach_ticks(&cell);
    let (usable, fired) = until_usable(&mut cell, bound);
    assert!(usable.is_some(), "no usable standby within {bound} ticks");
    assert_eq!(cell.shard(1).standby, Some(ended));
    assert!(fired.is_some());
    let sent = detaches(&cell);
    assert_eq!(sent, [instance(ended.get())]);
    let (names, seq) = (cell.shard(1), cell.volume(1).live(ended));
    for _ in 0..bound {
        cell.tick();
    }
    assert_eq!((cell.shard(1), cell.volume(1).live(ended)), (names, seq));
    assert_eq!(detaches(&cell), sent, "the standby's new attach stands");
}

/// The host is gone for good: its entry leaves the volume's attach places, the record goes on naming it, the alarm
/// fires, and the loop writes nothing further.
#[test]
fn an_ended_entry_of_a_named_standby_that_never_returns_goes_gone_under_the_alarm() {
    let (mut cell, ended) = ended_standby(2);
    let (usable, fired) = until_usable(&mut cell, 200);
    assert_eq!(usable, None);
    assert!(fired.is_some());
    assert_eq!(latest(&cell, ended), Some(EventKind::Gone));
    assert_eq!(cell.shard(1).standby, Some(ended));
    let from = cell.fixture.world.events().len();
    for _ in 0..50 {
        cell.tick();
    }
    assert_eq!(cell.writes_since(from), 0);
}

/// The named, ended host never returns and one other host is free: that host is named on the fourth tick, and the
/// ended entry goes gone behind it.
#[test]
fn the_one_free_host_takes_the_place_of_a_named_standby_whose_entry_ended() {
    let (mut cell, ended) = ended_standby(3);
    let (usable, _) = until_usable(&mut cell, 10);
    assert_eq!(usable, Some(4));
    assert_ne!(cell.shard(1).standby, Some(ended));
    for _ in 0..reattach_ticks(&cell) {
        cell.tick();
    }
    assert_eq!(latest(&cell, ended), Some(EventKind::Gone));
}

/// A host that the directory lists draining or retired, or that reports its volume held, keeps out: its ended entry
/// goes gone, and the loop records no new entry for it and asks no attach. The reclaim ends with the entry, and the
/// enrollment's own checks of the host decide the next attach. Once a drain or a hold is lifted the host attaches
/// again; a retirement is final.
#[test]
fn a_named_standby_that_is_kept_out_takes_no_attach_behind_its_ended_entry() {
    for listed in [
        Some(DirectoryState::Draining),
        Some(DirectoryState::Retired),
        None,
    ] {
        let (mut cell, ended) = ended_standby(2);
        comes_back(&mut cell, ended);
        if let Some(state) = listed {
            cell.list(ended, state);
        }
        let record = cell.shard(1);
        let mut serving = super::observe::entry("vol-0a", 1, record.generation.get(), 1);
        (serving.volume, serving.phase) = (volume(1), Some(Phase::Serving));
        let held = VolumeEntry {
            phase: Some(Phase::Held),
            ..serving
        };
        let calls = cell.attach_calls().len();
        for _ in 0..200 {
            let survey = cell.survey_of(|number| match listed {
                None if number == ended.get() => vec![held],
                None if number == record.owner.get() => vec![serving],
                _ => Vec::new(),
            });
            cell.actuate(&survey);
            cell.after_actuate();
        }
        assert_eq!(latest(&cell, ended), Some(EventKind::Gone), "{listed:?}");
        assert_eq!(cell.attach_calls().len(), calls, "{listed:?}");
        match listed {
            Some(DirectoryState::Retired) => continue,
            Some(_) => cell.list(ended, DirectoryState::Active),
            None => {}
        }
        let bound = reattach_ticks(&cell);
        let (usable, _) = until_usable(&mut cell, bound);
        assert!(usable.is_some(), "{listed:?}: no usable standby");
    }
}

/// An entry that ends again on each new attach takes one detach per round, and the settle times of a round hold the
/// rounds to one per three settle times: at most four detaches in an hour at a settle time of 300 s.
#[test]
fn a_named_standby_whose_entry_ends_again_each_time_takes_one_detach_per_three_settle_times() {
    const HOUR_US: u64 = 3_600_000_000;
    let (mut cell, ended) = ended_standby(2);
    comes_back(&mut cell, ended);
    let from = cell.now_us;
    let mut rounds = 0;
    while cell.now_us - from < HOUR_US {
        cell.tick();
        if cell.volume(1).enrolled(ended).is_some() {
            rounds += 1;
            plant_volume(&cell, 1, |held| {
                let entry = held.events.iter_mut().rfind(|entry| entry.host == ended);
                entry.unwrap().kind = EventKind::Ended;
            });
        }
    }
    let sent = detaches(&cell).len() as u64;
    assert!(rounds >= 3, "{rounds} rounds");
    assert!(
        sent <= HOUR_US / (3 * cell.bounds.config().detach_settle_us),
        "{sent}"
    );
}

/// Another loop's designation of shard 1's slot host `ended`, and behind it the owner's planned transfer to that host,
/// each by the calls that the loop and the owner's lane make: the census slot and [`Reconciler::designate`], then the
/// owner's own read of the shard record and [`admits_transfer`]. Returns the transfer's write, which the caller sends.
fn hands_off(
    store: &Shared,
    ended: Host,
    outgoing: Outgoing,
) -> impl FnOnce() -> Result<(), StoreError> + use<> {
    let gate = StandbyGate::qualified();
    let mut other = Reconciler::new(reconciler_client(store));
    let slot = other.reserve(
        &gate,
        &Population { cap: 8 },
        super::config::bounds().bounds(),
        ZONE,
        shard(1),
        target_now(store, shard(1)),
        &roomy(ended),
        |_| None,
        |_, _, _| false,
    );
    let slot = slot.unwrap();
    assert_eq!(slot.host(), ended);
    let named = other.designate(&gate, &slot, volume(1)).unwrap();
    assert_eq!(named.value().standby, Some(ended));
    let mut client = owner(store);
    let read = client.read::<ShardRecord>(tenure()).unwrap();
    admits_transfer(&mut client, read.value(), ended, None).unwrap();
    move || client.transfer(&gate, &read, &outgoing, ended).map(drop)
}

/// Arms the next end of `ended`'s attach: ahead of its volume write a handoff to the host sends its write, which stays
/// in flight. `then` runs behind it.
fn crosses_a_handoff(
    cell: &Cell,
    (ended, outgoing): (Host, Outgoing),
    then: impl FnOnce() + 'static,
) {
    let store = cell.store().clone();
    let crosses = move || {
        let transfer = hands_off(&store, ended, outgoing);
        store.schedule(Arm::Hold);
        assert_eq!(transfer(), Err(StoreError::Unknown));
        then();
    };
    *cell.hook.borrow_mut() = Some((Key::Volume(volume(1)), Box::new(crosses)));
}

/// A cell of `hosts` hosts whose loop, of `writes` writes a tick, plans the end of the lost slot host's attach, that
/// step alone in the survey. The owner's tenure is activated ahead of it, over a record that names a checkpoint, as its
/// drain leaves one.
pub(super) fn planned_slot_end(hosts: u64, writes: u32) -> (Cell, (Host, Outgoing), Survey) {
    let mut config = config_of(8);
    config.writes_per_tick = writes;
    let mut cell = Cell::with(hosts, 1, true, config.validate().unwrap());
    let checkpoint = shard_record().checkpoint;
    rewrite::<ShardRecord>(cell.store(), tenure(), |record| ShardRecord {
        checkpoint,
        ..record
    });
    let mut client = owner(cell.store());
    let read = client.read::<ShardRecord>(tenure()).unwrap();
    let outgoing = Outgoing::of(&Session::activate(client.bump(&read).unwrap()).unwrap());
    let ended = enrolled_slot_host(&mut cell);
    cell.lose(ended.get());
    let mut survey = cell.planned(|step| *step == end(ended));
    survey.edit().plan.steps = vec![end(ended)];
    (cell, (ended, outgoing), survey)
}

/// The slot host's designation, and a handoff to it that read its entry live, both stand ahead of the end's volume
/// write; the handoff's write is in flight, and the loop ends behind that volume write. The next loop's survey shows
/// the standby named and its entry ended. The write-back ahead of the detach refuses the write in flight, and where the
/// listing omits the host and no detach is sent, the one that opens the release does. The write stands for any that
/// read the earlier version: the pair's drop, which both steps wait for, needs an owner that serves, and the start of
/// one moves the record as well.
#[test]
fn a_write_in_flight_across_the_end_of_its_standby_is_refused_ahead_of_the_reclaim() {
    for listed in [true, false] {
        let (mut cell, (ended, outgoing), survey) = planned_slot_end(2, WRITES_PER_TICK);
        let faults = cell.faults.clone();
        crosses_a_handoff(&cell, (ended, outgoing), move || {
            let next = faults.borrow().effects();
            faults.borrow_mut().at = Some((next, Arm::Pass));
        });
        cell.actuate(&survey);
        cell.after_actuate();
        assert_eq!(cell.restarts, 1);
        let record = cell.shard(1);
        assert_eq!(record.standby, Some(ended));
        assert!(cell.volume(1).ended(ended));
        if listed {
            let (seen, _) = detach_tick(&mut cell, ended);
            assert_eq!(seen, [Event::Write(tenure()), detached(ended)]);
        } else {
            (cell.fixture.world).detach(volume(1), instance(ended.get()));
            let from = cell.fixture.world.events().len();
            let gone = |cell: &Cell| latest(cell, ended) == Some(EventKind::Gone);
            cell.run_until(reattach_ticks(&cell), gone);
            let seen = writes_and_detaches(&cell, from);
            assert_eq!(seen, [Event::Write(tenure())]);
        }
        assert_eq!(
            cell.store().release(),
            [Written::NotCommitted(Refusal::Condition)],
            "listed {listed}"
        );
        assert_eq!(cell.shard(1), record);
    }
}

/// The handoff made `taken` owner with an ended entry, which serves nothing. Returns the tick on which the loop marks
/// that entry for the next standby.
fn marks_the_new_owner(cell: &mut Cell, taken: Host) -> usize {
    assert_eq!(cell.shard(1).owner, taken);
    assert!(cell.volume(1).ended(taken));
    for tick in 0..200 {
        cell.tick();
        if marked(&cell.volume(1), taken) {
            return tick;
        }
    }
    panic!("no mark in 200 ticks");
}

/// END-CROSSED: a designation crosses the end of its host's attach, and the owner's planned handoff to that host,
/// which read the entry live, is in flight. The end's own shard write fails its condition, and the step writes the
/// record back. The handoff is then refused, the owner keeps the shard, and the shard has a usable standby again: the
/// host itself in a zone of two, another host in a zone of six. Where that write is lost, the handoff commits, and the
/// shard is down until the fence has marked its new owner.
#[test]
fn an_end_that_a_designation_crossed_refuses_the_handoff_in_flight_in_its_own_step() {
    for (hosts, usable) in [(2, 97), (6, 4)] {
        for lost in [false, true] {
            let row = format!("{hosts} hosts, the write-back lost {lost}");
            let (mut cell, (ended, outgoing), survey) = planned_slot_end(hosts, WRITES_PER_TICK);
            let faults = cell.faults.clone();
            crosses_a_handoff(&cell, (ended, outgoing), move || {
                let mut faults = faults.borrow_mut();
                let back = faults.effects() + 2;
                faults.at = lost.then_some((back, Arm::Timeout { commit: false }));
                faults.survives = true;
            });
            let (owner, from) = (cell.shard(1).owner, cell.fixture.world.events().len());
            let held = step_of(&cell.actuate(&survey), end(ended));
            let reason = if lost { Reason::Unknown } else { Reason::Moved };
            let crossed = (Verdict::Wait(reason), Some(Reclaim::RefusedStandby));
            assert_eq!((held.verdict, held.reclaim), crossed, "{row}");
            assert_eq!(
                writes_and_detaches(&cell, from),
                [Event::Write(tenure()); 2],
                "{row}: the end's own write and the write-back"
            );
            let landed = cell.store().release();
            if lost {
                assert!(matches!(landed[..], [Written::Committed(_)]), "{row}");
                // The outgoing owner serves no more and drops no pair.
                cell.drops = false;
                cell.after_actuate();
                assert_eq!(marks_the_new_owner(&mut cell, ended), 64, "{row}");
                continue;
            }
            assert_eq!(landed, [Written::NotCommitted(Refusal::Condition)], "{row}");
            assert_eq!(cell.shard(1).owner, owner, "{row}");
            cell.after_actuate();
            comes_back(&mut cell, ended);
            let (named, _) = until_usable(&mut cell, 200);
            assert_eq!(named, Some(usable), "{row}");
        }
    }
}

/// The order that END-CROSSED leaves: the handoff commits between the end's volume write and its shard write. The step
/// finds its host owner and writes nothing more, and the fence marks that owner.
#[test]
fn a_handoff_that_commits_ahead_of_the_end_s_shard_write_leaves_its_target_to_the_fence() {
    for hosts in [2, 6] {
        let (mut cell, (ended, outgoing), survey) = planned_slot_end(hosts, WRITES_PER_TICK);
        let (store, after) = (cell.store().clone(), cell.after.clone());
        let reads = move || {
            let transfer = hands_off(&store, ended, outgoing);
            let commits = move || transfer().unwrap();
            *after.borrow_mut() = Some((Key::Volume(volume(1)), Box::new(commits)));
        };
        *cell.hook.borrow_mut() = Some((Key::Volume(volume(1)), Box::new(reads)));
        let from = cell.fixture.world.events().len();
        let held = step_of(&cell.actuate(&survey), end(ended));
        let crossed = (Verdict::Wait(Reason::Moved), Some(Reclaim::RefusedOwner));
        assert_eq!((held.verdict, held.reclaim), crossed);
        assert_eq!(writes_and_detaches(&cell, from), [Event::Write(tenure())]);
        cell.drops = false;
        cell.after_actuate();
        assert_eq!(marks_the_new_owner(&mut cell, ended), 64, "{hosts} hosts");
    }
}

/// A peer's write ahead of the write-back of END-CROSSED refuses it, and a tick with no write left sends none. The
/// step waits with no further write in that tick, and the detach of a later tick writes the record back ahead of it.
#[test]
fn a_crossed_end_whose_write_back_is_refused_or_out_of_budget_waits_for_a_later_tick() {
    for (writes, reason, sent) in [(WRITES_PER_TICK, Reason::Moved, 2), (1, Reason::Budget, 1)] {
        let (mut cell, (ended, outgoing), survey) = planned_slot_end(2, writes);
        let (store, hook) = (cell.store().clone(), cell.hook.clone());
        let moves = move || {
            let mut peer = reconciler_client(&store);
            let read = peer.read::<ShardRecord>(tenure()).unwrap();
            peer.replace(&read, *read.value()).unwrap();
        };
        let (first, second) = (hook.clone(), hook);
        crosses_a_handoff(&cell, (ended, outgoing), move || {
            let behind = move || *second.borrow_mut() = Some((tenure(), Box::new(moves)));
            *first.borrow_mut() = Some((tenure(), Box::new(behind)));
        });
        let from = cell.fixture.world.events().len();
        let held = step_of(&cell.actuate(&survey), end(ended));
        let waits = (Verdict::Wait(reason), Some(Reclaim::RefusedStandby));
        assert_eq!((held.verdict, held.reclaim), waits);
        let seen = writes_and_detaches(&cell, from);
        assert_eq!(seen, vec![Event::Write(tenure()); sent], "{reason:?}");
        cell.hook.borrow_mut().take();
        cell.after_actuate();
        let (seen, _) = detach_tick(&mut cell, ended);
        assert_eq!(seen, [Event::Write(tenure()), detached(ended)]);
        let landed = cell.store().release();
        assert_eq!(landed, [Written::NotCommitted(Refusal::Condition)]);
    }
}

/// A takeover that the named standby starts behind the end of its entry refuses ahead of its write at each stage of
/// the reclaim, and the record keeps its owner.
#[test]
fn a_named_standby_whose_entry_ended_takes_nothing_over_while_the_loop_reclaims_it() {
    let (mut cell, ended) = ended_standby(2);
    let read = cell.shard(1);
    let registrant = crate::failover::fresh::tests::registrant;
    let (seq, _) = cell.volume(1).latest(ended).unwrap();
    let number = ended.get() as u8;
    let own = Pair {
        key: attachment_key(seq).unwrap(),
        ..crate::failover::evidence_tests::pair(number, number.into(), number.into())
    };
    let owner = cell.volume(1).enrolled(read.owner).unwrap();
    let table = std::cell::RefCell::new(Table {
        entries: vec![registrant(owner, 1, true), registrant(own, 2, false)],
        rtype: 2,
    });
    let local = local_of(ended, volume(1), own);
    let mut stages = Vec::new();
    for _ in 0..reattach_ticks(&cell) {
        let stage = (cell.listed(1).len(), latest(&cell, ended));
        if stages.last() != Some(&stage) {
            stages.push(stage);
        }
        let refused = take_over(&cell, &table, (ended, own), &local);
        let refused = refused.expect_err("the standby takes nothing over");
        assert!(matches!(refused.check, Check::Local(_)), "{refused:?}");
        assert_eq!(cell.shard(1), read);
        cell.tick();
    }
    let (ended, gone) = (Some(EventKind::Ended), Some(EventKind::Gone));
    assert_eq!(stages, [(2, ended), (1, ended), (1, gone)]);
    assert_eq!(table.borrow().entries.len(), 2);
}
