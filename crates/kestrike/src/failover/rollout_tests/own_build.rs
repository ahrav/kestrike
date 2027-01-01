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
        (
            "reports at the high end under a reader of that end alone",
            row(report, (high, high), (high, high)),
            None,
        ),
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
    for alone in [false, true] {
        let mut target = current;
        for family in [Family::Census, Family::Receipt, Family::Assignment] {
            let own = current.versions(family);
            let above = own.reads.1 + 1;
            let from = |low: u32| if alone { above } else { low };
            let versions = Versions {
                reads: (from(own.reads.0), above),
                writes: (from(own.writes.0), above),
            };
            target = with_row(target, family, versions);
        }
        assert_eq!(
            compatible(&current, &target, false),
            Err(FormatRefusal::PresentReads(Family::Census)),
            "{alone}"
        );
        for (command, kind) in commands() {
            let outcome = decided(command, vec![(OLD, target), (NEW, target)]);
            assert_eq!(outcome.decisions, [Decision::Accepted], "{kind}: {alone}");
            assert_eq!(outcome.details, [None], "{kind}: {alone}");
            assert_eq!(admitted_pairs(&outcome), [(1, 1)], "{kind}: {alone}");
        }
    }
}

fn each_command_decides(rows: Vec<(&str, FormatSet, Option<Detail>)>) {
    for (name, target, detail) in rows {
        for (command, kind) in commands() {
            let (mut gate, mut world) = (gate(), solo());
            let mut release = release(1, NEW);
            release.formats = vec![(OLD, target), (NEW, target)];
            let outcome = tick(&mut gate, &mut world, vec![command(release)]);
            assert_eq!(outcome.decisions, [refusal(detail)], "{kind}: {name}");
            assert_eq!(outcome.details, [detail], "{kind}: {name}");
            let (admitted, installed) = match detail {
                None => (vec![(1, 1)], true),
                Some(_) => (vec![], false),
            };
            assert_eq!(admitted_pairs(&outcome), admitted, "{kind}: {name}");
            assert_eq!(gate.members().is_some(), installed, "{kind}: {name}");
        }
    }
}

/// Report schema 8 is the highest that any tree of `main`'s history without `VolumeEntry::held_unrefused_load`
/// sealed. The figure is read from git and from no constant under test, and a change that admits it owes a decision
/// of its own. The set differs from this build's in its report row alone, so the report refuses it and no other family.
#[test]
fn a_build_at_report_schema_8_is_refused_beside_this_build() {
    let current = FormatSet::current();
    let before = with_row(current, Family::Report, Versions::one(8));
    let refused = Err(FormatRefusal::PresentReads(Family::Report));
    for rollback in [false, true] {
        assert_eq!(
            compatible(&before, &current, rollback),
            refused,
            "schema 8 as the present build, rollback {rollback}"
        );
        assert_eq!(
            compatible(&current, &before, rollback),
            refused,
            "schema 8 as the target, rollback {rollback}"
        );
    }
    assert!(!before.reads(&current, Family::Report));
    assert!(!current.reads(&before, Family::Report));
    each_command_decides(vec![("a target at schema 8", before, own_reads())]);
}

#[test]
fn a_target_that_writes_a_coverage_page_this_build_cannot_read_is_refused_and_admits_nothing() {
    let current = FormatSet::current();
    let family = Family::CoveragePage;
    let own = current.versions(family);
    let (low, high) = own.reads;
    assert_eq!(
        (low, high),
        (1, 2),
        "this build reads page versions 1 and 2"
    );
    let page = |reads: (u32, u32), writes: (u32, u32)| {
        with_row(current, family, Versions { reads, writes })
    };
    let above = page((low, high + 1), (high + 1, high + 1));
    assert_eq!(
        compatible(&current, &above, false),
        Err(FormatRefusal::PresentReads(family))
    );
    each_command_decides(vec![
        ("a page one above", above, reads(family)),
        (
            "pages up to one above",
            page((low, high + 1), (low, high + 1)),
            reads(family),
        ),
        (
            "a page one below",
            page((low - 1, high), (low - 1, low - 1)),
            reads(family),
        ),
        (
            "this build's page under a wider reader",
            page((low - 1, high + 1), own.writes),
            None,
        ),
    ]);
}

#[test]
fn a_target_whose_attachment_era_lies_below_this_build_s_floor_is_refused_and_admits_nothing() {
    let current = FormatSet::current();
    let family = Family::AttachmentEra;
    let own = current.versions(family);
    let (floor, era) = (own.reads.0, own.writes.1);
    assert_eq!((floor, era), (2, 2), "this build's floor and its era");
    let of = |floor: u32, era: u32| {
        let versions = Versions {
            reads: (floor, u32::MAX),
            writes: (era, era),
        };
        with_row(current, family, versions)
    };
    let below = of(floor - 1, floor - 1);
    assert_eq!(
        compatible(&current, &below, false),
        Err(FormatRefusal::PresentReads(family))
    );
    each_command_decides(vec![
        ("an era one below the floor", below, reads(family)),
        (
            "this build's era under a lower floor",
            of(floor - 1, era),
            None,
        ),
        ("a later era", of(floor, era + 1), None),
        (
            "a later era under a floor above this build's era",
            of(era + 1, era + 1),
            None,
        ),
    ]);
}

type Listed = Vec<([u8; 32], FormatSet)>;

const FENCE: Family = Family::TakeoverFence;
const GRADE: Family = Family::WaveGrade;

fn rule(family: Family, version: u32) -> FormatSet {
    let versions = Versions {
        reads: (version, u32::MAX),
        writes: (version, version),
    };
    with_row(FormatSet::current(), family, versions)
}

#[test]
fn this_build_keeps_the_fence_at_version_2_and_the_grade_at_version_3() {
    let current = FormatSet::current();
    for (family, version) in [(FENCE, 2), (GRADE, 3)] {
        assert!(family.loop_rule(), "{family:?}");
        assert_eq!(current, rule(family, version), "{family:?}");
    }
    let rules = Family::ALL.into_iter().filter(|family| family.loop_rule());
    assert_eq!(rules.collect::<Vec<_>>(), [FENCE, GRADE]);
}

fn compared(family: Family, kind: &str) -> bool {
    family != GRADE || kind == "start"
}

#[test]
fn a_target_that_requires_a_later_rule_of_the_loop_is_refused_and_one_at_or_below_is_admitted() {
    let current = FormatSet::current();
    for (family, own) in [(FENCE, 2), (GRADE, 3)] {
        let (below, above) = (rule(family, own - 1), rule(family, own + 1));
        for other in [below, above] {
            for rollback in [false, true] {
                let onto = compatible(&current, &other, rollback);
                let back = compatible(&other, &current, rollback);
                assert_eq!(
                    (onto, back),
                    (Ok(()), Ok(())),
                    "two host builds: {family:?}"
                );
            }
        }
        let targets = [(above, true), (rule(family, own), false), (below, false)];
        for (target, later) in targets {
            for present in [target, current] {
                for (command, kind) in commands() {
                    let name = format!("{kind}: {family:?}, later {later}");
                    let detail = match later && compared(family, kind) {
                        true => writes(family),
                        false => None,
                    };
                    let outcome = decided(command, vec![(OLD, present), (NEW, target)]);
                    assert_eq!(outcome.decisions, [refusal(detail)], "{name}");
                    assert_eq!(outcome.details, [detail], "{name}");
                    assert_eq!(outcome.admitted.is_empty(), detail.is_some(), "{name}");
                }
            }
        }
    }
}

fn installed_above(family: Family) -> (Gate, World, Action, Release) {
    let above = rule(family, FormatSet::current().versions(family).writes.1 + 1);
    let mut later = release(1, NEW);
    later.formats = vec![(OLD, above), (NEW, above)];
    let (mut gate, mut world) = (gate(), solo());
    let command = vec![start(A, later.clone())];
    let first = with_plant(Plant::OwnRowOut(family), || {
        tick(&mut gate, &mut world, command)
    });
    assert_eq!(first.decisions, [Decision::Accepted], "{family:?}");
    assert_eq!(admitted_pairs(&first), [(1, 1)], "{family:?}");
    (gate, world, first.admitted[0], later)
}

fn held_behind_a_start(family: Family, renewed: bool) {
    let name = format!("{family:?}, renewed by a rollback {renewed}");
    let (mut earlier, mut world, action, later) = installed_above(family);
    if renewed {
        world.later(1);
        let again = vec![rollback_of(later.clone())];
        let again = with_plant(Plant::OwnRowOut(family), || {
            tick(&mut earlier, &mut world, again)
        });
        assert_eq!(again.decisions, [Decision::Accepted], "{name}");
    }
    let mut gate = successor(&earlier, &world);
    world.later(20);
    let held = tick(&mut gate, &mut world, vec![renewal(A, later.clone(), 1)]);
    let refused = [Decision::Refused(Reason::Incompatible)];
    assert_eq!(held.decisions, refused, "{name}");
    assert_eq!(held.details, [writes(family)], "{name}");
    assert_eq!(read(&held), HELD, "{name}");
    assert_eq!(admitted_pairs(&held), [], "{name}");
    let delivery = gate.deliverable(action.id, &world.observation());
    assert_eq!(delivery, Err(Reason::OwnBuild), "{name}");
    world.later(1);
    let back = tick(&mut gate, &mut world, vec![rollback_of(later.clone())]);
    assert_eq!(back.decisions, refused, "{name}");
    assert_eq!(back.details, [writes(family)], "{name}");
    assert_eq!(read(&back), HELD, "{name}");
    let mut taken = successor(&earlier, &world);
    let passed = with_plant(Plant::OwnRowOut(family), || {
        let renewed = tick(&mut taken, &mut world, vec![renewal(A, later, 2)]);
        (read(&renewed), renewed.decisions)
    });
    let renewed = (
        (State::Verifying, Some(Reason::Canary)),
        vec![Decision::Accepted],
    );
    assert_eq!(passed, renewed, "{name}");
}

#[test]
fn a_gate_that_holds_a_release_whose_target_requires_a_later_fence_reads_the_own_build_hold() {
    held_behind_a_start(FENCE, false);
}

#[test]
fn a_release_that_a_start_installed_onto_a_later_grade_is_held_and_no_rollback_of_it_renews_it() {
    held_behind_a_start(GRADE, false);
    held_behind_a_start(GRADE, true);
}

#[test]
fn a_wave_whose_target_requires_a_later_grade_is_renewed_by_a_rollback_and_by_no_start() {
    let above = rule(GRADE, FormatSet::current().versions(GRADE).writes.1 + 1);
    let mut later = release(1, NEW);
    later.formats = vec![(OLD, above), (NEW, above)];
    let (mut earlier, mut world) = (gate(), solo());
    let first = tick(&mut earlier, &mut world, vec![rollback_of(later.clone())]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let action = first.admitted[0];
    let mut gate = successor(&earlier, &world);
    world.later(20);
    let refused = tick(&mut gate, &mut world, vec![renewal(A, later.clone(), 1)]);
    assert_eq!(refused.decisions, [Decision::Refused(Reason::Incompatible)]);
    assert_eq!(refused.details, [writes(GRADE)]);
    assert_eq!(admitted_pairs(&refused), []);
    let lapsed = (State::Held, Some(Reason::Authorization));
    assert_eq!(read(&refused), lapsed, "the grade holds no rollback");
    world.later(1);
    let back = tick(&mut gate, &mut world, vec![rollback_of(later)]);
    assert_eq!(read(&back), (State::Verifying, Some(Reason::Canary)));
    assert_eq!(
        (back.decisions, back.details),
        (vec![Decision::Accepted], vec![None])
    );
    assert_eq!(gate.deliverable(action.id, &world.observation()), Ok(()));
}

#[test]
fn a_gate_held_by_the_wave_grade_verifies_no_restart_of_its_release_and_a_fitting_gate_does() {
    let (mut earlier, mut world, canary, later) = installed_above(GRADE);
    world.later(1);
    with_plant(Plant::OwnRowOut(GRADE), || {
        tick(&mut earlier, &mut world, Vec::new())
    });
    let mut gate = successor(&earlier, &world);
    world.later(20);
    world.complete(&canary);
    for past in [0, 2 * bounds().progress_us()] {
        world.later(past);
        let held = tick(&mut gate, &mut world, Vec::new());
        assert_eq!((read(&held), gate.halt()), (HELD, None), "{past}");
        assert_eq!(unreleased(&gate), [canary.id], "{past}");
    }
    let mut fitting = successor(&gate, &world);
    world.later(20);
    let renewed = with_plant(Plant::OwnRowOut(GRADE), || {
        let renewed = tick(&mut fitting, &mut world, vec![renewal(A, later, 2)]);
        (admitted_pairs(&renewed), renewed.decisions, fitting.halt())
    });
    assert_eq!(renewed, (vec![(1, 5)], vec![Decision::Accepted], None));
    assert!(!unreleased(&fitting).contains(&canary.id));
}

#[test]
fn a_rollback_of_a_release_that_a_start_installed_reads_the_hosts_link_as_that_start_does() {
    let current = FormatSet::current();
    let link = current.versions(Family::Link).writes.0;
    let next = current.versions(Family::Link).reads.1 + 1;
    let later = with_row(
        current,
        Family::Link,
        Versions {
            reads: (link, next),
            writes: (next, next),
        },
    );
    let earlier = with_row(current, Family::Link, Versions::one(link - 1));
    assert!(
        compatible(&later, &current, true).is_ok() && compatible(&later, &current, false).is_err()
    );
    assert!(
        compatible(&earlier, &current, false).is_ok()
            && compatible(&earlier, &current, true).is_err()
    );
    let third = [0x33; 32];
    let refused = Detail::Incompatible {
        host: host(2),
        digest: third,
        refusal: FormatRefusal::TargetReads(Family::Link),
    };
    let no = Decision::Refused(Reason::Incompatible);
    let rows = [
        ("the rollback direction alone", later, no, Some(refused)),
        (
            "the start direction alone",
            earlier,
            Decision::Accepted,
            None,
        ),
    ];
    for (name, present, decision, detail) in rows {
        let mut world = solo();
        world.records.remove(&shard(5));
        world.entries.remove(&shard(5));
        world.states.remove(&shard(5));
        let mut release = release(1, NEW);
        release.formats = vec![(OLD, current), (NEW, current), (third, present)];
        let mut gate = gate();
        let first = tick(&mut gate, &mut world, vec![start(A, release.clone())]);
        assert_eq!(first.decisions, [Decision::Accepted], "{name}");
        world.hosts.get_mut(&host(2)).unwrap().digest = Some(third);
        world.later(20);
        let held = tick(&mut gate, &mut world, Vec::new());
        let halt = detail.map(|_| Reason::Incompatible);
        assert_eq!(
            (held.reason, gate.halt()),
            (halt.or(held.reason), halt),
            "{name}"
        );
        world.later(1);
        let back = tick(&mut gate, &mut world, vec![rollback_of(release)]);
        assert_eq!(
            (back.decisions, back.details),
            (vec![decision], vec![detail]),
            "{name}"
        );
        assert_eq!(gate.halt(), halt, "{name}");
    }
}

#[test]
fn a_start_of_a_release_that_a_rollback_installed_reads_the_hosts_link_as_that_rollback_does() {
    let current = FormatSet::current();
    let link = current.versions(Family::Link).writes.0;
    let next = current.versions(Family::Link).reads.1 + 1;
    let later = with_row(
        current,
        Family::Link,
        Versions {
            reads: (link, next),
            writes: (next, next),
        },
    );
    assert!(
        compatible(&later, &current, true).is_ok() && compatible(&later, &current, false).is_err()
    );
    let third = [0x33; 32];
    let accepted = (vec![Decision::Accepted], vec![None]);
    for fresh in [false, true] {
        let name = format!("the later host's report is fresh at the start: {fresh}");
        let mut world = solo();
        world.records.remove(&shard(5));
        world.entries.remove(&shard(5));
        world.states.remove(&shard(5));
        world.hosts.get_mut(&host(2)).unwrap().digest = Some(third);
        let mut release = release(1, NEW);
        release.formats = vec![(OLD, current), (NEW, current), (third, later)];
        let mut earlier = gate();
        let first = tick(&mut earlier, &mut world, vec![rollback_of(release.clone())]);
        assert_eq!(first.decisions, [Decision::Accepted], "{name}");
        let mut gate = successor(&earlier, &world);
        world.later(20);
        world.hosts.get_mut(&host(2)).unwrap().fresh = fresh;
        let renewed = tick(&mut gate, &mut world, vec![renewal(A, release.clone(), 1)]);
        assert_eq!((renewed.decisions, renewed.details), accepted, "{name}");
        world.later(1);
        world.hosts.get_mut(&host(2)).unwrap().fresh = true;
        let read = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(gate.halt(), None, "{name}");
        assert_ne!(read.state, State::Halted, "{name}");
        world.later(1);
        let back = tick(&mut gate, &mut world, vec![rollback_of(release)]);
        assert_eq!((back.decisions, back.details), accepted, "{name}");
        assert_eq!(gate.halt(), None, "{name}");
    }
}

fn refused_by_one_row() -> Vec<(Family, Listed, Option<Detail>)> {
    let current = FormatSet::current();
    let both = |target: FormatSet| vec![(OLD, target), (NEW, target)];
    let above = |family: Family| {
        let own = current.versions(family);
        let versions = Versions {
            reads: (own.reads.0, own.reads.1 + 1),
            writes: (own.writes.0, own.reads.1 + 1),
        };
        let target = with_row(current, family, versions);
        (family, both(target), reads(family))
    };
    let request = Family::Request;
    let sealed = current.versions(request).writes.1;
    let takes = |low: u32| Versions {
        reads: (low, sealed + 1),
        writes: (sealed + 1, sealed + 1),
    };
    let present = with_row(current, request, takes(sealed));
    let later = with_row(current, request, takes(sealed + 1));
    assert_eq!(compatible(&present, &later, false), Ok(()));
    let era = Family::AttachmentEra;
    let floor = current.versions(era).reads.0;
    let earlier = Versions {
        reads: (floor - 1, u32::MAX),
        writes: (floor - 1, floor - 1),
    };
    vec![
        above(Family::ShardRecord),
        above(Family::VolumeRecord),
        above(Family::CoveragePage),
        above(Family::Report),
        (request, vec![(OLD, present), (NEW, later)], writes(request)),
        (era, both(with_row(current, era, earlier)), reads(era)),
        (FENCE, both(rule(FENCE, 3)), writes(FENCE)),
        (GRADE, both(rule(GRADE, 4)), writes(GRADE)),
    ]
}

fn row_failures(command: Make, listed: &Listed, detail: Option<Detail>) -> Vec<&'static str> {
    let outcome = decided(command, listed.clone());
    let refused = outcome.decisions == [Decision::Refused(Reason::Incompatible)]
        && outcome.details == [detail]
        && outcome.admitted.is_empty();
    let admitted =
        outcome.decisions == [Decision::Accepted] && admitted_pairs(&outcome) == [(1, 1)];
    match (refused, admitted) {
        (true, _) => Vec::new(),
        (false, true) => vec![TAKEN],
        (false, false) => vec!["the command read neither the row's refusal nor an admission"],
    }
}

const TAKEN: &str = "a target that one row of the gate's own comparison refuses was admitted";

#[test]
fn control_a_row_taken_out_admits_the_target_that_this_row_alone_refuses() {
    let rows = refused_by_one_row();
    let families: Vec<Family> = rows.iter().map(|row| row.0).collect();
    let own = crate::failover::rollout::gate::own;
    let read = |family: &Family| own(*family, false) != (false, false);
    let table: Vec<Family> = Family::ALL.into_iter().filter(read).collect();
    assert_eq!(families, table, "one refused target for each row");
    let back: Vec<Family> = (table.iter().copied())
        .filter(|family| own(*family, true) == (false, false))
        .collect();
    assert_eq!(back, [GRADE], "the rows that a Rollback leaves out");
    for (family, listed, detail) in rows {
        for (command, kind) in commands() {
            let failures = || row_failures(command, &listed, detail);
            if !compared(family, kind) {
                let outcome = decided(command, listed.clone());
                assert_eq!(
                    outcome.decisions,
                    [Decision::Accepted],
                    "{kind}: {family:?}"
                );
                continue;
            }
            assert_eq!(failures(), Vec::<&str>::new(), "{kind}: {family:?}");
            let out = with_plant(Plant::OwnRowOut(family), failures);
            assert_eq!(
                out,
                ["a target that one row of the gate's own comparison refuses was admitted"],
                "{kind}: {family:?}"
            );
            for other in table.iter().filter(|other| **other != family) {
                let kept = with_plant(Plant::OwnRowOut(*other), failures);
                assert_eq!(kept, Vec::<&str>::new(), "{kind}: {family:?}, {other:?}");
            }
        }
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
        (
            "the target's unread set and none for the hosts' build",
            vec![(NEW, above)],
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
fn a_due_retry_waits_under_the_hold_and_is_admitted_once_where_the_comparison_is_planted_out() {
    let (mut gate, mut world, action) = installed_unread();
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    let read_resumed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (read(&read_resumed), admitted_pairs(&read_resumed)),
        (HELD, vec![])
    );
    world.later(200);
    let mut twin = gate.clone();
    let mut beside = world.clone();
    let due = tick(&mut gate, &mut world, Vec::new());
    assert_eq!((read(&due), admitted_pairs(&due)), (HELD, vec![]));
    assert_eq!(unreleased(&gate), [action.id]);
    let retried = with_plant(Plant::OwnBuildUnread, || {
        tick(&mut twin, &mut beside, Vec::new())
    });
    let retries: Vec<(u8, Host)> = (retried.admitted.iter())
        .map(|retry| (retry.retry, retry.host))
        .collect();
    assert_eq!(retries, [(1, action.host)], "{:?}", read(&retried));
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
