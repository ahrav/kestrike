use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::cell::binding::{OwnerTurn, owner_turn};
use super::cell::ops::{Claimed, Class, Local, Op, Ops, Outcome, Request, Unbegun};
use super::cell::owner::{ENGINE_BUDGET, Storages, open, stop};
use super::cell::owner_tests::{Scratch, shape};
use super::cell::phases::{End, Peer, Plan, Step};
use super::cell::phases_tests::{FIRST_US, form};
use super::cell::sim::Sim;
use super::cell::tools::sha256_of;
use super::input::Fills;
use super::ops::{Counted, Ended, Reporting};
use super::plan::{marked, planned};
use super::rig::{Composed, substitute};
use super::rig_tests::member;
use super::run::{Given, Ran, five_phases, gated};
use super::run_tests::{
    FULL_RATE, FULL_SEED, STEP_US, full_plan, full_tape, full_workload, phased, ruled,
};
use super::tape::Taped;
use super::turn::{Shipped, named, stated};
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::Rig;
use crate::storage::{BeginError, FillReserveError, Storage, WorkBudget};

const TURN: OwnerTurn = OwnerTurn {
    maintain: 1,
    rest_us: 1_000,
    puts: 2,
    run_waiters: 2,
    run_wait_us: 5_000,
    requests: 4,
};

const CLASSES: [Class; 1] = [Class {
    metadata: 8,
    body: 64,
}];

#[derive(Clone, Copy)]
enum Play {
    Now(Outcome),
    Later(u32, Outcome),
    Kept,
    /// The start finds every fill record held.
    Recordless,
}

/// `Played` answers each start of a key from the key's script, in order, and a start past the script stays in flight for one settle and ends acknowledged. A kept claim waits until its key's script gives `Later`, and then begins.
#[derive(Default)]
struct Played {
    plays: HashMap<u64, VecDeque<Play>>,
    flights: Vec<(u64, u32, Outcome)>,
    kept: Vec<(u64, u64)>,
    unbegun: Option<Unbegun>,
    log: Vec<String>,
    /// What `worked` answers: work of a get, and work of a fill.
    worked: [bool; 2],
}

impl Played {
    fn over(plays: &[(u64, &[Play])]) -> Self {
        Self {
            plays: (plays.iter())
                .map(|&(key, plays)| (key, plays.iter().copied().collect()))
                .collect(),
            ..Self::default()
        }
    }

    fn next(&mut self, key: u64) -> Play {
        let scripted = self.plays.get_mut(&key).and_then(VecDeque::pop_front);
        scripted.unwrap_or(Play::Later(1, Outcome::Acked))
    }
}

impl Ops for Played {
    fn start(&mut self, id: u64, request: Request) -> Option<Outcome> {
        self.log.push(format!("start {}", request.key));
        match self.next(request.key) {
            Play::Now(outcome) => Some(outcome),
            Play::Later(settles, outcome) => {
                self.flights.push((id, settles, outcome));
                None
            }
            Play::Kept => {
                self.kept.push((id, request.key));
                self.unbegun = Some(Unbegun::Kept(FillReserveError::PayloadFull));
                Some(Outcome::Refused)
            }
            Play::Recordless => {
                self.unbegun = Some(Unbegun::Begin(BeginError::FillSlotsFull));
                Some(Outcome::Refused)
            }
        }
    }

    fn settle(&mut self, ended: &mut Vec<(u64, Outcome)>) {
        for flight in &mut self.flights {
            flight.1 -= 1;
        }
        let due = |&(id, left, outcome): &(u64, u32, Outcome)| (left == 0).then_some((id, outcome));
        ended.extend(self.flights.iter().filter_map(due));
        self.flights.retain(|&(_, left, _)| left > 0);
    }

    fn worked(&mut self) -> [bool; 2] {
        self.worked
    }
}

impl Reporting for Played {
    fn writes_failed(&self) -> u64 {
        0
    }

    fn unbegun(&mut self) -> Option<Unbegun> {
        self.unbegun.take()
    }

    fn claim(&mut self, id: u64) -> Option<Claimed> {
        let at = self.kept.iter().position(|&(kept, _)| kept == id)?;
        let key = self.kept[at].1;
        self.log.push(format!("claim {key}"));
        match self.next(key) {
            Play::Later(settles, outcome) => {
                self.kept.remove(at);
                self.flights.push((id, settles, outcome));
                Some(Claimed::Begun)
            }
            _ => Some(Claimed::Waits(FillReserveError::PayloadFull)),
        }
    }

    fn unclaim(&mut self, id: u64) {
        let key = self.kept.iter().find(|&&(kept, _)| kept == id);
        self.log
            .push(format!("unclaim {}", key.map_or(0, |kept| kept.1)));
        self.kept.retain(|&(kept, _)| kept != id);
    }
}

fn idle(turn: Option<&OwnerTurn>) -> &'static Storage<TestPlatform> {
    let marks = (member(ENGINE_BUDGET).retired_units, 0);
    substitute(&shape(), false, marks, (turn, None)).unwrap()
}

fn request(op: Op, key: u64) -> Request {
    Request {
        op,
        key,
        version: 1,
        class: 0,
    }
}

struct Driven<'c, 's> {
    ops: Counted<'c, 's, Played>,
    now: &'c Cell<u64>,
    ids: u64,
    ended: Vec<(u64, Outcome)>,
    calls: Vec<u64>,
}

impl Driven<'_, '_> {
    fn made(&self) -> u64 {
        let maintained = self.ops.tally.maintained.values();
        maintained.map(|&(calls, _)| calls).sum()
    }

    /// `turn` polls and settles once at `at_us`, and starts `starts` between the two.
    fn turn(&mut self, at_us: u64, starts: &[Request]) -> Vec<Option<Outcome>> {
        self.now.set(at_us);
        let before = self.made();
        self.ops.turn(at_us);
        self.ops.poll();
        if self.made() > before {
            self.calls.push(at_us);
        }
        let started = starts.iter().map(|&request| {
            self.ids += 1;
            self.ops.start(self.ids, request)
        });
        let started = started.collect();
        self.ops.settle(&mut self.ended);
        started
    }
}

fn driven(turn: Option<OwnerTurn>, plays: &[(u64, &[Play])], history: impl FnOnce(&mut Driven)) {
    driven_lagging(turn, plays, 0, history);
}

/// [`driven`] under a clock whose first reading of a turn is the turn's time and whose later readings of that turn stand `lag_us` behind it.
fn driven_lagging(
    turn: Option<OwnerTurn>,
    plays: &[(u64, &[Play])],
    lag_us: u64,
    history: impl FnOnce(&mut Driven),
) {
    let storage = idle(turn.as_ref());
    let now = Cell::new(0u64);
    let read = Cell::new(None);
    let mut clock = || {
        let first = read.replace(Some(now.get())) != Some(now.get());
        Some(now.get() + if first { 0 } else { lag_us })
    };
    let ended = Ended::default();
    let of = (storage, CLASSES.as_slice(), u64::MAX);
    let ops = Counted::over(Played::over(plays), of, &mut clock, &ended, false).unwrap();
    let mut driven = Driven {
        ops: ops.under(turn),
        now: &now,
        ids: 0,
        ended: Vec::new(),
        calls: Vec::new(),
    };
    history(&mut driven);
}

/// The storage of these cases holds no object and takes no operation: its first maintenance call reports more work and each later call none. A stage that calls in each turn calls at 300. A stage that rests behind each call makes its second call at 1,100. A rest that always runs out makes its fourth call at 2,200.
#[test]
fn the_planned_stage_calls_again_behind_work_left_rests_behind_none_and_ends_its_rest_at_an_ended_fill_and_an_invalidation()
 {
    let fill = request(Op::Fill, 1);
    let invalidation = request(Op::Invalidate, 2);
    let plays: [(u64, &[Play]); 1] = [(2, &[Play::Now(Outcome::Acked)])];
    let history = |driven: &mut Driven| {
        for at_us in [0, 100, 200, 300, 1_199, 1_200] {
            driven.turn(at_us, &[]);
        }
        assert_eq!(driven.turn(1_300, &[fill]), [None]);
        assert_eq!(
            driven.ended,
            [(1, Outcome::Acked)],
            "the fill ends at 1,300"
        );
        driven.turn(1_400, &[]);
        assert_eq!(driven.turn(1_500, &[invalidation]), [Some(Outcome::Acked)]);
        driven.turn(1_600, &[]);
        driven.turn(1_700, &[]);
    };
    driven(Some(TURN), &plays, |driven| {
        history(driven);
        assert_eq!(driven.calls, [100, 200, 1_200, 1_400, 1_600]);
    });
    driven(None, &plays, |driven| {
        history(driven);
        let each = [
            100, 200, 300, 1_199, 1_200, 1_300, 1_400, 1_500, 1_600, 1_700,
        ];
        assert_eq!(driven.calls, each, "the cell's stage calls in each turn");
        assert_eq!(driven.ops.tally.waits, None);
    });
}

/// A loop that refuses at once ends the fill refused at 300. A wait that leaves the rest standing makes its third call at 1,200.
#[test]
fn a_fill_with_no_free_run_waits_ends_the_rest_and_is_acknowledged_behind_the_next_call_with_one_wait_and_no_refusal()
 {
    let plays: [(u64, &[Play]); 1] = [(1, &[Play::Kept])];
    driven(Some(TURN), &plays, |driven| {
        for at_us in [0, 100, 200] {
            driven.turn(at_us, &[]);
        }
        assert_eq!(driven.turn(300, &[request(Op::Fill, 1)]), [None]);
        assert_eq!((driven.ops.tally.waits, driven.ended.len()), (Some(1), 0));
        driven.turn(400, &[]);
        assert_eq!(driven.calls, [100, 200, 400]);
        assert_eq!(driven.ended, [(1, Outcome::Acked)]);
        let tally = &driven.ops.tally;
        assert_eq!((tally.waits, tally.refused.len()), (Some(1), 0));
        assert_eq!(tally.ended[1], [0, 0, 1, 0, 0, 0], "one fill, acknowledged");
        assert_eq!(driven.ops.ops.log, ["start 1", "claim 1"]);
    });
}

/// The wait begins in the turn of 300 and lasts 5,000 us: 49 turns claim again, from 400 to 5,200 by hundreds, and the turn of 5,300 ends the fill. A wait without end gives no outcome there. With two PUTs, a loop without the bound starts key 5.
#[test]
fn a_wait_ends_refused_under_its_own_cause_at_the_plan_s_run_wait_and_a_fill_past_the_plan_s_puts_is_not_started()
 {
    let waits: [Play; 60] = [Play::Kept; 60];
    let later: [Play; 1] = [Play::Later(2, Outcome::Acked)];
    let plays: [(u64, &[Play]); 3] = [(1, &waits), (3, &later), (4, &later)];
    driven(Some(TURN), &plays, |driven| {
        driven.turn(200, &[]);
        driven.turn(300, &[request(Op::Fill, 1)]);
        for at_us in (400..5_300).step_by(100) {
            driven.turn(at_us, &[]);
            assert_eq!(driven.ended, [], "{at_us}");
        }
        assert_eq!(driven.ops.tally.waits, Some(50));
        driven.turn(5_300, &[]);
        assert_eq!(driven.ended, [(1, Outcome::Refused)]);
        let tally = &driven.ops.tally;
        let causes: Vec<(&str, u64)> = (tally.refused.iter())
            .map(|(cause, &times)| (cause.as_str(), times))
            .collect();
        assert_eq!((tally.waits, causes), (Some(50), vec![("run wait", 1)]));
        assert_eq!(driven.ops.ops.log.last().unwrap(), "unclaim 1");

        let fills = [3, 4, 5].map(|key| request(Op::Fill, key));
        let started = driven.turn(5_400, &fills);
        assert_eq!(started, [None, None, Some(Outcome::Refused)]);
        let log = &driven.ops.ops.log;
        assert_eq!(log[log.len() - 2..], ["start 3", "start 4"]);
        assert_eq!(driven.ops.tally.refused.get("puts"), Some(&1));
        driven.turn(5_500, &[]);
        assert_eq!(driven.ended.len(), 3, "keys 3 and 4 end");
        assert_eq!(driven.turn(5_600, &[request(Op::Fill, 6)]), [None]);
        assert_eq!(driven.ops.tally.refused.get("puts"), Some(&1));
    });
}

/// The wait begins in the turn of 300 and ends at 5,300. The stage rests 1,000 us behind a call that found no more work, so its calls fall at 400, 1,400 and on to 4,400, and the reading behind each call stands 900 us past the one that started its turn: 5,300 in the turn of 4,400. The owner judges a wait by the reading that started the turn, so the fill claims again at 4,400 and ends refused in the turn of 5,300. A loop that judges by the reading behind the call ends the fill in the turn of 4,400.
#[test]
fn a_wait_s_end_is_judged_by_the_reading_that_started_its_turn_and_not_by_the_one_behind_the_call()
{
    let waits: [Play; 60] = [Play::Kept; 60];
    let plays: [(u64, &[Play]); 1] = [(1, &waits)];
    driven_lagging(Some(TURN), &plays, 900, |driven| {
        driven.turn(200, &[]);
        driven.turn(300, &[request(Op::Fill, 1)]);
        for at_us in (400..5_300).step_by(100) {
            driven.turn(at_us, &[]);
            assert_eq!(driven.ended, [], "{at_us}");
        }
        assert_eq!(driven.calls, [300, 400, 1_400, 2_400, 3_400, 4_400]);
        driven.turn(5_300, &[]);
        assert_eq!(driven.ended, [(1, Outcome::Refused)]);
        assert_eq!(driven.ops.tally.refused.get("run wait"), Some(&1));
    });
}

#[test]
fn a_maintenance_call_s_work_counts_in_one_turn_also_where_a_fill_was_at_work_in_that_turn() {
    driven(Some(TURN), &[], |driven| {
        driven.ops.maintained = true;
        driven.ops.ops.worked = [false, true];
        assert_eq!(driven.ops.worked(), [false, true], "the turn of the call");
        driven.ops.ops.worked = [false, false];
        assert_eq!(driven.ops.worked(), [false, false], "the turn behind it");
        driven.ops.maintained = true;
        assert_eq!(driven.ops.worked(), [false, true], "a call's work alone");
        assert_eq!(driven.ops.worked(), [false, false]);
        driven.ops.ops.worked = [true, false];
        assert_eq!(
            driven.ops.worked(),
            [true, false],
            "a get's work stays a get's"
        );
    });
}

#[test]
fn a_start_in_a_resting_turn_that_finds_every_fill_record_held_ends_the_rest_and_begins_behind_the_next_turn_s_call()
 {
    let plays: [(u64, &[Play]); 1] = [(1, &[Play::Recordless])];
    driven(Some(TURN), &plays, |driven| {
        for at_us in [200, 300, 400] {
            driven.turn(at_us, &[]);
        }
        assert_eq!(driven.calls, [300, 400], "premise: the turn rests from 400");
        assert_eq!(driven.turn(500, &[request(Op::Fill, 1)]), [None]);
        assert_eq!(
            driven.calls,
            [300, 400],
            "premise: the start stands in a resting turn"
        );
        driven.turn(600, &[]);
        assert_eq!(driven.ops.ops.log, ["start 1", "start 1"]);
        assert_eq!(
            driven.calls,
            [300, 400, 600],
            "the call ahead of the start again"
        );
        driven.turn(700, &[]);
        assert_eq!(driven.ended, [(1, Outcome::Acked)]);
        assert_eq!(driven.ops.tally.record_waits, Some(1));
    });
    driven(Some(TURN), &[], |driven| {
        for at_us in (200..=1_400).step_by(100) {
            driven.turn(at_us, &[]);
        }
        assert_eq!(
            driven.calls,
            [300, 400, 1_400],
            "with no start the turn rests its rest_us"
        );
    });
}

/// A fill's record returns at a maintenance call, and the loop offers an ended fill's place again ahead of that call, so a start can find every fill record held. Under the planned turn such a fill stays in flight, starts again behind the next turn's stage and is acknowledged, with one record wait and no refusal. A loop that hands the storage's answer on ends the fill refused in the turn of its start, as the cell's turn does.
#[test]
fn a_fill_whose_start_finds_every_fill_record_held_starts_again_in_the_next_turn_and_counts_one_record_wait()
 {
    let plays: [(u64, &[Play]); 1] = [(1, &[Play::Recordless])];
    driven(Some(TURN), &plays, |driven| {
        driven.turn(200, &[]);
        assert_eq!(driven.turn(300, &[request(Op::Fill, 1)]), [None]);
        let tally = &driven.ops.tally;
        assert_eq!((tally.record_waits, tally.waits), (Some(1), Some(0)));
        assert_eq!(driven.ended, [], "no outcome in the turn of the start");
        driven.turn(400, &[]);
        assert_eq!(driven.ops.ops.log, ["start 1", "start 1"]);
        driven.turn(500, &[]);
        assert_eq!(driven.ended, [(1, Outcome::Acked)]);
        let tally = &driven.ops.tally;
        assert_eq!((tally.record_waits, tally.refused.len()), (Some(1), 0));
        assert_eq!(tally.issued[1], 1, "one fill issued, started twice");
        assert_eq!(tally.ended[1], [0, 0, 1, 0, 0, 0], "one fill, acknowledged");
    });
    driven(None, &plays, |driven| {
        driven.turn(200, &[]);
        let started = driven.turn(300, &[request(Op::Fill, 1)]);
        assert_eq!(started, [Some(Outcome::Refused)], "the cell's turn");
        assert_eq!(driven.ops.tally.record_waits, None);
    });
}

/// While a fill waits for a fill record it holds one of the plan's PUTs: with two PUTs, one such fill and one fill in flight, a third fill is not started. A bound that left the waiting fill out starts key 3.
#[test]
fn a_fill_that_waits_for_a_fill_record_counts_among_the_plan_s_puts() {
    let held: [Play; 3] = [Play::Recordless; 3];
    let later: [Play; 1] = [Play::Later(5, Outcome::Acked)];
    let plays: [(u64, &[Play]); 2] = [(1, &held), (2, &later)];
    driven(Some(TURN), &plays, |driven| {
        driven.turn(200, &[]);
        let fills = [1, 2, 3].map(|key| request(Op::Fill, key));
        let started = driven.turn(300, &fills);
        assert_eq!(started, [None, None, Some(Outcome::Refused)]);
        assert_eq!(driven.ops.tally.refused.get("puts"), Some(&1));
        assert_eq!(driven.ops.ops.log, ["start 1", "start 2"]);
    });
}

/// The owner places an object of several extents one extent at a time, and the cell's claim waits for one run of the whole object, so the planned turn takes a workload whose largest object is of one extent and refuses another by name. The full workload's largest body, 241,011 bytes, lies under one extent's 262,144; a body of 300,000 takes two. A check that left the rule out takes both.
#[test]
fn the_planned_turn_refuses_by_name_a_workload_whose_largest_object_takes_more_than_one_extent() {
    let (_, mut plan) = full_plan(600, 531, 8);
    let turn = OwnerTurn {
        puts: 4,
        run_waiters: 4,
        requests: 12,
        ..TURN
    };
    assert!(super::turn::marked(&plan, turn, 0).is_ok());
    let largest = plan.shape.classes.iter_mut().max_by_key(|class| class.body);
    largest.expect("a class").body = 300_000;
    let refused = super::turn::marked(&plan, turn, 0).unwrap_err();
    let named = "KESTRIKE_CELL_TURN: plan: cell for a workload whose largest object takes more than one extent";
    assert!(refused.starts_with(named), "{refused}");
}

#[test]
fn a_wait_that_begins_in_a_phase_s_first_turn_ends_its_run_wait_behind_that_turn_s_reading() {
    let waits: [Play; 60] = [Play::Kept; 60];
    let plays: [(u64, &[Play]); 1] = [(1, &waits)];
    driven(Some(TURN), &plays, |driven| {
        assert_eq!(driven.turn(300, &[request(Op::Fill, 1)]), [None]);
        for at_us in (400..5_300).step_by(100) {
            driven.turn(at_us, &[]);
            assert_eq!(driven.ended, [], "{at_us}: the wait began at 300");
        }
        driven.turn(5_300, &[]);
        assert_eq!(driven.ended, [(1, Outcome::Refused)]);
        assert_eq!(driven.ops.tally.refused.get("run wait"), Some(&1));
    });
}

#[test]
fn a_later_waiter_makes_no_claim_once_the_first_has_waited_half_its_run_wait_and_claims_ahead_of_that()
 {
    let waits: [Play; 60] = [Play::Kept; 60];
    let second: [Play; 2] = [Play::Kept, Play::Later(1, Outcome::Acked)];
    let plays: [(u64, &[Play]); 2] = [(1, &waits), (2, &second)];
    let claims = |driven: &Driven, key: u64| {
        let claim = format!("claim {key}");
        driven
            .ops
            .ops
            .log
            .iter()
            .filter(|line| **line == claim)
            .count()
    };
    driven(Some(TURN), &plays, |driven| {
        driven.turn(200, &[]);
        driven.turn(300, &[request(Op::Fill, 1)]);
        for at_us in (400..2_900).step_by(100) {
            driven.turn(at_us, &[]);
        }
        assert_eq!(driven.turn(2_900, &[request(Op::Fill, 2)]), [None]);
        for at_us in (3_000..5_300).step_by(100) {
            driven.turn(at_us, &[]);
            assert_eq!(
                claims(driven, 2),
                0,
                "{at_us}: key 1 has waited 2,600 us or more"
            );
            assert_eq!(driven.ended, [], "{at_us}");
        }
        driven.turn(5_300, &[]);
        assert_eq!(driven.ended[0], (1, Outcome::Refused));
        assert_eq!(
            claims(driven, 2),
            1,
            "key 2 is the first waiter left in the pass of key 1's end"
        );
        driven.turn(5_400, &[]);
        assert_eq!(driven.ended.last(), Some(&(2, Outcome::Acked)));
    });
    driven(Some(TURN), &plays, |driven| {
        driven.turn(200, &[]);
        driven.turn(300, &[request(Op::Fill, 1)]);
        driven.turn(400, &[request(Op::Fill, 2)]);
        driven.turn(500, &[]);
        assert_eq!(claims(driven, 2), 1, "key 1 has waited 200 us");
        driven.turn(600, &[]);
        assert_eq!(driven.ended, [(2, Outcome::Acked)]);
    });
}

#[test]
fn the_first_waiter_holds_from_half_its_run_wait_and_not_while_the_window_rests() {
    let mut shipped = Shipped::over(TURN, idle(Some(&TURN)), 0);
    let until_us = 300 + TURN.run_wait_us;
    assert!(shipped.due(2_700));
    assert!(!shipped.holds(until_us), "2,400 us of 5,000");
    shipped.due(2_800);
    assert!(shipped.holds(until_us), "2,500 us of 5,000");
    shipped.window_rests(true);
    assert!(!shipped.holds(until_us), "no run is being made");
    shipped.window_rests(false);
    assert!(shipped.holds(until_us));
}

super::cell::binding::head_form! {
#[test]
fn the_record_s_turn_states_the_watermarks_of_the_plan_that_the_tape_sized_and_none_ahead_of_it() {
    let turn = OwnerTurn {
        puts: 4,
        run_waiters: 4,
        requests: 12,
        ..TURN
    };
    let (_, plan) = full_plan(600, 531, 8);
    let keyed = |keys: u64| {
        let mut sized = plan.clone();
        sized.shape.keys = keys;
        super::turn::marked(&sized, turn, 0).unwrap()
    };
    let (checked, attached) = (keyed(2_046), keyed(2_047));
    let marks = |stated: &Value| stated["watermarks"]["min_free_slots"].clone();
    assert_eq!(
        (marks(&checked.1), marks(&attached.1)),
        (json!(1), json!(2)),
        "one key of the tape moves the storage to 2,048 slots"
    );
    let held = super::turn::held(Some(&checked), Some(attached.clone()));
    assert_eq!(held, Some(attached), "the plan that the tenures attach");
    let (_, unattached) = super::turn::held(Some(&checked), None).expect("the checked turn");
    assert_eq!(unattached["watermarks"], Value::Null);
    assert_eq!(unattached["puts"], checked.1["puts"]);
    assert_eq!(super::turn::held(None, None), None);
}
}

fn largest_units() -> u64 {
    let (_, config, _) = shape().plan(false).unwrap();
    config.largest_geometry().total_units()
}

/// The cell's own watermarks hold `apart_units` at 2^64 - 1, no `read_units` and no spare right, and their retired allowance is the member's.
#[test]
fn the_planned_watermarks_are_the_plan_s_for_the_shape_s_keys_the_turn_s_puts_and_its_request_slots()
 {
    let shape = shape();
    let (_, bare, _) = shape.plan(false).unwrap();
    let (largest, reserve) = (largest_units(), bare.volume().reserve_units);
    let (puts, requests) = (u64::from(TURN.puts), u64::from(TURN.requests));
    let retired = 2 * puts * largest + 1;
    let (made, stated) = planned(&shape, false, &TURN, 0).unwrap();
    let marks = json!({
        "low_units": reserve + puts * largest + retired,
        "min_free_slots": 1,
        "retired_units": retired,
        "apart_units": (requests + 1) * largest,
        "read_units": largest,
        "spare_rights": 1,
    });
    assert_eq!(stated, marks);
    assert_eq!(
        made.low_units,
        [bare.placeable_ceiling(), reserve + puts * largest + retired]
    );
    let own = member(ENGINE_BUDGET).retired_units;
    let under = |turn| marked(&shape, false, (own, 0), turn).unwrap().low_units[1];
    assert_eq!(under(Some(&TURN)), made.low_units[1]);
    assert_eq!(under(None), reserve + 2 * largest + own, "the member's own");
}

#[test]
fn the_word_reads_cell_where_it_is_unset_takes_plan_for_a_characterization_of_a_kind_the_host_plans_and_refuses_every_other_word()
 {
    let var = |word: Option<&'static str>| {
        move |name: &str| {
            assert_eq!(name, "KESTRIKE_CELL_TURN");
            word.map(std::ffi::OsString::from)
        }
    };
    let read = ("ebs", "characterization");
    assert_eq!(named(&var(None), read, None), Ok(None));
    assert_eq!(named(&var(Some("cell")), read, None), Ok(None));
    assert_eq!(stated(None, Some(true)), json!({"word": "cell"}));
    for other in ["", "Plan", "plan ", "shipped"] {
        let refused = named(&var(Some(other)), read, None).unwrap_err();
        assert!(refused.starts_with("KESTRIKE_CELL_TURN: "), "{refused}");
        assert!(refused.ends_with(": cell or plan"), "{refused}");
    }
    for class in ["candidate", "baseline", "noise"] {
        assert_eq!(named(&var(None), ("ebs", class), None), Ok(None), "{class}");
        let refused = named(&var(Some("plan")), ("ebs", class), None).unwrap_err();
        let sealed = "KESTRIKE_CELL_TURN: plan: cell beside the classes candidate, baseline and noise, whose runs give a sealed row its values, and a sealed row is read under the cell's turn";
        assert_eq!(refused, sealed, "{class}");
    }
    super::cell::binding::head_form! {
        let turn = named(&var(Some("plan")), read, None).unwrap().expect("the plan's turn");
        assert_eq!(Ok(Some(turn)), owner_turn("ebs", None));
        assert_eq!(
            (turn.maintain, turn.rest_us, turn.run_waiters, turn.requests),
            (1, 1_000, turn.puts, 8 + turn.puts),
            "an ebs volume with no stated rate: the least work, the owner's rest, a waiter for each PUT and a slot for each GET and PUT"
        );
        let refused = named(&var(Some("plan")), ("made-full", read.1), None).unwrap_err();
        assert!(refused.contains("the host plans no owner"), "{refused}");
        for kind in ["ebs", "nvme", "hdd"] {
            let turn = owner_turn(kind, None).unwrap().expect("the plan's turn");
            assert_eq!(
                turn.run_waiters, turn.puts,
                "{kind}: the loop bounds its fills in flight and admits each of them to wait"
            );
        }
    }
}

/// With a multiple of 4 a call of the harness's allowance takes 1,048,576 steps.
#[test]
fn a_planned_call_takes_the_storage_s_least_work_times_the_turn_s_multiple() {
    super::cell::binding::head_form! {
        let storage = idle(Some(&TURN));
        let least = storage.maintain_minimum();
        assert!(least > 0 && 4 * least < 1 << 20, "{least}");
        for multiple in [1, 4] {
            let turn = OwnerTurn { maintain: multiple, ..TURN };
            let work = Shipped::over(turn, storage, 0).work();
            assert_eq!(work.remaining(), multiple as usize * least);
        }
    }
}

fn drained<'a, R: Rig<'a>>(local: &mut Local<'_, '_, 'a, R>, ended: &mut Vec<(u64, Outcome)>) {
    for _ in 0..65_536 {
        if local.in_flight() == 0 {
            break;
        }
        local.step(ended);
    }
    assert_eq!(local.in_flight(), 0, "{ended:?}");
}

/// The shape's one shard holds two fill records, and a published fill keeps its record until a fill service. A replace retires the object it replaces, 2 units for 64 bytes of metadata and a body of 4,096, until a certification and a slot service return them. Operations that make those services themselves begin the third fill at once and leave no retired unit in both runs.
#[test]
fn under_the_planned_turn_a_fill_s_record_and_a_replaced_object_s_units_return_at_a_maintenance_call_alone()
 {
    for planned in [false, true] {
        let (shape, scratch) = (shape(), Scratch::new());
        let arena = shape.cell_arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &shape);
        let storages = Storages::default();
        let (record, tenure) = {
            let mut rig = Composed::over(&mut sim, &shape, member(ENGINE_BUDGET));
            rig.turn = Some(TURN);
            open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()))
        };
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let storage = tenure.volume().storage();
        let mut local = Local::new(&mut sim, &mut tenure, 6, &shape.classes).expect("a reader");
        local.planned = planned;
        let mut ended = Vec::new();
        for key in [1, 2] {
            assert_eq!(local.start(key, request(Op::Fill, key)), None, "{key}");
        }
        drained(&mut local, &mut ended);
        assert_eq!(ended, [(1, Outcome::Acked), (2, Outcome::Acked)]);
        let third = local.start(3, request(Op::Fill, 3));
        if planned {
            assert_eq!(third, Some(Outcome::Refused));
            let met = Unbegun::Begin(BeginError::FillSlotsFull);
            assert_eq!(local.unbegun.take(), Some(met));
            storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
            assert_eq!(local.start(3, request(Op::Fill, 3)), None);
        } else {
            assert_eq!(third, None);
        }
        drained(&mut local, &mut ended);
        assert_eq!(ended.last(), Some(&(3, Outcome::Acked)));
        storage.maintain(&mut WorkBudget::new(1 << 20)).unwrap();
        let replace = Request {
            version: 2,
            ..request(Op::Fill, 1)
        };
        assert_eq!(local.start(4, replace), None);
        drained(&mut local, &mut ended);
        for _ in 0..4 {
            local.step(&mut ended);
        }
        assert_eq!(ended.last(), Some(&(4, Outcome::Acked)));
        let retired = storage.domain_report().unwrap().retired_units;
        let replaced = if planned { 2 } else { 0 };
        assert_eq!(
            retired, replaced,
            "the units of the object the replace retired"
        );
        drop(local);
        stop(&mut sim, tenure).unwrap();
    }
}

fn run_under(turn: Option<OwnerTurn>, population: u64) -> (Plan, Ran) {
    let text = full_workload(population, 531, 8);
    let (composed, plan) = full_plan(population, 531, 8);
    let tape = Taped::read(&full_tape(&text, population), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn,
        member: Some(composed.member),
        fills: Fills::default(),
        end: End::Refill,
        pool: None,
        clocks: None,
    };
    let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    });
    (plan, ran)
}

fn count(value: &Value) -> u64 {
    value.as_u64().unwrap_or_else(|| panic!("a count: {value}"))
}

/// A load of 3,000 objects of four sizes passes the low mark of a volume of 64 MiB, so each later fill needs an eviction. The cell's loop holds 8 fills in flight.
#[test]
fn a_full_volume_s_load_under_the_planned_turn_acks_each_fill_behind_evictions_with_the_plan_s_puts_in_flight()
 {
    let turn = OwnerTurn {
        puts: 4,
        run_waiters: 4,
        requests: 12,
        ..TURN
    };
    let (_, cell) = run_under(None, 3_000);
    let load = phased(&cell, "load");
    assert!(load.get("waits").is_none(), "{load}");
    assert!(load.get("record_waits").is_none(), "{load}");
    let (sized, plan) = run_under(Some(turn), 3_000);
    assert_eq!(plan.cell.cut, None);
    let (_, stated) = super::turn::marked(&sized, turn, 0).unwrap();
    let settings = plan.settings.as_ref().expect("the run's settings");
    assert_eq!(
        settings["applied"], stated["watermarks"],
        "the settings state the plan's marks that the storage held"
    );
    assert_ne!(
        settings["applied"]["retired_units"], settings["retired_units"],
        "beside the member's own"
    );
    let own = cell.settings.as_ref().expect("the run's settings");
    assert!(own.get("applied").is_none(), "{own}");
    for phase in ["load", "refill"] {
        let line = phased(&plan, phase);
        assert_eq!(count(&line["ended"]["fill"]["acked"]), 3_000, "{line}");
        assert_eq!(line["refused"], json!({}), "{line}");
        assert!(count(&line["evicted"]) > 1_000, "{line}");
        assert!(line["waits"].is_u64(), "{line}");
        assert!(line["record_waits"].is_u64(), "{line}");
    }
    for phase in ["steady", "saturation", "restart"] {
        let line = phased(&plan, phase);
        let refused: u64 = ["get", "fill", "invalidate", "replace"]
            .iter()
            .map(|word| count(&line["ended"][word]["refused"]))
            .sum();
        let caused: u64 = (line["refused"].as_object().unwrap().values())
            .map(count)
            .sum();
        assert_eq!(refused, caused + count(&line["history"]), "{line}");
        assert_eq!(count(&line["restarted"]), 0, "{line}");
    }
    let samples = plan.cell.samples.text();
    let opening = "{\"phase\":\"load\",\"begin_us\"";
    let rows = (samples.lines()).skip_while(|line| !line.starts_with(opening));
    let rows: Vec<Vec<u64>> = (rows.skip(1).take_while(|line| line.starts_with('[')))
        .map(|line| {
            let times = line.trim_start_matches('[').split(',').take(3);
            times.map(|time| time.parse().unwrap()).collect()
        })
        .collect();
    assert_eq!(rows.len(), 3_000);
    let most = rows.iter().map(|row| {
        let open = |other: &&Vec<u64>| other[1] <= row[1] && row[1] < other[2];
        rows.iter().filter(open).count()
    });
    assert_eq!(most.max(), Some(4), "the load's fills in flight");
}

super::cell::binding::head_form! {
    /// The fills in flight at the start of each fill of `phase`, at most.
    fn most_in_flight(ran: &Ran, phase: &str) -> usize {
        let samples = ran.cell.samples.text();
        let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\"");
        let rows = (samples.lines()).skip_while(|line| !line.starts_with(&opening));
        let rows: Vec<Vec<u64>> = (rows.skip(1).take_while(|line| line.starts_with('[')))
            .map(|line| {
                let times = line.trim_start_matches('[').split(',').take(3);
                times.map(|time| time.parse().unwrap()).collect()
            })
            .collect();
        let most = rows.iter().map(|row| {
            let open = |other: &&Vec<u64>| other[1] <= row[1] && row[1] < other[2];
            rows.iter().filter(open).count()
        });
        most.max().unwrap_or(0)
    }

    /// A composed run of five phases over the simulated device of `ebs` at the rates of a volume of 256,000 operations and 4,194,304,000 bytes a second, with 128 requests in flight, under the planned turn and under authorities of the bounded tenancy's limits whose Report window ends behind the run. The turn is the plan's of those rates, so its PUTs are more than the 4 of the plan of no rate, and the load, a phase of fills alone, holds exactly that many at once: a turn planned with no rate holds 4. The attach runs the rated table of 192 and the product's shape check admits it. The rig's look reads the serving window each turn, so the run states `serving` with the tenancy's Report deadline and the count of ended Reports, which is 0 over a device that answers none.
    #[test]
    fn a_composed_run_at_stated_rates_takes_its_turn_and_its_attach_from_the_rated_plan_and_states_serving() {
        use std::rc::Rc;

        use super::cell::binding;
        use super::cell::clocked::Clocks;
        use super::cell::shape::Record;
        use super::input::Composed as File;
        use crate::storage::gate_fixture::{OwnerClock, Strategy, bounds_with, own};
        use crate::storage::volume_fixture::facts_for;
        use crate::storage::{AttachFacts, QueueGrant, ServingAuthority};
        fn facts(capacity: u64) -> Option<AttachFacts> {
            let (kind, shape) = crate::host::plan::planned_shape("ebs");
            let mut facts = facts_for(capacity, shape.buffer_bytes);
            facts.kind = kind;
            let (entries, commands, pairs) = (256, 192, 1);
            facts.identify.grant(QueueGrant { entries, commands, pairs });
            Some(facts)
        }
        let limits = binding::bounded_limits();
        let rates = Some((256_000, 4_194_304_000));
        let rated = binding::granted_by("ebs", rates, limits, crate::host::plan::Plan::of).unwrap();
        let turn = owner_turn("ebs", rated.as_ref()).unwrap().expect("the rated plan's turn");
        let unrated = owner_turn("ebs", None).unwrap().expect("the plan's turn");
        assert!(turn.puts > unrated.puts, "{} PUTs at the rates", turn.puts);
        let (population, gets) = (600, 128);
        assert!(turn.puts < gets, "the loop bounds its fills by the PUTs");
        let text = full_workload(population, 531, gets);
        let composed = File::parse(text.as_bytes()).unwrap();
        let mut plan = (composed.workload).plan("made-full-1", 256 << 20, 3_600_000_000);
        let record = Record::selected("ebs", rated.as_ref()).unwrap();
        plan.shape.record = record.map(|record| record.filling(turn.puts));
        let tape = Taped::read(&full_tape(&text, population), None).unwrap();
        let plan = composed.sized(&plan, &tape).unwrap();
        let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
        let mut rig = Sim::shaped(&arena, &plan.shape);
        rig.facts = Some(facts);
        let (mut now, serving) = (FIRST_US, Rc::new(Cell::new(FIRST_US)));
        let bounds = bounds_with(limits, u64::MAX / 4, 0);
        let authority = |attempts| {
            let session = binding::session_at(3, attempts);
            let (offset_us, error_us) = (0, 0);
            let strategy = Strategy::Honest { offset_us, error_us };
            let clock = Box::new(OwnerClock { strategy, now: Rc::clone(&serving) });
            let machine = crate::failover::serving::Machine::issued(bounds, &session, own());
            Ok(ServingAuthority::new(bounds, machine, clock, session))
        };
        rig.drawn = Some((2..12).map(authority).collect());
        let clocks = Clocks::scripted().rated(rated);
        let given = Given {
            plan: &plan,
            tape: &tape,
            turn: Some(turn),
            member: Some(composed.member),
            fills: Fills::default(),
            end: End::Refill,
            pool: None,
            clocks: Some(&clocks),
        };
        drop(binding::serving_member());
        let ran = five_phases(&mut rig, Scratch::new().path(), &given, || {
            now += STEP_US;
            serving.set(now);
            Some(now)
        });
        assert_eq!(ran.cell.cut, None);
        assert_eq!(clocks.selected(), Some(true));
        let (shape_run, shape_product) = clocks.compared().expect("both objects");
        assert_eq!(shape_run, shape_product);
        assert_eq!((&shape_run["table_depth"], &shape_run["open_writes"]), (&json!(192), &json!(turn.puts)));
        let load = phased(&ran, "load");
        assert_eq!(count(&load["ended"]["fill"]["acked"]), population, "{load}");
        assert_eq!(most_in_flight(&ran, "load"), turn.puts as usize, "the load's fills in flight");
        let served = binding::serving_member().expect("a look on the Report basis");
        assert_eq!(served["deadline_us"], 1_000_000, "{served}");
        assert_eq!(served["reports"]["ended"], 0, "{served}");
    }
}

/// A tape of the full workload whose `steady` rows are gets of the population's keys alone, from the first key up, and whose `saturation` rows name each key once, from the last key down.
fn hit_tape(workload: &str, population: u64) -> String {
    let class = |key: u64| SplitMix64::new(key ^ 0x5eed).next_u64() % 4;
    let digest = sha256_of(workload.as_bytes());
    let mut text = format!(
        "{{\"form\":1,\"kind\":\"made-full\",\"seed\":{FULL_SEED},\"workload_sha256\":\"{digest}\"}}\n"
    );
    text.push_str(&format!("{{\"section\":\"load\",\"rows\":{population}}}\n"));
    for key in 0..population {
        text.push_str(&format!("[null,\"fill\",{key},{},1]\n", class(key)));
    }
    let rows = FULL_RATE * 4;
    text.push_str(&format!(
        "{{\"section\":\"open\",\"rows\":{rows},\"rate\":{FULL_RATE}}}\n"
    ));
    for at in 0..rows {
        let (offset, key) = (at * 1_000_000 / FULL_RATE, at % population);
        text.push_str(&format!("[{offset},\"get\",{key},{},1]\n", class(key)));
    }
    text.push_str(&format!(
        "{{\"section\":\"saturation\",\"rows\":{population}}}\n"
    ));
    for key in (0..population).rev() {
        text.push_str(&format!("[null,\"get\",{key},{},1]\n", class(key)));
    }
    text
}

fn hits_under(
    turn: Option<OwnerTurn>,
    population: u64,
    (fills, tape): (Fills, fn(&str, u64) -> String),
) -> Ran {
    let text = full_workload(population, 531, 8);
    let (mut composed, plan) = full_plan(population, 531, 8);
    composed.spared(fills, 8).unwrap();
    let tape = Taped::read(&tape(&text, population), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let mut now = FIRST_US;
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn,
        member: Some(composed.member),
        fills,
        end: End::Saturation,
        pool: None,
        clocks: None,
    };
    five_phases(&mut rig, Scratch::new().path(), &given, || {
        now += STEP_US;
        Some(now)
    })
}

/// The keys of the population that no row of the tape's steady phase and no row of its saturation section names.
fn unnamed(tape: fn(&str, u64) -> String, population: u64) -> u64 {
    let text = full_workload(population, 531, 8);
    let tape = Taped::read(&tape(&text, population), None).unwrap();
    let mut named = vec![false; population as usize];
    for row in tape.open().iter().chain(tape.saturation()) {
        if let Some(named) = named.get_mut(row.request.key as usize) {
            *named = true;
        }
    }
    named.iter().filter(|&&named| !named).count() as u64
}

/// What the record states of the order of `fills-back`: the word of the order, the keys that no later row names, the evictions behind the phase and whether the order held.
fn laid(ran: &Ran) -> (String, u64, u64, String) {
    let stated = &ran
        .population
        .as_ref()
        .expect("a run under the planned turn")["fills_back"];
    let word = |member: &str| stated[member].as_str().expect("a word").to_owned();
    let keys = count(&stated["keys_no_later_row_names"]);
    (
        word("order"),
        keys,
        count(&stated["evicted_behind"]),
        word("holds"),
    )
}

/// The gets of `phase` in the samples, in the order of their ends, as key and whether the get hit.
fn gets(ran: &Ran, phase: &str) -> Vec<(u64, bool)> {
    let samples = ran.cell.samples.text();
    let opening = format!("{{\"phase\":\"{phase}\",");
    let rows = (samples.lines()).skip_while(|line| !line.starts_with(&opening));
    let rows = rows.skip(1).take_while(|line| line.starts_with('['));
    let fields = rows.map(|row| row.trim_matches(['[', ']']).split(',').collect::<Vec<_>>());
    let gets = fields.filter(|fields| fields[3] == "\"get\"");
    gets.map(|fields| (fields[4].parse().unwrap(), fields[6] == "\"hit\""))
        .collect()
}

fn ran_phases(ran: &Ran) -> Vec<&'static str> {
    ran.commands.iter().map(|(phase, _)| *phase).collect()
}

#[test]
fn a_phase_of_fills_with_a_fill_in_flight_for_each_of_the_plan_s_puts_over_a_volume_that_evicts_ends_no_fill_refused()
 {
    let turn = OwnerTurn {
        puts: 8,
        run_waiters: 8,
        requests: 16,
        ..TURN
    };
    let fills = Fills {
        load: true,
        reads: false,
        seconds: 3,
    };
    let ran = hits_under(Some(turn), 600, (fills, full_tape));
    assert_eq!(ran.cell.cut, None);
    let line = phased(&ran, "fills-load");
    let issued = count(&line["issued"]["fill"]);
    assert_eq!(count(&line["ended"]["fill"]["acked"]), issued, "{line}");
    assert!(count(&line["evicted"]) > 2_000, "the phase evicts: {line}");
    let waits = count(&line["record_waits"]);
    assert!(
        waits > 0,
        "premise: a start finds every fill record held: {line}"
    );
    assert_eq!(line["refused"], json!({}), "{line}");
    assert_eq!(count(&line["restarted"]), 0, "{line}");
}

/// The population is three quarters of the objects the volume of 64 MiB holds, and the load's phase of fills runs 3 seconds. The policy evicts first in, first out, so those fills of new keys evict the whole population. The control arms are the cell's turn and a tape whose steady phase fills, which run no `fills-back`.
#[test]
fn behind_the_load_s_phase_of_fills_the_planned_turn_fills_the_population_back_and_every_get_behind_it_hits()
 {
    let turn = OwnerTurn {
        puts: 4,
        run_waiters: 4,
        requests: 12,
        ..TURN
    };
    let room = ruled(531, 8);
    let population = room * 3 / 4;
    let fills = Fills {
        load: true,
        reads: false,
        seconds: 3,
    };
    let ran = hits_under(Some(turn), population, (fills, hit_tape));
    assert_eq!(ran.cell.cut, None);
    let phases = ["load", "fills-load", "fills-back", "steady", "saturation"];
    assert_eq!(ran_phases(&ran), phases);
    let fresh = phased(&ran, "fills-load");
    let acked = count(&fresh["ended"]["fill"]["acked"]);
    assert!(acked * 5 >= room * 8, "{acked} fills for {room} objects");
    let back = phased(&ran, "fills-back");
    assert_eq!(count(&back["issued"]["fill"]), population, "{back}");
    assert_eq!(count(&back["ended"]["fill"]["acked"]), population);
    assert_eq!(back["refused"], json!({}), "{back}");
    assert!(back["fill_bytes"].is_u64() && back["waits"].is_u64());
    assert_eq!((count(&back["open"]), count(&back["rows"])), (0, 0));
    assert!(count(&fresh["evicted"]) > 0 && count(&back["evicted"]) > 0);
    for phase in ["steady", "saturation"] {
        let line = phased(&ran, phase);
        let gets = count(&line["issued"]["get"]);
        assert!(gets > 0, "{line}");
        assert_eq!(count(&line["ended"]["get"]["hit"]), gets, "{line}");
        assert_eq!(count(&line["issued"]["fill"]), 0, "{line}");
    }
    assert_eq!(count(&phased(&ran, "saturation")["evicted"]), 0);
    let mut found = vec![false; population as usize];
    let samples = ran.cell.samples.text();
    for row in samples.lines().filter(|line| line.starts_with('[')) {
        let fields: Vec<&str> = row.trim_matches(['[', ']']).split(',').collect();
        if (fields[3], fields[6]) == ("\"get\"", "\"hit\"") {
            found[fields[4].parse::<usize>().unwrap()] = true;
        }
    }
    let unfound = found.iter().filter(|&&found| !found).count();
    assert_eq!(unfound, 0, "keys of {population} that no get found");
    let stated = ran.population.as_ref().expect("the record's population");
    assert_eq!(stated["objects"], population, "{stated}");
    for phase in phases {
        assert_eq!(stated["unmeant_misses"][phase], 0, "{phase} {stated}");
        assert_eq!(phased(&ran, phase)["unmeant_misses"], 0, "{phase}");
    }
    let evicted = count(&phased(&ran, "steady")["evicted"]);
    let order = "by the tape's last use".to_owned();
    assert_eq!(unnamed(hit_tape, population), 0, "the tape names each key");
    assert_eq!(
        laid(&ran),
        (order, 0, evicted, "could not hold".to_owned()),
        "no key stands in no row, so the record's word is that the order could not hold"
    );

    let cell = hits_under(None, population, (fills, hit_tape));
    assert_eq!(cell.cell.cut, None);
    assert_eq!(
        ran_phases(&cell),
        ["load", "fills-load", "steady", "saturation"]
    );
    let missed = |phase: &str| count(&phased(&cell, phase)["ended"]["get"]["miss"]);
    assert!(missed("steady") > 0 && missed("saturation") > 0);
    assert!(cell.population.is_none() && phased(&cell, "steady").get("unmeant_misses").is_none());
}

/// The misses of steady that the tape means, each get in the tape's order: a get of a new key, and a get of a key behind an invalidation of it with no get or replace of it between. The keys that steady's rows leave invalidated are returned with the count.
fn meant(tape: fn(&str, u64) -> String, population: u64) -> (u64, Vec<u64>) {
    let text = full_workload(population, 531, 8);
    let tape = Taped::read(&tape(&text, population), None).unwrap();
    let mut gone = std::collections::BTreeSet::new();
    let mut misses = 0;
    for row in tape.open() {
        let key = row.request.key;
        match row.request.op {
            Op::Invalidate => drop(gone.insert(key)),
            Op::Fill => drop(gone.remove(&key)),
            Op::Get => misses += u64::from(key >= population || gone.remove(&key)),
        }
    }
    (misses, gone.into_iter().collect())
}

/// A mix of four sizes on the full simulated volume, at the largest population the rule holds, under the planned turn. Behind the load's phase of fills `fills-back` runs for the mix and lays the population by the tape's last use: the keys that no row of steady or of the saturation's section names go first, and they are more than the objects that steady and the saturation evict. The misses of steady are then the ones the tape means, a get of a new key and a get behind an invalidation of its key, and the saturation misses only keys that steady's rows left invalidated. The phase lines and the record state no unmeant miss, and the record states the order, both counts and that the order held.
///
/// The second run asks no phase of fills, so the volume holds the population as the load laid it, in the tape's order of keys. The fills of steady then evict keys that later gets read: more than one get in a hundred of steady and of the saturation misses a key that the tape means held, which the phase lines count apart from the meant misses.
#[test]
fn fills_back_lays_a_mix_s_population_by_the_tape_s_last_use_and_the_load_s_order_loses_keys_the_tape_reads()
 {
    let turn = OwnerTurn {
        puts: 4,
        run_waiters: 4,
        requests: 12,
        ..TURN
    };
    let population = ruled(531, 8);
    let fills = Fills {
        load: true,
        reads: false,
        seconds: 3,
    };
    let ran = hits_under(Some(turn), population, (fills, full_tape));
    assert_eq!(ran.cell.cut, None);
    let phases = ["load", "fills-load", "fills-back", "steady", "saturation"];
    assert_eq!(ran_phases(&ran), phases);
    let back = phased(&ran, "fills-back");
    assert_eq!(count(&back["ended"]["fill"]["acked"]), population, "{back}");
    let (steady, saturation) = (phased(&ran, "steady"), phased(&ran, "saturation"));
    let (misses, invalidated) = meant(full_tape, population);
    assert!(misses > 0 && !invalidated.is_empty());
    assert_eq!(count(&steady["ended"]["get"]["miss"]), misses, "{steady}");
    let missed: Vec<u64> = (gets(&ran, "saturation").into_iter())
        .filter_map(|(key, hit)| (!hit).then_some(key))
        .collect();
    assert!(!missed.is_empty(), "{saturation}");
    assert!(
        missed.iter().all(|key| invalidated.contains(key)),
        "{missed:?}"
    );
    let stated = ran.population.as_ref().expect("the record's population");
    for (phase, line) in [("steady", &steady), ("saturation", &saturation)] {
        assert_eq!(line["unmeant_misses"], 0, "{line}");
        assert_eq!(stated["unmeant_misses"][phase], 0, "{stated}");
    }
    assert_eq!(
        stated["load_evicted"],
        phased(&ran, "load")["evicted"],
        "{stated}"
    );
    let evicted = count(&steady["evicted"]) + count(&saturation["evicted"]);
    let keys = unnamed(full_tape, population);
    assert!(
        evicted > 0 && keys > evicted,
        "{keys} keys, {evicted} evictions"
    );
    let order = "by the tape's last use".to_owned();
    assert_eq!(laid(&ran), (order, keys, evicted, "held".to_owned()));

    let loaded = hits_under(Some(turn), population, (Fills::default(), full_tape));
    assert_eq!(loaded.cell.cut, None);
    assert_eq!(ran_phases(&loaded), ["load", "steady", "saturation"]);
    let stated = loaded.population.as_ref().expect("the record's population");
    assert!(stated["fills_back"].is_null(), "{stated}");
    for phase in ["steady", "saturation"] {
        let line = phased(&loaded, phase);
        let (gets, unmeant) = (
            count(&line["issued"]["get"]),
            count(&line["unmeant_misses"]),
        );
        assert!(unmeant * 100 > gets, "{phase}: {unmeant} of {gets} gets");
        assert!(unmeant <= count(&line["ended"]["get"]["miss"]), "{line}");
        assert_eq!(stated["unmeant_misses"][phase], unmeant, "{stated}");
    }
}

#[derive(Debug, Clone)]
struct Stand {
    word: String,
    stood: u64,
    released: Option<u64>,
    behind: u64,
}

#[derive(Default)]
struct Stands {
    count: u64,
    words: [Vec<Stand>; 2],
    ended: [bool; 2],
}

impl Stands {
    fn next(&mut self) -> u64 {
        self.count += 1;
        self.count
    }
}

struct Stood {
    unit: usize,
    line: usize,
    stands: Arc<Mutex<Stands>>,
}

impl Peer for Stood {
    fn say(&mut self, line: Vec<u8>) {
        let mut stands = self.stands.lock().unwrap();
        let stood = stands.next();
        self.line = line.len();
        let word = String::from_utf8(line).unwrap().trim_end().to_owned();
        stands.words[self.unit].push(Stand {
            word,
            stood,
            released: None,
            behind: 0,
        });
    }

    fn look(&mut self, heard: usize) -> Option<usize> {
        let mut stands = self.stands.lock().unwrap();
        let other = 1 - self.unit;
        let behind = stands.words[other].len() < stands.words[self.unit].len();
        if behind && !stands.ended[other] {
            stands.words[self.unit].last_mut()?.behind += 1;
            drop(stands);
            std::thread::sleep(Duration::from_millis(1));
            return Some(0);
        }
        let released = stands.next();
        stands.words[self.unit].last_mut()?.released = Some(released);
        self.line.checked_sub(heard)
    }
}

const GATED: [&str; 5] = ["load", "fills-load", "fills-back", "steady", "saturation"];

fn gated_hits(
    unit: usize,
    stands: &Arc<Mutex<Stands>>,
    population: u64,
    fills: Fills,
) -> (Ran, Vec<(u64, u64)>) {
    let turn = OwnerTurn {
        puts: 4,
        run_waiters: 4,
        requests: 12,
        ..TURN
    };
    let text = full_workload(population, 531, 8);
    let (mut composed, plan) = full_plan(population, 531, 8);
    composed.spared(fills, 8).unwrap();
    let tape = Taped::read(&hit_tape(&text, population), None).unwrap();
    let plan = composed.sized(&plan, &tape).unwrap();
    let arena = plan.shape.cell_arena(TestPlatform::heap(4096));
    let mut rig = Sim::shaped(&arena, &plan.shape);
    let given = Given {
        plan: &plan,
        tape: &tape,
        turn: Some(turn),
        member: Some(composed.member),
        fills,
        end: End::Saturation,
        pool: None,
        clocks: None,
    };
    let peer = Stood {
        unit,
        line: 0,
        stands: stands.clone(),
    };
    let mut step = Step::apart(peer).unwrap();
    let (mut now, mut read) = (FIRST_US, Vec::new());
    let clock = || {
        now += STEP_US;
        read.push((now, stands.lock().unwrap().next()));
        Some(now)
    };
    let dir = Scratch::new();
    let ran = gated(&mut rig, dir.path(), &given, clock, Some(&mut step));
    stands.lock().unwrap().ended[unit] = true;
    (ran, read)
}

#[test]
fn two_runs_under_one_gate_do_no_work_of_a_phase_until_both_stand_at_its_word() {
    let population = ruled(531, 8) * 3 / 4;
    let fills = Fills {
        load: true,
        reads: false,
        seconds: 3,
    };
    let stands = Arc::new(Mutex::new(Stands::default()));
    let ran = std::thread::scope(|scope| {
        let first = scope.spawn(|| gated_hits(0, &stands, population, fills));
        let waited = || {
            let stands = stands.lock().unwrap();
            stands.words[0]
                .first()
                .is_some_and(|stand| stand.behind > 8)
                || stands.ended[0]
        };
        let until = Instant::now() + Duration::from_secs(120);
        while !waited() {
            assert!(Instant::now() < until, "the first run stands at load");
            std::thread::sleep(Duration::from_millis(1));
        }
        let second = scope.spawn(|| gated_hits(1, &stands, population, fills));
        [first.join().unwrap(), second.join().unwrap()]
    });
    let stands = stands.lock().unwrap();
    for (unit, (ran, read)) in ran.iter().enumerate() {
        assert_eq!(ran.cell.cut, None, "run {unit}");
        assert_eq!(ran_phases(ran), GATED, "run {unit}");
        let stood = &stands.words[unit];
        let words: Vec<&str> = stood.iter().map(|stand| stand.word.as_str()).collect();
        assert_eq!(words, GATED, "run {unit}: the words it stood at");
        let between = |from: u64, to: u64| {
            let inside = |(_, count): &&(u64, u64)| from < *count && *count < to;
            read.iter().filter(inside).count() as u64
        };
        for (at, stand) in stood.iter().enumerate() {
            let word = stand.word.as_str();
            let both = stands.words[0][at].stood.max(stands.words[1][at].stood);
            let released = stand.released.expect("a release");
            assert!(released > both, "run {unit} at {word}: {stand:?}");
            assert_eq!(
                between(stand.stood, released),
                stand.behind,
                "run {unit} at {word}: one reading for each look that found the other run behind"
            );
            let next = stood.get(at + 1).map_or(u64::MAX, |next| next.stood);
            let worked = between(released, next);
            assert!(worked > 8, "run {unit} at {word}: {worked} readings");
        }
        let (_, _, phases) = form(ran.cell.samples.text());
        for phase in &phases {
            let at = GATED.iter().position(|word| *word == phase.name);
            let stand = &stood[at.expect("a gated phase")];
            let begun = read.binary_search_by_key(&phase.begin_us, |(now, _)| *now);
            let begun = read[begun.expect("a reading of the run's clock")].1;
            assert!(Some(begun) > stand.released, "run {unit} at {}", phase.name);
        }
        assert_eq!(phases.len(), 3, "run {unit}: load, steady and saturation");
    }
    let first = &stands.words[0][0];
    assert!(first.behind > 8, "the first run waited at load: {first:?}");
    let held = &stands.words[1][0];
    assert!(first.released > Some(held.stood), "{first:?} {held:?}");
}

super::cell::binding::head_form! {
    use crate::net::put_tests::{
        Scene, prepare, request as slot, scene_over,
    };
    use crate::net::owner_tests::{FOUR_SLOTS, PRINCIPALS};
    use crate::net::{Kind, OwnerConfig, PutConfig};
    use crate::storage::device::sim::Stage;
    use super::cell::owner::Shape;
    use super::input::Member;
    use super::cell::arrival::{self, FRAGMENT, Turn};
    use super::cell::ops::{BLOCKS, Pool};
    use crate::net::HEADER_LEN;

    /// What one turn of an owner shows of its maintenance stage and its run waits.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct Seen {
        called: bool,
        run_waits: u64,
        waiters: u32,
        capped: u64,
        failed: u64,
    }

    const WAIT_US: u64 = 2_000;
    const TURNS: u64 = 40;
    /// The turn of each start and its fill: the four fills, and a fifth while the four are open.
    const STARTS: [(u64, usize); 5] = [(2, 0), (3, 1), (4, 2), (4, 3), (6, 4)];
    /// The turn ahead of which the spare claim returns its 60 units.
    const FREED: u64 = 9;
    /// The four fills of the history: the peer, its request slot, the key's name and the units of the one extent.
    const FILLS: [(usize, u16, u8, u32); 4] = [(0, 1, 10, 60), (1, 1, 11, 20), (0, 2, 12, 50), (1, 2, 13, 45)];

    /// The body bytes of a one-extent object that charges `units` units.
    fn body(units: u32) -> u32 {
        units * crate::storage::IO_UNIT as u32 - 2048
    }

    type Pin<'s> = crate::storage::ExtentReservation<'s, TestPlatform>;

    /// Fills `storage` until no free run holds an object of more than 41 units: a spare claim of 60 units and a one-unit pin, `holes` free runs of 40 units, each followed by a one-unit pin, then 40-unit fillers until at most 41 units stay free. Returns the spare claim first.
    fn fragmented(storage: &Storage<TestPlatform>, holes: usize) -> Vec<Pin<'_>> {
        let claim = |units: u32| {
            let mut work = crate::storage::WorkBudget::new(1 << 20);
            let body = Some(body(units) as usize);
            storage.reserve(Some(0), body, &mut work).unwrap()
        };
        let free = || {
            let ledger = storage.pool_report().unwrap().ledger.unwrap();
            ledger.raw.free / crate::storage::IO_UNIT
        };
        let (mut held, mut cut) = (vec![claim(60), claim(1)], Vec::new());
        for _ in 0..holes {
            cut.push(claim(40));
            held.push(claim(1));
        }
        while free() > 41 {
            held.push(claim(40));
        }
        for hole in cut {
            hole.cancel().unwrap();
        }
        held
    }

    fn owner_history(starts: &[(u64, usize)]) -> Vec<Seen> {
        let shape = crate::storage::owner_fixture::Shape {
            units: 1000,
            slots: 64,
        };
        let limits = (4, 4, 4);
        let storage =
            crate::storage::owner_fixture::sequence_storage_for_puts(body(62) as usize, shape, limits);
        let config = OwnerConfig {
            maintain_work: storage.maintain_minimum(),
            put: PutConfig {
                puts: 4,
                peer_puts: 2,
                run_waiters: 4,
                run_wait_us: WAIT_US,
                ..FOUR_SLOTS.put
            },
            ..FOUR_SLOTS
        };
        let mut seen = Vec::new();
        scene_over(storage, config, &PRINCIPALS, |mut scene| {
            let mut pins = fragmented(scene.storage, 8);
            let serials: Vec<u64> = FILLS
                .iter()
                .map(|&(peer, at, name, _)| scene.begin(peer, slot(at, 1), name))
                .collect();
            let made = |scene: &Scene<'_, '_>| {
                let report = scene.owner.report();
                report.maintained + report.maintenance_refused
            };
            // The history begins behind a turn whose call began a rest.
            loop {
                let before = made(&scene);
                scene.polls(1);
                if made(&scene) > before && scene.owner.maintain_rest_until_us().is_some() {
                    break;
                }
            }
            let prepare = |scene: &mut Scene<'_, '_>, fill: usize| {
                let (peer, at, name, units) = FILLS[fill];
                let edit = prepare(serials[fill], body(units), 60_000);
                let header = scene.frame(peer, Kind::PutPrepare, slot(at, 1), name, edit);
                scene.inject(peer, &header);
            };
            for at in 0..TURNS {
                for &(_, fill) in starts.iter().filter(|&&(turn, _)| turn == at) {
                    match fill {
                        4 => {
                            let further = scene.frame(0, Kind::PutBegin, slot(3, 1), 14, |_| {});
                            scene.inject(0, &further);
                        }
                        fill => prepare(&mut scene, fill),
                    }
                }
                if at == FREED {
                    pins.remove(0).cancel().unwrap();
                }
                let before = made(&scene);
                scene.polls(1);
                let put = scene.owner.put_report();
                seen.push(Seen {
                    called: made(&scene) > before,
                    run_waits: put.run_waits,
                    waiters: put.run_waiters,
                    capped: put.refused_global_cap,
                    failed: put.failed_other,
                });
            }
            drop(pins);
        });
        seen
    }

    fn history_classes() -> Vec<Class> {
        let classes = FILLS.iter().map(|&(.., units)| Class {
            metadata: 0,
            body: body(units) as usize,
        });
        classes.collect()
    }

    /// When `pool` is `Some`, fills draw their bodies from that pool.
    fn cell_history(
        pool: Option<&Pool>,
        starts: &[(u64, usize)],
    ) -> (Vec<Seen>, Vec<(u64, Outcome)>) {
        let shape = Shape {
            bytes: 8 << 20,
            keys: 80,
            classes: history_classes(),
            concurrency: 8,
            record: None,
            cpus: None,
        };
        let turn = OwnerTurn {
            maintain: 1,
            rest_us: 1_000,
            puts: 4,
            run_waiters: 4,
            run_wait_us: WAIT_US,
            requests: 8,
        };
        let own = Member {
            retired_units: 1,
            invalidate_share: (0, 1),
            replace_share: (0, 1),
            attach_budget: ENGINE_BUDGET,
            spare_slots: 0,
        };
        let scratch = Scratch::new();
        let arena = shape.cell_arena(TestPlatform::heap(4096));
        let mut sim = Sim::shaped(&arena, &shape);
        let storages = Storages::default();
        let (record, tenure) = {
            let mut rig = Composed::over(&mut sim, &shape, own);
            rig.turn = Some(turn);
            open(&mut rig, scratch.path(), &shape, &storages, &mut || Ok(()))
        };
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        let storage = tenure.volume().storage();
        let control = sim.control().expect("the simulated device").clone();
        let mut pins = fragmented(storage, 8);
        let now = Cell::new(0u64);
        let mut clock = || Some(now.get());
        let words = Ended::default();
        let mut local = Local::new(&mut sim, &mut tenure, 6, &shape.classes).expect("a reader");
        local.pool = pool;
        let of = (storage, shape.classes.as_slice(), u64::MAX);
        let ops = Counted::over(local, of, &mut clock, &words, false).unwrap();
        let mut ops = ops.under(Some(turn));
        let made = |ops: &Counted<'_, '_, _>| -> u64 {
            let maintained = ops.tally.maintained.values();
            maintained.map(|&(calls, _)| calls).sum()
        };
        let (mut ended, mut held, mut seen) = (Vec::new(), Vec::new(), Vec::new());
        // The history begins with a turn whose call begins a rest.
        let mut at_us = 0;
        for _ in 0..6 {
            at_us += 1_000;
            now.set(at_us);
            ops.turn(at_us);
            ops.poll();
            ops.settle(&mut ended);
        }
        at_us += 1_000;
        for at in 0..=TURNS {
            now.set(at_us + at * 100);
            if at == FREED {
                pins.remove(0).cancel().unwrap();
            }
            let before = made(&ops);
            ops.turn(now.get());
            ops.poll();
            let called = made(&ops) > before;
            for &(_, fill) in starts.iter().filter(|&&(turn, _)| turn == at) {
                let request = Request {
                    op: Op::Fill,
                    key: 100 + fill as u64,
                    version: 1,
                    class: fill % FILLS.len(),
                };
                match ops.start(fill as u64, request) {
                    Some(outcome) => ended.push((fill as u64, outcome)),
                    None => assert_eq!(ops.begins(fill as u64, now.get()), now.get()),
                }
            }
            ops.settle(&mut ended);
            let ready = control.ready(Stage::Execute);
            ready.iter().for_each(|&token| control.hold(token));
            held.extend(ready);
            let caused = |cause: &str| ops.tally.refused.get(cause).copied().unwrap_or(0);
            seen.push(Seen {
                called,
                run_waits: ops.tally.waits.unwrap_or(0),
                waiters: ops.ops.waiting() as u32,
                capped: caused("puts"),
                failed: caused("run wait"),
            });
        }
        held.drain(..).for_each(|token| control.release(token));
        let again = Request {
            op: Op::Fill,
            key: 102,
            version: 1,
            class: 2,
        };
        let read = Request {
            op: Op::Get,
            ..again
        };
        for start in [None, Some((10, again)), Some((11, read))] {
            if let Some((id, request)) = start {
                pins.drain(..).for_each(|pin| pin.cancel().unwrap());
                let started = ops.start(id, request);
                assert_eq!(started, None, "with each pin cancelled, key 102 starts: {id}");
            }
            for _ in 0..65_536 {
                if ops.ops.in_flight() == 0 {
                    break;
                }
                now.set(now.get() + 100);
                ops.turn(now.get());
                ops.step(&mut ended);
            }
            assert_eq!(ops.ops.in_flight(), 0, "{ended:?}");
        }
        drop(ops);
        stop(&mut sim, tenure).unwrap();
        (seen, ended)
    }

    /// The case compares three things between a serving owner and the cell's planned turn, turn by turn: the maintenance calls, the run waits and the refusals. The stages of an owner's turn that only the owner has, its transport, its payload allowance, its second pick of completions and the wire's grants, stand outside the comparison. Both run one script of fills over a volume with no free run of more than 41 units, in turns of 100 us with a run wait of 2,000 us. Fills of 60, 20, 50 and 45 units start in turns 2, 3, 4 and 4: the first waits, the second queues behind it and begins in turn 4, and the other two wait. A fifth fill starts in turn 6 while four are open. A run of 60 units returns ahead of turn 9 and the first fill takes it. The last two fills end refused in turn 24.
    ///
    /// The owner makes its maintenance call at the end of a turn and the cell's loop at the start of the next, so the owner's call of turn `k` is the cell's of turn `k + 1`.
    #[test]
    fn an_owner_and_the_cell_s_planned_turn_make_the_same_maintenance_calls_waits_and_refusals_for_one_script_of_fills()
     {
        let (owner, (cell, _)) = (owner_history(&STARTS), cell_history(None, &STARTS));
        assert!(cell[0].called, "premise: the cell's first turn calls");
        for at in 0..TURNS as usize {
            let shown = |seen: &Seen| (seen.run_waits, seen.waiters, seen.capped, seen.failed);
            assert_eq!(shown(&owner[at]), shown(&cell[at]), "turn {at}");
            assert_eq!(owner[at].called, cell[at + 1].called, "the call behind turn {at}");
        }
        let calls: Vec<usize> = (0..TURNS as usize).filter(|&at| owner[at].called).collect();
        assert_eq!(calls, [2, 3, 4, 14, 24, 34], "a call behind each new wait and each refusal, and at each rest's end");
        let waiters: Vec<u32> = owner.iter().map(|seen| seen.waiters).collect();
        assert_eq!(waiters[..10], [0, 0, 1, 2, 3, 3, 3, 3, 3, 2]);
        assert_eq!(waiters[23..25], [2, 0]);
        let last = owner[TURNS as usize - 1];
        assert_eq!((last.capped, last.failed), (1, 2));
        assert_eq!(last.run_waits, 1 + 2 + 3 + 4 * 3 + 15 * 2);
    }

    #[test]
    fn a_fill_in_fragments_waits_claims_and_ends_refused_in_the_turns_of_a_whole_body_and_each_offer_is_checked_once()
     {
        let classes = history_classes();
        let longest = classes.iter().map(Class::staged).max().unwrap();
        let pool = Pool::drawn(6, longest, BLOCKS * FRAGMENT).unwrap();
        let turn = Turn {
            fragments: 64,
            copy_bytes: 64 * FRAGMENT,
        };
        let stride = HEADER_LEN + FRAGMENT;
        let pool = arrival::over(Some(pool), &classes, stride, Some((turn, 0)));
        let pool = pool.unwrap().expect("a pool");
        let (whole, mut whole_ended) = cell_history(None, &STARTS);
        let (fragments, mut ended) = cell_history(Some(&pool), &STARTS);
        assert_eq!(fragments, whole);
        whole_ended.sort_unstable_by_key(|&(id, _)| id);
        ended.sort_unstable_by_key(|&(id, _)| id);
        assert_eq!(ended, whole_ended);
        let expected = [
            (0, Outcome::Acked),
            (1, Outcome::Acked),
            (2, Outcome::Refused),
            (3, Outcome::Refused),
            (4, Outcome::Refused),
            (10, Outcome::Acked),
            (11, Outcome::Hit),
        ];
        assert_eq!(ended, expected);
        let arrival = pool.arrival.as_ref().expect("an arrival");
        let counts = arrival.counts();
        let checked = (counts.bodies, counts.fragments, counts.mismatched);
        let offered = 30 + 10 + 25 + 23 + 25;
        assert_eq!(checked, (5, offered, 0), "four fills and the second offer of key 102");
        assert_eq!((counts.ahead, arrival.unchecked()), (0, 0));
    }
}
