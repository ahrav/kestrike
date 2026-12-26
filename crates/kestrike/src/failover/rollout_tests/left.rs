use super::abandoned::{
    abandoned_handoff, cancel_resumed, owner_recovering_past_the_tenure, record_past_the_tenure,
};
use super::handover::successor;
use super::rules::handoff;
use super::*;
use crate::failover::zone_loop::directory::MAX_HOSTS;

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

fn only_color_a(id: u64) -> Command {
    let mut only = release(id, NEW);
    only.colors = vec![A];
    start(A, only)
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
    record_past_the_tenure(&mut world, &canary);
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
fn the_wave_restarts_the_shard_of_a_row_that_left_under_another_identity() {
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
    let copies = tick(&mut gate, &mut world, vec![only_color_a(1), abandon]);
    assert_eq!(
        copies.decisions,
        [Decision::Accepted, Decision::Refused(Reason::Unknown)]
    );
    let again = copies.admitted[0];
    assert_eq!((again.host, again.shard.0), (second.host, second.shard.0));
    assert_eq!(again.shard.2, second.shard.2 + 1);
    assert_ne!(again.id, second.id);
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
fn a_handover_leaves_out_an_ended_row_that_owes_no_spacing_and_keeps_one_that_owes() {
    let spacing = 500;
    let bounds = Bounds::new(2, 2, 10, 10_000, 5_000, 100, spacing, u64::MAX).unwrap();
    let mut world = World::new();
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], None, 0).unwrap();
    world.later(spacing);
    let command = handoff(&world, 1, 7);
    let free = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    let logged = super::rules::logged_transfer(&world, 9, 2);
    gate.rebuild([logged], [], None, world.now_us).unwrap();
    let owing = gate.unreleased().find(|row| row.id == logged.id).copied();
    let owing = owing.expect("the rebuild restores the logged row");
    world.later(1);
    let abandons = [free, owing].map(|row| Command::Abandon { id: row.id });
    let ended = tick(&mut gate, &mut world, abandons.to_vec());
    assert_eq!(ended.decisions, [Decision::Accepted; 2]);
    for row in [&free, &owing] {
        cancel_resumed(&mut world, row);
    }
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    for row in [&free, &owing] {
        record_past_the_tenure(&mut world, row);
    }
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    let ids = |gate: &Gate| -> Vec<ExitOperation> {
        let rows = gate.handover().abandoned();
        rows.iter().map(|row| row.id).collect()
    };
    assert_eq!(ids(&gate), [free.id, owing.id], "inside the spacing");

    let mut heir = Gate::new(bounds);
    heir.rebuild([], [], gate.handover(), world.now_us).unwrap();
    assert_eq!(ids(&heir), [owing.id]);
    let stamp = world.now_us;
    world.now_us = stamp + spacing - 1;
    tick(&mut heir, &mut world, Vec::new());
    assert_eq!(ids(&heir), [owing.id]);
    world.now_us = stamp + spacing;
    tick(&mut heir, &mut world, Vec::new());
    assert_eq!(ids(&heir), []);
}
