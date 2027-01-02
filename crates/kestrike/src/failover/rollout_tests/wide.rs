use super::rules::handoff;
use super::*;
use crate::failover::records::{Reach, Record as _};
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
    for (digest, fresh, build) in [
        (None, true, "a fresh report that names no build"),
        (Some(NEW), false, "a build that an old report names"),
    ] {
        let hosted = world.hosts.get_mut(&host(4)).unwrap();
        (hosted.digest, hosted.fresh) = (digest, fresh);
        world.later(1);
        let unnamed = tick(&mut gate, &mut world, vec![moved.clone()]);
        let stale = [Decision::Refused(Reason::Stale)];
        assert_eq!(unnamed.decisions, stale, "{build}");
    }
    world.hosts.get_mut(&host(4)).unwrap().fresh = true;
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

/// `record` with a mark on its last suffix, by its stored bytes: the chain's count stands at byte 130 with the marks
/// in its high four bits, and a marked record's version lies 6 above the narrow one of its length.
fn marked(record: ShardRecord) -> ShardRecord {
    let record = ending_at(record, 160);
    let last = record.ancestry.as_slice().len() - 1;
    let mut bytes = record.encode();
    bytes[4..6].copy_from_slice(&(record.version() + 6).to_be_bytes());
    bytes[130] |= 1 << (4 + last);
    let record = ShardRecord::decode(&bytes).expect("the marked bytes decode");
    assert!(record.ancestry.packs(last));
    record
}

fn mark(world: &mut World, at: u32) {
    let record = world.records.get_mut(&shard(at)).unwrap();
    *record = marked(*record);
}

/// A build by its shard rows and by what it writes of runs, beside reads of every version of both rows of a suffix.
fn mark_build(shard: [(u32, u32); 2], runs: bool) -> FormatSet {
    let set = with_shard(shard[0], shard[1]);
    let (run, bound) = if runs { (8, 3) } else { (3, 2) };
    let row = |reads, writes| Versions { reads, writes };
    let set = with_row(set, Family::SuffixRun, row((0, 8), (2, run)));
    with_row(set, Family::SuffixBound, row((1, 3), (bound, bound)))
}

/// The writer of marks, the build before it that keeps them and declares no write of them, one whose reads of the
/// shard record end below them, and one that reads them and writes no wide end.
fn mark_builds() -> [FormatSet; 4] {
    [
        mark_build([(2, 10), (2, 10)], true),
        mark_build([(2, 10), (2, 7)], false),
        mark_build([(2, 7), (2, 7)], false),
        mark_build([(2, 10), (2, 4)], false),
    ]
}

/// Two builds with the shard rows of the one that keeps marks: the first reads no run, and the second reads runs and
/// charges a start less than a suffix of them can hold.
fn half_readers() -> [(&'static str, FormatSet); 2] {
    let [_, keeper, ..] = mark_builds();
    let row = |reads, writes| Versions { reads, writes };
    [
        (
            "no run",
            with_row(keeper, Family::SuffixRun, row((0, 7), (2, 3))),
        ),
        (
            "no bound",
            with_row(keeper, Family::SuffixBound, row((1, 2), (2, 2))),
        ),
    ]
}

fn back_to(present: FormatSet, target: FormatSet) -> Release {
    Release {
        formats: vec![(OLD, present), (NEW, target)],
        ..release(1, NEW)
    }
}

#[test]
fn a_return_to_the_build_that_keeps_a_mark_restarts_the_owner_and_the_standby_of_a_marked_record() {
    let [writer, keeper, ..] = mark_builds();
    for at in [1, 3] {
        let mut world = solo();
        let mut gate = gate();
        mark(&mut world, at);
        let back = back_to(writer, keeper);
        let first = tick(&mut gate, &mut world, vec![start(A, back)]);
        assert_eq!(first.decisions, [Decision::Accepted], "shard {at}");
        assert_eq!(
            admitted_pairs(&first),
            [(1, 1)],
            "shard {at}: {:?}",
            held(&first)
        );
        let action = first.admitted[0];
        assert_eq!(gate.unwritten(&action, &world.observation()), None);
        assert_eq!(gate.deliverable(action.id, &world.observation()), Ok(()));
    }
}

/// A record without a standby is refused behind the stored-version check, for its standby.
#[test]
fn a_return_over_each_marked_version_passes_the_stored_version_check_of_a_build_that_keeps_marks_alone()
 {
    type Shape = fn(&mut ShardRecord);
    let shapes: [(u16, Shape, Option<Reason>); 3] = [
        (8, |record| record.standby = None, Some(Reason::NoStandby)),
        (9, |_| {}, None),
        (
            10,
            |record| {
                record.standby = None;
                record.reach = Reach::Instance;
            },
            Some(Reason::NoStandby),
        ),
    ];
    let [writer, keeper, blind, short] = mark_builds();
    for (format, shape, behind) in shapes {
        for (present, target, kept) in [
            (writer, keeper, true),
            (keeper, blind, false),
            (writer, short, false),
        ] {
            let case = format!(
                "format {format}, {:?}",
                target.versions(Family::ShardRecord)
            );
            let mut world = solo();
            mark(&mut world, 1);
            shape(world.records.get_mut(&shard(1)).unwrap());
            assert_eq!(world.records[&shard(1)].version(), format);
            let mut gate = gate();
            let back = back_to(present, target);
            let first = tick(&mut gate, &mut world, vec![start(A, back)]);
            assert_eq!(first.decisions, [Decision::Accepted], "{case}");
            match (kept, behind) {
                (true, None) => assert_eq!(admitted_pairs(&first), [(1, 1)], "{case}"),
                (_, reason) => {
                    let reason = reason.filter(|_| kept).unwrap_or(Reason::Incompatible);
                    assert_eq!(held(&first), (State::Held, Some(reason), 0), "{case}");
                }
            }
        }
    }
}

#[test]
fn a_wave_to_the_writer_of_marks_is_verified_beside_a_standby_that_keeps_them_and_beside_no_build_that_reads_none()
 {
    let [writer, keeper, blind, short] = mark_builds();
    let [(_, no_run), (_, no_bound)] = half_readers();
    for (standby_build, released) in [
        (writer, true),
        (keeper, true),
        (blind, false),
        (short, false),
        (no_run, false),
        (no_bound, false),
    ] {
        let rows = [Family::ShardRecord, Family::SuffixRun, Family::SuffixBound];
        let case = format!("{:?}", rows.map(|family| standby_build.versions(family)));
        let forward = Release {
            formats: vec![(OLD, keeper), (NEW, writer), (THIRD, standby_build)],
            ..release(1, NEW)
        };
        let mut world = solo();
        let mut gate = gate();
        world.hosts.get_mut(&host(3)).unwrap().digest = Some(OLD);
        let first = tick(&mut gate, &mut world, vec![start(A, forward)]);
        assert_eq!(admitted_pairs(&first), [(1, 1)], "{case}");
        let action = first.admitted[0];
        world.later(20);
        world.complete(&action);
        world.hosts.get_mut(&host(3)).unwrap().digest = Some(THIRD);
        mark(&mut world, 1);
        tick(&mut gate, &mut world, Vec::new());
        let unreleased = gate.unreleased().any(|held| held.id == action.id);
        assert_eq!(!unreleased, released, "{case}");
    }
}

#[test]
fn a_return_to_a_build_that_reads_no_mark_restarts_no_owner_of_a_marked_record() {
    let [_, keeper, blind, _] = mark_builds();
    let mut world = solo();
    let mut gate = gate();
    mark(&mut world, 1);
    let back = back_to(keeper, blind);
    let first = tick(&mut gate, &mut world, vec![start(A, back)]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(held(&first), (State::Held, Some(Reason::Incompatible), 0));
    end_at(&mut world, 1, 160);
    world.later(1);
    let cleared = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        admitted_pairs(&cleared),
        [(1, 1)],
        "behind the checkpoint that passes the mark"
    );
}

/// Behind a return from the writer of marks to the build that keeps them no host runs the writer, so no pair of sets
/// names what a marked record's blocks hold. A build that does not take them gets no owner, no standby and no marked
/// record of a wave beside it.
#[test]
fn a_build_that_reads_a_marked_record_and_not_its_runs_or_their_bound_takes_none() {
    let [writer, keeper, ..] = mark_builds();
    for (what, half) in half_readers() {
        for (format, single) in [(8, None), (9, Some(false)), (10, Some(true))] {
            let mut world = solo();
            mark(&mut world, 1);
            let record = world.records.get_mut(&shard(1)).unwrap();
            if single != Some(false) {
                record.standby = None;
            }
            if single == Some(true) {
                record.reach = Reach::Instance;
            }
            assert_eq!(record.version(), format, "{what}");
            let mut gate = gate();
            let onward = vec![start(A, back_to(keeper, half))];
            let first = tick(&mut gate, &mut world, onward);
            assert_eq!(first.decisions, [Decision::Accepted], "{what}, {format}");
            let refused = (State::Held, Some(Reason::Incompatible), 0);
            assert_eq!(held(&first), refused, "{what}, {format}: the owner");
        }

        let mut world = solo();
        mark(&mut world, 3);
        let mut gate = gate();
        let onward = vec![start(A, back_to(keeper, half))];
        let first = tick(&mut gate, &mut world, onward);
        let refused = (State::Held, Some(Reason::Incompatible), 0);
        assert_eq!(held(&first), refused, "{what}: the host that stands by");

        let mut world = solo();
        let mut gate = super::gate();
        let back = vec![start(A, back_to(writer, half))];
        let first = tick(&mut gate, &mut world, back);
        let refused = [Decision::Refused(Reason::Incompatible)];
        assert_eq!(first.decisions, refused, "{what}: from the writer itself");
    }
}
