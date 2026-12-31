//! The EBS statistics log page, its parser, and the handle that asks the SPDK driver for it.
//!
//! - The page is log page [`LOG_PAGE`], [`PAGE_LEN`] little-endian bytes that open with the EBS magic; its counters accumulate, and `queue_length` reports the current queue length.
//! - [`parse`] reads the page's fixed offsets and refuses a page whose magic differs or whose histogram names more than [`HISTOGRAM_BINS`] bins.
//! - [`StatisticsHandle::request`] sets a flag that a running driver's service call reads once no log-page command is outstanding; that call submits the command or publishes SPDK's refusal, the service call during which the command's callback runs publishes the reading, and every native call runs on the driver's thread.
//! - A stopping or gone driver publishes [`StatisticsFailure::DeviceGone`] at its next service call for the command outstanding or the request pending at that call. A quiesce returning `Stopped` publishes `DeviceGone` at once, and later requests publish it inside [`StatisticsHandle::request`].
//! - Each request holds a [`StatisticsReceipt`], its place in the order of the requests made. The driver publishes each outcome with the receipt of the consumption it answers, and [`StatisticsHandle::ended`] reads whether a request has ended: by its page command's completion, by a submit SPDK refused, by the driver's abandoning the command or by the stop. Requests end in the order of their receipts, and `ended <= asked` holds under the `latest` mutex, which also holds every write of the request flag. A reading's `sequence` orders the publications and names no request.
//! - Behind the published outcome of a page request the driver reads the Changed Namespace List by a request of its own: behind a page command that ended, whatever the command's outcome, and on an instance's own drive with no page command ahead of it. It skips that read where it left running by then, at a loss, and once the device refused the list; the read's submit can be refused, which states no read and turns the driver gone only where the refusal says so, and the read's completion can be taken inside the call that submitted it. [`StatisticsHandle::listing`] reads whether that read stands outstanding: the driver states it where it submitted the read and clears it where a service call took the read's outcome. A read the driver abandons when it leaves running stays stated, since no service call takes it.
//! - The member that states a list read, its two writes in the driver and its reader compile in every build, as the driver does. The driver writes the member only on the path of a request for the statistics page, which a serving owner makes about once a second, where a list read it took takes the `latest` mutex once more. The member is read on the servicing thread behind its service call and is no barrier for another thread.

use std::sync::Arc;
#[cfg(not(all(test, loom)))]
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;
#[cfg(not(all(test, loom)))]
use std::sync::{Mutex, MutexGuard};

#[cfg(all(test, loom))]
use loom::sync::MutexGuard;
#[cfg(all(test, loom))]
use statistics_model::{Flag as AtomicBool, Lock as Mutex};

#[cfg(all(test, loom))]
mod statistics_model;

pub(super) const LOG_PAGE: u8 = 0xD0;
pub(super) const PAGE_LEN: usize = 4096;
const MAGIC: u32 = 0x3C23_B510;
const INSTANCE_STORE_MAGIC: u32 = 0xEC2C_0D7E;
pub(super) const INSTANCE_STORE_PAGE: StatisticsFailure =
    StatisticsFailure::Parse(StatisticsError::Magic(INSTANCE_STORE_MAGIC));
pub const HISTOGRAM_BINS: usize = 64;
const READ_HISTOGRAM_AT: usize = 512;
const BIN_LEN: usize = 24;
const WRITE_HISTOGRAM_AT: usize = READ_HISTOGRAM_AT + 8 + HISTOGRAM_BINS * BIN_LEN;

/// Operations whose latency fell between `lower_us` and `upper_us`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LatencyBin {
    pub lower_us: u64,
    pub upper_us: u64,
    pub count: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LatencyHistogram {
    bins: [LatencyBin; HISTOGRAM_BINS],
    len: usize,
}

impl LatencyHistogram {
    /// The bins the device filled, in page order.
    pub fn bins(&self) -> &[LatencyBin] {
        &self.bins[..self.len]
    }
}

/// The counters of one page; each `_us` field counts microseconds, and the `exceeded` fields count the time the volume's or the instance's EBS limit held I/O back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EbsStatistics {
    pub read_ops: u64,
    pub write_ops: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub read_time_us: u64,
    pub write_time_us: u64,
    pub volume_exceeded_iops_us: u64,
    pub volume_exceeded_throughput_us: u64,
    pub instance_exceeded_iops_us: u64,
    pub instance_exceeded_throughput_us: u64,
    pub queue_length: u64,
    pub read_latency: LatencyHistogram,
    pub write_latency: LatencyHistogram,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatisticsError {
    /// The page opens with this value in place of the EBS magic.
    Magic(u32),
    /// A histogram names this many bins, above `HISTOGRAM_BINS`.
    Bins(u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatisticsFailure {
    /// SPDK refused the command with this return code.
    Refused(i32),
    /// The command completed with this raw NVMe status word.
    Status(u16),
    Parse(StatisticsError),
    DeviceGone(Option<i32>),
}

/// One published reading; `sequence` counts the driver's published readings, the first one 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub sequence: u64,
    pub outcome: Result<EbsStatistics, StatisticsFailure>,
}

fn u32_at(page: &[u8; PAGE_LEN], at: usize) -> u32 {
    let mut word = [0; 4];
    word.copy_from_slice(&page[at..at + 4]);
    u32::from_le_bytes(word)
}

fn u64_at(page: &[u8; PAGE_LEN], at: usize) -> u64 {
    let mut word = [0; 8];
    word.copy_from_slice(&page[at..at + 8]);
    u64::from_le_bytes(word)
}

fn histogram(page: &[u8; PAGE_LEN], at: usize) -> Result<LatencyHistogram, StatisticsError> {
    let count = u64_at(page, at);
    let len = usize::try_from(count)
        .ok()
        .filter(|&len| len <= HISTOGRAM_BINS)
        .ok_or(StatisticsError::Bins(count))?;
    let mut bins = [LatencyBin::default(); HISTOGRAM_BINS];
    for (index, bin) in bins.iter_mut().enumerate().take(len) {
        let base = at + 8 + index * BIN_LEN;
        *bin = LatencyBin {
            lower_us: u64_at(page, base),
            upper_us: u64_at(page, base + 8),
            count: u32_at(page, base + 16),
        };
    }
    Ok(LatencyHistogram { bins, len })
}

/// Parses one EBS statistics page.
///
/// # Errors
///
/// `Magic` when the page's first word is not the EBS magic, then `Bins` for the read histogram, then for the write histogram.
pub fn parse(page: &[u8; PAGE_LEN]) -> Result<EbsStatistics, StatisticsError> {
    let magic = u32_at(page, 0);
    if magic != MAGIC {
        return Err(StatisticsError::Magic(magic));
    }
    let field = |index: usize| u64_at(page, 8 + 8 * index);
    Ok(EbsStatistics {
        read_ops: field(0),
        write_ops: field(1),
        read_bytes: field(2),
        write_bytes: field(3),
        read_time_us: field(4),
        write_time_us: field(5),
        volume_exceeded_iops_us: field(6),
        volume_exceeded_throughput_us: field(7),
        instance_exceeded_iops_us: field(8),
        instance_exceeded_throughput_us: field(9),
        queue_length: field(10),
        read_latency: histogram(page, READ_HISTOGRAM_AT)?,
        write_latency: histogram(page, WRITE_HISTOGRAM_AT)?,
    })
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceNotes {
    /// The device returned `INSTANCE_STORE_MAGIC` in the statistics page's magic field.
    pub instance_store: bool,
    /// The raw NVMe status word with which the controller refused the Changed Namespace List.
    pub list_refused: Option<u16>,
    pub grown: Option<Grown>,
}

impl DeviceNotes {
    pub fn since(&self, told: &Self) -> impl Iterator<Item = String> {
        let instance = (self.instance_store && !told.instance_store).then(|| {
            "the device answers the statistics page as an instance's own drive: this owner reports no counts of \
             its volume and asks for its list of changed namespaces alone"
                .to_owned()
        });
        let refused = self
            .list_refused
            .filter(|_| self.list_refused != told.list_refused);
        let grown = self.grown.filter(|_| self.grown != told.grown);
        let refused = refused.map(|status| {
            format!(
                "the device refused its list of changed namespaces, log page 04h, with status {status:#06x}: this \
                 attach asks for that page no more and serves on"
            )
        });
        instance
            .into_iter()
            .chain(refused)
            .chain(grown.map(|grown| grown.to_string()))
    }
}

/// The namespace's capacity in bytes at the attach and at the latest admin poll.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grown {
    pub bound: u64,
    pub now: u64,
}

impl std::fmt::Display for Grown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self { bound, now } = self;
        write!(
            f,
            "the volume grew from {bound} to {now} bytes behind its bind (volume-grown): this owner serves on over \
             the first {bound} bytes and holds its planned restarts; every next start is refused with \
             SpdkAttachError::Geometry until a release and a new bind on each host that attaches the volume: plan \
             them by step 3 of RB-bind-volume"
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EbsCounters {
    pub sequence: u64,
    pub read_ops: u64,
    pub write_ops: u64,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub read_time_us: u64,
    pub write_time_us: u64,
    pub volume_exceeded_iops_us: u64,
    pub volume_exceeded_throughput_us: u64,
    pub instance_exceeded_iops_us: u64,
    pub instance_exceeded_throughput_us: u64,
    pub queue_length: u64,
}

impl EbsCounters {
    pub(crate) fn of(reading: &Reading) -> Option<Self> {
        let page = reading.outcome.as_ref().ok()?;
        Some(Self {
            sequence: reading.sequence,
            read_ops: page.read_ops,
            write_ops: page.write_ops,
            read_bytes: page.read_bytes,
            write_bytes: page.write_bytes,
            read_time_us: page.read_time_us,
            write_time_us: page.write_time_us,
            volume_exceeded_iops_us: page.volume_exceeded_iops_us,
            volume_exceeded_throughput_us: page.volume_exceeded_throughput_us,
            instance_exceeded_iops_us: page.instance_exceeded_iops_us,
            instance_exceeded_throughput_us: page.instance_exceeded_throughput_us,
            queue_length: page.queue_length,
        })
    }
}

/// The request flag, the receipts of the requests made and the latest reading, shared by the driver and its handles.
#[derive(Debug, Default)]
pub(super) struct Shared {
    requested: AtomicBool,
    latest: Mutex<Published>,
}

/// The receipt of one request: its place in the order of the requests made through one driver's handles, the first one 1.
/// The driver ends requests in that order, so the receipt a consumption returns, the latest request's, stands for every request the consumption answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StatisticsReceipt(u64);

#[derive(Debug, Default)]
struct Published {
    reading: Option<Reading>,
    notes: DeviceNotes,
    /// When set, [`StatisticsHandle::request`] publishes `DeviceGone` for its own receipt and sets no flag.
    stopped: bool,
    /// The requests made. A request's receipt is this count behind the request's own increment.
    asked: u64,
    /// Every request up to this receipt has ended: the outcome of the consumption that took it is published.
    ended: u64,
    /// Whether the driver's own read of the Changed Namespace List stands outstanding, as [`Shared::list`] states it.
    listing: bool,
}

impl Published {
    /// Publishes `outcome` under the next number and ends every request up to `answered`.
    fn push(
        &mut self,
        answered: StatisticsReceipt,
        outcome: Result<EbsStatistics, StatisticsFailure>,
    ) {
        let sequence = self.reading.map_or(1, |reading| reading.sequence + 1);
        self.reading = Some(Reading { sequence, outcome });
        self.ended = self.ended.max(answered.0);
    }

    /// Consumes the request flag and, where it stood, returns the receipt of the latest request made: the consumption answers every request up to it.
    /// A request counts itself and sets the flag in one hold of the mutex, and this swap runs under the mutex, so the flag stands exactly while a counted request waits unconsumed.
    fn consume(&self, requested: &AtomicBool) -> Option<StatisticsReceipt> {
        requested
            .swap(false, Ordering::Relaxed)
            .then_some(StatisticsReceipt(self.asked))
    }
}

impl Shared {
    fn latest(&self) -> MutexGuard<'_, Published> {
        self.latest
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Consumes the pending requests and returns the receipt their outcome is published with, the latest request's. A call with no request pending costs one relaxed load, because the mutex is taken only after the load saw the flag set.
    /// The consumption answers only where its swap under the `latest` mutex returned the flag set, whatever the relaxed load read ahead of it, and it returns the count of requests at that swap. The mutex orders every count, flag write and publication, so relaxed ordering suffices for `requested`.
    pub(super) fn take_request(&self) -> Option<StatisticsReceipt> {
        if !self.requested.load(Ordering::Relaxed) {
            return None;
        }
        self.latest().consume(&self.requested)
    }

    /// Publishes the outcome of the consumption that returned `answered` under the next number, and ends every request up to that receipt.
    /// One number states every ended request only while requests end in the order of their receipts. The driver holds one consumption's receipt at a time and publishes with it, or with a later consumption's where it abandons a command with requests coalesced behind it, so a publication's receipt never stands below one published before it. Behind the stop the driver consumes nothing, and each request publishes with its own receipt in the hold that counts it.
    pub(super) fn publish(
        &self,
        answered: StatisticsReceipt,
        outcome: Result<EbsStatistics, StatisticsFailure>,
    ) {
        self.latest().push(answered, outcome);
    }

    pub(super) fn note(&self, notes: DeviceNotes) {
        self.latest().notes = notes;
    }

    /// States whether the driver's own read of the Changed Namespace List stands outstanding: `true` where the driver submitted it, `false` where a service call took its outcome.
    pub(super) fn list(&self, outstanding: bool) {
        self.latest().listing = outstanding;
    }

    /// Sets the stop mark and publishes `DeviceGone` for a pending request.
    /// The mark and the consumption stand in one hold of the `latest` mutex, and [`StatisticsHandle::request`] decides in one hold, so a request either sets its flag ahead of this call, which consumes it, or finds the mark and answers itself: no request stands flagged behind the stop.
    pub(super) fn stop(&self) {
        let mut latest = self.latest();
        latest.stopped = true;
        if let Some(answered) = latest.consume(&self.requested) {
            latest.push(answered, Err(StatisticsFailure::DeviceGone(None)));
        }
    }
}

/// A `Send` and `Sync` handle to one driver's statistics: any thread may request a reading and read the latest one.
#[derive(Debug, Clone)]
pub struct StatisticsHandle(pub(super) Arc<Shared>);

impl StatisticsHandle {
    /// Asks for a reading and returns the request's receipt. Requests coalesce: a running driver submits one log-page command at its first service call with no command outstanding, and that command's reading answers every request made before that call.
    /// The request decides in one hold of the `latest` mutex: it counts itself, and it sets the flag unless the stop mark stands. No consumption can land between the count and the flag: a consumption that finds the flag set has counted every request that set it, and one that ran earlier leaves the flag to the next.
    /// After `Shared::stop` sets `stopped`, this call sets no flag and publishes `DeviceGone` for its own receipt in that hold, so the receipt reads ended when the call returns.
    pub fn request(&self) -> StatisticsReceipt {
        let mut latest = self.0.latest();
        latest.asked += 1;
        let receipt = StatisticsReceipt(latest.asked);
        if latest.stopped {
            latest.push(receipt, Err(StatisticsFailure::DeviceGone(None)));
        } else {
            self.0.requested.store(true, Ordering::Relaxed);
        }
        receipt
    }

    pub fn latest(&self) -> Option<Reading> {
        self.0.latest().reading
    }

    pub fn notes(&self) -> DeviceNotes {
        self.0.latest().notes
    }

    /// Whether the request of `receipt` has ended: the driver published the reading or the failure of the page command that answers it, the refusal of that command's submit, or `DeviceGone` for it.
    /// A receipt is read through a handle of the driver whose handle gave it; another driver counts its own requests, and the answer says nothing of `receipt`'s request.
    /// A driver that is dropped without a stop makes no further service call, so it consumes no request and publishes nothing: a receipt that reads open then stays open.
    pub fn ended(&self, receipt: StatisticsReceipt) -> bool {
        self.0.latest().ended >= receipt.0
    }

    /// Whether the driver's own read of the Changed Namespace List, which it submits behind a page command that ended, or on an instance's own drive with no page command, unless it left running by then or the device refused the list, stands outstanding: submitted, and its outcome not taken by a service call.
    /// A read that the driver abandoned when it left running reads outstanding from then on.
    /// The answer samples the driver's statement at the call. The page ask reads it on the servicing thread, behind its service call, where no submit or completion of the driver stands unstated. It is no barrier for a caller on another thread: the driver can submit or take a read right behind the answer.
    pub fn listing(&self) -> bool {
        self.0.latest().listing
    }
}
