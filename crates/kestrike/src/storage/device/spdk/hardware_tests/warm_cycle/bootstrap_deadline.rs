//! `the_bootstrap_commands_are_timed` measures the longest bootstrap command wait on the bound device under random
//! reads. `PACED` preserves the host plan's recovery I/O budget of `SHARE.bytes` per owner per interval.
//!
//! The run's figure is the maximum `longest_wait_ns` across its spans. Count the figure only if the record's top-level
//! `refused` is null and the test passes. Report each refused run and its reason beside the figure. `load` is the
//! number of 4 KiB reads the driver must hold at each accepted bootstrap submit. Each attach restarts the same seeded
//! offsets over 1 GiB filled with one byte. `load_reads` and `length_ns` cover different intervals, so their ratio
//! misrepresents the read rate.
//!
//! The test writes to the bound device. Run it alone in its process as root:
//!
//! ```text
//! # Bind the volume into a state directory of this run alone. The run overwrites the volume's first 4 GiB, retires
//! # the directory's owner file, removes its soak store and rewrites the volume's authorization under
//! # /var/lib/kestrike-cell. It refuses 1d0f:cd02 before any write.
//! # st1 and sc1 share a PCI pair: record the volume type from step 1 of RB-bind-volume beside the figure.
//! sudo KESTRIKE_MAPPINGS=/var/lib/kestrike-deadline/mappings \
//!     KESTRIKE_ALLOW_NO_IOMMU=<1 on a host with no IOMMU, unset on every other host> \
//!     KESTRIKE_DEADLINE_COMMIT=<40 lowercase hexadecimal digits> \
//!     KESTRIKE_DEADLINE_KEYS=<32768 to 131072, 32768 where unset> \
//!     KESTRIKE_DEADLINE_BURST=<burst balance for kind hdd, 90 to 100 in digits and a point; unset for other kinds> \
//!     target/release/deps/kestrike-<hash> --ignored --exact --nocapture --test-threads=1 \
//!     storage::device::spdk::hardware_tests::warm_cycle::bootstrap_deadline::the_bootstrap_commands_are_timed
//! # Reboot the host before the next bind or run if this run parks or is killed, or if `cell-unstopped` remains in
//! # the state directory.
//! ```

use std::cell::RefCell;
use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::cell::binding::{self, Host, OwnerLock};
use super::super::cell::commands::tenure_stopped_by;
use super::super::cell::device::{Queued, Sessions, Spdk, finish};
use super::super::cell::measure::{Stopped, Untenured, custody_begun, custody_ended, marked};
use super::super::cell::ops::{Class, Local, Op, Request};
use super::super::cell::owner::{
    self, CellRig, Cpus, Cut, OpenRecord, Opened, Refused, Shape, Storages, Tenure, clean_stop,
    cpus_of, open, variant,
};
use super::super::cell::shape::{
    Arena, Planner, Record, TABLE_DEPTH, Values, dry_checked, unbudgeted_arena,
};
use super::super::cell::timed::{self, Bounds, Ends, Mode, Row};
use crate::bind::{DeviceKind, NvmeBinding, format_pci};
use crate::failover::records::{MAX_ROOT_UNIT, delta_blocks};
use crate::native::Environment;
use crate::storage::device::{BlockWrite, assume_label, connect};
use crate::storage::gate_fixture::BOOTSTRAP_COMMAND_BOUND_NS;
use crate::storage::placement::NodeMask;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::recovery::{IoShare, Slot};
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{
    AttachFacts, AttachShape, Buffer, BufferArena, BufferConfig, Classification, CommandTable,
    CommandToken, Completion, CompletionSink, CpuSet, DeviceGeometry, DeviceRange, DeviceStatus,
    Disk, DmaRange, EngineBudget, Fenced, HostShare, IO_UNIT, Operation, PersistenceProfile,
    PoolKind, PoolSpec, QuiesceProgress, QuiesceStatus, ReadEvent, RefusalReason, ReportError,
    ReservationCommand, ReservationLimits, ServingAuthority, Storage, SubmitRefusal, Terminal,
    Volume,
};

#[path = "bootstrap_deadline_tests.rs"]
mod tests;

const LOAD: usize = 120;
const QUEUE: u16 = TABLE_DEPTH + LOAD as u16;
/// A grant of 64 leaves 56 load reads beside the volume's eight commands.
const LEAST_QUEUE: u32 = 64;
const LOAD_TOKEN: u64 = 1 << 63;
const SHARE: HostShare = HostShare {
    bytes: 64 << 20,
    interval: 1_000_000,
    owners: 1,
};
/// `PACED` preserves the host plan's per-owner budget of `SHARE.bytes` per interval.
const PACED: HostShare = HostShare {
    bytes: 2 * SHARE.bytes,
    owners: 2,
    ..SHARE
};
const MARGIN: u128 = 4;
const FAILED: DeviceStatus = DeviceStatus::Nvme(0x06 << 1);

#[derive(Debug, Clone, Default)]
struct Span {
    commands: u64,
    returned: u64,
    began: Option<Instant>,
    length: Duration,
    longest: Duration,
    failed: u64,
    least_load: Option<usize>,
    loads: u64,
    failed_loads: u64,
    refused_loads: u64,
    queue: u32,
    transfer: u32,
    area: Option<(BlockWrite, u64)>,
    submitted: u64,
    throttled: u64,
    stale: u64,
    cold_root: bool,
    rested: bool,
}

struct Load<'a> {
    buffers: Vec<Buffer<'a>>,
    flying: Vec<bool>,
    blocks: Range<u64>,
    draw: SplitMix64,
    admitted: bool,
}

fn load_under(queue: u32) -> usize {
    (queue.saturating_sub(u32::from(TABLE_DEPTH)) as usize).min(LOAD)
}

impl<'a> Load<'a> {
    fn new(
        arena: &'a BufferArena<TestPlatform>,
        bytes: &Range<u64>,
        queue: u32,
    ) -> Result<Self, Refused> {
        let reads = load_under(queue);
        let buffers = (0..reads).map(|_| arena.acquire(PoolKind::ReceiveWrite));
        Ok(Self {
            buffers: (buffers.collect::<Result<_, _>>()).map_err(|_| Refused::new("load"))?,
            flying: vec![false; reads],
            blocks: bytes.start / IO_UNIT as u64..bytes.end / IO_UNIT as u64,
            draw: SplitMix64::new(0xB007),
            admitted: false,
        })
    }

    fn in_flight(&self) -> usize {
        self.flying.iter().filter(|flying| **flying).count()
    }
}

impl Drop for Load<'_> {
    /// If a read is in flight, `drop` leaks the buffers because the device may still write to that read's buffer.
    fn drop(&mut self) {
        if self.in_flight() > 0 {
            std::mem::forget(std::mem::take(&mut self.buffers));
        }
    }
}

/// `binding::forward_single_reach!` forwards `Timing`'s four queries through `Inner`, whose `drained` returns
/// `false` after `pick_arrived` and `self.disk.drained()` after `pick_completions`.
struct Inner<D> {
    disk: D,
    reaped: bool,
}

impl<D: Disk> Inner<D> {
    fn single_reach(&self) -> Option<crate::storage::SingleReach<'_>> {
        self.disk.single_reach()
    }

    fn drained(&self) -> bool {
        !self.reaped && self.disk.drained()
    }

    fn lost(&self) -> bool {
        self.disk.lost()
    }

    fn loss_word(&self) -> Option<crate::storage::LossWord> {
        self.disk.loss_word()
    }
}

struct Timing<'a, D> {
    disk: Inner<D>,
    load: Option<Load<'a>>,
    now: fn() -> Instant,
    drain: Patience,
    asked: Option<(Instant, usize)>,
    stopped: bool,
    fails_write: bool,
    timed: Vec<(CommandToken, Operation, u32, Instant)>,
    picked: Vec<Completion>,
    span: Rc<RefCell<Span>>,
}

impl<'a, D: Disk> Timing<'a, D> {
    fn over(disk: D, load: Option<Load<'a>>, drain: Patience) -> Self {
        let DeviceGeometry {
            queue_depth: queue,
            block_size,
            max_transfer,
            ..
        } = disk.geometry();
        assert!(
            load.is_none() || (IO_UNIT as u32).is_multiple_of(block_size),
            "a load read holds whole blocks: {block_size}"
        );
        let area = (disk.attach_facts()).and_then(|facts| {
            let profile = PersistenceProfile::derive(facts).ok()?;
            let unit = profile.unit() * u64::from(profile.sector_size());
            Some((facts.block_write, unit))
        });
        Self {
            disk: Inner {
                disk,
                reaped: false,
            },
            load,
            now: Instant::now,
            drain,
            asked: None,
            stopped: false,
            fails_write: false,
            timed: Vec::new(),
            picked: Vec::with_capacity(usize::from(QUEUE)),
            span: Rc::new(RefCell::new(Span {
                queue,
                transfer: max_transfer - max_transfer % block_size,
                area,
                ..Span::default()
            })),
        }
    }

    fn loads(&self) -> usize {
        self.load.as_ref().map_or(0, Load::in_flight)
    }

    fn started(&mut self, (token, op, len): (CommandToken, Operation, u32), at: Instant) {
        let (loads, mut span) = (self.loads(), self.span.borrow_mut());
        if span.rested {
            return;
        }
        span.commands += 1;
        span.began.get_or_insert(at);
        span.least_load = Some(span.least_load.map_or(loads, |least| least.min(loads)));
        self.timed.push((token, op, len, at));
    }

    fn answered(
        &mut self,
        command: (CommandToken, Operation, u32),
        at: Instant,
        sent: Result<(), SubmitRefusal>,
    ) -> Result<(), SubmitRefusal> {
        match sent {
            Ok(()) => self.started(command, at),
            Err(refusal) if refusal.reason == RefusalReason::QueueFull => {}
            Err(_) => {
                let mut span = self.span.borrow_mut();
                span.failed += u64::from(!span.rested);
            }
        }
        sent
    }

    fn ended(&mut self, mut completion: Completion, at: Instant) -> Completion {
        let timed = (self.timed.iter()).position(|(token, ..)| *token == completion.token);
        if let Some(timed) = timed {
            let (_, op, len, start) = self.timed.swap_remove(timed);
            let mut span = self.span.borrow_mut();
            span.returned += 1;
            span.longest = span.longest.max(at.duration_since(start));
            span.length = span
                .began
                .map_or(span.length, |began| at.duration_since(began));
            if completion.status.classify(len) != Classification::Success {
                span.failed += 1;
            } else if op == Operation::Write && std::mem::take(&mut self.fails_write) {
                completion.status = FAILED;
            }
        }
        completion
    }

    fn refill(&mut self) {
        let Some(load) = self.load.as_mut().filter(|load| load.admitted) else {
            return;
        };
        if self.span.borrow().rested {
            return;
        }
        for at in 0..load.flying.len() {
            if load.flying[at] {
                continue;
            }
            let block = load.blocks.start + load.draw.below(load.blocks.end - load.blocks.start);
            let device = DeviceRange::new(block * IO_UNIT as u64, IO_UNIT as u32)
                .expect("a block of the load's span");
            let memory = (load.buffers[at].range(IO_UNIT as u32)).expect("a buffer holds a block");
            let token = CommandToken::from_raw(LOAD_TOKEN | at as u64);
            load.flying[at] = true;
            // SAFETY: `load` must retain buffer `at` and defer references to its bytes until the read completes or the driver confirms it has stopped. `flying[at]` and `callers` must keep `token` unique among the driver's outstanding tokens.
            let sent = unsafe { self.disk.disk.submit_read(token, device, memory) };
            load.flying[at] = sent.is_ok();
            self.span.borrow_mut().refused_loads += u64::from(sent.is_err());
        }
    }

    fn waits(&self) -> bool {
        let lost = self.disk.loss_word().is_some_and(|word| word.is_lost());
        !lost && (self.loads() > 0 || !self.timed.is_empty())
    }

    fn discard(&mut self) {
        self.span.borrow_mut().failed_loads += self.loads() as u64;
        self.timed.clear();
        if let Some(load) = &mut self.load {
            load.flying.fill(false);
        }
    }

    fn callers(&self, token: CommandToken) -> Result<(), SubmitRefusal> {
        let load = token.raw() & LOAD_TOKEN != 0;
        if load && self.stopped {
            return Err(SubmitRefusal {
                reason: RefusalReason::DeviceGone,
                code: None,
            });
        }
        assert!(!load, "a caller's token carries the load's bit");
        Ok(())
    }
}

// SAFETY: `callers` rejects caller tokens carrying `LOAD_TOKEN` before inner submission. The caller must satisfy the inner driver's preconditions for the unchanged `token`, `device`, and `memory`. `Load` holds the buffers for reads submitted by `refill`, and `quiesce` clears their flags only after the inner driver returns `Stopped`. `pick_completions` hands on the completions of an unwinding inner pick; a panic in its own routing loop drops the batch. `ended` changes a write's status only after the inner driver returns its completion.
unsafe impl<D: Disk> Disk for Timing<'_, D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.disk.geometry()
    }

    fn long_write(&self) -> u32 {
        self.disk.disk.long_write()
    }

    fn long_read(&self) -> u32 {
        self.disk.disk.long_read()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
        let (len, at) = (device.byte_len(), (self.now)());
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        let sent = unsafe { self.disk.disk.submit_read(token, device, memory) };
        self.answered((token, Operation::Read, len), at, sent)
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
        let (len, at) = (device.byte_len(), (self.now)());
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        let sent = unsafe { self.disk.disk.submit_write(token, device, memory) };
        self.answered((token, Operation::Write, len), at, sent)
    }

    unsafe fn submit_write_list(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        pieces: &[DmaRange],
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
        let (len, at) = (device.byte_len(), (self.now)());
        // SAFETY: The caller must satisfy the inner driver's `submit_write_list` preconditions for the unchanged `token`, `device`, and `pieces`.
        let sent = unsafe { self.disk.disk.submit_write_list(token, device, pieces) };
        if sent.is_err_and(|refusal| refusal.reason == RefusalReason::Unsupported) {
            return sent;
        }
        self.answered((token, Operation::Write, len), at, sent)
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.disk.reservation_limits()
    }

    binding::forward_single_reach!();

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        self.callers(token)?;
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.disk.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        self.disk.reaped = false;
        loop {
            let mut picked = std::mem::take(&mut self.picked);
            let limit = sink.remaining().min(picked.capacity());
            let unwound = {
                let mut inner = CompletionSink::new(&mut picked, limit);
                let disk = &mut self.disk.disk;
                let pick = std::panic::AssertUnwindSafe(|| disk.pick_completions(&mut inner));
                std::panic::catch_unwind(pick).err()
            };
            let (at, full) = ((self.now)(), limit > 0 && picked.len() == limit);
            for completion in picked.drain(..) {
                let token = completion.token.raw();
                if let Some(load) = (self.load.as_mut()).filter(|_| token & LOAD_TOKEN != 0) {
                    load.flying[(token ^ LOAD_TOKEN) as usize] = false;
                    let read = completion.status.classify(IO_UNIT as u32);
                    let mut span = self.span.borrow_mut();
                    span.loads += u64::from(!span.rested);
                    span.failed_loads += u64::from(read != Classification::Success);
                } else {
                    let completion = self.ended(completion, at);
                    (sink.push(completion)).expect("the pick took at most the sink's room");
                }
            }
            self.picked = picked;
            if let Some(payload) = unwound {
                std::panic::resume_unwind(payload);
            }
            if !full {
                break;
            }
        }
        self.refill();
    }

    /// The timing driver hands nothing over here, as the trait's default does: its pick refills its own load,
    /// which is a submission, and the cycles it times make no deadline collection.
    /// After `pick_arrived`, `Inner::drained` returns `false` until the next `pick_completions` call.
    fn pick_arrived(&mut self, _sink: &mut CompletionSink<'_>) -> usize {
        self.disk.reaped = true;
        0
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.disk.admit_medium(gate);
        if let Some(load) = &mut self.load {
            load.admitted = true;
        }
        self.refill();
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.span.borrow_mut().rested = true;
        let (asked, polls) = self.asked.get_or_insert_with(|| (Instant::now(), 0));
        *polls += 1;
        if self.drain.allows(*polls, asked.elapsed()) && self.waits() {
            return QuiesceStatus::Pending;
        }
        let status = self.disk.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.stopped = true;
            self.discard();
        }
        status
    }

    fn service(&mut self) {
        self.disk.disk.service();
    }

    fn service_waits(&self) -> bool {
        self.disk.disk.service_waits()
    }

    fn statistics_handle(&self) -> Option<crate::storage::StatisticsHandle> {
        self.disk.disk.statistics_handle()
    }

    fn ring(&mut self) -> u32 {
        self.disk.disk.ring()
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.disk.attach_facts()
    }

    fn write_lane(&mut self, lane: Option<(u32, u64)>) {
        self.disk.disk.write_lane(lane);
    }

    fn fill_has_place(&mut self) -> bool {
        self.disk.disk.fill_has_place()
    }
}

trait Start<'a>: CellRig<'a> {
    const WAIT: Patience;
    const DRAIN: Patience;

    fn started(&mut self, authority: &ServingAuthority) -> Result<Self::Disk, Refused>;

    /// Implementations may return `Ok(())` only when the driver proves that `disk` stopped.
    fn halted(&mut self, disk: Self::Disk) -> Result<(), Cut> {
        self.stop_driver(disk)
    }
}

impl<'a> Start<'a> for Spdk<'a, '_> {
    const WAIT: Patience = Patience::Wall(Duration::from_secs(600));
    const DRAIN: Patience = Patience::Wall(Duration::from_secs(120));

    fn started(&mut self, authority: &ServingAuthority) -> Result<Self::Disk, Refused> {
        if binding::authority_pair(authority) != Some(self.pair) {
            return Err(Refused::new("pair"));
        }
        self.start_gated()
    }
}

fn window(buffer: u32, transfer: u32) -> u64 {
    1 << buffer.min(transfer).ilog2()
}

struct TimingRig<R> {
    rig: R,
    kind: DeviceKind,
    now: fn() -> Instant,
    now_us: Box<dyn FnMut() -> u64>,
    load: Range<u64>,
    fails_write: bool,
    spans: Vec<Rc<RefCell<Span>>>,
    failed: Option<String>,
    closed: u32,
}

impl<R> TimingRig<R> {
    fn new(
        (rig, kind): (R, DeviceKind),
        now_us: impl FnMut() -> u64 + 'static,
        load: Range<u64>,
    ) -> Self {
        Self {
            rig,
            kind,
            now: Instant::now,
            now_us: Box::new(now_us),
            load,
            fails_write: false,
            spans: Vec::new(),
            failed: None,
            closed: 0,
        }
    }

    fn rest(&self) {
        if let Some(span) = self.spans.last() {
            span.borrow_mut().rested = true;
        }
    }

    fn spans(&self) -> Vec<Span> {
        self.spans
            .iter()
            .map(|span| span.borrow().clone())
            .collect()
    }
}

impl<'a, R: Start<'a>> TimingRig<R> {
    fn granted(&mut self, disk: R::Disk) -> Result<R::Disk, Refused> {
        let depth = disk.geometry().queue_depth;
        let write = disk.attach_facts().map(|facts| facts.block_write);
        let why = match (self.kind, write) {
            _ if depth < LEAST_QUEUE => format!("queue {depth} under {LEAST_QUEUE}"),
            (DeviceKind::Nvme, Some(BlockWrite::Atomic)) => "nvme: an atomic area".to_owned(),
            _ => return Ok(disk),
        };
        Err(Refused::new(why).behind(self.rig.stop_driver(disk)))
    }
}

impl<'a, R: Start<'a>> Rig<'a> for TimingRig<R> {
    type Disk = Timing<'a, R::Disk>;

    const PATIENCE: Patience = R::WAIT;

    fn attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> RigVolume<'s, 'a, Self::Disk> {
        self.try_attach(storage, authority).expect("attach")
    }

    fn step(&mut self, volume: &mut RigVolume<'_, 'a, Self::Disk>, out: &mut Vec<ReadEvent<'a>>) {
        if self.failed.is_none()
            && let Some(records) = self.rig.records()
            && let Err(failure) = binding::read_step(volume, records, &mut self.closed)
        {
            self.failed = Some(format!("{failure:?}"));
            let _ = volume.close();
        }
        self.rig.service();
        let _ = volume.poll_storage((self.now_us)(), out);
        let mut span = self.spans.last().expect("an attached volume").borrow_mut();
        if !span.rested {
            let report = volume.report();
            (span.submitted, span.stale) = (report.metadata_submitted, report.stale);
            span.throttled = volume.recovery_io_peak().1;
            span.cold_root = volume.recovery_report().warm.cold_root;
        }
    }

    fn read_failure(&self) -> Option<String> {
        self.failed.clone()
    }

    fn fault(&mut self, _: RigVolume<'_, 'a, Self::Disk>, _: Captured) {
        unreachable!("the case ends each tenure through the cell's owner")
    }

    fn close(&mut self, _: RigVolume<'_, 'a, Self::Disk>) {
        unreachable!("the case ends each tenure through the cell's owner")
    }
}

impl<'a, R: Start<'a>> CellRig<'a> for TimingRig<R> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.rig.arena()
    }

    fn serial(&self) -> &str {
        self.rig.serial()
    }

    fn cap(&self) -> u64 {
        self.rig.cap()
    }

    fn scope(&self) -> (&str, u64) {
        self.rig.scope()
    }

    fn planner(&self) -> Planner {
        Planner {
            table_depth: TABLE_DEPTH,
            ..self.rig.planner()
        }
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.closed = 0;
        self.rig.authority()
    }

    fn records(&mut self) -> Option<&mut binding::Records> {
        self.rig.records()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<RigVolume<'s, 'a, Self::Disk>, Refused> {
        let disk = self.rig.started(&authority)?;
        let disk = self.granted(disk)?;
        let load = match Load::new(self.arena(), &self.load, disk.geometry().queue_depth) {
            Ok(load) => load,
            Err(refused) => return Err(refused.behind(self.rig.stop_driver(disk))),
        };
        let mut disk = Timing::over(disk, Some(load), R::DRAIN);
        disk.now = self.now;
        disk.fails_write = std::mem::take(&mut self.fails_write);
        self.spans.push(Rc::clone(&disk.span));
        let buffer = self.arena().config().pool(PoolKind::Maintenance).buffer_len;
        let window = window(buffer, disk.geometry().max_transfer);
        let Planner {
            table_depth,
            tick,
            budget,
        } = self.planner();
        let attached = Volume::attach(
            storage,
            self.arena(),
            disk,
            ScriptedClock::trusted(),
            authority,
            table_depth,
            tick,
            &mut EngineBudget::new(budget),
        );
        match attached {
            Ok(mut volume) => {
                *volume.recovery_io().0 =
                    IoShare::of(PACED, window).expect("the share holds a window");
                Ok(volume)
            }
            Err((error, disk)) => {
                let stopped = self.stop_driver(disk);
                Err(Refused::new(variant(&error)).behind(stopped))
            }
        }
    }

    fn device_dir(&self) -> Result<super::super::cell::owner::AdmittedDevice<'_>, Refused> {
        self.rig.device_dir()
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        let disk = self.rig.driver()?;
        let disk = Timing::over(self.granted(disk)?, None, R::DRAIN);
        disk.span.borrow_mut().rested = true;
        Ok(disk)
    }

    fn service(&mut self) {
        self.rig.service();
    }

    fn stop_driver(&mut self, mut disk: Self::Disk) -> Result<(), Cut> {
        disk.span.borrow_mut().rested = true;
        let (started, mut polls) = (Instant::now(), 0);
        let mut out = Vec::with_capacity(usize::from(TABLE_DEPTH));
        while disk.waits() && R::DRAIN.allows(polls, started.elapsed()) {
            self.rig.service();
            out.clear();
            disk.pick_completions(&mut CompletionSink::new(&mut out, usize::from(TABLE_DEPTH)));
            polls += 1;
        }
        let left = disk.loads() + disk.timed.len();
        let Timing { disk, mut load, .. } = disk;
        let stopped = self.rig.halted(disk.disk);
        if let (Ok(()), Some(load)) = (&stopped, &mut load) {
            load.flying.fill(false);
        }
        match left {
            0 => stopped,
            _ => Err(Cut::new(format!("{left} commands never returned")).behind(stopped)),
        }
    }

    fn contain<T>(&mut self, held: T) {
        self.rig.contain(held);
    }
}

const KEYS: u64 = 32_768;
const BYTES: u64 = 4 << 30;
const LOADED: u64 = 1 << 30;
const CLASS: Class = Class {
    metadata: 64,
    body: 2048,
};

fn shape(kind: DeviceKind, (bytes, keys): (u64, u64), cpus: Option<Cpus>) -> Shape {
    let concurrency = 8;
    let values = Values {
        buffer_bytes: AttachShape::expected(kind, owner::CHUNK_LEN).buffer_bytes,
        ..Values::absent(concurrency)
    };
    let record = serde_json::to_vec(&values).expect("whole numbers");
    Shape {
        bytes,
        keys,
        classes: vec![CLASS],
        concurrency,
        record: Some(Record::parse(&record).expect("the cell's own members")),
        cpus,
    }
}

fn arena(shape: &Shape, platform: TestPlatform) -> Result<BufferArena<TestPlatform>, String> {
    let cell = shape.cell_pools()?;
    let mut pools: Vec<PoolSpec> = (PoolKind::ALL.into_iter())
        .map(|kind| cell.pool(kind))
        .filter(|spec| spec.count > 0)
        .collect();
    for spec in &mut pools {
        spec.count += u32::from(spec.kind == PoolKind::ReceiveWrite) * LOAD as u32;
    }
    let config = BufferConfig {
        hugepage: cell.hugepage(),
        nodes: NodeMask::from_nodes(&[0]).ok_or("node 0")?,
        pools: &pools,
    };
    let config = config.validate().map_err(|error| format!("{error:?}"))?;
    unbudgeted_arena(&config, platform)
}

fn load_span(shape: &Shape, bytes: u64) -> Result<Range<u64>, String> {
    let prefix = shape.prefix()?;
    Ok(prefix..prefix + bytes)
}

fn filled(
    arena: &BufferArena<TestPlatform>,
    Range { start, end }: Range<u64>,
    byte: u8,
) -> impl Iterator<Item = (u64, Vec<u8>)> + use<> {
    let piece = u64::from(arena.config().pool(PoolKind::ReceiveWrite).buffer_len);
    let pieces = (start..end).step_by(piece as usize);
    pieces.map(move |at| (at, vec![byte; piece.min(end - at) as usize]))
}

fn write<'a, R: CellRig<'a>>(
    rig: &mut R,
    pieces: impl IntoIterator<Item = (u64, Vec<u8>)>,
) -> Result<(), Cut> {
    let (disk, arena) = (rig.driver().map_err(Cut::from)?, rig.arena());
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = match CommandTable::new(disk, arena, TABLE_DEPTH, &mut budget) {
        Ok(table) => table,
        Err((error, disk)) => {
            return Err(Cut::new(format!("table {error:?}")).behind(rig.stop_driver(disk)));
        }
    };
    let buffer = arena.config().pool(PoolKind::ReceiveWrite).buffer_len;
    let most = buffer.min(table.geometry().max_transfer()) as usize;
    let (mut out, mut fault) = (Vec::with_capacity(1), None);
    'pieces: for (at, bytes) in pieces {
        for (part, at) in bytes.chunks(most).zip((at..).step_by(most)) {
            let mut buffer = arena
                .acquire(PoolKind::ReceiveWrite)
                .expect("a free buffer");
            buffer.bytes_mut()[..part.len()].copy_from_slice(part);
            let range = DeviceRange::new(at, part.len() as u32).expect("a piece of whole blocks");
            if let Err(rejected) = table.submit_write(buffer, range) {
                fault = Some(Cut::new(format!("write {at} {:?}", rejected.refusal)));
                break 'pieces;
            }
            let (began, mut polls) = (Instant::now(), 0);
            while out.is_empty() && R::PATIENCE.allows(polls, began.elapsed()) {
                rig.service();
                table.poll(&mut out);
                polls += 1;
            }
            let ended = out.pop();
            if !matches!(ended, Some(Terminal::Written { .. })) {
                fault = Some(Cut::new(format!("write {at} ended {ended:?}")));
                break 'pieces;
            }
        }
    }
    let stopped = match table.release_idle() {
        Ok(disk) => rig.stop_driver(disk),
        Err(mut table) => {
            let (began, mut polls) = (Instant::now(), 0);
            while !matches!(table.quiesce(&mut out), QuiesceProgress::Quiesced(_))
                && R::PATIENCE.allows(polls, began.elapsed())
            {
                rig.service();
                out.clear();
                polls += 1;
            }
            out.clear();
            match table.release_idle() {
                Ok(disk) => rig.stop_driver(disk),
                Err(table) => {
                    rig.contain(table);
                    return Err(Cut::unproven(format!("a write stays in flight: {fault:?}")));
                }
            }
        }
    };
    match fault {
        Some(fault) => Err(fault.behind(stopped)),
        None => stopped,
    }
}

fn fill<'a, R: CellRig<'a>>(
    rig: &mut R,
    tenure: &mut Tenure<'_, 'a, R::Disk>,
    shape: &Shape,
) -> Result<(), Cut> {
    let fill = |key| Request {
        op: Op::Fill,
        key,
        version: 1,
        class: 0,
    };
    let rows: Vec<Row> = (0..shape.keys)
        .map(|key| Row {
            offset_us: None,
            request: fill(key),
        })
        .collect();
    let bounds = Bounds {
        concurrency: NonZeroUsize::new(shape.concurrency as usize).expect("a fill at once"),
        cut_us: 1_800_000_000,
        cut: "the fills outlast their half hour",
        phase: "fill",
        filling: true,
        ends: Ends::AtPoll,
    };
    let mut ops = Local::new(rig, tenure, 0xF111, &shape.classes)
        .ok_or_else(|| Cut::new("a fill of the class is refused"))?;
    let began = Instant::now();
    let mut clock = || Some(began.elapsed().as_micros() as u64);
    let tape = (&rows[..], &shape.classes[..]);
    timed::run(
        &mut ops,
        &mut clock,
        tape,
        Mode::Closed,
        bounds,
        &mut |_| Ok(()),
    )
    .map(drop)
}

fn heads() -> impl Iterator<Item = (u64, Vec<u8>)> {
    HEADS.into_iter().map(|blocks| {
        let unit = blocks as u32 * IO_UNIT as u32;
        let mut whole = crate::storage::wide_root(unit, false, Slot::B);
        whole.truncate(IO_UNIT);
        whole[IO_UNIT - 1] ^= 1;
        (u64::from(unit), whole)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attach {
    Cold,
    Warm,
    Refused,
    Fallback,
}

impl Attach {
    const ALL: [Self; 4] = [Self::Cold, Self::Warm, Self::Refused, Self::Fallback];

    fn name(self) -> &'static str {
        match self {
            Self::Cold => "cold",
            Self::Warm => "warm",
            Self::Refused => "refused",
            Self::Fallback => "fallback",
        }
    }
}

fn opened<'s, 'a, R: Start<'a>>(
    rig: &mut TimingRig<R>,
    (dir, shape, storages): (&Path, &Shape, &'s Storages),
    ends: impl FnOnce(&OpenRecord) -> bool,
) -> Result<Tenure<'s, 'a, Timing<'a, R::Disk>>, Cut> {
    let (record, tenure) = open(rig, dir, shape, storages, &mut || Ok(()));
    rig.rest();
    let other = || Cut::new(format!("the open ended {record:?}"));
    match tenure {
        Some(tenure) if ends(&record) => Ok(tenure),
        Some(tenure) => Err(other().behind(owner::stop(rig, tenure))),
        None => Err(other()),
    }
}

fn measured<'a, R: Start<'a>>(
    rig: &mut TimingRig<R>,
    dir: &Path,
    shape: &Shape,
) -> Result<(), Cut> {
    let named = {
        let storages = Storages::default();
        rig.fails_write = true;
        let mut tenure = opened(rig, (dir, shape, &storages), |record| {
            (record.open, record.fallback) == (Opened::Cold, false)
        })?;
        if let Err(cut) = fill(rig, &mut tenure, shape) {
            return Err(cut.behind(owner::stop(rig, tenure)));
        }
        clean_stop(rig, tenure, &mut || Ok(()))?.captured.named
    };
    let sealed = {
        let storages = Storages::default();
        let tenure = opened(rig, (dir, shape, &storages), |record| {
            record.open == Opened::Warm
        })?;
        let write = tenure.volume().storage().block_write();
        owner::stop(rig, tenure)?;
        write == Some(BlockWrite::Sealed)
    };
    let layout = shape.layout().map_err(Cut::new)?;
    let unit = |unit| layout.prefix_unit(named.slot, unit);
    let (first, last) = (unit(1).zip(unit(named.units - 1))).ok_or_else(|| Cut::new("the slot"))?;
    let data = first * IO_UNIT as u64..(last + 1) * IO_UNIT as u64;
    let zeros = filled(rig.arena(), data, 0);
    write(rig, heads().filter(|_| sealed).chain(zeros))?;
    let storages = Storages::default();
    let tenure = opened(rig, (dir, shape, &storages), |record| {
        let ended = (record.open, record.fallback, record.reason_code.as_str());
        ended == (Opened::Cold, true, "Unloadable")
    })?;
    owner::stop(rig, tenure)
}

const PROBES: u64 = 2;
const RESETS: u64 = 2;
const RETRIES: u64 = 1;
const HEADS: [u64; 3] = [2, 3, 4];

/// The first count is for a cold open; the second is for a fallback open.
fn counts(
    kind: DeviceKind,
    (write, unit): (BlockWrite, u64),
    clears: u64,
) -> Result<(u64, u64), String> {
    let surveys = 2 * clears;
    let format = surveys + RESETS + RETRIES;
    match (kind, write) {
        (DeviceKind::Nvme, BlockWrite::Atomic) => Err(format!("an atomic area of {unit} bytes")),
        (_, BlockWrite::Sealed) => {
            let (blank, planted) = (HEADS.len() as u64, HEADS.iter().sum::<u64>());
            let covers = |block: u64| {
                HEADS
                    .iter()
                    .filter(move |&&head| head <= block && block < 2 * head)
            };
            let once = (2..2 * HEADS[HEADS.len() - 1])
                .filter(|&block| covers(block).count() == 1)
                .count() as u64;
            Ok((
                2 * (PROBES + blank) + format,
                PROBES + planted + once + surveys + RESETS,
            ))
        }
        (_, BlockWrite::Atomic) => {
            let area = (2 * MAX_ROOT_UNIT).div_ceil(unit);
            let roots = if kind == DeviceKind::Ebs {
                PROBES
            } else {
                area
            };
            Ok((2 * roots + format, 2 * roots - PROBES + surveys + RESETS))
        }
    }
}

fn judged(kind: DeviceKind, (region, buffer): (u64, u32), spans: &[Span]) -> Result<(), String> {
    if spans.len() != Attach::ALL.len() {
        return Err(format!("{} attaches", spans.len()));
    }
    for (attach, span) in Attach::ALL.into_iter().zip(spans) {
        let name = attach.name();
        let area = span
            .area
            .ok_or_else(|| format!("{name}: no attach facts"))?;
        let clears = region.div_ceil(u64::from(buffer.min(span.transfer)));
        let (cold, fallback) =
            counts(kind, area, clears).map_err(|why| format!("{name}: {why}"))?;
        let (count, loaded, confirms) = match attach {
            Attach::Cold => (Some(cold), false, false),
            Attach::Warm => (None, true, false),
            Attach::Refused => (None, true, area.0 == BlockWrite::Sealed),
            Attach::Fallback => (Some(fallback), false, false),
        };
        let failed = [
            (
                count.map_or(span.commands == 0, |count| span.commands != count),
                "the open submitted another count of commands",
            ),
            (
                (span.submitted, span.returned) != (span.commands, span.commands),
                "the timed count differs from the volume's",
            ),
            (
                span.failed > 0,
                "a timed command failed or was refused for good",
            ),
            (
                span.least_load != Some(load_under(span.queue)),
                "a submit met fewer load reads",
            ),
            (span.failed_loads > 0, "a load read failed"),
            (span.refused_loads > 0, "the driver refused a load read"),
            (
                span.stale > 0,
                "a completion of no command reached the volume",
            ),
            (
                loaded && span.throttled == 0,
                "the load met no throttled window",
            ),
            (
                confirms && !span.cold_root,
                "the refused load confirmed no cold root",
            ),
            (
                span.longest.as_nanos() * MARGIN > u128::from(BOOTSTRAP_COMMAND_BOUND_NS),
                "the longest wait passes the bound's margin",
            ),
        ];
        if let Some((_, why)) = failed.into_iter().find(|(failed, _)| *failed) {
            return Err(format!("{name}: {why}: {span:?}"));
        }
    }
    Ok(())
}

fn prepared<'a, R: Start<'a>>(
    rig: &mut TimingRig<R>,
    held: &Path,
    shape: &Shape,
) -> Result<(), Cut> {
    owner::zero_held(rig, held, shape, &mut || Ok(()))?;
    let laid = filled(rig.arena(), rig.load.clone(), 0xA5);
    write(rig, laid)
}

fn run<'a, R: Start<'a>>(
    rig: &mut TimingRig<R>,
    kind: DeviceKind,
    (held, shape): (&Path, &Shape),
) -> (Vec<Span>, Result<(), String>) {
    let ended = measured(rig, held, shape).map_err(|cut| cut.what);
    let spans = rig.spans();
    let buffer = (rig.arena().config())
        .pool(PoolKind::Maintenance)
        .buffer_len;
    let verdict = ended.and_then(|()| {
        let region = delta_blocks(&shape.layout()?) * IO_UNIT as u64;
        judged(kind, (region, buffer), &spans)
    });
    (spans, verdict)
}

fn tenured<T>(
    (held, boot): (&Path, &str),
    tenure: impl FnOnce() -> (T, Stopped),
) -> Result<(T, Stopped), Untenured> {
    custody_begun(held, boot, true)?;
    let ended = tenure();
    custody_ended(held, boot, true, Ok(ended))
}

fn admitted<T>(
    (held, boot): (&Path, &str),
    (var, nvme): (impl Fn(&str) -> Option<String>, &NvmeBinding),
    start: impl FnOnce(Shape) -> T,
) -> Result<(Given, T), String> {
    marked(held, boot)?;
    let given = Given::read(var, nvme)?;
    let shape = shape(nvme.kind, (BYTES, given.keys), None);
    dry_checked(&shape, owner::ENGINE_BUDGET, Arena::Cell)?;
    Ok((given, start(shape)))
}

struct HoldOnUnwind;

impl Drop for HoldOnUnwind {
    fn drop(&mut self) {
        if std::thread::panicking() {
            connect::hold("the timed run unwound with its driver's stop unproven");
        }
    }
}

fn reported(
    (given, nvme, shape): (&Given, &NvmeBinding, &Shape),
    (spans, verdict): (Vec<Span>, Result<(), String>),
    stopped: Stopped,
    print: impl FnOnce(String),
) -> Result<(), String> {
    let unproven = matches!(stopped, Stopped::Unproven(_));
    let torn = match stopped {
        Stopped::Clean => Ok(()),
        left => Err(format!("{left:?}")),
    };
    let verdict = match (verdict, torn) {
        (Err(why), Err(torn)) => Err(format!("{why}; {torn}")),
        (verdict, torn) => verdict.and(torn),
    };
    let record = given.record(nvme, (shape, &spans), &verdict);
    print(format!("\nobserve: {record}"));
    if unproven {
        connect::hold("the timed run's driver stop is unproven");
    }
    verdict
}

struct Given {
    commit: String,
    keys: u64,
    burst: Option<f64>,
}

impl Given {
    fn read(var: impl Fn(&str) -> Option<String>, nvme: &NvmeBinding) -> Result<Self, String> {
        let named = |name: &str| format!("KESTRIKE_DEADLINE_{name}");
        let commit = var(&named("COMMIT")).filter(|commit| {
            commit.len() == 40
                && commit
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        });
        let keys = match var(&named("KEYS")) {
            Some(keys) => keys
                .parse()
                .ok()
                .filter(|keys| (KEYS..=4 * KEYS).contains(keys)),
            None => Some(KEYS),
        };
        let burst = match (nvme.kind, nvme.pci, var(&named("BURST"))) {
            (_, (0x1d0f, 0xcd02), _) => return Err("a seek disk has no figure here".to_owned()),
            (DeviceKind::Hdd, _, given) => Some(
                (given.filter(|given| given.bytes().all(|b| b == b'.' || b.is_ascii_digit())))
                    .and_then(|given| given.parse().ok())
                    .filter(|burst| (90.0..=100.0).contains(burst))
                    .ok_or_else(|| format!("{}: 90 to 100, digits and a point", named("BURST")))?,
            ),
            (_, _, None) => None,
            _ => return Err(format!("{}: a volume of kind hdd alone", named("BURST"))),
        };
        Ok(Self {
            commit: commit
                .ok_or_else(|| format!("{}: 40 lowercase hexadecimal digits", named("COMMIT")))?,
            keys: keys.ok_or_else(|| format!("{}: {KEYS} to {}", named("KEYS"), 4 * KEYS))?,
            burst,
        })
    }

    fn record(
        &self,
        nvme: &NvmeBinding,
        (shape, spans): (&Shape, &[Span]),
        verdict: &Result<(), String>,
    ) -> serde_json::Value {
        let whole = spans.len() == Attach::ALL.len();
        let spans = spans.iter().enumerate().map(|(at, span)| {
            serde_json::json!({
                "span": whole.then(|| Attach::ALL[at].name()),
                "attach": at + 1,
                "commands": span.commands,
                "returned": span.returned,
                "longest_wait_ns": (span.returned > 0).then_some(span.longest.as_nanos() as u64),
                "length_ns": span.length.as_nanos() as u64,
                "throttled_windows": span.throttled,
                "queue_granted": span.queue,
                "load": load_under(span.queue),
                "least_load": span.least_load,
                "load_reads": span.loads,
                "failed_loads": span.failed_loads,
                "refused_loads": span.refused_loads,
            })
        });
        serde_json::json!({
            "commit": self.commit,
            "kind": nvme.kind.name(),
            "pci": format_pci(nvme.pci),
            "capacity": nvme.capacity,
            "bytes": shape.bytes,
            "keys": shape.keys,
            "buffer_bytes": shape.values().buffer_bytes,
            "burst_percent": self.burst,
            "queue_asked": QUEUE,
            "load_asked": LOAD,
            "share_bytes": PACED.bytes,
            "share_owners": PACED.owners,
            "share_interval_us": PACED.interval,
            "bound_ns": BOOTSTRAP_COMMAND_BOUND_NS,
            "margin": MARGIN as u64,
            "spans": spans.collect::<Vec<_>>(),
            "refused": verdict.as_ref().err(),
        })
    }
}

fn cell<'a, 'l>(
    (env, arena, nvme): (&'a Environment, &'a BufferArena<TestPlatform>, &NvmeBinding),
    lock: &'l OwnerLock,
    authorities: VecDeque<Result<Queued, Refused>>,
    (began, load): (Instant, Range<u64>),
) -> TimingRig<Spdk<'a, 'l>> {
    let cell = Spdk {
        lock,
        host: Host::system(),
        env,
        arena,
        registration: None,
        authorities,
        pair: crate::storage::gate_fixture::own(),
        records: None,
        failed: None,
        closed: 0,
        serial: nvme.serial.clone(),
        run: "bootstrap-deadline".to_owned(),
        cycle: 1,
        bytes: BYTES,
        depth: QUEUE,
        tick: super::super::TICK,
        bounded: false,
        budget: owner::ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: None,
    };
    let now_us = move || began.elapsed().as_micros() as u64;
    TimingRig::new((cell, nvme.kind), now_us, load)
}

#[test]
#[ignore = "needs a cell: root, a disposable volume whose first 4 GiB the run overwrites, bound by kestrike-bind into a state directory of this run alone, whose owner file and soak store the run removes, named by KESTRIKE_MAPPINGS, the KESTRIKE_DEADLINE_* values of the module's text, and a reboot of the host behind a run that parks or is killed"]
fn the_bootstrap_commands_are_timed() {
    let permitted = CpuSet::current();
    let (lock, mappings) = super::super::locked();
    let nvme = (mappings.nvme.clone()).expect("the mappings record a volume");
    let mut lock = OwnerLock(lock);
    let held = binding::held_state(&lock);
    let (_, boot) = Host::system().instance_and_boot().expect("the boot ID");
    let _label = assume_label(nvme.kind);
    let _gated = crate::storage::gated();
    let var = |name: &str| std::env::var_os(name).map(|text| text.to_string_lossy().into_owned());
    let start = |mut shape: Shape| {
        let env = super::super::started(&mappings);
        // SAFETY: Any thread may call `sched_getcpu` to query its current CPU.
        let core = unsafe { libc::sched_getcpu() };
        let core = u32::try_from(core).expect("this thread's CPU");
        shape.cpus = Some(cpus_of(permitted, Ok(core)).unwrap());
        let arena = arena(&shape, TestPlatform::linux()).unwrap();
        (shape, env, arena)
    };
    let (given, (shape, env, arena)) = admitted((&held, &boot), (var, &nvme), start).unwrap();
    let load = load_span(&shape, LOADED).unwrap();
    let tenure = || {
        let guard = HoldOnUnwind;
        let began = Instant::now();
        let stand = (&env, &arena, &nvme);
        let mut sessions = Sessions::new(&mut lock);
        let (lock, undrawn) = sessions.lent();
        let mut rig = cell(stand, lock, undrawn, (began, load.clone()));
        let laid = prepared(&mut rig, &held, &shape);
        let mut idle = rig.rig.idle();
        drop(rig);
        let ran = match laid.and_then(|()| sessions.draw(3)) {
            Err(cut) => (Vec::new(), Err(cut.what)),
            Ok(()) => {
                let (lock, drawn) = sessions.lent();
                let mut rig = cell(stand, lock, drawn, (began, load));
                let ran = run(&mut rig, nvme.kind, (&held, &shape));
                idle = rig.rig.idle();
                ran
            }
        };
        eprintln!("{ran:?}");
        drop(guard);
        let ended = tenure_stopped_by(idle, (env, arena), |(env, arena)| finish(env, arena));
        (ran, ended)
    };
    let (ran, stopped) = tenured((&held, &boot), tenure).unwrap();
    let print = |line| println!("{line}");
    reported((&given, &nvme, &shape), ran, stopped, print).unwrap();
}
