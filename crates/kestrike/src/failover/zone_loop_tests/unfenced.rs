use crate::failover::reconcile::{ReconcileError, Reconciler};
use crate::failover::records::{CodecError, ERA, Host, ShardRecord};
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
use crate::storage::store::{Client, Key, StoreError};
use crate::storage::store_tests::{plant_page, record};

use super::actuate::{Cell, fence, reconciler_client, shard};
use super::config::bounds;
use super::directory::{instance, listing};
use super::observe::{S, in_use, volume};
use super::replace::{FLIP_TICKS, flipped, lost_zone, receipt};
use super::slot_host::part_tick;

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

pub(super) fn surveyed(cell: &mut Cell) -> Tick {
    crate::failover::zone_loop::plan::FRESH_FIRST.set(cell.withholds);
    part_tick(cell)
}

pub(super) fn round(cell: &mut Cell) -> (Tick, Vec<Outcome>) {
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

pub(super) fn row_of(tick: &Tick, number: u32) -> (ShardState, Option<Blocker>) {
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

pub(super) fn create_unstarted(cell: &mut Cell, number: u32, owner: Host) {
    let store = cell.store().clone();
    let client = Client::open(AsProvisioner(store.clone()), MemLog::default()).unwrap();
    let created = ShardRecord {
        shard: shard(number),
        active: volume(number),
        owner,
        spare: None,
        ..record()
    };
    Reconciler::new(client)
        .create_shard_witnessed(created)
        .unwrap();
    let mut reconciler = Reconciler::new(reconciler_client(&store));
    reconciler
        .provision(
            shard(number),
            volume(number),
            layout(),
            crate::failover::records::Reach::Shared,
        )
        .unwrap();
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
    assert_eq!(cell.volume(2).shard, Some(shard(2)));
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

#[test]
fn each_part_that_counts_a_lost_owner_counts_a_lost_host_and_seals() {
    use crate::failover::zone_loop::directory::DirectoryState;
    let terminated: fn(&mut Cell, Host) = |cell, host| cell.lose(host.get());
    let retired: fn(&mut Cell, Host) = |cell, host| cell.list(host, DirectoryState::Retired);
    let absent: fn(&mut Cell, Host) = |cell, host| {
        let gone = instance(host.get());
        let listed = &mut cell.fixture.world.instances;
        listed.retain(|listed| listed.instance != gone);
        cell.silent.push(host.get());
    };
    let ways = [
        ("an ended instance", terminated),
        ("a retired host", retired),
        ("an instance the listing omits", absent),
    ];
    let window = window_of(ROW);
    for (way, lose) in ways {
        let mut cell = Cell::new(4, 1);
        let first = host(4);
        create_unstarted(&mut cell, 2, first);
        lose(&mut cell, first);
        let mut counted = Vec::new();
        for _ in 0..80 {
            let (tick, _) = round(&mut cell);
            match counts(&tick.part).0 {
                0 => counted.clear(),
                _ => {
                    assert!(lost_hosts(&tick.part) >= 1, "{way}: a lost verdict");
                    counted.push(tick.part);
                }
            }
            if counted.len() == window {
                break;
            }
        }
        assert_eq!(counted.len(), window, "{way}: the owner reads lost");
        assert_eq!(fired_on_parts(ROW, &counted), 1, "{way}: each part seals");
    }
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
        let (flags, complete) = (tick.part.flags, tick.survey.status().complete);
        assert!(complete.volumes && complete.store, "the survey's reads");
        assert!(flags.volumes && flags.store, "the survey's own flags");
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
    assert!(
        unread.survey.status().complete.store,
        "the survey's own reads"
    );
    assert!(!unread.part.flags.store, "the read the count lacks");
    cell.faults.borrow_mut().unread = None;
    let (behind, _) = round(&mut cell);
    assert_eq!(
        (counts(&behind.part), behind.part.flags.store),
        ((0, 0), false)
    );
    let (read, _) = round(&mut cell);
    assert_eq!((counts(&read.part), read.part.flags.store), ((1, 0), true));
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

#[test]
fn the_count_takes_the_target_the_attach_step_read_and_not_the_one_its_survey_planned() {
    use crate::failover::zone_loop::directory::DirectoryState;
    let (mut cell, bumped) = unfenced_behind_its_bump();
    let records =
        |step: &Step| matches!(step, Step::RecordAttach { shard, .. } if shard.get() == 1);
    let mut planned = None;
    for _ in 0..20 {
        let tick = surveyed(&mut cell);
        if tick.survey.plan().steps.iter().any(records) {
            planned = Some(tick);
            break;
        }
        cell.actuate(&tick.survey);
        cell.after_actuate();
    }
    let planned = planned.expect("a survey plans the attach record of shard 1");
    let mut owner = super::actuate::owner(cell.store());
    let read = owner.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
    owner.bump(&read).unwrap();
    let again = cell.shard(1);
    assert_eq!(
        (again.generation, again.owner, again.attempts),
        (bumped.generation, bumped.owner, 2)
    );
    let outcomes = cell.actuate(&planned.survey);
    assert!(waited_on_the_owner(&outcomes, 1), "{outcomes:?}");
    cell.after_actuate();
    cell.list(bumped.owner, DirectoryState::Retired);
    let behind = round_unactuated(&mut cell);
    assert_eq!(lost_hosts(&behind.part), 1, "a retired host reads lost");
    assert_eq!(
        counts(&behind.part),
        (1, 0),
        "the reading at the record's own attempt"
    );
    assert_eq!(counts(&round_unactuated(&mut cell).part), (0, 0));
}

#[test]
fn a_listing_gap_under_a_standing_loss_ends_no_firing_inside_the_row_s_count_of_clear_statuses() {
    use crate::failover::report::alarm_tests::{catalog, row};
    use crate::failover::zone_loop::evidence::InstanceState;
    let mut cell = Cell::new(4, 1);
    let first = host(4);
    create_unstarted(&mut cell, 2, first);
    let mut listed = cell.fixture.world.instances.iter_mut();
    let stopped = listed.find(|listed| listed.instance == instance(first.get()));
    stopped.unwrap().state = InstanceState::Stopped;
    cell.silent.push(first.get());
    let window = window_of(ROW);
    let again = row(&catalog(), ROW)["again"]["reports"].as_u64().unwrap() as usize;
    let complete = |part: &ZonePart| {
        let flags = part.flags;
        flags.store && flags.reports && flags.instances
    };
    let counted = |parts: &[ZonePart]| {
        let run = parts.iter().rev().take_while(|part| counts(part).0 == 1);
        run.count()
    };
    let mut parts = Vec::new();
    while counted(&parts) < window + 2 {
        assert!(parts.len() < 80, "the stopped dwell passes within 80 ticks");
        parts.push(round(&mut cell).0.part);
    }
    assert_eq!(fired_on_parts(ROW, &parts), 1);
    cell.fixture.world.faults.instances = true;
    let failed = round(&mut cell).0.part;
    assert_eq!((failed.flags.instances, counts(&failed)), (false, (0, 0)));
    parts.push(failed);
    cell.fixture.world.faults.instances = false;
    let mut clear = 0;
    while counted(&parts) < window + 2 {
        assert!(parts.len() < 200, "the dwell passes again within 200 ticks");
        let part = round(&mut cell).0.part;
        if counts(&part).0 == 0 {
            assert!(complete(&part), "a zero on a complete status");
            assert_eq!(lost_hosts(&part), 0, "the dwell starts again");
            clear += 1;
        }
        parts.push(part);
    }
    assert!(
        clear >= window && clear < again,
        "{clear} clear statuses, enough to end a run and fewer than the row's {again}"
    );
    assert_eq!(fired_on_parts(ROW, &parts), 1, "one firing across the gap");
}

#[test]
fn a_whole_listing_behind_an_actuation_that_listed_none_reads_the_volume_flag_false_and_ends_no_run()
 {
    use crate::failover::attachments::Unlisted;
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
    let mut parts = Vec::new();
    for at in 0..2 * window_of(ROW) {
        let unread = at % 2 == 0;
        cell.fixture.world.faults.volumes = unread;
        let (tick, outcomes) = round(&mut cell);
        let listed = tick.survey.status().complete.volumes;
        assert_eq!(listed, !unread, "tick {at}: the survey's own listing");
        assert_eq!(waited_on_the_owner(&outcomes, 1), !unread, "tick {at}");
        assert_eq!(lost_hosts(&tick.part), 1, "tick {at}");
        let expected = (u32::from(unread), 0);
        assert_eq!(
            counts(&tick.part),
            expected,
            "tick {at}: the actuation behind it"
        );
        assert!(!tick.part.flags.volumes, "tick {at}: {listed}");
        parts.push(tick.part);
    }
    assert_eq!(fired_on_parts(ROW, &parts), 1, "six counts in one run");
    cell.fixture.world.faults.volumes = false;
    let mut tick = surveyed(&mut cell);
    assert_eq!(
        (counts(&tick.part), tick.part.flags.volumes),
        ((1, 0), true)
    );
    tick.survey
        .edit()
        .observation
        .zone
        .as_mut()
        .unwrap()
        .volumes = Err(Unlisted);
    let outcomes = cell.actuate(&tick.survey);
    cell.after_actuate();
    let waited = outcomes.iter().find_map(|outcome| {
        let recorded = matches!(outcome.step, Step::RecordAttach { shard, .. } if shard.get() == 1);
        recorded.then_some(outcome.verdict)
    });
    assert_eq!(waited, Some(Verdict::Wait(Reason::Unlisted)));
    let (behind, _) = round(&mut cell);
    assert!(behind.survey.status().complete.volumes);
    assert_eq!(
        (counts(&behind.part), behind.part.flags.volumes),
        ((0, 0), false)
    );
    let (whole, _) = round(&mut cell);
    assert_eq!(
        (counts(&whole.part), whole.part.flags.volumes),
        ((1, 0), true)
    );
}

pub(super) fn stamp(cell: &Cell, fence: u64) {
    use crate::failover::records::CoveragePage;
    let page = CoveragePage {
        fence,
        ..CoveragePage::default()
    };
    plant_page(cell.store(), Key::Page(shard(1), 0), &page);
}

#[test]
fn a_page_0_stamp_that_no_session_writes_alarms_or_keeps_the_attach_waiting_and_counts_nothing() {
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
    let generation = bumped.generation.get();
    let page = Key::Page(shard(1), 0);
    // A stamp at an epoch that no attempt activates does not decode: the step alarms on the codec's error, and the
    // status behind it counts nothing and names its store reads incomplete.
    let undecoded = ReconcileError::Store(StoreError::Codec(CodecError::Field));
    let alarm = Verdict::Alarm(Reason::Step(undecoded));
    for fence in [((generation - 1) << 32) | 3, (generation << 32) | 3] {
        stamp(&cell, fence);
        let before = cell.store().0.borrow().requests(&page);
        let (_, outcomes) = round(&mut cell);
        let reads = cell.store().0.borrow().requests(&page) - before;
        let alarmed = |outcome: &Outcome| {
            matches!(outcome.step, Step::RecordAttach { .. }) && outcome.verdict == alarm
        };
        assert!(outcomes.iter().any(alarmed), "{fence:#x}: {outcomes:?}");
        let part = round(&mut cell).0.part;
        let fresh = part.needs[need_at(Need::Fresh)];
        let read = (reads, counts(&part), fresh, part.flags.store);
        assert_eq!(read, (1, (0, 0), 1, false), "{fence:#x}");
    }
    for (fence, why) in [
        (
            (generation << 32) | 4,
            "a fence of the generation at an attempt above the record's",
        ),
        (
            ((generation + 1) << 32) | 2,
            "a fence of a later generation",
        ),
        ((generation + 2) << 32, "a seal two generations on"),
    ] {
        stamp(&cell, fence);
        let before = cell.store().0.borrow().requests(&page);
        let (_, outcomes) = round(&mut cell);
        assert!(waited_on_the_owner(&outcomes, 1), "{why}: {outcomes:?}");
        assert_eq!(
            cell.store().0.borrow().requests(&page) - before,
            1,
            "{why}: the step reads page 0 once and makes no attach record's read of it"
        );
        let (behind, _) = round(&mut cell);
        assert_eq!(lost_hosts(&behind.part), 1, "{why}");
        assert_eq!(counts(&behind.part), (0, 0), "{why}");
        assert_eq!(behind.part.needs[need_at(Need::Fresh)], 1, "{why}");
    }
    assert_eq!(cell.shard(1), bumped);
}
