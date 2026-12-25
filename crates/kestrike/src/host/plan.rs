//! The values of an owner's start that need no device, store or port, each built by its own constructor from
//! the owner's configuration: the storage's sizing with its index, the volume's metadata prefix, the arena's
//! pools, the endpoint's fixed memory, and the wire's ports and client addresses. The owner endpoint's caps
//! stand here as constants but one: the endpoint's constructor judges their request shares, the endpoint's
//! start judges the rest against the attached volume, and the maintenance work is the storage's minimum, which
//! [`Plan::owner`] takes from the initialized storage.
//!
//! Invariants owned by this module:
//!
//! - BUILT-BEFORE-ACCESS: [`Plan::of`] takes a configuration and a CPU set and holds no disk, store or port, so
//!   each of its refusals returns before any device, store or port access. [`recovery_cpus`] reads the calling
//!   thread's affinity and its current CPU, and nothing else of the host. The plan keeps the port, the clients'
//!   addresses and the hugepage directory it was built from, and [`Plan::dataplane`] reads those and takes no
//!   configuration again, so the bring-up starts on no port the plan did not judge. [`Plan::owner`] reads the
//!   storage that [`Plan::storage`] initialized, which is the engine's memory and no device, store or port.
//! - KEYS-NAMED: a refusal carries what the refusing constructor returned, in that constructor's own words,
//!   beside the configuration keys whose values the plan handed it ([`Refused`]). Where the plan itself
//!   refuses, the words are the plan's: a configuration that puts its host on the no-IOMMU allowlist and, in
//!   the plan's joining arithmetic, a value that passes its type, a prefix that leaves the volume no payload
//!   unit for the allocator's bound, a warm load's guard above the plan's own limit, and a reservation report
//!   above the storage driver's largest command.
//! - ONE-BODY-A-RULE: each range is its constructor's: [`StorageConfig::validate`], [`IndexConfig::validate`],
//!   [`BufferConfig::validate`], [`EndpointConfig::validate`], [`Wire::new`] and the prefix floor of the records'
//!   layout. The plan adds the arithmetic that joins them, each step checked, and restates no range. The
//!   low-unit mark is the structural floor the storage states for the plan's PUT cap
//!   ([`ValidatedConfig::structural_floor`]), and the maintenance work is the storage's own minimum. The storage
//!   driver's largest command is a constant with no constructor ahead of the device, and the plan holds the
//!   reservation report to that constant by its name. What has no body ahead of the attach stays where it is
//!   judged: the endpoint's start judges its PUT shares against the attached volume's write share, and the
//!   attach refuses an empty recovery CPU set, which [`recovery_cpus`] never returns.
//! - VET-COMPARES-LAYOUT: [`Plan::vet`] compares the volume record's layout with the plan's, reads no page and
//!   writes nothing. A shard's coverage pages are the fence's to judge, with the recovery sequences' own ends
//!   behind it.
//!
//! The constants are this module's: the configuration names the volume's bytes, its keys and its largest
//! object, and every other value of the sizing stands here; the members a host gate compares are the attach
//! shape's own ([`AttachShape::EBS`]). No run on a device has shown that an attach admits them; the storage's
//! own constructors, its engine budget and the gate's comparison of the shape are what a build checks. The
//! recovery's I/O share is the whole host's, for a host of one owner. The storage is sized for a base page of
//! 4 KiB, and on a host of another page size the storage's initialization refuses. The plan turns back every
//! configuration that sets `no_iommu`, since the DMA policy it builds admits no host without an IOMMU. That
//! takes a listed host that has an IOMMU with it. The refusal is lifted in the change that carries the rule of
//! the boot's mark, which `docs/agents/hosted-client.md` states ahead of its code, into the owner's start path.
//! [`Plan::of`] judges the storage's initialization charge against the engine budget and not the warm attach's
//! charge. The terms of that charge that follow from the plan's sizing, its entry cap and its payload units,
//! are bounded with them by the engine budget and the guard's limit, below the start's budget by arithmetic
//! that no case holds. The term the plan does not bound is the copy of the shard's coverage, which follows from
//! the shard's pages. Where that copy takes the charge past the start's budget, the attach refuses ahead of its
//! claim of the volume, so no load runs that could drop the checkpoint, and such an owner ends as a fault at
//! each start for as long as the shard's record names a checkpoint.
//!
//! The plan builds no sequence arena, so the storage holds objects of one extent: the duties refuse a capture
//! policy over a storage that carries one, and a tenure that captures is what a warm restart needs. The
//! configuration still admits an `object_bytes` above one extent's payload, and the storage then refuses each
//! fill of two extents or more at its reservation. A refusal of such a configuration ahead of any access would
//! be the storage configuration's own constructor's, which holds an object to its ceiling and to no extent
//! count.
//!
//! The plan refuses a reservation report above the storage driver's largest command, by the driver's own
//! constant: such a report can be issued on no device. A device that grants less than that command refuses,
//! at its attach, a report above its grant; that ceiling is the device's.
//!
//! The plan funds the storage's maintenance from its PUT cap. The storage's configuration holds watermarks: a
//! retired allowance of one largest object's charge for each PUT of the cap, a free-slot floor of the slots the
//! keys cannot fill and one more for each PUT of the cap, and a low-unit mark at the structural floor the
//! storage states for that cap and that allowance. The caps' maintenance work is the storage's minimum, which
//! funds one maintenance decision in each maintenance call of a serving owner, at most one call a poll. With
//! these a fill's record is serviced behind its fill and a volume whose keys are resident evicts: an owner
//! started from the plan's values publishes a PUT past its four fill records and a key past its key count in
//! one tenure, which the module's cases hold over a simulated device.
//!
//! What the terms cost, and what stands open:
//!
//! - Maintenance evicts while more keys are resident than `keys_max` less the cap's PUTs, so an owner from the
//!   plan keeps at most that many of its keys at rest, and fewer while a PUT holds a slot or where the units
//!   bind first. The index admits `keys_max` entries and the storage holds a slot for each entry of the
//!   layout, two or more a key. While no slot that a replacement or an invalidation retired waits for its
//!   return, the free slots therefore never fall under the slots the keys cannot fill by themselves: an evicted
//!   slot not yet returned counts as free, and one that such a retirement detached counts as used. A floor of
//!   the cap's count alone is then never short, and once the keys are resident every PUT is refused, of a
//!   resident key as of a new one, since a fill's claim counts against the key limit ahead of its look for an
//!   incumbent. The floor above that count has maintenance evict until an index entry is free for each PUT of
//!   the cap. A sizing whose key count does not pass the cap is refused by the storage's own validation of
//!   that floor.
//! - The retired allowance stands at the cap's count of largest charges for the window between a victim's
//!   retirement and the return of its units: at one charge, one retired victim of the largest size stops every
//!   claim until its units return. A case holds that window: a PUT whose claim arrives beside one retired
//!   object of the largest charge is published under the cap's count and refused under one charge. Outside
//!   that window no run shows what the count buys: closed loops of PUT fills on full simulated volumes
//!   published every fill at one charge as at two. The change that set the terms records their counts, and no
//!   case holds them.
//! - The low-unit mark is the structural floor itself, with no margin above it for the two raw terms of the
//!   headroom's read that the watermark's own text names.
//! - [`Plan::owner`] holds the plan's own starts alone. The endpoint's start admits PUT slots over a storage
//!   without watermarks and beside a maintenance work of zero, so a composition that takes its caps elsewhere
//!   than [`Plan::owner`] is not turned back.
//! - No run on a device has shown the terms.

use std::fmt;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use super::config::Config;
use crate::failover::records::{
    Layout, MAX_ROOT_UNIT, MIN_SLOTS, VolumeRecord, prefix_floor, slot_units,
};
use crate::index::{IndexConfig, Ratio, ShardLimits, ValidatedIndex};
use crate::native::{DataplaneConfig, DmaPolicy, SOURCE_PORTS, Station, Wire};
use crate::net::{Caps, EndpointConfig, FollowConfig, OwnerConfig, PutConfig, ServeConfig};

use crate::storage::checkpoint::{READ_LEN, SuffixBounds, SuffixLimits, WINDOWS};
use crate::storage::device::MAX_COMMAND;

use crate::storage::{
    AttachShape, BufferConfig, Cleanup, ClockContract, ClockScale, CpuSet, EXTENT_PAYLOAD,
    EngineBudget, FeedContract, HostShare, HugepageSize, IO_UNIT, NodeMask, PlacementConfig,
    Platform, PoolKind, PoolSpec, RecordConfig, RecoveryLimits, SpdkConfig, Storage,
    StorageCharges, StorageConfig, TickConfig, ValidatedBufferConfig, ValidatedConfig,
    VolumeConfig, VolumeWatermarks,
};

/// The three keys of the configuration that size the storage.
const SIZING: [&str; 3] = ["volume_bytes", "keys_max", "object_bytes"];
/// The key the reservation pool is sized from: its buffers hold a report with a row for each registrant. Its
/// count is the command reserve, which no key of the configuration states.
const RESERVATIONS: [&str; 1] = ["registrant_max"];
/// The keys the wire's addressing is built from; `client` stands for each `client.<n>`.
const WIRE: [&str; 2] = ["port", "client"];
/// The key the endpoint's peers are counted from, a peer for each `client.<n>`.
const CLIENTS: [&str; 1] = ["client"];
/// The key that puts the host on the no-IOMMU allowlist.
const NO_IOMMU: [&str; 1] = ["no_iommu"];

/// The inclusive metadata length cap of an object.
const METADATA_CAP: usize = 64;
/// The delta blocks of the metadata prefix beyond the checkpoint slots' floor: the margins of the suffix bounds a
/// tenure runs under ([`SUFFIX`]), twice a reservation's step and the margin ahead of its end, and the blocks a
/// tenure keeps above its certified end. The duties open a tenure's suffix only where one step fits the region.
const DELTA_UNITS: u64 = 2 * (SUFFIX.step + SUFFIX.margin) + SUFFIX.limits.uncertified;
/// The widest guard a warm load's input holds, in bytes.
const GUARD_LIMIT: usize = 1 << 26;
/// The storage's engine memory limit, in bytes.
const ENGINE_BUDGET: usize = 1 << 28;
/// The attach shape a host gate holds a serving owner's volume to. The volume's read values, the length of its
/// read-response and receive-write buffers and the command table's depth are this shape's members, so the gate's
/// comparison of them passes for every plan.
const SHAPE: AttachShape = AttachShape::EBS;
/// The length of a maintenance buffer and of a packet receive buffer, a multiple of the record's chunk length.
const BUFFER_BYTES: u32 = 16_384;
/// Request slots of the owner's table, which the index's fill records are sized for.
const REQUESTS: u32 = 4;
/// Shards of the index.
const SHARDS: usize = 1;
/// Buffers of the packet receive pool, which bound the port's receive ring, and the buffers of it that the
/// view keeps from data use.
const RECEIVE: (u32, u32) = (1024, 600);

/// The command table's depth at each attach.
pub const DEPTH: u16 = SHAPE.table_depth;
/// The work of one storage poll.
pub const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};
/// The storage driver's queue depth, a queued command for each slot of the command table, and its two report
/// thresholds.
pub const SPDK: SpdkConfig = SpdkConfig {
    queue_depth: DEPTH as u32,
    timeout_io_us: 30_000_000,
    timeout_admin_us: 30_000_000,
};
/// The bytes a start's stages, its volume's attach and its endpoint may charge.
pub const BUDGET: usize = 1 << 30;
/// The intervals of one key a coverage page keeps.
pub const INTERVALS: usize = 4;
/// The bounds a tenure's mutation suffix runs under.
pub const SUFFIX: SuffixBounds = SuffixBounds {
    limits: SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 64,
    },
    step: 64,
    margin: 32,
};

/// The bounded-clock contract the volume records: smeared UTC, readings up to 10 ms wide and a 200 ppm writer
/// rate-error bound.
const CLOCK: ClockContract = ClockContract {
    scale: ClockScale::UtcSmeared,
    max_uncertainty_ns: 10_000_000,
    rate_error_ppb: 200_000,
    provenance: 1,
};
/// The feed whose coverage positions the storage takes.
const FEED: FeedContract = FeedContract {
    authority: *b"kestrike-owner-1",
    contract: 1,
};

/// A refusal of the plan: the configuration keys it names and its words (KEYS-NAMED). Where a constructor
/// refused, the keys are those whose values the plan handed it and the words are that constructor's; where the
/// plan itself refused, the words are the plan's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub keys: &'static [&'static str],
    pub refusal: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (keys, refusal) = (self.keys.join(", "), &self.refusal);
        write!(f, "the values of {keys} are refused: {refusal}")
    }
}

fn refused(keys: &'static [&'static str]) -> impl Fn(String) -> Refused {
    move |refusal| Refused { keys, refusal }
}

/// The calling thread's permitted CPUs other than the one it runs on, and that CPU, from one read of each: the
/// set is the one an owner's recovery helpers and its store lane run on, and the CPU is the owner's. The
/// dataplane's start pins the owner's thread to the CPU it reads the thread on, so a start binds its thread to
/// the returned CPU ahead of the dataplane's start: the thread is then pinned to no CPU of the set.
///
/// # Errors
///
/// The words of a read that failed, and of a thread that is permitted no second CPU.
pub fn recovery_cpus() -> Result<(CpuSet, u32), String> {
    let mut cpus = CpuSet::current().map_err(|error| format!("recovery CPUs: {error}"))?;
    let owner =
        crate::soak::current_cpu().ok_or("recovery CPUs: the thread's CPU does not read")?;
    cpus.remove(owner as usize);
    if cpus.is_empty() {
        return Err(format!(
            "recovery CPUs: none apart from the owner's CPU {owner}"
        ));
    }
    Ok((cpus, owner))
}

/// The volume record's layout for `keys` keys whose largest object holds `largest` bytes: the checkpoint
/// slots' floor for the entry cap and [`DELTA_UNITS`] beyond it, rounded up to the root's unit.
fn layout(keys: u64, largest: u64) -> Result<Layout, String> {
    let extents = largest.div_ceil(EXTENT_PAYLOAD) + 1;
    let cap = (keys.checked_mul(extents)).ok_or("the entry cap passes its type")?;
    let entries = u32::try_from(cap).map_err(|_| "the entry cap passes its type")?;
    let floor = prefix_floor(MIN_SLOTS, cap).ok_or("the entry cap has no prefix floor")?;
    let slot = u32::try_from(slot_units(cap)).map_err(|_| "the slot's units pass their type")?;
    let units = (floor.checked_add(DELTA_UNITS))
        .and_then(|units| units.checked_next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64))
        .ok_or("the metadata prefix passes its type")?;
    Ok(Layout {
        units,
        slots: MIN_SLOTS as u32,
        slot_units: slot,
        entries,
    })
}

/// The recovery limits of a volume of `slots` slots and `payload` payload units, on `cpus`: room for the warm
/// load's windows and for its guard.
fn recovery(cpus: CpuSet, slots: usize, payload: usize) -> Result<RecoveryLimits, String> {
    let window = (BUFFER_BYTES as usize).min(READ_LEN as usize);
    let guard = (slots.div_ceil(64).checked_add(payload.div_ceil(64)))
        .and_then(|words| words.checked_mul(8))
        .filter(|&guard| guard <= GUARD_LIMIT)
        .ok_or("the warm load's guard passes its limit")?;
    let jobs = (WINDOWS + 2) as u32;
    let input_bytes = (8 * 4096).max(window).max(guard);
    Ok(RecoveryLimits {
        cpus,
        helpers: 2,
        jobs,
        input_bytes,
        output_bytes: (8 * 4096 * 24).max(window.saturating_mul(24)),
        adopt: jobs,
        io: HostShare {
            bytes: 64 << 20,
            interval: 1_000_000,
            owners: 1,
        },
    })
}

/// The owner endpoint's caps for `endpoint`: a table of [`REQUESTS`] request slots, of which a peer holds
/// two and PUTs hold two, with one slot of each share kept for GETs. Two peers take the whole table, and
/// [`Plan::of`] hands the shares to the endpoint's constructor beside the client count. The maintenance work
/// stands at zero here: it is the storage's to state, and [`Plan::owner`] takes it from the storage.
fn owner(endpoint: u32) -> OwnerConfig {
    OwnerConfig {
        endpoint,
        caps: Caps {
            slots: 4,
            window: 4,
        },
        serve: ServeConfig {
            retry_us: 2_000,
            attempts: 50,
            linger_us: 50_000,
            rate_per_sec: 10_000_000,
            burst: 64,
            slots: 4,
            replies: 8,
            max_wait_us: 30_000_000,
        },
        batch: 8,
        lookup_retries: 3,
        lookup_work: 1024,
        request_slots: REQUESTS,
        peer_requests: 2,
        get_reserve: 1,
        peer_get_reserve: 1,
        maintain_work: 0,
        put: PutConfig {
            puts: 2,
            peer_puts: 1,
            run_waiters: 2,
            get_backlog: u32::MAX,
            commands: 8,
            command_bytes: 1 << 20,
            window: 4,
            copy_bytes: 1 << 16,
            publish_tries: 4,
            publish_work: 1 << 12,
        },
        follow: FollowConfig {
            followers: 4,
            fill_followers: 2,
            peer_followers: 2,
            wake: 4,
        },
    }
}

/// `config` with the maintenance watermarks of an owner whose PUT cap is `puts`, over an index of `keys` keys,
/// validated, and those watermarks. The two terms the storage leaves to its deployer are sized from the cap:
///
/// - The retired allowance is `puts` charges of the largest object. The storage refuses every claim while the
///   retired units stand at the allowance or above, so a claim passes beside one retired victim of the largest
///   size fewer than the cap's PUTs.
/// - The free-slot floor is the slots the keys cannot fill and `puts` more. The storage holds a slot for each
///   entry of the layout and the index admits `keys` entries, so, while no slot that a replacement or an
///   invalidation retired waits for its return, the free slots never fall under that difference by themselves;
///   the floor above it has maintenance keep an index entry free for each PUT of the cap.
///
/// The low-unit mark is the structural floor the storage states for that cap and that allowance
/// ([`ValidatedConfig::structural_floor`]), found as the storage's text has a deployer find it: the
/// configuration is validated with the mark at the placeable ceiling, then with the mark at the floor.
///
/// # Errors
///
/// The storage configuration's refusal in its constructor's words, a floor above the placeable ceiling and a
/// free-slot floor that leaves no slot among them, and the plan's words for a term that passes its type.
fn watermarked(
    mut config: StorageConfig,
    keys: usize,
    puts: u32,
) -> Result<(ValidatedConfig, VolumeWatermarks), String> {
    let refused = |error| format!("storage config: {error:?}");
    let bare = config.validate().map_err(refused)?;
    let retired = u64::from(puts).checked_mul(bare.largest_geometry().total_units());
    let spare = config.volume.slot_count.checked_sub(keys);
    let free = spare.and_then(|spare| spare.checked_add(puts as usize));
    let (Some(retired_units), Some(min_free_slots)) = (retired, free) else {
        return Err("a maintenance term passes its type".to_owned());
    };
    let marks = |low_units| VolumeWatermarks {
        low_units,
        min_free_slots,
        retired_units,
    };
    config.volume.maintenance = Some(marks(bare.placeable_ceiling()));
    let floor = (config.validate().map_err(refused)?)
        .structural_floor(puts)
        .map_err(refused)?;
    config.volume.maintenance = Some(marks(floor));
    Ok((config.validate().map_err(refused)?, marks(floor)))
}

/// The index's validated configuration over `storage`: [`SHARDS`] shards that admit `keys` visible entries
/// each, with a fill record for each request slot.
fn index(keys: usize, storage: &ValidatedConfig) -> Result<ValidatedIndex, String> {
    let (limits, fills) = ([keys; SHARDS], [REQUESTS as usize; SHARDS]);
    let index = IndexConfig {
        shards: ShardLimits::Explicit(&limits),
        load: Ratio {
            numerator: 1,
            denominator: 2,
        },
        overflow: Ratio {
            numerator: 1,
            denominator: 1,
        },
        depth: 1,
        batch_max: 4,
        fills: &fills,
    };
    (index.validate(storage)).map_err(|error| format!("index config: {error:?}"))
}

/// The values one start is built from (BUILT-BEFORE-ACCESS).
#[derive(Debug, Clone)]
pub struct Plan {
    layout: Layout,
    storage: ValidatedConfig,
    /// The maintenance watermarks the storage's configuration holds, which [`Plan::owner`] holds a storage to.
    marks: VolumeWatermarks,
    /// The index's validated configuration: [`SHARDS`] shards of one visible entry a key, the configuration's
    /// key count, with a fill record for each request slot. The storage holds an object slot for each entry
    /// of the layout's entry cap, which is no fewer than the keys.
    index: ValidatedIndex,
    pools: Vec<PoolSpec>,
    /// The owner's base port, which the wire's constructor judged with the clients' addresses.
    port: u16,
    peers: Vec<(Ipv4Addr, u16)>,
    hugepages: PathBuf,
    owner: OwnerConfig,
}

impl Plan {
    /// The plan of `config`, whose recovery helpers run on `recovery`.
    ///
    /// # Errors
    ///
    /// In this order, each with the keys it names (KEYS-NAMED): the `no_iommu` key for a configuration that sets
    /// it, in the plan's words; the sizing keys for a layout, a storage configuration with its maintenance
    /// watermarks, an index or an engine charge its constructor refuses, a structural floor above the placeable
    /// ceiling and a free-slot floor that leaves no slot among them; the reservation pool's key for a report
    /// above the storage driver's largest command, in the plan's words, and for arena pools
    /// [`BufferConfig::validate`] refuses, which no value of that key reaches behind the first; the clients' key
    /// for an endpoint shape [`EndpointConfig::validate`] refuses; and the wire's keys for a port or a client
    /// address [`Wire::new`] refuses.
    pub fn of(config: &Config, recovery: CpuSet) -> Result<Self, Refused> {
        // The DMA policy of `dataplane` admits no host without an IOMMU, so the plan turns back the
        // configuration that puts its host on the no-IOMMU allowlist, and keeps nothing of the key.
        if config.no_iommu {
            let words = "no host without an IOMMU is admitted yet";
            return Err(refused(&NO_IOMMU)(words.to_owned()));
        }
        let sizing = refused(&SIZING);
        let words = |words: &str| sizing(words.to_owned());
        let body = usize::try_from(config.object_bytes);
        let largest = (body.ok()).and_then(|body| Some((body, body.checked_add(METADATA_CAP)?)));
        let (body, largest) = largest.ok_or_else(|| words("the largest object passes its type"))?;
        let layout = layout(config.keys_max, largest as u64).map_err(&sizing)?;
        let keys =
            usize::try_from(config.keys_max).map_err(|_| words("the key count passes its type"))?;
        // The storage's object slots are the layout's entry cap, so every plan that a volume record's layout
        // fits holds one slot count. It is the count the volume was seeded with where its seeder took its slots
        // from the entry cap as well.
        let slots = layout.entries as usize;
        let bytes = usize::try_from(config.volume_bytes)
            .map_err(|_| words("the volume's bytes pass their type"))?;
        let prefix = usize::try_from(layout.units).ok();
        let payload = (prefix.and_then(|units| (bytes / IO_UNIT).checked_sub(units)))
            .filter(|&payload| payload > 0)
            .ok_or_else(|| words("the metadata prefix fills the volume"))?;
        let record_units = (largest / IO_UNIT) as u64 + 2;
        let volume = VolumeConfig {
            raw_bytes: bytes,
            metadata_units: layout.units,
            slot_count: slots,
            alloc_search_words: crate::storage::work_bound(
                payload as u64,
                slots,
                record_units.min(64),
            ),
            read_ops: SHAPE.read_ops,
            read_commands: SHAPE.read_commands,
            read_ahead: SHAPE.read_ahead,
            metadata_commands: SHAPE.metadata_commands,
            write_join: SHAPE.write_join,
            metadata_retries: 4,
            clock: CLOCK,
            feed: FEED,
            // No sequence arena: the duties refuse a capture policy over a storage that carries one, and without
            // one the storage holds objects of one extent and refuses a fill of more at its reservation.
            block_roots: 0,
            reserve_units: 1,
            record: RecordConfig { chunk_len: 8192 },
            nodes: node_zero().map_err(&sizing)?,
            // `watermarked` sets the watermarks, from figures the validated configuration states.
            maintenance: None,
            recovery: self::recovery(recovery, slots, payload).map_err(&sizing)?,
        };
        let storage = StorageConfig {
            page_size: 4096,
            engine_budget: ENGINE_BUDGET,
            body_cap: body,
            metadata_cap: Some(METADATA_CAP),
            lease_limit: 2 * REQUESTS as usize + 16,
            object_rights: (REQUESTS as usize + 1).max(8),
            reader_limit: 2,
            volume,
        };
        let caps = owner(config.endpoint);
        let (storage, marks) = watermarked(storage, keys, caps.put.puts).map_err(&sizing)?;
        let index = index(keys, &storage).map_err(&sizing)?;
        let charges = StorageCharges::of(&storage, Some(&index));
        let charges = charges.map_err(|error| sizing(format!("storage: {error:?}")))?;
        let total = (charges.total()).ok_or_else(|| words("storage: the engine charge"))?;
        let charged = storage.engine_budget().charge(total);
        charged.map_err(|error| sizing(format!("storage: {error:?}")))?;
        let planned = Self {
            layout,
            storage,
            marks,
            index,
            pools: pools(config),
            port: config.port,
            peers: (config.clients.iter())
                .map(|client| (*client.address.ip(), client.address.port()))
                .collect(),
            hugepages: config.hugepages.clone(),
            owner: caps,
        };
        let reservations = refused(&RESERVATIONS);
        // A report above the driver's largest command can be issued on no device, whatever that device grants,
        // and the driver's constant needs none, so the plan refuses it here, ahead of the arena.
        let report = config.limits.report_bytes();
        if report > MAX_COMMAND {
            return Err(reservations(format!(
                "the reservation report of {report} bytes passes the storage driver's largest command of \
                 {MAX_COMMAND} bytes"
            )));
        }
        let arena = (planned
            .arena(node_zero().map_err(&reservations)?)
            .validate())
        .map_err(|error| reservations(format!("arena config: {error:?}")))?;
        planned.endpoint(&arena).map_err(refused(&CLIENTS))?;
        planned.wired().map_err(refused(&WIRE))?;
        Ok(planned)
    }

    /// Judges the endpoint's fixed memory against `arena` by the endpoint's own constructor: a peer for each
    /// client, the owner's request slots and a peer's share of them, and the receive pool's reserve and batch.
    /// The request table's bytes are the endpoint's start's to charge, so the shape is judged for a table of
    /// no request state, and the shape built is dropped.
    fn endpoint(&self, arena: &ValidatedBufferConfig) -> Result<(), String> {
        let shape = EndpointConfig {
            peers: u16::try_from(self.peers.len()).unwrap_or(u16::MAX),
            request_slots: self.owner.request_slots,
            peer_requests: self.owner.peer_requests,
            receive_reserve: RECEIVE.1,
            batch: self.owner.batch,
        };
        let judged = shape.validate::<()>(arena);
        (judged.map(drop)).map_err(|error| format!("endpoint config: {error:?}"))
    }

    fn arena(&self, nodes: NodeMask) -> BufferConfig<'_> {
        BufferConfig {
            hugepage: HugepageSize::TwoMiB,
            nodes,
            pools: &self.pools,
        }
    }

    /// Builds the wire's addressing for the plan's port and its clients' addresses, as the bring-up's wire stage
    /// builds it behind the port's start. The link addresses come from the bound interface and are no part
    /// of what [`Wire::new`] judges, so they stand as zeros here, and the wire built is dropped.
    fn wired(&self) -> Result<(), String> {
        let station = |ip: [u8; 4], port| Station {
            mac: [0; 6],
            ip,
            port,
            ports: SOURCE_PORTS,
        };
        let peers = (self.peers.iter()).map(|(ip, port)| station(ip.octets(), *port));
        let peers: Vec<Station> = peers.collect();
        let mut unbounded = EngineBudget::new(usize::MAX);
        let wire = Wire::new(station([0; 4], self.port), &peers, &mut unbounded);
        wire.map(drop).map_err(|error| format!("wire: {error:?}"))
    }

    /// The volume record's layout this plan's storage is sized for.
    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// The owner endpoint's caps over `storage`, the storage [`Plan::storage`] initialized: the plan's request
    /// and PUT shares, and a maintenance work of that storage's minimum, which funds one maintenance decision
    /// in each maintenance call of a serving owner, at most one call a poll. The minimum is the storage's own
    /// and is never zero; it reads the storage's index and pool, so it has no body ahead of the storage's
    /// initialization.
    ///
    /// # Errors
    ///
    /// The words of a storage that answers no maintenance watermarks, and of one whose watermarks are not the
    /// plan's, with both. The plan's PUT slots over either is the composition this call turns back.
    pub fn owner<P: Platform>(&self, storage: &Storage<P>) -> Result<OwnerConfig, String> {
        match storage.floor_terms().and_then(|terms| terms.marks) {
            Some(marks) if marks == self.marks => Ok(OwnerConfig {
                maintain_work: storage.maintain_minimum(),
                ..self.owner
            }),
            Some(marks) => Err(format!(
                "the storage holds other maintenance watermarks than the plan's: {marks:?} against {:?}",
                self.marks
            )),
            None => Err("the storage answers no maintenance watermarks".to_owned()),
        }
    }

    /// The plan's storage, initialized on `platform` with its index.
    ///
    /// # Errors
    ///
    /// The words of the initialization's failure, with the mappings a rollback retained.
    pub fn storage<P: Platform>(&self, platform: P) -> Result<Storage<P>, String> {
        let placement = PlacementConfig { control_home: 0 };
        let index = self.index.clone();
        let initialized = Storage::initialize_indexed(&self.storage, index, &placement, platform);
        initialized.map_err(|failure| match failure.cleanup {
            Cleanup::Complete => format!("storage: {:?}", failure.error),
            Cleanup::Incomplete(retained) => format!(
                "storage: {:?}; the rollback retained {:?}",
                failure.error,
                retained.iter().collect::<Vec<_>>()
            ),
        })
    }

    /// The dataplane's configuration: the plan's pools on 2 MiB pages of node 0, the port and the clients'
    /// addresses the wire's constructor judged, the hugepage directory of the plan's configuration, and a DMA
    /// policy that admits no host without an IOMMU. No plan stands for a configuration that sets `no_iommu`
    /// ([`Plan::of`] refuses it), so the policy is closed for every plan.
    ///
    /// # Errors
    ///
    /// The words of a node mask that does not hold node 0.
    pub fn dataplane(&self) -> Result<DataplaneConfig<'_>, String> {
        Ok(DataplaneConfig {
            arena: self.arena(node_zero()?),
            receive: RECEIVE.0,
            reserve: RECEIVE.1,
            descriptors: 256,
            batch: self.owner.batch as usize,
            port: self.port,
            hugepage_dir: &self.hugepages,
            dma: DmaPolicy {
                allow_no_iommu: false,
            },
            recovery: Duration::from_secs(30),
            teardown: Duration::from_secs(60),
            peers: &self.peers,
        })
    }

    /// Whether the volume record a role read returned fits this plan: it holds the plan's layout
    /// (VET-COMPARES-LAYOUT). The step takes no store client, so it reads no page and writes nothing.
    ///
    /// A matching layout shows an equal entry cap and, since the plan's storage takes its object slots from
    /// that cap, a slot count equal to that of every plan the layout fits; it is the seeded volume's own where
    /// the volume's seeder took its slots from the entry cap as well. It does not show an equal payload range
    /// or an equal body cap: no record holds `volume_bytes` or `object_bytes`, so both stay fixed for a volume
    /// once it is seeded. A start over a changed value can refuse the warm load for a limit and drop an intact
    /// checkpoint, which loses the warm cache and serves no wrong byte.
    ///
    /// # Errors
    ///
    /// A volume record of another layout is refused with both layouts, the recorded one first: a changed sizing
    /// key or a changed constant of this module moves the plan's layout away from a seeded volume's, and the
    /// words show what each side holds.
    pub fn vet(&self, volume: &VolumeRecord) -> Result<(), String> {
        if volume.layout != self.layout {
            let (recorded, planned) = (volume.layout, self.layout);
            return Err(format!(
                "the volume record holds another layout than the plan's: {recorded:?} against {planned:?}"
            ));
        }
        Ok(())
    }
}

fn node_zero() -> Result<NodeMask, String> {
    NodeMask::from_nodes(&[0]).ok_or_else(|| "placement: node 0".to_owned())
}

/// The arena's pools: the volume's read and receive-write buffers, each of the attach shape's length, its
/// maintenance buffer, the reservation commands' buffers, each long enough for the report `config`'s limits
/// state, and the two packet kinds.
fn pools(config: &Config) -> Vec<PoolSpec> {
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let report = (config.limits.report_bytes().max(4096)).next_power_of_two();
    vec![
        pool(PoolKind::ReadResponse, 64, SHAPE.buffer_bytes),
        pool(PoolKind::ReceiveWrite, 8, SHAPE.buffer_bytes),
        pool(PoolKind::Maintenance, 1, BUFFER_BYTES),
        pool(PoolKind::PacketReceive, RECEIVE.0, BUFFER_BYTES),
        pool(PoolKind::Reservation, config.limits.commands(), report),
        pool(PoolKind::PacketHeader, 512, 4096),
    ]
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
