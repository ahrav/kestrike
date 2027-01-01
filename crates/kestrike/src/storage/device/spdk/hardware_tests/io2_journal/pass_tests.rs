//! The paced capture pass over a journal tenure of the simulated rig, while fills and gets run over the tenure.
//!
//! The cases' clock gains ahead of each step of [`ticked`], one step of [`STEP_US`], and where a case sets it by hand ahead of a request. The operations' own helpers (`sent`, `until`) step at a standing reading, so under them a paced unit write that is not yet due does not come due, and the pass waits at it. The tenure's own clock is another: the steps of the paced rig move it by one nanosecond for each `POLLS_A_NS` of them, under every helper alike, whatever the cases' clock reads.

use std::cell::{Cell, RefCell};

use super::super::cell::ops::{Ops, Outcome};
use super::super::cell::owner::{Cut, Shape};
use super::super::cell::sim::Sim;
use super::super::io2::pass::{Flight, Turn, Unit, Word, pace_us};
use super::layout::{AGED_NS, FIRST_NS, POLLS_A_NS, Planned, blocks};
use super::ops::Journaled;
use super::ops_tests::{SEED, fill, framed, get, get_at, over, sent};
use super::pass::{Paced, Pass, Polled, Seen, probed};
use super::tenure::{AGED, Logged, SPENT, tenured};
use super::tenure_tests::{Dir, shape};
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::device::sim::{Fault, Stage};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::{Captured as Checkpointed, Patience, Rig, RigVolume};
use crate::storage::{
    CaptureError, DeviceStatus, ReadEvent, RefusalReason, ServingAuthority, Storage, SubmitRefusal,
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
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let pass = RefCell::new(Pass::new(volume, set, clock, 1).unwrap());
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
/// Over this tree's storage the writer's stage of the first of the two blocks finds no buffer under the command and sets its retry a nanosecond ahead of its sample. The steps of the paced rig move the tenure's clock by that nanosecond, at each `POLLS_A_NS` of them, so the writer tries the stage again behind the release: on a clock that stood still both blocks would stay unwritten, three sealed and one written.
#[test]
fn blocks_that_seal_while_a_unit_command_is_out_are_written_behind_it() {
    const KEYS: u64 = 160;
    for out in [Unit::Written(0), Unit::Reading(0)] {
        let plan = planned(KEYS);
        over(&plan, |rig, tenure| {
            let control = rig.control().expect("the tenure's driver").clone();
            let now = Cell::new(FIRST_US);
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
            let pass = RefCell::new(Pass::new(volume, set, clock, 1).unwrap());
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
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let pass = RefCell::new(Pass::new(volume, set, clock, 20_000_000).unwrap());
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

/// An open block that is not full stays open over the polls of a span: the tenure's clock gains one nanosecond for each `POLLS_A_NS` steps of the paced rig, whatever its owner's clock reads, and the log's flush interval lies above every reading it gives. A fill leaves its record in the open block; the cases' clock then jumps a minute, far past the flush interval, and over 4,096 steps the tenure's clock gains a nanosecond a step at the most and the block stays open with its one record. The pass's start then seals it. A clock that moved by its owner's time, or a flush interval of one nanosecond, would seal the block by its age inside those steps.
#[test]
fn an_open_block_that_is_not_full_stays_open_over_the_polls_of_a_span() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, clock, u64::MAX / 2).unwrap());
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
        let gained = steps.div_ceil(POLLS_A_NS);
        assert!(before < read && read <= before + gained, "{before} {read}");
        assert_eq!(ops.logged(), Some(open), "behind {steps} polls");
        pass.borrow_mut().start(now.get()).unwrap();
        let sealed = ops.logged().map(|log| (log.records, log.sealed));
        assert_eq!(sealed, Some((1, 1)), "at the pass's start");
        pass.borrow_mut().unpace();
        ticked(&mut ops, &now, || pass.borrow().ended());
        assert!(pass.borrow().intact());
    });
}

/// The tenure's clock stops one reading short of the reading at which a block that opened at the storage's first reading would reach the flush interval, and the paced rig reports the stop as a read failure of its own. It does so at the module's polls a nanosecond and at eight. A fill over the rig itself, whose steps move no clock, leaves its record in a block that opened at the first reading. The tenure's count is then set to the polls of a reading three short of that age: through the polls of one nanosecond the clock stays there but for the last of them, which moves it by one, and reports nothing; through the polls of the next it stays again, and the last of them sets the last reading the clock gives and reports the failure in that same step. From there on every step leaves the clock where it stands and the rig reports the failure. The block is still open with its one record, one nanosecond short of its age. The check behind the run counts its steps in the same clock and reports the stop as the paced rig does: the frame ends with it as its cut. A stop one reading later would let the block reach its age and seal.
#[test]
fn the_tenure_s_clock_stops_one_reading_short_of_the_age_of_its_first_block() {
    for polls_a_ns in [POLLS_A_NS, 8] {
        let plan = planned(8);
        let ended = framed(&plan, |rig, tenure| {
            let now = Cell::new(FIRST_US);
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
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
            clock.set(storage, (AGED_NS - 3 - FIRST_NS) * polls_a_ns, polls_a_ns);
            assert_eq!(storage.clock_ticks(), Some(AGED_NS - 3));
            let pass = RefCell::new(Pass::new(volume, set, clock, u64::MAX / 2).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
            for (reading, failure) in [(AGED_NS - 2, None), (AGED_NS - 1, Some(AGED.to_owned()))] {
                for step in 1..polls_a_ns {
                    ticked(&mut ops, &now, asked(1));
                    let stood = (storage.platform.last_sample(), ops.failed());
                    assert_eq!(stood, (Some(reading - 1), None), "{polls_a_ns} {step}");
                }
                ticked(&mut ops, &now, asked(1));
                let moved = (storage.platform.last_sample(), ops.failed());
                assert_eq!(moved, (Some(reading), failure), "{polls_a_ns}");
            }
            for step in 0..8 {
                ticked(&mut ops, &now, asked(1));
                let stood = (storage.platform.last_sample(), ops.failed());
                assert_eq!(stood, (Some(AGED_NS - 1), Some(AGED.to_owned())), "{step}");
            }
            assert_eq!(ops.logged(), Some(open), "a nanosecond short of its age");
        });
        let stopped = Cut::new(format!("read-step {AGED}"));
        assert_eq!((ended.exit(), ended.cut), (1, Some(stopped)), "the check");
    }
}

/// The clock's reading is the count of the paced rig's steps, whoever reads it, at the module's polls a nanosecond and at eight: over a tenure whose log holds no record, where no step of the volume's writer takes a reading, 64 steps of the paced rig count 64 polls, and the clock then reads above the reading it stood at by one nanosecond for each of those polls that make one. Through the polls of the next nanosecond but the last the clock reads the same, and the last of them moves it by one. A clock that each step set one above its last sample would read one nanosecond above its first reading behind the 64 steps, since no sample was taken between them.
#[test]
fn the_clock_s_count_rises_at_each_poll_of_a_tenure_whose_log_is_empty() {
    for polls_a_ns in [POLLS_A_NS, 8] {
        let plan = planned(8);
        over(&plan, |rig, tenure| {
            let now = Cell::new(FIRST_US);
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            clock.set(storage, 0, polls_a_ns);
            let pass = RefCell::new(Pass::new(volume, set, clock, u64::MAX / 2).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let classes = &plan.shape.classes;
            let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
            let empty = ops.logged().map(|log| log.records);
            assert_eq!(empty, Some(0), "premise: a log with no record");
            let before = storage.clock_ticks().expect("a reading");
            assert_eq!((before, pass.borrow().polls()), (FIRST_NS, 0));
            let steps = ticked(&mut ops, &now, asked(64)) as u64;
            assert_eq!((steps, pass.borrow().polls()), (64, 64));
            let counted = before + 64 / polls_a_ns;
            assert_eq!(storage.clock_ticks(), Some(counted), "{polls_a_ns}");
            for step in 1..polls_a_ns {
                ticked(&mut ops, &now, asked(1));
                assert_eq!(storage.clock_ticks(), Some(counted), "{polls_a_ns} {step}");
            }
            ticked(&mut ops, &now, asked(1));
            assert_eq!(storage.clock_ticks(), Some(counted + 1), "{polls_a_ns}");
            assert_eq!(
                (pass.borrow().polls(), ops.failed()),
                (64 + polls_a_ns, None)
            );
        });
    }
}

/// The step that sets the clock's last reading latches the stop, ahead of any reader of that reading, at the module's polls a nanosecond and at eight. Over a tenure whose log holds no record the tenure's count is set one poll short of the poll that sets the last reading the clock gives, which is a reading two short of the age of a block that opened at the first reading. One step of the paced rig sets the last reading: no reader has taken it, so the clock's last sample is the one of before, and the rig reports the failure at that step all the same. The first reader then takes the last reading, as a settle's publication would, and the frame's check behind the run ends with the stop as its cut. A stop that is read from the clock's last sample reports nothing at that step, and a span whose last settle is the first reader of that reading returns with no failure seen.
#[test]
fn the_step_that_sets_the_clock_s_last_reading_fails_ahead_of_its_first_reader() {
    for polls_a_ns in [POLLS_A_NS, 8] {
        let plan = planned(8);
        let ended = framed(&plan, |rig, tenure| {
            let now = Cell::new(FIRST_US);
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            clock.set(
                storage,
                (AGED_NS - 1 - FIRST_NS) * polls_a_ns - 1,
                polls_a_ns,
            );
            assert_eq!(storage.clock_ticks(), Some(AGED_NS - 2));
            let pass = RefCell::new(Pass::new(volume, set, clock, u64::MAX / 2).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let classes = &plan.shape.classes;
            let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
            assert_eq!(ops.failed(), None, "premise: no failure ahead of the step");
            ticked(&mut ops, &now, asked(1));
            let unread = (storage.platform.last_sample(), ops.failed());
            assert_eq!(unread, (Some(AGED_NS - 2), Some(AGED.to_owned())));
            assert_eq!(storage.clock_ticks(), Some(AGED_NS - 1), "the first reader");
        });
        let stopped = Cut::new(format!("read-step {AGED}"));
        assert_eq!((ended.exit(), ended.cut), (1, Some(stopped)), "the check");
    }
}

/// Runs a tenure of its own, at eight polls a nanosecond, up to the last unit's read-back of a pass, holds that command at the device, where it holds the one maintenance buffer of the cases' arena, and seals a block under it. The tenure's count is then set and one step of the paced rig taken under the held command, at which the volume's writer finds no buffer and sets its last retry: with a `residue`, so that this step is a poll of that residue of eight, and with none, so that the clock stands still from that step to the pass's end and counts at eight again behind it. The command is released and the pass stepped to its end over the paced rig. Returns whether a sealed block then stood unwritten behind 32 steps of the rig itself, which move no clock. The run returns there, and the frame is held to exit 0: its check steps the tenure until that block is written.
fn left_unwritten(residue: Option<u64>) -> bool {
    const KEYS: u64 = 160;
    let plan = planned(KEYS);
    let left = Cell::new(false);
    over(&plan, |rig, tenure| {
        let control = rig.control().expect("the tenure's driver").clone();
        let now = Cell::new(FIRST_US);
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let (storage, classes) = (volume.storage(), &plan.shape.classes);
        clock.set(storage, 0, 8);
        let pass = RefCell::new(Pass::new(volume, set, clock, 1).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, classes).unwrap();
        let mut keys = (0..KEYS).map(|at| fill(2 * at, 1));
        let load: Vec<_> = keys.by_ref().take(2).collect();
        assert_eq!(sent(&mut ops, &load), [Outcome::Acked; 2]);
        pass.borrow_mut().start(now.get()).unwrap();
        let mut command = None;
        ticked(&mut ops, &now, || {
            let (units, turn) = (pass.borrow().units(), pass.borrow().turn());
            command = control.ready(Stage::Execute).first().copied();
            units > 0 && turn == Turn::Unit(Unit::Reading(units - 1)) && command.is_some()
        });
        let command = command.expect("the last read-back reaches the device");
        control.hold(command);
        let sealed = ops.logged().expect("the log is open").sealed;
        while ops.logged().expect("the log is open").sealed == sealed {
            let key = keys
                .next()
                .expect("premise: a block seals inside the count");
            assert_eq!(sent(&mut ops, &[key]), [Outcome::Acked], "{key:?}");
        }
        // With no residue the count is set so that no poll of the case reaches the next nanosecond.
        const STANDS: u64 = 1 << 32;
        let ahead = clock.polls() / 8 + 2;
        match residue {
            Some(residue) => clock.set(storage, ahead * 8 + residue - 1, 8),
            None => clock.set(storage, ahead * STANDS, STANDS),
        }
        ticked(&mut ops, &now, asked(1));
        if let Some(residue) = residue {
            assert_eq!(clock.polls() % 8, residue, "premise: the last retry's poll");
        }
        let held = ops.logged().expect("the log is open");
        assert!(
            held.sealed > held.written,
            "premise: a block waits: {held:?}"
        );
        control.release(command);
        ticked(&mut ops, &now, || pass.borrow().ended());
        assert!(pass.borrow().intact(), "{residue:?}");
        drop(ops);
        if residue.is_none() {
            clock.set(storage, clock.polls() / STANDS * 8, 8);
        }
        let mut plain = Journaled::over(paced.rig, volume, SEED, classes).unwrap();
        ticked(&mut plain, &now, asked(32));
        let stood = plain.logged().expect("the log is open");
        left.set(stood.sealed > stood.written);
    });
    left.get()
}

/// The check behind a run writes a block whose last retry the pass's last polls left, at eight polls a nanosecond and at each residue of eight. The last read-back of a pass holds the one maintenance buffer while a block seals, the volume's writer finds no buffer and sets its retry a nanosecond ahead of its sample, and the pass ends a few polls behind the command's release: where those polls reach no nanosecond's end, the retry is still to come when the run returns. The frame's check goes on by the tenure's count, so its steps reach that nanosecond and the writer stages the block: the frame ends with exit 0 at every residue. A check over a clock that stands, as the rig itself leaves it, would end each such frame with a sealed block unwritten.
///
/// Whether a block can be left so is the storage's own: the case reads it from a tenure whose clock stands through the pass's last polls, and holds that a residue leaves a block exactly where that tenure does. Over the storage of the kind's start commit the read-back holds the journal cell, the writer sets no retry under it, and no residue leaves a block.
#[test]
fn the_check_behind_a_run_writes_a_block_whose_last_retry_the_pass_left() {
    let by_the_clock = left_unwritten(None);
    let left: Vec<bool> = (0..8)
        .map(|residue| left_unwritten(Some(residue)))
        .collect();
    assert_eq!(left.contains(&true), by_the_clock, "{left:?}");
}

/// The pass stages its units through the tenure's one set, in which the first Publish named its checkpoint's slot, so it reserves another slot than the one the store's record names; a set built with no checkpoint named would reserve that slot. A pass that has started is not started again, in flight or behind its end. The pass ends unpublished behind a unit write: its slot is quarantined in the tenure's set, the named slot stays the record's, and the record is as the opening left it.
#[test]
fn the_pass_stages_through_the_tenure_s_set_and_reserves_no_slot_its_record_names() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let record = *tenure.record().expect("the opening seeded the store");
        let named = record.checkpoint.expect("the record names a checkpoint");
        let now = Cell::new(FIRST_US);
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let ids = (volume.tenure().shard(), volume.session());
        let unnamed = PossiblyNamed::new(ids, plan.layout, None);
        assert_eq!(unnamed.free_slot(), Some(named.slot));
        assert_eq!(
            (set.slots(), set.quarantined()),
            (vec![named.slot], &[][..])
        );
        assert!(set.free_slot().is_some_and(|free| free != named.slot));

        let pass = RefCell::new(Pass::new(volume, set, clock, 1).unwrap());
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

        let (_, set, _) = tenure.pass_parts().expect("the log is open");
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
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let pass = RefCell::new(Pass::new(volume, set, clock, outlast_us).unwrap());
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
            let asked = get_at(request.key, request.version);
            assert_eq!(sent(&mut ops, &[asked]), [Outcome::Hit]);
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

/// A span counts each of its reads under the word the read gave, beside the time between them, so that a span which states no microsecond under a word still says whether a read saw a pass. A pass that has not started reads the storage's word for whatever pass the storage holds: out, and unread while another holder keeps the capture mutex, which the io2 case's word reads as out as well. Two polls under that holder count as unread and add their time to neither sum, and the closing read behind the holder's release reads out. The started pass is then polled twice with no reading of the clock between the span's opening and its close: the span states no microsecond in flight and three reads that saw the pass in flight, the two polls and the close. A poll under a holder of the mutex counts as unread there as well, and the time up to it counts as not in flight. A span that summed the time alone would state the same for these spans as for one that no pass and no holder touched.
#[test]
fn a_span_counts_the_reads_that_saw_a_pass_and_those_that_could_not_read_the_word() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, clock, u64::MAX / 2).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        let words = |pass: &RefCell<Pass<'_, '_>>| (pass.borrow().seen(), pass.borrow().word());
        let polled = |in_flight, released, unread| Polled {
            in_flight,
            released,
            unread,
        };

        assert_eq!(words(&pass), (Seen::Out, Word::Out), "no pass");
        pass.borrow_mut().open(now.get());
        let holder = super::tenure_form::membership(storage.pool()).unwrap();
        assert_eq!(words(&pass), (Seen::Unread, Word::Out), "a busy mutex");
        ticked(&mut ops, &now, asked(2));
        drop(holder);
        let closed = pass.borrow_mut().closed(now.get());
        assert_eq!(closed, (Flight::default(), polled(0, 0, 2)));

        pass.borrow_mut().start(now.get()).unwrap();
        pass.borrow_mut().open(now.get());
        ops.step(&mut Vec::new());
        ops.step(&mut Vec::new());
        let closed = pass.borrow_mut().closed(now.get());
        assert_eq!(closed, (Flight::default(), polled(3, 0, 0)), "one tick");

        pass.borrow_mut().open(now.get());
        ticked(&mut ops, &now, asked(4));
        let holder = super::tenure_form::membership(storage.pool()).unwrap();
        assert_eq!(words(&pass), (Seen::Unread, Word::Out), "a busy mutex");
        ticked(&mut ops, &now, asked(3));
        drop(holder);
        ticked(&mut ops, &now, asked(2));
        let flown = Flight {
            in_flight_us: 6 * STEP_US,
            released_us: 0,
        };
        let closed = pass.borrow_mut().closed(now.get());
        assert_eq!(closed, (flown, polled(7, 0, 3)), "nine polls and the close");
    });
}

/// A read that could not take the storage's word counts as unread, in each of its forms. The probe of a started pass reads in flight where the storage passes it and released where the storage refuses it as released. Where its access fails it gave no word of the pass: at a capture mutex that the one try did not take, at a poisoned one and at a storage that is no longer live, each reads unread. A superseded, an idle and an abandoned pass are the storage's word that no such pass is running, and read out. Through the storage: a started pass whose capture mutex is poisoned reads unread, where the io2 case's word reads out, and a span that is closed under it counts the closing read as one that could not read the word. A span that counted a poisoned read as out would state a capture span with no unread poll beside a pass that no read could see.
#[test]
fn a_read_that_could_not_take_the_storage_s_word_counts_as_unread_in_each_of_its_forms() {
    use CaptureError::{Abandoned, Closed, Idle, Poisoned, Released, Superseded, Unavailable};
    assert_eq!(probed(Ok(())), Seen::InFlight);
    assert_eq!(probed(Err(Released)), Seen::Released);
    for failed in [Unavailable, Poisoned, Closed] {
        assert_eq!(probed(Err(failed)), Seen::Unread, "{failed:?}");
    }
    for absent in [Superseded, Idle, Abandoned] {
        assert_eq!(probed(Err(absent)), Seen::Out, "{absent:?}");
    }

    let plan = planned(8);
    let ended = framed(&plan, |_, tenure| {
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let mut pass = Pass::new(volume, set, clock, u64::MAX / 2).unwrap();
        pass.start(FIRST_US).unwrap();
        assert_eq!((pass.seen(), pass.word()), (Seen::InFlight, Word::InFlight));
        pass.open(FIRST_US);
        super::tenure_form::membership(storage.pool())
            .unwrap()
            .poison();
        assert_eq!((pass.seen(), pass.word()), (Seen::Unread, Word::Out));
        let unread = Polled {
            unread: 1,
            ..Polled::default()
        };
        assert_eq!(pass.closed(FIRST_US + STEP_US), (Flight::default(), unread));
    });
    assert!(ended.session.is_some(), "premise: the tenure opened");
}

/// A span sums the time between its reads under the word each read finds: in flight up to the last read ahead of an unrecorded insertion, and released from that read on. The released pass ends early at its next unit write, with no proof, ahead of any unit write, so its slot goes free in the tenure's set.
#[test]
fn a_span_sums_released_time_apart_and_a_released_pass_ends_early_with_its_slot_free() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, clock, u64::MAX / 2).unwrap());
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
        let (_, set, _) = tenure.pass_parts().expect("the log is open");
        assert_eq!((set.quarantined(), set.free_slot()), (&[][..], Some(slot)));
    });
}

/// The pass reads intact only behind the storage's proof: a pass that an unrecorded insertion releases behind its last read-back ends early at the proof, with every unit written and read back, and its slot is quarantined in the tenure's set.
#[test]
fn a_pass_released_ahead_of_its_proof_ends_early_and_does_not_read_intact() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
        let storage = volume.storage();
        let pass = RefCell::new(Pass::new(volume, set, clock, 1).unwrap());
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
        let (_, set, _) = tenure.pass_parts().expect("the log is open");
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
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            let pass = RefCell::new(Pass::new(volume, set, clock, 1).unwrap());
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
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
            let pass = RefCell::new(Pass::new(volume, set, clock, 1).unwrap());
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
            let (_, set, _) = tenure.pass_parts().expect("the log is open");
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
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            let pass = RefCell::new(Pass::new(volume, set, clock, u64::MAX / 2).unwrap());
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
            let (_, set, _) = tenure.pass_parts().expect("the log is open");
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
            let (volume, set, clock) = tenure.pass_parts().expect("the log is open");
            let storage = volume.storage();
            let paced = matches!(at, Unit::Write(_)) && !refused;
            let outlast_us = if paced { u64::MAX / 2 } else { 1 };
            let pass = RefCell::new(Pass::new(volume, set, clock, outlast_us).unwrap());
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
            let (_, set, _) = tenure.pass_parts().expect("the log is open");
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
