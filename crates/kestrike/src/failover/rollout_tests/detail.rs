//! What a tick's outcome carries beside its decisions: the first fact behind a handoff the admission checks refuse
//! `Busy`, the mark of a handoff answered from its receipt, and the tick's time.

use super::host_move::ownerless;
use super::rules::{gate_with, handoff, logged, logged_transfer};
use super::*;
use crate::failover::standbys::MAX_SLOTS;

/// Host 4 owns no shard when its move is recorded, then reads as the owner of shard 2 with an active roll on that
/// shard's entry, which an idle gate records on the tick that reads it. The checks read the move ahead of the
/// report, so the handoff of shard 2 carries the move under its identity, and the roll once the move has ended.
#[test]
fn a_handoff_whose_owner_stands_under_a_move_carries_that_move_ahead_of_its_report_s_roll() {
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let id = MoveId::new([0x4D; 16]);
    let moving = Command::HostMove { host: host(4), id };
    let recorded = tick(&mut gate, &mut world, vec![moving]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    assert_eq!(recorded.details, [None]);
    world.later(1);
    let taken = world.records.get_mut(&shard(2)).unwrap();
    taken.owner = host(4);
    taken.standby = Some(host(2));
    world.entry(2).roll_active = Some(true);
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    let command = handoff(&world, 2, 7);
    let busy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    let moved = Detail::Move { host: host(4), id };
    assert_eq!(busy.details, [Some(moved)]);
    world.later(1);
    let ended = Command::HostMoved { host: host(4), id };
    let commands = vec![ended, handoff(&world, 2, 8)];
    let rolling = tick(&mut gate, &mut world, commands);
    let refused = Decision::Refused(Reason::Busy);
    assert_eq!(rolling.decisions, [Decision::Accepted, refused]);
    let roll = Detail::Roll {
        host: host(4),
        shard: shard(2),
        fresh: true,
    };
    assert_eq!(rolling.details, [None, Some(roll)]);
}

/// Hosts 3 and 4 own no shard when their moves are recorded, each under its own identity. Then host 3 reads as the
/// owner of shard 5 and host 4 as the owner of shard 2. A handoff of each shard carries the move of its own owner
/// host: the first carries no move of host 4 and the second none of host 3.
#[test]
fn a_handoff_carries_the_move_of_its_own_owner_host_where_two_moves_stand() {
    let mut world = ownerless();
    world.records.remove(&shard(3));
    let mut gate = gate_with(2, 2);
    let ids = [0x3D, 0x4D].map(|byte| MoveId::new([byte; 16]));
    let third = Command::HostMove {
        host: host(3),
        id: ids[0],
    };
    let fourth = Command::HostMove {
        host: host(4),
        id: ids[1],
    };
    let recorded = tick(&mut gate, &mut world, vec![third, fourth]);
    assert_eq!(recorded.decisions, [Decision::Accepted; 2]);
    world.later(1);
    for (at, owner, standby) in [(5, 3, 1), (2, 4, 2)] {
        let taken = world.records.get_mut(&shard(at)).unwrap();
        taken.owner = host(owner);
        taken.standby = Some(host(standby));
    }
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    let commands = vec![handoff(&world, 5, 7), handoff(&world, 2, 8)];
    let busy = tick(&mut gate, &mut world, commands);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy); 2]);
    let moved = [(3, ids[0]), (4, ids[1])].map(|(number, id)| {
        let host = host(number);
        Some(Detail::Move { host, id })
    });
    assert_eq!(busy.details, moved);
}

/// Host 1 owns shards 1 and 5, and its report lists the entry of shard 1 first. A handoff of shard 5 carries the
/// first entry that shows an exit in progress or an active roll: the exit ahead of the roll on one entry, an exit
/// that has ended as no exit, and the report's `fresh` flag as the view holds it, beside an exit and beside a roll.
#[test]
fn a_handoff_whose_owner_reports_an_exit_or_a_roll_carries_the_first_such_entry_and_its_freshness()
{
    type Spoil = fn(&mut World);
    let draining = Exit {
        operation: operation(9),
        status: ExitStatus::Draining,
    };
    let roll = |at: u32, fresh: bool| Detail::Roll {
        host: host(1),
        shard: shard(at),
        fresh,
    };
    let exiting = |at: u32, fresh: bool| Detail::Exit {
        host: host(1),
        shard: shard(at),
        exit: draining,
        fresh,
    };
    let cases: [(&str, Spoil, Detail); 6] = [
        (
            "an active roll on shard 5 alone, the report's second entry",
            |world| world.entry(5).roll_active = Some(true),
            roll(5, true),
        ),
        (
            "an exit that has ended and an active roll on shard 1",
            |world| {
                world.entry(1).exit = exit(operation(9), ExitStatus::Exited);
                world.entry(1).roll_active = Some(true);
            },
            roll(1, true),
        ),
        (
            "an exit in progress and an active roll on shard 1",
            |world| {
                world.entry(1).exit = exit(operation(9), ExitStatus::Draining);
                world.entry(1).roll_active = Some(true);
            },
            exiting(1, true),
        ),
        (
            "an active roll on shard 1 ahead of an exit in progress on shard 5",
            |world| {
                world.entry(1).roll_active = Some(true);
                world.entry(5).exit = exit(operation(9), ExitStatus::Draining);
            },
            roll(1, true),
        ),
        (
            "an exit in progress on shard 5 in a report that is stale",
            |world| {
                world.entry(5).exit = exit(operation(9), ExitStatus::Draining);
                world.hosts.get_mut(&host(1)).unwrap().fresh = false;
            },
            exiting(5, false),
        ),
        (
            "an active roll on shard 5 in a report that is stale",
            |world| {
                world.entry(5).roll_active = Some(true);
                world.hosts.get_mut(&host(1)).unwrap().fresh = false;
            },
            roll(5, false),
        ),
    ];
    for (name, spoil, fact) in cases {
        let mut world = World::new();
        let mut gate = gate_with(2, 2);
        spoil(&mut world);
        let command = handoff(&world, 5, 7);
        let busy = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)], "{name}");
        assert_eq!(busy.details, [Some(fact)], "{name}");
    }
}

/// Host 1 holds the unreleased handoff of shard 1 and reports that action's exit in progress. The checks read the
/// report ahead of the gate's own actions, so a handoff of shard 5, which host 1 also owns, carries the exit the
/// report shows and not the action.
#[test]
fn a_handoff_whose_owner_reports_the_exit_of_its_unreleased_action_carries_the_reported_exit() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    world.entry(1).exit = exit(operation(7), ExitStatus::Draining);
    let command = handoff(&world, 5, 8);
    let busy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    assert_eq!(gate.unreleased().count(), 1);
    let draining = Exit {
        operation: operation(7),
        status: ExitStatus::Draining,
    };
    let reported = Detail::Exit {
        host: host(1),
        shard: shard(1),
        exit: draining,
        fresh: true,
    };
    assert_eq!(busy.details, [Some(reported)]);
}

/// Host 1's entry of shard 1 shows an exit that has ended and a roll flag that reads false, and its entry of shard
/// 5 the same flag. Neither is an exit in progress or an active roll, so the handoff of shard 5 is admitted with no
/// detail beside it.
#[test]
fn a_handoff_whose_owner_reports_an_ended_exit_and_a_roll_flag_that_reads_false_is_admitted() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    world.entry(1).exit = exit(operation(9), ExitStatus::Exited);
    world.entry(1).roll_active = Some(false);
    world.entry(5).roll_active = Some(false);
    let command = handoff(&world, 5, 7);
    let idle = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&idle), [(1, 5)]);
    assert_eq!(idle.decisions, [Decision::Admitted(idle.admitted[0])]);
    assert_eq!(idle.details, [None]);
}

/// A rebuilt gate holds two unreleased transfers: the earlier row moves shard 2 onto host 4, and the later row
/// moves shard 1 off host 1. A handoff of shard 5 has host 1 as its owner and host 4 as its target, so one action
/// stands on each. The checks read the owner host ahead of the target, so the handoff carries the later row, on
/// host 1, and not the first row that holds either host.
#[test]
fn a_handoff_whose_owner_and_target_each_hold_an_unreleased_action_carries_the_owner_host_s() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let rows = [logged_transfer(&world, 7, 2), logged_transfer(&world, 8, 1)];
    gate.rebuild(rows, [], [], None, world.now_us).unwrap();
    let held: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(held, [operation(7), operation(8)]);
    world.later(1);
    let command = handoff(&world, 5, 9);
    let busy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    let owner = Detail::Unreleased {
        host: host(1),
        id: operation(8),
    };
    assert_eq!(busy.details, [Some(owner)]);
}

/// A rebuilt gate holds two unreleased transfers that both stand on host 1: one moves shard 1 off it and the other
/// moves shard 3 onto it. A handoff of shard 5, which host 1 also owns, carries the older of the two rows, the
/// first the gate holds, whichever of the two roles that row gives host 1.
#[test]
fn a_handoff_whose_owner_host_holds_two_unreleased_actions_carries_the_older() {
    for (older, newer) in [(1, 3), (3, 1)] {
        let mut world = World::new();
        let mut gate = gate_with(2, 2);
        let rows = [
            logged_transfer(&world, 7, older),
            logged_transfer(&world, 8, newer),
        ];
        gate.rebuild(rows, [], [], None, world.now_us).unwrap();
        let held: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(held, [operation(7), operation(8)]);
        world.later(1);
        let command = handoff(&world, 5, 9);
        let busy = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
        let first = Detail::Unreleased {
            host: host(1),
            id: operation(7),
        };
        assert_eq!(busy.details, [Some(first)], "shard {older} first");
    }
}

/// The gate keeps 50 microseconds between two actions on one host, and host 1 holds the unreleased handoff of
/// shard 1, admitted one microsecond ago. A handoff of shard 5, which host 1 also owns, meets both refusals. The
/// checks read the facts behind `Busy` ahead of the spacing, so it is refused `Busy` with the unreleased action.
/// Once an `Abandon` has released that action, the spacing alone stands, and its refusal carries no detail.
#[test]
fn a_handoff_inside_the_spacing_of_a_busy_owner_host_is_refused_busy_with_its_fact() {
    let mut world = World::new();
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 50).unwrap());
    gate.rebuild([], [], [], None, 0).unwrap();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.later(1);
    let command = handoff(&world, 5, 8);
    let busy = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(busy.decisions, [Decision::Refused(Reason::Busy)]);
    let unreleased = Detail::Unreleased {
        host: host(1),
        id: operation(7),
    };
    assert_eq!(busy.details, [Some(unreleased)]);
    world.later(1);
    let abandon = Command::Abandon { id: operation(7) };
    let commands = vec![abandon, handoff(&world, 5, 9)];
    let spaced = tick(&mut gate, &mut world, commands);
    let refused = Decision::Refused(Reason::Spacing);
    assert_eq!(spaced.decisions, [Decision::Accepted, refused]);
    assert_eq!(spaced.details, [None, None]);
}

/// A detail stands beside a handoff that the admission checks refuse `Busy` and beside a handoff answered from its
/// receipt, and beside no other decision. A handoff whose target stands under a move is refused `HostMove` ahead
/// of those checks, a copy of the standing `HostMove` is answered `Accepted` by the lookup, a `HostMove` refused
/// `Busy` for a transfer onto its host is another command, and an id the gate holds for another shard's handoff
/// is refused `Unknown` by the lookup.
#[test]
fn only_a_busy_handoff_and_a_receipt_carry_a_detail() {
    let id = MoveId::new([0x4D; 16]);
    let moving = Command::HostMove { host: host(4), id };
    let mut world = ownerless();
    assert_eq!(world.records[&shard(5)].standby, Some(host(4)));
    let mut gate = gate_with(2, 2);
    let commands = vec![moving.clone(), moving.clone(), handoff(&world, 5, 7)];
    let onto = tick(&mut gate, &mut world, commands);
    let accepted = Decision::Accepted;
    let moved = Decision::Refused(Reason::HostMove);
    assert_eq!(onto.decisions, [accepted, accepted, moved]);
    assert_eq!(onto.details, [None; 3]);
    let mut world = ownerless();
    let mut gate = gate_with(2, 2);
    let commands = vec![handoff(&world, 5, 7), moving, handoff(&world, 1, 7)];
    let held = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&held), [(1, 5)]);
    let refusals = [
        Decision::Refused(Reason::Busy),
        Decision::Refused(Reason::Unknown),
    ];
    assert_eq!(held.decisions[1..], refusals);
    assert_eq!(held.details, [None; 3]);
}

/// Each outcome holds the time of its own tick: a tick holds the time of the view it read, and a tick that formed
/// no view holds the time it was given beside no decision and no detail. A gate that is not rebuilt holds the zone
/// from its first tick, and each of its outcomes still holds its own tick's time and not the time the hold began.
#[test]
fn each_outcome_holds_the_time_of_its_own_tick_and_an_unobserved_one_no_detail() {
    for (rebuilt, mut gate) in [(true, gate()), (false, Gate::new(bounds()))] {
        let mut world = World::new();
        let first = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(first.now_us, 1_000);
        world.later(7);
        let later = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(later.now_us, 1_007);
        let unobserved = gate.unobserved(1_019);
        assert_eq!(unobserved.now_us, 1_019);
        assert_eq!(unobserved.decisions, []);
        assert_eq!(unobserved.details, []);
        let waits = |outcome: &TickOutcome| outcome.reason == Some(Reason::Rebuilding);
        let held = [&first, &later, &unobserved].map(waits);
        assert_eq!(held, [!rebuilt; 3]);
    }
}

/// Three copies of one handoff in one tick read one decision three times. The first is the admission and carries
/// no mark, and each copy behind it is answered from the row the first left and is marked a receipt.
#[test]
fn three_copies_of_one_handoff_in_a_tick_read_one_admission_and_two_receipts() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 2, 7);
    let commands = vec![command.clone(), command.clone(), command];
    let outcome = tick(&mut gate, &mut world, commands);
    assert_eq!(admitted_pairs(&outcome), [(2, 2)]);
    let action = outcome.admitted[0];
    assert_eq!(outcome.decisions, [Decision::Admitted(action); 3]);
    let receipt = Some(Detail::Receipt);
    assert_eq!(outcome.details, [None, receipt, receipt]);
}

/// The gate admits `MAX_HOSTS` handoffs of shard 1, each abandoned on the tick that admits it, and so stands at
/// its bound of receipts. The lookup runs ahead of the bound: a copy of the first handoff is still answered from
/// its row and marked a receipt. The bound refuses a handoff under a new id before the gate reads the shard's
/// record, so one at the record's tenure and one at a tenure the record does not hold both read `Receipts`, and
/// neither carries a detail.
#[test]
fn a_copy_at_the_receipts_bound_is_marked_a_receipt_and_the_refused_handoff_carries_no_detail() {
    use crate::failover::zone_loop::directory::MAX_HOSTS;
    let mut world = World::new();
    let mut gate = gate();
    let record = world.records[&shard(1)];
    let id = |n: usize| {
        let mut bytes = [0xA0; 16];
        bytes[..8].copy_from_slice(&(n as u64 + 1).to_be_bytes());
        ExitOperation::new(bytes).unwrap()
    };
    let command = |n: usize| Command::Handoff {
        id: id(n),
        shard: shard(1),
        generation: record.generation,
        attempts: record.attempts,
    };
    let mut first = None;
    for n in 0..MAX_HOSTS {
        let abandon = Command::Abandon { id: id(n) };
        let taken = tick(&mut gate, &mut world, vec![command(n), abandon]);
        assert_eq!(taken.details, [None, None], "handoff {n}");
        first = first.or(Some(taken.decisions[0]));
    }
    let first = first.unwrap();
    assert!(matches!(first, Decision::Admitted(_)));
    let moved = Command::Handoff {
        id: id(MAX_HOSTS + 1),
        shard: shard(1),
        generation: record.generation,
        attempts: record.attempts + 1,
    };
    let commands = vec![command(MAX_HOSTS), moved, command(0)];
    let full = tick(&mut gate, &mut world, commands);
    let refused = Decision::Refused(Reason::Receipts);
    assert_eq!(full.decisions, [refused, refused, first]);
    assert_eq!(full.details, [None, None, Some(Detail::Receipt)]);
}

/// The handoff of shard 5 resumes in place, and the gate admits its retry itself, under an id it derives from the
/// first action's. No command was ever sent under that id. A `Handoff` of the same shard and tenure under the
/// retry's id is still answered from the row the gate holds: the retry, marked a receipt, with nothing admitted.
/// A copy under the first id beside it still reads the first row, the one the retry replaced, and not the retry.
#[test]
fn a_handoff_under_the_id_of_a_retry_the_gate_admitted_itself_reads_that_row_as_a_receipt() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 5, 7);
    let first = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(admitted_pairs(&first), [(1, 5)]);
    world.entry(5).exit = exit(operation(7), resumed());
    world.later(1);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(waiting.reason, Some(Reason::Resumed));
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(1, 5)]);
    let retry = retried.admitted[0];
    assert_eq!(retry.retry, 1);
    assert_ne!(retry.id, operation(7));
    world.later(1);
    let record = world.records[&shard(5)];
    let under_the_retry = Command::Handoff {
        id: retry.id,
        shard: shard(5),
        generation: record.generation,
        attempts: record.attempts,
    };
    let answered = tick(&mut gate, &mut world, vec![under_the_retry, command]);
    let rows = [retry, first.admitted[0]].map(Decision::Admitted);
    assert_eq!(answered.decisions, rows);
    assert_eq!(answered.details, [Some(Detail::Receipt); 2]);
    assert_eq!(answered.admitted, []);
}

/// The handoff of shard 1 under id 7 is verified, and its transfer left the record at a later tenure. A handoff of
/// shard 1 at that tenure under the same id is no copy of the first: the lookup refuses it `Unknown` with no mark,
/// and a copy at the first tenure beside it still reads its receipt.
#[test]
fn a_handoff_of_a_later_tenure_under_a_held_id_is_refused_unknown_with_no_mark() {
    let mut world = World::new();
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command.clone()]);
    let action = first.admitted[0];
    world.later(20);
    world.complete(&action);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    world.later(20);
    let later = handoff(&world, 1, 7);
    assert_ne!(later, command);
    let answered = tick(&mut gate, &mut world, vec![later, command]);
    let answers = [
        Decision::Refused(Reason::Unknown),
        Decision::Admitted(action),
    ];
    assert_eq!(answered.decisions, answers);
    assert_eq!(answered.details, [None, Some(Detail::Receipt)]);
}

/// The handoff of shard 1 is admitted at time 1,000 onto host 3, the standby its record names. Once the action is
/// released, by its verification or by an `Abandon`, and the record names host 2 standby, a copy of the command
/// still answers that action: the admission's time and target, marked a receipt, with nothing admitted and the
/// action still released.
#[test]
fn a_receipt_keeps_its_admission_s_time_and_target_once_the_action_is_verified_or_abandoned() {
    type Ending = fn(&mut Gate, &mut World, &Action);
    let verify: Ending = |gate, world, action| {
        world.later(20);
        world.complete(action);
        world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
        tick(gate, world, Vec::new());
    };
    let abandon: Ending = |gate, world, action| {
        world.later(20);
        world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
        let ended = tick(gate, world, vec![Command::Abandon { id: action.id }]);
        assert_eq!(ended.decisions, [Decision::Accepted]);
    };
    for (name, end) in [("verified", verify), ("abandoned", abandon)] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let first = tick(&mut gate, &mut world, vec![command.clone()]);
        assert_eq!(first.details, [None], "{name}");
        end(&mut gate, &mut world, &first.admitted[0]);
        assert_eq!(gate.unreleased().count(), 0, "{name}");
        world.later(20);
        let late = tick(&mut gate, &mut world, vec![command]);
        let [Decision::Admitted(held)] = late.decisions[..] else {
            panic!("{name}: {:?}", late.decisions);
        };
        let target = ActionKind::Transfer { target: host(3) };
        assert_eq!((held.admitted_us, held.kind), (1_000, target), "{name}");
        assert_eq!(late.details, [Some(Detail::Receipt)], "{name}");
        let left = (late.now_us, late.admitted.len(), gate.unreleased().count());
        assert_eq!(left, (1_040, 0, 0), "{name}");
    }
}

/// A rebuilt gate answers a handoff from the row its rebuild restored, marked a receipt. The row reads the time
/// the log holds for it, or the rebuild's clock where that is earlier, and never the time of the tick that
/// answers: the rebuild's clock reads 950 and the tick's 1,000.
#[test]
fn a_rebuilt_gate_s_receipt_reads_the_logged_time_capped_at_the_rebuild_s_clock() {
    for (logged_us, read_us) in [(900, 900), (1_500, 950)] {
        let mut world = World::new();
        let row = Action {
            kind: ActionKind::Transfer { target: host(3) },
            admitted_us: logged_us,
            ..logged(&world, 7, 1)
        };
        let mut gate = Gate::new(bounds());
        gate.rebuild([row], [], [], None, 950).unwrap();
        let command = handoff(&world, 1, 7);
        let answered = tick(&mut gate, &mut world, vec![command]);
        let restored = Action {
            admitted_us: read_us,
            ..row
        };
        assert_eq!(answered.decisions, [Decision::Admitted(restored)]);
        assert_eq!(answered.details, [Some(Detail::Receipt)]);
        assert_eq!((answered.now_us, answered.admitted.len()), (1_000, 0));
    }
}

/// The view omits more shards with a recorded owner than the gate keeps baselines for, so the gate refuses the
/// tick whole. Such a tick answers a copy of a handoff from its receipt and marks it one, as a fitting tick does,
/// refuses the id's reuse for another shard and a handoff under a new id with no detail, and holds the time of the
/// view it read. The next refused tick holds its own time, and not the time the hold began.
#[test]
fn a_refused_tick_marks_the_receipt_it_answers_a_handoff_from() {
    let extra: Vec<Shard> = (0..=MAX_SLOTS as u32).map(|at| shard(6 + at)).collect();
    let mut world = solo();
    for at in &extra {
        world.put(shard_record(at.get(), 3, Some(4)));
    }
    let mut gate = gate();
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.omitted = extra;
    world.later(20);
    let commands = vec![command, handoff(&world, 2, 7), handoff(&world, 2, 8)];
    let over = tick(&mut gate, &mut world, commands);
    assert_eq!(
        (over.state, over.reason),
        (State::Held, Some(Reason::Inventory))
    );
    assert!(matches!(
        over.decisions[..],
        [
            Decision::Admitted(_),
            Decision::Refused(Reason::Unknown),
            Decision::Refused(Reason::Inventory)
        ]
    ));
    assert_eq!(over.details, [Some(Detail::Receipt), None, None]);
    assert_eq!(over.now_us, 1_020);
    world.later(5);
    let still = tick(&mut gate, &mut world, Vec::new());
    let held = (State::Held, Some(Reason::Inventory), 1_025);
    assert_eq!((still.state, still.reason, still.now_us), held);
}
