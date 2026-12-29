use super::gate::admitted_pairs;
use super::*;
use crate::failover::report::Ended;

type Rise = (u32, Option<Ended>);

const FAULT: Option<Ended> = Some(Ended::Fault);
const HALTED: (State, Option<Reason>) = (State::Halted, Some(Reason::OwnerEnded));

fn step(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    world.later(20);
    tick(gate, world, commands)
}

fn starts_again(world: &mut World, at: u32, ended: Option<Ended>) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.attempts += 1;
    let entry = VolumeEntry {
        ended,
        ..serving_entry(record)
    };
    world.entries.insert(shard(at), entry);
}

fn wave() -> (Gate, World, Vec<Command>) {
    (gate(), World::new(), vec![start(A, release(1, NEW))])
}

fn restarted(
    gate: &mut Gate,
    world: &mut World,
    mut commands: Vec<Command>,
    count: usize,
) -> Vec<Action> {
    let mut log = Vec::new();
    while log.len() < count {
        let admitted = step(gate, world, std::mem::take(&mut commands)).admitted;
        assert_eq!(admitted.len(), 1, "restart {}", log.len());
        world.complete(&admitted[0]);
        log.extend(admitted);
    }
    step(gate, world, commands);
    log
}

#[test]
fn a_second_end_by_fault_behind_the_release_s_restarts_halts_and_no_other_rise_does() {
    let rerun = Some(Ended::Rerun);
    let histories: [(&str, &[Rise], bool); 8] = [
        ("one end", &[(1, FAULT)], false),
        ("two of one shard", &[(1, FAULT), (1, FAULT)], true),
        ("one of each of two", &[(1, FAULT), (5, FAULT)], true),
        (
            "two with a roll between them",
            &[(1, FAULT), (1, rerun), (1, FAULT)],
            true,
        ),
        (
            "one end and a roll behind it",
            &[(1, FAULT), (1, rerun), (5, rerun)],
            false,
        ),
        (
            "planned rolls",
            &[(1, rerun), (5, rerun), (1, rerun), (5, rerun)],
            false,
        ),
        (
            "starts of a new supervisor",
            &[(1, None), (5, None), (1, None)],
            false,
        ),
        (
            "each other label",
            &[
                (1, Some(Ended::Stopped)),
                (1, Some(Ended::Held)),
                (1, Some(Ended::Deposed)),
                (1, Some(Ended::RoleChanged)),
                (1, Some(Ended::Takeover)),
            ],
            false,
        ),
    ];
    for (name, history, halts) in histories {
        let (mut gate, mut world, commands) = wave();
        restarted(&mut gate, &mut world, commands, 2);
        let last = history.len() - 1;
        for (at, &(number, ended)) in history.iter().enumerate() {
            starts_again(&mut world, number, ended);
            for reading in 0..3 {
                let read = step(&mut gate, &mut world, Vec::new());
                let pair = (read.state, read.reason);
                let wanted = halts && at == last;
                assert_eq!(
                    pair == HALTED,
                    wanted,
                    "{name}: rise {at}, reading {reading}"
                );
                assert_eq!(gate.halt().is_some(), wanted, "{name}: rise {at}");
            }
        }
    }
}

#[test]
fn an_end_counts_from_basic_evidence_on_and_from_the_admission_for_the_canary_alone() {
    for (canary, verified, halts) in [
        (true, false, true),
        (false, false, false),
        (false, true, true),
    ] {
        let (mut gate, mut world, commands) = wave();
        let ahead = usize::from(!canary);
        restarted(&mut gate, &mut world, commands[..ahead].to_vec(), ahead);
        let commands = commands[ahead..].to_vec();
        if canary {
            step(&mut gate, &mut world, commands);
        }
        let standing: Vec<Action> = gate.unreleased().copied().collect();
        let [action] = standing[..] else {
            panic!("canary {canary}: {standing:?}");
        };
        let number = action.shard.0.get();
        world.complete(&action);
        world.records.get_mut(&action.shard.0).unwrap().checkpoint = None;
        if !verified {
            world.unenrolled.push(action.shard.0);
        }
        for _ in 0..2 {
            starts_again(&mut world, number, FAULT);
            step(&mut gate, &mut world, Vec::new());
        }
        let name = format!("canary {canary}, verified {verified}");
        assert_eq!(
            gate.unreleased().any(|row| row.id == action.id),
            !verified,
            "{name}"
        );
        assert_eq!(gate.halt(), halts.then_some(Reason::OwnerEnded), "{name}");
    }
}

#[test]
fn the_label_of_the_restart_s_own_first_tenure_is_no_end_of_the_release() {
    let (mut gate, mut world, commands) = wave();
    for number in [1, 5] {
        let admitted = step(&mut gate, &mut world, commands[..1 - number / 5].to_vec()).admitted;
        assert_eq!(admitted[0].shard.0.get() as usize, number);
        world.complete(&admitted[0]);
        world.entry(number as u32).ended = FAULT;
    }
    for _ in 0..3 {
        step(&mut gate, &mut world, Vec::new());
    }
    assert_eq!(gate.halt(), None);
}

#[test]
fn the_count_runs_over_the_release_s_colors_and_ends_at_an_accepted_resume_and_at_another_release()
{
    type Road = fn() -> Option<Command>;
    let back = || {
        Some(Command::Rollback {
            order: mint(),
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: OLD,
                until_us: 1_000_000_000,
            },
            release: release(3, OLD),
        })
    };
    let roads: [(&str, bool, Road); 3] = [
        ("resume", true, || Some(resumption())),
        ("rollback", true, back),
        ("the second color", false, || None),
    ];
    for (name, ends, road) in roads {
        let (mut gate, mut world, commands) = wave();
        restarted(&mut gate, &mut world, commands, 3);
        let done = step(&mut gate, &mut world, Vec::new());
        assert_eq!(done.state, State::Done, "{name}");
        starts_again(&mut world, 1, FAULT);
        step(&mut gate, &mut world, Vec::new());
        if ends {
            starts_again(&mut world, 2, FAULT);
            let halted = step(&mut gate, &mut world, Vec::new());
            assert_eq!((halted.state, halted.reason), HALTED, "{name}");
        }
        let command = road().unwrap_or_else(|| start(B, release(1, NEW)));
        let mut read = step(&mut gate, &mut world, vec![command]);
        assert_eq!(read.decisions, [Decision::Accepted], "{name}");
        let rounds = if ends { 3 } else { 1 };
        for _ in 0..rounds {
            assert_eq!(gate.halt(), None, "{name}: no end behind the command");
            for action in &read.admitted {
                world.complete(action);
                let target = gate.installed().map(|(held, _)| held.target);
                world.hosts.get_mut(&action.host).unwrap().digest = target;
            }
            read = step(&mut gate, &mut world, Vec::new());
        }
        let number = if name == "rollback" { 1 } else { 5 };
        for again in 0..2 {
            starts_again(&mut world, number, FAULT);
            step(&mut gate, &mut world, Vec::new());
            let halts = !ends || again == 1;
            let wanted = halts.then_some(Reason::OwnerEnded);
            assert_eq!(gate.halt(), wanted, "{name}: end {again} behind it");
        }
    }
}

#[test]
fn a_gate_that_takes_the_record_keeps_the_count_and_one_over_the_log_counts_no_end_it_did_not_see()
{
    for handed in [true, false] {
        let (mut gate, mut world, commands) = wave();
        let log = restarted(&mut gate, &mut world, commands, 3);
        starts_again(&mut world, 1, FAULT);
        starts_again(&mut world, 1, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "two ends between two ticks read as one");
        let mut next = Gate::new(bounds());
        let record = handed.then(|| gate.handover());
        next.rebuild(log, [], record, world.now_us).unwrap();
        let renewed = renewal(A, release(1, NEW), 1);
        let taken = step(&mut next, &mut world, vec![renewed]);
        assert_eq!(taken.decisions, [Decision::Accepted], "handed {handed}");
        step(&mut next, &mut world, Vec::new());
        assert_eq!(next.halt(), None, "handed {handed}");
        for again in 0..2 {
            starts_again(&mut world, 1, FAULT);
            step(&mut next, &mut world, Vec::new());
            let wanted = (handed || again == 1).then_some(Reason::OwnerEnded);
            assert_eq!(next.halt(), wanted, "handed {handed}: end {again}");
        }
    }
}

#[test]
fn an_end_on_another_build_or_behind_the_last_color_counts_for_no_release() {
    let (mut gate, mut world, commands) = wave();
    restarted(&mut gate, &mut world, commands, 2);
    world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD);
    for _ in 0..3 {
        starts_again(&mut world, 1, FAULT);
        step(&mut gate, &mut world, Vec::new());
    }
    assert_eq!(gate.halt(), None, "an end on the earlier build");

    let (mut gate, mut world, commands) = wave();
    restarted(&mut gate, &mut world, commands, 3);
    let second = vec![start(B, release(1, NEW))];
    restarted(&mut gate, &mut world, second, 2);
    let done = step(&mut gate, &mut world, Vec::new());
    assert_eq!((done.state, admitted_pairs(&done)), (State::Done, vec![]));
    for number in [1, 1, 3, 3] {
        starts_again(&mut world, number, FAULT);
        let read = step(&mut gate, &mut world, Vec::new());
        assert_eq!(read.state, State::Done, "behind the last color");
    }
    let command = super::rules::handoff(&world, 2, 7);
    let moved = step(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(2, 2)]);
    assert_eq!(gate.halt(), None, "an action behind the last color");
}

#[test]
fn a_tick_refused_at_the_bound_of_the_kept_baselines_counts_an_end_and_halts() {
    let (mut gate, mut world, extra) = super::complete::crowded();
    let canary = gate.unreleased().next().copied().unwrap();
    world.later(20);
    world.complete(&canary);
    step(&mut gate, &mut world, Vec::new());
    world.omitted = extra;
    for again in 0..2 {
        starts_again(&mut world, 1, FAULT);
        let read = step(&mut gate, &mut world, Vec::new());
        let wanted = match again {
            0 => (State::Held, Some(Reason::Inventory)),
            _ => HALTED,
        };
        assert_eq!((read.state, read.reason), wanted, "end {again}");
    }
}
