//! The plant switch's `changed` reading. Each planted branch that reports through `replaces` sets it when the rule
//! the branch replaces returns another verdict than the planted one, and leaves it clear when the branch is reached
//! and the rule agrees. Every case runs the planted and the unplanted gate from one state.

use super::gate::{admitted_pairs, solo, tick};
use super::*;
use crate::failover::report::Hold;

/// `f`'s result under `plant`, with the switch's reading after it.
fn under<T>(plant: Plant, f: impl FnOnce() -> T) -> (T, bool) {
    let out = with_plant(plant, f);
    (out, changed())
}

/// A tick's state, reason and admitted pairs, with the switch's reading after it.
type Ticked = ((State, Option<Reason>, Vec<(u64, u32)>), bool);

/// One tick of `commands` from a copy of `world` and `gate`, under `plant` when one is given.
fn ticked(world: &World, gate: &Gate, plant: Option<Plant>, commands: Vec<Command>) -> Ticked {
    let (mut world, mut gate) = (world.clone(), gate.clone());
    let run = move || {
        let outcome = tick(&mut gate, &mut world, commands);
        (outcome.state, outcome.reason, admitted_pairs(&outcome))
    };
    match plant {
        Some(plant) => under(plant, run),
        None => (run(), false),
    }
}

/// The solo zone once its canary, H1's restart of shard 1, is admitted: the world, the gate and the action.
fn canary_admitted() -> (World, Gate, Action) {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    (world, gate, first.admitted[0])
}

/// `action`'s grade over `world`, under `plant` when one is given, with the switch's reading after it.
fn graded(world: &mut World, action: &Action, plant: Option<Plant>) -> (Grade, bool) {
    let observation = world.observation();
    let grade = || grade(action, &observation, &bounds());
    match plant {
        Some(plant) => under(plant, grade),
        None => (grade(), false),
    }
}

#[test]
fn the_exclusion_plant_reads_changed_only_where_the_rule_refuses_a_pair_within_the_caps() {
    let pairs = [(host(1), Some(host(3)))];
    let admit = |flight: &[Host], hosts| room(&pairs, (flight, 0), host(1), false, (hosts, 1));
    assert_eq!(admit(&[host(3)], 2), Err(Reason::StandbyInFlight));
    assert_eq!(admit(&[host(4)], 2), Ok(()));
    let plant = Plant::BothInFlight;
    assert_eq!(under(plant, || admit(&[host(3)], 2)), (Ok(()), true));
    assert_eq!(
        under(plant, || admit(&[host(4)], 2)),
        (Ok(()), false),
        "the rule admits a host whose partner is not in flight"
    );
    assert_eq!(admit(&[host(3)], 1), Err(Reason::HostCap));
    assert_eq!(
        under(plant, || admit(&[host(3)], 1)),
        (Err(Reason::HostCap), false),
        "the caps refuse ahead of the planted branch"
    );
}

#[test]
fn the_unrestarted_healthy_plant_reads_changed_until_the_rule_grades_full_evidence() {
    let (mut world, _, action) = canary_admitted();
    let healthy = Grade::Healthy { full: true };
    let plant = Some(Plant::UnrestartedIsHealthy);
    assert_eq!(graded(&mut world, &action, None).0, Grade::Inconclusive);
    assert_eq!(graded(&mut world, &action, plant), (healthy, true));
    world.complete(&action);
    assert_eq!(graded(&mut world, &action, None).0, healthy);
    assert_eq!(
        graded(&mut world, &action, plant),
        (healthy, false),
        "the rule grades the restarted shard healthy with full evidence"
    );
}

#[test]
fn the_healthy_at_bump_plant_reads_changed_from_the_bump_until_the_rule_grades_full_evidence() {
    let (mut world, _, action) = canary_admitted();
    let healthy = Grade::Healthy { full: true };
    let plant = Some(Plant::HealthyAtBump);
    assert_eq!(graded(&mut world, &action, None).0, Grade::Inconclusive);
    assert_eq!(
        graded(&mut world, &action, plant),
        (Grade::Inconclusive, false),
        "the record keeps the admitted attempt count, so the planted branch is not reached"
    );
    // The bump alone: the record names the host at the next attempt count, under the report from before it.
    world.records.get_mut(&shard(1)).unwrap().attempts += 1;
    assert_eq!(graded(&mut world, &action, None).0, Grade::Inconclusive);
    assert_eq!(graded(&mut world, &action, plant), (healthy, true));
    world.records.get_mut(&shard(1)).unwrap().attempts -= 1;
    world.complete(&action);
    assert_eq!(graded(&mut world, &action, None).0, healthy);
    assert_eq!(
        graded(&mut world, &action, plant),
        (healthy, false),
        "the rule grades the restarted shard healthy with full evidence"
    );
}

#[test]
fn the_standby_unchecked_plant_reads_changed_only_where_a_standby_of_the_candidate_is_not_ready() {
    let plant = Some(Plant::StandbyUnchecked);
    let first = vec![start(A, release(1, NEW))];
    let mut world = World::new();
    let admitted = (State::Admitting, None, vec![(1, 1)]);
    assert_eq!(ticked(&world, &gate(), None, first.clone()).0, admitted);
    assert_eq!(
        ticked(&world, &gate(), plant, first.clone()),
        (admitted.clone(), false),
        "every standby of H1's shards is ready"
    );
    world.hosts.get_mut(&host(4)).unwrap().recovery = Gauge::known(1, 1);
    let (refused, _) = ticked(&world, &gate(), None, first.clone());
    assert_eq!(refused.1, Some(Reason::Headroom));
    assert_eq!(refused.2, []);
    assert_eq!(ticked(&world, &gate(), plant, first), (admitted, true));
}

#[test]
fn the_refusal_unread_plant_reads_changed_only_where_the_rule_halts_for_a_watched_action() {
    let plant = Some(Plant::RefusalUnread);
    let (world, gate, _) = canary_admitted();
    let waiting = (State::Verifying, Some(Reason::Canary), vec![]);
    let halted = (State::Halted, Some(Reason::RestartRefused), vec![]);
    assert_eq!(ticked(&world, &gate, None, Vec::new()).0, waiting);
    assert_eq!(
        ticked(&world, &gate, plant, Vec::new()),
        (waiting.clone(), false),
        "no restart is refused or held"
    );
    // The canary's own entry reports the hold, which the action's grade reads.
    let mut held = world.clone();
    held.entry(1).hold = Some(Hold::Held);
    assert_eq!(ticked(&held, &gate, None, Vec::new()).0, halted);
    assert_eq!(
        ticked(&held, &gate, plant, Vec::new()),
        (waiting.clone(), true)
    );
    // The survey reads a hold on the canary's shard, which the zone-wide halt inputs read.
    let hold = (ShardState::Protected, Some(Blocker::DeviceFailureHold));
    let mut blocked = world.clone();
    blocked.states.insert(shard(1), hold);
    assert_eq!(ticked(&blocked, &gate, None, Vec::new()).0, halted);
    assert_eq!(
        ticked(&blocked, &gate, plant, Vec::new()),
        (waiting.clone(), true)
    );
    let mut elsewhere = world.clone();
    elsewhere.states.insert(shard(2), hold);
    assert_eq!(ticked(&elsewhere, &gate, None, Vec::new()).0, waiting);
    assert_eq!(
        ticked(&elsewhere, &gate, plant, Vec::new()),
        (waiting, false),
        "the hold names a shard that no watched action restarts"
    );
}

/// The four-host zone one tick before the gate reads the restart of `last`, a shard of color A: every restart of
/// the color admitted before it holds full evidence, and `last`'s record names no checkpoint of its new tenure.
fn color_a_up_to(last: u32) -> (World, Gate) {
    let mut world = World::new();
    let mut gate = gate();
    let mut commands = vec![start(A, release(1, NEW))];
    for _ in 0..8 {
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        world.later(20);
        for action in &outcome.admitted {
            world.complete(action);
            if action.shard.0 == shard(last) {
                world.records.get_mut(&shard(last)).unwrap().checkpoint = None;
                return (world, gate);
            }
        }
    }
    panic!("the wave admitted no restart of shard {last}");
}

#[test]
fn the_color_on_basic_plant_reads_changed_only_where_basic_evidence_completes_the_color() {
    let plant = Some(Plant::ColorOnBasic);
    // Shard 2 is the color's last restart: with it at basic evidence every shard of the color holds evidence.
    let (mut world, gate) = color_a_up_to(2);
    let (waits, _) = ticked(&world, &gate, None, Vec::new());
    assert_eq!(waits, (State::Verifying, None, vec![]));
    let done = (State::Done, None, vec![]);
    assert_eq!(
        ticked(&world, &gate, plant, Vec::new()),
        (done.clone(), true)
    );
    let record = world.records.get_mut(&shard(2)).unwrap();
    record.checkpoint = Some(NamedCheckpoint {
        session: session_of(record.generation.get() as u32, record.attempts * 2),
        ..NamedCheckpoint::default()
    });
    assert_eq!(ticked(&world, &gate, None, Vec::new()).0, done);
    assert_eq!(
        ticked(&world, &gate, plant, Vec::new()),
        (done, false),
        "the rule reads the color done on full evidence"
    );
    // Shard 5 at basic evidence beside shard 2 with none: the color is undone under either reading.
    let (world, gate) = color_a_up_to(5);
    let next = (State::Admitting, None, vec![(2, 2)]);
    assert_eq!(ticked(&world, &gate, None, Vec::new()).0, next);
    assert_eq!(
        ticked(&world, &gate, plant, Vec::new()),
        (next, false),
        "a shard of the color holds no evidence"
    );
}

#[test]
fn the_canary_on_basic_plant_reads_changed_only_while_the_canary_holds_basic_evidence_alone() {
    let plant = Some(Plant::CanaryOnBasic);
    let (mut world, gate, canary) = canary_admitted();
    let waiting = (State::Verifying, Some(Reason::Canary), vec![]);
    assert_eq!(ticked(&world, &gate, None, Vec::new()).0, waiting);
    assert_eq!(
        ticked(&world, &gate, plant, Vec::new()),
        (waiting.clone(), false),
        "the canary is unverified, and waits under either reading"
    );
    world.complete(&canary);
    let next = (State::Admitting, None, vec![(1, 5)]);
    assert_eq!(ticked(&world, &gate, None, Vec::new()).0, next);
    assert_eq!(
        ticked(&world, &gate, plant, Vec::new()),
        (next.clone(), false),
        "the canary holds full evidence"
    );
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    assert_eq!(ticked(&world, &gate, None, Vec::new()).0, waiting);
    assert_eq!(ticked(&world, &gate, plant, Vec::new()), (next, true));
}

/// The four-host zone with every restart of color A at full evidence, and the gate once it read that color done.
fn color_a_done() -> (World, Gate) {
    let mut world = World::new();
    let mut gate = gate();
    let mut commands = vec![start(A, release(1, NEW))];
    for _ in 0..12 {
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        world.later(20);
        for action in &outcome.admitted {
            world.complete(action);
        }
        if outcome.state == State::Done {
            return (world, gate);
        }
    }
    panic!("the gate read color A done in no tick");
}

#[test]
fn the_later_color_done_plant_reads_changed_only_where_the_rule_reads_a_later_color_undone() {
    let plant = Some(Plant::LaterColorDone);
    let first = vec![start(A, release(1, NEW))];
    let admitted = (State::Admitting, None, vec![(1, 1)]);
    assert_eq!(
        ticked(&World::new(), &gate(), None, first.clone()).0,
        admitted
    );
    assert_eq!(
        ticked(&World::new(), &gate(), plant, first),
        (admitted, false),
        "the planted branch leaves the release's first color to the rule"
    );
    // Color B at its start: no shard of H3 and H4 has restarted.
    let (mut world, mut gate) = color_a_done();
    let second = vec![start(B, release(1, NEW))];
    let (starts, _) = ticked(&world, &gate, None, second.clone());
    assert_eq!(starts, (State::Admitting, None, vec![(3, 3)]));
    let done = (State::Done, None, vec![]);
    assert_eq!(
        ticked(&world, &gate, plant, second.clone()),
        (done.clone(), true)
    );
    // Color B run to its end under the rule: both readings agree.
    let mut commands = second;
    for _ in 0..12 {
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        world.later(20);
        for action in &outcome.admitted {
            world.complete(action);
        }
    }
    assert_eq!(ticked(&world, &gate, None, Vec::new()).0, done);
    assert_eq!(
        ticked(&world, &gate, plant, Vec::new()),
        (done, false),
        "the rule reads the second color done"
    );
}

#[test]
fn the_omitted_unread_plant_reads_changed_only_where_a_report_lists_an_omitted_shard_s_volume() {
    let plant = Some(Plant::OmittedUnread);
    let first = vec![start(A, release(1, NEW))];
    let mut world = solo();
    world.put(sixth(2, 1));
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    let admitted = (State::Admitting, None, vec![(1, 1)]);
    let held = (State::Held, Some(Reason::Inventory), vec![]);
    assert_eq!(ticked(&world, &gate(), None, first.clone()).0, held);
    assert_eq!(
        ticked(&world, &gate(), plant, first.clone()),
        (admitted.clone(), true)
    );
    world.unlisted.push(shard(6));
    world.relist = owner_alone;
    assert_eq!(ticked(&world, &gate(), None, first.clone()).0, admitted);
    assert_eq!(
        ticked(&world, &gate(), plant, first),
        (admitted, false),
        "host 1 lists no volume of shard 6, and the listing shows it detached"
    );
}

#[test]
fn the_listing_unread_plant_reads_changed_only_where_the_listing_alone_shows_the_attachment() {
    let plant = Some(Plant::ListingUnread);
    let first = vec![start(A, release(1, NEW))];
    let mut world = solo();
    world.put(sixth(2, 1));
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    world.unlisted.push(shard(6));
    let admitted = (State::Admitting, None, vec![(1, 1)]);
    let held = (State::Held, Some(Reason::Inventory), vec![]);
    assert_eq!(ticked(&world, &gate(), None, first.clone()).0, held);
    assert_eq!(
        ticked(&world, &gate(), plant, first.clone()),
        (admitted.clone(), true)
    );
    world.relist = owner_alone;
    assert_eq!(ticked(&world, &gate(), None, first.clone()).0, admitted);
    assert_eq!(
        ticked(&world, &gate(), plant, first.clone()),
        (admitted, false),
        "the listing shows host 1 detached"
    );
    world.relist = Some;
    world.unlisted.clear();
    assert_eq!(ticked(&world, &gate(), None, first.clone()).0, held);
    assert_eq!(
        ticked(&world, &gate(), plant, first),
        (held, false),
        "host 1's own report lists the volume, ahead of a listing that shows it attached"
    );
}
