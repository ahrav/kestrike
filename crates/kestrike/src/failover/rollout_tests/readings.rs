use super::rules::{gate_with, handoff, pairs as admitted_of};
use super::*;

fn read(gate: &Gate, world: &mut World, outcome: &TickOutcome) -> GateReading {
    let pair = (outcome.state, outcome.reason);
    gate.reading(pair, outcome.hold_alarm, Some(&world.observation()))
}

fn hosted(partition: u32, color: Color) -> Hosted {
    Hosted {
        placement: placed(partition, color),
        digest: Some(OLD),
        boot: 1,
        sequence: 1,
        fresh: true,
        reported: true,
        recovery: Gauge::known(0, 1),
        schema: crate::failover::report::SCHEMA,
    }
}

fn wave_zone() -> World {
    let mut world = World::new();
    world.hosts.insert(host(5), hosted(5, A));
    world.put(sixth(5, 3));
    world
}

fn solo_zone() -> World {
    let mut world = solo();
    world.hosts.insert(host(5), hosted(5, B));
    world
}

fn flying(gate: &Gate, world: &mut World) -> (Vec<u64>, usize) {
    let flight = gate.flight(&world.observation());
    let hosts = flight.hosts.iter().map(|host| host.get()).collect();
    (hosts, flight.transfers)
}

fn wave_to(host_number: u64, shard_number: u32) -> (Gate, World, Action) {
    let (mut gate, mut world) = (gate(), wave_zone());
    let mut commands = vec![start(A, release(1, NEW))];
    for _ in 0..12 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        for action in &outcome.admitted {
            if (action.host.get(), action.shard.0.get()) == (host_number, shard_number) {
                return (gate, world, *action);
            }
            world.complete(action);
        }
    }
    panic!("the wave admitted no restart of host {host_number} and shard {shard_number}");
}

fn step(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    world.later(20);
    tick(gate, world, commands)
}

fn installed(on_target: usize, canary_released: bool) -> Option<Installed> {
    Some(Installed {
        release: 1,
        target: NEW,
        until_us: 1_000_000_000,
        on_target: Some(on_target),
        canary_released,
        color: A,
        done: Vec::new(),
    })
}

#[test]
fn the_reading_lists_an_abandoned_restart_from_its_abandon_to_the_tick_that_reads_its_end() {
    let (mut gate, mut world, abandoned) = wave_to(2, 2);
    assert_eq!(flying(&gate, &mut world), (vec![2], 0));
    let tenure = world.records[&shard(2)];
    let row = |exiting| Abandoned {
        id: abandoned.id,
        host: host(2),
        shard: shard(2),
        generation: tenure.generation,
        attempts: tenure.attempts,
        exiting,
    };
    let freed = step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }],
    );
    assert_eq!(freed.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&freed), [], "host 2 stays in the flight");
    assert_eq!(freed.abandoned, [abandoned]);
    assert_eq!(
        read(&gate, &mut world, &freed).abandoned,
        [row(Some(false))],
        "the abandon's tick lists the operation"
    );
    assert_eq!(flying(&gate, &mut world), (vec![2], 0));
    let mut blind = gate.clone();
    let pass = blind.unobserved(world.now_us);
    let unread = blind.reading((pass.state, pass.reason), pass.hold_alarm, None);
    assert_eq!(
        (unread.abandoned, unread.release.unwrap().on_target),
        (vec![row(None)], None),
        "a pass with no view reads each view fact unknown"
    );
    let (mut stale, mut silent) = (gate.clone(), world.clone());
    silent.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let held = step(&mut stale, &mut silent, Vec::new());
    assert_eq!(
        read(&stale, &mut silent, &held).abandoned,
        [row(None)],
        "a report of host 2 that is not fresh shows nothing of the exit"
    );
    let mut other = world.clone();
    other.entry(2).exit = exit(operation(9), ExitStatus::Draining);
    let mut copy = gate.clone();
    let outcome = step(&mut copy, &mut other, Vec::new());
    assert_eq!(
        read(&copy, &mut other, &outcome).abandoned,
        [row(Some(false))],
        "another operation's exit shows no exit of this one in progress"
    );
    for status in [ExitStatus::Draining, ExitStatus::Withdrawn] {
        world.entry(2).exit = exit(abandoned.id, status);
        let shown = step(&mut gate, &mut world, Vec::new());
        assert_eq!(shown.abandoned, [abandoned], "{status:?}");
        assert_eq!(
            read(&gate, &mut world, &shown).abandoned,
            [row(Some(true))],
            "{status:?}: the row shows the exit in progress"
        );
        assert_eq!(flying(&gate, &mut world), (vec![2], 0), "{status:?}");
    }
    world.complete(&abandoned);
    let ended = step(&mut gate, &mut world, Vec::new());
    assert_eq!(ended.abandoned, [], "the record's new tenure ends the row");
    assert_eq!(read(&gate, &mut world, &ended).abandoned, []);
    let mut blind = gate.clone();
    let pass = blind.unobserved(world.now_us);
    let unread = blind.reading((pass.state, pass.reason), pass.hold_alarm, None);
    assert_eq!(unread.abandoned, [], "a pass with no view keeps the end");
}

fn first_color() -> Command {
    start(A, release(1, NEW))
}

fn spoiled(mut gate: Gate, spoil: fn(&mut World)) -> (Gate, World) {
    let mut world = solo_zone();
    spoil(&mut world);
    tick(&mut gate, &mut world, vec![first_color()]);
    (gate, world)
}

fn canary_on(mut gate: Gate) -> (Gate, World) {
    let mut world = solo_zone();
    let admitted = tick(&mut gate, &mut world, vec![first_color()]).admitted;
    assert_eq!(admitted.len(), 1);
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    (gate, world)
}

fn after_canary(spoil: fn(&mut World)) -> (Gate, World) {
    let (mut gate, mut world) = canary_on(gate());
    spoil(&mut world);
    tick(&mut gate, &mut world, Vec::new());
    (gate, world)
}

fn unpaired(id: MoveId) -> (Gate, World) {
    let (mut gate, mut world) = canary_on(gate_with(2, 1));
    let moved = Command::HostMove { host: host(5), id };
    let outcome = tick(&mut gate, &mut world, vec![moved]);
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    world.inputs.inventory = false;
    (gate, world)
}

fn back_to_old() -> Command {
    let release = release(3, OLD);
    let Command::Start { authorization, .. } = start(A, release.clone()) else {
        unreachable!("start builds a Start");
    };
    Command::Rollback {
        release,
        authorization: authorization.returning(),
        order: mint(),
    }
}

fn answered((gate, world): &(Gate, World), commands: Vec<Command>) -> (Vec<Decision>, GateReading) {
    let (mut gate, mut world) = (gate.clone(), world.clone());
    let outcome = tick(&mut gate, &mut world, commands);
    let reading = read(&gate, &mut world, &outcome);
    (outcome.decisions, reading)
}

#[test]
fn one_published_pair_answers_one_command_two_ways() {
    let id = MoveId::new([1; 16]);
    let ended = Command::HostMoved { host: host(5), id };
    type Field = fn(&GateReading) -> usize;
    type Standing = (Gate, World);
    type Row = (Standing, Standing, Command, Reason, Reason, Field);
    let rows: [Row; 3] = [
        (
            (Gate::new(bounds()), solo_zone()),
            spoiled(gate(), |world| world.inputs.warming = true),
            first_color(),
            Reason::Rebuilding,
            Reason::Rebuilding,
            |reading| usize::from(reading.rebuilt),
        ),
        (
            spoiled(gate(), |world| world.inputs.store = false),
            unpaired(id),
            ended,
            Reason::Store,
            Reason::Unknown,
            |reading| reading.moves,
        ),
        (
            after_canary(|world| world.inputs.store_alarm = true),
            spoiled(gate(), |world| world.inputs.store_alarm = true),
            back_to_old(),
            Reason::StoreRegression,
            Reason::Busy,
            |reading| usize::from(reading.unreleased == 0),
        ),
    ];
    for (refusing, accepting, command, published, refusal, field) in rows {
        let (_, first) = answered(&refusing, Vec::new());
        let (_, second) = answered(&accepting, Vec::new());
        let pair = |reading: &GateReading| (reading.state, reading.reason);
        assert_eq!(pair(&first), pair(&second), "{published:?}");
        assert_eq!(first.reason, Some(published));
        assert_eq!(
            (field(&first), field(&second)),
            (0, 1),
            "{published:?}: the two situations publish different readings"
        );
        let (refused, _) = answered(&refusing, vec![command.clone()]);
        assert_eq!(refused, [Decision::Refused(refusal)], "{published:?}");
        let (taken, _) = answered(&accepting, vec![command]);
        assert_eq!(taken, [Decision::Accepted], "{published:?}");
    }
}

#[test]
fn a_gate_ahead_of_its_rebuild_publishes_the_halt_it_carries() {
    let (halted, mut world) =
        after_canary(|world| world.records.get_mut(&shard(2)).unwrap().owner = host(4));
    let (_, latched) = answered(&(halted.clone(), world.clone()), Vec::new());
    let read_of =
        |reading: &GateReading| (reading.state, reading.reason, reading.halt, reading.rebuilt);
    let takeover = Some(Reason::Takeover);
    assert_eq!(read_of(&latched), (State::Halted, takeover, takeover, true));
    let mut kept = Gate::succeeding(bounds(), &halted);
    let hidden = tick(&mut kept, &mut world, Vec::new());
    let waiting = read(&kept, &mut world, &hidden);
    let rebuilding = Some(Reason::Rebuilding);
    assert_eq!(
        read_of(&waiting),
        (State::Held, rebuilding, takeover, false)
    );
}

#[test]
fn a_successor_lists_the_abandon_that_the_gate_before_it_took() {
    let (mut gate, mut world, abandoned) = wave_to(2, 2);
    let freed = step(
        &mut gate,
        &mut world,
        vec![Command::Abandon { id: abandoned.id }],
    );
    assert_eq!(freed.decisions, [Decision::Accepted]);
    let listed = |reading: GateReading| -> Vec<ExitOperation> {
        reading.abandoned.iter().map(|row| row.id).collect()
    };
    assert_eq!(
        listed(read(&gate, &mut world, &freed)),
        [abandoned.id],
        "the gate that took the abandon lists it"
    );
    let mut next = super::handover::successor(&gate, &world);
    let first = step(&mut next, &mut world, Vec::new());
    assert_eq!(
        listed(read(&next, &mut world, &first)),
        [abandoned.id],
        "the gate that took the record of the first lists the same operation"
    );
}

#[test]
fn the_reading_lists_the_last_abandoned_rows_of_the_flight_and_counts_the_rest() {
    let total = ABANDONED_MAX + 1;
    let mut world = World::new();
    for at in 0..total as u32 {
        let number = 10 + at;
        world.hosts.insert(host(number.into()), hosted(number, A));
        world.put(shard_record(number, number.into(), Some(3)));
    }
    let mut gate = gate_with(64, 1);
    let mut commands = vec![start(A, release(1, NEW))];
    let mut flying: Vec<Action> = Vec::new();
    for _ in 0..200 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        for action in &outcome.admitted {
            match action.host.get() >= 10 {
                true => flying.push(*action),
                false => world.complete(action),
            }
        }
        if flying.len() == total {
            break;
        }
    }
    assert_eq!(flying.len(), total, "one restart of each added host stands");
    let abandons = flying
        .iter()
        .map(|action| Command::Abandon { id: action.id });
    let outcome = step(&mut gate, &mut world, abandons.collect());
    assert_eq!(outcome.decisions, vec![Decision::Accepted; total]);
    assert_eq!(outcome.abandoned, flying);
    let reading = read(&gate, &mut world, &outcome);
    let listed: Vec<ExitOperation> = reading.abandoned.iter().map(|row| row.id).collect();
    let last: Vec<ExitOperation> = flying[1..].iter().map(|action| action.id).collect();
    assert_eq!(
        (listed, reading.abandoned_omitted),
        (last, 1),
        "the earliest row is counted and the later 32 are listed in admission order"
    );
}

#[test]
fn the_reading_counts_an_unreleased_handoff_as_a_transfer_and_a_restart_as_none() {
    let (mut gate, mut world) = (gate(), solo_zone());
    let command = handoff(&world, 1, 7);
    let handed = tick(&mut gate, &mut world, vec![command]);
    let reading = read(&gate, &mut world, &handed);
    assert_eq!((reading.unreleased, reading.transfers), (1, 1));
    let restarting = canary_on(super::gate());
    let (_, reading) = answered(&restarting, Vec::new());
    assert_eq!((reading.unreleased, reading.transfers), (1, 0));
    let unreleased = reading.release.map(|held| held.canary_released);
    assert_eq!(
        unreleased,
        Some(false),
        "an admitted canary with no evidence"
    );
    let canary = restarting.0.unreleased().next().unwrap().id;
    let (decided, reading) = answered(&restarting, vec![Command::Abandon { id: canary }]);
    assert_eq!(decided, [Decision::Accepted]);
    let abandoned = reading.release.map(|held| held.canary_released);
    assert_eq!(abandoned, Some(true), "an abandon releases the canary");
}

#[test]
fn the_reading_names_the_installed_color_and_each_color_recorded_done() {
    let (mut gate, mut world) = (gate(), World::new());
    let colors = |gate: &Gate, world: &mut World, outcome: &TickOutcome| {
        let release = read(gate, world, outcome).release;
        release.map(|held| (held.color, held.done))
    };
    let mut commands = vec![first_color()];
    let mut pending: Vec<Action> = Vec::new();
    let mut seen = Vec::new();
    for _ in 0..20 {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        pending.extend(outcome.admitted.iter().copied());
        seen.push(colors(&gate, &mut world, &outcome));
        if outcome.state == State::Done {
            break;
        }
    }
    let (done, ahead) = seen.split_last().expect("the wave ran a tick");
    assert_eq!(*done, Some((A, vec![A])), "the tick that reads done");
    assert!(ahead.len() > 1, "{seen:?}");
    for read in ahead {
        assert_eq!(*read, Some((A, Vec::new())), "{seen:?}");
    }
    world.later(20);
    let next = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(next.decisions, [Decision::Accepted]);
    let installed = colors(&gate, &mut world, &next);
    assert_eq!(installed, Some((B, vec![A])));
}

#[test]
fn the_reading_counts_two_unreleased_restarts_and_two_standing_moves() {
    let (mut gate, mut world) = (gate_with(4, 2), World::new());
    for number in [5, 6] {
        world.hosts.insert(host(number), hosted(number as u32, B));
    }
    let canary = step(&mut gate, &mut world, vec![first_color()]).admitted;
    assert_eq!(admitted_of(&canary), [(1, 1)]);
    world.complete(&canary[0]);
    let mut restarts = Vec::new();
    for _ in 0..2 {
        restarts.extend(step(&mut gate, &mut world, Vec::new()).admitted);
    }
    assert_eq!(admitted_of(&restarts), [(1, 5), (2, 2)]);
    let moves = [5, 6].map(|number| Command::HostMove {
        host: host(number),
        id: MoveId::new([number as u8; 16]),
    });
    let outcome = step(&mut gate, &mut world, moves.to_vec());
    assert_eq!(outcome.decisions, [Decision::Accepted; 2]);
    let reading = read(&gate, &mut world, &outcome);
    let counts = (reading.unreleased, reading.transfers, reading.moves);
    assert_eq!(counts, (2, 0, 2));
}

#[test]
fn the_reading_counts_each_abandoned_row_the_gate_holds_and_none_that_left() {
    use super::abandoned::{abandoned_handoff, cancel_resumed, record_past_the_tenure};
    let (mut gate, mut world, action) = abandoned_handoff();
    let counts = |gate: &Gate, world: &mut World, outcome: &TickOutcome| {
        let reading = read(gate, world, outcome);
        (
            reading.unreleased,
            reading.abandoned.len(),
            reading.abandoned_rows,
        )
    };
    let standing = step(&mut gate, &mut world, Vec::new());
    assert_eq!(counts(&gate, &mut world, &standing), (0, 1, 1));
    cancel_resumed(&mut world, &action);
    let ended = step(&mut gate, &mut world, Vec::new());
    assert_eq!(
        counts(&gate, &mut world, &ended),
        (0, 0, 1),
        "the request ended, and the gate holds the row at its own tenure"
    );
    record_past_the_tenure(&mut world, &action);
    let left = step(&mut gate, &mut world, Vec::new());
    assert_eq!(counts(&gate, &mut world, &left), (0, 0, 0));

    let (mut gate, mut world, restart) = wave_to(2, 2);
    let abandon = vec![Command::Abandon { id: restart.id }];
    let beside = step(&mut gate, &mut world, abandon);
    let restarted = read(&gate, &mut world, &beside).release.unwrap().on_target;
    assert!(restarted.is_some_and(|hosts| hosts > 0));
    assert_eq!(
        counts(&gate, &mut world, &beside),
        (0, 1, 1),
        "the verified restarts beside the row count for nothing"
    );
}
