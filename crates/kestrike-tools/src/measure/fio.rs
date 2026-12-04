//! [`job_file`] derives an `fio` job file from a workload, and [`judge`] reads the JSON output of
//! one run of that file into seven `raw-` measurement lines.

use std::fmt;

use super::judge::{Line, Unit, Verdict};
use super::reader::{self, Fault, Value};
use super::targets::RAW;
use super::workload::{RATE_MAX, Workload};

pub const MEASURES: [&str; 7] = RAW;

const BLOCK: u128 = 4096;
const PERCENT: u128 = 100;
const SPLIT_MAX: usize = 63;
const SPAN_PARTS: u128 = 1024;
const SPAN_MAX: u128 = i64::MAX as u128;
const BLOCK_MAX: u128 = 0x7fff_0000;
const _: () = assert!(RATE_MAX as u128 * BLOCK_MAX <= SPAN_MAX);
const QUANTILES: [&str; 3] = ["50.000000", "90.000000", "99.000000"];
const UNALIGNED_NOTICE: &str = "fio: bs_unaligned may not work with raw io\n";
const RELEASE: &str = "fio-3.32";
const TABLE_MAX: u128 = 4_194_304;
const MEAN_SCALE: u128 = 1_000_000;
const MEAN_DECIMALS: usize = 6;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    name: &'static str,
    options: Vec<(&'static str, String)>,
}

impl Job {
    accessors!(copied { name: &'static str } borrowed { options: [(&'static str, String)] });
}

fn rounded(bytes: u64) -> u128 {
    u128::from(bytes).div_ceil(BLOCK) * BLOCK
}

struct Group {
    size: u128,
    weight: u128,
    classes: Vec<usize>,
}

fn groups(workload: &Workload) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    let classes = workload.object_bytes().iter().zip(workload.weights());
    for (class, (&bytes, &weight)) in classes.enumerate() {
        let size = rounded(bytes);
        match groups.iter_mut().find(|group| group.size == size) {
            Some(group) => {
                group.weight += u128::from(weight);
                group.classes.push(class);
            }
            None => groups.push(Group {
                size,
                weight: u128::from(weight),
                classes: vec![class],
            }),
        }
    }
    groups
}

fn split(workload: &Workload) -> Vec<(u128, u128)> {
    let groups = groups(workload);
    percents(&groups)
        .into_iter()
        .zip(&groups)
        .filter(|(percent, _)| *percent > 0)
        .map(|(percent, group)| (group.size, percent))
        .collect()
}

fn percents(groups: &[Group]) -> Vec<u128> {
    let total: u128 = groups.iter().map(|group| group.weight).sum();
    let mut shares: Vec<(u128, u128)> = groups
        .iter()
        .map(|group| {
            let scaled = group.weight * PERCENT;
            (scaled / total, scaled % total)
        })
        .collect();
    let given: u128 = shares.iter().map(|share| share.0).sum();
    let mut order: Vec<usize> = (0..shares.len()).collect();
    order.sort_by_key(|&at| (std::cmp::Reverse(shares[at].1), at));
    for &at in order.iter().take((PERCENT - given) as usize) {
        shares[at].0 += 1;
    }
    shares.into_iter().map(|share| share.0).collect()
}

/// `fit` returns `Refusal::Unfit` for a workload whose job file fio cannot run as stated: a span
/// above `SPAN_MAX`, a class of positive weight that takes 0 percent, a rounded block above
/// `BLOCK_MAX` or above 1/`SPAN_PARTS` of the span, a split for which the span's end can force
/// the size of more than 1 in 100 writes of a pass, a split of more than `SPLIT_MAX` entries, a
/// sole write size that leaves a remainder of the span, a miss share of 0, or a large class of
/// weight 0. `fit` also refuses a split whose table of fewest terms holds more than `TABLE_MAX`
/// entries, which bounds the work and the memory of the judge's check of a byte total.
pub fn fit(workload: &Workload) -> Result<(), Refusal> {
    let span = u128::from(workload.volume_gib()) << 30;
    if span > SPAN_MAX {
        return Err(Refusal::Unfit(format!(
            "sizes: the span of {span} bytes is above {SPAN_MAX}, the largest size fio reads"
        )));
    }
    let groups = groups(workload);
    let lost: Vec<String> = groups
        .iter()
        .zip(percents(&groups))
        .filter(|(group, percent)| group.weight > 0 && *percent == 0)
        .map(|(group, _)| {
            let classes: Vec<String> = group.classes.iter().map(usize::to_string).collect();
            format!(
                "class {} of weight {} and {} bytes",
                classes.join("+"),
                group.weight,
                group.size
            )
        })
        .collect();
    if !lost.is_empty() {
        return Err(Refusal::Unfit(format!(
            "sizes: {} take no whole percent of the split",
            lost.join(", ")
        )));
    }
    let kept = split(workload);
    let large = rounded(workload.large_object_bytes());
    let blocks = || kept.iter().map(|share| share.0).chain([large]);
    if let Some(size) = blocks().find(|&size| size > BLOCK_MAX) {
        return Err(Refusal::Unfit(format!(
            "sizes: a block of {size} bytes is above the block limit of {BLOCK_MAX} bytes"
        )));
    }
    if let Some(size) = blocks().find(|&size| size * SPAN_PARTS > span) {
        return Err(Refusal::Unfit(format!(
            "sizes: a block of {size} bytes is larger than 1/{SPAN_PARTS} of the span of {span} bytes"
        )));
    }
    let smallest = kept.iter().map(|share| share.0).min().unwrap_or(BLOCK);
    let largest = kept.iter().map(|share| share.0).max().unwrap_or(BLOCK);
    let forced = (largest - 1) / smallest;
    if forced * PERCENT * largest > span {
        return Err(Refusal::Unfit(format!(
            "sizes: a pass over the span of {span} bytes can write {forced} of its at least {} \
             writes in sizes its end forces, more than 1 in 100",
            span / largest
        )));
    }
    let first = kept[0].0;
    if kept.len() > SPLIT_MAX {
        return Err(Refusal::Unfit(format!(
            "sizes: the split takes {} entries where fio holds {SPLIT_MAX} without a notice",
            kept.len()
        )));
    }
    if kept.iter().all(|share| share.0 == first) && span % first != 0 {
        return Err(Refusal::Unfit(format!(
            "sizes: writes of {first} bytes leave a remainder of the span of {span} bytes"
        )));
    }
    let spread = spread(&kept);
    if let [.., second, widest] = spread.terms[..]
        && spread.entries() > TABLE_MAX
    {
        return Err(Refusal::Unfit(format!(
            "sizes: the largest size of the split stands {widest} steps of {} bytes above the \
             least and the second largest {second} steps, so the check of a byte total takes a \
             table of {} entries, above {TABLE_MAX}",
            spread.step,
            spread.entries()
        )));
    }
    if workload.miss_share().numerator() == 0 {
        return Err(Refusal::Unfit(
            "rates: miss_share is 0, so the raw mode has no write to measure".to_owned(),
        ));
    }
    if large_weight(workload) == 0 {
        return Err(Refusal::Unfit(
            "sizes: the class of large_object_bytes has weight 0, so the raw mode has no large read to measure"
                .to_owned(),
        ));
    }
    Ok(())
}

fn large_weight(workload: &Workload) -> u128 {
    let classes = workload.weights().iter().zip(workload.object_bytes());
    classes
        .filter(|(_, size)| **size == workload.large_object_bytes())
        .map(|(weight, _)| u128::from(*weight))
        .sum()
}

fn at_least_one(numerator: u128, denominator: u128) -> u128 {
    numerator.div_ceil(denominator).max(1)
}

fn byte_rate(split: &[(u128, u128)], requests: u128) -> u128 {
    let bytes: u128 = split.iter().map(|(size, percent)| size * percent).sum();
    (requests * bytes).div_ceil(PERCENT)
}

fn jobs(workload: &Workload) -> Vec<Job> {
    let split = split(workload);
    let smallest = split.iter().map(|share| share.0).min().unwrap_or(BLOCK);
    let aligned = split.iter().all(|share| share.0 % smallest == 0);
    let bssplit = split
        .iter()
        .map(|(size, percent)| format!("{size}/{percent}"))
        .collect::<Vec<String>>()
        .join(":");
    let rate = u128::from(workload.requests_per_second());
    let share = workload.miss_share();
    let writes = at_least_one(
        rate * u128::from(share.numerator()),
        share.denominator().into(),
    );
    let large = workload.large_object_bytes();
    let total: u128 = workload.weights().iter().map(|&w| u128::from(w)).sum();
    let large_rate = at_least_one(rate * large_weight(workload), total);
    let depth = workload.concurrency().to_string();
    let digest = format!("workload_sha256={}", workload.sha256());
    let job = |name: &'static str,
               seconds: Option<u64>,
               flush: bool,
               rest: Vec<(&'static str, String)>| {
        let mut options: Vec<(&'static str, String)> = [
            ("stonewall", "1"),
            ("description", digest.as_str()),
            ("direct", "1"),
            ("allow_file_create", "0"),
            ("create_on_open", "1"),
            ("ioengine", "libaio"),
            ("lat_percentiles", "1"),
            ("clat_percentiles", "0"),
            ("percentile_list", "50:90:99"),
        ]
        .map(|(key, value)| (key, value.to_owned()))
        .into();
        if let Some(seconds) = seconds {
            options.push(("bwavgtime", (u128::from(seconds) * 100).to_string()));
        }
        options.extend(rest);
        if let Some(seconds) = seconds {
            options.push(("runtime", seconds.to_string()));
            options.push(("time_based", "1".to_owned()));
        }
        if flush && workload.raw_flush() {
            for (key, value) in options.iter_mut() {
                if *key == "iodepth" {
                    *value = "1".to_owned();
                }
            }
            options.push(("fsync", "1".to_owned()));
            options.push(("end_fsync", "1".to_owned()));
        }
        Job { name, options }
    };
    let span = u128::from(workload.volume_gib()) << 30;
    let random = |least: u128| {
        let mut options = vec![("norandommap", "1".to_owned())];
        if span / least > u128::from(u32::MAX) {
            options.push(("random_generator", "tausworthe64".to_owned()));
        }
        options
    };
    let sized = |rw: &str, rate: Option<u128>| {
        let mut options = vec![("rw", rw.to_owned())];
        if rw == "randread" {
            options.extend(random(smallest));
        }
        options.push(("bssplit", bssplit.clone()));
        if rw == "write" && split.len() > 1 {
            options.push(("randseed", "137".to_owned()));
        }
        if !aligned {
            options.push(("bs_unaligned", "1".to_owned()));
        }
        options.extend(rate.map(|rate| ("rate", byte_rate(&split, rate).to_string())));
        options.push(("iodepth", depth.clone()));
        options
    };
    let mut large_options = vec![("rw", "randread".to_owned())];
    large_options.extend(random(rounded(large)));
    large_options.extend([
        ("bs", rounded(large).to_string()),
        ("rate_iops", large_rate.to_string()),
        ("iodepth", depth.clone()),
    ]);
    let prefill = vec![("rw", "write".to_owned()), ("bs", "1048576".to_owned())];
    let (steady, saturation) = (Some(workload.steady_s()), Some(workload.saturation_s()));
    vec![
        job("prefill", None, false, prefill),
        job("read", steady, false, sized("randread", Some(rate))),
        job("read-large", steady, false, large_options),
        job("write", steady, true, sized("write", Some(writes))),
        job("read-rate", saturation, false, sized("randread", None)),
        job("write-rate", saturation, true, sized("write", None)),
    ]
}

pub fn job_file(workload: &Workload) -> Result<String, Refusal> {
    fit(workload)?;
    let sections: Vec<String> = jobs(workload)
        .iter()
        .map(|job| {
            let options: String = job
                .options
                .iter()
                .map(|(key, value)| format!("{key}={value}\n"))
                .collect();
            format!("[{}]\n{options}", job.name)
        })
        .collect();
    Ok(sections.join("\n"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Unreadable(Fault),
    Unfit(String),
    Shape(String),
    Global(String),
    Device,
    Size,
    Prefill(u128),
    Runtime(&'static str),
    Bandwidth(&'static str),
    Samples(&'static str),
    Order(&'static str),
    Short(&'static str),
    Partial(&'static str, &'static str, &'static str),
    Overrun(&'static str),
    Sync(&'static str),
    Counts(&'static str, u128, u128),
    Windows(&'static str),
    Idle(&'static str),
    Release(String),
    Behind(&'static str),
    Overtime(&'static str),
    NoBytes(&'static str),
    OverRate(&'static str, u128, u128, u128, &'static str),
    UnderRate(&'static str, u128, u128, u128, &'static str),
    Jobs(usize, usize),
    Name(usize),
    Error(&'static str),
    Options(&'static str),
    Percentile(&'static str, &'static str),
    Longest(&'static str, &'static str, u128, u128, String, u128),
    /// `Table` records the entry count of a table of fewest terms whose reservation failed.
    Table(u128),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Unreadable(fault) => write!(f, "{fault}"),
            Refusal::Unfit(reason) => write!(f, "{reason}"),
            Refusal::Shape(path) => write!(f, "{path}: is missing or of another type"),
            Refusal::Global(key) => write!(f, "global options: {key:?} is no option of the run"),
            Refusal::Device => write!(f, "global options: filename names no one device"),
            Refusal::Size => write!(
                f,
                "global options: size is absent or not sizes.volume_gib * 2^30 in decimal digits"
            ),
            Refusal::Prefill(bytes) => {
                write!(f, "job prefill: {bytes} bytes written, not the span")
            }
            Refusal::Runtime(job) => write!(f, "job {job}: runtime is 0 ms"),
            Refusal::Bandwidth(job) => write!(f, "job {job}: bw_min is above bw_max"),
            Refusal::Samples(job) => write!(
                f,
                "job {job}: lat_ns.N is not the count of its side's requests"
            ),
            Refusal::Overtime(job) => write!(
                f,
                "job {job}: job_runtime is above its seconds by more than its longest request and 1 percent of its seconds"
            ),
            Refusal::Behind(job) => write!(
                f,
                "job {job}: runtime is below job_runtime by more than 1 percent of its seconds"
            ),
            Refusal::Order(job) => {
                write!(f, "job {job}: the percentiles do not rise from 50 to 99")
            }
            Refusal::Short(job) => {
                write!(
                    f,
                    "job {job}: job_runtime is below its configured seconds less 1 ms"
                )
            }
            Refusal::Partial(job, side, key) => write!(f, "job {job}: {side}.{key} is above 0"),
            Refusal::Overrun(job) => write!(f, "job {job}: runtime is above job_runtime plus 1 ms"),
            Refusal::Sync(job) => write!(
                f,
                "job {job}: sync.total_ios is outside the window its writes and passes give"
            ),
            Refusal::Counts(job, bytes, requests) => write!(
                f,
                "job {job}: {bytes} bytes do not fit {requests} requests of its block sizes"
            ),
            Refusal::NoBytes(job) => write!(f, "job {job}: its side moved no request"),
            Refusal::Windows(job) => write!(f, "job {job}: bw_samples is 0"),
            Refusal::Release(read) => write!(
                f,
                "output: fio version is {read:?} where the judge takes {RELEASE:?}"
            ),
            Refusal::Idle(job) => write!(
                f,
                "job {job}: a side the job does not drive reports requests"
            ),
            Refusal::OverRate(job, count, window, limit, unit) => write!(
                f,
                "job {job}: {count} {unit} in {window} ms are above {limit}, its rate plus 1 percent and its slack"
            ),
            Refusal::UnderRate(job, count, seconds, limit, unit) => write!(
                f,
                "job {job}: {count} {unit} in {seconds} s are below {limit}, its rate less 1 percent and its slack"
            ),
            Refusal::Jobs(count, expected) => {
                write!(f, "jobs: {count} jobs where the job file holds {expected}")
            }
            Refusal::Name(at) => write!(f, "jobs[{at}]: the job is not the job file's"),
            Refusal::Error(job) => write!(f, "job {job}: error is not 0"),
            Refusal::Options(job) => write!(f, "job {job}: its options are not the job file's"),
            Refusal::Percentile(job, key) => write!(f, "job {job}: lat_ns lacks percentile {key}"),
            Refusal::Longest(job, side, max, count, mean, min) => write!(
                f,
                "job {job}: {side}.lat_ns.max of {max} does not agree with its N of {count}, its \
                 mean of {mean} and its min of {min}"
            ),
            Refusal::Table(entries) => write!(
                f,
                "jobs: no memory for the {entries} entries that the check of the splits' byte \
                 totals takes"
            ),
        }
    }
}

impl std::error::Error for Refusal {}

type Members = [(String, Value)];

fn get<'v>(members: &'v Members, key: &str, path: &str) -> Result<&'v Value, Refusal> {
    let found = members.iter().find(|(name, _)| name == key);
    found
        .map(|(_, value)| value)
        .ok_or(Refusal::Shape(format!("{path}.{key}")))
}

fn child<'v>(
    members: &'v Members,
    key: &str,
    path: &str,
) -> Result<(&'v Members, String), Refusal> {
    let path = format!("{path}.{key}");
    match members.iter().find(|(name, _)| name == key) {
        Some((_, Value::Object(members))) => Ok((members, path)),
        _ => Err(Refusal::Shape(path)),
    }
}

fn integer(members: &Members, key: &str, path: &str) -> Result<u128, Refusal> {
    match get(members, key, path)? {
        Value::Integer(value) => Ok(u128::from(*value)),
        _ => Err(Refusal::Shape(format!("{path}.{key}"))),
    }
}

fn one_device(name: &str) -> bool {
    let bytes = name.as_bytes();
    let rewritten = |byte: &u8| matches!(byte, b';' | b'#') || byte.is_ascii_control();
    if name.trim() != name || name == "-" || bytes.iter().any(rewritten) {
        return false;
    }
    let separated = bytes
        .iter()
        .enumerate()
        .any(|(at, &byte)| byte == b':' && (at == 0 || bytes[at - 1] != b'\\'));
    !name.is_empty() && !separated
}

fn gcd(a: u128, b: u128) -> u128 {
    match b {
        0 => a,
        b => gcd(b, a % b),
    }
}

/// A split's sizes as distances from the least size.
struct Spread {
    least: u128,
    largest: u128,
    /// The greatest common divisor of the sizes' distances from `least`; 0 for one size.
    step: u128,
    /// The positive distances in units of `step`, each once, in rising order.
    terms: Vec<u128>,
}

fn spread(split: &[(u128, u128)]) -> Spread {
    let least = split.iter().map(|share| share.0).min().unwrap_or(BLOCK);
    let largest = split.iter().map(|share| share.0).max().unwrap_or(BLOCK);
    let step = split
        .iter()
        .fold(0, |step, share| gcd(step, share.0 - least));
    let above = split.iter().filter(|share| share.0 > least);
    let mut terms: Vec<u128> = above.map(|share| (share.0 - least) / step).collect();
    terms.sort_unstable();
    terms.dedup();
    Spread {
        least,
        largest,
        step,
        terms,
    }
}

impl Spread {
    /// `reach` is `(D - 1) * second` for the largest term `D` and the second largest term
    /// `second`; it is 0 for fewer than two terms. Among any `D` terms below `D` some run sums to
    /// a multiple of `D`, which fewer terms of `D` replace. A sum of fewest terms therefore holds
    /// at most `D - 1` terms below `D`, and every such sum above `reach` holds `D`.
    fn reach(&self) -> u128 {
        match self.terms[..] {
            [.., second, widest] => (widest - 1) * second,
            _ => 0,
        }
    }

    fn entries(&self) -> u128 {
        self.reach() + 1
    }

    /// `sum` returns the count of steps by which `bytes` exceeds `requests * least`. It accepts
    /// totals from `requests * least` through `requests * largest` inclusive. For a positive
    /// `step`, the excess over `requests * least` must be a multiple of `step`; for a `step` of
    /// 0, the excess must be 0.
    fn sum(&self, requests: u128, bytes: u128) -> Option<u128> {
        let spare = bytes.checked_sub(requests * self.least)?;
        if bytes > requests * self.largest {
            return None;
        }
        match self.step {
            0 => (spare == 0).then_some(0),
            step => (spare % step == 0).then_some(spare / step),
        }
    }

    /// `parts` returns `taken` and the rest of `sum`. For a reachable `sum` above `reach`, every
    /// sum of fewest terms holds at least `taken` copies of the largest term. The rest is at most
    /// `reach` and may hold more copies.
    fn parts(&self, sum: u128) -> (u128, u128) {
        let Some(&widest) = self.terms.last() else {
            return (0, sum);
        };
        let taken = sum.saturating_sub(self.reach()).div_ceil(widest);
        (taken, sum - taken * widest)
    }

    /// `gives` reports whether `bytes` is a sum of exactly `requests` sizes of the split.
    /// `requests * least` accounts for `requests` requests of the least size, and each request
    /// of a larger size adds one term times `step`. `counts[rest]` gives the fewest `terms`
    /// totaling `rest`, or `UNREACHED`.
    fn gives(&self, requests: u128, bytes: u128, counts: &[u32]) -> bool {
        let Some(sum) = self.sum(requests, bytes) else {
            return false;
        };
        let fewest = || self.fewest(sum, counts);
        self.terms.len() < 2 || fewest().is_some_and(|count| count <= requests)
    }

    /// `fewest` returns the least count of `terms` that sum to `sum`, with `None` for an
    /// unreachable sum and for a rest beyond `counts`.
    fn fewest(&self, sum: u128, counts: &[u32]) -> Option<u128> {
        let (taken, rest) = self.parts(sum);
        let count = *counts.get(usize::try_from(rest).ok()?)?;
        (count != UNREACHED).then(|| taken + u128::from(count))
    }
}

const UNREACHED: u32 = u32::MAX;

/// `table` returns, for each sum from 0 to `last`, the least count of `terms` that sum to it,
/// with `UNREACHED` for an unreachable sum. The terms are positive and in rising order. An `Err`
/// holds the entry count of a reservation that the vector's capacity check or the allocator fails.
fn table(terms: &[u128], last: u128) -> Result<Vec<u32>, u128> {
    let entries = last.saturating_add(1);
    let room = usize::try_from(entries).map_err(|_| entries)?;
    let mut counts: Vec<u32> = Vec::new();
    counts.try_reserve_exact(room).map_err(|_| entries)?;
    let terms: Vec<usize> = terms
        .iter()
        .filter_map(|&term| usize::try_from(term).ok())
        .collect();
    counts.push(0);
    for sum in 1..room {
        let within = terms.iter().take_while(|&&term| term <= sum);
        let fewest = within.map(|term| counts[sum - term]).min();
        counts.push(fewest.unwrap_or(UNREACHED).saturating_add(1));
    }
    Ok(counts)
}

/// `most` is the largest count of units that `runtime` milliseconds hold at `rate` units a second
/// plus 1 percent and `slack` units. The slack accounts for fio pacing whole requests. A bound
/// past `u128::MAX` gives `None`, which is above every count.
fn most(slack: u128, rate: u128, runtime: u128) -> Option<u128> {
    let bound = rate.checked_mul(101)?.checked_mul(runtime)?;
    let bound = bound.checked_add(slack.checked_mul(100_000)?)?;
    Some(bound / 100_000)
}

/// `mean` reads `lat_ns.mean` in the form fio prints, digits, a point and `MEAN_DECIMALS` digits,
/// and returns its text with its value times `MEAN_SCALE`. The value is `None` above `u128::MAX`.
fn mean<'v>(latency: &'v Members, path: &str) -> Result<(&'v str, Option<u128>), Refusal> {
    let shape = || Refusal::Shape(format!("{path}.mean"));
    let Value::Decimal(text) = get(latency, "mean", path)? else {
        return Err(shape());
    };
    let (whole, fraction) = text.split_once('.').ok_or_else(shape)?;
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if !digits(whole) || !digits(fraction) || fraction.len() != MEAN_DECIMALS {
        return Err(shape());
    }
    let scaled = whole.parse::<u128>().ok().and_then(|whole| {
        let fraction = fraction.parse::<u128>().ok()?;
        whole.checked_mul(MEAN_SCALE)?.checked_add(fraction)
    });
    Ok((text, scaled))
}

fn allowed(max: u128, count: u128, mean: Option<u128>, min: u128) -> bool {
    let Some(others) = count.checked_sub(1) else {
        return max == 0;
    };
    let within = || {
        let raised = mean?.checked_add(MEAN_SCALE)?;
        let ordered = min <= max
            && min.checked_mul(MEAN_SCALE)? <= raised
            && mean? <= max.checked_add(1)?.checked_mul(MEAN_SCALE)?;
        let most = count.checked_mul(raised)?;
        let held = max.checked_add(others.checked_mul(min)?)?;
        Some(ordered && held.checked_mul(MEAN_SCALE)? <= most)
    };
    within().unwrap_or(false)
}

pub fn judge(workload: &Workload, output: &[u8]) -> Result<Verdict, Refusal> {
    fit(workload)?;
    let unaligned = jobs(workload)
        .iter()
        .filter(|job| job.options.iter().any(|(key, _)| *key == "bs_unaligned"))
        .count();
    let notices = UNALIGNED_NOTICE.repeat(unaligned);
    let output = output.strip_prefix(notices.as_bytes()).unwrap_or(output);
    let root = reader::parse(output).map_err(Refusal::Unreadable)?;
    let Value::Object(root) = &root else {
        return Err(Refusal::Shape("output".to_owned()));
    };
    match get(root, "fio version", "output")? {
        Value::Text(release) if release == RELEASE => {}
        Value::Text(release) => return Err(Refusal::Release(release.clone())),
        _ => return Err(Refusal::Shape("output.fio version".to_owned())),
    }
    let (global, path) = child(root, "global options", "output")?;
    let span = (u128::from(workload.volume_gib()) << 30).to_string();
    let mut sized = false;
    let mut named = false;
    for (key, value) in global {
        match (key.as_str(), value) {
            ("filename", Value::Text(name)) if one_device(name) => named = true,
            ("filename", Value::Text(_)) => return Err(Refusal::Device),
            ("filename", _) => return Err(Refusal::Shape(format!("{path}.filename"))),
            ("size", Value::Text(size)) if *size == span => sized = true,
            ("size", _) => return Err(Refusal::Size),
            _ => return Err(Refusal::Global(key.clone())),
        }
    }
    if !sized {
        return Err(Refusal::Size);
    }
    if !named {
        return Err(Refusal::Device);
    }
    let Value::Array(reported) = get(root, "jobs", "output")? else {
        return Err(Refusal::Shape("output.jobs".to_owned()));
    };
    let expected = jobs(workload);
    if reported.len() != expected.len() {
        return Err(Refusal::Jobs(reported.len(), expected.len()));
    }
    let mut checked = Vec::with_capacity(expected.len());
    for (at, (value, job)) in reported.iter().zip(&expected).enumerate() {
        let path = format!("output.jobs[{at}]");
        let Value::Object(members) = value else {
            return Err(Refusal::Shape(path));
        };
        let Value::Text(name) = get(members, "jobname", &path)? else {
            return Err(Refusal::Shape(format!("{path}.jobname")));
        };
        if name != job.name {
            return Err(Refusal::Name(at));
        }
        if integer(members, "error", &path)? != 0 {
            return Err(Refusal::Error(job.name));
        }
        let (options, _) = child(members, "job options", &path)?;
        let same = options.len() == job.options.len()
            && options
                .iter()
                .zip(&job.options)
                .all(|((key, value), (name, given))| {
                    key == name && matches!(value, Value::Text(text) if text == given)
                });
        if !same {
            return Err(Refusal::Options(job.name));
        }
        checked.push((job.name, members, path));
    }
    let whole = |job: &str| -> (&Members, &str) {
        let (_, members, path) = checked
            .iter()
            .find(|(name, _, _)| *name == job)
            .expect("the jobs of the derivation are checked");
        (*members, path.as_str())
    };
    let side = |job: &str, word: &str| -> Result<(&Members, String), Refusal> {
        let (members, path) = whole(job);
        child(members, word, path)
    };
    let driven = |job: &Job| {
        let write = job
            .options
            .iter()
            .any(|(key, value)| *key == "rw" && value == "write");
        if write { "write" } else { "read" }
    };
    for job in &expected {
        for word in ["read", "write", "trim"] {
            let (members, path) = side(job.name, word)?;
            for key in ["short_ios", "drop_ios"] {
                if integer(members, key, &path)? != 0 {
                    return Err(Refusal::Partial(job.name, word, key));
                }
            }
            let (latency, at) = child(members, "lat_ns", &path)?;
            let moved = integer(members, "total_ios", &path)?
                + integer(members, "io_bytes", &path)?
                + integer(latency, "N", &at)?;
            if word != driven(job) && moved != 0 {
                return Err(Refusal::Idle(job.name));
            }
        }
        let (sync, path) = side(job.name, "sync")?;
        let flushed = job.options.iter().any(|(key, _)| *key == "fsync");
        let (latency, at) = child(sync, "lat_ns", &path)?;
        let synced = integer(sync, "total_ios", &path)? + integer(latency, "N", &at)?;
        if !flushed && synced != 0 {
            return Err(Refusal::Idle(job.name));
        }
    }
    let span = u128::from(workload.volume_gib()) << 30;
    let (written, path) = side("prefill", "write")?;
    let bytes = integer(written, "io_bytes", &path)?;
    if bytes != span {
        return Err(Refusal::Prefill(bytes));
    }
    let sizes = split(workload);
    let spread = spread(&sizes);
    let (least, largest) = (spread.least, spread.largest);
    let aligned = sizes.iter().all(|share| share.0 % least == 0);
    let whole_passes = span % least == 0 && aligned;
    let mut last = 0;
    for job in &expected {
        if job.options.iter().any(|(key, _)| *key == "bssplit") {
            let (members, path) = side(job.name, driven(job))?;
            let requests = integer(members, "total_ios", &path)?;
            let sum = spread.sum(requests, integer(members, "io_bytes", &path)?);
            last = last.max(sum.map_or(0, |sum| spread.parts(sum).1));
        }
    }
    let counts = table(&spread.terms, last).map_err(Refusal::Table)?;
    for job in &expected {
        let option = |key: &str| job.options.iter().find(|(name, _)| *name == key);
        let number = |key: &str| option(key).and_then(|(_, value)| value.parse::<u128>().ok());
        let (members, path) = side(job.name, driven(job))?;
        let requests = integer(members, "total_ios", &path)?;
        let bytes = integer(members, "io_bytes", &path)?;
        let fits = match number("bs") {
            Some(block) => bytes == requests * block,
            None => spread.gives(requests, bytes, &counts),
        };
        if !fits {
            return Err(Refusal::Counts(job.name, bytes, requests));
        }
        let Some(seconds) = number("runtime") else {
            continue;
        };
        let runtime = integer(members, "runtime", &path)?;
        if runtime == 0 {
            return Err(Refusal::Runtime(job.name));
        }
        let (whole, at) = whole(job.name);
        let total = integer(whole, "job_runtime", at)?;
        if total + 1 < seconds * 1000 {
            return Err(Refusal::Short(job.name));
        }
        if runtime > total + 1 {
            return Err(Refusal::Overrun(job.name));
        }
        let longest = |word: &'static str| -> Result<u128, Refusal> {
            let (members, path) = side(job.name, word)?;
            let (latency, path) = child(members, "lat_ns", &path)?;
            let max = integer(latency, "max", &path)?;
            let count = integer(latency, "N", &path)?;
            let min = integer(latency, "min", &path)?;
            let (text, mean) = mean(latency, &path)?;
            match allowed(max, count, mean, min) {
                true => Ok(max),
                false => Err(Refusal::Longest(
                    job.name,
                    word,
                    max,
                    count,
                    text.to_owned(),
                    min,
                )),
            }
        };
        let mut grace = longest(driven(job))? + seconds * 10_000_000;
        if option("fsync").is_some() {
            grace += longest("sync")?;
        }
        if total * 1_000_000 > seconds * 1_000_000_000 + grace {
            return Err(Refusal::Overtime(job.name));
        }
        if runtime + seconds * 10 < total {
            return Err(Refusal::Behind(job.name));
        }
        if requests == 0 {
            return Err(Refusal::NoBytes(job.name));
        }
        if option("fsync").is_some() {
            let (sync, path) = side(job.name, "sync")?;
            let syncs = integer(sync, "total_ios", &path)?;
            let (latency, path) = child(sync, "lat_ns", &path)?;
            if integer(latency, "N", &path)? != syncs {
                return Err(Refusal::Samples(job.name));
            }
            let most = match whole_passes {
                true => 0,
                false => bytes / (span - least + 1),
            };
            if syncs + 1 < requests || syncs > requests + most {
                return Err(Refusal::Sync(job.name));
            }
        }
        let (rate, count, unit, slack) = match (number("rate"), number("rate_iops")) {
            (Some(rate), _) if sizes.len() > 1 => (rate, bytes, "bytes", 2 * largest),
            (Some(rate), _) => (rate, bytes, "bytes", largest),
            (None, Some(rate)) => (rate, requests, "requests", 1),
            (None, None) => continue,
        };
        let window = total.min(seconds * 1000 + 1);
        if let Some(limit) = most(slack, rate, window)
            && count > limit
        {
            return Err(Refusal::OverRate(job.name, count, window, limit, unit));
        }
        if (count + slack) * 100 < rate * 99 * seconds {
            let limit = (rate * 99 * seconds).div_ceil(100).saturating_sub(slack);
            return Err(Refusal::UnderRate(job.name, count, seconds, limit, unit));
        }
    }
    let mut lines = Vec::new();
    for (job, word, measures) in [
        ("prefill", "write", &[][..]),
        (
            "read",
            "read",
            &["raw-read-p50", "raw-read-p90", "raw-read-p99"][..],
        ),
        ("read-large", "read", &["raw-read-large-p99"][..]),
        ("write", "write", &["raw-write-p99"][..]),
        ("read-rate", "read", &[][..]),
        ("write-rate", "write", &[][..]),
    ] {
        let (members, side_path) = side(job, word)?;
        let (latency, path) = child(members, "lat_ns", &side_path)?;
        if integer(latency, "N", &path)? != integer(members, "total_ios", &side_path)? {
            return Err(Refusal::Samples(job));
        }
        let mut nanos = Vec::with_capacity(QUANTILES.len());
        for key in QUANTILES {
            let absent = Refusal::Percentile(job, key);
            let percentiles = match latency.iter().find(|(name, _)| name == "percentile") {
                Some((_, Value::Object(percentiles))) => percentiles,
                Some(_) => return Err(Refusal::Shape(format!("{path}.percentile"))),
                None => return Err(absent),
            };
            match percentiles.iter().find(|(name, _)| name == key) {
                Some((_, Value::Integer(value))) => nanos.push(u128::from(*value)),
                Some(_) => return Err(Refusal::Shape(format!("{path}.percentile.{key}"))),
                None => return Err(absent),
            }
        }
        let samples = integer(latency, "N", &path)?;
        let falls = nanos.windows(2).any(|pair| pair[0] > pair[1]);
        if falls || (samples == 1 && nanos.first() != nanos.last()) {
            return Err(Refusal::Order(job));
        }
        let printed = &nanos[nanos.len() - measures.len()..];
        for (measure, nanos) in measures.iter().zip(printed) {
            let micros = nanos / 1000;
            lines.push(Line::clamped(
                measure,
                Unit::MicrosAsMillis,
                micros,
                micros,
                micros,
            ));
        }
    }
    let mut rates = Vec::new();
    for (measure, job, word) in [
        ("raw-read-rate", "read-rate", "read"),
        ("raw-write-rate", "write-rate", "write"),
    ] {
        let (members, path) = side(job, word)?;
        let field = |key| integer(members, key, &path);
        let (bytes, runtime) = (field("io_bytes")?, field("runtime")?);
        let (low, high) = (field("bw_min")? * 1024, field("bw_max")? * 1024);
        if field("bw_samples")? == 0 {
            return Err(Refusal::Windows(job));
        }
        if low > high {
            return Err(Refusal::Bandwidth(job));
        }
        rates.push((measure, bytes * 1000 / runtime, low, high));
    }
    for (measure, value, low, high) in rates {
        lines.push(Line::clamped(measure, Unit::Count, value, low, high));
    }
    Ok(Verdict::new(workload.kind(), &MEASURES, lines, Vec::new()))
}

#[cfg(test)]
#[path = "fio_tests.rs"]
mod tests;
