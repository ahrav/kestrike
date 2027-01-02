use super::baseline::{TAKEOVER, read, unreleased_rows};
use super::gate::{admitted_pairs, solo, tick};
use super::*;
use crate::failover::report::ENTRY_9;
use crate::net::ownership::ShardGeneration;

/// A zone of [`World::new`] whose hosts report in `schema`.
pub(super) fn reporting(schema: u16) -> World {
    let mut world = World::new();
    for hosted in world.hosts.values_mut() {
        hosted.schema = schema;
    }
    world
}

/// Takes out of each entry of a schema 9 report the counts that the schema has no field for, then asserts that the
/// product reads what the next tick is given. An entry's own encoder and decoder give back each entry in its report's
/// schema, this build's or 9. [`World::assert_readable`] holds for the same reports in this build's schema, which
/// carries each entry of a schema 9 report as well.
pub(super) fn make_readable(world: &mut World) {
    let World {
        hosts,
        records,
        entries,
        departed,
        ..
    } = world;
    let owned = (entries.iter_mut()).map(|(at, entry)| (records[at].owner, entry));
    let left = departed.iter_mut().map(|(at, entry)| (*at, entry));
    for (at, entry) in owned.chain(left) {
        if hosts[&at].schema == 9 {
            entry.missed = None;
            entry.retention = entry.retention.map(|kept| Retention {
                expired: None,
                disputed_units: None,
                disputed_blocks: None,
                ..kept
            });
        }
    }
    for &number in world.hosts.keys() {
        let report = world.report(number);
        for entry in report.entries {
            let read = match report.schema {
                9 => {
                    (entry.encode_as::<ENTRY_9>()).and_then(|bytes| VolumeEntry::decode_as(&bytes))
                }
                SCHEMA => entry.encode().and_then(|bytes| VolumeEntry::decode(&bytes)),
                schema => panic!("a report in schema 9 or {SCHEMA}, not {schema}"),
            };
            assert_eq!(read, Ok(entry), "{number:?}");
        }
    }
    world.clone().current().assert_readable();
}

pub(super) fn handoff(world: &World, at: u32, id: u8) -> Command {
    let record = &world.records[&shard(at)];
    Command::Handoff {
        id: operation(id),
        shard: shard(at),
        generation: record.generation,
        attempts: record.attempts,
    }
}

pub(super) fn gate_with(hosts: u32, handoffs: u32) -> Gate {
    let mut gate =
        Gate::new(Bounds::new(hosts, handoffs, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    gate
}

fn run_to_done(gate: &mut Gate, world: &mut World, first: Command) -> Vec<(u64, u32)> {
    pairs(&run_every(gate, world, first, 20))
}

pub(super) fn pairs(admitted: &[Action]) -> Vec<(u64, u32)> {
    (admitted.iter())
        .map(|action| (action.host.get(), action.shard.0.get()))
        .collect()
}

/// Ticks the gate every `step_us`, with `first` on the first tick, and completes each admitted action before the
/// next tick, until the wave reads done: the admitted actions in order.
fn run_every(gate: &mut Gate, world: &mut World, first: Command, step_us: u64) -> Vec<Action> {
    let mut order: Vec<Action> = Vec::new();
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![first];
    for _ in 0..20 {
        world.later(step_us);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(gate, world, std::mem::take(&mut commands));
        order.extend(outcome.admitted.iter().copied());
        pending.extend(outcome.admitted.iter().copied());
        if outcome.state == State::Done {
            return order;
        }
    }
    panic!("the wave never read done: {:?}", pairs(&order));
}

#[test]
fn an_action_abandoned_in_its_admitting_batch_is_not_admitted() {
    let mut world = World::new();
    let mut gate = gate();
    let commands = vec![
        handoff(&world, 1, 7),
        Command::Abandon { id: operation(7) },
        handoff(&world, 2, 8),
    ];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&outcome), [(2, 2)]);
    let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [operation(8)]);
    let mut world = World::new();
    let mut gate = super::gate();
    let commands = vec![handoff(&world, 1, 7), Command::Abandon { id: operation(7) }];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(outcome.admitted, []);
}

#[test]
fn an_owner_change_across_an_unread_tick_halts_as_a_takeover() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.unread.push(shard(2));
    let unread = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(unread.state, State::Halted);
    world.later(1);
    world.unread.clear();
    let unchanged = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(unchanged.state, State::Halted);
    world.later(1);
    world.unread.push(shard(2));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.unread.clear();
    world.records.get_mut(&shard(2)).unwrap().owner = host(4);
    let moved = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (moved.state, moved.reason),
        (State::Halted, Some(Reason::Takeover))
    );
}

#[test]
fn an_abandoned_transfer_explains_no_later_owner_change() {
    let mut world = World::new();
    let mut gate = gate_with(2, 1);
    let commands = vec![handoff(&world, 1, 7), handoff(&world, 2, 8)];
    let first = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let id = operation(7);
    resumed_in_place(&mut world, &first.admitted[0], cancel_identity(id));
    let commands = vec![Command::Abandon { id }, handoff(&world, 2, 8)];
    let second = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&second), [(2, 2)]);
    world.later(1);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    let taken = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (taken.state, taken.reason),
        (State::Halted, Some(Reason::Takeover))
    );
}

#[test]
fn a_transfer_the_gate_admitted_explains_its_own_commit() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().standby = None;
    world.states.insert(shard(1), (enrolling(2), None));
    let committed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (committed.state, committed.reason),
        (State::Verifying, None)
    );
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn a_stale_start_of_an_earlier_color_leaves_the_installed_wave() {
    let mut world = World::new();
    let mut gate = gate();
    let first = run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    assert_eq!(first, [(1, 1), (1, 5), (2, 2)]);
    world.later(20);
    let started = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&started), [(3, 3)]);
    world.later(20);
    world.complete(&started.admitted[0]);
    let replay = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(replay.decisions, [Decision::Accepted]);
    assert_eq!(
        (replay.state, admitted_pairs(&replay)),
        (State::Admitting, vec![(4, 4)])
    );
}

#[test]
fn a_handoff_waits_out_the_zone_holds_and_standing_halt_inputs() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Reason); 7] = [
        (
            "warm-up",
            |world| world.inputs.warming = true,
            Reason::Rebuilding,
        ),
        ("store", |world| world.inputs.store = false, Reason::Store),
        (
            "listings",
            |world| world.inputs.control_plane = false,
            Reason::ControlPlane,
        ),
        (
            "the operator's hold",
            |world| world.inputs.operator = true,
            Reason::OperatorHold,
        ),
        ("hosts", |world| world.inputs.hosts = true, Reason::Hosts),
        (
            "designation",
            |world| world.inputs.designating = true,
            Reason::Enrolling,
        ),
        (
            "held replacement",
            |world| {
                let state = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
                world.states.insert(shard(2), state);
            },
            Reason::ReplacementHeld,
        ),
    ];
    for (name, spoil, reason) in cases {
        let mut world = World::new();
        let mut gate = gate();
        spoil(&mut world);
        let command = handoff(&world, 1, 7);
        let outcome = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(outcome.decisions, [Decision::Refused(reason)], "{name}");
        assert_eq!(outcome.admitted, [], "{name}");
        assert_ne!(outcome.state, State::Halted, "{name}");
    }
}

#[test]
fn a_latched_halt_refuses_a_start_and_a_handoff_and_a_rollback_clears_it() {
    let mut world = solo();
    let mut gate = gate();
    tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(10_001);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(halted.state, State::Halted);
    world.later(1);
    let commands = vec![start(A, release(2, NEW)), handoff(&world, 2, 7)];
    let refused = tick(&mut gate, &mut world, commands);
    assert_eq!(
        refused.decisions,
        [
            Decision::Refused(Reason::Halted),
            Decision::Refused(Reason::Halted)
        ]
    );
    assert_eq!(refused.admitted, []);
    let id = gate.unreleased().next().unwrap().id;
    world.later(1);
    let rollback = Command::Rollback {
        order: mint(),
        release: release(3, OLD),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: OLD,
            until_us: u64::MAX,
        },
    };
    let busy = tick(&mut gate, &mut world, vec![rollback.clone()]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    assert_eq!(busy.state, State::Halted);
    let commands = vec![Command::Abandon { id }, anew(rollback)];
    let cleared = tick(&mut gate, &mut world, commands);
    assert_eq!(cleared.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_ne!(cleared.state, State::Halted);
}

#[test]
fn a_start_names_its_zone_target_color_and_validity() {
    let mut world = solo();
    let base = || Authorization {
        wave: Wave {
            zone: ZONE,
            color: A,
        },
        target: NEW,
        until_us: u64::MAX,
    };
    let cases = [
        Authorization {
            wave: Wave {
                zone: Zone(9),
                color: A,
            },
            ..base()
        },
        Authorization {
            target: OLD,
            ..base()
        },
        Authorization {
            wave: Wave {
                zone: ZONE,
                color: Color(7),
            },
            ..base()
        },
        Authorization {
            until_us: world.now_us,
            ..base()
        },
    ];
    for authorization in cases {
        let mut gate = gate();
        let command = Command::Start {
            order: mint(),
            release: release(1, NEW),
            authorization,
        };
        let outcome = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(
            outcome.decisions,
            [Decision::Refused(Reason::Authorization)],
            "{authorization:?}"
        );
        assert_eq!(outcome.admitted, []);
    }
    let mut gate = gate();
    let moved = Command::Handoff {
        id: operation(7),
        shard: shard(1),
        generation: world.records[&shard(1)].generation,
        attempts: world.records[&shard(1)].attempts + 1,
    };
    let outcome = tick(&mut gate, &mut world, vec![moved]);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Moved)]);
    let generation = world.records[&shard(1)].generation.get();
    let flipped = Command::Handoff {
        id: operation(8),
        shard: shard(1),
        generation: ShardGeneration::new(generation + 1).unwrap(),
        attempts: world.records[&shard(1)].attempts,
    };
    let outcome = tick(&mut gate, &mut world, vec![flipped]);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Moved)]);
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn retries_of_distinct_actions_at_one_tenure_carry_distinct_identities() {
    let mut world = World::new();
    let mut gate = gate();
    let mut retries = Vec::new();
    for id in [7, 8] {
        let command = handoff(&world, 1, id);
        let first = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(first.admitted[0].id, operation(id));
        world.later(1);
        world.entry(1).exit = exit(operation(id), resumed());
        tick(&mut gate, &mut world, Vec::new());
        world.later(100);
        let retried = tick(&mut gate, &mut world, Vec::new());
        let retry = retried.admitted[0];
        retries.push(retry.id);
        world.later(1);
        world.entry(1).exit = exit(retry.id, resumed());
        let halted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(halted.reason, Some(Reason::ResumedTwice));
        world.later(1);
        let commands = vec![Command::Abandon { id: retry.id }, resumption()];
        let cleared = tick(&mut gate, &mut world, commands);
        assert_eq!(cleared.decisions, [Decision::Accepted, Decision::Accepted]);
        assert_eq!(gate.unreleased().count(), 0);
        world.later(1);
    }
    assert_ne!(retries[0], retries[1]);
}

#[test]
fn a_retry_waits_for_its_admission_checks_and_its_authorization() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Reason); 3] = [
        (
            "standby stale",
            |world| world.hosts.get_mut(&host(3)).unwrap().fresh = false,
            Reason::Stale,
        ),
        (
            "standby unenrolled",
            |world| world.unenrolled.push(shard(1)),
            Reason::Enrolling,
        ),
        (
            "another host reports no build",
            |world| world.hosts.get_mut(&host(2)).unwrap().digest = None,
            Reason::Stale,
        ),
    ];
    for (name, spoil, reason) in cases {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let action = first.admitted[0];
        world.later(1);
        world.entry(1).exit = exit(action.id, resumed());
        tick(&mut gate, &mut world, Vec::new());
        world.later(100);
        let mut spoiled = world.clone();
        spoil(&mut spoiled);
        let held = tick(&mut gate, &mut spoiled, Vec::new());
        assert_eq!(
            (held.state, held.reason),
            (State::Held, Some(reason)),
            "{name}"
        );
        assert_eq!(held.admitted, [], "{name}");
        let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(ids, [action.id], "{name}");
        world.later(1);
        let retried = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(retried.admitted.len(), 1, "{name}");
        assert_eq!(retried.admitted[0].retry, 1, "{name}");
    }
    for validity in [50, 101] {
        let mut world = solo();
        let mut gate = gate();
        let command = Command::Start {
            order: mint(),
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: NEW,
                until_us: world.now_us + validity,
            },
            release: release(1, NEW),
        };
        let first = tick(&mut gate, &mut world, vec![command]);
        let action = first.admitted[0];
        world.later(1);
        world.entry(1).exit = exit(action.id, resumed());
        tick(&mut gate, &mut world, Vec::new());
        world.later(100);
        let expired = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (expired.state, expired.reason, expired.admitted.len()),
            (State::Held, Some(Reason::Authorization), 0),
            "valid for {validity}"
        );
        assert_eq!(gate.unreleased().count(), 1);
    }
}

#[test]
fn a_host_that_owns_no_shard_takes_no_action_and_reads_done() {
    let mut world = solo();
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, A);
    world.put(shard_record(2, 4, Some(1)));
    let mut gate = gate();
    let order = run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    assert_eq!(order, [(1, 1), (1, 5)]);
}

#[test]
fn a_release_id_names_one_target() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(first.admitted.len(), 1);
    world.later(1);
    let other = [0x33; 32];
    let mut rebound = release(1, other);
    rebound.formats.push((other, FormatSet::current()));
    let outcome = tick(&mut gate, &mut world, vec![start(A, rebound.clone())]);
    assert_eq!(
        outcome.decisions,
        [Decision::Refused(Reason::Authorization)]
    );
    assert_eq!(outcome.admitted, []);
    let refused = [Decision::Refused(Reason::Authorization)];
    let mut held = super::gate();
    let mut unread = solo();
    unread.inputs.store = false;
    let installed = tick(&mut held, &mut unread, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(installed.admitted, []);
    let by_wave = tick(&mut held, &mut unread, vec![start(A, rebound.clone())]);
    assert_eq!(
        by_wave.decisions, refused,
        "the installed wave binds the id"
    );
    let mut restarted = Gate::new(bounds());
    restarted
        .rebuild([first.admitted[0]], [], None, world.now_us)
        .unwrap();
    let by_row = tick(&mut restarted, &mut world, vec![start(A, rebound)]);
    assert_eq!(by_row.decisions, refused, "a logged row binds the id");
}

/// Exits two hosts report under one operation id are two transfers of the flight, and an exit another host reports
/// under the id of the gate's own unreleased action is charged beside that action: an operation id is unique within
/// a tenure, so the flight keys a reported exit by its host and shard as well.
#[test]
fn exits_that_share_an_operation_id_across_hosts_each_charge_the_handoff_cap() {
    let mut world = World::new();
    world.entry(2).exit = exit(operation(9), ExitStatus::Received);
    world.entry(3).exit = exit(operation(9), ExitStatus::Received);
    let gate = gate_with(4, 4);
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).transfers, 2);
    let mut world = World::new();
    let mut gate = gate_with(4, 4);
    let command = handoff(&world, 1, 7);
    let admitted = tick(&mut gate, &mut world, vec![command]);
    assert!(matches!(admitted.decisions[..], [Decision::Admitted(_)]));
    world.entry(3).exit = exit(operation(7), ExitStatus::Received);
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).transfers, 2);
}

#[test]
fn a_reported_exit_the_gate_never_admitted_charges_the_handoff_cap_and_busies_its_host() {
    let mut world = World::new();
    world.entry(2).exit = exit(operation(9), ExitStatus::Received);
    let mut gate = gate_with(2, 1);
    let command = handoff(&world, 1, 7);
    let capped = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(capped.decisions, [Decision::Refused(Reason::HandoffCap)]);
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).transfers, 1);
    let mut world = World::new();
    world.entry(1).exit = exit(operation(9), ExitStatus::Received);
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 5, 7);
    let busy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    let received = Exit {
        operation: operation(9),
        status: ExitStatus::Received,
    };
    let reported = Detail::Exit {
        host: host(1),
        shard: shard(1),
        exit: received,
        fresh: true,
    };
    assert_eq!(busy.details, [Some(reported)]);
}

#[test]
fn a_host_with_an_unverified_action_takes_no_second_shard() {
    let mut world = solo();
    let mut gate = gate_with(2, 1);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let command = handoff(&world, 5, 7);
    let busy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    assert_eq!(busy.admitted, []);
    let restart = Detail::Unreleased {
        host: host(1),
        id: first.admitted[0].id,
    };
    assert_eq!(busy.details, [Some(restart)]);
}

#[test]
fn room_refuses_a_flight_already_over_a_cap_or_holding_a_pair_together() {
    let pairs = [(host(3), Some(host(2)))];
    let cases = [
        (
            vec![host(1), host(2)],
            0,
            host(1),
            false,
            (1, 1),
            Err(Reason::HostCap),
        ),
        (
            vec![host(1)],
            2,
            host(1),
            false,
            (1, 1),
            Err(Reason::HandoffCap),
        ),
        (
            vec![host(3), host(2)],
            0,
            host(4),
            false,
            (3, 1),
            Err(Reason::OwnerInFlight),
        ),
        (vec![host(1)], 0, host(1), false, (1, 1), Ok(())),
        (vec![host(1)], 0, host(2), true, (2, 1), Ok(())),
    ];
    for (flight, transfers, candidate, transfer, caps, expected) in cases {
        assert_eq!(
            room(&pairs, (&flight, transfers), candidate, transfer, caps),
            expected,
            "{flight:?} {transfers} {candidate:?}"
        );
    }
}

#[test]
fn admission_requires_an_enrolled_reporting_standby_and_owner_entries_at_the_recorded_tenure() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Reason); 15] = [
        (
            "the listing's row of the active volume reads in use with no attachment",
            |world| {
                world.relist = |mut rows| {
                    rows.iter_mut().for_each(|row| row.attachments.clear());
                    Some(rows)
                }
            },
            Reason::ControlPlane,
        ),
        (
            "the listing omits the instance of the standby of the host's other shard",
            |world| {
                world.relist = |mut rows| {
                    let standby = crate::failover::sim::instance_of_host(host(4));
                    for row in &mut rows {
                        row.attachments.retain(|id| id != standby.as_str());
                    }
                    Some(rows)
                }
            },
            Reason::Enrolling,
        ),
        (
            "standby pair not enrolled",
            |world| world.unenrolled.push(shard(1)),
            Reason::Enrolling,
        ),
        (
            "standby entry missing",
            |world| world.unlisted.push(shard(1)),
            Reason::Enrolling,
        ),
        (
            "standby entry for another volume",
            |world| world.misplaced.push(shard(1)),
            Reason::Enrolling,
        ),
        (
            "standby entry that reads the record naming another standby",
            |world| world.unnamed.push((shard(1), Some(false))),
            Reason::Enrolling,
        ),
        (
            "standby entry with no reading of the record's standby",
            |world| world.unnamed.push((shard(1), None)),
            Reason::Enrolling,
        ),
        (
            "standby entry that reads its volume detached",
            |world| world.detached.push(shard(1)),
            Reason::Enrolling,
        ),
        (
            "standby entry in phase parked",
            |world| world.parked.push(shard(1)),
            Reason::Enrolling,
        ),
        (
            "standby pair of the host's other shard not enrolled",
            |world| world.unenrolled.push(shard(5)),
            Reason::Enrolling,
        ),
        (
            "standby of the host's other shard without headroom",
            |world| world.hosts.get_mut(&host(4)).unwrap().recovery = Gauge::known(1, 1),
            Reason::Headroom,
        ),
        (
            "own entry at an older tenure",
            |world| {
                let record = world.records[&shard(1)];
                let earlier = ShardRecord {
                    attempts: record.attempts - 1,
                    ..record
                };
                world.entries.insert(shard(1), serving_entry(&earlier));
            },
            Reason::OwnerNotServing,
        ),
        (
            "stood-by owner entry at an older tenure",
            |world| {
                let record = world.records[&shard(3)];
                let earlier = ShardRecord {
                    attempts: record.attempts - 1,
                    ..record
                };
                world.entries.insert(shard(3), serving_entry(&earlier));
            },
            Reason::OwnerNotServing,
        ),
        (
            "a host outside flight reports no build",
            |world| world.hosts.get_mut(&host(2)).unwrap().digest = None,
            Reason::Stale,
        ),
        (
            "a host outside flight has no report",
            |world| world.hosts.get_mut(&host(2)).unwrap().reported = false,
            Reason::Stale,
        ),
    ];
    for (name, spoil, reason) in cases {
        let mut world = solo();
        let mut gate = gate();
        spoil(&mut world);
        let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(held.decisions, [Decision::Accepted], "{name}");
        assert_eq!(
            (held.state, held.reason),
            (State::Held, Some(reason)),
            "{name}"
        );
        assert_eq!(held.admitted, [], "{name}");
        let mut clean = solo();
        clean.now_us = world.now_us + 20;
        let cleared = tick(&mut gate, &mut clean, Vec::new());
        assert_eq!(admitted_pairs(&cleared), [(1, 1)], "{name}");
    }
}

#[test]
fn a_transfer_is_admitted_and_delivered_only_over_a_listing_that_reads_and_shows_its_target() {
    let unread: Relist = |mut rows| {
        rows.iter_mut().for_each(|row| row.attachments.clear());
        Some(rows)
    };
    let omitted: Relist = |mut rows| {
        let target = crate::failover::sim::instance_of_host(host(3));
        for row in &mut rows {
            row.attachments.retain(|id| id != target.as_str());
        }
        Some(rows)
    };
    let cases = [
        (
            "a row in use with no attachment",
            unread,
            Reason::ControlPlane,
        ),
        (
            "a row without the target's instance",
            omitted,
            Reason::Enrolling,
        ),
    ];
    for (name, relist, reason) in cases {
        let mut world = World::new();
        let mut refusing = gate();
        world.relist = relist;
        let command = handoff(&world, 1, 7);
        let refused = tick(&mut refusing, &mut world, vec![command]);
        assert_eq!(refused.decisions, [Decision::Refused(reason)], "{name}");
        assert_eq!(refusing.unreleased().count(), 0, "{name}");
        let mut world = World::new();
        let mut holding = gate();
        let command = handoff(&world, 1, 7);
        let admitted = holding.tick(&world.observation(), vec![command]).admitted;
        let [action] = admitted[..] else {
            panic!("{name}: {admitted:?}")
        };
        assert_eq!(action.kind, ActionKind::Transfer { target: host(3) });
        assert_eq!(holding.deliverable(action.id, &world.observation()), Ok(()));
        world.relist = relist;
        let withheld = holding.deliverable(action.id, &world.observation());
        assert_eq!(withheld, Err(reason), "{name}");
    }
}

#[test]
fn a_handoff_is_refused_over_a_named_standby_whose_entry_reads_the_phase_parked() {
    let mut world = World::new();
    let mut waiting = gate();
    let command = handoff(&world, 1, 7);
    let admitted = tick(&mut waiting, &mut world, vec![command]);
    assert!(matches!(admitted.decisions[..], [Decision::Admitted(_)]));
    assert_eq!(waiting.unreleased().count(), 1);
    let mut world = World::new();
    let mut parked = gate();
    world.parked.push(shard(1));
    let command = handoff(&world, 1, 7);
    let refused = tick(&mut parked, &mut world, vec![command]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Enrolling)]);
    assert_eq!(parked.unreleased().count(), 0);
}

#[test]
fn a_committed_transfer_keeps_its_slot_until_the_new_standby_reports_the_shard() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    let action = first.admitted[0];
    world.later(20);
    world.complete(&action);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    world.unlisted.push(shard(1));
    let unlisted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 1);
    assert_eq!(unlisted.state, State::Verifying);
    world.later(20);
    world.unlisted.clear();
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn a_later_color_start_waits_for_whole_store_reads() {
    let mut world = World::new();
    let mut gate = gate();
    run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    world.later(20);
    world.inputs.store = false;
    let partial = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(partial.decisions, [Decision::Refused(Reason::Store)]);
    world.inputs.store = true;
    world.later(20);
    let whole = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(whole.decisions, [Decision::Accepted]);
}

/// Shard 1 rolls again after its restart read full evidence and before color A reads done, and no checkpoint names
/// the new tenure, so a grade of the rolled record reads basic evidence alone. The full evidence read before the roll
/// still counts: the color reads done and the next color starts.
#[test]
fn full_evidence_once_read_still_lets_the_next_color_start_after_a_later_roll() {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        admitted_pairs(&second),
        [(1, 5)],
        "the canary's full evidence is read: the release's next action waits for it"
    );
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    let (mut state, mut pending) = (second.state, second.admitted);
    for _ in 0..20 {
        if state == State::Done {
            break;
        }
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, Vec::new());
        (state, pending) = (outcome.state, outcome.admitted);
    }
    assert_eq!(state, State::Done, "color A reads done after the roll");
    world.later(20);
    let next = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(next.decisions, [Decision::Accepted]);
}

#[test]
fn a_finished_release_latches_no_later_halt_input() {
    let mut world = World::new();
    let mut gate = gate();
    let mut only = release(1, NEW);
    only.colors = vec![A];
    let command = Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: u64::MAX,
        },
        release: only,
    };
    run_to_done(&mut gate, &mut world, command);
    world.later(20);
    world.inputs.store_alarm = true;
    let after = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((after.state, gate.halt()), (State::Done, None));
}

#[test]
fn the_canary_waits_for_a_checkpoint_of_the_new_tenure() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(20);
    world.complete(&action);
    let named = world.records[&shard(1)].checkpoint;
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(
        (basic.state, basic.reason, basic.admitted.len()),
        (State::Verifying, Some(Reason::Canary), 0)
    );
    world.later(20);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.checkpoint = Some(NamedCheckpoint {
        session: session_of(record.generation.get() as u32, (record.attempts - 1) * 2),
        ..NamedCheckpoint::default()
    });
    let kept = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (kept.state, kept.reason, kept.admitted.len()),
        (State::Verifying, Some(Reason::Canary), 0),
        "a checkpoint of the tenure before the restart"
    );
    world.later(20);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = named;
    let full = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&full), [(1, 5)]);
}

#[test]
fn the_next_color_waits_for_a_checkpoint_of_each_new_tenure() {
    type Named = fn(&ShardRecord) -> Option<NamedCheckpoint>;
    let cases: [(&str, Named); 2] = [
        ("no checkpoint", |_| None),
        ("the predecessor tenure's checkpoint", |record| {
            Some(NamedCheckpoint {
                session: session_of(record.generation.get() as u32, (record.attempts - 1) * 2),
                ..NamedCheckpoint::default()
            })
        }),
    ];
    for (name, named) in cases {
        let mut world = World::new();
        let mut gate = gate();
        let mut pending: Vec<Action> = Vec::new();
        let mut commands = vec![start(A, release(1, NEW))];
        for _ in 0..8 {
            world.later(20);
            for action in pending.drain(..) {
                world.complete(&action);
                if action.shard.0 == shard(2) {
                    let record = world.records.get_mut(&shard(2)).unwrap();
                    record.checkpoint = named(record);
                }
            }
            let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
            pending.extend(outcome.admitted.iter().copied());
        }
        assert_eq!(gate.unreleased().count(), 0, "{name}");
        world.later(20);
        let refused = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
        assert_eq!(
            refused.decisions,
            [Decision::Refused(Reason::Order)],
            "{name}"
        );
    }
}

#[test]
fn the_rebuild_refuses_malformed_or_conflicting_rows_and_reads_a_later_stamp_as_now() {
    let mut world = solo();
    let mut first = gate();
    let admitted = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]);
    let action = admitted.admitted[0];
    let looped = Action {
        kind: ActionKind::Transfer {
            target: action.host,
        },
        saved: true,
        ..action
    };
    let changed = Action { retry: 1, ..action };
    let cases = [
        (vec![looped], RebuildError::Malformed(action.id)),
        (vec![action, changed], RebuildError::Conflict(action.id)),
    ];
    for (log, error) in cases {
        let mut restarted = Gate::new(bounds());
        assert_eq!(restarted.rebuild(log, [], None, world.now_us), Err(error));
        let outcome = tick(&mut restarted, &mut world, Vec::new());
        assert_eq!(outcome.reason, Some(Reason::Rebuilding));
    }
    let ahead = Action {
        admitted_us: world.now_us + 1_000_000,
        ..action
    };
    let mut restarted = Gate::new(bounds());
    restarted.rebuild([ahead], [], None, world.now_us).unwrap();
    let stamp = restarted.unreleased().next().unwrap().admitted_us;
    assert_eq!(stamp, world.now_us);
    world.later(10_001);
    let late = tick(&mut restarted, &mut world, Vec::new());
    assert_eq!(
        (late.state, late.reason),
        (State::Halted, Some(Reason::ProgressUnverified))
    );
}

#[test]
fn planned_withdrawals_and_old_builds_halt_nothing_and_omitted_entries_halt_the_load() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.renew(host(3));
    world.entry(3).withdrawal = Some(Withdrawal::Planned);
    world.entry(4).withdrawal = Some(Withdrawal::Conflict);
    let quiet = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(quiet.state, State::Halted);
    world.later(20);
    world.complete(&action);
    world.entry(1).withdrawal = Some(Withdrawal::Planned);
    let planned = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(planned.state, State::Halted);
    assert_eq!(gate.unreleased().count(), 1);
    world.later(1);
    world.entry(1).withdrawal = None;
    let mut kept = damaged().unwrap();
    kept.first_damage = None;
    kept.omitted = Some(1);
    world.entry(1).retention = Some(kept);
    let omitted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (omitted.state, omitted.reason),
        (State::Halted, Some(Reason::LoadDamage))
    );
}

#[test]
fn each_basic_evidence_clause_keeps_the_first_action_unreleased() {
    type Spoil = fn(&mut World, &Action);
    let cases: [(&str, Spoil); 12] = [
        ("record at the admitted tenure", |world, action| {
            let record = world.records.get_mut(&action.shard.0).unwrap();
            record.attempts -= 1;
            let record = *record;
            world.entries.insert(action.shard.0, serving_entry(&record));
        }),
        ("entry not serving", |world, _| {
            world.entry(1).serving = Some(Serving::Recovering)
        }),
        ("entry withheld", |world, _| world.entry(1).withheld = true),
        ("planned withdrawal", |world, _| {
            world.entry(1).withdrawal = Some(Withdrawal::Planned)
        }),
        ("report from the admission", |world, action| {
            let (boot, sequence) = action.seen.unwrap();
            let hosted = world.hosts.get_mut(&action.host).unwrap();
            hosted.boot = boot[0];
            hosted.sequence = sequence;
        }),
        ("inside the window", |world, _| world.now_us -= 15),
        ("record names another owner", |world, action| {
            let entry = world.entries[&action.shard.0];
            world.departed.push((action.host, entry));
            world.records.get_mut(&action.shard.0).unwrap().owner = host(2);
        }),
        ("entry names no role", |world, _| world.entry(1).role = None),
        ("entry reports a refusal", |world, _| {
            world.entry(1).refusal = Some(crate::failover::report::Refusal::Admission)
        }),
        ("entry of another volume", |world, _| {
            world.entry(1).volume = crate::failover::records::VolumeId::new("vol-0f").unwrap()
        }),
        ("entry of another generation", |world, _| {
            let (generation, epoch) = world.entry(1).tenure.unwrap();
            let next = ShardGeneration::new(generation.get() + 1).unwrap();
            world.entry(1).tenure = Some((next, epoch));
        }),
        ("record of another generation", |world, action| {
            let record = world.records.get_mut(&action.shard.0).unwrap();
            record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
            let record = *record;
            world.entries.insert(action.shard.0, serving_entry(&record));
        }),
    ];
    for (name, spoil) in cases {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let action = first.admitted[0];
        world.later(20);
        world.complete(&action);
        spoil(&mut world, &action);
        tick(&mut gate, &mut world, Vec::new());
        let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(ids, [action.id], "{name}");
    }
}

#[test]
fn a_build_that_differs_only_in_a_retained_file_format_or_a_lower_read_bound_is_incompatible() {
    let current = FormatSet::current();
    let mapping = crate::bind::MAPPINGS_VERSION;
    assert_eq!(
        current.versions(Family::Mappings).writes,
        (mapping, mapping)
    );
    let clock = u32::from(crate::storage::portable::CONTRACT_VERSION);
    assert_eq!(
        current.versions(Family::ClockContract).writes,
        (clock, clock)
    );
    for family in [Family::Mappings, Family::ClockContract] {
        let mut rows = Family::ALL.map(|at| current.versions(at));
        rows[family as usize] = Versions::one(rows[family as usize].reads.1 + 1);
        let ahead = FormatSet::new(rows).unwrap();
        assert_eq!(
            compatible(&current, &ahead, false),
            Err(FormatRefusal::PresentReads(family))
        );
    }
    let mut rows = Family::ALL.map(|at| current.versions(at));
    rows[Family::VolumeRecord as usize] = Versions {
        reads: (3, 3),
        writes: (3, 3),
    };
    let narrow = FormatSet::new(rows).unwrap();
    assert_eq!(
        compatible(&current, &narrow, false),
        Err(FormatRefusal::TargetReads(Family::VolumeRecord))
    );
    assert_eq!(
        compatible(&narrow, &current, false),
        Err(FormatRefusal::PresentReads(Family::VolumeRecord))
    );
}

#[test]
fn a_verified_host_of_an_earlier_color_that_gains_a_shard_stays_out_of_the_later_wave_s_flight() {
    let mut world = World::new();
    let mut gate = gate();
    run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    world.later(20);
    let started = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    world.later(20);
    world.complete(&started.admitted[0]);
    world.records.get_mut(&shard(4)).unwrap().owner = host(1);
    let observation = world.observation();
    assert!(!gate.flight(&observation).hosts.contains(&host(1)));
}

#[test]
fn a_release_that_lists_one_digest_with_two_format_sets_is_refused() {
    let current = FormatSet::current();
    let mut rows = Family::ALL.map(|at| current.versions(at));
    rows[Family::Probe as usize] = Versions::one(rows[Family::Probe as usize].writes.1 + 1);
    let ahead = FormatSet::new(rows).unwrap();
    for order in [[current, ahead], [ahead, current]] {
        let mut world = solo();
        let mut gate = gate();
        let mut listed = release(1, NEW);
        listed.formats = vec![(OLD, current), (NEW, order[0]), (NEW, order[1])];
        let outcome = tick(&mut gate, &mut world, vec![start(A, listed)]);
        assert_eq!(outcome.decisions, [Decision::Refused(Reason::Digest)]);
        assert_eq!(outcome.admitted, []);
    }
}

#[test]
fn room_refuses_a_transfer_count_at_its_limit_without_overflow() {
    let refused = room(&[], (&[], usize::MAX), host(1), true, (1, 1));
    assert_eq!(refused, Err(Reason::HandoffCap));
}

#[test]
fn a_refused_rebuild_closes_the_gate_and_a_logged_row_needs_its_admission_report_and_the_wave_s_target()
 {
    let mut world = solo();
    let mut first = gate();
    let admitted = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]);
    let action = admitted.admitted[0];
    let blind = Action {
        seen: None,
        ..action
    };
    let mut restarted = gate();
    let refused = restarted.rebuild([blind], [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Malformed(action.id)));
    world.later(1);
    let closed = tick(&mut restarted, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(closed.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(closed.admitted, []);
    let mut held = gate();
    world.inputs.store = false;
    tick(&mut held, &mut world, vec![start(A, release(1, NEW))]);
    world.inputs.store = true;
    let other = Action {
        kind: ActionKind::Restart {
            release: 1,
            digest: [0x33; 32],
        },
        ..action
    };
    assert_eq!(
        held.rebuild([other], [], None, world.now_us),
        Err(RebuildError::Release(1))
    );
    let foreign = Action {
        kind: ActionKind::Restart {
            release: 2,
            digest: [0x33; 32],
        },
        ..action
    };
    assert_eq!(held.rebuild([foreign], [], None, world.now_us), Ok(()));
}

#[test]
fn a_rebuild_refuses_a_logged_row_and_a_record_s_row_whose_baseline_no_accepted_report_gives() {
    use crate::failover::report::tests::writer_for;
    use crate::failover::report::{Reader, ReportKey};
    const KEY: [u8; 32] = [0xA5; 32];
    let mut world = solo();
    let mut first = gate();
    let admitted = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]);
    let action = admitted.admitted[0];
    let own = action.seen.expect("the admission read its host's report");
    let mut least = [0; 16];
    least[15] = 1;
    let period = core::num::NonZeroU64::new(1_000).unwrap();
    let state = world.report(action.host).host;
    let sealed = writer_for(action.host, &KEY, least, period)
        .seal(&state, &[], world.now_us, 0)
        .expect("the writer seals its first report");
    let key = |_| Some(ReportKey::derive(&KEY));
    let read = Reader::default()
        .accept(&sealed, key)
        .expect("an accepted report");
    let least = (read.writer.boot, read.sequence);
    assert_eq!(least, ([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1], 1));
    let rows = [
        ("a zero boot", ([0; 16], own.1), false),
        ("sequence 0", (own.0, 0), false),
        ("a zero boot and sequence 0", ([0; 16], 0), false),
        ("the smallest accepted pair", least, true),
    ];
    let mut failed = Vec::new();
    for (name, seen, accepted) in rows {
        let row = Action {
            seen: Some(seen),
            ..action
        };
        let expected = match accepted {
            true => Ok(()),
            false => Err(RebuildError::Malformed(action.id)),
        };
        let mut restarted = Gate::new(bounds());
        let logged = restarted.rebuild([row], [], None, world.now_us);
        if (logged, restarted.rebuilt()) != (expected, accepted) {
            failed.push(format!("the logged row, {name}: {logged:?}"));
        }
        // A fixture report's boot repeats one byte, so the record takes the smallest pair from a logged row.
        let mut earlier = Gate::new(bounds());
        if accepted {
            earlier.rebuild([row], [], None, world.now_us).unwrap();
        } else {
            earlier.rebuild([], [], None, 0).unwrap();
            let mut reporting = world.clone();
            let hosted = reporting.hosts.get_mut(&action.host).unwrap();
            (hosted.boot, hosted.sequence) = (seen.0[0], seen.1);
            let held = tick(
                &mut earlier,
                &mut reporting,
                vec![start(A, release(1, NEW))],
            );
            assert_eq!(held.admitted, [row], "premise: {name}");
        }
        let mut heir = Gate::new(bounds());
        let handed = heir.rebuild([], [], earlier.handover(), world.now_us);
        if (handed, heir.rebuilt()) != (expected, accepted) {
            failed.push(format!("the record's row, {name}: {handed:?}"));
        }
    }
    // `rebuild` validates a logged copy's `seen` before it compares the copy with the held or the handed row: a
    // refused pair ends `Malformed`, and an accepted pair that differs from the row's ends `Conflict`.
    let malformed = Err(RebuildError::Malformed(action.id));
    let conflict = Err(RebuildError::Conflict(action.id));
    let pair = |seen| Action {
        seen: Some(seen),
        ..action
    };
    let copies = [
        ("the row", action, Ok(())),
        ("a zero boot", pair(([0; 16], own.1)), malformed),
        ("sequence 0", pair((own.0, 0)), malformed),
        ("the smallest accepted pair", pair(least), conflict),
        (
            "another retry count",
            Action { retry: 1, ..action },
            conflict,
        ),
    ];
    for (name, copy, expected) in copies {
        let mut holder = first.clone();
        let held = holder.rebuild([copy], [], None, world.now_us);
        if (held, holder.rebuilt()) != (expected, expected.is_ok()) {
            failed.push(format!("a copy of a held row, {name}: {held:?}"));
        }
        let mut heir = Gate::new(bounds());
        let handed = heir.rebuild([copy], [], first.handover(), world.now_us);
        if (handed, heir.rebuilt()) != (expected, expected.is_ok()) {
            failed.push(format!("a copy of a handed row, {name}: {handed:?}"));
        }
    }
    let (rows, lines) = (failed.len(), failed.join("\n"));
    assert!(failed.is_empty(), "{rows} rows failed:\n{lines}");
}

/// A gate sets `saved` for each transfer it admits, and a grade reads a cold open of the target as load damage only
/// under it. A rebuild takes a logged transfer without it and holds it with it: on a gate that holds no row, as a copy
/// of the held row and as a copy of a handed row. A zero boot still ends the rebuild `Malformed`. A restart admitted
/// ahead of its shard's first checkpoint is logged without `saved`. Its row is held as it was logged, and it still
/// repeats the held and the handed row once a tick has set that row's reading, which stays set.
#[test]
fn a_rebuild_holds_a_logged_transfer_with_its_checkpoint_reading_set_whatever_the_log_gives() {
    let readings = |gate: &Gate| -> Vec<_> {
        let held = gate.unreleased();
        held.map(|action| (action.id, action.saved)).collect()
    };
    let mut world = World::new();
    let mut first = gate();
    let command = handoff(&world, 1, 7);
    let transfer = tick(&mut first, &mut world, vec![command]).admitted[0];
    assert!(transfer.saved);
    let (_, sequence) = transfer
        .seen
        .expect("the admission read its target's report");
    let unsaved = Action {
        saved: false,
        ..transfer
    };
    let unbooted = Action {
        seen: Some(([0; 16], sequence)),
        ..transfer
    };
    let malformed = Err(RebuildError::Malformed(transfer.id));
    let rows = [
        ("the admitted row", transfer, Ok(())),
        ("no checkpoint reading", unsaved, Ok(())),
        ("a zero boot", unbooted, malformed),
    ];
    let mut failed = Vec::new();
    for (name, row, expected) in rows {
        let gates = [
            ("a new gate", Gate::new(bounds()), None),
            ("the gate that admitted it", first.clone(), None),
            ("its heir", Gate::new(bounds()), Some(first.handover())),
        ];
        for (of, mut gate, handed) in gates {
            let rebuilt = gate.rebuild([row], [], handed, world.now_us);
            let held = readings(&gate);
            let taken = expected.is_err() || held == [(transfer.id, true)];
            if (rebuilt, gate.rebuilt(), taken) != (expected, expected.is_ok(), true) {
                failed.push(format!("{name}, {of}: {rebuilt:?}, held {held:?}"));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));

    let mut world = solo();
    let command = start(A, release(1, NEW));
    let mut admitting = gate();
    let restart = tick(&mut admitting, &mut world, vec![command]).admitted[0];
    assert!(!restart.saved);
    let mut restarted = Gate::new(bounds());
    let rebuilt = restarted.rebuild([restart], [], None, world.now_us);
    assert_eq!((rebuilt, restarted.rebuilt()), (Ok(()), true));
    assert_eq!(readings(&restarted), [(restart.id, false)], "as logged");

    super::handed::checkpoint_shard_1(&mut world);
    world.later(1);
    tick(&mut admitting, &mut world, Vec::new());
    assert_eq!(readings(&admitting), [(restart.id, true)], "the tick's");
    let heir = (Gate::new(bounds()), Some(admitting.handover()));
    for (mut gate, handed) in [(admitting, None), heir] {
        let rebuilt = gate.rebuild([restart], [], handed, world.now_us);
        assert_eq!((rebuilt, gate.rebuilt()), (Ok(()), true));
        assert_eq!(readings(&gate), [(restart.id, true)]);
    }
}

#[test]
fn a_retry_waits_while_the_record_moved_off_the_action_s_tenure() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    let moved = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (moved.state, moved.reason, moved.admitted.len()),
        (State::Held, Some(Reason::Moved), 0)
    );
    let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [action.id]);
}

/// The retry step tries each resumed action in admission order and admits the first retry whose checks pass. Two
/// restarts resume in place, the second 60 later than the first. Behind the first one's backoff its retry is
/// admitted when its record stands. When its shard flipped off its tenure the tick answers its refusal, `Moved`,
/// with the second inside its backoff, and behind the second one's backoff the second is retried past the first.
#[test]
fn a_resumed_action_whose_retry_is_refused_does_not_hold_the_retry_of_the_next_resumed_action() {
    for moved in [false, true] {
        let mut world = World::new();
        let mut gate = gate_with(2, 2);
        let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        world.later(20);
        world.complete(&canary);
        let first = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        world.later(1);
        let second = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        assert_eq!(pairs(&[canary, first, second]), [(1, 1), (1, 5), (2, 2)]);
        let summary = |outcome: &TickOutcome| {
            let retries = (outcome.admitted.iter()).map(|action| (action.retry, action.shard));
            (outcome.state, outcome.reason, retries.collect::<Vec<_>>())
        };
        let backoff = (State::Held, Some(Reason::Resumed), vec![]);
        world.later(1);
        world.entry(5).exit = exit(first.id, resumed());
        assert_eq!(summary(&tick(&mut gate, &mut world, Vec::new())), backoff);
        world.later(60);
        world.entry(2).exit = exit(second.id, resumed());
        assert_eq!(summary(&tick(&mut gate, &mut world, Vec::new())), backoff);
        world.later(40);
        if moved {
            flip_on_its_owner(&mut world, 5);
        }
        let behind_first = tick(&mut gate, &mut world, Vec::new());
        let expected = match moved {
            true => (State::Held, Some(Reason::Moved), vec![]),
            false => (State::Admitting, None, vec![(1, first.shard)]),
        };
        assert_eq!(summary(&behind_first), expected, "moved: {moved}");
        world.later(60);
        let behind_second = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            summary(&behind_second),
            (State::Admitting, None, vec![(1, second.shard)]),
            "moved: {moved}"
        );
    }
}

/// The retry step's answer over every pairing of two resumed restarts, each inside its backoff, behind it with its
/// shard flipped off its tenure, or behind it with its record standing. The tick admits the retry of the first row
/// in admission order whose record stands behind its backoff. When neither does it answers the first row's
/// refusal, `Resumed` or `Moved`, and leaves both rows unreleased, so the tick 100 later judges the same rows with
/// every backoff passed.
#[test]
fn the_retry_step_answers_for_two_resumed_rows_as_their_states_in_admission_order_declare() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Row {
        Backoff,
        Moved,
        Standing,
    }
    // The retried row's place and the tick's state and reason, read from the rows' states alone.
    let declared = |rows: [Row; 2]| {
        let retried = rows.iter().position(|&row| row == Row::Standing);
        let answer = match (retried, rows[0]) {
            (Some(_), _) => (State::Admitting, None),
            (None, Row::Backoff) => (State::Held, Some(Reason::Resumed)),
            (None, _) => (State::Held, Some(Reason::Moved)),
        };
        (retried, answer)
    };
    let states = [Row::Backoff, Row::Moved, Row::Standing];
    for rows in states
        .iter()
        .flat_map(|&first| states.map(|second| [first, second]))
    {
        let mut world = World::new();
        let mut gate = gate_with(2, 2);
        let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        world.later(20);
        world.complete(&canary);
        let first = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        world.later(1);
        let second = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        assert_eq!(pairs(&[canary, first, second]), [(1, 1), (1, 5), (2, 2)]);
        let admitted = [first, second];
        let resume = |world: &mut World, late: bool| {
            for (action, row) in admitted.iter().zip(rows) {
                if (row == Row::Backoff) == late {
                    world.entry(action.shard.0.get()).exit = exit(action.id, resumed());
                }
            }
        };
        // A row behind its backoff resumes 100 ahead of the judged tick and a row inside it 40 ahead.
        world.later(1);
        resume(&mut world, false);
        tick(&mut gate, &mut world, Vec::new());
        world.later(60);
        resume(&mut world, true);
        tick(&mut gate, &mut world, Vec::new());
        world.later(40);
        for (action, row) in admitted.iter().zip(rows) {
            if row == Row::Moved {
                flip_on_its_owner(&mut world, action.shard.0.get());
            }
        }
        let judge = |gate: &mut Gate, world: &mut World, rows: [Row; 2]| {
            let outcome = tick(gate, world, Vec::new());
            let (retried, (state, reason)) = declared(rows);
            let retries = (outcome.admitted.iter()).map(|action| (action.retry, action.shard));
            let expected = retried.map(|at| (1, admitted[at].shard));
            assert_eq!(
                (outcome.state, outcome.reason, retries.collect::<Vec<_>>()),
                (state, reason, expected.into_iter().collect::<Vec<_>>()),
                "{rows:?}"
            );
            // A retried row leaves the unreleased actions to its retry; a refused one stays among them.
            let mut unreleased: Vec<_> = admitted.iter().map(|action| action.id).collect();
            if let Some(at) = retried {
                unreleased.remove(at);
                unreleased.push(outcome.admitted[0].id);
            }
            let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
            assert_eq!(ids, unreleased, "{rows:?}");
            retried
        };
        if judge(&mut gate, &mut world, rows).is_none() {
            world.later(100);
            let passed = rows.map(|row| match row {
                Row::Backoff => Row::Standing,
                row => row,
            });
            judge(&mut gate, &mut world, passed);
        }
    }
}

/// The transfer of shard `at` to its recorded standby, as a controller's log holds it.
pub(super) fn logged_transfer(world: &World, id: u8, at: u32) -> Action {
    let record = &world.records[&shard(at)];
    let target = record
        .standby
        .expect("the fixture's record names a standby");
    Action {
        kind: ActionKind::Transfer { target },
        saved: true,
        ..logged(world, id, at)
    }
}

/// A gate with caps of two that holds the two rows of `log` unreleased, the first restored ahead of the second, and
/// a world in which both exits read resumed in place. Where the first row is a restart, release 1's color A is
/// installed behind it, so its retry reads a current authorization. A transfer belongs to no release: its retry
/// reads no authorization, and a gate that holds one accepts no `Start`.
fn two_resumed_rows(log: fn(&World) -> [Action; 2]) -> (World, Gate, [Action; 2]) {
    let mut world = World::new();
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    let rows = log(&world);
    gate.rebuild([rows[0]], [], None, world.now_us).unwrap();
    if rows[0].release().is_some() {
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(started.decisions, [Decision::Accepted]);
        assert_eq!(started.admitted, []);
    }
    gate.rebuild([rows[1]], [], None, world.now_us).unwrap();
    for row in rows {
        world.entry(row.shard.0.get()).exit = exit(row.id, resumed());
    }
    (world, gate, rows)
}

/// What a tick left: its state and reason, the actions it admitted, the latched halt and the hold alarm.
type Left = (State, Option<Reason>, Vec<Action>, Option<Reason>, bool);

fn left(gate: &Gate, outcome: &TickOutcome) -> Left {
    let (state, reason) = (outcome.state, outcome.reason);
    let admitted = outcome.admitted.clone();
    (state, reason, admitted, gate.halt(), outcome.hold_alarm)
}

/// A rebuilt log can leave two unreleased actions on one host, which no admission does: two restarts of the host, a
/// restart beside a transfer from it or onto it, or two transfers from it. Where both resumed in place, the first
/// row's retry is refused `Busy` for the second row, and neither is released while the other stands. The tick then
/// reads `Held` with `Busy`, the refusal of the first row's retry, which is the one refusal this test reads. The
/// second row's retry is refused as well: `Busy` for the first row where the second row is a transfer, `Canary`
/// where both rows are restarts, since the first is its release's canary and stands unverified, and
/// `Authorization` where a restart stands behind a transfer, since the fixture's gate then holds no wave. The tick
/// admits nothing and latches no halt, since a resumed row stands outside the progress bound, and past the
/// hold-alarm bound it raises the hold alarm. The hold needs no `Resume`: once the second row is abandoned, the
/// first row's retry is admitted.
#[test]
fn two_resumed_actions_that_refuse_each_other_s_retry_hold_the_wave_and_raise_the_hold_alarm() {
    type Log = fn(&World) -> [Action; 2];
    let cases: [(&str, Log); 6] = [
        ("two restarts of host 1", |world| {
            [logged(world, 7, 1), logged(world, 8, 5)]
        }),
        ("a restart of host 1, then a transfer from it", |world| {
            [logged(world, 7, 1), logged_transfer(world, 8, 5)]
        }),
        ("a restart of host 1, then a transfer onto it", |world| {
            [logged(world, 7, 1), logged_transfer(world, 8, 3)]
        }),
        ("a transfer from host 1, then a restart of it", |world| {
            [logged_transfer(world, 7, 5), logged(world, 8, 1)]
        }),
        ("a transfer onto host 1, then a restart of it", |world| {
            [logged_transfer(world, 7, 3), logged(world, 8, 5)]
        }),
        ("two transfers from host 1", |world| {
            [logged_transfer(world, 7, 1), logged_transfer(world, 8, 5)]
        }),
    ];
    for (name, log) in cases {
        let (mut world, mut gate, rows) = two_resumed_rows(log);
        let ids = [rows[0].id, rows[1].id];
        let held = |reason, alarm| (State::Held, Some(reason), vec![], None, alarm);
        // Each tick stands the given time behind the one before it. The first notes both resumes and starts the
        // hold, inside the backoff, so the fourth stands at the hold-alarm bound of 5,000.
        let ticks = [
            (0, held(Reason::Resumed, false)),
            (100, held(Reason::Busy, false)),
            (4_899, held(Reason::Busy, false)),
            (1, held(Reason::Busy, true)),
            (25_000, held(Reason::Busy, true)),
        ];
        for (later_us, expected) in ticks {
            world.later(later_us);
            let outcome = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(left(&gate, &outcome), expected, "{name}, {later_us} later");
            let unreleased: Vec<_> = gate.unreleased().map(|action| action.id).collect();
            assert_eq!(unreleased, ids, "{name}, {later_us} later");
        }
        world.later(1);
        let abandon = vec![Command::Abandon { id: ids[1] }];
        let released = tick(&mut gate, &mut world, abandon);
        let retries: Vec<_> = (released.admitted.iter())
            .map(|action| (action.retry, action.host, action.shard))
            .collect();
        assert_eq!(
            (released.state, released.reason, retries),
            (
                State::Admitting,
                None,
                vec![(1, rows[0].host, rows[0].shard)]
            ),
            "{name}"
        );
        assert!(!released.hold_alarm, "{name}");
    }
}

/// A retry's `Busy` stays a wait where no other action of the gate holds its host. Host 1's restart of shard 5
/// resumed in place while host 1's report shows an exit in progress on shard 1 that the gate did not admit: alone
/// in the gate under a host cap of one, and under a host cap of two beside host 2's restart, which resumed in place
/// as well. The retry of host 2's restart is admitted behind its backoff, as the next row's is where the first
/// row's retry is refused. Host 1's retry reads `Verifying` with `Busy` on every tick, beside host 2's unreleased
/// retry too. Once the reported exit has ended, host 1's retry is admitted.
#[test]
fn a_retry_refused_busy_for_its_host_s_reported_exit_alone_waits_and_raises_the_hold_alarm_behind_the_last_step()
 {
    for beside in [false, true] {
        let mut world = World::new();
        let mut gate = gate_with(if beside { 2 } else { 1 }, 2);
        let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        world.later(20);
        world.complete(&canary);
        let first = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        world.later(1);
        let second = tick(&mut gate, &mut world, Vec::new()).admitted;
        let mut rows = vec![(first.host.get(), first.shard.0.get())];
        rows.extend(pairs(&second));
        let expected = if beside {
            vec![(1, 5), (2, 2)]
        } else {
            vec![(1, 5)]
        };
        assert_eq!(rows, expected, "beside: {beside}");
        world.later(1);
        world.entry(5).exit = exit(first.id, resumed());
        world.entry(1).exit = exit(operation(9), ExitStatus::Draining);
        for other in &second {
            world.entry(other.shard.0.get()).exit = exit(other.id, resumed());
        }
        let backoff = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            left(&gate, &backoff),
            (State::Held, Some(Reason::Resumed), vec![], None, false),
            "beside: {beside}"
        );
        let waits = |alarm| (State::Verifying, Some(Reason::Busy), vec![], None, alarm);
        let waiting = waits(false);
        world.later(100);
        let behind = tick(&mut gate, &mut world, Vec::new());
        if beside {
            let retried = behind.admitted.clone();
            assert_eq!(
                (behind.state, behind.reason, pairs(&retried)),
                (State::Admitting, None, vec![(2, 2)])
            );
            assert_eq!(retried[0].retry, 1);
            world.later(1);
            let unverified = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(left(&gate, &unverified), waiting, "beside host 2's retry");
            world.complete(&retried[0]);
        } else {
            assert_eq!(left(&gate, &behind), waiting);
        }
        for (later_us, alarm) in [(4_900, !beside), (25_000, true)] {
            world.later(later_us);
            let outcome = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                left(&gate, &outcome),
                waits(alarm),
                "beside: {beside}, {later_us} later"
            );
        }
        world.entry(1).exit = None;
        world.later(1);
        let ended = tick(&mut gate, &mut world, Vec::new());
        let retries: Vec<_> = (ended.admitted.iter())
            .map(|action| (action.retry, action.host, action.shard))
            .collect();
        assert_eq!(
            (ended.state, ended.reason, retries),
            (State::Admitting, None, vec![(1, first.host, first.shard)]),
            "beside: {beside}"
        );
    }
}

/// A retry that the canary refuses waits on it, whatever else holds the retry's host. Two restored restarts of host
/// 2 resumed in place behind release 1's canary, host 1's restart, which is unreleased and has not resumed. The tick
/// reads `Verifying` with `Canary`: the canary stands inside the progress bound. Once
/// the canary reads full evidence, the first row's retry is refused `Busy` for the second row and the tick holds,
/// with the hold alarm from the hold-alarm bound on.
#[test]
fn two_resumed_restarts_of_one_host_wait_on_an_unverified_canary_and_hold_once_it_reads_full_evidence()
 {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut gate = gate_with(2, 2);
    let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    assert_eq!(pairs(&[canary]), [(1, 1)]);
    let restored = [logged(&world, 7, 2), logged(&world, 8, 6)];
    gate.rebuild(restored, [], None, world.now_us).unwrap();
    world.later(1);
    for row in restored {
        world.entry(row.shard.0.get()).exit = exit(row.id, resumed());
    }
    let ticks = [
        (0, State::Held, Reason::Resumed, false),
        (100, State::Verifying, Reason::Canary, false),
        (4_900, State::Verifying, Reason::Canary, true),
    ];
    for (later_us, state, reason, alarm) in ticks {
        world.later(later_us);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            left(&gate, &outcome),
            (state, Some(reason), vec![], None, alarm),
            "{later_us} later"
        );
    }
    world.complete(&canary);
    for (later_us, alarm) in [(20, false), (4_999, false), (1, true)] {
        world.later(later_us);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            left(&gate, &outcome),
            (State::Held, Some(Reason::Busy), vec![], None, alarm),
            "{later_us} later, behind the canary's full evidence"
        );
    }
}

/// The retry's hold does not wait for the other action to resume in place. Two restored restarts of host 1, of
/// which the first alone resumed: behind its backoff the tick reads `Held` with `Busy`, and the hold alarm rises
/// at its bound while the second row stands inside the progress bound. On the first tick past that bound the
/// second row, which no report verified, halts the gate `ProgressUnverified`, as it does with no retry beside it.
#[test]
fn a_retry_holds_for_an_unreleased_action_of_its_host_that_has_not_resumed_until_that_action_s_progress_halt()
 {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let rows = [logged(&world, 7, 1), logged(&world, 8, 5)];
    gate.rebuild([rows[0]], [], None, world.now_us).unwrap();
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(started.admitted, []);
    gate.rebuild([rows[1]], [], None, world.now_us).unwrap();
    world.later(1);
    world.entry(1).exit = exit(rows[0].id, resumed());
    let held = |reason, alarm| (State::Held, Some(reason), vec![], None, alarm);
    let halt = Some(Reason::ProgressUnverified);
    // Both rows were admitted 1 ahead of the first tick, so the fourth tick stands at the progress bound of
    // 10,000 and the fifth past it.
    let ticks = [
        (0, held(Reason::Resumed, false)),
        (100, held(Reason::Busy, false)),
        (4_900, held(Reason::Busy, true)),
        (4_999, held(Reason::Busy, true)),
        (1, (State::Halted, halt, vec![], halt, false)),
    ];
    for (later_us, expected) in ticks {
        world.later(later_us);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(left(&gate, &outcome), expected, "{later_us} later");
    }
    let unreleased: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(unreleased, [rows[0].id, rows[1].id]);
}

#[test]
fn an_abandoned_transfer_whose_exit_still_runs_charges_the_handoff_cap() {
    let mut world = World::new();
    let mut gate = gate_with(2, 1);
    let command = handoff(&world, 1, 7);
    tick(&mut gate, &mut world, vec![command]);
    world.later(1);
    world.entry(1).exit = exit(operation(7), ExitStatus::Draining);
    let id = operation(7);
    let commands = vec![Command::Abandon { id }, handoff(&world, 2, 8)];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(
        outcome.decisions,
        [Decision::Accepted, Decision::Refused(Reason::HandoffCap)]
    );
    assert_eq!(outcome.admitted, []);
}

/// An abandoned transfer leaves the flight once its owner serves the shard at a later tenure. While that owner's
/// report still shows the transfer's exit in progress, the exit takes a place of the handoff cap. The gate admits
/// the second handoff once the owner reports `ExitStatus::Exited`.
#[test]
fn an_abandoned_transfer_whose_count_is_spent_takes_a_place_of_the_handoff_cap_while_its_exit_runs()
{
    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut gate = gate_with(2, 1);
    let command = handoff(&world, 1, 7);
    tick(&mut gate, &mut world, vec![command]);
    world.later(1);
    world.entry(1).exit = exit(operation(7), ExitStatus::Draining);
    let id = operation(7);
    let abandoned = tick(&mut gate, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(
        gate.abandoned().count(),
        1,
        "premise: the row counts in the flight"
    );
    world.later(1);
    let draining = *world.entry(1);
    world.departed.push((host(1), draining));
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    let spent = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(spent.admitted, []);
    assert_eq!(
        gate.abandoned().count(),
        0,
        "premise: a tick read the abandoned transfer's count as spent"
    );
    world.later(1);
    let command = handoff(&world, 2, 8);
    let capped = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        capped.decisions,
        [Decision::Refused(Reason::HandoffCap)],
        "the wrong form charges nothing for an ended transfer of the gate whose exit a report still shows"
    );
    assert_eq!(capped.admitted, []);
    world.later(1);
    world.departed[0].1 = departed(draining, operation(7));
    let command = handoff(&world, 2, 9);
    let free = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(pairs(&free.admitted), [(2, 2)], "{:?}", free.decisions);
}

#[test]
fn an_owner_that_withholds_or_refuses_reads_is_not_serving_for_admission() {
    type Spoil = fn(&mut World);
    let cases: [Spoil; 4] = [
        |world| world.entry(1).withheld = true,
        |world| world.entry(3).withheld = true,
        |world| world.entry(1).refusal = Some(crate::failover::report::Refusal::Admission),
        |world| world.entry(3).refusal = Some(crate::failover::report::Refusal::Admission),
    ];
    for spoil in cases {
        let mut world = solo();
        let mut gate = gate();
        spoil(&mut world);
        let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(
            (held.state, held.reason, held.admitted.len()),
            (State::Held, Some(Reason::OwnerNotServing), 0)
        );
    }
}

#[test]
fn two_transfers_onto_one_standby_host_are_not_unreleased_together() {
    let first = |host: Host| {
        Some(Detail::Unreleased {
            host,
            id: operation(7),
        })
    };
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let commands = vec![handoff(&world, 1, 7), handoff(&world, 5, 8)];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(outcome.admitted.len(), 1);
    assert_eq!(outcome.decisions[1], Decision::Refused(Reason::Busy));
    assert_eq!(outcome.details, [None, first(host(1))]);
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let commands = vec![handoff(&world, 3, 7), handoff(&world, 1, 8)];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(outcome.decisions[1], Decision::Refused(Reason::Busy));
    assert_eq!(outcome.details, [None, first(host(1))]);
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let standbys = [2, 5].map(|at| world.records[&shard(at)].standby);
    assert_eq!(standbys, [Some(host(4)); 2]);
    let commands = vec![handoff(&world, 2, 7), handoff(&world, 5, 8)];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&outcome), [(2, 2)]);
    assert_eq!(outcome.decisions[1], Decision::Refused(Reason::Busy));
    assert_eq!(outcome.details, [None, first(host(4))]);
}

#[test]
fn the_target_of_an_unverified_transfer_takes_no_action_of_its_own() {
    let mut world = World::new();
    world.records.get_mut(&shard(3)).unwrap().standby = Some(host(2));
    world.put(shard_record(6, 3, Some(2)));
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(5);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    let command = handoff(&world, 6, 8);
    let busy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    assert_eq!(gate.unreleased().count(), 1);
    let transfer = Detail::Unreleased {
        host: host(3),
        id: operation(7),
    };
    assert_eq!(busy.details, [Some(transfer)]);
    world.later(5);
    let command = handoff(&world, 6, 8);
    let verified = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&verified), [(3, 6)]);
}

/// The target of an unreleased transfer runs that shard's warm takeover, which its recovery gauge shows only once the
/// load begins. So the gate keeps it apart from every other owner it stands by for, in both orders: a restart of
/// such an owner waits for the transfer's release, and a transfer onto the standby of an owner in flight is refused.
#[test]
fn the_target_of_an_unreleased_transfer_protects_no_other_owner_in_flight() {
    let seeded = || {
        let mut world = World::new();
        world.put(shard_record(2, 2, Some(3)));
        let mut gate = gate_with(3, 2);
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        world.later(20);
        world.complete(&first.admitted[0]);
        let second = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&second), [(1, 5)]);
        world.later(20);
        world.complete(&second.admitted[0]);
        (world, gate)
    };
    let (mut world, mut gate) = seeded();
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    assert!(matches!(
        moved.admitted[0].kind,
        ActionKind::Transfer { .. }
    ));
    assert_eq!(moved.reason, Some(Reason::StandbyInFlight));
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).hosts, [host(1)]);
    world.later(20);
    world.complete(&moved.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(1));
    let released = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&released), [(2, 2)]);

    let (mut world, mut gate) = seeded();
    let restarted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&restarted), [(2, 2)]);
    world.later(20);
    let command = handoff(&world, 1, 7);
    let refused = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::OwnerInFlight)]
    );
    world.complete(&restarted.admitted[0]);
    world.later(20);
    let command = handoff(&world, 1, 7);
    let admitted = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&admitted), [(1, 1)]);
}

#[test]
fn a_handoff_after_a_resume_in_one_batch_waits_out_a_standing_action_halt() {
    let mut world = solo();
    let mut gate = gate_with(2, 1);
    tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(10_001);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(halted.state, State::Halted);
    world.later(1);
    let commands = vec![resumption(), handoff(&world, 2, 7)];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(
        outcome.decisions,
        [
            Decision::Accepted,
            Decision::Refused(Reason::ProgressUnverified)
        ]
    );
    assert_eq!(outcome.admitted, []);
}

#[test]
fn a_host_in_flight_by_a_reported_exit_with_no_build_holds_the_wave() {
    let mut world = solo();
    world.entry(2).exit = exit(operation(9), ExitStatus::Received);
    world.hosts.get_mut(&host(2)).unwrap().digest = None;
    let mut gate = gate_with(2, 1);
    let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (held.state, held.reason, held.admitted.len()),
        (State::Held, Some(Reason::Stale), 0)
    );
}

#[test]
fn an_abandoned_canary_admits_no_other_shard_of_its_release_and_another_release_has_its_own() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let canary = first.admitted[0].id;
    world.later(20);
    let abandoned = tick(&mut gate, &mut world, vec![Command::Abandon { id: canary }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(gate.unreleased().count(), 0);
    let mut admitted = admitted_pairs(&abandoned);
    for _ in 0..4 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        admitted.extend(admitted_pairs(&outcome));
        assert_eq!(outcome.reason, Some(Reason::Canary));
    }
    assert_eq!(admitted, []);
    world.later(20);
    resumed_in_place(&mut world, &first.admitted[0], cancel_identity(canary));
    let mut other = release(2, NEW);
    other.colors = vec![A, B];
    let next = tick(&mut gate, &mut world, vec![start(A, other)]);
    assert_eq!(next.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&next), [(1, 1)]);
    world.later(1);
    let replayed = tick(&mut gate, &mut world, vec![Command::Abandon { id: canary }]);
    assert_eq!(replayed.decisions, [Decision::Accepted]);
    assert_eq!(gate.unreleased().count(), 1);
}

/// The standby of shard 1 takes it over at the tenure one above the handoff's: owner 3, attempts raised by one, no
/// standby, serving there with a takeover recovery.
pub(super) fn taken_over_by_target(world: &mut World) {
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    let record = *record;
    let mut entry = serving_entry(&record);
    entry.recovery.kind = Some(crate::failover::report::RecoveryKind::Takeover);
    world.entries.insert(shard(1), entry);
    world.renew(host(3));
}

#[test]
fn a_takeover_by_a_pending_transfer_s_target_halts_and_keeps_the_slot() {
    use crate::failover::report::RecoveryKind;
    let cases = [
        (
            "serving after a takeover",
            Serving::Serving,
            RecoveryKind::Takeover,
        ),
        ("serving", Serving::Serving, RecoveryKind::Restart),
        (
            "recovering by a takeover",
            Serving::Recovering,
            RecoveryKind::Takeover,
        ),
    ];
    for (name, serving, kind) in cases {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let first = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&first), [(1, 1)], "{name}");
        world.later(20);
        taken_over_by_target(&mut world);
        world.entry(1).serving = Some(serving);
        world.entry(1).recovery.kind = Some(kind);
        world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
        let taken = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (taken.state, taken.reason),
            (State::Halted, Some(Reason::Takeover)),
            "{name}"
        );
        assert_eq!(gate.unreleased().count(), 1, "{name}");
    }
}

/// A zone in which host 1 owns shard 1 alone, with the handoff of that shard to host 3 admitted and one tick read on
/// a report of host 1 that shows the handoff's exit withdrawn: the owner took the request, so the gate holds its
/// exit, and its transfer write is outstanding.
fn withdrawn_for_its_handoff() -> (World, Gate, Action) {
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

/// The loop names host 2 standby of shard 1 and its pair enrolls.
fn enrolled_again(world: &mut World) {
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    world.states.insert(shard(1), (ShardState::Protected, None));
}

/// The owner withdraws for the handoff, its transfer write does not commit and it restarts in place one attempt
/// up; its host is then lost and the transfer's target, still the named standby, takes the shard over one attempt
/// above that. No tick reads the record between the withdrawal's report and the takeover, so the record the gate
/// reads next names the target at the admitted generation and two attempts up, the values a completed transfer
/// leaves. The target's entry reports a takeover recovery at that tenure: the gate halts `Takeover` on the tick that
/// reads it and keeps the slot once a standby is enrolled again and the window has passed.
#[test]
fn a_takeover_by_a_transfer_s_target_after_the_owner_s_unread_restart_halts_and_keeps_the_slot() {
    let (mut world, mut gate, _) = withdrawn_for_its_handoff();
    world.later(20);
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    world.records.get_mut(&shard(1)).unwrap().attempts += 1;
    taken_over_by_target(&mut world);
    world.states.insert(shard(1), (enrolling(2), None));
    let taken = tick(&mut gate, &mut world, Vec::new());
    let mut read = vec![(taken.state, taken.reason, gate.unreleased().count())];
    world.later(20);
    enrolled_again(&mut world);
    let enrolled = tick(&mut gate, &mut world, Vec::new());
    read.push((enrolled.state, enrolled.reason, gate.unreleased().count()));
    let halted = (State::Halted, Some(Reason::Takeover), 1);
    assert_eq!(
        read,
        [halted, halted],
        "the tick that first reads the takeover, then the tick with a standby enrolled again"
    );
}

/// A wave restart whose own host holds the shard again by a takeover. The restart is admitted at the record's tenure.
/// The host's standby takes the shard over one attempt up and the host takes it back one attempt above that, and no
/// tick reads the record between the two writes. The record the gate reads next names the owner it held, at the
/// admitted generation and above the floor of the restart's own bump, so no owner change shows. Each case reads one
/// tick on such a record with the host's entry at the record's tenure, serving at the release's build, a standby
/// enrolled and the window passed; the cases differ in the attempt count and in the entry's recovery part alone,
/// which holds the case's kind as completed, or no kind and no outcome. A takeover recovery above the admitted
/// tenure halts `Takeover` and keeps the slot. The kinds of the restart's own bump, a plain restart and the lineage
/// arm's, are released, and so are the two entries the kind cannot tell from the restart: one that reports no kind,
/// and one whose host restarted after its takeover.
#[test]
fn a_takeover_by_a_wave_restart_s_own_host_above_the_admitted_tenure_halts_and_keeps_the_slot() {
    use crate::failover::report::RecoveryKind::{Lineage, Restart, Takeover};
    let halted = (State::Halted, Some(Reason::Takeover), true);
    let released = (State::Verifying, Some(Reason::Canary), false);
    let cases = [
        ("a takeover two attempts up", 2, Some(Takeover), halted),
        ("a takeover one attempt up", 1, Some(Takeover), halted),
        ("a restart one attempt up", 1, Some(Restart), released),
        (
            "the lineage arm's restart two up",
            2,
            Some(Lineage),
            released,
        ),
        ("a restart two up", 2, Some(Restart), released),
        ("no kind two up", 2, None, released),
    ];
    let read = cases.map(|(name, above, kind, _)| {
        let mut world = solo();
        let mut gate = gate();
        let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        assert_eq!(action.release(), Some(1), "{name}: a restart");
        world.later(20);
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.attempts += above;
        let record = *record;
        world.entries.insert(shard(1), serving_entry(&record));
        world.entry(1).recovery = completed_by(kind);
        world.renew(host(1));
        let read = tick(&mut gate, &mut world, Vec::new());
        let kept = gate.unreleased().any(|held| held.id == action.id);
        (name, (read.state, read.reason, kept))
    });
    assert_eq!(read, cases.map(|(name, .., expected)| (name, expected)));
}

/// The takeover reading of a wave restart is of its own host's entry at the record's tenure, on a record that names
/// the host owner at the admitted generation above the admitted count. Each case grades the restart once, on a later
/// report of its host at the release's build with a standby enrolled and the window passed. Above the admitted
/// tenure a restart, the lineage arm's restart and an entry with no kind grade healthy, and a takeover recovery
/// grades `Takeover`. A takeover recovery grades nothing at the admitted tenure, on an entry the host sealed one
/// attempt below the record, at the next generation, or on an entry by which the host claims the tenure of a
/// record that names another owner.
#[test]
fn a_wave_restart_s_takeover_is_read_from_its_host_s_entry_at_the_record_s_tenure_above_the_admitted_one_alone()
 {
    use crate::failover::report::RecoveryKind::{self, Lineage, Restart, Takeover};
    type Arrange = fn(&mut World);
    // The record `above` attempts up on the restart's host, whose entry stands at that tenure and reports `kind`.
    fn taken_back(world: &mut World, above: u32, kind: Option<RecoveryKind>) {
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.attempts += above;
        let record = *record;
        world.entries.insert(shard(1), serving_entry(&record));
        world.entry(1).recovery = completed_by(kind);
        world.renew(host(1));
    }
    let healthy = Grade::Healthy { full: false };
    let cases: [(&str, Arrange, Grade); 8] = [
        (
            "a restart one attempt up",
            |world| taken_back(world, 1, Some(Restart)),
            healthy,
        ),
        (
            "the lineage arm's restart two up",
            |world| taken_back(world, 2, Some(Lineage)),
            healthy,
        ),
        (
            "no kind two up",
            |world| taken_back(world, 2, None),
            healthy,
        ),
        (
            "a takeover two attempts up",
            |world| taken_back(world, 2, Some(Takeover)),
            Grade::Unhealthy(Reason::Takeover),
        ),
        (
            "a takeover at the admitted tenure",
            |world| taken_back(world, 0, Some(Takeover)),
            Grade::Inconclusive,
        ),
        (
            "a takeover on an entry one attempt below the record",
            |world| {
                taken_back(world, 1, Some(Takeover));
                world.records.get_mut(&shard(1)).unwrap().attempts += 1;
            },
            Grade::Inconclusive,
        ),
        (
            "a takeover at the next generation",
            |world| {
                let record = world.records.get_mut(&shard(1)).unwrap();
                record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
                taken_back(world, 2, Some(Takeover));
            },
            Grade::Inconclusive,
        ),
        (
            "a takeover claimed on a record that names another owner",
            |world| {
                taken_back(world, 1, Some(Takeover));
                let claim = world.entries[&shard(1)];
                world.departed.push((host(1), claim));
                world.records.get_mut(&shard(1)).unwrap().owner = host(3);
            },
            Grade::Inconclusive,
        ),
    ];
    let read = cases.map(|(name, arrange, _)| {
        let mut world = solo();
        let mut gate = gate();
        let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        world.later(20);
        arrange(&mut world);
        (name, grade(&action, &world.observation(), &bounds()))
    });
    assert_eq!(read, cases.map(|(name, _, expected)| (name, expected)));
}

/// A host that holds its shard by an earlier takeover reports that kind until its restart. At the admitted tenure the
/// kind halts nothing: the wave restart waits for its bump, and the restart's own tenure releases it.
#[test]
fn a_wave_restart_of_a_host_that_holds_its_shard_by_an_earlier_takeover_waits_for_its_bump_and_is_released()
 {
    use crate::failover::report::RecoveryKind::{Restart, Takeover};
    let mut world = solo();
    world.entry(1).recovery.kind = Some(Takeover);
    let mut gate = gate();
    let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(20);
    let before = tick(&mut gate, &mut world, Vec::new());
    let kept = gate.unreleased().any(|held| held.id == action.id);
    assert_eq!(
        (before.state, before.reason, kept),
        (State::Verifying, Some(Reason::Canary), true)
    );
    world.later(20);
    world.complete(&action);
    world.entry(1).recovery.kind = Some(Restart);
    let after = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((admitted_pairs(&after), gate.halt()), (vec![(1, 5)], None));
    assert!(gate.unreleased().all(|held| held.id != action.id));
}

/// Above the tenure a transfer wrote, the kind of its target's last recovery is the gate's one reading of a
/// takeover. Each case reads one tick on a record that names the target at the admitted generation, with a standby
/// enrolled again, the window passed and the owner's exit held; the cases differ in the attempt count and in the
/// entry's recovery part alone, which holds the case's kind as completed, or no kind and no outcome. A takeover
/// recovery halts at any count. No other entry halts: the lineage arm's restart at the target's own bump is released,
/// and the three entries the kind cannot tell from a takeover wait with the slot kept, a plain restart at the own
/// bump or above it and an entry that reports no kind.
#[test]
fn above_the_tenure_a_transfer_wrote_only_a_takeover_recovery_of_its_target_halts() {
    use crate::failover::report::RecoveryKind::{Lineage, Restart, Takeover};
    let halted = (State::Halted, Some(Reason::Takeover), 1);
    let released = (State::Idle, Some(Reason::NoWave), 0);
    let waiting = (State::Verifying, None, 1);
    let cases = [
        ("a takeover three attempts up", 3, Some(Takeover), halted),
        (
            "the lineage arm's restart two up",
            2,
            Some(Lineage),
            released,
        ),
        ("a restart two up", 2, Some(Restart), waiting),
        ("a restart three up", 3, Some(Restart), waiting),
        ("no kind two up", 2, None, waiting),
    ];
    let read = cases.map(|(name, above, kind, _)| {
        let (mut world, mut gate, action) = withdrawn_for_its_handoff();
        let (_, _, admitted) = action.shard;
        world.later(20);
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        world.records.get_mut(&shard(1)).unwrap().attempts = admitted + above - 1;
        taken_over_by_target(&mut world);
        world.entry(1).recovery = completed_by(kind);
        enrolled_again(&mut world);
        let read = tick(&mut gate, &mut world, Vec::new());
        (name, (read.state, read.reason, gate.unreleased().count()))
    });
    assert_eq!(read, cases.map(|(name, .., expected)| (name, expected)));
}

/// The record of shard 1 names host 3 owner `above` attempts over `admitted` with host 2 its enrolled standby, and
/// host 3's entry serves at that tenure after a completed recovery of `kind`, or with no recovery part where `kind` is
/// `None`.
fn served_by_target(
    world: &mut World,
    admitted: u32,
    above: u32,
    kind: Option<crate::failover::report::RecoveryKind>,
) {
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts = admitted + above;
    let record = *record;
    let mut entry = serving_entry(&record);
    entry.recovery = completed_by(kind);
    if kind == Some(RecoveryKind::Lineage) {
        entry.ended = world.role_changed(host(3));
    }
    world.entries.insert(shard(1), entry);
    world.renew(host(3));
    enrolled_again(world);
}

/// A transfer is released only once a tick read its target at the tenure of the target's own bump, two attempts
/// above the admitted count, with the entry there reporting a completed recovery of kind `lineage`. Each case reads
/// two ticks on a record that names the target at the admitted generation, with the owner's exit held, the target
/// serving at the record's tenure and a standby enrolled again: the first inside the observation window, which
/// releases nothing, the second past it. A restart at the target's own bump, an entry that reports no kind, and a
/// lineage recovery on a record first read one attempt above the bump each keep the slot, which an `Abandon` then
/// frees. A lineage recovery read once at the bump is kept: the transfer is released on a record the target has
/// bumped again since, where its entry reports that restart.
#[test]
fn a_transfer_is_released_only_after_a_tick_read_its_target_s_completed_lineage_recovery_at_its_own_bump()
 {
    use crate::failover::report::RecoveryKind::{Lineage, Restart};
    let waiting = (State::Verifying, None, 1);
    let kept = [waiting, waiting, (State::Idle, Some(Reason::NoWave), 0)];
    let released = [waiting, (State::Idle, Some(Reason::NoWave), 0)];
    let cases = [
        (
            "a restart at the own bump",
            [(2, Some(Restart)), (2, Some(Restart))],
            &kept[..],
        ),
        ("no kind at the own bump", [(2, None), (2, None)], &kept[..]),
        (
            "a lineage recovery first read one above the own bump",
            [(3, Some(Lineage)), (3, Some(Lineage))],
            &kept[..],
        ),
        (
            "a lineage recovery read once at the own bump, then a restart one above",
            [(2, Some(Lineage)), (3, Some(Restart))],
            &released[..],
        ),
    ];
    let read = cases.map(|(name, ticks, expected)| {
        let (mut world, mut gate, action) = withdrawn_for_its_handoff();
        let (_, _, admitted) = action.shard;
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        let mut read = Vec::new();
        for (by_us, (above, kind)) in [1, 20].into_iter().zip(ticks) {
            world.later(by_us);
            served_by_target(&mut world, admitted, above, kind);
            let outcome = tick(&mut gate, &mut world, Vec::new());
            read.push((outcome.state, outcome.reason, gate.unreleased().count()));
        }
        if expected.len() > read.len() {
            world.later(1);
            let abandon = Command::Abandon { id: action.id };
            let abandoned = tick(&mut gate, &mut world, vec![abandon]);
            assert_eq!(abandoned.decisions, [Decision::Accepted], "{name}");
            let unreleased = gate.unreleased().count();
            read.push((abandoned.state, abandoned.reason, unreleased));
        }
        (name, read)
    });
    let expected = cases.map(|(name, _, expected)| (name, expected.to_vec()));
    assert_eq!(read, expected);
}

/// The gate keeps the lineage reading where it comes ahead of the owner's exit. Host 1's report is not fresh on the
/// tick that reads its target at the count of the target's own bump after a completed lineage recovery, so that
/// tick holds the lineage fact alone and releases nothing. The target then restarts one attempt higher, and a
/// fresh report of host 1 shows the action's exit `exited` beside its planned withdrawal: the transfer is released
/// on that tick, on a record and an entry that show no lineage recovery. Two histories branch from the kept reading.
/// In one the planned exit is the next tick's reading, the first fresh one of host 1 behind the kept one. In the other
/// two ticks come ahead of it, on which the exit stands beside no cause and beside a cause other than the plan, and
/// each releases nothing.
///
/// The gate keeps a labeled and an unlabeled lineage reading apart, so the histories run on each: with host 3's report
/// in the schema that this build writes, where the recovery counts beside its end label, and in schema 9, which
/// carries no such label. Host 1's report is in this build's schema in both.
#[test]
fn a_transfer_keeps_its_target_s_lineage_recovery_read_ahead_of_its_owner_s_reported_exit() {
    use crate::failover::report::RecoveryKind::{Lineage, Restart};
    for schema in [SCHEMA, 9] {
        let mut world = World::new().current();
        world.records.remove(&shard(5));
        world.entries.remove(&shard(5));
        world.states.remove(&shard(5));
        world.hosts.get_mut(&host(3)).unwrap().schema = schema;
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        make_readable(&mut world);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        assert_eq!(action.kind, ActionKind::Transfer { target: host(3) });
        let (_, _, admitted) = action.shard;
        let owned = world.entries[&shard(1)];
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        world.later(1);
        served_by_target(&mut world, admitted, 2, Some(Lineage));
        make_readable(&mut world);
        let first = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (first.state, first.reason, gate.unreleased().count()),
            (State::Verifying, None, 1),
            "schema {schema}"
        );
        world.hosts.get_mut(&host(1)).unwrap().fresh = true;
        served_by_target(&mut world, admitted, 3, Some(Restart));
        for ahead in [&[][..], &[None, Some(Withdrawal::Flipped)]] {
            let (mut world, mut gate) = (world.clone(), gate.clone());
            for &cause in ahead {
                world.later(20);
                let unplanned = left_by_owner(owned, 7, ExitStatus::Exited, cause);
                world.departed = vec![(host(1), unplanned)];
                make_readable(&mut world);
                let read = tick(&mut gate, &mut world, Vec::new());
                assert_eq!(
                    (read.state, read.reason, gate.unreleased().count()),
                    (State::Verifying, None, 1),
                    "schema {schema}, {cause:?}"
                );
            }
            world.later(20);
            let planned = left_by_owner(owned, 7, ExitStatus::Exited, Some(Withdrawal::Planned));
            world.departed = vec![(host(1), planned)];
            make_readable(&mut world);
            let second = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (second.state, second.reason, gate.unreleased().count()),
                (State::Idle, Some(Reason::NoWave), 0),
                "schema {schema}, behind {ahead:?}"
            );
        }
    }
}

/// Three handoffs of shard 1 in turn, each onto the standby that the record then names: from host 1 onto host 3, from
/// there onto host 2 and from there onto host 4, for which host 1 stands by again. Each is released on the tick that
/// reads it complete, over reports and a record that the product reads: a host that takes a role again reports that
/// role and no second entry of the volume it left.
#[test]
fn three_handoffs_of_one_shard_in_turn_are_each_released_over_reports_that_the_product_reads() {
    let mut world = World::new().current();
    let mut gate = gate();
    let mut named = Vec::new();
    for id in [7, 8, 9] {
        world.later(20);
        let command = handoff(&world, 1, id);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(20);
        world.complete(&action);
        world.assert_readable();
        tick(&mut gate, &mut world, Vec::new());
        let read = (gate.unreleased().count(), gate.halt());
        assert_eq!(read, (0, None), "the handoff of operation {id}");
        let record = world.records[&shard(1)];
        named.push((record.owner, record.standby));
    }
    let roles = [(3, 2), (2, 4), (4, 1)];
    assert_eq!(
        named,
        roles.map(|(owner, standby)| (host(owner), Some(host(standby))))
    );
}

/// The reading that releases a transfer is of the record's owner at the admitted generation, from that owner's fresh
/// entry at the record's tenure, and of a recovery that completed. Each case reads a first tick inside the
/// observation window on which one of those fails beside a lineage recovery at the count of the target's own bump,
/// and a second tick past the window on a record that names the target one attempt higher, served after a restart
/// with a standby enrolled again. Each keeps the slot. The owner change onto the target halts `Takeover` where the
/// transfer does not explain it: from the tenure the owner restarted to, and at the next generation, which the case
/// reads ahead of the admitted one to show that the reading holds for the admitted generation alone.
#[test]
fn the_lineage_recovery_that_releases_a_transfer_is_read_complete_from_the_record_s_owner_at_its_tenure()
 {
    use crate::failover::report::RecoveryKind::{Lineage, Restart};
    type Arrange = fn(&mut World, &ShardRecord);
    let waiting = (State::Verifying, None, 1);
    let halted = (State::Halted, Some(Reason::Takeover), 1);
    let cases: [(&str, Arrange, _); 5] = [
        (
            "a recovery that still runs",
            |world, _| {
                world.entry(1).serving = Some(Serving::Recovering);
                world.entry(1).recovery.outcome = Some(RecoveryOutcome::Running);
            },
            [waiting, waiting],
        ),
        (
            "a stale report",
            |world, _| world.hosts.get_mut(&host(3)).unwrap().fresh = false,
            [waiting, waiting],
        ),
        (
            "an entry one attempt below the record",
            |world, bump| {
                let below = ShardRecord {
                    attempts: bump.attempts - 1,
                    ..*bump
                };
                let mut entry = serving_entry(&below);
                entry.recovery.kind = Some(Lineage);
                world.entries.insert(shard(1), entry);
            },
            [waiting, waiting],
        ),
        (
            "a claim on a record that names the owner",
            |world, bump| {
                let claim = world.entries[&shard(1)];
                world.departed.push((host(3), claim));
                let restarted = ShardRecord {
                    owner: host(1),
                    ..*bump
                };
                world.entries.insert(shard(1), serving_entry(&restarted));
                world.records.insert(shard(1), restarted);
            },
            [waiting, halted],
        ),
        (
            "the count of the own bump at the next generation",
            |world, bump| {
                let flipped = ShardRecord {
                    generation: ShardGeneration::new(bump.generation.get() + 1).unwrap(),
                    ..*bump
                };
                let mut entry = serving_entry(&flipped);
                entry.recovery.kind = Some(Lineage);
                world.entries.insert(shard(1), entry);
                world.records.insert(shard(1), flipped);
            },
            [halted, halted],
        ),
    ];
    let read = cases.map(|(name, arrange, _)| {
        let (mut world, mut gate, action) = withdrawn_for_its_handoff();
        let (_, _, admitted) = action.shard;
        world.later(1);
        served_by_target(&mut world, admitted, 2, Some(Lineage));
        let bump = world.records[&shard(1)];
        arrange(&mut world, &bump);
        let first = tick(&mut gate, &mut world, Vec::new());
        let first = (first.state, first.reason, gate.unreleased().count());
        world.later(20);
        world.departed.clear();
        world.hosts.get_mut(&host(3)).unwrap().fresh = true;
        world.records.insert(shard(1), bump);
        served_by_target(&mut world, admitted, 3, Some(Restart));
        let second = tick(&mut gate, &mut world, Vec::new());
        let second = (second.state, second.reason, gate.unreleased().count());
        (name, [first, second])
    });
    assert_eq!(read, cases.map(|(name, _, expected)| (name, expected)));
}

/// The takeover reading is of the record's owner, from its entry at the record's tenure. A takeover recovery on an
/// entry the target sealed one attempt below the record, and one on an entry by which the target claims the tenure
/// of a record that names the restarted owner, halt nothing. At the tenure the transfer wrote, a target that neither
/// serves nor reports a takeover halts nothing either. Each case keeps the slot.
#[test]
fn a_target_s_takeover_is_read_from_the_record_s_owner_at_the_record_s_tenure_alone() {
    use crate::failover::report::{RecoveryKind, Restart};
    let mut read = Vec::new();
    let mut ticked = |name: &'static str, mut world: World, mut gate: Gate| {
        let outcome = tick(&mut gate, &mut world, Vec::new());
        let unreleased = gate.unreleased().count();
        read.push((name, (outcome.state, outcome.reason, unreleased)));
    };

    let (mut world, gate, _) = withdrawn_for_its_handoff();
    world.later(20);
    taken_over_by_target(&mut world);
    world.records.get_mut(&shard(1)).unwrap().attempts += 1;
    enrolled_again(&mut world);
    ticked("an entry one attempt below the record", world, gate);

    let (mut world, gate, action) = withdrawn_for_its_handoff();
    world.later(20);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    world.entry(1).exit = exit(action.id, ExitStatus::Restarting(Restart::TransferRefused));
    let mut claim = serving_entry(&record);
    claim.recovery.kind = Some(RecoveryKind::Takeover);
    world.departed.push((host(3), claim));
    ticked("a claim on a record that names the owner", world, gate);

    let (mut world, gate, _) = withdrawn_for_its_handoff();
    world.later(20);
    taken_over_by_target(&mut world);
    world.entry(1).serving = Some(Serving::Recovering);
    world.entry(1).recovery = Recovery::UNAVAILABLE;
    assert_eq!(world.entry(1).encode().err(), None);
    ticked("neither serving nor a takeover", world, gate);

    let waiting = (State::Verifying, None, 1);
    let expected = [
        ("an entry one attempt below the record", waiting),
        ("a claim on a record that names the owner", waiting),
        ("neither serving nor a takeover", waiting),
    ];
    assert_eq!(read, expected);
}

/// The takeover reading holds at the admitted generation alone. The shard flips to its spare on host 4 and host 3
/// takes it over there: the owner change halts `Takeover`, since no transfer of the gate explains it. A `Resume`
/// finds that input cleared, and host 3's takeover recovery at the next generation latches nothing again, so the
/// transfer waits unreleased.
#[test]
fn a_takeover_by_a_transfer_s_target_at_another_generation_latches_nothing_after_a_resume() {
    use crate::failover::flip::flipped;
    use crate::failover::records::VolumeId;
    use crate::failover::report::RecoveryKind;
    let (mut world, mut gate, _) = withdrawn_for_its_handoff();
    world.later(20);
    let spare = VolumeId::new("vol-0b").unwrap();
    let read = ShardRecord {
        spare: Some((spare, host(4))),
        ..world.records[&shard(1)]
    };
    let flip = flipped(&read).unwrap();
    let taken = ShardRecord {
        owner: host(3),
        attempts: flip.attempts + 1,
        ..flip
    };
    world.records.insert(shard(1), taken);
    let mut entry = serving_entry(&taken);
    entry.recovery.kind = Some(RecoveryKind::Takeover);
    world.entries.insert(shard(1), entry);
    world.renew(host(3));
    let moved = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (moved.state, moved.reason),
        (State::Halted, Some(Reason::Takeover))
    );
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.state, resumed.reason, gate.unreleased().count()),
        (State::Verifying, None, 1)
    );
}

/// A flip names the replacement volume's host owner at the next generation with `E = 0`. A planned transfer keeps
/// its generation, so an unreleased transfer explains no flip onto its own target: the owner change halts as a
/// takeover and the transfer keeps its slot.
#[test]
fn a_flip_onto_a_pending_transfer_s_target_halts_as_a_takeover_and_keeps_the_slot() {
    use crate::failover::flip::flipped;
    use crate::failover::records::VolumeId;
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let spare = VolumeId::new("vol-0b").unwrap();
    let read = ShardRecord {
        spare: Some((spare, host(3))),
        ..world.records[&shard(1)]
    };
    let flip = flipped(&read).unwrap();
    assert_eq!(
        (flip.owner, flip.generation.get(), flip.attempts),
        (host(3), read.generation.get() + 1, 0),
        "the flip names the transfer's target owner at the next generation"
    );
    world.records.insert(shard(1), flip);
    let attached = VolumeEntry {
        volume: spare,
        shard: shard(1),
        ..bare("vol-0b", RecordedRole::Owner)
    };
    world.entries.insert(shard(1), attached);
    let moved = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (moved.state, moved.reason),
        (State::Halted, Some(Reason::Takeover))
    );
    assert_eq!(gate.unreleased().count(), 1);
}

/// A refused recovery of kind `fresh` on an entry with no tenure in the phase `starting` is no refused restart. A
/// restart of host 1 on shard 1 is admitted and stands unreleased. The shard then flips to its spare on the same host:
/// the record names host 1 the owner of the replacement volume at the next generation with `E = 0`, and host 1's fresh
/// first acquisition of that volume refuses and reruns. The host's report then holds the final entry of that refusal
/// for the record's active volume: the role `owner`, no tenure, the phase `starting`, the kind `fresh` and the outcome
/// `refused`. That entry states nothing of the restart the gate admitted on the volume before it, so the action grades
/// `Inconclusive`, as an action does whose record left its generation with nothing unhealthy read, and the gate
/// latches no halt on it. The kind `fresh` alone is left out: the same refusal under the kind `lineage`, under the
/// kind `takeover`, which is no takeover of this action's on a record of another generation, and under no kind grades
/// `RestartRefused`, and so does a hold beside the fresh refusal. The same entry under the kind `restart` is a refused
/// restart, and the gate halts `RestartRefused` on it.
#[test]
fn a_fresh_acquisition_s_refusal_on_a_replacement_volume_is_no_refused_restart() {
    use crate::failover::flip::flipped;
    use crate::failover::records::VolumeId;
    use crate::failover::report::{Phase, RecoveryKind};
    let mut world = solo();
    let mut gate = super::gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    assert_eq!((restart.host, restart.shard.0), (host(1), shard(1)));
    world.later(1);
    let spare = VolumeId::new("vol-0b").unwrap();
    let read = ShardRecord {
        spare: Some((spare, host(1))),
        ..world.records[&shard(1)]
    };
    let flip = flipped(&read).unwrap();
    assert_eq!(
        (flip.owner, flip.active, flip.attempts),
        (host(1), spare, 0),
        "the flip names the restart's own host the owner of the replacement volume at E = 0"
    );
    assert_eq!(flip.generation.get(), read.generation.get() + 1);
    world.records.insert(shard(1), flip);
    let refused = VolumeEntry {
        volume: spare,
        shard: shard(1),
        recovery: Recovery {
            kind: Some(RecoveryKind::Fresh),
            outcome: Some(RecoveryOutcome::Refused),
            ..Recovery::UNAVAILABLE
        },
        phase: Some(Phase::Starting),
        ..bare("vol-0b", RecordedRole::Owner)
    };
    world.entries.insert(shard(1), refused);
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Inconclusive,
        "a fresh acquisition's refusal on the replacement volume"
    );
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(waiting.state, State::Halted, "{:?}", waiting.reason);
    assert_eq!(
        (gate.halt(), gate.unreleased().count()),
        (None, 1),
        "no halt is latched and the restart stands unreleased"
    );

    let refused_restart = Grade::Unhealthy(Reason::RestartRefused);
    for kind in [RecoveryKind::Lineage, RecoveryKind::Takeover] {
        world.entry(1).recovery.kind = Some(kind);
        assert_eq!(
            grade(&restart, &world.observation(), &bounds()),
            refused_restart,
            "the same refusal of kind {kind:?}"
        );
    }
    world.entry(1).recovery.kind = None;
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        refused_restart,
        "the same refusal with no kind"
    );
    world.entry(1).recovery.kind = Some(RecoveryKind::Fresh);
    world.entry(1).hold = Some(crate::failover::report::Hold::Held);
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        refused_restart,
        "a hold beside the fresh refusal"
    );
    world.entry(1).hold = None;

    world.later(1);
    world.entry(1).recovery.kind = Some(RecoveryKind::Restart);
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::RestartRefused),
        "the same refusal of kind restart"
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::RestartRefused))
    );
}

/// An untenured entry of a fresh refusal is exempt in the phase `starting` alone. As in the case above, a restart of
/// host 1 on shard 1 stands unreleased and the shard flips to its spare on the same host. Host 1's report holds the
/// final entry of a fresh first acquisition of the replacement volume that refused and reruns: the role `owner`, no
/// tenure, the phase `starting`, the label `rerun` and the recovery part of an acquisition whose record read the store
/// failed, as the alarm catalog's control `fresh_refused` states it: the kind `fresh`, the outcome `refused`, the
/// check `records`, the next step `stop`, a store class, one attempt and an age. The action grades `Inconclusive` on
/// it. The same entry with its phase alone changed grades `RestartRefused` in each other phase a report names,
/// `recovering`, `held`, `standby`, `serving`, `withdrawn`, `closing` and `parked`, which states the gate's rule and
/// no entry that a host builds. Those rows reject a predicate that holds the exemption in a second phase, one that
/// denies it to `parked` and to no phase alone among them. Two more entries with no tenure, the kind `fresh` and the
/// outcome `refused` grade `RestartRefused`: the entry in the phase `parked` with the label `retire` and the recovery
/// part of the catalog's control `retirement_parked_fresh`, the form that control gives a fresh acquisition that
/// refused with a request for the flip and parked, and the rerun's entry with its phase alone taken out. Last, the
/// record stands one attempt up, as behind the acquisition's acknowledged bump, and the report holds the rerun's final
/// entry for a Confirm read that the store failed there: the check `confirm` and the next step `restart`. It is the
/// same exempt entry in the other form its builder gives it, and it grades `Inconclusive`: the next step is no part of
/// the exemption. That row rejects a predicate that leaves an entry whose next step is `restart` out of the exemption.
#[test]
fn a_fresh_refusal_on_an_untenured_entry_in_another_phase_or_none_is_a_refused_restart() {
    use crate::failover::flip::flipped;
    use crate::failover::records::VolumeId;
    use crate::failover::report::alarm_tests::controls;
    use crate::failover::report::{Ended, Phase, RecoveryCheck, RecoveryNext};
    let mut world = solo();
    let mut gate = super::gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(1);
    let spare = VolumeId::new("vol-0b").unwrap();
    let read = ShardRecord {
        spare: Some((spare, host(1))),
        ..world.records[&shard(1)]
    };
    world.records.insert(shard(1), flipped(&read).unwrap());
    let rerun = VolumeEntry {
        volume: spare,
        shard: shard(1),
        recovery: controls::fresh_refused().fault,
        phase: Some(Phase::Starting),
        ended: Some(Ended::Rerun),
        ..bare("vol-0b", RecordedRole::Owner)
    };
    world.entries.insert(shard(1), rerun);
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Inconclusive,
        "the final entry of a fresh acquisition that refused and reruns"
    );
    // Each phase but `Starting`, listed by hand: the report's table of its phases is private to its module.
    let others = [
        Phase::Recovering,
        Phase::Held,
        Phase::Standby,
        Phase::Serving,
        Phase::Withdrawn,
        Phase::Closing,
        Phase::Parked,
    ];
    for phase in others {
        let moved = VolumeEntry {
            phase: Some(phase),
            ..rerun
        };
        world.entries.insert(shard(1), moved);
        assert_eq!(
            grade(&restart, &world.observation(), &bounds()),
            Grade::Unhealthy(Reason::RestartRefused),
            "the rerun's entry with its phase alone changed to {phase:?}"
        );
    }
    let parked = VolumeEntry {
        recovery: controls::retirement_parked_fresh().fault,
        phase: Some(Phase::Parked),
        ended: Some(Ended::Retire),
        ..rerun
    };
    let unphased = VolumeEntry {
        phase: None,
        ..rerun
    };
    let grades = [parked, unphased].map(|entry| {
        world.entries.insert(shard(1), entry);
        grade(&restart, &world.observation(), &bounds())
    });
    assert_eq!(
        grades,
        [Grade::Unhealthy(Reason::RestartRefused); 2],
        "the parked entry that asks to retire, then the rerun's entry with no phase"
    );
    world.records.get_mut(&shard(1)).unwrap().attempts = 1;
    let bumped = VolumeEntry {
        recovery: Recovery {
            check: Some(RecoveryCheck::Confirm),
            next: Some(RecoveryNext::Restart),
            ..rerun.recovery
        },
        ..rerun
    };
    world.entries.insert(shard(1), bumped);
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Inconclusive,
        "the rerun's final entry behind its bump, whose next step is a restart"
    );
}

/// A fresh refusal is exempt on no entry that names a tenure. A restart of host 1 on shard 1 completes: the
/// record stands one attempt above the admitted count and names a checkpoint of its tenure, and host 1's entry
/// stands at the record's tenure, serving, with a served count of 1,000, so the tick grades `Healthy` and would release
/// the restart. The entry reads the phase `starting`, the one phase in which an untenured fresh refusal is exempt, so
/// its tenure alone denies the exemption. The same entry with the kind `fresh` and the outcome `refused` states a
/// refused recovery at the record's tenure, which no early end's entry does (EARLY-END in `host::recover`): it grades
/// `RestartRefused` ahead of basic evidence, the gate halts on it, and the restart keeps its slot. That grade rejects
/// a predicate that exempts a fresh refusal in the phase `starting` whatever tenure its entry names: under it the
/// refusal grades `Healthy`.
#[test]
fn a_fresh_refusal_on_an_entry_at_the_record_s_tenure_is_a_refused_restart_and_keeps_the_slot() {
    use crate::failover::report::{Phase, RecoveryKind};
    let mut world = solo();
    let mut gate = super::gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(20);
    world.complete(&restart);
    world.entry(1).phase = Some(Phase::Starting);
    let record = world.records[&shard(1)];
    let entry = *world.entry(1);
    assert_eq!(
        (
            entry.tenure.map(|(at, epoch)| (at, epoch.get())),
            entry.serving,
            entry.served
        ),
        (
            Some((record.generation, record.attempts * 2)),
            Some(Serving::Serving),
            Some(1_000)
        ),
        "the entry serves at the record's tenure with a served count"
    );
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Healthy { full: true },
        "the completed restart's tick is release-ready"
    );
    world.entry(1).recovery = Recovery {
        kind: Some(RecoveryKind::Fresh),
        outcome: Some(RecoveryOutcome::Refused),
        ..Recovery::UNAVAILABLE
    };
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::RestartRefused),
        "a fresh refusal at the record's tenure"
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::RestartRefused))
    );
    assert!(gate.unreleased().any(|held| held.id == restart.id));
}

/// The park of a restart that refused a shard record no host can complete on states a refused restart, and the
/// gate reads it as one. A restart of host 1 on shard 1 is admitted and stands unreleased; its incarnation
/// refuses the record's named checkpoint, or its page cap, and parks ahead of any tenure. While the host's report
/// holds no entry of the shard the action grades `Inconclusive` and the gate waits. The park's entry is the one
/// the host's own builder makes (`host::recover::uncompletable_status`) for the record's shard and active volume
/// over the refused attempt: the role `owner`, no tenure, the kind `restart` and the outcome `refused`. Under it
/// the action grades `RestartRefused` and the gate halts. The same entry under another volume than the record's
/// active one is no entry of the action's shard, and the action grades `Inconclusive` again.
#[test]
fn the_park_of_a_restart_refused_on_a_record_no_host_can_complete_on_grades_as_a_refused_restart() {
    use crate::failover::restart::Check;
    use crate::host::agent::tests::parked_uncompletable;
    use crate::storage::page_coverage::{FenceRefused, FencingRefusal};
    let page_cap = Check::Coverage(FenceRefused::Fencing(FencingRefusal::PageCap));
    for check in [Check::Named, page_cap] {
        let mut world = solo();
        let mut gate = super::gate();
        let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        assert_eq!((action.host, action.shard.0), (host(1), shard(1)));
        world.later(1);
        world.unreported.push(shard(1));
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Inconclusive,
            "{check:?}: a report with no entry of the shard"
        );
        let waiting = tick(&mut gate, &mut world, Vec::new());
        assert_ne!(waiting.state, State::Halted, "{:?}", waiting.reason);

        let record = world.records[&shard(1)];
        let run = crate::host::link::tests::run(7);
        let parked = parked_uncompletable(&record, check.clone(), run);
        let entry = parked.entry.expect("the parked status carries an entry");
        assert_eq!(
            (
                entry.shard,
                entry.volume,
                entry.tenure,
                entry.recovery.age_us
            ),
            (record.shard, record.active, None, None),
            "{check:?}: the park's entry names the record's shard and active volume, no tenure and no age"
        );
        world.unreported.clear();
        world.later(1);
        world.entries.insert(shard(1), entry);
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Unhealthy(Reason::RestartRefused),
            "{check:?}: the park's entry for the record's shard and active volume"
        );
        let elsewhere = VolumeEntry {
            volume: VolumeId::new("vol-0b").unwrap(),
            ..entry
        };
        world.entries.insert(shard(1), elsewhere);
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Inconclusive,
            "{check:?}: the same entry under another volume than the record's active one"
        );
        world.entries.insert(shard(1), entry);
        let halted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (halted.state, halted.reason),
            (State::Halted, Some(Reason::RestartRefused)),
            "{check:?}"
        );
    }
}

#[test]
fn a_restart_parked_for_want_of_a_holder_grades_a_refused_restart_and_halts_the_gate() {
    use crate::failover::report::{Ended, Phase, RecoveryCheck, RecoveryKind, RecoveryNext};
    let mut world = solo();
    let mut gate = super::gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    assert_eq!((restart.host, restart.shard.0), (host(1), shard(1)));
    world.later(1);
    let record = world.records[&shard(1)];
    let parked = VolumeEntry {
        role: Some(RecordedRole::Owner),
        phase: Some(Phase::Parked),
        ended: Some(Ended::Refused),
        recovery: Recovery {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Unheld),
            next: Some(RecoveryNext::Hold),
            attempts: Some(1),
            age_us: None,
            ..Recovery::UNAVAILABLE
        },
        ..VolumeEntry::unobserved(record.active, shard(1))
    };
    world.entries.insert(shard(1), parked);
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::RestartRefused)
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::RestartRefused))
    );
    assert!(gate.unreleased().any(|held| held.id == restart.id));
    assert!(
        halted.admitted.is_empty(),
        "the halted tick admits no action"
    );
}

/// The target took the shard over at the tenure the transfer would have written, on a tick the gate did not read,
/// and then ran the lineage restart of its own bump: the one history whose record and target's entry read as a
/// completed transfer's. The owner never reported the action's exit, and that alone keeps the slot.
#[test]
fn a_transfer_whose_owner_never_took_the_request_stays_unverified_after_its_target_s_restart() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    let action = first.admitted[0];
    world.later(20);
    world.unread.push(shard(1));
    taken_over_by_target(&mut world);
    tick(&mut gate, &mut world, Vec::new());
    world.later(20);
    world.unread.clear();
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    record.standby = Some(host(2));
    record.checkpoint = Some(NamedCheckpoint {
        session: session_of(record.generation.get() as u32, record.attempts * 2),
        ..NamedCheckpoint::default()
    });
    let record = *record;
    let mut entry = serving_entry(&record);
    entry.recovery.kind = Some(crate::failover::report::RecoveryKind::Lineage);
    world.entries.insert(shard(1), entry);
    world.renew(host(3));
    tick(&mut gate, &mut world, Vec::new());
    let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [action.id]);
    world.later(10_001);
    let late = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (late.state, late.reason),
        (State::Halted, Some(Reason::ProgressUnverified))
    );
}

#[test]
fn a_rebuilt_row_s_owner_is_the_takeover_baseline_over_what_unrebuilt_ticks_read() {
    for (owner, halted) in [(2, true), (3, false)] {
        let mut world = World::new();
        let mut first = gate();
        let command = handoff(&world, 1, 7);
        let logged = tick(&mut first, &mut world, vec![command]).admitted[0];
        world.later(20);
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(owner);
        record.attempts += 1;
        record.standby = None;
        let mut restarted = Gate::new(bounds());
        tick(&mut restarted, &mut world, Vec::new());
        restarted.rebuild([logged], [], None, world.now_us).unwrap();
        world.later(1);
        let outcome = tick(&mut restarted, &mut world, Vec::new());
        let expected = match halted {
            true => (State::Halted, Some(Reason::Takeover)),
            false => (State::Verifying, None),
        };
        assert_eq!((outcome.state, outcome.reason), expected, "owner {owner}");
    }
}

/// A rebuild restores a row whose retry the accounting holds as replaced by that retry, and such a row sets no
/// takeover baseline: the retry's own restore set it. Here the gate verified the retry and then moved the shard by a
/// transfer of its own. The parent, logged after both, leaves the baseline where the gate's last tick read it, so
/// the next tick latches no takeover and the wave admits host 1's other shard.
#[test]
fn a_restored_row_that_its_accounted_retry_replaced_sets_no_takeover_baseline() {
    let (mut world, action, retry) = retried();
    let mut gate = Gate::new(bounds());
    gate.rebuild([retry], [], None, world.now_us).unwrap();
    world.later(20);
    world.complete(&retry);
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(NEW);
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    world.later(20);
    world.complete(&moved.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0, "the transfer verified");
    gate.rebuild([action], [], None, world.now_us).unwrap();
    assert_eq!(
        gate.unreleased().count(),
        0,
        "the retry replaces its parent"
    );
    world.later(1);
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(
        (started.state, started.reason, admitted_pairs(&started)),
        (State::Admitting, None, vec![(1, 5)])
    );
}

#[test]
fn a_rebuild_refuses_two_rows_of_one_shard_with_different_predecessors() {
    let mut world = World::new();
    let mut first = gate();
    let command = handoff(&world, 1, 7);
    let logged = tick(&mut first, &mut world, vec![command]).admitted[0];
    let other = Action {
        id: operation(8),
        shard: (logged.shard.0, logged.shard.1, logged.shard.2 + 1),
        ..logged
    };
    let mut restarted = Gate::new(bounds());
    assert_eq!(
        restarted.rebuild([logged, other], [], None, world.now_us),
        Err(RebuildError::Predecessor(shard(1)))
    );
}

#[test]
fn a_replayed_rebuild_of_a_row_whose_stamp_was_read_as_now_repeats_it() {
    let mut world = solo();
    let mut first = gate();
    let admitted = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]);
    let ahead = Action {
        admitted_us: world.now_us + 1_000_000,
        ..admitted.admitted[0]
    };
    let mut restarted = Gate::new(bounds());
    restarted.rebuild([ahead], [], None, world.now_us).unwrap();
    world.later(20);
    assert_eq!(restarted.rebuild([ahead], [], None, world.now_us), Ok(()));
    assert_eq!(restarted.unreleased().count(), 1);
}

pub(super) fn logged(world: &World, id: u8, at: u32) -> Action {
    let record = &world.records[&shard(at)];
    Action {
        id: operation(id),
        host: record.owner,
        shard: (record.shard, record.generation, record.attempts),
        volume: record.active,
        kind: ActionKind::Restart {
            release: 1,
            digest: NEW,
        },
        seen: Some(([1; 16], 1)),
        admitted_us: world.now_us,
        retry: 0,
        saved: record.checkpoint.is_some(),
    }
}

/// Rebuilds `log` into a gate with caps of two, starts release 1's color A, and returns each row's deliverability.
fn delivered(world: &mut World, log: Vec<Action>) -> Vec<Result<(), Reason>> {
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    gate.rebuild(log.clone(), [], None, world.now_us).unwrap();
    let started = tick(&mut gate, world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    let observation = world.observation();
    (log.iter())
        .map(|action| gate.deliverable(action.id, &observation))
        .collect()
}

#[test]
fn rebuilt_rows_that_share_a_host_or_pair_an_owner_with_its_standby_are_not_deliverable() {
    let mut world = World::new();
    let one = logged(&world, 7, 1);
    assert_eq!(delivered(&mut world, vec![one]), [Ok(())]);
    let shared = vec![one, logged(&world, 8, 5)];
    assert_eq!(
        delivered(&mut world, shared),
        [Err(Reason::Busy), Err(Reason::Canary)]
    );
    // Host 3 is shard 1's standby. A log's first row is the release's canary, so it reaches the pair exclusion with
    // the other row's host in flight, and the second row waits for the canary. The exclusion names the side of
    // shard 1's pair that is in flight beside the row's host: the standby for the row on host 1, the owner for the
    // row on host 3.
    let paired = vec![one, logged(&world, 8, 3)];
    assert_eq!(
        delivered(&mut world, paired),
        [Err(Reason::StandbyInFlight), Err(Reason::Canary)]
    );
    let reversed = vec![logged(&world, 8, 3), one];
    assert_eq!(
        delivered(&mut world, reversed),
        [Err(Reason::OwnerInFlight), Err(Reason::Canary)]
    );
}

#[test]
fn an_unreleased_action_is_deliverable_only_while_its_standby_evidence_and_the_gate_stand() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let id = first.admitted[0].id;
    let observation = world.observation();
    assert_eq!(gate.deliverable(id, &observation), Ok(()));
    world.unlisted.push(shard(1));
    let observation = world.observation();
    assert_eq!(gate.deliverable(id, &observation), Err(Reason::Enrolling));
    world.unlisted.clear();
    world.hosts.get_mut(&host(3)).unwrap().recovery = Gauge::known(1, 1);
    let observation = world.observation();
    assert_eq!(gate.deliverable(id, &observation), Err(Reason::Headroom));
    world.hosts.get_mut(&host(3)).unwrap().recovery = Gauge::known(0, 1);
    world.later(10_001);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(halted.state, State::Halted);
    let observation = world.observation();
    assert_eq!(gate.deliverable(id, &observation), Err(Reason::Halted));
    assert_eq!(
        gate.deliverable(operation(9), &observation),
        Err(Reason::Unknown)
    );
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, Reason); 7] = [
        (
            "store reads failed",
            |world| world.inputs.store = false,
            Reason::Store,
        ),
        (
            "a designation this tick",
            |world| world.inputs.designating = true,
            Reason::Enrolling,
        ),
        (
            "the record moved to a later tenure",
            |world| world.records.get_mut(&shard(1)).unwrap().attempts += 1,
            Reason::Moved,
        ),
        (
            "the record names another owner by no transfer of the gate",
            |world| world.records.get_mut(&shard(1)).unwrap().owner = host(2),
            Reason::Takeover,
        ),
        (
            "the record moved to another generation",
            |world| {
                let record = world.records.get_mut(&shard(1)).unwrap();
                record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
            },
            Reason::Moved,
        ),
        (
            "the authorization expired",
            |world| world.now_us += 50,
            Reason::Authorization,
        ),
        (
            "another host reports no build",
            |world| world.hosts.get_mut(&host(2)).unwrap().digest = None,
            Reason::Stale,
        ),
    ];
    for (name, spoil, reason) in cases {
        let mut world = solo();
        let mut gate = super::gate();
        let command = Command::Start {
            order: mint(),
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: NEW,
                until_us: world.now_us + 50,
            },
            release: release(1, NEW),
        };
        let first = tick(&mut gate, &mut world, vec![command]);
        let id = first.admitted[0].id;
        let observation = world.observation();
        assert_eq!(gate.deliverable(id, &observation), Ok(()), "{name}");
        spoil(&mut world);
        let observation = world.observation();
        assert_eq!(gate.deliverable(id, &observation), Err(reason), "{name}");
    }
    let mut world = solo();
    let row = logged(&world, 7, 1);
    let mut rebuilt = Gate::new(bounds());
    rebuilt.rebuild([row], [], None, world.now_us).unwrap();
    let observation = world.observation();
    assert_eq!(
        rebuilt.deliverable(row.id, &observation),
        Err(Reason::Authorization),
        "a rebuilt restart whose release no Start installed"
    );
}

/// `Gate::deliverable` checks the spoiled view before the next tick, while `gate.halt()` is still `None`.
#[test]
fn a_delivery_on_a_view_no_tick_read_is_refused_for_each_standing_halt_input_of_that_view() {
    type Spoil = fn(&mut World);
    const HELD: (ShardState, Option<Blocker>) = (ShardState::ReplacementHeld, None);
    const HOLDER: (ShardState, Option<Blocker>) =
        (ShardState::Protected, Some(Blocker::RecordedHolderHold));
    let cases: [(&str, Spoil, Result<(), Reason>); 14] = [
        (
            "a held replacement on another shard",
            |world| {
                world.states.insert(shard(2), HELD);
            },
            Err(Reason::ReplacementHeld),
        ),
        (
            "a correlated hold on another shard",
            |world| {
                let state = (ShardState::NoCandidate, Some(Blocker::CorrelatedHold));
                world.states.insert(shard(2), state);
            },
            Err(Reason::ReplacementHeld),
        ),
        (
            "a recorded-holder hold on the restart's shard",
            |world| {
                world.states.insert(shard(1), HOLDER);
            },
            Err(Reason::RestartRefused),
        ),
        (
            "a recorded-holder hold on another shard",
            |world| {
                world.states.insert(shard(2), HOLDER);
            },
            Ok(()),
        ),
        (
            "an owner change on another shard by no transfer of the gate",
            |world| world.records.get_mut(&shard(2)).unwrap().owner = host(4),
            Err(Reason::Takeover),
        ),
        (
            "an age equal to the progress bound",
            |world| world.later(9_999),
            Ok(()),
        ),
        (
            "an age past the progress bound",
            |world| world.later(10_000),
            Err(Reason::ProgressUnverified),
        ),
        (
            "a failed store read beside a held replacement",
            |world| {
                world.inputs.store = false;
                world.states.insert(shard(2), HELD);
            },
            Err(Reason::Store),
        ),
        (
            "an age past the progress bound beside a held replacement",
            |world| {
                world.later(10_000);
                world.states.insert(shard(2), HELD);
            },
            Err(Reason::ProgressUnverified),
        ),
        (
            "a held replacement beside the store alarm",
            |world| {
                world.inputs.store_alarm = true;
                world.states.insert(shard(2), HELD);
            },
            Err(Reason::ReplacementHeld),
        ),
        (
            "a held replacement beside a record at a later tenure",
            |world| {
                world.records.get_mut(&shard(1)).unwrap().attempts += 1;
                world.states.insert(shard(2), HELD);
            },
            Err(Reason::ReplacementHeld),
        ),
        (
            "a withdrawal by conflict on a host that reports the target digest",
            |world| {
                world.hosts.get_mut(&host(3)).unwrap().digest = Some(NEW);
                world.entry(3).withdrawal = Some(Withdrawal::Conflict);
            },
            Err(Reason::Withdrawal),
        ),
        (
            "the operator's zone hold beside the store alarm",
            |world| {
                world.inputs.operator = true;
                world.inputs.store_alarm = true;
            },
            Err(Reason::OperatorHold),
        ),
        (
            "the store alarm beside a record at a later tenure",
            |world| {
                world.inputs.store_alarm = true;
                world.records.get_mut(&shard(1)).unwrap().attempts += 1;
            },
            Err(Reason::StoreRegression),
        ),
    ];
    for (name, spoil, expected) in cases {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)], "{name}");
        let id = first.admitted[0].id;
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.deliverable(id, &world.observation()), Ok(()), "{name}");
        spoil(&mut world);
        let unticked = gate.deliverable(id, &world.observation());
        assert_eq!(unticked, expected, "{name}");
        assert_eq!(gate.halt(), None, "{name}");
    }
}

#[test]
fn a_delivery_of_a_transfer_on_a_view_no_tick_read_is_refused_past_the_progress_bound_behind_its_first_copy()
 {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let admitted = gate.tick(&world.observation(), vec![command]);
    assert_eq!(admitted_pairs(&admitted), [(1, 1)]);
    let transfer = admitted.admitted[0].id;
    world.later(500);
    assert_eq!(gate.deliverable(transfer, &world.observation()), Ok(()));
    world.later(10_000);
    assert_eq!(gate.deliverable(transfer, &world.observation()), Ok(()));
    world.later(1);
    let late = gate.deliverable(transfer, &world.observation());
    assert_eq!(late, Err(Reason::ProgressUnverified));
    assert_eq!(gate.halt(), None);
}

/// The gate holds release 1's canary, the restart of shard 1 on host 1, and the transfer of shard 2, both
/// unreleased. A view that no tick read completes the restart with full evidence and shows a held restart on shard 1.
/// A tick on that view watches the restart ahead of its grading and halts `RestartRefused`, and a delivery of the
/// transfer on that view reads the same watch: it is refused `RestartRefused` and latches nothing.
#[test]
fn a_delivery_on_a_view_no_tick_read_reads_a_blocker_against_the_row_that_view_completes() {
    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut gate = gate_with(2, 2);
    let commands = vec![start(A, release(1, NEW)), handoff(&world, 2, 7)];
    let first = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&first), [(2, 2), (1, 1)]);
    let (transfer, restart) = (first.admitted[0], first.admitted[1]);
    assert_eq!(gate.deliverable(transfer.id, &world.observation()), Ok(()));
    world.later(20);
    world.complete(&restart);
    let held = (ShardState::Protected, Some(Blocker::RestartHeld));
    world.states.insert(shard(1), held);
    let refused = gate.deliverable(transfer.id, &world.observation());
    assert_eq!(refused, Err(Reason::RestartRefused));
    assert_eq!(gate.halt(), None);
    assert_eq!(gate.unreleased().count(), 2);
    let halted = tick(&mut gate, &mut world, Vec::new());
    let restart_refused = (State::Halted, Some(Reason::RestartRefused));
    assert_eq!((halted.state, halted.reason), restart_refused);
}

#[test]
fn a_delivery_on_a_view_no_tick_read_grades_the_rows_on_that_view() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(10_001);
    let late = gate.deliverable(action.id, &world.observation());
    assert_eq!(late, Err(Reason::ProgressUnverified));
    let mut resumed_late = world.clone();
    resumed_late.entry(1).exit = exit(action.id, resumed());
    let waiting = gate.deliverable(action.id, &resumed_late.observation());
    assert_eq!(waiting, Ok(()), "the view shows the restart's first resume");
    let mut restarted = world.clone();
    restarted.complete(&action);
    let verified = gate.deliverable(action.id, &restarted.observation());
    assert_eq!(
        verified,
        Err(Reason::Moved),
        "the view verifies the restart"
    );
    assert_eq!(gate.halt(), None);

    let mut world = solo();
    let mut gate = super::gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    let retry = retried.admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, action.shard));
    assert_eq!(gate.deliverable(retry.id, &world.observation()), Ok(()));
    world.entry(1).exit = exit(retry.id, resumed());
    let twice = gate.deliverable(retry.id, &world.observation());
    assert_eq!(
        twice,
        Err(Reason::ResumedTwice),
        "the view shows the retry resumed"
    );
    assert_eq!(gate.halt(), None);
}

/// A delivery reads the build of the restart's own host, as the admission did: a host whose report names no build
/// takes no restart request, whether its report lost the build after the admission or a rebuilt gate restored the
/// row. Another host the gate restarts is still exempt, so the second restored row is refused as the first row's
/// canary leaves it and not for the first host's build.
#[test]
fn a_restart_is_deliverable_only_while_its_own_host_reports_its_build() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let id = first.admitted[0].id;
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
    world.hosts.get_mut(&host(1)).unwrap().digest = None;
    assert_eq!(
        gate.deliverable(id, &world.observation()),
        Err(Reason::Stale),
        "the host's report lost its build after the admission"
    );
    let mut world = World::new();
    world.hosts.get_mut(&host(1)).unwrap().digest = None;
    let restored = vec![logged(&world, 7, 1), logged(&world, 8, 2)];
    assert_eq!(
        delivered(&mut world, restored),
        [Err(Reason::Stale), Err(Reason::Canary)],
        "a rebuilt gate restored a row for a host that reports no build"
    );
}

pub(super) fn only_color_a(id: u64) -> Command {
    let mut only = release(id, NEW);
    only.colors = vec![A];
    start(A, only)
}

#[test]
fn an_unread_last_shard_of_an_unfinished_wave_still_latches_a_takeover_elsewhere() {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![only_color_a(1)]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.inputs.control_plane = false;
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(held.reason, Some(Reason::ControlPlane));
    world.later(20);
    world.unread.extend([shard(2), shard(5)]);
    world.records.get_mut(&shard(3)).unwrap().owner = host(4);
    let taken = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (taken.state, taken.reason),
        (State::Halted, Some(Reason::Takeover))
    );
}

#[test]
fn a_finished_release_stays_done_when_a_shard_moves_onto_one_of_its_hosts() {
    let mut world = World::new();
    let mut gate = gate();
    run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    world.later(20);
    run_to_done(&mut gate, &mut world, start(B, release(1, NEW)));
    world.later(20);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    for _ in 0..3 {
        world.later(20);
        let after = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (after.state, gate.halt(), after.admitted),
            (State::Done, None, vec![])
        );
        let observation = world.observation();
        assert!(!gate.flight(&observation).hosts.contains(&host(3)));
    }
}

#[test]
fn an_earlier_color_that_gains_a_shard_after_it_finished_lets_the_next_color_start() {
    let mut world = World::new();
    let mut gate = gate();
    run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    world.later(20);
    let command = handoff(&world, 4, 7);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(4, 4)]);
    world.later(20);
    world.complete(&moved.admitted[0]);
    world.records.get_mut(&shard(4)).unwrap().standby = Some(host(3));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    world.later(20);
    let order = run_to_done(&mut gate, &mut world, start(B, release(1, NEW)));
    assert_eq!(order.first(), Some(&(3, 3)));
}

fn receipt_id(n: usize) -> ExitOperation {
    let mut bytes = [0xA0; 16];
    bytes[..8].copy_from_slice(&(n as u64 + 1).to_be_bytes());
    ExitOperation::new(bytes).unwrap()
}

fn receipt_command(world: &World, n: usize) -> Command {
    let record = &world.records[&shard(1)];
    Command::Handoff {
        id: receipt_id(n),
        shard: shard(1),
        generation: record.generation,
        attempts: record.attempts,
    }
}

fn receipts(count: usize) -> (World, Gate, Action) {
    let mut world = World::new();
    let mut gate = gate();
    let mut first = None;
    for n in 0..count {
        let abandon = Command::Abandon { id: receipt_id(n) };
        let commands = vec![receipt_command(&world, n), abandon];
        let outcome = tick(&mut gate, &mut world, commands);
        let [Decision::Admitted(action), Decision::Accepted] = outcome.decisions[..] else {
            panic!("handoff {n}: {:?}", outcome.decisions);
        };
        first.get_or_insert(action);
    }
    (world, gate, first.expect("a count above zero"))
}

/// A gate keeps each handoff's receipt for its life, and holds at most `MAX_HOSTS` of them: once that many
/// handoffs were admitted, a handoff under a new id is refused, while a replay of a held id still answers its first
/// action and admits nothing.
#[test]
fn a_gate_at_its_bound_of_handoff_receipts_refuses_a_new_handoff_and_answers_a_replay() {
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let (mut world, mut gate, first) = receipts(MAX_HOSTS);
    let commands = vec![
        receipt_command(&world, MAX_HOSTS),
        receipt_command(&world, 0),
    ];
    let full = tick(&mut gate, &mut world, commands);
    assert_eq!(
        full.decisions,
        [
            Decision::Refused(Reason::Receipts),
            Decision::Admitted(first)
        ]
    );
    assert_eq!(full.admitted, []);
}

#[test]
fn a_rebuild_adds_no_handoff_receipt_past_the_bound() {
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let (mut world, below, first) = receipts(MAX_HOSTS - 1);
    let mut full = below.clone();
    let abandon = Command::Abandon {
        id: receipt_id(MAX_HOSTS - 1),
    };
    let last = vec![receipt_command(&world, MAX_HOSTS - 1), abandon];
    let taken = tick(&mut full, &mut world, last);
    assert!(
        matches!(
            taken.decisions[..],
            [Decision::Admitted(_), Decision::Accepted]
        ),
        "one more handoff, admitted and abandoned, brings the second gate to the bound: {:?}",
        taken.decisions
    );
    let rows = [
        ("one below the bound", below.clone(), MAX_HOSTS - 1, Ok(())),
        ("the bound", full, MAX_HOSTS, Err(RebuildError::Length)),
    ];
    for (name, mut gate, held, answer) in rows {
        let copy = gate.rebuild([first], [], None, world.now_us);
        assert_eq!(
            (copy, gate.rebuilt()),
            (Ok(()), true),
            "{name}: the state is a gate with {held} receipts, and a log row that repeats one adds none"
        );
        let new = Action {
            id: receipt_id(MAX_HOSTS),
            ..first
        };
        let added = gate.rebuild([new], [], None, world.now_us);
        assert_eq!(
            (added, gate.rebuilt()),
            (answer, answer.is_ok()),
            "{name}: the command is a rebuild whose log holds one handoff under an id the gate lacks"
        );
    }
    let mut gate = below;
    let two = [MAX_HOSTS, MAX_HOSTS + 1].map(|n| Action {
        id: receipt_id(n),
        ..first
    });
    let added = gate.rebuild(two, [], None, world.now_us);
    assert_eq!(
        (added, gate.rebuilt(), gate.unreleased().count()),
        (Err(RebuildError::Length), false, 0),
        "one below the bound, a log with two handoffs under ids the gate lacks is refused, and neither \
         is left unreleased"
    );
    let copies = [MAX_HOSTS, MAX_HOSTS + 1].map(|n| receipt_command(&world, n));
    let asked = tick(&mut gate, &mut world, copies.to_vec());
    assert_eq!(
        asked.decisions,
        [Decision::Refused(Reason::Rebuilding); 2],
        "a handoff command under each of the two ids: the gate holds a receipt of neither, so each is \
         a new handoff, which the rebuild wait refuses"
    );
}

#[test]
fn a_gate_that_holds_one_unreleased_action_a_zone_host_admits_no_further_action() {
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let mut world = World::new();
    world.records.remove(&shard(5));
    let restart = |n: usize| Action {
        id: receipt_id(n),
        kind: ActionKind::Restart {
            release: n as u64 + 1,
            digest: NEW,
        },
        ..logged(&world, 1, 1)
    };
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    let restored = gate.rebuild((0..MAX_HOSTS).map(restart), [], None, world.now_us);
    assert_eq!(
        (restored, gate.unreleased().count()),
        (Ok(()), MAX_HOSTS),
        "a rebuild restores one restart of shard 1 on host 1 for each of {MAX_HOSTS} releases, the most \
         unreleased actions a rebuild takes"
    );
    world.later(1);
    let command = handoff(&world, 2, 8);
    let asked = gate.tick(&world.observation(), vec![command]);
    let mut successor = Gate::new(bounds());
    let log: Vec<Action> = gate.unreleased().copied().collect();
    let handed = successor.rebuild(log, [], None, world.now_us);
    assert_eq!(
        (asked.decisions, gate.unreleased().count(), handed),
        (vec![Decision::Refused(Reason::HostCap)], MAX_HOSTS, Ok(())),
        "a handoff of shard 2 from host 2, with the flight at one host under a host cap of two: the gate \
         admits no action beside {MAX_HOSTS} unreleased ones, so a successor's rebuild takes its log"
    );

    let mut world = World::new();
    world.records.remove(&shard(5));
    let row = logged(&world, 1, 1);
    let restart = |n: usize| Action {
        id: receipt_id(n),
        kind: ActionKind::Restart {
            release: n as u64 + 1,
            digest: NEW,
        },
        ..row
    };
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    let below = gate.rebuild((1..MAX_HOSTS).map(restart), [], None, world.now_us);
    assert_eq!((below, gate.unreleased().count()), (Ok(()), MAX_HOSTS - 1));
    world.later(1);
    let command = handoff(&world, 2, 8);
    let asked = gate.tick(&world.observation(), vec![command]);
    let mut successor = Gate::new(bounds());
    let log: Vec<Action> = gate.unreleased().copied().collect();
    let handed = successor.rebuild(log, [], None, world.now_us);
    assert_eq!(
        (pairs(&asked.admitted), gate.unreleased().count(), handed),
        (vec![(2, 2)], MAX_HOSTS, Ok(())),
        "one below the bound the same handoff is admitted as the gate's last unreleased action, and a \
         successor's rebuild takes the log of {MAX_HOSTS} rows"
    );
}

#[test]
fn a_handoff_replay_answers_its_first_decision_and_another_shard_under_its_id_is_refused() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command.clone()]);
    let action = first.admitted[0];
    world.later(1);
    let reused = handoff(&world, 2, 7);
    let replayed = tick(&mut gate, &mut world, vec![reused, command.clone()]);
    assert_eq!(
        replayed.decisions,
        [
            Decision::Refused(Reason::Unknown),
            Decision::Admitted(action)
        ]
    );
    assert_eq!(replayed.admitted, []);
    world.later(20);
    world.complete(&action);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    world.later(20);
    tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    world.later(20);
    let late = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(late.decisions, [Decision::Admitted(action)]);
}

#[test]
fn an_abandon_of_a_replaced_action_abandons_its_retry() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(101);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(retried.admitted.len(), 1);
    world.later(1);
    let abandoned = tick(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: action.id }],
    );
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(gate.unreleased().count(), 0);
}

/// A retry that resumed in place stays unreleased under its `ResumedTwice` halt, so a `Resume` latches the halt again
/// and a `Rollback` of another release id is refused until an `Abandon` releases the retry.
#[test]
fn a_retry_that_resumed_in_place_refuses_a_rollback_of_another_release_until_it_is_abandoned() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(retry.id, resumed());
    let halted = Some(Reason::ResumedTwice);
    let latched = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((latched.state, latched.reason), (State::Halted, halted));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(
        (resumed.state, resumed.reason, gate.halt()),
        (State::Halted, halted, halted)
    );
    let mut waiting = Gate::succeeding(bounds(), &gate);
    let again = tick(&mut waiting, &mut world.clone(), vec![resumption()]);
    assert_eq!(
        (again.decisions, waiting.halt(), waiting.rebuilt()),
        (vec![Decision::Accepted], halted, false),
        "a resume in the rebuild wait of a reopen reads the retry's second resume and latches the halt again"
    );
    let commands = vec![Command::Abandon { id: retry.id }, resumption()];
    let ended = tick(&mut waiting, &mut world.clone(), commands);
    assert_eq!(
        (ended.decisions, waiting.halt()),
        (vec![Decision::Accepted; 2], None),
        "behind an abandon of the retry one resume ends the halt in the rebuild wait"
    );
    world.later(1);
    let rollback = Command::Rollback {
        order: mint(),
        release: release(2, OLD),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: OLD,
            until_us: u64::MAX,
        },
    };
    let busy = tick(&mut gate, &mut world, vec![rollback.clone()]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    assert_eq!((busy.state, busy.reason), (State::Halted, halted));
    let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [retry.id]);
    world.later(1);
    let commands = vec![Command::Abandon { id: retry.id }, anew(rollback)];
    let cleared = tick(&mut gate, &mut world, commands);
    assert_eq!(cleared.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(gate.halt(), None);
    let releases: Vec<_> = cleared.admitted.iter().map(Action::release).collect();
    assert_eq!(releases, [Some(2)]);
}

#[test]
fn a_canary_whose_shard_moved_before_full_evidence_holds_the_wave_as_moved() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(basic.reason, Some(Reason::Canary));
    world.later(20);
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    world.later(20);
    world.complete(&moved.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    world.later(20);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, held.admitted),
        (State::Held, Some(Reason::Moved), vec![])
    );
}

/// [`Gate::watchable`] names the shard of each unreleased action and of each restart that holds basic evidence
/// without full evidence. A restart that read full evidence names none, and neither does a verified transfer,
/// with full evidence or without: its row stays for the gate's life as its command's receipt. The iterator's upper
/// size bound counts that row too: it is the number of rows the gate holds.
#[test]
fn the_watchable_shards_are_those_of_unreleased_actions_and_of_restarts_short_of_full_evidence() {
    let watchable = |gate: &Gate| -> Vec<u32> { gate.watchable().map(|at| at.get()).collect() };
    let mut world = solo();
    let mut gate = gate();
    assert!(watchable(&gate).is_empty(), "a gate that holds no action");
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    assert_eq!(watchable(&gate), [1], "an unreleased restart");
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(
        watchable(&gate),
        [1],
        "a restart that holds basic evidence without full evidence"
    );
    world.later(20);
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 1)]);
    assert_eq!(
        watchable(&gate),
        [1, 1],
        "that restart and an unreleased transfer of its shard"
    );
    world.later(20);
    world.complete(&moved.admitted[0]);
    let record = world.records.get_mut(&shard(1)).unwrap();
    (record.standby, record.checkpoint) = (Some(host(2)), None);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(
        watchable(&gate),
        [1],
        "a transfer verified without full evidence names no shard"
    );
    assert_eq!(
        gate.watchable().size_hint().1,
        Some(2),
        "the set's upper bound is the gate's two rows, which the deploy phase reads (PASS-SHARE)"
    );

    let mut world = solo();
    let mut gate = super::gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let full = tick(&mut gate, &mut world, Vec::new());
    let next: Vec<u32> = (full.admitted.iter())
        .map(|action| action.shard.0.get())
        .collect();
    assert!(!next.contains(&1), "{full:?}");
    assert_eq!(
        watchable(&gate),
        next,
        "a restart that read full evidence names no shard"
    );
}

/// The canary check reads a canary whose shard has no record on a tick with whole store reads as moved, as a
/// delivery and a retry read an absent record: the wave holds `Moved`, with its hold alarm running, where a canary
/// that stands waits. The record is absent as a listed shard with no record and as a shard the view does not list.
/// A tick whose store reads are not whole holds `Store` ahead of this check, so the store input stays set here.
/// Once the record stands again the wave waits on the canary as before.
#[test]
fn a_canary_whose_shard_record_is_absent_before_full_evidence_holds_the_wave_as_moved() {
    for listed in [true, false] {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        world.later(20);
        world.complete(&first.admitted[0]);
        world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
        let waiting = (State::Verifying, Some(Reason::Canary), vec![]);
        let basic = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((basic.state, basic.reason, basic.admitted), waiting);
        world.later(20);
        let record = world.records[&shard(1)];
        if listed {
            world.unread.push(shard(1));
        } else {
            world.records.remove(&shard(1));
        }
        let absent = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (absent.state, absent.reason, absent.admitted),
            (State::Held, Some(Reason::Moved), vec![]),
            "listed: {listed}"
        );
        world.later(20);
        world.unread.clear();
        world.records.insert(shard(1), record);
        let back = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((back.state, back.reason, back.admitted), waiting);
    }
}

#[test]
fn an_unobserved_tick_names_the_halt_the_rebuild_wait_or_the_store_and_runs_the_hold_alarm() {
    let mut unbuilt = Gate::new(bounds());
    let waiting = unbuilt.unobserved(1_000);
    assert_eq!(
        (waiting.state, waiting.reason),
        (State::Held, Some(Reason::Rebuilding))
    );
    let mut gate = gate();
    let first = gate.unobserved(1_000);
    assert_eq!(
        (first.state, first.reason, first.hold_alarm),
        (State::Held, Some(Reason::Store), false)
    );
    assert_eq!(first.decisions, []);
    let late = gate.unobserved(1_000 + 5_000);
    assert!(late.hold_alarm);
    let mut world = solo();
    world.now_us = 7_000;
    let idle = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((idle.state, idle.hold_alarm), (State::Idle, false));
    let again = gate.unobserved(8_000);
    assert_eq!((again.state, again.hold_alarm), (State::Held, false));
    let longer = gate.unobserved(8_000 + 4_999);
    assert!(!longer.hold_alarm);
    let past = gate.unobserved(8_000 + 5_000);
    assert!(past.hold_alarm);
    let mut world = solo();
    let mut halted = super::gate();
    tick(&mut halted, &mut world, vec![start(A, release(1, NEW))]);
    world.later(10_001);
    tick(&mut halted, &mut world, Vec::new());
    let outcome = halted.unobserved(world.now_us);
    assert_eq!(
        (outcome.state, outcome.reason, outcome.hold_alarm),
        (State::Halted, Some(Reason::ProgressUnverified), false)
    );
}

#[test]
fn a_rebuild_refuses_a_log_longer_than_one_row_per_zone_host() {
    let world = World::new();
    let row = |at: usize| Action {
        id: ExitOperation::new((at as u128 + 1).to_be_bytes()).unwrap(),
        ..logged(&world, 7, 1)
    };
    let max = crate::failover::zone_loop::directory::MAX_HOSTS;
    let mut restarted = Gate::new(bounds());
    let refused = restarted.rebuild((0..=max).map(row), [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Length));
    // The bound counts the log's rows, so copies of one row, which add no action, are refused past it too.
    let copies = |rows: usize| {
        let mut restarted = Gate::new(bounds());
        let rebuilt = restarted.rebuild(std::iter::repeat_n(row(0), rows), [], None, world.now_us);
        (rebuilt, restarted.unreleased().count())
    };
    assert_eq!(copies(4 * max), (Ok(()), 1));
    assert_eq!(copies(4 * max + 1), (Err(RebuildError::Length), 0));
}

#[test]
fn a_host_between_its_shards_keeps_its_slot_against_the_other_host_of_its_color() {
    let mut world = World::new();
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let spaced = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(
        (spaced.state, spaced.reason, admitted_pairs(&spaced)),
        (State::Verifying, Some(Reason::Spacing), vec![])
    );
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).hosts, [host(1)]);
}

/// A host of the running color that read finished holds a slot only for a shard with an admitted action at the
/// record's generation. With a host cap of one, host 1 holds full evidence for both its shards and host 2 stands
/// between its two shards when shard 3 flips onto host 1. The gained shard charges host 1 no slot: host 2 takes its
/// second shard once its spacing has passed, the gained shard's restart then takes the slot at its admission, and
/// the color reads done on its full evidence.
#[test]
fn a_finished_host_of_the_running_color_that_gains_a_shard_holds_no_slot_before_that_shard_s_restart()
 {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut gate = spaced_gate();
    let mut order: Vec<Action> = Vec::new();
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![start(A, release(1, NEW))];
    while order.len() < 3 {
        world.later(300);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        pending.extend(outcome.admitted.iter().copied());
        order.extend(outcome.admitted);
    }
    assert_eq!(pairs(&order), [(1, 1), (1, 5), (2, 2)]);
    world.later(20);
    world.complete(&order[2]);
    let mut gained = world.records[&shard(3)];
    gained.owner = host(1);
    gained.standby = Some(host(4));
    gained.generation = ShardGeneration::new(gained.generation.get() + 1).unwrap();
    gained.attempts = 1;
    world.put(gained);
    let taken = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (taken.state, taken.reason),
        (State::Halted, Some(Reason::Takeover)),
        "the flip is an owner change no transfer of the gate explains"
    );
    world.later(20);
    let renewed = Command::Start {
        order: mint(),
        release: release(1, NEW),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: 2_000_000_000,
        },
    };
    let resumed = tick(&mut gate, &mut world, vec![resumption(), anew(renewed)]);
    assert_eq!(
        resumed.decisions,
        [Decision::Accepted, Decision::Accepted],
        "a start of the installed release under a new authorization keeps host 1 finished"
    );
    assert_eq!(
        (resumed.state, resumed.reason, resumed.admitted.len()),
        (State::Verifying, Some(Reason::Spacing), 0)
    );
    world.later(1_000);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (second.state, second.reason, admitted_pairs(&second)),
        (State::Admitting, None, vec![(2, 6)])
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(2)]);
    world.later(20);
    world.complete(&second.admitted[0]);
    let rest = run_every(&mut gate, &mut world, start(A, release(1, NEW)), 20);
    assert_eq!(pairs(&rest), [(1, 3)]);
}

/// Flips `at`'s record onto `owner` with `standby` named, at the first tenure of the next generation: an owner
/// change that no transfer of the gate explains. The gate halts on it as a takeover, and the `Resume` of the next
/// tick, whose outcome this returns, clears the halt.
fn gained_and_resumed(
    gate: &mut Gate,
    world: &mut World,
    at: u32,
    owner: u64,
    standby: u64,
) -> TickOutcome {
    let mut gained = world.records[&shard(at)];
    gained.owner = host(owner);
    gained.standby = Some(host(standby));
    gained.generation = ShardGeneration::new(gained.generation.get() + 1).unwrap();
    gained.attempts = 1;
    world.put(gained);
    let taken = tick(gate, world, Vec::new());
    assert_eq!(
        (taken.state, taken.reason),
        (State::Halted, Some(Reason::Takeover))
    );
    world.later(20);
    let resumed = tick(gate, world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    resumed
}

/// A wave of color A with both caps at one in which host 1 read finished on full evidence for shards 1 and 5, shard 3
/// then flipped onto it, host 2 read finished on full evidence for shard 2, and the gate admitted shard 3's restart:
/// the world, the gate and that restart, unreleased.
fn restart_of_a_shard_a_finished_host_gained() -> (World, Gate, Action) {
    let mut world = World::new();
    let mut gate = gate();
    let mut admitted = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted;
    for next in [(1, 5), (2, 2)] {
        world.later(20);
        world.complete(&admitted[0]);
        admitted = tick(&mut gate, &mut world, Vec::new()).admitted;
        assert_eq!(pairs(&admitted), [next]);
    }
    world.later(20);
    let resumed = gained_and_resumed(&mut gate, &mut world, 3, 1, 4);
    assert_eq!(
        (resumed.reason, admitted_pairs(&resumed)),
        (Some(Reason::HostCap), vec![]),
        "host 2's unreleased restart holds the one slot"
    );
    world.later(20);
    world.complete(&admitted[0]);
    let restart = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&restart), [(1, 3)]);
    (world, gate, restart.admitted[0])
}

/// A shard that a finished host gained holds no slot once its restart read evidence at the record's generation,
/// basic evidence included: the verified restart answers for the shard. Shard 3's restart on host 1 reads basic
/// evidence, which leaves the color undone and host 1 out of the flight, so when shard 4 flips onto host 2 the gate
/// admits its restart.
#[test]
fn a_verified_restart_of_a_shard_a_finished_host_gained_holds_no_slot() {
    let (mut world, mut gate, restart) = restart_of_a_shard_a_finished_host_gained();
    world.later(20);
    world.complete(&restart);
    world.records.get_mut(&shard(3)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (basic.state, basic.reason, gate.unreleased().count()),
        (State::Verifying, None, 0),
        "basic evidence released shard 3's restart and left the color undone"
    );
    assert_eq!(gate.flight(&world.observation()).hosts, []);
    world.later(20);
    let resumed = gained_and_resumed(&mut gate, &mut world, 4, 2, 3);
    assert_eq!(
        (resumed.state, resumed.reason, admitted_pairs(&resumed)),
        (State::Admitting, None, vec![(2, 4)])
    );
}

/// A shard that a finished host gained holds the host's slot from the admission of its restart, an abandoned one
/// included: the action at the record's generation answers for the shard, whatever the host read before. With
/// shard 3's restart abandoned, host 1 holds no unreleased action and stays in the flight, so when shard 4 flips onto
/// host 2 the host cap of one refuses its restart.
#[test]
fn an_abandoned_restart_of_a_shard_a_finished_host_gained_holds_the_host_s_slot() {
    let (mut world, mut gate, restart) = restart_of_a_shard_a_finished_host_gained();
    world.later(20);
    let commands = vec![Command::Abandon { id: restart.id }];
    let abandoned = tick(&mut gate, &mut world, commands);
    assert_eq!(
        (abandoned.decisions, gate.unreleased().count()),
        (vec![Decision::Accepted], 0)
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(1)]);
    world.later(20);
    let resumed = gained_and_resumed(&mut gate, &mut world, 4, 2, 3);
    assert_eq!(
        (resumed.reason, admitted_pairs(&resumed)),
        (Some(Reason::HostCap), vec![])
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(1)]);
}

/// A shard whose only evidence is basic evidence of another generation holds no slot before its next restart, and a
/// host reads finished on it. Host 1 holds full evidence for shard 1 and basic evidence for shard 5 when shard 5
/// flips to its next generation on host 1. Inside host 1's spacing the gate admits host 2's restart under a host
/// cap of one, so host 1 holds no slot. Host 1 read finished on that tick: shard 3, which then flips onto it, holds
/// no slot either, and the flight holds host 2 alone.
#[test]
fn a_host_that_reads_finished_on_evidence_of_another_generation_holds_no_slot_for_a_shard_it_gains()
{
    let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(1_000);
    flip_on_its_owner(&mut world, 5);
    let flipped = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (flipped.state, flipped.reason, admitted_pairs(&flipped)),
        (State::Admitting, None, vec![(2, 2)]),
        "shard 5 holds evidence of its earlier generation alone and no restart at its new one"
    );
    world.later(20);
    let resumed = gained_and_resumed(&mut gate, &mut world, 3, 1, 4);
    assert_eq!(
        (resumed.reason, admitted_pairs(&resumed)),
        (Some(Reason::Spacing), vec![])
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(2)]);
}

/// A host reads finished only under a wave of its own color. A rebuilt gate holds a restart of release 1 on host 3,
/// of color B, which reads full evidence while the wave of color A runs to done. Host 3 is recorded under that
/// wave on no tick, so shard 4, which then flips onto it, holds its slot once the wave of color B is installed, on
/// a tick that a zone hold keeps from admitting.
#[test]
fn a_host_reads_finished_only_under_a_wave_of_its_own_color() {
    let mut world = World::new();
    let restored = logged(&world, 7, 3);
    assert_eq!(world.hosts[&restored.host].placement.color, B);
    let mut gate = Gate::new(bounds());
    gate.rebuild([restored], [], None, world.now_us).unwrap();
    world.later(20);
    world.complete(&restored);
    let order = run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    assert_eq!(order, [(1, 1), (1, 5), (2, 2)]);
    world.later(20);
    gained_and_resumed(&mut gate, &mut world, 4, 3, 2);
    world.later(20);
    world.inputs.hosts = true;
    let held = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(
        (held.decisions, held.state, held.reason),
        (vec![Decision::Accepted], State::Held, Some(Reason::Hosts))
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(3)]);
}

/// A `Start` of another release id starts an empty set of finished hosts. Release 1 runs color A to done, so hosts 1
/// and 2 read finished under it. Under release 2 host 1 stands between its two shards, inside its spacing, and
/// shard 5 holds its slot as on a host that has not read finished: host 2 is not admitted beside it.
#[test]
fn a_start_of_another_release_takes_no_finished_host_from_the_release_before_it() {
    let mut world = World::new();
    let mut gate = spaced_gate();
    let order = run_every(&mut gate, &mut world, start(A, release(1, NEW)), 1_000);
    assert_eq!(pairs(&order), [(1, 1), (1, 5), (2, 2)]);
    world.later(1_000);
    let first = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(
        (first.decisions.as_slice(), admitted_pairs(&first)),
        ([Decision::Accepted].as_slice(), vec![(1, 1)])
    );
    world.later(20);
    world.complete(&first.admitted[0]);
    let spaced = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (spaced.state, spaced.reason, admitted_pairs(&spaced)),
        (State::Verifying, Some(Reason::Spacing), vec![])
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(1)]);
}

/// A host reads finished only on a tick where it holds no unreleased action. Host 1 owns three shards. A tick with
/// whole store reads that holds none of their records, each shard listed with no record, with its second restart
/// unreleased, records nothing, so host 1 keeps its slot between its second and third shard and host 2 is not
/// admitted beside it. A tick that could not read a record holds `Store` and records no host.
#[test]
fn a_host_with_an_unreleased_action_does_not_read_finished_on_a_tick_that_reads_none_of_its_records()
 {
    let mut world = World::new();
    world.put(shard_record(7, 1, Some(3)));
    let mut gate = spaced_gate();
    let mut order: Vec<Action> = Vec::new();
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![start(A, release(1, NEW))];
    while order.len() < 2 {
        world.later(300);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        pending.extend(outcome.admitted.iter().copied());
        order.extend(outcome.admitted);
    }
    assert_eq!(pairs(&order), [(1, 1), (1, 5)]);
    world.later(20);
    world.unread = vec![shard(1), shard(5), shard(7)];
    tick(&mut gate, &mut world, Vec::new());
    world.unread.clear();
    world.later(20);
    world.complete(&order[1]);
    let spaced = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (spaced.state, spaced.reason, admitted_pairs(&spaced)),
        (State::Verifying, Some(Reason::Spacing), vec![])
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(1)]);
}

/// A host with an unreleased action reads finished on no tick whose records are all read. Host 1 holds full evidence
/// for shard 1 and an unreleased restart of shard 5 when shard 5 moves onto host 4 and back, each move a takeover
/// that a `Resume` clears. On the ticks between the moves host 1 owns shard 1 alone, and its unreleased restart
/// keeps it from reading finished. After an `Abandon` of that restart shard 5 holds no evidence at its new tenure,
/// so it holds host 1's slot.
#[test]
fn a_host_whose_unreleased_action_s_shard_moves_away_and_back_does_not_read_finished_between_the_moves()
 {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(20);
    world.complete(&first);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    for (owner, standby) in [(4, 1), (1, 4)] {
        world.later(1);
        let mut moved = world.records[&shard(5)];
        moved.owner = host(owner);
        moved.standby = Some(host(standby));
        moved.generation = ShardGeneration::new(moved.generation.get() + 1).unwrap();
        moved.attempts = 1;
        world.put(moved);
        let taken = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (taken.state, taken.reason),
            (State::Halted, Some(Reason::Takeover))
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_ne!(resumed.state, State::Halted);
        assert_eq!(admitted_pairs(&resumed), []);
        world.later(1);
        let between = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&between), []);
        assert_eq!(gate.unreleased().count(), 1);
    }
    world.later(1);
    world.inputs.hosts = true;
    let abandon = Command::Abandon {
        id: second.admitted[0].id,
    };
    let held = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (held.state, held.reason, admitted_pairs(&held)),
        (State::Held, Some(Reason::Hosts), vec![])
    );
    assert_eq!(gate.unreleased().count(), 0);
    assert_eq!(gate.flight(&world.observation()).hosts, [host(1)]);
}

/// A host reads finished only once it holds a verified action of the release. Host 2 owns no shard when the wave
/// starts and gains two. It is no finished host: after its first restart it keeps its slot for its second shard, as
/// a host that owned both from the start does.
#[test]
fn a_host_that_owned_no_shard_and_gains_two_keeps_its_slot_between_them() {
    let mut world = World::new();
    world.records.remove(&shard(2));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(1);
    for (at, standby) in [(3, 4), (4, 3)] {
        let mut gained = world.records[&shard(at)];
        gained.owner = host(2);
        gained.standby = Some(host(standby));
        gained.generation = ShardGeneration::new(gained.generation.get() + 1).unwrap();
        gained.attempts = 1;
        world.put(gained);
    }
    let taken = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (taken.state, taken.reason),
        (State::Halted, Some(Reason::Takeover))
    );
    world.later(1);
    tick(&mut gate, &mut world, vec![resumption()]);
    let mut order: Vec<Action> = Vec::new();
    let mut pending = vec![first];
    while order.len() < 2 {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, Vec::new());
        pending.extend(outcome.admitted.iter().copied());
        order.extend(outcome.admitted);
    }
    assert_eq!(pairs(&order), [(1, 5), (2, 3)]);
    world.later(20);
    world.complete(&order[1]);
    world.inputs.hosts = true;
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, held.admitted.len()),
        (State::Held, Some(Reason::Hosts), 0)
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(2)]);
}

#[test]
fn a_transfer_explains_no_owner_change_from_a_later_tenure_than_its_own() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    let restarted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (restarted.state, restarted.reason),
        (State::Verifying, None)
    );
    world.later(1);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = Some(host(2));
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    let taken = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (taken.state, taken.reason),
        (State::Halted, Some(Reason::Takeover))
    );
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn a_rebuild_refuses_one_release_toward_two_digests_a_second_owner_of_one_tenure_and_a_stamp_below_the_accounted_one()
 {
    let mut world = World::new();
    let one = logged(&world, 7, 1);
    let rebound = Action {
        kind: ActionKind::Restart {
            release: 1,
            digest: OLD,
        },
        ..logged(&world, 8, 2)
    };
    let mut restarted = Gate::new(bounds());
    assert_eq!(
        restarted.rebuild([one, rebound], [], None, world.now_us),
        Err(RebuildError::Release(1))
    );
    let other = Action {
        kind: ActionKind::Restart {
            release: 2,
            digest: OLD,
        },
        ..rebound
    };
    let mut two = Gate::new(bounds());
    assert_eq!(two.rebuild([one, other], [], None, world.now_us), Ok(()));
    assert_eq!(two.unreleased().count(), 2);
    let elsewhere = Action {
        id: operation(8),
        host: host(2),
        ..one
    };
    assert_eq!(
        restarted.rebuild([one, elsewhere], [], None, world.now_us),
        Err(RebuildError::Predecessor(shard(1)))
    );
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let admitted = tick(&mut gate, &mut world, vec![command]).admitted[0];
    let later = Action {
        id: operation(8),
        shard: (admitted.shard.0, admitted.shard.1, admitted.shard.2 + 1),
        ..admitted
    };
    assert_eq!(
        gate.rebuild([later], [], None, world.now_us),
        Err(RebuildError::Predecessor(shard(1)))
    );
    gate.rebuild([], [], None, world.now_us).unwrap();
    let earlier = Action {
        admitted_us: admitted.admitted_us - 1,
        ..admitted
    };
    assert_eq!(
        gate.rebuild([earlier], [], None, world.now_us),
        Err(RebuildError::Conflict(admitted.id))
    );
    assert_eq!(gate.unreleased().copied().collect::<Vec<_>>(), [admitted]);
}

#[test]
fn a_start_of_another_release_forgets_the_verified_restarts_past_their_spacing_and_no_other_row() {
    let mut world = solo();
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    let mut ids = Vec::new();
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![only_color_a(1)];
    let mut state = State::Idle;
    for _ in 0..4 {
        world.later(600);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        ids.extend(outcome.admitted.iter().map(|action| action.id));
        pending.extend(outcome.admitted.iter().copied());
        state = outcome.state;
    }
    assert_eq!((state, ids.len()), (State::Done, 2));
    world.later(100);
    let commands = vec![
        only_color_a(2),
        Command::Abandon { id: ids[0] },
        Command::Abandon { id: ids[1] },
    ];
    let next = tick(&mut gate, &mut world, commands);
    assert_eq!(
        next.decisions,
        [
            Decision::Accepted,
            Decision::Refused(Reason::Unknown),
            Decision::Accepted
        ]
    );
    assert_eq!(
        (next.state, next.reason, admitted_pairs(&next)),
        (State::Verifying, Some(Reason::Spacing), vec![])
    );
    world.later(300);
    let spaced = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&spaced), [(1, 1)]);
}

#[test]
fn a_handoff_of_a_shard_with_no_named_standby_is_refused() {
    let mut world = World::new();
    let mut gate = gate();
    world.records.get_mut(&shard(1)).unwrap().standby = None;
    let command = handoff(&world, 1, 7);
    let outcome = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::NoStandby)]);
    assert_eq!(outcome.admitted, []);
}

/// A handoff's admission reads the record pairs as a wave candidate's check does. Its outgoing owner joins the
/// flight, so while the standby of another shard that owner holds is in flight the handoff is refused, and it is
/// admitted once that standby's host has left the flight.
#[test]
fn a_handoff_is_refused_while_a_standby_of_its_owner_s_shards_is_in_flight() {
    let mut world = World::new();
    world.entry(4).exit = exit(operation(9), ExitStatus::Draining);
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 1, 7);
    let refused = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::StandbyInFlight)]
    );
    assert_eq!(refused.admitted, []);
    world.later(1);
    world.entry(4).exit = None;
    let command = handoff(&world, 1, 8);
    let admitted = tick(&mut gate, &mut world, vec![command]);
    assert!(matches!(admitted.decisions[..], [Decision::Admitted(_)]));
    assert_eq!(admitted_pairs(&admitted), [(1, 1)]);
}

/// A retry's check reads the record pairs as a new candidate's does. While the standby of another shard its host
/// owns is in flight the retry is refused and the zone holds, and the retry is admitted once that standby's host
/// has left the flight.
#[test]
fn a_retry_is_refused_while_a_standby_of_its_host_s_shards_is_in_flight() {
    let mut world = solo();
    let mut gate = gate_with(2, 1);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    world.entry(4).exit = exit(operation(9), ExitStatus::Draining);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::StandbyInFlight))
    );
    assert_eq!(held.admitted, []);
    world.later(1);
    world.entry(4).exit = None;
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(1, 1)]);
    assert_eq!(retried.admitted[0].retry, 1);
}

#[test]
fn a_refused_rollback_leaves_the_halt_latched() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::StoreRegression))
    );
    world.later(1);
    world.inputs.store_alarm = false;
    let expired = Command::Rollback {
        order: mint(),
        release: release(1, NEW),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: world.now_us,
        },
    };
    let refused = tick(&mut gate, &mut world, vec![expired]);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Authorization)]
    );
    assert_eq!(
        (refused.state, refused.reason),
        (State::Halted, Some(Reason::StoreRegression))
    );
}

#[test]
fn a_release_without_its_target_s_format_set_is_refused_while_no_host_reports_a_build() {
    let mut world = solo();
    for hosted in world.hosts.values_mut() {
        hosted.digest = None;
    }
    let mut gate = gate();
    let mut bare = release(1, NEW);
    bare.formats = vec![(OLD, FormatSet::current())];
    let outcome = tick(&mut gate, &mut world, vec![start(A, bare)]);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Digest)]);
    assert_eq!(
        (outcome.state, outcome.reason),
        (State::Idle, Some(Reason::NoWave))
    );
}

#[test]
fn an_owner_in_an_active_roll_counts_in_flight_and_holds_its_standby_s_host() {
    let mut world = solo();
    world.entry(3).roll_active = Some(true);
    let mut gate = gate_with(2, 1);
    let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (held.state, held.reason, held.admitted.len()),
        (State::Held, Some(Reason::StandbyInFlight), 0)
    );
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).hosts, [host(3)]);
}

#[test]
fn an_abandoned_action_s_shard_is_proposed_again_only_once_its_record_moves_to_a_new_tenure() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    let abandoned = second.admitted[0].id;
    world.later(1);
    let commands = vec![Command::Abandon { id: abandoned }];
    let freed = tick(&mut gate, &mut world, commands);
    assert_eq!(freed.decisions, [Decision::Accepted]);
    for _ in 0..3 {
        world.later(20);
        let waiting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (waiting.state, waiting.reason, admitted_pairs(&waiting)),
            (State::Verifying, None, vec![])
        );
    }
    let record = world.records.get_mut(&shard(5)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(5), serving_entry(&record));
    world.later(20);
    let again = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&again), [(1, 5)]);
    assert_ne!(again.admitted[0].id, abandoned);
    assert_eq!(again.admitted[0].shard.2, record.attempts);
}

#[test]
fn an_abandon_of_a_verified_action_keeps_its_verification() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let id = first.admitted[0].id;
    world.later(20);
    world.complete(&first.admitted[0]);
    let outcome = tick(&mut gate, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&outcome), [(1, 5)]);
}

/// Whether a withdrawal for `cause` requests the flip: the retirement triggers do. The match names every label of the
/// cause, so a label the report gains does not compile until it stands here.
fn flips(cause: Withdrawal) -> bool {
    use Withdrawal::*;
    match cause {
        Report | ForceDetach | Attachment | Modification | RestartCheck | Exhausted => true,
        RecordedHolder | Unheld | Conflict | PreemptAborted | ActivationRecord | Planned => false,
        Flipped | NewerFence | LaterTenure | Regression | Unverified | HolderVolume => false,
        Suspend => false,
    }
}

/// The entry a departed owner leaves for its shard, over `owned`, its serving one: the exit of operation `id` reads
/// `status` beside `cause`, with the authority state that cause leaves: withdrawn, with the flip requested beside a
/// retirement trigger, and no state beside no cause.
fn left_by_owner(
    owned: VolumeEntry,
    id: u8,
    status: ExitStatus,
    cause: Option<Withdrawal>,
) -> VolumeEntry {
    VolumeEntry {
        exit: exit(operation(id), status),
        withdrawal: cause,
        serving: cause.map(|_| Serving::Withdrawn),
        flip: cause.is_some_and(flips),
        ..departed(owned, operation(id))
    }
}

/// Plays the handoff of shard 1 under operation 7 over three ticks behind its admission. The first reads the serving
/// owner's entry with the exit at `first`. The second reads the record the transfer's write leaves, which names the
/// target one attempt above the admitted count while the target recovers and reports no kind. The third, past the
/// window, reads the target at the count of its own bump behind a completed lineage recovery with a standby enrolled
/// again, so the owner's reported exit is the one reading the release waits on. On the second and third ticks the
/// reports of the hosts of `left` hold its entries, and host 1's report is fresh where `fresh` reads true. Each report
/// is in `schema`, this build's or 9, which carries no end label beside the lineage recovery. Ahead of each tick the
/// entry's own encoder takes each entry of it and the report's writer seals it ([`make_readable`]). Returns the
/// unreleased actions and the halt behind the second tick and behind the third.
fn played(
    schema: u16,
    first: ExitStatus,
    fresh: bool,
    left: impl FnOnce(VolumeEntry) -> Vec<(Host, VolumeEntry)>,
) -> [(usize, Option<Reason>); 2] {
    let mut world = reporting(schema);
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    make_readable(&mut world);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, first);
    make_readable(&mut world);
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.departed = left(world.entries[&shard(1)]);
    world.hosts.get_mut(&host(1)).unwrap().fresh = fresh;
    // The transfer's write leaves the record as a takeover's write does: the target named one attempt up with no
    // standby.
    taken_over_by_target(&mut world);
    let target = world.entry(1);
    target.serving = Some(Serving::Recovering);
    target.recovery = Recovery::UNAVAILABLE;
    make_readable(&mut world);
    tick(&mut gate, &mut world, Vec::new());
    let written = (gate.unreleased().count(), gate.halt());
    world.later(20);
    let lineage = Some(RecoveryKind::Lineage);
    served_by_target(&mut world, action.shard.2, 2, lineage);
    make_readable(&mut world);
    tick(&mut gate, &mut world, Vec::new());
    [written, (gate.unreleased().count(), gate.halt())]
}

/// Each row plays the ticks of [`played`]: on the second and third the departed owner's entry of the shard holds the
/// row's operation and label beside the row's cause. The last two rows put the planned cause on a second entry of the
/// same report for the shard: behind the label's entry on another volume, where it tracks the request as draining,
/// and ahead of it on the record's volume, where it tracks another operation's exit, with the label's entry on the
/// other. Each row runs twice: its first tick reads the request `received`, then `draining`. A label at or past the
/// withdrawal releases the transfer only beside the planned cause on its own entry. Under any other cause, under none
/// and under the planned cause of another entry the action keeps its slot, and no row halts the gate.
///
/// The gate releases the transfer when the second entry for shard 1 records the request as `withdrawn` with the
/// planned cause and the first entry tracks another operation's exit with no cause.
///
/// Behind the rows the case sweeps the cause over the same three ticks and both first reports: no cause and every
/// cause of the report's own table, each beside each label at or past the withdrawal on the departed owner's one
/// entry of the shard, with the state that cause leaves. The planned cause alone releases the transfer. Three more
/// plays hold the planned cause beside each of those labels on a report of the owner that is not fresh from the
/// second tick on: each keeps its slot, since the gate takes the owner's exit from a fresh report alone.
///
/// Every row ends alike in this build's schema, where the target's lineage recovery is labeled, and in schema 9, where
/// it is unlabeled. The three rows of the cause `suspend` run in this build's schema alone: the label table of schema 9
/// ends ahead of that cause, so its reader refuses an entry that holds it.
#[test]
fn a_transfer_verifies_only_once_its_owner_reported_its_own_exit_at_or_past_the_withdrawal() {
    use ExitStatus::{Draining, Exited, Received, Waiting, Withdrawn};
    use Withdrawal::{Flipped, Planned, RecordedHolder, Report, Suspend, Unheld, Unverified};
    let [planned, flipped, unverified, unheld, held, report] =
        [Planned, Flipped, Unverified, Unheld, RecordedHolder, Report].map(Some);
    // The planned entry of a row whose report holds two entries of the shard: its place among the two, and the
    // exit it tracks.
    let behind = Some((1, 7, Draining));
    let ahead = Some((0, 9, Exited));
    let paired = Some((1, 7, Withdrawn));
    let cases = [
        ("another operation's exit", 9, Exited, planned, None, 1),
        ("the request received", 7, Received, planned, None, 1),
        ("the owner draining", 7, Draining, planned, None, 1),
        ("withdrawn", 7, Withdrawn, planned, None, 0),
        ("waiting", 7, Waiting, planned, None, 0),
        ("exited", 7, Exited, planned, None, 0),
        ("deposed by a changed record", 7, Exited, flipped, None, 1),
        ("a lapsed deferral", 7, Withdrawn, unverified, None, 1),
        ("a hold with no holder", 7, Waiting, unheld, None, 1),
        ("a hold under a recorded holder", 7, Waiting, held, None, 1),
        ("a retirement trigger", 7, Withdrawn, report, None, 1),
        ("no cause", 7, Exited, None, None, 1),
        ("the pair on an entry behind", 9, Exited, None, paired, 0),
        ("planned on an entry behind", 7, Exited, None, behind, 1),
        ("planned on an entry ahead", 7, Exited, None, ahead, 1),
    ];
    let past = [Withdrawn, Waiting, Exited];
    let causes = (crate::failover::report::WITHDRAWALS.iter()).map(|&cause| Some(cause));
    let swept = (std::iter::once(None).chain(causes)).flat_map(|cause| {
        let kept = usize::from(cause != planned);
        past.map(|status| (("the sweep", 7, status, cause, None, kept), true))
    });
    let stale = past.map(|status| {
        let row = ("a report that is not fresh", 7, status, planned, None, 1);
        (row, false)
    });
    let rows: Vec<_> = (cases.map(|row| (row, true)).into_iter())
        .chain(swept)
        .chain(stale)
        .collect();
    let mut read = Vec::new();
    let mut expected = Vec::new();
    let firsts = [SCHEMA, 9].map(|schema| [(schema, Received), (schema, Draining)]);
    for (schema, first) in firsts.into_iter().flatten() {
        for &((name, id, status, cause, beside, unreleased), fresh) in &rows {
            if schema == 9 && cause == Some(Suspend) {
                continue;
            }
            let ticks = played(schema, first, fresh, |owned| {
                let mut left = vec![(host(1), left_by_owner(owned, id, status, cause))];
                if let Some((at, of, tracked)) = beside {
                    left.insert(at, (host(1), left_by_owner(owned, of, tracked, planned)));
                    left[1].1.volume = volume("vol-0f");
                }
                left
            });
            read.push((name, schema, status, cause, first, ticks));
            let ends = [(1, None), (unreleased, None)];
            expected.push((name, schema, status, cause, first, ends));
        }
    }
    // Each row is played in each of the two schemas behind each of the two first reports: the named rows, then each
    // label beside no cause and beside each cause of the table, then the stale reports. Schema 9 leaves out one cause.
    let causes = crate::failover::report::WITHDRAWALS.len();
    let plays = |causes| 2 * (15 + 3 * (1 + causes) + 3);
    assert_eq!(read.len(), plays(causes) + plays(causes - 1));
    // Each play that reads another end than its row gives, as the pair of what it read and what the row gives.
    let differing: Vec<_> = (read.iter().zip(&expected))
        .filter(|(read, expected)| read != expected)
        .collect();
    assert_eq!(differing, []);
}

/// The first of a transfer's two kept readings is of one entry: the action's exit as withdrawn, waiting or exited
/// beside the planned cause, on an entry of the action's shard in the outgoing owner's report. Each row plays the
/// ticks of [`played`] and departs from that entry in one part: the pair stands in the report of a host other than
/// the owner, or on the owner's entry of another shard, or the label stands beside no cause on an entry whose
/// authority is closed, or a restarting label stands beside the planned cause. Each keeps its slot, and none halts the
/// gate but the restart behind a refused transfer: such a transfer explains no owner change, so the tick that reads
/// the record under the target halts `Takeover`.
///
/// The gate reads that refusal ahead of the transfer's first reading, so the play of that label shows nothing of the
/// reading. A restart's row takes its checkpoint reading from its host's exits by the same rule and reads no refusal
/// there: each of the six restarting labels beside the planned cause leaves it clear, and the exit read exited sets it.
#[test]
fn a_transfer_s_first_kept_reading_takes_no_exit_of_another_host_shard_state_or_restart() {
    use crate::failover::report::Restart::{
        Deadline, Planned, Refused, TransferRefused, TransferUnknown,
    };
    use crate::failover::retire::Stale;
    use ExitStatus::{Draining, Exited, Restarting, Waiting, Withdrawn};
    let planned = Some(Withdrawal::Planned);
    let kept = [(1, None); 2];
    let read = |entry: &dyn Fn(VolumeEntry) -> (Host, VolumeEntry)| {
        played(SCHEMA, Draining, true, |owned| vec![entry(owned)])
    };
    for status in [Withdrawn, Waiting, Exited] {
        let elsewhere = read(&|owned| (host(4), left_by_owner(owned, 7, status, planned)));
        assert_eq!(elsewhere, kept, "{status:?} in host 4's report");
        let beside = read(&|owned| {
            let entry = VolumeEntry {
                shard: shard(5),
                volume: volume("vol-0f"),
                ..left_by_owner(owned, 7, status, planned)
            };
            (host(1), entry)
        });
        assert_eq!(beside, kept, "{status:?} on the entry of shard 5");
        let closed = read(&|owned| {
            let entry = VolumeEntry {
                serving: Some(Serving::Closed),
                ..left_by_owner(owned, 7, status, None)
            };
            (host(1), entry)
        });
        assert_eq!(closed, kept, "{status:?} beside a closed authority");
    }
    let restarts = [
        (Deadline, None),
        (Refused(Stale::Target), None),
        (Refused(Stale::Volume), None),
        (Planned, None),
        (TransferUnknown, None),
        (TransferRefused, Some(Reason::Takeover)),
    ];
    for (restart, halt) in restarts {
        let status = Restarting(restart);
        let restarting = read(&|owned| (host(1), left_by_owner(owned, 7, status, planned)));
        assert_eq!(restarting, [(1, halt); 2], "{restart:?}");
    }
    let labels = restarts.map(|(restart, _)| (Restarting(restart), false));
    for (status, saved) in labels.into_iter().chain([(Exited, true)]) {
        let mut world = solo().current();
        let mut gate = gate();
        let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        assert!(!action.saved);
        world.later(1);
        let left = VolumeEntry {
            exit: exit(action.id, status),
            ..left_by_owner(world.entries[&shard(1)], 7, status, planned)
        };
        world.entries.insert(shard(1), left);
        world.assert_readable();
        tick(&mut gate, &mut world, Vec::new());
        let held: Vec<_> = gate.unreleased().map(|row| (row.id, row.saved)).collect();
        assert_eq!(held, [(action.id, saved)], "a restart beside {status:?}");
    }
}

#[test]
fn a_hold_on_a_shard_without_an_action_and_load_damage_of_the_tenure_before_the_restart_halt_nothing()
 {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let held = (ShardState::Protected, Some(Blocker::DeviceFailureHold));
    world.states.insert(shard(2), held);
    let requested = (
        ShardState::RetirementRequested,
        Some(Blocker::RetirementRequested),
    );
    world.states.insert(shard(4), requested);
    world.entry(1).retention = damaged();
    let quiet = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (quiet.state, quiet.reason),
        (State::Verifying, Some(Reason::Canary))
    );
    assert_eq!(gate.halt(), None);
}

/// A held restart the survey reads on the shard of a watched action halts the gate, as a recorded-holder hold or a
/// device-failure hold there does. `grade` reads a transfer by its target's report and a restart by a fresh report
/// of its host, so in neither state below does it read the owner's held restart: the survey's blocker is the gate's
/// one reading of it. The same blocker on a shard with no watched action halts nothing.
#[test]
fn a_held_restart_on_the_shard_of_a_watched_action_halts_the_gate() {
    let held = (ShardState::Protected, Some(Blocker::RestartHeld));
    let halted = (State::Halted, Some(Reason::RestartRefused));
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.states.insert(shard(2), held);
    let elsewhere = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (elsewhere.state, elsewhere.reason, gate.halt()),
        (State::Verifying, None, None),
        "a held restart on a shard with no watched action"
    );
    world.later(1);
    world.states.insert(shard(1), held);
    let refused = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (refused.state, refused.reason),
        halted,
        "a held restart of a watched transfer's outgoing owner"
    );
    assert_eq!(gate.unreleased().count(), 1);
    let mut world = solo();
    let mut gate = super::gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    world.states.insert(shard(1), held);
    let refused = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (refused.state, refused.reason),
        halted,
        "a held restart of a watched restart whose host's report is stale"
    );
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn a_color_whose_release_holds_an_unreleased_action_is_not_recorded_done() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    world.later(1);
    let record = world.records.get_mut(&shard(5)).unwrap();
    record.owner = host(4);
    record.attempts += 1;
    record.standby = None;
    let record = *record;
    world.entries.insert(shard(5), serving_entry(&record));
    let taken = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (taken.state, taken.reason),
        (State::Halted, Some(Reason::Takeover))
    );
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!((resumed.state, resumed.reason), (State::Verifying, None));
    assert_eq!(gate.unreleased().count(), 1);
    world.later(1);
    let next = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(next.decisions, [Decision::Refused(Reason::Order)]);
    assert_eq!(next.admitted, []);
}

#[test]
fn a_start_of_another_release_takes_no_done_color_from_the_release_before_it() {
    let mut world = World::new();
    let mut gate = gate();
    run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    world.later(20);
    let skipped = tick(&mut gate, &mut world, vec![start(B, release(2, NEW))]);
    assert_eq!(skipped.decisions, [Decision::Refused(Reason::Order)]);
    assert_eq!(skipped.admitted, []);
}

#[test]
fn a_replayed_start_under_a_latched_halt_answers_its_first_decision_and_keeps_the_halt() {
    let mut world = solo();
    let mut gate = gate();
    let installed = start(A, release(1, NEW));
    let first = tick(&mut gate, &mut world, vec![installed.clone()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    let replayed = tick(&mut gate, &mut world, vec![installed.clone()]);
    assert_eq!(replayed.decisions, [Decision::Accepted]);
    assert_eq!(
        (replayed.state, replayed.reason),
        (State::Halted, Some(Reason::StoreRegression))
    );
    world.later(1);
    for command in [anew(installed), start(B, release(1, NEW))] {
        let other = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(other.decisions, [Decision::Refused(Reason::Halted)]);
    }
}

/// A solo world whose first admitted restart resumed in place and, once its backoff passed, took its retry: the
/// world, the action and the retry.
pub(super) fn retried() -> (World, Action, Action) {
    let mut world = solo();
    let mut first = gate();
    let admitted = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]);
    let action = admitted.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut first, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut first, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard.0), (1, shard(1)));
    (world, action, retry)
}

#[test]
fn a_rebuilt_gate_that_holds_an_action_and_its_retry_admits_no_second_retry() {
    let (world, action, retry) = retried();
    for log in [[action, retry], [retry, action]] {
        let mut world = world.clone();
        let mut restarted = Gate::new(bounds());
        restarted.rebuild(log, [], None, world.now_us).unwrap();
        let ids: Vec<_> = restarted.unreleased().map(|action| action.id).collect();
        assert_eq!(ids, [retry.id], "the logged retry replaces its parent");
        world.later(1);
        tick(&mut restarted, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(
            restarted.deliverable(retry.id, &world.observation()),
            Ok(()),
            "the retry is its release's canary and its parent holds no slot"
        );
        assert_eq!(
            restarted.deliverable(action.id, &world.observation()),
            Err(Reason::Unknown)
        );
        world.later(100);
        let waiting = tick(&mut restarted, &mut world, Vec::new());
        assert_eq!(
            (waiting.state, waiting.reason, waiting.admitted.len()),
            (State::Verifying, Some(Reason::Canary), 0),
            "the resumed parent takes no second retry"
        );
        let ids: Vec<_> = restarted.unreleased().map(|action| action.id).collect();
        assert_eq!(ids, [retry.id]);
        let repeated = restarted.rebuild(log, [], None, world.now_us);
        assert_eq!(repeated, Ok(()), "a repeated log repeats both rows");
        assert_eq!(restarted.unreleased().count(), 1);
    }
}

/// A world whose hosts 1 and 2 are color A, host 2 owning shards 2 and 6, where a gate with caps of two verified
/// release 1's canary on shard 1 and then admitted two more restarts that stand unreleased: the world and those
/// restarts, of shards 5 and 2, in admission order.
pub(super) fn two_in_flight() -> (World, [Action; 2]) {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut gate = gate_with(2, 2);
    let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(20);
    world.complete(&canary);
    let first = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    world.later(1);
    let second = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!(pairs(&[canary, first, second]), [(1, 1), (1, 5), (2, 2)]);
    (world, [first, second])
}

/// Rebuilds a gate with caps of two from `log` and starts release 1's color A on a tick where the host of
/// `resumed_row` reports that row's exit resumed in place, then ticks again behind the retry backoff: the gate, the
/// world and the second tick's outcome.
fn retried_behind(
    world: &World,
    log: &[Action],
    resumed_row: Action,
) -> (Gate, World, TickOutcome) {
    let mut world = world.clone();
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    gate.rebuild(log.iter().copied(), [], None, world.now_us)
        .unwrap();
    world.later(1);
    world.entry(resumed_row.shard.0.get()).exit = exit(resumed_row.id, resumed());
    let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!(
        (held.state, held.reason, held.admitted.len()),
        (State::Held, Some(Reason::Resumed), 0)
    );
    world.later(100);
    let outcome = tick(&mut gate, &mut world, Vec::new());
    (gate, world, outcome)
}

/// A rebuilt gate restores each logged restart unverified, and the first restored row of a release stands as its
/// canary. When that row resumes in place, the tick behind the backoff admits its retry in the canary's place,
/// whether or not a second restored row of the release stands unverified. The retry of the second row waits on the
/// first. Once the second row reads full evidence, a new candidate still waits on the retry.
#[test]
fn a_rebuilt_gate_that_holds_two_restarts_of_a_release_admits_the_retry_of_the_first_as_the_canary()
{
    let (fixture, [first, second]) = two_in_flight();
    let summary = |outcome: &TickOutcome| {
        let retries = (outcome.admitted.iter()).map(|action| (action.retry, action.shard));
        (outcome.state, outcome.reason, retries.collect::<Vec<_>>())
    };
    let retried = (State::Admitting, None, vec![(1, first.shard)]);
    let (_, _, alone) = retried_behind(&fixture, &[first], first);
    assert_eq!(summary(&alone), retried, "the release's one restored row");
    let (mut gate, mut world, beside) = retried_behind(&fixture, &[first, second], first);
    assert_eq!(summary(&beside), retried, "the first of two restored rows");
    let waiting = (State::Verifying, Some(Reason::Canary), vec![]);
    world.later(20);
    world.complete(&second);
    let next = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        summary(&next),
        waiting,
        "host 2's next shard waits on the retry, which lacks full evidence"
    );
    let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [beside.admitted[0].id]);
    let (gate, _, later) = retried_behind(&fixture, &[first, second], second);
    assert_eq!(summary(&later), waiting, "the retry of the second row");
    let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [first.id, second.id]);
}

/// The retry step checks a retry in the place of the row it replaced, and in that row's place alone: the retry of a
/// release's canary is checked as the canary, and the retry of another row waits on the canary. The answers: the
/// retry of the release's first row is admitted in the canary's place though a second row stands unverified; while
/// that retry lacks full evidence, the retry of the second row waits on it, as a new candidate does, and the delivery
/// check passes the first retry and holds the second row; once the first retry reads full evidence, the second row's
/// retry is admitted.
#[test]
fn the_retry_step_reads_the_canary_in_the_replaced_row_s_place_for_that_row_s_retry_alone() {
    let (fixture, [first, second]) = two_in_flight();
    let summary = |outcome: &TickOutcome| {
        let retries = (outcome.admitted.iter()).map(|action| (action.retry, action.shard));
        (outcome.state, outcome.reason, retries.collect::<Vec<_>>())
    };
    let (mut gate, mut world, beside) = retried_behind(&fixture, &[first, second], first);
    assert_eq!(
        summary(&beside),
        (State::Admitting, None, vec![(1, first.shard)])
    );
    let retry = beside.admitted[0];
    world.later(1);
    world.entry(second.shard.0.get()).exit = exit(second.id, resumed());
    let resumed_second = tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let behind = tick(&mut gate, &mut world, Vec::new());
    let observation = world.observation();
    let delivered = [retry, second].map(|row| gate.deliverable(row.id, &observation));
    assert_eq!(
        (summary(&resumed_second), summary(&behind), delivered),
        (
            (State::Held, Some(Reason::Resumed), vec![]),
            (State::Verifying, Some(Reason::Canary), vec![]),
            [Ok(()), Err(Reason::Canary)]
        ),
        "the retry of the second row waits on the first row's retry"
    );
    world.later(20);
    world.complete(&retry);
    let after = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        summary(&after),
        (State::Admitting, None, vec![(1, second.shard)]),
        "the first row's retry holds full evidence"
    );
}

/// A rebuild restores the rows in the log's order, and the release's first restored row stands as its canary. Where
/// that row's retry is logged too, the retry stands in the row's place wherever the log holds it: the retry is
/// deliverable and the release's other restart waits on it. Where the other restart is logged first, it is the
/// canary and the retry waits. Two successors in turn, each rebuilt from the handover, the recorded owners and the
/// unreleased rows of the gate before it, preserve that gate's `deliverable` results for the replaced row, the
/// retry and shard 2's row.
#[test]
fn a_restored_retry_stands_as_the_canary_in_its_parent_s_place_wherever_the_log_holds_it() {
    let (fixture, [first, second]) = two_in_flight();
    let (_, world, retried) = retried_behind(&fixture, &[first], first);
    let retry = retried.admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, first.shard));
    let canary_first = [Ok(()), Err(Reason::Canary)];
    let canary_second = [Err(Reason::Canary), Ok(())];
    let cases = [
        ([first, second, retry], canary_first),
        ([first, retry, second], canary_first),
        ([retry, second, first], canary_first),
        ([second, first, retry], canary_second),
        ([second, retry, first], canary_second),
    ];
    for (log, expected) in cases {
        let mut world = world.clone();
        let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
        gate.rebuild(log, [], None, world.now_us).unwrap();
        world.later(1);
        let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(started.decisions, [Decision::Accepted]);
        let observation = world.observation();
        let delivered = [retry, second].map(|row| gate.deliverable(row.id, &observation));
        let order = log.map(|row| (row.shard.0.get(), row.retry));
        assert_eq!(
            delivered, expected,
            "the retry, then shard 2's row, of {order:?}"
        );
        let mut earlier = gate;
        for succession in 1..=2 {
            let mut heir =
                Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
            let handed = earlier.handover();
            let rebuilt = heir.rebuild(earlier.logged(), [], handed, world.now_us);
            assert_eq!(rebuilt, Ok(()), "succession {succession} of {order:?}");
            world.later(1);
            let started = tick(
                &mut heir,
                &mut world,
                vec![renewal(A, release(1, NEW), succession)],
            );
            assert_eq!(started.decisions, [Decision::Accepted]);
            let observation = world.observation();
            let rows = [first, retry, second];
            let answers = rows.map(|row| heir.deliverable(row.id, &observation));
            let named = [Err(Reason::Unknown), expected[0], expected[1]];
            assert_eq!(
                answers, named,
                "succession {succession} of {order:?} names the canary its predecessor named"
            );
            earlier = heir;
        }
    }
}

/// A release installed again reads no canary in a row of its earlier install. Release 1's first restart was replaced
/// by its retry, and a `Start` of release 2 found the verified retry inside its spacing. Under release 1 installed
/// again the retry stays for the spacing alone and its replaced parent stands for nothing, so the first new restart
/// passes the canary check and waits for the spacing only.
#[test]
fn a_replaced_row_whose_retry_stays_for_the_spacing_alone_is_no_canary_of_its_release_installed_again()
 {
    let mut world = solo();
    let mut gate = spaced_gate();
    let parent = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(1_000);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    world.later(20);
    world.complete(&retry);
    let other = tick(&mut gate, &mut world, vec![only_color_a(2)]);
    world.later(300);
    let again = tick(&mut gate, &mut world, vec![only_color_a(1)]);
    for spaced in [other, again] {
        assert_eq!(spaced.decisions, [Decision::Accepted]);
        assert_eq!(
            (spaced.state, spaced.reason, spaced.admitted.len()),
            (State::Verifying, Some(Reason::Spacing), 0)
        );
    }
    world.later(1_000);
    let next = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&next), [(1, 1)]);
}

/// A replaced row whose retry the gate forgot stands for nothing: release 1 installed again admits its first new
/// restart past that row, and that restart is the canary the release's next candidates wait on.
#[test]
fn a_release_installed_again_past_a_replaced_row_of_a_forgotten_retry_waits_on_its_first_new_restart()
 {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let parent = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    world.later(20);
    world.complete(&retry);
    run_to_done(&mut gate, &mut world, only_color_a(1));
    run_to_done(&mut gate, &mut world, only_color_a(2));
    world.later(20);
    let commands = vec![
        only_color_a(1),
        Command::Abandon { id: retry.id },
        Command::Abandon { id: parent.id },
    ];
    let first = tick(&mut gate, &mut world, commands);
    assert_eq!(
        first.decisions,
        [
            Decision::Accepted,
            Decision::Refused(Reason::Unknown),
            Decision::Accepted
        ],
        "the accounting holds the replaced row without its retry"
    );
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (second.state, second.reason, second.admitted.len()),
        (State::Verifying, Some(Reason::Canary), 0)
    );
}

#[test]
fn a_successor_keeps_a_replaced_row_whose_forgotten_retry_s_identity_a_verified_handoff_took() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let parent = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    world.later(20);
    world.complete(&retry);
    run_to_done(&mut gate, &mut world, only_color_a(1));
    run_to_done(&mut gate, &mut world, only_color_a(2));
    world.later(20);
    let record = world.records[&shard(3)];
    let under_the_retry_s_id = Command::Handoff {
        id: retry.id,
        shard: record.shard,
        generation: record.generation,
        attempts: record.attempts,
    };
    let moved = tick(&mut gate, &mut world, vec![under_the_retry_s_id]).admitted;
    assert_eq!(
        pairs(&moved),
        [(3, 3)],
        "the gate forgot the retry, and its identity is free"
    );
    world.later(20);
    world.complete(&moved[0]);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0, "the handoff verified");
    assert_eq!(gate.handover().replaced(), [parent]);
    let taken = super::handover::successor(&gate, &world);
    assert_eq!(
        taken.handover().replaced(),
        [parent],
        "the verified handoff is no retry of the replaced restart, so that row travels"
    );
}

/// Among the wave's candidates the hosts that hold an action of the installed release come first. A replaced row
/// whose retry the gate forgot is an action of no release: release 1 installed again admits host 1's shard first,
/// in host order, though host 2 holds the replaced row of its earlier install.
#[test]
fn a_replaced_row_of_a_forgotten_retry_puts_its_host_ahead_of_no_other() {
    let mut world = World::new();
    let mut gate = gate();
    let canary = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(20);
    world.complete(&canary);
    let second = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    world.later(20);
    world.complete(&second);
    let parent = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!(pairs(&[canary, second, parent]), [(1, 1), (1, 5), (2, 2)]);
    world.later(1);
    world.entry(2).exit = exit(parent.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    world.later(20);
    world.complete(&retry);
    run_to_done(&mut gate, &mut world, only_color_a(1));
    assert_eq!(
        run_to_done(&mut gate, &mut world, only_color_a(2)),
        [(1, 1), (1, 5), (2, 2)],
        "the start of release 2 forgets the verified retry and keeps its replaced parent"
    );
    world.later(20);
    let commands = vec![only_color_a(1), Command::Abandon { id: parent.id }];
    let again = tick(&mut gate, &mut world, commands);
    assert_eq!(
        again.decisions,
        [Decision::Accepted, Decision::Accepted],
        "the accounting holds the replaced row without its retry"
    );
    assert_eq!(admitted_pairs(&again), [(1, 1)]);
}

/// A logged row under an action's retry identity that names another shard is no retry of that action. In either log
/// order the rebuilt gate keeps the action unreleased beside the row, and once the action has resumed and its
/// backoff has passed, the gate holds `Resumed` and admits no retry under the identity the row holds.
#[test]
fn a_rebuilt_row_under_a_retry_identity_that_names_another_shard_replaces_nothing_and_takes_the_retry_s_place()
 {
    let (world, action, retry) = retried();
    let other = &world.records[&shard(5)];
    assert_eq!(other.owner, action.host);
    let row = Action {
        shard: (other.shard, other.generation, other.attempts),
        ..retry
    };
    for log in [[action, row], [row, action]] {
        let mut world = world.clone();
        let mut restarted = Gate::new(bounds());
        restarted.rebuild(log, [], None, world.now_us).unwrap();
        let unreleased = |gate: &Gate| -> Vec<_> {
            let ids = gate.unreleased().map(|action| (action.id, action.shard.0));
            ids.collect()
        };
        let both = log.map(|logged| (logged.id, logged.shard.0));
        assert_eq!(unreleased(&restarted), both, "the row replaces no action");
        world.later(1);
        tick(&mut restarted, &mut world, vec![start(A, release(1, NEW))]);
        world.later(100);
        let held = tick(&mut restarted, &mut world, Vec::new());
        assert_eq!(
            (held.state, held.reason, held.admitted.len()),
            (State::Held, Some(Reason::Resumed), 0),
            "the resumed action takes no retry under an identity the gate holds"
        );
        assert_eq!(unreleased(&restarted), both);
    }
}

#[test]
fn a_rebuilt_row_under_a_retry_identity_replaces_nothing_with_another_count_or_kind_and_is_refused_on_another_volume()
 {
    let (world, action, retry) = retried();
    let target = world.records[&shard(1)].standby.unwrap();
    assert_ne!(target, action.host);
    let second = Action { retry: 2, ..retry };
    let transfer = Action {
        kind: ActionKind::Transfer { target },
        saved: true,
        ..retry
    };
    let rebound = Action {
        volume: volume("vol-0f"),
        ..retry
    };
    assert_ne!(rebound.volume, action.volume);
    for row in [
        rebound,
        Action {
            retry: 2,
            ..rebound
        },
    ] {
        for log in [[action, row], [row, action]] {
            let mut restarted = Gate::new(bounds());
            let refused = restarted.rebuild(log, [], None, world.now_us);
            assert_eq!(refused, Err(RebuildError::Volume(row.id)), "{row:?}");
        }
        let mut alone = Gate::new(bounds());
        assert_eq!(
            alone.rebuild([row], [], None, world.now_us),
            Ok(()),
            "{row:?}"
        );
        let unreleased: Vec<_> = alone.unreleased().map(|action| action.id).collect();
        assert_eq!(unreleased, [row.id]);
    }
    // The action beside the transfer reads a checkpoint as well, so the two rows differ in their kind alone.
    let read = Action {
        saved: true,
        ..action
    };
    for (action, row) in [(action, second), (read, transfer)] {
        for log in [[action, row], [row, action]] {
            let mut world = world.clone();
            let mut restarted = Gate::new(bounds());
            assert_eq!(
                restarted.rebuild(log, [], None, world.now_us),
                Ok(()),
                "{row:?}"
            );
            let unreleased =
                |gate: &Gate| -> Vec<_> { gate.unreleased().map(|action| action.id).collect() };
            let both = log.map(|logged| logged.id);
            assert_eq!(unreleased(&restarted), both, "{row:?} replaces no action");
            world.later(1);
            tick(&mut restarted, &mut world, vec![start(A, release(1, NEW))]);
            world.later(100);
            let held = tick(&mut restarted, &mut world, Vec::new());
            assert_eq!(
                (held.state, held.reason, held.admitted.len()),
                (State::Held, Some(Reason::Resumed), 0),
                "the resumed action takes no retry under the identity of {row:?}"
            );
            assert_eq!(unreleased(&restarted), both);
        }
    }
}

#[test]
fn a_handoff_under_the_identity_that_a_held_restart_s_retry_follows_is_refused_unknown() {
    let (_, action, retry) = retried();
    for count in [1, 2] {
        let held = Action {
            retry: count,
            ..retry
        };
        let mut world = World::new();
        world.records.remove(&shard(5));
        super::complete::apart(&mut world, 4);
        let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
        let mut gate = Gate::new(wide);
        assert_eq!(gate.rebuild([held], [], None, world.now_us), Ok(()));
        world.later(1);
        let record = world.records[&shard(4)];
        assert_ne!(record.active, held.volume);
        let command = Command::Handoff {
            id: action.id,
            shard: record.shard,
            generation: record.generation,
            attempts: record.attempts,
        };
        let decided = tick(&mut gate, &mut world, vec![command]);
        let refused = [Decision::Refused(Reason::Unknown)];
        assert_eq!(decided.decisions, refused, "a retry count of {count}");
        assert_eq!(decided.admitted, [], "a retry count of {count}");
        let mut successor = Gate::new(wide);
        let taken = successor.rebuild([], [], gate.handover(), world.now_us);
        assert_eq!(taken, Ok(()), "a retry count of {count}");
    }
}

/// A logged row under an action's retry identity is that action's retry only on the action's host. Beside the
/// action, in either log order, the rebuild refuses a row on another host: the two rows give the shard different
/// predecessors. Restored alone and then abandoned, that row leaves a later log of the action unreleased, where the
/// action's own abandoned retry replaces it.
#[test]
fn a_rebuilt_row_under_a_retry_identity_on_another_host_is_refused_beside_its_action_and_replaces_nothing_once_abandoned()
 {
    let (world, action, retry) = retried();
    let elsewhere = Action {
        host: host(2),
        ..retry
    };
    for log in [[action, elsewhere], [elsewhere, action]] {
        let mut restarted = Gate::new(bounds());
        assert_eq!(
            restarted.rebuild(log, [], None, world.now_us),
            Err(RebuildError::Predecessor(shard(1)))
        );
    }
    for (row, kept) in [(retry, vec![]), (elsewhere, vec![action.id])] {
        let mut world = world.clone();
        let mut restarted = Gate::new(bounds());
        assert_eq!(restarted.rebuild([row], [], None, world.now_us), Ok(()));
        world.later(1);
        let abandon = Command::Abandon { id: row.id };
        let abandoned = tick(&mut restarted, &mut world, vec![abandon]);
        assert_eq!(abandoned.decisions, [Decision::Accepted]);
        assert_eq!(restarted.unreleased().count(), 0);
        assert_eq!(restarted.rebuild([action], [], None, world.now_us), Ok(()));
        let unreleased: Vec<_> = restarted.unreleased().map(|action| action.id).collect();
        assert_eq!(unreleased, kept, "after the abandoned {row:?}");
    }
}

#[test]
fn a_transfer_verifies_only_on_a_report_of_its_target_newer_than_the_one_at_its_admission() {
    let mut world = World::new();
    world.hosts.get_mut(&host(3)).unwrap().sequence = 50;
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    let action = first.admitted[0];
    assert_eq!(action.seen, Some(([1; 16], 50)));
    world.later(20);
    world.complete(&action);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    let target = world.hosts.get_mut(&host(3)).unwrap();
    (target.boot, target.sequence) = (1, 50);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 1);
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn a_retry_takes_its_serving_host_s_report_at_its_own_admission_as_its_baseline() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    let retry = retried.admitted[0];
    let reporting = &world.hosts[&host(1)];
    assert_eq!(retry.seen, Some(([reporting.boot; 16], reporting.sequence)));
    assert_ne!(retry.seen, action.seen);
    assert_eq!(retry.admitted_us, world.now_us);
    assert_eq!(retry.admitted_us, action.admitted_us + 101);
}

#[test]
fn a_transfer_keeps_its_owner_s_reported_exit_once_the_owner_stops_reporting_it() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, ExitStatus::Withdrawn);
    world.entry(1).withdrawal = Some(Withdrawal::Planned);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 1);
    world.later(20);
    world.complete(&action);
    world.departed.clear();
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn a_handoff_under_the_identity_of_a_restart_of_its_shard_and_tenure_is_refused() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let restart = first.admitted[0];
    world.later(1);
    let (at, generation, attempts) = restart.shard;
    let reused = Command::Handoff {
        id: restart.id,
        shard: at,
        generation,
        attempts,
    };
    let outcome = tick(&mut gate, &mut world, vec![reused]);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Unknown)]);
    assert_eq!(outcome.admitted, []);
}

#[test]
fn a_host_under_restart_with_no_fresh_report_does_not_hold_its_wave_as_an_unknown_build() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    let restarting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (restarting.state, restarting.reason),
        (State::Verifying, Some(Reason::Canary))
    );
    world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let unknown = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (unknown.state, unknown.reason),
        (State::Held, Some(Reason::Stale))
    );
}

#[test]
fn a_transfer_whose_record_names_another_standby_is_neither_deliverable_nor_retried() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    let action = first.admitted[0];
    let observation = world.observation();
    assert_eq!(gate.deliverable(action.id, &observation), Ok(()));
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(4));
    let observation = world.observation();
    assert_eq!(
        gate.deliverable(action.id, &observation),
        Err(Reason::Moved)
    );
    let moved = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (moved.state, moved.reason, moved.admitted.len()),
        (State::Held, Some(Reason::Moved), 0)
    );
    let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(ids, [action.id]);
}

/// The identity is the first 16 bytes, with the lowest bit of the last one set, of SHA-256 over `ebs-deploy-act01`,
/// the release (8 bytes), the host (8), the shard (4), the generation (8), the attempt count (4) and one zero byte,
/// each number big-endian. A gate of any build derives these two values for these two actions, so a rebuilt gate
/// matches the identities a controller logged.
#[test]
fn a_wave_action_s_identity_is_a_fixed_function_of_its_release_host_shard_and_tenure() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    let (at, generation, attempts) = action.shard;
    assert_eq!(
        (action.host.get(), at.get(), generation.get(), attempts),
        (1, 1, 3, 2)
    );
    assert_eq!(
        action.id.bytes(),
        0x3f25_0c0f_e065_3ccc_4980_bdee_ed78_c9b5_u128.to_be_bytes()
    );
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.generation = ShardGeneration::new(4).unwrap();
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    world.later(1);
    let commands = vec![
        Command::Abandon { id: action.id },
        start(A, release(2, NEW)),
    ];
    let next = tick(&mut gate, &mut world, commands);
    let other = next.admitted[0];
    assert_eq!(other.shard, (at, record.generation, attempts));
    assert_eq!(
        other.id.bytes(),
        0x4bac_0f51_53df_7e68_aeff_1088_b8e1_31b7_u128.to_be_bytes()
    );
}

#[test]
fn an_abandoned_action_is_not_graded_when_its_evidence_arrives() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let canary = first.admitted[0];
    world.later(1);
    let commands = vec![Command::Abandon { id: canary.id }];
    let abandoned = tick(&mut gate, &mut world, commands);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    world.later(20);
    world.complete(&canary);
    for _ in 0..3 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (outcome.state, outcome.reason, admitted_pairs(&outcome)),
            (State::Verifying, Some(Reason::Canary), vec![])
        );
    }
}

#[test]
fn an_action_halts_only_past_its_progress_bound() {
    let mut world = solo();
    let mut gate = gate();
    tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(10_000);
    let at_bound = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (at_bound.state, at_bound.reason, gate.halt()),
        (State::Verifying, Some(Reason::Canary), None)
    );
    world.later(1);
    let past = tick(&mut gate, &mut world, Vec::new());
    let halted = Some(Reason::ProgressUnverified);
    assert_eq!(
        (past.state, past.reason, gate.halt()),
        (State::Halted, halted, halted)
    );
}

#[test]
fn a_host_that_began_the_release_takes_its_next_shard_before_another_host_starts() {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    world.entry(1).serving = Some(Serving::Recovering);
    let mut gate = gate_with(2, 1);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(2, 2)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.entry(1).serving = Some(Serving::Serving);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(2, 6)]);
    world.later(20);
    world.complete(&second.admitted[0]);
    let third = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&third), [(1, 1)]);
}

#[test]
fn the_transfer_count_charges_each_reported_exit_once_and_no_exit_of_an_abandoned_restart() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    world.later(1);
    world.entry(1).exit = exit(first.admitted[0].id, ExitStatus::Draining);
    world.entry(2).exit = exit(operation(9), ExitStatus::Received);
    let observation = world.observation();
    let flight = gate.flight(&observation);
    assert_eq!(
        (flight.hosts, flight.transfers),
        (vec![host(1), host(2)], 2)
    );
    let mut world = solo();
    let mut gate = super::gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(restart.id, ExitStatus::Draining);
    tick(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: restart.id }],
    );
    let observation = world.observation();
    let flight = gate.flight(&observation);
    assert_eq!((flight.hosts, flight.transfers), (vec![host(1)], 0));
}

#[test]
fn the_spacing_bound_spaces_one_host_s_admissions_and_no_other_host_s() {
    let mut world = World::new();
    let mut gate = Gate::new(Bounds::new(2, 1, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let other = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&other), [(2, 2)]);
}

#[test]
fn a_renewed_tenure_that_reports_a_retention_record_with_no_damage_and_nothing_omitted_verifies() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(20);
    world.complete(&action);
    let mut kept = damaged().unwrap();
    kept.first_damage = None;
    world.entry(1).retention = Some(kept);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Healthy { full: true }
    );
    let clean = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), None);
    assert_ne!(clean.state, State::Halted);
    assert!(gate.unreleased().all(|held| held.id != action.id));
}

#[test]
fn an_unplanned_withdrawal_on_the_graded_entry_grades_withdrawal_with_no_wave_input_to_name_it() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    world.complete(&action);
    world.entry(1).withdrawal = Some(Withdrawal::Conflict);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::Withdrawal)
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::Withdrawal)),
        "a handoff runs under no release, so the grade alone reads the withdrawal"
    );

    let mut world = solo();
    let mut gate = super::gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    world.later(1);
    world.entry(1).withdrawal = Some(Withdrawal::Conflict);
    let old = world.hosts[&host(1)].digest;
    assert_eq!(
        old,
        Some(OLD),
        "the host reports the build before the release's"
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::Withdrawal))
    );

    let mut world = solo();
    let mut gate = super::gate();
    let restart_two = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    assert_eq!(restart_two.shard, restart.shard);
    world.later(20);
    world.complete(&restart_two);
    world.entry(1).withdrawal = Some(Withdrawal::Conflict);
    world.entry(1).retention = damaged();
    assert_eq!(
        grade(&restart_two, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::Withdrawal),
        "a withdrawal is read before a damaged load"
    );
    world.entry(1).hold = Some(crate::failover::report::Hold::Held);
    assert_eq!(
        grade(&restart_two, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::RestartRefused),
        "a hold is read before a withdrawal"
    );
}

#[test]
fn a_release_id_names_one_color_order_configuration_policy_and_format_catalog() {
    type Change = fn(&mut Release);
    let changes: [(&str, Change); 4] = [
        ("color order", |release| release.colors = vec![B, A]),
        ("configuration", |release| {
            release.configuration = [0x23; 32]
        }),
        ("policy", |release| release.policy = 2),
        ("format catalog", |release| {
            release.formats.push(([0x33; 32], FormatSet::current()))
        }),
    ];
    for (name, change) in changes {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        let mut changed = release(1, NEW);
        change(&mut changed);
        for color in [B, A] {
            world.later(1);
            let outcome = tick(&mut gate, &mut world, vec![start(color, changed.clone())]);
            assert_eq!(
                outcome.decisions,
                [Decision::Refused(Reason::Authorization)],
                "{name} under a grant of {color:?}"
            );
            assert_eq!(outcome.admitted, [], "{name}");
        }
        world.later(20);
        world.complete(&first.admitted[0]);
        let next = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            admitted_pairs(&next),
            [(1, 5)],
            "{name}: the installed wave keeps its color"
        );
    }
}

#[test]
fn a_changed_descriptor_under_a_finished_color_s_release_id_takes_none_of_its_evidence() {
    let mut world = solo();
    let mut gate = gate();
    run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    world.later(1);
    let mut changed = release(1, NEW);
    changed.configuration = [0x23; 32];
    let refused = tick(&mut gate, &mut world, vec![start(A, changed)]);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Authorization)]
    );
    world.later(1);
    let renewed = Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: 2_000_000_000,
        },
        release: release(1, NEW),
    };
    let kept = tick(&mut gate, &mut world, vec![renewed]);
    assert_eq!(kept.decisions, [Decision::Accepted]);
    assert_eq!(
        kept.state,
        State::Done,
        "the unchanged descriptor keeps its done color under a renewed grant"
    );
}

#[test]
fn a_renewed_tenure_whose_warm_load_reports_a_damaged_suffix_halts_the_load() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(20);
    world.complete(&action);
    let mut kept = damaged().unwrap();
    kept.first_damage = None;
    kept.suffix_tails = 1;
    world.entry(1).retention = Some(kept);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Healthy { full: true },
        "a suffix whose first hole ends its unflushed tail is no damage"
    );
    kept.suffix_damage = 1;
    world.entry(1).retention = Some(kept);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::LoadDamage)
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::LoadDamage))
    );
    assert!(gate.unreleased().any(|held| held.id == action.id));
}

/// A renewed tenure whose warm load ended refused holds and serves nothing, and its host's report carries the entry
/// at the record's tenure with the load's refusal. The grade reads the refusal as load damage whatever the account
/// holds: an account with one unread suffix block and no damage, and no account at all for a load refused before its
/// stage. The gate halts on its next tick, ahead of the progress bound, with the action unreleased. The same entry
/// with no refusal stays inconclusive, and a refusal the entry of the tenure before the restart reports halts
/// nothing.
#[test]
fn a_renewed_tenure_whose_warm_load_ended_refused_halts_the_load() {
    use crate::failover::report::{Ended, Metadata, Phase, VolumeEntry};
    use crate::storage::LoadRefusal;
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(20);
    world.entry(1).load_refusal = Some(LoadRefusal::Unreadable);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Inconclusive,
        "a refusal of the tenure before the restart"
    );
    let before = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(before.state, State::Verifying);
    world.complete(&action);
    let serving = *world.entry(1);
    let held = |refusal: Option<LoadRefusal>, account: Option<Retention>| VolumeEntry {
        role: serving.role,
        tenure: serving.tenure,
        phase: Some(Phase::Held),
        ended: Some(Ended::Held),
        metadata: Some(Metadata::Unloadable),
        load_refusal: refusal,
        retention: account,
        served: Some(0),
        ..VolumeEntry::unobserved(serving.volume, serving.shard)
    };
    let mut unread = damaged().unwrap();
    (unread.first_damage, unread.installed, unread.suffix_unread) = (None, Some(0), 1);
    *world.entry(1) = held(None, Some(unread));
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Inconclusive,
        "a tenure that serves nothing and reports no refusal"
    );
    let rows = [
        (
            "an unread suffix block",
            LoadRefusal::Unreadable,
            Some(unread),
        ),
        ("a load refused before its stage", LoadRefusal::Limits, None),
    ];
    for (row, refusal, account) in rows {
        *world.entry(1) = held(Some(refusal), account);
        assert!(world.entry(1).held_load(), "{row}");
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Unhealthy(Reason::LoadDamage),
            "{row}"
        );
    }
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::LoadDamage))
    );
    assert!(world.now_us < action.admitted_us + bounds().progress_us());
    assert!(gate.unreleased().any(|held| held.id == action.id));
}

/// A renewed tenure whose warm load ended collided or metadata-failed holds and serves nothing, and its host's
/// report carries the hold's final entry at the record's tenure, with the load's account and no refusal. The grade
/// reads that entry as it reads a report with no entry of the shard: inconclusive, whatever the account names. A
/// first damage, a damaged suffix and omitted entries each grade load damage on the serving entry of the same
/// tenure. An entry of either label beside a recovery that reads `refused` or `running` is no final entry of such a
/// hold: the first grades a refused restart, and the second, beside an account that names a first damage, grades
/// load damage. The gate's next tick halts nothing and keeps the action.
#[test]
fn a_renewed_tenure_whose_warm_load_ended_collided_or_metadata_failed_grades_inconclusive() {
    use crate::failover::report::tests::{held_beside, held_unrefused};
    use crate::failover::report::{Metadata, VolumeEntry};
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(20);
    world.complete(&action);
    let serving = *world.entry(1);
    let intact = Retention {
        first_damage: None,
        ..damaged().unwrap()
    };
    let accounts = [
        ("a first damage", damaged().unwrap()),
        (
            "a damaged suffix",
            Retention {
                suffix_damage: 1,
                ..intact
            },
        ),
        (
            "omitted entries",
            Retention {
                omitted: Some(3),
                ..intact
            },
        ),
    ];
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        *world.entry(1) = held_beside(&serving, ending, RecoveryOutcome::Refused);
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Unhealthy(Reason::RestartRefused),
            "{ending:?}: a refused recovery beside the label"
        );
        *world.entry(1) = VolumeEntry {
            retention: damaged(),
            ..held_beside(&serving, ending, RecoveryOutcome::Running)
        };
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Unhealthy(Reason::LoadDamage),
            "{ending:?}: a running recovery beside the label and a first damage"
        );
        for (name, account) in accounts {
            *world.entry(1) = VolumeEntry {
                retention: Some(account),
                ..serving
            };
            assert_eq!(
                grade(&action, &world.observation(), &bounds()),
                Grade::Unhealthy(Reason::LoadDamage),
                "{name} on the serving entry"
            );
            let held = VolumeEntry {
                retention: Some(account),
                ..held_unrefused(&serving, ending)
            };
            assert!(held.held_unrefused_load(), "{ending:?}: {name}");
            *world.entry(1) = held;
            assert_eq!(
                grade(&action, &world.observation(), &bounds()),
                Grade::Inconclusive,
                "{ending:?}: {name}"
            );
        }
    }
    let read = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read.state, State::Verifying, "{:?}", read.reason);
    assert!(gate.unreleased().any(|held| held.id == action.id));
}

/// The final entry of a hold on a collided or metadata-failed load shows the gate neither a takeover nor a lineage
/// recovery of a transfer's target. Both cases start as the cases above the tenure a transfer wrote do, with the
/// owner's exit held and its host's report stale, and put the hold's final entry in the place of the target's
/// serving one, with the recovery part of the sequence that acquired the tenure.
///
/// - A takeover recovery three attempts up, with a standby enrolled again and the window passed, halts nothing and
///   keeps the slot, where the serving entry of that recovery halts `Takeover`.
/// - A completed lineage recovery at the target's own bump, read on one tick, is no reading of the target's
///   recovery: the tick that then reads the target serving one attempt higher after a restart releases nothing,
///   where the same two ticks over a serving entry release the transfer.
#[test]
fn a_target_s_held_load_entry_with_no_refusal_shows_neither_a_takeover_nor_a_lineage_recovery() {
    use crate::failover::report::Metadata;
    use crate::failover::report::RecoveryKind::{Lineage, Restart, Takeover};
    use crate::failover::report::tests::held_unrefused;
    let waiting = (State::Verifying, None, 1);
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let (mut world, mut gate, action) = withdrawn_for_its_handoff();
        let (_, _, admitted) = action.shard;
        world.later(20);
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        world.records.get_mut(&shard(1)).unwrap().attempts = admitted + 2;
        taken_over_by_target(&mut world);
        assert_eq!(world.entry(1).recovery.kind, Some(Takeover));
        let held = held_unrefused(world.entry(1), ending);
        *world.entry(1) = held;
        enrolled_again(&mut world);
        let read = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read.state, read.reason, gate.unreleased().count()),
            waiting,
            "{ending:?}: a takeover recovery three attempts up"
        );

        let (mut world, mut gate, action) = withdrawn_for_its_handoff();
        let (_, _, admitted) = action.shard;
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        world.later(1);
        served_by_target(&mut world, admitted, 2, Some(Lineage));
        let held = held_unrefused(world.entry(1), ending);
        *world.entry(1) = held;
        let first = tick(&mut gate, &mut world, Vec::new());
        world.later(20);
        served_by_target(&mut world, admitted, 3, Some(Restart));
        let second = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            [first, second].map(|read| (read.state, read.reason)),
            [(State::Verifying, None); 2],
            "{ending:?}: a lineage recovery at the own bump, then a restart one above"
        );
        assert_eq!(gate.unreleased().count(), 1, "{ending:?}");
    }
}

#[test]
fn a_renewed_tenure_that_reports_a_read_defect_halts_the_load() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(20);
    world.entry(1).read_defects = Some(3);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Inconclusive,
        "a read defect of the tenure before the restart"
    );
    let before = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(before.state, State::Verifying);
    world.complete(&action);
    world.entry(1).read_defects = Some(0);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Healthy { full: true }
    );
    world.entry(1).read_defects = Some(1);
    assert_eq!(
        grade(&action, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::LoadDamage)
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::LoadDamage))
    );
    assert!(gate.unreleased().any(|held| held.id == action.id));
}

fn saved_world() -> World {
    let mut world = solo();
    super::handed::checkpoint_shard_1(&mut world);
    world
}

#[test]
fn a_renewed_tenure_is_released_only_on_a_known_count_of_zero_read_defects() {
    for transfer in [false, true] {
        let mut world = solo();
        let mut gate = gate();
        let command = match transfer {
            true => handoff(&world, 1, 7),
            false => start(A, release(1, NEW)),
        };
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(20);
        world.complete(&action);
        if transfer {
            world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
        }
        let counts = [
            (None, Grade::Inconclusive),
            (Some(1), Grade::Unhealthy(Reason::LoadDamage)),
            (Some(0), Grade::Healthy { full: true }),
        ];
        for (count, expected) in counts {
            world.entry(1).read_defects = count;
            let graded = grade(&action, &world.observation(), &bounds());
            assert_eq!(graded, expected, "transfer {transfer}, {count:?}");
        }
        world.entry(1).read_defects = None;
        tick(&mut gate, &mut world, Vec::new());
        let unreleased = |gate: &Gate| gate.unreleased().any(|held| held.id == action.id);
        assert!(unreleased(&gate), "transfer {transfer}: no count");
        world.entry(1).read_defects = Some(0);
        world.later(20);
        tick(&mut gate, &mut world, Vec::new());
        assert!(!unreleased(&gate), "transfer {transfer}: a count of zero");
    }
}

#[test]
fn a_renewed_tenure_that_opened_cold_halts_the_load_where_the_admitted_record_named_a_checkpoint() {
    for named in [true, false] {
        let mut world = if named { saved_world() } else { solo() };
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let action = first.admitted[0];
        assert_eq!(action.saved, named);
        world.later(20);
        world.entry(1).retention = None;
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Inconclusive,
            "an open entry with no account at the admitted tenure, named {named}"
        );
        let before = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((before.state, gate.halt()), (State::Verifying, None));
        world.complete(&action);
        world.entry(1).retention = None;
        let (cold, unread) = match named {
            true => (Grade::Unhealthy(Reason::LoadDamage), Grade::Inconclusive),
            false => (Grade::Healthy { full: true }, Grade::Healthy { full: true }),
        };
        world.entry(1).metadata = None;
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            unread,
            "an entry with no metadata outcome and no account, named {named}"
        );
        world.entry(1).metadata = Some(Metadata::Open);
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            cold,
            "an open entry with no account, named {named}"
        );
        let ticked = tick(&mut gate, &mut world, Vec::new());
        let halted = (ticked.state, ticked.reason) == (State::Halted, Some(Reason::LoadDamage));
        assert_eq!(halted, named);
        assert_eq!(gate.unreleased().any(|held| held.id == action.id), named);
    }
}

#[test]
fn a_transfer_whose_target_opened_cold_halts_the_load_whatever_the_admitted_record_named() {
    for named in [true, false] {
        let mut world = if named { saved_world() } else { solo() };
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        assert!(action.saved, "named {named}");
        world.later(20);
        world.complete(&action);
        world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
        world.entry(1).retention = None;
        let ticked = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (ticked.state, ticked.reason),
            (State::Halted, Some(Reason::LoadDamage)),
            "named {named}"
        );
        assert!(gate.unreleased().any(|held| held.id == action.id));
    }
}

/// An action of shard 1 whose renewed tenure opened with no retention account and `metadata`, the gate that admitted
/// it and a gate rebuilt from its row logged without `saved`. The record names no checkpoint. A transfer's owner has
/// no fresh report, so no tick reads the planned exit, which sets `saved` on any row, ahead of that tenure.
fn opened_without_an_account(
    transfer: bool,
    metadata: Option<Metadata>,
) -> (World, Action, [Gate; 2]) {
    let mut world = solo().current();
    let mut admitting = gate();
    let command = match transfer {
        true => handoff(&world, 1, 7),
        false => start(A, release(1, NEW)),
    };
    let action = tick(&mut admitting, &mut world, vec![command]).admitted[0];
    assert_eq!(action.saved, transfer);
    let logged = Action {
        saved: false,
        ..action
    };
    let mut rebuilt = Gate::new(bounds());
    let taken = rebuilt.rebuild([logged], [], None, world.now_us);
    assert_eq!(taken, Ok(()));
    world.hosts.get_mut(&host(1)).unwrap().fresh = !transfer;
    world.later(20);
    world.complete(&action);
    world.entry(1).retention = None;
    world.entry(1).metadata = metadata;
    world.assert_readable();
    (world, action, [admitting, rebuilt])
}

/// The target of a transfer opens its renewed tenure cold. A gate rebuilt from the transfer's row logged without
/// `saved` halts the load and keeps the slot, as the gate that admitted the transfer does. A restart's row that was
/// admitted and logged without `saved`, and that no tick sets it on, is released on the same entry by both gates.
#[test]
fn a_gate_rebuilt_from_a_transfer_logged_without_its_checkpoint_reading_halts_on_a_cold_open() {
    for transfer in [true, false] {
        let (world, action, gates) = opened_without_an_account(transfer, Some(Metadata::Open));
        let ends = gates.map(|mut gate| {
            tick(&mut gate, &mut world.clone(), Vec::new());
            let kept = gate.unreleased().any(|held| held.id == action.id);
            (gate.halt(), kept)
        });
        let halted = transfer.then_some(Reason::LoadDamage);
        assert_eq!(ends, [(halted, transfer); 2], "transfer {transfer}");
    }
}

/// The target of a transfer reports its renewed tenure with no retention account and no metadata outcome, which tells
/// no gate whether it opened cold. The gate that admitted the transfer and a gate rebuilt from its row logged without
/// `saved` grade that entry inconclusive, and each keeps the slot, also once it read the owner's planned exit. Two
/// readings end the wait: a report that holds the account releases the transfer, and an age past the progress bound
/// halts `ProgressUnverified`, where an `Abandon` frees the slot.
#[test]
fn a_gate_rebuilt_from_a_transfer_logged_without_its_checkpoint_reading_waits_for_the_account() {
    let (world, action, gates) = opened_without_an_account(true, None);
    for (of, gate) in ["the gate that admitted it", "a rebuilt gate"]
        .into_iter()
        .zip(gates)
    {
        let (mut world, mut gate) = (world.clone(), gate);
        let held = *gate.unreleased().next().unwrap();
        let graded = grade(&held, &world.observation(), &bounds());
        assert_eq!(graded, Grade::Inconclusive, "{of}");
        for fresh in [false, true] {
            world.hosts.get_mut(&host(1)).unwrap().fresh = fresh;
            world.later(20);
            tick(&mut gate, &mut world, Vec::new());
            let waits = (gate.halt(), gate.unreleased().count());
            assert_eq!(waits, (None, 1), "{of}, the owner's report fresh {fresh}");
        }
        let (mut reported, mut released) = (world.clone(), gate.clone());
        reported.entry(1).retention = kept();
        reported.entry(1).metadata = Some(Metadata::Open);
        reported.later(20);
        reported.assert_readable();
        tick(&mut released, &mut reported, Vec::new());
        let end = (released.halt(), released.unreleased().count());
        assert_eq!(end, (None, 0), "{of}: a report with the account");
        world.later(20_000);
        tick(&mut gate, &mut world, Vec::new());
        let end = (gate.halt(), gate.unreleased().count());
        let overdue = (Some(Reason::ProgressUnverified), 1);
        assert_eq!(end, overdue, "{of}: past the progress bound");
        world.later(1);
        let abandon = vec![Command::Abandon { id: action.id }];
        let abandoned = tick(&mut gate, &mut world, abandon);
        assert_eq!(abandoned.decisions, [Decision::Accepted], "{of}");
        assert_eq!(gate.unreleased().count(), 0, "{of}: abandoned");
    }
}

#[test]
fn a_restart_admitted_ahead_of_its_first_checkpoint_halts_on_a_cold_open_once_a_tick_read_that_checkpoint()
 {
    type Read = fn(&mut World, &Action);
    let readings: [(&str, Read, bool); 3] = [
        (
            "a checkpoint named at the admitted tenure",
            |world, _| super::handed::checkpoint_shard_1(world),
            true,
        ),
        (
            "the planned exit withdrawn",
            |world, action| {
                let entry = world.entry(1);
                entry.exit = exit(action.id, ExitStatus::Withdrawn);
                entry.withdrawal = Some(Withdrawal::Planned);
            },
            true,
        ),
        ("neither", |_, _| {}, false),
    ];
    for (name, read, halts) in readings {
        let mut world = solo();
        let mut gate = gate();
        let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        assert!(!action.saved);
        world.later(1);
        read(&mut world, &action);
        tick(&mut gate, &mut world, Vec::new());
        world.later(20);
        world.complete(&action);
        world.entry(1).retention = None;
        let ticked = tick(&mut gate, &mut world, Vec::new());
        let halted = (ticked.state, ticked.reason) == (State::Halted, Some(Reason::LoadDamage));
        assert_eq!(halted, halts, "{name}");
        let unreleased = gate.unreleased().any(|held| held.id == action.id);
        assert_eq!(unreleased, halts, "{name}");
    }
}

#[test]
fn a_retry_keeps_the_checkpoint_reading_of_the_action_it_replaces_and_reads_the_record_again() {
    let rows = [
        (true, false, true),
        (false, true, true),
        (false, false, false),
    ];
    for (first, again, expected) in rows {
        let mut world = if first { saved_world() } else { solo() };
        let mut gate = gate();
        let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        assert_eq!(action.saved, first);
        world.later(1);
        world.entry(1).exit = exit(action.id, resumed());
        tick(&mut gate, &mut world, Vec::new());
        world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
        if again {
            super::handed::checkpoint_shard_1(&mut world);
        }
        world.later(100);
        let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        assert_eq!((retry.retry, retry.saved), (1, expected), "{first} {again}");
    }
}

#[test]
fn a_rebuild_refuses_a_retry_that_drops_the_checkpoint_reading_of_its_parent() {
    let (world, restart, retry) = retried();
    let target = world.records[&shard(1)].standby.unwrap();
    let kinds = [restart.kind, ActionKind::Transfer { target }];
    for kind in kinds {
        let row = |saved: bool, of: Action| Action { saved, kind, ..of };
        let (parent, dropped) = (row(true, restart), row(false, retry));
        let conflict = Err(RebuildError::Conflict(dropped.id));
        for log in [[parent, dropped], [dropped, parent]] {
            let mut rebuilt = Gate::new(bounds());
            assert_eq!(rebuilt.rebuild(log, [], None, world.now_us), conflict);
        }
        let mut held = Gate::new(bounds());
        held.rebuild([parent], [], None, world.now_us).unwrap();
        let mut successor = Gate::new(bounds());
        let taken = successor.rebuild([dropped], [], held.handover(), world.now_us);
        assert_eq!(taken, conflict, "a parent held from the record");
        for log in [
            [row(false, restart), row(true, retry)],
            [parent, row(true, retry)],
        ] {
            let mut rebuilt = Gate::new(bounds());
            assert_eq!(rebuilt.rebuild(log, [], None, world.now_us), Ok(()));
        }
    }
}

/// A rebuild compares each logged row with the held or the handed one, and checks each first retry against its parent,
/// with the checkpoint readings that the log gives. Behind both it sets the reading of each transfer that it adds and
/// leaves a restart's as it was logged. So a retry without the reading ends the rebuild `Conflict` under a parent that
/// holds it, in either order of the log, and is taken alone, beside a parent without it, and as a copy of a held or a
/// handed retry. Each log that is taken leaves the retry alone unreleased: a transfer's with the reading, a restart's
/// with the one that its row or the held row gives. An unrelated row with no admission report ends the rebuild
/// `Malformed` under its own identity, behind a transfer without the reading as well as ahead of it.
#[test]
fn a_rebuild_sets_a_transfer_s_checkpoint_reading_behind_the_checks_of_each_row_as_it_was_logged() {
    let (world, restart, retry) = retried();
    let target = world.records[&shard(1)].standby.unwrap();
    let kinds = [restart.kind, ActionKind::Transfer { target }];
    let unreported = Action {
        seen: None,
        ..logged(&world, 7, 2)
    };
    let unread = Err(RebuildError::Malformed(unreported.id));
    let mut failed = Vec::new();
    for kind in kinds {
        let row = |saved: bool, of: Action| Action { saved, kind, ..of };
        let (parent, dropped) = (row(true, restart), row(false, retry));
        let (unset, kept) = (row(false, restart), row(true, retry));
        let conflict = Err(RebuildError::Conflict(retry.id));
        let filled = matches!(kind, ActionKind::Transfer { .. });
        let (new, mut heir) = (Gate::new(bounds()), Gate::new(bounds()));
        let (mut held, mut both) = (new.clone(), new.clone());
        held.rebuild([parent], [], None, world.now_us).unwrap();
        both.rebuild([parent, kept], [], None, world.now_us)
            .unwrap();
        heir.rebuild([], [], held.handover(), world.now_us).unwrap();
        let on_new = vec![
            (vec![parent, dropped], conflict),
            (vec![dropped, parent], conflict),
            (vec![dropped], Ok(filled)),
            (vec![unset, dropped], Ok(filled)),
            (vec![dropped, unset], Ok(filled)),
            (vec![unset, kept], Ok(true)),
            (vec![unset, unreported], unread),
            (vec![unreported, unset], unread),
            (vec![parent, kept], Ok(true)),
        ];
        // Beside a record, a row that repeats none of its rows is refused, a retry that kept its parent's reading too.
        let beside_parent = vec![(vec![dropped], conflict), (vec![kept], conflict)];
        // A gate that took the record with an empty log compares a later log's retry with the parent it holds.
        let under_parent = vec![(vec![dropped], conflict), (vec![kept], Ok(true))];
        let repeated = vec![(vec![dropped], Ok(true)), (vec![kept], Ok(true))];
        let gates = [
            ("a new gate", &new, None, on_new),
            ("the parent's record", &new, Some(&held), beside_parent),
            ("a parent held from the record", &heir, None, under_parent),
            ("the row held", &both, None, repeated.clone()),
            ("the row handed", &new, Some(&both), repeated),
        ];
        for (of, gate, earlier, logs) in gates {
            for (log, expected) in logs {
                let rows: Vec<_> = log.iter().map(|row| (row.retry, row.saved)).collect();
                let mut gate = gate.clone();
                let rebuilt = gate.rebuild(log, [], earlier.map(Gate::handover), world.now_us);
                let held: Vec<_> = gate.unreleased().map(|row| (row.id, row.saved)).collect();
                let taken = expected.is_ok_and(|saved| held == [(retry.id, saved)]);
                let end = (rebuilt, gate.rebuilt(), taken);
                if end != (expected.map(drop), expected.is_ok(), expected.is_ok()) {
                    failed.push(format!(
                        "{kind:?}, {of}, rows {rows:?}: {rebuilt:?}, held {held:?}"
                    ));
                }
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

/// A rebuild that sets a logged transfer's checkpoint reading still ends each later log by the readings that the rows
/// were logged with. A tick stands between the two logs of a row, over a record that names no checkpoint or, in the
/// last row, one at the admitted tenure, by which the tick sets the reading itself. A retry without the reading is
/// taken beside its parent in one log, and in a later one. The transfer with the reading differs from the row logged
/// without it, on the gate that took that row and on a gate that takes its record. Behind the tick that set the
/// reading the retry without it ends the rebuild `Conflict`. Each log that is taken leaves every row with the reading.
#[test]
fn a_rebuild_ends_each_log_by_the_checkpoint_readings_that_its_rows_were_logged_with() {
    let mut world = solo();
    let command = handoff(&world, 1, 7);
    let with = tick(&mut gate(), &mut world, vec![command]).admitted[0];
    let without = Action {
        saved: false,
        ..with
    };
    let retry = Action {
        id: super::super::gate::retry_identity(with.id, 1),
        retry: 1,
        ..without
    };
    let conflict = |row: Action| Err(RebuildError::Conflict(row.id));
    let histories = [
        (false, vec![vec![without, retry]], Ok(())),
        (false, vec![vec![without], vec![without, retry]], Ok(())),
        (false, vec![vec![without], vec![with]], conflict(with)),
        (
            true,
            vec![vec![without], vec![without, retry]],
            conflict(retry),
        ),
    ];
    let mut failed = Vec::new();
    for (named, mut logs, expected) in histories {
        let (mut world, mut gate) = (world.clone(), Gate::new(bounds()));
        let last = logs.pop().unwrap();
        for log in logs {
            assert_eq!(gate.rebuild(log, [], None, world.now_us), Ok(()));
            if named {
                super::handed::checkpoint_shard_1(&mut world);
            }
            world.later(1);
            tick(&mut gate, &mut world, Vec::new());
        }
        let rows: Vec<_> = last.iter().map(|row| (row.retry, row.saved)).collect();
        let rebuilt = gate.rebuild(last, [], None, world.now_us);
        let held: Vec<_> = gate
            .unreleased()
            .map(|row| (row.retry, row.saved))
            .collect();
        if rebuilt != expected || held.iter().any(|&(_, saved)| !saved) {
            failed.push(format!(
                "named {named}, rows {rows:?}: {rebuilt:?}, held {held:?}"
            ));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));

    let mut gate = Gate::new(bounds());
    gate.rebuild([without], [], None, world.now_us).unwrap();
    for (row, expected) in [(with, conflict(with)), (without, Ok(()))] {
        let mut heir = Gate::new(bounds());
        let taken = heir.rebuild([row], [], gate.handover(), world.now_us);
        assert_eq!(taken, expected, "a handed row, logged {}", row.saved);
    }
}

/// A gate that holds a transfer logged without its checkpoint reading admits the transfer's retry with the reading, as
/// a retry keeps its parent's. The log of the two rows is that gate's own, and it rebuilds the gate. It rebuilds a new
/// gate and a gate rebuilt from the transfer's row alone as well, neither of which admitted the retry.
#[test]
fn a_gate_takes_the_log_of_the_retry_it_admitted_under_a_transfer_logged_without_its_checkpoint_reading()
 {
    let mut world = solo();
    let command = handoff(&world, 1, 7);
    let transfer = Action {
        saved: false,
        ..tick(&mut gate(), &mut world, vec![command]).admitted[0]
    };
    let (new, mut holder) = (Gate::new(bounds()), Gate::new(bounds()));
    let taken = holder.rebuild([transfer], [], None, world.now_us);
    assert_eq!(taken, Ok(()));
    let mut admitting = holder.clone();
    world.later(1);
    world.entry(1).exit = exit(transfer.id, resumed());
    tick(&mut admitting, &mut world, Vec::new());
    world.later(100);
    let admitted = tick(&mut admitting, &mut world, Vec::new()).admitted[0];
    assert_eq!(admitted.retry, 1);
    let retry = Action {
        saved: true,
        ..admitted
    };
    let ends = [admitting, new, holder]
        .map(|mut gate| gate.rebuild([transfer, retry], [], None, world.now_us));
    assert_eq!(ends, [Ok(()); 3]);
    assert_eq!(admitted, retry, "the row as the gate handed it out");
}

#[test]
fn a_gate_rebuilt_from_the_log_alone_or_from_the_record_alone_keeps_the_checkpoint_reading() {
    for record_alone in [false, true] {
        let mut world = saved_world();
        let mut first = gate();
        let action = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        assert!(action.saved);
        world.later(1);
        let mut rebuilt = Gate::new(bounds());
        let taken = match record_alone {
            true => rebuilt.rebuild([], [], first.handover(), world.now_us),
            false => rebuilt.rebuild([action], [], None, world.now_us),
        };
        assert_eq!(taken, Ok(()));
        assert!(rebuilt.unreleased().all(|held| held.saved));
        world.later(20);
        world.complete(&action);
        world.entry(1).retention = None;
        tick(&mut rebuilt, &mut world, Vec::new());
        assert_eq!(
            rebuilt.halt(),
            Some(Reason::LoadDamage),
            "record alone {record_alone}"
        );
        let unreleased: Vec<_> = rebuilt.unreleased().map(|held| held.id).collect();
        assert_eq!(unreleased, [action.id]);
    }
}

#[test]
fn a_rebuild_refuses_rows_that_leave_more_unverified_actions_than_one_per_zone_host() {
    let world = World::new();
    let row = |at: usize| Action {
        id: ExitOperation::new((at as u128 + 1).to_be_bytes()).unwrap(),
        ..logged(&world, 7, 1)
    };
    let max = crate::failover::zone_loop::directory::MAX_HOSTS;
    let mut gate = Gate::new(bounds());
    gate.rebuild((0..max).map(row), [], None, world.now_us)
        .unwrap();
    assert_eq!(
        gate.rebuild((0..max).map(row), [], None, world.now_us),
        Ok(()),
        "a repeated log adds no row"
    );
    assert_eq!(
        gate.rebuild([row(max)], [], None, world.now_us),
        Err(RebuildError::Length),
        "one more row than a zone's hosts, over two logs"
    );
    assert_eq!(gate.unreleased().count(), max);
    // Each new row of one log counts toward the bound: a gate one row short of it counts the first of two new rows,
    // refuses the log at the second and keeps none of the log's rows.
    let mut short = Gate::new(bounds());
    short
        .rebuild((0..max - 1).map(row), [], None, world.now_us)
        .unwrap();
    assert_eq!(
        short.rebuild([row(max - 1), row(max)], [], None, world.now_us),
        Err(RebuildError::Length)
    );
    assert_eq!(short.unreleased().count(), max - 1);
}

#[test]
fn a_rebuilt_restart_of_a_later_color_is_deliverable_under_its_release_s_earlier_color() {
    let mut world = solo();
    let mut first = gate();
    run_to_done(&mut first, &mut world, start(A, release(1, NEW)));
    world.later(20);
    let begun = tick(&mut first, &mut world, vec![start(B, release(1, NEW))]);
    let row = begun.admitted[0];
    assert_eq!(world.hosts[&row.host].placement.color, B);
    let mut restarted = Gate::new(bounds());
    restarted.rebuild([row], [], None, world.now_us).unwrap();
    world.later(1);
    let later = tick(&mut restarted, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(
        later.decisions,
        [Decision::Refused(Reason::Order)],
        "a rebuilt gate holds no evidence of the earlier color"
    );
    assert_eq!(
        restarted.deliverable(row.id, &world.observation()),
        Err(Reason::Authorization)
    );
    let earlier = tick(&mut restarted, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(earlier.decisions, [Decision::Accepted]);
    assert_eq!(
        (earlier.state, earlier.reason, earlier.admitted.len()),
        (State::Verifying, Some(Reason::Canary), 0),
        "the restored row is the release's canary, so the grant's color admits nothing before it"
    );
    assert_eq!(restarted.deliverable(row.id, &world.observation()), Ok(()));
}

#[test]
fn a_reinstalled_release_proposes_a_retried_shard_at_its_new_tenure_once_its_retry_is_forgotten() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![only_color_a(1)]);
    let parent = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    world.later(20);
    world.complete(&retry);
    let rest = run_to_done(&mut gate, &mut world, only_color_a(1));
    assert_eq!(rest, [(1, 5)]);
    assert_eq!(
        run_to_done(&mut gate, &mut world, only_color_a(2)),
        [(1, 1), (1, 5)],
        "the start of release 2 forgets the verified retry and keeps its replaced parent"
    );
    world.later(20);
    let commands = vec![
        Command::Abandon { id: retry.id },
        Command::Abandon { id: parent.id },
    ];
    let kept = tick(&mut gate, &mut world, commands);
    assert_eq!(
        kept.decisions,
        [Decision::Refused(Reason::Unknown), Decision::Accepted],
        "the accounting holds the replaced parent without its retry"
    );
    let again = run_to_done(&mut gate, &mut world, only_color_a(1));
    assert_eq!(
        again,
        [(1, 1), (1, 5)],
        "the record stands at a later tenure than the replaced parent's, so the shard takes a new identity"
    );
}

/// A gate with both caps at one and a spacing bound of 1,000.
fn spaced_gate() -> Gate {
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    gate
}

/// A `Start` of release 2 inside the spacing of release 1's restart of shard 5 keeps that row for the spacing, and
/// release 2 then restarts both shards of host 1. When release 1 is installed again the kept row is evidence of
/// nothing, so release 1 restarts both shards again.
#[test]
fn a_reinstalled_release_restarts_a_shard_whose_restart_was_kept_for_the_spacing_through_another_release()
 {
    let mut world = solo();
    let mut gate = spaced_gate();
    let both = [(1, 1), (1, 5)];
    let first = run_every(&mut gate, &mut world, only_color_a(1), 300);
    assert_eq!(pairs(&first), both);
    let kept = first[1];
    assert!(
        world.now_us + 300 < kept.admitted_us + 1_000,
        "the next tick stands inside the spacing of release 1's restart of shard 5"
    );
    let between = run_every(&mut gate, &mut world, only_color_a(2), 300);
    assert_eq!(pairs(&between), both, "release 2 restarts both shards");
    world.later(300);
    let abandons = vec![
        Command::Abandon { id: first[0].id },
        Command::Abandon { id: kept.id },
    ];
    let receipts = tick(&mut gate, &mut world, abandons);
    assert_eq!(
        receipts.decisions,
        [Decision::Refused(Reason::Unknown), Decision::Accepted],
        "the start of release 2 forgot the restart of shard 1 and kept the restart of shard 5"
    );
    let again = run_every(&mut gate, &mut world, only_color_a(1), 300);
    assert_eq!(
        pairs(&again),
        both,
        "the kept row is no evidence of the release installed again"
    );
    world.later(300);
    let forgotten = tick(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: kept.id }],
    );
    assert_eq!(
        forgotten.decisions,
        [Decision::Refused(Reason::Unknown)],
        "the second start of release 1 found the kept row past its spacing and dropped it"
    );
}

/// A rebuild may restore a restart of another release than the installed one. Release 2 is installed when the
/// restored restart of shard 5 under release 1 verifies, and release 2 then restarts shard 5 itself. The restored
/// row is no evidence of release 1 when release 1 is installed after release 2: release 1 restarts both shards.
#[test]
fn a_restored_restart_that_verified_under_another_release_s_install_is_no_evidence_of_its_own() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![only_color_a(2)]).admitted[0];
    world.later(20);
    world.complete(&first);
    let restored = logged(&world, 7, 5);
    gate.rebuild([restored], [], None, world.now_us).unwrap();
    let busy = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (busy.state, busy.reason, busy.admitted.len()),
        (State::Verifying, Some(Reason::Busy), 0),
        "release 2's restart of shard 5 waits for the restored restart"
    );
    world.later(20);
    world.complete(&restored);
    let rest = run_to_done(&mut gate, &mut world, only_color_a(2));
    assert_eq!(
        rest,
        [(1, 5)],
        "release 2 restarts shard 5 after the restored restart verified"
    );
    let own = run_to_done(&mut gate, &mut world, only_color_a(1));
    assert_eq!(own, [(1, 1), (1, 5)]);
}

/// A `Start` of a later color reads the earlier colors done from the release's evidence. Release 1 verifies color
/// A's one shard, a `Start` of release 2 inside that restart's spacing keeps the row, and release 2 restarts the
/// shard. The kept row is no evidence of release 1 installed again, so its color B is refused until color A reads
/// done again.
#[test]
fn a_reinstalled_release_reads_no_color_done_from_a_restart_kept_for_the_spacing_through_another_release()
 {
    let mut world = solo();
    world.records.remove(&shard(5));
    let mut gate = spaced_gate();
    let only = [(1, 1)];
    let first = run_every(&mut gate, &mut world, start(A, release(1, NEW)), 300);
    assert_eq!(pairs(&first), only);
    assert!(
        world.now_us + 300 < first[0].admitted_us + 1_000,
        "the next tick stands inside the spacing of release 1's restart"
    );
    let between = run_every(&mut gate, &mut world, start(A, release(2, NEW)), 300);
    assert_eq!(pairs(&between), only, "release 2 restarts the shard");
    world.later(300);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(
        (later.decisions, later.admitted),
        (vec![Decision::Refused(Reason::Order)], vec![]),
        "color A of the release installed again holds no evidence"
    );
}

/// A `Start` of a later color reads the earlier colors done before it installs its release. Release 2 is installed
/// when the restored restarts of both shards under release 1 verify, and release 2 then restarts both shards
/// itself. The install of release 1 ends the evidence of the restored rows, so the `Start` of its color B reads
/// color A done from none of them and is refused.
#[test]
fn a_start_of_a_later_color_reads_no_color_done_from_restored_restarts_that_verified_under_another_release()
 {
    let mut world = solo();
    let mut gate = gate();
    world.inputs.hosts = true;
    let held = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(
        (held.decisions, held.admitted.len()),
        (vec![Decision::Accepted], 0),
        "release 2 is installed and the hosts input holds its first restart"
    );
    let restored = [logged(&world, 7, 1), logged(&world, 8, 5)];
    gate.rebuild(restored, [], None, world.now_us).unwrap();
    for row in &restored {
        world.later(20);
        world.complete(row);
        tick(&mut gate, &mut world, Vec::new());
    }
    assert_eq!(
        gate.unreleased().count(),
        0,
        "both restored restarts verified while release 2 was installed"
    );
    world.inputs.hosts = false;
    let between = run_to_done(&mut gate, &mut world, start(A, release(2, NEW)));
    assert_eq!(between, [(1, 1), (1, 5)], "release 2 restarts both shards");
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(
        (later.decisions, later.admitted),
        (vec![Decision::Refused(Reason::Order)], vec![]),
        "color A of release 1 holds no evidence once release 1 is installed after release 2"
    );
}

/// A color whose hosts own no shard reads done on no evidence, so the install of another release id ends nothing
/// that the color's reading stood on: over release 2's wave, a `Start` of release 1's color B is accepted where
/// color A owns no shard.
#[test]
fn a_start_of_a_later_color_over_another_release_s_wave_reads_a_color_that_owns_no_shard_done() {
    let mut world = solo();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    let mut gate = gate();
    let other = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(other.decisions, [Decision::Accepted]);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&later), [(3, 3)]);
}

/// An `Abandon` ends a restart that is not its release's canary, and another release then restarts both shards.
/// When release 1 is installed again the abandoned row is an action of its earlier install: the release waits on
/// its first new restart as its canary.
#[test]
fn a_release_installed_again_reads_no_restart_abandoned_under_its_earlier_install_as_its_canary() {
    let mut world = solo();
    let mut gate = gate();
    let canary = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(20);
    world.complete(&canary);
    let second = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!(pairs(&[canary, second]), [(1, 1), (1, 5)]);
    world.later(20);
    let abandon = Command::Abandon { id: second.id };
    let ended = tick(&mut gate, &mut world, vec![abandon.clone()]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    resumed_in_place(&mut world, &second, cancel_identity(second.id));
    let between = run_to_done(&mut gate, &mut world, only_color_a(2));
    assert_eq!(between, [(1, 1), (1, 5)], "release 2 restarts both shards");
    world.later(20);
    let again = tick(&mut gate, &mut world, vec![only_color_a(1), abandon]);
    assert_eq!(
        again.decisions,
        [Decision::Accepted, Decision::Refused(Reason::Unknown)],
        "the abandoned row left once release 2 restarted its shard"
    );
    assert_eq!(
        (again.state, again.reason, admitted_pairs(&again)),
        (State::Admitting, None, vec![(1, 1)]),
        "the first new restart of release 1 waits on no row of its earlier install"
    );
    world.complete(&again.admitted[0]);
    let rest = run_to_done(&mut gate, &mut world, only_color_a(1));
    assert_eq!(rest, [(1, 5)]);
}

/// A rebuilt gate holds no wave, so a restored restart abandoned before its release's first `Start` is an action
/// of that install. Abandoned as the release's first row it stays the canary, and the release admits no other
/// shard.
#[test]
fn a_restored_restart_abandoned_before_its_release_s_first_start_stays_its_canary() {
    let mut world = solo();
    let mut first = gate();
    let restored = tick(&mut first, &mut world, vec![only_color_a(1)]).admitted[0];
    let mut restarted = Gate::new(bounds());
    restarted
        .rebuild([restored], [], None, world.now_us)
        .unwrap();
    world.later(20);
    let commands = vec![Command::Abandon { id: restored.id }, only_color_a(1)];
    let started = tick(&mut restarted, &mut world, commands);
    assert_eq!(started.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(
        (started.state, started.reason, started.admitted.len()),
        (State::Verifying, Some(Reason::Canary), 0)
    );
}

/// A rebuilt gate holds no wave, and the first `Start` it takes installs a release under no other. A restored
/// restart of release 1 that reads verified on the tick of that `Start`, ahead of the command, is release 1's
/// evidence: the wave goes on to the host's next shard.
#[test]
fn a_restored_restart_that_verified_before_its_release_s_first_start_is_its_evidence() {
    let mut world = solo();
    let mut first = gate();
    let restored = tick(&mut first, &mut world, vec![only_color_a(1)]).admitted[0];
    let mut restarted = Gate::new(bounds());
    restarted
        .rebuild([restored], [], None, world.now_us)
        .unwrap();
    world.later(20);
    world.complete(&restored);
    let started = tick(&mut restarted, &mut world, vec![only_color_a(1)]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&started), [(1, 5)]);
}

/// A `Start` of the installed release under a new authorization installs no other release id, so the release's
/// verified restarts stay its evidence: the wave goes on to the host's next shard.
#[test]
fn a_start_of_the_installed_release_under_a_new_authorization_keeps_its_evidence() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(20);
    world.complete(&first);
    let Command::Start {
        release,
        mut authorization,
        ..
    } = only_color_a(1)
    else {
        unreachable!("only_color_a builds a Start");
    };
    authorization.until_us += 1;
    let command = Command::Start {
        order: mint(),
        release,
        authorization,
    };
    let renewed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&renewed), [(1, 5)]);
}

/// Among the wave's candidates the hosts that hold an action of the installed release come first. A restart kept
/// for the spacing through another release's install is an action of no release: on the first tick that host 2's
/// spacing has passed, the release installed again admits host 1's shard, in host order.
#[test]
fn a_restart_kept_for_the_spacing_through_another_release_puts_its_host_ahead_of_no_other() {
    let mut world = World::new();
    let mut gate = spaced_gate();
    let first = run_every(&mut gate, &mut world, only_color_a(1), 300);
    assert_eq!(pairs(&first), [(1, 1), (1, 5), (2, 2)]);
    let kept = first[2];
    world.inputs.hosts = true;
    world.later(600);
    let other = tick(&mut gate, &mut world, vec![only_color_a(2)]);
    world.later(50);
    let again = tick(&mut gate, &mut world, vec![only_color_a(1)]);
    assert!(
        world.now_us < kept.admitted_us + 1_000,
        "both starts stand inside the spacing of host 2's restart"
    );
    for held in [other, again] {
        assert_eq!(held.decisions, [Decision::Accepted]);
        assert_eq!(
            (held.state, held.reason, held.admitted.len()),
            (State::Held, Some(Reason::Hosts), 0)
        );
    }
    world.inputs.hosts = false;
    world.later(50);
    assert_eq!(world.now_us, kept.admitted_us + 1_000);
    let next = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&next), [(1, 1)]);
}

#[test]
fn a_restart_verified_without_full_evidence_that_then_reports_a_hold_halts_the_wave() {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    world.later(20);
    world.complete(&second.admitted[0]);
    world.records.get_mut(&shard(5)).unwrap().checkpoint = None;
    world.inputs.hosts = true;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (basic.state, basic.reason, gate.unreleased().count()),
        (State::Held, Some(Reason::Hosts), 0),
        "basic evidence released the second restart under a zone hold"
    );
    world.later(20);
    world.inputs.hosts = false;
    world.entry(5).hold = Some(crate::failover::report::Hold::Held);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, admitted_pairs(&held)),
        (State::Halted, Some(Reason::RestartRefused), vec![])
    );
}

#[test]
fn a_release_whose_color_order_repeats_a_color_is_refused() {
    let mut world = World::new();
    let mut gate = gate();
    let mut repeated = release(1, NEW);
    repeated.colors = vec![A, B, A];
    for color in [A, B] {
        let outcome = tick(&mut gate, &mut world, vec![start(color, repeated.clone())]);
        assert_eq!(
            outcome.decisions,
            [Decision::Refused(Reason::Authorization)]
        );
        assert_eq!(
            (outcome.state, outcome.reason, outcome.admitted.len()),
            (State::Idle, Some(Reason::NoWave), 0)
        );
    }
}

#[test]
fn a_rebuild_refuses_two_rows_of_one_identity_with_different_stamps_in_either_order() {
    let world = World::new();
    let one = logged(&world, 7, 1);
    let later = Action {
        admitted_us: one.admitted_us + 1,
        ..one
    };
    for log in [[one, later], [later, one]] {
        let mut restarted = Gate::new(bounds());
        assert_eq!(
            restarted.rebuild(log, [], None, world.now_us + 10),
            Err(RebuildError::Conflict(one.id))
        );
    }
    let ahead = Action {
        admitted_us: world.now_us + 100,
        ..one
    };
    let further = Action {
        admitted_us: world.now_us + 200,
        ..one
    };
    let mut restarted = Gate::new(bounds());
    restarted.rebuild([ahead], [], None, world.now_us).unwrap();
    assert_eq!(
        restarted.rebuild([ahead, further], [], None, world.now_us + 10),
        Err(RebuildError::Conflict(one.id)),
        "two stamps of one row in one log, each above the accounted one"
    );
    assert_eq!(
        restarted.rebuild([ahead, ahead], [], None, world.now_us + 10),
        Ok(())
    );
    assert_eq!(restarted.unreleased().count(), 1);
}

/// A logged row repeats an accounted row of its identity only under the stamp that row was logged with. A second
/// call that logs the row under another stamp is refused in either order of the two calls, below the gate's clock
/// and above it, and a call that logs the first stamp again repeats the row.
#[test]
fn a_rebuild_refuses_an_accounted_row_logged_under_another_stamp_in_either_order_of_the_calls() {
    let world = World::new();
    let one = logged(&world, 7, 1);
    let stamped = |by: i64| Action {
        admitted_us: one.admitted_us.checked_add_signed(by).unwrap(),
        ..one
    };
    for (first, second) in [(-500, 0), (0, -500), (100, 200), (200, 100)] {
        let mut restarted = Gate::new(bounds());
        restarted
            .rebuild([stamped(first)], [], None, world.now_us)
            .unwrap();
        assert_eq!(
            restarted.rebuild([stamped(second)], [], None, world.now_us + 10),
            Err(RebuildError::Conflict(one.id)),
            "stamps {first} then {second} from the gate's clock"
        );
        let replayed = restarted.rebuild([stamped(first)], [], None, world.now_us + 10);
        assert_eq!(replayed, Ok(()), "the stamp {first} again");
        assert_eq!(restarted.unreleased().count(), 1);
    }
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let admitted = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    assert_eq!(
        gate.rebuild([admitted], [], None, world.now_us),
        Ok(()),
        "a row the gate admitted repeats under its admission time"
    );
    assert_eq!(gate.unreleased().copied().collect::<Vec<_>>(), [admitted]);
}

/// Release 1's color A over the four-host zone, with `spacing_us` between one host's admissions: the canary (host 1,
/// shard 1) holds full evidence and host 1's second restart (shard 5) holds basic evidence without a checkpoint of
/// its new tenure, read under a zone hold that the returned world has cleared.
fn second_restart_between_basic_and_full_evidence(spacing_us: u64) -> (World, Gate) {
    let mut world = World::new();
    let mut gate =
        Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, spacing_us, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    world.later(spacing_us);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20 + spacing_us);
    world.complete(&first.admitted[0]);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&second), [(1, 5)]);
    world.later(20);
    world.complete(&second.admitted[0]);
    world.records.get_mut(&shard(5)).unwrap().checkpoint = None;
    world.inputs.hosts = true;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (basic.state, basic.reason, gate.unreleased().count()),
        (State::Held, Some(Reason::Hosts), 0)
    );
    world.later(20);
    world.inputs.hosts = false;
    (world, gate)
}

#[test]
fn each_fault_of_a_restart_between_basic_and_full_evidence_halts_until_a_resume_that_finds_it_cleared()
 {
    type Spoil = fn(&mut World, u32);
    let cases: [(&str, Spoil, Reason); 8] = [
        (
            "read defect",
            |world, at| world.entry(at).read_defects = Some(1),
            Reason::LoadDamage,
        ),
        (
            "takeover recovery",
            |world, at| {
                world.entry(at).recovery.kind =
                    Some(crate::failover::report::RecoveryKind::Takeover);
            },
            Reason::Takeover,
        ),
        (
            "refused recovery",
            |world, at| world.entry(at).recovery.outcome = Some(RecoveryOutcome::Refused),
            Reason::RestartRefused,
        ),
        (
            "held tenure",
            |world, at| world.entry(at).hold = Some(crate::failover::report::Hold::Held),
            Reason::RestartRefused,
        ),
        (
            "load damage",
            |world, at| world.entry(at).retention = damaged(),
            Reason::LoadDamage,
        ),
        (
            "retirement request",
            |world, at| {
                let state = (
                    ShardState::RetirementRequested,
                    Some(Blocker::RetirementRequested),
                );
                world.states.insert(shard(at), state);
            },
            Reason::RestartRefused,
        ),
        (
            "recorded holder hold",
            |world, at| {
                let state = (ShardState::Protected, Some(Blocker::RecordedHolderHold));
                world.states.insert(shard(at), state);
            },
            Reason::RestartRefused,
        ),
        (
            "device hold",
            |world, at| {
                let state = (ShardState::Protected, Some(Blocker::DeviceFailureHold));
                world.states.insert(shard(at), state);
            },
            Reason::RestartRefused,
        ),
    ];
    for (name, spoil, reason) in cases {
        let (clean, mut gate) = second_restart_between_basic_and_full_evidence(0);
        let mut world = clean.clone();
        spoil(&mut world, 5);
        let halted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (halted.state, halted.reason, admitted_pairs(&halted)),
            (State::Halted, Some(reason), vec![]),
            "{name}"
        );
        world.later(1);
        let standing = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (standing.state, standing.reason),
            (State::Halted, Some(reason)),
            "{name}: a resume latches the standing fault again"
        );
        world.entries = clean.entries.clone();
        world.states = clean.states.clone();
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.state, admitted_pairs(&resumed)),
            (State::Admitting, vec![(2, 2)]),
            "{name}: the cleared fault lets the wave go on"
        );
        let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(0);
        spoil(&mut world, 1);
        let full = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (full.state, admitted_pairs(&full), gate.halt()),
            (State::Admitting, vec![(2, 2)], None),
            "{name}: the canary's full evidence ended its watch"
        );
    }
}

#[test]
fn a_canary_between_basic_and_full_evidence_waits_past_the_progress_bound_and_halts_on_a_refused_recovery()
 {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    world.later(10_001);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (waiting.state, waiting.reason, gate.halt()),
        (State::Verifying, Some(Reason::Canary), None),
        "the progress bound times unreleased actions alone"
    );
    world.later(1);
    world.entry(1).recovery.outcome = Some(RecoveryOutcome::Refused);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::RestartRefused))
    );
}

#[test]
fn a_rollback_proceeds_while_a_restart_of_the_release_before_it_still_reports_its_fault() {
    let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(1_000_000);
    world.entry(5).hold = Some(crate::failover::report::Hold::Held);
    let held = (ShardState::Protected, Some(Blocker::RestartHeld));
    world.states.insert(shard(5), held);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::RestartRefused))
    );
    world.later(1);
    let cleared = tick(&mut gate, &mut world, vec![rollback_to_old(3)]);
    assert_eq!(cleared.decisions, [Decision::Accepted]);
    assert_eq!(
        (cleared.state, admitted_pairs(&cleared), gate.halt()),
        (State::Admitting, vec![(2, 2)], None),
        "release 1's restart stays in the accounting for its spacing and halts nothing under release 3"
    );
    world.later(1);
    let later = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (later.state, later.reason, gate.halt()),
        (State::Verifying, Some(Reason::Canary), None)
    );
}

fn rollback_to_old(id: u64) -> Command {
    Command::Rollback {
        order: mint(),
        release: release(id, OLD),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: OLD,
            until_us: u64::MAX,
        },
    }
}

#[test]
fn a_rollback_on_the_tick_that_completes_a_restart_of_the_release_before_it_latches_no_halt_for_it()
{
    for rolled in [false, true] {
        let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(1_000_000);
        let held = (ShardState::Protected, Some(Blocker::RestartHeld));
        world.states.insert(shard(5), held);
        let halted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (halted.state, halted.reason),
            (State::Halted, Some(Reason::RestartRefused)),
            "a held restart on the shard of release 1's restart at basic evidence"
        );
        assert_eq!(gate.watchable().collect::<Vec<_>>(), [shard(5)]);
        world.later(1);
        let record = world.records.get_mut(&shard(5)).unwrap();
        let session = session_of(record.generation.get() as u32, record.attempts * 2);
        record.checkpoint = Some(NamedCheckpoint {
            session,
            ..NamedCheckpoint::default()
        });
        if !rolled {
            let completed = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(completed.state, State::Halted);
            assert_eq!(
                gate.watchable().next(),
                None,
                "the tick's grading reads the restart's full evidence"
            );
            continue;
        }
        let cleared = tick(&mut gate, &mut world, vec![rollback_to_old(3)]);
        assert_eq!(cleared.decisions, [Decision::Accepted]);
        assert_eq!(
            (cleared.state, admitted_pairs(&cleared), gate.halt()),
            (State::Admitting, vec![(2, 2)], None),
            "the install ends release 1's restart, so its shard's blocker halts nothing under release 3"
        );
    }
}

#[test]
fn a_resume_on_the_tick_that_abandons_the_halting_action_finds_its_shard_s_blocker_cleared() {
    let abandon = Command::Abandon { id: operation(7) };
    for commands in [
        vec![abandon.clone(), resumption()],
        vec![resumption(), abandon],
    ] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let first = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        world.later(1);
        let held = (ShardState::Protected, Some(Blocker::RestartHeld));
        world.states.insert(shard(1), held);
        let halted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (halted.state, halted.reason),
            (State::Halted, Some(Reason::RestartRefused)),
            "a held restart on the shard of the unreleased transfer"
        );
        world.later(1);
        let cleared = tick(&mut gate, &mut world, commands);
        assert_eq!(cleared.decisions, [Decision::Accepted, Decision::Accepted]);
        assert_eq!(
            (cleared.state, cleared.reason, gate.halt()),
            (State::Idle, Some(Reason::NoWave), None),
            "the abandon ends the transfer's watch, so its shard's blocker halts nothing behind the resume"
        );
    }
}

#[test]
fn a_restart_whose_shard_a_transfer_moved_before_full_evidence_halts_nothing() {
    let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(0);
    let command = handoff(&world, 5, 7);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(1, 5)]);
    world.later(20);
    world.complete(&moved.admitted[0]);
    world.records.get_mut(&shard(5)).unwrap().standby = Some(host(2));
    let verified = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&verified), [(2, 2)]);
    assert!(gate.unreleased().all(|action| action.id != operation(7)));
    world.later(20);
    let (_, left) = world.departed.last_mut().unwrap();
    left.hold = Some(crate::failover::report::Hold::Held);
    let quiet = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(quiet.state, State::Halted);
    assert_eq!(gate.halt(), None);
}

/// Flips `at`'s record to the next generation on its owner, as a replacement volume attached to the live owner
/// does: the first tenure of the new generation, serving, with a checkpoint of that tenure.
fn flip_on_its_owner(world: &mut World, at: u32) {
    let mut record = world.records[&shard(at)];
    record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
    record.attempts = 1;
    record.checkpoint = Some(NamedCheckpoint {
        session: session_of(record.generation.get() as u32, 2),
        ..NamedCheckpoint::default()
    });
    world.put(record);
}

#[test]
fn a_restart_whose_shard_flipped_on_its_host_before_full_evidence_is_proposed_again_at_the_new_tenure()
 {
    let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(0);
    flip_on_its_owner(&mut world, 5);
    flip_on_its_owner(&mut world, 1);
    let order = run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    assert_eq!(
        order,
        [(1, 5), (2, 2)],
        "basic evidence of the earlier generation is no evidence for shard 5's new tenure; shard 1's full evidence stands"
    );
    world.later(20);
    world.entry(5).hold = Some(crate::failover::report::Hold::Held);
    let started = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(
        gate.halt(),
        None,
        "the earlier generation's restart is watched no longer"
    );
}

#[test]
fn a_canary_whose_shard_flipped_on_its_host_before_full_evidence_holds_the_wave_as_moved() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(basic.reason, Some(Reason::Canary));
    world.later(20);
    flip_on_its_owner(&mut world, 1);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, held.admitted, held.hold_alarm),
        (State::Held, Some(Reason::Moved), vec![], false)
    );
    world.later(5_000);
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (alarmed.state, alarmed.reason, alarmed.hold_alarm),
        (State::Held, Some(Reason::Moved), true)
    );
    world.later(20);
    let next = tick(&mut gate, &mut world, vec![only_color_a(2)]);
    assert_eq!(next.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&next), [(1, 1)]);
}

#[test]
fn a_flip_on_a_host_whose_slot_another_host_took_waits_for_that_host_and_then_restarts_its_shard() {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut gate = gate();
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![start(A, release(1, NEW))];
    let mut order = Vec::new();
    for _ in 0..3 {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
            if action.shard.0 == shard(5) {
                world.records.get_mut(&shard(5)).unwrap().checkpoint = None;
            }
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        order.extend(admitted_pairs(&outcome));
        pending.extend(outcome.admitted.iter().copied());
    }
    assert_eq!(order, [(1, 1), (1, 5), (2, 2)]);
    world.later(20);
    world.complete(&pending.pop().unwrap());
    flip_on_its_owner(&mut world, 5);
    let rest = run_to_done(&mut gate, &mut world, start(A, release(1, NEW)));
    assert_eq!(
        rest,
        [(2, 6), (1, 5)],
        "host 2 keeps the one slot between its shards; host 1's flipped shard takes it afterwards"
    );
}

#[test]
fn a_restart_whose_shard_rolls_within_its_generation_before_full_evidence_keeps_its_basic_evidence()
{
    let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(0);
    let record = world.records.get_mut(&shard(5)).unwrap();
    record.attempts += 1;
    let rolled = *record;
    world.put(rolled);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        admitted_pairs(&waiting),
        [(2, 2)],
        "shard 5 keeps its restart: its record stands at the restart's generation"
    );
    world.later(20);
    world.complete(&waiting.admitted[0]);
    let unfinished = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (unfinished.state, unfinished.admitted.len()),
        (State::Verifying, 0)
    );
    world.later(20);
    let record = world.records.get_mut(&shard(5)).unwrap();
    record.checkpoint = Some(NamedCheckpoint {
        session: session_of(record.generation.get() as u32, record.attempts * 2),
        ..NamedCheckpoint::default()
    });
    let done = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(done.state, State::Done);
}

#[test]
fn an_unreleased_canary_whose_shard_flipped_on_its_host_holds_the_wave_as_moved() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    flip_on_its_owner(&mut world, 1);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, held.admitted),
        (State::Held, Some(Reason::Moved), vec![])
    );
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn an_abandoned_restart_of_a_flipped_shard_keeps_its_host_s_slot() {
    let (mut world, mut gate) = second_restart_between_basic_and_full_evidence(0);
    flip_on_its_owner(&mut world, 5);
    let observation = world.observation();
    assert_eq!(
        gate.flight(&observation).hosts,
        [],
        "the flip alone charges no slot"
    );
    let again = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&again), [(1, 5)]);
    let id = again.admitted[0].id;
    world.later(20);
    let abandoned = tick(&mut gate, &mut world, vec![Command::Abandon { id }]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    assert_eq!(
        (
            abandoned.state,
            abandoned.reason,
            admitted_pairs(&abandoned)
        ),
        (State::Verifying, Some(Reason::HostCap), vec![]),
        "the abandoned request may still reach host 1, so host 2 waits"
    );
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).hosts, [host(1)]);
}

pub(crate) const OUTSIDE: &str =
    "a handoff was admitted while a zone host reports a build outside the installed release's sets";
pub(crate) const UNSETTLED: &str =
    "a handoff commanded under a finished release moved the gate off done or latched a halt";

/// Release 1, of color A alone, runs to done; host 3, of the other color, then reports a build the release lists no
/// format set for, or one whose listed set the target cannot read. Each run commands one handoff over that state:
/// of shard 3, which host 3 owns, or of shard 4, which names host 3 in no role. Returns the failures of the four
/// runs under such a build, and the refusal of each of the six runs, `None` for an admitted handoff: two with host
/// 3 on a build the release lists, two under the unlisted build and two under the unreadable one.
fn finished_release_failures() -> (Vec<&'static str>, Vec<Option<Reason>>) {
    const UNLISTED: [u8; 32] = [0x77; 32];
    const AHEAD: [u8; 32] = [0x78; 32];
    let current = FormatSet::current();
    let mut rows = Family::ALL.map(|family| current.versions(family));
    let volume = Family::VolumeRecord as usize;
    rows[volume] = Versions::one(rows[volume].writes.1 + 1);
    let mut only = release(1, NEW);
    only.colors = vec![A];
    only.formats.push((AHEAD, FormatSet::new(rows).unwrap()));
    let mut world = World::new();
    let mut gate = gate();
    run_to_done(&mut gate, &mut world, start(A, only));
    world.later(20);
    let mut failures = Vec::new();
    let mut refusals = Vec::new();
    for build in [None, Some(UNLISTED), Some(AHEAD)] {
        for (at, id) in [(3, 0x31), (4, 0x41)] {
            let (mut world, mut gate) = (world.clone(), gate.clone());
            if let Some(build) = build {
                world.hosts.get_mut(&host(3)).unwrap().digest = Some(build);
            }
            let command = handoff(&world, at, id);
            let outcome = tick(&mut gate, &mut world, vec![command]);
            let refusal = match outcome.decisions[..] {
                [Decision::Admitted(_)] => None,
                [Decision::Refused(reason)] => Some(reason),
                _ => panic!("{:?}", outcome.decisions),
            };
            refusals.push(refusal);
            if build.is_none() {
                continue;
            }
            if refusal.is_none() && !failures.contains(&OUTSIDE) {
                failures.push(OUTSIDE);
            }
            let settled = (outcome.state, gate.halt()) == (State::Done, None);
            if !settled && !failures.contains(&UNSETTLED) {
                failures.push(UNSETTLED);
            }
        }
    }
    (failures, refusals)
}

/// A finished release latches no halt for a build input, and a handoff still waits out the standing one: while a
/// fresh report names a build outside the installed release's sets the gate refuses every handoff of the zone,
/// `Digest` for a build the release lists no set for and `Incompatible` for one whose set fails against the
/// target, the handoff of that host's own shard among them. The gate stays `Done` with no halt. With the host on a
/// build the release lists, each of the same handoffs is admitted.
#[test]
fn a_finished_release_refuses_a_handoff_while_a_host_reports_a_build_outside_its_sets() {
    let (failures, refusals) = finished_release_failures();
    let (digest, incompatible) = (Some(Reason::Digest), Some(Reason::Incompatible));
    assert_eq!(
        refusals,
        [None, None, digest, digest, incompatible, incompatible]
    );
    assert_eq!(failures, Vec::<&str>::new());
}

#[test]
fn control_finished_builds_unread_fails_the_finished_release_scenario() {
    let (failures, refusals) = with_plant(Plant::FinishedBuildsUnread, finished_release_failures);
    assert_eq!(
        failures,
        [
            "a handoff was admitted while a zone host reports a build outside the installed release's sets"
        ]
    );
    let (digest, incompatible) = (Some(Reason::Digest), Some(Reason::Incompatible));
    assert_eq!(
        refusals,
        [None, None, digest, None, incompatible, None],
        "the comparison of the transfer's two ends refuses the handoff from host 3, on a build the release lists no set for and on one whose set fails beside its target's"
    );
}

#[test]
fn a_rebuild_counts_and_compares_the_rows_that_stay_unverified_behind_its_retry_pass() {
    let max = crate::failover::zone_loop::directory::MAX_HOSTS;
    let (world, action, retry) = retried();
    let filler = |at: usize| Action {
        id: ExitOperation::new((at as u128 + 1).to_be_bytes()).unwrap(),
        ..action
    };
    let mut full = Gate::new(bounds());
    let log: Vec<Action> = (std::iter::once(action).chain((1..max).map(filler))).collect();
    assert_eq!(full.rebuild(log, [], None, world.now_us), Ok(()));
    assert_eq!(
        (
            full.rebuild([retry], [], None, world.now_us),
            full.unreleased().count()
        ),
        (Ok(()), max),
        "a gate at one unverified row for each zone host takes the retry of a row it holds, in that row's place"
    );
    for log in [[action, retry], [retry, action]] {
        let mut short = Gate::new(bounds());
        let fillers = (1..max).map(filler);
        assert_eq!(short.rebuild(fillers, [], None, world.now_us), Ok(()));
        assert_eq!(
            (
                short.rebuild(log, [], None, world.now_us),
                short.unreleased().count()
            ),
            (Ok(()), max),
            "a gate one row below the bound takes an action and its retry of one log as one unverified row"
        );
    }
    let mut world = world;
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([retry], [], None, world.now_us), Ok(()));
    world.later(1);
    let abandon = Command::Abandon { id: retry.id };
    let ended = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    let mut record = world.records[&shard(1)];
    record.attempts += 1;
    world.put(record);
    let newer = logged(&world, 9, 1);
    assert_eq!(gate.rebuild([newer], [], None, world.now_us), Ok(()));
    let unreleased: Vec<ExitOperation> = {
        let later = gate.rebuild([newer, action], [], None, world.now_us);
        assert_eq!(
            later,
            Ok(()),
            "the action's abandoned retry replaces it, so it names no second predecessor of shard 1"
        );
        gate.unreleased().map(|row| row.id).collect()
    };
    assert_eq!(unreleased, [newer.id]);
}

#[test]
fn a_handoff_that_the_gate_holds_by_its_retry_alone_counts_as_one_receipt() {
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let (parent, retry) = {
        let mut world = World::new();
        let mut first = gate();
        let command = handoff(&world, 1, 7);
        let moved = (first.tick(&world.observation(), vec![command])).admitted;
        world.later(1);
        world.entry(1).exit = exit(moved[0].id, resumed());
        tick(&mut first, &mut world, Vec::new());
        world.later(100);
        let retry = tick(&mut first, &mut world, Vec::new()).admitted;
        assert_eq!(
            (retry[0].retry, retry[0].shard),
            (1, moved[0].shard),
            "a handoff of shard 1 resumed in place and took its retry"
        );
        (moved[0], retry[0])
    };
    let (world, mut full, _) = receipts(MAX_HOSTS);
    assert_eq!(
        (
            full.rebuild([retry], [], None, world.now_us),
            full.rebuilt()
        ),
        (Err(RebuildError::Length), false),
        "the state is a gate at its bound of receipts, and the command a rebuild whose log holds the retry \
         of a handoff the gate lacks"
    );
    let (mut world, mut short, _) = receipts(MAX_HOSTS - 1);
    assert_eq!(
        short.rebuild([retry], [], None, world.now_us),
        Ok(()),
        "one receipt below the bound the gate takes the retry alone"
    );
    let commands = vec![receipt_command(&world, MAX_HOSTS)];
    let refused = tick(&mut short, &mut world, commands);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Receipts)],
        "the retry is its handoff's receipt, so a handoff under a new id is past the bound"
    );
    assert_eq!(
        short.rebuild([retry, parent], [], None, world.now_us),
        Ok(()),
        "the row of the retry's own handoff adds no receipt at the bound"
    );
}

/// The result of rebuilding a new gate from the rows `gate` holds unreleased.
fn rebuilds(gate: &Gate, world: &World) -> Result<(), RebuildError> {
    let mut fresh = Gate::new(Bounds::new(2, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    fresh.rebuild(unreleased_rows(gate), [], None, world.now_us)
}

fn take_over(world: &mut World, at: u32, owner: u64, standby: u64) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.owner = host(owner);
    record.attempts += 1;
    record.standby = Some(host(standby));
    let record = *record;
    world.entries.insert(shard(at), serving_entry(&record));
}

fn tenures(actions: &[Action]) -> Vec<(u64, u32, u32)> {
    (actions.iter())
        .map(|action| (action.host.get(), action.shard.0.get(), action.shard.2))
        .collect()
}

/// Ticks the gate twice: the first tick reads the takeover and halts, and the second carries a `Resume` that ends
/// the halt. Returns the second tick's outcome.
fn halt_and_resume(gate: &mut Gate, world: &mut World) -> TickOutcome {
    world.later(1);
    let halted = tick(gate, world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    world.later(1);
    let resumed = tick(gate, world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(gate.halt(), None);
    resumed
}

/// The gate holds the unreleased restart of shard 1 on host 1 at attempt 2 when host 3 takes the shard over at
/// attempt 3 with host 2 as its standby. A `Handoff` of the shard from host 3 to host 2 is refused `Busy` for the
/// restart's row on its shard, and the decision's detail names that row. The refusal ends with the row's
/// `Abandon`: the same handoff is then admitted. Once the handoff resumed in place, its retry takes its place on
/// the shard beside the abandoned row. At each point the unreleased rows name one predecessor of shard 1, so a
/// new gate rebuilds from them.
#[test]
fn a_handoff_of_a_shard_waits_for_the_release_of_the_action_on_the_owner_it_was_taken_over_from() {
    let mut world = World::new();
    world.records.remove(&shard(5));
    world.records.remove(&shard(3));
    let restart = logged(&world, 7, 1);
    assert_eq!(tenures(&[restart]), [(1, 1, 2)]);
    take_over(&mut world, 1, 3, 2);
    let mut gate = gate_with(2, 1);
    gate.rebuild([restart], [], None, world.now_us).unwrap();
    halt_and_resume(&mut gate, &mut world);
    assert_eq!(unreleased_rows(&gate), [restart]);
    assert_eq!(rebuilds(&gate, &world), Ok(()));

    world.later(1);
    let command = handoff(&world, 1, 8);
    let refused = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Busy)]);
    let on_shard = Detail::Predecessor {
        shard: shard(1),
        id: restart.id,
    };
    assert_eq!(refused.details, [Some(on_shard)]);
    assert_eq!(refused.admitted, []);
    assert_eq!(unreleased_rows(&gate), [restart]);
    assert_eq!(rebuilds(&gate, &world), Ok(()));

    world.later(1);
    let abandon = Command::Abandon { id: restart.id };
    let released = tick(&mut gate, &mut world, vec![abandon, command]);
    let transfer = released.admitted.clone();
    assert_eq!(tenures(&transfer), [(3, 1, 3)]);
    let target = host(2);
    assert_eq!(transfer[0].kind, ActionKind::Transfer { target });
    let admitted = Decision::Admitted(transfer[0]);
    assert_eq!(released.decisions, [Decision::Accepted, admitted]);
    assert_eq!(released.details, [None, None]);
    assert_eq!(unreleased_rows(&gate), transfer);
    assert_eq!(rebuilds(&gate, &world), Ok(()));

    world.later(1);
    world.entry(1).exit = exit(transfer[0].id, resumed());
    let backoff = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&backoff), (State::Held, Some(Reason::Resumed)));
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&retried), (State::Admitting, None));
    let retry = retried.admitted.clone();
    assert_eq!(tenures(&retry), [(3, 1, 3)]);
    assert_eq!((retry[0].retry, retry[0].kind), (1, transfer[0].kind));
    assert_eq!(unreleased_rows(&gate), retry);
    assert_eq!(rebuilds(&gate, &world), Ok(()));
}

/// Release 1's color A wave holds its canary with full evidence and the unreleased restart of shard 5 on host 1
/// at attempt 2 when host 2, of the same color, takes shard 5 over at attempt 3. Host 2 owns shard 5 alone, so
/// the wave's one candidate is host 2's restart of shard 5. The host cap of two leaves host 2 room beside host 1,
/// and the gate refuses the candidate `Busy` for host 1's row on shard 5 and waits in `Verifying`. Once that row
/// is abandoned the wave admits host 2's restart. At each point a new gate rebuilds from the unreleased rows.
#[test]
fn a_wave_restart_of_a_shard_waits_for_the_release_of_the_action_on_the_owner_it_was_taken_over_from()
 {
    let mut world = World::new();
    world.records.retain(|at, _| [1, 5].contains(&at.get()));
    let mut gate = gate_with(2, 1);
    let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted;
    assert_eq!(tenures(&canary), [(1, 1, 2)]);
    world.later(20);
    world.complete(&canary[0]);
    let restart = tick(&mut gate, &mut world, Vec::new()).admitted;
    assert_eq!(tenures(&restart), [(1, 5, 2)]);
    take_over(&mut world, 5, 2, 4);
    let resumed = halt_and_resume(&mut gate, &mut world);
    assert_eq!(read(&resumed), (State::Verifying, Some(Reason::Busy)));
    assert_eq!(resumed.admitted, []);
    assert_eq!(unreleased_rows(&gate), restart);
    assert_eq!(rebuilds(&gate, &world), Ok(()));

    world.later(1);
    let abandon = Command::Abandon { id: restart[0].id };
    let released = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(released.decisions, [Decision::Accepted]);
    assert_eq!(read(&released), (State::Admitting, None));
    assert_eq!(tenures(&released.admitted), [(2, 5, 3)]);
    assert_eq!(unreleased_rows(&gate), released.admitted);
    assert_eq!(rebuilds(&gate, &world), Ok(()));
}

#[test]
fn a_restart_held_at_a_device_check_grades_a_refused_restart_from_its_sealed_entry_and_halts_the_gate()
 {
    use crate::failover::restart::{Check, Failed};
    let mut world = solo();
    let mut gate = super::gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    assert_eq!((restart.host, restart.shard.0), (host(1), shard(1)));
    world.later(1);
    let record = world.records[&shard(1)];
    let run = crate::host::link::tests::run(7);
    let check = Check::FirstReport(Failed(None));
    let last = crate::host::agent::tests::refused_final(&record, run, check);
    let held = last.entry.expect("the refusal's entry");
    let sealed = held.encode().and_then(|bytes| VolumeEntry::decode(&bytes));
    assert_eq!(sealed, Ok(held));
    world.entries.insert(shard(1), held);
    assert_eq!(
        grade(&restart, &world.observation(), &bounds()),
        Grade::Unhealthy(Reason::RestartRefused)
    );
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::RestartRefused))
    );
    assert!(gate.unreleased().any(|kept| kept.id == restart.id));
}

#[test]
fn an_ended_member_latches_no_load_damage_for_a_restart_or_a_transfer_and_an_omitted_one_beside_it_does()
 {
    type Row = (&'static str, u64, u64, Option<u64>, bool);
    let rows: [Row; 6] = [
        ("one ended member", 3, 0, Some(1), false),
        ("most members ended and one live", 1, 0, Some(40), false),
        (
            "the largest known count of ended members",
            1,
            0,
            Some(u64::from(u32::MAX - 1)),
            false,
        ),
        (
            "ended members beside one omitted entry",
            3,
            1,
            Some(2),
            true,
        ),
        (
            "an account of unknown expiry with a positive omitted count",
            3,
            1,
            None,
            true,
        ),
        (
            "an account of unknown expiry that omitted nothing",
            3,
            0,
            None,
            false,
        ),
    ];
    for transfer in [false, true] {
        for (name, installed, omitted, expired, halts) in rows {
            let what = format!("{name}, transfer {transfer}");
            let mut world = if transfer { World::new() } else { solo() };
            let mut gate = gate();
            let command = match transfer {
                true => handoff(&world, 1, 7),
                false => start(A, release(1, NEW)),
            };
            let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
            world.later(20);
            world.complete(&action);
            world.entry(1).retention = Some(Retention {
                installed: Some(installed),
                omitted: Some(omitted),
                expired,
                ..kept().unwrap()
            });
            let graded = grade(&action, &world.observation(), &bounds());
            let ticked = tick(&mut gate, &mut world, Vec::new());
            match halts {
                true => {
                    assert_eq!(graded, Grade::Unhealthy(Reason::LoadDamage), "{what}");
                    let halted = (State::Halted, Some(Reason::LoadDamage));
                    assert_eq!((ticked.state, ticked.reason), halted, "{what}");
                }
                false => {
                    assert_eq!(graded, Grade::Healthy { full: true }, "{what}");
                    assert_eq!(gate.halt(), None, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_slot_whose_members_have_all_ended_halts_for_want_of_progress_and_not_as_load_damage() {
    for transfer in [false, true] {
        let mut world = if transfer { World::new() } else { solo() };
        let mut gate = gate();
        let command = match transfer {
            true => handoff(&world, 1, 7),
            false => start(A, release(1, NEW)),
        };
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(20);
        world.complete(&action);
        let entry = world.entry(1);
        entry.served = Some(0);
        entry.retention = Some(Retention {
            installed: Some(0),
            expired: Some(4),
            ..kept().unwrap()
        });
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Inconclusive,
            "transfer {transfer}"
        );
        let mut reads = Vec::new();
        for _ in 0..4 {
            world.later(10_000);
            let outcome = tick(&mut gate, &mut world, Vec::new());
            reads.push((outcome.state, outcome.reason));
        }
        let halted = (State::Halted, Some(Reason::ProgressUnverified));
        assert_eq!(
            reads.last(),
            Some(&halted),
            "transfer {transfer}: {reads:?}"
        );
        assert!(
            reads.iter().all(|read| read.1 != Some(Reason::LoadDamage)),
            "transfer {transfer}: {reads:?}"
        );
    }
}

#[test]
fn a_shard_whose_members_have_all_ended_is_released_behind_one_completed_read_at_the_record_s_tenure()
 {
    let ended = |omitted: u64| Retention {
        installed: Some(0),
        omitted: Some(omitted),
        expired: Some(4),
        ..kept().unwrap()
    };
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    for transfer in [false, true] {
        let open = || {
            let mut world = if transfer { World::new() } else { solo() };
            let mut gate = gate();
            let command = match transfer {
                true => handoff(&world, 1, 7),
                false => start(A, release(1, NEW)),
            };
            let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
            world.later(20);
            world.complete(&action);
            (world, gate, action)
        };
        let held =
            |gate: &Gate, action: &Action| gate.unreleased().any(|kept| kept.id == action.id);

        let (mut world, mut gate, action) = open();
        let entry = world.entry(1);
        (entry.served, entry.retention) = (Some(1), Some(ended(0)));
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            Grade::Healthy { full: true },
            "transfer {transfer}: a refill read once"
        );
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "transfer {transfer}: a refill read once");
        assert!(
            !held(&gate, &action),
            "transfer {transfer}: a refill read once"
        );

        let (mut world, mut gate, action) = open();
        let entry = world.entry(1);
        (entry.served, entry.retention) = (Some(0), Some(ended(0)));
        world.later(bounds().progress_us() - 20);
        let at_bound = tick(&mut gate, &mut world, Vec::new());
        assert_ne!(at_bound.state, State::Halted, "transfer {transfer}");
        world.later(1);
        let past = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((past.state, past.reason), halted, "transfer {transfer}");

        world.later(1);
        let unread = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            unread.decisions,
            [Decision::Accepted],
            "transfer {transfer}"
        );
        assert_eq!(
            (unread.state, unread.reason),
            halted,
            "transfer {transfer}: no read"
        );

        let (_, generation, attempts) = action.shard;
        let (record, earlier) = (
            world.entry(1).tenure,
            ActivatedEpoch::new(attempts * 2).unwrap(),
        );
        let entry = world.entry(1);
        (entry.served, entry.tenure) = (Some(1), Some((generation, earlier)));
        world.later(1);
        let stale = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (stale.state, stale.reason),
            halted,
            "transfer {transfer}: a read at the admitted tenure"
        );
        assert!(
            held(&gate, &action),
            "transfer {transfer}: a read at the admitted tenure"
        );

        world.entry(1).tenure = record;
        world.later(1);
        let read = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(read.decisions, [Decision::Accepted], "transfer {transfer}");
        assert_ne!(
            read.state,
            State::Halted,
            "transfer {transfer}: one completed read"
        );
        assert_eq!(gate.halt(), None, "transfer {transfer}: one completed read");
        assert!(
            !held(&gate, &action),
            "transfer {transfer}: one completed read"
        );

        for served in [Some(0), Some(1)] {
            let (mut world, mut gate, action) = open();
            let entry = world.entry(1);
            (entry.served, entry.retention) = (served, Some(ended(1)));
            let what = format!("transfer {transfer}: one absent pair, served {served:?}");
            assert_eq!(
                grade(&action, &world.observation(), &bounds()),
                Grade::Unhealthy(Reason::LoadDamage),
                "{what}"
            );
            let ticked = tick(&mut gate, &mut world, Vec::new());
            let damaged = (State::Halted, Some(Reason::LoadDamage));
            assert_eq!((ticked.state, ticked.reason), damaged, "{what}");
        }
    }
}

/// The standby entry still satisfies `waiting_takeover()` after a `Refused` takeover at `Named` with next step
/// `Stop`.
fn refused_named(record: &ShardRecord) -> VolumeEntry {
    use crate::failover::report::{RecoveryCheck, RecoveryNext};
    VolumeEntry {
        tenure: Some((
            record.generation,
            ActivatedEpoch::new(record.attempts * 2).unwrap(),
        )),
        recovery: Recovery {
            kind: Some(RecoveryKind::Takeover),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(RecoveryCheck::Named),
            next: Some(RecoveryNext::Stop),
            attempts: Some(1),
            ..Recovery::UNAVAILABLE
        },
        ..standby_entry(record)
    }
}

#[test]
fn a_restart_is_held_no_standby_while_a_record_of_its_host_cannot_be_completed_on() {
    let held = (State::Held, Some(Reason::NoStandby));
    for (at, refusing) in [(1, true), (1, false), (5, false)] {
        let mut world = solo();
        let mut gate = gate();
        let record = world.records[&shard(1)];
        if refusing {
            let standby = record.standby.expect("shard 1 names a standby");
            let entry = refused_named(&record);
            assert!(entry.waiting_takeover(), "{entry:?}");
            world.unlisted.push(shard(1));
            world.departed.push((standby, entry));
        }
        world.completable.insert(shard(at), Some(false));
        let ticked = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(ticked.decisions, [Decision::Accepted], "shard {at}");
        assert_eq!((ticked.state, ticked.reason), held, "shard {at}");
        assert_eq!(admitted_pairs(&ticked), [], "shard {at}");
        world.later(20);
        let again = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((again.state, again.reason), held, "shard {at}");
        assert_eq!(gate.halt(), None, "shard {at}");
        world.completable.clear();
        world.later(20);
        let rewritten = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&rewritten), [(1, 1)], "shard {at}");
    }
}

#[test]
fn an_unread_record_holds_store_and_a_rollback_holds_as_a_start_does() {
    let mut unread_world = solo();
    let mut unread_gate = gate();
    unread_world.completable.insert(shard(1), None);
    let command = start(A, release(1, NEW));
    let unread = tick(&mut unread_gate, &mut unread_world, vec![command]);
    assert_eq!(
        (unread.state, unread.reason),
        (State::Held, Some(Reason::Store))
    );
    assert_eq!(admitted_pairs(&unread), []);
    for completable in [Some(true), Some(false)] {
        let mut world = solo();
        let mut gate = gate();
        world.completable.insert(shard(1), completable);
        let back = super::handed::rollback(A, release(1, NEW));
        let ticked = tick(&mut gate, &mut world, vec![back]);
        assert_eq!(ticked.decisions, [Decision::Accepted], "{completable:?}");
        let (read, admits) = match completable {
            Some(true) => ((State::Admitting, None), vec![(1, 1)]),
            _ => ((State::Held, Some(Reason::NoStandby)), vec![]),
        };
        assert_eq!((ticked.state, ticked.reason), read, "{completable:?}");
        assert_eq!(admitted_pairs(&ticked), admits, "{completable:?}");
    }
}

#[test]
fn a_transfer_is_refused_no_standby_while_a_record_of_its_owner_cannot_be_completed_on() {
    for (bad, moved, id) in [(1, 1, 7), (1, 5, 8), (5, 1, 9)] {
        let mut world = World::new();
        let mut gate = gate();
        world.completable.insert(shard(bad), Some(false));
        let command = handoff(&world, moved, id);
        let refused = tick(&mut gate, &mut world, vec![command]);
        let named = format!("shard {moved} beside shard {bad}");
        assert_eq!(
            refused.decisions,
            [Decision::Refused(Reason::NoStandby)],
            "{named}"
        );
        assert_eq!(gate.unreleased().count(), 0, "{named}");
        assert_eq!(gate.halt(), None, "{named}");
        let command = handoff(&world, 2, 10);
        let other = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&other), [(2, 2)], "{named}");
    }
    let mut world = World::new();
    let mut gate = gate();
    world.completable.insert(shard(1), None);
    let command = handoff(&world, 1, 7);
    let unread = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(unread.decisions, [Decision::Refused(Reason::Store)]);
}

#[test]
fn a_retry_is_held_no_standby_while_its_record_cannot_be_completed_on() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let mut spoiled = world.clone();
    spoiled.completable.insert(shard(1), Some(false));
    let held = tick(&mut gate, &mut spoiled, Vec::new());
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::NoStandby))
    );
    assert_eq!(held.admitted, []);
    assert_eq!(gate.halt(), None);
    world.later(1);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(retried.admitted.len(), 1);
    assert_eq!(retried.admitted[0].retry, 1);
}

#[test]
fn an_admitted_restart_is_withheld_once_its_record_cannot_be_completed_on() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let id = first.admitted[0].id;
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
    for (completable, withheld) in [(Some(false), Reason::NoStandby), (None, Reason::Store)] {
        world.completable.insert(shard(1), completable);
        let read = gate.deliverable(id, &world.observation());
        assert_eq!(read, Err(withheld), "{completable:?}");
        world.later(20);
        let ticked = tick(&mut gate, &mut world, Vec::new());
        assert_ne!(ticked.state, State::Halted, "{completable:?}");
        assert_eq!(gate.halt(), None, "{completable:?}");
    }
    world.completable.clear();
    assert_eq!(gate.deliverable(id, &world.observation()), Ok(()));
}
