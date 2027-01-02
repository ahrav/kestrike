use super::rules::handoff;
use super::*;
use crate::failover::records::Reach;
use crate::storage::store_tests::ending_at;

const NARROW_END: u64 = 0xFFFF_FFFF;
const THIRD: [u8; 32] = [0x2F; 32];

fn with_shard(reads: (u32, u32), writes: (u32, u32)) -> FormatSet {
    let current = FormatSet::current();
    let mut rows = Family::ALL.map(|family| current.versions(family));
    rows[Family::ShardRecord.position()] = Versions { reads, writes };
    FormatSet::new(rows).unwrap()
}

fn end_at(world: &mut World, at: u32, end: u64) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    *record = ending_at(*record, end);
}

fn narrow() -> FormatSet {
    with_shard((2, 7), (2, 4))
}

fn rollback_to_a_narrow_writer(id: u64) -> Release {
    let writer = with_shard((2, 7), (2, 7));
    Release {
        formats: vec![(OLD, writer), (NEW, narrow())],
        ..release(id, NEW)
    }
}

fn held(outcome: &TickOutcome) -> (State, Option<Reason>, usize) {
    (outcome.state, outcome.reason, outcome.admitted.len())
}

#[test]
fn a_restart_toward_a_target_that_writes_shard_formats_2_to_4_is_refused_over_an_owned_format_6_record()
 {
    let refused = (State::Held, Some(Reason::Incompatible), 0);
    for at in [1, 5] {
        let mut world = solo();
        let mut gate = gate();
        end_at(&mut world, at, NARROW_END + 1);
        let first = tick(
            &mut gate,
            &mut world,
            vec![start(A, rollback_to_a_narrow_writer(1))],
        );
        assert_eq!(first.decisions, [Decision::Accepted], "shard {at}");
        assert_eq!(held(&first), refused, "shard {at}: the admission");

        end_at(&mut world, at, NARROW_END);
        world.later(1);
        let admitted = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&admitted), [(1, 1)], "shard {at}");
        let action = admitted.admitted[0];
        assert_eq!(gate.unwritten(&action, &world.observation()), None);
        assert_eq!(gate.deliverable(action.id, &world.observation()), Ok(()));

        end_at(&mut world, at, NARROW_END + 1);
        assert_eq!(
            gate.unwritten(&action, &world.observation()),
            Some(shard(at)),
            "shard {at}: the refusal names the shard"
        );
        assert_eq!(
            gate.deliverable(action.id, &world.observation()),
            Err(Reason::Incompatible),
            "shard {at}: the delivery"
        );

        end_at(&mut world, at, NARROW_END);
        world.later(1);
        world.entry(1).exit = exit(action.id, resumed());
        tick(&mut gate, &mut world, Vec::new());
        world.later(100);
        end_at(&mut world, at, NARROW_END + 1);
        let retried = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(held(&retried), refused, "shard {at}: the retry");
        let ids: Vec<_> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(ids, [action.id], "shard {at}");
        end_at(&mut world, at, NARROW_END);
        world.later(1);
        let retried = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(retried.admitted.len(), 1, "shard {at}");
        assert_eq!(retried.admitted[0].retry, 1, "shard {at}");
    }
}

#[test]
fn the_admission_refuses_each_stored_format_from_5_to_7_ahead_of_the_standby_checks() {
    type Shape = fn(&mut ShardRecord);
    let shapes: [(u16, Shape, Reason); 3] = [
        (5, |record| record.standby = None, Reason::NoStandby),
        (6, |_| {}, Reason::Incompatible),
        (
            7,
            |record| {
                record.standby = None;
                record.reach = Reach::Instance;
            },
            Reason::NoStandby,
        ),
    ];
    for (format, shape, narrow) in shapes {
        let mut world = solo();
        shape(world.records.get_mut(&shard(1)).unwrap());
        end_at(&mut world, 1, NARROW_END + 1);
        assert_eq!(world.records[&shard(1)].version(), format);
        let mut gate = gate();
        let wide = tick(
            &mut gate,
            &mut world,
            vec![start(A, rollback_to_a_narrow_writer(1))],
        );
        assert_eq!(
            held(&wide),
            (State::Held, Some(Reason::Incompatible), 0),
            "format {format}"
        );
        end_at(&mut world, 1, NARROW_END);
        world.later(1);
        let narrowed = tick(&mut gate, &mut world, Vec::new());
        match narrow {
            Reason::Incompatible => assert_eq!(admitted_pairs(&narrowed), [(1, 1)]),
            reason => assert_eq!(
                held(&narrowed),
                (State::Held, Some(reason), 0),
                "format {}",
                format - 3
            ),
        }
    }
}

/// A build that reads format 8 writes the account of a dropped load back as it read it, whatever its declared writes
/// end at. So over a stored record with an account the gate admits a restart where the listed reads of the target and of
/// the named standby's build hold format 8, as this build's do. It refuses one toward a build whose reads end at 7 and one
/// beside a standby on such a build. For a restart toward a digest that the bound release does not list `unwritten` names
/// the shard; a command with such a target ends one check earlier.
#[test]
fn a_restart_over_a_stored_account_is_admitted_only_toward_and_beside_builds_that_list_reads_of_format_8()
 {
    use crate::failover::records::Ancestry;
    use crate::failover::report::FellBack;
    use crate::storage::{LoadCause, LoadRefusal};
    let account = FellBack {
        refusal: LoadRefusal::StaleWrite,
        cause: LoadCause::Saved,
    };
    let (keeps, past) = (with_shard((2, 8), (2, 7)), with_shard((2, 7), (2, 7)));
    assert_eq!(keeps, FormatSet::current(), "premise: this build's own set");
    for (row, target, beside, admits) in [
        ("both read format 8", keeps, keeps, true),
        ("the target's reads end at 7", past, keeps, false),
        ("the standby's reads end at 7", keeps, past, false),
    ] {
        for at in [1, 5] {
            let mut world = solo();
            let record = world.records.get_mut(&shard(at)).unwrap();
            (record.checkpoint, record.cut) = (None, 0);
            record.ancestry = Ancestry::accounting(account).unwrap();
            assert_eq!(record.version(), 8, "premise");
            let standby = record.standby.expect("premise: a named standby");
            world.hosts.get_mut(&standby).unwrap().digest = Some(THIRD);
            let forward = Release {
                formats: vec![(OLD, keeps), (NEW, target), (THIRD, beside)],
                ..release(1, NEW)
            };
            let mut gate = gate();
            let first = tick(&mut gate, &mut world, vec![start(A, forward)]);
            assert_eq!(first.decisions, [Decision::Accepted], "{row}, shard {at}");
            if !admits {
                let refused = (State::Held, Some(Reason::Incompatible), 0);
                assert_eq!(held(&first), refused, "{row}, shard {at}");
                continue;
            }
            assert_eq!(admitted_pairs(&first), [(1, 1)], "{row}, shard {at}");
            let action = first.admitted[0];
            let seen = world.observation();
            assert_eq!(gate.unwritten(&action, &seen), None, "shard {at}");
            let unlisted = Action {
                kind: ActionKind::Restart {
                    release: 1,
                    digest: [0x3F; 32],
                },
                ..action
            };
            assert_eq!(
                gate.unwritten(&unlisted, &seen),
                Some(shard(at)),
                "shard {at}: a digest that the bound release does not list"
            );
        }
    }
}

/// A restart that the gate admitted over a stored account completes on a cold open over that account where its owner
/// ended without the planned withdrawal, which follows a named checkpoint. The cold owner's entry then reports the
/// account's refusal and cause, and the grade reads the refusal as load damage with the action's checkpoint reading
/// unset: the gate halts with the restart unreleased, also where the drop is older than the action, since it keeps
/// nothing that tells the two drops apart. The same cold entry with no refusal halts nothing, so the refusal decides
/// and the cold open does not. A grade that skipped a refusal beside a cold open under an unset reading would pass the
/// first row as the second.
#[test]
fn a_restart_that_completes_cold_over_a_stored_account_halts_the_load_by_the_account_s_refusal() {
    use crate::failover::records::Ancestry;
    use crate::failover::report::FellBack;
    use crate::storage::{LoadCause, LoadRefusal};
    let account = FellBack {
        refusal: LoadRefusal::StaleWrite,
        cause: LoadCause::Saved,
    };
    let accounted = |world: &mut World| {
        let record = world.records.get_mut(&shard(1)).unwrap();
        (record.checkpoint, record.cut) = (None, 0);
        record.ancestry = Ancestry::accounting(account).unwrap();
        assert_eq!(record.version(), 8, "premise");
    };
    for reported in [Some(account), None] {
        let mut world = solo();
        accounted(&mut world);
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)], "{reported:?}");
        let action = first.admitted[0];
        assert!(!action.saved, "premise: the admitted record names none");
        world.later(20);
        // The restart's bump carries the account, and `complete` names a checkpoint of the new tenure.
        world.complete(&action);
        accounted(&mut world);
        let entry = world.entry(1);
        (entry.metadata, entry.retention) = (Some(Metadata::Open), None);
        entry.load_refusal = reported.map(|dropped| dropped.refusal);
        entry.load_cause = reported.map(|dropped| dropped.cause);
        let (graded, halted) = match reported {
            Some(_) => (Grade::Unhealthy(Reason::LoadDamage), true),
            None => (Grade::Healthy { full: false }, false),
        };
        assert_eq!(
            grade(&action, &world.observation(), &bounds()),
            graded,
            "{reported:?}"
        );
        let ticked = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            (ticked.state, ticked.reason) == (State::Halted, Some(Reason::LoadDamage)),
            halted,
            "{reported:?}: {:?} with {:?}",
            ticked.state,
            ticked.reason
        );
        let unreleased = gate.unreleased().any(|held| held.id == action.id);
        assert_eq!(unreleased, halted, "{reported:?}");
    }
}

#[test]
fn negative_control_a_gate_without_its_standby_checks_admits_the_handoff_of_a_format_6_shard() {
    let mut world = solo();
    let mut idle = gate();
    end_at(&mut world, 1, NARROW_END + 1);
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
    let command = handoff(&world, 1, 7);
    let admitted = with_plant(Plant::StandbyUnchecked, || {
        tick(&mut idle, &mut world, vec![command])
    });
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "the handoff is admitted toward a standby whose build has no listed row: {:?}",
        admitted.decisions
    );
    assert!(changed(), "the plant replaced the gate's own refusal");
}

#[test]
fn a_standby_is_ready_for_a_shard_only_where_its_build_writes_the_record_s_stored_format() {
    let mut world = solo();
    let mut idle = gate();
    end_at(&mut world, 1, NARROW_END + 1);
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
    let command = handoff(&world, 1, 7);
    let refused = tick(&mut idle, &mut world, vec![command.clone()]);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Incompatible)],
        "a handoff with no release: the standby's build has no listed row and is another build than the owner's"
    );
    end_at(&mut world, 1, NARROW_END);
    let narrowed = tick(&mut idle, &mut world, vec![command.clone()]);
    assert_eq!(
        narrowed.decisions,
        [Decision::Refused(Reason::Digest)],
        "the narrow record passes the stored-format check, and the two ends on two builds refuse behind it"
    );
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(OLD);
    let admitted = tick(&mut idle, &mut world, vec![command]);
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{:?}",
        admitted.decisions
    );

    let writer = with_shard((2, 7), (2, 7));
    let forward = Release {
        formats: vec![(OLD, writer), (NEW, writer), (THIRD, narrow())],
        ..release(1, NEW)
    };
    let mut world = solo();
    let mut gate = gate();
    end_at(&mut world, 1, NARROW_END + 1);
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
    let waits = tick(&mut gate, &mut world, vec![start(A, forward)]);
    assert_eq!(waits.decisions, [Decision::Accepted]);
    assert_eq!(
        held(&waits),
        (State::Held, Some(Reason::Incompatible), 0),
        "the standby's build writes formats 2 to 4"
    );
    world.hosts.get_mut(&host(3)).unwrap().digest = Some(OLD);
    world.later(1);
    let admitted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        admitted_pairs(&admitted),
        [(1, 1)],
        "the standby's build writes formats 2 to 7"
    );
}

#[test]
fn a_restart_is_verified_only_beside_a_standby_whose_build_writes_the_record_s_stored_format() {
    let writer = with_shard((2, 7), (2, 7));
    for (standby_build, end, released) in [
        (THIRD, NARROW_END, true),
        (THIRD, NARROW_END + 1, false),
        (OLD, NARROW_END + 1, true),
    ] {
        let case = format!("standby build {:#x}, end {end:#x}", standby_build[0]);
        let forward = Release {
            formats: vec![(OLD, writer), (NEW, writer), (THIRD, narrow())],
            ..release(1, NEW)
        };
        let mut world = solo();
        let mut gate = gate();
        world.hosts.get_mut(&host(3)).unwrap().digest = Some(standby_build);
        let first = tick(&mut gate, &mut world, vec![start(A, forward)]);
        assert_eq!(admitted_pairs(&first), [(1, 1)], "{case}");
        let action = first.admitted[0];
        world.later(20);
        world.complete(&action);
        end_at(&mut world, 1, end);
        tick(&mut gate, &mut world, Vec::new());
        let unreleased = gate.unreleased().any(|held| held.id == action.id);
        assert_eq!(!unreleased, released, "{case}");
    }
}

#[test]
fn a_restart_toward_a_target_that_writes_shard_formats_2_to_4_is_refused_over_a_format_6_record_its_host_stands_by_for()
 {
    let refused = (State::Held, Some(Reason::Incompatible), 0);
    let mut world = solo();
    let mut gate = gate();
    let guarded = world.records[&shard(3)];
    assert_eq!(guarded.standby, Some(host(1)));
    assert_ne!(guarded.owner, host(1));
    end_at(&mut world, 3, NARROW_END + 1);
    let first = tick(
        &mut gate,
        &mut world,
        vec![start(A, rollback_to_a_narrow_writer(1))],
    );
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(held(&first), refused, "the admission");

    end_at(&mut world, 3, NARROW_END);
    world.later(1);
    let admitted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&admitted), [(1, 1)]);
    let action = admitted.admitted[0];
    assert_eq!(gate.unwritten(&action, &world.observation()), None);

    end_at(&mut world, 3, NARROW_END + 1);
    assert_eq!(
        gate.unwritten(&action, &world.observation()),
        Some(shard(3)),
        "the refusal names the shard the host stands by for"
    );
    assert_eq!(
        gate.deliverable(action.id, &world.observation()),
        Err(Reason::Incompatible),
        "the delivery"
    );
    world.hosts.get_mut(&host(1)).unwrap().digest = Some(NEW);
    assert_eq!(
        gate.unwritten(&action, &world.observation()),
        None,
        "a standby whose own build writes formats 2 to 4 gives the shard nothing a restart takes"
    );
}

#[test]
fn the_gate_holds_the_stored_format_to_both_ends_of_a_standby_build_s_write_range() {
    let writer = with_shard((2, 7), (2, 7));
    for (writes, ready) in [((2, 5), false), ((6, 6), true), ((7, 7), false)] {
        let forward = Release {
            formats: vec![
                (OLD, writer),
                (NEW, writer),
                (THIRD, with_shard((2, 7), writes)),
            ],
            ..release(1, NEW)
        };
        let mut world = solo();
        let mut gate = gate();
        end_at(&mut world, 1, NARROW_END + 1);
        assert_eq!(world.records[&shard(1)].version(), 6);
        world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
        let first = tick(&mut gate, &mut world, vec![start(A, forward)]);
        assert_eq!(first.decisions, [Decision::Accepted], "{writes:?}");
        match ready {
            true => assert_eq!(admitted_pairs(&first), [(1, 1)], "{writes:?}"),
            false => assert_eq!(
                held(&first),
                (State::Held, Some(Reason::Incompatible), 0),
                "{writes:?}"
            ),
        }
    }
}

#[test]
fn a_move_of_a_host_that_stands_by_for_a_format_6_shard_is_refused_under_a_release_whose_target_writes_2_to_4()
 {
    use super::host_move::ownerless;
    let moved = Command::HostMove {
        host: host(4),
        id: MoveId::new([0x4D; 16]),
    };
    let mut world = ownerless();
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, B);
    let guarded = world.records[&shard(5)];
    assert_eq!(guarded.standby, Some(host(4)));
    end_at(&mut world, 5, NARROW_END + 1);
    let mut gate = gate();
    let first = tick(
        &mut gate,
        &mut world,
        vec![start(A, rollback_to_a_narrow_writer(1))],
    );
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(first.admitted.len(), 0, "the owner's restart is held");
    world.later(1);
    let refused = tick(&mut gate, &mut world, vec![moved.clone()]);
    assert_eq!(
        refused.decisions,
        [Decision::Refused(Reason::Incompatible)],
        "the host's build writes formats 2 to 7 and the release's target 2 to 4"
    );
    world.hosts.get_mut(&host(4)).unwrap().digest = Some(NEW);
    world.later(1);
    let accepted = tick(&mut gate, &mut world, vec![moved]);
    assert_eq!(
        accepted.decisions,
        [Decision::Accepted],
        "a host whose own build writes formats 2 to 4"
    );
}

#[test]
fn a_transfer_is_verified_only_beside_a_standby_whose_build_writes_the_record_s_stored_format() {
    for (end, released) in [(NARROW_END + 1, false), (NARROW_END, true)] {
        let mut world = World::new();
        let mut gate = gate();
        let command = handoff(&world, 1, 7);
        let action = tick(&mut gate, &mut world, vec![command]).admitted[0];
        world.later(20);
        world.complete(&action);
        world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
        world.hosts.get_mut(&host(2)).unwrap().digest = Some(NEW);
        end_at(&mut world, 1, end);
        for _ in 0..2 {
            tick(&mut gate, &mut world, Vec::new());
            world.later(1);
        }
        let unreleased = gate.unreleased().any(|held| held.id == action.id);
        assert_eq!(!unreleased, released, "end {end:#x}");
    }
}
