//! [`judge`] computes the `MEASURE` lines of a measured run from its workload file and samples
//! file. [`Verdict::gets_text`] emits one `GETS` line per `gets` entry, in entry order.
//! [`judge`] refuses a file in which a GET ended `mismatched`.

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

    fn render(&self, kind: &str) -> String {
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

/// The GET rows of one phase: `gets` counts those of every outcome, and `refused` and `error`
/// those of them that ended so. `refused + error <= gets`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gets {
    phase: PhaseName,
    gets: usize,
    refused: usize,
    error: usize,
}

impl Gets {
    accessors! {
        copied { phase: PhaseName, gets: usize, refused: usize, error: usize }
        borrowed {}
    }

    fn of(phase: &Phase) -> Gets {
        let ended = |outcome| gets(phase).filter(|row| row.outcome() == outcome).count();
        Gets {
            phase: phase.name(),
            gets: gets(phase).count(),
            refused: ended(Outcome::Refused),
            error: ended(Outcome::Error),
        }
    }

    fn render(&self) -> String {
        format!(
            "GETS {{\"phase\": {}, \"gets\": {}, \"refused\": {}, \"error\": {}}}",
            quoted(self.phase.word()),
            self.gets,
            self.refused,
            self.error
        )
    }
}

/// `gets` holds one entry for each phase of a judged samples file, in the order of [`PHASES`],
/// and none for a judged fio output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    kind: String,
    measures: &'static [&'static str],
    lines: Vec<Line>,
    gets: Vec<Gets>,
    notes: Vec<String>,
}

impl Verdict {
    accessors!(copied {} borrowed { kind: str, lines: [Line], gets: [Gets], notes: [String] });

    pub(crate) fn new(
        kind: &str,
        measures: &'static [&'static str],
        lines: Vec<Line>,
        notes: Vec<String>,
    ) -> Verdict {
        Verdict {
            kind: kind.to_owned(),
            measures,
            lines,
            gets: Vec::new(),
            notes,
        }
    }

    /// `text` returns the line-feed-terminated `MEASURE` lines.
    pub fn text(&self) -> String {
        let lines = self.lines.iter();
        lines
            .map(|line| format!("{}\n", line.render(&self.kind)))
            .collect()
    }

    /// `gets_text` returns one line-feed-terminated `GETS` line per `gets` entry, in entry order.
    pub fn gets_text(&self) -> String {
        let lines = self.gets.iter();
        lines.map(|gets| format!("{}\n", gets.render())).collect()
    }

    /// `select` keeps the lines the targets name and notes each measure they leave out.
    pub fn select(mut self, targets: &Targets) -> Result<Verdict, Refusal> {
        if targets.kind() != self.kind {
            return Err(Refusal::TargetsKind);
        }
        let id = |name: &str| format!("{}.{name}", self.kind);
        self.lines.retain(|line| targets.holds(&id(line.name)));
        for name in self
            .measures
            .iter()
            .filter(|name| !targets.holds(&id(name)))
        {
            let note = format!(
                "{:?}: left out; the targets file holds no such target",
                id(name)
            );
            self.notes.push(note);
        }
        Ok(self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Digest,
    Kind,
    TargetsKind,
    Seed,
    Absent(PhaseName),
    Rows { measure: &'static str, count: usize },
    Mismatched { phase: PhaseName, count: usize },
    Mutation { line: usize, op: Op, unmet: Unmet },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unmet {
    Composition,
    Share,
    Loaded { key: u64, bytes: u64 },
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Digest => write!(f, "the samples file names another workload file's digest"),
            Refusal::Kind => write!(f, "the samples file names another kind"),
            Refusal::TargetsKind => write!(f, "the targets file names another kind"),
            Refusal::Seed => write!(f, "the samples file's seed is none of the workload's seeds"),
            Refusal::Absent(name) => write!(f, "the samples file lacks the phase {}", name.word()),
            Refusal::Rows { measure, count } => {
                write!(
                    f,
                    "{measure} counts {count} rows, above the limit of one measure"
                )
            }
            Refusal::Mutation { line, op, unmet } => {
                let (word, article) = match op {
                    Op::Invalidate => ("invalidate", "an invalidate"),
                    _ => ("replace", "a replace"),
                };
                match unmet {
                    Unmet::Composition => write!(
                        f,
                        "line {line} holds {article}, and the workload holds no composition"
                    ),
                    Unmet::Share => write!(
                        f,
                        "line {line} holds {article}, and the workload's composition states \
                         {word}_share as 0"
                    ),
                    Unmet::Loaded { key, bytes } => write!(
                        f,
                        "line {line} holds {article} of key {key} at {bytes} bytes, and phase load \
                         holds no acknowledged fill of that key at those bytes below \
                         population_objects"
                    ),
                }
            }
            Refusal::Mismatched { phase, count } => {
                write!(
                    f,
                    "{count} of the gets of phase {} ended mismatched: a read that handed its \
                     caller a key, a version, a split or bytes other than its key's",
                    phase.word()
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
    mutations(workload, samples)?;
    for phase in samples.phases() {
        let mismatched = |row: &&Row| row.outcome() == Outcome::Mismatched;
        let count = gets(phase).filter(mismatched).count();
        if count > 0 {
            let phase = phase.name();
            return Err(Refusal::Mismatched { phase, count });
        }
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
    let span_end = span_end(workload, restart);
    for phase in &phases {
        let count = |outcome| {
            phase
                .rows()
                .iter()
                .filter(|row| row.outcome() == outcome)
                .count()
        };
        let (refused, error) = (count(Outcome::Refused), count(Outcome::Error));
        let word = phase.name().word();
        let note = match phase.name() {
            PhaseName::Restart => {
                let fetched = phase.rows().iter().filter(|row| {
                    row.op() == Op::Fill
                        && matches!(row.outcome(), Outcome::Refused | Outcome::Error)
                        && u128::from(row.end_us()) <= span_end
                });
                format!(
                    "phase {word}: {refused} refused and {error} error rows; the {} of them that are \
                     fills ending inside the span count for origin-load alone, the others for no measure",
                    fetched.count()
                )
            }
            _ => format!(
                "phase {word}: {refused} refused and {error} error rows count for no measure"
            ),
        };
        tally.notes.push(note);
    }
    let latency = |row: &Row| row.end_us() - row.intended_us();
    let large = workload.large_object_bytes();
    let steady_hits = || hits(steady).map(latency);
    let large_hits = || hits(steady).filter(|row| row.bytes() == large).map(latency);
    let all = tally.sorted("hit-latency-p50", steady_hits)?;
    for (name, q) in [
        ("hit-latency-p50", P50),
        ("hit-latency-p90", P90),
        ("hit-latency-p99", P99),
    ] {
        tally.quantile(name, q, steady, &all);
    }
    let large_sorted = tally.sorted("hit-latency-large-p99", large_hits)?;
    tally.quantile("hit-latency-large-p99", P99, steady, &large_sorted);
    let fills = tally.sorted("fill-latency-p99", || acked(steady).map(latency))?;
    tally.quantile("fill-latency-p99", P99, steady, &fills);
    tally.throughput("hit-throughput", saturation, || hits(saturation))?;
    tally.throughput("fill-throughput", load, || acked(load))?;
    tally.restarted(workload, (load, restart), span_end)?;
    tally.refilled(workload, load, refill)?;
    Ok(Verdict {
        kind: workload.kind().to_owned(),
        measures: &MEASURES,
        lines: tally.lines,
        gets: phases.iter().map(|phase| Gets::of(phase)).collect(),
        notes: tally.notes,
    })
}

fn mutations(workload: &Workload, samples: &Samples) -> Result<(), Refusal> {
    let population = workload.population_objects();
    let mut loaded: Option<HashMap<u64, u64>> = None;
    let mut line = 1;
    for phase in samples.phases() {
        line += 1;
        for row in phase.rows() {
            line += 1;
            let op = row.op();
            let refuse = |unmet| Err(Refusal::Mutation { line, op, unmet });
            let share = match (op, workload.composition()) {
                (Op::Get | Op::Fill, _) => continue,
                (_, None) => return refuse(Unmet::Composition),
                (Op::Invalidate, Some(composition)) => composition.invalidate_share(),
                (Op::Replace, Some(composition)) => composition.replace_share(),
            };
            if share.numerator() == 0 {
                return refuse(Unmet::Share);
            }
            let loaded = loaded.get_or_insert_with(|| {
                let load = samples.phase(PhaseName::Load);
                let fills = load.into_iter().flat_map(acked);
                let fills = fills.filter(|fill| fill.key() < population);
                fills.map(|fill| (fill.key(), fill.bytes())).collect()
            });
            let (key, bytes) = (row.key(), row.bytes());
            if loaded.get(&key) != Some(&bytes) {
                return refuse(Unmet::Loaded { key, bytes });
            }
        }
        line += 1;
    }
    Ok(())
}

fn acknowledged(restart: &Phase, span_end: u128, population: u64) -> HashMap<u64, u64> {
    let mut filled: HashMap<u64, u64> = HashMap::new();
    let written = restart
        .rows()
        .iter()
        .filter(|row| wrote(row, span_end, population));
    for write in written {
        let end = filled.entry(write.key()).or_insert(write.end_us());
        *end = (*end).min(write.end_us());
    }
    filled
}

fn wrote(row: &Row, span_end: u128, population: u64) -> bool {
    row.op() == Op::Fill
        && row.outcome() == Outcome::Acked
        && u128::from(row.end_us()) <= span_end
        && row.key() < population
}

/// `keys` returns two counts over the acknowledged fills of `phase` whose key is less than
/// `population`: the distinct keys, and the keys with more than one such fill.
fn keys(phase: &Phase, population: u64) -> (u64, usize) {
    let of_population = acked(phase).filter(|fill| fill.key() < population);
    let mut keys: Vec<u64> = of_population.map(|fill| fill.key()).collect();
    keys.sort_unstable();
    let by_key = || keys.chunk_by(|one, next| one == next);
    let repeated = by_key().filter(|fills| fills.len() > 1).count();
    (by_key().count() as u64, repeated)
}

fn gets(phase: &Phase) -> impl Iterator<Item = &Row> {
    phase.rows().iter().filter(|row| row.op() == Op::Get)
}

fn hits(phase: &Phase) -> impl Iterator<Item = &Row> {
    gets(phase).filter(|row| row.outcome() == Outcome::Hit)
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

fn span_end(workload: &Workload, restart: &Phase) -> u128 {
    let command = restart
        .command_us()
        .expect("a restart phase holds command_us");
    u128::from(command) + u128::from(workload.restart_span_s()) * MICROS
}

impl Tally {
    fn counted(&self, measure: &'static str, count: usize) -> Result<(), Refusal> {
        match count as u64 > self.cap {
            true => Err(Refusal::Rows { measure, count }),
            false => Ok(()),
        }
    }

    fn sorted<I: Iterator<Item = u64>>(
        &self,
        name: &'static str,
        values: impl Fn() -> I,
    ) -> Result<Vec<u64>, Refusal> {
        self.counted(name, values().count())?;
        let mut sorted: Vec<u64> = values().collect();
        sorted.sort_unstable();
        Ok(sorted)
    }

    fn quantile(&mut self, name: &'static str, q: Quantile, phase: &Phase, sorted: &[u64]) {
        if sorted.is_empty() {
            let word = phase.name().word();
            self.notes
                .push(format!("{name}: phase {word} holds no counting row"));
            return;
        }
        let n = sorted.len() as u64;
        let ranks = bounds::ranks(n, q);
        let (low, high) = match (ranks.low(), ranks.high()) {
            (Some(low), Some(high)) => (low, high),
            (low, high) => {
                let side = match (low, high) {
                    (None, None) => "lower or upper",
                    (None, _) => "lower",
                    _ => "upper",
                };
                self.notes.push(format!(
                    "{name}: {n} rows give no {side} order rank at 95 percent"
                ));
                return;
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
    }

    fn throughput<'r, I: Iterator<Item = &'r Row>>(
        &mut self,
        name: &'static str,
        phase: &Phase,
        rows: impl Fn() -> I,
    ) -> Result<(), Refusal> {
        let count = rows().count();
        self.counted(name, count)?;
        let word = phase.name().word();
        if count == 0 {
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
        let mut parts = [0u128; 10];
        let mut total = 0u128;
        for row in rows() {
            let offset = u128::from(row.end_us()) - begin;
            let at = usize::try_from(offset * 10 / span).map_or(9, |at| at.min(9));
            parts[at] += u128::from(row.bytes());
            total += u128::from(row.bytes());
        }
        let rates = parts.map(|bytes| bytes * MICROS * 10 / span);
        let low = rates.iter().copied().min().unwrap_or(0);
        let high = rates.iter().copied().max().unwrap_or(0);
        let value = total * MICROS / span;
        self.lines
            .push(Line::clamped(name, Unit::Count, value, low, high));
        Ok(())
    }

    fn restarted(
        &mut self,
        workload: &Workload,
        (load, restart): (&Phase, &Phase),
        span_end: u128,
    ) -> Result<(), Refusal> {
        let command = restart
            .command_us()
            .expect("a restart phase holds command_us");
        let span_s = u128::from(workload.restart_span_s());
        let within = |row: &Row| u128::from(row.end_us()) <= span_end;
        let population = workload.population_objects();
        let fetched = restart
            .rows()
            .iter()
            .filter(|row| row.op() == Op::Fill && within(row))
            .count();
        self.counted("origin-load", fetched)?;
        let repeated = match workload.composition() {
            Some(_) => keys(load, population).1,
            None => 0,
        };
        if repeated > 0 {
            self.notes.push(format!(
                "first-recovered-hit: phase load holds more than one acknowledged fill for {repeated} \
                 of the {population} keys below population_objects, so the file holds the rows of \
                 more than one unit; a row states no unit, and under a composition an acknowledged \
                 replace of one unit would read as a cold open of every unit, so the line is left \
                 out"
            ));
        } else {
            let cold = restart.rows().iter().any(|row| {
                row.op() == Op::Replace && row.outcome() == Outcome::Acked && within(row)
            });
            let written = restart
                .rows()
                .iter()
                .filter(|row| wrote(row, span_end, population));
            self.counted("first-recovered-hit", written.count())?;
            let filled = acknowledged(restart, span_end, population);
            let recovered = || {
                hits(restart)
                    .filter(|hit| within(hit) && hit.key() < population)
                    .filter(|hit| {
                        filled
                            .get(&hit.key())
                            .is_none_or(|&end| end >= hit.end_us())
                    })
            };
            self.counted("first-recovered-hit", recovered().count())?;
            let first = match cold {
                true => None,
                false => recovered().map(|hit| hit.end_us()).min(),
            };
            let value = match first {
                Some(end) => u128::from(end - command),
                None => {
                    let found = match cold {
                        true => "an acknowledged replace inside the span, which a warm tenure \
                                 refuses, so the open was cold and recovered no object"
                            .to_owned(),
                        false => format!("no recovered hit within {span_s} s of command_us"),
                    };
                    self.notes.push(format!(
                        "first-recovered-hit: phase restart holds {found}; the line reads \
                         restart_span_s"
                    ));
                    span_s * MICROS
                }
            };
            self.lines.push(Line::clamped(
                "first-recovered-hit",
                Unit::MicrosAsSeconds,
                value,
                value,
                value,
            ));
        }
        let inside = restart.rows().iter().any(within);
        let load = fetched as u128;
        if !inside {
            let rows = restart.rows().len();
            self.notes.push(format!(
                "origin-load: phase restart holds no row inside the span ({rows} rows in the phase)"
            ));
        } else {
            self.lines
                .push(Line::clamped("origin-load", Unit::Count, load, load, load));
        }
        Ok(())
    }

    /// Pushes the `refill-time` line where `refill` holds exactly one acknowledged fill of each
    /// key below `population_objects`, `load` holds no more acknowledged fills of those keys
    /// than there are keys, and the time is below `refill_cap_s`: the time from the `command_us`
    /// of `refill` to the last of its acknowledged fills of those keys.
    ///
    /// The checks run in this order. The row limit counts every acknowledged fill of `refill`,
    /// one of a key at or above `population_objects` included, and refuses ahead of the vector
    /// of keys. A missing key gives its note whatever else the file holds. A key below
    /// `population_objects` acknowledged more than once gives the second note: one unit's refill
    /// acknowledges no key twice, so such a phase is not one unit's. A key at or above
    /// `population_objects` acknowledged more than once gives no note. A `load` that holds more
    /// acknowledged fills of keys below `population_objects` than `population_objects` gives the
    /// third note: one unit's load acknowledges no key twice either, so such a file is not one
    /// unit's. A time of `refill_cap_s` or longer gives the fourth note: a refill prints its
    /// line only where it takes less than the cap.
    ///
    /// The samples name no unit. This function reads `load` for that one count and takes the
    /// keys and the time from `refill`. Units whose acknowledged refill keys are disjoint and
    /// together hold every key pass the key checks, and they read as one unit where `load` does
    /// not show them: the units' load phases were cut out of the file, or their loads are
    /// themselves short. Their pooled fills are then timed as one refill, from the `command_us`
    /// of `refill`, in a merged file the least of the units', to the last of those fills, and
    /// get a line only where that time is below `refill_cap_s`. A note of the cap on such a
    /// file shows no unit that reached its own cap.
    fn refilled(
        &mut self,
        workload: &Workload,
        load: &Phase,
        refill: &Phase,
    ) -> Result<(), Refusal> {
        self.counted("refill-time", acked(refill).count())?;
        let population = workload.population_objects();
        let of_population = || acked(refill).filter(|fill| fill.key() < population);
        let (held, repeated) = keys(refill, population);
        if held < population {
            self.notes.push(format!(
                "refill-time: the acknowledged fills hold {held} of {population} keys below \
                 population_objects"
            ));
            return Ok(());
        }
        if repeated > 0 {
            self.notes.push(format!(
                "refill-time: phase refill holds more than one acknowledged fill for {repeated} of \
                 {population} keys below population_objects; a refill time is one unit's, and one \
                 unit's refill acknowledges no key twice"
            ));
            return Ok(());
        }
        let refused = |row: &&Row| row.op() == Op::Fill && row.outcome() == Outcome::Refused;
        let refused = refill.rows().iter().filter(refused).count();
        if workload.composition().is_some() && refused > 0 {
            self.notes.push(format!(
                "refill-time: {refused} of the fills of phase refill ended refused; under a \
                 composition a refill starts the fill of each key once, so a refill that holds a \
                 refused fill is no whole refill of one unit"
            ));
            return Ok(());
        }
        let loaded = acked(load).filter(|fill| fill.key() < population).count() as u64;
        if loaded > population {
            self.notes.push(format!(
                "refill-time: phase load holds {loaded} acknowledged fills of the {population} keys \
                 below population_objects; a refill time is one unit's, and one unit's load \
                 acknowledges no key twice"
            ));
            return Ok(());
        }
        let command = refill
            .command_us()
            .expect("a refill phase holds command_us");
        let last = of_population()
            .map(|fill| fill.end_us())
            .max()
            .unwrap_or(command);
        let value = u128::from(last - command);
        let cap_s = workload.refill_cap_s();
        if value >= u128::from(cap_s) * MICROS {
            self.notes.push(format!(
                "refill-time: the last acknowledged fill of a key below population_objects ends \
                 {}.{:06} s behind command_us, at or above refill_cap_s of {cap_s} s; a refill \
                 that takes the cap or longer prints no line",
                value / MICROS,
                value % MICROS
            ));
            return Ok(());
        }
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
