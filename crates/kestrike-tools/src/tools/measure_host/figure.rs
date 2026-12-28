use super::command::Asked;
use super::unit::{Host, Refusal, SAMPLES, Unit};
use crate::measure::bounds::{COUNT_MAX, P50, P90, P99, Quantile, ranks};
use crate::measure::input;
use crate::measure::judge::{self, Verdict};
use crate::measure::samples::{Op, Outcome, Phase, PhaseName, Row, Samples};
use crate::measure::workload::Workload;
use crate::python::hexdigest;

const SAMPLES_MAX_BYTES: u64 = 1 << 33;
const MICROS: u128 = 1_000_000;
const SHARED: [PhaseName; 3] = [PhaseName::Load, PhaseName::Steady, PhaseName::Saturation];
pub(super) const STEADY: usize = 1;
const QUANTILES: [(&str, Quantile); 3] = [("p50", P50), ("p90", P90), ("p99", P99)];

struct Counted {
    end_us: u64,
    bytes: u64,
    submit_us: u64,
    intended_us: u64,
    fill: bool,
}

struct Kept {
    begin_us: u64,
    end_us: u64,
    counted: Vec<Counted>,
}

pub(super) struct Owner {
    pub(super) unit: Unit,
    pub(super) verdict: Verdict,
    kept: [Kept; 3],
    misses: Vec<u64>,
}

fn counted(row: &Row) -> Option<Counted> {
    let fill = match (row.op(), row.outcome()) {
        (Op::Get, Outcome::Hit) => false,
        (Op::Fill, Outcome::Acked) => true,
        _ => return None,
    };
    Some(Counted {
        end_us: row.end_us(),
        bytes: row.bytes(),
        submit_us: row.end_us() - row.start_us(),
        intended_us: row.end_us() - row.intended_us(),
        fill,
    })
}

impl Owner {
    fn judged(unit: Unit, run: &str, workload: &Workload, host: &Host) -> Result<Owner, Refusal> {
        let refused = |why: String| Refusal::new("judge", format!("{SAMPLES}: {why}"));
        let bytes = input::file(&unit.dir.join(SAMPLES), SAMPLES_MAX_BYTES);
        let bytes = bytes.map_err(|why| Refusal::new("missing", format!("{SAMPLES}: {why}")))?;
        if hexdigest(&bytes) != unit.samples_sha256 {
            let why = "its bytes have another SHA-256 than the record's samples_sha256";
            return Err(refused(why.to_owned()));
        }
        let samples = Samples::read(&bytes).map_err(|refusal| refused(refusal.to_string()))?;
        drop(bytes);
        let header = samples.header();
        if header.run() != run || !unit.alike.contains(&("seed", header.seed().to_string())) {
            return Err(refused("its header names another run or seed".to_owned()));
        }
        let last = samples.phases().last().map_or(0, Phase::end_us);
        if last > host.now_us {
            let why = format!("{SAMPLES} ends at {last}, above this boot's monotonic clock");
            return Err(Refusal::new("stale", why));
        }
        let verdict = judge::judge(workload, &samples).map_err(|why| refused(why.to_string()))?;
        let taped = samples.taped(workload);
        taped.map_err(|why| refused(why.to_string()))?;
        let phase = |name| samples.phase(name).expect("a judged file holds each phase");
        let kept = SHARED.map(|name| Kept {
            begin_us: phase(name).begin_us(),
            end_us: phase(name).end_us(),
            counted: phase(name).rows().iter().filter_map(counted).collect(),
        });
        let steady = phase(PhaseName::Steady).rows().iter();
        let misses = steady.filter(|row| row.outcome() == Outcome::Miss);
        Ok(Owner {
            verdict,
            kept,
            misses: misses.map(Row::end_us).collect(),
            unit,
        })
    }
}

pub(super) struct Shared {
    pub(super) name: PhaseName,
    pub(super) begin_us: u64,
    pub(super) end_us: u64,
    pub(super) bytes: Vec<u128>,
}

fn idle(bytes: &[u128]) -> Option<usize> {
    let (total, count) = (bytes.iter().sum::<u128>(), bytes.len() as u128);
    let mut owners = bytes.iter();
    owners.position(|own| *own == 0 || own * count * 10 < total)
}

impl Shared {
    fn of(at: usize, owners: &[Owner]) -> Result<Shared, Refusal> {
        let late = owners.iter().max_by_key(|owner| owner.kept[at].begin_us);
        let early = owners.iter().min_by_key(|owner| owner.kept[at].end_us);
        let (late, early) = late
            .zip(early)
            .expect("unit::read refuses a call of no owner");
        let mut shared = Shared {
            name: SHARED[at],
            begin_us: late.kept[at].begin_us,
            end_us: early.kept[at].end_us,
            bytes: Vec::new(),
        };
        let spans = owners.iter().map(|owner| &owner.kept[at]);
        let shortest = spans.map(|kept| kept.end_us - kept.begin_us).min();
        let shortest = u128::from(shortest.unwrap_or(0));
        let word = shared.name.word();
        if shared.us() == 0 || shared.us() * 10 < shortest * 9 {
            let (begin, end, early) = (shared.begin_us, shared.end_us, &early.unit.serial);
            let why = format!(
                "in phase {word} it began last at {begin} and {early} ended first at {end}: the \
                 shared window is under nine tenths of the shortest span of {shortest} us"
            );
            return Err(Refusal::new("apart", why).of(&late.unit.serial));
        }
        let within = |owner: &Owner| {
            let inside = owner.kept[at].counted.iter();
            let inside = inside.filter(|row| shared.holds(row.end_us));
            inside.map(|row| u128::from(row.bytes)).sum()
        };
        shared.bytes = owners.iter().map(within).collect();
        if let Some(least) = idle(&shared.bytes) {
            let (own, total) = (shared.bytes[least], shared.total());
            let why = format!(
                "in phase {word} it ended {own} of the {total} bytes that the owners ended in the \
                 shared window, none or under one tenth of an even share"
            );
            return Err(Refusal::new("idle", why).of(&owners[least].unit.serial));
        }
        Ok(shared)
    }

    fn holds(&self, end_us: u64) -> bool {
        (self.begin_us..=self.end_us).contains(&end_us)
    }

    fn us(&self) -> u128 {
        u128::from(self.end_us.saturating_sub(self.begin_us))
    }

    pub(super) fn total(&self) -> u128 {
        self.bytes.iter().sum()
    }

    pub(super) fn rate(&self, bytes: u128) -> u128 {
        bytes * MICROS / self.us()
    }
}

pub(super) struct Ranked {
    pub(super) name: &'static str,
    pub(super) value: u64,
    pub(super) interval: [Option<u64>; 2],
}

fn ranked(count: u64, q: Quantile) -> (u64, [Option<u64>; 2]) {
    let interval = (count <= COUNT_MAX).then(|| ranks(count, q));
    let interval = interval.map_or([None; 2], |ranks| [ranks.low(), ranks.high()]);
    (q.nearest_rank(count), interval)
}

pub(super) struct Latency {
    pub(super) count: usize,
    pub(super) submit: Vec<Ranked>,
    pub(super) intended: Vec<Ranked>,
}

impl Latency {
    fn of(rows: &[&Counted], quantiles: &[(&'static str, Quantile)]) -> Latency {
        let side = |latency: fn(&Counted) -> u64| {
            let mut values: Vec<u64> = rows.iter().map(|row| latency(row)).collect();
            values.sort_unstable();
            let quantiles = if values.is_empty() { &[] } else { quantiles };
            let at = |rank: u64| values[rank as usize - 1];
            let named = quantiles.iter().map(|(name, q)| {
                let (rank, interval) = ranked(values.len() as u64, *q);
                Ranked {
                    name,
                    value: at(rank),
                    interval: interval.map(|rank| rank.map(at)),
                }
            });
            named.collect()
        };
        Latency {
            count: rows.len(),
            submit: side(|row| row.submit_us),
            intended: side(|row| row.intended_us),
        }
    }
}

pub(super) struct Figures {
    pub(super) owners: Vec<Owner>,
    pub(super) phases: Vec<Shared>,
    pub(super) pooled: Latency,
    pub(super) hits: Latency,
    pub(super) large_hits: Latency,
    pub(super) fills: Latency,
    pub(super) delivered: usize,
    pub(super) delivered_ppm: u128,
}

impl Figures {
    pub(super) fn of(
        asked: &Asked,
        workload: &Workload,
        host: &Host,
        units: Vec<Unit>,
    ) -> Result<Figures, Refusal> {
        let mut owners = Vec::with_capacity(units.len());
        for unit in units {
            let serial = unit.serial.clone();
            let owner = Owner::judged(unit, &asked.run, workload, host);
            owners.push(owner.map_err(|refusal| refusal.of(&serial))?);
        }
        let phases = (0..3).map(|at| Shared::of(at, &owners));
        let phases = phases.collect::<Result<Vec<_>, _>>()?;
        let steady = &phases[STEADY];
        let rows = owners.iter().flat_map(|owner| &owner.kept[STEADY].counted);
        let rows: Vec<&Counted> = rows.filter(|row| steady.holds(row.end_us)).collect();
        let pooled = Latency::of(&rows, &QUANTILES);
        let (fills, hits): (Vec<_>, Vec<_>) = rows.into_iter().partition(|row| row.fill);
        let large = hits.iter().copied();
        let large = large.filter(|row| row.bytes == workload.large_object_bytes());
        let misses = owners.iter().flat_map(|owner| &owner.misses);
        let misses = misses.filter(|end_us| steady.holds(**end_us)).count();
        let delivered = hits.len() + misses;
        let due = u128::from(workload.requests_per_second()) * owners.len() as u128 * steady.us();
        Ok(Figures {
            pooled,
            hits: Latency::of(&hits, &QUANTILES),
            large_hits: Latency::of(&large.collect::<Vec<_>>(), &QUANTILES[2..]),
            fills: Latency::of(&fills, &QUANTILES[2..]),
            delivered,
            delivered_ppm: delivered as u128 * MICROS * MICROS / due,
            phases,
            owners,
        })
    }
}

#[cfg(test)]
#[path = "figure_tests.rs"]
mod tests;
