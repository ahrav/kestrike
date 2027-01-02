//! Each table fixes the expected answers for a rule version, so the test fails if an answer changes under the same
//! version.

use super::baseline::rollback_of;
use super::gate::{Make, with_row};
use super::*;
use crate::failover::report::{Hold, Refusal};
use crate::failover::rollout::grade;
use crate::failover::single_reach::{
    GENERATION_WAIT_US, WAIT_CEILINGS, WAIT_COVERS, WAIT_VERSION, WINDOW_MAX_US,
};
use crate::storage::{LoadRefusal, SUFFIX_BOUND_VERSION, SUFFIX_BOUNDS_CHARGED};
use crate::version::family_row;

const WAIT: Family = Family::GenerationWait;

fn waits(reads: (u32, u32), version: u32) -> FormatSet {
    let writes = (version, version);
    with_row(FormatSet::current(), WAIT, Versions { reads, writes })
}

#[test]
fn the_window_ceiling_and_the_generation_wait_stand_beside_their_version() {
    const CEILINGS: [(u32, u64); 1] = [(1, 10_000_000)];
    assert_eq!(
        WAIT_CEILINGS, CEILINGS,
        "a row of `single_reach::WAIT_CEILINGS` changed: a version keeps the ceiling it was declared with, a \
         higher ceiling takes a new row and a new `WAIT_VERSION`"
    );
    let kept = (WAIT_VERSION, WINDOW_MAX_US, GENERATION_WAIT_US, WAIT_COVERS);
    assert_eq!(
        kept,
        (1, 10_000_000, 20_000_000, (1, 1)),
        "`WINDOW_MAX_US`, `GENERATION_WAIT_US` or `WAIT_COVERS` changed under `single_reach::WAIT_VERSION` \
         {WAIT_VERSION}: a ceiling above the version's row takes a new version, and a wait that no longer \
         outlasts a row leaves that version out of `WAIT_COVERS`"
    );
    let (fastest, slowest) = (1_000_000 - 226_000, 1_000_000 + 226_000);
    for version in WAIT_COVERS.0..=WAIT_COVERS.1 {
        let row = CEILINGS.iter().find(|row| row.0 == version);
        let (_, ceiling) = row.expect("each covered version has its literal ceiling");
        assert!(
            GENERATION_WAIT_US * fastest > ceiling * slowest,
            "version {version}: `GENERATION_WAIT_US` on the fastest clock outlasts {ceiling} us on the slowest"
        );
    }
    let (_, own) = CEILINGS[0];
    assert!(
        WINDOW_MAX_US <= own,
        "this build's ceiling stays within its version's row"
    );
    let versions = FormatSet::current().versions(WAIT);
    assert_eq!((versions.reads, versions.writes), ((1, 1), (1, 1)));
    assert!(!WAIT.loop_rule());
}

type Uncovered = (&'static str, FormatSet, FormatRefusal, FormatRefusal);

fn uncovered() -> [Uncovered; 2] {
    let (present, target) = (
        FormatRefusal::PresentReads(WAIT),
        FormatRefusal::TargetReads(WAIT),
    );
    let above = WAIT_COVERS.1 + 1;
    [
        (
            "a build whose window ceiling this build's wait does not cover",
            waits((WAIT_COVERS.0, above), above),
            present,
            target,
        ),
        (
            "a build whose wait covers its own ceiling alone",
            waits((above, above), above),
            present,
            present,
        ),
    ]
}

fn commands() -> [(Make, &'static str); 2] {
    [
        (|release| start(A, release), "start"),
        (rollback_of, "rollback"),
    ]
}

fn decided(command: Make, present: FormatSet, target: FormatSet) -> (TickOutcome, bool) {
    let (mut gate, mut world) = (gate(), solo());
    let mut release = release(1, NEW);
    release.formats = vec![(OLD, present), (NEW, target)];
    let outcome = tick(&mut gate, &mut world, vec![command(release)]);
    (outcome, gate.members().is_some())
}

const ADMITTED: &str = "a wave was admitted beside a build whose window the wait does not cover";

/// Each case names a present build, a target build, and the expected `FormatRefusal`.
type Pair = (String, FormatSet, FormatSet, FormatRefusal);

/// `unrefused` reports each `Start` or `Rollback` whose outcome or installation state differs from the pair's
/// expected refusal.
fn unrefused(pairs: &[Pair], admitted: &str) -> Vec<String> {
    let mut failures = Vec::new();
    for (name, present, target, refusal) in pairs {
        for (command, kind) in commands() {
            let (outcome, installed) = decided(command, *present, *target);
            let detail = Detail::Incompatible {
                host: host(1),
                digest: OLD,
                refusal: *refusal,
            };
            let refused = outcome.decisions == [Decision::Refused(Reason::Incompatible)]
                && outcome.details == [Some(detail)]
                && outcome.admitted.is_empty()
                && !installed;
            let accepted = outcome.decisions == [Decision::Accepted]
                && outcome.details == [None]
                && admitted_pairs(&outcome) == [(1, 1)]
                && installed;
            let read = match (refused, accepted) {
                (true, _) => continue,
                (false, true) => admitted,
                (false, false) => "the command read neither the row's refusal nor an admission",
            };
            failures.push(format!("{read}: {kind} with {name}"));
        }
    }
    failures
}

fn wait_failures() -> Vec<String> {
    let current = FormatSet::current();
    let mut pairs = Vec::new();
    for (name, other, onto, back) in uncovered() {
        let target = format!("the other build as target: {name}");
        let present = format!("the other build as present: {name}");
        pairs.push((target, current, other, onto));
        pairs.push((present, other, current, back));
    }
    unrefused(&pairs, ADMITTED)
}

#[test]
fn two_host_builds_of_which_one_s_wait_does_not_cover_the_other_s_window_are_refused_in_both_roles()
{
    let current = FormatSet::current();
    for (name, other, onto, back) in uncovered() {
        for rollback in [false, true] {
            let read = compatible(&current, &other, rollback);
            assert_eq!(read, Err(onto), "{name}, rollback {rollback}");
            let read = compatible(&other, &current, rollback);
            assert_eq!(read, Err(back), "{name}, rollback {rollback}");
        }
    }
    assert_eq!(wait_failures(), Vec::<String>::new());
    let above = WAIT_COVERS.1 + 1;
    let wider = waits((WAIT_COVERS.0, above), WAIT_VERSION);
    let later = waits((WAIT_COVERS.0, above), above);
    let pairs = [
        (current, wider),
        (wider, current),
        (wider, later),
        (later, wider),
    ];
    for (present, target) in pairs {
        for (command, kind) in commands() {
            let rollback = kind == "rollback";
            assert_eq!(compatible(&present, &target, rollback), Ok(()), "{kind}");
            let (outcome, installed) = decided(command, present, target);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}");
            assert_eq!(outcome.details, [None], "{kind}");
            assert!(installed, "{kind}");
        }
    }
}

#[test]
fn control_the_generation_wait_s_row_taken_out_admits_each_pair_that_this_row_alone_refuses() {
    let failures = with_plant(Plant::HostRowOut(WAIT), wait_failures);
    let violation = "a wave was admitted beside a build whose window the wait does not cover";
    assert_eq!(violation, ADMITTED);
    let expected: Vec<String> = (uncovered().iter())
        .flat_map(|(name, ..)| {
            ["target", "present"].into_iter().flat_map(move |role| {
                ["start", "rollback"].map(|kind| {
                    format!("{violation}: {kind} with the other build as {role}: {name}")
                })
            })
        })
        .collect();
    assert_eq!(expected.len(), 8);
    assert_eq!(failures, expected);
    let kept = with_plant(Plant::HostRowOut(Family::Probe), wait_failures);
    assert_eq!(kept, Vec::<String>::new());
}

const BOUND: Family = Family::SuffixBound;

fn bound_row(reads: (u32, u32), version: u32) -> FormatSet {
    let writes = (version, version);
    with_row(FormatSet::current(), BOUND, Versions { reads, writes })
}

fn bound_builds() -> [FormatSet; 3] {
    [
        bound_row((1, 1), 1),
        bound_row((1, 2), 1),
        bound_row((1, 2), 2),
    ]
}

#[test]
fn the_suffix_bound_line_that_step_11_appends_for_a_landed_build_of_one_bound_is_this_build_s_row()
{
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/runbooks/failover/RB-activation.md");
    let guide = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let row = family_row("SuffixBound", FormatSet::current().versions(BOUND));
    let appended = guide.matches(&format!("append the line `{row}`")).count();
    assert_eq!(
        appended, 1,
        "the guide lists a landed build that records every delta block by the row this build states: {row}"
    );
}

const UNCHARGED: &str = "a wave was admitted beside a build that charges a warm start less than the other build records";

fn bound_failures() -> Vec<String> {
    let [older, _, writer] = bound_builds();
    let (present, target) = (
        FormatRefusal::PresentReads(BOUND),
        FormatRefusal::TargetReads(BOUND),
    );
    let pairs = [
        (
            "the older build as target".to_owned(),
            writer,
            older,
            target,
        ),
        (
            "the older build as present".to_owned(),
            older,
            writer,
            present,
        ),
    ];
    unrefused(&pairs, UNCHARGED)
}

#[test]
fn a_build_that_charges_a_start_the_records_of_1_027_blocks_is_refused_beside_one_that_records_to_the_region_s_end()
 {
    let [older, reader, writer] = bound_builds();
    let rows = [(1, reader), (2, writer)];
    let own = rows.iter().find(|row| row.0 == SUFFIX_BOUND_VERSION);
    let (_, own) = own
        .expect("each version of `suffix::BOUND_VERSION` has the row of the build that writes it");
    assert_eq!(
        FormatSet::current(),
        *own,
        "this build reads `delta_replay::BOUNDS_CHARGED` and writes `suffix::BOUND_VERSION`"
    );
    assert_eq!(SUFFIX_BOUNDS_CHARGED, (1, 2));
    assert!(!BOUND.loop_rule());
    for rollback in [false, true] {
        assert_eq!(
            compatible(&older, &writer, rollback),
            Err(FormatRefusal::PresentReads(BOUND)),
            "rollback {rollback}"
        );
        assert_eq!(
            compatible(&writer, &older, rollback),
            Err(FormatRefusal::TargetReads(BOUND)),
            "rollback {rollback}"
        );
    }
    assert_eq!(bound_failures(), Vec::<String>::new());
    let pairs = [
        (older, reader, "the older build under the reader"),
        (reader, older, "the reader under the older build"),
        (reader, writer, "the reader under the writer"),
        (writer, reader, "the writer under the reader"),
    ];
    for (present, target, pair) in pairs {
        for (command, kind) in commands() {
            let rollback = kind == "rollback";
            assert_eq!(
                compatible(&present, &target, rollback),
                Ok(()),
                "{kind}: {pair}"
            );
            let (outcome, installed) = decided(command, present, target);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}: {pair}");
            assert_eq!(outcome.details, [None], "{kind}: {pair}");
            assert!(installed, "{kind}: {pair}");
        }
    }
}

#[test]
fn control_the_suffix_bound_s_row_taken_out_admits_the_older_build_beside_one_that_records_to_the_region_s_end()
 {
    let failures = with_plant(Plant::HostRowOut(BOUND), bound_failures);
    let violation = "a wave was admitted beside a build that charges a warm start less than the other build records";
    assert_eq!(violation, UNCHARGED);
    let expected: Vec<String> = ["target", "present"]
        .into_iter()
        .flat_map(|role| {
            ["start", "rollback"]
                .map(|kind| format!("{violation}: {kind} with the older build as {role}"))
        })
        .collect();
    assert_eq!(expected.len(), 4);
    assert_eq!(failures, expected);
    for other in [WAIT, Family::Probe] {
        let kept = with_plant(Plant::HostRowOut(other), bound_failures);
        assert_eq!(kept, Vec::<String>::new(), "{other:?}");
    }
}

const RUN: Family = Family::SuffixRun;

fn run_row(reads: (u32, u32), version: u32) -> FormatSet {
    let writes = (version, version);
    with_row(FormatSet::current(), RUN, Versions { reads, writes })
}

fn run_readers() -> [(&'static str, FormatSet); 4] {
    [
        ("the landed writer of run form 2", run_row((0, 2), 2)),
        ("the landed reader of run forms 0 to 2", run_row((0, 2), 0)),
        ("a reader of run forms 0 to 1", run_row((0, 1), 0)),
        ("a reader of single blocks", run_row((0, 0), 0)),
    ]
}

const SHORT_READ: &str =
    "a wave was admitted beside a build that reads a shorter command than the other build writes";

fn run_failures() -> Vec<String> {
    let long = run_row((0, 3), 3);
    let (present, target) = (
        FormatRefusal::PresentReads(RUN),
        FormatRefusal::TargetReads(RUN),
    );
    let mut pairs = Vec::new();
    for (name, less) in run_readers() {
        let as_present = format!("the writer of run form 3 as present: {name}");
        let as_target = format!("the writer of run form 3 as target: {name}");
        pairs.push((as_present, long, less, target));
        pairs.push((as_target, less, long, present));
    }
    unrefused(&pairs, SHORT_READ)
}

#[test]
fn a_writer_of_run_form_3_is_refused_beside_each_build_that_reads_less_in_both_roles_and_stands_beside_the_reader_of_longer_commands()
 {
    let this = short_reader();
    assert!(!RUN.loop_rule());
    let long = run_row((0, 3), 3);
    for (name, less) in run_readers() {
        for (writer, written) in [(long, "form 3"), (this, "forms 2 and 3")] {
            for rollback in [false, true] {
                assert_eq!(
                    compatible(&writer, &less, rollback),
                    Err(FormatRefusal::TargetReads(RUN)),
                    "{written}: {name} as target, rollback {rollback}"
                );
                assert_eq!(
                    compatible(&less, &writer, rollback),
                    Err(FormatRefusal::PresentReads(RUN)),
                    "{written}: {name} as present, rollback {rollback}"
                );
            }
        }
    }
    assert_eq!(run_failures(), Vec::<String>::new());
    let padding = run_row((0, 4), 4);
    let reader = run_row((0, 3), 2);
    for rollback in [false, true] {
        assert_eq!(
            compatible(&padding, &reader, rollback),
            Err(FormatRefusal::TargetReads(RUN)),
            "a reader of run forms 0 to 3 as the target of a writer of pads, rollback {rollback}"
        );
        assert_eq!(
            compatible(&reader, &padding, rollback),
            Err(FormatRefusal::PresentReads(RUN)),
            "a reader of run forms 0 to 3 as present under a writer of pads, rollback {rollback}"
        );
    }
    let pairs = [
        (
            this,
            long,
            "the reader of short removals under the writer of run form 3",
        ),
        (
            long,
            this,
            "the writer of run form 3 under the reader of short removals",
        ),
        (
            this,
            reader,
            "the reader of short removals under the reader of longer commands",
        ),
        (
            reader,
            this,
            "the reader of longer commands under the reader of short removals",
        ),
        (long, reader, "the writer of run form 3 under that reader"),
        (reader, long, "that reader under the writer of run form 3"),
        (
            this,
            padding,
            "the reader of short removals under the writer of pads",
        ),
        (
            padding,
            this,
            "the writer of pads under the reader of short removals",
        ),
    ];
    for (present, target, pair) in pairs {
        for (command, kind) in commands() {
            let rollback = kind == "rollback";
            assert_eq!(
                compatible(&present, &target, rollback),
                Ok(()),
                "{kind}: {pair}"
            );
            let (outcome, installed) = decided(command, present, target);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}: {pair}");
            assert_eq!(outcome.details, [None], "{kind}: {pair}");
            assert!(installed, "{kind}: {pair}");
        }
    }
}

#[test]
fn control_the_suffix_run_s_row_taken_out_admits_a_writer_of_run_form_3_beside_each_build_that_reads_less()
 {
    let failures = with_plant(Plant::HostRowOut(RUN), run_failures);
    let expected: Vec<String> = (run_readers().iter())
        .flat_map(|(name, _)| {
            ["present", "target"].into_iter().flat_map(move |role| {
                ["start", "rollback"].map(|kind| {
                    format!("{SHORT_READ}: {kind} with the writer of run form 3 as {role}: {name}")
                })
            })
        })
        .collect();
    assert_eq!(expected.len(), 16);
    assert_eq!(failures, expected);
    for other in [BOUND, Family::Probe] {
        let kept = with_plant(Plant::HostRowOut(other), run_failures);
        assert_eq!(kept, Vec::<String>::new(), "{other:?}");
    }
}

const PAGE_FAMILIES: [Family; 3] = [Family::RecordHeader, Family::CheckpointUnit, RUN];

fn page_build(reads: &[Family], writes: &[Family]) -> FormatSet {
    let rows = [
        (Family::RecordHeader, (3, 3), (3, 3), 4),
        (Family::CheckpointUnit, (0, 3), (3, 3), 4),
        (RUN, (0, 4), (2, 3), 5),
    ];
    (rows.into_iter()).fold(
        FormatSet::current(),
        |set, (family, read, written, page)| {
            let top = |list: &[Family], plain| if list.contains(&family) { page } else { plain };
            let versions = Versions {
                reads: (read.0, top(reads, read.1)),
                writes: (written.0, top(writes, written.1)),
            };
            with_row(set, family, versions)
        },
    )
}

fn page_builds() -> [FormatSet; 3] {
    [
        page_build(&[], &[]),
        page_build(&PAGE_FAMILIES, &[]),
        page_build(&PAGE_FAMILIES, &PAGE_FAMILIES),
    ]
}

const UNREAD_PAGE: &str = "a wave was admitted beside a build that reads less of a shared page than the other build writes";

fn page_pairs() -> Vec<Pair> {
    let [unread, _, writer] = page_builds();
    let mut builds = vec![(
        "every form".to_owned(),
        unread,
        writer,
        Family::RecordHeader,
    )];
    for family in PAGE_FAMILIES {
        let others: Vec<Family> = (PAGE_FAMILIES.into_iter())
            .filter(|other| *other != family)
            .collect();
        builds.push((
            format!("the form of {family:?} alone"),
            page_build(&others, &[]),
            page_build(&PAGE_FAMILIES, &[family]),
            family,
        ));
    }
    (builds.into_iter())
        .flat_map(|(form, less, writes, family)| {
            [
                (
                    format!("a writer of {form} as present"),
                    writes,
                    less,
                    FormatRefusal::TargetReads(family),
                ),
                (
                    format!("a writer of {form} as target"),
                    less,
                    writes,
                    FormatRefusal::PresentReads(family),
                ),
            ]
        })
        .collect()
}

#[test]
fn a_writer_of_a_shared_page_is_refused_beside_each_build_that_reads_less_of_it_and_this_reader_stands_beside_both()
 {
    let [unread, reader, writer] = page_builds();
    let this = short_reader();
    assert_eq!(unrefused(&page_pairs(), UNREAD_PAGE), Vec::<String>::new());
    for (present, target, pair) in [
        (this, writer, "the writer over the reader of short removals"),
        (writer, this, "the reader of short removals over the writer"),
        (
            unread,
            this,
            "the reader of short removals over a build that reads none",
        ),
        (
            this,
            unread,
            "a build that reads none over the reader of short removals",
        ),
    ] {
        for (command, kind) in commands() {
            let (outcome, installed) = decided(command, present, target);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}: {pair}");
            assert_eq!(admitted_pairs(&outcome), [(1, 1)], "{kind}: {pair}");
            assert!(installed, "{kind}: {pair}");
        }
    }
    let later = |page: FormatSet| {
        let Versions { reads, writes } = page.versions(RUN);
        let reads = (reads.0, 7);
        with_row(page, RUN, Versions { reads, writes })
    };
    let expected = (later(reader), later(writer));
    let sharing = this.sharing(true, true);
    assert_eq!((this, sharing.shortening(true, false)), expected);
}

#[test]
fn a_standby_s_build_that_reads_less_of_a_shared_page_refuses_its_writer_as_target_and_as_present()
{
    const STANDBY: [u8; 32] = [0x3C; 32];
    let [unread, reader, writer] = page_builds();
    let header = Family::RecordHeader;
    let (present, target) = (
        FormatRefusal::PresentReads(header),
        FormatRefusal::TargetReads(header),
    );
    for (onto, standby, refusal) in [
        (writer, unread, Some(present)),
        (unread, writer, Some(target)),
        (writer, reader, None),
        (reader, writer, None),
        (reader, unread, None),
    ] {
        for (command, kind) in commands() {
            let (mut gate, mut world) = (gate(), solo());
            let record = &world.records[&shard(1)];
            assert_eq!((record.owner, record.standby), (host(1), Some(host(3))));
            world.hosts.get_mut(&host(3)).unwrap().digest = Some(STANDBY);
            let mut release = release(1, NEW);
            release.formats = vec![(OLD, reader), (NEW, onto), (STANDBY, standby)];
            let outcome = tick(&mut gate, &mut world, vec![command(release)]);
            let detail = refusal.map(|refusal| Detail::Incompatible {
                host: host(3),
                digest: STANDBY,
                refusal,
            });
            let decision = match detail {
                Some(_) => Decision::Refused(Reason::Incompatible),
                None => Decision::Accepted,
            };
            let what = format!("{kind} with {refusal:?}");
            assert_eq!(outcome.decisions, [decision], "{what}");
            assert_eq!(outcome.details, [detail], "{what}");
            assert_eq!(outcome.admitted.is_empty(), detail.is_some(), "{what}");
            assert_eq!(gate.members().is_some(), detail.is_none(), "{what}");
        }
    }
}

#[test]
fn control_a_shared_page_s_row_taken_out_admits_the_writer_of_its_form() {
    for family in PAGE_FAMILIES {
        let failures = with_plant(Plant::HostRowOut(family), || {
            unrefused(&page_pairs(), UNREAD_PAGE)
        });
        let lines = |read: &str, form: &str| -> Vec<String> {
            (["present", "target"].into_iter())
                .flat_map(|role| {
                    ["start", "rollback"]
                        .map(|kind| format!("{read}: {kind} with a writer of {form} as {role}"))
                })
                .collect()
        };
        let named = "the command read neither the row's refusal nor an admission";
        let violation = "a wave was admitted beside a build that reads less of a shared page than the other build writes";
        assert_eq!(violation, UNREAD_PAGE);
        let mut expected = match family {
            Family::RecordHeader => lines(named, "every form"),
            _ => Vec::new(),
        };
        expected.extend(lines(violation, &format!("the form of {family:?} alone")));
        assert_eq!(failures, expected, "{family:?}");
    }
}

fn move_builds() -> [FormatSet; 3] {
    let page = page_build(&PAGE_FAMILIES, &PAGE_FAMILIES);
    let run = |reads, writes| {
        let versions = Versions {
            reads: (0, reads),
            writes: (2, writes),
        };
        with_row(page, RUN, versions)
    };
    [run(5, 5), run(6, 5), run(6, 6)]
}

const UNREAD_MOVE: &str = "a wave was admitted beside a build that would read a MOVE as damage";

fn move_pairs() -> Vec<Pair> {
    let [page, _, mover] = move_builds();
    let named = |role: &str| format!("the writer of a MOVE as {role}");
    vec![
        (
            named("present"),
            mover,
            page,
            FormatRefusal::TargetReads(RUN),
        ),
        (
            named("target"),
            page,
            mover,
            FormatRefusal::PresentReads(RUN),
        ),
    ]
}

#[test]
fn a_writer_of_a_move_is_refused_beside_a_build_that_reads_the_records_with_a_place_alone() {
    let [page, reader, mover] = move_builds();
    let this = short_reader();
    let moving = this.sharing(true, true).moving(true, true);
    assert_eq!(moving, mover);
    assert_eq!(unrefused(&move_pairs(), UNREAD_MOVE), Vec::<String>::new());
    for (present, target, pair) in [
        (
            page,
            this,
            "the reader of short removals over the page's writer",
        ),
        (
            this,
            page,
            "the page's writer over the reader of short removals",
        ),
        (
            this,
            mover,
            "the writer of a MOVE over the reader of short removals",
        ),
        (
            mover,
            this,
            "the reader of short removals over the writer of a MOVE",
        ),
        (
            reader,
            mover,
            "the writer of a MOVE over the page's writer that reads one",
        ),
    ] {
        for (command, kind) in commands() {
            let (outcome, installed) = decided(command, present, target);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}: {pair}");
            assert!(installed, "{kind}: {pair}");
        }
    }
    let failures = with_plant(Plant::HostRowOut(RUN), || {
        unrefused(&move_pairs(), UNREAD_MOVE)
    });
    assert_eq!(failures.len(), 4, "the row's control: {failures:?}");
}

fn short_reader() -> FormatSet {
    let (reads, writes) = ((0, 7), (2, 3));
    with_row(FormatSet::current(), RUN, Versions { reads, writes })
}

fn short_builds() -> [FormatSet; 2] {
    let run = |reads, writes| {
        let (reads, writes) = ((0, reads), (2, writes));
        with_row(FormatSet::current(), RUN, Versions { reads, writes })
    };
    [run(6, 3), run(7, 7)]
}

const UNREAD_SHORT: &str =
    "a wave was admitted beside a build that would read a short removal as damage";

fn short_pairs() -> Vec<Pair> {
    let [reader, writer] = short_builds();
    let named = |role: &str| format!("the writer of a short removal as {role}");
    let (present, target) = (
        FormatRefusal::TargetReads(RUN),
        FormatRefusal::PresentReads(RUN),
    );
    vec![
        (named("present"), writer, reader, present),
        (named("target"), reader, writer, target),
    ]
}

#[test]
fn a_writer_of_a_short_removal_is_refused_beside_a_build_that_reads_up_to_a_move() {
    let [reader, writer] = short_builds();
    let next = short_reader();
    assert_eq!(next.shortening(true, true), writer);
    assert_eq!(
        unrefused(&short_pairs(), UNREAD_SHORT),
        Vec::<String>::new()
    );
    for (present, target, pair) in [
        (
            reader,
            next,
            "the reader of short removals over one up to a MOVE",
        ),
        (
            next,
            reader,
            "a reader up to a MOVE over the reader of short removals",
        ),
        (
            next,
            writer,
            "the writer of short removals over their reader",
        ),
        (
            writer,
            next,
            "the reader of short removals over their writer",
        ),
    ] {
        for (command, kind) in commands() {
            let (outcome, installed) = decided(command, present, target);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}: {pair}");
            assert!(installed, "{kind}: {pair}");
        }
    }
    let failures = with_plant(Plant::HostRowOut(RUN), || {
        unrefused(&short_pairs(), UNREAD_SHORT)
    });
    assert_eq!(failures.len(), 4, "the row's control: {failures:?}");
}

/// The writer of journal commands of several blocks, and the writer of one block a command.
fn command_builds() -> [FormatSet; 2] {
    let run = |reads, writes| {
        let reads = (0, reads);
        with_row(FormatSet::current(), RUN, Versions { reads, writes })
    };
    [run(7, (2, 7)), run(8, (8, 8))]
}

const OTHER_COMMANDS: &str =
    "a wave was admitted beside a build that reads a missing journal block by another rule";

fn command_pairs() -> Vec<Pair> {
    let [several, one] = command_builds();
    let named = |role: &str| format!("the writer of one block a command as {role}");
    let (present, target) = (
        FormatRefusal::TargetReads(RUN),
        FormatRefusal::PresentReads(RUN),
    );
    vec![
        (named("present"), one, several, present),
        (named("target"), several, one, target),
    ]
}

#[test]
fn this_build_s_one_block_a_command_is_refused_beside_a_writer_of_several_and_the_crossing_build_goes_in_beside_both()
 {
    let [several, one] = command_builds();
    assert_eq!(
        FormatSet::current(),
        one,
        "this build writes version 8 alone"
    );
    let reads = (0, 8);
    let crossing = with_row(
        FormatSet::current(),
        RUN,
        Versions {
            reads,
            writes: (0, 7),
        },
    );
    assert_eq!(
        unrefused(&command_pairs(), OTHER_COMMANDS),
        Vec::<String>::new()
    );
    for (present, target, pair) in [
        (
            several,
            crossing,
            "the crossing build over the writer of several",
        ),
        (
            crossing,
            several,
            "the writer of several over the crossing build",
        ),
        (crossing, one, "the writer of one over the crossing build"),
        (one, crossing, "the crossing build over the writer of one"),
    ] {
        for (command, kind) in commands() {
            let (outcome, installed) = decided(command, present, target);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}: {pair}");
            assert!(installed, "{kind}: {pair}");
        }
    }
    let failures = with_plant(Plant::HostRowOut(RUN), || {
        unrefused(&command_pairs(), OTHER_COMMANDS)
    });
    assert_eq!(failures.len(), 4, "the row's control: {failures:?}");
}

type Arrange = fn(&mut World, &Action);

fn graded_behind(saved: bool, arrange: Arrange) -> Grade {
    let (mut gate, mut world) = (gate(), solo());
    if saved {
        super::handed::checkpoint_shard_1(&mut world);
    }
    let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    assert_eq!((action.host, action.shard.0), (host(1), shard(1)));
    assert_eq!(action.saved, saved);
    world.later(20);
    world.complete(&action);
    arrange(&mut world, &action);
    grade(&action, &world.observation(), &bounds())
}

fn record_of(world: &mut World) -> &mut ShardRecord {
    world.records.get_mut(&shard(1)).unwrap()
}

fn account(world: &mut World) -> &mut crate::failover::report::Retention {
    world.entry(1).retention.as_mut().unwrap()
}

fn at_admitted_tenure(world: &mut World, action: &Action) {
    let record = record_of(world);
    (record.attempts, record.checkpoint) = (action.shard.2, None);
    let record = *record;
    world.entries.insert(shard(1), serving_entry(&record));
}

fn unaccounted(world: &mut World, metadata: Option<Metadata>) {
    let entry = world.entry(1);
    (entry.retention, entry.metadata) = (None, metadata);
}

const FULL: Grade = Grade::Healthy { full: true };
const SHORT: Grade = Grade::Inconclusive;
const REFUSED: Grade = Grade::Unhealthy(Reason::RestartRefused);
const DAMAGED: Grade = Grade::Unhealthy(Reason::LoadDamage);

/// Host 3 publishes the standby entry of shard 1 with the supplied `role` in place of the generated entry.
fn standby_in_role(world: &mut World, role: RecordedRole) {
    world.unlisted.push(shard(1));
    let entry = VolumeEntry {
        role: Some(role),
        ..standby_entry(&world.records[&shard(1)])
    };
    world.departed.push((host(3), entry));
}

fn grade_rows() -> Vec<(&'static str, Arrange, Grade)> {
    vec![
        ("the completed restart", |_, _| {}, FULL),
        (
            "no checkpoint of the new tenure",
            |world, _| record_of(world).checkpoint = None,
            Grade::Healthy { full: false },
        ),
        ("no role", |world, _| world.entry(1).role = None, SHORT),
        (
            "the phase parked",
            |world, _| world.entry(1).phase = Some(Phase::Parked),
            SHORT,
        ),
        (
            "no serving state",
            |world, _| world.entry(1).serving = None,
            SHORT,
        ),
        ("withheld", |world, _| world.entry(1).withheld = true, SHORT),
        (
            "an admission refusal",
            |world, _| world.entry(1).refusal = Some(Refusal::Admission),
            SHORT,
        ),
        (
            "the planned withdrawal",
            |world, _| world.entry(1).withdrawal = Some(Withdrawal::Planned),
            SHORT,
        ),
        (
            "a served count of one",
            |world, _| world.entry(1).served = Some(1),
            FULL,
        ),
        (
            "at the end of the observation window of 10 us",
            |world, action| world.now_us = action.admitted_us + 10,
            FULL,
        ),
        (
            "an open entry with no account, no checkpoint named at the admission",
            |world, _| unaccounted(world, Some(Metadata::Open)),
            FULL,
        ),
        (
            "no metadata outcome and no account, no checkpoint named at the admission",
            |world, _| unaccounted(world, None),
            FULL,
        ),
        (
            "a served count of zero",
            |world, _| world.entry(1).served = Some(0),
            SHORT,
        ),
        (
            "no served count",
            |world, _| world.entry(1).served = None,
            SHORT,
        ),
        (
            "no count of read defects",
            |world, _| world.entry(1).read_defects = None,
            SHORT,
        ),
        (
            "the report names the earlier build",
            |world, _| world.hosts.get_mut(&host(1)).unwrap().digest = Some(OLD),
            SHORT,
        ),
        (
            "the report seen at the admission",
            |world, action| {
                let (boot, sequence) = action.seen.unwrap();
                let hosted = world.hosts.get_mut(&host(1)).unwrap();
                (hosted.boot, hosted.sequence) = (boot[0], sequence);
            },
            SHORT,
        ),
        (
            "inside the observation window",
            |world, action| world.now_us = action.admitted_us,
            SHORT,
        ),
        (
            "the record and the entry at the admitted tenure",
            at_admitted_tenure,
            SHORT,
        ),
        (
            "the record names another owner than the host that reports the entry",
            |world, _| {
                let claim = world.entries[&shard(1)];
                world.departed.push((host(1), claim));
                record_of(world).owner = host(2);
            },
            SHORT,
        ),
    ]
}

fn standby_rows() -> Vec<(&'static str, Arrange, Grade)> {
    vec![
        (
            "the record names no standby",
            |world, _| record_of(world).standby = None,
            SHORT,
        ),
        (
            "the shard reads enrolling",
            |world, _| {
                world.states.insert(shard(1), (enrolling(3), None));
            },
            SHORT,
        ),
        (
            "the shard reads its standby unknown",
            |world, _| {
                world
                    .states
                    .insert(shard(1), (ShardState::StandbyUnknown, None));
            },
            SHORT,
        ),
        (
            "the standby's entry republished in the standby role",
            |world, _| standby_in_role(world, RecordedRole::Standby),
            FULL,
        ),
        (
            "the standby's entry reads the role unrecorded",
            |world, _| standby_in_role(world, RecordedRole::Unrecorded),
            SHORT,
        ),
        (
            "the standby's pair is not enrolled",
            |world, _| world.unenrolled.push(shard(1)),
            SHORT,
        ),
        (
            "the standby reports no entry of the shard",
            |world, _| world.unlisted.push(shard(1)),
            SHORT,
        ),
        (
            "the standby's entry names another volume",
            |world, _| world.misplaced.push(shard(1)),
            SHORT,
        ),
        (
            "the standby's entry reads the record as naming another host",
            |world, _| world.unnamed.push((shard(1), Some(false))),
            SHORT,
        ),
        (
            "the standby's entry reads the phase parked",
            |world, _| world.parked.push(shard(1)),
            SHORT,
        ),
        (
            "the standby's entry reads detached",
            |world, _| world.detached.push(shard(1)),
            SHORT,
        ),
        (
            "the standby's report is stale",
            |world, _| world.hosts.get_mut(&host(3)).unwrap().fresh = false,
            SHORT,
        ),
    ]
}

fn pair_rows() -> Vec<(&'static str, Arrange, Grade)> {
    fn retiring(world: &mut World) {
        let row = (
            ShardState::RetirementRequested,
            Some(Blocker::RetirementRequested),
        );
        world.states.insert(shard(3), row);
    }
    fn leaves(world: &mut World, cause: Withdrawal) {
        world.entry(3).withdrawal = Some(cause);
        world.entry(3).serving = Some(Serving::Withdrawn);
    }
    vec![
        (
            "shard 3, which names the host standby: its owner reports no entry of it",
            |world, _| world.unreported.push(shard(3)),
            SHORT,
        ),
        (
            "shard 3: its owner's entry reads no serving state",
            |world, _| world.entry(3).serving = None,
            SHORT,
        ),
        (
            "shard 3: its owner's entry reads withheld",
            |world, _| world.entry(3).withheld = true,
            SHORT,
        ),
        (
            "shard 3: its owner's entry stands one attempt below the record",
            |world, _| world.records.get_mut(&shard(3)).unwrap().attempts += 1,
            SHORT,
        ),
        (
            "shard 3: the host reports no wait entry of it",
            |world, _| world.unlisted.push(shard(3)),
            SHORT,
        ),
        (
            "shard 3: the host's wait entry of it reads the phase parked",
            |world, _| world.parked.push(shard(3)),
            SHORT,
        ),
        (
            "shard 3: its owner's entry reads the planned withdrawal beside present service",
            |world, _| world.entry(3).withdrawal = Some(Withdrawal::Planned),
            FULL,
        ),
        (
            "shard 3: its owner's entry reads the planned withdrawal and the state withdrawn",
            |world, _| leaves(world, Withdrawal::Planned),
            SHORT,
        ),
        (
            "shard 3: its owner's entry reads a withdrawal for a conflict",
            |world, _| leaves(world, Withdrawal::Conflict),
            Grade::Unhealthy(Reason::Withdrawal),
        ),
        (
            "shard 3: a withdrawal that requests a flip, the shard protected",
            |world, _| leaves(world, Withdrawal::Report),
            SHORT,
        ),
        (
            "shard 3: a withdrawal that requests a flip, the shard in a retirement request",
            |world, _| {
                leaves(world, Withdrawal::Report);
                retiring(world);
            },
            FULL,
        ),
        (
            "shard 3: a withdrawal for a conflict, the shard in a retirement request",
            |world, _| {
                leaves(world, Withdrawal::Conflict);
                retiring(world);
            },
            Grade::Unhealthy(Reason::Withdrawal),
        ),
        (
            "shard 3: the record names another standby than the host, its owner out of service",
            |world, _| {
                world.records.get_mut(&shard(3)).unwrap().standby = Some(host(2));
                world.entry(3).serving = None;
            },
            FULL,
        ),
    ]
}

fn unhealthy_rows() -> Vec<(&'static str, Arrange, Grade)> {
    use crate::failover::report::RecoveryKind::{Fresh, Takeover};
    vec![
        (
            "a refused recovery",
            |world, _| world.entry(1).recovery.outcome = Some(RecoveryOutcome::Refused),
            REFUSED,
        ),
        (
            "a hold",
            |world, _| world.entry(1).hold = Some(Hold::Held),
            REFUSED,
        ),
        (
            "a refused fresh recovery with no tenure in the phase starting",
            |world, _| {
                let entry = world.entry(1);
                entry.recovery.outcome = Some(RecoveryOutcome::Refused);
                entry.recovery.kind = Some(Fresh);
                (entry.tenure, entry.phase) = (None, Some(Phase::Starting));
            },
            SHORT,
        ),
        (
            "a withdrawal other than the planned one",
            |world, _| world.entry(1).withdrawal = Some(Withdrawal::Conflict),
            Grade::Unhealthy(Reason::Withdrawal),
        ),
        (
            "slot damage",
            |world, _| world.entry(1).retention = damaged(),
            DAMAGED,
        ),
        (
            "a damaged suffix",
            |world, _| account(world).suffix_damage = 1,
            DAMAGED,
        ),
        (
            "omitted entries",
            |world, _| account(world).omitted = Some(1),
            DAMAGED,
        ),
        (
            "no count of omitted entries",
            |world, _| account(world).omitted = None,
            DAMAGED,
        ),
        (
            "a refused warm load",
            |world, _| world.entry(1).load_refusal = Some(LoadRefusal::Unreadable),
            DAMAGED,
        ),
        (
            "one read defect",
            |world, _| world.entry(1).read_defects = Some(1),
            DAMAGED,
        ),
        (
            "slot damage at the admitted tenure",
            |world, action| {
                at_admitted_tenure(world, action);
                world.entry(1).retention = damaged();
            },
            SHORT,
        ),
        (
            "a takeover's recovery above the admitted attempt count",
            |world, _| world.entry(1).recovery.kind = Some(Takeover),
            Grade::Unhealthy(Reason::Takeover),
        ),
    ]
}

#[test]
fn the_wave_grade_s_answers_stand_beside_its_version() {
    assert_eq!(
        grade::VERSION,
        3,
        "the tables hold the answers of wave grade 3: write the answers of the version this build keeps"
    );
    let saved: Vec<(&'static str, Arrange, Grade)> = vec![
        ("a checkpoint named at the admission", |_, _| {}, FULL),
        (
            "an open entry with no account, a checkpoint named at the admission",
            |world, _| unaccounted(world, Some(Metadata::Open)),
            DAMAGED,
        ),
        (
            "no metadata outcome and no account, a checkpoint named at the admission",
            |world, _| unaccounted(world, None),
            SHORT,
        ),
    ];
    let unsaved = [grade_rows(), standby_rows(), pair_rows(), unhealthy_rows()].concat();
    let rows = (unsaved.into_iter().map(|row| (false, row)))
        .chain(saved.into_iter().map(|row| (true, row)));
    let changed: Vec<String> = rows
        .filter_map(|(saved, (name, arrange, expected))| {
            let read = graded_behind(saved, arrange);
            (read != expected)
                .then(|| format!("{name}: {read:?}, where grade 3 reads {expected:?}"))
        })
        .collect();
    assert!(
        changed.is_empty(),
        "the grade's rule changed under `grade::VERSION` 3: raise `VERSION` in `failover/rollout/grade.rs` \
         where a healthy grade requires more or a halt reads a further field, and write the new answers: \
         {changed:#?}"
    );
}
