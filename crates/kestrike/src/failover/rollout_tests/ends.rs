use super::rules::handoff;
use super::*;

const BEFORE: [u8; 32] = [0xB0; 32];
const READER: [u8; 32] = [0xB1; 32];
const WRITER: [u8; 32] = [0xB2; 32];

fn builds() -> Vec<([u8; 32], FormatSet)> {
    let before = FormatSet::current();
    let receipt = before.versions(Family::Receipt);
    let raised = receipt.reads.1 + 1;
    let with = |writes: (u32, u32)| {
        let reads = (receipt.reads.0, raised);
        super::gate::with_row(before, Family::Receipt, Versions { reads, writes })
    };
    let reader = with(receipt.writes);
    let writer = with((receipt.writes.0, raised));
    vec![(BEFORE, before), (READER, reader), (WRITER, writer)]
}

fn onto(target: [u8; 32]) -> Release {
    Release {
        formats: builds(),
        colors: vec![A],
        ..release(1, target)
    }
}

fn built(world: &mut World, number: u64, digest: Option<[u8; 32]>) {
    world.hosts.get_mut(&host(number)).unwrap().digest = digest;
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Live,
    Record,
    Log,
}

const KINDS: [Kind; 3] = [Kind::Live, Kind::Record, Kind::Log];

fn succeeded(gate: &Gate, kind: Kind, now_us: u64) -> Gate {
    let handed = match kind {
        Kind::Live => return gate.clone(),
        Kind::Record => Some(gate.handover()),
        Kind::Log => None,
    };
    let mut heir = Gate::new(bounds());
    heir.rebuild(gate.logged(), [], handed, now_us).unwrap();
    heir
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Verdict {
    Admitted,
    Refused(Reason, Option<Detail>),
}

fn verdict(outcome: &TickOutcome) -> Verdict {
    match (outcome.decisions.first(), outcome.details.first()) {
        (Some(Decision::Admitted(_)), _) => Verdict::Admitted,
        (Some(Decision::Refused(reason)), Some(detail)) => Verdict::Refused(*reason, *detail),
        other => panic!("{other:?}"),
    }
}

fn unlisted() -> Verdict {
    let detail = Detail::Digest {
        host: Some(host(3)),
        digest: BEFORE,
    };
    Verdict::Refused(Reason::Digest, Some(detail))
}

fn unread() -> Verdict {
    let detail = Detail::Incompatible {
        host: host(3),
        digest: BEFORE,
        refusal: FormatRefusal::PresentReads(Family::Receipt),
    };
    Verdict::Refused(Reason::Incompatible, Some(detail))
}

fn input() -> Verdict {
    Verdict::Refused(Reason::Incompatible, None)
}

fn settled(target: Option<[u8; 32]>) -> (World, Gate) {
    settled_under(target.map(onto))
}

fn settled_under(release: Option<Release>) -> (World, Gate) {
    let mut world = World::new();
    for number in 1..=4 {
        built(&mut world, number, Some(READER));
    }
    let mut gate = gate();
    let Some(release) = release else {
        world.later(20);
        return (world, gate);
    };
    let target = release.target;
    let mut commands = vec![start(A, release)];
    for _ in 0..20 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        for action in &outcome.admitted {
            world.complete(action);
            built(&mut world, action.host.get(), Some(target));
        }
        if outcome.state == State::Done {
            world.later(20);
            return (world, gate);
        }
    }
    panic!("the wave of release 1 never read done");
}

const OWNERS: [(&str, [u8; 32]); 3] = [
    ("the writer", WRITER),
    ("the reader", READER),
    ("the build before the reader", BEFORE),
];

type HandoffRow = (
    &'static str,
    Option<[u8; 32]>,
    Kind,
    [Verdict; 3],
    [Verdict; 3],
);

fn handoff_rows() -> Vec<HandoffRow> {
    let admitted = Verdict::Admitted;
    let by_sets = [unread(), admitted, admitted];
    let by_input = [input(), input(), input()];
    let by_digest = [unlisted(), unlisted(), admitted];
    let (reader, writer) = (Some(READER), Some(WRITER));
    vec![
        ("onto the reader", reader, Kind::Live, by_sets, by_sets),
        ("onto the reader", reader, Kind::Record, by_sets, by_sets),
        ("onto the reader", reader, Kind::Log, by_digest, by_digest),
        ("onto the writer", writer, Kind::Live, by_input, by_sets),
        ("onto the writer", writer, Kind::Record, by_input, by_sets),
        ("onto the writer", writer, Kind::Log, by_digest, by_digest),
        ("no release", None, Kind::Live, by_digest, by_digest),
        ("no release", None, Kind::Record, by_digest, by_digest),
        ("no release", None, Kind::Log, by_digest, by_digest),
    ]
}

fn handoff_failures(input_unread: bool) -> Vec<(String, Verdict)> {
    let mut failures = Vec::new();
    for (state, target, kind, read, unread) in handoff_rows() {
        let (world, gate) = settled(target);
        let gate = succeeded(&gate, kind, world.now_us);
        let expected = if input_unread { unread } else { read };
        for ((owner, build), expected) in OWNERS.into_iter().zip(expected) {
            let (mut world, mut gate) = (world.clone(), gate.clone());
            world.later(1);
            built(&mut world, 1, Some(build));
            built(&mut world, 3, Some(BEFORE));
            let command = handoff(&world, 1, 0x71);
            let outcome = tick(&mut gate, &mut world, vec![command]);
            if verdict(&outcome) != expected {
                let name = format!("{state}, {kind:?}, from {owner}");
                failures.push((name, verdict(&outcome)));
            }
        }
    }
    failures
}

#[test]
fn a_handoff_onto_the_build_before_the_reader_is_judged_by_the_sets_of_the_release_the_gate_holds_and_by_the_digests_where_it_holds_none()
 {
    assert_eq!(
        handoff_failures(false),
        Vec::new(),
        "a gate that took its release in a record compares by that release's sets, and the comparison by digests alone is that of a gate that holds no release: a new gate, or one rebuilt from the action log alone"
    );
}

#[test]
fn a_handoff_under_a_release_onto_the_writer_is_refused_by_its_two_ends_where_the_zone_s_build_input_is_unread()
 {
    let failures = with_plant(Plant::FinishedBuildsUnread, || handoff_failures(true));
    assert_eq!(
        failures,
        Vec::new(),
        "with the zone's build input unread, the two ends refuse a handoff from the writer onto the build before the reader"
    );
}

#[test]
fn control_ends_uncompared_admits_each_handoff_that_the_two_ends_refuse() {
    let failures = with_plant(Plant::EndsUncompared, || handoff_failures(false));
    let mut expected = Vec::new();
    for (state, _, kind, read, _) in handoff_rows() {
        for ((owner, _), verdict) in OWNERS.into_iter().zip(read) {
            if verdict == unread() || verdict == unlisted() {
                let name = format!("{state}, {kind:?}, from {owner}");
                expected.push((name, Verdict::Admitted));
            }
        }
    }
    assert_eq!(expected.len(), 12);
    assert_eq!(
        failures, expected,
        "a handoff was admitted between two builds that the gate does not hold to read each other's writes"
    );
}

#[derive(Debug, Clone, PartialEq)]
enum Rolled {
    Restarted(Vec<(u64, u32)>),
    Held(Reason),
    Halted(Reason),
    Uninstalled(Reason, Option<Detail>),
}

fn rolled(target: [u8; 32], kind: Kind, [owner, first, second]: [[u8; 32]; 3]) -> Rolled {
    let mut world = solo();
    for number in 1..=4 {
        built(&mut world, number, Some(READER));
    }
    let mut gate = gate();
    if kind != Kind::Live {
        world.unenrolled = vec![shard(1), shard(5)];
        let held = tick(&mut gate, &mut world, vec![start(A, onto(target))]);
        assert_eq!(held.decisions, [Decision::Accepted], "premise");
        assert_eq!(held.admitted, [], "premise");
        world.unenrolled.clear();
        world.later(20);
        gate = succeeded(&gate, kind, world.now_us);
    }
    world.later(1);
    built(&mut world, 1, Some(owner));
    built(&mut world, 3, Some(first));
    built(&mut world, 4, Some(second));
    let outcome = tick(&mut gate, &mut world, vec![start(A, onto(target))]);
    match (outcome.decisions[0], outcome.state) {
        (Decision::Refused(Reason::Halted), _) => Rolled::Halted(
            gate.halt()
                .expect("a refusal for a halt stands beside the halt"),
        ),
        (Decision::Refused(reason), _) => Rolled::Uninstalled(reason, outcome.details[0]),
        (_, State::Admitting) => Rolled::Restarted(admitted_pairs(&outcome)),
        (_, State::Held) if outcome.admitted.is_empty() => {
            Rolled::Held(outcome.reason.expect("a hold names its reason"))
        }
        other => panic!("{other:?}: {outcome:?}"),
    }
}

type RollRow = (&'static str, [u8; 32], [[u8; 32]; 3], [Rolled; 3], Rolled);

fn roll_rows() -> Vec<RollRow> {
    let restarted = || Rolled::Restarted(vec![(1, 1)]);
    let held = || Rolled::Held(Reason::Incompatible);
    let each = |rolled: Rolled| [rolled.clone(), rolled.clone(), rolled];
    let refused = || {
        let detail = Detail::Incompatible {
            host: host(3),
            digest: BEFORE,
            refusal: FormatRefusal::PresentReads(Family::Receipt),
        };
        Rolled::Uninstalled(Reason::Incompatible, Some(detail))
    };
    vec![
        (
            "onto the reader, from the writer beside the build before the reader",
            READER,
            [WRITER, BEFORE, BEFORE],
            each(held()),
            held(),
        ),
        (
            "onto the reader, from the writer beside the build before the reader on its second shard",
            READER,
            [WRITER, READER, BEFORE],
            each(held()),
            held(),
        ),
        (
            "onto the reader, from the writer beside the reader",
            READER,
            [WRITER, READER, READER],
            each(restarted()),
            restarted(),
        ),
        (
            "onto the reader, from the build before the reader beside itself",
            READER,
            [BEFORE, BEFORE, BEFORE],
            each(restarted()),
            restarted(),
        ),
        (
            "onto the reader, from the reader beside the build before the reader",
            READER,
            [READER, BEFORE, BEFORE],
            each(restarted()),
            restarted(),
        ),
        (
            "onto the reader, from the build before the reader beside the writer",
            READER,
            [BEFORE, WRITER, WRITER],
            each(held()),
            held(),
        ),
        (
            "onto the writer, from the reader beside the build before the reader",
            WRITER,
            [READER, BEFORE, READER],
            [refused(), Rolled::Halted(Reason::Incompatible), refused()],
            held(),
        ),
        (
            "onto the writer, from the reader beside the reader",
            WRITER,
            [READER, READER, READER],
            each(restarted()),
            restarted(),
        ),
    ]
}

fn roll_failures(install_unread: bool) -> Vec<(String, Rolled)> {
    let mut failures = Vec::new();
    for (name, target, assigned, read, unread) in roll_rows() {
        for (kind, read) in KINDS.into_iter().zip(read) {
            let expected = if install_unread { unread.clone() } else { read };
            let got = rolled(target, kind, assigned);
            if got != expected {
                failures.push((format!("{kind:?}, {name}"), got));
            }
        }
    }
    failures
}

#[test]
fn a_roll_is_judged_by_its_standbys_builds_beside_the_owner_s_build_and_the_target_under_the_release_the_gate_holds()
 {
    assert_eq!(
        roll_failures(false),
        Vec::new(),
        "a restart is held while a standby of one of its host's shards reports a build that does not read what the owner host's build writes"
    );
}

#[test]
fn a_roll_onto_the_writer_is_held_by_its_standby_s_build_where_the_install_s_format_check_is_unread()
 {
    let failures = with_plant(Plant::ColdOnMismatch, || roll_failures(true));
    assert_eq!(
        failures,
        Vec::new(),
        "with the install's format check unread, the comparison of a standby's build with the restart's target holds the restart"
    );
}

#[test]
fn control_ends_uncompared_restarts_each_owner_that_the_two_ends_hold() {
    let failures = with_plant(Plant::EndsUncompared, || roll_failures(false));
    let mut expected = Vec::new();
    for (name, _, _, read, _) in roll_rows() {
        for (kind, read) in KINDS.into_iter().zip(read) {
            if read == Rolled::Held(Reason::Incompatible) {
                let restarted = Rolled::Restarted(vec![(1, 1)]);
                expected.push((format!("{kind:?}, {name}"), restarted));
            }
        }
    }
    assert_eq!(expected.len(), 9);
    assert_eq!(
        failures, expected,
        "a restart was admitted beside a standby whose build does not read what the owner host's build writes"
    );
}

#[test]
fn a_gate_that_holds_no_installed_wave_rolls_no_owner_until_a_start() {
    let idle = (State::Idle, Some(Reason::NoWave), 0);
    let lapsed = (State::Held, Some(Reason::Authorization), 0);
    let read = |outcome: TickOutcome| (outcome.state, outcome.reason, outcome.admitted.len());
    for kind in KINDS {
        let (mut world, gate) = settled(None);
        let mut gate = succeeded(&gate, kind, world.now_us);
        world.later(1);
        let outcome = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(read(outcome), idle, "no release, {kind:?}");
    }
    for (kind, expected) in [(Kind::Record, lapsed), (Kind::Log, idle)] {
        let mut world = solo();
        let mut gate = gate();
        world.unenrolled = vec![shard(1), shard(5)];
        let held = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(held.decisions, [Decision::Accepted], "premise");
        world.unenrolled.clear();
        world.later(20);
        let mut heir = succeeded(&gate, kind, world.now_us);
        world.later(1);
        let outcome = tick(&mut heir, &mut world, Vec::new());
        assert_eq!(
            read(outcome),
            expected,
            "behind an installed wave, {kind:?}"
        );
        let again = tick(&mut heir, &mut world, vec![start(A, release(1, NEW))]);
        assert_eq!(again.decisions, [Decision::Accepted], "{kind:?}");
        assert_eq!(admitted_pairs(&again), [(1, 1)], "{kind:?}");
    }
}

const RESTART_DELIVERY: &str =
    "a delivery of a restart beside a standby on the build before the reader";
const RESTART_RETRY: &str = "a retry of a restart beside a standby on the build before the reader";
const HANDOFF_DELIVERY: &str = "a delivery of a handoff onto another build under no release";
const UNNAMED_DELIVERY: &str = "a delivery of a handoff onto a host that names no build";
const RETRY: &str = "a retry of a handoff onto another build under no release";
const RESTORED: &str =
    "a delivery of a handoff between two builds on a successor rebuilt from the action log alone";
const REVERSE: &str =
    "a handoff from the build before the reader onto the writer under a release onto the reader";
const UNNAMED: [&str; 6] = [
    "a handoff under a release from a host that names no build",
    "a handoff under a release onto a host that names no build",
    "a handoff under a release between two hosts that name no build",
    "a handoff under no release from a host that names no build",
    "a handoff under no release onto a host that names no build",
    "a handoff under no release between two hosts that name no build",
];

type Held = (State, Option<Reason>, Vec<(u64, u32)>);
type Failures = Vec<(&'static str, String)>;

fn held_at(outcome: &TickOutcome) -> Held {
    (outcome.state, outcome.reason, admitted_pairs(outcome))
}

fn judge<T: std::fmt::Debug + PartialEq>(
    failures: &mut Failures,
    name: &'static str,
    got: T,
    expected: T,
) -> bool {
    let matched = got == expected;
    if !matched {
        failures.push((name, format!("{got:?}")));
    }
    matched
}

fn restored(kind: Kind) -> (World, Gate, Action) {
    let (mut world, mut gate) = settled(Some(READER));
    built(&mut world, 3, Some(BEFORE));
    let command = handoff(&world, 1, 0x74);
    let outcome = gate.tick(&world.observation(), vec![command]);
    let action = outcome.admitted[0];
    let heir = succeeded(&gate, kind, world.now_us);
    world.later(1);
    (world, heir, action)
}

fn later_failures() -> Failures {
    let mut failures = Vec::new();
    let mut world = solo();
    for number in 2..=4 {
        built(&mut world, number, Some(READER));
    }
    built(&mut world, 1, Some(WRITER));
    let mut gate = gate();
    let canary = tick(&mut gate, &mut world, vec![start(A, onto(READER))]).admitted[0];
    world.later(1);
    assert_eq!(gate.deliverable(canary.id, &world.observation()), Ok(()));
    built(&mut world, 3, Some(BEFORE));
    let withheld = gate.deliverable(canary.id, &world.observation());
    judge(
        &mut failures,
        RESTART_DELIVERY,
        withheld,
        Err(Reason::Incompatible),
    );
    built(&mut world, 3, Some(READER));
    assert_eq!(gate.deliverable(canary.id, &world.observation()), Ok(()));
    world.entry(1).exit = exit(canary.id, resumed());
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    built(&mut world, 4, Some(BEFORE));
    world.later(100);
    let again = tick(&mut gate, &mut world, Vec::new());
    let waiting = (State::Held, Some(Reason::Incompatible), Vec::new());
    if judge(&mut failures, RESTART_RETRY, held_at(&again), waiting) {
        let unreleased: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
        assert_eq!(unreleased, [canary.id]);
        built(&mut world, 4, Some(READER));
        world.later(1);
        let retried = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&retried), [(1, 1)]);
        assert_eq!(retried.admitted[0].retry, 1);
    }

    let (mut world, mut gate) = settled(None);
    let command = handoff(&world, 1, 0x72);
    let moved = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    assert_eq!(gate.deliverable(moved.id, &world.observation()), Ok(()));
    for (name, build, refusal) in [
        (HANDOFF_DELIVERY, Some(BEFORE), Reason::Digest),
        (UNNAMED_DELIVERY, None, Reason::Stale),
    ] {
        built(&mut world, 3, build);
        let withheld = gate.deliverable(moved.id, &world.observation());
        judge(&mut failures, name, withheld, Err(refusal));
        built(&mut world, 3, Some(READER));
        assert_eq!(gate.deliverable(moved.id, &world.observation()), Ok(()));
    }
    world.entry(1).exit = exit(moved.id, resumed());
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    built(&mut world, 3, Some(BEFORE));
    world.later(100);
    let again = tick(&mut gate, &mut world, Vec::new());
    let waiting = (State::Held, Some(Reason::Digest), Vec::new());
    if judge(&mut failures, RETRY, held_at(&again), waiting) {
        built(&mut world, 3, Some(READER));
        world.later(1);
        let retried = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(admitted_pairs(&retried), [(1, 1)]);
    }

    let (mut world, mut gate, action) = restored(Kind::Log);
    let withheld = gate.deliverable(action.id, &world.observation());
    judge(&mut failures, RESTORED, withheld, Err(Reason::Digest));

    let (mut world, mut gate) = settled(Some(READER));
    built(&mut world, 1, Some(BEFORE));
    built(&mut world, 3, Some(WRITER));
    let command = handoff(&world, 1, 0x75);
    let outcome = tick(&mut gate, &mut world, vec![command]);
    let detail = Detail::Incompatible {
        host: host(3),
        digest: WRITER,
        refusal: FormatRefusal::TargetReads(Family::Receipt),
    };
    let refused = Verdict::Refused(Reason::Incompatible, Some(detail));
    judge(&mut failures, REVERSE, verdict(&outcome), refused);

    let mut names = UNNAMED.into_iter();
    let unnamed: [&[u64]; 3] = [&[1], &[3], &[1, 3]];
    for target in [Some(READER), None] {
        let (world, gate) = settled(target);
        for ends in unnamed {
            let (mut world, mut gate) = (world.clone(), gate.clone());
            for &end in ends {
                built(&mut world, end, None);
            }
            let command = handoff(&world, 1, 0x73);
            let outcome = tick(&mut gate, &mut world, vec![command]);
            let stale = Verdict::Refused(Reason::Stale, None);
            judge(
                &mut failures,
                names.next().unwrap(),
                verdict(&outcome),
                stale,
            );
        }
    }
    failures
}

#[test]
fn a_delivery_a_retry_and_an_end_that_names_no_build_are_judged_by_the_two_ends() {
    assert_eq!(
        later_failures(),
        Failures::new(),
        "the delivery check and the retry compare the two ends as the admission does, and an end that names no build reads stale"
    );
}

#[test]
fn control_ends_uncompared_delivers_retries_and_admits_past_the_two_ends() {
    let failures = with_plant(Plant::EndsUncompared, later_failures);
    let ok = format!("{:?}", Ok::<(), Reason>(()));
    let retried = format!(
        "{:?}",
        (State::Admitting, None::<Reason>, vec![(1u64, 1u32)])
    );
    let admitted = format!("{:?}", Verdict::Admitted);
    let mut expected = vec![
        (RESTART_DELIVERY, ok.clone()),
        (RESTART_RETRY, retried.clone()),
        (HANDOFF_DELIVERY, ok.clone()),
        (UNNAMED_DELIVERY, ok.clone()),
        (RETRY, retried),
        (RESTORED, ok),
        (REVERSE, admitted.clone()),
    ];
    expected.extend(UNNAMED.map(|name| (name, admitted.clone())));
    assert_eq!(
        failures, expected,
        "a request was delivered, a retry admitted or a handoff admitted past the comparison of its two ends"
    );
}

#[test]
fn a_handoff_admitted_between_two_builds_is_withheld_by_a_successor_rebuilt_from_the_log_alone_and_holds_its_first_start_busy()
 {
    let ids = |gate: &Gate| -> Vec<ExitOperation> { gate.unreleased().map(|row| row.id).collect() };
    for kind in [Kind::Live, Kind::Record] {
        let (mut world, mut gate, action) = restored(kind);
        assert_eq!(
            gate.deliverable(action.id, &world.observation()),
            Ok(()),
            "{kind:?}: the gate holds the release that lists both builds"
        );
        assert_eq!(ids(&gate), [action.id], "{kind:?}");
    }
    let (mut world, mut gate, action) = restored(Kind::Log);
    assert_eq!(
        gate.deliverable(action.id, &world.observation()),
        Err(Reason::Digest),
        "a gate rebuilt from the action log alone holds no format set for either build"
    );
    let (mut alike, mut same) = (world.clone(), gate.clone());
    built(&mut alike, 3, Some(READER));
    assert_eq!(
        same.deliverable(action.id, &alike.observation()),
        Ok(()),
        "one build at both ends"
    );
    let first = tick(&mut gate, &mut world, vec![start(A, onto(READER))]);
    assert_eq!(
        first.decisions,
        [Decision::Refused(Reason::Busy)],
        "the withheld transfer is unreleased, so the first start of a release that lists both builds reads busy"
    );
    assert_eq!(ids(&gate), [action.id]);
    world.later(1);
    world.entry(1).exit = exit(action.id, resumed());
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    world.later(100);
    let again = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        held_at(&again),
        (State::Held, Some(Reason::Digest), Vec::new()),
        "the retry of the resumed transfer is held as its delivery is"
    );
    assert_eq!(ids(&gate), [action.id]);
    world.later(1);
    let commands = vec![Command::Abandon { id: action.id }, start(A, onto(READER))];
    let ended = tick(&mut gate, &mut world, commands);
    assert_eq!(
        ended.decisions,
        [Decision::Accepted, Decision::Accepted],
        "behind the abandon of the withheld transfer the start installs"
    );
}

fn widen(world: &mut World, at: u32) {
    use crate::storage::store_tests::ending_at;
    const NARROW_END: u64 = 0xFFFF_FFFF;
    let record = world.records.get_mut(&shard(at)).unwrap();
    *record = ending_at(*record, NARROW_END + 1);
    assert_eq!(record.version(), 6);
}

#[test]
fn a_handoff_refused_for_a_stored_format_carries_no_detail_of_its_two_ends() {
    let (mut world, gate) = settled(None);
    built(&mut world, 3, Some(BEFORE));
    let mut wide = world.clone();
    widen(&mut wide, 1);
    let command = handoff(&wide, 1, 0x76);
    let outcome = tick(&mut gate.clone(), &mut wide, vec![command]);
    assert_eq!(
        verdict(&outcome),
        Verdict::Refused(Reason::Incompatible, None),
        "the stored format refuses first, and the two ends would read digest"
    );
    let command = handoff(&world, 1, 0x76);
    let outcome = tick(&mut gate.clone(), &mut world, vec![command]);
    assert_eq!(verdict(&outcome), unlisted());
}

const WIDE_ADMISSION: &str = "the admission of a handoff of a wide record";
const WIDE_DELIVERY: &str = "the delivery of a handoff whose record grew wide behind its admission";
const WIDE_RETRY: &str = "the retry of a handoff whose record grew wide behind its admission";
const WIDE_RETRY_DELIVERY: &str = "the delivery of that retry";

fn one_build_failures() -> Failures {
    let mut failures = Vec::new();
    let (mut world, mut gate) = settled(None);
    widen(&mut world, 1);
    let command = handoff(&world, 1, 0x77);
    let outcome = tick(&mut gate, &mut world, vec![command]);
    judge(
        &mut failures,
        WIDE_ADMISSION,
        verdict(&outcome),
        Verdict::Admitted,
    );

    let (mut world, mut gate) = settled(None);
    let command = handoff(&world, 1, 0x78);
    let moved = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    assert_eq!(gate.deliverable(moved.id, &world.observation()), Ok(()));
    widen(&mut world, 1);
    let delivered = gate.deliverable(moved.id, &world.observation());
    judge(&mut failures, WIDE_DELIVERY, delivered, Ok(()));
    world.entry(1).exit = exit(moved.id, resumed());
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    world.later(100);
    let again = tick(&mut gate, &mut world, Vec::new());
    let retried = (State::Admitting, None, vec![(1, 1)]);
    if judge(&mut failures, WIDE_RETRY, held_at(&again), retried) {
        let retry = again.admitted[0];
        assert_eq!(retry.retry, 1);
        world.later(1);
        let delivered = gate.deliverable(retry.id, &world.observation());
        judge(&mut failures, WIDE_RETRY_DELIVERY, delivered, Ok(()));
    }
    failures
}

#[test]
fn a_handoff_of_a_wide_record_between_two_hosts_on_one_unlisted_build_is_admitted_retried_and_delivered()
 {
    assert_eq!(
        one_build_failures(),
        Failures::new(),
        "with no release installed, a standby on the build its owner's fresh report names is ready for the record that owner serves, whatever its stored format"
    );
}

#[test]
fn a_handoff_of_a_wide_record_between_two_hosts_on_one_build_is_refused_where_the_release_lists_that_build_for_formats_2_to_4()
 {
    let current = FormatSet::current();
    let narrow = Versions {
        reads: (2, 7),
        writes: (2, 4),
    };
    let listed = Release {
        formats: vec![(
            READER,
            super::gate::with_row(current, Family::ShardRecord, narrow),
        )],
        colors: vec![A],
        ..release(1, READER)
    };
    let (mut world, mut gate) = settled_under(Some(listed));
    let command = handoff(&world, 1, 0x79);
    let narrow_record = tick(&mut gate.clone(), &mut world.clone(), vec![command]);
    assert_eq!(
        verdict(&narrow_record),
        Verdict::Admitted,
        "a record of format 3 lies inside the listed write range"
    );
    widen(&mut world, 1);
    let command = handoff(&world, 1, 0x79);
    let outcome = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        verdict(&outcome),
        Verdict::Refused(Reason::Incompatible, None),
        "the set the installed release lists for the one build decides, and it writes formats 2 to 4"
    );
}

#[test]
fn a_handoff_of_a_wide_record_is_refused_for_its_stored_format_where_its_owner_s_report_names_no_build()
 {
    let unnamed: [(&str, &[u64]); 2] = [
        ("the owner's report names no build", &[1]),
        ("neither report names a build", &[1, 3]),
    ];
    for (what, ends) in unnamed {
        let (mut world, mut gate) = settled(None);
        widen(&mut world, 1);
        for &end in ends {
            built(&mut world, end, None);
        }
        let command = handoff(&world, 1, 0x7A);
        let outcome = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(
            verdict(&outcome),
            Verdict::Refused(Reason::Incompatible, None),
            "{what}: the standby is ready by its own build's write range alone, and the stored format refuses ahead of the two ends"
        );
    }
}

#[test]
fn a_handoff_is_refused_over_a_wide_record_of_its_host_that_the_owner_s_report_does_not_show_served()
 {
    let (mut world, mut gate) = settled(None);
    let guarded = world.records[&shard(5)];
    assert_eq!((guarded.owner, guarded.standby), (host(1), Some(host(4))));
    widen(&mut world, 5);
    let command = handoff(&world, 1, 0x7B);
    let served = tick(&mut gate.clone(), &mut world.clone(), vec![command.clone()]);
    assert_eq!(
        verdict(&served),
        Verdict::Admitted,
        "the owner's report holds a serving entry of the wide record, and its standby runs the owner's build"
    );
    world.entry(5).serving = None;
    let outcome = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        verdict(&outcome),
        Verdict::Refused(Reason::Incompatible, None),
        "with no serving entry of the wide record in the owner's report, its standby is ready by its own build's write range alone"
    );
}

const FIRST: [u8; 32] = [0xC0; 32];
const BRIDGE: [u8; 32] = [0xC1; 32];
const LAST: [u8; 32] = [0xC2; 32];

/// Three builds by their checkpoint unit rows. `FIRST` writes the lowest version that this build reads, `BRIDGE`
/// holds this build's row, and `LAST` reads the versions that this build writes and none below them. `compatible`
/// admits `FIRST` beside `BRIDGE` and `BRIDGE` beside `LAST`, and refuses `FIRST` beside `LAST`.
fn steps() -> Vec<([u8; 32], FormatSet)> {
    let bridge = FormatSet::current();
    let forms = Family::CheckpointUnit;
    let row = bridge.versions(forms);
    let lowest = (row.reads.0, row.reads.0);
    assert!(
        lowest.1 < row.writes.0,
        "premise: this build reads a version below the ones it writes"
    );
    let written = Versions {
        reads: row.reads,
        writes: lowest,
    };
    let first = super::gate::with_row(bridge, forms, written);
    let last = super::gate::with_row(bridge, forms, Versions::both(row.writes.0, row.writes.1));
    for (present, target) in [
        (first, bridge),
        (bridge, first),
        (bridge, last),
        (last, bridge),
    ] {
        assert_eq!(compatible(&present, &target, false), Ok(()), "premise");
    }
    let unread = FormatRefusal::TargetReads(forms);
    assert_eq!(compatible(&first, &last, false), Err(unread), "premise");
    vec![(FIRST, first), (BRIDGE, bridge), (LAST, last)]
}

fn session_at(record: &ShardRecord, attempts: u32) -> NamedCheckpoint {
    NamedCheckpoint {
        session: session_of(record.generation.get() as u32, attempts * 2),
        ..NamedCheckpoint::default()
    }
}

fn handed_onto_the_bridge() -> (World, Gate) {
    let mut world = solo();
    for number in 1..=4 {
        built(&mut world, number, Some(FIRST));
    }
    let mut gate = gate();
    let onto_bridge = Release {
        formats: steps(),
        colors: vec![A],
        ..release(1, BRIDGE)
    };
    let mut commands = vec![start(A, onto_bridge)];
    let mut done = false;
    for _ in 0..20 {
        world.later(20);
        let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
        for action in &outcome.admitted {
            world.complete(action);
            built(&mut world, action.host.get(), Some(BRIDGE));
        }
        done = outcome.state == State::Done;
        if done {
            break;
        }
    }
    assert!(done, "premise: the wave onto the bridge reads done");
    world.later(20);
    let command = handoff(&world, 3, 0x7C);
    let first = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        verdict(&first),
        Verdict::Admitted,
        "the first exit: the bridge reads what the first build writes"
    );
    world.later(20);
    world.complete(&first.admitted[0]);
    let record = world.records.get_mut(&shard(3)).unwrap();
    assert_eq!(record.owner, host(1), "premise");
    record.checkpoint = Some(session_at(record, record.attempts - 2));
    record.standby = Some(host(3));
    for number in 2..=4 {
        built(&mut world, number, Some(BRIDGE));
    }
    for _ in 0..20 {
        if gate.unreleased().count() == 0 {
            break;
        }
        world.later(20);
        tick(&mut gate, &mut world, Vec::new());
    }
    assert_eq!(
        gate.unreleased().count(),
        0,
        "premise: the handoff is released"
    );
    (world, gate)
}

fn onto_last() -> Release {
    Release {
        formats: steps(),
        colors: vec![A],
        ..release(2, LAST)
    }
}

#[test]
fn a_roll_onto_a_build_that_reads_less_of_the_checkpoint_forms_waits_for_a_checkpoint_of_the_owner_s_own_tenure()
 {
    let (mut world, mut gate) = handed_onto_the_bridge();
    world.later(20);
    let held = tick(&mut gate, &mut world, vec![start(A, onto_last())]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!(
        held_at(&held),
        (State::Held, Some(Reason::Incompatible), Vec::new()),
        "the second exit: the owner's tenure on the bridge took the slot that the first build wrote, and the \
         restart's target does not read that build's version"
    );
    for _ in 0..3 {
        world.later(20);
        let again = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(
            held_at(&again),
            (State::Held, Some(Reason::Incompatible), Vec::new())
        );
    }
    let (mut cold, mut beside) = (world.clone(), gate.clone());
    cold.records.get_mut(&shard(3)).unwrap().checkpoint = None;
    cold.later(20);
    let rolled = tick(&mut beside, &mut cold, Vec::new());
    assert_eq!(
        held_at(&rolled),
        (State::Admitting, None, vec![(1, 1)]),
        "a record that names no checkpoint gives the target no slot to load"
    );
    let record = world.records.get_mut(&shard(3)).unwrap();
    record.checkpoint = Some(session_at(record, record.attempts));
    world.later(20);
    let rolled = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        held_at(&rolled),
        (State::Admitting, None, vec![(1, 1)]),
        "the record names a checkpoint of the owner's own tenure, which the bridge wrote"
    );
}

#[test]
fn control_ends_uncompared_rolls_the_owner_over_a_slot_that_the_first_build_wrote() {
    let (mut world, mut gate) = handed_onto_the_bridge();
    world.later(20);
    let rolled = with_plant(Plant::EndsUncompared, || {
        tick(&mut gate, &mut world, vec![start(A, onto_last())])
    });
    assert_eq!(
        held_at(&rolled),
        (State::Admitting, None, vec![(1, 1)]),
        "two exits that the comparison of written versions admits leave the shard on a build that does not read \
         the slot's version"
    );
}

const NEXT: [u8; 32] = [0xC3; 32];

#[test]
fn a_roll_beside_a_standby_whose_build_reads_less_of_the_checkpoint_forms_waits_for_the_owner_s_own_checkpoint()
 {
    let (mut world, mut gate) = handed_onto_the_bridge();
    let mut formats = steps();
    formats.push((NEXT, FormatSet::current()));
    let onto_next = Release {
        formats,
        colors: vec![A],
        ..release(2, NEXT)
    };
    let (mut equal, mut beside) = (world.clone(), gate.clone());
    equal.later(20);
    let rolled = tick(&mut beside, &mut equal, vec![start(A, onto_next.clone())]);
    assert_eq!(
        held_at(&rolled),
        (State::Admitting, None, vec![(1, 1)]),
        "the target and each standby read what the bridge reads, so the earlier tenure's slot holds no roll"
    );
    built(&mut world, 3, Some(LAST));
    world.later(20);
    let held = tick(&mut gate, &mut world, vec![start(A, onto_next)]);
    assert_eq!(held.decisions, [Decision::Accepted]);
    assert_eq!(
        held_at(&held),
        (State::Held, Some(Reason::Incompatible), Vec::new()),
        "the target reads what the bridge reads, and the standby that takes shard 3 over behind the roll does not"
    );
    let record = world.records.get_mut(&shard(3)).unwrap();
    record.checkpoint = Some(session_at(record, record.attempts));
    world.later(20);
    let rolled = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(held_at(&rolled), (State::Admitting, None, vec![(1, 1)]));
}

#[test]
fn a_handoff_onto_a_build_that_reads_less_of_the_checkpoint_forms_is_admitted_over_an_earlier_tenure_s_slot()
 {
    let (mut world, mut gate) = handed_onto_the_bridge();
    built(&mut world, 3, Some(LAST));
    world.later(20);
    let command = handoff(&world, 3, 0x7D);
    let outcome = tick(&mut gate, &mut world, vec![command]);
    assert_eq!(
        verdict(&outcome),
        Verdict::Admitted,
        "a transfer withdraws behind the checkpoint that its own drain publishes, which the owner's build writes"
    );
}
