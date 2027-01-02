//! The zone loop's three sources as one value, the two report sources a build of the service runs with, and the
//! tally of a tick's failed reads.
//!
//! [`NoReports`] answers `Unreachable` for every host, the source of a shipped build (LAB-SOURCE of
//! [`run`](crate::run)): each host the directory lists as active or draining reads `Unknown`, which no rule reads
//! as lost, a retired host reads `Lost` from its retirement alone, and the report source reads complete only when
//! the directory lists no host in the reconciler's zone.
//!
//! The source of a lab build is `StoreReports` of `kestrike::failover::store_reports`, which reads each host's
//! report record of the zone's store and answers by the contract of `ReportSource::latest` (ANSWER-PER-HOST and
//! RECORD-AS-READ there). Its reads go out through the exchange that the run's store client sends through
//! ([`Shared`]), so the service keeps one store client, and the service counts them ([`Counted`]): each call in
//! the tick's store time, reads and calls, and each read that failed under [`REPORTS`] with its key and its fault
//! (READ-FAULT).
//!
//! READ-FAULT: [`Failures`] holds, for one tick, each source whose reads failed, with its first failed read in words
//! and the count of them. [`Noted`] counts each failed read of the store exchange with the read's key and the fault
//! the exchange returned, and [`Sources`] counts each failed zone listing with the failure the listing names
//! ([`Refused`]). Both return the call's result as they got it, so the loop reads `Unavailable` and `Unlisted` under
//! the same rules with the tally as without it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::{fmt, io};

use kestrike::failover::attachments::Unlisted;
use kestrike::failover::records::{Host, Namespace, VolumeId};
use kestrike::failover::standbys::Zone;
use kestrike::failover::store_reports::Noting;
use kestrike::failover::zone_loop::evidence::Instance;
use kestrike::failover::zone_loop::sources::{
    InstanceSource, ListedVolume, ReportSource, Unreachable, VolumeSource,
};
use kestrike::storage::store::dynamo::{Exchange, Fault};
use kestrike::storage::store::{
    Ask, CallTimes, Item, Key, Pace, Version, Watermark, WatermarkLog, Write,
};

/// The report source that answers `Unreachable` for every host.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoReports;

impl ReportSource for NoReports {
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>> {
        hosts.iter().map(|_| Err(Unreachable)).collect()
    }
}

/// The name the tally counts the failed reads of the hosts' report records under.
pub const REPORTS: &str = "reports";

/// One store exchange behind a handle that two holders send through, the run's store client and its report
/// source, so both use one connection pool, one set of credentials and one deadline for each request. The run is
/// one thread and no call of the exchange starts another, so a call never finds the exchange borrowed.
pub struct Shared<X>(Rc<RefCell<X>>);

impl<X> Shared<X> {
    pub fn new(exchange: X) -> Self {
        Self(Rc::new(RefCell::new(exchange)))
    }
}

impl<X> Clone for Shared<X> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<X: Exchange> Exchange for Shared<X> {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        self.0.borrow_mut().get(key)
    }

    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
        self.0.borrow_mut().get_all(keys)
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        self.0.borrow_mut().write(key, write)
    }

    fn write_all(&mut self, writes: &[(String, &Write)]) -> Vec<Result<Version, Fault>> {
        self.0.borrow_mut().write_all(writes)
    }

    fn write_asked(
        &mut self,
        writes: &[(String, &Write)],
        ask: Ask,
    ) -> (Vec<Result<Version, Fault>>, Pace) {
        self.0.borrow_mut().write_asked(writes, ask)
    }

    fn request_us(&self) -> Option<u64> {
        self.0.borrow().request_us()
    }

    fn call_times(&self) -> Option<CallTimes> {
        self.0.borrow().call_times()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.0.borrow_mut().pause(us)
    }

    fn at_once(&self) -> usize {
        self.0.borrow().at_once()
    }

    fn call_bytes(&self) -> usize {
        self.0.borrow().call_bytes()
    }

    fn limit(&self, key: &str) -> usize {
        self.0.borrow().limit(key)
    }

    fn namespace(&self) -> Namespace {
        self.0.borrow().namespace()
    }
}

/// What the service counts of the reads of its report source (`StoreReports` of
/// `kestrike::failover::store_reports`): each call in the tick's store time, reads and calls, and each failed
/// read under [`REPORTS`] with its key and its fault (READ-FAULT).
pub struct Counted<C> {
    failures: Failures,
    marks: Rc<Marks<C>>,
}

impl<C> Counted<C> {
    pub fn new(failures: &Failures, marks: &Rc<Marks<C>>) -> Self {
        Self {
            failures: failures.clone(),
            marks: Rc::clone(marks),
        }
    }
}

impl<C: FnMut() -> io::Result<u64>> Noting for Counted<C> {
    fn called(&mut self, reads: u64) {
        let _ = self
            .marks
            .read(|spans, took_us| spans.store(took_us, reads));
    }

    fn failed(&mut self, key: &str, fault: &Fault) {
        let fault = word(fault);
        let first = format!("GetItem of {} returned {fault}", key.escape_debug());
        self.failures.note(REPORTS, first, &fault);
    }
}

/// A zone listing that names the first failure of its latest read.
pub trait Refused {
    /// The first failure of the latest read, in words, where that read returned `Unlisted` and the listing kept
    /// one; `None` for a read that listed the zone.
    fn refused(&self) -> Option<String>;
}

/// The name the tally counts the store's failed reads under. With `instances` and `volumes` it is a word of the
/// status line's `complete=`.
pub const STORE: &str = "store";

/// One source's failed reads of one tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    pub source: &'static str,
    /// The source's first failed read of the tick, in words.
    pub first: String,
    /// The number of the source's reads that failed in the tick.
    pub count: usize,
    /// The fault that every failed read of the source returned in the tick, `None` where two of them differ.
    pub fault: Option<String>,
    /// The source's first failed read of the tick whose fault differs from that of `first`, in words.
    pub other: Option<String>,
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.source, self.first)?;
        if self.count > 1 {
            let count = self.count;
            write!(f, "; {count} reads of this source failed in the tick")?;
        }
        match &self.other {
            Some(other) => write!(f, "; the first with another fault: {other}"),
            None => Ok(()),
        }
    }
}

/// The failed reads since the last [`Failures::take`], one [`Failed`] a source in the order of their first
/// failures. Clones share one tally, so the run takes what the store exchange and the zone listings counted.
#[derive(Debug, Clone, Default)]
pub struct Failures(Rc<RefCell<Vec<Failed>>>);

impl Failures {
    /// Counts one failed read of `source` that returned `fault`, and keeps `first` where the read is the source's
    /// first since the last [`Failures::take`].
    fn note(&self, source: &'static str, first: String, fault: &str) {
        let mut tally = self.0.borrow_mut();
        match tally.iter_mut().find(|failed| failed.source == source) {
            Some(failed) => {
                failed.count = failed.count.saturating_add(1);
                if failed.fault.as_deref() != Some(fault) {
                    failed.fault = None;
                    failed.other.get_or_insert(first);
                }
            }
            None => tally.push(Failed {
                source,
                first,
                count: 1,
                fault: Some(fault.to_owned()),
                other: None,
            }),
        }
    }

    /// Counts a zone listing of `source` that returned `Unlisted`, with the failure the listing names.
    fn unlisted(&self, source: &'static str, refused: Option<String>) {
        let first = refused.unwrap_or_else(|| "the listing failed and names no cause".to_owned());
        self.note(source, first.clone(), &first);
    }

    /// Empties the tally and returns what it held.
    pub fn take(&self) -> Vec<Failed> {
        std::mem::take(&mut *self.0.borrow_mut())
    }
}

/// The run's clock with the longest time between two of its readings since the last [`Marks::take`]. The run
/// and the sources it reads through share one, so they mark one tick's progress.
pub struct Marks<C>(RefCell<Readings<C>>, Cell<Spans>);

struct Readings<C> {
    clock: C,
    last: Option<u64>,
    began: Option<u64>,
    longest: Result<u64, String>,
}

/// [`Spans`] attributes the interval between successive loop-clock readings to the source that ends the interval.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spans {
    pub instances_us: u64,
    pub volumes_us: u64,
    pub store_us: u64,
    pub store_reads: u64,
    pub store_calls: u64,
    pub watermark_us: u64,
    pub watermark_raises: u64,
}

impl Spans {
    fn instances(&mut self, took_us: u64) {
        self.instances_us = self.instances_us.saturating_add(took_us);
    }

    fn volumes(&mut self, took_us: u64) {
        self.volumes_us = self.volumes_us.saturating_add(took_us);
    }

    fn store(&mut self, took_us: u64, reads: u64) {
        self.store_us = self.store_us.saturating_add(took_us);
        self.store_reads = self.store_reads.saturating_add(reads);
        self.store_calls = self.store_calls.saturating_add(1);
    }

    fn watermark(&mut self, took_us: u64) {
        self.watermark_us = self.watermark_us.saturating_add(took_us);
        self.watermark_raises = self.watermark_raises.saturating_add(1);
    }
}

impl<C: FnMut() -> io::Result<u64>> Marks<C> {
    pub fn new(clock: C) -> Rc<Self> {
        let readings = Readings {
            clock,
            last: None,
            began: None,
            longest: Ok(0),
        };
        Rc::new(Self(RefCell::new(readings), Cell::default()))
    }

    pub fn mark(&self) -> io::Result<u64> {
        let readings = &mut *self.0.borrow_mut();
        let now = match (readings.clock)() {
            Ok(now) => now,
            Err(error) => {
                if readings.longest.is_ok() {
                    readings.longest = Err(error.to_string());
                }
                return Err(error);
            }
        };
        if let (Some(last), Ok(longest)) = (readings.last.replace(now), &mut readings.longest) {
            *longest = (*longest).max(now.saturating_sub(last));
        }
        Ok(now)
    }

    fn read(&self, add: impl FnOnce(&mut Spans, u64)) -> io::Result<u64> {
        let before = self.0.borrow().last;
        let now = self.mark()?;
        let mut spans = self.1.get();
        add(
            &mut spans,
            before.map_or(0, |before| now.saturating_sub(before)),
        );
        self.1.set(spans);
        Ok(now)
    }

    /// Each call returns and resets the per-source time totals and the store read count.
    pub fn spans(&self) -> Spans {
        self.1.take()
    }

    /// The longest time between two readings since the last call.
    ///
    /// # Errors
    ///
    /// `take` returns the error text from the first failed clock reading since the previous `take`.
    pub fn take(&self) -> Result<u64, String> {
        let readings = &mut *self.0.borrow_mut();
        readings.began = readings.last;
        std::mem::replace(&mut readings.longest, Ok(0))
    }

    pub fn spent(&self) -> Option<u64> {
        let readings = &mut *self.0.borrow_mut();
        let began = readings.began?;
        let now = (readings.clock)().ok()?;
        Some(now.saturating_sub(began))
    }

    pub fn late(&self, bound_us: u64) -> bool {
        match &self.0.borrow().longest {
            Ok(longest) => *longest > bound_us,
            Err(_) => true,
        }
    }
}

/// The wrapper returns the underlying exchange's result and records each failed read under [`STORE`] in the run's
/// [`Failures`].
pub struct Noted<X, C> {
    exchange: X,
    failures: Failures,
    marks: Rc<Marks<C>>,
}

impl<X, C> Noted<X, C> {
    /// `exchange`, with its failed reads counted into `failures`.
    pub fn new(exchange: X, failures: &Failures, marks: &Rc<Marks<C>>) -> Self {
        Self {
            exchange,
            failures: failures.clone(),
            marks: Rc::clone(marks),
        }
    }
}

/// `fault` in one word: the store's error code behind its `#` namespace, `Transport` or `Unsent`. A character of
/// a code outside visible ASCII prints escaped, so the word stays on one line.
fn word(fault: &Fault) -> String {
    match fault {
        Fault::Error(code) => {
            let bare = code
                .rsplit_once('#')
                .map_or(code.as_str(), |(_, bare)| bare);
            // The `#` prefix distinguishes store codes named `Transport` or `Unsent` from the exchange faults of
            // the same names.
            let mark = match bare {
                "Transport" | "Unsent" => "#",
                _ => "",
            };
            format!("{mark}{}", bare.escape_debug())
        }
        Fault::Transport => "Transport".to_owned(),
        Fault::Unsent => "Unsent".to_owned(),
    }
}

impl<X, C> Noted<X, C> {
    fn note(&self, key: &str, item: &Result<Option<Item>, Fault>) {
        if let Err(fault) = item {
            let fault = word(fault);
            let first = format!("GetItem of {} returned {fault}", key.escape_debug());
            self.failures.note(STORE, first, &fault);
        }
    }
}

impl<X: Exchange, C: FnMut() -> io::Result<u64>> Exchange for Noted<X, C> {
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault> {
        let item = self.exchange.get(key);
        let _ = self.marks.read(|spans, took_us| spans.store(took_us, 1));
        self.note(key, &item);
        item
    }

    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
        let items = self.exchange.get_all(keys);
        let reads = u64::try_from(keys.len()).unwrap_or(u64::MAX);
        let _ = self
            .marks
            .read(|spans, took_us| spans.store(took_us, reads));
        for (key, item) in keys.iter().zip(&items) {
            self.note(key, item);
        }
        items
    }

    fn at_once(&self) -> usize {
        self.exchange.at_once()
    }

    fn call_bytes(&self) -> usize {
        self.exchange.call_bytes()
    }

    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault> {
        self.exchange.write(key, write)
    }

    fn write_all(&mut self, writes: &[(String, &Write)]) -> Vec<Result<Version, Fault>> {
        self.exchange.write_all(writes)
    }

    fn write_asked(
        &mut self,
        writes: &[(String, &Write)],
        _ask: Ask,
    ) -> (Vec<Result<Version, Fault>>, Pace) {
        (self.write_all(writes), Pace::Slow)
    }

    fn call_times(&self) -> Option<CallTimes> {
        self.exchange.call_times()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.exchange.pause(us)
    }

    fn limit(&self, key: &str) -> usize {
        self.exchange.limit(key)
    }

    fn namespace(&self) -> Namespace {
        self.exchange.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.exchange.request_us()
    }
}

pub struct Timed<L, C> {
    log: L,
    marks: Rc<Marks<C>>,
}

impl<L, C> Timed<L, C> {
    pub fn new(log: L, marks: &Rc<Marks<C>>) -> Self {
        Self {
            log,
            marks: Rc::clone(marks),
        }
    }
}

impl<L: WatermarkLog, C: FnMut() -> io::Result<u64>> WatermarkLog for Timed<L, C> {
    fn load(&self) -> io::Result<Watermark> {
        self.log.load()
    }

    fn record(&mut self, mark: &Watermark) -> io::Result<()> {
        let recorded = self.log.record(mark);
        let _ = self.marks.read(Spans::watermark);
        recorded
    }

    fn raise(&mut self, mark: &Watermark, keys: &[Key]) -> io::Result<()> {
        let raised = self.log.raise(mark, keys);
        let _ = self.marks.read(Spans::watermark);
        raised
    }

    fn reload(&mut self) -> io::Result<Watermark> {
        self.log.reload()
    }
}

/// The report, instance and volume sources one zone loop reads; each trait call goes to its own field, a zone
/// listing that returns `Unlisted` is counted into `failures`, and each answered or failed zone listing is marked.
pub struct Sources<R, I, V, C> {
    pub reports: R,
    pub instances: I,
    pub volumes: V,
    pub failures: Failures,
    pub marks: Rc<Marks<C>>,
    /// A zone listing is late when the longest gap between `marks` readings since the last [`Marks::take`] exceeds
    /// `late_us` microseconds.
    pub late_us: u64,
}

impl<R: ReportSource, I, V, C> ReportSource for Sources<R, I, V, C> {
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>> {
        self.reports.latest(hosts)
    }
}

impl<R, I, V, C> InstanceSource for Sources<R, I, V, C>
where
    I: InstanceSource + Refused,
    C: FnMut() -> io::Result<u64>,
{
    fn instances(&mut self, zone: Zone) -> Result<Vec<Instance>, Unlisted> {
        let listed = self.instances.instances(zone);
        let _ = self.marks.read(Spans::instances);
        if listed.is_err() {
            (self.failures).unlisted("instances", self.instances.refused());
        }
        listed
    }

    fn late(&mut self) -> bool {
        self.marks.late(self.late_us)
    }
}

impl<R, I, V, C> VolumeSource for Sources<R, I, V, C>
where
    V: VolumeSource + Refused,
    C: FnMut() -> io::Result<u64>,
{
    fn volumes(&mut self, zone: Zone) -> Result<Vec<ListedVolume>, Unlisted> {
        let listed = self.volumes.volumes(zone);
        let _ = self.marks.read(Spans::volumes);
        if listed.is_err() {
            self.failures.unlisted("volumes", self.volumes.refused());
        }
        listed
    }

    fn sighted(&mut self) -> Vec<(VolumeId, Vec<String>)> {
        self.volumes.sighted()
    }

    fn late(&mut self) -> bool {
        self.marks.late(self.late_us)
    }

    fn spent_us(&mut self) -> Option<u64> {
        self.marks.spent()
    }
}

#[cfg(test)]
#[path = "sources_tests.rs"]
mod tests;
