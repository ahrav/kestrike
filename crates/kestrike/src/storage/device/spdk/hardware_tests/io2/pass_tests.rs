//! The stepped capture pass over an open tenure of the simulated rig.

use std::cell::{Cell, RefCell};
use std::num::NonZeroUsize;
use std::path::Path;
use std::rc::Rc;

use super::super::cell::ops::{Local, Ops};
use super::super::cell::owner::{Cut, Storages, Tenure, open, stop, zero};
use super::super::cell::phases::Plan;
use super::super::cell::sim::Sim;
use super::super::cell::tape::Tape;
use super::super::cell::timed::{Bounds, Ends, Mode, run};
use super::pass::{Flight, Pass, Turn, Unit, Word, pace_us};
use super::tenure::{Counted, Paced, Spanned};
use super::tenure_tests::{Dir, FIRST_US, STEP_US, TAPE, plan};
use crate::failover::records::UNIT_ENTRIES;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{DeviceStatus, ReadEvent, ServingAuthority, ServingClock, Storage};

type Disk<'a> = <Sim<'a> as Rig<'a>>::Disk;

/// A simulated rig that hands the volume to `ahead` directly ahead of each simulated step, which under the paced rig is directly behind the pass's step, and to `behind` directly behind it.
struct Meddled<'p, 'a, A, B> {
    sim: &'p mut Sim<'a>,
    ahead: A,
    behind: B,
}

fn meddled<'p, 'a, A, B>(sim: &'p mut Sim<'a>, ahead: A, behind: B) -> Meddled<'p, 'a, A, B>
where
    A: FnMut(&mut RigVolume<'_, 'a, Disk<'a>>),
    B: FnMut(&mut RigVolume<'_, 'a, Disk<'a>>),
{
    Meddled { sim, ahead, behind }
}

impl<'a, A, B> Rig<'a> for Meddled<'_, 'a, A, B>
where
    A: FnMut(&mut RigVolume<'_, 'a, Disk<'a>>),
    B: FnMut(&mut RigVolume<'_, 'a, Disk<'a>>),
{
    type Disk = Disk<'a>;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'v>(
        &mut self,
        storage: &'v Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'v, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        (self.ahead)(volume);
        self.sim.step(volume, out);
        (self.behind)(volume);
    }

    fn read_failure(&self) -> Option<String> {
        self.sim.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

/// A serving clock at zero, the reading of the simulated rig's authority, that gives no sample while its flag is set.
struct Dimmed(Rc<Cell<bool>>);

impl ServingClock for Dimmed {
    fn now_us(&self) -> Option<u64> {
        (!self.0.get()).then_some(0)
    }
}

/// A predicate of a pass that reads true at its first call behind `count` calls, for [`stepped`] to take `count` steps.
fn steps(count: usize) -> impl Fn(&Pass<'_>) -> bool {
    let left = Cell::new(count);
    move |_| left.replace(left.get().saturating_sub(1)) == 0
}

/// A simulated rig that keeps, at each of its steps, the turn the pass stands at.
struct Watched<'p, 'a, 's> {
    sim: &'p mut Sim<'a>,
    pass: &'p RefCell<Pass<'s>>,
    seen: Vec<Turn>,
}

impl<'a> Rig<'a> for Watched<'_, 'a, '_> {
    type Disk = Disk<'a>;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'v>(
        &mut self,
        storage: &'v Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'v, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        self.seen.push(self.pass.borrow().turn());
        self.sim.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.sim.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

/// A tenure over `sim` behind a zeroing, a cold open and the tape's load, on a clock that gains [`STEP_US`] a reading.
fn loaded<'s, 'a>(
    sim: &mut Sim<'a>,
    dir: &Path,
    (plan, tape): (&Plan, &Tape),
    storages: &'s Storages,
    now: &Cell<u64>,
) -> Tenure<'s, 'a, Disk<'a>> {
    zero(sim, dir, &plan.shape, &mut || Ok(())).unwrap();
    let (record, tenure) = open(sim, dir, &plan.shape, storages, &mut || Ok(()));
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let classes = &plan.shape.classes;
    let mut ops = Local::new(sim, &mut tenure, tape.header().seed, classes).unwrap();
    let bounds = Bounds {
        concurrency: NonZeroUsize::new(2).unwrap(),
        cut_us: u64::MAX,
        cut: "limit",
        phase: "load",
        filling: true,
        ends: Ends::AtPoll,
    };
    let mut clock = || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    };
    let rows = (tape.load(), classes.as_slice());
    run(
        &mut ops,
        &mut clock,
        rows,
        Mode::Closed,
        bounds,
        &mut |_| Ok(()),
    )
    .unwrap();
    drop(ops);
    tenure
}

/// The microseconds that [`stepped`] puts between a step's reading and the clock's first reading behind that step, where the owner's loop reads its clock behind the device's poll. Less than [`STEP_US`], so the first reading behind a step is told from the next step's reading.
const POLLED_US: u64 = 100;

/// Steps the owner's loop over the paced `rig` until `until` reads true of the pass, and returns each turn the pass came to with the reading of the step that brought it there, and the count of steps. Each step takes a reading [`STEP_US`] behind the step before it, and the first reading behind that earlier step is [`POLLED_US`] behind it.
fn stepped<'s, 'a, R: Rig<'a, Disk = Disk<'a>>>(
    rig: &mut R,
    tenure: &mut Tenure<'s, 'a, Disk<'a>>,
    (pass, now): (&RefCell<Pass<'s>>, &Cell<u64>),
    until: impl Fn(&Pass<'s>) -> bool,
) -> (Vec<(Turn, u64)>, usize) {
    let plan = plan();
    let behind = Cell::new(None);
    let mut paced = Paced {
        rig,
        pass,
        read_us: now,
        behind_us: &behind,
    };
    let mut ops = Local::new(&mut paced, tenure, 6, &plan.shape.classes).unwrap();
    let (mut turns, mut steps, mut ended) = (Vec::new(), 0, Vec::new());
    let mut last = pass.borrow().turn();
    while !until(&pass.borrow()) {
        behind.set(Some(now.get() + POLLED_US));
        now.set(now.get() + STEP_US);
        ops.step(&mut ended);
        steps += 1;
        let turn = pass.borrow().turn();
        if turn != last {
            turns.push((turn, now.get()));
            last = turn;
        }
        assert!(steps < 1 << 20, "the pass stays at {last:?}");
    }
    (turns, steps)
}

/// The pace is the least whole number of microseconds that, taken once for each unit, sums past the spans: 26,647 microseconds for 14,636 units over 300 s, 30 s and 60 s.
#[test]
fn the_pace_is_the_least_interval_whose_sum_over_the_units_passes_the_spans() {
    assert_eq!(pace_us(390_000_000, 14_636), 26_647);
    for (outlast_us, units) in [
        (390_000_000, 14_636),
        (33_000_000, 2),
        (10, 5),
        (9, 5),
        (1, 1),
    ] {
        let pace = pace_us(outlast_us, units);
        let lasts = |pace: u64| u64::from(units) * pace;
        assert!(
            lasts(pace) > outlast_us && lasts(pace - 1) <= outlast_us,
            "{outlast_us} {units}"
        );
    }
    assert_eq!(
        pace_us(7, 0),
        8,
        "a stage of no unit paces as one of one unit"
    );
    assert_eq!(pace_us(u64::MAX, 1), u64::MAX);
}

/// The pass takes its transitions in the order of a tenure's duties, one a step: the walk in turns of `UNIT_ENTRIES` slots over a pool of more slots than one turn takes, the side list, the encode, then each unit's write, its result, its read-back and that result, the proof and the end. Each unit write follows the write before it by one pace, and the first step at or behind that time stages it.
#[test]
fn the_pass_takes_its_transitions_in_order_one_a_step_at_its_pace() {
    let (mut plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    plan.shape.keys = 8 + 40;
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let slots = tenure.volume().storage().pool().records().len();
    let turn = UNIT_ENTRIES as usize;
    assert!(
        slots > turn && slots <= 2 * turn,
        "premise: the walk takes two turns and a third that finds no slot: {slots}"
    );
    let outlast_us = 10_000_000;
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, outlast_us).unwrap());
    assert_eq!(
        (pass.borrow().turn(), pass.borrow().word()),
        (Turn::Idle, Word::Out)
    );
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    assert_eq!(
        (pass.borrow().turn(), pass.borrow().word()),
        (Turn::Walk, Word::InFlight)
    );
    let again = pass
        .borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap_err();
    assert_eq!(
        again.what, "capture-start: the pass has started",
        "one pass a tenure"
    );

    let walked = |pass: &Pass<'_>| pass.turn() != Turn::Walk;
    let (turns, walks) = stepped(&mut sim, &mut tenure, (&pass, &now), walked);
    assert_eq!(walks, 3, "{slots} slots");
    assert_eq!(turns.len(), 1);
    let (mut turns, ended) = (turns, |pass: &Pass<'_>| pass.ended());
    turns.extend(stepped(&mut sim, &mut tenure, (&pass, &now), ended).0);
    let units = pass.borrow().units();
    assert!(
        units >= 2,
        "premise: a stage of a header unit and a row unit: {units}"
    );
    let mut order = vec![Turn::Save, Turn::Encode];
    for unit in 0..units {
        let commands = [Unit::Write, Unit::Written, Unit::Read, Unit::Reading];
        order.extend(commands.map(|command| Turn::Unit(command(unit))));
    }
    order.extend([Turn::Prove, Turn::Finish, Turn::Ended]);
    let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
    assert_eq!(taken, order);

    let pace = pass.borrow().pace_us();
    assert_eq!(pace, pace_us(outlast_us, units));
    let came_to = |turn: Turn| turns.iter().find(|(came, _)| *came == turn).unwrap().1;
    let staged = |unit: u32| came_to(Turn::Unit(Unit::Written(unit)));
    for unit in 1..units {
        let behind = staged(unit) - staged(unit - 1);
        assert!(
            (pace..pace + STEP_US).contains(&behind),
            "unit {unit}: {behind}"
        );
    }
    let encoded = came_to(Turn::Unit(Unit::Write(0)));
    let first = staged(0) - encoded;
    assert!(
        (pace..pace + STEP_US).contains(&first),
        "the first write is due one pace behind the encode: {first}"
    );
    assert!(
        staged(units - 1) - encoded > outlast_us,
        "the last write is staged past the time the units outlast"
    );
    let mut pass = pass.into_inner();
    assert!(pass.intact() && pass.ended_early().is_none());
    assert_eq!(
        pass.encode_us(),
        Some(POLLED_US),
        "the step that encoded the cut, from its reading to the first reading behind it, short of the next step's"
    );
    assert_eq!(pass.word(), Word::Out, "an ended pass is not in flight");
    let again = pass.start(now.get(), || Ok(now.get())).unwrap_err();
    assert_eq!(again.what, "capture-start: the pass has started");
    assert!(
        pass.ended() && pass.intact() && pass.word() == Word::Out,
        "an ended pass starts no second pass and keeps what it read"
    );
    stop(&mut sim, tenure).unwrap();
}

/// A span counts the time up to a step under the word the pass held until that step: a pass in flight from its start to the step that ends it counts every step up to that one in flight, and none behind it.
#[test]
fn a_span_counts_a_pass_in_flight_up_to_the_step_that_ends_it() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    pass.borrow_mut().open(now.get());
    let (_, steps) = stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    let left = Cell::new(3usize);
    let three = |_: &Pass<'_>| left.replace(left.get().saturating_sub(1)) == 0;
    stepped(&mut sim, &mut tenure, (&pass, &now), three);
    let flown = Flight {
        in_flight_us: steps as u64 * STEP_US,
        released_us: 0,
    };
    assert_eq!(pass.borrow_mut().close(now.get()), flown);
    assert!(pass.borrow().intact());
    stop(&mut sim, tenure).unwrap();
}

/// A step of the paced rig makes the pass's transition ahead of the rig's own step, so the loop's reading behind the step follows the device's poll with no work of the pass between the two: at each of its steps the rig finds the pass at the turn that step's transition brought it to.
#[test]
fn the_paced_rig_steps_the_pass_ahead_of_the_device_s_poll() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let slots = tenure.volume().storage().pool().records().len();
    assert!(
        slots <= UNIT_ENTRIES as usize,
        "premise: the walk takes one turn and a second that finds no slot: {slots}"
    );
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let mut watched = Watched {
        sim: &mut sim,
        pass: &pass,
        seen: Vec::new(),
    };
    let mut paced = Paced {
        rig: &mut watched,
        pass: &pass,
        read_us: &now,
        behind_us: &Cell::new(None),
    };
    let mut ops = Local::new(&mut paced, &mut tenure, 6, &plan.shape.classes).unwrap();
    let mut ended = Vec::new();
    ops.step(&mut ended);
    ops.step(&mut ended);
    drop(ops);
    assert_eq!(watched.seen, [Turn::Walk, Turn::Save]);
    drop(pass);
    stop(&mut sim, tenure).unwrap();
}

/// With its pacing ended the pass stages each unit write at the step behind the read-back before it.
#[test]
fn an_unpaced_pass_writes_each_unit_at_the_step_behind_the_read_back_before_it() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let waits = |pass: &Pass<'_>| pass.turn() == Turn::Unit(Unit::Write(0));
    stepped(&mut sim, &mut tenure, (&pass, &now), waits);
    let left = Cell::new(100usize);
    let hundred = |_: &Pass<'_>| left.replace(left.get().saturating_sub(1)) == 0;
    let (turns, steps) = stepped(&mut sim, &mut tenure, (&pass, &now), hundred);
    assert_eq!(
        (turns, steps),
        (Vec::new(), 100),
        "the write waits for its pace"
    );
    pass.borrow_mut().unpace();
    let held = |pass: &Pass<'_>| pass.turn() != Turn::Unit(Unit::Write(0));
    let (turns, steps) = stepped(&mut sim, &mut tenure, (&pass, &now), held);
    assert_eq!(
        (turns.first().map(|turn| turn.0), steps),
        (Some(Turn::Unit(Unit::Written(0))), 1)
    );
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    assert!(pass.borrow().intact());
    stop(&mut sim, tenure).unwrap();
}

/// A span sums the time between its reads under the word each read finds: in flight from the pass's start, released from the first read behind an unrecorded insertion, and neither once the pass ended. A released pass ends early at its next unit write, with no proof.
#[test]
fn a_span_sums_the_time_in_flight_and_released_and_a_released_pass_ends_early() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let storage = tenure.volume().storage();
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap());
    let turns = |count: usize| {
        let left = Cell::new(count);
        move |_: &Pass<'_>| left.replace(left.get().saturating_sub(1)) == 0
    };

    pass.borrow_mut().open(now.get());
    stepped(&mut sim, &mut tenure, (&pass, &now), turns(3));
    let unstarted = pass.borrow_mut().close(now.get());
    assert_eq!(
        unstarted,
        Flight::default(),
        "no pass is in flight ahead of its start"
    );

    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    pass.borrow_mut().open(now.get());
    stepped(&mut sim, &mut tenure, (&pass, &now), turns(40));
    let close_us = now.get() + 100;
    let flown = Flight {
        in_flight_us: 40 * STEP_US + 100,
        released_us: 0,
    };
    assert_eq!(
        pass.borrow_mut().close(close_us),
        flown,
        "the close reads once more"
    );
    assert_eq!(
        pass.borrow().turn(),
        Turn::Unit(Unit::Write(0)),
        "premise: the pass waits for its pace"
    );

    pass.borrow_mut().open(now.get());
    stepped(&mut sim, &mut tenure, (&pass, &now), turns(7));
    super::cell_form::membership(storage).unwrap().joined(false);
    assert_eq!(pass.borrow().word(), Word::Released);
    stepped(&mut sim, &mut tenure, (&pass, &now), turns(5));
    let split = Flight {
        in_flight_us: 7 * STEP_US,
        released_us: 5 * STEP_US,
    };
    assert_eq!(pass.borrow_mut().close(now.get()), split);
    assert_eq!(
        pass.borrow_mut().close(now.get() + 9),
        Flight::default(),
        "no span is open"
    );

    pass.borrow_mut().unpace();
    pass.borrow_mut().open(now.get());
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    let ended = pass.borrow_mut().close(now.get() + 1_000);
    let two = Flight {
        in_flight_us: 0,
        released_us: 2 * STEP_US,
    };
    assert_eq!(
        ended, two,
        "released up to the step that ended it, behind the step that ended it early, and neither once it ended"
    );
    let pass = pass.into_inner();
    let cut = pass.ended_early().map(|cut| cut.what.as_str());
    assert_eq!(
        (cut, pass.intact()),
        (Some("capture-unit 0: Released"), false)
    );
    assert_eq!(pass.word(), Word::Out);
    stop(&mut sim, tenure).unwrap();
}

/// The pass reads intact only behind the storage's proof: a pass that an unrecorded insertion released ahead of its proof ends early there, with every unit written and read back.
#[test]
fn a_pass_released_ahead_of_its_proof_ends_early_and_does_not_read_intact() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let storage = tenure.volume().storage();
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let proves = |pass: &Pass<'_>| pass.turn() == Turn::Prove;
    stepped(&mut sim, &mut tenure, (&pass, &now), proves);
    super::cell_form::membership(storage).unwrap().joined(false);
    let (turns, _) = stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
    assert_eq!(taken, [Turn::Finish, Turn::Ended]);
    let pass = pass.into_inner();
    let cut = pass.ended_early().map(|cut| cut.what.as_str());
    assert_eq!(
        (cut, pass.intact()),
        (Some("capture-proof Released"), false)
    );
    stop(&mut sim, tenure).unwrap();
}

/// A unit command that the device fails, and a unit that reads back other bytes than the stage holds, each end the pass early at that unit, with no proof taken.
#[test]
fn a_failed_unit_command_and_an_unequal_read_back_each_end_the_pass_early() {
    let start_form = include_str!("cell_form.rs") == include_str!("cell_form.start.rs");
    let failed = if start_form {
        "capture-unit 1: Failed { slot: 0, unit: 1 }"
    } else {
        "capture-unit 1: Failed { slot: 0, unit: 1, count: 1 }"
    };
    let rows = [
        (
            Unit::Written(1),
            Fault::Status(DeviceStatus::Kernel(-5)),
            failed,
        ),
        (
            Unit::Reading(1),
            Fault::CorruptSuccess,
            "capture-unit 1: read back other bytes",
        ),
    ];
    for (at, fault, why) in rows {
        let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
        let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
        let layout = plan.shape.admitted().unwrap();
        let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
        pass.borrow_mut()
            .start(now.get(), || Ok(now.get()))
            .unwrap();
        let (control, faulted) = (sim.control().unwrap().clone(), Cell::new(0));
        let ended = |pass: &Pass<'_>| {
            if pass.turn() == Turn::Unit(at) {
                for token in control.ready(Stage::Execute) {
                    control.fault(token, fault);
                    faulted.set(faulted.get() + 1);
                }
            }
            pass.ended()
        };
        let (turns, _) = stepped(&mut sim, &mut tenure, (&pass, &now), ended);
        assert_eq!(faulted.get(), 1, "premise: the unit's one command: {why}");
        let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
        assert!(!taken.contains(&Turn::Prove), "{why}: {taken:?}");
        assert_eq!(
            taken[taken.len() - 2..],
            [Turn::Finish, Turn::Ended],
            "{why}"
        );
        let pass = pass.into_inner();
        let cut = pass.ended_early().map(|cut| cut.what.as_str());
        assert_eq!((cut, pass.intact()), (Some(why), false));
        stop(&mut sim, tenure).unwrap();
    }
}

/// A busy capture mutex keeps the pass's end for a later step. A pass whose end the storage then refuses, here because another caller ended it behind its proof, ends early with that refusal and does not read intact, though its cut was proven.
#[test]
fn a_busy_mutex_keeps_the_pass_s_end_and_a_refused_end_is_an_early_end() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let storage = tenure.volume().storage();
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let finishes = |pass: &Pass<'_>| pass.turn() == Turn::Finish;
    let (turns, _) = stepped(&mut sim, &mut tenure, (&pass, &now), finishes);
    assert_eq!(
        turns[turns.len() - 2].0,
        Turn::Prove,
        "premise: the proof was taken"
    );
    let busy = super::cell_form::membership(storage).unwrap();
    let left = Cell::new(3usize);
    let three = |_: &Pass<'_>| left.replace(left.get().saturating_sub(1)) == 0;
    let (turns, steps) = stepped(&mut sim, &mut tenure, (&pass, &now), three);
    assert_eq!(
        (turns, steps),
        (Vec::new(), 3),
        "the end waits for the mutex"
    );
    assert!(!pass.borrow().ended() && !pass.borrow().intact());
    drop(busy);
    drop(super::cell_form::membership(storage).unwrap().finish());
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    let pass = pass.into_inner();
    let cut = pass.ended_early().map(|cut| cut.what.as_str());
    assert_eq!((cut, pass.intact()), (Some("capture-finish Idle"), false));
    stop(&mut sim, tenure).unwrap();
}

/// The walk takes `UNIT_ENTRIES` slots a step: over a pool of one slot more than a turn, and over a pool of exactly two turns, it takes two steps that copy slots and a third that finds none.
#[test]
fn the_walk_takes_a_turn_of_unit_entries_slots_a_step() {
    let turn = UNIT_ENTRIES as usize;
    for slots in [turn + 1, 2 * turn] {
        let (mut plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
        plan.shape.keys = slots as u64 - 1;
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
        let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
        let pool = tenure.volume().storage().pool().records().len();
        assert_eq!(pool, slots, "premise: the pool's slots");
        let layout = plan.shape.admitted().unwrap();
        let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
        pass.borrow_mut()
            .start(now.get(), || Ok(now.get()))
            .unwrap();
        let walked = |pass: &Pass<'_>| pass.turn() != Turn::Walk;
        let (_, walks) = stepped(&mut sim, &mut tenure, (&pass, &now), walked);
        assert_eq!(walks, 3, "{slots} slots");
        stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
        assert!(pass.borrow().intact(), "{slots} slots");
        stop(&mut sim, tenure).unwrap();
    }
}

/// A layout that admits the members and not their extent rows refuses the stage's reservation: the pass ends early there with that refusal, takes no unit turn, does not read intact and is not in flight behind its end.
#[test]
fn a_refused_reservation_ends_the_pass_early_with_no_unit_staged() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let mut layout = plan.shape.admitted().unwrap();
    (layout.entries, layout.slot_units) = (8, 2);
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let (turns, _) = stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
    assert_eq!(
        taken,
        [Turn::Save, Turn::Encode, Turn::Finish, Turn::Ended],
        "no unit turn"
    );
    let pass = pass.into_inner();
    let cut = pass.ended_early().map(|cut| cut.what.as_str());
    assert!(
        cut.is_some_and(|cut| cut.starts_with("capture-reserve Placement")),
        "{cut:?}"
    );
    assert_eq!(
        (pass.intact(), pass.units(), pass.word(), pass.encode_us()),
        (false, 0, Word::Out, None)
    );
    stop(&mut sim, tenure).unwrap();
}

/// A busy capture mutex keeps the pass at its walk, at its side list and at its proof, and reads as not in flight; with the mutex free again the pass runs intact to its end. A pass the storage abandons at its side list ends early there.
#[test]
fn a_busy_mutex_keeps_the_pass_at_its_turn_and_an_abandonment_at_the_side_list_ends_it() {
    for at in [Turn::Walk, Turn::Save, Turn::Prove] {
        let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
        let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
        let storage = tenure.volume().storage();
        let layout = plan.shape.admitted().unwrap();
        let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
        pass.borrow_mut()
            .start(now.get(), || Ok(now.get()))
            .unwrap();
        let reached = |pass: &Pass<'_>| pass.turn() == at;
        stepped(&mut sim, &mut tenure, (&pass, &now), reached);
        let busy = super::cell_form::membership(storage).unwrap();
        let left = Cell::new(3usize);
        let three = |_: &Pass<'_>| left.replace(left.get().saturating_sub(1)) == 0;
        let (turns, steps) = stepped(&mut sim, &mut tenure, (&pass, &now), three);
        assert_eq!((turns, steps), (Vec::new(), 3), "{at:?} waits");
        assert_eq!(pass.borrow().word(), Word::Out, "{at:?}");
        drop(busy);
        stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
        let pass = pass.into_inner();
        assert!(pass.intact() && pass.ended_early().is_none(), "{at:?}");
        stop(&mut sim, tenure).unwrap();
    }

    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let storage = tenure.volume().storage();
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let saves = |pass: &Pass<'_>| pass.turn() == Turn::Save;
    stepped(&mut sim, &mut tenure, (&pass, &now), saves);
    super::cell_form::membership(storage).unwrap().abandon();
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    let pass = pass.into_inner();
    let cut = pass.ended_early().map(|cut| cut.what.as_str());
    assert_eq!(
        (cut, pass.intact()),
        (Some("capture-saved Abandoned"), false)
    );
    stop(&mut sim, tenure).unwrap();
}

/// A pass the storage abandoned ends early at its next call, and one ended early never reads intact.
#[test]
fn an_abandoned_pass_ends_early_at_its_next_call_with_its_cut() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let storage = tenure.volume().storage();
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    super::cell_form::membership(storage).unwrap().abandon();
    assert_eq!(pass.borrow().word(), Word::Out);
    let (turns, _) = stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
    assert_eq!(taken, [Turn::Finish, Turn::Ended]);
    let pass = pass.into_inner();
    let cut = pass.ended_early().map(|cut| cut.what.as_str());
    assert_eq!(
        (cut, pass.intact(), pass.units()),
        (Some("capture-walk Abandoned"), false, 0)
    );
    let next = Pass::new(tenure.volume(), layout, 1)
        .unwrap()
        .start(now.get(), || Ok(now.get()));
    assert_eq!(
        next.map_err(|cut| cut.what),
        Ok(()),
        "the ended pass left the storage idle"
    );
    stop(&mut sim, tenure).unwrap();
}

/// Two tenures of one shape, shard and session over simulated volumes of their own, each behind [`loaded`].
macro_rules! twinned {
    ($plan:ident, $now:ident, $sim:ident, $tenure:ident, $other_sim:ident, $other:ident) => {
        let ($plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
        let (dir, elsewhere) = (Dir::new(), Dir::new());
        let arena = $plan.shape.arena(TestPlatform::heap(4096));
        let other_arena = $plan.shape.arena(TestPlatform::heap(4096));
        let (mut $sim, mut $other_sim) = (
            Sim::shaped(&arena, &$plan.shape),
            Sim::shaped(&other_arena, &$plan.shape),
        );
        let (storages, other_storages) = (Storages::default(), Storages::default());
        let $now = Cell::new(FIRST_US);
        let of = (&$plan, &tape);
        let mut $tenure = loaded(&mut $sim, dir.path(), of, &storages, &$now);
        let mut $other = loaded(
            &mut $other_sim,
            elsewhere.path(),
            of,
            &other_storages,
            &$now,
        );
        let own = (
            $tenure.volume().tenure().shard(),
            $tenure.volume().session(),
        );
        let theirs = ($other.volume().tenure().shard(), $other.volume().session());
        assert!(own == theirs, "premise: one shard and session");
    };
}

/// A pass steps only over the volume it was made over. A second simulated volume of the same shape, shard and session takes none of its units: a step over that volume at a unit write that is due, or behind a unit write whose result is not taken, reads nothing for the open span, leaves the pass's turn where it stood and that volume's medium at every byte, and cuts the pass by that step's words. The cut pass ends at steps over its own volume, which wait out the write that is outstanding, stage no further command and take no proof: the pass comes to its end's turn and to its end and to no other turn, its own volume takes no unit where none was staged, and the pass does not read intact.
#[test]
fn a_step_over_another_volume_cuts_the_pass_and_its_own_volume_s_steps_end_it_with_no_unit() {
    for at in [Unit::Write(0), Unit::Written(0)] {
        twinned!(plan, now, sim, tenure, other_sim, other);
        let layout = plan.shape.admitted().unwrap();
        let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
        pass.borrow_mut()
            .start(now.get(), || Ok(now.get()))
            .unwrap();
        pass.borrow_mut().unpace();
        let reached = |pass: &Pass<'_>| pass.turn() == Turn::Unit(at);
        stepped(&mut sim, &mut tenure, (&pass, &now), reached);

        let medium = other_sim.media.borrow().clone();
        let opened_us = now.get();
        pass.borrow_mut().open(opened_us);
        stepped(&mut other_sim, &mut other, (&pass, &now), steps(3));
        let cut = pass.borrow().ended_early().map(|cut| cut.what.clone());
        let stepped_elsewhere = Some("capture-step: a volume other than the pass's");
        assert_eq!(cut.as_deref(), stepped_elsewhere, "{at:?}");
        assert_eq!(pass.borrow().turn(), Turn::Unit(at));
        assert!(
            *other_sim.media.borrow() == medium,
            "{at:?}: the other volume's medium keeps every byte"
        );
        let one = Flight {
            in_flight_us: 1,
            released_us: 0,
        };
        assert_eq!(
            pass.borrow_mut().close(opened_us + 1),
            one,
            "{at:?}: no step over the other volume read, so the span's last read stands at its open"
        );

        let own_medium = sim.media.borrow().clone();
        let (turns, _) = stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
        let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
        assert_eq!(
            taken,
            [Turn::Finish, Turn::Ended],
            "{at:?}: no write, read-back or proof behind the cut"
        );
        assert!(
            at != Unit::Write(0) || *sim.media.borrow() == own_medium,
            "the pass's own volume took no unit"
        );
        let pass = pass.into_inner();
        let cut = pass.ended_early().map(|cut| cut.what.as_str());
        assert_eq!((cut, pass.intact()), (stepped_elsewhere, false), "{at:?}");
        stop(&mut other_sim, other).unwrap();
        stop(&mut sim, tenure).unwrap();
    }
}

/// A step over another volume than the pass's leaves an ended pass as it ended: a pass that ran intact to its end reads intact behind such steps, with no early end, and a span open across them counts nothing. An idle pass that such a step cut starts no pass and stays idle over its own volume.
#[test]
fn a_step_over_another_volume_leaves_an_ended_pass_intact_and_an_idle_one_unstartable() {
    twinned!(plan, now, sim, tenure, other_sim, other);
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    assert!(pass.borrow().intact(), "premise: the pass ended intact");
    let medium = other_sim.media.borrow().clone();
    pass.borrow_mut().open(now.get());
    stepped(&mut other_sim, &mut other, (&pass, &now), steps(3));
    assert_eq!(pass.borrow_mut().close(now.get()), Flight::default());
    assert!(*other_sim.media.borrow() == medium);
    let pass = pass.into_inner();
    assert!(
        pass.intact() && pass.ended() && pass.ended_early().is_none(),
        "{:?}",
        pass.ended_early()
    );
    drop(pass);

    let idle = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    stepped(&mut other_sim, &mut other, (&idle, &now), steps(1));
    let refused = idle
        .borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap_err();
    assert_eq!(refused.what, "capture-start: the pass was cut");
    let (turns, _) = stepped(&mut sim, &mut tenure, (&idle, &now), steps(2));
    assert_eq!((turns, idle.borrow().turn()), (Vec::new(), Turn::Idle));
    assert_eq!(idle.borrow().word(), Word::Out, "no pass of the storage's");
    drop(idle);
    stop(&mut other_sim, other).unwrap();
    stop(&mut sim, tenure).unwrap();
}

/// A span that stands open ahead of the pass's start counts nothing up to the start's reading, with or without a step of the idle pass between the two: opened at one reading, started 99 microseconds behind it and closed 1 microsecond behind that, the span holds 1 microsecond in flight.
#[test]
fn a_span_open_ahead_of_the_start_counts_no_time_before_the_start_s_reading() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let layout = plan.shape.admitted().unwrap();
    let flown = Flight {
        in_flight_us: 1,
        released_us: 0,
    };

    let mut pass = Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap();
    let begin_us = now.get();
    pass.open(begin_us);
    pass.start(begin_us + 99, || Ok(begin_us + 99)).unwrap();
    assert_eq!(
        pass.close(begin_us + 100),
        flown,
        "no step ahead of the start"
    );
    pass.unpace();
    let pass = RefCell::new(pass);
    now.set(begin_us + 100);
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());

    let pass = RefCell::new(Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap());
    let begin_us = now.get();
    pass.borrow_mut().open(begin_us);
    stepped(&mut sim, &mut tenure, (&pass, &now), steps(2));
    let start_us = now.get() + 99;
    pass.borrow_mut().start(start_us, || Ok(start_us)).unwrap();
    let closed = pass.borrow_mut().close(start_us + 1);
    assert_eq!(closed, flown, "idle steps ahead of the start");
    pass.borrow_mut().unpace();
    now.set(start_us + 1);
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    stop(&mut sim, tenure).unwrap();
}

/// A span opened behind the pass's start counts from the later of its own reading and the start's. Opened with a reading 99 microseconds ahead of the start's and closed 1 microsecond behind the start, it holds 1 microsecond in flight: the pass was idle ahead of its start. Opened 50 microseconds behind the start and closed 100 behind it, it holds the 50 from its own reading.
#[test]
fn a_span_opened_behind_the_start_counts_from_the_later_of_its_reading_and_the_start_s() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let layout = plan.shape.admitted().unwrap();
    let flown = |in_flight_us: u64| Flight {
        in_flight_us,
        released_us: 0,
    };
    let mut pass = Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap();
    let start_us = now.get() + 99;
    pass.start(start_us, || Ok(start_us)).unwrap();
    pass.open(start_us - 99);
    assert_eq!(
        pass.close(start_us + 1),
        flown(1),
        "opened with a reading ahead of the start's"
    );
    pass.open(start_us + 50);
    assert_eq!(
        pass.close(start_us + 100),
        flown(50),
        "opened behind the start's reading"
    );
    pass.unpace();
    let pass = RefCell::new(pass);
    now.set(start_us + 100);
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    stop(&mut sim, tenure).unwrap();
}

/// A closed volume admits no unit command again, so the pass ends early at a unit with no command outstanding. Closed while the pass waits for the pace of its first unit write, the volume ends the pass at that write, ahead of the pace; closed between a unit's write and its read-back, it ends the pass at that read-back. Each pass ends at its second step behind the close, with no proof, reads not intact and is not in flight behind its end, and a span open across those steps counts the pass in flight up to the step that ended it.
#[test]
fn a_closed_volume_ends_the_pass_early_at_a_unit_s_write_and_at_its_read_back() {
    for at in [Unit::Write(0), Unit::Read(0)] {
        let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
        let arena = plan.shape.arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &plan.shape);
        let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
        let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
        let layout = plan.shape.admitted().unwrap();
        let paced = at == Unit::Write(0);
        let outlast_us = if paced { u64::MAX / 2 } else { 1 };
        let pass = RefCell::new(Pass::new(tenure.volume(), layout, outlast_us).unwrap());
        pass.borrow_mut()
            .start(now.get(), || Ok(now.get()))
            .unwrap();
        let closes = Cell::new(!paced);
        let close = |volume: &mut RigVolume<'_, '_, Disk<'_>>| {
            if closes.get() && pass.borrow().turn() == Turn::Unit(at) {
                let _ = volume.close();
            }
        };
        let mut closing = meddled(&mut sim, close, |_| ());
        let reached = |pass: &Pass<'_>| pass.turn() == Turn::Unit(at);
        stepped(&mut closing, &mut tenure, (&pass, &now), reached);
        if paced {
            let (turns, waited) = stepped(&mut closing, &mut tenure, (&pass, &now), steps(3));
            assert_eq!(
                (turns, waited),
                (Vec::new(), 3),
                "the write waits for its pace"
            );
            closes.set(true);
            stepped(&mut closing, &mut tenure, (&pass, &now), steps(1));
        }
        assert_eq!(pass.borrow().turn(), Turn::Unit(at), "{at:?}");
        pass.borrow_mut().open(now.get());
        let left = Cell::new(8usize);
        let ended =
            |pass: &Pass<'_>| pass.ended() || left.replace(left.get().saturating_sub(1)) == 0;
        let (turns, _) = stepped(&mut closing, &mut tenure, (&pass, &now), ended);
        let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
        assert_eq!(taken, [Turn::Finish, Turn::Ended], "{at:?}");
        let flown = Flight {
            in_flight_us: 2 * STEP_US,
            released_us: 0,
        };
        assert_eq!(pass.borrow_mut().close(now.get() + 1_000), flown, "{at:?}");
        let pass = pass.into_inner();
        let cut = pass.ended_early().map(|cut| cut.what.as_str());
        let shut = Some("capture-unit 0: the volume admits no unit command");
        assert_eq!((cut, pass.intact(), pass.word()), (shut, false, Word::Out));
        stop(&mut sim, tenure).unwrap();
    }
}

/// A unit command that the volume refuses for a time is waited out. While the serving clock gives the volume no sample at the pass's steps, the volume admits no checkpoint unit there, and the pass stays at its first unit's write and, behind that write, at its read-back; with the sample back the pass stages each command at its next step, and it runs intact to its end.
#[test]
fn a_unit_command_the_volume_refuses_for_a_time_is_waited_out() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let dark = Rc::new(Cell::new(false));
    let (refuses, set) = (Cell::new(false), Cell::new(false));
    let lit = |volume: &mut RigVolume<'_, '_, Disk<'_>>| {
        if !set.replace(true) {
            volume.set_serving_clock(Box::new(Dimmed(Rc::clone(&dark))));
        }
        dark.set(false);
    };
    let dimmed = |_: &mut RigVolume<'_, '_, Disk<'_>>| dark.set(refuses.get());
    let mut dimming = meddled(&mut sim, lit, dimmed);
    for at in [Unit::Write(0), Unit::Read(0)] {
        let reached = |pass: &Pass<'_>| pass.turn() == Turn::Unit(at);
        stepped(&mut dimming, &mut tenure, (&pass, &now), reached);
        dark.set(true);
        refuses.set(true);
        let (turns, waited) = stepped(&mut dimming, &mut tenure, (&pass, &now), steps(3));
        assert_eq!((turns, waited), (Vec::new(), 3), "{at:?} waits");
        dark.set(false);
        refuses.set(false);
        let (turns, _) = stepped(&mut dimming, &mut tenure, (&pass, &now), steps(1));
        let staged = match at {
            Unit::Write(unit) => Unit::Written(unit),
            _ => Unit::Reading(0),
        };
        let taken: Vec<Turn> = turns.iter().map(|(turn, _)| *turn).collect();
        assert_eq!(taken, [Turn::Unit(staged)], "{at:?}");
    }
    stepped(&mut dimming, &mut tenure, (&pass, &now), |pass| {
        pass.ended()
    });
    let pass = pass.into_inner();
    assert!(pass.intact() && pass.ended_early().is_none());
    drop(pass);
    stop(&mut sim, tenure).unwrap();
}

/// The pass reads the clock once at its start, directly behind the storage's start, and a span counts from the later of that reading and the one the start was handed. Started at one reading with the clock's reading 40 microseconds behind it, a span that stood open ahead of the start and closes 100 behind it holds 60 microseconds in flight; a span opened behind the start with a reading ahead of the kept one counts from the kept one, and a span opened behind the kept one counts from its own. A second start is refused and reads no clock, and a clock's reading that lies ahead of the handed one moves nothing back. The kept reading decides a span's share: of a span of 1000 microseconds, a reading 50 behind its opening leaves 950 in flight, which holds, and a reading 51 behind it leaves 949, which does not. A clock that gives no reading there cuts the start with the pass started, and no span of that pass counts a microsecond.
#[test]
fn the_start_reads_the_clock_once_behind_the_storage_s_start_and_a_span_counts_from_it() {
    let (plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let layout = plan.shape.admitted().unwrap();
    let flown = |in_flight_us: u64| Flight {
        in_flight_us,
        released_us: 0,
    };
    let reads = Cell::new(0_u32);
    let read = |at_us: u64| {
        reads.set(reads.get() + 1);
        Ok(at_us)
    };

    let mut pass = Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap();
    let start_us = now.get() + 10;
    pass.open(start_us - 10);
    pass.start(start_us, || read(start_us + 40)).unwrap();
    assert_eq!(reads.get(), 1, "one reading at the start");
    let again = pass.start(start_us + 50, || read(start_us + 90));
    assert!(again.is_err() && reads.get() == 1, "{again:?}");
    assert_eq!(pass.close(start_us + 100), flown(60), "from the reading");
    pass.open(start_us + 20);
    assert_eq!(pass.close(start_us + 200), flown(160), "opened ahead of it");
    pass.open(start_us + 300);
    assert_eq!(pass.close(start_us + 350), flown(50), "opened behind it");
    pass.unpace();
    let pass = RefCell::new(pass);
    now.set(start_us + 350);
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());

    let mut pass = Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap();
    let start_us = now.get() + 10;
    pass.open(start_us - 10);
    pass.start(start_us, || read(start_us - 5)).unwrap();
    let closed = pass.close(start_us + 10);
    assert_eq!(closed, flown(10), "a reading ahead of the handed one");
    pass.unpace();
    let pass = RefCell::new(pass);
    now.set(start_us + 10);
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());

    for (behind_us, held) in [(50, true), (51, false)] {
        let mut pass = Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap();
        let begin_us = now.get() + 10;
        pass.open(begin_us);
        pass.start(begin_us, || read(begin_us + behind_us)).unwrap();
        let span = Spanned {
            phase: "steady",
            length_us: 1000,
            flight: pass.close(begin_us + 1000),
            rows: Counted::default(),
            cpu_us: None,
        };
        assert_eq!(span.flight, flown(1000 - behind_us));
        assert_eq!(
            span.held(),
            held,
            "a reading {behind_us} behind the opening"
        );
        pass.unpace();
        let pass = RefCell::new(pass);
        now.set(begin_us + 1000);
        stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    }
    assert_eq!(
        reads.get(),
        4,
        "one reading for each start the storage took"
    );

    let mut pass = Pass::new(tenure.volume(), layout, u64::MAX / 2).unwrap();
    let start_us = now.get() + 10;
    pass.open(start_us - 10);
    let unread = pass.start(start_us, || Err(Cut::new("no reading")));
    assert_eq!(unread, Err(Cut::new("no reading")));
    assert_eq!(pass.turn(), Turn::Walk, "the pass stands started");
    let across = pass.close(start_us + 100);
    assert_eq!(across, Flight::default(), "open across the start");
    pass.open(start_us + 100);
    let behind = pass.close(start_us + 200);
    assert_eq!(behind, Flight::default(), "opened behind the start");
    pass.unpace();
    let pass = RefCell::new(pass);
    now.set(start_us + 200);
    stepped(&mut sim, &mut tenure, (&pass, &now), |pass| pass.ended());
    stop(&mut sim, tenure).unwrap();
}

/// The pass's type is this module's own, by its file's text: the file is open to the sibling modules of the hardware tests, which take the shared items from it, and the type is declared for this module alone, so no sibling makes a pass over a tenure that this module's capture tenure did not open cold. The shared items stay open to the crate.
#[test]
fn the_pass_s_type_is_the_module_s_own_and_the_shared_items_are_open_to_the_crate() {
    let source = include_str!("pass.rs");
    assert_eq!(source.matches("\npub(super) struct Pass<'s> {").count(), 1);
    assert_eq!(source.matches("struct Pass<").count(), 1, "one declaration");
    let shared = [
        "pub(crate) const GAP_S: u64",
        "pub(crate) enum Word {",
        "pub(crate) enum Turn {",
        "pub(crate) enum Unit {",
        "pub(crate) struct Flight {",
        "pub(crate) fn pace_us(",
    ];
    for item in shared {
        let at_start = format!("\n{item}");
        assert_eq!(source.matches(&at_start).count(), 1, "{item}");
    }
    let module = include_str!("mod.rs");
    assert_eq!(module.matches("\npub(super) mod pass;\n").count(), 1);
}

struct Freeing<'p, 'a, 's> {
    sim: &'p mut Sim<'a>,
    pass: &'p RefCell<Pass<'s>>,
    now: &'p Cell<u64>,
    freed: Vec<(Turn, usize)>,
}

impl<'a> Rig<'a> for Freeing<'_, 'a, '_> {
    type Disk = Disk<'a>;

    const PATIENCE: Patience = <Sim<'a> as Rig<'a>>::PATIENCE;

    fn attach<'v>(
        &mut self,
        storage: &'v Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'v, 'a, Self::Disk> {
        self.sim.attach(storage, authority)
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        let mut pass = self.pass.borrow_mut();
        let turn = pass.turn();
        let before = crate::instrument::deallocated_bytes();
        pass.step(volume, self.now.get());
        let freed = crate::instrument::deallocated_bytes().wrapping_sub(before);
        drop(pass);
        self.freed.push((turn, freed));
        self.sim.step(volume, out);
    }

    fn read_failure(&self) -> Option<String> {
        self.sim.read_failure()
    }

    fn fault(&mut self, volume: RigVolume<'_, 'a, Self::Disk>, captured: Checkpointed) {
        self.sim.fault(volume, captured);
    }

    fn close(&mut self, volume: RigVolume<'_, 'a, Self::Disk>) {
        self.sim.close(volume);
    }
}

#[test]
fn the_step_that_ends_the_stage_frees_less_than_one_unit() {
    let (mut plan, dir, tape) = (plan(), Dir::new(), Tape::parse(TAPE).unwrap());
    plan.shape.keys = 8 + 40;
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let (storages, now) = (Storages::default(), Cell::new(FIRST_US));
    let mut tenure = loaded(&mut sim, dir.path(), (&plan, &tape), &storages, &now);
    let layout = plan.shape.admitted().unwrap();
    let pass = RefCell::new(Pass::new(tenure.volume(), layout, 1).unwrap());
    pass.borrow_mut()
        .start(now.get(), || Ok(now.get()))
        .unwrap();
    let mut rig = Freeing {
        sim: &mut sim,
        pass: &pass,
        now: &now,
        freed: Vec::new(),
    };
    let mut ops = Local::new(&mut rig, &mut tenure, 6, &plan.shape.classes).unwrap();
    let mut ended = Vec::new();
    for _ in 0..1 << 16 {
        if pass.borrow().ended() {
            break;
        }
        now.set(now.get() + STEP_US);
        ops.step(&mut ended);
    }
    drop(ops);
    let freed = rig.freed;
    assert!(pass.borrow().intact(), "premise: the pass ran to its end");
    let units = pass.borrow().units();
    assert!(
        units >= 2,
        "premise: a stage of a header unit and a row unit: {units}"
    );
    let ending: Vec<usize> = (freed.iter())
        .filter(|(turn, _)| *turn == Turn::Finish)
        .map(|(_, freed)| *freed)
        .collect();
    assert!(!ending.is_empty(), "premise: a step ended the stage");
    let most = ending.iter().copied().max().unwrap_or(0);
    assert!(
        most < crate::storage::IO_UNIT,
        "the step that ended a stage of {units} units freed {most} bytes"
    );
    drop(pass);
    stop(&mut sim, tenure).unwrap();
}
