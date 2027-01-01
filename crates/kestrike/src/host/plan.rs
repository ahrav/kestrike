//! The values of an owner's start that need no device, store or port, each built by its own constructor from
//! the owner's configuration: the storage's sizing with its index, the volume's metadata prefix, the arena's
//! pools, the endpoint's fixed memory, the wire's ports and client addresses, and the serving values of the
//! start's incarnation with their capture policy and roll cap. The owner endpoint's caps follow the plan's
//! shape but one: the endpoint's constructor judges their request shares, the endpoint's
//! start judges the rest against the attached volume, and the maintenance work is the storage's minimum, which
//! [`Plan::owner`] takes from the initialized storage.
//!
//! Invariants owned by this module:
//!
//! - ONE-SHAPE: [`Plan::of`] calls the attach shape's rule ([`AttachShape::derive`]) once, with the queue and the
//!   transfer of its kind's row, the reservation commands and the Report deadline of a shard of shared reach,
//!   the plan's two byte grants, the two rates the configuration states, its clients and the free-slot mark
//!   of its layout, which holds the PUTs to one for each two slots the volume keeps free. Every count of the
//!   start is that one result's or follows from its GETs and PUTs: the storage's read shares, the command table
//!   and the queue asked of the driver, the arena's read, write and maintenance buffers, the receive pool, the
//!   endpoint's request slots, the clients' and a session's shares, the followers, the bursts of a storage
//!   poll ([`Plan::tick`], POLL-TAKES-THE-TABLE), the index's fill records,
//!   the storage's lease credits and object rights, and the two maintenance watermarks that count requests and
//!   PUTs. The layout's entries, slots and delta blocks follow the three
//!   sizing keys and [`SPARE`] alone, so a volume's layout is one at every grant and rate.
//! - LOWERED-FROM-THE-PLAN: the plan asks the driver for its table ([`Plan::spdk`]). Where the driver keeps
//!   fewer commands, the serving start derives the rule again under the driver's answer and starts the owner
//!   under [`lowered`], the plan's configuration with the request counts of that lower shape. [`lowered`]
//!   refuses the start when those counts give a client zero GETs or zero large PUTs. The plan's
//!   storage, index and arena stand: every pool follows the byte grants, the buffer length, the reservation
//!   limits or the small PUTs of the asked shape, which the serving gate holds the lower shape to, and the
//!   storage's and the index's counts stand at or above the lower ones.
//! - BUILT-BEFORE-ACCESS: [`Plan::of`] takes a configuration and a CPU set and holds no disk, store or port, so
//!   each of its refusals returns before any device, store or port access. [`recovery_cpus`] reads the calling
//!   thread's affinity and its current CPU, and nothing else of the host. The plan keeps the port, the clients'
//!   addresses and the hugepage directory it was built from, and [`Plan::dataplane`] reads those and takes no
//!   configuration again, so the bring-up starts on no port the plan did not judge. [`Plan::owner`] reads the
//!   storage that [`Plan::storage`] initialized, which is the engine's memory and no device, store or port.
//!   [`Plan::serving`] reads the plan alone and refuses nothing: [`Plan::of`] judged the capture policy's
//!   configuration through the policy's constructor on an unspent budget of the start's size, so a start that
//!   holds a plan holds a roll cap and a configuration the policy's constructor admits. The incarnation builds
//!   the policy on the start's budget behind the attach and the endpoint, and a start whose room there does not
//!   hold the policy's side list ends as a fault.
//! - KEYS-NAMED: a refusal carries what the refusing constructor returned, in that constructor's own words,
//!   beside the configuration keys whose values the plan handed it ([`Refused`]). Where the plan itself
//!   refuses, the words are the plan's and the keys are those its own arithmetic was handed: a value that
//!   passes its type, under the entry cap's two keys, the key count's or the
//!   volume's, the last two by checked conversions that no value fails on the 64-bit targets the storage builds
//!   for; a warm load's guard that passes its type and a sizing that keeps no object at rest, under the
//!   three sizing keys; under the reservation pool's key, a reservation report above the storage driver's
//!   largest command; and, under the clients' key, a client count above the smallest nonzero count of GETs,
//!   large PUTs or small PUTs, and a client count the write share of the command table does
//!   not cover. A reservation command count that leaves a write no slot is refused with no key: the count is
//!   the command reserve, which no key of the configuration sets, and the refusal's printed form says so. The
//!   refusal at the engine budget names the three sizing keys and `engine_bytes`.
//! - ONE-BODY-A-RULE: each range is its constructor's: [`StorageConfig::validate`], [`IndexConfig::validate`],
//!   [`BufferConfig::validate`], [`EndpointConfig::validate`], [`Wire::new`], [`CapturePolicy::new`] and, for
//!   the layout, the records' rule for a volume the control plane creates ([`Layout::check_created_on`]). The
//!   plan adds the arithmetic that joins them, each step checked, and restates no range. The
//!   low-unit mark is the structural floor the storage states for the plan's PUT cap
//!   ([`ValidatedConfig::structural_floor`]).
//!   Attach bounds the reservation command count using the attach
//!   shape's shares and depth. The storage driver's largest command is a constant with no constructor ahead of the
//!   device, and the plan holds the reservation report to that constant by its name. That the write share the
//!   table leaves covers the clients is the owner's own comparison (`PutConfig::write_share_covers`), which the
//!   owner's start asks of the attached volume and the plan asks of the attach shape's depth less the three
//!   shares. What has no body ahead of the attach stays where it is judged: the endpoint's start judges its
//!   other PUT shares against the attached volume, and the attach refuses an empty recovery CPU set, which
//!   [`recovery_cpus`] never returns.
//! - VET-COMPARES-REACH: [`Plan::vet`] returns `Err` when `shard.reach` differs from `self.reach`. For `Role::Restart`
//!   and `Role::Fresh`, `begin` runs the caller's `vet` callback before any sequence write or connect.
//! - VET-COMPARES-LAYOUT: [`Plan::vet`] compares the volume record's layout with the plan's, reads no page and
//!   writes nothing. A shard's coverage pages are the fence's to judge, with the recovery sequences' own ends
//!   behind it. The storage's object slots and the index's limit of visible entries are both the layout's entry
//!   cap, so no plan a layout fits refuses a load for either count. An equal layout does not show that a warm
//!   load installs: the text of [`Plan::vet`] names the limits it leaves to the load.
//!
//! The storage is sized for a base page of
//! 4 KiB, and on a host of another page size the storage's initialization refuses. The plan rounds its metadata
//! prefix up to four units of 4 KiB, the root's largest unit, so the prefix is a whole number of blocks for an
//! atomic persistence unit of 4, 8 or 16 KiB, and for sealed metadata, whose blocks are 4 KiB. An atomic unit
//! that does not divide 16 KiB, one of 12 KiB among them, tiles a prefix only where the prefix's bytes happen
//! to be its multiple; for every other prefix the attach refuses the plan's volume, with a typed refusal and
//! no write. The plan keeps the configuration's `no_iommu` as it reads and hands it to the DMA policy of
//! [`Plan::dataplane`]: a host the configuration lists may run with no IOMMU, and no other host may. The plan
//! lays no mark of the boot and reads none: a start whose policy admits a host without an IOMMU keeps the
//! mark's rule (`bind::boot_mark`) ahead of its first hugepage.
//! [`Plan::of`] checks the storage initialization charge against the engine budget and the capture policy's side
//! list against a budget equal to the start's size.
//!
//! The plan builds no sequence arena, so the storage holds objects of one extent: the duties refuse a capture
//! policy over a storage that carries one, and a tenure that captures is what a warm restart needs.
//!
//! The plan refuses a reservation command count whose share of the command table, beside the attach shape's read
//! and metadata shares, leaves a write no slot, by the comparison the attach makes; a client count that the
//! write share so left does not cover, a write command for each client, by the comparison the owner's start
//! makes; and a reservation report above the storage driver's largest command, by the driver's own constant:
//! such a report can be issued on no device. A device that grants less than that command refuses, at its
//! attach, a report above its grant; that ceiling is the device's.
//!
//! The layout holds four checkpoint slots for every sizing, one above the format's least, and the records' rule
//! for a created volume holds it on the configuration's volume: a sizing on which four do not fit is refused,
//! and none plans with three. The capture policy has a 60-second ceiling. A pass is also due when the
//! suffix requests publication, when a cold open owes one, or a roll requests a pass; the policy
//! holds a pass to the storage's slot count and its side list to the entries the index admits.
//! A fresh tenure owes its first
//! publication from its open, whatever the ceiling (`Duties::settle`): its first pass starts at the open, and the
//! ceiling places each later pass. Its suffix opens behind that first publication, so a restart ahead of it opens
//! cold, with none of the tenure's objects. A change that lands inside the pass at the open ends that pass
//! unpublished. Where it lands ahead of the pass's first unit write, no slot is spent, and the retry starts one
//! view period behind that pass's end, since the ceiling is longer. Where it lands behind a unit write
//! the retry waits for the ceiling, as it does behind every pass at the open that wrote a unit and
//! did not publish, but for a start that a planned exit asks, which that wait does not hold. Either
//! retry holds the closed log required while it runs, and from its proof on until a Publish commits and the
//! open runs again.
//! A roll starts where the duties'
//! conditions of its start hold, among them, in the shard record, a suffix
//! of the tenure, but for two states the roll's start names: a Publish at the bound dropped it, or the log
//! stayed closed since the open. A roll that starts is the planned restart that ends the tenure, and the roll
//! cap of 10 seconds bounds each try of it: a roll that has not withdrawn the tenure inside the cap resumes the
//! tenure in place.
//! A fresh tenure that has named no checkpoint holds no suffix and stands in neither state, so it does
//! not roll either, whatever the record names.
//!
//! The delta region holds a block for each of four changes a key, no fewer than the 256 blocks of the suffix
//! bounds' margins, and for every sizing three blocks more, by which the root's unit
//! rounds the prefix up. With a one-nanosecond flush interval, the first poll after a block's first record seals the
//! block: the records that one poll gathers, or that wait behind a journal write in flight, share a block, and
//! one client's changes, a round trip apart, take a block each. A publication, an invalidation, an
//! eviction and an expiry are each a change, and each is recorded only behind the suffix's opening: the changes
//! of a fresh tenure ahead of its first publication take no block. At the bound a PUT ends as failed for
//! object pressure, and maintenance's removals are refused, until the tenure ends: by a roll, which is due 32
//! blocks ahead of the bound, where one starts, and otherwise by the process's stop. The next incarnation's log
//! opens behind a checkpoint of its own, which the capture policy starts for the publication the suffix asks,
//! and its tenure then holds the region's blocks again from the predecessor's end, as far as the shard's
//! sequence of blocks reaches; a case of this module holds a restart at the bound that takes a PUT again.
//! The ceiling stands where the warm attach's bounds
//! fit the start's budget, as the text on that charge above states.
//!
//! What the terms cost, and what stands open:
//!
//! - Maintenance reduces the owner's resident count to `min(S - F, (P - floor) / c)` objects of the largest size
//!   its storage places. `S` is the layout's entry count. `F` is the free-slot floor `min_free_slots`: the greater
//!   of the slots above `keys_max`, and the device kind's share of `keys_max + SPARE` plus the slots that removals
//!   hold (`free_slots`). On NVMe, `Storage::follow_fills` can raise the free-slot reserve when the fill rate calls
//!   for more slots than the mark. `S - F` is at most `keys_max`. The index
//!   admits an entry for each object slot, and the free-slot floor limits the volume's growth at its keys.
//!   Maintenance evicts for slot headroom while `free_slots + filling_slots + in_flight < min_free_slots`.
//!   The placeable ceiling is the storage's count for the empty payload,
//!   `P` counts payload units,
//!   the floor is the low-unit mark, and `c` is the units of the largest object's first extent, which is that
//!   object: each resident of `c` units lowers the free units by `c`, and maintenance looks for
//!   a victim while the sum of free units and units from evictions in flight is below the low-unit mark.
//!   Maintenance also evicts while the longest free run is below the
//!   storage's kept run, so maintenance can evict even when free units meet the low-unit mark. The lab
//!   configuration keeps its 1,024 keys, and a volume whose units bind first keeps fewer than its
//!   keys: `object_bytes` is one object's cap and `keys_max` the configured key count, which sizes the layout's
//!   entries, its delta region and the free-slot floor, and the plan holds no volume to the product of the two.
//!   While eviction is blocked, the resident object count can exceed `min(S - F, (P - floor) / c)`.
//!   A lease keeps its object resident, and a tenure blocks eviction when its journal reaches its bound. A fresh
//!   tenure ahead of its first publication records no removal and evicts, but for two spans in which a capture
//!   pass holds the suffix required ahead of its opening, and a removal is refused: a pass behind one that an
//!   unrecorded change released, and the time from a pass's proof to the log's opening.
//! - The plan rejects a sizing when the bound is zero. When the unit term is zero, one resident of `c` units
//!   leaves fewer free units than the floor requires.
//!   The check tests whether the free-unit floor holds with one maximum-size object resident.
//! - An eviction's victim must fit the allowance
//!   beside the units already retired and one unit more while any unit is retired, and one that does not keeps
//!   the eviction's hand until storage reclaims the retired units.
//! - The structural floor sets the low-unit mark.
//! - [`Plan::owner`] governs starts initiated by the plan.
//! - No run on a device has shown the terms.

use std::cmp::Ordering;
use std::fmt;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::time::Duration;

use super::config::Config;
#[cfg(any(test, feature = "measure"))]
pub(crate) use super::duties::{Ahead, blocks_let_in, publish_ahead_due};
use super::duties::{Composes, Filed, Periods};
use super::incarnation::{PassShape, Serving};
use super::inputs::Inputs;
use super::lane::Plane;
use super::supervise::{SPACED_NAME, spaced_of};
use crate::bind::{NvmeBinding, identity_reach, share};
use crate::failover::bounds::Bounds;
use crate::failover::identity::{DRIVE_DIGITS, Split};
use crate::failover::planned::Deadline;
use crate::failover::poll::Holder;
use crate::failover::records::{
    Layout, MAX_CHAIN, MAX_ROOT_UNIT, NamedCheckpoint, Reach, ShardRecord, Suffix, UNIT_ENTRIES,
    VolumeRecord, delta_blocks, prefix_floor, slot_units,
};
use crate::index::{IndexConfig, Ratio, ShardLimits, ValidatedIndex, shard_room};
use crate::native::hosted::{UPLOAD_ATTEMPTS, UPLOAD_RETRY_US};
use crate::native::{
    Burst, DataplaneConfig, DmaPolicy, EgressReader, Port, SOURCE_PORTS, Station, Wire,
};
use crate::net::ownership::Shard;
use crate::net::{
    Caps, EndpointConfig, FRAGMENT_LEN, FollowConfig, GET_WINDOW, OwnerConfig, PutConfig,
    SMALL_FRAGMENTS, ServeConfig,
};

use crate::storage::begin_most;
use crate::storage::checkpoint::{
    PER_UNIT, READ_LEN, SlotReader, SuffixBounds, SuffixLimits, WINDOWS, removes_a_block,
};
use crate::storage::device::{MAX_COMMAND, kind_block_write};
use crate::storage::page_coverage::loaded_within;
use crate::storage::portable::{ProviderShape, StartClock, StartReading};

use crate::storage::{
    AttachShape, BufferConfig, CaptureConfig, CapturePolicy, Cleanup, ClockContract, ClockScale,
    CpuSet, DriverGrant, EXTENT_PAYLOAD, EngineBudget, FeedContract, Follows, HostGrant, HostShare,
    HugepageSize, IO_UNIT, KeptBytes, KindFacts, LoadLimits, NextStart, NodeMask, PUTS_MAX,
    PUTS_MOST, PhysicalClock, PlacementConfig, Platform, PoolKind, PoolSpec, REPORT_SERVICE_US,
    RecordConfig, RecoveryLimits, ReportShare, ReservationLimits, Rest, RunBounds, SHARE_UNITS,
    SMALL_EXTENT, SMALL_UNITS, ServingClock, ShapeRefusal, Shaped, Slice, SpdkConfig, Storage,
    StorageCharges, StorageConfig, TickConfig, ValidatedBufferConfig, ValidatedConfig,
    VolumeConfig, VolumeWatermarks,
};

/// The three keys of the configuration that size the storage.
const SIZING: [&str; 3] = ["volume_bytes", "keys_max", "object_bytes"];
/// Engine charge errors identify both the storage sizing keys and the budget key, `engine_bytes`.
const ENGINE: [&str; 4] = ["volume_bytes", "keys_max", "object_bytes", "engine_bytes"];
/// The key that sets the storage's engine memory limit.
const BUDGETED: [&str; 1] = ["engine_bytes"];
/// The key the volume's units are counted from.
const VOLUME: [&str; 1] = ["volume_bytes"];
/// The key the configured key count comes from, which sizes the layout's entries, its delta region and the
/// free-slot floor.
const KEYS: [&str; 1] = ["keys_max"];
/// The key the largest object's extents are counted from.
const OBJECT: [&str; 1] = ["object_bytes"];
const ENTRIES: [&str; 2] = ["keys_max", "object_bytes"];
/// The key the reservation pool is sized from: its buffers hold a report with a row for each registrant. Its
/// count is the command reserve, which no key of the configuration states, so a refusal of that count names no
/// key.
const RESERVATIONS: [&str; 1] = ["registrant_max"];
/// The keys the wire's addressing is built from; `client` stands for each `client.<n>`.
const WIRE: [&str; 2] = ["port", "client"];
/// The key the endpoint's peers are counted from, a peer for each `client.<n>`.
const CLIENTS: [&str; 1] = ["client"];
const OWNERS: [&str; 1] = ["owners"];

/// The inclusive metadata length cap of an object.
const METADATA_CAP: usize = 64;
/// An owner caches each object in one extent, so the body must leave room for `METADATA_CAP` bytes of metadata.
const OBJECT_LIMIT: u64 = EXTENT_PAYLOAD - METADATA_CAP as u64;
const EXTENTS: usize = (OBJECT_LIMIT + METADATA_CAP as u64).div_ceil(EXTENT_PAYLOAD) as usize;
const _: () = assert!(EXTENTS == 1);
/// The minimum delta layout uses [`SUFFIX_SMALL`].
pub(crate) const JOURNAL_MIN: u64 =
    2 * (SUFFIX_SMALL.step + SUFFIX_SMALL.margin) + SUFFIX_SMALL.limits.uncertified;
/// The minimum delta region size in blocks for [`SUFFIX`].
pub(super) const SUFFIX_REGION: u64 = 2 * (SUFFIX.step + SUFFIX.margin) + SUFFIX.limits.uncertified;
/// The changes of one tenure that the delta region is sized for, for each key of the configuration. Under [`SUFFIX`] a
/// block is sealed at the poll behind its first record, so one client's changes behind the suffix's opening take
/// a block each.
pub(crate) const CHANGES_A_KEY: u64 = 4;
/// The layout reserves capacity for `SPARE` objects beyond `keys_max`.
const SPARE: u32 = 64;
// A grant that states nothing of its volume counts the spare slots, which every layout keeps free.
const _: () = assert!(HostGrant::SPARE_SLOTS == SPARE);

/// When `Form::top` is true, the layout reserves `top(keys)` removal slots above `keys + SPARE`. The count is
/// the same on every device kind ([`AttachShape::rest_above`]).
fn top(keys: u64) -> u32 {
    let table = keys.saturating_add(u64::from(SPARE));
    let table = usize::try_from(table).unwrap_or(usize::MAX);
    u32::try_from(AttachShape::rest_above(table)).unwrap_or(u32::MAX)
}

/// A layout's form: the delta-block limit, and whether the slots of [`top`] stand above `keys_max + SPARE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Form {
    most: u64,
    top: bool,
}

impl Form {
    /// A start tries each limit of [`AttachShape::REGIONS`] with removal slots above the table, then each limit with
    /// removal slots within the table.
    fn admitted() -> impl Iterator<Item = Self> + Clone {
        let formed = |top| AttachShape::REGIONS.map(|most| Self { most, top });
        [formed(true), formed(false)].into_iter().flatten()
    }

    fn spare(self, keys: u64) -> u32 {
        match self.top {
            true => SPARE.saturating_add(top(keys)),
            false => SPARE,
        }
    }

    /// Returns the least `keys` for which `sum(keys) == objects`, or `None` if the search finds no exact match.
    fn keys(self, objects: u64) -> Option<u64> {
        let sum = |keys: u64| keys.saturating_add(u64::from(self.spare(keys)));
        let (mut low, mut high) = (0, objects);
        while low < high {
            let middle = low + (high - low) / 2;
            match sum(middle) < objects {
                true => low = middle + 1,
                false => high = middle,
            }
        }
        (sum(low) == objects).then_some(low)
    }
}
/// The retired allowance caps the REMOVE charge at `payload / ALLOWANCE_SHARE` to limit its contribution to the
/// low-unit mark on small volumes.
const ALLOWANCE_SHARE: u64 = 128;
/// Maintenance targets the greater of `slots - keys` and one free slot per `share` slots, where `share` is the
/// device kind's `AttachShape::free_slot_share`. The share-based target counts at most
/// `SLOT_SHARE * FREE_SLOTS_MOST` slots; `SLOT_SHARE` is the unmapped device's share.
const SLOT_SHARE: usize = AttachShape::free_slot_share(AttachShape::UNMAPPED);
const FREE_SLOTS_MOST: usize = 1024;
const ENGINE_WORDS: &str = "the engine budget is `engine_bytes`; the charge grows with the entry \
    cap, `keys_max` and the spare slots, and with the units of `volume_bytes`, so fewer keys or a \
    smaller `volume_bytes` lower it, and a workload that needs both as they are needs more than one owner or a \
    larger `engine_bytes`, which the host's memory bounds; on \
    one device a `volume_bytes` below the device's size is admitted, and the rest of the device then stays \
    unused";
/// The length of a packet receive buffer, a multiple of the record's chunk length.
const BUFFER_BYTES: u32 = 16_384;
const WARM_READS: u64 = 2;
const CHUNK: u32 = 8192;
/// The payload commands and bytes of one owner turn. Where a large record leaves in several commands, the turn
/// takes the commands of `COMMAND_BYTES` bytes.
const COMMANDS: usize = 8;
const COMMAND_BYTES: usize = 1 << 20;
/// The keys a shape's refusal names: the two rates stated of the volume, and the Report deadline the bound on
/// the command table is computed under.
const RATE: [&str; 3] = ["volume_iops", "volume_bytes_per_sec", "report_deadline_us"];
const STATED: [&str; 2] = [RATE[0], RATE[1]];
/// `WINDOW` sets the PUT window in fragments on `ebs` and `hdd`. The owner advertises [`GET_WINDOW`] as its session window.
const WINDOW: u32 = 16;
/// `UPLOADS` budgets `UPLOAD_US` microseconds for each small upload.
const UPLOAD_US: u64 = 600;
/// `UPLOADS` estimates concurrent uploads at [`Rest::OWNER_REMOVES`] fills per second and [`UPLOAD_US`] microseconds per upload.
const UPLOADS: u32 = (Rest::OWNER_REMOVES * UPLOAD_US / 1_000_000) as u32;
const _: () = assert!(PUTS_MAX <= UPLOADS && UPLOADS == 64 && UPLOAD_US < UPLOAD_RETRY_US);
const LOOKUP_TRIES: usize = 3;
const LOOKUP_WORK: usize = 1024;
const _: () = assert!(begin_most(PUTS_MOST as usize, LOOKUP_TRIES) <= LOOKUP_WORK);
const OUTRUN: (u64, u64) = (
    Rest::OWNER_REMOVES / 2,
    Rest::OWNER_REMOVES * 2 * IO_UNIT as u64,
);
/// `OWNER_FILLS` models one owner's fill rate in fills per second.
const OWNER_FILLS: u64 = 172_856;
const FULL_UPLOADS: u32 = 2 * UPLOADS;
const FULL: (u64, u64) = (OWNER_FILLS, OWNER_FILLS * 2 * IO_UNIT as u64);

/// When `follows` is `Follows::Stated`, both rates meet their [`FULL`] thresholds, and the largest object plus [`METADATA_CAP`] fits in one fragment, the upload limit is the clients' small put places, held between [`UPLOADS`] and [`FULL_UPLOADS`].
fn uploads(
    follows: Follows,
    (operations, bytes): (Option<u64>, Option<u64>),
    shaped: &Shaped,
    (clients, object_bytes): (usize, u64),
) -> u32 {
    let (Follows::Stated, Some(operations), Some(bytes)) = (follows, operations, bytes) else {
        return u32::MAX;
    };
    let one_fragment = object_bytes.saturating_add(METADATA_CAP as u64) <= u64::from(FRAGMENT_LEN);
    if one_fragment && operations >= FULL.0 && bytes >= FULL.1 {
        let clients = u32::try_from(clients.max(1)).unwrap_or(u32::MAX);
        let places = shaped.small_puts / clients.max(2);
        places.saturating_mul(clients).clamp(UPLOADS, FULL_UPLOADS)
    } else if operations >= OUTRUN.0 && bytes >= OUTRUN.1 {
        UPLOADS
    } else {
        u32::MAX
    }
}
const RECEIVE_WHOLE: (u32, u32) = (2_048, 1_056);
const RESERVE_UNITS: u64 = 1;
const WARM_AN_ENTRY: usize = 136;
/// What a warm load of a storage that shares tail pages holds beside [`WARM_AN_ENTRY`]: a word for each slot's page
/// and three for each entry's.
const WARM_A_MEMBER: usize = 32;
const CUT_AN_ENTRY: usize = 88;
const TERMS_MARGIN: usize = 32;
/// Shards of the index.
const SHARDS: usize = 1;
/// The most visible entries the shards admit in all at a depth of one overflow link.
const ONE_LINK: usize = 14_336;
/// The fewest buffers of the packet receive pool, which bound the port's receive ring, and the buffers of it
/// that the view keeps from data use. [`receive`] gives the pool's count.
const RECEIVE: (u32, u32) = (1024, 600);
/// Checkpoint slots of the volume's layout, one above the format's least.
pub(crate) const SLOTS: u64 = 4;
/// The capture policy's time ceiling, in nanoseconds of the turn clock.
pub(crate) const CAPTURE_CEILING_NS: u64 = 60_000_000_000;
/// Each checkpoint unit in a capture pass consumes two I/O units of the recovery I/O share.
const UNIT_SHARE: u64 = 2 * IO_UNIT as u64;

/// `unit_ns` returns the interval between capture unit writes, rounded up to whole nanoseconds. It treats `bytes`
/// as a rate in bytes per second, with a minimum of 1.
const fn unit_ns(bytes: u64) -> u64 {
    let bytes = if bytes == 0 { 1 } else { bytes };
    (UNIT_SHARE * 1_000_000_000).div_ceil(bytes)
}
/// `pass_ns` estimates the duration in nanoseconds of one capture pass over `objects` objects.
fn pass_ns(objects: u64, unit_ns: u64, slot_ns: u64) -> u64 {
    (pass_units(objects).saturating_mul(unit_ns)).saturating_add(objects.saturating_mul(slot_ns))
}

fn pass_units(objects: u64) -> u64 {
    objects.div_ceil(UNIT_ENTRIES).saturating_add(1)
}

#[derive(Debug, Clone, Copy)]
struct AskedRegion {
    objects: u64,
    pass_ns: u64,
    least: u64,
    by_rate: u64,
    region: u64,
    sealed: u64,
}

impl AskedRegion {
    fn of(config: &Config, mapped: Option<&NvmeBinding>) -> Self {
        let kind = mapped.map_or(AttachShape::UNMAPPED, |entry| entry.kind);
        let objects = config.keys_max;
        let pressed = unit_ns(AttachShape::pass_share_stated(kind, config.volume_bytes_per_sec).1);
        let pass_ns = pass_ns(objects, pressed, AttachShape::pass_slot_ns(kind));
        let rates = (config.volume_iops, config.volume_bytes_per_sec);
        let asks = |units| {
            AttachShape::new_delta_region(kind, rates, (pass_ns, units), config.volume_bytes)
        };
        Self {
            objects,
            pass_ns,
            least: AttachShape::least_region(kind),
            by_rate: asks(0),
            region: asks(pass_units(objects)),
            sealed: AttachShape::sealed_blocks(kind, rates),
        }
    }
}
/// The cap of a roll at the tenure's bound, in microseconds of the turn clock. A roll that has not withdrawn the
/// tenure inside it resumes the tenure in place.
pub(crate) const ROLL_US: u64 = 10_000_000;
// A cap of zero is the one value the cap's constructor refuses, and with it a start would hold no roll cap.
const _: () = assert!(ROLL_US > 0);
/// A capture pass can write at most this many entries within the roll cap.
const ROLL_PASS_ENTRIES: u64 = ROLL_US * 1_000 / unit_ns(AttachShape::SHARED_PASS.0) * UNIT_ENTRIES;
const _: () =
    assert!(unit_ns(AttachShape::SHARED_PASS.0) == 122_071 && ROLL_PASS_ENTRIES == 3_358_679);
/// When `record.standby` is `None`, `roll_starts` requires the tenure to have been open for at least `roll.least_us`
/// microseconds. `ROLL_LEAST_US` is 50 seconds; `CAPTURE_CEILING_NS` is 60 seconds.
pub(super) const ROLL_LEAST_US: u64 = 50_000_000;

/// The work of one storage poll of an owner whose shape is its kind's of today: 8 submits and 8 terminals.
/// [`Plan::tick`] gives a plan's own.
pub const TICK: TickConfig = TickConfig {
    submit_burst: 8,
    terminal_burst: 8,
    validate_bytes: 1 << 20,
};

/// The work of one storage poll under `shaped`, where `today` is the attach shape its kind holds with no stated
/// rate. A plan that keeps that shape polls as it did ([`TICK`]). A plan of another shape submits and takes as
/// many commands a poll as its table holds (POLL-TAKES-THE-TABLE).
///
/// A Report's terminal is applied by the poll that takes it, behind the terminals of the commands the device
/// ended ahead of it. The table's bound gives the device half the Report deadline less the Report's own
/// service to end those commands, and the polls that take their terminals count against the deadline beside
/// the device's time. Under a burst of the table's depth the driver's own pick is the one limit of a poll: the
/// native poll takes at most a quarter of a queue's entries a pick (`completion_cap` of
/// `storage/device/spdk/limits.rs`), 64 of the 256 of an `ebs` queue, so the terminals of a full table of 192
/// take three polls and a Report behind them is applied by the third. A poll of 8 terminals would apply it in
/// its twenty-fourth poll.
fn tick_of(shaped: &Shaped, today: AttachShape) -> TickConfig {
    if shaped.shape == today {
        return TICK;
    }
    let depth = u32::from(shaped.shape.table_depth);
    TickConfig {
        submit_burst: depth,
        terminal_burst: depth,
        ..TICK
    }
}

/// `tick` with its two bursts held to the table depth of `shaped` (LOWERED-FROM-THE-PLAN): the serving start
/// calls it with the lower shape of a driver that keeps fewer commands than the plan asked, whose table the
/// plan's bursts would pass.
pub(crate) fn lowered_tick(tick: TickConfig, shaped: &Shaped) -> TickConfig {
    tick.held_to(shaped.shape.table_depth)
}
const BUDGET: usize = 1 << 30;
const COVERAGE_SHARE: usize = 5;

/// Returns the maximum number of coverage entries that fit in `BUDGET / COVERAGE_SHARE` bytes.
pub const fn coverage_ceiling() -> u64 {
    const CEILING: usize = loaded_within(BUDGET / COVERAGE_SHARE);
    CEILING as u64
}
/// The intervals of one key a coverage page keeps.
pub const INTERVALS: usize = 4;
/// [`suffix_bounds`] uses [`SUFFIX`] with the device kind's `flush_ns` when `SUFFIX_REGION <= region < held`, where
/// `held` is the block requirement of the kind's row.
pub const SUFFIX: SuffixBounds = SuffixBounds {
    limits: SuffixLimits {
        flush_ns: 1,
        queue_blocks: 8,
        oldest_ns: 1 << 40,
        uncertified: 256,
        rest_ns: 50_000_000,
    },
    step: 256,
    margin: 128,
};
/// These bounds apply to delta regions of fewer than [`SUFFIX_REGION`] blocks.
pub(super) const SUFFIX_SMALL: SuffixBounds = SuffixBounds {
    limits: SuffixLimits {
        uncertified: 64,
        ..SUFFIX.limits
    },
    step: 64,
    margin: 32,
};

/// The device kind supplies the row's `uncertified` and `queue` limits through `AttachShape::suffix_uncertified` and
/// `AttachShape::suffix_queue`. With `step = uncertified` and `margin = uncertified / 2`, `suffix_bounds` returns
/// the row when `held <= region`, with `held = 2 * (step + margin) + uncertified` evaluated using saturating `u64`
/// arithmetic. Every result carries `flush_ns` and `rest_ns`.
pub(crate) fn suffix_bounds(
    (flush_ns, rest_ns): (u32, u32),
    (uncertified, queue, gathered): (u64, usize, u64),
    region: u64,
) -> SuffixBounds {
    let (step, margin) = (uncertified, uncertified / 2);
    let held = (step.saturating_add(margin).saturating_mul(2)).saturating_add(uncertified);
    let bounds = match (held <= region, SUFFIX_REGION <= region) {
        (true, _) => SuffixBounds {
            limits: SuffixLimits {
                queue_blocks: queue,
                uncertified,
                ..SUFFIX.limits
            },
            step,
            margin,
        },
        (false, true) if gathered > 1 => SuffixBounds {
            limits: SuffixLimits {
                queue_blocks: queue.min(SUFFIX.limits.uncertified as usize),
                ..SUFFIX.limits
            },
            ..SUFFIX
        },
        (false, true) => SUFFIX,
        (false, false) => SUFFIX_SMALL,
    };
    SuffixBounds {
        limits: SuffixLimits {
            flush_ns,
            rest_ns,
            ..bounds.limits
        },
        ..bounds
    }
}

/// The bounded-clock contract the volume records: smeared UTC, readings up to 10 ms wide and a 200 ppm writer
/// rate-error bound.
pub const CLOCK: ClockContract = ClockContract {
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
/// plan itself refused, the words are the plan's. A refusal of a value that no key sets names no key, and
/// prints as refused by no key of the configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    pub keys: &'static [&'static str],
    pub refusal: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (keys, refusal) = (self.keys.join(", "), &self.refusal);
        if self.keys.is_empty() {
            return write!(f, "refused, by no key of the configuration: {refusal}");
        }
        write!(f, "the values of {keys} are refused: {refusal}")
    }
}

fn refused(keys: &'static [&'static str]) -> impl Fn(String) -> Refused {
    move |refusal| Refused { keys, refusal }
}

fn counted(mapped: Option<&NvmeBinding>, owners: u8) -> Result<(), Refused> {
    let kind = mapped.map_or(AttachShape::UNMAPPED, |entry| entry.kind);
    let most = AttachShape::owners_most(kind);
    if owners <= most {
        return Ok(());
    }
    Err(refused(&OWNERS)(format!(
        "{owners} owners pass the {most} that share one device of kind `{kind}`"
    )))
}

/// The entry that owner `index` of `owners` is lent: the drive's own under the name of that owner's range.
pub(super) fn range_entry(
    mapped: Option<&NvmeBinding>,
    owners: u8,
    index: u8,
) -> Result<NvmeBinding, Refused> {
    counted(mapped, owners)?;
    let range = Split::new(owners, index)
        .zip(mapped)
        .and_then(|(split, drive)| {
            let volume = split.name(&drive.volume)?;
            Some(NvmeBinding {
                volume,
                ..drive.clone()
            })
        });
    range.ok_or_else(|| {
        refused(&OWNERS)(format!(
            "the mapped entry names no drive that splits into {owners} ranges: a drive of several owners \
             is named `vol-` and {DRIVE_DIGITS} digits, and its count is 2 to {}",
            Split::MOST
        ))
    })
}

/// Returns the calling thread's permitted CPUs other than the returned CPU, and that CPU. The returned CPU is the
/// one the thread runs on where its number is below the native environment's core limit, and the thread's lowest
/// permitted CPU below the limit otherwise.
///
/// # Errors
///
/// The words of a read that failed, of a thread that runs at or above the limit and is permitted no CPU below
/// it, and of a thread that is permitted no second CPU.
pub fn recovery_cpus() -> Result<(CpuSet, u32), String> {
    recovery_cpus_below(spdk_sys::RTE_MAX_LCORE)
}

/// [`recovery_cpus`] with `limit` as the native environment's bound on a core's number.
pub(crate) fn recovery_cpus_below(limit: u32) -> Result<(CpuSet, u32), String> {
    let mut cpus = CpuSet::current().map_err(|error| format!("recovery CPUs: {error}"))?;
    let owner =
        crate::soak::core_below(limit).map_err(|words| format!("recovery CPUs: {words}"))?;
    cpus.remove(owner as usize);
    if cpus.is_empty() {
        return Err(format!(
            "recovery CPUs: none apart from the owner's CPU {owner}"
        ));
    }
    Ok((cpus, owner))
}

/// The volume record's layout for `keys` keys whose largest object holds `largest` bytes: [`SLOTS`] checkpoint
/// slots for the entry cap and, beyond them, a delta block for each of [`CHANGES_A_KEY`] changes a key, held
/// between [`JOURNAL_MIN`] and `most`, rounded up to the root's unit. The rounding adds three blocks for
/// every sizing: the slots end one unit past a multiple of the root's four, and the blocks asked are a multiple
/// of four.
fn layout(keys: u64, largest: u64, spare: u32, most: u64) -> Result<Layout, String> {
    let extents = largest.div_ceil(EXTENT_PAYLOAD);
    let cap = (keys.checked_add(u64::from(spare)))
        .and_then(|objects| objects.checked_mul(extents))
        .ok_or("the entry cap passes its type")?;
    let entries = u32::try_from(cap).map_err(|_| "the entry cap passes its type")?;
    let floor = prefix_floor(SLOTS, cap).ok_or("the entry cap has no prefix floor")?;
    let slot = u32::try_from(slot_units(cap)).map_err(|_| "the slot's units pass their type")?;
    let journal = (keys.saturating_mul(CHANGES_A_KEY))
        .min(most)
        .max(JOURNAL_MIN);
    let units = (floor.checked_add(journal))
        .and_then(|units| units.checked_next_multiple_of(MAX_ROOT_UNIT / IO_UNIT as u64))
        .ok_or("the metadata prefix passes its type")?;
    Ok(Layout {
        units,
        slots: SLOTS as u32,
        slot_units: slot,
        entries,
    })
}

/// The capture policy's configuration for a storage of `slots` object slots, whose index admits an entry for
/// each. The slot bound is the pool's own count, which a pass's start holds the pool to. A pass checkpoints the
/// published objects, of which the index admits `slots`, and the side list holds an entry and a word for each
/// of them, so the duties' rule that the side list covers a pass's snapshot holds and no removal ahead of a
/// pass's cursor overflows it. A pass is due on the time ceiling, for a publication the suffix asks or a cold
/// open owes, which the duties count as the byte trigger, and where a roll asks its start. The duties feed the
/// byte trigger no changed
/// bytes, so it stands at its type's bound.
pub(crate) fn capture(slots: usize, (paced, pressed): (u64, u64)) -> CaptureConfig {
    CaptureConfig {
        n_max: slots,
        slot_bound: slots,
        byte_trigger: u64::MAX,
        time_ceiling_ns: CAPTURE_CEILING_NS,
        paced_unit_ns: unit_ns(paced),
        fast_unit_ns: unit_ns(pressed),
        decision_ns: 1,
        max_removals_per_second: 1,
        q_cap: slots,
        extent_words: slots,
    }
}

fn carried(layout: &Layout, (paced, fast): (u64, u64)) -> Option<u64> {
    let region = delta_blocks(layout);
    let filled = |blocks: u64, interval: u64| {
        let pass_ns = u64::from(layout.slot_units).checked_mul(interval)?;
        blocks.checked_mul(1_000_000_000)?.checked_div(pass_ns)
    };
    let middle = fast.checked_mul(2)?;
    match middle < paced {
        true => filled(region / 4, middle)?.checked_add(filled(region / 4, fast)?),
        false => filled(region / 2, fast),
    }
}

/// The read windows the plan funds for a warm load at the attach shape's `buffer_bytes`: those of one
/// [`READ_LEN`], and no fewer than [`WARM_READS`]. A warm load reads its checkpoint and its suffixes in windows
/// of one maintenance buffer.
fn warm_windows(buffer_bytes: u32) -> usize {
    (READ_LEN / u64::from(buffer_bytes)).max(WARM_READS) as usize
}

/// The recovery limits of a volume of `slots` slots and `payload` payload units, on `cpus`: room for the charges
/// of the warm load's [`warm_windows`] of `buffer_bytes` each, and for its guard, which holds a bit for each slot and
/// each payload unit in words of 64.
pub(crate) fn recovery(
    cpus: CpuSet,
    slots: usize,
    payload: usize,
    (buffer_bytes, share): (u32, u64),
    owners: u8,
) -> Result<RecoveryLimits, String> {
    let guard = (slots.div_ceil(64).checked_add(payload.div_ceil(64)))
        .and_then(|words| words.checked_mul(8));
    let guard = guard.ok_or_else(|| {
        format!(
            "the warm load's guard for {slots} object slots and {payload} payload units passes its type"
        )
    })?;
    let jobs = (WINDOWS + 2) as u32;
    let (funded, output_bytes) = windows(buffer_bytes);
    Ok(RecoveryLimits {
        cpus,
        helpers: 2,
        jobs,
        input_bytes: guard.saturating_add(funded),
        output_bytes,
        adopt: jobs,
        io: HostShare {
            bytes: share.saturating_mul(u64::from(owners)),
            interval: 1_000_000,
            owners: u32::from(owners),
        },
    })
}

/// Returns the input bytes beyond the guard and the output bytes that fund the warm load's [`warm_windows`] of
/// `buffer_bytes` each.
fn windows(buffer_bytes: u32) -> (usize, usize) {
    let window = (buffer_bytes as usize).min(READ_LEN as usize);
    let funded = warm_windows(buffer_bytes) * window;
    (funded, funded.saturating_mul(24))
}

fn warm_terms(
    layout: &Layout,
    payload: usize,
    guard: usize,
    buffer_bytes: u32,
    (side, backing, place, queue): (usize, usize, usize, usize),
    tails: bool,
) -> Option<usize> {
    let entries = layout.entries as usize;
    let limits = LoadLimits {
        payload_start: 0,
        payload_end: payload as u64,
        reserve_units: RESERVE_UNITS,
        slot_count: entries,
        n_max: entries,
        record_chunk_len: CHUNK,
        extents: EXTENTS,
        tails,
    };
    let named = NamedCheckpoint {
        units: layout.slot_units,
        ..NamedCheckpoint::default()
    };
    let blocks = delta_blocks(layout);
    let quarter = blocks / MAX_CHAIN as u64;
    let chain: [Suffix; MAX_CHAIN] = std::array::from_fn(|at| {
        let start = at as u64 * quarter;
        let end = match at + 1 == MAX_CHAIN {
            true => blocks,
            false => start + quarter,
        };
        Suffix {
            session: at as u64 + 1,
            start,
            certified: end,
            end,
        }
    });
    let held = (
        u64::from(buffer_bytes).min(READ_LEN),
        warm_windows(buffer_bytes),
    );
    let read = SlotReader::estimate(layout, (named, 0, &chain), (&limits, SHARDS), held).ok()?;
    let (an_entry, pages) = match tails {
        true => (WARM_AN_ENTRY + WARM_A_MEMBER, payload.div_ceil(8)),
        false => (WARM_AN_ENTRY, 0),
    };
    let terms = (entries.checked_mul(an_entry))
        .and_then(|install| install.checked_add(pages))
        .and_then(|sum| sum.checked_add(read))
        .and_then(|sum| sum.checked_add(guard.checked_mul(2)?))
        .and_then(|sum| sum.checked_add(side))
        .and_then(|sum| sum.checked_add(backing))
        .and_then(|sum| sum.checked_add(place))
        .and_then(|sum| sum.checked_add(queue))
        .and_then(|sum| sum.checked_add(BUDGET / COVERAGE_SHARE))?;
    terms.checked_add(terms / TERMS_MARGIN)
}

fn pass_bytes(layout: &Layout) -> Option<usize> {
    let copy = (layout.entries as usize).checked_mul(CUT_AN_ENTRY)?;
    let stage = (layout.slot_units as usize).checked_mul(PER_UNIT)?;
    let sum = copy.checked_add(stage)?;
    sum.checked_add(sum / TERMS_MARGIN)
}

fn arena_of<'p>(storage: &ValidatedConfig, pools: &'p [PoolSpec]) -> BufferConfig<'p> {
    BufferConfig {
        hugepage: HugepageSize::TwoMiB,
        nodes: storage.volume().nodes,
        pools,
    }
}

/// The request counts an owner's endpoint takes from a shape's GETs and PUTs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Requests {
    gets: u32,
    puts: u32,
    small_puts: u32,
    own_gets: u32,
    common_gets: u32,
    /// GETs of one session.
    session_gets: u32,
    /// PUTs of one client.
    peer_puts: u32,
    peer_small_puts: u32,
    session_puts: u32,
    /// Payload commands of one turn.
    commands: usize,
}

impl Requests {
    /// # Errors
    ///
    /// `of` returns a message when a client's share of a nonzero count is zero. The message names the client
    /// count, the smallest nonzero count and the most clients it admits.
    fn of(shaped: &Shaped, clients: usize, uploads: u32) -> Result<Self, String> {
        let (gets, large, small) = (shaped.gets, shaped.puts, shaped.small_puts);
        let parts = u32::try_from(clients.max(2)).unwrap_or(u32::MAX);
        let classes = [("GETs", gets), ("large PUTs", large), ("small PUTs", small)];
        let held = classes.into_iter().take(2 + usize::from(small > 0));
        let least = held.min_by_key(|(_, places)| *places);
        if let Some((class, places)) = least.filter(|(_, places)| *places < parts) {
            // One client takes `places / 2`, so one place admits zero clients.
            let most = if places < 2 { 0 } else { places };
            return Err(format!(
                "{clients} clients pass the {places} {class} of an owner that holds {gets} GETs, {large} large \
                 PUTs and {small} small PUTs: each client holds a place of each class, so these counts admit \
                 {most} clients"
            ));
        }
        let (own_gets, common_gets, session_gets) = if clients <= 1 {
            (gets, 0, gets)
        } else {
            let own = (gets / parts).div_ceil(2);
            let common = gets - parts * own;
            (own, common, own + common)
        };
        let peer_puts = large / parts + small / parts;
        let each = uploads / u32::try_from(clients.max(1)).unwrap_or(u32::MAX);
        Ok(Self {
            gets,
            puts: large + small,
            small_puts: small,
            own_gets,
            common_gets,
            session_gets,
            peer_puts,
            peer_small_puts: small / parts,
            session_puts: peer_puts.min(each),
            commands: match shaped.read_buffer_bytes < shaped.shape.buffer_bytes {
                true => COMMANDS.max(COMMAND_BYTES / shaped.read_buffer_bytes.max(1) as usize),
                false => COMMANDS,
            },
        })
    }

    /// The owner's `request_slots`.
    fn slots(&self) -> u32 {
        self.gets + self.puts
    }

    /// The request slots a session gets.
    fn session(&self) -> u32 {
        self.session_gets + self.session_puts
    }

    /// `config` with every count that follows the GETs and the PUTs set from these: the table's slots, a
    /// client's share and its PUT places, a session's slots, the reply ring, the PUT caps and the followers.
    fn counted(&self, config: OwnerConfig) -> OwnerConfig {
        OwnerConfig {
            caps: Caps {
                slots: self.session(),
                ..config.caps
            },
            serve: ServeConfig {
                slots: self.session(),
                replies: self.slots(),
                ..config.serve
            },
            request_slots: self.slots(),
            peer_requests: self.own_gets + self.peer_puts,
            peer_put_reserve: self.peer_puts,
            common_gets: self.common_gets,
            put: PutConfig {
                puts: self.puts,
                peer_puts: self.peer_puts,
                small_puts: self.small_puts,
                peer_small_puts: self.peer_small_puts,
                run_waiters: self.puts,
                commands: self.commands,
                ahead: match config.put.ahead {
                    0 => 0,
                    _ => 1 + self.session_puts,
                },
                ..config.put
            },
            follow: FollowConfig {
                followers: self.gets,
                peer_followers: self.session_gets,
                ..config.follow
            },
            ..config
        }
    }
}

/// The client-count refusal ends with the configuration keys that set the counts.
fn counts_follow(rated: bool) -> &'static str {
    if rated {
        "the configuration's `client.<n>` lines are the clients, and on `ebs` its `volume_iops` and \
         `volume_bytes_per_sec` set the GETs and the large PUTs"
    } else {
        "the configuration's `client.<n>` lines are the clients, and the GETs and the PUTs are those of the \
         device's kind, which no key sets"
    }
}

fn owner(endpoint: u32, requests: &Requests, batch: u32) -> OwnerConfig {
    requests.counted(OwnerConfig {
        endpoint,
        caps: Caps {
            slots: 0,
            window: GET_WINDOW,
        },
        serve: ServeConfig {
            retry_us: 2_000,
            attempts: 50,
            linger_us: 50_000,
            rate_per_sec: 10_000_000,
            burst: 64,
            slots: 0,
            replies: 0,
            max_wait_us: 30_000_000,
        },
        batch,
        lookup_retries: LOOKUP_TRIES,
        lookup_work: LOOKUP_WORK,
        request_slots: 0,
        peer_requests: 0,
        get_reserve: 1,
        peer_get_reserve: 1,
        peer_put_reserve: 0,
        common_gets: 0,
        maintain_work: 0,
        caller_maintains: false,
        maintain_by_marks: false,
        held_uploads: 0,
        put: PutConfig {
            puts: 0,
            peer_puts: 0,
            small_puts: 0,
            peer_small_puts: 0,
            run_waiters: 0,
            run_wait_us: u64::from(UPLOAD_ATTEMPTS) * UPLOAD_RETRY_US,
            get_backlog: u32::MAX,
            commands: 0,
            command_bytes: COMMAND_BYTES,
            window: WINDOW,
            copy_bytes: ((batch + 1) * FRAGMENT_LEN) as usize,
            publish_tries: 4,
            publish_work: 1 << 12,
            ahead: 0,
            ahead_large: 0,
        },
        follow: FollowConfig {
            followers: 0,
            fill_followers: 2,
            peer_followers: 0,
            wake: 4,
        },
    })
}

/// `config` with the request counts of `shaped` for `clients` clients in the place of its own
/// (LOWERED-FROM-THE-PLAN). The serving start calls it where its driver keeps fewer commands than the plan
/// asked, with the shape its gate derived under the driver's answer.
///
/// # Errors
///
/// `lowered` returns the message of [`Requests::of`] when `shaped` leaves a client's share of a nonzero count at
/// zero.
pub(super) fn lowered(
    config: OwnerConfig,
    shaped: &Shaped,
    clients: usize,
) -> Result<OwnerConfig, String> {
    let each = config
        .caps
        .slots
        .saturating_sub(config.follow.peer_followers);
    let uploads = each.saturating_mul(u32::try_from(clients.max(1)).unwrap_or(u32::MAX));
    Ok(Requests::of(shaped, clients, uploads)?.counted(config))
}

pub(crate) fn maintain_work<P: Platform>(storage: &Storage<P>, multiple: u32) -> usize {
    storage.maintain_steps(multiple as usize)
}

/// `config` with the maintenance watermarks of an owner whose PUT cap is `puts`, over `keys` keys, validated.
///
/// The low-unit mark is the structural floor the storage states for that cap and that allowance, found by the
/// procedure that floor's own text gives a deployer ([`ValidatedConfig::structural_floor`]), which the storage
/// holds as text and as no function.
///
/// The retired allowance holds `rest.units` above the greater of the PUT cap's charge and the charge of the
/// REMOVE records of two log commands of `gathered` blocks each. The free-slot floor is the greater of the spare
/// slots, `config.volume.slot_count - keys`, and the kind's share of the slots with `rest.slots` above it.
pub(crate) fn watermarked(
    mut config: StorageConfig,
    (keys, above): (usize, usize),
    (requests, puts): (u32, (u32, u32)),
    (share, gathered): (usize, u64),
    rest: Rest,
) -> Result<(StorageConfig, ValidatedConfig), String> {
    let refused = |error| format!("storage config: {error:?}");
    let (large, small) = puts;
    let bare = config.validate().map_err(refused)?;
    let largest = bare.largest_geometry().total_units();
    let payload = bare.geometry().payload_units();
    let charges = |units: Option<u64>| units?.checked_mul(2)?.checked_add(1);
    let promised = u64::from(large)
        .checked_mul(largest)
        .zip(u64::from(small).checked_mul(largest.min(SMALL_UNITS)))
        .and_then(|(large, small)| large.checked_add(small));
    let removed = removes_a_block()
        .checked_mul(gathered)
        .and_then(|objects| objects.checked_mul(largest));
    let retired = charges(promised)
        .zip(charges(removed))
        .map(|(puts, blocks)| puts.max(blocks.min(payload / ALLOWANCE_SHARE)))
        .and_then(|units| units.checked_add(rest.units));
    let apart = (u64::from(requests) + 1).checked_mul(largest);
    let slots = config.volume.slot_count;
    let free = (slots.checked_sub(above))
        .and_then(|table| free_slots(table, keys, share, rest.slots))
        .zip(slots.checked_sub(keys))
        .map(|(floor, spare)| floor.max(spare));
    let (Some(retired_units), Some(apart_units), Some(min_free_slots)) = (retired, apart, free)
    else {
        return Err("a maintenance term passes its type".to_owned());
    };
    let marks = |low_units| VolumeWatermarks {
        low_units,
        min_free_slots,
        retired_units,
        apart_units,
        read_units: largest,
        spare_rights: 1,
    };
    config.volume.maintenance = Some(marks(bare.placeable_ceiling()));
    let floor = (config.validate().map_err(refused)?)
        .structural_floor_classed(large, small)
        .map_err(refused)?;
    config.volume.maintenance = Some(marks(floor));
    let validated = config.validate().map_err(refused)?;
    let beside = validated.free_beside_largest();
    if beside < floor {
        return Err(format!(
            "the sizing keeps no object of the largest size its storage places at rest: beside one such object \
             {beside} units of the payload are free, under the low-unit mark of {floor}, so \
             maintenance evicts it once its lease ends"
        ));
    }
    Ok((config, validated))
}

/// The slots `kept` for a kind's removals stand inside the spare slots where those hold them, and at least one slot
/// stands above them, which [`Storage::rest_until_certified`] asks for.
fn free_slots(slots: usize, keys: usize, share: usize, kept: usize) -> Option<usize> {
    let shared = slots.min(SLOT_SHARE * FREE_SLOTS_MOST) / share.max(1);
    (slots.checked_sub(keys))
        .zip(shared.max(1).checked_add(kept))
        .map(|(spare, floor)| spare.max(floor))
}

const KEPT_PAGES: usize = 2;
const AMPLE_ENGINE: u64 = 1 << 48;

fn every_place(configured: &StorageConfig, total: usize) -> u64 {
    let volume = &configured.volume;
    let places = volume
        .slot_count
        .saturating_mul(volume.kept_bytes.place_bytes());
    (total.saturating_add(KEPT_PAGES * configured.page_size)).saturating_add(places) as u64
}

/// `keeping` reserves two pages beyond `total` and sizes `volume.kept_tails` at one place per [`KeptBytes::place_bytes`] of remaining budget, capped at `storage.volume().slot_count`. It returns the candidate only if the count is positive, the configuration validates, and the engine budget accepts the recomputed charge including `index`; otherwise it returns `(configured, storage)`.
pub(crate) fn keeping(
    configured: StorageConfig,
    storage: ValidatedConfig,
    index: &ValidatedIndex,
    total: usize,
) -> (StorageConfig, ValidatedConfig) {
    let room = (storage.engine_budget().limit()).saturating_sub(total);
    let spare = room.saturating_sub(KEPT_PAGES * storage.page_size());
    let places =
        (spare / configured.volume.kept_bytes.place_bytes()).min(storage.volume().slot_count);
    let mut kept = configured;
    kept.volume.kept_tails = places;
    let fits = kept.validate().ok().filter(|validated| {
        let charges = StorageCharges::of(validated, Some(index)).ok();
        let total = charges.and_then(|charges| charges.total());
        total.is_some_and(|total| validated.engine_budget().charge(total).is_ok())
    });
    match fits {
        Some(validated) if places > 0 => (kept, validated),
        _ => (configured, storage),
    }
}

/// `limit` counts visible entries per shard. The return value counts overflow links per chain.
///
/// The sizing model assumes `B = next_power_of_two(ceil(N / 7))` base buckets for `N` visible entries per shard,
/// `14 * (1 + D)` pairs per chain of depth `D`, and `N` keys placed independently and uniformly, so that one base
/// bucket receives `Bin(N, 1 / B)` keys. Under that model `B * P(Bin(N, 1 / B) > 14 * (1 + D))` bounds the
/// probability that some chain of a full shard receives more keys than it has pairs: `8.8e-7` at depth 1 for
/// `N = 14336`, `1.8e-6` at depth 1 for `N = 28672`, and `1.1e-14` at depth 2 for `N = 1835008`.
fn links(limit: usize) -> usize {
    if limit.saturating_mul(SHARDS) > ONE_LINK {
        2
    } else {
        1
    }
}

/// The index's validated configuration over `storage`: [`SHARDS`] shards that admit as many visible entries
/// each as `storage` holds object slots, with `fills` fill records, one for each PUT of the plan's shape: a PUT
/// takes one at its BEGIN, and maintenance returns it behind the fill. A tenure bounds the history a later load
/// replays by its slots, so an index of fewer entries would refuse a load that its own layout admits; with the
/// two counts equal, no plan a layout fits refuses a load for its index's limit of visible entries.
fn index(storage: &ValidatedConfig, fills: usize) -> Result<ValidatedIndex, String> {
    let (limits, fills) = shards(storage, fills);
    (shard_config(&limits, &fills).validate(storage))
        .map_err(|error| format!("index config: {error:?}"))
}

fn shards(storage: &ValidatedConfig, fills: usize) -> ([usize; SHARDS], [usize; SHARDS]) {
    let room = shard_room(storage.volume().slot_count, SHARDS);
    ([room; SHARDS], [fills; SHARDS])
}

fn shard_config<'a>(limits: &'a [usize; SHARDS], fills: &'a [usize; SHARDS]) -> IndexConfig<'a> {
    IndexConfig {
        shards: ShardLimits::Explicit(limits),
        load: Ratio {
            numerator: 1,
            denominator: 2,
        },
        overflow: Ratio {
            numerator: 1,
            denominator: 1,
        },
        depth: links(limits[0]),
        batch_max: 4,
        fills,
    }
}

/// The values one start is built from (BUILT-BEFORE-ACCESS).
#[derive(Debug, Clone)]
pub struct Plan {
    /// The one result of the attach shape's rule for the plan's kind, its driver's expected grant and the
    /// plan's own: the storage's read shares, the command table, the arena's buffers and the endpoint's GETs
    /// and PUTs are all this value's.
    shaped: Shaped,
    /// The host's grant the rule was handed, which the serving gate is handed again.
    grant: HostGrant,
    /// The work of one storage poll under `shaped`.
    tick: TickConfig,
    reach: Reach,
    queue_pairs: u32,
    short_open_writes: Option<u32>,
    /// A whole-drive `DeviceKind::Nvme` plan rejects volume names that identify a `Split`.
    local: bool,
    range: Option<(Split, Slice)>,
    layout: Layout,
    /// The storage's validated configuration, with the maintenance watermarks [`Plan::owner`] holds a storage
    /// to and the node mask the arena is placed on.
    storage: ValidatedConfig,
    /// The index's validated configuration: [`SHARDS`] shards of a visible entry for each object slot of the
    /// storage, with a fill record for each PUT of the shape.
    index: ValidatedIndex,
    pools: Vec<PoolSpec>,
    /// The owner's base port, which the wire's constructor judged with the clients' addresses.
    port: u16,
    peers: Vec<(Ipv4Addr, u16)>,
    hugepages: PathBuf,
    /// Whether the configuration puts its host on the no-IOMMU allowlist, for the dataplane's DMA policy.
    no_iommu: bool,
    pub(crate) owner: OwnerConfig,
    /// The capture policy's configuration, which the policy's constructor judged on an unspent budget of the
    /// start's size.
    capture: CaptureConfig,
    /// Validating `configured` produced `storage`.
    configured: StorageConfig,
    bounds: Bounds,
    limits: ReservationLimits,
    allowance: usize,
    headroom: usize,
    budgets: u64,
    checks: Checks,
    suffix: SuffixBounds,
    /// The slots one walk turn of a capture pass visits.
    walk_slots: u32,
    /// The interval between the units of a pass that nothing waits for, 0 where it is the paced one.
    spread_unit_ns: u64,
    rest: Rest,
    /// Maintenance reserves up to `(slots - above) / Rest::SHARE` free slots when the device kind has `follows_fills` and
    /// `rest != Rest::NONE`; otherwise the limit is 0.
    slots_most: usize,
    keeps: bool,
    writes_tails: bool,
    every_place: u64,
    charged: u64,
    region: (Form, AskedRegion),
}

impl Plan {
    /// `laid` returns `None` if `object_bytes` exceeds `OBJECT_LIMIT`, its `usize` conversion fails, adding
    /// `METADATA_CAP` overflows, or `layout` returns an error.
    fn laid(config: &Config, form: Form) -> Option<Layout> {
        let largest = (usize::try_from(config.object_bytes).ok())
            .filter(|_| config.object_bytes <= OBJECT_LIMIT)?
            .checked_add(METADATA_CAP)?;
        let spare = form.spare(config.keys_max);
        layout(config.keys_max, largest as u64, spare, form.most).ok()
    }

    /// `free` computes the free-slot floor of the layout with removal slots within the table.
    fn free(config: &Config, share: usize, most: u64) -> Option<u32> {
        let layout = Self::laid(config, Form { most, top: false })?;
        let keys = usize::try_from(config.keys_max).ok()?;
        u32::try_from(free_slots(layout.entries as usize, keys, share, 0)?).ok()
    }

    fn takes_stated(config: &Config, mapped: Option<&NvmeBinding>) -> Result<(), Refused> {
        let kind = mapped.map_or(AttachShape::UNMAPPED, |entry| entry.kind);
        let stated = config.volume_iops.is_some() || config.volume_bytes_per_sec.is_some();
        if stated && !AttachShape::takes_rate(kind) {
            return Err(refused(&STATED)(format!(
                "a volume of kind {kind} takes no stated rate: the two keys move no count of its plan; take \
                 both keys out of the configuration, and the owner starts with the shape of its kind"
            )));
        }
        Ok(())
    }

    /// The plan an owner starts with over `mapped`: [`Plan::of`], for a configuration that states no rate of
    /// its volume and for one whose device is of the kind that takes a stated rate.
    ///
    /// # Errors
    ///
    /// The two keys of the volume's rate, in the plan's words, for a configuration that states either over a
    /// device whose kind takes none (`AttachShape::takes_rate`): the rule's own answer there moves no count,
    /// so the start refuses the statement. Then each refusal of [`Plan::of`].
    pub fn starting(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
    ) -> Result<Self, Refused> {
        Self::takes_stated(config, mapped)?;
        Self::of(config, recovery, mapped)
    }

    pub fn of_owner(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
        index: u8,
    ) -> Result<Self, Refused> {
        let owners = config.owners;
        counted(mapped, owners)?;
        let Some(own) = config.owner(index) else {
            return Err(refused(&OWNERS)(format!(
                "owner {index} is none of the {owners} owners, or its endpoint number passes 32 bits"
            )));
        };
        if owners == 1 {
            return Self::starting(&own, recovery, mapped);
        }
        let range = range_entry(mapped, owners, index)?;
        Self::takes_stated(&own, Some(&range))?;
        Self::of_range(&own, recovery, &range)
    }

    fn whole(config: &Config, mapped: Option<&NvmeBinding>) -> Result<(), Refused> {
        let owners = config.owners;
        counted(mapped, owners)?;
        if owners != 1 {
            return Err(refused(&OWNERS)(format!(
                "{owners} owners share the device, each over a range of its own, and this plan is one \
                 owner's over the whole device"
            )));
        }
        Ok(())
    }

    /// Returns the plan of `config` for a volume whose record holds the layout `recorded`. The plan uses the
    /// delta-block limit under which `config` lays out `recorded`.
    ///
    /// # Errors
    ///
    /// `recorded` refuses a rate stated of a kind that takes none, as [`starting`](Self::starting) does, and
    /// propagates errors from `regioned`. It returns a refusal under the entry cap's two keys when no
    /// delta-block limit the device kind admits lays out `recorded` for `config`.
    pub fn recorded(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
        recorded: &Layout,
    ) -> Result<Self, Refused> {
        Self::takes_stated(config, mapped)?;
        Self::whole(config, mapped)?;
        let stated =
            Form::admitted().find(|form| Self::laid(config, *form).as_ref() == Some(recorded));
        match stated {
            Some(form) => Self::regioned(config, recovery, mapped, form),
            None => {
                let plan = Self::of(config, recovery, mapped)?;
                Err(refused(&ENTRIES)(plan.unplanned(recorded)))
            }
        }
    }

    /// The plan of `config`, whose recovery helpers run on `recovery`.
    ///
    /// `mapped` is the entry the attach connects; `None` plans a shared volume.
    ///
    /// # Errors
    ///
    /// In this order, each with the keys it names (KEYS-NAMED):
    ///
    /// - The two keys of the volume's rate and the Report deadline's key for a stated rate the attach shape's
    ///   rule refuses, in the plan's words with both numbers: a rate that ends fewer commands in half the
    ///   Report deadline less a Report's own service than the kind's table holds, and grants that leave a
    ///   member under the kind's shape.
    /// - The clients' key for a client count above the smallest nonzero count of GETs, large PUTs or small PUTs.
    ///   The message identifies the limiting request count, the maximum client count and the keys that set the
    ///   request counts.
    /// - The plan names the largest object's key when the combined size of the object and its metadata exceeds
    ///   one extent's payload.
    /// - The entry cap's two keys for an entry cap, a slot or a prefix that passes its type and for an entry cap
    ///   with no prefix floor, in the plan's words: a configuration reaches the entry cap's refusal alone, since
    ///   an entry cap inside its type leaves the others inside theirs. Then the key count's key and the
    ///   volume's key for a value that passes its type, which no value does on the 64-bit targets the storage
    ///   builds for.
    /// - The sizing keys for a layout of four checkpoint slots that the records' rule for a created volume
    ///   refuses on the configuration's volume; for a warm load's guard that passes its type, in the plan's
    ///   words; for a storage configuration with its maintenance watermarks that its constructor refuses, a
    ///   structural floor above the placeable ceiling and a free-slot floor that leaves no slot among them; for
    ///   a sizing that keeps no object of the largest size its storage places at rest, in the plan's words; and
    ///   for an index or capture policy that its constructor rejects.
    /// - The sizing keys and `engine_bytes` for an engine charge above the engine budget.
    /// - No key for a reservation command count that leaves a write no slot of the command table, in the plan's
    ///   words; then the reservation pool's key for a report above the storage driver's largest command, in the
    ///   plan's words, and for arena pools [`BufferConfig::validate`] refuses, which no value of that key
    ///   reaches behind the report's check.
    /// - The clients' key for an endpoint shape [`EndpointConfig::validate`] refuses; then for a client count
    ///   that passes the write share the command table leaves beside its read, metadata and reservation
    ///   commands, in the plan's words.
    /// - The wire's keys for a port or a client address [`Wire::new`] refuses.
    pub fn of(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
    ) -> Result<Self, Refused> {
        Self::whole(config, mapped)?;
        Self::sized(config, recovery, mapped)
    }

    fn sized(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
    ) -> Result<Self, Refused> {
        let most = AskedRegion::of(config, mapped).region;
        let of = |config: &Config| {
            let fresh = |top| Self::searched(config, recovery, mapped, Form { most, top });
            fresh(true).or_else(|_| fresh(false))
        };
        of(config)?.lacking(config, of)
    }

    fn regioned(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
        form: Form,
    ) -> Result<Self, Refused> {
        let of = |config: &Config| Self::searched(config, recovery, mapped, form);
        of(config)?.lacking(config, of)
    }

    /// States the bytes that the engine budget lacks where this plan of `config` has none of the tables it asks for.
    /// The figure is the charge of the plan `of` makes under an ample budget, less `config`'s own. A budget raised by
    /// it is the least that gives that plan, so one raise gives the tables.
    fn lacking(
        mut self,
        config: &Config,
        of: impl FnOnce(&Config) -> Result<Self, Refused>,
    ) -> Result<Self, Refused> {
        if self.tails_lack().is_none() {
            return Ok(self);
        }
        let ample = Config {
            engine_bytes: AMPLE_ENGINE,
            engine_absent: false,
            ..config.clone()
        };
        if let Ok(ample) = of(&ample) {
            let lacks = ample.charged.saturating_sub(config.engine_bytes);
            self.configured.volume.tails_short = Some(lacks);
            self.storage = (self.configured.validate())
                .map_err(|error| refused(&ENGINE)(format!("storage: {error:?}")))?;
            self.every_place = ample.every_place;
        }
        Ok(self)
    }

    fn searched(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
        form: Form,
    ) -> Result<Self, Refused> {
        let kind = mapped.map_or(AttachShape::UNMAPPED, |entry| entry.kind);
        let planned = |free| Self::with_free(config, recovery, mapped, form, free);
        let free = Self::free(config, AttachShape::free_slot_share(kind), form.most);
        let whole = planned(free);
        let places = free.map_or(0, |free| free.saturating_sub(SPARE) / 2);
        if whole.is_ok() || places == 0 {
            return whole;
        }
        let mut plan = planned(None)?;
        let (mut admitted, mut refused) = (0, places);
        while refused - admitted > 1 {
            let middle = admitted + (refused - admitted) / 2;
            match planned(Some(SPARE + 2 * middle)) {
                Ok(fewer) => (admitted, plan) = (middle, fewer),
                Err(_) => refused = middle,
            }
        }
        Ok(plan)
    }

    /// TAILS-IF-THEY-FIT: where the engine budget has no room for the tables of shared pages, the plan holds none. So
    /// each configuration that planned under a build with no tables plans under this one.
    ///
    /// ABSENT-GROWS: a configuration that states no `engine_bytes` plans as with no tables, and its budget grows by
    /// what the tables add to the charge of that plan. So the tables take no place from a record's last bytes there.
    fn with_free(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
        form: Form,
        free: Option<u32>,
    ) -> Result<Self, Refused> {
        let kind = mapped.map_or(AttachShape::UNMAPPED, |entry| entry.kind);
        let plan = |engine_bytes, tails| {
            let config = Config {
                engine_bytes,
                ..config.clone()
            };
            Self::with_tails(&config, recovery, mapped, form, (free, tails))
        };
        let own = config.engine_bytes;
        if !AttachShape::reads_tails(kind) {
            return plan(own, (false, None));
        }
        if !config.engine_absent {
            return plan(own, (true, None)).or_else(|_| plan(own, (false, Some(0))));
        }
        let without = plan(own, (false, Some(0)))?;
        let grown = plan(AMPLE_ENGINE, (true, None)).and_then(|ample| {
            let tables = ample.charged.saturating_sub(without.charged);
            plan(own.saturating_add(tables), (true, None))
        });
        Ok(grown.unwrap_or(without))
    }

    fn with_tails(
        config: &Config,
        recovery: CpuSet,
        mapped: Option<&NvmeBinding>,
        form: Form,
        (free_slots, (shared_tails, tails_short)): (Option<u32>, (bool, Option<u64>)),
    ) -> Result<Self, Refused> {
        let most = form.most;
        let kind = mapped.map_or(AttachShape::UNMAPPED, |entry| entry.kind);
        let flush_ns = AttachShape::suffix_flush_ns(kind);
        let both = config.volume_iops.is_some() && config.volume_bytes_per_sec.is_some();
        let kept = (
            AttachShape::suffix_uncertified(kind),
            AttachShape::suffix_queue_of(kind, both),
            AttachShape::suffix_gathered(kind),
        );
        let reach = mapped.map_or(Reach::Shared, |entry| identity_reach(entry.kind, entry.pci));
        let owners = mapped.map_or(1, owners_of);
        let queue_pairs = mapped.map_or(1, |entry| AttachShape::queue_pairs(entry.kind));
        let asked = mapped.map_or(0, |entry| {
            AttachShape::body_checkers(entry.kind, config.volume_iops, config.volume_bytes_per_sec)
        });
        let (recovery, checks) = checking(recovery, asked);
        // A shard of shared reach is fenced by reservations, whose commands hold table slots and whose Report
        // bounds the table; a shard of single reach issues none.
        let report = match reach {
            Reach::Shared => Some(ReportShare::of(config.limits)),
            Reach::Instance | Reach::Attached => None,
        };
        let grant = HostGrant {
            clients: u16::try_from(config.clients.len()).unwrap_or(u16::MAX),
            // The storage holds objects of one extent ([`OBJECT_LIMIT`]).
            extents: 1,
            free_slots,
            owners: u16::from(config.owners),
            ..HostGrant::stated(kind, config.volume_iops, config.volume_bytes_per_sec)
        };
        let driver = DriverGrant::expected(kind, report);
        let shaped = AttachShape::derive(Some(kind), &driver, CHUNK, &grant)
            .map_err(|refusal| refused(&RATE)(shape_words(&refusal, &driver)))?;
        let shape = shaped.shape;
        let uploads = uploads(
            AttachShape::facts(kind).follows,
            (config.volume_iops, config.volume_bytes_per_sec),
            &shaped,
            (config.clients.len(), config.object_bytes),
        );
        let requests = Requests::of(&shaped, config.clients.len(), uploads).map_err(|words| {
            let follow = counts_follow(AttachShape::follows_stated_rate(kind));
            refused(&CLIENTS)(format!("{words}; {follow}"))
        })?;
        let walk_slots = AttachShape::walk_slots(kind);
        let pass = AttachShape::pass_share_stated(kind, config.volume_bytes_per_sec);
        let spread_unit_ns = AttachShape::pass_spread(kind).map_or(0, unit_ns);
        let payload_parts = mapped.map_or(1, |entry| AttachShape::payload_parts(entry.kind));
        let sizing = refused(&SIZING);
        let typed = |keys: &'static [&'static str], words: &str| refused(keys)(words.to_owned());
        let body = (usize::try_from(config.object_bytes).ok())
            .filter(|_| config.object_bytes <= OBJECT_LIMIT);
        let largest = body.and_then(|body| Some((body, body.checked_add(METADATA_CAP)?)));
        let (body, largest) = largest.ok_or_else(|| {
            refused(&OBJECT)(format!(
                "the largest object of {} bytes passes its limit of {OBJECT_LIMIT} bytes: an owner caches \
                 objects of one extent, whose payload of {EXTENT_PAYLOAD} bytes holds an object with the \
                 {METADATA_CAP} bytes of its metadata; set object_bytes to the limit, and over a volume that a \
                 larger value laid out set keys_max to the count the start then names for the volume's record",
                config.object_bytes
            ))
        })?;
        let mut caps = OwnerConfig {
            maintain_by_marks: AttachShape::facts(kind).maintain_by_marks,
            held_uploads: AttachShape::facts(kind).held_uploads,
            ..owner(config.endpoint, &requests, AttachShape::batch(kind))
        };
        let facts = AttachShape::facts(kind);
        (caps.put.ahead, caps.put.ahead_large) = (facts.put_ahead, facts.put_ahead_large);
        caps.put.window = window(AttachShape::grants_whole(kind));
        let caps = requests.counted(caps);
        let spare = form.spare(config.keys_max);
        let layout =
            layout(config.keys_max, largest as u64, spare, most).map_err(refused(&ENTRIES))?;
        let region = crate::failover::records::delta_blocks(&layout);
        let aged = (flush_ns, AttachShape::suffix_rest_ns(kind));
        let suffix = suffix_bounds(aged, kept, region);
        let keys = usize::try_from(config.keys_max)
            .map_err(|_| typed(&KEYS, "the key count passes its type"))?;
        // The storage's object slots are the layout's entry cap, and the index admits an entry for each slot, so
        // every plan that a volume record's layout fits holds one slot count and one index limit. The slot
        // count is the count the volume was seeded with where its seeder took its slots from the entry cap as
        // well.
        let slots = layout.entries as usize;
        let bytes = usize::try_from(config.volume_bytes)
            .map_err(|_| typed(&VOLUME, "the volume's bytes pass their type"))?;
        let engine_budget = usize::try_from(config.engine_bytes)
            .map_err(|_| typed(&BUDGETED, "the engine budget passes its type"))?;
        // The records' rule for a volume the control plane creates holds the layout on the configuration's
        // volume: the slots' floor, a delta block, and a prefix that leaves the storage's least payload.
        let created = layout.check_created_on((bytes / IO_UNIT) as u64);
        created.map_err(|refusal| sizing(format!("layout: {refusal:?}")))?;
        let payload = bytes / IO_UNIT - layout.units as usize;
        // The reserve covers payload units and object slots that removals hold until the store acknowledges a
        // certified end above them.
        let above = (spare - SPARE) as usize;
        let of_rate = |bytes: Option<u64>| {
            let small = shaped.small_puts != 0;
            AttachShape::rest_stated(bytes, small, payload as u64, slots - above)
        };
        let bare = if AttachShape::takes_rate(kind) && mapped.is_none() {
            of_rate(None)
        } else {
            let rest = AttachShape::rest(kind, payload as u64, slots - above);
            // A small record can occupy a slot for a single unit, so `small_puts > 0` requires at least
            // `min(rest.units, top(config.keys_max))` slots.
            let small = rest.units.min(u64::from(top(config.keys_max))) as usize;
            match shaped.small_puts {
                0 => rest,
                _ => Rest {
                    slots: rest.slots.max(small),
                    ..rest
                },
            }
        };
        // The marks hold the removals of `KEPT_WAIT_MS`, and the storage is told those of `WAIT_MS`, at half of which it
        // asks for a step.
        let held = match AttachShape::takes_rate(kind) && mapped.is_none() {
            true => bare,
            false => {
                let wait_ms = Rest::KEPT_WAIT_MS;
                AttachShape::rest_over(kind, wait_ms, payload as u64, slots - above).raised(bare)
            }
        };
        // A stated rate raises what the plan keeps with no rate stated and never lowers it: a volume keeps its largest
        // bodies' runs in the units it keeps free.
        let rated = (config.volume_bytes_per_sec).filter(|_| AttachShape::takes_rate(kind));
        let (rest, kept) = match rated {
            Some(_) => {
                let stated = of_rate(rated);
                (stated.told().raised(bare), stated.raised(held))
            }
            None => (bare, held),
        };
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
            read_ops: shape.read_ops,
            read_commands: shape.read_commands,
            read_ahead: shape.read_ahead,
            metadata_commands: shape.metadata_commands,
            write_join: shape.write_join,
            pages_out: AttachShape::pages_out_of(kind, owners),
            payload_parts,
            best_fit: AttachShape::facts(kind).best_fit,
            hold_full: AttachShape::facts(kind).hold_full,
            metadata_retries: 4,
            clock: CLOCK,
            feed: FEED,
            // No sequence arena: the duties refuse a capture policy over a storage that carries one, and without
            // one the storage holds objects of one extent and refuses a fill of more at its reservation.
            block_roots: 0,
            kept_tails: 0,
            kept_bytes: AttachShape::facts(kind).kept_bytes,
            shared_tails,
            tails_short,
            reserve_units: RESERVE_UNITS,
            record: RecordConfig { chunk_len: CHUNK },
            nodes: node_zero(),
            // `watermarked` sets the watermarks, from figures the validated configuration states.
            maintenance: None,
            recovery: self::recovery(
                recovery,
                slots,
                payload,
                (shape.buffer_bytes, pass.0),
                config.owners,
            )
            .map_err(&sizing)?,
        };
        let storage = StorageConfig {
            page_size: 4096,
            engine_budget,
            body_cap: body,
            metadata_cap: Some(METADATA_CAP),
            lease_limit: 2 * requests.slots() as usize + 16,
            object_rights: (requests.slots() as usize + 1 + usize::from(volume.shared_tails))
                .max(8),
            reader_limit: 2,
            volume,
        };
        let marked = (requests.slots(), (shaped.puts, shaped.small_puts));
        let share = (
            AttachShape::free_slot_share(kind),
            AttachShape::suffix_gathered(kind),
        );
        // A sizing whose marks do not hold the rest plans without it.
        let rested = watermarked(storage, (keys, above), marked, share, kept);
        let (rest, (configured, storage)) = match rested {
            Ok(rested) => (rest, rested),
            Err(_) => {
                let bare = watermarked(storage, (keys, above), marked, share, Rest::NONE);
                (Rest::NONE, bare.map_err(&sizing)?)
            }
        };
        let slots_most = match AttachShape::facts(kind).follows_fills && rest != Rest::NONE {
            true => (slots - above) / Rest::SHARE as usize,
            false => 0,
        };
        let index = index(&storage, requests.puts as usize).map_err(&sizing)?;
        let charges = StorageCharges::of(&storage, Some(&index));
        let charges = charges.map_err(|error| sizing(format!("storage: {error:?}")))?;
        let total =
            (charges.total()).ok_or_else(|| sizing("storage: the engine charge".to_owned()))?;
        let charged = storage.engine_budget().charge(total);
        charged.map_err(|error| refused(&ENGINE)(format!("storage: {error:?}; {ENGINE_WORDS}")))?;
        let keeps = AttachShape::facts(kind).kept_bytes != KeptBytes::NONE;
        let every_place = every_place(&configured, total);
        let (configured, storage) = match keeps {
            true => keeping(configured, storage, &index, total),
            false => (configured, storage),
        };
        let pressed = AttachShape::pressed_share(kind, config.volume_bytes_per_sec);
        let capture = capture(slots, (pass.0, pressed));
        let mut side = EngineBudget::new(usize::MAX);
        let sized = CapturePolicy::new(capture, 0, &mut side);
        sized.map_err(|error| sizing(format!("capture policy: {error:?}")))?;
        let reservations = refused(&RESERVATIONS);
        let (commands, report) = (config.limits.commands(), config.limits.report_bytes());
        let (reads, metadata) = (shape.read_commands, shape.metadata_commands);
        let depth = shape.table_depth;
        // For `Reach::Shared`, attach charges the command count from the driver's reservation limits.
        let reserved = match reach {
            Reach::Shared => commands,
            Reach::Instance | Reach::Attached => 0,
        };
        if !VolumeConfig::leaves_writes_a_slot(reads, metadata, reserved, depth) {
            return Err(refused(&[])(format!(
                "{reserved} reservation commands leave a write no slot of the command table of {depth} slots \
                 beside its {reads} read and {metadata} metadata commands; the count is the command reserve, \
                 which no key of the configuration sets"
            )));
        }
        // A report above the driver's largest command can be issued on no device, whatever that device grants,
        // and the driver's constant needs none, so the plan refuses it here, ahead of the arena.
        if report > MAX_COMMAND {
            return Err(reservations(format!(
                "the reservation report of {report} bytes passes the storage driver's largest command of \
                 {MAX_COMMAND} bytes"
            )));
        }
        let receive = receive(&shaped, &grant, &AttachShape::facts(kind), caps.put.window);
        let maintenance = AttachShape::maintenance_bytes(kind, shaped.shape.buffer_bytes);
        let pools = pools(commands, report, &shaped, (receive, maintenance));
        let backing = arena_of(&storage, &pools).validate();
        let backing = backing
            .map(|arena| arena.charge())
            .map_err(|error| reservations(format!("arena config: {error:?}")))?;
        let guard = storage.volume().recovery.input_bytes;
        // `warm_terms` includes the charge measured by the first `CapturePolicy::new` call when sizing the
        // warm-start allowance.
        let queue = suffix.limits.queue_blocks.saturating_mul(IO_UNIT);
        let fixed = (side.used(), backing, storage.place_bytes(), queue);
        let terms = warm_terms(
            &layout,
            payload,
            guard,
            shape.buffer_bytes,
            fixed,
            shared_tails,
        );
        let passes = pass_bytes(&layout);
        let (Some(allowance), Some(headroom)) = (
            terms.map(|terms| terms.max(BUDGET)),
            passes.map(|pass| pass.max(BUDGET)),
        ) else {
            return Err(sizing(format!(
                "a warm start's charges or a capture pass's for {slots} entries pass their type"
            )));
        };
        let judged = CapturePolicy::new(capture, 0, &mut EngineBudget::new(allowance));
        judged.map_err(|error| sizing(format!("capture policy: {error:?}")))?;
        let budgets = (u64::try_from(allowance).ok())
            .zip(u64::try_from(headroom).ok())
            .and_then(|(allowance, headroom)| allowance.checked_add(headroom))
            .and_then(|sum| sum.checked_add(config.engine_bytes))
            .ok_or_else(|| typed(&BUDGETED, "the owner's budgets pass their type"))?;
        let planned = Self {
            shaped,
            short_open_writes: AttachShape::short_open_writes(kind)
                .map(|most| most.min(shaped.open_writes)),
            grant,
            tick: tick_of(&shaped, AttachShape::expected(kind, CHUNK)),
            reach,
            queue_pairs,
            local: AttachShape::splits(kind),
            range: None,
            layout,
            storage,
            index,
            pools,
            port: config.port,
            peers: (config.clients.iter())
                .map(|client| (*client.address.ip(), client.address.port()))
                .collect(),
            hugepages: config.hugepages.clone(),
            no_iommu: config.no_iommu,
            owner: caps,
            capture,
            configured,
            bounds: config.bounds,
            limits: config.limits,
            allowance,
            headroom,
            budgets,
            checks,
            suffix,
            walk_slots,
            spread_unit_ns,
            rest,
            slots_most,
            keeps,
            writes_tails: shared_tails && AttachShape::shares_tails(kind),
            every_place,
            charged: total as u64,
            region: (form, AskedRegion::of(config, mapped)),
        };
        let arena = (planned.arena().validate())
            .map_err(|error| reservations(format!("arena config: {error:?}")))?;
        planned.endpoint(&arena).map_err(refused(&CLIENTS))?;
        // The owner's start refuses PUT slots over a write share that does not cover its peers, a write command
        // for each client. The share is what the depth leaves beside the three shares, which the attach's
        // comparison above holds under the depth, so the plan asks the owner's own comparison here.
        let writes =
            u64::from(depth) - u64::from(reads) - u64::from(metadata) - u64::from(reserved);
        let clients = u16::try_from(planned.peers.len()).unwrap_or(u16::MAX);
        if !planned.owner.put.write_share_covers(writes, clients) {
            return Err(refused(&CLIENTS)(format!(
                "{clients} clients pass the write share of {writes} that the command table of {depth} slots \
                 leaves beside its {reads} read, {metadata} metadata and {reserved} reservation commands: each \
                 client's PUT needs a write command; the reservation commands' count is the command reserve, \
                 which no key of the configuration sets"
            )));
        }
        planned.wired().map_err(refused(&WIRE))?;
        Ok(planned)
    }

    /// `of_range` configures the driver to serve `split.span(mapped.capacity)`.
    pub fn of_range(
        config: &Config,
        recovery: CpuSet,
        mapped: &NvmeBinding,
    ) -> Result<Self, Refused> {
        let named = Split::of(&mapped.volume).filter(|_| AttachShape::splits(mapped.kind));
        let Some((_, split)) = named else {
            return Err(refused(&[])(format!(
                "the mapped entry of kind {:?} under the name {} is no range of an `nvme` drive: a \
                 range's name is `vol-`, {DRIVE_DIGITS} digits, the count and the index",
                mapped.kind, mapped.volume
            )));
        };
        let owners = config.owners;
        counted(Some(mapped), owners)?;
        if split.count() != owners {
            return Err(refused(&OWNERS)(format!(
                "range {} of {} stands under an `owners` of {owners}, and a range's count is that key's",
                split.index(),
                split.count()
            )));
        }
        let Some((base, length)) = split.span(mapped.capacity) else {
            return Err(refused(&VOLUME)(format!(
                "a drive of {} bytes leaves one of {} ranges no whole GiB",
                mapped.capacity,
                split.count()
            )));
        };
        if config.volume_bytes > length {
            return Err(refused(&VOLUME)(format!(
                "the volume of {} bytes passes its range of {length} bytes: range {} of {} of a drive of {} \
                 bytes",
                config.volume_bytes,
                split.index(),
                split.count(),
                mapped.capacity
            )));
        }
        let mut planned = Self::sized(config, recovery, Some(mapped))?;
        planned.range = Some((split, Slice { base, length }));
        Ok(planned)
    }

    pub fn range(&self) -> Option<Split> {
        self.range.map(|(split, _)| split)
    }

    pub fn permitted(&self, process: &[u32]) -> Vec<u32> {
        self.range().map_or_else(
            || process.to_vec(),
            |range| share(process, range.count(), range.index()),
        )
    }

    pub fn local(&self) -> bool {
        self.local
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
            receive_reserve: receive_of(self.owner.put.window).1,
            batch: self.owner.batch,
        };
        // The ring is the started port's, which the plan does not hold: `Owner::start` holds the reserve to the ring plus the batch. A stated ring of zero leaves this call the batch against the reserve and the reserve against the receive count.
        let judged = shape.validate::<()>(arena, 0);
        (judged.map(drop)).map_err(|error| format!("endpoint config: {error:?}"))
    }

    /// The arena's configuration: the plan's pools on 2 MiB pages of the node the storage's volume is placed on.
    fn arena(&self) -> BufferConfig<'_> {
        arena_of(&self.storage, &self.pools)
    }

    /// The buffers of the plan's packet receive pool ([`receive`]).
    fn receive(&self) -> u32 {
        (self.pools.iter())
            .find(|pool| pool.kind == PoolKind::PacketReceive)
            .map_or(0, |pool| pool.count)
    }

    /// The length of one maintenance buffer, which holds a run of a capture pass or of the journal.
    fn maintenance_bytes(&self) -> u32 {
        (self.pools.iter())
            .find(|pool| pool.kind == PoolKind::Maintenance)
            .map_or(self.shaped.shape.buffer_bytes, |pool| pool.buffer_len)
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

    /// The start's allowance includes the bytes for the pool's lists of slots by place.
    pub fn place_bytes(&self) -> usize {
        self.storage.place_bytes()
    }

    pub fn depth(&self) -> u16 {
        self.shaped.shape.table_depth
    }

    /// What the plan's host grants the owner and what the configuration states of its volume, for the serving
    /// gate, which derives the attach shape from it and from the driver's grant.
    pub fn grant(&self) -> HostGrant {
        self.grant
    }

    /// The one result of the attach shape's rule that this plan's values are taken from.
    pub fn shaped(&self) -> Shaped {
        self.shaped
    }

    /// The bounds this plan asks of its volume. An owner over a driver that keeps fewer commands than the plan asks
    /// runs lower ones, which its volume states.
    pub fn run_bounds(&self) -> RunBounds {
        let Shaped { shape, .. } = self.shaped;
        RunBounds {
            queue_pairs: self.queue_pairs,
            table_depth: u32::from(shape.table_depth),
            read_ops: shape.read_ops,
            read_commands: shape.read_commands,
            read_ahead: shape.read_ahead,
            metadata_commands: shape.metadata_commands,
            write_commands: self.shaped.write_commands,
            open_writes: self.shaped.open_writes,
            write_join: shape.write_join,
            buffer_bytes: shape.buffer_bytes,
            read_buffers: self.shaped.read_buffers,
            write_buffers: self.shaped.write_buffers,
            maintenance_buffers: self.shaped.maintenance_buffers(),
            submit_burst: self.tick.submit_burst,
            terminal_burst: self.tick.terminal_burst,
            validate_bytes: self.tick.validate_bytes,
            events: 2 * shape.read_ops as usize + 2,
        }
    }

    pub fn short_open_writes(&self) -> Option<u32> {
        self.short_open_writes
    }

    /// The work of one storage poll of this plan's owner: as many submits and terminals as its table holds, and
    /// [`TICK`] for a plan that keeps its kind's shape of today.
    pub fn tick(&self) -> TickConfig {
        self.tick
    }

    pub fn budgets(&self) -> u64 {
        self.budgets
    }

    pub fn recovery_share(&self) -> HostShare {
        self.storage.volume().recovery.io
    }

    /// For attach kinds that keep tails, the tuple gives the kept-bytes table capacity followed by the volume
    /// slot count.
    pub fn kept_tails(&self) -> Option<(usize, usize)> {
        let volume = self.storage.volume();
        self.keeps.then_some((volume.kept_tails, volume.slot_count))
    }

    /// The least `engine_bytes` at which each slot of a kind that keeps tails has a place for its record's last bytes.
    pub fn every_place(&self) -> u64 {
        self.every_place
    }

    /// The line in which a start names the places of the payload that take new records at once and, where the kind asks for more than this payload takes, the least payload of that count. `None` for a kind that writes in one place at every size.
    pub fn write_places(&self) -> Option<String> {
        let most = u64::from(self.storage.volume().payload_parts);
        let places = self.storage.payload_parts();
        let line = format!("places of the payload that take new records at once: {places}");
        match places {
            _ if most == 1 => None,
            _ if places == most => Some(line),
            _ => {
                let least = (most * SHARE_UNITS * IO_UNIT as u64) >> 30;
                Some(format!("{line}, and {most} from a payload of {least} GiB"))
            }
        }
    }

    /// `backing` returns the backing length in bytes of the plan's validated arena configuration.
    pub fn backing(&self) -> Result<u64, String> {
        let arena = self.arena().validate();
        let arena = arena.map_err(|error| format!("arena config: {error:?}"))?;
        u64::try_from(arena.backing_len()).map_err(|error| format!("arena config: {error}"))
    }

    /// Returns the start's allowance in bytes.
    pub fn allowance(&self) -> usize {
        self.allowance
    }

    /// Returns the capture's headroom in bytes.
    pub fn headroom(&self) -> usize {
        self.headroom
    }

    /// Returns the journal block rate, in blocks per second, at which two capture passes fill this plan's delta
    /// region.
    pub fn region_blocks_a_second(&self) -> u64 {
        let (_, AskedRegion { pass_ns, .. }) = self.region;
        let filled = u128::from(delta_blocks(&self.layout)) * 1_000_000_000;
        u64::try_from(filled / (2 * u128::from(pass_ns.max(1)))).unwrap_or(u64::MAX)
    }

    /// Returns a report line when the block rate of this plan's volume, or the writes of one pass, ask a longer delta
    /// region than its device kind's, or when its owner can seal more blocks a second than
    /// [`region_blocks_a_second`](Self::region_blocks_a_second), and `None` otherwise.
    pub fn region_line(&self) -> Option<String> {
        let (held, asked) = self.region;
        let (objects, region, sealed) = (asked.objects, asked.region, asked.sealed);
        let carried = self.region_blocks_a_second();
        let outrun = carried < sealed;
        if region <= asked.least && !outrun {
            return None;
        }
        let past = match outrun {
            true => format!(
                "its owner seals up to {sealed}, and a PUT past the lesser rate can wait until a pass ends; "
            ),
            false => String::new(),
        };
        let rule = match asked.by_rate == region {
            true => "the volume's block rate asks",
            false => "the writes of one pass ask",
        };
        let asks = format!("{rule} a region of {region} blocks, and it holds");
        let took = match (held.most.cmp(&region), outrun) {
            (Ordering::Less, _) => format!("{asks} the shorter one, by its volume record"),
            (_, true) => "no longer region is laid out for this volume".to_owned(),
            (Ordering::Equal, false) => format!("{asks} that region"),
            (Ordering::Greater, false) => format!("{asks} a longer one, by its volume record"),
        };
        Some(format!(
            "the volume's delta region holds {} blocks, which two capture passes of {objects} objects fill at \
             {carried} blocks a second; {past}{took}",
            delta_blocks(&self.layout)
        ))
    }

    pub fn body_check_cpus(&self) -> &[usize] {
        &self.checks.cpus
    }

    pub fn shares_tails(&self) -> bool {
        self.configured.volume.shared_tails
    }

    /// The bytes that the engine budget lacks for the tables of shared tail pages, where the plan asked for them and
    /// has none; 0 there gives no figure. `None` where the plan has the tables or its kind asks for none.
    pub fn tails_lack(&self) -> Option<u64> {
        self.configured.volume.tails_short
    }

    /// Whether an owner of this plan writes shared tail pages, beside reading them.
    pub fn writes_tails(&self) -> bool {
        self.writes_tails
    }

    pub fn lends(&self) -> bool {
        let data = self.receive() - receive_of(self.owner.put.window).1;
        self.owner.put.lends(data, FRAGMENT_LEN)
    }

    /// The body-check capacity counts one window of fragments per PUT record, capped at `u32::MAX`.
    pub fn body_checks(&self) -> u32 {
        (self.owner.put.puts).saturating_mul(self.owner.put.window)
    }

    /// Returns a diagnostic when the plan assigns fewer body-check CPUs than the device kind requests.
    pub fn body_check_shortfall(&self) -> Option<String> {
        let Checks {
            asked,
            cpus,
            shares,
        } = &self.checks;
        let alone = cpus.len() - usize::from(shares.is_some());
        (alone < *asked).then(|| match (shares, cpus.first()) {
            (Some(whose), Some(shared)) => format!(
                "body checks: {alone} of {asked} threads on CPUs of their own: one thread runs on CPU \
                 {shared}, which the check file of {whose} names as well"
            ),
            _ => format!(
                "body checks: {alone} of {asked} threads: the CPUs free for them beside the owner's own \
                 and one for its recovery helpers number {alone}, so a fill's last verdict comes later"
            ),
        })
    }

    pub fn body_checks_apart(
        &self,
        owner: Option<u32>,
        node_of: impl Fn(u32) -> Option<u32>,
    ) -> Option<String> {
        let owner = owner?;
        let node = |cpu: usize| node_of(u32::try_from(cpu).ok()?);
        let apart = self.checks.cpus.iter().filter_map(|cpu| {
            let other = node(*cpu).filter(|other| *other != owner)?;
            Some(format!("CPU {cpu} of node {other}"))
        });
        let apart: Vec<String> = apart.collect();
        (!apart.is_empty()).then(|| {
            format!(
                "body checks: the owner's thread stands on node {owner}, and its checks on {}",
                apart.join(", ")
            )
        })
    }

    pub fn body_checkers(&self) -> usize {
        self.checks.asked
    }

    pub fn recovery_set(&self) -> CpuSet {
        self.storage.volume().recovery.cpus
    }

    /// Recovery runs on the CPUs in `recovery`. For `Some(n)`, the plan places storage and the arena on node `n`.
    pub fn seated(
        mut self,
        mut recovery: CpuSet,
        (checks, shares): (&[usize], Option<&str>),
        node: Option<u32>,
    ) -> Result<Self, String> {
        let nodes = match node {
            Some(node) => NodeMask::from_nodes(&[node as usize])
                .ok_or_else(|| format!("node {node} lies beyond the node mask"))?,
            None => node_zero(),
        };
        let asked = self.checks.asked;
        if checks.len() > asked {
            let named = checks.len();
            return Err(format!(
                "the seat names {named} body-check CPUs and the plan asks {asked}"
            ));
        }
        for cpu in checks {
            recovery.remove(*cpu);
        }
        self.checks = Checks {
            asked,
            cpus: checks.to_vec(),
            shares: shares.map(str::to_owned),
        };
        let placed = self.storage.placed(nodes, recovery);
        self.storage = placed.map_err(|error| format!("storage config: {error:?}"))?;
        self.configured.volume.nodes = nodes;
        self.configured.volume.recovery.cpus = recovery;
        Ok(self)
    }

    pub fn spdk(&self) -> SpdkConfig {
        SpdkConfig {
            queue_depth: u32::from(self.depth()),
            queue_pairs: self.queue_pairs,
            timeout_io_us: None,
            timeout_admin_us: 30_000_000,
            slice: self.range.map(|(_, slice)| slice),
        }
    }

    pub fn serving(&self, plane: Plane, periods: Periods, hosted: Hosted) -> Serving {
        let pass = PassShape {
            run_units: self.maintenance_bytes() / IO_UNIT as u32,
            walk_slots: self.walk_slots,
            defer_blocks: delta_blocks(&self.layout) / SLOTS,
            spread_unit_ns: self.spread_unit_ns,
        };
        Serving {
            plane: Some(plane),
            bounds: self.suffix,
            periods,
            capture: Some((self.capture, EngineBudget::new(self.headroom), pass)),
            roll: Deadline::new(ROLL_US).ok().map(|cap| (cap, ROLL_LEAST_US)),
            spaced: spaced_of(std::env::var_os(SPACED_NAME).as_deref()),
            requests: None,
            status_us: None,
            next_start: Some(Box::new(Next::of(self, hosted))),
        }
    }

    /// The owner endpoint's caps over `storage`, the storage [`Plan::storage`] initialized: the plan's request
    /// and PUT shares, and a most maintenance work of that storage's minimum, which is the storage's own and is never
    /// zero, times the multiple the plan's shape states for its kind; the minimum reads
    /// the storage's index and pool, so it has no body ahead of the storage's initialization.
    ///
    /// # Errors
    ///
    /// The words of a storage that answers no maintenance watermarks, and of one whose watermarks are not
    /// those of the plan's storage configuration, with both. The plan's PUT slots over either is the
    /// composition this call turns back.
    pub fn owner<P: Platform>(&self, storage: &Storage<P>) -> Result<OwnerConfig, String> {
        let planned = self.storage.volume().maintenance;
        match storage.floor_terms().and_then(|terms| terms.marks) {
            None => Err("the storage answers no maintenance watermarks".to_owned()),
            marks if marks == planned => Ok(OwnerConfig {
                maintain_work: maintain_work(storage, self.shaped.maintain),
                ..self.owner
            }),
            marks => Err(format!(
                "the storage holds other maintenance watermarks than the plan's: {marks:?} against {planned:?}"
            )),
        }
    }

    fn placement(&self) -> PlacementConfig {
        let control_home = self.storage.volume().nodes.nodes().next().unwrap_or(0);
        PlacementConfig { control_home }
    }

    pub fn inputs<P: Platform>(
        &self,
        shard: Shard,
        holder: Holder,
        places: (&Storage<P>, Option<&NvmeBinding>),
    ) -> Option<Inputs> {
        let later = self.range().is_some_and(|range| range.index() > 0);
        (!later)
            .then(|| self.unheaded(shard, holder, places))
            .flatten()
    }

    pub(super) fn unheaded<P: Platform>(
        &self,
        shard: Shard,
        holder: Holder,
        (storage, mapped): (&Storage<P>, Option<&NvmeBinding>),
    ) -> Option<Inputs> {
        let inputs = Inputs::new(shard, holder, self.bounds, self.limits, INTERVALS)?;
        let kind = mapped.map_or(AttachShape::UNMAPPED, |entry| entry.kind);
        let stated = kind_block_write(kind).and_then(|encoding| storage.stated_limits(encoding));
        Some(stated.map_or(inputs, |limits| inputs.stating(limits)))
    }

    /// The plan's storage, initialized on `platform` with its index.
    ///
    /// # Errors
    ///
    /// The words of the initialization's failure, with the mappings a rollback retained.
    pub fn storage<P: Platform>(&self, platform: P) -> Result<Storage<P>, String> {
        let placement = self.placement();
        let index = self.index.clone();
        let initialized = Storage::initialize_indexed(&self.storage, index, &placement, platform);
        let storage = initialized.map_err(|failure| match failure.cleanup {
            Cleanup::Complete => format!("storage: {:?}", failure.error),
            Cleanup::Incomplete(retained) => format!(
                "storage: {:?}; the rollback retained {:?}",
                failure.error,
                retained.iter().collect::<Vec<_>>()
            ),
        })?;
        let rested = storage.rest_until_certified(self.rest);
        rested.map_err(|refused| format!("storage: the rest of {:?}: {refused:?}", self.rest))?;
        storage.follow_fills(self.slots_most);
        Ok(storage)
    }

    /// The dataplane's configuration: the plan's pools on 2 MiB pages of the node the storage's volume is placed
    /// on, the port and the clients' addresses the wire's constructor judged, the hugepage directory of the
    /// plan's configuration, and a DMA policy that admits a host without an IOMMU where the plan's configuration
    /// lists its host (`no_iommu`) and nowhere else. A start that hands such a policy to the bring-up lays the
    /// mark of the boot ahead of it.
    pub fn dataplane(&self) -> DataplaneConfig<'_> {
        let reserve = receive_of(self.owner.put.window).1;
        let ring_most = reserve.saturating_sub(self.owner.batch);
        DataplaneConfig {
            arena: self.arena(),
            receive: self.receive().min(2 * ring_most),
            reserve,
            descriptors: 256,
            batch: self.owner.batch as usize,
            port: self.port,
            hugepage_dir: &self.hugepages,
            dma: DmaPolicy {
                allow_no_iommu: self.no_iommu,
            },
            recovery: Duration::from_secs(30),
            teardown: Duration::from_secs(60),
            peers: &self.peers,
        }
    }

    /// Whether the volume record a role read returned fits this plan: it holds the plan's layout
    /// (VET-COMPARES-LAYOUT). The step takes no store client, so it reads no page and writes nothing.
    ///
    /// A matching layout shows an equal entry cap and, since the plan's storage takes its object slots and its
    /// index's limit of visible entries from that cap, two counts equal to those of every plan the layout
    /// fits, so a start under any of them refuses no load for either count. The slot count is the seeded
    /// volume's own where the volume's seeder took its slots from the entry cap as well. A matching layout
    /// does not show that a warm load installs. It shows no equal payload range or body cap, since no
    /// record holds `volume_bytes` or `object_bytes`, and the load judges each recorded extent
    /// against the starting storage: a start over a changed volume or a changed body cap can refuse the warm
    /// load for an extent or a tail past its own geometry, an extent past its payload among them. Where the
    /// load's refusal is one the cold fallback may drop a checkpoint for, the fallback can then drop an intact
    /// checkpoint, which loses the warm cache and serves no wrong byte.
    ///
    /// # Errors
    ///
    /// A volume record of another layout is refused with both layouts, the recorded one first, so the words
    /// show what each side holds. A changed sizing key or a changed constant of this module is refused where it
    /// moves the plan's layout away from a seeded volume's, and passes where the layout stays equal.
    ///
    /// `vet` reports mismatches in this order: reach, volume name, layout. A plan of a range requires the volume's
    /// name to encode the planned range's count and index. For a local whole-drive plan, `vet` rejects a volume
    /// name that encodes a `Split`.
    pub(crate) fn vet(&self, volume: &VolumeRecord, shard: &ShardRecord) -> Result<(), String> {
        if shard.reach != self.reach {
            let (recorded, planned) = (shard.reach, self.reach);
            return Err(format!(
                "the shard record holds another reach than the plan's: {recorded:?} against {planned:?}"
            ));
        }
        let name = volume.volume.as_str();
        let named = Split::of(name).map(|(_, split)| split);
        match (self.range, named) {
            (Some((split, _)), named) if named != Some(split) => {
                return Err(format!(
                    "the volume {name} is not named as the plan's range {} of {}",
                    split.index(),
                    split.count()
                ));
            }
            (None, Some(split)) if self.local => {
                return Err(format!(
                    "the volume {name} is named as range {} of {} of a drive, and the plan is of a whole drive",
                    split.index(),
                    split.count()
                ));
            }
            _ => {}
        }
        if volume.layout != self.layout {
            return Err(self.unplanned(&volume.layout));
        }
        Ok(())
    }

    fn unplanned(&self, recorded: &Layout) -> String {
        let planned = self.layout;
        let blocks = delta_blocks(recorded);
        let (made, _) = self.region;
        let way = match self.keys_of(recorded) {
            Some((keys, form)) if form == made => {
                format!("a `keys_max` of {keys} plans the recorded layout")
            }
            Some((keys, form)) if form.top == made.top => format!(
                "a `keys_max` of {keys} plans the recorded layout under a delta region of up to {} blocks, \
                 which this plan's device kind admits beside this plan's {}: a start that plans by its \
                 volume's record (`Plan::recorded`) plans it",
                form.most, made.most
            ),
            Some((keys, form)) => format!(
                "a `keys_max` of {keys} plans the recorded layout with the slots of its removals {} its \
                 `keys_max` and {SPARE} entries and a delta region of up to {} blocks, a form this plan's \
                 device kind admits beside this plan's: a start that plans by its volume's record \
                 (`Plan::recorded`) plans it",
                match form.top {
                    true => "above",
                    false => "among",
                },
                form.most
            ),
            None => format!(
                "no `keys_max` plans the recorded layout at this `object_bytes`; its delta region holds {blocks} \
                 blocks"
            ),
        };
        format!(
            "the volume record holds another layout than the plan's: {recorded:?} against {planned:?}; {way}"
        )
    }

    /// Returns the `keys_max` whose layout at this plan's largest object equals `recorded` under an admitted
    /// delta-block limit, together with the matching limit, or `None` if neither limit reproduces `recorded`.
    fn keys_of(&self, recorded: &Layout) -> Option<(u64, Form)> {
        let largest = (self.storage.body_cap()).checked_add(self.storage.metadata_cap())? as u64;
        let extents = largest.div_ceil(EXTENT_PAYLOAD).max(1);
        let (made, _) = self.region;
        let forms = [made].into_iter().chain(Form::admitted());
        let lays = |keys: u64, form: Form| {
            let laid = layout(keys, largest, form.spare(keys), form.most).ok();
            (keys > 0 && laid.as_ref() == Some(recorded)).then_some((keys, form))
        };
        let own = made.keys(u64::from(self.layout.entries) / extents);
        let kept = own.and_then(|keys| forms.clone().find_map(|form| lays(keys, form)));
        let objects = u64::from(recorded.entries) / extents;
        kept.or_else(|| {
            forms
                .clone()
                .find_map(|form| lays(form.keys(objects)?, form))
        })
    }
}

#[derive(Debug, Clone)]
struct Checks {
    asked: usize,
    cpus: Vec<usize>,
    shares: Option<String>,
}

/// `checking` reserves the lowest CPU in each nonempty `recovery` set for recovery helpers and assigns up to `asked` of the highest remaining CPUs to body checks.
fn checking(mut recovery: CpuSet, asked: usize) -> (CpuSet, Checks) {
    let held: Vec<usize> = recovery.cpus().collect();
    let spare = held.len().saturating_sub(1).min(asked);
    let cpus = held[held.len() - spare..].to_vec();
    for cpu in &cpus {
        recovery.remove(*cpu);
    }
    let checks = Checks {
        asked,
        cpus,
        shares: None,
    };
    (recovery, checks)
}

/// The mask of node 0, on which the plan places the volume's memory and the arena.
fn node_zero() -> NodeMask {
    let mut nodes = NodeMask::default();
    // Node 0 lies inside every mask, so the insert's answer carries nothing.
    nodes.insert(0);
    nodes
}

/// The clock by which a composition judges its host's next start.
pub enum RestartClock {
    /// Each ask takes one reading and reports no wait.
    AtOnce(Box<dyn PhysicalClock>),
    /// Each ask reads as [`StartClock::read`] does. It can answer that it waits: the duties then ask again with the
    /// tenure serving, and the wait ends within the bound that the clock was built with, at a trusted reading or at a
    /// refusal.
    Anew(Box<StartClock>),
}

pub struct Hosted {
    provider: ProviderShape,
    reading: Box<dyn FnMut() -> StartReading>,
    serving_clock: Box<dyn ServingClock>,
    budget: EngineBudget,
    file: Option<Asking>,
}

/// An `Ok(())` result means the configuration at `path` admits a plan for `recovery` and `mapped`.
///
/// # Errors
///
/// `judged` formats load errors with `Debug` and planning errors with `Display`.
pub fn judged(path: &Path, recovery: CpuSet, mapped: Option<&NvmeBinding>) -> Result<(), String> {
    let config = Config::load(path).map_err(|refused| format!("{refused:?}"))?;
    (Plan::starting(&config, recovery, mapped).map(drop)).map_err(|refused| refused.to_string())
}

/// What the owner's thread wakes the reader for.
enum Asked {
    /// The judgment of the configuration, by the ask's number.
    Judgment(u64),
    /// A read of the transport's egress count, which stands asked with the [`EgressReader`].
    Count,
}

/// The reader's end of a composition's asks: each ask of a judgment carries its number, and the answer carries it back. It reads the egress count of the transport that [`Hosted::rereading`] was given as well: its thread serves nothing that a wait for the device would hold.
pub struct Reader {
    asks: Receiver<Asked>,
    told: SyncSender<(u64, Result<(), String>)>,
    counts: Option<EgressReader>,
}

impl Reader {
    const UNWOUND: &str = "the judgment of the configuration unwound";

    /// Answers each ask with `judge`'s judgment, and each ask of a count with a read of it, until the composition
    /// and the transport are dropped. A judgment that unwinds is answered as a refusal, and the reader takes the
    /// next ask.
    pub fn run(self, mut judge: impl FnMut() -> Result<(), String>) {
        while let Ok(asked) = self.asks.recv() {
            if let Some(counts) = &self.counts {
                counts.answer();
            }
            let Asked::Judgment(ask) = asked else {
                continue;
            };
            let judged = crate::storage::contain(&mut judge);
            let judged = judged.unwrap_or_else(|_| Err(Self::UNWOUND.to_owned()));
            if self.told.send((ask, judged)).is_err() {
                return;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn answer(&self, judge: impl FnOnce() -> Result<(), String>) -> bool {
        match self.asks.try_recv() {
            Ok(Asked::Judgment(ask)) => self.told.try_send((ask, judge())).is_ok(),
            Ok(Asked::Count) | Err(_) => false,
        }
    }
}

struct Asking {
    asks: SyncSender<Asked>,
    told: Receiver<(u64, Result<(), String>)>,
    /// The number of the ask that stands. [`Asking::dropped`] raises it, and an answer to another number is no
    /// judgment of the ask that stands.
    ask: u64,
    outstanding: bool,
    taken: bool,
    last: Option<Result<(), String>>,
}

impl Asking {
    const ENDED: &str = "the reader of the configuration ended";
    const UNREAD: &str = "the configuration was not read ahead of this restart";

    fn filed(&mut self, again: bool) -> Filed {
        let arrived = match self.told.try_recv() {
            Ok((ask, judged)) => (ask == self.ask).then_some(judged),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Self::ENDED.to_owned())),
        };
        if let Some(judged) = arrived {
            (self.outstanding, self.taken, self.last) = (false, true, Some(judged));
        }
        if again && !self.taken {
            if !self.outstanding {
                match self.asks.try_send(Asked::Judgment(self.ask)) {
                    Ok(()) => self.outstanding = true,
                    // The reader has not taken an earlier ask: a later call sends this one.
                    Err(TrySendError::Full(_)) => {}
                    Err(TrySendError::Disconnected(_)) => {
                        return Filed::Refused(Self::ENDED.to_owned());
                    }
                }
            }
            return Filed::Awaited;
        }
        self.taken = false;
        match &self.last {
            Some(Ok(())) => Filed::Admitted,
            Some(Err(words)) => Filed::Refused(words.clone()),
            None => Filed::Refused(Self::UNREAD.to_owned()),
        }
    }

    /// Drops the ask that stands and the judgment held for it: the next ask takes the next number, so the
    /// reader's answer to the dropped one is taken by no later call.
    fn dropped(&mut self) {
        self.ask = self.ask.wrapping_add(1);
        (self.outstanding, self.taken, self.last) = (false, false, None);
    }
}

impl Hosted {
    /// The composition over `clock`. `platform` gives the monotonic sample ahead of a reading at once; a
    /// [`StartClock`] takes its own.
    pub fn of<P: Platform + 'static>(
        clock: RestartClock,
        platform: P,
        serving_clock: Box<dyn ServingClock>,
        budget: EngineBudget,
    ) -> Self {
        match clock {
            RestartClock::AtOnce(clock) => {
                Self::read_at_once(clock, platform, serving_clock, budget)
            }
            RestartClock::Anew(mut clock) => {
                let provider = clock.provider();
                Self::over(provider, move || clock.read(), serving_clock, budget)
            }
        }
    }

    pub fn read_at_once<P: Platform + 'static>(
        mut clock: Box<dyn PhysicalClock>,
        platform: P,
        serving_clock: Box<dyn ServingClock>,
        budget: EngineBudget,
    ) -> Self {
        let provider = ProviderShape::of(&*clock);
        let reading = move || {
            let sample = platform.now_ticks();
            StartReading {
                sample,
                reading: clock.read(),
                waits: false,
            }
        };
        Self::over(provider, reading, serving_clock, budget)
    }

    fn over(
        provider: ProviderShape,
        reading: impl FnMut() -> StartReading + 'static,
        serving_clock: Box<dyn ServingClock>,
        budget: EngineBudget,
    ) -> Self {
        Self {
            provider,
            reading: Box::new(reading),
            serving_clock,
            budget,
            file: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn ask(&mut self) -> StartReading {
        (self.reading)()
    }

    /// Has the thread that runs the returned [`Reader`] judge the configuration and read `transport`'s egress count. Without a reader the owner's egress is never shaped.
    pub fn rereading<P: Port>(mut self, transport: &mut Burst<'_, P>) -> (Self, Reader) {
        // One judgment and one count stand asked at most.
        let (asks, asked) = mpsc::sync_channel(2);
        let (told, tells) = mpsc::sync_channel(1);
        self.file = Some(Asking {
            asks,
            told: tells,
            ask: 0,
            outstanding: false,
            taken: false,
            last: None,
        });
        let mut reader = Reader {
            asks: asked,
            told,
            counts: None,
        };
        self.counts_of(transport, &mut reader);
        (self, reader)
    }

    fn counts_of<P: Port>(&self, transport: &mut Burst<'_, P>, reader: &mut Reader) {
        let Some(file) = &self.file else {
            return;
        };
        let asks = file.asks.clone();
        let wake = move || !matches!(asks.try_send(Asked::Count), Err(TrySendError::Full(_)));
        reader.counts = transport.read_apart(wake);
    }
}

struct Next {
    plan: Plan,
    limits: [usize; SHARDS],
    fills: [usize; SHARDS],
    side_list_bytes: usize,
    owner_bytes: usize,
    queue: u32,
    hosted: Hosted,
}

impl Next {
    fn of(plan: &Plan, hosted: Hosted) -> Self {
        let fills = (plan.shaped.puts + plan.shaped.small_puts) as usize;
        let (limits, fills) = shards(&plan.storage, fills);
        let mut priced = EngineBudget::new(plan.allowance);
        let side_list_bytes = match CapturePolicy::new(plan.capture, 0, &mut priced) {
            Ok(_) => priced.used(),
            Err(_) => usize::MAX,
        };
        Self {
            plan: plan.clone(),
            limits,
            fills,
            side_list_bytes,
            owner_bytes: usize::MAX,
            queue: 0,
            hosted,
        }
    }
}

impl Composes for Next {
    fn next_start(&mut self) -> NextStart<'_> {
        let reading = (self.hosted.reading)();
        let plan = &self.plan;
        NextStart {
            storage: plan.configured,
            placement: plan.placement(),
            index: Some(shard_config(&self.limits, &self.fills)),
            buffers: plan.arena(),
            depth: plan.depth(),
            grant: plan.grant(),
            tick: plan.tick(),
            clock: self.hosted.provider,
            serving_clock: &*self.hosted.serving_clock,
            arena_budget: EngineBudget::new(plan.allowance),
            budget: self.hosted.budget,
            owner_bytes: self.owner_bytes,
            side_list_bytes: self.side_list_bytes,
            shaped: false,
            reservation: match plan.reach {
                Reach::Shared => Some(plan.limits),
                Reach::Instance | Reach::Attached => None,
            },
            limits: plan.limits,
            queue_depth: self.queue,
            bounds: plan.bounds,
            intervals: INTERVALS,
            reading,
            counted: None,
        }
    }

    fn owner_charged(&mut self, bytes: Option<usize>) {
        self.owner_bytes = bytes.unwrap_or(usize::MAX);
    }

    fn driver_granted(&mut self, queue: u32) {
        self.queue = queue;
    }

    fn filed(&mut self, again: bool) -> Filed {
        (self.hosted.file.as_mut()).map_or(Filed::Admitted, |file| file.filed(again))
    }

    fn unasked(&mut self) {
        if let Some(file) = self.hosted.file.as_mut() {
            file.dropped();
        }
    }
}

fn owners_of(mapped: &NvmeBinding) -> u8 {
    let named = Split::of(&mapped.volume).filter(|_| AttachShape::splits(mapped.kind));
    named.map_or(1, |(_, split)| split.count())
}

fn window(grants_whole: bool) -> u32 {
    if grants_whole { GET_WINDOW } else { WINDOW }
}

fn receive_of(window: u32) -> (u32, u32) {
    if window > WINDOW {
        RECEIVE_WHOLE
    } else {
        RECEIVE
    }
}

fn receive(shaped: &Shaped, grant: &HostGrant, row: &KindFacts, window: u32) -> u32 {
    let backed = AttachShape::puts_backed(row.puts, shaped.write_buffers, grant.free_slots);
    let lent = |puts| u32::try_from(PutConfig::lent_buffers(puts, window)).unwrap_or(u32::MAX);
    let large = match (shaped.shape.write_join, row.lends_large) {
        (0, _) => lent(shaped.puts),
        _ if row.pages_out.is_some() => lent(shaped.puts),
        (_, true) => lent(backed),
        (_, false) => backed.saturating_mul(window),
    };
    let data = large.saturating_add(shaped.small_puts.saturating_mul(SMALL_FRAGMENTS));
    let (least, reserve) = receive_of(window);
    least.max(reserve.saturating_add(data))
}

fn pools(
    commands: u32,
    report: u32,
    shaped: &Shaped,
    (receive, maintenance): (u32, u32),
) -> Vec<PoolSpec> {
    let pool = |kind, count, buffer_len| PoolSpec {
        kind,
        count,
        buffer_len,
    };
    let report = (report.max(4096)).next_power_of_two();
    let buffer_bytes = shaped.shape.buffer_bytes;
    let small = (shaped.small_puts > 0)
        .then(|| pool(PoolKind::ReceiveSmall, shaped.small_puts, SMALL_EXTENT));
    let pools = vec![
        pool(
            PoolKind::ReadResponse,
            shaped.read_buffers,
            shaped.read_buffer_bytes,
        ),
        pool(PoolKind::ReceiveWrite, shaped.write_buffers, buffer_bytes),
        pool(
            PoolKind::Maintenance,
            shaped.maintenance_buffers(),
            maintenance,
        ),
        pool(PoolKind::PacketReceive, receive, BUFFER_BYTES),
        pool(PoolKind::Reservation, commands, report),
        pool(PoolKind::PacketHeader, 512, 4096),
    ];
    pools.into_iter().chain(small).collect()
}

/// The plan's words for a refusal of the attach shape's rule under the grant `driver` of the plan's kind.
fn shape_words(refusal: &ShapeRefusal, driver: &DriverGrant) -> String {
    match *refusal {
        ShapeRefusal::ReportBound { bound, today } => format!(
            "the rate stated of the volume ends {bound} commands in half the Report deadline of {} \
             microseconds less the {REPORT_SERVICE_US} of a Report's own service, under the {today} commands \
             of the kind's table: a Report behind a full table would pass half its deadline, the rule's \
             target, so the plan raises the table to no such rate; state the rate the volume is provisioned \
             for, or state none and plan the kind's table",
            driver.report.map_or(0, |report| report.deadline_us)
        ),
        ShapeRefusal::BelowToday {
            member,
            derived,
            today,
        } => format!(
            "the grants give the shape's {member:?} {derived}, under the {today} of the kind's shape: the \
             driver's queue of {} commands, the plan's buffers and the clients leave it no more",
            driver.queue
        ),
        other => format!("attach shape: {other:?}"),
    }
}

#[path = "plan_sizing.rs"]
pub mod sizing;

#[cfg(test)]
#[path = "plan_tests.rs"]
pub(crate) mod tests;
#[cfg(test)]
pub(crate) use tests::{
    cpus, planned_pace, planned_shape, planned_suffix, shared_by, start_refusal,
};
#[cfg(test)]
#[path = "plan_owners_tests.rs"]
mod owners_tests;
#[cfg(test)]
#[path = "plan_range_tests.rs"]
mod range_tests;
