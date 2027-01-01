use super::gate::{admitted_pairs, solo};
use super::*;
use crate::failover::report::Ended;
use crate::failover::zone_loop::directory::MAX_HOSTS;
use crate::storage::LoadRefusal;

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
fn an_unsent_restart_whose_owner_moved_on_keeps_its_place_until_that_owner_serves() {
    type Change = fn(&mut VolumeEntry);
    let unloaded: Change = |entry| {
        *entry = VolumeEntry {
            tenure: entry.tenure,
            role: entry.role,
            phase: Some(Phase::Recovering),
            ended: Some(Ended::Held),
            metadata: Some(Metadata::Unloadable),
            load_refusal: Some(LoadRefusal::Limits),
            served: Some(0),
            ..VolumeEntry::unobserved(entry.volume, entry.shard)
        };
    };
    let rows: [(&str, u32, Change, Option<Reason>); 5] = [
        ("a load refused", 1, unloaded, Some(Reason::LoadDamage)),
        (
            "a load that met damage",
            1,
            |entry| entry.retention = damaged(),
            Some(Reason::LoadDamage),
        ),
        (
            "a takeover and the way back",
            2,
            |entry| entry.recovery.kind = Some(RecoveryKind::Takeover),
            Some(Reason::Takeover),
        ),
        (
            "a load under way",
            1,
            |entry| (entry.serving, entry.phase) = (None, Some(Phase::Recovering)),
            None,
        ),
        ("service withheld", 1, |entry| entry.withheld = true, None),
    ];
    for (name, by, change, halt) in rows {
        let (mut world, mut gate) = (World::new(), gate());
        let first = unattended(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let action = first.admitted[0];
        moves_on(&mut world, by, Some(Ended::Rerun));
        change(world.entry(1));
        for reading in 0..2 {
            let read = unattended(&mut gate, &mut world, Vec::new());
            assert_eq!(admitted_pairs(&read), [], "{name}: reading {reading}");
            assert_eq!(gate.halt(), halt, "{name}: reading {reading}");
            assert!(gate.unreleased().any(|row| row.id == action.id), "{name}");
        }
        moves_on(&mut world, 0, Some(Ended::Rerun));
        let commands = halt.map(|_| resumption()).into_iter().collect();
        let read = unattended(&mut gate, &mut world, commands);
        assert_eq!(admitted_pairs(&read), [(1, 1)], "{name}");
        assert_eq!(read.admitted[0].shard.2, action.shard.2 + by, "{name}");
        assert!(gate.unreleased().all(|row| row.id != action.id), "{name}");
    }
}

#[test]
fn a_sent_restart_whose_next_tenure_read_a_fault_ends_once_its_owner_serves_at_any_later_one() {
    let fault = Some(Ended::Fault);
    let rerun = Some(Ended::Rerun);
    for (first, handed, ends) in [
        (fault, false, true),
        (fault, true, true),
        (rerun, false, false),
        (None, false, false),
    ] {
        let name = format!("{first:?}, handed {handed}");
        let (mut world, mut gate, action) = admitted();
        gate.sent(action.id);
        moves_on(&mut world, 1, first);
        let entry = world.entry(1);
        (entry.serving, entry.phase) = (None, Some(Phase::Recovering));
        let loading = unattended(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&loading), [], "{name}");
        let mut commands = Vec::new();
        if handed {
            let mut heir = Gate::new(bounds());
            heir.rebuild(gate.logged(), [], gate.handover(), world.now_us)
                .unwrap();
            gate = heir;
            commands.push(renewal(A, release(1, NEW), 1));
        }
        moves_on(&mut world, 1, rerun);
        let read = unattended(&mut gate, &mut world, commands);
        let standing = gate.unreleased().any(|row| row.id == action.id);
        assert_eq!(standing, !ends, "{name}");
        assert_eq!(
            admitted_pairs(&read),
            [(1, 1)][..usize::from(ends)],
            "{name}"
        );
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

#[test]
fn a_release_restarts_a_shard_whose_owner_moved_on_more_often_than_a_gate_holds_rows() {
    let (mut world, mut gate, first) = admitted();
    for move_on in 1..=MAX_HOSTS as u32 + 1 {
        moves_on(&mut world, 1, Some(Ended::Rerun));
        let read = unattended(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&read), [(1, 1)], "move {move_on}");
        let attempts = read.admitted[0].shard.2;
        assert_eq!(attempts, first.shard.2 + move_on, "move {move_on}");
    }
}
