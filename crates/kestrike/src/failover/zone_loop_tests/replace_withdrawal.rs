use super::*;

use super::super::super::super::super::observe::condition;
use crate::failover::records::VolumeState;
use crate::failover::zone_loop::evidence::{ListedVolumeState, VolumeStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    Restart,
    UnknownReply,
}

fn ticks_to_the_next_attempt(cell: &mut Cell) -> (usize, Vec<Site>) {
    let first = attempt(cell);
    for tick in 0..ROUNDS {
        let from = cell.faults.borrow().effects();
        turn(cell);
        if attempt(cell) > first {
            let sites = cell.faults.borrow().sites[from..].to_vec();
            return (tick, sites);
        }
    }
    panic!("no next attempt in {ROUNDS} ticks");
}

fn stops(cell: &mut Cell, at: usize, commit: bool, behind: Behind) {
    let from = cell.faults.borrow().effects();
    let mut faults = cell.faults.borrow_mut();
    faults.survives = behind == Behind::UnknownReply;
    faults.at = Some((from + at, Arm::Timeout { commit }));
    drop(faults);
    let restarts = cell.restarts;
    turn(cell);
    let restarted = cell.restarts - restarts;
    assert_eq!(restarted, usize::from(behind == Behind::Restart));
}

fn first_of(sites: &[Site], (active, spare): (VolumeId, VolumeId)) -> usize {
    let (record, receipt) = (Key::Shard(shard(1)), Key::Replacement(shard(1)));
    let (served, made) = (Key::Volume(active), Key::Volume(spare));
    let written = [served, receipt, record, made, record, receipt].map(Site::Write);
    let first = sites.iter().position(|site| *site == written[0]);
    let first = first.expect("the displaced volume's record is written first");
    assert_eq!(sites[first..first + 6], written, "{sites:?}");
    first
}

fn every_volume_is_recorded(cell: &Cell, case: &str) {
    for (_, volume) in &cell.fixture.world.provider.created {
        let held = record_of(cell, *volume);
        assert_eq!(held.shard, Some(shard(1)), "{case}: {volume:?}");
    }
}

const STOPS: [(bool, Behind); 4] = [
    (false, Behind::Restart),
    (true, Behind::Restart),
    (false, Behind::UnknownReply),
    (true, Behind::UnknownReply),
];

#[test]
fn a_loop_that_stops_at_any_write_of_a_withdrawal_leaves_an_attempt_that_a_later_survey_ends() {
    let (mut control, lost, _) = withdrawing();
    control.fixture.world.volume(lost.active, in_use());
    let spare = control.shard(1).spare.unwrap().0;
    let (ticks, sites) = ticks_to_the_next_attempt(&mut control);
    let first = first_of(&sites, (lost.active, spare));
    for (at, site) in sites.iter().enumerate().skip(first).take(6) {
        for (commit, behind) in STOPS {
            let case = format!("write {at} {site:?} commit {commit} {behind:?}");
            let (mut cell, lost, _) = withdrawing();
            cell.fixture.world.volume(lost.active, in_use());
            for _ in 0..ticks {
                turn(&mut cell);
            }
            let spare = cell.shard(1).spare.unwrap().0;
            stops(&mut cell, at, commit, behind);
            settles(&mut cell, &case);
            for _ in 0..ROUNDS / 7 {
                turn(&mut cell);
            }
            let left = receipt(&cell, 1).unwrap();
            assert_eq!((left.attempt, left.phase), (2, Phase::Open), "{case}");
            assert_eq!(cell.shard(1).spare, None, "{case}");
            assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
            every_volume_is_recorded(&cell, &case);
            cell.fixture.world.volume(lost.active, error());
            flips(&mut cell, &lost, &case);
            assert_ne!(cell.shard(1).active, spare, "{case}");
        }
    }
}

fn spare_host_down() -> (Cell, Lost, VolumeId) {
    let (mut cell, lost) = lost_zone();
    let spare = named(&mut cell);
    let host = cell.shard(1).spare.unwrap().1;
    cell.lose(host.get());
    (cell, lost, spare)
}

#[test]
fn a_loop_that_stops_at_any_write_of_an_abandon_under_a_lost_spare_host_leaves_no_attempt_behind() {
    let (mut control, lost, spare) = spare_host_down();
    let (ticks, sites) = ticks_to_the_next_attempt(&mut control);
    let first = first_of(&sites, (lost.active, spare));
    for (at, site) in sites.iter().enumerate().skip(first).take(6) {
        for (commit, behind) in STOPS {
            let case = format!("write {at} {site:?} commit {commit} {behind:?}");
            let (mut cell, lost, spare) = spare_host_down();
            for _ in 0..ticks {
                turn(&mut cell);
            }
            stops(&mut cell, at, commit, behind);
            for _ in 0..ROUNDS / 7 {
                turn(&mut cell);
            }
            assert!(attempt(&cell) > 1, "{case}: {:?}", receipt(&cell, 1));
            assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
            every_volume_is_recorded(&cell, &case);
            super::super::super::turns_to_flip(&mut cell, &lost);
            assert_ne!(cell.shard(1).active, spare, "{case}");
        }
    }
}

#[test]
fn a_rejected_spare_ends_its_attempt_over_a_healthy_volume_and_waits_over_a_lost_one() {
    for healthy in [false, true] {
        let (mut cell, lost, _) = barrier_due();
        let spare = cell.shard(1).spare.unwrap().0;
        cell.fixture.world.attach(spare, foreign_instance());
        assert_eq!(
            verdict(&turn(&mut cell)),
            Some(Verdict::Alarm(Reason::Foreign))
        );
        assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
        if healthy {
            cell.fixture.world.volume(lost.active, in_use());
        }
        let mut foreign = 0;
        for _ in 0..ROUNDS / 7 {
            let alarm = Some(Verdict::Alarm(Reason::Foreign));
            foreign += usize::from(verdict(&turn(&mut cell)) == alarm);
        }
        let left = receipt(&cell, 1).unwrap();
        let expected = match healthy {
            true => (2, Phase::Open),
            false => (1, Phase::Created(spare)),
        };
        assert_eq!((left.attempt, left.phase), expected, "healthy {healthy}");
        assert_eq!(foreign == ROUNDS / 7, !healthy, "{foreign} alarms");
        assert!(!flipped(&cell, &lost), "healthy {healthy}");
    }
}

#[test]
fn a_rejected_spare_of_a_lost_host_waits_for_an_operator_also_where_a_report_states_that_host_s_row()
 {
    for stated in [false, true] {
        let (mut cell, lost, _) = barrier_due();
        let (spare, attacher) = cell.shard(1).spare.unwrap();
        cell.fixture.world.attach(spare, foreign_instance());
        turn(&mut cell);
        assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
        cell.lose(attacher.get());
        if stated {
            let record = cell.shard(1);
            let roles = [Some(record.owner), Some(attacher), lost.standby];
            let mut hosts = (1..=4).filter_map(Host::new);
            let bystander = hosts.find(|&at| !roles.contains(&Some(at)));
            let row = instance(attacher.get());
            (cell.fixture.stated).insert(bystander.unwrap().get(), row);
        }
        for tick in 0..ROUNDS / 7 {
            let read = verdict(&turn(&mut cell));
            let left = receipt(&cell, 1).unwrap();
            let kept = (left.attempt, left.phase);
            let case = format!("stated {stated}, tick {tick}, {read:?}");
            assert_eq!(kept, (1, Phase::Created(spare)), "{case}");
        }
        let alarm = Some(Verdict::Alarm(Reason::Foreign));
        assert_eq!(verdict(&turn(&mut cell)), alarm, "stated {stated}");
    }
}

/// The loop that rejected the spare has ended, so the row of the spare is the one evidence of its stray attachment. A
/// row in use that names no attachment tells nothing of it, and an available one shows that it left.
#[test]
fn a_rejected_spare_of_a_lost_host_keeps_its_attempt_behind_a_start_until_its_row_reads_free() {
    let (mut cell, _, _) = barrier_due();
    let (spare, attacher) = cell.shard(1).spare.unwrap();
    cell.fixture.world.attach(spare, foreign_instance());
    turn(&mut cell);
    assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    cell.lose(attacher.get());
    cell.restart();
    let row = |cell: &mut Cell, condition| {
        let mut rows = cell.fixture.world.volumes.iter_mut();
        let row = rows.find(|row| row.volume == spare).unwrap();
        (row.condition, row.attachments) = (condition, Vec::new());
    };
    row(&mut cell, in_use());
    for tick in 0..ROUNDS / 7 {
        let read = verdict(&turn(&mut cell));
        assert_eq!(attempt(&cell), 1, "tick {tick}, {read:?}");
    }
    let free = condition(ListedVolumeState::Available, VolumeStatus::Ok);
    row(&mut cell, free);
    turn(&mut cell);
    assert_eq!(attempt(&cell), 2, "the row reads free");
}

/// The receipt names one replacement and the shard's record another spare, and the volume that was lost recovers.
#[test]
fn an_attempt_beside_another_named_spare_ends_over_a_recovered_volume_and_frees_its_unit() {
    let (mut cell, lost) = lost_zone();
    let made = super::super::super::super::attached(&mut cell);
    let host = record_of(&cell, made).events[0].host;
    let other = super::super::super::super::own_spare_on(&cell, host);
    assert_ne!(other, made);
    cell.fixture.world.volume(other, in_use());
    cell.fixture.world.volume(lost.active, in_use());
    let (ticks, _) = ticks_to_the_next_attempt(&mut cell);
    assert!((ticks as u64) < 3 * SETTLE_US / TICK_US + 4, "{ticks}");
    assert_eq!(record_of(&cell, made).state, VolumeState::Retired);
    assert_eq!(cell.shard(1).spare, Some((other, host)), "the named spare");
    let next = cell.shard(2);
    cell.fixture.world.volume(next.active, error());
    for _ in 0..ROUNDS {
        if cell.shard(2).generation > next.generation {
            return;
        }
        turn(&mut cell);
    }
    panic!("the other shard's loss finds no unit");
}

#[test]
fn an_attempt_whose_volume_recovers_ahead_of_the_naming_ends_and_frees_its_unit() {
    let (mut cell, lost) = lost_zone();
    let spare = super::super::super::super::attached(&mut cell);
    assert_eq!(cell.shard(1).spare, None);
    cell.fixture.world.volume(lost.active, in_use());
    let (ticks, _) = ticks_to_the_next_attempt(&mut cell);
    assert!(ticks as u64 * TICK_US >= 3 * SETTLE_US - 4 * TICK_US);
    assert_eq!(record_of(&cell, spare).state, VolumeState::Retired);
    let other = cell.shard(2);
    cell.fixture.world.volume(other.active, error());
    for _ in 0..ROUNDS {
        if cell.shard(2).generation > other.generation {
            return;
        }
        turn(&mut cell);
    }
    panic!("the other shard's loss finds no unit");
}

#[test]
fn a_third_write_in_flight_never_commits_behind_the_end_of_its_attempt_and_a_transfer() {
    for (case, end) in [
        ("abandon", abandons as fn(Shared) -> Peer),
        ("reject", rejects),
    ] {
        let (mut cell, lost, standby) = barrier_due();
        let mut transfer = Transfer::of(&cell, standby);
        let ends = end(cell.store().clone());
        let handed = Handed::default();
        let seen = handed.clone();
        let then: Peer = Box::new(move || {
            ends();
            let read = transfer.reads();
            seen.borrow_mut().push(transfer.writes(read));
        });
        Place::BehindTheVolumeRead.arm(&mut cell, lost.active, then);
        let from = cell.fixture.world.events().len();
        turn(&mut cell);
        assert!(Place::ran(&cell), "{case}");
        assert_eq!(handed.borrow()[..], [Ok(())], "{case}: the transfer");
        assert_eq!(cell.shard(1).owner, standby, "{case}");
        let kept = latest(&cell.volume(1), standby);
        assert_eq!(
            kept,
            Some(EventKind::Attach),
            "{case}: the new owner's entry"
        );
        assert_eq!(detached_since(&cell, from), [], "{case}");
        cell.fixture.world.volume(lost.active, in_use());
        settles(&mut cell, case);
        assert_eq!(cell.shard(1).owner, standby, "{case}");
        let sent = detached_since(&cell, from);
        assert!(!sent.contains(&(lost.active, standby)), "{case}: {sent:?}");
    }
}

#[test]
fn a_third_write_parked_by_an_ended_loop_never_commits_behind_the_next_loop_s_withdrawal() {
    let (mut cell, lost, standby) = barrier_due();
    super::super::super::park(&cell, Key::Volume(lost.active));
    let step = turn(&mut cell);
    assert_eq!(verdict(&step), Some(Verdict::Wait(Reason::Unknown)));
    assert_eq!(step.detaches, [], "the third write is in flight");
    assert_eq!(cell.store().0.borrow().parked().len(), 1);
    cell.restart();
    cell.fixture.world.volume(lost.active, in_use());
    ticks_to_the_next_attempt(&mut cell);
    let mut transfer = Transfer::of(&cell, standby);
    let read = transfer.reads();
    assert_eq!(transfer.writes(read), Ok(()));
    let refused = [Written::NotCommitted(Refusal::Condition)];
    assert_eq!(cell.store().release(), refused);
    assert!(cell.volume(1).live(standby).is_some());
}

fn parked_entry(gone: Host) -> (Cell, Lost, VolumeId) {
    use crate::failover::reconcile::Binding;
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let spare = super::super::super::super::attached(&mut cell);
    let bound = instance(gone.get());
    plant_record(&cell, lost.active, |held| {
        held.push(EventKind::Gone, gone, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(bound);
    });
    let gate = StandbyGate::qualified();
    let bounds = *cell.bounds.bounds();
    let listing = cell.listed(1);
    let binding = Binding {
        instance: bound,
        unbound: &[],
        listing: Some(&listing),
        stated: &[],
    };
    let (faults, hook, after) = (&cell.faults, &cell.hook, &cell.after);
    let mut second = Cell::open(&cell.fixture, faults, hook, after, &cell.bounds);
    super::super::super::park(&cell, Key::Volume(lost.active));
    let parked = second.reconciler.record_standby(
        &gate,
        shard(1),
        lost.active,
        gone,
        ERA,
        &bounds,
        &binding,
    );
    let unknown = ReconcileError::Store(StoreError::Unknown);
    assert_eq!(parked.map(drop), Err(unknown));
    (cell, lost, spare)
}

#[test]
fn a_batch_that_ends_no_entry_refuses_an_attach_entry_parked_ahead_of_it() {
    for gone_listed in [false, true] {
        let case = format!("the gone host's instance listed {gone_listed}");
        let gone = free_host(&barrier_due().0, &[]);
        let (mut cell, lost, _) = parked_entry(gone);
        named(&mut cell);
        let (owner, standby) = (lost.owner, lost.standby.unwrap());
        let world = &mut cell.fixture.world;
        world.detach(lost.active, instance(standby.get()));
        if gone_listed {
            world.attach(lost.active, instance(gone.get()));
        }
        let commits = |cell: &Cell| {
            let store = cell.store().0.borrow();
            store.commit_count(&Key::Volume(lost.active))
        };
        let (before, held) = (commits(&cell), cell.volume(1));
        let from = cell.fixture.world.events().len();
        turn(&mut cell);
        let mut sent = detached_since(&cell, from);
        sent.sort_by_key(|&(_, host)| host != owner);
        let expected = [(lost.active, owner), (lost.active, gone)];
        assert_eq!(sent, expected[..1 + usize::from(gone_listed)], "{case}");
        assert!(commits(&cell) > before, "{case}: the batch's write");
        assert_eq!(cell.volume(1), held, "{case}: no entry ends");
        let refused = [Written::NotCommitted(Refusal::Condition)];
        assert_eq!(cell.store().release(), refused, "{case}");
        assert_eq!(cell.volume(1).live(gone), None, "{case}");
    }
}

fn entry_due() -> (Cell, Lost, crate::failover::zone_loop::plan::Survey, Host) {
    use crate::failover::zone_loop::plan::Step;
    let (mut cell, lost, standby) = barrier_due();
    abandons(cell.store().clone())();
    cell.fixture.world.volume(lost.active, in_use());
    cell.lose(standby.get());
    for _ in 0..ROUNDS {
        let survey = cell.survey();
        let steps = &survey.plan().steps;
        let due = steps.iter().find_map(|step| match *step {
            Step::RecordAttach {
                shard: of, host, ..
            } if of == shard(1) => Some(host),
            _ => None,
        });
        if let Some(host) = due {
            return (cell, lost, survey, host);
        }
        cell.actuate(&survey);
        cell.after_actuate();
    }
    panic!("no attach entry is due in {ROUNDS} ticks");
}

fn receipt_moves(store: Shared) -> Peer {
    Box::new(move || {
        let mut client = reconciler_client(&store);
        let read = client.read::<Receipt>(Key::Replacement(shard(1))).unwrap();
        let unchanged = read.value().clone();
        client.replace(&read, unchanged).unwrap();
    })
}

#[test]
fn an_attach_entry_waits_where_the_receipt_moved_behind_the_survey_that_planned_it() {
    let (mut cell, _, survey, host) = entry_due();
    cell.actuate(&survey);
    assert!(cell.volume(1).live(host).is_some(), "with no move");
    for ahead_of_the_step in [false, true] {
        let (mut cell, lost, survey, host) = entry_due();
        let moves = receipt_moves(cell.store().clone());
        if ahead_of_the_step {
            moves();
        } else {
            let count = Rc::new(std::cell::Cell::new(0));
            let key = Key::Volume(lost.active);
            let (mut control, _, planned, _) = entry_due();
            count_reads(&control.faults, key, count.clone());
            control.actuate(&planned);
            before_nth_read(&cell.faults, key, count.get() - 1, moves);
        }
        cell.actuate(&survey);
        assert!(cell.faults.borrow().before.is_none(), "the receipt moved");
        cell.after_actuate();
        assert_eq!(cell.volume(1).live(host), None, "{ahead_of_the_step}");
        settles(&mut cell, "behind the moved receipt");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Watch {
    Whole,
    OmitsTheShard,
    ReadsNoRecord,
    StandsStill,
}

fn reattached_behind_the_request(watch: Watch) -> u64 {
    let (mut cell, lost, _) = barrier_due();
    let third = free_host(&cell, &[]);
    let bound = instance(third.get());
    plant_record(&cell, lost.active, |held| {
        held.push(EventKind::Gone, third, ERA).unwrap();
        held.events.last_mut().unwrap().instance = Some(bound);
    });
    let store = cell.store().clone();
    let (hosts, shards) = (cell.fixture.hosts, cell.fixture.shards);
    let whole = super::super::super::super::super::directory::listing(hosts, shards);
    let kept = cell.fixture.listing.clone().unwrap_or(whole);
    let (faults, hook, after) = (&cell.faults, &cell.hook, &cell.after);
    let mut second = Cell::open(&cell.fixture, faults, hook, after, &cell.bounds);
    for at in 0..70 {
        let last = at == 69;
        if last && watch == Watch::OmitsTheShard {
            let mut listing = kept.clone();
            listing.version += 1;
            listing.shards.retain(|entry| entry.shard != shard(1));
            cell.fixture.listing = Some(listing);
        }
        let directory = Ok(cell.fixture.directory());
        cell.fixture.listing = Some(kept.clone());
        if watch == Watch::ReadsNoRecord {
            cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
        }
        second.survey(directory, &mut cell.fixture.world, cell.now_us);
        cell.faults.borrow_mut().unread = None;
        cell.survey();
        cell.now_us += TICK_US;
    }
    cell.fixture.world.attach(lost.active, bound);
    let stalled_us = cell.now_us;
    if watch == Watch::StandsStill {
        cell.now_us += SETTLE_US + 2 * TICK_US;
    }
    let from = cell.fixture.world.events().len();
    let sent_us = cell.now_us;
    turn(&mut cell);
    let sent = detached_since(&cell, from);
    assert!(sent.contains(&(lost.active, third)), "{watch:?}: {sent:?}");
    cell.zone = second;
    for host in (1..=cell.fixture.hosts).filter_map(Host::new) {
        if ![lost.owner, third].contains(&host) {
            cell.lose(host.get());
        }
    }
    abandons(store)();
    cell.fixture.world.volume(lost.active, in_use());
    if watch == Watch::OmitsTheShard {
        let mut listing = kept;
        listing.version += 2;
        cell.fixture.listing = Some(listing);
    }
    if watch == Watch::StandsStill {
        let now_us = std::mem::replace(&mut cell.now_us, stalled_us);
        cell.survey();
        cell.now_us = now_us;
    }
    while cell.volume(1).live(third).is_none() {
        let waited = cell.now_us - sent_us;
        assert!(waited < 9 * SETTLE_US, "{watch:?}: no attach entry");
        round(&mut cell);
    }
    cell.now_us - TICK_US - sent_us
}

#[test]
fn a_new_entry_behind_an_attempt_waits_from_the_survey_behind_the_one_that_saw_its_end() {
    for watch in [
        Watch::Whole,
        Watch::OmitsTheShard,
        Watch::ReadsNoRecord,
        Watch::StandsStill,
    ] {
        let gap_us = reattached_behind_the_request(watch);
        let least_us = 2 * TICK_US + SETTLE_US;
        assert!(gap_us >= least_us, "{watch:?}: {gap_us} behind the request");
        assert!(gap_us <= least_us + 2 * TICK_US, "{watch:?}: {gap_us}");
    }
}

#[test]
fn an_entry_that_ends_between_a_survey_s_reads_waits_from_the_survey_that_finds_it_ended() {
    let (mut cell, lost, standby) = barrier_due();
    let (faults, hook, after) = (&cell.faults, &cell.hook, &cell.after);
    let mut second = Cell::open(&cell.fixture, faults, hook, after, &cell.bounds);
    for _ in 0..70 {
        let directory = Ok(cell.fixture.directory());
        second.survey(directory, &mut cell.fixture.world, cell.now_us);
        cell.now_us += TICK_US;
    }
    let world = &mut cell.fixture.world;
    world.detach(lost.active, instance(standby.get()));
    world.volume(lost.active, in_use());
    let store = cell.store().clone();
    let (barring, abandoning) = (bars(store.clone(), standby), abandons(store));
    let peer: Peer = Box::new(move || {
        barring();
        abandoning();
    });
    cell.faults.borrow_mut().before = Some((Key::Replacement(shard(1)), peer));
    cell.zone = second;
    let survey = cell.survey();
    assert!(cell.faults.borrow().before.is_none(), "the peer's attempt");
    let view = survey.observation().zone.as_ref().unwrap();
    let own = view.shards.iter().find(|held| held.shard == shard(1));
    let read = own.unwrap().records.as_ref().unwrap().as_ref().unwrap();
    assert!(read.active.live(standby).is_some(), "ahead of the end");
    let seen_us = cell.now_us;
    cell.actuate(&survey);
    cell.after_actuate();
    let freed = standby_freed(&mut cell, standby, "between the reads");
    let least_us = 2 * TICK_US + 2 * SETTLE_US;
    let waited_us = freed.gone_us - seen_us;
    assert!(waited_us >= least_us, "{waited_us} behind the survey");
}

fn healthy_run_at_the_bound() -> (Cell, Lost) {
    let (mut cell, lost, _) = withdrawing();
    let bound = cell.now_us + TICK_US + 3 * SETTLE_US;
    while cell.now_us < bound {
        cell.fixture.world.volume(lost.active, unvalued());
        turn(&mut cell);
    }
    assert_eq!(attempt(&cell), 1);
    assert_eq!(loss_run(cell.bounds.config().loss_ticks), 2);
    (cell, lost)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reading {
    Healthy,
    NoStatus,
    NoRecord,
    NoDirectory,
    ObservedNoDirectory,
}

fn reads(cell: &mut Cell, lost: &Lost, reading: Reading) {
    let status = match reading {
        Reading::NoStatus => unvalued(),
        _ => in_use(),
    };
    cell.fixture.world.volume(lost.active, status);
    for number in 1..=cell.fixture.hosts {
        cell.fixture.publish(number, &[]);
    }
    if reading == Reading::NoRecord {
        cell.faults.borrow_mut().unread = Some(Key::Shard(shard(1)));
    }
    let unreachable = crate::failover::zone_loop::sources::Unreachable;
    if reading == Reading::ObservedNoDirectory {
        let world = &mut cell.fixture.world;
        drop(cell.zone.observe(Err(unreachable), world, cell.now_us));
        return;
    }
    let directory = match reading {
        Reading::NoDirectory => Err(unreachable),
        _ => Ok(cell.fixture.directory()),
    };
    let survey = (cell.zone).survey(directory, &mut cell.fixture.world, cell.now_us);
    cell.faults.borrow_mut().unread = None;
    cell.actuate(&survey);
}

#[test]
fn a_tick_that_read_as_failed_or_read_no_record_breaks_the_healthy_run_of_a_withdrawal() {
    use Reading::{Healthy, NoDirectory, NoRecord, NoStatus, ObservedNoDirectory};
    let runs: [(&str, &[&[Reading]], usize); 7] = [
        ("two healthy ticks", &[&[Healthy], &[Healthy]], 2),
        (
            "no status, then healthy",
            &[&[NoStatus, Healthy], &[Healthy], &[Healthy]],
            3,
        ),
        (
            "no record, then healthy",
            &[&[NoRecord, Healthy], &[Healthy], &[Healthy]],
            3,
        ),
        (
            "no directory, then healthy",
            &[&[NoDirectory, Healthy], &[Healthy], &[Healthy]],
            3,
        ),
        (
            "an observation alone with no directory, then healthy",
            &[
                &[Healthy],
                &[ObservedNoDirectory, Healthy],
                &[Healthy],
                &[Healthy],
            ],
            4,
        ),
        (
            "a tick with no record",
            &[&[Healthy], &[NoRecord], &[Healthy], &[Healthy]],
            4,
        ),
        (
            "a tick with no directory",
            &[&[Healthy], &[NoDirectory], &[Healthy], &[Healthy]],
            4,
        ),
    ];
    for (case, ticks, withdrawn) in runs {
        let (mut cell, lost) = healthy_run_at_the_bound();
        for (tick, readings) in (1..).zip(ticks) {
            for (again, reading) in (0..).zip(readings.iter()) {
                cell.now_us += again * TICK_US / 4;
                reads(&mut cell, &lost, *reading);
                cell.now_us -= again * TICK_US / 4;
            }
            cell.now_us += TICK_US;
            let expected = 1 + u32::from(tick == withdrawn);
            assert_eq!(attempt(&cell), expected, "{case}: tick {tick}");
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spare {
    Advances,
    Unlisted,
    HostDrains,
    HostMoves,
}

fn barrier_due_beside_the_owner() -> (Cell, Lost, Host) {
    use crate::failover::zone_loop::directory::DirectoryState;
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    cell.drain(lost.owner);
    named(&mut cell);
    cell.list(lost.owner, DirectoryState::Active);
    let (standby, spare) = (lost.standby.unwrap(), cell.shard(1).spare.unwrap());
    assert_ne!(spare.1, lost.owner, "the spare of another host");
    (cell, lost, standby)
}

fn moves_host(cell: &mut Cell, host: Host) {
    use crate::failover::rollout::{Bounds, MoveId};
    let gate = StandbyGate::qualified();
    let bounds = Bounds::new(
        1,
        1,
        TICK_US,
        60 * TICK_US,
        30 * TICK_US,
        3 * TICK_US,
        0,
        u64::MAX,
    );
    let deadline = core::num::NonZeroU32::new(20_000_000).unwrap();
    let opened = cell.zone.open_served(&gate, bounds.unwrap(), deadline, 100);
    assert_eq!(opened, Ok(()));
    let moves = vec![(host, MoveId::new([7; 16]))];
    let rebuilt = cell
        .zone
        .rebuild_deploy(Vec::new(), moves, None, cell.now_us);
    assert_eq!(rebuilt, Some(Ok(())));
}

#[test]
fn a_kept_loss_beside_a_spare_that_cannot_reach_the_fence_withdraws_over_a_healthy_volume() {
    for state in [
        Spare::Advances,
        Spare::Unlisted,
        Spare::HostDrains,
        Spare::HostMoves,
    ] {
        let (mut cell, lost, _) = match state {
            Spare::HostDrains => barrier_due_beside_the_owner(),
            _ => barrier_due(),
        };
        let (spare, host) = cell.shard(1).spare.unwrap();
        assert_eq!(turn(&mut cell).detaches.len(), 2, "{state:?}");
        cell.fixture.world.volume(lost.active, in_use());
        match state {
            Spare::Advances => {}
            Spare::Unlisted => cell.fixture.world.detach(spare, instance(host.get())),
            Spare::HostDrains => cell.drain(host),
            Spare::HostMoves => moves_host(&mut cell, host),
        }
        let mut ticks = 0;
        while attempt(&cell) == 1 && !flipped(&cell, &lost) {
            assert!(ticks < ROUNDS / 5, "{state:?}: neither a flip nor an end");
            turn(&mut cell);
            ticks += 1;
        }
        assert_eq!(flipped(&cell, &lost), state == Spare::Advances, "{state:?}");
        let withdrawn = u32::from(state != Spare::Advances);
        assert_eq!(attempt(&cell), 1 + withdrawn, "{state:?}");
    }
}

fn owner_alone_detached(one_call: bool) -> (Cell, Lost, Host, usize) {
    let (mut cell, lost, standby) = barrier_due();
    let (owner, active) = (lost.owner, lost.active);
    let lingers = DetachFault::Lingers;
    cell.fixture.world.faults.detach.push_back(lingers);
    let from = cell.fixture.world.events().len();
    if one_call {
        let whole = cell.zone.bounds.clone();
        cell.zone.bounds = whole.clone().with_calls(1);
        let earlier = crate::failover::zone_loop::reclaim::Sent {
            at_us: 0,
            returned_us: None,
            undated: false,
        };
        let of_the_standby = (active, instance(standby.get()));
        cell.zone.detached.insert(of_the_standby, earlier);
        turn(&mut cell);
        cell.zone.bounds = whole;
    } else {
        let world = &mut cell.fixture.world;
        world.detach(active, instance(standby.get()));
        turn(&mut cell);
        let world = &mut cell.fixture.world;
        world.attach(active, instance(standby.get()));
    }
    assert_eq!(detached_since(&cell, from), [(active, owner)]);
    (cell, lost, standby, from)
}

#[test]
fn an_owner_whose_instance_an_attempt_detached_takes_no_role_ahead_of_the_settle_behind_it() {
    use crate::failover::retire::Stale;
    for (one_call, restarts) in [(false, false), (true, false), (true, true)] {
        let case = format!("one call {one_call} restarts {restarts}");
        let (mut cell, lost, standby, from) = owner_alone_detached(one_call);
        let (owner, active) = (lost.owner, lost.active);
        let sent_us = cell.now_us - TICK_US;
        let entry = cell.volume(1).live(owner);
        assert!(entry.is_some(), "{case}: the owner keeps its entry");
        abandons(cell.store().clone())();
        cell.fixture.world.volume(active, in_use());
        let mut out = Transfer::of(&cell, standby);
        let read = out.reads();
        assert_eq!(out.writes(read), Ok(()), "{case}");
        cell.fixture.owners_serve = true;
        if restarts {
            cell.restart();
        }
        let mut back = Transfer::of(&cell, owner);
        let read = back.reads();
        let refused = Err(Some(StoreError::Stale(Stale::Target)));
        assert_eq!(back.writes(read), refused, "{case}: no named standby");
        let hosts = (1..=cell.fixture.hosts).filter_map(Host::new);
        let others = hosts.filter(|host| ![owner, standby].contains(host));
        others.for_each(|host| cell.lose(host.get()));
        while cell.shard(1).standby != Some(owner) {
            assert!(cell.now_us < sent_us + 9 * SETTLE_US, "{case}: no role");
            turn(&mut cell);
        }
        let named_us = cell.now_us - TICK_US;
        let least_us = 2 * TICK_US + SETTLE_US;
        let waited_us = named_us - sent_us;
        assert!(waited_us >= least_us, "{case}: {waited_us}");
        assert!(waited_us <= least_us + 3 * TICK_US, "{case}: {waited_us}");
        assert_eq!(cell.volume(1).live(owner), entry, "{case}");
        land(&mut cell, from);
        assert_eq!(cell.shard(1).owner, standby, "{case}: ahead of its return");
    }
}

#[test]
fn a_loss_barrier_with_no_write_left_in_the_tick_detaches_nothing_and_waits_for_the_budget() {
    let (mut cell, lost, standby) = barrier_due();
    let whole = cell.zone.bounds.clone();
    cell.zone.bounds = whole.clone().with_writes(0);
    let commits = |cell: &Cell, key| cell.store().0.borrow().commit_count(&key);
    let (record, held) = (Key::Shard(shard(1)), Key::Volume(lost.active));
    let before = [record, held].map(|key| commits(&cell, key));
    let step = turn(&mut cell);
    assert_eq!(step.detaches, []);
    assert_eq!(verdict(&step), Some(Verdict::Wait(Reason::Budget)));
    let after = [record, held].map(|key| commits(&cell, key));
    assert_eq!(
        after,
        [before[0] + 1, before[1]],
        "the shard's barrier alone"
    );
    assert_eq!(receipt(&cell, 1).unwrap().fence, None, "no fence mark");
    assert!(cell.volume(1).live(standby).is_some());
    cell.zone.bounds = whole.with_writes(1);
    assert_eq!(turn(&mut cell).detaches.len(), 2, "one write is enough");
    assert_eq!(latest(&cell.volume(1), standby), Some(EventKind::Ended));
}

#[test]
fn a_withdrawal_in_a_build_that_writes_no_fence_mark_ends_the_attempt_and_leaves_a_whole_shard() {
    for restart in [false, true] {
        let _unwritten = crate::failover::loss::WriterHeld::set();
        let (mut cell, lost, standby) = barrier_due();
        assert_eq!(turn(&mut cell).detaches.len(), 2);
        assert_eq!(receipt(&cell, 1).unwrap().fence, None);
        if restart {
            cell.restart();
        }
        cell.fixture.world.volume(lost.active, in_use());
        let (ticks, _) = ticks_to_the_next_attempt(&mut cell);
        let stage = 3 * SETTLE_US / TICK_US;
        assert!((ticks as u64) < stage + 4, "{restart}: {ticks}");
        let successors = settles(&mut cell, "no mark");
        assert!(!successors.contains(&standby), "{successors:?}");
        assert!(!flipped(&cell, &lost), "{restart}");
        cell.clean();
    }
}

#[test]
fn a_detached_volume_with_no_status_waits_under_the_fence_alarm_until_it_lists_one() {
    for (marked, restart, flips_over) in [
        (true, false, true),
        (true, true, false),
        (false, false, false),
        (false, true, false),
    ] {
        let case = format!("mark {marked} restart {restart}");
        let _unwritten = (!marked).then(crate::failover::loss::WriterHeld::set);
        let (mut cell, lost, _) = barrier_due();
        assert_eq!(turn(&mut cell).detaches.len(), 2);
        assert!(!lists(&cell, lost.active, lost.owner), "{case}");
        if restart {
            cell.restart();
        }
        cell.fixture.world.volume(lost.active, unvalued());
        let next = cell.volume(1).next;
        let mut last = None;
        for _ in 0..ROUNDS / 5 {
            last = verdict(&turn(&mut cell));
        }
        assert_eq!(flipped(&cell, &lost), flips_over, "{case}");
        if flips_over {
            continue;
        }
        assert_eq!(attempt(&cell), 1, "{case}: no withdrawal");
        assert_eq!(cell.volume(1).next, next, "{case}: no new entry");
        assert_eq!(last, Some(Verdict::Alarm(Reason::Fence)), "{case}");
        cell.fixture.world.volume(lost.active, in_use());
        settles(&mut cell, &case);
    }
}

#[test]
fn an_attach_entry_planned_with_no_receipt_leaves_its_row_to_a_receipt_that_opens_behind_the_survey()
 {
    use crate::failover::zone_loop::plan::Step;
    let (mut cell, lost) = lost_zone();
    cell.fixture.world.volume(lost.active, in_use());
    cell.drops = false;
    cell.lose(lost.standby.unwrap().get());
    let full = MAX_EVENTS - 1;
    plant_record(&cell, lost.active, |held| {
        while held.events.len() < full {
            held.push(EventKind::Detach, crate::failover::sim::host(910), ERA);
        }
    });
    let due = |step: &Step| matches!(step, Step::RecordAttach { shard: of, .. } if *of == shard(1));
    let survey = loop {
        assert!(cell.now_us < 900 * TICK_US, "no attach entry is due");
        let survey = cell.survey();
        if survey.plan().steps.iter().any(due) {
            break survey;
        }
        cell.actuate(&survey);
        cell.after_actuate();
    };
    let layout = crate::failover::sim::layout();
    let record = cell.shard(1);
    open_with(&mut cell, &record, layout, true);
    let next = cell.volume(1).next;
    cell.actuate(&survey);
    assert_eq!(cell.volume(1).next, next, "no entry");
    assert_eq!(cell.volume(1).events.len(), full, "the row is free");
}

#[test]
fn a_barrier_ends_no_entry_whose_looked_up_instance_another_entry_binds() {
    use crate::failover::attachments::Peer as Row;
    let gate = StandbyGate::qualified();
    let (cell, lost, standby) = barrier_due();
    let third = free_host(&cell, &[]);
    plant_record(&cell, lost.active, |held| {
        held.push(EventKind::Attach, third, ERA).unwrap();
        assert_eq!(held.events.last().unwrap().instance, None);
    });
    let bound = instance(standby.get());
    let rows = [Row {
        host: third,
        instance: bound,
    }];
    let record = cell.shard(1);
    let (target, spare) = (Target::of(&record), record.spare.unwrap());
    let mut loops = peer(&cell);
    let witness = loops.displacement(&gate, shard(1), target, spare, &rows, &[]);
    let barred = loops.bar(&gate, &witness.unwrap()).unwrap();
    let held = cell.volume(1);
    let refused = loops.end_named(&gate, &barred, &[bound]);
    assert_eq!(refused.map(drop), Err(ReconcileError::Conflict));
    assert_eq!(cell.volume(1), held, "both entries stand");
}

#[test]
fn a_batch_cut_at_the_tick_s_calls_ends_the_entry_of_each_host_it_detaches_and_of_no_other() {
    let (mut cell, lost) = lost_zone();
    cell.fixture.waiting = true;
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    named(&mut cell);
    let standby = lost.standby.unwrap();
    let single = cell.bounds.clone().with_calls(1);
    (cell.bounds, cell.zone.bounds) = (single.clone(), single);
    let from = cell.fixture.world.events().len();
    for sent in 1..=3 {
        assert_eq!(turn(&mut cell).detaches.len(), 1);
        let detached = detached_since(&cell, from);
        assert_eq!(detached.len(), sent);
        for host in [standby, third] {
            let ended = latest(&cell.volume(1), host) == Some(EventKind::Ended);
            assert_eq!(ended, detached.contains(&(lost.active, host)), "{host:?}");
        }
        assert!(cell.volume(1).live(lost.owner).is_some(), "the owner");
    }
}

#[test]
fn a_barrier_inside_a_withdrawal_s_reads_ends_no_entry_behind_it() {
    let withdrawal_due = || {
        let (mut cell, lost, standby) = barrier_due();
        cell.restart();
        cell.fixture.world.volume(lost.active, in_use());
        (cell, lost, standby)
    };
    let (mut control, _, _) = withdrawal_due();
    let (ticks, _) = ticks_to_the_next_attempt(&mut control);
    let record = Key::Shard(shard(1));
    let step_reads = {
        let (mut cell, _, _) = withdrawal_due();
        (0..ticks).for_each(|_| drop(turn(&mut cell)));
        let survey = cell.survey();
        let count = Rc::new(std::cell::Cell::new(0));
        count_reads(&cell.faults, record, count.clone());
        cell.actuate(&survey);
        cell.faults.borrow_mut().before = None;
        count.get()
    };
    assert!(step_reads > 0);
    for read in 0..step_reads {
        let (mut cell, lost, standby) = withdrawal_due();
        (0..ticks).for_each(|_| drop(turn(&mut cell)));
        let survey = cell.survey();
        let barred = Rc::new(RefCell::new(None));
        let (seen, store) = (barred.clone(), cell.store().clone());
        let bars: Peer = Box::new(move || {
            let gate = StandbyGate::qualified();
            let mut other = Reconciler::new(reconciler_client(&store));
            let read = other
                .read::<VolumeRecord>(Key::Volume(lost.active))
                .unwrap();
            other.settle_mark(&gate, &read).unwrap();
            let held: ShardRecord = stored(&store, record);
            let (target, spare) = (Target::of(&held), held.spare);
            let witness = spare.map(|spare| {
                let read = other.displacement(&gate, shard(1), target, spare, &[], &[]);
                other.bar(&gate, &read.unwrap()).unwrap()
            });
            *seen.borrow_mut() = witness.map(|witness| (other, witness));
        });
        before_nth_read(&cell.faults, record, read, bars);
        cell.actuate(&survey);
        assert!(cell.faults.borrow().before.is_none(), "read {read}");
        let withdrawn = cell.shard(1).spare.is_none();
        let Some((mut other, witness)) = barred.borrow_mut().take() else {
            continue;
        };
        let gate = StandbyGate::qualified();
        let ended = other.end_named(&gate, &witness, &[instance(standby.get())]);
        assert!(
            !withdrawn || ended.is_err(),
            "read {read}: an end behind it"
        );
    }
}

#[test]
fn a_designation_waits_where_the_receipt_moved_behind_the_survey_that_planned_it() {
    use crate::failover::zone_loop::plan::Step;
    let designation_due = || {
        let (mut cell, lost, standby) = barrier_due();
        abandons(cell.store().clone())();
        cell.fixture.world.volume(lost.active, in_use());
        cell.lose(standby.get());
        for _ in 0..ROUNDS {
            let survey = cell.survey();
            let due = survey.plan().steps.iter().find_map(|step| match *step {
                Step::Designate {
                    shard: of, host, ..
                } if of == shard(1) => Some(host),
                _ => None,
            });
            if let Some(host) = due {
                return (cell, survey, host);
            }
            cell.actuate(&survey);
            cell.after_actuate();
        }
        panic!("no designation is due in {ROUNDS} ticks");
    };
    let (mut cell, survey, host) = designation_due();
    cell.actuate(&survey);
    assert_eq!(cell.shard(1).standby, Some(host), "with no move");
    let (mut cell, survey, _) = designation_due();
    let named = cell.shard(1).standby;
    receipt_moves(cell.store().clone())();
    cell.actuate(&survey);
    assert_eq!(cell.shard(1).standby, named, "behind the moved receipt");
    cell.after_actuate();
    settles(&mut cell, "behind the moved receipt");
}

#[test]
fn no_attach_entry_goes_out_on_the_survey_that_sees_an_attempt_s_end() {
    use crate::failover::zone_loop::plan::Step;
    for first_read in [false, true] {
        let (mut cell, _, _, host) = entry_due();
        if first_read {
            let (hosts, shards) = (cell.fixture.hosts, cell.fixture.shards);
            let whole = super::super::super::super::super::directory::listing(hosts, shards);
            let kept = cell.fixture.listing.clone().unwrap_or(whole);
            let mut omits = kept.clone();
            omits.version += 1;
            omits.shards.retain(|entry| entry.shard != shard(1));
            cell.fixture.listing = Some(omits);
            cell.survey();
            let mut again = kept;
            again.version += 2;
            cell.fixture.listing = Some(again);
        } else {
            receipt_moves(cell.store().clone())();
        }
        cell.now_us += TICK_US;
        for pending in [true, false] {
            let survey = cell.survey();
            let due = survey.plan().steps.iter().any(|step| {
                matches!(*step, Step::RecordAttach { shard: of, host: at, .. } if (of, at) == (shard(1), host))
            });
            assert!(due, "first read {first_read}: the entry is planned");
            cell.actuate(&survey);
            cell.after_actuate();
            let written = cell.volume(1).live(host).is_some();
            assert_eq!(written, !pending, "first read {first_read}");
        }
    }
}

#[test]
fn an_owner_takes_no_role_on_the_survey_that_sees_an_attempt_s_end() {
    use crate::failover::zone_loop::plan::Step;
    let (mut cell, lost, standby, _) = owner_alone_detached(true);
    let owner = lost.owner;
    abandons(cell.store().clone())();
    cell.fixture.world.volume(lost.active, in_use());
    let mut out = Transfer::of(&cell, standby);
    let read = out.reads();
    assert_eq!(out.writes(read), Ok(()));
    cell.fixture.owners_serve = true;
    let hosts = (1..=cell.fixture.hosts).filter_map(Host::new);
    let others = hosts.filter(|host| ![owner, standby].contains(host));
    others.for_each(|host| cell.lose(host.get()));
    let due = |survey: &crate::failover::zone_loop::plan::Survey| {
        survey.plan().steps.iter().any(|step| {
            matches!(*step, Step::Designate { shard: of, host, .. } if (of, host) == (shard(1), owner))
        })
    };
    let mut ticks = 0;
    loop {
        let survey = cell.survey();
        if due(&survey) {
            break;
        }
        assert!(ticks < ROUNDS, "no designation of the owner is due");
        cell.actuate(&survey);
        cell.after_actuate();
        ticks += 1;
    }
    receipt_moves(cell.store().clone())();
    cell.now_us += TICK_US;
    let end_us = cell.now_us;
    let survey = cell.survey();
    assert!(due(&survey), "the role is planned on the survey of the end");
    cell.actuate(&survey);
    assert_eq!(cell.shard(1).standby, None, "while the end is pending");
    cell.after_actuate();
    while cell.shard(1).standby != Some(owner) {
        assert!(cell.now_us < end_us + 3 * SETTLE_US, "no role");
        turn(&mut cell);
    }
    let named_us = cell.now_us - TICK_US;
    assert!(named_us >= end_us + 2 * TICK_US + SETTLE_US, "{named_us}");
}

#[test]
fn a_rejection_that_leaves_the_receipt_as_it_was_ends_the_attempt_for_the_next_attach_entry() {
    use super::super::super::ParkShard;
    use crate::failover::standbys::Census;
    use crate::failover::zone_loop::plan::Step;
    use crate::storage::store::Client;
    use crate::storage::store::sim::{AsReconciler, MemLog};
    let (mut cell, lost, _) = barrier_due();
    let third = free_host(&cell, &[]);
    assert_eq!(turn(&mut cell).detaches.len(), 2);
    cell.fixture.world.volume(lost.active, in_use());
    let mut census = reconciler_client(cell.store());
    let zone = super::super::super::super::super::observe::ZONE;
    let read = census.read::<Census>(Key::Standbys(zone)).unwrap();
    let moved = crate::failover::standbys::tests::rehosted(read.value(), shard(1), third);
    census.replace(&read, moved.unwrap()).unwrap();
    let store = cell.store().clone();
    let record = cell.shard(1);
    let request = Retirement::new(
        shard(1),
        record.spare.unwrap().0,
        Role::Spare,
        Target::of(&record),
        Trigger::VolumeState,
    );
    let client = Client::open(AsReconciler(ParkShard(store.clone())), MemLog::default());
    let rejected = Reconciler::new(client.unwrap()).retire_spare(shard(1), &request.unwrap());
    let unknown = Err(ReconcileError::Store(StoreError::Unknown));
    assert_eq!(rejected.map(drop), unknown, "the removal is parked");
    cell.survey();
    let left = receipt(&cell, 1);
    assert!(matches!(store.release()[..], [Written::Committed(_)]));
    assert_eq!((cell.shard(1).spare, receipt(&cell, 1)), (None, left));
    cell.now_us += TICK_US;
    for pending in [true, false] {
        let survey = cell.survey();
        let due = survey.plan().steps.iter().any(|step| {
            matches!(*step, Step::RecordAttach { shard: of, host, .. } if (of, host) == (shard(1), third))
        });
        assert!(due, "the entry is planned");
        cell.actuate(&survey);
        cell.after_actuate();
        let written = cell.volume(1).live(third).is_some();
        assert_eq!(written, !pending, "while the end is pending: {pending}");
    }
}
