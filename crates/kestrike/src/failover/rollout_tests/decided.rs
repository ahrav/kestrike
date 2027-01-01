//! DECIDED of the gate over the fixture zone: which decision installs a wave, how often one start decision does, and
//! what the gate does with a wave whose decision the directory names no more.

use std::ops::{Deref, DerefMut};

use sha2::{Digest, Sha256};

use super::super::complete::crowd;
use super::super::decision::{Kind, Statement};
use super::super::gate::tick_on;
use super::*;

/// The time of issue of the cases' first decision, above the start of every phase that came before it.
const ISSUED_S: u64 = 10_000;
/// The start of a phase behind that issue.
const NEXT_S: u32 = 20_000;
const WAVE: Wave = Wave {
    zone: ZONE,
    color: A,
};

fn sha(file: &str) -> [u8; 32] {
    Sha256::digest(file).into()
}

fn file(kind: Kind, release: &Release, issued_s: u64) -> String {
    Statement::of(kind, release, WAVE, issued_s).to_string()
}

/// The command `kind` of `release` for color A under the decision file `file`, with a new order.
fn under(kind: Kind, release: &Release, file: &str) -> Command {
    let read = Authorization::read(file.as_bytes(), WAVE, u64::MAX, 1 << 40, 0);
    let (release, authorization) = (release.clone(), read.expect("the decision file reads"));
    let order = mint();
    match kind {
        Kind::Start => Command::Start {
            release,
            authorization,
            order,
        },
        Kind::Rollback => Command::Rollback {
            release,
            authorization,
            order,
        },
    }
}

/// A world whose directory names `decisions`, the start's and then the rollback's.
struct Named {
    world: World,
    decisions: [Option<[u8; 32]>; 2],
}

impl Named {
    fn over(world: World) -> Self {
        let decisions = [None; 2];
        Self { world, decisions }
    }
}

impl Deref for Named {
    type Target = World;

    fn deref(&self) -> &World {
        &self.world
    }
}

impl DerefMut for Named {
    fn deref_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

fn tick(gate: &mut Gate, world: &mut Named, commands: Vec<Command>) -> TickOutcome {
    let mut observation = world.world.observation();
    [observation.start_decision, observation.rollback_decision] = world.decisions;
    tick_on(gate, &observation, commands)
}

/// What a tick with the one command `command` decides, with the cause of a decision that does not stand.
fn decided(gate: &mut Gate, world: &mut Named, command: Command) -> (Decision, Option<Undecided>) {
    world.later(1);
    let outcome = tick(gate, world, vec![command]);
    let cause = outcome.details[0].map(|detail| match detail {
        Detail::Undecided(cause) => cause,
        other => panic!("{other:?} is no cause of a decision"),
    });
    (outcome.decisions[0], cause)
}

const ACCEPTED: (Decision, Option<Undecided>) = (Decision::Accepted, None);

fn refused(cause: Undecided) -> (Decision, Option<Undecided>) {
    (Decision::Refused(Reason::Authorization), Some(cause))
}

/// A world whose operator's hold stands, so an installed wave admits nothing and a later command finds no action.
fn held() -> Named {
    let mut world = Named::over(World::new());
    world.inputs.operator = true;
    world
}

#[test]
fn a_command_installs_only_under_the_decision_that_the_directory_names_for_its_kind_and_release() {
    let (toward, former) = (release(1, NEW), release(2, OLD));
    let back = file(Kind::Rollback, &former, ISSUED_S);
    let stated = Statement {
        rollback: Some(sha(&back)),
        ..Statement::of(Kind::Start, &toward, WAVE, ISSUED_S)
    };
    let start = stated.to_string();
    let named = [Some(sha(&start)), Some(sha(&back))];
    let digit = |mut digest: [u8; 32]| {
        digest[31] ^= 1;
        digest
    };
    let receipt = digit(stated.receipt);
    let receipt = Statement { receipt, ..stated }.to_string();
    let register = digit(stated.register);
    let register = Statement { register, ..stated }.to_string();
    let alone = file(Kind::Start, &toward, ISSUED_S);
    let onto = file(Kind::Start, &former, ISSUED_S);
    let forth = file(Kind::Rollback, &toward, ISSUED_S);
    let (begin, turn) = (Kind::Start, Kind::Rollback);
    let rows = [
        ("the named start", begin, &start, named, ACCEPTED),
        ("the named rollback", turn, &back, named, ACCEPTED),
        (
            "no decision named",
            begin,
            &start,
            [None; 2],
            refused(Undecided::Unnamed),
        ),
        (
            "no rollback named",
            turn,
            &back,
            [named[0], None],
            refused(Undecided::Unnamed),
        ),
        (
            "the two named in each other's place",
            begin,
            &start,
            [named[1], named[0]],
            refused(Undecided::Unnamed),
        ),
        (
            "another receipt",
            begin,
            &receipt,
            named,
            refused(Undecided::Unnamed),
        ),
        (
            "another register",
            begin,
            &register,
            named,
            refused(Undecided::Unnamed),
        ),
        (
            "a start whose rollback is not named",
            begin,
            &start,
            [named[0], None],
            refused(Undecided::Rollback),
        ),
        (
            "a start whose rollback another one replaced",
            begin,
            &start,
            [named[0], Some(sha(&forth))],
            refused(Undecided::Rollback),
        ),
        (
            "a start with no way back",
            begin,
            &alone,
            [Some(sha(&alone)), None],
            ACCEPTED,
        ),
        (
            "a start decision for a rollback",
            turn,
            &onto,
            [Some(sha(&onto)); 2],
            refused(Undecided::Kind),
        ),
        (
            "a rollback decision for a start",
            begin,
            &forth,
            [Some(sha(&forth)); 2],
            refused(Undecided::Kind),
        ),
    ];
    for (name, kind, file, decisions, expected) in rows {
        let (mut world, mut gate) = (held(), gate());
        world.decisions = decisions;
        let release = match kind {
            Kind::Start => &toward,
            Kind::Rollback => &former,
        };
        let command = under(kind, release, file);
        assert_eq!(decided(&mut gate, &mut world, command), expected, "{name}");
        let installed = gate.installed().map(|(release, _)| release.id);
        let wanted = (expected == ACCEPTED).then_some(release.id);
        assert_eq!(installed, wanted, "{name}");
    }
}

/// The decision binds the release's whole descriptor. Each row changes one part of it behind the decision.
#[test]
fn a_decision_for_one_release_starts_no_other_descriptor() {
    let toward = release(1, NEW);
    let start = file(Kind::Start, &toward, ISSUED_S);
    type Change = fn(&mut Release);
    let rows: [(&str, Change); 6] = [
        ("another id", |release| release.id = 3),
        ("another configuration", |release| {
            release.configuration[0] ^= 1
        }),
        ("another policy", |release| release.policy += 1),
        ("another color order", |release| release.colors.reverse()),
        ("a further color", |release| release.colors.push(Color(7))),
        ("another format row", |release| {
            release.formats[1].1 = reads_above(FormatSet::current());
        }),
    ];
    for (name, change) in rows {
        let (mut world, mut gate) = (held(), gate());
        world.decisions = [Some(sha(&start)), None];
        let mut other = toward.clone();
        change(&mut other);
        let read = decided(&mut gate, &mut world, under(Kind::Start, &other, &start));
        assert_eq!(read, refused(Undecided::Release), "{name}");
        assert_eq!(
            decided(&mut gate, &mut world, under(Kind::Start, &toward, &start)),
            ACCEPTED
        );
    }
    let (mut world, mut gate) = (held(), gate());
    world.decisions = [Some(sha(&start)), None];
    let other = under(Kind::Start, &release(1, OLD), &start);
    let target = (Decision::Refused(Reason::Authorization), None);
    assert_eq!(decided(&mut gate, &mut world, other), target);
}

/// One start decision is one wave: it renews its own wave and starts no second one behind a rollback or a later start.
/// A rollback decision goes on with the one return it names, as often as it is given.
#[test]
fn a_start_decision_renews_its_own_wave_and_starts_no_second_one() {
    let (toward, former) = (release(1, NEW), release(2, OLD));
    let start = file(Kind::Start, &toward, ISSUED_S);
    let back = file(Kind::Rollback, &former, ISSUED_S);
    let later = file(Kind::Start, &toward, ISSUED_S + 1);
    let twin = Statement {
        receipt: [0x63; 32],
        ..Statement::of(Kind::Start, &toward, WAVE, ISSUED_S + 1)
    };
    let twin = twin.to_string();
    let (mut world, mut gate) = (held(), gate());
    let mut given = |kind: Kind, file: &str| {
        let release = match kind {
            Kind::Start => &toward,
            Kind::Rollback => &former,
        };
        world.decisions = [Some(sha(file)), Some(sha(&back))];
        decided(&mut gate, &mut world, under(kind, release, file))
    };
    assert_eq!(given(Kind::Start, &start), ACCEPTED);
    assert_eq!(given(Kind::Start, &start), ACCEPTED, "its own wave again");
    assert_eq!(given(Kind::Rollback, &back), ACCEPTED);
    let spent = refused(Undecided::Spent);
    assert_eq!(given(Kind::Start, &start), spent, "behind the rollback");
    assert_eq!(given(Kind::Rollback, &back), ACCEPTED, "the return goes on");
    assert_eq!(given(Kind::Start, &later), ACCEPTED, "a later decision");
    assert_eq!(given(Kind::Start, &start), spent, "behind a later start");
    assert_eq!(
        given(Kind::Start, &twin),
        spent,
        "another decision of that second"
    );
    assert_eq!(given(Kind::Start, &later), ACCEPTED, "its own wave again");
}

/// The renewal admits no second restart of the shard in flight, and a start that another check refuses uses nothing.
#[test]
fn a_start_refused_busy_uses_no_decision_and_a_renewal_restarts_nothing_twice() {
    let toward = release(1, NEW);
    let start = file(Kind::Start, &toward, ISSUED_S);
    let mut world = Named::over(World::new());
    let mut gate = gate();
    world.decisions = [Some(sha(&start)), None];
    let command = handoff(&world, 2, 7);
    let moved = tick(&mut gate, &mut world, vec![command]).admitted[0];
    let busy = (Decision::Refused(Reason::Busy), None);
    assert_eq!(
        decided(&mut gate, &mut world, under(Kind::Start, &toward, &start)),
        busy
    );
    world.complete(&moved);
    world.later(20);
    tick(&mut gate, &mut world, Vec::new());
    assert_eq!(gate.unreleased().count(), 0);
    world.later(20);
    let first = tick(
        &mut gate,
        &mut world,
        vec![under(Kind::Start, &toward, &start)],
    );
    assert_eq!(first.decisions, [Decision::Accepted]);
    assert_eq!(admitted_pairs(&first), [(1, 1)]);
    let again = tick(
        &mut gate,
        &mut world,
        vec![under(Kind::Start, &toward, &start)],
    );
    assert_eq!(again.decisions, [Decision::Accepted]);
    assert_eq!(again.admitted, []);
    assert_eq!(gate.unreleased().count(), 1);
}

/// `gate` after a first tick behind its start and a `Resume` of the halt it came with.
fn resumed_behind(mut gate: Gate, world: &mut Named) -> Gate {
    world.later(1);
    tick(&mut gate, world, Vec::new());
    let (decision, _) = decided(&mut gate, world, at(Order::of(NEXT_S, 1), resumption()));
    assert_eq!(decision, Decision::Accepted);
    gate
}

/// A gate used a start decision and then a rollback decision. Each road leads to another gate, which refuses that
/// start decision under a new order. A gate that took no record, or whose predecessor was unread, also refuses a
/// start decision that nobody used and that was issued ahead of its phase.
#[test]
fn no_gate_behind_one_that_used_a_start_decision_starts_a_wave_by_it() {
    type Road = fn(Gate, &mut Named) -> Gate;
    let roads: [(&str, Road, bool); 5] = [
        (
            "a reopen with no halt",
            |used, world| {
                let mut next = Gate::succeeding(bounds(), &used);
                next.rebuild([], [], None, world.now_us).unwrap();
                next
            },
            false,
        ),
        (
            "a reopen over a latched halt",
            |mut used, world| {
                world.inputs.store_alarm = true;
                world.later(1);
                tick(&mut used, world, Vec::new());
                assert_eq!(used.halt(), Some(Reason::StoreRegression));
                world.inputs.store_alarm = false;
                let mut next = Gate::succeeding(bounds(), &used);
                next.rebuild([], [], None, world.now_us).unwrap();
                resumed_behind(next, world)
            },
            false,
        ),
        (
            "a successor with the record",
            |used, world| {
                let mut next = Gate::new(bounds());
                let record = used.handover();
                next.rebuild([], [], record, world.now_us).unwrap();
                next
            },
            false,
        ),
        (
            "a successor with the log alone",
            |_, world| {
                let mut next = Gate::new(bounds());
                next.rebuild([], [], None, world.now_us).unwrap();
                next.floor(Order::of(NEXT_S, 0));
                next
            },
            true,
        ),
        (
            "a successor of an unread gate",
            |_, world| {
                let mut next = Gate::new(bounds());
                next.presume(Order::of(NEXT_S, 0));
                next.rebuild([], [], None, world.now_us).unwrap();
                resumed_behind(next, world)
            },
            true,
        ),
    ];
    let (toward, former) = (release(1, NEW), release(2, OLD));
    let back = file(Kind::Rollback, &former, ISSUED_S);
    let issues = [ISSUED_S, ISSUED_S + 1, u64::from(NEXT_S) + 1];
    let [used, unused, fresh] = issues.map(|issued_s| file(Kind::Start, &toward, issued_s));
    for (name, road, floored) in roads {
        let (mut world, mut gate) = (held(), gate());
        world.decisions = [Some(sha(&used)), Some(sha(&back))];
        let start = under(Kind::Start, &toward, &used);
        assert_eq!(decided(&mut gate, &mut world, start), ACCEPTED);
        let rollback = under(Kind::Rollback, &former, &back);
        assert_eq!(decided(&mut gate, &mut world, rollback), ACCEPTED);
        let mut next = road(gate, &mut world);
        let mut given = |counter: u32, file: &str| {
            world.decisions[0] = Some(sha(file));
            let command = at(
                Order::of(NEXT_S, counter),
                under(Kind::Start, &toward, file),
            );
            decided(&mut next, &mut world, command)
        };
        let spent = refused(Undecided::Spent);
        assert_eq!(given(2, &used), spent, "{name}");
        let behind = if floored { spent } else { ACCEPTED };
        assert_eq!(
            given(3, &unused),
            behind,
            "{name}: issued ahead of the phase"
        );
        assert_eq!(
            given(4, &fresh),
            ACCEPTED,
            "{name}: issued behind its start"
        );
    }
}

/// A successor that takes the record of a wave goes on with it under the wave's own decision. Where its predecessor is
/// unread the record can be older than that gate's last install, so the wave takes a decision issued behind the open.
/// In the very second of the loop's first open the wave's own decision renews it, and another one starts nothing.
#[test]
fn a_successor_renews_the_recorded_wave_by_its_decision_unless_its_predecessor_is_unread() {
    let toward = release(1, NEW);
    let spent = refused(Undecided::Spent);
    let rows = [
        (false, ISSUED_S, ACCEPTED),
        (true, ISSUED_S, spent),
        (true, u64::from(NEXT_S), ACCEPTED),
    ];
    for (unread, issued_s, own) in rows {
        let start = file(Kind::Start, &toward, issued_s);
        let another = Statement {
            receipt: [0x63; 32],
            ..Statement::of(Kind::Start, &toward, WAVE, issued_s)
        };
        let another = another.to_string();
        let (mut world, mut gate) = (held(), gate());
        world.decisions = [Some(sha(&start)), None];
        let first = under(Kind::Start, &toward, &start);
        assert_eq!(decided(&mut gate, &mut world, first), ACCEPTED);
        let mut next = Gate::new(bounds());
        if unread {
            next.presume(Order::of(NEXT_S, 0));
        }
        next.rebuild([], [], gate.handover(), world.now_us).unwrap();
        if unread {
            next = resumed_behind(next, &mut world);
        }
        for (counter, given, expected) in [(2, &another, spent), (3, &start, own)] {
            world.decisions[0] = Some(sha(given));
            let order = Order::of(NEXT_S, counter);
            let again = at(order, under(Kind::Start, &toward, given));
            assert_eq!(
                decided(&mut next, &mut world, again),
                expected,
                "unread {unread}, issued at {issued_s}, order {counter}"
            );
        }
    }
}

/// A delivery reads the name on the view that it is given. Behind the admission, and ahead of any tick on that view, one
/// that differs in the name of the wave's own decision alone delivers nothing. Once a tick read the loss, no view does,
/// one with the name back included.
#[test]
fn a_view_without_the_wave_s_decision_delivers_no_restart_ahead_of_its_tick() {
    let toward = release(1, NEW);
    for (kind, own) in [(Kind::Start, 0), (Kind::Rollback, 1)] {
        let given = file(kind, &toward, ISSUED_S);
        let mut world = Named::over(solo());
        let mut gate = gate();
        world.decisions[own] = Some(sha(&given));
        let first = tick(&mut gate, &mut world, vec![under(kind, &toward, &given)]);
        let id = first.admitted[0].id;
        let mut another = world.decisions;
        another[own] = Some([0x77; 32]);
        let refused = Err(Reason::Authorization);
        for (decisions, expected) in [
            ([None; 2], refused),
            (another, refused),
            (world.decisions, Ok(())),
        ] {
            let mut observation = world.world.observation();
            [observation.start_decision, observation.rollback_decision] = decisions;
            let verdict = gate.deliverable(id, &observation);
            assert_eq!(verdict, expected, "{kind:?} {decisions:?}");
        }
        let named = std::mem::take(&mut world.decisions);
        tick(&mut gate, &mut world, Vec::new());
        let mut observation = world.world.observation();
        [observation.start_decision, observation.rollback_decision] = named;
        let verdict = gate.deliverable(id, &observation);
        assert_eq!(verdict, refused, "{kind:?}, the name back");
    }
}

/// What the tick between a wave's first finished restart and its next one reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Between {
    Named,
    /// The directory does not name the wave's decision.
    Dropped,
    /// The directory names no decision of the other kind. For a start that is the rollback decision it states.
    OtherDropped,
    /// The tick reads no directory.
    Unread,
    /// The decision is not named on a tick that the gate refuses at the bound of its kept baselines.
    DroppedOverBound,
}

/// Host 1 owns shards 1 and 5 and is alone in color A. Behind the finished restart of shard 1 one tick reads the
/// directory as `between` states, and the next reads the decision named again. The wave goes on by itself unless a tick
/// read its own decision dropped; then no restart is admitted until the command is given anew. The kind of the decision,
/// and not whether the gate reads the release as a way back, tells which name counts. The tick between reads the cause
/// that comes first, the operator's hold or the refusal at the bound, and the next one reads `Authorization`.
#[test]
fn a_wave_whose_decision_the_directory_dropped_is_held_until_its_command_is_given_anew() {
    let held = (State::Held, Some(Reason::Authorization));
    let toward = release(1, NEW);
    let orders = [Kind::Start, Kind::Rollback].map(|kind| [(kind, false), (kind, true)]);
    for (kind, behind) in orders.into_iter().flatten() {
        let (own, other, beside) = match kind {
            Kind::Start => (0, 1, Kind::Rollback),
            Kind::Rollback => (1, 0, Kind::Start),
        };
        let stated = sha(&file(beside, &release(2, OLD), ISSUED_S));
        let given = Statement {
            rollback: (kind == Kind::Start).then_some(stated),
            ..Statement::of(kind, &toward, WAVE, ISSUED_S)
        };
        let given = given.to_string();
        for between in [
            Between::Named,
            Between::Dropped,
            Between::OtherDropped,
            Between::Unread,
            Between::DroppedOverBound,
        ] {
            let mut world = Named::over(solo());
            let extra = crowd(&mut world);
            let mut gate = gate();
            if behind {
                let earlier = file(beside, &toward, ISSUED_S - 1);
                world.decisions[other] = Some(sha(&earlier));
                world.inputs.operator = true;
                let installed = decided(&mut gate, &mut world, under(beside, &toward, &earlier));
                assert_eq!(installed, ACCEPTED);
                world.inputs.operator = false;
                world.later(20);
            }
            world.decisions[own] = Some(sha(&given));
            world.decisions[other] = Some(stated);
            let named = world.decisions;
            let first = tick(&mut gate, &mut world, vec![under(kind, &toward, &given)]);
            assert_eq!(admitted_pairs(&first), [(1, 1)], "{kind:?} {between:?}");
            world.inputs.operator = true;
            world.later(20);
            world.complete(&first.admitted[0]);
            match between {
                Between::Named | Between::Unread => {}
                Between::Dropped | Between::DroppedOverBound => world.decisions[own] = None,
                Between::OtherDropped => world.decisions[other] = None,
            }
            if between == Between::DroppedOverBound {
                world.omitted.clone_from(&extra);
            }
            let outcome = match between {
                Between::Unread => gate.unobserved(world.now_us),
                _ => tick(&mut gate, &mut world, Vec::new()),
            };
            let cause = match between {
                Between::Unread => Reason::Store,
                Between::DroppedOverBound => Reason::Inventory,
                _ => Reason::OperatorHold,
            };
            let read = (outcome.state, outcome.reason);
            assert_eq!(read, (State::Held, Some(cause)), "{kind:?} {between:?}");
            world.omitted.clear();
            world.decisions = named;
            world.inputs.operator = false;
            world.later(20);
            let back = tick(&mut gate, &mut world, Vec::new());
            let lapsed = matches!(between, Between::Dropped | Between::DroppedOverBound);
            if lapsed {
                assert_eq!((back.state, back.reason), held, "{kind:?} {between:?}");
                assert_eq!(back.admitted, [], "{kind:?} {between:?}");
                world.later(20);
                let anew = tick(&mut gate, &mut world, vec![under(kind, &toward, &given)]);
                assert_eq!(anew.decisions, [Decision::Accepted]);
                assert_eq!(admitted_pairs(&anew), [(1, 5)], "{kind:?} {between:?}");
            } else {
                assert_eq!(admitted_pairs(&back), [(1, 5)], "{kind:?} {between:?}");
            }
        }
    }
}

/// A restart that its owner resumed in place is proposed again once its backoff has passed. Where a tick between read the
/// wave's decision dropped, no retry is admitted until the command is given anew, also with the name back.
#[test]
fn a_resumed_restart_is_retried_behind_a_dropped_decision_only_once_its_command_is_given_anew() {
    let toward = release(1, NEW);
    let given = file(Kind::Start, &toward, ISSUED_S);
    let named = [Some(sha(&given)), None];
    for dropped in [false, true] {
        let (mut world, mut gate) = (Named::over(solo()), gate());
        world.decisions = named;
        let start = under(Kind::Start, &toward, &given);
        let first = tick(&mut gate, &mut world, vec![start]);
        world.later(1);
        world.entry(1).exit = exit(first.admitted[0].id, resumed());
        if dropped {
            world.decisions = [None; 2];
        }
        tick(&mut gate, &mut world, Vec::new());
        world.decisions = named;
        world.later(100);
        let mut retried = tick(&mut gate, &mut world, Vec::new());
        if dropped {
            let held = (State::Held, Some(Reason::Authorization));
            assert_eq!((retried.state, retried.reason), held);
            assert_eq!(retried.admitted, []);
            let anew = under(Kind::Start, &toward, &given);
            retried = tick(&mut gate, &mut world, vec![anew]);
        }
        assert_eq!(admitted_pairs(&retried), [(1, 1)], "dropped {dropped}");
        assert_eq!(retried.admitted[0].retry, 1);
    }
}

/// A color that read done stays done where the directory names its decision no more. Its wave has not lapsed: a
/// handoff in flight holds a repeat of its start, which it would not hold behind a lapse. Where the name goes ahead of
/// the tick that grades the color's last restart (`late`), that tick reads done all the same.
#[test]
fn a_settled_color_stays_done_without_its_decision() {
    let only = Release {
        colors: vec![A],
        ..release(1, NEW)
    };
    let given = file(Kind::Start, &only, ISSUED_S);
    let named = [Some(sha(&given)), None];
    for late in [false, true] {
        let mut world = Named::over(World::new());
        world.records.remove(&shard(5));
        let mut gate = gate_with(2, 2);
        world.decisions = named;
        let mut commands = vec![under(Kind::Start, &only, &given)];
        let mut pending = Vec::new();
        let (mut restarts, mut unnamed) = (0, 0);
        let done = (0..20).any(|_| {
            unnamed += u32::from(world.decisions == [None; 2]);
            world.later(20);
            pending.drain(..).for_each(|action| world.complete(&action));
            let outcome = tick(&mut gate, &mut world, std::mem::take(&mut commands));
            restarts += outcome.admitted.len();
            pending.extend(outcome.admitted);
            if late && restarts == 2 {
                world.decisions = [None; 2];
            }
            outcome.state == State::Done
        });
        assert!(done, "the color reads done, late {late}");
        assert_eq!((restarts, unnamed), (2, u32::from(late)));
        if late {
            continue;
        }
        world.later(20);
        let command = handoff(&world, 2, 9);
        let moved = tick(&mut gate, &mut world, vec![command]);
        assert_eq!(moved.admitted.len(), 1, "{:?}", moved.decisions);
        world.decisions = [None; 2];
        world.later(1);
        let after = tick(&mut gate, &mut world, Vec::new());
        assert_eq!(after.state, State::Done);
        world.decisions = named;
        let again = decided(&mut gate, &mut world, under(Kind::Start, &only, &given));
        assert_eq!(again, (Decision::Refused(Reason::Busy), None));
    }
}
