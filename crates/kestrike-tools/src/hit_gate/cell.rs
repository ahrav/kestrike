//! A hit-gate cell's comparison of the candidate against main by blocks, its reasons and verdict, the
//! combined verdict and the selection of the pacing share.
//!
//! Each comparison is exact. A block's contrast `k` is the sum of its two `B` quantiles less its two `A`
//! quantiles in whole microseconds, held as an `i128`, and the A/A band `K` is the largest `|k|` of the
//! null blocks. With `2T` twice the tolerance in microseconds as an exact decimal, the band exceeds the
//! tolerance when `K > 2T`, a block passes when `k + K <= 2T` and fails when `k - K > 2T`. A ceiling is
//! breached when the candidate's quantile is at or above the ceiling in microseconds, also exact. Only a
//! written figure rounds: a contrast or band `k` is the double nearest `k / 2000` ms, and a tolerance or
//! ceiling the double nearest the declared number.

use std::collections::BTreeMap;

use super::statistics::{
    Arm, Run, Stratum, fault, grow, lag_us, latency_us, ms, pool, quantile, rank, routed, shown,
};
use super::{GATED, Refusal};
use crate::decimal::{Decimal, nearest_double};
use crate::gameday::exact;
use crate::json::{Integer, Object, Value};
use crate::python::{self, repr_float};
use crate::text::Text;

/// The paths a fault names for a value the judgment reads.
const QUALIFICATION: &str = "qualification";
const PROTOCOL: &str = "qualification.protocol";
const TOLERANCES: &str = "qualification.protocol.tolerance_ms";

/// The exact decimal of `value`.
fn decimal(value: i128) -> Decimal {
    let integer = Integer::from_digits(value < 0, &value.unsigned_abs().to_string())
        .expect("an i128 has fewer digits than an Integer holds");
    Decimal::from_integer(&integer)
}

/// The written millisecond figure of a contrast or band `contrast`: the double nearest
/// `contrast / 2000`, rounded once from the decimal text of `5 * contrast` ten-thousandths.
fn half_ms(contrast: i128) -> f64 {
    nearest_double(&format!("{}e-4", contrast * 5))
}

fn length<T>(values: &[T]) -> u64 {
    u64::try_from(values.len()).expect("a length fits a u64")
}

fn text(value: impl Into<Text>) -> Value {
    Value::String(value.into())
}

fn member<'a>(object: &'a Object, key: &str, path: &str) -> Result<&'a Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| fault(format!("{path}.{key} is missing")))
}

fn section<'a>(object: &'a Object, key: &str, path: &str) -> Result<&'a Object, Refusal> {
    match member(object, key, path)? {
        Value::Object(section) => Ok(section),
        other => Err(fault(format!(
            "{path}.{key} is no object: {}",
            shown(other)
        ))),
    }
}

/// `count` reads `path.key` as a whole number from 0 to 2^64 - 1.
fn count(object: &Object, key: &str, path: &str) -> Result<u64, Refusal> {
    let value = member(object, key, path)?;
    match value {
        Value::Integer(integer) => integer.to_string().parse::<u64>().ok(),
        _ => None,
    }
    .ok_or_else(|| {
        fault(format!(
            "{path}.{key} is no integer from 0 to {}: {}",
            u64::MAX,
            shown(value)
        ))
    })
}

/// `declared` reads the declared millisecond number `path.key` as its exact decimal.
fn declared(object: &Object, key: &str, path: &str) -> Result<Decimal, Refusal> {
    let value = member(object, key, path)?;
    exact(value).ok_or_else(|| {
        fault(format!(
            "{path}.{key} is no finite number: {}",
            shown(value)
        ))
    })
}

/// `written_ms` is the double nearest `declared`, the exact decimal of `path.key`, and a fault where
/// that rounding overflows.
fn written_ms(declared: &Decimal, key: &str, path: &str) -> Result<f64, Refusal> {
    let nearest = declared.nearest();
    if nearest.is_finite() {
        Ok(nearest)
    } else {
        Err(fault(format!("{path}.{key} has no double")))
    }
}

/// The runs of each position of one block, keyed by the position's slot and arm.
type Positions<'a> = BTreeMap<(u64, Arm), Vec<&'a Run>>;

/// The declared counts of null blocks and of candidate blocks.
struct BlockCounts {
    null_blocks: u64,
    blocks: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Verdict {
    Pass,
    Fail,
    Inconclusive,
}

impl Verdict {
    fn name(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Inconclusive => "inconclusive",
        }
    }
}

/// One gated quantile's comparison: its name in [`GATED`], the contrast `k` of each null and candidate
/// block in block order, the band `K`, the written tolerance, the blocks found missing and the verdict.
struct Comparison {
    name: &'static str,
    null: Vec<i128>,
    candidate: Vec<i128>,
    band: Option<i128>,
    tolerance: f64,
    missing: Vec<u64>,
    verdict: Verdict,
}

impl Comparison {
    fn contrasts(values: &[i128]) -> Value {
        Value::Array(
            values
                .iter()
                .map(|&contrast| Value::Float(half_ms(contrast)))
                .collect(),
        )
    }

    fn band(&self) -> Value {
        self.band
            .map_or(Value::Null, |band| Value::Float(half_ms(band)))
    }

    fn missing(&self) -> Value {
        Value::Array(
            self.missing
                .iter()
                .map(|&block| Value::Integer(Integer::from(block)))
                .collect(),
        )
    }

    fn value(&self) -> Value {
        let blocks = self.null.len() as f64;
        let mut figures = Object::new();
        figures.insert("null", Self::contrasts(&self.null));
        figures.insert("candidate", Self::contrasts(&self.candidate));
        figures.insert("band", self.band());
        figures.insert("coverage", Value::Float(blocks / (blocks + 1.0)));
        figures.insert("tolerance", Value::Float(self.tolerance));
        figures.insert("missing_blocks", self.missing());
        figures.insert("verdict", text(self.verdict.name()));
        Value::Object(figures)
    }
}

/// The comparisons as a decoded object, keyed by each quantile's name, in the order given.
fn written(comparisons: &[Comparison]) -> Object {
    let mut out = Object::new();
    for comparison in comparisons {
        out.insert(comparison.name, comparison.value());
    }
    out
}

/// `contrast` is the contrast `k` of a block at the rank `q`, from each position's arm and sorted
/// routed hit latencies: the sum of its `B` quantiles less the sum of its `A` quantiles, exact in whole
/// microseconds.
fn contrast(pooled: &[(Arm, Vec<u64>)], q: (u64, u64), block: u64) -> Result<i128, Refusal> {
    let mut contrast = 0_i128;
    for (arm, values) in pooled {
        let value = quantile(values, q)
            .ok_or_else(|| fault(format!("block {block} holds a position with no routed hit")))?;
        match arm {
            Arm::B => contrast += i128::from(value),
            Arm::A => contrast -= i128::from(value),
        }
    }
    Ok(contrast)
}

/// `verdict` is one comparison's verdict, with `counts` the declared counts of blocks and `twice` twice the tolerance in microseconds. It is inconclusive while a block is missing, the null
/// contrasts are not `null_blocks`, the candidate contrasts are not `blocks`, there is no band or the
/// band `K` exceeds the tolerance (`K > 2T`). It then passes when every candidate contrast `k` has
/// `k + K <= 2T`, fails when every one has `k - K > 2T`, and is inconclusive otherwise.
fn verdict(
    null: &[i128],
    candidate: &[i128],
    missing: &[u64],
    counts: &BlockCounts,
    band: Option<i128>,
    twice: &Decimal,
) -> Verdict {
    if !missing.is_empty()
        || length(null) != counts.null_blocks
        || length(candidate) != counts.blocks
    {
        return Verdict::Inconclusive;
    }
    let Some(band) = band else {
        return Verdict::Inconclusive;
    };
    if decimal(band) > *twice {
        return Verdict::Inconclusive;
    }
    if candidate
        .iter()
        .all(|&contrast| decimal(contrast + band) <= *twice)
    {
        Verdict::Pass
    } else if candidate
        .iter()
        .all(|&contrast| decimal(contrast - band) > *twice)
    {
        Verdict::Fail
    } else {
        Verdict::Inconclusive
    }
}

/// `comparisons` groups `runs` by null kind and block, the candidate blocks first and each kind in block
/// order, and inside a block by slot and arm. A block with other than four positions, or with a
/// position whose pooled routed hits are fewer than `position_hits`, is missing and gives no contrast.
/// Each quantile of [`GATED`] then takes its [`verdict`]. One block's latencies are held at a time.
fn comparisons(runs: &[Run], protocol: &Object) -> Result<Vec<Comparison>, Refusal> {
    let position_hits = count(protocol, "position_hits", PROTOCOL)?;
    let counts = BlockCounts {
        null_blocks: count(protocol, "null_blocks", PROTOCOL)?,
        blocks: count(protocol, "blocks", PROTOCOL)?,
    };
    let tolerances = section(protocol, "tolerance_ms", PROTOCOL)?;
    let mut positions: BTreeMap<(bool, u64), Positions> = BTreeMap::new();
    for run in runs {
        positions
            .entry((run.null, run.block))
            .or_default()
            .entry((run.slot, run.arm))
            .or_default()
            .push(run);
    }
    let ranks = GATED.map(rank);
    let mut contrasts: [(Vec<i128>, Vec<i128>); GATED.len()] = Default::default();
    let mut missing = Vec::new();
    for ((null, block), slots) in positions {
        let mut pooled: Vec<(Arm, Vec<u64>)> = Vec::with_capacity(slots.len());
        for ((_, arm), group) in &slots {
            let mut values = Vec::new();
            for run in group {
                let hits = || routed(run).filter(|sample| sample.stratum() == Stratum::Hit);
                grow(
                    &mut values,
                    hits().count(),
                    "a block position's hit latencies",
                )?;
                values.extend(hits().map(latency_us));
            }
            pooled.push((*arm, values));
        }
        if pooled.len() != 4
            || pooled
                .iter()
                .any(|(_, values)| length(values) < position_hits)
        {
            missing.push(block);
            continue;
        }
        for (_, values) in &mut pooled {
            values.sort_unstable();
        }
        for ((null_side, candidate_side), q) in contrasts.iter_mut().zip(ranks) {
            let contrast = contrast(&pooled, q, block)?;
            if null {
                null_side.push(contrast);
            } else {
                candidate_side.push(contrast);
            }
        }
    }
    let mut out = Vec::with_capacity(GATED.len());
    for (name, (null, candidate)) in GATED.into_iter().zip(contrasts) {
        let tolerance = declared(tolerances, name, TOLERANCES)?;
        let twice = &tolerance * 2000;
        let band = null.iter().map(|contrast| contrast.abs()).max();
        out.push(Comparison {
            name,
            verdict: verdict(&null, &candidate, &missing, &counts, band, &twice),
            tolerance: written_ms(&tolerance, name, TOLERANCES)?,
            null,
            candidate,
            band,
            missing: missing.clone(),
        });
    }
    Ok(out)
}

/// `compare` is the comparison of each quantile of [`GATED`] as a decoded object, keyed by its name.
/// `protocol` is the protocol of a qualification that the gate's check passed, which declares at least
/// two null blocks, at least two candidate blocks and a `position_hits` of at least 1. `compare` reads
/// the counts as declared and does not check them again: with no candidate block declared and none
/// run, every rule over the candidate contrasts holds of none and the comparison passes. `runs` are
/// runs the admission passed, which bounds a cell's samples at
/// [`MAX_CELL_SAMPLES`](super::MAX_CELL_SAMPLES); `compare` checks no such bound itself.
///
/// # Errors
///
/// A fault that names the value where `protocol` lacks `position_hits`, `null_blocks`, `blocks`,
/// `tolerance_ms` or a quantile's tolerance, or holds one of another kind, and where a tolerance has no
/// double. With a `position_hits` of 0, which a checked qualification excludes, a complete block that
/// holds a position with no routed hit is a fault. A fault where the allocator grants no space for a
/// block position's hit latencies.
pub fn compare(runs: &[Run], protocol: &Object) -> Result<Object, Refusal> {
    Ok(written(&comparisons(runs, protocol)?))
}

/// What a cell's judgment reads of its qualification and workload.
struct Inputs<'a> {
    protocol: &'a Object,
    spec: &'a Object,
    path: String,
    records: &'a [Value],
    max_lag: u64,
    min_hits: u64,
    max_non_hits: u64,
}

fn inputs<'a>(q: &'a Value, workload: &Text) -> Result<Inputs<'a>, Refusal> {
    let Value::Object(q) = q else {
        return Err(fault(format!(
            "the qualification is no object: {}",
            shown(q)
        )));
    };
    let protocol = section(q, "protocol", QUALIFICATION)?;
    let workloads = section(q, "workloads", QUALIFICATION)?;
    let path = format!("{QUALIFICATION}.workloads.{workload}");
    let Some(Value::Object(spec)) = workloads.get_text(workload) else {
        return Err(fault(format!("{path} is no object")));
    };
    let max_lag = count(protocol, "max_lag_us", PROTOCOL)?;
    let min_hits = count(q, "min_hits", QUALIFICATION)?;
    let max_non_hits = count(protocol, "max_non_hits", PROTOCOL)?;
    let records = match member(spec, "records", &path)? {
        Value::Array(records) => records,
        other => {
            return Err(fault(format!(
                "{path}.records is no list: {}",
                shown(other)
            )));
        }
    };
    Ok(Inputs {
        protocol,
        spec,
        path,
        records,
        max_lag,
        min_hits,
        max_non_hits,
    })
}

/// `judge_cell` is one gated cell's `arms`, `comparison`, `reasons` and `verdict` from its admitted
/// `runs`, judged under the qualification `q` for `workload`. The runs of the null blocks count for the
/// generator limit and not for the arms. `q` is a qualification that the gate's check passed, and
/// `runs` are runs the admission passed, which bounds a cell's samples at
/// [`MAX_CELL_SAMPLES`](super::MAX_CELL_SAMPLES); `judge_cell` checks no such bound itself.
///
/// The verdict takes the first rule that holds: a generator-limited run makes the cell inconclusive; a
/// candidate arm past `max_non_hits` or a breached candidate ceiling fails it; an arm short of
/// `min_hits` or a main arm past `max_non_hits` makes it inconclusive; else [`worst`] of the two
/// comparisons decides.
///
/// Every reason is kept, in an order of its own: the generator limit, each arm short of `min_hits` (`A`
/// then `B`), each arm past `max_non_hits` (`A` then `B`), each breached ceiling and each comparison
/// that fails or is inconclusive, the last two in the order of [`GATED`]. A candidate arm short of
/// `min_hits` is not judged against its ceilings. A run id in the generator limit's reason is written
/// as [`Text::repr`] writes it, which leaves a code point that Unicode 13.0 does not assign as it is.
///
/// # Errors
///
/// A fault that names the input: a value of `q` the judgment reads that is missing or of another kind,
/// a run with no sample, a record that [`arm_stats`](super::arm_stats) cannot read, a tolerance with no
/// double, a breached ceiling with no double, and each fault of [`compare`]. With a `min_hits` of 0,
/// which a checked qualification excludes, a candidate arm that pools no hit is a fault.
pub fn judge_cell(q: &Value, workload: &Text, runs: &[Run]) -> Result<Value, Refusal> {
    let inputs = inputs(q, workload)?;
    let mut reasons = Vec::new();
    let mut limited = Vec::new();
    for run in runs {
        let lag = run
            .samples
            .iter()
            .map(lag_us)
            .max()
            .ok_or_else(|| fault(format!("run {} holds no sample", run.id.repr())))?;
        if lag > inputs.max_lag {
            limited.push(Value::String(run.id.clone()));
        }
    }
    let is_limited = !limited.is_empty();
    if is_limited {
        reasons.push(format!(
            "generator-limited: a request's first attempt lags its intended send by more than \
             {} us in {}",
            inputs.max_lag,
            python::repr(&Value::Array(limited))
        ));
    }
    let mut arms = Object::new();
    let mut tallies = Vec::new();
    let mut candidate_hits = Vec::new();
    for arm in [Arm::A, Arm::B] {
        let members: Vec<&Run> = runs
            .iter()
            .filter(|run| !run.null && run.arm == arm)
            .collect();
        let pooled = pool(&members, inputs.records)?;
        let hits = length(&pooled.hits);
        tallies.push((arm, hits, pooled.samples - hits));
        arms.insert(arm.name(), Value::Object(pooled.stats));
        if arm == Arm::B {
            candidate_hits = pooled.hits;
        }
    }
    let mut short = Vec::new();
    for &(arm, hits, _) in &tallies {
        if hits < inputs.min_hits {
            short.push(arm);
            reasons.push(format!(
                "arm {} pooled {hits} hits, under {}",
                arm.name(),
                inputs.min_hits
            ));
        }
    }
    let mut excess = Vec::new();
    for &(arm, _, non_hits) in &tallies {
        if non_hits > inputs.max_non_hits {
            excess.push(arm);
            reasons.push(format!(
                "arm {} pooled {non_hits} routed non-hit samples, over {}",
                arm.name(),
                inputs.max_non_hits
            ));
        }
    }
    let mut breached = excess.contains(&Arm::B);
    if !short.contains(&Arm::B) {
        for name in GATED {
            let key = format!("{name}_ms");
            let ceiling = declared(inputs.spec, &key, &inputs.path)?;
            let value = quantile(&candidate_hits, rank(name))
                .ok_or_else(|| fault(format!("arm B pools no hit to take its {name} of")))?;
            if decimal(i128::from(value)) >= &ceiling * 1000 {
                breached = true;
                reasons.push(format!(
                    "candidate {name} {} ms is not below the absolute {} ms",
                    repr_float(ms(value)),
                    repr_float(written_ms(&ceiling, &key, &inputs.path)?)
                ));
            }
        }
    }
    let comparison = comparisons(runs, inputs.protocol)?;
    for c in &comparison {
        let name = c.name;
        let blocks = python::repr(&Comparison::contrasts(&c.candidate));
        match c.verdict {
            Verdict::Fail => reasons.push(format!(
                "{name} regresses past {} ms in every block: {blocks}",
                repr_float(c.tolerance)
            )),
            Verdict::Inconclusive => reasons.push(format!(
                "{name} comparison is inconclusive: band {}, blocks {blocks}, missing blocks {}",
                python::repr(&c.band()),
                python::repr(&c.missing())
            )),
            Verdict::Pass => {}
        }
    }
    let verdict = if is_limited {
        "inconclusive"
    } else if breached {
        "fail"
    } else if !short.is_empty() || !excess.is_empty() {
        "inconclusive"
    } else {
        let verdicts: Vec<Value> = comparison.iter().map(|c| text(c.verdict.name())).collect();
        worst(&verdicts)
    };
    let mut cell = Object::new();
    cell.insert("arms", Value::Object(arms));
    cell.insert("comparison", Value::Object(written(&comparison)));
    cell.insert(
        "reasons",
        Value::Array(reasons.into_iter().map(text).collect()),
    );
    cell.insert("verdict", text(verdict));
    Ok(Value::Object(cell))
}

/// `worst` combines verdicts: `handoff`, then `fail`, then `inconclusive`, and `pass` only when there
/// is a verdict and every one is the text `pass`.
pub fn worst(verdicts: &[Value]) -> &'static str {
    let is = |verdict: &Value, name: &str| matches!(verdict, Value::String(text) if text.to_str() == Some(name));
    for name in ["handoff", "fail", "inconclusive"] {
        if verdicts.iter().any(|verdict| is(verdict, name)) {
            return name;
        }
    }
    if !verdicts.is_empty() && verdicts.iter().all(|verdict| is(verdict, "pass")) {
        "pass"
    } else {
        "inconclusive"
    }
}

/// `pacing` selects the publish share: the first share of `ladder` whose verdict is `pass`, moving on
/// only past a `fail`. A share with another verdict, or none, stops the selection inconclusive, and a
/// ladder that fails at every share returns the handoff. An empty ladder gives `None`.
pub fn pacing(ladder: &[u64], verdicts: &BTreeMap<u64, &str>) -> Option<Value> {
    let last = *ladder.last()?;
    let mut selection = Object::new();
    for &permille in ladder {
        let verdict = verdicts.get(&permille).copied().unwrap_or("inconclusive");
        if verdict == "pass" {
            selection.insert("verdict", text("pass"));
            selection.insert("permille", Value::Integer(Integer::from(permille)));
            return Some(Value::Object(selection));
        }
        if verdict != "fail" {
            selection.insert("verdict", text("inconclusive"));
            selection.insert("permille", Value::Null);
            selection.insert(
                "reason",
                text(format!("no hit-gate verdict at {permille} permille")),
            );
            return Some(Value::Object(selection));
        }
    }
    selection.insert("verdict", text("handoff"));
    selection.insert("permille", Value::Null);
    selection.insert(
        "reason",
        text(format!(
            "the hit gate fails at every publish share down to {last} permille; cadence alone cannot \
             fix latency during a publish, so the publish path's architecture returns as the blocker"
        )),
    );
    Some(Value::Object(selection))
}

#[cfg(test)]
#[path = "cell_tests.rs"]
mod tests;
