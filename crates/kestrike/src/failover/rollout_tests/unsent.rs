use super::gate::{admitted_pairs, solo};
use super::rules::{gate_with, handoff};
use super::*;

fn back() -> Command {
    Command::Rollback {
        order: mint(),
        release: release(3, OLD),
        authorization: approval(
            &release(3, OLD),
            Wave {
                zone: ZONE,
                color: A,
            },
            1_000_000_000,
        )
        .returning(),
    }
}

fn unattended(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    world.later(1);
    gate.tick(&world.observation(), commands)
}

fn standing(gate: &Gate) -> Vec<ExitOperation> {
    gate.unreleased().map(|action| action.id).collect()
}

fn admitted() -> (World, Gate, Action) {
    let (mut world, mut gate) = (solo(), gate());
    let first = unattended(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    (world, gate, first.admitted[0])
}

fn halted() -> (World, Gate, Action) {
    let (mut world, mut gate, action) = admitted();
    for _ in 0..3 {
        world.later(10_000);
        unattended(&mut gate, &mut world, Vec::new());
    }
    assert_eq!(gate.halt(), Some(Reason::ProgressUnverified));
    (world, gate, action)
}

fn over_the_log(gate: &Gate, mut next: Gate, now_us: u64) -> Gate {
    next.rebuild(gate.logged(), [], None, now_us).unwrap();
    next
}

#[test]
fn a_rollback_ends_an_unsent_restart_and_stays_busy_where_the_gate_cannot_rule_a_copy_out() {
    type Road = fn(Gate, &Action, u64) -> Gate;
    let roads: [(&str, bool, Road); 9] = [
        ("no copy", true, |gate, _, _| gate),
        ("a rebuild over its own log", true, |gate, _, now_us| {
            over_the_log(&gate, gate.clone(), now_us)
        }),
        ("a reopen under its halt", true, |gate, _, now_us| {
            over_the_log(&gate, Gate::succeeding(bounds(), &gate), now_us)
        }),
        ("a copy", false, |mut gate, action, _| {
            gate.sent(action.id);
            gate
        }),
        (
            "a reopen behind a copy",
            false,
            |mut gate, action, now_us| {
                gate.sent(action.id);
                over_the_log(&gate, Gate::succeeding(bounds(), &gate), now_us)
            },
        ),
        ("a new gate over the log", false, |gate, _, now_us| {
            over_the_log(&gate, Gate::new(bounds()), now_us)
        }),
        ("a presumed halt over the log", false, |gate, _, now_us| {
            let mut next = Gate::new(bounds());
            next.presume(EARLY);
            next = over_the_log(&gate, next, now_us);
            next.presume_sent();
            next
        }),
        ("the record", false, |gate, _, now_us| {
            let mut next = Gate::new(bounds());
            next.rebuild([], [], gate.handover(), now_us).unwrap();
            next
        }),
        ("the record of a reopen", false, |gate, _, now_us| {
            let reopened = Gate::succeeding(bounds(), &gate);
            let mut next = Gate::new(bounds());
            next.rebuild(gate.logged(), [], reopened.handover(), now_us)
                .unwrap();
            next
        }),
    ];
    for (name, ends, road) in roads {
        let (mut world, gate, action) = halted();
        let mut gate = road(gate, &action, world.now_us);
        unattended(&mut gate, &mut world, Vec::new());
        assert_eq!(standing(&gate), [action.id], "{name}");
        world.inputs.operator = true;
        let read = unattended(&mut gate, &mut world, vec![back()]);
        let (decision, left) = match ends {
            true => (Decision::Accepted, vec![]),
            false => (Decision::Refused(Reason::Busy), vec![action.id]),
        };
        assert_eq!(read.decisions, [decision], "{name}");
        assert_eq!(standing(&gate), left, "{name}");
        let flight = gate.flight(&world.observation()).hosts;
        assert_eq!(flight.is_empty(), ends, "{name}: {flight:?}");
        assert_eq!(read.abandoned, [], "{name}");
    }
}

#[test]
fn a_start_of_another_release_ends_an_unsent_restart_and_one_of_its_own_release_leaves_it() {
    for (command, ends) in [
        (start(A, release(2, NEW)), true),
        (renewal(A, release(1, NEW), 1), false),
        (back(), true),
    ] {
        let (mut world, mut gate, action) = admitted();
        let read = unattended(&mut gate, &mut world, vec![anew(command.reapproved())]);
        assert_eq!(read.decisions, [Decision::Accepted]);
        assert_eq!(standing(&gate).contains(&action.id), !ends);
        assert_eq!(admitted_pairs(&read), [(1, 1)][..usize::from(ends)]);
        let delivery = gate.deliverable(action.id, &world.observation());
        let wanted = if ends { Err(Reason::Unknown) } else { Ok(()) };
        assert_eq!(delivery, wanted);
    }
}

#[test]
fn a_rollback_ends_an_unsent_retry_and_waits_for_one_whose_copy_left() {
    for sent in [false, true] {
        let (mut world, mut gate, action) = admitted();
        gate.sent(action.id);
        resumed_in_place(&mut world, &action, action.id);
        unattended(&mut gate, &mut world, Vec::new());
        world.later(100);
        let retried = unattended(&mut gate, &mut world, Vec::new());
        let retry = retried.admitted[0];
        assert_eq!((retry.retry, standing(&gate)), (1, vec![retry.id]));
        if sent {
            gate.sent(retry.id);
        }
        world.inputs.operator = true;
        let read = unattended(&mut gate, &mut world, vec![back()]);
        let (decision, left) = match sent {
            false => (Decision::Accepted, vec![]),
            true => (Decision::Refused(Reason::Busy), vec![retry.id]),
        };
        assert_eq!(read.decisions, [decision], "sent {sent}");
        assert_eq!(standing(&gate), left, "sent {sent}");
    }
}

#[test]
fn a_rollback_that_the_gate_refuses_ends_no_unsent_restart() {
    let changed = |change: fn(&mut Release, &mut Authorization)| {
        let mut command = back();
        if let Command::Rollback {
            release,
            authorization,
            ..
        } = &mut command
        {
            change(release, authorization);
        }
        command
    };
    let refusals = [
        (
            changed(|_, authorization| *authorization = authorization.ending(1)),
            Reason::Authorization,
        ),
        (
            changed(|release, _| {
                release.formats.retain(|(digest, _)| *digest == NEW);
            })
            .reapproved(),
            Reason::Digest,
        ),
        (
            changed(|release, authorization| {
                let wave = Wave {
                    zone: ZONE,
                    color: B,
                };
                *authorization = approval(release, wave, authorization.until_us()).returning();
            }),
            Reason::Order,
        ),
    ];
    for (command, reason) in refusals {
        let (mut world, mut gate, action) = admitted();
        let read = unattended(&mut gate, &mut world, vec![anew(command)]);
        assert_eq!(read.decisions, [Decision::Refused(reason)]);
        assert_eq!(standing(&gate), [action.id], "{reason:?}");
        let delivery = gate.deliverable(action.id, &world.observation());
        assert_eq!(delivery, Ok(()), "{reason:?}");
    }
}

#[test]
fn a_rollback_refused_busy_for_a_sent_restart_or_a_handoff_ends_no_unsent_restart_beside_it() {
    for handed in [false, true] {
        let mut world = World::new();
        world.put(shard_record(5, 1, Some(3)));
        let mut gate = gate_with(2, 1);
        let first = unattended(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        gate.sent(first.admitted[0].id);
        world.later(20);
        world.complete(&first.admitted[0]);
        let mut beside = Vec::new();
        if handed {
            let command = handoff(&world, 2, 7);
            let moved = unattended(&mut gate, &mut world, vec![command]);
            beside.extend(moved.admitted);
        }
        while beside.len() < 2 {
            let next = unattended(&mut gate, &mut world, Vec::new());
            assert_eq!(next.admitted.len(), 1, "handed {handed}: {next:?}");
            beside.extend(next.admitted);
        }
        let [other, unsent] = beside[..] else {
            panic!("handed {handed}: {beside:?}");
        };
        assert_eq!(
            (other.release().is_none(), unsent.release()),
            (handed, Some(1))
        );
        if !handed {
            gate.sent(other.id);
        }
        let read = unattended(&mut gate, &mut world, vec![back()]);
        assert_eq!(read.decisions, [Decision::Refused(Reason::Busy)]);
        assert_eq!(standing(&gate), [other.id, unsent.id], "handed {handed}");
        if handed {
            continue;
        }
        world.inputs.operator = true;
        world.later(20);
        world.complete(&other);
        unattended(&mut gate, &mut world, Vec::new());
        assert_eq!(standing(&gate), [unsent.id]);
        let read = unattended(&mut gate, &mut world, vec![back()]);
        assert_eq!(read.decisions, [Decision::Accepted]);
        assert_eq!(standing(&gate), []);
    }
}

#[test]
fn a_restart_that_a_rollback_ended_leaves_the_log_and_no_later_gate_delivers_it() {
    let (mut world, mut gate, action) = admitted();
    let log = gate.logged();
    unattended(&mut gate, &mut world, vec![back()]);
    assert!(gate.logged().iter().all(|row| row.id != action.id));
    let mut heir = Gate::new(bounds());
    let record = gate.handover();
    let logs = log.iter().copied().chain(gate.logged());
    heir.rebuild(logs.clone(), [], record, world.now_us)
        .unwrap();
    gate.rebuild(logs, [], None, world.now_us).unwrap();
    for (name, mut gate) in [("the same gate", gate), ("its heir", heir)] {
        let mut world = world.clone();
        let ended: Vec<ExitOperation> = standing(&gate);
        assert!(!ended.contains(&action.id), "{name}");
        for id in ended {
            let abandon = Command::Abandon { id };
            unattended(&mut gate, &mut world, vec![abandon]);
        }
        let again = unattended(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(again.decisions, [Decision::Accepted], "{name}");
        for _ in 0..4 {
            world.later(1_000);
            let read = unattended(&mut gate, &mut world, Vec::new());
            assert!(
                read.admitted.iter().all(|row| row.id != action.id),
                "{name}"
            );
            assert!(!standing(&gate).contains(&action.id), "{name}");
            let delivery = gate.deliverable(action.id, &world.observation());
            assert_eq!(delivery, Err(Reason::Unknown), "{name}");
        }
    }
}
