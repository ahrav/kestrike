//! The gate evaluates `State::Done` against the shard membership fixed at wave installation, keeps the baseline of
//! each shard its view omits.

use super::rules::handoff;
use super::*;
use crate::failover::records::VolumeState;
use crate::failover::rollout::{Kept, MAX_KEPT};
use crate::failover::standbys::MAX_SLOTS;

type Read = (State, Option<Reason>);

const HELD: Read = (State::Held, Some(Reason::Inventory));
const MOVED: Read = (State::Held, Some(Reason::Moved));
const DONE: Read = (State::Done, None);
const TAKEOVER: Read = (State::Halted, Some(Reason::Takeover));

fn read(outcome: &TickOutcome) -> Read {
    (outcome.state, outcome.reason)
}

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
        reads.push(read(&outcome));
        order.extend(admitted_pairs(&outcome));
        pending.extend(outcome.admitted.iter().copied());
    }
    (reads, order)
}

/// Shard 5 belongs to the installed wave when the view first omits it.
fn held_by_shard_5() -> (Gate, World, Vec<Read>) {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.omitted.push(shard(5));
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(order, []);
    (gate, world, reads)
}

fn removal(world: &World, at: u32) -> Command {
    Command::Removed {
        shard: shard(at),
        directory: world.directory,
    }
}

fn gone(world: &mut World, at: u32) {
    world.entry(at).volume_state = Some(VolumeState::Retired);
    world.unlisted.push(shard(at));
}

fn take_over(world: &mut World, at: u32, owner: u64) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.owner = host(owner);
    record.attempts += 1;
}

fn kept_shards(gate: &Gate) -> Vec<u32> {
    gate.kept().map(|kept| kept.shard.get()).collect()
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
    assert_eq!(listed, [TAKEOVER]);
    assert_eq!(order, []);
}

#[test]
fn a_shard_listed_again_under_its_owner_is_restarted_before_its_color_reads_done() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.omitted.clear();
    let (reads, order) = run(&mut gate, &mut world, Vec::new(), 4);
    assert_eq!(order, [(1, 5)]);
    assert_eq!(reads.first().map(|read| read.0), Some(State::Admitting));
    assert_eq!(reads.last(), Some(&DONE));
}

#[test]
fn a_later_color_is_refused_while_an_omitted_shard_holds_the_installed_color() {
    let (mut gate, mut world, _) = held_by_shard_5();
    for _ in 0..2 {
        world.later(20);
        let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
        assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
        assert_eq!(read(&later), HELD);
    }
}

#[test]
fn a_removal_is_accepted_only_on_fresh_reports_that_list_no_volume_of_the_shard() {
    let (mut gate, mut world, _) = held_by_shard_5();
    let sent = |gate: &mut Gate, world: &mut World, command: Command| {
        world.later(20);
        let outcome = tick(gate, world, vec![command]);
        (outcome.decisions[0], read(&outcome))
    };
    let removed = removal(&world, 5);
    let inventory = Decision::Refused(Reason::Inventory);
    assert_eq!(
        sent(&mut gate, &mut world, removed.clone()),
        (inventory, HELD)
    );
    world.entry(5).volume_state = Some(VolumeState::Retired);
    let standby = sent(&mut gate, &mut world, removed.clone());
    assert_eq!(standby, (inventory, HELD), "the standby's entry");
    world.unlisted.push(shard(5));
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    let stale = sent(&mut gate, &mut world, removed.clone());
    assert_eq!(stale.0, Decision::Refused(Reason::Stale));
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    let second = removal(&world, 2);
    let listed = sent(&mut gate, &mut world, second);
    assert_eq!(listed, (Decision::Refused(Reason::Unknown), HELD));
    let other = Command::Removed {
        shard: shard(5),
        directory: world.directory + 1,
    };
    let revision = sent(&mut gate, &mut world, other);
    assert_eq!(revision, (Decision::Refused(Reason::Unknown), HELD));
    assert_eq!(kept_shards(&gate), [5]);
    let accepted = sent(&mut gate, &mut world, removed.clone());
    assert_eq!(accepted, (Decision::Accepted, DONE));
    assert_eq!(kept_shards(&gate), [] as [u32; 0]);
    assert_eq!(sent(&mut gate, &mut world, removed).0, Decision::Accepted);
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [DONE]);
    assert_eq!(gate.halt(), None);
}

#[test]
fn a_removal_waits_for_the_rebuild_that_may_restore_its_record() {
    let mut world = solo();
    world.omitted.push(shard(5));
    gone(&mut world, 5);
    let mut gate = Gate::new(bounds());
    let command = removal(&world, 5);
    let early = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(early.decisions, [Decision::Refused(Reason::Rebuilding)]);
}

#[test]
fn a_shard_omitted_under_an_earlier_color_holds_its_own_color_when_that_wave_runs() {
    let mut world = World::new();
    world.unlisted.push(shard(4));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.push(shard(4));
    let (earlier, order) = run(&mut gate, &mut world, first.admitted, 12);
    assert_eq!(order, [(1, 5), (2, 2)]);
    assert_eq!(earlier.last(), Some(&DONE));
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&later), [(3, 3)]);
    let (reads, order) = run(&mut gate, &mut world, later.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
}

#[test]
fn a_wave_s_install_knows_a_shard_the_view_omitted_while_the_gate_was_idle() {
    let mut world = solo();
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.push(shard(5));
    world.entry(5).volume_state = Some(VolumeState::Retired);
    let (idle, _) = run(&mut gate, &mut world, Vec::new(), 3);
    assert_eq!(idle, [(State::Idle, Some(Reason::NoWave)); 3]);
    assert_eq!(kept_shards(&gate), [5]);
    world.later(20);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(order, []);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
}

#[test]
fn a_first_install_at_a_later_color_is_refused_over_an_omitted_shard_of_an_earlier_color() {
    let mut world = solo();
    world.records.remove(&shard(1));
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.push(shard(5));
    for _ in 0..3 {
        world.later(20);
        let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
        assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    }
    gone(&mut world, 5);
    world.later(20);
    let commands = vec![removal(&world, 5), start(B, release(1, NEW))];
    let removed = tick(&mut gate, &mut world, commands);
    assert_eq!(removed.decisions, [Decision::Accepted, Decision::Accepted]);
}

#[test]
fn the_install_of_another_release_id_keeps_an_omitted_member_and_its_baseline() {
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
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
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
    gone(&mut world, 5);
    world.later(20);
    let commands = vec![removal(&world, 5), renewed(release(1, NEW))];
    let both = tick(&mut gate, &mut world, commands);
    assert_eq!(both.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(read(&both), DONE);
    let (mut gate, mut world, _) = held_by_shard_5();
    gone(&mut world, 5);
    world.later(20);
    let commands = vec![removal(&world, 5), start(B, release(1, NEW))];
    let next = tick(&mut gate, &mut world, commands);
    assert_eq!(next.decisions, [Decision::Accepted, Decision::Accepted]);
}

#[test]
fn a_copy_of_a_removal_is_refused_at_a_later_directory_revision() {
    let mut world = solo();
    world.put(shard_record(6, 1, Some(3)));
    gone(&mut world, 5);
    gone(&mut world, 6);
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.extend([shard(5), shard(6)]);
    let (reads, _) = run(&mut gate, &mut world, first.admitted, 4);
    assert_eq!(reads.last(), Some(&HELD));
    let old = removal(&world, 5);
    world.later(20);
    let accepted = tick(&mut gate, &mut world, vec![old.clone()]);
    assert_eq!(accepted.decisions, [Decision::Accepted]);
    assert_eq!(read(&accepted), HELD);
    assert_eq!(kept_shards(&gate), [6]);
    world.omitted.retain(|at| *at != shard(5));
    world.directory += 1;
    run(&mut gate, &mut world, Vec::new(), 1);
    world.omitted.push(shard(5));
    world.directory += 1;
    run(&mut gate, &mut world, Vec::new(), 1);
    world.later(20);
    let late = tick(&mut gate, &mut world, vec![old]);
    assert_eq!(late.decisions, [Decision::Refused(Reason::Unknown)]);
    assert_eq!(kept_shards(&gate), [5, 6]);
    world.later(20);
    let command = removal(&world, 5);
    let approved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(approved.decisions, [Decision::Accepted]);
    assert_eq!(kept_shards(&gate), [6]);
}

#[test]
fn a_removal_is_refused_while_a_retired_host_s_report_lists_a_volume_of_the_shard() {
    let (mut gate, mut world, _) = held_by_shard_5();
    world.entry(5).volume_state = Some(VolumeState::Retired);
    world.retired.push(host(4));
    world.later(20);
    let command = removal(&world, 5);
    let retired = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(retired.decisions, [Decision::Refused(Reason::Inventory)]);
    assert_eq!(read(&retired), HELD);
    world.unlisted.push(shard(5));
    world.later(20);
    let clear = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(clear.decisions, [Decision::Accepted]);
    assert_eq!(read(&clear), DONE);
}

/// Color A is done and color B is installed; the gate admitted host 3's restart on the install's tick.
fn color_b_started() -> (Gate, World, Vec<Action>) {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let (earlier, _) = run(&mut gate, &mut world, first.admitted, 12);
    assert_eq!(earlier.last(), Some(&DONE));
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&later), [(3, 3)]);
    (gate, world, later.admitted)
}

#[test]
fn a_member_handed_to_a_host_of_a_done_color_holds_its_wave() {
    let (mut gate, mut world, pending) = color_b_started();
    world.later(20);
    world.complete(&pending[0]);
    let command = handoff(&world, 4, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(4, 4)]);
    let (reads, order) = run(&mut gate, &mut world, moved.admitted, 4);
    assert_eq!(order, []);
    assert_eq!(world.records[&shard(4)].owner, host(2));
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&MOVED));
}

#[test]
fn a_member_restarted_before_its_handoff_leaves_its_wave_complete() {
    let (mut gate, mut world, pending) = color_b_started();
    world.later(20);
    world.complete(&pending[0]);
    let command = handoff(&world, 3, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&moved), [(3, 3)]);
    let (reads, order) = run(&mut gate, &mut world, moved.admitted, 8);
    assert_eq!(world.records[&shard(3)].owner, host(1));
    assert_eq!(order, [(4, 4)]);
    assert_eq!(reads.last(), Some(&DONE));
}

#[test]
fn a_first_color_install_is_refused_while_a_listed_shard_s_owner_is_unknown() {
    let cases = [
        (false, true, Decision::Refused(Reason::Store)),
        (true, true, Decision::Accepted),
        (false, false, Decision::Accepted),
    ];
    for (seen, unread, expected) in cases {
        let mut world = solo();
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

#[test]
fn a_removed_canary_short_of_full_evidence_holds_its_color() {
    let mut world = solo();
    world.records.remove(&shard(5));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&basic), (State::Verifying, None));
    world.omitted.push(shard(1));
    gone(&mut world, 1);
    world.later(20);
    let omitted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&omitted), HELD);
    world.later(20);
    let command = removal(&world, 1);
    let removed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(removed.decisions, [Decision::Accepted]);
    assert_eq!(read(&removed), MOVED);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
    assert_eq!(read(&later), MOVED);
}

#[test]
fn a_successor_gate_takes_the_kept_baselines_from_the_controller() {
    let (earlier, mut world, _) = held_by_shard_5();
    let kept: Vec<Kept> = earlier.kept().collect();
    assert_eq!(kept_shards(&earlier), [5]);
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], kept.clone(), world.now_us).unwrap();
    assert_eq!(gate.kept().collect::<Vec<_>>(), kept);
    world.later(20);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    let (reads, _) = run(&mut gate, &mut world, first.admitted, 4);
    assert!(reads.iter().all(|read| read.0 != State::Done), "{reads:?}");
    assert_eq!(reads.last(), Some(&HELD));
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_successor_gate_compares_a_shard_its_predecessor_listed_again_under_a_halt() {
    let (mut earlier, mut world, _) = held_by_shard_5();
    take_over(&mut world, 5, 4);
    world.inputs.store_alarm = true;
    run(&mut earlier, &mut world, Vec::new(), 1);
    world.omitted.clear();
    let (halted, _) = run(&mut earlier, &mut world, Vec::new(), 1);
    assert_eq!(halted, [(State::Halted, Some(Reason::StoreRegression))]);
    assert_eq!(kept_shards(&earlier), [5]);
    world.inputs.store_alarm = false;
    let mut gate = Gate::new(bounds());
    gate.rebuild([], [], earlier.kept(), world.now_us).unwrap();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_rebuild_refuses_kept_baselines_past_its_bound_and_a_shard_under_two_tenures() {
    let row = |at: u32, owner: u64| {
        let record = shard_record(at, owner, None);
        Kept {
            shard: record.shard,
            owner: record.owner,
            generation: record.generation,
            attempts: record.attempts,
        }
    };
    let rows = |count: usize| (1..=count as u32).map(move |at| row(at, 1));
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([], [], rows(MAX_KEPT), 0), Ok(()));
    assert_eq!(gate.kept().count(), MAX_KEPT);
    let mut gate = Gate::new(bounds());
    let past = gate.rebuild([], [], rows(MAX_KEPT + 1), 0);
    assert_eq!(past, Err(RebuildError::Length));
    assert!(!gate.rebuilt());
    assert_eq!(gate.kept().count(), 0);
    let twice = gate.rebuild([], [], [row(7, 1), row(7, 2)], 0);
    assert_eq!(twice, Err(RebuildError::Kept(shard(7))));
    assert_eq!(gate.rebuild([], [], [row(7, 1), row(7, 1)], 0), Ok(()));
    assert_eq!(kept_shards(&gate), [7]);
    assert_eq!(gate.rebuild([], [], [row(7, 2)], 0), Ok(()));
    let held: Vec<Kept> = gate.kept().collect();
    assert_eq!(held, [row(7, 1)]);
}

#[test]
fn finishing_the_last_color_keeps_the_baseline_of_an_omitted_shard() {
    let (mut gate, mut world, pending) = color_b_started();
    world.omitted.push(shard(2));
    world.unlisted.push(shard(2));
    let (reads, _) = run(&mut gate, &mut world, pending, 8);
    assert_eq!(reads.last(), Some(&DONE));
    assert_eq!(kept_shards(&gate), [2]);
    take_over(&mut world, 2, 4);
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}

#[test]
fn a_renewed_authorization_keeps_the_wave_s_membership() {
    let (mut gate, mut world, pending) = color_b_started();
    world.later(20);
    world.complete(&pending[0]);
    let command = handoff(&world, 4, 9);
    let moved = tick(&mut gate, &mut world, vec![command]);
    let (reads, _) = run(&mut gate, &mut world, moved.admitted, 4);
    assert_eq!(reads.last(), Some(&MOVED));
    let renewal = Command::Start {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: B,
            },
            target: NEW,
            until_us: 2_000_000_000,
        },
        release: release(1, NEW),
    };
    world.later(20);
    let renewed = tick(&mut gate, &mut world, vec![renewal]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(read(&renewed), MOVED);
}

#[test]
fn a_member_listed_again_under_an_owner_the_view_does_not_list_holds_its_wave() {
    let mut world = World::new();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.omitted.push(shard(2));
    let (reads, order) = run(&mut gate, &mut world, first.admitted, 8);
    assert_eq!(order, [(1, 5)]);
    assert_eq!(reads.last(), Some(&HELD));
    world.retired.push(host(2));
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(listed, [MOVED, MOVED]);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(later.decisions, [Decision::Refused(Reason::Order)]);
}

#[test]
fn a_shard_listed_again_unread_on_an_idle_gate_keeps_its_baseline() {
    let mut world = World::new();
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.push(shard(2));
    run(&mut gate, &mut world, Vec::new(), 1);
    take_over(&mut world, 2, 4);
    world.omitted.clear();
    world.unread.push(shard(2));
    let (unread, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(unread, [(State::Idle, Some(Reason::NoWave)); 2]);
    assert_eq!(kept_shards(&gate), [2]);
    world.unread.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
    assert_eq!(kept_shards(&gate), [] as [u32; 0]);
}

/// Host 3 owns `MAX_SLOTS + 1` further shards, numbered from 6, and the wave of color A holds its canary.
fn crowded() -> (Gate, World, Vec<Shard>) {
    let extra: Vec<Shard> = (0..=MAX_SLOTS as u32).map(|at| shard(6 + at)).collect();
    let mut world = solo();
    for at in &extra {
        world.put(shard_record(at.get(), 3, Some(4)));
    }
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    (gate, world, extra)
}

#[test]
fn a_removal_on_a_refused_tick_makes_room_under_the_bound() {
    let (mut gate, mut world, extra) = crowded();
    world.omitted.clone_from(&extra);
    let (over, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert_eq!(over, [HELD, HELD]);
    assert_eq!(gate.kept().count(), 0);
    let last = extra[MAX_SLOTS].get();
    gone(&mut world, last);
    let commands = vec![removal(&world, last), Command::Resume];
    world.later(20);
    let removed = tick(&mut gate, &mut world, commands);
    let refused = Decision::Refused(Reason::Inventory);
    assert_eq!(removed.decisions, [Decision::Accepted, refused]);
    assert_eq!(read(&removed), HELD);
    let (fits, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(fits, [HELD]);
    assert_eq!(gate.kept().count(), MAX_SLOTS);
}

#[test]
fn a_shard_listed_again_frees_its_place_on_the_tick_that_omits_another() {
    let (mut gate, mut world, extra) = crowded();
    world.omitted.extend(&extra[..MAX_SLOTS]);
    let (fits, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(fits, [HELD]);
    assert_eq!(gate.kept().count(), MAX_SLOTS);
    world.omitted.remove(0);
    world.omitted.push(extra[MAX_SLOTS]);
    let (swapped, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_ne!(swapped, [HELD]);
    let kept = kept_shards(&gate);
    assert_eq!(kept.len(), MAX_SLOTS);
    assert!(!kept.contains(&extra[0].get()), "the shard listed again");
    assert!(kept.contains(&extra[MAX_SLOTS].get()), "the shard omitted");
}

#[test]
fn a_first_rebuild_s_kept_baseline_replaces_what_the_gate_s_own_ticks_read() {
    let (earlier, mut world, _) = held_by_shard_5();
    let kept: Vec<Kept> = earlier.kept().collect();
    take_over(&mut world, 5, 4);
    world.omitted.clear();
    let mut gate = Gate::new(bounds());
    run(&mut gate, &mut world, Vec::new(), 1);
    world.omitted.push(shard(5));
    run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(
        gate.kept().map(|kept| kept.owner).collect::<Vec<_>>(),
        [host(4)]
    );
    gate.rebuild([], [], kept.clone(), world.now_us).unwrap();
    assert_eq!(gate.kept().collect::<Vec<_>>(), kept);
    let mine = Kept {
        owner: host(4),
        ..kept[0]
    };
    gate.rebuild([], [], [mine], world.now_us).unwrap();
    assert_eq!(
        gate.kept().collect::<Vec<_>>(),
        kept,
        "a rebuilt gate's own baseline stands"
    );
    world.omitted.clear();
    let (listed, _) = run(&mut gate, &mut world, Vec::new(), 1);
    assert_eq!(listed, [TAKEOVER]);
}
