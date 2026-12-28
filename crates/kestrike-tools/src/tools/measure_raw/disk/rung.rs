//! `Job` derives the options of one fio job group. `groups` validates fio's `json+` output against
//! the jobs asked: the release, the options, and that each asked side ran its whole span.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use super::super::run::RELEASE;
use crate::measure::reader::{self, Value};

const ROUNDING_MS: u64 = 1;
const PERCENT_MAX: f64 = 105.0;
const SIDES: [&str; 3] = ["read", "write", "trim"];
/// `randrepeat=0` makes fio choose a fresh random seed for each run.
const COMMON: [(&str, &str); 15] = [
    ("direct", "1"),
    ("invalidate", "0"),
    ("allow_file_create", "0"),
    ("create_on_open", "1"),
    ("ioengine", "libaio"),
    ("thread", "1"),
    ("group_reporting", "1"),
    ("new_group", "1"),
    ("norandommap", "1"),
    ("random_generator", "tausworthe64"),
    ("randrepeat", "0"),
    ("lat_percentiles", "1"),
    ("clat_percentiles", "0"),
    ("percentile_list", "50:90:99"),
    ("cpus_allowed_policy", "split"),
];

pub(super) type Options = Vec<(&'static str, String)>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Block {
    One(u64),
    Drawn(Options),
}

impl Block {
    pub(super) fn one(&self) -> Option<u64> {
        match self {
            Block::One(size) => Some(*size),
            Block::Drawn(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Engine {
    Libaio,
    Spdk { memory_mib: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Load {
    Read,
    Write,
    Mixed,
    Overwrite,
    Discard,
}

impl Load {
    pub(super) const CLIMBED: [Load; 3] = [Load::Read, Load::Write, Load::Mixed];

    fn words(self) -> (&'static str, &'static str) {
        match self {
            Load::Read => ("random-read", "randread"),
            Load::Write => ("sequential-write", "write"),
            Load::Mixed => ("mixed-95-5", "randrw"),
            Load::Overwrite => ("random-write", "randwrite"),
            Load::Discard => ("discard", "trim"),
        }
    }

    pub(super) fn name(self) -> &'static str {
        self.words().0
    }

    /// `percents` returns the read, write and trim shares of the load's requests as percentages, in
    /// that order.
    pub(super) fn percents(self) -> [u64; 3] {
        match self {
            Load::Read => [100, 0, 0],
            Load::Write | Load::Overwrite => [0, 100, 0],
            Load::Mixed => [95, 5, 0],
            Load::Discard => [0, 0, 100],
        }
    }
}

/// Each of `queues` threads runs at `depth` in its own `region`-byte range. `timed` holds the
/// seconds of warm-up and of the measured span; a job without it passes over its range once.
/// `rates` holds one queue's requests a second for each side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Job {
    pub(super) name: String,
    pub(super) word: String,
    pub(super) load: Load,
    pub(super) block: Block,
    pub(super) depth: u64,
    pub(super) queues: u64,
    pub(super) region: u64,
    pub(super) timed: Option<(u64, u64)>,
    pub(super) rates: Option<[u64; 3]>,
    pub(super) cpus: Vec<u32>,
}

impl Job {
    fn options(&self) -> Options {
        let mut options = vec![("name", self.name.clone()), ("filename", self.word.clone())];
        options.extend(COMMON.map(|(key, value)| (key, value.to_owned())));
        options.push(("rw", self.load.words().1.to_owned()));
        if self.load == Load::Mixed {
            options.push(("rwmixread", self.load.percents()[0].to_string()));
            options.push(("percentage_random", "100,0".to_owned()));
        }
        match &self.block {
            Block::One(size) => options.push(("bs", size.to_string())),
            Block::Drawn(drawn) => options.extend(drawn.iter().cloned()),
        }
        let cpus: Vec<String> = self.cpus.iter().map(u32::to_string).collect();
        options.extend([
            ("iodepth", self.depth.to_string()),
            ("numjobs", self.queues.to_string()),
            ("cpus_allowed", cpus.join(",")),
            ("offset_increment", self.region.to_string()),
            ("size", self.region.to_string()),
        ]);
        if let Some((warm, seconds)) = self.timed {
            options.push(("time_based", "1".to_owned()));
            options.push(("ramp_time", warm.to_string()));
            options.push(("runtime", seconds.to_string()));
        }
        if let Some(rates) = self.rates {
            let asked = rates.iter().filter(|rate| **rate > 0);
            let asked: Vec<String> = asked.map(u64::to_string).collect();
            options.push(("rate_iops", asked.join(",")));
        }
        options
    }

    fn options_on(&self, engine: Engine) -> Options {
        let mut options = self.options();
        if let Engine::Spdk { memory_mib } = engine
            && let Some(at) = options.iter().position(|(key, _)| *key == "ioengine")
        {
            let own = [
                ("ioengine", "spdk".to_owned()),
                ("mem_size_mb", memory_mib.to_string()),
                ("print_qid_mappings", "1".to_owned()),
            ];
            options.splice(at..=at, own);
        }
        options
    }

    pub(super) fn arguments(&self) -> impl Iterator<Item = String> {
        self.arguments_on(Engine::Libaio)
    }

    pub(super) fn arguments_on(&self, engine: Engine) -> impl Iterator<Item = String> {
        let options = self.options_on(engine).into_iter();
        options.map(|(key, value)| format!("--{key}={value}"))
    }

    fn least_ms(&self) -> Option<u64> {
        self.timed.map(|(_, seconds)| seconds * 1000 - ROUNDING_MS)
    }
}

/// `bins` maps fio's latency bins, in nanoseconds, to their counts of requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Side {
    pub(super) requests: u64,
    pub(super) ran_ms: u64,
    pub(super) requests_per_s: u64,
    pub(super) bytes_per_s: u64,
    bins: BTreeMap<u64, u64>,
}

impl Side {
    fn held(&self) -> u128 {
        self.bins.values().map(|count| u128::from(*count)).sum()
    }

    /// `percentile_ns` returns the smallest latency bin whose cumulative count reaches `percent` of
    /// the side's requests.
    pub(super) fn percentile_ns(&self, percent: u64) -> Option<u64> {
        let (all, mut below) = (self.held(), 0);
        let reached = self.bins.iter().find(|(_, count)| {
            below += u128::from(**count);
            below * 100 >= u128::from(percent) * all
        });
        reached.map(|(bin, _)| *bin)
    }

    pub(super) fn joined<'s>(sides: impl Iterator<Item = &'s Side>) -> Side {
        sides.fold(Side::default(), |mut whole, side| {
            whole.requests = whole.requests.saturating_add(side.requests);
            whole.ran_ms = whole.ran_ms.max(side.ran_ms);
            whole.requests_per_s = whole.requests_per_s.saturating_add(side.requests_per_s);
            whole.bytes_per_s = whole.bytes_per_s.saturating_add(side.bytes_per_s);
            for (bin, count) in &side.bins {
                let held = whole.bins.entry(*bin).or_default();
                *held = held.saturating_add(*count);
            }
            whole
        })
    }
}

/// `processor_percent` is one thread's mean share of a processor. `depth_levels` preserves fio's
/// reported request percentages by queue depth. `queue_ids` holds the NVMe queue of each thread as
/// SPDK's engine printed it, and is empty for libaio.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group {
    pub(super) queue_ids: Vec<u64>,
    pub(super) sides: [Side; 3],
    pub(super) processor_percent: f64,
    pub(super) depth_levels: Vec<(String, String)>,
}

fn child<'v>(value: &'v Value, key: &str) -> Result<&'v Value, String> {
    let found = match value {
        Value::Object(members) => members.iter().find(|(name, _)| name == key),
        _ => None,
    };
    found
        .map(|(_, value)| value)
        .ok_or_else(|| format!("the output lacks {key:?}"))
}

fn members<'v>(value: &'v Value, key: &str) -> Result<&'v [(String, Value)], String> {
    match child(value, key)? {
        Value::Object(members) => Ok(members),
        other => Err(format!("{key:?} reads {other:?} and is no object")),
    }
}

fn whole(value: &Value, key: &str) -> Result<u64, String> {
    match child(value, key)? {
        Value::Integer(count) => Ok(*count),
        other => Err(format!("{key:?} reads {other:?} and is no count")),
    }
}

fn percent(value: &Value, key: &str) -> Result<(f64, String), String> {
    let text = match child(value, key)? {
        Value::Decimal(text) => text,
        other => return Err(format!("{key:?} reads {other:?} and is no share")),
    };
    let read = text.parse().ok();
    match read.filter(|share| (0.0..=PERCENT_MAX).contains(share)) {
        Some(share) => Ok((share, text.clone())),
        None => Err(format!("{key:?} reads {text}, which is no share")),
    }
}

pub(super) fn groups(output: &[u8], jobs: &[Job], elapsed: Duration) -> Result<Vec<Group>, String> {
    groups_on(Engine::Libaio, output, jobs, elapsed)
}

pub(super) fn groups_on(
    engine: Engine,
    output: &[u8],
    jobs: &[Job],
    elapsed: Duration,
) -> Result<Vec<Group>, String> {
    let text = std::str::from_utf8(output).map_err(|_| "the output is no UTF-8".to_owned())?;
    let mut json = text;
    let mut queue_ids = vec![Vec::new(); jobs.len()];
    let given = |line: &str| {
        jobs.iter().enumerate().find_map(|(at, job)| {
            let queue = line.strip_prefix(&format!("job {}: {} qid ", job.name, job.word))?;
            Some((at, queue.parse::<u16>().ok()?.into()))
        })
    };
    while let Some((notice, rest)) = json.split_once('\n') {
        let Some((at, queue)) = given(notice).filter(|_| engine != Engine::Libaio) else {
            break;
        };
        queue_ids[at].push(queue);
        json = rest;
    }
    let root = reader::parse(json.as_bytes()).map_err(|fault| format!("the output: {fault}"))?;
    match child(&root, "fio version")? {
        Value::Text(release) if release == RELEASE => {}
        other => return Err(format!("the release is {other:?} and not {RELEASE:?}")),
    }
    if child(&root, "global options").is_ok() {
        return Err("fio states global options, and none was asked".to_owned());
    }
    let entries = match child(&root, "jobs")? {
        Value::Array(entries) if entries.len() == jobs.len() => entries.iter(),
        _ => return Err(format!("the output holds no list of {} groups", jobs.len())),
    };
    let mut held = BTreeSet::new();
    let read = jobs.iter().zip(entries).zip(queue_ids).enumerate();
    let read = read.map(|(at, ((job, entry), queue_ids))| {
        let own = queue_ids.iter().filter(|id| **id > 0);
        let own = own.filter(|id| held.insert((&job.word, **id))).count();
        let counts = [queue_ids.len(), own].map(|count| count as u64);
        if engine != Engine::Libaio && counts != [job.queues; 2] {
            return Err(format!(
                "{}: the engine names the queues {queue_ids:?} for its {}",
                job.name, job.queues
            ));
        }
        group(at as u64, engine, job, entry)
            .map(|group| Group { queue_ids, ..group })
            .map_err(|why| format!("{}: {why}", job.name))
    });
    let read = read.collect::<Result<Vec<Group>, String>>()?;
    shared(jobs, &read, elapsed).map(|()| read)
}

/// fio resets its counts at the end of the warm-up while requests are in flight, so its count at
/// completion can exceed its count at issue by up to that many. `group` refuses a larger
/// difference.
fn group(at: u64, engine: Engine, job: &Job, entry: &Value) -> Result<Group, String> {
    match (whole(entry, "error")?, whole(entry, "groupid")?) {
        (0, group) if group == at => {}
        (error, group) => return Err(format!("it ended with error {error} in group {group}")),
    }
    let (asked, stated) = (job.options_on(engine), members(entry, "job options")?);
    let same = |((key, value), (name, stated)): (&(&str, String), &(String, Value))| {
        key == name && matches!(stated, Value::Text(text) if text == value)
    };
    let kept = asked
        .iter()
        .zip(stated)
        .take_while(|pair| same(*pair))
        .count();
    if kept < asked.len().max(stated.len()) {
        let (asked, stated) = (asked.get(kept), stated.get(kept));
        return Err(format!(
            "fio states the option {stated:?} where {asked:?} was asked"
        ));
    }
    let ran_ms = whole(entry, "job_runtime")?;
    let (mut sides, mut beyond) = (<[Side; 3]>::default(), 0);
    for ((name, share), kept) in SIDES.into_iter().zip(job.load.percents()).zip(&mut sides) {
        let read = child(entry, name)?;
        let (issued, bytes) = (whole(read, "total_ios")?, whole(read, "io_bytes")?);
        if share == 0 {
            let served = whole(child(read, "lat_ns")?, "N")?;
            match (
                issued,
                bytes,
                served,
                whole(read, "short_ios")?,
                whole(read, "drop_ios")?,
            ) {
                (0, 0, 0, 0, 0) => continue,
                _ => return Err(format!("its {name} side served requests and was not asked")),
            }
        }
        (*kept, beyond) = side(job, read, (issued, bytes), ran_ms)
            .map(|(side, over)| (side, over.saturating_add(beyond)))
            .map_err(|why| format!("its {name} side {why}"))?;
    }
    if beyond > job.depth * job.queues {
        return Err(format!(
            "its counts at issue and at completion differ by {beyond}, above its {} in flight",
            job.depth * job.queues
        ));
    }
    let shares = members(entry, "iodepth_level")?;
    let levels = shares.iter().map(|(level, _)| {
        let share = percent(child(entry, "iodepth_level")?, level)?;
        Ok::<_, String>((level.clone(), share.1))
    });
    let processor_percent = percent(entry, "usr_cpu")?.0 + percent(entry, "sys_cpu")?.0;
    if processor_percent > PERCENT_MAX {
        return Err(format!(
            "a thread took {processor_percent} percent of its processor"
        ));
    }
    Ok(Group {
        queue_ids: Vec::new(),
        sides,
        processor_percent,
        depth_levels: levels.collect::<Result<_, _>>()?,
    })
}

fn shared(jobs: &[Job], groups: &[Group], elapsed: Duration) -> Result<(), String> {
    let threads: u64 = jobs.iter().map(|job| job.queues).sum();
    let Some((warm, seconds)) = jobs
        .iter()
        .find_map(|job| job.timed)
        .filter(|_| threads > 1)
    else {
        return Ok(());
    };
    let sides = groups.iter().flat_map(|group| &group.sides);
    let shortest = sides.map(|side| side.ran_ms).filter(|ran| *ran > 0).min();
    let around = elapsed
        .saturating_sub(Duration::from_secs(warm))
        .as_millis();
    let both = u128::from(shortest.unwrap_or(0)) * 2;
    match both.saturating_sub(around) >= u128::from(seconds) * 500 {
        true => Ok(()),
        false => Err(format!(
            "fio took {} ms, so its threads need not have run half of the {seconds} s together",
            elapsed.as_millis()
        )),
    }
}

fn side(
    job: &Job,
    read: &Value,
    (issued, bytes): (u64, u64),
    ran_ms: u64,
) -> Result<(Side, u64), String> {
    let latency = child(read, "lat_ns")?;
    let completed = whole(latency, "N")?;
    if issued == 0 || completed == 0 {
        return Err("completed no request".to_owned());
    }
    if whole(read, "short_ios")? != 0 || whole(read, "drop_ios")? != 0 {
        return Err("holds a short or a dropped request".to_owned());
    }
    let side_ms = whole(read, "runtime")?;
    if let Some((least, (_, seconds))) = job.least_ms().zip(job.timed) {
        let spent = side_ms.min(ran_ms / job.queues);
        if side_ms < least || ran_ms < least * job.queues {
            return Err(format!("ran {spent} ms of the {seconds} s asked"));
        }
        let longest = ran_ms - (job.queues - 1) * least + ROUNDING_MS;
        if side_ms > longest {
            return Err(format!(
                "states {side_ms} ms, above the {longest} one queue can have run"
            ));
        }
    } else if job
        .block
        .one()
        .map(|block| job.region / block * block * job.queues)
        != Some(bytes)
    {
        return Err(format!("moved {bytes} bytes and not its whole region"));
    }
    let slack = job.timed.map_or(0, |_| job.depth * job.queues);
    if let Some(block) = job.block.one()
        && (bytes % block != 0 || (bytes / block).abs_diff(completed) > slack)
    {
        return Err(format!(
            "moved {bytes} bytes in {completed} requests of {block}"
        ));
    }
    let per_s = |amount: u64| {
        let rate = u128::from(amount) * 1000 / u128::from(side_ms.max(1));
        u64::try_from(rate).unwrap_or(u64::MAX)
    };
    let bins = members(latency, "bins")?
        .iter()
        .map(|(bin, count)| match count {
            Value::Integer(count) => {
                let latency = bin.parse::<u64>().ok();
                Some((latency.filter(|read| read.to_string() == *bin)?, *count))
            }
            _ => None,
        });
    let side = Side {
        requests: completed,
        ran_ms: side_ms,
        requests_per_s: per_s(completed),
        bytes_per_s: per_s(bytes),
        bins: bins
            .collect::<Option<_>>()
            .ok_or("holds a bin that is no count")?,
    };
    match side.held() == u128::from(completed) {
        true => Ok((side, completed.abs_diff(issued))),
        false => Err(format!(
            "holds {} of {completed} requests in its bins",
            side.held()
        )),
    }
}

#[cfg(test)]
#[path = "rung_tests.rs"]
mod tests;
