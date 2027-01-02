//! The gate grades both sides of each pair for which the restarted host is standby, and halts on an unplanned
//! withdrawal of such a pair's owner. Each case runs the production gate over the fixture's reports.

use super::*;
use crate::failover::report::Hold;
use crate::failover::rollout::grade::{Pairs, pairs};

const TICK_US: u64 = 20;

fn withdrawn(world: &mut World, at: u32) {
    world.entry(at).withdrawal = Some(Withdrawal::Conflict);
    world.entry(at).serving = Some(Serving::Withdrawn);
}

/// Host 1 has completed both restarts on the target build; shard 5's restart awaits grading. Shard 3 names host 1
/// standby, and its owner, host 3, reports the earlier build.
fn behind_host_1() -> (Gate, World) {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(TICK_US);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    world.later(TICK_US);
    world.complete(&second.admitted[0]);
    assert_eq!(world.records[&shard(3)].standby, Some(host(1)));
    assert_eq!(world.hosts[&host(3)].digest, Some(OLD));
    (gate, world)
}

#[test]
fn a_wave_admits_no_restart_beside_an_unplanned_withdrawal_of_the_owner_its_restarted_host_stands_by_for()
 {
    let (mut gate, mut world) = behind_host_1();
    let (mut own_gate, mut own_world) = (gate.clone(), world.clone());
    withdrawn(&mut own_world, 1);
    let own = tick(&mut own_gate, &mut own_world, Vec::new());
    assert_eq!(
        (own.state, own.reason, own.admitted.len()),
        (State::Halted, Some(Reason::Withdrawal), 0),
        "the restarted host's own shard"
    );

    withdrawn(&mut world, 3);
    assert_eq!(
        pairs(host(1), &|_| false, &world.observation()),
        Pairs::Withdrawn(shard(3))
    );
    let beside = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (beside.state, beside.reason, admitted_pairs(&beside)),
        (State::Halted, Some(Reason::Withdrawal), vec![]),
        "shard 3, which no host serves"
    );
}

#[test]
fn an_unplanned_withdrawal_behind_the_release_of_the_restart_halts_the_wave() {
    let (mut gate, mut world) = behind_host_1();
    let third = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&third), [(2, 2)]);
    assert_eq!(gate.unreleased().count(), 1);
    world.later(TICK_US);
    withdrawn(&mut world, 3);
    let beside = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (beside.state, beside.reason, admitted_pairs(&beside)),
        (State::Halted, Some(Reason::Withdrawal), vec![])
    );
}

#[test]
fn control_the_pairs_unread_admit_the_next_host_beside_the_withdrawn_owner() {
    let (mut gate, mut world) = behind_host_1();
    withdrawn(&mut world, 3);
    let beside = with_plant(Plant::PairsUnread, || {
        tick(&mut gate, &mut world, Vec::new())
    });
    assert!(changed());
    assert_eq!(
        (beside.state, admitted_pairs(&beside)),
        (State::Admitting, vec![(2, 2)])
    );
}

type Read = (State, Option<Reason>);
type Shape = (&'static str, fn(&mut World), Read);

const SHAPES: [Shape; 6] = [
    (
        "host 1 seals no standby entry of shard 3",
        |world| world.unlisted.push(shard(3)),
        (State::Verifying, None),
    ),
    (
        "host 3's entry reads an unplanned withdrawal and no service",
        |world| withdrawn(world, 3),
        (State::Halted, Some(Reason::Withdrawal)),
    ),
    (
        "host 3 seals no entry of the shard",
        |world| world.unreported.push(shard(3)),
        (State::Held, Some(Reason::OwnerNotServing)),
    ),
    (
        "host 3's entry reads a held, refused restart",
        |world| {
            world.entry(3).hold = Some(Hold::Held);
            world.entry(3).recovery.outcome = Some(RecoveryOutcome::Refused);
            world.entry(3).serving = None;
        },
        (State::Held, Some(Reason::OwnerNotServing)),
    ),
    (
        "the shard's row reads a retirement request beside that withdrawal",
        |world| {
            withdrawn(world, 3);
            (world.states).insert(shard(3), (ShardState::RetirementRequested, None));
        },
        (State::Halted, Some(Reason::Withdrawal)),
    ),
    (
        "host 3's report is stale",
        |world| world.hosts.get_mut(&host(3)).unwrap().fresh = false,
        (State::Held, Some(Reason::Stale)),
    ),
];

fn shaped(shape: fn(&mut World)) -> (Vec<(u64, u32)>, Read) {
    let (mut gate, mut world) = behind_host_1();
    shape(&mut world);
    let mut admitted = Vec::new();
    let mut last = (State::Idle, None);
    for _ in 0..6 {
        let outcome = tick(&mut gate, &mut world, Vec::new());
        admitted.extend(admitted_pairs(&outcome));
        last = (outcome.state, outcome.reason);
        world.later(TICK_US);
        for action in &outcome.admitted {
            world.complete(action);
        }
    }
    (admitted, last)
}

#[test]
fn no_shape_of_a_pair_admits_a_second_host() {
    for (name, shape, read) in SHAPES {
        let (admitted, last) = shaped(shape);
        assert_eq!(admitted, [], "{name}");
        assert_eq!(last.0, read.0, "{name}");
        if read.1.is_some() {
            assert_eq!(last.1, read.1, "{name}");
        }
    }
}

#[test]
fn control_the_pairs_unread_admit_a_second_host_beside_five_of_the_six_shapes() {
    let passed: Vec<&str> = (SHAPES.iter())
        .filter(|(_, shape, _)| {
            let (admitted, _) = with_plant(Plant::PairsUnread, || shaped(*shape));
            admitted.iter().any(|&(number, _)| number == 2)
        })
        .map(|(name, ..)| *name)
        .collect();
    let held: Vec<&str> = (SHAPES.iter().map(|(name, ..)| *name))
        .filter(|name| !passed.contains(name))
        .collect();
    assert_eq!(held, ["host 3's report is stale"]);
}

#[test]
fn a_planned_exit_of_the_pair_s_owner_holds_the_wave_halts_nothing_and_the_restart_is_released_once_it_serves_again()
 {
    let (mut gate, mut world) = behind_host_1();
    world.entry(3).withdrawal = Some(Withdrawal::Planned);
    world.entry(3).serving = Some(Serving::Withdrawn);
    let first = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (first.state, admitted_pairs(&first)),
        (State::Verifying, vec![]),
        "the tick that first reads the owner out leaves the restart beside it unreleased"
    );
    world.later(TICK_US);
    let during = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (during.state, during.reason, admitted_pairs(&during)),
        (State::Held, Some(Reason::OwnerNotServing), vec![]),
        "a person reads `Held` with `owner-not-serving` while shard 3's owner is out by plan"
    );
    assert_eq!(gate.halt(), None);
    world.later(TICK_US);
    let record = world.records.get_mut(&shard(3)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(3), serving_entry(&record));
    let after = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (after.state, admitted_pairs(&after)),
        (State::Admitting, vec![(2, 2)]),
        "the tick that reads the owner serving at its next tenure admits the next host with no command"
    );
}

/// Rejects the state of the pair's shard in the place of its volume's listing: an impaired volume hides an
/// attachment that is gone, and a shard can enroll another host beside a standby that waits.
#[test]
fn the_listing_of_a_pair_s_volume_releases_the_restart_whatever_state_its_shard_reads() {
    let impaired = (ShardState::VolumeImpaired, Some(Blocker::VolumeImpaired));
    let protected = (ShardState::Protected, None);
    for (state, blocker) in [protected, impaired, (enrolling(4), None)] {
        for gone in [true, false] {
            let (mut gate, mut world) = behind_host_1();
            let record = world.records[&shard(3)];
            let active = volume(SIXTH);
            world.put(ShardRecord { active, ..record });
            world.states.insert(shard(3), (state, blocker));
            if gone {
                world.relist = owner_alone;
            }
            tick(&mut gate, &mut world, Vec::new());
            let held = (gate.unreleased()).any(|action| action.shard.0 == shard(5));
            assert_eq!(held, gone, "{state:?}");
        }
    }
}

/// A store read of another kind that fails leaves every pair known, also beside a listed shard that never started.
#[test]
fn a_tick_that_read_every_listed_record_releases_the_restart_beside_another_failed_read() {
    let (mut gate, mut world) = behind_host_1();
    world.inputs.store = false;
    let initial = sixth(4, 1);
    let number = initial.shard;
    world.put(initial);
    world.states.insert(number, (ShardState::Initial, None));
    world.unread.push(number);
    world.unreported.push(number);
    world.unlisted.push(number);
    tick(&mut gate, &mut world, Vec::new());
    assert!((gate.unreleased()).all(|action| action.shard.0 != shard(5)));
}

/// A reading that passes over a shard whose record the tick did not read releases the restart for good on the one
/// tick on which nobody can tell whether the shard's standby waits.
#[test]
fn a_tick_that_did_not_read_the_pair_s_record_releases_no_restart() {
    let (mut gate, mut world) = behind_host_1();
    let (unread, read) = (vec![shard(3)], Vec::new());
    for (missed, released) in [(unread, false), (read, true)] {
        world.inputs.store = missed.is_empty();
        world.unread = missed;
        tick(&mut gate, &mut world, Vec::new());
        let held = (gate.unreleased()).any(|action| action.shard.0 == shard(5));
        assert_eq!(!held, released, "unread {:?}", world.unread);
        world.later(TICK_US);
    }
}

#[test]
fn a_standby_entry_that_returns_inside_the_progress_bound_releases_the_restart_and_one_past_it_halts()
 {
    let (mut gate, mut world) = behind_host_1();
    world.unlisted.push(shard(3));
    for _ in 0..3 {
        let waiting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (waiting.state, admitted_pairs(&waiting)),
            (State::Verifying, vec![])
        );
        world.later(TICK_US);
    }
    let (mut late_gate, mut late_world) = (gate.clone(), world.clone());
    world.unlisted.clear();
    let returned = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (returned.state, admitted_pairs(&returned)),
        (State::Admitting, vec![(2, 2)])
    );
    late_world.later(bounds().progress_us());
    let late = tick(&mut late_gate, &mut late_world, Vec::new());
    assert_eq!(
        (late.state, late.reason, admitted_pairs(&late)),
        (State::Halted, Some(Reason::ProgressUnverified), vec![])
    );
}

#[test]
fn a_retirement_that_the_pair_s_owner_requested_holds_the_wave_until_its_owner_serves_and_halts_nothing()
 {
    let (mut gate, mut world) = behind_host_1();
    let entry = world.entry(3);
    entry.withdrawal = Some(Withdrawal::Report);
    entry.serving = Some(Serving::Withdrawn);
    entry.flip = true;
    let row = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    world.states.insert(shard(3), row);
    assert_eq!(
        pairs(host(1), &|_| false, &world.observation()),
        Pairs::Whole
    );
    let first = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (first.state, admitted_pairs(&first)),
        (State::Admitting, vec![(2, 2)])
    );
    world.later(TICK_US);
    world.complete(&first.admitted[0]);
    let (mut unheld_gate, mut unheld_world) = (gate.clone(), world.clone());
    let unheld = with_plant(Plant::PairHoldUnread, || {
        tick(&mut unheld_gate, &mut unheld_world, Vec::new())
    });
    assert!(changed());
    assert_eq!(
        (unheld.state, admitted_pairs(&unheld)),
        (State::Done, vec![])
    );
    let beside = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (beside.state, beside.reason, admitted_pairs(&beside)),
        (State::Held, Some(Reason::OwnerNotServing), vec![]),
        "a person reads `Held` with `owner-not-serving` beside the row's `RetirementRequested`"
    );
    assert_eq!((gate.unreleased().count(), gate.halt()), (0, None));
    world.later(TICK_US);
    let record = world.records.get_mut(&shard(3)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(3), serving_entry(&record));
    let after = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (after.state, admitted_pairs(&after)),
        (State::Done, vec![]),
        "the tick that reads an owner serving at the record's tenure goes on with no command"
    );
}

/// Color A contains the first `hosts / 2` hosts; color B contains the rest. Host `n` owns shard `n`. Its standby
/// is `hosts / 2` positions ahead, wrapping at the end of the zone.
pub(super) fn zone(hosts: u64) -> World {
    let mut world = World::new();
    let template = world.hosts[&host(1)].clone();
    world.hosts.clear();
    world.records.clear();
    world.entries.clear();
    world.states.clear();
    for number in 1..=hosts {
        let color = if number <= hosts / 2 { A } else { B };
        let hosted = Hosted {
            placement: placed(number as u32, color),
            ..template.clone()
        };
        world.hosts.insert(host(number), hosted);
    }
    for number in 1..=hosts {
        let standby = (number - 1 + hosts / 2) % hosts + 1;
        world.put(shard_record(number as u32, number, Some(standby)));
    }
    world
}

#[derive(Debug, Clone, Copy)]
struct Fault {
    from: usize,
    each: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Rolled {
    admitted: usize,
    out_of_service: usize,
    done: Vec<Color>,
    last: Read,
    ticks: usize,
}

fn rolled(world: &mut World, window_us: u64, fault: Option<Fault>) -> Rolled {
    let bounds = Bounds::new(1, 1, window_us, 4_000, 1_000, 100, 0, u64::MAX).unwrap();
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], None, 0).unwrap();
    let mut commands = vec![start(A, release(1, NEW))];
    let mut landing: Vec<Action> = Vec::new();
    let mut leaving: Vec<Shard> = Vec::new();
    let mut out = BTreeSet::new();
    let (mut landed, mut held) = (0, 0);
    let mut rolled = Rolled {
        admitted: 0,
        out_of_service: 0,
        done: Vec::new(),
        last: (State::Idle, None),
        ticks: 0,
    };
    while rolled.ticks < 12 * world.hosts.len() + 400 {
        rolled.ticks += 1;
        world.later(TICK_US);
        for at in std::mem::take(&mut leaving) {
            let entry = world.entries.get_mut(&at).unwrap();
            entry.withdrawal = Some(Withdrawal::Conflict);
            entry.serving = Some(Serving::Withdrawn);
            out.insert(at);
        }
        for action in std::mem::take(&mut landing) {
            world.complete(&action);
            landed += 1;
            let faulted = fault
                .is_some_and(|fault| landed == fault.from || (fault.each && landed > fault.from));
            let pair = (world.records.values()).find(|record| record.standby == Some(action.host));
            leaving.extend(pair.filter(|_| faulted).map(|record| record.shard));
        }
        let outcome = tick(&mut gate, world, std::mem::take(&mut commands));
        rolled.admitted += outcome.admitted.len();
        landing.extend(outcome.admitted.iter().copied());
        rolled.last = (outcome.state, outcome.reason);
        held = match outcome.state {
            State::Held => held + 1,
            _ => 0,
        };
        match outcome.state {
            State::Halted => break,
            State::Held if held >= 60 => break,
            State::Done if rolled.done.is_empty() => {
                rolled.done.push(A);
                commands.push(start(B, release(1, NEW)));
            }
            State::Done => {
                rolled.done.push(B);
                break;
            }
            _ => {}
        }
    }
    rolled.out_of_service = out.len();
    rolled
}

const HALTED: Read = (State::Halted, Some(Reason::Withdrawal));
const OWNERLESS: Read = (State::Held, Some(Reason::OwnerNotServing));
const EACH: Fault = Fault {
    from: 1,
    each: true,
};
const WINDOW_OF_THREE_TICKS_US: u64 = 3 * TICK_US;
const WINDOW_INSIDE_ONE_TICK_US: u64 = 10;

fn counts(rolled: &Rolled) -> (usize, usize, &[Color], Read) {
    (
        rolled.admitted,
        rolled.out_of_service,
        &rolled.done,
        rolled.last,
    )
}

#[test]
fn a_build_whose_restarted_hosts_each_take_their_pair_s_owner_out_of_service_stops_at_its_canary() {
    for hosts in [8, 96] {
        let read = rolled(&mut zone(hosts), WINDOW_OF_THREE_TICKS_US, Some(EACH));
        assert_eq!(counts(&read), (1, 1, &[][..], HALTED), "{hosts} hosts");
    }
}

#[test]
fn control_the_pairs_unread_carry_that_build_over_the_whole_first_color() {
    for hosts in [8, 96] {
        let read = with_plant(Plant::PairsUnread, || {
            rolled(&mut zone(hosts), WINDOW_OF_THREE_TICKS_US, Some(EACH))
        });
        assert!(changed(), "{hosts} hosts");
        let half = hosts as usize / 2;
        assert_eq!(
            counts(&read),
            (half, half, &[A][..], OWNERLESS),
            "{hosts} hosts"
        );
    }
}

#[test]
fn one_unplanned_withdrawal_of_an_owner_of_the_earlier_build_behind_the_canary_s_release_halts_the_wave()
 {
    let once = Fault {
        from: 1,
        each: false,
    };
    let read = rolled(&mut zone(96), WINDOW_INSIDE_ONE_TICK_US, Some(once));
    assert_eq!(counts(&read), (2, 1, &[][..], HALTED));
    let unread = with_plant(Plant::PairsUnread, || {
        rolled(&mut zone(96), WINDOW_INSIDE_ONE_TICK_US, Some(once))
    });
    assert!(changed());
    assert_eq!(counts(&unread), (95, 1, &[A][..], OWNERLESS));
}

#[test]
fn the_same_withdrawal_of_an_owner_on_the_target_halts_the_wave_with_the_pairs_read_and_unread() {
    let once = Fault {
        from: 49,
        each: false,
    };
    let read = rolled(&mut zone(96), WINDOW_INSIDE_ONE_TICK_US, Some(once));
    assert_eq!(counts(&read), (50, 1, &[A][..], HALTED));
    let unread = with_plant(Plant::PairsUnread, || {
        rolled(&mut zone(96), WINDOW_INSIDE_ONE_TICK_US, Some(once))
    });
    assert_eq!(unread, read);
}

type Healthy = (&'static str, fn() -> World, usize);

#[test]
fn a_healthy_zone_of_4_24_and_96_hosts_rolls_in_the_ticks_it_takes_with_the_pairs_unread() {
    let zones: [Healthy; 3] = [
        ("4 hosts", World::new, 5),
        ("24 hosts", || zone(24), 24),
        ("96 hosts", || zone(96), 96),
    ];
    for (name, world, restarts) in zones {
        let read = rolled(&mut world(), WINDOW_INSIDE_ONE_TICK_US, None);
        let done = (State::Done, None);
        assert_eq!(counts(&read), (restarts, 0, &[A, B][..], done), "{name}");
        assert_eq!(read.ticks, restarts + 2, "{name}");
        let unread = with_plant(Plant::PairsUnread, || {
            rolled(&mut world(), WINDOW_INSIDE_ONE_TICK_US, None)
        });
        assert!(!changed(), "{name}");
        assert_eq!(unread, read, "{name}");
    }
}
