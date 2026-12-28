//! `Job` derives the options of one fio job group. `groups` validates fio's `json+` output against
//! the jobs asked: the release, the options, and that each asked side ran its whole span.

use std::collections::BTreeMap;
use std::time::Duration;

use super::super::run::RELEASE;
use crate::measure::reader::{self, Value};

const ROUNDING_MS: u64 = 1;
const PERCENT_MAX: f64 = 105.0;
const SIDES: [&str; 3] = ["read", "write", "trim"];
const LEVELS: [&str; 7] = ["1", "2", "4", "8", "16", "32", ">=64"];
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

    pub(super) fn arguments(&self) -> impl Iterator<Item = String> {
        let options = self.options().into_iter();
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
/// reported request percentages by queue depth.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Group {
    pub(super) sides: [Side; 3],
    pub(super) processor_percent: f64,
    pub(super) depth_levels: Vec<(String, String)>,
    shortest_ms: u64,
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
    let root = reader::parse(output).map_err(|fault| format!("the output: {fault}"))?;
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
    let read = jobs.iter().zip(entries).enumerate();
    let read = read.map(|(at, (job, entry))| {
        group(at as u64, job, entry).map_err(|why| format!("{}: {why}", job.name))
    });
    let read = read.collect::<Result<Vec<Group>, String>>()?;
    shared(jobs, &read, elapsed).map(|()| read)
}

/// fio resets its counts at the end of the warm-up while requests are in flight, so its count at
/// completion can exceed its count at issue by up to that many. `group` refuses a larger
/// difference.
fn group(at: u64, job: &Job, entry: &Value) -> Result<Group, String> {
    match (whole(entry, "error")?, whole(entry, "groupid")?) {
        (0, group) if group == at => {}
        (error, group) => return Err(format!("it ended with error {error} in group {group}")),
    }
    let (asked, stated) = (job.options(), members(entry, "job options")?);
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
    if whole(child(entry, "sync")?, "total_ios")? != 0 {
        return Err("it synced, and no sync was asked".to_owned());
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
    let slack = job.timed.map_or(0, |_| job.depth * job.queues);
    if beyond > slack {
        return Err(format!(
            "its counts at issue and at completion differ by {beyond}, above its {slack} in flight"
        ));
    }
    let shares = members(entry, "iodepth_level")?;
    if !shares.iter().map(|(level, _)| level.as_str()).eq(LEVELS) {
        return Err(format!("its depth levels are not {LEVELS:?}"));
    }
    let levels = LEVELS.map(|level| {
        let share = percent(child(entry, "iodepth_level")?, level)?;
        Ok::<_, String>((level.to_owned(), share.1))
    });
    let processor_percent = percent(entry, "usr_cpu")?.0 + percent(entry, "sys_cpu")?.0;
    if processor_percent > PERCENT_MAX {
        return Err(format!(
            "a thread took {processor_percent} percent of its processor"
        ));
    }
    let longest = sides.iter().map(|side| side.ran_ms).max().unwrap_or(0);
    let most = longest
        .saturating_add(ROUNDING_MS)
        .saturating_mul(job.queues);
    if job.timed.is_some() && ran_ms > most {
        return Err(format!("its queues ran {ran_ms} ms together, above {most}"));
    }
    let others = longest.saturating_mul(job.queues - 1);
    Ok(Group {
        sides,
        processor_percent,
        depth_levels: levels.into_iter().collect::<Result<_, _>>()?,
        shortest_ms: ran_ms.saturating_sub(others).min(longest),
    })
}

fn shared(jobs: &[Job], groups: &[Group], elapsed: Duration) -> Result<(), String> {
    let sides = groups.iter().flat_map(|group| &group.sides);
    let longest = sides.map(|side| side.ran_ms).max().unwrap_or(0);
    if u128::from(longest) > elapsed.as_millis() {
        return Err(format!(
            "fio states a run of {longest} ms, and the command saw {}",
            elapsed.as_millis()
        ));
    }
    let threads: u64 = jobs.iter().map(|job| job.queues).sum();
    let Some((warm, seconds)) = jobs
        .iter()
        .find_map(|job| job.timed)
        .filter(|_| threads > 1)
    else {
        return Ok(());
    };
    let shortest = groups.iter().map(|group| group.shortest_ms).min();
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
    if issued == 0 || completed == 0 || bytes == 0 {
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
        let longest = (ran_ms - (job.queues - 1) * least).saturating_add(ROUNDING_MS);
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
    let block = job.block.one();
    let moved = block.map_or(0, |block| (bytes / block).abs_diff(completed));
    if let Some(block) = block
        && (bytes % block != 0 || (job.timed.is_none() && moved != 0))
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
        true => Ok((side, completed.abs_diff(issued).max(moved))),
        false => Err(format!(
            "holds {} of {completed} requests in its bins",
            side.held()
        )),
    }
}

#[cfg(test)]
#[path = "rung_tests.rs"]
mod tests;
