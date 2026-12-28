use std::fmt::Display;

use super::command::{Asked, Call};
use super::unit::{Refusal, Unit, opened, refusal};
use crate::measure::bounds::{COUNT_MAX, P50, P90, P99, Quantile, ranks};
use crate::measure::judge::{self, Verdict};
use crate::measure::reader::Value;
use crate::measure::samples::{Op, Outcome, Phase, PhaseName, Row, Samples};
use crate::measure::tape::Tape;
use crate::measure::workload::Workload;
use crate::python::hexdigest;

const SAMPLES: &str = "cell-samples";
const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const MICROS: u64 = 1_000_000;
const SHARED: [PhaseName; 3] = [PhaseName::Load, PhaseName::Steady, PhaseName::Saturation];
const COUNTED_LEAST_US: u64 = 5 * MICROS;
const QUANTILES: [(&str, Quantile); 3] = [("p50", P50), ("p90", P90), ("p99", P99)];

fn refused(why: impl Display) -> Refusal {
    refusal("judge", format!("{SAMPLES}: {why}"))
}

fn as_the_cell_ends(samples: &Samples, workload: &Workload) -> Result<(), String> {
    let tape = Tape::of(workload, samples.header().seed()).ok_or("its seed gives no tape")?;
    let bytes = tape.bytes();
    for phase in samples.phases() {
        let (name, rows, end_us) = (phase.name(), phase.rows(), phase.end_us());
        let cutoff = workload.saturation_s() * MICROS;
        let cutoff = phase.begin_us().saturating_add(cutoff);
        let cutoff = (name == PhaseName::Saturation).then_some(cutoff);
        let close = rows.iter().map(Row::end_us).max().max(cutoff);
        let command = phase.command_us().unwrap_or(end_us);
        let capped = end_us.saturating_sub(command) >= workload.refill_cap_s() * MICROS;
        let loading = name == PhaseName::Load;
        let fault = if rows.iter().any(|row| row.bytes() != bytes(row.key())) {
            "holds a row of another size than the tape gives its key"
        } else if loading && rows.iter().any(|row| row.outcome() != Outcome::Acked) {
            "holds a fill that is not acknowledged"
        } else if close.is_some_and(|close| close != end_us) {
            "ends elsewhere than at its last row, or for saturation at saturation_s where that is later"
        } else if capped && name == PhaseName::Refill {
            "ends at or behind refill_cap_s"
        } else {
            continue;
        };
        return Err(format!("phase {} {fault}", name.word()));
    }
    Ok(())
}

fn read(unit: &Unit) -> Result<Samples, Refusal> {
    let (_, bytes) = opened(&unit.dir, SAMPLES, SAMPLES_MAX_BYTES)?;
    let digest = Value::Text(hexdigest(&bytes));
    unit.record.holds("samples_sha256", digest, "judge")?;
    Samples::read(&bytes).map_err(refused)
}

fn verdict(unit: &Unit, samples: &Samples, workload: &Workload) -> Result<Verdict, Refusal> {
    if !unit.short {
        return judge::judge(workload, samples).map_err(refused);
    }
    let (header, record) = (samples.header(), &unit.record);
    let digest = Value::Text(header.workload_sha256().to_owned());
    record.holds("workload_sha256", digest, "judge")?;
    record.holds("kind", Value::Text(header.kind().to_owned()), "judge")?;
    let held = samples.phases().iter().map(Phase::name);
    if !held.eq(SHARED) {
        return Err(refused("it holds other phases than its record"));
    }
    let mut notes = Vec::new();
    for phase in samples.phases() {
        let ended = |outcome| {
            let rows = phase.rows().iter();
            rows.filter(|row| row.outcome() == outcome).count()
        };
        let (phase, count) = (phase.name(), ended(Outcome::Mismatched));
        if count > 0 {
            return Err(refused(judge::Refusal::Mismatched { phase, count }));
        }
        let (refused, error) = (ended(Outcome::Refused), ended(Outcome::Error));
        let word = phase.word();
        notes.push(format!(
            "phase {word}: {refused} refused and {error} error rows count for no measure"
        ));
    }
    let kind = workload.kind();
    Ok(Verdict::new(kind, &judge::MEASURES, Vec::new(), notes))
}

fn judged(unit: Unit, call: &Call, phases: &mut [Shared]) -> Result<(Unit, Verdict), Refusal> {
    let (_, workload, host) = call;
    let samples = read(&unit)?;
    let (header, record) = (samples.header(), &unit.record);
    record.holds("run", Value::Text(header.run().to_owned()), "judge")?;
    record.holds("seed", Value::Integer(header.seed()), "judge")?;
    let last = samples.phases().last().map_or(0, Phase::end_us);
    if last > host.now_us {
        let why = format!("{SAMPLES} ends at {last}, above this boot's monotonic clock");
        return Err(refusal("stale", why));
    }
    let verdict = verdict(&unit, &samples, workload)?;
    samples.taped(workload).map_err(refused)?;
    as_the_cell_ends(&samples, workload).map_err(refused)?;
    for shared in phases {
        let phase = samples.phase(shared.name).expect("a judged phase");
        let (begin, end) = (phase.begin_us(), phase.end_us());
        let rows = phase.rows().iter();
        let hits = rows.filter(|row| row.outcome() == Outcome::Hit);
        let hits = hits.map(|row| u128::from(row.bytes())).sum();
        let generated = [u128::from(end - begin), hits];
        if shared.name == PhaseName::Saturation && generated != unit.saturation {
            let why = "its generator holds another span_us or hit_bytes than its saturation";
            return Err(refusal("generator", why));
        }
        shared.spans.push((begin, end));
    }
    Ok((unit, verdict))
}

pub(super) struct Shared {
    pub(super) name: PhaseName,
    spans: Vec<(u64, u64)>,
    pub(super) bytes: Vec<u128>,
    pub(super) requests: Requests,
    burst: Burst,
    settled_bytes: Vec<u128>,
    ended: Vec<(u64, usize, u64)>,
}

#[derive(Default)]
pub(super) struct Requests {
    pub(super) all: u64,
    pub(super) refused: u64,
    pub(super) failed: u64,
}

#[derive(Clone, Copy)]
pub(super) enum Burst {
    Seconds(u64),
    Bytes(u64),
}

pub(super) struct Settled {
    pub(super) burst: Burst,
    pub(super) begin_us: u64,
    pub(super) us: u64,
    pub(super) bytes: Vec<u128>,
}

fn idle(bytes: &[u128]) -> Option<usize> {
    let (total, count) = (bytes.iter().sum::<u128>(), bytes.len() as u128);
    let mut owners = bytes.iter();
    owners.position(|own| *own == 0 || own * count * 10 < total)
}

impl Shared {
    pub(super) fn window(&self) -> (u64, u64) {
        let begin = self.spans.iter().map(|(begin, _)| *begin).max();
        let end = self.spans.iter().map(|(_, end)| *end).min();
        begin.zip(end).unwrap_or((0, 0))
    }

    fn us(&self) -> u128 {
        let (begin, end) = self.window();
        u128::from(end.saturating_sub(begin))
    }

    fn count(&mut self, owner: usize, begin_us: u64, (end_us, bytes): (u64, u64)) {
        match self.burst {
            Burst::Bytes(_) => self.ended.push((end_us, owner, bytes)),
            Burst::Seconds(seconds) => {
                let behind = end_us.saturating_sub(begin_us) >= seconds * MICROS;
                self.settled_bytes[owner] += u128::from(if behind { bytes } else { 0 });
            }
        }
    }

    fn ordered(&mut self) {
        self.ended.sort_unstable_by_key(|(end_us, ..)| *end_us);
    }

    pub(super) fn settled(&self) -> Option<Settled> {
        let (begin, end) = self.window();
        let mut bytes = self.settled_bytes.clone();
        let begin_us = match self.burst {
            Burst::Seconds(seconds) => begin.checked_add(seconds * MICROS)?,
            Burst::Bytes(burst) => {
                let mut left_out = 0;
                let last = self.ended.iter().position(|(_, _, bytes)| {
                    left_out += u128::from(*bytes);
                    left_out >= u128::from(burst)
                })?;
                let begin_us = self.ended[last].0;
                let behind = self.ended[last + 1..].iter();
                for (_, owner, own) in behind.filter(|(end_us, ..)| *end_us > begin_us) {
                    bytes[*owner] += u128::from(*own);
                }
                begin_us
            }
        };
        let us = end.checked_sub(begin_us)?;
        (us >= COUNTED_LEAST_US).then_some(Settled {
            burst: self.burst,
            begin_us,
            us,
            bytes,
        })
    }

    pub(super) fn total(&self) -> u128 {
        self.bytes.iter().sum()
    }

    pub(super) fn rate(&self, bytes: u128) -> u128 {
        bytes * u128::from(MICROS) / self.us()
    }

    fn admitted(&self, asked: &Asked) -> Result<(), Refusal> {
        let (word, (begin, end)) = (self.name.word(), self.window());
        let named = |at: Option<usize>| asked.units[at.unwrap_or(0)].1.as_str();
        let spans = || self.spans.iter();
        let shortest = spans().map(|(begin, end)| end - begin).min().unwrap_or(0);
        if self.us() == 0 || self.us() * 10 < u128::from(shortest) * 9 {
            let late = named(spans().position(|(own, _)| *own == begin));
            let early = named(spans().position(|(_, own)| *own == end));
            let why = format!(
                "in phase {word} it began last at {begin} and {early} ended first at {end}: the \
                 shared window is under nine tenths of the shortest span of {shortest} us"
            );
            return Err(refusal("apart", why).of(late));
        }
        if let Some(least) = idle(&self.bytes) {
            let (own, total) = (self.bytes[least], self.total());
            let why = format!(
                "in phase {word} it ended {own} of the {total} bytes that the owners ended in the \
                 shared window, none or under one tenth of an even share"
            );
            return Err(refusal("idle", why).of(named(Some(least))));
        }
        Ok(())
    }
}

struct Timed {
    behind_us: [u64; 2],
    fill: bool,
    large: bool,
}

pub(super) type Ranked = (&'static str, [Option<u64>; 3]);

fn ranked(count: u64, q: Quantile) -> [Option<u64>; 3] {
    let interval = (count <= COUNT_MAX).then(|| ranks(count, q));
    let [low, high] = interval.map_or([None; 2], |ranks| [ranks.low(), ranks.high()]);
    [Some(q.nearest_rank(count)), low, high]
}

pub(super) struct Latency {
    pub(super) name: &'static str,
    pub(super) count: usize,
    pub(super) submit_intended: [Vec<Ranked>; 2],
}

impl Latency {
    fn of(
        name: &'static str,
        timed: &[Timed],
        quantiles: &[(&'static str, Quantile)],
        held: fn(&Timed) -> bool,
    ) -> Latency {
        let side = |on: usize| {
            let rows = timed.iter().filter(|row| held(row));
            let mut values: Vec<u64> = rows.map(|row| row.behind_us[on]).collect();
            values.sort_unstable();
            let at = |rank: u64| values[rank as usize - 1];
            let quantiles = quantiles.iter().filter(|_| !values.is_empty());
            let ranks = |q: Quantile| ranked(values.len() as u64, q).map(|rank| rank.map(at));
            quantiles.map(|(name, q)| (*name, ranks(*q))).collect()
        };
        Latency {
            name,
            count: timed.iter().filter(|row| held(row)).count(),
            submit_intended: [side(0), side(1)],
        }
    }
}

pub(super) struct Figures {
    pub(super) owners: Vec<(Unit, Verdict)>,
    pub(super) phases: [Shared; 3],
    pub(super) extent: (u64, u64),
    pub(super) latencies: [Latency; 4],
    pub(super) delivered: usize,
    pub(super) delivered_ppm: u128,
}

impl Figures {
    pub(super) fn of(call: &Call, units: Vec<Unit>) -> Result<Figures, Refusal> {
        let (asked, workload, _) = call;
        let mut phases = SHARED.map(|name| Shared {
            name,
            spans: Vec::new(),
            bytes: Vec::new(),
            requests: Requests::default(),
            burst: match (name, asked.burst_bytes) {
                (PhaseName::Load, Some(bytes)) => Burst::Bytes(bytes),
                _ => Burst::Seconds(asked.burst_s),
            },
            settled_bytes: vec![0; units.len()],
            ended: Vec::new(),
        });
        let mut owners = Vec::with_capacity(units.len());
        for (unit, (_, named)) in units.into_iter().zip(&asked.units) {
            let owner = judged(unit, call, &mut phases);
            owners.push(owner.map_err(|refusal| refusal.of(named))?);
        }
        let (mut timed, mut misses, mut extent) = (Vec::new(), 0, (u64::MAX, 0));
        for (at, ((unit, _), (_, named))) in owners.iter().zip(&asked.units).enumerate() {
            let samples = read(unit).map_err(|refusal| refusal.of(named))?;
            if let [first, .., last] = samples.phases() {
                extent = (extent.0.min(first.begin_us()), extent.1.max(last.end_us()));
            }
            for shared in &mut phases {
                let (steady, (begin, end)) = (shared.name == PhaseName::Steady, shared.window());
                let rows = samples.phase(shared.name).map_or(&[][..], Phase::rows);
                let held = |row: &&Row| (begin..=end).contains(&row.end_us());
                let hits_alone = shared.name == PhaseName::Saturation;
                let mut bytes = 0;
                for row in rows.iter().filter(held) {
                    let (fill, outcome) = (row.op() == Op::Fill, row.outcome());
                    misses += usize::from(steady && outcome == Outcome::Miss);
                    let requests = &mut shared.requests;
                    requests.all += u64::from(outcome != Outcome::Miss);
                    requests.refused += u64::from(outcome == Outcome::Refused);
                    requests.failed += u64::from(outcome == Outcome::Error);
                    if !matches!(outcome, Outcome::Hit | Outcome::Acked) {
                        continue;
                    }
                    bytes += u128::from(row.bytes());
                    if !(hits_alone && fill) {
                        shared.count(at, begin, (row.end_us(), row.bytes()));
                    }
                    if steady {
                        timed.push(Timed {
                            behind_us: [row.start_us(), row.intended_us()]
                                .map(|from| row.end_us() - from),
                            fill,
                            large: !fill && row.bytes() == workload.large_object_bytes(),
                        });
                    }
                }
                shared.bytes.push(bytes);
            }
        }
        phases.iter_mut().for_each(Shared::ordered);
        let mut shared = phases.iter();
        shared.try_for_each(|shared| shared.admitted(asked))?;
        let p99 = &QUANTILES[2..];
        let latencies = [
            Latency::of("request-latency", &timed, &QUANTILES, |_| true),
            Latency::of("hit-latency", &timed, &QUANTILES, |row| !row.fill),
            Latency::of("hit-latency-large", &timed, p99, |row| row.large),
            Latency::of("fill-latency", &timed, p99, |row| row.fill),
        ];
        let delivered = latencies[1].count + misses;
        let [_, steady, _] = &phases;
        let due = u128::from(workload.requests_per_second()) * owners.len() as u128 * steady.us();
        Ok(Figures {
            delivered,
            delivered_ppm: delivered as u128 * u128::from(MICROS * MICROS) / due,
            latencies,
            phases,
            extent,
            owners,
        })
    }
}

#[cfg(test)]
#[path = "figure_tests.rs"]
mod tests;
