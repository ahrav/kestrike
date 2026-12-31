//! REPORT-STEP: the deploy gate holds a step of the report's schema to the order of its two builds by its own
//! comparison of each reported build with the target. The build ahead of the step reads the later schema and writes
//! the earlier one, and the build behind it writes the later one. A `Start` that would install a release onto the
//! writer is refused `Incompatible` beside a fresh report of a build that reads no report of the later schema
//! (`PresentReads`). A `Rollback` that would install one off the writer is refused `Incompatible` beside a fresh
//! report of the writer, where the target reads no report of that schema (`TargetReads`). A host with no fresh
//! report, under no restart of its own, is passed over at the command; the gate then admits no restart of the wave
//! while that host's build is unknown, which the cases read as `Held`, `Stale`, and the host's first fresh report
//! of a build that reads no report of the target halts the wave.
//!
//! The gate these cases reject: one whose comparison of a reported build with the target passes the report's row,
//! at the command or at the halt, while [`compatible`] still refuses the two sets. The gate's cases over a reported
//! build compare other families, and the cases of the report's row call [`compatible`] itself.

use super::baseline::rollback_of;
use super::gate::{Make, admitted_pairs, solo, tick, with_row};
use super::*;

const THIRD: [u8; 32] = [0x35; 32];

/// The builds of this build's step of the report's schema, the other rows as this build's: a build that reads to
/// the schema below this build's and writes it, the reader ahead of the step, and this build, the writer.
fn step() -> (FormatSet, FormatSet, FormatSet) {
    let current = FormatSet::current();
    let report = current.versions(Family::Report);
    let (low, written) = (report.reads.0, report.writes.1);
    let below = |high: u32| Versions {
        reads: (low, high),
        writes: (written - 1, written - 1),
    };
    let unread = with_row(current, Family::Report, below(written - 1));
    let reader = with_row(current, Family::Report, below(written));
    (unread, reader, current)
}

/// The tick that takes `command` for a release toward a build of `target` while each host reports a build of
/// `present`.
fn sent(command: Make, present: FormatSet, target: FormatSet) -> (Gate, TickOutcome) {
    let (mut gate, mut world) = (gate(), solo());
    let mut release = release(1, NEW);
    release.formats = vec![(OLD, present), (NEW, target)];
    let outcome = tick(&mut gate, &mut world, vec![command(release)]);
    (gate, outcome)
}

fn refused(refusal: FormatRefusal) -> (Vec<Decision>, Vec<Option<Detail>>) {
    let detail = Detail::Incompatible {
        host: host(1),
        digest: OLD,
        refusal,
    };
    (
        vec![Decision::Refused(Reason::Incompatible)],
        vec![Some(detail)],
    )
}

#[test]
fn a_start_onto_the_writer_of_a_report_schema_and_a_rollback_off_it_pass_beside_its_readers_alone()
{
    let (unread, reader, writer) = step();
    let report = Family::Report;
    let wave: Make = |release| start(A, release);
    let refusals = [
        (wave, unread, writer, FormatRefusal::PresentReads(report)),
        (
            rollback_of,
            writer,
            unread,
            FormatRefusal::TargetReads(report),
        ),
    ];
    for (command, present, target, refusal) in refusals {
        let (gate, outcome) = sent(command, present, target);
        assert_eq!((outcome.decisions, outcome.details), refused(refusal));
        assert!(outcome.admitted.is_empty());
        assert!(gate.members().is_none(), "the gate installs no release");
    }
    let joined = [
        (wave, reader, writer),
        (rollback_of, writer, reader),
        (rollback_of, reader, unread),
    ];
    for (command, present, target) in joined {
        let (_, outcome) = sent(command, present, target);
        assert_eq!(outcome.decisions, [Decision::Accepted]);
        assert_eq!(admitted_pairs(&outcome), [(1, 1)]);
    }
}

/// The pairs of state and reason and the admissions of three ticks: a `Start` onto the writer while host 3 holds
/// no fresh report, a tick behind it, and the tick on which host 3's report of a build of `quiet` is fresh.
fn beside_a_quiet_host(quiet: FormatSet) -> [(State, Option<Reason>, usize); 3] {
    let (_, reader, writer) = step();
    let (mut gate, mut world) = (gate(), World::new());
    let silent = world.hosts.get_mut(&host(3)).unwrap();
    (silent.digest, silent.fresh) = (Some(THIRD), false);
    let mut release = release(1, NEW);
    release.formats = vec![(OLD, reader), (NEW, writer), (THIRD, quiet)];
    let begun = tick(&mut gate, &mut world, vec![start(A, release)]);
    assert_eq!(begun.decisions, [Decision::Accepted]);
    world.later(20);
    let held = tick(&mut gate, &mut world, Vec::new());
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    world.later(20);
    let read = tick(&mut gate, &mut world, Vec::new());
    [begun, held, read].map(|outcome| (outcome.state, outcome.reason, outcome.admitted.len()))
}

#[test]
fn a_host_with_no_fresh_report_holds_the_wave_and_its_first_report_of_a_build_that_reads_no_report_of_the_target_halts_it()
 {
    let (unread, reader, _) = step();
    let held = (State::Held, Some(Reason::Stale), 0);
    let halted = (State::Halted, Some(Reason::Incompatible), 0);
    assert_eq!(beside_a_quiet_host(unread), [held, held, halted]);
    assert_eq!(
        beside_a_quiet_host(reader),
        [held, held, (State::Admitting, None, 1)]
    );
}
