//! [`judge`] computes the `MEASURE` lines of a measured run from its workload file and samples
//! file.

use std::collections::HashMap;
use std::fmt;

use super::bounds::{self, COUNT_MAX, P50, P90, P99, Quantile};
use super::samples::{Op, Outcome, PHASES, Phase, PhaseName, Row, Samples};
use super::tape::quoted;
use super::targets::{SAMPLES, Targets};
use super::workload::Workload;

pub const MEASURES: [&str; 10] = SAMPLES;

const MICROS: u128 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    MicrosAsMillis,
    MicrosAsSeconds,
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
            Unit::MicrosAsMillis => format!("{}.{:03}", n / 1000, n % 1000),
            Unit::MicrosAsSeconds => format!("{}.{:06}", n / MICROS, n % MICROS),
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    measures: &'static [&'static str],
    lines: Vec<Line>,
    notes: Vec<String>,
}

impl Verdict {
    accessors!(copied {} borrowed { lines: [Line], notes: [String] });

    pub fn new(measures: &'static [&'static str], lines: Vec<Line>, notes: Vec<String>) -> Verdict {
        Verdict {
            measures,
            lines,
            notes,
        }
    }

    pub fn select(mut self, targets: &Targets) -> Verdict {
        let id = |name: &str| format!("{}.{name}", targets.kind());
        self.lines.retain(|line| targets.holds(&id(line.name)));
        for name in self
            .measures
            .iter()
            .filter(|name| !targets.holds(&id(name)))
        {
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
                write!(
                    f,
                    "{measure} counts {count} rows, above the limit of one measure"
                )
            }
        }
    }
}

impl std::error::Error for Refusal {}

pub fn judge(workload: &Workload, samples: &Samples) -> Result<Verdict, Refusal> {
    judge_within(workload, samples, COUNT_MAX)
}

fn judge_within(workload: &Workload, samples: &Samples, cap: u64) -> Result<Verdict, Refusal> {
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
    let [load, steady, saturation, restart, refill] = phases[..] else {
        unreachable!("one phase per name of PHASES");
    };
    let mut tally = Tally {
        cap,
        lines: Vec::new(),
        notes: Vec::new(),
    };
    for phase in &phases {
        let count = |outcome| {
            phase
                .rows()
                .iter()
                .filter(|row| row.outcome() == outcome)
                .count()
        };
        let (refused, error) = (count(Outcome::Refused), count(Outcome::Error));
        tally.notes.push(format!(
            "phase {}: {refused} refused and {error} error rows count for no measure",
            phase.name().word()
        ));
    }
    let latency = |row: &Row| row.end_us() - row.intended_us();
    let mut all: Vec<u64> = hits(steady).map(latency).collect();
    all.sort_unstable();
    for (name, q) in [
        ("hit-latency-p50", P50),
        ("hit-latency-p90", P90),
        ("hit-latency-p99", P99),
    ] {
        tally.quantile(name, q, steady, &all)?;
    }
    let large = workload.large_object_bytes();
    let mut large_hits: Vec<u64> = hits(steady)
        .filter(|row| row.bytes() == large)
        .map(latency)
        .collect();
    large_hits.sort_unstable();
    tally.quantile("hit-latency-large-p99", P99, steady, &large_hits)?;
    let mut fills: Vec<u64> = acked(steady).map(latency).collect();
    fills.sort_unstable();
    tally.quantile("fill-latency-p99", P99, steady, &fills)?;
    tally.throughput("hit-throughput", saturation, hits(saturation).collect())?;
    tally.throughput("fill-throughput", load, acked(load).collect())?;
    tally.restarted(workload, restart)?;
    tally.refilled(workload, refill)?;
    Ok(Verdict {
        measures: &MEASURES,
        lines: tally.lines,
        notes: tally.notes,
    })
}

fn hits(phase: &Phase) -> impl Iterator<Item = &Row> {
    let hit = |row: &&Row| row.op() == Op::Get && row.outcome() == Outcome::Hit;
    phase.rows().iter().filter(hit)
}

fn acked(phase: &Phase) -> impl Iterator<Item = &Row> {
    let acked = |row: &&Row| row.op() == Op::Fill && row.outcome() == Outcome::Acked;
    phase.rows().iter().filter(acked)
}

struct Tally {
    cap: u64,
    lines: Vec<Line>,
    notes: Vec<String>,
}

impl Tally {
    fn counted(&self, measure: &'static str, count: usize) -> Result<(), Refusal> {
        match count as u64 > self.cap {
            true => Err(Refusal::Rows { measure, count }),
            false => Ok(()),
        }
    }

    fn quantile(
        &mut self,
        name: &'static str,
        q: Quantile,
        phase: &Phase,
        sorted: &[u64],
    ) -> Result<(), Refusal> {
        self.counted(name, sorted.len())?;
        if sorted.is_empty() {
            let word = phase.name().word();
            self.notes
                .push(format!("{name}: phase {word} holds no counting row"));
            return Ok(());
        }
        let n = sorted.len() as u64;
        let ranks = bounds::ranks(n, q);
        let (low, high) = match (ranks.low(), ranks.high()) {
            (Some(low), Some(high)) => (low, high),
            (low, _) => {
                let side = if low.is_none() { "lower" } else { "upper" };
                self.notes.push(format!(
                    "{name}: {n} rows give no {side} order rank at 95 percent"
                ));
                return Ok(());
            }
        };
        let at = |rank: u64| u128::from(sorted[rank as usize - 1]);
        let value = at(q.nearest_rank(n));
        self.lines.push(Line::clamped(
            name,
            Unit::MicrosAsMillis,
            value,
            at(low),
            at(high),
        ));
        Ok(())
    }

    fn throughput(
        &mut self,
        name: &'static str,
        phase: &Phase,
        rows: Vec<&Row>,
    ) -> Result<(), Refusal> {
        self.counted(name, rows.len())?;
        let word = phase.name().word();
        if rows.is_empty() {
            self.notes
                .push(format!("{name}: phase {word} holds no counting row"));
            return Ok(());
        }
        let (begin, end) = (u128::from(phase.begin_us()), u128::from(phase.end_us()));
        let span = end - begin;
        if span == 0 {
            self.notes
                .push(format!("{name}: phase {word} spans no time"));
            return Ok(());
        }
        let edges: Vec<u128> = (0..=10).map(|part| begin + part * span / 10).collect();
        let mut parts = [0u128; 10];
        let mut total = 0u128;
        for row in rows {
            let at = edges.partition_point(|&edge| edge <= u128::from(row.end_us()));
            parts[at.saturating_sub(1).min(9)] += u128::from(row.bytes());
            total += u128::from(row.bytes());
        }
        let rates: Vec<u128> = parts
            .iter()
            .zip(edges.windows(2))
            .filter(|(_, edge)| edge[1] > edge[0])
            .map(|(bytes, edge)| bytes * MICROS / (edge[1] - edge[0]))
            .collect();
        let low = rates.iter().copied().min().unwrap_or(0);
        let high = rates.iter().copied().max().unwrap_or(0);
        let value = total * MICROS / span;
        self.lines
            .push(Line::clamped(name, Unit::Count, value, low, high));
        Ok(())
    }

    fn restarted(&mut self, workload: &Workload, restart: &Phase) -> Result<(), Refusal> {
        let command = restart
            .command_us()
            .expect("a restart phase holds command_us");
        let span_s = u128::from(workload.restart_span_s());
        let span_end = u128::from(command) + span_s * MICROS;
        let within = |row: &Row| u128::from(row.end_us()) <= span_end;
        let fills: Vec<&Row> = acked(restart).collect();
        let mut filled: HashMap<u64, u64> = HashMap::new();
        for fill in &fills {
            let end = filled.entry(fill.key()).or_insert(fill.end_us());
            *end = (*end).min(fill.end_us());
        }
        let hits: Vec<&Row> = hits(restart).collect();
        self.counted("first-recovered-hit", hits.len())?;
        let population = workload.population_objects();
        let first = hits
            .iter()
            .filter(|hit| within(hit) && hit.key() < population)
            .filter(|hit| {
                filled
                    .get(&hit.key())
                    .is_none_or(|&end| end >= hit.end_us())
            })
            .map(|hit| hit.end_us())
            .min();
        let value = match first {
            Some(end) => u128::from(end.saturating_sub(command)),
            None => {
                self.notes.push(format!(
                    "first-recovered-hit: phase restart holds no recovered hit within {span_s} s of \
                     command_us; the line reads restart_span_s"
                ));
                span_s * MICROS
            }
        };
        let fetches: Vec<&Row> = restart
            .rows()
            .iter()
            .filter(|row| row.op() == Op::Fill)
            .collect();
        self.counted("origin-load", fetches.len())?;
        let load = fetches.iter().filter(|fill| within(fill)).count() as u128;
        let name = "first-recovered-hit";
        self.lines.push(Line::clamped(
            name,
            Unit::MicrosAsSeconds,
            value,
            value,
            value,
        ));
        self.lines
            .push(Line::clamped("origin-load", Unit::Count, load, load, load));
        Ok(())
    }

    fn refilled(&mut self, workload: &Workload, refill: &Phase) -> Result<(), Refusal> {
        let fills: Vec<&Row> = acked(refill).collect();
        self.counted("refill-time", fills.len())?;
        let population = workload.population_objects();
        let mut keys: Vec<u64> = fills.iter().map(|fill| fill.key()).collect();
        keys.retain(|&key| key < population);
        keys.sort_unstable();
        keys.dedup();
        let held = keys.len() as u64;
        if held < population {
            self.notes.push(format!(
                "refill-time: the acknowledged fills hold {held} of {population} keys below \
                 population_objects"
            ));
            return Ok(());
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
        self.lines.push(Line::clamped(
            "refill-time",
            Unit::MicrosAsSeconds,
            value,
            value,
            value,
        ));
        Ok(())
    }
}

#[cfg(test)]
#[path = "judge_tests.rs"]
mod tests;
