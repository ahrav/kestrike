//! The gate keeps the takeover baseline of a shard its view omits until a tick compares the shard's owner with it.

use super::complete::{crowd, kept_shards};
use super::gate::{admitted_pairs, solo, tick};
use super::rules::{gate_with, handoff, logged, logged_transfer, pairs};
use super::*;
use crate::failover::standbys::MAX_SLOTS;

pub(super) const TAKEOVER: (State, Option<Reason>) = (State::Halted, Some(Reason::Takeover));

pub(super) fn read(outcome: &TickOutcome) -> (State, Option<Reason>) {
    (outcome.state, outcome.reason)
}

/// `take` models a standby takeover of shard `at` by host 4.
fn take(world: &mut World, at: u32) {
    world.records.get_mut(&shard(at)).unwrap().owner = host(4);
}

/// Color B hosts own every shard, so release 1's color A wave reports `Done` on its first tick.
pub(super) fn unfinished() -> (Gate, World) {
    let mut world = solo();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (first.decisions, first.state),
        (vec![Decision::Accepted], State::Done)
    );
    (gate, world)
}

#[test]
fn a_shard_the_view_lists_again_under_another_owner_halts_as_a_takeover() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.omitted.push(shard(2));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.clear();
    let unchanged = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(unchanged.state, State::Halted);
    world.later(1);
    world.omitted.push(shard(2));
    let omitted = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(omitted.state, State::Halted);
    world.later(1);
    take(&mut world, 2);
    let unseen = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(unseen.state, State::Halted);
    world.later(1);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_ne!(resumed.state, State::Halted);
}

#[test]
fn a_transfer_of_the_gate_explains_the_owner_its_shard_is_listed_again_under() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(20);
    world.omitted.push(shard(1));
    tick(&mut gate, &mut world, Vec::new());
    world.complete(&first.admitted[0]);
    world.records.get_mut(&shard(1)).unwrap().standby = None;
    world.states.insert(shard(1), (enrolling(2), None));
    world.later(20);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), (State::Verifying, None));
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn a_rebuilt_row_s_baseline_stands_while_the_view_omits_its_shard() {
    let mut world = World::new();
    let mut first = gate();
    let command = handoff(&world, 1, 7);
    let logged = tick(&mut first, &mut world, vec![command]).admitted[0];
    world.later(20);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(2);
    record.attempts += 1;
    record.standby = None;
    let mut restarted = Gate::new(bounds());
    restarted.rebuild([logged], [], None, world.now_us).unwrap();
    world.omitted.push(shard(1));
    let omitted = tick(&mut restarted, &mut world, Vec::new());
    assert_ne!(omitted.state, State::Halted);
    world.later(1);
    world.omitted.clear();
    let listed = tick(&mut restarted, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
}

#[test]
fn a_gate_with_no_wave_and_no_action_keeps_the_baseline_of_an_omitted_shard() {
    let mut world = World::new();
    world.put(ShardRecord {
        active: volume(SIXTH),
        ..shard_record(2, 2, Some(4))
    });
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.push(shard(2));
    let idle = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&idle), (State::Idle, Some(Reason::NoWave)));
    world.later(1);
    take(&mut world, 2);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
}

#[test]
fn the_install_of_another_wave_keeps_the_baseline_of_an_omitted_shard() {
    let Command::Start {
        release: installed,
        mut authorization,
        ..
    } = start(A, release(1, NEW))
    else {
        unreachable!("start builds a Start");
    };
    authorization = authorization.ending(authorization.until_us() + 1);
    let renewal = Command::Start {
        order: mint(),
        release: installed,
        authorization,
    };
    let rows = [
        ("no command", None),
        ("a renewed authorization", Some(renewal)),
        ("the next color", Some(start(B, release(1, NEW)))),
        ("another release id", Some(start(A, release(2, NEW)))),
    ];
    for (name, command) in rows {
        let (mut gate, mut world) = unfinished();
        world.later(1);
        world.omitted.push(shard(2));
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        take(&mut world, 2);
        let sent = tick(
            &mut gate,
            &mut world,
            command
                .map(|given| anew(given.reapproved()))
                .into_iter()
                .collect(),
        );
        let accepted = |decision: &Decision| *decision == Decision::Accepted;
        assert!(sent.decisions.iter().all(accepted), "{name}: {sent:?}");
        world.later(1);
        world.omitted.clear();
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&listed), TAKEOVER, "{name}");
    }
}

#[test]
fn the_first_wave_a_gate_installs_keeps_the_baseline_of_an_omitted_shard() {
    let mut world = solo();
    let restored = logged(&world, 7, 1);
    let mut gate = Gate::new(bounds());
    gate.rebuild([restored], [], None, world.now_us).unwrap();
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.push(shard(2));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    take(&mut world, 2);
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    world.later(1);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
}

#[test]
fn the_gate_refuses_a_tick_whose_view_omits_more_than_max_slots_baselines() {
    let extra: Vec<Shard> = (0..=MAX_SLOTS as u32).map(|at| shard(6 + at)).collect();
    let refused = (State::Held, Some(Reason::Inventory));
    let rows = [
        ("the bound", MAX_SLOTS, false),
        ("one past the bound", MAX_SLOTS + 1, true),
    ];
    for (name, omitted, refuses) in rows {
        let mut world = solo();
        for at in &extra {
            world.put(shard_record(at.get(), 3, Some(4)));
        }
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        world.later(1);
        world.omitted.extend(&extra[..omitted]);
        let over = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(read(&over) == refused, refuses, "{name}: {over:?}");
        let answer = match refuses {
            true => Decision::Refused(Reason::Inventory),
            false => Decision::Accepted,
        };
        assert_eq!(over.decisions, [answer], "{name}");
        let kept = gate.kept().filter(|kept| kept.marked).count();
        assert_eq!(kept, omitted, "{name}");
        world.later(1);
        take(&mut world, extra[omitted - 1].get());
        world.omitted.clear();
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&listed), TAKEOVER, "{name}: {listed:?}");
    }
}

#[test]
fn a_shard_listed_again_under_another_halt_keeps_its_baseline_for_the_resume() {
    for standing in [true, false] {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let action = first.admitted[0];
        world.later(1);
        world.omitted.push(shard(2));
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        take(&mut world, 2);
        let mut commands = vec![resumption()];
        let other = if standing {
            world.inputs.store_alarm = true;
            let alarmed = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                read(&alarmed),
                (State::Halted, Some(Reason::StoreRegression))
            );
            world.inputs.store_alarm = false;
            world.later(1);
            Reason::StoreRegression
        } else {
            world.later(10_001);
            commands.insert(0, Command::Abandon { id: action.id });
            Reason::ProgressUnverified
        };
        world.omitted.clear();
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&listed), (State::Halted, Some(other)), "{standing}");
        world.later(1);
        let resumed = tick(&mut gate, &mut world, commands);
        assert_eq!(read(&resumed), TAKEOVER, "{standing}");
        world.later(1);
        let again = tick(&mut gate, &mut world, vec![resumption()]);
        assert_ne!(again.state, State::Halted, "{standing}");
    }
}

/// The gate remembers a one-tick owner change for shard 2 while `StoreRegression` is latched, even after shard 2
/// returns to its baseline owner.
#[test]
fn a_kept_baseline_s_shard_that_reads_another_owner_for_one_tick_under_a_halt_halts_behind_the_resume()
 {
    let standing = (State::Halted, Some(Reason::StoreRegression));
    for engaged in [true, false] {
        let mut world = solo();
        let mut gate = gate();
        let first = match engaged {
            true => start(A, release(1, NEW)),
            false => handoff(&world, 1, 7),
        };
        let admitted = tick(&mut gate, &mut world, vec![first]).admitted;
        assert_eq!(
            pairs(&admitted),
            [(1, 1)],
            "tick 1, engaged {engaged}: a start admits host 1's restart of shard 1, or a handoff its transfer"
        );
        world.later(1);
        world.omitted.push(shard(2));
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            kept_shards(&gate),
            [2],
            "tick 2, engaged {engaged}: the view omits shard 2, and host 2 is its kept baseline"
        );
        world.later(1);
        world.inputs.store_alarm = true;
        let alarmed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&alarmed),
            standing,
            "tick 3, engaged {engaged}: the store client's alarm latches"
        );
        world.inputs.store_alarm = false;
        if !engaged {
            world.later(1);
            let abandon = Command::Abandon { id: admitted[0].id };
            let ended = tick(&mut gate, &mut world, vec![abandon]);
            assert_eq!(
                (ended.decisions, gate.unreleased().count()),
                (vec![Decision::Accepted], 0),
                "tick 3b: an abandon ends the handoff, and the gate with no wave is engaged no longer"
            );
        }
        world.later(1);
        world.omitted.clear();
        take(&mut world, 2);
        let under = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&under), kept_shards(&gate)),
            (standing, vec![2]),
            "tick 4, engaged {engaged}: the view lists shard 2 under host 4, under the store halt"
        );
        world.later(1);
        world.records.get_mut(&shard(2)).unwrap().owner = host(2);
        let back = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&back),
            standing,
            "tick 5, engaged {engaged}: the view lists shard 2 under host 2 again"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&resumed), admitted_pairs(&resumed)),
            (TAKEOVER, vec![]),
            "tick 6, engaged {engaged}: the resume reads the owner that shard 2 had on tick 4"
        );
        world.later(1);
        let again = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (again.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "tick 7, engaged {engaged}: one further resume ends that halt"
        );
    }
}

#[test]
fn a_start_that_replaces_the_wave_keeps_the_kept_baseline_of_a_shard_listed_unread() {
    let Command::Start {
        release: installed,
        mut authorization,
        ..
    } = start(A, release(1, NEW))
    else {
        unreachable!("start builds a Start");
    };
    authorization = authorization.ending(authorization.until_us() + 1);
    let renewal = Command::Start {
        order: mint(),
        release: installed,
        authorization,
    };
    let Command::Start {
        release: rolled,
        authorization,
        ..
    } = start(A, release(2, OLD))
    else {
        unreachable!("start builds a Start");
    };
    let rollback = Command::Rollback {
        order: mint(),
        release: rolled,
        authorization: authorization.returning(),
    };
    let rows = [
        ("a renewed authorization", renewal),
        ("the next color", start(B, release(1, NEW))),
        ("another release id", start(A, release(2, NEW))),
        ("a rollback", rollback),
    ];
    for (name, command) in rows {
        let (mut gate, mut world) = unfinished();
        world.later(1);
        world.omitted.push(shard(2));
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        take(&mut world, 2);
        world.omitted.clear();
        world.unread.push(shard(2));
        let sent = tick(&mut gate, &mut world, vec![anew(command.reapproved())]);
        assert_eq!(sent.decisions, [Decision::Accepted], "{name}");
        assert_eq!(gate.halt(), None, "{name}");
        world.later(1);
        world.unread.clear();
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&listed), TAKEOVER, "{name}: {listed:?}");
    }
}

#[test]
fn a_handoff_the_gate_read_resumed_explains_no_takeover_of_its_shard() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&held), (State::Held, Some(Reason::Resumed)));
    world.later(1);
    world.omitted.push(shard(1));
    tick(&mut gate, &mut world, Vec::new());
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    world.later(200);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn a_target_named_owner_at_the_admitted_attempt_count_reads_as_a_takeover() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.omitted.push(shard(1));
    tick(&mut gate, &mut world, Vec::new());
    world.records.get_mut(&shard(1)).unwrap().owner = host(3);
    world.later(1);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
}

/// A resumed transfer's retry that the gate holds `Inventory` for an omitted shard keeps that shard's baseline, and
/// the tick that lists the shard again compares its owner ahead of the retry: under another owner the tick halts
/// `Takeover` and admits no retry, and the tick that takes the `Resume` admits it.
#[test]
fn a_retry_held_for_an_omitted_shard_waits_behind_the_takeover_check_of_its_listing() {
    for taken in [true, false] {
        let mut world = World::new();
        world.put(shard_record(6, 3, Some(4)));
        let mut gate = gate_with(2, 2);
        let command = handoff(&world, 2, 1);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(1);
        world.entry(2).exit = exit(action.id, resumed());
        let resumed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&resumed), (State::Held, Some(Reason::Resumed)));
        world.inputs.inventory = false;
        world.omitted.push(shard(6));
        world.later(100);
        let held = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&held), (State::Held, Some(Reason::Inventory)));
        if taken {
            take(&mut world, 6);
        }
        world.omitted.clear();
        world.later(1);
        let listed = tick(&mut gate, &mut world, Vec::new());
        let retried = if taken {
            assert_eq!((read(&listed), listed.admitted.len()), (TAKEOVER, 0));
            world.later(1);
            tick(&mut gate, &mut world, vec![resumption()])
        } else {
            listed
        };
        assert_eq!(admitted_pairs(&retried), [(2, 2)], "{taken}");
        assert_eq!(retried.admitted[0].retry, 1, "{taken}");
    }
}

type Raise = fn(&mut World, bool);

fn held(world: &mut World, on: bool) {
    held_at(world, 4, on);
}

fn held_at(world: &mut World, at: u32, on: bool) {
    let state = match on {
        true => ShardState::ReplacementHeld,
        false => ShardState::Protected,
    };
    world.states.insert(shard(at), (state, None));
}

fn refused(world: &mut World, on: bool) {
    let blocker = on.then_some(Blocker::RestartHeld);
    world
        .states
        .insert(shard(4), (ShardState::Protected, blocker));
}

fn alarmed(world: &mut World, on: bool) {
    world.inputs.store_alarm = on;
}

fn withdrawn(world: &mut World, on: bool) {
    world.hosts.get_mut(&host(4)).unwrap().digest = Some(if on { NEW } else { OLD });
    world.entry(4).withdrawal = on.then_some(Withdrawal::Conflict);
}

fn unbuilt(world: &mut World, on: bool) {
    world.hosts.get_mut(&host(4)).unwrap().digest = Some(if on { [0x33; 32] } else { OLD });
}

fn committed() -> (Gate, World, Action) {
    let mut world = World::new();
    for at in [1, 2, 5] {
        world.records.remove(&shard(at));
    }
    let mut gate = gate_with(2, 2);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(first.state, State::Done);
    world.later(1);
    let commands = vec![handoff(&world, 3, 7), handoff(&world, 4, 8)];
    let admitted = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&admitted), [(3, 3), (4, 4)]);
    let action = admitted.admitted[0];
    world.later(20);
    world.omitted.push(shard(3));
    tick(&mut gate, &mut world, Vec::new());
    world.complete(&action);
    world.records.get_mut(&shard(3)).unwrap().standby = None;
    world.states.insert(shard(3), (enrolling(2), None));
    world.later(20);
    world.omitted.clear();
    (gate, world, action)
}

#[test]
fn a_comparison_made_ahead_of_the_tick_s_halt_stands_behind_the_handoff_s_abandon() {
    let rows: [(&str, Raise, Option<Reason>); 6] = [
        ("no halt", |_, _| {}, None),
        (
            "a later shard's held replacement",
            held,
            Some(Reason::ReplacementHeld),
        ),
        (
            "a later shard's held restart",
            refused,
            Some(Reason::RestartRefused),
        ),
        (
            "the store client's alarm",
            alarmed,
            Some(Reason::StoreRegression),
        ),
        (
            "a withdrawal at the target digest",
            withdrawn,
            Some(Reason::Withdrawal),
        ),
        ("a build the release lacks", unbuilt, Some(Reason::Digest)),
    ];
    let mut halted = Vec::new();
    for (name, set, reason) in rows {
        let (mut gate, mut world, action) = committed();
        set(&mut world, true);
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), reason, "{name}: {listed:?}");
        set(&mut world, false);
        world.later(1);
        let commands = vec![Command::Abandon { id: action.id }, resumption()];
        let resumed = tick(&mut gate, &mut world, commands);
        assert_eq!(resumed.decisions, [Decision::Accepted; 2], "{name}");
        assert_eq!(gate.unreleased().count(), 1, "{name}");
        halted.extend(gate.halt().map(|halt| (name, halt)));
    }
    assert_eq!(halted, []);
}

#[test]
fn a_handoff_explains_no_takeover_behind_its_owner_s_newer_attempt_compared_ahead_of_a_halt() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    let command = handoff(&world, 3, 7);
    let admitted = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&admitted), [(3, 3)]);
    world.later(1);
    world.omitted.push(shard(3));
    tick(&mut gate, &mut world, Vec::new());
    world.records.get_mut(&shard(3)).unwrap().attempts += 1;
    world.records.get_mut(&shard(4)).unwrap().owner = host(2);
    world.later(1);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
    let record = world.records.get_mut(&shard(3)).unwrap();
    record.owner = host(1);
    record.attempts += 1;
    record.standby = None;
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(read(&resumed), TAKEOVER);
    assert_eq!(gate.unreleased().count(), 1);
}

#[test]
fn a_resume_reported_at_the_admitted_tenure_ends_the_handoff_s_explanation() {
    let (owner, standby) = (RecordedRole::Owner, RecordedRole::Standby);
    let rows = [
        (
            "an owner's resume, fresh in the omission alone",
            Some((0, owner)),
            [true, false],
            true,
        ),
        (
            "a demoted owner's resume, fresh in the omission alone",
            Some((0, standby)),
            [true, false],
            true,
        ),
        (
            "a demoted owner's resume, fresh at the listing alone",
            Some((0, standby)),
            [false, true],
            true,
        ),
        (
            "a demoted owner's resume, fresh across both",
            Some((0, standby)),
            [true, true],
            true,
        ),
        (
            "a resume at another tenure, fresh across both",
            Some((3, owner)),
            [true, true],
            false,
        ),
        ("no resume", None, [true, true], false),
    ];
    for (name, resume, [omission, listing], halted) in rows {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(1);
        world.omitted.push(shard(1));
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        if let Some((above, role)) = resume {
            let (_, generation, attempts) = action.shard;
            let epoch = ActivatedEpoch::new((attempts + above) * 2).unwrap();
            let mut entry = world.entries[&shard(1)];
            entry.role = Some(role);
            entry.exit = exit(action.id, resumed());
            entry.tenure = Some((generation, epoch));
            world.departed.push((host(1), entry));
        }
        world.hosts.get_mut(&host(1)).unwrap().fresh = omission;
        let omitted = tick(&mut gate, &mut world, Vec::new());
        let held = read(&omitted) == (State::Held, Some(Reason::Resumed));
        assert_eq!(held, halted && omission, "{name}: {omitted:?}");
        world.hosts.get_mut(&host(1)).unwrap().fresh = listing;
        world.later(200);
        world.omitted.clear();
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&listed) == TAKEOVER, halted, "{name}: {listed:?}");
        assert_eq!(gate.halt().is_some(), halted, "{name}");
        assert_eq!(listed.admitted.len(), 0, "{name}");
        assert_eq!(gate.unreleased().count(), 1, "{name}");
    }
}

#[test]
fn a_listed_shard_s_resume_is_read_at_the_admitted_tenure_alone() {
    for (above, held) in [(0, true), (3, false)] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(1);
        let (_, generation, attempts) = action.shard;
        let epoch = ActivatedEpoch::new((attempts + above) * 2).unwrap();
        let entry = world.entry(1);
        entry.exit = exit(action.id, resumed());
        entry.tenure = Some((generation, epoch));
        let read_ = tick(&mut gate, &mut world, Vec::new());
        let resumed = read(&read_) == (State::Held, Some(Reason::Resumed));
        assert_eq!(resumed, held, "{above}: {read_:?}");
    }
}

#[test]
fn a_resume_with_a_start_of_the_next_color_halts_on_the_takeover_of_a_shard_listed_again() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    world.omitted.push(shard(2));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    take(&mut world, 2);
    world.inputs.store_alarm = true;
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    let standing = (State::Halted, Some(Reason::StoreRegression));
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    world.later(1);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), standing);
    world.later(1);
    let commands = vec![resumption(), start(B, release(1, NEW))];
    let started = tick(&mut gate, &mut world, commands);
    assert_eq!(started.decisions, [Decision::Accepted; 2]);
    assert_eq!((read(&started), started.admitted.len()), (TAKEOVER, 0));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(admitted_pairs(&resumed), [(3, 3)]);
}

#[test]
fn a_shard_listed_again_on_the_tick_that_releases_the_last_action_is_compared() {
    let single = Release {
        colors: vec![A],
        ..release(1, NEW)
    };
    let halted = Decision::Refused(Reason::Halted);
    let rows = [
        ("no wave and no command", None, None, None),
        (
            "no wave and a resume",
            None,
            Some(resumption()),
            Some(Decision::Accepted),
        ),
        (
            "a finished wave and no command",
            Some(single.clone()),
            None,
            None,
        ),
        (
            "a finished wave and a start of another release id",
            Some(single),
            Some(start(A, release(2, NEW))),
            Some(halted),
        ),
    ];
    for (name, installed, sent, decision) in rows {
        let mut world = solo();
        world.records.remove(&shard(1));
        world.records.remove(&shard(5));
        let mut gate = gate();
        if let Some(release) = installed {
            let first = tick(&mut gate, &mut world, vec![start(A, release)]);
            assert_eq!(first.state, State::Done, "{name}");
            world.later(1);
        }
        let command = handoff(&world, 3, 7);
        let admitted = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(admitted_pairs(&admitted), [(3, 3)], "{name}");
        world.later(20);
        world.omitted.push(shard(2));
        tick(&mut gate, &mut world, Vec::new());
        take(&mut world, 2);
        world.complete(&admitted.admitted[0]);
        world.later(20);
        world.omitted.clear();
        let decisions: Vec<Decision> = decision.into_iter().collect();
        let listed = tick(&mut gate, &mut world, sent.map(anew).into_iter().collect());
        assert_eq!(gate.unreleased().count(), 0, "{name}");
        assert_eq!(listed.decisions, decisions, "{name}");
        assert_eq!(
            (read(&listed), listed.admitted.len()),
            (TAKEOVER, 0),
            "{name}"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(gate.halt(), None, "{name}: {resumed:?}");
    }
}

#[test]
fn a_shard_compared_clean_on_the_tick_that_releases_the_last_action_is_a_listed_shard() {
    let mut world = solo();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    let mut gate = gate();
    let command = handoff(&world, 3, 7);
    let admitted = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&admitted), [(3, 3)]);
    world.later(20);
    world.omitted.push(shard(2));
    tick(&mut gate, &mut world, Vec::new());
    world.complete(&admitted.admitted[0]);
    world.records.get_mut(&shard(3)).unwrap().standby = Some(host(3));
    world.later(20);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((gate.unreleased().count(), gate.halt()), (0, None));
    assert_eq!(read(&listed), (State::Idle, Some(Reason::NoWave)));
    world.later(1);
    take(&mut world, 2);
    let idle = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&idle), (State::Idle, Some(Reason::NoWave)));
    world.later(1);
    let command = handoff(&world, 3, 8);
    let later = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&later), [(1, 3)], "{later:?}");
    assert_eq!(gate.halt(), None);
}

#[test]
fn one_shard_s_takeover_keeps_the_baseline_of_a_shard_listed_again_behind_it() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    world.omitted.extend([shard(2), shard(3)]);
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    take(&mut world, 2);
    take(&mut world, 3);
    world.omitted.clear();
    let first = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&first), TAKEOVER);
    world.later(1);
    let second = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(read(&second), TAKEOVER);
    world.later(1);
    let third = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(gate.halt(), None, "{third:?}");
}

#[test]
fn a_clean_pass_keeps_the_baseline_of_a_shard_listed_unread() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    world.omitted.extend([shard(2), shard(3)]);
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    take(&mut world, 3);
    world.omitted.clear();
    world.unread.push(shard(3));
    let clean = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), None, "{clean:?}");
    world.later(1);
    world.inputs.store_alarm = true;
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    world.unread.clear();
    world.later(1);
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), standing);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(read(&resumed), TAKEOVER);
}

#[test]
fn a_shard_listed_again_under_a_halt_as_the_last_action_is_released_keeps_its_baseline() {
    let mut world = solo();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    let mut gate = gate();
    let command = handoff(&world, 3, 7);
    let admitted = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&admitted), [(3, 3)]);
    world.later(20);
    world.omitted.push(shard(2));
    world.inputs.store_alarm = true;
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    take(&mut world, 2);
    world.complete(&admitted.admitted[0]);
    world.later(20);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((read(&listed), gate.unreleased().count()), (standing, 0));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(read(&resumed), TAKEOVER);
}

#[test]
fn a_handoff_abandoned_on_the_tick_that_lists_its_shard_again_reads_as_no_takeover() {
    let rows: [(&str, Raise, Option<Reason>); 2] = [
        ("no halt", |_, _| {}, None),
        (
            "the store client's alarm",
            alarmed,
            Some(Reason::StoreRegression),
        ),
    ];
    for (name, set, reason) in rows {
        let (mut gate, mut world, action) = committed();
        set(&mut world, true);
        let abandon = Command::Abandon { id: action.id };
        let listed = tick(&mut gate, &mut world, vec![abandon]);
        assert_eq!(listed.decisions, [Decision::Accepted], "{name}");
        assert_eq!(gate.halt(), reason, "{name}: {listed:?}");
        set(&mut world, false);
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(gate.halt(), None, "{name}: {resumed:?}");
        assert_eq!(gate.unreleased().count(), 1, "{name}");
    }
}

#[test]
fn a_handoff_abandoned_beside_a_rollback_on_the_tick_that_lists_its_shard_again_reads_as_no_takeover()
 {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    let command = handoff(&world, 3, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    world.omitted.push(shard(3));
    tick(&mut gate, &mut world, Vec::new());
    world.complete(&action);
    world.records.get_mut(&shard(3)).unwrap().standby = None;
    world.states.insert(shard(3), (enrolling(2), None));
    world.later(20);
    world.omitted.clear();
    let Command::Start {
        release,
        authorization,
        ..
    } = start(A, release(2, OLD))
    else {
        unreachable!("start builds a Start");
    };
    let rollback = Command::Rollback {
        order: mint(),
        release,
        authorization: authorization.returning(),
    };
    let abandon = Command::Abandon { id: action.id };
    let listed = tick(&mut gate, &mut world, vec![abandon, rollback]);
    assert_eq!(listed.decisions, [Decision::Accepted; 2]);
    assert_eq!(gate.halt(), None, "{listed:?}");
}

#[test]
fn a_resume_on_the_tick_that_raises_a_takeover_leaves_it_latched() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    world.omitted.push(shard(2));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    take(&mut world, 2);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(listed.decisions, [Decision::Accepted]);
    assert_eq!(read(&listed), TAKEOVER);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(gate.halt(), None, "{resumed:?}");
}

#[test]
fn a_rebuilt_row_s_baseline_stands_behind_a_halt_the_tick_reads_ahead_of_its_shard() {
    let mut world = World::new();
    let mut first = gate();
    let command = handoff(&world, 3, 7);
    let logged = tick(&mut first, &mut world, vec![command]).admitted[0];
    world.later(20);
    let record = world.records.get_mut(&shard(3)).unwrap();
    record.owner = host(2);
    record.attempts += 1;
    record.standby = None;
    let mut restarted = Gate::new(bounds());
    restarted.rebuild([logged], [], None, world.now_us).unwrap();
    held_at(&mut world, 1, true);
    let ahead = tick(&mut restarted, &mut world, Vec::new());
    assert_eq!(read(&ahead), (State::Halted, Some(Reason::ReplacementHeld)));
    held_at(&mut world, 1, false);
    world.later(1);
    let resumed = tick(&mut restarted, &mut world, vec![resumption()]);
    assert_eq!(read(&resumed), TAKEOVER);
}

#[test]
fn a_rebuilt_row_s_baseline_stands_through_the_install_of_another_wave() {
    let mut world = solo();
    let restored = logged(&world, 7, 1);
    let mut gate = Gate::new(bounds());
    gate.rebuild([restored], [], None, world.now_us).unwrap();
    world.omitted.push(shard(1));
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    world.later(1);
    take(&mut world, 1);
    let abandon = Command::Abandon { id: restored.id };
    let replaced = tick(
        &mut gate,
        &mut world,
        vec![abandon, start(A, release(2, NEW))],
    );
    assert_eq!(replaced.decisions, [Decision::Accepted; 2]);
    world.later(1);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
}

#[test]
fn a_rollback_that_replaces_the_wave_halts_on_the_takeover_of_a_shard_listed_again() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    world.omitted.push(shard(2));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    take(&mut world, 2);
    world.inputs.store_alarm = true;
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    world.later(1);
    world.omitted.clear();
    let Command::Start {
        release,
        authorization,
        ..
    } = start(A, release(2, OLD))
    else {
        unreachable!("start builds a Start");
    };
    let rollback = Command::Rollback {
        order: mint(),
        release,
        authorization: authorization.returning(),
    };
    let rolled = tick(&mut gate, &mut world, vec![rollback]);
    assert_eq!(rolled.decisions, [Decision::Accepted]);
    assert_eq!((read(&rolled), rolled.admitted.len()), (TAKEOVER, 0));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(gate.halt(), None, "{resumed:?}");
}

fn retaken(world: &mut World, at: u32, by: u64, kind: RecoveryKind) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.owner = host(by);
    record.attempts += 1;
    record.standby = None;
    let epoch = ActivatedEpoch::new(record.attempts * 2).unwrap();
    let tenure = Some((record.generation, epoch));
    let entry = world.entry(at);
    entry.tenure = tenure;
    entry.recovery.kind = Some(kind);
}

#[test]
fn a_handoff_verified_under_a_halt_explains_no_later_takeover_by_its_target() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    let command = handoff(&world, 3, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    world.omitted.push(shard(3));
    world.inputs.store_alarm = true;
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    world.complete(&action);
    world.later(20);
    world.omitted.clear();
    let verified = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((read(&verified), gate.unreleased().count()), (standing, 0));
    world.later(1);
    retaken(&mut world, 3, 2, RecoveryKind::Takeover);
    let third = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&third), standing);
    world.later(1);
    retaken(&mut world, 3, 1, RecoveryKind::Takeover);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(read(&resumed), TAKEOVER);
}

#[test]
fn a_takeover_by_the_target_read_under_a_halt_ends_the_handoff_s_explanation() {
    for restarted in [true, false] {
        let (mut gate, mut world) = unfinished();
        world.later(1);
        let command = handoff(&world, 3, 7);
        tick(&mut gate, &mut world, vec![command]);
        world.later(1);
        world.omitted.push(shard(3));
        held_at(&mut world, 2, true);
        let standing = (State::Halted, Some(Reason::ReplacementHeld));
        let held = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&held), standing, "{restarted}");
        held_at(&mut world, 2, false);
        world.later(1);
        world.omitted.clear();
        retaken(&mut world, 3, 1, RecoveryKind::Takeover);
        let taken = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&taken), standing, "{restarted}");
        world.later(1);
        if restarted {
            retaken(&mut world, 3, 1, RecoveryKind::Restart);
        }
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(read(&resumed), TAKEOVER, "{restarted}: {resumed:?}");
        assert_eq!(gate.unreleased().count(), 1, "{restarted}");
    }
}

#[test]
fn a_handoff_verified_under_a_halt_reads_as_no_takeover_behind_the_resume() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    let command = handoff(&world, 3, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    world.omitted.push(shard(3));
    world.inputs.store_alarm = true;
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    world.complete(&action);
    world.later(20);
    world.omitted.clear();
    let verified = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((read(&verified), gate.unreleased().count()), (standing, 0));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(gate.halt(), None, "{resumed:?}");
}

#[test]
fn a_halted_tick_that_releases_the_last_action_keeps_the_baseline_of_an_omitted_shard() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 3, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    world.omitted.push(shard(2));
    world.inputs.store_alarm = true;
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    world.complete(&action);
    world.later(20);
    let verified = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((read(&verified), gate.unreleased().count()), (standing, 0));
    world.later(1);
    take(&mut world, 2);
    world.omitted.clear();
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(read(&resumed), TAKEOVER);
}

#[test]
fn an_action_s_takeover_halt_keeps_the_baseline_of_a_shard_listed_again() {
    let (mut gate, mut world) = unfinished();
    world.later(1);
    let command = handoff(&world, 3, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(20);
    world.complete(&action);
    world.records.get_mut(&shard(3)).unwrap().standby = None;
    world.states.insert(shard(3), (enrolling(2), None));
    world.omitted.push(shard(2));
    let committed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), None, "{committed:?}");
    world.later(1);
    take(&mut world, 2);
    retaken(&mut world, 3, 1, RecoveryKind::Takeover);
    world.omitted.clear();
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
    world.later(1);
    let commands = vec![Command::Abandon { id: action.id }, resumption()];
    let resumed = tick(&mut gate, &mut world, commands);
    assert_eq!(resumed.decisions, [Decision::Accepted; 2]);
    assert_eq!(read(&resumed), TAKEOVER);
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(gate.halt(), None, "{again:?}");
}

#[test]
fn a_handoff_the_phase_never_sent_explains_no_takeover_by_its_target() {
    for sent in [false, true] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let admitted = gate.tick(&world.observation(), vec![command]);
        assert_eq!(admitted_pairs(&admitted), [(1, 1)], "{sent}");
        world.later(1);
        if sent {
            tick(&mut gate, &mut world, Vec::new());
            world.later(1);
        }
        world.omitted.push(shard(1));
        tick(&mut gate, &mut world, Vec::new());
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.later(1);
        world.omitted.clear();
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&listed) == TAKEOVER, !sent, "{sent}: {listed:?}");
        assert_eq!(gate.unreleased().count(), 1, "{sent}");
    }
}

#[test]
fn a_handoff_whose_transfer_write_the_store_refused_explains_no_takeover_by_its_target() {
    use crate::failover::report::Restart;
    for refused in [true, false] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(1);
        if refused {
            let status = ExitStatus::Restarting(Restart::TransferRefused);
            world.entry(1).exit = exit(action.id, status);
        }
        let read_ = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "{refused}: {read_:?}");
        world.later(1);
        world.omitted.push(shard(1));
        tick(&mut gate, &mut world, Vec::new());
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.later(1);
        world.omitted.clear();
        let listed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&listed) == TAKEOVER, refused, "{refused}: {listed:?}");
        assert_eq!(gate.unreleased().count(), 1, "{refused}");
    }
}

#[test]
fn a_refused_handoff_s_target_named_owner_of_a_listed_shard_halts_as_a_takeover() {
    use crate::failover::report::Restart;
    for standing in [false, true] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(1);
        let status = ExitStatus::Restarting(Restart::TransferRefused);
        world.entry(1).exit = exit(action.id, status);
        let refused = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "{standing}: {refused:?}");
        world.later(1);
        if standing {
            world.inputs.store_alarm = true;
            let alarmed = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(gate.halt(), Some(Reason::StoreRegression), "{alarmed:?}");
            world.inputs.store_alarm = false;
            world.later(1);
        }
        world.hosts.get_mut(&host(1)).unwrap().fresh = false;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 2;
        record.standby = None;
        let named = tick(&mut gate, &mut world, Vec::new());
        if !standing {
            assert_eq!(read(&named), TAKEOVER);
            continue;
        }
        assert_eq!(gate.halt(), Some(Reason::StoreRegression), "{named:?}");
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&resumed), resumed.decisions),
            (TAKEOVER, vec![Decision::Accepted]),
            "the owner change that fell under the standing halt halts behind the resume that ends it"
        );
        world.later(1);
        let again = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (again.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "one further resume ends that halt"
        );
    }
}

/// The wave's canary stands unreleased when the store alarm latches a halt, and the alarm clears. `changed`
/// shards, each listed on every tick, then read under host 4 with no transfer of the gate. `Where` names the
/// gate that reads them: the gate itself, the gate of a reopen in its rebuild wait, or that gate behind its
/// rebuild. The gate, its world, and the canary.
#[derive(Debug, Clone, Copy)]
enum Where {
    Live,
    Waiting,
    Rebuilt,
}

fn changed_under_a_store_halt(to: Where, changed: &[u32]) -> (Gate, World, Action) {
    let mut world = solo();
    for &at in changed.iter().filter(|&&at| at >= 100) {
        world.put(shard_record(at, 2, Some(3)));
    }
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![first_rollback()]).admitted[0];
    world.later(1);
    world.inputs.store_alarm = true;
    let alarmed = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        replaced.halt(),
        Some(Reason::StoreRegression),
        "{alarmed:?}"
    );
    world.inputs.store_alarm = false;
    world.later(1);
    let reopened = |replaced: &Gate, world: &World| {
        let mut kept = Gate::succeeding(bounds(), replaced);
        let log = unreleased_rows(replaced);
        assert_eq!(kept.rebuild(log, [], None, world.now_us), Ok(()));
        kept
    };
    let mut gate = match to {
        Where::Waiting => Gate::succeeding(bounds(), &replaced),
        Where::Rebuilt => reopened(&replaced, &world),
        Where::Live => replaced,
    };
    for &at in changed {
        take(&mut world, at);
    }
    let under = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), Some(Reason::StoreRegression), "{under:?}");
    world.later(1);
    if let Where::Waiting = to {
        let log = [canary];
        assert_eq!(gate.rebuild(log, [], None, world.now_us), Ok(()));
    }
    (gate, world, canary)
}

/// An owner change that falls under a latched halt of another reason reaches the operator as one `Takeover`
/// halt behind the `Resume` that ends that halt, and one further `Resume` ends it: for one shard and for twenty
/// shards of one host, on a gate that is never reopened, on the gate of a reopen in its rebuild wait and on that
/// gate behind its rebuild. The last row changes the owner of the logged canary's own shard in the rebuild
/// wait. A gate that records each listed owner under a halt and compares none latches nothing behind the
/// `Resume`, and one that keeps each changed shard asks a `Resume` for each.
#[test]
fn an_owner_change_under_a_latched_halt_halts_once_as_a_takeover_behind_the_resume() {
    let host_two: Vec<u32> = (100..120).collect();
    let rows: [(&str, Where, &[u32]); 6] = [
        ("a gate that is never reopened", Where::Live, &[2]),
        ("the rebuild wait of a reopen", Where::Waiting, &[2]),
        ("behind the rebuild of a reopen", Where::Rebuilt, &[2]),
        ("twenty shards of host 2", Where::Live, &host_two),
        (
            "twenty shards of host 2, behind a reopen",
            Where::Rebuilt,
            &host_two,
        ),
        (
            "the canary's own shard in the rebuild wait",
            Where::Waiting,
            &[1],
        ),
    ];
    for (name, to, changed) in rows {
        let (mut gate, mut world, canary) = changed_under_a_store_halt(to, changed);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&resumed), resumed.decisions, resumed.admitted.len()),
            (TAKEOVER, vec![Decision::Accepted], 0),
            "{name}: the resume that ends the store halt reads the owner change"
        );
        world.later(1);
        let ended = vec![Command::Abandon { id: canary.id }, resumption()];
        let again = tick(&mut gate, &mut world, ended);
        world.later(1);
        let after = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (again.decisions, gate.halt(), after.state == State::Halted),
            (vec![Decision::Accepted; 2], None, false),
            "{name}: one further resume ends the halt, and no later tick latches it again"
        );
    }
}

/// Three owner changes under a latched halt that the gate notes nothing for. A handoff that the phase sent
/// explains its target's ownership at the next attempt. A standing `Takeover` halt already states that owners
/// changed, so a second change under it adds no halt behind its `Resume`. A renewed `Rollback` that installs
/// over the store halt is a new decision over the zone as it stands, and no `Takeover` latches behind it.
#[test]
fn an_explained_change_a_change_under_a_takeover_and_an_install_leave_no_takeover_behind() {
    let mut world = World::new();
    let mut sending = gate();
    let command = handoff(&world, 1, 7);
    let admitted = sending.tick(&world.observation(), vec![command]);
    assert_eq!(admitted_pairs(&admitted), [(1, 1)]);
    world.later(1);
    tick(&mut sending, &mut world, Vec::new());
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut sending, &mut world, Vec::new());
    assert_eq!(sending.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    world.later(1);
    tick(&mut sending, &mut world, Vec::new());
    world.later(1);
    let resumed = tick(&mut sending, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, sending.halt()),
        (vec![Decision::Accepted], None),
        "the sent handoff explains the owner change under the halt"
    );

    let mut world = solo();
    let mut halted_gate = gate();
    let first = tick(&mut halted_gate, &mut world, vec![first_rollback()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    take(&mut world, 2);
    let halted = tick(&mut halted_gate, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    world.later(1);
    take(&mut world, 3);
    tick(&mut halted_gate, &mut world, Vec::new());
    world.later(1);
    let resumed = tick(&mut halted_gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, halted_gate.halt()),
        (vec![Decision::Accepted], None),
        "one resume ends the takeover halt and the change that fell under it"
    );

    let (mut gate, mut world, _) = changed_under_a_store_halt(Where::Live, &[2]);
    let renewed = Command::Rollback {
        order: mint(),
        authorization: approval(
            &release(1, NEW),
            Wave {
                zone: ZONE,
                color: A,
            },
            u64::MAX,
        )
        .returning(),
        release: release(1, NEW),
    };
    let installed = tick(&mut gate, &mut world, vec![renewed]);
    world.later(1);
    let after = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (
            installed.decisions,
            gate.halt(),
            after.state == State::Halted
        ),
        (vec![Decision::Accepted], None, false),
        "the install ends the store halt and what was noted under it"
    );
}

/// Three orders of an owner change under a store halt, each with one `Takeover` halt and no second one. Shard 3
/// changes owner on the tick that takes the `Resume`, beside shard 2's change under the halt: that tick's own
/// comparison latches `Takeover`, and the note ends with it. The store alarm stands again on the tick that takes
/// the `Resume`: the store halt latches a second time, and the `Takeover` follows behind the `Resume` that ends
/// it. Beside the wave, a handoff is abandoned under the halt and its late copy then moves the shard to its
/// target: the abandoned handoff explains nothing, and the `Resume` reads `Takeover`.
#[test]
fn a_noted_owner_change_latches_one_takeover_whatever_else_the_resume_s_tick_reads() {
    let cleared = |gate: &mut Gate, world: &mut World, ended: Vec<Command>| {
        world.later(1);
        let count = ended.len();
        let again = tick(gate, world, ended);
        world.later(1);
        let after = tick(gate, world, Vec::new());
        assert_eq!(
            (again.decisions, gate.halt(), after.state == State::Halted),
            (vec![Decision::Accepted; count], None, false)
        );
    };

    let (mut noted, mut world, canary) = changed_under_a_store_halt(Where::Live, &[2]);
    take(&mut world, 3);
    let resumed = tick(&mut noted, &mut world, vec![resumption()]);
    assert_eq!((read(&resumed), resumed.admitted.len()), (TAKEOVER, 0));
    let ended = vec![Command::Abandon { id: canary.id }, resumption()];
    cleared(&mut noted, &mut world, ended);

    let (mut noted, mut world, canary) = changed_under_a_store_halt(Where::Live, &[2]);
    world.inputs.store_alarm = true;
    let alarmed = tick(&mut noted, &mut world, vec![resumption()]);
    assert_eq!(
        (alarmed.decisions, noted.halt()),
        (vec![Decision::Accepted], Some(Reason::StoreRegression)),
        "the store halt latches again ahead of the noted change"
    );
    world.inputs.store_alarm = false;
    world.later(1);
    let resumed = tick(&mut noted, &mut world, vec![resumption()]);
    assert_eq!((read(&resumed), resumed.admitted.len()), (TAKEOVER, 0));
    let ended = vec![Command::Abandon { id: canary.id }, resumption()];
    cleared(&mut noted, &mut world, ended);

    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut sending = gate_with(2, 2);
    let canary = tick(&mut sending, &mut world, vec![first_rollback()]).admitted[0];
    world.later(1);
    let command = handoff(&world, 2, 7);
    let decided = sending.tick(&world.observation(), vec![command]);
    assert_eq!(decided.admitted.len(), 1, "{decided:?}");
    let moved = decided.admitted[0];
    assert_eq!((moved.host, moved.shard.0), (host(2), shard(2)));
    world.later(1);
    tick(&mut sending, &mut world, Vec::new());
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut sending, &mut world, Vec::new());
    assert_eq!(sending.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    world.later(1);
    let abandon = Command::Abandon { id: moved.id };
    let abandoned = tick(&mut sending, &mut world, vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    let record = world.records.get_mut(&shard(2)).unwrap();
    record.owner = host(4);
    record.attempts += 1;
    record.standby = None;
    world.later(1);
    tick(&mut sending, &mut world, Vec::new());
    world.later(1);
    let resumed = tick(&mut sending, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&resumed), resumed.decisions),
        (TAKEOVER, vec![Decision::Accepted])
    );
    let ended = vec![Command::Abandon { id: canary.id }, resumption()];
    cleared(&mut sending, &mut world, ended);
}

/// The canary's progress bound latches the halt on the tick that first reads shard 2 under host 4, so that
/// tick's latch compares no owner. The gate notes the change on that tick too: behind the canary's `Abandon` and
/// a `Resume` it reads `Takeover`.
#[test]
fn an_owner_change_on_the_tick_that_latches_another_halt_halts_behind_the_resume() {
    let mut world = solo();
    let mut gate = gate();
    let canary = tick(&mut gate, &mut world, vec![first_rollback()]).admitted[0];
    world.later(10_001);
    take(&mut world, 2);
    let late = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&late),
        (State::Halted, Some(Reason::ProgressUnverified))
    );
    world.later(1);
    let ended = vec![Command::Abandon { id: canary.id }, resumption()];
    let resumed = tick(&mut gate, &mut world, ended);
    assert_eq!(
        (read(&resumed), resumed.decisions),
        (TAKEOVER, vec![Decision::Accepted; 2])
    );
}

#[test]
fn a_copy_of_the_replaced_gate_s_rollback_leaves_the_carried_halt_on_the_gate_of_a_reopen() {
    let rollback = |id: u64| Command::Rollback {
        order: mint(),
        authorization: approval(
            &release(id, NEW),
            Wave {
                zone: ZONE,
                color: A,
            },
            u64::MAX,
        )
        .returning(),
        release: release(id, NEW),
    };
    let installed = rollback(1);
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![installed.clone()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    take(&mut world, 2);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![installed.clone()]);
    assert_eq!(
        (read(&again), again.decisions),
        (TAKEOVER, vec![Decision::Accepted]),
        "the gate that latched the halt keeps it under a copy of its installed rollback"
    );
    let mut reopened = Gate::succeeding(bounds(), &gate);
    reopened.rebuild([], [], None, 0).unwrap();
    world.later(1);
    let copy = tick(&mut reopened, &mut world, vec![installed.clone()]);
    assert_eq!(
        (read(&copy), copy.decisions),
        (TAKEOVER, vec![Decision::Accepted]),
        "the reopened gate keeps the carried halt under the same copy"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    world.later(1);
    let resumed = tick(&mut reopened, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(reopened.halt(), None);
    assert_ne!(resumed.state, State::Halted);
}

#[test]
fn a_rollback_that_is_no_copy_of_the_replaced_gate_s_installs_on_the_gate_of_a_reopen_and_ends_the_carried_halt()
 {
    let rollback = |id: u64, until_us: u64| Command::Rollback {
        order: mint(),
        authorization: approval(
            &release(id, NEW),
            Wave {
                zone: ZONE,
                color: A,
            },
            until_us,
        )
        .returning(),
        release: release(id, NEW),
    };
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![rollback(1, u64::MAX - 1)]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    take(&mut world, 2);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    let rows = [
        ("a renewed authorization", 1, u64::MAX, vec![]),
        ("another release id", 2, u64::MAX, vec![(1, 1)]),
    ];
    for (name, id, until_us, admitted) in rows {
        let mut world = world.clone();
        let mut reopened = Gate::succeeding(bounds(), &gate);
        reopened.rebuild([], [], None, 0).unwrap();
        world.later(1);
        let carried = tick(&mut reopened, &mut world, Vec::new());
        assert_eq!(read(&carried), TAKEOVER, "{name}");
        world.later(1);
        let canary = first.admitted[0];
        resumed_in_place(&mut world, &canary, cancel_identity(canary.id));
        let installed = tick(&mut reopened, &mut world, vec![rollback(id, until_us)]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{name}");
        assert_eq!(reopened.halt(), None, "{name}: {installed:?}");
        let releases: Vec<Option<u64>> = (installed.admitted.iter())
            .map(|action| action.release())
            .collect();
        assert_eq!(
            (admitted_pairs(&installed), releases),
            (admitted.clone(), vec![Some(id); admitted.len()]),
            "{name}: the empty log abandoned release 1's canary, so release 1 admits no restart behind it and \
             release 2 admits its first"
        );
    }
}

#[test]
fn a_rollback_of_an_earlier_color_of_the_replaced_gate_s_release_leaves_the_carried_halt_on_the_gate_of_a_reopen()
 {
    let rollback = |color: Color| Command::Rollback {
        order: mint(),
        authorization: approval(&release(1, NEW), Wave { zone: ZONE, color }, u64::MAX).returning(),
        release: release(1, NEW),
    };
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let (mut gate, mut world) = unfinished();
    world.later(1);
    let second = tick(&mut gate, &mut world, vec![rollback(B)]);
    assert_eq!(second.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing);
    world.inputs.store_alarm = false;
    let mut reopened = Gate::succeeding(bounds(), &gate);
    reopened.rebuild([], [], None, 0).unwrap();
    world.later(1);
    let earlier = tick(&mut reopened, &mut world, vec![rollback(A)]);
    assert_eq!(
        (read(&earlier), earlier.decisions, earlier.admitted.len()),
        (standing, vec![Decision::Accepted], 0),
        "the reopened gate keeps the carried halt under the first color of the release it carries"
    );
    assert_eq!(reopened.halt(), Some(Reason::StoreRegression));
    world.later(1);
    let resumed = tick(&mut reopened, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(reopened.halt(), None, "{resumed:?}");
}

#[test]
fn a_rollback_of_an_earlier_color_that_read_accepted_installs_nothing_behind_the_install_of_another_release()
 {
    let rollback = |id: u64, color: Color, until_us: u64| Command::Rollback {
        order: mint(),
        authorization: approval(&release(id, NEW), Wave { zone: ZONE, color }, until_us)
            .returning(),
        release: release(id, NEW),
    };
    let standing = (State::Halted, Some(Reason::StoreRegression));
    for refused in [false, true] {
        let (mut gate, mut world) = unfinished();
        world.inputs.operator = true;
        let extra = crowd(&mut world);
        world.later(1);
        let second = tick(&mut gate, &mut world, vec![rollback(1, B, 2_000_000_000)]);
        assert_eq!(second.decisions, [Decision::Accepted], "refused {refused}");
        world.later(1);
        if refused {
            world.omitted.extend(&extra);
        }
        let started = Command::Start {
            order: mint(),
            authorization: approval(
                &release(1, NEW),
                Wave {
                    zone: ZONE,
                    color: A,
                },
                3_500_000_000,
            ),
            release: release(1, NEW),
        };
        let earlier = rollback(1, A, 3_000_000_000);
        let acknowledged = tick(&mut gate, &mut world, vec![started, earlier.clone()]);
        assert_eq!(
            acknowledged.decisions,
            [Decision::Accepted; 2],
            "refused {refused}"
        );
        let bound = read(&acknowledged) == (State::Held, Some(Reason::Inventory));
        assert_eq!(
            bound, refused,
            "the tick refused at the bound of the kept baselines"
        );
        world.omitted.clear();
        world.later(1);
        let other = tick(&mut gate, &mut world, vec![rollback(2, A, 4_000_000_000)]);
        assert_eq!(other.decisions, [Decision::Accepted], "refused {refused}");
        world.later(1);
        world.inputs.store_alarm = true;
        let alarmed = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&alarmed), standing, "refused {refused}");
        world.inputs.store_alarm = false;
        let handed = super::handover::successor(&gate, &world);
        for (name, mut gate) in [("the gate", gate), ("its successor", handed)] {
            let mut world = world.clone();
            world.later(1);
            let replayed = tick(&mut gate, &mut world, vec![earlier.clone()]);
            let installed = gate.installed().map(|(release, _)| release.id);
            assert_eq!(
                (replayed.decisions, gate.halt(), installed),
                (
                    vec![Decision::Refused(Reason::Overtaken)],
                    Some(Reason::StoreRegression),
                    Some(2)
                ),
                "{name}, refused {refused}"
            );
            world.later(1);
            let above = tick(&mut gate, &mut world, vec![rollback(1, A, 3_000_000_000)]);
            let installed = gate.installed().map(|(release, _)| release.id);
            assert_eq!(
                (above.decisions, gate.halt(), installed),
                (vec![Decision::Accepted], None, Some(1)),
                "{name}, refused {refused}: the same rollback under a new order installs"
            );
        }
    }
}

pub(super) fn rollback_of(release: Release) -> Command {
    Command::Rollback {
        order: mint(),
        authorization: approval(
            &release,
            Wave {
                zone: ZONE,
                color: A,
            },
            u64::MAX - 1,
        )
        .returning(),
        release,
    }
}

/// The reopen cases send a rollback of release 1's color A.
fn first_rollback() -> Command {
    at(EARLY, rollback_of(release(1, NEW)))
}

/// Every view the reopened gate ticks on lists shard 2 under its first owner, and the replaced gate as it stood
/// ahead of the takeover reads no halt on the first of them. The halt behind the copy is the carried one.
#[test]
fn a_copy_of_the_replaced_gate_s_rollback_leaves_the_carried_halt_on_views_that_show_no_takeover() {
    let mut world = solo();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![first_rollback()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    let mut untaken = replaced.clone();
    world.later(1);
    take(&mut world, 2);
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    world.records.get_mut(&shard(2)).unwrap().owner = host(2);
    world.later(1);
    let clean = tick(&mut untaken, &mut world.clone(), vec![first_rollback()]);
    assert_eq!(clean.decisions, [Decision::Accepted]);
    assert_eq!(
        (clean.state == State::Halted, untaken.halt()),
        (false, None),
        "the view shows no takeover to the gate that holds the first owner: {clean:?}"
    );
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    reopened.rebuild([], [], None, 0).unwrap();
    let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
    assert_eq!(
        (read(&copy), copy.decisions, copy.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the reopened gate keeps the carried halt under the copy and installs nothing"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    world.later(1);
    let behind = tick(&mut reopened, &mut world, Vec::new());
    assert_eq!((read(&behind), behind.admitted.len()), (TAKEOVER, 0));
}

fn unreleased_ids(gate: &Gate) -> Vec<ExitOperation> {
    gate.unreleased().map(|action| action.id).collect()
}

pub(super) fn unreleased_rows(gate: &Gate) -> Vec<Action> {
    gate.logged()
}

#[test]
fn a_log_replayed_behind_the_install_of_another_release_id_restores_its_verified_row_unreleased() {
    let mut world = solo();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    let row = logged(&world, 7, 3);
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([row], [], None, world.now_us), Ok(()));
    assert_eq!(unreleased_ids(&gate), [row.id]);
    world.later(20);
    world.complete(&row);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(unreleased_ids(&gate), [], "the tick verifies the row");
    let repeated = gate.rebuild([row], [], None, world.now_us);
    assert_eq!(
        (repeated, unreleased_ids(&gate), gate.rebuilt()),
        (Ok(()), Vec::new(), true),
        "the gate accounts the row, so the same log repeats it and it stays verified"
    );
    world.later(1);
    let started = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(
        (started.decisions, started.admitted.len()),
        (vec![Decision::Accepted], 0)
    );
    assert_eq!(unreleased_ids(&gate), []);
    let replayed = gate.rebuild([row], [], None, world.now_us);
    assert_eq!(
        (replayed, unreleased_ids(&gate), gate.rebuilt()),
        (Ok(()), vec![row.id], true),
        "the install of release 2 dropped the row, so the same log restores it unreleased"
    );
    world.later(20);
    let behind = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(unreleased_ids(&gate), [], "{behind:?}");
}

#[test]
fn a_restart_of_another_release_that_a_rebuild_restores_counts_in_the_installed_wave_s_host_cap() {
    for cap in [1, 2] {
        let mut world = World::new();
        world.records.remove(&shard(5));
        world.put(shard_record(2, 2, Some(3)));
        world.put(shard_record(4, 4, Some(3)));
        let mut gate = gate_with(cap, cap);
        let canary = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]).admitted;
        assert_eq!(
            pairs(&canary),
            [(1, 1)],
            "tick 1, cap {cap}: the state is release 2's wave of color A, with its canary admitted"
        );
        world.later(20);
        world.complete(&canary[0]);
        let other = logged(&world, 7, 4);
        let restored = gate.rebuild([other], [], None, world.now_us);
        assert_eq!(
            (restored, unreleased_ids(&gate)),
            (Ok(()), vec![canary[0].id, other.id]),
            "cap {cap}: the command is a rebuild whose log holds release 1's restart of shard 4 on host 4"
        );
        let beside = tick(&mut gate, &mut world, Vec::new());
        let (admitted, flying): (&[(u64, u32)], &[u64]) = match cap {
            1 => (&[], &[4]),
            _ => (&[(2, 2)], &[2, 4]),
        };
        let flight = gate.flight(&world.observation());
        assert_eq!(
            (admitted_pairs(&beside), flight.hosts),
            (
                admitted.to_vec(),
                flying.iter().map(|&at| host(at)).collect()
            ),
            "tick 2, cap {cap}: the canary verifies, and the wave admits host 2 only where the cap has room \
             beside host 4: {beside:?}"
        );
        assert_eq!(
            gate.deliverable(other.id, &world.observation()),
            Err(Reason::Authorization),
            "cap {cap}: the gate sends no request for a restart of another release than the installed one"
        );
        world.later(20);
        world.complete(&other);
        for action in &beside.admitted {
            world.complete(action);
        }
        let released = tick(&mut gate, &mut world, Vec::new());
        let next: &[(u64, u32)] = if cap == 1 { &[(2, 2)] } else { &[] };
        assert_eq!(
            (admitted_pairs(&released), gate.halt()),
            (next.to_vec(), None),
            "tick 3, cap {cap}: release 1's restart verifies on its evidence and frees host 4's place"
        );
    }
}

#[test]
fn a_log_replayed_behind_an_install_that_restarts_its_verified_row_s_shard_is_refused() {
    let mut world = solo();
    let row = logged(&world, 7, 1);
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([row], [], None, world.now_us), Ok(()));
    world.later(20);
    world.complete(&row);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(unreleased_ids(&gate), [], "the tick verifies the row");
    let repeated = gate.rebuild([row], [], None, world.now_us);
    assert_eq!((repeated, gate.rebuilt()), (Ok(()), true));
    world.later(1);
    let started = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&started), [(1, 1)]);
    let restart = started.admitted[0].id;
    let replayed = gate.rebuild([row], [], None, world.now_us);
    assert_eq!(
        (replayed, unreleased_ids(&gate), gate.rebuilt()),
        (
            Err(RebuildError::Predecessor(shard(1))),
            vec![restart],
            false
        ),
        "the dropped row reads as a new row of shard 1 at another tenure than release 2's restart"
    );
}

/// `Resume` clears the reopened gate's `StoreRegression` halt, and the kept wave admits its release's next
/// restart behind its canary's full evidence. A copy of the wave's `Rollback` behind the `Resume` returns
/// `Refused(Overtaken)`, admits nothing and leaves a `Takeover` halt that latched meanwhile.
#[test]
fn a_resume_restarts_the_kept_wave_and_a_copy_of_its_rollback_installs_nothing_behind_it() {
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let rows = [
        ("no halt behind the resume", false),
        ("a takeover latched behind the resume", true),
    ];
    for (name, halted_again) in rows {
        let mut world = solo();
        let mut replaced = gate();
        let first = tick(&mut replaced, &mut world, vec![first_rollback()]);
        assert_eq!(first.decisions, [Decision::Accepted], "{name}");
        let canary = first.admitted[0];
        world.later(1);
        world.inputs.store_alarm = true;
        let alarmed = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&alarmed), standing, "{name}");
        world.inputs.store_alarm = false;
        let mut reopened = Gate::succeeding(bounds(), &replaced);
        reopened.rebuild([canary], [], None, 0).unwrap();
        assert_eq!(
            unreleased_rows(&reopened),
            [canary],
            "{name}: the rebuild keeps the unreleased restart that its log holds"
        );
        world.later(1);
        let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
        assert_eq!(
            (read(&copy), copy.decisions, copy.admitted.len()),
            (standing, vec![Decision::Accepted], 0),
            "{name}: the copy installs nothing and leaves the kept halt"
        );
        world.later(20);
        world.complete(&canary);
        let resumed = tick(&mut reopened, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&resumed), admitted_pairs(&resumed), resumed.decisions),
            (
                (State::Admitting, None),
                vec![(1, 5)],
                vec![Decision::Accepted]
            ),
            "{name}: the resume ends the kept halt and the kept wave admits its release's next restart"
        );
        assert_eq!(reopened.halt(), None, "{name}");
        if halted_again {
            world.later(1);
            world.omitted.push(shard(2));
            tick(&mut reopened, &mut world, Vec::new());
            world.later(1);
            take(&mut world, 2);
            world.omitted.clear();
            let listed = tick(&mut reopened, &mut world, Vec::new());
            assert_eq!(read(&listed), TAKEOVER, "{name}");
        }
        world.later(1);
        let again = tick(&mut reopened, &mut world, vec![first_rollback()]);
        assert_eq!(
            (again.decisions, again.admitted.len(), reopened.halt()),
            (
                vec![Decision::Refused(Reason::Overtaken)],
                0,
                halted_again.then_some(Reason::Takeover)
            ),
            "{name}: the copy of the kept wave's rollback installs nothing behind the resume"
        );
    }
}

/// The gate retains the shard 2 takeover halt after accepting [`first_rollback`]. The world clock is one tick past
/// the halt.
fn halted_on_the_first_rollback() -> (Gate, World) {
    let mut world = solo();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![first_rollback()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    take(&mut world, 2);
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    world.later(1);
    (replaced, world)
}

#[test]
fn a_rollback_of_the_kept_release_id_under_another_descriptor_is_refused_on_the_gate_of_a_reopen() {
    let (replaced, world) = halted_on_the_first_rollback();
    let repoliced = Release {
        policy: 2,
        ..release(1, NEW)
    };
    let rows = [
        ("another target", release(1, OLD), false),
        ("another policy toward the same target", repoliced, true),
    ];
    for (name, rebound, halted_again) in rows {
        let mut world = world.clone();
        let mut reopened = Gate::succeeding(bounds(), &replaced);
        let log = unreleased_rows(&replaced);
        reopened.rebuild(log, [], None, 0).unwrap();
        assert_eq!(
            (reopened.unreleased().count(), reopened.members()),
            (1, replaced.members()),
            "{name}: the rebuild keeps the unreleased restart that its log holds and the wave's members"
        );
        let refused = tick(
            &mut reopened,
            &mut world,
            vec![rollback_of(rebound.clone())],
        );
        assert_eq!(
            (read(&refused), refused.decisions, refused.admitted.len()),
            (TAKEOVER, vec![Decision::Refused(Reason::Authorization)], 0),
            "{name}: the carried release's id stays bound to its descriptor"
        );
        assert_eq!(reopened.halt(), Some(Reason::Takeover), "{name}");
        world.later(1);
        let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
        assert_eq!(
            (read(&copy), copy.decisions, copy.admitted.len()),
            (TAKEOVER, vec![Decision::Refused(Reason::Overtaken)], 0),
            "{name}: the copy of the carried pair installs nothing behind the refusal"
        );
        world.later(1);
        let resumed = tick(&mut reopened, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, reopened.halt()),
            (vec![Decision::Accepted], None),
            "{name}"
        );
        if halted_again {
            world.later(1);
            world.omitted.push(shard(2));
            tick(&mut reopened, &mut world, Vec::new());
            world.later(1);
            world.records.get_mut(&shard(2)).unwrap().owner = host(2);
            world.omitted.clear();
            let listed = tick(&mut reopened, &mut world, Vec::new());
            assert_eq!(
                read(&listed),
                TAKEOVER,
                "{name}: a takeover latches behind the resume"
            );
        }
        world.later(1);
        let again = tick(
            &mut reopened,
            &mut world,
            vec![rollback_of(rebound.clone())],
        );
        assert_eq!(
            (again.decisions, again.admitted.len()),
            (vec![Decision::Refused(Reason::Authorization)], 0),
            "{name}: behind the resume the installed release's id stays bound to its descriptor"
        );
        world.later(1);
        let restart = ActionKind::Restart {
            release: 1,
            digest: NEW,
        };
        let kinds: Vec<ActionKind> = reopened.unreleased().map(|action| action.kind).collect();
        assert_eq!(
            kinds,
            [restart],
            "{name}: the kept wave's first restart stands unreleased behind the resume"
        );
        let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
        assert_eq!(
            (copy.decisions, copy.admitted.len(), reopened.halt()),
            (
                vec![Decision::Refused(Reason::Overtaken)],
                0,
                halted_again.then_some(Reason::Takeover)
            ),
            "{name}: behind the resume a copy of the kept wave's rollback installs nothing"
        );
        world.later(1);
        let bound = tick(&mut reopened, &mut world, vec![rollback_of(rebound)]);
        assert_eq!(
            bound.decisions,
            [Decision::Refused(Reason::Authorization)],
            "{name}: the installed wave holds the id to the descriptor of the kept wave's release"
        );
    }
}

#[test]
fn a_logged_restart_of_the_kept_release_toward_another_digest_refuses_the_rebuild_of_a_reopen() {
    let (replaced, mut world) = halted_on_the_first_rollback();
    let toward = |release: u64, digest: [u8; 32]| Action {
        kind: ActionKind::Restart { release, digest },
        ..logged(&world, 7, 3)
    };
    let retargeted = toward(1, OLD);
    let aimed = toward(1, NEW);
    let other = toward(2, OLD);
    let refusal = Err(RebuildError::Release(1));
    let beside = Ok(());
    let rows = [
        ("release 1 toward another digest", retargeted, refusal),
        (
            "release 1 toward the carried target",
            toward(1, NEW),
            Ok(()),
        ),
        ("release 2 toward another digest", other, beside),
        (
            "release 2 toward the carried target",
            toward(2, NEW),
            beside,
        ),
    ];
    for (name, row, expected) in rows {
        let mut world = world.clone();
        let mut reopened = Gate::succeeding(bounds(), &replaced);
        let rebuilt = reopened.rebuild([row], [], None, world.now_us);
        let restored = match expected {
            Ok(()) => vec![row],
            Err(_) => unreleased_rows(&replaced),
        };
        assert_eq!(
            (rebuilt, reopened.rebuilt(), unreleased_rows(&reopened)),
            (expected, expected.is_ok(), restored),
            "{name}"
        );
        assert_eq!(
            reopened.halt(),
            Some(Reason::Takeover),
            "{name}: the rebuild keeps the carried halt"
        );
        if expected.is_ok() {
            let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
            assert_eq!(
                (read(&copy), copy.decisions, copy.admitted.len()),
                (TAKEOVER, vec![Decision::Accepted], 0),
                "{name}: the copy of the carried pair repeats over the restored row"
            );
        }
    }
    let mut resumed = Gate::succeeding(bounds(), &replaced);
    let ahead = tick(&mut resumed, &mut world, vec![resumption()]);
    assert_eq!(
        (ahead.decisions, resumed.halt()),
        (vec![Decision::Accepted], None)
    );
    let rebuilt = resumed.rebuild([retargeted], [], None, world.now_us);
    assert_eq!(
        (rebuilt, resumed.rebuilt(), unreleased_rows(&resumed)),
        (refusal, false, unreleased_rows(&replaced)),
        "behind the resume the kept wave holds its release's id to its target, and the refusal keeps the rows"
    );
    let rebuilt = resumed.rebuild([aimed], [], None, world.now_us);
    assert_eq!(
        (rebuilt, unreleased_rows(&resumed)),
        (Ok(()), vec![aimed]),
        "behind the resume a row toward the installed release's target is restored"
    );
    let mut freed = Gate::succeeding(bounds(), &replaced);
    let ahead = tick(&mut freed, &mut world, vec![resumption()]);
    assert_eq!(
        (ahead.decisions, freed.halt()),
        (vec![Decision::Accepted], None)
    );
    let rebuilt = freed.rebuild([other], [], None, world.now_us);
    assert_eq!(
        (rebuilt, unreleased_rows(&freed)),
        (Ok(()), vec![other]),
        "behind the resume a row of another release id is restored"
    );
}

#[test]
fn a_later_rebuild_of_a_reopen_refuses_a_logged_restart_of_the_kept_release_toward_another_digest()
{
    let (replaced, mut world) = halted_on_the_first_rollback();
    let kept = logged(&world, 7, 3);
    let carried = |digest: [u8; 32]| Action {
        kind: ActionKind::Restart { release: 1, digest },
        ..logged(&world, 8, 1)
    };
    let beside = Action {
        kind: ActionKind::Restart {
            release: 2,
            digest: NEW,
        },
        ..logged(&world, 9, 5)
    };
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    let first = reopened.rebuild([kept], [], None, world.now_us);
    assert_eq!(
        (first, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Ok(()), true, vec![kept]),
        "the first rebuild restores the row of the carried release toward its target"
    );
    let abandoned = Canary {
        action: unreleased_rows(&replaced)[0],
        abandoned: true,
    };
    let own = replaced.members().map(|owed| Members {
        canary: Some(abandoned),
        ..owed
    });
    assert_eq!(
        reopened.members(),
        own,
        "the rebuild reads no handed record, and the canary that its log leaves out stands abandoned"
    );
    let second = reopened.rebuild([kept, carried(OLD)], [], None, world.now_us);
    assert_eq!(
        (second, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Err(RebuildError::Release(1)), false, vec![kept]),
        "a rebuilt gate holds the carried release's id to its target, and the refusal keeps the gate's rows"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    let third = reopened.rebuild([kept, carried(NEW)], [], None, world.now_us);
    assert_eq!(
        (third, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Ok(()), true, vec![kept, carried(NEW)]),
        "a row of the carried release toward its target is restored beside the kept row"
    );
    assert_eq!(
        (reopened.members(), reopened.halt()),
        (own, Some(Reason::Takeover)),
        "behind a success and a refusal the gate reads no record and keeps its own members and its halt"
    );
    let fourth = reopened.rebuild([kept, carried(NEW), beside], [], None, world.now_us);
    assert_eq!(
        (fourth, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Ok(()), true, vec![kept, carried(NEW), beside]),
        "a row of another release id is restored beside the kept wave's rows"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    let fifth = reopened.rebuild([kept, carried(NEW)], [], None, world.now_us);
    assert_eq!(
        (fifth, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Ok(()), true, vec![kept, carried(NEW), beside])
    );
    let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
    assert_eq!(
        (read(&copy), copy.decisions, copy.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the copy of the carried pair repeats over the restored rows"
    );
}

#[test]
fn the_rebuild_of_a_reopen_reads_no_handed_record_and_keeps_the_wave_s_own() {
    let (replaced, world) = halted_on_the_first_rollback();
    let own = replaced.members();
    assert!(
        own.as_ref().is_some_and(|owed| owed.release == 1),
        "the replaced gate holds the members of release 1's unfinished color"
    );
    let owners: Vec<Kept> = replaced.kept().collect();
    let moved = owners.iter().map(|kept| Kept {
        owner: host(4),
        ..*kept
    });
    let handed = [
        ("of a gate with no wave", gate().handover()),
        ("of other owners", Handover::owning(moved)),
    ];
    for (name, handed) in handed {
        let mut reopened = Gate::succeeding(bounds(), &replaced);
        let log = unreleased_rows(&replaced);
        let rebuilt = reopened.rebuild(log, [], handed, world.now_us);
        assert_eq!(
            (rebuilt, reopened.members(), reopened.halt()),
            (Ok(()), own.clone(), Some(Reason::Takeover)),
            "{name}"
        );
        assert_eq!(reopened.kept().collect::<Vec<Kept>>(), owners, "{name}");
        let copy = tick(&mut reopened, &mut world.clone(), vec![first_rollback()]);
        assert_eq!(
            (read(&copy), copy.decisions, copy.admitted.len()),
            (TAKEOVER, vec![Decision::Accepted], 0),
            "{name}: the copy of the kept wave's rollback repeats"
        );
    }
}

#[test]
fn the_gate_of_a_second_reopen_carries_the_pair_that_the_gate_it_replaces_carried() {
    let deadline = 1_000_000_000;
    let granted = |color: Color| Command::Rollback {
        order: mint(),
        authorization: approval(&release(1, NEW), Wave { zone: ZONE, color }, deadline).returning(),
        release: release(1, NEW),
    };
    let rows = [
        ("the first reopen's gate is left unrebuilt", false),
        ("the first reopen's gate is rebuilt and reads halted", true),
    ];
    for (name, read_halted) in rows {
        let mut world = solo();
        let mut replaced = gate();
        let carried = granted(A);
        let installed = tick(&mut replaced, &mut world, vec![carried.clone()]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{name}");
        world.later(1);
        take(&mut world, 2);
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), TAKEOVER, "{name}");
        world.later(1);
        let mut first = Gate::succeeding(bounds(), &replaced);
        if read_halted {
            first.rebuild([], [], None, world.now_us).unwrap();
            let behind = tick(&mut first, &mut world, Vec::new());
            assert_eq!(read(&behind), TAKEOVER, "{name}");
            world.later(1);
        }
        let mut second = Gate::succeeding(bounds(), &first);
        second.rebuild([], [], None, world.now_us).unwrap();
        assert_eq!(second.halt(), Some(Reason::Takeover), "{name}");
        let rebound = rollback_of(release(1, OLD));
        let refused = tick(&mut second, &mut world, vec![rebound]);
        assert_eq!(
            (read(&refused), refused.decisions, refused.admitted.len()),
            (TAKEOVER, vec![Decision::Refused(Reason::Authorization)], 0),
            "{name}: the pair that the first reopen's gate carried binds release 1's id on the gate that replaces it"
        );
        world.later(1);
        let ordered = tick(&mut second, &mut world, vec![granted(B)]);
        assert_eq!(
            (read(&ordered), ordered.decisions, ordered.admitted.len()),
            (TAKEOVER, vec![Decision::Refused(Reason::Order)], 0),
            "{name}: the carried authorization names color A, so a rollback of color B is no repeat of it"
        );
        world.later(1);
        assert!(
            world.now_us < deadline,
            "{name}: the authorization is current"
        );
        let copy = tick(&mut second, &mut world, vec![carried]);
        assert_eq!(
            (read(&copy), copy.decisions, copy.admitted.len()),
            (TAKEOVER, vec![Decision::Refused(Reason::Overtaken)], 0),
            "{name}: the copy of the carried pair, under its own deadline, installs nothing on the second reopen's gate"
        );
    }
}

#[test]
fn a_second_reopen_rebuilt_from_the_first_reopen_s_export_answers_a_renewed_rollback_as_that_gate_does()
 {
    let (replaced, mut world) = halted_on_the_first_rollback();
    let row = logged(&world, 7, 3);
    let mut first = Gate::succeeding(bounds(), &replaced);
    assert_eq!(first.rebuild([row], [], None, world.now_us), Ok(()));
    world.later(1);
    let abandon = Command::Abandon { id: row.id };
    let abandoned = tick(&mut first, &mut world, vec![abandon]);
    assert_eq!(
        (read(&abandoned), abandoned.decisions),
        (TAKEOVER, vec![Decision::Accepted])
    );
    let log = unreleased_rows(&first);
    let moves: Vec<(Host, MoveId)> = (first.host_moves())
        .map(|moving| (moving.host, moving.id))
        .collect();
    let members = first.members();
    assert_eq!(
        members.as_ref().map(|owed| owed.release),
        Some(1),
        "the export names the carried release, whose canary the abandon ended"
    );
    let mut second = Gate::succeeding(bounds(), &first);
    let rebuilt = second.rebuild(log, moves, first.handover(), world.now_us);
    assert_eq!((rebuilt, second.members()), (Ok(()), members));
    world.later(1);
    let renewed = Command::Rollback {
        order: mint(),
        authorization: approval(
            &release(1, NEW),
            Wave {
                zone: ZONE,
                color: A,
            },
            u64::MAX,
        )
        .returning(),
        release: release(1, NEW),
    };
    let on_first = tick(&mut first, &mut world.clone(), vec![renewed.clone()]);
    let on_second = tick(&mut second, &mut world, vec![renewed]);
    assert_eq!(
        (read(&on_second), on_second.decisions, on_second.admitted),
        (read(&on_first), on_first.decisions, on_first.admitted),
        "the gate rebuilt from the export answers the renewed rollback as the gate that gave the export"
    );
    assert_eq!(
        (second.halt(), second.members(), unreleased_rows(&second)),
        (first.halt(), first.members(), unreleased_rows(&first))
    );
}

#[test]
fn a_resume_on_a_tick_refused_at_the_kept_baseline_bound_leaves_the_carried_halt_and_release() {
    let (replaced, mut world) = halted_on_the_first_rollback();
    let extra: Vec<Shard> = (0..=MAX_SLOTS as u32).map(|at| shard(6 + at)).collect();
    for at in &extra {
        world.put(shard_record(at.get(), 3, Some(4)));
    }
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    reopened.rebuild([], [], None, world.now_us).unwrap();
    let listed = tick(&mut reopened, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
    world.later(1);
    world.omitted.extend(&extra);
    let over = tick(&mut reopened, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&over), over.decisions),
        (TAKEOVER, vec![Decision::Refused(Reason::Inventory)]),
        "a tick refused at the bound reads the latched halt and refuses the resume"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    world.later(1);
    world.omitted.clear();
    let rebound = rollback_of(release(1, OLD));
    let refused = tick(&mut reopened, &mut world, vec![rebound]);
    assert_eq!(
        (read(&refused), refused.decisions, refused.admitted.len()),
        (TAKEOVER, vec![Decision::Refused(Reason::Authorization)], 0),
        "the refused resume ended neither the halt nor the carried release"
    );
}

#[test]
fn a_logged_row_of_an_accounted_identity_with_another_digest_is_refused_conflict_ahead_of_release()
{
    let (replaced, world) = halted_on_the_first_rollback();
    let row = logged(&world, 7, 3);
    let changed = Action {
        kind: ActionKind::Restart {
            release: 1,
            digest: OLD,
        },
        ..row
    };
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    assert_eq!(reopened.rebuild([row], [], None, world.now_us), Ok(()));
    let refused = reopened.rebuild([changed], [], None, world.now_us);
    assert_eq!(
        (refused, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Err(RebuildError::Conflict(row.id)), false, vec![row]),
        "the identity check answers ahead of the release check and keeps the gate's rows"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
}

#[test]
fn an_owner_change_that_a_handoff_explains_is_not_noted_on_the_tick_that_abandons_the_handoff() {
    let mut world = World::new();
    let mut sending = gate();
    let command = handoff(&world, 1, 7);
    let moved = sending.tick(&world.observation(), vec![command]).admitted;
    assert_eq!(pairs(&moved), [(1, 1)]);
    world.later(1);
    tick(&mut sending, &mut world, Vec::new());
    world.later(1);
    world.inputs.store_alarm = true;
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    let abandon = Command::Abandon { id: moved[0].id };
    let abandoned = tick(&mut sending, &mut world, vec![abandon]);
    assert_eq!(
        (abandoned.decisions, sending.halt()),
        (vec![Decision::Accepted], Some(Reason::StoreRegression)),
        "one tick reads the handoff's target as owner, latches the store halt and abandons the handoff"
    );
    world.inputs.store_alarm = false;
    world.later(1);
    let resumed = tick(&mut sending, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, sending.halt()),
        (vec![Decision::Accepted], None),
        "the handoff explained the change on the tick that read it, so no takeover follows the resume"
    );
}

fn noted_under_caps_of_two() -> (Gate, World, Action) {
    let mut world = solo();
    let mut gate = gate_with(2, 2);
    let canary = tick(&mut gate, &mut world, vec![first_rollback()]).admitted[0];
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    world.later(1);
    take(&mut world, 2);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), Some(Reason::StoreRegression));
    world.later(1);
    (gate, world, canary)
}

#[test]
fn a_handoff_behind_the_resume_of_one_tick_is_refused_for_the_noted_takeover() {
    for abandoned in [false, true] {
        let (mut gate, mut world, canary) = noted_under_caps_of_two();
        let mut commands = vec![resumption(), handoff(&world, 3, 7)];
        if abandoned {
            commands.insert(0, Command::Abandon { id: canary.id });
        }
        let decided = tick(&mut gate, &mut world, commands);
        assert_eq!(
            (
                decided.decisions.last(),
                read(&decided),
                decided.admitted.len()
            ),
            (Some(&Decision::Refused(Reason::Takeover)), TAKEOVER, 0),
            "abandoned {abandoned}: the handoff waits for the takeover that the resume's tick latches"
        );
    }
}

#[test]
fn a_host_move_behind_the_resume_of_one_tick_is_refused_for_the_noted_takeover() {
    let (mut gate, mut world, _) = noted_under_caps_of_two();
    assert!(world.inputs.inventory);
    let moving = Command::HostMove {
        host: host(2),
        id: MoveId::new([2; 16]),
    };
    let decided = tick(&mut gate, &mut world, vec![resumption(), moving]);
    assert_eq!(
        (read(&decided), decided.decisions, gate.host_moves().count()),
        (
            TAKEOVER,
            vec![Decision::Accepted, Decision::Refused(Reason::Takeover)],
            0
        ),
        "the gate takes no move ahead of the takeover that the resume's tick latches"
    );
}

#[test]
fn a_change_noted_ahead_of_a_reopen_halts_once_as_a_takeover_behind_the_resume() {
    let (replaced, mut world, _) = changed_under_a_store_halt(Where::Live, &[2]);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let log = unreleased_rows(&replaced);
    assert_eq!(gate.rebuild(log, [], None, world.now_us), Ok(()));
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&resumed), resumed.decisions, resumed.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the reopened gate keeps the note that the replaced gate took"
    );
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (again.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "one more resume ends the takeover halt"
    );
}

#[test]
fn a_start_that_renews_the_held_wave_behind_a_resume_leaves_the_noted_owner_change_to_latch() {
    let mut world = solo();
    let mut writer = gate();
    let held = start(A, release(1, NEW));
    let installed = tick(&mut writer, &mut world, vec![held.clone()]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut writer, &mut world, Vec::new());
    assert_eq!(writer.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    world.later(1);
    take(&mut world, 2);
    tick(&mut writer, &mut world, Vec::new());
    assert_eq!(writer.halt(), Some(Reason::StoreRegression));
    world.later(1);
    let mut successor = Gate::new(bounds());
    let taken = successor.rebuild(writer.logged(), [], writer.handover(), world.now_us);
    assert_eq!(taken, Ok(()));
    let later = renewal(A, release(1, NEW), 1);
    let mut renewing = writer.clone();
    let canary = installed.admitted[0].id;
    let gates = [
        (
            "the gate that noted the change, under a renewal with the held end",
            &mut writer,
            &held,
            1_000_000_000,
        ),
        (
            "that gate under a renewal with a later end",
            &mut renewing,
            &later,
            1_000_000_001,
        ),
        (
            "its successor, on which the wave lapsed",
            &mut successor,
            &held,
            1_000_000_000,
        ),
    ];
    for (name, gate, renewal, end) in gates {
        let mut world = world.clone();
        let decided = tick(gate, &mut world, vec![resumption(), anew(renewal.clone())]);
        assert_eq!(
            (read(&decided), decided.decisions, decided.admitted.len()),
            (TAKEOVER, vec![Decision::Accepted; 2], 0),
            "{name}"
        );
        let installed = gate.installed().map(|(_, granted)| granted.until_us());
        assert_eq!(installed, Some(end), "{name}");
        world.later(1);
        let resumed = tick(gate, &mut world, vec![resumption()]);
        assert_eq!(resumed.decisions, [Decision::Accepted], "{name}");
        let delivery = gate.deliverable(canary, &world.observation());
        assert_eq!(delivery, Ok(()), "{name}: the wave is current");
    }
}

#[test]
fn a_refused_rollback_leaves_the_noted_change_for_the_resume() {
    let (mut gate, mut world, _) = changed_under_a_store_halt(Where::Live, &[2]);
    let later_color = Command::Rollback {
        order: mint(),
        authorization: approval(
            &release(1, NEW),
            Wave {
                zone: ZONE,
                color: B,
            },
            u64::MAX,
        )
        .returning(),
        release: release(1, NEW),
    };
    let refused = tick(&mut gate, &mut world, vec![later_color]);
    assert_eq!(
        (refused.decisions, gate.halt()),
        (
            vec![Decision::Refused(Reason::Order)],
            Some(Reason::StoreRegression)
        ),
        "color A is unsettled, so the rollback of color B installs nothing"
    );
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&resumed), resumed.admitted.len()),
        (TAKEOVER, 0),
        "the refused rollback left the note, and the resume's tick latches the takeover"
    );
}

#[test]
fn a_retake_on_the_tick_that_verifies_a_handoff_reads_as_a_takeover() {
    for stored in [true, false] {
        let name = match stored {
            true => "under a store halt",
            false => "with no halt",
        };
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let moved = gate.tick(&world.observation(), vec![command]).admitted;
        assert_eq!(pairs(&moved), [(1, 1)], "{name}");
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        take(&mut world, 1);
        let taken = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(&taken), TAKEOVER, "{name}: host 4 takes shard 1");
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt(), gate.unreleased().count()),
            (vec![Decision::Accepted], None, 1),
            "{name}: the resume ends the takeover halt, and the handoff stands unverified"
        );
        if stored {
            world.later(1);
            world.inputs.store_alarm = true;
            tick(&mut gate, &mut world, Vec::new());
            assert_eq!(gate.halt(), Some(Reason::StoreRegression), "{name}");
            world.inputs.store_alarm = false;
        }
        world.later(20);
        world.complete(&moved[0]);
        let retaken = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            gate.unreleased().count(),
            0,
            "{name}: the handoff verifies on the tick that reads its target as owner again"
        );
        let halted = match stored {
            true => {
                world.later(1);
                tick(&mut gate, &mut world, vec![resumption()])
            }
            false => retaken,
        };
        assert_eq!(
            (read(&halted), halted.admitted.len()),
            (TAKEOVER, 0),
            "{name}: the owner the gate recorded is host 4, so host 3's retake reads as a takeover"
        );
    }
}

#[test]
fn an_owner_change_on_the_tick_whose_start_engages_the_gate_is_noted_behind_another_halt() {
    let mut world = solo();
    let mut gate = gate();
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    held_at(&mut world, 1, true);
    take(&mut world, 2);
    let started = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (read(&started), started.decisions),
        (
            (State::Halted, Some(Reason::ReplacementHeld)),
            vec![Decision::Accepted]
        ),
        "the start engages the gate, and the latch behind it stops at shard 1 ahead of shard 2's new owner"
    );
    held_at(&mut world, 1, false);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&resumed), resumed.admitted.len()),
        (TAKEOVER, 0),
        "the tick of the start noted shard 2's owner change, and the resume's tick latches it"
    );
}

#[test]
fn an_abandon_on_the_tick_that_first_reads_a_handoff_s_target_as_owner_leaves_no_takeover() {
    for halted in [true, false] {
        let name = match halted {
            true => "an abandon and a resume under a store halt",
            false => "an abandon on a gate with no halt",
        };
        let mut world = World::new();
        let mut sending = gate();
        let command = handoff(&world, 1, 7);
        let moved = sending.tick(&world.observation(), vec![command]).admitted;
        assert_eq!(pairs(&moved), [(1, 1)], "{name}");
        world.later(1);
        tick(&mut sending, &mut world, Vec::new());
        let mut commands = vec![Command::Abandon { id: moved[0].id }];
        if halted {
            world.later(1);
            world.inputs.store_alarm = true;
            tick(&mut sending, &mut world, Vec::new());
            assert_eq!(sending.halt(), Some(Reason::StoreRegression), "{name}");
            world.inputs.store_alarm = false;
            commands.push(resumption());
        }
        world.later(1);
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        let decided = tick(&mut sending, &mut world, commands.clone());
        assert_eq!(
            (decided.decisions, sending.halt()),
            (vec![Decision::Accepted; commands.len()], None),
            "{name}: the handoff explained its target's ownership when the tick read it"
        );
        world.later(1);
        let after = tick(&mut sending, &mut world, Vec::new());
        assert_eq!(sending.halt(), None, "{name}: {after:?}");
    }
}

#[test]
fn an_install_on_the_tick_that_reads_an_owner_change_leaves_its_note_behind_another_halt() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![first_rollback()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    world.later(1);
    take(&mut world, 2);
    held_at(&mut world, 1, true);
    let renewed = Command::Rollback {
        order: mint(),
        authorization: approval(
            &release(1, NEW),
            Wave {
                zone: ZONE,
                color: A,
            },
            u64::MAX,
        )
        .returning(),
        release: release(1, NEW),
    };
    let installed = tick(&mut gate, &mut world, vec![renewed]);
    assert_eq!(
        (read(&installed), installed.decisions),
        (
            (State::Halted, Some(Reason::ReplacementHeld)),
            vec![Decision::Accepted]
        ),
        "the install ends the store halt, and the latch behind it stops at shard 1 ahead of shard 2's new owner"
    );
    held_at(&mut world, 1, false);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&resumed), resumed.admitted.len()),
        (TAKEOVER, 0),
        "the tick of the install noted shard 2's owner change behind its second latch"
    );
}

#[test]
fn a_takeover_that_a_watched_row_grades_under_another_halt_is_noted_for_the_resume() {
    let mut world = solo();
    let mut gate = gate();
    let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted;
    assert_eq!(pairs(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    world.records.get_mut(&shard(1)).unwrap().checkpoint = None;
    let basic = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&basic), (State::Verifying, Some(Reason::Canary)));
    world.later(1);
    world.inputs.store_alarm = true;
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.halt(), Some(Reason::StoreRegression));
    world.inputs.store_alarm = false;
    world.later(1);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 2;
    let record = *record;
    let mut entry = serving_entry(&record);
    entry.recovery.kind = Some(RecoveryKind::Takeover);
    world.entries.insert(shard(1), entry);
    world.renew(host(1));
    let under = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&under), (State::Halted, Some(Reason::StoreRegression)));
    world.later(20);
    world.complete(&canary[0]);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&resumed), resumed.decisions, resumed.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the tick under the store halt graded host 1's entry a takeover, and the resume's tick latches it"
    );
}

#[test]
fn a_noted_takeover_grade_outlasts_the_row_that_showed_it() {
    for reopen in [false, true] {
        let name = match reopen {
            false => "an abandon ends the row",
            true => "the first rebuild of a reopen ends the row",
        };
        let (mut gate, mut world) = unfinished();
        let command = handoff(&world, 3, 7);
        let moved = tick(&mut gate, &mut world, vec![command]).admitted;
        assert_eq!(pairs(&moved), [(3, 3)], "{name}");
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        world.inputs.store_alarm = true;
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), Some(Reason::StoreRegression), "{name}");
        world.inputs.store_alarm = false;
        world.later(1);
        let record = world.records.get_mut(&shard(3)).unwrap();
        record.owner = host(1);
        record.attempts += 1;
        record.standby = None;
        let record = *record;
        world.unreported.push(shard(3));
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        world.unreported.clear();
        let mut entry = serving_entry(&record);
        entry.recovery.kind = Some(RecoveryKind::Takeover);
        world.entries.insert(shard(3), entry);
        world.renew(host(1));
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        let mut commands = vec![resumption()];
        match reopen {
            false => commands.insert(0, Command::Abandon { id: moved[0].id }),
            true => {
                let mut kept = Gate::succeeding(bounds(), &gate);
                let rebuilt = kept.rebuild([], [], None, world.now_us);
                assert_eq!(rebuilt, Ok(()), "{name}");
                gate = kept;
            }
        }
        let resumed = tick(&mut gate, &mut world, commands);
        assert_eq!(
            (read(&resumed), gate.unreleased().count()),
            (TAKEOVER, 0),
            "{name}: the tick that graded the target's entry a takeover noted it"
        );
    }
}

#[test]
fn a_handoff_behind_an_abandon_of_one_tick_is_decided_on_the_tick_s_one_reading_of_the_owners() {
    let mut world = World::new();
    let mut sending = gate();
    let command = handoff(&world, 1, 7);
    let moved = sending.tick(&world.observation(), vec![command]).admitted;
    assert_eq!(pairs(&moved), [(1, 1)]);
    world.later(1);
    tick(&mut sending, &mut world, Vec::new());
    world.later(1);
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    let abandon = Command::Abandon { id: moved[0].id };
    let next = handoff(&world, 2, 8);
    let decided = tick(&mut sending, &mut world, vec![abandon, next]);
    assert_eq!(
        (pairs(&decided.admitted), sending.halt()),
        (vec![(2, 2)], None),
        "{:?}: the handoff of shard 2 is admitted on a tick that latches no halt",
        decided.decisions
    );
}

#[test]
fn a_verifying_handoff_leaves_a_recorded_owner_that_names_its_source_host_at_another_tenure() {
    let mut world = World::new();
    let row = logged_transfer(&world, 7, 1);
    let record = world.records[&shard(1)];
    let earlier = Kept {
        shard: shard(1),
        owner: record.owner,
        generation: record.generation,
        attempts: record.attempts - 1,
        marked: false,
        taken: None,
    };
    let mut gate = Gate::new(bounds());
    let taken = gate.rebuild([], [], Handover::owning([earlier]), world.now_us);
    let rebuilt = gate.rebuild([row], [], None, world.now_us);
    let held: Vec<Kept> = gate.kept().collect();
    assert_eq!(
        (taken, rebuilt, held),
        (
            Ok(()),
            Ok(()),
            vec![Kept {
                marked: true,
                ..earlier
            }]
        ),
        "a later rebuild restores the handoff of shard 1 from host 1 to host 3, and the gate keeps host 1 \
         one attempt below the handoff's admitted tenure"
    );
    world.later(20);
    world.complete(&row);
    let verified = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&verified), gate.unreleased().count()),
        (TAKEOVER, 0),
        "the handoff verifies, and the owner the gate recorded is no tenure that the handoff left"
    );
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "one resume ends the halt"
    );
}

#[test]
fn a_handoff_that_a_rebuild_ended_and_that_completes_on_the_next_tick_settles_its_kept_baseline() {
    let standing_halt = (State::Halted, Some(Reason::StoreRegression));
    let mut world = World::new();
    let mut replaced = gate();
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut replaced, &mut world, vec![command]).admitted;
    assert_eq!(
        pairs(&moved),
        [(1, 1)],
        "tick 1: the handoff of shard 1 from host 1 to host 3 is admitted and sent"
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let alarmed = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        read(&alarmed),
        standing_halt,
        "tick 2: the store alarm latches"
    );
    world.inputs.store_alarm = false;
    world.later(1);
    world.omitted.push(shard(1));
    tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        kept_shards(&replaced),
        [1],
        "tick 3: the view omits shard 1, and host 1 is its kept baseline"
    );
    world.omitted.clear();
    for cleared in [false, true] {
        let mut world = world.clone();
        let mut standing = replaced.clone();
        let mut gate = Gate::succeeding(bounds(), &replaced);
        assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
        world.later(20);
        world.complete(&moved[0]);
        world.records.get_mut(&shard(1)).unwrap().standby = match cleared {
            true => None,
            false => Some(host(1)),
        };
        let abandon = Command::Abandon { id: moved[0].id };
        tick(&mut standing, &mut world.clone(), vec![abandon]);
        tick(&mut gate, &mut world.clone(), Vec::new());
        let on_replaced = match cleared {
            true => vec![1],
            false => vec![],
        };
        assert_eq!(
            (kept_shards(&standing), kept_shards(&gate)),
            (on_replaced, vec![]),
            "tick 4, cleared {cleared}: the handoff completes, with its exit, its target's lineage recovery \
             and the window passed, on the tick of the replaced gate's abandon and of the reopened gate's \
             first tick behind its rebuild; with no standby the replaced gate's row stays unverified \
             ahead of the abandon and its mark stands"
        );
        world.later(1);
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let on_reopened = tick(&mut gate, &mut world, vec![resumption()]);
        let idle = (State::Idle, Some(Reason::NoWave));
        assert_eq!(
            (read(&on_replaced), read(&on_reopened)),
            (idle, idle),
            "tick 5, cleared {cleared}: a resume, with host 3 still the owner. The replaced gate recorded \
             host 3 on tick 4, whose unverified handoff explained the change ahead of the abandon, and the \
             gate of the reopen recorded host 3 by the completion"
        );
    }
}

#[test]
fn an_owner_change_with_no_kept_baseline_is_not_noted_once_the_halted_gate_is_engaged_no_longer() {
    let standing = (State::Halted, Some(Reason::StoreRegression));
    let mut world = solo();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut gate, &mut world, vec![command]).admitted;
    assert_eq!(pairs(&moved), [(1, 1)], "tick 1: a handoff of shard 1");
    world.later(1);
    world.inputs.store_alarm = true;
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&alarmed), standing, "tick 2: the store alarm latches");
    world.inputs.store_alarm = false;
    world.later(1);
    let abandon = Command::Abandon { id: moved[0].id };
    let ended = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (ended.decisions, gate.unreleased().count()),
        (vec![Decision::Accepted], 0),
        "tick 3: an abandon ends the gate's one action"
    );
    world.later(1);
    take(&mut world, 3);
    let under = tick(&mut gate, &mut world, Vec::new());
    let recorded: Vec<Host> = (gate.kept())
        .filter(|kept| kept.shard == shard(3))
        .map(|kept| kept.owner)
        .collect();
    assert_eq!(
        (read(&under), recorded),
        (standing, vec![host(4)]),
        "tick 4: shard 3, which every tick listed, reads host 4, and the gate records it"
    );
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "tick 5: one resume ends the halt, as on a gate with no halt that is engaged no longer"
    );
}

#[test]
fn a_copy_of_a_rollback_under_an_authorization_that_a_renewal_replaced_installs_nothing() {
    let rollback = |until_us: u64| Command::Rollback {
        order: mint(),
        authorization: approval(
            &release(1, NEW),
            Wave {
                zone: ZONE,
                color: A,
            },
            until_us,
        )
        .returning(),
        release: release(1, NEW),
    };
    let granted = |gate: &Gate| gate.installed().map(|(_, held)| held.until_us());
    let mut world = solo();
    let mut gate = gate();
    let replaced = rollback(1_000_000);
    let first = tick(&mut gate, &mut world, vec![replaced.clone()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    let renewed = tick(&mut gate, &mut world, vec![rollback(2_000_000)]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(granted(&gate), Some(2_000_000));
    world.later(1);
    take(&mut world, 2);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    world.later(1);
    let overtaken = [Decision::Refused(Reason::Overtaken)];
    let copied = tick(&mut gate, &mut world, vec![replaced.clone()]);
    assert_eq!(copied.decisions, overtaken);
    assert_eq!(read(&copied), TAKEOVER, "the copy leaves the newer halt");
    assert_eq!(
        granted(&gate),
        Some(2_000_000),
        "and the renewed authorization"
    );

    let mut reopened = Gate::succeeding(bounds(), &gate);
    reopened.rebuild([], [], None, world.now_us).unwrap();
    world.later(1);
    let carried = tick(&mut reopened, &mut world, vec![replaced]);
    assert_eq!(carried.decisions, overtaken);
    assert_eq!(
        read(&carried),
        TAKEOVER,
        "the reopen's gate reads the copy so too"
    );
    world.later(1);
    let later = tick(&mut reopened, &mut world, vec![rollback(3_000_000)]);
    assert_eq!(later.decisions, [Decision::Accepted]);
    assert_eq!(
        reopened.halt(),
        None,
        "a renewal under a new order installs"
    );
}
