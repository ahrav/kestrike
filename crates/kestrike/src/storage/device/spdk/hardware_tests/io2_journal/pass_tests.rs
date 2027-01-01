//! The paced capture pass over a journal tenure of the simulated rig, while fills and gets run over the tenure.
//!
//! The cases' clock gains ahead of each step of [`ticked`], one step of [`STEP_US`], and where a case sets it by hand ahead of a request. The operations' own helpers (`sent`, `until`) step at a standing reading, so under them a paced unit write that is not yet due does not come due, and the pass waits at it. The tenure's own clock is another: each step of the paced rig moves it by one nanosecond, under every helper alike, whatever the cases' clock reads.

use std::cell::{Cell, RefCell};

use super::super::cell::ops::{Ops, Outcome};
use super::super::cell::owner::{Cut, Shape};
use super::super::cell::sim::Sim;
use super::super::io2::pass::{Flight, Turn, Unit, Word, pace_us};
use super::layout::{AGED_NS, FIRST_NS, Planned, blocks};
use super::ops::Journaled;
use super::ops_tests::{SEED, fill, get, over, sent};
use super::pass::{Paced, Pass};
use super::tenure::{AGED, Logged, SPENT, tenured};
use super::tenure_tests::{Dir, shape};
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{
    DeviceStatus, ReadEvent, RefusalReason, ServingAuthority, Storage, SubmitRefusal,
};

const FIRST_US: u64 = 5_000_000;
const STEP_US: u64 = 250;

/// The plan of the cases' shape with room for `keys` keys: journal blocks for a record of each key, and one block more for the pass, whose start seals the log's open block short.
fn planned(keys: u64) -> Planned {
    let shape = Shape { keys, ..shape() };
    Planned::new(&shape, blocks(&shape, keys).unwrap() + 1).unwrap()
}

/// Steps `ops`, the clock `now` gaining [`STEP_US`] ahead of each step, until `reached` reads true, 65,536 steps at the most, and returns the steps taken.
fn ticked(ops: &mut impl Ops, now: &Cell<u64>, mut reached: impl FnMut() -> bool) -> usize {
    let mut steps = 0;
    while !reached() {
        assert!(steps < 1 << 16, "not reached in {steps} steps");
        now.set(now.get() + STEP_US);
        ops.step(&mut Vec::new());
        steps += 1;
    }
    steps
}

/// A stop for [`ticked`] that reads false `count` times and true from then on, so `count` steps are taken.
fn asked(count: usize) -> impl FnMut() -> bool {
    let mut left = count;
    move || {
        let done = left == 0;
        left = left.saturating_sub(1);
        done
    }
}

/// Steps `ops`, with no operation in flight, the clock `now` gaining [`STEP_US`] ahead of each step, until each block the log sealed reads written, 65,536 steps at the most, and returns that reading. It panics where the log is not open.
fn written<'a, R: Rig<'a>>(ops: &mut Journaled<'_, '_, 'a, R>, now: &Cell<u64>) -> Logged {
    let mut steps = 0;
    loop {
        let log = ops.logged().expect("the log is open");
        if log.written == log.sealed {
            return log;
        }
        assert!(steps < 1 << 16, "{log:?} behind {steps} steps");
        now.set(now.get() + STEP_US);
        ops.step(&mut Vec::new());
        steps += 1;
    }
}

/// Sends `count` fills, each of the even key behind `next` and each one step of the clock `now` behind the one before it, and holds each to its acknowledgment.
fn fills(ops: &mut impl Ops, now: &Cell<u64>, next: &mut u64, count: u64) {
    for _ in 0..count {
        now.set(now.get() + STEP_US);
        let acked = sent(ops, &[fill(2 * *next, 1)]);
        assert_eq!(acked, [Outcome::Acked], "fill {next}");
        *next += 1;
    }
}

/// Appends the turn `pass` stands at to `turns` where it is another than the last, and returns it.
fn seen(pass: &RefCell<Pass<'_, '_>>, turns: &mut Vec<Turn>) -> Turn {
    let turn = pass.borrow().turn();
    if turns.last() != Some(&turn) {
        turns.push(turn);
    }
    turn
}

/// A simulated rig that keeps, at each of its steps, the turn the pass stands at.
struct Watched<'r, 'a, 's, 'p> {
    sim: &'r mut Sim<'a>,
    pass: &'r RefCell<Pass<'s, 'p>>,
    seen: Vec<Turn>,
}

impl<'a> Rig<'a> for Watched<'_, 'a, '_, '_> {
    type Disk = <Sim<'a> as Rig<'a>>::Disk;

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

/// A step of the paced rig makes the pass's transition ahead of the rig's own step: at each of its steps the rig under it finds the pass at the turn that step's transition brought it to. The walk over a pool of fewer slots than one turn visits takes one turn and a second that finds no slot.
#[test]
fn the_paced_rig_steps_the_pass_ahead_of_the_device_s_poll() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let pass = RefCell::new(Pass::new(volume, set, 1).unwrap());
        pass.borrow_mut().start(now.get()).unwrap();
        let mut watched = Watched {
            sim: rig,
            pass: &pass,
            seen: Vec::new(),
        };
        let mut paced = Paced {
            rig: &mut watched,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        ticked(&mut ops, &now, || pass.borrow().turn() == Turn::Save);
        drop(ops);
        assert_eq!(
            watched.seen,
            [Turn::Walk, Turn::Save],
            "one turn of the walk"
        );
    });
}

/// Blocks that seal while a unit command of the pass is out, a unit's write or its read-back, are written once that command has ended, and no fill is refused. The command is held at the device, where it holds the one maintenance buffer of the cases' arena: fills seal two blocks, each is acknowledged, the volume's writer takes none of the blocks, and the pass stays in flight. Behind the command's release the writer writes both blocks: with the block the pass's start sealed, three sealed and three written. The fills go on to the plan's count, the pass runs to its end intact, and every block the log sealed is written.
///
/// Over this tree's storage the writer's stage of the first of the two blocks finds no buffer under the command and sets its retry a nanosecond ahead of its sample. The paced rig moves the tenure's clock by that nanosecond at each step, so the writer tries the stage again behind the release: on a clock that stood still both blocks would stay unwritten, three sealed and one written.
#[test]
fn blocks_that_seal_while_a_unit_command_is_out_are_written_behind_it() {
    const KEYS: u64 = 160;
    for out in [Unit::Written(0), Unit::Reading(0)] {
        let plan = planned(KEYS);
        over(&plan, |rig, tenure| {
            let control = rig.control().expect("the tenure's driver").clone();
            let now = Cell::new(FIRST_US);
            let (volume, set) = tenure.pass_parts().expect("the log is open");
            let pass = RefCell::new(Pass::new(volume, set, 1).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let classes = &plan.shape.classes;
            let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
            let mut keys = (0..KEYS).map(|at| fill(2 * at, 1));
            let load: Vec<_> = keys.by_ref().take(2).collect();
            assert_eq!(sent(&mut ops, &load), [Outcome::Acked; 2]);
            pass.borrow_mut().start(now.get()).unwrap();
            let mut command = None;
            ticked(&mut ops, &now, || {
                let standing = pass.borrow().turn() == Turn::Unit(out);
                command = control.ready(Stage::Execute).first().copied();
                standing && command.is_some()
            });
            let command = command.expect("the unit's command reaches the device");
            control.hold(command);
            assert!(
                pass.borrow().units() >= 2,
                "premise: a unit behind this one"
            );

            let sealed = ops.logged().expect("the log is open").sealed;
            while ops.logged().expect("the log is open").sealed < sealed + 2 {
                let key = keys
                    .next()
                    .expect("premise: two blocks seal inside the count");
                assert_eq!(sent(&mut ops, &[key]), [Outcome::Acked], "{out:?} {key:?}");
            }
            let held = ops.logged().unwrap();
            let unwritten = held.sealed - held.written;
            assert_eq!(
                unwritten, 2,
                "{out:?}: no block is staged under the command"
            );
            let standing = (pass.borrow().turn(), pass.borrow().word());
            assert_eq!(standing, (Turn::Unit(out), Word::InFlight), "{out:?}");

            control.release(command);
            let behind = written(&mut ops, &now);
            assert_eq!(
                (held.sealed, behind.sealed, behind.written),
                (3, 3, 3),
                "{out:?}: the start's block and the two under the command"
            );
            for key in keys {
                assert_eq!(sent(&mut ops, &[key]), [Outcome::Acked], "{out:?} {key:?}");
            }
            ticked(&mut ops, &now, || pass.borrow().ended());
            let log = written(&mut ops, &now);
            assert_eq!((log.records, log.written), (KEYS, log.sealed), "{out:?}");
            assert!(
                log.sealed > held.sealed && pass.borrow().intact(),
                "{out:?}"
            );
        });
    }
}

/// Fills that go on under a paced pass past the log's bound of unwritten blocks, behind blocks that sealed under unit commands, are each acknowledged, and the pass ends whole. The first unit's write and then its read-back are each held at the device until fills have sealed a block under it and the volume's writer has looked at that block through three steps more, and released; while the pass then waits at the pace of its second unit's write, fills seal more blocks than the bound; and each later unit command is held through a sealed block as the first were. Every fill is acknowledged, the pass runs to its end intact, and every block the log sealed is written.
///
/// Over this tree's storage, on a clock that stood still, the block that sealed under the first unit command would stay unwritten with each block behind it, and the log would refuse a fill at its bound of unwritten blocks, inside the case's fills: the refusal that ends a capture span of that many blocks.
#[test]
fn fills_past_the_bound_of_unwritten_blocks_are_acknowledged_under_a_paced_pass() {
    const KEYS: u64 = 3_200;
    let plan = planned(KEYS);
    let bound = plan.bounds.limits.queue_blocks as u64;
    over(&plan, |rig, tenure| {
        let control = rig.control().expect("the tenure's driver").clone();
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let pass = RefCell::new(Pass::new(volume, set, 20_000_000).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        let mut filled = 0;
        fills(&mut ops, &now, &mut filled, 2);
        pass.borrow_mut().start(now.get()).unwrap();
        let waiting = Turn::Unit(Unit::Write(0));
        ticked(&mut ops, &now, || pass.borrow().turn() == waiting);
        let units = pass.borrow().units();
        assert!(units >= 2, "premise: a unit behind the first: {units}");
        for unit in 0..units {
            now.set(now.get() + pass.borrow().pace_us());
            for out in [Unit::Written(unit), Unit::Reading(unit)] {
                let mut command = None;
                ticked(&mut ops, &now, || {
                    let standing = pass.borrow().turn() == Turn::Unit(out);
                    command = control.ready(Stage::Execute).first().copied();
                    standing && command.is_some()
                });
                let command = command.expect("the unit's command reaches the device");
                control.hold(command);
                let sealed = ops.logged().expect("the log is open").sealed;
                while ops.logged().expect("the log is open").sealed == sealed {
                    assert!(filled < KEYS, "premise: a block seals inside the count");
                    fills(&mut ops, &now, &mut filled, 1);
                }
                ticked(&mut ops, &now, asked(3));
                let under = ops.logged().expect("the log is open");
                assert!(under.written < under.sealed, "{out:?}: {under:?}");
                let standing = (pass.borrow().turn(), pass.borrow().word());
                assert_eq!(standing, (Turn::Unit(out), Word::InFlight), "{out:?}");
                control.release(command);
            }
            if unit == 0 {
                let from = ops.logged().expect("the log is open").sealed;
                while ops.logged().expect("the log is open").sealed <= from + bound {
                    assert!(filled < KEYS, "premise: the blocks seal inside the count");
                    fills(&mut ops, &now, &mut filled, 1);
                }
                let waits = pass.borrow().turn();
                assert_eq!(waits, Turn::Unit(Unit::Write(1)), "the pace holds");
            }
        }
        ticked(&mut ops, &now, || pass.borrow().ended());
        let log = written(&mut ops, &now);
        assert_eq!((log.records, log.written), (filled, log.sealed));
        assert!(log.sealed > bound + 2, "{log:?} past the bound of {bound}");
        assert!(pass.borrow().intact(), "{:?}", pass.borrow().ended_early());
    });
}

/// An open block that is not full stays open over the polls of a span: the tenure's clock gains one nanosecond at each step of the paced rig, whatever its owner's clock reads, and the log's flush interval lies above every reading it gives. A fill leaves its record in the open block; the cases' clock then jumps a minute, far past the flush interval, and over 4,096 steps the tenure's clock gains a nanosecond a step at the most and the block stays open with its one record. The pass's start then seals it. A clock that moved by its owner's time, or a flush interval of one nanosecond, would seal the block by its age inside those steps.
#[test]
fn an_open_block_that_is_not_full_stays_open_over_the_polls_of_a_span() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, u64::MAX / 2).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
        let open = Logged {
            records: 1,
            sealed: 0,
            written: 0,
        };
        assert_eq!(ops.logged(), Some(open));
        let before = storage.platform.last_sample().expect("a reading");
        now.set(now.get() + 60_000_000);
        let steps = ticked(&mut ops, &now, asked(4096)) as u64;
        let read = storage.platform.last_sample().expect("a reading");
        assert!(before < read && read <= before + steps, "{before} {read}");
        assert_eq!(ops.logged(), Some(open), "behind {steps} polls");
        pass.borrow_mut().start(now.get()).unwrap();
        let sealed = ops.logged().map(|log| (log.records, log.sealed));
        assert_eq!(sealed, Some((1, 1)), "at the pass's start");
        pass.borrow_mut().unpace();
        ticked(&mut ops, &now, || pass.borrow().ended());
        assert!(pass.borrow().intact());
    });
}

/// The tenure's clock stops one reading short of the reading at which a block that opened at the storage's first reading would reach the flush interval, and the paced rig reports the stop as a read failure of its own. A fill over the rig itself, whose steps move no clock, leaves its record in a block that opened at the first reading. The clock is then set three readings short of that age, ahead of the pass's making, which takes its count of polls from the reading that stands: the next step of the paced rig moves the clock by one and reports nothing, the step behind it moves it to the last reading the clock gives, and from there on every step leaves the clock where it stands and the rig reports the failure. The block is still open with its one record, one nanosecond short of its age. A stop one reading later would let the block reach its age and seal.
#[test]
fn the_tenure_s_clock_stops_one_reading_short_of_the_age_of_its_first_block() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let classes = &plan.shape.classes;
        let mut plain = Journaled::over(rig, volume, SEED, classes).unwrap();
        assert_eq!(sent(&mut plain, &[fill(0, 1)]), [Outcome::Acked]);
        drop(plain);
        let first = storage.platform.last_sample();
        assert_eq!(first, Some(FIRST_NS), "premise: the clock stood still");
        let open = Logged {
            records: 1,
            sealed: 0,
            written: 0,
        };
        storage.platform.ticks(&[Some(AGED_NS - 3)]);
        assert_eq!(storage.clock_ticks(), Some(AGED_NS - 3));
        let pass = RefCell::new(Pass::new(volume, set, u64::MAX / 2).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
        ticked(&mut ops, &now, asked(1));
        let moved = (storage.platform.last_sample(), ops.failed());
        assert_eq!(moved, (Some(AGED_NS - 2), None));
        for step in 0..8 {
            ticked(&mut ops, &now, asked(1));
            let stood = (storage.platform.last_sample(), ops.failed());
            assert_eq!(stood, (Some(AGED_NS - 1), Some(AGED.to_owned())), "{step}");
        }
        assert_eq!(ops.logged(), Some(open), "a nanosecond short of its age");
    });
}

/// The clock's reading is the count of the paced rig's steps, whoever reads it: over a tenure whose log holds no record, where no step of the volume's writer takes a reading, 64 steps of the paced rig count 64 polls, and the clock then reads 64 nanoseconds above the reading it stood at. A clock that each step set one above its last sample would read one nanosecond above it, since no sample was taken between the steps.
#[test]
fn the_clock_s_count_rises_at_each_poll_of_a_tenure_whose_log_is_empty() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, u64::MAX / 2).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        let empty = ops.logged().map(|log| log.records);
        assert_eq!(empty, Some(0), "premise: a log with no record");
        let before = storage.clock_ticks().expect("a reading");
        assert_eq!((before, pass.borrow().polls()), (FIRST_NS, 0));
        let steps = ticked(&mut ops, &now, asked(64)) as u64;
        assert_eq!((steps, pass.borrow().polls()), (64, 64));
        assert_eq!(storage.clock_ticks(), Some(before + 64));
        assert_eq!(ops.failed(), None);
    });
}

/// The step that sets the clock's last reading latches the stop, ahead of any reader of that reading. Over a tenure whose log holds no record the clock is set two readings short of the age of a block that opened at the first reading, ahead of the pass's making. One step of the paced rig sets the last reading the clock gives: no reader has taken it, so the clock's last sample is the one of before, and the rig reports the failure at that step all the same. The first reader then takes the last reading, as a settle's publication would. A stop that is read from the clock's last sample reports nothing at that step, and a span whose last settle is the first reader of that reading returns with no failure seen.
#[test]
fn the_step_that_sets_the_clock_s_last_reading_fails_ahead_of_its_first_reader() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        storage.platform.ticks(&[Some(AGED_NS - 2)]);
        assert_eq!(storage.clock_ticks(), Some(AGED_NS - 2));
        let pass = RefCell::new(Pass::new(volume, set, u64::MAX / 2).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        assert_eq!(ops.failed(), None, "premise: no failure ahead of the step");
        ticked(&mut ops, &now, asked(1));
        let unread = (storage.platform.last_sample(), ops.failed());
        assert_eq!(unread, (Some(AGED_NS - 2), Some(AGED.to_owned())));
        assert_eq!(storage.clock_ticks(), Some(AGED_NS - 1), "the first reader");
    });
}

/// The pass stages its units through the tenure's one set, in which the first Publish named its checkpoint's slot, so it reserves another slot than the one the store's record names; a set built with no checkpoint named would reserve that slot. A pass that has started is not started again, in flight or behind its end. The pass ends unpublished behind a unit write: its slot is quarantined in the tenure's set, the named slot stays the record's, and the record is as the opening left it.
#[test]
fn the_pass_stages_through_the_tenure_s_set_and_reserves_no_slot_its_record_names() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let record = *tenure.record().expect("the opening seeded the store");
        let named = record.checkpoint.expect("the record names a checkpoint");
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let ids = (volume.tenure().shard(), volume.session());
        let unnamed = PossiblyNamed::new(ids, plan.layout, None);
        assert_eq!(unnamed.free_slot(), Some(named.slot));
        assert_eq!(
            (set.slots(), set.quarantined()),
            (vec![named.slot], &[][..])
        );
        assert!(set.free_slot().is_some_and(|free| free != named.slot));

        let pass = RefCell::new(Pass::new(volume, set, 1).unwrap());
        pass.borrow_mut().start(now.get()).unwrap();
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
        let started = |pass: &RefCell<Pass<'_, '_>>| {
            let again = pass.borrow_mut().start(now.get()).unwrap_err();
            assert_eq!(again.what, "capture-start: the pass has started");
        };
        started(&pass);
        ticked(&mut ops, &now, || pass.borrow().ended());
        started(&pass);
        drop(ops);
        let pass = pass.into_inner();
        let slot = pass.slot().expect("the pass encoded its stage");
        assert!(pass.intact() && slot != named.slot, "{slot}");
        drop(pass);

        let (_, set) = tenure.pass_parts().expect("the log is open");
        assert_eq!(
            (set.slots(), set.quarantined()),
            (vec![named.slot], &[slot][..])
        );
        assert_eq!(tenure.record(), Some(&record));
    });
}

/// A span under the pass, with fills and gets in it while the pass waits for the pace of its first unit write: each acknowledged fill is recorded in the log, a fill of a new key and the replacement of a loaded one alike, each get hits, and the pass stays in flight and unreleased. The span opens three steps of the clock ahead of the pass's start, and that time counts under neither sum. The span's close reads once more, so its sum in flight is its length from the start to that reading and its released sum is nothing. The pass takes its transitions in the order of a tenure's duties, its unit writes one pace apart, so at the span's end it waits at its last unit's write. With its pacing ended it stages that write at the next step and runs to its end intact; a span open across that end counts the time up to the step that ended the pass, and none behind it. The time of the step that encoded the cut runs to the reading of the step behind it, which the case sets three steps of the clock later.
#[test]
fn the_pass_stays_in_flight_through_a_span_whose_fills_are_recorded() {
    let plan = planned(24);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let outlast_us = 2_000_000;
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let pass = RefCell::new(Pass::new(volume, set, outlast_us).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        assert_eq!(
            pass.borrow().word(),
            Word::Out,
            "no pass ahead of its start"
        );
        let load = [fill(0, 1), fill(2, 1)];
        assert_eq!(sent(&mut ops, &load), [Outcome::Acked; 2]);

        pass.borrow_mut().open(now.get());
        now.set(now.get() + 3 * STEP_US);
        let begin_us = now.get();
        pass.borrow_mut().start(begin_us).unwrap();
        let mut turns = vec![pass.borrow().turn()];
        ticked(&mut ops, &now, || {
            seen(&pass, &mut turns) == Turn::Unit(Unit::Write(0))
        });
        let mut records = 2;
        now.set(now.get() + 2 * STEP_US);
        for request in (2..12).map(|at| fill(2 * at, 1)).chain([fill(0, 2)]) {
            now.set(now.get() + STEP_US);
            assert_eq!(sent(&mut ops, &[request]), [Outcome::Acked], "{request:?}");
            records += 1;
            let recorded = ops.logged().map(|log| log.records);
            assert_eq!(recorded, Some(records), "{request:?}");
            assert_eq!(sent(&mut ops, &[get(request.key)]), [Outcome::Hit]);
            assert_eq!(pass.borrow().word(), Word::InFlight, "{request:?}");
        }
        ticked(&mut ops, &now, || {
            seen(&pass, &mut turns);
            now.get() >= begin_us + outlast_us
        });
        now.set(now.get() + 100);
        let end_us = now.get();
        let flown = Flight {
            in_flight_us: end_us - begin_us,
            released_us: 0,
        };
        assert_eq!(pass.borrow_mut().close(end_us), flown);
        let units = pass.borrow().units();
        assert!(units >= 2, "premise: a header unit and a row unit: {units}");
        assert_eq!(pass.borrow().pace_us(), pace_us(outlast_us, units));
        let last = Turn::Unit(Unit::Write(units - 1));
        assert_eq!(pass.borrow().turn(), last, "the units outlast the span");

        pass.borrow_mut().unpace();
        pass.borrow_mut().open(now.get());
        let staged = ticked(&mut ops, &now, || seen(&pass, &mut turns) != last);
        assert_eq!(staged, 1, "unpaced, the write is staged at the next step");
        let steps = staged + ticked(&mut ops, &now, || seen(&pass, &mut turns) == Turn::Ended);
        ticked(&mut ops, &now, asked(3));
        let ended = Flight {
            in_flight_us: steps as u64 * STEP_US,
            released_us: 0,
        };
        assert_eq!(pass.borrow_mut().close(now.get()), ended);
        let mut order = vec![Turn::Walk, Turn::Save, Turn::Encode];
        for unit in 0..units {
            let commands = [Unit::Write, Unit::Written, Unit::Read, Unit::Reading];
            order.extend(commands.map(|command| Turn::Unit(command(unit))));
        }
        order.extend([Turn::Prove, Turn::Finish, Turn::Ended]);
        assert_eq!(turns, order);
        assert!(pass.borrow().intact() && pass.borrow().word() == Word::Out);
        let encode_us = pass.borrow().encode_us();
        assert_eq!(
            encode_us,
            Some(3 * STEP_US),
            "from the encode's step to the step behind it"
        );
    });
}

/// A span sums the time between its reads under the word each read finds: in flight up to the last read ahead of an unrecorded insertion, and released from that read on. The released pass ends early at its next unit write, with no proof, ahead of any unit write, so its slot goes free in the tenure's set.
#[test]
fn a_span_sums_released_time_apart_and_a_released_pass_ends_early_with_its_slot_free() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, u64::MAX / 2).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        pass.borrow_mut().start(now.get()).unwrap();
        ticked(&mut ops, &now, || {
            pass.borrow().turn() == Turn::Unit(Unit::Write(0))
        });
        pass.borrow_mut().open(now.get());
        ticked(&mut ops, &now, asked(7));
        let capture = super::tenure_form::membership(storage.pool());
        capture.unwrap().joined(false);
        assert_eq!(pass.borrow().word(), Word::Released);
        ticked(&mut ops, &now, asked(5));
        let split = Flight {
            in_flight_us: 7 * STEP_US,
            released_us: 5 * STEP_US,
        };
        assert_eq!(pass.borrow_mut().close(now.get()), split);
        let none = Flight::default();
        assert_eq!(
            pass.borrow_mut().close(now.get() + 9),
            none,
            "no span is open"
        );

        pass.borrow_mut().unpace();
        ticked(&mut ops, &now, || pass.borrow().ended());
        drop(ops);
        let pass = pass.into_inner();
        let cut = pass.ended_early().map(|cut| cut.what.as_str());
        assert_eq!(
            (cut, pass.intact()),
            (Some("capture-unit 0: Released"), false)
        );
        let slot = pass.slot().expect("the pass encoded its stage");
        drop(pass);
        let (_, set) = tenure.pass_parts().expect("the log is open");
        assert_eq!((set.quarantined(), set.free_slot()), (&[][..], Some(slot)));
    });
}

/// The pass reads intact only behind the storage's proof: a pass that an unrecorded insertion releases behind its last read-back ends early at the proof, with every unit written and read back, and its slot is quarantined in the tenure's set.
#[test]
fn a_pass_released_ahead_of_its_proof_ends_early_and_does_not_read_intact() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, 1).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        pass.borrow_mut().start(now.get()).unwrap();
        ticked(&mut ops, &now, || pass.borrow().turn() == Turn::Prove);
        let capture = super::tenure_form::membership(storage.pool());
        capture.unwrap().joined(false);
        let mut turns = vec![Turn::Prove];
        ticked(&mut ops, &now, || seen(&pass, &mut turns) == Turn::Ended);
        assert_eq!(turns, [Turn::Prove, Turn::Finish, Turn::Ended]);
        drop(ops);
        let pass = pass.into_inner();
        let cut = pass.ended_early().map(|cut| cut.what.as_str());
        assert_eq!(
            (cut, pass.intact()),
            (Some("capture-proof Released"), false)
        );
        let slot = pass.slot().expect("the pass encoded its stage");
        drop(pass);
        let (_, set) = tenure.pass_parts().expect("the log is open");
        assert_eq!(set.quarantined(), &[slot][..]);
    });
}

/// A pass that starts while the log's open block holds a record seals that block short, which a count of full blocks does not hold: the plan asks for one block more ahead of its rounding. The same fills seal exactly one block more in a tenure whose pass starts over an open block of one record than in a tenure with no pass, with each log's last block sealed for the count and every sealed block written, and every fill of both is acknowledged.
#[test]
fn a_pass_that_starts_over_an_open_block_seals_one_block_more() {
    const KEYS: u64 = 120;
    let plan = planned(KEYS);
    let counted = blocks(&plan.shape, KEYS).unwrap();
    assert!(plan.journal() > counted, "premise: a block for the pass");
    let sealed = |passing: bool| {
        let mut sealed = 0;
        over(&plan, |rig, tenure| {
            let now = Cell::new(FIRST_US);
            let (volume, set) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            let pass = RefCell::new(Pass::new(volume, set, 1).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let classes = &plan.shape.classes;
            let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            let open = ops.logged().unwrap();
            assert_eq!((open.records, open.sealed), (1, 0));
            if passing {
                pass.borrow_mut().start(now.get()).unwrap();
                let short = ops.logged().unwrap();
                assert_eq!((short.records, short.sealed), (1, 1), "at the start");
            }
            for key in (1..KEYS).map(|at| 2 * at) {
                assert_eq!(sent(&mut ops, &[fill(key, 1)]), [Outcome::Acked], "{key}");
            }
            ticked(&mut ops, &now, || !passing || pass.borrow().ended());
            assert_eq!(pass.borrow().intact(), passing);
            storage.with_suffix(|log| log.seal_cut()).unwrap();
            let log = written(&mut ops, &now);
            assert_eq!((log.records, log.written), (KEYS, log.sealed));
            sealed = log.sealed;
        });
        sealed
    };
    let (plain, passed) = (sealed(false), sealed(true));
    assert_eq!(passed, plain + 1, "one short block for the pass");
    assert!(
        plain <= counted,
        "{plain} full blocks inside the count of {counted}"
    );
}

/// A unit command that the device fails, a write or a read-back, and a unit that reads back other bytes than the stage holds, each end the pass early at that unit, at the pass's own slot, with no proof taken and that slot quarantined in the tenure's set. A fill behind the early end is acknowledged and recorded.
#[test]
fn a_failed_unit_command_and_an_unequal_read_back_each_end_the_pass_early() {
    let failed = Fault::Status(DeviceStatus::Kernel(-5));
    let rows = [
        (Unit::Written(1), failed, "Failed"),
        (Unit::Reading(1), failed, "Failed"),
        (
            Unit::Reading(1),
            Fault::CorruptSuccess,
            "read back other bytes",
        ),
    ];
    for (at, fault, why) in rows {
        let plan = planned(8);
        over(&plan, |rig, tenure| {
            let control = rig.control().expect("the tenure's driver").clone();
            let now = Cell::new(FIRST_US);
            let (volume, set) = tenure.pass_parts().expect("the log is open");
            let pass = RefCell::new(Pass::new(volume, set, 1).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let classes = &plan.shape.classes;
            let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
            let load = [fill(0, 1), fill(2, 1)];
            assert_eq!(sent(&mut ops, &load), [Outcome::Acked; 2]);
            pass.borrow_mut().start(now.get()).unwrap();
            let (mut faulted, mut turns) = (0, Vec::new());
            ticked(&mut ops, &now, || {
                let turn = seen(&pass, &mut turns);
                if turn == Turn::Unit(at) {
                    for token in control.ready(Stage::Execute) {
                        control.fault(token, fault);
                        faulted += 1;
                    }
                }
                turn == Turn::Ended
            });
            assert_eq!(faulted, 1, "premise: the unit's one command: {at:?} {why}");
            assert!(!turns.contains(&Turn::Prove), "{at:?} {why}: {turns:?}");
            let last = [Turn::Finish, Turn::Ended];
            assert_eq!(turns[turns.len() - 2..], last, "{at:?} {why}");
            assert_eq!(
                sent(&mut ops, &[fill(4, 1)]),
                [Outcome::Acked],
                "{at:?} {why}"
            );
            let recorded = ops.logged().map(|log| log.records);
            assert_eq!(recorded, Some(3), "{at:?} {why}");
            drop(ops);
            let pass = pass.into_inner();
            let slot = pass.slot().expect("the pass encoded its stage");
            // The storage's word for a failed unit names the slot and the unit first, in every form of it.
            let text = match why {
                "Failed" => format!("capture-unit 1: Failed {{ slot: {slot}, unit: 1"),
                why => format!("capture-unit 1: {why}"),
            };
            let cut = pass.ended_early().map(|cut| cut.what.clone());
            let opens = cut.as_ref().is_some_and(|cut| match why {
                "Failed" => cut.starts_with(&text),
                _ => *cut == text,
            });
            assert!(opens, "{at:?}: {cut:?} for {text}");
            assert!(!pass.intact() && pass.word() == Word::Out, "{at:?} {why}");
            drop(pass);
            let (_, set) = tenure.pass_parts().expect("the log is open");
            assert_eq!(set.quarantined(), &[slot][..], "{at:?} {why}");
        });
    }
}

/// A sealed block whose write fails past its retries ends the volume's metadata while the pass waits at a paced unit write, and the volume admits no unit command again. The pass ends early at that write, ahead of its pace and with no proof, and its slot is free in the tenure's set, since no unit write was staged. The frame cuts the run that returned.
#[test]
fn a_pass_that_waits_at_a_write_ends_early_once_the_volume_s_metadata_ended() {
    let (dir, plan) = (Dir::new(), planned(8));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let control = rig.control().expect("the tenure's driver").clone();
            let now = Cell::new(FIRST_US);
            let (volume, set) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            let pass = RefCell::new(Pass::new(volume, set, u64::MAX / 2).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let classes = &plan.shape.classes;
            let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
            pass.borrow_mut().start(now.get()).unwrap();
            let waiting = Turn::Unit(Unit::Write(0));
            ticked(&mut ops, &now, || pass.borrow().turn() == waiting);
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            storage.with_suffix(|log| log.seal_cut()).unwrap();
            let fail = |write| control.fault(write, Fault::Status(DeviceStatus::Kernel(-5)));
            let mut turns = vec![waiting];
            ticked(&mut ops, &now, || {
                control.ready(Stage::Execute).into_iter().for_each(&fail);
                seen(&pass, &mut turns) == Turn::Ended
            });
            assert_eq!(turns, [waiting, Turn::Finish, Turn::Ended]);
            drop(ops);
            let pass = pass.into_inner();
            let cut = pass.ended_early().map(|cut| cut.what.as_str());
            let admits = Some("capture-unit 0: the volume admits no unit command");
            assert_eq!((cut, pass.intact()), (admits, false));
            let slot = pass.slot().expect("the pass encoded its stage");
            drop(pass);
            let (_, set) = tenure.pass_parts().expect("the log is open");
            assert_eq!((set.quarantined(), set.free_slot()), (&[][..], Some(slot)));
            Ok(())
        },
    );
    let cut = Cut::new("volume lost false, metadata MetadataFailed");
    assert_eq!((ended.exit(), ended.cut, ended.ran), (1, Some(cut), None));
}

/// What a case makes of a tenure's volume so that it admits no unit command again, beside a failed block write, which the case above makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spent {
    /// The device refuses its next submit as a device that is gone, which is the write of a block the case seals.
    Lost,
    /// The volume is closed.
    Closed,
    /// The readiness is withdrawn, which stops the volume's metadata work.
    Withheld,
}

/// Runs a pass over a tenure of its own up to the unit command `at`, makes the volume `how` there, and steps the paced rig until the pass has ended, 64 steps at the most: the turns the pass stood at from `at` on, what ended it early, whether its slot stands quarantined in the tenure's set, and the frame's exit. At a write the pass waits through three steps: for a pace that no step of the case reaches or, where `refused`, with no pace and under the capture mutex, which the case holds so that each try of the write is refused and kept, and frees behind the volume's end. At a read-back the pass has no pace and the volume ends ahead of its first try. A loss is made by the device, which refuses the write of a block the case seals at the first of the 64 steps.
fn spent_at(at: Unit, how: Spent, refused: bool) -> (Vec<Turn>, Option<String>, bool, i32) {
    let (dir, plan) = (Dir::new(), planned(8));
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, plan.shape.bytes);
    let mut left = None;
    let ended = tenured(
        &mut rig,
        None,
        dir.path(),
        &plan,
        &mut || Ok(()),
        |rig, tenure| {
            let control = rig.control().expect("the tenure's driver").clone();
            let now = Cell::new(FIRST_US);
            let (volume, set) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            let paced = matches!(at, Unit::Write(_)) && !refused;
            let outlast_us = if paced { u64::MAX / 2 } else { 1 };
            let pass = RefCell::new(Pass::new(volume, set, outlast_us).unwrap());
            let mut stepped = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let classes = &plan.shape.classes;
            let mut ops = Journaled::over(&mut stepped, volume, SEED, classes).unwrap();
            assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
            pass.borrow_mut().start(now.get()).unwrap();
            ticked(&mut ops, &now, || pass.borrow().turn() == Turn::Unit(at));
            let held = refused.then(|| super::tenure_form::membership(storage.pool()).unwrap());
            if matches!(at, Unit::Write(_)) {
                ticked(&mut ops, &now, asked(3));
            }
            let waits = pass.borrow().turn();
            assert_eq!(waits, Turn::Unit(at), "the command is kept");
            if how == Spent::Lost {
                assert_eq!(sent(&mut ops, &[fill(2, 1)]), [Outcome::Acked]);
                storage.with_suffix(|log| log.seal_cut()).unwrap();
                control.refuse_next(SubmitRefusal {
                    reason: RefusalReason::DeviceGone,
                    code: None,
                });
            }
            drop(ops);
            match how {
                Spent::Lost => {}
                Spent::Closed => drop(volume.close()),
                Spent::Withheld => {
                    let _ = storage.withdraw();
                }
            }
            drop(held);
            let (mut turns, mut out) = (vec![waits], Vec::new());
            for _ in 0..64 {
                if seen(&pass, &mut turns) == Turn::Ended {
                    break;
                }
                now.set(now.get() + STEP_US);
                stepped.step(volume, &mut out);
                out.clear();
            }
            let lost = volume.is_lost();
            assert_eq!(
                lost,
                how == Spent::Lost,
                "premise: the loss alone is a loss"
            );
            let pass = pass.into_inner();
            let cut = pass.ended_early().map(|cut| cut.what.clone());
            let slot = pass.slot().expect("the pass encoded its stage");
            drop(pass);
            let (_, set) = tenure.pass_parts().expect("the log is open");
            left = Some((turns, cut, set.quarantined() == [slot]));
            Ok(())
        },
    );
    let (turns, cut, quarantined) = left.expect("the run was called");
    (turns, cut, quarantined, ended.exit())
}

/// What [`spent_at`] returns for a pass that ended early at the unit command `at` with the word of a volume that admits no unit command again: its turn at `at` and the two turns of its end, with no other turn between, that word, its slot quarantined or free, and the frame's exit 1, since the frame's check cuts a run over such a volume.
fn ended_at(at: Unit, quarantined: bool) -> (Vec<Turn>, Option<String>, bool, i32) {
    let turns = vec![Turn::Unit(at), Turn::Finish, Turn::Ended];
    let unit = match at {
        Unit::Write(unit) | Unit::Written(unit) | Unit::Read(unit) | Unit::Reading(unit) => unit,
    };
    (
        turns,
        Some(format!("capture-unit {unit}: {SPENT}")),
        quarantined,
        1,
    )
}

/// A volume that is lost ends the pass at a write that waits for its pace: the device refuses the write of a sealed block as a device that is gone, and the pass ends early at its next step, ahead of its pace, with its slot free.
#[test]
fn a_lost_volume_ends_the_pass_at_a_write_that_waits_for_its_pace() {
    let at = Unit::Write(0);
    assert_eq!(spent_at(at, Spent::Lost, false), ended_at(at, false));
}

/// A volume that is closed and not lost ends the pass at a write that waits for its pace, at its next step and with its slot free. A pass that read the loss and the metadata's outcome alone would try that write at every step with no end.
#[test]
fn a_closed_volume_ends_the_pass_at_a_write_that_waits_for_its_pace() {
    let at = Unit::Write(0);
    assert_eq!(spent_at(at, Spent::Closed, false), ended_at(at, false));
}

/// A volume whose readiness stopped its metadata work, with no loss and its metadata open, ends the pass at a write that waits for its pace, at its next step and with its slot free.
#[test]
fn a_volume_whose_readiness_stopped_its_metadata_ends_the_pass_at_a_write() {
    let at = Unit::Write(0);
    assert_eq!(spent_at(at, Spent::Withheld, false), ended_at(at, false));
}

/// A volume closed between a unit's write and its read-back ends the pass at that read-back, at its next step, with its slot quarantined, since a unit write was staged.
#[test]
fn a_closed_volume_ends_the_pass_at_a_read_back() {
    let at = Unit::Read(0);
    assert_eq!(spent_at(at, Spent::Closed, false), ended_at(at, true));
}

/// A write that a refusal kept for a later step is not staged once the volume admits no unit command again. The write is due, and each of three tries finds the capture mutex held and keeps the command; the volume is then closed and the mutex freed, and the pass's next step ends it early with the volume's word and its slot free, where a pass that read the volume ahead of the pace's wait alone would try the write at every step with no end.
#[test]
fn a_write_kept_behind_a_refusal_is_not_staged_once_the_volume_admits_none_again() {
    let at = Unit::Write(0);
    assert_eq!(spent_at(at, Spent::Closed, true), ended_at(at, false));
}
