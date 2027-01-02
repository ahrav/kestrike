//! The gate of a reopen over a latched halt answers a renewed `Rollback` as the gate it replaces would.

use super::baseline::{TAKEOVER, read, rollback_of, unfinished, unreleased_rows};
use super::gate::{admitted_pairs, naming, solo, tick};
use super::handover::canary_on_basic;
use super::host_move::ownerless;
use super::rules::{gate_with, handoff, logged, pairs, retried, two_in_flight};
use super::*;
use crate::failover::standbys::MAX_SLOTS;
use crate::failover::zone_loop::directory::MAX_HOSTS;
use crate::net::ownership::ShardGeneration;

const ALARMED: (State, Option<Reason>) = (State::Halted, Some(Reason::StoreRegression));

/// `spaced` sets both admission caps to 1 and requires 1,000 µs between admissions for the same host.
fn spaced() -> Bounds {
    Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap()
}

fn rebuilt(bounds: Bounds) -> Gate {
    let mut gate = Gate::new(bounds);
    gate.rebuild([], [], None, 0).unwrap();
    gate
}

fn rollback(color: Color, until_us: u64) -> Command {
    Command::Rollback {
        order: mint(),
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
    let mut gate = Gate::succeeding(bounds, replaced);
    let handed = gate.rebuild(
        unreleased_rows(replaced),
        moves,
        replaced.handover(),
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
            false => vec![rollback(A, u64::MAX - 1)],
            true => vec![handoff(&world, 5, 7)],
        };
        let admitted = tick(&mut replaced, &mut world, first).admitted;
        assert_eq!(admitted.len(), 1, "{name}");
        world.later(20);
        world.complete(&admitted[0]);
        let installed = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]);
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
        let renewed = rollback(A, u64::MAX);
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
                [Decision::Accepted],
                "{name}: the gate of the reopen holds the handoff's receipt"
            );
        }
    }
}

#[test]
fn the_gate_of_a_reopen_answers_an_abandon_of_an_id_it_does_not_hold_rebuilding_until_its_rebuild()
{
    let Halted {
        replaced,
        mut world,
        ..
    } = unreleased_canary();
    let held = unreleased_rows(&replaced)[0];
    let unheld = Command::Abandon { id: operation(99) };
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let waiting = tick(&mut gate, &mut world, vec![unheld.clone()]);
    assert_eq!(
        (waiting.decisions, gate.rebuilt()),
        (vec![Decision::Refused(Reason::Rebuilding)], false),
        "the rebuild of the kept gate can still restore an action under that id"
    );
    assert_eq!(gate.rebuild([held], [], None, world.now_us), Ok(()));
    world.later(1);
    let abandon = Command::Abandon { id: held.id };
    let behind = tick(&mut gate, &mut world, vec![unheld, abandon]);
    assert_eq!(
        (behind.decisions, gate.unreleased().count()),
        (
            vec![Decision::Refused(Reason::Unknown), Decision::Accepted],
            0
        ),
        "behind its rebuild the gate holds no action under the id, and ends the row it kept"
    );
}

#[test]
fn the_gate_of_a_reopen_admits_no_restart_under_an_identity_the_replaced_gate_abandoned() {
    let Halted {
        replaced,
        mut world,
        ids,
        ..
    } = abandoned();
    let abandon = Command::Abandon { id: ids[1] };
    let mut gate = reopened(&replaced, bounds(), world.now_us);
    let renewed = rollback(A, u64::MAX);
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
    let second = tick(&mut replaced, &mut world, vec![rollback(B, u64::MAX - 1)]);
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
    let renewed = rollback(B, u64::MAX);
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
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    let second = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(pairs(&second), [(1, 5)]);
    world.later(1);
    let abandon = Command::Abandon { id: second[0].id };
    let abandoned = tick(&mut replaced, &mut world, vec![abandon.clone()]);
    assert_eq!(
        (abandoned.decisions, replaced.halt()),
        (vec![Decision::Accepted], None)
    );
    world.later(1);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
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
    let rebound = rollback_of(release(1, OLD));
    let installed = tick(&mut gate, &mut world, vec![rebound]);
    assert_eq!(
        installed.decisions,
        [Decision::Accepted],
        "the new gate carries no release, so release 1's id names no descriptor on it"
    );
}

#[test]
fn the_gate_of_a_reopen_keeps_its_canary_s_row_and_reads_no_handed_record() {
    let mut world = solo();
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&canary), [(1, 1)]);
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
        Some(handed.clone()),
        "the new gate holds the abandoned canary's row and the wave's members ahead of its rebuild"
    );
    let taken = same.rebuild([], [], replaced.handover(), world.now_us);
    assert_eq!(
        (taken, same.members(), same.halt()),
        (Ok(()), Some(handed), Some(Reason::StoreRegression)),
        "the gate holds the canary's row once behind the record of the gate it replaces"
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
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let taken = gate.rebuild([canary], [], replaced.handover(), world.now_us);
    assert_eq!(
        (taken, unreleased_rows(&gate), gate.members()),
        (Ok(()), Vec::new(), Some(handed)),
        "the row the gate holds from the gate it replaces stays verified under a log that still holds it"
    );
}

#[test]
fn the_gate_of_a_reopen_holds_an_earlier_release_s_id_to_the_digest_of_the_row_it_kept() {
    let of = |id: u64, target: [u8; 32]| rollback_of(release(id, target));
    let mut world = solo();
    let mut replaced = rebuilt(spaced());
    let first = tick(&mut replaced, &mut world, vec![of(1, NEW)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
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
    alarmed(&mut replaced, &mut world);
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
fn the_gate_of_a_reopen_keeps_an_unreleased_canary_ahead_of_a_later_row_it_took() {
    for chained in [false, true] {
        let name = match chained {
            false => "one reopen",
            true => "a second reopen over an unrebuilt first",
        };
        let (mut world, [canary, later]) = two_in_flight();
        let mut replaced = Gate::new(pair());
        let restored = replaced.rebuild([canary, later], [], None, world.now_us);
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
            false => reopened(&replaced, pair(), world.now_us),
            true => {
                let unrebuilt = Gate::succeeding(pair(), &replaced);
                let mut gate = Gate::succeeding(pair(), &unrebuilt);
                let log = unreleased_rows(&replaced);
                let handed = gate.rebuild(log, [], replaced.handover(), world.now_us);
                assert_eq!(handed, Ok(()), "{name}");
                gate
            }
        };
        assert_eq!(
            (gate.members(), replaced.members()),
            (None, None),
            "{name}: neither gate hands an abandoned canary on"
        );
        let renewed = rollback(A, u64::MAX);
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
            pairs(&next.admitted),
            [(1, 1)],
            "{name}: the canary's full evidence releases the wave's next restart"
        );
    }
}

#[test]
fn the_gate_of_a_reopen_stands_restored_rows_in_the_replaced_gate_s_order() {
    let (mut world, [restart, later]) = two_in_flight();
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(NEW);
    let transfer = handoff(&world, 3, 7);
    let moved = tick(&mut gate_with(2, 2), &mut world.clone(), vec![transfer]).admitted;
    assert_eq!(pairs(&moved), [(3, 3)]);
    let mut replaced = Gate::new(pair());
    let restored = replaced.rebuild([moved[0], restart, later], [], None, world.now_us);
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
    let mut gate = Gate::succeeding(pair(), &replaced);
    let handed = gate.rebuild([restart, moved[0]], [], replaced.handover(), world.now_us);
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
    let admitted = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&admitted), [(1, 1)]);
    alarmed(&mut replaced, &mut world);
    let mut gate = reopened(&replaced, spaced(), world.now_us);
    let renewed = rollback(A, u64::MAX);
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

/// A gate that a restarted controller rebuilt from two restarts in flight reads the first restored row as its
/// release's canary. The second row verifies and the canary stays unreleased when the halt latches. The wrong gate
/// of the reopen puts the row it took ahead of the row its rebuild restores, reads the verified row as the canary
/// and admits the release's next restart, where the replaced gate waits on its canary and admits none behind the
/// canary's `Abandon`.
#[test]
fn the_gate_of_a_reopen_keeps_an_unreleased_canary_ahead_of_the_rows_it_took() {
    let waiting = (State::Verifying, Some(Reason::Canary));
    let caps = pair();
    let (mut world, [canary, second]) = two_in_flight();
    let mut replaced = Gate::new(caps);
    assert_eq!(
        replaced.rebuild([canary, second], [], None, world.now_us),
        Ok(())
    );
    world.later(1);
    let installed = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    world.later(20);
    world.complete(&second);
    let verified = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        (read(&verified), verified.admitted.len()),
        (waiting, 0),
        "the second row verified, and the replaced gate waits on the first restored row, its canary"
    );
    assert_eq!(unreleased_rows(&replaced), [canary]);
    alarmed(&mut replaced, &mut world);
    let mut gate = reopened(&replaced, caps, world.now_us);
    let renewed = rollback(A, u64::MAX);
    let installed = answered_alike(&replaced, &mut gate, &world, renewed);
    assert_eq!(
        (
            read(&installed),
            installed.decisions,
            installed.admitted.len()
        ),
        (waiting, vec![Decision::Accepted], 0),
        "the restored row stands as the canary ahead of the verified row the reopen took"
    );
    world.later(1);
    let abandon = Command::Abandon { id: canary.id };
    let abandoned = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (
            read(&abandoned),
            abandoned.decisions,
            abandoned.admitted.len()
        ),
        (waiting, vec![Decision::Accepted], 0),
        "the abandoned canary stays its release's canary, so the release admits no further restart"
    );
}

/// Ticks `gate`, with `commands` on the first tick, completes each admitted restart toward `digest` before the
/// next tick, and returns the admitted actions up to the tick that reads `Done`.
fn driven(
    gate: &mut Gate,
    world: &mut World,
    mut commands: Vec<Command>,
    digest: [u8; 32],
) -> Vec<Action> {
    let mut order = Vec::new();
    for _ in 0..8 {
        let outcome = tick(gate, world, std::mem::take(&mut commands));
        world.later(20);
        for action in &outcome.admitted {
            world.complete(action);
            world.hosts.get_mut(&action.host).unwrap().digest = Some(digest);
        }
        order.extend(outcome.admitted);
        if outcome.state == State::Done {
            break;
        }
    }
    order
}

/// Release 2 is installed over release 1, and a replayed log restores release 1's restart of shard 2, which
/// verifies on host 2's report ahead of release 2's own restart of that shard. An install of release 1 on the
/// replaced gate ends that row's evidence with every other verified row, since release 2 restarted the shard
/// behind it. The wrong gate of the reopen holds no wave at that install, keeps the row as release 1's evidence,
/// restarts shard 2 no second time and reads the color done while host 2 runs release 2's build.
#[test]
fn the_gate_of_a_reopen_ends_the_evidence_of_each_release_but_the_one_the_replaced_gate_installed()
{
    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut replaced = gate();
    let first = driven(
        &mut replaced,
        &mut world,
        vec![rollback(A, u64::MAX - 1)],
        NEW,
    );
    assert_eq!(pairs(&first), [(1, 1), (2, 2)]);
    let second_release = rollback_of(release(2, OLD));
    let canary = tick(&mut replaced, &mut world, vec![second_release]).admitted;
    assert_eq!(
        pairs(&canary),
        [(1, 1)],
        "release 2 installs and admits its canary"
    );
    let replayed = replaced.rebuild([first[1]], [], None, world.now_us);
    assert_eq!(replayed, Ok(()), "the install forgot release 1's rows");
    world.later(20);
    world.complete(&canary[0]);
    world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD);
    let rest = driven(&mut replaced, &mut world, Vec::new(), OLD);
    assert_eq!(
        (pairs(&rest), replaced.unreleased().count()),
        (vec![(2, 2)], 0),
        "release 1's replayed row verified, and release 2 restarted shard 2 behind it"
    );
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    world.later(1);
    let mut gate = reopened(&replaced, bounds(), world.now_us);
    let renewed = vec![rollback(A, u64::MAX)];
    let mut standing = replaced.clone();
    let mut beside = world.clone();
    let on_replaced = driven(&mut standing, &mut beside, renewed.clone(), NEW);
    let on_reopened = driven(&mut gate, &mut world, renewed, NEW);
    assert_eq!(
        (pairs(&on_reopened), world.hosts[&host(2)].digest),
        (pairs(&on_replaced), Some(NEW)),
        "the gate of the reopen restarts shard 2 toward release 1 as the gate it replaces does"
    );
    assert_eq!(pairs(&on_replaced), [(1, 1), (2, 2)]);
}

/// With a host cap of one, host 1 read finished on the replaced gate and then gained shard 3, whose flip latched
/// the halt, while host 2 stands between its two shards. The replaced gate charges host 1 no slot for the gained
/// shard ahead of that shard's restart, so a renewed `Rollback` admits host 2's second restart. The wrong gate of
/// the reopen takes the verified rows without the finished host: both hosts then hold a slot, the flight stands
/// above the cap, and the wave admits no restart.
#[test]
fn the_gate_of_a_reopen_charges_a_finished_host_no_slot_for_a_shard_it_gained() {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut replaced = rebuilt(spaced());
    let mut order: Vec<Action> = Vec::new();
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![rollback(A, u64::MAX - 1)];
    for _ in 0..20 {
        world.later(300);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut replaced, &mut world, std::mem::take(&mut commands));
        pending.extend(outcome.admitted.iter().copied());
        order.extend(outcome.admitted);
        if order.len() >= 3 {
            break;
        }
    }
    assert_eq!(pairs(&order), [(1, 1), (1, 5), (2, 2)]);
    world.later(20);
    world.complete(&order[2]);
    let mut gained = world.records[&shard(3)];
    gained.owner = host(1);
    gained.standby = Some(host(4));
    gained.generation = ShardGeneration::new(gained.generation.get() + 1).unwrap();
    gained.attempts = 1;
    world.put(gained);
    let taken = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        read(&taken),
        TAKEOVER,
        "the flip is an owner change no transfer of the gate explains"
    );
    world.later(1_000);
    let mut gate = reopened(&replaced, spaced(), world.now_us);
    let renewed = rollback(A, u64::MAX);
    let second = answered_alike(&replaced, &mut gate, &world, renewed);
    assert_eq!(
        (read(&second), pairs(&second.admitted)),
        ((State::Admitting, None), vec![(2, 6)]),
        "host 1 holds no slot for the shard it gained, so host 2 takes its second restart"
    );
    assert_eq!(gate.flight(&world.clone().observation()).hosts, [host(2)]);
}

/// The replaced gate recorded colors A and B of a three-color release done and holds color C installed with its
/// canary unreleased. Behind a `Resume` on the gate of the reopen a second halt latches. A copy of the `Rollback`
/// of color B then names an earlier color of the release that the gate carries: the replaced gate answers it
/// `Accepted`, installs nothing and keeps its halt. The wrong gate of the reopen reads the earlier colors done,
/// installs color B and clears the halt, and the canary of color C is deliverable again.
#[test]
fn the_gate_of_a_reopen_installs_no_earlier_color_of_the_release_it_carries_behind_a_resume() {
    let last = Color(3);
    let colored = |color: Color| Command::Rollback {
        order: mint(),
        authorization: Authorization {
            wave: Wave { zone: ZONE, color },
            target: NEW,
            until_us: u64::MAX,
        },
        release: Release {
            colors: vec![A, B, last],
            ..release(1, NEW)
        },
    };
    let mut world = World::new();
    for at in [1, 2, 5] {
        world.records.remove(&shard(at));
    }
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, B);
    for number in [3, 4] {
        world.hosts.get_mut(&host(number)).unwrap().placement = placed(number as u32, last);
    }
    let mut replaced = gate();
    for color in [A, B] {
        let done = tick(&mut replaced, &mut world, vec![colored(color)]);
        assert_eq!(
            (done.decisions, done.state),
            (vec![Decision::Accepted], State::Done),
            "the hosts of the first two colors own no shard"
        );
        world.later(1);
    }
    let canary = tick(&mut replaced, &mut world, vec![colored(last)]).admitted;
    assert_eq!(pairs(&canary), [(3, 3)]);
    alarmed(&mut replaced, &mut world);
    let mut gate = reopened(&replaced, bounds(), world.now_us);
    assert_eq!(unreleased_rows(&gate), canary);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], None)
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let again = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&again),
        ALARMED,
        "a second halt latches behind the resume"
    );
    world.inputs.store_alarm = false;
    world.later(1);
    let earlier = answered_alike(&replaced, &mut gate, &world, colored(B));
    assert_eq!(
        (read(&earlier), earlier.decisions, gate.halt()),
        (
            ALARMED,
            vec![Decision::Accepted],
            Some(Reason::StoreRegression)
        ),
        "a rollback of an earlier color of the carried release installs nothing and leaves the halt"
    );
    assert_eq!(
        gate.deliverable(canary[0].id, &world.observation()),
        Err(Reason::Halted)
    );
}

/// A restart resumed in place and took its retry, which stands unreleased when the halt latches. An `Abandon`
/// of the replaced restart ends the retry on the gate of the reopen ahead of its rebuild, as on the replaced
/// gate, and the log's row of the retry then repeats a row that stays abandoned. A gate of a reopen that keeps
/// the replaced row and leaves the retry to the log answers the same `Accepted`, ends nothing, and restores the
/// retry unreleased at the rebuild.
#[test]
fn the_gate_of_a_reopen_ends_the_retry_that_an_abandon_of_a_replaced_restart_names_ahead_of_the_rebuild()
 {
    let mut world = solo();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    world.later(1);
    world.entry(1).exit = exit(first[0].id, resumed());
    tick(&mut replaced, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(pairs(&retry), [(1, 1)]);
    assert_eq!(unreleased_rows(&replaced), [retry[0]]);
    alarmed(&mut replaced, &mut world);
    let abandon = Command::Abandon { id: first[0].id };
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let ahead = tick(&mut gate, &mut world, vec![abandon.clone()]);
    assert_eq!(
        (ahead.decisions, gate.unreleased().count()),
        (vec![Decision::Accepted], 0),
        "ahead of its rebuild the abandon ends the retry, whose row the gate holds"
    );
    let restored = gate.rebuild([retry[0]], [], None, world.now_us);
    assert_eq!(
        (restored, gate.unreleased().count()),
        (Ok(()), 0),
        "the log's row of the retry repeats the abandoned row, which stays abandoned"
    );
    world.later(1);
    let behind = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (behind.decisions, gate.unreleased().count()),
        (vec![Decision::Accepted], 0)
    );
}

/// Caps of two with no spacing.
fn pair() -> Bounds {
    Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap()
}

/// One name past the bound of the kept names refuses the wave's first restart `Inventory`, and the refusal
/// stands on the reopened gate behind a renewed `Rollback` once the names have left the reports. A `Resume`
/// returns `Accepted` on that gate, and the gate of a reopen over the resumed gate admits the restart.
#[test]
pub(super) fn a_resume_and_a_reopen_end_the_refusal_of_a_name_past_the_bound_on_a_halted_gate() {
    let refusing = (State::Held, Some(Reason::Inventory));
    let mut world = naming(MAX_HOSTS + 1);
    let mut replaced = gate_with(2, 2);
    let past = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(
        (read(&past), past.admitted.len()),
        (refusing, 0),
        "one name past the bound refuses the wave's first restart"
    );
    world.departed.clear();
    alarmed(&mut replaced, &mut world);
    let mut kept = reopened(&replaced, pair(), world.now_us);
    let renewed = answered_alike(&replaced, &mut kept, &world, rollback(A, u64::MAX));
    assert_eq!(
        (read(&renewed), renewed.admitted.len(), kept.halt()),
        (refusing, 0, None),
        "the reopened gate refuses for the name it could not keep"
    );
    let mut resumed = reopened(&replaced, pair(), world.now_us);
    let resume = tick(&mut resumed, &mut world, vec![resumption()]);
    assert_eq!(
        (resume.decisions, resume.admitted.len(), resumed.halt()),
        (vec![Decision::Accepted], 0, None)
    );
    let mut anew = Gate::succeeding(pair(), &resumed);
    assert_eq!(anew.rebuild([], [], None, world.now_us), Ok(()));
    world.later(1);
    let admitted = tick(&mut anew, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(
        admitted_pairs(&admitted),
        [(1, 1)],
        "the gate of a reopen over the resumed gate holds no name and admits"
    );
}

/// The replaced gate holds `MAX_KEPT` recorded owners when a takeover halts it, so a logged row of one shard
/// more refuses its rebuild `Length`, and the rebuild of the reopened gate returns the same refusal. A `Resume`
/// returns `Accepted` on the reopened gate, and the gate of a reopen over the resumed gate takes the row and
/// admits a restart where its rebuild takes no record of the gate before it. A rebuild that takes one refuses the
/// row `Conflict`, since that record does not hold it.
#[test]
fn a_resume_and_a_reopen_end_a_length_refusal_for_the_recorded_owners_of_a_halted_gate() {
    let baseline = |at: u32| {
        let record = shard_record(at, 1, Some(3));
        Kept {
            shard: record.shard,
            owner: record.owner,
            generation: record.generation,
            attempts: record.attempts,
            marked: true,
            taken: None,
        }
    };
    let mut world = World::new();
    for at in 100..100 + MAX_SLOTS as u32 {
        world.put(shard_record(at, 1, Some(3)));
    }
    let listed = world.records.len() - MAX_SLOTS;
    let handed = (100..100 + (MAX_KEPT - listed) as u32).map(baseline);
    let mut replaced = Gate::new(bounds());
    assert_eq!(
        replaced.rebuild([], [], Handover::owning(handed), world.now_us),
        Ok(())
    );
    world.records.get_mut(&shard(100)).unwrap().owner = host(4);
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), TAKEOVER);
    assert_eq!(
        replaced.kept().count(),
        MAX_KEPT,
        "the gate records the owner of each listed shard beside the handed baselines"
    );
    world.later(1);
    let sixth = shard_record(6, 2, Some(3));
    let more = Action {
        id: operation(8),
        host: sixth.owner,
        shard: (sixth.shard, sixth.generation, sixth.attempts),
        volume: sixth.active,
        kind: ActionKind::Restart {
            release: 1,
            digest: NEW,
        },
        seen: Some(([1; 16], 1)),
        admitted_us: world.now_us,
        retry: 0,
        saved: sixth.checkpoint.is_some(),
    };
    let full = Err(RebuildError::Length);
    assert_eq!(
        replaced.clone().rebuild([more], [], None, world.now_us),
        full
    );
    let mut kept = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        (kept.rebuild([more], [], None, world.now_us), kept.rebuilt()),
        (full, false),
        "the reopened gate holds the replaced gate's recorded owners"
    );
    let resume = tick(&mut kept, &mut world, vec![resumption()]);
    assert_eq!(
        (resume.decisions, kept.halt()),
        (vec![Decision::Accepted], None)
    );
    let mut anew = Gate::succeeding(bounds(), &kept);
    assert_eq!(
        anew.clone()
            .rebuild([more], [], kept.handover(), world.now_us),
        Err(RebuildError::Conflict(more.id)),
        "the record of the resumed gate does not hold the row"
    );
    world.put(sixth);
    assert_eq!(anew.rebuild([more], [], None, world.now_us), Ok(()));
    world.later(20);
    world.complete(&more);
    let admitted = tick(&mut anew, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(
        (admitted.decisions, admitted.admitted.len()),
        (vec![Decision::Accepted], 1),
        "the gate of a reopen over the resumed gate takes the row and admits a restart"
    );
}

/// Host 4's move ends with its `HostMoved` on the replaced gate. Behind a reopen and a `Resume`, a copy of that
/// move's `HostMove` returns `Refused(Unknown)` on the reopened gate and on the replaced gate, and the reopened
/// gate lists no move. A gate of a reopen that holds no ended identity takes the copy as a new move.
#[test]
fn the_gate_of_a_reopen_refuses_a_late_copy_of_an_ended_move_s_host_move() {
    let id = MoveId::new([4; 16]);
    let moved = || Command::HostMove { host: host(4), id };
    let mut world = ownerless();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, B);
    let mut replaced = gate();
    let recorded = tick(&mut replaced, &mut world, vec![moved()]);
    assert_eq!(recorded.decisions, [Decision::Accepted]);
    world.later(1);
    let ended = Command::HostMoved { host: host(4), id };
    let ended = tick(&mut replaced, &mut world, vec![ended]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    world.later(1);
    let installed = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(
        (installed.decisions, installed.state),
        (vec![Decision::Accepted], State::Done),
        "host 1, the one host of color A, owns no shard, so no host stands in flight"
    );
    alarmed(&mut replaced, &mut world);
    let mut gate = reopened(&replaced, bounds(), world.now_us);
    let mut standing = replaced.clone();
    let late = vec![resumption(), moved()];
    let on_replaced = tick(&mut standing, &mut world.clone(), late.clone());
    let on_reopened = tick(&mut gate, &mut world, late);
    let refused = vec![Decision::Accepted, Decision::Refused(Reason::Unknown)];
    assert_eq!(
        (on_replaced.decisions, standing.host_moves().count()),
        (refused.clone(), 0)
    );
    assert_eq!(
        (on_reopened.decisions, gate.host_moves().count()),
        (refused, 0),
        "the reopened gate holds the identity that the move's `HostMoved` ended"
    );
}

/// A halted gate with the view and the bounds it stands under, the release and color it holds installed, and
/// the identity of each action the cases admitted on it.
struct Halted {
    name: &'static str,
    replaced: Gate,
    world: World,
    bounds: Bounds,
    release: Release,
    ids: Vec<ExitOperation>,
}

fn installed() -> Command {
    at(EARLY, rollback(A, u64::MAX - 1))
}

fn alarmed(replaced: &mut Gate, world: &mut World) {
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(replaced, world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    world.later(1);
}

/// A verified handoff of shard 5 and release 1's color A recorded done behind its canary's full evidence.
fn settled() -> Halted {
    let mut world = solo();
    let mut replaced = rebuilt(spaced());
    let first = handoff(&world, 5, 7);
    let moved = tick(&mut replaced, &mut world, vec![first]).admitted;
    assert_eq!(moved.len(), 1);
    world.later(20);
    world.complete(&moved[0]);
    world.later(1_000);
    let canary = tick(&mut replaced, &mut world, vec![installed()]).admitted;
    assert_eq!(pairs(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    let done = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(done.state, State::Done);
    alarmed(&mut replaced, &mut world);
    Halted {
        name: "a verified handoff and a color recorded done",
        replaced,
        world,
        bounds: spaced(),
        release: release(1, NEW),
        ids: vec![moved[0].id, canary[0].id],
    }
}

/// A verified canary and an abandoned second restart under color A of release 1.
fn abandoned() -> Halted {
    let mut world = solo();
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![installed()]).admitted;
    assert_eq!(pairs(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    let second = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(
        pairs(&second),
        [(1, 5)],
        "the canary's full evidence releases the second restart"
    );
    world.later(1);
    let abandon = Command::Abandon { id: second[0].id };
    let ended = tick(&mut replaced, &mut world, vec![abandon]);
    assert_eq!(ended.decisions, [Decision::Accepted]);
    alarmed(&mut replaced, &mut world);
    Halted {
        name: "a verified canary and an abandoned restart",
        replaced,
        world,
        bounds: bounds(),
        release: release(1, NEW),
        ids: vec![canary[0].id, second[0].id],
    }
}

/// A restart that resumed in place and its retry, which stands unreleased.
fn retried_in_place() -> Halted {
    let mut world = solo();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![installed()]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    world.later(1);
    world.entry(1).exit = exit(first[0].id, resumed());
    tick(&mut replaced, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(unreleased_rows(&replaced), retry);
    alarmed(&mut replaced, &mut world);
    Halted {
        name: "a replaced restart and its unreleased retry",
        replaced,
        world,
        bounds: bounds(),
        release: release(1, NEW),
        ids: vec![first[0].id, retry[0].id],
    }
}

/// A gate rebuilt from two restarts in flight, whose second row verified while its first, the canary, stands
/// unreleased.
fn unreleased_canary() -> Halted {
    let (mut world, [canary, second]) = two_in_flight();
    let mut replaced = Gate::new(pair());
    assert_eq!(
        replaced.rebuild([canary, second], [], None, world.now_us),
        Ok(())
    );
    world.later(1);
    let installed = tick(&mut replaced, &mut world, vec![installed()]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    world.later(20);
    world.complete(&second);
    tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(unreleased_rows(&replaced), [canary]);
    alarmed(&mut replaced, &mut world);
    Halted {
        name: "an unreleased canary ahead of a verified row",
        replaced,
        world,
        bounds: pair(),
        release: release(1, NEW),
        ids: vec![canary.id, second.id],
    }
}

/// The commands of the property case for one halted gate: each `Start` and `Rollback` of its release over every
/// color, as a copy, under a renewed authorization and under an expired one; the release's id under another
/// policy and under another target; another release id; `Resume`; an `Abandon` of each identity the gate
/// admitted and of one it never held; a `Handoff` of each listed shard under a new identity and under each
/// admitted one; a move of host 4 and its end; and a removal of a listed and of an unlisted shard.
fn commands(halted: &Halted) -> Vec<Command> {
    let world = &halted.world;
    let granted = |release: &Release, color: Color, until_us: u64| Authorization {
        wave: Wave { zone: ZONE, color },
        target: release.target,
        until_us,
    };
    let mut out = vec![resumption(), installed()];
    let other_policy = Release {
        policy: 2,
        ..halted.release.clone()
    };
    let releases = [
        halted.release.clone(),
        other_policy,
        release(halted.release.id, OLD),
        release(9, NEW),
    ];
    for release in &releases {
        for &color in &release.colors {
            for until_us in [u64::MAX, u64::MAX - 1, 0] {
                let authorization = granted(release, color, until_us);
                let release = release.clone();
                out.push(Command::Rollback {
                    order: mint(),
                    release: release.clone(),
                    authorization,
                });
                out.push(Command::Start {
                    order: mint(),
                    release,
                    authorization,
                });
            }
        }
    }
    let unknown = operation(0x55);
    for &id in halted.ids.iter().chain([&unknown]) {
        out.push(Command::Abandon { id });
        for record in world.records.values() {
            out.push(Command::Handoff {
                id,
                shard: record.shard,
                generation: record.generation,
                attempts: record.attempts,
            });
        }
    }
    let id = MoveId::new([4; 16]);
    out.push(Command::HostMove { host: host(4), id });
    out.push(Command::HostMoved { host: host(4), id });
    for at in [1, 77] {
        out.push(Command::Removed {
            shard: shard(at),
            directory: world.directory,
        });
    }
    out
}

/// Each command of [`commands`], alone and behind a `Resume` in one tick, reads the same outcome, halt and
/// unreleased actions on the reopened gate, rebuilt from the replaced gate's whole log, as on the replaced gate,
/// on the tick that takes it and on a tick 1,000 µs later. The halted gates are the ones the cases above build.
#[test]
fn the_gate_of_a_reopen_answers_each_command_as_the_gate_it_replaces() {
    for halted in [
        settled(),
        unreleased_canary(),
        abandoned(),
        retried_in_place(),
    ] {
        let name = halted.name;
        for command in commands(&halted) {
            for resumed in [false, true] {
                let mut sent = match resumed {
                    true => vec![resumption(), anew(command.clone())],
                    false => vec![command.clone()],
                };
                let mut standing = halted.replaced.clone();
                let mut gate = reopened(&halted.replaced, halted.bounds, halted.world.now_us);
                let (mut left, mut right) = (halted.world.clone(), halted.world.clone());
                for round in 0..2 {
                    let taken = std::mem::take(&mut sent);
                    let on_replaced = tick(&mut standing, &mut left, taken.clone());
                    let on_reopened = tick(&mut gate, &mut right, taken);
                    assert_eq!(
                        (on_reopened, gate.halt(), unreleased_rows(&gate)),
                        (on_replaced, standing.halt(), unreleased_rows(&standing)),
                        "{name}: {command:?}, behind a resume: {resumed}, tick {round}"
                    );
                    left.later(1_000);
                    right.later(1_000);
                }
            }
        }
    }
}

/// One tick of `commands` on the reopened gate behind its first rebuild, from `log`, beside one tick of the
/// replaced gate that takes an `Abandon` of each action of `ended` ahead of the same commands: each gate with
/// its tick's outcome, the decisions of the `Abandon`s left out.
fn ended_alike(
    (replaced, bounds): (&Gate, Bounds),
    world: &World,
    log: &[Action],
    ended: &[Action],
    commands: &[Command],
) -> [(Gate, TickOutcome); 2] {
    let mut standing = replaced.clone();
    let abandons = (ended.iter()).map(|action| Command::Abandon { id: action.id });
    let sent = abandons.chain(commands.iter().cloned()).collect();
    let mut on_replaced = tick(&mut standing, &mut world.clone(), sent);
    let accepted = vec![Decision::Accepted; ended.len()];
    assert_eq!(on_replaced.decisions[..ended.len()], accepted[..]);
    on_replaced.decisions.drain(..ended.len());
    on_replaced.details.drain(..ended.len());
    let mut gate = Gate::succeeding(bounds, replaced);
    let rebuilt = gate.rebuild(log.iter().copied(), [], None, world.now_us);
    assert_eq!(rebuilt, Ok(()));
    let on_reopened = tick(&mut gate, &mut world.clone(), commands.to_vec());
    [(standing, on_replaced), (gate, on_reopened)]
}

/// A restart resumed in place and took its retry, which stands unreleased as its release's canary when the halt
/// latches. The first rebuild behind the reopen whose log leaves the retry out ends it as an `Abandon` of it
/// ends it on the replaced gate: the retry stays abandoned in the canary's place, so behind a `Resume` the
/// release admits no further restart. A log that holds the replaced restart alone supplies its retry, which
/// stays unreleased. A rebuild that deletes the omitted retry keeps the replaced restart with no row in its
/// place: it reads no canary, admits host 1's next restart behind the `Resume`, and never proposes shard 1 at
/// its tenure again.
#[test]
fn the_first_rebuild_of_a_reopen_abandons_a_retry_that_its_log_leaves_out() {
    let mut world = solo();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    world.later(1);
    world.entry(1).exit = exit(first[0].id, resumed());
    tick(&mut replaced, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(unreleased_rows(&replaced), retry);
    alarmed(&mut replaced, &mut world);

    let resume = [resumption()];
    let [(standing, on_replaced), (gate, on_reopened)] =
        ended_alike((&replaced, bounds()), &world, &[], &retry, &resume);
    let waiting = (State::Verifying, Some(Reason::Canary));
    assert_eq!(
        (read(&on_replaced), on_replaced.admitted.len()),
        (waiting, 0),
        "behind the abandon of its canary's retry the replaced gate admits no further restart"
    );
    assert_eq!(
        (on_reopened, gate.halt(), gate.members()),
        (on_replaced, standing.halt(), standing.members()),
        "the retry that the log leaves out ends as its abandon ends it on the replaced gate"
    );

    let mut supplied = Gate::succeeding(bounds(), &replaced);
    let parent_alone = supplied.rebuild([first[0]], [], None, world.now_us);
    assert_eq!(
        (parent_alone, unreleased_rows(&supplied)),
        (Ok(()), retry),
        "a log that holds the replaced restart keeps the retry that stands in its place"
    );
}

/// A handoff of shard 5 stands unreleased when the halt latches. The first rebuild behind the reopen whose log
/// leaves it out ends it and keeps its row, so a copy of the `Handoff` behind a `Resume` answers from the
/// receipt with the first admission's action and admits nothing, as on the replaced gate behind the handoff's
/// `Abandon`. A rebuild that deletes the omitted row admits the copy as a new handoff.
#[test]
fn the_first_rebuild_of_a_reopen_keeps_the_receipt_of_a_handoff_that_its_log_leaves_out() {
    let mut world = solo();
    let mut replaced = gate();
    let command = handoff(&world, 5, 7);
    let moved = tick(&mut replaced, &mut world, vec![command.clone()]).admitted;
    assert_eq!(pairs(&moved), [(1, 5)]);
    alarmed(&mut replaced, &mut world);

    let under = [command.clone()];
    let [(_, halted_replaced), (halted, halted_reopened)] =
        ended_alike((&replaced, bounds()), &world, &[], &moved, &under);
    assert_eq!(
        (
            &halted_reopened.decisions,
            &halted_reopened.details,
            halted.halt()
        ),
        (
            &vec![Decision::Admitted(moved[0])],
            &vec![Some(Detail::Receipt)],
            Some(Reason::StoreRegression)
        ),
        "under the halt the copy answers from the receipt"
    );
    assert_eq!(halted_reopened, halted_replaced);

    let copy = [resumption(), command];
    let [(_, on_replaced), (gate, on_reopened)] =
        ended_alike((&replaced, bounds()), &world, &[], &moved, &copy);
    let answered = vec![Decision::Accepted, Decision::Admitted(moved[0])];
    assert_eq!(
        (&on_reopened.decisions, &on_reopened.details[1]),
        (&answered, &Some(Detail::Receipt)),
        "the copy answers from the receipt of the handoff's first admission"
    );
    assert_eq!(
        (on_reopened.admitted.len(), gate.unreleased().count()),
        (0, 0),
        "the copy admits no second handoff under the identity"
    );
    assert_eq!(on_reopened, on_replaced);
}

/// Under a spacing of 1,000 µs, host 1's restart stands unreleased when the halt latches two microseconds behind
/// its admission. The first rebuild behind the reopen whose log leaves the restart out keeps its row, so a
/// handoff of host 1's other shard three microseconds behind that admission reads `Spacing`, as on the replaced
/// gate behind the restart's `Abandon`. A rebuild that deletes the omitted row admits the handoff.
#[test]
fn the_first_rebuild_of_a_reopen_spaces_a_host_from_an_admission_that_its_log_leaves_out() {
    let mut world = solo();
    let mut replaced = rebuilt(spaced());
    let first = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    alarmed(&mut replaced, &mut world);
    world.later(1);
    assert_eq!(world.now_us, first[0].admitted_us + 3);
    resumed_in_place(&mut world, &first[0], first[0].id);

    let next = [resumption(), handoff(&world, 5, 7)];
    let [(_, on_replaced), (mut gate, on_reopened)] =
        ended_alike((&replaced, spaced()), &world, &[], &first, &next);
    let spaced_out = vec![Decision::Accepted, Decision::Refused(Reason::Spacing)];
    assert_eq!(
        (&on_reopened.decisions, on_reopened.admitted.len()),
        (&spaced_out, 0),
        "host 1's last admission stands three microseconds back"
    );
    assert_eq!(on_reopened, on_replaced);
    world.later(997);
    let command = handoff(&world, 5, 7);
    let past = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        pairs(&past.admitted),
        [(1, 5)],
        "1,000 µs behind that admission the handoff is admitted"
    );
}

/// Host 1's restart of shard 1 stands unreleased when the halt latches. A first rebuild behind the reopen whose
/// log leaves that restart out and holds a restart of shard 1 under its next tenure succeeds, since the logged
/// row is then the one unreleased row of the shard. A rebuild that checks its log against the rows it is about
/// to end refuses that log `Predecessor`.
#[test]
fn the_first_rebuild_of_a_reopen_checks_its_log_against_the_rows_that_stay_in_flight() {
    let mut world = solo();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    alarmed(&mut replaced, &mut world);
    let (at, generation, attempts) = first[0].shard;
    let later = Action {
        id: operation(9),
        shard: (at, generation, attempts + 1),
        ..first[0]
    };
    let mut both = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        (
            both.rebuild([first[0], later], [], None, world.now_us),
            unreleased_rows(&both),
            both.rebuilt()
        ),
        (Err(RebuildError::Predecessor(at)), first.clone(), false),
        "a log that holds both tenures of the shard is refused, and the refusal ends no row"
    );
    let mut gate = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        (
            gate.rebuild([later], [], None, world.now_us),
            unreleased_rows(&gate)
        ),
        (Ok(()), vec![later])
    );
}

#[test]
fn a_halted_gate_past_both_bounds_keeps_them_on_a_reopen_and_a_gate_in_a_new_process_clears_them() {
    let refusing = Decision::Refused(Reason::Inventory);
    let baseline = |at: u32| {
        let record = shard_record(at, 1, Some(3));
        Kept {
            shard: record.shard,
            owner: record.owner,
            generation: record.generation,
            attempts: record.attempts,
            marked: true,
            taken: None,
        }
    };
    let mut world = naming(MAX_HOSTS + 1);
    let row = logged(&world, 9, 2);
    let handed: Vec<Kept> = (100..=100 + MAX_SLOTS as u32).map(baseline).collect();
    let mut replaced = Gate::new(bounds());
    let seeded = replaced.rebuild([], [], Handover::owning(handed), world.now_us);
    let restored = replaced.rebuild([row], [], None, world.now_us);
    assert_eq!((seeded, restored), (Ok(()), Ok(())));
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        read(&halted),
        ALARMED,
        "the tick is refused at the bound of the omitted owners, reads one name past its bound and latches"
    );
    world.inputs.store_alarm = false;
    world.departed.clear();
    world.later(1);
    let removal = Command::Removed {
        shard: shard(100),
        directory: world.directory,
    };

    let mut gate = reopened(&replaced, bounds(), world.now_us);
    let kept = tick(
        &mut gate,
        &mut world.clone(),
        vec![resumption(), removal.clone()],
    );
    assert_eq!(
        (kept.decisions, gate.halt()),
        (vec![refusing, refusing], Some(Reason::StoreRegression)),
        "the reopened gate holds both bounds: it refuses the resume and the removal that would end them"
    );

    let mut anew = Gate::new(bounds());
    let log = unreleased_rows(&replaced);
    let taken = anew.rebuild(log, [], replaced.handover(), world.now_us);
    assert_eq!(taken, Ok(()));
    world.inputs.store_alarm = true;
    let halted = tick(&mut anew, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    world.later(1);
    let removed = tick(&mut anew, &mut world, vec![removal]);
    world.later(1);
    let resumed = tick(&mut anew, &mut world, vec![resumption()]);
    assert_eq!(
        (removed.decisions, resumed.decisions, anew.halt()),
        (vec![Decision::Accepted], vec![Decision::Accepted], None),
        "a gate in a new process holds no name, takes the removal and then the resume"
    );
}

/// Host 1's verified restart stands 22 µs back under a spacing of 1,000 µs when the halt latches. Behind a
/// `Resume` the replaced gate waits out that spacing, and the gate of a reopen under bounds with no spacing
/// admits host 1's next restart on that tick. A gate of a reopen that keeps the replaced gate's bounds waits as
/// the replaced gate does.
#[test]
fn the_gate_of_a_reopen_reads_its_rows_under_the_bounds_of_the_reopen() {
    let mut world = solo();
    let mut replaced = rebuilt(spaced());
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    alarmed(&mut replaced, &mut world);
    assert_eq!(world.now_us, canary[0].admitted_us + 22);

    let mut standing = replaced.clone();
    let held = tick(&mut standing, &mut world.clone(), vec![resumption()]);
    assert_eq!(
        (read(&held), held.admitted.len()),
        ((State::Verifying, Some(Reason::Spacing)), 0),
        "the replaced gate waits out its spacing of 1,000 µs"
    );
    let mut gate = reopened(&replaced, bounds(), world.now_us);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&resumed), pairs(&resumed.admitted)),
        ((State::Admitting, None), vec![(1, 5)]),
        "the bounds of the reopen hold no spacing"
    );
}

/// Host 4 stands under a move whose last whole reading the replaced gate holds when the halt latches. The gate
/// of the reopen holds the move under its identity with no time, behind its rebuild and behind its next tick,
/// and the move's `HostMoved` ends it. A gate of a reopen that keeps the reading shows its time behind the
/// rebuild.
#[test]
fn the_gate_of_a_reopen_holds_a_standing_move_with_no_time() {
    let id = MoveId::new([4; 16]);
    let listed = |gate: &Gate| gate.host_moves().collect::<Vec<Moving>>();
    let mut world = ownerless();
    let mut replaced = gate_with(2, 2);
    let wave = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let commands = vec![Command::HostMove { host: host(4), id }, start(B, wave)];
    let recorded = tick(&mut replaced, &mut world, commands);
    assert_eq!(recorded.decisions[0], Decision::Accepted);
    world.later(5);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    let read_earlier = Moving {
        host: host(4),
        id,
        read_us: Some(1_000),
        current: false,
        refusal: None,
    };
    assert_eq!(listed(&replaced), [read_earlier]);

    world.later(5);
    let mut gate = reopened(&replaced, pair(), world.now_us);
    let untimed = Moving {
        read_us: None,
        ..read_earlier
    };
    assert_eq!(listed(&gate), [untimed], "behind the rebuild");
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(listed(&gate), [untimed], "behind the next tick");
    world.later(1);
    let ended = tick(
        &mut gate,
        &mut world,
        vec![Command::HostMoved { host: host(4), id }],
    );
    assert_eq!(
        (ended.decisions, listed(&gate)),
        (vec![Decision::Accepted], Vec::new())
    );
}

/// A handoff of shard 1 stands unreleased when the halt latches. The rebuild of the reopened gate takes the
/// handoff's row from the log, and the gate holds what it held of the handoff's send. Where the phase never
/// sent it, the target's ownership at the next attempt is no act of the handoff: a `Resume` reads `Takeover`, as
/// on the replaced gate. Where the phase sent it ahead of the halt, the handoff explains that owner change and
/// the `Resume` latches nothing. A rebuild that counts each logged handoff as sent latches nothing in the first
/// row, and a reopen that forgets the sends latches `Takeover` in the second.
#[test]
fn the_gate_of_a_reopen_holds_a_handoff_as_sent_only_where_the_phase_sent_it() {
    for sent in [false, true] {
        let mut world = World::new();
        let mut replaced = gate();
        let command = handoff(&world, 1, 7);
        let admitted = replaced.tick(&world.observation(), vec![command]);
        assert_eq!(admitted_pairs(&admitted), [(1, 1)], "{sent}");
        world.later(1);
        if sent {
            tick(&mut replaced, &mut world, Vec::new());
            world.later(1);
        }
        world.inputs.store_alarm = true;
        let halted = replaced.tick(&world.observation(), Vec::new());
        assert_eq!(read(&halted), ALARMED, "{sent}");
        world.inputs.store_alarm = false;
        world.later(1);
        let mut gate = reopened(&replaced, bounds(), world.now_us);
        assert_eq!(unreleased_rows(&gate), admitted.admitted, "{sent}");

        world.omitted.push(shard(1));
        for each in [&mut replaced, &mut gate] {
            each.tick(&world.observation(), Vec::new());
        }
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.later(1);
        world.omitted.clear();
        for (name, each) in [("replaced", &mut replaced), ("reopened", &mut gate)] {
            let resumed = each.tick(&world.observation(), vec![resumption()]);
            assert_eq!(
                (resumed.decisions, each.halt()),
                (
                    vec![Decision::Accepted],
                    (!sent).then_some(Reason::Takeover)
                ),
                "{name}, sent {sent}: only a handoff the phase sent explains the owner change"
            );
        }
    }
}

#[test]
fn a_rebuild_stops_reading_its_log_at_the_first_row_it_refuses() {
    let world = solo();
    let unreported = Action {
        seen: None,
        ..logged(&world, 7, 1)
    };
    let mut read = 0;
    let log = [unreported, logged(&world, 8, 5)]
        .into_iter()
        .inspect(|_| read += 1);
    let mut gate = Gate::new(bounds());
    let refused = gate.rebuild(log, [], None, world.now_us);
    assert_eq!(
        (refused, read),
        (Err(RebuildError::Malformed(unreported.id)), 1)
    );
}

#[test]
fn a_halted_gate_fits_no_lower_cap_and_no_wider_spacing() {
    let caps = |hosts: u32, spacing_us: u64| {
        Bounds::new(hosts, 2, 10, 10_000, 5_000, 100, spacing_us, u64::MAX).unwrap()
    };
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    world.put(shard_record(7, 1, Some(3)));
    let mut replaced = rebuilt(caps(2, 5));
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    world.later(20);
    world.complete(&canary[0]);
    let first = tick(&mut replaced, &mut world, Vec::new()).admitted;
    world.later(1);
    let second = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(
        pairs(&[canary[0], first[0], second[0]]),
        [(1, 1), (1, 5), (2, 2)]
    );
    assert_eq!(
        replaced.fits(&caps(1, 9)),
        Ok(()),
        "a reopen over a gate with no halt gives a new gate"
    );
    world.later(20);
    world.complete(&first[0]);
    world.complete(&second[0]);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!((read(&halted), replaced.unreleased().count()), (ALARMED, 0));
    world.inputs.store_alarm = false;
    let fit = [caps(1, 5), caps(2, 6), caps(2, 5), caps(3, 0)].map(|to| replaced.fits(&to));
    assert_eq!(
        fit,
        [Err(Reason::HostCap), Err(Reason::Spacing), Ok(()), Ok(())],
        "a lower host cap, a wider spacing, the gate's own bounds, a higher host cap under a narrower spacing"
    );
    let fewer = Bounds::new(2, 1, 10, 10_000, 5_000, 100, 5, u64::MAX).unwrap();
    assert_eq!(
        replaced.fits(&fewer),
        Err(Reason::HandoffCap),
        "a lower handoff cap"
    );
    world.later(5);
    let mut gate = reopened(&replaced, caps(2, 5), world.now_us);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        pairs(&resumed.admitted),
        [(1, 7)],
        "under the gate's own host cap the wave admits a restart that host 1 owes"
    );

    let mut world = solo();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    let mut done = rebuilt(caps(2, 5));
    let installed = tick(&mut done, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(installed.state, State::Done);
    alarmed(&mut done, &mut world);
    assert_eq!(
        [caps(1, 5), caps(2, 6)].map(|to| done.fits(&to)),
        [Err(Reason::HostCap), Err(Reason::Spacing)],
        "a lower host cap fits no halted gate, whatever its wave reads"
    );
}

/// The replaced gate holds an installed `Rollback`, a standing move of host 4 and the receipt of a handoff when
/// the halt latches. Ahead of its rebuild the gate of the reopen answers a copy of each from what it holds:
/// `Accepted` for the `Rollback`, `Admitted` with the held action for the `Handoff` and `Accepted` for the
/// `HostMove`. It admits nothing and keeps the halt. The move's `HostMoved` ends the move, and a copy of that
/// `HostMoved` reads `Accepted` from the ended identity. A gate that holds none of this ahead of its rebuild
/// answers the `Handoff` and the move's commands `Refused` with `rebuilding`.
#[test]
fn the_gate_of_a_reopen_answers_a_copy_of_each_command_it_holds_ahead_of_its_rebuild() {
    let id = MoveId::new([4; 16]);
    let moved = Command::HostMove { host: host(4), id };
    let over = Command::HostMoved { host: host(4), id };
    let mut world = ownerless();
    world.records.remove(&shard(1));
    world.records.remove(&shard(5));
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, B);
    let mut replaced = gate_with(2, 2);
    let mut decided = Vec::new();
    let transfer = handoff(&world, 3, 7);
    let installed = rollback(A, u64::MAX - 1);
    for command in [installed.clone(), moved.clone(), transfer.clone()] {
        decided.extend(tick(&mut replaced, &mut world, vec![command]).decisions);
        world.later(1);
    }
    let held = unreleased_rows(&replaced);
    assert_eq!(pairs(&held), [(3, 3)]);
    let accepted = Decision::Accepted;
    assert_eq!(decided, [accepted, accepted, Decision::Admitted(held[0])]);
    alarmed(&mut replaced, &mut world);

    let mut gate = Gate::succeeding(pair(), &replaced);
    let copies = vec![installed, transfer, moved];
    let ahead = tick(&mut gate, &mut world, copies);
    assert_eq!(
        (ahead.decisions, ahead.admitted.len(), gate.halt()),
        (
            vec![accepted, Decision::Admitted(held[0]), accepted],
            0,
            Some(Reason::StoreRegression)
        )
    );
    assert_eq!(ahead.details[1], Some(Detail::Receipt));
    world.later(1);
    let closed = tick(&mut gate, &mut world, vec![over.clone()]);
    assert_eq!(
        (closed.decisions, gate.host_moves().count()),
        (vec![accepted], 0)
    );
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![over]);
    assert_eq!(
        (again.decisions, gate.rebuilt()),
        (vec![accepted], false),
        "the copy answers from the ended identity ahead of the rebuild"
    );
}

/// A gate of a reopen stands in its rebuild wait, where each tick reads `Held` with `rebuilding`, until its hold
/// alarm rises. The gate of a second reopen starts the alarm anew: its first tick raises none, and a tick one
/// hold-alarm bound later raises it. A gate of a reopen that keeps the replaced gate's start raises the alarm on
/// its first tick.
#[test]
fn the_gate_of_a_reopen_starts_its_hold_alarm_anew() {
    let waiting = (State::Held, Some(Reason::Rebuilding));
    let Halted {
        replaced,
        mut world,
        ..
    } = abandoned();
    let mut first = Gate::succeeding(bounds(), &replaced);
    let started = tick(&mut first, &mut world, Vec::new());
    world.later(5_000);
    let risen = tick(&mut first, &mut world, Vec::new());
    assert_eq!(
        [
            (read(&started), started.hold_alarm),
            (read(&risen), risen.hold_alarm)
        ],
        [(waiting, false), (waiting, true)],
        "the hold alarm of the bounds stands at 5,000 µs"
    );
    world.later(1);
    let mut second = Gate::succeeding(bounds(), &first);
    let anew = tick(&mut second, &mut world, Vec::new());
    world.later(5_000);
    let again = tick(&mut second, &mut world, Vec::new());
    assert_eq!(
        [
            (read(&anew), anew.hold_alarm),
            (read(&again), again.hold_alarm)
        ],
        [(waiting, false), (waiting, true)]
    );
}

/// The replaced gate rebuilt from a log of two restarts in flight, verified the second and holds the first, its
/// release's canary, unreleased when the halt latches. A first rebuild behind the reopen whose log leaves the
/// canary out abandons it in its place: behind a `Resume` the release admits no restart, as on the replaced gate
/// behind the canary's `Abandon`. A rebuild that deletes the canary's row reads the verified row as the canary
/// and admits the release's next restart.
#[test]
fn the_first_rebuild_of_a_reopen_keeps_a_canary_that_its_log_leaves_out_as_its_release_s_canary() {
    let Halted {
        replaced, world, ..
    } = unreleased_canary();
    let canary = unreleased_rows(&replaced);
    assert_eq!(canary.len(), 1);
    let resume = [resumption()];
    let [(_, on_replaced), (gate, on_reopened)] =
        ended_alike((&replaced, pair()), &world, &[], &canary, &resume);
    assert_eq!(
        (
            read(&on_reopened),
            on_reopened.admitted.len(),
            gate.unreleased().count()
        ),
        ((State::Verifying, Some(Reason::Canary)), 0, 0),
        "the abandoned canary stays its release's canary"
    );
    assert_eq!(on_reopened, on_replaced);
}

/// A gate rebuilt from a log that holds a restart alone stands halted while the restart is unreleased. The log of
/// the reopen holds that restart's retry and leaves the restart out: the retry stands in the restart's place, as
/// in any rebuild whose log holds a retry, and it is the gate's one unreleased row. A rebuild that abandons the
/// restart ahead of reading the retry refuses the log `Conflict`.
#[test]
fn the_first_rebuild_of_a_reopen_takes_a_logged_retry_in_the_place_of_the_row_it_holds() {
    let mut world = solo();
    let mut admitting = gate();
    let first = tick(&mut admitting, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    world.later(1);
    world.entry(1).exit = exit(first[0].id, resumed());
    tick(&mut admitting, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut admitting, &mut world, Vec::new()).admitted;
    assert_eq!(unreleased_rows(&admitting), retry);

    let mut replaced = Gate::new(bounds());
    assert_eq!(
        replaced.rebuild(first.clone(), [], None, world.now_us),
        Ok(())
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let installed = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!(
        (read(&installed), unreleased_rows(&replaced)),
        (ALARMED, first)
    );
    world.inputs.store_alarm = false;
    let mut gate = Gate::succeeding(bounds(), &replaced);
    assert_eq!(
        (
            gate.rebuild(retry.clone(), [], None, world.now_us),
            unreleased_rows(&gate)
        ),
        (Ok(()), retry)
    );
}

#[test]
fn a_halted_gate_fits_its_own_bounds_beside_a_row_that_a_later_rebuild_added() {
    let mut world = World::new();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    alarmed(&mut replaced, &mut world);
    let added = logged(&world, 9, 2);
    let later = replaced.rebuild([first[0], added], [], None, world.now_us);
    assert_eq!(
        (later, pairs(&unreleased_rows(&replaced))),
        (Ok(()), vec![(1, 1), (2, 2)]),
        "a later rebuild adds host 2's logged restart beside host 1's, under a host cap of one"
    );
    assert_eq!(
        replaced.fits(&bounds()),
        Ok(()),
        "the gate's own bounds fit whatever rows a rebuild added"
    );
}

#[test]
fn a_halted_gate_fits_its_own_bounds_beside_a_verified_restart_of_an_earlier_color() {
    let mut world = solo();
    world.records.remove(&shard(5));
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary[0]);
    let done = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&done), (State::Done, None));
    world.later(1);
    let next = tick(&mut replaced, &mut world, vec![rollback(B, u64::MAX - 1)]);
    assert_eq!(
        (next.decisions.clone(), pairs(&next.admitted)),
        (vec![Decision::Accepted], vec![(3, 3)]),
        "the install of color B follows the Done of color A's verified restart and admits host 3"
    );
    alarmed(&mut replaced, &mut world);
    assert_eq!(
        replaced.fits(&bounds()),
        Ok(()),
        "host 1 holds no slot of color B, and the gate's own bounds fit"
    );
}

#[test]
fn a_halted_gate_fits_no_lower_host_cap_beside_a_finished_host_s_abandoned_restart() {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    let mut replaced = rebuilt(pair());
    let canary = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    world.later(20);
    world.complete(&canary[0]);
    let fifth = tick(&mut replaced, &mut world, Vec::new()).admitted;
    world.later(1);
    let second = tick(&mut replaced, &mut world, Vec::new()).admitted;
    assert_eq!(
        pairs(&[canary[0], fifth[0], second[0]]),
        [(1, 1), (1, 5), (2, 2)]
    );
    world.later(20);
    world.complete(&fifth[0]);
    let finished = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(pairs(&finished.admitted), []);
    world.later(20);
    world.complete(&second[0]);
    let mut gained = world.records[&shard(3)];
    gained.owner = host(1);
    gained.standby = Some(host(4));
    gained.generation = ShardGeneration::new(gained.generation.get() + 1).unwrap();
    gained.attempts = 1;
    world.put(gained);
    let taken = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&taken), TAKEOVER);
    world.later(1);
    let mut order = tick(&mut replaced, &mut world, vec![resumption()]).admitted;
    world.later(1);
    order.extend(tick(&mut replaced, &mut world, Vec::new()).admitted);
    assert_eq!(
        pairs(&order),
        [(1, 3), (2, 6)],
        "behind the resume the wave restarts the shard that finished host 1 gained, then host 2's second"
    );
    let abandon = Command::Abandon { id: order[0].id };
    let abandoned = tick(&mut replaced, &mut world, vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    alarmed(&mut replaced, &mut world);
    assert_eq!(
        (
            replaced.flight(&world.clone().observation()).hosts,
            pairs(&unreleased_rows(&replaced))
        ),
        (vec![host(1), host(2)], vec![(2, 6)]),
        "host 1 holds its slot by the abandoned restart, beside host 2's unreleased one"
    );
    assert_eq!(
        replaced.fits(&bounds()),
        Err(Reason::HostCap),
        "two hosts stand in the flight, so the state fits no host cap of one"
    );
}

#[test]
fn the_first_rebuild_of_a_reopen_reads_its_log_ahead_to_one_row_past_the_bound() {
    let (mut world, action, retry) = retried();
    let other = world.records[&shard(5)];
    let row = Action {
        shard: (other.shard, other.generation, other.attempts),
        ..retry
    };
    let mut replaced = Gate::new(bounds());
    let both = replaced.rebuild([action, row], [], None, world.now_us);
    assert_eq!(both, Ok(()));
    alarmed(&mut replaced, &mut world);

    let bound = 4 * MAX_HOSTS;
    let last = std::iter::repeat_n(action, bound - 1).chain([row]);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let taken = gate.rebuild(last, [], None, world.now_us);
    assert_eq!(
        (taken, unreleased_rows(&gate)),
        (Ok(()), vec![action, row]),
        "a row at the log's last place within the bound supplies the row the gate holds"
    );

    let mut read = 0;
    let past = std::iter::repeat_n(action, 2 * bound).inspect(|_| read += 1);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let refused = gate.rebuild(past, [], None, world.now_us);
    assert_eq!(
        (refused, read, unreleased_rows(&gate)),
        (Err(RebuildError::Length), bound + 1, vec![action, row]),
        "a log past the bound is read to its first row past the bound, and the refusal ends no row"
    );
    let taken = gate.rebuild([action], [], None, world.now_us);
    assert_eq!(
        (taken, unreleased_rows(&gate)),
        (Ok(()), vec![action]),
        "the rebuild behind the refusal is still the first, and ends the row its log leaves out"
    );

    let unreported = Action {
        seen: None,
        ..action
    };
    let mut read = 0;
    let refused_first = std::iter::once(unreported)
        .chain(std::iter::repeat_n(action, 2 * bound))
        .inspect(|_| read += 1);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let refused = gate.rebuild(refused_first, [], None, world.now_us);
    assert_eq!(
        (refused, read, unreleased_rows(&gate)),
        (
            Err(RebuildError::Malformed(unreported.id)),
            bound + 1,
            vec![action, row]
        ),
        "a log past the bound whose first row the checks refuse was read ahead to its first row past the \
         bound: a read-ahead one row short has read `bound` rows at that refusal"
    );
}

#[test]
fn the_first_rebuild_of_a_reopen_abandons_a_row_that_no_logged_row_replaces_or_is_replaced_by() {
    let (mut world, action, retry) = retried();
    let other = world.records[&shard(5)];
    let row = Action {
        shard: (other.shard, other.generation, other.attempts),
        ..retry
    };
    let mut replaced = Gate::new(bounds());
    let both = replaced.rebuild([action, row], [], None, world.now_us);
    assert_eq!(
        (both, unreleased_rows(&replaced)),
        (Ok(()), vec![action, row])
    );
    alarmed(&mut replaced, &mut world);
    for kept in [action, row] {
        let mut gate = Gate::succeeding(bounds(), &replaced);
        let taken = gate.rebuild([kept], [], None, world.now_us);
        assert_eq!(
            (taken, unreleased_rows(&gate)),
            (Ok(()), vec![kept]),
            "the row under the retry identity names another shard, so neither row supplies the other"
        );
    }
}

#[test]
fn the_first_rebuild_of_a_reopen_reads_its_log_to_the_cursor_s_first_end() {
    struct Resuming(Vec<Option<Action>>);
    impl Iterator for Resuming {
        type Item = Action;
        fn next(&mut self) -> Option<Action> {
            match self.0.is_empty() {
                true => None,
                false => self.0.remove(0),
            }
        }
    }
    let mut world = World::new();
    let mut replaced = gate();
    let first = tick(&mut replaced, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    alarmed(&mut replaced, &mut world);
    let late = logged(&world, 9, 2);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    let cursor = Resuming(vec![Some(first[0]), None, Some(late)]);
    assert_eq!(gate.rebuild(cursor, [], None, world.now_us), Ok(()));
    assert_eq!(
        unreleased_rows(&gate),
        first,
        "the rebuild takes the rows ahead of the cursor's first end and no row behind it"
    );
}

#[test]
fn an_abandoned_retry_with_no_row_of_its_parent_holds_its_shard_s_tenure() {
    for reopen in [false, true] {
        let name = match reopen {
            false => "an abandon on the gate",
            true => "a first rebuild behind a reopen that leaves the retry out",
        };
        let (mut world, _, retry) = retried();
        world.entry(1).exit = None;
        let canary = logged(&world, 9, 5);
        let mut gate = Gate::new(bounds());
        let taken = gate.rebuild([canary, retry], [], None, world.now_us);
        assert_eq!(taken, Ok(()), "{name}");
        world.later(20);
        world.complete(&canary);
        let installed = tick(&mut gate, &mut world, vec![rollback(A, u64::MAX - 1)]);
        assert_eq!(
            (installed.decisions, unreleased_rows(&gate)),
            (vec![Decision::Accepted], vec![retry]),
            "{name}: the canary of shard 5 verifies, and the retry of shard 1 stands with no row of its parent"
        );
        let ended = match reopen {
            false => {
                world.later(1);
                let abandon = Command::Abandon { id: retry.id };
                tick(&mut gate, &mut world, vec![abandon])
            }
            true => {
                alarmed(&mut gate, &mut world);
                let mut kept = Gate::succeeding(bounds(), &gate);
                let rebuilt = kept.rebuild([], [], None, world.now_us);
                assert_eq!(rebuilt, Ok(()), "{name}");
                gate = kept;
                tick(&mut gate, &mut world, vec![resumption()])
            }
        };
        world.later(1);
        let same = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (
                ended.decisions.clone(),
                pairs(&ended.admitted),
                pairs(&same.admitted),
                gate.unreleased().count()
            ),
            (vec![Decision::Accepted], vec![], vec![], 0),
            "{name}: the wave proposes no restart of shard 1 at the tenure of the abandoned retry"
        );
        let mut record = world.records[&shard(1)];
        record.attempts += 1;
        world.put(record);
        let tenure = (record.shard, record.generation, record.attempts);
        world.later(1);
        let after = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            after
                .admitted
                .iter()
                .map(|action| action.shard)
                .collect::<Vec<_>>(),
            [tenure],
            "{name}: the wave restarts shard 1 at its next tenure"
        );
    }
}

#[test]
fn an_abandon_under_a_restart_s_first_id_ends_the_retry_that_the_gate_holds_alone() {
    let (mut world, action, retry) = retried();
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([retry], [], None, world.now_us), Ok(()));
    world.later(1);
    let abandon = Command::Abandon { id: action.id };
    let ended = tick(&mut gate, &mut world, vec![abandon.clone()]);
    assert_eq!(
        (ended.decisions, gate.unreleased().count()),
        (vec![Decision::Accepted], 0),
        "the gate holds the retry and no row of its parent, and the abandon of the parent's id ends the retry"
    );
    world.later(1);
    let copy = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(copy.decisions, [Decision::Accepted]);
}

#[test]
fn a_late_copy_of_a_handoff_answers_from_the_retry_that_the_gate_holds_alone() {
    let mut world = World::new();
    let mut first = gate();
    let command = handoff(&world, 1, 7);
    let moved = first
        .tick(&world.observation(), vec![command.clone()])
        .admitted;
    assert_eq!(pairs(&moved), [(1, 1)]);
    world.later(1);
    world.entry(1).exit = exit(moved[0].id, resumed());
    tick(&mut first, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut first, &mut world, Vec::new()).admitted;
    assert_eq!(
        retry
            .iter()
            .map(|row| (row.retry, row.shard))
            .collect::<Vec<_>>(),
        [(1, moved[0].shard)],
        "the handoff resumed in place and took its retry"
    );
    world.entry(1).exit = None;

    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([retry[0]], [], None, world.now_us), Ok(()));
    world.later(1);
    let abandon = Command::Abandon { id: retry[0].id };
    let ended = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (ended.decisions, gate.unreleased().count()),
        (vec![Decision::Accepted], 0)
    );
    let mut record = world.records[&shard(1)];
    record.attempts += 1;
    world.put(record);
    world.entry(1).serving = Some(Serving::Recovering);
    world.later(1);
    let renamed = handoff(&world, 1, 7);
    let other = tick(&mut gate, &mut world, vec![renamed]);
    assert_eq!(
        (other.decisions, other.admitted.len()),
        (vec![Decision::Refused(Reason::Unknown)], 0),
        "the id names the retry's handoff, so a handoff under it at the record's next attempt is refused"
    );
    world.later(1);
    let late = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        (
            late.decisions,
            late.details,
            late.admitted.len(),
            gate.unreleased().count()
        ),
        (
            vec![Decision::Admitted(retry[0])],
            vec![Some(Detail::Receipt)],
            0,
            0
        ),
        "the copy answers from the row of the handoff's retry and admits no second transfer"
    );
}

#[test]
fn a_row_of_another_shard_under_a_retry_identity_stands_for_no_missing_parent() {
    let (mut world, action, retry) = retried();
    world.entry(1).exit = None;
    let other = world.records[&shard(5)];
    let row = Action {
        shard: (other.shard, other.generation, other.attempts),
        ..retry
    };
    let mut gate = Gate::new(bounds());
    assert_eq!(gate.rebuild([row], [], None, world.now_us), Ok(()));
    world.later(1);
    let abandon = Command::Abandon { id: action.id };
    let named = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (named.decisions, unreleased_rows(&gate)),
        (vec![Decision::Refused(Reason::Unknown)], vec![row]),
        "the row restarts shard 5, so an abandon under the id of shard 1's restart names no row"
    );
    world.later(1);
    let installed = tick(&mut gate, &mut world, vec![rollback(A, u64::MAX - 1)]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    world.later(20);
    world.complete(&row);
    let mut admitted = tick(&mut gate, &mut world, Vec::new()).admitted;
    world.later(1);
    admitted.extend(tick(&mut gate, &mut world, Vec::new()).admitted);
    assert_eq!(
        admitted
            .iter()
            .map(|next| (next.id, next.shard))
            .collect::<Vec<_>>(),
        [(action.id, action.shard)],
        "the wave restarts shard 1 at its tenure under the first identity, which the gate holds no row of"
    );
}

#[test]
fn a_halted_gate_names_the_one_cap_that_a_reopen_lowers() {
    let caps = |hosts: u32, handoffs: u32| {
        Bounds::new(hosts, handoffs, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap()
    };
    let mut world = solo();
    let mut gate = rebuilt(caps(3, 2));
    let first = tick(&mut gate, &mut world, vec![rollback(A, u64::MAX - 1)]).admitted;
    assert_eq!(pairs(&first), [(1, 1)]);
    alarmed(&mut gate, &mut world);
    assert_eq!(
        [caps(2, 2), caps(3, 1), caps(3, 2), caps(4, 3)].map(|to| gate.fits(&to)),
        [
            Err(Reason::HostCap),
            Err(Reason::HandoffCap),
            Ok(()),
            Ok(())
        ],
        "a host cap of two under the gate's three, a handoff cap of one under its two, its own caps, higher caps"
    );
}

#[test]
fn a_rebuild_that_ends_the_gate_s_last_row_leaves_the_next_tick_engaged() {
    let mut world = World::new();
    let mut replaced = gate();
    let command = handoff(&world, 1, 7);
    let moved = replaced.tick(&world.observation(), vec![command]).admitted;
    assert_eq!(pairs(&moved), [(1, 1)]);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = replaced.tick(&world.observation(), Vec::new());
    assert_eq!(
        read(&halted),
        ALARMED,
        "the store halt latches ahead of the handoff's first copy, so the handoff explains no owner"
    );
    world.inputs.store_alarm = false;
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    world.later(1);

    let mut standing = replaced.clone();
    let abandon = Command::Abandon { id: moved[0].id };
    let abandoned = standing.tick(&world.observation(), vec![abandon]);
    assert_eq!(abandoned.decisions, [Decision::Accepted]);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
    gate.tick(&world.observation(), Vec::new());
    assert_eq!(
        (gate.unreleased().count(), standing.unreleased().count()),
        (0, 0),
        "the rebuild and the abandon each end the gate's one unreleased row"
    );
    world.later(1);
    let on_replaced = standing.tick(&world.observation(), vec![resumption()]);
    let on_reopened = gate.tick(&world.observation(), vec![resumption()]);
    assert_eq!(
        (read(&on_replaced), read(&on_reopened)),
        (TAKEOVER, TAKEOVER),
        "the tick behind the rebuild begins engaged, as the replaced gate's tick with the abandon does, and notes host 3"
    );
}

#[test]
fn a_sent_handoff_that_a_reopen_s_log_leaves_out_explains_no_ownership_of_its_target() {
    use crate::failover::report::Restart;
    let refused = ExitStatus::Restarting(Restart::TransferRefused);
    let rows = [
        ("the target at the attempt the handoff wrote", false, None),
        ("the target serving at that attempt", true, None),
        (
            "the source reporting the transfer refused",
            false,
            Some(refused),
        ),
        (
            "the source reporting a resume in place",
            false,
            Some(resumed()),
        ),
    ];
    for (name, taken, left) in rows {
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
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "tick 2: the store alarm latches");
        world.inputs.store_alarm = false;
        let admitted = world.entries[&shard(1)];
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        if taken {
            let entry = serving_entry(&world.records[&shard(1)]);
            world.entries.insert(shard(1), entry);
        }
        if let Some(status) = left {
            let entry = VolumeEntry {
                exit: exit(moved[0].id, status),
                ..admitted
            };
            world.departed.push((host(1), entry));
        }
        world.later(1);
        let mut standing = replaced.clone();
        let abandon = Command::Abandon { id: moved[0].id };
        let abandoned = tick(&mut standing, &mut world.clone(), vec![abandon]);
        let mut gate = Gate::succeeding(bounds(), &replaced);
        assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
        tick(&mut gate, &mut world.clone(), Vec::new());
        assert_eq!(
            (
                abandoned.decisions,
                standing.unreleased().count(),
                gate.unreleased().count()
            ),
            (vec![Decision::Accepted], 0, 0),
            "tick 3, {name}: the record names host 3 at the next attempt; the replaced gate takes an \
             abandon of the handoff, and the gate of the reopen ticks behind a rebuild from an empty log"
        );
        world.later(1);
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let on_reopened = tick(&mut gate, &mut world, vec![resumption()]);
        let expected = match taken || left.is_some() {
            true => TAKEOVER,
            false => (State::Idle, Some(Reason::NoWave)),
        };
        assert_eq!(
            (read(&on_replaced), read(&on_reopened)),
            (expected, TAKEOVER),
            "tick 4, {name}: a resume. On the replaced gate the handoff explains host 3 at the attempt \
             it wrote, and a target serving at that attempt, a refused transfer and a resume in place \
             each end that. On the gate of the reopen the handoff that the rebuild ended explains \
             nothing, so host 3 reads as a takeover in every row"
        );
    }
}

#[test]
fn a_displaced_handoff_that_a_reopen_s_log_leaves_out_explains_no_owner_change() {
    use crate::failover::report::{EndedExit, Phase};
    let rows = [
        ("the target at the attempt the handoff wrote", None),
        ("the source's present exit overtaken", Some(false)),
        ("the source's ended exit overtaken", Some(true)),
    ];
    for (name, ended) in rows {
        let mut world = World::new();
        for hosted in world.hosts.values_mut() {
            hosted.schema = 10;
        }
        let mut replaced = gate();
        let command = handoff(&world, 1, 7);
        let moved = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(pairs(&moved), [(1, 1)], "{name}");
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "{name}");
        world.inputs.store_alarm = false;
        let admitted = world.entries[&shard(1)];
        let (_, generation, attempts) = moved[0].shard;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        let overtaken = exit(moved[0].id, ExitStatus::Overtaken);
        let left = ended.map(|ended| match ended {
            false => VolumeEntry {
                exit: overtaken,
                ..admitted
            },
            true => VolumeEntry {
                role: Some(RecordedRole::Unrecorded),
                phase: Some(Phase::Standby),
                ended_exit: overtaken.map(|exit| EndedExit {
                    exit,
                    tenure: (generation, ActivatedEpoch::new(attempts * 2).unwrap()),
                    withdrawal: Some(Withdrawal::Planned),
                }),
                ..VolumeEntry::unobserved(admitted.volume, admitted.shard)
            },
        });
        world.departed.extend(left.map(|entry| (host(1), entry)));
        world.later(1);
        let mut gate = Gate::succeeding(bounds(), &replaced);
        assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
        tick(&mut gate, &mut world.clone(), Vec::new());
        assert_eq!(gate.unreleased().count(), 0, "{name}");
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(read(&resumed), TAKEOVER, "{name}");
    }
}

#[test]
fn a_resume_in_the_rebuild_wait_leaves_the_halt_of_an_action_past_its_progress_bound() {
    let overdue = Some(Reason::ProgressUnverified);
    let mut world = World::new();
    let mut replaced = gate();
    let command = handoff(&world, 1, 7);
    let moved = (replaced.tick(&world.observation(), vec![command])).admitted;
    assert_eq!(
        (
            pairs(&moved),
            replaced.deliverable(moved[0].id, &world.observation())
        ),
        (vec![(1, 1)], Ok(())),
        "tick 1: the handoff of shard 1 from host 1 to host 3 is admitted, and its view passes a first copy"
    );
    world.later(10_001);
    let late = replaced.tick(&world.observation(), Vec::new());
    assert_eq!(
        read(&late),
        (State::Halted, overdue),
        "tick 2: the handoff stands unverified past the progress bound behind that copy"
    );
    let mut gate = Gate::succeeding(bounds(), &replaced);
    world.later(1);
    let resumed = gate.tick(&world.observation(), vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt(), gate.rebuilt()),
        (vec![Decision::Accepted], overdue, false),
        "tick 3: a resume in the rebuild wait of the reopen, with the handoff still unverified"
    );
    let mut second = Gate::succeeding(bounds(), &gate);
    let log = unreleased_rows(&gate);
    assert_eq!(second.rebuild(log, [], None, world.now_us), Ok(()));
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    world.later(1);
    let under = second.tick(&world.observation(), Vec::new());
    assert_eq!(
        read(&under),
        (State::Halted, overdue),
        "tick 4: behind a second reopen and its rebuild from the log, the record names host 3"
    );
    world.later(1);
    let commands = vec![Command::Abandon { id: moved[0].id }, resumption()];
    let ended = second.tick(&world.observation(), commands);
    assert_eq!(
        read(&ended),
        TAKEOVER,
        "tick 5: an abandon and a resume. The gate holds the handoff as unsent, so host 3 took the shard over"
    );
    world.later(1);
    let again = second.tick(&world.observation(), vec![resumption()]);
    assert_eq!(
        (again.decisions, second.halt()),
        (vec![Decision::Accepted], None),
        "tick 6: one further resume ends that halt"
    );
}

#[test]
fn a_handoff_that_a_rebuild_ended_explains_no_owner_change_behind_its_first_fitting_tick() {
    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut replaced = rebuilt(pair());
    let command = handoff(&world, 1, 7);
    let first = tick(&mut replaced, &mut world, vec![command]).admitted;
    world.later(1);
    let command = handoff(&world, 2, 8);
    let second = tick(&mut replaced, &mut world, vec![command]).admitted;
    assert_eq!(
        pairs(&[first[0], second[0]]),
        [(1, 1), (2, 2)],
        "ticks 1 and 2: the handoffs of shard 1 to host 3 and of shard 2 to host 4 are admitted and sent"
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED, "tick 3: the store alarm latches");
    world.inputs.store_alarm = false;
    let mut gate = Gate::succeeding(pair(), &replaced);
    assert_eq!(gate.rebuild([second[0]], [], None, world.now_us), Ok(()));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (
            resumed.decisions,
            gate.halt(),
            pairs(&unreleased_rows(&gate))
        ),
        (vec![Decision::Accepted], None, vec![(2, 2)]),
        "tick 4: behind a rebuild whose log leaves the first handoff out, a resume, with host 1 still the owner"
    );
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    world.later(1);
    assert_eq!(
        gate.deliverable(second[0].id, &world.observation()),
        Err(Reason::Takeover),
        "a view that no tick read names host 3 owner of shard 1: the ended handoff explains it no longer"
    );
    assert_eq!(gate.halt(), None);
    let mut ticked = gate.clone();
    let taken = tick(&mut ticked, &mut world, Vec::new());
    assert_eq!(
        read(&taken),
        TAKEOVER,
        "tick 5: a tick of that view latches the takeover"
    );
}

#[test]
fn a_refused_tick_keeps_a_report_against_an_unreleased_handoff_and_none_against_one_a_rebuild_ended()
 {
    use super::complete::crowd;
    use crate::failover::report::Restart;
    let refused = ExitStatus::Restarting(Restart::TransferRefused);
    let rows = [
        ("the transfer refused", Some(refused)),
        ("a resume in place", Some(resumed())),
        ("no report", None),
    ];
    for (name, left) in rows {
        let mut world = World::new();
        world.records.remove(&shard(5));
        let extra = crowd(&mut world);
        let mut replaced = rebuilt(pair());
        let command = handoff(&world, 1, 7);
        let moved = tick(&mut replaced, &mut world, vec![command]).admitted;
        world.later(1);
        let command = handoff(&world, 2, 8);
        let other = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(
            pairs(&[moved[0], other[0]]),
            [(1, 1), (2, 2)],
            "ticks 1 and 2: the handoffs of shard 1 to host 3 and of shard 2 to host 4 are admitted and sent"
        );
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "tick 3: the store alarm latches");
        world.inputs.store_alarm = false;
        let mut standing = replaced.clone();
        let mut gate = Gate::succeeding(pair(), &replaced);
        assert_eq!(gate.rebuild([other[0]], [], None, world.now_us), Ok(()));
        world.later(1);
        world.omitted.clone_from(&extra);
        if let Some(status) = left {
            world.entry(1).exit = exit(moved[0].id, status);
        }
        let over = tick(&mut gate, &mut world.clone(), vec![resumption()]);
        let beside = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let refused = vec![Decision::Refused(Reason::Inventory)];
        assert_eq!(
            (over.decisions, beside.decisions),
            (refused.clone(), refused),
            "tick 4, {name}: the view omits one baseline more than the bound, and host 1 reports the \
             named exit of the first handoff"
        );
        world.omitted.clear();
        world.entry(1).exit = None;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.later(1);
        let abandon = Command::Abandon { id: moved[0].id };
        tick(&mut standing, &mut world.clone(), vec![abandon]);
        tick(&mut gate, &mut world.clone(), Vec::new());
        world.later(1);
        tick(&mut standing, &mut world.clone(), vec![resumption()]);
        tick(&mut gate, &mut world, vec![resumption()]);
        let expected = left.map(|_| Reason::Takeover);
        assert_eq!(
            (standing.halt(), gate.halt(), gate.unreleased().count()),
            (expected, Some(Reason::Takeover), 1),
            "tick 6, {name}: a resume behind the tick that names host 3 owner at the next attempt, with \
             the report of tick 4 gone and the second handoff still in flight. The replaced gate held \
             the first handoff unreleased on tick 4 and kept the report it read against it, so that \
             handoff explains host 3 only where no report showed. The gate of the reopen read nothing \
             of the handoff that its rebuild ended, which explains nothing"
        );
    }
}

#[test]
fn a_takeover_that_a_report_shows_of_a_handoff_the_rebuild_ended_halts_the_gate_of_a_reopen() {
    for (halted, resumed) in [(true, false), (false, false), (false, true)] {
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
        assert_eq!(read(&alarmed), ALARMED, "tick 2: the store alarm latches");
        world.inputs.store_alarm = false;
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        let record = *record;
        world.later(1);
        tick(&mut replaced, &mut world, Vec::new());
        let recorded: Vec<Kept> = (replaced.kept())
            .filter(|kept| kept.shard == shard(1))
            .collect();
        assert_eq!(
            recorded
                .iter()
                .map(|kept| (kept.owner, kept.marked))
                .collect::<Vec<_>>(),
            [(host(3), false)],
            "tick 3: the record names host 3 at the attempt the handoff wrote, and the gate records host 3"
        );
        let mut standing = replaced.clone();
        let mut gate = Gate::succeeding(bounds(), &replaced);
        if !halted {
            world.later(1);
            let early = vec![resumption()];
            tick(&mut standing, &mut world.clone(), early.clone());
            tick(&mut gate, &mut world.clone(), early);
            assert_eq!((standing.halt(), gate.halt()), (None, None));
        }
        assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
        world.entries.insert(shard(1), serving_entry(&record));
        world.later(1);
        let abandon = Command::Abandon { id: moved[0].id };
        let early = vec![resumption(); usize::from(resumed)];
        let both = [vec![abandon], early.clone()].concat();
        let on_replaced = tick(&mut standing, &mut world.clone(), both);
        let on_reopened = tick(&mut gate, &mut world.clone(), early);
        if !halted {
            let accepted = [
                vec![Decision::Accepted; 1 + usize::from(resumed)],
                vec![Decision::Accepted; usize::from(resumed)],
            ];
            assert_eq!(
                (
                    read(&on_replaced),
                    read(&on_reopened),
                    [on_replaced.decisions, on_reopened.decisions]
                ),
                (TAKEOVER, TAKEOVER, accepted),
                "tick 4, with the store halt resumed ahead of the rebuild, resume on this tick \
                 {resumed}: host 3 serves at that attempt. The replaced gate takes an abandon, and where \
                 resume on this tick holds each gate takes a resume behind it, which leaves the \
                 takeover latched"
            );
        }
        world.later(1);
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let on_reopened = tick(&mut gate, &mut world.clone(), vec![resumption()]);
        let expected = match halted {
            true => TAKEOVER,
            false => (State::Idle, Some(Reason::NoWave)),
        };
        assert_eq!(
            (read(&on_replaced), read(&on_reopened)),
            (expected, expected),
            "tick 5, halted {halted}, resume on tick 4 {resumed}: a resume behind the tick on which \
             host 3's report showed it serving"
        );
        world.later(1);
        tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            gate.halt(),
            None,
            "halted {halted}: one further resume ends the halt"
        );
    }
}

#[test]
fn a_delivery_check_ahead_of_the_first_tick_behind_a_rebuild_reads_the_handoff_the_rebuild_ended() {
    for served in [false, true] {
        let mut world = World::new();
        world.records.remove(&shard(5));
        let mut replaced = rebuilt(pair());
        let command = handoff(&world, 1, 7);
        let first = tick(&mut replaced, &mut world, vec![command]).admitted;
        world.later(1);
        let command = handoff(&world, 2, 8);
        let second = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(
            pairs(&[first[0], second[0]]),
            [(1, 1), (2, 2)],
            "ticks 1 and 2: the handoffs of shard 1 to host 3 and of shard 2 to host 4 are admitted and sent"
        );
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "tick 3: the store alarm latches");
        world.inputs.store_alarm = false;
        let mut gate = Gate::succeeding(pair(), &replaced);
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt(), gate.rebuilt()),
            (vec![Decision::Accepted], None, false),
            "tick 4: a resume in the rebuild wait of the reopen ends the store halt"
        );
        assert_eq!(gate.rebuild([second[0]], [], None, world.now_us), Ok(()));
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        if served {
            let entry = serving_entry(&world.records[&shard(1)]);
            world.entries.insert(shard(1), entry);
        }
        world.later(1);
        let expected = Err(Reason::Takeover);
        let checks = [(); 2].map(|()| gate.deliverable(second[0].id, &world.observation()));
        assert_eq!(
            checks, [expected; 2],
            "served {served}: ahead of the first tick behind the rebuild, two delivery checks of the second \
             handoff on a view that names host 3 owner of shard 1 at the attempt the first handoff wrote"
        );
        let ticked = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (ticked.state == State::Halted, gate.halt()),
            (true, Some(Reason::Takeover)),
            "served {served}: tick 5 reads that view as the delivery checks did. The handoff that the \
             rebuild ended explains nothing, whether host 3 serves or not"
        );
    }
}

#[test]
fn a_refused_tick_behind_a_rebuild_leaves_the_handoff_the_rebuild_ended_to_the_first_fitting_tick()
{
    use super::complete::crowd;
    let inventory = (State::Held, Some(Reason::Inventory));
    for served in [false, true] {
        let mut world = World::new();
        world.records.remove(&shard(5));
        let extra = crowd(&mut world);
        let mut replaced = rebuilt(pair());
        let command = handoff(&world, 1, 7);
        let first = tick(&mut replaced, &mut world, vec![command]).admitted;
        world.later(1);
        let command = handoff(&world, 2, 8);
        let second = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(pairs(&[first[0], second[0]]), [(1, 1), (2, 2)]);
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "tick 3: the store alarm latches");
        world.inputs.store_alarm = false;
        let mut gate = Gate::succeeding(pair(), &replaced);
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt(), gate.rebuilt()),
            (vec![Decision::Accepted], None, false),
            "tick 4: a resume in the rebuild wait of the reopen ends the store halt"
        );
        assert_eq!(gate.rebuild([second[0]], [], None, world.now_us), Ok(()));
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.omitted.clone_from(&extra);
        for refused in 5..=6 {
            world.later(1);
            let over = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (read(&over), gate.halt()),
                (inventory, None),
                "tick {refused}, refused at the bound: host 3 owns shard 1 at the attempt the first handoff \
                 wrote, and the refused tick halts for nothing"
            );
        }
        world.omitted.clear();
        if served {
            let entry = serving_entry(&world.records[&shard(1)]);
            world.entries.insert(shard(1), entry);
        }
        world.later(1);
        let fitting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&fitting),
            TAKEOVER,
            "served {served}: tick 7, the first fitting tick behind the rebuild, reads the ended handoff. \
             It explains nothing there, whether host 3 serves or not"
        );
    }
}

#[test]
fn a_handoff_that_a_rebuild_ended_explains_no_owner_change_on_the_tick_that_lists_its_shard_again()
{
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
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED, "tick 2: the store alarm latches");
    world.inputs.store_alarm = false;
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    world.omitted.push(shard(1));
    world.later(1);
    let mut standing = replaced.clone();
    let abandon = Command::Abandon { id: moved[0].id };
    let abandoned = tick(&mut standing, &mut world.clone(), vec![abandon]);
    let mut gate = Gate::succeeding(bounds(), &replaced);
    assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
    tick(&mut gate, &mut world.clone(), Vec::new());
    assert_eq!(
        (abandoned.decisions, gate.unreleased().count()),
        (vec![Decision::Accepted], 0),
        "tick 3: the view omits shard 1 on the tick of the abandon and of the reopened gate's first tick"
    );
    world.omitted.clear();
    world.later(1);
    let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
    let on_reopened = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&on_replaced), read(&on_reopened)),
        (TAKEOVER, TAKEOVER),
        "tick 4: a resume on the tick that lists shard 1 under host 3, one tick behind the ended handoff's"
    );
}

const WAITING: (State, Option<Reason>) = (State::Verifying, None);

fn two_handoffs(mut world: World) -> (World, Gate, [Action; 2]) {
    world.records.remove(&shard(5));
    let mut gate = rebuilt(pair());
    let command = handoff(&world, 1, 7);
    let first = tick(&mut gate, &mut world, vec![command]).admitted;
    world.later(1);
    let command = handoff(&world, 2, 8);
    let second = tick(&mut gate, &mut world, vec![command]).admitted;
    assert_eq!(
        pairs(&[first[0], second[0]]),
        [(1, 1), (2, 2)],
        "ticks 1 and 2: the handoffs of shard 1 to host 3 and of shard 2 to host 4 are admitted and sent"
    );
    (world, gate, [first[0], second[0]])
}

fn two_sent(world: World, kept: bool) -> (World, Gate, [Action; 2]) {
    let (mut world, mut gate, moved) = two_handoffs(world);
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED, "tick 3: the store alarm latches");
    world.inputs.store_alarm = false;
    if kept {
        world.later(1);
        world.omitted.push(shard(1));
        tick(&mut gate, &mut world, Vec::new());
        world.omitted.clear();
    }
    assert_eq!(
        recorded(&gate),
        [(host(1), kept)],
        "tick 4, kept {kept}: where kept holds, the view omits shard 1 and host 1 is its kept baseline"
    );
    (world, gate, moved)
}

fn named_owner(world: &mut World, owner: u64, bumps: u32) {
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(owner);
    record.attempts += bumps;
    record.standby = None;
}

fn target_recovered(world: &mut World) {
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += 1;
    let session = session_of(record.generation.get() as u32, record.attempts * 2);
    record.checkpoint = Some(NamedCheckpoint {
        session,
        ..NamedCheckpoint::default()
    });
    let mut entry = serving_entry(record);
    entry.recovery.kind = Some(RecoveryKind::Lineage);
    world.entries.insert(shard(1), entry);
    world.renew(host(3));
}

fn twins(halted: &Gate, second: Action, now_us: u64) -> (Gate, Gate) {
    let mut reopened = Gate::succeeding(pair(), halted);
    assert_eq!(reopened.rebuild([second], [], None, now_us), Ok(()));
    (halted.clone(), reopened)
}

fn recorded(gate: &Gate) -> Vec<(Host, bool)> {
    (gate.kept())
        .filter(|kept| kept.shard == shard(1))
        .map(|kept| (kept.owner, kept.marked))
        .collect()
}

#[test]
fn a_report_against_a_handoff_behind_the_tick_that_read_its_target_as_owner_halts_behind_the_resume()
 {
    use super::complete::crowd;
    use crate::failover::report::Restart;
    let refusal = ExitStatus::Restarting(Restart::TransferRefused);
    let rows = [
        (
            "the source reports the transfer refused",
            Some(refusal),
            false,
        ),
        (
            "the source reports a resume in place",
            Some(resumed()),
            false,
        ),
        (
            "the target serves at the attempt the handoff wrote",
            None,
            true,
        ),
        ("no report shows", None, false),
    ];
    for (name, left, serves) in rows {
        for over in [true, false] {
            let mut world = World::new();
            let extra = crowd(&mut world);
            let (mut world, mut replaced, [first, second]) = two_sent(world, false);
            let admitted = world.entries[&shard(1)];
            named_owner(&mut world, 3, 1);
            world.later(1);
            let explained = tick(&mut replaced, &mut world, Vec::new());
            assert_eq!(
                (read(&explained), recorded(&replaced)),
                (ALARMED, vec![(host(3), false)]),
                "tick 5, {name}, refused tick {over}: the record names host 3 owner of shard 1 at the \
                 attempt the first handoff wrote, ahead of either host's report. The sent handoff \
                 explains it, and the gate records host 3"
            );
            let (mut standing, mut gate) = twins(&replaced, second, world.now_us);
            if let Some(status) = left {
                let entry = VolumeEntry {
                    exit: exit(first.id, status),
                    ..admitted
                };
                world.departed.push((host(1), entry));
            }
            if serves {
                let entry = serving_entry(&world.records[&shard(1)]);
                world.entries.insert(shard(1), entry);
            }
            if over {
                world.omitted.clone_from(&extra);
            }
            world.later(1);
            let abandon = Command::Abandon { id: first.id };
            let (on_standing, on_gate, answers) = match over {
                true => {
                    let refused = vec![Decision::Refused(Reason::Inventory)];
                    (vec![resumption()], vec![resumption()], refused)
                }
                false => (vec![abandon.clone()], Vec::new(), vec![Decision::Accepted]),
            };
            let on_replaced = tick(&mut standing, &mut world.clone(), on_standing);
            let on_reopened = tick(&mut gate, &mut world.clone(), on_gate);
            assert_eq!(
                (on_replaced.decisions, on_reopened.decisions.len()),
                (answers, usize::from(over)),
                "tick 6, {name}, refused tick {over}: the report against the first handoff shows. Where \
                 refused tick holds, the view omits one baseline more than the bound and each gate \
                 refuses a resume; else the replaced gate takes an abandon of the handoff and the gate \
                 of the reopen ticks behind a rebuild whose log leaves it out"
            );
            world.omitted.clear();
            world.departed.clear();
            world.entries.insert(shard(1), admitted);
            world.later(1);
            let on_standing = match over {
                true => vec![abandon, resumption()],
                false => vec![resumption()],
            };
            let on_replaced = tick(&mut standing, &mut world.clone(), on_standing);
            let on_reopened = tick(&mut gate, &mut world.clone(), vec![resumption()]);
            let on_standing = match left.is_some() || serves {
                true => TAKEOVER,
                false => WAITING,
            };
            assert_eq!(
                (read(&on_replaced), read(&on_reopened)),
                (on_standing, TAKEOVER),
                "tick 7, {name}, refused tick {over}: a resume on a view that lists every shard, with that \
                 report gone and host 3 still the owner. Where refused tick holds, the replaced gate \
                 takes the abandon ahead of the resume. The replaced gate halts for the report it read \
                 of its unreleased handoff. The gate of the reopen halts in every row, since the \
                 handoff that its rebuild ended explains nothing of the owner it holds"
            );
            world.later(1);
            let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
            let on_reopened = tick(&mut gate, &mut world, vec![resumption()]);
            assert_eq!(
                (
                    read(&on_replaced),
                    read(&on_reopened),
                    standing.halt(),
                    gate.halt()
                ),
                (WAITING, WAITING, None, None),
                "tick 8, {name}, refused tick {over}: one further resume ends that halt"
            );
        }
    }
}

#[test]
fn a_refusal_read_of_a_standing_handoff_behind_its_target_s_ownership_halts_on_the_tick_that_reads_it()
 {
    use super::complete::crowd;
    use crate::failover::report::Restart;
    for over in [false, true] {
        let mut world = World::new();
        let extra = crowd(&mut world);
        let (mut world, mut gate, [first, second]) = two_handoffs(world);
        let admitted = world.entries[&shard(1)];
        named_owner(&mut world, 3, 1);
        world.later(1);
        let explained = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&explained), recorded(&gate)),
            (WAITING, vec![(host(3), false)]),
            "tick 3, refused tick {over}: the record names host 3 owner of shard 1 at the attempt the first \
             handoff wrote, ahead of either host's report. The sent handoff explains it, and the gate \
             records host 3"
        );
        let entry = VolumeEntry {
            exit: exit(first.id, ExitStatus::Restarting(Restart::TransferRefused)),
            ..admitted
        };
        world.departed.push((host(1), entry));
        if over {
            world.omitted.clone_from(&extra);
        }
        world.later(1);
        let delivery = match over {
            true => Err(Reason::Inventory),
            false => Err(Reason::Takeover),
        };
        assert_eq!(
            gate.deliverable(second.id, &world.observation()),
            delivery,
            "refused tick {over}: a delivery check of the second handoff on the view of tick 4, ahead of \
             the tick. Host 1 reports the first handoff refused, and where refused tick holds the view \
             omits one baseline more than the bound"
        );
        let halted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&halted), pairs(&unreleased_rows(&gate))),
            (TAKEOVER, vec![(1, 1), (2, 2)]),
            "tick 4, refused tick {over}: host 1 reports the first handoff refused, so host 3 holds the \
             shard by a takeover, and the handoff keeps its slot"
        );
        world.omitted.clear();
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&resumed), resumed.decisions, gate.halt()),
            (WAITING, vec![Decision::Accepted], None),
            "tick 5, refused tick {over}: one resume on a view that lists every shard ends the halt, with \
             the refusal still reported"
        );
    }
}

#[test]
fn a_handoff_that_completes_in_each_order_of_its_reports_halts_nothing_and_verifies() {
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum First {
        Exit,
        Recovery,
        Record,
    }
    let orders = [First::Exit, First::Recovery, First::Record];
    let gates = [(false, false), (true, false), (true, true)];
    for order in orders {
        for (halted, kept) in gates {
            let name = format!("{order:?} first, halted {halted}, kept {kept}");
            let (mut world, mut gate, [first, _]) = match halted {
                true => two_sent(World::new(), kept),
                false => two_handoffs(World::new()),
            };
            let standing = match halted {
                true => ALARMED,
                false => WAITING,
            };
            let left = departed(world.entries[&shard(1)], first.id);
            let record = world.records.get_mut(&shard(1)).unwrap();
            record.owner = host(3);
            record.attempts += 1;
            match order {
                First::Exit => world.departed.push((host(1), left)),
                First::Recovery => target_recovered(&mut world),
                First::Record => {}
            }
            world.later(20);
            let written = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (read(&written), pairs(&unreleased_rows(&gate))),
                (standing, vec![(1, 1), (2, 2)]),
                "{name}, the first tick behind the write: the record names host 3 owner of shard 1 at the \
                 attempt the first handoff wrote. With exit first, host 1 reports the handoff's exit \
                 exited behind its planned withdrawal; with recovery first, the record stands one attempt \
                 higher, host 3's own bump, and host 3 reports that tenure's completed lineage recovery"
            );
            match order {
                First::Exit => target_recovered(&mut world),
                First::Recovery => world.departed.push((host(1), left)),
                First::Record => {
                    world.departed.push((host(1), left));
                    target_recovered(&mut world);
                }
            }
            world.later(1);
            let verified = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (
                    read(&verified),
                    pairs(&unreleased_rows(&gate)),
                    recorded(&gate)
                ),
                (standing, vec![(2, 2)], vec![(host(3), false)]),
                "{name}, the second tick: the rest of the two reports shows, the handoff verifies, and the \
                 gate records host 3 with no kept baseline"
            );
            world.later(1);
            let resumed = tick(&mut gate, &mut world, vec![resumption()]);
            assert_eq!(
                (read(&resumed), gate.halt()),
                (WAITING, None),
                "{name}, the third tick: a resume reads no takeover"
            );
        }
    }
}

#[test]
fn a_takeover_back_to_the_source_of_an_ended_handoff_halts_behind_the_resume_beside_a_kept_baseline()
 {
    for kept in [true, false] {
        let (mut world, replaced, [first, second]) = two_sent(World::new(), kept);
        named_owner(&mut world, 3, 2);
        let (mut standing, mut gate) = twins(&replaced, second, world.now_us);
        world.later(1);
        let abandon = Command::Abandon { id: first.id };
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![abandon]);
        let on_reopened = tick(&mut gate, &mut world.clone(), Vec::new());
        let (on_standing, on_gate) = match kept {
            true => (vec![(host(3), true)], vec![(host(1), true)]),
            false => (vec![(host(3), false)], vec![(host(3), false)]),
        };
        assert_eq!(
            (
                read(&on_replaced),
                read(&on_reopened),
                recorded(&standing),
                recorded(&gate),
                pairs(&unreleased_rows(&standing)),
                pairs(&unreleased_rows(&gate)),
            ),
            (
                ALARMED,
                ALARMED,
                on_standing,
                on_gate,
                vec![(2, 2)],
                vec![(2, 2)]
            ),
            "tick 5, kept {kept}: the record names host 3 owner of shard 1 two attempts above the first \
             handoff's, and every report reads as on tick 4. The replaced gate takes an abandon of that \
             handoff, and the gate of the reopen ticks behind a rebuild whose log leaves it out. On the \
             replaced gate the sent handoff explains host 3, which becomes the kept baseline. On the \
             gate of the reopen the ended handoff explains nothing, so a kept baseline stays host 1"
        );
        named_owner(&mut world, 1, 1);
        world.later(1);
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let on_reopened = tick(&mut gate, &mut world.clone(), vec![resumption()]);
        assert_eq!(
            (read(&on_replaced), read(&on_reopened)),
            (TAKEOVER, TAKEOVER),
            "tick 6, kept {kept}: the record names host 1 owner again, one attempt higher, and a resume. \
             Host 1 took the shard back from host 3, the owner that tick 5 read"
        );
        world.later(1);
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let on_reopened = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (
                read(&on_replaced),
                read(&on_reopened),
                standing.halt(),
                gate.halt()
            ),
            (WAITING, WAITING, None, None),
            "tick 7, kept {kept}: one further resume ends that halt, with the second handoff in flight"
        );
    }
}

#[test]
fn an_abandoned_handoff_whose_target_then_completes_it_halts_nothing_beside_a_kept_baseline() {
    for exit_first in [true, false] {
        let (mut world, replaced, [first, second]) = two_sent(World::new(), true);
        let admitted = world.entries[&shard(1)];
        named_owner(&mut world, 3, 1);
        let (mut standing, mut gate) = twins(&replaced, second, world.now_us);
        world.later(1);
        let abandon = Command::Abandon { id: first.id };
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![abandon]);
        let on_reopened = tick(&mut gate, &mut world.clone(), Vec::new());
        assert_eq!(
            (
                read(&on_replaced),
                read(&on_reopened),
                recorded(&standing),
                recorded(&gate)
            ),
            (
                ALARMED,
                ALARMED,
                vec![(host(3), true)],
                vec![(host(1), true)]
            ),
            "tick 5, exit first {exit_first}: the record names host 3 owner of shard 1 at the attempt the \
             first handoff wrote, and every report reads as on tick 4. The replaced gate takes an abandon \
             of that handoff, which explains host 3 on that tick, so host 3 becomes the kept baseline. \
             The gate of the reopen ticks behind a rebuild whose log leaves the handoff out, and its \
             kept baseline stays host 1"
        );
        match exit_first {
            true => world.departed.push((host(1), departed(admitted, first.id))),
            false => target_recovered(&mut world),
        }
        world.later(1);
        let on_replaced = tick(&mut standing, &mut world.clone(), Vec::new());
        let on_reopened = tick(&mut gate, &mut world.clone(), Vec::new());
        assert_eq!(
            (read(&on_replaced), read(&on_reopened)),
            (ALARMED, ALARMED),
            "tick 6, exit first {exit_first}: where exit first holds, host 1 reports the handoff's exit \
             exited behind its planned withdrawal; else the record names host 3 one attempt higher, its \
             own bump, and host 3 reports that tenure's completed lineage recovery"
        );
        match exit_first {
            true => target_recovered(&mut world),
            false => world.departed.push((host(1), departed(admitted, first.id))),
        }
        world.later(1);
        let on_replaced = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let on_reopened = tick(&mut gate, &mut world.clone(), vec![resumption()]);
        assert_eq!(
            (
                read(&on_replaced),
                read(&on_reopened),
                standing.halt(),
                gate.halt()
            ),
            (WAITING, TAKEOVER, None, Some(Reason::Takeover)),
            "tick 7, exit first {exit_first}: the other of the two reports shows, and a resume. On the \
             replaced gate host 3 owns the shard by the handoff, on the tick that read it first and on \
             each tick behind it. On the gate of the reopen the handoff that the rebuild ended explains \
             nothing, so tick 5 noted host 3 and the resume reads that takeover"
        );
        world.later(1);
        let again = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&again), gate.halt()),
            (WAITING, None),
            "tick 8, exit first {exit_first}: one further resume ends that halt on the gate of the reopen"
        );
    }
}

#[test]
fn a_resume_on_the_tick_that_first_reads_a_refusal_of_a_standing_handoff_leaves_the_takeover_latched()
 {
    use crate::failover::report::Restart;
    for halted in [false, true] {
        let (mut world, mut gate, [first, second]) = two_handoffs(World::new());
        let admitted = world.entries[&shard(1)];
        named_owner(&mut world, 3, 1);
        world.later(1);
        let explained = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&explained), recorded(&gate)),
            (WAITING, vec![(host(3), false)]),
            "tick 3, takeover halt {halted}: the record names host 3 owner of shard 1 at the attempt the \
             first handoff wrote, ahead of either host's report, and the gate records host 3"
        );
        if halted {
            world.records.get_mut(&shard(3)).unwrap().owner = host(4);
            world.later(1);
            let taken = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                read(&taken),
                TAKEOVER,
                "tick 3b: the record names host 4 owner of shard 3 with no transfer of the gate behind \
                 it, and the gate halts"
            );
        }
        let entry = VolumeEntry {
            exit: exit(first.id, ExitStatus::Restarting(Restart::TransferRefused)),
            ..admitted
        };
        world.departed.push((host(1), entry));
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (
                read(&resumed),
                resumed.decisions,
                gate.deliverable(second.id, &world.observation())
            ),
            (TAKEOVER, vec![Decision::Accepted], Err(Reason::Halted)),
            "tick 4, takeover halt {halted}: host 1 reports the first handoff refused on the tick that \
             decides a resume. The resume was given ahead of that reading, so the gate stays halted and \
             delivers nothing"
        );
        world.later(1);
        let again = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&again), gate.halt()),
            (WAITING, None),
            "tick 5, takeover halt {halted}: one further resume ends the halt, with the refusal still \
             reported"
        );
    }
}

#[test]
fn a_refusal_on_an_entry_of_another_tenure_reads_nothing_against_a_handoff() {
    use crate::failover::report::Restart;
    for at_admission in [true, false] {
        let (mut world, mut gate, [first, _]) = two_handoffs(World::new());
        let admitted = world.entries[&shard(1)];
        named_owner(&mut world, 3, 1);
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        let (_, generation, attempts) = first.shard;
        let later = ActivatedEpoch::new((attempts + 1) * 2).unwrap();
        let tenure = match at_admission {
            true => admitted.tenure,
            false => Some((generation, later)),
        };
        let entry = VolumeEntry {
            exit: exit(first.id, ExitStatus::Restarting(Restart::TransferRefused)),
            tenure,
            ..admitted
        };
        world.departed.push((host(1), entry));
        world.later(1);
        let reported = tick(&mut gate, &mut world, Vec::new());
        let expected = match at_admission {
            true => TAKEOVER,
            false => WAITING,
        };
        assert_eq!(
            read(&reported),
            expected,
            "at the admitted tenure {at_admission}: behind the tick that recorded host 3 owner of shard 1, \
             host 1 reports a refused transfer under the first handoff's id, on its entry at the \
             handoff's admitted tenure or on an entry one attempt higher"
        );
    }
}

#[test]
fn a_refusal_beside_another_owner_on_one_refused_tick_halts_behind_the_resume() {
    use super::complete::crowd;
    use crate::failover::report::Restart;
    let mut world = World::new();
    let extra = crowd(&mut world);
    let (mut world, mut gate, [first, _]) = two_sent(world, false);
    let admitted = world.entries[&shard(1)];
    named_owner(&mut world, 3, 1);
    world.later(1);
    let explained = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&explained), recorded(&gate)),
        (ALARMED, vec![(host(3), false)]),
        "tick 5: the record names host 3 owner of shard 1 at the attempt the first handoff wrote, and \
         the gate records host 3"
    );
    let entry = VolumeEntry {
        exit: exit(first.id, ExitStatus::Restarting(Restart::TransferRefused)),
        ..admitted
    };
    world.departed.push((host(1), entry));
    named_owner(&mut world, 4, 1);
    world.omitted.clone_from(&extra);
    world.later(1);
    let over = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        over.decisions,
        [Decision::Refused(Reason::Inventory)],
        "tick 6: host 1 reports the first handoff refused and the record names host 4 owner, on a view \
         that omits one baseline more than the bound"
    );
    world.departed.clear();
    world.omitted.clear();
    named_owner(&mut world, 3, 1);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        read(&resumed),
        TAKEOVER,
        "tick 7: the record names host 3 again one attempt higher, the report is gone, and a resume \
         reads the refusal that tick 6 read"
    );
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&again), gate.halt()),
        (WAITING, None),
        "tick 8: one further resume ends that halt"
    );
}

#[test]
fn a_handoff_from_a_tenure_read_beside_an_older_kept_baseline_verifies_with_no_takeover() {
    use super::rules::logged_transfer;
    for record_first in [false, true] {
        let mut world = World::new();
        let mut replaced = gate();
        let command = handoff(&world, 2, 8);
        let other = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(
            pairs(&other),
            [(2, 2)],
            "tick 1: a handoff of shard 2 keeps the gate engaged"
        );
        let earlier = world.records[&shard(1)];
        world.later(1);
        world.omitted.push(shard(1));
        tick(&mut replaced, &mut world, Vec::new());
        world.records.get_mut(&shard(1)).unwrap().attempts += 1;
        let renewed = serving_entry(&world.records[&shard(1)]);
        world.entries.insert(shard(1), renewed);
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        world.inputs.store_alarm = false;
        world.omitted.clear();
        world.later(1);
        tick(&mut replaced, &mut world, Vec::new());
        let baseline = Kept {
            shard: shard(1),
            owner: earlier.owner,
            generation: earlier.generation,
            attempts: earlier.attempts + 1,
            marked: true,
            taken: None,
        };
        let held: Vec<Kept> = (replaced.kept())
            .filter(|kept| kept.shard == shard(1))
            .collect();
        assert_eq!(
            (read(&halted), held),
            (ALARMED, vec![baseline]),
            "ticks 1 to 4, record first {record_first}: the gate lists shard 1 under host 1, omits it \
             while host 1 renews its tenure one attempt higher and the store alarm latches, and lists \
             it again under host 1 at that attempt, which becomes the kept baseline"
        );
        let row = logged_transfer(&world, 7, 1);
        let left = departed(world.entries[&shard(1)], row.id);
        let mut gate = Gate::succeeding(bounds(), &replaced);
        assert_eq!(
            gate.rebuild([other[0], row], [], None, world.now_us),
            Ok(())
        );
        if record_first {
            let record = world.records.get_mut(&shard(1)).unwrap();
            record.owner = host(3);
            record.attempts += 1;
            world.later(1);
            tick(&mut gate, &mut world, Vec::new());
            world.departed.push((host(1), left));
            target_recovered(&mut world);
        } else {
            world.complete(&row);
        }
        world.later(20);
        let verified = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (
                read(&verified),
                pairs(&unreleased_rows(&gate)),
                recorded(&gate)
            ),
            (ALARMED, vec![(2, 2)], vec![(host(3), false)]),
            "record first {record_first}: behind a reopen whose log holds a handoff of shard 1 from \
             host 1 at the renewed attempt, the handoff completes with its exit and its target's \
             lineage recovery. It left the tenure of the kept baseline, so it \
             verifies and the gate records host 3"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&resumed), gate.halt()),
            (WAITING, None),
            "record first {record_first}: a resume reads no takeover"
        );
    }
}

#[test]
fn a_first_rebuild_compares_the_handed_owner_behind_ticks_of_the_same_gate() {
    use super::rules::logged_transfer;
    let mut world = World::new();
    let first = world.records[&shard(1)];
    let handed = Kept {
        shard: shard(1),
        owner: first.owner,
        generation: first.generation,
        attempts: first.attempts,
        marked: false,
        taken: None,
    };
    let mut gate = Gate::new(bounds());
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.push(shard(1));
    tick(&mut gate, &mut world, Vec::new());
    world.omitted.clear();
    world.records.get_mut(&shard(1)).unwrap().attempts += 1;
    world.later(1);
    let waiting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&waiting),
        (State::Held, Some(Reason::Rebuilding)),
        "ticks 1 to 3: ahead of its first rebuild the gate lists shard 1 under host 1, omits it, and \
         lists it under host 1 one attempt higher"
    );
    let row = logged_transfer(&world, 7, 1);
    let owners = Handover::owning([handed]);
    assert_eq!(gate.rebuild([], [], owners, world.now_us), Ok(()));
    assert_eq!(gate.rebuild([row], [], None, world.now_us), Ok(()));
    named_owner(&mut world, 3, 1);
    world.later(1);
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&listed),
        TAKEOVER,
        "tick 4: the first rebuild hands host 1 at the attempt of tick 1, a second one restores a handoff \
         logged one attempt higher, and the record names host 3. The handoff left another tenure than the \
         handed one"
    );
}

fn completed(world: &mut World, moved: &Action, left: ExitStatus) {
    let entry = VolumeEntry {
        exit: exit(moved.id, left),
        ..departed(world.entries[&shard(1)], moved.id)
    };
    world.departed.push((host(1), entry));
    named_owner(world, 3, 1);
    target_recovered(world);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(1));
}

#[test]
fn a_handoff_that_a_rebuild_ended_and_that_reads_complete_takes_no_place_of_the_handoff_cap() {
    let one_handoff = Bounds::new(2, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut world = World::new();
    world.records.remove(&shard(5));
    let mut replaced = rebuilt(one_handoff);
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut replaced, &mut world, vec![command]).admitted;
    assert_eq!(
        pairs(&moved),
        [(1, 1)],
        "tick 1: under a handoff cap of one, the handoff of shard 1 from host 1 to host 3 is admitted \
         and sent"
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED, "tick 2: the store alarm latches");
    world.inputs.store_alarm = false;
    let mut standing = replaced.clone();
    let mut gate = Gate::succeeding(one_handoff, &replaced);
    assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
    completed(&mut world, &moved[0], ExitStatus::Withdrawn);
    world.later(20);
    let abandon = Command::Abandon { id: moved[0].id };
    tick(
        &mut standing,
        &mut world.clone(),
        vec![abandon, resumption()],
    );
    tick(&mut gate, &mut world.clone(), vec![resumption()]);
    world.later(1);
    let transfers = [&standing, &gate].map(|gate| gate.flight(&world.observation()).transfers);
    let next = handoff(&world, 2, 8);
    let on_replaced = tick(&mut standing, &mut world.clone(), vec![next.clone()]);
    let on_reopened = tick(&mut gate, &mut world, vec![next]);
    assert_eq!(
        (
            transfers,
            pairs(&on_replaced.admitted),
            pairs(&on_reopened.admitted)
        ),
        ([0, 0], vec![(2, 2)], vec![(2, 2)]),
        "tick 3: the handoff reads complete, with host 1 still reporting its exit withdrawn behind the \
         planned withdrawal, host 3 at its own bump by a lineage recovery and host 1 as the standby. The \
         replaced gate takes an abandon and a resume, and the gate of the reopen a resume behind a \
         rebuild whose log leaves the handoff out. Tick 4: each gate counts no transfer in flight and \
         admits the handoff of shard 2: {:?}, {:?}",
        on_replaced.decisions,
        on_reopened.decisions
    );
}

#[test]
fn a_handoff_that_a_rebuild_ended_verifies_only_beside_a_standby_that_writes_the_record_s_format() {
    use crate::storage::store_tests::ending_at;
    for wide in [false, true] {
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
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "tick 2: the store alarm latches");
        world.inputs.store_alarm = false;
        let mut gate = Gate::succeeding(bounds(), &replaced);
        assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
        completed(&mut world, &moved[0], ExitStatus::Exited);
        if wide {
            let record = world.records.get_mut(&shard(1)).unwrap();
            *record = ending_at(*record, 0x1_0000_0000);
        }
        world.later(20);
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        let expected = match wide {
            true => TAKEOVER,
            false => (State::Idle, Some(Reason::NoWave)),
        };
        assert_eq!(
            read(&resumed),
            expected,
            "wide {wide}: tick 3, the first tick behind a rebuild whose log leaves the handoff out, reads \
             the handoff complete with host 1 as the standby. Where wide holds, the record is stored in \
             a format past the write range of host 1's build, so the ended handoff does not verify and \
             host 3 reads as a takeover. Tick 4: a resume"
        );
    }
}

fn taken_by_its_owner(world: &mut World, at: u32) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    record.attempts += 1;
    let mut entry = serving_entry(record);
    entry.recovery.kind = Some(RecoveryKind::Takeover);
    world.entries.insert(shard(at), entry);
}

#[test]
fn an_abandon_and_a_resume_on_the_tick_that_first_grades_a_restart_a_takeover_leave_it_latched() {
    for resume_first in [false, true] {
        let mut world = World::new();
        world.put(shard_record(6, 2, Some(3)));
        let mut gate = gate_with(2, 2);
        let canary = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
        world.later(20);
        world.complete(&canary);
        let first = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        world.later(1);
        let second = tick(&mut gate, &mut world, Vec::new()).admitted[0];
        assert_eq!(
            (pairs(&[canary, first, second]), gate.halt()),
            (vec![(1, 1), (1, 5), (2, 2)], None),
            "ticks 1 to 3: the canary of color A verifies, and the restarts of host 1 for shard 5 and \
             of host 2 for shard 2 stand unreleased with no halt"
        );
        taken_by_its_owner(&mut world, 2);
        world.later(1);
        let abandon = Command::Abandon { id: second.id };
        let commands = match resume_first {
            true => vec![resumption(), abandon],
            false => vec![abandon, resumption()],
        };
        let read_first = tick(&mut gate, &mut world, commands);
        assert_eq!(
            (
                read(&read_first),
                read_first.decisions,
                pairs(&read_first.admitted)
            ),
            (TAKEOVER, vec![Decision::Accepted; 2], vec![]),
            "tick 4, resume first {resume_first}: the record names host 2 owner of shard 2 one attempt \
             higher and host 2 reports that tenure's recovery as a takeover, on a tick with an abandon of \
             the restart and a resume. The takeover that this tick first grades stays latched, and the \
             tick admits nothing"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "tick 5, resume first {resume_first}: one further resume ends the halt, with the report \
             unchanged and the restart abandoned"
        );
    }
}

#[test]
fn a_restart_that_a_rebuild_ended_is_read_once_for_its_host_s_takeover() {
    let mut world = solo();
    let mut replaced = gate();
    let canary = tick(&mut replaced, &mut world, vec![start(A, release(1, NEW))]).admitted;
    assert_eq!(
        pairs(&canary),
        [(1, 1)],
        "tick 1: the restart of host 1 for shard 1 is admitted"
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED, "tick 2: the store alarm latches");
    world.inputs.store_alarm = false;
    let mut gate = Gate::succeeding(bounds(), &replaced);
    assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
    taken_by_its_owner(&mut world, 1);
    world.later(1);
    let first = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (read(&first), first.decisions, first.admitted.len()),
        (TAKEOVER, vec![Decision::Accepted], 0),
        "tick 3, the first tick behind a rebuild whose log leaves the restart out: the record names \
         host 1 owner of shard 1 one attempt higher and host 1 reports that tenure's recovery as a \
         takeover. A resume ends the store halt, and the takeover that this tick reads of the ended \
         restart latches behind it with nothing admitted"
    );
    world.later(1);
    let again = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (again.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "tick 4: one further resume ends that halt, with the report unchanged"
    );
}

#[test]
fn a_restart_that_resumed_in_place_and_that_a_rebuild_ended_is_read_once_for_its_host_s_takeover() {
    use super::complete::crowded;
    for refused_first in [false, true] {
        let (mut replaced, mut world, extra) = crowded();
        let canary = replaced.unreleased().next().copied().unwrap();
        world.later(1);
        world.entry(1).exit = exit(canary.id, resumed());
        let held = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(
            read(&held),
            (State::Held, Some(Reason::Resumed)),
            "refused first {refused_first}: tick 2, host 1 reports the exit of its restart of shard 1 resumed in \
             place"
        );
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(
            read(&halted),
            ALARMED,
            "refused first {refused_first}: tick 3, the store alarm latches"
        );
        world.inputs.store_alarm = false;
        let mut gate = Gate::succeeding(bounds(), &replaced);
        assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
        assert_eq!(
            gate.unreleased().count(),
            0,
            "the rebuild ended the restart"
        );
        taken_by_its_owner(&mut world, 1);
        if refused_first {
            world.omitted.clone_from(&extra);
            world.later(1);
            let over = tick(&mut gate, &mut world, vec![resumption()]);
            assert_eq!(
                (read(&over), over.decisions),
                (ALARMED, vec![Decision::Refused(Reason::Inventory)]),
                "a tick refused at the bound reads the takeover under the store halt and refuses the resume"
            );
            // The fitting tick reads no takeover itself, so it can halt only on the one that the refused tick kept.
            world.entry(1).recovery.kind = None;
            world.omitted.clear();
        }
        world.later(1);
        let first = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (read(&first), first.decisions, first.admitted.len()),
            (TAKEOVER, vec![Decision::Accepted], 0),
            "refused first {refused_first}: the first fitting tick behind the rebuild. The record names host 1 \
             owner of shard 1 one attempt higher and host 1 reports that tenure's recovery as a takeover. A \
             resume ends the store halt, and the takeover of the ended restart latches behind it with nothing \
             admitted"
        );
        world.later(1);
        let again = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (again.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "refused first {refused_first}: one further resume ends that halt, with the report unchanged"
        );
    }
}

#[test]
fn a_takeover_by_the_target_of_a_handoff_that_resumed_in_place_halts_once_behind_a_rebuild_and_a_refused_tick()
 {
    use super::complete::{crowd, run};
    let mut world = World::new();
    world.records.remove(&shard(5));
    let extra = crowd(&mut world);
    let mut replaced = rebuilt(pair());
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut replaced, &mut world, vec![command]).admitted;
    assert_eq!(
        pairs(&moved),
        [(1, 1)],
        "tick 1: the handoff of shard 1 from host 1 to host 3 is admitted and sent"
    );
    world.later(1);
    world.entry(1).exit = exit(moved[0].id, resumed());
    let held = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        (held.state, replaced.halt()),
        (State::Held, None),
        "tick 2: host 1 reports the exit of the handoff resumed in place"
    );
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.owner = host(3);
    record.attempts += 1;
    record.standby = None;
    world.later(1);
    let taken = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(
        read(&taken),
        TAKEOVER,
        "tick 3, a fitting tick: the record names host 3, the handoff's target, owner one attempt higher"
    );
    let mut gate = Gate::succeeding(pair(), &replaced);
    assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
    assert_eq!(
        (gate.unreleased().count(), gate.halt()),
        (0, Some(Reason::Takeover)),
        "the rebuild ends the handoff and keeps the halt"
    );
    world.later(1);
    world.omitted.clone_from(&extra);
    let record = world.records[&shard(1)];
    world.entries.insert(shard(1), serving_entry(&record));
    let over = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&over),
        TAKEOVER,
        "tick 4, refused at the bound: host 3 reports that it serves at that attempt"
    );
    world.omitted.clear();
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "tick 5: one resume ends the halt of the one takeover"
    );
    let (reads, _) = run(&mut gate, &mut world, Vec::new(), 2);
    assert!(!reads.contains(&TAKEOVER), "{reads:?}");
}

#[test]
fn a_gate_built_anew_counts_an_omitted_shard_under_the_host_its_predecessor_read_by_a_takeover() {
    let mut world = World::new();
    world.records.remove(&shard(3));
    world.records.remove(&shard(4));
    let mut kept_gate = gate();
    let command = handoff(&world, 1, 7);
    let moved = tick(&mut kept_gate, &mut world, vec![command]).admitted;
    assert_eq!(
        pairs(&moved),
        [(1, 1)],
        "tick 1: the handoff of shard 1 from host 1 to host 3 is admitted and sent"
    );
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut kept_gate, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED, "tick 2: the store alarm latches");
    world.inputs.store_alarm = false;
    world.omitted.push(shard(1));
    world.later(1);
    let abandon = Command::Abandon { id: moved[0].id };
    tick(&mut kept_gate, &mut world, vec![abandon]);
    world.omitted.clear();
    named_owner(&mut world, 3, 1);
    world.later(1);
    tick(&mut kept_gate, &mut world, Vec::new());
    world.omitted.push(shard(1));
    for _ in 0..2 {
        world.later(1);
        tick(&mut kept_gate, &mut world, vec![resumption()]);
    }
    assert_eq!(
        (kept_gate.halt(), recorded(&kept_gate)),
        (None, vec![(host(1), true)]),
        "ticks 3 to 7: the view omits shard 1 and an abandon ends the handoff; the view lists shard 1 \
         under host 3, a takeover that the store halt notes; the view omits it again, and two resumes \
         end the store halt and the noted takeover. Host 1 stays the kept baseline"
    );
    let mut anew = reopened(&kept_gate, bounds(), world.now_us);
    let first_b = Release {
        colors: vec![B, A],
        ..release(1, NEW)
    };
    let Command::Start {
        release,
        authorization,
        order,
    } = start(B, first_b)
    else {
        unreachable!("start builds a Start")
    };
    let rollback = Command::Rollback {
        release,
        authorization,
        order,
    };
    world.later(1);
    let owed = vec![(
        B,
        vec![Member {
            shard: shard(1),
            owner: host(3),
            complete: false,
        }],
    )];
    let waiting = (State::Held, Some(Reason::Inventory));
    let installs = [&mut kept_gate, &mut anew].map(|gate| {
        let outcome = tick(gate, &mut world.clone(), vec![rollback.clone()]);
        let members = gate.members().map_or(Vec::new(), |owed| owed.colors);
        (read(&outcome), outcome.decisions, members)
    });
    let expected = (waiting, vec![Decision::Accepted], owed);
    assert_eq!(
        installs,
        [expected.clone(), expected],
        "tick 8: a rollback of color B, whose hosts own no listed shard, on the gate that read the \
         takeover and on a gate built anew from that gate's recorded owners. Each counts shard 1 as a \
         member under host 3 and waits for a view that lists it"
    );
    world.omitted.clear();
    world.later(1);
    let listed =
        [&mut kept_gate, &mut anew].map(|gate| read(&tick(gate, &mut world.clone(), Vec::new())));
    assert_eq!(
        listed,
        [TAKEOVER, TAKEOVER],
        "tick 9: the view lists shard 1 under host 3, and each gate compares it with host 1, the kept \
         baseline from ahead of the takeover"
    );
}

/// Two rules of a tick refused at the bound, on a handoff that a rebuild ended. The owner the gate compares on the
/// first fitting tick is the one ahead of the handoff, and a takeover that a refused tick's reports show is
/// latched for that tick. Tick by tick: two handoffs are admitted; the store alarm halts; the reopened gate
/// resumes and rebuilds from a log that leaves the first handoff out; host 3 owns shard 1 at the attempt the
/// handoff wrote, and with `reported` its entry reads a takeover recovery; the tick is refused and halts for
/// nothing; the shard flips to the next generation on host 3, whose entry stays at the earlier tenure; a second
/// refused tick; the first fitting tick reads `Takeover`. A gate that moves its owner of shard 1 to host 3 on the refused ticks
/// compares host 3 with host 3 on the fitting tick and reads nothing.
#[test]
fn a_refused_tick_behind_a_rebuild_keeps_the_owner_ahead_of_the_ended_handoff_through_a_flip() {
    use super::complete::crowd;
    let inventory = (State::Held, Some(Reason::Inventory));
    for reported in [false, true] {
        let mut world = World::new();
        world.records.remove(&shard(5));
        let extra = crowd(&mut world);
        let mut replaced = rebuilt(pair());
        let command = handoff(&world, 1, 7);
        let first = tick(&mut replaced, &mut world, vec![command]).admitted;
        world.later(1);
        let command = handoff(&world, 2, 8);
        let second = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(pairs(&[first[0], second[0]]), [(1, 1), (2, 2)]);
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "tick 3: the store alarm latches");
        world.inputs.store_alarm = false;
        let mut gate = Gate::succeeding(pair(), &replaced);
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            resumed.decisions,
            [Decision::Accepted],
            "tick 4: the resume"
        );
        assert_eq!(gate.rebuild([second[0]], [], None, world.now_us), Ok(()));
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        if reported {
            let mut entry = serving_entry(&world.records[&shard(1)]);
            entry.recovery.kind = Some(RecoveryKind::Takeover);
            world.entries.insert(shard(1), entry);
        }
        world.omitted.clone_from(&extra);
        world.later(1);
        let over = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&over), gate.halt()),
            (inventory, None),
            "reported {reported}: tick 5, refused at the bound, halts for nothing"
        );
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.generation = ShardGeneration::new(record.generation.get() + 1).unwrap();
        world.later(1);
        let over = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&over), gate.halt()),
            (inventory, None),
            "reported {reported}: tick 6, refused at the bound behind the flip, halts for nothing"
        );
        world.omitted.clear();
        world.later(1);
        let fitting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&fitting),
            TAKEOVER,
            "reported {reported}: tick 7, the first fitting tick, compares host 3 with host 1, the owner ahead \
             of the handoff"
        );
    }
}

/// A restart that a rebuild ended and that grades a takeover on a refused tick alone. Tick by tick: the `Start`
/// admits host 1's restart of shard 1; the store alarm halts; the reopened gate resumes and rebuilds from an empty
/// log, which leaves the restart out; the restart completes and host 1's report reads a takeover recovery at the
/// new tenure, on a tick the gate refuses at its bound; the report reads no takeover on the first fitting tick.
/// The record names host 1 before and behind, so no comparison of owners shows the takeover. The refused tick
/// halts for nothing and the fitting tick reads `Takeover`. A gate that grades a row a rebuild ended on a fitting
/// tick alone reads nothing.
#[test]
fn a_restart_that_a_rebuild_ended_and_a_refused_tick_graded_taken_halts_the_first_fitting_tick() {
    use super::complete::crowded;
    let inventory = (State::Held, Some(Reason::Inventory));
    let (mut replaced, mut world, extra) = crowded();
    let canary = replaced.unreleased().next().copied().unwrap();
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED, "tick 2: the store alarm latches");
    world.inputs.store_alarm = false;
    let mut gate = Gate::succeeding(bounds(), &replaced);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        resumed.decisions,
        [Decision::Accepted],
        "tick 3: the resume"
    );
    assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
    assert_eq!(
        gate.unreleased().count(),
        0,
        "the rebuild ended the restart"
    );
    world.later(20);
    world.complete(&canary);
    world.entry(1).recovery.kind = Some(RecoveryKind::Takeover);
    world.omitted.clone_from(&extra);
    let over = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&over), gate.halt()),
        (inventory, None),
        "tick 4, refused at the bound, halts for nothing"
    );
    world.entry(1).recovery.kind = None;
    world.omitted.clear();
    world.later(1);
    let fitting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        read(&fitting),
        TAKEOVER,
        "tick 5, the first fitting tick, halts on the takeover the refused tick graded"
    );
}

#[test]
fn an_owner_change_behind_the_last_owner_a_refused_tick_read_halts_the_first_fitting_tick() {
    use super::complete::crowd;
    let inventory = (State::Held, Some(Reason::Inventory));
    let rows = [
        (
            4,
            true,
            [false, true, false],
            "a third host takes shard 1 and host 1 takes it back",
        ),
        (
            3,
            true,
            [false, true, false],
            "the handoff's target takes shard 1 and host 1 takes it back",
        ),
        (
            3,
            true,
            [false, true, true],
            "the handoff's target takes shard 1 and host 1 takes it back ahead of a second refused tick",
        ),
        (
            3,
            false,
            [false, true, false],
            "the handoff's target takes shard 1 and keeps it",
        ),
        (
            3,
            false,
            [true, true, false],
            "a refused tick reads host 1, then the handoff's target takes shard 1 and keeps it",
        ),
        (
            3,
            false,
            [true, false, false],
            "a refused tick reads host 1, then the handoff's target takes shard 1 ahead of the fitting tick",
        ),
    ];
    for (taker, back, [ahead, behind, returned], arm) in rows {
        let mut world = World::new();
        world.records.remove(&shard(5));
        let extra = crowd(&mut world);
        let mut replaced = rebuilt(pair());
        let command = handoff(&world, 1, 7);
        let first = tick(&mut replaced, &mut world, vec![command]).admitted;
        world.later(1);
        let command = handoff(&world, 2, 8);
        let second = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(pairs(&[first[0], second[0]]), [(1, 1), (2, 2)], "{arm}");
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "{arm}: tick 3, the store alarm");
        world.inputs.store_alarm = false;
        let mut gate = Gate::succeeding(pair(), &replaced);
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(resumed.decisions, [Decision::Accepted], "{arm}: tick 4");
        assert_eq!(gate.rebuild([second[0]], [], None, world.now_us), Ok(()));
        if ahead {
            world.omitted.clone_from(&extra);
            world.later(1);
            let over = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (read(&over), gate.halt()),
                (inventory, None),
                "{arm}: a tick refused at the bound reads host 1, the recorded owner, and halts for nothing"
            );
        }
        match back {
            true => {
                let record = world.records.get_mut(&shard(1)).unwrap();
                record.owner = host(taker);
                record.attempts += 1;
                record.standby = None;
            }
            false => completed(&mut world, &first[0], ExitStatus::Withdrawn),
        }
        world.later(20);
        if behind {
            world.omitted.clone_from(&extra);
            let over = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (read(&over), gate.halt()),
                (inventory, None),
                "{arm}: a tick refused at the bound reads host {taker} as the owner and halts for nothing"
            );
        }
        if back {
            let record = world.records.get_mut(&shard(1)).unwrap();
            record.owner = host(1);
            record.attempts += 1;
        }
        if returned {
            world.omitted.clone_from(&extra);
            world.later(1);
            let over = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (read(&over), gate.halt()),
                (inventory, None),
                "{arm}: a second tick refused at the bound reads host 1 again and halts for nothing"
            );
        }
        world.omitted.clear();
        world.later(1);
        let fitting = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (read(&fitting) == TAKEOVER, gate.halt()),
            (back, back.then_some(Reason::Takeover)),
            "{arm}: the first fitting tick. An owner that a refused tick read and that left the shard, which no \
             step of the ended handoff explains, reads `Takeover`, also where a later refused tick read the \
             return, so that the fitting tick reads the recorded owner and the owner read last alike. The \
             handoff's one step from the recorded \
             owner, read complete, halts for nothing, whichever tick reads the target first and behind a \
             refused tick that read the recorded owner as well: {:?}",
            read(&fitting)
        );
    }
}

#[test]
fn a_removed_shard_listed_again_under_another_owner_halts_nothing_for_the_owner_a_refused_tick_read()
 {
    use super::complete::{crowd, gone, removal};
    use crate::failover::records::VolumeState;
    let inventory = (State::Held, Some(Reason::Inventory));
    let mut world = World::new();
    world.records.remove(&shard(5));
    let extra = crowd(&mut world);
    let mut replaced = rebuilt(pair());
    let command = handoff(&world, 1, 7);
    let first = tick(&mut replaced, &mut world, vec![command]).admitted;
    world.later(1);
    let command = handoff(&world, 2, 8);
    let second = tick(&mut replaced, &mut world, vec![command]).admitted;
    world.later(1);
    world.inputs.store_alarm = true;
    let halted = tick(&mut replaced, &mut world, Vec::new());
    assert_eq!(read(&halted), ALARMED);
    world.inputs.store_alarm = false;
    let mut gate = Gate::succeeding(pair(), &replaced);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(gate.rebuild([second[0]], [], None, world.now_us), Ok(()));
    completed(&mut world, &first[0], ExitStatus::Withdrawn);
    world.later(20);
    world.omitted.clone_from(&extra);
    let over = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&over), gate.halt()),
        (inventory, None),
        "a tick refused at the bound reads the ended handoff's target as the owner of shard 1"
    );
    gone(&mut world, 1);
    for (_, left) in &mut world.departed {
        left.volume_state = Some(VolumeState::Retired);
    }
    world.omitted.push(shard(1));
    world.later(1);
    let command = removal(&world, 1);
    let removed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        removed.decisions,
        [Decision::Accepted],
        "the view omits shard 1 and every report reads its volume retired"
    );
    world.omitted.clear();
    world.put(shard_record(1, 4, None));
    world.later(1);
    let fitting = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&fitting) == TAKEOVER, gate.halt()),
        (false, None),
        "the first fitting tick lists the number 1 again, under host 4. The gate accepted the removal of \
         shard 1, so the owner that a refused tick read for the removed shard is no baseline of the shard \
         that now carries its number: {:?}",
        read(&fitting)
    );
}

#[test]
fn a_completed_handoff_that_a_rebuild_ended_waits_for_a_parked_target_and_halts_for_another_owner()
{
    use crate::failover::report::Phase;
    use crate::storage::store_tests::ending_at;
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Then {
        Serves,
        ServesBesideAWideStandby,
        Lost,
    }
    let idle = (State::Idle, Some(Reason::NoWave));
    let rows = [
        (Then::Serves, idle),
        (Then::ServesBesideAWideStandby, TAKEOVER),
        (Then::Lost, TAKEOVER),
    ];
    for (then, settled) in rows {
        let one_handoff = Bounds::new(2, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
        let mut world = World::new();
        world.records.remove(&shard(5));
        let mut replaced = rebuilt(one_handoff);
        let command = handoff(&world, 1, 7);
        let moved = tick(&mut replaced, &mut world, vec![command]).admitted;
        assert_eq!(pairs(&moved), [(1, 1)], "{then:?}: tick 1");
        world.later(1);
        world.inputs.store_alarm = true;
        let halted = tick(&mut replaced, &mut world, Vec::new());
        assert_eq!(read(&halted), ALARMED, "{then:?}: tick 2");
        world.inputs.store_alarm = false;
        let mut standing = replaced.clone();
        let mut gate = Gate::succeeding(one_handoff, &replaced);
        assert_eq!(gate.rebuild([], [], None, world.now_us), Ok(()));
        completed(&mut world, &moved[0], ExitStatus::Withdrawn);
        world.entry(1).phase = Some(Phase::Parked);
        world.later(20);
        let on_standing = tick(&mut standing, &mut world.clone(), vec![resumption()]);
        let on_reopened = tick(&mut gate, &mut world.clone(), vec![resumption()]);
        assert_eq!(
            (read(&on_standing), standing.halt(), gate.halt()),
            ((State::Verifying, None), None, None),
            "{then:?}: tick 3, the first fitting tick behind the rebuild that ended the handoff. The \
             handoff reads complete by host 3's lineage recovery and host 3's entry reads the phase \
             parked. The standing gate waits, and the gate of the reopen halts for nothing: {:?}",
            read(&on_reopened)
        );
        world.later(1);
        match then {
            Then::Serves => world.entry(1).phase = None,
            Then::ServesBesideAWideStandby => {
                world.entry(1).phase = None;
                let record = world.records.get_mut(&shard(1)).unwrap();
                *record = ending_at(*record, 0x1_0000_0000);
            }
            Then::Lost => {
                let record = world.records.get_mut(&shard(1)).unwrap();
                record.owner = host(4);
                record.attempts += 1;
                record.standby = None;
            }
        }
        let on_reopened = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            read(&on_reopened),
            settled,
            "{then:?}: tick 4. A target that serves beside a standby that writes the record's format \
             settles the handoff; one that serves beside a standby whose build can not write it reads as \
             a takeover, as it does on a first fitting tick that reads it serving; and another owner \
             of the shard is a takeover"
        );
    }
}
