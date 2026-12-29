//! These cases count report walks per tick and capture tick outcomes and deliverability results for unreleased actions.

use std::cell::RefCell;

use super::gate::naming;
use super::rules::gate_with;
use super::*;
use crate::failover::zone_loop::directory::MAX_HOSTS;

type Answer = (TickOutcome, Vec<(ExitOperation, Result<(), Reason>)>);

thread_local! {
    static ANSWERS: RefCell<Option<Vec<Answer>>> = const { RefCell::new(None) };
}

/// `answered` records, while [`answers`] runs a case, the tick's outcome and `Gate::deliverable` of each unreleased action.
pub(super) fn answered(gate: &mut Gate, observation: &Observation<'_>, outcome: &TickOutcome) {
    ANSWERS.with(|answers| {
        if let Some(answers) = answers.borrow_mut().as_mut() {
            let unreleased: Vec<ExitOperation> =
                gate.unreleased().map(|action| action.id).collect();
            let delivered = (unreleased.into_iter())
                .map(|id| (id, gate.deliverable(id, observation)))
                .collect();
            answers.push((outcome.clone(), delivered));
        }
    });
}

pub(super) fn answers(case: fn()) -> Vec<Answer> {
    ANSWERS.with(|answers| answers.replace(Some(Vec::new())));
    case();
    ANSWERS.with(|answers| answers.take()).unwrap_or_default()
}

fn named_by_hosts_1_and_2(mut world: World) -> World {
    world.inputs.inventory = false;
    let mut entry = standby_entry(&shard_record(7, 2, Some(4)));
    entry.role = None;
    for (at, name) in [(1, "vol-71"), (2, "vol-72")] {
        entry.volume = volume(name);
        world.departed.push((host(at), entry));
    }
    world
}

/// The counts correspond, in order, to the tick that receives `Start` and the next tick, which receives an empty command list.
fn walks_of_two_ticks(mut world: World) -> [usize; 2] {
    let mut gate = gate_with(2, 2);
    let mut walked = [0; 2];
    let commands = [vec![start(A, release(1, NEW))], Vec::new()];
    for (at, commands) in commands.into_iter().enumerate() {
        world.later(1);
        let observation = world.observation();
        walks();
        let outcome = gate.tick(&observation, commands);
        walked[at] = walks();
        let answer = (outcome.state, outcome.reason, outcome.admitted.len());
        assert_eq!(answer, (State::Held, Some(Reason::Inventory), 0));
    }
    walked
}

#[test]
fn a_tick_walks_the_reports_twice_for_its_names_whatever_the_number_of_its_candidates() {
    assert_eq!(walks_of_two_ticks(named_by_hosts_1_and_2(solo())), [2, 2]);
    assert_eq!(
        walks_of_two_ticks(named_by_hosts_1_and_2(World::new())),
        [2, 2]
    );
}

fn listing_reads_of_three_ticks() -> [usize; 3] {
    let mut world = named_by_hosts_1_and_2(World::new());
    let mut gate = gate_with(2, 2);
    let mut reads = [0; 3];
    let wave = vec![start(A, release(1, NEW))];
    for (at, commands) in [Vec::new(), wave, Vec::new()].into_iter().enumerate() {
        if at == 2 {
            world.departed.clear();
        }
        world.later(1);
        let observation = world.observation();
        listing_reads();
        let outcome = gate.tick(&observation, commands);
        reads[at] = listing_reads();
        let held = (State::Held, Some(Reason::Inventory));
        let idle = (State::Idle, Some(Reason::NoWave));
        let expected = if at == 0 { idle } else { held };
        assert_eq!((outcome.state, outcome.reason), expected, "tick {at}");
        assert_eq!(outcome.admitted, []);
    }
    reads
}

#[test]
fn a_tick_reads_the_listing_once_for_its_names_and_only_where_a_check_reaches_it() {
    assert_eq!(listing_reads_of_three_ticks(), [0, 0, 1]);
}

#[test]
fn control_names_by_check_fails_the_listing_read_count() {
    let reads = with_plant(Plant::NamesByCheck, listing_reads_of_three_ticks);
    assert_eq!(reads, [0, 4, 4]);
}

#[test]
fn control_names_by_check_fails_the_walk_count() {
    let one = with_plant(Plant::NamesByCheck, || {
        walks_of_two_ticks(named_by_hosts_1_and_2(solo()))
    });
    let two = with_plant(Plant::NamesByCheck, || {
        walks_of_two_ticks(named_by_hosts_1_and_2(World::new()))
    });
    assert_eq!((one, two), ([6, 8], [10, 12]));
}

#[test]
pub(super) fn a_wave_past_the_name_bound_answers_its_first_candidate_s_own_refusal() {
    let mut world = naming(MAX_HOSTS + 1);
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, A);
    world.entry(1).withheld = true;
    let mut gate = gate_with(2, 2);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (first.state, first.reason),
        (State::Held, Some(Reason::OwnerNotServing))
    );
    world.entry(1).withheld = false;
    world.later(1);
    let second = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (second.state, second.reason),
        (State::Held, Some(Reason::Inventory))
    );
}
