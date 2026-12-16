//! The paced capture pass over a journal tenure of the simulated rig, while fills and gets run over the tenure.

use std::cell::{Cell, RefCell};

use super::super::cell::ops::{Ops, Outcome};
use super::super::cell::owner::Shape;
use super::layout::{Planned, blocks};
use super::ops::Journaled;
use super::ops_tests::{SEED, fill, get, over, sent, until};
use super::pass::{Flight, Paced, Pass, Turn, Unit, Word, pace_us};
use super::tenure_tests::shape;
use crate::storage::DeviceStatus;
use crate::storage::checkpoint::PossiblyNamed;
use crate::storage::device::sim::{Fault, Stage};

const FIRST_US: u64 = 5_000_000;
const STEP_US: u64 = 250;

/// The plan of the cases' shape with room for `keys` keys: journal blocks for a record of each key, and one block more for the pass, whose start seals the log's open block short.
fn planned(keys: u64) -> Planned {
    let shape = Shape { keys, ..shape() };
    Planned::new(&shape, blocks(&shape, keys).unwrap() + 1).unwrap()
}

/// Steps `ops`, the clock `now` gaining [`STEP_US`] ahead of each step, until `reached` reads true, 65,536 steps at the most, and returns the steps taken.
fn stepped(ops: &mut impl Ops, now: &Cell<u64>, mut reached: impl FnMut() -> bool) -> usize {
    let mut steps = 0;
    while !reached() {
        assert!(steps < 1 << 16, "not reached in {steps} steps");
        now.set(now.get() + STEP_US);
        ops.step(&mut Vec::new());
        steps += 1;
    }
    steps
}

/// The pace is the least whole number of microseconds that, taken once for each unit, sums past the time the units outlast.
#[test]
fn the_pace_is_the_least_interval_whose_sum_over_the_units_passes_the_span() {
    assert_eq!(pace_us(300_000_000, 14_636), 20_498);
    for (outlast_us, units) in [
        (300_000_000, 14_636),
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
    assert_eq!(pace_us(7, 0), 8, "a stage of no unit paces as one of one");
    assert_eq!(pace_us(u64::MAX, 1), u64::MAX);
}

/// Blocks that seal while a unit command of the pass is out are written once that command has ended, and no fill is refused. The pass's first unit write is held at the device, so the journal cell stays busy: fills seal two blocks, each is acknowledged, none of the blocks is written, and the pass stays in flight. Behind the write's release the fills go on to the plan's count, the pass runs to its end intact, and the volume's writer writes every block the log sealed.
#[test]
fn blocks_that_seal_while_a_unit_command_is_out_are_written_behind_it() {
    const KEYS: u64 = 160;
    let plan = planned(KEYS);
    over(&plan, |rig, tenure| {
        let control = rig.control().expect("the tenure's driver").clone();
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.parts().expect("the log's opening seeded the store");
        let pass = RefCell::new(Pass::new(volume, set, plan.layout, 1).unwrap());
        pass.borrow_mut().start(now.get()).unwrap();
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        let mut write = None;
        stepped(&mut ops, &now, || {
            write = control.ready(Stage::Execute).first().copied();
            write.is_some()
        });
        control.hold(write.expect("the unit's write reaches the device"));
        assert_eq!(pass.borrow().turn(), Turn::Unit(Unit::Written(0)));

        let mut keys = (0..KEYS).map(|at| 2 * at);
        while ops.logged().expect("the log is open").sealed < 2 {
            let key = keys
                .next()
                .expect("premise: two blocks seal inside the plan's count");
            assert_eq!(sent(&mut ops, &[fill(key, 1)]), [Outcome::Acked], "{key}");
        }
        let out = ops.logged().unwrap();
        assert_eq!(
            (out.sealed, out.written),
            (2, 0),
            "no block is written while the unit command is out"
        );
        let held = (pass.borrow().turn(), pass.borrow().word());
        assert_eq!(held, (Turn::Unit(Unit::Written(0)), Word::InFlight));

        control.release(write.unwrap());
        for key in keys {
            assert_eq!(sent(&mut ops, &[fill(key, 1)]), [Outcome::Acked], "{key}");
        }
        stepped(&mut ops, &now, || pass.borrow().ended());
        let log = until(&mut ops, |log| log.written == log.sealed);
        assert_eq!((log.records, log.written), (KEYS, log.sealed));
        assert!(log.sealed > 2 && log.sealed <= plan.journal(), "{log:?}");
        assert!(pass.borrow().intact());
    });
}

/// The pass stages its units through the tenure's one set, in which the first Publish named its checkpoint's slot, so it reserves another slot than the one the store's record names; a set built with no checkpoint named would reserve that slot. The pass ends unpublished behind a unit write: its slot is quarantined in the tenure's set, the named slot stays the record's, and the record is as the opening left it.
#[test]
fn the_pass_stages_through_the_tenure_s_set_and_reserves_no_slot_its_record_names() {
    let plan = planned(8);
    over(&plan, |rig, tenure| {
        let record = *tenure.record().expect("the opening seeded the store");
        let named = record.checkpoint.expect("the record names a checkpoint");
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.parts().unwrap();
        let ids = (volume.tenure().shard(), volume.session());
        let unnamed = PossiblyNamed::new(ids, plan.layout, None);
        assert_eq!(unnamed.free_slot(), Some(named.slot));
        assert_eq!(
            (set.slots(), set.quarantined()),
            (vec![named.slot], &[][..])
        );
        assert!(set.free_slot().is_some_and(|free| free != named.slot));

        let pass = RefCell::new(Pass::new(volume, set, plan.layout, 1).unwrap());
        pass.borrow_mut().start(now.get()).unwrap();
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
        stepped(&mut ops, &now, || pass.borrow().ended());
        drop(ops);
        let pass = pass.into_inner();
        let slot = pass.slot().expect("the pass encoded its stage");
        assert!(pass.intact() && slot != named.slot, "{slot}");
        drop(pass);

        let (_, set) = tenure.parts().unwrap();
        assert_eq!(
            (set.slots(), set.quarantined()),
            (vec![named.slot], &[slot][..])
        );
        assert_eq!(tenure.record(), Some(&record));
    });
}

/// A span under the pass, with fills and gets in it while the pass waits for the pace of its first unit write: each acknowledged fill is recorded in the log, each get hits, and the pass stays in flight and unreleased, so the span's sum in flight is its length and its released sum is nothing. The pass takes its transitions in the order of a tenure's duties, its unit writes one pace apart, so the units outlast the span; with its pacing ended it runs to its end intact.
#[test]
fn the_pass_stays_in_flight_through_a_span_whose_fills_are_recorded() {
    let plan = planned(24);
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let outlast_us = 2_000_000;
        let (volume, set) = tenure.parts().unwrap();
        let pass = RefCell::new(Pass::new(volume, set, plan.layout, outlast_us).unwrap());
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

        let begin_us = now.get();
        pass.borrow_mut().start(begin_us).unwrap();
        pass.borrow_mut().open(begin_us);
        let mut turns = vec![pass.borrow().turn()];
        let seen = |turns: &mut Vec<Turn>| {
            let turn = pass.borrow().turn();
            if turns.last() != Some(&turn) {
                turns.push(turn);
            }
        };
        stepped(&mut ops, &now, || {
            seen(&mut turns);
            pass.borrow().turn() == Turn::Unit(Unit::Write(0))
        });
        let mut records = 2;
        for key in (2..12).map(|at| 2 * at) {
            now.set(now.get() + STEP_US);
            assert_eq!(sent(&mut ops, &[fill(key, 1)]), [Outcome::Acked], "{key}");
            records += 1;
            assert_eq!(ops.logged().map(|log| log.records), Some(records), "{key}");
            assert_eq!(sent(&mut ops, &[get(key)]), [Outcome::Hit], "{key}");
            assert_eq!(pass.borrow().word(), Word::InFlight, "{key}");
        }
        stepped(&mut ops, &now, || {
            seen(&mut turns);
            now.get() >= begin_us + outlast_us
        });
        let end_us = now.get();
        let flown = Flight {
            in_flight_us: end_us - begin_us,
            released_us: 0,
        };
        assert_eq!(pass.borrow_mut().close(end_us), flown);
        let units = pass.borrow().units();
        assert!(units >= 2, "premise: a header unit and a row unit: {units}");
        assert_eq!(pass.borrow().pace_us(), pace_us(outlast_us, units));
        assert!(!pass.borrow().ended(), "the units outlast the span");

        pass.borrow_mut().unpace();
        stepped(&mut ops, &now, || {
            seen(&mut turns);
            pass.borrow().ended()
        });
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
            Some(STEP_US),
            "from the encode's step to the next"
        );
    });
}

/// A pass that starts while the log's open block holds a record seals that block short, which the plan's count of full blocks does not hold: the plan holds one block more. Behind a start over an open block of one record, the fills of every other key of the plan's count are acknowledged, none is refused for want of a journal block, and the log seals no more blocks than the plan's journal holds.
#[test]
fn a_pass_that_starts_over_an_open_block_seals_it_short_inside_the_plan() {
    const KEYS: u64 = 120;
    let plan = planned(KEYS);
    let counted = blocks(&plan.shape, KEYS).unwrap();
    assert!(plan.journal() > counted, "premise: a block for the pass");
    over(&plan, |rig, tenure| {
        let now = Cell::new(FIRST_US);
        let (volume, set) = tenure.parts().unwrap();
        let pass = RefCell::new(Pass::new(volume, set, plan.layout, 1).unwrap());
        let mut paced = Paced {
            rig,
            pass: &pass,
            read_us: &now,
        };
        let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
        assert_eq!(sent(&mut ops, &[fill(0, 1)]), [Outcome::Acked]);
        let open = ops.logged().unwrap();
        assert_eq!((open.records, open.sealed), (1, 0));
        pass.borrow_mut().start(now.get()).unwrap();
        let short = ops.logged().unwrap();
        assert_eq!((short.records, short.sealed), (1, 1), "sealed at the start");

        for key in (1..KEYS).map(|at| 2 * at) {
            assert_eq!(sent(&mut ops, &[fill(key, 1)]), [Outcome::Acked], "{key}");
        }
        stepped(&mut ops, &now, || pass.borrow().ended());
        let log = until(&mut ops, |log| log.written == log.sealed);
        assert_eq!(log.records, KEYS);
        assert!(log.sealed <= counted + 1, "{log:?} of {counted} and one");
        assert!(pass.borrow().intact());
    });
}

/// A unit command that the device fails, and a unit that reads back other bytes than the stage holds, each end the pass early at that unit, with no proof taken and the stage's slot quarantined in the tenure's set. A fill behind the early end is acknowledged and recorded.
#[test]
fn a_failed_unit_command_and_an_unequal_read_back_each_end_the_pass_early() {
    let rows = [
        (
            Unit::Written(1),
            Fault::Status(DeviceStatus::Kernel(-5)),
            "capture-unit 1: Failed",
        ),
        (
            Unit::Reading(1),
            Fault::CorruptSuccess,
            "capture-unit 1: read back other bytes",
        ),
    ];
    for (at, fault, why) in rows {
        let plan = planned(8);
        over(&plan, |rig, tenure| {
            let control = rig.control().expect("the tenure's driver").clone();
            let now = Cell::new(FIRST_US);
            let (volume, set) = tenure.parts().unwrap();
            let pass = RefCell::new(Pass::new(volume, set, plan.layout, 1).unwrap());
            let mut paced = Paced {
                rig,
                pass: &pass,
                read_us: &now,
            };
            let mut ops = Journaled::over(&mut paced, volume, SEED, &plan.shape.classes).unwrap();
            let load = [fill(0, 1), fill(2, 1)];
            assert_eq!(sent(&mut ops, &load), [Outcome::Acked; 2]);
            pass.borrow_mut().start(now.get()).unwrap();
            let (mut faulted, mut turns) = (0, Vec::new());
            stepped(&mut ops, &now, || {
                let turn = pass.borrow().turn();
                if turn == Turn::Unit(at) {
                    for token in control.ready(Stage::Execute) {
                        control.fault(token, fault);
                        faulted += 1;
                    }
                }
                if turns.last() != Some(&turn) {
                    turns.push(turn);
                }
                turn == Turn::Ended
            });
            assert_eq!(faulted, 1, "premise: the unit's one command: {why}");
            assert!(!turns.contains(&Turn::Prove), "{why}: {turns:?}");
            assert_eq!(
                turns[turns.len() - 2..],
                [Turn::Finish, Turn::Ended],
                "{why}"
            );
            assert_eq!(sent(&mut ops, &[fill(4, 1)]), [Outcome::Acked], "{why}");
            assert_eq!(ops.logged().map(|log| log.records), Some(3), "{why}");
            drop(ops);
            let pass = pass.into_inner();
            let cut = pass.ended_early().map(|cut| cut.what.as_str());
            assert!(cut.is_some_and(|cut| cut.starts_with(why)), "{cut:?}");
            assert!(!pass.intact() && pass.word() == Word::Out, "{why}");
            let slot = pass.slot();
            drop(pass);
            let (_, set) = tenure.parts().unwrap();
            assert_eq!(
                Some(set.quarantined()),
                slot.as_ref().map(std::slice::from_ref)
            );
        });
    }
}
