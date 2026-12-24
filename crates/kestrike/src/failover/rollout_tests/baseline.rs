//! The gate keeps the takeover baseline of a shard its view omits until a tick compares the shard's owner with it.

use super::gate::{admitted_pairs, solo, tick};
use super::rules::{gate_with, handoff, logged};
use super::*;
use crate::failover::standbys::MAX_SLOTS;

const TAKEOVER: (State, Option<Reason>) = (State::Halted, Some(Reason::Takeover));

fn read(outcome: &TickOutcome) -> (State, Option<Reason>) {
    (outcome.state, outcome.reason)
}

/// `take` models a standby takeover of shard `at` by host 4.
fn take(world: &mut World, at: u32) {
    world.records.get_mut(&shard(at)).unwrap().owner = host(4);
}

/// Color B hosts own every shard, so release 1's color A wave reports `Done` on its first tick.
fn unfinished() -> (Gate, World) {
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
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    restarted
        .rebuild([logged], [], [], None, world.now_us)
        .unwrap();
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
    } = start(A, release(1, NEW))
    else {
        unreachable!("start builds a Start");
    };
    authorization.until_us += 1;
    let renewal = Command::Start {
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
        let sent = tick(&mut gate, &mut world, command.into_iter().collect());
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
    gate.rebuild([restored], [], [], None, world.now_us)
        .unwrap();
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
        let over = tick(&mut gate, &mut world, vec![Command::Resume]);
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
        let mut commands = vec![Command::Resume];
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
        let again = tick(&mut gate, &mut world, vec![Command::Resume]);
        assert_ne!(again.state, State::Halted, "{standing}");
    }
}

#[test]
fn a_start_that_replaces_the_wave_keeps_the_kept_baseline_of_a_shard_listed_unread() {
    let Command::Start {
        release: installed,
        mut authorization,
    } = start(A, release(1, NEW))
    else {
        unreachable!("start builds a Start");
    };
    authorization.until_us += 1;
    let renewal = Command::Start {
        release: installed,
        authorization,
    };
    let Command::Start {
        release: rolled,
        authorization,
    } = start(A, release(2, OLD))
    else {
        unreachable!("start builds a Start");
    };
    let rollback = Command::Rollback {
        release: rolled,
        authorization,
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
        let sent = tick(&mut gate, &mut world, vec![command]);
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
            tick(&mut gate, &mut world, vec![Command::Resume])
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
        let commands = vec![Command::Abandon { id: action.id }, Command::Resume];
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
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let commands = vec![Command::Resume, start(B, release(1, NEW))];
    let started = tick(&mut gate, &mut world, commands);
    assert_eq!(started.decisions, [Decision::Accepted; 2]);
    assert_eq!((read(&started), started.admitted.len()), (TAKEOVER, 0));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
            Some(Command::Resume),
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
        let listed = tick(&mut gate, &mut world, sent.into_iter().collect());
        assert_eq!(gate.unreleased().count(), 0, "{name}");
        assert_eq!(listed.decisions, decisions, "{name}");
        assert_eq!(
            (read(&listed), listed.admitted.len()),
            (TAKEOVER, 0),
            "{name}"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let second = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(read(&second), TAKEOVER);
    world.later(1);
    let third = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
        let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    } = start(A, release(2, OLD))
    else {
        unreachable!("start builds a Start");
    };
    let rollback = Command::Rollback {
        release,
        authorization,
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
    let listed = tick(&mut gate, &mut world, vec![Command::Resume]);
    assert_eq!(listed.decisions, [Decision::Accepted]);
    assert_eq!(read(&listed), TAKEOVER);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    restarted
        .rebuild([logged], [], [], None, world.now_us)
        .unwrap();
    held_at(&mut world, 1, true);
    let ahead = tick(&mut restarted, &mut world, Vec::new());
    assert_eq!(read(&ahead), (State::Halted, Some(Reason::ReplacementHeld)));
    held_at(&mut world, 1, false);
    world.later(1);
    let resumed = tick(&mut restarted, &mut world, vec![Command::Resume]);
    assert_eq!(read(&resumed), TAKEOVER);
}

#[test]
fn a_rebuilt_row_s_baseline_stands_through_the_install_of_another_wave() {
    let mut world = solo();
    let restored = logged(&world, 7, 1);
    let mut gate = Gate::new(bounds());
    gate.rebuild([restored], [], [], None, world.now_us)
        .unwrap();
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
    } = start(A, release(2, OLD))
    else {
        unreachable!("start builds a Start");
    };
    let rollback = Command::Rollback {
        release,
        authorization,
    };
    let rolled = tick(&mut gate, &mut world, vec![rollback]);
    assert_eq!(rolled.decisions, [Decision::Accepted]);
    assert_eq!((read(&rolled), rolled.admitted.len()), (TAKEOVER, 0));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
        let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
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
    let commands = vec![Command::Abandon { id: action.id }, Command::Resume];
    let resumed = tick(&mut gate, &mut world, commands);
    assert_eq!(resumed.decisions, [Decision::Accepted; 2]);
    assert_eq!(read(&resumed), TAKEOVER);
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![Command::Resume]);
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
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![Command::Resume]);
        assert_eq!(resumed.decisions, [Decision::Accepted]);
        assert_ne!(gate.halt(), Some(Reason::Takeover), "{resumed:?}");
    }
}

#[test]
fn a_copy_of_the_replaced_gate_s_rollback_leaves_the_carried_halt_on_the_gate_of_a_reopen() {
    let rollback = |id: u64| Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: u64::MAX,
        },
        release: release(id, NEW),
    };
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![rollback(1)]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    world.later(1);
    take(&mut world, 2);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![rollback(1)]);
    assert_eq!(
        (read(&again), again.decisions),
        (TAKEOVER, vec![Decision::Accepted]),
        "the gate that latched the halt keeps it under a copy of its installed rollback"
    );
    let mut reopened = Gate::succeeding(bounds(), &gate);
    reopened.rebuild([], [], [], None, 0).unwrap();
    world.later(1);
    let copy = tick(&mut reopened, &mut world, vec![rollback(1)]);
    assert_eq!(
        (read(&copy), copy.decisions),
        (TAKEOVER, vec![Decision::Accepted]),
        "the reopened gate keeps the carried halt under the same copy"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    world.later(1);
    let resumed = tick(&mut reopened, &mut world, vec![Command::Resume]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(reopened.halt(), None);
    assert_ne!(resumed.state, State::Halted);
}

#[test]
fn a_rollback_that_is_no_copy_of_the_replaced_gate_s_installs_on_the_gate_of_a_reopen_and_ends_the_carried_halt()
 {
    let rollback = |id: u64, until_us: u64| Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us,
        },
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
        ("a renewed authorization", 1, u64::MAX),
        ("another release id", 2, u64::MAX),
    ];
    for (name, id, until_us) in rows {
        let mut world = world.clone();
        let mut reopened = Gate::succeeding(bounds(), &gate);
        reopened.rebuild([], [], [], None, 0).unwrap();
        world.later(1);
        let carried = tick(&mut reopened, &mut world, Vec::new());
        assert_eq!(read(&carried), TAKEOVER, "{name}");
        world.later(1);
        let installed = tick(&mut reopened, &mut world, vec![rollback(id, until_us)]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{name}");
        assert_eq!(reopened.halt(), None, "{name}: {installed:?}");
        let releases: Vec<Option<u64>> = (installed.admitted.iter())
            .map(|action| action.release())
            .collect();
        assert_eq!(
            (admitted_pairs(&installed), releases),
            (vec![(1, 1)], vec![Some(id)]),
            "{name}: the installed wave admits its release's first restart"
        );
    }
}

#[test]
fn a_rollback_of_an_earlier_color_of_the_replaced_gate_s_release_leaves_the_carried_halt_on_the_gate_of_a_reopen()
 {
    let rollback = |color: Color| Command::Rollback {
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: NEW,
            until_us: u64::MAX,
        },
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
    reopened.rebuild([], [], [], None, 0).unwrap();
    world.later(1);
    let earlier = tick(&mut reopened, &mut world, vec![rollback(A)]);
    assert_eq!(
        (read(&earlier), earlier.decisions, earlier.admitted.len()),
        (standing, vec![Decision::Accepted], 0),
        "the reopened gate keeps the carried halt under the first color of the release it carries"
    );
    assert_eq!(reopened.halt(), Some(Reason::StoreRegression));
    world.later(1);
    let resumed = tick(&mut reopened, &mut world, vec![Command::Resume]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(reopened.halt(), None, "{resumed:?}");
}

pub(super) fn rollback_of(release: Release) -> Command {
    Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: release.target,
            until_us: u64::MAX,
        },
        release,
    }
}

/// The rollback of release 1's color A that the reopen cases send, under an authorization of no end.
fn first_rollback() -> Command {
    rollback_of(release(1, NEW))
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
    reopened.rebuild([], [], [], None, 0).unwrap();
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

fn unreleased_rows(gate: &Gate) -> Vec<Action> {
    gate.unreleased().copied().collect()
}

#[test]
fn a_log_replayed_behind_the_install_of_another_release_id_restores_its_verified_row_unreleased() {
    let mut world = solo();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    let row = logged(&world, 7, 3);
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([row], [], [], None, world.now_us), Ok(()));
    assert_eq!(unreleased_ids(&gate), [row.id]);
    world.later(20);
    world.complete(&row);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(unreleased_ids(&gate), [], "the tick verifies the row");
    let repeated = gate.rebuild([row], [], [], None, world.now_us);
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
    let replayed = gate.rebuild([row], [], [], None, world.now_us);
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
fn a_log_replayed_behind_an_install_that_restarts_its_verified_row_s_shard_is_refused() {
    let mut world = solo();
    let row = logged(&world, 7, 1);
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([row], [], [], None, world.now_us), Ok(()));
    world.later(20);
    world.complete(&row);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(unreleased_ids(&gate), [], "the tick verifies the row");
    let repeated = gate.rebuild([row], [], [], None, world.now_us);
    assert_eq!((repeated, gate.rebuilt()), (Ok(()), true));
    world.later(1);
    let started = tick(&mut gate, &mut world, vec![start(A, release(2, NEW))]);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&started), [(1, 1)]);
    let restart = started.admitted[0].id;
    let replayed = gate.rebuild([row], [], [], None, world.now_us);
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

/// A `Resume` ends the carried halt and the carried release with it. The same `Rollback` behind it is an install,
/// also where a kept baseline's takeover has halted the gate again ahead of it.
#[test]
fn a_resume_ends_the_carried_release_and_the_same_rollback_installs_behind_it() {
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
        world.later(1);
        world.inputs.store_alarm = true;
        let alarmed = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&alarmed), standing, "{name}");
        world.inputs.store_alarm = false;
        let mut reopened = Gate::succeeding(bounds(), &replaced);
        reopened.rebuild([], [], [], None, 0).unwrap();
        world.later(1);
        let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
        assert_eq!(
            (read(&copy), copy.decisions, copy.admitted.len()),
            (standing, vec![Decision::Accepted], 0),
            "{name}: the copy installs nothing and leaves the carried halt"
        );
        world.later(1);
        let resumed = tick(&mut reopened, &mut world, vec![Command::Resume]);
        assert_eq!(
            (read(&resumed), resumed.decisions, resumed.admitted.len()),
            (
                (State::Idle, Some(Reason::NoWave)),
                vec![Decision::Accepted],
                0
            ),
            "{name}: the resume ends the carried halt on a gate that holds no wave"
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
        let installed = tick(&mut reopened, &mut world, vec![first_rollback()]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{name}");
        assert_eq!(reopened.halt(), None, "{name}: {installed:?}");
        let releases: Vec<Option<u64>> = (installed.admitted.iter())
            .map(|action| action.release())
            .collect();
        assert_eq!(
            (admitted_pairs(&installed), releases),
            (vec![(1, 1)], vec![Some(1)]),
            "{name}: the installed wave admits its release's first restart"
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
fn a_rollback_of_the_carried_release_id_under_another_descriptor_is_refused_on_the_gate_of_a_reopen()
 {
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
        reopened.rebuild([], [], [], None, 0).unwrap();
        assert_eq!(
            (reopened.unreleased().count(), reopened.members()),
            (0, None),
            "{name}: the rebuild restores no row and no member of release 1"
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
            (TAKEOVER, vec![Decision::Accepted], 0),
            "{name}: the copy of the carried pair repeats behind the refusal"
        );
        world.later(1);
        let resumed = tick(&mut reopened, &mut world, vec![Command::Resume]);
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
        let restart = ActionKind::Restart {
            release: 1,
            digest: rebound.target,
        };
        let installed = tick(&mut reopened, &mut world, vec![rollback_of(rebound)]);
        let kinds: Vec<ActionKind> = (installed.admitted.iter())
            .map(|action| action.kind)
            .collect();
        assert_eq!(
            (admitted_pairs(&installed), kinds, installed.decisions),
            (vec![(1, 1)], vec![restart], vec![Decision::Accepted]),
            "{name}: behind the resume the same rollback installs"
        );
        assert_eq!(reopened.halt(), None, "{name}");
    }
}

#[test]
fn a_logged_restart_of_the_carried_release_toward_another_digest_refuses_the_rebuild_of_a_reopen() {
    let (replaced, mut world) = halted_on_the_first_rollback();
    let toward = |release: u64, digest: [u8; 32]| Action {
        kind: ActionKind::Restart { release, digest },
        ..logged(&world, 7, 3)
    };
    let retargeted = toward(1, OLD);
    let other = toward(2, OLD);
    let refusal = Err(RebuildError::Release(1));
    let beside = Err(RebuildError::Release(2));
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
        let rebuilt = reopened.rebuild([row], [], [], None, world.now_us);
        let restored = match expected {
            Ok(()) => vec![row],
            Err(_) => Vec::new(),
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
    let ahead = tick(&mut resumed, &mut world, vec![Command::Resume]);
    assert_eq!(
        (ahead.decisions, resumed.halt()),
        (vec![Decision::Accepted], None)
    );
    let rebuilt = resumed.rebuild([retargeted], [], [], None, world.now_us);
    assert_eq!(
        (rebuilt, unreleased_rows(&resumed)),
        (Ok(()), vec![retargeted]),
        "behind the resume the gate carries no release, and the row is restored"
    );
    let mut freed = Gate::succeeding(bounds(), &replaced);
    let ahead = tick(&mut freed, &mut world, vec![Command::Resume]);
    assert_eq!(
        (ahead.decisions, freed.halt()),
        (vec![Decision::Accepted], None)
    );
    let rebuilt = freed.rebuild([other], [], [], None, world.now_us);
    assert_eq!(
        (rebuilt, unreleased_rows(&freed)),
        (Ok(()), vec![other]),
        "behind the resume a row of another release id is restored"
    );
}

#[test]
fn a_later_rebuild_of_a_reopen_refuses_a_logged_restart_of_the_carried_release_toward_another_digest()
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
    let owed = |color: Color| {
        let member = Member {
            shard: shard(2),
            owner: host(4),
            complete: false,
        };
        Some(Members {
            release: 1,
            target: NEW,
            colors: vec![(color, vec![member])],
            canary: None,
        })
    };
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    let first = reopened.rebuild([kept], [], [], owed(A), world.now_us);
    assert_eq!(
        (first, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Ok(()), true, vec![kept]),
        "the first rebuild restores the row of the carried release toward its target"
    );
    assert_eq!(reopened.members(), owed(A));
    let second = reopened.rebuild([kept, carried(OLD)], [], [], None, world.now_us);
    assert_eq!(
        (second, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Err(RebuildError::Release(1)), false, vec![kept]),
        "a rebuilt gate holds the carried release's id to its target, and the refusal keeps the gate's rows"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    let uncovered = owed(Color(3));
    let third = reopened.rebuild([kept, carried(NEW)], [], [], uncovered, world.now_us);
    assert_eq!(
        (third, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Ok(()), true, vec![kept, carried(NEW)]),
        "a row of the carried release toward its target is restored beside the kept row"
    );
    assert_eq!(
        (reopened.members(), reopened.halt()),
        (owed(A), Some(Reason::Takeover)),
        "behind a success and a refusal the gate compares no record and keeps the first one and its halt"
    );
    let fourth = reopened.rebuild([kept, carried(NEW), beside], [], [], None, world.now_us);
    assert_eq!(
        (fourth, reopened.rebuilt(), unreleased_rows(&reopened)),
        (
            Err(RebuildError::Release(2)),
            false,
            vec![kept, carried(NEW)]
        ),
        "a row of another release id beside the carried release's rows refuses the rebuild and keeps the rows"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    let fifth = reopened.rebuild([kept, carried(NEW)], [], [], None, world.now_us);
    assert_eq!(
        (fifth, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Ok(()), true, vec![kept, carried(NEW)])
    );
    let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
    assert_eq!(
        (read(&copy), copy.decisions, copy.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the copy of the carried pair repeats over the restored rows"
    );
}

#[test]
fn a_record_of_the_carried_release_under_another_target_refuses_the_first_rebuild_of_a_reopen() {
    let (replaced, mut world) = halted_on_the_first_rollback();
    let record = |release: u64, target: [u8; 32]| {
        let member = Member {
            shard: shard(1),
            owner: host(1),
            complete: false,
        };
        Some(Members {
            release,
            target,
            colors: vec![(A, vec![member])],
            canary: None,
        })
    };
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    let refused = reopened.rebuild([], [], [], record(1, OLD), world.now_us);
    assert_eq!(
        (refused, reopened.rebuilt(), reopened.members()),
        (Err(RebuildError::Release(1)), false, None),
        "the carried release's id stays bound to its target"
    );
    let taken = reopened.rebuild([], [], [], record(1, NEW), world.now_us);
    assert_eq!(
        (taken, reopened.members()),
        (Ok(()), record(1, NEW)),
        "the record under the carried target is taken"
    );
    let later = reopened.rebuild([], [], [], record(1, OLD), world.now_us);
    assert_eq!(
        (later, reopened.members()),
        (Ok(()), record(1, NEW)),
        "a rebuilt gate takes no record, so a later one binds nothing"
    );
    let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
    assert_eq!(
        (read(&copy), copy.decisions, copy.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the copy of the carried pair repeats over the restored record"
    );
    let mut other = Gate::succeeding(bounds(), &replaced);
    let beside = other.rebuild([], [], [], record(2, OLD), world.now_us);
    assert_eq!(
        (beside, other.rebuilt(), other.members(), other.halt()),
        (
            Err(RebuildError::Release(2)),
            false,
            None,
            Some(Reason::Takeover)
        ),
        "a record of another release id beside the carried release refuses the first rebuild, and the carried halt stands"
    );
    assert_eq!(other.rebuild([], [], [], None, world.now_us), Ok(()));
    let copy = tick(&mut other, &mut world.clone(), vec![first_rollback()]);
    assert_eq!(
        (read(&copy), copy.decisions, copy.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the copy of the carried pair repeats behind the refused record"
    );
    let mut resumed = Gate::succeeding(bounds(), &replaced);
    let ahead = tick(&mut resumed, &mut world, vec![Command::Resume]);
    assert_eq!(
        (ahead.decisions, resumed.halt()),
        (vec![Decision::Accepted], None)
    );
    let taken = resumed.rebuild([], [], [], record(1, OLD), world.now_us);
    assert_eq!(
        (taken, resumed.members()),
        (Ok(()), record(1, OLD)),
        "behind the resume the gate carries no release, and the record is taken"
    );
}

#[test]
fn a_record_of_the_carried_release_with_a_member_outside_its_colors_refuses_the_first_rebuild_of_a_reopen()
 {
    let (replaced, mut world) = halted_on_the_first_rollback();
    let member = Member {
        shard: shard(1),
        owner: host(1),
        complete: false,
    };
    let record = |release: u64, colors: Vec<(Color, Vec<Member>)>| {
        Some(Members {
            release,
            target: NEW,
            colors,
            canary: None,
        })
    };
    let outside = Color(3);
    assert!(!release(1, NEW).colors.contains(&outside));
    let row = logged(&world, 7, 3);
    let moved = (host(2), MoveId::new([1; 16]));
    let held = &world.records[&shard(5)];
    let baseline = Kept {
        shard: held.shard,
        owner: held.owner,
        generation: held.generation,
        attempts: held.attempts,
        marked: false,
    };
    let committed = |gate: &Gate| {
        let moves: Vec<Host> = gate.host_moves().map(|moving| moving.host).collect();
        let kept: Vec<Kept> = gate.kept().collect();
        (unreleased_rows(gate), moves, kept, gate.members())
    };
    let nothing = (Vec::new(), Vec::new(), Vec::new(), None);
    let other_member = Member {
        shard: shard(3),
        owner: host(3),
        complete: false,
    };
    let uncovered = record(1, vec![(outside, vec![member])]);
    let mixed = record(1, vec![(A, vec![member]), (outside, vec![other_member])]);
    let mut reopened = Gate::succeeding(bounds(), &replaced);
    let refusals = [
        ("a member under an uncovered color alone", uncovered.clone()),
        ("a covered color beside an uncovered one", mixed),
    ];
    for (name, refused_record) in refusals {
        let refused = reopened.rebuild([row], [moved], [baseline], refused_record, world.now_us);
        assert_eq!(
            (refused, reopened.rebuilt()),
            (Err(RebuildError::Release(1)), false),
            "{name}: the carried release's id stays bound to its descriptor's colors"
        );
        assert_eq!(
            committed(&reopened),
            nothing,
            "{name}: the refusal commits no row, move, kept owner or record"
        );
        let flight = reopened.flight(&world.observation());
        assert!(
            !flight.hosts.contains(&row.host) && !flight.hosts.contains(&moved.0),
            "{name}: the refused row and move hold no host in the gate's flight"
        );
        assert_eq!(reopened.halt(), Some(Reason::Takeover), "{name}");
    }
    let corrected = record(1, vec![(A, vec![member])]);
    let taken = reopened.rebuild([], [], [], corrected.clone(), world.now_us);
    assert_eq!(
        (taken, reopened.rebuilt(), reopened.members()),
        (Ok(()), true, corrected.clone()),
        "the refused rebuild seeded nothing, so the gate's first rebuild takes the corrected record"
    );
    let later = reopened.rebuild([], [], [], uncovered.clone(), world.now_us);
    assert_eq!(
        (later, reopened.rebuilt(), reopened.members()),
        (Ok(()), true, corrected),
        "a seeded gate takes no record, so the uncovered one binds nothing behind the first rebuild"
    );
    let copy = tick(&mut reopened, &mut world, vec![first_rollback()]);
    assert_eq!(
        (read(&copy), copy.decisions, copy.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "the copy of the carried pair repeats over the corrected record"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
    let mut emptied = Gate::succeeding(bounds(), &replaced);
    let listed = record(1, vec![(A, vec![member]), (outside, Vec::new())]);
    let taken = emptied.rebuild([], [], [], listed, world.now_us);
    assert_eq!(
        (taken, emptied.members()),
        (Ok(()), record(1, vec![(A, vec![member])])),
        "a color with no member binds nothing"
    );
    let mut other = Gate::succeeding(bounds(), &replaced);
    let foreign = record(2, vec![(A, vec![member])]);
    let beside = other.rebuild([], [], [], foreign, world.now_us);
    assert_eq!(
        (beside, other.rebuilt(), other.members(), other.halt()),
        (
            Err(RebuildError::Release(2)),
            false,
            None,
            Some(Reason::Takeover)
        ),
        "a record of another release id is refused beside the carried release, under covered colors too"
    );
    let mut resumed = Gate::succeeding(bounds(), &replaced);
    let ahead = tick(&mut resumed, &mut world, vec![Command::Resume]);
    assert_eq!(
        (ahead.decisions, resumed.halt()),
        (vec![Decision::Accepted], None)
    );
    let taken = resumed.rebuild([], [], [], uncovered.clone(), world.now_us);
    assert_eq!(
        (taken, resumed.members()),
        (Ok(()), uncovered),
        "behind the resume the gate carries no release, and the record is taken"
    );
}

#[test]
fn the_gate_of_a_second_reopen_carries_the_pair_that_the_gate_it_replaces_carried() {
    let deadline = 1_000_000_000;
    let granted = |color: Color| Command::Rollback {
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: NEW,
            until_us: deadline,
        },
        release: release(1, NEW),
    };
    let rows = [
        ("the first reopen's gate is left unrebuilt", false),
        ("the first reopen's gate is rebuilt and reads halted", true),
    ];
    for (name, read_halted) in rows {
        let mut world = solo();
        let mut replaced = gate();
        let installed = tick(&mut replaced, &mut world, vec![granted(A)]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{name}");
        world.later(1);
        take(&mut world, 2);
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), TAKEOVER, "{name}");
        world.later(1);
        let mut first = Gate::succeeding(bounds(), &replaced);
        if read_halted {
            first.rebuild([], [], [], None, world.now_us).unwrap();
            let behind = tick(&mut first, &mut world, Vec::new());
            assert_eq!(read(&behind), TAKEOVER, "{name}");
            world.later(1);
        }
        let mut second = Gate::succeeding(bounds(), &first);
        second.rebuild([], [], [], None, world.now_us).unwrap();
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
        let copy = tick(&mut second, &mut world, vec![granted(A)]);
        assert_eq!(
            (read(&copy), copy.decisions, copy.admitted.len()),
            (TAKEOVER, vec![Decision::Accepted], 0),
            "{name}: the copy of the carried pair, under its own deadline, repeats on the second reopen's gate"
        );
    }
}

#[test]
fn a_second_reopen_rebuilt_from_the_first_reopen_s_export_answers_a_renewed_rollback_as_that_gate_does()
 {
    let (replaced, mut world) = halted_on_the_first_rollback();
    let row = logged(&world, 7, 3);
    let mut first = Gate::succeeding(bounds(), &replaced);
    assert_eq!(first.rebuild([row], [], [], None, world.now_us), Ok(()));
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
    let kept: Vec<Kept> = first.kept().collect();
    let members = first.members();
    assert_eq!(
        members.as_ref().map(|owed| owed.release),
        Some(1),
        "the export names the carried release, whose canary the abandon ended"
    );
    let mut second = Gate::succeeding(bounds(), &first);
    let rebuilt = second.rebuild(log, moves, kept, members.clone(), world.now_us);
    assert_eq!((rebuilt, second.members()), (Ok(()), members));
    world.later(1);
    let renewed = Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: u64::MAX - 1,
        },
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
    reopened.rebuild([], [], [], None, world.now_us).unwrap();
    let listed = tick(&mut reopened, &mut world, Vec::new());
    assert_eq!(read(&listed), TAKEOVER);
    world.later(1);
    world.omitted.extend(&extra);
    let over = tick(&mut reopened, &mut world, vec![Command::Resume]);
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
    assert_eq!(reopened.rebuild([row], [], [], None, world.now_us), Ok(()));
    let refused = reopened.rebuild([changed], [], [], None, world.now_us);
    assert_eq!(
        (refused, reopened.rebuilt(), unreleased_rows(&reopened)),
        (Err(RebuildError::Conflict(row.id)), false, vec![row]),
        "the identity check answers ahead of the release check and keeps the gate's rows"
    );
    assert_eq!(reopened.halt(), Some(Reason::Takeover));
}

#[test]
fn a_copy_of_a_rollback_under_an_authorization_that_a_renewal_replaced_installs_nothing() {
    let rollback = |until_us: u64| Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us,
        },
        release: release(1, NEW),
    };
    let granted = |gate: &Gate| gate.installed().map(|(_, held)| held.until_us);
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![rollback(1_000_000)]);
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
    let copied = tick(&mut gate, &mut world, vec![rollback(1_000_000)]);
    assert_eq!(copied.decisions, [Decision::Accepted]);
    assert_eq!(read(&copied), TAKEOVER, "the copy leaves the newer halt");
    assert_eq!(
        granted(&gate),
        Some(2_000_000),
        "and the renewed authorization"
    );

    let mut reopened = Gate::succeeding(bounds(), &gate);
    reopened.rebuild([], [], [], None, world.now_us).unwrap();
    world.later(1);
    let carried = tick(&mut reopened, &mut world, vec![rollback(1_000_000)]);
    assert_eq!(carried.decisions, [Decision::Accepted]);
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
        "a renewal with a later expiry installs"
    );
}
