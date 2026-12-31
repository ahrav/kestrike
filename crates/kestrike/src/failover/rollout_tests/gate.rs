use super::rules::{gate_with, handoff};
use super::*;
use crate::failover::sim::{instance_of_host, on_threads};
use crate::failover::zone_loop::directory::MAX_HOSTS;

pub(crate) const EXCLUSION: &str =
    "an admission put a shard's owner host and standby host in flight together";
pub(crate) const CAPS: &str = "the in-flight set exceeded a cap";
pub(crate) const SLOT: &str = "an action left flight with no verified evidence and no abandonment";
pub(crate) const COLD: &str = "an action was admitted toward a build a present build cannot read";
pub(crate) const INSTALLED: &str =
    "a wave was installed toward a build a present build cannot read";
pub(crate) const HEALTHY: &str = "an action was verified without fresh evidence of its new tenure";

pub(crate) fn tick(gate: &mut Gate, world: &mut World, commands: Vec<Command>) -> TickOutcome {
    let observation = world.observation();
    let outcome = gate.tick(&observation, commands);
    let pair = (outcome.state, outcome.reason);
    assert!(published(pair.0, pair.1), "{pair:?} is no published pair");
    super::names::answered(gate, &observation, &outcome);
    let unreleased: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
    let waiting: Vec<ExitOperation> = (unreleased.into_iter())
        .filter(|id| gate.deliverable(*id, &observation).is_ok())
        .collect();
    for id in waiting {
        gate.sent(id);
    }
    outcome
}

fn judged(gate: &Gate, world: &mut World, caps: usize, out: &mut Vec<&'static str>) {
    let observation = world.observation();
    let flight = gate.flight(&observation);
    let flying = |host: Host| flight.hosts.contains(&host);
    let apart = (world.records.values())
        .all(|record| !(flying(record.owner) && record.standby.is_some_and(flying)));
    if !apart && !out.contains(&EXCLUSION) {
        out.push(EXCLUSION);
    }
    let charged = flight.hosts.len() - flight.rolls.len();
    if charged > caps && !out.contains(&CAPS) {
        out.push(CAPS);
    }
}

pub(crate) fn solo() -> World {
    let mut world = World::new();
    world.hosts.get_mut(&host(2)).unwrap().placement = placed(2, B);
    world
}

pub(crate) fn admitted_pairs(outcome: &TickOutcome) -> Vec<(u64, u32)> {
    (outcome.admitted.iter())
        .map(|action| (action.host.get(), action.shard.0.get()))
        .collect()
}

/// What a wave of release 1 over both colors showed, with both caps at one.
struct WaveRun {
    /// The failure texts [`judged`] gave over the flight each tick left.
    failures: Vec<&'static str>,
    /// Each admitted `(host, shard)`, in order.
    order: Vec<(u64, u32)>,
    decisions: Vec<Decision>,
    /// The most actions any tick left unreleased.
    unreleased: usize,
    /// The last tick's state.
    state: State,
}

/// Starts color B first, which the gate refuses, then color A, then color B on the tick after color A reads done; each
/// admitted action completes before the next tick. Every tick from the start of color A passes through one site,
/// which judges the flight the tick left and counts its unreleased actions.
fn wave_failures() -> WaveRun {
    let mut world = World::new();
    let mut gate = gate();
    let early = tick(&mut gate, &mut world, vec![start(B, release(1, NEW))]);
    let mut run = WaveRun {
        failures: Vec::new(),
        order: Vec::new(),
        decisions: early.decisions,
        unreleased: 0,
        state: early.state,
    };
    let mut pending: Vec<Action> = Vec::new();
    let mut commands = vec![start(A, release(1, NEW))];
    let mut color = A;
    for _ in 0..40 {
        world.later(20);
        for action in pending.drain(..) {
            world.complete(&action);
        }
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        run.decisions.extend(outcome.decisions.iter().copied());
        run.order.extend(admitted_pairs(&outcome));
        pending.extend(outcome.admitted.iter().copied());
        judged(&gate, &mut world, 1, &mut run.failures);
        run.unreleased = run.unreleased.max(gate.unreleased().count());
        run.state = outcome.state;
        if run.state == State::Done && color == A {
            color = B;
            commands.push(start(B, release(1, NEW)));
        }
    }
    run
}

#[test]
fn a_wave_with_caps_of_one_admits_hosts_and_their_shards_one_at_a_time_and_colors_in_order() {
    let run = wave_failures();
    assert_eq!(run.failures, Vec::<&str>::new());
    assert_eq!(run.order, [(1, 1), (1, 5), (2, 2), (3, 3), (4, 4)]);
    assert_eq!(
        run.decisions,
        [
            Decision::Refused(Reason::Order),
            Decision::Accepted,
            Decision::Accepted
        ]
    );
    assert_eq!(run.unreleased, 1, "one shard in flight at a time");
    assert_eq!(run.state, State::Done);
}

fn exclusion_failures() -> (Vec<&'static str>, Vec<(u64, u32)>) {
    let mut world = World::new();
    world.entry(3).exit = exit(operation(9), ExitStatus::Draining);
    let mut gate = Gate::new(Bounds::new(2, 1, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    let mut failures = Vec::new();
    let mut order = Vec::new();
    for round in 0..4 {
        world.later(20);
        let commands = match round {
            0 => vec![start(A, release(1, NEW))],
            _ => Vec::new(),
        };
        let outcome = tick(&mut gate, &mut world, commands);
        order.extend(admitted_pairs(&outcome));
        judged(&gate, &mut world, 2, &mut failures);
    }
    (failures, order)
}

#[test]
fn a_host_whose_partner_is_in_flight_is_never_admitted() {
    let (failures, order) = exclusion_failures();
    assert_eq!(failures, Vec::<&str>::new());
    assert_eq!(order, [(2, 2)]);
}

#[test]
fn control_both_in_flight_fails_the_exclusion_scenario() {
    let (failures, _) = with_plant(Plant::BothInFlight, exclusion_failures);
    assert_eq!(
        failures,
        ["an admission put a shard's owner host and standby host in flight together"]
    );
}

#[test]
fn room_refuses_each_cap_and_each_partner_in_flight() {
    let pairs = [(host(1), Some(host(3))), (host(3), Some(host(2)))];
    let flight = |hosts: &[u64], transfers| Flight {
        hosts: hosts.iter().copied().map(host).collect(),
        transfers,
        rolls: Vec::new(),
    };
    let cases = [
        (flight(&[4], 0), host(2), false, 1, Err(Reason::HostCap)),
        (flight(&[], 1), host(2), true, 1, Err(Reason::HandoffCap)),
        (flight(&[], 0), host(2), true, 1, Ok(())),
        (
            flight(&[3], 0),
            host(1),
            false,
            2,
            Err(Reason::StandbyInFlight),
        ),
        (
            flight(&[3], 0),
            host(2),
            false,
            2,
            Err(Reason::OwnerInFlight),
        ),
        (flight(&[1], 0), host(1), false, 1, Ok(())),
    ];
    for (flight, candidate, transfer, hosts, expected) in cases {
        assert_eq!(
            room(
                &pairs,
                (&flight.hosts, flight.transfers),
                candidate,
                transfer,
                (hosts, 1)
            ),
            expected,
            "{flight:?} {candidate:?} {transfer}"
        );
    }
}

fn slot_failures() -> (Vec<&'static str>, Vec<(State, Option<Reason>)>) {
    let mut world = solo();
    let mut gate = gate();
    let mut failures = Vec::new();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    let mut states = Vec::new();
    for _ in 0..4 {
        world.later(10_000);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        states.push((outcome.state, outcome.reason));
        let observation = world.observation();
        let flying = gate.flight(&observation).hosts.contains(&host(1));
        if !flying && !failures.contains(&SLOT) {
            failures.push(SLOT);
        }
    }
    (failures, states)
}

#[test]
fn an_action_without_positive_evidence_keeps_its_slot() {
    let (failures, states) = slot_failures();
    assert_eq!(failures, Vec::<&str>::new());
    assert_eq!(states[3], (State::Halted, Some(Reason::ProgressUnverified)));
}

#[test]
fn control_timeout_frees_slot_fails_the_slot_scenario() {
    let (failures, _) = with_plant(Plant::TimeoutFreesSlot, slot_failures);
    assert_eq!(
        failures,
        ["an action left flight with no verified evidence and no abandonment"]
    );
}

fn with_volume(set: FormatSet, reads: (u32, u32), writes: (u32, u32)) -> FormatSet {
    let mut rows = Family::ALL.map(|family| set.versions(family));
    rows[Family::VolumeRecord as usize] = Versions { reads, writes };
    FormatSet::new(rows).unwrap()
}

fn compatibility_failures() -> (Vec<&'static str>, Vec<Decision>) {
    let current = FormatSet::current();
    let writer = with_volume(current, (2, 3), (2, 3));
    let reader = with_volume(current, (2, 5), (2, 2));
    let early = with_volume(current, (2, 2), (2, 2));
    let ahead = with_volume(current, (2, 4), (4, 4));
    let mut failures = Vec::new();
    let mut decisions = Vec::new();
    let cases = [
        (vec![(OLD, writer), (NEW, early)], false),
        (vec![(OLD, writer), (NEW, ahead)], false),
        (vec![(NEW, current)], false),
        (vec![(OLD, writer), (NEW, reader)], true),
    ];
    for (id, (formats, admissible)) in cases.into_iter().enumerate() {
        let mut world = solo();
        let mut gate = gate();
        let mut release = release(id as u64 + 2, NEW);
        release.formats = formats;
        let command = Command::Rollback {
            order: mint(),
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: NEW,
                until_us: u64::MAX,
            },
            release,
        };
        let outcome = tick(&mut gate, &mut world, vec![command]);
        decisions.extend(outcome.decisions.iter().copied());
        let installed = outcome.decisions == [Decision::Accepted];
        if installed && !admissible && !failures.contains(&INSTALLED) {
            failures.push(INSTALLED);
        }
        if !outcome.admitted.is_empty() && !admissible && !failures.contains(&COLD) {
            failures.push(COLD);
        }
    }
    (failures, decisions)
}

#[test]
fn a_rollback_or_wave_toward_an_unreadable_build_is_refused_before_any_action() {
    let (failures, decisions) = compatibility_failures();
    assert_eq!(failures, Vec::<&str>::new());
    assert_eq!(
        decisions,
        [
            Decision::Refused(Reason::Incompatible),
            Decision::Refused(Reason::Incompatible),
            Decision::Refused(Reason::Digest),
            Decision::Accepted,
        ]
    );
}

/// The build check's answer over every assignment of five builds to the zone's four hosts: the present build, the
/// target, a third build the release lists with the present sets, a build whose volume records the target cannot
/// read, and a build the release lists no set for. A start is refused with the reason of the first host in zone
/// order whose build fails, `Incompatible` or `Digest`, and accepted when every build passes. An installed wave
/// latches the same reason as its halt on the tick that reads the builds, and no halt when every build passes.
#[test]
fn the_build_check_answers_for_the_first_failing_host_under_every_assignment_of_builds() {
    const THIRD: [u8; 32] = [0x3C; 32];
    const AHEAD: [u8; 32] = [0x4A; 32];
    const UNLISTED: [u8; 32] = [0x77; 32];
    let current = FormatSet::current();
    let volume = current.versions(Family::VolumeRecord);
    let next = volume.reads.1 + 1;
    let ahead = with_volume(current, (volume.reads.0, next), (next, next));
    let builds = [OLD, NEW, THIRD, AHEAD, UNLISTED];
    let refusal = |build: [u8; 32]| match build {
        AHEAD => Some(Reason::Incompatible),
        UNLISTED => Some(Reason::Digest),
        _ => None,
    };
    let listed = || {
        let mut listed = release(1, NEW);
        listed.formats.extend([(THIRD, current), (AHEAD, ahead)]);
        listed
    };
    let mut refused = [0, 0];
    for code in 0..builds.len().pow(4) {
        let assigned: [[u8; 32]; 4] =
            std::array::from_fn(|at| builds[code / builds.len().pow(at as u32) % builds.len()]);
        let assign = |world: &mut World| {
            for (number, build) in (1..).zip(assigned) {
                world.hosts.get_mut(&host(number)).unwrap().digest = Some(build);
            }
        };
        let declared = assigned.iter().find_map(|&build| refusal(build));
        let mut world = World::new();
        assign(&mut world);
        let outcome = tick(&mut gate(), &mut world, vec![start(A, listed())]);
        let decision = declared.map_or(Decision::Accepted, Decision::Refused);
        assert_eq!(outcome.decisions, [decision], "{assigned:x?}");
        let first = (1..)
            .zip(assigned)
            .find(|&(_, build)| refusal(build).is_some());
        let detail = first.map(|(number, digest)| match digest {
            AHEAD => Detail::Incompatible {
                host: host(number),
                digest,
                refusal: FormatRefusal::TargetReads(Family::VolumeRecord),
            },
            _ => Detail::Digest {
                host: Some(host(number)),
                digest,
            },
        });
        assert_eq!(outcome.details, [detail], "{assigned:x?}");
        let mut world = World::new();
        let mut gate = gate();
        let outcome = tick(&mut gate, &mut world, vec![start(A, listed())]);
        assert_eq!(outcome.decisions, [Decision::Accepted]);
        world.later(1);
        assign(&mut world);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), declared, "{assigned:x?}");
        match declared {
            Some(Reason::Incompatible) => refused[0] += 1,
            Some(_) => refused[1] += 1,
            None => {}
        }
    }
    // Of the 625 assignments 81 hold passing builds alone; the first failing build is the unreadable one in half
    // of the others.
    assert_eq!(refused, [272, 272]);
}

#[test]
fn control_cold_on_mismatch_fails_the_compatibility_scenario() {
    let (failures, _) = with_plant(Plant::ColdOnMismatch, compatibility_failures);
    assert_eq!(
        failures,
        ["a wave was installed toward a build a present build cannot read"],
        "each wave is installed, and the comparison of each standby's build with the target admits no restart"
    );
}

#[test]
fn the_format_table_reads_from_the_codecs_and_admits_itself() {
    use crate::failover::records;

    let current = FormatSet::current();
    let rows = Family::ALL.map(|family| current.versions(family));
    assert_eq!(
        FormatSet::new(rows),
        Ok(current),
        "the table passes the rule of a set a release lists"
    );
    assert_eq!(compatible(&current, &current, false), Ok(()));
    let volume = current.versions(Family::VolumeRecord);
    assert_eq!((volume.reads, volume.writes), ((2, 5), (2, 5)));
    let shard = current.versions(Family::ShardRecord);
    assert_eq!((shard.reads, shard.writes), ((2, 8), (2, 7)));
    assert_eq!(
        (
            records::WIDE_SHARD_VERSION,
            records::WIDE_STANDBY_VERSION,
            records::WIDE_SINGLE_REACH_VERSION,
        ),
        (5, 6, 7),
        "one wide version for each record length, each inside the declared reads and the declared writes"
    );
    assert_eq!(
        records::ACCOUNT_VERSION,
        8,
        "the version of a record with an account, inside the declared reads and past the declared writes"
    );
    assert_eq!(
        (
            records::SHARD_VERSION,
            records::STANDBY_VERSION,
            records::SINGLE_REACH_VERSION,
            records::SHARD_CREATE_MAX,
            records::SHARD_SUCCESSOR_MAX,
        ),
        (
            2,
            3,
            4,
            records::SINGLE_REACH_VERSION,
            records::WIDE_SINGLE_REACH_VERSION
        ),
        "the shard record's versions: a create writes up to the single-reach version and a successor write up \
         to the wide single-reach version"
    );
    let ceilings = [records::SHARD_CREATE_MAX, records::SHARD_SUCCESSOR_MAX];
    assert!(
        ceilings.iter().all(|&at| u32::from(at) <= shard.writes.1),
        "the declared write range covers the create's ceiling and the successor's"
    );
    let one = |family| current.versions(family).writes;
    let probe = u32::from(crate::failover::detect::probe::VERSION);
    assert_eq!(one(Family::Probe), (probe, probe));
    let request = u32::from(crate::failover::planned::SCHEMA);
    assert_eq!(one(Family::Request), (request, request));
    let ahead = with_volume(current, (2, 6), (6, 6));
    assert_eq!(
        compatible(&current, &ahead, false),
        Err(FormatRefusal::PresentReads(Family::VolumeRecord))
    );
    let early = with_volume(current, (2, 2), (2, 2));
    assert_eq!(
        compatible(&current, &early, false),
        Err(FormatRefusal::TargetReads(Family::VolumeRecord))
    );
    let mut rows = Family::ALL.map(|family| current.versions(family));
    rows[Family::Probe as usize].reads = (2, 1);
    assert_eq!(
        FormatSet::new(rows),
        Err(FormatRefusal::Range(Family::Probe))
    );
    let mut rows = Family::ALL.map(|family| current.versions(family));
    rows[Family::Census as usize].writes = (2, 1);
    assert_eq!(
        FormatSet::new(rows),
        Err(FormatRefusal::Range(Family::Census))
    );
}

/// The gate compares the target's set with the set of each build a host reports, the target's own once a restarted
/// host reports it, so a set whose row writes a version outside that row's reads names a build [`compatible`]
/// refuses beside itself. [`FormatSet::new`] refuses such a row, whether its writes end above its reads, start
/// below them or run high to low, so no release lists one. Beside a present build that reads the volume record in
/// 2 to 3 and writes 2, a target that reads 2 and writes 3 passes both comparisons of [`compatible`] and fails the
/// one against itself. A row whose writes end at either end of its reads is admitted.
#[test]
fn a_format_row_that_writes_outside_its_own_reads_is_refused() {
    let current = FormatSet::current();
    let with_row = |reads, writes| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[Family::VolumeRecord.position()] = Versions { reads, writes };
        FormatSet::new(rows)
    };
    let refused = [
        (
            "a target that writes the version above its reads",
            (2, 2),
            (3, 3),
        ),
        ("writes that end above the reads", (2, 2), (2, 3)),
        ("writes that start below the reads", (3, 3), (2, 3)),
        ("writes below the reads", (3, 3), (2, 2)),
        (
            "writes that run high to low inside the reads",
            (2, 4),
            (4, 2),
        ),
    ];
    for (row, reads, writes) in refused {
        assert_eq!(
            with_row(reads, writes),
            Err(FormatRefusal::Range(Family::VolumeRecord)),
            "{row}"
        );
    }
    let admitted = [
        ("writes at the low end of the reads", (2, 3), (2, 2)),
        ("writes at the high end of the reads", (2, 3), (3, 3)),
        ("writes that equal the reads", (2, 3), (2, 3)),
    ];
    for (row, reads, writes) in admitted {
        let set = with_row(reads, writes).unwrap_or_else(|refusal| panic!("{row}: {refusal:?}"));
        let versions = set.versions(Family::VolumeRecord);
        assert_eq!((versions.reads, versions.writes), (reads, writes), "{row}");
        assert_eq!(compatible(&set, &set, false), Ok(()), "{row}");
    }
}

/// A build that reads volume format 4 and writes none is admitted beside the build before it, which reads and
/// writes formats 2 and 3, and beside a build that writes format 4, each in both directions. The build before it
/// beside that writer is refused, whichever of the two is the target: the writer's format-4 record is one it cannot
/// read.
#[test]
fn a_reader_of_volume_format_4_is_admitted_beside_the_build_before_it_and_beside_a_writer() {
    let current = FormatSet::current();
    let reader = with_volume(current, (2, 4), (2, 3));
    let before = with_volume(current, (2, 3), (2, 3));
    let writer = with_volume(current, (2, 4), (2, 4));
    let unread = Family::VolumeRecord;
    for (what, present, target, expected) in [
        ("the reader as the target", before, reader, Ok(())),
        ("the reader rolled back", reader, before, Ok(())),
        ("the writer as the target", reader, writer, Ok(())),
        ("the writer rolled back", writer, reader, Ok(())),
        (
            "the writer over the build before the reader",
            before,
            writer,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "the writer rolled back past the reader",
            writer,
            before,
            Err(FormatRefusal::TargetReads(unread)),
        ),
    ] {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
    }
}

#[test]
fn a_reader_of_volume_format_5_is_admitted_beside_the_build_before_it_and_beside_a_writer() {
    let current = FormatSet::current();
    let reader = with_volume(current, (2, 5), (2, 4));
    let before = with_volume(current, (2, 4), (2, 4));
    let writer = with_volume(current, (2, 5), (2, 5));
    assert_eq!(current, writer, "this build reads and writes format 5");
    let unread = Family::VolumeRecord;
    for (what, present, target, expected) in [
        ("the reader as the target", before, reader, Ok(())),
        ("the reader rolled back", reader, before, Ok(())),
        ("the writer as the target", reader, writer, Ok(())),
        ("the writer rolled back", writer, reader, Ok(())),
        (
            "the writer over the build before the reader",
            before,
            writer,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "the writer rolled back past the reader",
            writer,
            before,
            Err(FormatRefusal::TargetReads(unread)),
        ),
    ] {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
    }
}

#[test]
fn this_build_writes_shard_formats_2_to_7_and_is_refused_beside_a_build_whose_reads_end_below_7() {
    let current = FormatSet::current();
    let with_shard = |reads, writes| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[Family::ShardRecord.position()] = Versions { reads, writes };
        FormatSet::new(rows).unwrap()
    };
    assert_eq!(
        current.versions(Family::ShardRecord),
        Versions {
            reads: (2, 8),
            writes: (2, 7)
        },
        "this build declares each wide version it writes"
    );
    let reader = with_shard((2, 7), (2, 4));
    let landed = with_shard((2, 7), (2, 7));
    let accounting = with_shard((2, 8), (2, 8));
    let unread = Family::ShardRecord;
    let mut cases = vec![
        ("this build beside itself", current, current, Ok(())),
        (
            "this build over a build that reads and writes 2 to 7",
            landed,
            current,
            Ok(()),
        ),
        (
            "this build rolled back to a build that reads and writes 2 to 7",
            current,
            landed,
            Ok(()),
        ),
        (
            "a build that writes format 8 over this build",
            current,
            accounting,
            Ok(()),
        ),
        (
            "a build that writes format 8 rolled back to this build",
            accounting,
            current,
            Ok(()),
        ),
        (
            "a build that writes format 8 over a build whose reads end at 7",
            landed,
            accounting,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "a build that writes format 8 rolled back to a build whose reads end at 7",
            accounting,
            landed,
            Err(FormatRefusal::TargetReads(unread)),
        ),
        (
            "this build over a build that reads 2 to 7 and writes 2 to 4",
            reader,
            current,
            Ok(()),
        ),
        (
            "this build rolled back to a build that reads 2 to 7 and writes 2 to 4",
            current,
            reader,
            Ok(()),
        ),
    ];
    for top in [4, 5, 6] {
        let short = with_shard((2, top), (2, 4));
        cases.push((
            "this build over a build whose reads end below 7",
            short,
            current,
            Err(FormatRefusal::PresentReads(unread)),
        ));
        cases.push((
            "this build rolled back to a build whose reads end below 7",
            current,
            short,
            Err(FormatRefusal::TargetReads(unread)),
        ));
    }
    for (id, (what, present, target, expected)) in cases.into_iter().enumerate() {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
        let mut world = solo();
        let mut gate = gate();
        let mut release = release(id as u64 + 2, NEW);
        release.formats = vec![(OLD, present), (NEW, target)];
        let command = Command::Rollback {
            order: mint(),
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: NEW,
                until_us: u64::MAX,
            },
            release,
        };
        let outcome = tick(&mut gate, &mut world, vec![command]);
        let decision = match expected {
            Ok(()) => Decision::Accepted,
            Err(_) => Decision::Refused(Reason::Incompatible),
        };
        assert_eq!(outcome.decisions, [decision], "{what}");
        assert_eq!(outcome.admitted.is_empty(), expected.is_err(), "{what}");
    }
}

#[test]
fn a_build_that_reads_volume_formats_2_to_3_is_refused_beside_this_build() {
    let current = FormatSet::current();
    let reader = with_volume(current, (2, 5), (2, 3));
    let before = with_volume(current, (2, 3), (2, 3));
    let unread = Family::VolumeRecord;
    for (what, present, target, expected) in [
        (
            "this build over a build that reads formats 2 to 3",
            before,
            current,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "this build rolled back to a build that reads formats 2 to 3",
            current,
            before,
            Err(FormatRefusal::TargetReads(unread)),
        ),
        ("this build over the reader", reader, current, Ok(())),
        (
            "this build rolled back to the reader",
            current,
            reader,
            Ok(()),
        ),
    ] {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
    }
}

/// This build places a key's coverage page by format 2, writes that format alone and reads format 1 beside it, so
/// its table declares page reads of 1 to 2 over writes of 2. The gate refuses it beside a build that reads and
/// writes page format 1 alone, which cannot read a format-2 page: as the target of a release over that build, and
/// as the present build where the older binary returns. Its range rule admits it, in both directions, beside a
/// build that reads both formats and writes format 1. Those two rows state what the comparison of ranges answers
/// and not that the pair serves: a tenure of this build takes a format-1 page only where the page keeps its
/// meaning, and refuses the shard for any other (PLACEMENT in `storage::cache::coverage`), so the tenure's check
/// and not the gate is what refuses the pages such a writer leaves with an entry or a saturation in a shard of
/// several pages. No build of this tree is that writer, and the staged way across the page's format step needs a
/// gate rule of its own from the work on format-step migrations.
#[test]
fn a_build_that_reads_page_format_1_alone_is_refused_beside_this_build() {
    let current = FormatSet::current();
    let with_page = |reads, writes| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[Family::CoveragePage.position()] = Versions { reads, writes };
        FormatSet::new(rows).unwrap()
    };
    assert_eq!(
        current.versions(Family::CoveragePage),
        Versions {
            reads: (1, 2),
            writes: (2, 2)
        },
        "this build declares page reads of 1 to 2 over writes of 2"
    );
    let older = with_page((1, 1), (1, 1));
    let reader = with_page((1, 2), (1, 1));
    let unread = Family::CoveragePage;
    let cases = [
        (
            "this build over a build that reads page format 1 alone",
            older,
            current,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "the older binary returning over this build",
            current,
            older,
            Err(FormatRefusal::TargetReads(unread)),
        ),
        (
            "this build over a reader of both formats",
            reader,
            current,
            Ok(()),
        ),
        (
            "this build rolled back to that reader",
            current,
            reader,
            Ok(()),
        ),
        ("this build beside itself", current, current, Ok(())),
    ];
    for (id, (what, present, target, expected)) in cases.into_iter().enumerate() {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
        let mut world = solo();
        let mut gate = gate();
        let mut release = release(id as u64 + 2, NEW);
        release.formats = vec![(OLD, present), (NEW, target)];
        let command = Command::Rollback {
            order: mint(),
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: NEW,
                until_us: u64::MAX,
            },
            release,
        };
        let outcome = tick(&mut gate, &mut world, vec![command]);
        let decision = match expected {
            Ok(()) => Decision::Accepted,
            Err(_) => Decision::Refused(Reason::Incompatible),
        };
        assert_eq!(outcome.decisions, [decision], "{what}");
        assert_eq!(outcome.admitted.is_empty(), expected.is_err(), "{what}");
    }
}

fn status_schema_lines(source: &str) -> Vec<&str> {
    (source.lines())
        .map(|line| line.split("//").next().unwrap_or_default())
        .filter(|code| code.contains("status::SCHEMA"))
        .collect()
}

#[test]
fn the_format_table_s_source_names_no_status_schema() {
    let source = include_str!("../rollout/formats.rs");
    assert!(source.contains("pub fn current() -> Self"));
    assert_eq!(status_schema_lines(source), [""; 0]);
    let row = "Family::Probe => Versions::one(version(detect::probe::VERSION)),";
    let bound = "Family::Probe => Versions::one(version(report::status::SCHEMA)),";
    let planted = source.replacen(row, bound, 1);
    let reported: Vec<&str> = (status_schema_lines(&planted).into_iter())
        .map(str::trim)
        .collect();
    assert_eq!(reported, [bound]);
    let comment = "//! A step of `report::status::SCHEMA` changes a row.";
    assert_eq!(status_schema_lines(comment), [""; 0]);
}

pub(super) type Make = fn(Release) -> Command;

/// The decision on a `Start` or a `Rollback` of color A for a release that lists `sets[0]` for the build the hosts
/// report and `sets[1]` for the build sent. Where `third` is given, host 4, of color B and last in zone order,
/// reports a third build that the release lists with that set. With `halt` the gate holds a latched halt and no
/// unreleased action when it takes the command.
fn sent(command: Make, sets: [FormatSet; 2], third: Option<FormatSet>, halt: bool) -> TickOutcome {
    const THIRD: [u8; 32] = [0x3C; 32];
    let (mut gate, mut world) = (gate(), solo());
    if halt {
        tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        world.later(10_001);
        let stopped = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(stopped.state, State::Halted);
        let id = gate.unreleased().next().unwrap().id;
        world.later(1);
        tick(&mut gate, &mut world, vec![Command::Abandon { id }]);
        world.later(1);
    }
    let mut release = release(2, NEW);
    release.formats = vec![(OLD, sets[0]), (NEW, sets[1])];
    if let Some(third) = third {
        release.formats.push((THIRD, third));
        world.hosts.get_mut(&host(4)).unwrap().digest = Some(THIRD);
    }
    tick(&mut gate, &mut world, vec![command(release)])
}

/// `set` with `versions` as the row of `family`.
pub(crate) fn with_row(set: FormatSet, family: Family, versions: Versions) -> FormatSet {
    let mut rows = Family::ALL.map(|at| set.versions(at));
    rows[family.position()] = versions;
    FormatSet::new(rows).unwrap()
}

fn shard_readers() -> (FormatSet, FormatSet) {
    let current = FormatSet::current();
    let reads_to_7 = Versions {
        reads: (2, 7),
        writes: (2, 3),
    };
    let before = with_row(current, Family::ShardRecord, Versions::both(2, 3));
    (before, with_row(current, Family::ShardRecord, reads_to_7))
}

fn product_block(atomic: u32, sealed: u32) -> Versions {
    Versions {
        reads: (atomic, sealed),
        writes: (atomic, atomic),
    }
}

#[test]
fn a_rollout_onto_a_sealed_writer_and_its_rollback_are_admitted_beside_readers_of_both() {
    let atomic = u32::from(crate::storage::RECOVERY_BLOCK_VERSION);
    let sealed = u32::from(crate::storage::RECOVERY_SEALED_VERSION);
    let block = Family::RecoveryBlock;
    let current = with_row(FormatSet::current(), block, product_block(atomic, sealed));
    let writer = with_row(current, block, Versions::both(atomic, sealed));
    let peer = with_row(current, block, Versions::one(atomic));
    let (ok, no) = (Decision::Accepted, Decision::Refused(Reason::Incompatible));
    let (onto, back): (Make, Make) = (|release| start(A, release), super::baseline::rollback_of);
    let [c, w, p] = [current, writer, peer];
    let stop = Decision::Refused(Reason::Halted);
    for (what, command, sets, third, expected) in [
        ("onto a writer", onto, [c, w], None, ok),
        ("back from a writer", back, [w, c], None, ok),
        ("onto a writer over a peer", onto, [p, w], None, no),
        ("back from a writer to a peer", back, [w, p], None, no),
        ("back from an atomic peer", back, [p, c], None, ok),
        ("onto a writer, third reader", onto, [c, w], Some(c), ok),
        ("onto a writer, third peer", onto, [c, w], Some(p), no),
        ("back to a peer, third reader", back, [c, p], Some(c), ok),
        ("back to a peer, third writer", back, [c, p], Some(w), no),
    ] {
        let outcome = sent(command, sets, third, false);
        assert_eq!(outcome.decisions, [expected], "{what}");
        assert_eq!(
            outcome.admitted.is_empty(),
            expected == no,
            "{what}: {:?}",
            outcome.admitted
        );
        // A latched halt refuses a `Start` ahead of the format check and passes a `Rollback` to it.
        let started = matches!(command(release(2, NEW)), Command::Start { .. });
        let under_halt = if started { stop } else { expected };
        let halted = sent(command, sets, third, true);
        assert_eq!(halted.decisions, [under_halt], "{what}, halted");
    }
}

#[test]
fn a_start_and_a_rollback_across_the_mappings_step_from_3_to_4_are_refused_in_both_directions() {
    let family = Family::Mappings;
    let current = FormatSet::current();
    let writer = Versions {
        reads: (4, 5),
        writes: (5, 5),
    };
    assert_eq!(current.versions(family), writer);
    let earlier = with_row(current, family, Versions::one(3));
    let (ok, no) = (Decision::Accepted, Decision::Refused(Reason::Incompatible));
    let (onto, back): (Make, Make) = (|release| start(A, release), super::baseline::rollback_of);
    let [c, e] = [current, earlier];
    let stop = Decision::Refused(Reason::Halted);
    for (what, command, sets, third, expected) in [
        ("onto format 4 over format 3", onto, [e, c], None, no),
        ("onto format 3 over format 4", onto, [c, e], None, no),
        ("back to format 3 from format 4", back, [c, e], None, no),
        ("back to format 4 from format 3", back, [e, c], None, no),
        (
            "onto format 4, third host of format 3",
            onto,
            [c, c],
            Some(e),
            no,
        ),
        (
            "back to format 4, third host of format 3",
            back,
            [c, c],
            Some(e),
            no,
        ),
        (
            "onto format 3, third host of format 4",
            onto,
            [e, e],
            Some(c),
            no,
        ),
        (
            "back to format 3, third host of format 4",
            back,
            [e, e],
            Some(c),
            no,
        ),
        ("onto format 4 over format 4", onto, [c, c], None, ok),
        ("back to format 4 from format 4", back, [c, c], None, ok),
        ("onto format 3 over format 3", onto, [e, e], None, ok),
        ("back to format 3 from format 3", back, [e, e], None, ok),
        (
            "onto format 4, third host of format 4",
            onto,
            [c, c],
            Some(c),
            ok,
        ),
    ] {
        let outcome = sent(command, sets, third, false);
        assert_eq!(outcome.decisions, [expected], "{what}");
        assert_eq!(
            outcome.admitted.is_empty(),
            expected == no,
            "{what}: {:?}",
            outcome.admitted
        );
        let started = matches!(command(release(2, NEW)), Command::Start { .. });
        let under_halt = if started { stop } else { expected };
        let halted = sent(command, sets, third, true);
        assert_eq!(halted.decisions, [under_halt], "{what}, halted");
        if under_halt != ok {
            assert_eq!(halted.admitted, [], "{what}, halted");
        }
    }
}

#[test]
fn a_sealed_writer_is_admitted_beside_this_build_and_refused_beside_an_atomic_peer() {
    let atomic = u32::from(crate::storage::RECOVERY_BLOCK_VERSION);
    let sealed = u32::from(crate::storage::RECOVERY_SEALED_VERSION);
    let unread = Family::RecoveryBlock;
    let current = with_row(FormatSet::current(), unread, product_block(atomic, sealed));
    let with_recovery = |versions: Versions| with_row(current, unread, versions);
    let writer = with_recovery(Versions::both(atomic, sealed));
    let peer = with_recovery(Versions::one(atomic));
    for (what, present, target, expected) in [
        ("the writer as the target", current, writer, Ok(())),
        ("the writer rolled back", writer, current, Ok(())),
        ("an atomic-only peer as the target", current, peer, Ok(())),
        ("an atomic-only peer rolled back", peer, current, Ok(())),
        (
            "the writer over an atomic-only peer",
            peer,
            writer,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "the writer rolled back to an atomic-only peer",
            writer,
            peer,
            Err(FormatRefusal::TargetReads(unread)),
        ),
    ] {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
    }
    let declared = FormatSet::current().versions(unread);
    assert_eq!(declared.reads, (atomic, sealed));
}

#[test]
fn every_build_declares_writes_of_the_sealed_root_and_is_refused_beside_an_atomic_only_peer_in_both_orders()
 {
    let current = FormatSet::current();
    let atomic = u32::from(crate::storage::RECOVERY_BLOCK_VERSION);
    let sealed = u32::from(crate::storage::RECOVERY_SEALED_VERSION);
    let block = Family::RecoveryBlock;
    assert_eq!(
        current.versions(block),
        Versions::both(atomic, sealed),
        "a row that follows the feature `measure` declares the atomic root alone in a product build"
    );
    let peer = with_row(current, block, Versions::one(atomic));
    assert_eq!(
        compatible(&current, &peer, false),
        Err(FormatRefusal::TargetReads(block))
    );
    assert_eq!(
        compatible(&peer, &current, false),
        Err(FormatRefusal::PresentReads(block))
    );
    let landed = with_row(current, block, product_block(atomic, sealed));
    assert_eq!(compatible(&current, &landed, false), Ok(()));
    assert_eq!(compatible(&landed, &current, false), Ok(()));
}

fn checkpoint_builds(current: FormatSet) -> (FormatSet, FormatSet, FormatSet) {
    let forms = Family::CheckpointUnit;
    let form_0 = with_row(current, forms, Versions::one(0));
    let both_forms = Versions {
        reads: (0, crate::storage::CHECKPOINT_READ_FORM),
        writes: (0, 0),
    };
    let version = crate::storage::CHECKPOINT_KEYED_VERSION;
    let reader = Versions {
        reads: (0, version),
        writes: (0, version),
    };
    (
        form_0,
        with_row(current, forms, both_forms),
        with_row(current, forms, reader),
    )
}

fn keyed_build(current: FormatSet) -> FormatSet {
    let version = crate::storage::CHECKPOINT_KEYED_VERSION;
    let keyed = Versions {
        reads: (0, version),
        writes: (version, version),
    };
    with_row(current, Family::CheckpointUnit, keyed)
}

fn marked_reader(current: FormatSet) -> FormatSet {
    let keyed = crate::storage::CHECKPOINT_KEYED_VERSION;
    let reader = Versions {
        reads: (0, crate::storage::CHECKPOINT_MARKED_VERSION),
        writes: (keyed, keyed),
    };
    with_row(current, Family::CheckpointUnit, reader)
}

#[test]
fn this_build_declares_writes_of_checkpoint_version_3_and_is_refused_beside_each_build_whose_reads_end_below_3()
 {
    let current = FormatSet::current();
    let forms = Family::CheckpointUnit;
    let versions = current.versions(forms);
    assert_eq!((versions.reads, versions.writes), ((0, 4), (3, 3)));
    let (form_0, both_forms, reader) = checkpoint_builds(current);
    let (keyed, marked) = (keyed_build(current), marked_reader(current));
    let (present, target) = (
        FormatRefusal::PresentReads(forms),
        FormatRefusal::TargetReads(forms),
    );
    for (what, old, new, expected) in [
        (
            "this build over the reader of version 3",
            marked,
            current,
            Ok(()),
        ),
        (
            "this build rolled back to the reader of version 3",
            current,
            marked,
            Ok(()),
        ),
        (
            "this build over the keyed build",
            keyed,
            current,
            Err(present),
        ),
        (
            "this build rolled back to the keyed build",
            current,
            keyed,
            Err(target),
        ),
        (
            "this build over the keyed form's reader",
            reader,
            current,
            Err(present),
        ),
        (
            "this build rolled back to the keyed form's reader",
            current,
            reader,
            Err(target),
        ),
        ("the keyed build over its reader", reader, keyed, Ok(())),
        (
            "the keyed build rolled back to its reader",
            keyed,
            reader,
            Ok(()),
        ),
        (
            "this build over a reader of both forms",
            both_forms,
            current,
            Err(present),
        ),
        (
            "this build rolled back to a reader of both forms",
            current,
            both_forms,
            Err(target),
        ),
        (
            "this build over a build of form 0",
            form_0,
            current,
            Err(present),
        ),
        (
            "this build rolled back to a build of form 0",
            current,
            form_0,
            Err(target),
        ),
        (
            "the reader over a reader of both forms",
            both_forms,
            reader,
            Err(present),
        ),
        (
            "the reader rolled back to a reader of both forms",
            reader,
            both_forms,
            Err(target),
        ),
        (
            "the reader over a build of form 0",
            form_0,
            reader,
            Err(present),
        ),
        (
            "the reader rolled back to a build of form 0",
            reader,
            form_0,
            Err(target),
        ),
    ] {
        assert_eq!(compatible(&old, &new, false), expected, "{what}");
    }
}

#[test]
fn a_peer_that_writes_family_version_1_is_refused_beside_this_build_in_both_orders() {
    let current = FormatSet::current();
    let forms = Family::CheckpointUnit;
    assert_eq!(current.versions(forms).reads, (0, 4));
    let peer = Versions {
        reads: (0, 1),
        writes: (1, 1),
    };
    let peer = with_row(current, forms, peer);
    for (what, present, target, expected) in [
        (
            "the peer over this build",
            current,
            peer,
            FormatRefusal::TargetReads(forms),
        ),
        (
            "the peer rolled back to this build",
            peer,
            current,
            FormatRefusal::PresentReads(forms),
        ),
    ] {
        assert_eq!(
            compatible(&present, &target, false),
            Err(expected),
            "{what}"
        );
    }
}

/// This build is the writer of the watermark log's formats: it reads formats 2 and 3 and writes format 3. The
/// comparison admits it, in both directions, beside the bridge, which reads both and writes format 2, and admits
/// the bridge beside a build that reads and writes format 2 alone. It refuses this build beside the build of
/// format 2 alone in both directions, by the side that cannot read format 3: `PresentReads` where that build is
/// present and `TargetReads` where it is the target.
#[test]
fn the_watermark_writer_is_admitted_beside_the_bridge_and_refused_beside_format_2_alone() {
    let writer = FormatSet::current();
    assert_eq!(
        writer.versions(Family::Watermark),
        Versions {
            reads: (2, 3),
            writes: (3, 3),
        },
        "this build's row"
    );
    let unread = Family::Watermark;
    let alone = with_row(writer, unread, Versions::one(2));
    let bridge = with_row(
        writer,
        unread,
        Versions {
            reads: (2, 3),
            writes: (2, 2),
        },
    );
    for (what, present, target, expected) in [
        ("the bridge over format 2 alone", alone, bridge, Ok(())),
        ("the bridge rolled back", bridge, alone, Ok(())),
        ("the writer over the bridge", bridge, writer, Ok(())),
        (
            "the writer rolled back to the bridge",
            writer,
            bridge,
            Ok(()),
        ),
        (
            "the writer over format 2 alone",
            alone,
            writer,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "the writer rolled back to format 2 alone",
            writer,
            alone,
            Err(FormatRefusal::TargetReads(unread)),
        ),
    ] {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
    }
}

#[test]
fn a_wave_onto_a_build_one_link_version_ahead_and_its_rollback_verify_where_the_host_s_agent_restarts_in_its_place()
 {
    let current = FormatSet::current();
    let link = current.versions(Family::Link).writes.0;
    let next = current.versions(Family::Link).reads.1 + 1;
    let report = current.versions(Family::Report);
    let ahead = Versions {
        reads: (link, next),
        writes: (next, next),
    };
    let sealing = with_row(current, Family::Link, ahead);
    let apart = with_row(current, Family::Link, Versions::one(next));
    let earlier = Versions {
        reads: report.reads,
        writes: (report.writes.0 - 1, report.writes.0 - 1),
    };
    let readers = with_row(
        with_row(current, Family::Link, Versions::one(link - 1)),
        Family::Report,
        earlier,
    );
    let (onto, back): (Make, Make) = (|release| start(A, release), super::baseline::rollback_of);
    let (ok, no) = (Decision::Accepted, Decision::Refused(Reason::Incompatible));
    for (what, command, sets, expected) in [
        (
            "a start onto a build that reads no earlier version",
            onto,
            [current, apart],
            no,
        ),
        ("a rollback from it", back, [apart, current], no),
        (
            "a start onto the sealing build",
            onto,
            [current, sealing],
            ok,
        ),
        (
            "a rollback from the sealing build",
            back,
            [sealing, current],
            ok,
        ),
        (
            "a start from the sealing build",
            onto,
            [sealing, current],
            no,
        ),
        (
            "a rollback onto the sealing build",
            back,
            [current, sealing],
            no,
        ),
        (
            "a start from the readers' build onto this build",
            onto,
            [readers, current],
            ok,
        ),
        (
            "a rollback from this build to the readers' build",
            back,
            [current, readers],
            ok,
        ),
        (
            "a start from this build onto the readers' build",
            onto,
            [current, readers],
            no,
        ),
        (
            "a rollback from the readers' build onto this build",
            back,
            [readers, current],
            no,
        ),
    ] {
        let (mut gate, mut world) = (gate(), one_shard_each());
        let mut release = release(2, NEW);
        release.formats = vec![(OLD, sets[0]), (NEW, sets[1])];
        let outcome = tick(&mut gate, &mut world, vec![command(release)]);
        assert_eq!(outcome.decisions, [expected], "{what}");
        let admitted = outcome.admitted.len();
        assert_eq!(admitted, usize::from(expected == ok), "{what}");
    }
    for (what, command, sets, agent_first) in [
        ("onto the sealing build", onto, [current, sealing], true),
        (
            "back from the sealing build",
            back,
            [sealing, current],
            false,
        ),
    ] {
        let (mut gate, mut world) = (gate(), one_shard_each());
        let mut release = release(2, NEW);
        release.formats = vec![(OLD, sets[0]), (NEW, sets[1])];
        if agent_first {
            world.hosts.get_mut(&host(1)).unwrap().digest = Some(NEW);
        }
        let first = tick(&mut gate, &mut world, vec![command(release)]);
        assert_eq!(first.decisions, [Decision::Accepted], "{what}");
        let action = first.admitted[0];
        assert_eq!(action.host, host(1), "{what}");
        world.later(20);
        world.complete(&action);
        if !agent_first {
            world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD);
            tick(&mut gate, &mut world, Vec::new());
            assert!(
                gate.unreleased().any(|held| held.id == action.id),
                "{what}: the agent still seals the earlier digest"
            );
            world.later(1);
            world.renew(host(1));
        }
        tick(&mut gate, &mut world, Vec::new());
        let held = gate.unreleased().any(|held| held.id == action.id);
        assert_eq!((gate.halt(), held), (None, false), "{what}");
    }
}

fn one_shard_each() -> World {
    let mut world = solo();
    world.records.remove(&shard(5));
    world.entries.remove(&shard(5));
    world.states.remove(&shard(5));
    world
}

#[test]
fn a_rollback_whose_target_leaves_the_present_link_unread_is_refused_while_a_host_of_that_build_owns_two_shards()
 {
    let current = FormatSet::current();
    let link = current.versions(Family::Link).writes.0;
    let next = current.versions(Family::Link).reads.1 + 1;
    let both = (link, next);
    let sealing = with_row(
        current,
        Family::Link,
        Versions {
            reads: both,
            writes: (next, next),
        },
    );
    let bridge = with_row(
        current,
        Family::Link,
        Versions {
            reads: both,
            writes: (link, link),
        },
    );
    let stalled = Detail::Incompatible {
        host: host(1),
        digest: OLD,
        refusal: FormatRefusal::TargetReads(Family::Link),
    };
    let (ok, no) = (Decision::Accepted, Decision::Refused(Reason::Incompatible));
    let moved = |mut world: World| {
        world.hosts.get_mut(&host(1)).unwrap().digest = Some(NEW);
        world
    };
    for (what, world, sets, expected, detail) in [
        (
            "host 1 owns two shards",
            solo(),
            [sealing, current],
            no,
            Some(stalled),
        ),
        (
            "each host owns one shard",
            one_shard_each(),
            [sealing, current],
            ok,
            None,
        ),
        (
            "host 1 reports the target",
            moved(solo()),
            [sealing, current],
            ok,
            None,
        ),
        (
            "the target reads the present link",
            solo(),
            [sealing, bridge],
            ok,
            None,
        ),
    ] {
        let (mut gate, mut world) = (gate(), world);
        let mut release = release(2, NEW);
        release.formats = vec![(OLD, sets[0]), (NEW, sets[1])];
        let rollback = super::baseline::rollback_of(release);
        let outcome = tick(&mut gate, &mut world, vec![rollback]);
        assert_eq!(outcome.decisions, [expected], "{what}");
        assert_eq!(outcome.details, [detail], "{what}");
        let admitted = outcome.admitted.len();
        assert_eq!(admitted, usize::from(expected == ok), "{what}");
    }
}

#[test]
fn a_restart_is_admitted_beside_a_standby_that_reports_the_other_build_of_a_link_read_one_way() {
    let current = FormatSet::current();
    let link = current.versions(Family::Link).writes.0;
    let next = current.versions(Family::Link).reads.1 + 1;
    let later = Versions {
        reads: (link, next),
        writes: (next, next),
    };
    let sealing = with_row(current, Family::Link, later);
    let (onto, back): (Make, Make) = (|release| start(A, release), super::baseline::rollback_of);
    for (what, command, sets) in [
        ("a start onto the sealing build", onto, [current, sealing]),
        (
            "a rollback from the sealing build",
            back,
            [sealing, current],
        ),
    ] {
        let (mut gate, mut world) = (gate(), one_shard_each());
        world.hosts.get_mut(&host(3)).unwrap().digest = Some(NEW);
        let mut release = release(2, NEW);
        release.formats = vec![(OLD, sets[0]), (NEW, sets[1])];
        let outcome = tick(&mut gate, &mut world, vec![command(release)]);
        assert_eq!(outcome.decisions, [Decision::Accepted], "{what}");
        assert_eq!(
            admitted_pairs(&outcome),
            [(1, 1)],
            "{what}: host 3, the standby of shard 1, reports the target and host 1 the present build"
        );
    }
}

#[test]
fn a_restart_s_target_is_read_by_the_wave_s_command_where_the_install_s_format_check_is_unread() {
    let current = FormatSet::current();
    let link = current.versions(Family::Link).writes.0;
    let next = current.versions(Family::Link).reads.1 + 1;
    let later = Versions {
        reads: (link, next),
        writes: (next, next),
    };
    let sealing = with_row(current, Family::Link, later);
    let (onto, back): (Make, Make) = (|release| start(A, release), super::baseline::rollback_of);
    for (what, command, sets) in [
        ("a start from the sealing build", onto, [sealing, current]),
        (
            "a rollback onto the sealing build",
            back,
            [current, sealing],
        ),
    ] {
        let outcome = with_plant(Plant::ColdOnMismatch, || {
            let (mut gate, mut world) = (gate(), one_shard_each());
            let mut release = release(2, NEW);
            release.formats = vec![(OLD, sets[0]), (NEW, sets[1])];
            tick(&mut gate, &mut world, vec![command(release)])
        });
        assert_eq!(outcome.decisions, [Decision::Accepted], "{what}");
        let held = (State::Held, Some(Reason::Incompatible));
        assert_eq!((outcome.state, outcome.reason), held, "{what}");
        assert_eq!(outcome.admitted, [], "{what}");
    }
}

#[test]
fn an_installed_wave_reads_a_later_host_s_build_by_the_kind_of_the_command_that_installed_it() {
    const THIRD: [u8; 32] = [0x3C; 32];
    let current = FormatSet::current();
    let link = current.versions(Family::Link).writes.0;
    let next = current.versions(Family::Link).reads.1 + 1;
    let later = Versions {
        reads: (link, next),
        writes: (next, next),
    };
    let third = with_row(current, Family::Link, later);
    let (onto, back): (Make, Make) = (|release| start(A, release), super::baseline::rollback_of);
    for (what, command, halt) in [
        ("a start", onto, Some(Reason::Incompatible)),
        ("a rollback", back, None),
    ] {
        let (mut gate, mut world) = (gate(), one_shard_each());
        let mut release = release(2, NEW);
        release.formats.push((THIRD, third));
        let installed = tick(&mut gate, &mut world, vec![command(release)]);
        assert_eq!(installed.decisions, [Decision::Accepted], "{what}");
        world.later(1);
        world.hosts.get_mut(&host(4)).unwrap().digest = Some(THIRD);
        tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), halt, "{what}");
    }
}

#[test]
fn the_gate_refuses_a_wave_and_a_rollback_between_this_build_and_a_build_that_reads_through_version_2_alone()
 {
    let current = FormatSet::current();
    let (form_0, both_forms, reader) = checkpoint_builds(current);
    let (keyed, marked) = (keyed_build(current), marked_reader(current));
    let (ok, no) = (Decision::Accepted, Decision::Refused(Reason::Incompatible));
    let (onto, back): (Make, Make) = (|release| start(A, release), super::baseline::rollback_of);
    for (what, command, present, target, expected) in [
        (
            "onto this build over the reader of version 3",
            onto,
            marked,
            current,
            ok,
        ),
        (
            "back from this build to the reader of version 3",
            back,
            current,
            marked,
            ok,
        ),
        (
            "onto this build over the keyed build",
            onto,
            keyed,
            current,
            no,
        ),
        (
            "back from this build to the keyed build",
            back,
            current,
            keyed,
            no,
        ),
        (
            "onto this build over the keyed form's reader",
            onto,
            reader,
            current,
            no,
        ),
        (
            "back from this build to the keyed form's reader",
            back,
            current,
            reader,
            no,
        ),
        (
            "onto the keyed build over its reader",
            onto,
            reader,
            keyed,
            ok,
        ),
        (
            "back from the keyed build to its reader",
            back,
            keyed,
            reader,
            ok,
        ),
        (
            "onto this build over a reader of both forms",
            onto,
            both_forms,
            current,
            no,
        ),
        (
            "back from this build to a reader of both forms",
            back,
            current,
            both_forms,
            no,
        ),
        (
            "onto this build over a build of form 0",
            onto,
            form_0,
            current,
            no,
        ),
        (
            "back from this build to a build of form 0",
            back,
            current,
            form_0,
            no,
        ),
        (
            "a second rollback, from the reader to a reader of both forms",
            back,
            reader,
            both_forms,
            no,
        ),
        (
            "a second rollback, from the reader to a build of form 0",
            back,
            reader,
            form_0,
            no,
        ),
    ] {
        let outcome = sent(command, [present, target], None, false);
        assert_eq!(outcome.decisions, [expected], "{what}");
        assert_eq!(
            outcome.admitted.is_empty(),
            expected == no,
            "{what}: {:?}",
            outcome.admitted
        );
    }
}

#[test]
fn the_gate_starts_no_host_on_a_build_of_today_behind_this_build_where_it_cannot_read_a_host_s_build()
 {
    let current = FormatSet::current();
    let (_, today, reader) = checkpoint_builds(current);
    type Change = fn(&mut World, &mut Release);
    let (unread, unlisted) = (
        Decision::Refused(Reason::Incompatible),
        Decision::Refused(Reason::Digest),
    );
    let rows: [(&str, Change, Decision); 6] = [
        ("every host reports the floor", |_, _| {}, unread),
        (
            "a host is dark",
            |world, _| world.hosts.get_mut(&host(4)).unwrap().reported = false,
            unread,
        ),
        (
            "a report is stale",
            |world, _| world.hosts.get_mut(&host(4)).unwrap().fresh = false,
            unread,
        ),
        (
            "the floor's set is unknown",
            |_, release| release.formats.retain(|(listed, _)| *listed != OLD),
            unlisted,
        ),
        (
            "no host reports a build",
            |world, _| {
                world
                    .hosts
                    .values_mut()
                    .for_each(|hosted| hosted.digest = None)
            },
            Decision::Accepted,
        ),
        (
            "every report is stale",
            |world, _| {
                world
                    .hosts
                    .values_mut()
                    .for_each(|hosted| hosted.fresh = false)
            },
            Decision::Accepted,
        ),
    ];
    for (floor, set) in [("this build", current), ("its reader", reader)] {
        for (what, change, decision) in rows {
            let (mut gate, mut world) = (gate(), solo());
            let mut release = release(2, NEW);
            release.formats = vec![(OLD, set), (NEW, today)];
            change(&mut world, &mut release);
            let command = super::baseline::rollback_of(release);
            let outcome = tick(&mut gate, &mut world, vec![command]);
            assert_eq!(outcome.decisions, [decision], "{floor}: {what}");
            assert_eq!(outcome.admitted, [], "{floor}: {what}");
            if decision != Decision::Accepted {
                continue;
            }
            assert_eq!(
                (outcome.state, outcome.reason),
                (State::Held, Some(Reason::Stale)),
                "{floor}: {what}"
            );
            for hosted in world.hosts.values_mut() {
                (hosted.digest, hosted.fresh) = (Some(OLD), true);
            }
            world.later(20);
            let read = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(
                (read.state, read.reason),
                (State::Halted, Some(Reason::Incompatible)),
                "{floor}: {what}"
            );
            assert_eq!(read.admitted, [], "{floor}: {what}");
        }
    }
}

#[test]
fn the_gate_starts_no_host_on_this_build_beside_a_host_whose_build_it_cannot_hold_to_version_3() {
    const TODAY: [u8; 32] = [0x3C; 32];
    let current = FormatSet::current();
    let (_, today, _) = checkpoint_builds(current);
    let reader = marked_reader(current);
    type Change = fn(&mut World, &mut Release);
    type Row = (&'static str, Change, Decision, Option<(State, Reason)>);
    let held = Some((State::Held, Reason::Stale));
    let rows: [Row; 7] = [
        (
            "every host reports the reader of version 3",
            |_, _| {},
            Decision::Accepted,
            None,
        ),
        (
            "no host reports a build",
            |world, _| {
                world
                    .hosts
                    .values_mut()
                    .for_each(|hosted| hosted.digest = None)
            },
            Decision::Accepted,
            held,
        ),
        (
            "a host is dark",
            |world, _| world.hosts.get_mut(&host(4)).unwrap().reported = false,
            Decision::Accepted,
            held,
        ),
        (
            "a report is stale",
            |world, _| world.hosts.get_mut(&host(4)).unwrap().fresh = false,
            Decision::Accepted,
            held,
        ),
        (
            "a stale report names a build of today",
            |world, _| {
                let hosted = world.hosts.get_mut(&host(4)).unwrap();
                (hosted.fresh, hosted.digest) = (false, Some(TODAY));
            },
            Decision::Accepted,
            held,
        ),
        (
            "a build's set is unknown",
            |world, release| {
                world.hosts.get_mut(&host(4)).unwrap().digest = Some(TODAY);
                release.formats.retain(|(listed, _)| *listed != TODAY);
            },
            Decision::Refused(Reason::Digest),
            None,
        ),
        (
            "a host that holds a returned volume reports a build of today",
            |world, _| world.hosts.get_mut(&host(4)).unwrap().digest = Some(TODAY),
            Decision::Refused(Reason::Incompatible),
            None,
        ),
    ];
    for (what, change, decision, held) in rows {
        let (mut gate, mut world) = (gate(), solo());
        let mut release = release(2, NEW);
        release.formats = vec![(OLD, reader), (NEW, current), (TODAY, today)];
        change(&mut world, &mut release);
        let outcome = tick(&mut gate, &mut world, vec![start(A, release)]);
        assert_eq!(outcome.decisions, [decision], "{what}");
        let through = decision == Decision::Accepted && held.is_none();
        assert_eq!(outcome.admitted.is_empty(), !through, "{what}");
        if let Some((state, reason)) = held {
            assert_eq!(
                (outcome.state, outcome.reason),
                (state, Some(reason)),
                "{what}"
            );
        }
    }
}

#[test]
fn a_build_of_today_that_reports_behind_the_start_of_this_build_halts_the_wave_with_no_further_restart()
 {
    const TODAY: [u8; 32] = [0x3C; 32];
    let current = FormatSet::current();
    let (_, today, _) = checkpoint_builds(current);
    let reader = marked_reader(current);
    let (mut gate, mut world) = (gate(), solo());
    world.hosts.get_mut(&host(4)).unwrap().reported = false;
    let mut release = release(2, NEW);
    release.formats = vec![(OLD, reader), (NEW, current), (TODAY, today)];
    let held = tick(&mut gate, &mut world, vec![start(A, release)]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::Stale))
    );
    assert_eq!(held.admitted, []);
    let returned = world.hosts.get_mut(&host(4)).unwrap();
    (returned.reported, returned.digest) = (true, Some(TODAY));
    world.later(20);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::Incompatible))
    );
    assert_eq!(halted.admitted, []);
    assert_eq!(gate.halt(), Some(Reason::Incompatible));
}

#[test]
fn each_row_of_the_format_table_holds_its_codec_s_version() {
    use crate::failover::{detect, planned, records, report};
    let one = |version: u32| (version, version);
    let expected: [(Family, (u32, u32)); Family::COUNT - 6] = [
        (
            Family::ShardRecord,
            (
                u32::from(records::SHARD_VERSION),
                u32::from(records::WIDE_SINGLE_REACH_VERSION),
            ),
        ),
        (
            Family::VolumeRecord,
            (
                u32::from(records::VOLUME_VERSION),
                u32::from(records::LIMITS_VERSION),
            ),
        ),
        (Family::CoveragePage, one(records::PAGE_VERSION.into())),
        (
            Family::Census,
            one(crate::failover::standbys::CENSUS_VERSION.into()),
        ),
        (
            Family::Receipt,
            one(crate::failover::loss::RECEIPT_VERSION.into()),
        ),
        (Family::HostRecord, one(crate::failover::record::VERSION)),
        (
            Family::Activation,
            one(crate::storage::activation::VERSION.into()),
        ),
        (
            Family::RecordHeader,
            one(crate::storage::RECORD_HEADER_VERSION),
        ),
        (
            Family::RecoveryBlock,
            one(crate::storage::RECOVERY_BLOCK_VERSION.into()),
        ),
        (
            Family::CheckpointUnit,
            (
                crate::storage::CHECKPOINT_WRITTEN_VERSION,
                (crate::storage::CHECKPOINT_WRITTEN_VERSION)
                    .max(crate::storage::CHECKPOINT_KEPT_VERSION),
            ),
        ),
        (
            Family::Watermark,
            one(crate::storage::store::WATERMARK_FORMAT.into()),
        ),
        (
            Family::Assignment,
            one(crate::failover::assignment::VERSION),
        ),
        (Family::Frame, one(crate::net::VERSION.into())),
        (
            Family::ClockContract,
            one(crate::storage::portable::CONTRACT_VERSION.into()),
        ),
        (Family::Mappings, one(crate::bind::MAPPINGS_VERSION)),
        (Family::Link, one(crate::host::link::VERSION.into())),
        (Family::Report, one(report::SCHEMA.into())),
        (Family::Request, one(planned::SCHEMA.into())),
        (Family::Heartbeat, one(detect::beat::VERSION.into())),
        (Family::Probe, one(detect::probe::VERSION.into())),
    ];
    let current = FormatSet::current();
    let wide = |(low, high): (u16, u16)| (low.into(), high.into());
    for (at, (family, range)) in expected.into_iter().enumerate() {
        assert_eq!(Family::ALL[at], family);
        let versions = current.versions(family);
        let reads = match family {
            Family::ShardRecord => (range.0, records::ACCOUNT_VERSION.into()),
            Family::CoveragePage => (records::PREFIX_PAGE_VERSION.into(), range.1),
            Family::RecoveryBlock => (range.0, crate::storage::RECOVERY_SEALED_VERSION.into()),
            Family::Receipt => (range.0, crate::failover::loss::RECEIPT_CAUSE_VERSION.into()),
            Family::RecordHeader => (range.0, 4),
            Family::CheckpointUnit => (0, 4),
            Family::Watermark => wide(crate::storage::store::WATERMARK_READS),
            Family::Link => wide(crate::host::link::READS),
            Family::Report => wide(report::READS),
            Family::Mappings => crate::bind::MAPPINGS_READS,
            _ => range,
        };
        let range = match family {
            Family::RecoveryBlock => reads,
            _ => range,
        };
        assert_eq!(
            (versions.reads, versions.writes),
            (reads, range),
            "{family:?}"
        );
    }
}

#[test]
fn a_build_one_version_ahead_in_any_one_family_is_incompatible_in_both_directions() {
    let current = FormatSet::current();
    let open = |family: &Family| *family == Family::AttachmentEra || family.loop_rule();
    let versioned = (Family::ALL.into_iter()).filter(|family| !open(family));
    for family in versioned {
        let mut rows = Family::ALL.map(|at| current.versions(at));
        let row = &mut rows[family.position()];
        let next = row.reads.1 + 1;
        *row = Versions {
            reads: (row.reads.0, next),
            writes: (next, next),
        };
        let ahead = FormatSet::new(rows).unwrap();
        let (onto, back) = match family {
            Family::Link => (Ok(()), Ok(())),
            _ => (
                Err(FormatRefusal::PresentReads(family)),
                Err(FormatRefusal::TargetReads(family)),
            ),
        };
        let (unread, unwritten) = (
            FormatRefusal::PresentReads(family),
            FormatRefusal::TargetReads(family),
        );
        for (present, target, rollback, expected, what) in [
            (&current, &ahead, false, onto, "a start onto it"),
            (&ahead, &current, true, back, "a rollback from it"),
            (&current, &ahead, true, Err(unread), "a rollback onto it"),
            (&ahead, &current, false, Err(unwritten), "a start from it"),
        ] {
            let decided = compatible(present, target, rollback);
            assert_eq!(decided, expected, "{family:?}: {what}");
        }
    }
    let with_shard = |reads, writes| {
        let mut rows = Family::ALL.map(|at| current.versions(at));
        rows[Family::ShardRecord.position()] = Versions { reads, writes };
        FormatSet::new(rows).unwrap()
    };
    let writer = with_shard((2, 7), (7, 7));
    assert_eq!(compatible(&current, &writer, false), Ok(()));
    assert_eq!(compatible(&writer, &current, false), Ok(()));
    let behind = with_shard((2, 4), (4, 4));
    assert_eq!(
        compatible(&current, &behind, false),
        Err(FormatRefusal::TargetReads(Family::ShardRecord)),
        "a target whose shard reads end at 4 beside this build's writes of 5 to 7"
    );
    assert_eq!(
        compatible(&behind, &current, false),
        Err(FormatRefusal::PresentReads(Family::ShardRecord)),
        "this build as the target beside a build whose shard reads end at 4"
    );
}

#[test]
fn a_build_that_reads_shard_formats_2_to_3_is_refused_beside_this_build() {
    let current = FormatSet::current();
    let (before, reader) = shard_readers();
    let unread = Family::ShardRecord;
    let cases = [
        (
            "this build over a build that reads formats 2 to 3",
            before,
            current,
            Err(FormatRefusal::PresentReads(unread)),
        ),
        (
            "this build rolled back to a build that reads formats 2 to 3",
            current,
            before,
            Err(FormatRefusal::TargetReads(unread)),
        ),
        ("this build over the reader", reader, current, Ok(())),
        (
            "this build rolled back to the reader",
            current,
            reader,
            Ok(()),
        ),
    ];
    for (id, (what, present, target, expected)) in cases.into_iter().enumerate() {
        assert_eq!(compatible(&present, &target, false), expected, "{what}");
        let mut world = solo();
        let mut gate = gate();
        let mut release = release(id as u64 + 2, NEW);
        release.formats = vec![(OLD, present), (NEW, target)];
        let command = Command::Rollback {
            order: mint(),
            authorization: Authorization {
                wave: Wave {
                    zone: ZONE,
                    color: A,
                },
                target: NEW,
                until_us: u64::MAX,
            },
            release,
        };
        let outcome = tick(&mut gate, &mut world, vec![command]);
        let decision = match expected {
            Ok(()) => Decision::Accepted,
            Err(_) => Decision::Refused(Reason::Incompatible),
        };
        assert_eq!(outcome.decisions, [decision], "{what}");
        assert_eq!(outcome.admitted.is_empty(), expected.is_err(), "{what}");
    }
}

/// `Gate::deliverable` checks the reported build against the release target using the observation supplied at
/// delivery time. Host 2's reported digest changes after the gate's last tick, so `gate.halt()` stays `None`.
#[test]
fn a_delivery_on_a_view_no_tick_read_is_refused_for_a_build_the_target_s_shard_writes_exclude() {
    const BEFORE: [u8; 32] = [0x3C; 32];
    const READER: [u8; 32] = [0x4A; 32];
    const SHORT: [u8; 32] = [0x6D; 32];
    const UNLISTED: [u8; 32] = [0x5B; 32];
    let current = FormatSet::current();
    assert_eq!(current.versions(Family::ShardRecord).writes, (2, 7));
    let (before, reader) = shard_readers();
    let reads_to_6 = Versions {
        reads: (2, 6),
        writes: (2, 3),
    };
    let short = with_row(current, Family::ShardRecord, reads_to_6);
    let cases = [
        ("reads formats 2 to 3", BEFORE, Err(Reason::Incompatible)),
        ("reads formats 2 to 6", SHORT, Err(Reason::Incompatible)),
        ("reads formats 2 to 7", READER, Ok(())),
        ("has no listed set", UNLISTED, Err(Reason::Digest)),
    ];
    for (what, digest, expected) in cases {
        let mut world = solo();
        let mut gate = gate();
        let mut release = release(1, NEW);
        release.formats.push((BEFORE, before));
        release.formats.push((SHORT, short));
        release.formats.push((READER, reader));
        let first = tick(&mut gate, &mut world, vec![start(A, release)]);
        assert_eq!(admitted_pairs(&first), [(1, 1)], "{what}");
        let restart = first.admitted[0].id;
        assert_eq!(gate.deliverable(restart, &world.observation()), Ok(()));
        world.hosts.get_mut(&host(2)).unwrap().digest = Some(digest);
        let unticked = gate.deliverable(restart, &world.observation());
        assert_eq!(unticked, expected, "{what}");
        assert_eq!(gate.halt(), None, "{what}");
    }
}

/// `FormatSet::current` includes format 4 in the `ShardRecord` write range because `bump_bound` preserves it.
#[test]
fn an_owner_s_bump_of_a_stored_format_4_shard_writes_format_4_inside_the_declared_write_range() {
    use crate::failover::attachments::InstanceId;
    use crate::failover::records::{Execution, Reach, Record, TenureBinding};
    use crate::storage::store::Key;
    use crate::storage::store_tests::{client, planted, record};
    let declared = FormatSet::current().versions(Family::ShardRecord).writes;
    let version = |bytes: &[u8]| u32::from(u16::from_be_bytes([bytes[4], bytes[5]]));
    for reach in [Reach::Instance, Reach::Attached] {
        let stored = ShardRecord {
            reach,
            spare: None,
            standby: None,
            attempts: 2,
            ..record()
        };
        assert!(
            !stored.creatable(),
            "{reach:?}: a create writes no such record at generation 3, so the case plants it"
        );
        let store = planted(&stored);
        let key = Key::Shard(stored.shard);
        let bytes = |store: &crate::storage::store::sim::Shared| {
            let item = store.0.borrow().current(&key).cloned().unwrap();
            item.value
        };
        assert_eq!(version(&bytes(&store)), 4, "{reach:?}");
        let mut owner = client(&store);
        let read = owner.read::<ShardRecord>(key).unwrap();
        let binding = TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(*b"incarnat"),
        };
        let bumped = owner.bump_bound(&read, binding).unwrap();
        assert_eq!(bumped.attempt(), 2, "{reach:?}");
        let written = bytes(&store);
        let committed = ShardRecord::decode(&written).unwrap();
        assert_eq!((committed.attempts, committed.reach), (3, reach));
        let format = version(&written);
        assert_eq!(format, 4, "{reach:?}");
        assert!(
            (declared.0..=declared.1).contains(&format),
            "{reach:?}: the bump wrote format {format} outside the declared writes {declared:?}"
        );
    }
}

#[test]
fn a_target_whose_attachment_era_floor_lies_above_a_present_build_s_era_is_incompatible() {
    use crate::failover::records::{ERA, MIN_ERA};
    let current = FormatSet::current();
    assert_eq!(Family::ALL[Family::COUNT - 6], Family::AttachmentEra);
    let era = current.versions(Family::AttachmentEra);
    assert_eq!((era.reads, era.writes), ((MIN_ERA, u32::MAX), (ERA, ERA)));
    let with_era = |floor: u32, era: u32| {
        let mut rows = Family::ALL.map(|family| current.versions(family));
        rows[Family::AttachmentEra.position()] = Versions {
            reads: (floor, u32::MAX),
            writes: (era, era),
        };
        FormatSet::new(rows).unwrap()
    };
    let raised = with_era(ERA + 1, ERA + 1);
    assert_eq!(
        compatible(&current, &raised, false),
        Err(FormatRefusal::TargetReads(Family::AttachmentEra)),
        "the target refuses to decode the events the present build writes"
    );
    assert_eq!(
        compatible(&raised, &current, false),
        Err(FormatRefusal::PresentReads(Family::AttachmentEra))
    );
    let later = with_era(MIN_ERA, ERA + 1);
    assert_eq!(
        (
            compatible(&current, &later, false),
            compatible(&later, &current, false)
        ),
        (Ok(()), Ok(())),
        "a later era over the same floor is no format change"
    );
}

fn grading_failures() -> Vec<&'static str> {
    type Spoil = fn(&mut World);
    let cases: [Spoil; 5] = [
        |world| world.hosts.get_mut(&host(1)).unwrap().reported = false,
        |world| world.hosts.get_mut(&host(1)).unwrap().fresh = false,
        |world| world.entry(1).served = Some(0),
        |world| world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD),
        |world| {
            let record = world.records[&shard(1)];
            let old = ShardRecord {
                attempts: record.attempts - 1,
                ..record
            };
            world.entries.insert(shard(1), serving_entry(&old));
        },
    ];
    let mut failures = Vec::new();
    for spoil in cases {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        world.later(20);
        world.complete(&first.admitted[0]);
        spoil(&mut world);
        tick(&mut gate, &mut world, Vec::new());
        let graded = first.admitted[0].id;
        let released = gate.unreleased().all(|action| action.id != graded);
        if released && !failures.contains(&HEALTHY) {
            failures.push(HEALTHY);
        }
    }
    failures
}

#[test]
fn missing_stale_and_zero_work_evidence_free_no_slot() {
    assert_eq!(grading_failures(), Vec::<&str>::new());
}

#[test]
fn control_missing_report_is_healthy_fails_the_grading_scenario() {
    let failures = with_plant(Plant::MissingReportIsHealthy, grading_failures);
    assert_eq!(
        failures,
        ["an action was verified without fresh evidence of its new tenure"]
    );
}

#[test]
fn a_committed_transfer_keeps_its_slot_until_a_standby_is_enrolled_again() {
    let mut world = World::new();
    let mut gate = gate();
    let record = world.records[&shard(1)];
    let handoff = Command::Handoff {
        id: operation(7),
        shard: shard(1),
        generation: record.generation,
        attempts: record.attempts,
    };
    let first = tick(&mut gate, &mut world, vec![handoff]);
    let action = first.admitted[0];
    assert_eq!(action.kind, ActionKind::Transfer { target: host(3) });
    world.later(20);
    world.complete(&action);
    world.records.get_mut(&shard(1)).unwrap().standby = None;
    world.states.insert(shard(1), (enrolling(2), None));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 1);
    world.later(20);
    world.records.get_mut(&shard(1)).unwrap().standby = Some(host(2));
    world.states.insert(shard(1), (ShardState::Protected, None));
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
}

#[test]
fn each_admission_clause_refuses_alone_and_its_hold_clears_with_no_operator_action() {
    type Spoil = fn(&mut World);
    let cases: [(&str, Spoil, State, Reason); 22] = [
        (
            "standby enrolling",
            |world| {
                world.states.insert(shard(1), (enrolling(3), None));
            },
            State::Held,
            Reason::Enrolling,
        ),
        (
            "no standby",
            |world| {
                world.records.get_mut(&shard(1)).unwrap().standby = None;
                let state = (ShardState::NoCandidate, Some(Blocker::Headroom));
                world.states.insert(shard(1), state);
            },
            State::Held,
            Reason::NoStandby,
        ),
        (
            "standby stale",
            |world| world.hosts.get_mut(&host(3)).unwrap().fresh = false,
            State::Held,
            Reason::Stale,
        ),
        (
            "headroom unknown",
            |world| world.hosts.get_mut(&host(3)).unwrap().recovery = Gauge::Unavailable,
            State::Held,
            Reason::Headroom,
        ),
        (
            "headroom full",
            |world| world.hosts.get_mut(&host(3)).unwrap().recovery = Gauge::known(1, 1),
            State::Held,
            Reason::Headroom,
        ),
        (
            "standby color",
            |world| world.hosts.get_mut(&host(3)).unwrap().placement = placed(3, A),
            State::Held,
            Reason::Placement,
        ),
        (
            "standby partition",
            |world| world.hosts.get_mut(&host(3)).unwrap().placement = placed(1, B),
            State::Held,
            Reason::Placement,
        ),
        (
            "stood-by owner not serving",
            |world| world.entry(3).serving = Some(Serving::Withdrawn),
            State::Held,
            Reason::OwnerNotServing,
        ),
        (
            "stood-by owner serving under the phase parked",
            |world| world.entry(3).phase = Some(Phase::Parked),
            State::Held,
            Reason::OwnerNotServing,
        ),
        (
            "stood-by owner serving under the phase held",
            |world| world.entry(3).phase = Some(Phase::Held),
            State::Held,
            Reason::OwnerNotServing,
        ),
        (
            "stood-by owner rolling",
            |world| world.entry(3).roll_due = Some(true),
            State::Held,
            Reason::Roll,
        ),
        (
            "another host in the restart that a request asked for",
            |world| {
                world.entry(2).roll_active = Some(true);
                world.entry(2).exit = exit(operation(9), ExitStatus::Exited);
            },
            State::Verifying,
            Reason::HostCap,
        ),
        (
            "own report stale",
            |world| world.hosts.get_mut(&host(1)).unwrap().fresh = false,
            State::Held,
            Reason::Stale,
        ),
        (
            "own shard not serving",
            |world| world.entry(1).serving = Some(Serving::Recovering),
            State::Held,
            Reason::OwnerNotServing,
        ),
        (
            "own host unhealthy",
            |world| world.unhealthy.push(host(1)),
            State::Held,
            Reason::HostUnhealthy,
        ),
        (
            "own shard serving under the phase parked",
            |world| world.entry(1).phase = Some(Phase::Parked),
            State::Held,
            Reason::OwnerNotServing,
        ),
        (
            "another host in flight",
            |world| world.entry(2).exit = exit(operation(9), ExitStatus::Received),
            State::Verifying,
            Reason::HostCap,
        ),
        (
            "store unread",
            |world| world.inputs.store = false,
            State::Held,
            Reason::Store,
        ),
        (
            "listings unread",
            |world| world.inputs.control_plane = false,
            State::Held,
            Reason::ControlPlane,
        ),
        (
            "hosts held",
            |world| world.inputs.hosts = true,
            State::Held,
            Reason::Hosts,
        ),
        (
            "loop warming",
            |world| world.inputs.warming = true,
            State::Held,
            Reason::Rebuilding,
        ),
        (
            "designation this tick",
            |world| world.inputs.designating = true,
            State::Held,
            Reason::Enrolling,
        ),
    ];
    for (name, spoil, state, reason) in cases {
        let mut world = solo();
        let mut gate = gate();
        spoil(&mut world);
        let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(held.decisions, [Decision::Accepted], "{name}");
        assert_eq!((held.state, held.reason), (state, Some(reason)), "{name}");
        assert_eq!(held.admitted, [], "{name}");
        let mut clean = solo();
        clean.now_us = world.now_us + 20;
        let cleared = tick(&mut gate, &mut clean, Vec::new());
        assert_eq!(admitted_pairs(&cleared), [(1, 1)], "{name}");
    }
}

#[test]
fn an_expired_authorization_holds_and_a_hold_past_its_bound_raises_the_alarm() {
    let mut world = solo();
    let mut gate = gate();
    let command = Command::Start {
        order: mint(),
        authorization: Authorization {
            wave: Wave {
                zone: ZONE,
                color: A,
            },
            target: NEW,
            until_us: world.now_us + 1,
        },
        release: release(1, NEW),
    };
    world.inputs.store = false;
    tick(&mut gate, &mut world, vec![command]);
    world.inputs.store = true;
    world.later(10);
    let expired = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (expired.state, expired.reason),
        (State::Held, Some(Reason::Authorization))
    );
    assert!(!expired.hold_alarm);
    world.later(5_000);
    let late = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((late.state, late.hold_alarm), (State::Held, true));
    world.later(1);
    let renewed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(renewed.decisions, [Decision::Accepted]);
    assert_eq!(
        (renewed.state, renewed.hold_alarm, admitted_pairs(&renewed)),
        (State::Admitting, false, vec![(1, 1)])
    );
}

#[test]
fn the_spacing_bound_delays_a_host_s_next_shard() {
    let mut world = solo();
    let mut gate = Gate::new(Bounds::new(1, 1, 10, 10_000, 5_000, 100, 1_000, u64::MAX).unwrap());
    gate.rebuild([], [], None, 0).unwrap();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    world.later(20);
    world.complete(&first.admitted[0]);
    let spaced = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (spaced.state, spaced.reason),
        (State::Verifying, Some(Reason::Spacing))
    );
    world.later(1_000);
    let next = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&next), [(1, 5)]);
}

#[test]
fn each_halt_input_latches_until_a_resume_that_finds_it_cleared() {
    type Spoil = fn(&mut World, &Action);
    let cases: [(&str, Spoil, Reason, bool); 14] = [
        (
            "restart refused",
            |world, _| world.entry(1).recovery.outcome = Some(RecoveryOutcome::Refused),
            Reason::RestartRefused,
            true,
        ),
        (
            "recorded holder hold",
            |world, _| {
                let state = (ShardState::Protected, Some(Blocker::RecordedHolderHold));
                world.states.insert(shard(1), state);
            },
            Reason::RestartRefused,
            true,
        ),
        (
            "retirement request",
            |world, _| {
                let state = (
                    ShardState::RetirementRequested,
                    Some(Blocker::RetirementRequested),
                );
                world.states.insert(shard(1), state);
            },
            Reason::RestartRefused,
            true,
        ),
        (
            "unplanned takeover",
            |world, _| world.records.get_mut(&shard(2)).unwrap().owner = host(4),
            Reason::Takeover,
            false,
        ),
        (
            "unplanned withdrawal at the target",
            |world, _| {
                world.renew(host(3));
                world.entry(3).withdrawal = Some(Withdrawal::Conflict);
            },
            Reason::Withdrawal,
            true,
        ),
        (
            "damaged load",
            |world, action| {
                world.complete(action);
                world.entry(1).retention = damaged();
            },
            Reason::LoadDamage,
            true,
        ),
        (
            "unknown digest",
            |world, _| world.hosts.get_mut(&host(4)).unwrap().digest = Some([0x77; 32]),
            Reason::Digest,
            true,
        ),
        (
            "store regression",
            |world, _| world.inputs.store_alarm = true,
            Reason::StoreRegression,
            true,
        ),
        (
            "held replacement",
            |world, _| {
                let state = (ShardState::ReplacementHeld, Some(Blocker::CorrelatedHold));
                world.states.insert(shard(2), state);
            },
            Reason::ReplacementHeld,
            true,
        ),
        (
            "device hold",
            |world, _| {
                let state = (ShardState::Protected, Some(Blocker::DeviceFailureHold));
                world.states.insert(shard(1), state);
            },
            Reason::RestartRefused,
            true,
        ),
        (
            "progress unverified",
            |world, _| world.later(10_001),
            Reason::ProgressUnverified,
            true,
        ),
        (
            "held recovery",
            |world, _| world.entry(1).hold = Some(crate::failover::report::Hold::Held),
            Reason::RestartRefused,
            true,
        ),
        (
            "held replacement state",
            |world, _| {
                world
                    .states
                    .insert(shard(2), (ShardState::ReplacementHeld, None));
            },
            Reason::ReplacementHeld,
            true,
        ),
        (
            "correlated hold blocker",
            |world, _| {
                let state = (ShardState::NoCandidate, Some(Blocker::CorrelatedHold));
                world.states.insert(shard(2), state);
            },
            Reason::ReplacementHeld,
            true,
        ),
    ];
    for (name, spoil, reason, persists) in cases {
        let mut world = solo();
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let action = first.admitted[0];
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        let mut spoiled = world.clone();
        spoil(&mut spoiled, &action);
        let halted = tick(&mut gate, &mut spoiled, Vec::new());
        assert_eq!(
            (halted.state, halted.reason),
            (State::Halted, Some(reason)),
            "{name}"
        );
        assert_eq!(gate.halt(), Some(reason), "{name}");
        let standing = tick(&mut gate, &mut spoiled, vec![resumption()]);
        let expected = (State::Halted, Some(reason));
        let read = (standing.state, standing.reason);
        assert_eq!(read == expected, persists, "{name}: {read:?}");
        if !persists {
            continue;
        }
        let mut clean = solo();
        clean.now_us = spoiled.now_us + 1;
        clean.complete(&action);
        let latched = tick(&mut gate, &mut clean, Vec::new());
        assert_eq!(latched.state, State::Halted, "{name}");
        let resumed = tick(&mut gate, &mut clean, vec![resumption()]);
        assert_ne!(resumed.state, State::Halted, "{name}");
    }
}

#[test]
fn an_action_that_resumes_in_place_is_retried_once_after_its_backoff_and_halts_on_a_second_resume()
{
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::Resumed))
    );
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    let retry = retried.admitted[0];
    assert_eq!(
        (retry.retry, retry.shard, retry.host),
        (1, action.shard, action.host)
    );
    assert_ne!(retry.id, action.id);
    assert_eq!(gate.unreleased().count(), 1);
    world.later(1);
    world.entry(1).exit = exit(retry.id, resumed());
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason),
        (State::Halted, Some(Reason::ResumedTwice))
    );
}

#[test]
fn a_replayed_or_concurrent_command_for_one_action_admits_one_action() {
    let mut world = World::new();
    let mut gate = gate();
    let record = world.records[&shard(2)];
    let handoff = Command::Handoff {
        id: operation(7),
        shard: shard(2),
        generation: record.generation,
        attempts: record.attempts,
    };
    let first = tick(
        &mut gate,
        &mut world,
        vec![handoff.clone(), handoff.clone()],
    );
    world.later(5);
    let lost_reply = tick(&mut gate, &mut world, vec![handoff]);
    let mut decisions = first.decisions;
    decisions.extend(lost_reply.decisions);
    let action = first.admitted[0];
    assert_eq!(decisions, [Decision::Admitted(action); 3]);
    assert_eq!(first.admitted.len() + lost_reply.admitted.len(), 1);
    let mut world = solo();
    let mut waved = super::gate();
    let installed = start(A, release(1, NEW));
    let starts = vec![installed.clone(), installed.clone()];
    let repeated = tick(&mut waved, &mut world, starts);
    world.later(1);
    let again = tick(&mut waved, &mut world, vec![installed]);
    assert_eq!(repeated.decisions, [Decision::Accepted, Decision::Accepted]);
    assert_eq!(again.decisions, [Decision::Accepted]);
    assert_eq!(repeated.admitted.len() + again.admitted.len(), 1);
}

#[test]
fn a_restarted_gate_admits_nothing_before_its_rebuild_and_counts_the_same_flight_after() {
    let mut world = solo();
    let mut first = gate();
    let admitted = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]);
    let log = admitted.admitted.clone();
    let mut restarted = Gate::new(bounds());
    world.later(1);
    let waiting = tick(&mut restarted, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(waiting.decisions, [Decision::Refused(Reason::Rebuilding)]);
    assert_eq!(
        (waiting.state, waiting.reason),
        (State::Held, Some(Reason::Rebuilding))
    );
    assert_eq!(waiting.admitted, []);
    restarted
        .rebuild(log.clone(), [], None, world.now_us)
        .unwrap();
    let observation = world.observation();
    assert_eq!(restarted.flight(&observation), first.flight(&observation));
    let restored = log.iter().map(|row| Action {
        admitted_us: world.now_us,
        ..*row
    });
    let unreleased: Vec<Action> = restarted.unreleased().copied().collect();
    assert_eq!(unreleased, restored.collect::<Vec<_>>());
}

#[test]
fn a_reported_exit_the_gate_never_admitted_counts_its_host_in_flight() {
    let mut world = solo();
    world.entry(2).exit = exit(operation(9), ExitStatus::Withdrawn);
    let mut gate = gate();
    let outcome = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (outcome.state, outcome.reason),
        (State::Verifying, Some(Reason::HostCap))
    );
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).hosts, [host(2)]);
}

/// Host 2's reported `Draining` exit on shard 6 places the owner in flight. Host 1 is its standby. The view lists
/// shard 6 exactly when `listed` is true.
fn owner_in_flight(listed: bool) -> (Gate, World) {
    let mut world = solo();
    world.put(sixth(2, 1));
    world.entry(6).exit = exit(operation(9), ExitStatus::Draining);
    world.inputs.inventory = false;
    if !listed {
        world.omitted.push(shard(6));
    }
    let gate = gate_with(2, 2);
    {
        let observation = world.observation();
        assert_eq!(gate.flight(&observation).hosts, [host(2)]);
    }
    (gate, world)
}

/// The pair check uses shard 6's listed record to link standby host 1 to its in-flight owner, host 2. When the view
/// omits shard 6, the gate holds host 1's restart with `Reason::Inventory` and refuses the transfer of shard 3 onto
/// host 1 with the same reason.
fn refused_beside_the_owner_in_flight(listed: bool, reason: Reason) {
    let (mut gate, mut world) = owner_in_flight(listed);
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(restart.decisions, [Decision::Accepted]);
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(reason), Vec::new())
    );
    let (mut gate, mut world) = owner_in_flight(listed);
    let command = handoff(&world, 3, 1);
    let transfer = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        (transfer.decisions, transfer.admitted),
        (vec![Decision::Refused(reason)], Vec::new())
    );
}

#[test]
fn the_standby_of_an_omitted_shard_beside_its_owner_in_flight_is_refused_inventory() {
    refused_beside_the_owner_in_flight(false, Reason::Inventory);
}

#[test]
fn the_standby_of_a_listed_shard_beside_its_owner_in_flight_is_refused_by_the_pair_check() {
    refused_beside_the_owner_in_flight(true, Reason::OwnerInFlight);
}

/// Under `OmittedUnread`, host 1's restart beside shard 6's owner in flight is admitted, and [`judged`] reports the
/// owner and the standby in flight together.
#[test]
fn control_omitted_unread_fails_the_omitted_exclusion_scenario() {
    let (mut gate, mut world) = owner_in_flight(false);
    let restart = with_plant(Plant::OmittedUnread, || {
        tick(&mut gate, &mut world, vec![start(A, release(1, NEW))])
    });
    assert_eq!(admitted_pairs(&restart), [(1, 1)]);
    let mut failures = Vec::new();
    judged(&gate, &mut world, 2, &mut failures);
    assert_eq!(
        failures,
        ["an admission put a shard's owner host and standby host in flight together"]
    );
}

#[test]
fn a_restart_of_the_owner_of_an_omitted_shard_is_refused_inventory() {
    let mut world = solo();
    world.put(shard_record(6, 1, Some(3)));
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    let mut gate = gate_with(2, 2);
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
}

/// The final entry of a hold on a collided or metadata-failed load names its pair under a shard the view omits,
/// as every entry that may hold a role does. Host 1's report holds the one entry of shard 6, which the view omits
/// and whose record names no standby: the agent seals one entry a volume, so the hold's final entry stands in the
/// place of the entry its process reported before. A serving entry, an unloadable hold's final entry and the
/// hold's entry with no refusal each hold the host's restart `Inventory`, where a report with no entry of the
/// shard lets the gate admit it.
#[test]
fn a_held_load_s_entry_with_no_refusal_names_its_pair_under_an_omitted_shard() {
    use crate::failover::report::Metadata;
    use crate::failover::report::tests::{held_unloadable, held_unrefused};
    let restarted = |change: &dyn Fn(&mut World)| {
        let mut world = solo();
        world.put(shard_record(6, 1, None));
        world.inputs.inventory = false;
        world.omitted.push(shard(6));
        change(&mut world);
        let mut gate = gate_with(2, 2);
        let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        (restart.state, restart.reason, admitted_pairs(&restart))
    };
    let held = (State::Held, Some(Reason::Inventory), Vec::new());
    assert_eq!(restarted(&|_| {}), held, "a serving entry");
    let unloadable = |world: &mut World| {
        let serving = *world.entry(6);
        *world.entry(6) = held_unloadable(&serving);
    };
    assert_eq!(restarted(&unloadable), held, "an unloadable hold's entry");
    let absent = restarted(&|world| world.unreported.push(shard(6)));
    assert_eq!(absent.2, [(1, 1)], "no entry of the shard");
    for ending in [Metadata::Collided, Metadata::MetadataFailed] {
        let unrefused = |world: &mut World| {
            let serving = *world.entry(6);
            *world.entry(6) = held_unrefused(&serving, ending);
        };
        assert_eq!(restarted(&unrefused), held, "{ending:?}");
    }
}

#[test]
fn a_transfer_by_the_owner_of_an_omitted_shard_is_refused_inventory() {
    let mut world = World::new();
    world.put(shard_record(6, 2, Some(3)));
    world.inputs.inventory = false;
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 2, 1);
    world.omitted.push(shard(6));
    let refused = tick(&mut gate, &mut world, vec![command.clone()]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Inventory)]);
    world.omitted.clear();
    let admitted = tick(&mut gate, &mut world, vec![command]);
    assert!(
        matches!(admitted.decisions[..], [Decision::Admitted(_)]),
        "{:?}",
        admitted.decisions
    );
    assert_eq!(admitted_pairs(&admitted), [(2, 2)]);
}

#[test]
fn an_earlier_refusal_of_a_host_reporting_an_omitted_shard_stands_ahead_of_inventory() {
    type Spoil = fn(&mut World);
    let cases: [(Spoil, Reason); 3] = [
        (|_| {}, Reason::Inventory),
        (
            |world| world.entry(1).serving = Some(Serving::Recovering),
            Reason::OwnerNotServing,
        ),
        (
            |world| world.hosts.get_mut(&host(3)).unwrap().recovery = Gauge::known(1, 1),
            Reason::Headroom,
        ),
    ];
    for (spoil, reason) in cases {
        let (mut gate, mut world) = owner_in_flight(false);
        world.entry(6).exit = None;
        spoil(&mut world);
        let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(
            (restart.state, restart.reason, restart.admitted),
            (State::Held, Some(reason), Vec::new()),
            "{reason:?}"
        );
    }
}

#[test]
fn a_retry_on_a_host_reporting_an_omitted_shard_holds_inventory_until_the_view_lists_it() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    let resumed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed.reason, Some(Reason::Resumed));
    world.put(shard_record(6, 2, Some(1)));
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    world.later(100);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, held.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
    world.omitted.clear();
    world.later(1);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(1, 1)]);
    assert_eq!(retried.admitted[0].retry, 1);
}

#[test]
fn a_retry_holds_inventory_while_the_listing_alone_shows_an_omitted_shard_s_volume_on_its_host() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    let resumed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed.reason, Some(Reason::Resumed));
    world.put(sixth(2, 1));
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    world.unlisted.push(shard(6));
    world.later(100);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, held.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
    world.relist = owner_alone;
    world.later(1);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(1, 1)]);
    assert_eq!(retried.admitted[0].retry, 1);
}

/// The gate enters `Held` with `Inventory` on a resumed transfer's retry when only the target, of the two transfer
/// endpoints, reports a volume of the omitted shard, and it admits the retry once the view lists the shard.
#[test]
fn a_transfer_retry_whose_target_alone_reports_an_omitted_shard_holds_inventory() {
    let mut world = World::new();
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 2, 1);
    let first = tick(&mut gate, &mut world, vec![command]);
    let action = first.admitted[0];
    world.later(1);
    world.entry(2).exit = exit(action.id, resumed());
    let resumed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed.reason, Some(Reason::Resumed));
    world.put(shard_record(6, 3, Some(4)));
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    world.later(100);
    let held = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (held.state, held.reason, held.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
    world.omitted.clear();
    world.later(1);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(2, 2)]);
    assert_eq!(retried.admitted[0].retry, 1);
}

type Reported = Option<(
    Option<crate::failover::records::VolumeState>,
    Option<RecordedRole>,
)>;

type Spoil = fn(&mut World);

/// Host 1's restart, then the transfer of shard 3 onto host 1, each beside shard 6's owner in flight. The view
/// omits shard 6, host 1 reports `reported` for the shard's volume, the listing reads `relist`, and `spoil` edits
/// the world last.
fn standby_outcomes(
    reported: Reported,
    relist: Relist,
    spoil: Spoil,
) -> (TickOutcome, TickOutcome) {
    let setup = || {
        let (gate, mut world) = owner_in_flight(false);
        world.unlisted.push(shard(6));
        if let Some((state, role)) = reported {
            let mut entry = standby_entry(&world.records[&shard(6)]);
            entry.volume_state = state;
            entry.role = role;
            world.departed.push((host(1), entry));
        }
        world.relist = relist;
        spoil(&mut world);
        (gate, world)
    };
    let (mut gate, mut world) = setup();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let (mut gate, mut world) = setup();
    let command = handoff(&world, 3, 1);
    (restart, tick(&mut gate, &mut world, vec![command]))
}

fn assert_refused_inventory((restart, transfer): &(TickOutcome, TickOutcome), case: &str) {
    assert_eq!(
        (restart.state, restart.reason, &restart.admitted),
        (State::Held, Some(Reason::Inventory), &Vec::new()),
        "{case}"
    );
    assert_eq!(
        (&transfer.decisions[..], &transfer.admitted),
        (&[Decision::Refused(Reason::Inventory)][..], &Vec::new()),
        "{case}"
    );
}

fn assert_admitted((restart, transfer): &(TickOutcome, TickOutcome), case: &str) {
    assert_eq!(admitted_pairs(restart), [(1, 1)], "{case}");
    assert_eq!(admitted_pairs(transfer), [(3, 3)], "{case}");
}

/// Each of the gate's two inventory reads counts the final entry of a hold on a collided or metadata-failed load,
/// in a scene the other read does not decide.
///
/// - The names (`omitted`): host 2's report holds the final entry in the place of its entry of shard 6, host 1's
///   own report holds no entry of the shard, and the listing shows host 1 attached to the volume. The entry names
///   the volume, so host 1's restart and the transfer onto it are refused `Inventory`; with the listing showing
///   host 1 detached both are admitted. A `Removed` command of shard 6 is refused `Inventory` by the same name,
///   and accepted where no report holds an entry of the shard.
/// - The admission's read of the acting host's own report: host 1's report holds the final entry of the shard's
///   volume and the listing shows host 1 detached, so no name refuses. The report's own entry does.
#[test]
fn each_inventory_read_counts_a_held_load_s_entry_with_no_refusal() {
    use crate::failover::report::Metadata::{Collided, MetadataFailed};
    use crate::failover::report::tests::held_unrefused;
    let named: [Spoil; 2] = [
        |world| *world.entry(6) = held_unrefused(world.entry(6), Collided),
        |world| *world.entry(6) = held_unrefused(world.entry(6), MetadataFailed),
    ];
    for spoil in named {
        let removal = |spoil: Spoil| {
            let (mut gate, mut world) = owner_in_flight(false);
            world.unlisted.push(shard(6));
            spoil(&mut world);
            tick(&mut gate, &mut world, Vec::new());
            world.later(20);
            let command = Command::Removed {
                shard: shard(6),
                directory: world.directory,
            };
            tick(&mut gate, &mut world, vec![command]).decisions
        };
        assert_eq!(removal(spoil), [Decision::Refused(Reason::Inventory)]);
        let unreported: Spoil = |world| world.unreported.push(shard(6));
        assert_eq!(removal(unreported), [Decision::Accepted], "no entry");
        let attached = standby_outcomes(None, Some, spoil);
        assert_refused_inventory(&attached, "named by another host's report");
        assert_admitted(&standby_outcomes(None, owner_alone, spoil), "detached");
    }
    let own: [Spoil; 2] = [
        |world| {
            let held = held_unrefused(world.entry(6), Collided);
            world.departed.push((host(1), held));
        },
        |world| {
            let held = held_unrefused(world.entry(6), MetadataFailed);
            world.departed.push((host(1), held));
        },
    ];
    for spoil in own {
        let detached = standby_outcomes(None, owner_alone, spoil);
        assert_refused_inventory(&detached, "listed by the host's own report");
    }
}

/// Host 1's report holds no entry of shard 6's volume, and the listing shows that volume attached to host 1.
#[test]
fn the_standby_of_an_omitted_shard_that_the_listing_shows_attached_is_refused_inventory() {
    let outcomes = standby_outcomes(None, Some, |_| {});
    assert_refused_inventory(&outcomes, "attached by the listing");
}

#[test]
fn the_standby_of_an_omitted_shard_that_the_listing_shows_detached_is_admitted() {
    let outcomes = standby_outcomes(None, owner_alone, |_| {});
    assert_admitted(&outcomes, "detached by the listing");
}

/// Each listing shows host 1 detached from shard 6's volume in the rows it holds, and reads unknown for that
/// volume.
#[test]
fn an_unreadable_listing_of_an_omitted_shard_s_volume_counts_as_the_standby_s_attachment() {
    let cases: [(&str, Relist); 4] = [
        ("the listing holds no row of the volume", rowless),
        ("two rows of the volume differ", |rows| {
            let mut rows = owner_alone(rows)?;
            let held = rows.iter().find(|row| row.volume == volume(SIXTH));
            let mut again = held.expect("the fixture lists shard 6's volume").clone();
            again.attachments.clear();
            rows.push(again);
            Some(rows)
        }),
        (
            "two rows of the volume differ and each alone reads host 1 detached",
            |rows| {
                let mut rows = owner_alone(rows)?;
                let held = rows.iter().find(|row| row.volume == volume(SIXTH));
                let mut again = held.expect("the fixture lists shard 6's volume").clone();
                again.attachments.clear();
                again.condition.state = ListedVolumeState::Available;
                rows.push(again);
                Some(rows)
            },
        ),
        ("a row names an attachment that is no instance", |rows| {
            let mut rows = owner_alone(rows)?;
            let row = rows.iter_mut().find(|row| row.volume == volume(SIXTH));
            let row = row.expect("the fixture lists shard 6's volume");
            row.attachments.push(String::new());
            Some(rows)
        }),
    ];
    for (case, relist) in cases {
        assert_refused_inventory(&standby_outcomes(None, relist, |_| {}), case);
    }
    let (restart, transfer) = standby_outcomes(None, |_| None, |_| {});
    assert_eq!(
        (restart.state, restart.reason, &restart.admitted),
        (State::Held, Some(Reason::ControlPlane), &Vec::new()),
        "a listing that failed shows no standby of the host's own shards"
    );
    assert_eq!(
        transfer.decisions,
        [Decision::Refused(Reason::ControlPlane)]
    );
}

#[test]
fn a_stale_report_still_names_an_omitted_shard_s_volume() {
    let stale: Spoil = |world| world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let (restart, transfer) = standby_outcomes(None, Some, stale);
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(Reason::Stale), Vec::new())
    );
    assert_eq!(transfer.decisions, [Decision::Refused(Reason::Inventory)]);
    let (_, detached) = standby_outcomes(None, owner_alone, stale);
    assert_eq!(admitted_pairs(&detached), [(3, 3)]);
}

#[test]
fn a_retired_volume_of_an_omitted_shard_is_read_in_no_listing() {
    use crate::failover::records::VolumeState::{Deleted, Retired};
    let cases: [Spoil; 2] = [
        |world| world.entry(6).volume_state = Some(Retired),
        |world| world.entry(6).volume_state = Some(Deleted),
    ];
    for (at, spoil) in cases.into_iter().enumerate() {
        let outcomes = standby_outcomes(None, rowless, spoil);
        assert_admitted(&outcomes, &format!("case {at}"));
    }
}

/// Host 2's report is stale and lists shard 6's volume `Active`, and the listing holds no row of the volume. Host
/// 4's fresh report reads the same shard's volume in `state`.
fn beside_a_fresh_reading(state: Option<crate::failover::records::VolumeState>) -> TickOutcome {
    let spoil: Spoil = |world| {
        world.hosts.get_mut(&host(2)).unwrap().fresh = false;
        world.entry(6).volume_state = Some(crate::failover::records::VolumeState::Active);
    };
    let setup = || {
        let (gate, mut world) = owner_in_flight(false);
        world.unlisted.push(shard(6));
        world.relist = rowless;
        spoil(&mut world);
        let mut entry = standby_entry(&world.records[&shard(6)]);
        (entry.volume_state, entry.role) = (state, None);
        world.departed.push((host(4), entry));
        (gate, world)
    };
    let (mut gate, mut world) = setup();
    let command = handoff(&world, 3, 1);
    tick(&mut gate, &mut world, vec![command])
}

#[test]
fn a_fresh_retired_reading_ends_a_stale_report_s_naming_of_the_same_shard_s_volume() {
    use crate::failover::records::VolumeState::{Active, Deleted, Retired};
    for state in [Some(Retired), Some(Deleted)] {
        let transfer = beside_a_fresh_reading(state);
        assert_eq!(admitted_pairs(&transfer), [(3, 3)], "{state:?}");
    }
    for state in [None, Some(Active)] {
        let transfer = beside_a_fresh_reading(state);
        let refused = [Decision::Refused(Reason::Inventory)];
        assert_eq!(transfer.decisions, refused, "{state:?}");
    }
}

/// Host 4's fresh report reads shard 6's volume retired, and host 2's fresh report still lists it in a state that
/// may hold a role: the fresh entry names the volume.
#[test]
fn a_fresh_entry_that_may_hold_a_role_names_the_volume_beside_a_fresh_retired_reading() {
    let retired: Spoil = |world| {
        let mut entry = standby_entry(&world.records[&shard(6)]);
        entry.volume_state = Some(crate::failover::records::VolumeState::Retired);
        world.departed.push((host(4), entry));
    };
    assert_refused_inventory(&standby_outcomes(None, Some, retired), "attached");
    assert_refused_inventory(&standby_outcomes(None, rowless, retired), "no row");
    assert_admitted(&standby_outcomes(None, owner_alone, retired), "detached");
}

/// The directory retired host 2, so the view lists it no more and it stands in no flight. Its held report still
/// names shard 6's volume.
#[test]
fn a_retired_host_s_held_report_names_an_omitted_shard_s_volume() {
    let retired: Spoil = |world| world.retired.push(host(2));
    assert_refused_inventory(&standby_outcomes(None, Some, retired), "attached");
    assert_admitted(&standby_outcomes(None, owner_alone, retired), "detached");
}

/// Whether the tick's listing shows host 1's instance attached to shard 6's volume.
fn listed_on_host_1(world: &mut World) -> bool {
    let attached = instance_of_host(host(1));
    let observation = world.observation();
    let rows = observation.volumes.expect("the listing read");
    let mut rows = rows.iter().filter(|row| row.volume == volume(SIXTH));
    rows.any(|row| row.attachments.iter().any(|id| id == attached.as_str()))
}

/// Whether a held report of the tick, a retired host's included, holds an entry of shard 6's volume.
fn sixth_reported(world: &mut World) -> bool {
    let observation = world.observation();
    let held = (observation.hosts.iter()).filter_map(|fact| fact.report);
    let mut entries =
        (held.chain(observation.retired.iter().copied())).flat_map(|report| &report.entries);
    entries.any(|entry| entry.volume == volume(SIXTH))
}

/// Host 2's report names shard 6's volume on the gate's first tick, and from the second tick no held report lists
/// the volume while the listing still shows host 1 attached. The gate that read the name reads the listing for
/// the volume still. A gate built anew holds no name and reads no listing for it: the stated limit.
#[test]
fn a_volume_no_held_report_lists_is_read_in_the_listing_by_the_gate_that_kept_its_name() {
    let refused = (State::Held, Some(Reason::Inventory), Vec::new());
    let (mut gate, mut world) = owner_in_flight(false);
    world.unlisted.push(shard(6));
    let named = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!((named.state, named.reason, named.admitted), refused);
    world.records.get_mut(&shard(6)).unwrap().owner = host(9);
    world.later(1);
    assert!(!sixth_reported(&mut world));
    assert!(listed_on_host_1(&mut world));
    let kept = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((kept.state, kept.reason, kept.admitted), refused);
    world.relist = owner_alone;
    let mut detached = gate.clone();
    let restart = tick(&mut detached, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&restart), [(1, 1)], "the listing decides");
    world.relist = Some;
    let mut anew = gate_with(2, 2);
    let restart = tick(&mut anew, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&restart), [(1, 1)], "a gate built anew");
}

/// The gate's first tick refuses `first` beside shard 6's owner in flight: host 2's report holds the one entry
/// that names the shard's volume, host 1's report holds none, and the listing shows host 1 attached. Host 2's next
/// accepted report, of a higher sequence, holds no entry of the shard, as a restarted owner process's can, and
/// host 2 stays in flight by its exit on shard 2. Returns the gate and the world as that report left them.
fn entry_dropped(first: fn(&World) -> Command) -> (Gate, World) {
    let (mut gate, mut world) = owner_in_flight(false);
    world.unlisted.push(shard(6));
    let naming = (world.observation().hosts.iter())
        .filter_map(|fact| fact.report)
        .flat_map(|report| {
            report
                .entries
                .iter()
                .map(|entry| (report.writer.host, *entry))
        })
        .filter(|(_, entry)| entry.volume == volume(SIXTH))
        .map(|(host, _)| host)
        .collect::<Vec<_>>();
    assert_eq!(naming, [host(2)]);
    let command = first(&world);
    let named = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(named.admitted, []);
    let refused = match named.decisions[..] {
        [Decision::Accepted] => {
            (named.state, named.reason) == (State::Held, Some(Reason::Inventory))
        }
        [Decision::Refused(reason)] => reason == Reason::Inventory,
        _ => false,
    };
    assert!(refused, "{named:?}");
    let before = world.report(host(2)).sequence;
    world.unreported.push(shard(6));
    world.entry(2).exit = exit(operation(9), ExitStatus::Draining);
    world.later(1);
    assert!(world.report(host(2)).sequence > before);
    assert!(world.hosts[&host(2)].fresh);
    assert!(!sixth_reported(&mut world));
    assert!(listed_on_host_1(&mut world));
    let observation = world.observation();
    assert_eq!(gate.flight(&observation).hosts, [host(2)]);
    drop(observation);
    (gate, world)
}

/// The owner's next report drops the entry that named shard 6's volume. The gate keeps the name, so host 1's
/// restart stays refused and the owner and its standby do not stand in flight together.
#[test]
fn the_standby_s_restart_stays_refused_once_the_owner_s_next_report_drops_the_entry() {
    let (mut gate, mut world) = entry_dropped(|_| start(A, release(1, NEW)));
    let restart = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
    let mut failures = Vec::new();
    judged(&gate, &mut world, 2, &mut failures);
    assert_eq!(failures, [""; 0]);
}

/// The transfer of shard 3 onto host 1 stays refused as well.
#[test]
fn a_transfer_onto_the_standby_stays_refused_once_the_owner_s_next_report_drops_the_entry() {
    let (mut gate, mut world) = entry_dropped(|world| handoff(world, 3, 1));
    let command = handoff(&world, 3, 2);
    let transfer = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        (&transfer.decisions[..], &transfer.admitted),
        (&[Decision::Refused(Reason::Inventory)][..], &Vec::new())
    );
}

/// What ends a kept name, read on the transfer of shard 3 onto host 1 once host 2's report dropped its entry of
/// shard 6's volume: a fresh report that reads the shard's volume retired or deleted, and no stale one.
#[test]
fn a_kept_name_ends_on_a_fresh_reading_of_its_volume_retired_or_deleted() {
    use crate::failover::records::VolumeState::{Active, Deleted, Retired};
    let outcome = |state, fresh: bool| {
        let (mut gate, mut world) = entry_dropped(|world| handoff(world, 3, 1));
        let mut entry = standby_entry(&world.records[&shard(6)]);
        (entry.volume_state, entry.role) = (Some(state), None);
        world.departed.push((host(4), entry));
        world.hosts.get_mut(&host(4)).unwrap().fresh = fresh;
        let command = handoff(&world, 3, 2);
        tick(&mut gate, &mut world, vec![command])
    };
    for state in [Retired, Deleted] {
        assert_eq!(admitted_pairs(&outcome(state, true)), [(3, 3)], "{state:?}");
        let refused = [Decision::Refused(Reason::Inventory)];
        assert_eq!(outcome(state, false).decisions, refused, "stale {state:?}");
    }
    let refused = [Decision::Refused(Reason::Inventory)];
    assert_eq!(outcome(Active, true).decisions, refused);
}

/// The transfer of shard 3 onto host 1 as a copy of `gate` decides it on the world's next view. The gate itself
/// takes no command, so each tick of a case reads one decision.
fn transfer_of_the_third(gate: &Gate, world: &mut World) -> TickOutcome {
    let mut probe = gate.clone();
    let command = handoff(world, 3, 1);
    tick(&mut probe, world, vec![command])
}

/// Host 2's held report, stale, or a retired host's when `retired`, lists shard 6's volume `Active`, host 4's
/// fresh report reads the volume `Deleted`, and the listing holds no row of it, so a name of the volume refuses
/// every host.
fn old_beside_fresh(retired: bool) -> World {
    use crate::failover::records::VolumeState::{Active, Deleted};
    let mut world = solo();
    world.put(sixth(2, 4));
    world.entry(6).volume_state = Some(Active);
    world.inputs.inventory = false;
    world.omitted.push(shard(6));
    world.unlisted.push(shard(6));
    world.relist = rowless;
    world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    if retired {
        world.retired.push(host(2));
    }
    let mut ended = standby_entry(&world.records[&shard(6)]);
    (ended.volume_state, ended.role) = (Some(Deleted), None);
    world.departed.push((host(4), ended));
    world
}

fn superseded_by_a_fresh_reading(retired: bool) -> (Gate, World) {
    let mut world = old_beside_fresh(retired);
    let mut gate = gate_with(2, 2);
    tick(&mut gate, &mut world, Vec::new());
    (gate, world)
}

/// A fresh reading of shard 6's volume `Deleted` ends the naming of the pair by the old report that lists it, and
/// keeps it ended on the ticks behind the one that held the fresh entry. Tick 1 holds the fresh entry and names
/// nothing. On tick 2 the fresh report has dropped its entry and the old report, unchanged, still lists the
/// volume: it names nothing. On tick 3 no held report lists the volume. The transfer of shard 3 is admitted on
/// each.
#[test]
fn an_old_report_names_no_pair_that_a_fresh_report_read_deleted_once_the_fresh_entry_leaves() {
    for retired in [false, true] {
        let (mut gate, mut world) = superseded_by_a_fresh_reading(retired);
        let first = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&first), [(3, 3)], "tick 1, {retired}");
        world.departed.clear();
        world.later(1);
        assert!(sixth_reported(&mut world));
        let second = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&second), [(3, 3)], "tick 2, {retired}");
        tick(&mut gate, &mut world, Vec::new());
        world.hosts.get_mut(&host(2)).unwrap().reported = false;
        world.later(1);
        assert!(!sixth_reported(&mut world));
        let third = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&third), [(3, 3)], "tick 3, {retired}");
    }
}

/// The pair remains superseded across a one-tick gap in host 2's reports.
#[test]
fn an_old_report_that_leaves_the_view_for_a_tick_names_no_superseded_pair_on_its_return() {
    for retired in [false, true] {
        let (mut gate, mut world) = superseded_by_a_fresh_reading(retired);
        world.departed.clear();
        world.hosts.get_mut(&host(2)).unwrap().reported = false;
        world.later(1);
        assert!(!sixth_reported(&mut world));
        tick(&mut gate, &mut world, Vec::new());
        world.hosts.get_mut(&host(2)).unwrap().reported = true;
        for back in 1..=2 {
            world.later(1);
            assert!(sixth_reported(&mut world));
            let transfer = transfer_of_the_third(&gate, &mut world);
            assert_eq!(admitted_pairs(&transfer), [(3, 3)], "{back}, {retired}");
            tick(&mut gate, &mut world, Vec::new());
        }
    }
}

/// The gate retains host 4's fresh `Deleted` reading across host 2's reporting gap.
#[test]
fn a_fresh_ended_reading_taken_while_the_old_report_is_out_of_the_view_stays_in_force() {
    for retired in [false, true] {
        let mut world = old_beside_fresh(retired);
        world.hosts.get_mut(&host(2)).unwrap().reported = false;
        let mut gate = gate_with(2, 2);
        tick(&mut gate, &mut world, Vec::new());
        world.departed.clear();
        world.hosts.get_mut(&host(2)).unwrap().reported = true;
        world.later(1);
        assert!(sixth_reported(&mut world));
        let transfer = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&transfer), [(3, 3)], "{retired}");
    }
}

/// The fresh reading supersedes one volume named by host 2's stale report for shard 6.
/// Host 2's report keeps `SIXTH_SPARE` named. The gate refuses shard 3's transfer with `Reason::Inventory` when
/// the listing omits `SIXTH_SPARE` and admits the transfer when the listing shows `SIXTH_SPARE` as detached.
#[test]
fn a_superseded_volume_of_an_omitted_shard_leaves_the_shard_s_other_volume_named() {
    use crate::failover::records::VolumeState::Fresh;
    let (gate, mut world) = superseded_by_a_fresh_reading(false);
    let mut spare = standby_entry(&world.records[&shard(6)]);
    (spare.volume, spare.volume_state) = (volume(SIXTH_SPARE), Some(Fresh));
    world.departed.push((host(2), spare));
    for reading in ["held", "left"] {
        world.later(1);
        world.relist = rowless;
        let unlisted = transfer_of_the_third(&gate, &mut world);
        let refused = [Decision::Refused(Reason::Inventory)];
        assert_eq!(unlisted.decisions, refused, "the fresh reading {reading}");
        world.relist = |rows| rowless(rows).and_then(spare_detached);
        let detached = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&detached), [(3, 3)], "{reading}");
        world.departed.retain(|(at, _)| *at == host(2));
    }
}

#[test]
fn a_gate_built_anew_keeps_the_name_an_old_report_gives_of_a_volume_the_earlier_gate_read_deleted()
{
    let refused = [Decision::Refused(Reason::Inventory)];
    for retired in [false, true] {
        let (gate, mut world) = superseded_by_a_fresh_reading(retired);
        world.departed.clear();
        world.later(1);
        assert!(sixth_reported(&mut world));
        let kept = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&kept), [(3, 3)], "{retired}");
        let mut anew = gate_with(2, 2);
        let first = transfer_of_the_third(&anew, &mut world);
        assert_eq!(first.decisions, refused, "the first tick, {retired}");
        tick(&mut anew, &mut world, Vec::new());
        world.hosts.get_mut(&host(2)).unwrap().reported = false;
        world.later(1);
        assert!(!sixth_reported(&mut world));
        let left = transfer_of_the_third(&anew, &mut world);
        assert_eq!(left.decisions, refused, "the old report gone, {retired}");
        let behind = transfer_of_the_third(&gate_with(2, 2), &mut world);
        assert_eq!(
            admitted_pairs(&behind),
            [(3, 3)],
            "built behind it, {retired}"
        );
    }
}

/// Host 4's fresh entry names the superseded pair while the entry stands. The pair stays superseded once the
/// entry is gone. A view that lists shard 6 ends the pair: with the shard omitted again, host 2's report names the
/// volume.
#[test]
fn a_superseded_pair_ends_when_the_view_lists_its_shard_and_a_fresh_entry_names_it_meanwhile() {
    let refused = [Decision::Refused(Reason::Inventory)];
    for retired in [false, true] {
        let (mut gate, mut world) = superseded_by_a_fresh_reading(retired);
        world.departed.clear();
        world.unlisted.clear();
        world.later(1);
        let fresh = transfer_of_the_third(&gate, &mut world);
        assert_eq!(fresh.decisions, refused, "a fresh entry, {retired}");
        tick(&mut gate, &mut world, Vec::new());
        world.unlisted.push(shard(6));
        world.later(1);
        let gone = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&gone), [(3, 3)], "the entry gone, {retired}");

        let (mut gate, mut world) = superseded_by_a_fresh_reading(retired);
        world.departed.clear();
        world.omitted.clear();
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        world.omitted.push(shard(6));
        world.later(1);
        let again = transfer_of_the_third(&gate, &mut world);
        assert_eq!(again.decisions, refused, "omitted again, {retired}");

        let (mut gate, mut world) = superseded_by_a_fresh_reading(retired);
        world.omitted.clear();
        world.later(1);
        tick(&mut gate, &mut world, Vec::new());
        world.departed.clear();
        world.omitted.push(shard(6));
        world.later(1);
        let listed = transfer_of_the_third(&gate, &mut world);
        assert_eq!(
            listed.decisions, refused,
            "read ended while listed, {retired}"
        );
    }
}

fn fifth(world: &mut World) {
    let hosted = Hosted {
        placement: placed(5, A),
        ..world.hosts[&host(1)].clone()
    };
    world.hosts.insert(host(5), hosted);
}

/// Host 5's fresh entry identifies shard 6's volume even when both `volume_state` and `role` are `None`. The kept
/// name ends with that fresh entry: once the entry leaves or host 5 turns stale, the transfer of shard 3 is
/// admitted.
#[test]
fn a_fresh_entry_beside_the_ended_reading_leaves_no_kept_name_once_it_ends() {
    let refused = [Decision::Refused(Reason::Inventory)];
    for (retired, stale) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut world = old_beside_fresh(retired);
        fifth(&mut world);
        let mut lagging = standby_entry(&world.records[&shard(6)]);
        (lagging.volume_state, lagging.role) = (None, None);
        world.departed.push((host(5), lagging));
        let mut gate = gate_with(2, 2);
        let beside = transfer_of_the_third(&gate, &mut world);
        assert_eq!(beside.decisions, refused, "{retired}, {stale}");
        tick(&mut gate, &mut world, Vec::new());
        world.departed.retain(|(at, _)| *at == host(5) && stale);
        world.hosts.get_mut(&host(5)).unwrap().fresh = !stale;
        world.later(1);
        assert!(sixth_reported(&mut world));
        let ended = transfer_of_the_third(&gate, &mut world);
        assert_eq!(admitted_pairs(&ended), [(3, 3)], "{retired}, {stale}");
    }
}

fn ended_sevenths(readings: usize) -> World {
    use crate::failover::records::VolumeState::{Active, Deleted};
    let mut world = solo();
    world.inputs.inventory = false;
    world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let mut entry = standby_entry(&shard_record(7, 2, Some(4)));
    entry.role = None;
    for at in 0..readings {
        entry.volume = seventh(at);
        entry.volume_state = Some(Active);
        world.departed.push((host(2), entry));
        entry.volume_state = Some(Deleted);
        world.departed.push((host(4), entry));
    }
    world
}

/// The gate retains up to `MAX_HOSTS` superseded pairs.
#[test]
fn a_reading_past_the_bound_of_superseded_pairs_is_not_kept_and_displaces_none() {
    let ticked = |readings: usize| {
        let mut world = ended_sevenths(readings);
        let mut gate = gate_with(2, 2);
        tick(&mut gate, &mut world, Vec::new());
        world.departed.retain(|(at, _)| *at != host(4));
        world.later(1);
        (gate, world)
    };
    let (gate, mut world) = ticked(MAX_HOSTS);
    let kept = transfer_of_the_third(&gate, &mut world);
    assert_eq!(admitted_pairs(&kept), [(3, 3)], "every reading kept");
    let (gate, mut world) = ticked(MAX_HOSTS + 1);
    let past = transfer_of_the_third(&gate, &mut world);
    let refused = [Decision::Refused(Reason::Inventory)];
    assert_eq!(past.decisions, refused, "one reading past the bound");
    let last = (0..=MAX_HOSTS).map(seventh).max().unwrap();
    world.departed.retain(|(_, entry)| entry.volume != last);
    let earlier = transfer_of_the_third(&gate, &mut world);
    assert_eq!(admitted_pairs(&earlier), [(3, 3)], "the earlier readings");
}

/// The view lists shard 6 again, with its owner's entry back and its owner out of flight: the pair check reads the
/// record and the gate drops the name. Omitted again with no held report naming the volume, the shard is the
/// stated limit's.
#[test]
fn a_kept_name_ends_when_the_view_lists_its_shard_again() {
    let (mut gate, mut world) = entry_dropped(|_| start(A, release(1, NEW)));
    world.omitted.clear();
    world.unreported.clear();
    world.entry(2).exit = None;
    world.entry(6).exit = None;
    world.later(1);
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&listed), [(1, 1)]);
    let (mut gate, mut world) = entry_dropped(|world| handoff(world, 3, 1));
    world.omitted.clear();
    world.later(1);
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(listed.admitted, []);
    world.omitted.push(shard(6));
    world.later(1);
    assert!(!sixth_reported(&mut world));
    assert!(listed_on_host_1(&mut world));
    let command = handoff(&world, 3, 2);
    let transfer = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&transfer), [(3, 3)]);
}

/// A volume of shard 7, which no record holds, so the view omits it.
fn seventh(at: usize) -> VolumeId {
    volume(&format!("vol-7{at:04x}"))
}

/// The fixtures pair the condition `Available` with an empty `attachments` list.
fn available(row: &ListedVolume) -> VolumeCondition {
    VolumeCondition {
        state: ListedVolumeState::Available,
        ..row.condition
    }
}

/// The listing with a row of each [`seventh`] volume the bound cases name, attached to no instance.
fn sevenths_detached(mut rows: Vec<ListedVolume>) -> Option<Vec<ListedVolume>> {
    let pattern = rows.first()?.clone();
    rows.extend((0..=MAX_HOSTS).map(|at| ListedVolume {
        volume: seventh(at),
        condition: available(&pattern),
        attachments: Vec::new(),
        ..pattern.clone()
    }));
    Some(rows)
}

/// Host 4's report names `names` volumes under shard 7, and the listing shows each attached to no instance.
pub(crate) fn naming(names: usize) -> World {
    let mut world = solo();
    world.inputs.inventory = false;
    world.relist = sevenths_detached;
    let mut entry = standby_entry(&shard_record(7, 2, Some(4)));
    entry.role = None;
    for at in 0..names {
        entry.volume = seventh(at);
        world.departed.push((host(4), entry));
    }
    world
}

/// The kept names are bounded at `MAX_HOSTS`. A gate that keeps every name the reports give decides by the
/// listing, which shows hosts 1 and 3 attached to none of the volumes. One name more has no place: the gate
/// refuses the restart and the transfer, and goes on refusing once no report names any volume, since the name it
/// could not keep left the reports unseen. A gate built anew holds none of the names.
#[test]
fn a_name_past_the_bound_refuses_every_restart_and_transfer_for_the_gate_s_life() {
    let outcomes = |names: usize, later: bool| {
        let run = |first: fn(&World) -> Command, second: fn(&World) -> Command| {
            let mut world = naming(names);
            let mut gate = gate_with(2, 2);
            let command = first(&world);
            let outcome = tick(&mut gate, &mut world, vec![command]);
            if !later {
                return outcome;
            }
            world.departed.clear();
            world.later(1);
            let command = second(&world);
            tick(&mut gate, &mut world, vec![command])
        };
        let again = |_: &World| start(A, release(1, NEW));
        (
            run(again, again),
            run(|world| handoff(world, 3, 1), |world| handoff(world, 3, 2)),
        )
    };
    assert_admitted(&outcomes(MAX_HOSTS, false), "every name kept");
    assert_refused_inventory(&outcomes(MAX_HOSTS + 1, false), "one name past the bound");
    assert_refused_inventory(&outcomes(MAX_HOSTS + 1, true), "the names left the reports");
    let mut world = naming(MAX_HOSTS + 1);
    let mut gate = gate_with(2, 2);
    let past = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(past.reason, Some(Reason::Inventory));
    let mut anew = gate_with(2, 2);
    world.departed.clear();
    let restart = tick(&mut anew, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&restart), [(1, 1)]);
}

/// A first gate admits and verifies host 1's restart of shard 1, the canary of release 1, then admits host 2's
/// restart of shard 6. Shard 6 names host 4 standby on a volume of its own.
fn sixth_admitted() -> (World, Gate, [Action; 2]) {
    let mut world = World::new();
    world.records.remove(&shard(2));
    world.records.remove(&shard(5));
    world.put(sixth(2, 4));
    world.inputs.inventory = false;
    let mut first = gate_with(2, 2);
    let canary = tick(&mut first, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&canary), [(1, 1)]);
    world.later(20);
    world.complete(&canary.admitted[0]);
    let sixth = tick(&mut first, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&sixth), [(2, 6)]);
    (world, first, [canary.admitted[0], sixth.admitted[0]])
}

/// Host 1 gains shard 5. The view omits shard 6, and the held reports omit its volume.
fn omit_sixth(world: &mut World) {
    world.put(shard_record(5, 1, Some(4)));
    for number in [3, 4] {
        world.hosts.get_mut(&host(number)).unwrap().digest = Some(NEW);
    }
    world.omitted.push(shard(6));
    world.unreported.push(shard(6));
    world.unlisted.push(shard(6));
    world.later(20);
    assert!(!sixth_reported(world));
}

/// The controller's log holds the canary and the restart of shard 6, and the view omits shard 6 ([`omit_sixth`]).
fn sixth_restart_logged() -> (World, Vec<Action>) {
    let (mut world, _, log) = sixth_admitted();
    omit_sixth(&mut world);
    (world, log.to_vec())
}

/// The first gate reads the restart of shard 6 resumed in place and admits its retry while the view lists the
/// shard. The controller's log holds the canary, the restart and the retry, and the view then omits shard 6.
fn sixth_retry_logged() -> (World, [Action; 3]) {
    let (mut world, mut first, [canary, restart]) = sixth_admitted();
    world.later(1);
    world.entry(6).exit = exit(restart.id, resumed());
    tick(&mut first, &mut world, Vec::new());
    world.later(100);
    let retry = tick(&mut first, &mut world, Vec::new()).admitted[0];
    assert_eq!(
        (retry.retry, retry.shard, retry.volume),
        (1, restart.shard, restart.volume)
    );
    omit_sixth(&mut world);
    (world, [canary, restart, retry])
}

#[test]
fn a_rebuild_refuses_a_retry_row_on_another_volume_than_its_action_of_an_omitted_shard() {
    use crate::failover::records::VolumeState::Fresh;
    let (mut world, [canary, restart, retry]) = sixth_retry_logged();
    let rebound = Action {
        volume: volume(SIXTH_SPARE),
        ..retry
    };
    for log in [[canary, restart, rebound], [canary, rebound, restart]] {
        let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
        let refused = gate.rebuild(log, [], None, world.now_us);
        assert_eq!(refused, Err(RebuildError::Volume(rebound.id)));
        let command = handoff(&world, 5, 2);
        let closed = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(closed.decisions, [Decision::Refused(Reason::Rebuilding)]);
        assert_eq!(closed.admitted, []);
    }
    let mut gate = rebuilt(vec![canary, restart, retry], world.now_us - 20);
    let unreleased: Vec<_> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(unreleased, [canary.id, retry.id]);
    let mut spare = standby_entry(&world.records[&shard(6)]);
    (spare.volume, spare.volume_state) = (volume(SIXTH_SPARE), Some(Fresh));
    spare.role = Some(RecordedRole::Unrecorded);
    world.departed.push((host(3), spare));
    world.relist = spare_detached;
    world.later(1);
    assert!(!sixth_reported(&mut world));
    let command = handoff(&world, 5, 3);
    let beside = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(beside.decisions, [Decision::Refused(Reason::Inventory)]);
}

fn rebuilt(log: Vec<Action>, now_us: u64) -> Gate {
    let mut gate = Gate::new(Bounds::new(2, 2, 10, 10_000, 5_000, 100, 0, u64::MAX).unwrap());
    gate.rebuild(log, [], None, now_us).unwrap();
    gate
}

/// A rebuilt gate holds no kept name. Its restored restart of shard 6 names a shard the view omits and no
/// volume, so the gate refuses host 1's restart of shard 5 and the transfer of shard 3 `Inventory` until a held
/// report names the shard's volume. From then on the listing decides: it shows hosts 2 and 4 attached to the
/// volume and host 1 detached.
#[test]
fn a_rebuilt_gate_refuses_a_restart_beside_a_restored_action_on_an_omitted_shard_until_a_report_names_its_volume()
 {
    let (mut world, log) = sixth_restart_logged();
    let mut gate = rebuilt(log, world.now_us - 20);
    let command = handoff(&world, 3, 2);
    let transfer = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(transfer.decisions, [Decision::Refused(Reason::Inventory)]);
    let unnamed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(unnamed.decisions, [Decision::Accepted]);
    assert_eq!(
        (unnamed.state, unnamed.reason, unnamed.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
    world.unreported.clear();
    world.later(1);
    assert!(sixth_reported(&mut world));
    assert!(!listed_on_host_1(&mut world));
    let named = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&named), [(1, 5)]);
}

/// A volume of shard 6 beside its active one.
const SIXTH_SPARE: &str = "vol-6f";

/// The listing with a row of [`SIXTH_SPARE`], attached to no instance.
fn spare_detached(mut rows: Vec<ListedVolume>) -> Option<Vec<ListedVolume>> {
    let pattern = rows.first()?.clone();
    rows.push(ListedVolume {
        volume: volume(SIXTH_SPARE),
        condition: available(&pattern),
        attachments: Vec::new(),
        ..pattern
    });
    Some(rows)
}

/// The restored restart of shard 6 carries the shard's active volume, and the refusal beside it ends on that pair
/// alone. Host 3 holds no part of shard 6 and reports another volume of the shard `Fresh` under the role
/// `Unrecorded`, as a waiting host publishes a volume that is not the active one, and the listing shows that
/// volume attached to no instance. The name lifts nothing: the transfer of shard 5 onto host 4, the standby
/// attached to shard 6's active volume beside its owner in flight, stays refused. A gate with no action on shard
/// 6 admits the same transfer on the same view, so the refusal is the action's. Once the owner's report names the
/// active volume the listing decides: it shows host 4 attached and host 1 detached.
#[test]
fn a_name_of_another_volume_of_the_shard_lifts_no_refusal_beside_a_restored_action() {
    use crate::failover::records::VolumeState::Fresh;
    let refused = [Decision::Refused(Reason::Inventory)];
    let (mut world, log) = sixth_restart_logged();
    assert_eq!(log[1].volume, volume(SIXTH));
    let mut gate = rebuilt(log.clone(), world.now_us - 20);
    let command = handoff(&world, 5, 2);
    let unnamed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(unnamed.decisions, refused);
    let mut spare = standby_entry(&world.records[&shard(6)]);
    (spare.volume, spare.volume_state) = (volume(SIXTH_SPARE), Some(Fresh));
    spare.role = Some(RecordedRole::Unrecorded);
    world.departed.push((host(3), spare));
    world.relist = spare_detached;
    world.later(1);
    assert!(!sixth_reported(&mut world));
    let command = handoff(&world, 5, 3);
    let beside = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(beside.decisions, refused, "the spare named");
    let mut failures = Vec::new();
    judged(&gate, &mut world, 2, &mut failures);
    assert_eq!(failures, [""; 0]);
    let mut unbound = rebuilt(log[..1].to_vec(), world.now_us - 20);
    let command = handoff(&world, 5, 3);
    let alone = tick(&mut unbound, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&alone), [(1, 5)], "no action on shard 6");
    world.unreported.clear();
    world.later(1);
    assert!(sixth_reported(&mut world));
    let command = handoff(&world, 5, 4);
    let listed = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(listed.decisions, refused, "the standby attached");
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&restart), [(1, 5)], "host 1 detached");
}

fn sixth_in_use_unattached(mut rows: Vec<ListedVolume>) -> Option<Vec<ListedVolume>> {
    for row in rows.iter_mut().filter(|row| row.volume == volume(SIXTH)) {
        row.attachments.clear();
    }
    Some(rows)
}

fn sixth_available(rows: Vec<ListedVolume>) -> Option<Vec<ListedVolume>> {
    let mut rows = sixth_in_use_unattached(rows)?;
    for row in rows.iter_mut().filter(|row| row.volume == volume(SIXTH)) {
        row.condition = available(row);
    }
    Some(rows)
}

/// The gate refuses a transfer onto the standby when the action's volume has an `InUse` row with an empty
/// attachment list.
#[test]
fn an_in_use_row_with_no_attachment_record_counts_as_the_bound_volume_s_attachment() {
    let named = |relist: Relist| {
        let (mut world, log) = sixth_restart_logged();
        let gate = rebuilt(log, world.now_us - 20);
        world.unreported.clear();
        world.relist = relist;
        world.later(1);
        assert!(sixth_reported(&mut world));
        (gate, world)
    };
    let (mut gate, mut world) = named(sixth_in_use_unattached);
    let command = handoff(&world, 5, 2);
    let transfer = tick(&mut gate, &mut world, vec![command]);
    let refused = [Decision::Refused(Reason::Inventory)];
    assert_eq!(transfer.decisions, refused, "onto the standby");
    let mut failures = Vec::new();
    judged(&gate, &mut world, 2, &mut failures);
    assert_eq!(failures, [""; 0]);
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new()),
        "host 1"
    );
    let (mut gate, mut world) = named(sixth_available);
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&restart), [(1, 5)], "an available row");
}

/// An action carries the active volume of its shard's record at admission: a transfer, a wave's restart, and a
/// retry, which carries its parent's.
#[test]
fn an_action_carries_the_active_volume_of_its_shard_s_record_at_admission() {
    let mut world = solo();
    let (first, third) = (volume("vol-01"), volume("vol-03"));
    for (at, owner, standby, active) in [(1, 1, 3, first), (3, 3, 1, third)] {
        world.put(ShardRecord {
            active,
            ..shard_record(at, owner, Some(standby))
        });
    }
    let mut gate = gate_with(2, 2);
    let command = handoff(&world, 3, 1);
    let transfer = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(admitted_pairs(&transfer), [(3, 3)]);
    assert_eq!(transfer.admitted[0].volume, third);
    let mut gate = gate_with(2, 2);
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&restart), [(1, 1)]);
    let action = restart.admitted[0];
    assert_eq!(action.volume, first);
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    let resumed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed.reason, Some(Reason::Resumed));
    world.later(100);
    let retried = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&retried), [(1, 1)]);
    let retry = retried.admitted[0];
    assert_eq!((retry.retry, retry.volume), (1, first));
}

/// The stated limit and the rule's two other ends. A rebuilt gate whose log holds no action on shard 6 knows
/// nothing of the shard, one whose view lists shard 6 reads its record, and one whose action on shard 6 ended by
/// an `Abandon` holds no unreleased action there: each admits host 1's restart of shard 5.
#[test]
fn a_rebuilt_gate_refuses_nothing_for_an_omitted_shard_it_holds_no_unreleased_action_on() {
    let first = || vec![start(A, release(1, NEW))];
    let (mut world, log) = sixth_restart_logged();
    let mut gate = rebuilt(log[..1].to_vec(), world.now_us - 20);
    let unknown = tick(&mut gate, &mut world, first());
    assert_eq!(admitted_pairs(&unknown), [(1, 5)], "no action on shard 6");
    let (mut world, log) = sixth_restart_logged();
    world.omitted.clear();
    let mut gate = rebuilt(log, world.now_us - 20);
    let listed = tick(&mut gate, &mut world, first());
    assert_eq!(admitted_pairs(&listed), [(1, 5)], "shard 6 listed");
    let (mut world, log) = sixth_restart_logged();
    let abandon = Command::Abandon { id: log[1].id };
    let mut gate = rebuilt(log, world.now_us - 20);
    let ended = tick(&mut gate, &mut world, vec![abandon, first().remove(0)]);
    assert_eq!(admitted_pairs(&ended), [(1, 5)], "the action abandoned");
}

/// The refusal beside a restored action on an omitted shard is bounded: the action reads no evidence, so past the
/// progress bound the gate halts `ProgressUnverified`.
#[test]
fn a_restored_action_on_an_omitted_shard_halts_past_the_progress_bound() {
    let (mut world, log) = sixth_restart_logged();
    let mut gate = rebuilt(log, world.now_us - 20);
    let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (held.state, held.reason),
        (State::Held, Some(Reason::Inventory))
    );
    world.later(10_001);
    let halted = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (halted.state, halted.reason, halted.admitted),
        (State::Halted, Some(Reason::ProgressUnverified), Vec::new())
    );
}

/// The stated zone-wide hold: shard 6 has `Instance` reach, its owner reports its device `Active`, and the zone
/// listing holds no row of an instance-store device. The gate reads no reach, so the restart of host 1 and the
/// transfer of shard 3 onto it, hosts that hold no part of shard 6, are refused until the view lists the shard.
#[test]
fn an_omitted_shard_s_device_with_no_listing_row_refuses_every_host() {
    let setup = |listed: bool| {
        let mut world = solo();
        world.put(ShardRecord {
            reach: crate::failover::records::Reach::Instance,
            standby: None,
            ..sixth(2, 1)
        });
        world.entry(6).volume_state = Some(crate::failover::records::VolumeState::Active);
        world.inputs.inventory = false;
        world.relist = rowless;
        if !listed {
            world.omitted.push(shard(6));
        }
        (gate_with(2, 2), world)
    };
    let outcomes = |listed: bool| {
        let (mut gate, mut world) = setup(listed);
        let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        let (mut gate, mut world) = setup(listed);
        let command = handoff(&world, 3, 1);
        (restart, tick(&mut gate, &mut world, vec![command]))
    };
    assert_refused_inventory(&outcomes(false), "omitted");
    assert_admitted(&outcomes(true), "listed");
}

/// Under `ListingUnread`, host 1's restart beside shard 6's owner in flight is admitted where the listing alone
/// shows host 1's attachment, and [`judged`] reports the owner and the standby in flight together.
#[test]
fn control_listing_unread_fails_the_omitted_exclusion_scenario() {
    let (mut gate, mut world) = owner_in_flight(false);
    world.unlisted.push(shard(6));
    let restart = with_plant(Plant::ListingUnread, || {
        tick(&mut gate, &mut world, vec![start(A, release(1, NEW))])
    });
    assert_eq!(admitted_pairs(&restart), [(1, 1)]);
    let mut failures = Vec::new();
    judged(&gate, &mut world, 2, &mut failures);
    assert_eq!(
        failures,
        ["an admission put a shard's owner host and standby host in flight together"]
    );
}

/// Host 1's own entry of shard 6's volume decides the first eight rows, under a listing that shows host 1
/// detached. In the last two the listing shows host 1 attached, and its entry reads the volume retired or deleted.
#[test]
fn the_standby_of_an_omitted_shard_is_refused_by_an_entry_that_may_hold_a_role() {
    use crate::failover::records::VolumeState::{Active, Deleted, Fresh, Provisioning, Retired};
    let standby = Some(RecordedRole::Standby);
    let unrecorded = Some(RecordedRole::Unrecorded);
    let cases: [(Reported, Relist, bool); 10] = [
        (Some((Some(Retired), standby)), owner_alone, false),
        (Some((Some(Deleted), standby)), owner_alone, false),
        (Some((None, standby)), owner_alone, true),
        (Some((None, None)), owner_alone, true),
        (Some((Some(Active), unrecorded)), owner_alone, true),
        (Some((Some(Provisioning), standby)), owner_alone, true),
        (Some((Some(Fresh), standby)), owner_alone, true),
        (Some((Some(Active), standby)), owner_alone, true),
        (Some((Some(Retired), standby)), Some, false),
        (Some((Some(Deleted), standby)), Some, false),
    ];
    for (at, (reported, relist, refused)) in cases.into_iter().enumerate() {
        let outcomes = standby_outcomes(reported, relist, |_| {});
        match refused {
            true => assert_refused_inventory(&outcomes, &format!("case {at}")),
            false => assert_admitted(&outcomes, &format!("case {at}")),
        }
    }
}

/// Host 1 reports shard 6's volume twice: retired under shard 6, and under shard 2, which the view lists, in a state
/// that may hold a role.
#[test]
fn a_volume_the_standby_reports_retired_and_unread_is_read_in_the_listing() {
    let both: Spoil = |world| {
        let mut entry = standby_entry(&world.records[&shard(6)]);
        (entry.shard, entry.role) = (shard(2), None);
        world.departed.push((host(1), entry));
    };
    let retired = Some((
        Some(crate::failover::records::VolumeState::Retired),
        Some(RecordedRole::Standby),
    ));
    assert_refused_inventory(&standby_outcomes(retired, Some, both), "attached");
    assert_admitted(&standby_outcomes(retired, owner_alone, both), "detached");
}

#[test]
fn a_stale_standby_of_an_omitted_shard_keeps_its_stale_refusal() {
    let standby = Some(RecordedRole::Standby);
    let stale: Spoil = |world| world.hosts.get_mut(&host(1)).unwrap().fresh = false;
    let (restart, transfer) = standby_outcomes(Some((None, standby)), owner_alone, stale);
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(Reason::Stale), Vec::new())
    );
    assert_eq!(transfer.decisions, [Decision::Refused(Reason::Stale)]);
}

/// With the inventory present, the gate holds a host's restart with `Reason::Inventory` when the host reports an
/// active volume of an unrecorded shard.
#[test]
fn a_report_of_a_shard_with_no_record_holds_inventory_on_a_view_with_the_inventory() {
    let mut world = solo();
    assert!(world.inputs.inventory);
    let mut entry = standby_entry(&shard_record(6, 2, Some(1)));
    entry.volume_state = Some(crate::failover::records::VolumeState::Active);
    world.departed.push((host(1), entry));
    let mut gate = gate();
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
}

#[test]
fn a_restart_of_a_host_whose_first_entry_names_an_omitted_shard_is_refused_inventory() {
    let mut world = solo();
    world.inputs.inventory = false;
    world.omitted.push(shard(1));
    assert_eq!(world.report(host(1)).entries[0].shard, shard(1));
    let mut gate = gate_with(2, 2);
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(
        (restart.state, restart.reason, restart.admitted),
        (State::Held, Some(Reason::Inventory), Vec::new())
    );
    world.omitted.clear();
    world.later(1);
    let listed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(admitted_pairs(&listed), [(1, 1)]);
}

#[test]
fn a_host_reporting_a_listed_shard_with_no_record_is_admitted() {
    let mut world = solo();
    world.put(shard_record(6, 2, Some(1)));
    world.inputs.inventory = false;
    world.unread.push(shard(6));
    {
        let observation = world.observation();
        let fact = observation.shard(shard(6)).expect("the view lists shard 6");
        assert!(fact.record.is_none());
    }
    let listed = (world.report(host(1)).entries.iter()).any(|entry| entry.shard == shard(6));
    assert!(listed, "host 1 reports a volume of shard 6");
    let mut gate = gate_with(2, 2);
    let restart = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&restart), [(1, 1)]);
}

macro_rules! cases {
    ($($case:path),* $(,)?) => {
        &[$((stringify!($case), $case as fn())),*]
    };
}

#[test]
fn each_names_case_answers_alike_with_the_names_taken_once_a_tick_and_by_each_check() {
    let cases: &[(&str, fn())] = cases![
        the_standby_of_an_omitted_shard_beside_its_owner_in_flight_is_refused_inventory,
        the_standby_of_a_listed_shard_beside_its_owner_in_flight_is_refused_by_the_pair_check,
        a_restart_of_the_owner_of_an_omitted_shard_is_refused_inventory,
        a_transfer_by_the_owner_of_an_omitted_shard_is_refused_inventory,
        an_earlier_refusal_of_a_host_reporting_an_omitted_shard_stands_ahead_of_inventory,
        a_retry_on_a_host_reporting_an_omitted_shard_holds_inventory_until_the_view_lists_it,
        a_transfer_retry_whose_target_alone_reports_an_omitted_shard_holds_inventory,
        the_standby_of_an_omitted_shard_that_the_listing_shows_attached_is_refused_inventory,
        the_standby_of_an_omitted_shard_that_the_listing_shows_detached_is_admitted,
        an_unreadable_listing_of_an_omitted_shard_s_volume_counts_as_the_standby_s_attachment,
        a_stale_report_still_names_an_omitted_shard_s_volume,
        a_retired_volume_of_an_omitted_shard_is_read_in_no_listing,
        a_fresh_retired_reading_ends_a_stale_report_s_naming_of_the_same_shard_s_volume,
        a_fresh_entry_that_may_hold_a_role_names_the_volume_beside_a_fresh_retired_reading,
        a_retired_host_s_held_report_names_an_omitted_shard_s_volume,
        a_volume_no_held_report_lists_is_read_in_the_listing_by_the_gate_that_kept_its_name,
        the_standby_s_restart_stays_refused_once_the_owner_s_next_report_drops_the_entry,
        a_transfer_onto_the_standby_stays_refused_once_the_owner_s_next_report_drops_the_entry,
        a_kept_name_ends_on_a_fresh_reading_of_its_volume_retired_or_deleted,
        an_old_report_names_no_pair_that_a_fresh_report_read_deleted_once_the_fresh_entry_leaves,
        an_old_report_that_leaves_the_view_for_a_tick_names_no_superseded_pair_on_its_return,
        a_fresh_ended_reading_taken_while_the_old_report_is_out_of_the_view_stays_in_force,
        a_superseded_volume_of_an_omitted_shard_leaves_the_shard_s_other_volume_named,
        a_gate_built_anew_keeps_the_name_an_old_report_gives_of_a_volume_the_earlier_gate_read_deleted,
        a_superseded_pair_ends_when_the_view_lists_its_shard_and_a_fresh_entry_names_it_meanwhile,
        a_fresh_entry_beside_the_ended_reading_leaves_no_kept_name_once_it_ends,
        a_reading_past_the_bound_of_superseded_pairs_is_not_kept_and_displaces_none,
        a_kept_name_ends_when_the_view_lists_its_shard_again,
        a_name_past_the_bound_refuses_every_restart_and_transfer_for_the_gate_s_life,
        a_rebuilt_gate_refuses_a_restart_beside_a_restored_action_on_an_omitted_shard_until_a_report_names_its_volume,
        a_name_of_another_volume_of_the_shard_lifts_no_refusal_beside_a_restored_action,
        an_in_use_row_with_no_attachment_record_counts_as_the_bound_volume_s_attachment,
        a_rebuilt_gate_refuses_nothing_for_an_omitted_shard_it_holds_no_unreleased_action_on,
        a_restored_action_on_an_omitted_shard_halts_past_the_progress_bound,
        an_omitted_shard_s_device_with_no_listing_row_refuses_every_host,
        the_standby_of_an_omitted_shard_is_refused_by_an_entry_that_may_hold_a_role,
        a_volume_the_standby_reports_retired_and_unread_is_read_in_the_listing,
        a_stale_standby_of_an_omitted_shard_keeps_its_stale_refusal,
        a_report_of_a_shard_with_no_record_holds_inventory_on_a_view_with_the_inventory,
        a_restart_of_a_host_whose_first_entry_names_an_omitted_shard_is_refused_inventory,
        a_host_reporting_a_listed_shard_with_no_record_is_admitted,
        super::complete::a_kept_name_refuses_a_removal_after_its_entries_leave_the_reports,
        super::complete::a_removal_queued_ahead_of_a_reopen_over_a_latched_halt_is_read_against_the_names_the_gate_keeps,
        super::complete::a_gate_whose_names_passed_their_bound_refuses_a_removal,
        super::complete::a_refused_tick_keeps_the_names_its_view_gives,
        super::handover::a_successor_by_the_record_is_the_way_past_the_name_bound,
        super::refused::a_listing_the_gate_does_not_judge_keeps_the_name_of_the_shard_s_volume,
        super::reopen::a_resume_and_a_reopen_end_the_refusal_of_a_name_past_the_bound_on_a_halted_gate,
        super::names::a_wave_past_the_name_bound_answers_its_first_candidate_s_own_refusal,
    ];
    let walked = on_threads(cases.len(), |at| {
        let (name, case) = cases[at];
        walks();
        let plain = super::names::answers(case);
        let once = walks();
        let planted = with_plant(Plant::NamesByCheck, || super::names::answers(case));
        let by_check = walks();
        assert!(!plain.is_empty(), "{name} gives no answer to compare");
        assert_eq!(plain, planted, "{name}");
        (once, by_check)
    });
    let once = walked.iter().map(|walks| walks.0).sum::<usize>();
    let by_check = walked.iter().map(|walks| walks.1).sum::<usize>();
    assert!(
        by_check > once,
        "{by_check} walks by each check, {once} once a tick"
    );
}

#[test]
fn two_gates_exceed_the_cap_only_by_actions_no_report_shows_yet() {
    let mut world = World::new();
    let (mut one, mut two) = (gate(), gate());
    let handoff = |world: &World, at: u32, id: u8| {
        let record = &world.records[&shard(at)];
        Command::Handoff {
            id: operation(id),
            shard: shard(at),
            generation: record.generation,
            attempts: record.attempts,
        }
    };
    let command = handoff(&world, 1, 1);
    let first = tick(&mut one, &mut world, vec![command]);
    let command = handoff(&world, 2, 2);
    let second = tick(&mut two, &mut world, vec![command]);
    assert_eq!(first.admitted.len() + second.admitted.len(), 2);
    world.entry(1).exit = exit(operation(1), ExitStatus::Received);
    world.entry(2).exit = exit(operation(2), ExitStatus::Received);
    world.later(5);
    let observation = world.observation();
    for gate in [&one, &two] {
        assert_eq!(gate.flight(&observation).hosts, [host(1), host(2)]);
    }
    let command = handoff(&world, 3, 3);
    let third = tick(&mut two, &mut world, vec![command]);
    assert_eq!(third.decisions, [Decision::Refused(Reason::HostCap)]);
    let command = handoff(&world, 4, 4);
    let fourth = tick(&mut one, &mut world, vec![command]);
    assert_eq!(fourth.decisions, [Decision::Refused(Reason::HostCap)]);
}

#[test]
fn an_abandoned_action_frees_its_slot() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    let id = first.admitted[0].id;
    world.later(1);
    let commands = vec![
        Command::Abandon { id },
        Command::Abandon { id: operation(3) },
    ];
    let abandoned = tick(&mut gate, &mut world, commands);
    assert_eq!(
        abandoned.decisions,
        [Decision::Accepted, Decision::Refused(Reason::Unknown)]
    );
    assert!(gate.unreleased().all(|action| action.id != id));
}

#[test]
fn the_bounds_refuse_a_zero_cap_or_time_and_a_progress_or_hold_alarm_bound_within_the_window() {
    assert_eq!(
        Bounds::new(0, 1, 1, 2, 1, 1, 0, u64::MAX),
        Err(BoundsError::Hosts)
    );
    assert_eq!(
        Bounds::new(1, 0, 1, 2, 1, 1, 0, u64::MAX),
        Err(BoundsError::Handoffs)
    );
    assert_eq!(
        Bounds::new(1, 1, 0, 2, 1, 1, 0, u64::MAX),
        Err(BoundsError::Window)
    );
    assert_eq!(
        Bounds::new(1, 1, 2, 2, 1, 1, 0, u64::MAX),
        Err(BoundsError::Progress)
    );
    assert_eq!(
        Bounds::new(1, 1, 1, 2, 0, 1, 0, u64::MAX),
        Err(BoundsError::HoldAlarm)
    );
    assert_eq!(
        Bounds::new(1, 1, 2, 3, 1, 1, 0, u64::MAX),
        Err(BoundsError::HoldAlarm)
    );
    assert_eq!(Bounds::new(1, 1, 1, 2, 1, 0, 0, 0), Err(BoundsError::Retry));
    assert_eq!(
        Bounds::new(1, 1, 1, 2, 1, 1, 0, 0),
        Err(BoundsError::Authorization)
    );
    assert!(Bounds::new(1, 1, 1, 2, 1, 1, 0, 1).is_ok());
    assert!(Bounds::new(1, 1, 1, 2, 1, 1, 0, u64::MAX).is_ok());
}

#[test]
fn the_gate_takes_no_store_client_or_device_handle() {
    let sources = [
        include_str!("../rollout/gate.rs"),
        include_str!("../rollout/grade.rs"),
        include_str!("../rollout/formats.rs"),
    ];
    let handles = [
        "store::Client",
        "restart::Device",
        "Reconciler<",
        "StandbyGate",
        "OperatorRelease",
        "loss::Provider",
        "attachments::ControlPlane",
        "sources::Attacher",
        "VolumeSource",
        "InstanceSource",
        "ReportSource",
    ];
    for source in sources {
        for handle in handles {
            assert!(!source.contains(handle), "{handle}");
        }
    }
}

#[test]
fn the_state_and_reason_tables_list_each_variant_once() {
    for (at, state) in State::ALL.iter().enumerate() {
        assert_eq!(*state as usize, at);
    }
    for (at, reason) in Reason::ALL.iter().enumerate() {
        assert_eq!(*reason as usize, at);
    }
}

#[test]
fn a_fleet_of_the_base_beside_the_receipt_reader_first_build_reads_every_receipt_either_stores() {
    let current = FormatSet::current();
    let receipts = |reads, writes| with_row(current, Family::Receipt, Versions { reads, writes });
    for written in [3, 4] {
        let writer = receipts((1, written), (1, written));
        assert_eq!(
            compatible(&current, &writer, false),
            Ok(()),
            "writes to {written}"
        );
        assert_eq!(
            compatible(&writer, &current, false),
            Ok(()),
            "writes to {written}"
        );
        let short = receipts((1, written - 1), (1, 1));
        let refused = Err(FormatRefusal::PresentReads(Family::Receipt));
        assert_eq!(
            compatible(&short, &writer, false),
            refused,
            "writes to {written}"
        );
    }
    let writer = receipts((1, 3), (1, 3));
    for highest in [1, 2] {
        let base = receipts((1, highest), (1, 1));
        assert_eq!(
            compatible(&base, &current, false),
            Ok(()),
            "reads to {highest}"
        );
        assert_eq!(
            compatible(&current, &base, false),
            Ok(()),
            "reads to {highest}"
        );
        let refused = (
            Err(FormatRefusal::PresentReads(Family::Receipt)),
            Err(FormatRefusal::TargetReads(Family::Receipt)),
        );
        let paired = (
            compatible(&base, &writer, false),
            compatible(&writer, &base, false),
        );
        assert_eq!(paired, refused, "reads to {highest}");
    }
    let own = Versions {
        reads: (1, 4),
        writes: (1, 1),
    };
    assert_eq!(current.versions(Family::Receipt), own);
    use crate::failover::loss::write_max;
    let highest = [
        ([1, 1, 1], 1),
        ([2, 1, 1], 2),
        ([1, 3, 1], 3),
        ([1, 1, 4], 4),
        ([2, 3, 4], 4),
    ];
    for (ceilings, written) in highest {
        assert_eq!(write_max(ceilings), written, "{ceilings:?}");
    }
}

#[test]
fn a_restart_that_completes_while_its_shard_s_fence_is_capped_is_verified_and_halts_nothing() {
    let mut world = solo();
    let mut gate = gate();
    let first = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let action = first.admitted[0];
    world.capped.push(action.shard.0);
    world.complete(&action);
    world.later(20);
    let within = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(within.state, State::Halted, "{:?}", within.reason);
    world.later(10_001);
    let capped = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(capped.state, State::Halted, "{:?}", capped.reason);
    world.capped.clear();
    world.later(20);
    let cleared = tick(&mut gate, &mut world, Vec::new());
    assert_ne!(cleared.state, State::Halted, "{:?}", cleared.reason);
    assert_eq!(gate.halt(), None);
}

/// UNSENT across a handover: a restart that its gate admitted with no copy attempted halts at the progress bound.
/// On the live gate an accepted `Resume` starts the row's bound anew. A gate that takes the row with its
/// predecessor's record admitted no row of its own, so its `Resume` leaves the bound and the next tick halts
/// again. A record that keeps the mark gives the successor's `Resume` a second bound for a copy it cannot
/// account for.
#[test]
fn a_resume_renews_the_bound_of_an_unsent_restart_on_its_own_gate_and_not_on_a_successor_s() {
    for handed in [false, true] {
        let mut world = solo();
        let mut gate = gate();
        let first = gate.tick(&world.observation(), vec![start(A, release(1, NEW))]);
        assert_eq!(admitted_pairs(&first), [(1, 1)]);
        let halted = (State::Halted, Some(Reason::ProgressUnverified));
        let mut read = (first.state, first.reason);
        for _ in 0..6 {
            if read == halted {
                break;
            }
            world.later(10_000);
            let outcome = gate.tick(&world.observation(), Vec::new());
            read = (outcome.state, outcome.reason);
        }
        assert_eq!(read, halted, "handed {handed}");
        if handed {
            let mut heir = Gate::new(bounds());
            let record = gate.handover();
            heir.rebuild(gate.logged(), [], record, world.now_us)
                .unwrap();
            gate = heir;
        }
        world.later(1);
        let resumed = gate.tick(&world.observation(), vec![resumption()]);
        assert_eq!(resumed.decisions, [Decision::Accepted], "handed {handed}");
        world.later(1);
        gate.tick(&world.observation(), vec![renewal(A, release(1, NEW), 1)]);
        world.later(20);
        let next = gate.tick(&world.observation(), Vec::new());
        let read = (next.state, next.reason);
        let again = gate.halt() == Some(Reason::ProgressUnverified);
        assert_eq!(again, handed, "handed {handed}: {read:?}");
    }
}
