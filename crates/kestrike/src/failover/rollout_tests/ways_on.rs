use super::*;

const THIRD: [u8; 32] = [0x33; 32];
const FOURTH: [u8; 32] = [0x44; 32];
const UNLISTED: [u8; 32] = [0x77; 32];
const STEP_US: u64 = 20;

type Pair = (State, Option<Reason>);
type Listed = Vec<([u8; 32], FormatSet)>;
type Spoil = fn(&mut World, &Action);

fn frames(writes: (u32, u32)) -> FormatSet {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame);
    let mut rows = Family::ALL.map(|each| current.versions(each));
    rows[Family::Frame.position()] = Versions {
        reads: (frame.reads.0, frame.writes.1 + 1),
        writes,
    };
    FormatSet::new(rows).unwrap()
}

fn ahead() -> FormatSet {
    let next = FormatSet::current().versions(Family::Frame).writes.1 + 1;
    frames((next, next))
}

fn reader() -> FormatSet {
    frames(FormatSet::current().versions(Family::Frame).writes)
}

fn listed(id: u64, target: [u8; 32], formats: Listed) -> Release {
    Release {
        formats,
        ..release(id, target)
    }
}

fn as_rollback(command: Command) -> Command {
    let Command::Start {
        release,
        authorization,
    } = command
    else {
        unreachable!()
    };
    Command::Rollback {
        release,
        authorization,
    }
}

fn back_to(also: &[[u8; 32]]) -> Command {
    let mut release = release(3, OLD);
    let current = FormatSet::current();
    let added = also.iter().map(|&digest| (digest, current));
    release.formats.extend(added);
    as_rollback(start(A, release))
}

fn answer(
    gate: &Gate,
    world: &World,
    commands: Vec<Command>,
) -> (Vec<Decision>, Pair, Option<u64>) {
    let (mut gate, mut world) = (gate.clone(), world.clone());
    let outcome = tick(&mut gate, &mut world, commands);
    let pair = (outcome.state, outcome.reason);
    (outcome.decisions, pair, installed_id(&gate))
}

fn halted_behind_a_canary(
    first: Listed,
    reason: Reason,
    spoil: Spoil,
) -> (Gate, World, ExitOperation) {
    let (mut gate, mut world) = (gate(), solo());
    let command = start(A, listed(1, NEW, first));
    let canary = tick(&mut gate, &mut world, vec![command]).admitted[0];
    world.later(1);
    tick(&mut gate, &mut world, Vec::new());
    spoil(&mut world, &canary);
    let outcome = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(
        (outcome.state, outcome.reason),
        (State::Halted, Some(reason))
    );
    let unreleased: Vec<ExitOperation> = gate.unreleased().map(|action| action.id).collect();
    assert_eq!(unreleased, [canary.id]);
    (gate, world, canary.id)
}

fn unlisted_build(world: &mut World, _: &Action) {
    world.hosts.get_mut(&host(4)).unwrap().digest = Some(UNLISTED);
}

fn unread_build(world: &mut World, _: &Action) {
    world.hosts.get_mut(&host(4)).unwrap().digest = Some(THIRD);
}

fn withdrawn(world: &mut World, _: &Action) {
    world.renew(host(3));
    world.entry(3).withdrawal = Some(Withdrawal::Conflict);
}

fn damaged_load(world: &mut World, action: &Action) {
    world.complete(action);
    world.entry(1).retention = damaged();
}

/// The gate stays `Halted` with the same reason when a `Resume` arrives while the halt's cause stands.
/// After the canary's `Abandon`, the gate rejects a `Rollback` for a different release ID with `Reason::Digest` if the reported build falls outside that release's `formats` list.
#[test]
fn a_halt_on_a_build_or_a_load_stands_through_a_resume_and_refuses_the_rollback() {
    let current = FormatSet::current();
    let plain = || vec![(OLD, current), (NEW, current)];
    let unread = vec![(OLD, current), (NEW, current), (THIRD, ahead())];
    let builds: [(Reason, Listed, Spoil); 2] = [
        (Reason::Digest, plain(), unlisted_build),
        (Reason::Incompatible, unread, unread_build),
    ];
    for (reason, first, spoil) in builds {
        let (gate, world, canary) = halted_behind_a_canary(first, reason, spoil);
        let halted = (State::Halted, Some(reason));
        let abandon = Command::Abandon { id: canary };
        let resumed = answer(&gate, &world, vec![Command::Resume]);
        assert_eq!(resumed, (vec![Decision::Accepted], halted, Some(1)));
        let (unlisted, pair, id) = answer(&gate, &world, vec![abandon, back_to(&[])]);
        let refused = Decision::Refused(Reason::Digest);
        assert_eq!(unlisted, [Decision::Accepted, refused], "{reason:?}");
        assert_eq!((pair, id), (halted, Some(1)), "{reason:?}");
    }
    let (gate, world, canary) = halted_behind_a_canary(plain(), Reason::Digest, unlisted_build);
    let abandon = Command::Abandon { id: canary };
    let (listed, pair, id) = answer(&gate, &world, vec![abandon, back_to(&[UNLISTED])]);
    assert_eq!(listed, [Decision::Accepted, Decision::Accepted]);
    assert_ne!(pair.0, State::Halted);
    assert_eq!(id, Some(3));

    let loads: [(Reason, Spoil); 2] = [
        (Reason::Withdrawal, withdrawn),
        (Reason::LoadDamage, damaged_load),
    ];
    for (reason, spoil) in loads {
        let (gate, world, canary) = halted_behind_a_canary(plain(), reason, spoil);
        let halted = (State::Halted, Some(reason));
        let resumed = answer(&gate, &world, vec![Command::Resume]);
        assert_eq!(resumed, (vec![Decision::Accepted], halted, Some(1)));
        let (back, pair, id) = answer(&gate, &world, vec![back_to(&[])]);
        assert_eq!(back, [Decision::Refused(Reason::Busy)], "{reason:?}");
        assert_eq!((pair, id), (halted, Some(1)), "{reason:?}");
        let abandon = Command::Abandon { id: canary };
        let (freed, pair, id) = answer(&gate, &world, vec![abandon, back_to(&[])]);
        assert_eq!(
            freed,
            [Decision::Accepted, Decision::Accepted],
            "{reason:?}"
        );
        assert_ne!(pair.0, State::Halted, "{reason:?}");
        assert_eq!(id, Some(3), "{reason:?}");
    }
}

#[derive(Debug, Default)]
struct Shown {
    decisions: Vec<Decision>,
    pairs: Vec<Pair>,
    actions: Vec<Action>,
}

impl Shown {
    fn last(&self) -> Pair {
        *self.pairs.last().unwrap()
    }
}

fn run(
    gate: &mut Gate,
    world: &mut World,
    mut commands: Vec<Command>,
    ticks: usize,
    land: fn(&mut World, &Action),
) -> Shown {
    let mut shown = Shown::default();
    let mut pending: Vec<Action> = Vec::new();
    for _ in 0..ticks {
        world.later(STEP_US);
        for action in pending.drain(..) {
            land(world, &action);
        }
        let outcome = tick(gate, world, std::mem::take(&mut commands));
        shown.decisions.extend(outcome.decisions.iter().copied());
        let pair = (outcome.state, outcome.reason);
        if shown.pairs.last() != Some(&pair) {
            shown.pairs.push(pair);
        }
        pending.extend(outcome.admitted.iter().copied());
        shown.actions.extend(outcome.admitted);
    }
    shown
}

fn onto_third(world: &mut World, action: &Action) {
    world.complete(action);
    world.hosts.get_mut(&action.host).unwrap().digest = Some(THIRD);
}

fn installed_id(gate: &Gate) -> Option<u64> {
    gate.installed().map(|(release, _)| release.id)
}

fn ways_on_from_a_build_halt(
    first: Listed,
    reason: Reason,
    other: Release,
    apart: Vec<(&'static str, Release, Reason)>,
) {
    let mut world = World::new();
    let quiet = world.hosts.get_mut(&host(3)).unwrap();
    quiet.digest = Some(THIRD);
    quiet.fresh = false;
    let mut gate = gate();
    let begun = vec![start(A, listed(1, NEW, first))];
    let started = run(&mut gate, &mut world, begun, 3, World::complete);
    assert_eq!(started.decisions, [Decision::Accepted]);
    assert_eq!(started.pairs, [(State::Held, Some(Reason::Stale))]);
    world.hosts.get_mut(&host(3)).unwrap().fresh = true;
    let fresh = run(&mut gate, &mut world, vec![], 3, World::complete);
    let halted = (State::Halted, Some(reason));
    assert_eq!(fresh.pairs, [halted]);
    assert!(fresh.actions.is_empty());

    let admitting = (State::Admitting, None);
    let accepted = Decision::Accepted;
    let refused = Decision::Refused;
    let other_id = other.id;
    let mut ways = vec![
        (
            "a resume alone",
            vec![Command::Resume],
            vec![accepted],
            halted,
            1,
        ),
        (
            "another id, as a start",
            vec![start(A, other.clone())],
            vec![refused(Reason::Halted)],
            halted,
            1,
        ),
        (
            "a resume and another id",
            vec![Command::Resume, start(A, other.clone())],
            vec![accepted, accepted],
            admitting,
            other_id,
        ),
        (
            "another id, as a rollback",
            vec![as_rollback(start(A, other))],
            vec![accepted],
            admitting,
            other_id,
        ),
    ];
    for (way, release, reason) in apart {
        let batch = vec![Command::Resume, start(A, release)];
        ways.push((way, batch, vec![accepted, refused(reason)], halted, 1));
    }
    for (way, commands, decisions, pair, id) in ways {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(shown.decisions, decisions, "{way}");
        assert_eq!(shown.last(), pair, "{way}");
        assert_eq!(installed_id(&gate), Some(id), "{way}");
        let admitted: Vec<Option<u64>> = shown.actions.iter().map(Action::release).collect();
        let restarts = admitted.iter().all(|&release| release == Some(id));
        assert!(restarts, "{way}: {admitted:?}");
        assert_eq!(admitted.is_empty(), pair == halted, "{way}");
    }
}

#[test]
fn a_digest_the_list_lacks_passes_the_start_under_a_stale_report_and_halts_the_wave_once_fresh() {
    let current = FormatSet::current();
    let first = vec![(OLD, current), (NEW, current)];
    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let same = listed(1, NEW, whole.clone());
    let apart = vec![(
        "a resume and the installed id with the entry added",
        same,
        Reason::Authorization,
    )];
    ways_on_from_a_build_halt(first, Reason::Digest, listed(2, NEW, whole), apart);
}

#[test]
fn a_listed_set_that_fails_the_comparison_passes_the_start_under_a_stale_report_and_halts_once_fresh()
 {
    let current = FormatSet::current();
    let first = vec![(OLD, current), (NEW, current), (THIRD, ahead())];
    let mut readable = first.clone();
    readable.push((FOURTH, reader()));
    let apart = vec![(
        "a resume and another id toward the same target",
        listed(2, NEW, first.clone()),
        Reason::Incompatible,
    )];
    let other = listed(2, FOURTH, readable);
    ways_on_from_a_build_halt(first, Reason::Incompatible, other, apart);
}

#[test]
fn a_resume_beside_a_refused_start_of_another_id_leaves_the_build_halt_latched() {
    let current = FormatSet::current();
    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let (mut gate, mut world) = (gate(), World::new());
    let begun = vec![start(A, release(1, NEW))];
    let shown = run(&mut gate, &mut world, begun, 2, onto_third);
    let halted = (State::Halted, Some(Reason::Digest));
    assert_eq!(shown.last(), halted);
    let canary = shown.actions[0].id;
    let accepted = Decision::Accepted;
    let rows = [
        (
            "the other id lacks the digest too",
            vec![Command::Resume, start(A, release(2, NEW))],
            vec![accepted, Decision::Refused(Reason::Digest)],
            halted,
            (1, vec![canary]),
        ),
        (
            "the canary of the installed id stands unreleased",
            vec![Command::Resume, start(A, listed(2, NEW, whole.clone()))],
            vec![accepted, Decision::Refused(Reason::Busy)],
            halted,
            (1, vec![canary]),
        ),
        (
            "the canary is abandoned in the same batch",
            vec![
                Command::Abandon { id: canary },
                Command::Resume,
                start(A, listed(2, NEW, whole.clone())),
            ],
            vec![accepted, accepted, accepted],
            (State::Admitting, None),
            (2, Vec::new()),
        ),
    ];
    for (row, commands, decisions, pair, (id, held)) in rows {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(shown.decisions, decisions, "{row}");
        assert_eq!(shown.last(), pair, "{row}");
        assert_eq!(installed_id(&gate), Some(id), "{row}");
        let before: Vec<ExitOperation> = (gate.unreleased())
            .map(|action| action.id)
            .filter(|id| !shown.actions.iter().any(|action| action.id == *id))
            .collect();
        assert_eq!(before, held, "{row}");
    }
}

fn second_host_onto_third(world: &mut World, action: &Action) {
    match action.host == host(2) {
        true => onto_third(world, action),
        false => world.complete(action),
    }
}

fn resume_on_a_stale_report(first: Listed, reason: Reason, other: Release) {
    let mut world = World::new();
    let fifth = Hosted {
        placement: placed(5, A),
        ..world.hosts[&host(1)].clone()
    };
    world.hosts.insert(host(5), fifth);
    world.put(sixth(5, 3));
    let mut gate = super::rules::gate_with(2, 1);
    let begun = vec![start(A, listed(1, NEW, first))];
    let shown = run(&mut gate, &mut world, begun, 4, second_host_onto_third);
    let halted = (State::Halted, Some(reason));
    assert_eq!(shown.last(), halted);
    world.hosts.get_mut(&host(2)).unwrap().fresh = false;
    let refused = Decision::Refused(Reason::Busy);
    let rows = [
        (
            "a resume alone",
            vec![Command::Resume],
            vec![Decision::Accepted],
        ),
        (
            "a resume beside a refused start of another id",
            vec![Command::Resume, start(A, other)],
            vec![Decision::Accepted, refused],
        ),
    ];
    for (row, commands, decisions) in rows {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let resumed = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(resumed.decisions, decisions, "{row}");
        assert_eq!(resumed.last(), (State::Admitting, None), "{row}");
        assert_eq!(gate.halt(), None, "{row}");
        assert_eq!(installed_id(&gate), Some(1), "{row}");
        assert_eq!(resumed.actions.len(), 1, "{row}");
        world.hosts.get_mut(&host(2)).unwrap().fresh = true;
        let fresh = run(&mut gate, &mut world, vec![], 1, World::complete);
        assert_eq!(fresh.last(), halted, "{row}");
    }
}

#[test]
fn a_resume_while_the_offending_report_is_stale_clears_the_halt_and_the_wave_admits_again() {
    let current = FormatSet::current();
    let plain = vec![(OLD, current), (NEW, current)];
    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    resume_on_a_stale_report(plain, Reason::Digest, listed(2, NEW, whole));
    let unread = vec![(OLD, current), (NEW, current), (THIRD, ahead())];
    let mut readable = unread.clone();
    readable.push((FOURTH, reader()));
    let other = listed(2, FOURTH, readable);
    resume_on_a_stale_report(unread, Reason::Incompatible, other);
}
