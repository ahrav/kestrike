use std::collections::BTreeSet;

use super::*;
use crate::hit_gate::Kind;
use crate::json::{Object, Value};
use crate::measurement_frame::{decide, order_bound};

const TOLERANCE: f64 = 1.0;
const INF: f64 = f64::INFINITY;

/// A contrast's lower and upper side.
type Pair = (f64, f64);

/// Contrasts on each side of the tolerance 1.0 and at each infinity: both sides under it, one on each
/// side of it, both above it, both at it, a contrast censored on both sides, on its upper side and on
/// its lower side, and the two pairs that stand at one infinity.
const BLOCKS: [Pair; 9] = [
    (0.25, 0.5),
    (0.5, 2.0),
    (1.5, 2.5),
    (1.0, 1.0),
    (-INF, INF),
    (0.25, INF),
    (-INF, 0.5),
    (INF, INF),
    (-INF, -INF),
];

/// The verdict [`decide`] gives the order bound of `contrasts` in an entry of the tolerance and no
/// reason.
fn at_horizon(contrasts: &[Pair], tail: f64) -> &'static str {
    let bound = order_bound(contrasts, tail).expect("an order bound");
    let sides = bound.map(|side| side.map_or(Value::Null, Value::Float));
    let mut entry = Object::new();
    entry.insert("bound", Value::Array(sides.to_vec()));
    entry.insert("reasons", Value::Array(Vec::new()));
    entry.insert("tolerance", Value::Float(TOLERANCE));
    decide(&Value::Object(entry)).expect("a verdict")
}

/// Calls `visit` with `held` behind each multiset of `count` contrasts of [`BLOCKS`] from index `from`
/// on, and leaves `held` as it was.
fn each_multiset(count: usize, from: usize, held: &mut Vec<Pair>, visit: &mut dyn FnMut(&[Pair])) {
    if count == 0 {
        return visit(held);
    }
    for (at, block) in BLOCKS.iter().enumerate().skip(from) {
        held.push(*block);
        each_multiset(count - 1, at, held, visit);
        held.pop();
    }
}

/// The verdicts that the completions of `seen` to `horizon` contrasts of [`BLOCKS`] take.
fn completions(seen: &[Pair], horizon: usize, tail: f64) -> BTreeSet<&'static str> {
    let mut verdicts = BTreeSet::new();
    let mut whole = seen.to_vec();
    each_multiset(horizon - seen.len(), 0, &mut whole, &mut |contrasts| {
        verdicts.insert(at_horizon(contrasts, tail));
    });
    verdicts
}

fn fault<T: std::fmt::Debug>(result: Result<T, Refusal>) -> Text {
    let refusal = result.expect_err("a fault");
    assert_eq!(refusal.kind(), Kind::Fault);
    refusal.sentence().clone()
}

/// `settled` is held to [`order_bound`] and [`decide`] over every multiset of [`BLOCKS`] in hand and
/// every multiset of them to come. A rank read one off, a side's two extremes exchanged, a regression
/// taken with a lower side that can still read as none, and a pass taken ahead of the regression each
/// name a verdict that some completion does not take, or none where every completion takes one. The
/// tails 3/4 and 1/2 give ranks above half the horizon, 1/8 and 1/128 ranks of 1 and 2 and, under
/// them, horizons with no rank.
#[test]
fn a_settled_verdict_is_every_completion_s_and_an_open_one_has_two() {
    let cases = [(0.75, 6), (0.5, 6), (0.125, 6), (1.0 / 128.0, 7)];
    let mut early = BTreeSet::new();
    let mut open = 0u64;
    for (tail, horizons) in cases {
        for horizon in 1..=horizons {
            for in_hand in 0..=horizon {
                each_multiset(in_hand, 0, &mut Vec::new(), &mut |seen| {
                    let verdicts = completions(seen, horizon, tail);
                    let found = settled(seen, horizon as u64, tail, TOLERANCE).expect("a reading");
                    match found {
                        Some(verdict) => assert_eq!(
                            verdicts,
                            BTreeSet::from([verdict]),
                            "{seen:?} of {horizon} at {tail}"
                        ),
                        None => assert!(
                            verdicts.len() >= 2,
                            "{seen:?} of {horizon} at {tail} holds {verdicts:?} alone"
                        ),
                    }
                    match found {
                        Some(verdict) if in_hand < horizon => {
                            early.insert(verdict);
                        }
                        Some(_) => {}
                        None => open += 1,
                    }
                });
            }
        }
    }
    assert_eq!(early, BTreeSet::from([PASS, REGRESSION, UNDECIDED]));
    assert!(open > 0, "some contrasts in hand leave the verdict open");
}

/// `count` contrasts that each hold `low` and `high`.
fn alike(count: usize, low: f64, high: f64) -> Vec<Pair> {
    vec![(low, high); count]
}

/// The horizon of 20 at a tail of 0.025 has the rank 6: of the 2^20 sign patterns, 21,700 hold fewer
/// than 6 of one sign, a share of 0.0207, and 60,460 fewer than 7, a share of 0.0577. The upper side
/// is the 6th largest high, so a pass stands once the contrasts with a high above the tolerance and the
/// blocks to come are 5 together, and the lower side's rule is the same in the lows at or under it.
#[test]
fn a_horizon_of_twenty_at_a_fortieth_settles_five_blocks_ahead_of_its_end() {
    let reading = |seen: &[Pair]| settled(seen, 20, 0.025, TOLERANCE).expect("a reading");
    assert_eq!(reading(&[]), None);
    assert_eq!(reading(&alike(14, 0.25, 0.5)), None);
    assert_eq!(reading(&alike(15, 0.25, 0.5)), Some(PASS));
    assert_eq!(reading(&alike(14, 1.5, 2.5)), None);
    assert_eq!(reading(&alike(15, 1.5, 2.5)), Some(REGRESSION));
    // Two highs above the tolerance leave room for three more: a pass waits for the 17th block.
    let mut mixed = alike(14, 0.25, 0.5);
    mixed.extend(alike(2, 0.5, 2.0));
    assert_eq!(reading(&mixed), None);
    mixed.push((0.25, 0.5));
    assert_eq!(reading(&mixed), Some(PASS));
    // Six contrasts around the tolerance put the 6th smallest low under it and the 6th largest high
    // above it, whatever the other fourteen hold.
    assert_eq!(reading(&alike(5, 0.5, 2.0)), None);
    assert_eq!(reading(&alike(6, 0.5, 2.0)), Some(UNDECIDED));
    // A sixth high above the tolerance ends the pass and leaves the regression to the lows to come.
    assert_eq!(reading(&alike(6, 1.5, 2.5)), None);
    // A high at the tolerance passes, as it does at the horizon.
    assert_eq!(reading(&alike(15, 0.25, 1.0)), Some(PASS));
    // The tolerance is the caller's: fifteen contrasts from -1 to -0.5 stand above a tolerance of -2
    // and under one of 0.
    let between = alike(15, -1.0, -0.5);
    assert_eq!(settled(&between, 20, 0.025, -2.0), Ok(Some(REGRESSION)));
    assert_eq!(settled(&between, 20, 0.025, 0.0), Ok(Some(PASS)));
}

/// A horizon of 4 at a tail of 1/32 has no rank, since one of the 16 sign patterns holds none of one
/// sign: its bound has no side at any contrasts, so it reads inconclusive with none in hand, and a NaN
/// is not read, as the order bound reads none there.
#[test]
fn a_horizon_with_no_rank_is_inconclusive_ahead_of_its_first_block() {
    assert_eq!(settled(&[], 4, 1.0 / 32.0, TOLERANCE), Ok(Some(UNDECIDED)));
    let unread = [(f64::NAN, f64::NAN)];
    assert_eq!(
        settled(&unread, 4, 1.0 / 32.0, TOLERANCE),
        Ok(Some(UNDECIDED))
    );
}

#[test]
fn contrasts_past_the_horizon_a_nan_and_a_tolerance_that_is_no_finite_number_are_faults() {
    assert_eq!(
        fault(settled(&alike(3, 0.25, 0.5), 2, 0.5, TOLERANCE)),
        "the contrasts in hand are more than the fixed horizon's blocks"
    );
    for pair in [(f64::NAN, 0.5), (0.25, f64::NAN)] {
        assert_eq!(
            fault(settled(&[pair], 2, 0.5, TOLERANCE)),
            "a contrast of the settled verdict holds a NaN"
        );
    }
    for tolerance in [f64::NAN, INF, -INF] {
        assert_eq!(
            fault(settled(&[], 2, 0.5, tolerance)),
            "the tolerance of a settled verdict is no finite number"
        );
    }
    assert_eq!(
        fault(settled(&[], 2, f64::NAN, TOLERANCE)),
        "the tail of the order statistic is no finite number"
    );
}
