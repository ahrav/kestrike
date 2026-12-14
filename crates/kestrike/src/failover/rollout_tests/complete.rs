//! Under COMPLETE, the gate holds the color at `Held` with reason `Inventory` and retains the omitted shard's
//! takeover baseline until the view lists the shard again or the gate accepts its removal.

use super::*;
use crate::failover::records::VolumeState;
use crate::failover::standbys::MAX_SLOTS;

type Read = (State, Option<Reason>);

const HELD: Read = (State::Held, Some(Reason::Inventory));

/// Each tick runs 20 us after the previous tick and observes completion of the actions pending at its start.
fn run(
    gate: &mut Gate,
    world: &mut World,
    mut pending: Vec<Action>,
    ticks: usize,
) -> (Vec<Read>, Vec<(u64, u32)>) {
    let (mut reads, mut order) = (Vec::new(), Vec::new());
    for _ in 0..ticks {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(gate, world, Vec::new());
        reads.push((outcome.state, outcome.reason));
        order.extend(admitted_pairs(&outcome));
        pending.extend(outcome.admitted.iter().copied());
    }
    (reads, order)
}

/// The view first omits shard 5 on the tick after the gate admits host 1's canary on shard 1.
fn held_by_shard_5() -> (Gate, World, Vec<Read>) {
    let mut world = solo();
    world.inputs.inventory = false;
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.omitted.push(shard(5));
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(order, []);
    (gate, world, reads)
}

fn removal(gate: &Gate, at: u32) -> Command {
    let recorded_us = (gate.omissions())
        .find(|omission| omission.shard == shard(at))
        .map_or(0, |omission| omission.recorded_us);
    Command::Removed {
        shard: shard(at),
        recorded_us,
    }
}

fn take_over(world: &mut World, at: u32, owner: u64) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.owner = host(owner);
    record.attempts += 1;
}

#[test]
fn a_color_with_a_shard_the_view_omits_reads_no_done_and_keeps_the_shard_s_baseline() {
    let (mut gate, mut world, reads) = held_by_shard_5();
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    take_over(&mut world, 5, 4);
    let (omitting, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(omitting, [HELD, HELD]);
    world.omitted.clear();
    let (listed, order) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [(State::Halted, Some(Reason::Takeover))]);
    assert_eq!(order, []);
}

#[test]
fn a_shard_listed_again_under_its_owner_is_restarted_before_its_color_reads_done() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.omitted.clear();
    let (reads, order) = run(&mut gate, &mut world, Vec::new(), 4);
    assert_eq!(order, [(1, 5)]);
    assert_eq!(reads.first().map(|read| read.0), Some(State::Admitting));
    assert_eq!(reads.last(), Some(&(State::Done, None)));
}

#[test]
fn a_later_color_is_refused_while_an_omitted_shard_holds_the_installed_color() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    assert_eq!((later.state, later.reason), HELD);
}

#[test]
fn a_removal_is_accepted_only_on_fresh_reports_that_list_no_volume_of_the_shard() {
    let (mut gate, mut world, _) = held_by_shard_5();
    let removed = || vec![removal(&held_by_shard_5().0, 5)];
    world.later(20);
    let reported = tick(&mut gate, &mut world, removed());
    assert_eq!(reported.decisions, [Decision::Refused(Reason::Inventory)]);
    assert_eq!((reported.state, reported.reason), HELD);
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.later(20);
    let standby = tick(&mut gate, &mut world, removed());
    assert_eq!(standby.decisions, [Decision::Refused(Reason::Inventory)]);
    world.unlisted.push(shard(5));
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    world.later(20);
    let stale = tick(&mut gate, &mut world, removed());
    assert_eq!(stale.decisions, [Decision::Refused(Reason::Stale)]);
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    world.later(20);
    let listed = tick(
        &mut gate,
        &mut world,
        vec![removal(&held_by_shard_5().0, 2)],
    );
    assert_eq!(listed.decisions, [Decision::Refused(Reason::Unknown)]);
    assert_eq!((listed.state, listed.reason), HELD);
    world.later(20);
    let accepted = tick(&mut gate, &mut world, removed());
    assert_eq!(accepted.decisions, [Decision::Accepted]);
    assert_eq!((accepted.state, accepted.reason), (State::Done, None));
    world.later(20);
    let copy = tick(&mut gate, &mut world, removed());
    assert_eq!(copy.decisions, [Decision::Accepted]);
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [(State::Done, None)]);
    assert_eq!(gate.halt(), None);
}

#[test]
fn a_shard_omitted_under_an_earlier_color_holds_its_own_color_when_that_wave_runs() {
    let mut world = World::new();
    world.inputs.inventory = false;
    world.unlisted.push(shard(4));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.push(shard(4));
    let (earlier, order) = run(&mut gate, &mut world, first.admitted, 12);
    assert_eq!(order, [(1, 5), (2, 2)]);
    assert_eq!(earlier.last(), Some(&(State::Done, None)));
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&later), [(3, 3)]);
    let (reads, order) = run(&mut gate, &mut world, later.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
}

/// `extra` shards from number 100 up join host 1, the view omits them all from the second tick, and their records
/// then leave the fixture, so each removal passes the report check.
fn removed_past(extra: usize) -> (Gate, World, TickOutcome) {
    let mut world = solo();
    world.inputs.inventory = false;
    world.records.remove(&shard(5));
    let numbers = 100..100 + extra as u32;
    for number in numbers.clone() {
        world.put(shard_record(number, 1, Some(3)));
    }
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.omitted.extend(numbers.clone().map(shard));
    let (reads, _) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(reads.last(), Some(&HELD));
    for number in numbers.clone() {
        world.records.remove(&shard(number));
    }
    world.later(20);
    let commands = numbers.map(|number| removal(&gate, number)).collect();
    let removed = tick(&mut gate, &mut world, commands);
    assert!(
        (removed.decisions.iter()).all(|decision| *decision == Decision::Accepted),
        "{:?}",
        removed.decisions.first()
    );
    (gate, world, removed)
}

#[test]
fn the_gate_records_max_slots_omitted_shards_and_one_more_holds_the_release() {
    let (_, _, within) = removed_past(MAX_SLOTS);
    assert_eq!((within.state, within.reason), (State::Done, None));
    let (mut gate, mut world, past) = removed_past(MAX_SLOTS + 1);
    assert_eq!((past.state, past.reason), HELD);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    world.later(20);
    let next = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(next.decisions, [Decision::Accepted]);
    assert_eq!(next.state, State::Admitting);
}

#[test]
fn a_wave_s_install_records_a_shard_the_gate_listed_on_the_tick_before() {
    let mut world = solo();
    world.inputs.inventory = false;
    world.entry(5).volume_state = Some(VolumeState::Retired);
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.push(shard(5));
    world.later(20);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
}

#[test]
fn a_first_install_at_a_later_color_is_refused_over_an_omitted_shard_the_last_tick_listed() {
    let cases = [
        (true, Decision::Accepted),
        (false, Decision::Refused(Reason::Order)),
    ];
    for (unseen, expected) in cases {
        let mut world = solo();
        world.inputs.inventory = false;
        world.records.remove(&shard(1));
        let mut gate = gate();
        if unseen {
            world.omitted.push(shard(5));
        }
        tick(&mut gate, &mut world, Vec::new());
        world.omitted = vec![shard(5)];
        world.later(20);
        let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
        assert_eq!(later.decisions, [expected], "unseen {unseen}");
        world.later(20);
        let again = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
        assert_eq!(again.decisions, [Decision::Accepted], "unseen {unseen}");
    }
}

#[test]
fn the_install_of_another_release_id_records_a_still_omitted_shard_again() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.later(20);
    let next = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(next.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&next), [(1, 1)]);
    let (reads, order) = run(&mut gate, &mut world, next.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
}

#[test]
fn an_accepted_removal_stands_through_an_install_decided_later_in_its_tick() {
    let renewed = |release: Release| Command::Start {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: release.target,
            until_us: 2_000_000_000,
        },
        release,
    };
    let (mut gate, mut world, _) = held_by_shard_5();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.unlisted.push(shard(5));
    world.later(20);
    let commands = vec![removal(&gate, 5), renewed(release(1, NEW))];
    let both = tick(&mut gate, &mut world, commands);
    assert_eq!(both.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!((both.state, both.reason), (State::Done, None));
    let (mut gate, mut world, _) = held_by_shard_5();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.unlisted.push(shard(5));
    world.later(20);
    let commands = vec![removal(&gate, 5), start(B, release(1, NEW))];
    let next = tick(&mut gate, &mut world, commands);
    assert_eq!(next.decisions, [Decision::Accepted, Decision::Accepted]);
}

#[test]
fn a_copy_of_an_accepted_removal_leaves_a_later_omission_of_the_shard_recorded() {
    let mut world = solo();
    world.inputs.inventory = false;
    world.put(shard_record(6, 1, Some(3)));
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.entry(6).volume_state = Some(VolumeState::Retired);
    world.unlisted.extend([shard(5), shard(6)]);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.extend([shard(5), shard(6)]);
    let (reads, _) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(reads.last(), Some(&HELD));
    let old = removal(&gate, 5);
    world.later(20);
    let accepted = tick(&mut gate, &mut world, vec![old.clone()]);
    assert_eq!(accepted.decisions, [Decision::Accepted]);
    assert_eq!((accepted.state, accepted.reason), HELD);
    world.later(20);
    let copy = tick(&mut gate, &mut world, vec![old.clone()]);
    assert_eq!(copy.decisions, [Decision::Accepted]);
    world.omitted.retain(|at| *at != shard(5));
    run(&mut gate, &mut world, Vec::new(), 1);
    world.omitted.push(shard(5));
    run(&mut gate, &mut world, Vec::new(), 1);
    world.later(20);
    let late = tick(&mut gate, &mut world, vec![old]);
    assert_eq!(late.decisions, [Decision::Refused(Reason::Unknown)]);
    assert!(gate.omissions().any(|omission| omission.shard == shard(5)));
    let fresh = removal(&gate, 5);
    world.later(20);
    let approved = tick(&mut gate, &mut world, vec![fresh]);
    assert_eq!(approved.decisions, [Decision::Accepted]);
    assert!(gate.omissions().all(|omission| omission.shard != shard(5)));
}

#[test]
fn a_removal_is_refused_while_a_retired_host_s_report_lists_a_volume_of_the_shard() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.retired.push(host(4));
    let command = removal(&gate, 5);
    world.later(20);
    let retired = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(retired.decisions, [Decision::Refused(Reason::Inventory)]);
    assert_eq!((retired.state, retired.reason), HELD);
    world.unlisted.push(shard(5));
    world.later(20);
    let clear = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(clear.decisions, [Decision::Accepted]);
    assert_eq!((clear.state, clear.reason), (State::Done, None));
}

#[test]
fn a_shard_listed_again_under_an_owner_the_view_does_not_list_still_holds_its_color() {
    let mut world = World::new();
    world.inputs.inventory = false;
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.push(shard(2));
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 8);
    assert_eq!(order, [(1, 5)]);
    assert_eq!(reads.last(), Some(&HELD));
    world.retired.push(host(2));
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(listed, [HELD, HELD]);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
}

#[test]
fn a_shard_listed_again_under_a_latched_halt_is_compared_behind_the_resume() {
    let (mut gate, mut world, _) = held_by_shard_5();
    take_over(&mut world, 5, 4);
    world.inputs.store_alarm = true;
    let (halted, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(halted, [(State::Halted, Some(Reason::StoreRegression))]);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [(State::Halted, Some(Reason::StoreRegression))]);
    world.inputs.store_alarm = false;
    world.later(20);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(
        (resumed.state, resumed.reason),
        (State::Halted, Some(Reason::Takeover))
    );
    world.later(20);
    let again = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!((again.state, again.reason), (State::Done, None));
}

#[test]
fn a_shard_of_a_done_color_keeps_its_baseline_and_holds_no_color() {
    let mut world = World::new();
    world.inputs.inventory = false;
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let (earlier, _) = run(&mut gate, &mut world, first.admitted, 12);
    assert_eq!(earlier.last(), Some(&(State::Done, None)));
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    world.omitted.push(shard(2));
    run(&mut gate, &mut world, Vec::new(), 1);
    let scopes: Vec<_> = gate.omissions().map(|omission| omission.scope).collect();
    assert_eq!(scopes, [Scope::Baseline]);
    take_over(&mut world, 2, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [(State::Halted, Some(Reason::Takeover))]);
}

#[test]
fn a_restored_handoff_s_baseline_stands_while_the_view_omits_its_shard() {
    let mut world = World::new();
    world.inputs.inventory = false;
    let record = world.records[&shard(1)];
    let logged = Action {
        id: operation(7),
        host: host(1),
        shard: (shard(1), record.generation, record.attempts),
        kind: ActionKind::Transfer { target: host(3) },
        seen: Some(([1; 16], 1)),
        admitted_us: 0,
        retry: 0,
    };
    let mut gate = Gate::new(bounds());
    gate.rebuild([logged], [], 0).unwrap();
    take_over(&mut world, 1, 2);
    world.omitted.push(shard(1));
    let (omitting, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert!(
        omitting.iter().all(|read| read.0 != State::Halted),
        "{omitting:?}"
    );
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [(State::Halted, Some(Reason::Takeover))]);
}

#[test]
fn a_first_color_install_is_refused_while_a_listed_shard_s_owner_is_unread() {
    let cases = [
        (false, true, Decision::Refused(Reason::Store)),
        (true, true, Decision::Accepted),
        (false, false, Decision::Accepted),
    ];
    for (seen, unread, expected) in cases {
        let mut world = solo();
        world.inputs.inventory = false;
        world.put(shard_record(6, 1, Some(3)));
        let mut gate = gate();
        if seen {
            tick(&mut gate, &mut world, Vec::new());
        }
        if unread {
            world.unread.push(shard(6));
        }
        world.inputs.store = false;
        world.later(20);
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(first.decisions, [expected], "seen {seen} unread {unread}");
        assert_eq!(first.reason, Some(Reason::Store));
    }
}
