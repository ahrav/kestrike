//! The phases of a full volume that `O9F_PHASES` asks for, behind one cold open and, at each `/`, a clean stop and a warm open.
//! They write no samples: a line a second and three lines a phase go to standard error, each word as `name=value`.

use std::fmt::Write as _;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::cell::ops::{Op, Ops, Outcome, Placed, placed_so_far};
use super::cell::owner::Cut;
use super::cell::timed::Sample;
use crate::storage::test_platform::TestPlatform;
use crate::storage::{EbsStatistics, StatisticsHandle, Storage};

const ASKED: &str = "O9F_PHASES";
const PLACES: usize = 64 * 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// The tape's own load, each key once.
    Load,
    /// Fills of new keys alone.
    Fills,
    /// Gets of the hot keys alone.
    Hits,
    /// One fill of a new key in twenty requests, and gets of the hot keys between them.
    Mixed,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Phase {
    pub(super) name: &'static str,
    pub(super) kind: Kind,
    pub(super) seconds: u64,
}

pub(super) fn wanted() -> bool {
    std::env::var_os(ASKED).is_some()
}

/// The stretches between two opens, each a list of phases: `load:0,fills:300/fills:300` holds two.
pub(super) fn asked() -> Result<Vec<Vec<Phase>>, Cut> {
    let text = std::env::var(ASKED).map_err(|_| Cut::new(ASKED))?;
    let mut count = 0;
    let mut phase = |word: &str| {
        let (kind, seconds) = word.split_once(':')?;
        let seconds = seconds.parse().ok()?;
        let of = match kind {
            "load" => Kind::Load,
            "fills" => Kind::Fills,
            "hits" => Kind::Hits,
            "mixed" => Kind::Mixed,
            _ => return None,
        };
        let name: &'static str = String::leak(format!("{count}-{kind}"));
        count += 1;
        Some(Phase {
            name,
            kind: of,
            seconds,
        })
    };
    (text.split('/'))
        .map(|stretch| stretch.split(',').map(&mut phase).collect())
        .collect::<Option<Vec<Vec<Phase>>>>()
        .ok_or_else(|| Cut::new(ASKED))
}

/// The handle of the driver that attached last.
static HANDLE: Mutex<Option<StatisticsHandle>> = Mutex::new(None);

pub(super) fn read_through(handle: StatisticsHandle) {
    *HANDLE.lock().unwrap_or_else(PoisonError::into_inner) = Some(handle);
}

fn handle() -> Option<StatisticsHandle> {
    let held = HANDLE.lock().unwrap_or_else(PoisonError::into_inner);
    held.clone()
}

/// The volume's own counters, read while nothing is in flight; `None` where no page came in five seconds.
pub(super) fn volume_read(ops: &mut impl Ops) -> Option<EbsStatistics> {
    let handle = handle()?;
    let receipt = handle.request();
    let (from, mut none) = (Instant::now(), Vec::new());
    while !handle.ended(receipt) {
        if from.elapsed() > Duration::from_secs(5) {
            return None;
        }
        ops.poll();
        ops.settle(&mut none);
    }
    handle.latest()?.outcome.ok()
}

/// What the volume counted between two readings.
pub(super) fn volume_line(from: Option<&EbsStatistics>, to: Option<&EbsStatistics>) -> String {
    let (Some(from), Some(to)) = (from, to) else {
        return "volume=unread".to_owned();
    };
    let of = |read: fn(&EbsStatistics) -> u64| read(to).saturating_sub(read(from));
    format!(
        "write_ops={} write_bytes={} read_ops={} read_bytes={} volume_iops_us={} volume_tp_us={} instance_iops_us={} instance_tp_us={} queue={}",
        of(|page| page.write_ops),
        of(|page| page.write_bytes),
        of(|page| page.read_ops),
        of(|page| page.read_bytes),
        of(|page| page.volume_exceeded_iops_us),
        of(|page| page.volume_exceeded_throughput_us),
        of(|page| page.instance_exceeded_iops_us),
        of(|page| page.instance_exceeded_throughput_us),
        to.queue_length,
    )
}

/// The volume's domain at this moment, in units of 4 KiB.
pub(super) fn domain_line(storage: &Storage<TestPlatform>) -> String {
    storage.domain_report().map_or_else(
        || "domain=unread".to_owned(),
        |domain| {
            format!(
                "members={} free={} placeable={} longest={} kept={} flying={} retired={} low={} free_slots={}",
                domain.members,
                domain.free_units,
                domain.placeable_units,
                domain.longest_run,
                domain.kept_run,
                domain.in_flight_units,
                domain.retired_units,
                domain.low_units,
                domain.free_slots,
            )
        },
    )
}

/// The claims between two readings. `runs` counts the runs of extents that each start where the last claim ended, `near8` and `near64` those where an extent joins its neighbours among the last 8 or 64 claims.
pub(super) fn placed_line(from: Placed, to: Placed) -> String {
    format!(
        "extents={} units={} runs={} near8={} near64={}",
        to.extents - from.extents,
        to.units - from.units,
        to.runs - from.runs,
        to.near[0].saturating_sub(from.near[0]),
        to.near[1].saturating_sub(from.near[1]),
    )
}

/// A count for each microsecond below 64 and 64 counts an octave above.
struct Hist {
    counts: Vec<u32>,
    held: u64,
    most: u64,
}

impl Hist {
    fn new() -> Self {
        Self {
            counts: vec![0; PLACES],
            held: 0,
            most: 0,
        }
    }

    fn add(&mut self, us: u64) {
        let place = match us {
            0..64 => us as usize,
            _ => {
                let above = us.ilog2() as usize - 6;
                above * 64 + (us >> above) as usize
            }
        };
        self.counts[place.min(PLACES - 1)] += 1;
        self.held += 1;
        self.most = self.most.max(us);
    }

    /// The upper edge of the place that holds the share `share` of the counts.
    fn at(&self, share: f64) -> u64 {
        let wanted = ((self.held as f64 * share) as u64).min(self.held.saturating_sub(1));
        let mut seen = 0;
        for (place, &count) in self.counts.iter().enumerate() {
            seen += u64::from(count);
            if count > 0 && seen > wanted {
                return match place {
                    0..64 => place as u64,
                    _ => {
                        let above = place / 64 - 1;
                        ((((place % 64 + 64 + 1) as u64) << above) - 1).min(self.most)
                    }
                };
            }
        }
        0
    }

    fn line(&self, name: &str) -> String {
        format!(
            "{name}_p50={} {name}_p90={} {name}_p99={} {name}_most={}",
            self.at(0.5),
            self.at(0.9),
            self.at(0.99),
            self.most
        )
    }

    fn clear(&mut self) {
        self.counts.fill(0);
        (self.held, self.most) = (0, 0);
    }
}

struct Bucket {
    /// Hit, miss, acked, refused, error and mismatched.
    ends: [u64; 6],
    hit_bytes: u64,
    fill_bytes: u64,
    get: Hist,
    fill: Hist,
}

impl Bucket {
    fn new() -> Self {
        Self {
            ends: [0; 6],
            hit_bytes: 0,
            fill_bytes: 0,
            get: Hist::new(),
            fill: Hist::new(),
        }
    }

    fn take(&mut self, sample: &Sample) {
        let us = sample.end_us.saturating_sub(sample.start_us);
        let at = match sample.outcome {
            Outcome::Hit => {
                self.hit_bytes += sample.bytes;
                self.get.add(us);
                0
            }
            Outcome::Miss => 1,
            Outcome::Acked => {
                self.fill_bytes += sample.bytes;
                self.fill.add(us);
                2
            }
            Outcome::Refused => 3,
            Outcome::Error => 4,
            Outcome::Mismatched => 5,
        };
        self.ends[at] += 1;
    }

    fn clear(&mut self) {
        (self.ends, self.hit_bytes, self.fill_bytes) = ([0; 6], 0, 0);
        self.get.clear();
        self.fill.clear();
    }

    fn line(&self) -> String {
        let [hits, misses, acked, refused, errors, mismatched] = self.ends;
        format!(
            "hits={hits} misses={misses} fills={acked} refused={refused} errors={errors} mismatched={mismatched} hit_bytes={} fill_bytes={} {} {}",
            self.hit_bytes,
            self.fill_bytes,
            self.get.line("get"),
            self.fill.line("fill")
        )
    }
}

/// Evicted objects, their units, and the headroom stages that read the domain short.
fn totals(storage: &Storage<TestPlatform>) -> [u64; 3] {
    let totals = storage.maintain_totals();
    [totals.evicted, totals.evicted_units, totals.short_stages]
}

pub(super) struct Seconds<'s, 'n> {
    phase: &'static str,
    storage: &'s Storage<TestPlatform>,
    begin_us: u64,
    at: u64,
    now: Bucket,
    whole: Bucket,
    evicted: [u64; 3],
    first: [u64; 3],
    placed: Placed,
    placed_first: Placed,
    page: Option<EbsStatistics>,
    /// The keys whose fills were acknowledged, in that order.
    newest: &'n mut Vec<u64>,
    /// The key behind the largest one filled.
    pub(super) fresh: u64,
    text: String,
}

impl<'s, 'n> Seconds<'s, 'n> {
    pub(super) fn new(
        phase: &'static str,
        storage: &'s Storage<TestPlatform>,
        begin_us: u64,
        page: Option<EbsStatistics>,
        newest: &'n mut Vec<u64>,
    ) -> Self {
        let (evicted, placed) = (totals(storage), placed_so_far());
        if let Some(handle) = handle() {
            handle.request();
        }
        Self {
            phase,
            storage,
            begin_us,
            at: 0,
            now: Bucket::new(),
            whole: Bucket::new(),
            evicted,
            first: evicted,
            placed,
            placed_first: placed,
            page,
            newest,
            fresh: 0,
            text: String::new(),
        }
    }

    pub(super) fn take(&mut self, sample: &Sample) -> Result<(), Cut> {
        let second = sample.end_us.saturating_sub(self.begin_us) / 1_000_000;
        if second > self.at {
            self.close();
            self.at = second;
        }
        if sample.op == Op::Fill {
            self.fresh = self.fresh.max(sample.key + 1);
            if sample.outcome == Outcome::Acked {
                self.newest.push(sample.key);
            }
        }
        self.now.take(sample);
        self.whole.take(sample);
        Ok(())
    }

    /// The volume's counters on this line are those of the page that the last second asked for, so they stand one second behind the rest.
    fn close(&mut self) {
        let (now, placed) = (totals(self.storage), placed_so_far());
        let [evicted, units, short]: [u64; 3] =
            std::array::from_fn(|at| now[at] - self.evicted[at]);
        let last = self.page;
        let page = handle().and_then(|handle| {
            let read = handle.latest().and_then(|reading| reading.outcome.ok());
            handle.request();
            read
        });
        let _ = writeln!(
            self.text,
            "SECOND phase={} at={} evicted={evicted} evicted_units={units} short={short} {} {} {} {}",
            self.phase,
            self.at,
            self.now.line(),
            placed_line(self.placed, placed),
            volume_line(last.as_ref(), page.as_ref()),
            domain_line(self.storage),
        );
        self.page = page.or(last);
        (self.evicted, self.placed) = (now, placed);
        self.now.clear();
    }

    /// The lines of the seconds, and behind them the line of the phase.
    pub(super) fn ended(mut self, end_us: u64) -> String {
        self.close();
        let now = totals(self.storage);
        let [evicted, units, short]: [u64; 3] = std::array::from_fn(|at| now[at] - self.first[at]);
        let _ = write!(
            self.text,
            "STREAM phase={} span_us={} evicted={evicted} evicted_units={units} short={short} {} {} {}",
            self.phase,
            end_us.saturating_sub(self.begin_us),
            self.whole.line(),
            placed_line(self.placed_first, placed_so_far()),
            domain_line(self.storage),
        );
        self.text
    }
}
