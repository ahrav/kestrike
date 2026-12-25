use super::*;

const THIRD: [u8; 32] = [0x33; 32];
const UNLISTED: [u8; 32] = [0x77; 32];
const STEP_US: u64 = 20;

type Pair = (State, Option<Reason>);
type Listed = Vec<([u8; 32], FormatSet)>;
type Spoil = fn(&mut World, &Action);

/// `apart` is a format set whose frame version the target's set cannot read.
fn apart() -> FormatSet {
    let current = FormatSet::current();
    let frame = current.versions(Family::Frame).writes.1;
    let mut rows = Family::ALL.map(|each| current.versions(each));
    rows[Family::Frame.position()] = Versions::one(frame + 1);
    FormatSet::new(rows).unwrap()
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

fn answer(gate: &Gate, world: &World, commands: Vec<Command>) -> (Vec<Decision>, Pair) {
    let (mut gate, mut world) = (gate.clone(), world.clone());
    let outcome = tick(&mut gate, &mut world, commands);
    (outcome.decisions, (outcome.state, outcome.reason))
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
/// After the canary's `Abandon`, the gate refuses that `Rollback` with `Reason::Digest` when its list lacks the reported build.
#[test]
fn a_halt_on_a_build_or_a_load_stands_through_a_resume_and_refuses_the_rollback() {
    let current = FormatSet::current();
    let plain = || vec![(OLD, current), (NEW, current)];
    let unread = vec![(OLD, current), (NEW, current), (THIRD, apart())];
    let builds: [(Reason, Listed, Spoil); 2] = [
        (Reason::Digest, plain(), unlisted_build),
        (Reason::Incompatible, unread, unread_build),
    ];
    for (reason, first, spoil) in builds {
        let (gate, world, canary) = halted_behind_a_canary(first, reason, spoil);
        let halted = (State::Halted, Some(reason));
        let abandon = Command::Abandon { id: canary };
        let (resumed, pair) = answer(&gate, &world, vec![Command::Resume]);
        assert_eq!((resumed, pair), (vec![Decision::Accepted], halted));
        let (unlisted, pair) = answer(&gate, &world, vec![abandon, back_to(&[])]);
        let refused = Decision::Refused(Reason::Digest);
        assert_eq!(unlisted, [Decision::Accepted, refused], "{reason:?}");
        assert_eq!(pair, halted, "{reason:?}");
    }
    let (gate, world, canary) = halted_behind_a_canary(plain(), Reason::Digest, unlisted_build);
    let abandon = Command::Abandon { id: canary };
    let (listed, pair) = answer(&gate, &world, vec![abandon, back_to(&[UNLISTED])]);
    assert_eq!(listed, [Decision::Accepted, Decision::Accepted]);
    assert_ne!(pair.0, State::Halted);

    let loads: [(Reason, Spoil); 2] = [
        (Reason::Withdrawal, withdrawn),
        (Reason::LoadDamage, damaged_load),
    ];
    for (reason, spoil) in loads {
        let (gate, world, canary) = halted_behind_a_canary(plain(), reason, spoil);
        let halted = (State::Halted, Some(reason));
        let (resumed, pair) = answer(&gate, &world, vec![Command::Resume]);
        assert_eq!((resumed, pair), (vec![Decision::Accepted], halted));
        let (back, pair) = answer(&gate, &world, vec![back_to(&[])]);
        assert_eq!(back, [Decision::Refused(Reason::Busy)], "{reason:?}");
        assert_eq!(pair, halted, "{reason:?}");
        let abandon = Command::Abandon { id: canary };
        let (freed, pair) = answer(&gate, &world, vec![abandon, back_to(&[])]);
        assert_eq!(
            freed,
            [Decision::Accepted, Decision::Accepted],
            "{reason:?}"
        );
        assert_ne!(pair.0, State::Halted, "{reason:?}");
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

fn ways_on_from_a_build_halt(first: Listed, reason: Reason) {
    let current = FormatSet::current();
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

    let whole = vec![(OLD, current), (NEW, current), (THIRD, current)];
    let same = || start(A, listed(1, NEW, whole.clone()));
    let other = || start(A, listed(2, NEW, whole.clone()));
    let admitting = (State::Admitting, None);
    let accepted = Decision::Accepted;
    let refused = Decision::Refused;
    let ways = [
        (
            "the installed id with the entry added",
            vec![same()],
            vec![refused(Reason::Halted)],
            halted,
        ),
        (
            "a resume alone",
            vec![Command::Resume],
            vec![accepted],
            halted,
        ),
        (
            "a resume and the installed id with the entry added",
            vec![Command::Resume, same()],
            vec![accepted, refused(Reason::Authorization)],
            halted,
        ),
        (
            "another id with the entry, as a start",
            vec![other()],
            vec![refused(Reason::Halted)],
            halted,
        ),
        (
            "a resume and another id with the entry",
            vec![Command::Resume, other()],
            vec![accepted, accepted],
            admitting,
        ),
        (
            "another id with the entry, as a rollback",
            vec![as_rollback(other())],
            vec![accepted],
            admitting,
        ),
    ];
    for (way, commands, decisions, pair) in ways {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(shown.decisions, decisions, "{way}");
        assert_eq!(shown.last(), pair, "{way}");
    }
}

#[test]
fn a_digest_the_list_lacks_passes_the_start_under_a_stale_report_and_halts_the_wave_once_fresh() {
    let current = FormatSet::current();
    ways_on_from_a_build_halt(vec![(OLD, current), (NEW, current)], Reason::Digest);
}

#[test]
fn a_listed_set_that_fails_the_comparison_passes_the_start_under_a_stale_report_and_halts_once_fresh()
 {
    let current = FormatSet::current();
    let first = vec![(OLD, current), (NEW, current), (THIRD, apart())];
    ways_on_from_a_build_halt(first, Reason::Incompatible);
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
        ),
        (
            "the canary of the installed id stands unreleased",
            vec![Command::Resume, start(A, listed(2, NEW, whole.clone()))],
            vec![accepted, Decision::Refused(Reason::Busy)],
            halted,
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
        ),
    ];
    for (row, commands, decisions, pair) in rows {
        let (mut gate, mut world) = (gate.clone(), world.clone());
        let shown = run(&mut gate, &mut world, commands, 1, World::complete);
        assert_eq!(shown.decisions, decisions, "{row}");
        assert_eq!(shown.last(), pair, "{row}");
    }
}
