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
        let mut rows = Family::ALL.map(|family| before.versions(family));
        rows[Family::Receipt.position()] = Versions {
            reads: (receipt.reads.0, raised),
            writes,
        };
        FormatSet::new(rows).unwrap()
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
    let mut world = World::new();
    for number in 1..=4 {
        built(&mut world, number, Some(READER));
    }
    let mut gate = gate();
    let Some(target) = target else {
        world.later(20);
        return (world, gate);
    };
    let mut commands = vec![start(A, onto(target))];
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
    assert_eq!(expected.len(), 6);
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
const HANDOFF_DELIVERY: &str = "a delivery of a handoff onto another build under no release";
const UNNAMED_DELIVERY: &str = "a delivery of a handoff onto a host that names no build";
const RETRY: &str = "a retry of a handoff onto another build under no release";
const UNNAMED: [&str; 4] = [
    "a handoff under a release from a host that names no build",
    "a handoff under a release onto a host that names no build",
    "a handoff under no release from a host that names no build",
    "a handoff under no release onto a host that names no build",
];

fn later_failures() -> Vec<&'static str> {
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
    match gate.deliverable(canary.id, &world.observation()) {
        Err(Reason::Incompatible) => {
            built(&mut world, 3, Some(READER));
            assert_eq!(gate.deliverable(canary.id, &world.observation()), Ok(()));
        }
        _ => failures.push(RESTART_DELIVERY),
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
        if gate.deliverable(moved.id, &world.observation()) != Err(refusal) {
            failures.push(name);
        }
        built(&mut world, 3, Some(READER));
        assert_eq!(gate.deliverable(moved.id, &world.observation()), Ok(()));
    }
    world.entry(1).exit = exit(moved.id, resumed());
    let resumed_in_place = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(resumed_in_place.reason, Some(Reason::Resumed));
    built(&mut world, 3, Some(BEFORE));
    world.later(100);
    let held = tick(&mut gate, &mut world, Vec::new());
    match (held.state, held.reason, held.admitted.len()) {
        (State::Held, Some(Reason::Digest), 0) => {
            built(&mut world, 3, Some(READER));
            world.later(1);
            let retried = tick(&mut gate, &mut world, Vec::new());
            assert_eq!(admitted_pairs(&retried), [(1, 1)]);
        }
        _ => failures.push(RETRY),
    }
    let mut names = UNNAMED.into_iter();
    for target in [Some(READER), None] {
        let (world, gate) = settled(target);
        for end in [1, 3] {
            let (mut world, mut gate) = (world.clone(), gate.clone());
            built(&mut world, end, None);
            let command = handoff(&world, 1, 0x73);
            let outcome = tick(&mut gate, &mut world, vec![command]);
            let name = names.next().unwrap();
            if verdict(&outcome) != Verdict::Refused(Reason::Stale, None) {
                failures.push(name);
            }
        }
    }
    failures
}

#[test]
fn a_delivery_a_retry_and_an_end_that_names_no_build_are_judged_by_the_two_ends() {
    assert_eq!(
        later_failures(),
        Vec::<&str>::new(),
        "the delivery check and the retry compare the two ends as the admission does, and an end that names no build reads stale"
    );
}

#[test]
fn control_ends_uncompared_delivers_retries_and_admits_past_the_two_ends() {
    let failures = with_plant(Plant::EndsUncompared, later_failures);
    let [from, onto, bare_from, bare_onto] = UNNAMED;
    let expected = [
        RESTART_DELIVERY,
        HANDOFF_DELIVERY,
        UNNAMED_DELIVERY,
        RETRY,
        from,
        onto,
        bare_from,
        bare_onto,
    ];
    assert_eq!(
        failures, expected,
        "a request was delivered, a retry admitted or a handoff admitted past the comparison of its two ends"
    );
}
