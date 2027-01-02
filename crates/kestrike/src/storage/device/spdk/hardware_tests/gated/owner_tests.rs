use std::cell::Cell;
use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::thread::LocalKey;
use std::time::{Duration, Instant};

use super::super::cell::binding::{
    Host as DeviceHost, OwnerLock as DeviceLock, RecordStep, SCRIPT, Script, Scripted,
};
use super::super::cell::cap::Capped;
use super::super::cell::commands::{Put, put};
use super::super::cell::device::Spdk;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::Class;
use super::super::cell::owner::{CellRig, ENGINE_BUDGET, FORM, MARKED, Opened, Refused, Shape};
use super::super::cell::sim::Sim;
use super::super::cell::state;
use super::owner::{
    Admitting, Attacher, BOUNDS, Direct, Gated, Inside, Publisher, Recorded, Stored, Tenured,
    admitted, boot_clock, boot_ticks, endpoint, receive_buffers, records, tenure,
};
use super::sizing::{self, Pattern, Wide};
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{Setup, owner_records, owner_setup};
use crate::failover::attachments::InstanceId;
use crate::failover::evidence::Pair;
use crate::failover::poll::Holder;
use crate::failover::records::{
    AttachmentEvent, EventKind, Host, ShardRecord, VolumeId, VolumeRecord, VolumeState,
};
use crate::storage::device::sim::SimDisk;
use crate::storage::gate_fixture::{self, Control, Reserving, registry, reserving_as};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::{
    BootClock, BufferArena, CommandTable, DeviceRange, Disk, EngineBudget, IO_UNIT, Operation,
    PoolKind, Refusal, ReservationLimits, ServingAuthority, ServingClock,
};

thread_local! {
    static ALONE: Cell<Option<crate::bind::DeviceKind>> = const { Cell::new(None) };
}

pub(super) struct Reached {
    earlier: Option<crate::bind::DeviceKind>,
    _supplied: crate::storage::device::Assumed,
}

impl Drop for Reached {
    fn drop(&mut self) {
        ALONE.set(self.earlier);
    }
}

pub(super) fn reached_by_one_host(kind: crate::bind::DeviceKind) -> Reached {
    Reached {
        earlier: ALONE.replace(Some(kind)),
        _supplied: crate::storage::device::assume_supplies(kind),
    }
}

pub(super) fn entry(kind: crate::bind::DeviceKind) -> crate::bind::NvmeBinding {
    use crate::bind::DeviceKind;
    let sample = crate::bind::mappings_tests::sample(None).nvme.unwrap();
    let pci = match kind {
        DeviceKind::Nvme => (0x1d0f, 0xcd01),
        DeviceKind::Ebs | DeviceKind::Hdd => sample.pci,
    };
    crate::bind::NvmeBinding {
        kind,
        pci,
        ..sample
    }
}

pub(super) fn alone() -> Option<crate::bind::NvmeBinding> {
    ALONE.get().map(entry)
}

pub(super) fn bind_alone(setup: &Setup) {
    if let Some(mapped) = alone() {
        let mappings = crate::bind::Mappings {
            nvme: Some(mapped),
            ..crate::bind::mappings_tests::sample(None)
        };
        mappings.write(&setup.state.join("mappings")).unwrap();
    }
}

pub(super) const WATCHDOG: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unstopped {
    Never,
    Marked,
    AtStop,
    AtConnect,
}

pub(super) struct Doubled {
    pub(super) registry: Control,
    limits: ReservationLimits,
    pinned: Option<Pair>,
    unstopped: Unstopped,
    issues: Cell<u32>,
    gate_refused: Option<Refused>,
    /// Runs in the second call of `issued`, which is the first connect's where the preflight made the first,
    /// ahead of the connect's own checks and of the driver's start.
    at_connect: Option<Box<dyn Fn()>>,
}

impl Doubled {
    pub(super) fn registry(&self) -> &Control {
        &self.registry
    }

    pub(super) fn new() -> Self {
        Self {
            registry: registry(),
            limits: ReservationLimits::new(8, 2, 1_000_000, 1_000_000).unwrap(),
            pinned: None,
            unstopped: Unstopped::Never,
            issues: Cell::new(0),
            gate_refused: None,
            at_connect: None,
        }
    }

    /// A double whose drivers state `limits`.
    pub(super) fn limited(limits: ReservationLimits) -> Self {
        Self {
            limits,
            ..Self::new()
        }
    }

    /// The double of a rig whose driver's stop is never proven.
    pub(super) fn unproven_at_stop() -> Self {
        Self {
            unstopped: Unstopped::AtStop,
            ..Self::new()
        }
    }

    /// A double over this one's registry whose stop reads as this one's.
    pub(super) fn again(&self) -> Self {
        Self {
            registry: Rc::clone(&self.registry),
            unstopped: self.unstopped,
            ..Self::new()
        }
    }
}

pub(super) trait Made: for<'a> Inside<'a, Sim<'a>> + Sized {
    fn made() -> Self;
}

impl Made for Doubled {
    fn made() -> Self {
        Self::new()
    }
}

impl<'a> Inside<'a, Sim<'a>> for Doubled {
    type Inner = Reserving;

    fn limits(&self) -> ReservationLimits {
        self.limits
    }

    fn issued(&self, _: &Sim<'a>, caller: Pair) -> Pair {
        self.issues.set(self.issues.get() + 1);
        if let Some(hook) = (self.at_connect.as_ref()).filter(|_| self.issues.get() == 2) {
            hook();
        }
        self.pinned.unwrap_or(caller)
    }

    fn gated(&mut self, rig: &mut Sim<'a>) -> Result<Capped<SimDisk>, Refused> {
        match self.gate_refused.clone() {
            Some(refused) => Err(refused),
            None => rig.driver(),
        }
    }

    fn fresh(
        &mut self,
        rig: &mut Sim<'a>,
        _: &FreshRecords<'_>,
        _: Admitting,
        _: &Stored,
    ) -> Result<(Capped<SimDisk>, Attacher), Refused> {
        self.gated(rig).map(|disk| (disk, Attacher::Rig))
    }

    fn binds(&self, _: &Sim<'a>, _: &FreshRecords<'_>) -> Result<(), String> {
        Ok(())
    }

    fn unproven(&self, rig: &Sim<'a>) -> bool {
        match self.unstopped {
            Unstopped::Never => false,
            Unstopped::Marked => true,
            Unstopped::AtStop => rig.stops > 0,
            Unstopped::AtConnect => self.issues.get() > 1,
        }
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, pair: Pair) -> Capped<Reserving> {
        let bytes = capped.geometry().capacity;
        let issued = self.pinned.unwrap_or(pair);
        let doubled = reserving_as(capped.into_inner(), &self.registry, issued, 1)
            .with_limits(self.limits)
            .with_medium_open();
        Capped::new(doubled, bytes).unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }

    fn unwrap(&mut self, disk: Capped<Reserving>) -> Capped<SimDisk> {
        let bytes = disk.geometry().capacity;
        Capped::new(disk.into_inner().into_disk(), bytes)
            .unwrap_or_else(|_| panic!("the cap of a capped disk"))
    }
}

pub(super) fn shape() -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: vec![
            Class {
                metadata: 64,
                body: 4096,
            },
            Class {
                metadata: 256,
                body: 200_000,
            },
        ],
        concurrency: 4,
        record: None,
        cpus: None,
    }
}

/// `shape` at the PUT width of its own concurrency: a shape a case builds by hand states its workload's concurrency itself.
pub(super) fn widened(shape: &Shape) -> Wide<'_> {
    Wide {
        shape,
        width: shape.concurrency,
        cut: None,
    }
}

/// A shape the sizing's layout admits and its storage refuses: half the fixture's bytes hold neither the resident pattern nor the headroom watermark.
fn starved() -> Shape {
    Shape {
        bytes: shape().bytes / 2,
        ..shape()
    }
}

pub(super) const PATTERN: Pattern = Pattern {
    fills: 24,
    invalidations: 8,
};

fn own() -> Pair {
    crate::failover::fresh::tests::own()
}

fn mismatched() -> [Pair; 3] {
    let foreign = gate_fixture::foreign();
    let keyed = Pair {
        exhid: own().exhid,
        key: foreign.key,
    };
    let hosted = Pair {
        exhid: foreign.exhid,
        key: own().key,
    };
    [foreign, keyed, hosted]
}

struct Flag(&'static LocalKey<Cell<bool>>, bool);

impl Flag {
    fn set(key: &'static LocalKey<Cell<bool>>) -> Self {
        Self(key, key.with(|flag| flag.replace(true)))
    }
}

impl Drop for Flag {
    fn drop(&mut self) {
        let was = self.1;
        self.0.with(|flag| flag.set(was));
    }
}

/// `Done` signals the thread that polls its flag when the block that holds the guard returns or unwinds.
struct Done<'f>(&'f AtomicBool);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

pub(super) fn rig(arena: &BufferArena<TestPlatform>) -> (Sim<'_>, Rc<Cell<u32>>) {
    let mut rig = Sim::new(arena, shape().bytes);
    let drivers = Rc::new(Cell::new(0));
    let counted = Rc::clone(&drivers);
    rig.watch = Some(Box::new(move |control| {
        if control.is_some() {
            counted.set(counted.get() + 1);
        }
    }));
    (rig, drivers)
}

pub(super) struct Run<'r> {
    pub(super) ordinal: u64,
    pub(super) pair: Pair,
    pub(super) pattern: Pattern,
    pub(super) keys: u64,
    pub(super) stopped: bool,
    pub(super) patience_us: u64,
    pub(super) ceiling_ns: u64,
    pub(super) limit_s: u64,
    pub(super) opened: &'r dyn Fn(&Setup),
    pub(super) ticks_ns: &'r dyn Fn() -> Option<u64>,
    pub(super) serving_clock: &'r dyn Fn() -> Box<dyn ServingClock>,
    pub(super) timed: bool,
    pub(super) time: crate::host::time_namespace::Source<'r>,
    pub(super) clock_us: &'r dyn Fn() -> Option<u64>,
    pub(super) publish: &'r Publisher<'r>,
    pub(super) shape: Shape,
    /// The PUT width the tenure's `Gated` carries; the shape's own concurrency where it is `None`.
    pub(super) width: Option<u32>,
    pub(super) stop: Option<&'r AtomicBool>,
    pub(super) requested: Option<&'r AtomicBool>,
    /// The live stop the tenure's `Gated` reads; the rig's `requested` flag where it is `None`.
    pub(super) asked: Option<&'r dyn Fn() -> bool>,
    pub(super) local: Option<FreshRecords<'r>>,
    pub(super) stops_at_open: bool,
    pub(super) launch: Option<String>,
    pub(super) clock: super::clock::Source<'r>,
    pub(super) intake: &'r dyn Fn() -> bool,
    /// The creator of the endings record's file that the tenure's `Gated` carries; `None` arms no record.
    pub(super) endings: Option<&'r super::endings::Create<'r>>,
    pub(super) successor: Option<&'r super::successor::Taking>,
    /// The tenure runs its store lane and its recovery helpers on threads of their own, as a cell's owner does.
    pub(super) threaded: bool,
}

pub(super) const SEED: u64 = 0x6761_7465_6400_0001;
pub(super) const KEYS: u64 = 12;
pub(super) const LIMIT_S: u64 = 60;

/// The largest advance between two consecutive readings of a clock under [`Pace`], in microseconds.
pub(super) const PACE_US: u64 = 10_000;

/// [`Pace::read`] returns `clock` on the first call. Each later call adds the capped advance to the previous
/// reading, saturating at `u64::MAX`. One thread calls `read`. [`Pace::spent`] returns the saturating sum of the
/// capped advances and the advance of `clock` since the last `read`, and 0 ahead of the first `read`. A concurrent
/// call to `spent` can observe `last` and `counted` from different stages of a `read`.
#[derive(Default)]
pub(super) struct Pace {
    begun: AtomicBool,
    first: AtomicU64,
    last: AtomicU64,
    counted: AtomicU64,
}

impl Pace {
    pub(super) fn read(&self, clock: u64, cap: u64) -> u64 {
        if !self.begun.load(Ordering::Acquire) {
            self.first.store(clock, Ordering::Release);
            self.last.store(clock, Ordering::Release);
            // The release store to `begun` publishes the initialized `last` to a `spent` whose acquire load reads `true`.
            self.begun.store(true, Ordering::Release);
        }
        let was = self.last.swap(clock, Ordering::AcqRel);
        let counted = self.counted.load(Ordering::Acquire);
        let counted = counted.saturating_add(clock.saturating_sub(was).min(cap));
        self.counted.store(counted, Ordering::Release);
        (self.first.load(Ordering::Acquire)).saturating_add(counted)
    }

    pub(super) fn spent(&self, clock: u64) -> u64 {
        if !self.begun.load(Ordering::Acquire) {
            return 0;
        }
        let since = clock.saturating_sub(self.last.load(Ordering::Acquire));
        (self.counted.load(Ordering::Acquire)).saturating_add(since)
    }
}

#[derive(Default)]
pub(super) struct Paced {
    boot: BootClock,
    pace: Pace,
}

impl Paced {
    pub(super) fn open() -> Box<dyn ServingClock> {
        Box::new(Self::default())
    }

    fn paced(&self, boot: u64) -> u64 {
        self.pace.read(boot, PACE_US)
    }
}

#[derive(Default)]
pub(super) struct PacedTicks(Pace);

impl PacedTicks {
    pub(super) fn read(&self) -> Option<u64> {
        boot_ticks().map(|boot| self.0.read(boot, PACE_US * 1_000))
    }

    pub(super) fn spent(&self) -> Duration {
        boot_ticks().map_or(Duration::MAX, |boot| {
            Duration::from_nanos(self.0.spent(boot))
        })
    }
}

impl ServingClock for Paced {
    fn now_us(&self) -> Option<u64> {
        self.boot.now_us().map(|boot| self.paced(boot))
    }

    fn clear_suspend(&mut self) {
        self.boot.clear_suspend();
    }
}

impl Run<'_> {
    pub(super) fn of(ordinal: u64) -> Self {
        Self {
            ordinal,
            pair: own(),
            pattern: PATTERN,
            keys: KEYS,
            stopped: false,
            patience_us: 10_000_000,
            ceiling_ns: super::owner::TIME_CEILING_NS,
            limit_s: LIMIT_S,
            opened: &|_| {},
            ticks_ns: &boot_ticks,
            serving_clock: &boot_clock,
            timed: true,
            time: crate::host::time_namespace::Source::INITIAL,
            clock_us: &super::super::cell::measure::clock_us,
            publish: &put,
            shape: shape(),
            width: None,
            stop: None,
            requested: None,
            asked: None,
            local: None,
            stops_at_open: true,
            launch: None,
            clock: super::clock::Provider::Scripted.source(),
            intake: &|| true,
            endings: None,
            successor: None,
            threaded: false,
        }
    }
}

pub(super) fn tenured_by<'a, R, W>(
    rig: &mut R,
    doubled: &mut W,
    setup: &Setup,
    run: Run<'_>,
) -> Tenured
where
    R: CellRig<'a>,
    W: Inside<'a, R>,
{
    let (owned, asked) = (AtomicBool::new(run.stopped), AtomicBool::new(false));
    let stop = run.stop.unwrap_or(&owned);
    let requested = run.requested.unwrap_or(&asked);
    let flagged = || requested.load(Ordering::Acquire);
    let stop_asked = run.asked.unwrap_or(&flagged);
    let (done, fired) = (AtomicBool::new(false), AtomicBool::new(false));
    let opened = || {
        (run.opened)(setup);
        if run.stops_at_open {
            requested.store(true, Ordering::Release);
        }
    };
    let shape = run.shape.clone();
    let wide = Wide {
        width: run.width.unwrap_or(shape.concurrency),
        shape: &shape,
        cut: None,
    };
    let _inline = (!run.threaded).then(|| Flag::set(&crate::storage::INLINE_RECOVERY));
    // The watchdog counts at most `PACE_US` microseconds between successive calls to `ticks_ns` during `tenure`,
    // and the whole span since the last call.
    let (started, turned) = (Instant::now(), Pace::default());
    let at_us = || u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
    turned.read(0, PACE_US);
    let turn = run.ticks_ns;
    let ticks = || {
        turned.read(at_us(), PACE_US);
        turn()
    };
    let tenured = std::thread::scope(|threads| {
        threads.spawn(|| {
            while !done.load(Ordering::Acquire) {
                if Duration::from_micros(turned.spent(at_us())) > WATCHDOG {
                    fired.store(true, Ordering::Release);
                    requested.store(true, Ordering::Release);
                    stop.store(true, Ordering::Release);
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let _done = Done(&done);
        tenure(
            rig,
            doubled,
            Gated {
                ordinal: run.ordinal,
                pair: run.pair,
                local: run.local.unwrap_or_else(|| owner_records(setup)),
                shape: &wide,
                pattern: run.pattern,
                seed: SEED,
                keys: run.keys,
                requested,
                stop,
                stop_asked,
                limit_s: run.limit_s,
                patience_us: run.patience_us,
                ceiling_ns: run.ceiling_ns,
                opened: &opened,
                intake: run.intake,
                ticks_ns: &ticks,
                serving_clock: run.serving_clock,
                clock_us: run.clock_us,
                timed: &|| run.timed,
                time: &run.time,
                publish: run.publish,
                launch: run.launch.clone(),
                endings: run.endings,
                successor: run.successor,
                clock: run.clock,
            },
        )
    });
    assert!(
        !fired.load(Ordering::Acquire),
        "the tenure outlived {WATCHDOG:?}: {tenured:?}"
    );
    tenured
}

fn tenure_of(rig: &mut Sim<'_>, doubled: &mut Doubled, setup: &Setup, ordinal: u64) -> Tenured {
    tenured_by(rig, doubled, setup, Run::of(ordinal))
}

pub(super) fn record(setup: &Setup, name: &str) -> serde_json::Value {
    record_in(&setup.state, name)
}

fn record_in(dir: &std::path::Path, name: &str) -> serde_json::Value {
    let text = state::read(dir, name).unwrap().expect(name);
    serde_json::from_str(text.strip_suffix('\n').unwrap()).unwrap()
}

fn no_store(setup: &Setup) -> bool {
    no_store_in(&setup.state)
}

fn no_store_in(state: &std::path::Path) -> bool {
    absent(&state.join(crate::soak::STORE_DIR))
}

fn absent(path: &std::path::Path) -> bool {
    match std::fs::symlink_metadata(path) {
        Ok(_) => false,
        Err(error) if error.kind() == io::ErrorKind::NotFound => true,
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

fn store_records(setup: &Setup) -> BTreeMap<String, Vec<u8>> {
    store_in(&setup.state)
}

fn store_in(state: &std::path::Path) -> BTreeMap<String, Vec<u8>> {
    let store = state.join(crate::soak::STORE_DIR);
    match std::fs::symlink_metadata(&store) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return BTreeMap::new(),
        entry => assert!(
            entry.unwrap().file_type().is_dir(),
            "the store is no directory"
        ),
    }
    let entries = std::fs::read_dir(&store).unwrap();
    let limit = crate::storage::store::ITEM_LIMIT * 4;
    (entries.map(Result::unwrap))
        .map(|entry| entry.file_name().into_string().unwrap())
        .filter(|name| name != "watermark")
        .map(|name| {
            let bytes = state::read_bounded(&store, &name, limit)
                .unwrap()
                .expect("a listed entry");
            assert!(bytes.len() <= limit, "{name} is longer than {limit} bytes");
            (name, bytes)
        })
        .collect()
}

pub(super) fn shard_record(setup: &Setup) -> ShardRecord {
    *shard_read(setup).value()
}

pub(super) fn shard_read(setup: &Setup) -> crate::storage::store::Read<ShardRecord> {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    client.read::<ShardRecord>(Key::Shard(shard)).unwrap()
}

pub(super) fn seeded_for(setup: &Setup, change: impl FnOnce(&mut ShardRecord), volume: bool) {
    seeded_with(setup, |shard, _| change(shard), (true, volume));
}

fn seeded_with(
    setup: &Setup,
    change: impl FnOnce(&mut ShardRecord, &mut VolumeRecord),
    (shard_too, volume): (bool, bool),
) {
    let (mut client, (shard, host, namespace)) = crate::soak::gated_client(&setup.lock).unwrap();
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let holder = Holder {
        volume: VolumeId::new(&binding.volume).unwrap(),
        host,
        instance: InstanceId::new(&binding.instance).unwrap(),
    };
    let sized = sizing::sized(&widened(&shape()), PATTERN, &BOUNDS).unwrap();
    let (mut shard_record, mut volume_record): (ShardRecord, VolumeRecord) =
        records((shard, &holder, namespace), &sized);
    change(&mut shard_record, &mut volume_record);
    if shard_too {
        client.create_shard(shard_record).unwrap();
    }
    if volume {
        let key = Key::Volume(volume_record.volume);
        client.create(key, volume_record).unwrap();
    }
}

/// A pattern of one key needs a page of four entries, 19 + 48 x 4 = 211 bytes, which the sizing of a shape of one key
/// states, and the creation of a shard of one page asks the page of 64 entries, 19 + 48 x 64 = 3,091 bytes. The
/// record that the seed builds takes the larger: 3,091 bytes over that sizing's 211, which the act creates, and the
/// fixture's own 4,627 bytes, the page of 24 keys' 96 entries.
#[test]
fn the_seed_s_record_takes_the_least_page_of_a_creation_where_its_pattern_needs_less() {
    let setup = owner_setup();
    let (client, (shard, host, namespace)) = crate::soak::gated_client(&setup.lock).unwrap();
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let holder = Holder {
        volume: VolumeId::new(&binding.volume).unwrap(),
        host,
        instance: InstanceId::new(&binding.instance).unwrap(),
    };
    let one_key = Shape { keys: 1, ..shape() };
    let few = sizing::sized(&widened(&one_key), PATTERN, &BOUNDS).unwrap();
    assert_eq!(few.page_cap.get(), 211);
    let sized = sizing::sized(&widened(&shape()), PATTERN, &BOUNDS).unwrap();
    let (record, volume) = records((shard, &holder, namespace), &few);
    let (fixture, _) = records((shard, &holder, namespace), &sized);
    assert_eq!(
        (record.page_cap.get(), fixture.page_cap.get()),
        (3_091, 4_627)
    );
    let era = crate::failover::records::ERA;
    let mut act = crate::failover::reconcile::Reconciler::new(client);
    let created = act.create_first(record, volume.layout, era, None);
    assert_eq!(created.map(|read| *read.value()), Ok(record));
}

/// A store that the rig seeded for 8 keys ahead of the least of a creation stands with one page of the 32 entries
/// that 8 keys take, 19 + 48 x 32 = 1,555 bytes, under the 3,091 that a creation asks. The start holds a standing
/// record to its workload's need alone, which the sizing states, so the store opens fresh.
#[test]
fn a_standing_store_of_one_page_under_the_least_of_a_creation_opens_for_the_workload_it_was_sized_for()
 {
    let eight = Shape { keys: 8, ..shape() };
    let sized = sizing::sized(&widened(&eight), PATTERN, &BOUNDS).unwrap();
    assert_eq!(sized.page_cap.get(), 1_555);
    let setup = owner_setup();
    let standing = |record: &mut ShardRecord, volume: &mut VolumeRecord| {
        record.page_cap = sized.page_cap;
        volume.layout = sized.layout;
    };
    seeded_with(&setup, standing, (true, true));
    let arena = eight.arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let run = Run {
        shape: eight,
        keys: 8,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{tenured:?}"
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));
    assert_eq!(shard_record(&setup).page_cap.get(), 1_555);
}

#[test]
fn a_paced_reading_adds_the_boot_clock_s_advance_up_to_the_pace() {
    let clock = Paced::default();
    let start = 5_000_000;
    assert_eq!(clock.paced(start), start, "the first reading");
    assert_eq!(clock.paced(start + 400), start + 400, "below the pace");
    let even = start + 400 + PACE_US;
    assert_eq!(clock.paced(even), even, "an advance of the pace");
    let stalled = even + 1_100_000;
    assert_eq!(clock.paced(stalled), even + PACE_US, "a span of 1.1 s");
    assert_eq!(
        clock.paced(stalled + 7),
        even + PACE_US + 7,
        "the advance since the boot clock's last reading"
    );
    assert_eq!(
        clock.paced(stalled),
        even + PACE_US + 7,
        "a boot reading below the last"
    );
}

#[test]
fn a_pace_spends_its_capped_advances_and_the_whole_span_since_its_last_reading() {
    let pace = Pace::default();
    assert_eq!(pace.spent(900), 0, "ahead of the first reading");
    assert_eq!(pace.read(1_000, 10), 1_000, "the first reading");
    assert_eq!(pace.spent(1_250), 250, "the span since the last reading");
    assert_eq!(pace.read(1_250, 10), 1_010, "a reading caps that span");
    assert_eq!((pace.spent(1_250), pace.spent(1_254)), (10, 14));
    assert_eq!(pace.spent(1_200), 10, "a clock below the last reading");
    assert_eq!(pace.read(1_254, 10), 1_014, "an advance below the cap");
}

/// `spent(CLOCK)` returns 0 before the first `read` and 0 after `read(CLOCK, _)`, so a concurrent call during
/// that `read` returns 0.
#[test]
fn a_thread_beside_a_pace_s_first_reading_reads_nothing_spent_at_that_reading_s_clock() {
    const CLOCK: u64 = 1 << 40;
    let paces: Vec<Pace> = (0..1 << 18).map(|_| Pace::default()).collect();
    let read = AtomicUsize::new(0);
    let most = std::thread::scope(|threads| {
        let beside = threads.spawn(|| {
            let mut most = 0;
            while let Some(pace) = paces.get(read.load(Ordering::Acquire)) {
                most = most.max(pace.spent(CLOCK));
            }
            most
        });
        for (index, pace) in paces.iter().enumerate() {
            pace.read(CLOCK, PACE_US);
            read.store(index + 1, Ordering::Release);
        }
        beside.join().unwrap()
    });
    assert_eq!(most, 0, "the most a thread beside a first reading read");
}

struct Counted(BootClock, Rc<Cell<u32>>);

impl ServingClock for Counted {
    fn now_us(&self) -> Option<u64> {
        self.1.set(self.1.get() + 1);
        self.0.now_us()
    }

    fn clear_suspend(&mut self) {
        self.0.clear_suspend();
    }
}

struct Leapt(BootClock, Rc<Cell<u64>>);

impl ServingClock for Leapt {
    fn now_us(&self) -> Option<u64> {
        self.0.now_us().map(|boot| boot + self.1.get())
    }

    fn clear_suspend(&mut self) {
        self.0.clear_suspend();
    }
}

#[test]
fn a_tenure_opens_the_serving_clock_of_its_run_once_and_reads_it() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (opened, readings) = (Cell::new(0_u32), Rc::new(Cell::new(0_u32)));
    let open = || -> Box<dyn ServingClock> {
        opened.set(opened.get() + 1);
        Box::new(Counted(BootClock::default(), Rc::clone(&readings)))
    };
    let run = Run {
        serving_clock: &open,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(opened.get(), 1, "{tenured:?}");
    assert!(readings.get() > 0, "{tenured:?}");
}

/// Each turn of the fill blocks the owner's thread for one and a half report deadlines of the device double.
#[test]
fn a_fill_whose_turns_outlast_the_report_deadline_is_acknowledged_inside_the_window_and_errs_past_it()
 {
    use super::super::cell::channel::Replied;
    use super::ops::{Link, Plant};
    use super::ops_tests::{fill, replied, served};
    let floor = super::owner::DEADLINE_FLOOR_US;
    let stall = Duration::from_micros(floor + floor / 2);
    let ahead = Rc::new(Cell::new(0_u64));
    let filled = |serving_clock: &dyn Fn() -> Box<dyn ServingClock>, leap_us: u64| {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled {
            limits: ReservationLimits::new(8, 2, floor, floor).unwrap(),
            ..Doubled::new()
        };
        let leaping = Rc::clone(&ahead);
        let link: Link = Box::new(move |(request, ended), _| {
            if request.is_some() && ended.is_none() {
                std::thread::sleep(stall);
                leaping.set(leaping.get() + leap_us);
            }
        });
        let run = Run {
            serving_clock,
            ..Run::of(1)
        };
        let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
        let plant = Plant {
            link: Some(link),
            seen: Some(Rc::clone(&seen)),
            ..Plant::default()
        };
        let rigged = (&mut rig, &mut doubled, &setup);
        let (tenured, replies) = served(rigged, run, plant, &[fill(12, 1, 0)]);
        let seen = seen.borrow().clone();
        (replied(&replies), seen, tenured)
    };
    let (paced, seen, tenured) = filled(&Paced::open, 0);
    assert_eq!(paced, [Replied::Acked], "{seen:?} {tenured:?}");
    let (boot, seen, tenured) = filled(&boot_clock, 0);
    assert_eq!(boot, [Replied::Acked], "{seen:?} {tenured:?}");
    let leapt =
        || -> Box<dyn ServingClock> { Box::new(Leapt(BootClock::default(), Rc::clone(&ahead))) };
    let (past, seen, tenured) = filled(&leapt, super::owner::WINDOW_US + 1);
    assert_eq!(past, [Replied::Error], "{seen:?} {tenured:?}");
}

#[test]
fn each_run_that_states_a_patience_of_200_ms_opens_the_paced_clock() {
    let files = [
        ("commands_tests.rs", include_str!("commands_tests.rs")),
        ("reading_tests.rs", include_str!("reading_tests.rs")),
        ("crash_tests.rs", include_str!("crash_tests.rs")),
        ("crash_tests/point.rs", include_str!("crash_tests/point.rs")),
        ("instants_tests.rs", include_str!("instants_tests.rs")),
    ];
    for (name, text) in files {
        let runs: Vec<&str> = (text.split("let run = Run {").skip(1))
            .filter_map(|rest| rest.split_once("};\n"))
            .map(|(run, _)| run)
            .filter(|run| run.contains("200_000"))
            .collect();
        assert_eq!(runs.len(), 1, "{name}: {runs:?}");
        // The turns' clock ends its closure, also behind a hook of the run's own.
        let clocks = "\n            serving_clock: &Paced::open,\n            ticks_ns: &|| ";
        let ticks = (runs[0].split_once(clocks))
            .and_then(|(_, ticks)| ticks.split_once(",\n            "))
            .map(|(ticks, _)| ticks.trim_end_matches(['}', ' ', '\n']));
        let paced = ticks.is_some_and(|ticks| ticks.ends_with("turns.read()"));
        assert!(paced, "{name}: {}", runs[0]);
    }
}

#[test]
fn an_empty_store_opens_fresh_and_its_clean_stop_opens_warm_with_one_stop_a_tenure() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut doubled = Doubled::new();
    let at_open = std::cell::RefCell::new(Vec::new());
    let seen = |setup: &Setup| {
        let ordinal = at_open.borrow().len() + 1;
        let start = record(setup, &format!("cell-gated.{ordinal}"));
        let open = record(setup, &format!("cell-open.{ordinal}"));
        let named = shard_record(setup).checkpoint.map(|named| named.session);
        assert_eq!(
            named,
            open["session"].as_u64(),
            "the checkpoint named at the open record"
        );
        at_open.borrow_mut().push((start, open));
    };
    let run = |ordinal| Run {
        opened: &seen,
        ..Run::of(ordinal)
    };
    let first = tenured_by(&mut rig, &mut doubled, &setup, run(1));
    assert_eq!(
        (first.open, first.code.as_str(), &first.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean)
    );
    assert_eq!(first.ended, None);
    assert_eq!((rig.stops, drivers.get(), rig.attached()), (1, 1, false));
    let (start, open) = at_open.borrow()[0].clone();
    assert_eq!(
        start["first_publish"]["cause"], "cold-open",
        "the word of a start whose store named no checkpoint"
    );
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"cold".into(), &"opened fresh".into())
    );
    assert_eq!(record(&setup, "cell-gated.1"), start);
    assert_eq!(record(&setup, "cell-open.1"), open);
    let expected = serde_json::json!({
        "form": 3, "run": "simulated", "cycle": 1, "ordinal": 1, "owner": "gated",
        "why": super::owner::WHY, "checkpoint_named": false,
        "seeded": ["page-1-0", "shard-1", "volume-vol-0123456789abcdef0"],
        "played": ["attachment-listing"], "first_publish": start["first_publish"],
        "seed": SEED, "keys": KEYS, "queue": null, "ceiling_ns": 1_000_000, "recovery": null,
    });
    assert_eq!(start, expected);
    let turn = start["first_publish"]["turn_us"].as_u64();
    assert!(turn.is_some_and(|turn| turn > 0), "{start}");
    let shard = shard_record(&setup);
    let named = shard.checkpoint.expect("a named checkpoint");
    assert_eq!(open.as_object().unwrap().len(), 13);
    let expected = serde_json::json!({
        "open": "cold", "reason_code": "opened fresh",
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "generation": shard.generation.get(), "session": named.session, "owner_file": false,
        "fallback": null, "authority": "gated", "coverage": "store", "form": FORM,
        "run": "simulated", "cycle": 1, "ordinal": 1,
    });
    assert_eq!(open, expected);

    let second = tenured_by(&mut rig, &mut doubled, &setup, run(2));
    assert_eq!(
        (second.open, second.code.as_str(), &second.stopped),
        (Opened::Warm, "opened warm", &Stopped::Clean)
    );
    assert_eq!((rig.stops, drivers.get(), rig.attached()), (2, 2, false));
    assert_eq!(second.installed, 0);
    let (start, open) = at_open.borrow()[1].clone();
    assert_eq!(
        start["recovery"],
        serde_json::json!({"installed": 0, "omitted": 0, "replayed": 0}),
        "a warm restart behind a tenure with no act"
    );
    assert_eq!(
        (&start["checkpoint_named"], &start["seeded"]),
        (&true.into(), &serde_json::json!([]))
    );
    assert_eq!(
        start["first_publish"]["cause"], "time-ceiling",
        "the word of a start that loaded a named checkpoint"
    );
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"warm".into(), &"opened warm".into())
    );
    assert!(open["session"].as_u64() > Some(named.session));
    let named = shard_record(&setup).checkpoint.expect("a named checkpoint");
    assert_eq!(Some(named.session), open["session"].as_u64());
}

/// `affinity_filter` returns a seccomp filter that answers `sched_getaffinity` with `action` when the call names
/// the calling thread by PID 0, and admits every other call.
pub(super) fn affinity_filter(action: u32) -> [libc::sock_filter; 6] {
    let statement = |code: u32, (jt, jf): (u8, u8), k: u32| libc::sock_filter {
        code: u16::try_from(code).unwrap(),
        jt,
        jf,
        k,
    };
    let read = u32::try_from(libc::SYS_sched_getaffinity).unwrap();
    // The kernel reads the PID from the low 32 bits of the first argument: the first four bytes of `args` on a
    // little-endian target and the next four on a big-endian one.
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let pid = u32::try_from(std::mem::offset_of!(libc::seccomp_data, args) + low).unwrap();
    let (load, equal) = (
        libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
        libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
    );
    // The system call's number is the first word of `seccomp_data`.
    [
        statement(load, (0, 0), 0),
        statement(equal, (0, 2), read),
        statement(load, (0, 0), pid),
        statement(equal, (1, 0), 0),
        statement(libc::BPF_RET, (0, 0), libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, (0, 0), action),
    ]
}

/// The gated owner starts its store lane on its storage's recovery CPUs. A tenure on a thread whose read of its
/// own CPUs fails with `EINVAL` opens fresh and stops clean. A thread started under the filter reads its own
/// attributes with `pthread_getattr_np`.
#[test]
fn a_tenure_on_a_thread_whose_affinity_read_fails_opens_fresh_on_its_storage_s_recovery_cpus() {
    let tenure = std::thread::spawn(|| {
        let setup = owner_setup();
        let set = crate::storage::CpuSet::from_cpus(&[3, 7, 11]).unwrap();
        let pair = super::super::cell::owner::cpus_of(Ok(set), Ok(7)).unwrap();
        let placed = Shape {
            cpus: Some(pair),
            ..shape()
        };
        let arena = placed.arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let invalid = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EINVAL).unwrap();
        crate::seccomp::install(&affinity_filter(invalid), 0);
        let unread = crate::storage::CpuSet::current();
        let unread = unread.err().and_then(|error| error.raw_os_error());
        let attributes = std::thread::spawn(|| {
            let mut attributes = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
            // SAFETY: `attributes` is writable for one `pthread_attr_t`, which `pthread_getattr_np` initializes
            // when it returns 0, and `pthread_self` names the calling thread.
            let read =
                unsafe { libc::pthread_getattr_np(libc::pthread_self(), attributes.as_mut_ptr()) };
            if read == 0 {
                // SAFETY: the read above initialized `attributes`, and this call is its one release.
                unsafe { libc::pthread_attr_destroy(attributes.as_mut_ptr()) };
            }
            read
        });
        let attributes = attributes.join().unwrap();
        let run = Run {
            shape: placed,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        let opened = (tenured.open, tenured.code, tenured.stopped);
        (unread, attributes, opened, tenured.ended)
    });
    let (unread, attributes, opened, ended) = tenure.join().unwrap();
    assert_eq!(unread, Some(libc::EINVAL), "premise: the filter's answer");
    assert_eq!(
        attributes, 0,
        "premise: a thread started under the filter reads its own attributes"
    );
    let fresh = (Opened::Cold, "opened fresh".to_owned(), Stopped::Clean);
    assert_eq!((opened, ended), (fresh, None));
    let placed = "Lane::start(&gate, threads, client, storage, storage.recovery.cpus)";
    assert_eq!(include_str!("owner.rs").matches(placed).count(), 1);
}

/// A stop request that a reading of the bring-up raises withdraws the bring-up at that reading's turn: the
/// clock closure reads the clock first and its stop flags behind it. A first tenure with no request counts the
/// bring-up's readings over its issued storage, the last of which is the reading of the turn that takes the owner
/// `Live`. A second tenure raises the request inside that reading: the bring-up ends short there, no store lane
/// starts, and the open is refused. With the flags read ahead of the clock that reading misses the request, and
/// the tenure starts its lane.
#[test]
fn a_stop_request_raised_inside_the_bring_up_s_last_reading_starts_no_store_lane() {
    use super::owner::{BRINGING, LANE_STARTS};
    let arena = shape().arena(TestPlatform::heap(4096));
    let setup = owner_setup();
    let (mut rig, _) = rig(&arena);
    BRINGING.set(0);
    LANE_STARTS.set(0);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    let last = BRINGING.get();
    assert!(
        last > 0 && LANE_STARTS.get() == 1 && tenured.open != Opened::Refused,
        "premise: a tenure with no request reaches `Live` behind {last} readings: {tenured:?}"
    );

    let setup = owner_setup();
    let (mut rig, drivers) = self::rig(&arena);
    let requested = AtomicBool::new(false);
    let ticks = || {
        if BRINGING.get() == last {
            requested.store(true, Ordering::Release);
        }
        boot_ticks()
    };
    let run = Run {
        ticks_ns: &ticks,
        requested: Some(&requested),
        ..Run::of(1)
    };
    BRINGING.set(0);
    LANE_STARTS.set(0);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        BRINGING.get(),
        last,
        "premise: the request was raised inside the bring-up's last reading: {tenured:?}"
    );
    assert_eq!(
        (LANE_STARTS.get(), tenured.open),
        (0, Opened::Refused),
        "{tenured:?}"
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1), "{tenured:?}");
}

#[test]
fn a_stop_request_ahead_of_the_first_publish_refuses_the_open_and_stops_the_driver_once() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let requested = AtomicBool::new(true);
    let run = Run {
        requested: Some(&requested),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Refused, &Stopped::Clean),
        "{tenured:?}"
    );
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.starts_with("Exit::")),
        "the withdrawn storage ends the bring-up: {tenured:?}"
    );
    assert_eq!((rig.stops, drivers.get(), rig.contained), (1, 1, 0));
    assert_eq!(
        record(&setup, "cell-gated.1")["first_publish"],
        serde_json::Value::Null
    );
    let open = record(&setup, "cell-open.1");
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"refused".into(), &tenured.code.clone().into())
    );
    assert_eq!(shard_record(&setup).checkpoint, None);
}

#[test]
fn a_stop_ahead_of_the_first_publish_refuses_the_open_and_stops_the_driver_once() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let run = Run {
        stopped: true,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Refused, &Stopped::Clean)
    );
    assert!(!tenured.code.starts_with("opened"), "{tenured:?}");
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.starts_with("Exit::")),
        "{tenured:?}"
    );
    assert_eq!((rig.stops, drivers.get(), rig.contained), (1, 1, 0));
    assert_eq!(
        record(&setup, "cell-gated.1")["first_publish"],
        serde_json::Value::Null
    );
    let open = record(&setup, "cell-open.1");
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"refused".into(), &tenured.code.clone().into())
    );
    assert_eq!(shard_record(&setup).checkpoint, None);
}

/// A restart over a shard record that names no checkpoint seeds nothing and opens cold, and its start's record
/// states the open as the cause of its first Publish: the word follows the record's `checkpoint_named` and not
/// what the start seeded.
#[test]
fn a_restart_over_a_record_that_names_no_checkpoint_states_the_open_as_its_first_publish_s_cause() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let run = Run {
        stopped: true,
        ..Run::of(1)
    };
    let first = tenured_by(&mut rig, &mut doubled, &setup, run);
    assert_eq!(
        (first.open, &first.stopped),
        (Opened::Refused, &Stopped::Clean),
        "{first:?}"
    );
    assert_eq!(shard_record(&setup).checkpoint, None);

    let second = tenured_by(&mut rig, &mut doubled, &setup, Run::of(2));
    assert_eq!(
        (second.open, second.code.as_str(), &second.stopped),
        (Opened::Cold, "opened cold", &Stopped::Clean),
        "{second:?}"
    );
    let start = record(&setup, "cell-gated.2");
    assert_eq!(
        (&start["checkpoint_named"], &start["seeded"]),
        (&false.into(), &serde_json::json!([])),
        "{start}"
    );
    assert_eq!(start["first_publish"]["cause"], "cold-open", "{start}");
    assert!(start["first_publish"]["turn_us"].is_u64(), "{start}");
    assert_eq!(
        start.get("recovery"),
        Some(&serde_json::Value::Null),
        "{start}"
    );
}

fn refused_with_no_driver(setup: &Setup, run: Run<'_>, code: &str) -> Tenured {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let (before, unmade) = (store_records(setup), no_store(setup));
    let ordinal = run.ordinal;
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, code, &Stopped::Clean)
    );
    assert_eq!(store_records(setup), before, "the store's records");
    if unmade && AHEAD_OF_THE_STORE.contains(&code) {
        assert!(no_store(setup), "{code}: the store's directory");
    }
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    let open = record(setup, &format!("cell-open.{ordinal}"));
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"refused".into(), &code.into())
    );
    let start = format!("cell-gated.{ordinal}");
    match AHEAD_OF_THE_STORE.contains(&code) {
        true => assert!(absent(&setup.state.join(start)), "{code}"),
        false => assert_eq!(record(setup, &start)["seeded"], serde_json::json!([])),
    }
    tenured
}

const AHEAD_OF_THE_STORE: [&str; 4] = ["local", "pair", "sizing-pattern", "store"];

/// The literal initial inode keeps the expected refusal code independent of `PROC_TIME_INIT_INO`.
fn other_namespace(inode: u64) -> String {
    format!(
        "time_namespace::Refused::Other inode={inode} initial=4026531834 rule=ONE-TIME-NAMESPACE"
    )
}

/// Each tenure start rereads the tenure's time source. A tree source passes while its `thread-self/ns` lists
/// `mnt` alone and refuses once a hook creates `thread-self/ns/time`. If `PREPARED` creates the file, the
/// incarnation's first phase refuses ahead of the vetting step. If `VETTING` creates it, the recovery refuses
/// before the rig connects. If the rig creates the file during connect, bring-up refuses and the rig stops the
/// connected driver.
#[test]
fn a_time_namespace_that_changes_between_a_tenure_s_starts_refuses_the_next_start() {
    use crate::host::time_namespace::Source;
    use std::os::unix::fs::MetadataExt;
    for row in 0..3_u32 {
        let scratch = crate::host::config::tests::Scratch::new("gated-time");
        let root = scratch.path("proc");
        let ns = root.join("thread-self/ns");
        std::fs::create_dir_all(&ns).unwrap();
        std::fs::write(ns.join("mnt"), "").unwrap();
        let time = ns.join("time");
        let (prepared, vetted) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_u32)));
        let hook = |ran: &Rc<Cell<u32>>, shifts: bool| -> Box<dyn FnMut()> {
            let (ran, time) = (Rc::clone(ran), time.clone());
            Box::new(move || {
                ran.set(ran.get() + 1);
                if shifts {
                    std::fs::write(&time, "").unwrap();
                }
            })
        };
        super::owner::PREPARED.with(|at| *at.borrow_mut() = Some(hook(&prepared, row == 0)));
        super::owner::VETTING.with(|at| *at.borrow_mut() = Some(hook(&vetted, row == 1)));
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        if row == 2 {
            let (counted, time) = (Rc::clone(&drivers), time.clone());
            rig.watch = Some(Box::new(move |control| {
                if control.is_some() {
                    counted.set(counted.get() + 1);
                    std::fs::write(&time, "").unwrap();
                }
            }));
        }
        let run = Run {
            time: Source::tree(&root),
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        super::owner::PREPARED.with(|at| drop(at.borrow_mut().take()));
        super::owner::VETTING.with(|at| drop(at.borrow_mut().take()));
        assert_eq!(
            (prepared.get(), vetted.get()),
            (1, u32::from(row > 0)),
            "{row}: premise: the starts ahead of the changed reading passed, and none behind it ran"
        );
        let code = other_namespace(std::fs::metadata(&time).unwrap().ino());
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, code.as_str(), &Stopped::Clean),
            "{row}: {tenured:?}"
        );
        assert_eq!(
            tenured.reason.as_deref(),
            Some("Exit::Rerun(TimeNamespace)"),
            "{row}"
        );
        let connected = u32::from(row == 2);
        assert_eq!(
            (drivers.get(), rig.stops, rig.contained),
            (connected, connected, 0),
            "{row}: the drivers connected and stopped"
        );
        let attempts = shard_record(&setup).attempts;
        assert_eq!(attempts, connected, "{row}: the sequences that ran");
    }
}

#[test]
fn a_tenure_outside_the_initial_time_namespace_ends_ahead_of_its_preflight_its_clocks_and_its_store()
 {
    use crate::host::time_namespace::{PROC_TIME_INIT_INO, Source};
    let other = PROC_TIME_INIT_INO + 1;
    let unread = io::ErrorKind::PermissionDenied;
    let refusals = [
        (Source::reading(other), other_namespace(4_026_531_835)),
        (
            Source::unreadable(unread),
            "time_namespace::Refused::Unverified kind=PermissionDenied path=/proc/thread-self/ns rule=ONE-TIME-NAMESPACE"
                .to_owned(),
        ),
    ];
    for (time, code) in refusals {
        let setup = owner_setup();
        assert!(no_store(&setup), "premise: the setup holds no store");
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let mut doubled = Doubled::new();
        let readings = Cell::new(0);
        let ticks = || {
            readings.set(readings.get() + 1);
            boot_ticks()
        };
        let clock = || {
            readings.set(readings.get() + 1);
            super::super::cell::measure::clock_us()
        };
        let run = Run {
            time,
            ticks_ns: &ticks,
            clock_us: &clock,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, code.as_str(), &Stopped::Clean)
        );
        assert_eq!(
            tenured.reason.as_deref(),
            Some("Exit::Rerun(TimeNamespace)")
        );
        assert_eq!(
            (doubled.issues.get(), readings.get()),
            (0, 0),
            "the preflight's call and the clock readings"
        );
        assert!(no_store(&setup), "the store's directory");
        assert!(
            absent(&setup.state.join("cell-gated.1")),
            "the start record"
        );
        assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
        let open = record(&setup, "cell-open.1");
        assert_eq!(
            (&open["open"], &open["reason_code"]),
            (&"refused".into(), &code.into())
        );
    }
}

#[test]
fn a_store_with_no_volume_record_of_the_bound_volume_is_refused_absent_with_no_driver() {
    let mut setup = owner_setup();
    drop(crate::soak::tenure_authority(&mut setup.lock));
    refused_with_no_driver(&setup, Run::of(1), "StoreError::Absent");

    let setup = owner_setup();
    seeded_for(&setup, |_| {}, false);
    refused_with_no_driver(&setup, Run::of(1), "StoreError::Absent");
    refused_with_no_driver(&setup, Run::of(2), "StoreError::Absent");

    let setup = owner_setup();
    let elsewhere = VolumeId::new("vol-0fedcba9876543210").unwrap();
    seeded_for(&setup, |record| record.active = elsewhere, false);
    refused_with_no_driver(&setup, Run::of(1), "StoreError::Absent");
}

#[test]
fn a_shard_record_of_another_volume_beside_the_bound_volume_s_record_ends_retired_with_no_driver() {
    let setup = owner_setup();
    let elsewhere = VolumeId::new("vol-0fedcba9876543210").unwrap();
    let displaced = |record: &mut ShardRecord, volume: &mut VolumeRecord| {
        record.active = elsewhere;
        volume.state = VolumeState::Active;
    };
    seeded_with(&setup, displaced, (true, true));
    refused_with_no_driver(&setup, Run::of(1), "Exit::Retired");

    let setup = owner_setup();
    let small = std::num::NonZeroU32::new(64).unwrap();
    let paged = |record: &mut ShardRecord, volume: &mut VolumeRecord| {
        displaced(record, volume);
        record.page_cap = small;
    };
    seeded_with(&setup, paged, (true, true));
    refused_with_no_driver(&setup, Run::of(1), "Exit::Retired");

    let setup = owner_setup();
    seeded_with(&setup, displaced, (true, true));
    let run = Run {
        shape: starved(),
        ..Run::of(1)
    };
    refused_with_no_driver(&setup, run, "Exit::Retired");
}

#[test]
fn a_shard_record_of_another_host_is_refused_waits_and_a_fixture_draw_follows_a_seeded_store() {
    let setup = owner_setup();
    seeded_for(&setup, |record| record.owner = Host::new(2).unwrap(), true);
    refused_with_no_driver(&setup, Run::of(1), "Recovery::Waits");

    let setup = owner_setup();
    let elsewhere = |record: &mut ShardRecord| {
        record.owner = Host::new(2).unwrap();
        record.page_cap = std::num::NonZeroU32::new(64).unwrap();
    };
    seeded_for(&setup, elsewhere, true);
    refused_with_no_driver(&setup, Run::of(1), "Recovery::Waits");
    let run = Run {
        shape: starved(),
        ..Run::of(2)
    };
    refused_with_no_driver(&setup, run, "Recovery::Waits");

    let mut setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(first.open, Opened::Cold);
    let before = shard_record(&setup).attempts;
    drop(crate::soak::tenure_authority(&mut setup.lock));
    assert_eq!(shard_record(&setup).attempts, before + 1);
}

#[test]
fn a_pair_other_than_the_local_record_s_or_the_driver_s_is_refused_ahead_of_the_driver() {
    let halves = mismatched();
    for pair in halves {
        let setup = owner_setup();
        let run = Run { pair, ..Run::of(1) };
        refused_with_pair(&setup, run, None);
        let setup = owner_setup();
        refused_with_pair(&setup, Run::of(1), Some(pair));
    }
}

fn refused_with_pair(setup: &Setup, run: Run<'_>, pinned: Option<Pair>) {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut doubled = Doubled {
        pinned,
        ..Doubled::new()
    };
    let before = store_records(setup);
    let tenured = tenured_by(&mut rig, &mut doubled, setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "pair", &Stopped::Clean)
    );
    assert_eq!(store_records(setup), before, "the store's records");
    assert_eq!((drivers.get(), rig.stops), (0, 0));
    let local = crate::failover::restart::LocalSource::local(&setup.lock).unwrap();
    assert_eq!(local.pair(), own());
}

#[test]
fn a_pair_the_admission_derives_from_a_pending_proof_opens_and_a_refused_one_runs_no_tenure() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let pair = admitted(&gate_fixture::pending_for(own()), own()).unwrap();
    let run = Run { pair, ..Run::of(1) };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh")
    );
    let refused = admitted(&gate_fixture::pending_for(gate_fixture::foreign()), own());
    assert_eq!(refused, Err(Refused::new("pair")));
    assert_eq!((drivers.get(), rig.stops), (1, 1));
}

#[test]
fn a_table_left_holding_a_command_is_contained_with_no_stop_and_an_unproven_end() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = {
        let _keeps = Flag::set(&crate::host::fencer::KEEPS_COMMAND);
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 1)
    };
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Held")
    );
    assert_eq!(
        tenured.stopped,
        Stopped::Unproven("fencer-table".to_owned())
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (1, 0, 1));
}

#[test]
fn a_refused_driver_start_carries_the_rig_s_code_and_a_refused_stop_reads_unfinished() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    rig.driver_refused = Some(Refused::new("driver-start"));
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "driver-start")
    );
    assert_eq!((drivers.get(), rig.stops), (0, 0));

    let setup = owner_setup();
    let (mut rig, drivers) = self::rig(&arena);
    rig.stop_refuses = true;
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh")
    );
    assert_eq!(
        tenured.stopped,
        Stopped::Unfinished("stop-driver".to_owned())
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));
}

#[test]
fn a_refused_gated_start_of_the_adapter_ends_the_tenure_under_its_code_with_no_driver_started() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut refusing = Doubled {
        gate_refused: Some(Refused::new("gate-start")),
        ..Doubled::new()
    };
    let tenured = tenure_of(&mut rig, &mut refusing, &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "gate-start", &Stopped::Clean)
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));

    let setup = owner_setup();
    let (mut rig, drivers) = self::rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh")
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));
}

/// The serving turn tells its watch that the tenure ends on the owner's thread where the duties' turn of that
/// turn returned an exit or the drain is latched. The incarnation runs the duties' turn itself and hands the
/// hook no exit, so the gated owner reads the flag that the point of a duties' exit set ahead of the hook. This
/// case holds the two source lines of that wiring.
#[test]
fn the_serving_turn_s_watch_reads_a_duties_exit_from_its_point_beside_the_latched_drain() {
    use crate::oracle::guard_tests::tokens;
    let owner = tokens(include_str!("owner.rs")).concat();
    let set = "Point::DutyEnds=>duty_ends.set(true),";
    let read = "ending:duty_ended.get()||serving.drain.is_some(),";
    assert_eq!(owner.matches(set).count(), 1);
    assert_eq!(owner.matches(read).count(), 1);
    assert_eq!(owner.matches("duty_ended.get()").count(), 1);
}

#[test]
fn the_gated_connect_starts_the_device_rig_s_driver_under_the_medium_gate_ahead_of_the_canary_read()
{
    use crate::oracle::guard_tests::{sources, test_source, tokens};
    fn body(source: &str, from: &str, end: &str) -> String {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        let text = &source[source.find(from).unwrap()..];
        tokens(&text[..text.find(end).unwrap()]).concat()
    }
    fn calls(source: &str, name: &str) -> bool {
        let tokens = tokens(source);
        tokens.windows(2).any(|call| call == [name, "("])
    }
    let owner = include_str!("owner.rs");
    let device = include_str!("../cell/device.rs");

    let opens = "\n    let connect = |kept: Option<Kept>| {\n";
    let connect = body(owner, opens, "\n    };\n");
    let handed = "_=>{letstarted=inside.borrow_mut().gated(&mut**rig.borrow_mut());\
                  started.map(|disk|(disk,Attacher::Rig))}};matchstarted{\
                  Ok((capped,attacher))=>{\
                  let(stated,_)=queued(json!({}),granted(capped.attach_facts()));\
                  *scope.queue.lock().unwrap_or_else(PoisonError::into_inner)=stated[\"\"].clone();\
                  letcapped=inside.borrow_mut().wrap(capped,pair);\
                  Ok((Relayed::tapped(capped,tap,Rc::clone(&replayed)),pair,attacher,))}";
    assert_eq!(connect.matches(handed).count(), 1, "{connect}");
    // A restart over a device that one host reaches takes its driver from the adapter's `restart`, with the
    // record the connect read, the reach the incarnation's read named and the entry the fencer kept.
    let restarted = "letrestart=held.ok().zip(restarting.get());\
                     letstarted=match(kept,restart,storage.as_ref()){\
                     (Some(Kept::Admission(admitted)),_,Ok(storage))=>{\
                     let(mutinside,mutrig)=(inside.borrow_mut(),rig.borrow_mut());\
                     inside.fresh(&mut**rig,&gated.local,(admitted,reach),storage)}\
                     (Some(Kept::Built(entry)),Some((record,reach)),Ok(storage))=>{\
                     letheld=(record,reach,&entry);\
                     let(mutinside,mutrig)=(inside.borrow_mut(),rig.borrow_mut());\
                     letstarted=inside.restart(&mut**rig,&gated.local,held,storage);";
    assert_eq!(connect.matches(restarted).count(), 1, "{connect}");
    assert_eq!(connect.matches("rig.borrow_mut()").count(), 3, "{connect}");
    assert_eq!(connect.matches("Relayed::tapped(").count(), 1, "{connect}");
    // The tenure's one fencer is the incarnation's: the gated owner hands its connect to the incarnation's device
    // and builds no fencer of its own. The incarnation's file builds a fencer at two places, the sequence's in
    // `begin` and a standby's in the branch `begin` dispatches to, each in this one form over that device's
    // connect: the count of the whole statement is the count of `Fencer::new(` there.
    let handed_on = "device:Device{connect,arena,clock:&turns,single,},";
    let whole = tokens(owner).concat();
    assert_eq!(whole.matches(handed_on).count(), 1);
    assert_eq!(whole.matches("Fencer::new(").count(), 0);
    assert_eq!(whole.matches("Fencer::single_reach(").count(), 0);
    let incarnation = tokens(include_str!("../../../../../host/incarnation.rs")).concat();
    let fenced = "Fencer::new(gate,connect,inputs.limits(),arena,steps)";
    assert_eq!(incarnation.matches(fenced).count(), 2);
    assert_eq!(incarnation.matches("Fencer::new(").count(), 2);
    assert_eq!(incarnation.matches("Fencer::try_single_reach(").count(), 1);
    assert_eq!(incarnation.matches("Fencer::single_reach(").count(), 0);

    assert!(calls("match rig.borrow_mut().driver() {", "driver"));
    assert!(calls("CellRig::driver(rig)", "driver"));
    assert!(!calls("match volume.release_driver() {", "driver"));
    assert!(calls(
        "disk.canary(&registration, canary, deadline)",
        "canary"
    ));
    assert!(!calls("let canary = (arena.acquire(kind))", "canary"));
    let gated =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage/device/spdk/hardware_tests/gated");
    let mut tree = Vec::new();
    sources(&gated, &gated, &mut tree);
    tree.retain(|(path, _)| !test_source(path));
    let read = tree.iter().find(|(path, _)| path == "owner.rs");
    assert_eq!(read.map(|(_, text)| text.as_str()), Some(owner));
    let forward = "fngated(&mutself,rig:&mutR)->Result<R::Disk,Refused>{self.inner.gated(rig)}";
    // The takeover's adapter hands on its inner adapter's driver behind a look at the driver's queue and cap.
    let roomed = "{letdisk=self.inner.gated(rig)?;roomy(rig,disk,self.ends)}";
    let (mut starts, mut forwards) = (0, 0);
    let (mut restarts, mut inner_restarts) = (0, 0);
    let (mut freshes, mut inner_freshes) = (0, 0);
    for (path, source) in &tree {
        assert!(!calls(source, "driver"), "{path}");
        assert!(!calls(source, "canary"), "{path}");
        let text = tokens(source).concat();
        assert_eq!(text.matches(".start_by(").count(), 0, "{path}");
        starts += text.matches("fngated(").count();
        forwards += text.matches(forward).count() + text.matches(roomed).count();
        restarts += text.matches("fnrestart(").count();
        inner_restarts += text
            .matches("{self.inner.restart(rig,local,held,storage)}")
            .count();
        freshes += text.matches("fnfresh(").count();
        inner_freshes += text
            .matches("{self.inner.fresh(rig,local,admitted,storage)}")
            .count();
    }
    assert_eq!(
        (freshes, inner_freshes),
        (9, 6),
        "the fresh start: the trait's, the device adapter's, the timed start's refusal, and the six adapters \
         that hand on their inner adapter's"
    );
    assert_eq!(
        (restarts, inner_restarts),
        (9, 6),
        "the restart's start: the trait's, the device adapter's, the timed start's refusal, and the six \
         adapters that hand on their inner adapter's"
    );
    assert_eq!(
        (starts, forwards),
        (9, 6),
        "the trait's method, the device adapter's, the late start's own start of a tenure under a timeout, \
         and the recording, the reading, the returned owner's, the held history's, the takeover's and the \
         counting adapters', which hand on their inner adapter's"
    );
    let direct = body(
        owner,
        "\nimpl<'a, 'l> Inside<'a, Spdk<'a, 'l>> for Direct {\n",
        "\n}\n",
    );
    let adapted = "fngated(&mutself,rig:&mutSpdk<'a,'l>)->Result<Capped<SpdkDisk<'l>>,Refused>{\
                   letdepth=rig.depth;rig.depth=depth.saturating_add(self.spare);\
                   letstarted=rig.start_gated();rig.depth=depth;started}";
    assert_eq!(direct.matches(adapted).count(), 1, "{direct}");
    let admission = "letmappings=(rig.lock.0.mappings()).map_err(|error|format!(\"\"))?;\
                     letalone=|mapped:&crate::bind::NvmeBinding|{\
                     crate::bind::identity_reach(mapped.kind,mapped.pci)!=Reach::Shared};\
                     letmapped=mappings.nvme.filter(alone);\
                     Ok(mapped.map(|mapped|admitting(mapped,local,rig.depth)))";
    assert_eq!(direct.matches(admission).count(), 1, "{direct}");
    let entry = "letpairs=AttachShape::queue_pairs(held.2.kind);\
                 let(limits,config)=(self.limits,asked_of(rig.depth,Some(pairs)));";
    assert_eq!(direct.matches(entry).count(), 1, "{direct}");
    let fresh = "letstarted=connected(rig,FRESH_REFUSED,|host,lock,registration|{\
                 connect_single_fresh(host,lock,metadata,registration,admitted,reach,limits)});\
                 shaped(rig,started?,storage)";
    assert_eq!(direct.matches(fresh).count(), 1, "{direct}");
    let restart = "letstarted=connected(rig,RESTART_REFUSED,|host,lock,registration|{\
                   connect_single_restart(host,lock,registration,config,held,limits)});\
                   shaped(rig,started?,storage)";
    assert_eq!(direct.matches(restart).count(), 1, "{direct}");
    let admitting = body(owner, "\npub(crate) fn admitting<'s>(\n", "\n}\n");
    let admit = "letadmit=Box::new(move|reach|{admit_fresh(host,lock,metadata,config,reach)";
    assert_eq!(admitting.matches(admit).count(), 1, "{admitting}");
    let kind = "letconfig=asked_of(depth,Some(AttachShape::queue_pairs(mapped.kind)));";
    assert_eq!(admitting.matches(kind).count(), 1, "{admitting}");
    let connected = body(owner, "\nfn connected<'a, 'l>(\n", "\n}\n");
    let steps = [
        "letregistered=ArenaRegistration::register(rig.env,rig.arena,policy);",
        "matchconnect(&rig.host.0,lock,&mutregistration){",
        "Ok((disk,_,compared))=>{rig.started.push(registration.report());Ok((disk,compared))}",
        "Err(ConnectError::Attach(error))=>{",
        ".and_then(|watchdog|registration.unregister(&watchdog).ok());\
         rig.unstopped|=undone.is_none();returnErr(Refused{",
        "rig.registration=Some(registration);",
        "returnErr(halted(rig,disk,refused)),",
        "matchCapped::new(disk,rig.bytes){",
        "Err((error,disk))=>Err(halted(rig,disk,Refused::new(variant(&error)))),",
    ];
    let places = steps.map(|step| connected.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the registration stands in the rig ahead of every stop: {places:?}"
    );
    assert_eq!(connected.matches("rig.registration=").count(), 1);
    let halted = body(owner, "\nfn halted<'l>(", "\n}\n");
    assert_eq!(
        halted.matches("rig.stop_driver(whole)").count(),
        1,
        "{halted}"
    );
    let kinds = tokens(include_str!("../cell/binding/kinds/gated.rs")).concat();
    assert_eq!(kinds.matches("attach_single_restart(").count(), 0);
    assert_eq!(kinds.matches(".start_by(").count(), 0);

    let start = body(
        device,
        "\n    pub(crate) fn start_gated(&mut self)",
        "\n    }\n",
    );
    let forward = "{self.start_by((self.pair,Medium::Gate),ArenaRegistration::register,attach,)";
    assert!(start.ends_with(forward), "{start}");
    let started = body(device, "\n    pub(super) fn start_by(", "\n    }\n");
    let arm = ".and_then(|()|{ifmedium==Medium::Gate{returnOk(());}\
               letcanary=(self.arena.acquire(PoolKind::ReadResponse))";
    assert_eq!(started.matches(arm).count(), 1, "{started}");
    assert_eq!(started.matches("medium").count(), 2, "{started}");
    assert_eq!(started.matches("PoolKind::").count(), 1, "{started}");
    assert_eq!(started.matches(".canary(").count(), 1, "{started}");
    assert!(started.find(arm) < started.find(".canary("), "{started}");
}

#[test]
fn an_open_record_that_cannot_be_written_ends_the_tenure_refused_with_the_driver_stopped() {
    let setup = owner_setup();
    std::fs::create_dir(setup.state.join("cell-open.1")).unwrap();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Fault")
    );
    assert!(
        tenured.reason.as_deref().is_some_and(|why| {
            why.starts_with("open record")
                && why.ends_with(", cell-open.1 holds another writer's entry, which stays")
        }),
        "{tenured:?}"
    );
    assert_eq!(tenured.stopped, Stopped::Clean);
    let stays = "cell-open.1 holds an entry of no confirmed publication, which stays";
    assert_eq!(tenured.ended.as_deref(), Some(stays), "{tenured:?}");
    assert_eq!(tenured.record, Recorded::Unresolved, "{tenured:?}");
    assert_eq!((drivers.get(), rig.stops), (1, 1));
    assert!(
        setup.state.join("cell-open.1").is_dir(),
        "the directory stays"
    );
    std::fs::remove_dir(setup.state.join("cell-open.1")).unwrap();
}

#[test]
fn the_slot_pool_keeps_a_free_slot_beside_every_resident_key_put_and_retired_object() {
    let keyed = |keys| Shape { keys, ..shape() };
    // The PUTs the fixture's endpoint admits at once: its concurrency of four.
    let puts = u64::from(shape().concurrency);
    let largest = shape().largest().unwrap() as u64;
    let retired = 2 * (largest / crate::storage::IO_UNIT as u64 + 2);
    for keys in [1, shape().keys, 100] {
        let slots = sizing::object_slots(&widened(&keyed(keys))).unwrap();
        assert!(slots > keys + puts + retired, "{keys} keys: {slots} slots");
    }

    let sized = sizing::sized(&widened(&shape()), PATTERN, &BOUNDS).unwrap();
    assert!(sizing::storage(&widened(&shape()), PATTERN, &sized.layout).is_ok());
    let needed = sizing::object_slots(&widened(&shape())).unwrap();
    let short = crate::failover::records::Layout {
        entries: u32::try_from(needed - 1).unwrap(),
        ..sized.layout
    };
    let refused = sizing::storage(&widened(&shape()), PATTERN, &short)
        .err()
        .unwrap_or_default();
    assert!(refused.contains("the layout's entry cap"), "{refused}");
    let wide = Shape {
        bytes: 128 << 20,
        keys: 128,
        ..shape()
    };
    let layout = sizing::sized(&widened(&wide), PATTERN, &BOUNDS)
        .unwrap()
        .layout;
    let recorded = u64::from(layout.entries);
    assert!(
        recorded > sizing::object_slots(&widened(&wide)).unwrap(),
        "{layout:?}"
    );
    let built = sizing::storage(&widened(&wide), PATTERN, &layout).unwrap();
    let pool = built.pool_report().unwrap().descriptor.slot_count;
    assert_eq!(pool as u64, recorded, "{layout:?}");
    let packed = Shape {
        keys: 300,
        ..shape()
    };
    let sized = sizing::sized(&widened(&packed), PATTERN, &BOUNDS).unwrap();
    let refused = sizing::storage(&widened(&packed), PATTERN, &sized.layout)
        .err()
        .unwrap_or_default();
    assert!(refused.contains("the resident pattern"), "{refused}");
    let roomy = Shape {
        bytes: 128 << 20,
        ..shape()
    };
    let within = Pattern {
        fills: retired - 1,
        invalidations: 1,
    };
    let layout = sizing::sized(&widened(&roomy), within, &BOUNDS)
        .unwrap()
        .layout;
    assert!(sizing::storage(&widened(&roomy), within, &layout).is_ok());
    let past = Pattern {
        fills: retired,
        ..within
    };
    let refusals = [
        sizing::sized(&widened(&roomy), past, &BOUNDS).map(|_| ()),
        sizing::storage(&widened(&roomy), past, &layout).map(|_| ()),
    ];
    for refused in refusals {
        let refused = refused.err().unwrap_or_default();
        assert!(refused.contains("slots for retired objects"), "{refused}");
    }
}

#[test]
fn the_sizing_admits_one_extent_refuses_more_and_a_seeded_store_refuses_a_larger_pattern() {
    let class = |body| Shape {
        classes: vec![Class { metadata: 64, body }],
        ..shape()
    };
    let extent = crate::storage::EXTENT_PAYLOAD as usize;
    assert!(sizing::sized(&widened(&class(extent - 64)), PATTERN, &BOUNDS).is_ok());
    let refused = sizing::sized(&widened(&class(extent - 63)), PATTERN, &BOUNDS).unwrap_err();
    assert!(refused.contains("passes one extent's payload"), "{refused}");
    let sized = sizing::sized(&widened(&shape()), PATTERN, &BOUNDS).unwrap();
    let larger = Pattern {
        fills: 100 - PATTERN.invalidations,
        ..PATTERN
    };
    let more = sizing::sized(&widened(&shape()), larger, &BOUNDS).unwrap();
    assert!(more.layout.units > sized.layout.units);
    assert!(sizing::carried(&more.layout, &sized.layout).is_ok());
    assert!(sizing::carried(&sized.layout, &more.layout).is_err());
    let keyed = Shape {
        keys: shape().keys + 1,
        ..shape()
    };
    let other = sizing::sized(&widened(&keyed), PATTERN, &BOUNDS).unwrap();
    assert!(sizing::carried(&other.layout, &sized.layout).is_err());
    let kept = shape().keys as usize * sizing::INTERVALS;
    let page = crate::storage::page_coverage::page_len(kept);
    assert_eq!(sized.page_cap.get() as usize, page);
    assert_eq!(
        sizing::sized(&widened(&shape()), larger, &BOUNDS)
            .unwrap()
            .page_cap,
        sized.page_cap
    );

    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    assert_eq!(
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 1).open,
        Opened::Cold
    );
    let run = Run {
        pattern: larger,
        ..Run::of(2)
    };
    let again = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (again.open, again.code.as_str()),
        (Opened::Refused, "sizing-carried")
    );
    assert_eq!((drivers.get(), rig.stops), (1, 1));

    let setup = owner_setup();
    let one_tenure = crate::storage::page_coverage::page_len(PATTERN.invalidations as usize);
    let cap = std::num::NonZeroU32::new(one_tenure as u32).unwrap();
    seeded_for(&setup, |record| record.page_cap = cap, true);
    refused_with_no_driver(&setup, Run::of(1), "sizing-pages");
}

/// A recorded layout carries no tenure whose PUT width asks another entry cap. A largest class of 241,059 bytes takes 58 units and two beside them, so the retired slots are 120. With 64 keys the object slots, the keys, the PUT cap, the retired slots and one, pass twice the keys: 187 entries at a width of 2, 193 at 8 and 217 at 32, and the layout of 187 carries neither wider need. With 160 keys twice the keys holds the object slots at each width, so the entry cap stays 320 and the layout laid at a width of 2 carries both.
#[test]
fn a_layout_laid_at_a_width_of_two_carries_a_wider_tenure_only_where_twice_the_keys_hold_its_object_slots()
 {
    let keyed = |keys| Shape {
        bytes: 64 << 30,
        keys,
        classes: vec![Class {
            metadata: 48,
            body: 241_011,
        }],
        concurrency: 1,
        record: None,
        cpus: None,
    };
    let laid = |keys, width| {
        let shape = keyed(keys);
        let wide = Wide {
            shape: &shape,
            width,
            cut: None,
        };
        sizing::sized(&wide, PATTERN, &BOUNDS).unwrap().layout
    };
    let [two, eight, wide] = [2, 8, 32].map(|width| laid(64, width));
    assert_eq!((two.entries, eight.entries, wide.entries), (187, 193, 217));
    assert!(sizing::carried(&two, &two).is_ok());
    for needed in [&eight, &wide] {
        let refused = sizing::carried(&two, needed).unwrap_err();
        assert!(refused.contains("carries no tenure"), "{refused}");
    }
    let [two, eight, wide] = [2, 8, 32].map(|width| laid(160, width));
    assert_eq!((two.entries, eight.entries, wide.entries), (320, 320, 320));
    for needed in [&eight, &wide] {
        assert_eq!(sizing::carried(&two, needed), Ok(()));
    }
}

#[test]
fn the_driver_inside_the_cap_refuses_a_range_past_the_cap_and_comes_back_as_the_rig_s_driver() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let given = rig.driver().unwrap();
    let cap = given.geometry().capacity;
    assert_eq!(cap, shape().bytes);
    let wrapped = Inside::<Sim<'_>>::wrap(&mut doubled, given, own());
    assert_eq!(wrapped.geometry().capacity, cap);
    let pools = gate_fixture::arena();
    let budget = &mut EngineBudget::new(usize::MAX);
    let mut table = CommandTable::new(wrapped, &pools, 4, budget)
        .map_err(|(error, _)| error)
        .unwrap();
    let buffer = || pools.acquire(PoolKind::ReceiveWrite).unwrap();
    let unit = IO_UNIT as u32;
    let past = table.submit_write(buffer(), DeviceRange::new(cap, unit).unwrap());
    assert_eq!(
        past.map_err(|rejected| rejected.refusal).err(),
        Some(Refusal::OutOfCapacity)
    );
    let wrapped = table.release_idle().map_err(|_| "an idle table").unwrap();
    let back = Inside::<Sim<'_>>::unwrap(&mut doubled, wrapped);
    assert_eq!(back.geometry().capacity, cap);
    let mut table = CommandTable::new(back, &pools, 4, budget)
        .map_err(|(error, _)| error)
        .unwrap();
    let last = DeviceRange::new(cap - u64::from(unit), unit).unwrap();
    assert!(table.submit_write(buffer(), last).is_ok());
    let control = rig.control().expect("the rig's driver").clone();
    assert_eq!(control.accepted(Operation::Write), 1);
    let mut out = Vec::with_capacity(4);
    for _ in 0..1024 {
        control.tick(64);
        table.poll(&mut out);
        if !out.is_empty() {
            break;
        }
    }
    assert_eq!(out.len(), 1, "the write's one terminal");
    out.clear();
    let back = table.release_idle().map_err(|_| "an idle table").unwrap();
    assert_eq!(rig.stop_driver(back), Ok(()));
    assert_eq!(rig.stops, 1);
}

#[test]
fn the_admission_takes_the_whole_pair_of_the_fencing_proof_and_refuses_any_other() {
    let refused = Err(Refused::new("pair"));
    let foreign = gate_fixture::foreign();
    let pending = gate_fixture::pending_for(own());
    assert_eq!(admitted(&pending, own()), Ok(own()));
    for other in mismatched() {
        assert_eq!(admitted(&pending, other), refused, "{other:?}");
        assert_eq!(
            admitted(&gate_fixture::pending_for(other), own()),
            refused,
            "{other:?}"
        );
    }
    let standby = ServingAuthority::fixture_standby();
    assert_eq!(admitted(&standby, own()), refused);
    assert_eq!(admitted(&standby, gate_fixture::own()), refused);
    let tokened = ServingAuthority::fixture();
    assert_eq!(
        admitted(&tokened, gate_fixture::own()),
        Ok(gate_fixture::own())
    );
    let mut both = ServingAuthority::fixture();
    gate_fixture::pend(&mut both, own());
    assert_eq!(admitted(&both, own()), refused);
    assert_eq!(admitted(&both, gate_fixture::own()), refused);
    let mut agreeing = ServingAuthority::fixture();
    gate_fixture::pend(&mut agreeing, gate_fixture::own());
    assert_eq!(
        admitted(&agreeing, gate_fixture::own()),
        Ok(gate_fixture::own())
    );
    assert_eq!(admitted(&agreeing, own()), refused);
    let token = gate_fixture::own();
    let keyed = Pair {
        key: foreign.key,
        ..token
    };
    let mut key_only = ServingAuthority::fixture();
    gate_fixture::pend(&mut key_only, keyed);
    assert_eq!(admitted(&key_only, token), refused);
    assert_eq!(admitted(&key_only, keyed), refused);
}

pub(super) fn copied(setup: &Setup) -> DeviceLock {
    let dir = crate::scratch::own_dir(&setup.state, "copy", 0o700);
    for entry in std::fs::read_dir(&setup.state).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if entry.file_type().unwrap().is_file() && name != "bind.lock" {
            std::fs::copy(entry.path(), dir.join(&name)).unwrap();
        }
    }
    locked_new(&dir).unwrap()
}

fn locked_new(dir: &std::path::Path) -> io::Result<DeviceLock> {
    let made = std::fs::File::create_new(dir.join("bind.lock"))?;
    let lock = crate::bind::OwnerLock::acquire(dir)?;
    match lock.directory().links("bind.lock".as_ref(), &made)? {
        true => Ok(DeviceLock(lock)),
        false => Err(io::Error::other(
            "the lock entry is another file than the one made",
        )),
    }
}

pub(super) fn device<'a, 'l>(
    lock: &'l DeviceLock,
    env: &'a crate::native::Environment,
    arena: &'a BufferArena<TestPlatform>,
    pair: Pair,
) -> Spdk<'a, 'l> {
    Spdk {
        lock,
        host: DeviceHost::system(),
        env,
        arena,
        registration: None,
        authorities: std::collections::VecDeque::new(),
        pair,
        records: None,
        failed: None,
        closed: 0,
        serial: String::new(),
        run: "device".to_owned(),
        cycle: 1,
        bytes: shape().bytes,
        depth: 8,
        tick: shape().tick(),
        bounded: shape().bounded(),
        budget: ENGINE_BUDGET,
        unstopped: false,
        io: None,
        started: Vec::new(),
        limits: None,
    }
}

fn direct() -> Direct {
    Direct::new(super::owner::limits().unwrap())
}

fn untouched(rig: &Spdk<'_, '_>) -> bool {
    rig.registration.is_none() && rig.started.is_empty() && rig.io.is_none()
}

#[test]
fn a_device_rig_over_another_owner_lock_or_another_volume_is_refused_binding_ahead_of_every_store_write()
 {
    let setup = owner_setup();
    let other = copied(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let mut rig = device(&other, &env, &arena, own());
    let tenured = tenured_by(&mut rig, &mut direct(), &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "binding", &Stopped::Clean)
    );
    assert!(no_store(&setup) && untouched(&rig), "{tenured:?}");
    assert_eq!(record(&setup, "cell-open.1")["reason_code"], "binding");

    let local = FreshRecords {
        lock: &other.0,
        ..owner_records(&setup)
    };
    assert_eq!(direct().binds(&rig, &local), Ok(()));
    let mappings = other.0.directory().anchored().join("mappings");
    let mut elsewhere = crate::bind::mappings_tests::sample(None);
    (elsewhere.nvme.as_mut().unwrap()).volume = "vol-0fedcba9876543210".to_owned();
    std::fs::remove_file(&mappings).unwrap();
    elsewhere.write(&mappings).unwrap();
    let run = Run {
        local: Some(local),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut direct(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "binding")
    );
    assert!(no_store_in(other.0.state_dir()) && untouched(&rig));
    let landed = state::read(other.0.state_dir(), "cell-open.1")
        .unwrap()
        .expect("the refused open record in the lock's directory");
    let landed: serde_json::Value = serde_json::from_str(landed.trim_end()).unwrap();
    assert_eq!(
        (&landed["open"], &landed["reason_code"]),
        (&"refused".into(), &"binding".into())
    );

    let mut moved = crate::bind::mappings_tests::sample(None);
    moved.instance = "i-0fedcba9876543210".to_owned();
    std::fs::remove_file(&mappings).unwrap();
    moved.write(&mappings).unwrap();
    let local = FreshRecords {
        lock: &other.0,
        ..owner_records(&setup)
    };
    let refused = direct().binds(&rig, &local);
    assert!(
        refused.is_err_and(|why| why.contains("i-0fedcba9876543210")),
        "another instance in the locked mappings"
    );

    std::fs::remove_file(&mappings).unwrap();
    let refused = direct().binds(&rig, &local);
    assert!(
        refused.is_err_and(|why| why.starts_with("mappings ")),
        "no mappings behind the lock"
    );
    let single = direct().single(&rig, &local);
    assert!(
        single.is_err_and(|why| why.starts_with("mappings ")),
        "the single-reach read of mappings that do not read is an error, where `Ok(None)` names a shared volume"
    );
}

#[test]
fn the_device_adapter_reads_the_rig_s_pair_limits_and_stop_mark_and_refuses_ahead_of_every_store_write()
 {
    let setup = owner_setup();
    let held = copied(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let env = crate::native::Environment::detached();
    let halves = mismatched();
    let on_device = |rig: &mut Spdk<'_, '_>, adapter: &mut Direct, ordinal| {
        let run = Run {
            local: Some(FreshRecords {
                lock: &held.0,
                ..owner_records(&setup)
            }),
            ..Run::of(ordinal)
        };
        tenured_by(rig, adapter, &setup, run)
    };
    for (ordinal, pair) in (1..).zip(halves) {
        let mut rig = device(&held, &env, &arena, pair);
        assert_eq!(direct().issued(&rig, own()), pair);
        let tenured = on_device(&mut rig, &mut direct(), ordinal);
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "pair"),
            "{pair:?}"
        );
        assert!(no_store_in(held.0.state_dir()) && untouched(&rig));
        let name = format!("cell-open.{ordinal}");
        assert!(held.0.state_dir().join(&name).is_file() && absent(&setup.state.join(&name)));
    }

    let mut rig = device(&held, &env, &arena, own());
    let shipped = Inside::<Spdk<'_, '_>>::limits(&direct());
    let (report, preempt) = (shipped.report_timeout(), shipped.preempt_timeout());
    let floor = super::owner::DEADLINE_FLOOR_US;
    assert!(report.min(preempt) >= floor, "{shipped:?}");
    assert!(preempt <= super::owner::WINDOW_US, "{shipped:?}");
    let mut shipped = Direct::new(super::super::cell::device::limits().unwrap());
    let tenured = on_device(&mut rig, &mut shipped, 4);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "bounds", &Stopped::Clean)
    );
    assert!(no_store_in(held.0.state_dir()) && untouched(&rig));

    assert!(!direct().unproven(&rig));
    for unstopped in [false, true] {
        rig.unstopped = unstopped;
        let registration = crate::native::registration_tests::registered(&env, &arena);
        rig.registration = Some(registration);
        assert!(direct().unproven(&rig), "registered, unstopped {unstopped}");
        let registration = rig.registration.take().unwrap();
        let _ = crate::native::registration_tests::undone(registration);
        let behind = direct().unproven(&rig);
        assert_eq!(behind, unstopped, "behind the registration's undo");
    }
    rig.unstopped = true;
    let tenured = on_device(&mut rig, &mut shipped, 5);
    assert_eq!(
        tenured.stopped,
        Stopped::Unproven("rig-unstopped".to_owned())
    );

    let adapter = include_str!("owner.rs");
    let read = "    fn unproven(&self, rig: &Spdk<'a, 'l>) -> bool {\n        !rig.idle()\n    }\n";
    assert_eq!(adapter.matches(read).count(), 1, "{read}");
}

#[test]
fn a_pair_refusal_leaves_a_seeded_store_unbumped_and_the_caller_s_corrected_pair_then_opens_fresh()
{
    let arena = shape().arena(TestPlatform::heap(4096));
    for pair in mismatched() {
        let setup = owner_setup();
        seeded_for(&setup, |_| {}, true);
        let run = Run { pair, ..Run::of(1) };
        refused_with_no_driver(&setup, run, "pair");
        assert_eq!(shard_record(&setup).attempts, 0, "{pair:?}");
        let (mut rig, drivers) = rig(&arena);
        let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Cold, "opened fresh"),
            "{pair:?}"
        );
        assert_eq!((drivers.get(), rig.stops), (1, 1));
    }

    let setup = owner_setup();
    let local = setup.state.join(crate::bind::AUTHORITY_NAME);
    std::fs::remove_file(local).unwrap();
    refused_with_no_driver(&setup, Run::of(1), "local");
}

#[test]
fn an_unproven_stop_the_rig_reports_or_a_refused_start_marks_reads_unproven() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    rig.driver_refused = Some(Refused {
        unproven: true,
        ..Refused::new("driver-start")
    });
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (
            Opened::Refused,
            "driver-start",
            &Stopped::Unproven("driver-start".to_owned())
        )
    );
    assert_eq!((drivers.get(), rig.stops), (0, 0));

    let setup = owner_setup();
    let (mut rig, _) = self::rig(&arena);
    rig.stop_refuses = true;
    let mut doubled = Doubled {
        unstopped: Unstopped::AtStop,
        ..Doubled::new()
    };
    let tenured = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Cold, &Stopped::Unproven("stop-driver".to_owned()))
    );
    assert_eq!(rig.stops, 1);
}

#[test]
fn a_driver_start_that_failed_unproven_behind_the_bump_runs_no_park_and_publishes_no_parked_status()
{
    use crate::failover::report::Phase;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    rig.driver_refused = Some(Refused {
        unproven: true,
        ..Refused::new("driver-start")
    });
    assert_eq!(super::owner::PARKED.take(), None, "premise");
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        shard_record(&setup).attempts,
        1,
        "premise: the start failed behind the fresh sequence's bump"
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (
            Opened::Refused,
            "driver-start",
            &Stopped::Unproven("driver-start".to_owned())
        ),
        "{tenured:?}"
    );
    let (left, last) = super::owner::PARKED
        .take()
        .expect("an incarnation that ended");
    assert_eq!(
        (left, last.map(|status| status.phase)),
        (None, Some(Phase::Starting)),
        "no park ran behind the unproven stop, and the link's cell holds the Starting status"
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));

    // The stop's two other sources: a start whose rollback stop ended unfinished, and a rig that records a
    // stop it could not prove behind a start that failed clean.
    let unfinished = Stopped::Unfinished("rollback".to_owned());
    let unstopped = Stopped::Unproven("rig-unstopped".to_owned());
    for (stop, marked, stopped) in [
        (Some("rollback"), false, unfinished),
        (None, true, unstopped),
    ] {
        let setup = owner_setup();
        let (mut rig, _) = super::owner_tests::rig(&arena);
        rig.driver_refused = Some(Refused {
            stop: stop.map(str::to_owned),
            ..Refused::new("driver-start")
        });
        let mut doubled = Doubled::new();
        if marked {
            doubled.unstopped = Unstopped::AtConnect;
        }
        assert_eq!(super::owner::PARKED.take(), None, "premise");
        let tenured = tenure_of(&mut rig, &mut doubled, &setup, 1);
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, "driver-start", &stopped),
            "{tenured:?}"
        );
        let (left, last) = super::owner::PARKED
            .take()
            .expect("an incarnation that ended");
        assert_eq!(
            (left, last.map(|status| status.phase)),
            (None, Some(Phase::Starting)),
            "{stopped:?}: no park ran behind a stop that is not proven"
        );
    }
}

/// What an incarnation left of a park: the park's exit, and the status in the link's cell.
type Parked = (Option<crate::host::Exit>, Option<crate::host::link::Status>);

/// A tenure over `doubled` that serves and then ends through a request to retire: a publisher's client marks
/// the bound volume's record as modified inside the open record's publication, and the duties take that as
/// the request. Returns the tenure, what its incarnation left of a park, and the rig's counts of stops and
/// contained disks.
fn retired_while_serving(doubled: &mut Doubled) -> (Tenured, Parked, (u32, u32)) {
    use crate::failover::records::Modification;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let released = Arc::new(AtomicBool::new(false));
    let watched = Arc::clone(&released);
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            watched.store(true, Ordering::Release);
        }
    }));
    // The publisher's client reads and replaces the bound volume's record alone, which holds no watermark
    // entry: the shard record and its checkpoint stay the owner's to write.
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let volume = VolumeId::new(&binding.volume).unwrap();
    let (client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let client = std::sync::Mutex::new(client);
    let (entered, held_out) = (AtomicBool::new(false), AtomicBool::new(false));
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) && !entered.swap(true, Ordering::AcqRel) {
            let mut client = client.lock().unwrap();
            let read = client.read_volume(volume).unwrap();
            let modified = VolumeRecord {
                modification: Some(Modification::InProgress),
                ..read.value().clone()
            };
            client.replace(&read, modified).unwrap();
            let started = Instant::now();
            while !released.load(Ordering::Acquire) {
                if started.elapsed() > Duration::from_secs(10) {
                    held_out.store(true, Ordering::Release);
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        put(dir, name, bytes, form)
    };
    assert_eq!(super::owner::PARKED.take(), None, "premise");
    let run = Run {
        publish: &publish,
        stops_at_open: false,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, doubled, &setup, run);
    assert!(
        !held_out.load(Ordering::Acquire),
        "premise: the driver's stop released the open record's writer: {tenured:?}"
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "premise: the tenure served: {tenured:?}"
    );
    assert!(
        (tenured.ended.as_deref()).is_some_and(|ended| ended.starts_with("Exit::Retire(")),
        "the duties took the volume's recorded modification as a request to retire: {tenured:?}"
    );
    let parked = super::owner::PARKED
        .take()
        .expect("an incarnation that ended");
    (tenured, parked, (rig.stops, rig.contained))
}

#[test]
fn a_serving_tenure_that_ends_through_a_retirement_request_parks_and_returns() {
    use crate::failover::report::Phase;
    let (tenured, (left, last), counts) = retired_while_serving(&mut Doubled::new());
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    assert_eq!(
        (left, last.as_ref().map(|status| status.phase)),
        (Some(crate::host::Exit::Stopped), Some(Phase::Parked)),
        "the park published its parked status and ended on the stop the owner's release raised"
    );
    let parked = last.expect("a parked status");
    let entry = parked.entry.expect("the entry of the tenure that ended");
    assert_eq!(
        (entry.tenure.is_some(), parked.ended.is_some()),
        (true, true),
        "the duties publish through the link, so the parked status keeps the tenure's entry"
    );
    assert_eq!(counts, (1, 0));
}

/// The driver's stop returns clean and the rig records, from that stop on, a stop it could not prove. The
/// tenure's result reads that record, and so does the stop the incarnation is answered with: the exit parks,
/// and no park and no parked status follow a stop that is not proven.
#[test]
fn a_returned_driver_whose_stop_the_rig_could_not_prove_runs_no_park_and_publishes_no_parked_status()
 {
    let mut doubled = Doubled {
        unstopped: Unstopped::AtStop,
        ..Doubled::new()
    };
    let (tenured, (left, last), counts) = retired_while_serving(&mut doubled);
    assert_eq!(
        tenured.stopped,
        Stopped::Unproven("rig-unstopped".to_owned()),
        "{tenured:?}"
    );
    assert_eq!(
        (left, last),
        (None, None),
        "no park ran behind the stop the rig could not prove, and the serving turns emptied the link's cell"
    );
    assert_eq!(counts, (1, 0), "the driver was stopped once");
}

#[test]
fn limits_below_the_deadline_floor_are_refused_bounds_ahead_of_every_store_write() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let floor = super::owner::DEADLINE_FLOOR_US;
    for (report, preempt) in [(10, 10), (floor - 1, floor), (floor, floor - 1)] {
        let mut doubled = Doubled {
            limits: ReservationLimits::new(8, 2, report, preempt).unwrap(),
            ..Doubled::new()
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "bounds"),
            "{report} {preempt}"
        );
        assert!(no_store(&setup));
    }
    assert_eq!((drivers.get(), rig.stops), (0, 0));

    let setup = owner_setup();
    let mut doubled = Doubled {
        limits: ReservationLimits::new(8, 2, floor, floor).unwrap(),
        ..Doubled::new()
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "both timeouts at the floor: {tenured:?}"
    );
}

#[test]
fn a_store_the_retirement_marker_names_is_refused_store_with_its_records_unchanged() {
    use std::os::unix::fs::MetadataExt;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    assert_eq!(
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 1).open,
        Opened::Cold
    );
    let store = std::fs::metadata(setup.state.join(crate::soak::STORE_DIR)).unwrap();
    let born = store
        .created()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH);
    let marker = format!("{} {}\n", store.ino(), born.unwrap().as_nanos());
    state::publish(
        &setup.lock.directory().anchored(),
        "soak-store.retiring",
        marker.as_bytes(),
    )
    .unwrap();
    let tenured = refused_with_no_driver(&setup, Run::of(2), "store");
    assert_eq!(tenured.reason.as_deref(), Some(MARKED), "{tenured:?}");

    let watermark = setup.state.join(crate::soak::STORE_DIR).join("watermark");
    let kept = std::fs::read(&watermark).unwrap();
    std::fs::write(&watermark, b"no watermark").unwrap();
    let tenured = refused_with_no_driver(&setup, Run::of(3), "store");
    assert_eq!(
        tenured.reason.as_deref(),
        Some(MARKED),
        "the marker is read ahead of the store's client: {tenured:?}"
    );
    assert_eq!(std::fs::read(&watermark).unwrap(), b"no watermark");
    std::fs::write(&watermark, kept).unwrap();
    let setup = owner_setup();
    let empty = setup.state.join(crate::soak::STORE_DIR);
    std::os::unix::fs::DirBuilderExt::mode(&mut std::fs::DirBuilder::new(), 0o700)
        .create(&empty)
        .unwrap();
    let store = std::fs::metadata(&empty).unwrap();
    let born = store
        .created()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH);
    let marker = format!("{} {}\n", store.ino(), born.unwrap().as_nanos());
    state::publish(
        &setup.lock.directory().anchored(),
        "soak-store.retiring",
        marker.as_bytes(),
    )
    .unwrap();
    let tenured = refused_with_no_driver(&setup, Run::of(1), "store");
    assert_eq!(tenured.reason.as_deref(), Some(MARKED), "{tenured:?}");
    assert!(
        absent(&empty.join("watermark")),
        "the store's client was not opened"
    );
}

/// A retirement marker beside no store names no directory, and the tenure removes it ahead of the store's making. The store the first tenure makes repeats the identity the marker held, as a filesystem can give a directory made behind a removal the removed directory's inode number and birth time, and the second tenure opens it. With the marker put back beside the store, a tenure ends as `store` while the identity repeats and opens the store once it reads its own.
#[test]
fn a_store_made_beside_a_marker_that_names_no_directory_opens_again_though_it_repeats_the_marker_s_identity()
 {
    use super::super::cell::owner::Repeating;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let marker = "7 11\n";
    state::publish(
        &setup.lock.directory().anchored(),
        "soak-store.retiring",
        marker.as_bytes(),
    )
    .unwrap();
    let repeating = Repeating::of(marker);
    let first = tenure_of(&mut rig, &mut doubled, &setup, 1);
    let second = tenure_of(&mut rig, &mut doubled, &setup, 2);
    assert_eq!(
        (first.open, second.open),
        (Opened::Cold, Opened::Warm),
        "{first:?} {second:?}"
    );
    assert!(absent(&setup.state.join("soak-store.retiring")));

    state::publish(
        &setup.lock.directory().anchored(),
        "soak-store.retiring",
        marker.as_bytes(),
    )
    .unwrap();
    let named = refused_with_no_driver(&setup, Run::of(3), "store");
    assert_eq!(
        named.reason.as_deref(),
        Some(MARKED),
        "premise: a tenure reads the store as the one the marker names: {named:?}"
    );
    drop(repeating);
    let own = tenure_of(&mut rig, &mut doubled, &setup, 4);
    assert_eq!(
        own.open,
        Opened::Warm,
        "premise: the store's own identity differs from the marker's: {own:?}"
    );
}

/// The tenure removes a marker that names no directory ahead of the store's making. A tenure whose unlink of that marker fails ends as `store` with the marker standing, no store made and no driver started. The next tenure reaches the marker's unlink and the sync behind it with the live name absent at both, the marker standing at the first and gone at the second, and opens a new store.
#[test]
fn a_tenure_removes_a_marker_that_names_no_directory_ahead_of_the_store_or_ends_store_with_none_made()
 {
    let setup = owner_setup();
    let retiring = setup.state.join("soak-store.retiring");
    let live = setup.state.join(crate::soak::STORE_DIR);
    let marker = "7 11\n";
    state::publish(
        &setup.lock.directory().anchored(),
        "soak-store.retiring",
        marker.as_bytes(),
    )
    .unwrap();
    assert!(no_store(&setup), "premise: the marker names no directory");

    let unlink = (RecordStep::Unlink, Scripted::Errno(libc::EIO));
    script(vec![unlink], Box::new(|_| {}));
    let tenured = refused_with_no_driver(&setup, Run::of(1), "store");
    unscripted();
    assert_eq!(
        tenured.reason.as_deref(),
        Some("soak-store InputOutputError")
    );
    assert!(
        no_store(&setup),
        "a tenure that ended as store made a store"
    );
    let stands = state::read(&setup.state, "soak-store.retiring").unwrap();
    assert_eq!(stands.as_deref(), Some(marker));

    let seen = Rc::new(std::cell::RefCell::new(Vec::new()));
    let noted = Rc::clone(&seen);
    let observe = Box::new(move |step| {
        if matches!(step, RecordStep::Unlink | RecordStep::DirectorySync) {
            let standing = (absent(&retiring), absent(&live));
            noted.borrow_mut().push((step, standing.0, standing.1));
        }
    });
    script(Vec::new(), observe);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let second = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
    unscripted();
    assert_eq!(second.open, Opened::Cold, "{second:?}");
    let removal = [
        (RecordStep::Unlink, false, true),
        (RecordStep::DirectorySync, true, true),
    ];
    let seen = seen.borrow();
    assert!(
        seen.windows(2).any(|pair| pair == removal),
        "the marker's removal ahead of the store: {seen:?}"
    );
    assert!(absent(&setup.state.join("soak-store.retiring")));
}

struct Swapping<'d> {
    doubled: &'d mut Doubled,
    swap: std::cell::RefCell<Option<Box<dyn FnOnce()>>>,
}

impl<'a> Inside<'a, Sim<'a>> for Swapping<'_> {
    type Inner = Reserving;

    fn limits(&self) -> ReservationLimits {
        if let Some(swap) = self.swap.borrow_mut().take() {
            swap();
        }
        Inside::<Sim<'a>>::limits(&*self.doubled)
    }

    fn issued(&self, rig: &Sim<'a>, caller: Pair) -> Pair {
        Inside::<Sim<'a>>::issued(&*self.doubled, rig, caller)
    }

    fn gated(&mut self, rig: &mut Sim<'a>) -> Result<Capped<SimDisk>, Refused> {
        Inside::<Sim<'a>>::gated(&mut *self.doubled, rig)
    }

    fn fresh(
        &mut self,
        rig: &mut Sim<'a>,
        _: &FreshRecords<'_>,
        _: Admitting,
        _: &Stored,
    ) -> Result<(Capped<SimDisk>, Attacher), Refused> {
        self.gated(rig).map(|disk| (disk, Attacher::Rig))
    }

    fn binds(&self, rig: &Sim<'a>, local: &FreshRecords<'_>) -> Result<(), String> {
        Inside::<Sim<'a>>::binds(&*self.doubled, rig, local)
    }

    fn unproven(&self, rig: &Sim<'a>) -> bool {
        Inside::<Sim<'a>>::unproven(&*self.doubled, rig)
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, pair: Pair) -> Capped<Reserving> {
        Inside::<Sim<'a>>::wrap(&mut *self.doubled, capped, pair)
    }

    fn unwrap(&mut self, disk: Capped<Reserving>) -> Capped<SimDisk> {
        Inside::<Sim<'a>>::unwrap(&mut *self.doubled, disk)
    }
}

#[test]
fn a_tenure_reads_the_retirement_marker_in_its_lock_s_directory_where_another_takes_its_path_behind_the_local_check()
 {
    use std::os::unix::fs::PermissionsExt;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let state = setup.state.clone();
    let parent = state.parent().unwrap();
    let aside = crate::scratch::own_dir(parent, "held-aside", 0o700);
    let substitute = crate::scratch::own_dir(parent, "substitute", 0o700);
    std::fs::set_permissions(&substitute, std::fs::Permissions::from_mode(0o700)).unwrap();
    let marker = "7 11\n";
    state::publish(&substitute, "soak-store.retiring", marker.as_bytes()).unwrap();
    let swapped = (state.clone(), aside.clone(), substitute.clone());
    let swap = Box::new(move || {
        std::fs::rename(&swapped.0, &swapped.1).unwrap();
        std::fs::rename(&swapped.2, &swapped.0).unwrap();
    });
    let mut swapping = Swapping {
        doubled: &mut doubled,
        swap: std::cell::RefCell::new(Some(swap)),
    };
    let tenured = tenured_by(&mut rig, &mut swapping, &setup, Run::of(1));
    assert!(swapping.swap.borrow().is_none(), "premise: the swap ran");
    std::fs::rename(&state, &substitute).unwrap();
    std::fs::rename(&aside, &state).unwrap();
    let kept = state::read(&substitute, "soak-store.retiring").unwrap();
    assert_eq!(kept.as_deref(), Some(marker), "{tenured:?}");
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "store")
    );
    let store = crate::soak::STORE_DIR;
    assert!(
        absent(&substitute.join(store)) && absent(&state.join(store)),
        "{tenured:?}"
    );
    std::fs::remove_dir_all(&substitute).unwrap();
}

#[test]
fn a_shape_the_storage_refuses_leaves_the_store_empty_and_the_corrected_shape_then_opens_fresh() {
    let setup = owner_setup();
    let idle = starved();
    assert!(sizing::sized(&widened(&idle), PATTERN, &BOUNDS).is_ok());
    let run = Run {
        shape: idle,
        ..Run::of(1)
    };
    refused_with_no_driver(&setup, run, "sizing-storage");
    assert!(store_records(&setup).is_empty());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh")
    );
}

#[test]
fn the_sizing_refuses_a_key_count_past_the_capture_s_slot_bound_ahead_of_every_store_write() {
    let keyed = |keys| Shape { keys, ..shape() };
    let overhead = sizing::object_slots(&widened(&keyed(0))).unwrap();
    let capture = sizing::CAPTURE_SLOTS as u64;
    let bound = (capture - overhead + 1).min(capture / 2 + 1);
    let past = sizing::sized(&widened(&keyed(bound)), PATTERN, &BOUNDS).unwrap_err();
    assert!(past.contains("capture's slot bound"), "{past}");
    let slots = sizing::object_slots(&widened(&keyed(bound))).unwrap();
    let pool = (bound * 2).max(slots);
    let named = format!(
        "KESTRIKE_CELL_KEYS: {bound} keys need a pool of {pool} slots, which passes the capture's slot bound of {capture}"
    );
    assert_eq!(past, named);
    let below = sizing::sized(&widened(&keyed(bound - 1)), PATTERN, &BOUNDS);
    assert!(
        (below.as_ref().err()).is_none_or(|why| !why.contains("capture")),
        "{below:?}"
    );
    let setup = owner_setup();
    let run = Run {
        shape: keyed(bound),
        ..Run::of(1)
    };
    refused_with_no_driver(&setup, run, "sizing-pattern");
}

#[test]
fn a_shape_of_one_operation_in_flight_opens_fresh_and_then_warm() {
    let setup = owner_setup();
    let single = Shape {
        concurrency: 1,
        ..shape()
    };
    let arena = single.arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let run = |ordinal| Run {
        shape: single.clone(),
        ..Run::of(ordinal)
    };
    let mut doubled = Doubled::new();
    let first = tenured_by(&mut rig, &mut doubled, &setup, run(1));
    assert_eq!(
        (first.open, first.code.as_str(), &first.ended),
        (Opened::Cold, "opened fresh", &None)
    );
    let second = tenured_by(&mut rig, &mut doubled, &setup, run(2));
    assert_eq!(
        (second.open, second.code.as_str(), &second.ended),
        (Opened::Warm, "opened warm", &None)
    );
    assert_eq!(rig.stops, 2);
}

#[test]
fn the_bring_up_charges_the_rig_s_attach_budget() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    for (budget, started, charged) in [(1 << 16, 0, false), (3 << 19, 1, true)] {
        let (mut rig, drivers) = rig(&arena);
        rig.budget = budget;
        let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
        assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
        assert_eq!(
            (drivers.get(), rig.stops),
            (started, started),
            "{tenured:?}"
        );
        let reason = tenured.reason.as_deref().unwrap_or_default();
        let memory = format!("capture Memory(EngineBudgetExceeded {{ limit: {budget}, used: ");
        let uncharged = format!("{memory}0,");
        assert!(reason.starts_with(&memory), "{tenured:?}");
        assert_eq!(reason.starts_with(&uncharged), !charged, "{tenured:?}");
    }
}

#[test]
fn a_failed_turn_clock_advances_each_reading_past_the_patience_and_raises_the_stop() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut sim, _) = rig(&arena);
    let rig = std::cell::RefCell::new(&mut sim);
    let platform = TestPlatform::heap(4096);
    let reads = Cell::new(0_u32);
    let ticks = || {
        reads.set(reads.get() + 1);
        (reads.get() == 1).then_some(5_000_000)
    };
    let stop = AtomicBool::new(false);
    for patience in [10, 0] {
        reads.set(0);
        stop.store(false, Ordering::Release);
        let turns = super::owner::Turns::new(&rig, &platform, &ticks, patience, &stop);
        assert_eq!(turns.read(), Some(5_000));
        assert_eq!(turns.read(), None);
        assert!(turns.failed() && stop.load(Ordering::Acquire));
        let mut last = 5_000 + patience + 1;
        for _ in 0..3 {
            let now = turns.now();
            assert_eq!(now, last + patience + 1, "{now} after {last}");
            last = now;
        }
    }
}

fn undrained() -> Stopped {
    Stopped::Unfinished("the serving loop ended with no drain".to_owned())
}

/// `clock_ended` returns `true` if the open's submission preceded the clock's failure.
///
/// It treats a numeric `first_publish.turn_us` in the start record as evidence of the open's submission. A numeric
/// turn requires a cold open whose `ended` is `clock` or starts with `clock, `. A null turn requires an open refused
/// with code `clock`. Both require one stop or one containment of the driver.
fn clock_ended(setup: &Setup, rig: &Sim<'_>, tenured: &Tenured, what: &str) -> bool {
    let start = record(setup, "cell-gated.1");
    let first = &start["first_publish"];
    assert!(
        first.is_null() || first["cause"] == "cold-open",
        "{what}: {start}"
    );
    let turn = &first["turn_us"];
    assert!(turn.is_null() || turn.is_u64(), "{what}: {start}");
    let submitted = turn.is_u64();
    let open = record(setup, "cell-open.1");
    let recorded = (open["open"].as_str(), open["reason_code"].as_str());
    let returned = (tenured.open, tenured.code.as_str());
    if submitted {
        assert_eq!(
            returned,
            (Opened::Cold, "opened fresh"),
            "{what}: {tenured:?}"
        );
        assert_eq!(recorded, (Some("cold"), Some("opened fresh")), "{what}");
        let ended = tenured.ended.as_deref();
        assert!(
            ended.is_some_and(|ended| ended == "clock" || ended.starts_with("clock, ")),
            "{what}: {tenured:?}"
        );
    } else {
        assert_eq!(returned, (Opened::Refused, "clock"), "{what}: {tenured:?}");
        assert_eq!(recorded, (Some("refused"), Some("clock")), "{what}");
    }
    assert_eq!(tenured.record, Recorded::Written, "{what}: {tenured:?}");
    match (rig.stops, rig.contained) {
        (1, 0) if submitted => assert!(
            [Stopped::Clean, undrained()].contains(&tenured.stopped),
            "{what}: {tenured:?}"
        ),
        (1, 0) => assert_eq!(tenured.stopped, Stopped::Clean, "{what}: {tenured:?}"),
        (0, 1) => assert!(
            matches!(tenured.stopped, Stopped::Unproven(_)),
            "{what}: {tenured:?}"
        ),
        other => panic!("{what}: one stop or one containment, not {other:?}: {tenured:?}"),
    }
    submitted
}

#[test]
fn a_clock_that_fails_ends_the_tenure_with_the_clock_s_code_within_the_watchdog() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let reads = Cell::new(0_u32);
    let ticks = || {
        reads.set(reads.get() + 1);
        (reads.get() < 40).then(boot_ticks).flatten()
    };
    let run = Run {
        ticks_ns: &ticks,
        stops_at_open: false,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    clock_ended(&setup, &rig, &tenured, "from the 40th reading");
}

#[test]
fn a_serving_end_other_than_a_requested_stop_is_named_beside_an_accepted_open() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let run = Run {
        opened: &|_| panic!("the hook fails"),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
    let undrained = Stopped::Unfinished("the serving loop ended with no drain".to_owned());
    assert_eq!((tenured.open, &tenured.stopped), (Opened::Cold, &undrained));
    assert_eq!(
        tenured.ended.as_deref(),
        Some("Exit::Rerun(Unwound)"),
        "{tenured:?}"
    );

    let failing = Cell::new(false);
    let ticks = || (!failing.get()).then(boot_ticks).flatten();
    let stop = AtomicBool::new(false);
    let run = Run {
        opened: &|_| failing.set(true),
        ticks_ns: &ticks,
        stop: Some(&stop),
        stops_at_open: false,
        ..Run::of(2)
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
    assert_eq!(
        (tenured.open, tenured.ended.as_deref()),
        (Opened::Warm, Some("clock")),
        "{tenured:?}"
    );
    assert!(
        stop.load(Ordering::Acquire),
        "the failed reading raised the stop"
    );
}

#[test]
fn a_serving_end_with_no_drain_leaves_no_socket_in_the_locked_directory() {
    use std::os::unix::fs::FileTypeExt;
    let setup = owner_setup();
    let socket = setup.state.join(super::super::cell::channel::SOCKET);
    let bound =
        || std::fs::symlink_metadata(&socket).is_ok_and(|entry| entry.file_type().is_socket());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let (stop, at_open) = (AtomicBool::new(false), Cell::new(None));
    let unwinds = |_: &Setup| {
        at_open.set(Some(bound()));
        panic!("the hook fails");
    };
    let stops = |_: &Setup| {
        at_open.set(Some(bound()));
        stop.store(true, Ordering::Release);
    };
    let unwound = Run {
        opened: &unwinds,
        ..Run::of(1)
    };
    let stopped = Run {
        opened: &stops,
        stop: Some(&stop),
        stops_at_open: false,
        ..Run::of(2)
    };
    for (what, run) in [("a hook that unwinds", unwound), ("a raised stop", stopped)] {
        at_open.set(None);
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        assert_eq!(tenured.stopped, undrained(), "{what}: {tenured:?}");
        assert_eq!(at_open.get(), Some(true), "{what}: the socket at the open");
        assert!(absent(&socket), "{what}: the server's drop: {tenured:?}");
    }
}

fn names_a_publish(name: &str, bytes: &[u8]) -> bool {
    let turn = |start: serde_json::Value| start["first_publish"]["turn_us"].is_u64();
    name.starts_with("cell-gated.") && serde_json::from_slice(bytes).is_ok_and(turn)
}

#[test]
fn a_refusal_ahead_of_any_accepted_line_links_its_line_only_where_the_name_is_vacant() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Left {
        Vacant,
        StagingStands,
        Link,
        File,
        Other,
        ReplacedAtTheSync,
        RefusedBytesReplaceTheLineAtTheSync,
        RefusedLink,
        FailedSync,
    }
    let rows = [
        Left::Vacant,
        Left::StagingStands,
        Left::Link,
        Left::File,
        Left::Other,
        Left::ReplacedAtTheSync,
        Left::RefusedBytesReplaceTheLineAtTheSync,
        Left::RefusedLink,
        Left::FailedSync,
    ];
    for row in rows {
        let setup = owner_setup();
        let opens = AtomicU32::new(0);
        let planted = Planted::default();
        let outgoing = Outgoing::default();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        rig.driver_refused = Some(Refused::new("driver-start"));
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if name.starts_with("cell-open.") {
                opens.fetch_add(1, Ordering::AcqRel);
            }
            if !name.starts_with("cell-gated.") {
                return put(dir, name, bytes, form);
            }
            let at = dir.join("cell-open.1");
            match row {
                Left::Vacant => {}
                Left::StagingStands => {
                    let staging = dir.join("cell-open.1.tmp");
                    std::fs::write(&staging, FOREIGN)?;
                    *planted.lock().unwrap() = Some(identity(&staging));
                }
                Left::Link if absent(&at) => {
                    std::os::unix::fs::symlink("cell-tenure.1", &at)?;
                    *planted.lock().unwrap() = Some(identity(&at));
                }
                Left::Link => {}
                Left::File if absent(&at) => arrival(dir, OTHER, &planted)(),
                Left::File => {}
                Left::Other => state::PLACING.set(Some(Box::new(arrival(dir, OTHER, &planted)))),
                Left::ReplacedAtTheSync | Left::RefusedBytesReplaceTheLineAtTheSync => {
                    let (held, planted) = (dir.to_owned(), Arc::clone(&planted));
                    let copied = row == Left::RefusedBytesReplaceTheLineAtTheSync;
                    let observe = at_the_sync(dir, &outgoing, move |stood| {
                        let bytes = match copied {
                            true => stood.unwrap_or_default(),
                            false => OTHER.to_vec(),
                        };
                        arrival(&held, &bytes, &planted)();
                    });
                    let scripts = move || script(Vec::new(), observe);
                    state::PLACING.set(Some(Box::new(scripts)));
                }
                Left::RefusedLink => state::REFUSED.set(Some(libc::ENOSPC)),
                Left::FailedSync => {
                    let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
                    let observe = at_the_sync(dir, &outgoing, |_| {});
                    let scripts = move || script(vec![sync], observe);
                    state::PLACING.set(Some(Box::new(scripts)));
                }
            }
            put(dir, name, bytes, form)
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let reached = unscripted();
        let unrun = state::PLACING.take().is_some() || state::REFUSED.take().is_some();
        let label = format!("{row:?}: {tenured:?}");
        assert_eq!(
            (tenured.open, tenured.code.as_str(), drivers.get()),
            (Opened::Refused, "driver-start", 0),
            "{label}"
        );
        let outgoing = outgoing.lock().unwrap().clone().flatten();
        if matches!(
            row,
            Left::ReplacedAtTheSync | Left::RefusedBytesReplaceTheLineAtTheSync | Left::FailedSync
        ) {
            let stood = (outgoing.as_deref())
                .and_then(|stood| serde_json::from_slice::<serde_json::Value>(stood).ok());
            let stood = (stood.as_ref()).map(|stood| (&stood["open"], &stood["reason_code"]));
            assert_eq!(
                stood,
                Some((&"refused".into(), &"driver-start".into())),
                "{label}: the premise, the refused line stands at its sync"
            );
        }
        if row == Left::StagingStands {
            let staging = state::read_bounded(&setup.state, "cell-open.1.tmp", FOREIGN.len());
            assert_eq!(staging.unwrap().as_deref(), Some(FOREIGN), "{label}");
            let planted = (planted.lock().unwrap()).expect("the premise: the staging file");
            let staging = identity(&setup.state.join("cell-open.1.tmp"));
            assert_eq!(staging, planted, "{label}: the staging file by its inode");
        }
        let path = setup.state.join("cell-open.1");
        let ended = tenured.ended.as_deref();
        match row {
            Left::Vacant | Left::StagingStands => {
                let open = record(&setup, "cell-open.1");
                assert_eq!(
                    (&open["open"], &open["reason_code"]),
                    (&"refused".into(), &"driver-start".into()),
                    "{label}"
                );
                assert_eq!(tenured.record, Recorded::Written, "{label}");
            }
            Left::RefusedLink | Left::FailedSync => {
                let kind = match row {
                    Left::RefusedLink => io::ErrorKind::StorageFull,
                    _ => io::Error::from_raw_os_error(libc::EIO).kind(),
                };
                let failed = format!("open record {kind:?}");
                assert_eq!(
                    (tenured.record, ended),
                    (Recorded::Unresolved, Some(failed.as_str())),
                    "{label}"
                );
                match row {
                    Left::RefusedLink => assert!(absent(&path), "{label}"),
                    _ => {
                        let failed = (RecordStep::DirectorySync, Some(Scripted::Errno(libc::EIO)));
                        assert!(
                            reached.contains(&failed),
                            "{label}: the refusal's directory sync fails: {reached:?}"
                        );
                        let open = record(&setup, "cell-open.1");
                        assert_eq!(
                            (&open["open"], &open["reason_code"]),
                            (&"refused".into(), &"driver-start".into()),
                            "{label}: the refused line stands behind its failed sync"
                        );
                    }
                }
            }
            _ => {
                let planted =
                    (planted.lock().unwrap()).expect("the premise: an entry stood at the name");
                assert_eq!(identity(&path), planted, "{label}: the entry by its inode");
                match row {
                    Left::Link => {
                        let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
                        assert!(kind.is_symlink(), "{label}");
                    }
                    Left::RefusedBytesReplaceTheLineAtTheSync => assert_eq!(
                        std::fs::read(&path).ok(),
                        outgoing,
                        "{label}: the copy of the refused line"
                    ),
                    _ => assert_eq!(std::fs::read(&path).unwrap(), OTHER, "{label}"),
                }
                let stays = "cell-open.1 holds another writer's entry, which stays";
                assert_eq!(
                    (tenured.record, ended),
                    (Recorded::Unresolved, Some(stays)),
                    "{label}"
                );
            }
        }
        assert!(
            !unrun,
            "{label}: the row's arrival or fault is reached inside the refusal's install"
        );
        assert_eq!(
            opens.load(Ordering::Acquire),
            0,
            "{label}: no publisher call for the open record"
        );
    }
}

#[test]
fn an_accepted_line_s_first_write_keeps_a_staging_file_planted_ahead_of_it_and_returns_its_refusal()
{
    for arrives in [false, true] {
        let setup = owner_setup();
        let staging = setup.state.join("cell-open.1.tmp");
        std::fs::write(&staging, FOREIGN).unwrap();
        let planted = identity(&staging);
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let accepted = Arc::new(std::sync::Mutex::new(None));
        let arrived = Planted::default();
        if arrives {
            let (state, line, arrived) = (
                setup.state.clone(),
                Arc::clone(&accepted),
                Arc::clone(&arrived),
            );
            let counted = Rc::clone(&drivers);
            rig.watch = Some(Box::new(move |control| match control {
                Some(_) => counted.set(counted.get() + 1),
                None => {
                    let line: Option<Vec<u8>> = line.lock().unwrap().clone();
                    let line = line.expect("the premise: the accepted line's first write");
                    arrival(&state, &line, &arrived)();
                }
            }));
        }
        let returned = std::sync::Mutex::new(Vec::new());
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            let written = put(dir, name, bytes, form);
            if name.starts_with("cell-open.") {
                let refused = written.as_ref().is_err_and(state::foreign_staging);
                returned.lock().unwrap().push((form, refused));
                *accepted.lock().unwrap() = Some(bytes.to_vec());
            }
            written
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let label = format!("arrives {arrives}: {tenured:?}");
        assert_eq!(
            *returned.lock().unwrap(),
            [(Put::First, true)],
            "{label}: one first write, refused for the staging file"
        );
        assert_eq!(
            identity(&staging),
            planted,
            "{label}: the staging file by its inode"
        );
        assert_eq!(
            std::fs::read(&staging).unwrap(),
            FOREIGN,
            "{label}: its bytes"
        );
        assert_eq!(tenured.open, Opened::Refused, "{label}");
        let kept = "cell-open.1's staging name holds another writer's entry, which stays";
        let reason = tenured.reason.as_deref().unwrap_or_default();
        assert!(reason.contains(kept), "{label}");
        let path = setup.state.join("cell-open.1");
        match arrives {
            false => {
                let open = record(&setup, "cell-open.1");
                assert_eq!(open["open"], "refused", "{label}");
                assert_eq!(tenured.record, Recorded::Written, "{label}");
            }
            true => {
                let line = accepted.lock().unwrap().clone();
                assert_eq!(
                    std::fs::read(&path).ok(),
                    line,
                    "{label}: the entry's bytes"
                );
                let arrived = (arrived.lock().unwrap()).expect("the premise: the entry arrived");
                assert_eq!(identity(&path), arrived, "{label}: the entry by its inode");
                assert_eq!(tenured.record, Recorded::Unresolved, "{label}");
                let stays = "cell-open.1 holds an entry of no confirmed publication, which stays";
                let ended = tenured.ended.as_deref().unwrap_or_default();
                assert!(ended.contains(stays), "{label}");
            }
        }
        assert_eq!((drivers.get(), rig.stops), (1, 1), "{label}");
    }
}

fn rewritten_in_place(path: &std::path::Path) -> bool {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let opened = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path);
    let Ok(mut file) = opened else {
        return false;
    };
    file.write_all(OTHER).unwrap();
    true
}

#[test]
fn an_open_record_rewritten_in_place_behind_its_link_reads_unresolved_and_its_bytes_stay() {
    for accepted in [true, false] {
        let setup = owner_setup();
        let path = setup.state.join("cell-open.1");
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        if !accepted {
            rig.driver_refused = Some(Refused::new("driver-start"));
        }
        let linked = Arc::new(std::sync::Mutex::new(None));
        if accepted {
            let (at, seen) = (path.clone(), Arc::clone(&linked));
            rig.watch = Some(Box::new(move |control| {
                let due = control.is_none() && seen.lock().unwrap().is_none();
                if due && rewritten_in_place(&at) {
                    *seen.lock().unwrap() = Some(identity(&at));
                }
            }));
        }
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            let written = put(dir, name, bytes, form);
            if name.starts_with("cell-open.") && accepted {
                let line = std::fs::read(&path).ok();
                assert_eq!(
                    line.as_deref(),
                    Some(bytes),
                    "the premise: the accepted line stands"
                );
            }
            if name.starts_with("cell-gated.") && !accepted {
                let (at, seen) = (path.clone(), Arc::clone(&linked));
                let observe = move |step| {
                    let due = step == RecordStep::DirectorySync && seen.lock().unwrap().is_none();
                    if due && rewritten_in_place(&at) {
                        *seen.lock().unwrap() = Some(identity(&at));
                    }
                };
                script(Vec::new(), Box::new(observe));
            }
            written
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        unscripted();
        let label = format!("accepted {accepted}: {tenured:?}");
        let open = match accepted {
            true => Opened::Cold,
            false => Opened::Refused,
        };
        assert_eq!(tenured.open, open, "{label}");
        let planted =
            (linked.lock().unwrap()).expect("the premise: the line was rewritten in place");
        assert_eq!(
            identity(&path),
            planted,
            "{label}: the linked entry by its inode"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            OTHER,
            "{label}: the other bytes stay"
        );
        assert_eq!(tenured.record, Recorded::Unresolved, "{label}");
        let stays = "cell-open.1 holds another writer's entry, which stays";
        let ended = tenured.ended.as_deref().unwrap_or_default();
        assert!(ended.contains(stays), "{label}");
    }
}

#[test]
fn an_accepted_open_whose_record_name_is_absent_or_unreadable_at_the_return_reads_unresolved() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum AtTheStop {
        Removed,
        ALink,
    }
    for row in [AtTheStop::Removed, AtTheStop::ALink] {
        let setup = owner_setup();
        let path = setup.state.join("cell-open.1");
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let stood = Arc::new(std::sync::Mutex::new(None));
        let (at, seen) = (path.clone(), Arc::clone(&stood));
        rig.watch = Some(Box::new(move |control| {
            if control.is_some() || seen.lock().unwrap().is_some() {
                return;
            }
            let line = std::fs::read(&at).ok();
            std::fs::remove_file(&at).unwrap();
            if row == AtTheStop::ALink {
                std::os::unix::fs::symlink("cell-tenure.1", &at).unwrap();
            }
            *seen.lock().unwrap() = Some(line);
        }));
        let accepted = std::sync::Mutex::new(None);
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if name.starts_with("cell-open.") {
                *accepted.lock().unwrap() = Some(bytes.to_vec());
            }
            put(dir, name, bytes, form)
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let label = format!("{row:?}: {tenured:?}");
        let accepted = accepted.lock().unwrap().clone();
        assert!(
            accepted.is_some(),
            "{label}: the premise, the accepted line's publish"
        );
        assert_eq!(
            *stood.lock().unwrap(),
            Some(accepted),
            "{label}: the premise, the accepted line stands as the driver stops"
        );
        assert_eq!(tenured.open, Opened::Cold, "{label}");
        assert_eq!(tenured.record, Recorded::Unresolved, "{label}");
        let ended = tenured.ended.as_deref().unwrap_or_default();
        match row {
            AtTheStop::Removed => {
                assert!(absent(&path), "{label}");
                assert!(ended.contains("cell-open.1 is absent"), "{label}");
            }
            AtTheStop::ALink => {
                let kind = std::fs::symlink_metadata(&path).unwrap().file_type();
                assert!(kind.is_symlink(), "{label}: the link stays");
                let kind = io::Error::from_raw_os_error(libc::ELOOP).kind();
                let unread = format!("open record {kind:?}");
                assert!(ended.contains(&unread), "{label}");
            }
        }
    }
}

const TAIL: &[u8] = b"another writer's tail\n";

/// `grown_in_place` appends `TAIL` to the file at `path`, which keeps its inode, and returns the bytes ahead of
/// the append, or `None` where the open for the append fails.
fn grown_in_place(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let opened = std::fs::OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path);
    let mut file = opened.ok()?;
    let line = std::fs::read(path).unwrap();
    file.write_all(TAIL).unwrap();
    Some(line)
}

/// `run_past_the_read_limit` returns the run name that makes a fresh setup's tenure write an open record of
/// `state::TEXT_LIMIT + 1` bytes: the accepted line, or the refused line where `refused` is set.
fn run_past_the_read_limit(refused: bool) -> String {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    if refused {
        rig.driver_refused = Some(Refused::new("driver-start"));
    }
    tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    let written = std::fs::read(setup.state.join("cell-open.1"))
        .unwrap()
        .len();
    let pad = (state::TEXT_LIMIT + 1).checked_sub(written);
    let pad = pad.expect("the premise: an open record within the read limit");
    format!("{}{}", rig.run, "x".repeat(pad))
}

#[test]
fn an_open_record_one_byte_past_the_read_limit_grown_in_place_behind_its_link_reads_unresolved() {
    for accepted in [true, false] {
        let long = run_past_the_read_limit(!accepted);
        let setup = owner_setup();
        let path = setup.state.join("cell-open.1");
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        rig.run = long;
        if !accepted {
            rig.driver_refused = Some(Refused::new("driver-start"));
        }
        let grown = Arc::new(std::sync::Mutex::new(None));
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            let written = put(dir, name, bytes, form);
            if name.starts_with("cell-open.") && written.is_ok() {
                let line = grown_in_place(&path).map(|line| (line, identity(&path)));
                *grown.lock().unwrap() = line;
            }
            if name.starts_with("cell-gated.") && !accepted {
                let (at, seen) = (path.clone(), Arc::clone(&grown));
                let observe = move |step| {
                    if step != RecordStep::DirectorySync || seen.lock().unwrap().is_some() {
                        return;
                    }
                    let line = grown_in_place(&at).map(|line| (line, identity(&at)));
                    *seen.lock().unwrap() = line;
                };
                script(Vec::new(), Box::new(observe));
            }
            written
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        unscripted();
        let label = format!("accepted {accepted}: {tenured:?}");
        let (line, planted) =
            (grown.lock().unwrap().take()).expect("the premise: the line was grown in place");
        assert_eq!(
            line.len(),
            state::TEXT_LIMIT + 1,
            "{label}: the premise, a line one byte past the read limit"
        );
        assert_eq!(
            identity(&path),
            planted,
            "{label}: the linked entry by its inode"
        );
        assert_eq!(
            std::fs::read(&path).unwrap(),
            [line.as_slice(), TAIL].concat(),
            "{label}: the grown bytes stay"
        );
        assert_eq!(tenured.open == Opened::Refused, !accepted, "{label}");
        assert_eq!(tenured.record, Recorded::Unresolved, "{label}");
        let stays = "cell-open.1 holds another writer's entry, which stays";
        let ended = tenured.ended.as_deref().unwrap_or_default();
        assert!(ended.contains(stays), "{label}");
    }
}

#[test]
fn a_refused_open_behind_an_unreadable_entry_at_the_open_record_s_name_leaves_that_entry() {
    let setup = owner_setup();
    let opens = AtomicU32::new(0);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if !name.starts_with("cell-open.") {
            return put(dir, name, bytes, form);
        }
        match opens.fetch_add(1, Ordering::AcqRel) {
            0 => {
                std::os::unix::fs::symlink("cell-tenure.1", dir.join(name))?;
                Err(io::Error::other("behind the rename"))
            }
            _ => put(dir, name, bytes, form),
        }
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    let kind = std::fs::symlink_metadata(setup.state.join("cell-open.1"))
        .unwrap()
        .file_type();
    assert!(kind.is_symlink(), "{tenured:?}: the other entry stays");
    assert_eq!(tenured.record, Recorded::Unresolved, "{tenured:?}");
    assert_eq!(opens.load(Ordering::Acquire), 1, "{tenured:?}");
}

#[test]
fn an_open_record_that_fails_behind_its_rename_leaves_no_accepted_record_beside_a_refused_open() {
    let setup = owner_setup();
    let opens = AtomicU32::new(0);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if !name.starts_with("cell-open.") {
            return put(dir, name, bytes, form);
        }
        match opens.fetch_add(1, Ordering::AcqRel) {
            0 => put(dir, name, bytes, form).and(Err(io::Error::other("behind the rename"))),
            _ => put(dir, name, bytes, form),
        }
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "Exit::Fault", Recorded::Written),
        "{tenured:?}"
    );
    let open = record(&setup, "cell-open.1");
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"refused".into(), &"Exit::Fault".into()),
        "{tenured:?}"
    );
    assert_eq!(opens.load(Ordering::Acquire), 1, "{tenured:?}");
}

const OTHER: &[u8] = b"another writer's open record\n";

type Planted = Arc<std::sync::Mutex<Option<(u64, u64)>>>;

fn identity(path: &std::path::Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino())
}

/// The file of the host-local record of `setup`: its device and inode, and its bytes. A persist of the record
/// installs a new file, of another inode, whatever bytes it holds.
pub(super) fn local_file(setup: &Setup) -> ((u64, u64), Vec<u8>) {
    let path = setup.state.join("authority");
    (identity(&path), std::fs::read(&path).unwrap())
}

type Outgoing = Arc<std::sync::Mutex<Option<Option<Vec<u8>>>>>;

fn at_the_sync(
    dir: &std::path::Path,
    outgoing: &Outgoing,
    arrive: impl FnOnce(Option<Vec<u8>>) + 'static,
) -> Box<dyn FnMut(RecordStep)> {
    let (at, outgoing) = (dir.join("cell-open.1"), Arc::clone(outgoing));
    let mut arrive = Some(arrive);
    Box::new(move |step| {
        if step == RecordStep::DirectorySync
            && let Some(arrive) = arrive.take()
        {
            let stood = std::fs::read(&at).ok();
            *outgoing.lock().unwrap() = Some(stood.clone());
            arrive(stood);
        }
    })
}

fn arrival(
    dir: &std::path::Path,
    bytes: &[u8],
    planted: &Planted,
) -> impl FnOnce() + Send + 'static {
    let (side, at) = (dir.join("side"), dir.join("cell-open.1"));
    let (bytes, planted) = (bytes.to_vec(), Arc::clone(planted));
    move || {
        std::fs::write(&side, &bytes).unwrap();
        std::fs::rename(&side, &at).unwrap();
        *planted.lock().unwrap() = Some(identity(&at));
    }
}

fn spare_of(accepted: &[u8]) -> Vec<u8> {
    let mut line: serde_json::Value = serde_json::from_slice(accepted).unwrap();
    for (member, value) in [("open", "refused"), ("reason_code", "record")] {
        line[member] = value.into();
    }
    for member in ["generation", "session"] {
        line[member] = serde_json::Value::Null;
    }
    format!("{line}\n").into_bytes()
}

#[test]
fn a_refused_open_behind_a_failed_accepted_line_leaves_another_writer_s_entry_whenever_it_arrives()
{
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Arrives {
        ReplacedAtTheFirstPublish,
        SpareBytesAtTheFirstPublish,
        AcceptedBytesAtTheFirstLinkBehindAFailedSync,
        AcceptedBytesReplaceTheLinkAtAFailedSync,
        SpareBytesBehindAPlainFirstError,
        BehindAPlainFirstError,
        InsideTheSpareInstall,
        AcceptedBytesInsideTheSpareInstall,
        AcceptedBytesReplaceTheSpareAtItsSync,
        SpareBytesReplaceTheSpareAtItsSync,
        AtTheStop,
        InsideTheRefusalInstall,
        OverLimitBehindAPlainFirstError,
        SpareBytesAtTheStopBehindARefusedSpareLink,
    }
    let rows = [
        Arrives::ReplacedAtTheFirstPublish,
        Arrives::SpareBytesAtTheFirstPublish,
        Arrives::AcceptedBytesAtTheFirstLinkBehindAFailedSync,
        Arrives::AcceptedBytesReplaceTheLinkAtAFailedSync,
        Arrives::SpareBytesBehindAPlainFirstError,
        Arrives::BehindAPlainFirstError,
        Arrives::InsideTheSpareInstall,
        Arrives::AcceptedBytesInsideTheSpareInstall,
        Arrives::AcceptedBytesReplaceTheSpareAtItsSync,
        Arrives::SpareBytesReplaceTheSpareAtItsSync,
        Arrives::AtTheStop,
        Arrives::InsideTheRefusalInstall,
        Arrives::OverLimitBehindAPlainFirstError,
        Arrives::SpareBytesAtTheStopBehindARefusedSpareLink,
    ];
    for row in rows {
        let setup = owner_setup();
        let opens = AtomicU32::new(0);
        let planted = Planted::default();
        let outgoing = Outgoing::default();
        let spare = Arc::new(std::sync::Mutex::new(None::<Vec<u8>>));
        let first = std::sync::Mutex::new(Vec::new());
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        if row == Arrives::OverLimitBehindAPlainFirstError {
            rig.run = run_past_the_read_limit(false);
        }
        let stopping = matches!(row, Arrives::AtTheStop | Arrives::InsideTheRefusalInstall);
        let mut at_stop = stopping.then(|| arrival(&setup.state, OTHER, &planted));
        let unlinked = row == Arrives::SpareBytesAtTheStopBehindARefusedSpareLink;
        let mut spare_at_stop = unlinked.then(|| {
            (
                Arc::clone(&spare),
                setup.state.clone(),
                Arc::clone(&planted),
            )
        });
        let stood = Arc::new(std::sync::Mutex::new(None));
        let (seen, name) = (Arc::clone(&stood), setup.state.join("cell-open.1"));
        rig.watch = Some(Box::new(move |control| {
            if control.is_some() {
                return;
            }
            *seen.lock().unwrap() = std::fs::read(&name).ok();
            if let Some((offered, dir, planted)) = spare_at_stop.take() {
                let own = offered.lock().unwrap().clone();
                let own = own.expect("the premise: the accepted line's publish");
                arrival(&dir, &own, &planted)();
            }
            match at_stop.take() {
                Some(arrive) if row == Arrives::AtTheStop => arrive(),
                Some(arrive) => state::PLACING.set(Some(Box::new(arrive))),
                None => {}
            }
        }));
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if !name.starts_with("cell-open.") {
                return put(dir, name, bytes, form);
            }
            if opens.fetch_add(1, Ordering::AcqRel) > 0 {
                if let Some(arrive) = state::PLACING.take() {
                    arrive();
                }
                return put(dir, name, bytes, form);
            }
            let own = spare_of(bytes);
            *spare.lock().unwrap() = Some(own.clone());
            *first.lock().unwrap() = bytes.to_vec();
            match row {
                Arrives::ReplacedAtTheFirstPublish => {
                    arrival(dir, OTHER, &planted)();
                    put(dir, name, bytes, form)
                }
                Arrives::SpareBytesAtTheFirstPublish => {
                    arrival(dir, &own, &planted)();
                    put(dir, name, bytes, form)
                }
                Arrives::AcceptedBytesAtTheFirstLinkBehindAFailedSync => {
                    arrival(dir, bytes, &planted)();
                    let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
                    script(vec![sync], Box::new(|_| {}));
                    let linked = put(dir, name, bytes, form);
                    unscripted();
                    linked
                }
                Arrives::AcceptedBytesReplaceTheLinkAtAFailedSync => {
                    let arrive = arrival(dir, bytes, &planted);
                    let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
                    script(vec![sync], at_the_sync(dir, &outgoing, move |_| arrive()));
                    let linked = put(dir, name, bytes, form);
                    unscripted();
                    linked
                }
                Arrives::SpareBytesBehindAPlainFirstError => {
                    arrival(dir, &own, &planted)();
                    Err(io::Error::other("behind the rename"))
                }
                Arrives::BehindAPlainFirstError => {
                    arrival(dir, OTHER, &planted)();
                    Err(io::Error::other("behind the rename"))
                }
                Arrives::InsideTheSpareInstall => {
                    state::PLACING.set(Some(Box::new(arrival(dir, OTHER, &planted))));
                    Err(io::Error::other("ahead of the rename"))
                }
                Arrives::AcceptedBytesInsideTheSpareInstall => {
                    state::PLACING.set(Some(Box::new(arrival(dir, bytes, &planted))));
                    Err(io::Error::other("ahead of the rename"))
                }
                Arrives::AcceptedBytesReplaceTheSpareAtItsSync
                | Arrives::SpareBytesReplaceTheSpareAtItsSync => {
                    let planting = match row {
                        Arrives::AcceptedBytesReplaceTheSpareAtItsSync => bytes,
                        _ => own.as_slice(),
                    };
                    let arrive = arrival(dir, planting, &planted);
                    script(Vec::new(), at_the_sync(dir, &outgoing, move |_| arrive()));
                    Err(io::Error::other("ahead of the rename"))
                }
                Arrives::AtTheStop | Arrives::InsideTheRefusalInstall => {
                    Err(io::Error::other("ahead of the rename"))
                }
                Arrives::OverLimitBehindAPlainFirstError => {
                    arrival(dir, &[bytes, TAIL].concat(), &planted)();
                    Err(io::Error::other("behind the rename"))
                }
                Arrives::SpareBytesAtTheStopBehindARefusedSpareLink => {
                    state::REFUSED.set(Some(libc::ENOSPC));
                    Err(io::Error::other("ahead of the rename"))
                }
            }
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let unrun = state::PLACING.take().is_some();
        let label = format!("{row:?}: {tenured:?}");
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "Exit::Fault"),
            "{label}"
        );
        assert!(!unrun, "{label}: the arrival runs inside an install");
        let spare =
            (spare.lock().unwrap().clone()).expect("the premise: the accepted line's publish");
        let path = setup.state.join("cell-open.1");
        let first = first.lock().unwrap().clone();
        let grown = [first.as_slice(), TAIL].concat();
        let expected = match row {
            Arrives::SpareBytesAtTheFirstPublish
            | Arrives::SpareBytesBehindAPlainFirstError
            | Arrives::SpareBytesReplaceTheSpareAtItsSync
            | Arrives::SpareBytesAtTheStopBehindARefusedSpareLink => spare.as_slice(),
            Arrives::AcceptedBytesAtTheFirstLinkBehindAFailedSync
            | Arrives::AcceptedBytesReplaceTheLinkAtAFailedSync
            | Arrives::AcceptedBytesInsideTheSpareInstall
            | Arrives::AcceptedBytesReplaceTheSpareAtItsSync => first.as_slice(),
            Arrives::OverLimitBehindAPlainFirstError => {
                assert_eq!(
                    first.len(),
                    state::TEXT_LIMIT + 1,
                    "{label}: the premise, an accepted line one byte past the read limit"
                );
                grown.as_slice()
            }
            _ => OTHER,
        };
        assert_eq!(std::fs::read(&path).unwrap(), expected, "{label}");
        let at_its_sync = match row {
            Arrives::AcceptedBytesReplaceTheLinkAtAFailedSync => Some(first.clone()),
            Arrives::AcceptedBytesReplaceTheSpareAtItsSync
            | Arrives::SpareBytesReplaceTheSpareAtItsSync => Some(spare.clone()),
            _ => None,
        };
        if let Some(own) = at_its_sync {
            assert_eq!(
                *outgoing.lock().unwrap(),
                Some(Some(own)),
                "{label}: the premise, this writer's file stands at the name at its sync"
            );
        }
        let planted = (planted.lock().unwrap()).expect("the premise: the file was planted");
        assert_eq!(
            identity(&path),
            planted,
            "{label}: the other entry by its inode"
        );
        if stopping {
            let stood = stood.lock().unwrap();
            assert_eq!(
                stood.as_deref(),
                Some(spare.as_slice()),
                "{label}: this writer's spare stands as the driver stops"
            );
        }
        if unlinked {
            assert_eq!(
                *stood.lock().unwrap(),
                None,
                "{label}: no entry stands as the driver stops, so this writer linked no spare"
            );
            let refused = "cell-open.1's cleanup: StorageFull";
            assert!(
                (tenured.reason.as_deref()).is_some_and(|why| why.contains(refused)),
                "{label}: the spare's link is refused"
            );
        }
        assert_eq!(
            opens.load(Ordering::Acquire),
            1,
            "{label}: one publisher call for the open record"
        );
        assert_eq!(tenured.record, Recorded::Unresolved, "{label}");
        let unconfirmed = "cell-open.1 holds an entry of no confirmed publication, which stays";
        let ended = tenured.ended.as_deref().unwrap_or_default();
        assert_eq!(ended, unconfirmed, "{label}");
    }
}

#[test]
fn a_spare_linked_behind_a_failed_directory_sync_stays_at_the_open_record_s_name_unresolved() {
    let setup = owner_setup();
    let path = setup.state.join("cell-open.1");
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let stood = Arc::new(std::sync::Mutex::new(None));
    let (seen, name) = (Arc::clone(&stood), path.clone());
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            *seen.lock().unwrap() = std::fs::read(&name).ok();
        }
    }));
    let opens = AtomicU32::new(0);
    let spare = std::sync::Mutex::new(None);
    let outgoing = Outgoing::default();
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if !name.starts_with("cell-open.") || opens.fetch_add(1, Ordering::AcqRel) > 0 {
            return put(dir, name, bytes, form);
        }
        *spare.lock().unwrap() = Some(spare_of(bytes));
        let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
        script(vec![sync], at_the_sync(dir, &outgoing, |_| {}));
        Err(io::Error::other("ahead of the rename"))
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Fault"),
        "{tenured:?}"
    );
    let kind = io::Error::from_raw_os_error(libc::EIO).kind();
    let unsynced = format!("cell-open.1's cleanup: {kind:?}");
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.contains(&unsynced)),
        "{tenured:?}: the premise, the sync behind the spare's link fails"
    );
    let spare = spare.lock().unwrap().clone();
    assert!(spare.is_some(), "the premise: the accepted line's publish");
    assert_eq!(
        *outgoing.lock().unwrap(),
        Some(spare.clone()),
        "{tenured:?}: the premise, the faulted sync runs with this writer's spare at the name"
    );
    assert_eq!(
        *stood.lock().unwrap(),
        spare,
        "{tenured:?}: this writer's spare stands as the driver stops"
    );
    let left = state::read(&setup.state, "cell-open.1").unwrap();
    assert_eq!(
        left.map(String::into_bytes),
        spare,
        "{tenured:?}: the spare stays at the name behind the refusal"
    );
    assert_eq!(opens.load(Ordering::Acquire), 1, "{tenured:?}");
    assert_eq!(tenured.record, Recorded::Unresolved, "{tenured:?}");
    let unconfirmed = "cell-open.1 holds an entry of no confirmed publication, which stays";
    assert_eq!(
        tenured.ended.as_deref(),
        Some(unconfirmed),
        "{tenured:?}: the refusal's note names no other writer for this writer's spare"
    );
}

fn listed(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).unwrap();
    let mut names: Vec<String> = (entries.map(|entry| entry.unwrap().file_name()))
        .map(|name| name.into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// `exchanged` rejects either path containing a NUL byte before calling `renameat2`. If the syscall fails,
/// `exchanged` reports the errno from the kernel or a seccomp filter.
fn exchanged(one: &std::path::Path, other: &std::path::Path) -> io::Result<()> {
    use crate::bind::Word;
    use std::os::unix::ffi::OsStrExt;
    let name = |path: &std::path::Path| std::ffi::CString::new(path.as_os_str().as_bytes());
    let (one, other) = (name(one)?, name(other)?);
    let cwd = Word::from(libc::AT_FDCWD);
    let (from, to) = (
        one.as_ptr().expose_provenance() as Word,
        other.as_ptr().expose_provenance() as Word,
    );
    let words = [cwd, from, cwd, to, Word::from(libc::RENAME_EXCHANGE), 0];
    // SAFETY: `renameat2` takes `AT_FDCWD` and the flags by value and reads the NUL-terminated string at each
    // address. `one` and `other` are `CString`s that this function owns and leaves unchanged until the call returns.
    match unsafe { crate::bind::raw(libc::SYS_renameat2, words) } {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

/// `renameat2` answers `EINVAL` on a filesystem that lacks `RENAME_EXCHANGE` and `ENOSYS` on a kernel that lacks
/// the call. `named` turns either into an `Unsupported` error whose text names that refusal and the path `state`.
/// `named` preserves all other errors.
fn named(error: io::Error, state: &Path) -> io::Error {
    let state = state.display();
    let what = match error.raw_os_error() {
        Some(libc::EINVAL) => {
            format!("the filesystem of {state} refuses renameat2(RENAME_EXCHANGE): {error}")
        }
        Some(libc::ENOSYS) => {
            format!("the kernel refuses renameat2(RENAME_EXCHANGE) for {state}: {error}")
        }
        _ => return error,
    };
    io::Error::new(io::ErrorKind::Unsupported, what)
}

/// After placement, `path` names the empty stand-in and `held` names the locked directory. The two change places
/// in one atomic step, so `path` holds an entry throughout the placement.
struct StandIn<'s> {
    path: &'s std::path::Path,
    held: std::path::PathBuf,
}

impl<'s> StandIn<'s> {
    fn new(state: &'s std::path::Path) -> Self {
        Self::by(state, None)
    }

    fn by(state: &'s std::path::Path, refusal: Option<i32>) -> Self {
        Self::placed(state, refusal).unwrap_or_else(|refused| panic!("{refused}"))
    }

    /// `Some(errno)` simulates an OS refusal and preserves `state`.
    fn placed(state: &'s std::path::Path, refusal: Option<i32>) -> io::Result<Self> {
        let held = crate::scratch::own_dir(state.parent().unwrap(), "held", 0o700);
        let exchange = match refusal {
            None => exchanged(state, &held),
            Some(errno) => Err(io::Error::from_raw_os_error(errno)),
        };
        match exchange {
            Ok(()) => Ok(Self { path: state, held }),
            Err(error) => {
                std::fs::remove_dir(&held)?;
                Err(named(error, state))
            }
        }
    }

    fn holds(&self, lock: &crate::bind::OwnerLock) -> bool {
        let held = std::fs::symlink_metadata(&self.held).unwrap();
        lock.directory().is(&held).unwrap()
    }

    fn stands(path: &Path, lock: &crate::bind::OwnerLock) -> io::Result<bool> {
        let other = std::fs::symlink_metadata(path)?;
        Ok(other.is_dir() && !lock.directory().is(&other)?)
    }

    fn names(&self) -> Vec<String> {
        listed(self.path)
    }
}

impl Drop for StandIn<'_> {
    /// `drop` puts the locked directory back at `path` and removes the stand-in at `held`. A vacant `path` takes
    /// the locked directory through `state::aside`. A failure panics only outside an unwind, so a failing test
    /// keeps its own panic.
    fn drop(&mut self) {
        let restored = match exchanged(&self.held, self.path) {
            Ok(()) => std::fs::remove_dir_all(&self.held),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                state::aside(&self.held, self.path)
            }
            Err(error) => Err(error),
        };
        if !std::thread::panicking() {
            restored.unwrap();
        }
    }
}

/// `WITNESSED` sets the minimum number of placements in which a whole watcher lookup falls between the two `reads`
/// snapshots.
const WITNESSED: u64 = 64;

const PLACED: u64 = 256;

fn watched(path: &Path, done: &AtomicBool, reads: &AtomicU64, until: Instant) -> io::Result<u64> {
    let mut vacant = 0_u64;
    while !done.load(Ordering::Acquire) && Instant::now() < until {
        match std::fs::symlink_metadata(path) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => vacant += 1,
            Err(error) => return Err(error),
        }
        reads.fetch_add(1, Ordering::AcqRel);
    }
    Ok(vacant)
}

#[test]
fn a_lookup_error_other_than_not_found_ends_the_watcher_with_that_error_and_counts_no_lookup() {
    let setup = owner_setup();
    let below = setup.state.join("mappings").join("below");
    let (done, reads) = (AtomicBool::new(false), AtomicU64::new(0));
    let regular = std::fs::symlink_metadata(setup.state.join("mappings")).unwrap();
    assert!(regular.is_file(), "premise: `mappings` is a regular file");
    let ended = watched(
        &below,
        &done,
        &reads,
        Instant::now() + Duration::from_secs(1),
    );
    assert_eq!(
        ended.map_err(|error| error.kind()),
        Err(io::ErrorKind::NotADirectory),
        "a lookup below the regular file `mappings`"
    );
    assert_eq!(reads.into_inner(), 0, "the lookups the watcher counted");
}

#[test]
fn a_lookup_that_finds_no_entry_counts_one_vacancy_for_each_counted_lookup() {
    let setup = owner_setup();
    let absent = setup.state.join("no-entry");
    let (done, reads) = (AtomicBool::new(false), AtomicU64::new(0));
    let until = Instant::now() + Duration::from_secs(10);
    let vacant = std::thread::scope(|threads| {
        let watcher = threads.spawn(|| watched(&absent, &done, &reads, until));
        while reads.load(Ordering::Acquire) == 0 && !watcher.is_finished() {
            std::thread::yield_now();
        }
        done.store(true, Ordering::Release);
        watcher.join().expect("the watcher")
    });
    let reads = reads.into_inner();
    assert!(reads > 0, "the watcher counted a lookup inside its 10 s");
    assert_eq!(vacant.map_err(|error| error.kind()), Ok(reads));
}

#[test]
fn a_stand_in_stands_at_a_directory_other_than_the_locked_one_and_at_no_other_entry() {
    let setup = owner_setup();
    let state = setup.state.as_path();
    let other = crate::scratch::own_dir(state, "other", 0o700);
    let link = state.join("link");
    std::os::unix::fs::symlink(&other, &link).unwrap();
    let resolved = std::fs::metadata(&link).unwrap();
    assert!(
        resolved.is_dir() && !setup.lock.directory().is(&resolved).unwrap(),
        "premise: `link` resolves to a directory other than the locked one"
    );
    let regular = std::fs::symlink_metadata(state.join("mappings")).unwrap();
    assert!(regular.is_file(), "premise: `mappings` is a regular file");
    let rows = [
        ("a directory other than the locked one", other, Ok(true)),
        ("the locked directory", state.to_owned(), Ok(false)),
        ("a regular file", state.join("mappings"), Ok(false)),
        ("a link to another directory", link, Ok(false)),
        (
            "no entry",
            state.join("no-entry"),
            Err(io::ErrorKind::NotFound),
        ),
    ];
    for (entry, path, stands) in rows {
        let found = StandIn::stands(&path, &setup.lock).map_err(|error| error.kind());
        assert_eq!(found, stands, "at the path: {entry}");
    }
}

#[test]
fn a_setup_s_teardown_removes_a_locked_directory_left_at_a_stand_in_s_reserved_name() {
    let setup = owner_setup();
    let stand_in = StandIn::new(&setup.state);
    let held = stand_in.held.clone();
    assert!(
        stand_in.holds(&setup.lock),
        "premise: the reserved name holds the locked directory"
    );
    std::mem::forget(stand_in);
    drop(setup);
    let left = std::fs::symlink_metadata(&held).map(drop);
    assert_eq!(
        left.map_err(|error| error.kind()),
        Err(io::ErrorKind::NotFound),
        "the reserved name {} behind the teardown",
        held.display()
    );
}

#[test]
fn each_sampled_lookup_during_repeated_placements_finds_an_entry_at_the_state_path() {
    let setup = owner_setup();
    let path = setup.state.as_path();
    let done = AtomicBool::new(false);
    let reads = AtomicU64::new(0);
    let started = Instant::now();
    let (mut held, mut stood) = (true, Ok(true));
    let (mut placed, mut witnessed) = (0_u64, 0_u64);
    let (expired, vacant) = std::thread::scope(|threads| {
        let watcher = threads.spawn(|| watched(path, &done, &reads, started + WATCHDOG));
        let expired = {
            let _done = Done(&done);
            // Two lookups that end inside one placement include one that also began inside it, since the watcher
            // runs one lookup at a time.
            while held
                && stood == Ok(true)
                && (placed < PLACED || witnessed < WITNESSED)
                && started.elapsed() < WATCHDOG
                && !watcher.is_finished()
            {
                // A snapshot is a read-modify-write of `reads`, so it takes one place in the order of the watcher's
                // increments: the increments it counts come before it and the rest after it.
                let before = reads.fetch_add(0, Ordering::AcqRel);
                let stand_in = StandIn::new(path);
                stood = StandIn::stands(path, &setup.lock).map_err(|error| error.kind());
                held = stand_in.holds(&setup.lock);
                drop(stand_in);
                placed += 1;
                let ended = reads.fetch_add(0, Ordering::AcqRel).saturating_sub(before);
                witnessed += u64::from(ended >= 2);
            }
            started.elapsed() >= WATCHDOG
        };
        (expired, watcher.join().expect("the watcher"))
    });
    assert!(
        held,
        "each stand-in's reserved name holds the locked directory"
    );
    assert_eq!(
        stood,
        Ok(true),
        "each stand-in is a directory at the state path, other than the locked one"
    );
    let reads = reads.into_inner();
    let vacant = vacant
        .unwrap_or_else(|error| panic!("the watcher's lookup of {}: {error}", path.display()));
    assert_eq!(
        vacant, 0,
        "of {reads} reads, those that found no entry at the state path"
    );
    assert!(
        !expired && placed >= PLACED && witnessed >= WITNESSED,
        "{placed} placements where the case requires at least {PLACED}; {witnessed} of them held a whole lookup \
         of the watcher where it requires at least {WITNESSED}; the clock read {WATCHDOG:?} or more behind the \
         last placement: {expired}"
    );
    let held = std::fs::symlink_metadata(path).unwrap();
    assert!(setup.lock.directory().is(&held).unwrap());
}

#[test]
fn a_placement_at_a_name_with_no_entry_is_refused_not_found_and_leaves_no_directory() {
    let setup = owner_setup();
    let path = setup.state.as_path();
    let before = listed(path);
    let missing = path.join("no-directory");
    let refused = StandIn::placed(&missing, None).err();
    assert_eq!(
        refused.as_ref().and_then(io::Error::raw_os_error),
        Some(libc::ENOENT),
        "a placement at {}: {refused:?}",
        missing.display()
    );
    assert_eq!(listed(path), before, "the entries beside the refused name");
}

#[test]
fn a_placement_the_filesystem_or_the_kernel_refuses_panics_with_the_refuser_s_name_and_leaves_the_state_directory_and_no_other()
 {
    let setup = owner_setup();
    let state = crate::scratch::own_dir(&setup.state, "state", 0o700);
    let file: &[u8] = b"the state's file";
    std::fs::write(state.join("kept"), file).unwrap();
    let lock = crate::bind::OwnerLock::acquire(&state).unwrap();
    let stood = || {
        let directory = std::fs::symlink_metadata(&state).map_err(|error| error.kind());
        let held = directory.map(|directory| lock.directory().is(&directory).unwrap());
        let kept = state::read_bounded(&state, "kept", file.len()).map_err(|error| error.kind());
        let relocked = crate::bind::OwnerLock::acquire(&state).map(drop);
        (held, kept, relocked.map_err(|error| error.kind()))
    };
    let whole = (
        Ok(true),
        Ok(Some(file.to_vec())),
        Err(io::ErrorKind::WouldBlock),
    );
    let beside = listed(&setup.state);
    assert_eq!(
        stood(),
        whole,
        "premise: the state path leads to the held directory, which keeps its file and its lock"
    );
    let locked = identity(&state.join("bind.lock"));
    let whole_behind = |attempt: &str| {
        assert_eq!(
            listed(&setup.state),
            beside,
            "{attempt}: the entries beside the state"
        );
        assert_eq!(
            listed(&state),
            ["bind.lock", "kept"],
            "{attempt}: the state's entries"
        );
        assert_eq!(
            identity(&state.join("bind.lock")),
            locked,
            "{attempt}: the lock entry's device and inode"
        );
        assert_eq!(
            stood(),
            whole,
            "{attempt}: the state path leads to the held directory, which keeps its file and its lock"
        );
    };
    let at = state.display();
    let rows = [
        (
            libc::EINVAL,
            format!("the filesystem of {at} refuses renameat2(RENAME_EXCHANGE): "),
        ),
        (
            libc::ENOSYS,
            format!("the kernel refuses renameat2(RENAME_EXCHANGE) for {at}: "),
        ),
    ];
    for (errno, named) in rows {
        let failed = std::panic::catch_unwind(|| drop(StandIn::by(&state, Some(errno))));
        let failed = failed.expect_err("a refused exchange panics");
        let said = failed.downcast_ref::<String>().expect("the panic's text");
        let os = io::Error::from_raw_os_error(errno).to_string();
        assert_eq!(said, &format!("{named}{os}"), "errno {errno}");
        whole_behind(&format!("errno {errno}, the panicking placement"));
        let refused = StandIn::placed(&state, Some(errno)).err();
        assert_eq!(
            refused.map(|refused| (refused.kind(), refused.to_string())),
            Some((io::ErrorKind::Unsupported, said.clone())),
            "errno {errno}: the refusal's kind and text"
        );
        whole_behind(&format!("errno {errno}, the returned refusal"));
    }
}

/// A dedicated child isolates filter installation from the test runner.
#[test]
fn a_placement_whose_system_call_answers_enosys_is_refused_by_the_kernel_s_name_and_leaves_the_state_directory()
 {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::owner_tests::a_placement_whose_system_call_answers_enosys_is_refused_by_the_kernel_s_name_and_leaves_the_state_directory",
        Duration::from_secs(60),
        || {
            let setup = owner_setup();
            let state = crate::scratch::own_dir(&setup.state, "state", 0o700);
            let lock = crate::bind::OwnerLock::acquire(&state).unwrap();
            let beside = listed(&setup.state);
            let unfiltered = StandIn::placed(&state, None).map(|stand_in| stand_in.holds(&lock));
            let filtered = std::thread::scope(|threads| {
                let filtered = threads.spawn(|| {
                    crate::bind::tool_tests::refuse(libc::SYS_renameat2, libc::ENOSYS);
                    let refused = StandIn::placed(&state, None).err();
                    refused.map(|refused| (refused.kind(), refused.to_string()))
                });
                filtered.join().unwrap()
            });
            assert_eq!(
                unfiltered.map_err(|refused| refused.to_string()),
                Ok(true),
                "premise: with no filter the exchange places a stand-in"
            );
            let os = io::Error::from_raw_os_error(libc::ENOSYS);
            let named = format!(
                "the kernel refuses renameat2(RENAME_EXCHANGE) for {}: {os}",
                state.display()
            );
            assert_eq!(filtered, Some((io::ErrorKind::Unsupported, named)));
            assert_eq!(listed(&state), ["bind.lock"], "the state's entries");
            let relocked = crate::bind::OwnerLock::acquire(&state).map(drop);
            assert_eq!(
                relocked.map_err(|error| error.kind()),
                Err(io::ErrorKind::WouldBlock),
                "a second acquisition of the state's lock"
            );
            assert_eq!(listed(&setup.state), beside, "the entries beside the state");
            let stands = std::fs::symlink_metadata(&state).unwrap();
            assert!(lock.directory().is(&stands).unwrap(), "the state directory");
        },
    );
}

fn kept(dir: &std::path::Path, name: &str, limit: usize) -> Option<Vec<u8>> {
    state::read_bounded(dir, name, limit).ok().flatten()
}

fn words(bytes: &[u8]) -> (String, String) {
    let line = serde_json::from_slice::<serde_json::Value>(bytes).unwrap_or_default();
    let word = |key: &str| line[key].as_str().unwrap_or_default().to_owned();
    (word("open"), word("reason_code"))
}

fn refusal_rows(vacant: bool) {
    let arena = shape().arena(TestPlatform::heap(4096));
    let placed = |state| {
        let stand_in = StandIn::new(state);
        if vacant {
            std::fs::remove_dir(state).unwrap();
        }
        stand_in
    };
    let stands = |stand_in: &StandIn<'_>, names: &[&str]| match vacant {
        true => assert!(absent(stand_in.path), "the state path"),
        false => assert_eq!(stand_in.names(), names, "the state path's directory"),
    };

    let setup = owner_setup();
    let stand_in = placed(&setup.state);
    let (mut sim, drivers) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "local", Recorded::Written),
        "{tenured:?}"
    );
    assert_eq!((drivers.get(), sim.stops), (0, 0));
    assert!(stand_in.holds(&setup.lock));
    let landed = record_in(&stand_in.held, "cell-open.1");
    let (run, cycle) = sim.scope();
    assert_eq!(
        (&landed["open"], &landed["reason_code"], &landed["run"]),
        (&"refused".into(), &"local".into(), &run.into()),
        "{landed}"
    );
    assert_eq!(
        (&landed["cycle"], &landed["ordinal"]),
        (&cycle.into(), &1.into())
    );
    stands(&stand_in, &[]);
    drop(stand_in);

    let setup = owner_setup();
    let stand_in = placed(&setup.state);
    let seeded: &[(&str, &[u8])] = match vacant {
        true => &[],
        false => &[
            ("cell-open.1", b"the row's own entry\n"),
            ("cell-open.1.tmp", b"the row's own staging entry\n"),
        ],
    };
    let mut planted = Vec::new();
    for (name, bytes) in seeded {
        let mut own = std::fs::File::create_new(setup.state.join(name)).unwrap();
        io::Write::write_all(&mut own, bytes).unwrap();
        planted.push(identity(&setup.state.join(name)));
    }
    let calls = AtomicU32::new(0);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if name.starts_with("cell-open.") {
            calls.fetch_add(1, Ordering::AcqRel);
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let (mut sim, drivers) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "local", Recorded::Written),
        "{tenured:?}"
    );
    assert_eq!((drivers.get(), sim.stops), (0, 0));
    assert_eq!(calls.load(Ordering::Acquire), 0, "{tenured:?}");
    assert_eq!(tenured.ended, None, "{tenured:?}");
    assert!(stand_in.holds(&setup.lock));
    let landed = record_in(&stand_in.held, "cell-open.1");
    assert_eq!(
        (&landed["open"], &landed["reason_code"]),
        (&"refused".into(), &"local".into()),
        "{landed}"
    );
    assert!(
        absent(&stand_in.held.join("cell-open.1.tmp")),
        "{tenured:?}"
    );
    for ((name, bytes), planted) in seeded.iter().zip(&planted) {
        let kept = state::read_bounded(&setup.state, name, bytes.len()).unwrap();
        assert_eq!(kept.as_deref(), Some(*bytes), "{name} at the state path");
        let inode = identity(&setup.state.join(name));
        assert_eq!(inode, *planted, "{name} at the state path, by its inode");
    }
    let names: Vec<&str> = seeded.iter().map(|(name, _)| *name).collect();
    stands(&stand_in, &names);
}

#[test]
fn a_directory_put_at_the_state_path_receives_no_refusal_record_and_loses_no_entry() {
    refusal_rows(false);
}

#[test]
fn a_state_path_with_no_entry_leaves_the_refusal_record_in_the_locked_directory() {
    refusal_rows(true);
}

/// On success, `bound_at` leaves `owner.sock` in `dir` after dropping the listener. The bind address runs through
/// a descriptor of `dir`, so it fits a socket address at any length of `dir`.
fn bound_at(dir: &std::path::Path) -> io::Result<()> {
    let held = crate::bind::HeldDirectory::open(dir)?;
    let socket = held.anchored().join(super::super::cell::channel::SOCKET);
    std::os::unix::net::UnixListener::bind(socket).map(drop)
}

#[test]
fn a_directory_put_at_the_state_path_behind_the_local_checks_receives_no_record_or_socket_and_loses_no_entry()
 {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let arena = shape().arena(TestPlatform::heap(4096));
    let socket = super::super::cell::channel::SOCKET;
    let socket_in = |dir: &std::path::Path| {
        let entry = std::fs::symlink_metadata(dir.join(socket)).ok()?;
        (entry.file_type().is_socket()).then(|| (entry.dev(), entry.ino()))
    };

    let setup = owner_setup();
    let path = setup.state.as_path();
    let (stand_in, own) = (std::sync::OnceLock::new(), std::sync::OnceLock::new());
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) {
            stand_in.get_or_init(|| {
                let stand_in = StandIn::new(path);
                own.get_or_init(|| bound_at(path).map(|()| socket_in(path)));
                stand_in
            });
        }
        put(dir, name, bytes, form)
    };
    let bound = Cell::new(None);
    let opened = |_: &Setup| {
        let held = &stand_in.get().expect("the stand-in ahead of the open").held;
        bound.set(Some((socket_in(held).is_some(), socket_in(path))));
    };
    let run = Run {
        publish: &publish,
        opened: &opened,
        ..Run::of(1)
    };
    let (mut sim, _) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (
            tenured.open,
            tenured.record,
            &tenured.ended,
            &tenured.stopped
        ),
        (Opened::Cold, Recorded::Written, &None, &Stopped::Clean),
        "{tenured:?}"
    );
    let own = own.get().expect("the row's own bind");
    let own = *own.as_ref().expect("the row's own bind at the state path");
    assert!(own.is_some(), "the row's own socket at the state path");
    assert_eq!(bound.get(), Some((true, own)), "{tenured:?}");
    let stand_in = stand_in.get().unwrap();
    assert!(stand_in.holds(&setup.lock));
    let start = record_in(&stand_in.held, "cell-gated.1");
    assert!(start["first_publish"]["turn_us"].is_u64(), "{start}");
    let open = record_in(&stand_in.held, "cell-open.1");
    assert_eq!(open["open"], "cold", "{open}");
    assert!(absent(&stand_in.held.join(socket)), "the server's drop");
    assert_eq!(socket_in(path), own, "the row's own socket");
    assert_eq!(stand_in.names(), [socket], "the state path's directory");

    let setup = owner_setup();
    let path = setup.state.as_path();
    let (stand_in, own) = (std::sync::OnceLock::new(), std::sync::OnceLock::new());
    let bound = Cell::new(None);
    let opened = |_: &Setup| {
        bound.set(Some(socket_in(path).is_some()));
        stand_in.get_or_init(|| {
            let stand_in = StandIn::new(path);
            own.get_or_init(|| bound_at(path).map(|()| socket_in(path)));
            stand_in
        });
    };
    let run = Run {
        opened: &opened,
        ..Run::of(1)
    };
    let (mut sim, _) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (
            tenured.open,
            tenured.record,
            &tenured.ended,
            &tenured.stopped
        ),
        (Opened::Cold, Recorded::Written, &None, &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(bound.get(), Some(true), "the socket at the open");
    let stand_in = stand_in.get().expect("the stand-in behind the bind");
    assert!(stand_in.holds(&setup.lock));
    let own = own.get().expect("the row's own bind");
    let own = *own.as_ref().expect("the row's own bind at the state path");
    assert!(own.is_some(), "the row's own socket at the state path");
    assert!(absent(&stand_in.held.join(socket)), "the server's drop");
    assert_eq!(socket_in(path), own, "the row's own socket");
    assert_eq!(stand_in.names(), [socket], "the state path's directory");

    let setup = owner_setup();
    let path = setup.state.as_path();
    let stand_in = std::sync::OnceLock::new();
    let (landed, seeded) = (
        std::sync::Mutex::new(Vec::new()),
        std::sync::OnceLock::new(),
    );
    let held = Arc::new(std::sync::OnceLock::new());
    let stood = Arc::new(std::sync::Mutex::new(None));
    let (at, seen) = (Arc::clone(&held), Arc::clone(&stood));
    let mut sim = Sim::new(&arena, shape().bytes);
    sim.watch = Some(Box::new(move |control| {
        if control.is_none() {
            let name: Option<&std::path::PathBuf> = at.get();
            *seen.lock().unwrap() = name.and_then(|name| std::fs::read(name).ok());
        }
    }));
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) {
            stand_in.get_or_init(|| StandIn::new(path));
        }
        if !name.starts_with("cell-open.") {
            return put(dir, name, bytes, form);
        }
        let (open, code) = words(bytes);
        let in_held = stand_in.get().map(|stand_in| stand_in.held.as_path());
        if let Some(in_held) = in_held {
            held.get_or_init(|| in_held.join(name));
            seeded.get_or_init(|| {
                let at_path = path.join(name);
                let mut own = std::fs::File::create_new(&at_path).unwrap();
                io::Write::write_all(&mut own, bytes).unwrap();
                (bytes.to_vec(), identity(&at_path))
            });
        }
        let published = put(dir, name, bytes, form);
        let own = published.is_ok()
            && in_held
                .and_then(|in_held| kept(in_held, name, bytes.len()))
                .as_deref()
                == Some(bytes);
        if let Ok(mut landed) = landed.lock() {
            landed.push((name.to_owned(), open, code, form, own));
        }
        published.and(Err(io::Error::other("behind the link")))
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "Exit::Fault", Recorded::Written),
        "{tenured:?}"
    );
    let stand_in = stand_in
        .get()
        .expect("the stand-in behind the local checks");
    let landed = landed.into_inner().unwrap();
    let landed: Vec<_> = (landed.iter())
        .map(|(name, open, code, form, own)| {
            (name.as_str(), open.as_str(), code.as_str(), *form, *own)
        })
        .collect();
    let flow = [("cell-open.1", "cold", "opened fresh", Put::First, true)];
    assert_eq!(
        landed, flow,
        "the accepted line's one publisher call: {tenured:?}"
    );
    let (line, planted) = seeded.get().expect("the seeded entry at the state path");
    let stood = stood.lock().unwrap();
    assert_eq!(
        stood.as_deref(),
        Some(spare_of(line).as_slice()),
        "the held name as the driver stops, behind the writer's cleanup: {tenured:?}"
    );
    let refused = record_in(&stand_in.held, "cell-open.1");
    assert_eq!(
        (&refused["open"], &refused["reason_code"]),
        (&"refused".into(), &"Exit::Fault".into()),
        "{refused}"
    );
    let at_path = path.join("cell-open.1");
    assert_eq!(
        std::fs::read(&at_path).unwrap(),
        *line,
        "the seeded entry, which holds the accepted line's bytes"
    );
    assert_eq!(
        identity(&at_path),
        *planted,
        "the seeded entry by its inode"
    );
    assert_eq!(stand_in.names(), ["cell-open.1"]);
}

#[test]
fn a_directory_put_at_the_state_path_behind_the_host_local_read_hides_no_retirement_marker_from_the_draw()
 {
    use std::os::unix::fs::MetadataExt;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut sim, _) = rig(&arena);
    let first = tenure_of(&mut sim, &mut Doubled::new(), &setup, 1);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    let store = std::fs::metadata(setup.state.join(crate::soak::STORE_DIR)).unwrap();
    let born = store
        .created()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH);
    let marker = format!("{} {}\n", store.ino(), born.unwrap().as_nanos());
    let path = setup.state.as_path();
    let stand_in = std::sync::OnceLock::new();
    let ticks_ns = || {
        stand_in.get_or_init(|| {
            let stand_in = StandIn::new(path);
            let marked = state::publish(&stand_in.held, "soak-store.retiring", marker.as_bytes());
            (stand_in, marked.is_ok())
        });
        boot_ticks()
    };
    let run = Run {
        ticks_ns: &ticks_ns,
        ..Run::of(2)
    };
    let (mut sim, drivers) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "store", Recorded::Written),
        "{tenured:?}"
    );
    assert_eq!(tenured.reason.as_deref(), Some(MARKED), "{tenured:?}");
    assert_eq!((drivers.get(), sim.stops), (0, 0));
    let (stand_in, marked) = stand_in
        .get()
        .expect("the stand-in behind the host-local read");
    assert!(marked, "the marker's publish in the held directory");
    assert!(stand_in.holds(&setup.lock));
    let refused = record_in(&stand_in.held, "cell-open.2");
    assert_eq!(refused["reason_code"], "store", "{refused}");
    let kept = state::read_bounded(&stand_in.held, "soak-store.retiring", marker.len()).unwrap();
    assert_eq!(kept.as_deref(), Some(marker.as_bytes()), "the marker");
    assert_eq!(
        stand_in.names(),
        Vec::<String>::new(),
        "the state path's directory"
    );

    let setup = owner_setup();
    let path = setup.state.as_path();
    let marker = b"no identity line\n";
    let stand_in = std::sync::OnceLock::new();
    let ticks_ns = || {
        stand_in.get_or_init(|| {
            let stand_in = StandIn::new(path);
            let marked = state::publish(&stand_in.held, "soak-store.retiring", marker);
            (stand_in, marked.is_ok())
        });
        boot_ticks()
    };
    let run = Run {
        ticks_ns: &ticks_ns,
        ..Run::of(1)
    };
    let (mut sim, drivers) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "store", Recorded::Written),
        "{tenured:?}"
    );
    let malformed = "the retirement marker is not one identity line";
    assert_eq!(tenured.reason.as_deref(), Some(malformed), "{tenured:?}");
    assert_eq!((drivers.get(), sim.stops), (0, 0));
    let (stand_in, marked) = stand_in
        .get()
        .expect("the stand-in behind the host-local read");
    assert!(marked, "the marker's publish in the held directory");
    assert!(stand_in.holds(&setup.lock));
    let refused = record_in(&stand_in.held, "cell-open.1");
    assert_eq!(refused["reason_code"], "store", "{refused}");
    let kept = state::read_bounded(&stand_in.held, "soak-store.retiring", marker.len()).unwrap();
    assert_eq!(kept.as_deref(), Some(&marker[..]), "the marker");
    assert!(absent(&stand_in.held.join(crate::soak::STORE_DIR)));
    assert_eq!(
        stand_in.names(),
        Vec::<String>::new(),
        "the state path's directory"
    );

    let setup = owner_setup();
    let (mut sim, _) = rig(&arena);
    let first = tenure_of(&mut sim, &mut Doubled::new(), &setup, 1);
    assert_eq!(first.open, Opened::Cold, "{first:?}");
    let store = std::fs::metadata(setup.state.join(crate::soak::STORE_DIR)).unwrap();
    let born = store
        .created()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH);
    let marker = format!("{} {}\n", store.ino(), born.unwrap().as_nanos());
    let path = setup.state.as_path();
    let stand_in = std::sync::OnceLock::new();
    let ticks_ns = || {
        stand_in.get_or_init(|| {
            let stand_in = StandIn::new(path);
            let marked = state::publish(path, "soak-store.retiring", marker.as_bytes());
            (stand_in, marked.is_ok())
        });
        boot_ticks()
    };
    let run = Run {
        ticks_ns: &ticks_ns,
        ..Run::of(2)
    };
    let (mut sim, drivers) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "store", Recorded::Written),
        "{tenured:?}"
    );
    let replaced = (tenured.reason.as_deref()).is_some_and(|why| why.ends_with(": StateDirectory"));
    assert!(
        replaced,
        "the store's refusal of the state path: {tenured:?}"
    );
    assert_eq!((drivers.get(), sim.stops), (0, 0));
    let (stand_in, marked) = stand_in
        .get()
        .expect("the stand-in behind the host-local read");
    assert!(marked, "the marker's publish at the state path");
    assert!(stand_in.holds(&setup.lock));
    let refused = record_in(&stand_in.held, "cell-open.2");
    assert_eq!(refused["reason_code"], "store", "{refused}");
    let held = stand_in.held.join("soak-store.retiring");
    assert!(absent(&held), "a marker in the held directory");
    let kept = state::read_bounded(path, "soak-store.retiring", marker.len()).unwrap();
    assert_eq!(kept.as_deref(), Some(marker.as_bytes()), "the row's marker");
    assert_eq!(stand_in.names(), ["soak-store.retiring"]);
}

#[test]
fn a_directory_put_at_the_state_path_inside_the_first_start_publish_receives_no_start_record_or_store()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let path = setup.state.as_path();
    let (stand_in, placed_by) = (std::sync::OnceLock::new(), std::sync::OnceLock::new());
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if name.starts_with("cell-gated.") {
            stand_in.get_or_init(|| {
                placed_by.get_or_init(|| (std::thread::current().id(), bytes.to_vec()));
                StandIn::new(path)
            });
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let (mut sim, drivers) = rig(&arena);
    let tenured = tenured_by(&mut sim, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), tenured.record),
        (Opened::Refused, "store", Recorded::Written),
        "{tenured:?}"
    );
    let replaced = (tenured.reason.as_deref()).is_some_and(|why| why.ends_with(": StateDirectory"));
    assert!(replaced, "the reopen behind the seed: {tenured:?}");
    assert!(!tenured.start_unsettled, "{tenured:?}");
    assert_eq!((drivers.get(), sim.stops), (0, 0));
    let stand_in = stand_in.get().expect("the stand-in at the start record");
    let (placed_by, placing) = placed_by.get().expect("the placing publish");
    let tenure_s = std::thread::current().id();
    assert_eq!(*placed_by, tenure_s, "the placement's thread");
    let placing: serde_json::Value = serde_json::from_slice(placing).expect("the placing line");
    let unseeded = serde_json::json!([]);
    assert_eq!(placing.get("seeded"), Some(&unseeded), "{placing}");
    assert!(stand_in.holds(&setup.lock));
    let start = record_in(&stand_in.held, "cell-gated.1");
    let first = start.get("first_publish");
    assert_eq!(first, Some(&serde_json::Value::Null), "{start}");
    let reference = owner_setup();
    seeded_with(&reference, |_, _| {}, (true, true));
    let reference = store_records(&reference);
    let mut seeded: Vec<String> =
        serde_json::from_value(start["seeded"].clone()).expect("the seeded names");
    seeded.sort();
    let names: Vec<String> = reference.keys().cloned().collect();
    assert_eq!(seeded, names, "{start}");
    let refused = record_in(&stand_in.held, "cell-open.1");
    assert_eq!(refused["reason_code"], "store", "{refused}");
    assert_eq!(store_in(&stand_in.held), reference, "the store's entries");
    assert_eq!(
        stand_in.names(),
        Vec::<String>::new(),
        "the state path's directory"
    );
}

#[test]
fn a_publish_the_store_names_at_the_end_of_a_refused_open_is_recorded_in_the_start_record() {
    let setup = owner_setup();
    let refused = AtomicU32::new(0);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) && refused.fetch_add(1, Ordering::AcqRel) == 0 {
            return Err(io::Error::other("ahead of the rename"));
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let mut doubled = Doubled::new();
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Fault")
    );
    let named = shard_record(&setup).checkpoint.expect("a named checkpoint");
    let start = record(&setup, "cell-gated.1");
    let first = &start["first_publish"];
    assert_eq!(first["cause"], "cold-open", "{start}");
    assert!(
        first["turn_us"].as_u64().is_some_and(|turn| turn > 0),
        "{start}"
    );
    assert_eq!(record(&setup, "cell-open.1")["open"], "refused");
    assert!(named.session > 0);

    assert_eq!(
        (tenured.record, tenured.start_unsettled),
        (Recorded::Written, false),
        "{tenured:?}"
    );
    let next = tenure_of(&mut rig, &mut doubled, &setup, 2);
    assert_ne!(next.open, Opened::Refused, "{next:?}");
    assert_eq!(record(&setup, "cell-gated.2")["checkpoint_named"], true);
    assert_eq!(rig.stops, 2);
}

#[test]
fn a_held_record_writer_leaves_the_owner_turning_so_a_stop_ends_serving() {
    let setup = owner_setup();
    let released = Arc::new(AtomicBool::new(false));
    let (entered, stop, held_out) = (
        AtomicBool::new(false),
        AtomicBool::new(false),
        AtomicBool::new(false),
    );
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let watched = Arc::clone(&released);
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            watched.store(true, Ordering::Release);
        }
    }));
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) {
            entered.store(true, Ordering::Release);
            let started = Instant::now();
            while !released.load(Ordering::Acquire) {
                if started.elapsed() > Duration::from_secs(10) {
                    held_out.store(true, Ordering::Release);
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        put(dir, name, bytes, form)
    };
    let tenured = std::thread::scope(|threads| {
        threads.spawn(|| {
            let started = Instant::now();
            while !entered.load(Ordering::Acquire) && started.elapsed() < WATCHDOG {
                std::thread::sleep(Duration::from_millis(1));
            }
            stop.store(true, Ordering::Release);
        });
        let run = Run {
            publish: &publish,
            stop: Some(&stop),
            ..Run::of(1)
        };
        tenured_by(&mut rig, &mut Doubled::new(), &setup, run)
    });
    assert!(!held_out.load(Ordering::Acquire), "{tenured:?}");
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.ended),
        (Opened::Cold, "opened fresh", &None)
    );
    assert_eq!(rig.stops, 1);
    assert_eq!(record(&setup, "cell-open.1")["open"], "cold");
}

#[test]
fn the_start_and_open_records_stand_in_the_owner_lock_s_directory_and_in_no_other() {
    let (setup, other) = (owner_setup(), owner_setup());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let run = Run {
        local: Some(owner_records(&other)),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    for name in ["cell-gated.1", "cell-open.1"] {
        assert!(other.lock.state_dir().join(name).is_file(), "{name}");
        assert!(absent(&setup.state.join(name)), "{name}");
    }
}

#[test]
fn the_start_record_names_the_first_publish_ahead_of_the_one_accepted_open_record() {
    let setup = owner_setup();
    let order = std::sync::Mutex::new(Vec::new());
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let stood = AtomicBool::new(false);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        let named = names_a_publish(name, bytes);
        order.lock().unwrap().push((name.to_owned(), named));
        if name == "cell-open.1" {
            let start = state::read(dir, "cell-gated.1").unwrap().unwrap();
            stood.store(
                names_a_publish("cell-gated.1", start.as_bytes()),
                Ordering::Release,
            );
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(tenured.open, Opened::Cold);
    assert!(
        stood.load(Ordering::Acquire),
        "the stored start record names the Publish as the open record's write begins"
    );
    let order = order.into_inner().unwrap();
    let at = |wanted: &str, named: bool| {
        (order.iter()).position(|(name, publish)| name == wanted && *publish == named)
    };
    let (first, open) = (at("cell-gated.1", true), at("cell-open.1", false));
    assert!(first.is_some() && first < open, "{order:?}");
    let loaded = at("cell-loaded.1", false);
    assert!(first < loaded && loaded < open, "{order:?}");
    let opens = order
        .iter()
        .filter(|(name, _)| name == "cell-open.1")
        .count();
    assert_eq!(opens, 1, "{order:?}");
}

/// A shape record of one read operation opens fresh: the endpoint's table holds the two PUTs of its cap beside the one slot a read backs, with both GET reserves at that slot.
#[test]
fn a_shape_of_one_read_operation_opens_fresh_with_two_puts_beside_one_read_backed_slot() {
    let members = serde_json::json!({
        "read_ops": 1,
        "read_commands": 4,
        "read_ahead": 0,
        "buffer_bytes": 16_384,
        "table_depth": 8,
        "metadata_commands": 1,
    });
    let record = super::super::cell::shape::Record::parse(members.to_string().as_bytes());
    let single = Shape {
        concurrency: 1,
        record: Some(record.unwrap()),
        ..shape()
    };
    let arena = single.arena(TestPlatform::heap(4096));
    let config = endpoint(&widened(&single), &arena);
    assert_eq!(
        (config.put.puts, config.get_reserve, config.request_slots),
        (2, 1, 3)
    );
    let setup = owner_setup();
    let (mut rig, _) = rig(&arena);
    let run = Run {
        shape: single,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.ended),
        (Opened::Cold, "opened fresh", &None),
        "{tenured:?}"
    );
}

/// Requires `left <= right` with the two sides reading `stated`, so each check names both of its sides.
fn within(what: &str, (left, right): (u64, u64), stated: (u64, u64)) {
    assert_eq!((left, right), stated, "{what}");
    assert!(left <= right, "{what}: {left} <= {right}");
}

/// The shape of the workload that the `ebs` kind's first seal fixes, which the cases state themselves since no workload file of the tree reads it: a concurrency of 32 under the product's attach shape, over four times the fixture's bytes.
fn wide() -> Shape {
    let ebs = crate::storage::AttachShape::EBS;
    let members = serde_json::json!({
        "read_ops": ebs.read_ops,
        "read_commands": ebs.read_commands,
        "read_ahead": ebs.read_ahead,
        "buffer_bytes": ebs.buffer_bytes,
        "table_depth": ebs.table_depth,
        "metadata_commands": ebs.metadata_commands,
    });
    let record = super::super::cell::shape::Record::parse(members.to_string().as_bytes());
    Shape {
        bytes: 4 * shape().bytes,
        concurrency: 32,
        record: Some(record.unwrap()),
        ..shape()
    }
}

/// The endpoint at the width of the workload that the `ebs` kind's first seal fixes: a concurrency of 32 under the product's attach shape, over an arena of 16 response buffers and 33 receive-write buffers. Each start check of the owner holds on the endpoint's values, the storage the sizing builds and the receive pool, with both sides stated. Under the cell's own pools for that shape the read-backed count is 6 and the receive-write buffers stand below the fill records and one, the bound the tenure's `bounds` refusal reads. The two cases below run a tenure over each arena.
#[test]
fn the_endpoint_at_a_concurrency_of_thirty_two_under_the_product_s_shape_holds_each_start_check() {
    let ebs = crate::storage::AttachShape::EBS;
    let wide = wide();
    let bytes = ebs.buffer_bytes;
    let arena = arena_of((16, bytes), (33, bytes), 1);
    let config = endpoint(&widened(&wide), &arena);
    assert_eq!(
        config,
        crate::net::owner_tests::WIDE_OWNER,
        "the configuration the serving gate's start case starts over the shape's read operations"
    );
    let (slots, share, put) = (config.request_slots, config.peer_requests, config.put);
    let (reserve, peer_reserve) = (config.get_reserve, config.peer_get_reserve);
    let wider = |value: u32| u64::from(value);
    within(
        "one peer's share within the table",
        (wider(share), wider(slots)),
        (40, 40),
    );
    within(
        "one peer's PUT share within the PUT cap",
        (wider(put.peer_puts), wider(put.puts)),
        (32, 32),
    );
    within(
        "the PUT cap within the table",
        (wider(put.puts), wider(slots)),
        (32, 40),
    );
    within(
        "the PUT cap within the table less its GET reserve",
        (wider(put.puts), wider(slots - reserve)),
        (32, 32),
    );
    within(
        "the peer's PUT share within its share less its GET reserve",
        (wider(put.peer_puts), wider(share - peer_reserve)),
        (32, 32),
    );
    within(
        "one run waiter at the least",
        (1, wider(put.run_waiters)),
        (1, 32),
    );
    within(
        "the run waiters within the PUT cap",
        (wider(put.run_waiters), wider(put.puts)),
        (32, 32),
    );
    within(
        "the session slots within the serve slots",
        (wider(config.caps.slots), wider(config.serve.slots)),
        (40, 40),
    );
    within(
        "a reply for each of the peer's 32 PUTs, a PARKED answer for 2 parked GETs and 2 answers for 6 reading GETs within the reply ring",
        (32 + 2 + 2, wider(config.serve.replies)),
        (36, 40),
    );
    let response = arena.config().pool(PoolKind::ReadResponse).count;
    within(
        "the slots past the PUT cap within the read operations",
        (wider(slots - put.puts), wider(ebs.read_ops)),
        (8, 8),
    );
    within(
        "two response buffers for each slot past the PUT cap",
        (wider(2 * (slots - put.puts)), wider(response)),
        (16, 16),
    );

    let packets = crate::net::owner_tests::packet_arena(receive_buffers(&config), 16_384);
    let receive = crate::net::PacketPool::new(&packets, PoolKind::PacketReceive, 8).unwrap();
    within(
        "each PUT's window within the receive pool's data capacity",
        (wider(put.puts * put.window), wider(receive.data_cap())),
        (128, 128),
    );
    let sized = sizing::sized(&widened(&wide), PATTERN, &BOUNDS).unwrap();
    let storage = sizing::storage(&widened(&wide), PATTERN, &sized.layout).unwrap();
    within(
        "the PUT cap within the fill capacity",
        (wider(put.puts), storage.fill_capacity() as u64),
        (32, 32),
    );
    let terms = storage.floor_terms().expect("a live storage");
    let marks = terms.marks.expect("a watermarked volume");
    let floor = terms.floor(put.puts).expect("a floor within the ceiling");
    let stated = terms.reserve_units + 32 * terms.record_units + marks.retired_units;
    within(
        "the floor of 32 promises within the low mark",
        (floor, marks.low_units),
        (stated, stated),
    );
    let held = arena.config().pool(PoolKind::ReceiveWrite).count;
    // The tenure's pool check and the attach count the fill records themselves, where the fill capacity is also held to half the lease limit.
    let needed = storage.fill_records as u64 + 1;
    within(
        "the fill records and one within the receive-write buffers",
        (needed, wider(held)),
        (33, 33),
    );

    let cell = wide.arena(TestPlatform::heap(4096));
    let pools = cell.config();
    let narrow = endpoint(&widened(&wide), &cell);
    assert_eq!(
        (
            pools.pool(PoolKind::ReadResponse).count,
            narrow.get_reserve,
            narrow.request_slots
        ),
        (12, 6, 38),
        "the cell's 12 response buffers back 6 slots"
    );
    assert!(
        pools.pool(PoolKind::ReceiveWrite).count == 24 && 24 < needed,
        "the cell's 24 receive-write buffers stand below the 33 the fills need"
    );
}

/// A tenure at a concurrency of 32 under the product's attach shape opens fresh over the arena the case of the inequalities sizes, 16 response buffers and 33 receive-write buffers: the gated endpoint's table of 40 slots with a PUT cap of 32 starts over the storage the gated sizing builds and the receive pool the tenure builds for it.
#[test]
fn a_tenure_at_a_concurrency_of_thirty_two_opens_fresh_over_sixteen_response_and_thirty_three_receive_write_buffers()
 {
    let wide = wide();
    let bytes = wide.values().buffer_bytes;
    let arena = arena_of((16, bytes), (33, bytes), 1);
    let config = endpoint(&widened(&wide), &arena);
    assert_eq!(
        (config.put.puts, config.request_slots),
        (32, 40),
        "the endpoint the tenure starts"
    );
    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &wide);
    let run = Run {
        shape: wide,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.ended),
        (Opened::Cold, "opened fresh", &None),
        "{tenured:?}"
    );
}

/// Over the cell's own pools for that shape a tenure is refused `bounds` with both figures: the 24 receive-write buffers the cell's pools hold for 8 read operations, and the 33 that 32 fill records and one need.
#[test]
fn a_tenure_at_a_concurrency_of_thirty_two_over_the_cell_s_own_pools_is_refused_bounds_with_both_figures()
 {
    let wide = wide();
    let arena = wide.arena(TestPlatform::heap(4096));
    let held = arena.config().pool(PoolKind::ReceiveWrite).count;
    assert_eq!(
        (held, wide.concurrency + 1),
        (24, 33),
        "the cell's receive-write buffers, and a fill record for each of 32 PUTs and one"
    );
    let setup = owner_setup();
    let mut rig = Sim::shaped(&arena, &wide);
    let run = Run {
        shape: wide,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (
            tenured.open,
            tenured.code.as_str(),
            tenured.reason.as_deref()
        ),
        (
            Opened::Refused,
            "bounds",
            Some("the arena's 24 receive-write buffers fall below the 33 the storage's fills need")
        ),
        "{tenured:?}"
    );
}

#[test]
fn a_shape_past_the_rig_s_cap_or_over_a_saturated_page_is_refused_ahead_of_the_driver() {
    let setup = owner_setup();
    let wide = Shape {
        bytes: shape().bytes * 2,
        ..shape()
    };
    let run = Run {
        shape: wide,
        ..Run::of(1)
    };
    refused_with_no_driver(&setup, run, "sizing-pattern");

    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    assert_eq!(
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 2).open,
        Opened::Cold
    );
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let key = Key::Page(shard, 0);
    let read = client
        .read::<crate::failover::records::CoveragePage>(key)
        .unwrap();
    let saturated = crate::failover::records::CoveragePage {
        saturated: true,
        ..read.value().clone()
    };
    client.replace(&read, saturated).unwrap();
    drop(client);
    refused_with_no_driver(&setup, Run::of(3), "sizing-pages");
}

#[test]
fn a_shape_of_two_operations_in_flight_opens_fresh() {
    let setup = owner_setup();
    let double = Shape {
        concurrency: 2,
        ..shape()
    };
    let arena = double.arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let run = Run {
        shape: double,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.ended),
        (Opened::Cold, "opened fresh", &None)
    );
}

#[test]
fn a_refused_start_s_stop_text_stays_when_the_rig_records_its_stop_unproven() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    rig.driver_refused = Some(Refused {
        stop: Some("halt".to_owned()),
        ..Refused::new("driver-start")
    });
    let mut doubled = Doubled {
        unstopped: Unstopped::AtConnect,
        ..Doubled::new()
    };
    let tenured = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(tenured.stopped, Stopped::Unproven("halt".to_owned()));
}

#[test]
fn a_writer_that_panics_ends_the_tenure_refused_with_its_record_refused() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        let refused = String::from_utf8_lossy(bytes).contains("\"refused\"");
        if name.starts_with("cell-open.") && !refused {
            panic!("the publisher fails");
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Fault"),
        "{tenured:?}"
    );
    assert_eq!(record(&setup, "cell-open.1")["open"], "refused");
    assert_eq!(rig.stops, 1);
}

#[test]
fn a_failed_accepted_open_keeps_the_start_record_s_first_observed_turn() {
    let setup = owner_setup();
    let firsts = std::sync::Mutex::new(Vec::new());
    let opens = AtomicU32::new(0);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) {
            let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let turn = value["first_publish"]["turn_us"].clone();
            firsts.lock().unwrap().push(turn);
        }
        if name.starts_with("cell-open.") && opens.fetch_add(1, Ordering::AcqRel) == 0 {
            return Err(io::Error::other("ahead of the rename"));
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    let firsts = firsts.into_inner().unwrap();
    assert_eq!(firsts.len(), 2, "{firsts:?}");
    let observed = firsts[0].as_u64().expect("a numeric first-observed turn");
    assert!(observed > 0, "{firsts:?}");
    assert_eq!(firsts[1].as_u64(), Some(observed));
    let start = record(&setup, "cell-gated.1");
    assert_eq!(start["first_publish"]["turn_us"].as_u64(), Some(observed));
}

#[test]
fn limits_the_rig_s_arena_or_table_cannot_carry_are_refused_bounds_ahead_of_every_store_write() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let cases = [
        ((8, 3), 8, "leave no slot"),
        ((8, 3), 16, "free reservation buffers"),
        ((64, 2), 8, "Report of 64 registrants"),
        ((8, 2), 7, "burst"),
    ];
    for ((registrants, commands), depth, names) in cases {
        let setup = owner_setup();
        let (mut rig, drivers) = rig(&arena);
        rig.depth = depth;
        let mut doubled = Doubled {
            limits: ReservationLimits::new(registrants, commands, 1_000_000, 1_000_000).unwrap(),
            ..Doubled::new()
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "bounds"),
            "{registrants} {commands} {depth}: {tenured:?}"
        );
        assert!(
            (tenured.reason.as_deref()).is_some_and(|why| why.contains(names)),
            "{names}: {tenured:?}"
        );
        assert!(no_store(&setup), "{names}");
        assert!(absent(&setup.state.join("cell-gated.1")), "{names}");
        assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
        let (mut rig, _) = self::rig(&arena);
        let corrected = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
        assert_eq!(
            (corrected.open, corrected.code.as_str()),
            (Opened::Cold, "opened fresh"),
            "{names}: {corrected:?}"
        );
    }

    let setup = owner_setup();
    seeded_for(&setup, |_| {}, true);
    let before = store_records(&setup);
    let (mut rig, drivers) = rig(&arena);
    let mut doubled = Doubled {
        limits: ReservationLimits::new(8, 3, 1_000_000, 1_000_000).unwrap(),
        ..Doubled::new()
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "bounds"),
        "{tenured:?}"
    );
    assert_eq!(store_records(&setup), before, "the store's records");
    assert_eq!(shard_record(&setup).attempts, 0);
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
}

#[test]
fn a_copy_s_owner_lock_is_made_by_exclusive_create_and_a_standing_lock_entry_is_refused() {
    let setup = owner_setup();
    let taken = crate::scratch::own_dir(&setup.state, "taken", 0o700);
    drop(std::fs::File::create_new(taken.join("bind.lock")).unwrap());
    let refused = locked_new(&taken).map(drop);
    assert_eq!(
        refused.map_err(|error| error.kind()),
        Err(io::ErrorKind::AlreadyExists)
    );
    let fresh = crate::scratch::own_dir(&setup.state, "fresh", 0o700);
    let lock = locked_new(&fresh).unwrap();
    assert!(fresh.join("bind.lock").is_file());
    assert_eq!(lock.0.state_dir(), fresh.canonicalize().unwrap());
}

struct Shifting {
    doubled: Doubled,
    later: ReservationLimits,
    reads: Cell<u32>,
    later_pair: Option<Pair>,
    issues: Cell<u32>,
}

impl<'a> Inside<'a, Sim<'a>> for Shifting {
    type Inner = Reserving;

    fn limits(&self) -> ReservationLimits {
        match self.reads.replace(self.reads.get() + 1) {
            0 => self.doubled.limits,
            _ => self.later,
        }
    }

    fn issued(&self, rig: &Sim<'a>, caller: Pair) -> Pair {
        match (self.issues.replace(self.issues.get() + 1), self.later_pair) {
            (1.., Some(later)) => later,
            _ => self.doubled.issued(rig, caller),
        }
    }

    fn gated(&mut self, rig: &mut Sim<'a>) -> Result<Capped<SimDisk>, Refused> {
        Inside::<Sim<'a>>::gated(&mut self.doubled, rig)
    }

    fn fresh(
        &mut self,
        rig: &mut Sim<'a>,
        _: &FreshRecords<'_>,
        _: Admitting,
        _: &Stored,
    ) -> Result<(Capped<SimDisk>, Attacher), Refused> {
        self.gated(rig).map(|disk| (disk, Attacher::Rig))
    }

    fn binds(&self, rig: &Sim<'a>, local: &FreshRecords<'_>) -> Result<(), String> {
        self.doubled.binds(rig, local)
    }

    fn unproven(&self, rig: &Sim<'a>) -> bool {
        self.doubled.unproven(rig)
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, pair: Pair) -> Capped<Reserving> {
        Inside::<Sim<'a>>::wrap(&mut self.doubled, capped, pair)
    }

    fn unwrap(&mut self, disk: Capped<Reserving>) -> Capped<SimDisk> {
        Inside::<Sim<'a>>::unwrap(&mut self.doubled, disk)
    }
}

#[test]
fn the_limits_the_preflight_checked_are_the_limits_the_tenure_runs_under() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut shifting = Shifting {
        doubled: Doubled::new(),
        later: ReservationLimits::new(8, 3, 1_000_000, 1_000_000).unwrap(),
        reads: Cell::new(0),
        later_pair: None,
        issues: Cell::new(0),
    };
    let tenured = tenured_by(&mut rig, &mut shifting, &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{tenured:?}"
    );
    assert_eq!((shifting.reads.get(), drivers.get(), rig.stops), (1, 1, 1));
    assert_eq!(
        (tenured.record, tenured.start_unsettled),
        (Recorded::Written, false)
    );
}

#[test]
fn a_preempt_timeout_past_the_window_is_refused_bounds_ahead_of_every_store_write() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let window = super::owner::WINDOW_US;
    for preempt in [window + 1, u64::MAX] {
        let setup = owner_setup();
        let (mut rig, drivers) = rig(&arena);
        let mut doubled = Doubled {
            limits: ReservationLimits::new(8, 2, 1_000_000, preempt).unwrap(),
            ..Doubled::new()
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "bounds"),
            "{preempt}: {tenured:?}"
        );
        assert!(
            (tenured.reason.as_deref()).is_some_and(|why| why.contains("preempt timeout")),
            "{tenured:?}"
        );
        assert!(no_store(&setup));
        assert!(absent(&setup.state.join("cell-gated.1")));
        assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    }
    let setup = owner_setup();
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled {
        limits: ReservationLimits::new(8, 2, 1_000_000, window).unwrap(),
        ..Doubled::new()
    };
    let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
}

#[test]
fn a_clock_that_fails_ahead_of_recovery_ends_clock_with_no_bump_and_no_driver() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let setup = owner_setup();
    let (mut rig, drivers) = rig(&arena);
    let stop = AtomicBool::new(false);
    let run = Run {
        ticks_ns: &|| None,
        stop: Some(&stop),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "clock", &Stopped::Clean),
        "{tenured:?}"
    );
    assert!(stop.load(Ordering::Acquire));
    assert!(no_store(&setup));
    assert!(absent(&setup.state.join("cell-gated.1")));
    assert_eq!(record(&setup, "cell-open.1")["reason_code"], "clock");
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));

    let setup = owner_setup();
    let (mut rig, drivers) = self::rig(&arena);
    let reads = Cell::new(0_u32);
    let ticks = || {
        reads.set(reads.get() + 1);
        (reads.get() < 2).then(boot_ticks).flatten()
    };
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "clock", &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(reads.get(), 2, "the recovery-entry reading is the second");
    assert_eq!(shard_record(&setup).attempts, 0);
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    let next = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
    assert_eq!(
        (next.open, next.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{next:?}"
    );
}

/// The driver starts between the third and fourth clock readings.
#[test]
fn the_recovery_starts_at_its_entry_reading_and_the_next_reading_finds_the_driver_started() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let setup = owner_setup();
    let (mut rig, drivers) = rig(&arena);
    let seen = std::cell::RefCell::new(Vec::new());
    let ticks = || {
        seen.borrow_mut().push(drivers.get());
        boot_ticks()
    };
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let seen = seen.borrow();
    assert_eq!(seen[..4], [0, 0, 0, 1], "{seen:?}");
}

/// A waiting role takes no reading of the turn clock behind the recovery's entry reading: with a clock that
/// answers the preflight's reading and the entry reading and fails from the next one on, a host the records name
/// in no owner role still ends as a role that waits, with no driver and with its stop flag clear.
#[test]
fn a_waiting_role_whose_clock_fails_behind_the_entry_reading_still_waits_with_its_stop_clear() {
    let setup = owner_setup();
    seeded_for(&setup, |record| record.owner = Host::new(2).unwrap(), true);
    let reads = Cell::new(0_u32);
    let ticks = || {
        reads.set(reads.get() + 1);
        (reads.get() <= 2).then(boot_ticks).flatten()
    };
    let stop = AtomicBool::new(false);
    let run = Run {
        ticks_ns: &ticks,
        stop: Some(&stop),
        ..Run::of(1)
    };
    let waits = refused_with_no_driver(&setup, run, "Recovery::Waits");
    assert_eq!(waits.reason, None, "{waits:?}");
    assert!(
        !stop.load(Ordering::Acquire),
        "no failed reading raised the stop"
    );
    assert_eq!(reads.get(), 2, "the entry reading is the last one taken");
}

/// A record that names the host standby ends the gated tenure `Exit::Stopped` at its first view period. The
/// incarnation runs a standby's wait, whose view period is the tenure's park, and the park stores the halt
/// flag at every call: the wait ends at its first call with no role read of its own, as a refused open with
/// no driver. The hook counts the park's calls and fails the case at the second, so a wait that its first view
/// period did not end fails there, whatever flag the park stores: the park runs outside the wait's unwind
/// boundary, and the hook's unwind leaves the tenure.
#[test]
fn a_record_that_names_the_host_standby_ends_the_tenure_stopped_at_its_first_view_period() {
    let setup = owner_setup();
    let named = |record: &mut ShardRecord| {
        record.standby = Some(record.owner);
        record.owner = Host::new(2).unwrap();
    };
    seeded_for(&setup, named, true);
    let parks = Rc::new(Cell::new(0_u32));
    let counted = Rc::clone(&parks);
    let counting = move || {
        counted.set(counted.get() + 1);
        assert_eq!(counted.get(), 1, "the park's first call ended no wait");
    };
    super::owner::PARKING.with(|hook| *hook.borrow_mut() = Some(Box::new(counting)));
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let before = store_records(&setup);
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    super::owner::PARKING.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(parks.get(), 1, "one view period: {tenured:?}");
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "Exit::Stopped", &Stopped::Clean)
    );
    assert_eq!(store_records(&setup), before, "the store's records");
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
}

/// A record that names the host standby, beside a shape whose storage the sizing refuses, ends the gated tenure
/// on that sizing, with its reason and no driver. A named standby waits inside its incarnation and may take
/// over, which needs the storage, so a tenure that sized none ran no wait: an end coded as a role that waits
/// tells of a wait that did not run. A host the records name in no role still ends so under the same shape,
/// since it runs no sequence.
#[test]
fn a_named_standby_whose_storage_the_sizing_refuses_ends_on_the_sizing_and_not_as_a_role_that_waits()
 {
    let setup = owner_setup();
    let named = |record: &mut ShardRecord| {
        record.standby = Some(record.owner);
        record.owner = Host::new(2).unwrap();
    };
    seeded_for(&setup, named, true);
    let run = Run {
        shape: starved(),
        ..Run::of(1)
    };
    let refused = refused_with_no_driver(&setup, run, "sizing-storage");
    assert!(refused.reason.is_some(), "the sizing's reason: {refused:?}");
}

#[test]
fn a_waiting_role_that_changes_between_the_tenure_s_two_role_reads_is_coded_by_the_incarnation_s_read()
 {
    type Change = fn(&mut ShardRecord);
    let named: Change = |record| {
        record.standby = Some(record.owner);
        record.owner = Host::new(2).unwrap();
    };
    let unnamed: Change = |record| record.owner = Host::new(2).unwrap();
    let shard_file = |setup: &Setup| setup.state.join(crate::soak::STORE_DIR).join("shard-1");
    for (first, second, code) in [
        (unnamed, named, "Exit::Stopped"),
        (named, unnamed, "Recovery::Waits"),
    ] {
        let twin = owner_setup();
        seeded_for(&twin, second, true);
        let later = std::fs::read(shard_file(&twin)).unwrap();
        let setup = owner_setup();
        seeded_for(&setup, first, true);
        let ours = shard_file(&setup);
        let rewrites = Rc::new(Cell::new(0_u32));
        let rewritten = Rc::clone(&rewrites);
        super::owner::PREPARED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::write(&ours, &later).unwrap();
                rewritten.set(rewritten.get() + 1);
            }));
        });
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
        super::owner::PREPARED.with(|hook| drop(hook.borrow_mut().take()));
        assert_eq!(rewrites.get(), 1, "premise: one rewrite between the reads");
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, code, &Stopped::Clean),
            "{tenured:?}"
        );
        assert_eq!(
            record(&setup, "cell-open.1")["reason_code"],
            serde_json::json!(code)
        );
        assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    }
}

#[test]
fn a_clock_that_fails_at_the_reading_the_duties_are_built_at_starts_no_lane_and_runs_no_turn() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let reads = Rc::new(Cell::new(0_u32));
    let stepped = |fails_at: Option<u32>| {
        let reads = Rc::clone(&reads);
        move || {
            reads.set(reads.get() + 1);
            let at = 1_000_000_000 + u64::from(reads.get()) * 50_000;
            (Some(reads.get()) != fails_at).then_some(at)
        }
    };
    let (lanes, turns) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_u32)));
    let first_turn = Rc::new(Cell::new(None));
    let (ended, turned) = (Rc::clone(&lanes), Rc::clone(&turns));
    let (read, first) = (Rc::clone(&reads), Rc::clone(&first_turn));
    super::owner::LANE_ENDS.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || ended.set(ended.get() + 1)));
    });
    super::owner::DOMAIN.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move |_| {
            turned.set(turned.get() + 1);
            first.set(first.get().or(Some(read.get())));
        }));
    });
    let tenured = |fails_at: Option<u32>| {
        let setup = owner_setup();
        let (mut rig, drivers) = rig(&arena);
        let stop = AtomicBool::new(false);
        let ticks = stepped(fails_at);
        let run = Run {
            ticks_ns: &ticks,
            stop: Some(&stop),
            ..Run::of(1)
        };
        reads.set(0);
        lanes.set(0);
        turns.set(0);
        super::owner::LANE_STARTS.set(0);
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let open = record(&setup, "cell-open.1");
        let stopped = (drivers.get(), rig.stops, rig.contained);
        (tenured, open, stopped, stop.load(Ordering::Acquire))
    };
    let (served, ..) = tenured(None);
    assert_eq!(served.open, Opened::Cold, "premise: {served:?}");
    assert_eq!(
        (super::owner::LANE_STARTS.get(), lanes.get()),
        (1, 1),
        "premise: a serving tenure starts one store lane and ends it"
    );
    let first_turn = first_turn.get();
    let built_at = first_turn.expect("premise: a serving turn ran at a counted reading") - 1;
    assert!(
        built_at > 2,
        "premise: the reading ahead of the first serving turn's follows the entry reading"
    );

    let (refused, open, stopped, raised) = tenured(Some(built_at));
    let taken = reads.get();
    // The failed run's counts, read before the next run resets them.
    let counted = (super::owner::LANE_STARTS.get(), lanes.get(), turns.get());
    // A lane that fails to start behind the reading its closure took: the clock fails at the next reading.
    let unstarted = {
        let _refused = Flag::set(&super::owner::LANE_REFUSED);
        tenured(Some(built_at + 1)).0
    };
    super::owner::LANE_ENDS.with(|hook| drop(hook.borrow_mut().take()));
    super::owner::DOMAIN.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(
        (
            unstarted.open,
            unstarted.code.as_str(),
            super::owner::LANE_STARTS.get(),
            lanes.get()
        ),
        (Opened::Refused, "clock", 0, 0),
        "the teardown's first reading went through the clock that latches a failure: {unstarted:?}"
    );
    assert!(
        (unstarted.reason.as_deref()).is_some_and(|reason| reason.contains("lane")),
        "the lane's failed start is the tenure's fault: {unstarted:?}"
    );
    assert!(taken >= built_at, "the failing reading was taken");
    assert_eq!(
        (refused.open, refused.code.as_str(), &refused.stopped),
        (Opened::Refused, "clock", &Stopped::Clean),
        "{refused:?}"
    );
    assert_eq!(
        counted,
        (0, 0, 0),
        "store lanes that started, lanes that ended and serving turns behind the failed reading: {refused:?}"
    );
    assert_eq!(
        refused.reason.as_deref(),
        Some("Exit::Fault; capture clock"),
        "the reading that failed is the one the duties are built at: {refused:?}"
    );
    assert_eq!(
        (&open["open"], &open["reason_code"]),
        (&"refused".into(), &"clock".into())
    );
    assert_eq!(stopped, (1, 1, 0), "the driver started and stopped once");
    assert!(raised, "the failed reading raised the stop");
}

#[test]
fn a_publish_first_read_behind_a_failed_clock_is_recorded_with_no_turn_beside_a_refused_open() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let stepped = |fails_from: u64| {
        let at = Cell::new(1_000_000_000_u64);
        move || {
            at.set(at.get() + 50_000);
            (at.get() / 1_000 < fails_from).then_some(at.get())
        }
    };
    let setup = owner_setup();
    let (mut rig, _) = rig(&arena);
    let ticks = stepped(u64::MAX);
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let observed = record(&setup, "cell-gated.1")["first_publish"]["turn_us"]
        .as_u64()
        .expect("the turn that observed the Publish");
    assert!(
        observed > 1_000_000 && (observed - 1_000_000).is_multiple_of(50),
        "{observed} is no reading of the stepped clock"
    );

    let setup = owner_setup();
    let (mut rig, _) = self::rig(&arena);
    let ticks = stepped(observed);
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "clock"),
        "{tenured:?}"
    );
    assert!(shard_record(&setup).checkpoint.is_some());
    let start = record(&setup, "cell-gated.1");
    assert_eq!(
        start["first_publish"],
        serde_json::json!({"cause": "cold-open", "turn_us": null})
    );
    assert_eq!(record(&setup, "cell-open.1")["open"], "refused");

    let setup = owner_setup();
    let mut rig = Sim::new(&arena, shape().bytes);
    let shard = setup.state.join(crate::soak::STORE_DIR).join("shard-1");
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            std::fs::write(&shard, b"no record").unwrap();
        }
    }));
    let ticks = stepped(observed);
    let run = Run {
        ticks_ns: &ticks,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    assert!(
        (tenured.ended.as_deref()).is_some_and(|ended| ended.contains("first publish read")),
        "{tenured:?}"
    );
    let start = record(&setup, "cell-gated.1");
    assert_eq!(
        start.get("first_publish"),
        Some(&serde_json::Value::Null),
        "{start}"
    );
}

/// What a tenure's end takes for its committed first Publish, by the pointer the store names there. The tenure
/// is stopped at its first serving turn, behind its accepted open and ahead of any Publish of its own, and the
/// hook at the lane's end, which runs ahead of the end's read of the shard record, writes a pointer into that
/// record through the file store. A pointer of the tenure's session that names no unit is one no Publish
/// submits, so the start's record states no first Publish; under the session's comparison alone the record
/// states one, with the turn of the end's reading. A pointer of another session is another tenure's. A pointer
/// of the tenure's session with one unit reads as a Publish of the tenure leaves it, so the first pointer is
/// refused for its units and for no session the case states wrongly. Each start's record must hold the member
/// `first_publish`: a record without it fails the case and does not read as one that states none. The
/// values are compared whole, the third with the turn its own record states, which must be a number.
///
/// A fourth tenure is not stopped at its first turn and runs to its first Publish. A serving turn sees that
/// Publish and hands the open to the writer, whose first update of the start record the case refuses once; the
/// tenure ends on that, and the hook then lays the pointer of the tenure's session with no unit over the record
/// that names the Publish. The end's read answers that no first Publish stands there, and the start's record
/// still states the one the turn saw, as the object the refused update held, with that turn: the end writes the
/// record again from the turn's observation. An end that takes its read alone for the answer leaves the member
/// null for a Publish the tenure saw committed.
#[test]
fn a_pointer_of_the_tenure_s_session_that_names_no_unit_is_no_committed_first_publish() {
    use crate::failover::records::{NamedCheckpoint, Record};
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut stated, mut refusals) = (Vec::new(), Vec::new());
    let rows = [
        (true, 0, false),
        (false, 1, false),
        (true, 1, false),
        (true, 0, true),
    ];
    for (own, units, seen) in rows {
        let what = format!(
            "a pointer of the tenure's session {own} with {units} units, behind a Publish a turn saw {seen}"
        );
        let setup = Rc::new(owner_setup());
        let (mut rig, _) = rig(&arena);
        let stop = Rc::new(AtomicBool::new(false));
        let raised = Rc::clone(&stop);
        if !seen {
            super::owner::DOMAIN.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move |_| raised.store(true, Ordering::Release)));
            });
        }
        let named_ahead = Rc::new(Cell::new(None));
        let (held, ahead) = (Rc::clone(&setup), Rc::clone(&named_ahead));
        super::owner::LANE_ENDS.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let read = shard_read(&held);
                let record = *read.value();
                ahead.set(Some(record.checkpoint));
                let attempts = record.attempts + u32::from(!own);
                let named = NamedCheckpoint {
                    slot: 0,
                    session: crate::net::ownership::session_of(
                        record.generation.get() as u32,
                        attempts * 2,
                    ),
                    capture: record.checkpoint.map_or(1, |named| named.capture + 1),
                    units,
                };
                let written = ShardRecord {
                    checkpoint: Some(named),
                    ..record
                };
                let key = Key::Shard(record.shard);
                crate::soak::planted(&held.lock, key, read.version(), written.encode());
            }));
        });
        // The writer's first update of the start record that names a Publish is refused where a turn saw one,
        // and what it stated is kept.
        let refused = std::sync::Mutex::new(None);
        let publish = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            let mut refused = refused.lock().unwrap();
            if seen && refused.is_none() && names_a_publish(name, bytes) {
                let start: serde_json::Value = serde_json::from_slice(bytes).unwrap();
                *refused = Some(start["first_publish"].clone());
                return Err(io::Error::other("the writer's first update"));
            }
            put(dir, name, bytes, form)
        };
        let run = Run {
            stop: Some(&stop),
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        super::owner::DOMAIN.with(|hook| drop(hook.borrow_mut().take()));
        super::owner::LANE_ENDS.with(|hook| drop(hook.borrow_mut().take()));
        let published = (named_ahead.get())
            .map(|named| named.is_some_and(|named: NamedCheckpoint| named.units != 0));
        assert_eq!(
            published,
            Some(seen),
            "premise: the lane ended once, over a record that named a Publish where a turn saw one and no \
             checkpoint else: {tenured:?}"
        );
        assert_eq!(
            shard_record(&setup).checkpoint.map(|named| named.units),
            Some(units),
            "premise: the store names the written pointer: {what}"
        );
        assert_eq!(tenured.open, Opened::Refused, "{what}: {tenured:?}");
        let start = record(&setup, "cell-gated.1");
        let Some(first) = start.get("first_publish") else {
            panic!("{what}: the record lacks the member: {start}");
        };
        stated.push(first.clone());
        refusals.push(refused.into_inner().unwrap());
    }
    let turn = stated[2]["turn_us"].clone();
    assert!(turn.is_u64(), "the turn of the end's reading: {stated:?}");
    let object = serde_json::json!({"cause": "cold-open", "turn_us": turn});
    let seen = refusals.pop().flatten();
    let seen = seen.expect("premise: the writer's first update of the fourth start was refused");
    assert!(
        seen["turn_us"].is_u64(),
        "the turn that saw the Publish: {seen}"
    );
    assert_eq!(
        stated,
        [
            serde_json::Value::Null,
            serde_json::Value::Null,
            object,
            seen
        ],
        "the first publish each start's record states, by the pointer written"
    );
}

/// An accepted tenure whose store lane's end unwound is no clean tenure, through the tenure's own result. The
/// flag takes the store client the incarnation returned, which is what a lane whose end unwound leaves. A
/// tenure served to its stop request, whose open record was written, ends naming the lane and nothing else. A
/// tenure whose clock failed ahead of the open record's write has no read that answers whether the shard record
/// names it: its end names the lane too, and its start record gains no first publish.
#[test]
fn a_tenure_served_to_its_stop_whose_store_lane_s_end_unwound_ends_naming_the_lane() {
    const UNWOUND: &str = "the store lane's end unwound";
    let arena = shape().arena(TestPlatform::heap(4096));
    let stepped = |fails_from: u64| {
        let at = Cell::new(1_000_000_000_u64);
        move || {
            at.set(at.get() + 50_000);
            (at.get() / 1_000 < fails_from).then_some(at.get())
        }
    };
    let unwound = |setup: &Setup, fails_from: u64| {
        let (mut rig, drivers) = rig(&arena);
        let ticks = stepped(fails_from);
        let run = Run {
            ticks_ns: &ticks,
            ..Run::of(1)
        };
        let _lost = Flag::set(&super::owner::LANE_END_UNWOUND);
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), setup, run);
        assert!(
            !super::owner::LANE_END_UNWOUND.get(),
            "premise: the tenure's end read the flag: {tenured:?}"
        );
        (tenured, (drivers.get(), rig.stops))
    };
    let setup = owner_setup();
    let (tenured, driver) = unwound(&setup, u64::MAX);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(tenured.ended.as_deref(), Some(UNWOUND), "{tenured:?}");
    assert_eq!(driver, (1, 1), "driver starts and stops");
    let observed = record(&setup, "cell-gated.1")["first_publish"]["turn_us"]
        .as_u64()
        .expect("the turn that observed the Publish");

    let setup = owner_setup();
    let (tenured, _) = unwound(&setup, observed);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "clock"),
        "{tenured:?}"
    );
    assert!(
        (tenured.ended.as_deref()).is_some_and(|ended| ended.contains(UNWOUND)),
        "{tenured:?}"
    );
    assert!(shard_record(&setup).checkpoint.is_some());
    let start = record(&setup, "cell-gated.1");
    assert_eq!(
        start.get("first_publish"),
        Some(&serde_json::Value::Null),
        "{start}"
    );
}

#[test]
fn a_store_with_the_bound_volume_s_record_and_no_shard_record_is_refused_store_unchanged() {
    let setup = owner_setup();
    seeded_with(&setup, |_, _| {}, (false, true));
    let tenured = refused_with_no_driver(&setup, Run::of(1), "store");
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.contains("no shard record")),
        "{tenured:?}"
    );
    refused_with_no_driver(&setup, Run::of(2), "store");

    let setup = owner_setup();
    seeded_with(&setup, |_, _| {}, (false, true));
    let store = setup.state.join(crate::soak::STORE_DIR);
    let volume = (store_records(&setup).into_keys())
        .find(|name| name.starts_with("volume-"))
        .expect("the volume record's file");
    std::fs::write(store.join(&volume), b"no record").unwrap();
    let before = store_records(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "StoreError::Unavailable"),
        "{tenured:?}"
    );
    assert_eq!(
        record(&setup, "cell-open.1")["reason_code"],
        "StoreError::Unavailable"
    );
    assert!(absent(&setup.state.join("cell-gated.1")));
    assert_eq!(store_records(&setup), before);
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
}

const FOREIGN: &[u8] = b"another writer's file";

fn script(outcomes: Vec<(RecordStep, Scripted)>, observe: Box<dyn FnMut(RecordStep)>) {
    let script = Script {
        outcomes,
        reached: Vec::new(),
        observe,
    };
    SCRIPT.with(|slot| *slot.borrow_mut() = Some(script));
}

fn unscripted() -> Vec<(RecordStep, Option<Scripted>)> {
    let script = SCRIPT.with(|slot| slot.borrow_mut().take());
    script.map_or_else(Vec::new, |script| script.reached)
}

fn planted(dir: &std::path::Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let staging = dir.join(format!("{name}.tmp"));
    let mut placed = false;
    let observe = Box::new(move |step| {
        if step == RecordStep::FileSync && !std::mem::replace(&mut placed, true) {
            std::fs::write(&staging, FOREIGN).unwrap();
        }
    });
    script(Vec::new(), observe);
    let published = state::publish(dir, name, bytes);
    unscripted();
    published
}

#[derive(Debug, Clone, Copy)]
enum Staged {
    Refused,
    SyncError,
    Panic,
}

/// `Returned` lets a case tell a staging refusal from a sync error where both end the tenure `Opened::Refused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Returned {
    Published,
    Foreign(io::ErrorKind),
    Failed(io::ErrorKind, Option<i32>),
}

impl Returned {
    fn of(published: &io::Result<()>) -> Self {
        match published {
            Ok(()) => Self::Published,
            Err(error) if state::foreign_staging(error) => Self::Foreign(error.kind()),
            Err(error) => Self::Failed(error.kind(), error.raw_os_error()),
        }
    }
}

fn staged(how: Staged, dir: &std::path::Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let staging = dir.join(format!("{name}.tmp"));
    match how {
        Staged::Refused => planted(dir, name, bytes),
        Staged::SyncError => {
            let mut placed = false;
            let observe = Box::new(move |step| {
                if step == RecordStep::FileSync && !std::mem::replace(&mut placed, true) {
                    std::fs::write(&staging, FOREIGN).unwrap();
                }
            });
            let sync = (RecordStep::FileSync, Scripted::Errno(libc::EIO));
            script(vec![sync], observe);
            let published = state::publish(dir, name, bytes);
            unscripted();
            published
        }
        Staged::Panic => {
            std::fs::write(&staging, FOREIGN).unwrap();
            panic!("the publisher fails behind another writer's staging entry");
        }
    }
}

#[test]
fn another_writer_s_staging_entry_stays_and_its_record_takes_no_later_publish() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let modes = [Staged::Refused, Staged::SyncError, Staged::Panic];
    let cases = [false, true]
        .into_iter()
        .flat_map(|start| modes.map(|how| (start, how)));
    for (replaced, (start, how)) in [false, true]
        .into_iter()
        .flat_map(|replaced| cases.clone().map(move |case| (replaced, case)))
    {
        let setup = owner_setup();
        let (mut rig, _) = rig(&arena);
        let calls = AtomicU32::new(0);
        let path = setup.state.as_path();
        let stand_in = std::sync::OnceLock::new();
        let (placed_by, injected_by, returned) = (
            std::sync::OnceLock::new(),
            std::sync::OnceLock::new(),
            std::sync::OnceLock::new(),
        );
        let planted = std::sync::OnceLock::new();
        let thread = || std::thread::current().name().map(str::to_owned);
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if replaced && names_a_publish(name, bytes) {
                stand_in.get_or_init(|| {
                    placed_by.get_or_init(thread);
                    StandIn::new(path)
                });
            }
            let named = match start {
                true => names_a_publish(name, bytes),
                false => name.starts_with("cell-open."),
            };
            let first = named && calls.fetch_add(1, Ordering::AcqRel) == 0;
            if !first || !(start || words(bytes).0 == "cold") {
                return put(dir, name, bytes, form);
            }
            injected_by.get_or_init(thread);
            let staging = dir.join(format!("{name}.tmp"));
            if let Staged::Panic = how {
                std::fs::write(&staging, FOREIGN).unwrap();
                planted.get_or_init(|| identity(&staging));
            }
            let published = staged(how, dir, name, bytes);
            planted.get_or_init(|| identity(&staging));
            returned.get_or_init(|| Returned::of(&published));
            published
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        assert_eq!(tenured.open, Opened::Refused, "{how:?}: {tenured:?}");
        let stand_in = stand_in.get();
        assert_eq!(stand_in.is_some(), replaced, "{how:?}: {tenured:?}");
        let dir = stand_in.map_or(path, |stand_in| stand_in.held.as_path());
        let name = match start {
            true => "cell-gated.1",
            false => "cell-open.1",
        };
        let writer = Some("open-record-writer".to_owned());
        let placed_by = placed_by.get();
        assert_eq!(placed_by, replaced.then_some(&writer), "{name}");
        assert_eq!(injected_by.get(), Some(&writer), "{name} {how:?}");
        let kind = match (how, returned.get()) {
            (Staged::Refused, Some(Returned::Foreign(kind))) => *kind,
            (Staged::SyncError, Some(Returned::Failed(kind, Some(libc::EIO)))) => *kind,
            (Staged::Panic, None) => io::ErrorKind::Other,
            (_, returned) => panic!("{name} {how:?}: the injected publish returned {returned:?}"),
        };
        let staged = state::read_bounded(dir, &format!("{name}.tmp"), FOREIGN.len());
        assert_eq!(staged.unwrap().as_deref(), Some(FOREIGN), "{name} {how:?}");
        let staging = identity(&dir.join(format!("{name}.tmp")));
        assert_eq!(
            Some(&staging),
            planted.get(),
            "{name} {how:?}: the staging entry by its inode"
        );
        assert_eq!(
            calls.load(Ordering::Acquire),
            1,
            "{name} {how:?}: {tenured:?}"
        );
        let what = match start {
            true => "start record",
            false => "open record",
        };
        let left = format!("{name} left unwritten: another entry stands at its staging name");
        let noted = format!("{what} {kind:?}; {left}");
        match start {
            true => {
                let retried = format!("{what} AlreadyExists; {left}");
                assert_eq!(
                    (tenured.reason.as_deref(), tenured.ended.as_deref()),
                    (Some(noted.as_str()), Some(retried.as_str())),
                    "{how:?}: {tenured:?}"
                );
                assert_eq!(record_in(dir, "cell-open.1")["open"], "refused");
                assert_eq!(
                    (tenured.record, tenured.start_unsettled),
                    (Recorded::Written, true)
                );
            }
            false => {
                let noted = format!("{what} {kind:?}");
                let noted = match how {
                    Staged::Refused => format!(
                        "{noted}, {name}'s staging name holds another writer's entry, which stays"
                    ),
                    Staged::SyncError | Staged::Panic => noted,
                };
                assert_eq!(
                    (tenured.reason.as_deref(), tenured.ended.as_deref()),
                    (Some(noted.as_str()), None),
                    "{how:?}: {tenured:?}"
                );
                assert_eq!(record_in(dir, "cell-open.1")["open"], "refused");
                assert_eq!(
                    (tenured.record, tenured.start_unsettled),
                    (Recorded::Written, false)
                );
            }
        }
        if let Some(stand_in) = stand_in {
            assert!(stand_in.holds(&setup.lock), "{name} {how:?}");
            let names = stand_in.names();
            assert_eq!(names, Vec::<String>::new(), "the state path's directory");
        }
        assert_eq!(rig.stops, 1);
    }
}

#[test]
fn an_accepted_open_that_no_write_replaced_and_no_removal_took_reads_unresolved() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (opens, notified) = (AtomicU32::new(0), AtomicBool::new(false));
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if !name.starts_with("cell-open.") || opens.fetch_add(1, Ordering::AcqRel) > 0 {
            return put(dir, name, bytes, form);
        }
        let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
        script(vec![sync], Box::new(|_| {}));
        put(dir, name, bytes, form)
    };
    let aside = setup
        .state
        .join(format!("cell-open.1.{}.aside", std::process::id()));
    std::fs::write(&aside, FOREIGN).unwrap();
    let run = Run {
        opened: &|_| notified.store(true, Ordering::Release),
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.record),
        (Opened::Refused, Recorded::Unresolved),
        "{tenured:?}"
    );
    assert_eq!(record(&setup, "cell-open.1")["open"], "cold");
    assert_eq!(std::fs::read(&aside).unwrap(), FOREIGN);
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.contains("cleanup: AlreadyExists")),
        "{tenured:?}"
    );
    assert_eq!(opens.load(Ordering::Acquire), 1);
    assert!(!notified.load(Ordering::Acquire));
    assert_eq!(rig.stops, 1);
    let unremoved = "cell-open.1's removal AlreadyExists";
    assert_eq!(tenured.ended.as_deref(), Some(unremoved), "{tenured:?}");
}

#[test]
fn an_accepted_open_the_writer_s_cleanup_left_is_removed_ahead_of_the_refused_line_s_link() {
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Behind {
        Nothing,
        RewrittenInPlaceAtTheTake,
        AFailedUnlink,
        ARefusedLink,
        AFailedLinkSync,
    }
    let rows = [
        Behind::Nothing,
        Behind::RewrittenInPlaceAtTheTake,
        Behind::AFailedUnlink,
        Behind::ARefusedLink,
        Behind::AFailedLinkSync,
    ];
    for row in rows {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let aside = setup
            .state
            .join(format!("cell-open.1.{}.aside", std::process::id()));
        std::fs::write(&aside, FOREIGN).unwrap();
        let (freed, held) = (aside.clone(), setup.state.join("cell-open.1"));
        let stood = Arc::new(std::sync::Mutex::new(None));
        let seen = Arc::clone(&stood);
        rig.watch = Some(Box::new(move |control| {
            if control.is_some() {
                return;
            }
            *seen.lock().unwrap() = std::fs::read(&held).ok();
            std::fs::remove_file(&freed).unwrap();
            match row {
                Behind::Nothing => {}
                Behind::RewrittenInPlaceAtTheTake => {
                    let at = held.clone();
                    state::TAKING.set(Some(Box::new(move || assert!(rewritten_in_place(&at)))));
                }
                Behind::AFailedUnlink => {
                    let unlink = (RecordStep::Unlink, Scripted::Errno(libc::ENOSPC));
                    script(vec![unlink], Box::new(|_| {}));
                }
                Behind::ARefusedLink => state::REFUSED.set(Some(libc::ENOSPC)),
                Behind::AFailedLinkSync => {
                    let failing = || {
                        let (pass, fail) = (Scripted::Pass, Scripted::Errno(libc::EIO));
                        let syncs = vec![
                            (RecordStep::DirectorySync, pass),
                            (RecordStep::DirectorySync, fail),
                        ];
                        script(syncs, Box::new(|_| {}));
                    };
                    state::TAKING.set(Some(Box::new(failing)));
                }
            }
        }));
        let opens = AtomicU32::new(0);
        let accepted = std::sync::Mutex::new(None);
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if !name.starts_with("cell-open.") || opens.fetch_add(1, Ordering::AcqRel) > 0 {
                return put(dir, name, bytes, form);
            }
            *accepted.lock().unwrap() = Some(bytes.to_vec());
            let sync = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
            script(vec![sync], Box::new(|_| {}));
            put(dir, name, bytes, form)
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        unscripted();
        let unrun = state::TAKING.take().is_some() || state::REFUSED.take().is_some();
        let label = format!("{row:?}: {tenured:?}");
        assert!(!unrun, "{label}: the row's fault is reached");
        assert!(
            (tenured.reason.as_deref()).is_some_and(|why| why.contains("cleanup: AlreadyExists")),
            "{label}: the writer's cleanup left the accepted line"
        );
        let accepted = accepted.lock().unwrap().clone();
        assert!(
            accepted.is_some(),
            "the premise: the accepted line's publish"
        );
        assert_eq!(
            *stood.lock().unwrap(),
            accepted,
            "{label}: the accepted line stands as the driver stops"
        );
        assert_eq!(tenured.open, Opened::Refused, "{label}");
        let path = setup.state.join("cell-open.1");
        let ended = tenured.ended.as_deref();
        match row {
            Behind::Nothing | Behind::AFailedUnlink | Behind::AFailedLinkSync => {
                let open = record(&setup, "cell-open.1");
                assert_eq!(
                    (&open["open"], &open["reason_code"]),
                    (&"refused".into(), &"Exit::Fault".into()),
                    "{label}"
                );
            }
            Behind::RewrittenInPlaceAtTheTake => {
                assert_eq!(
                    std::fs::read(&path).unwrap(),
                    OTHER,
                    "{label}: the other bytes stay"
                );
            }
            Behind::ARefusedLink => assert!(absent(&path), "{label}"),
        }
        match row {
            Behind::Nothing => {
                assert_eq!(
                    (tenured.record, ended),
                    (Recorded::Written, None),
                    "{label}"
                );
                assert!(absent(&aside), "{label}");
            }
            Behind::RewrittenInPlaceAtTheTake => {
                let stays = "cell-open.1 holds an entry of no confirmed publication, which stays";
                assert_eq!(
                    (tenured.record, ended),
                    (Recorded::Unresolved, Some(stays)),
                    "{label}"
                );
                assert!(absent(&aside), "{label}");
            }
            Behind::AFailedUnlink => {
                let unremoved = "cell-open.1's removal StorageFull";
                assert_eq!(
                    (tenured.record, ended),
                    (Recorded::Written, Some(unremoved)),
                    "{label}"
                );
                let left = std::fs::read(&aside).ok();
                assert_eq!(
                    left, accepted,
                    "{label}: the accepted line at the removal's own name"
                );
            }
            Behind::ARefusedLink | Behind::AFailedLinkSync => {
                let kind = match row {
                    Behind::ARefusedLink => io::ErrorKind::StorageFull,
                    _ => io::Error::from_raw_os_error(libc::EIO).kind(),
                };
                let failed = format!("open record {kind:?}");
                assert_eq!(
                    (tenured.record, ended),
                    (Recorded::Unresolved, Some(failed.as_str())),
                    "{label}"
                );
                assert!(absent(&aside), "{label}");
            }
        }
        assert_eq!(opens.load(Ordering::Acquire), 1, "{label}");
    }
}

#[test]
fn an_open_record_s_name_that_another_writer_took_keeps_that_writer_s_entry() {
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::AtomicU64;
    for accepted in [true, false] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let (opens, inode) = (AtomicU32::new(0), AtomicU64::new(0));
        let taken = |dir: &std::path::Path| -> io::Result<()> {
            let other = dir.join("another-writer");
            std::fs::write(&other, FOREIGN)?;
            inode.store(std::fs::metadata(&other)?.ino(), Ordering::Release);
            std::fs::rename(&other, dir.join("cell-open.1"))
        };
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if !name.starts_with("cell-open.") {
                if !accepted && absent(&dir.join("cell-open.1")) {
                    taken(dir)?;
                }
                return put(dir, name, bytes, form);
            }
            opens.fetch_add(1, Ordering::AcqRel);
            put(dir, name, bytes, form)?;
            taken(dir)?;
            Err(state::another(dir, name))
        };
        let run = Run {
            stopped: !accepted,
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let row = format!("an accepted open {accepted}: {tenured:?}");
        let entry = setup.state.join("cell-open.1");
        let held = std::fs::read(&entry).ok();
        assert_eq!(held.as_deref(), Some(FOREIGN), "{row}");
        let kept = std::fs::metadata(&entry).unwrap().ino();
        assert_eq!(kept, inode.load(Ordering::Acquire), "{row}");
        let writes = u32::from(accepted);
        assert_eq!(opens.load(Ordering::Acquire), writes, "{row}");
        assert_eq!(
            (tenured.open, tenured.record),
            (Opened::Refused, Recorded::Unresolved),
            "{row}"
        );
        let stays = match accepted {
            true => "cell-open.1 holds an entry of no confirmed publication, which stays",
            false => "cell-open.1 holds another writer's entry, which stays",
        };
        assert_eq!(tenured.ended.as_deref(), Some(stays), "{row}");
        assert_eq!(rig.stops, 1, "{row}");
    }
}

/// Another writer replaces `cell-gated.1` during the start-record publication that names a publish. The tenure
/// makes one such publisher call, and the other writer's entry keeps its inode and bytes.
#[test]
fn a_start_record_s_name_that_another_writer_took_takes_no_later_publish() {
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::AtomicU64;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (calls, inode) = (AtomicU32::new(0), AtomicU64::new(0));
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if !names_a_publish(name, bytes) {
            return put(dir, name, bytes, form);
        }
        calls.fetch_add(1, Ordering::AcqRel);
        put(dir, name, bytes, form)?;
        let other = dir.join("another-writer");
        std::fs::write(&other, FOREIGN)?;
        inode.store(std::fs::metadata(&other)?.ino(), Ordering::Release);
        std::fs::rename(&other, dir.join(name))?;
        Err(state::another(dir, name))
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    let entry = setup.state.join("cell-gated.1");
    let held = std::fs::read(&entry).ok();
    assert_eq!(held.as_deref(), Some(FOREIGN), "{tenured:?}");
    let kept = std::fs::metadata(&entry).unwrap().ino();
    assert_eq!(kept, inode.load(Ordering::Acquire), "{tenured:?}");
    assert_eq!(calls.load(Ordering::Acquire), 1, "{tenured:?}");
    assert_eq!(
        (tenured.open, tenured.start_unsettled),
        (Opened::Refused, true),
        "{tenured:?}"
    );
    assert_eq!(record(&setup, "cell-open.1")["open"], "refused");
}

#[test]
fn a_publisher_that_panics_at_any_record_write_returns_a_refused_tenure() {
    let arena = shape().arena(TestPlatform::heap(4096));
    type Named = fn(&str, &[u8]) -> bool;
    let named: [(&str, Named); 5] = [
        ("each first Publish", names_a_publish),
        ("each open record", |name, _| name.starts_with("cell-open.")),
        ("each start record", |name, _| {
            name.starts_with("cell-gated.")
        }),
        ("the start record behind the seeding", |name, bytes| {
            name.starts_with("cell-gated.")
                && String::from_utf8_lossy(bytes).contains("\"seeded\":[\"page")
                && !names_a_publish(name, bytes)
        }),
        ("each record", |_, _| true),
    ];
    for (which, panics) in named {
        let setup = owner_setup();
        let (mut rig, drivers) = rig(&arena);
        let (reached, opens) = (AtomicU32::new(0), AtomicU32::new(0));
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if name.starts_with("cell-open.") {
                opens.fetch_add(1, Ordering::AcqRel);
            }
            if panics(name, bytes) {
                reached.fetch_add(1, Ordering::AcqRel);
                panic!("the publisher fails at {which}");
            }
            put(dir, name, bytes, form)
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        assert_eq!(tenured.open, Opened::Refused, "{which}: {tenured:?}");
        assert!(reached.load(Ordering::Acquire) > 0, "{which} was written");
        if which == "each start record" {
            assert_eq!(tenured.reason.as_deref(), Some("start record Other"));
        }
        let expected = match which {
            "each first Publish" => ("Exit::Fault", Recorded::Written, true, 1),
            "each open record" => ("Exit::Fault", Recorded::Written, false, 1),
            _ => ("record", Recorded::Written, true, 0),
        };
        assert_eq!(
            (
                tenured.code.as_str(),
                tenured.record,
                tenured.start_unsettled,
                drivers.get()
            ),
            expected,
            "{which}: {tenured:?}"
        );
        let open = record(&setup, "cell-open.1");
        assert_eq!(
            (&open["open"], &open["reason_code"]),
            (&"refused".into(), &expected.0.into()),
            "{which}: {tenured:?}"
        );
        let calls = u32::from(which == "each open record");
        assert_eq!(
            opens.load(Ordering::Acquire),
            calls,
            "{which}: the accepted line alone takes a publisher call for the open record"
        );
        assert_eq!(rig.stops, drivers.get(), "{which}");
    }
}

#[test]
fn a_refused_writer_thread_ends_serving_at_its_first_turn_with_the_driver_stopped() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let _refused = Flag::set(&super::owner::WRITER_REFUSED);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "Exit::Fault", &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!(
        tenured.reason.as_deref(),
        Some("open record writer WouldBlock")
    );
    assert_eq!(record(&setup, "cell-open.1")["open"], "refused");
    assert_eq!((drivers.get(), rig.stops, rig.contained), (1, 1, 0));
    assert!(
        shard_record(&setup).checkpoint.is_none(),
        "serving ended ahead of any Publish"
    );
}

#[test]
fn a_writer_or_a_wire_that_fails_at_the_lane_s_start_starts_no_store_lane() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let lanes = Rc::new(Cell::new(0_u32));
    let ended = Rc::clone(&lanes);
    super::owner::LANE_ENDS.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || ended.set(ended.get() + 1)));
    });
    let writer = "open record writer WouldBlock";
    let wire = "the client's wire is refused";
    let both = format!("{writer}; Fault(\"{wire}\")");
    for (no_writer, no_wire, reason) in [
        (true, false, writer),
        (false, true, wire),
        (true, true, both.as_str()),
    ] {
        let setup = owner_setup();
        let (mut rig, drivers) = rig(&arena);
        let _writer = no_writer.then(|| Flag::set(&super::owner::WRITER_REFUSED));
        let _wire = no_wire.then(|| Flag::set(&super::owner::WIRE_REFUSED));
        super::owner::LANE_STARTS.set(0);
        let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
        assert_eq!(
            (
                tenured.open,
                tenured.code.as_str(),
                tenured.reason.as_deref(),
                &tenured.stopped
            ),
            (
                Opened::Refused,
                "Exit::Fault",
                Some(reason),
                &Stopped::Clean
            ),
            "{tenured:?}"
        );
        assert_eq!(
            (super::owner::LANE_STARTS.get(), lanes.get()),
            (0, 0),
            "{reason}: store lanes that started, and lanes that ended, behind the failed start"
        );
        assert_eq!(
            (drivers.get(), rig.stops, rig.contained),
            (1, 1, 0),
            "{reason}"
        );
        assert_eq!(record(&setup, "cell-open.1")["open"], "refused", "{reason}");
        assert!(shard_record(&setup).checkpoint.is_none(), "{reason}");
    }
    let setup = owner_setup();
    let (mut rig, _) = rig(&arena);
    super::owner::LANE_STARTS.set(0);
    let served = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    super::owner::LANE_ENDS.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(
        (served.open, super::owner::LANE_STARTS.get(), lanes.get()),
        (Opened::Cold, 1, 1),
        "premise: a tenure whose writer and wire start starts one store lane and ends it"
    );
}

#[test]
fn the_driver_goes_back_to_the_rig_ahead_of_the_store_lane_s_end() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let order = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (stops, ends) = (Rc::clone(&order), Rc::clone(&order));
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            stops.borrow_mut().push("stop");
        }
    }));
    super::owner::LANE_ENDS.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || ends.borrow_mut().push("lane")));
    });
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    super::owner::LANE_ENDS.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    assert_eq!(*order.borrow(), ["stop", "lane"]);
}

#[test]
fn a_stored_page_past_its_cap_or_a_record_of_other_pages_is_refused_sizing_pages_with_no_driver() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    assert_eq!(
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 1).open,
        Opened::Cold
    );
    let cap = shard_record(&setup).page_cap.get() as usize;
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client
        .read::<crate::failover::records::CoveragePage>(Key::Page(shard, 0))
        .unwrap();
    let long = crate::failover::records::CoveragePage {
        saturated: false,
        entries: vec![0; cap],
        ..read.value().clone()
    };
    assert!(long.encoded_len() > cap && long.encoded_len() <= crate::storage::store::ITEM_LIMIT);
    client.replace(&read, long).unwrap();
    drop(client);
    let tenured = refused_with_no_driver(&setup, Run::of(2), "sizing-pages");
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.contains("saturated false")),
        "{tenured:?}"
    );

    let setup = owner_setup();
    let past = u32::try_from(crate::storage::store::ITEM_LIMIT + 1).unwrap();
    seeded_for(&setup, |_| {}, true);
    let read = shard_read(&setup);
    let wide = ShardRecord {
        page_cap: past.try_into().unwrap(),
        ..*read.value()
    };
    let key = Key::Shard(wide.shard);
    let bytes = crate::failover::records::Record::encode(&wide);
    crate::soak::planted(&setup.lock, key, read.version(), bytes);
    let tenured = refused_with_no_driver(&setup, Run::of(1), "sizing-pages");
    assert!(
        (tenured.reason.as_deref())
            .is_some_and(|why| { why.contains(&past.to_string()) && why.contains("item limit") }),
        "{tenured:?}"
    );

    let setup = owner_setup();
    let two = |record: &mut ShardRecord| record.pages = std::num::NonZeroU16::new(2).unwrap();
    seeded_for(&setup, two, true);
    let tenured = refused_with_no_driver(&setup, Run::of(1), "sizing-pages");
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.contains("2 pages")),
        "{tenured:?}"
    );
}

#[test]
fn a_retired_volume_the_shard_record_still_names_ends_retired_ahead_of_the_sizing() {
    let setup = owner_setup();
    let retired = |shard: &mut ShardRecord, volume: &mut VolumeRecord| {
        shard.page_cap = std::num::NonZeroU32::new(64).unwrap();
        volume.state = VolumeState::Retired;
    };
    seeded_with(&setup, retired, (true, true));
    refused_with_no_driver(&setup, Run::of(1), "Exit::Retired");
}

/// A host the preparation sized no owner for runs no write of a fresh sequence. The preparation reads another
/// host as the owner and sizes none; between the tenure's two reads the records name this host owner, over a
/// page cap the sizing refuses for an owner. The incarnation's vetting step refuses the fresh role the second
/// read chose, ahead of its sequence, so nothing is persisted, enrolled or bumped: the tenure is coded `role`,
/// with no driver start, the store's records and the host-local record as the second read found them, and no
/// attempt in the shard record.
#[test]
fn a_host_the_records_name_owner_behind_the_preflight_s_role_read_is_refused_ahead_of_its_sequence()
{
    let one_tenure = crate::storage::page_coverage::page_len(PATTERN.invalidations as usize);
    let cap = std::num::NonZeroU32::new(one_tenure as u32).unwrap();
    let twin = owner_setup();
    seeded_for(&twin, |record| record.page_cap = cap, true);
    refused_with_no_driver(&twin, Run::of(1), "sizing-pages");
    let shard_file = |setup: &Setup| setup.state.join(crate::soak::STORE_DIR).join("shard-1");
    let (owned, host) = (
        std::fs::read(shard_file(&twin)).unwrap(),
        shard_record(&twin).owner,
    );

    let setup = owner_setup();
    let elsewhere = |record: &mut ShardRecord| {
        record.owner = Host::new(2).unwrap();
        record.page_cap = cap;
    };
    seeded_for(&setup, elsewhere, true);
    assert_ne!(shard_record(&setup).owner, host, "premise");
    let ours = shard_file(&setup);
    let rewrites = Rc::new(Cell::new(0_u32));
    let rewritten = Rc::clone(&rewrites);
    let found = Rc::new(std::cell::RefCell::new(BTreeMap::new()));
    let (finds, state) = (Rc::clone(&found), setup.state.clone());
    super::owner::PREPARED.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            std::fs::write(&ours, &owned).unwrap();
            rewritten.set(rewritten.get() + 1);
            *finds.borrow_mut() = store_in(&state);
        }));
    });
    let local = local_file(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    super::owner::PREPARED.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(
        rewrites.get(),
        1,
        "premise: the records named this host owner between the tenure's two role reads"
    );
    assert_eq!(
        (drivers.get(), rig.stops, rig.contained),
        (0, 0, 0),
        "driver starts, stops and containments over records the sizing refuses for an owner: {tenured:?}"
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "role", &Stopped::Clean),
        "{tenured:?}"
    );
    let record = shard_record(&setup);
    assert_eq!(
        (record.owner, record.attempts),
        (host, 0),
        "the fresh sequence is not run: no bump"
    );
    assert_eq!(
        store_records(&setup),
        *found.borrow(),
        "the store's records behind the second read"
    );
    assert_eq!(
        local_file(&setup),
        local,
        "the host-local record's file, which a persist installs anew"
    );
}

/// The vetting step holds the records of the incarnation's role read to the ones the sizing read. The
/// preparation sizes this host as an owner over records its checks pass, and the role is unchanged, so the role
/// passes. Where the shard record changes between the tenure's two reads to a page cap the sizing refuses, or the
/// volume record to another layout, or a
/// coverage page saturates there, or the page is gone from the store there, the step refuses ahead of the fresh
/// sequence: the tenure is coded `sizing`, by the page check's own code, or by the store's code for the page's
/// read, with no driver start, no attempt in the shard record, and the store's records and the host-local
/// record as the second read found them. A coverage page that saturates behind the incarnation's read, at the
/// connect, is the sequence's own to judge: the gated owner reads it no further, and the tenure opens.
#[test]
fn a_record_that_changes_under_an_unchanged_owner_role_is_refused_ahead_of_its_sequence() {
    let one_tenure = crate::storage::page_coverage::page_len(PATTERN.invalidations as usize);
    let cap = std::num::NonZeroU32::new(one_tenure as u32).unwrap();
    let twin = owner_setup();
    seeded_for(&twin, |record| record.page_cap = cap, true);
    refused_with_no_driver(&twin, Run::of(1), "sizing-pages");
    let store_file =
        |setup: &Setup, name: &str| setup.state.join(crate::soak::STORE_DIR).join(name);
    let (capped, host) = (
        std::fs::read(store_file(&twin, "shard-1")).unwrap(),
        shard_record(&twin).owner,
    );
    let twin = owner_setup();
    seeded_for(&twin, |_| {}, true);
    {
        let (mut client, (shard, ..)) = crate::soak::gated_client(&twin.lock).unwrap();
        let read = client
            .read::<crate::failover::records::CoveragePage>(Key::Page(shard, 0))
            .unwrap();
        let page = crate::failover::records::CoveragePage {
            saturated: true,
            ..read.value().clone()
        };
        client.replace(&read, page).unwrap();
    }
    let saturated = std::fs::read(store_file(&twin, "page-1-0")).unwrap();
    let twin = owner_setup();
    seeded_with(&twin, |_, volume| volume.layout.units += 1, (true, true));
    let bound = crate::failover::fresh::tests::local_record()
        .binding()
        .volume
        .clone();
    let volume_file = format!("volume-{bound}");
    let relaid = std::fs::read(store_file(&twin, &volume_file)).unwrap();

    let arena = shape().arena(TestPlatform::heap(4096));
    // Each row puts the bytes it names into the store's file between the tenure's two reads, or removes the
    // file where it names none. The store answers the read of a page it tracked and no longer holds as a
    // regression.
    let rows = [
        ("shard-1", Some(&capped), "sizing"),
        (volume_file.as_str(), Some(&relaid), "sizing"),
        ("page-1-0", Some(&saturated), "sizing-pages"),
        ("page-1-0", None, "StoreError::Regression"),
    ];
    for (name, bytes, code) in rows {
        let setup = owner_setup();
        seeded_for(&setup, |_| {}, true);
        let sized = shard_record(&setup);
        assert_eq!(
            (sized.owner, sized.attempts),
            (host, 0),
            "premise: this host is the owner at both reads, of a fresh sequence"
        );
        assert_ne!(
            sized.page_cap, cap,
            "premise: the sizing passes the first read's record"
        );
        let ours = store_file(&setup, name);
        let held = std::fs::read(&ours).unwrap();
        assert_ne!(Some(&held), bytes, "premise: {name}");
        let local = local_file(&setup);
        let found = Rc::new(std::cell::RefCell::new(None));
        let (finds, state, written) = (Rc::clone(&found), setup.state.clone(), bytes.cloned());
        super::owner::PREPARED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                match &written {
                    Some(written) => std::fs::write(&ours, written).unwrap(),
                    None => std::fs::remove_file(&ours).unwrap(),
                }
                let twice = finds.borrow_mut().replace(store_in(&state));
                assert!(twice.is_none(), "the tenure prepares once");
            }));
        });
        let (mut rig, drivers) = rig(&arena);
        let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
        super::owner::PREPARED.with(|hook| drop(hook.borrow_mut().take()));
        let found = (found.take()).expect("premise: the record changed between the two reads");
        assert_eq!(
            (drivers.get(), rig.stops, rig.contained),
            (0, 0, 0),
            "{name}: driver starts, stops and containments over a record the sizing never read: {tenured:?}"
        );
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, code, &Stopped::Clean),
            "{name}: {tenured:?}"
        );
        let record = shard_record(&setup);
        assert_eq!(
            (record.owner, record.attempts),
            (host, 0),
            "{name}: the fresh sequence is not run: no bump"
        );
        assert_eq!(
            store_records(&setup),
            found,
            "{name}: the store's records behind the second read, the volume record's enrollment among them"
        );
        assert_eq!(
            local_file(&setup),
            local,
            "{name}: the host-local record's file, which a persist installs anew"
        );
    }

    // A record that changes behind the incarnation's read: the records stand as the sizing read them there, and
    // a coverage page saturates at the connect. No check of the gated owner reads it, and the tenure opens.
    let setup = owner_setup();
    seeded_for(&setup, |_| {}, true);
    let ours = store_file(&setup, "page-1-0");
    let mut doubled = Doubled {
        at_connect: Some(Box::new(move || std::fs::write(&ours, &saturated).unwrap())),
        ..Doubled::new()
    };
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (1, 1, 0));
}

/// The vetting step reads the coverage page through the client its tenure's sequence goes on through, so the
/// version that read returned is that client's floor for the page. Between the tenure's two reads the page stands
/// one version on, inside its cap, and from the driver's start the store answers the earlier page again. The
/// tenure's client answers the earlier page as a regression, where a client that never read the later one
/// would take it.
#[test]
fn a_page_the_store_rolls_back_behind_the_vetting_step_s_read_is_a_regression_to_the_tenure_s_client()
 {
    use crate::failover::records::CoveragePage;
    let page_file = |setup: &Setup| setup.state.join(crate::soak::STORE_DIR).join("page-1-0");
    let twin = owner_setup();
    seeded_for(&twin, |_| {}, true);
    {
        let (mut client, (shard, ..)) = crate::soak::gated_client(&twin.lock).unwrap();
        let read = client.read::<CoveragePage>(Key::Page(shard, 0)).unwrap();
        let same = read.value().clone();
        client.replace(&read, same).unwrap();
    }
    let later = std::fs::read(page_file(&twin)).unwrap();
    let setup = owner_setup();
    seeded_for(&setup, |_| {}, true);
    let ours = page_file(&setup);
    let earlier = std::fs::read(&ours).unwrap();
    assert_ne!(
        earlier, later,
        "premise: the twin's page stands one version on"
    );
    let raised = ours.clone();
    super::owner::PREPARED.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || std::fs::write(&raised, &later).unwrap()));
    });
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let drivers = Rc::new(Cell::new(0));
    let counted = Rc::clone(&drivers);
    rig.watch = Some(Box::new(move |control| {
        if control.is_some() {
            counted.set(counted.get() + 1);
            std::fs::write(&ours, &earlier).unwrap();
        }
    }));
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    super::owner::PREPARED.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(
        (drivers.get(), rig.stops, rig.contained),
        (1, 1, 0),
        "premise: the page went back at the driver's start: {tenured:?}"
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "Exit::Rerun Unactivated"),
        "{tenured:?}"
    );
    let reason = tenured.reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains("check: Fence") && reason.contains("store: Some(Regression)"),
        "the sequence's fence read the earlier page as a regression: {tenured:?}"
    );
}

/// The gated owner opens its store once, for the client its incarnation runs through, and no check of it opens
/// the store again. Where the store's directory is gone from the connect on, the tenure makes none in its place.
#[test]
fn a_store_directory_that_is_gone_at_the_connect_is_not_made_again() {
    let setup = owner_setup();
    seeded_for(&setup, |_| {}, true);
    let gone = setup.state.join(crate::soak::STORE_DIR);
    let mut doubled = Doubled {
        at_connect: Some(Box::new(move || std::fs::remove_dir_all(&gone).unwrap())),
        ..Doubled::new()
    };
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert!(
        no_store(&setup),
        "the tenure made no store in the place of the one that is gone: {tenured:?}"
    );
    assert_eq!(
        (tenured.open, drivers.get(), rig.stops),
        (Opened::Refused, 1, 1),
        "the sequence ends on its own reads of a store that is gone, with its driver stopped: {tenured:?}"
    );
}

/// The vetting step reads the store its tenure's client holds, and follows no directory that takes the store's
/// name. Between the tenure's two reads the store's directory is moved aside, a copy of it takes its name, and
/// the coverage page of the directory the client holds saturates. The step reads that page: the tenure is coded
/// by the page check, with no driver start, where a check that opened the store by its name would read the copy
/// and pass.
#[test]
fn a_store_directory_replaced_under_the_owner_is_not_the_one_the_vetting_step_reads() {
    use crate::failover::records::CoveragePage;
    use std::os::unix::fs::DirBuilderExt;
    let twin = owner_setup();
    seeded_for(&twin, |_| {}, true);
    {
        let (mut client, (shard, ..)) = crate::soak::gated_client(&twin.lock).unwrap();
        let read = client.read::<CoveragePage>(Key::Page(shard, 0)).unwrap();
        let page = CoveragePage {
            saturated: true,
            ..read.value().clone()
        };
        client.replace(&read, page).unwrap();
    }
    let saturated =
        std::fs::read(twin.state.join(crate::soak::STORE_DIR).join("page-1-0")).unwrap();
    let setup = owner_setup();
    seeded_for(&setup, |_| {}, true);
    let named = setup.state.join(crate::soak::STORE_DIR);
    let aside = setup.state.join("store-aside");
    let replaced = Rc::new(Cell::new(false));
    let (done, held) = (Rc::clone(&replaced), aside.clone());
    super::owner::PREPARED.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            std::fs::rename(&named, &held).unwrap();
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&named)
                .unwrap();
            for entry in std::fs::read_dir(&held).unwrap() {
                let name = entry.unwrap().file_name();
                std::fs::copy(held.join(&name), named.join(&name)).unwrap();
            }
            std::fs::write(held.join("page-1-0"), &saturated).unwrap();
            done.set(true);
        }));
    });
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    super::owner::PREPARED.with(|hook| drop(hook.borrow_mut().take()));
    assert!(
        replaced.get(),
        "premise: the directory was replaced between the two reads"
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "sizing-pages", &Stopped::Clean),
        "{tenured:?}"
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    std::fs::remove_dir_all(&aside).unwrap();
}

#[test]
fn a_failed_record_write_keeps_its_reason_beside_another_serving_exit_and_beside_a_failed_clock() {
    use crate::host::{Exit, Rerun};
    let write = || Some(Err("open record Other".to_owned()));
    let lost = super::owner::refusal(write(), &Exit::Rerun(Rerun::ControllerEvent));
    let expected = "open record Other; Rerun(ControllerEvent)";
    assert_eq!(lost, ("Exit::Fault".to_owned(), Some(expected.to_owned())));
    let alone = (
        "Exit::Fault".to_owned(),
        Some("open record Other".to_owned()),
    );
    assert_eq!(super::owner::refusal(write(), &Exit::Stopped), alone);
    let own = Exit::Fault("open record Other".to_owned());
    assert_eq!(super::owner::refusal(write(), &own), alone);
    let served = super::owner::refusal(Some(Ok(())), &Exit::Retired);
    assert_eq!(served, ("Exit::Retired".to_owned(), None));
    let why = || "open record Other".to_owned();
    let unwound = Exit::Rerun(Rerun::Unwound);
    assert_eq!(super::owner::turned(Some(unwound.clone()), why()), unwound);
    assert_eq!(super::owner::turned(None, why()), Exit::Fault(why()));

    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let failing = AtomicBool::new(false);
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        let refused = String::from_utf8_lossy(bytes).contains("\"refused\"");
        if name.starts_with("cell-open.") && !refused {
            failing.store(true, Ordering::Release);
            return Err(io::Error::other("ahead of the rename"));
        }
        put(dir, name, bytes, form)
    };
    let ticks = || {
        (!failing.load(Ordering::Acquire))
            .then(boot_ticks)
            .flatten()
    };
    let run = Run {
        ticks_ns: &ticks,
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "clock"),
        "{tenured:?}"
    );
    assert_eq!(
        tenured.reason.as_deref(),
        Some("Exit::Fault; open record Other")
    );
    assert_eq!(record(&setup, "cell-open.1")["reason_code"], "clock");
}

#[test]
fn the_store_s_snapshot_reads_an_absent_store_empty_and_fails_on_any_other_entry() {
    let setup = owner_setup();
    assert!(store_records(&setup).is_empty());
    let store = setup.state.join(crate::soak::STORE_DIR);
    let elsewhere = crate::scratch::own_dir(&setup.state, "elsewhere", 0o700);
    let entries: [(&str, &dyn Fn()); 3] = [
        ("a file", &|| {
            drop(std::fs::File::create_new(&store).unwrap())
        }),
        ("a dangling link", &|| {
            std::os::unix::fs::symlink(setup.state.join("no-store"), &store).unwrap();
        }),
        ("a link to a directory", &|| {
            std::os::unix::fs::symlink(&elsewhere, &store).unwrap();
        }),
    ];
    for (what, put) in entries {
        put();
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store_records(&setup)));
        assert!(read.is_err(), "{what} at the store's name read as {read:?}");
        std::fs::remove_file(&store).unwrap();
    }
}

#[test]
fn a_failed_reading_is_latched_so_a_clock_that_reads_again_gives_no_measured_time() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut sim, _) = rig(&arena);
    let rig = std::cell::RefCell::new(&mut sim);
    let platform = TestPlatform::heap(4096);
    let reads = Cell::new(0_u32);
    let ticks = || {
        reads.set(reads.get() + 1);
        (reads.get() != 2).then_some(5_000_000 + u64::from(reads.get()))
    };
    let stop = AtomicBool::new(false);
    let patience = 10_000_000;
    let turns = super::owner::Turns::new(&rig, &platform, &ticks, patience, &stop);
    assert_eq!(turns.read(), Some(5_000));
    assert_eq!(turns.read(), None);
    assert_eq!(turns.read(), None, "a reading behind the failed one");
    assert_eq!(reads.get(), 2, "the source is read no further");
    assert!(turns.failed() && stop.load(Ordering::Acquire));
    assert_eq!(turns.now(), 5_000 + 3 * (patience + 1));
}

#[test]
fn a_driver_that_issues_as_another_pair_at_the_connect_is_refused_pair_with_no_driver() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let mut shifting = Shifting {
        doubled: Doubled::new(),
        later: Doubled::new().limits,
        reads: Cell::new(0),
        later_pair: Some(gate_fixture::foreign()),
        issues: Cell::new(0),
    };
    let tenured = tenured_by(&mut rig, &mut shifting, &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "pair", &Stopped::Clean),
        "{tenured:?}"
    );
    assert!(
        shifting.issues.get() >= 2,
        "the connect read the pair again"
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    let start = record(&setup, "cell-gated.1");
    assert_eq!(start["seeded"].as_array().map(Vec::len), Some(3), "{start}");
}

#[test]
fn a_marker_or_a_stored_page_that_cannot_be_read_refuses_with_its_code_and_no_driver() {
    let setup = owner_setup();
    let marker = setup.state.join("soak-store.retiring");
    std::fs::create_dir(&marker).unwrap();
    let tenured = refused_with_no_driver(&setup, Run::of(1), "store");
    assert!(tenured.reason.is_some(), "{tenured:?}");
    std::fs::remove_dir(&marker).unwrap();

    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    assert_eq!(
        tenure_of(&mut rig, &mut Doubled::new(), &setup, 2).open,
        Opened::Cold
    );
    let store = setup.state.join(crate::soak::STORE_DIR);
    let page = (store_records(&setup).into_keys())
        .find(|name| name.starts_with("page-"))
        .expect("the coverage page's file");
    std::fs::write(store.join(&page), b"no page").unwrap();
    let before = store_records(&setup);
    let (mut rig, drivers) = self::rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 3);
    assert_eq!(tenured.open, Opened::Refused, "{tenured:?}");
    assert!(tenured.code.starts_with("StoreError::"), "{tenured:?}");
    assert_eq!(store_records(&setup), before);
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
}

#[test]
fn a_rig_that_records_an_unproven_stop_is_refused_ahead_of_every_store_write_and_driver() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let marked = || Doubled {
        unstopped: Unstopped::Marked,
        ..Doubled::new()
    };
    let unproven = Stopped::Unproven("rig-unstopped".to_owned());
    let setup = owner_setup();
    let (mut rig, drivers) = rig(&arena);
    let tenured = tenured_by(&mut rig, &mut marked(), &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "rig-unstopped", &unproven),
        "{tenured:?}"
    );
    assert!(no_store(&setup) && absent(&setup.state.join("cell-gated.1")));
    assert_eq!(
        record(&setup, "cell-open.1")["reason_code"],
        "rig-unstopped"
    );
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));

    let setup = owner_setup();
    seeded_for(&setup, |_| {}, true);
    let before = store_records(&setup);
    let (mut rig, drivers) = self::rig(&arena);
    let tenured = tenured_by(&mut rig, &mut marked(), &setup, Run::of(1));
    assert_eq!(
        (tenured.open, &tenured.stopped),
        (Opened::Refused, &unproven)
    );
    assert_eq!(store_records(&setup), before);
    assert_eq!(shard_record(&setup).attempts, 0);
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
}

struct Bursting;

impl Drop for Bursting {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            panic!("the payload's drop panics");
        }
    }
}

#[test]
fn a_publisher_s_panic_whose_payload_panics_at_its_drop_returns_a_refused_tenure() {
    let arena = shape().arena(TestPlatform::heap(4096));
    for (first_publish, code, stops) in [(false, "record", 0), (true, "Exit::Fault", 1)] {
        let setup = owner_setup();
        let (mut rig, _) = rig(&arena);
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if name.starts_with("cell-gated.") && names_a_publish(name, bytes) == first_publish {
                std::panic::panic_any(Bursting);
            }
            put(dir, name, bytes, form)
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        assert_eq!(
            (tenured.open, tenured.code.as_str(), rig.stops),
            (Opened::Refused, code, stops),
            "{tenured:?}"
        );
        assert!(tenured.start_unsettled, "{tenured:?}");
    }
}

#[test]
fn a_held_maintenance_buffer_is_refused_bounds_ahead_of_every_store_write() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let held = arena.pools().acquire(PoolKind::Maintenance).unwrap();
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "bounds"),
        "{tenured:?}"
    );
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.contains("free maintenance buffers")),
        "{tenured:?}"
    );
    assert!(no_store(&setup) && absent(&setup.state.join("cell-gated.1")));
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    drop(held);
    let corrected = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
    assert_eq!(
        (corrected.open, corrected.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{corrected:?}"
    );
}

#[test]
fn a_carried_shard_record_of_another_reach_is_refused_ahead_of_the_sequence() {
    use crate::failover::records::Reach;
    for reach in [Reach::Attached, Reach::Instance] {
        let setup = owner_setup();
        seeded_for(&setup, |record| record.reach = reach, true);
        let local = setup.state.join(crate::bind::AUTHORITY_NAME);
        let before = std::fs::read(&local).unwrap();
        let code = format!("Exit::Refused SingleReach(Reach({reach:?}))");
        refused_with_no_driver(&setup, Run::of(1), &code);
        assert_eq!(shard_record(&setup).attempts, 0, "{reach:?}");
        assert_eq!(std::fs::read(&local).unwrap(), before, "{reach:?}");
    }
}

struct Replanned<'a> {
    sim: Sim<'a>,
    later_depth: u16,
    plans: Cell<u32>,
}

impl<'a> crate::storage::warm_cycle::Rig<'a> for Replanned<'a> {
    type Disk = Capped<SimDisk>;

    const PATIENCE: crate::storage::warm_cycle::Patience =
        <Sim<'a> as crate::storage::warm_cycle::Rig<'a>>::PATIENCE;

    fn attach<'s>(
        &mut self,
        storage: &'s crate::storage::Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> crate::storage::warm_cycle::RigVolume<'s, 'a, Self::Disk> {
        crate::storage::warm_cycle::Rig::attach(&mut self.sim, storage, authority)
    }

    fn step(
        &mut self,
        volume: &mut crate::storage::warm_cycle::RigVolume<'_, 'a, Self::Disk>,
        out: &mut Vec<crate::storage::ReadEvent<'a>>,
    ) {
        crate::storage::warm_cycle::Rig::step(&mut self.sim, volume, out);
    }

    fn fault(
        &mut self,
        volume: crate::storage::warm_cycle::RigVolume<'_, 'a, Self::Disk>,
        captured: crate::storage::warm_cycle::Captured,
    ) {
        crate::storage::warm_cycle::Rig::fault(&mut self.sim, volume, captured);
    }

    fn close(&mut self, volume: crate::storage::warm_cycle::RigVolume<'_, 'a, Self::Disk>) {
        crate::storage::warm_cycle::Rig::close(&mut self.sim, volume);
    }
}

impl<'a> CellRig<'a> for Replanned<'a> {
    fn arena(&self) -> &'a BufferArena<TestPlatform> {
        self.sim.arena()
    }

    fn serial(&self) -> &str {
        self.sim.serial()
    }

    fn cap(&self) -> u64 {
        self.sim.cap()
    }

    fn scope(&self) -> (&str, u64) {
        self.sim.scope()
    }

    fn planner(&self) -> super::super::cell::shape::Planner {
        let mut planner = self.sim.planner();
        if self.plans.replace(self.plans.get() + 1) > 0 {
            planner.table_depth = self.later_depth;
        }
        planner
    }

    fn authority(&mut self) -> Result<ServingAuthority, Refused> {
        self.sim.authority()
    }

    fn records(&mut self) -> Option<&mut super::super::cell::binding::Records> {
        self.sim.records()
    }

    fn try_attach<'s>(
        &mut self,
        storage: &'s crate::storage::Storage<TestPlatform>,
        authority: ServingAuthority,
    ) -> Result<crate::storage::warm_cycle::RigVolume<'s, 'a, Self::Disk>, Refused> {
        self.sim.try_attach(storage, authority)
    }

    fn driver(&mut self) -> Result<Self::Disk, Refused> {
        self.sim.driver()
    }

    fn device_dir(&self) -> Result<super::super::cell::owner::AdmittedDevice<'_>, Refused> {
        self.sim.device_dir()
    }

    fn service(&mut self) {
        self.sim.service();
    }

    fn stop_driver(&mut self, disk: Self::Disk) -> Result<(), super::super::cell::owner::Cut> {
        self.sim.stop_driver(disk)
    }

    fn contain<T>(&mut self, held: T) {
        self.sim.contain(held);
    }
}

impl<'a> Inside<'a, Replanned<'a>> for Doubled {
    type Inner = Reserving;

    fn limits(&self) -> ReservationLimits {
        Inside::<Sim<'a>>::limits(self)
    }

    fn issued(&self, rig: &Replanned<'a>, caller: Pair) -> Pair {
        Inside::<Sim<'a>>::issued(self, &rig.sim, caller)
    }

    fn gated(&mut self, rig: &mut Replanned<'a>) -> Result<Capped<SimDisk>, Refused> {
        Inside::<Sim<'a>>::gated(self, &mut rig.sim)
    }

    fn fresh(
        &mut self,
        rig: &mut Replanned<'a>,
        _: &FreshRecords<'_>,
        _: Admitting,
        _: &Stored,
    ) -> Result<(Capped<SimDisk>, Attacher), Refused> {
        self.gated(rig).map(|disk| (disk, Attacher::Rig))
    }

    fn binds(&self, rig: &Replanned<'a>, local: &FreshRecords<'_>) -> Result<(), String> {
        Inside::<Sim<'a>>::binds(self, &rig.sim, local)
    }

    fn unproven(&self, rig: &Replanned<'a>) -> bool {
        Inside::<Sim<'a>>::unproven(self, &rig.sim)
    }

    fn wrap(&mut self, capped: Capped<SimDisk>, pair: Pair) -> Capped<Reserving> {
        Inside::<Sim<'a>>::wrap(self, capped, pair)
    }

    fn unwrap(&mut self, disk: Capped<Reserving>) -> Capped<SimDisk> {
        Inside::<Sim<'a>>::unwrap(self, disk)
    }
}

#[test]
fn the_planner_the_preflight_checked_is_the_planner_the_tenure_attaches_under() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (sim, drivers) = rig(&arena);
    let mut rig = Replanned {
        sim,
        later_depth: 7,
        plans: Cell::new(0),
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(1));
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{tenured:?}"
    );
    assert_eq!((rig.plans.get(), drivers.get(), rig.sim.stops), (1, 1, 1));
}

pub(super) fn arena_of(
    (read, read_len): (u32, u32),
    (receive, receive_len): (u32, u32),
    maintenance: u32,
) -> BufferArena<TestPlatform> {
    use crate::storage::device::{BufferConfig, PoolSpec};
    let bytes = shape().values().buffer_bytes;
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let pools = [
        pool(PoolKind::ReadResponse, read, read_len),
        pool(PoolKind::ReceiveWrite, receive, receive_len),
        pool(PoolKind::Maintenance, maintenance, bytes),
        pool(PoolKind::Reservation, 2, IO_UNIT as u32),
    ];
    let held: Vec<PoolSpec> = (pools.into_iter()).filter(|spec| spec.count > 0).collect();
    let config = BufferConfig {
        hugepage: crate::storage::os::HugepageSize::TwoMiB,
        nodes: crate::storage::placement::NodeMask::from_nodes(&[0]).unwrap(),
        pools: &held,
    };
    let validated = config.validate().unwrap();
    BufferArena::initialize(
        &validated,
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
    )
    .unwrap()
}

#[test]
fn an_arena_the_attach_would_refuse_for_a_storage_pool_is_refused_bounds_ahead_of_the_store() {
    let sized = sizing::sized(&widened(&shape()), PATTERN, &BOUNDS).unwrap();
    let storage = sizing::storage(&widened(&shape()), PATTERN, &sized.layout).unwrap();
    let (fills, chunk) = (storage.fill_records as u32, storage.record.chunk_len());
    let bytes = shape().values().buffer_bytes;
    assert!(bytes.is_multiple_of(chunk) && chunk > IO_UNIT as u32);
    let absent_pools = [
        (((0, bytes), (16, bytes), 1), "no ReadResponse pool"),
        (((8, bytes), (0, bytes), 1), "no ReceiveWrite pool"),
        (((8, bytes), (16, bytes), 0), "no Maintenance pool"),
    ];
    for ((read, receive, maintenance), names) in absent_pools {
        let setup = owner_setup();
        let arena = arena_of(read, receive, maintenance);
        let (mut rig, drivers) = rig(&arena);
        let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "bounds"),
            "{names}: {tenured:?}"
        );
        assert!(
            (tenured.reason.as_deref()).is_some_and(|why| why.contains(names)),
            "{names}: {tenured:?}"
        );
        assert!(no_store(&setup) && absent(&setup.state.join("cell-gated.1")));
        assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    }

    let short_pools = [
        (
            ((8, bytes), (fills, bytes), 1),
            "receive-write buffers fall below",
        ),
        (
            ((8, bytes), (16, IO_UNIT as u32), 1),
            "no whole record chunks",
        ),
        (
            ((8, IO_UNIT as u32), (16, bytes), 1),
            "read-response buffers",
        ),
    ];
    for ((read, receive, maintenance), names) in short_pools {
        let arena = arena_of(read, receive, maintenance);
        let setup = owner_setup();
        let (mut rig, drivers) = rig(&arena);
        let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "bounds"),
            "{names}: {tenured:?}"
        );
        assert!(
            (tenured.reason.as_deref()).is_some_and(|why| why.contains(names)),
            "{names}: {tenured:?}"
        );
        assert!(store_records(&setup).is_empty(), "{names}");
        assert_eq!(
            record(&setup, "cell-gated.1")["seeded"],
            serde_json::json!([]),
            "{names}"
        );
        assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));

        let setup = owner_setup();
        seeded_for(&setup, |_| {}, true);
        let before = store_records(&setup);
        let (mut rig, drivers) = self::rig(&arena);
        let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
        assert_eq!(tenured.code, "bounds", "{names}: {tenured:?}");
        assert_eq!(store_records(&setup), before, "{names}");
        assert_eq!(shard_record(&setup).attempts, 0, "{names}");
        assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    }

    let setup = owner_setup();
    let arena = arena_of((8, bytes), (fills + 1, bytes), 1);
    let (mut rig, _) = rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "one receive-write buffer above the fills: {tenured:?}"
    );
}

#[test]
fn a_clock_that_panics_reads_as_a_failed_clock_with_the_driver_stopped_or_contained() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let setup = owner_setup();
    let (mut rig, drivers) = rig(&arena);
    let run = Run {
        ticks_ns: &|| panic!("the clock fails at its first reading"),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (tenured.open, tenured.code.as_str(), &tenured.stopped),
        (Opened::Refused, "clock", &Stopped::Clean),
        "{tenured:?}"
    );
    assert!(no_store(&setup));
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));

    // A failure at the first, second or ninth reading behind the driver's start must refuse the open. A failure at
    // the 65th reading may come ahead of the open's submission or behind it.
    for (behind, strict) in [(0_u32, true), (1, true), (8, true), (64, false)] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let started = Rc::new(Cell::new(false));
        let seen = Rc::clone(&started);
        rig.watch = Some(Box::new(move |control| {
            if control.is_some() {
                seen.set(true);
            }
        }));
        let reads = Cell::new(0_u32);
        let ticks = || {
            if started.get() && reads.replace(reads.get() + 1) >= behind {
                panic!("the clock fails behind the driver's start");
            }
            boot_ticks()
        };
        let run = Run {
            ticks_ns: &ticks,
            stops_at_open: false,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let submitted = clock_ended(&setup, &rig, &tenured, &format!("behind {behind}"));
        assert!(
            !(strict && submitted),
            "{behind}: the open was submitted ahead of the failure: {tenured:?}"
        );
    }

    let setup = owner_setup();
    let (mut rig, _) = self::rig(&arena);
    let accepted = Cell::new(false);
    let ticks = || {
        if accepted.get() {
            panic!("the clock fails behind the accepted open");
        }
        boot_ticks()
    };
    let run = Run {
        opened: &|_| accepted.set(true),
        ticks_ns: &ticks,
        stops_at_open: false,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert!(
        clock_ended(&setup, &rig, &tenured, "behind the accepted open"),
        "{tenured:?}"
    );
    if rig.stops == 1 {
        assert_eq!(tenured.stopped, undrained(), "{tenured:?}");
    }
}

#[test]
fn a_start_record_whose_staging_entry_is_gone_again_takes_its_next_publish() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let staging = setup.state.join("cell-gated.1.tmp");
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            std::fs::remove_file(&staging).unwrap();
        }
    }));
    let calls = AtomicU32::new(0);
    let returned = std::sync::OnceLock::new();
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) && calls.fetch_add(1, Ordering::AcqRel) == 0 {
            let published = staged(Staged::SyncError, dir, name, bytes);
            returned.get_or_init(|| Returned::of(&published));
            return published;
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    let returned = returned.get();
    assert!(
        matches!(returned, Some(Returned::Failed(_, Some(libc::EIO)))),
        "the injected publish returned {returned:?}: {tenured:?}"
    );
    assert_eq!(
        (tenured.open, tenured.record, tenured.start_unsettled),
        (Opened::Refused, Recorded::Written, false),
        "{tenured:?}"
    );
    assert_eq!(calls.load(Ordering::Acquire), 2, "{tenured:?}");
    let start = state::read(&setup.state, "cell-gated.1").unwrap().unwrap();
    assert!(names_a_publish("cell-gated.1", start.as_bytes()), "{start}");
    assert_eq!(record(&setup, "cell-open.1")["open"], "refused");

    let setup = owner_setup();
    let path = setup.state.as_path();
    let mut rig = Sim::new(&arena, shape().bytes);
    let held = Arc::new(std::sync::OnceLock::new());
    let removed = Arc::clone(&held);
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            let staging: &std::path::PathBuf = removed.get().expect("the held staging entry");
            std::fs::remove_file(staging).unwrap();
        }
    }));
    let own = b"the row's own staging entry\n";
    let calls = AtomicU32::new(0);
    let (stand_in, returned) = (std::sync::OnceLock::new(), std::sync::OnceLock::new());
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        if names_a_publish(name, bytes) && calls.fetch_add(1, Ordering::AcqRel) == 0 {
            stand_in.get_or_init(|| {
                let stand_in = StandIn::new(path);
                held.get_or_init(|| stand_in.held.join("cell-gated.1.tmp"));
                let mut staging = std::fs::File::create_new(path.join("cell-gated.1.tmp")).unwrap();
                io::Write::write_all(&mut staging, own).unwrap();
                stand_in
            });
            let published = staged(Staged::SyncError, dir, name, bytes);
            returned.get_or_init(|| Returned::of(&published));
            return published;
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    let returned = returned.get();
    assert!(
        matches!(returned, Some(Returned::Failed(_, Some(libc::EIO)))),
        "the injected publish returned {returned:?}: {tenured:?}"
    );
    assert_eq!(
        (tenured.open, tenured.record, tenured.start_unsettled),
        (Opened::Refused, Recorded::Written, false),
        "{tenured:?}"
    );
    let stand_in = stand_in.get().expect("the stand-in at the start record");
    assert!(stand_in.holds(&setup.lock));
    let start = state::read(&stand_in.held, "cell-gated.1")
        .unwrap()
        .unwrap();
    assert!(names_a_publish("cell-gated.1", start.as_bytes()), "{start}");
    assert_eq!(record_in(&stand_in.held, "cell-open.1")["open"], "refused");
    let staging = stand_in.held.join("cell-gated.1.tmp");
    assert!(absent(&staging), "the held staging entry: {tenured:?}");
    let kept = state::read_bounded(path, "cell-gated.1.tmp", own.len()).unwrap();
    assert_eq!(
        kept.as_deref(),
        Some(&own[..]),
        "the row's own staging entry"
    );
    assert_eq!(stand_in.names(), ["cell-gated.1.tmp"]);
    assert_eq!(calls.load(Ordering::Acquire), 2, "{tenured:?}");
}

#[test]
fn a_held_reservation_buffer_is_refused_bounds_by_the_arena_s_free_count() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let held = arena.pools().acquire(PoolKind::Reservation).unwrap();
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "bounds"),
        "{tenured:?}"
    );
    assert!(
        (tenured.reason.as_deref()).is_some_and(|why| why.contains("1 free reservation buffers")),
        "{tenured:?}"
    );
    assert!(no_store(&setup));
    assert_eq!((drivers.get(), rig.stops, rig.contained), (0, 0, 0));
    drop(held);
}

#[test]
fn a_writer_that_panics_outside_its_publisher_ends_the_tenure_refused_with_one_stop() {
    for arrives in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape().bytes);
        let planted = Planted::default();
        let mut at_stop = arrives.then(|| arrival(&setup.state, OTHER, &planted));
        rig.watch = Some(Box::new(move |control| {
            if control.is_none()
                && let Some(arrive) = at_stop.take()
            {
                arrive();
            }
        }));
        let opens = AtomicU32::new(0);
        let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
            if !name.starts_with("cell-open.") || opens.fetch_add(1, Ordering::AcqRel) > 0 {
                return put(dir, name, bytes, form);
            }
            let published = put(dir, name, bytes, form);
            let taking = || panic!("the removal of the accepted line panics ahead of its take");
            state::TAKING.set(Some(Box::new(taking)));
            published.and(Err(io::Error::other("behind the rename")))
        };
        let run = Run {
            publish: &publish,
            ..Run::of(1)
        };
        let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        let label = format!("another writer's entry arrives {arrives}: {tenured:?}");
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "Exit::Fault"),
            "{label}"
        );
        assert_eq!(
            tenured.reason.as_deref(),
            Some("open record writer panicked"),
            "{label}"
        );
        assert_eq!(
            opens.load(Ordering::Acquire),
            1,
            "{label}: one publisher call for the open record"
        );
        let path = setup.state.join("cell-open.1");
        match arrives {
            false => {
                assert_eq!(tenured.record, Recorded::Written, "{label}");
                assert_eq!(record(&setup, "cell-open.1")["open"], "refused", "{label}");
            }
            true => {
                assert_eq!(std::fs::read(&path).unwrap(), OTHER, "{label}");
                let planted = (planted.lock().unwrap()).expect("the premise: the file was planted");
                assert_eq!(identity(&path), planted, "{label}: the entry by its inode");
                assert_eq!(tenured.record, Recorded::Unresolved, "{label}");
            }
        }
        assert_eq!(rig.stops, 1, "{label}");
    }
}

#[test]
fn a_report_that_fills_its_buffer_and_a_page_cap_at_the_item_limit_are_admitted() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let setup = owner_setup();
    let (mut rig, _) = rig(&arena);
    let full = ReservationLimits::new(62, 2, 1_000_000, 1_000_000).unwrap();
    assert_eq!(full.report_bytes(), IO_UNIT as u32);
    let mut doubled = Doubled {
        limits: full,
        ..Doubled::new()
    };
    let tenured = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{tenured:?}"
    );

    let setup = owner_setup();
    let limit = u32::try_from(crate::storage::store::ITEM_LIMIT).unwrap();
    seeded_for(
        &setup,
        |record| record.page_cap = limit.try_into().unwrap(),
        true,
    );
    let (mut rig, _) = self::rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{tenured:?}"
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Suffix {
    Recorded,
    Certified,
    Unreadable,
}

fn certified_to_its_end(setup: &Setup) -> crate::storage::store::Read<ShardRecord> {
    use crate::failover::records::{Ancestry, Suffix};
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let [last] = read.value().ancestry.as_slice() else {
        panic!("the record names one suffix: {:?}", read.value());
    };
    assert!(
        last.certified < last.end,
        "premise: the tenure left blocks above its certified end: {last:?}"
    );
    let certified = Suffix {
        certified: last.end,
        ..*last
    };
    let next = ShardRecord {
        ancestry: Ancestry::new(&[certified]).unwrap(),
        ..*read.value()
    };
    client.replace(&read, next).unwrap()
}

fn a_warm_tenure_over_a_certified_suffix(suffix: Suffix) -> (Tenured, [ShardRecord; 2], Tenured) {
    let OverSuffix {
        refusing,
        named,
        behind,
        successor,
        ..
    } = a_tenure_over_a_suffix(suffix, None);
    let written = behind.version().get() - named.version().get();
    match suffix {
        Suffix::Certified => assert_eq!(
            written, 2,
            "{suffix:?}: the refusing tenure committed two writes of the shard record, its bump and its one clear"
        ),
        Suffix::Unreadable => assert_eq!(
            written, 1,
            "{suffix:?}: the held tenure committed one write of the shard record, its bump"
        ),
        Suffix::Recorded => {}
    }
    (refusing, [*named.value(), *behind.value()], successor)
}

/// All three tenures share one rig and store. `refusing` encounters the first tenure's suffix; `successor` follows `refusing`.
struct OverSuffix {
    refusing: Tenured,
    named: crate::storage::store::Read<ShardRecord>,
    behind: crate::storage::store::Read<ShardRecord>,
    successor: Tenured,
    /// `stops` counts driver stops during `refusing`.
    stops: u32,
    /// `exit` records the gated owner's exit when `refusing` ends bring-up before serving.
    exit: Option<crate::host::Exit>,
    setup: Setup,
}

fn a_tenure_over_a_suffix(suffix: Suffix, fault: Option<crate::soak::Fault>) -> OverSuffix {
    use crate::failover::report::Phase;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _drivers) = rig(&arena);
    let mut doubled = Doubled::new();
    let fresh = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(
        (fresh.open, fresh.code.as_str()),
        (Opened::Cold, "opened fresh")
    );
    let named = match suffix {
        Suffix::Recorded | Suffix::Unreadable => shard_read(&setup),
        Suffix::Certified => certified_to_its_end(&setup),
    };
    assert!(
        named.value().checkpoint.is_some(),
        "premise: {:?}",
        named.value()
    );
    if suffix == Suffix::Unreadable {
        let failed = crate::storage::DeviceStatus::Nvme(0x02 << 1);
        rig.fault = Some(crate::storage::device::sim::Fault::Status(failed));
    }
    if let Some(fault) = fault {
        super::owner::UNBROUGHT.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || crate::soak::FAULT.set(Some(fault))));
        });
    }
    let stops_before = rig.stops;
    super::owner::UNBROUGHT_EXIT.set(None);
    super::owner::PARKED.set(None);
    let refusing = tenure_of(&mut rig, &mut doubled, &setup, 2);
    let stops = rig.stops - stops_before;
    let exit = super::owner::UNBROUGHT_EXIT.take();
    let (_, last) = super::owner::PARKED
        .take()
        .expect("the refusing tenure's incarnation ended");
    super::owner::UNBROUGHT.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(
        crate::soak::FAULT.take(),
        None,
        "premise: {fault:?}: the fallback's one attempt reached the scripted call"
    );
    let phase = match (suffix, fault) {
        (Suffix::Recorded, _) => None,
        (Suffix::Unreadable, _) => Some(Some(Phase::Held)),
        (Suffix::Certified, Some(crate::soak::Fault::WriteRefused)) => Some(None),
        (Suffix::Certified, _) => Some(Some(Phase::Starting)),
    };
    if let Some(phase) = phase {
        assert_eq!(
            last.map(|status| status.phase),
            phase,
            "{suffix:?}, {fault:?}: the link's cell keeps the held final status only where the bring-up holds; behind a verdict of drop it keeps the Starting status, or nothing once the gated owner took the status that a refused clear hands over"
        );
    }
    let behind = shard_read(&setup);
    rig.fault = None;
    let successor = tenure_of(&mut rig, &mut doubled, &setup, 3);
    let open = record(&setup, "cell-open.2");
    assert_eq!(
        open["open"],
        serde_json::json!(refusing.open.word()),
        "the open record of the second tenure: {open}"
    );
    assert_eq!(
        open["fallback"],
        match (suffix, fault) {
            (Suffix::Certified, Some(crate::soak::Fault::RaiseFails)) =>
                serde_json::json!("dropped-log-error"),
            (Suffix::Certified, Some(crate::soak::Fault::WriteRefused)) =>
                serde_json::json!("refused"),
            (Suffix::Certified, Some(_)) => serde_json::json!("unknown"),
            (Suffix::Certified, None) => serde_json::json!("dropped"),
            (Suffix::Unreadable, _) => serde_json::json!("held"),
            (Suffix::Recorded, _) => serde_json::Value::Null,
        },
        "{suffix:?}, {fault:?}: the fallback's result in the open record: {open}"
    );
    OverSuffix {
        refusing,
        named,
        behind,
        successor,
        stops,
        exit,
        setup,
    }
}

#[test]
fn a_clear_the_store_committed_whose_watermark_write_failed_is_recorded_as_dropped_with_a_log_error()
 {
    let fault = Some(crate::soak::Fault::RaiseFails);
    let OverSuffix {
        refusing,
        named,
        behind,
        successor,
        ..
    } = a_tenure_over_a_suffix(Suffix::Certified, fault);
    assert_eq!(
        (refusing.open, refusing.code.as_str(), &refusing.stopped),
        (
            Opened::Refused,
            "LoadRefusal::StaleWrite cause=Saved",
            &Stopped::Clean
        ),
        "the open result stays refused under its own code: {refusing:?}"
    );
    let cleared = ShardRecord {
        attempts: named.value().attempts + 1,
        checkpoint: None,
        cut: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..*named.value()
    };
    assert_eq!(
        (*behind.value(), behind.version().get()),
        (cleared, named.version().get() + 2),
        "the store committed the tenure's bump and its one clear"
    );
    assert_eq!(
        successor.open,
        Opened::Cold,
        "the next tenure opens cold over the committed clear: {successor:?}"
    );
}

/// The store refuses the clear, so the open record names `refused` and the shard record keeps its checkpoint. The
/// gated owner takes the held final status from the link's cell.
#[test]
fn a_clear_the_store_refuses_is_recorded_as_refused_and_hands_over_the_held_final_status() {
    use crate::failover::report::Phase;
    let fault = Some(crate::soak::Fault::WriteRefused);
    assert_eq!(
        super::owner::HANDED.take(),
        None,
        "premise: no hand-over on this thread yet"
    );
    let OverSuffix {
        refusing,
        named,
        behind,
        successor,
        exit,
        ..
    } = a_tenure_over_a_suffix(Suffix::Certified, fault);
    assert!(
        matches!(exit, Some(crate::host::Exit::Held { .. })),
        "control: a fallback that returns leaves the bring-up's own exit: {exit:?}"
    );
    assert_eq!(
        (
            refusing.open,
            refusing.code.as_str(),
            &refusing.stopped,
            &refusing.ended
        ),
        (
            Opened::Refused,
            "LoadRefusal::StaleWrite cause=Saved",
            &Stopped::Clean,
            &None
        ),
        "the open result stays refused under its own code, with its final status published: {refusing:?}"
    );
    let bumped = ShardRecord {
        attempts: named.value().attempts + 1,
        ..*named.value()
    };
    assert_eq!(
        (*behind.value(), behind.version().get()),
        (bumped, named.version().get() + 1),
        "the store committed the tenure's bump alone, and the checkpoint stays named"
    );
    let handed = super::owner::HANDED.take();
    let handed = handed.expect("the gated owner took the handed-over status from the link's cell");
    assert_eq!(
        (
            handed.phase,
            handed.target.map(|target| target.attempts),
            handed.entry.map(|entry| entry.shard),
        ),
        (Phase::Held, Some(bumped.attempts), Some(bumped.shard)),
        "the cell holds the refusing tenure's held final status with its volume entry: {handed:?}"
    );
    assert_eq!(
        (successor.open, successor.code.as_str()),
        (Opened::Refused, "LoadRefusal::StaleWrite cause=Saved"),
        "the next tenure refuses the same load: {successor:?}"
    );
    assert_eq!(
        super::owner::HANDED.take(),
        None,
        "a fallback that commits its clear releases no final status"
    );
}

#[test]
fn the_tenure_takes_a_handed_final_status_from_its_cell_ahead_of_its_driver_s_stop() {
    use crate::failover::report::Phase;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let mut doubled = Doubled::new();
    let fresh = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(fresh.open, Opened::Cold, "premise: {fresh:?}");
    let named = certified_to_its_end(&setup);
    assert_eq!(
        super::owner::HANDED.take(),
        None,
        "premise: no hand-over on this thread yet"
    );
    let at_stop = Rc::new(std::cell::RefCell::new(Vec::new()));
    let stops = Rc::clone(&at_stop);
    rig.watch = Some(Box::new(move |control| {
        if control.is_none() {
            let handed = super::owner::HANDED.get();
            stops.borrow_mut().push(handed.map(|status| status.phase));
        }
    }));
    let fault = crate::soak::Fault::WriteRefused;
    super::owner::UNBROUGHT.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || crate::soak::FAULT.set(Some(fault))));
    });
    let refusing = tenure_of(&mut rig, &mut doubled, &setup, 2);
    super::owner::UNBROUGHT.with(|hook| drop(hook.borrow_mut().take()));
    assert_eq!(
        crate::soak::FAULT.take(),
        None,
        "premise: the fallback's one attempt reached the refused clear"
    );
    assert_eq!(
        *at_stop.borrow(),
        [Some(Phase::Held)],
        "the driver's one stop finds the held final status taken from the link's cell: {refusing:?}"
    );
    assert_eq!(
        (
            refusing.open,
            refusing.code.as_str(),
            &refusing.stopped,
            &refusing.ended
        ),
        (
            Opened::Refused,
            "LoadRefusal::StaleWrite cause=Saved",
            &Stopped::Clean,
            &None
        ),
        "the result records its final status as published: {refusing:?}"
    );
    let handed = super::owner::HANDED.take();
    let handed = handed.expect("the status the tenure took at the hand-over");
    assert_eq!(
        (handed.phase, handed.target.map(|target| target.attempts)),
        (Phase::Held, Some(named.value().attempts + 1)),
        "the held final status of the refusing tenure: {handed:?}"
    );
}

#[test]
fn a_clear_the_store_committed_and_answered_as_unknown_or_as_a_regression_is_recorded_as_unknown() {
    for fault in [
        crate::soak::Fault::WriteUnanswered,
        crate::soak::Fault::WriteRegresses,
    ] {
        let OverSuffix {
            refusing,
            named,
            behind,
            successor,
            ..
        } = a_tenure_over_a_suffix(Suffix::Certified, Some(fault));
        assert_eq!(
            (
                refusing.open,
                refusing.code.as_str(),
                &refusing.stopped,
                &refusing.ended
            ),
            (
                Opened::Refused,
                "LoadRefusal::StaleWrite cause=Saved",
                &Stopped::Clean,
                &None
            ),
            "{fault:?}: the open result stays refused under its own code: {refusing:?}"
        );
        let cleared = ShardRecord {
            attempts: named.value().attempts + 1,
            checkpoint: None,
            cut: 0,
            ancestry: crate::failover::records::Ancestry::default(),
            ..*named.value()
        };
        assert_eq!(
            (*behind.value(), behind.version().get()),
            (cleared, named.version().get() + 2),
            "{fault:?}: the store committed the tenure's bump and its one clear"
        );
        assert_eq!(
            super::owner::HANDED.take(),
            None,
            "{fault:?}: a clear whose commit the fallback cannot rule out releases no final status"
        );
        assert_eq!(
            successor.open,
            Opened::Cold,
            "{fault:?}: the next tenure opens cold over the committed clear: {successor:?}"
        );
    }
}

#[test]
fn a_gated_tenure_over_certified_suffix_blocks_the_medium_does_not_hold_drops_its_checkpoint_and_the_next_opens_cold()
 {
    let (refusing, [named, behind], successor) =
        a_warm_tenure_over_a_certified_suffix(Suffix::Certified);
    assert_eq!(
        (refusing.open, refusing.code.as_str(), &refusing.stopped),
        (
            Opened::Refused,
            "LoadRefusal::StaleWrite cause=Saved",
            &Stopped::Clean
        ),
        "{refusing:?}"
    );
    let cleared = ShardRecord {
        attempts: named.attempts + 1,
        checkpoint: None,
        cut: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..named
    };
    assert_eq!(
        behind, cleared,
        "the refusing tenure cleared the checkpoint, the cut and the ancestry by its one write"
    );
    assert_eq!(
        (successor.open, successor.code.as_str(), &successor.stopped),
        (Opened::Cold, "opened cold", &Stopped::Clean),
        "the next tenure opens cold: {successor:?}"
    );
}

#[test]
fn control_a_gated_tenure_over_the_recorded_suffix_or_an_unread_device_keeps_its_checkpoint_named()
{
    let (warm, [named, behind], successor) =
        a_warm_tenure_over_a_certified_suffix(Suffix::Recorded);
    assert_eq!(
        (warm.open, warm.code.as_str()),
        (Opened::Warm, "opened warm"),
        "the suffix as the tenure recorded it loads: {warm:?}"
    );
    assert!(
        behind.checkpoint.is_some() && behind.attempts == named.attempts + 1,
        "{behind:?}"
    );
    assert_eq!(successor.open, Opened::Warm, "{successor:?}");

    let (held, [named, behind], successor) =
        a_warm_tenure_over_a_certified_suffix(Suffix::Unreadable);
    assert_eq!(held.open, Opened::Refused, "{held:?}");
    let bumped = ShardRecord {
        attempts: named.attempts + 1,
        ..named
    };
    assert_eq!(
        behind, bumped,
        "a bring-up whose reads the device failed keeps the checkpoint named"
    );
    assert_eq!(
        successor.open,
        Opened::Warm,
        "the next tenure loads the checkpoint the held one kept: {successor:?}"
    );
}

/// The `UNBROUGHT` hook latches a device loss between the inner driver's calls, ahead of the fallback. The
/// fallback's loss check observes the latched loss, so the shard record retains its checkpoint. In the control
/// case, the fallback clears the checkpoint in one write.
#[test]
fn a_loss_the_inner_driver_latches_between_its_calls_ahead_of_the_fallback_keeps_the_checkpoint_named()
 {
    use crate::storage::device::sim::SimControl;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _drivers) = rig(&arena);
    let driver = Rc::new(std::cell::RefCell::new(None::<SimControl>));
    let handed = Rc::clone(&driver);
    rig.watch = Some(Box::new(move |control| {
        if let Some(control) = control {
            *handed.borrow_mut() = Some(control.clone());
        }
    }));
    let mut doubled = Doubled::new();
    let fresh = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(fresh.open, Opened::Cold, "{fresh:?}");
    let named = *certified_to_its_end(&setup).value();
    assert!(named.checkpoint.is_some(), "premise: {named:?}");
    let latched = Rc::clone(&driver);
    super::owner::UNBROUGHT.with(|hook| {
        *hook.borrow_mut() = Some(Box::new(move || {
            let control = latched.borrow();
            control.as_ref().expect("the tenure's driver").set_gone();
        }));
    });
    let held = tenure_of(&mut rig, &mut doubled, &setup, 2);
    super::owner::UNBROUGHT.with(|hook| drop(hook.borrow_mut().take()));
    assert!(
        driver.borrow().as_ref().is_some_and(SimControl::gone),
        "premise: the hook latched the loss in the refusing tenure's driver"
    );
    let bumped = ShardRecord {
        attempts: named.attempts + 1,
        ..named
    };
    assert_eq!(
        (
            held.open,
            held.code.as_str(),
            &record(&setup, "cell-open.2")["fallback"],
            shard_record(&setup)
        ),
        (
            Opened::Refused,
            "LoadRefusal::StaleWrite cause=Saved",
            &serde_json::json!("held"),
            bumped
        ),
        "the fallback holds behind the latched loss, and the store keeps the tenure's bump alone: {held:?}"
    );
    let dropping = tenure_of(&mut rig, &mut doubled, &setup, 3);
    let cleared = ShardRecord {
        attempts: bumped.attempts + 1,
        checkpoint: None,
        cut: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..bumped
    };
    assert_eq!(
        (
            dropping.open,
            &record(&setup, "cell-open.3")["fallback"],
            shard_record(&setup)
        ),
        (Opened::Refused, &serde_json::json!("dropped"), cleared),
        "control: with no latch the next tenure refuses the same load and clears it by its one write: {dropping:?}"
    );
}

/// When the inner driver latches loss during delivery of a bring-up read, the tenure must preserve the named checkpoint. Restart `n` latches the loss at its `n`th read, and the first restart that delivers fewer reads than `n` is the control with no loss.
#[test]
fn a_loss_the_capped_driver_latches_while_a_read_of_the_bring_up_is_delivered_keeps_the_checkpoint_named()
 {
    use crate::storage::device::sim::SimControl;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _drivers) = rig(&arena);
    let latch = Rc::new(Cell::new(None::<usize>));
    let driver = Rc::new(std::cell::RefCell::new(None::<SimControl>));
    let (armed, handed) = (Rc::clone(&latch), Rc::clone(&driver));
    rig.watch = Some(Box::new(move |control| {
        let Some(control) = control else { return };
        if let Some(nth) = armed.get() {
            control.latch_gone_at_read(nth);
        }
        *handed.borrow_mut() = Some(control.clone());
    }));
    let mut doubled = Doubled::new();
    let fresh = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(fresh.open, Opened::Cold, "{fresh:?}");
    let mut prior = certified_to_its_end(&setup);
    assert!(prior.value().checkpoint.is_some(), "premise: {prior:?}");
    let read = Operation::Read;
    let mut held = Vec::new();
    let (dropping, reads, (cleared, requests), ordinal) = loop {
        let nth = held.len() + 1;
        assert!(nth < 4096, "premise: a bring-up ends within 4096 reads");
        latch.set(Some(nth));
        let ordinal = nth as u64 + 1;
        let requests = crate::soak::SHARD_WRITES.get();
        let tenured = tenure_of(&mut rig, &mut doubled, &setup, ordinal);
        let requests = crate::soak::SHARD_WRITES.get() - requests;
        let delivered = (driver.borrow().as_ref()).map_or(0, |control| control.delivered(read));
        let behind = shard_read(&setup);
        if delivered < nth {
            break (tenured, delivered, (behind, requests), ordinal);
        }
        let bumped = ShardRecord {
            attempts: prior.value().attempts + 1,
            ..*prior.value()
        };
        assert_eq!(
            (
                tenured.open,
                *behind.value(),
                behind.version().get(),
                requests
            ),
            (Opened::Refused, bumped, prior.version().get() + 1, 1),
            "a loss latched while read {nth} is delivered leaves the tenure's bump alone, its one write request to the shard record and its one committed write: {tenured:?}"
        );
        let open = record(&setup, &format!("cell-open.{ordinal}"));
        held.push((tenured.code, open["fallback"].clone()));
        prior = behind;
    };
    assert_eq!(
        (held.len(), dropping.open, dropping.code.as_str()),
        (
            reads,
            Opened::Refused,
            "LoadRefusal::StaleWrite cause=Saved"
        ),
        "control: the restart whose reads end below its latch refuses the load: {dropping:?}"
    );
    let dropped = ShardRecord {
        attempts: prior.value().attempts + 1,
        checkpoint: None,
        cut: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..*prior.value()
    };
    assert_eq!(
        (
            *cleared.value(),
            cleared.version().get(),
            requests,
            &record(&setup, &format!("cell-open.{ordinal}"))["fallback"]
        ),
        (
            dropped,
            prior.version().get() + 2,
            2,
            &serde_json::json!("dropped")
        ),
        "control: with no loss the same bring-up commits its bump and clears the checkpoint by its one further write, two write requests to the shard record in all"
    );
    let last = held.last().expect("a bring-up delivers a read");
    assert_eq!(
        last,
        &(
            "MetadataOutcome::Bootstrapping".to_owned(),
            serde_json::json!("held")
        ),
        "the loss latched while the last of {reads} reads is delivered stops the bootstrap with no outcome, and the fallback holds"
    );
    assert!(
        held.iter().all(|(_, fallback)| fallback == "held"),
        "each restart whose loss was latched holds its fallback ahead of any clear: {held:?}"
    );
    latch.set(None);
    let successor = tenure_of(&mut rig, &mut doubled, &setup, ordinal + 1);
    assert_eq!(successor.open, Opened::Cold, "{successor:?}");
}

#[test]
fn a_fallback_that_unwinds_ahead_of_its_commit_or_after_it_ends_unknown_with_one_stop_and_its_refused_record()
 {
    use crate::host::{Exit, Rerun};
    use crate::soak::Fault;
    for (fault, committed) in [(Fault::WriteUnwinds, false), (Fault::RaiseUnwinds, true)] {
        assert_eq!(
            super::owner::HANDED.take(),
            None,
            "premise: {fault:?}: no hand-over on this thread yet"
        );
        let OverSuffix {
            refusing,
            named,
            behind,
            successor,
            stops,
            exit,
            setup,
        } = a_tenure_over_a_suffix(Suffix::Certified, Some(fault));
        assert_eq!(
            (
                refusing.open,
                refusing.code.as_str(),
                refusing.reason.as_deref(),
                &refusing.stopped,
                stops
            ),
            (
                Opened::Refused,
                "LoadRefusal::StaleWrite cause=Saved",
                Some("Exit::Rerun Unwound"),
                &Stopped::Clean,
                1
            ),
            "{fault:?}: the tenure ends unwound through its teardown, with its driver stopped once"
        );
        assert_eq!(
            exit,
            Some(Exit::Rerun(Rerun::Unwound)),
            "{fault:?}: the gated owner gives the tenure whose fallback unwound the exit Unwound"
        );
        assert_eq!(
            super::owner::HANDED.take(),
            None,
            "{fault:?}: a fallback that unwound hands over no held final status"
        );
        let bumped = ShardRecord {
            attempts: named.value().attempts + 1,
            ..*named.value()
        };
        let cleared = ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: crate::failover::records::Ancestry::default(),
            ..bumped
        };
        let expected = if committed { cleared } else { bumped };
        assert_eq!(
            (*behind.value(), behind.version().get()),
            (expected, named.version().get() + 1 + u64::from(committed)),
            "{fault:?}: the shard record holds the bump, and the clear where the store committed it, each by one write"
        );
        if committed {
            assert_eq!(successor.open, Opened::Cold, "{fault:?}: {successor:?}");
            continue;
        }
        let after = shard_read(&setup);
        assert_eq!(
            (
                successor.open,
                &record(&setup, "cell-open.3")["fallback"],
                after.value().checkpoint,
                after.version().get()
            ),
            (
                Opened::Refused,
                &serde_json::json!("dropped"),
                None,
                behind.version().get() + 2
            ),
            "{fault:?}: the next tenure makes the clear the unwound attempt did not: {successor:?}"
        );
    }
}

/// The store client's designation and takeover writes over the record `setup`'s last tenure left: the
/// shard record names host 2 owner at the next `E`, with no standby.
fn taken_over_by_host_2(setup: &Setup) {
    use crate::failover::retire::Target;
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let (target, successor) = (Target::of(read.value()), Host::new(2).unwrap());
    let read = client.designate(&read, target, successor).unwrap();
    client.take_over(&read, target, successor).unwrap();
}

/// [`taken_over_by_host_2`], and then the successor's designation of the store's own host as its standby.
fn named_standby_behind_a_takeover(setup: &Setup) {
    use crate::failover::retire::Target;
    taken_over_by_host_2(setup);
    let (mut client, (shard, host, _)) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let target = Target::of(read.value());
    client.designate(&read, target, host).unwrap();
}

fn flipped_to_a_spare(setup: &Setup) {
    let (mut client, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let read = client.read::<ShardRecord>(Key::Shard(shard)).unwrap();
    let spare = VolumeId::new("vol-0fedcba9876543210").unwrap();
    let spared = ShardRecord {
        spare: Some((spare, Host::new(2).unwrap())),
        ..*read.value()
    };
    let read = client.replace(&read, spared).unwrap();
    let displaced = Key::Volume(read.value().active);
    let displaced = client.read::<VolumeRecord>(displaced).unwrap();
    let marked = VolumeRecord {
        state: VolumeState::Active,
        ..displaced.value().clone()
    };
    client.replace(&displaced, marked).unwrap();
    client.flip(&read).unwrap();
}

/// A start of the gated owner behind two tenures of its own and a record write that deposes it. Each row is
/// the write and the code of the refused open. The start runs no driver, sends no reservation command, writes
/// no store record and changes no byte of the medium.
#[test]
fn a_start_behind_a_takeover_a_standby_naming_or_a_flip_is_refused_and_writes_nothing() {
    type Deposed = fn(&Setup);
    let rows: [(Deposed, &str); 3] = [
        (taken_over_by_host_2, "Recovery::Waits"),
        (named_standby_behind_a_takeover, "Exit::Stopped"),
        (flipped_to_a_spare, "Exit::Retired"),
    ];
    for (deposed, code) in rows {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let mut doubled = Doubled::new();
        for ordinal in 1..=2 {
            let tenured = tenure_of(&mut rig, &mut doubled, &setup, ordinal);
            assert_ne!(tenured.open, Opened::Refused, "premise: {tenured:?}");
        }
        deposed(&setup);
        let (records, medium) = (store_records(&setup), rig.media.borrow().clone());
        let (made, sent) = (drivers.get(), doubled.registry.borrow().log.len());
        let tenured = tenure_of(&mut rig, &mut doubled, &setup, 3);
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.reason),
            (Opened::Refused, code, &None),
            "{tenured:?}"
        );
        assert_eq!(
            store_records(&setup),
            records,
            "{code}: the store's records"
        );
        assert_eq!(
            (drivers.get(), doubled.registry.borrow().log.len()),
            (made, sent),
            "{code}: drivers and reservation commands"
        );
        assert!(*rig.media.borrow() == medium, "{code}: the medium");
        let open = record(&setup, "cell-open.3");
        assert_eq!(
            (&open["open"], &open["reason_code"]),
            (&"refused".into(), &code.into())
        );
    }
}

/// A stop requested at one reading of the turn clock inside the bring-up of the record's own owner. Every
/// such start is refused, and at the later readings the refused open is coded `Exit::Stopped`, the code of
/// a start whose record names its host standby, behind a driver the start ran and a bump of the record's `E`.
#[test]
fn a_stop_inside_the_bring_up_of_the_record_s_owner_is_coded_as_a_named_standby_s_start() {
    let stopped_at = |reading: u32| {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let mut doubled = Doubled::new();
        let first = tenure_of(&mut rig, &mut doubled, &setup, 1);
        assert_eq!(first.open, Opened::Cold, "premise: {first:?}");
        let (attempts, made) = (shard_record(&setup).attempts, drivers.get());
        let (requested, read) = (AtomicBool::new(false), Cell::new(0_u32));
        let ticks = || {
            read.set(read.get() + 1);
            if read.get() == reading {
                requested.store(true, Ordering::Release);
            }
            boot_ticks()
        };
        let run = Run {
            ticks_ns: &ticks,
            requested: Some(&requested),
            ..Run::of(2)
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, run);
        assert_eq!(
            tenured.open,
            Opened::Refused,
            "reading {reading}: {tenured:?}"
        );
        let bumped = shard_record(&setup).attempts - attempts;
        (tenured.code, bumped, drivers.get() - made)
    };
    let ends: Vec<_> = [8, 24, 40, 56].map(stopped_at).into();
    let stopped = ("Exit::Stopped".to_owned(), 1, 1);
    assert!(ends.contains(&stopped), "{ends:?}");
}

/// The connect reads the host-local record again, behind the preflight's read. A record that holds another
/// pair by then, or an entry that is gone, refuses the tenure under the record's own code with no driver
/// started. Each row is what stands at the record's name at the connect and the code of the refused open.
#[test]
fn a_host_local_record_replaced_or_removed_at_the_connect_refuses_the_tenure_with_no_driver() {
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let other = super::authority::record(binding, gate_fixture::foreign());
    let other = other.encode().unwrap();
    let rows: [(Option<&[u8]>, &str); 2] = [(Some(&other), "pair"), (None, "local")];
    for (stands, code) in rows {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, drivers) = rig(&arena);
        let entry = setup.state.join("authority");
        let stands = stands.map(<[u8]>::to_vec);
        let mut doubled = Doubled {
            at_connect: Some(Box::new(move || match &stands {
                Some(bytes) => std::fs::write(&entry, bytes).unwrap(),
                None => std::fs::remove_file(&entry).unwrap(),
            })),
            ..Doubled::new()
        };
        let tenured = tenured_by(&mut rig, &mut doubled, &setup, Run::of(1));
        assert_eq!(
            (tenured.open, tenured.code.as_str(), &tenured.stopped),
            (Opened::Refused, code, &Stopped::Clean),
            "{tenured:?}"
        );
        assert!(doubled.issues.get() >= 2, "{code}: the connect ran");
        assert_eq!(
            (drivers.get(), rig.stops, rig.contained),
            (0, 0, 0),
            "{code}"
        );
    }
}

fn held_by_a_foreign_pair(doubled: &Doubled) {
    let mut registry = doubled.registry.borrow_mut();
    for entry in &mut registry.entries {
        entry.holder = false;
    }
    registry
        .entries
        .push(crate::failover::evidence::Registrant {
            cntlid: 20,
            pair: gate_fixture::foreign(),
            holder: true,
        });
}

fn held_by_nobody(doubled: &Doubled) {
    let mut registry = doubled.registry.borrow_mut();
    registry.entries.clear();
    registry.rtype = 0;
}

type Judged = (
    (String, Option<u64>, Option<u64>),
    (bool, String, Option<String>),
    [(bool, String); 2],
);

fn judged_return(setup: &Setup, ordinal: u64) -> Judged {
    use super::super::cell::rules::{Arm, Event};
    use super::commands_tests::{judge_refused, opening};
    let open = opening(&setup.state, ordinal);
    assert_eq!(open.open, Opened::Refused, "{open:?}");
    let judged = |event: Event, arm: Arm| {
        let (result, _) = judge_refused(&setup.state, &open, (event, arm)).unwrap();
        let (ok, code) = (
            result["ok"].as_bool().unwrap(),
            result["reason_code"].clone(),
        );
        let order = result
            .get("order")
            .map(|order| order.as_str().unwrap().to_owned());
        (ok, code.as_str().unwrap().to_owned(), order)
    };
    let plain = |(ok, code, order): (bool, String, Option<String>)| {
        assert_eq!(order, None, "{code}: no order outside a passed return");
        (ok, code)
    };
    let others = [
        plain(judged(Event::Return, Arm::Control)),
        plain(judged(Event::Plain, Arm::Event)),
    ];
    let record = (open.reason_code.clone(), open.generation, open.session);
    (record, judged(Event::Return, Arm::Event), others)
}

#[test]
fn rule_5_passes_a_gated_start_behind_a_takeover_a_flip_or_a_foreign_holder_and_fails_other_refusals()
 {
    type Deposed = fn(&Setup, &Doubled);
    let rows: [(Deposed, &str, bool); 5] = [
        (
            |setup, _| taken_over_by_host_2(setup),
            "Recovery::Waits",
            true,
        ),
        (|setup, _| flipped_to_a_spare(setup), "Exit::Retired", true),
        (
            |_, doubled| held_by_a_foreign_pair(doubled),
            "Exit::Retire restart::Check::NotHolding",
            true,
        ),
        (
            |setup, _| named_standby_behind_a_takeover(setup),
            "Exit::Stopped",
            false,
        ),
        (
            |_, doubled| held_by_nobody(doubled),
            "Exit::Refused Restart(Unheld)",
            false,
        ),
    ];
    let mut read = Vec::new();
    for (deposed, code, passes) in rows {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        for ordinal in 1..=2 {
            let tenured = tenure_of(&mut rig, &mut doubled, &setup, ordinal);
            assert_ne!(tenured.open, Opened::Refused, "premise: {tenured:?}");
        }
        deposed(&setup, &doubled);
        let named = shard_record(&setup);
        let tenured = tenure_of(&mut rig, &mut doubled, &setup, 3);
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, code),
            "{tenured:?}"
        );
        let (generation, attempts) = (named.generation.get(), u64::from(named.attempts));
        let session = (generation << 32) | (2 * attempts);
        let members = match attempts {
            0 => (None, None),
            _ => (Some(generation), Some(session)),
        };
        let (record, judged, others) = judged_return(&setup, 3);
        assert_eq!(record, (code.to_owned(), members.0, members.1), "{code}");
        let expected = match passes {
            true => (true, code.to_owned(), Some("unshown".to_owned())),
            false => (false, "check:5".to_owned(), None),
        };
        assert_eq!(judged, expected, "{code}");
        let open = (false, "check:open".to_owned());
        assert_eq!(others, [open.clone(), open], "{code}");
        read.push((generation, attempts));
    }
    assert_eq!(
        read,
        [(1, 3), (2, 0), (1, 2), (1, 3), (1, 2)],
        "the tenure each row's record named: a takeover and a standby's naming behind it at E = 3, a flip at \
         the next generation with E = 0, and the own second tenure at E = 2"
    );
}

#[test]
fn rule_5_passes_a_gated_start_of_a_new_store_over_a_used_medium_once_and_the_next_start_opens() {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let used = owner_setup();
    let first = tenure_of(&mut rig, &mut doubled, &used, 1);
    assert_eq!(first.open, Opened::Cold, "premise: {first:?}");
    let setup = owner_setup();
    let code = "MetadataOutcome::StaleSession";
    let tenured = tenure_of(&mut rig, &mut doubled, &setup, 1);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, code),
        "{tenured:?}"
    );
    let (record, judged, others) = judged_return(&setup, 1);
    assert_eq!(record, (code.to_owned(), None, None));
    let passed = (true, code.to_owned(), Some("unshown".to_owned()));
    assert_eq!(judged, passed);
    let open = (false, "check:open".to_owned());
    assert_eq!(others, [open.clone(), open]);
    let second = tenure_of(&mut rig, &mut doubled, &setup, 2);
    assert_eq!(second.open, Opened::Cold, "{second:?}");
}

#[test]
fn a_seeding_cut_behind_its_volume_record_is_refused_store_at_the_next_start_and_fails_rule_5() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let volume = format!("volume-{}", binding.volume);
    let obstacle = setup.state.join(crate::soak::STORE_DIR).join("page-1-0");
    let placed = AtomicBool::new(false);
    let publish = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        if name.starts_with("cell-gated.") && !placed.swap(true, Ordering::AcqRel) {
            std::fs::create_dir(&obstacle).unwrap();
        }
        put(dir, name, bytes, form)
    };
    let run = Run {
        publish: &publish,
        ..Run::of(1)
    };
    let cut = tenured_by(&mut rig, &mut doubled, &setup, run);
    assert_eq!(cut.open, Opened::Refused, "{cut:?}");
    assert!(
        placed.load(Ordering::Acquire),
        "premise: the start reached its seeding"
    );
    std::fs::remove_dir(&obstacle).unwrap();
    let names: Vec<String> = store_records(&setup).into_keys().collect();
    assert_eq!(names, [volume], "the volume's record stands alone");
    let refused = refused_with_no_driver(&setup, Run::of(2), "store");
    let why = refused.reason.as_deref();
    assert!(
        why.is_some_and(|why| why.contains("no shard record")),
        "{refused:?}"
    );
    let (record, judged, _) = judged_return(&setup, 2);
    assert_eq!(record, ("store".to_owned(), None, None));
    assert_eq!(judged, (false, "check:5".to_owned(), None));
}

pub(super) fn first_attach(setup: &Setup) -> AttachmentEvent {
    let binding = crate::failover::fresh::tests::local_record()
        .binding()
        .clone();
    let (mut client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let volume = Key::Volume(VolumeId::new(&binding.volume).unwrap());
    let read = client.read::<VolumeRecord>(volume).unwrap();
    read.value().events[0]
}

#[test]
fn a_start_behind_a_seed_that_was_cut_ahead_of_its_bind_binds_the_first_attach_entry() {
    let instance = InstanceId::new(
        &crate::failover::fresh::tests::local_record()
            .binding()
            .instance,
    );
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let unnamed = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        let names =
            name == "cell-gated.1" && !bytes.windows(11).any(|part| part == b"\"seeded\":[]");
        match names {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => put(dir, name, bytes, form),
        }
    };
    let run = Run {
        publish: &unnamed,
        ..Run::of(1)
    };
    let first = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    assert_eq!(
        (first.open, first.code.as_str(), drivers.get()),
        (Opened::Refused, "record", 0),
        "{first:?}"
    );
    assert_eq!(
        record(&setup, "cell-gated.1")["seeded"],
        serde_json::json!([]),
        "premise: the start record names nothing seeded"
    );
    assert_eq!(shard_record(&setup).attempts, 0, "premise: no bump");
    assert_eq!(first_attach(&setup).instance, None, "premise: no bind");
    let second = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
    assert_eq!(
        (second.open, second.code.as_str()),
        (Opened::Cold, "opened fresh"),
        "{second:?}"
    );
    assert_eq!(first_attach(&setup).instance, instance);

    let planted = owner_setup();
    seeded_with(&planted, |_, _| {}, (true, true));
    let (mut rig, _) = self::rig(&arena);
    let tenured = tenure_of(&mut rig, &mut Doubled::new(), &planted, 1);
    assert_eq!(
        first_attach(&planted).instance,
        None,
        "a cycle's first start over a standing store: {tenured:?}"
    );

    let recorded = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        put(dir, name, bytes, form)?;
        match name == "cell-gated.1" {
            true => Err(io::ErrorKind::Interrupted.into()),
            false => Ok(()),
        }
    };
    type Change<'c> = &'c dyn Fn(&mut ShardRecord, &mut VolumeRecord);
    let rows: [(&str, Change<'_>); 2] = [
        ("a record of a later generation", &|shard, _| {
            shard.generation = crate::net::ownership::ShardGeneration::new(2).unwrap()
        }),
        ("a first attach entry of another host", &|_, volume| {
            let (own, era) = (volume.events[0].host, volume.events[0].era);
            volume.events[0].host = Host::new(u64::from(u32::MAX)).unwrap();
            volume.push(EventKind::Attach, own, era).unwrap();
        }),
    ];
    for (what, change) in rows {
        let setup = owner_setup();
        seeded_with(&setup, change, (true, true));
        let (mut rig, _) = self::rig(&arena);
        let run = Run {
            publish: &recorded,
            ..Run::of(1)
        };
        let first = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
        assert_eq!(first.code, "record", "{what}: {first:?}");
        let second = tenure_of(&mut rig, &mut Doubled::new(), &setup, 2);
        assert_eq!(first_attach(&setup).instance, None, "{what}: {second:?}");
    }
}
