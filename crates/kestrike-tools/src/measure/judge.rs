//! [`judge`] computes the `MEASURE` lines of a measured run from its workload file and samples
//! file.

use std::collections::HashMap;
use std::fmt;

use super::bounds::{self, COUNT_MAX, P50, P90, P99, Quantile};
use super::samples::{Op, Outcome, PHASES, Phase, PhaseName, Row, Samples};
use super::tape::quoted;
use super::targets::Targets;
use super::workload::Workload;

pub const MEASURES: [&str; 10] = [
    "hit-latency-p50",
    "hit-latency-p90",
    "hit-latency-p99",
    "hit-latency-large-p99",
    "fill-latency-p99",
    "hit-throughput",
    "fill-throughput",
    "first-recovered-hit",
    "origin-load",
    "refill-time",
];

const MICROS: u128 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    Millis,
    Seconds,
    Count,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    name: &'static str,
    unit: Unit,
    value: u128,
    low: u128,
    high: u128,
}

impl Line {
    accessors!(copied { name: &'static str, value: u128, low: u128, high: u128 } borrowed {});

    pub fn clamped(name: &'static str, unit: Unit, value: u128, low: u128, high: u128) -> Line {
        Line {
            name,
            unit,
            value,
            low: low.min(value),
            high: high.max(value),
        }
    }

    pub fn render(&self, kind: &str) -> String {
        let number = |n: u128| match self.unit {
            Unit::Millis => format!("{}.{:03}", n / 1000, n % 1000),
            Unit::Seconds => format!("{}.{:06}", n / MICROS, n % MICROS),
            Unit::Count => n.to_string(),
        };
        format!(
            "MEASURE {{\"target\": {}, \"value\": {}, \"low\": {}, \"high\": {}}}",
            quoted(&format!("{kind}.{}", self.name)),
            number(self.value),
            number(self.low),
            number(self.high)
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Verdict {
    lines: Vec<Line>,
    notes: Vec<String>,
}

impl Verdict {
    accessors!(copied {} borrowed { lines: [Line], notes: [String] });

    pub fn new(lines: Vec<Line>, notes: Vec<String>) -> Verdict {
        Verdict { lines, notes }
    }

    pub fn select(mut self, targets: &Targets, measures: &[&str]) -> Verdict {
        let id = |name: &str| format!("{}.{name}", targets.kind());
        self.lines.retain(|line| targets.holds(&id(line.name)));
        for name in measures.iter().filter(|name| !targets.holds(&id(name))) {
            let note = format!(
                "{}: left out; the targets file holds no such target",
                id(name)
            );
            self.notes.push(note);
        }
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Digest,
    Kind,
    Seed,
    Absent(PhaseName),
    Rows { measure: &'static str, count: usize },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Digest => write!(f, "the samples file names another workload file's digest"),
            Refusal::Kind => write!(f, "the samples file names another kind"),
            Refusal::Seed => write!(f, "the samples file's seed is none of the workload's seeds"),
            Refusal::Absent(name) => write!(f, "the samples file lacks the phase {}", name.word()),
            Refusal::Rows { measure, count } => {
                write!(f, "{measure} counts {count} rows, above {COUNT_MAX}")
            }
        }
    }
}

impl std::error::Error for Refusal {}

pub fn judge(workload: &Workload, samples: &Samples) -> Result<Verdict, Refusal> {
    let header = samples.header();
    if header.workload_sha256() != workload.sha256() {
        return Err(Refusal::Digest);
    }
    if header.kind() != workload.kind() {
        return Err(Refusal::Kind);
    }
    if !workload.seeds().contains(&header.seed()) {
        return Err(Refusal::Seed);
    }
    let phases = PHASES
        .iter()
        .map(|&name| samples.phase(name).ok_or(Refusal::Absent(name)))
        .collect::<Result<Vec<&Phase>, Refusal>>()?;
    let [_, steady, saturation, restart, refill] = phases[..] else {
        unreachable!("one phase per name of PHASES");
    };
    let mut notes = Vec::new();
    for phase in &phases {
        let count = |outcome| {
            phase
                .rows()
                .iter()
                .filter(|row| row.outcome() == outcome)
                .count()
        };
        let (refused, error) = (count(Outcome::Refused), count(Outcome::Error));
        notes.push(format!(
            "phase {}: {refused} refused and {error} error rows count for no measure",
            phase.name().word()
        ));
    }
    let latency = |row: &Row| row.end_us() - row.intended_us();
    let large = workload.large_object_bytes();
    let mut lines = Vec::new();
    for (name, q) in [
        ("hit-latency-p50", P50),
        ("hit-latency-p90", P90),
        ("hit-latency-p99", P99),
    ] {
        lines.extend(quantile(
            name,
            q,
            steady,
            hits(steady).map(latency).collect(),
            &mut notes,
        )?);
    }
    let large_hits = hits(steady)
        .filter(|row| row.bytes() == large)
        .map(latency)
        .collect();
    let name = "hit-latency-large-p99";
    lines.extend(quantile(name, P99, steady, large_hits, &mut notes)?);
    let fills = acked(steady).map(latency).collect();
    lines.extend(quantile(
        "fill-latency-p99",
        P99,
        steady,
        fills,
        &mut notes,
    )?);
    let saturated = hits(saturation).collect();
    lines.extend(throughput(
        "hit-throughput",
        saturation,
        saturated,
        &mut notes,
    )?);
    let loaded = acked(phases[0]).collect();
    lines.extend(throughput(
        "fill-throughput",
        phases[0],
        loaded,
        &mut notes,
    )?);
    lines.extend(restarted(workload, restart, &mut notes)?);
    lines.extend(refilled(workload, refill, &mut notes)?);
    Ok(Verdict { lines, notes })
}

fn hits(phase: &Phase) -> impl Iterator<Item = &Row> {
    let hit = |row: &&Row| row.op() == Op::Get && row.outcome() == Outcome::Hit;
    phase.rows().iter().filter(hit)
}

fn acked(phase: &Phase) -> impl Iterator<Item = &Row> {
    let acked = |row: &&Row| row.op() == Op::Fill && row.outcome() == Outcome::Acked;
    phase.rows().iter().filter(acked)
}

fn counted(measure: &'static str, count: usize) -> Result<(), Refusal> {
    match count as u64 > COUNT_MAX {
        true => Err(Refusal::Rows { measure, count }),
        false => Ok(()),
    }
}

fn quantile(
    name: &'static str,
    q: Quantile,
    phase: &Phase,
    mut values: Vec<u64>,
    notes: &mut Vec<String>,
) -> Result<Option<Line>, Refusal> {
    counted(name, values.len())?;
    if values.is_empty() {
        notes.push(format!(
            "{name}: phase {} holds no counting row",
            phase.name().word()
        ));
        return Ok(None);
    }
    values.sort_unstable();
    let n = values.len() as u64;
    let ranks = bounds::ranks(n, q);
    let (Some(low), Some(high)) = (ranks.low(), ranks.high()) else {
        let side = if ranks.low().is_none() {
            "lower"
        } else {
            "upper"
        };
        notes.push(format!(
            "{name}: {n} rows give no {side} order rank at 95 percent"
        ));
        return Ok(None);
    };
    let at = |rank: u64| u128::from(values[rank as usize - 1]);
    let value = at(q.nearest_rank(n));
    Ok(Some(Line::clamped(
        name,
        Unit::Millis,
        value,
        at(low),
        at(high),
    )))
}

fn throughput(
    name: &'static str,
    phase: &Phase,
    rows: Vec<&Row>,
    notes: &mut Vec<String>,
) -> Result<Option<Line>, Refusal> {
    counted(name, rows.len())?;
    let word = phase.name().word();
    if rows.is_empty() {
        notes.push(format!("{name}: phase {word} holds no counting row"));
        return Ok(None);
    }
    let (begin, end) = (u128::from(phase.begin_us()), u128::from(phase.end_us()));
    let span = end - begin;
    if span == 0 {
        notes.push(format!("{name}: phase {word} spans no time"));
        return Ok(None);
    }
    let bounds: Vec<u128> = (0..=10).map(|part| begin + part * span / 10).collect();
    let mut parts = [0u128; 10];
    let mut total = 0u128;
    for row in rows {
        let at = bounds.partition_point(|&bound| bound <= u128::from(row.end_us()));
        parts[at.saturating_sub(1).min(9)] += u128::from(row.bytes());
        total += u128::from(row.bytes());
    }
    let rates: Vec<u128> = parts
        .iter()
        .zip(bounds.windows(2))
        .filter(|(_, edge)| edge[1] > edge[0])
        .map(|(bytes, edge)| bytes * MICROS / (edge[1] - edge[0]))
        .collect();
    let low = rates.iter().copied().min().unwrap_or(0);
    let high = rates.iter().copied().max().unwrap_or(0);
    Ok(Some(Line::clamped(
        name,
        Unit::Count,
        total * MICROS / span,
        low,
        high,
    )))
}

fn restarted(
    workload: &Workload,
    restart: &Phase,
    notes: &mut Vec<String>,
) -> Result<Vec<Line>, Refusal> {
    let command = restart
        .command_us()
        .expect("a restart phase holds command_us");
    let span_s = u128::from(workload.restart_span_s());
    let span_end = u128::from(command) + span_s * MICROS;
    let within = |row: &&&Row| u128::from(row.end_us()) <= span_end;
    let fills: Vec<&Row> = acked(restart).collect();
    let mut filled: HashMap<u64, u64> = HashMap::new();
    for fill in &fills {
        let end = filled.entry(fill.key()).or_insert(fill.end_us());
        *end = (*end).min(fill.end_us());
    }
    let hits: Vec<&Row> = hits(restart).collect();
    counted("first-recovered-hit", hits.len())?;
    let population = workload.population_objects();
    let first = hits
        .iter()
        .filter(within)
        .filter(|hit| hit.key() < population)
        .filter(|hit| filled.get(&hit.key()).is_none_or(|&end| end > hit.end_us()))
        .map(|hit| hit.end_us())
        .min();
    let value = match first {
        Some(end) => u128::from(end.saturating_sub(command)),
        None => {
            notes.push(format!(
                "first-recovered-hit: phase restart holds no recovered hit within {span_s} s of \
                 command_us; the line reads restart_span_s"
            ));
            span_s * MICROS
        }
    };
    counted("origin-load", fills.len())?;
    let load = fills.iter().filter(within).count() as u128;
    Ok(vec![
        Line::clamped("first-recovered-hit", Unit::Seconds, value, value, value),
        Line::clamped("origin-load", Unit::Count, load, load, load),
    ])
}

fn refilled(
    workload: &Workload,
    refill: &Phase,
    notes: &mut Vec<String>,
) -> Result<Option<Line>, Refusal> {
    let fills: Vec<&Row> = acked(refill).collect();
    counted("refill-time", fills.len())?;
    let population = workload.population_objects();
    let mut keys: Vec<u64> = fills.iter().map(|fill| fill.key()).collect();
    keys.retain(|&key| key < population);
    keys.sort_unstable();
    keys.dedup();
    let held = keys.len() as u64;
    if held < population {
        notes.push(format!(
            "refill-time: the acknowledged fills hold {held} of {population} keys below \
             population_objects"
        ));
        return Ok(None);
    }
    let command = refill
        .command_us()
        .expect("a refill phase holds command_us");
    let last = fills
        .iter()
        .map(|fill| fill.end_us())
        .max()
        .unwrap_or(command);
    let value = u128::from(last.saturating_sub(command));
    Ok(Some(Line::clamped(
        "refill-time",
        Unit::Seconds,
        value,
        value,
        value,
    )))
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
