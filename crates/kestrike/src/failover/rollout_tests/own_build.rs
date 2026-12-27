use super::baseline::rollback_of;
use super::complete::{read, run};
use super::gate::{Make, with_row};
use super::handover::successor;
use super::rules::handoff;
use super::*;

const ADMITTED: &str =
    "an action was admitted toward a build whose reports the gate's own build cannot read";
const DELIVERED: &str =
    "a restored action was deliverable under a build that cannot read the installed target";

pub(crate) fn reads_above(set: FormatSet) -> FormatSet {
    let report = set.versions(Family::Report);
    let versions = Versions {
        reads: (report.reads.0, report.reads.1 + 1),
        writes: report.writes,
    };
    with_row(set, Family::Report, versions)
}

pub(crate) fn writes_above(set: FormatSet) -> FormatSet {
    let report = set.versions(Family::Report);
    let above = report.reads.1 + 1;
    let versions = Versions {
        reads: (report.reads.0, above),
        writes: (above, above),
    };
    with_row(set, Family::Report, versions)
}

fn unread(id: u64) -> Release {
    let current = FormatSet::current();
    let mut release = release(id, NEW);
    release.formats = vec![(OLD, reads_above(current)), (NEW, writes_above(current))];
    release
}

fn own_reads() -> Option<Detail> {
    let family = Family::Report;
    Some(Detail::OwnReads { family })
}

fn own_build_failures() -> Vec<&'static str> {
    let mut failures = Vec::new();
    let (mut gate, mut world) = (gate(), solo());
    let outcome = tick(&mut gate, &mut world, vec![start(A, unread(1))]);
    world.later(20);
    let next = tick(&mut gate, &mut world, Vec::new());
    if !outcome.admitted.is_empty() || !next.admitted.is_empty() {
        failures.push(ADMITTED);
    }
    let armed = planted(Plant::OwnBuildUnread);
    let (earlier, mut world, action) = installed_unread();
    let mut renewed = move || {
        let mut taken = successor(&earlier, &world);
        world.later(20);
        tick(&mut taken, &mut world, vec![renewal(A, unread(1), 1)]);
        taken.deliverable(action.id, &world.observation()).is_ok()
    };
    let delivered = match armed {
        true => with_plant(Plant::OwnBuildUnread, renewed),
        false => renewed(),
    };
    if delivered {
        failures.push(DELIVERED);
    }
    failures
}

fn installed_unread() -> (Gate, World, Action) {
    let (mut gate, mut world) = (gate(), solo());
    let command = vec![start(A, unread(1))];
    let first = with_plant(Plant::OwnBuildUnread, || {
        tick(&mut gate, &mut world, command)
    });
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    (gate, world, first.admitted[0])
}

#[test]
fn a_start_onto_a_target_whose_reports_this_build_cannot_read_is_refused_and_admits_nothing() {
    let current = FormatSet::current();
    let (present, target) = (reads_above(current), writes_above(current));
    assert_eq!(compatible(&present, &target, false), Ok(()));
    assert_eq!(
        compatible(&current, &target, false),
        Err(FormatRefusal::PresentReads(Family::Report))
    );
    let (mut gate, mut world) = (gate(), solo());
    let outcome = tick(&mut gate, &mut world, vec![start(A, unread(1))]);
    assert_eq!(outcome.decisions, [Decision::Refused(Reason::Incompatible)]);
    assert_eq!(outcome.details, [own_reads()]);
    assert_eq!(admitted_pairs(&outcome), []);
    assert!(gate.members().is_none(), "the gate installs no release");
    world.later(20);
    let next = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (next.state, next.reason, admitted_pairs(&next)),
        (State::Idle, Some(Reason::NoWave), vec![])
    );
    assert_eq!(own_build_failures(), Vec::<&str>::new());
}

#[test]
fn control_own_build_unread_fails_the_own_build_scenario() {
    let failures = with_plant(Plant::OwnBuildUnread, own_build_failures);
    assert_eq!(
        failures,
        [
            "an action was admitted toward a build whose reports the gate's own build cannot read",
            "a restored action was deliverable under a build that cannot read the installed target"
        ]
    );
}

fn decided(command: Make, formats: Vec<([u8; 32], FormatSet)>) -> TickOutcome {
    let (mut gate, mut world) = (gate(), solo());
    let mut release = release(1, NEW);
    release.formats = formats;
    tick(&mut gate, &mut world, vec![command(release)])
}

fn commands() -> [(Make, &'static str); 2] {
    [
        (|release| start(A, release), "start"),
        (rollback_of, "rollback"),
    ]
}

fn refusal(detail: Option<Detail>) -> Decision {
    match detail {
        None => Decision::Accepted,
        Some(_) => Decision::Refused(Reason::Incompatible),
    }
}

fn reads(family: Family) -> Option<Detail> {
    Some(Detail::OwnReads { family })
}

fn writes(family: Family) -> Option<Detail> {
    let digest = NEW;
    Some(Detail::OwnWrites { family, digest })
}

#[test]
fn each_command_reads_each_row_in_its_directions_to_the_ends_of_its_ranges() {
    let current = FormatSet::current();
    let (report, request) = (Family::Report, Family::Request);
    let (shard, volume) = (Family::ShardRecord, Family::VolumeRecord);
    let of = |family: Family| current.versions(family);
    let row = |family: Family, reads: (u32, u32), writes: (u32, u32)| {
        with_row(current, family, Versions { reads, writes })
    };
    let (low, high) = of(report).reads;
    let (sealed, _) = of(request).writes;
    let seals = |from: u32, to: u32| row(report, (from.min(low), to.max(high)), (from, to));
    let takes = |from: u32, to: u32| row(request, (from, to), (to, to));
    let mut rows = vec![
        ("reports at the low end", seals(low, low), None),
        ("reports at the high end", seals(high, high), None),
        ("reports over the whole range", seals(low, high), None),
        ("reports one below", seals(low - 1, low - 1), reads(report)),
        (
            "reports from one below",
            seals(low - 1, high),
            reads(report),
        ),
        (
            "reports one above",
            seals(high + 1, high + 1),
            reads(report),
        ),
        (
            "reports up to one above",
            seals(low, high + 1),
            reads(report),
        ),
        ("requests read alone", takes(sealed, sealed), None),
        ("requests from one below", takes(sealed - 1, sealed), None),
        ("requests up to one above", takes(sealed, sealed + 1), None),
        (
            "requests one below alone",
            takes(sealed - 1, sealed - 1),
            writes(request),
        ),
        (
            "requests one above alone",
            takes(sealed + 1, sealed + 1),
            writes(request),
        ),
    ];
    for family in [shard, volume] {
        let own = of(family);
        let (read, written) = (own.reads, own.writes);
        let stored = |reads: (u32, u32), writes: (u32, u32)| row(family, reads, writes);
        rows.extend([
            ("stored: this build's own row", stored(read, written), None),
            (
                "stored: writes to the high end",
                stored(read, (written.0, read.1)),
                None,
            ),
            (
                "stored: reads this build's writes alone",
                stored(written, written),
                None,
            ),
            (
                "stored: writes one above",
                stored((read.0, read.1 + 1), (written.0, read.1 + 1)),
                reads(family),
            ),
            (
                "stored: writes one below",
                stored((read.0 - 1, read.1), (read.0 - 1, written.1)),
                reads(family),
            ),
            (
                "stored: reads short of the highest write",
                stored((written.0, written.1 - 1), (written.0, written.1 - 1)),
                writes(family),
            ),
            (
                "stored: reads past the lowest write",
                stored((written.0 + 1, read.1), (written.0 + 1, written.1)),
                writes(family),
            ),
        ]);
    }
    for (name, target, detail) in rows {
        for (command, kind) in commands() {
            let outcome = decided(command, vec![(OLD, target), (NEW, target)]);
            assert_eq!(outcome.decisions, [refusal(detail)], "{kind}: {name}");
            assert_eq!(outcome.details, [detail], "{kind}: {name}");
            let admitted = match detail {
                None => vec![(1, 1)],
                Some(_) => vec![],
            };
            assert_eq!(admitted_pairs(&outcome), admitted, "{kind}: {name}");
        }
    }
}

#[test]
fn a_target_that_differs_in_a_stored_format_outside_the_table_is_admitted() {
    let current = FormatSet::current();
    let mut target = current;
    for family in [Family::Census, Family::Receipt, Family::CoveragePage] {
        let own = current.versions(family);
        let versions = Versions {
            reads: (own.reads.0, own.reads.1 + 1),
            writes: (own.writes.0, own.reads.1 + 1),
        };
        target = with_row(target, family, versions);
    }
    assert_eq!(
        compatible(&current, &target, false),
        Err(FormatRefusal::PresentReads(Family::CoveragePage))
    );
    for (command, kind) in commands() {
        let outcome = decided(command, vec![(OLD, target), (NEW, target)]);
        assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}");
        assert_eq!(outcome.details, [None], "{kind}");
        assert_eq!(admitted_pairs(&outcome), [(1, 1)], "{kind}");
    }
}

#[test]
fn a_release_lists_one_set_for_its_target_ahead_of_the_comparison_of_the_gate_s_build() {
    let current = FormatSet::current();
    let (present, above) = (reads_above(current), writes_above(current));
    let other = with_row(above, Family::Probe, Versions::both(1, 9));
    let digest = Some(Reason::Digest);
    let unread = Some(Reason::Incompatible);
    let unlisted = Some(Detail::Digest {
        host: None,
        digest: NEW,
    });
    let cases = [
        ("no set", vec![(OLD, current)], digest, unlisted),
        (
            "two sets that differ",
            vec![(OLD, current), (NEW, current), (NEW, present)],
            digest,
            unlisted,
        ),
        (
            "two unread sets that differ",
            vec![(OLD, present), (NEW, above), (NEW, other)],
            digest,
            unlisted,
        ),
        (
            "one set twice",
            vec![(OLD, current), (NEW, current), (NEW, current)],
            None,
            None,
        ),
        (
            "one unread set twice",
            vec![(OLD, present), (NEW, above), (NEW, above)],
            unread,
            own_reads(),
        ),
    ];
    for (name, formats, refused, detail) in cases {
        for (command, kind) in commands() {
            let outcome = decided(command, formats.clone());
            let decision = refused.map_or(Decision::Accepted, Decision::Refused);
            assert_eq!(outcome.decisions, [decision], "{kind}: {name}");
            assert_eq!(outcome.details, [detail], "{kind}: {name}");
            assert_eq!(
                outcome.admitted.is_empty(),
                refused.is_some(),
                "{kind}: {name}"
            );
        }
    }
}

#[test]
fn a_start_waits_for_each_fresh_build_to_read_the_requests_this_build_writes() {
    let current = FormatSet::current();
    let family = Family::Request;
    let sealed = current.versions(family).writes.1;
    let row = |low: u32| Versions {
        reads: (low, sealed + 2),
        writes: (sealed + 1, sealed + 1),
    };
    let present = with_row(current, family, row(sealed + 1));
    let target = with_row(current, family, row(sealed));
    assert_eq!(compatible(&present, &target, false), Ok(()));
    let digest = OLD;
    let unwritten = Some(Detail::OwnWrites { family, digest });
    for (fresh, detail) in [(true, unwritten), (false, None)] {
        for (command, kind) in commands() {
            let (mut gate, mut world) = (gate(), solo());
            for hosted in world.hosts.values_mut() {
                hosted.fresh = fresh;
            }
            let mut release = release(1, NEW);
            release.formats = vec![(OLD, present), (NEW, target)];
            let outcome = tick(&mut gate, &mut world, vec![command(release)]);
            assert_eq!(outcome.decisions, [refusal(detail)], "{kind}: {fresh}");
            assert_eq!(outcome.details, [detail], "{kind}: {fresh}");
            assert_eq!(admitted_pairs(&outcome), [], "{kind}: {fresh}");
        }
    }
    let probed = with_row(target, Family::Probe, Versions::both(1, 9));
    let refusal = FormatRefusal::PresentReads(Family::Probe);
    assert_eq!(compatible(&present, &probed, false), Err(refusal));
    let listed = Some(Detail::Incompatible {
        host: host(1),
        digest,
        refusal,
    });
    for (command, kind) in commands() {
        let outcome = decided(command, vec![(OLD, present), (NEW, probed)]);
        let refused = [Decision::Refused(Reason::Incompatible)];
        assert_eq!(outcome.decisions, refused, "{kind}");
        assert_eq!(outcome.details, [listed], "{kind}");
    }
}

fn request_rows() -> (FormatSet, FormatSet, FormatSet) {
    let current = FormatSet::current();
    let family = Family::Request;
    let sealed = current.versions(family).writes.1;
    let row = |low: u32| Versions {
        reads: (low, sealed + 2),
        writes: (sealed + 1, sealed + 1),
    };
    let set = |row| with_row(current, family, row);
    let (reader, unread) = (set(row(sealed)), set(row(sealed + 1)));
    assert!(reader.reads(&current, family) && !unread.reads(&current, family));
    (reader, unread, reader)
}

#[test]
fn an_admission_waits_for_its_host_s_fresh_build_to_read_the_requests_this_build_writes() {
    let (reader, unread, target) = request_rows();
    let refused = (vec![], Some(Reason::Incompatible));
    for (present, expected) in [(unread, refused), (reader, (vec![(1, 1)], None))] {
        assert_eq!(compatible(&present, &target, false), Ok(()));
        let (mut gate, mut world) = (gate(), solo());
        for hosted in world.hosts.values_mut() {
            hosted.fresh = false;
        }
        let mut release = release(1, NEW);
        release.formats = vec![(OLD, present), (NEW, target)];
        let installed = tick(&mut gate, &mut world, vec![start(A, release)]);
        assert_eq!(installed.decisions, [Decision::Accepted]);
        assert_eq!(read(&installed), (State::Held, Some(Reason::Stale)));
        world.later(20);
        for hosted in world.hosts.values_mut() {
            hosted.fresh = true;
        }
        let next = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((admitted_pairs(&next), next.reason), expected);
    }
}

#[test]
fn a_delivery_waits_for_its_host_s_fresh_build_to_read_the_requests_this_build_writes() {
    const THIRD: [u8; 32] = [0x2F; 32];
    let (reader, unread, target) = request_rows();
    assert_eq!(compatible(&unread, &target, false), Ok(()));
    for (later, expected) in [(reader, Ok(())), (unread, Err(Reason::Incompatible))] {
        let (mut gate, mut world) = (gate(), solo());
        let mut release = release(1, NEW);
        release.formats = vec![(OLD, reader), (NEW, target), (THIRD, later)];
        let first = tick(&mut gate, &mut world, vec![start(A, release)]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        let action = first.admitted[0];
        assert_eq!(gate.deliverable(action.id, &world.observation()), Ok(()));
        world.hosts.get_mut(&action.host).unwrap().digest = Some(THIRD);
        world.later(20);
        let sent = gate.deliverable(action.id, &world.observation());
        assert_eq!(sent, expected);
        assert_eq!(unreleased(&gate), [action.id]);
    }
}

const HELD: (State, Option<Reason>) = (State::Held, Some(Reason::OwnBuild));

fn unreleased(gate: &Gate) -> Vec<ExitOperation> {
    gate.unreleased().map(|row| row.id).collect()
}

#[test]
fn a_successor_whose_build_reads_the_installed_target_renews_the_wave_and_delivers() {
    let (mut earlier, mut world) = (gate(), solo());
    let first = tick(&mut earlier, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    let mut gate = successor(&earlier, &world);
    world.later(20);
    let lapsed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(read(&lapsed), (State::Held, Some(Reason::Authorization)));
    world.later(20);
    let renewed = tick(&mut gate, &mut world, vec![renewal(A, release(1, NEW), 1)]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(renewed.details, [None]);
    assert_eq!(read(&renewed), (State::Verifying, Some(Reason::Canary)));
    assert_eq!(gate.deliverable(action.id, &world.observation()), Ok(()));
    assert_eq!(unreleased(&gate), [action.id]);
}

#[test]
fn a_successor_whose_build_cannot_read_the_installed_target_holds_every_admission_and_send() {
    let (earlier, mut world, action) = installed_unread();
    let mut gate = successor(&earlier, &world);
    world.later(20);
    let moved = Command::HostMove {
        host: host(4),
        id: MoveId::new([1; 16]),
    };
    let commands = vec![
        renewal(A, unread(1), 1),
        resumption(),
        handoff(&world, 2, 9),
        moved,
    ];
    let first = tick(&mut gate, &mut world, commands);
    let refused = Reason::Incompatible;
    assert_eq!(
        first.decisions,
        [
            Decision::Refused(refused),
            Decision::Accepted,
            Decision::Refused(Reason::OwnBuild),
            Decision::Refused(Reason::OwnBuild)
        ]
    );
    assert_eq!(first.details, [own_reads(), None, None, None]);
    assert_eq!((read(&first), first.hold_alarm), (HELD, false));
    assert_eq!(admitted_pairs(&first), []);
    let delivery = gate.deliverable(action.id, &world.observation());
    assert_eq!(delivery, Err(Reason::OwnBuild));
    assert_eq!(unreleased(&gate), [action.id]);

    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    tick(&mut gate, &mut world, Vec::new());
    world.later(200);
    let due = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((read(&due), admitted_pairs(&due)), (HELD, vec![]));
    assert_eq!(unreleased(&gate), [action.id]);
    world.later(5_000);
    let alarmed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((read(&alarmed), alarmed.hold_alarm), (HELD, true));

    let kept = successor(&gate, &world);
    assert_eq!(unreleased(&kept), [action.id]);

    world.later(1);
    let first = tick(&mut gate, &mut world, vec![rollback_of(release(2, OLD))]);
    assert_eq!(first.decisions, [Decision::Refused(Reason::Busy)]);
    world.later(1);
    let commands = vec![
        Command::Abandon { id: action.id },
        rollback_of(release(2, OLD)),
    ];
    let back = tick(&mut gate, &mut world, commands);
    assert_eq!(back.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_ne!(back.reason, Some(Reason::OwnBuild));
    let members = gate.members().expect("the rollback's release");
    assert_eq!((members.release, members.target), (2, OLD));
}

#[test]
fn the_hold_reads_ahead_of_each_zone_input() {
    type Set = fn(&mut Inputs);
    let inputs: [(&str, Set); 6] = [
        ("warming", |inputs| inputs.warming = true),
        ("store", |inputs| inputs.store = false),
        ("control plane", |inputs| inputs.control_plane = false),
        ("operator", |inputs| inputs.operator = true),
        ("hosts", |inputs| inputs.hosts = true),
        ("designating", |inputs| inputs.designating = true),
    ];
    for (name, set) in inputs {
        let (earlier, mut world, action) = installed_unread();
        let mut gate = successor(&earlier, &world);
        world.later(20);
        set(&mut world.inputs);
        let command = handoff(&world, 2, 9);
        let outcome = tick(&mut gate, &mut world, vec![command]);
        let refused = [Decision::Refused(Reason::OwnBuild)];
        assert_eq!(outcome.decisions, refused, "{name}");
        assert_eq!(read(&outcome), HELD, "{name}");
        let delivery = gate.deliverable(action.id, &world.observation());
        assert_eq!(delivery, Err(Reason::OwnBuild), "{name}");
    }
}

#[test]
fn the_progress_bound_runs_under_the_hold_and_a_resume_ends_the_halt_alone() {
    let (earlier, mut world, action) = installed_unread();
    let mut gate = successor(&earlier, &world);
    world.later(10_001);
    let late = tick(&mut gate, &mut world, Vec::new());
    let halted = (State::Halted, Some(Reason::ProgressUnverified));
    assert_eq!(read(&late), halted);
    world.later(1);
    let resumed = tick(&mut gate, &mut world, vec![resumption()]);
    assert_eq!(read(&resumed), halted);
    world.later(1);
    let commands = vec![Command::Abandon { id: action.id }, resumption()];
    let cleared = tick(&mut gate, &mut world, commands);
    assert_eq!(cleared.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!((read(&cleared), admitted_pairs(&cleared)), (HELD, vec![]));
}

#[test]
fn a_handoff_over_a_finished_release_waits_for_a_build_that_reads_its_target() {
    let mut world = solo();
    world.records.remove(&shard(5));
    let mut earlier = gate();
    let mut finished = unread(1);
    finished.colors = vec![A];
    let reads = with_plant(Plant::OwnBuildUnread, || {
        let first = tick(&mut earlier, &mut world, vec![start(A, finished)]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        run(&mut earlier, &mut world, first.admitted, 3).0
    });
    assert_eq!(reads.last(), Some(&(State::Done, None)), "{reads:?}");
    let command = handoff(&world, 3, 9);
    let refused = [Decision::Refused(Reason::OwnBuild)];
    world.later(20);
    let own = tick(&mut earlier, &mut world, vec![command.clone()]);
    assert_eq!((own.decisions.as_slice(), read(&own)), (&refused[..], HELD));
    let mut taken = successor(&earlier, &world);
    world.later(20);
    let held = tick(&mut taken, &mut world, vec![command.clone()]);
    assert_eq!(
        (held.decisions.as_slice(), read(&held)),
        (&refused[..], HELD)
    );
    world.later(20);
    let commands = vec![rollback_of(release(2, OLD)), command];
    let back = tick(&mut taken, &mut world, commands);
    assert_eq!(back.decisions[0], Decision::Accepted);
    assert!(
        matches!(back.decisions[1], Decision::Admitted(_)),
        "{:?}",
        back.decisions
    );
    assert_eq!(admitted_pairs(&back), [(3, 3)]);
}
