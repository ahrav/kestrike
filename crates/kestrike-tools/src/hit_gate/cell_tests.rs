//! The cases of a cell's comparison and verdict, of the combined verdict and of the pacing selection. Each
//! case asserts what the gate's own cases assert and compares the whole result with what the gate gives
//! on the same input, read from `cell_recorded.json`, whose first member names the commit and the
//! interpreter's release.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use super::super::statistics::tests::{
    HIT, Shape, TEMPLATES, campaign_runs, case, granting, member, number, relabeled, run, same,
    samples, shaped, spread,
};
use super::{compare, half_ms, judge_cell, pacing, worst};
use crate::hit_gate::test_support::filled;
use crate::hit_gate::{Arm, Kind, Run, Sample, Stratum};
use crate::json::{self, Integer, Object, Value};
use crate::text::Text;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse(include_str!("cell_recorded.json")).expect("the recorded file is JSON")
});

fn recorded(name: &str) -> &'static Value {
    case(&RECORDED, name)
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn object_mut(value: &mut Value) -> &mut Object {
    match value {
        Value::Object(object) => object,
        other => panic!("an object, not {other:?}"),
    }
}

fn member_mut<'a>(value: &'a mut Value, key: &str) -> &'a mut Value {
    object_mut(value)
        .get_mut(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn float(value: &Value) -> f64 {
    match value {
        Value::Float(float) => *float,
        other => panic!("a float, not {other:?}"),
    }
}

fn floats(value: &Value) -> Vec<f64> {
    match value {
        Value::Array(items) => items.iter().map(float).collect(),
        other => panic!("a list, not {other:?}"),
    }
}

fn integer(value: u64) -> Value {
    Value::Integer(Integer::from(value))
}

/// The qualification of the committed manifest with the open items an approved campaign fills.
fn qualification() -> Value {
    member(&filled(), "qualification").clone()
}

fn protocol(q: &mut Value) -> &mut Object {
    object_mut(member_mut(q, "protocol"))
}

fn tolerances(q: &mut Value) -> &mut Object {
    object_mut(
        protocol(q)
            .get_mut("tolerance_ms")
            .expect("the protocol declares its tolerances"),
    )
}

fn spec(q: &mut Value) -> &mut Object {
    object_mut(member_mut(member_mut(q, "workloads"), "request-weighted"))
}

fn judge_in(q: &Value, workload: &str, runs: &[Run]) -> Value {
    judge_cell(q, &Text::from(workload), runs).expect("a filled qualification judges every cell")
}

fn judge(runs: &[Run]) -> Value {
    judge_in(&qualification(), "request-weighted", runs)
}

/// `result`, once it equals the gate's whole result for the case `name`.
fn agreed(name: &str, result: Value) -> Value {
    assert_eq!(result, *recorded(name), "{name}");
    assert!(same(&result, recorded(name)), "{name}: {result:?}");
    result
}

fn verdict(result: &Value) -> &str {
    text(member(result, "verdict"))
}

fn reasons(result: &Value) -> Vec<&str> {
    match member(result, "reasons") {
        Value::Array(reasons) => reasons.iter().map(text).collect(),
        other => panic!("the reasons are a list, not {other:?}"),
    }
}

fn comparison<'a>(result: &'a Value, name: &str) -> &'a Value {
    member(member(result, "comparison"), name)
}

fn hits(result: &Value, arm: &str) -> u64 {
    number(member(member(member(result, "arms"), arm), "hits"))
}

/// The latency in microseconds of sample `i`.
type Latency = fn(u64) -> u64;

/// A change to a qualification.
type Edit = fn(&mut Value);

fn equal_runs() -> Vec<Run> {
    campaign_runs(200, 200, 25_000, TEMPLATES)
}

fn candidate(runs: &mut [Run], arm: Arm) -> impl Iterator<Item = &mut Run> {
    runs.iter_mut()
        .filter(move |run| !run.null && run.arm == arm)
}

/// Sample `i`'s latency is `200 + i % 100` us, and 300 us more for the top two of each hundred.
fn tail(i: u64) -> u64 {
    200 + i % 100 + if i % 100 >= 98 { 300 } else { 0 }
}

#[test]
fn a_shortfall_of_hits_is_inconclusive() {
    let result = agreed(
        "a_shortfall_of_hits_is_inconclusive",
        judge(&campaign_runs(200, 200, 24_999, TEMPLATES)),
    );
    assert_eq!(verdict(&result), "inconclusive");
    assert!(reasons(&result)[0].contains("under 100000"));
}

#[test]
fn an_equal_candidate_passes_the_comparison_and_the_ceilings() {
    let result = agreed(
        "an_equal_candidate_passes_the_comparison_and_the_ceilings",
        judge(&equal_runs()),
    );
    assert_eq!(verdict(&result), "pass", "{:?}", reasons(&result));
    assert_eq!(hits(&result, "B"), 100_000);
    assert_eq!(
        float(member(comparison(&result, "p99"), "coverage")),
        2.0 / 3.0
    );
}

#[test]
fn each_absolute_ceiling_binds_alone_whatever_the_comparison_says() {
    let cases: [(&str, Latency, &str, &[&str]); 5] = [
        (
            "p90 at 1.039 ms",
            |i| 950 + i % 100,
            "request-weighted",
            &["p90"],
        ),
        (
            "p99 at exactly 3 ms",
            |i| if i % 100 >= 98 { 3_000 } else { 100 },
            "request-weighted",
            &["p99"],
        ),
        (
            "p99 just under 3 ms",
            |i| if i % 100 >= 98 { 2_999 } else { 100 },
            "request-weighted",
            &[],
        ),
        (
            "large-object p99 at 4 ms",
            |i| if i % 100 >= 98 { 4_000 } else { 100 },
            "large-object",
            &[],
        ),
        (
            "large-object p99 at 5 ms",
            |i| if i % 100 >= 98 { 5_000 } else { 100 },
            "large-object",
            &["p99"],
        ),
    ];
    for (name, latency, workload, broken) in cases {
        let mut runs = campaign_runs(0, 0, 25_000, TEMPLATES);
        for run in &mut runs {
            run.samples = shaped(25_000, latency, HIT);
        }
        let result = agreed(
            &format!("each_absolute_ceiling_binds_alone_whatever_the_comparison_says/{name}"),
            judge_in(&qualification(), workload, &runs),
        );
        assert_eq!(
            text(member(comparison(&result, "p99"), "verdict")),
            "pass",
            "{name}: main and candidate are equal"
        );
        let expected = if broken.is_empty() { "pass" } else { "fail" };
        assert_eq!(verdict(&result), expected, "{name}: {:?}", reasons(&result));
        let second: Vec<&str> = reasons(&result)
            .iter()
            .map(|reason| reason.split(' ').nth(1).expect("a second word"))
            .collect();
        assert_eq!(second, broken, "{name}");
    }
}

#[test]
fn a_short_main_arm_keeps_the_candidates_ceiling_failure() {
    let mut runs = campaign_runs(200, 3_500, 25_000, TEMPLATES);
    for run in candidate(&mut runs, Arm::A) {
        run.samples.truncate(20_000);
    }
    let result = agreed(
        "a_short_main_arm_keeps_the_candidates_ceiling_failure",
        judge(&runs),
    );
    assert_eq!(verdict(&result), "fail");
    assert!(
        reasons(&result)
            .iter()
            .any(|reason| reason.contains("arm A pooled 80000"))
    );
    assert!(
        reasons(&result)
            .iter()
            .any(|reason| reason.starts_with("candidate p99"))
    );
}

#[test]
fn a_short_candidate_arm_with_a_failing_comparison_is_inconclusive() {
    let mut runs = campaign_runs(200, 600, 25_000, TEMPLATES);
    for run in candidate(&mut runs, Arm::B) {
        run.samples.truncate(20_000);
    }
    let result = agreed(
        "a_short_candidate_arm_with_a_failing_comparison_is_inconclusive",
        judge(&runs),
    );
    assert_eq!(text(member(comparison(&result, "p99"), "verdict")), "fail");
    assert_eq!(verdict(&result), "inconclusive");
}

#[test]
fn a_regression_past_the_tolerance_and_band_fails() {
    let result = agreed(
        "a_regression_past_the_tolerance_and_band_fails",
        judge(&campaign_runs(200, 600, 25_000, TEMPLATES)),
    );
    assert_eq!(text(member(comparison(&result, "p99"), "verdict")), "fail");
    assert_eq!(verdict(&result), "fail");
    assert_eq!(
        reasons(&result),
        [
            "p90 regresses past 0.05 ms in every block: [0.4, 0.4]",
            "p99 regresses past 0.2 ms in every block: [0.4, 0.4]",
        ]
    );
}

#[test]
fn a_difference_at_exactly_the_tolerance_passes() {
    let result = agreed(
        "a_difference_at_exactly_the_tolerance_passes",
        judge(&campaign_runs(200, 250, 25_000, TEMPLATES)),
    );
    let p90 = comparison(&result, "p90");
    assert_eq!(floats(member(p90, "candidate")), [0.05, 0.05]);
    assert_eq!(text(member(p90, "verdict")), "pass", "{p90:?}");
}

/// With an A/A band of 40 us and a p99 tolerance of 200 us, a contrast of 160 us passes at exactly
/// d + band = tolerance, 170 us passes the tolerance alone but not with the band, 230 us exceeds the
/// tolerance but not by the band, 240 us exceeds it by exactly the band, which is not over it, and 250 us
/// fails.
#[test]
fn a_nonzero_band_decides_each_side_of_the_tolerance() {
    for (shift, expected) in [
        (160, "pass"),
        (170, "inconclusive"),
        (230, "inconclusive"),
        (240, "inconclusive"),
        (250, "fail"),
    ] {
        let mut runs = campaign_runs(200, 200 + shift, 25_000, TEMPLATES);
        runs[1].samples = samples(25_000, 240);
        runs[2].samples = samples(25_000, 240);
        let result = agreed(
            &format!("a_nonzero_band_decides_each_side_of_the_tolerance/{shift}"),
            judge(&runs),
        );
        let p99 = comparison(&result, "p99");
        assert_eq!(
            (float(member(p99, "band")), text(member(p99, "verdict"))),
            (0.04, expected),
            "{shift}: {p99:?}"
        );
    }
}

/// Each candidate block's `B` positions pool a repeat at 200 us and one at 300 us, so the p90 contrast
/// of 90 us fails its 50 us tolerance while the p99 contrast of 99 us passes its 200 us: the p90
/// comparison alone fails the cell.
#[test]
fn repeats_pool_within_their_position() {
    let mut q = qualification();
    protocol(&mut q).insert("repeats", integer(2));
    let mut runs = campaign_runs(200, 200, 12_500, TEMPLATES);
    let mut extra = runs.clone();
    for run in &mut runs {
        run.id = Text::from(format!("{}x", run.id.to_str().expect("UTF-8")));
    }
    for run in &mut extra {
        run.id = Text::from(format!("{}y", run.id.to_str().expect("UTF-8")));
        let latency = if !run.null && run.arm == Arm::B {
            300
        } else {
            200
        };
        run.samples = samples(12_500, latency);
    }
    runs.extend(extra);
    let result = agreed(
        "repeats_pool_within_their_position",
        judge_in(&q, "request-weighted", &runs),
    );
    assert_eq!(
        floats(member(comparison(&result, "p99"), "candidate")),
        [0.099, 0.099],
        "each B position's p99 pools both repeats: 397 us over its 200 and 300 us runs, against 298 us"
    );
    assert_eq!(
        reasons(&result),
        ["p90 regresses past 0.05 ms in every block: [0.09, 0.09]"]
    );
    assert_eq!(verdict(&result), "fail");
    protocol(&mut q).insert("requests", integer(12_500));
    protocol(&mut q).insert("position_hits", integer(25_000));
    let floored = agreed(
        "repeats_pool_within_their_position/pooled floor",
        judge_in(&q, "request-weighted", &runs),
    );
    assert_eq!(
        floored, result,
        "a position reaches a floor of 25,000 hits with its two repeats of 12,500 together"
    );
}

#[test]
fn every_candidate_block_must_agree() {
    let mut runs = equal_runs();
    for run in runs
        .iter_mut()
        .filter(|run| run.block == 3 && run.arm == Arm::B)
    {
        run.samples = samples(25_000, 700);
    }
    let result = agreed("every_candidate_block_must_agree", judge(&runs));
    let mixed = comparison(&result, "p99");
    assert_eq!(
        (
            floats(member(mixed, "candidate")),
            text(member(mixed, "verdict"))
        ),
        (vec![0.0, 0.5], "inconclusive")
    );
    runs.reverse();
    assert_eq!((runs[0].block, runs[15].block), (3, 0));
    let reversed = agreed("every_candidate_block_must_agree/reversed", judge(&runs));
    assert_eq!(
        reversed, result,
        "the blocks are judged in block order whatever the order of the runs"
    );
}

/// Block 3 goes missing. The misses of `runs[13]`, an `A` run, also take arm A past `max_non_hits`, so
/// the verdict stands on that rule too; the missing block shows in `missing_blocks`.
#[test]
fn a_block_position_short_of_position_hits_makes_the_comparison_inconclusive() {
    let missed = Shape {
        stratum: Stratum::Miss,
        ..HIT
    };
    let mut short = samples(999, 200);
    short.extend(shaped(24_001, spread(200), missed));
    for (name, values) in [
        ("no hits", shaped(25_000, spread(200), missed)),
        ("one hit short", short),
    ] {
        let mut runs = equal_runs();
        runs[13].samples = values;
        runs[14].samples = samples(50_000, 200);
        let result = agreed(
            &format!(
                "a_block_position_short_of_position_hits_makes_the_comparison_inconclusive/{name}"
            ),
            judge(&runs),
        );
        assert!(hits(&result, "B") >= 100_000, "{name}");
        assert_eq!(
            *member(comparison(&result, "p99"), "missing_blocks"),
            Value::Array(vec![integer(3)]),
            "{name}"
        );
        assert_eq!(verdict(&result), "inconclusive", "{name}");
    }
}

#[test]
fn residual_owner_hits_leave_the_block_contrasts_unchanged() {
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples
            .extend(shaped(5_000, spread(9_000), Shape { source: 1, ..HIT }));
    }
    let result = agreed(
        "residual_owner_hits_leave_the_block_contrasts_unchanged",
        judge(&runs),
    );
    assert_eq!(
        floats(member(comparison(&result, "p99"), "candidate")),
        [0.0, 0.0]
    );
    assert_eq!((hits(&result, "B"), verdict(&result)), (100_000, "pass"));
    let exchanged = relabeled(&runs);
    assert_eq!(
        (exchanged[9].source, exchanged[9].samples[0].source()),
        (1, 1)
    );
    let routed_to_one = agreed(
        "residual_owner_hits_leave_the_block_contrasts_unchanged/relabeled",
        judge(&exchanged),
    );
    assert_eq!(
        routed_to_one, result,
        "runs routed to source 1 pool their samples of source 1 and set those of source 0 apart"
    );
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples.extend(samples(5_000, 9_000));
    }
    let result = agreed(
        "residual_owner_hits_leave_the_block_contrasts_unchanged/routed",
        judge(&runs),
    );
    assert_eq!(
        floats(member(comparison(&result, "p99"), "candidate")),
        [8.795, 8.795],
        "the same hits of the routed source move every contrast"
    );
}

#[test]
fn a_drift_linear_in_position_cancels_in_either_order() {
    for templates in [TEMPLATES, ["BAAB", "ABBA", "BAAB", "ABBA"]] {
        let mut runs = campaign_runs(0, 0, 25_000, templates);
        for run in &mut runs {
            run.samples = samples(25_000, 200 + 300 * run.slot);
        }
        let result = agreed(
            &format!(
                "a_drift_linear_in_position_cancels_in_either_order/{}",
                templates[0]
            ),
            judge(&runs),
        );
        let p99 = comparison(&result, "p99");
        assert_eq!(
            floats(member(p99, "candidate")),
            [0.0, 0.0],
            "{templates:?}"
        );
        assert_eq!(text(member(p99, "verdict")), "pass", "{templates:?}");
    }
}

#[test]
fn a_generator_limited_run_is_inconclusive_whatever_its_latencies_show() {
    let mut q = qualification();
    protocol(&mut q).insert("max_lag_us", integer(50));
    let mut runs = equal_runs();
    runs[9].samples = shaped(25_000, spread(200), Shape { lag: 100, ..HIT });
    let result = agreed(
        "a_generator_limited_run_is_inconclusive_whatever_its_latencies_show/lag",
        judge_in(&q, "request-weighted", &runs),
    );
    assert_eq!(
        text(member(comparison(&result, "p99"), "verdict")),
        "pass",
        "the lag leaves every latency as it was"
    );
    assert_eq!(verdict(&result), "inconclusive");
    assert_eq!(
        reasons(&result),
        [
            "generator-limited: a request's first attempt lags its intended send by more than 50 us \
             in ['r21']"
        ]
    );
    let mut runs = equal_runs();
    runs[9].samples = shaped(25_000, spread(200), Shape { lag: 50, ..HIT });
    let result = agreed(
        "a_generator_limited_run_is_inconclusive_whatever_its_latencies_show/at the bound",
        judge_in(&q, "request-weighted", &runs),
    );
    assert_eq!(
        (reasons(&result), verdict(&result)),
        (Vec::<&str>::new(), "pass"),
        "a lag of exactly max_lag_us is no limit"
    );
    let mut runs = equal_runs();
    runs[9].samples.extend(shaped(
        1,
        spread(2_000),
        Shape {
            lag: 1_500,
            source: 1,
            ..HIT
        },
    ));
    let result = agreed(
        "a_generator_limited_run_is_inconclusive_whatever_its_latencies_show/a residual sample",
        judge(&runs),
    );
    assert_eq!(
        reasons(&result),
        [
            "generator-limited: a request's first attempt lags its intended send by more than 1000 \
             us in ['r21']"
        ],
        "the limit reads every sample of a run, the residual ones too"
    );
    let mut runs = equal_runs();
    let mut pause = samples(25_000, 200);
    let record = pause[24_990].record();
    pause[24_990] =
        Sample::new(249_900, 251_400, 251_400, 255_000, record, Stratum::Hit, 0).expect("in order");
    for (at, run) in runs.iter_mut().enumerate() {
        if at == 9 {
            run.samples = pause.clone();
        } else if !run.null && run.arm == Arm::B {
            run.samples = samples(25_000, 3_500);
        }
    }
    let result = agreed(
        "a_generator_limited_run_is_inconclusive_whatever_its_latencies_show/pause",
        judge(&runs),
    );
    assert_eq!(
        verdict(&result),
        "inconclusive",
        "a pause on one request in 25,000 limits the run"
    );
    assert!(
        reasons(&result)
            .iter()
            .any(|reason| reason.starts_with("candidate p99"))
    );
}

/// Every candidate GET is first attempted on time, waits 2,000 us for a client slot and ends past the
/// ceilings. The wait is latency the owner caused, so the ceilings fail the cell, and the generator bound
/// reads the first attempt and stays quiet.
#[test]
fn a_candidate_that_backs_up_the_client_slots_fails_on_its_latencies() {
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples = shaped(25_000, spread(3_500), Shape { wait: 2_000, ..HIT });
    }
    let result = agreed(
        "a_candidate_that_backs_up_the_client_slots_fails_on_its_latencies",
        judge(&runs),
    );
    assert_eq!(verdict(&result), "fail", "{:?}", reasons(&result));
    assert!(
        !reasons(&result)
            .iter()
            .any(|reason| reason.starts_with("generator-limited"))
    );
    assert!(
        reasons(&result)
            .iter()
            .any(|reason| reason.starts_with("candidate p99"))
    );
    assert_eq!(
        float(member(member(member(&result, "arms"), "B"), "wait_max")),
        2.0
    );
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples = shaped(25_000, spread(3_500), Shape { lag: 2_000, ..HIT });
    }
    let result = agreed(
        "a_candidate_that_backs_up_the_client_slots_fails_on_its_latencies/lagged",
        judge(&runs),
    );
    assert!(
        reasons(&result)[0].starts_with("generator-limited"),
        "the same 2,000 us as a lag limits the generator"
    );
}

/// `base` with each of `extras` appended to the samples of one candidate-block run of `arm`, in run
/// order.
fn extended(base: &[Run], arm: Arm, extras: Vec<Vec<Sample>>) -> Vec<Run> {
    let mut runs = base.to_vec();
    for (run, extra) in candidate(&mut runs, arm).zip(extras) {
        run.samples.extend(extra);
    }
    runs
}

/// Under a bound of 100, a candidate arm whose 100,000 hits match the main arm's passes with 100 routed
/// non-hit samples and fails with 101 that need every stratum and both runs to reach the count; 101 on the
/// main arm leave the cell inconclusive, and samples of another source count on neither arm.
#[test]
fn routed_non_hits_past_the_bound_fail_the_candidate_whatever_its_hit_latencies_show() {
    let tagged = |stratum, source| Shape {
        stratum,
        source,
        ..HIT
    };
    let refused = |n| shaped(n, spread(150), tagged(Stratum::Refused, 0));
    let mut late = shaped(26, spread(30_000_000), tagged(Stratum::Error, 0));
    late.extend(shaped(25, spread(150), tagged(Stratum::Miss, 0)));
    let cases = [
        (
            "100 candidate GETs refused",
            Arm::B,
            vec![refused(100)],
            "pass",
        ),
        (
            "101 candidate GETs refused, timed out or missed over two runs",
            Arm::B,
            vec![refused(50), late],
            "fail",
        ),
        (
            "101 main GETs refused",
            Arm::A,
            vec![refused(101)],
            "inconclusive",
        ),
        (
            "101 misses of another source",
            Arm::B,
            vec![shaped(101, spread(150), tagged(Stratum::Miss, 1))],
            "pass",
        ),
        (
            "101 misses of the routed source",
            Arm::B,
            vec![shaped(101, spread(150), tagged(Stratum::Miss, 0))],
            "fail",
        ),
    ];
    let base = equal_runs();
    for (name, arm, extras, expected) in cases {
        let result = agreed(
            &format!(
                "routed_non_hits_past_the_bound_fail_the_candidate_whatever_its_hit_latencies_show/{name}"
            ),
            judge(&extended(&base, arm, extras)),
        );
        assert_eq!(hits(&result, "B"), 100_000, "{name}");
        for quantile in ["p90", "p99"] {
            assert_eq!(
                text(member(comparison(&result, quantile), "verdict")),
                "pass",
                "{name}: the hit latencies are the main arm's"
            );
        }
        assert_eq!(verdict(&result), expected, "{name}: {:?}", reasons(&result));
        let reason = format!(
            "arm {} pooled 101 routed non-hit samples, over 100",
            arm.name()
        );
        let expected: Vec<&str> = if expected == "pass" {
            vec![]
        } else {
            vec![&reason]
        };
        assert_eq!(reasons(&result), expected, "{name}");
    }
}

/// A candidate that refuses a fifth of its GETs pools 80,000 hits: the refusals are measured, so the
/// cell fails instead of waiting for more hits. A generator-limited run keeps the cell inconclusive,
/// since its samples do not measure the offered load.
#[test]
fn the_non_hit_bound_binds_a_candidate_short_of_min_hits_but_not_a_generator_limited_run() {
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples = samples(20_000, 200);
        run.samples.extend(shaped(
            5_000,
            spread(150),
            Shape {
                stratum: Stratum::Refused,
                ..HIT
            },
        ));
    }
    let name =
        "the_non_hit_bound_binds_a_candidate_short_of_min_hits_but_not_a_generator_limited_run";
    let result = agreed(&format!("{name}/refusals"), judge(&runs));
    assert_eq!(
        reasons(&result),
        [
            "arm B pooled 80000 hits, under 100000",
            "arm B pooled 20000 routed non-hit samples, over 100",
        ]
    );
    assert_eq!(verdict(&result), "fail");
    runs[0].samples = shaped(25_000, spread(2_000), Shape { lag: 1_001, ..HIT });
    let result = agreed(&format!("{name}/limited"), judge(&runs));
    assert!(
        reasons(&result)[0].starts_with("generator-limited"),
        "{:?}",
        reasons(&result)
    );
    assert_eq!(verdict(&result), "inconclusive");
    let p90 = comparison(&result, "p90");
    assert!(
        float(member(p90, "band")) > float(member(p90, "tolerance")),
        "the null run at 2 ms widens the band past the tolerance: {p90:?}"
    );
}

#[test]
fn a_main_arm_alone_short_of_min_hits_is_inconclusive() {
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::A) {
        run.samples.truncate(24_999);
    }
    let result = agreed(
        "a_main_arm_alone_short_of_min_hits_is_inconclusive",
        judge(&runs),
    );
    assert_eq!(reasons(&result), ["arm A pooled 99996 hits, under 100000"]);
    assert_eq!(verdict(&result), "inconclusive");
}

#[test]
fn a_candidate_arm_alone_short_of_min_hits_is_inconclusive() {
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples.truncate(24_999);
    }
    let result = agreed(
        "a_candidate_arm_alone_short_of_min_hits_is_inconclusive",
        judge(&runs),
    );
    assert_eq!(reasons(&result), ["arm B pooled 99996 hits, under 100000"]);
    assert_eq!(verdict(&result), "inconclusive");
}

#[test]
fn a_p99_regression_alone_fails() {
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples = shaped(25_000, tail, HIT);
    }
    let result = agreed("a_p99_regression_alone_fails", judge(&runs));
    assert_eq!(
        reasons(&result),
        ["p99 regresses past 0.2 ms in every block: [0.3, 0.3]"]
    );
    assert_eq!(verdict(&result), "fail");
}

/// A shift of block 3's `B` runs that one quantile's tolerance takes and the other's does not: 100 us
/// past the p90 tolerance of 50 us, or a p99 300 us past its tolerance of 200 us, leaves that
/// comparison alone inconclusive, since block 2 passes.
#[test]
fn one_candidate_block_alone_off_the_tolerance_leaves_one_comparison_inconclusive() {
    let shifts: [(&str, Latency, &str); 2] = [
        (
            "p90",
            |i| 300 + i % 100,
            "p90 comparison is inconclusive: band 0.0, blocks [0.0, 0.1], missing blocks []",
        ),
        (
            "p99",
            tail,
            "p99 comparison is inconclusive: band 0.0, blocks [0.0, 0.3], missing blocks []",
        ),
    ];
    for (name, latency, reason) in shifts {
        let mut runs = equal_runs();
        for run in runs
            .iter_mut()
            .filter(|run| run.block == 3 && run.arm == Arm::B)
        {
            run.samples = shaped(25_000, latency, HIT);
        }
        let result = agreed(
            &format!(
                "one_candidate_block_alone_off_the_tolerance_leaves_one_comparison_inconclusive/{name}"
            ),
            judge(&runs),
        );
        assert_eq!(reasons(&result), [reason], "{name}");
        assert_eq!(verdict(&result), "inconclusive", "{name}");
    }
}

fn missing_reasons(band: &str, blocks: &str, missing: &str) -> Vec<String> {
    ["p90", "p99"]
        .map(|name| {
            format!(
                "{name} comparison is inconclusive: band {band}, blocks {blocks}, missing blocks {missing}"
            )
        })
        .to_vec()
}

#[test]
fn a_block_with_three_positions_is_missing() {
    let mut runs = equal_runs();
    runs.remove(15);
    runs[12].samples = samples(50_000, 200);
    let result = agreed("a_block_with_three_positions_is_missing", judge(&runs));
    assert_eq!(hits(&result, "B"), 100_000);
    assert_eq!(reasons(&result), missing_reasons("0.0", "[0.0]", "[3]"));
    assert_eq!(verdict(&result), "inconclusive");
}

#[test]
fn a_position_one_hit_short_of_position_hits_leaves_its_block_missing() {
    let mut runs = equal_runs();
    runs[13].samples = samples(999, 200);
    runs[14].samples = samples(50_000, 200);
    let result = agreed(
        "a_position_one_hit_short_of_position_hits_leaves_its_block_missing",
        judge(&runs),
    );
    assert_eq!(reasons(&result), missing_reasons("0.0", "[0.0]", "[3]"));
    let mut runs = equal_runs();
    runs[13].samples = samples(1_000, 200);
    runs[14].samples = samples(50_000, 200);
    let result = judge(&runs);
    assert_eq!(
        (reasons(&result), verdict(&result)),
        (Vec::<&str>::new(), "pass"),
        "a position at exactly position_hits stands"
    );
}

#[test]
fn a_missing_null_block_leaves_the_comparison_inconclusive() {
    let runs: Vec<Run> = equal_runs()
        .into_iter()
        .filter(|run| run.block != 1)
        .collect();
    let result = agreed(
        "a_missing_null_block_leaves_the_comparison_inconclusive",
        judge(&runs),
    );
    assert_eq!(reasons(&result), missing_reasons("0.0", "[0.0, 0.0]", "[]"));
    assert_eq!(floats(member(comparison(&result, "p90"), "null")), [0.0]);
    assert_eq!(float(member(comparison(&result, "p90"), "coverage")), 0.5);
}

#[test]
fn a_missing_candidate_block_leaves_the_comparison_inconclusive() {
    let mut runs: Vec<Run> = equal_runs()
        .into_iter()
        .filter(|run| run.block != 3)
        .collect();
    for run in runs.iter_mut().filter(|run| run.block == 2) {
        run.samples = samples(50_000, 200);
    }
    let result = agreed(
        "a_missing_candidate_block_leaves_the_comparison_inconclusive",
        judge(&runs),
    );
    assert_eq!((hits(&result, "A"), hits(&result, "B")), (100_000, 100_000));
    assert_eq!(reasons(&result), missing_reasons("0.0", "[0.0]", "[]"));
}

#[test]
fn no_null_block_gives_no_band() {
    let runs: Vec<Run> = equal_runs().into_iter().filter(|run| !run.null).collect();
    let result = agreed("no_null_block_gives_no_band", judge(&runs));
    for name in ["p90", "p99"] {
        let compared = comparison(&result, name);
        assert_eq!(*member(compared, "band"), Value::Null, "{name}");
        assert_eq!(float(member(compared, "coverage")), 0.0, "{name}");
    }
    assert_eq!(
        reasons(&result),
        missing_reasons("None", "[0.0, 0.0]", "[]")
    );
}

/// Null block 0's `B` runs 100 us late give a band of 100 us: past the p90 tolerance of 50 us, inside
/// the p99 tolerance of 200 us with each candidate contrast of 0.
#[test]
fn a_band_over_one_tolerance_leaves_that_comparison_alone_inconclusive() {
    let mut runs = equal_runs();
    runs[1].samples = samples(25_000, 300);
    runs[2].samples = samples(25_000, 300);
    let result = agreed(
        "a_band_over_one_tolerance_leaves_that_comparison_alone_inconclusive",
        judge(&runs),
    );
    assert_eq!(
        reasons(&result),
        ["p90 comparison is inconclusive: band 0.1, blocks [0.0, 0.0], missing blocks []"]
    );
    assert_eq!(text(member(comparison(&result, "p99"), "verdict")), "pass");
}

fn raises(name: &str) -> &'static str {
    text(member(recorded(name), "raises"))
}

fn refusal(q: &Value, runs: &[Run]) -> (Kind, String) {
    let refusal = judge_cell(q, &Text::from("request-weighted"), runs)
        .expect_err("the judgment cannot read its input");
    let sentence = refusal.sentence().to_str().expect("UTF-8").to_owned();
    (refusal.kind(), sentence)
}

fn power_of_ten(zeros: usize) -> Value {
    let digits = format!("1{}", "0".repeat(zeros));
    Value::Integer(Integer::from_digits(false, &digits).expect("digits"))
}

/// A tolerance of 10^400 ms holds an exact decimal, so the comparison reads it, but no double writes
/// it, so the cell is a fault; 10^308 ms has a double and the cell is judged.
#[test]
fn a_tolerance_with_no_double_is_a_fault() {
    let mut q = qualification();
    tolerances(&mut q).insert("p90", power_of_ten(400));
    assert_eq!(
        refusal(&q, &equal_runs()),
        (
            Kind::Fault,
            "qualification.protocol.tolerance_ms.p90 has no double".to_owned()
        )
    );
    assert_eq!(
        raises("a_tolerance_with_no_double_is_a_fault"),
        "OverflowError"
    );
    tolerances(&mut q).insert("p90", power_of_ten(308));
    let result = judge_in(&q, "request-weighted", &equal_runs());
    assert_eq!(
        float(member(comparison(&result, "p90"), "tolerance")),
        1e308
    );
    assert_eq!(verdict(&result), "pass");
}

#[test]
fn a_run_with_no_sample_is_a_fault() {
    let mut runs = equal_runs();
    runs[0].samples.clear();
    assert_eq!(
        refusal(&qualification(), &runs),
        (Kind::Fault, "run 'r00' holds no sample".to_owned())
    );
    assert_eq!(raises("a_run_with_no_sample_is_a_fault"), "ValueError");
}

#[test]
fn a_value_the_judgment_reads_and_the_qualification_lacks_is_a_fault_that_names_it() {
    let count = "is no integer from 0 to 18446744073709551615";
    let edits: [(&str, Edit); 13] = [
        ("qualification.protocol is no object: list", |q| {
            object_mut(q).insert("protocol", Value::Array(vec![integer(7)]));
        }),
        (
            "qualification.protocol.tolerance_ms is no object: 0.05",
            |q| {
                protocol(q).insert("tolerance_ms", Value::Float(0.05));
            },
        ),
        (
            "qualification.workloads.request-weighted.records is no list: str",
            |q| {
                spec(q).insert("records", Value::String(Text::from("8192")));
            },
        ),
        ("qualification.protocol.max_lag_us is missing", |q| {
            protocol(q).remove("max_lag_us");
        }),
        (
            "qualification.min_hits is no integer from 0 to 18446744073709551615: 100000.0",
            |q| {
                object_mut(q).insert("min_hits", Value::Float(100_000.0));
            },
        ),
        (
            "qualification.protocol.tolerance_ms.p99 is no finite number: None",
            |q| {
                tolerances(q).insert("p99", Value::Null);
            },
        ),
        (
            "qualification.workloads.request-weighted is no object",
            |q| {
                object_mut(member_mut(q, "workloads")).remove("request-weighted");
            },
        ),
        (
            "qualification.workloads.request-weighted.p99_ms is missing",
            |q| {
                spec(q).remove("p99_ms");
            },
        ),
        (
            "qualification.workloads.request-weighted.p90_ms is no finite number: list",
            |q| {
                spec(q).insert("p90_ms", Value::Array(vec![Value::Float(1.0)]));
            },
        ),
        (
            "qualification.protocol.tolerance_ms.p90 is no finite number: list",
            |q| {
                tolerances(q).insert("p90", Value::Array(vec![Value::Float(0.05)]));
            },
        ),
        ("True", |q| {
            protocol(q).insert("max_lag_us", Value::Bool(true));
        }),
        ("-1", |q| {
            protocol(q).insert(
                "max_non_hits",
                Value::Integer(Integer::from_digits(true, "1").expect("digits")),
            );
        }),
        ("18446744073709551616", |q| {
            protocol(q).insert(
                "position_hits",
                Value::Integer(
                    Integer::from_digits(false, "18446744073709551616").expect("digits"),
                ),
            );
        }),
    ];
    let counted = ["max_lag_us", "max_non_hits", "position_hits"];
    for (at, (sentence, edit)) in edits.into_iter().enumerate() {
        let mut q = qualification();
        edit(&mut q);
        let sentence = match at.checked_sub(10) {
            Some(key) => format!(
                "qualification.protocol.{} {count}: {sentence}",
                counted[key]
            ),
            None => sentence.to_owned(),
        };
        assert_eq!(refusal(&q, &equal_runs()), (Kind::Fault, sentence));
    }
    let refusal = judge_cell(
        &Value::Array(vec![integer(7)]),
        &Text::from("request-weighted"),
        &equal_runs(),
    )
    .expect_err("a qualification that is a list");
    assert_eq!(
        (refusal.kind(), refusal.sentence().to_str()),
        (Kind::Fault, Some("the qualification is no object: list"))
    );
    let judged =
        recorded("a_value_of_another_kind_is_a_fault_where_the_gate_judges/float min_hits");
    assert_eq!(
        (reasons(judged), verdict(judged)),
        (Vec::<&str>::new(), "pass"),
        "the gate compares a `min_hits` of 100000.0 as a number, where the library returns its fault"
    );
}

#[test]
fn compare_gives_the_comparison_the_cell_reports() {
    let runs = campaign_runs(200, 600, 25_000, TEMPLATES);
    let q = qualification();
    let compared = compare(&runs, object(member(&q, "protocol"))).expect("a declared protocol");
    let result = judge(&runs);
    assert_eq!(Value::Object(compared), *member(&result, "comparison"));
}

#[test]
fn pass_needs_every_verdict_to_pass() {
    let named = |names: &[Option<&str>]| -> Vec<Value> {
        names
            .iter()
            .map(|name| name.map_or(Value::Null, |name| Value::String(Text::from(name))))
            .collect()
    };
    assert_eq!(worst(&named(&[Some("pass"), Some("pass")])), "pass");
    for verdicts in [
        vec![],
        vec![Some("pass"), Some("passed")],
        vec![Some("pass"), None],
        vec![Some("pass"), Some("inconclusive")],
    ] {
        assert_eq!(worst(&named(&verdicts)), "inconclusive", "{verdicts:?}");
    }
    assert_eq!(worst(&named(&[Some("fail"), Some("handoff")])), "handoff");
    assert_eq!(
        worst(&named(&[Some("inconclusive"), Some("handoff")])),
        "handoff"
    );
    assert_eq!(worst(&named(&[Some("inconclusive"), Some("fail")])), "fail");
    let Value::Array(rows) = recorded("Verdicts/pass_needs_every_verdict_to_pass") else {
        panic!("the recorded verdicts are a list");
    };
    assert_eq!(rows.len(), 8);
    for row in rows {
        let Value::Array(pair) = row else {
            panic!("a row is the verdicts and their combination");
        };
        let [Value::Array(verdicts), combined] = &pair[..] else {
            panic!("a row is the verdicts and their combination");
        };
        assert_eq!(worst(verdicts), text(combined), "{verdicts:?}");
    }
}

const LADDER: [u64; 3] = [100, 50, 25];

fn shares(pairs: &[(u64, &'static str)]) -> BTreeMap<u64, &'static str> {
    pairs.iter().copied().collect()
}

fn selected(pairs: &[(u64, &'static str)]) -> Value {
    pacing(&LADDER, &shares(pairs)).expect("a ladder selects")
}

#[test]
fn the_first_passing_share_is_selected() {
    let found = [
        selected(&[(100, "pass"), (50, "pass")]),
        selected(&[(100, "fail"), (50, "pass")]),
        selected(&[(100, "fail"), (50, "fail"), (25, "pass")]),
    ];
    let permilles: Vec<&Value> = found
        .iter()
        .map(|found| member(found, "permille"))
        .collect();
    assert_eq!(permilles, [&integer(100), &integer(50), &integer(25)]);
    assert_eq!(
        Value::Array(found.to_vec()),
        *recorded("Pacing/the_first_passing_share_is_selected")
    );
}

#[test]
fn a_share_without_a_verdict_stops_the_ladder() {
    let found = [
        selected(&[]),
        selected(&[(100, "inconclusive"), (50, "pass")]),
        selected(&[(50, "pass")]),
    ];
    for selection in &found {
        assert_eq!(
            text(member(selection, "verdict")),
            "inconclusive",
            "{selection:?}"
        );
    }
    assert_eq!(
        Value::Array(found.to_vec()),
        *recorded("Pacing/a_share_without_a_verdict_stops_the_ladder")
    );
}

#[test]
fn failing_every_share_returns_the_architectural_blocker() {
    let found = selected(&[(100, "fail"), (50, "fail"), (25, "fail")]);
    assert_eq!(text(member(&found, "verdict")), "handoff");
    assert!(text(member(&found, "reason")).contains("25 permille"));
    assert_eq!(
        found,
        *recorded("Pacing/failing_every_share_returns_the_architectural_blocker")
    );
}

#[test]
fn a_handoff_share_stops_the_ladder() {
    let found = selected(&[(100, "fail"), (50, "handoff"), (25, "pass")]);
    assert_eq!(text(member(&found, "verdict")), "inconclusive");
    assert_eq!(found, *recorded("Pacing/a_handoff_share_stops_the_ladder"));
}

#[test]
fn an_empty_ladder_gives_no_selection() {
    assert_eq!(pacing(&[], &shares(&[])), None);
    assert_eq!(pacing(&[], &shares(&[(100, "pass")])), None);
    assert!(pacing(&[100], &shares(&[(100, "pass")])).is_some());
    assert_eq!(
        raises("Pacing/an_empty_ladder_gives_no_selection"),
        "IndexError"
    );
}

/// A candidate block 4 of three or of five positions is missing, while blocks 2 and 3 keep the
/// candidate contrasts at `blocks`.
#[test]
fn a_block_with_other_than_four_positions_alone_is_missing() {
    for (name, pattern) in [("three", "ABB"), ("five", "ABBAA")] {
        let mut runs = equal_runs();
        for (slot, letter) in (0_u64..).zip(pattern.chars()) {
            let arm = if letter == 'A' { Arm::A } else { Arm::B };
            runs.push(run(4, slot, arm, samples(25_000, 200), false));
        }
        let result = agreed(
            &format!("a_block_with_other_than_four_positions_alone_is_missing/{name}"),
            judge(&runs),
        );
        assert_eq!(
            reasons(&result),
            missing_reasons("0.0", "[0.0, 0.0]", "[4]"),
            "{name}"
        );
    }
}

#[test]
fn a_position_short_of_position_hits_alone_leaves_its_block_missing() {
    let mut runs = equal_runs();
    for (slot, arm) in (0_u64..).zip([Arm::A, Arm::B, Arm::B, Arm::A]) {
        let n = if slot == 1 { 999 } else { 25_000 };
        runs.push(run(4, slot, arm, samples(n, 200), false));
    }
    let result = agreed(
        "a_position_short_of_position_hits_alone_leaves_its_block_missing",
        judge(&runs),
    );
    assert_eq!(
        reasons(&result),
        missing_reasons("0.0", "[0.0, 0.0]", "[4]")
    );
}

/// Null block 0's `B` runs 50 us late give a band of exactly the p90 tolerance, which does not exceed
/// it, so each comparison passes.
#[test]
fn a_band_at_exactly_the_tolerance_passes() {
    let mut runs = equal_runs();
    runs[1].samples = samples(25_000, 250);
    runs[2].samples = samples(25_000, 250);
    let result = agreed("a_band_at_exactly_the_tolerance_passes", judge(&runs));
    assert_eq!(float(member(comparison(&result, "p90"), "band")), 0.05);
    assert_eq!(verdict(&result), "pass");
}

/// Five comparisons that exact decimals decide and doubles would not. On the pass side: a written
/// contrast of 0.1 ms and band of 0.2 ms against a p99 tolerance of 0.3 ms, where `0.1 + 0.2 <= 0.3`
/// is false in doubles, and a written contrast of 1.001 ms against a p90 tolerance of 1.001 ms, whose
/// double times 1,000 is below 1,001. On the fail side: a contrast of 0.4 ms less a band of 0.1 ms
/// against 0.3 ms, where `0.4 - 0.1 > 0.3` holds in doubles, and a p99 contrast of 1.041 ms less a band
/// of 0.04 ms against 1.001 ms, whose double times 2,000 is below the doubled difference of 2,002 us.
/// At the band guard: a band half a microsecond over a tolerance of 2^53 ms, which writes the same
/// double.
#[test]
fn the_comparison_is_exact_where_doubles_would_round() {
    let mut q = qualification();
    tolerances(&mut q).insert("p99", Value::Float(0.3));
    let mut runs = campaign_runs(200, 300, 25_000, TEMPLATES);
    runs[1].samples = samples(25_000, 400);
    runs[2].samples = samples(25_000, 400);
    let result = agreed(
        "the_comparison_is_exact_where_doubles_would_round/band and contrast",
        judge_in(&q, "request-weighted", &runs),
    );
    let p99 = comparison(&result, "p99");
    assert_eq!(
        (
            float(member(p99, "band")),
            floats(member(p99, "candidate")),
            text(member(p99, "verdict"))
        ),
        (0.2, vec![0.1, 0.1], "pass")
    );
    let mut q = qualification();
    tolerances(&mut q).insert("p90", Value::Float(1.001));
    let result = agreed(
        "the_comparison_is_exact_where_doubles_would_round/tolerance",
        judge_in(
            &q,
            "request-weighted",
            &campaign_runs(200, 1_201, 25_000, TEMPLATES),
        ),
    );
    let p90 = comparison(&result, "p90");
    assert_eq!(floats(member(p90, "candidate")), [1.001, 1.001]);
    assert_eq!(text(member(p90, "verdict")), "pass");
    let mut q = qualification();
    for name in ["p90", "p99"] {
        tolerances(&mut q).insert(name, Value::Float(0.3));
    }
    let mut runs = campaign_runs(200, 600, 25_000, TEMPLATES);
    runs[1].samples = samples(25_000, 300);
    runs[2].samples = samples(25_000, 300);
    let result = agreed(
        "the_comparison_is_exact_where_doubles_would_round/fail side",
        judge_in(&q, "request-weighted", &runs),
    );
    for name in ["p90", "p99"] {
        let one = comparison(&result, name);
        assert_eq!(
            (
                float(member(one, "band")),
                floats(member(one, "candidate")),
                text(member(one, "verdict"))
            ),
            (0.1, vec![0.4, 0.4], "inconclusive"),
            "{name}: a contrast of 0.4 ms less a band of 0.1 ms is exactly the tolerance, not over it"
        );
    }
    let mut q = qualification();
    tolerances(&mut q).insert("p99", Value::Float(1.001));
    let mut runs = equal_runs();
    runs[1].samples = samples(25_000, 240);
    runs[2].samples = samples(25_000, 240);
    for run in candidate(&mut runs, Arm::B) {
        run.samples = shaped(
            25_000,
            |i| 200 + i % 100 + if i % 100 >= 98 { 1_041 } else { 0 },
            HIT,
        );
    }
    let result = agreed(
        "the_comparison_is_exact_where_doubles_would_round/fail side scaled",
        judge_in(&q, "request-weighted", &runs),
    );
    let p99 = comparison(&result, "p99");
    assert_eq!(
        (
            float(member(p99, "band")),
            floats(member(p99, "candidate")),
            text(member(p99, "verdict"))
        ),
        (0.04, vec![1.041, 1.041], "inconclusive")
    );
    assert!(
        float(member(p99, "tolerance")) * 2000.0 < 2002.0,
        "the tolerance's double times 2,000 lies below the doubled difference"
    );
    assert_eq!(text(member(comparison(&result, "p90"), "verdict")), "pass");
    assert_eq!(verdict(&result), "inconclusive");
    let mut q = qualification();
    for name in ["p90", "p99"] {
        tolerances(&mut q).insert(name, integer(1 << 53));
    }
    let mut runs = campaign_runs(0, 0, 25_000, TEMPLATES);
    runs[1].samples = samples(25_000, (1 << 53) * 1000);
    runs[2].samples = samples(25_000, (1 << 53) * 1000 + 1);
    for run in runs.iter_mut().filter(|run| !run.null) {
        let latency = if run.arm == Arm::A { 200 } else { 100 };
        run.samples = samples(25_000, latency);
    }
    let result = agreed(
        "the_comparison_is_exact_where_doubles_would_round/band guard",
        judge_in(&q, "request-weighted", &runs),
    );
    for name in ["p90", "p99"] {
        let one = comparison(&result, name);
        assert_eq!(
            float(member(one, "band")),
            float(member(one, "tolerance")),
            "{name}: the band and the tolerance write one double"
        );
        assert_eq!(
            (
                floats(member(one, "candidate")),
                text(member(one, "verdict"))
            ),
            (vec![-0.1, -0.1], "inconclusive"),
            "{name}: a band half a microsecond over the tolerance exceeds it"
        );
    }
}

/// A p90 ceiling of 2.007 ms, whose double times 1,000 is above 2,007, binds a p90 of exactly 2,007 us.
#[test]
fn a_ceiling_is_compared_exactly_where_doubles_would_round() {
    let mut q = qualification();
    spec(&mut q).insert("p90_ms", Value::Float(2.007));
    let mut runs = campaign_runs(0, 0, 25_000, TEMPLATES);
    for run in &mut runs {
        run.samples = shaped(25_000, |i| if i % 100 >= 89 { 2_007 } else { 100 }, HIT);
    }
    let result = agreed(
        "a_ceiling_is_compared_exactly_where_doubles_would_round",
        judge_in(&q, "request-weighted", &runs),
    );
    assert_eq!(
        reasons(&result),
        ["candidate p90 2.007 ms is not below the absolute 2.007 ms"]
    );
    assert_eq!(verdict(&result), "fail");
    let mut q = qualification();
    for key in ["p90_ms", "p99_ms"] {
        spec(&mut q).insert(key, integer((1 << 53) + 1));
    }
    for run in &mut runs {
        run.samples = shaped(25_000, |_| 9_007_199_254_740_992_000, HIT);
    }
    let result = agreed(
        "a_ceiling_is_compared_exactly_where_doubles_would_round/one double",
        judge_in(&q, "request-weighted", &runs),
    );
    assert_eq!(
        (reasons(&result), verdict(&result)),
        (Vec::<&str>::new(), "pass"),
        "a p90 of 2^53 ms lies below a ceiling of 2^53 + 1 ms, though both write one double"
    );
    let name = "a_ceiling_is_compared_exactly_where_doubles_would_round";
    let mut q = qualification();
    spec(&mut q).insert("p90_ms", Value::Float(0.2894));
    let result = agreed(
        &format!("{name}/fractional"),
        judge_in(&q, "request-weighted", &equal_runs()),
    );
    assert_eq!(
        (reasons(&result), verdict(&result)),
        (Vec::<&str>::new(), "pass"),
        "a p90 of 289 us lies below a ceiling of 289.4 us"
    );
    spec(&mut q).insert("p90_ms", Value::Float(0.289));
    let result = agreed(
        &format!("{name}/whole"),
        judge_in(&q, "request-weighted", &equal_runs()),
    );
    assert_eq!(
        reasons(&result),
        ["candidate p90 0.289 ms is not below the absolute 0.289 ms"]
    );
}

/// A candidate arm short of `min_hits` whose latencies sit past both ceilings gives no ceiling reason,
/// so the cell is inconclusive on the shortfall.
#[test]
fn a_short_candidate_arm_leaves_its_ceilings_unjudged() {
    let mut runs = campaign_runs(200, 3_500, 25_000, TEMPLATES);
    for run in candidate(&mut runs, Arm::B) {
        run.samples.truncate(24_999);
    }
    let result = agreed(
        "a_short_candidate_arm_leaves_its_ceilings_unjudged",
        judge(&runs),
    );
    assert!(
        !reasons(&result)
            .iter()
            .any(|reason| reason.starts_with("candidate")),
        "{:?}",
        reasons(&result)
    );
    assert_eq!(verdict(&result), "inconclusive");
    let result = agreed(
        "a_short_candidate_arm_leaves_its_ceilings_unjudged/whole",
        judge(&campaign_runs(200, 3_500, 25_000, TEMPLATES)),
    );
    let ceilings: Vec<&str> = reasons(&result)
        .into_iter()
        .filter(|reason| reason.starts_with("candidate"))
        .collect();
    assert_eq!(
        ceilings,
        [
            "candidate p90 3.589 ms is not below the absolute 1.0 ms",
            "candidate p99 3.598 ms is not below the absolute 3.0 ms",
        ],
        "the same arm with every hit is judged against its ceilings"
    );
}

/// Candidate `B` runs whose every sample ends at 2^64 - 1 us give a block contrast near 2^65 us, past
/// a `u64` and an `i64`.
#[test]
fn a_contrast_past_a_u64_is_exact() {
    let mut runs = campaign_runs(0, 0, 25_000, TEMPLATES);
    for run in candidate(&mut runs, Arm::B) {
        run.samples = shaped(25_000, |i| u64::MAX - 10 * i, HIT);
    }
    let result = agreed("a_contrast_past_a_u64_is_exact", judge(&runs));
    assert_eq!(
        floats(member(comparison(&result, "p99"), "candidate")),
        [1.844_674_407_370_954_8e16, 1.844_674_407_370_954_8e16]
    );
    assert_eq!(verdict(&result), "fail");
}

#[test]
fn a_faster_candidate_passes() {
    let result = agreed(
        "a_faster_candidate_passes",
        judge(&campaign_runs(600, 200, 25_000, TEMPLATES)),
    );
    assert_eq!(
        floats(member(comparison(&result, "p90"), "candidate")),
        [-0.4, -0.4]
    );
    assert_eq!(verdict(&result), "pass");
}

#[test]
fn missing_blocks_list_the_candidate_blocks_first() {
    let mut runs = equal_runs();
    runs.remove(15);
    runs.remove(3);
    let result = agreed(
        "missing_blocks_list_the_candidate_blocks_first",
        judge(&runs),
    );
    assert_eq!(
        *member(comparison(&result, "p99"), "missing_blocks"),
        Value::Array(vec![integer(3), integer(0)])
    );
}

/// Both arms past `max_non_hits`, both candidate ceilings breached and both comparisons failing give
/// the reasons in the order of the rules: excess `A`, excess `B`, ceiling p90, ceiling p99, then each
/// comparison.
#[test]
fn the_reasons_keep_the_order_of_the_rules() {
    let mut runs = campaign_runs(200, 3_500, 25_000, TEMPLATES);
    let refused = Shape {
        stratum: Stratum::Refused,
        ..HIT
    };
    for run in runs.iter_mut().filter(|run| !run.null) {
        run.samples.extend(shaped(101, spread(150), refused));
    }
    let result = agreed("the_reasons_keep_the_order_of_the_rules", judge(&runs));
    let words: Vec<String> = reasons(&result)
        .iter()
        .map(|reason| reason.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        words,
        [
            "arm A",
            "arm B",
            "candidate p90",
            "candidate p99",
            "p90 regresses",
            "p99 regresses"
        ]
    );
}

/// Candidate `B` runs 50 and 51 us late give each block a contrast of 50.5 us, and 50 and 49 us late
/// one of 49.5 us. Against a p90 tolerance of 50 us the first fails and the second passes; the first
/// passes a tolerance of exactly 50.5 us and fails one of 50.4 us. Runs 51 us late give a contrast of
/// 51 us, which fails the tolerance of 50.5 us that a rounding to whole microseconds would raise to it.
#[test]
fn a_contrast_of_half_a_microsecond_decides_exactly() {
    let rows = [
        ("over", [250, 251], 0.05, "fail", [0.0505, 0.0505]),
        ("under", [250, 249], 0.05, "pass", [0.0495, 0.0495]),
        (
            "at a fractional tolerance",
            [250, 251],
            0.0505,
            "pass",
            [0.0505, 0.0505],
        ),
        (
            "over a fractional tolerance",
            [250, 251],
            0.0504,
            "fail",
            [0.0505, 0.0505],
        ),
        (
            "just over a fractional tolerance",
            [251, 251],
            0.0505,
            "fail",
            [0.051, 0.051],
        ),
    ];
    for (name, late, tolerance, expected, contrasts) in rows {
        let mut q = qualification();
        tolerances(&mut q).insert("p90", Value::Float(tolerance));
        let mut runs = equal_runs();
        for (at, latency) in [9, 10, 12, 15].into_iter().zip(late.into_iter().cycle()) {
            runs[at].samples = samples(25_000, latency);
        }
        let result = agreed(
            &format!("a_contrast_of_half_a_microsecond_decides_exactly/{name}"),
            judge_in(&q, "request-weighted", &runs),
        );
        let p90 = comparison(&result, "p90");
        assert_eq!(
            (
                floats(member(p90, "candidate")),
                text(member(p90, "verdict"))
            ),
            (contrasts.to_vec(), expected),
            "{name}"
        );
        assert_eq!(
            text(member(comparison(&result, "p99"), "verdict")),
            "pass",
            "{name}"
        );
        assert_eq!(verdict(&result), expected, "{name}");
    }
}

/// One null `B` run 1 us late gives a band of 0.5 us. A candidate contrast of exactly the p90
/// tolerance then neither passes with the band nor fails by it.
#[test]
fn a_band_of_half_a_microsecond_decides_exactly() {
    let mut runs = campaign_runs(200, 250, 25_000, TEMPLATES);
    runs[1].samples = samples(25_000, 201);
    let result = agreed("a_band_of_half_a_microsecond_decides_exactly", judge(&runs));
    assert_eq!(
        reasons(&result),
        ["p90 comparison is inconclusive: band 0.0005, blocks [0.05, 0.05], missing blocks []"]
    );
    assert_eq!(text(member(comparison(&result, "p99"), "verdict")), "pass");
    assert_eq!(verdict(&result), "inconclusive");
}

/// Null block 0 has a contrast of 20 us and null block 1 one of -50.5 us, so the band is 50.5 us, past
/// the p90 tolerance of 50 us. Each candidate contrast of -1 us would pass with the first block's
/// 20 us, or with a band of 50 us.
#[test]
fn the_band_is_the_widest_null_contrast_of_any_null_block() {
    let mut runs = equal_runs();
    for (at, latency) in [(1, 220), (2, 220), (5, 250), (6, 251)] {
        runs[at].samples = samples(25_000, latency);
    }
    for run in candidate(&mut runs, Arm::A) {
        run.samples = samples(25_000, 201);
    }
    let result = agreed(
        "the_band_is_the_widest_null_contrast_of_any_null_block",
        judge(&runs),
    );
    let p90 = comparison(&result, "p90");
    assert_eq!(floats(member(p90, "null")), [0.02, -0.0505]);
    assert_eq!(
        reasons(&result),
        ["p90 comparison is inconclusive: band 0.0505, blocks [-0.001, -0.001], missing blocks []"]
    );
    assert_eq!(text(member(comparison(&result, "p99"), "verdict")), "pass");
    assert_eq!(verdict(&result), "inconclusive");
}

/// With no null block declared and none run, the counts agree and no block is missing, so the absent
/// band alone leaves each comparison inconclusive.
#[test]
fn no_null_block_declared_and_none_run_gives_no_band() {
    let mut q = qualification();
    protocol(&mut q).insert("null_blocks", integer(0));
    let runs: Vec<Run> = equal_runs().into_iter().filter(|run| !run.null).collect();
    let result = agreed(
        "no_null_block_declared_and_none_run_gives_no_band",
        judge_in(&q, "request-weighted", &runs),
    );
    for name in ["p90", "p99"] {
        let compared = comparison(&result, name);
        assert_eq!(*member(compared, "band"), Value::Null, "{name}");
        assert_eq!(float(member(compared, "coverage")), 0.0, "{name}");
    }
    assert_eq!(
        reasons(&result),
        missing_reasons("None", "[0.0, 0.0]", "[]")
    );
    assert_eq!(verdict(&result), "inconclusive");
}

/// A complete fifth block beside the campaign's four. As a candidate block it passes where three
/// candidate blocks are declared and is one too many where two are; as a null block it is one too
/// many of that kind. No block is missing in any of the three.
#[test]
fn each_declared_count_binds_its_own_kind_of_block() {
    let fifth = |null: bool| -> Vec<Run> {
        (0_u64..)
            .zip([Arm::A, Arm::B, Arm::B, Arm::A])
            .map(|(slot, arm)| run(4, slot, arm, samples(25_000, 200), null))
            .collect()
    };
    let name = "each_declared_count_binds_its_own_kind_of_block";
    let mut q = qualification();
    protocol(&mut q).insert("blocks", integer(3));
    let mut runs = equal_runs();
    runs.extend(fifth(false));
    let result = agreed(
        &format!("{name}/three candidate blocks declared"),
        judge_in(&q, "request-weighted", &runs),
    );
    assert_eq!(
        (reasons(&result), verdict(&result)),
        (Vec::<&str>::new(), "pass"),
        "two null blocks and three candidate blocks, as declared"
    );
    let result = agreed(&format!("{name}/a candidate block over"), judge(&runs));
    assert_eq!(
        reasons(&result),
        missing_reasons("0.0", "[0.0, 0.0, 0.0]", "[]")
    );
    let mut runs = equal_runs();
    runs.extend(fifth(true));
    let result = agreed(&format!("{name}/a null block over"), judge(&runs));
    assert_eq!(reasons(&result), missing_reasons("0.0", "[0.0, 0.0]", "[]"));
    assert_eq!(
        floats(member(comparison(&result, "p90"), "null")),
        [0.0, 0.0, 0.0]
    );
}

/// One `A` run with 101 of its hits refused and one `B` run with one: both arms fall short of
/// `min_hits` and arm `A` alone passes `max_non_hits`. The shortfalls of both arms come before the
/// excess of arm `A`.
#[test]
fn a_short_candidate_arm_is_reported_before_an_excess_main_arm() {
    let refused = |n| {
        let shape = Shape {
            stratum: Stratum::Refused,
            ..HIT
        };
        shaped(n, spread(150), shape)
    };
    let mut runs = equal_runs();
    runs[8].samples.truncate(25_000 - 101);
    runs[8].samples.extend(refused(101));
    runs[9].samples.truncate(25_000 - 1);
    runs[9].samples.extend(refused(1));
    assert_eq!((runs[8].arm, runs[9].arm), (Arm::A, Arm::B));
    let result = agreed(
        "a_short_candidate_arm_is_reported_before_an_excess_main_arm",
        judge(&runs),
    );
    assert_eq!(
        reasons(&result),
        [
            "arm A pooled 99899 hits, under 100000",
            "arm B pooled 99999 hits, under 100000",
            "arm A pooled 101 routed non-hit samples, over 100",
        ]
    );
    assert_eq!(verdict(&result), "inconclusive");
}

/// A run id that holds U+0378, which Unicode 13.0 does not assign, is written as it is in the
/// generator limit's reason, where the gate writes the escape `\u0378`. The rest of the result is the
/// gate's.
#[test]
fn a_run_id_with_an_unassigned_code_point_is_written_as_it_is() {
    let mut runs = equal_runs();
    runs[9].id = Text::from("r\u{378}");
    runs[9].samples = shaped(25_000, spread(2_000), Shape { lag: 1_001, ..HIT });
    let result = judge(&runs);
    let recorded = recorded("a_run_id_with_an_unassigned_code_point_is_written_as_it_is");
    let limit = "generator-limited: a request's first attempt lags its intended send by more than \
                 1000 us in";
    assert_eq!(reasons(&result)[0], format!("{limit} ['r\u{378}']"));
    assert_eq!(reasons(recorded)[0], format!("{limit} ['r\\u0378']"));
    assert_eq!(reasons(&result)[1..], reasons(recorded)[1..]);
    for key in ["arms", "comparison", "verdict"] {
        assert!(same(member(&result, key), member(recorded, key)), "{key}");
    }
    assert_eq!(verdict(&result), "inconclusive");
}

fn compared(name: &str) -> &'static Value {
    recorded(&format!("Compare/{name}"))
}

fn declared_protocol(edit: impl FnOnce(&mut Object)) -> Object {
    let mut q = qualification();
    edit(protocol(&mut q));
    protocol(&mut q).clone()
}

/// A null block and a candidate block are both numbered 0 and both 1, each with the two arms at each
/// of two slots and one hit a position, and block 1 is given first. Block 0's `B` positions are 10 us
/// late in the null block and 30 us late in the candidate block. Grouping by the block number alone
/// would mix the two kinds, and by the slot alone would leave two positions a block.
#[test]
fn blocks_and_positions_are_grouped_by_both_parts_of_their_keys() {
    let mut runs = Vec::new();
    for null in [false, true] {
        for block in [1, 0] {
            for slot in [0, 1] {
                for arm in [Arm::A, Arm::B] {
                    let late = if arm == Arm::B && block == 0 {
                        if null { 10 } else { 30 }
                    } else {
                        0
                    };
                    runs.push(run(block, slot, arm, samples(1, 100 + late), null));
                }
            }
        }
    }
    let protocol = declared_protocol(|protocol| protocol.insert("position_hits", integer(1)));
    let found = Value::Object(compare(&runs, &protocol).expect("a declared protocol"));
    let name = "blocks_and_positions_are_grouped_by_both_parts_of_their_keys";
    assert!(same(&found, compared(name)), "{found:?}");
    for quantile in ["p90", "p99"] {
        let one = member(&found, quantile);
        assert_eq!(floats(member(one, "null")), [0.01, 0.0], "{quantile}");
        assert_eq!(floats(member(one, "candidate")), [0.03, 0.0], "{quantile}");
        assert_eq!(
            *member(one, "missing_blocks"),
            Value::Array(vec![]),
            "{quantile}"
        );
        assert_eq!(text(member(one, "verdict")), "pass", "{quantile}");
    }
}

/// With no candidate block declared and none run, every rule over the candidate contrasts holds of
/// none. The two null blocks are complete, number `null_blocks` and give a band of 0 within the
/// tolerance, so the comparison passes. With two candidate blocks declared and none run it is
/// inconclusive.
#[test]
fn no_candidate_block_declared_and_none_run_passes() {
    let runs: Vec<Run> = equal_runs().into_iter().filter(|run| run.null).collect();
    let protocol = declared_protocol(|protocol| protocol.insert("blocks", integer(0)));
    let found = Value::Object(compare(&runs, &protocol).expect("a declared protocol"));
    let name = "no_candidate_block_declared_and_none_run_passes";
    assert!(same(&found, compared(name)), "{found:?}");
    assert_eq!(text(member(member(&found, "p90"), "verdict")), "pass");
    let two = compare(&runs, &declared_protocol(|_| {})).expect("a declared protocol");
    assert_eq!(
        text(member(member(&Value::Object(two), "p90"), "verdict")),
        "inconclusive"
    );
}

/// A `position_hits` of 0 admits a block whose one position holds routed misses and no routed hit,
/// and that position has no quantile. With a floor of 1 the block is missing and the comparison is
/// read.
#[test]
fn a_position_with_no_hit_under_a_position_hits_of_zero_is_a_fault() {
    let mut runs = equal_runs();
    runs[13].samples = shaped(
        25_000,
        spread(200),
        Shape {
            stratum: Stratum::Miss,
            ..HIT
        },
    );
    let protocol = declared_protocol(|protocol| protocol.insert("position_hits", integer(0)));
    let refusal = compare(&runs, &protocol).expect_err("a position without a quantile");
    assert_eq!(refusal.kind(), Kind::Fault);
    assert_eq!(
        refusal.sentence().to_str(),
        Some("block 3 holds a position with no routed hit")
    );
    assert_eq!(
        text(member(
            compared("a_position_with_no_hit_under_a_position_hits_of_zero_is_a_fault"),
            "raises"
        )),
        "IndexError"
    );
    let protocol = declared_protocol(|protocol| protocol.insert("position_hits", integer(1)));
    let found = compare(&runs, &protocol).expect("the block is missing");
    assert_eq!(
        *member(member(&Value::Object(found), "p90"), "missing_blocks"),
        Value::Array(vec![integer(3)])
    );
}

/// A `min_hits` of 0 sends a candidate arm of routed misses alone to its ceilings, where it has no
/// quantile. With the committed `min_hits` the arm is short and the cell is judged.
#[test]
fn a_candidate_arm_with_no_hit_under_a_min_hits_of_zero_is_a_fault() {
    let mut runs = equal_runs();
    for run in candidate(&mut runs, Arm::B) {
        run.samples = shaped(
            25_000,
            spread(200),
            Shape {
                stratum: Stratum::Miss,
                ..HIT
            },
        );
    }
    let mut q = qualification();
    object_mut(&mut q).insert("min_hits", integer(0));
    assert_eq!(
        refusal(&q, &runs),
        (
            Kind::Fault,
            "arm B pools no hit to take its p90 of".to_owned()
        )
    );
    assert_eq!(
        raises("a_candidate_arm_with_no_hit_under_a_min_hits_of_zero_is_a_fault"),
        "IndexError"
    );
    let result = judge(&runs);
    assert_eq!(reasons(&result)[0], "arm B pooled 0 hits, under 100000");
}

/// A value of another kind is named by its type alone, whatever it holds: a list nested 200 deep, an
/// object and a text of 100,000 characters each give a sentence of the path and the type's name. A
/// number is written in full.
#[test]
fn a_fault_names_a_text_a_list_or_an_object_by_its_type_alone() {
    let mut nested = Value::Array(vec![integer(7)]);
    for _ in 0..200 {
        nested = Value::Array(vec![nested]);
    }
    let mut holder = Object::new();
    holder.insert("marker", integer(7));
    let count = "is no integer from 0 to 18446744073709551615";
    let rows = [
        (nested, "list"),
        (Value::Object(holder), "dict"),
        (Value::String(Text::from("7".repeat(100_000))), "str"),
        (Value::Float(7.5), "7.5"),
    ];
    for (value, kind) in rows {
        let mut q = qualification();
        protocol(&mut q).insert("max_lag_us", value);
        let (found, sentence) = refusal(&q, &equal_runs());
        assert_eq!(found, Kind::Fault, "{kind}");
        assert_eq!(
            sentence,
            format!("qualification.protocol.max_lag_us {count}: {kind}")
        );
    }
}

/// Null block 0's `B` run at slot 1 holds 24,000 routed misses beside its hits. With 999 routed hits
/// and a thousandth hit of another source the position is short of `position_hits` and block 0 is
/// missing; with the thousandth hit routed it is complete and the cell passes.
#[test]
fn a_null_position_short_of_position_hits_leaves_its_block_missing() {
    let missed = Shape {
        stratum: Stratum::Miss,
        ..HIT
    };
    let name = "a_null_position_short_of_position_hits_leaves_its_block_missing";
    for (row, routed, expected, missing) in [
        ("residual", 999, "inconclusive", vec![integer(0)]),
        ("routed", 1_000, "pass", vec![]),
    ] {
        let mut runs = equal_runs();
        let mut values = samples(routed, 200);
        if routed == 999 {
            values.extend(shaped(1, spread(200), Shape { source: 1, ..HIT }));
        }
        values.extend(shaped(24_000, spread(200), missed));
        runs[1].samples = values;
        let result = agreed(&format!("{name}/{row}"), judge(&runs));
        assert_eq!(verdict(&result), expected, "{row}");
        for quantile in ["p90", "p99"] {
            assert_eq!(
                *member(comparison(&result, quantile), "missing_blocks"),
                Value::Array(missing.clone()),
                "{row} {quantile}"
            );
        }
    }
}

/// A null run and a candidate run both lag past `max_lag_us`. The generator limit's reason names their
/// ids in the order of the runs, the null run's first and then, with the runs reversed, last.
#[test]
fn the_limited_run_ids_keep_the_order_of_the_runs() {
    let mut runs = equal_runs();
    for at in [1, 9] {
        runs[at].samples = shaped(25_000, spread(2_000), Shape { lag: 1_001, ..HIT });
    }
    let limit = "generator-limited: a request's first attempt lags its intended send by more than \
                 1000 us in";
    let name = "the_limited_run_ids_keep_the_order_of_the_runs";
    let forward = agreed(&format!("{name}/forward"), judge(&runs));
    assert_eq!(reasons(&forward)[0], format!("{limit} ['r01', 'r21']"));
    runs.reverse();
    let reversed = agreed(&format!("{name}/reversed"), judge(&runs));
    assert_eq!(reasons(&reversed)[0], format!("{limit} ['r21', 'r01']"));
    assert_eq!(verdict(&reversed), "inconclusive");
}

/// A contrast of 2^53 + 3 doubled microseconds writes the double nearest its exact half thousandth,
/// which the gate writes as 4503599627370.497; the contrast turned to a double first and divided would
/// give 4503599627370.498.
#[test]
fn a_written_contrast_rounds_once_from_its_exact_value() {
    let contrast = (1_i128 << 53) + 3;
    assert_eq!(half_ms(contrast), 4_503_599_627_370.497);
    assert_eq!(half_ms(-contrast), -4_503_599_627_370.497);
    assert_ne!(
        (contrast as f64 / 2000.0).to_bits(),
        half_ms(contrast).to_bits()
    );
}

/// A block count of null, which the gate's check leaves as an open item, makes each of the gate's
/// comparisons inconclusive, since no count of contrasts equals it; the library returns a fault that
/// names the count.
#[test]
fn a_block_count_of_null_is_a_fault() {
    for key in ["null_blocks", "blocks"] {
        let protocol = declared_protocol(|protocol| protocol.insert(key, Value::Null));
        let refusal = compare(&equal_runs(), &protocol).expect_err(key);
        assert_eq!(refusal.kind(), Kind::Fault, "{key}");
        assert_eq!(
            refusal.sentence().to_str(),
            Some(&*format!(
                "qualification.protocol.{key} is no integer from 0 to 18446744073709551615: None"
            )),
        );
        let gate = compared(&format!("a_block_count_of_null_is_a_fault/{key}"));
        for quantile in ["p90", "p99"] {
            assert_eq!(
                text(member(member(gate, quantile), "verdict")),
                "inconclusive",
                "{key} {quantile}"
            );
        }
    }
}

/// Small runs of four samples under a `position_hits` of 1, so every block is complete. Each
/// reservation the allocator refuses, counted from the first, ends the judgment in a fault that names
/// a list: first the arms' lists, then a block position's hit latencies. With every reservation
/// granted the same runs are judged as with no count at all.
#[test]
fn a_refused_reservation_ends_the_judgment_in_a_fault_that_names_the_list() {
    let runs = campaign_runs(200, 200, 4, TEMPLATES);
    let mut q = qualification();
    protocol(&mut q).insert("position_hits", integer(1));
    let workload = Text::from("request-weighted");
    let mut sentences = Vec::new();
    let judged =
        (0..1_000).find_map(
            |grants| match granting(grants, || judge_cell(&q, &workload, &runs)) {
                Ok(result) => Some(result),
                Err(refusal) => {
                    assert_eq!(refusal.kind(), Kind::Fault, "{grants}");
                    let sentence = refusal.sentence().to_str().expect("UTF-8").to_owned();
                    assert!(sentence.ends_with(" do not fit in memory"), "{sentence}");
                    sentences.push(sentence);
                    None
                }
            },
        );
    let judged = judged.expect("a count of grants that admits every reservation");
    assert_eq!(
        sentences[0],
        "an arm's residual samples do not fit in memory"
    );
    let position = "a block position's hit latencies do not fit in memory";
    assert_eq!(
        sentences.last().map(String::as_str),
        Some(position),
        "the comparison reserves last"
    );
    assert_eq!(
        sentences
            .iter()
            .filter(|sentence| *sentence == position)
            .count(),
        16,
        "one reservation for each position of four blocks"
    );
    assert_eq!(judged, judge_in(&q, "request-weighted", &runs));
    let protocol = object(member(&q, "protocol"));
    let refusal = granting(0, || compare(&runs, protocol)).expect_err("no grant");
    assert_eq!(refusal.sentence().to_str(), Some(position));
}

/// Sixteen runs of two hits a position under a `position_hits` of 2, with twelve reservations granted:
/// one for each position of three complete blocks. Where candidate block 3 holds a position one hit
/// short, or three positions, the comparison reserves nothing for it, reports it missing and reads the
/// other three blocks. With block 3 complete the same twelve grants run out and the comparison is a
/// fault.
#[test]
fn a_missing_block_reserves_no_space_for_its_latencies() {
    let protocol = declared_protocol(|protocol| protocol.insert("position_hits", integer(2)));
    let complete = campaign_runs(200, 200, 2, TEMPLATES);
    let mut short = complete.clone();
    short[13].samples = samples(1, 200);
    let mut three = complete.clone();
    three.remove(15);
    for (name, runs) in [("short", short), ("three", three)] {
        let found = granting(12, || compare(&runs, &protocol)).expect(name);
        for quantile in ["p90", "p99"] {
            let comparison = member(&Value::Object(found.clone()), quantile).clone();
            assert_eq!(
                *member(&comparison, "missing_blocks"),
                Value::Array(vec![integer(3)]),
                "{name} {quantile}"
            );
            assert_eq!(floats(member(&comparison, "null")).len(), 2, "{name}");
            assert_eq!(floats(member(&comparison, "candidate")).len(), 1, "{name}");
        }
    }
    let refusal = granting(12, || compare(&complete, &protocol)).expect_err("sixteen positions");
    assert_eq!(
        refusal.sentence().to_str(),
        Some("a block position's hit latencies do not fit in memory")
    );
    assert!(granting(16, || compare(&complete, &protocol)).is_ok());
}
