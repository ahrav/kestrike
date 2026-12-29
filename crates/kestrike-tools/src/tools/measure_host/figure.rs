//! `Figures::of` reads each `cell-samples` twice because `Shared::window` needs every unit's span before a row can be placed in it.
//! `read` returns a `judge` refusal when the file's SHA-256 differs from the record's `samples_sha256`, so both reads parse the same bytes.

use std::collections::HashSet;
use std::fmt::Display;

use super::command::{Asked, Call};
use super::unit::{Host, Refusal, Unit, opened, refusal};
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
const EDGES_BYTES: u128 = 128;
const RECORD_MAX_BYTES: u128 = 1 << 30;
const SHARED: [PhaseName; 3] = [PhaseName::Load, PhaseName::Steady, PhaseName::Saturation];
pub(super) const COUNTED_LEAST_US: u64 = 5 * MICROS;
const QUANTILES: [Named; 3] = [("p50", P50), ("p90", P90), ("p99", P99)];

fn refused(why: impl Display) -> Refusal {
    refusal("judge", format!("{SAMPLES}: {why}"))
}

fn as_the_cell_ends(samples: &Samples, workload: &Workload) -> Result<(), String> {
    let tape = Tape::of(workload, samples.header().seed()).ok_or("its seed gives no tape")?;
    let bytes = tape.bytes();
    let mut keys = HashSet::new();
    for phase in samples.phases() {
        let (name, rows, end_us) = (phase.name(), phase.rows(), phase.end_us());
        let from = phase.command_us().unwrap_or(phase.begin_us());
        let cutoff = match name {
            PhaseName::Saturation => workload.saturation_s(),
            PhaseName::Restart => workload.restart_span_s(),
            PhaseName::Refill => workload.refill_cap_s(),
            PhaseName::Load | PhaseName::Steady => u64::MAX / MICROS,
        };
        let cutoff = from.saturating_add(cutoff * MICROS);
        let least = cutoff * u64::from(name == PhaseName::Saturation);
        let last = rows.iter().map(Row::end_us).max();
        let closes = last.map_or(end_us >= least, |last| end_us == last.max(least));
        let (loading, refilling) = (name == PhaseName::Load, name == PhaseName::Refill);
        let late = |row: &Row| cutoff <= [row.start_us(), row.end_us()][usize::from(refilling)];
        let fault = if rows.iter().any(|row| row.bytes() != bytes(row.key())) {
            "holds a row of another size than the tape gives its key"
        } else if loading && rows.iter().any(|row| row.outcome() != Outcome::Acked) {
            "holds a fill that is not acknowledged"
        } else if refilling && !rows.iter().all(|row| keys.insert(row.key())) {
            "holds two fills of one key"
        } else if !closes {
            "ends elsewhere than at its last row, or for saturation at saturation_s where that is later"
        } else if rows.iter().any(late) {
            "holds a row that started, or for refill ended, at or behind its cutoff"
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
    if unit.short && samples.phases().len() > SHARED.len() {
        return Err(refused("it holds other phases than its record"));
    }
    match judge::judge(workload, samples) {
        Err(judge::Refusal::Absent(PhaseName::Restart)) if unit.short => {}
        judged => return judged.map_err(refused),
    }
    let notes = samples.phases().iter().map(|phase| {
        let ended = |outcome| {
            let rows = phase.rows().iter();
            rows.filter(|row| row.outcome() == outcome).count()
        };
        let (refused, error) = (ended(Outcome::Refused), ended(Outcome::Error));
        let word = phase.name().word();
        format!("phase {word}: {refused} refused and {error} error rows count for no measure")
    });
    let kind = workload.kind();
    Ok(Verdict::new(kind, &[], Vec::new(), notes.collect()))
}

fn judged(unit: Unit, call: &Call, phases: &mut [Shared]) -> Result<(Unit, Verdict), Refusal> {
    let (_, workload, Host { now_us: now, .. }) = call;
    let samples = read(&unit)?;
    let (header, record) = (samples.header(), &unit.record);
    record.holds("run", Value::Text(header.run().to_owned()), "judge")?;
    record.holds("seed", Value::Integer(header.seed()), "judge")?;
    let last = samples.phases().last().map_or(0, Phase::end_us);
    if last > *now {
        let why = format!("{SAMPLES} ends at {last}, above this boot's monotonic clock at {now}");
        return Err(refusal("stale", why));
    }
    let verdict = verdict(&unit, &samples, workload)?;
    as_the_cell_ends(&samples, workload).map_err(refused)?;
    samples.taped(workload).map_err(refused)?;
    let saturation = samples.phase(PhaseName::Saturation).expect("a judged run");
    let hits = |row: &Row| u128::from(row.outcome() == Outcome::Hit) * u128::from(row.bytes());
    let hits = saturation.rows().iter().map(hits).sum();
    let span_us = saturation.end_us() - saturation.begin_us();
    let [stated_us, hit_bytes, compared] = unit.saturation;
    if [u128::from(span_us), hits] != [stated_us, hit_bytes] {
        let why = "its generator holds another span_us or hit_bytes than its saturation";
        return Err(refusal("generator", why));
    }
    let record = |row: &Row| {
        let classes = workload
            .object_bytes()
            .iter()
            .zip(workload.metadata_bytes());
        let metadata = classes.filter(|(body, _)| **body == row.bytes());
        let most = metadata.map(|(_, metadata)| *metadata).max();
        let most = most.expect("a row of the size of a class, as the tape gives its key");
        (u128::from(row.bytes()) + u128::from(most)).min(RECORD_MAX_BYTES)
    };
    let gets = |outcome| {
        let rows = saturation.rows().iter().filter(|row| row.op() == Op::Get);
        rows.filter(move |row| row.outcome() == outcome)
    };
    let least = gets(Outcome::Hit).count() as u128 * EDGES_BYTES;
    let most = gets(Outcome::Hit).chain(gets(Outcome::Error)).map(record);
    let read = least..=most.sum();
    if unit.stated("compare") == "\"edges\"" && !read.contains(&compared) {
        let why =
            "its generator holds compared_bytes that the gets of its saturation cannot have read";
        return Err(refusal("generator", why));
    }
    for shared in phases {
        let phase = samples.phase(shared.name).expect("a judged phase");
        shared.spans.push((phase.begin_us(), phase.end_us()));
        let gets = phase.rows().iter().filter(|row| row.op() == Op::Get);
        let last = gets.map(Row::intended_us).max();
        shared.offered_us = shared.offered_us.min(last.unwrap_or(u64::MAX));
    }
    Ok((unit, verdict))
}

pub(super) struct Shared {
    pub(super) name: PhaseName,
    spans: Vec<(u64, u64)>,
    /// Each owner with an `Op::Get` contributes its last `intended_us`. The minimum is the inclusive cutoff of the gets that `Figures::of` counts as due; an empty set yields `u64::MAX`.
    offered_us: u64,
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
        begin.zip(end).expect("the call names an owner")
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
                let part = u128::from(burst).div_ceil(bytes.len() as u128);
                let mut left_out = vec![0; bytes.len()];
                let last = self.ended.iter().position(|(_, owner, own)| {
                    left_out[*owner] += u128::from(*own);
                    left_out.iter().all(|own| *own >= part)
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
        let named = |at: Option<usize>| asked.units[at.expect("an owner")].1.as_str();
        let spans = || self.spans.iter();
        let shortest = spans().map(|(begin, end)| end - begin).min().unwrap_or(0);
        if self.us() == 0 || self.us() * 10 < u128::from(shortest) * 9 {
            let late = named(spans().position(|(own, _)| *own == begin));
            let early = named(spans().position(|(_, own)| *own == end));
            let ends = format!("it began last at {begin} and {early} ended first at {end}");
            let under = format!("under nine tenths of the shortest span of {shortest} us");
            let why = format!("in phase {word} {ends}: the shared window is {under}");
            return Err(refusal("apart", why).of(late));
        }
        if let Some(least) = idle(&self.bytes) {
            let (own, total) = (self.bytes[least], self.total());
            let under = "in the shared window, none or under one tenth of an even share";
            let why = format!("in phase {word} it ended {own} of all {total} bytes {under}");
            return Err(refusal("idle", why).of(named(Some(least))));
        }
        Ok(())
    }
}

pub(super) type Ranked = (&'static str, [Option<u64>; 3]);
type Named = (&'static str, Quantile);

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
    fn of(name: &'static str, rows: &[Row], asked: &[Named], of: impl Fn(&Row) -> bool) -> Self {
        let rows: Vec<&Row> = rows.iter().filter(|row| of(row)).collect();
        let side = |from: fn(&Row) -> u64| {
            let values = rows.iter().map(|row| row.end_us() - from(row));
            let mut values: Vec<u64> = values.collect();
            values.sort_unstable();
            let at = |rank: u64| values[rank as usize - 1];
            let ranks = |q: Quantile| ranked(values.len() as u64, q).map(|rank| rank.map(at));
            let asked = if values.is_empty() { &[] } else { asked };
            asked.iter().map(|(name, q)| (*name, ranks(*q))).collect()
        };
        Latency {
            name,
            count: rows.len(),
            submit_intended: [side(Row::start_us), side(Row::intended_us)],
        }
    }
}

pub(super) struct Figures {
    pub(super) owners: Vec<(Unit, Verdict)>,
    pub(super) phases: [Shared; 3],
    pub(super) extent: (u64, u64),
    pub(super) latencies: [Latency; 4],
    pub(super) delivered: usize,
    /// `None` where no get of `steady` was due.
    pub(super) delivered_ppm: Option<u128>,
}

impl Figures {
    pub(super) fn of(call: &Call, units: Vec<Unit>) -> Result<Figures, Refusal> {
        let (asked, workload, _) = call;
        let mut phases = SHARED.map(|name| Shared {
            name,
            spans: Vec::new(),
            offered_us: u64::MAX,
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
        #[cfg(test)]
        tests::BETWEEN
            .take()
            .into_iter()
            .for_each(|between| between());
        let (mut timed, mut due, mut delivered) = (Vec::new(), 0u128, 0);
        let mut extent = (u64::MAX, 0);
        for (at, ((unit, _), (_, named))) in owners.iter().zip(&asked.units).enumerate() {
            let samples = read(unit).map_err(|refusal| refusal.of(named))?;
            if let [first, .., last] = samples.phases() {
                extent = (extent.0.min(first.begin_us()), extent.1.max(last.end_us()));
            }
            for shared in &mut phases {
                let (steady, (begin, end)) = (shared.name == PhaseName::Steady, shared.window());
                let phase = samples.phase(shared.name).expect("a judged phase");
                let held = |row: &&Row| (begin..=end).contains(&row.end_us());
                let offered = begin..=shared.offered_us;
                let wanted = |row: &&Row| {
                    steady && row.op() == Op::Get && offered.contains(&row.intended_us())
                };
                for row in phase.rows().iter().filter(wanted) {
                    due += 1;
                    let answered = matches!(row.outcome(), Outcome::Hit | Outcome::Miss);
                    delivered += usize::from(answered && row.end_us() <= shared.offered_us);
                }
                let hits_alone = shared.name == PhaseName::Saturation;
                let mut bytes = 0;
                for row in phase.rows().iter().filter(held) {
                    let outcome = row.outcome();
                    let requests = &mut shared.requests;
                    requests.all += u64::from(outcome != Outcome::Miss);
                    requests.refused += u64::from(outcome == Outcome::Refused);
                    requests.failed += u64::from(outcome == Outcome::Error);
                    if matches!(outcome, Outcome::Hit | Outcome::Acked) {
                        bytes += u128::from(row.bytes());
                        if !hits_alone || row.op() == Op::Get {
                            shared.count(at, begin, (row.end_us(), row.bytes()));
                        }
                        timed.extend(steady.then_some(*row));
                    }
                }
                shared.bytes.push(bytes);
            }
        }
        phases.iter_mut().for_each(Shared::ordered);
        phases.iter().try_for_each(|one| one.admitted(asked))?;
        let p99 = &QUANTILES[2..];
        let hit = |row: &Row| row.op() == Op::Get;
        let largest = |row: &Row| hit(row) && row.bytes() == workload.large_object_bytes();
        let pooled = Latency::of("request-latency", &timed, &QUANTILES, |_| true);
        let hits = Latency::of("hit-latency", &timed, &QUANTILES, hit);
        let large = Latency::of("hit-latency-large", &timed, p99, largest);
        let fills = Latency::of("fill-latency", &timed, p99, |row| !hit(row));
        Ok(Figures {
            delivered,
            delivered_ppm: (delivered as u128 * u128::from(MICROS)).checked_div(due),
            latencies: [pooled, hits, large, fills],
            phases,
            extent,
            owners,
        })
    }
}

#[cfg(test)]
#[path = "figure_tests.rs"]
mod tests;
