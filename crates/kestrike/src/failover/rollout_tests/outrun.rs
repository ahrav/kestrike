use super::gate::{admitted_pairs, solo};
use super::*;
use crate::failover::report::Ended;

fn unattended(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    world.later(20);
    gate.tick(&world.observation(), commands)
}

fn admitted() -> (World, Gate, Action) {
    let (mut world, mut gate) = (solo(), gate());
    let first = unattended(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    (world, gate, first.admitted[0])
}

fn moves_on(world: &mut World, by: u32, ended: Option<Ended>) {
    let record = world.records.get_mut(&shard(1)).unwrap();
    record.attempts += by;
    let entry = VolumeEntry {
        ended,
        ..serving_entry(record)
    };
    world.entries.insert(shard(1), entry);
}

#[test]
fn a_restart_whose_tenure_ended_by_itself_ends_and_the_release_takes_the_next_tenure() {
    let fault = Some(Ended::Fault);
    let rerun = Some(Ended::Rerun);
    type Change = fn(&mut World);
    type Row = (&'static str, bool, u32, Option<Ended>, Change, bool);
    let stands: Change = |_| ();
    let histories: [Row; 9] = [
        ("unsent, an end", false, 1, fault, stands, true),
        ("unsent, a roll", false, 1, rerun, stands, true),
        ("unsent, two ends", false, 2, fault, stands, true),
        ("sent, an end", true, 1, fault, stands, true),
        ("sent, a restart", true, 1, rerun, stands, false),
        ("sent, an end behind another", true, 2, fault, stands, false),
        ("no move", false, 0, fault, stands, false),
        (
            "unsent, no fresh report",
            false,
            1,
            fault,
            |world| world.hosts.get_mut(&host(1)).unwrap().fresh = false,
            false,
        ),
        (
            "unsent, the target's build with no standby",
            false,
            1,
            fault,
            |world| {
                world.hosts.get_mut(&host(1)).unwrap().digest = Some(NEW);
                world.unenrolled.push(shard(1));
            },
            false,
        ),
    ];
    for (name, sent, by, ended, change, ends) in histories {
        let (mut world, mut gate, action) = admitted();
        if sent {
            gate.sent(action.id);
        }
        moves_on(&mut world, by, ended);
        change(&mut world);
        let read = unattended(&mut gate, &mut world, Vec::new());
        let standing = gate.unreleased().any(|row| row.id == action.id);
        assert_eq!(standing, !ends, "{name}");
        assert_eq!(gate.halt(), None, "{name}");
        assert_eq!(gate.abandoned().count(), 0, "{name}");
        assert_eq!(
            admitted_pairs(&read),
            [(1, 1)][..usize::from(ends)],
            "{name}"
        );
        if !ends {
            continue;
        }
        let next = read.admitted[0];
        assert_eq!(next.shard.2, action.shard.2 + by, "{name}");
        assert_ne!(next.id, action.id, "{name}");
        let view = world.observation();
        assert_eq!(gate.deliverable(action.id, &view), Err(Reason::Unknown));
        assert_eq!(gate.deliverable(next.id, &view), Ok(()), "{name}");
        gate.sent(next.id);
        world.complete(&next);
        let onward = unattended(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&onward), [(1, 5)], "{name}");
    }
}

#[test]
fn a_restart_that_ended_so_is_delivered_by_no_later_gate() {
    let (mut world, mut gate, action) = admitted();
    let log = gate.logged();
    moves_on(&mut world, 1, Some(Ended::Fault));
    let next = unattended(&mut gate, &mut world, Vec::new()).admitted[0];
    assert!(gate.logged().iter().all(|row| row.id != action.id));
    let mut heir = Gate::new(bounds());
    heir.rebuild(gate.logged(), [], gate.handover(), world.now_us)
        .unwrap();
    let mut alone = Gate::new(bounds());
    let both = log.into_iter().chain([next]);
    let refused = alone.rebuild(both, [], None, world.now_us);
    assert_eq!(refused, Err(RebuildError::Predecessor(shard(1))));
    for mut gate in [gate, heir] {
        let renewed = renewal(A, release(1, NEW), 1);
        unattended(&mut gate, &mut world, vec![renewed]);
        let view = world.observation();
        assert_eq!(gate.deliverable(action.id, &view), Err(Reason::Unknown));
        assert_eq!(gate.deliverable(next.id, &view), Ok(()));
    }
}
