use crate::failover::reconcile::Reconciler;
use crate::failover::records::{ERA, Host, ShardRecord};
use crate::failover::report::alarm_tests::controls::{self, Twin};
use crate::failover::report::alarm_tests::{fired_on_parts, signal_on_part, window_of};
use crate::failover::report::status::{ZonePart, need_at, verdict_at};
use crate::failover::sim::{host, layout};
use crate::failover::standbys::Need;
use crate::failover::zone_loop::Tick;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::Step;
use crate::failover::zone_loop::status::{Blocker, ShardState};
use crate::storage::store::sim::{AsProvisioner, MemLog};
use crate::storage::store::{Client, Key};
use crate::storage::store_tests::record;

use super::actuate::{Cell, fence, reconciler_client, shard};
use super::config::bounds;
use super::directory::{instance, listing};
use super::observe::{S, in_use, volume};
use super::replace::{FLIP_TICKS, flipped, lost_zone, receipt};

const ROW: &str = "owner-lost-unfenced";

fn counts(part: &ZonePart) -> (u32, u32) {
    (
        part.owners_lost_unfenced,
        part.owners_lost_unfenced_replaced,
    )
}

fn lost_hosts(part: &ZonePart) -> u32 {
    part.hosts.verdicts[verdict_at(HostEvidence::Lost)]
}

fn surveyed(cell: &mut Cell) -> Tick {
    for number in 1..=cell.fixture.hosts {
        if !cell.silent.contains(&number) {
            cell.fixture.publish(number, &[]);
        }
    }
    let directory = Ok(cell.fixture.directory());
    crate::failover::zone_loop::plan::FRESH_FIRST.set(cell.withholds);
    (cell.zone).tick(directory, &mut cell.fixture.world, cell.now_us)
}

fn round(cell: &mut Cell) -> (Tick, Vec<Outcome>) {
    let tick = surveyed(cell);
    let outcomes = cell.actuate(&tick.survey);
    cell.after_actuate();
    (tick, outcomes)
}

fn round_unactuated(cell: &mut Cell) -> Tick {
    let tick = surveyed(cell);
    cell.now_us += 10 * S;
    tick
}

fn row_of(tick: &Tick, number: u32) -> (ShardState, Option<Blocker>) {
    let rows = &tick.survey.status().shards;
    let row = rows.iter().find(|row| row.shard.get() == number).unwrap();
    (row.state, row.blocker)
}

fn waited_on_the_owner(outcomes: &[Outcome], number: u32) -> bool {
    outcomes.iter().any(|outcome| {
        matches!(outcome.step, Step::RecordAttach { shard, .. } if shard.get() == number)
            && outcome.verdict == Verdict::Wait(Reason::OwnerNotReady)
    })
}

fn create_unstarted(cell: &mut Cell, number: u32, owner: Host) {
    let store = cell.store().clone();
    let client = Client::open(AsProvisioner(store.clone()), MemLog::default()).unwrap();
    let created = ShardRecord {
        shard: shard(number),
        active: volume(number),
        owner,
        spare: None,
        ..record()
    };
    Reconciler::new(client).create_shard(created).unwrap();
    let mut reconciler = Reconciler::new(reconciler_client(&store));
    reconciler.provision(volume(number), layout()).unwrap();
    reconciler
        .record_attach(volume(number), owner, ERA)
        .unwrap();
    cell.fixture.world.volume(volume(number), in_use());
    (cell.fixture.world).attach(volume(number), instance(owner.get()));
    cell.fixture.shards = number;
    let mut listed = cell.fixture.listing.clone().unwrap();
    listed.version += 1;
    listed.shards = listing(cell.fixture.hosts, number).shards;
    cell.fixture.listing = Some(listed);
}

#[test]
fn a_replaced_shard_whose_first_owner_is_lost_ahead_of_its_bump_counts_on_each_status_and_fires_the_row()
 {
    let (mut cell, lost) = lost_zone();
    cell.run_until(FLIP_TICKS, |cell| flipped(cell, &lost));
    let named = cell.shard(1);
    assert_eq!(
        (named.owner, named.attempts, named.standby),
        (lost.owner, 0, None),
        "the flip names the attach host owner at E = 0 with no standby"
    );
    let made = receipt(&cell, 1).unwrap();
    assert_eq!(
        (made.request.generation, made.phase.volume()),
        (named.generation, Some(named.active))
    );
    let live: Vec<ZonePart> = (0..3).map(|_| round(&mut cell).0.part).collect();
    for part in &live {
        assert_eq!((lost_hosts(part), counts(part)), (0, (0, 0)));
    }
    cell.lose(named.owner.get());
    let window = window_of(ROW);
    assert_eq!(window, 6, "the ownership guide states six statuses");
    let mut parts = Vec::new();
    while parts.iter().filter(|part| lost_hosts(part) == 1).count() < window + 3 {
        assert!(parts.len() < 40, "the owner reads lost within 40 ticks");
        let (tick, _) = round(&mut cell);
        let expected = match lost_hosts(&tick.part) {
            0 => (0, 0),
            _ => (1, 1),
        };
        assert_eq!(counts(&tick.part), expected, "tick {}", parts.len());
        if expected == (1, 1) {
            assert_eq!(row_of(&tick, 1), (ShardState::Initial, None));
        }
        parts.push(tick.part);
    }
    assert_eq!(cell.shard(1), named, "the count changes no record");
    let first = parts.iter().position(|part| lost_hosts(part) == 1).unwrap();
    assert_eq!(fired_on_parts(ROW, &live), 0);
    assert_eq!(fired_on_parts(ROW, &parts[..first + window - 1]), 0);
    assert_eq!(fired_on_parts(ROW, &parts[..first + window]), 1);
    assert_eq!(fired_on_parts(ROW, &parts), 1, "one firing for the run");
    let counted = signal_on_part(ROW, &parts[first]).as_u64().unwrap() as u32;
    let clean = signal_on_part(ROW, &live[0]).as_u64().unwrap() as u32;
    assert_eq!(
        Twin {
            fault: counted,
            clean
        },
        controls::owner_lost_unfenced()
    );
}

#[test]
fn a_new_shard_counts_once_its_first_owner_reads_lost_and_not_while_the_owner_lives_or_reads_unknown()
 {
    let mut cell = Cell::new(4, 1);
    let first = host(4);
    assert_ne!(cell.shard(1).owner, first);
    create_unstarted(&mut cell, 2, first);
    assert_eq!(cell.shard(2).attempts, 0);
    assert_eq!(cell.volume(2).shard, None);
    assert!(receipt(&cell, 2).is_none());
    for _ in 0..8 {
        let (tick, _) = round(&mut cell);
        assert_eq!(row_of(&tick, 2), (ShardState::Initial, None));
        assert_eq!(counts(&tick.part), (0, 0), "a host that has not started");
    }
    cell.silent.push(first.get());
    let unknown = verdict_at(HostEvidence::Unknown);
    let mut silent = 0;
    for _ in 0..12 {
        let (tick, _) = round(&mut cell);
        assert_eq!(lost_hosts(&tick.part), 0, "silence alone is no loss");
        assert_eq!(counts(&tick.part), (0, 0));
        silent += tick.part.hosts.verdicts[unknown];
    }
    assert!(silent > 0, "the silent owner reads unknown");
    cell.lose(first.get());
    let mut counted = 0;
    for _ in 0..6 {
        let (tick, _) = round(&mut cell);
        let expected = match lost_hosts(&tick.part) {
            0 => (0, 0),
            _ => (1, 0),
        };
        assert_eq!(counts(&tick.part), expected);
        counted += tick.part.owners_lost_unfenced;
    }
    assert!(
        counted > 0,
        "the lost owner's new shard counts, as no replacement"
    );
    assert_eq!(cell.shard(2).attempts, 0);
}

fn unfenced_behind_its_bump() -> (Cell, ShardRecord) {
    let cell = Cell::with(4, 1, false, bounds());
    let bumped = cell.shard(1);
    assert_eq!((bumped.attempts, bumped.standby), (1, None));
    assert!(cell.volume(1).records_pair_of(bumped.owner));
    (cell, bumped)
}

#[test]
fn a_lost_owner_behind_its_bump_counts_on_the_status_behind_each_attach_step_that_read_page_0_unfenced()
 {
    let (mut cell, bumped) = unfenced_behind_its_bump();
    let mut read = false;
    for _ in 0..6 {
        let (tick, outcomes) = round(&mut cell);
        assert_eq!(counts(&tick.part), (0, 0), "the owner lives");
        read |= waited_on_the_owner(&outcomes, 1);
    }
    assert!(read, "a live owner's standby waits on the same page");
    cell.lose(bumped.owner.get());
    let window = window_of(ROW);
    let (mut parts, mut waited) = (Vec::new(), false);
    while parts.iter().filter(|part| counts(part).0 == 1).count() < window + 3 {
        assert!(parts.len() < 40, "the count stands within 40 ticks");
        let (tick, outcomes) = round(&mut cell);
        let lost = lost_hosts(&tick.part) == 1;
        let expected = u32::from(lost && waited);
        assert_eq!(counts(&tick.part), (expected, 0), "tick {}", parts.len());
        if lost {
            assert_eq!(tick.part.needs[need_at(Need::Fresh)], 1);
            assert!(waited_on_the_owner(&outcomes, 1), "the step runs each tick");
        }
        waited = waited_on_the_owner(&outcomes, 1);
        parts.push(tick.part);
    }
    assert_eq!(cell.shard(1), bumped, "the count changes no record");
    let first = parts.iter().position(|part| counts(part).0 == 1).unwrap();
    assert_eq!(lost_hosts(&parts[first - 1]), 1, "one tick behind the loss");
    assert_eq!(fired_on_parts(ROW, &parts[..first + window - 1]), 0);
    assert_eq!(fired_on_parts(ROW, &parts), 1);
    fence(cell.store(), 1);
    let (behind, outcomes) = round(&mut cell);
    assert_eq!(counts(&behind.part).0, 1, "the read ahead of the fence");
    assert!(!waited_on_the_owner(&outcomes, 1));
    for _ in 0..4 {
        let (tick, _) = round(&mut cell);
        assert_eq!(lost_hosts(&tick.part), 1);
        assert_eq!(counts(&tick.part), (0, 0), "a fenced page 0");
    }
}

#[test]
fn a_loop_that_surveys_and_never_actuates_counts_nothing_for_a_lost_owner_behind_its_bump() {
    let (mut cell, bumped) = unfenced_behind_its_bump();
    cell.lose(bumped.owner.get());
    let mut fresh = 0;
    for _ in 0..20 {
        let tick = round_unactuated(&mut cell);
        assert_eq!(counts(&tick.part), (0, 0));
        let needs = tick.part.needs[need_at(Need::Fresh)];
        assert_eq!(needs, lost_hosts(&tick.part), "the shard's fresh need");
        fresh += needs;
    }
    assert!(fresh >= 6, "the shard stands in the fresh need: {fresh}");
}

#[test]
fn a_failed_read_of_page_0_counts_nothing_and_a_tick_with_no_actuation_behind_it_counts_nothing() {
    let (mut cell, bumped) = unfenced_behind_its_bump();
    cell.lose(bumped.owner.get());
    let mut counted = false;
    for _ in 0..40 {
        counted = counts(&round(&mut cell).0.part).0 == 1;
        if counted {
            break;
        }
    }
    assert!(counted, "the stretch behind the bump counts");
    let twice = round_unactuated(&mut cell);
    assert_eq!(lost_hosts(&twice.part), 1);
    assert_eq!(
        counts(&twice.part),
        (1, 0),
        "the reading of the last actuation"
    );
    let again = round_unactuated(&mut cell);
    assert_eq!(
        counts(&again.part),
        (0, 0),
        "no actuation since the last status"
    );
    let (_, outcomes) = round(&mut cell);
    assert!(waited_on_the_owner(&outcomes, 1));
    cell.faults.borrow_mut().unread = Some(Key::Page(shard(1), 0));
    let (behind, failed) = round(&mut cell);
    assert_eq!(
        counts(&behind.part),
        (1, 0),
        "the read ahead of the failure"
    );
    assert!(!waited_on_the_owner(&failed, 1), "{failed:?}");
    let (unread, _) = round(&mut cell);
    assert_eq!(lost_hosts(&unread.part), 1);
    assert_eq!(counts(&unread.part), (0, 0), "a failed read of page 0");
    cell.faults.borrow_mut().unread = None;
    round(&mut cell);
    assert_eq!(counts(&round(&mut cell).0.part), (1, 0));
}

#[test]
fn a_reading_of_an_earlier_actuation_counts_on_no_status_behind_a_later_one() {
    let (mut cell, bumped) = unfenced_behind_its_bump();
    cell.lose(bumped.owner.get());
    let mut waited = false;
    for _ in 0..40 {
        let (tick, outcomes) = round(&mut cell);
        waited = lost_hosts(&tick.part) == 1 && waited_on_the_owner(&outcomes, 1);
        if waited {
            break;
        }
    }
    assert!(
        waited,
        "an actuation read page 0 unfenced under a lost owner"
    );
    fence(cell.store(), 1);
    let (_, later) = cell.tick();
    assert!(!waited_on_the_owner(&later, 1), "{later:?}");
    let behind = round_unactuated(&mut cell);
    assert_eq!(lost_hosts(&behind.part), 1);
    assert_eq!(
        counts(&behind.part),
        (0, 0),
        "the later actuation read the fence"
    );
}
