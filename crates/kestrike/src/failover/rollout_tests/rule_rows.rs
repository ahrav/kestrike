//! These tests check compatibility between present and target builds for three versioned rules: the takeover
//! fence, the wave grade, and the generation wait.
//!
//! Each table fixes the expected answers for a rule version, so the test fails if an answer changes under the same
//! version.

use super::baseline::rollback_of;
use super::gate::{Make, with_row};
use super::*;
use crate::failover::report::{Hold, Refusal};
use crate::failover::rollout::grade;
use crate::failover::single_reach::{GENERATION_WAIT_US, WAIT_COVERS, WAIT_VERSION, WINDOW_MAX_US};
use crate::storage::LoadRefusal;

const WAIT: Family = Family::GenerationWait;

fn waits(reads: (u32, u32), version: u32) -> FormatSet {
    let writes = (version, version);
    with_row(FormatSet::current(), WAIT, Versions { reads, writes })
}

#[test]
fn the_window_ceiling_and_the_generation_wait_stand_beside_their_version() {
    const PAIRS: [(u32, u64, u64, (u32, u32)); 1] = [(1, 10_000_000, 20_000_000, (1, 1))];
    let kept = (WAIT_VERSION, WINDOW_MAX_US, GENERATION_WAIT_US, WAIT_COVERS);
    let row = PAIRS.iter().find(|row| row.0 == WAIT_VERSION);
    assert_eq!(
        row,
        Some(&kept),
        "`WINDOW_MAX_US`, `GENERATION_WAIT_US` or `WAIT_COVERS` differs from the row of \
         `single_reach::WAIT_VERSION` {WAIT_VERSION}: raise `WAIT_VERSION` where the ceiling rose or the wait \
         fell, and write the row of the version this build keeps"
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
    [
        (
            "a build whose window ceiling this build's wait does not cover",
            waits((1, 2), 2),
            present,
            target,
        ),
        (
            "a build whose wait covers its own ceiling alone",
            waits((2, 2), 2),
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

fn wait_failures() -> Vec<String> {
    let current = FormatSet::current();
    let mut failures = Vec::new();
    for (name, other, onto, back) in uncovered() {
        let pairs = [
            ("target", current, other, onto),
            ("present", other, current, back),
        ];
        for (role, present, target, refusal) in pairs {
            for (command, kind) in commands() {
                let (outcome, installed) = decided(command, present, target);
                let detail = Detail::Incompatible {
                    host: host(1),
                    digest: OLD,
                    refusal,
                };
                let refused = outcome.decisions == [Decision::Refused(Reason::Incompatible)]
                    && outcome.details == [Some(detail)]
                    && outcome.admitted.is_empty()
                    && !installed;
                if !refused {
                    failures.push(format!(
                        "{ADMITTED}: {kind} with the other build as {role}: {name}"
                    ));
                }
            }
        }
    }
    failures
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
    let wider = waits((1, 2), 1);
    for (present, target) in [(current, wider), (wider, current)] {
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
    let current = FormatSet::current();
    for (name, other, ..) in uncovered() {
        let (outcome, installed) = with_plant(Plant::HostRowOut(WAIT), || {
            decided(|release| start(A, release), current, other)
        });
        assert_eq!(outcome.decisions, [Decision::Accepted], "{name}");
        assert_eq!(admitted_pairs(&outcome), [(1, 1)], "{name}");
        assert!(installed, "{name}");
    }
}

type Arrange = fn(&mut World, &Action);

fn graded_behind(arrange: Arrange) -> Grade {
    let (mut gate, mut world) = (gate(), solo());
    let action = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]).admitted[0];
    assert_eq!((action.host, action.shard.0), (host(1), shard(1)));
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

const FULL: Grade = Grade::Healthy { full: true };
const SHORT: Grade = Grade::Inconclusive;
const REFUSED: Grade = Grade::Unhealthy(Reason::RestartRefused);
const DAMAGED: Grade = Grade::Unhealthy(Reason::LoadDamage);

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
            "the record at the admitted attempt count",
            |world, _| record_of(world).attempts -= 1,
            SHORT,
        ),
        (
            "the record names another owner",
            |world, _| record_of(world).owner = host(3),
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
            "slot damage at the admitted attempt count",
            |world, _| {
                world.entry(1).retention = damaged();
                record_of(world).attempts -= 1;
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
        1,
        "the tables hold the answers of wave grade 1: write the answers of the version this build keeps"
    );
    let rows = [grade_rows(), standby_rows(), unhealthy_rows()].concat();
    let changed: Vec<String> = (rows.into_iter())
        .filter_map(|(name, arrange, expected)| {
            let read = graded_behind(arrange);
            (read != expected)
                .then(|| format!("{name}: {read:?}, where grade 1 reads {expected:?}"))
        })
        .collect();
    assert!(
        changed.is_empty(),
        "the grade's rule changed under `grade::VERSION` 1: raise `VERSION` in `failover/rollout/grade.rs` \
         where a healthy grade requires more or a halt reads a further field, and write the new answers: \
         {changed:#?}"
    );
}
