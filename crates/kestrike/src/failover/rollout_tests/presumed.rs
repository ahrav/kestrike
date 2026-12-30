//! `Gate::presume` latches a halt ahead of the first rebuild, and the halt refuses a `Start`, a `Handoff` and a `HostMove`.

use super::baseline::rollback_of;
use super::complete::take_over;
use super::host_move::ownerless;
use super::rules::{handoff, logged_transfer};
use super::*;

#[test]
fn a_presumed_halt_refuses_each_admission_until_a_resume_or_a_rollback_that_installs() {
    let halted = (State::Halted, Some(Reason::Halted));
    let refused = Decision::Refused(Reason::Halted);
    for rollback in [false, true] {
        let mut world = ownerless();
        let mut gate = Gate::new(bounds());
        gate.presume(Order::of(RUN_S, 0));
        let waiting = tick(&mut gate, &mut world, Vec::new());
        let wait = (State::Held, Some(Reason::Rebuilding));
        assert_eq!((waiting.state, waiting.reason), wait);
        let unread = gate.unobserved(world.now_us);
        assert_eq!((unread.state, unread.reason), halted);
        gate.rebuild([], [], None, world.now_us).unwrap();
        world.later(1);
        let moved = Command::HostMove {
            host: host(4),
            id: MoveId::new([4; 16]),
        };
        let started = start(A, release(1, NEW));
        let clearing = match rollback {
            true => rollback_of(release(1, NEW)),
            false => resumption(),
        };
        let commands = vec![started, handoff(&world, 3, 7), moved, clearing.clone()];
        let held = tick(&mut gate, &mut world, commands);
        let early = Decision::Refused(Reason::Rebuilding);
        let decided = [refused, refused, refused, early];
        assert_eq!(held.decisions, decided, "rollback {rollback}");
        assert_eq!((held.state, held.reason), halted);
        assert_eq!(held.admitted, []);
        assert_eq!(gate.unreleased().count(), 0);
        world.later(1);
        let copied = tick(&mut gate, &mut world, vec![clearing.clone()]);
        assert_eq!(copied.decisions, [early], "rollback {rollback}");
        assert_eq!(gate.halt(), Some(Reason::Halted), "rollback {rollback}");
        world.later(1);
        let cleared = tick(&mut gate, &mut world, vec![anew(clearing)]);
        assert_eq!(cleared.decisions, [Decision::Accepted]);
        assert_eq!(gate.halt(), None, "rollback {rollback}");
        let started = match rollback {
            true => cleared,
            false => {
                let idle = (State::Idle, Some(Reason::NoWave));
                assert_eq!((cleared.state, cleared.reason), idle);
                world.later(1);
                tick(&mut gate, &mut world, vec![start(A, release(1, NEW))])
            }
        };
        assert_eq!(admitted_pairs(&started), [(1, 1)], "rollback {rollback}");
    }
}

#[test]
fn a_resume_of_a_presumed_halt_reads_no_standing_cause_ahead_of_the_next_install() {
    let mut world = World::new();
    world.inputs.store_alarm = true;
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    gate.rebuild([], [], None, world.now_us).unwrap();
    assert_eq!(gate.halt(), Some(Reason::Halted));
    let early = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(early.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(gate.halt(), Some(Reason::Halted));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    let idle = (State::Idle, Some(Reason::NoWave));
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!((resumed.state, resumed.reason), idle);
    world.later(1);
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let halted = (State::Halted, Some(Reason::StoreRegression));
    assert_eq!(installed.decisions, [Decision::Accepted]);
    assert_eq!((installed.state, installed.reason), halted);
    assert_eq!(installed.admitted, []);
}

#[test]
fn a_resume_ahead_of_the_first_rebuild_leaves_the_presumed_halt_over_a_restored_action() {
    let mut world = World::new();
    let row = logged_transfer(&world, 7, 3);
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    let early = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(early.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(gate.halt(), Some(Reason::Halted));
    gate.rebuild([row], [], None, world.now_us).unwrap();
    world.later(1);
    let held = tick(&mut gate, &mut world, Vec::new());
    let halted = (State::Halted, Some(Reason::Halted));
    assert_eq!((held.state, held.reason), halted);
    let withheld = gate.deliverable(row.id, &world.observation());
    assert_eq!(withheld, Err(Reason::Halted));
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    assert_eq!(gate.deliverable(row.id, &world.observation()), Ok(()));
}

#[test]
fn a_reopen_over_a_presumed_gate_with_no_rebuild_gives_a_new_gate_that_holds_the_halt() {
    let mut world = World::new();
    let wide = Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap();
    let mut first = Gate::new(wide);
    first.presume(Order::of(RUN_S, 0));
    tick(&mut first, &mut world, Vec::new());
    assert!(first.kept().count() > 0);
    assert_eq!(first.fits(&bounds()), Ok(()));
    let reopened = Gate::succeeding(bounds(), &first);
    let read = (reopened.halt(), reopened.kept().count());
    assert_eq!(read, (Some(Reason::Halted), 0));
    first.rebuild([], [], None, world.now_us).unwrap();
    assert_eq!(first.fits(&bounds()), Err(Reason::HostCap));
    assert!(Gate::succeeding(wide, &first).kept().count() > 0);
}

fn halt_behind_a_change_read_ahead_of_the_first_rebuild(logged: bool) -> Option<Reason> {
    let mut world = World::new();
    let row = logged_transfer(&world, 7, 3);
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.push(shard(3));
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    world.omitted.clear();
    take_over(&mut world, 3, 1);
    tick(&mut gate, &mut world, Vec::new());
    let log = match logged {
        true => vec![row],
        false => Vec::new(),
    };
    gate.rebuild(log, [], None, world.now_us).unwrap();
    world.later(1);
    let early = tick(&mut gate, &mut world, vec![resumption()]);
    let rebuilding = [Decision::Refused(Reason::Rebuilding)];
    assert_eq!(early.decisions, rebuilding, "logged {logged}");
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted], "logged {logged}");
    gate.halt()
}

#[test]
fn a_presumed_gate_notes_no_owner_change_ahead_of_its_first_rebuild() {
    let explained = halt_behind_a_change_read_ahead_of_the_first_rebuild(true);
    assert_eq!(explained, None);
    let unexplained = halt_behind_a_change_read_ahead_of_the_first_rebuild(false);
    assert_eq!(unexplained, Some(Reason::Takeover));
}

fn granted(until_us: u64) -> Authorization {
    let wave = Wave {
        zone: ZONE,
        color: A,
    };
    Authorization {
        wave,
        target: NEW,
        until_us,
    }
}

fn start_until(until_us: u64) -> Command {
    Command::Start {
        order: mint(),
        release: release(1, NEW),
        authorization: granted(until_us),
    }
}

fn rollback_until(until_us: u64) -> Command {
    Command::Rollback {
        order: mint(),
        release: release(1, NEW),
        authorization: granted(until_us),
    }
}

fn lived(life_us: u64) -> Bounds {
    Bounds::new(1, 1, 10, 10_000, 5_000, 100, 0, life_us).unwrap()
}

#[test]
fn a_start_that_would_renew_a_lapsed_wave_reads_halted_behind_a_presumed_halt_until_a_resume() {
    let mut world = World::new();
    let mut first = Gate::new(lived(7_200));
    first.rebuild([], [], None, world.now_us).unwrap();
    let held_us = world.now_us + 3_600;
    let held = start_until(held_us);
    let installed = tick(&mut first, &mut world, vec![held.clone()]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    let canary = installed.admitted[0].id;
    world.later(20);
    let mut gate = Gate::new(lived(7_200));
    gate.presume(Order::of(RUN_S, 0));
    let record = first.handover();
    gate.rebuild(first.logged(), [], record, world.now_us)
        .unwrap();
    let near_us = world.now_us + 1_800;
    assert!(near_us < held_us);
    let halted = (Some(Reason::Halted), Some(held_us), Err(Reason::Halted));
    let rows = [
        (
            "a copy of the held start, which reads its first answer",
            held,
            Decision::Accepted,
        ),
        (
            "a start that renews",
            start_until(near_us),
            Decision::Refused(Reason::Halted),
        ),
        (
            "the held start under a new order",
            start_until(held_us),
            Decision::Refused(Reason::Halted),
        ),
    ];
    let read = |gate: &mut Gate, world: &mut World| {
        let end = gate.installed().map(|(_, granted)| granted.until_us);
        (
            gate.halt(),
            end,
            gate.deliverable(canary, &world.observation()),
        )
    };
    for (row, command, decision) in rows {
        world.later(1);
        let outcome = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(outcome.decisions, [decision], "{row}");
        let state = (outcome.state, outcome.reason, outcome.admitted.len());
        assert_eq!(state, (State::Halted, Some(Reason::Halted), 0), "{row}");
        assert_eq!(read(&mut gate, &mut world), halted, "{row}");
    }
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(resumed.decisions, [Decision::Accepted]);
    let lapsed = (State::Held, Some(Reason::Authorization));
    assert_eq!((resumed.state, resumed.reason), lapsed);
    let unrenewed = (None, Some(held_us), Err(Reason::Authorization));
    assert_eq!(read(&mut gate, &mut world), unrenewed);
    world.later(1);
    let renewed = tick(&mut gate, &mut world, vec![start_until(near_us)]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(read(&mut gate, &mut world), (None, Some(near_us), Ok(())));
}

#[test]
fn a_presumed_halt_reads_ahead_of_the_operator_s_hold_and_a_resume_under_the_hold_delivers_no_copy()
{
    let mut world = World::new();
    let row = logged_transfer(&world, 7, 3);
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    gate.rebuild([row], [], None, world.now_us).unwrap();
    world.inputs.operator = true;
    let mut read = |world: &mut World, resume: bool| {
        world.later(1);
        let mut commands = vec![handoff(world, 2, 8)];
        commands.extend(resume.then_some(resumption()));
        commands.reverse();
        let outcome = gate.tick(&world.observation(), commands);
        let delivery = gate.deliverable(row.id, &world.observation());
        let decided = outcome.decisions;
        (
            decided,
            outcome.state,
            outcome.reason,
            delivery,
            gate.halt(),
        )
    };
    let refused = |reason: Reason| Decision::Refused(reason);
    let halt = Reason::Halted;
    let halted = (
        vec![refused(halt)],
        State::Halted,
        Some(halt),
        Err(halt),
        Some(halt),
    );
    assert_eq!(read(&mut world, false), halted);
    let hold = Reason::OperatorHold;
    let held = |decided| (decided, State::Held, Some(hold), Err(hold), None);
    let resumed = vec![Decision::Accepted, refused(hold)];
    assert_eq!(read(&mut world, true), held(resumed));
    assert_eq!(read(&mut world, false), held(vec![refused(hold)]));
    world.inputs.operator = false;
    let (.., delivery, _) = read(&mut world, false);
    assert_eq!(delivery, Ok(()));
}

#[test]
fn a_reopen_over_a_presumed_halt_holds_a_rollback_to_the_longest_life_of_its_own_bounds() {
    for rebuilt in [false, true] {
        let mut world = World::new();
        let mut first = Gate::new(lived(7_200));
        first.presume(Order::of(RUN_S, 0));
        if rebuilt {
            first.rebuild([], [], None, world.now_us).unwrap();
        }
        assert_eq!(first.fits(&lived(3_600)), Ok(()), "rebuilt {rebuilt}");
        let mut gate = Gate::succeeding(lived(3_600), &first);
        gate.rebuild([], [], None, world.now_us).unwrap();
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        let far = rollback_until(world.now_us + 3_601);
        let refused = tick(&mut gate, &mut world, vec![far]);
        let beyond = [Decision::Refused(Reason::Authorization)];
        assert_eq!(refused.decisions, beyond, "rebuilt {rebuilt}");
        let halted = (State::Halted, Some(Reason::Halted));
        assert_eq!((refused.state, refused.reason), halted, "rebuilt {rebuilt}");
        assert_eq!(gate.halt(), Some(Reason::Halted), "rebuilt {rebuilt}");
        world.later(1);
        let near = rollback_until(world.now_us + 3_600);
        let installed = tick(&mut gate, &mut world, vec![near]);
        assert_eq!(
            installed.decisions,
            [Decision::Accepted],
            "rebuilt {rebuilt}"
        );
        assert_eq!(gate.halt(), None, "rebuilt {rebuilt}");
        assert_eq!(admitted_pairs(&installed), [(1, 1)], "rebuilt {rebuilt}");
    }
}

#[test]
fn a_former_owner_that_never_ends_its_planned_exit_holds_no_host_under_a_presumed_halt_or_behind_its_resume()
 {
    for status in [ExitStatus::Withdrawn, ExitStatus::Waiting] {
        for logged in [false, true] {
            let name = format!("{status:?}, logged {logged}");
            let mut world = World::new();
            let row = logged_transfer(&world, 7, 5);
            world.complete(&row);
            world.records.get_mut(&shard(5)).unwrap().standby = Some(host(2));
            world.departed.last_mut().unwrap().1.exit = exit(operation(7), status);
            let mut gate = Gate::new(bounds());
            gate.presume(Order::of(RUN_S, 0));
            let log = logged.then_some(row);
            gate.rebuild(log, [], None, world.now_us).unwrap();
            for _ in 0..30 {
                world.later(20);
                let command = handoff(&world, 1, 8);
                let held = tick(&mut gate, &mut world, vec![command]);
                let refused = [Decision::Refused(Reason::Halted)];
                assert_eq!(held.decisions, refused, "{name}");
                let halted = (State::Halted, Some(Reason::Halted));
                assert_eq!((held.state, held.reason), halted, "{name}");
                let flight = gate.flight(&world.observation());
                assert!(!flight.hosts.contains(&host(1)), "{name}: {flight:?}");
            }
            assert_eq!(gate.unreleased().count(), 0, "{name}");
            world.later(20);
            let resumed = tick(&mut gate, &mut world, vec![resumption()]);
            assert_eq!(resumed.decisions, [Decision::Accepted], "{name}");
            assert_eq!(gate.halt(), None, "{name}");
            world.later(20);
            let command = handoff(&world, 1, 8);
            let next = tick(&mut gate, &mut world, vec![command]);
            assert_eq!(admitted_pairs(&next), [(1, 1)], "{name}");
        }
    }
}

#[test]
fn a_presumed_gate_counts_an_unverified_transfer_of_the_record_it_took_as_sent() {
    let halted = (State::Halted, Some(Reason::Halted));
    let takeover = (State::Halted, Some(Reason::Takeover));
    let alarmed = (State::Halted, Some(Reason::StoreRegression));
    let rows = [
        (
            "the transfer ran as admitted",
            (true, false),
            false,
            halted,
            None,
        ),
        (
            "host 3 serves at the attempt the transfer wrote",
            (true, false),
            true,
            halted,
            Some(Reason::Takeover),
        ),
        (
            "an open that read the gate",
            (false, false),
            false,
            takeover,
            None,
        ),
        (
            "the record holds the halt of a store alarm, and the transfer ran as admitted",
            (true, true),
            false,
            alarmed,
            None,
        ),
    ];
    let cases = (rows.into_iter()).flat_map(|row| [false, true].map(|handed_on| (row, handed_on)));
    for ((name, (presumed, alarm), served, under, behind), handed_on) in cases {
        let name = format!("{name}, handed on {handed_on}");
        let mut world = World::new();
        let mut earlier = gate();
        let command = handoff(&world, 1, 7);
        let admitted = earlier.tick(&world.observation(), vec![command]);
        let action = admitted.admitted[0];
        if alarm {
            world.later(1);
            world.inputs.store_alarm = true;
            let latched = earlier.tick(&world.observation(), Vec::new());
            assert_eq!((latched.state, latched.reason), alarmed, "{name}");
            world.inputs.store_alarm = false;
        }
        let mut gate = Gate::new(bounds());
        if presumed {
            gate.presume(Order::of(RUN_S, 0));
        }
        let record = earlier.handover();
        let rebuilt = gate.rebuild(earlier.logged(), [], record, world.now_us);
        assert_eq!(rebuilt, Ok(()), "{name}");
        if handed_on {
            let mut reader = Gate::new(bounds());
            let read = reader.rebuild(gate.logged(), [], gate.handover(), world.now_us);
            assert_eq!(read, Ok(()), "{name}");
            gate = reader;
        }
        match served {
            false => world.complete(&action),
            true => {
                take_over(&mut world, 1, 3);
                world.records.get_mut(&shard(1)).unwrap().standby = None;
                let entry = serving_entry(&world.records[&shard(1)]);
                world.entries.insert(shard(1), entry);
            }
        }
        world.later(1);
        let first = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((first.state, first.reason), under, "{name}");
        assert_eq!(gate.unreleased().count(), 1, "{name}");
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(resumed.decisions, [Decision::Accepted], "{name}");
        assert_eq!(gate.halt(), behind, "{name}");
        if behind != Some(Reason::Takeover) {
            continue;
        }
        for batched in [true, false] {
            let (mut gate, mut world) = (gate.clone(), world.clone());
            world.later(1);
            let abandon = Command::Abandon { id: action.id };
            let decided = match batched {
                true => tick(&mut gate, &mut world, vec![abandon, resumption()]).decisions,
                false => {
                    let ended = tick(&mut gate, &mut world, vec![abandon]).decisions;
                    world.later(1);
                    let resumed = tick(&mut gate, &mut world, vec![resumption()]).decisions;
                    [ended, resumed].concat()
                }
            };
            assert_eq!(
                (decided, gate.halt()),
                (vec![Decision::Accepted; 2], None),
                "{name}, batched {batched}: the row's grade raised the takeover, and the abandon of its \
                 presumed send states it no second time"
            );
        }
    }
}

#[test]
fn an_abandon_of_a_transfer_that_a_presumed_gate_counted_as_sent_notes_its_target_s_ownership() {
    #[derive(Clone, Copy, PartialEq)]
    enum View {
        Read,
        Omitted,
        Unread,
    }
    let rows = [
        ("the record of the gate before it", true, View::Read, true),
        ("the log alone", false, View::Read, true),
        (
            "the record of the gate before it, and the abandon's tick omits the shard",
            true,
            View::Omitted,
            true,
        ),
        (
            "the record of the gate before it, and the abandon's tick lists the shard with its record unread",
            true,
            View::Unread,
            true,
        ),
        (
            "the record of the gate before it, and host 1 owns still",
            true,
            View::Read,
            false,
        ),
        (
            "the log alone, and host 1 owns still",
            false,
            View::Read,
            false,
        ),
        (
            "the record of the gate before it, the abandon's tick lists the shard with its record unread, \
             and host 1 owns still",
            true,
            View::Unread,
            false,
        ),
    ];
    let cases = (rows.into_iter()).flat_map(|row| [true, false].map(|batched| (row, batched)));
    for ((name, recorded, view, moved), batched) in cases {
        let name = format!("{name}, batched {batched}");
        let mut world = World::new();
        let mut earlier = gate();
        let command = handoff(&world, 1, 7);
        let admitted = earlier.tick(&world.observation(), vec![command]);
        let action = admitted.admitted[0];
        let mut gate = Gate::new(bounds());
        gate.presume(Order::of(RUN_S, 0));
        let record = recorded.then(|| earlier.handover());
        let rebuilt = gate.rebuild(earlier.logged(), [], record, world.now_us);
        assert_eq!(rebuilt, Ok(()), "{name}");
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        if moved {
            take_over(&mut world, 1, 3);
            world.records.get_mut(&shard(1)).unwrap().standby = None;
            world.hosts.get_mut(&host(3)).unwrap().fresh = false;
        }
        match view {
            View::Read => {}
            View::Omitted => {
                world.later(1);
                tick(&mut gate, &mut world, Vec::new());
                world.omitted.push(shard(1));
            }
            View::Unread => world.unread.push(shard(1)),
        }
        world.later(1);
        let abandon = Command::Abandon { id: action.id };
        let decided = match batched {
            true => tick(&mut gate, &mut world, vec![abandon, resumption()]).decisions,
            false => {
                let ended = tick(&mut gate, &mut world, vec![abandon]).decisions;
                world.later(1);
                let resumed = tick(&mut gate, &mut world, vec![resumption()]).decisions;
                [ended, resumed].concat()
            }
        };
        assert_eq!(decided, [Decision::Accepted; 2], "{name}");
        world.omitted.clear();
        world.unread.clear();
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            gate.halt(),
            moved.then_some(Reason::Takeover),
            "{name}: where host 3 owns the shard at the attempt behind the admitted one, no report shows \
             how, and the abandon of the presumed send leaves the takeover to latch"
        );
    }
}

#[test]
fn a_copy_that_the_phase_sends_replaces_the_presumed_send_of_its_transfer() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let admitted = earlier.tick(&world.observation(), vec![command]);
    let action = admitted.admitted[0];
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    let record = earlier.handover();
    let rebuilt = gate.rebuild(earlier.logged(), [], record, world.now_us);
    assert_eq!(rebuilt, Ok(()));
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, gate.halt()),
        (vec![Decision::Accepted], None)
    );
    world.later(1);
    let sending = world.observation();
    assert_eq!(gate.deliverable(action.id, &sending), Ok(()));
    gate.sent(action.id);
    take_over(&mut world, 1, 3);
    world.records.get_mut(&shard(1)).unwrap().standby = None;
    world.hosts.get_mut(&host(3)).unwrap().fresh = false;
    world.later(1);
    let abandon = Command::Abandon { id: action.id };
    let ended = tick(&mut gate, &mut world, vec![abandon]);
    assert_eq!(
        (ended.decisions, gate.halt()),
        (vec![Decision::Accepted], None),
        "the abandoned transfer was sent, so it explains host 3 on the tick of the abandon as any sent one does"
    );
}

#[test]
fn a_report_against_a_transfer_behind_the_tick_that_its_presumed_send_explained_halts_behind_the_resume()
 {
    use crate::failover::report::Restart;
    let rows = [
        (
            "host 1 reports the transfer refused",
            ExitStatus::Restarting(Restart::TransferRefused),
        ),
        ("host 1 reports a resume in place", resumed()),
    ];
    for (name, left) in rows {
        let mut world = World::new();
        let mut earlier = gate();
        let command = handoff(&world, 1, 7);
        let admitted = earlier.tick(&world.observation(), vec![command]);
        let action = admitted.admitted[0];
        let mut gate = Gate::new(bounds());
        gate.presume(Order::of(RUN_S, 0));
        let record = earlier.handover();
        let rebuilt = gate.rebuild(earlier.logged(), [], record, world.now_us);
        assert_eq!(rebuilt, Ok(()), "{name}");
        let owned = world.entries[&shard(1)];
        let record = world.records.get_mut(&shard(1)).unwrap();
        record.owner = host(3);
        record.attempts += 1;
        record.standby = None;
        world.hosts.get_mut(&host(3)).unwrap().fresh = false;
        world.later(1);
        let explained = tick(&mut gate, &mut world, Vec::new());
        let recorded: Vec<Host> = (gate.kept())
            .filter(|kept| kept.shard == shard(1))
            .map(|kept| kept.owner)
            .collect();
        assert_eq!(
            ((explained.state, explained.reason), recorded),
            ((State::Halted, Some(Reason::Halted)), vec![host(3)]),
            "{name}: the record names host 3 at the attempt the transfer wrote, ahead of either host's \
             report. The presumed send explains it, and the gate records host 3"
        );
        let entry = VolumeEntry {
            exit: exit(action.id, left),
            ..owned
        };
        world.departed.push((host(1), entry));
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt()),
            (vec![Decision::Accepted], Some(Reason::Takeover)),
            "{name}: the report reads against the transfer whose presumed send explained host 3, so \
             the resume leaves the takeover latched"
        );
    }
}

#[test]
fn an_abandon_of_a_presumed_send_under_another_shard_s_takeover_notes_its_target_s_ownership() {
    let rows = [
        ("the record holds shard 2's takeover", true, true),
        ("shard 2 changes owner behind the first resume", false, true),
        (
            "the record holds shard 2's takeover, and host 1 owns still",
            true,
            false,
        ),
        (
            "shard 2 changes owner behind the first resume, and host 1 owns still",
            false,
            false,
        ),
    ];
    let cases = (rows.into_iter()).flat_map(|row| [true, false].map(|batched| (row, batched)));
    let (mut read, mut expected) = (Vec::new(), Vec::new());
    for ((name, recorded, moved), batched) in cases {
        let name = format!("{name}, batched {batched}");
        let mut world = World::new();
        let mut earlier = gate();
        let command = handoff(&world, 1, 7);
        let action = earlier.tick(&world.observation(), vec![command]).admitted[0];
        if recorded {
            take_over(&mut world, 2, 4);
            world.later(1);
            earlier.tick(&world.observation(), Vec::new());
            assert_eq!(earlier.halt(), Some(Reason::Takeover), "{name}");
        }
        let mut gate = Gate::new(bounds());
        gate.presume(Order::of(RUN_S, 0));
        let rebuilt = gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
        assert_eq!(rebuilt, Ok(()), "{name}");
        if moved {
            take_over(&mut world, 1, 3);
            world.records.get_mut(&shard(1)).unwrap().standby = None;
            world.hosts.get_mut(&host(3)).unwrap().fresh = false;
        }
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        if !recorded {
            world.later(1);
            let resumed = tick(&mut gate, &mut world, vec![resumption()]);
            assert_eq!(
                (resumed.decisions, gate.halt()),
                (vec![Decision::Accepted], None),
                "{name}: the presumed send explains host 3, and the first resume ends the presumed halt"
            );
            take_over(&mut world, 2, 4);
            world.later(1);
            tick(&mut gate, &mut world, Vec::new());
        }
        assert_eq!(
            (gate.halt(), gate.unreleased().count()),
            (Some(Reason::Takeover), 1),
            "{name}: shard 2's takeover stands, and the handoff of shard 1 stands unreleased"
        );
        world.later(1);
        let abandon = Command::Abandon { id: action.id };
        let decided = match batched {
            true => tick(&mut gate, &mut world, vec![abandon, resumption()]).decisions,
            false => {
                let ended = tick(&mut gate, &mut world, vec![abandon]).decisions;
                world.later(1);
                let resumed = tick(&mut gate, &mut world, vec![resumption()]).decisions;
                [ended, resumed].concat()
            }
        };
        assert_eq!(decided, [Decision::Accepted; 2], "{name}");
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        read.push((name.clone(), gate.halt()));
        expected.push((name, moved.then_some(Reason::Takeover)));
    }
    assert_eq!(
        read, expected,
        "the resume ends shard 2's takeover, and where host 3 owns shard 1 with no report that shows how, \
         the abandon of the presumed send left that change to latch behind it"
    );
}

#[test]
fn a_presumed_send_starts_its_progress_bound_on_the_first_tick_that_reads_no_halt() {
    let mut world = World::new();
    let mut earlier = gate();
    let command = handoff(&world, 1, 7);
    let action = earlier.tick(&world.observation(), vec![command]).admitted[0];
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    let rebuilt = gate.rebuild(earlier.logged(), [], earlier.handover(), world.now_us);
    assert_eq!(rebuilt, Ok(()));
    for behind in 1..=30 {
        world.later(1_000);
        let held = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (
                held.state,
                held.reason,
                gate.overdue_at(action.id, world.now_us)
            ),
            (State::Halted, Some(Reason::Halted), false),
            "{behind},000 us behind the rebuild: the record held the handoff with no copy out, the gate \
             counts it as sent, and under the presumed halt its bound of 10,000 us has not begun"
        );
    }
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(
        (resumed.decisions, resumed.state, resumed.reason),
        (vec![Decision::Accepted], State::Verifying, None)
    );
    world.later(10_000);
    let within = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((within.state, within.reason), (State::Verifying, None));
    world.later(1);
    let past = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (past.state, past.reason),
        (State::Halted, Some(Reason::ProgressUnverified)),
        "10,001 us behind the tick that decided the resume, the first that read no halt"
    );
}

#[test]
fn a_resume_of_a_phase_ahead_of_an_unread_open_ends_no_presumed_halt_on_a_gate_behind_that_open() {
    type Behind = fn(&Gate, &World) -> Gate;
    let rows: [(&str, Behind); 3] = [
        ("the gate of the unread open", |first, _| first.clone()),
        ("the gate of a reopen over it", |first, world| {
            let mut gate = Gate::succeeding(bounds(), first);
            gate.rebuild([], [], None, world.now_us).unwrap();
            gate
        }),
        (
            "a successor that opened read with its record",
            |first, world| {
                let mut gate = Gate::new(bounds());
                let handed = first.handover();
                gate.rebuild([], [], handed, world.now_us).unwrap();
                gate
            },
        ),
    ];
    for (name, behind) in rows {
        let mut world = ownerless();
        let mut first = Gate::new(bounds());
        first.presume(Order::of(RUN_S, 0));
        first.rebuild([], [], None, world.now_us).unwrap();
        world.later(1);
        tick(&mut first, &mut world, Vec::new());
        let mut gate = behind(&first, &world);
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        world.later(1);
        let late = tick(
            &mut gate,
            &mut world,
            vec![Command::Resume { order: EARLY }],
        );
        assert_eq!(
            (late.decisions, gate.halt()),
            (
                vec![Decision::Refused(Reason::Overtaken)],
                Some(Reason::Halted)
            ),
            "{name}: a resume of the phase ahead of the unread open stands at or below that open's floor"
        );
        world.later(1);
        let resumed = tick(&mut gate, &mut world, vec![resumption()]);
        assert_eq!(
            (resumed.decisions, gate.halt()),
            (vec![Decision::Accepted], None),
            "{name}: a resume under an order above the floor ends the presumed halt"
        );
    }
}

fn lost_behind_an_admission(color: Color) -> (Vec<Action>, World) {
    let (mut gate, mut world) = (gate(), World::new());
    let mut log = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted;
    if color == A {
        return (log, world);
    }
    loop {
        let last = *log.last().unwrap();
        if world.records[&last.shard.0].attempts == last.shard.2 {
            world.complete(&last);
        }
        world.later(20);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        log.extend(outcome.admitted);
        if outcome.state == State::Done {
            world.later(20);
            let begun = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
            log.extend(begun.admitted);
            return (log, world);
        }
    }
}

fn opened_unread_over(log: &[Action], world: &mut World) -> Gate {
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(RUN_S, 0));
    gate.rebuild(log.iter().copied(), [], None, world.now_us)
        .unwrap();
    world.later(20);
    let halted = tick(&mut gate, world, Vec::new());
    let presumed = (State::Halted, Some(Reason::Halted));
    assert_eq!((halted.state, halted.reason), presumed);
    gate
}

fn resumed_over(log: &[Action], world: &mut World) -> Gate {
    let mut gate = opened_unread_over(log, world);
    world.later(20);
    let outcome = tick(&mut gate, world, vec![resumption()]);
    assert_eq!(outcome.decisions, [Decision::Accepted]);
    assert_eq!(
        (outcome.state, outcome.reason, gate.unreleased().count()),
        (State::Verifying, None, 1),
        "each finished restart of the log reads its evidence again, and the log's last restart stands unreleased"
    );
    let last = log.last().unwrap();
    assert_eq!(
        gate.deliverable(last.id, &world.observation()),
        Err(Reason::Authorization),
        "the rebuild installed no wave, and a restart's delivery asks for an installed wave of its release"
    );
    gate
}

#[test]
fn a_start_of_the_finished_first_color_sends_the_later_color_s_restart() {
    let (log, mut world) = lost_behind_an_admission(B);
    let last = *log.last().unwrap();
    assert_eq!(world.hosts[&last.host].placement.color, B);
    let mut gate = resumed_over(&log, &mut world);
    world.later(20);
    let later = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    assert_eq!(
        later.decisions,
        [Decision::Refused(Reason::Order)],
        "the restored restart stands unreleased, so the release's first color reads unfinished"
    );
    world.later(20);
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (first.decisions, first.admitted),
        (vec![Decision::Accepted], Vec::new()),
        "the first color of the order stands behind no earlier color, and its finished restarts stay verified"
    );
    assert_eq!(gate.deliverable(last.id, &world.observation()), Ok(()));
    world.complete(&last);
    let mut ended = None;
    for behind in 1..=8 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            outcome.admitted,
            [],
            "tick {behind}: the log holds each finished restart of color A, so the gate restarts none of them again"
        );
        if outcome.state == State::Done {
            ended = Some(behind);
            break;
        }
    }
    assert!(
        ended.is_some(),
        "color A reads `Done` once the restored restart has verified"
    );
}

#[test]
fn past_the_bound_an_abandon_alone_frees_a_gate_from_the_log_alone() {
    let unverified = (State::Halted, Some(Reason::ProgressUnverified));
    for color in [A, B] {
        let (log, mut world) = lost_behind_an_admission(color);
        let mut gate = resumed_over(&log, &mut world);
        let last = *log.last().unwrap();
        world.later(10_001);
        let past = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((past.state, past.reason), unverified, "{color:?}");
        let (accepted, refused) = (Decision::Accepted, Decision::Refused);
        let wave = |color| start(color, release(1, NEW));
        let back = || rollback_of(release(2, OLD));
        let sends = [
            (vec![resumption()], vec![accepted]),
            (vec![wave(color)], vec![refused(Reason::Halted)]),
            (vec![back()], vec![refused(Reason::Busy)]),
            (vec![resumption(), wave(A)], vec![accepted, accepted]),
        ];
        for (commands, decisions) in sends {
            world.later(20);
            let outcome = tick(&mut gate, &mut world, commands);
            assert_eq!(
                (outcome.decisions, outcome.state, outcome.reason),
                (decisions, unverified.0, unverified.1),
                "{color:?}: a `Resume` renews the bound of the restarts this gate admitted, and the restored \
                 restart keeps the bound that began at the rebuild, so the halt latches again on that tick"
            );
            assert_eq!(
                gate.deliverable(last.id, &world.observation()),
                Err(Reason::Halted),
                "{color:?}"
            );
        }
        world.later(20);
        let commands = vec![Command::Abandon { id: last.id }, back()];
        let outcome = tick(&mut gate, &mut world, commands);
        assert_eq!(outcome.decisions, [accepted, accepted], "{color:?}");
        assert_ne!(outcome.state, State::Halted, "{color:?}");
    }
}

#[test]
fn the_zone_hold_spends_the_bound_of_an_unsent_restart_that_a_gate_took_from_the_log() {
    let (log, mut world) = lost_behind_an_admission(A);
    world.inputs.operator = true;
    let mut gate = opened_unread_over(&log, &mut world);
    world.later(20);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    let held = (State::Held, Some(Reason::OperatorHold));
    assert_eq!((resumed.state, resumed.reason), held);
    let last = log.last().unwrap();
    assert_eq!(
        gate.deliverable(last.id, &world.observation()),
        Err(Reason::OperatorHold),
        "the hold withholds the restart's first copy"
    );
    world.later(9_960);
    let within = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (within.state, within.reason),
        held,
        "10,000 us behind the rebuild, the progress bound of the fixture"
    );
    world.later(1);
    let past = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (past.state, past.reason),
        (State::Halted, Some(Reason::ProgressUnverified)),
        "10,001 us behind the rebuild: the restored row's bound runs from the rebuild under the hold, with the \
         first copy withheld"
    );
}
