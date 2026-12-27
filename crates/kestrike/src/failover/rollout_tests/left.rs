use super::abandoned::{
    abandoned_handoff, cancel_resumed, owner_recovering_past_the_tenure, record_past_the_tenure,
};
use super::handover::successor;
use super::rules::{handoff, only_color_a};
use super::*;
use crate::failover::zone_loop::directory::MAX_HOSTS;
use crate::net::ownership::ShardGeneration;

fn id(n: usize) -> ExitOperation {
    let mut bytes = [0xB0; 16];
    bytes[..8].copy_from_slice(&(n as u64 + 1).to_be_bytes());
    ExitOperation::new(bytes).unwrap()
}

fn handoff_under(world: &World, at: u32, id: ExitOperation) -> Command {
    let record = &world.records[&shard(at)];
    Command::Handoff {
        id,
        shard: shard(at),
        generation: record.generation,
        attempts: record.attempts,
    }
}

fn abandon_on_admission(gate: &mut Gate, world: &mut World, first: usize, count: usize) {
    let commands: Vec<Command> = (first..first + count)
        .flat_map(|n| {
            [
                handoff_under(world, 1, id(n)),
                Command::Abandon { id: id(n) },
            ]
        })
        .collect();
    world.later(1);
    let outcome = tick(gate, world, commands);
    let accepted = |decision: &&Decision| **decision == Decision::Accepted;
    let admitted = |decision: &&Decision| matches!(decision, Decision::Admitted(_));
    assert_eq!(
        (
            outcome.decisions.iter().filter(admitted).count(),
            outcome.decisions.iter().filter(accepted).count(),
            outcome.admitted.len(),
        ),
        (count, count, 0)
    );
}

fn answer(gate: &mut Gate, world: &mut World, command: Command) -> (Decision, Option<Detail>) {
    world.later(1);
    let outcome = tick(gate, world, vec![command]);
    (outcome.decisions[0], outcome.details[0])
}

const RECEIPTS: (Decision, Option<Detail>) = (Decision::Refused(Reason::Receipts), None);
const MOVED: (Decision, Option<Detail>) = (Decision::Refused(Reason::Moved), None);
const UNKNOWN: (Decision, Option<Detail>) = (Decision::Refused(Reason::Unknown), None);

#[test]
fn the_fifth_gate_of_a_chain_that_abandoned_4096_handoffs_admits_once_a_tick_reads_their_tenure_over()
 {
    let mut world = World::new();
    let mut gate = gate();
    let each = MAX_HOSTS / 4;
    for link in 0..4 {
        if link > 0 {
            gate = successor(&gate, &world);
        }
        abandon_on_admission(&mut gate, &mut world, link * each, each);
        assert_eq!(gate.handover().abandoned().len(), (link + 1) * each);
    }
    let first = handoff_under(&world, 1, id(0));
    let further = handoff_under(&world, 1, id(MAX_HOSTS));
    assert_eq!(answer(&mut gate, &mut world, further.clone()), RECEIPTS);
    let mut fifth = successor(&gate, &world);
    assert_eq!(answer(&mut fifth, &mut world, further), RECEIPTS);
    let held = match answer(&mut fifth, &mut world, first.clone()) {
        (Decision::Admitted(held), Some(Detail::Receipt)) => held,
        other => panic!("the fifth gate answers a copy of the first handoff {other:?}"),
    };
    assert_eq!(held.id, id(0));
    assert_eq!(fifth.handover().abandoned().len(), MAX_HOSTS);

    record_past_the_tenure(&mut world, &held);
    let next = handoff_under(&world, 1, id(MAX_HOSTS));
    world.later(1);
    let outcome = tick(&mut fifth, &mut world, vec![next, first]);
    assert_eq!(outcome.admitted.len(), 1);
    let admitted = outcome.admitted[0];
    assert_eq!(
        (admitted.id, admitted.shard.2),
        (id(MAX_HOSTS), held.shard.2 + 1)
    );
    assert_eq!(
        outcome.decisions,
        [
            Decision::Admitted(admitted),
            Decision::Refused(Reason::Moved)
        ]
    );
    assert_eq!(fifth.handover().abandoned(), []);
}

#[test]
fn an_abandoned_row_leaves_on_the_tick_that_reads_its_tenure_over_and_its_copies_are_refused() {
    let (mut gate, mut world, action) = abandoned_handoff();
    let command = handoff(&world, 1, 7);
    let abandon = Command::Abandon { id: action.id };
    cancel_resumed(&mut world, &action);
    let receipt = (Decision::Admitted(action), Some(Detail::Receipt));
    assert_eq!(answer(&mut gate, &mut world, command.clone()), receipt);
    let accepted = (Decision::Accepted, None);
    assert_eq!(answer(&mut gate, &mut world, abandon.clone()), accepted);
    assert_eq!(gate.handover().abandoned(), [action]);

    record_past_the_tenure(&mut world, &action);
    assert_eq!(answer(&mut gate, &mut world, command), MOVED);
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
    assert_eq!(gate.handover().abandoned(), []);
    let present = handoff(&world, 1, 8);
    let (decision, detail) = answer(&mut gate, &mut world, present);
    let Decision::Admitted(next) = decision else {
        panic!("a handoff of the present tenure reads {decision:?}");
    };
    assert_eq!((next.shard.2, detail), (action.shard.2 + 1, None));
}

#[test]
fn a_handoff_under_the_id_of_a_row_that_left_is_a_new_command_and_an_abandon_of_that_id_ends_it() {
    let (mut gate, mut world, action) = abandoned_handoff();
    let abandon = Command::Abandon { id: action.id };
    cancel_resumed(&mut world, &action);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    let held = handoff_under(&world, 2, action.id);
    assert_eq!(answer(&mut gate, &mut world, held), UNKNOWN);
    record_past_the_tenure(&mut world, &action);
    assert_eq!(answer(&mut gate, &mut world, abandon.clone()), UNKNOWN);
    assert_eq!(gate.handover().abandoned(), []);

    let reused = handoff_under(&world, 1, action.id);
    let (decision, detail) = answer(&mut gate, &mut world, reused);
    let Decision::Admitted(again) = decision else {
        panic!("a handoff under the id of a row that left reads {decision:?}");
    };
    assert_eq!(
        (again.id, again.shard.2, detail),
        (action.id, action.shard.2 + 1, None)
    );
    let accepted = (Decision::Accepted, None);
    assert_eq!(answer(&mut gate, &mut world, abandon), accepted);
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn a_row_with_no_end_of_its_request_stays_past_its_tenure() {
    let (mut gate, mut world, action) = abandoned_handoff();
    let abandon = Command::Abandon { id: action.id };
    owner_recovering_past_the_tenure(&mut world, &action);
    for _ in 0..3 {
        let copy = answer(&mut gate, &mut world, abandon.clone());
        assert_eq!(copy, (Decision::Accepted, None));
        assert_eq!(gate.handover().abandoned(), [action]);
    }
    world.entry(1).serving = Some(Serving::Serving);
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
}

#[test]
fn a_row_stays_on_a_tick_that_lists_its_shard_and_holds_no_record_of_it() {
    let (mut gate, mut world, action) = abandoned_handoff();
    let abandon = Command::Abandon { id: action.id };
    cancel_resumed(&mut world, &action);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    record_past_the_tenure(&mut world, &action);
    world.unread.push(shard(1));
    for _ in 0..2 {
        let copy = answer(&mut gate, &mut world, abandon.clone());
        assert_eq!(copy, (Decision::Accepted, None));
    }
    world.unread.clear();
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
}

#[test]
fn a_later_rebuild_whose_log_names_a_row_that_left_restores_it_and_no_copy_of_it_leaves() {
    let (mut gate, mut world, action) = abandoned_handoff();
    let abandon = Command::Abandon { id: action.id };
    cancel_resumed(&mut world, &action);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    record_past_the_tenure(&mut world, &action);
    assert_eq!(answer(&mut gate, &mut world, abandon.clone()), UNKNOWN);
    assert_eq!(gate.rebuild([action], [], None, world.now_us), Ok(()));
    let restored: Vec<ExitOperation> = gate.unreleased().map(|row| row.id).collect();
    assert_eq!(restored, [action.id]);
    world.later(1);
    let observation = world.observation();
    gate.tick(&observation, Vec::new());
    assert_eq!(
        gate.deliverable(action.id, &observation),
        Err(Reason::Moved)
    );
    assert_eq!(
        answer(&mut gate, &mut world, abandon.clone()),
        (Decision::Accepted, None)
    );
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
}

#[test]
fn a_row_stays_one_spacing_behind_its_admission() {
    let spacing = 500;
    let mut world = World::new();
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, spacing, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    world.later(spacing);
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command.clone()]).admitted[0];
    world.later(20);
    let abandon = Command::Abandon { id: action.id };
    tick(&mut gate, &mut world, vec![abandon]);
    record_past_the_tenure(&mut world, &action);
    let receipt = Decision::Admitted(action);
    world.now_us = action.admitted_us + spacing - 1;
    let inside = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(inside.decisions, [receipt]);
    world.now_us = action.admitted_us + spacing;
    let behind = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(behind.decisions, [Decision::Refused(Reason::Moved)]);
}

#[test]
fn an_abandoned_canary_stays_until_another_release_is_installed() {
    let mut world = solo();
    let mut gate = gate();
    let canary = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(20);
    let abandon = Command::Abandon { id: canary.id };
    tick(&mut gate, &mut world, vec![abandon.clone()]);
    cancel_resumed(&mut world, &canary);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    let record = world.records.get_mut(&canary.shard.0).unwrap();
    record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
    let record = *record;
    world.entries.insert(record.shard, serving_entry(&record));
    for _ in 0..3 {
        let copy = answer(&mut gate, &mut world, abandon.clone());
        assert_eq!(copy, (Decision::Accepted, None));
        assert_eq!(gate.handover().abandoned().len(), 1);
        assert_eq!(gate.unreleased().count(), 0, "release 1 admits no action");
    }
    let other = answer(&mut gate, &mut world, only_color_a(2));
    assert_eq!(other, (Decision::Accepted, None));
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
}

#[test]
fn the_wave_restarts_an_abandoned_restart_s_shard_under_another_identity_and_its_row_leaves_with_its_release()
 {
    let mut world = solo();
    let mut gate = gate();
    let canary = tick(&mut gate, &mut world, vec![only_color_a(1)]).admitted[0];
    world.later(20);
    world.complete(&canary);
    let second = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((second.host.get(), second.shard.0.get()), (1, 5));
    world.later(20);
    let abandon = Command::Abandon { id: second.id };
    tick(&mut gate, &mut world, vec![abandon.clone()]);
    cancel_resumed(&mut world, &second);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    record_past_the_tenure(&mut world, &second);
    world.later(20);
    let copies = tick(
        &mut gate,
        &mut world,
        vec![only_color_a(1), abandon.clone()],
    );
    assert_eq!(
        copies.decisions,
        [Decision::Accepted, Decision::Accepted],
        "the row holds its host's slot at its generation while its release is installed"
    );
    let again = copies.admitted[0];
    assert_eq!((again.host, again.shard.0), (second.host, second.shard.0));
    assert_eq!(again.shard.2, second.shard.2 + 1);
    assert_ne!(again.id, second.id);
    world.later(20);
    world.complete(&again);
    tick(&mut gate, &mut world, Vec::new());
    let other = answer(&mut gate, &mut world, only_color_a(2));
    assert_eq!(other, (Decision::Accepted, None));
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
}

#[test]
fn a_row_of_a_removed_shard_leaves_behind_the_accepted_removal() {
    let (mut gate, mut world, action) = abandoned_handoff();
    let command = handoff(&world, 1, 7);
    let abandon = Command::Abandon { id: action.id };
    cancel_resumed(&mut world, &action);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    world.records.remove(&shard(1));
    world.entries.remove(&shard(1));
    for _ in 0..2 {
        let copy = answer(&mut gate, &mut world, abandon.clone());
        assert_eq!(copy, (Decision::Accepted, None), "the view omits the shard");
    }
    let removed = Command::Removed {
        shard: shard(1),
        directory: world.directory,
    };
    assert_eq!(
        answer(&mut gate, &mut world, removed),
        (Decision::Accepted, None)
    );
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
    assert_eq!(answer(&mut gate, &mut world, command), MOVED);
}

#[test]
fn a_replaced_row_leaves_with_the_abandoned_retry_that_stood_for_it() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let parent = tick(&mut gate, &mut world, vec![command.clone()]).admitted[0];
    world.later(1);
    world.entry(1).exit = exit(parent.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut gate, &mut world, Vec::new()).admitted[0];
    assert_eq!((retry.retry, retry.shard), (1, parent.shard));
    world.later(20);
    let abandon = Command::Abandon { id: parent.id };
    tick(&mut gate, &mut world, vec![abandon]);
    cancel_resumed(&mut world, &retry);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    let rows = |gate: &Gate| {
        let record = gate.handover();
        (record.replaced().len(), record.abandoned().len())
    };
    assert_eq!(rows(&gate), (1, 1));
    record_past_the_tenure(&mut world, &retry);
    assert_eq!(answer(&mut gate, &mut world, command), MOVED);
    assert_eq!(rows(&gate), (0, 0));
}

#[test]
fn a_successor_takes_an_ended_row_with_a_log_that_names_it_and_drops_it_one_spacing_behind_its_rebuild()
 {
    let spacing = 500;
    let bounds = Bounds::new(2, 2, 10, 10_000, 5_000, 100, spacing, u64::MAX).unwrap();
    let mut world = World::new();
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], None, 0).unwrap();
    world.later(spacing);
    let command = handoff(&world, 1, 7);
    let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    let abandon = Command::Abandon { id: action.id };
    tick(&mut gate, &mut world, vec![abandon]);
    cancel_resumed(&mut world, &action);
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    record_past_the_tenure(&mut world, &action);
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    let ids = |gate: &Gate| -> Vec<ExitOperation> {
        let rows = gate.handover().abandoned();
        rows.iter().map(|row| row.id).collect()
    };
    assert_eq!(ids(&gate), [action.id], "inside the spacing");

    let mut heir = Gate::new(bounds);
    let rebuilt = heir.rebuild([action], [], gate.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()), "the log repeats a row of the record");
    assert_eq!(ids(&heir), [action.id]);
    let stamp = world.now_us;
    world.now_us = stamp + spacing - 1;
    tick(&mut heir, &mut world, Vec::new());
    assert_eq!(ids(&heir), [action.id]);
    world.now_us = stamp + spacing;
    tick(&mut heir, &mut world, Vec::new());
    assert_eq!(ids(&heir), []);
}

#[test]
fn a_replaced_row_under_a_later_stamp_keeps_its_pair_until_its_own_spacing_has_passed() {
    let spacing = 500;
    let bounds = Bounds::new(2, 2, 10, 10_000, 5_000, 100, spacing, u64::MAX).unwrap();
    let mut world = World::new();
    let parent = super::rules::logged_transfer(&world, 7, 1);
    let retry = Action {
        id: super::super::gate::retry_identity(parent.id, 1),
        retry: 1,
        ..parent
    };
    let mut gate = Gate::new(bounds);
    let stamp = world.now_us;
    gate.rebuild([retry], [], None, stamp).unwrap();
    world.later(1);
    let abandon = Command::Abandon { id: retry.id };
    let ended = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    record_past_the_tenure(&mut world, &retry);
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    let later = stamp + spacing - 10;
    assert_eq!(gate.rebuild([parent], [], None, later), Ok(()));
    assert_eq!(gate.handover().replaced().len(), 1);
    world.now_us = stamp + spacing;
    let fifth = handoff(&world, 5, 9);
    let inside = tick(&mut gate, &mut world, vec![fifth.clone()]);
    assert_eq!(inside.decisions, [Decision::Refused(Reason::Spacing)]);
    assert_eq!(gate.handover().replaced().len(), 1);
    world.now_us = later + spacing;
    let behind = tick(&mut gate, &mut world, vec![fifth]);
    assert_eq!(behind.admitted.len(), 1);
    let rows = gate.handover();
    assert_eq!((rows.replaced().len(), rows.abandoned().len()), (0, 0));
}

#[test]
fn a_row_stays_while_a_held_report_shows_its_cancel_request_in_progress_at_its_tenure() {
    let (mut gate, mut world, action) = abandoned_handoff();
    let abandon = Command::Abandon { id: action.id };
    let received = exit(cancel_identity(action.id), ExitStatus::Received);
    world.entry(1).exit = received;
    let left = world.entries[&shard(1)];
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    record.owner = host(3);
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
    world.departed.push((host(1), left));
    for _ in 0..2 {
        let copy = answer(&mut gate, &mut world, abandon.clone());
        assert_eq!(copy, (Decision::Accepted, None));
        let flight = gate.flight(&world.observation());
        assert_eq!((flight.hosts, flight.transfers), (vec![host(1)], 0));
    }
    world.departed.clear();
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
    let flight = gate.flight(&world.observation());
    assert_eq!((flight.hosts, flight.transfers), (vec![], 0));
}

#[test]
fn an_abandoned_restart_keeps_its_finished_host_s_slot_until_the_record_leaves_its_generation() {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut gate = super::rules::gate_with(2, 2);
    let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted;
    world.later(20);
    world.complete(&canary[0]);
    let fifth = tick(&mut gate, &mut world, Vec::new()).admitted;
    world.later(1);
    let second = tick(&mut gate, &mut world, Vec::new()).admitted;
    world.later(20);
    world.complete(&fifth[0]);
    tick(&mut gate, &mut world, Vec::new());
    world.later(20);
    world.complete(&second[0]);
    let mut gained = world.records[&shard(3)];
    gained.owner = host(1);
    gained.standby = Some(host(4));
    gained.generation = ShardGeneration::new(gained.generation.get() + 1).unwrap();
    gained.attempts = 1;
    world.put(gained);
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    let third = tick(&mut gate, &mut world, vec![Command::Resume]).admitted[0];
    assert_eq!((third.host.get(), third.shard.0.get()), (1, 3));
    world.later(1);
    let abandon = Command::Abandon { id: third.id };
    tick(&mut gate, &mut world, vec![abandon.clone()]);
    cancel_resumed(&mut world, &third);
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    let slotted = |gate: &Gate, world: &mut World| {
        let observation = world.observation();
        let owned = observation.shards.iter().filter_map(|fact| fact.record);
        gate.slotted(host(1), A, owned.filter(|record| record.owner == host(1)))
    };
    assert!(
        slotted(&gate, &mut world),
        "the abandoned restart holds the slot"
    );
    record_past_the_tenure(&mut world, &third);
    world.unenrolled.push(shard(3));
    for _ in 0..2 {
        let copy = answer(&mut gate, &mut world, abandon.clone());
        assert_eq!(copy, (Decision::Accepted, None), "an attempt bump");
        assert!(slotted(&gate, &mut world), "an attempt bump");
    }
    let record = world.records.get_mut(&shard(3)).unwrap();
    record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
    let record = *record;
    world.entries.insert(shard(3), serving_entry(&record));
    assert_eq!(answer(&mut gate, &mut world, abandon), UNKNOWN);
}
