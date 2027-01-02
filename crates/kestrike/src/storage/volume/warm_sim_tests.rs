//! The production deterministic simulation of warm recovery over one shard's store double, control-plane doubles and
//! one volume's simulated media: a tenure fills, captures and writes its checkpoint through its own unit commands;
//! host loss drops it without quiesce; the record's standby takes the volume over by its own compare-and-swap and
//! loads warm, so the recoverable set survives host loss (P4) and no fill after `Live` takes a restored unit (P6);
//! owner-and-standby loss and a successor crash before its preempt keep the volume and its evidence for the next
//! takeover, and no outcome RESETs or requests replacement (P9).

use std::rc::Rc;

use super::super::super::checkpoint::{
    PLANT, Plant, PossiblyNamed, StagedCheckpoint, SuffixLimits,
};
use super::super::super::device::Operation;
use super::super::super::device::sim::{Media, SimControl, SimDisk, media, sim_attached};
use super::super::super::ledger::EngineBudget;
use super::super::super::lookup::LookupError;
use super::super::super::lookup_tests::lookup;
use super::super::super::portable::PhysicalClock;
use super::super::super::portable::scripted::{ScriptedClock, TEST_EARLIEST};
use super::super::super::publication_tests::{payload, reserved};
use super::super::super::publish_tests::{TRIES, budget, key};
use super::super::super::record::Crc32c;
use super::super::super::recovery::capture_tests::drain;
use super::super::super::recovery::checkpoint::{Checkpoint, encode};
pub(crate) use super::super::super::recovery::delta_replay::{
    PLANT as REPLAY_PLANT, Plant as ReplayPlant,
};
pub(crate) use super::super::super::recovery::suffix::{FLOORLESS, NO_QUEUE};
use super::super::super::recovery::{CaptureEntry, CaptureError};
use super::super::super::recovery::{LoadRefusal, session_at};
use super::super::super::store_tests::{client, shard};
use super::super::super::test_platform::TestPlatform;
use super::super::super::volume_fixture::{
    BUFFER, DEPTH, Device, MEDIA, TICK, arena_with, attach_under, bootstrap, config_for, facts,
    read_back, receive_all, settle,
};
use super::super::super::{
    CacheVersion, IO_UNIT, MetadataOutcome, ReadStatus, Registration, ReserveError, Storage, Volume,
};
use super::super::bootstrap_tests::submitted;
use super::super::clock_tests::pair_of;
use super::super::gate_fixture::{self, Reserving, ZeroClock};
pub(crate) use super::super::helpers::OVER_RESERVE;
use super::super::helpers::PARK;
pub(in crate::storage::volume) use super::suffix_sim_tests::first_write;
pub(in crate::storage::volume) use super::tests::tick;
use super::tests::{first_publish, live, replayed, units};
pub(crate) use super::{
    COLLIDED, HOLD_SKIPS_RESTORE, KEPT_PAIRS_ALONE, ONE_THREAD, REFUSE_ABSENT, RETAIN_ABSENT,
    SPAWN_REFUSED,
};
use crate::failover::fresh::tests::registrant;
use crate::failover::records::{Layout, NamedCheckpoint, ShardRecord, Suffix, VolumeRecord};
use crate::failover::restart::tests as restart_tests;
use crate::failover::takeover::tests::{
    Card, a_holds_c_registered, b_host, b_pair, c_host, c_pair, d_host, designate,
    designate_fresh_host, fence_owner, fence_page_zero, stored_b, stored_c, takeover_of, with_c,
    with_c_and_b,
};
use crate::storage::budget::WorkBudget;
use crate::storage::store::sim::Shared;

/// The predecessor's tenure: generation 3 at `E = 4`, so its session is `(3, 8)` and a takeover's `(3, 10)`.
pub(in crate::storage::volume) fn predecessor_session() -> crate::storage::Session {
    session_at(3, 3)
}

/// The suffix limits of a simulated tenure: a block seals at the next delta stage, and under the fixture's
/// one-sample clock no record stalls.
pub(in crate::storage::volume) const SUFFIX_LIMITS: SuffixLimits = SuffixLimits {
    flush_ns: 0,
    queue_blocks: 8,
    oldest_ns: 1 << 40,
    uncertified: 16,
    rest_ns: 50_000_000,
};

/// A cold tenure of the predecessor's session over fresh media whose suffix never opened, attached under an
/// authority that carries [`layout`], which the attach binds.
pub(crate) fn cold<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
) -> Device<'s, 'a> {
    cold_under(storage, buffers, layout())
}

/// [`cold`] whose attach binds `bound` in place of [`layout`].
pub(in crate::storage::volume) fn cold_under<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    bound: Layout,
) -> Device<'s, 'a> {
    let store = media(MEDIA);
    let authority =
        crate::storage::ServingAuthority::fixture_under(predecessor_session()).laid_out(bound);
    let (mut volume, control) = attach_under(storage, buffers, &store, authority).expect("attach");
    bootstrap(&mut volume, &control);
    Device { volume, control }
}

/// [`uncertified`] whose volume is handed the largest certified end there is, so it counts every durable block as
/// certified.
/// The fixture has no store. A case that lays a store's record of this suffix beside it joins two ends that no one
/// tenure has together where the record's certified end is another: an owner hands its volume the end that its record
/// gives.
pub(in crate::storage::volume) fn tenure<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    end: u64,
) -> Device<'s, 'a> {
    let mut dev = uncertified(storage, buffers, end);
    dev.volume.certify_to(u64::MAX);
    dev
}

/// [`cold`] with the tenure's suffix log open under [`SUFFIX_LIMITS`] over the blocks `[0, end)` of [`layout`]'s
/// delta region.
/// The volume is handed no certified end, so it holds the units of each recorded removal until the caller hands it one
/// past the removal's block.
pub(in crate::storage::volume) fn uncertified<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    end: u64,
) -> Device<'s, 'a> {
    let dev = cold(storage, buffers);
    let own = Suffix {
        session: predecessor_session().get(),
        start: 0,
        certified: 0,
        end,
    };
    let open = (SUFFIX_LIMITS, &layout());
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true), "premise: the tenure's suffix log opens");
    dev
}

/// The metadata prefix of [`storage`]'s volume, in units.
const PREFIX: u64 = 40;

/// The prefix units below the delta region of [`layout`]: `FIRST_SLOT_UNIT` and three slots of three units.
const SLOTTED: u64 = crate::failover::records::FIRST_SLOT_UNIT + 9;

thread_local! {
    /// `Some(blocks)` specifies this thread's delta-region size in blocks; `None` selects [`PREFIX`].
    static REGION: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn prefix() -> u64 {
    REGION
        .get()
        .map_or(PREFIX, |blocks| SLOTTED.saturating_add(blocks))
}

/// `Regioned` holds the `REGION` value that [`regioned`] replaced, and its drop restores that value.
#[must_use]
pub(crate) struct Regioned(Option<u64>, std::marker::PhantomData<*const ()>);

pub(crate) fn regioned(blocks: u64) -> Regioned {
    Regioned(REGION.replace(Some(blocks)), std::marker::PhantomData)
}

impl Drop for Regioned {
    fn drop(&mut self) {
        REGION.set(self.0);
    }
}

/// The records layout over the prefix: three slots of three units, so a slot's entries span two data units, and the
/// rest the delta region.
pub(crate) fn layout() -> Layout {
    Layout {
        units: prefix(),
        slots: 3,
        slot_units: 3,
        entries: 2 * crate::failover::records::UNIT_ENTRIES as u32,
    }
}

/// A storage of the shard's shape: 64 slots over two index shards, `commands` metadata commands, four read
/// operations and read commands, one for each of an owner's four request slots, and recovery limits that hold a job for
/// every read window and destination.
pub(crate) fn storage(commands: u32) -> Storage<TestPlatform> {
    storage_with(commands, None)
}

pub(crate) fn storage_sampled(sample: u64) -> Storage<TestPlatform> {
    let storage = storage(1);
    storage.platform.ticks(&[Some(sample)]);
    storage
}

pub(crate) fn log_of(storage: &Storage<TestPlatform>) -> super::super::super::test_platform::Log {
    storage.platform.log()
}

pub(crate) fn insertion_steps_left(storage: &Storage<TestPlatform>, left: u64) {
    let step = &storage.pool().insert_step;
    step.store(u64::MAX - left, std::sync::atomic::Ordering::Relaxed);
}

/// [`storage`] with maintenance under `maintenance`'s watermarks.
pub(super) fn storage_with(
    commands: u32,
    maintenance: Option<super::super::config::VolumeWatermarks>,
) -> Storage<TestPlatform> {
    storage_shaped(commands, maintenance, None, (65, [61, 61]), |_| {})
}

pub(crate) fn storage_bodied(payload_units: usize, body_cap: usize) -> Storage<TestPlatform> {
    storage_shaped(1, None, None, (payload_units, [61, 61]), |config| {
        config.body_cap = body_cap;
    })
}

/// [`storage`] whose owner's recovery runs under the host's recovery I/O share `io`.
pub(crate) fn storage_shared(
    commands: u32,
    io: super::super::super::recovery::HostShare,
) -> Storage<TestPlatform> {
    storage_shaped(commands, None, Some(io), (65, [61, 61]), |_| {})
}

pub(crate) fn share_of(
    storage: &Storage<TestPlatform>,
) -> super::super::super::recovery::HostShare {
    storage.recovery.io
}

/// [`storage`] of one metadata command over a pool of `slots` slots whose two index shards hold `shards` keys.
pub(crate) fn storage_of(slots: usize, shards: [usize; 2]) -> Storage<TestPlatform> {
    let fills = shards.map(|limit| 4 * usize::from(limit != 0));
    storage_built(1, None, None, (65, shards, fills), |config| {
        config.volume.slot_count = slots;
        config.volume.alloc_search_words = super::super::super::extent::work_bound(65, slots, 1);
    })
}

/// [`storage_of`] with maintenance under `maintenance`'s watermarks.
pub(crate) fn storage_of_under(
    slots: usize,
    shards: [usize; 2],
    maintenance: super::super::config::VolumeWatermarks,
) -> Storage<TestPlatform> {
    let fills = shards.map(|limit| 4 * usize::from(limit != 0));
    storage_built(1, Some(maintenance), None, (65, shards, fills), |config| {
        config.volume.slot_count = slots;
        config.volume.alloc_search_words = super::super::super::extent::work_bound(65, slots, 1);
    })
}

/// `change` edits the [`storage`] configuration before construction. The default metadata command count is one.
pub(crate) fn storage_changed(
    change: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> Storage<TestPlatform> {
    storage_sized(65, change)
}

pub(crate) fn rows_held(storage: &Storage<TestPlatform>) -> usize {
    let pool = storage.pool();
    let slots = 0..pool.records().len();
    slots
        .filter(|&slot| pool.tail_places().get(slot).is_some())
        .count()
}

pub(crate) fn permit_tails(storage: &Storage<TestPlatform>) {
    storage.pool().tail_units().permit();
}

/// `storage` as over a volume whose named checkpoint is of the form that states places.
pub(crate) fn formed(storage: Storage<TestPlatform>) -> Storage<TestPlatform> {
    permit_tails(&storage);
    storage.pool().tail_units().formed();
    storage
}

pub(crate) fn storage_sized(
    payload_units: usize,
    change: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> Storage<TestPlatform> {
    storage_shaped(1, None, None, (payload_units, [61, 61]), change)
}

/// [`storage_changed`] whose two index shards keep `fills` fill records each, where [`storage`]'s keep four.
pub(crate) fn storage_with_fills(
    fills: usize,
    change: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> Storage<TestPlatform> {
    storage_built(1, None, None, (65, [61, 61], [fills; 2]), change)
}

/// The payload units of [`sequence_storage`].
const SEQUENCE_UNITS: u64 = 512;

/// [`storage`] over [`SEQUENCE_UNITS`] payload units with a sequence arena of one root and a body cap one unit past
/// [`EXTENT_PAYLOAD`](super::super::super::EXTENT_PAYLOAD), so a FILL whose body passes one extent's payload is
/// admitted as an object of two extents.
pub(crate) fn sequence_storage() -> Storage<TestPlatform> {
    sequence_storage_shaped(|_| {})
}

/// This fixture uses [`sequence_storage`] geometry and sets `read_units` to the largest configured object's total
/// unit count.
pub(crate) fn sequence_storage_read() -> Storage<TestPlatform> {
    sequence_storage_shaped(|config| {
        let marks = owner_marks(config).expect("the pool holds the fixture owner's PUTs");
        let read_units = super::super::super::owner_fixture::largest_charge(config);
        config.volume.maintenance = Some(super::super::config::VolumeWatermarks {
            read_units,
            ..marks
        });
    })
}

fn sequence_storage_shaped(
    shape: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> Storage<TestPlatform> {
    storage_shaped(
        1,
        None,
        None,
        (SEQUENCE_UNITS as usize, [61, 61]),
        |config| {
            config.volume.block_roots = 1;
            config.volume.alloc_search_words =
                super::super::super::extent::work_bound(SEQUENCE_UNITS, 64, 64);
            config.body_cap = super::super::super::EXTENT_PAYLOAD as usize + IO_UNIT;
            shape(config);
        },
    )
}

/// [`sequence_storage`] with no sequence arena: a FILL whose body passes one extent's payload refuses
/// `Layout(MultipleExtents)`.
pub(crate) fn wide_storage() -> Storage<TestPlatform> {
    storage_shaped(
        1,
        None,
        None,
        (SEQUENCE_UNITS as usize, [61, 61]),
        |config| {
            config.body_cap = super::super::super::EXTENT_PAYLOAD as usize + IO_UNIT;
        },
    )
}

thread_local! {
    /// [`storage_shaped`] copies this thread's `WRITE_JOIN` value into `volume.write_join` at construction.
    pub(crate) static WRITE_JOIN: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    pub(crate) static MARKS: std::cell::Cell<Option<(u64, usize, u64)>> = const { std::cell::Cell::new(None) };
    /// [`config_built`] sets this thread's `CAPS` value, a metadata cap and a body cap, on the configuration it builds.
    pub(crate) static CAPS: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
    pub(crate) static STATES_PAIR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`storage_with`] over `payload_units` payload units and two index shards that hold `shards` keys, under the
/// recovery I/O share `io`, or the test volume's own share when `None`, its configuration changed by `shape`.
fn storage_shaped(
    commands: u32,
    maintenance: Option<super::super::config::VolumeWatermarks>,
    io: Option<super::super::super::recovery::HostShare>,
    (payload_units, shards): (usize, [usize; 2]),
    shape: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> Storage<TestPlatform> {
    let sizes = (payload_units, shards, [4, 4]);
    storage_built(commands, maintenance, io, sizes, shape)
}

thread_local! {
    static CALLER_NEVER_MAINTAINS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Set on a thread of [`on_case_threads`], which has the setting of its case's own thread in [`CALLER_NEVER_MAINTAINS`].
    static RUNS_FOR_A_CASE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The guard of [`caller_never_maintains`]; its drop restores the thread's earlier setting.
#[must_use]
pub(crate) struct CallerNeverMaintains(bool, std::marker::PhantomData<*const ()>);

impl Drop for CallerNeverMaintains {
    fn drop(&mut self) {
        CALLER_NEVER_MAINTAINS.set(self.0);
    }
}

/// The call sets [`never_maintained`] to true on this thread. Dropping the guard restores the value saved by the
/// call.
pub(crate) fn caller_never_maintains(why: &'static str) -> CallerNeverMaintains {
    assert!(!why.is_empty(), "a case under this guard states its reason");
    CallerNeverMaintains(
        CALLER_NEVER_MAINTAINS.replace(true),
        std::marker::PhantomData,
    )
}

/// `never_maintained` uses this predicate to check the calling thread before reading `CALLER_NEVER_MAINTAINS`.
fn on_a_case_thread() -> bool {
    let thread = std::thread::current();
    let named = |name: &str| name == "main" || name.contains("::") || name.starts_with("owner-");
    RUNS_FOR_A_CASE.get() || thread.name().is_some_and(named)
}

/// The composed fixture must read `CALLER_NEVER_MAINTAINS` on the case thread that holds its guard.
pub(crate) fn never_maintained() -> bool {
    assert!(
        on_a_case_thread(),
        "the composed fixture is built on a case's own thread, where its guard stands"
    );
    CALLER_NEVER_MAINTAINS.get()
}

/// `each` of every index below `count`, in the order of the indexes, on the threads of
/// [`on_threads`](crate::failover::sim::on_threads). Each thread takes the setting of [`caller_never_maintains`] that the case's
/// own thread holds, so a composed fixture that `each` builds reads the guard of its case.
pub(crate) fn on_case_threads<R: Send>(count: usize, each: impl Fn(usize) -> R + Sync) -> Vec<R> {
    let setting = never_maintained();
    crate::failover::sim::on_threads(count, |at| {
        CALLER_NEVER_MAINTAINS.set(setting);
        RUNS_FOR_A_CASE.set(true);
        each(at)
    })
}

/// Each case that holds [`caller_never_maintains`], by its file under `src/` and its name.
const HOLDERS: [(&str, &str); 18] = [
    (
        "host/duties_capture_tests.rs",
        "a_fill_takes_no_unit_until_the_open_is_acknowledged_and_the_entry_a_later_load_finds_stands_whole",
    ),
    (
        "host/duties_capture_tests.rs",
        "a_late_tail_block_is_read_by_no_load_behind_a_publication_over_a_full_region",
    ),
    (
        "host/duties_capture_tests.rs",
        "a_present_pair_in_an_unflushed_tail_opens_under_a_refused_clock_and_stays_lost",
    ),
    (
        "host/duties_capture_tests.rs",
        "an_expired_omitted_entry_a_later_load_keeps_reads_expired_and_its_retirement_frees_its_run_once",
    ),
    (
        "host/duties_power_cut_tests.rs",
        "a_cut_at_every_round_of_an_attached_reach_tenure_over_an_atomic_area_restarts_on_a_durable_prefix_of_the_ledger",
    ),
    (
        "host/duties_power_cut_tests.rs",
        "a_cut_at_every_round_of_an_instance_reach_tenure_over_a_sealed_area_restarts_on_a_durable_prefix_of_the_ledger",
    ),
    (
        "host/duties_power_cut_tests.rs",
        "a_cut_between_the_two_blocks_of_a_record_restarts_on_a_prefix_that_ends_ahead_of_the_record",
    ),
    (
        "host/duties_power_cut_tests.rs",
        "a_maintained_single_reach_sweep_reaches_each_count_of_the_unmaintained_one_and_takes_a_returned_unit_again",
    ),
    (
        "host/duties_power_cut_tests.rs",
        "control_a_replace_excluded_by_its_first_block_alone_fails_the_grown_sweep",
    ),
    (
        "host/duties_power_cut_tests.rs",
        "control_a_replay_that_excludes_nothing_fails_the_warm_sweep",
    ),
    (
        "host/duties_power_cut_tests.rs",
        "control_a_replay_that_excludes_nothing_serves_an_invalidated_version_behind_a_cut_of_the_instance_reach_sweep",
    ),
    (
        "host/duties_walk_removal_tests.rs",
        "control_a_replay_that_excludes_nothing_fails_the_takeover_sweep",
    ),
    (
        "host/duties_walk_removal_tests.rs",
        "control_a_replay_that_excludes_nothing_serves_no_prefix_behind_a_cut_at_each_of_three_places_inside_a_turn",
    ),
    (
        "net/takeover_history_tests/closed_end.rs",
        "a_later_start_serves_nothing_at_or_above_the_end_another_session_closed",
    ),
    (
        "net/takeover_history_tests/closed_end.rs",
        "a_start_over_the_last_suffix_takes_an_unwritten_block_for_the_tail_and_holds_on_a_disputed_one",
    ),
    (
        "net/takeover_history_tests/closed_end.rs",
        "control_with_the_page_cleared_in_the_store_a_start_serves_the_object_an_invalidate_covered",
    ),
    (
        "net/takeover_history_tests/failed_tail.rs",
        "control_with_the_closed_suffix_read_a_later_start_serves_a_replacement_from_the_blocks_that_read_whole_again",
    ),
    (
        "net/takeover_history_tests/readmitted.rs",
        "a_readmitted_owners_blocks_end_at_its_recorded_reservation_and_the_next_recovery_reads_none",
    ),
];

/// `holders_in` attributes each call of `caller_never_maintains` to the nearest preceding function whose `fn`
/// starts immediately after a newline. It returns an empty name when no such function precedes the call.
fn holders_in(text: &str) -> Vec<&str> {
    let call = concat!("caller_never_maintains", "(");
    let mut found = Vec::new();
    for (at, _) in text.match_indices(call) {
        let ahead = &text[..at];
        if ahead.ends_with("fn ") {
            continue;
        }
        let opened = ahead.rfind("\nfn ").map(|line| line + 4);
        let name = opened.map(|from| &ahead[from..]);
        found.push(name.and_then(|name| name.split('(').next()).unwrap_or(""));
    }
    found
}

#[test]
fn the_guard_of_an_unmaintained_owner_has_its_eighteen_holders_and_no_other() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut sources = Vec::new();
    crate::oracle::guard_tests::sources(&root, &root, &mut sources);
    let mut held: Vec<(&str, &str)> = (sources.iter())
        .flat_map(|(path, text)| {
            holders_in(text)
                .into_iter()
                .map(|name| (path.as_str(), name))
        })
        .collect();
    held.sort_unstable();
    assert_eq!(held, HOLDERS);
    let planted = concat!(
        "\nfn another_case() {\n    let _never = caller_never_maintains",
        "(\"\");\n}\n"
    );
    assert_eq!(holders_in(planted), ["another_case"]);
}

/// Target retired allowance for [`owner_marks`], in units, before the largest-charge and `room` bounds apply.
const ALLOWANCE: u64 = 5;

thread_local! {
    static PLAN_RESERVE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// The guard of [`plan_reserve`]; its drop restores the thread's earlier setting.
#[must_use]
pub(crate) struct PlanReserve(u64, std::marker::PhantomData<*const ()>);

impl Drop for PlanReserve {
    fn drop(&mut self) {
        PLAN_RESERVE.set(self.0);
    }
}

/// The call sets this thread's increment of the retired allowance to `units` for [`owner_marks`]. Dropping the guard
/// restores the value saved by the call.
pub(crate) fn plan_reserve(units: u64) -> PlanReserve {
    PlanReserve(PLAN_RESERVE.replace(units), std::marker::PhantomData)
}

/// When `config.volume.maintenance` is `None`, [`owner_marks`] computes default watermarks for [`storage_built`]
/// from the owner fixture's `PUTS` through `floor_marks`. `room` is the largest retired allowance whose floor
/// stays within the placeable ceiling. The allowance is the larger of one largest charge and [`ALLOWANCE`]
/// units, capped at `room`. When [`never_maintained`] reads true, the allowance equals `room`. [`owner_marks`]
/// returns `None` when `room` is below one largest charge.
/// The allowance includes the increment set by [`plan_reserve`] before the `room` cap applies.
fn owner_marks(
    config: &super::super::super::config::StorageConfig,
) -> Option<super::super::config::VolumeWatermarks> {
    use super::super::super::owner_fixture::{PUTS, floor_marks, largest_charge};
    let largest = largest_charge(config);
    let ceiling = (config.validate().expect("a valid configuration")).placeable_ceiling();
    let promised = u64::from(PUTS).checked_mul(largest)?;
    let room = ceiling.checked_sub(config.volume.reserve_units.checked_add(promised)?)?;
    let allowance = if never_maintained() {
        room
    } else {
        room.min(largest.max(ALLOWANCE) + PLAN_RESERVE.get())
    };
    (room >= largest).then(|| floor_marks(config, PUTS, allowance))
}

/// [`storage_shaped`] whose index shards keep `fills` fill records.
fn storage_built(
    commands: u32,
    maintenance: Option<super::super::config::VolumeWatermarks>,
    io: Option<super::super::super::recovery::HostShare>,
    (payload_units, shards, fills): (usize, [usize; 2], [usize; 2]),
    shape: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> Storage<TestPlatform> {
    use super::super::super::publish_tests::{PAGE, storage_from};
    let index = index_over(&shards, &fills);
    let config = config_built(commands, maintenance, io, payload_units, shape);
    let storage = storage_over(&config, &index);
    let owner = storage.index().expect("an indexed storage");
    let mut placed = [0usize; 2];
    for n in 1..=KEYS {
        let route = (owner.hasher)
            .route_unpaid(&key(n), &owner.geometry, crate::index::Prefetch::NONE)
            .expect("an enabled shard");
        placed[route.shard().0] += 1;
    }
    assert!(
        shards.contains(&0) || placed.iter().all(|&count| count <= 32),
        "keys 1..={KEYS} route {placed:?} under the fixed pair, past 32 keys in a shard"
    );
    storage
}

/// The returned storage routes keys with `PAIR` and starts with the platform's monotonic clock at 1.
pub(crate) fn storage_over(
    config: &super::super::super::config::StorageConfig,
    index: &crate::index::IndexConfig<'_>,
) -> Storage<TestPlatform> {
    use super::super::super::publish_tests::{PAGE, storage_from};
    let mut storage = storage_from(config, index, TestPlatform::heap(PAGE));
    storage.install_hasher(crate::index::KeyHasher::with_key_pair(PAIR.0, PAIR.1));
    storage.platform.ticks(&[Some(1)]);
    storage
}

pub(crate) const SHARDS: [usize; 2] = [61, 61];
pub(crate) const FILLS: [usize; 2] = [4, 4];

pub(crate) fn index_over<'a>(
    shards: &'a [usize],
    fills: &'a [usize],
) -> crate::index::IndexConfig<'a> {
    crate::index::IndexConfig {
        fills,
        ..super::super::super::publish_tests::index_config(shards, (1, 1), 1)
    }
}

pub(crate) fn config_changed(
    change: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> super::super::super::config::StorageConfig {
    config_built(1, None, None, 65, change)
}

fn config_built(
    commands: u32,
    maintenance: Option<super::super::config::VolumeWatermarks>,
    io: Option<super::super::super::recovery::HostShare>,
    payload_units: usize,
    shape: impl FnOnce(&mut super::super::super::config::StorageConfig),
) -> super::super::super::config::StorageConfig {
    use super::super::super::config::StorageConfig;
    let mut volume = super::super::test_volume_with(payload_units * IO_UNIT, prefix(), 64);
    volume.metadata_commands = commands;
    (volume.read_ops, volume.read_commands) = (4, 4);
    volume.maintenance = maintenance;
    volume.write_join = WRITE_JOIN.with(std::cell::Cell::get);
    if let Some((low_units, min_free_slots, retired_units)) = MARKS.with(std::cell::Cell::get) {
        volume.maintenance = Some(super::super::config::VolumeWatermarks {
            low_units,
            min_free_slots,
            retired_units,
            apart_units: u64::MAX,
            read_units: 0,
            spare_rights: 0,
        });
    }
    let jobs = (super::super::super::checkpoint::WINDOWS + 2) as u32;
    (volume.recovery.jobs, volume.recovery.adopt) = (jobs, jobs);
    if let Some(io) = io {
        volume.recovery.io = io;
    }
    let mut config = StorageConfig {
        lease_limit: 16,
        volume,
        ..super::super::super::publish_tests::storage_config(64)
    };
    if let Some((metadata, body)) = CAPS.with(std::cell::Cell::get) {
        super::super::next_start_tests::capped(&mut config, metadata, body);
    }
    shape(&mut config);
    if config.volume.maintenance.is_none() {
        config.volume.maintenance = owner_marks(&config);
    }
    config
}

/// The most keys a test of this module publishes.
const KEYS: u8 = 50;

/// The index key pair of every storage here, under which keys `1..=KEYS` place at most 32 in either shard, so the
/// writer's publication and the successor's restored publication fit the shards' visible limits on every run.
const PAIR: (u64, u64) = (0x5eed_0001, 0x5eed_0002);

/// Tenure A over fresh media: `count` published objects, captured and written as checkpoint 9 through A's unit
/// commands. Returns the media, the entries, the named checkpoint and A's free and placeable units; A's volume drops
/// without quiesce, the host loss.
fn tenure_a(count: u8) -> (Media, Vec<CaptureEntry>, NamedCheckpoint, (u64, u64)) {
    let a = tenure_a_with(count, |n| [&key(n)[..4], &[n; 40][..]].concat());
    (a.media, a.entries, a.named, a.writer)
}

/// What tenure A left behind at its host loss.
pub(crate) struct TenureA {
    pub(crate) media: Media,
    pub(crate) entries: Vec<CaptureEntry>,
    pub(crate) named: NamedCheckpoint,
    /// A's free and placeable units after its capture.
    pub(crate) writer: (u64, u64),
    /// Every write A's device executed, in order: its payload fills, then its checkpoint units.
    pub(crate) attempts: Vec<super::super::super::device::sim::Attempt>,
    /// The publications of A that stored no portable pair, as A's volume counted them.
    pub(crate) absent: u64,
}

/// [`tenure_a`] whose object `n` holds `content(n)`, four metadata bytes then the body, with A's write attempts.
pub(crate) fn tenure_a_with(count: u8, content: impl Fn(u8) -> Vec<u8>) -> TenureA {
    tenure_replacing(predecessor_session(), count, content, None).0
}

/// [`tenure_a_with`] whose object `untrusted`, one of two or more, is published last, under an untrusted reading of
/// A's provider, so its slot and its checkpoint row hold the absent pair.
pub(crate) fn tenure_a_untrusted(
    count: u8,
    untrusted: u8,
    content: impl Fn(u8) -> Vec<u8>,
) -> TenureA {
    assert!(
        (1..=count).contains(&untrusted),
        "object {untrusted} is none of the tenure's {count} objects"
    );
    let session = predecessor_session();
    tenure_on(
        media(MEDIA),
        shard(),
        session,
        count,
        content,
        None,
        Some(untrusted),
    )
    .0
}

const EVERY: u8 = 0;

pub(crate) fn tenure_a_unpaired(count: u8, content: impl Fn(u8) -> Vec<u8>) -> TenureA {
    let session = predecessor_session();
    let store = media(MEDIA);
    tenure_on(store, shard(), session, count, content, None, Some(EVERY)).0
}

/// [`tenure_a_with`] for `shard`: the checkpoint and its unit identities name `shard`.
pub(crate) fn tenure_a_on(
    shard: crate::net::ownership::Shard,
    count: u8,
    content: impl Fn(u8) -> Vec<u8>,
) -> TenureA {
    let session = crate::storage::session_on(shard, 3, 3);
    tenure_on(media(MEDIA), shard, session, count, content, None, None).0
}

pub(crate) fn tenure_a_over(store: Media, count: u8, content: impl Fn(u8) -> Vec<u8>) -> TenureA {
    tenure_on(
        store,
        shard(),
        predecessor_session(),
        count,
        content,
        None,
        None,
    )
    .0
}

/// Publishes `payload`, four metadata bytes then the body, as object `n` through `dev` and services both shards'
/// fills.
fn publish_object<'s>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, '_>,
    n: u8,
    payload: &[u8],
) {
    use super::super::super::publication_tests::{DEADLINE, reserved};
    use super::super::super::publish_tests::{TRIES, budget};
    let mut fill = reserved(storage, &key(n), &payload[4..]).unwrap();
    dev.fill(&mut fill, payload);
    drop(
        fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())
            .unwrap(),
    );
    for shard in 0..2 {
        let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
        storage
            .service_fills(crate::index::ShardIndex(shard), 8, &mut budget)
            .unwrap();
    }
}

/// [`tenure_a_with`] for a tenure of `session` that, after its checkpoint is written, publishes `replaced.1` over
/// object `replaced.0`, and
/// returns the suffix record of that replacement: the captured entry leaves and the new publication's entry, read
/// from a second capture pass, enters. The tenure writes the new record's payload; it writes no suffix block.
pub(crate) fn tenure_replacing(
    session: crate::storage::Session,
    count: u8,
    content: impl Fn(u8) -> Vec<u8>,
    replaced: Option<(u8, Vec<u8>)>,
) -> (
    TenureA,
    Option<super::super::super::recovery::delta::Record>,
) {
    tenure_on(
        media(MEDIA),
        shard(),
        session,
        count,
        content,
        replaced.map(|(n, payload)| (n, payload, None)),
        None,
    )
}

/// Captures `storage`'s members in one pass and writes their checkpoint through `volume`, stepping `control` until each
/// unit's write ends: the pass, the captured entries and the checkpoint's name, with no read-back and no commit to a
/// store. `known` is the checkpoint that the tenure's record names, whose slot the write leaves. The checkpoint
/// carries the number `capture`, or its own pass's for `None`. The pass stays in flight, so a later one needs its
/// finish first. A read event that a step delivers is dropped.
///
/// # Panics
///
/// Where the pass, the stage, the encode or a unit's write is refused or fails, or a unit's write stays unfinished for
/// 1000 device steps.
pub(crate) fn checkpointed(
    storage: &Storage<TestPlatform>,
    volume: &mut super::super::super::volume_fixture::TestVolume<'_, '_>,
    control: &SimControl,
    shard: crate::net::ownership::Shard,
    known: Option<NamedCheckpoint>,
    capture: Option<u32>,
) -> (u32, Vec<CaptureEntry>, NamedCheckpoint) {
    let pass = storage.start_capture(1024, true, 1024).unwrap();
    let entries = drain(storage);
    let session = volume.authority.session().get();
    let mut possible = PossiblyNamed::new((shard, session), layout(), known);
    let checkpoint = Checkpoint {
        shard,
        session,
        capture: capture.unwrap_or(pass),
    };
    let mut cut = super::super::super::checkpoint::Cut::new();
    for entry in &entries {
        cut.push(entry, &EngineBudget::unlimited()).unwrap();
    }
    cut.save(Vec::new().into());
    if STATES_PAIR.get() {
        cut.key(storage.index_key_pair().expect("an indexed storage"));
    }
    let reservation = possible.reserve_stage(checkpoint, &cut).unwrap();
    let encode = super::super::checkpoint::Encode {
        reservation,
        cut,
        input: 0,
        budget: EngineBudget::unlimited(),
        kept: Vec::new(),
    };
    let encoded = inline(|| {
        volume.encode(encode).expect("the volume admits the encode");
        (0..1000)
            .find_map(|_| volume.take_encoded())
            .expect("the encode lands")
    });
    let mut stage = encoded
        .expect("the encode runs")
        .staged
        .expect("the stage encodes");
    for unit in 0..stage.units().len() as u32 {
        volume
            .stage_unit_write(&possible, &mut stage, unit)
            .unwrap();
        let mut out = Vec::with_capacity(16);
        let done = (0..1000)
            .find_map(|_| {
                super::super::super::volume_fixture::step(volume, control, &mut out);
                out.clear();
                volume.take_unit()
            })
            .expect("the unit write ends");
        assert_eq!(
            done,
            super::super::checkpoint::UnitDone::Written {
                slot: stage.slot(),
                unit,
                count: 1
            }
        );
    }
    (pass, entries, stage.named())
}

/// The tenure reads a scripted provider whose reading is the fixture's trusted one. With `untrusted`, that object
/// is published behind the others, a millisecond of the monotonic clock later and under one queued untrusted
/// reading, which the tenure's later publications share. With an object's number beside `replaced`, the tenure
/// holds a one-unit reservation of that object, which it never publishes, while it publishes the replacement: the
/// reservation takes the lowest free unit and the replacement's payload the unit above it, and no record names the
/// reservation, so its unit is free at every later load.
/// What tenure A's device holds of a lent fill's two commands at the loss of its host.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lent {
    /// The header's segment alone.
    Page,
    /// The later segment alone.
    Payload,
    /// Both, with every piece owed.
    Owed,
    /// Both, and the fill is refuted.
    Refuted,
    Whole,
    WholeRefuted,
}

thread_local! {
    /// Where a case sets it, tenure A ends behind [`lent_at_loss`].
    static LENT_AT_LOSS: std::cell::Cell<Option<Lent>> = const { std::cell::Cell::new(None) };
}

/// The key number of the lent fill that [`lent_at_loss`] leaves.
const LENT: u8 = 0xC7;
/// The payload bytes of that fill: two commands of the fixture's write length, in three pieces.
const LENT_LEN: usize = BUFFER as usize + 6000;
const WHOLE_LEN: usize = 14_000;

impl Lent {
    fn whole(self) -> bool {
        matches!(self, Self::Whole | Self::WholeRefuted)
    }
}

/// On a volume that sends ahead, a lent fill of [`LENT_LEN`] bytes under key [`LENT`] sends two commands with its
/// last piece, the later segment's and then the header's, with every piece owed. The device lands what `lent`
/// names, the fill's publication is refused `Incomplete`, and the device takes no later command.
fn lent_at_loss<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    dev: &mut Device<'s, 'a>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    lent: Lent,
) {
    use super::super::super::owner_fixture::write_tokens;
    use super::super::super::publication_tests::DEADLINE;
    use super::super::super::volume_fixture::{ample_io, step};
    dev.volume.lend_ahead(true);
    let len = if lent.whole() { WHOLE_LEN } else { LENT_LEN };
    let body: Vec<u8> = (0..len).map(|at| (at % 251) as u8).collect();
    let reserved = super::super::super::writable_tests::reserve_at(
        storage,
        &key(LENT),
        CacheVersion(0),
        0,
        len,
    );
    let mut fill = reserved.expect("a reservation");
    let first = fill.lends(&dev.volume).expect("the fill lends");
    let crc = Crc32c::detect();
    let before = write_tokens(&dev.control).len();
    let (mut packets, mut at) = (Vec::new(), 0);
    while at < len {
        let end = (at + if at == 0 { first } else { 8192 }).min(len);
        let fragment = &body[at..end];
        let mut packet = buffers
            .acquire(super::super::super::device::PoolKind::ReadResponse)
            .expect("a packet");
        packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
        let piece = packet.source(IO_UNIT..IO_UNIT + fragment.len()).unwrap();
        let taken = fill.lend(
            &mut dev.volume,
            piece.hold().unwrap(),
            crc.checksum(fragment),
            &mut ample_io(),
        );
        assert!(taken.is_ok(), "{lent:?}: the fill takes the piece at {at}");
        packets.push(packet);
        at = end;
    }
    let mut out = Vec::with_capacity(16);
    if lent.whole() {
        dev.volume.flush_writes();
    }
    let ours = write_tokens(&dev.control)[before..].to_vec();
    let out_at_loss = match (lent, &ours[..]) {
        (Lent::Page, &[payload_command, _]) => {
            dev.control.hold(payload_command);
            1
        }
        (Lent::Payload, &[_, page_command]) => {
            dev.control.hold(page_command);
            1
        }
        (Lent::Owed | Lent::Refuted, &[_, _]) | (Lent::Whole | Lent::WholeRefuted, &[_]) => 0,
        _ => panic!("{lent:?}: premise: the commands sent with the last piece: {ours:?}"),
    };
    for _ in 0..64 {
        if dev.control.outstanding() == out_at_loss {
            break;
        }
        step(&mut dev.volume, &dev.control, &mut out);
        out.clear();
    }
    assert_eq!(dev.control.outstanding(), out_at_loss, "{lent:?}");
    if matches!(lent, Lent::Refuted | Lent::WholeRefuted) {
        fill.refuted();
    }
    assert!(
        !fill.is_ready(&dev.volume),
        "{lent:?}: the fill is not ready"
    );
    let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
    assert_eq!(
        published.map(|_| ()),
        Err(super::super::super::FillPublishError::Incomplete),
        "{lent:?}: the publication is refused"
    );
    let _cut = dev.control.cut(u64::from(LENT));
    std::mem::forget(packets);
}

fn tenure_on(
    store: Media,
    shard: crate::net::ownership::Shard,
    session: crate::storage::Session,
    count: u8,
    content: impl Fn(u8) -> Vec<u8>,
    replaced: Option<(u8, Vec<u8>, Option<u8>)>,
    untrusted: Option<u8>,
) -> (
    TenureA,
    Option<super::super::super::recovery::delta::Record>,
) {
    let storage = match LENT_AT_LOSS.get() {
        Some(_) => storage_bodied(65, LENT_LEN),
        None => storage(1),
    };
    let buffers = super::super::super::volume_fixture::arena_with(4, 9);
    let wrote = session.get();
    let authority = crate::storage::ServingAuthority::fixture_under(session).laid_out(layout());
    let (clock, readings) = ScriptedClock::with_script();
    if untrusted != Some(EVERY) {
        readings.trusted(TEST_EARLIEST, TEST_EARLIEST + 2_000_000);
    }
    let (mut volume, control) = super::super::super::volume_fixture::attach_under_clock(
        &storage, &buffers, &store, authority, clock,
    )
    .expect("attach");
    bootstrap(&mut volume, &control);
    control.record_attempts();
    let mut dev = Device { volume, control };
    for n in (1..=count).filter(|&n| Some(n) != untrusted) {
        publish_object(&storage, &mut dev, n, &content(n));
    }
    if let Some(n) = untrusted.filter(|&n| n != EVERY) {
        use super::super::super::portable::{Reading, Untrusted};
        assert!(
            count > 1,
            "an earlier publication reads the trusted reading"
        );
        // Publications inside one millisecond of the monotonic clock share one provider reading, so the sample
        // steps a millisecond before this publication reads the queued one.
        let sample = storage.platform.last_sample();
        let sample = sample.expect("the earlier publications sampled the clock");
        storage.platform.ticks(&[Some(sample + 1_000_000)]);
        readings.queue(&[Reading::untrusted(Untrusted::Stale)]);
        publish_object(&storage, &mut dev, n, &content(n));
    }
    let (volume, control) = (&mut dev.volume, &dev.control);
    let (pass, entries, named) = checkpointed(&storage, volume, control, shard, None, Some(9));
    assert_eq!(entries.len(), usize::from(count));
    assert_eq!(dev.volume.authority.session().get(), wrote);
    let writer = units(&storage);
    let record = replaced.map(|(n, payload, beside)| {
        use super::super::super::recovery::delta::{Cause, Record, identity_of};
        let aside = beside.map(|aside| {
            reserved(&storage, &key(aside), &[aside; 40])
                .expect("premise: a reservation beside the replacement")
        });
        publish_object(&storage, &mut dev, n, &payload);
        drop(aside);
        // The checkpoint's pass ends before the pass that reads the replacement's entry starts.
        super::super::super::recovery::capture_tests::finish(&storage, pass).unwrap();
        storage.start_capture(1024, true, 1024).unwrap();
        let later = drain(&storage);
        let of = |entries: &[CaptureEntry]| {
            let entry = entries.iter().find(|entry| entry.key == key(n));
            entry.expect("the object is published").clone()
        };
        let (old, new) = (of(&entries), of(&later));
        assert_ne!(
            old.extents, new.extents,
            "the replacement holds its own units"
        );
        Record::Replace {
            old: identity_of(&old),
            cause: Cause::Evict,
            new,
        }
    });
    let lent = LENT_AT_LOSS.get();
    if let Some(lent) = lent {
        lent_at_loss(&storage, &mut dev, &buffers, lent);
    }
    let a = TenureA {
        media: store,
        entries,
        named,
        writer,
        attempts: dev.control.attempts(),
        absent: dev.volume.report().clock.absent.total(),
    };
    if lent.is_some() {
        std::mem::forget(dev);
        std::mem::forget(buffers);
        std::mem::forget(storage);
    }
    (a, record)
}

/// A suffix record.
pub(crate) type SuffixRecord = super::super::super::recovery::delta::Record;

/// The suffix record of `entry`'s eviction.
pub(crate) fn removal_of(entry: &CaptureEntry) -> SuffixRecord {
    use super::super::super::recovery::delta::{Cause, Record, identity_of};
    Record::Remove {
        identity: identity_of(entry),
        cause: Cause::Evict,
    }
}

/// The suffix record of `entry`'s invalidation.
pub(crate) fn invalidation_of(entry: &CaptureEntry) -> SuffixRecord {
    use super::super::super::recovery::delta::{Cause, Record, identity_of};
    Record::Remove {
        identity: identity_of(entry),
        cause: Cause::Invalidate,
    }
}

pub(crate) fn expiry_of(entry: &CaptureEntry) -> SuffixRecord {
    use super::super::super::recovery::delta::{Cause, Record, identity_of};
    Record::Remove {
        identity: identity_of(entry),
        cause: Cause::Expire,
    }
}

/// The INSERT of the new entry of `record`, a REPLACE, bound live-only: its pair is `PortableExpiry::ABSENT`, as a FILL
/// published under an untrusted clock reading binds it.
pub(crate) fn live_only_insert(record: &SuffixRecord) -> SuffixRecord {
    use super::super::super::recovery::delta::Record;
    match record {
        Record::Replace { new, .. } => Record::Insert(CaptureEntry {
            deadline_ns: 0,
            lifetime_ms: 0,
            ..new.clone()
        }),
        other => panic!("{other:?}"),
    }
}

pub(crate) fn past_limits(
    record: SuffixRecord,
    replaced: &[CaptureEntry],
    several_extents: bool,
) -> SuffixRecord {
    use super::super::super::recovery::delta::Record;
    let Record::Replace {
        old,
        cause,
        mut new,
    } = record
    else {
        panic!("{record:?}");
    };
    if several_extents {
        let replaced = replaced.iter().find(|entry| entry.key == new.key);
        new.extents
            .extend(&replaced.expect("the replaced entry").extents);
    } else {
        new.allocation |= 1 << 60;
    }
    Record::Replace { old, cause, new }
}

pub(crate) fn clock_and_limit(
    record: SuffixRecord,
    captured: &[CaptureEntry],
    clock_on_kept: bool,
) -> Vec<SuffixRecord> {
    use super::super::super::recovery::delta::{Cause, Record, identity_of};
    let Record::Replace { old, cause, new } = record else {
        panic!("{record:?}");
    };
    let of = |n: u8| captured.iter().find(|entry| entry.key == key(n));
    let kept = of(3).expect("the checkpoint holds object 3");
    let replaced = of(2).expect("the checkpoint holds object 2");
    let withheld = |entry: &CaptureEntry| CaptureEntry {
        deadline_ns: u64::MAX / 2,
        lifetime_ms: 1,
        ..entry.clone()
    };
    let several = |entry: &CaptureEntry| {
        let mut entry = entry.clone();
        entry.extents.extend(&replaced.extents);
        entry
    };
    let rewritten = CaptureEntry {
        version: kept.version + 1,
        ..kept.clone()
    };
    let (rewritten, new) = match clock_on_kept {
        true => (withheld(&rewritten), several(&new)),
        false => (several(&rewritten), withheld(&new)),
    };
    vec![
        Record::Replace {
            old: identity_of(kept),
            cause: Cause::Evict,
            new: rewritten,
        },
        Record::Replace { old, cause, new },
    ]
}

/// The device unit of the payload a replacement record's new entry names.
pub(crate) fn replacement_unit(record: &SuffixRecord) -> u32 {
    match record {
        super::super::super::recovery::delta::Record::Replace { new, .. } => payload_unit(new),
        other => panic!("{other:?}"),
    }
}

/// The slot and the units of a checkpoint of `entries` that the tenure whose record names `named` stages under
/// `named`'s own capture identity, or the stage's refusal. The set is the tenure's at that record, so it found
/// `named` named.
pub(crate) fn restaged(
    named: NamedCheckpoint,
    entries: &[CaptureEntry],
) -> Result<(u32, Vec<Vec<u8>>), super::super::super::checkpoint::StageRefusal> {
    let mut possible = PossiblyNamed::new((shard(), named.session), layout(), Some(named));
    let checkpoint = Checkpoint {
        shard: shard(),
        session: named.session,
        capture: named.capture,
    };
    let budget = EngineBudget::unlimited();
    let stage = StagedCheckpoint::new(
        (
            Crc32c::detect(),
            crate::storage::volume_fixture::block_write(),
        ),
        &mut possible,
        (checkpoint, entries),
        &budget,
    )?;
    let units = stage.units().iter().map(|unit| unit.to_vec()).collect();
    Ok((stage.slot(), units))
}

/// What the owner's suffix writer did in [`append_suffix`].
pub(crate) struct Appended {
    /// Why the store recorded no suffix, when it refused: a chain at its cap before any request, or the store
    /// client's own refusal.
    pub(crate) unreserved: Option<super::super::super::checkpoint::WriteRefused>,
    /// The block each appended record sealed, with its LSN, in order: the records' prefix up to the first the log
    /// refused before any change, so `blocks[i]` holds `records[i]`; empty when the store refused.
    pub(crate) blocks: Vec<(u64, Vec<u8>)>,
}

/// The owner the shard record names records a suffix of `records.len()` blocks from `start` through
/// `checkpoint::reserve_unbound`, opens its `SuffixLog` over the record's floor, and appends each record as one sealed
/// block, stopping at the first the log refuses. With `certify` it then takes every block as written and certifies the suffix to its durable end through
/// `checkpoint::certify`. The caller lands the blocks' bytes on the media.
pub(crate) fn append_suffix(
    store: &Shared,
    start: u64,
    records: &[SuffixRecord],
    certify: bool,
) -> Appended {
    append_suffix_as(
        store,
        (start, crate::storage::volume_fixture::block_write()),
        records,
        certify,
    )
}

pub(crate) fn append_suffix_as(
    store: &Shared,
    (start, write): (u64, crate::storage::device::BlockWrite),
    records: &[SuffixRecord],
    certify: bool,
) -> Appended {
    append_suffix_to(store, (start, write), records, certify.then_some(u64::MAX))
}

pub(crate) fn append_suffix_to(
    store: &Shared,
    (start, write): (u64, crate::storage::device::BlockWrite),
    records: &[SuffixRecord],
    certified: Option<u64>,
) -> Appended {
    use super::super::super::checkpoint::{
        certify as certify_suffix, reserve_unbound, settled_floor,
    };
    use super::super::super::recovery::suffix::{SuffixLimits, SuffixLog};
    use crate::failover::records::Suffix;
    use crate::failover::retire::Target;
    let mut client = client(store);
    let read = client
        .read::<ShardRecord>(crate::storage::store::Key::Shard(shard()))
        .unwrap();
    let record = *read.value();
    let session =
        crate::net::ownership::session_of(record.generation.get() as u32, record.attempts * 2);
    let mut possible = PossiblyNamed::new((shard(), session), layout(), record.checkpoint);
    let own = Target::of(&record);
    let suffix = Suffix {
        session,
        start,
        certified: start,
        end: start + records.len() as u64,
    };
    let mut appended = Appended {
        unreserved: None,
        blocks: Vec::new(),
    };
    let reserved = match reserve_unbound(&mut client, &mut possible, (&read, own), suffix) {
        Ok(reserved) => reserved,
        Err(refused) => {
            appended.unreserved = Some(refused);
            return appended;
        }
    };
    let floor =
        settled_floor(&possible, reserved.value()).expect("the reservation settled the set");
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 1 << 40,
        rest_ns: 50_000_000,
    };
    let mut log = SuffixLog::default();
    log.seals(write);
    assert!(log.open(
        (Crc32c::detect(), shard()),
        (limits, &layout()),
        suffix,
        floor
    ));
    for record in records {
        if log.append(0, record).is_err() {
            break;
        }
        log.seal_cut();
        let mut unit = [0; super::super::super::recovery::delta::UNIT_LEN];
        let lsn = log.take(&mut unit).expect("the sealed block");
        appended.blocks.push((lsn, unit.to_vec()));
        log.written(lsn);
    }
    if let Some(blocks) = certified {
        let end = log.durable().min(start.saturating_add(blocks));
        certify_suffix(&mut client, &mut possible, (&reserved, own), end).unwrap();
    }
    appended
}

/// The delta blocks of the layout.
pub(crate) fn region() -> u64 {
    super::super::super::recovery::delta::blocks(&layout())
}

/// The device unit of delta block `lsn`.
pub(crate) fn block_unit(lsn: u64) -> u32 {
    let region = super::super::super::recovery::delta::blocks(&layout());
    (layout().units - region + lsn % region) as u32
}

/// The delta block of `session` at `lsn` holding `records`, which must fit one block.
pub(crate) fn suffix_block(
    session: u64,
    lsn: u64,
    records: &[super::super::super::recovery::delta::Record],
) -> Vec<u8> {
    suffix_block_on(shard(), session, lsn, records)
}

pub(crate) fn suffix_block_on(
    shard: crate::net::ownership::Shard,
    session: u64,
    lsn: u64,
    records: &[super::super::super::recovery::delta::Record],
) -> Vec<u8> {
    let block = super::super::super::recovery::delta::Block {
        shard,
        session,
        lsn,
    };
    let blocks = super::super::super::recovery::delta_tests::packed_as(block, records);
    assert_eq!(blocks.len(), 1);
    blocks[0].to_vec()
}

pub(crate) fn sealed_suffix_block(
    session: u64,
    lsn: u64,
    records: &[super::super::super::recovery::delta::Record],
) -> Vec<u8> {
    let block = super::super::super::recovery::delta::Block {
        shard: shard(),
        session,
        lsn,
    };
    let blocks = super::super::super::recovery::delta_tests::packed_sectored_at(block, 0, records);
    assert_eq!(blocks.len(), 1);
    blocks[0].to_vec()
}

/// Feeds `bytes`, one unit, to `assembler` as delta block `lsn` of `session`. The result says whether the block ends
/// at a record's end; the records the block completes join `records`.
///
/// # Errors
///
/// The step that refused the block, with its hole: the block's decode, its continuation of the assembler's records,
/// or the assembly of one of its parts.
fn block_fed(
    assembler: &mut super::super::super::recovery::delta::Assembler,
    records: &mut Vec<super::super::super::recovery::delta::Record>,
    bytes: &[u8],
    (session, lsn): (u64, u64),
) -> Result<bool, String> {
    use super::super::super::recovery::delta::{Block, decode};
    let expected = Block {
        shard: shard(),
        session,
        lsn,
    };
    let parts = decode(Crc32c::detect(), expected, session, bytes, Vec::new())
        .map_err(|hole| format!("a written block decodes: {hole:?}"))?;
    let closed = (parts.last()).is_some_and(|(head, _)| head.index + 1 == head.count);
    assembler
        .admit(&parts)
        .map_err(|hole| format!("the block continues the assembler's records: {hole:?}"))?;
    for part in parts {
        let fed = super::super::super::recovery::delta_tests::fed(assembler, part)
            .map_err(|hole| format!("a part assembles: {hole:?}"))?;
        records.extend(fed);
    }
    Ok(closed)
}

/// `unit` is a prefix-unit index into `media`. The result says whether the block ends at a record's end; the records
/// the block completes join `records`. A block [`block_fed`] refuses panics with the refusing step.
fn block_into(
    assembler: &mut super::super::super::recovery::delta::Assembler,
    records: &mut Vec<super::super::super::recovery::delta::Record>,
    media: &[u8],
    unit: usize,
    (session, lsn): (u64, u64),
) -> bool {
    let bytes = &media[unit * IO_UNIT..(unit + 1) * IO_UNIT];
    block_fed(assembler, records, bytes, (session, lsn))
        .unwrap_or_else(|refused| panic!("{refused}"))
}

/// The records that `block`, the bytes of one unit, holds whole as delta block `lsn` of `session`: `None` when the
/// bytes do not decode as that block, or the block opens or ends inside a record.
pub(crate) fn whole_block_records(
    block: &[u8],
    session: u64,
    lsn: u64,
) -> Option<Vec<SuffixRecord>> {
    let (mut assembler, mut records) = Default::default();
    let closed = block_fed(&mut assembler, &mut records, block, (session, lsn)).ok()?;
    closed.then_some(records)
}

/// `block_records_at` panics if decoding fails or the block starts or ends inside a record.
pub(crate) fn block_records_at(
    media: &[u8],
    unit: usize,
    session: u64,
    lsn: u64,
) -> Vec<super::super::super::recovery::delta::Record> {
    let (mut assembler, mut records) = Default::default();
    let closed = block_into(&mut assembler, &mut records, media, unit, (session, lsn));
    assert!(closed, "the block at {lsn} ends inside a record");
    records
}

/// The records of the delta blocks `lsns` of `session` that `media` holds at this layout's prefix units, through one
/// assembler carried across the blocks, so a record that spans two blocks decodes once whole.
pub(crate) fn range_records(
    media: &[u8],
    session: u64,
    lsns: std::ops::Range<u64>,
) -> Vec<super::super::super::recovery::delta::Record> {
    assert!(
        lsns.start <= lsns.end && lsns.end <= super::super::super::recovery::LSN_LIMIT + 1,
        "the range {lsns:?} runs backwards or past the last LSN"
    );
    let (mut assembler, mut records, mut closed) = (Default::default(), Vec::new(), true);
    for lsn in lsns {
        let unit = block_unit(lsn) as usize;
        closed = block_into(&mut assembler, &mut records, media, unit, (session, lsn));
    }
    assert!(closed, "the range ends inside a record");
    records
}

/// A range of two blocks whose records cross the block boundary decodes to the records packed into it, each once.
#[test]
fn a_record_that_spans_two_blocks_decodes_once_from_their_range() {
    let (media, records) = spanning();
    let session = predecessor_session().get();
    assert_eq!(range_records(&media, session, 0..2), records);
}

fn spanning() -> (Vec<u8>, Vec<super::super::super::recovery::delta::Record>) {
    use super::super::super::recovery::delta::{Block, Cause, Record, identity_of};
    let session = predecessor_session().get();
    let records: Vec<Record> = (0..100u64)
        .map(|n| {
            let entry = CaptureEntry {
                key: key(n as u8),
                allocation: n << 32,
                session,
                version: 1,
                deadline_ns: 0,
                lifetime_ms: 0,
                tail: 0,
                extents: Vec::new(),
            };
            Record::Remove {
                identity: identity_of(&entry),
                cause: Cause::Expire,
            }
        })
        .collect();
    let first = Block {
        shard: shard(),
        session,
        lsn: 0,
    };
    let blocks = super::super::super::recovery::delta_tests::packed_as(first, &records);
    assert_eq!(blocks.len(), 2, "the records fill two blocks");
    let parts = super::super::super::recovery::delta::decode(
        Crc32c::detect(),
        first,
        session,
        &blocks[0][..],
        Vec::new(),
    )
    .expect("block 0 decodes");
    let (last, _) = parts.last().expect("block 0 holds a part");
    assert!(
        last.index + 1 < last.count,
        "block 0 ends at a record's end: {last:?}"
    );
    let mut media = vec![0; layout().units as usize * IO_UNIT];
    for (lsn, block) in blocks.iter().enumerate() {
        let at = block_unit(lsn as u64) as usize * IO_UNIT;
        media[at..at + IO_UNIT].copy_from_slice(&block[..]);
    }
    (media, records)
}

#[test]
#[should_panic(expected = "the range ends inside a record")]
fn a_range_that_ends_inside_a_record_is_refused() {
    let (media, _) = spanning();
    range_records(&media, predecessor_session().get(), 0..1);
}

#[test]
#[should_panic(expected = "the block continues the assembler's records")]
fn a_range_that_starts_inside_a_record_is_refused() {
    let (media, _) = spanning();
    range_records(&media, predecessor_session().get(), 1..2);
}

#[test]
#[should_panic(expected = "runs backwards or past the last LSN")]
fn a_reversed_range_is_refused() {
    let media = vec![0; layout().units as usize * IO_UNIT];
    let reversed = std::ops::Range { start: 2, end: 0 };
    range_records(&media, predecessor_session().get(), reversed);
}

/// `range_records` returns an empty vector when `lsns.start == lsns.end <= LSN_LIMIT + 1` and panics when
/// `lsns.end > LSN_LIMIT + 1`.
#[test]
#[should_panic(expected = "runs backwards or past the last LSN")]
fn a_range_past_the_last_lsn_is_refused() {
    let media = vec![0; layout().units as usize * IO_UNIT];
    let session = predecessor_session().get();
    let limit = super::super::super::recovery::LSN_LIMIT;
    assert_eq!(range_records(&media, session, 2..2), Vec::new());
    assert_eq!(
        range_records(&media, session, limit + 1..limit + 1),
        Vec::new()
    );
    range_records(&media, session, limit + 1..limit + 2);
}

/// The storage key of object `n`.
pub(crate) fn object_key(n: u8) -> [u8; 32] {
    key(n)
}

/// The index shard that the key of object `n` routes to under `storage`'s hasher and geometry, and the first slot of
/// the key's placement window in `storage`'s pool: a fill of the key takes the lowest free slot of that window, or
/// the first free slot after it when the window holds none.
pub(crate) fn placed(storage: &Storage<TestPlatform>, n: u8) -> (usize, usize) {
    let route = (storage.route(&key(n))).expect("an indexed storage with an enabled shard");
    let slots = storage.pool().descriptor().slot_count;
    let window = crate::storage::free::window_of(route.fingerprint(), slots);
    (
        route.shard().0,
        window.expect("a pool of one window or more"),
    )
}

/// The device unit that holds the slot row of the entry at `index` of `named`'s capture order: a slot of one-extent
/// entries holds [`UNIT_ENTRIES`](crate::failover::records::UNIT_ENTRIES) rows a data unit, after its unit 0.
pub(crate) fn row_unit(named: NamedCheckpoint, index: usize) -> u32 {
    let data = 1 + index / crate::failover::records::UNIT_ENTRIES as usize;
    crate::failover::records::FIRST_SLOT_UNIT as u32
        + named.slot * layout().slot_units
        + data as u32
}

/// The entries the units of checkpoint `named` of `shard` hold on `store`, in capture order: the named slot's units
/// decoded by [`SlotDecode`](super::super::super::recovery::checkpoint::SlotDecode) as one destination, for a reader
/// of the capturing session under `storage`'s geometry, with no suffix replayed. Panics when a unit fails its identity
/// or crc check, the load guard refuses the entries, or the decode withholds one, and unless `storage` is live.
pub(crate) fn checkpoint_entries(
    storage: &Storage<TestPlatform>,
    store: &Media,
    (shard, named): (crate::net::ownership::Shard, NamedCheckpoint),
) -> Vec<CaptureEntry> {
    use super::super::super::recovery::checkpoint::SlotDecode;
    use super::super::super::recovery::checkpoint_tests::{no_suffix, routing, settle};
    let pool = (storage.live_pool()).expect(
        "a live storage whose control mapping holds the geometry of its checkpoint entries",
    );
    let descriptor = pool.descriptor();
    let limits = super::super::super::recovery::LoadLimits {
        payload_start: 0,
        payload_end: descriptor.geometry.payload_units(),
        reserve_units: 0,
        slot_count: descriptor.slot_count,
        n_max: descriptor.slot_count,
        record_chunk_len: storage.record.chunk_len(),
        extents: crate::storage::geometry::EXTENT_LIMIT as usize,
        tails: false,
    };
    let checkpoint = Checkpoint {
        shard,
        session: named.session,
        capture: named.capture,
    };
    let mut decode = SlotDecode::new(
        (
            Crc32c::detect(),
            crate::storage::volume_fixture::block_write(),
        ),
        checkpoint,
        named.units,
        named.session,
        limits,
        routing(1),
        (no_suffix(), 0, &[]),
    )
    .expect("a decode of the named units");
    let first = (crate::failover::records::FIRST_SLOT_UNIT as usize
        + named.slot as usize * layout().slot_units as usize)
        * IO_UNIT;
    let bytes = store.borrow()[first..first + named.units as usize * IO_UNIT].to_vec();
    let window = decode.window(0, named.units, bytes);
    settle(&mut decode, window);
    let load = decode.finish().expect("no helper failed");
    assert_eq!((load.verdict, &load.damage), (Ok(()), &None), "{named:?}");
    let chunks = load.shards.iter().flatten();
    let entries: Vec<CaptureEntry> = chunks
        .flat_map(|chunk| chunk.captured())
        .map(|(entry, _)| entry)
        .collect();
    assert_eq!(
        (
            entries.len() as u64,
            load.slot_withheld,
            load.slot_superseded
        ),
        (load.slot_found, 0, 0),
        "{named:?}"
    );
    entries
}

/// The device unit of `entry`'s one payload unit.
pub(crate) fn payload_unit(entry: &CaptureEntry) -> u32 {
    let locator = super::ExtentLocator::from_bits(entry.extents[0]);
    assert_eq!((entry.extents.len(), locator.len_units()), (1, 1));
    let address = prefix() + locator.start_unit();
    u32::try_from(address)
        .unwrap_or_else(|_| panic!("the payload unit's address {address} does not fit 32 bits"))
}

/// The shard's store: the record names A owner at `E = 4` with C as standby, the checkpoint `named` at cut 0 and no
/// suffix; the volume record enrolls A, C and, when `with_b`, B, under the test layout.
pub(crate) fn shard_store(named: NamedCheckpoint, with_b: bool) -> Shared {
    shard_store_with(named, with_b, 4, (0, &[]))
}

/// [`shard_store`] whose record names A owner at `E = attempts`, the cut `cut` and the suffixes `ancestry`.
pub(crate) fn shard_store_with(
    named: NamedCheckpoint,
    with_b: bool,
    attempts: u32,
    (cut, ancestry): (u64, &[crate::failover::records::Suffix]),
) -> Shared {
    let shard = ShardRecord {
        checkpoint: Some(named),
        cut,
        ancestry: crate::failover::records::Ancestry::new(ancestry).unwrap(),
        standby: Some(c_host()),
        ..restart_tests::shard_record(attempts)
    };
    let volume = stating(VolumeRecord {
        layout: layout(),
        ..if with_b { with_c_and_b() } else { with_c() }
    });
    restart_tests::store(shard, volume)
}

pub(crate) fn stating(mut record: VolumeRecord) -> VolumeRecord {
    let limits = stated(&storage(1));
    (record.pairs.iter_mut()).for_each(|pair| pair.limits = Some(limits));
    record
}

/// A restarting standby reports `storage`'s limits at enrollment.
pub(crate) fn stated(storage: &Storage<TestPlatform>) -> crate::failover::records::StatedLimits {
    let form = crate::storage::volume_fixture::block_write();
    crate::failover::records::StatedLimits {
        admitted: true,
        ..storage.stated_limits(form).expect("a live storage")
    }
}

pub(crate) type Manifest = (
    crate::net::ownership::ShardGeneration,
    crate::failover::records::VolumeId,
    Option<NamedCheckpoint>,
    u64,
    crate::failover::records::Ancestry,
);

pub(crate) fn carrying(
    mut authority: crate::storage::ServingAuthority,
    source: super::WarmSource,
) -> crate::storage::ServingAuthority {
    authority.warm = Some(Box::new(source));
    authority
}

/// The shard record's manifest: generation, volume, checkpoint, cut and ancestry.
pub(crate) fn manifest(store: &Shared) -> Manifest {
    let record = restart_tests::shard_now(store);
    (
        record.generation,
        record.active,
        record.checkpoint,
        record.cut,
        record.ancestry,
    )
}

/// A successor's volume: over the reserving driver, whose registry shows the successor's pair holding the type-2
/// reservation, so the authority's Report issues the serving token.
pub(crate) type Successor<'s, 'a> = Volume<'s, 'a, TestPlatform, Reserving>;

/// The successor `host` takes the volume over through the store and `card`, and attaches a fresh storage over
/// `store`'s media with the capability, running `body` under parked helpers. `takeover` fences the record's owner
/// before `host` takes over.
pub(super) fn takeover<R>(
    records: &Shared,
    store: &Media,
    successor: (
        crate::failover::records::Host,
        &mut Card,
        &restart_tests::Stored,
    ),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> R {
    takeover_with((1, TICK), records, store, successor, body)
}

pub(crate) fn takeover_with<R>(
    (commands, tick): (u32, super::super::TickConfig),
    records: &Shared,
    store: &Media,
    (host, card, local): (
        crate::failover::records::Host,
        &mut Card,
        &restart_tests::Stored,
    ),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> R {
    fence_owner(records);
    let path = takeover_of(records, host);
    let taken = path
        .run(&mut client(records), local, card)
        .expect("the takeover");
    assert!(taken.warm().is_some(), "the record names the checkpoint");
    let own = taken.fenced().own();
    // `takeover_of` runs under the gate fixture's limits.
    let bounds = super::super::gate_fixture::bounds_of(super::super::gate_fixture::limits());
    let (authority, fencing) =
        crate::storage::ServingAuthority::restarted(bounds, Box::new(ZeroClock), taken);
    assert!(fencing.coverage().is_some(), "every page is fenced");
    let room = crate::storage::volume_fixture::RECOVERY_ROOM.get();
    let maintenance_len = crate::storage::volume_fixture::MAINTENANCE_LEN.get();
    let storage = storage_shaped(commands, None, None, (65, [61, 61]), |config| {
        config.volume.read_commands -= commands - 1;
        config.volume.recovery.input_bytes *= room;
        config.volume.recovery.output_bytes *= room;
    });
    let buffers = crate::storage::volume_fixture::pools_maintained(
        TestPlatform::heap(4096),
        (4, crate::storage::volume_fixture::BUFFER),
        (9, crate::storage::volume_fixture::BUFFER),
        (commands, maintenance_len.max(4096)),
        2,
    );
    let clock = (ScriptedClock::trusted(), tick);
    let (mut volume, control, _) =
        attach_successor_with(&storage, &buffers, store, (authority, own), clock);
    PARK.with(|park| park.set(true));
    let result = body(&storage, &mut volume, &control);
    PARK.with(|park| park.set(false));
    result
}

/// Attaches `storage`'s volume over `store`'s media under `authority`, behind the reserving driver whose registry
/// shows the successor's pair `own` holding the type-2 reservation, so the authority's Report issues the serving
/// token. Returns the volume, the device's control and the registry, the tenure's Report table.
pub(crate) fn attach_successor<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    store: &Media,
    authority: crate::storage::ServingAuthority,
    own: crate::failover::evidence::Pair,
) -> (
    Successor<'s, 'a>,
    SimControl,
    super::super::gate_fixture::Control,
) {
    let clock = (ScriptedClock::trusted(), TICK);
    attach_successor_with(storage, buffers, store, (authority, own), clock)
}

/// [`attach_successor`] under the physical clock `clock`.
pub(crate) fn attach_successor_with<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    store: &Media,
    (authority, own): (
        crate::storage::ServingAuthority,
        crate::failover::evidence::Pair,
    ),
    (clock, tick): (Box<dyn PhysicalClock>, super::super::TickConfig),
) -> (
    Successor<'s, 'a>,
    SimControl,
    super::super::gate_fixture::Control,
) {
    let device = sim_attached(config_for(7), Rc::clone(store), facts(BUFFER));
    attach_successor_over(storage, buffers, device, (authority, own), (clock, tick))
}

pub(super) fn attach_successor_over<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    (disk, control): (SimDisk, SimControl),
    (authority, own): (
        crate::storage::ServingAuthority,
        crate::failover::evidence::Pair,
    ),
    (clock, tick): (Box<dyn PhysicalClock>, super::super::TickConfig),
) -> (
    Successor<'s, 'a>,
    SimControl,
    super::super::gate_fixture::Control,
) {
    let registry = gate_fixture::registry();
    let disk = gate_fixture::reserving_as(disk, &registry, own, 2);
    {
        let mut registry = registry.borrow_mut();
        registry.entries.push(registrant(own, 2, true));
        registry.rtype = 2;
    }
    let volume = Volume::attach(
        storage,
        buffers,
        disk,
        clock,
        authority,
        DEPTH,
        tick,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    (volume, control, registry)
}

/// Ticks `volume` through its warm bootstrap, at most 128 ticks.
pub(super) fn load(volume: &mut Successor<'_, '_>, control: &SimControl) {
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            return;
        }
        super::tests::tick(volume, control);
    }
}

/// The clocks one warm load samples: the volume's physical clock, which reads the trusted instant `physical_ns`
/// with zero width on every read, and the storage platform's monotonic sample `monotonic_ns`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LoadClock {
    /// Nanoseconds since the Unix epoch.
    pub(crate) physical_ns: u64,
    /// Nanoseconds on the storage platform's monotonic clock.
    pub(crate) monotonic_ns: u64,
}

/// Attaches `storage`'s volume over `media` warm under the fixture authority of `session`, from the checkpoint
/// `record` names under `layout`, and drives at most 1024 bootstrap ticks, whose helper-pool jobs run inline on the
/// calling thread; busy mark, install and publication shares run on scoped workers, and a refused worker start can end
/// the load `MetadataFailed`. A load that
/// ends `Open` is brought to `Live` and its control rebased; a load with any other outcome, or one still initializing
/// after the bound, returns its device as the load left it, short of `Live`. Under `clock` the load samples its two
/// readings; with `None` the volume reads `ScriptedClock::trusted()` and the platform's samples stay as the caller
/// left them. The load checks restored entries against `coverage`, the fenced coverage of the tenure's stored pages,
/// and against a fenced coverage that holds no entry under `None`. The calling thread's fixture sessions continue
/// above a generation-1 `session`, so a later fixture attach on this thread writes a higher session. Returns `None`
/// when `WarmSource::new` returns `None` or the attach returns `Err`.
///
/// # Panics
///
/// When an `Open` load's replay does not reach `Live`, or when the device holds a pending command or a posted
/// completion as its control rebases.
pub(crate) fn warm_device<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::super::device::BufferArena<TestPlatform>,
    media: &Media,
    (record, layout, session): (&ShardRecord, Layout, crate::storage::Session),
    clock: Option<LoadClock>,
    coverage: Option<&crate::storage::page_coverage::Coverage>,
) -> Option<Device<'s, 'a>> {
    session.continue_fixture_sequence();
    let mut authority = crate::storage::ServingAuthority::fixture_under(session);
    let empty = crate::storage::volume_fixture::fenced(&[]);
    let coverage = coverage.map_or(empty, |coverage| std::sync::Arc::new(coverage.clone()));
    let source = super::WarmSource::new(record, layout, authority.session(), &coverage)?;
    authority.warm = Some(Box::new(source));
    let physical = match clock {
        Some(clock) => {
            storage.platform.ticks(&[Some(clock.monotonic_ns)]);
            let (physical, script) = ScriptedClock::with_script();
            script.trusted(clock.physical_ns, clock.physical_ns);
            physical
        }
        None => ScriptedClock::trusted(),
    };
    let attached = crate::storage::volume_fixture::attach_under_clock(
        storage, buffers, media, authority, physical,
    );
    let (mut volume, control) = attached.ok()?;
    driven(storage, &mut volume, &control);
    Some(Device { volume, control })
}

/// `driven` runs at most 1024 bootstrap ticks of `volume` with helper-pool jobs inline on the calling thread. A load
/// that ends `Open` reaches `Live` and rebases `control`; every other outcome stays as the load ended.
pub(crate) fn driven(
    storage: &Storage<TestPlatform>,
    volume: &mut crate::storage::volume_fixture::TestVolume<'_, '_>,
    control: &SimControl,
) {
    inline(|| {
        let mut out = Vec::with_capacity(16);
        for _ in 0..1024 {
            if !volume.readiness().initializing() {
                break;
            }
            control.tick(64);
            let _ = volume.poll_storage(0, &mut out);
            volume.release_parked();
            out.clear();
        }
    });
    if volume.metadata_outcome() == MetadataOutcome::Open {
        live(storage, volume);
        control.rebase();
    }
}

/// Runs `body` with the calling thread's inline-recovery flag set, so recovery helper jobs run on this thread, and
/// restores the flag's prior value when `body` returns or unwinds.
pub(crate) fn inline<R>(body: impl FnOnce() -> R) -> R {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            crate::storage::INLINE_RECOVERY.with(|cell| cell.set(self.0));
        }
    }
    let _restore = Restore(crate::storage::INLINE_RECOVERY.with(|cell| cell.replace(true)));
    body()
}

/// Whether the capture lock was taken and the storage's suffix log holds no open block and no sealed block awaiting
/// durability; `false` when the lock is refused.
pub(crate) fn suffix_idle(storage: &Storage<TestPlatform>) -> bool {
    let pool = storage.pool();
    pool.capture_lock()
        .is_ok_and(|capture| capture.suffix.idle())
}

/// A planted change: releases the capture pass in flight as the unrecorded removal of a member at step 1 does;
/// `false` when the lock is refused, when no pass in flight could still publish, or when the removal leaves the pass
/// publishable.
pub(crate) fn release_capture(storage: &Storage<TestPlatform>) -> bool {
    let pool = storage.pool();
    pool.capture_lock().is_ok_and(|mut capture| {
        let publishable = capture.submission_allowed().is_ok();
        capture.left(1, false);
        publishable && capture.submission_allowed() == Err(CaptureError::Released)
    })
}

/// Sets the mark the close's drain sets when it ends a mapping, so the storage refuses every later capture start
/// `Drained`; `false` when the lock is refused.
pub(crate) fn mark_drained(storage: &Storage<TestPlatform>) -> bool {
    let pool = storage.pool();
    pool.capture_lock()
        .map(|mut capture| capture.drained())
        .is_ok()
}

/// A planted defect: clears the mark the close's drain set, so the storage admits the next capture start; `false`
/// when the lock is refused or no mark stood.
pub(crate) fn forget_drain(storage: &Storage<TestPlatform>) -> bool {
    let pool = storage.pool();
    pool.capture_lock()
        .is_ok_and(|mut capture| capture.forget_drain())
}

/// A planted defect: clears the mark an unrecorded fill left on the capture pass in flight, so the storage proves
/// that pass's cut; `false` when the lock is refused or no pass in flight held the mark.
pub(crate) fn forget_join(storage: &Storage<TestPlatform>) -> bool {
    let pool = storage.pool();
    pool.capture_lock()
        .is_ok_and(|mut capture| capture.forget_join())
}

/// The keys of `entries` that serve at `Live`, with every other key missing.
fn hits<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Successor<'s, '_>,
    control: &SimControl,
    entries: &[CaptureEntry],
) -> Vec<[u8; 32]> {
    let mut reader = storage.register().unwrap();
    let mut hits = Vec::new();
    for entry in entries {
        match lookup(&mut reader, &entry.key, 4) {
            Ok(lease) => {
                let delivered = read_back(volume, control, &lease);
                assert_eq!(delivered.status, ReadStatus::Complete);
                let n = (1..=u8::MAX)
                    .find(|&n| key(n) == entry.key)
                    .expect("a published key");
                assert_eq!(delivered.bytes, [&key(n)[..4], &[n; 40][..]].concat());
                hits.push(entry.key);
            }
            Err(LookupError::Missing) => {}
            Err(other) => panic!("{other:?}"),
        }
    }
    hits
}

/// The payload units of `store` that hold a written record: the units of S.
fn units_of(store: &Media) -> usize {
    let media = store.borrow();
    (16..media.len() / IO_UNIT)
        .filter(|unit| {
            media[unit * IO_UNIT..unit * IO_UNIT + 8]
                .iter()
                .any(|byte| *byte != 0)
        })
        .count()
}

/// The named slot's `unit` overwritten with that unit of a checkpoint of `entries` the predecessor encoded as its
/// capture 8: a delayed predecessor landing on the recovery evidence.
pub(crate) fn stale_landing(
    store: &Media,
    named: NamedCheckpoint,
    entries: &[CaptureEntry],
    unit: u32,
) {
    let earlier = Checkpoint {
        shard: shard(),
        session: predecessor_session().get(),
        capture: 8,
    };
    let units = encode(Crc32c::detect(), earlier, entries, layout().slot_units).unwrap();
    let prefix = (crate::failover::records::FIRST_SLOT_UNIT as usize
        + named.slot as usize * layout().slot_units as usize
        + unit as usize)
        * IO_UNIT;
    store.borrow_mut()[prefix..prefix + IO_UNIT].copy_from_slice(&units[unit as usize][..]);
}

/// The entries of `entries` with their row on data unit `unit` of the slot: a slot of one-extent entries holds one row
/// per entry, [`UNIT_ENTRIES`](crate::failover::records::UNIT_ENTRIES) rows a data unit, in capture order.
fn on_unit(entries: &[CaptureEntry], unit: usize) -> Vec<[u8; 32]> {
    let per = crate::failover::records::UNIT_ENTRIES as usize;
    (entries.iter().skip((unit - 1) * per).take(per))
        .map(|entry| entry.key)
        .collect()
}

/// Records that the predecessor acknowledged an INVALIDATE of `key` at version 0 on its coverage page, fenced under
/// its session.
pub(crate) fn acknowledged_invalidation(records: &Shared, key: [u8; 32]) {
    use crate::storage::page_coverage::{Interval, Limits, merged, page_of};
    let record = restart_tests::shard_now(records);
    let interval = Interval::new(CacheVersion(0), CacheVersion(0)).unwrap();
    let limits = Limits {
        intervals: 4,
        page_bytes: record.page_cap.get() as usize,
    };
    let at = crate::storage::store::Key::Page(shard(), page_of(&key, record.pages));
    let mut client = client(records);
    let read = client
        .read::<crate::failover::records::CoveragePage>(at)
        .unwrap();
    let page = crate::failover::records::CoveragePage {
        fence: predecessor_session().get(),
        ..read.value().clone()
    };
    let page = merged(&page, (key, interval), limits).unwrap();
    client.replace(&read, page).unwrap();
}

/// P4: after host loss the named standby takes the same volume over by its compare-and-swap and loads the whole
/// recoverable set warm, with no device write and the record's manifest kept; an INVALIDATE the predecessor
/// acknowledged on a coverage page excludes its entry. A delayed predecessor landing on one data unit of the named
/// slot, applied at rest before the attach or while the successor's read of it is in flight, loses exactly the
/// entries with a row on that unit, the rest of S serving; the same landing on unit 0 loses nothing. The
/// total-eviction control, which refuses the whole load on any damage, ends the load `Unloadable(StaleWrite)` on
/// either arm and retains nothing of S.
#[test]
fn warm_takeover_on_the_same_volume_after_host_loss_retains_s_under_delayed_predecessor_landings() {
    let count = 50;
    let (store, entries, named, writer) = tenure_a(count);
    assert_eq!(named.units, 3, "unit 0 and two data units");
    let records = shard_store(named, false);
    let invalidated = entries[7].key;
    acknowledged_invalidation(&records, invalidated);
    let before = manifest(&records);
    let prefix = store.borrow()[..self::prefix() as usize * IO_UNIT].to_vec();
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    takeover(
        &records,
        &store,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(submitted(control, Operation::Write).len(), 0);
            let omitted = volume.recovery_report().warm.omitted;
            let free = units(storage).0;
            let returned = first_publish(storage, volume);
            live(storage, volume);
            let served = hits(storage, volume, control, &entries);
            let others = entries.iter().map(|entry| entry.key);
            let lost: Vec<_> = others
                .filter(|key| *key != invalidated && !served.contains(key))
                .collect();
            assert!(
                lost.is_empty(),
                "the standby lost {} other entries of S",
                lost.len()
            );
            assert!(
                !served.contains(&invalidated),
                "the standby serves the entry whose INVALIDATE the predecessor acknowledged"
            );
            assert_eq!(omitted, 1, "the invalidated entry is omitted");
            assert_eq!(free, writer.0, "its units stay out of the free set");
            assert!(returned > 0, "the first Publish returns its units");
            assert_eq!(
                store.borrow()[..self::prefix() as usize * IO_UNIT],
                prefix[..],
                "the prefix is unchanged"
            );
        },
    );
    assert_eq!(
        manifest(&records),
        before,
        "the manifest survives the takeover"
    );
    let taken = restart_tests::shard_now(&records);
    assert_eq!(
        (taken.owner, taken.standby, taken.attempts),
        (c_host(), None, 5)
    );

    // A landing on data unit 2, at rest or in flight, and on unit 0, each under the reader and under the control.
    for (unit, in_flight, control_arm) in [
        (2, false, false),
        (2, true, false),
        (0, false, false),
        (2, false, true),
        (0, false, true),
    ] {
        let (store, entries, named, _) = tenure_a(count);
        let lost = on_unit(&entries, 2);
        assert!(!lost.is_empty() && lost.len() < entries.len());
        if !in_flight {
            stale_landing(&store, named, &entries, unit);
        }
        let records = shard_store(named, false);
        let mut card = Card::new(c_pair(), &a_holds_c_registered());
        PLANT.with(|plant| plant.set(control_arm.then_some(Plant::AllOrNothing)));
        let served = takeover(
            &records,
            &store,
            (c_host(), &mut card, &stored_c()),
            |storage, volume, control| {
                if in_flight {
                    // A tick runs the device before the volume's poll, so the poll that first submits slot reads leaves
                    // them unexecuted, and the landing reaches the media before any of them reads it.
                    for _ in 0..16 {
                        super::tests::tick(volume, control);
                        if !submitted(control, Operation::Read).is_empty() {
                            break;
                        }
                    }
                    assert!(
                        !submitted(control, Operation::Read).is_empty(),
                        "the reads are in flight"
                    );
                    assert_eq!(
                        control.delivered(Operation::Read),
                        0,
                        "no read has executed"
                    );
                    stale_landing(&store, named, &entries, unit);
                }
                load(volume, control);
                PLANT.with(|plant| plant.set(None));
                assert_eq!(submitted(control, Operation::Write).len(), 0);
                let outcome = volume.metadata_outcome();
                if outcome != MetadataOutcome::Open {
                    return (outcome, Vec::new());
                }
                live(storage, volume);
                (outcome, hits(storage, volume, control, &entries))
            },
        );
        PLANT.with(|plant| plant.set(None));
        let (outcome, served) = served;
        let arm = format!(
            "unit {unit}, in flight {in_flight}, control {control_arm}, outcome {outcome:?}"
        );
        let expected: Vec<[u8; 32]> = match (control_arm, unit) {
            (true, _) => Vec::new(),
            (false, 0) => entries.iter().map(|entry| entry.key).collect(),
            (false, _) => (entries.iter().map(|entry| entry.key))
                .filter(|key| !lost.contains(key))
                .collect(),
        };
        let (mut served, mut expected) = (served, expected);
        served.sort();
        expected.sort();
        if control_arm {
            assert_eq!(
                outcome,
                MetadataOutcome::Unloadable(LoadRefusal::StaleWrite),
                "{arm}: the total-eviction control refuses the whole load"
            );
        }
        assert_eq!(served, expected, "{arm}");
        if !control_arm {
            assert!(!served.is_empty(), "{arm}: the retained set is not empty");
        }
    }
}

/// Tenure A's host is lost behind a lent fill whose header's command left with its last payload command: with the
/// header's segment alone on the volume, with the later segment alone, and with both, the pieces owed or the fill
/// refuted. The standby's warm takeover writes nothing, serves every object of A's checkpoint and finds no object
/// under the fill's key. The wrong form names the record to the takeover by its landed header.
#[test]
fn a_takeover_behind_a_lent_fill_whose_header_left_with_its_last_payload_command_finds_no_object_under_its_key()
 {
    for lent in [
        Lent::Page,
        Lent::Payload,
        Lent::Owed,
        Lent::Refuted,
        Lent::Whole,
        Lent::WholeRefuted,
    ] {
        LENT_AT_LOSS.set(Some(lent));
        WRITE_JOIN.set(if lent.whole() { BUFFER } else { 0 });
        let (store, entries, named, _) = tenure_a(3);
        WRITE_JOIN.set(0);
        LENT_AT_LOSS.set(None);
        let records = shard_store(named, false);
        let mut card = Card::new(c_pair(), &a_holds_c_registered());
        let taken = takeover(
            &records,
            &store,
            (c_host(), &mut card, &stored_c()),
            |storage, volume, control| {
                load(volume, control);
                let outcome = volume.metadata_outcome();
                let writes = submitted(control, Operation::Write).len();
                live(storage, volume);
                let served = hits(storage, volume, control, &entries).len();
                let mut reader = storage.register().unwrap();
                let found = lookup(&mut reader, &key(LENT), 4).map(|_| ());
                (outcome, writes, served, found)
            },
        );
        assert_eq!(
            taken,
            (
                MetadataOutcome::Open,
                0,
                entries.len(),
                Err(LookupError::Missing)
            ),
            "{lent:?}: the load's outcome and writes, the objects served, and the fill's key"
        );
    }
}

/// P6: after a warm takeover reaches `Live`, every fill reservation until the payload is full takes units outside
/// the restored extents, so one owner holds each unit.
#[test]
fn fills_after_a_warm_takeover_never_reserve_a_restored_unit() {
    let (store, entries, named, _) = tenure_a(3);
    let records = shard_store(named, false);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    takeover(
        &records,
        &store,
        (c_host(), &mut card, &stored_c()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            live(storage, volume);
            storage.readiness.opened();
            let held: Vec<(u64, u64)> = entries
                .iter()
                .map(|entry| {
                    let locator = super::ExtentLocator::from_bits(entry.extents[0]);
                    (
                        locator.start_unit(),
                        locator.start_unit() + u64::from(locator.len_units()),
                    )
                })
                .collect();
            let mut reservations = Vec::new();
            loop {
                let mut budget = super::super::super::budget::WorkBudget::new(1 << 20);
                match storage.reserve(Some(0), Some(100), &mut budget) {
                    Ok(reservation) => {
                        let locator = reservation.locator();
                        let (start, end) = (
                            locator.start_unit(),
                            locator.start_unit() + u64::from(locator.len_units()),
                        );
                        assert!(
                            !held.iter().any(|&(s, e)| s < end && start < e),
                            "a fill took a restored unit"
                        );
                        reservations.push(reservation);
                    }
                    Err(
                        ReserveError::PayloadFull
                        | ReserveError::ObjectSlotsFull
                        | ReserveError::CleanReserve,
                    ) => break,
                    Err(other) => panic!("{other:?}"),
                }
                assert!(reservations.len() < 64, "the payload fills");
            }
            assert!(!reservations.is_empty(), "fills open at Live");
            assert_eq!(
                hits(storage, volume, control, &entries).len(),
                entries.len(),
                "S serves beside the fills"
            );
        },
    );
}

/// P9: owner and standby loss leaves the volume active with its manifest, prefix and payload unchanged and no
/// retirement; the function outside the hosts names a new standby and its takeover loads S warm. A successor that
/// crashes after its compare-and-swap and before its preempt leaves the record naming it with no standby, the
/// predecessor's registration holding and the media unchanged; the predecessor's restart refuses `Deposed` with no
/// flip. A later named standby admits the predecessor's registration, whose tenure its write superseded through the
/// crashed successor's, preempts it and loads S warm with the manifest unchanged (SUPERSEDED-TENURE-PREEMPT). No arm
/// writes the device or RESETs.
#[test]
fn owner_and_standby_loss_and_a_successor_crash_before_preempt_keep_the_volume_and_load_warm_later()
{
    let (store, entries, named, writer) = tenure_a(3);
    let records = shard_store(named, true);
    let before = manifest(&records);
    let prefix = store.borrow()[..self::prefix() as usize * IO_UNIT].to_vec();
    // Owner and standby lost: nothing ran on the volume. The function outside the hosts names B.
    designate(&records, Some(b_host()));
    assert_eq!(manifest(&records), before);
    assert_eq!(
        store.borrow()[..self::prefix() as usize * IO_UNIT],
        prefix[..]
    );
    let reservation = a_holds_c_registered();
    reservation
        .borrow_mut()
        .entries
        .push(crate::failover::fresh::tests::registrant(
            b_pair(),
            3,
            false,
        ));
    let mut card = Card::new(b_pair(), &reservation);
    takeover(
        &records,
        &store,
        (b_host(), &mut card, &stored_b()),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(submitted(control, Operation::Write).len(), 0);
            assert_eq!(units(storage), writer);
            live(storage, volume);
            assert_eq!(
                hits(storage, volume, control, &entries).len(),
                entries.len()
            );
        },
    );
    assert_eq!(manifest(&records), before);

    // Successor C crashes after its compare-and-swap, before its preempt.
    let (store, entries, named, writer) = tenure_a(3);
    let records = shard_store(named, true);
    let prefix = store.borrow()[..self::prefix() as usize * IO_UNIT].to_vec();
    let reservation = a_holds_c_registered();
    reservation
        .borrow_mut()
        .entries
        .push(crate::failover::fresh::tests::registrant(
            b_pair(),
            3,
            false,
        ));
    let mut card_c = Card::new(c_pair(), &reservation);
    card_c.stop_at = Some(3);
    fence_owner(&records);
    let refused = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card_c)
        .unwrap_err();
    assert!(matches!(
        refused.check,
        crate::failover::takeover::Check::FirstReport(_)
    ));
    let crashed = restart_tests::shard_now(&records);
    assert_eq!(
        (crashed.owner, crashed.standby, crashed.attempts),
        (c_host(), None, 5)
    );
    assert_eq!(
        manifest(&records),
        before,
        "the manifest survives the crash"
    );
    assert_eq!(
        store.borrow()[..self::prefix() as usize * IO_UNIT],
        prefix[..]
    );
    let mut restarting = restart_tests::Card::new();
    restarting.entries = reservation.borrow().entries.clone();
    let refused = restart_tests::restart()
        .run(
            &mut client(&records),
            &restart_tests::sample(),
            &mut restarting,
        )
        .unwrap_err();
    assert_eq!(
        (refused.check, refused.flip),
        (crate::failover::restart::Check::Deposed, None),
        "the predecessor's restart requests no replacement"
    );
    fence_page_zero(&records);
    let fresh = designate_fresh_host(&records);
    let registered = registrant(fresh.pair(), 4, false);
    reservation.borrow_mut().entries.push(registered);
    let mut card_d = Card::new(fresh.pair(), &reservation);
    takeover(
        &records,
        &store,
        (
            d_host(),
            &mut card_d,
            &restart_tests::Stored(Ok(fresh.clone())),
        ),
        |storage, volume, control| {
            load(volume, control);
            assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
            assert_eq!(submitted(control, Operation::Write).len(), 0);
            assert_eq!(units(storage), writer);
            live(storage, volume);
            assert_eq!(
                hits(storage, volume, control, &entries).len(),
                entries.len()
            );
        },
    );
    assert_eq!(
        card_d.log,
        restart_tests::FULL,
        "the named standby preempts the superseded holder"
    );
    let holders: Vec<_> = reservation
        .borrow()
        .entries
        .iter()
        .filter(|e| e.holder)
        .map(|e| e.pair)
        .collect();
    assert_eq!(holders, [fresh.pair()]);
    assert_eq!(
        manifest(&records),
        before,
        "the takeover keeps the manifest"
    );
    assert_eq!(
        store.borrow()[..self::prefix() as usize * IO_UNIT],
        prefix[..],
        "no RESET, no prefix write"
    );
    assert_eq!(
        units_of(&store),
        entries.len(),
        "every payload unit of S holds its record"
    );
}

/// One second in nanoseconds.
pub(crate) const SECOND: u64 = 1_000_000_000;
/// True time at the cold tenure's monotonic zero, in nanoseconds after `TEST_EARLIEST`.
const START: u64 = 2000 * SECOND;
/// The fill's deadline on the cold tenure's monotonic clock: its tenth whole second.
const EXPIRES: u64 = 10 * SECOND + SECOND / 2;
/// The body of the object the cold tenure publishes under key 5.
const BODY: [u8; 40] = [0x5a; 40];
/// Storage refuses the reservation for key 6 before writing this body.
const OTHER: [u8; 40] = [0xa5; 40];

/// A trusted physical clock on the smeared scale whose every reading holds the true instant `truth`, in nanoseconds
/// after `TEST_EARLIEST`: its earliest bound lies `below` under it and its latest bound `above` over it.
pub(crate) fn wall(truth: u64, (below, above): (u64, u64)) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::with_script();
    let at = TEST_EARLIEST + truth;
    script.trusted(at - below, at + above);
    clock
}

/// The checkpoint the stored record names: one unit at slot 0. No run wrote that unit: the bootstrap writes no
/// checkpoint unit, and the unit is the simulated device's, where a unit never written reads as zero bytes. A warm
/// load from the record therefore reports one failed unit, which fails its header's magic, and restores from the
/// suffix alone.
pub(in crate::storage::volume) fn named() -> NamedCheckpoint {
    NamedCheckpoint {
        slot: 0,
        session: predecessor_session().get(),
        capture: 0,
        units: 1,
    }
}

/// A fill's refusal: its reservation's or its publication's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FillRefused {
    Reserve(crate::storage::FillReserveError),
    Publish(crate::storage::FillPublishError),
}

fn refused_unrecorded(filled: &Result<(), FillRefused>) -> bool {
    *filled
        == Err(FillRefused::Reserve(
            crate::storage::FillReserveError::Bootstrapping,
        ))
}

/// A fill of `k` with `body` and the deadline `expires`, driven to its publication; `Err` names the refusal.
pub(super) fn fill<'s, 'a, D: crate::storage::device::Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut crate::storage::Volume<'s, 'a, TestPlatform, D>,
    control: &SimControl,
    k: &[u8; 32],
    body: &[u8],
    expires: u64,
) -> Result<(), FillRefused> {
    let mut fill = reserved(storage, k, body).map_err(FillRefused::Reserve)?;
    receive_all(&mut fill, volume, control, &payload(k, body), 4096);
    settle(volume, control);
    let published = fill.publish(volume, expires, TRIES, &mut budget());
    for shard in 0..2 {
        storage
            .service_fills(
                crate::index::ShardIndex(shard),
                8,
                &mut WorkBudget::new(1 << 20),
            )
            .unwrap();
    }
    published.map(drop).map_err(FillRefused::Publish)
}

/// The error a lookup of `held` on `storage` ends in, `None` for a hit and for a refused reader registration, then
/// the outcome of a fill of `filled` with `body` and no deadline, driven to its publication on `volume`.
pub(crate) fn fill_beside<'s, 'a, D: crate::storage::device::Disk>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut crate::storage::Volume<'s, 'a, TestPlatform, D>,
    control: &SimControl,
    held: &[u8; 32],
    (filled, body): (&[u8; 32], &[u8]),
) -> (Option<LookupError>, Result<(), FillRefused>) {
    let looked = storage
        .register()
        .ok()
        .and_then(|mut reader| lookup(&mut reader, held, 4).err());
    let filled = fill(storage, volume, control, filled, body, u64::MAX);
    (looked, filled)
}

fn unrecorded_fill<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Successor<'s, '_>,
    control: &SimControl,
) -> Option<LookupError> {
    let (looked, refused) = fill_beside(storage, volume, control, &key(5), (&key(6), &OTHER));
    assert!(
        matches!(looked, Some(LookupError::Missing | LookupError::Expired)),
        "premise: key 5's lookup ends Expired or Missing in the first restart's tenure, {looked:?}"
    );
    assert!(
        refused_unrecorded(&refused),
        "premise: with no suffix open the fill of key 6 is refused at its reservation, {refused:?}"
    );
    looked
}

/// The judgment after the second restart, whose load ended `Open`: the load restored key 5 alive, and at `Live` its
/// read delivers the object's exact bytes.
fn serves_exact_bytes<'s>(
    storage: &'s Storage<TestPlatform>,
    volume: &mut Successor<'s, '_>,
    control: &SimControl,
) {
    let mut reader = storage.register().unwrap();
    let lease =
        lookup(&mut reader, &key(5), 4).expect("the second restart's load restores key 5 alive");
    let delivered = read_back(volume, control, &lease);
    assert_eq!(
        (delivered.status, delivered.bytes),
        (ReadStatus::Complete, payload(&key(5), &BODY)),
        "key 5 delivers the object's exact bytes at Live after the second restart's load restored it alive"
    );
}

/// The cold tenure: it publishes key 5 with its deadline and every record lands. Returns the store double of its
/// record and the media.
/// The third tuple element is key 5's persisted portable deadline in nanoseconds after `TEST_EARLIEST`, the origin
/// of [`wall`]'s `truth`.
pub(crate) fn cold_tenure() -> (Shared, Media, u64) {
    let storage = storage(1);
    storage.platform.ticks(&[Some(1)]);
    let buffers = arena_with(4, 9);
    let store = media(MEDIA);
    let authority =
        crate::storage::ServingAuthority::fixture_under(predecessor_session()).laid_out(layout());
    let (disk, control) = crate::storage::device::sim::sim_attached(
        config_for(7),
        std::rc::Rc::clone(&store),
        facts(BUFFER),
    );
    let mut volume = crate::storage::Volume::attach(
        &storage,
        &buffers,
        disk,
        wall(START + 1, (0, 0)),
        authority,
        DEPTH,
        TICK,
        &mut EngineBudget::new(1 << 25),
    )
    .map_err(|(error, _)| error)
    .expect("attach");
    bootstrap(&mut volume, &control);
    let mut dev = Device { volume, control };
    let session = predecessor_session().get();
    let own = Suffix {
        session,
        start: 0,
        certified: 0,
        end: 8,
    };
    let open = (SUFFIX_LIMITS, &layout());
    let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
    assert_eq!(opened, Ok(true), "the cold tenure's suffix opens");
    fill(
        &storage,
        &mut dev.volume,
        &dev.control,
        &key(5),
        &BODY,
        EXPIRES,
    )
    .expect("the cold tenure publishes key 5");
    let mut rested = false;
    for _ in 0..256 {
        if storage.with_suffix(|log| log.idle()).unwrap_or(false)
            && dev.volume.metadata.delta.is_none()
        {
            rested = true;
            break;
        }
        tick(&mut dev.volume, &dev.control);
    }
    assert!(rested, "every record of the cold tenure lands");
    assert_eq!(dev.volume.metadata_outcome(), MetadataOutcome::Open);
    let recorded = {
        let live = storage.live_pool().unwrap();
        let capture = live.capture_membership_guard().unwrap();
        capture.suffix.recorded()
    };
    let predecessor = Suffix {
        session,
        start: 0,
        certified: recorded.certified,
        end: recorded.end,
    };
    let mut reader = storage.register().unwrap();
    let lease = lookup(&mut reader, &key(5), 4).expect("the cold tenure serves key 5");
    // `wall` adds `TEST_EARLIEST` to its `truth`. Subtracting that offset expresses the deadline on that scale.
    let deadline = pair_of(&storage, lease)
        .deadline_ns
        .checked_sub(TEST_EARLIEST)
        .expect("key 5's slot holds a portable pair");
    let media = dev.control.shared_media();
    let records = shard_store_with(named(), true, 4, (0, &[predecessor]));
    (records, media, deadline)
}

/// The owner restarts on its own record under the physical clock `clock`, its monotonic clock reading `mono`, and
/// loads warm. After a load that ends `Open` it reaches Live and runs `body`; any other load's outcome is the
/// error, and that tenure writes nothing.
fn restarted<R>(
    records: &Shared,
    store: &Media,
    clock: (Box<dyn PhysicalClock>, u64),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> Result<R, MetadataOutcome> {
    let device = sim_attached(config_for(7), Rc::clone(store), facts(BUFFER));
    restarted_over(records, device, clock, body)
}

pub(super) fn restarted_over<R>(
    records: &Shared,
    device: (SimDisk, SimControl),
    clock: (Box<dyn PhysicalClock>, u64),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> Result<R, MetadataOutcome> {
    opened_on(Opening::Restart, storage(1), records, device, clock, body)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::storage::volume) enum Opening {
    Restart,
    Takeover,
}

pub(in crate::storage::volume) fn opened_on<R>(
    opening: Opening,
    storage: Storage<TestPlatform>,
    records: &Shared,
    device: (SimDisk, SimControl),
    (clock, mono): (Box<dyn PhysicalClock>, u64),
    body: impl for<'s> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, '_>, &SimControl) -> R,
) -> Result<R, MetadataOutcome> {
    let named = restart_tests::shard_now(records).checkpoint.is_some();
    let bounds = gate_fixture::bounds_of(gate_fixture::limits());
    let (warm, own, (authority, fencing)) = match opening {
        Opening::Restart => {
            let mut card = restart_tests::Card::new();
            let taken = restart_tests::restart()
                .run(&mut client(records), &restart_tests::sample(), &mut card)
                .unwrap_or_else(|refused| panic!("the restart: {:?}", refused.check));
            let (warm, own) = (taken.warm().is_some(), taken.fenced().own());
            let restarted =
                crate::storage::ServingAuthority::restarted(bounds, Box::new(ZeroClock), taken);
            (warm, own, restarted)
        }
        Opening::Takeover => {
            let mut card = Card::new(c_pair(), &a_holds_c_registered());
            fence_owner(records);
            let taken = takeover_of(records, c_host())
                .run(&mut client(records), &stored_c(), &mut card)
                .expect("the takeover");
            let (warm, own) = (taken.warm().is_some(), taken.fenced().own());
            let restarted =
                crate::storage::ServingAuthority::restarted(bounds, Box::new(ZeroClock), taken);
            (warm, own, restarted)
        }
    };
    assert_eq!(
        warm, named,
        "the load is warm where the record names a checkpoint"
    );
    assert!(fencing.coverage().is_some(), "every page is fenced");
    storage.platform.ticks(&[Some(mono)]);
    let buffers = gate_fixture::arena_with(4, 9);
    let (mut volume, control, _) =
        attach_successor_over(&storage, &buffers, device, (authority, own), (clock, TICK));
    crate::storage::volume::helpers::PARK.with(|park| park.set(true));
    load(&mut volume, &control);
    let result = match volume.metadata_outcome() {
        MetadataOutcome::Open => {
            match named {
                true => replayed(&storage, &mut volume),
                false => assert_eq!(
                    volume.begin_replay(storage.feed_contract(), 0),
                    Ok(crate::storage::Readiness::Live)
                ),
            }
            Ok(body(&storage, &mut volume, &control))
        }
        other => Err(other),
    };
    crate::storage::volume::helpers::PARK.with(|park| park.set(false));
    result
}

/// A cold tenure publishes key 5 with a deadline ten seconds ahead and every record lands; the owner then restarts
/// twice on its own record, both times before that deadline, with no fault and under trusted clocks of zero width.
/// The first load has 0.6 s of the object's life left at a sample 0.1 s into a monotonic second, so the rounded local
/// deadline falls in the same second as the sample, so the load treats the pair as expired. The second load has
/// 0.5 s left at a sample 0.8 s into a second and reads the same pair alive. It restores key 5, which serves the
/// object's exact bytes at `Live`: an entry that one load reads expired and a later load reads alive keeps its units
/// through the tenure between them.
#[test]
fn an_entry_an_earlier_load_reads_expired_serves_its_exact_bytes_when_a_later_load_restores_it() {
    let (records, store, deadline) = cold_tenure();

    // The first restart: 0.6 s of life left, 0.1 s into a monotonic second. The load reads the pair expired.
    let first = (
        wall(deadline - 6 * SECOND / 10, (0, 0)),
        100 * SECOND + SECOND / 10,
    );
    let looked = restarted(&records, &store, first, unrecorded_fill)
        .expect("premise: the first restart's warm load ends Open");

    // The second restart: 0.5 s of life left, 0.8 s into a monotonic second.
    let second = (
        wall(deadline - 5 * SECOND / 10, (0, 0)),
        200 * SECOND + 8 * SECOND / 10,
    );
    let loaded = restarted(&records, &store, second, serves_exact_bytes);
    assert_eq!(loaded, Ok(()), "the second restart's warm load ends Open");
    assert_eq!(
        looked,
        Some(LookupError::Expired),
        "the first restart's load kept key 5 as an entry that reads expired"
    );
}

/// The same two restarts with the first load's monotonic sample past `u32::MAX` whole seconds, where no 32-bit second
/// names the sample. That load reads the pair expired, has no second to give its entry and refuses `Unrestorable`, so
/// its tenure writes nothing; the second load restores key 5, which serves the object's exact bytes at `Live`.
#[test]
fn an_entry_read_expired_at_a_sample_past_32_bits_of_seconds_serves_its_exact_bytes_when_a_later_load_restores_it()
 {
    let (records, store, deadline) = cold_tenure();

    // The first restart: 0.6 s of life left, 0.1 s into a monotonic second that 32 bits cannot name. The load reads
    // the pair expired and keeps its entry, which has no local second to take, so the load refuses.
    let past = (u64::from(u32::MAX) + 100) * SECOND + SECOND / 10;
    let first = (wall(deadline - 6 * SECOND / 10, (0, 0)), past);
    let loaded = restarted(&records, &store, first, |_, _, _| ());
    assert_eq!(
        loaded,
        Err(MetadataOutcome::Unloadable(LoadRefusal::Unrestorable)),
        "the first restart's warm load refuses"
    );

    // The second restart: 0.5 s of life left, 0.8 s into a monotonic second.
    let second = (
        wall(deadline - 5 * SECOND / 10, (0, 0)),
        200 * SECOND + 8 * SECOND / 10,
    );
    let loaded = restarted(&records, &store, second, serves_exact_bytes);
    assert_eq!(loaded, Ok(()), "the second restart's warm load ends Open");
}

/// The same two restarts with the first load reading the pair expired through its reading's width alone: 2 ms of the
/// object's life are left and the reading's latest bound lies 0.5 ms past the deadline, while the whole-second
/// rounding at that sample would keep the pair. The second load has 1 ms left under a reading of zero width, reads
/// the pair alive and restores key 5, which serves the object's exact bytes at `Live`.
#[test]
fn an_entry_read_expired_under_a_reading_whose_width_reaches_past_its_deadline_serves_its_exact_bytes_when_a_later_load_restores_it()
 {
    const MILLI: u64 = SECOND / 1000;
    let (records, store, deadline) = cold_tenure();

    // The first restart: 2 ms of life left, under a reading 3.5 ms wide whose latest bound lies 0.5 ms past the
    // deadline. Its monotonic sample lies 0.5 ms before a whole second, so the rounding alone would keep a
    // pair with 2 ms left.
    let wide = wall(deadline - 2 * MILLI, (MILLI, 5 * MILLI / 2));
    let first = (wide, 101 * SECOND - MILLI / 2);
    let looked = restarted(&records, &store, first, unrecorded_fill)
        .expect("premise: the first restart's warm load ends Open");

    // The second restart: 1 ms of life left, under a reading of zero width, 0.5 ms before a whole second.
    let second = (wall(deadline - MILLI, (0, 0)), 201 * SECOND - MILLI / 2);
    let loaded = restarted(&records, &store, second, serves_exact_bytes);
    assert_eq!(loaded, Ok(()), "the second restart's warm load ends Open");
    assert_eq!(
        looked,
        Some(LookupError::Expired),
        "the first restart's load kept key 5 as an entry that reads expired"
    );
}

/// Runs `body` at the transfer target C, `Live` on `media`: the owner A transfers the shard to its standby C over
/// the record its own bump committed, where `named` is the checkpoint the record names; C's restart takes the
/// lineage arm, preempts A's key, passes Report #2 and fences every coverage page, then attaches and loads warm to
/// `Live`.
fn at_the_live_transfer_target<R>(
    media: &Media,
    named: NamedCheckpoint,
    body: impl for<'s, 'a> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, 'a>, &SimControl) -> R,
) -> R {
    at_a_live_transfer_target(storage(1), media, named, body)
}

/// [`at_the_live_transfer_target`] whose target attaches `storage`.
fn at_a_live_transfer_target<R>(
    storage: Storage<TestPlatform>,
    media: &Media,
    named: NamedCheckpoint,
    body: impl for<'s, 'a> FnOnce(&'s Storage<TestPlatform>, &mut Successor<'s, 'a>, &SimControl) -> R,
) -> R {
    use crate::failover::reconcile::StandbyGate;
    use crate::storage::Session;
    use crate::storage::store::{Key, Outgoing};
    let records = shard_store(named, false);
    let mut owner = client(&records);
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let session = Session::activate(owner.bump(&read).unwrap()).unwrap();
    let read = owner.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    owner
        .transfer(
            &StandbyGate::qualified(),
            &read,
            &Outgoing::of(&session),
            c_host(),
        )
        .expect("the transfer commits");
    let mut card = restart_tests::Card::new();
    card.entries = vec![restart_tests::holder(restart_tests::own(), 1)];
    let restarted = restart_tests::restart_of(
        shard(),
        crate::failover::takeover::tests::holder_of(c_host()),
    )
    .run(&mut client(&records), &stored_c(), &mut card)
    .expect("C's restart reaches its fencing boundary");
    assert!(restarted.lineage(), "C's restart took the lineage arm");
    assert_eq!(card.preempted, [restart_tests::own().key]);
    let bounds = super::super::gate_fixture::bounds_of(super::super::gate_fixture::limits());
    let (authority, fencing) =
        crate::storage::ServingAuthority::restarted(bounds, Box::new(ZeroClock), restarted);
    assert!(fencing.coverage().is_some(), "every page is fenced");
    let buffers = super::super::gate_fixture::arena_with(4, 9);
    let (mut volume, control, _) = attach_successor(&storage, &buffers, media, authority, c_pair());
    PARK.with(|park| park.set(true));
    load(&mut volume, &control);
    live(&storage, &mut volume);
    let out = body(&storage, &mut volume, &control);
    PARK.with(|park| park.set(false));
    out
}

/// A write of the outgoing owner A that lands after the transfer target's fencing boundary. A transfers the shard to
/// its standby C over the record its own bump committed; C's restart takes the lineage arm, preempts A's key, passes
/// Report #2 and fences every coverage page, then attaches and loads warm to `Live`. Only then does A's held write
/// land on C's media: the payload unit of one retained object takes the checked bytes A wrote for another object.
/// The landed object's read runs and its header check refuses the unit before any byte is delivered, and every other
/// retained object serves its own bytes.
#[test]
fn a_predecessor_write_landing_after_the_transfer_target_s_fence_reads_as_a_miss() {
    let count = 50;
    let (store, entries, named, _) = tenure_a(count);
    at_the_live_transfer_target(&store, named, |storage, volume, control| {
        let (landed, source) = (&entries[3], &entries[11]);
        let (to, from) = (payload_unit(landed) as usize, payload_unit(source) as usize);
        let stale = store.borrow()[from * IO_UNIT..(from + 1) * IO_UNIT].to_vec();
        assert_ne!(
            store.borrow()[to * IO_UNIT..(to + 1) * IO_UNIT],
            stale[..],
            "the landing changes the unit"
        );
        store.borrow_mut()[to * IO_UNIT..(to + 1) * IO_UNIT].copy_from_slice(&stale);
        let mut reader = storage.register().unwrap();
        let n_of = |entry: &CaptureEntry| (1..=u8::MAX).find(|&n| key(n) == entry.key).unwrap();
        let own_bytes = |n: u8| [&key(n)[..4], &[n; 40][..]].concat();
        let mut landed_status = None;
        for entry in &entries {
            let n = n_of(entry);
            let lease = match lookup(&mut reader, &entry.key, 4) {
                Ok(lease) => lease,
                Err(LookupError::Missing) if entry.key == landed.key => continue,
                Err(other) => panic!("{n}: {other:?}"),
            };
            let delivered = read_back(volume, control, &lease);
            if entry.key == landed.key {
                // The landed object is one unit, so its header check runs before any byte is delivered.
                landed_status = Some(delivered.status);
                assert!(
                    delivered.bytes.is_empty(),
                    "no byte of the landed unit surfaces: {:?}",
                    delivered.bytes
                );
            } else {
                assert_eq!(delivered.status, ReadStatus::Complete, "{n}");
                assert_eq!(delivered.bytes, own_bytes(n), "{n}: its own bytes");
            }
        }
        assert!(
            matches!(landed_status, Some(ReadStatus::HeaderMismatch(_))),
            "the landed object was read and its header check refused the other object's unit: {landed_status:?}"
        );
    });
}

/// When the held write of [`a_write_the_owner_issued_before_its_withdrawal`] lands at the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lands {
    /// While the target holds the unit free, before the target's own fill takes it.
    OnAFreeUnit,
    /// After the target's own fill took the unit and published its object there.
    OverTheTargetsFill,
    /// Never: the target's fill attempt lands a second time in its place, the sibling with no foreign write.
    OwnAgain,
}

/// The object of the target's own fill, which no object of A names.
const TARGETS: u8 = 60;
/// The object A replaced with a write it never acknowledged.
const REPLACED: u8 = 3;

/// What object `n` of A's cut delivers: four metadata bytes of its key, then forty bytes of `n`.
fn of_the_cut(n: u8) -> Vec<u8> {
    [&key(n)[..4], &[n; 40][..]].concat()
}

/// A's tenure with a write the device holds: A publishes twelve objects and captures them, then issues the
/// one-unit write of a replacement of [`REPLACED`], which no record of the certified cut names and which A's
/// device records as an attempt. On A's media the unit keeps the bytes it held before A issued the write. With
/// `beside`, A holds a one-unit reservation of that object, never published, while it issues the write, so the
/// write names the unit above the reservation's and no record names either unit.
/// Returns the tenure, the unit's address and the recorded attempt.
fn a_tenure_with_a_held_write(
    beside: Option<u8>,
) -> (TenureA, u32, super::super::super::device::sim::Attempt) {
    let replacement = [&key(REPLACED)[..4], &[0xee; 40][..]].concat();
    let (a, replacement) = tenure_on(
        media(MEDIA),
        shard(),
        predecessor_session(),
        12,
        of_the_cut,
        Some((REPLACED, replacement, beside)),
        None,
    );
    let unit = replacement_unit(&replacement.expect("the replacement's record"));
    let at = unit as usize * IO_UNIT;
    let held = (a.attempts.iter())
        .rfind(|attempt| attempt.covers(u64::from(unit)))
        .expect("A's device recorded the replacement's write")
        .clone();
    assert_eq!(
        (held.start, held.bytes.len()),
        (at as u64, IO_UNIT),
        "the held attempt is the one unit of the replacement"
    );
    // The device holds the write: the unit keeps the bytes it held before A issued it.
    a.media.borrow_mut()[at..at + IO_UNIT].fill(0);
    (a, unit, held)
}

/// Reads every object of A's cut at the target and returns each read that failed its rule: an object delivers
/// the bytes of the cut whole.
fn reads_of_the_cut<'s>(
    a: &TenureA,
    reader: &mut Registration<'s, TestPlatform>,
    (volume, control): (&mut Successor<'s, '_>, &SimControl),
) -> Vec<String> {
    let mut failures = Vec::new();
    for entry in &a.entries {
        let n = (1..=u8::MAX).find(|&n| key(n) == entry.key).unwrap();
        match lookup(reader, &entry.key, 4) {
            Ok(lease) => {
                let delivered = read_back(volume, control, &lease);
                if (delivered.status, &delivered.bytes) != (ReadStatus::Complete, &of_the_cut(n)) {
                    failures.push(format!(
                        "object {n} of the cut read {:?} with {:?}",
                        delivered.status, delivered.bytes
                    ));
                }
            }
            Err(other) => failures.push(format!("object {n} of the cut: {other:?}")),
        }
    }
    failures
}

/// A write the outgoing owner A issued before its withdrawal that the device holds and lands after the target's
/// fencing boundary: A publishes twelve objects and captures them, then issues the write of a replacement of
/// one object, which no record of the certified cut names. The write is held: the unit keeps its earlier bytes
/// through the transfer. C's restart takes the lineage arm, preempts A's key, fences coverage and loads warm to
/// `Live`, opens its suffix and publishes an object of its own, whose fill takes the unit A's write names. A's
/// recorded attempt then lands at its own address as `lands` says. Returns each read that failed its rule: a
/// retained object delivers its own bytes, the replaced object the bytes of the cut and never the replacement's,
/// and the target's object its own bytes, or, once A's write lies over it, no byte and a header refusal.
fn a_write_the_owner_issued_before_its_withdrawal(lands: Lands) -> Vec<String> {
    let (a, unit, held) = a_tenure_with_a_held_write(None);
    let media = a.media.clone();
    at_the_live_transfer_target(&media, a.named, |storage, volume, control| {
        if lands == Lands::OnAFreeUnit {
            held.land(&media);
        }
        let own = Suffix {
            session: volume.authority.session().get(),
            start: 0,
            certified: 0,
            end: 8,
        };
        let open = (SUFFIX_LIMITS, &layout());
        let opened = storage.with_suffix(|log| log.open((Crc32c::detect(), shard()), open, own, 0));
        assert_eq!(opened, Ok(true), "the target's suffix opens");
        control.record_attempts();
        fill(
            storage,
            volume,
            control,
            &key(TARGETS),
            &[TARGETS; 40],
            u64::MAX,
        )
        .expect("the target publishes its own object");
        let own_attempt = (control.attempts().into_iter())
            .find(|attempt| attempt.covers(u64::from(unit)))
            .expect("premise: the target's fill takes the unit A's held write names");
        assert_ne!(own_attempt.bytes, held.bytes);
        match lands {
            Lands::OnAFreeUnit => {}
            Lands::OverTheTargetsFill => held.land(&media),
            Lands::OwnAgain => own_attempt.land(&media),
        }
        let mut reader = storage.register().unwrap();
        let mut failures = reads_of_the_cut(&a, &mut reader, (&mut *volume, control));
        let lease = lookup(&mut reader, &key(TARGETS), 4).expect("the target's object is indexed");
        let delivered = read_back(volume, control, &lease);
        let covered = lands == Lands::OverTheTargetsFill;
        let refused = matches!(delivered.status, ReadStatus::HeaderMismatch(_));
        let own_bytes = [&key(TARGETS)[..4], &[TARGETS; 40][..]].concat();
        let ruled = match covered {
            true => refused && delivered.bytes.is_empty(),
            false => delivered.status == ReadStatus::Complete && delivered.bytes == own_bytes,
        };
        if !ruled {
            failures.push(format!(
                "the target's object read {:?} with {:?}",
                delivered.status, delivered.bytes
            ));
        }
        failures
    })
}

/// `NoPredecessorEffectAfterFB` for the transfer target, for a write the predecessor issued before its withdrawal
/// that the device holds and lands after the target's fencing boundary: the write lands at its own address as A's device recorded it. Landing on a
/// unit the target holds free, it changes nothing the target serves, and the target's later fill of that unit
/// serves its own bytes. Landing over the target's published fill, it makes that object's read refuse at the
/// header check before any byte is delivered, and every object of the cut keeps its own bytes: the replacement A
/// never acknowledged is served under no key. The sibling that lands the target's own attempt again serves it.
#[test]
fn a_write_the_owner_issued_before_its_withdrawal_lands_after_the_target_s_fence_as_a_miss_or_no_change()
 {
    for lands in [
        Lands::OnAFreeUnit,
        Lands::OverTheTargetsFill,
        Lands::OwnAgain,
    ] {
        let failures = a_write_the_owner_issued_before_its_withdrawal(lands);
        assert!(failures.is_empty(), "{lands:?}: {failures:#?}");
    }
}

/// The object of the target's fill of several units, which no object of A names.
const WIDE: u8 = 61;

/// The object of the reservation A holds beside its held write and never publishes.
const BESIDE: u8 = 62;

/// The held write of [`a_write_the_owner_issued_before_its_withdrawal`], landing on a later unit of an extent the
/// target's fill of several units reused. A publishes twelve objects, captures them and issues the one-unit write of
/// a replacement, which no record of the certified cut names; A's device records its writes from its bootstrap on,
/// so the replacement's write is a recorded attempt, and the unit keeps its earlier bytes through the transfer. A
/// holds a one-unit reservation, which it never publishes, while it issues that write, so the write names the unit
/// above the reservation's, and no record names either unit: the target's load restores all twelve objects of the
/// cut and holds both units free. The target loads warm to `Live`. The fixture's `record_changes` then opens its
/// suffix log, with no suffix recorded in the store and no admission of bounds asked, as the standing history's
/// opening does, and the target publishes an object of three units, whose extent starts on the reservation's unit
/// and takes the unit A's write names as its second. With
/// `late`, A's recorded attempt then lands at its own address; without, the target's own attempt lands there a
/// second time. Returns each read that failed its rule: every object of the cut delivers its own bytes, the replaced
/// object the bytes of the cut; the target's object delivers its own bytes whole, or, once A's write lies on its
/// second unit, no byte: the object's first chunk reaches into that unit, and the read ends at that chunk's
/// checksum.
fn a_held_write_on_a_later_unit_of_the_target_s_extent(late: bool) -> Vec<String> {
    let (a, unit, held) = a_tenure_with_a_held_write(Some(BESIDE));
    let at = unit as usize * IO_UNIT;
    let media = a.media.clone();
    let wide = storage_changed(|config| config.body_cap = 3 * IO_UNIT);
    at_a_live_transfer_target(wide, &media, a.named, |storage, volume, control| {
        assert_eq!(
            volume.recovery_report().warm.omitted,
            0,
            "premise: the target's load restores every object of the cut"
        );
        let session = volume.authority.session().get();
        super::suffix_sim_tests::record_changes(storage, session, &layout());
        control.record_attempts();
        let body = vec![WIDE; 2 * IO_UNIT];
        fill(storage, volume, control, &key(WIDE), &body, u64::MAX)
            .expect("the target publishes its own object");
        let mut reader = storage.register().unwrap();
        let lease = lookup(&mut reader, &key(WIDE), 4).expect("the target's object is indexed");
        let locator = storage.live_pool().unwrap().records()[lease.id().slot_index()].locator();
        assert_eq!(
            (prefix() + locator.start_unit() + 1, locator.len_units()),
            (u64::from(unit), 3),
            "premise: the target's extent of three units takes the unit A's held write names as its second"
        );
        let own_attempt = (control.attempts().into_iter())
            .find(|attempt| attempt.covers(u64::from(unit)))
            .expect("premise: the target's device recorded its write of that unit");
        let landed = if late { &held } else { &own_attempt };
        let before = media.borrow()[at..at + IO_UNIT].to_vec();
        landed.land(&media);
        assert_eq!(
            media.borrow()[at..at + IO_UNIT] != before[..],
            late,
            "premise: A's attempt changes the unit and the target's own leaves it"
        );
        let mut failures = reads_of_the_cut(&a, &mut reader, (&mut *volume, control));
        let delivered = read_back(volume, control, &lease);
        let own_bytes = [&key(WIDE)[..4], &body[..]].concat();
        let expected = match late {
            true => (ReadStatus::ChunkMismatch { index: 0 }, &[][..]),
            false => (ReadStatus::Complete, &own_bytes[..]),
        };
        if (delivered.status, &delivered.bytes[..]) != expected {
            failures.push(format!(
                "the target's object read {:?} with {} bytes, of which the first {} are its own",
                delivered.status,
                delivered.bytes.len(),
                (delivered.bytes.iter().zip(&own_bytes))
                    .take_while(|(read, own)| read == own)
                    .count()
            ));
        }
        failures
    })
}

/// `NoPredecessorEffectAfterFB` for the transfer target, for a held write of the predecessor that lands on a unit
/// other than the first of an extent the target's fill of several units reused: the header on the extent's first
/// unit still checks, the checksum of the object's first chunk, which reaches into the landed unit, does not, and
/// the read ends there with no byte handed off, so no byte of the late write is exposed, and every object of the cut
/// keeps its own bytes. The sibling that lands the target's own attempt again serves the object whole.
#[test]
fn a_write_the_owner_issued_before_its_withdrawal_lands_on_a_later_unit_of_the_target_s_extent_and_no_byte_of_it_is_read()
 {
    for late in [true, false] {
        let failures = a_held_write_on_a_later_unit_of_the_target_s_extent(late);
        assert!(failures.is_empty(), "late {late}: {failures:#?}");
    }
}

/// A panic inside `inline` leaves the inline-recovery flag at its value before the call, false here, and a flag that
/// was already set stays set after a normal return.
#[test]
fn the_warm_bootstrap_restores_the_inline_flag_on_unwind() {
    let flag = || crate::storage::INLINE_RECOVERY.with(std::cell::Cell::get);
    let before = crate::storage::INLINE_RECOVERY.with(|cell| cell.replace(false));
    assert!(inline(flag), "the body runs with the flag set");
    assert!(!flag(), "a normal return restores the cleared flag");
    let inside = std::cell::Cell::new(false);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        inline(|| {
            inside.set(flag());
            panic!("a bootstrap tick panics")
        })
    }));
    assert!(unwound.is_err());
    assert!(inside.get(), "the panicking body ran with the flag set");
    assert!(!flag());
    crate::storage::INLINE_RECOVERY.with(|cell| cell.set(true));
    assert!(inline(flag));
    assert!(flag());
    crate::storage::INLINE_RECOVERY.with(|cell| cell.set(before));
}

/// After a warm tenure takes a generation-1 session ahead of the thread's fixture sequence, the next fixture session
/// is strictly above it; a session at a later generation leaves the sequence where it stood.
#[test]
fn a_fixture_attach_after_a_warm_tenure_takes_a_higher_session() {
    let _restarted = crate::storage::restart_sessions();
    let first = crate::storage::next_session().get();
    let warm = session_at(1, 3);
    assert!(crate::storage::upcoming_session() <= warm.get());
    warm.continue_fixture_sequence();
    let cold = crate::storage::next_session().get();
    assert!(
        first < warm.get() && warm.get() < cold,
        "{first} {warm:?} {cold}"
    );
    let upcoming = crate::storage::upcoming_session();
    session_at(2, 0).continue_fixture_sequence();
    session_at(1, 1).continue_fixture_sequence();
    assert_eq!(crate::storage::upcoming_session(), upcoming);
    let jump = session_at(1, 1 << 20);
    jump.continue_fixture_sequence();
    assert!(crate::storage::upcoming_session() > jump.get());
    session_at(1, crate::failover::records::ATTEMPTS_MAX - 1).continue_fixture_sequence();
}

/// `warm_device` continues the calling thread's fixture sequence above a session 4096 attempts ahead of it and draws
/// no fixture session on the way, so an attach costs the same however far ahead its session lies. The record names no
/// checkpoint, so `warm_device` returns `None` once the sequence has moved.
#[test]
fn warm_device_continues_the_fixture_sequence_without_drawing_a_session() {
    let _restarted = crate::storage::restart_sessions();
    let storage = storage(1);
    let buffers = arena_with(4, 9);
    let store = media(MEDIA);
    let record = crate::storage::store_tests::record();
    let far = session_at(1, 1 << 12);
    let ahead = far.get();
    assert!(crate::storage::upcoming_session() < ahead);
    let drawn = crate::storage::Session::fixture_draws();
    let attached = warm_device(
        &storage,
        &buffers,
        &store,
        (&record, layout(), far),
        None,
        None,
    );
    assert!(attached.is_none(), "the record names no checkpoint");
    assert_eq!(
        crate::storage::Session::fixture_draws(),
        drawn,
        "the warm attach drew a fixture session"
    );
    assert!(crate::storage::upcoming_session() > ahead);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Issued {
    Reservation(super::super::super::device::ReservationCommand),
    Medium(Operation, u64, u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Gated {
    fenced: bool,
    machine_token: bool,
    serving_token: bool,
    report_pending: bool,
}

#[test]
fn a_warm_bootstrap_behind_a_reserving_driver_issues_one_reservation_report_and_medium_reads_alone()
{
    use super::super::super::device::ReservationCommand;
    use super::super::super::device::sim::Captured;
    use crate::failover::records::{ACTIVATION_UNIT, FIRST_SLOT_UNIT};
    let (store, _, named, _) = tenure_a(50);
    let records = shard_store(named, false);
    let mut card = Card::new(c_pair(), &a_holds_c_registered());
    fence_owner(&records);
    let taken = takeover_of(&records, c_host())
        .run(&mut client(&records), &stored_c(), &mut card)
        .expect("the takeover");
    let own = taken.fenced().own();
    let bounds = gate_fixture::bounds_of(gate_fixture::limits());
    let (authority, _fencing) =
        crate::storage::ServingAuthority::restarted(bounds, Box::new(ZeroClock), taken);
    let storage = storage(1);
    let buffers = super::super::super::volume_fixture::pools_maintained(
        super::super::super::test_platform::TestPlatform::heap(4096),
        (4, super::super::super::volume_fixture::BUFFER),
        (9, super::super::super::volume_fixture::BUFFER),
        (8, 4096),
        2,
    );
    let activation = ACTIVATION_UNIT as usize * IO_UNIT..FIRST_SLOT_UNIT as usize * IO_UNIT;
    store.borrow_mut()[activation.clone()].fill(0xA7);
    let before = store.borrow().clone();
    let (mut volume, control, registry) =
        attach_successor(&storage, &buffers, &store, authority, own);
    let medium = |control: &SimControl| -> Vec<Issued> {
        let capture = control.capture();
        assert!(!capture.overflow, "the capture holds every medium command");
        let issued: Vec<Issued> = (capture.events.iter())
            .filter_map(|event| match event {
                Captured::Submitted {
                    operation, device, ..
                } => Some(Issued::Medium(
                    *operation,
                    device.start(),
                    device.byte_len(),
                )),
                Captured::Delivered { .. } => None,
            })
            .collect();
        assert_eq!(capture.accepted, issued.len() as u64);
        issued
    };
    let gated = |volume: &Successor<'_, '_>| Gated {
        fenced: volume.metadata.fenced.is_some(),
        machine_token: volume.authority.machine.token().is_some(),
        serving_token: volume.serving_token().is_some(),
        report_pending: volume.authority.report.is_some(),
    };
    PARK.with(|park| park.set(true));
    let mut issued: Vec<Issued> = Vec::new();
    let (mut reserved, mut read) = (0, 0);
    let (mut at_submit, mut at_completion) = (None, None);
    let attached = gated(&volume);
    for _ in 0..128 {
        if !volume.readiness().initializing() {
            break;
        }
        let pending = volume.authority.report.is_some();
        super::tests::tick(&mut volume, &control);
        let share = gate_fixture::limits().commands();
        let reporting = u32::from(volume.authority.report.is_some());
        assert!(
            volume.table_report().free_slots + reporting >= share,
            "the warm reads leave the reservation share's {share} slots free: {:?}",
            volume.table_report()
        );
        let log = registry.borrow().log.clone();
        let reads = medium(&control);
        assert!(
            log.len() == reserved || reads.len() == read,
            "a tick issues reservation commands or medium commands, so the ticks give the order"
        );
        if log.len() > reserved {
            at_submit = Some(gated(&volume));
        }
        if pending && volume.authority.report.is_none() {
            at_completion = Some(gated(&volume));
        }
        issued.extend(log[reserved..].iter().copied().map(Issued::Reservation));
        issued.extend(reads[read..].iter().copied());
        (reserved, read) = (log.len(), reads.len());
    }
    PARK.with(|park| park.set(false));
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Open);
    assert_eq!(
        volume.recovery_report().warm_reads_peak,
        3,
        "the eight maintenance buffers carry the slot's three reads at once"
    );
    let unit = IO_UNIT as u32;
    let reads = [0, IO_UNIT as u64, 36_864, 40_960, 45_056]
        .map(|start| Issued::Medium(Operation::Read, start, unit));
    assert_eq!(
        issued,
        [
            &[Issued::Reservation(ReservationCommand::Report {
                not_before: 1
            })][..],
            &reads[..]
        ]
        .concat(),
        "every device command in order: one reservation Report, then medium reads alone"
    );
    let passed = |report_pending| Gated {
        fenced: true,
        machine_token: true,
        serving_token: true,
        report_pending,
    };
    assert_eq!(
        (attached, at_submit, at_completion),
        (
            Gated {
                fenced: false,
                machine_token: false,
                serving_token: false,
                report_pending: false,
            },
            Some(passed(true)),
            Some(passed(false))
        ),
        "the gate's pass, the tokens and the pending Report at the attach, behind the Report's submit and behind its completion"
    );
    assert!(
        store.borrow()[activation.clone()]
            .iter()
            .all(|&byte| byte == 0xA7),
        "the activation unit's bytes are as they were"
    );
    assert!(*store.borrow() == before, "the medium is unchanged");
}
