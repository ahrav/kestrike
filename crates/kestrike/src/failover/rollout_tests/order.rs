use super::baseline::rollback_of;
use super::complete::{DONE, run};
use super::decision::{Kind, Statement};
use super::handover::successor;
use super::*;

const HALTED: Option<Reason> = Some(Reason::StoreRegression);
const OVERTAKEN: Decision = Decision::Refused(Reason::Overtaken);
const PRESUMED: Option<Reason> = Some(Reason::Halted);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    Start,
    Rollback,
    Resume,
}

const SENT: [Sent; 3] = [Sent::Start, Sent::Rollback, Sent::Resume];

fn command(sent: Sent, id: u64) -> Command {
    match sent {
        Sent::Start => start(A, release(id, NEW)),
        Sent::Rollback => rollback_of(release(id, NEW)),
        Sent::Resume => resumption(),
    }
}

/// A rollback that holds the release, the authorization and the order of `start` as they stand.
fn rolled(start: &Command) -> Command {
    let Command::Start {
        release,
        authorization,
        order,
    } = start.clone()
    else {
        unreachable!("the command is a start");
    };
    Command::Rollback {
        release,
        authorization,
        order,
    }
}

/// `start` with the one change that `alter` makes.
fn altered(start: &Command, alter: impl FnOnce(&mut Release, &mut Authorization)) -> Command {
    let mut second = start.clone();
    let Command::Start {
        release,
        authorization,
        ..
    } = &mut second
    else {
        unreachable!("the command is a start");
    };
    alter(release, authorization);
    second
}

fn held() -> World {
    let mut world = solo();
    world.inputs.operator = true;
    world
}

fn alarm(gate: &mut Gate, world: &mut World) {
    world.later(1);
    world.inputs.store_alarm = true;
    let alarmed = tick(gate, world, Vec::new());
    assert_eq!(alarmed.reason, HALTED);
    world.inputs.store_alarm = false;
}

fn left(gate: &Gate) -> (Option<u64>, Option<Reason>) {
    let installed = gate.installed().map(|(release, _)| release.id);
    (installed, gate.halt())
}

fn decided(gate: &mut Gate, world: &mut World, command: Command) -> Vec<Decision> {
    world.later(1);
    tick(gate, world, vec![command]).decisions
}

fn first(sent: Sent) -> (Gate, World, Command) {
    let (mut gate, mut world) = (gate(), held());
    if sent == Sent::Resume {
        let base = decided(&mut gate, &mut world, command(Sent::Start, 1));
        assert_eq!(base, [Decision::Accepted]);
        alarm(&mut gate, &mut world);
    }
    let first = command(sent, 1);
    let taken = decided(&mut gate, &mut world, first.clone());
    assert_eq!(taken, [Decision::Accepted], "{sent:?}");
    assert_eq!(left(&gate), (Some(1), None), "{sent:?}");
    (gate, world, first)
}

fn lineage(gate: &Gate, world: &World) -> [(&'static str, Gate); 3] {
    let heir = successor(gate, world);
    let second = successor(&heir, world);
    [
        ("the gate", gate.clone()),
        ("its successor", heir),
        ("the successor of its successor", second),
    ]
}

#[test]
fn a_late_copy_of_a_start_a_rollback_or_a_resume_installs_nothing_and_clears_no_halt() {
    let histories = [
        ("behind the install of another release", true, false),
        ("behind a halt that rose later", false, true),
        (
            "behind the install of another release and a later halt",
            true,
            true,
        ),
    ];
    for sent in SENT {
        for (history, installs, halts) in histories {
            let (mut gate, mut world, copy) = first(sent);
            if installs {
                let other = decided(&mut gate, &mut world, command(Sent::Start, 2));
                assert_eq!(other, [Decision::Accepted], "{sent:?} {history}");
            }
            if halts {
                alarm(&mut gate, &mut world);
            }
            let answer = match installs {
                true => OVERTAKEN,
                false => Decision::Accepted,
            };
            let stands = (Some(1 + u64::from(installs)), HALTED.filter(|_| halts));
            assert_eq!(left(&gate), stands, "{sent:?} {history}");
            for (name, mut gate) in lineage(&gate, &world) {
                let mut world = world.clone();
                let late = decided(&mut gate, &mut world, copy.clone());
                let read = (late, left(&gate));
                assert_eq!(read, (vec![answer], stands), "{sent:?} {history}: {name}");
            }
        }
    }
}

#[test]
fn a_copy_of_the_highest_command_reads_its_first_answer_behind_ticks_that_changed_the_gate() {
    let (mut gate, mut world) = (gate(), solo());
    let installed = tick(&mut gate, &mut world, vec![start(A, release(1, NEW))]);
    assert_eq!(installed.decisions, [Decision::Accepted]);
    let next = start(B, release(1, NEW));
    let early = decided(&mut gate, &mut world, next.clone());
    let order = [Decision::Refused(Reason::Order)];
    assert_eq!(early, order);
    let (reads, _) = run(&mut gate, &mut world, installed.admitted, 12);
    assert_eq!(reads.last(), Some(&DONE));
    let color = |gate: &Gate| gate.installed().map(|(_, granted)| granted.wave().color);
    for (name, mut gate) in lineage(&gate, &world) {
        let mut world = world.clone();
        let copied = decided(&mut gate, &mut world, next.clone());
        assert_eq!((copied, color(&gate)), (order.to_vec(), Some(A)), "{name}");
        let again = decided(&mut gate, &mut world, anew(next.clone()));
        let taken = (vec![Decision::Accepted], Some(B));
        assert_eq!((again, color(&gate)), taken, "{name}");
    }
}

#[test]
fn a_second_command_under_a_decided_order_is_refused_and_changes_nothing() {
    let (mut gate, mut world) = (gate(), held());
    let order = mint();
    let taken = at(order, command(Sent::Start, 1));
    assert_eq!(
        decided(&mut gate, &mut world, taken.clone()),
        [Decision::Accepted]
    );
    alarm(&mut gate, &mut world);
    let stands = (Some(1), HALTED);
    let seconds = [
        (
            "a rollback of the installed release",
            command(Sent::Rollback, 1),
        ),
        ("a rollback of another release", command(Sent::Rollback, 2)),
        ("a resume", command(Sent::Resume, 1)),
        (
            "a start of another release",
            altered(&taken, |release, _| release.id += 1),
        ),
        (
            "the start under another end",
            altered(&taken, |_, held| *held = held.ending(held.until_us() + 1)),
        ),
        ("the start's own fields as a rollback", rolled(&taken)),
        (
            "the start under another policy",
            altered(&taken, |release, _| release.policy += 1),
        ),
        (
            "the start under a decision of another author",
            altered(&taken, |release, held| {
                let (wave, issued_s) = (held.wave(), held.issued_s());
                let decision = Statement {
                    change_author: "another",
                    ..Statement::of(Kind::Start, release, wave, issued_s)
                };
                *held = decision.taken(wave, held.until_us());
            }),
        ),
    ];
    for (name, second) in seconds {
        for (of, mut gate) in lineage(&gate, &world) {
            let mut world = world.clone();
            let refused = decided(&mut gate, &mut world, at(order, second.clone()));
            assert_eq!(
                (refused, left(&gate)),
                (vec![OVERTAKEN], stands),
                "{name}: {of}"
            );
            let copied = decided(&mut gate, &mut world, taken.clone());
            let first = (vec![Decision::Accepted], stands);
            assert_eq!((copied, left(&gate)), first, "{name}: {of}");
        }
    }
    let (mut gate, mut world) = (super::gate(), held());
    let order = mint();
    let batch = vec![
        at(order, command(Sent::Start, 1)),
        at(order, command(Sent::Rollback, 2)),
    ];
    let both = tick(&mut gate, &mut world, batch);
    assert_eq!(both.decisions, [Decision::Accepted, OVERTAKEN]);
    assert_eq!(left(&gate), (Some(1), None));
}

#[test]
fn the_gate_of_a_reopen_holds_the_highest_order_of_the_gate_it_replaces() {
    for halts in [false, true] {
        let (mut gate, mut world, copy) = first(Sent::Rollback);
        let highest = command(Sent::Start, 2);
        let other = decided(&mut gate, &mut world, highest.clone());
        assert_eq!(other, [Decision::Accepted], "halts {halts}");
        if halts {
            alarm(&mut gate, &mut world);
        }
        let mut reopened = Gate::succeeding(bounds(), &gate);
        reopened.rebuild([], [], None, world.now_us).unwrap();
        let stands = (halts.then_some(2), HALTED.filter(|_| halts));
        assert_eq!(left(&reopened), stands, "halts {halts}");
        let late = decided(&mut reopened, &mut world, copy);
        assert_eq!(
            (late, left(&reopened)),
            (vec![OVERTAKEN], stands),
            "halts {halts}"
        );
        let again = decided(&mut reopened, &mut world, highest);
        let first = (vec![Decision::Accepted], stands);
        assert_eq!((again, left(&reopened)), first, "halts {halts}");
    }
    let mut unseeded = Gate::new(bounds());
    unseeded.presume(Order::of(200, 0));
    let mut world = held();
    let mut reopened = Gate::succeeding(bounds(), &unseeded);
    reopened.rebuild([], [], None, world.now_us).unwrap();
    world.later(1);
    tick(&mut reopened, &mut world, Vec::new());
    let old = at(Order::of(200, 0), command(Sent::Resume, 1));
    let stands = (None, PRESUMED);
    assert_eq!(
        (decided(&mut reopened, &mut world, old), left(&reopened)),
        (vec![OVERTAKEN], stands)
    );
    let new = at(Order::of(200, 1), command(Sent::Resume, 1));
    assert_eq!(
        (decided(&mut reopened, &mut world, new), left(&reopened)),
        (vec![Decision::Accepted], (None, None))
    );
}

fn unread(floor: Order, earlier: Option<&Gate>, world: &mut World) -> Gate {
    let mut gate = Gate::new(bounds());
    gate.presume(floor);
    let record = earlier.map(Gate::handover);
    gate.rebuild([], [], record, world.now_us).unwrap();
    world.later(1);
    let surveyed = tick(&mut gate, world, Vec::new());
    assert_eq!(surveyed.reason, PRESUMED);
    gate
}

#[test]
fn a_gate_opened_unread_refuses_each_command_at_or_below_the_floor_of_its_open() {
    let floor = Order::of(200, 0);
    let below = [Order::of(199, u32::MAX), floor];
    let passed = Order::of(200, 1);
    for sent in SENT {
        let mut world = held();
        let gate = unread(floor, None, &mut world);
        for order in below {
            let (mut gate, mut world) = (gate.clone(), world.clone());
            let old = decided(&mut gate, &mut world, at(order, command(sent, 1)));
            let read = (old, left(&gate));
            assert_eq!(
                read,
                (vec![OVERTAKEN], (None, PRESUMED)),
                "{sent:?} {order:?}"
            );
        }
        let (mut gate, mut world) = (gate, world);
        let new = decided(&mut gate, &mut world, at(passed, command(sent, 1)));
        let taken = match sent {
            Sent::Start => (vec![Decision::Refused(Reason::Halted)], (None, PRESUMED)),
            Sent::Rollback => (vec![Decision::Accepted], (Some(1), None)),
            Sent::Resume => (vec![Decision::Accepted], (None, None)),
        };
        assert_eq!((new, left(&gate)), taken, "{sent:?}");
    }
}

#[test]
fn a_floor_set_with_no_halt_refuses_each_old_command_and_keeps_a_halt_that_latched_since() {
    let (mut earlier, mut world) = (gate(), solo());
    let sent = command(Sent::Start, 1);
    let first = tick(&mut earlier, &mut world, vec![sent.clone()]);
    assert_eq!(first.decisions, [Decision::Accepted]);
    let log = first.admitted.clone();
    assert_eq!(log.len(), 1);
    let old = [sent, command(Sent::Rollback, 1), command(Sent::Resume, 1)];
    let mut gate = Gate::new(bounds());
    gate.rebuild(log, [], None, world.now_us).unwrap();
    gate.floor(Order::of(RUN_S + 1, 0));
    assert_eq!(left(&gate), (None, None));
    world.later(10_001);
    let late = tick(&mut gate, &mut world, Vec::new());
    let stands = (None, Some(Reason::ProgressUnverified));
    assert_eq!((late.reason, left(&gate)), (stands.1, stands));
    for command in old {
        let read = decided(&mut gate, &mut world, command.clone());
        assert_eq!(
            (read, left(&gate)),
            (vec![OVERTAKEN], stands),
            "{command:?}"
        );
    }
    let resume = at(Order::of(RUN_S + 1, 1), command(Sent::Resume, 1));
    assert_eq!(decided(&mut gate, &mut world, resume), [Decision::Accepted]);
}

#[test]
fn a_stale_record_behind_an_unread_open_holds_the_higher_of_its_order_and_the_floor() {
    let (mut earlier, mut world) = (gate(), held());
    let held = at(Order::of(100, 5), command(Sent::Start, 1));
    assert_eq!(
        decided(&mut earlier, &mut world, held.clone()),
        [Decision::Accepted]
    );
    let stands = (Some(1), PRESUMED);
    let resume = |order: Order| at(order, command(Sent::Resume, 1));
    let rows = [
        (
            "a floor above the record's order",
            Order::of(200, 0),
            OVERTAKEN,
            Order::of(150, 1),
            Order::of(200, 1),
        ),
        (
            "a floor below the record's order",
            Order::of(100, 0),
            Decision::Accepted,
            Order::of(100, 4),
            Order::of(100, 6),
        ),
        (
            "a floor at the record's order",
            Order::of(100, 5),
            OVERTAKEN,
            Order::of(100, 4),
            Order::of(100, 6),
        ),
    ];
    for (name, floor, copied, between, above) in rows {
        let mut world = world.clone();
        let mut gate = unread(floor, Some(&earlier), &mut world);
        let copy = decided(&mut gate, &mut world, held.clone());
        assert_eq!((copy, left(&gate)), (vec![copied], stands), "{name}");
        let old = decided(&mut gate, &mut world, resume(between));
        assert_eq!((old, left(&gate)), (vec![OVERTAKEN], stands), "{name}");
        let new = decided(&mut gate, &mut world, resume(above));
        let resumed = (vec![Decision::Accepted], (Some(1), None));
        assert_eq!((new, left(&gate)), resumed, "{name}");
    }
}

#[test]
fn an_answer_given_ahead_of_the_first_rebuild_decides_no_order() {
    let (mut earlier, mut world) = (gate(), held());
    let held = at(Order::of(100, 5), command(Sent::Rollback, 1));
    assert_eq!(
        decided(&mut earlier, &mut world, held.clone()),
        [Decision::Accepted]
    );
    alarm(&mut earlier, &mut world);
    let stands = (Some(1), HALTED);
    let early = [Decision::Refused(Reason::Rebuilding)];
    let rows = [
        (
            "above the record's order",
            at(Order::of(100, 6), command(Sent::Rollback, 2)),
            Decision::Accepted,
            (Some(2), None),
        ),
        (
            "below the record's order",
            at(Order::of(100, 4), command(Sent::Rollback, 2)),
            OVERTAKEN,
            stands,
        ),
        (
            "another command at the record's order",
            at(Order::of(100, 5), command(Sent::Rollback, 2)),
            OVERTAKEN,
            stands,
        ),
        (
            "a copy of the record's command",
            held.clone(),
            Decision::Accepted,
            stands,
        ),
    ];
    for (name, sent, behind, left_behind) in rows {
        let mut world = world.clone();
        let mut gate = Gate::new(bounds());
        for _ in 0..2 {
            let ahead = decided(&mut gate, &mut world, sent.clone());
            assert_eq!(ahead, early, "{name}");
        }
        let record = earlier.handover();
        gate.rebuild([], [], record, world.now_us).unwrap();
        for _ in 0..2 {
            let read = decided(&mut gate, &mut world, sent.clone());
            assert_eq!((read, left(&gate)), (vec![behind], left_behind), "{name}");
        }
    }
}

#[test]
fn a_resume_refused_ahead_of_an_unread_gate_s_first_rebuild_clears_the_halt_behind_it() {
    let (mut earlier, mut world) = (gate(), held());
    let held = at(Order::of(100, 5), command(Sent::Rollback, 1));
    assert_eq!(
        decided(&mut earlier, &mut world, held),
        [Decision::Accepted]
    );
    let resume = at(Order::of(200, 1), command(Sent::Resume, 1));
    let mut gate = Gate::new(bounds());
    gate.presume(Order::of(200, 0));
    let ahead = decided(&mut gate, &mut world, resume.clone());
    assert_eq!(ahead, [Decision::Refused(Reason::Rebuilding)]);
    gate.rebuild([], [], earlier.handover(), world.now_us)
        .unwrap();
    world.later(1);
    let surveyed = tick(&mut gate, &mut world, Vec::new());
    assert_eq!(surveyed.reason, PRESUMED);
    let behind = decided(&mut gate, &mut world, resume);
    assert_eq!(
        (behind, left(&gate)),
        (vec![Decision::Accepted], (Some(1), None))
    );
}

#[test]
fn a_resume_ahead_of_the_first_rebuild_of_a_gate_with_no_halt_is_refused_and_decided_behind_it() {
    let (mut earlier, mut world, _) = first(Sent::Start);
    alarm(&mut earlier, &mut world);
    let resume = command(Sent::Resume, 1);
    let mut gate = Gate::new(bounds());
    let ahead = decided(&mut gate, &mut world, resume.clone());
    let refused = vec![Decision::Refused(Reason::Rebuilding)];
    assert_eq!((ahead, left(&gate)), (refused, (None, None)));
    let log = earlier.unreleased().copied();
    gate.rebuild(log, [], earlier.handover(), world.now_us)
        .unwrap();
    assert_eq!(left(&gate), (Some(1), HALTED));
    let accepted = vec![Decision::Accepted];
    let behind = decided(&mut gate, &mut world, resume.clone());
    assert_eq!((behind, left(&gate)), (accepted.clone(), (Some(1), None)));
    alarm(&mut gate, &mut world);
    let copy = decided(&mut gate, &mut world, resume);
    assert_eq!((copy, left(&gate)), (accepted, (Some(1), HALTED)));
}

#[test]
fn a_gate_that_waits_for_a_later_rebuild_decides_the_order_it_refuses() {
    let (mut earlier, mut world, _) = first(Sent::Start);
    alarm(&mut earlier, &mut world);
    let mut gate = Gate::succeeding(bounds(), &earlier);
    let sent = command(Sent::Rollback, 2);
    let refused = vec![Decision::Refused(Reason::Rebuilding)];
    let stands = (Some(1), HALTED);
    let waiting = decided(&mut gate, &mut world, sent.clone());
    assert_eq!((waiting, left(&gate)), (refused.clone(), stands));
    let log = earlier.unreleased().copied();
    gate.rebuild(log, [], None, world.now_us).unwrap();
    let copy = decided(&mut gate, &mut world, sent.clone());
    assert_eq!((copy, left(&gate)), (refused, stands));
    let renewed = decided(&mut gate, &mut world, anew(sent));
    let installed = (vec![Decision::Accepted], (Some(2), None));
    assert_eq!((renewed, left(&gate)), installed);
}

#[test]
fn a_copy_reads_the_detail_of_its_first_answer() {
    let (mut gate, mut world) = (gate(), held());
    let listless = Release {
        formats: vec![(OLD, FormatSet::current())],
        ..release(1, NEW)
    };
    let sent = start(A, listless);
    let first = tick(&mut gate, &mut world, vec![sent.clone()]);
    let digest = Detail::Digest {
        host: None,
        digest: NEW,
    };
    let refused = (vec![Decision::Refused(Reason::Digest)], vec![Some(digest)]);
    assert_eq!((first.decisions, first.details), refused);
    for (name, mut gate) in lineage(&gate, &world) {
        let mut world = world.clone();
        world.later(1);
        let copy = tick(&mut gate, &mut world, vec![sent.clone()]);
        assert_eq!((copy.decisions, copy.details), refused, "{name}");
    }
}
