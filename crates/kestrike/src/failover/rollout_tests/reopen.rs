//! The gate of a reopen over a latched halt answers a renewed `Rollback` as the gate it replaces would.

use super::baseline::{TAKEOVER, read, unfinished, unreleased_rows};
use super::gate::{admitted_pairs, solo, tick};
use super::handover::canary_on_basic;
use super::rules::{gate_with, handoff, two_in_flight};
use super::*;
use crate::net::ownership::ShardGeneration;

const ALARMED: (State, Option<Reason>) = (State::Halted, Some(Reason::StoreRegression));

/// `spaced` sets both admission caps to 1 and requires 1,000 µs between admissions for the same host.
fn spaced() -> Bounds {
    Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000).unwrap()
}

fn rebuilt(bounds: Bounds) -> Gate {
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], [], None, 0).unwrap();
    gate
}

fn rollback(color: Color, until_us: u64) -> Command {
    Command::Rollback {
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: NEW,
            until_us,
        },
        release: release(1, NEW),
    }
}

/// The controller rebuilds the successor from records it reads from `replaced`.
fn reopened(replaced: &Gate, bounds: Bounds, now_us: u64) -> Gate {
    let moves: Vec<(Host, MoveId)> = (replaced.host_moves())
        .map(|moving| (moving.host, moving.id))
        .collect();
    let kept: Vec<Kept> = replaced.kept().collect();
    let mut gate = Gate::succeeding(bounds, replaced);
    let handed = gate.rebuild(
        unreleased_rows(replaced),
        moves,
        kept,
        replaced.members(),
        now_us,
    );
    assert_eq!(handed, Ok(()));
    gate
}

#[track_caller]
fn answered_alike(
    replaced: &Gate,
    reopened: &mut Gate,
    world: &World,
    command: Command,
) -> TickOutcome {
    let mut standing = replaced.clone();
    let on_replaced = tick(&mut standing, &mut world.clone(), vec![command.clone()]);
    let on_reopened = tick(reopened, &mut world.clone(), vec![command]);
    assert_eq!(
        (
            read(&on_reopened),
            &on_reopened.decisions,
            &on_reopened.admitted,
            reopened.halt()
        ),
        (
            read(&on_replaced),
            &on_replaced.decisions,
            &on_replaced.admitted,
            standing.halt()
        ),
        "the gate of the reopen answers as the gate it replaces"
    );
    on_reopened
}

fn pairs_of(admitted: &[Action]) -> Vec<(u64, u32)> {
    (admitted.iter())
        .map(|action| (action.host.get(), action.shard.0.get()))
        .collect()
}

#[test]
fn the_gate_of_a_reopen_spaces_a_host_from_the_replaced_gate_s_last_admission() {
    let waiting = (State::Verifying, Some(Reason::Spacing));
    for moved in [false, true] {
        let name = match moved {
            false => "a verified restart of host 1",
            true => "a verified handoff from host 1",
        };
        let mut world = solo();
        let mut replaced = rebuilt(spaced());
        let first = match moved {
            false => vec![rollback(A, u64::MAX)],
            true => vec![handoff(&world, 5, 7)],
        };
        let admitted = tick(&mut replaced, &mut world, first).admitted;
        assert_eq!(admitted.len(), 1, "{name}");
        world.later(20);
        world.complete(&admitted[0]);
        let installed = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX)]);
        assert_eq!(
            (read(&installed), installed.admitted.len()),
            (waiting, 0),
            "{name}: the replaced gate holds host 1's next restart inside the spacing"
        );
        assert_eq!(replaced.unreleased().count(), 0, "{name}");
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "{name}");
        world.inputs.store_alarm = false;
        world.later(1);
        let mut gate = reopened(&replaced, spaced(), world.now_us);
        let renewed = rollback(A, u64::MAX - 1);
        let inside = answered_alike(&replaced, &mut gate, &world, renewed);
        assert_eq!(
            (read(&inside), inside.decisions, inside.admitted.len()),
            (waiting, vec![Decision::Accepted], 0),
            "{name}: the installed wave waits out the spacing that the replaced gate's admission started"
        );
        world.later(1_000);
        let past = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            past.admitted.len(),
            1,
            "{name}: past the spacing the wave admits host 1's restart"
        );
        if moved {
            world.later(1);
            let abandon = Command::Abandon { id: admitted[0].id };
            let receipt = tick(&mut gate, &mut world, vec![abandon]);
            assert_eq!(
                receipt.decisions,
                [Decision::Refused(Reason::Unknown)],
                "{name}: the gate of the reopen holds the handoff's time and no row of it"
            );
        }
    }
}

#[test]
fn the_gate_of_a_reopen_admits_no_restart_under_an_identity_the_replaced_gate_abandoned() {
    let mut world = solo();
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX)]).admitted;
    assert_eq!(pairs_of(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    let second = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(
        pairs_of(&second),
        [(1, 5)],
        "the canary's full evidence releases the second restart"
    );
    world.later(1);
    let abandon = Command::Abandon { id: second[0].id };
    let abandoned = tick(&mut replaced, &mut world, vec![abandon.clone()]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    world.later(1);
    let mut gate = reopened(&replaced, bounds(), world.now_us);
    let renewed = rollback(A, u64::MAX - 1);
    let installed = answered_alike(&replaced, &mut gate, &world, renewed);
    assert_eq!(
        (installed.decisions, installed.admitted.len(), gate.halt()),
        (vec![Decision::Accepted], 0, None),
        "the installed wave restarts neither the verified shard nor the abandoned one a second time"
    );
    world.later(1);
    let copy = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        copy.decisions,
        [Decision::Accepted],
        "a copy of the abandon answers from the row the reopen kept"
    );
}

#[test]
fn the_gate_of_a_reopen_installs_a_renewed_rollback_over_the_colors_the_replaced_gate_recorded_done()
 {
    let (mut replaced, mut world) = unfinished();
    world.later(1);
    let second = tick(&mut replaced, &mut world, vec![rollback(B, u64::MAX)]);
    assert_eq!(
        (admitted_pairs(&second), second.decisions),
        (vec![(3, 3)], vec![Decision::Accepted]),
        "color A is recorded done, so color B installs"
    );
    world.later(1);
    world.records.get_mut(&shard(4)).unwrap().owner = host(1);
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        read(&halted),
        TAKEOVER,
        "host 1, of the color recorded done, took shard 4 over"
    );
    world.later(1);
    let mut gate = reopened(&replaced, bounds(), world.now_us);
    let renewed = rollback(B, u64::MAX - 1);
    let installed = answered_alike(&replaced, &mut gate, &world, renewed);
    assert_eq!(
        (installed.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "color A stays done on the gate of the reopen, whatever host 1 owns since"
    );
}

#[test]
fn a_gate_that_replaces_an_unhalted_gate_carries_no_release_and_no_row() {
    let mut world = solo();
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX)]).admitted;
    assert_eq!(pairs_of(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    let second = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(pairs_of(&second), [(1, 5)]);
    world.later(1);
    let abandon = Command::Abandon { id: second[0].id };
    let abandoned = tick(&mut replaced, &mut world, vec![abandon.clone()]);
    assert_eq!(
        (abandoned.decisions, replaced.halt()),
        (vec![Decision::Accepted], None)
    );
    world.later(1);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    assert_eq!(gate.rebuild([], [], [], None, world.now_us), Ok(()));
    let unknown = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (read(&unknown), unknown.decisions),
        (
            (State::Idle, Some(Reason::NoWave)),
            vec![Decision::Refused(Reason::Unknown)]
        ),
        "the new gate holds no halt and no row of the gate it replaces"
    );
    world.later(1);
    let rebound = Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: OLD,
            until_us: u64::MAX,
        },
        release: release(1, OLD),
    };
    let installed = tick(&mut gate, &mut world, vec![rebound]);
    assert_eq!(
        installed.decisions,
        [Decision::Accepted],
        "the new gate carries no release, so release 1's id names no descriptor on it"
    );
}

#[test]
fn a_handed_canary_keeps_the_row_the_reopen_took_and_one_that_differs_refuses_the_first_rebuild() {
    let mut world = solo();
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX)]).admitted;
    assert_eq!(pairs_of(&canary), [(1, 1)]);
    world.later(1);
    let abandon = Command::Abandon { id: canary[0].id };
    let abandoned = tick(&mut replaced, &mut world, vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    let handed = replaced
        .members()
        .expect("the abandoned canary is handed on");
    assert!(handed.canary.is_some_and(|canary| canary.abandoned));

    let mut same = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        same.members(),
        Some(Members {
            colors: Vec::new(),
            ..handed.clone()
        }),
        "the new gate holds the abandoned canary's row ahead of its rebuild"
    );
    let taken = same.rebuild([], [], [], Some(handed.clone()), world.now_us);
    assert_eq!(
        (taken, same.members()),
        (Ok(()), Some(handed.clone())),
        "the handed canary repeats the row the gate holds, which stands once"
    );

    let mut later = handed.clone();
    if let Some(canary) = later.canary.as_mut() {
        canary.action.admitted_us += 1;
    }
    let mut other = Gate::succeeding(bounds(), &replaced);
    let refused = other.rebuild([], [], [], Some(later), world.now_us);
    assert_eq!(
        (refused, other.rebuilt(), other.halt()),
        (
            Err(RebuildError::Conflict(canary[0].id)),
            false,
            Some(Reason::StoreRegression)
        ),
        "a canary logged under another time than the held row is another action under its identity"
    );
}

#[test]
fn a_logged_row_that_repeats_a_verified_canary_the_reopen_took_leaves_that_row_verified() {
    let (mut replaced, mut world, canary) = canary_on_basic();
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    let handed = replaced
        .members()
        .expect("the canary short of full evidence is handed on");
    assert!(handed.canary.is_some_and(|row| !row.abandoned));
    let kept: Vec<Kept> = replaced.kept().collect();
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let taken = gate.rebuild([canary], [], kept, Some(handed.clone()), world.now_us);
    assert_eq!(
        (taken, unreleased_rows(&gate), gate.members()),
        (Ok(()), Vec::new(), Some(handed)),
        "the row the gate holds from the gate it replaces stays verified under a log that still holds it"
    );
}

#[test]
fn the_gate_of_a_reopen_holds_an_earlier_release_s_id_to_the_digest_of_the_row_it_kept() {
    let of = |id: u64, target: [u8; 32]| Command::Rollback {
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target,
            until_us: u64::MAX,
        },
        release: release(id, target),
    };
    let mut world = solo();
    let mut replaced = rebuilt(spaced());
    let first = tick(&mut replaced, &mut world, vec![of(1, NEW)]).admitted;
    assert_eq!(pairs_of(&first), [(1, 1)]);
    world.later(20);
    world.complete(&first[0]);
    let second = tick(&mut replaced, &mut world, vec![of(2, NEW)]);
    assert_eq!(
        (read(&second), second.decisions, second.admitted.len()),
        (
            (State::Verifying, Some(Reason::Spacing)),
            vec![Decision::Accepted],
            0
        ),
        "release 2 installs inside the spacing of release 1's restart, whose row the gate keeps"
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    world.later(1);
    let mut gate = reopened(&replaced, spaced(), world.now_us);
    let refused = answered_alike(&replaced, &mut gate, &world, of(1, OLD));
    assert_eq!(
        (refused.decisions, gate.halt()),
        (
            vec![Decision::Refused(Reason::Authorization)],
            Some(Reason::StoreRegression)
        ),
        "release 1's id stays bound to the digest its kept row restarted toward"
    );
}

#[test]
fn the_gate_of_a_reopen_charges_a_host_that_read_finished_no_slot_for_a_shard_it_gained() {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut replaced = rebuilt(spaced());
    let mut order: Vec<Action> = Vec::new();
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![rollback(A, u64::MAX)];
    while order.len() < 3 {
        world.later(300);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut replaced, &mut world, std::mem::take(&mut commands));
        pending.extend(outcome.admitted.iter().copied());
        order.extend(outcome.admitted);
    }
    assert_eq!(pairs_of(&order), [(1, 1), (1, 5), (2, 2)]);
    world.later(20);
    world.complete(&order[2]);
    let mut gained = world.records[&shard(3)];
    gained.owner = host(1);
    gained.standby = Some(host(4));
    gained.generation = ShardGeneration::new(gained.generation.get() + 1).unwrap();
    gained.attempts = 1;
    world.put(gained);
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        read(&halted),
        TAKEOVER,
        "host 1 read finished and then took shard 3 over"
    );
    world.later(20);
    let mut gate = reopened(&replaced, spaced(), world.now_us);
    let renewed = rollback(A, u64::MAX - 1);
    let installed = answered_alike(&replaced, &mut gate, &world, renewed.clone());
    assert_eq!(
        (read(&installed), installed.decisions),
        (
            (State::Verifying, Some(Reason::Spacing)),
            vec![Decision::Accepted]
        )
    );
    tick(&mut replaced, &mut world.clone(), vec![renewed.clone()]);
    world.later(1_000);
    let second = answered_alike(&replaced, &mut gate, &world, renewed);
    assert_eq!(
        (read(&second), pairs_of(&second.admitted)),
        ((State::Admitting, None), vec![(2, 6)]),
        "with a host cap of one, host 2 takes its second shard beside host 1's gained shard"
    );
    assert_eq!(gate.flight(&world.observation()).hosts, [host(2)]);
}

#[test]
fn the_gate_of_a_reopen_keeps_an_unreleased_canary_ahead_of_a_later_row_it_took() {
    let caps = || Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0).unwrap();
    for chained in [false, true] {
        let name = match chained {
            false => "one reopen",
            true => "a second reopen over an unrebuilt first",
        };
        let (mut world, [canary, later]) = two_in_flight();
        let mut replaced = Gate::new(caps());
        let restored = replaced.rebuild([canary, later], [], [], None, world.now_us);
        assert_eq!(restored, Ok(()), "{name}");
        world.later(1);
        let abandon = Command::Abandon { id: later.id };
        let abandoned = tick(&mut replaced, &mut world, vec![abandon]);
        assert_eq!(abandoned.decisions, [Decision::Accepted], "{name}");
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "{name}");
        world.inputs.store_alarm = false;
        world.later(1);
        let mut gate = match chained {
            false => reopened(&replaced, caps(), world.now_us),
            true => {
                let unrebuilt = Gate::succeeding(caps(), &replaced);
                let mut gate = Gate::succeeding(caps(), &unrebuilt);
                let log = unreleased_rows(&replaced);
                let kept: Vec<Kept> = replaced.kept().collect();
                let handed = gate.rebuild(log, [], kept, replaced.members(), world.now_us);
                assert_eq!(handed, Ok(()), "{name}");
                gate
            }
        };
        assert_eq!(
            (gate.members(), replaced.members()),
            (None, None),
            "{name}: neither gate hands an abandoned canary on"
        );
        let renewed = rollback(A, u64::MAX - 1);
        let installed = answered_alike(&replaced, &mut gate, &world, renewed.clone());
        assert_eq!(installed.decisions, [Decision::Accepted], "{name}");
        tick(&mut replaced, &mut world.clone(), vec![renewed.clone()]);
        let observation = world.observation();
        assert_eq!(
            (
                replaced.deliverable(canary.id, &observation),
                gate.deliverable(canary.id, &observation)
            ),
            (Ok(()), Ok(())),
            "{name}: the restored row stands as release 1's canary, ahead of the abandoned row"
        );
        world.later(20);
        world.complete(&canary);
        let next = answered_alike(&replaced, &mut gate, &world, renewed);
        assert_eq!(
            pairs_of(&next.admitted),
            [(1, 1)],
            "{name}: the canary's full evidence releases the wave's next restart"
        );
    }
}

#[test]
fn the_gate_of_a_reopen_stands_restored_rows_in_the_replaced_gate_s_order() {
    let caps = || Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0).unwrap();
    let (mut world, [restart, later]) = two_in_flight();
    let transfer = handoff(&world, 3, 7);
    let moved = tick(&mut gate_with(2, 2), &mut world.clone(), vec![transfer]).admitted;
    assert_eq!(pairs_of(&moved), [(3, 3)]);
    let mut replaced = Gate::new(caps());
    let restored = replaced.rebuild([moved[0], restart, later], [], [], None, world.now_us);
    assert_eq!(restored, Ok(()));
    world.later(1);
    let abandon = Command::Abandon { id: later.id };
    let abandoned = tick(&mut replaced, &mut world, vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    assert_eq!(unreleased_rows(&replaced), [moved[0], restart]);
    let kept: Vec<Kept> = replaced.kept().collect();
    let mut gate = Gate::succeeding(caps(), &replaced);
    let handed = gate.rebuild(
        [restart, moved[0]],
        [],
        kept,
        replaced.members(),
        world.now_us,
    );
    assert_eq!(
        (handed, unreleased_rows(&gate)),
        (Ok(()), vec![moved[0], restart]),
        "a log in another order restores each row where the replaced gate held it"
    );
}

#[test]
fn the_gate_of_a_reopen_delivers_a_restored_action_inside_the_spacing_of_its_own_admission() {
    let mut world = solo();
    let mut replaced = rebuilt(spaced());
    let admitted = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX)]).admitted;
    assert_eq!(pairs_of(&admitted), [(1, 1)]);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    world.later(1);
    let mut gate = reopened(&replaced, spaced(), world.now_us);
    let renewed = rollback(A, u64::MAX - 1);
    let installed = answered_alike(&replaced, &mut gate, &world, renewed.clone());
    assert_eq!(installed.decisions, [Decision::Accepted]);
    tick(&mut replaced, &mut world.clone(), vec![renewed.clone()]);
    let observation = world.observation();
    assert_eq!(
        (
            replaced.deliverable(admitted[0].id, &observation),
            gate.deliverable(admitted[0].id, &observation)
        ),
        (Ok(()), Ok(())),
        "the restored restart is spaced from the host's other admissions, as on the replaced gate"
    );
    world.later(20);
    world.complete(&admitted[0]);
    let inside = answered_alike(&replaced, &mut gate, &world, renewed);
    assert_eq!(
        (read(&inside), inside.admitted.len()),
        ((State::Verifying, Some(Reason::Spacing)), 0),
        "host 1's next restart waits out the spacing of the restored one"
    );
}
