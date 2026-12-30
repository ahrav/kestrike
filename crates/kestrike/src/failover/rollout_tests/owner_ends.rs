use super::gate::admitted_pairs;
use super::*;
use crate::failover::report::Ended;
use crate::net::ownership::ShardGeneration;

pub(super) type Rise = (u32, Option<Ended>);

pub(super) const FAULT: Option<Ended> = Some(Ended::Fault);
pub(super) const HALTED: (State, Option<Reason>) = (State::Halted, Some(Reason::OwnerEnded));

pub(super) fn step(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    world.later(20);
    tick(gate, world, commands)
}

fn pairs_of(admitted: &[Action]) -> Vec<(u64, u32)> {
    let pair = |action: &Action| (action.host.get(), action.shard.0.get());
    admitted.iter().map(pair).collect()
}

pub(super) fn starts_again(world: &mut World, at: u32, ended: Option<Ended>) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.attempts += 1;
    let entry = VolumeEntry {
        ended,
        ..serving_entry(record)
    };
    world.entries.insert(shard(at), entry);
}

pub(super) fn wave() -> (Gate, World, Vec<Command>) {
    (gate(), World::new(), vec![start(A, release(1, NEW))])
}

pub(super) fn restarted(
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
    let back = Command::Rollback {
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
    };
    let roads = [
        ("resume", true, resumption()),
        ("rollback", true, back),
        ("the second color", false, start(B, release(1, NEW))),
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
        let mut read = step(&mut gate, &mut world, vec![anew(road)]);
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

fn flips(world: &mut World, at: u32) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
    record.attempts = 1;
    let entry = VolumeEntry {
        ended: FAULT,
        ..serving_entry(record)
    };
    world.entries.insert(shard(at), entry);
}

#[test]
fn a_flip_on_the_restart_s_host_is_no_end_and_the_ends_on_both_sides_of_it_count() {
    for ahead in [0, 1] {
        let (mut gate, mut world, commands) = wave();
        restarted(&mut gate, &mut world, commands, 2);
        for _ in 0..ahead {
            starts_again(&mut world, 1, FAULT);
            step(&mut gate, &mut world, Vec::new());
        }
        flips(&mut world, 1);
        for _ in 0..2 {
            step(&mut gate, &mut world, Vec::new());
            assert_eq!(gate.halt(), None, "{ahead} ahead: the flip");
        }
        for end in ahead + 1..=2 {
            starts_again(&mut world, 1, FAULT);
            step(&mut gate, &mut world, Vec::new());
            let halt = (end == 2).then_some(Reason::OwnerEnded);
            assert_eq!(gate.halt(), halt, "{ahead} ahead: end {end}");
        }
    }
}

#[test]
fn a_shard_restarted_again_behind_its_flip_counts_each_end_once() {
    let (mut gate, mut world, mut commands) = wave();
    for number in [1, 5] {
        let admitted = step(&mut gate, &mut world, std::mem::take(&mut commands)).admitted;
        assert_eq!(pairs_of(&admitted), [(1, number)]);
        world.complete(&admitted[0]);
    }
    world.records.get_mut(&shard(5)).unwrap().checkpoint = None;
    world.unenrolled.push(shard(2));
    step(&mut gate, &mut world, Vec::new());
    flips(&mut world, 5);
    let again = step(&mut gate, &mut world, Vec::new()).admitted;
    assert_eq!(pairs_of(&again), [(1, 5)]);
    world.complete(&again[0]);
    step(&mut gate, &mut world, Vec::new());
    for end in 1..=2 {
        starts_again(&mut world, 5, FAULT);
        step(&mut gate, &mut world, Vec::new());
        let halt = (end == 2).then_some(Reason::OwnerEnded);
        assert_eq!(gate.halt(), halt, "end {end}");
    }
}

#[test]
fn no_install_of_the_same_release_sets_the_count_back() {
    let (mut gate, mut world, commands) = wave();
    restarted(&mut gate, &mut world, commands, 2);
    for _ in 0..2 {
        starts_again(&mut world, 1, FAULT);
        step(&mut gate, &mut world, Vec::new());
    }
    assert_eq!(gate.halt(), Some(Reason::OwnerEnded));
    let Command::Start {
        release,
        authorization,
        ..
    } = start(A, release(1, NEW))
    else {
        unreachable!("start builds a Start");
    };
    let again = Command::Rollback {
        release,
        authorization,
        order: mint(),
    };
    let read = step(&mut gate, &mut world, vec![again]);
    assert_eq!(read.decisions, [Decision::Accepted]);
    assert_eq!((read.state, read.reason), HALTED);
    assert_eq!(admitted_pairs(&read), []);
}

#[test]
fn a_resume_sets_the_count_back_with_no_halt_as_well() {
    let (mut gate, mut world, commands) = wave();
    restarted(&mut gate, &mut world, commands, 2);
    for (commands, halt) in [
        (vec![], None),
        (vec![resumption()], None),
        (vec![], None),
        (vec![], Some(Reason::OwnerEnded)),
    ] {
        if commands.is_empty() {
            starts_again(&mut world, 1, FAULT);
        }
        step(&mut gate, &mut world, commands);
        assert_eq!(gate.halt(), halt);
    }
}

#[test]
fn an_end_ahead_of_the_restart_s_receipt_is_the_earlier_build_s_under_an_agent_that_moved_first() {
    let (mut gate, mut world, commands) = wave();
    world.hosts.get_mut(&host(1)).unwrap().digest = Some(NEW);
    let admitted = step(&mut gate, &mut world, commands).admitted;
    assert_eq!(pairs_of(&admitted), [(1, 1)]);
    step(&mut gate, &mut world, Vec::new());
    for (end, halt) in [(1, None), (2, None), (3, Some(Reason::OwnerEnded))] {
        starts_again(&mut world, 1, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "end {end} behind the admitted tenure");
    }
}

#[test]
fn a_tenure_read_under_another_build_counts_under_no_later_one() {
    let (mut gate, mut world, commands) = wave();
    restarted(&mut gate, &mut world, commands, 2);
    starts_again(&mut world, 1, FAULT);
    step(&mut gate, &mut world, Vec::new());
    for (digest, ends, halt) in [
        (OLD, 1, None),
        (NEW, 0, None),
        (NEW, 1, Some(Reason::OwnerEnded)),
    ] {
        world.hosts.get_mut(&host(1)).unwrap().digest = Some(digest);
        for _ in 0..ends {
            starts_again(&mut world, 1, FAULT);
        }
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt);
    }
}

#[test]
fn a_tenure_read_again_behind_an_older_view_counts_once() {
    let (mut gate, mut world, commands) = wave();
    restarted(&mut gate, &mut world, commands, 2);
    let ahead = world.clone();
    starts_again(&mut world, 1, FAULT);
    let behind = world.clone();
    for view in [&behind, &ahead, &behind] {
        world.records.clone_from(&view.records);
        world.entries.clone_from(&view.entries);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None);
    }
}

#[test]
fn a_report_that_names_no_build_leaves_the_end_to_the_report_that_names_it() {
    let (mut gate, mut world, commands) = wave();
    restarted(&mut gate, &mut world, commands, 2);
    for (digest, ends, halt) in [
        (None, 1, None),
        (Some(NEW), 0, None),
        (None, 1, None),
        (Some(NEW), 0, Some(Reason::OwnerEnded)),
    ] {
        world.hosts.get_mut(&host(1)).unwrap().digest = digest;
        for _ in 0..ends {
            starts_again(&mut world, 1, FAULT);
        }
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "{digest:?}");
    }
}

#[test]
fn one_end_counts_once_beside_the_ended_restart_that_a_log_brings_back() {
    let (mut gate, mut world, commands) = wave();
    let first = step(&mut gate, &mut world, commands).admitted[0];
    starts_again(&mut world, 1, FAULT);
    let next = step(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((first.shard.0, next.shard.0), (shard(1), shard(1)));
    world.complete(&next);
    for _ in 0..3 {
        step(&mut gate, &mut world, Vec::new());
    }
    gate.rebuild([first, next], [], None, world.now_us).unwrap();
    for _ in 0..2 {
        step(&mut gate, &mut world, Vec::new());
    }
    for halt in [None, Some(Reason::OwnerEnded)] {
        starts_again(&mut world, 1, FAULT);
        step(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt);
    }
}

/// A split volume ends with both of its ranges at once. The wave counts that as one owner's end, as it counts a
/// whole volume's, and the volume's second end halts it.
#[test]
fn a_split_volume_s_end_counts_one_owner_and_its_second_end_halts_the_wave() {
    let _split = crate::host::plan::SplitVolumes::admitted();
    let states = |split: bool| {
        let (mut gate, mut world, commands) = wave();
        if split {
            let record = world.records.get_mut(&shard(1)).unwrap();
            record.follow = Some(crate::failover::records::Follow {
                leader: shard(1),
                range: crate::failover::identity::Split::new(2, 0).unwrap(),
                under: 0,
            });
        }
        restarted(&mut gate, &mut world, commands, 2);
        [FAULT, FAULT].map(|end| {
            starts_again(&mut world, 1, end);
            let outcome = step(&mut gate, &mut world, Vec::new());
            (outcome.state, outcome.reason) == HALTED
        })
    };
    assert_eq!(states(false), [false, true]);
    assert_eq!(states(true), [false, true]);
}
