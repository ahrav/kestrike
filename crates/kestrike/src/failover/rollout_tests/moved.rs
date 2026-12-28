//! The gate reads a planned exit as ended once another owner holds its shard at a later tenure.

use super::baseline::TAKEOVER;
use super::host_move::ownerless;
use super::rules::{gate_with, handoff, logged_transfer};
use super::*;
use crate::failover::records::ATTEMPTS_MAX;
use crate::failover::report::Restart;
use crate::net::ownership::ShardGeneration;

/// The fixture models a planned handoff of shard `at` from `from` to the owner already named in the record.
/// `standby` is that owner's standby.
/// The record stands two attempts above the tenure that `from` held.
/// Host `from` reports the planned exit at the tenure it held.
fn handed(world: &mut World, at: u32, from: u64, standby: u64, status: ExitStatus) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    let held = serving_entry(record);
    record.attempts += 2;
    record.standby = Some(host(standby));
    let record = *record;
    world.entries.insert(shard(at), serving_entry(&record));
    let left = VolumeEntry {
        serving: Some(Serving::Withdrawn),
        withdrawal: Some(Withdrawal::Planned),
        exit: exit(operation(9), status),
        ..held
    };
    world.departed.push((host(from), left));
}

/// The entry that [`handed`] left on its former owner.
fn left(world: &mut World) -> &mut VolumeEntry {
    &mut world.departed.last_mut().unwrap().1
}

/// Host 1 owns shard 5, so its handoff tests whether the former owner can act again.
fn read(world: &mut World) -> (bool, usize, Decision, Option<Detail>) {
    let mut gate = gate_with(2, 2);
    let flight = gate.flight(&world.observation());
    let command = handoff(world, 5, 7);
    let answered = tick(&mut gate, world, vec![command]);
    let flying = flight.hosts.contains(&host(1));
    (
        flying,
        flight.transfers,
        answered.decisions[0],
        answered.details[0],
    )
}

/// `handed` models host 1 as shard 3's former owner, with host 2 as the new standby.
/// Each case leaves the record above the tenure of host 1's entry.
/// The later tenure frees host 1 to hand off shard 5.
#[test]
fn a_planned_exit_whose_shard_another_owner_holds_at_a_later_tenure_charges_its_host_nothing() {
    type Later = fn(&mut ShardRecord);
    let laters: [(&str, Later); 3] = [
        ("the transfer's write", |record| record.attempts -= 1),
        ("the target's own bump", |_| {}),
        ("a later generation", |record| {
            record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
            record.attempts = 0;
        }),
    ];
    for status in [ExitStatus::Withdrawn, ExitStatus::Waiting] {
        for (name, later) in laters {
            let mut world = World::new();
            handed(&mut world, 3, 1, 2, status);
            later(world.records.get_mut(&shard(3)).unwrap());
            let (flying, transfers, decision, detail) = read(&mut world);
            assert!(!flying && transfers == 0, "{status:?}, {name}");
            assert!(
                matches!(decision, Decision::Admitted(action) if action.host == host(1)),
                "{status:?}, {name}: {decision:?}"
            );
            assert_eq!(detail, None, "{status:?}, {name}");
        }
    }
}

/// A single unmet condition for recognizing shard 3's exit as complete keeps host 1 busy and blocks the next handoff.
#[test]
fn a_planned_exit_short_of_one_condition_stays_in_progress_on_its_host() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil); 17] = [
        ("the record names the reporting host", |world| {
            world.records.get_mut(&shard(3)).unwrap().owner = host(1);
        }),
        ("the record stands at the entry's tenure", |world| {
            world.records.get_mut(&shard(3)).unwrap().attempts -= 2;
        }),
        ("the record stands below the entry's tenure", |world| {
            world.records.get_mut(&shard(3)).unwrap().attempts -= 3;
        }),
        (
            "the record's attempt count has no activated epoch",
            |world| {
                world.records.get_mut(&shard(3)).unwrap().attempts = u32::MAX;
            },
        ),
        (
            "the record's attempt count is one past the largest",
            |world| {
                world.records.get_mut(&shard(3)).unwrap().attempts = ATTEMPTS_MAX + 1;
            },
        ),
        (
            "twice the record's attempt count passes a u32 and wraps to an epoch above the entry's",
            |world| {
                world.records.get_mut(&shard(3)).unwrap().attempts = (1 << 31) + 3;
            },
        ),
        (
            "the record has more attempts at an earlier generation",
            |world| {
                let (generation, epoch) = left(world).tenure.unwrap();
                let next = ShardGeneration::new(generation.get() + 1).unwrap();
                left(world).tenure = Some((next, epoch));
            },
        ),
        ("the tick read no record of the shard", |world| {
            world.unread.push(shard(3));
        }),
        ("the view omits the shard", |world| {
            world.omitted.push(shard(3));
        }),
        ("the entry names no tenure", |world| {
            left(world).tenure = None
        }),
        ("the entry names no withdrawal cause", |world| {
            left(world).withdrawal = None;
        }),
        ("the entry names another withdrawal cause", |world| {
            left(world).withdrawal = Some(Withdrawal::Conflict);
        }),
        ("the exit reads received", |world| {
            left(world).exit = exit(operation(9), ExitStatus::Received);
        }),
        ("the exit reads draining", |world| {
            left(world).exit = exit(operation(9), ExitStatus::Draining);
        }),
        ("the exit restarts behind a refused transfer", |world| {
            let refused = ExitStatus::Restarting(Restart::TransferRefused);
            left(world).exit = exit(operation(9), refused);
        }),
        ("the exit restarts behind an unknown transfer", |world| {
            let unknown = ExitStatus::Restarting(Restart::TransferUnknown);
            left(world).exit = exit(operation(9), unknown);
        }),
        ("the exit restarts as planned", |world| {
            left(world).exit = exit(operation(9), ExitStatus::Restarting(Restart::Planned));
        }),
    ];
    for status in [ExitStatus::Withdrawn, ExitStatus::Waiting] {
        for (name, spoil) in cases {
            let mut world = World::new();
            handed(&mut world, 3, 1, 2, status);
            spoil(&mut world);
            let reported = left(&mut world).exit.unwrap();
            let (flying, transfers, decision, detail) = read(&mut world);
            assert!(flying && transfers == 1, "{status:?}, {name}");
            assert_eq!(decision, Decision::Refused(Reason::Busy), "{name}");
            let exit = Detail::Exit {
                host: host(1),
                shard: shard(3),
                exit: reported,
                fresh: true,
            };
            assert_eq!(detail, Some(exit), "{status:?}, {name}");
        }
    }
}

#[test]
fn a_moved_exit_in_a_stale_report_charges_its_host_nothing() {
    let mut world = World::new();
    handed(&mut world, 3, 1, 2, ExitStatus::Withdrawn);
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    let (flying, transfers, decision, detail) = read(&mut world);
    assert!(!flying && transfers == 0);
    assert_eq!((decision, detail), (Decision::Refused(Reason::Stale), None));
    left(&mut world).exit = exit(operation(9), ExitStatus::Draining);
    let (flying, transfers, ..) = read(&mut world);
    assert!(flying && transfers == 1);
}

#[test]
fn a_view_without_the_record_ends_no_planned_exit_on_a_gate_that_released_the_handoff() {
    type Spoil = fn(&mut World);
    let views: [(&str, Spoil); 2] = [
        ("the tick read no record of the shard", |world| {
            world.unread.push(shard(5));
        }),
        ("the view omits the shard", |world| {
            world.omitted.push(shard(5));
        }),
    ];
    for (name, spoil) in views {
        let mut world = World::new();
        let mut gate = gate_with(2, 2);
        let command = handoff(&world, 5, 7);
        let first = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&first), [(1, 5)], "{name}");
        world.later(20);
        world.complete(&first.admitted[0]);
        world.records.get_mut(&shard(5)).unwrap().standby = Some(host(2));
        left(&mut world).exit = exit(operation(7), ExitStatus::Withdrawn);
        let released = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.unreleased().count(), 0, "{name}: {released:?}");
        let moved = gate.flight(&world.observation());
        assert_eq!((moved.hosts, moved.transfers), (vec![], 0), "{name}");
        world.later(1);
        spoil(&mut world);
        let flight = gate.flight(&world.observation());
        assert_eq!(
            (flight.hosts, flight.transfers),
            (vec![host(1)], 0),
            "{name}: the exit holds its host again, and the gate's own released row counts no transfer"
        );
    }
}

#[test]
fn a_record_that_names_another_shard_than_the_fact_that_holds_it_ends_no_planned_exit() {
    let mut world = World::new();
    handed(&mut world, 3, 1, 2, ExitStatus::Withdrawn);
    let foreign = ShardRecord {
        shard: shard(4),
        ..world.records[&shard(3)]
    };
    let gate = gate_with(2, 2);
    let mut observation = world.observation();
    let own = gate.flight(&observation);
    assert_eq!((own.hosts.contains(&host(1)), own.transfers), (false, 0));
    let fact = (observation.shards.iter_mut()).find(|fact| fact.shard == shard(3));
    fact.unwrap().record = Some(&foreign);
    let flight = gate.flight(&observation);
    assert_eq!(
        (flight.hosts.contains(&host(1)), flight.transfers),
        (true, 1)
    );
}

#[test]
fn a_live_exit_or_roll_reported_behind_a_moved_exit_holds_its_host() {
    let mut world = World::new();
    handed(&mut world, 3, 1, 2, ExitStatus::Withdrawn);
    handed(&mut world, 4, 1, 2, ExitStatus::Draining);
    let live = Detail::Exit {
        host: host(1),
        shard: shard(4),
        exit: left(&mut world).exit.unwrap(),
        fresh: true,
    };
    let busy = Decision::Refused(Reason::Busy);
    assert_eq!(read(&mut world), (true, 1, busy, Some(live)));
    let entry = left(&mut world);
    (entry.exit, entry.roll_active) = (None, Some(true));
    let roll = Detail::Roll {
        host: host(1),
        shard: shard(4),
        fresh: true,
    };
    assert_eq!(read(&mut world), (true, 0, busy, Some(roll)));
}

#[test]
fn a_wave_behind_a_released_handoff_restarts_the_former_owner_s_host() {
    for status in [ExitStatus::Withdrawn, ExitStatus::Waiting] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 5, 7);
        let first = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&first), [(1, 5)]);
        world.later(20);
        world.complete(&first.admitted[0]);
        world.records.get_mut(&shard(5)).unwrap().standby = Some(host(2));
        left(&mut world).exit = exit(operation(7), status);
        let released = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.unreleased().count(), 0, "{status:?}: {released:?}");
        world.later(20);
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(started.decisions, [Decision::Accepted], "{status:?}");
        assert_eq!(admitted_pairs(&started), [(1, 1)], "{status:?}");
    }
}

#[test]
fn the_caps_count_a_former_owner_behind_its_moved_exit_as_an_idle_host() {
    for (hosts, refusal) in [(1, Reason::HostCap), (2, Reason::HandoffCap)] {
        let mut world = World::new();
        handed(&mut world, 3, 1, 2, ExitStatus::Withdrawn);
        let mut gate = gate_with(hosts, 1);
        let command = handoff(&world, 2, 7);
        let first = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&first), [(2, 2)], "{refusal:?}");
        world.later(1);
        let command = handoff(&world, 1, 8);
        let second = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(second.decisions, [Decision::Refused(refusal)]);
    }
}

#[test]
fn the_owner_and_standby_exclusion_reads_a_former_owner_out_of_flight() {
    let mut world = World::new();
    handed(&mut world, 3, 1, 2, ExitStatus::Waiting);
    let guarded = &world.records[&shard(1)];
    assert_eq!((guarded.owner, guarded.standby), (host(1), Some(host(3))));
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 3, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(3, 3)]);
    world.later(1);
    let command = handoff(&world, 5, 8);
    let second = tick(&mut gate, &mut world, vec![command]);
    let apart = Decision::Refused(Reason::StandbyInFlight);
    assert_eq!(second.decisions, [apart]);
}

#[test]
fn each_other_fact_that_holds_a_host_refuses_its_handoff_behind_a_moved_exit() {
    type Spoil = fn(&mut World);
    let roll = |at: u32| Detail::Roll {
        host: host(1),
        shard: shard(at),
        fresh: true,
    };
    let draining = Exit {
        operation: operation(8),
        status: ExitStatus::Draining,
    };
    let second = Detail::Exit {
        host: host(1),
        shard: shard(1),
        exit: draining,
        fresh: true,
    };
    let busy = Reason::Busy;
    let cases: [(&str, Spoil, Reason, Option<Detail>); 5] = [
        (
            "an active roll on the moved entry",
            |world| left(world).roll_active = Some(true),
            busy,
            Some(roll(3)),
        ),
        (
            "an active roll on another entry",
            |world| world.entry(1).roll_active = Some(true),
            busy,
            Some(roll(1)),
        ),
        (
            "a second exit in progress",
            |world| world.entry(1).exit = exit(operation(8), ExitStatus::Draining),
            busy,
            Some(second),
        ),
        (
            "a volume of a shard the view omits",
            |world| {
                world.put(sixth(1, 3));
                world.omitted.push(shard(6));
            },
            Reason::Inventory,
            None,
        ),
        (
            "a stale report",
            |world| world.hosts.get_mut(&host(1)).unwrap().fresh = false,
            Reason::Stale,
            None,
        ),
    ];
    for (name, spoil, reason, fact) in cases {
        let mut world = World::new();
        handed(&mut world, 3, 1, 2, ExitStatus::Withdrawn);
        spoil(&mut world);
        let (.., decision, detail) = read(&mut world);
        assert_eq!(decision, Decision::Refused(reason), "{name}");
        assert_eq!(detail, fact, "{name}");
    }
}

#[test]
fn an_unreleased_action_holds_its_host_behind_a_moved_exit() {
    let mut world = World::new();
    handed(&mut world, 3, 1, 2, ExitStatus::Withdrawn);
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 1, 6);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let command = handoff(&world, 5, 7);
    let second = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(second.decisions, [Decision::Refused(Reason::Busy)]);
    let held = Detail::Unreleased {
        host: host(1),
        id: operation(6),
    };
    assert_eq!(second.details, [Some(held)]);
}

#[test]
fn a_host_move_joins_behind_a_moved_exit_and_then_holds_its_host() {
    let mut world = ownerless();
    handed(&mut world, 5, 4, 3, ExitStatus::Withdrawn);
    let tenure = left(&mut world).tenure.take();
    let mut gate = gate_with(2, 2);
    let id = MoveId::new([0x4D; 16]);
    let moving = Command::HostMove { host: host(4), id };
    let untenured = tick(&mut gate, &mut world, vec![moving.clone()]);
    assert_eq!(untenured.decisions, [Decision::Refused(Reason::Busy)]);
    world.later(1);
    left(&mut world).tenure = tenure;
    let recorded = tick(&mut gate, &mut world, vec![moving]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    world.later(1);
    assert_eq!(world.records[&shard(2)].standby, Some(host(4)));
    let command = handoff(&world, 2, 7);
    let onto = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(onto.decisions, [Decision::Refused(Reason::HostMove)]);
    assert_eq!(gate.flight(&world.observation()).hosts, [host(4)]);
}

#[test]
fn a_takeover_behind_a_moved_exit_halts_the_gate() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 2, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(2, 2)]);
    world.later(1);
    handed(&mut world, 1, 1, 2, ExitStatus::Withdrawn);
    let taken = world.records.get_mut(&shard(1)).unwrap();
    (taken.owner, taken.attempts) = (host(3), taken.attempts - 1);
    let flight = gate.flight(&world.observation());
    assert_eq!((flight.hosts, flight.transfers), (vec![host(2)], 1));
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((halted.state, halted.reason), TAKEOVER);
}

#[test]
fn a_moved_exit_in_a_stale_report_releases_no_transfer() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 5, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 5)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(5)).unwrap().standby = Some(host(2));
    left(&mut world).exit = exit(operation(7), ExitStatus::Withdrawn);
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    let stale = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 1, "{stale:?}");
    let flight = gate.flight(&world.observation());
    assert_eq!(
        (flight.hosts, flight.transfers),
        (vec![host(1)], 1),
        "the row charges its host and its transfer, and the moved exit charges no second one"
    );
    world.later(1);
    world.hosts.get_mut(&host(1)).unwrap().fresh = true;
    let command = handoff(&world, 1, 8);
    let fresh = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&fresh), [(1, 1)]);
    let held: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(held, [operation(8)], "{fresh:?}");
}

#[test]
fn five_handoffs_of_one_shard_in_a_row_are_each_admitted_and_released() {
    let mut world = World::new();
    let mut gate = gate();
    let mut owners = vec![world.records[&shard(5)].owner.get()];
    for (step, standby) in [2, 3, 1, 4, 2].into_iter().enumerate() {
        let id = 7 + step as u8;
        let command = handoff(&world, 5, id);
        let first = tick(&mut gate, &mut world, vec![command]);
        let from = *owners.last().unwrap();
        assert_eq!(admitted_pairs(&first), [(from, 5)], "handoff {step}");
        world.later(20);
        world.complete(&first.admitted[0]);
        world
            .departed
            .retain(|(former, _)| *former != host(standby));
        let record = world.records.get_mut(&shard(5)).unwrap();
        record.standby = Some(host(standby));
        owners.push(record.owner.get());
        let status = [ExitStatus::Withdrawn, ExitStatus::Waiting][step % 2];
        left(&mut world).exit = exit(operation(id), status);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.unreleased().count(), 0, "handoff {step}");
        world.later(20);
    }
    assert_eq!(owners, [1, 4, 2, 3, 1, 4]);
}

#[test]
fn a_rebuilt_gate_releases_the_logged_handoff_and_admits_its_former_owner_s_host() {
    let mut world = World::new();
    let row = logged_transfer(&world, 7, 5);
    world.complete(&row);
    world.records.get_mut(&shard(5)).unwrap().standby = Some(host(2));
    left(&mut world).exit = exit(operation(7), ExitStatus::Withdrawn);
    let mut gate = Gate::new(bounds());
    gate.rebuild([row], [], None, world.now_us).unwrap();
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    world.later(1);
    let command = handoff(&world, 1, 8);
    let next = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&next), [(1, 1)]);
}

/// The gate releases a completed transfer only once the target's entry counts a completed read.
#[test]
fn a_handoff_whose_target_completes_no_read_stays_unreleased_and_halts_the_zone_past_the_progress_bound()
 {
    for reads in [0, 1] {
        let mut world = World::new();
        let mut gate = gate_with(2, 2);
        let command = handoff(&world, 5, 7);
        let first = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&first), [(1, 5)]);
        world.later(20);
        world.complete(&first.admitted[0]);
        world.records.get_mut(&shard(5)).unwrap().standby = Some(host(2));
        world.entry(5).served = Some(reads);
        let graded = tick(&mut gate, &mut world, Vec::new());
        let held: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
        world.later(1);
        let further = handoff(&world, 1, 8);
        let early = tick(&mut gate, &mut world, vec![further]);
        if reads > 0 {
            assert_eq!(held, [], "{graded:?}");
            assert_eq!(admitted_pairs(&early), [(1, 1)]);
            continue;
        }
        assert_eq!(
            (graded.state, &held[..]),
            (State::Verifying, &[operation(7)][..])
        );
        assert_eq!(early.decisions, [Decision::Refused(Reason::Busy)]);
        world.later(10_000 - 21);
        let at_bound = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((at_bound.state, gate.halt()), (State::Verifying, None));
        world.later(1);
        let other = handoff(&world, 3, 9);
        let past = tick(&mut gate, &mut world, vec![other]);
        let halt = Some(Reason::ProgressUnverified);
        assert_eq!(
            (past.state, past.reason, gate.halt()),
            (State::Halted, halt, halt)
        );
        assert_eq!(past.decisions, [Decision::Refused(Reason::Halted)]);
        let held: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(held, [operation(7)]);
    }
}
