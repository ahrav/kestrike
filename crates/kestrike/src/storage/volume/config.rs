//! Volume configuration: the storage's capacity, slots, allocator work limit, placement, headroom watermarks, read share and record format; the per-tick limits; and every check attach runs.

use super::super::device::{DeriveRefusal, PoolKind, TableError};
use super::super::ledger::EngineBudgetExceeded;
use super::super::recovery::AreaRefusal;
use crate::failover::records::{Layout, LayoutRefusal};

/// The volume fields of [`StorageConfig`](super::super::StorageConfig); every field is required.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// `report_commands` is the driver's reservation-command share, from
/// [`Disk::reservation_limits`](crate::storage::Disk::reservation_limits) and
/// [`ReservationLimits::commands`](crate::storage::ReservationLimits::commands), or zero for a data-only driver.
/// Register, Report, Acquire, Preempt and Preempt-and-Abort all consume that share.
pub struct VolumeConfig {
    /// Raw capacity in bytes: a positive whole number of [`IO_UNIT`](super::super::IO_UNIT)s, at most `2^37` of them. Attach checks it against the device.
    pub raw_bytes: usize,
    /// Units reserved for recovery metadata; [`StorageConfig::validate`](super::super::StorageConfig::validate) requires `1 <= metadata_units < V`, where `V = raw_bytes / IO_UNIT`.
    pub metadata_units: u64,
    /// Object slot count `O`.
    pub slot_count: usize,
    /// Bitmap words, summary nodes and index nodes one extent reservation or return may visit, updates included; validation requires at least the bound the allocator derives from the payload units `P = V - metadata_units`, the slot count and the largest extent, and at most `ALLOC_SEARCH_WORDS_LIMIT`, `(usize::MAX - 22) / 2 - 22`.
    /// A reservation preflights the largest extent's bound, which equals every admitted extent's and is at most this many steps; a transfer return preflights the return work of what the slot holds (`Pool::held_work`), that bound for a direct extent or a sequence's whole return for a sequence handle; each debits the visits it makes; [`Storage::reserve_minimum`](crate::storage::Storage::reserve_minimum) includes this limit, and [`Storage::service_minimum`](crate::storage::Storage::service_minimum) includes, once per service pass, the largest extent's work bound plus a sequence visit's 22 steps when the volume carries a sequence arena; validation keeps the work bound at most this limit.
    pub alloc_search_words: usize,
    /// Read operations that may be live at once; each holds one table slot per outstanding command, at most `1 + read_ahead`.
    pub read_ops: u32,
    /// Table slots reads may hold at once; attach requires `1 <= read_commands` and `read_commands + metadata_commands + report_commands < depth`, refusing `MetadataCommandsOutOfRange` otherwise, so `depth - read_commands - metadata_commands - report_commands` slots stay for writes whatever the metadata commands claim.
    /// [`Volume::read`](super::Volume::read) returns `PoolExhausted` if the response buffer pool is empty. At admission, the read takes a response buffer for its first command. A command that finds the read share full returns any buffer it holds and waits for a later tick or grant. When the retry submits the command, the command takes a response buffer and a table slot. On the `ebs` kind (`ReadShare::Lent`), [`Volume::write_room`](super::Volume::write_room) counts lent read slots toward fill-write capacity.
    pub read_commands: u32,
    /// Commands a read may hold outstanding ahead of its current one, at most [`MAX_READ_AHEAD`](super::MAX_READ_AHEAD): a grant made while its current command is outstanding or verifying submits the next command at once, also while the first command's header is still unverified, so a record larger than one command streams up to `1 + read_ahead` commands at a time from its first command on. Zero reads one command at a time.
    pub read_ahead: u8,
    /// `metadata_commands` sets the metadata share of the command table. Attach requires `metadata_commands >= 1`, `read_commands + metadata_commands + report_commands < depth`, and at least `metadata_commands` maintenance buffers of one metadata block or larger. Root probes and RESET writes use one command at a time during attach. WARM-DEPTH in the `metadata` module governs a warm bootstrap's slot and suffix reads, and SURVEY-DEPTH there governs a cold bootstrap's survey reads. New fill writes may take the metadata slots left free after staged and outstanding metadata commands claim theirs. For each other staged metadata command, `submit` requires an outstanding metadata count below `metadata_commands` and a combined write and outstanding metadata count below the combined write and metadata shares. Submission also requires the metadata step's quota, authority, recovery I/O share, and room in the table and the device queue.
    pub metadata_commands: u32,
    /// `write_join` bounds the bytes of one joined write command; 0 disables joining. Attach requires a nonzero
    /// value to be a multiple of [`IO_UNIT`](super::super::IO_UNIT) and at most the bytes one write command may
    /// carry, and returns `WriteJoin` otherwise.
    /// A joined command that fails fails the fill of each of its members, so a payload unit whose writes the device
    /// keeps failing costs every fill of each joined command that covers it, for as long as that unit stands.
    pub write_join: u32,
    pub pages_out: u32,
    /// The most parts the allocator divides the payload into: with 8, a payload takes the most parts of eight, four and two whose share holds 6 GiB, and a payload under 12 GiB one. Each part's first unit stands at its own step of 2 GiB of device address. A placement of two units or more reads one leaf of the free-run index, up to 16 runs, and takes among its runs that hold the record the run whose part has the fewest records out, then the longest; runs of `2^24 - 1` units and more take turns by part. The host's plan gives 8 for the kind `nvme` and 1 for `ebs` and `hdd`.
    pub payload_parts: u32,
    pub best_fit: bool,
    pub hold_full: bool,
    /// Each first-format clear command, RESET root write, and suffix block permits up to `metadata_retries` retries with identical bytes after failed results. Its failed result number `metadata_retries + 1` records `MetadataFailed` and closes admission, for every value up to `u32::MAX`; attach requires at least one. A queue that refuses a submit as full spends nothing. While the device stays live, a clear or RESET submit refused for good ends the metadata at once and a suffix block's submit refused for good is one failed result. A submit refused `DeviceLost` or `DeviceGone` marks the volume lost and halts its metadata first: the RESET's outcome stays `Bootstrapping` and the block's count of failed results stays as it was. A checkpoint-unit command runs once with no retry. A failed clear or RESET write is staged again at once, and both run outside the recovery I/O share, so this count alone bounds the failed writes of one clear command or one RESET slot, `1 + metadata_retries` of them.
    pub metadata_retries: u32,
    /// The feed whose coverage positions the storage takes and every root records.
    pub feed: super::super::coverage::FeedContract,
    /// The physical-clock bounds publications convert under and every root records.
    pub clock: super::super::portable::ClockContract,
    /// The on-device record format every volume read verifies against.
    pub record: super::super::record::RecordConfig,
    /// Nodes the volume control mapping is bound to.
    pub nodes: super::super::placement::NodeMask,
    /// Roots of the sequence arena, 32 KiB each, whose blocks hold the extent sequences of promised objects of two or more extents; with zero roots every promise refuses `Blocks`. At most `u32::MAX / 1024`.
    pub block_roots: usize,
    /// Places of the kept-bytes table; validation requires at most `slot_count`.
    pub kept_tails: usize,
    pub kept_bytes: super::super::kept::KeptBytes,
    pub shared_tails: bool,
    /// Set where the plan asked for the tables of shared pages and its engine budget has none: the bytes that the
    /// budget lacks for them, and 0 where a cause other than the budget refused the plan with the tables.
    pub tails_short: Option<u64>,
    /// Set where this storage writes a removal as a name of the object's block and place in the journal, and clear where
    /// it writes the key whole. The owner's plan alone sets it, by the device's kind (set on `nvme`, clear on `ebs` and
    /// `hdd`); a start reads both forms whatever it says.
    pub short_removals: bool,
    /// Clean reserve `R` in [`IO_UNIT`](super::super::IO_UNIT)s: a claim of `C` charged units requires at least `C + R + U` free units, where `U` is the escrow of units promised to builders, and otherwise refuses `CleanReserve`, so every claim leaves `R` free beside the promised units. Validation requires `R >= 1`, `R + Cmax <= P` for the largest object's charged units `Cmax` and the payload units `P = V - metadata_units`, and with maintenance `R + Cmax <= low_units`.
    pub reserve_units: u64,
    /// Budgeted maintenance's headroom watermarks, or `None` for a storage that runs no maintenance, whose `maintain` refuses `NotConfigured` while admission is open and delegates to the close service after close.
    /// When present every value is required and checked; none has a default.
    pub maintenance: Option<VolumeWatermarks>,
    /// The recovery helpers' thread count and bounds for each warm attempt; attach requires every field positive and the byte bounds to hold one metadata block's window charge, the block's length in input bytes and 24 output bytes per input byte, the helpers' output factor, a validity floor every attach checks whether or not it starts a helper job, and charges both byte bounds to the engine budget.
    pub recovery: super::helpers::RecoveryLimits,
}

impl VolumeConfig {
    /// Whether the read, metadata and reservation shares of a command table of `depth` slots leave a write a slot:
    /// together they stay under the depth. An attach that reaches this check refuses
    /// [`AttachError::MetadataCommandsOutOfRange`] where they do not; its earlier checks refuse some such shares
    /// with other values, a read or a reservation share at the depth among them. A read or a metadata share of
    /// zero passes here and is refused there. Code that sizes a table ahead of an attach holds its shares to
    /// this rule.
    pub(crate) fn leaves_writes_a_slot(
        read_commands: u32,
        metadata_commands: u32,
        reservation_commands: u32,
        depth: u16,
    ) -> bool {
        u64::from(read_commands) + u64::from(metadata_commands) + u64::from(reservation_commands)
            < u64::from(depth)
    }
}

/// Validated volume geometry satisfies `payload_units = V - metadata_units` and `1 <= metadata_units < V`, where `V = raw_bytes / IO_UNIT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeGeometry {
    metadata_units: u64,
    payload_units: u64,
}

impl VolumeGeometry {
    pub(crate) fn new(metadata_units: u64, payload_units: u64) -> Self {
        debug_assert!(
            metadata_units > 0
                && payload_units > 0
                && metadata_units + payload_units <= super::super::extent::LOCATOR_START_LIMIT
        );
        Self {
            metadata_units,
            payload_units,
        }
    }

    pub fn metadata_units(&self) -> u64 {
        self.metadata_units
    }

    pub fn payload_units(&self) -> u64 {
        self.payload_units
    }

    pub fn volume_units(&self) -> u64 {
        self.metadata_units + self.payload_units
    }

    /// The recorded `layout` assigns `layout.units` device units to the prefix and the remaining `volume_units` to the payload.
    pub fn recorded(layout: &Layout, volume_units: u64) -> Result<Self, GeometryRefusal> {
        layout.check_floor().map_err(GeometryRefusal::Layout)?;
        if volume_units > super::super::extent::LOCATOR_START_LIMIT {
            return Err(GeometryRefusal::VolumeTooLarge {
                volume: volume_units,
            });
        }
        if layout.units >= volume_units {
            return Err(GeometryRefusal::PastVolume {
                units: layout.units,
                volume: volume_units,
            });
        }
        Ok(Self::new(layout.units, volume_units - layout.units))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeometryRefusal {
    Layout(LayoutRefusal),
    VolumeTooLarge {
        volume: u64,
    },
    /// The recorded prefix of `units` units reaches the end of a volume of `volume` units, which needs at least one payload unit after it.
    PastVolume {
        units: u64,
        volume: u64,
    },
}

/// The volume's headroom watermarks for budgeted maintenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeWatermarks {
    /// Maintenance seeks an eviction victim while free units plus units from evictions in flight total less than `low_units`.
    ///
    /// An empty volume maximizes placeable units at the [`placeable_ceiling`](super::super::ValidatedConfig::placeable_ceiling): the sum over the payload's parts of `L - (L mod c)` for a part of `L` units, which is `payload_units - (payload_units mod c)` on a payload of one part. `LowUnitsOutOfRange` caps `low_units` at that ceiling, so an empty volume satisfies the threshold when in-flight evictions are zero.
    ///
    /// An eviction whose retirement parks on a busy pool gate counts toward `in_flight_units` before service counts it toward `retired_units`, and in between the claimable units can fall short of the floor's bound. The owner's start check counts its PUTs alone; local fills claim against the same clean reserve, so a deployment that streams them beside PUTs sizes `low_units` from the floor of their sum.
    pub low_units: u64,
    /// Maintenance counts free slots, `Filling` slots, and slots with in-flight evictions toward `min_free_slots`. The floor satisfies `1 <= min_free_slots < O`.
    pub min_free_slots: usize,
    /// The retired charge allowance `T`: units of retired objects not yet
    /// returned at or above which fills refuse with pressure, and within
    /// which a discretionary victim's whole charge must fit; `T >= Cmax`, so
    /// an empty retired backlog admits one victim of any size.
    /// At `T = Cmax` a victim of `Cmax` units fills the allowance, and every
    /// fill refuses with pressure while the retired charge remains at `T`.
    pub retired_units: u64,
    /// The bound `S` on the domain's `apart_units`. `StorageConfig::validate` requires `S >= Cmax`.
    pub apart_units: u64,
    pub read_units: u64,
    pub spare_rights: usize,
}

/// Work one [`Volume::poll_storage`](super::Volume::poll_storage) call may do; every field is positive, and both bursts are at most the table depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickConfig {
    /// Commands the tick may submit; a tick can submit one joined command per open run in addition to these.
    pub submit_burst: u32,
    /// Terminals the tick may apply; also the capacity of the terminal scratch vector.
    pub terminal_burst: u32,
    /// Bytes of arrived reads one `Volume::poll_storage` call may fold into their running header and chunk checksums.
    pub validate_bytes: usize,
}

impl TickConfig {
    pub(crate) fn held_to(self, depth: u16) -> Self {
        let depth = u32::from(depth);
        Self {
            submit_burst: self.submit_burst.min(depth),
            terminal_burst: self.terminal_burst.min(depth),
            ..self
        }
    }
}

/// Why attach refused. The driver comes back unchanged, the caller's budget is unchanged, and no table exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachError {
    /// The machine or driver limits disagree with the serving bounds.
    AuthorityBounds,
    /// The serving machine's session differs from the authority's session.
    AuthoritySession,
    /// The storage is not live: it is finalizing or drained.
    TornDown,
    /// The storage's admission is closed. Finalization keeps an inspection it paid for on the premise that nothing
    /// claims a slot after the cutoff, so a volume, whose bootstrap installs restored slots, never attaches past it.
    Closed,
    /// The arena holds no pool of this storage kind.
    MissingKind(PoolKind),
    /// A [`TickConfig`] field is zero.
    ZeroTickField,
    /// The larger burst exceeds the table depth.
    BurstAboveDepth {
        burst: u32,
        depth: u16,
    },
    /// `read_commands` is zero or at least the table depth.
    ReadCommandsOutOfRange {
        read_commands: u32,
        depth: u16,
    },
    /// `read_ahead` exceeds [`MAX_READ_AHEAD`](super::MAX_READ_AHEAD).
    ReadAheadOutOfRange {
        read_ahead: u8,
    },
    /// `Disk::attach_facts` returned `None`; attach derives the persistence profile from those facts.
    NoAttachFacts,
    /// The attach facts admit no persistence profile.
    Profile(DeriveRefusal),
    /// The metadata prefix fails to tile in qualifying blocks of the profile's unit.
    Metadata(AreaRefusal),
    /// `metadata_commands` or `metadata_retries` is zero.
    ZeroMetadataField,
    /// The maintenance pool has `buffers` free buffers of `buffer_len` bytes, fewer than `metadata_commands` or each shorter than one metadata block.
    MaintenanceShort {
        buffers: u32,
        buffer_len: u32,
    },
    /// the read, metadata and driver Report shares together reach the table depth, leaving fills no table slot.
    MetadataCommandsOutOfRange {
        read_commands: u32,
        metadata_commands: u32,
        reservation_commands: u32,
        depth: u16,
    },
    /// The physical-clock provider's readings name another scale than the storage's clock contract.
    ClockScale {
        provider: super::super::portable::ClockScale,
        contract: super::super::portable::ClockScale,
    },
    /// `chunk_len` does not divide the receive-write buffer length.
    ChunkLenNotDividingBuffer {
        chunk_len: u32,
        buffer_len: u32,
    },
    /// The windows that hold the largest admissible local header and the first payload chunk, `(floor(max_header_bytes / chunk_len) + 1) * chunk_len` bytes, exceed `min(read-response buffer length, max_transfer)`.
    ReadCommandFit {
        needed: u64,
        limit: u64,
    },
    ReceiveBuffersBelowFills {
        buffers: u32,
        needed: usize,
    },
    /// The driver's geometry is invalid, the depth is zero, or the depth exceeds the device's queue depth.
    Table(TableError),
    /// The volume's `raw_bytes` exceed the device's validated `capacity`, so the volume's last units would lie past the device's end.
    VolumeExceedsDevice {
        raw_bytes: u64,
        capacity: u64,
    },
    /// The table and the volume's arrays, with a warm source also its envelope, together exceed the caller's budget.
    Envelope(EngineBudgetExceeded),
    /// Attach returns `WriteJoin` when `write_join % IO_UNIT != 0` or `write_join > write_max`, where `write_max`
    /// is the bytes one write command may carry.
    WriteJoin {
        write_join: u32,
        write_max: u32,
    },
    /// This storage already attached a volume; attach succeeds once per storage.
    AlreadyAttached,
    /// A [`RecoveryLimits`](super::helpers::RecoveryLimits) count is zero, `helpers` exceeds `jobs`, the CPU set is empty, a byte bound holds less than one `unit`-byte metadata block's window charge (`unit` input bytes and `24 * unit` output bytes, the helpers' output factor), or the recovery I/O share's owner part holds less than one `unit`-byte metadata block plus one suffix block, or the share has a zero interval, no owner or more than 128 owners; with a warm source, less than one `unit`-byte slot read's charge or one destination guard's bytes, fewer `jobs` than the reader's windows and destinations, or an owner part below one slot read plus one suffix block. `unit` is the length the refusing check compared against: the metadata block length for the helper counts and byte bounds; the larger of the metadata block and a warm source's slot read for the recovery I/O share, its interval and owner count included; the slot read length for a warm source's window, guard and job bounds; and one `IO_UNIT` when the warm plan's estimate overflows, which no recovery limit fixes. Equal lengths identify no single check, so the caller tests every condition listed here against its limits.
    RecoveryLimits {
        unit: u32,
    },
    /// The warm source's records layout spans `units` and the volume's metadata prefix `metadata_units`, two different
    /// counts; a restored locator names a payload unit after the layout's units.
    NamedSlot {
        units: u64,
        metadata_units: u64,
    },
}

/// The clock contract of [`test_volume`]: smeared UTC, readings up to 4 ms wide, no rate error.
#[cfg(any(test, feature = "measure"))]
pub(crate) const TEST_CLOCK: super::super::portable::ClockContract =
    super::super::portable::ClockContract {
        scale: super::super::portable::ClockScale::UtcSmeared,
        max_uncertainty_ns: 4_000_000,
        rate_error_ppb: 0,
        provenance: 1,
    };

/// The feed contract of [`test_volume`].
#[cfg(any(test, feature = "measure"))]
pub(crate) const TEST_FEED: super::super::coverage::FeedContract =
    super::super::coverage::FeedContract {
        authority: [0xFE; 16],
        contract: 1,
    };

/// The metadata units of [`test_volume`]: the root area of [`ROOT_UNITS`](crate::failover::records::ROOT_UNITS) units
/// and the eight units past it.
#[cfg(test)]
pub(crate) const TEST_METADATA_UNITS: u64 = 16;

/// A [`TEST_METADATA_UNITS`]-unit metadata prefix, the root area and the units past it, precedes the `payload_bytes` payload, so the volume's `raw_bytes` are `payload_bytes + TEST_METADATA_UNITS * IO_UNIT`.
#[cfg(test)]
pub(crate) fn test_volume(payload_bytes: usize, slot_count: usize) -> VolumeConfig {
    test_volume_with(payload_bytes, TEST_METADATA_UNITS, slot_count)
}

#[cfg(any(test, feature = "measure"))]
pub(crate) fn test_volume_with(
    payload_bytes: usize,
    metadata_units: u64,
    slot_count: usize,
) -> VolumeConfig {
    let cpus = super::CpuSet::current().expect("the thread's affinity mask");
    test_volume_on(cpus, payload_bytes, metadata_units, slot_count)
}

#[cfg(any(test, feature = "measure"))]
pub(crate) fn test_volume_on(
    cpus: super::CpuSet,
    payload_bytes: usize,
    metadata_units: u64,
    slot_count: usize,
) -> VolumeConfig {
    VolumeConfig {
        raw_bytes: payload_bytes + metadata_units as usize * super::super::IO_UNIT,
        metadata_units,
        slot_count,
        alloc_search_words: super::super::extent::work_bound(
            (payload_bytes / super::super::IO_UNIT) as u64,
            slot_count,
            1,
        ),
        read_ops: 2,
        read_commands: 2,
        read_ahead: 0,
        metadata_commands: 1,
        write_join: 0,
        pages_out: 0,
        payload_parts: 1,
        best_fit: false,
        hold_full: false,
        metadata_retries: 2,
        clock: TEST_CLOCK,
        feed: TEST_FEED,
        block_roots: 0,
        kept_tails: 0,
        kept_bytes: super::super::kept::KeptBytes::of(128),
        shared_tails: false,
        tails_short: None,
        short_removals: false,
        reserve_units: 1,
        record: super::super::record::RecordConfig { chunk_len: 8192 },
        nodes: super::super::placement::NodeMask::from_nodes(&[0]).expect("node zero fits"),
        maintenance: None,
        recovery: test_recovery_on(cpus),
    }
}

/// The recovery limits of [`test_volume`]: two helpers on the calling thread's CPUs, four live jobs, room for four 4 KiB blocks, and a recovery I/O share of 1 TiB per tick for one owner.
#[cfg(test)]
pub(crate) fn test_recovery() -> super::helpers::RecoveryLimits {
    test_recovery_on(super::CpuSet::current().expect("the thread's affinity mask"))
}

#[cfg(any(test, feature = "measure"))]
fn test_recovery_on(cpus: super::CpuSet) -> super::helpers::RecoveryLimits {
    super::helpers::RecoveryLimits {
        cpus,
        helpers: 2,
        jobs: 4,
        input_bytes: 4 * 4096,
        output_bytes: 4 * 4096 * super::helpers::OUTPUT_PER_BYTE,
        adopt: 4,
        io: super::super::recovery::HostShare {
            bytes: 1 << 40,
            interval: 1,
            owners: 1,
        },
    }
}
