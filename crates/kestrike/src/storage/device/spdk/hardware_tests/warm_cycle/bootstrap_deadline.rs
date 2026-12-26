//! `the_bootstrap_commands_are_timed` measures the longest bootstrap command wait on the bound device under random
//! reads and the product's recovery share.
//!
//! The test writes to the bound device. Run it alone in its process as root:
//!
//! ```text
//! sudo KESTRIKE_MAPPINGS=/var/lib/kestrike/mappings \
//!     KESTRIKE_ALLOW_NO_IOMMU=<1 on a host with no IOMMU, unset on every other host> \
//!     KESTRIKE_DEADLINE_COMMIT=<40 hexadecimal digits> \
//!     KESTRIKE_DEADLINE_KEYS=<32768 to 131072, 32768 where unset> \
//!     KESTRIKE_DEADLINE_BURST=<burst balance of an st1 volume in percent, unset on every other volume> \
//!     target/release/deps/kestrike-<hash> --ignored --exact --nocapture --test-threads=1 \
//!     storage::device::spdk::hardware_tests::warm_cycle::bootstrap_deadline::the_bootstrap_commands_are_timed
//! ```

use std::cell::RefCell;
use std::collections::VecDeque;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::super::cell::binding::{self, Host, OwnerLock};
use super::super::cell::device::{Queued, Sessions, Spdk, finish, released_when};
use super::super::cell::ops::{Class, Local, Op, Request};
use super::super::cell::owner::{
    self, CellRig, Cpus, Cut, OpenRecord, Opened, Refused, Shape, Storages, Tenure, clean_stop,
    cpus_of, open, variant,
};
use super::super::cell::shape::{
    Arena, Planner, Record, TABLE_DEPTH, Values, dry_checked, unbudgeted_arena,
};
use super::super::cell::sim::{Sim, SingleReach};
use super::super::cell::timed::{self, Bounds, Ends, Mode, Row};
use crate::bind::{DeviceKind, NvmeBinding, format_pci};
use crate::native::Environment;
use crate::storage::device::loss_pairing::{Subject, reports};
use crate::storage::device::sim::{QuiesceMode, SimDisk, sim};
use crate::storage::device::{BlockWrite, assume_label};
use crate::storage::gate_fixture::BOOTSTRAP_COMMAND_BOUND_NS;
use crate::storage::placement::NodeMask;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::recovery::{IoShare, Slot};
use crate::storage::seeded::SplitMix64;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{self, OneBlock, Unit, config_for};
use crate::storage::warm_cycle::{Captured, Patience, Rig, RigVolume};
use crate::storage::{
    AttachFacts, Buffer, BufferArena, BufferConfig, Classification, CommandTable, CommandToken,
    Completion, CompletionSink, CpuSet, DeviceGeometry, DeviceRange, DeviceStatus, Disk, DmaRange,
    EngineBudget, Fenced, HostShare, IO_UNIT, PoolKind, PoolSpec, QuiesceStatus, ReadEvent,
    RefusalReason, ReportError, ReservationCommand, ReservationLimits, ServingAuthority, Storage,
    SubmitRefusal, Terminal, Volume,
};

const LOAD: usize = 120;
const QUEUE: u16 = TABLE_DEPTH + LOAD as u16;
const LOAD_TOKEN: u64 = 1 << 63;
const SHARE: HostShare = HostShare {
    bytes: 64 << 20,
    interval: 1_000_000,
    owners: 1,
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
    least_load: Option<usize>,
    failed_loads: u64,
    queue: u32,
    submitted: u64,
    throttled: u64,
    stale: u64,
    rested: bool,
}

struct Load<'a> {
    buffers: Vec<Buffer<'a>>,
    flying: Vec<bool>,
    blocks: Range<u64>,
    draw: SplitMix64,
    admitted: bool,
}

impl<'a> Load<'a> {
    fn new(arena: &'a BufferArena<TestPlatform>, bytes: &Range<u64>) -> Result<Self, Refused> {
        let buffers = (0..LOAD).map(|_| arena.acquire(PoolKind::ReceiveWrite));
        Ok(Self {
            buffers: (buffers.collect::<Result<_, _>>()).map_err(|_| Refused::new("load"))?,
            flying: vec![false; LOAD],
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

struct Timing<'a, D> {
    disk: D,
    load: Option<Load<'a>>,
    fails_write: bool,
    timed: Vec<(CommandToken, bool, Instant)>,
    picked: Vec<Completion>,
    span: Rc<RefCell<Span>>,
}

impl<'a, D: Disk> Timing<'a, D> {
    fn over(disk: D, load: Option<Load<'a>>) -> Self {
        let queue = disk.geometry().queue_depth;
        Self {
            disk,
            load,
            fails_write: false,
            timed: Vec::new(),
            picked: Vec::with_capacity(usize::from(QUEUE)),
            span: Rc::new(RefCell::new(Span {
                queue,
                ..Span::default()
            })),
        }
    }

    fn loads(&self) -> usize {
        self.load.as_ref().map_or(0, Load::in_flight)
    }

    fn started(&mut self, token: CommandToken, write: bool, at: Instant) {
        assert_eq!(token.raw() & LOAD_TOKEN, 0, "a table's token");
        let (loads, mut span) = (self.loads(), self.span.borrow_mut());
        if span.rested {
            return;
        }
        span.commands += 1;
        span.began.get_or_insert(at);
        span.least_load = Some(span.least_load.map_or(loads, |least| least.min(loads)));
        self.timed.push((token, write, at));
    }

    fn ended(&mut self, mut completion: Completion, at: Instant) -> Completion {
        let timed = (self.timed.iter()).position(|(token, ..)| *token == completion.token);
        if let Some(timed) = timed {
            let (_, write, start) = self.timed.swap_remove(timed);
            let mut span = self.span.borrow_mut();
            span.returned += 1;
            span.longest = span.longest.max(at.duration_since(start));
            span.length = span
                .began
                .map_or(span.length, |began| at.duration_since(began));
            if write && std::mem::take(&mut self.fails_write) {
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
        for at in 0..LOAD {
            if load.flying[at] {
                continue;
            }
            let block = load.blocks.start + load.draw.below(load.blocks.end - load.blocks.start);
            let device = DeviceRange::new(block * IO_UNIT as u64, IO_UNIT as u32)
                .expect("a block of the load's span");
            let memory = (load.buffers[at].range(IO_UNIT as u32)).expect("a buffer holds a block");
            let token = CommandToken::from_raw(LOAD_TOKEN | at as u64);
            load.flying[at] = true;
            // SAFETY: `load` must retain buffer `at` and defer references to its bytes until the read completes or the driver confirms it has stopped. `token` must be unique among the driver's outstanding tokens.
            let sent = unsafe { self.disk.submit_read(token, device, memory) };
            load.flying[at] = sent.is_ok();
        }
    }

    fn waits(&self) -> bool {
        let lost = self.disk.loss_word().is_some_and(|word| word.is_lost());
        !lost && (self.loads() > 0 || !self.timed.is_empty())
    }
}

// SAFETY: `Timing` forwards each caller's submission to `D` unchanged, so the caller's `Disk` obligations cover the inner call. `refill` submits reads of its own into buffers that `Load` holds, and `ended` rewrites a status only once the inner driver has returned the completion.
unsafe impl<D: Disk> Disk for Timing<'_, D> {
    fn geometry(&self) -> DeviceGeometry {
        self.disk.geometry()
    }

    unsafe fn submit_read(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let at = Instant::now();
        // SAFETY: The caller must satisfy the inner driver's `submit_read` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_read(token, device, memory) }?;
        self.started(token, false, at);
        Ok(())
    }

    unsafe fn submit_write(
        &mut self,
        token: CommandToken,
        device: DeviceRange,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        let at = Instant::now();
        // SAFETY: The caller must satisfy the inner driver's `submit_write` preconditions for the unchanged `token`, `device`, and `memory`.
        unsafe { self.disk.submit_write(token, device, memory) }?;
        self.started(token, true, at);
        Ok(())
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.disk.reservation_limits()
    }

    binding::forward_single_reach!();

    fn check_reservation_report(&self, bytes: &[u8]) -> Result<(), ReportError> {
        self.disk.check_reservation_report(bytes)
    }

    unsafe fn submit_reservation(
        &mut self,
        token: CommandToken,
        command: ReservationCommand,
        memory: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        // SAFETY: The caller must satisfy the inner driver's `submit_reservation` preconditions for the unchanged `token`, `command`, and `memory`.
        unsafe { self.disk.submit_reservation(token, command, memory) }
    }

    fn pick_completions(&mut self, sink: &mut CompletionSink<'_>) {
        loop {
            let mut picked = std::mem::take(&mut self.picked);
            let limit = sink.remaining().min(picked.capacity());
            self.disk
                .pick_completions(&mut CompletionSink::new(&mut picked, limit));
            let (at, full) = (Instant::now(), limit > 0 && picked.len() == limit);
            for completion in picked.drain(..) {
                let token = completion.token.raw();
                if let Some(load) = (self.load.as_mut()).filter(|_| token & LOAD_TOKEN != 0) {
                    load.flying[(token ^ LOAD_TOKEN) as usize] = false;
                    let read = completion.status.classify(IO_UNIT as u32);
                    self.span.borrow_mut().failed_loads +=
                        u64::from(read != Classification::Success);
                } else {
                    let completion = self.ended(completion, at);
                    (sink.push(completion)).expect("the pick took at most the sink's room");
                }
            }
            self.picked = picked;
            if !full {
                break;
            }
        }
        self.refill();
    }

    fn admit_medium(&mut self, gate: &Fenced) {
        self.disk.admit_medium(gate);
        if let Some(load) = &mut self.load {
            load.admitted = true;
        }
        self.refill();
    }

    fn quiesce(&mut self) -> QuiesceStatus {
        self.span.borrow_mut().rested = true;
        if self.waits() {
            return QuiesceStatus::Pending;
        }
        let status = self.disk.quiesce();
        if status == QuiesceStatus::Stopped {
            self.timed.clear();
            if let Some(load) = &mut self.load {
                load.flying.fill(false);
            }
        }
        status
    }

    fn service(&mut self) {
        self.disk.service();
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.disk.attach_facts()
    }
}

trait Start<'a>: CellRig<'a> {
    const WAIT: Patience;

    fn started(&mut self) -> Result<Self::Disk, Refused>;
}

impl<'a> Start<'a> for Spdk<'a, '_> {
    const WAIT: Patience = Patience::Wall(Duration::from_secs(600));

    fn started(&mut self) -> Result<Self::Disk, Refused> {
        self.start_gated()
    }
}

struct TimingRig<R> {
    rig: R,
    now_us: Box<dyn FnMut() -> u64>,
    load: Range<u64>,
    fails_write: bool,
    spans: Vec<Rc<RefCell<Span>>>,
    failed: Option<String>,
    closed: u32,
}

impl<R> TimingRig<R> {
    fn new(rig: R, now_us: impl FnMut() -> u64 + 'static, load: Range<u64>) -> Self {
        Self {
            rig,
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
        let load = Load::new(self.arena(), &self.load)?;
        let mut disk = Timing::over(self.rig.started()?, Some(load));
        disk.fails_write = std::mem::take(&mut self.fails_write);
        self.spans.push(Rc::clone(&disk.span));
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
                let window = self.arena().config().pool(PoolKind::Maintenance).buffer_len;
                *volume.recovery_io().0 =
                    IoShare::of(SHARE, u64::from(window)).expect("the share holds a window");
                Ok(volume)
            }
            Err((error, disk)) => {
                let stopped = self.stop_driver(disk);
                Err(Refused::new(variant(&error)).behind(stopped))
            }
        }
    }

    fn device_dir(&self) -> Result<&Path, Refused> {
        self.rig.device_dir()
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        let disk = Timing::over(self.rig.driver()?, None);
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
        while disk.waits() && Self::PATIENCE.allows(polls, started.elapsed()) {
            self.rig.service();
            out.clear();
            disk.pick_completions(&mut CompletionSink::new(&mut out, usize::from(TABLE_DEPTH)));
            polls += 1;
        }
        let left = disk.loads() + disk.timed.len();
        let stopped = self.rig.stop_driver(disk.disk);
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
    let buffer = match kind {
        DeviceKind::Nvme => owner::BUFFER_BYTES,
        DeviceKind::Hdd | DeviceKind::Ebs => 262_144,
    };
    let concurrency = 8;
    let values = Values {
        buffer_bytes: buffer,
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
    let (mut out, mut fault) = (Vec::with_capacity(1), None);
    for (at, bytes) in pieces {
        let mut buffer = arena
            .acquire(PoolKind::ReceiveWrite)
            .expect("a free buffer");
        buffer.bytes_mut()[..bytes.len()].copy_from_slice(&bytes);
        let range = DeviceRange::new(at, bytes.len() as u32).expect("a piece of whole blocks");
        if let Err(rejected) = table.submit_write(buffer, range) {
            fault = Some(Cut::new(format!("write {at} {:?}", rejected.refusal)));
            break;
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
            break;
        }
    }
    let stopped = match table.release_idle() {
        Ok(disk) => rig.stop_driver(disk),
        Err(table) => {
            rig.contain(table);
            return Err(Cut::unproven(format!("a write stays in flight: {fault:?}")));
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
    [2, 3, 4].into_iter().map(|block| {
        let unit = block * IO_UNIT as u32;
        let mut whole = crate::storage::wide_root(unit, false, Slot::B);
        whole.truncate(IO_UNIT);
        whole[IO_UNIT - 1] ^= 1;
        (u64::from(unit), whole)
    })
}

const SPANS: [&str; 4] = ["cold", "warm", "refused", "fallback"];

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

fn judged(kind: DeviceKind, spans: &[Span]) -> Result<(), String> {
    let (cold, fallback) = match kind {
        DeviceKind::Nvme => (8, 13),
        DeviceKind::Hdd | DeviceKind::Ebs => (5, 4),
    };
    if spans.len() != SPANS.len() {
        return Err(format!("{} attaches", spans.len()));
    }
    for (name, span) in SPANS.into_iter().zip(spans) {
        let counted = match name {
            "cold" => span.commands == cold,
            "fallback" => span.commands == fallback,
            _ => span.commands > 0,
        };
        let failed = [
            (!counted, "the open submitted another count of commands"),
            (
                (span.submitted, span.returned) != (span.commands, span.commands),
                "the timed count differs from the volume's",
            ),
            (
                span.least_load != Some(LOAD),
                "a submit met fewer load reads",
            ),
            (span.failed_loads > 0, "a load read failed"),
            (
                span.stale > 0,
                "a completion of no command reached the volume",
            ),
            (
                span.throttled == 0 && matches!(name, "warm" | "refused"),
                "the load met no throttled window",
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
                    .ok_or_else(|| format!("{}: 90 to 100 percent", named("BURST")))?,
            ),
            (_, _, None) => None,
            _ => return Err(format!("{}: a volume of kind hdd alone", named("BURST"))),
        };
        Ok(Self {
            commit: commit.ok_or_else(|| format!("{}: 40 hexadecimal digits", named("COMMIT")))?,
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
        let spans = SPANS.into_iter().zip(spans).map(|(name, span)| {
            serde_json::json!({
                "span": name,
                "commands": span.commands,
                "longest_wait_ns": span.longest.as_nanos() as u64,
                "length_ns": span.length.as_nanos() as u64,
                "throttled_windows": span.throttled,
                "queue_granted": span.queue,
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
            "load": LOAD,
            "spans": spans.collect::<Vec<_>>(),
            "refused": verdict.as_ref().err(),
        })
    }
}

fn cell<'a, 'l>(
    (env, arena, serial): (&'a Environment, &'a BufferArena<TestPlatform>, &str),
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
        serial: serial.to_owned(),
        run: "bootstrap-deadline".to_owned(),
        cycle: 1,
        bytes: BYTES,
        depth: QUEUE,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: None,
    };
    TimingRig::new(cell, move || began.elapsed().as_micros() as u64, load)
}

#[test]
#[ignore = "needs a cell: root, a disposable volume whose first 4 GiB the run overwrites, bound by kestrike-bind and named by KESTRIKE_MAPPINGS, and the KESTRIKE_DEADLINE_* values of the module's text"]
fn the_bootstrap_commands_are_timed() {
    let permitted = CpuSet::current();
    let (lock, env) = super::super::bound();
    // SAFETY: Any thread may call `sched_getcpu` to query its current CPU.
    let core = unsafe { libc::sched_getcpu() };
    let cpus = cpus_of(
        permitted,
        Ok(u32::try_from(core).expect("this thread's CPU")),
    )
    .unwrap();
    let nvme = (lock.mappings().unwrap().nvme).expect("the mappings record a volume");
    let given = Given::read(|name| std::env::var(name).ok(), &nvme).unwrap();
    let _label = assume_label(nvme.kind);
    let _gated = crate::storage::gated();
    let shape = shape(nvme.kind, (BYTES, given.keys), Some(cpus));
    let arena = arena(&shape, TestPlatform::linux()).unwrap();
    let dir = lock.state_dir().to_owned();
    let mut lock = OwnerLock(lock);
    let mut sessions = Sessions::new(&mut lock);
    let prefix = shape.prefix().unwrap();
    let load = prefix..prefix + LOADED;
    let began = Instant::now();
    let stand = (&env, &arena, nvme.serial.as_str());
    let mut zeroing = cell(
        stand,
        &*sessions.lock,
        VecDeque::new(),
        (began, load.clone()),
    );
    owner::zero(&mut zeroing, &dir, &shape, &mut || Ok(())).unwrap();
    write(&mut zeroing, filled(&arena, load.clone(), 0xA5)).unwrap();
    drop(zeroing);
    sessions.draw(3).unwrap();
    let drawn = std::mem::take(&mut sessions.drawn);
    let mut timing = cell(stand, &*sessions.lock, drawn, (began, load));
    let ended = measured(&mut timing, &dir, &shape).map_err(|cut| cut.what);
    let (spans, idle) = (timing.spans(), timing.rig.idle());
    drop(timing);
    let verdict = ended.and_then(|()| judged(nvme.kind, &spans));
    let record = given.record(&nvme, (&shape, &spans), &verdict);
    println!("observe: {record}");
    if let Some((env, arena)) = released_when(idle, (env, arena)) {
        finish(env, arena).unwrap();
    }
    verdict.unwrap();
}

impl<'a> Start<'a> for Sim<'a> {
    const WAIT: Patience = Self::PATIENCE;

    fn started(&mut self) -> Result<Self::Disk, Refused> {
        let disk = self.driver()?;
        if let (Some(reach), Some(control)) = (&self.reach, self.control()) {
            control.state_single_reach(reach.pair, reach.reach);
        }
        Ok(disk)
    }
}

fn simulated(kind: DeviceKind) -> Vec<Span> {
    let (pci, reach) = match kind {
        DeviceKind::Nvme => ((0x1d0f, 0xcd01), binding::Reach::Instance),
        _ => ((0x1d0f, 0x8061), binding::Reach::Attached),
    };
    let _sealed = (kind == DeviceKind::Nvme).then(|| OneBlock::hold(BlockWrite::Sealed));
    let _atomic = (kind != DeviceKind::Nvme).then(|| Unit::hold(16_384));
    let _label = assume_label(kind);
    let _gated = crate::storage::gated();
    let mut setup = crate::bind::authority_tests::Setup::new();
    let mut mappings = setup.lock.mappings().unwrap();
    let nvme = mappings.nvme.as_mut().unwrap();
    (nvme.kind, nvme.pci) = (kind, pci);
    if kind == DeviceKind::Nvme {
        nvme.serial = "AWS1F2E3D4C5B6A7980".into();
    }
    let held = setup.lock.directory().anchored().join("mappings");
    mappings.write(&held).unwrap();
    let dir = setup.state.clone();
    let shape = shape(kind, (256 << 20, KEYS), None);
    let arena = arena(&shape, TestPlatform::heap(4096)).unwrap();
    let mut sim = Sim::new(&arena, shape.bytes);
    sim.grant = Some(u32::from(QUEUE));
    let (lock, pair) = (&mut setup.lock, crate::storage::gate_fixture::own());
    sim.reach = Some(SingleReach {
        draw: Box::new(move || crate::soak::tenancy(lock, pair)),
        pair,
        reach,
        records: None,
        failed: None,
        closed: 0,
        turn: None,
    });
    let (prefix, mut now) = (shape.prefix().unwrap(), 0);
    let load = prefix..prefix + (1 << 20);
    let ticks = move || {
        now += 100;
        now
    };
    let mut rig = TimingRig::new(sim, ticks, load.clone());
    owner::zero(&mut rig, &dir, &shape, &mut || Ok(())).unwrap();
    write(&mut rig, filled(&arena, load, 0xA5)).unwrap();
    measured(&mut rig, &dir, &shape).unwrap();
    rig.spans()
}

fn counted(kind: DeviceKind, counts: [u64; 4]) {
    let spans = simulated(kind);
    judged(kind, &spans).unwrap();
    let submitted: Vec<u64> = spans.iter().map(|span| span.commands).collect();
    assert_eq!(submitted, counts);
}

#[test]
fn the_opens_over_a_sealed_area_time_every_counted_command() {
    counted(DeviceKind::Nvme, [8, 203, 416, 13]);
}

#[test]
fn the_opens_over_an_atomic_area_time_every_counted_command() {
    counted(DeviceKind::Hdd, [5, 15, 28, 4]);
}

#[test]
fn the_figure_is_the_longest_wait_from_an_accepted_submit_to_its_pick() {
    let delay = Duration::from_millis(50);
    let (arena, (disk, control)) = (volume_fixture::arena(), sim(config_for(7)));
    let timing = Timing::over(disk, None);
    let span = Rc::clone(&timing.span);
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(timing, &arena, 1, &mut budget)
        .ok()
        .unwrap();
    let block = || DeviceRange::new(0, IO_UNIT as u32).unwrap();
    let buffer = |kind| arena.acquire(kind).unwrap();
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    assert!(
        table
            .submit_write(buffer(PoolKind::ReceiveWrite), block())
            .is_err()
    );
    assert_eq!(span.borrow().commands, 0);
    table
        .submit_write(buffer(PoolKind::ReceiveWrite), block())
        .unwrap();
    control.tick(64);
    assert_eq!(control.deliverable(), 1);
    std::thread::sleep(delay);
    table.poll(&mut Vec::with_capacity(1));
    let longest = span.borrow().longest;
    assert!(longest >= delay, "{longest:?}");
    table
        .submit_read(buffer(PoolKind::ReadResponse), block())
        .unwrap();
    control.tick(64);
    table.poll(&mut Vec::with_capacity(1));
    let span = span.borrow();
    assert_eq!((span.commands, span.returned), (2, 2));
    assert!(span.longest >= delay && span.length >= delay, "{span:?}");
}

#[test]
fn a_device_lost_under_the_load_reaches_the_driver_s_stop() {
    let arena = volume_fixture::arena_with(4, 4 + LOAD as u32);
    let bytes = 0..1 << 20;
    let mut rig = TimingRig::new(Sim::new(&arena, 1 << 20), || 0, bytes.clone());
    rig.rig.grant = Some(u32::from(QUEUE));
    let loaded = |rig: &mut TimingRig<Sim<'_>>| {
        let load = Load::new(&arena, &bytes).unwrap();
        let mut disk = Timing::over(rig.rig.started().unwrap(), Some(load));
        disk.load.as_mut().unwrap().admitted = true;
        disk.refill();
        assert_eq!(disk.loads(), LOAD);
        disk
    };
    let mut disk = loaded(&mut rig);
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    rig.rig.control().unwrap().set_quiesce(QuiesceMode::Reset);
    rig.rig.control().unwrap().set_gone();
    assert_eq!((disk.quiesce(), disk.loads()), (QuiesceStatus::Stopped, 0));
    assert_eq!(rig.stop_driver(disk), Ok(()));
    let disk = loaded(&mut rig);
    rig.rig.control().unwrap().set_gone();
    let cut = rig.stop_driver(disk).unwrap_err();
    assert!(cut.what.contains("120 commands never returned"), "{cut:?}");
    assert_eq!((rig.rig.stops, rig.rig.contained), (2, 0));
}

#[test]
fn the_timing_driver_passes_its_driver_s_reach_drained_word_and_loss_through() {
    reports::<Timing<'_, SimDisk>>(|| {
        let (disk, control) = sim(config_for(7));
        Subject::simulated(Timing::over(disk, None), control)
    });
    let (arena, (disk, control)) = (volume_fixture::arena(), sim(config_for(7)));
    let timing = Timing::over(disk, None);
    assert!(timing.single_reach().is_none());
    let pair = crate::storage::gate_fixture::own();
    control.state_single_reach(pair, binding::Reach::Attached);
    let stated = timing
        .single_reach()
        .map(|stated| (stated.own(), stated.reach()));
    assert_eq!(stated, Some((pair, binding::Reach::Attached)));
    let (disk, control) = sim(config_for(7));
    let timing = Timing::over(disk, None);
    let mut budget = EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(timing, &arena, 2, &mut budget)
        .ok()
        .unwrap();
    for _ in 0..2 {
        let buffer = arena.acquire(PoolKind::ReadResponse).unwrap();
        let block = DeviceRange::new(0, IO_UNIT as u32).unwrap();
        table.submit_read(buffer, block).unwrap();
    }
    control.tick(64);
    let mut polled = || table.poll(&mut Vec::with_capacity(1));
    let (first, second) = (polled(), polled());
    assert_eq!((first.delivered, first.drained), (1, false));
    assert_eq!((second.delivered, second.drained), (1, true));
}

#[test]
fn the_verdict_refuses_each_run_outside_the_gate() {
    let held = |commands| Span {
        commands,
        returned: commands,
        submitted: commands,
        least_load: Some(LOAD),
        throttled: 1,
        longest: Duration::from_millis(7500),
        ..Span::default()
    };
    let kind = DeviceKind::Nvme;
    let spans = || [8, 203, 416, 13].map(held);
    assert_eq!(judged(kind, &spans()), Ok(()));
    assert_eq!(judged(DeviceKind::Hdd, &[5, 15, 28, 4].map(held)), Ok(()));
    assert!(judged(DeviceKind::Hdd, &spans()).is_err());
    assert!(judged(kind, &spans()[1..]).is_err());
    type Fault = fn(&mut Span);
    let faults: [(&str, Fault); 9] = [
        ("differs", |span| span.submitted += 1),
        ("differs", |span| span.returned -= 1),
        ("another count", |span| {
            (span.commands, span.submitted, span.returned) = (0, 0, 0)
        }),
        ("fewer load reads", |span| span.least_load = Some(LOAD - 1)),
        ("fewer load reads", |span| span.least_load = None),
        ("load read failed", |span| span.failed_loads = 1),
        ("no command", |span| span.stale = 1),
        ("throttled", |span| span.throttled = 0),
        ("margin", |span| span.longest += Duration::from_nanos(1)),
    ];
    for (why, fault) in faults {
        for at in 0..SPANS.len() {
            let mut spans = spans();
            fault(&mut spans[at]);
            let unloaded = why == "throttled" && matches!(SPANS[at], "cold" | "fallback");
            let verdict = judged(kind, &spans);
            let refused = (verdict.as_ref()).is_err_and(|verdict| verdict.contains(why));
            assert_eq!(refused, !unloaded, "{why} at {}: {verdict:?}", SPANS[at]);
        }
    }
}

#[test]
fn a_run_starts_with_its_commit_a_bounded_key_count_and_the_burst_balance_of_an_st1_volume() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let (nvme, hdd) = ((DeviceKind::Nvme, 0xcd01), (DeviceKind::Hdd, 0x8061));
    let cases = [
        (nvme, commit, None, None, true),
        (nvme, commit, Some("131072"), None, true),
        (nvme, commit, Some("131073"), None, false),
        (nvme, commit, Some("32767"), None, false),
        (nvme, &commit[1..], None, None, false),
        (nvme, commit, None, Some("95"), false),
        (hdd, commit, None, Some("90"), true),
        (hdd, commit, None, Some("89.9"), false),
        (hdd, commit, None, Some("NaN"), false),
        (hdd, commit, None, None, false),
        ((DeviceKind::Hdd, 0xcd02), commit, None, Some("95"), false),
    ];
    for ((kind, device), commit, keys, burst, admitted) in cases {
        let mut nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
        (nvme.kind, nvme.pci) = (kind, (0x1d0f, device));
        let var = |name: &str| match name {
            "KESTRIKE_DEADLINE_COMMIT" => Some(commit.to_owned()),
            "KESTRIKE_DEADLINE_KEYS" => keys.map(str::to_owned),
            "KESTRIKE_DEADLINE_BURST" => burst.map(str::to_owned),
            _ => None,
        };
        let given = Given::read(var, &nvme).map(|given| given.keys);
        let case = (kind, device, commit, keys, burst);
        assert_eq!(given.is_ok(), admitted, "{case:?}: {given:?}");
        if let Ok(keys) = given {
            let shape = shape(kind, (BYTES, keys), None);
            assert_eq!(dry_checked(&shape, Arena::Cell), Ok(()), "{case:?}");
        }
    }
}

#[test]
fn a_run_s_record_states_each_span_s_own_figure_and_the_refusal() {
    let nvme = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let given = Given {
        commit: "c".repeat(40),
        keys: KEYS,
        burst: None,
    };
    let spans = [1, 2, 3, 4].map(|at| Span {
        commands: at,
        longest: Duration::from_nanos(10 + at),
        length: Duration::from_nanos(20 + at),
        throttled: 30 + at,
        queue: 128,
        ..Span::default()
    });
    let shape = shape(DeviceKind::Hdd, (BYTES, KEYS), None);
    let refused = Err("why".to_owned());
    let record = given.record(&nvme, (&shape, &spans), &refused);
    let span = |at: u64, name: &str| {
        serde_json::json!({
            "span": name,
            "commands": at,
            "longest_wait_ns": 10 + at,
            "length_ns": 20 + at,
            "throttled_windows": 30 + at,
            "queue_granted": 128,
        })
    };
    let named = ["cold", "warm", "refused", "fallback"];
    let stated: Vec<_> = (1..).zip(named).map(|(at, name)| span(at, name)).collect();
    assert_eq!(record["spans"], serde_json::Value::from(stated));
    let run =
        ["commit", "keys", "buffer_bytes", "queue_asked", "refused"].map(|name| &record[name]);
    let stated = serde_json::json!(["c".repeat(40), 32_768, 262_144, 128, "why"]);
    assert_eq!(serde_json::json!(run), stated);
    assert!(given.record(&nvme, (&shape, &spans), &Ok(()))["refused"].is_null());
}
