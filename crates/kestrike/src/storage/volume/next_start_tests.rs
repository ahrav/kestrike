//! [`Volume::admit_start`] returns the same refusal as a warm start with the same composition. It leaves the
//! driver call count unchanged, admits the fixture's composition and refuses a plan below the serving volume's
//! plan.

use std::rc::Rc;

use super::super::config::StorageConfig;
use super::super::device::sim::{Media, SimConfig, SimControl, SimDisk, media, sim_attached};
use super::super::device::{
    AttachFacts, AttachShape, BufferArena, BufferConfigError, Disk, HostGrant, Operation, PoolKind,
    PoolSpec, ReservationLimits, ShapeMember, ShapeRefusal, TableError,
};
use super::super::ledger::EngineBudget;
use super::super::mapping::Region;
use super::super::owner_fixture::{invalidate, last_sample};
use super::super::placement::{NodeMask, PlacementConfig, PlacementError};
use super::super::portable::scripted::{ClockScript, ScriptedClock, TEST_EARLIEST};
use super::super::portable::{
    ClockContractFailure, ClockInput, ClockOther, ClockReason, ClockScale, PhysicalClock,
    ProviderCause, ProviderShape, Reading, StartReading, Trust, Untrusted,
};
use super::super::publication::Kept;
use super::super::publication_tests::payload;
use super::super::publish_tests::{PAGE, TRIES, budget};
use super::super::record::Crc32c;
use super::super::recovery::{LoadCause, LoadRefusal, MetadataOutcome, session_at};
use super::super::tail_page::TailPlace;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, DEPTH, Device, MEDIA, TICK, TestVolume, attach_under_clock, bootstrap, buffer_config,
    config_for, facts, fenced, maintenance_len, specs_with,
};
use super::super::writable_tests::reserve_at;
use super::super::{CacheVersion, ConfigError, FillPublishError, Storage, WritableFill};
use super::composed::{Composed, Counts, Pooled};
use super::gate_fixture::{self, Reserving};
use super::removed_slot_tests::settle;
use super::warm::Sourced;
use super::warm_sim::{
    FILLS, SECOND, SHARDS, SUFFIX_LIMITS, checkpointed, cold, config_changed, driven, fill_beside,
    formed, index_over, layout, object_key, prefix, storage, storage_changed, storage_over,
    tenure_a_with,
};
use super::{
    AttachError, ChainMember, ChainShort, Counted, MemberCount, NextStart, PlanMember, PlanShort,
    RecordShort, ServingClock, StartRefusal, TickConfig, Volume,
};
use crate::bind::DeviceKind;
use crate::failover::records::{Ancestry, Layout, NamedCheckpoint, ShardRecord, Suffix};
use crate::index::ShardIndex;
use crate::instrument;
use crate::storage::ServingAuthority;
use crate::storage::budget::WorkBudget;

/// `POOLS` counts the read-response and receive-write buffers of each case's arena.
const POOLS: (u32, u32) = (4, 9);

const BUDGET: usize = 1 << 25;

/// `Composition` owns one start's configuration so a case can change a member and lend a [`NextStart`].
pub(crate) struct Composition {
    pub(crate) storage: StorageConfig,
    pub(crate) shards: Vec<usize>,
    pub(crate) fills: Vec<usize>,
    pub(crate) pools: Vec<PoolSpec>,
    pub(crate) nodes: NodeMask,
    pub(crate) placement: PlacementConfig,
    pub(crate) depth: u16,
    pub(crate) tick: TickConfig,
    pub(crate) clock: ProviderShape,
    /// `serving` holds the factory of the start's serving clock and one clock it made.
    pub(crate) serving: (Serving, Box<dyn ServingClock>),
    pub(crate) arena_budget: EngineBudget,
    pub(crate) shaped: bool,
    pub(crate) budget: EngineBudget,
    pub(crate) owner_bytes: usize,
    pub(crate) side_list_bytes: usize,
    pub(crate) limits: Option<ReservationLimits>,
    pub(crate) inputs: Option<ReservationLimits>,
    pub(crate) window_us: u64,
    pub(crate) queue_depth: u32,
    /// The start's host grant: what a shaped start's attach shape is derived from beside `queue_depth`.
    pub(crate) grant: HostGrant,
    pub(crate) intervals: usize,
    pub(crate) reading: StartReading,
    pub(crate) chain: Chain,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Chain {
    pub(crate) load: (usize, usize),
    pub(crate) overflow: (usize, usize),
    pub(crate) depth: usize,
}

pub(crate) const READY: StartReading = StartReading {
    sample: Some(1),
    reading: Reading {
        earliest: TEST_EARLIEST,
        latest: TEST_EARLIEST + 2_000_000,
        trust: Trust::Trusted,
    },
    waits: false,
};

type Serving = fn() -> Box<dyn ServingClock>;

fn node(node: usize) -> NodeMask {
    NodeMask::from_nodes(&[node]).expect("a node below the mask's width")
}

fn zero_clock() -> Box<dyn ServingClock> {
    Box::new(super::gate_fixture::ZeroClock)
}

struct WideClock([u64; 8]);

impl ServingClock for WideClock {
    fn now_us(&self) -> Option<u64> {
        Some(self.0[0])
    }
}

fn wide_clock() -> Box<dyn ServingClock> {
    Box::new(WideClock([0; 8]))
}

impl Composition {
    /// `fixture` composes a start over [`storage`]'s configuration, an arena of `pools.0` read-response and
    /// `pools.1` receive-write buffers, and an engine budget of `budget` bytes.
    pub(crate) fn fixture(pools: (u32, u32), budget: usize) -> Self {
        Self::over(
            specs_with((pools.0, BUFFER), (pools.1, BUFFER), maintenance_len(), 0),
            budget,
        )
    }

    pub(crate) fn over(pools: Vec<PoolSpec>, budget: usize) -> Self {
        Self {
            storage: config_changed(|_| {}),
            shards: SHARDS.to_vec(),
            fills: FILLS.to_vec(),
            pools,
            nodes: node(0),
            placement: PlacementConfig { control_home: 0 },
            depth: DEPTH,
            tick: TICK,
            clock: ProviderShape::of(&*ScriptedClock::trusted()),
            serving: (zero_clock, zero_clock()),
            shaped: false,
            arena_budget: EngineBudget::new(usize::MAX),
            budget: EngineBudget::new(budget),
            owner_bytes: 0,
            side_list_bytes: 0,
            limits: None,
            inputs: None,
            window_us: u64::MAX,
            queue_depth: u32::from(DEPTH),
            grant: HostGrant::UNSTATED,
            intervals: 4,
            reading: READY,
            chain: Chain {
                load: (1, 2),
                overflow: (1, 1),
                depth: 1,
            },
        }
    }

    fn index(&self) -> crate::index::IndexConfig<'_> {
        let ratio = |(numerator, denominator)| crate::index::Ratio {
            numerator,
            denominator,
        };
        crate::index::IndexConfig {
            load: ratio(self.chain.load),
            overflow: ratio(self.chain.overflow),
            depth: self.chain.depth,
            ..index_over(&self.shards, &self.fills)
        }
    }

    pub(crate) fn changed(mut self, change: impl FnOnce(&mut Self)) -> Self {
        change(&mut self);
        self
    }

    fn buffers(&self) -> super::super::device::BufferConfig<'_> {
        super::super::device::BufferConfig {
            nodes: self.nodes,
            ..buffer_config(&self.pools)
        }
    }

    fn inputs(&self) -> ReservationLimits {
        (self.inputs.or(self.limits)).unwrap_or(gate_fixture::limits())
    }

    pub(crate) fn start(&self) -> NextStart<'_> {
        NextStart {
            storage: self.storage,
            placement: self.placement,
            index: Some(self.index()),
            buffers: self.buffers(),
            depth: self.depth,
            grant: self.grant,
            tick: self.tick,
            clock: self.clock,
            serving_clock: &*self.serving.1,
            shaped: self.shaped,
            arena_budget: self.arena_budget,
            budget: self.budget,
            owner_bytes: self.owner_bytes,
            side_list_bytes: self.side_list_bytes,
            reservation: self.limits,
            limits: self.inputs(),
            queue_depth: self.queue_depth,
            bounds: gate_fixture::bounds_with(self.inputs(), self.window_us, 0),
            intervals: self.intervals,
            reading: self.reading,
            counted: None,
        }
    }

    pub(crate) fn storage_built(&self) -> Storage<TestPlatform> {
        storage_over(&self.storage, &self.index())
    }

    /// Whether `storage` and `arena` hold the values this composition plans.
    pub(crate) fn composes(
        &self,
        storage: &Storage<TestPlatform>,
        arena: &BufferArena<TestPlatform>,
    ) -> bool {
        let next = self.start();
        let Ok(config) = next.storage.validate() else {
            return false;
        };
        let index = next.index.and_then(|index| index.validate(&config).ok());
        let Ok(buffers) = next.buffers.validate() else {
            return false;
        };
        let planned = Composed::planned(&config, index.as_ref());
        planned == Some(Composed::of(storage)) && *arena.config() == buffers
    }
}

/// `Written` holds tenure A's media of 40 objects and the record that names its checkpoint.
struct Written {
    media: Media,
    named: NamedCheckpoint,
    record: ShardRecord,
    /// Each start over the record runs in the session of this attempt, and its coverage pages exclude these keys.
    attempt: u32,
    covered: Vec<[u8; 32]>,
}

fn written() -> Written {
    let _restarted = crate::storage::restart_sessions();
    let a = tenure_a_with(40, |n| [&[n; 4][..], &[n; 40][..]].concat());
    written_as(a.media, a.named)
}

/// The record of a start over `media` whose named checkpoint is `named`.
fn written_as(media: Media, named: NamedCheckpoint) -> Written {
    let session = session_at(3, 4);
    let record = ShardRecord {
        shard: session.shard(),
        generation: session.generation(),
        checkpoint: Some(named),
        ..crate::storage::store_tests::record()
    };
    Written {
        media,
        named,
        record,
        attempt: 4,
        covered: Vec::new(),
    }
}

fn authority(
    written: &Written,
    layout: Layout,
    limits: Option<ReservationLimits>,
) -> Option<ServingAuthority> {
    let limits = limits.unwrap_or(gate_fixture::limits());
    let session = session_at(3, written.attempt);
    let mut authority = ServingAuthority::fixture_limits_under(limits, session).laid_out(layout);
    let coverage = fenced(&written.covered);
    let source = super::WarmSource::new(&written.record, layout, authority.session(), &coverage)?;
    authority.warm = Some(Box::new(source));
    Some(authority)
}

fn sourced<'v>(written: &'v Written, layout: &'v Layout) -> Sourced<'v> {
    Sourced {
        layout,
        named: written.named,
        cut: written.record.cut,
        ancestry: written.record.ancestry.as_slice(),
    }
}

/// `serving` attaches [`storage`]'s volume warm over `written`'s media.
fn serving<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    written: &Written,
) -> (TestVolume<'s, 'a>, SimControl) {
    let authority = authority(written, layout(), None).expect("the record names a checkpoint");
    attach_under_clock(
        storage,
        arena,
        &written.media,
        authority,
        ScriptedClock::trusted(),
    )
    .expect("the fixture's composition attaches")
}

fn driver(written: &Written, queue_depth: u32) -> (SimDisk, SimControl) {
    let config = SimConfig {
        queue_depth,
        ..config_for(7)
    };
    sim_attached(config, Rc::clone(&written.media), facts(BUFFER))
}

fn wide_of(kind: DeviceKind, written: &Written, queue_depth: u32) -> SimDisk {
    let config = SimConfig {
        queue_depth,
        max_transfer: 262_144,
        ..config_for(7)
    };
    let facts = AttachFacts {
        kind,
        ..facts(262_144)
    };
    sim_attached(config, Rc::clone(&written.media), facts).0
}

fn reserving(disk: SimDisk, limits: ReservationLimits) -> Reserving {
    let registry = gate_fixture::registry();
    gate_fixture::reserving_as(disk, &registry, gate_fixture::own(), 1).with_limits(limits)
}

fn reserved(registrants: u32) -> ReservationLimits {
    ReservationLimits::new(registrants, 2, 100, 100).expect("valid reservation limits")
}

fn serving_under<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    written: &Written,
    limits: ReservationLimits,
) -> Volume<'s, 'a, TestPlatform, Reserving> {
    let authority =
        authority(written, layout(), Some(limits)).expect("the record names a checkpoint");
    let (disk, _control) = driver(written, u32::from(DEPTH));
    let attached = Volume::attach(
        storage,
        arena,
        reserving(disk, limits),
        ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(BUDGET),
    );
    attached
        .map_err(|(refused, _)| refused)
        .expect("the serving composition attaches")
}

fn arena_over(pools: &[PoolSpec]) -> BufferArena<TestPlatform> {
    super::super::volume_fixture::arena_of(TestPlatform::heap(4096), pools)
}

/// `clock_on` returns a provider on `scale` whose every reading is trusted.
fn clock_on(scale: ClockScale) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::on(scale);
    script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
    clock
}

fn attached_over<D: Disk>(
    (storage, arena): (&Storage<TestPlatform>, &BufferArena<TestPlatform>),
    disk: D,
    authority: ServingAuthority,
    next: &NextStart<'_>,
) -> Result<(), StartRefusal> {
    // The start attaches as the serving bring-up does: with the counts of the shape its gate returns.
    let (counts, tick) = match next.shaped {
        true => {
            let held = Composed::of(storage).shape_held(&Pooled::of(arena));
            let kind = disk.attach_facts().map(|facts| facts.kind);
            let granted = (disk.geometry(), disk.reservation_limits());
            let kept = AttachShape::admit_derived(&held, granted, kind, next.depth, &next.grant);
            let kept = kept.map_err(StartRefusal::Shape)?;
            let counts = Counts::under(storage, &kept.shape).map_err(StartRefusal::Shape)?;
            let tick = match kept.shape.table_depth < next.depth {
                true => crate::host::plan::lowered_tick(next.tick, &kept),
                false => next.tick,
            };
            (counts, tick)
        }
        false => (Counts::of(storage, next.depth), next.tick),
    };
    let mut budget = next.budget;
    let shares = next.owner_bytes + next.side_list_bytes;
    let mut lent = Some(authority);
    let attached = Volume::attach_lent(
        storage,
        arena,
        disk,
        clock_on(next.clock.scale),
        &mut lent,
        &counts,
        tick,
        (&mut budget, shares),
    );
    let volume = attached.map_err(|(refused, _)| StartRefusal::Attach(refused))?;
    let source = volume.metadata.warm_source.as_deref();
    if source.is_some_and(|(_, plan)| plan.envelope == 0) {
        return Err(UNFIT);
    }
    let charged = budget.charge(shares);
    charged.map_err(|short| StartRefusal::Attach(AttachError::Envelope(short)))
}

const UNFIT: StartRefusal = StartRefusal::Load(MetadataOutcome::Unloadable(LoadRefusal::Memory));

fn started(composition: &Composition, written: &Written) -> Result<(), StartRefusal> {
    let (disk, _control) = driver(written, composition.queue_depth);
    started_on(composition, written, disk)
}

fn started_on(
    composition: &Composition,
    written: &Written,
    disk: SimDisk,
) -> Result<(), StartRefusal> {
    let next = composition.start();
    let config = next.storage.validate().map_err(StartRefusal::Config)?;
    let index = next.index.expect("an indexed composition");
    let index = index.validate(&config).map_err(StartRefusal::Index)?;
    let buffers = next.buffers.validate().map_err(StartRefusal::Buffers)?;
    let placement = composition.placement;
    let storage = Storage::initialize_indexed(&config, index, &placement, TestPlatform::heap(PAGE))
        .map_err(|failure| StartRefusal::Init(failure.error))?;
    let mut arena_budget = next.arena_budget;
    let arena = BufferArena::initialize(&buffers, TestPlatform::heap(4096), &mut arena_budget)
        .map_err(|failure| StartRefusal::Init(failure.error))?;
    let mut authority = authority(written, layout(), Some(composition.inputs()))
        .expect("the record names a checkpoint");
    authority.clock = (composition.serving.0)();
    let parts = (&storage, &arena);
    match composition.limits {
        Some(limits) => attached_over(parts, reserving(disk, limits), authority, &next),
        None => attached_over(parts, disk, authority, &next),
    }
}

const TRUSTED: Reading = READY.reading;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Load {
    outcome: MetadataOutcome,
    live: bool,
    installed: u64,
    cause: Option<LoadCause>,
    reason: Option<ClockReason>,
}

impl Load {
    const LIVE: Self = Self {
        outcome: MetadataOutcome::Open,
        live: true,
        installed: 40,
        cause: None,
        reason: None,
    };

    fn clocked(reason: ClockReason) -> Self {
        Self {
            outcome: MetadataOutcome::Unloadable(LoadRefusal::Unrestorable),
            live: false,
            installed: 0,
            cause: Some(LoadCause::Clock),
            reason: Some(reason),
        }
    }
}

fn loaded(composition: &Composition, written: &Written, reading: Reading) -> Load {
    let next = composition.start();
    let index = next.index.expect("an indexed composition");
    let storage = storage_over(&next.storage, &index);
    let arena = arena_over(&composition.pools);
    let mut authority = authority(written, layout(), None).expect("the record names a checkpoint");
    authority.clock = (composition.serving.0)();
    let (clock, script) = ScriptedClock::on(next.clock.scale);
    script.queue(&[reading]);
    let (disk, control) = driver(written, next.queue_depth);
    let mut budget = next.budget;
    let attached = Volume::attach(
        &storage,
        &arena,
        disk,
        clock,
        authority,
        next.depth,
        next.tick,
        &mut budget,
    );
    let mut volume = attached
        .map_err(|(refused, _)| refused)
        .expect("the composition attaches");
    driven(&storage, &mut volume, &control);
    let warm = volume.recovery_record().warm;
    Load {
        outcome: volume.metadata_outcome(),
        live: volume.readiness() == crate::storage::Readiness::Live,
        installed: warm.installed,
        cause: warm.cause,
        reason: warm.reason,
    }
}

fn read_by(volume: &mut TestVolume<'_, '_>, reading: Reading) {
    let (clock, script) = ScriptedClock::with_script();
    script.queue(&[reading]);
    volume.clock = super::clock::Clock::new(clock);
    let _ = volume.portable_expiry(u64::MAX, None);
}

fn admitted(composition: &Composition, written: &Written) -> Result<(), StartRefusal> {
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, written);
    let layout = layout();
    volume.admit_start(&composition.start(), Some(sourced(written, &layout)))
}

type Change = fn(&mut Composition);

const REFUSED: &[(&str, Change, &str)] = &[
    (
        "read commands 4 to 8 at depth 8",
        |c| c.storage.volume.read_commands = 8,
        "attach",
    ),
    (
        "chunk length 8192 to 12288",
        |c| c.storage.volume.record.chunk_len = 12288,
        "attach",
    ),
    (
        "submit burst 8 to 9 at depth 8",
        |c| c.tick.submit_burst = 9,
        "attach",
    ),
    (
        "recovery input bytes to 1",
        |c| c.storage.volume.recovery.input_bytes = 1,
        "attach",
    ),
    (
        "budget to 1 byte",
        |c| c.budget = EngineBudget::new(1),
        "attach",
    ),
    (
        "metadata units 40 to 41",
        |c| {
            c.storage.volume.metadata_units = prefix() + 1;
            c.storage.volume.raw_bytes += super::super::IO_UNIT;
        },
        "attach",
    ),
    (
        "depth 8 to 9 past the device's queue",
        |c| c.depth = 9,
        "attach",
    ),
    (
        "no maintenance pool",
        |c| c.pools.retain(|pool| pool.kind != PoolKind::Maintenance),
        "attach",
    ),
    (
        "slot count to 0",
        |c| c.storage.volume.slot_count = 0,
        "validate",
    ),
    (
        "metadata cap absent",
        |c| c.storage.metadata_cap = None,
        "validate",
    ),
    (
        "index shards of 40 keys each over 64 slots",
        |c| c.shards = vec![40, 40],
        "validate",
    ),
    (
        "read buffers of 3000 bytes",
        |c| c.pools[0].buffer_len = 3000,
        "validate",
    ),
    (
        "a driver queue of 7 under a table of depth 8",
        |c| c.queue_depth = 7,
        "attach",
    ),
    (
        "reservation limits over an arena with no reservation pool",
        |c| c.limits = Some(gate_fixture::limits()),
        "attach",
    ),
    (
        "a page size of 8192 on a host whose pages hold 4096",
        |c| c.storage.page_size = 2 * PAGE,
        "initialize",
    ),
    (
        "a control home on node 3, which holds no memory",
        |c| c.placement.control_home = 3,
        "initialize",
    ),
    (
        "a volume on node 2, which the cpuset withholds",
        |c| c.storage.volume.nodes = node(2),
        "initialize",
    ),
    (
        "buffers on node 4, which the host lacks",
        |c| c.nodes = node(4),
        "initialize",
    ),
];

#[test]
fn the_check_returns_the_refusal_a_start_over_the_same_composition_returns() {
    let written = written();
    let fixture = Composition::fixture(POOLS, BUDGET);
    assert_eq!(started(&fixture, &written), Ok(()));
    assert_eq!(admitted(&fixture, &written), Ok(()));
    for (name, change, stage) in REFUSED {
        let composition = Composition::fixture(POOLS, BUDGET).changed(*change);
        let (start, check) = (
            started(&composition, &written),
            admitted(&composition, &written),
        );
        let refusal = start.expect_err(name);
        assert_eq!(check, Err(refusal), "{name}");
        assert_eq!(refusal.stage(), *stage, "{name}: {refusal:?}");
    }
}

#[test]
fn the_read_commands_and_the_chunk_length_of_the_wave_refuse_by_their_attach_errors() {
    let written = written();
    let commands = Composition::fixture(POOLS, BUDGET).changed(REFUSED[0].1);
    let refused = AttachError::ReadCommandsOutOfRange {
        read_commands: 8,
        depth: 8,
    };
    assert_eq!(
        admitted(&commands, &written),
        Err(StartRefusal::Attach(refused))
    );
    let chunk = Composition::fixture(POOLS, BUDGET).changed(REFUSED[1].1);
    let refused = AttachError::ChunkLenNotDividingBuffer {
        chunk_len: 12288,
        buffer_len: BUFFER,
    };
    assert_eq!(
        admitted(&chunk, &written),
        Err(StartRefusal::Attach(refused))
    );
    let slots = Composition::fixture(POOLS, BUDGET).changed(REFUSED[8].1);
    let refused = StartRefusal::Config(ConfigError::ZeroSlotCount);
    assert_eq!(admitted(&slots, &written), Err(refused));
    let buffers = Composition::fixture(POOLS, BUDGET).changed(REFUSED[11].1);
    let refused = BufferConfigError::MisalignedBufferLen {
        kind: PoolKind::ReadResponse,
        buffer_len: 3000,
    };
    assert_eq!(
        admitted(&buffers, &written),
        Err(StartRefusal::Buffers(refused))
    );
}

#[test]
fn a_page_size_or_a_node_the_host_refuses_is_refused_by_the_initialization_s_own_error() {
    use super::super::InitError;
    let written = written();
    let placed = |error| InitError::Placement(error);
    let cases: [(Change, InitError); 4] = [
        (
            REFUSED[14].1,
            InitError::PageSizeMismatch {
                configured: 2 * PAGE,
                actual: PAGE,
            },
        ),
        (
            REFUSED[15].1,
            placed(PlacementError::NodeWithoutMemory {
                region: Region::Root,
                node: 3,
            }),
        ),
        (
            REFUSED[16].1,
            placed(PlacementError::NodeNotAllowed {
                region: Region::Control,
                node: 2,
            }),
        ),
        (
            REFUSED[17].1,
            placed(PlacementError::NodeDoesNotExist {
                region: Region::Buffers,
                node: 4,
            }),
        ),
    ];
    for (change, error) in cases {
        let composition = Composition::fixture(POOLS, BUDGET).changed(change);
        let refused = Err(StartRefusal::Init(error));
        assert_eq!(started(&composition, &written), refused, "the start");
        assert_eq!(admitted(&composition, &written), refused, "the admission");
    }
}

#[test]
fn a_check_leaves_the_device_the_arena_and_the_storage_s_charge_as_they_were() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, control) = serving(&storage, &arena, &written);
    let layout = layout();
    let read = || {
        (
            control.driver_calls(),
            control.logged(),
            [Operation::Read, Operation::Write].map(|op| control.accepted(op)),
            Pooled::of(&arena),
            storage.engine_used(),
        )
    };
    let before = read();
    let fixture = Composition::fixture(POOLS, BUDGET);
    let source = Some(sourced(&written, &layout));
    assert_eq!(volume.admit_start(&fixture.start(), source), Ok(()));
    let refusing = Composition::fixture(POOLS, BUDGET).changed(REFUSED[0].1);
    assert!(volume.admit_start(&refusing.start(), source).is_err());
    assert_eq!(read(), before);
}

#[test]
fn the_planned_values_equal_the_values_of_the_storage_and_the_arena_they_initialize() {
    let changes: [Change; 4] = [
        |_| {},
        |c| c.storage.volume.read_commands = 2,
        |c| c.storage.volume.reserve_units = 3,
        |c| c.fills = vec![2, 6],
    ];
    for change in changes {
        let composition = Composition::fixture(POOLS, BUDGET).changed(change);
        let next = composition.start();
        let config = next
            .storage
            .validate()
            .expect("a valid storage configuration");
        let index = next.index.expect("an indexed composition");
        let index = index
            .validate(&config)
            .expect("a valid index configuration");
        let buffers = next
            .buffers
            .validate()
            .expect("a valid buffer configuration");
        let planned = (
            Composed::planned(&config, Some(&index)),
            Pooled::planned(&buffers),
        );
        let placement = PlacementConfig { control_home: 0 };
        let storage = Storage::initialize_indexed(
            &config,
            index.clone(),
            &placement,
            TestPlatform::heap(PAGE),
        )
        .expect("the storage initializes");
        let arena = BufferArena::initialize(
            &buffers,
            TestPlatform::heap(4096),
            &mut EngineBudget::new(usize::MAX),
        )
        .expect("the arena initializes");
        assert_eq!(planned, (Some(Composed::of(&storage)), Pooled::of(&arena)));
    }
}

pub(crate) fn sized(composition: &mut Composition, payload: u64, slots: usize) {
    let units = usize::try_from(payload + prefix()).expect("the plan's units");
    composition.storage.volume.raw_bytes = units * super::super::IO_UNIT;
    composition.storage.volume.slot_count = slots;
    composition.storage.volume.alloc_search_words = super::super::work_bound(payload, slots, 1);
}

fn short(member: PlanMember, serving: u64, next: u64) -> Result<(), StartRefusal> {
    Err(StartRefusal::Plan(PlanShort {
        member,
        serving,
        next,
    }))
}

#[test]
fn each_member_of_the_plan_one_step_below_the_serving_value_is_refused_with_both_values() {
    let written = written();
    let slots = Composition::fixture(POOLS, BUDGET).changed(|c| {
        sized(c, 65, 63);
        c.shards = vec![61, 61];
    });
    assert_eq!(admitted(&slots, &written), short(PlanMember::Slots, 64, 63));
    let units = Composition::fixture(POOLS, BUDGET).changed(|c| sized(c, 64, 64));
    assert_eq!(
        admitted(&units, &written),
        short(PlanMember::PayloadUnits, 65, 64)
    );
    let reserve =
        Composition::fixture(POOLS, BUDGET).changed(|c| c.storage.volume.reserve_units = 2);
    assert_eq!(
        admitted(&reserve, &written),
        short(PlanMember::Reserve, 1, 2)
    );
}

#[test]
fn a_plan_at_the_serving_values_and_a_larger_plan_are_admitted() {
    let written = written();
    let larger = Composition::fixture(POOLS, BUDGET).changed(|c| {
        sized(c, 83, 82);
        c.shards = vec![73, 73];
    });
    assert_eq!(admitted(&larger, &written), Ok(()));
    assert_eq!(started(&larger, &written), Ok(()));
    assert_eq!(
        admitted(&Composition::fixture(POOLS, BUDGET), &written),
        Ok(())
    );
}

#[test]
fn an_entry_cap_one_below_the_bound_layout_s_is_refused_and_the_bound_cap_is_admitted() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let fixture = Composition::fixture(POOLS, BUDGET);
    let bound = layout();
    let lower = Layout {
        entries: bound.entries - 1,
        ..bound
    };
    let refused = volume.admit_start(&fixture.start(), Some(sourced(&written, &lower)));
    let entries = (u64::from(bound.entries), u64::from(lower.entries));
    assert_eq!(refused, short(PlanMember::Entries, entries.0, entries.1));
    let admitted = volume.admit_start(&fixture.start(), Some(sourced(&written, &bound)));
    assert_eq!(admitted, Ok(()));
}

#[test]
fn a_chunk_length_below_or_above_the_serving_one_is_refused_where_its_own_attach_admits_it() {
    let written = written();
    let serving = u64::from(config_changed(|_| {}).volume.record.chunk_len);
    for chunk in [4096, 16384] {
        let changed = Composition::fixture(POOLS, BUDGET)
            .changed(|c| c.storage.volume.record.chunk_len = chunk);
        assert_eq!(started(&changed, &written), Ok(()), "{chunk}");
        let refused = short(PlanMember::ChunkLen, serving, u64::from(chunk));
        assert_eq!(admitted(&changed, &written), refused, "{chunk}");
    }
}

#[test]
fn a_clock_scale_other_than_the_serving_one_is_refused_where_its_own_attach_admits_it() {
    let written = written();
    let (serving, next) = (ClockScale::UtcSmeared, ClockScale::UtcStepped);
    let both = Composition::fixture(POOLS, BUDGET).changed(|c| {
        c.storage.volume.clock.scale = next;
        c.clock = ProviderShape::of(&*clock_on(next));
    });
    assert_eq!(started(&both, &written), Ok(()));
    let refused = StartRefusal::Scale { serving, next };
    assert_eq!(admitted(&both, &written), Err(refused));
    assert_eq!(refused.stage(), "plan");

    let provider = Composition::fixture(POOLS, BUDGET)
        .changed(|c| c.clock = ProviderShape::of(&*clock_on(next)));
    let attach = StartRefusal::Attach(AttachError::ClockScale {
        provider: next,
        contract: serving,
    });
    assert_eq!(admitted(&provider, &written), Err(attach));
    assert_eq!(started(&provider, &written), Err(attach));
}

#[test]
fn a_start_with_no_room_for_the_tables_is_refused_beside_an_owner_whose_volume_can_hold_shared_pages()
 {
    #[derive(Debug, PartialEq)]
    enum Own {
        NoTables,
        Tables,
        Loaded,
        Writes,
    }
    let written = written();
    let layout = layout();
    let next = |short| {
        Composition::fixture(POOLS, BUDGET).changed(|c| c.storage.volume.tails_short = short)
    };
    for own in [Own::NoTables, Own::Tables, Own::Loaded, Own::Writes] {
        let tables = own != Own::NoTables;
        let built =
            Composition::fixture(POOLS, BUDGET).changed(|c| c.storage.volume.shared_tails = tables);
        let storage = built.storage_built();
        let storage = if own == Own::Writes {
            formed(storage)
        } else {
            storage
        };
        let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
        let (volume, _control) = serving(&storage, &arena, &written);
        if own == Own::Loaded {
            let place = TailPlace::new(3).expect("a unit of the payload");
            assert!(storage.pool().tail_units().adopt(place), "premise: a row");
        }
        let asked =
            |short| volume.admit_start(&next(short).start(), Some(sourced(&written, &layout)));
        assert_eq!(asked(None), Ok(()), "{own:?}");
        for lacks_bytes in [4_097, 0] {
            let refused = StartRefusal::SharedPages { lacks_bytes };
            let expected = match own {
                Own::NoTables | Own::Tables => Ok(()),
                Own::Loaded | Own::Writes => Err(refused),
            };
            assert_eq!(asked(Some(lacks_bytes)), expected, "{own:?}");
            assert_eq!(refused.stage(), "load");
        }
    }
}

#[test]
fn a_slot_count_one_above_the_bound_layout_s_entry_cap_is_refused_and_the_cap_itself_is_admitted() {
    let written = written();
    let cap = layout().entries as usize;
    let plan = |slots: usize| {
        Composition::fixture(POOLS, BUDGET).changed(|c| {
            sized(c, slots as u64 + 1, slots);
            c.shards = vec![crate::index::shard_room(slots, 2); 2];
        })
    };
    assert_eq!(admitted(&plan(cap), &written), Ok(()));
    assert_eq!(started(&plan(cap + 1), &written), Ok(()));
    let refused = StartRefusal::PastCap {
        slots: cap as u64 + 1,
        entry_cap: cap as u64,
    };
    assert_eq!(admitted(&plan(cap + 1), &written), Err(refused));
    assert_eq!(refused.stage(), "plan");

    let past = plan(cap + 1);
    let (storage, arena) = (
        past.storage_built(),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let unchanged = volume.admit_start(&past.start(), source);
    assert_eq!(unchanged, Ok(()), "a serving slot count past the cap");
    let more = volume.admit_start(&plan(cap + 2).start(), source);
    assert_eq!(more, Ok(()), "one slot above a serving count past the cap");
}

#[test]
fn a_slot_count_that_the_serving_storage_already_holds_above_the_entry_cap_is_admitted() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let fixture = Composition::fixture(POOLS, BUDGET);
    let slots = fixture.storage.volume.slot_count;
    let below = Layout {
        entries: slots as u32 - 1,
        ..layout()
    };
    let authority = authority(&written, below, None).expect("the record names a checkpoint");
    let (media, clock) = (&written.media, ScriptedClock::trusted());
    let (volume, _control) = attach_under_clock(&storage, &arena, media, authority, clock)
        .expect("the fixture's composition attaches one slot above the entry cap");
    let source = Some(sourced(&written, &below));
    assert_eq!(volume.admit_start(&fixture.start(), source), Ok(()));

    let more = Composition::fixture(POOLS, BUDGET).changed(|c| {
        sized(c, slots as u64 + 2, slots + 1);
        c.shards = vec![crate::index::shard_room(slots + 1, 2); 2];
    });
    assert_eq!(
        volume.admit_start(&more.start(), source),
        Ok(()),
        "the serving slot count passes the cap, so one more slot newly passes nothing"
    );
}

#[test]
fn a_lower_shard_limit_or_another_enabled_shard_count_is_refused_under_an_unchanged_plan() {
    let written = written();
    let one = |limit: usize| {
        Composition::fixture(POOLS, BUDGET).changed(|c| {
            (c.shards, c.fills) = (vec![limit], vec![4]);
        })
    };
    let third = Composition::fixture(POOLS, BUDGET).changed(|c| {
        let slots = c.storage.volume.slot_count;
        (c.shards, c.fills) = (vec![crate::index::shard_room(slots, 3); 3], vec![3, 3, 2]);
        c.storage.volume.recovery.jobs += 1;
        c.storage.volume.recovery.adopt += 1;
    });
    assert_eq!(
        started(&third, &written),
        Ok(()),
        "a job for the third shard"
    );
    let more = short(PlanMember::Shards, 2, 3);
    assert_eq!(admitted(&third, &written), more, "a third shard");

    let (storage, arena) = (
        one(64).storage_built(),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let lower = one(63);
    assert_eq!(started(&lower, &written), Ok(()));
    let admitted = volume.admit_start(&lower.start(), source);
    assert_eq!(admitted, short(PlanMember::ShardLimit(0), 64, 63));

    let two = Composition::fixture(POOLS, BUDGET);
    assert_eq!(started(&two, &written), Ok(()));
    assert_eq!(
        volume.admit_start(&two.start(), source),
        short(PlanMember::Shards, 1, 2),
        "one shard more than the serving index enables"
    );
    assert_eq!(volume.admit_start(&one(64).start(), source), Ok(()));
}

#[test]
fn an_index_whose_every_shard_holds_the_serving_slot_count_is_admitted_and_loads_the_pool() {
    let written = written();
    let one = Composition::fixture(POOLS, BUDGET).changed(|c| {
        (c.shards, c.fills) = (vec![64], vec![4]);
    });
    assert_eq!(started(&one, &written), Ok(()));
    assert_eq!(loaded(&one, &written, TRUSTED), Load::LIVE);
    assert_eq!(admitted(&one, &written), Ok(()));

    let below = Composition::fixture(POOLS, BUDGET).changed(|c| {
        (c.shards, c.fills) = (vec![63], vec![4]);
    });
    assert_eq!(started(&below, &written), Ok(()));
    let fewer = short(PlanMember::Shards, 2, 1);
    assert_eq!(admitted(&below, &written), fewer, "a shard one below 64");
    let raised = Composition::fixture(POOLS, BUDGET).changed(|c| {
        sized(c, 83, 82);
        (c.shards, c.fills) = (vec![82], vec![4]);
    });
    assert_eq!(admitted(&raised, &written), Ok(()), "one shard of 82");

    let wider = Composition::fixture(POOLS, BUDGET).changed(|c| {
        sized(c, 83, 82);
        (c.shards, c.fills) = (vec![64], vec![4]);
    });
    let held = admitted(&wider, &written);
    assert_eq!(held, Ok(()), "one shard of the serving 64 slots under 82");
}

fn chain_short(
    member: ChainMember,
    serving: (usize, usize),
    next: (usize, usize),
) -> Result<(), StartRefusal> {
    let ratio = |(numerator, denominator)| crate::index::Ratio {
        numerator,
        denominator,
    };
    Err(StartRefusal::Chain(ChainShort {
        member,
        serving: ratio(serving),
        next: ratio(next),
    }))
}

#[test]
fn a_composition_with_less_chain_room_than_the_serving_index_is_refused_where_its_own_attach_admits_it()
 {
    let written = written();
    let dense: Change = |c| c.chain.load = (9, 10);
    let unreserved: Change = |c| c.chain.overflow = (0, 1);
    let shallow: Change = |c| c.chain.depth = 0;
    let one_dense: Change = |c| {
        (c.shards, c.fills) = (vec![64], vec![4]);
        c.chain = Chain {
            load: (9, 10),
            overflow: (0, 1),
            depth: 0,
        };
    };
    let one_unreserved: Change = |c| {
        (c.shards, c.fills) = (vec![64], vec![4]);
        c.chain.overflow = (0, 1);
    };
    let load = chain_short(ChainMember::Load, (1, 2), (9, 10));
    let overflow = chain_short(ChainMember::Overflow, (1, 1), (0, 1));
    let depth = chain_short(ChainMember::Depth, (1, 1), (0, 1));
    for (change, refused) in [
        (dense, load),
        (unreserved, overflow),
        (shallow, depth),
        (one_dense, load),
        (one_unreserved, overflow),
    ] {
        let composition = Composition::fixture(POOLS, BUDGET).changed(change);
        assert_eq!(started(&composition, &written), Ok(()), "{refused:?}");
        assert_eq!(admitted(&composition, &written), refused);
        assert_eq!(refused.map_err(|refusal| refusal.stage()), Err("plan"));
    }
    let restated: Change = |c| c.chain.load = (2, 4);
    let sparse: Change = |c| c.chain.load = (1, 4);
    let reserved: Change = |c| c.chain.overflow = (3, 2);
    let deep: Change = |c| c.chain.depth = 2;
    for change in [restated, sparse, reserved, deep] {
        let composition = Composition::fixture(POOLS, BUDGET).changed(change);
        assert_eq!(started(&composition, &written), Ok(()));
        assert_eq!(admitted(&composition, &written), Ok(()));
    }
}

#[test]
fn a_record_the_restart_s_own_checks_refuse_is_refused_ahead_of_the_composition() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let fixture = Composition::fixture(POOLS, BUDGET);
    let (layout, bytes) = (layout(), true);
    let named = |slot: u32, units: u32| ShardRecord {
        checkpoint: Some(NamedCheckpoint {
            slot,
            units,
            ..written.named
        }),
        ..written.record
    };
    let admit = |record: &ShardRecord| volume.admit_restart(&fixture.start(), record, bytes);
    assert_eq!(admit(&written.record), Ok(()));
    let (past_slots, past_units) = (
        named(layout.slots, written.named.units),
        named(written.named.slot, layout.slot_units + 1),
    );
    assert_eq!(admit(&past_slots), Err(StartRefusal::Named));
    assert_eq!(admit(&past_units), Err(StartRefusal::Named));
    assert_eq!(admit(&named(layout.slots - 1, layout.slot_units)), Ok(()));
    assert_eq!(StartRefusal::Named.stage(), "shard-record");

    let empty = crate::storage::cache::coverage::page_len(0) as u32;
    let capped = |page_cap: u32| ShardRecord {
        page_cap: std::num::NonZeroU32::new(page_cap).expect("a nonzero page cap"),
        ..written.record
    };
    assert_eq!(admit(&capped(empty)), Ok(()));
    assert_eq!(admit(&capped(empty - 1)), Err(StartRefusal::PageCap));
    let cold = ShardRecord {
        checkpoint: None,
        ..capped(empty - 1)
    };
    assert_eq!(admit(&cold), Err(StartRefusal::PageCap), "no checkpoint");

    let unsized_ = volume.admit_restart(&fixture.start(), &written.record, false);
    assert_eq!(unsized_, Err(StartRefusal::Unsized));
    let cold = ShardRecord {
        checkpoint: None,
        ..written.record
    };
    assert_eq!(volume.admit_restart(&fixture.start(), &cold, false), Ok(()));
    let prefixed = Composition::fixture(POOLS, BUDGET).changed(|c| {
        c.storage.volume.metadata_units = prefix() + 1;
        c.storage.volume.raw_bytes += super::super::IO_UNIT;
    });
    let named_slot = |refused: Result<(), StartRefusal>| {
        let slot = Err(StartRefusal::Attach(AttachError::NamedSlot {
            units: prefix(),
            metadata_units: prefix() + 1,
        }));
        refused == slot
    };
    let warm = volume.admit_restart(&prefixed.start(), &written.record, bytes);
    assert!(named_slot(warm), "{warm:?}");
    let cold = volume.admit_restart(&prefixed.start(), &cold, false);
    assert!(!named_slot(cold), "{cold:?}");
}

#[test]
fn a_warm_start_whose_index_routes_no_shard_is_refused_by_the_load_s_own_outcome() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let layout = layout();
    let source = Some(sourced(&written, &layout));

    let disabled = Composition::fixture(POOLS, BUDGET).changed(|c| {
        (c.shards, c.fills) = (vec![0, 0], vec![0, 0]);
    });
    let limits = StartRefusal::Load(MetadataOutcome::Unloadable(LoadRefusal::Limits));
    assert_eq!(volume.admit_start(&disabled.start(), source), Err(limits));
    assert_eq!(limits.stage(), "load");
    let load = loaded(&disabled, &written, TRUSTED);
    let unrouted = MetadataOutcome::Unloadable(LoadRefusal::Limits);
    assert_eq!((load.outcome, load.installed), (unrouted, 0), "{load:?}");

    let fixture = Composition::fixture(POOLS, BUDGET);
    let unindexed = NextStart {
        index: None,
        ..fixture.start()
    };
    let failed = StartRefusal::Load(MetadataOutcome::MetadataFailed);
    assert_eq!(volume.admit_start(&unindexed, source), Err(failed));
    assert_eq!(
        volume.admit_start(&unindexed, None),
        short(PlanMember::Shards, 2, 0),
        "a cold start names no load"
    );
    assert_eq!(volume.admit_start(&fixture.start(), source), Ok(()));
}

#[test]
fn a_storage_or_arena_budget_one_byte_below_its_charge_is_refused_by_the_initialization_s_own_error()
 {
    use super::super::InitError;
    let written = written();
    let fixture = Composition::fixture(POOLS, BUDGET);
    let next = fixture.start();
    let config = next.storage.validate().expect("a valid configuration");
    let index = next.index.expect("an indexed composition");
    let index = index.validate(&config).expect("a valid index");
    let storage = crate::storage::StorageCharges::of(&config, Some(&index))
        .ok()
        .and_then(|charges| charges.total())
        .expect("the storage's charge");
    let buffers = next.buffers.validate().expect("a valid arena");
    let arena = buffers.charge();
    type Budgeted = (&'static str, fn(&mut Composition, usize), usize);
    let changes: [Budgeted; 2] = [
        (
            "storage",
            |c, bytes| c.storage.engine_budget = bytes,
            storage,
        ),
        (
            "arena",
            |c, bytes| c.arena_budget = EngineBudget::new(bytes),
            arena,
        ),
    ];
    for (part, change, charge) in changes {
        let at = Composition::fixture(POOLS, BUDGET).changed(|c| change(c, charge));
        assert_eq!(started(&at, &written), Ok(()), "{part}");
        assert_eq!(admitted(&at, &written), Ok(()), "{part}");
        let below = Composition::fixture(POOLS, BUDGET).changed(|c| change(c, charge - 1));
        let refused = started(&below, &written);
        assert!(
            matches!(refused, Err(StartRefusal::Init(InitError::Envelope(_)))),
            "{part}: {refused:?}"
        );
        assert_eq!(admitted(&below, &written), refused, "{part}");
        assert_eq!(refused.expect_err("a refusal").stage(), "initialize");
    }
}

pub(crate) fn least(top: usize, admits: impl Fn(usize) -> bool) -> usize {
    let (mut refused, mut least) = (0, top);
    assert!(admits(least), "a budget of {top} bytes");
    assert!(!admits(refused), "a budget of no byte");
    while least - refused > 1 {
        let middle = refused + (least - refused) / 2;
        match admits(middle) {
            true => least = middle,
            false => refused = middle,
        }
    }
    least
}

fn least_budget(composed: impl Fn(usize) -> Composition, written: &Written) -> usize {
    least(BUDGET, |budget| started(&composed(budget), written).is_ok())
}

#[test]
fn a_budget_short_by_the_owner_s_share_or_the_side_list_alone_refuses_the_next_start() {
    let written = written();
    let warm = least_budget(|budget| Composition::fixture(POOLS, budget), &written);
    let sharing = |owner: usize, side: usize, budget: usize| {
        Composition::fixture(POOLS, budget)
            .changed(|c| (c.owner_bytes, c.side_list_bytes) = (owner, side))
    };
    for (owner, side) in [(4_096, 0), (0, 512), (4_096, 512)] {
        let held = sharing(owner, side, warm + owner + side);
        assert_eq!(started(&held, &written), Ok(()), "{owner} and {side}");
        assert_eq!(admitted(&held, &written), Ok(()), "{owner} and {side}");
        let short = sharing(owner, side, warm + owner + side - 1);
        assert_eq!(started(&short, &written), Err(UNFIT), "{owner} and {side}");
        assert_eq!(admitted(&short, &written), Err(UNFIT), "{owner} and {side}");
    }
    for (owner, side) in [(warm, 0), (0, warm), (2 * warm, 0)] {
        let neither = sharing(owner, side, warm);
        for refused in [started(&neither, &written), admitted(&neither, &written)] {
            assert!(
                matches!(refused, Err(StartRefusal::Attach(AttachError::Envelope(_)))),
                "{owner} and {side}: {refused:?}"
            );
        }
    }
}

#[test]
fn a_serving_clock_wider_than_the_serving_authority_s_is_charged_at_its_own_size() {
    let written = written();
    let wide = |budget: usize| {
        Composition::fixture(POOLS, budget).changed(|c| c.serving = (wide_clock, wide_clock()))
    };
    let admits = least_budget(wide, &written);
    let refused = admits - 1;
    assert_eq!(admitted(&wide(admits), &written), Ok(()));
    let short = started(&wide(refused), &written);
    assert_eq!(short, Err(UNFIT), "one byte below the warm plan");
    assert_eq!(admitted(&wide(refused), &written), short);
    let narrow = Composition::fixture(POOLS, refused);
    assert_eq!(started(&narrow, &written), Ok(()), "a zero-sized clock");
    assert_eq!(admitted(&narrow, &written), Ok(()));
}

#[test]
fn a_composition_that_departs_from_the_granted_shape_is_refused_by_the_shape_s_own_check() {
    let written = written();
    let chunk = config_changed(|_| {}).volume.record.chunk_len;
    let shape = AttachShape::select(BUFFER, chunk).expect("a grant whose buffer holds the chunk");
    assert_ne!(
        shape,
        AttachShape::EBS,
        "the fixture device grants one buffer"
    );
    let shaped = || {
        Composition::fixture(POOLS, BUDGET).changed(|c| {
            let volume = &mut c.storage.volume;
            (volume.read_ops, volume.read_commands) = (shape.read_ops, shape.read_commands);
            volume.read_ahead = shape.read_ahead;
            (c.depth, c.queue_depth) = (shape.table_depth, u32::from(shape.table_depth));
            c.shaped = true;
        })
    };
    assert_eq!(started(&shaped(), &written), Ok(()));
    assert_eq!(admitted(&shaped(), &written), Ok(()));

    let unshaped = shaped().changed(|c| {
        c.storage.volume.read_ops += 1;
        c.shaped = false;
    });
    assert_eq!(started(&unshaped, &written), Ok(()), "the attach admits it");
    let departs = shaped().changed(|c| c.storage.volume.read_ops += 1);
    let refused = StartRefusal::Shape(ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held: shape.read_ops + 1,
        shape: shape.read_ops,
    });
    assert_eq!(started(&departs, &written), Err(refused));
    assert_eq!(admitted(&departs, &written), Err(refused));
    assert_eq!(refused.stage(), "attach");

    let shallow = shaped().changed(|c| c.queue_depth -= 1);
    let refused = StartRefusal::Shape(ShapeRefusal::Table(TableError::DepthExceedsDevice {
        depth: shape.table_depth,
        queue_depth: u32::from(shape.table_depth) - 1,
    }));
    assert_eq!(started(&shallow, &written), Err(refused));
    assert_eq!(admitted(&shallow, &written), Err(refused));

    let tall = shaped().changed(|c| c.storage.volume.record.chunk_len = 2 * BUFFER);
    let refused = StartRefusal::Shape(ShapeRefusal::HeaderFit {
        granted: BUFFER,
        chunk: 2 * BUFFER,
    });
    assert_eq!(started(&tall, &written), Err(refused));
    assert_eq!(admitted(&tall, &written), Err(refused));

    for kind in [DeviceKind::Nvme, DeviceKind::Hdd] {
        let (storage, arena) = (storage(1), arena_over(&shaped().pools));
        let sealed = AttachFacts {
            kind,
            ..facts(BUFFER)
        };
        let (disk, _control) = sim_attached(config_for(7), Rc::clone(&written.media), sealed);
        let refused =
            AttachShape::admit_serving(&storage, &arena, &disk, DEPTH, &HostGrant::UNSTATED).err();
        assert_eq!(
            refused,
            Some(ShapeRefusal::Kind(kind)),
            "the gate's own rule"
        );
        let authority = authority(&written, layout(), None).expect("the record names a checkpoint");
        let clock = ScriptedClock::trusted();
        let mut budget = EngineBudget::new(BUDGET);
        let attached = Volume::attach(
            &storage,
            &arena,
            disk,
            clock,
            authority,
            DEPTH,
            TICK,
            &mut budget,
        );
        let volume = attached
            .map_err(|(refused, _)| refused)
            .expect("the kind attaches");
        let bound = layout();
        let admit =
            |next: &Composition| volume.admit_start(&next.start(), Some(sourced(&written, &bound)));
        assert_eq!(
            admit(&shaped()),
            Err(StartRefusal::Shape(ShapeRefusal::Kind(kind)))
        );
        assert_eq!(
            admit(&shaped().changed(|c| c.shaped = false)),
            Ok(()),
            "{kind}"
        );
    }
}

#[test]
fn a_restart_over_a_device_of_a_262_144_grant_is_admitted_in_the_shape_of_the_device_s_kind_alone()
{
    let written = written();
    let shaped = |commands, read_ahead, buffer, depth, join| {
        let pools = specs_with((4, buffer), (9, buffer), maintenance_len(), 0);
        Composition::over(pools, BUDGET).changed(|c| {
            let volume = &mut c.storage.volume;
            (volume.read_ops, volume.read_commands) = (8, commands);
            volume.read_ahead = read_ahead;
            volume.write_join = join;
            (c.depth, c.queue_depth) = (depth, u32::from(depth));
            c.shaped = true;
        })
    };
    let departs = |held, shape| {
        Err(StartRefusal::Shape(ShapeRefusal::Departs {
            member: ShapeMember::ReadCommands,
            held,
            shape,
        }))
    };
    for (kind, of_nvme, of_ebs) in [
        (DeviceKind::Nvme, Ok(()), departs(8, 16)),
        (DeviceKind::Ebs, departs(16, 8), Ok(())),
    ] {
        let (storage, arena) = (
            storage(1),
            super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
        );
        let authority = authority(&written, layout(), None).expect("the record names a checkpoint");
        let attached = Volume::attach(
            &storage,
            &arena,
            wide_of(kind, &written, u32::from(DEPTH)),
            ScriptedClock::trusted(),
            authority,
            DEPTH,
            TICK,
            &mut EngineBudget::new(BUDGET),
        );
        let volume = attached.map_err(|(refused, _)| refused);
        let volume = volume.expect("the serving composition attaches");
        let layout = layout();
        for (next, expected) in [
            (shaped(16, 1, 131_072, 24, 131_072), of_nvme),
            (shaped(8, 0, 262_144, 16, 262_144), of_ebs),
        ] {
            let disk = wide_of(kind, &written, next.queue_depth);
            let started = started_on(&next, &written, disk);
            assert_eq!(started, expected, "{kind}: the start");
            let _selected = crate::storage::device::assume_label(kind);
            let admitted = volume.admit_start(&next.start(), Some(sourced(&written, &layout)));
            assert_eq!(admitted, expected, "{kind}: the admission of that start");
        }
    }
}

/// A start is judged by the queue its own driver keeps, whatever table the serving volume holds. The serving
/// volume stands over a table of 8. Under 256,000 operations a second, 64 MiB of read buffers and 24 MiB of
/// write buffers, a start with no Reports asks the shape of its kind's queue of 192: 191 slots beside the
/// metadata command, 128 GETs that 256 buffers back and 63 writes. On a driver that keeps 192 commands it
/// attaches with that shape. On one that keeps 64 it attaches with the counts of 64, which leave 63 slots, 15
/// for the writes and 48 reads: the start itself attaches, and the admission passes. A start composed for the
/// lower counts is refused by its read operations on either driver, since a start's storage holds what it
/// asked. An admission that derived from the serving driver's queue of 8 would refuse each of them, and one
/// that held a start on 64 commands to the table of 192 would refuse it for the device.
#[test]
fn a_start_on_a_smaller_queue_attaches_with_that_queue_s_counts_and_is_admitted() {
    let departs = Err(StartRefusal::Shape(ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held: 48,
        shape: 128,
    }));
    let (asked, lower) = ((128, 192), (48, 64));
    starts_and_is_admitted_alike(
        RATED,
        &[
            (asked, 192, TICK, Ok(())),
            (asked, 64, TICK, Ok(())),
            (lower, 64, TICK, departs),
            (lower, 192, TICK, departs),
        ],
    );
}

#[test]
fn a_start_whose_poll_takes_its_table_is_admitted_on_a_smaller_queue_where_its_bring_up_attaches() {
    let asked = (128, 192);
    starts_and_is_admitted_alike(
        RATED,
        &[
            (asked, 192, bursts(192), Ok(())),
            (asked, 64, bursts(192), Ok(())),
            (asked, 192, bursts(193), above_the_table(193, 192)),
            (asked, 15, bursts(192), below_the_table(15, 16)),
        ],
    );
}

#[test]
fn a_restart_of_hdd_that_asks_48_commands_is_admitted_on_queues_of_24_and_16_under_bursts_of_48() {
    let (asked, hdd) = ((8, 48), (DeviceKind::Hdd, 0, 262_144, 262_144));
    starts_and_is_admitted_alike(
        (hdd, granted(16 << 20, 24 << 20)),
        &[
            (asked, 48, bursts(48), Ok(())),
            (asked, 24, bursts(48), Ok(())),
            (asked, 16, bursts(48), Ok(())),
            (asked, 15, bursts(48), below_the_table(15, 16)),
            (asked, 48, bursts(49), above_the_table(49, 48)),
        ],
    );
}

#[test]
fn a_restart_of_nvme_that_asks_192_commands_is_admitted_on_queues_of_96_48_and_24_under_bursts_of_192()
 {
    let (asked, nvme) = ((168, 192), (DeviceKind::Nvme, 1, 131_072, 131_072));
    starts_and_is_admitted_alike(
        (nvme, granted(36 << 20, 8 << 20)),
        &[
            (asked, 192, bursts(192), Ok(())),
            (asked, 96, bursts(192), Ok(())),
            (asked, 48, bursts(192), Ok(())),
            (asked, 24, bursts(192), Ok(())),
            (asked, 23, bursts(192), below_the_table(23, 24)),
            (asked, 192, bursts(193), above_the_table(193, 192)),
        ],
    );
}

fn bursts(burst: u32) -> TickConfig {
    TickConfig {
        submit_burst: burst,
        terminal_burst: burst,
        ..TICK
    }
}

fn above_the_table(burst: u32, depth: u16) -> Result<(), StartRefusal> {
    Err(StartRefusal::Attach(AttachError::BurstAboveDepth {
        burst,
        depth,
    }))
}

fn below_the_table(derived: u32, today: u32) -> Result<(), StartRefusal> {
    Err(StartRefusal::Shape(ShapeRefusal::BelowToday {
        member: ShapeMember::TableDepth,
        derived,
        today,
    }))
}

fn granted(read_bytes: u64, write_bytes: u64) -> HostGrant {
    HostGrant {
        read_bytes,
        write_bytes,
        clients: 2,
        ..HostGrant::UNSTATED
    }
}

type QueueRow = ((u32, u16), u32, TickConfig, Result<(), StartRefusal>);

type AskedShape = ((DeviceKind, u8, u32, u32), HostGrant);

const RATED: AskedShape = (
    (DeviceKind::Ebs, 0, 262_144, 262_144),
    HostGrant {
        read_bytes: 64 << 20,
        write_bytes: 24 << 20,
        operations: Some(256_000),
        bytes: None,
        clients: 2,
        extents: 1,
        open_writes: None,
        free_slots: None,
        owners: 1,
    },
);

fn shaped_next(
    ((_, ahead, buffer, join), grant): AskedShape,
    (reads, depth): (u32, u16),
    queue: u32,
    tick: TickConfig,
    budget: usize,
) -> Composition {
    let pools = specs_with((4, buffer), (9, buffer), maintenance_len(), 0);
    Composition::over(pools, budget).changed(|c| {
        let volume = &mut c.storage.volume;
        (volume.read_ops, volume.read_commands, volume.read_ahead) = (reads, reads, ahead);
        volume.write_join = join;
        (c.depth, c.queue_depth, c.grant) = (depth, queue, grant);
        (c.shaped, c.tick) = (true, tick);
    })
}

fn over_a_table_of_eight(
    kind: DeviceKind,
    written: &Written,
    judged: impl FnOnce(&TestVolume<'_, '_>),
) {
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let authority = authority(written, layout(), None).expect("the record names a checkpoint");
    let attached = Volume::attach(
        &storage,
        &arena,
        wide_of(kind, written, u32::from(DEPTH)),
        ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(BUDGET),
    );
    let volume = attached.map_err(|(refused, _)| refused);
    judged(&volume.expect("the serving composition attaches"));
}

fn starts_and_is_admitted_alike(asked: AskedShape, rows: &[QueueRow]) {
    let written = written();
    let kind = asked.0.0;
    over_a_table_of_eight(kind, &written, |volume| {
        let layout = layout();
        for &(members, queue, tick, expected) in rows {
            let next = shaped_next(asked, members, queue, tick, BUDGET);
            let disk = wide_of(kind, &written, queue);
            let started = started_on(&next, &written, disk);
            let burst = tick.submit_burst;
            assert_eq!(
                started, expected,
                "{kind}: the start on a queue of {queue} with a poll of {burst}"
            );
            let _selected = crate::storage::device::assume_label(kind);
            let admitted = volume.admit_start(&next.start(), Some(sourced(&written, &layout)));
            assert_eq!(admitted, expected, "the admission of that start");
        }
    });
}

#[test]
fn a_start_that_states_the_table_it_asks_as_its_driver_s_queue_is_refused_for_memory_where_it_attaches()
 {
    let written = written();
    let bursts = TickConfig {
        submit_burst: 192,
        terminal_burst: 192,
        ..TICK
    };
    let stating = |queue: u32, budget: usize| shaped_next(RATED, (128, 192), queue, bursts, budget);
    let on = |queue: u32, next: &Composition| {
        started_on(next, &written, wide_of(DeviceKind::Ebs, &written, queue))
    };
    let on_64 = |next: &Composition| on(64, next);
    let least_of_64 = least(BUDGET, |budget| on_64(&stating(64, budget)).is_ok());
    let least_of_192 = least(BUDGET, |budget| on(192, &stating(192, budget)).is_ok());
    assert!(
        least_of_64 < least_of_192,
        "the counts of 64 commands charge less than those of 192: {least_of_64} and {least_of_192}"
    );
    over_a_table_of_eight(DeviceKind::Ebs, &written, |volume| {
        let layout = layout();
        let _selected = crate::storage::device::assume_label(DeviceKind::Ebs);
        let admitted = |next: &Composition| {
            volume.admit_start(&next.start(), Some(sourced(&written, &layout)))
        };
        let (kept, asked) = (stating(64, least_of_64), stating(192, least_of_64));
        assert_eq!(on_64(&kept), Ok(()), "the start over 64 commands");
        assert_eq!(admitted(&kept), Ok(()), "the start that states 64");
        assert_eq!(
            on_64(&asked),
            Ok(()),
            "the start reads its driver itself, whatever queue its composition states"
        );
        let refused = admitted(&asked);
        assert!(
            matches!(refused, Err(StartRefusal::Attach(AttachError::Envelope(_)))),
            "the start that states 192: {refused:?}"
        );
    });
}

/// The counts an attach takes stand at or under its storage's. A shape of the storage's own read share gives
/// its counts, and so does one of fewer read operations and commands. A shape with one read operation, one
/// read command or one command ahead more than the storage holds is refused by that member, with the storage's
/// count as the one held: an attach over such counts would run more reads than its storage was built for.
#[test]
fn the_counts_of_an_attach_are_refused_where_one_passes_the_storage_s() {
    let storage = storage(1);
    let own = AttachShape {
        read_ops: storage.read_ops,
        read_commands: storage.read_commands,
        read_ahead: storage.read_ahead,
        table_depth: DEPTH,
        ..AttachShape::EBS
    };
    assert_eq!(
        Counts::under(&storage, &own),
        Ok(Counts::of(&storage, DEPTH))
    );
    let fewer = AttachShape {
        read_commands: own.read_commands - 1,
        table_depth: DEPTH - 1,
        ..own
    };
    let under = Counts::under(&storage, &fewer).expect("counts under the storage's");
    assert_eq!(under.depth(), DEPTH - 1);
    let departs = |member, held| {
        Err(ShapeRefusal::Departs {
            member,
            held,
            shape: held + 1,
        })
    };
    let more_ops = AttachShape {
        read_ops: own.read_ops + 1,
        ..own
    };
    assert_eq!(
        Counts::under(&storage, &more_ops),
        departs(ShapeMember::ReadOps, own.read_ops)
    );
    let more_commands = AttachShape {
        read_commands: own.read_commands + 1,
        ..own
    };
    assert_eq!(
        Counts::under(&storage, &more_commands),
        departs(ShapeMember::ReadCommands, own.read_commands)
    );
    let more_ahead = AttachShape {
        read_ahead: own.read_ahead + 1,
        ..own
    };
    assert_eq!(
        Counts::under(&storage, &more_ahead),
        departs(ShapeMember::ReadAhead, u32::from(own.read_ahead))
    );
}

pub(crate) fn capped(config: &mut StorageConfig, metadata: usize, body: usize) {
    (config.metadata_cap, config.body_cap) = (Some(metadata), body);
    config.volume.alloc_search_words = super::super::work_bound(65, 64, 64);
}

struct Asked {
    uncounted: Result<(), StartRefusal>,
    counted: Result<(), StartRefusal>,
    calls: usize,
}

fn asked(serving: (usize, usize), bodies: &[usize], next: (usize, usize)) -> Asked {
    let written = written();
    let storage = storage_changed(|config| capped(config, serving.0, serving.1));
    let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
    let mut dev = cold(&storage, &arena);
    for (at, body) in bodies.iter().enumerate() {
        let filled = published(&storage, &mut dev, (at as u8 + 1, *body));
        assert_eq!(filled, Ok(()), "member {at}");
    }
    let composition = Composition::fixture(POOLS, BUDGET)
        .changed(|composition| capped(&mut composition.storage, next.0, next.1));
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let uncounted = dev.volume.admit_start(&composition.start(), source);
    let Err(StartRefusal::Uncounted { next_units }) = uncounted else {
        return Asked {
            uncounted,
            counted: uncounted,
            calls: 0,
        };
    };
    let mut count = MemberCount::over(next_units);
    let mut calls = 1;
    while dev.volume.count_members(&mut count) == Counted::More {
        calls += 1;
    }
    let start = NextStart {
        counted: Some(count),
        ..composition.start()
    };
    Asked {
        uncounted,
        counted: dev.volume.admit_start(&start, source),
        calls,
    }
}

fn record_short(members: u64, largest: (u64, u64), next: (u64, u64)) -> Result<(), StartRefusal> {
    Err(StartRefusal::Record(RecordShort {
        members,
        largest_units: largest.0,
        largest_bytes: Some(largest.1),
        next_units: next.0,
        next_bytes: next.1,
    }))
}

#[test]
fn a_body_cap_one_unit_below_a_member_is_refused_with_the_count_and_both_figures_and_the_cap_at_its_edge_is_admitted()
 {
    let serving = (16, 3 * super::super::IO_UNIT);
    let bodies = [40, 5000, 9000];
    let unchanged = asked(serving, &bodies, serving);
    assert_eq!((unchanged.uncounted, unchanged.calls), (Ok(()), 0));

    let edge = asked(serving, &bodies, (16, 8061));
    let uncounted = StartRefusal::Uncounted { next_units: 3 };
    assert_eq!(edge.uncounted, Err(uncounted));
    assert_eq!(uncounted.stage(), "record");
    assert_eq!((edge.counted, edge.calls), (Ok(()), 4));
    let below = asked(serving, &bodies, (16, 8060));
    assert_eq!(below.counted, record_short(1, (3, 9004), (2, 8076)));
    assert_eq!(below.counted.unwrap_err().stage(), "record");

    let edge = asked(serving, &bodies, (16, 3965));
    assert_eq!(edge.counted, record_short(1, (3, 9004), (2, 3981)));
    let below = asked(serving, &bodies, (16, 3964));
    assert_eq!(below.counted, record_short(2, (3, 9004), (1, 3980)));
    assert_eq!(below.calls, 4);
}

#[test]
fn a_metadata_cap_one_unit_below_a_member_is_refused_with_the_count_and_both_figures_and_the_cap_at_its_edge_is_admitted()
 {
    let serving = (5000, 3977);
    let bodies = [40, 3977];
    let edge = asked(serving, &bodies, (4, 3977));
    assert_eq!(
        edge.uncounted,
        Err(StartRefusal::Uncounted { next_units: 2 })
    );
    assert_eq!((edge.counted, edge.calls), (Ok(()), 4));
    let below = asked(serving, &bodies, (3, 3977));
    assert_eq!(
        below.uncounted,
        Err(StartRefusal::Uncounted { next_units: 1 })
    );
    assert_eq!(below.counted, record_short(1, (2, 3981), (1, 3980)));
}

fn published<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut super::super::volume_fixture::Device<'s, '_>,
    (n, body): (u8, usize),
) -> Result<(), super::warm_sim::FillRefused> {
    let (key, body) = (object_key(n), vec![0x5a; body]);
    fill_beside(storage, &mut dev.volume, &dev.control, &key, (&key, &body)).1
}

#[test]
fn a_member_published_behind_a_count_s_first_call_leaves_the_count_whole_and_not_current() {
    let written = written();
    let serving = (16, 3 * super::super::IO_UNIT);
    let storage = storage_changed(|config| capped(config, serving.0, serving.1));
    let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
    let mut dev = cold(&storage, &arena);
    assert_eq!(published(&storage, &mut dev, (1, 40)), Ok(()));
    let composition = Composition::fixture(POOLS, BUDGET)
        .changed(|composition| capped(&mut composition.storage, 16, 3964));
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let uncounted = Err(StartRefusal::Uncounted { next_units: 1 });
    let admit = |volume: &TestVolume<'_, '_>, counted| {
        let start = NextStart {
            counted,
            ..composition.start()
        };
        volume.admit_start(&start, source)
    };

    let mut first = MemberCount::over(1);
    assert_eq!(dev.volume.count_members(&mut first), Counted::More);
    assert_eq!(admit(&dev.volume, Some(first)), uncounted, "unfinished");
    assert_eq!(published(&storage, &mut dev, (2, 5000)), Ok(()));
    let mut ended = Counted::More;
    while ended == Counted::More {
        ended = dev.volume.count_members(&mut first);
    }
    assert_eq!(ended, Counted::Whole { current: false });

    let mut second = MemberCount::over(1);
    let mut ended = Counted::More;
    while ended == Counted::More {
        ended = dev.volume.count_members(&mut second);
    }
    assert_eq!(ended, Counted::Whole { current: true });
    assert_eq!(
        admit(&dev.volume, Some(second)),
        record_short(1, (2, 5004), (1, 3980))
    );
    let mut other = MemberCount::over(2);
    while dev.volume.count_members(&mut other) == Counted::More {}
    assert_eq!(admit(&dev.volume, Some(other)), uncounted, "other units");
    assert_eq!(admit(&dev.volume, None), uncounted);

    super::super::owner_fixture::poison_pool(&storage);
    let mut poisoned = MemberCount::over(1);
    assert_eq!(dev.volume.count_members(&mut poisoned), Counted::Ended);
    assert_eq!(admit(&dev.volume, Some(poisoned)), uncounted, "ended");
}

#[test]
fn a_check_frees_its_heap_and_its_peak_stays_one_size_below_a_storage_s_charge() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let mut peaks = Vec::new();
    for (payload, slots) in [(65_u64, 64_usize), (83, 82)] {
        let composition = Composition::fixture(POOLS, BUDGET).changed(|composition| {
            sized(composition, payload, slots);
            composition.shards = vec![crate::index::shard_room(slots, 2); 2];
        });
        let next = composition.start();
        let config = next
            .storage
            .validate()
            .expect("a valid storage configuration");
        let index = next.index.expect("an indexed composition");
        let index = index
            .validate(&config)
            .expect("a valid index configuration");
        let charge = crate::storage::StorageCharges::of(&config, Some(&index))
            .ok()
            .and_then(|charges| charges.total())
            .expect("the storage's charge");
        instrument::reset_peak();
        let base = instrument::live_bytes();
        assert_eq!(volume.admit_start(&next, source), Ok(()));
        let peak = instrument::peak_bytes().wrapping_sub(base);
        assert_eq!(instrument::live_bytes(), base, "{slots} slots: heap left");
        assert!(peak * 4 < charge, "{slots} slots: {peak} of {charge} bytes");
        peaks.push(peak);
    }
    assert_eq!(peaks[0], peaks[1], "the peak grew with the plan");
}

#[test]
fn a_check_s_peak_grows_with_the_shard_positions_by_the_validated_geometry_s_growth_at_most() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let peaks = |positions: usize| {
        let composition = Composition::fixture(POOLS, BUDGET);
        let (mut shards, mut fills) = (composition.shards.clone(), composition.fills.clone());
        shards.resize(positions, 0);
        fills.resize(positions, 0);
        let base = composition.start();
        let index = crate::index::IndexConfig {
            shards: crate::index::ShardLimits::Explicit(&shards),
            fills: &fills,
            ..base.index.expect("an indexed composition")
        };
        let next = NextStart {
            index: Some(index),
            ..base
        };
        let config = next
            .storage
            .validate()
            .expect("a valid storage configuration");
        instrument::reset_peak();
        let base = instrument::live_bytes();
        let validated = index.validate(&config);
        let geometry = instrument::peak_bytes().wrapping_sub(base);
        assert!(validated.is_ok(), "{positions} positions: {validated:?}");
        drop(validated);
        instrument::reset_peak();
        let base = instrument::live_bytes();
        let _ = volume.admit_start(&next, source);
        let check = instrument::peak_bytes().wrapping_sub(base);
        assert_eq!(instrument::live_bytes(), base, "{positions}: heap left");
        (geometry, check)
    };
    let (two, many) = (peaks(2), peaks(4096));
    assert!(many.0 > two.0, "premise: {two:?} to {many:?}");
    assert!(
        many.1 - two.1 <= many.0 - two.0,
        "the check kept a record a shard position beside the geometry: {two:?} to {many:?}"
    );
}

fn bounded(max_uncertainty_ns: u64) -> Composition {
    Composition::fixture(POOLS, BUDGET)
        .changed(|c| c.storage.volume.clock.max_uncertainty_ns = max_uncertainty_ns)
}

#[test]
fn a_clock_bound_below_the_width_of_the_start_s_own_reading_is_refused_by_the_load_s_own_reason() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (mut volume, _control) = serving(&storage, &arena, &written);
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    assert_eq!(storage.clock.max_uncertainty_ns, 4_000_000);
    let narrow = Reading {
        latest: TEST_EARLIEST + 1_000_000,
        ..TRUSTED
    };
    read_by(&mut volume, narrow);

    let at = bounded(2_000_000);
    assert_eq!(loaded(&at, &written, TRUSTED), Load::LIVE);
    assert_eq!(volume.admit_start(&at.start(), source), Ok(()));

    let below = bounded(1_999_999);
    let width = ClockReason::Contract(ClockContractFailure::WidthExceeded);
    assert_eq!(started(&below, &written), Ok(()), "the attach admits it");
    assert_eq!(loaded(&below, &written, TRUSTED), Load::clocked(width));
    let refused = StartRefusal::Clock {
        reason: Some(width),
        width_ns: 2_000_000,
        bound_ns: 1_999_999,
        waits: false,
    };
    assert_eq!(volume.admit_start(&below.start(), source), Err(refused));
    assert_eq!(refused.stage(), "load");
    let cold = volume.admit_start(&below.start(), None);
    assert_eq!(cold, Ok(()), "a cold start runs no load");
}

fn read_as(reading: Reading, waits: bool) -> Composition {
    Composition::fixture(POOLS, BUDGET).changed(|c| {
        c.reading = StartReading {
            reading,
            waits,
            ..READY
        };
    })
}

fn provider(cause: Untrusted) -> ClockReason {
    let cause = ProviderCause::new(cause).expect("a provider cause");
    ClockReason::Other(ClockOther::Provider(cause))
}

#[test]
fn the_reading_of_the_start_s_own_reader_is_judged_and_the_serving_volume_s_reading_is_not() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (mut volume, _control) = serving(&storage, &arena, &written);
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let stale = Reading::untrusted(Untrusted::NoWriterUpdate);
    let reason = provider(Untrusted::NoWriterUpdate);
    let stopped = read_as(stale, false);
    assert_eq!(loaded(&stopped, &written, stale), Load::clocked(reason));

    read_by(&mut volume, TRUSTED);
    let refused = StartRefusal::Clock {
        reason: Some(reason),
        width_ns: 0,
        bound_ns: 4_000_000,
        waits: false,
    };
    assert_eq!(volume.admit_start(&stopped.start(), source), Err(refused));

    read_by(&mut volume, stale);
    let anew = read_as(TRUSTED, false);
    assert_eq!(loaded(&anew, &written, TRUSTED), Load::LIVE);
    assert_eq!(volume.admit_start(&anew.start(), source), Ok(()));

    let unsampled = anew.changed(|c| c.reading.sample = None);
    let refused = StartRefusal::Clock {
        reason: Some(ClockReason::MissingInput(ClockInput::Sample)),
        width_ns: 2_000_000,
        bound_ns: 4_000_000,
        waits: false,
    };
    let unread = volume.admit_start(&unsampled.start(), source);
    assert_eq!(unread, Err(refused), "a reading with no sample ahead of it");
}

/// `stood` gives the trusted reading whose latest bound is `latest`, 2 ms wide.
fn stood(latest: u64) -> Reading {
    Reading {
        earliest: latest - 2_000_000,
        latest,
        trust: Trust::Trusted,
    }
}

#[test]
fn a_start_whose_load_would_meet_a_member_s_pair_ahead_of_its_reading_is_refused() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (mut volume, control) = serving(&storage, &arena, &written);
    driven(&storage, &mut volume, &control);
    assert_eq!(volume.readiness(), crate::storage::Readiness::Live);
    assert_eq!(volume.recovery_record().warm.installed, 40);
    let layout = layout();
    let source = Some(sourced(&written, &layout));

    let level = read_as(TRUSTED, false);
    assert_eq!(loaded(&level, &written, TRUSTED), Load::LIVE);
    assert_eq!(volume.admit_start(&level.start(), source), Ok(()));

    let behind = stood(TRUSTED.latest - 5 * SECOND);
    let lower = read_as(behind, false);
    assert_eq!(loaded(&lower, &written, behind), Load::clocked(BACKWARD));
    assert_eq!(volume.admit_start(&lower.start(), source), Err(BEHIND));
    assert_eq!(BEHIND.stage(), "load");
    let awaited = StartRefusal::Clock {
        reason: None,
        width_ns: 2_000_000,
        bound_ns: 4_000_000,
        waits: true,
    };
    assert_eq!(
        volume.admit_start(&read_as(behind, true).start(), source),
        Err(awaited),
        "a wait that still runs is answered as a wait"
    );
}

const BACKWARD: ClockReason = ClockReason::Other(ClockOther::BackwardStep);

/// The refusal of a start whose reading of [`stood`] ends below a member's.
const BEHIND: StartRefusal = StartRefusal::Clock {
    reason: Some(BACKWARD),
    width_ns: 2_000_000,
    bound_ns: 4_000_000,
    waits: false,
};

/// Whether the check of `volume` admits a start on `scale` under the reading that ends at `latest`, and whether the
/// load of `written` under it restores `members`.
fn answers(
    volume: &TestVolume<'_, '_>,
    (written, scale, members): (&Written, ClockScale, u64),
    latest: u64,
) -> (bool, bool) {
    let reading = stood(latest);
    let next = read_as(reading, false).changed(|c| {
        c.storage.volume.clock.scale = scale;
        c.clock = ProviderShape::of(&*clock_on(scale));
    });
    let layout = layout();
    let checked = volume.admit_start(&next.start(), Some(sourced(written, &layout)));
    assert!([Ok(()), Err(BEHIND)].contains(&checked), "{checked:?}");
    let load = loaded(&next, written, reading);
    let restored = Load {
        installed: members,
        ..Load::LIVE
    };
    assert!(
        [restored, Load::clocked(BACKWARD)].contains(&load),
        "{load:?}"
    );
    (checked.is_ok(), load == restored)
}

/// Publishes member `n` under a reading whose earliest bound is `earliest`, over the member of that number if one
/// stands. Publications inside one millisecond share a reading, so the monotonic clock goes on by one.
fn put<'s>(
    (storage, dev): (&'s Storage<TestPlatform>, &mut Device<'s, '_>),
    script: &ClockScript,
    (n, earliest): (u8, u64),
) {
    let sample = last_sample(storage).unwrap_or(1);
    storage.platform.ticks(&[Some(sample + 1_000_000)]);
    script.trusted(earliest, earliest + 2_000_000);
    assert_eq!(published(storage, dev, (n, 40)), Ok(()), "member {n}");
}

/// The checkpoint of `dev`'s members, whose slot is none of `known`'s, over a copy of its medium.
fn saved(
    storage: &Storage<TestPlatform>,
    dev: &mut super::super::volume_fixture::Device<'_, '_>,
    store: &Media,
    known: Option<NamedCheckpoint>,
) -> Written {
    let shard = session_at(3, 4).shard();
    let (volume, control) = (&mut dev.volume, &dev.control);
    let (pass, _, named) = checkpointed(storage, volume, control, shard, known, None);
    super::super::recovery::capture_tests::finish(storage, pass).expect("the pass ends");
    written_as(Rc::new((**store).clone()), named)
}

/// A cold tenure over the fresh medium `store`, with the script of its clock.
fn fresh<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    store: &Media,
) -> (Device<'s, 'a>, ClockScript) {
    let authority = ServingAuthority::fixture_under(session_at(3, 3)).laid_out(layout());
    let (clock, script) = ScriptedClock::on(storage.clock.scale);
    let (mut volume, control) =
        attach_under_clock(storage, arena, store, authority, clock).expect("attach");
    bootstrap(&mut volume, &control);
    (Device { volume, control }, script)
}

/// The owner that a start over `written` brings up under `reading`, with the script of its clock. Its suffix log is
/// open behind the suffixes that the record names.
fn owner_of<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    written: &Written,
    reading: Reading,
) -> (Device<'s, 'a>, ClockScript) {
    let authority = authority(written, layout(), None).expect("the record names a checkpoint");
    let (clock, script) = ScriptedClock::on(storage.clock.scale);
    script.queue(&[reading]);
    let (mut volume, control) =
        attach_under_clock(storage, arena, &written.media, authority, clock).expect("attach");
    driven(storage, &mut volume, &control);
    assert_eq!(volume.readiness(), crate::storage::Readiness::Live);
    let start = (written.record.ancestry.as_slice().last()).map_or(0, |last| last.end);
    let own = Suffix {
        session: session_at(3, written.attempt).get(),
        start,
        certified: start,
        end: start + 8,
    };
    let (crc, shard) = (Crc32c::detect(), written.record.shard);
    let opened = storage.with_suffix(|log| {
        let limits = (SUFFIX_LIMITS, &layout());
        log.open((crc, shard), limits, own, 0)
    });
    assert_eq!(opened, Ok(true), "the owner's log opens");
    storage.readiness.opened();
    volume.certify_to(u64::MAX);
    (Device { volume, control }, script)
}

/// The record behind the tenure of `dev` over `written`: it names the same checkpoint and the tenure's suffix, whose
/// blocks are durable. The start over it runs in the next session.
fn left_by(
    storage: &Storage<TestPlatform>,
    dev: &mut Device<'_, '_>,
    written: &Written,
) -> Written {
    assert!(settle(storage, dev), "the suffix drains");
    let own = storage.with_suffix(|log| Suffix {
        certified: log.durable(),
        ..log.recorded()
    });
    let mut chain = written.record.ancestry.as_slice().to_vec();
    chain.push(own.expect("the log is free"));
    Written {
        media: Rc::new((*written.media).clone()),
        record: ShardRecord {
            ancestry: Ancestry::new(&chain).expect("a chain of rising sessions"),
            ..written.record
        },
        attempt: written.attempt + 1,
        covered: Vec::new(),
        ..*written
    }
}

/// A fill of member `n` at `version`, whole on the device, whose first try to publish reads a clock that stands at
/// `earliest`.
fn whole<'s, 'a>(
    (storage, dev): (&'s Storage<TestPlatform>, &mut Device<'s, 'a>),
    script: &ClockScript,
    (n, version): (u8, u64),
    earliest: u64,
) -> WritableFill<'s, 'a, TestPlatform> {
    let sample = last_sample(storage).unwrap_or(1);
    storage.platform.ticks(&[Some(sample + 1_000_000)]);
    script.trusted(earliest, earliest + 2_000_000);
    let key = object_key(n);
    let mut fill = reserve_at(storage, &key, CacheVersion(version), 4, 40).expect("room");
    dev.fill(&mut fill, &payload(&key, &[0x5a; 40]));
    fill
}

fn serve_fills(storage: &Storage<TestPlatform>) {
    for shard in 0..SHARDS.len() {
        let served = storage.service_fills(ShardIndex(shard), 8, &mut WorkBudget::new(1 << 20));
        served.expect("the fill table is served");
    }
}

/// Publishes a member as [`put`] does, at `version` and with a life of `life` nanoseconds.
fn put_for<'s>(
    (storage, dev): (&'s Storage<TestPlatform>, &mut Device<'s, '_>),
    script: &ClockScript,
    (n, version): (u8, u64),
    (earliest, life): (u64, u64),
) {
    let fill = whole((storage, dev), script, (n, version), earliest);
    let expires = storage
        .clock_ticks()
        .expect("a sample")
        .saturating_add(life);
    let published = fill.publish(&mut dev.volume, expires, TRIES, &mut budget());
    assert_eq!(published.map(drop), Ok(()), "member {n}");
    serve_fills(storage);
}

fn served_by(storage: &Storage<TestPlatform>, n: u8) -> bool {
    let mut reader = storage.register().expect("a reader");
    super::super::lookup_tests::lookup(&mut reader, &object_key(n), 4).is_ok()
}

/// The answers at the reading `kept`, and one nanosecond below and above it.
fn around(
    volume: &TestVolume<'_, '_>,
    asked: (&Written, ClockScale, u64),
    kept: u64,
) -> [(bool, bool); 3] {
    [kept - 1, kept, kept + 1].map(|latest| answers(volume, asked, latest))
}

/// The check and the load refuse below a reading and pass at it and above it.
const ALIKE: [(bool, bool); 3] = [(false, false), (true, true), (true, true)];

const AHEAD: u64 = TEST_EARLIEST + 5 * SECOND;

/// A put whose index route finds no work left behind its bind is refused, and no reader ever sees its object. A
/// check that counts a time at the bind holds a start that loads.
#[test]
fn a_put_that_fails_behind_its_bind_holds_no_start_back() {
    let _restarted = crate::storage::restart_sessions();
    let storage = storage(1);
    let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
    let store = media(MEDIA);
    let (mut dev, script) = fresh(&storage, &arena, &store);
    put((&storage, &mut dev), &script, (1, TEST_EARLIEST));

    let fill = whole((&storage, &mut dev), &script, (2, 0), AHEAD);
    let mut bind_alone = WorkBudget::new(2);
    let refused = fill.publish(&mut dev.volume, u64::MAX, TRIES, &mut bind_alone);
    assert_eq!(refused.err(), Some(FillPublishError::BudgetExhausted));
    assert_eq!(bind_alone.counters().updates, 1, "premise: the bind ran");
    serve_fills(&storage);
    assert_eq!([1, 2].map(|n| served_by(&storage, n)), [true, false]);

    let written = saved(&storage, &mut dev, &store, None);
    let smeared = (&written, ClockScale::UtcSmeared, 1);
    assert_eq!(around(&dev.volume, smeared, TEST_EARLIEST), ALIKE);
}

/// A busy capture mutex hands the fill back behind its bind, and the clock goes on before the next try. A check that
/// counts the put at the bind holds the start between the tries, one that counts only a put whose first try succeeds
/// admits a start below the bind's reading, and one that reads the clock again for the later try holds a start at
/// the bind's reading.
#[test]
fn a_put_published_at_a_later_try_counts_from_then_on_by_the_pair_of_its_bind() {
    let _restarted = crate::storage::restart_sessions();
    let storage = storage(1);
    let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
    let store = media(MEDIA);
    let (mut dev, script) = fresh(&storage, &arena, &store);
    put((&storage, &mut dev), &script, (1, TEST_EARLIEST));
    let before = saved(&storage, &mut dev, &store, None);

    let mut fill = whole((&storage, &mut dev), &script, (2, 0), AHEAD);
    let (publishing, mut kept) = ((u64::MAX, None), Kept::Nothing);
    {
        let _busy = storage.pool().capture_lock().expect("a usable capture");
        let volume = &mut dev.volume;
        let first = fill.publish_keeping(volume, publishing, TRIES, &mut budget(), &mut kept);
        assert_eq!(first.err(), Some(FillPublishError::Contended));
    }
    assert!(kept == Kept::Fill, "premise: the fill is kept for a retry");
    let smeared = (&before, ClockScale::UtcSmeared, 1);
    assert_eq!(around(&dev.volume, smeared, TEST_EARLIEST), ALIKE);

    let sample = last_sample(&storage).expect("a sample");
    storage.platform.ticks(&[Some(sample + 1_000_000)]);
    script.trusted(AHEAD + SECOND, AHEAD + SECOND + 2_000_000);
    let volume = &mut dev.volume;
    let later = fill.publish_keeping(volume, publishing, TRIES, &mut budget(), &mut kept);
    assert_eq!(later.map(drop), Ok(()));
    serve_fills(&storage);
    let behind = saved(&storage, &mut dev, &store, Some(before.named));
    let smeared = (&behind, ClockScale::UtcSmeared, 2);
    assert_eq!(around(&dev.volume, smeared, AHEAD), ALIKE);
}

/// The member of the later end came from the lower reading, so a check that keeps the pair of the latest end admits a
/// start that meets the other one.
#[test]
fn a_later_end_from_a_lower_reading_does_not_take_the_highest_reading_s_place() {
    for scale in [ClockScale::UtcSmeared, ClockScale::UtcStepped] {
        let _restarted = crate::storage::restart_sessions();
        let storage = storage_changed(|config| config.volume.clock.scale = scale);
        let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
        let store = media(MEDIA);
        let (mut dev, script) = fresh(&storage, &arena, &store);
        let (long, short) = ((AHEAD, 120 * SECOND), (AHEAD + 10 * SECOND, 20 * SECOND));
        put_for((&storage, &mut dev), &script, (1, 0), long);
        put_for((&storage, &mut dev), &script, (2, 0), short);
        let written = saved(&storage, &mut dev, &store, None);
        let held = around(&dev.volume, (&written, scale, 2), short.0);
        assert_eq!(held, ALIKE, "{scale:?}");
    }
}

/// One member of the highest reading is expired at the load, which restores the others, and it stands in the piece of
/// either index shard in turn. A check that keeps the time of the first piece or of restored members alone admits a
/// start that meets it. Below a durable coverage page no load judges it, and a check that counts it there holds a
/// start that loads.
#[test]
fn an_expired_member_in_any_piece_of_a_mixed_load_holds_a_start_back_unless_a_coverage_page_covers_it()
 {
    const MEMBERS: u8 = 8;
    for piece in 0..SHARDS.len() {
        let _restarted = crate::storage::restart_sessions();
        // The owner's hasher places the members, so its storage stands ahead of the medium.
        let owned = [(); 2].map(|()| storage(1));
        let arena = || super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
        let arenas = [(); 2].map(|()| arena());
        for (covered, (owned, held)) in [false, true].into_iter().zip(owned.iter().zip(&arenas)) {
            let of = |n: &u8| super::warm_sim::placed(owned, *n).0 == piece;
            let high = (1..=MEMBERS).find(of).expect("a member of each shard");
            assert!(!(1..=MEMBERS).all(|n| of(&n)), "premise: two pieces");
            let (storage, arena, store) = (storage(1), arena(), media(MEDIA));
            let (mut dev, script) = fresh(&storage, &arena, &store);
            for n in 1..=MEMBERS {
                let times = match n == high {
                    true => (AHEAD, 10 * SECOND),
                    false => (TEST_EARLIEST, u64::MAX),
                };
                put_for((&storage, &mut dev), &script, (n, 0), times);
            }
            let mut written = saved(&storage, &mut dev, &store, None);
            written.covered.extend(covered.then(|| object_key(high)));

            let (owner, _) = owner_of(owned, held, &written, stood(AHEAD + 60 * SECOND));
            let warm = owner.volume.recovery_record().warm;
            let seen = (warm.installed, warm.expired);
            assert_eq!(seen, (u64::from(MEMBERS) - 1, u64::from(!covered)));
            let (members, expected) = match covered {
                true => (u64::from(MEMBERS) - 1, [(true, true); 3]),
                false => (u64::from(MEMBERS), ALIKE),
            };
            let asked = (&written, ClockScale::UtcSmeared, members);
            let answered = around(&owner.volume, asked, AHEAD);
            assert_eq!(answered, expected, "piece {piece}, covered {covered}");
        }
    }
}

/// Where the row stands that a later INSERT of its key shadows.
enum Below {
    Checkpoint,
    Suffix,
}

/// A record over whose names member 1's row of the reading [`AHEAD`] stands below an INSERT of its key from a right
/// reading, beside member 2. The two hold `versions`. The row was expired at the load of the tenure that filled the
/// key again, so no REMOVE names it.
fn shadowed(below: Below, versions: [u64; 2]) -> Written {
    let pools = || super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
    let (storages, arenas) = ([(); 3].map(|()| storage(1)), [(); 3].map(|()| pools()));
    let store = media(MEDIA);
    let (high, times) = ((1, versions[0]), (AHEAD, 10 * SECOND));
    let (mut dev, script) = fresh(&storages[0], &arenas[0], &store);
    if matches!(below, Below::Checkpoint) {
        put_for((&storages[0], &mut dev), &script, high, times);
    }
    put((&storages[0], &mut dev), &script, (2, TEST_EARLIEST));
    let mut written = saved(&storages[0], &mut dev, &store, None);
    if matches!(below, Below::Suffix) {
        let (mut dev, script) = owner_of(&storages[1], &arenas[1], &written, TRUSTED);
        put_for((&storages[1], &mut dev), &script, high, times);
        written = left_by(&storages[1], &mut dev, &written);
    }

    let late = stood(AHEAD + 60 * SECOND);
    let (mut dev, script) = owner_of(&storages[2], &arenas[2], &written, late);
    let warm = dev.volume.recovery_record().warm;
    assert_eq!((warm.installed, warm.expired), (1, 1), "premise");
    let right = (TEST_EARLIEST + SECOND, u64::MAX);
    put_for((&storages[2], &mut dev), &script, (1, versions[1]), right);
    left_by(&storages[2], &mut dev, &written)
}

/// A reading above each right time of these cases and below [`AHEAD`].
const RIGHT: u64 = TEST_EARLIEST + 2 * SECOND;

/// A REMOVE that names the newer entry alone takes it out of the next replay, and the row below it stands again and
/// is judged. An owner that counted no time of a shadowed row, at its own load, admits that start.
#[test]
fn a_row_that_the_removal_of_the_entry_above_it_brings_back_holds_a_start_back() {
    for below in [Below::Checkpoint, Below::Suffix] {
        let _restarted = crate::storage::restart_sessions();
        let written = shadowed(below, [1, 2]);
        let storage = storage(1);
        let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
        let (mut dev, _) = owner_of(&storage, &arena, &written, stood(RIGHT));
        let warm = dev.volume.recovery_record().warm;
        assert_eq!((warm.installed, warm.expired), (2, 0), "premise");
        invalidate(&storage, &object_key(1)).expect("the newer entry leaves");
        let exposed = left_by(&storage, &mut dev, &written);
        let asked = (&exposed, ClockScale::UtcSmeared, 2);
        assert_eq!(around(&dev.volume, asked, AHEAD), ALIKE);
    }
}

/// While the newer entry stands, the row below it refuses no load. The owner's check holds the start all the same,
/// until the next reading ends at the row's: nothing tells it whether a REMOVE of the newer entry goes out first.
#[test]
fn a_shadowed_row_holds_the_check_to_its_reading_and_no_load() {
    for below in [Below::Checkpoint, Below::Suffix] {
        let _restarted = crate::storage::restart_sessions();
        let written = shadowed(below, [1, 2]);
        let storage = storage(1);
        let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
        let (dev, _) = owner_of(&storage, &arena, &written, stood(RIGHT));
        let asked = (&written, ClockScale::UtcSmeared, 2);
        let answered = around(&dev.volume, asked, AHEAD);
        assert_eq!(answered, [(false, true), (true, true), (true, true)]);
    }
}

/// A coverage page of the key keeps both entries out of each later load, whichever of them is removed. The same
/// record under pages that do not hold the key still counts the row, so a reader that is not handed the coverage
/// holds a start that loads.
#[test]
fn a_shadowed_row_below_a_coverage_page_holds_no_start_back() {
    for below in [Below::Checkpoint, Below::Suffix] {
        let _restarted = crate::storage::restart_sessions();
        let mut written = shadowed(below, [0, 0]);
        for covered in [false, true] {
            written.covered.extend(covered.then(|| object_key(1)));
            let storage = storage(1);
            let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
            let (dev, _) = owner_of(&storage, &arena, &written, stood(RIGHT));
            let members = 2 - u64::from(covered);
            let asked = (&written, ClockScale::UtcSmeared, members);
            let answered = around(&dev.volume, asked, AHEAD);
            let expected = [(covered, true), (true, true), (true, true)];
            assert_eq!(answered, expected, "covered {covered}");
        }
    }
}

/// The row's own removal is recorded, alone as the half of a REPLACE or with the removal of the entry above it. Each
/// later replay over the same names takes the row out again, so a load that counts each discarded row's time holds a
/// start that loads.
#[test]
fn a_row_that_a_removal_names_holds_no_start_of_a_later_owner_back() {
    for both in [false, true] {
        let _restarted = crate::storage::restart_sessions();
        let pools = || super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
        let (storages, arenas) = ([(); 3].map(|()| storage(1)), [(); 3].map(|()| pools()));
        let store = media(MEDIA);
        let (mut dev, script) = fresh(&storages[0], &arenas[0], &store);
        put((&storages[0], &mut dev), &script, (1, AHEAD));
        put((&storages[0], &mut dev), &script, (2, TEST_EARLIEST));
        let named = saved(&storages[0], &mut dev, &store, None);

        let (mut dev, script) = owner_of(&storages[1], &arenas[1], &named, stood(AHEAD));
        assert_eq!(dev.volume.recovery_record().warm.installed, 2, "premise");
        put(
            (&storages[1], &mut dev),
            &script,
            (1, TEST_EARLIEST + SECOND),
        );
        if both {
            invalidate(&storages[1], &object_key(1)).expect("the newer entry leaves");
        }
        let written = left_by(&storages[1], &mut dev, &named);

        let (dev, _) = owner_of(&storages[2], &arenas[2], &written, stood(RIGHT));
        let asked = (&written, ClockScale::UtcSmeared, 2 - u64::from(both));
        assert_eq!(around(&dev.volume, asked, AHEAD), [(true, true); 3]);
    }
}

/// The refill's time is the only high one. A check that counts a first fill's time alone admits the start, and so
/// does one that asks no time where the record names no checkpoint yet: the start behind such a restart loads the
/// checkpoint that the drain publishes.
#[test]
fn a_refill_at_a_later_version_holds_a_start_over_a_record_with_no_checkpoint_and_over_its_first() {
    let _restarted = crate::storage::restart_sessions();
    let storage = storage(1);
    let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
    let store = media(MEDIA);
    let (mut dev, script) = fresh(&storage, &arena, &store);
    for (version, earliest) in [(1, TEST_EARLIEST), (2, AHEAD)] {
        let times = (earliest, u64::MAX);
        put_for((&storage, &mut dev), &script, (1, version), times);
    }
    let named = saved(&storage, &mut dev, &store, None);
    let unnamed = ShardRecord {
        checkpoint: None,
        ..named.record
    };
    let asked = [AHEAD - 1, AHEAD].map(|latest| {
        let next = read_as(stood(latest), false);
        dev.volume.admit_restart(&next.start(), &unnamed, false)
    });
    assert_eq!(asked, [Err(BEHIND), Ok(())]);
    let smeared = (&named, ClockScale::UtcSmeared, 1);
    assert_eq!(around(&dev.volume, smeared, AHEAD), ALIKE);
}

/// A check that leaves out the bound itself, adds a slack of its own, or keeps the latest time in place of the
/// highest answers one of these readings otherwise than the load.
#[test]
fn the_check_and_the_load_answer_alike_around_the_highest_reading_that_a_member_s_time_came_from() {
    for scale in [ClockScale::UtcSmeared, ClockScale::UtcStepped] {
        let _restarted = crate::storage::restart_sessions();
        let storage = storage_changed(|config| config.volume.clock.scale = scale);
        let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
        let store = media(MEDIA);
        let (mut dev, script) = fresh(&storage, &arena, &store);

        put((&storage, &mut dev), &script, (1, TEST_EARLIEST));
        put((&storage, &mut dev), &script, (2, TEST_EARLIEST));
        let level = saved(&storage, &mut dev, &store, None);
        let filled = around(&dev.volume, (&level, scale, 2), TEST_EARLIEST);
        assert_eq!(filled, ALIKE, "{scale:?}: behind two fills");

        put((&storage, &mut dev), &script, (1, AHEAD));
        let right = TEST_EARLIEST + 1_000_000;
        put((&storage, &mut dev), &script, (2, right));
        let ahead = saved(&storage, &mut dev, &store, Some(level.named));
        let overwritten = around(&dev.volume, (&ahead, scale, 2), AHEAD);
        assert_eq!(overwritten, ALIKE, "{scale:?}: behind two overwrites");

        invalidate(&storage, &object_key(1)).expect("member 1 leaves");
        let left = saved(&storage, &mut dev, &store, Some(ahead.named));
        let held = [AHEAD - 1, AHEAD].map(|at| answers(&dev.volume, (&left, scale, 1), at));
        assert_eq!(
            held,
            [(false, true), (true, true)],
            "{scale:?}: the time of the member that left holds the start back to its reading and no longer"
        );
    }
}

/// The record goes on naming the checkpoint that this tenure loaded, so the next load judges each of its times
/// again, and it judges the reading ahead of the expiry. A check that keeps the times of restored members alone
/// admits that start.
#[test]
fn a_time_that_the_load_found_expired_refuses_a_start_that_would_load_the_same_checkpoint_below_it()
{
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let authority = authority(&written, layout(), None).expect("the record names a checkpoint");
    let (clock, script) = ScriptedClock::with_script();
    script.queue(&[stood(TEST_EARLIEST + 50 * 86_400 * SECOND)]);
    let (mut volume, control) =
        attach_under_clock(&storage, &arena, &written.media, authority, clock).expect("attach");
    driven(&storage, &mut volume, &control);
    let warm = volume.recovery_record().warm;
    assert_eq!((warm.installed, warm.expired), (0, 40));
    let smeared = (&written, ClockScale::UtcSmeared, 40);
    let around = [TEST_EARLIEST - 1, TEST_EARLIEST].map(|at| answers(&volume, smeared, at));
    assert_eq!(around, [(false, false), (true, true)]);
}

#[test]
fn a_reading_that_the_start_s_own_wait_still_covers_is_answered_awaited() {
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (mut volume, _control) = serving(&storage, &arena, &written);
    read_by(&mut volume, TRUSTED);
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let unsynchronized = Reading::untrusted(Untrusted::Unknown);
    let wide = Reading {
        latest: TEST_EARLIEST + 5_000_000,
        ..TRUSTED
    };
    let width = ClockReason::Contract(ClockContractFailure::WidthExceeded);
    for (reading, reason, width_ns) in [
        (unsynchronized, provider(Untrusted::Unknown), 0),
        (wide, width, 5_000_000),
    ] {
        let awaited = StartRefusal::Clock {
            reason: Some(reason),
            width_ns,
            bound_ns: 4_000_000,
            waits: true,
        };
        let waiting = read_as(reading, true);
        assert_eq!(volume.admit_start(&waiting.start(), source), Err(awaited));
        assert_eq!(awaited.stage(), "load");
        let ended = StartRefusal::Clock {
            reason: Some(reason),
            width_ns,
            bound_ns: 4_000_000,
            waits: false,
        };
        let over = read_as(reading, false);
        assert_eq!(volume.admit_start(&over.start(), source), Err(ended));
    }
    let ready = read_as(TRUSTED, true);
    let awaited = StartRefusal::Clock {
        reason: None,
        width_ns: 2_000_000,
        bound_ns: 4_000_000,
        waits: true,
    };
    let admitted = volume.admit_start(&ready.start(), source);
    assert_eq!(
        admitted,
        Err(awaited),
        "the start's own wait still runs over a reading its load would take"
    );
    let over = volume.admit_start(&read_as(TRUSTED, false).start(), source);
    assert_eq!(over, Ok(()), "the same reading behind the wait's end");
    let cold = volume.admit_start(&read_as(unsynchronized, true).start(), None);
    assert_eq!(cold, Ok(()), "a cold start runs no load");
}

#[test]
fn a_restart_over_a_record_that_names_no_checkpoint_yet_is_asked_the_load_s_clock_and_index() {
    let written = written();
    let pair = || {
        (
            storage(1),
            super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
        )
    };
    let ((storage, arena), (cold_storage, cold_arena)) = (pair(), pair());
    let (mut volume, _control) = serving(&storage, &arena, &written);
    read_by(&mut volume, TRUSTED);
    let unnamed = ShardRecord {
        checkpoint: None,
        ..written.record
    };
    let restart = |next: &Composition| volume.admit_restart(&next.start(), &unnamed, false);
    let stale = Reading::untrusted(Untrusted::NoWriterUpdate);
    let clock = |waits| StartRefusal::Clock {
        reason: Some(provider(Untrusted::NoWriterUpdate)),
        width_ns: 0,
        bound_ns: 4_000_000,
        waits,
    };
    assert_eq!(restart(&read_as(stale, false)), Err(clock(false)));
    assert_eq!(restart(&read_as(stale, true)), Err(clock(true)));
    assert_eq!(restart(&read_as(TRUSTED, false)), Ok(()));
    let disabled = Composition::fixture(POOLS, BUDGET).changed(|c| {
        (c.shards, c.fills) = (vec![0, 0], vec![0, 0]);
    });
    let limits = StartRefusal::Load(MetadataOutcome::Unloadable(LoadRefusal::Limits));
    assert_eq!(restart(&disabled), Err(limits));

    let unbound = ServingAuthority::fixture_limits_under(gate_fixture::limits(), session_at(3, 4));
    let (media, clock) = (&written.media, ScriptedClock::trusted());
    let (unbound, _control) = attach_under_clock(&cold_storage, &cold_arena, media, unbound, clock)
        .expect("the fixture's composition attaches with no layout bound");
    assert_eq!(
        unbound.admit_restart(&read_as(stale, false).start(), &unnamed, false),
        Ok(()),
        "no layout is bound, so no Publish names a checkpoint and no load runs"
    );
}

#[test]
fn a_restart_over_a_record_that_names_no_checkpoint_asks_the_clock_of_the_load_behind_its_publish()
{
    let written = written();
    let (storage, arena) = (
        storage(1),
        super::super::volume_fixture::arena_with(POOLS.0, POOLS.1),
    );
    let (volume, _control) = serving(&storage, &arena, &written);
    let unnamed = ShardRecord {
        checkpoint: None,
        ..written.record
    };
    let restart = |next: &Composition| volume.admit_restart(&next.start(), &unnamed, false);
    let unsynchronized = Reading::untrusted(Untrusted::Unknown);
    for waits in [true, false] {
        let refused = StartRefusal::Clock {
            reason: Some(provider(Untrusted::Unknown)),
            width_ns: 0,
            bound_ns: 4_000_000,
            waits,
        };
        let asked = restart(&read_as(unsynchronized, waits));
        assert_eq!(asked, Err(refused), "an untrusted reading");
    }
    let awaited = StartRefusal::Clock {
        reason: None,
        width_ns: 2_000_000,
        bound_ns: 4_000_000,
        waits: true,
    };
    assert_eq!(restart(&read_as(TRUSTED, true)), Err(awaited));
    assert_eq!(restart(&read_as(TRUSTED, false)), Ok(()));
}

fn reserve_pools(reservation_len: u32) -> Vec<PoolSpec> {
    let mut pools = specs_with((POOLS.0, BUFFER), (POOLS.1, BUFFER), maintenance_len(), 2);
    let reservation = pools
        .iter_mut()
        .find(|pool| pool.kind == PoolKind::Reservation)
        .expect("a reservation pool");
    reservation.buffer_len = reservation_len;
    pools
}

fn reserving_composition(registrants: u32, reservation_len: u32) -> Composition {
    Composition::over(reserve_pools(reservation_len), BUDGET)
        .changed(|c| c.limits = Some(reserved(registrants)))
}

const RESERVE: StartRefusal =
    StartRefusal::Attach(AttachError::Table(TableError::ReservationReserve));

#[test]
fn a_registrant_bound_is_judged_by_the_next_driver_s_report_against_the_next_reservation_buffers() {
    let written = written();
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    assert_eq!(reserved(62).report_bytes(), 4096);
    let (storage, arena) = (storage(1), arena_over(&reserve_pools(4096)));
    let volume = serving_under(&storage, &arena, &written, reserved(62));

    let same = reserving_composition(62, 4096);
    assert_eq!(started(&same, &written), Ok(()));
    assert_eq!(volume.admit_start(&same.start(), source), Ok(()));
    let wider = reserving_composition(63, 4096);
    assert_eq!(started(&wider, &written), Err(RESERVE));
    assert_eq!(volume.admit_start(&wider.start(), source), Err(RESERVE));
    drop(volume);

    assert_eq!(reserved(100).report_bytes(), 6528);
    let (wide_storage, wide_arena) = (self::storage(1), arena_over(&reserve_pools(8192)));
    let volume = serving_under(&wide_storage, &wide_arena, &written, reserved(100));
    let narrower = reserving_composition(62, 4096);
    assert_eq!(started(&narrower, &written), Ok(()));
    assert_eq!(volume.admit_start(&narrower.start(), source), Ok(()));
    let short = reserving_composition(100, 4096);
    assert_eq!(started(&short, &written), Err(RESERVE));
    assert_eq!(volume.admit_start(&short.start(), source), Err(RESERVE));
}

#[test]
fn a_reserving_start_is_admitted_where_the_next_driver_reports_the_next_fencer_s_limits_alone() {
    let written = written();
    let (storage, arena) = (storage(1), arena_over(&reserve_pools(4096)));
    let volume = serving_under(&storage, &arena, &written, reserved(62));
    let same = reserving_composition(62, 4096);
    assert_eq!(volume.admit_reserving(&same.start()), Ok(()));

    let slower = ReservationLimits::new(62, 2, 100, 200).expect("valid reservation limits");
    let unequal = reserving_composition(62, 4096).changed(|c| c.inputs = Some(slower));
    assert_eq!(started(&unequal, &written), Ok(()), "the attach admits it");
    let restart = volume.admit_restart(&unequal.start(), &written.record, true);
    assert_eq!(restart, Ok(()), "the record's reach is the host's to read");
    let refused = StartRefusal::Unreserved {
        driver: Some(reserved(62)),
        fencer: slower,
    };
    assert_eq!(volume.admit_reserving(&unequal.start()), Err(refused));
    assert_eq!(refused.stage(), "ready");

    let unreserving = reserving_composition(62, 4096).changed(|c| {
        (c.inputs, c.limits) = (c.limits, None);
    });
    let refused = StartRefusal::Unreserved {
        driver: None,
        fencer: reserved(62),
    };
    assert_eq!(volume.admit_reserving(&unreserving.start()), Err(refused));
}

#[test]
fn a_serving_driver_whose_geometry_unwinds_inside_the_check_refuses_unwound_and_the_volume_checks_on()
 {
    let written = written();
    let (storage, arena) = (storage(1), arena_over(&reserve_pools(4096)));
    let volume = serving_under(&storage, &arena, &written, reserved(62));
    let same = reserving_composition(62, 4096);
    let restart = || volume.admit_restart(&same.start(), &written.record, true);
    assert_eq!(restart(), Ok(()), "control");
    gate_fixture::GEOMETRY_UNWINDS.set(true);
    let unwound = restart();
    gate_fixture::GEOMETRY_UNWINDS.set(false);
    assert_eq!(unwound, Err(StartRefusal::Unwound));
    assert_eq!(StartRefusal::Unwound.stage(), "attach");
    assert_eq!(restart(), Ok(()), "the next check of the same volume");
}

#[test]
fn a_reserving_start_under_a_lower_registrant_bound_is_refused_with_both_bounds() {
    let written = written();
    let (storage, arena) = (storage(1), arena_over(&reserve_pools(4096)));
    let volume = serving_under(&storage, &arena, &written, reserved(62));
    let admit = |next: Composition| volume.admit_reserving(&next.start());
    let at = |registrants| reserving_composition(registrants, 4096);
    assert_eq!(admit(at(62)), Ok(()));
    assert_eq!(started(&at(61), &written), Ok(()), "the attach admits it");
    assert_eq!(admit(at(61)), short(PlanMember::Registrants, 62, 61));
    let raised = reserving_composition(63, 8192);
    assert_eq!(admit(raised), Ok(()), "a raised bound");
}

#[test]
fn a_registrant_bound_the_next_driver_and_the_next_authority_state_apart_is_refused_by_the_attach()
{
    let written = written();
    let (storage, arena) = (storage(1), arena_over(&reserve_pools(4096)));
    let volume = serving_under(&storage, &arena, &written, reserved(62));
    let layout = layout();
    let source = Some(sourced(&written, &layout));
    let apart = reserving_composition(62, 4096).changed(|c| c.inputs = Some(reserved(61)));
    let refused = started(&apart, &written);
    assert!(
        matches!(refused, Err(StartRefusal::Attach(_))),
        "{refused:?}"
    );
    assert_eq!(volume.admit_start(&apart.start(), source), refused);
}

#[test]
fn a_table_depth_is_judged_against_the_next_driver_s_queue_depth() {
    let written = written();
    let lower = Composition::fixture(POOLS, BUDGET).changed(|c| c.queue_depth = 7);
    let refused = StartRefusal::Attach(AttachError::Table(TableError::DepthExceedsDevice {
        depth: DEPTH,
        queue_depth: 7,
    }));
    assert_eq!(started(&lower, &written), Err(refused));
    assert_eq!(admitted(&lower, &written), Err(refused));

    let raised = Composition::fixture(POOLS, BUDGET).changed(|c| {
        c.queue_depth = 16;
        c.depth = 9;
    });
    assert_eq!(started(&raised, &written), Ok(()));
    assert_eq!(admitted(&raised, &written), Ok(()));
    let past = Composition::fixture(POOLS, BUDGET).changed(|c| {
        c.queue_depth = 16;
        c.depth = 17;
        c.storage.volume.read_commands = 4;
    });
    let refused = StartRefusal::Attach(AttachError::Table(TableError::DepthExceedsDevice {
        depth: 17,
        queue_depth: 16,
    }));
    assert_eq!(started(&past, &written), Err(refused));
    assert_eq!(admitted(&past, &written), Err(refused));
}

#[test]
fn a_plan_of_two_receive_pools_whose_counts_pass_u32_is_judged_and_not_refused_for_its_fills() {
    let written = written();
    let wide = Composition::fixture(POOLS, BUDGET).changed(|c| {
        for pool in &mut c.pools {
            if pool.kind == PoolKind::ReceiveWrite {
                pool.count = u32::MAX;
            }
        }
        c.pools.push(PoolSpec {
            kind: PoolKind::ReceiveSmall,
            count: 1,
            buffer_len: super::super::device::SMALL_EXTENT,
        });
    });
    let judged = admitted(&wide, &written);
    assert!(
        !matches!(
            judged,
            Err(StartRefusal::Attach(
                AttachError::ReceiveBuffersBelowFills { .. }
            ))
        ),
        "{judged:?}"
    );
}
