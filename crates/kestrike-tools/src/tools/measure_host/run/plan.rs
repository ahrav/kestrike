use super::super::share::{Load, Metric, object_mean, pattern};
use crate::measure::tape::Tape;
use crate::measure::workload::Workload;
use crate::tools::measure_raw::{LIMIT_MAX_S, divided, offered};

const COUNTED_S: u64 = 30;
const COUNTED_LEAST_S: u64 = 5;
const UNREAD_S: u64 = 5;
const ROWS_MAX: u64 = 1 << 25;
const RATE_MAX: f64 = 1_000_000.0;
const KEYS_MAX: f64 = 1_834_944.0;
const FILLED: f64 = 0.9;
const UNIT: u64 = 4096;
const SMALL: f64 = 1_000.0;
const APART_S: f64 = 10.0;
const WITHIN: f64 = 0.01;
pub(super) const RAW_SLACK_S: u64 = 120;

pub(super) struct Ceiling {
    pub(super) per_s: f64,
    pub(super) drives: u64,
    pub(super) in_flight: u64,
    pub(super) queues: u64,
    pub(super) span: u64,
}

pub(super) struct Asked<'a> {
    pub(super) kind: &'a Workload,
    pub(super) sizes: &'a [u8],
    pub(super) metric: Metric,
    pub(super) load: Load,
    pub(super) burst_s: u64,
    pub(super) pairs: u64,
    pub(super) read_ops: u64,
}

#[derive(Debug, PartialEq)]
pub(super) struct Plan {
    pub(super) population: u64,
    pub(super) concurrency: u64,
    pub(super) requests_per_second: u64,
    pub(super) miss_share: &'static str,
    pub(super) steady_s: u64,
    pub(super) saturation_s: u64,
    pub(super) limit_s: u64,
}

fn held_objects(kind: &Workload, span: u64) -> f64 {
    let classes = kind.object_bytes().iter().zip(kind.metadata_bytes());
    let classes = classes.zip(kind.weights());
    let (units, weight) = classes.fold((0.0, 0.0), |(units, sum), ((object, metadata), share)| {
        let own = object.saturating_add(*metadata).div_ceil(UNIT) as f64;
        (units + own * *share as f64, sum + *share as f64)
    });
    let object = units / weight * UNIT as f64;
    (span as f64 * FILLED / object).min(KEYS_MAX)
}

impl Plan {
    pub(super) fn of(asked: &Asked<'_>, ceiling: &Ceiling) -> Result<Plan, String> {
        let saturated = asked.load == Load::Saturation;
        let share = match (asked.metric, asked.load) {
            (Metric::Mixed, Load::Saturation) => 1.10,
            (_, Load::Saturation | Load::Half) => 0.50,
            (_, Load::Ninety) => 0.90,
        };
        let drive_per_s = ceiling.per_s / ceiling.drives as f64;
        let objects_per_s = drive_per_s / object_mean(asked.kind);
        let rate = (share * objects_per_s).round();
        let near = (rate / (share * objects_per_s) - 1.0).abs() <= WITHIN;
        if !(1.0..=RATE_MAX).contains(&rate) || !near {
            return Err(format!("the load asks {rate} requests a second of a drive"));
        }
        if !saturated {
            let shape = (rate as u64, ceiling.queues);
            let raw = offered(asked.sizes, pattern(asked.metric), shape)?;
            if (raw as f64) < rate * (1.0 - WITHIN) {
                return Err(format!(
                    "the raw side's queues offer {raw} of {rate} requests a second"
                ));
            }
        }
        let room = held_objects(asked.kind, ceiling.span).floor();
        let own = (asked.kind.population_objects() as f64).min(room);
        let burst_s = if saturated { asked.burst_s } else { 0 };
        let count_s = burst_s + COUNTED_S;
        let rows_s = |per_s: f64| (ROWS_MAX as f64 / per_s).floor();
        let within = |most: f64| (count_s as f64).min(most) as u64;
        let (population, miss_share, steady_s, saturation_s) = match (asked.metric, saturated) {
            (Metric::Hit, true) => {
                let most = rows_s(objects_per_s * 1.25);
                (own, "0", UNREAD_S, within(most))
            }
            (Metric::Hit, false) => (own, "0", within(rows_s(rate)), 1),
            (Metric::Fill, true) => {
                let most = (count_s as f64 * objects_per_s).ceil().min(room);
                (most, "0", UNREAD_S, 1)
            }
            (Metric::Fill, false) => {
                let apart = if ceiling.drives > 1 { APART_S } else { 0.0 };
                let small = SMALL.max(apart * objects_per_s).min(room / 4.0).floor();
                let most = ((room - small) / rate).floor().min(rows_s(rate));
                (small, "0.999999", within(most), 1)
            }
            (Metric::Mixed, _) => {
                let own = own.min((room / 2.0).floor());
                let most = ((room - own) / (0.05 * rate)).floor().min(rows_s(rate));
                (own, "0.05", within(most), 1)
            }
        };
        let load_s = population / objects_per_s;
        let read_s = match (asked.metric, saturated) {
            (Metric::Hit, true) => saturation_s,
            (Metric::Fill, true) => load_s as u64,
            _ => steady_s,
        };
        if read_s < burst_s + COUNTED_LEAST_S {
            return Err(format!(
                "the phase that the row reads holds {read_s} s: the drive's room and the owner's \
                 keys take {room} objects, and the count asks {COUNTED_LEAST_S} s behind {burst_s}"
            ));
        }
        let length = load_s.ceil() as u64 + steady_s + saturation_s;
        let plan = Plan {
            population: population as u64,
            concurrency: ceiling.in_flight.min(asked.read_ops),
            requests_per_second: rate as u64,
            miss_share,
            steady_s,
            saturation_s,
            limit_s: 60 + 10 * length,
        };
        if plan.limit_s + RAW_SLACK_S > LIMIT_MAX_S {
            return Err(format!(
                "a side's limit of {} s passes the tools'",
                plan.limit_s
            ));
        }
        let read = Workload::read(plan.workload(asked, ceiling.span).as_bytes());
        let read = read.map_err(|refusal| format!("the workload of this plan: {refusal}"))?;
        if (asked.metric, asked.load) == (Metric::Fill, Load::Saturation) {
            let burst = Plan::burst_bytes(asked, ceiling);
            let over = (ceiling.drives, ceiling.span);
            for seed in 1..=asked.pairs {
                let all = Plan::loaded_bytes(&read, seed)?;
                divided(asked.sizes, ceiling.queues, (all, burst), over)?;
            }
        }
        Ok(plan)
    }

    pub(super) fn workload(&self, asked: &Asked<'_>, span: u64) -> String {
        let kind = asked.kind;
        let seeds: Vec<u64> = (1..=asked.pairs).collect();
        format!(
            "{{\"kind\": \"{}\", \"inputs\": [], \"sizes\": {{\"object_bytes\": {:?}, \
             \"metadata_bytes\": {:?}, \"weights\": {:?}, \"large_object_bytes\": {}, \
             \"volume_gib\": {}, \"population_objects\": {}, \"keys\": \"uniform\"}}, \
             \"rates\": {{\"concurrency\": {}, \"requests_per_second\": {}, \"miss_share\": {}, \
             \"raw_flush\": {}}}, \"durations\": {{\"steady_s\": {}, \"saturation_s\": {}, \
             \"restart_span_s\": 1, \"refill_cap_s\": 1}}, \"seeds\": {seeds:?}}}\n",
            kind.kind(),
            kind.object_bytes(),
            kind.metadata_bytes(),
            kind.weights(),
            kind.large_object_bytes(),
            span >> 30,
            self.population,
            self.concurrency,
            self.requests_per_second,
            self.miss_share,
            kind.raw_flush(),
            self.steady_s,
            self.saturation_s
        )
    }

    pub(super) fn raw_length(
        &self,
        asked: &Asked<'_>,
        ceiling: &Ceiling,
        (workload, seed): (&Workload, u64),
    ) -> Result<Vec<String>, String> {
        let seconds = match (asked.metric, asked.load) {
            (Metric::Fill, Load::Saturation) => {
                let words = [
                    "--bytes",
                    &Plan::loaded_bytes(workload, seed)?.to_string(),
                    "--burst-bytes",
                    &Plan::burst_bytes(asked, ceiling).to_string(),
                ];
                return Ok(words.map(str::to_owned).into());
            }
            (Metric::Hit, Load::Saturation) => self.saturation_s,
            _ => self.steady_s,
        };
        let mut words = vec!["--seconds".to_owned(), seconds.to_string()];
        match asked.load {
            Load::Saturation => words.extend(["--burst-s".to_owned(), asked.burst_s.to_string()]),
            Load::Half | Load::Ninety => {
                words.extend(["--rate".to_owned(), self.requests_per_second.to_string()]);
            }
        }
        Ok(words)
    }

    fn loaded_bytes(workload: &Workload, seed: u64) -> Result<u64, String> {
        let tape = Tape::of(workload, seed).ok_or("the workload lists no such seed")?;
        Ok(tape.load().map(tape.bytes()).sum())
    }

    fn burst_bytes(asked: &Asked<'_>, ceiling: &Ceiling) -> u64 {
        (asked.burst_s as f64 * ceiling.per_s) as u64
    }

    pub(super) fn burst_words(asked: &Asked<'_>, ceiling: &Ceiling) -> Vec<String> {
        let mut words = vec!["--burst-s".to_owned(), asked.burst_s.to_string()];
        if (asked.metric, asked.load) == (Metric::Fill, Load::Saturation) {
            let bytes = Plan::burst_bytes(asked, ceiling);
            words.extend(["--burst-bytes".to_owned(), bytes.to_string()]);
        }
        words
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
