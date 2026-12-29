//! [`job_file`] derives an `fio` job file from a workload, and [`judge`] reads the JSON output of
//! one run of that file into seven `raw-` measurement lines. For the raw mode at a shape,
//! [`shape_job_file`] emits one job per device in each section, and [`shape_judge`] returns two
//! summed rate lines.

use std::fmt;

use super::judge::{Line, Unit, Verdict};
use super::reader::{self, Fault, Value};
use super::targets::RAW;
use super::workload::{RATE_MAX, Shape, Workload};

pub const MEASURES: [&str; 7] = RAW;
pub const SHAPE_MEASURES: [&str; 2] = ["raw-shape-read-rate", "raw-shape-write-rate"];
pub const DEVICES_MAX: usize = 64;
const NAME_MAX: usize = 4095;

const BLOCK: u128 = 4096;
pub(crate) const PERCENT: u128 = 100;
const SPLIT_MAX: usize = 63;
pub(crate) const SPAN_PARTS: u128 = 1024;
const SPAN_MAX: u128 = i64::MAX as u128;
const BLOCK_MAX: u128 = 0x7fff_0000;
const _: () = assert!(RATE_MAX as u128 * BLOCK_MAX <= SPAN_MAX);
const QUANTILES: [&str; 3] = ["50.000000", "90.000000", "99.000000"];
const UNALIGNED_NOTICE: &str = "fio: bs_unaligned may not work with raw io\n";
const RELEASE: &str = "fio-3.32";
const RATES: [&str; 5] = ["rate", "rate_iops", "rate_min", "ratemin", "rate_iops_min"];
const TABLE_MAX: u128 = 4_194_304;
const MEAN_SCALE: u128 = 1_000_000;
const MEAN_DECIMALS: usize = 6;
const COMMON: [(&str, &str); 7] = [
    ("direct", "1"),
    ("allow_file_create", "0"),
    ("create_on_open", "1"),
    ("ioengine", "libaio"),
    ("lat_percentiles", "1"),
    ("clat_percentiles", "0"),
    ("percentile_list", "50:90:99"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    name: String,
    options: Vec<(&'static str, String)>,
}

impl Job {
    accessors!(copied {} borrowed { name: str, options: [(&'static str, String)] });

    fn option(&self, key: &str) -> Option<&str> {
        let option = self.options.iter().find(|(name, _)| *name == key);
        option.map(|(_, value)| value.as_str())
    }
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
///
/// For a split of several sizes `fit` refuses a size that leaves a remainder of the span where
/// the rated write job of that size can move more than a pass's whole blocks in
/// `steady_s * 1000 + 1` ms. One job's limit in `judged` is that time with the longest request,
/// and 1 percent of the seconds. fio
/// bounds a job of one block size by the device's length, so on a device longer than the span
/// the block behind a pass's last whole block ends past the span.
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
    let seconds = u128::from(workload.steady_s());
    let writes = write_cap(workload);
    for &(size, percent) in kept.iter().filter(|share| span % share.0 != 0) {
        let whole = span / size * size;
        let rate = byte_rate(&[(size, percent)], writes);
        let reach = most(2 * size, rate, seconds * 1000 + 1);
        if crosses(reach, size, span) {
            return Err(Refusal::Unfit(format!(
                "sizes: writes of {size} bytes leave a remainder of the span of {span} bytes, \
                 and the write job of that size can move a block past the {whole} bytes of a \
                 pass's whole blocks in {} ms",
                seconds * 1000 + 1
            )));
        }
    }
    Ok(())
}

/// `crosses` reports whether a job that moves whole blocks of `size` bytes, at most `bound`
/// bytes in all, can write the block after a pass's last whole block. `crosses` returns `true`
/// for `None`.
fn crosses(bound: Option<u128>, size: u128, span: u128) -> bool {
    bound.is_none_or(|bytes| bytes / size > span / size)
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

fn write_cap(workload: &Workload) -> u128 {
    let share = workload.miss_share();
    at_least_one(
        u128::from(workload.requests_per_second()) * u128::from(share.numerator()),
        share.denominator().into(),
    )
}

fn weighted(split: &[(u128, u128)]) -> u128 {
    split.iter().map(|(size, percent)| size * percent).sum()
}

fn byte_rate(split: &[(u128, u128)], requests: u128) -> u128 {
    (requests * weighted(split)).div_ceil(PERCENT)
}

/// `request_rate` returns the request rate that `byte_rate` turned into `bytes` over `split`.
/// `byte_rate` rounds up by less than one byte a second and each size is at least `BLOCK` bytes,
/// so the quotient rounds down to that rate.
fn request_rate(split: &[(u128, u128)], bytes: u128) -> u128 {
    bytes * PERCENT / weighted(split)
}

const _: () = assert!((PERCENT - 1) * (SPLIT_MAX as u128) < PERCENT * BLOCK);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    First,
    Joined,
}

/// `jobs` returns jobs in file order. For a multi-size split, each paced `read` or `write`
/// section has one job per size in split order.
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
    let writes = write_cap(workload);
    let large = workload.large_object_bytes();
    let total: u128 = workload.weights().iter().map(|&w| u128::from(w)).sum();
    let large_rate = at_least_one(rate * large_weight(workload), total);
    let depth = workload.concurrency().to_string();
    let depth_of = |flush: bool| match flush && workload.raw_flush() {
        true => "1".to_owned(),
        false => depth.clone(),
    };
    let digest = format!("workload_sha256={}", workload.sha256());
    let job = |name: &str, place: Place, seconds: Option<u64>, flush: bool, rest: Pairs| {
        let mut options = framed(place, &digest, seconds, rest);
        if flush && workload.raw_flush() {
            let added = flushed(&options);
            options.extend(added);
        }
        let name = name.to_owned();
        Job { name, options }
    };
    let span = u128::from(workload.volume_gib()) << 30;
    let sized = |rw: &str, rate: Option<u128>, flush: bool| {
        let mut options = vec![("rw", rw.to_owned())];
        if rw == "randread" {
            options.extend(random(span, smallest));
        }
        options.push(("bssplit", bssplit.clone()));
        if rw == "write" && split.len() > 1 {
            options.push(("randseed", "137".to_owned()));
        }
        if !aligned {
            options.push(("bs_unaligned", "1".to_owned()));
        }
        options.extend(rate.map(|rate| ("rate", byte_rate(&split, rate).to_string())));
        options.push(("iodepth", depth_of(flush)));
        options
    };
    let (steady, saturation) = (Some(workload.steady_s()), Some(workload.saturation_s()));
    let fixed = |rw: &str, size: u128, pace: &'static str, rate: u128, flush: bool| {
        let mut options = vec![("rw", rw.to_owned())];
        if rw == "randread" {
            options.extend(random(span, size));
        }
        options.extend([
            ("bs", size.to_string()),
            (pace, rate.to_string()),
            ("iodepth", depth_of(flush)),
        ]);
        options
    };
    let paced = |section: &str, rw: &str, cap: u128, flush: bool| -> Vec<Job> {
        if split.len() == 1 {
            return vec![job(
                section,
                Place::First,
                steady,
                flush,
                sized(rw, Some(cap), flush),
            )];
        }
        let sizes = split.iter().enumerate();
        sizes
            .map(|(at, &(size, percent))| {
                let mut options = vec![("group_reporting", "1".to_owned())];
                let bytes = byte_rate(&[(size, percent)], cap);
                options.extend(fixed(rw, size, "rate", bytes, flush));
                let (name, place) = match at {
                    0 => (section.to_owned(), Place::First),
                    _ => (format!("{section}-{size}"), Place::Joined),
                };
                job(&name, place, steady, flush, options)
            })
            .collect()
    };
    let large_options = fixed("randread", rounded(large), "rate_iops", large_rate, false);
    let prefill = vec![("rw", "write".to_owned()), ("bs", "1048576".to_owned())];
    let mut jobs = vec![job("prefill", Place::First, None, false, prefill)];
    jobs.extend(paced("read", "randread", rate, false));
    jobs.push(job(
        "read-large",
        Place::First,
        steady,
        false,
        large_options,
    ));
    jobs.extend(paced("write", "write", writes, true));
    let rates = [
        ("read-rate", "randread", false),
        ("write-rate", "write", true),
    ];
    for (section, rw, flush) in rates {
        let options = sized(rw, None, flush);
        jobs.push(job(section, Place::First, saturation, flush, options));
    }
    jobs
}

pub fn job_file(workload: &Workload) -> Result<String, Refusal> {
    fit(workload)?;
    Ok(text(&jobs(workload)))
}

type Pairs = Vec<(&'static str, String)>;

fn flushed(options: &[(&'static str, String)]) -> Pairs {
    match options.iter().any(|(key, _)| RATES.contains(key)) {
        true => vec![("sync", "dsync".to_owned())],
        false => vec![("fsync", "1".to_owned()), ("end_fsync", "1".to_owned())],
    }
}

fn framed(place: Place, digest: &str, seconds: Option<u64>, rest: Pairs) -> Pairs {
    let mut options = Vec::new();
    if place == Place::First {
        options.push(("stonewall", "1".to_owned()));
    }
    options.push(("description", digest.to_owned()));
    options.extend(COMMON.map(|(key, value)| (key, value.to_owned())));
    if let Some(seconds) = seconds {
        options.push(("bwavgtime", (u128::from(seconds) * 100).to_string()));
    }
    options.extend(rest);
    if let Some(seconds) = seconds {
        options.push(("runtime", seconds.to_string()));
        options.push(("time_based", "1".to_owned()));
    }
    options
}

fn random(span: u128, least: u128) -> Pairs {
    let mut options = vec![("norandommap", "1".to_owned())];
    if span / least > u128::from(u32::MAX) {
        options.push(("random_generator", "tausworthe64".to_owned()));
    }
    options
}

fn text(jobs: &[Job]) -> String {
    let sections: Vec<String> = jobs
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
    sections.join("\n")
}

/// `Devices` holds 1 to `DEVICES_MAX` distinct names accepted by `one_device`, in the devices
/// file's order, each of at most `NAME_MAX` bytes and with no `$`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Devices {
    names: Vec<String>,
}

impl Devices {
    accessors!(copied {} borrowed { names: [String] });

    /// `read` takes UTF-8 text of one name a line, each line ended by a line feed.
    pub fn read(bytes: &[u8]) -> Result<Devices, Refusal> {
        let listed = |reason: String| Refusal::Listed(reason);
        let text = std::str::from_utf8(bytes).map_err(|_| listed("is not UTF-8".to_owned()))?;
        if text.starts_with('\u{feff}') {
            return Err(listed("begins with a byte order mark".to_owned()));
        }
        let Some(body) = text.strip_suffix('\n') else {
            return Err(listed(match text.is_empty() {
                true => "holds no name".to_owned(),
                false => "its last line ends with no line feed".to_owned(),
            }));
        };
        let mut names: Vec<String> = Vec::new();
        for (at, name) in body.split('\n').enumerate() {
            let line = at + 1;
            if names.len() == DEVICES_MAX {
                return Err(listed(format!("holds more than {DEVICES_MAX} names")));
            }
            if name.len() > NAME_MAX {
                return Err(listed(format!("line {line}: is above {NAME_MAX} bytes")));
            }
            if name.contains('\u{feff}') {
                return Err(listed(format!("line {line}: holds a byte order mark")));
            }
            if !one_device(name) {
                return Err(listed(format!("line {line}: {name:?} names no one device")));
            }
            if name.contains('$') {
                return Err(listed(format!("line {line}: {name:?} holds a $")));
            }
            if names.iter().any(|known| known == name) {
                return Err(listed(format!("line {line}: {name:?} repeats a name")));
            }
            names.push(name.to_owned());
        }
        Ok(Devices { names })
    }
}

/// `shape_fit` admits a span up to `SPAN_MAX`, a `buffer_bytes` that is a positive multiple of
/// `BLOCK` up to `BLOCK_MAX` and divides the span, a positive `read_commands` below
/// `table_depth`, and a workload whose `raw_flush` is false. It returns `Refusal::Unfit` for any
/// other workload and shape.
pub fn shape_fit(workload: &Workload, shape: &Shape) -> Result<(), Refusal> {
    let span = u128::from(workload.volume_gib()) << 30;
    let block = u128::from(shape.buffer_bytes());
    let (reads, table) = (shape.read_commands(), u32::from(shape.table_depth()));
    let reason = if span > SPAN_MAX {
        format!("sizes: the span of {span} bytes is above {SPAN_MAX}, the largest size fio reads")
    } else if block == 0 || block % BLOCK != 0 {
        format!("shape: buffer_bytes of {block} is no positive multiple of {BLOCK}")
    } else if block > BLOCK_MAX {
        format!("shape: buffer_bytes of {block} is above the block limit of {BLOCK_MAX} bytes")
    } else if span % block != 0 {
        format!("shape: writes of {block} bytes leave a remainder of the span of {span} bytes")
    } else if reads == 0 {
        "shape: read_commands is 0, so the read section has no depth".to_owned()
    } else if table <= reads {
        format!(
            "shape: table_depth of {table} less {reads} read_commands leaves a write depth below 1"
        )
    } else if workload.raw_flush() {
        "rates: raw_flush is true, and the raw mode at a shape runs its writes unflushed".to_owned()
    } else {
        return Ok(());
    };
    Err(Refusal::Unfit(reason))
}

/// For the prefill, read-rate and write-rate sections, `shape_jobs` generates one job per device in
/// the devices file's order. Only a section's first job holds `stonewall=1`, which makes fio wait
/// for the jobs of the preceding section to finish before it starts that section.
fn shape_jobs(workload: &Workload, shape: &Shape, devices: &Devices) -> Vec<Job> {
    let digests = (workload.sha256(), shape.sha256());
    let digest = format!("workload_sha256={} shape_sha256={}", digests.0, digests.1);
    let span = u128::from(workload.volume_gib()) << 30;
    let block = u128::from(shape.buffer_bytes());
    let writes = u32::from(shape.table_depth()).checked_sub(shape.read_commands());
    let writes = writes.expect("shape_fit holds read_commands below table_depth");
    let mut read = vec![("rw", "randread".to_owned())];
    read.extend(random(span, block));
    read.push(("bs", block.to_string()));
    read.push(("iodepth", shape.read_commands().to_string()));
    let mut write = vec![("rw", "write".to_owned()), ("bs", block.to_string())];
    write.push(("iodepth", writes.to_string()));
    let prefill = vec![("rw", "write".to_owned()), ("bs", "1048576".to_owned())];
    let saturation = Some(workload.saturation_s());
    let sections = [
        ("prefill", None, prefill),
        ("read-rate", saturation, read),
        ("write-rate", saturation, write),
    ];
    let mut jobs = Vec::with_capacity(sections.len() * devices.names.len());
    for (word, seconds, rest) in sections {
        for (at, device) in devices.names.iter().enumerate() {
            let place = match at {
                0 => Place::First,
                _ => Place::Joined,
            };
            let mut options = framed(place, &digest, seconds, rest.clone());
            options.push(("filename", device.clone()));
            let name = format!("{word}-{at}");
            jobs.push(Job { name, options });
        }
    }
    jobs
}

/// `shape_job_file` prints the job file of the raw mode at a shape, or `shape_fit`'s refusal.
pub fn shape_job_file(
    workload: &Workload,
    shape: &Shape,
    devices: &Devices,
) -> Result<String, Refusal> {
    shape_fit(workload, shape)?;
    Ok(text(&shape_jobs(workload, shape, devices)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Unreadable(Fault),
    Terminated(usize),
    Unfit(String),
    Shape(String),
    Global(String),
    Device,
    Size,
    Prefill(String, u128),
    Listed(String),
    Group(String, u128, usize),
    Runtime(String),
    Bandwidth(String),
    Samples(String),
    Order(String),
    Short(String),
    Partial(String, &'static str, &'static str),
    Overrun(String),
    Sync(String),
    Counts(String, u128, u128),
    Windows(String),
    Idle(String),
    Release(String),
    Behind(String),
    Overtime(String),
    NoBytes(String),
    OverRate(String, u128, u128, u128, &'static str),
    UnderRate(String, u128, u128, u128, &'static str),
    /// The job, its request count, the window in milliseconds, and the most requests its
    /// request cap allows in that window.
    OverRequests(String, u128, u128, u128),
    /// The job, its request count, the section's seconds, and the fewest requests its request
    /// cap allows in those seconds.
    UnderRequests(String, u128, u128, u128),
    Jobs(usize, usize),
    Name(usize),
    Error(String),
    /// `Options` holds the job's name and the first option on which the job file and the
    /// output differ.
    Options(String, Unlike),
    Percentile(String, &'static str),
    Longest(String, &'static str, u128, u128, String, u128),
    /// `Table` records the entry count of a table of fewest terms whose reservation failed.
    Table(u128),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Unreadable(fault) => write!(f, "{fault}"),
            Refusal::Terminated(at) => write!(
                f,
                "byte {at}: the output ended early: fio wrote there that a signal ended its run"
            ),
            Refusal::Unfit(reason) => write!(f, "{reason}"),
            Refusal::Shape(path) => write!(f, "{path}: is missing or of another type"),
            Refusal::Global(key) => write!(f, "global options: {key:?} is no option of the run"),
            Refusal::Device => write!(f, "global options: filename names no one device"),
            Refusal::Size => write!(
                f,
                "global options: size is absent or not sizes.volume_gib * 2^30 in decimal digits"
            ),
            Refusal::Prefill(job, bytes) => {
                write!(f, "job {job}: {bytes} bytes written, not the span")
            }
            Refusal::Listed(reason) => write!(f, "{reason}"),
            Refusal::Group(job, found, group) => write!(
                f,
                "job {job}: groupid is {found} and its section's index is {group}"
            ),
            Refusal::Runtime(job) => write!(f, "job {job}: runtime is 0 ms"),
            Refusal::Bandwidth(job) => write!(f, "job {job}: bw_min is above bw_max"),
            Refusal::Samples(job) => write!(
                f,
                "job {job}: lat_ns.N is not the count of its side's requests"
            ),
            Refusal::Overtime(job) => write!(
                f,
                "job {job}: job_runtime is above one job's limit less 1 ms, counted once for each job of its entry, or its runtime is above one job's limit: seconds * 1000 + 1 ms with its longest request and 1 percent of its seconds; for write-rate under raw_flush the sync's longest latency as well, and a further 1 percent of its seconds where its syncs are below the most its writes and passes give"
            ),
            Refusal::Behind(job) => write!(
                f,
                "job {job}: job_runtime is above its runtime plus 1 percent of its seconds, counted once for each job of its entry"
            ),
            Refusal::Order(job) => {
                write!(f, "job {job}: the percentiles do not rise from 50 to 99")
            }
            Refusal::Short(job) => {
                write!(
                    f,
                    "job {job}: job_runtime is below its configured seconds less 1 ms, counted once for each job of its entry"
                )
            }
            Refusal::Partial(job, side, key) => write!(f, "job {job}: {side}.{key} is above 0"),
            Refusal::Overrun(job) => write!(
                f,
                "job {job}: runtime is above job_runtime plus 1 ms, less its configured seconds less 1 ms for each other job of its entry"
            ),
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
            Refusal::OverRequests(job, count, window, limit) => write!(
                f,
                "job {job}: {count} requests in {window} ms are above {limit}, its request cap plus 1 percent and its slack"
            ),
            Refusal::UnderRequests(job, count, seconds, limit) => write!(
                f,
                "job {job}: {count} requests in {seconds} s are below {limit}, its request cap less 1 percent and its slack"
            ),
            Refusal::Jobs(count, expected) => {
                write!(
                    f,
                    "jobs: {count} entries where fio reports {expected} for the job file"
                )
            }
            Refusal::Name(at) => write!(f, "jobs[{at}]: the job is not the job file's"),
            Refusal::Error(job) => write!(f, "job {job}: error is not 0"),
            Refusal::Options(job, Unlike(first)) => write!(
                f,
                "job {job}: its options are not the job file's: at the first that differs {first}"
            ),
            Refusal::Percentile(job, key) => write!(f, "job {job}: lat_ns lacks percentile {key}"),
            Refusal::Longest(job, side, max, 0, mean, min) => write!(
                f,
                "job {job}: {side}.lat_ns.N is 0, where fio writes a min, a mean and a max of 0: \
                 min of {min}, mean of {mean}, max of {max}"
            ),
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

/// `Unlike` describes the first option mismatch of a job and states each side as `key=value`,
/// a key with a non-text value, or `no option`. `Unlike` values always compare equal, so two
/// `Refusal::Options` are equal when they name the same job.
#[derive(Clone, Debug, Default)]
pub struct Unlike(String);

impl PartialEq for Unlike {
    fn eq(&self, _: &Unlike) -> bool {
        true
    }
}

impl Eq for Unlike {}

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

/// `device_word` keeps the colons of `path` literal and returns a word that names one device. It
/// returns `None` for an empty path, `-`, a path with white space at either end, and a path that
/// holds `;`, `#` or a control byte.
pub fn device_word(path: &str) -> Option<String> {
    Some(path.replace(':', "\\:")).filter(|word| one_device(word))
}

pub fn device_path(word: &str) -> String {
    word.replace("\\:", ":")
}

/// `global_name` returns the output's global `filename` where it is a string. It returns `None`
/// unless the output after its notice lines parses as a JSON object whose `global options` object
/// holds a string `filename`.
pub fn global_name(workload: &Workload, output: &[u8]) -> Option<String> {
    let Value::Object(root) = reader::parse(stripped(&jobs(workload), output)).ok()? else {
        return None;
    };
    let (global, _) = child(&root, "global options", "output").ok()?;
    match get(global, "filename", "output") {
        Ok(Value::Text(name)) => Some(name.clone()),
        _ => None,
    }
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

/// `lowest` returns the lower bound on the count over `seconds` at `rate` units a second,
/// allowing 1 percent plus `slack` units.
fn lowest(slack: u128, rate: u128, seconds: u128) -> u128 {
    let bound = rate.saturating_mul(99).saturating_mul(seconds);
    bound.div_ceil(100).saturating_sub(slack)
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
        return max == 0 && min == 0 && mean == Some(0);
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
    judged(workload, &jobs(workload), output, Mode::Raw)
}

/// `shape_judge` holds an output to the jobs of `shape_job_file`: global options of `size` alone,
/// matching job names and options in order, each job's `groupid` its section's index, each driven
/// side's `lat_ns.N` its request count, and the run-time bounds of `judge`. It returns a line for
/// the read rate and one for the write rate, each the sum of its devices' rates, and one note per
/// device in each of those two sections.
pub fn shape_judge(
    workload: &Workload,
    shape: &Shape,
    devices: &Devices,
    opened: Option<&Devices>,
    output: &[u8],
) -> Result<Verdict, Refusal> {
    shape_fit(workload, shape)?;
    let opened = opened.unwrap_or(devices);
    let (names, words) = (devices.names.len(), opened.names.len());
    if names != words {
        return Err(Refusal::Listed(format!(
            "holds {names} names where fio opened {words} devices"
        )));
    }
    let expected = shape_jobs(workload, shape, opened);
    judged(workload, &expected, output, Mode::Shape(devices))
}

enum Mode<'d> {
    Raw,
    Shape(&'d Devices),
}

/// `entries` groups jobs as fio reports them: a job with `group_reporting` and no `stonewall`
/// joins the entry of the job before it.
fn entries(expected: &[Job]) -> Vec<&[Job]> {
    let joins = |job: &Job| {
        let holds = |key: &str| job.option(key).is_some();
        holds("group_reporting") && !holds("stonewall")
    };
    expected.chunk_by(|_, next| joins(next)).collect()
}

fn number(job: &Job, key: &str) -> Option<u128> {
    job.option(key).and_then(|value| value.parse().ok())
}

enum Layout {
    Fixed(u128),
    Drawn,
    Grouped,
}

fn layout(jobs: &[Job]) -> Layout {
    match (jobs.len(), number(&jobs[0], "bs")) {
        (1, Some(block)) => Layout::Fixed(block),
        (1, None) => Layout::Drawn,
        _ => Layout::Grouped,
    }
}

fn stripped<'o>(expected: &[Job], output: &'o [u8]) -> &'o [u8] {
    let unaligned = expected
        .iter()
        .filter(|job| job.option("bs_unaligned").is_some())
        .count();
    let notices = UNALIGNED_NOTICE.repeat(unaligned);
    output.strip_prefix(notices.as_bytes()).unwrap_or(output)
}

const TERMINATING: &[u8] = b"fio: terminating on signal ";

fn terminated(output: &[u8]) -> Option<usize> {
    let mut at = 0;
    for line in output.split_inclusive(|byte| *byte == b'\n') {
        if line.starts_with(TERMINATING) {
            return Some(at);
        }
        at += line.len();
    }
    None
}

fn holds_fsync(job: &Job) -> bool {
    job.option("fsync").is_some()
}

struct Checked<'j, 'r> {
    jobs: &'j [Job],
    layout: Layout,
    members: &'r Members,
    path: String,
}

impl<'j, 'r> Checked<'j, 'r> {
    fn job(&self) -> &'j Job {
        &self.jobs[0]
    }

    fn side(&self, word: &str) -> Result<(&'r Members, String), Refusal> {
        child(self.members, word, &self.path)
    }
}

fn judged(
    workload: &Workload,
    expected: &[Job],
    output: &[u8],
    mode: Mode,
) -> Result<Verdict, Refusal> {
    let output = stripped(expected, output);
    if let Some(at) = terminated(output) {
        return Err(Refusal::Terminated(at));
    }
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
    let shaped = matches!(mode, Mode::Shape(_));
    for (key, value) in global {
        match (key.as_str(), value) {
            ("filename", _) if shaped => return Err(Refusal::Global(key.clone())),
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
    if !named && !shaped {
        return Err(Refusal::Device);
    }
    let Value::Array(reported) = get(root, "jobs", "output")? else {
        return Err(Refusal::Shape("output.jobs".to_owned()));
    };
    let entries = entries(expected);
    if reported.len() != entries.len() {
        return Err(Refusal::Jobs(reported.len(), entries.len()));
    }
    let mut checked = Vec::with_capacity(entries.len());
    for (at, (value, jobs)) in reported.iter().zip(&entries).enumerate() {
        let (job, last_job) = (&jobs[0], &jobs[jobs.len() - 1]);
        let path = format!("output.jobs[{at}]");
        let Value::Object(members) = value else {
            return Err(Refusal::Shape(path));
        };
        let Value::Text(name) = get(members, "jobname", &path)? else {
            return Err(Refusal::Shape(format!("{path}.jobname")));
        };
        if *name != job.name {
            return Err(Refusal::Name(at));
        }
        if integer(members, "error", &path)? != 0 {
            return Err(Refusal::Error(job.name.clone()));
        }
        let (options, _) = child(members, "job options", &path)?;
        let agreed = options
            .iter()
            .zip(&last_job.options)
            .take_while(|((key, value), (name, given))| {
                key == name && matches!(value, Value::Text(text) if text == given)
            })
            .count();
        let same = agreed == options.len() && agreed == last_job.options.len();
        let stamp = job.options.iter().find(|(key, _)| *key == "description");
        let stamped = |(_, given): &(&str, String)| {
            let desc = members.iter().find(|(key, _)| key == "desc");
            matches!(desc, Some((_, Value::Text(text))) if text == given)
        };
        if !same || !stamp.is_some_and(stamped) {
            let desc = members.iter().find(|(key, _)| key == "desc");
            let (file, output) = match same {
                true => (stamp, desc),
                false => (last_job.options.get(agreed), options.get(agreed)),
            };
            let file = file.map_or("no option".to_owned(), |(key, given)| {
                format!("{key}={given}")
            });
            let output = match output {
                Some((key, Value::Text(text))) => {
                    format!("{}={}", key.escape_debug(), text.escape_debug())
                }
                Some((key, _)) => format!("{} with a value that is no text", key.escape_debug()),
                None => "no option".to_owned(),
            };
            let first = format!("the job file gives {file} and the output gives {output}");
            return Err(Refusal::Options(job.name.clone(), Unlike(first)));
        }
        if let Mode::Shape(devices) = &mode
            && let (found, group) = (
                integer(members, "groupid", &path)?,
                at / devices.names.len(),
            )
            && usize::try_from(found) != Ok(group)
        {
            return Err(Refusal::Group(job.name.clone(), found, group));
        }
        checked.push(Checked {
            jobs,
            layout: layout(jobs),
            members,
            path,
        });
    }
    let side = |job: &str, word: &str| -> Result<(&Members, String), Refusal> {
        let entry = checked.iter().find(|entry| entry.job().name == job);
        let entry = entry.expect("the jobs of the derivation are checked");
        entry.side(word)
    };
    let driven = |job: &Job| match job.option("rw") {
        Some("write") => "write",
        _ => "read",
    };
    for entry in &checked {
        let job = entry.job();
        for word in ["read", "write", "trim"] {
            let (members, path) = entry.side(word)?;
            for key in ["short_ios", "drop_ios"] {
                if integer(members, key, &path)? != 0 {
                    return Err(Refusal::Partial(job.name.clone(), word, key));
                }
            }
            let (latency, at) = child(members, "lat_ns", &path)?;
            let moved = integer(members, "total_ios", &path)?
                + integer(members, "io_bytes", &path)?
                + integer(latency, "N", &at)?;
            if word != driven(job) && moved != 0 {
                return Err(Refusal::Idle(job.name.clone()));
            }
            let count = integer(latency, "N", &at)?;
            if shaped && word == driven(job) && count != integer(members, "total_ios", &path)? {
                return Err(Refusal::Samples(job.name.clone()));
            }
        }
        let (sync, path) = entry.side("sync")?;
        let (latency, at) = child(sync, "lat_ns", &path)?;
        let synced = integer(sync, "total_ios", &path)? + integer(latency, "N", &at)?;
        if !holds_fsync(job) && synced != 0 {
            return Err(Refusal::Idle(job.name.clone()));
        }
    }
    let span = u128::from(workload.volume_gib()) << 30;
    let timed = |job: &Job| job.option("runtime").is_some();
    for entry in checked.iter().filter(|entry| !timed(entry.job())) {
        let job = entry.job();
        let (written, path) = entry.side("write")?;
        let bytes = integer(written, "io_bytes", &path)?;
        if bytes != span {
            return Err(Refusal::Prefill(job.name.clone(), bytes));
        }
    }
    let sizes = split(workload);
    let spread = spread(&sizes);
    let (least, largest) = (spread.least, spread.largest);
    let aligned = sizes.iter().all(|share| share.0 % least == 0);
    let pass = match (aligned, span % least) {
        (true, 0) => None,
        (true, _) => Some(span / least * least),
        (false, _) => Some(span - least + 1),
    };
    let mut table_last = 0;
    for entry in &checked {
        let job = entry.job();
        if let Layout::Drawn | Layout::Grouped = entry.layout {
            let (members, path) = entry.side(driven(job))?;
            let requests = integer(members, "total_ios", &path)?;
            let sum = spread.sum(requests, integer(members, "io_bytes", &path)?);
            table_last = table_last.max(sum.map_or(0, |sum| spread.parts(sum).1));
        }
    }
    let counts = table(&spread.terms, table_last).map_err(Refusal::Table)?;
    for entry in &checked {
        let (jobs, job) = (entry.jobs, entry.job());
        let job_count = jobs.len() as u128;
        let name = || job.name.clone();
        let (members, path) = entry.side(driven(job))?;
        let requests = integer(members, "total_ios", &path)?;
        let bytes = integer(members, "io_bytes", &path)?;
        let fits = match entry.layout {
            Layout::Fixed(block) => bytes == requests * block,
            Layout::Drawn | Layout::Grouped => spread.gives(requests, bytes, &counts),
        };
        if !fits {
            return Err(Refusal::Counts(job.name.clone(), bytes, requests));
        }
        let Some(seconds) = number(job, "runtime") else {
            continue;
        };
        let runtime = integer(members, "runtime", &path)?;
        if runtime == 0 {
            return Err(Refusal::Runtime(job.name.clone()));
        }
        let total = integer(entry.members, "job_runtime", &entry.path)?;
        if total + job_count < job_count * seconds * 1000 {
            return Err(Refusal::Short(job.name.clone()));
        }
        let others = (job_count - 1) * (seconds * 1000).saturating_sub(1);
        let longest_run = total.saturating_sub(others);
        if runtime > longest_run + 1 {
            return Err(Refusal::Overrun(job.name.clone()));
        }
        let longest = |word: &'static str| -> Result<u128, Refusal> {
            let (members, path) = entry.side(word)?;
            let (latency, path) = child(members, "lat_ns", &path)?;
            let max = integer(latency, "max", &path)?;
            let samples = integer(latency, "N", &path)?;
            let min = integer(latency, "min", &path)?;
            let (text, mean) = mean(latency, &path)?;
            match allowed(max, samples, mean, min) {
                true => Ok(max),
                false => Err(Refusal::Longest(
                    job.name.clone(),
                    word,
                    max,
                    samples,
                    text.to_owned(),
                    min,
                )),
            }
        };
        let percent = seconds * 10_000_000;
        let mut grace = longest(driven(job))? + percent;
        let mut counted = None;
        if holds_fsync(job) {
            let (sync, path) = entry.side("sync")?;
            let syncs = integer(sync, "total_ios", &path)?;
            let pass_syncs = pass.map_or(0, |pass| bytes / pass);
            let most_syncs = requests + pass_syncs;
            grace += longest("sync")?;
            let final_sync_possible = syncs < most_syncs;
            if final_sync_possible {
                grace += percent;
            }
            counted = Some((syncs, most_syncs));
        }
        let one_job = seconds * 1_000_000_000 + grace;
        if total * 1_000_000 > job_count * one_job || (runtime - 1) * 1_000_000 > one_job {
            return Err(Refusal::Overtime(job.name.clone()));
        }
        if job_count * (runtime + seconds * 10) < total {
            return Err(Refusal::Behind(job.name.clone()));
        }
        if requests == 0 {
            return Err(Refusal::NoBytes(job.name.clone()));
        }
        if let Some((syncs, most_syncs)) = counted {
            let (sync, path) = entry.side("sync")?;
            let (latency, path) = child(sync, "lat_ns", &path)?;
            if integer(latency, "N", &path)? != syncs {
                return Err(Refusal::Samples(job.name.clone()));
            }
            if syncs + 1 < requests || syncs > most_syncs {
                return Err(Refusal::Sync(job.name.clone()));
            }
        }
        let each = match entry.layout {
            Layout::Grouped => 2,
            Layout::Fixed(_) | Layout::Drawn => 1,
        };
        let (rate, moved, unit, slack, cap) = match number(job, "rate_iops") {
            Some(rate) => (rate, requests, "requests", 1, None),
            None => {
                let rates = jobs.iter().map(|job| number(job, "rate"));
                let Some(rate) = rates.sum::<Option<u128>>() else {
                    continue;
                };
                let blocks = jobs.iter().map(|job| number(job, "bs").unwrap_or(largest));
                let cap = request_rate(&sizes, rate);
                (rate, bytes, "bytes", each * blocks.sum::<u128>(), Some(cap))
            }
        };
        let window = longest_run.min(seconds * 1000 + 1);
        if let Some(limit) = most(slack, rate, window)
            && moved > limit
        {
            return Err(Refusal::OverRate(name(), moved, window, limit, unit));
        }
        let limit = lowest(slack, rate, seconds);
        if moved < limit {
            return Err(Refusal::UnderRate(name(), moved, seconds, limit, unit));
        }
        let Some(cap) = cap else {
            continue;
        };
        if let Some(limit) = most(each * job_count, cap, window)
            && requests > limit
        {
            return Err(Refusal::OverRequests(name(), requests, window, limit));
        }
        let limit = lowest(each * job_count, cap, seconds);
        if requests < limit {
            return Err(Refusal::UnderRequests(name(), requests, seconds, limit));
        }
    }
    if let Mode::Shape(devices) = mode {
        let (mut lines, mut notes) = (Vec::new(), Vec::new());
        let sections = checked.chunks(devices.names.len()).skip(1);
        for (measure, section) in SHAPE_MEASURES.into_iter().zip(sections) {
            let (mut value, mut low, mut high) = (0, 0, 0);
            for (entry, device) in section.iter().zip(&devices.names) {
                let job = entry.job();
                let (members, path) = entry.side(driven(job))?;
                let (rate, least, most) = rate(&job.name, members, &path)?;
                let name = &job.name;
                notes.push(format!("job {name} on {device:?}: {rate} bytes a second"));
                (value, low, high) = (value + rate, low + least, high + most);
            }
            lines.push(Line::clamped(measure, Unit::Count, value, low, high));
        }
        return Ok(Verdict::new(workload.kind(), &SHAPE_MEASURES, lines, notes));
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
            return Err(Refusal::Samples(job.to_owned()));
        }
        let mut nanos = Vec::with_capacity(QUANTILES.len());
        for key in QUANTILES {
            let absent = Refusal::Percentile(job.to_owned(), key);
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
            return Err(Refusal::Order(job.to_owned()));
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
        let (value, low, high) = rate(job, members, &path)?;
        rates.push((measure, value, low, high));
    }
    for (measure, value, low, high) in rates {
        lines.push(Line::clamped(measure, Unit::Count, value, low, high));
    }
    Ok(Verdict::new(workload.kind(), &MEASURES, lines, Vec::new()))
}

/// `rate` returns a timed job's bytes a second over its side's runtime, with its least and
/// greatest window rates in bytes a second.
fn rate(job: &str, members: &Members, path: &str) -> Result<(u128, u128, u128), Refusal> {
    let field = |key| integer(members, key, path);
    let (bytes, runtime) = (field("io_bytes")?, field("runtime")?);
    let (low, high) = (field("bw_min")? * 1024, field("bw_max")? * 1024);
    if field("bw_samples")? == 0 {
        return Err(Refusal::Windows(job.to_owned()));
    }
    if low > high {
        return Err(Refusal::Bandwidth(job.to_owned()));
    }
    Ok((bytes * 1000 / runtime, low, high))
}

#[cfg(test)]
#[path = "fio_tests.rs"]
mod tests;
