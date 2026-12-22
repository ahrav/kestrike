//! Each case uses public gate calls to reach its published `(State, Option<Reason>)`.

use super::rules::{gate_with, handoff, logged, logged_transfer};
use super::*;

type Pair = (State, Option<Reason>);

struct Standing {
    name: &'static str,
    pair: Pair,
    gate: Gate,
    world: World,
    installed: Command,
}

fn with_spare(mut world: World) -> World {
    let spare = Hosted {
        placement: placed(5, B),
        digest: Some(OLD),
        boot: 1,
        sequence: 1,
        fresh: true,
        reported: true,
        recovery: Gauge::known(0, 1),
    };
    world.hosts.insert(host(5), spare);
    world
}

fn installed() -> Command {
    start(A, release(1, NEW))
}

fn parts(command: &Command) -> (Release, Authorization) {
    match command {
        Command::Start {
            release,
            authorization,
        }
        | Command::Rollback {
            release,
            authorization,
        } => (release.clone(), *authorization),
        other => panic!("{other:?} installs no wave"),
    }
}

fn at(name: &'static str, state: State, reason: Reason, (gate, world): (Gate, World)) -> Standing {
    Standing {
        name,
        pair: (state, Some(reason)),
        gate,
        world,
        installed: installed(),
    }
}

fn spoiled(mut gate: Gate, spoil: fn(&mut World)) -> (Gate, World) {
    let mut world = zone();
    spoil(&mut world);
    tick(&mut gate, &mut world, vec![installed()]);
    (gate, world)
}

fn canary() -> (Gate, World, Action) {
    canary_on(gate())
}

fn after_canary(spoil: fn(&mut World, &Action)) -> (Gate, World) {
    let (mut gate, mut world, action) = canary();
    spoil(&mut world, &action);
    tick(&mut gate, &mut world, Vec::new());
    (gate, world)
}

fn resumed_canary() -> (Gate, World, Action) {
    let (mut gate, mut world, action) = canary();
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    (gate, world, action)
}

fn zone() -> World {
    with_spare(solo())
}

fn canary_on(mut gate: Gate) -> (Gate, World, Action) {
    let mut world = zone();
    let action = tick(&mut gate, &mut world, vec![installed()]).admitted[0];
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    (gate, world, action)
}

fn plain(name: &'static str, state: State, (gate, world): (Gate, World)) -> Standing {
    Standing {
        name,
        pair: (state, None),
        gate,
        world,
        installed: installed(),
    }
}

fn admitting() -> Standing {
    let mut world = zone();
    let mut gate = gate();
    world.inputs.store = false;
    tick(&mut gate, &mut world, vec![installed()]);
    world.inputs.store = true;
    world.later(1);
    let name = "a wave whose next candidate passes every check";
    plain(name, State::Admitting, (gate, world))
}

fn handed() -> Standing {
    let mut world = zone();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    tick(&mut gate, &mut world, vec![command]);
    world.later(1);
    let name = "an unreleased handoff with no wave installed";
    plain(name, State::Verifying, (gate, world))
}

fn spacing() -> Standing {
    let mut world = zone();
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000).unwrap());
    gate.rebuild([], [], [], None, 0).unwrap();
    let first = tick(&mut gate, &mut world, vec![installed()]);
    world.later(20);
    world.complete(&first.admitted[0]);
    tick(&mut gate, &mut world, Vec::new());
    let name = "the host's last admission is younger than the spacing";
    at(name, State::Verifying, Reason::Spacing, (gate, world))
}

fn done() -> Standing {
    let mut world = zone();
    let mut gate = gate();
    let mut commands = vec![installed()];
    let mut pending: Vec<Action> = Vec::new();
    for _ in 0..12 {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        pending.extend(outcome.admitted.iter().copied());
        if outcome.state == State::Done {
            break;
        }
    }
    let name = "every host of color A holds full evidence";
    plain(name, State::Done, (gate, world))
}

fn waiting() -> Vec<Standing> {
    let (gate, world, _) = canary();
    let wave = |name: &'static str, reason: Reason, spoil: fn(&mut World)| {
        at(name, State::Verifying, reason, spoiled(self::gate(), spoil))
    };
    vec![
        handed(),
        capped(),
        at(
            "the canary is unreleased",
            State::Verifying,
            Reason::Canary,
            (gate, world),
        ),
        spacing(),
        wave(
            "another host reports an active roll",
            Reason::HostCap,
            |world| world.entry(2).roll_active = Some(true),
        ),
        wave(
            "the candidate's own report shows an exit in progress",
            Reason::Busy,
            |world| world.entry(1).exit = exit(operation(9), ExitStatus::Received),
        ),
    ]
}

fn omitted() -> Standing {
    let mut world = zone();
    world.put(shard_record(6, 1, Some(3)));
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    let mut gate = gate_with(2, 2);
    tick(&mut gate, &mut world, vec![installed()]);
    let name = "the candidate reports a volume of a shard the view omits";
    at(name, State::Held, Reason::Inventory, (gate, world))
}

fn retry_moved() -> Standing {
    let (mut gate, mut world, _) = resumed_canary();
    world.later(100);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    tick(&mut gate, &mut world, Vec::new());
    let name = "the resumed canary's record moved off its tenure";
    at(name, State::Held, Reason::Moved, (gate, world))
}

fn expired() -> Standing {
    let mut world = zone();
    let mut gate = gate();
    let (release, mut authorization) = parts(&installed());
    authorization.until_us = world.now_us + 1;
    let command = Command::Start {
        release,
        authorization,
    };
    world.inputs.store = false;
    tick(&mut gate, &mut world, vec![command.clone()]);
    world.inputs.store = true;
    world.later(10);
    Standing {
        name: "the wave's authorization expired",
        pair: (State::Held, Some(Reason::Authorization)),
        gate,
        world,
        installed: command,
    }
}

fn overlapping() -> Standing {
    let mut world = with_spare(World::new());
    world.put(shard_record(6, 2, Some(3)));
    let mut gate = gate_with(2, 2);
    let canary = tick(&mut gate, &mut world, vec![installed()]).admitted[0];
    let restored = [logged(&world, 7, 2), logged(&world, 8, 6)];
    gate.rebuild(restored, [], [], None, world.now_us).unwrap();
    world.later(1);
    for row in restored {
        world.entry(row.shard.0.get()).exit = exit(row.id, resumed());
    }
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    tick(&mut gate, &mut world, Vec::new());
    world.complete(&canary);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    let name = "two resumed restarts of one host, restored by a rebuild";
    at(name, State::Held, Reason::Busy, (gate, world))
}

fn unpaired() -> Standing {
    let (mut gate, mut world, _) = canary_on(gate_with(2, 1));
    let id = MoveId::new([1; 16]);
    let moved = Command::HostMove { host: host(5), id };
    let outcome = tick(&mut gate, &mut world, vec![moved]);
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    world.inputs.inventory = false;
    let name = "a move outside the gate stands and the view holds no verified inventory";
    at(name, State::Held, Reason::Store, (gate, world))
}

fn resumed_once() -> Standing {
    let (gate, world, _) = resumed_canary();
    let name = "the canary resumed in place and waits for its retry";
    at(name, State::Held, Reason::Resumed, (gate, world))
}

fn held() -> Vec<Standing> {
    let on = |gate: Gate, name: &'static str, reason: Reason, spoil: fn(&mut World)| {
        at(name, State::Held, reason, spoiled(gate, spoil))
    };
    let wave =
        |name: &'static str, reason: Reason, spoil: fn(&mut World)| on(gate(), name, reason, spoil);
    let unbuilt = (Gate::new(bounds()), zone());
    vec![
        at(
            "the gate has taken no rebuild",
            State::Held,
            Reason::Rebuilding,
            unbuilt,
        ),
        wave("the loop is in its warm-up", Reason::Rebuilding, |world| {
            world.inputs.warming = true
        }),
        wave("the store reads failed", Reason::Store, |world| {
            world.inputs.store = false
        }),
        unpaired(),
        wave("a listing failed", Reason::ControlPlane, |world| {
            world.inputs.control_plane = false
        }),
        wave("the zone host hold stands", Reason::Hosts, |world| {
            world.inputs.hosts = true
        }),
        wave(
            "the standby of the candidate's shard is enrolling",
            Reason::Enrolling,
            |world| {
                world.states.insert(shard(1), (enrolling(3), None));
            },
        ),
        wave(
            "the loop wrote a designation this tick",
            Reason::Enrolling,
            |world| world.inputs.designating = true,
        ),
        wave(
            "the candidate's shard names no standby",
            Reason::NoStandby,
            |world| {
                world.records.get_mut(&shard(1)).unwrap().standby = None;
                let state = (ShardState::NoCandidate, Some(Blocker::Headroom));
                world.states.insert(shard(1), state);
            },
        ),
        wave("the standby's report is stale", Reason::Stale, |world| {
            world.hosts.get_mut(&host(3)).unwrap().fresh = false
        }),
        wave(
            "the standby reports no recovery headroom",
            Reason::Headroom,
            |world| world.hosts.get_mut(&host(3)).unwrap().recovery = Gauge::known(1, 1),
        ),
        wave(
            "the standby shares the candidate's color",
            Reason::Placement,
            |world| world.hosts.get_mut(&host(3)).unwrap().placement = placed(3, A),
        ),
        wave(
            "the candidate's own shard is not serving",
            Reason::OwnerNotServing,
            |world| world.entry(1).serving = Some(Serving::Recovering),
        ),
        wave(
            "an owner the candidate stands by for has a roll due",
            Reason::Roll,
            |world| world.entry(3).roll_due = Some(true),
        ),
        on(
            gate_with(2, 1),
            "the standby of the candidate's shard is in flight",
            Reason::StandbyInFlight,
            |world| world.entry(3).exit = exit(operation(9), ExitStatus::Draining),
        ),
        on(
            gate_with(2, 1),
            "an owner the candidate stands by for is in flight",
            Reason::OwnerInFlight,
            |world| {
                world.records.get_mut(&shard(1)).unwrap().standby = Some(host(4));
                world.entry(3).exit = exit(operation(9), ExitStatus::Draining);
            },
        ),
        omitted(),
        resumed_once(),
        retry_moved(),
        expired(),
        overlapping(),
    ]
}

fn resumed_twice() -> Standing {
    let (mut gate, mut world, _) = resumed_canary();
    world.later(100);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(retry.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    let name = "the canary resumed in place on its retry";
    at(name, State::Halted, Reason::ResumedTwice, (gate, world))
}

fn incompatible() -> Standing {
    const AHEAD: [u8; 32] = [0x4A; 32];
    let current = FormatSet::current();
    let volume = current.versions(Family::VolumeRecord);
    let next = volume.reads.1 + 1;
    let mut rows = Family::ALL.map(|family| current.versions(family));
    rows[Family::VolumeRecord as usize] = Versions {
        reads: (volume.reads.0, next),
        writes: (next, next),
    };
    let mut listed = release(1, NEW);
    listed.formats.push((AHEAD, FormatSet::new(rows).unwrap()));
    let command = start(A, listed);
    let mut world = zone();
    let mut gate = gate();
    tick(&mut gate, &mut world, vec![command.clone()]);
    world.later(1);
    world.hosts.get_mut(&host(4)).unwrap().digest = Some(AHEAD);
    tick(&mut gate, &mut world, Vec::new());
    Standing {
        name: "a host reports a build that cannot read the target's formats",
        pair: (State::Halted, Some(Reason::Incompatible)),
        gate,
        world,
        installed: command,
    }
}

fn halted() -> Vec<Standing> {
    let halt = |name: &'static str, reason: Reason, spoil: fn(&mut World, &Action)| {
        at(name, State::Halted, reason, after_canary(spoil))
    };
    vec![
        halt(
            "the canary's warm load ended refused",
            Reason::RestartRefused,
            |world, _| world.entry(1).recovery.outcome = Some(RecoveryOutcome::Refused),
        ),
        halt(
            "a recorded-holder hold on the canary's shard",
            Reason::RestartRefused,
            |world, _| {
                let state = (ShardState::Protected, Some(Blocker::RecordedHolderHold));
                world.states.insert(shard(1), state);
            },
        ),
        halt(
            "a retirement request on the canary's shard",
            Reason::RestartRefused,
            |world, _| {
                let blocker = Some(Blocker::RetirementRequested);
                let state = (ShardState::RetirementRequested, blocker);
                world.states.insert(shard(1), state);
            },
        ),
        halt(
            "another shard changed owner with no transfer of the gate",
            Reason::Takeover,
            |world, _| world.records.get_mut(&shard(2)).unwrap().owner = host(4),
        ),
        halt(
            "a host at the target digest reports an unplanned withdrawal",
            Reason::Withdrawal,
            |world, _| {
                world.renew(host(3));
                world.entry(3).withdrawal = Some(Withdrawal::Conflict);
            },
        ),
        halt(
            "the canary's renewed tenure reports a damaged load",
            Reason::LoadDamage,
            |world, action| {
                world.complete(action);
                world.entry(1).retention = damaged();
            },
        ),
        halt(
            "a host reports a digest the release lists no format set for",
            Reason::Digest,
            |world, _| world.hosts.get_mut(&host(4)).unwrap().digest = Some([0x77; 32]),
        ),
        incompatible(),
        halt(
            "the store client raised a regression alarm",
            Reason::StoreRegression,
            |world, _| world.inputs.store_alarm = true,
        ),
        halt(
            "a shard's replacement receipt is held",
            Reason::ReplacementHeld,
            |world, _| {
                let state = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
                world.states.insert(shard(2), state);
            },
        ),
        halt(
            "the canary stayed unverified past the progress bound",
            Reason::ProgressUnverified,
            |world, _| world.later(10_001),
        ),
        resumed_twice(),
        alarmed(),
    ]
}

fn cases() -> Vec<Standing> {
    let idle = (gate(), zone());
    let mut cases = vec![
        at(
            "no wave installed and no action unreleased",
            State::Idle,
            Reason::NoWave,
            idle,
        ),
        admitting(),
    ];
    cases.extend(waiting());
    cases.extend(held());
    cases.extend(halted());
    cases.push(done());
    cases
}

fn probes(standing: &Standing) -> Vec<(&'static str, Vec<Command>)> {
    let (held, granted) = parts(&standing.installed);
    let renewed = Authorization {
        until_us: 2_000_000_000,
        ..granted
    };
    let next = Authorization {
        wave: Wave {
            zone: ZONE,
            color: B,
        },
        ..renewed
    };
    let back = Authorization {
        target: OLD,
        ..renewed
    };
    let unreleased = standing.gate.unreleased().next().map(|action| action.id);
    let ended_id = unreleased.unwrap_or(operation(0xEE));
    let abandon = match unreleased {
        Some(_) => "Abandon, the first unreleased action",
        None => "Abandon, an id the gate holds no action for",
    };
    let id = MoveId::new([1; 16]);
    let spare = host(5);
    let moved = Command::HostMove { host: spare, id };
    let ended = Command::HostMoved { host: spare, id };
    let start_of = |authorization: Authorization| Command::Start {
        release: held.clone(),
        authorization,
    };
    vec![
        (
            "Start, the installed release and authorization",
            vec![standing.installed.clone()],
        ),
        (
            "Start, the installed release under a new authorization",
            vec![start_of(renewed)],
        ),
        (
            "Start, the installed release's next color",
            vec![start_of(next)],
        ),
        ("Start, a new release id", vec![start(A, release(2, NEW))]),
        (
            "Rollback, a new release id toward the old digest",
            vec![Command::Rollback {
                release: release(3, OLD),
                authorization: back,
            }],
        ),
        (
            "Rollback, the installed release and authorization",
            vec![Command::Rollback {
                release: held.clone(),
                authorization: granted,
            }],
        ),
        ("Resume", vec![Command::Resume]),
        (
            "Abandon then Rollback, a new release id toward the old digest",
            vec![
                Command::Abandon { id: ended_id },
                Command::Rollback {
                    release: release(3, OLD),
                    authorization: back,
                },
            ],
        ),
        (
            "Abandon then Resume",
            vec![Command::Abandon { id: ended_id }, Command::Resume],
        ),
        (
            abandon,
            vec![Command::Abandon {
                id: unreleased.unwrap_or(operation(0xEE)),
            }],
        ),
        (
            "Handoff, shard 3 to its standby",
            vec![handoff(&standing.world, 3, 0x70)],
        ),
        ("HostMove, the spare host", vec![moved.clone()]),
        (
            "HostMove then HostMoved, the spare host",
            vec![moved, ended],
        ),
        (
            "Removed, a shard the view never held",
            vec![Command::Removed {
                shard: shard(9),
                directory: standing.world.directory,
            }],
        ),
    ]
}

fn decided(decision: &Decision) -> String {
    match decision {
        Decision::Accepted => "Accepted".to_owned(),
        Decision::Admitted(action) => {
            let (host, shard) = (action.host.get(), action.shard.0.get());
            format!("Admitted(host {host}, shard {shard})")
        }
        Decision::Refused(reason) => format!("Refused({reason:?})"),
    }
}

fn named((state, reason): Pair) -> String {
    match reason {
        Some(reason) => format!("{state:?}/{reason:?}"),
        None => format!("{state:?}/null"),
    }
}

fn read(outcome: &TickOutcome) -> String {
    named((outcome.state, outcome.reason))
}

const POPULATION: [Pair; 37] = [
    (State::Idle, Some(Reason::NoWave)),
    (State::Admitting, None),
    (State::Verifying, None),
    (State::Verifying, Some(Reason::Busy)),
    (State::Verifying, Some(Reason::HostCap)),
    (State::Verifying, Some(Reason::HandoffCap)),
    (State::Verifying, Some(Reason::Spacing)),
    (State::Verifying, Some(Reason::Canary)),
    (State::Held, Some(Reason::Rebuilding)),
    (State::Held, Some(Reason::Authorization)),
    (State::Held, Some(Reason::Busy)),
    (State::Held, Some(Reason::NoStandby)),
    (State::Held, Some(Reason::Enrolling)),
    (State::Held, Some(Reason::StandbyInFlight)),
    (State::Held, Some(Reason::Headroom)),
    (State::Held, Some(Reason::Placement)),
    (State::Held, Some(Reason::OwnerInFlight)),
    (State::Held, Some(Reason::OwnerNotServing)),
    (State::Held, Some(Reason::Roll)),
    (State::Held, Some(Reason::Stale)),
    (State::Held, Some(Reason::Store)),
    (State::Held, Some(Reason::ControlPlane)),
    (State::Held, Some(Reason::Hosts)),
    (State::Held, Some(Reason::Resumed)),
    (State::Held, Some(Reason::Moved)),
    (State::Held, Some(Reason::Inventory)),
    (State::Halted, Some(Reason::Digest)),
    (State::Halted, Some(Reason::Incompatible)),
    (State::Halted, Some(Reason::RestartRefused)),
    (State::Halted, Some(Reason::Takeover)),
    (State::Halted, Some(Reason::Withdrawal)),
    (State::Halted, Some(Reason::LoadDamage)),
    (State::Halted, Some(Reason::StoreRegression)),
    (State::Halted, Some(Reason::ReplacementHeld)),
    (State::Halted, Some(Reason::ProgressUnverified)),
    (State::Halted, Some(Reason::ResumedTwice)),
    (State::Done, None),
];

const UNREACHED: [Pair; 0] = [];

#[test]
fn each_published_pair_is_reached_and_answers_each_command() {
    let mut reached: Vec<Pair> = Vec::new();
    let mut wrong: Vec<String> = Vec::new();
    for standing in cases() {
        let pair = named(standing.pair);
        let name = standing.name;
        assert!(POPULATION.contains(&standing.pair), "{name}");
        let mut gate = standing.gate.clone();
        let mut world = standing.world.clone();
        let first = tick(&mut gate, &mut world, Vec::new());
        if (first.state, first.reason) != standing.pair {
            wrong.push(format!("{name}: {}", read(&first)));
            continue;
        }
        world.later(1);
        let second = tick(&mut gate, &mut world, Vec::new());
        let (unreleased, after) = (gate.unreleased().count(), read(&second));
        println!("KEY|{pair}|{name}|no command|-|{pair}|{after}|{unreleased}");
        for (label, commands) in probes(&standing) {
            let mut gate = standing.gate.clone();
            let mut world = standing.world.clone();
            let outcome = tick(&mut gate, &mut world, commands);
            let decisions: Vec<String> = outcome.decisions.iter().map(decided).collect();
            let (decisions, on) = (decisions.join(" then "), read(&outcome));
            world.later(1);
            let next = tick(&mut gate, &mut world, Vec::new());
            let (unreleased, after) = (gate.unreleased().count(), read(&next));
            println!("KEY|{pair}|{name}|{label}|{decisions}|{on}|{after}|{unreleased}");
        }
        reached.push(standing.pair);
    }
    assert_eq!(wrong, Vec::<String>::new());
    for pair in POPULATION {
        let expected = !UNREACHED.contains(&pair);
        assert_eq!(reached.contains(&pair), expected, "{}", named(pair));
    }
}

fn capped() -> Standing {
    let mut world = zone();
    world.put(shard_record(6, 3, Some(5)));
    let mut gate = gate_with(4, 1);
    let canary = tick(&mut gate, &mut world, vec![installed()]).admitted[0];
    let restored = [logged_transfer(&world, 7, 2), logged_transfer(&world, 8, 6)];
    gate.rebuild(restored, [], [], None, world.now_us).unwrap();
    world.later(20);
    world.complete(&canary);
    tick(&mut gate, &mut world, Vec::new());
    let name = "a rebuilt log holds more transfers than the handoff cap";
    at(name, State::Verifying, Reason::HandoffCap, (gate, world))
}

fn alarmed() -> Standing {
    let name = "the store client raised a regression alarm, no action unreleased";
    let state = spoiled(gate(), |world| world.inputs.store_alarm = true);
    at(name, State::Halted, Reason::StoreRegression, state)
}

fn case(name: &str) -> Standing {
    let found = cases().into_iter().find(|standing| standing.name == name);
    found.unwrap_or_else(|| panic!("no case named {name}"))
}

fn answer(standing: &Standing, commands: Vec<Command>) -> (Vec<Decision>, Pair) {
    let mut gate = standing.gate.clone();
    let mut world = standing.world.clone();
    let outcome = tick(&mut gate, &mut world, commands);
    (outcome.decisions, (outcome.state, outcome.reason))
}

fn back_to(listed: &[[u8; 32]]) -> Command {
    let mut release = release(3, OLD);
    let current = FormatSet::current();
    release
        .formats
        .extend(listed.iter().map(|&digest| (digest, current)));
    let (_, granted) = parts(&start(A, release.clone()));
    Command::Rollback {
        release,
        authorization: granted,
    }
}

#[test]
fn a_halt_on_a_build_or_a_load_stands_through_a_resume_and_refuses_the_rollback() {
    let builds = [
        "a host reports a digest the release lists no format set for",
        "a host reports a build that cannot read the target's formats",
    ];
    for name in builds {
        let standing = case(name);
        let canary = standing.gate.unreleased().next().unwrap().id;
        let abandon = Command::Abandon { id: canary };
        let (resumed, pair) = answer(&standing, vec![Command::Resume]);
        assert_eq!(resumed, [Decision::Accepted], "{name}");
        assert_eq!(pair, standing.pair, "{name}");
        let (unlisted, pair) = answer(&standing, vec![abandon.clone(), back_to(&[])]);
        let refused = Decision::Refused(Reason::Digest);
        assert_eq!(unlisted, [Decision::Accepted, refused], "{name}");
        assert_eq!(pair, standing.pair, "{name}");
    }
    let foreign = case(builds[0]);
    let canary = foreign.gate.unreleased().next().unwrap().id;
    let abandon = Command::Abandon { id: canary };
    let (listed, pair) = answer(&foreign, vec![abandon, back_to(&[[0x77; 32]])]);
    assert_eq!(listed, [Decision::Accepted, Decision::Accepted]);
    assert_ne!(pair.0, State::Halted);
    let loads = [
        "a host at the target digest reports an unplanned withdrawal",
        "the canary's renewed tenure reports a damaged load",
    ];
    for name in loads {
        let standing = case(name);
        let (resumed, pair) = answer(&standing, vec![Command::Resume]);
        assert_eq!(resumed, [Decision::Accepted], "{name}");
        assert_eq!(pair, standing.pair, "{name}");
        let (back, pair) = answer(&standing, vec![back_to(&[])]);
        assert_eq!(back, [Decision::Refused(Reason::Busy)], "{name}");
        assert_eq!(pair, standing.pair, "{name}");
        let canary = standing.gate.unreleased().next().unwrap().id;
        let abandon = Command::Abandon { id: canary };
        let (freed, pair) = answer(&standing, vec![abandon, back_to(&[])]);
        assert_eq!(freed, [Decision::Accepted, Decision::Accepted], "{name}");
        assert_ne!(pair.0, State::Halted, "{name}");
    }
}

#[test]
fn one_published_pair_answers_one_command_two_ways() {
    let spare = host(5);
    let id = MoveId::new([1; 16]);
    let ended = Command::HostMoved { host: spare, id };
    let accepted = [Decision::Accepted];
    let rows: [(&str, &str, Command, Reason); 3] = [
        (
            "the gate has taken no rebuild",
            "the loop is in its warm-up",
            installed(),
            Reason::Rebuilding,
        ),
        (
            "the store reads failed",
            "a move outside the gate stands and the view holds no verified inventory",
            ended,
            Reason::Unknown,
        ),
        (
            "the store client raised a regression alarm",
            "the store client raised a regression alarm, no action unreleased",
            back_to(&[]),
            Reason::Busy,
        ),
    ];
    for (refusing, accepting, command, reason) in rows {
        let (first, second) = (case(refusing), case(accepting));
        assert_eq!(first.pair, second.pair, "{refusing}");
        let (refused, _) = answer(&first, vec![command.clone()]);
        assert_eq!(refused, [Decision::Refused(reason)], "{refusing}");
        let (taken, _) = answer(&second, vec![command]);
        assert_eq!(taken, accepted, "{accepting}");
    }
}

fn rebuild_from(gate: &mut Gate, earlier: &Gate, now_us: u64) {
    let log = earlier.unreleased().copied();
    gate.rebuild(log, [], earlier.kept(), earlier.members(), now_us)
        .unwrap();
}

#[test]
fn a_gate_ahead_of_its_rebuild_hides_its_halt_takes_a_resume_and_calls_a_logged_action_unknown() {
    let earlier = case("another shard changed owner with no transfer of the gate");
    let canary = earlier.gate.unreleased().next().unwrap().id;
    let waiting = (State::Held, Some(Reason::Rebuilding));

    let mut kept = Gate::succeeding(bounds(), &earlier.gate);
    let mut world = earlier.world.clone();
    let hidden = tick(&mut kept, &mut world, Vec::new());
    assert_eq!((hidden.state, hidden.reason), waiting);
    assert_eq!(kept.halt(), Some(Reason::Takeover));
    rebuild_from(&mut kept, &earlier.gate, world.now_us);
    world.later(1);
    let shown = tick(&mut kept, &mut world, Vec::new());
    assert_eq!((shown.state, shown.reason), earlier.pair);

    let mut resumed = Gate::succeeding(bounds(), &earlier.gate);
    let mut world = earlier.world.clone();
    let queued = vec![
        Command::Abandon { id: canary },
        Command::Resume,
        installed(),
    ];
    let taken = tick(&mut resumed, &mut world, queued);
    let decisions = [
        Decision::Refused(Reason::Unknown),
        Decision::Accepted,
        Decision::Refused(Reason::Rebuilding),
    ];
    assert_eq!(taken.decisions, decisions);
    assert_eq!((taken.state, taken.reason), waiting);
    assert_eq!(resumed.halt(), None);
    rebuild_from(&mut resumed, &earlier.gate, world.now_us);
    let restored: Vec<_> = resumed.unreleased().map(|action| action.id).collect();
    assert_eq!(restored, [canary]);
    world.later(1);
    let after = tick(&mut resumed, &mut world, Vec::new());
    assert_ne!(after.state, State::Halted);
    println!("AFTER|{}", read(&after));
}
