//! [`Volume::admit_start`] returns the same refusal as a warm start with the same composition. It leaves the
//! driver call count unchanged, admits the fixture's composition and refuses a plan below the serving volume's
//! plan.

use std::rc::Rc;

use super::super::config::StorageConfig;
use super::super::device::sim::{Media, SimControl, sim_attached};
use super::super::device::{
    AttachShape, BufferArena, BufferConfigError, Operation, PoolKind, PoolSpec, ShapeMember,
    ShapeRefusal,
};
use super::super::ledger::EngineBudget;
use super::super::placement::PlacementConfig;
use super::super::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use super::super::portable::{ClockScale, PhysicalClock};
use super::super::publish_tests::PAGE;
use super::super::recovery::session_at;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{
    BUFFER, DEPTH, TICK, TestVolume, attach_under_clock, buffer_config, config_for, facts, fenced,
    maintenance_len, specs_with,
};
use super::super::{ConfigError, Storage};
use super::composed::{Composed, Pooled};
use super::warm::Sourced;
use super::warm_sim::{
    FILLS, PREFIX, SHARDS, config_changed, index_over, layout, storage, storage_changed,
    tenure_a_with,
};
use super::{
    AttachError, NextStart, PlanMember, PlanShort, RecordShort, ServingClock, StartRefusal,
    TickConfig, Volume,
};
use crate::failover::records::{Layout, NamedCheckpoint, ShardRecord};
use crate::instrument;
use crate::storage::ServingAuthority;

/// `POOLS` counts the read-response and receive-write buffers of each case's arena.
const POOLS: (u32, u32) = (4, 9);

const BUDGET: usize = 1 << 25;

/// `Composition` owns one start's configuration so a case can change a member and lend a [`NextStart`].
pub(crate) struct Composition {
    pub(crate) storage: StorageConfig,
    pub(crate) shards: Vec<usize>,
    pub(crate) fills: Vec<usize>,
    pub(crate) pools: Vec<PoolSpec>,
    pub(crate) depth: u16,
    pub(crate) tick: TickConfig,
    pub(crate) clock: Box<dyn PhysicalClock>,
    /// `serving` holds the factory of the start's serving clock and one clock it made.
    pub(crate) serving: (Serving, Box<dyn ServingClock>),
    pub(crate) arena_budget: EngineBudget,
    pub(crate) shape: Option<AttachShape>,
    pub(crate) budget: EngineBudget,
}

type Serving = fn() -> Box<dyn ServingClock>;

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
            depth: DEPTH,
            tick: TICK,
            clock: ScriptedClock::trusted(),
            serving: (zero_clock, zero_clock()),
            shape: None,
            arena_budget: EngineBudget::new(usize::MAX),
            budget: EngineBudget::new(budget),
        }
    }

    pub(crate) fn changed(mut self, change: impl FnOnce(&mut Self)) -> Self {
        change(&mut self);
        self
    }

    pub(crate) fn start(&self) -> NextStart<'_> {
        NextStart {
            storage: self.storage,
            index: Some(index_over(&self.shards, &self.fills)),
            buffers: buffer_config(&self.pools),
            depth: self.depth,
            tick: self.tick,
            clock: &*self.clock,
            serving_clock: &*self.serving.1,
            shape: self.shape,
            arena_budget: self.arena_budget,
            budget: self.budget,
        }
    }
}

/// `Written` holds tenure A's media of 40 objects and the record that names its checkpoint.
struct Written {
    media: Media,
    named: NamedCheckpoint,
    record: ShardRecord,
}

fn written() -> Written {
    let _restarted = crate::storage::restart_sessions();
    let a = tenure_a_with(40, |n| [&[n; 4][..], &[n; 40][..]].concat());
    let session = session_at(3, 4);
    let record = ShardRecord {
        shard: session.shard(),
        generation: session.generation(),
        checkpoint: Some(a.named),
        ..crate::storage::store_tests::record()
    };
    Written {
        media: a.media,
        named: a.named,
        record,
    }
}

fn authority(written: &Written, layout: Layout) -> Option<ServingAuthority> {
    let mut authority = ServingAuthority::fixture_under(session_at(3, 4)).laid_out(layout);
    let source =
        super::WarmSource::new(&written.record, layout, authority.session(), &fenced(&[]))?;
    authority.warm = Some(Box::new(source));
    Some(authority)
}

fn sourced<'v>(written: &'v Written, layout: &'v Layout) -> Sourced<'v> {
    Sourced {
        layout,
        named: written.named,
        cut: written.record.cut,
        ancestry: written.record.ancestry.as_slice(),
        coverage_bytes: fenced(&[]).heap_bytes(),
    }
}

/// `serving` attaches [`storage`]'s volume warm over `written`'s media.
fn serving<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a BufferArena<TestPlatform>,
    written: &Written,
) -> (TestVolume<'s, 'a>, SimControl) {
    let authority = authority(written, layout()).expect("the record names a checkpoint");
    attach_under_clock(
        storage,
        arena,
        &written.media,
        authority,
        ScriptedClock::trusted(),
    )
    .expect("the fixture's composition attaches")
}

/// `clock_on` returns a provider on `scale` whose every reading is trusted.
fn clock_on(scale: ClockScale) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::on(scale);
    script.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
    clock
}

fn started(composition: &Composition, written: &Written) -> Result<(), StartRefusal> {
    let next = composition.start();
    let config = next.storage.validate().map_err(StartRefusal::Config)?;
    let index = next.index.expect("an indexed composition");
    let index = index.validate(&config).map_err(StartRefusal::Index)?;
    let buffers = next.buffers.validate().map_err(StartRefusal::Buffers)?;
    let placement = PlacementConfig { control_home: 0 };
    let storage = Storage::initialize_indexed(&config, index, &placement, TestPlatform::heap(PAGE))
        .map_err(|failure| StartRefusal::Init(failure.error))?;
    let mut arena_budget = next.arena_budget;
    let arena = BufferArena::initialize(&buffers, TestPlatform::heap(4096), &mut arena_budget)
        .map_err(|failure| StartRefusal::Init(failure.error))?;
    let (disk, _control) = sim_attached(config_for(7), Rc::clone(&written.media), facts(BUFFER));
    if let Some(shape) = next.shape {
        (shape.admit(&storage, &arena, &disk, next.depth)).map_err(StartRefusal::Shape)?;
    }
    let mut authority = authority(written, layout()).expect("the record names a checkpoint");
    authority.clock = (composition.serving.0)();
    let mut budget = next.budget;
    let attached = Volume::attach(
        &storage,
        &arena,
        disk,
        clock_on(next.clock.scale()),
        authority,
        next.depth,
        next.tick,
        &mut budget,
    );
    attached
        .map(drop)
        .map_err(|(refused, _)| StartRefusal::Attach(refused))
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
            c.storage.volume.metadata_units = PREFIX + 1;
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
    let units = usize::try_from(payload + PREFIX).expect("the plan's units");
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
        c.shards = vec![32, 31];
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
        c.shards = vec![41, 41];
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
        c.clock = clock_on(next);
    });
    assert_eq!(started(&both, &written), Ok(()));
    let refused = StartRefusal::Scale { serving, next };
    assert_eq!(admitted(&both, &written), Err(refused));
    assert_eq!(refused.stage(), "plan");

    let provider = Composition::fixture(POOLS, BUDGET).changed(|c| c.clock = clock_on(next));
    let attach = StartRefusal::Attach(AttachError::ClockScale {
        provider: next,
        contract: serving,
    });
    assert_eq!(admitted(&provider, &written), Err(attach));
    assert_eq!(started(&provider, &written), Err(attach));
}

#[test]
fn a_slot_count_one_above_the_bound_layout_s_entry_cap_is_refused_and_the_cap_itself_is_admitted() {
    let written = written();
    let cap = layout().entries as usize;
    let plan = |slots: usize| {
        Composition::fixture(POOLS, BUDGET).changed(|c| {
            sized(c, slots as u64 + 1, slots);
            c.shards = vec![slots - slots / 2, slots / 2];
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
}

#[test]
fn a_lower_shard_limit_or_another_enabled_shard_count_is_refused_under_an_unchanged_plan() {
    let written = written();
    let shards = |shards: &[usize], fills: &[usize]| {
        let composition = Composition::fixture(POOLS, BUDGET).changed(|c| {
            (c.shards, c.fills) = (shards.to_vec(), fills.to_vec());
        });
        assert_eq!(started(&composition, &written), Ok(()), "{shards:?}");
        admitted(&composition, &written)
    };
    let limit = short(PlanMember::ShardLimit(1), 32, 31);
    assert_eq!(shards(&[32, 31], &FILLS), limit, "a lower total");
    assert_eq!(shards(&[33, 31], &FILLS), limit, "an equal total");
    assert_eq!(shards(&[64], &[4]), short(PlanMember::Shards, 2, 1));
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
    let (layout, bytes) = (layout(), Some(fenced(&[]).heap_bytes()));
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

    let unsized_ = volume.admit_restart(&fixture.start(), &written.record, None);
    assert_eq!(unsized_, Err(StartRefusal::Unsized));
    let cold = ShardRecord {
        checkpoint: None,
        ..written.record
    };
    assert_eq!(volume.admit_restart(&fixture.start(), &cold, None), Ok(()));
    let prefixed = Composition::fixture(POOLS, BUDGET).changed(|c| {
        c.storage.volume.metadata_units = PREFIX + 1;
        c.storage.volume.raw_bytes += super::super::IO_UNIT;
    });
    let named_slot = |refused: Result<(), StartRefusal>| {
        let slot = Err(StartRefusal::Attach(AttachError::NamedSlot {
            units: PREFIX,
            metadata_units: PREFIX + 1,
        }));
        refused == slot
    };
    let warm = volume.admit_restart(&prefixed.start(), &written.record, bytes);
    assert!(named_slot(warm), "{warm:?}");
    let cold = volume.admit_restart(&prefixed.start(), &cold, None);
    assert!(!named_slot(cold), "{cold:?}");
}

#[test]
fn a_warm_start_whose_index_routes_no_shard_is_refused_by_the_load_s_own_outcome() {
    use super::super::recovery::{LoadRefusal, MetadataOutcome};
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

#[test]
fn a_serving_clock_wider_than_the_serving_authority_s_is_charged_at_its_own_size() {
    let written = written();
    let wide = |budget: usize| {
        Composition::fixture(POOLS, budget).changed(|c| c.serving = (wide_clock, wide_clock()))
    };
    let (mut refused, mut admits) = (0, BUDGET);
    assert_eq!(started(&wide(admits), &written), Ok(()));
    while admits - refused > 1 {
        let middle = refused + (admits - refused) / 2;
        match started(&wide(middle), &written) {
            Ok(()) => admits = middle,
            Err(_) => refused = middle,
        }
    }
    assert_eq!(admitted(&wide(admits), &written), Ok(()));
    let short = started(&wide(refused), &written);
    assert!(
        matches!(short, Err(StartRefusal::Attach(AttachError::Envelope(_)))),
        "{short:?}"
    );
    assert_eq!(admitted(&wide(refused), &written), short);
    let narrow = Composition::fixture(POOLS, refused);
    assert_eq!(started(&narrow, &written), Ok(()), "a zero-sized clock");
    assert_eq!(admitted(&narrow, &written), Ok(()));
}

#[test]
fn a_composition_that_departs_from_the_gate_s_shape_is_refused_by_the_shape_s_own_check() {
    let written = written();
    let volume = config_changed(|_| {}).volume;
    let shape = AttachShape {
        read_ops: volume.read_ops,
        read_commands: volume.read_commands,
        read_ahead: volume.read_ahead,
        buffer_bytes: BUFFER,
        table_depth: DEPTH,
        metadata_commands: volume.metadata_commands,
        write_join: volume.write_join,
    };
    let shaped = Composition::fixture(POOLS, BUDGET).changed(|c| c.shape = Some(shape));
    assert_eq!(started(&shaped, &written), Ok(()));
    assert_eq!(admitted(&shaped, &written), Ok(()));

    let wider = Composition::fixture(POOLS, BUDGET).changed(|c| c.storage.volume.read_ops += 1);
    assert_eq!(started(&wider, &written), Ok(()), "the attach admits it");
    let departs = wider.changed(|c| c.shape = Some(shape));
    let refused = StartRefusal::Shape(ShapeRefusal::Departs {
        member: ShapeMember::ReadOps,
        held: volume.read_ops + 1,
        shape: volume.read_ops,
    });
    assert_eq!(started(&departs, &written), Err(refused));
    assert_eq!(admitted(&departs, &written), Err(refused));
    assert_eq!(refused.stage(), "attach");
}

fn capped(config: &mut StorageConfig, metadata: usize, body: usize) {
    (config.metadata_cap, config.body_cap) = (Some(metadata), body);
    config.volume.alloc_search_words = super::super::work_bound(65, 64, 64);
}

fn largest_units(metadata: usize, body: usize) -> u64 {
    let config = config_changed(|config| capped(config, metadata, body));
    let config = config.validate().expect("a valid storage configuration");
    config.largest_geometry().units(0)
}

/// Each pair is the metadata cap and the body cap.
fn lowered(serving: (usize, usize), next: (usize, usize)) -> Result<(), StartRefusal> {
    let written = written();
    let storage = storage_changed(|config| capped(config, serving.0, serving.1));
    let arena = super::super::volume_fixture::arena_with(POOLS.0, POOLS.1);
    let (volume, _control) = self::serving(&storage, &arena, &written);
    let composition = Composition::fixture(POOLS, BUDGET)
        .changed(|composition| capped(&mut composition.storage, next.0, next.1));
    let layout = layout();
    volume.admit_start(&composition.start(), Some(sourced(&written, &layout)))
}

#[test]
fn a_cap_that_lowers_the_largest_record_by_one_unit_is_refused_with_both_figures() {
    let (metadata, body) = (16, 3 * super::super::IO_UNIT);
    let units = largest_units(metadata, body);
    let edge = (1..=body)
        .rev()
        .find(|&lower| largest_units(metadata, lower - 1) < units)
        .expect("a body cap of one unit fewer");
    assert_eq!(lowered((metadata, body), (metadata, edge)), Ok(()));
    let refused = StartRefusal::Record(RecordShort {
        serving_units: units,
        next_units: units - 1,
        serving_bytes: (metadata + body) as u64,
        next_bytes: (metadata + edge - 1) as u64,
    });
    assert_eq!(
        lowered((metadata, body), (metadata, edge - 1)),
        Err(refused)
    );
    assert_eq!(refused.stage(), "record");

    let (metadata, body) = (2 * super::super::IO_UNIT, 200);
    let units = largest_units(metadata, body);
    let edge = (1..=metadata)
        .rev()
        .find(|&lower| largest_units(lower - 1, body) < units)
        .expect("a metadata cap of one unit fewer");
    assert_eq!(lowered((metadata, body), (edge, body)), Ok(()));
    let refused = StartRefusal::Record(RecordShort {
        serving_units: units,
        next_units: units - 1,
        serving_bytes: (metadata + body) as u64,
        next_bytes: (edge - 1 + body) as u64,
    });
    assert_eq!(lowered((metadata, body), (edge - 1, body)), Err(refused));
    assert_eq!(lowered((16, 200), (metadata, body)), Ok(()), "raised caps");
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
            composition.shards = vec![slots / 2; 2];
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
