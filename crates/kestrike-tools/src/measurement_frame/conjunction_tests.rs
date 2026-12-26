use super::{pass_tail, sided_bound};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::records_support::committed;
use crate::measurement_frame::test_support::members;
use crate::measurement_frame::{
    PASS, REGRESSION, RecordKind, UNDECIDED, decide, level, order_bound,
};

/// The per-tail level of the committed alpha over the committed family of eleven members.
const REGRESS: f64 = 0.05 / 22.0;
/// Half of the committed alpha.
const HALF: f64 = 0.05 / 2.0;

fn object(members: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn statistics(value: Value) -> Value {
    object([("familywise_alpha", object([("value", value)]))])
}

fn fault(result: Result<impl std::fmt::Debug, Refusal>) -> String {
    match result {
        Err(refusal) if refusal.kind() == Kind::Fault => refusal.sentence().to_string(),
        other => panic!("a fault, not {other:?}"),
    }
}

/// The contrasts 1, 2, ... `count`, each exact.
fn ladder(count: u32) -> Vec<(f64, f64)> {
    (1..=count).map(|v| (f64::from(v), f64::from(v))).collect()
}

fn entry(bound: [Option<f64>; 2], tolerance: f64) -> Value {
    let side = |side: Option<f64>| side.map_or(Value::Null, Value::Float);
    object([
        ("bound", Value::Array(bound.map(side).to_vec())),
        ("reasons", Value::Array(Vec::new())),
        ("tolerance", Value::Float(tolerance)),
    ])
}

// The pass side's level is half of alpha and no family divides it: a level that the family's members
// divide, as the regress side's is, fails the ratio, and a whole alpha fails the half.
#[test]
fn the_pass_side_takes_half_of_alpha_whatever_the_family_counts() {
    let made = pass_tail(&statistics(Value::Float(0.05))).expect("a level");
    assert_eq!(made.to_bits(), HALF.to_bits());
    let (records, _) = committed();
    let statistics_record = records.get(RecordKind::Statistics).document();
    let alpha = match members(statistics_record)
        .get("familywise_alpha")
        .map(|alpha| members(alpha).get("value"))
    {
        Some(Some(Value::Float(alpha))) => *alpha,
        other => panic!("the committed alpha is a float, not {other:?}"),
    };
    let pass = pass_tail(statistics_record).expect("the committed pass level");
    assert_eq!(pass.to_bits(), (alpha / 2.0).to_bits());
    let policy_record = records.get(RecordKind::Policy).document();
    let (m, tail, _) = level(statistics_record, policy_record).expect("the committed level");
    assert!(m > 1, "{m}");
    assert!((pass / tail - m as f64).abs() < 1e-9, "{pass} over {tail}");
    for alpha in [1.0, 1.5, 0.0, -0.05, f64::NAN] {
        let sentence = fault(pass_tail(&statistics(Value::Float(alpha))));
        assert!(
            sentence.ends_with("is not above 0 and below 0.5"),
            "{sentence}"
        );
    }
    assert_eq!(
        fault(pass_tail(&statistics(Value::Integer(Integer::from(1_u64))))),
        "the statistics familywise_alpha value is no float: 1"
    );
}

// Each rank is worked from the row of Pascal's triangle. Of twenty contrasts, 1,351 of 2^20 sign
// patterns hold fewer than four above a value and 6,196 fewer than five, so the rank at 0.05 / 22 is 4;
// 21,700 hold fewer than six and 60,460 fewer than seven, so the rank at 0.025 is 6. Of nine, 1 and 10
// of 512 give the ranks 1 and 2; of six, 1 of 64 gives the upper side the rank 1 and the lower none;
// of five, 1 of 32 is above both levels. A bound that reads both sides at one level, or each at the
// other's, fails the twenty.
#[test]
fn a_sided_bound_reads_the_lower_side_at_the_regress_level_and_the_upper_at_the_pass_level() {
    let sided = |intervals: &[(f64, f64)]| sided_bound(intervals, REGRESS, HALF).expect("a bound");
    assert_eq!(sided(&ladder(20)), [Some(4.0), Some(15.0)]);
    assert_eq!(
        order_bound(&ladder(20), REGRESS).expect("a bound"),
        [Some(4.0), Some(17.0)]
    );
    assert_eq!(sided(&ladder(9)), [Some(1.0), Some(8.0)]);
    assert_eq!(sided(&ladder(6)), [None, Some(6.0)]);
    assert_eq!(sided(&ladder(5)), [None, None]);
    // A contrast censored upward bounds no upper side while it stands at the upper side's rank.
    let mut censored = ladder(6);
    censored[5].1 = f64::INFINITY;
    assert_eq!(sided(&censored), [None, None]);
    let mut nine = ladder(9);
    nine[8].1 = f64::INFINITY;
    assert_eq!(sided(&nine), [Some(1.0), Some(8.0)]);
    // Equal levels are the order bound's: of nine, the least and the greatest.
    assert_eq!(
        sided_bound(&ladder(9), REGRESS, REGRESS).expect("a bound"),
        [Some(1.0), Some(9.0)]
    );
    let levels = "the sides' levels are no regress level at or below a pass level under 0.5";
    for (regress, pass) in [
        (HALF, REGRESS),
        (REGRESS, 0.5),
        (f64::NAN, HALF),
        (REGRESS, f64::NAN),
    ] {
        assert_eq!(fault(sided_bound(&ladder(9), regress, pass)), levels);
    }
    let mut unread = ladder(9);
    unread[0].0 = f64::NAN;
    assert_eq!(
        fault(sided_bound(&unread, REGRESS, HALF)),
        "an interval of the order bound holds a NaN"
    );
}

// Six blocks are under the nine that the per-tail level of eleven members needs for any bound, and
// they hold an upper side at half of alpha: the greatest contrast.
#[test]
fn six_blocks_under_the_tolerance_pass_an_entry_that_the_per_tail_level_leaves_open() {
    let tolerance = 0.05;
    let under = [-0.03, -0.02, -0.01, 0.0, 0.01, 0.02].map(|d| (d, d));
    let sided = sided_bound(&under, REGRESS, HALF).expect("a bound");
    assert_eq!(sided, [None, Some(0.02)]);
    assert_eq!(decide(&entry(sided, tolerance)).expect("a verdict"), PASS);
    let per_tail = order_bound(&under, REGRESS).expect("a bound");
    assert_eq!(
        decide(&entry(per_tail, tolerance)).expect("a verdict"),
        UNDECIDED
    );
    let mut one_over = under;
    one_over[5] = (0.06, 0.06);
    let sided = sided_bound(&one_over, REGRESS, HALF).expect("a bound");
    assert_eq!(
        decide(&entry(sided, tolerance)).expect("a verdict"),
        UNDECIDED
    );
    // The lower side keeps the per-tail level: twenty contrasts above the tolerance regress under
    // both bounds, by the fourth smallest.
    let over = ladder(20);
    for bound in [
        sided_bound(&over, REGRESS, HALF).expect("a bound"),
        order_bound(&over, REGRESS).expect("a bound"),
    ] {
        assert_eq!(bound[0], Some(4.0));
        assert_eq!(
            decide(&entry(bound, tolerance)).expect("a verdict"),
            REGRESSION
        );
    }
}

// CONJUNCTION-LEVEL by count: a contrast with its median on the tolerance lies above it in half of
// its draws, so every pattern of signs over the blocks is as likely as every other. Over every pattern
// of 1 to 12 blocks, the share whose upper side stands at or below the tolerance is at most half of
// alpha, and the share whose lower side stands above it is at most the per-tail level. The counts of
// six, nine and twelve blocks are worked from Pascal's triangle: 1 of 64, 1 + 9 of 512 and 1 + 12 + 66
// of 4,096 pass, and none, 1 and 1 regress. An upper side at the whole alpha passes 1 of 32 patterns
// of five blocks, and a lower side at half of alpha regresses 1 of 64 of six.
#[test]
fn at_a_median_on_the_tolerance_no_count_of_blocks_passes_or_regresses_above_its_side_s_level() {
    let mut counted = Vec::new();
    for blocks in 1..=12_u32 {
        let (mut passes, mut regressions) = (0_u32, 0_u32);
        for pattern in 0..1_u32 << blocks {
            let contrasts: Vec<(f64, f64)> = (0..blocks)
                .map(|block| f64::from((pattern >> block) & 1) * 2.0 - 1.0)
                .map(|d| (d, d))
                .collect();
            let [low, high] = sided_bound(&contrasts, REGRESS, HALF).expect("a bound");
            passes += u32::from(high.is_some_and(|high| high <= 0.0));
            regressions += u32::from(low.is_some_and(|low| low > 0.0));
        }
        let patterns = f64::from(1_u32 << blocks);
        assert!(f64::from(passes) / patterns <= HALF, "{blocks}: {passes}");
        assert!(
            f64::from(regressions) / patterns <= REGRESS,
            "{blocks}: {regressions}"
        );
        counted.push((passes, regressions));
    }
    assert_eq!(counted[5], (1, 0));
    assert_eq!(counted[8], (10, 1));
    assert_eq!(counted[11], (79, 1));
}
