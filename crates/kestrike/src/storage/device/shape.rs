//! SHAPE-IS-EXACT: [`AttachShape::admit_granted`] requires the storage bounds, both arena buffer lengths, and the
//! table depth to match the selected shape exactly.
//!
//! DEVICE-GRANTS-SHAPE: [`AttachShape::admit_granted`] requires [`CommandTable::check_driver`] to accept a table
//! of `table_depth` slots over the device. [`AttachShape::select`] returns a `buffer_bytes` at or below its
//! `granted` argument, and `admit_granted` checks only the shape [`AttachShape::granted`] returns.
//! `AttachShape::granted` uses the shape for `facts.kind` when `attach_facts()` returns `Some(facts)` and
//! `max_transfer >= shape.buffer_bytes`; otherwise it calls `select(max_transfer, chunk)`.
//! [`AttachShape::expected`] derives the pre-attach shape from the device kind
//! and the record chunk length.
//!
//! SHAPE-FOLLOWS-GRANT: [`AttachShape::admit_serving`] derives the shape a start asks from the queue of its
//! kind's row, from the largest transfer its driver states and the reservation limits' commands and Report
//! deadline, and from its caller's [`HostGrant`], and requires the storage bounds, both arena buffer lengths and
//! the table depth to match that shape exactly. It returns the shape the start attaches with. Where the driver
//! keeps the asked table that is the asked shape. Where the driver keeps fewer commands it is the rule's result
//! under the driver's own queue with its small PUTs held to the asked count: the buffers are the asked ones, and
//! each count is at or under the asked one, so the storage and the arena that stand hold it.
//!
//! ONE-RULE: [`AttachShape::derive`] is the one body that turns what the driver grants ([`DriverGrant`]), what
//! the host grants and what is stated of the volume ([`HostGrant`]) into a [`Shaped`]: the attach shape with the
//! write share, the buffer counts, the GETs and the PUTs that go with it. The kinds enter it as rows of data
//! ([`KindFacts`]), and its body names no kind.
//!
//! SHARES-FIT: in every result the read, metadata, reservation and write shares sum to the table's depth, the
//! depth is at most the driver's queue, the read buffers hold [`AttachShape::BUFFERS_PER_READ`] and one for each
//! command read ahead for every GET, each PUT has a write command and a write buffer beside the commands' own, and
//! the PUTs are at most [`PUTS_MAX`].
//! A result that follows its grants holds at most one PUT of either class per [`SLOTS_A_PUT`] free slots in
//! [`HostGrant::free_slots`].

use super::super::checkpoint::READ_DEPTH;
use super::super::geometry::{EXTENT_CHARGE_LIMIT, LOCAL_HEADER_LIMIT};
use super::super::kept::KEPT_MAX;
use super::super::kept::KeptBytes;
use super::super::os::Platform;
use super::super::owner::Storage;
use super::super::record::first_window_end;
use super::super::tail_page::MEMBER_UNITS;
use super::super::volume::MAX_READ_AHEAD;
use super::acceptance::serving_selected;
use super::arena::BufferArena;
use super::config::{PoolKind, PoolSpec};
use super::disk::Disk;
use super::geometry::{DeviceGeometry, ValidDeviceGeometry};
use super::identify::{AttachFacts, ReadShare};
use super::parts::{self, Shares};
use super::reservation::ReservationLimits;
use super::spdk::{LONG_PARTS, completion_cap};
use super::table::{TableError, check_geometry};
use crate::bind::DeviceKind;

/// The most slots one walk turn of a capture pass visits, whatever the device kind.
pub(crate) const WALK_SLOTS_MOST: u32 = 10 * AttachShape::UNIT_ENTRIES as u32;
const _: () = assert!(WALK_SLOTS_MOST == 410);

/// Split reads on `hdd` require a first part of at least `RUN_HEAD` bytes.
pub(crate) const RUN_HEAD: u32 = 32_768;

const _: () = assert!(
    matches!(AttachShape::whole_beside(DeviceKind::Hdd), Some(8)),
    "each of eight gets leaves in parts, and a ninth read leaves whole"
);

/// The bounds [`Volume::attach`](crate::storage::Volume::attach) takes from its storage, its arena and its table
/// depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachShape {
    /// `VolumeConfig::read_ops`: the most reads live at once.
    pub read_ops: u32,
    /// `VolumeConfig::read_commands`: table slots the reads hold together.
    pub read_commands: u32,
    /// `VolumeConfig::read_ahead`: commands a read holds ahead of its current one.
    pub read_ahead: u8,
    pub buffer_bytes: u32,
    pub table_depth: u16,
    pub metadata_commands: u32,
    /// `VolumeConfig::write_join` limits bytes per joined write command; 0 disables joining.
    pub write_join: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeMember {
    ReadOps,
    ReadCommands,
    ReadAhead,
    /// The buffer length of the arena's read-response pool.
    ReadBuffer,
    /// The buffer length of the arena's receive-write pool.
    ReceiveBuffer,
    TableDepth,
    MetadataCommands,
    WriteJoin,
    /// [`Shaped::write_commands`]: the table slots the shares leave the writes.
    WriteCommands,
    /// [`Shaped::read_buffers`]: the count of the arena's read-response pool.
    ReadBuffers,
    /// [`Shaped::write_buffers`]: the count of the arena's receive-write pool.
    WriteBuffers,
    /// [`Shaped::puts`].
    Puts,
    /// [`Shaped::open_writes`].
    OpenWrites,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeRefusal {
    /// The driver's attach facts report `DeviceKind::Nvme` or `DeviceKind::Hdd`.
    Kind(DeviceKind),
    /// The attach's inputs give `held` for `member`; the shape holds `shape`.
    Departs {
        member: ShapeMember,
        held: u32,
        shape: u32,
    },
    /// [`AttachShape::select`] returns `HeaderFit` when the buffer length it derives from `granted` is less than
    /// the storage's record chunk length `chunk`.
    HeaderFit { granted: u32, chunk: u32 },
    /// [`CommandTable::check_driver`] refused a table of the attach's depth over the device.
    Table(TableError),
    /// The rate stated of the volume holds the table to `bound` commands inside half the Report deadline less
    /// [`REPORT_SERVICE_US`], under the `today` commands of the kind's shape of [`AttachShape::granted`].
    ReportBound { bound: u32, today: u32 },
    /// The grants give `member` the value `derived`, under the `today` of the kind's shape of
    /// [`AttachShape::granted`] and the counts beside it.
    BelowToday {
        member: ShapeMember,
        derived: u32,
        today: u32,
    },
}

/// A volume's reserve of payload units and object slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rest {
    /// Units of [`IO_UNIT`](super::super::IO_UNIT) bytes.
    pub(crate) units: u64,
    pub(crate) slots: usize,
}

impl Rest {
    pub const NONE: Self = Self { units: 0, slots: 0 };

    pub(crate) const SHARE: u64 = 16;

    /// [`AttachShape::rest_stated`] caps reserve units at `units / STATED_SHARE` and reserve slots at
    /// `slots / STATED_SHARE`, or at [`AttachShape::rest_above`] in a plan with small places where that is more.
    pub(crate) const STATED_SHARE: u64 = 32;

    /// Two round trips of a store of 20 ms, taken twice: a step is asked once half of the rest waits, and the
    /// other half holds the removals of the step that is out and of the one behind it.
    pub(crate) const WAIT_MS: u64 = 2 * 2 * 20;

    /// What a plan's marks hold for removals: half of [`Rest::WAIT_MS`] until a step is asked, and three calls of a store
    /// of 44 ms, the call that is out, the view or the publication that goes next, and the step's own.
    pub(crate) const KEPT_WAIT_MS: u64 = Self::WAIT_MS / 2 + Self::CALLS_WAIT_MS;

    pub(crate) const CALLS_WAIT_MS: u64 = 3 * 44;

    /// The most objects one owner removes in a second: one for each fill on a full table, at the 108,000 fills of
    /// 4,096 bytes that one owner's thread was read to take on a volume of 256,000 operations a second.
    pub(crate) const OWNER_REMOVES: u64 = 108_000;

    /// Slot estimates assume `OBJECT_BYTES` bytes per object.
    pub(crate) const OBJECT_BYTES: u64 = 68_400;

    /// For `None` throughput, slot and unit estimates assume 320 commands per second at 262,144 bytes per command.
    pub(crate) const LEAST_BYTES: u64 = 320 * 262_144;

    /// The part of a stated rate's rest that the storage is told to hold, which asks for a step once half of it waits:
    /// [`Rest::WAIT_MS`] of [`Rest::KEPT_WAIT_MS`].
    pub(crate) const fn told(self) -> Self {
        Self {
            units: (self.units as u128 * Self::WAIT_MS as u128 / Self::KEPT_WAIT_MS as u128) as u64,
            slots: self.slots * Self::WAIT_MS as usize / Self::KEPT_WAIT_MS as usize,
        }
    }

    /// The greater of each count.
    pub(crate) fn raised(self, other: Self) -> Self {
        Self {
            units: self.units.max(other.units),
            slots: self.slots.max(other.slots),
        }
    }

    const fn within(
        share: u64,
        (most_units, most_slots): (u64, usize),
        units: u64,
        slots: usize,
    ) -> Self {
        let (units, slots) = (units / share, slots / share as usize);
        Self {
            units: if units < most_units {
                units
            } else {
                most_units
            },
            slots: if slots < most_slots {
                slots
            } else {
                most_slots
            },
        }
    }
}

/// `ShapeHeld` carries the [`ShapeMember`] values supplied by storage and the arena, and the storage's record
/// chunk length. Callers pass table depth separately as `depth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShapeHeld {
    pub(crate) read_ops: u32,
    pub(crate) read_commands: u32,
    pub(crate) read_ahead: u8,
    pub(crate) read_buffer: u32,
    pub(crate) receive_buffer: u32,
    pub(crate) metadata_commands: u32,
    pub(crate) write_join: u32,
    pub(crate) chunk: u32,
}

/// The most large PUTs a result holds: an `ebs` plan's 96 write buffers back 48 PUTs at two buffers per PUT.
/// Each kind's row states its own count ([`KindFacts::puts`]).
pub const PUTS_MAX: u32 = 48;

/// The most PUTs of both classes together that any kind's row admits.
pub(crate) const PUTS_MOST: u32 = {
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];
    let (mut most, mut at) = (0, 0);
    while at < kinds.len() {
        let facts = AttachShape::facts(kinds[at]);
        let all = match facts.puts_all {
            Some(all) if all > facts.puts => all,
            _ => facts.puts,
        };
        if all > most {
            most = all;
        }
        at += 1;
    }
    most
};

/// The free object slots a plan budgets for each PUT of either class.
pub const SLOTS_A_PUT: u32 = 2;

/// `SMALL_EXTENT` is the maximum record length in bytes for [`PutClass::Small`].
pub const SMALL_EXTENT: u32 = 16_384;

/// The record's length in bytes determines its `PutClass`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutClass {
    Small,
    Large,
}

impl PutClass {
    pub const fn of(extent_bytes: u64) -> Self {
        if extent_bytes <= SMALL_EXTENT as u64 {
            Self::Small
        } else {
            Self::Large
        }
    }

    pub const fn pool(self) -> PoolKind {
        match self {
            Self::Small => PoolKind::ReceiveSmall,
            Self::Large => PoolKind::ReceiveWrite,
        }
    }
}

/// The counts beside the shape of [`AttachShape::granted`]: the read-response and the receive-write buffers of
/// an owner's arena and its PUTs.
const TODAY: (u32, u32, u32) = (64, 8, 4);

/// What the rule takes of a device kind, one row a kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct KindFacts {
    /// The largest transfer the kind's driver is expected to grant, in bytes.
    pub(crate) transfer: u32,
    pub(crate) queue: u32,
    pub(crate) follows: Follows,
    /// Whether the kind's fill writes may hold the read share's idle slots: the answer of
    /// `DeviceAcceptance::read_share` for the kind.
    pub(crate) read_share: ReadShare,
    /// The most work of one turn's maintenance call on the kind, in multiples of the storage's least
    /// ([`Shaped::maintain`]).
    pub(crate) maintain: u32,
    /// Whether a call on the kind takes the storage's least while its volume has room and `maintain` times it
    /// under need (`OwnerConfig::maintain_by_marks`). A kind that states false takes `maintain` times the least
    /// in every call.
    pub(crate) maintain_by_marks: bool,
    /// The most uploads live beside which an owner holds a longer body's fragments from its checking threads until
    /// the body's write commands are out (`OwnerConfig::held_uploads`). The hold ends a lone large fill sooner. It
    /// takes 181 to 502 instructions of a mean fill on `ebs`, where the owner's thread bounds a fast volume, so
    /// that row hands over at once.
    pub(crate) held_uploads: u32,
    /// The most PUTs a result of the kind's row holds, at most [`PUTS_MAX`].
    pub(crate) puts: u32,
    pub(crate) reads: Option<u32>,
    /// The most read commands that a record of the longest transfer leaves in, on a volume that states
    /// [`FAST_OPERATIONS`] or more.
    pub(crate) read_parts: u32,
    /// The most read buffers that the longest transfer is cut in, each as long as a write command of a large fill.
    pub(crate) write_parts: u32,
    /// Where a large write leaves in more commands than `write_parts` ([`few_cut`](Self::few_cut)).
    pub(crate) few_writes: Option<FewWrites>,
    /// Whether one object's commands leave side by side. An `io2` volume at its limit was read to charge adjoining
    /// commands that stand one behind another on one queue pair as one operation of up to 262,144 bytes, and to end
    /// that joining at another command of 16,384 bytes or more between two of them.
    pub(crate) side_by_side: bool,
    pub(crate) best_fit: bool,
    pub(crate) hold_full: bool,
    pub(crate) write_join: u32,
    pub(crate) small_join: Option<u32>,
    pub(crate) pages_out: Option<u32>,
    pub(crate) page_wait_us: u64,
    pub(crate) lends_large: bool,
    /// When `whole_unit` is true, a read of a one-unit extent covers the full unit.
    pub(crate) whole_unit: bool,
    /// `Some(limit)` caps the sum of `puts` and `small_puts` at `limit`; `None` yields `small_puts = 0`.
    pub(crate) puts_all: Option<u32>,
    pub(crate) one_copy: bool,
    pub(crate) kept_bytes: KeptBytes,
    /// `bodies_out` sets the drive-wide limit, in bytes, on GET records read at once across all owners.
    pub(crate) bodies_out: Option<u64>,
    pub(crate) read_count: bool,
    /// The fragments of an upload that an owner takes ahead of its READY (`PutConfig::ahead`): none on a rotating
    /// drive, where one costs its writes their order by place.
    pub(crate) put_ahead: u32,
    /// The plan states this value as `PutConfig::ahead_large`.
    pub(crate) put_ahead_large: u32,
    pub(crate) follows_fills: bool,
}

/// A large write leaves in `parts` commands where at most `others` other write commands stand open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FewWrites {
    pub(crate) others: u32,
    pub(crate) parts: u32,
    /// The other end of the count: a large write leaves in one command where at most one in `whole_of` of the volume's
    /// write commands is free and the volume's score of full time is high enough (`FULL_PART`). Every part of it would wait there
    /// for a place of its own, and each command costs the owner's thread its submit and its end.
    pub(crate) whole_of: Option<u32>,
}

/// Where a kind's shape follows its grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Follows {
    /// Where a rate is stated of the volume.
    Stated,
    /// `Always` satisfies the `follows` check when the host states a command rate, or when `driver.report` is `None`
    /// and the host grants at least one read or write byte.
    Always,
}

/// The reservation share of a device with Reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReportShare {
    /// Table slots the reservation commands hold.
    pub commands: u32,
    /// The Report deadline, in microseconds.
    pub deadline_us: u64,
}

/// What the driver grants an attach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverGrant {
    /// Commands the driver keeps accepted at once.
    pub queue: u32,
    /// The largest transfer one command carries, in bytes.
    pub transfer: u32,
    /// `None` on a device with no Reports.
    pub report: Option<ReportShare>,
}

impl DriverGrant {
    /// The grant a driver of `kind` is expected to give, ahead of its device: the queue and the transfer of the
    /// kind's row. A start that holds no device derives its shape from this grant, and its attach derives again
    /// from [`DriverGrant::of`].
    pub fn expected(kind: DeviceKind, report: Option<ReportShare>) -> Self {
        let facts = AttachShape::facts(kind);
        Self {
            queue: AttachShape::asked(kind),
            transfer: facts.transfer,
            report,
        }
    }

    /// The grant a driver states: its geometry's queue depth and largest transfer, and the commands and the Report
    /// deadline of its reservation limits.
    pub fn of(geometry: ValidDeviceGeometry, reservation: Option<ReservationLimits>) -> Self {
        Self {
            queue: geometry.queue_depth(),
            transfer: geometry.max_transfer(),
            report: reservation.map(ReportShare::of),
        }
    }
}

impl ReportShare {
    pub fn of(limits: ReservationLimits) -> Self {
        Self {
            commands: limits.commands(),
            deadline_us: limits.report_timeout(),
        }
    }
}

/// What the host grants an owner, and what is stated of the owner's volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostGrant {
    /// Bytes of read-response buffers.
    pub read_bytes: u64,
    /// Bytes of receive-write buffers.
    pub write_bytes: u64,
    /// The commands the volume is stated to complete in a second.
    pub operations: Option<u64>,
    /// The bytes the volume is stated to transfer in a second.
    pub bytes: Option<u64>,
    /// The owner's clients: the rule leaves a write command for each.
    pub clients: u16,
    /// The extents of the largest object the host admits. A read holds ahead the commands of that object beyond
    /// its first, so the read-ahead follows the count when objects of more extents are admitted. Zero counts as
    /// one.
    pub extents: u32,
    /// The most writes the host lets stand open at once, lent read slots counted. `None` leaves the count to the
    /// rule. A caller sets it below the table's write share where a full table of writes delays a Report.
    pub open_writes: Option<u32>,
    /// `free_slots` counts the object slots the storage's maintenance keeps free. A result holds one PUT per
    /// [`SLOTS_A_PUT`] of them: large PUTs up to the row's count ([`AttachShape::puts_backed`]), and small PUTs
    /// from the slots beyond [`HostGrant::SPARE_SLOTS`] and beyond those the large PUTs take. `None` states
    /// [`HostGrant::SPARE_SLOTS`] slots to the large PUTs and gives the result zero small PUTs.
    pub free_slots: Option<u32>,
    /// `owners` counts all owners sharing the drive, including the requesting owner.
    pub owners: u16,
}

impl HostGrant {
    /// The free object slots of a grant that states none: the spare slots every layout keeps, which back
    /// `SPARE_SLOTS / SLOTS_A_PUT` large PUTs.
    pub const SPARE_SLOTS: u32 = 64;

    /// The grant of a start that states no rate and grants no bytes. Under it each kind of
    /// [`AttachShape::facts`] keeps the shape of [`AttachShape::granted`].
    pub const UNSTATED: Self = Self {
        read_bytes: 0,
        write_bytes: 0,
        operations: None,
        bytes: None,
        clients: 0,
        extents: 1,
        open_writes: None,
        free_slots: None,
        owners: 1,
    };

    pub(crate) const fn planned(kind: DeviceKind) -> Self {
        let (read_bytes, write_bytes) = AttachShape::grant_bytes(kind);
        Self {
            read_bytes,
            write_bytes,
            ..Self::UNSTATED
        }
    }

    /// An `ebs` grant with an operations rate of at least [`FAST_OPERATIONS`] supports [`FAST_WRITES`] write commands
    /// alongside [`PUTS_MAX`] PUTs.
    pub(crate) fn stated(kind: DeviceKind, operations: Option<u64>, bytes: Option<u64>) -> Self {
        let planned = Self::planned(kind);
        let fast = AttachShape::takes_rate(kind)
            && operations.is_some_and(|operations| operations >= FAST_OPERATIONS);
        Self {
            operations,
            bytes,
            write_bytes: match fast {
                true => {
                    u64::from(PUTS_MAX + FAST_WRITES) * u64::from(AttachShape::expected_grant(kind))
                }
                false => planned.write_bytes,
            },
            ..planned
        }
    }

    /// Whether the volume states [`FAST_OPERATIONS`] operations a second or more.
    const fn is_fast(&self) -> bool {
        matches!(self.operations, Some(operations) if operations >= FAST_OPERATIONS)
    }

    /// Whether both rates of the owner's volume are stated.
    pub(crate) const fn states_rates(&self) -> bool {
        self.operations.is_some() && self.bytes.is_some()
    }

    /// The commands of at most `buffer` bytes the volume is stated to complete in a second: the lesser of the
    /// stated operations and of the stated bytes over one command's, or `None` where neither is stated. Both
    /// count, since a volume ends a command no sooner than either rate admits.
    pub(super) fn commands_a_second(&self, buffer: u32) -> Option<u64> {
        let by_bytes = self.bytes.map(|bytes| bytes / u64::from(buffer.max(1)));
        match (self.operations, by_bytes) {
            (Some(operations), Some(by_bytes)) => Some(operations.min(by_bytes)),
            (operations, by_bytes) => operations.or(by_bytes),
        }
    }
}

/// The one result of [`AttachShape::derive`]: the attach shape and the values an owner's start takes with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shaped {
    pub shape: AttachShape,
    /// Table slots the read, metadata and reservation shares leave the writes.
    pub write_commands: u32,
    /// Buffers of the arena's read-response pool, each of `read_buffer_bytes`.
    pub read_buffers: u32,
    /// One read command can return at most `read_buffer_bytes` bytes.
    pub read_buffer_bytes: u32,
    /// Buffers of the arena's receive-write pool, each of `shape.buffer_bytes`.
    pub write_buffers: u32,
    /// GETs the owner holds at once.
    pub gets: u32,
    pub get_bytes: Option<u64>,
    /// PUTs the owner holds at once.
    pub puts: u32,
    /// `small_puts` counts the PUTs of [`PutClass::Small`] the owner holds at once beside `puts`.
    pub small_puts: u32,
    /// The most writes that stand open at the device at once, lent read slots counted. For the kind's shape of
    /// [`AttachShape::granted`] it is what the lending gives: the write share, the metadata slots a write may
    /// take while no metadata command claims them and, on a kind that lends them, the idle read slots but one.
    /// For a shape that follows its grants it is the commands the PUTs write at once, at most the lending's
    /// count, and at most the write and the metadata shares where a large record is written in several commands. A caller's [`HostGrant::open_writes`] holds either to its own. `Volume::bound_open_writes` holds
    /// a volume to it.
    pub open_writes: u32,
    /// The most work an owner funds one turn's maintenance call with, in multiples of its storage's least, which the
    /// storage states once it is initialized. One funds the least. A kind whose row goes by the marks funds the
    /// least while its volume has room (`KindFacts::maintain_by_marks`).
    pub maintain: u32,
}

impl Shaped {
    /// `shape` with the counts that stand beside the shape of [`AttachShape::granted`]: the write share its table
    /// leaves beside `report`, a GET for each read operation, [`TODAY`], the open writes the lending of
    /// `read_share` gives that shape, and the row's maintenance work.
    fn today(
        shape: AttachShape,
        report: Option<ReportShare>,
        (read_share, maintain): (ReadShare, u32),
    ) -> Self {
        let held = (shape.read_commands)
            .saturating_add(shape.metadata_commands)
            .saturating_add(report.map_or(0, |report| report.commands));
        let (read_buffers, write_buffers, puts) = TODAY;
        let write_commands = u32::from(shape.table_depth).saturating_sub(held);
        Self {
            shape,
            write_commands,
            read_buffers,
            read_buffer_bytes: shape.buffer_bytes,
            write_buffers,
            gets: shape.read_ops,
            get_bytes: None,
            puts,
            small_puts: 0,
            open_writes: lent_to(&shape, write_commands, read_share),
            maintain,
        }
    }

    /// Buffers of the arena's maintenance pool, each of `AttachShape::maintenance_bytes`.
    pub fn maintenance_buffers(&self) -> u32 {
        self.shape.maintenance()
    }
}

/// The most writes the volume's own lending lets stand open over `shape` with a write share of `write_commands`:
/// the share, the metadata slots, and under [`ReadShare::Lent`] every read slot but one, which stays for an
/// arriving read.
fn lent_to(shape: &AttachShape, write_commands: u32, read_share: ReadShare) -> u32 {
    let lent = match read_share {
        ReadShare::Lent => shape.read_commands.saturating_sub(1),
        ReadShare::Kept => 0,
    };
    write_commands
        .saturating_add(shape.metadata_commands)
        .saturating_add(lent)
}

/// The microseconds of half a Report's deadline that [`report_bound`] leaves for the Report's own service.
/// The figure follows a reading on a volume of 1,000 operations a second: a Report on the idle volume took
/// 3.8 ms, and each command ahead of it about 1.0 ms more. It stands over the greatest of 1,711 readings of a
/// Report on an idle `io2` volume in one night, 4.8 ms. Both are measurements, and the provider guarantees no
/// such time.
pub const REPORT_SERVICE_US: u64 = 5_000;

/// The most commands a table holds on a device whose Report returns inside `deadline_us` microseconds, where the
/// volume completes `rate` commands a second: the commands of half the deadline less [`REPORT_SERVICE_US`].
///
/// The argument is about availability. A Report takes a slot of its own, and the device ends it behind the
/// commands it accepted earlier, at most the table's other slots. A volume that completes `rate` commands a
/// second ends the table's commands in half the deadline less the Report's own service, so the Report returns
/// inside that half. A Report past its deadline renews no serving window, so an owner whose Reports stay late
/// serves to its window's end and nothing behind it, and writes nothing.
fn report_bound(deadline_us: u64, rate: u64) -> u32 {
    // A deadline of twice the service or less leaves the table no time, and the bound is 0.
    let table_us = deadline_us.saturating_sub(2 * REPORT_SERVICE_US);
    let commands = u128::from(table_us) * u128::from(rate) / 2_000_000;
    u32::try_from(commands).unwrap_or(u32::MAX)
}

pub const RATE_NEED_US: u64 = 6_000;

const FAST_OPERATIONS: u64 = 172_856;

const FAST_WRITES: u32 = 61;

fn rate_need(operations: u64) -> u32 {
    let commands = u128::from(operations) * u128::from(RATE_NEED_US) / 1_000_000;
    u32::try_from(commands).unwrap_or(u32::MAX)
}

/// The read commands of one transfer: the largest power of two, at most `most`, that the stated rates afford.
fn read_parts(most: u32, host: &HostGrant, buffer: u32, chunk: u32) -> u32 {
    let (Some(operations), Some(bytes)) = (host.operations, host.bytes) else {
        return 1;
    };
    let afforded = u128::from(operations) * u128::from(buffer) / u128::from(bytes.max(1));
    let afforded = u32::try_from(afforded.min(u128::from(most))).unwrap_or(most);
    let mut parts = afforded.checked_ilog2().map_or(1, |log| 1 << log);
    let chunk = chunk.max(1);
    let first = first_window_end(LOCAL_HEADER_LIMIT, u64::from(chunk));
    while parts > 1 {
        let part = buffer / parts;
        if buffer.is_multiple_of(parts) && part.is_multiple_of(chunk) && u64::from(part) >= first {
            break;
        }
        parts /= 2;
    }
    parts
}

impl KindFacts {
    /// EIGHT-FOR-FOUR: where a read holds `read_parts` commands and the row cuts fewer buffers, the record whose bytes
    /// reach into the last of `write_parts` read buffers of `windows` windows leaves in commands of a part of a buffer:
    /// the bytes from which on a record does, and the windows of its commands. Every other record fills its buffers.
    pub(crate) fn fine_cut(&self, read_ahead: u8, buffer: u32, windows: u32) -> Option<(u64, u32)> {
        let holds = self.read_parts > self.write_parts
            && u32::from(read_ahead) + 1 == self.read_parts
            && buffer * self.write_parts == self.transfer
            && windows.is_multiple_of(self.read_parts / self.write_parts);
        let from = u64::from(buffer) * u64::from(self.write_parts - 1);
        holds.then_some((from, windows * self.write_parts / self.read_parts))
    }

    /// `few_writes` of a volume whose read holds `few_writes.parts` commands, as its two stated rates afford, whose write command carries a whole transfer, and whose write part of `part` bytes, which its read commands meet, holds a command of the few. A fill opens at that command's length ahead of the count, so a shorter part would leave bytes of the fill in no command. Both are powers of two, so the edges of a read command stand on those of the few. `read_ahead` is that of a grant of one extent (`HostGrant::extents`), which the owner's plan states.
    pub(crate) fn few_cut(&self, read_ahead: u8, write: u32, part: u32) -> Option<FewWrites> {
        let holds = |few: &FewWrites| u32::from(read_ahead) + 1 == few.parts;
        self.few_writes
            .filter(holds)
            .filter(|few| write == self.transfer && write / few.parts <= part)
    }
}

impl ShapeHeld {
    pub(crate) fn of<P: Platform>(storage: &Storage<P>, arena: &BufferArena<P>) -> Self {
        let pools = arena.config();
        Self {
            read_ops: storage.read_ops,
            read_commands: storage.read_commands,
            read_ahead: storage.read_ahead,
            read_buffer: pools.pool(PoolKind::ReadResponse).buffer_len,
            receive_buffer: pools.pool(PoolKind::ReceiveWrite).buffer_len,
            metadata_commands: storage.metadata_commands,
            write_join: storage.write_join,
            chunk: storage.record.chunk_len(),
        }
    }
}

// Each kind's run form lies in the range this build writes, and its run fits the distance byte.
const _: () = {
    let written = (AttachShape::RUN_FORM_WRITTEN, AttachShape::RUN_FORM_LONG);
    let kinds = [DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd];
    let mut at = 0;
    while at < kinds.len() {
        let form = AttachShape::run_form(kinds[at]);
        assert!(written.0 <= form && form <= written.1);
        assert!(AttachShape::suffix_run(kinds[at]) <= 256);
        let facts = AttachShape::facts(kinds[at]);
        let group = super::super::extent::GROUP_UNITS * super::super::IO_UNIT as u64;
        assert!(facts.pages_out.is_none() || facts.write_join as u64 == group);
        let member = MEMBER_UNITS * super::super::IO_UNIT as u32 + KEPT_MAX as u32;
        assert!(facts.write_parts > 0 && facts.read_parts.is_multiple_of(facts.write_parts));
        assert!(member <= facts.transfer / facts.write_parts);
        at += 1;
    }
};

impl AttachShape {
    /// The whole response buffers a network read reserves while it holds one command, and one more for each command it
    /// holds ahead. No fragment lies in more than this many, which `net::geometry` shows.
    pub const BUFFERS_PER_READ: u32 = 2;

    /// The checkpoint entries one unit of a capture pass holds, which `failover::records` derives from its layout.
    pub const UNIT_ENTRIES: u64 = 41;

    /// The `ebs` shape supports eight concurrent whole-object reads of single-extent objects.
    ///
    /// - `buffer_bytes` matches [`EXTENT_CHARGE_LIMIT`] (256 KiB), so one buffer holds a whole extent and one table
    ///   command of at most 256 KiB reads or writes it.
    /// - `read_ops`, 8: one read operation record for each live read.
    /// - `read_commands`, 8: each single-extent read needs one table slot. [`Volume::write_room`](crate::storage::Volume::write_room) counts lent read slots toward fill-write capacity.
    /// - `read_ahead`, 0: a read's one command carries its whole extent.
    /// - `metadata_commands`, 1: the least attach admits.
    /// - `write_join`, 0: disables write joining.
    /// - `table_depth`, 16: eight read slots, one metadata slot, two reservation slots (the minimum
    ///   [`ReservationLimits::new`](super::ReservationLimits::new) accepts) and five write slots, the
    ///   `depth - read_commands - metadata_commands - report_commands` that attach gives fills' writes.
    pub const EBS: Self = Self {
        read_ops: 8,
        read_commands: 8,
        read_ahead: 0,
        buffer_bytes: EXTENT_CHARGE_LIMIT as u32,
        table_depth: 16,
        metadata_commands: 1,
        write_join: 0,
    };

    /// The kind of a shard that holds no mapped entry, whose volume is a shared one: `ebs`. A start that plans
    /// ahead of its device derives that shard's shape under this kind's row.
    pub const UNMAPPED: DeviceKind = DeviceKind::Ebs;

    /// # Errors
    ///
    /// [`ShapeRefusal::Departs`] for the first member that differs from the shape, in the order of
    /// [`ShapeMember`]'s variants; then [`ShapeRefusal::Table`].
    fn admit(
        &self,
        held: &ShapeHeld,
        geometry: DeviceGeometry,
        depth: u16,
    ) -> Result<(), ShapeRefusal> {
        self.departs(held, depth, self.buffer_bytes)?;
        check_geometry(geometry, depth).map_err(ShapeRefusal::Table)?;
        Ok(())
    }

    /// # Errors
    ///
    /// [`ShapeRefusal::Departs`] for the first member of `held` and `depth` that differs from the shape, in the
    /// order of [`ShapeMember`]'s variants.
    fn departs(&self, held: &ShapeHeld, depth: u16, read_buffer: u32) -> Result<(), ShapeRefusal> {
        let members = [
            (ShapeMember::ReadOps, held.read_ops, self.read_ops),
            (
                ShapeMember::ReadCommands,
                held.read_commands,
                self.read_commands,
            ),
            (
                ShapeMember::ReadAhead,
                u32::from(held.read_ahead),
                u32::from(self.read_ahead),
            ),
            (ShapeMember::ReadBuffer, held.read_buffer, read_buffer),
            (
                ShapeMember::ReceiveBuffer,
                held.receive_buffer,
                self.buffer_bytes,
            ),
            (
                ShapeMember::TableDepth,
                u32::from(depth),
                u32::from(self.table_depth),
            ),
            (
                ShapeMember::MetadataCommands,
                held.metadata_commands,
                self.metadata_commands,
            ),
            (ShapeMember::WriteJoin, held.write_join, self.write_join),
        ];
        if let Some(&(member, held, shape)) = members.iter().find(|(_, held, shape)| held != shape)
        {
            return Err(ShapeRefusal::Departs {
                member,
                held,
                shape,
            });
        }
        Ok(())
    }

    /// `granted` is the device's largest usable transfer and `chunk` the record chunk length, both in bytes.
    /// `select` returns [`AttachShape::EBS`] when `granted >= Self::EBS.buffer_bytes`, regardless of `chunk`. For a
    /// smaller grant, `select` uses a buffer of 0 bytes when `granted == 0` and otherwise rounds `granted` down to a
    /// power of two.
    ///
    /// # Errors
    ///
    /// [`ShapeRefusal::HeaderFit`]: the largest buffer the arena can use under the grant is too small for the
    /// record's header chunk.
    pub const fn select(granted: u32, chunk: u32) -> Result<Self, ShapeRefusal> {
        if granted >= Self::EBS.buffer_bytes {
            return Ok(Self::EBS);
        }
        let buffer = match granted.checked_ilog2() {
            Some(log) => 1 << log,
            None => 0,
        };
        if buffer < chunk {
            return Err(ShapeRefusal::HeaderFit { granted, chunk });
        }
        Ok(Self {
            read_ops: 8,
            read_commands: 16,
            read_ahead: 1,
            buffer_bytes: buffer,
            table_depth: 24,
            metadata_commands: 1,
            write_join: 0,
        })
    }

    /// When `attach_facts()` returns `None`, `granted` uses `select` after geometry validation. Volume attach returns
    /// `AttachError::NoAttachFacts` if all earlier attach checks pass.
    ///
    /// # Errors
    ///
    /// Invalid geometry yields `Table(Geometry(..))`. With valid geometry, [`select`](Self::select) can return
    /// [`ShapeRefusal::HeaderFit`].
    pub fn granted<D: Disk>(disk: &D, chunk: u32) -> Result<Self, ShapeRefusal> {
        let kind = disk.attach_facts().map(|facts| facts.kind);
        Self::granted_over(disk.geometry(), kind, chunk)
    }

    fn granted_over(
        geometry: DeviceGeometry,
        kind: Option<DeviceKind>,
        chunk: u32,
    ) -> Result<Self, ShapeRefusal> {
        let geometry = (geometry.validate())
            .map_err(|error| ShapeRefusal::Table(TableError::Geometry(error)))?;
        Self::today(kind, geometry.max_transfer(), chunk)
    }

    /// The shape of `kind` where a transfer of `granted` bytes holds its buffer, and otherwise
    /// [`select`](Self::select) of `granted`: the floor of [`derive`](Self::derive) (TODAY-IS-THE-FLOOR).
    fn today(kind: Option<DeviceKind>, granted: u32, chunk: u32) -> Result<Self, ShapeRefusal> {
        let of_kind = kind.map(|kind| Self::expected(kind, chunk));
        match of_kind.filter(|shape| granted >= shape.buffer_bytes) {
            Some(shape) => Ok(shape),
            None => Self::select(granted, chunk),
        }
    }

    #[cfg(any(test, feature = "measure"))]
    pub(crate) fn named(kind: &str) -> Option<KindFacts> {
        DeviceKind::parse(kind).map(Self::facts)
    }

    /// Whether an owner's start takes a rate stated of a volume of `kind`: the kind whose row a stated rate
    /// selects ([`Follows::Stated`]).
    pub(crate) const fn takes_rate(kind: DeviceKind) -> bool {
        matches!(Self::facts(kind).follows, Follows::Stated)
    }

    pub(crate) const fn facts(kind: DeviceKind) -> KindFacts {
        match kind {
            DeviceKind::Ebs => KindFacts {
                transfer: 262_144,
                queue: 192,
                follows: Follows::Stated,
                read_share: ReadShare::Lent,
                maintain: 4,
                maintain_by_marks: false,
                held_uploads: 0,
                puts: PUTS_MAX,
                reads: None,
                read_parts: 8,
                write_parts: 4,
                few_writes: Some(FewWrites {
                    others: 16,
                    parts: 8,
                    whole_of: Some(13),
                }),
                side_by_side: true,
                best_fit: true,
                hold_full: true,
                write_join: 262_144,
                small_join: Some(262_144),
                pages_out: None,
                page_wait_us: 0,
                lends_large: true,
                whole_unit: false,
                puts_all: Some(256),
                one_copy: false,
                kept_bytes: KeptBytes::of(176),
                bodies_out: None,
                read_count: false,
                put_ahead: 1,
                put_ahead_large: 1,
                follows_fills: false,
            },
            DeviceKind::Nvme => KindFacts {
                transfer: 131_072,
                queue: 96,
                follows: Follows::Always,
                read_share: ReadShare::Kept,
                maintain: 4,
                maintain_by_marks: true,
                held_uploads: 4,
                puts: 32,
                reads: None,
                read_parts: 1,
                write_parts: 1,
                few_writes: None,
                side_by_side: false,
                best_fit: true,
                hold_full: false,
                write_join: 131_072,
                small_join: None,
                pages_out: Some(3),
                page_wait_us: 250,
                lends_large: false,
                whole_unit: true,
                puts_all: None,
                one_copy: true,
                kept_bytes: KeptBytes::of(128),
                bodies_out: Some(7_300_000),
                read_count: true,
                put_ahead: 1,
                put_ahead_large: 16,
                follows_fills: true,
            },
            DeviceKind::Hdd => KindFacts {
                transfer: 262_144,
                queue: 48,
                follows: Follows::Always,
                read_share: ReadShare::Kept,
                maintain: 6,
                maintain_by_marks: false,
                held_uploads: 0,
                puts: 32,
                reads: Some(8),
                read_parts: 1,
                write_parts: 1,
                few_writes: Some(FewWrites {
                    others: 0,
                    parts: 8,
                    whole_of: None,
                }),
                side_by_side: false,
                best_fit: false,
                hold_full: false,
                write_join: 262_144,
                small_join: None,
                pages_out: None,
                page_wait_us: 0,
                lends_large: false,
                whole_unit: false,
                puts_all: Some(384),
                one_copy: true,
                kept_bytes: KeptBytes::NONE,
                bodies_out: None,
                read_count: false,
                put_ahead: 0,
                put_ahead_large: 0,
                follows_fills: false,
            },
        }
    }

    pub(crate) const fn follows_stated_rate(kind: DeviceKind) -> bool {
        matches!(Self::facts(kind).follows, Follows::Stated)
    }

    /// When `facts.bodies_out` is `Some`, `asked` requests `facts.queue` slots per driver queue pair.
    pub(crate) const fn asked(kind: DeviceKind) -> u32 {
        let facts = Self::facts(kind);
        match facts.bodies_out {
            Some(_) => facts.queue * Self::queue_pairs(kind),
            None => facts.queue,
        }
    }

    /// The grant is the largest usable transfer expected for `kind`, in bytes.
    pub(crate) const fn expected_grant(kind: DeviceKind) -> u32 {
        Self::facts(kind).transfer
    }

    pub(crate) const fn queue_pairs(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => 2,
            DeviceKind::Ebs | DeviceKind::Hdd => 1,
        }
    }

    pub(crate) const fn grants_whole(kind: DeviceKind) -> bool {
        matches!(kind, DeviceKind::Nvme)
    }

    pub(crate) const SHORT_BLOCKS: u64 = 1;

    pub(crate) const fn second_pair_at(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => 72,
            DeviceKind::Ebs | DeviceKind::Hdd => 0,
        }
    }

    /// Whether the plan of a drive of `kind` holds the tables of shared tail pages where its engine budget has room for
    /// them. A storage with the tables serves each object on such a page. An owner writes such a page only under
    /// [`shares_tails`](Self::shares_tails).
    pub(crate) const fn reads_tails(kind: DeviceKind) -> bool {
        matches!(kind, DeviceKind::Nvme | DeviceKind::Hdd)
    }

    /// Whether an owner of a local drive writes tail pages that several objects share. The attach
    /// permits it by this constant and the deploy gate's format table declares it, so no owner writes a form that its
    /// build does not declare.
    pub(crate) const SHARES_TAILS: bool = false;

    pub(crate) const fn shares_tails(kind: DeviceKind) -> bool {
        Self::SHARES_TAILS && matches!(kind, DeviceKind::Nvme)
    }

    pub(crate) const SHORTENS_REMOVALS: bool = true;

    pub(crate) const fn shortens_removals(kind: DeviceKind) -> bool {
        Self::SHORTENS_REMOVALS && matches!(kind, DeviceKind::Nvme)
    }

    pub(crate) const fn pages_out_of(kind: DeviceKind, owners: u8) -> u32 {
        const AT_THE_DRIVE: u32 = 4;
        let Some(most) = Self::facts(kind).pages_out else {
            return 0;
        };
        let owners = if owners == 0 { 1 } else { owners as u32 };
        match AT_THE_DRIVE / owners {
            0 => 1,
            share if share > most => most,
            share => share,
        }
    }

    /// The least stated operations a second at which an owner on `ebs` asks a body-check thread.
    pub(crate) const BODY_CHECK_OPERATIONS: u64 = 64_000;

    /// `operations` and `bytes` give the configured volume rates per second.
    pub(crate) const fn body_checkers(
        kind: DeviceKind,
        operations: Option<u64>,
        bytes: Option<u64>,
    ) -> usize {
        const CARRIED_ALONE: u64 = 2_980_000_000;
        match (kind, operations, bytes) {
            (DeviceKind::Nvme, _, _) => 3,
            (DeviceKind::Ebs, Some(operations), Some(bytes))
                if operations >= Self::BODY_CHECK_OPERATIONS && bytes > CARRIED_ALONE =>
            {
                1
            }
            (DeviceKind::Ebs | DeviceKind::Hdd, _, _) => 0,
        }
    }

    pub(crate) const fn queue_entries(kind: DeviceKind) -> Option<u32> {
        match kind {
            DeviceKind::Nvme => Some(1024),
            DeviceKind::Ebs | DeviceKind::Hdd => None,
        }
    }

    pub(crate) const fn payload_parts(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => 8,
            DeviceKind::Ebs | DeviceKind::Hdd => 1,
        }
    }

    pub(crate) const fn part_bytes(kind: DeviceKind) -> Option<u32> {
        match kind {
            DeviceKind::Hdd => Some(65_536),
            DeviceKind::Nvme | DeviceKind::Ebs => None,
        }
    }

    pub(crate) const fn write_part_bytes(kind: DeviceKind) -> Option<u32> {
        Self::part_bytes(kind)
    }

    pub(crate) const fn read_part_bytes(kind: DeviceKind) -> Option<u32> {
        match kind {
            DeviceKind::Hdd => Some(RUN_HEAD),
            DeviceKind::Nvme | DeviceKind::Ebs => None,
        }
    }

    /// The count of other reads at the device beside which a large read leaves as one command: the gets that a kind
    /// with read parts has out at the most. An `st1` volume ends one command of 241,664 bytes far later than eight
    /// parts of it, so a get leaves in parts beside every other get. The read past them leaves whole, which keeps
    /// nine reads and the open writes within the commands of the queue.
    pub(crate) const fn whole_beside(kind: DeviceKind) -> Option<u32> {
        match Self::read_part_bytes(kind) {
            Some(_) => Self::facts(kind).reads,
            None => None,
        }
    }

    pub(crate) fn reads_out(kind: DeviceKind) -> u32 {
        Self::facts(kind).reads.map_or(0, |gets| gets + 1)
    }

    pub(crate) fn queue_commands(kind: DeviceKind) -> Option<u32> {
        let each = parts::count(Self::expected_grant(kind), Self::part_bytes(kind)?);
        parts::of_table(Self::asked(kind), each, LONG_PARTS)
    }

    fn writes_beside_reads(kind: DeviceKind) -> Option<u32> {
        let each = |part| parts::count(Self::expected_grant(kind), part);
        let read = each(Self::read_part_bytes(kind)?);
        let write = each(Self::write_part_bytes(kind)?);
        let kept = Self::reads_out(kind) * read + LONG_PARTS.max(write);
        Some(Self::queue_commands(kind)?.saturating_sub(kept) / write)
    }

    /// The bytes of writes a second from which on a volume of `kind` and `capacity` bytes is near its full rate:
    /// three quarters of it. An `st1` volume carries 40 MiB a second for each TiB, and 500 MiB at the most.
    pub(crate) const fn near_full_rate(kind: DeviceKind, capacity: u64) -> Option<u64> {
        match kind {
            DeviceKind::Hdd => Some(Self::steady_rate(capacity) / 4 * 3),
            DeviceKind::Nvme | DeviceKind::Ebs => None,
        }
    }

    const fn steady_rate(capacity: u64) -> u64 {
        let steady = ((capacity as u128 * (40 << 20)) >> 40) as u64;
        if steady < Self::ROTATING_MOST {
            steady
        } else {
            Self::ROTATING_MOST
        }
    }

    pub(crate) fn shares(kind: DeviceKind, commands: u32) -> Option<Shares> {
        let facts = Self::facts(kind);
        let (part, gets) = Self::part_bytes(kind).zip(facts.reads)?;
        let each = parts::count(facts.transfer, part);
        // The journal's write, a run's read-back and, where the kind joins runs, the write of the run behind it.
        let long = 2 + u32::from(Self::joins_runs(kind));
        match commands < Self::queue_commands(kind)? {
            true => Shares::of(commands, (gets, each), long * LONG_PARTS),
            false => None,
        }
    }

    pub(crate) fn short_open_writes(kind: DeviceKind) -> Option<u32> {
        let commands = Self::SHORT_ENTRIES - completion_cap(Self::SHORT_ENTRIES);
        Self::shares(kind, commands).map(|shares| shares.writes)
    }

    pub const SHORT_ENTRIES: u32 = 64;

    pub(crate) const fn grant_bytes(kind: DeviceKind) -> (u64, u64) {
        match kind {
            DeviceKind::Nvme => (36 << 20, 8 << 20),
            DeviceKind::Ebs => (64 << 20, 24 << 20),
            DeviceKind::Hdd => (16 << 20, 24 << 20),
        }
    }

    /// The most datagrams an owner on `kind` receives in one poll, and the most it sends.
    pub(crate) const fn batch(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => 32,
            DeviceKind::Ebs | DeviceKind::Hdd => 16,
        }
    }

    pub(crate) const fn suffix_flush_ns(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => 250_000,
            DeviceKind::Ebs => 2_000_000,
            DeviceKind::Hdd => 1,
        }
    }

    pub(crate) const fn suffix_rest_ns(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme | DeviceKind::Hdd => 50_000_000,
            DeviceKind::Ebs => 10_000_000,
        }
    }

    /// On a device of `kind`, a journal command that takes every sealed block may also carry the open block when
    /// `suffix_joins` returns `true` and the block has waited its flush interval and its pace (`SuffixLog::joins`).
    pub(crate) const fn suffix_joins(kind: DeviceKind) -> bool {
        match kind {
            DeviceKind::Ebs => true,
            DeviceKind::Nvme | DeviceKind::Hdd => false,
        }
    }

    pub(crate) const fn names_runs(kind: DeviceKind) -> bool {
        match kind {
            DeviceKind::Ebs => true,
            DeviceKind::Nvme | DeviceKind::Hdd => false,
        }
    }

    /// `suffix_retry_ns` sets the retry delay after the recovery share refuses a sealed journal block or staging finds
    /// no buffer.
    pub(crate) const fn suffix_retry_ns(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Nvme => 250_000,
            DeviceKind::Ebs | DeviceKind::Hdd => 1,
        }
    }

    pub(crate) const fn suffix_hastens(kind: DeviceKind) -> bool {
        match kind {
            DeviceKind::Ebs => true,
            DeviceKind::Nvme | DeviceKind::Hdd => false,
        }
    }

    /// The most blocks a tenure's suffix log holds above its certified end on a device of `kind`.
    pub(crate) const fn suffix_uncertified(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Nvme | DeviceKind::Ebs | DeviceKind::Hdd => 2_048,
        }
    }

    /// The slots one walk turn of a capture pass visits on a device of `kind`: the entries of ten checkpoint units
    /// on an instance NVMe drive and of one unit on a volume and on a rotating disk.
    pub(crate) const fn walk_slots(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => WALK_SLOTS_MOST,
            DeviceKind::Ebs | DeviceKind::Hdd => AttachShape::UNIT_ENTRIES as u32,
        }
    }

    /// The most blocks of a tenure's suffix log that one write command carries on a device of `kind`.
    pub(crate) const fn suffix_run(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Hdd => 256,
            DeviceKind::Nvme | DeviceKind::Ebs => 16,
        }
    }

    /// [`suffix_run`](Self::suffix_run) of an owner on a device of `kind`, `stated` where its configuration states both
    /// rates of its volume. A volume with a rate left out keeps one block a command: longer commands carry more blocks
    /// than a pass over a full table gives back.
    pub(crate) const fn suffix_run_of(kind: DeviceKind, stated: bool) -> u64 {
        match (kind, stated) {
            (DeviceKind::Ebs, false) => 1,
            _ => Self::suffix_run(kind),
        }
    }

    /// [`suffix_queue`](Self::suffix_queue) by the same rule as [`suffix_run_of`](Self::suffix_run_of).
    pub(crate) const fn suffix_queue_of(kind: DeviceKind, stated: bool) -> usize {
        match (kind, stated) {
            (DeviceKind::Ebs, false) => 8,
            _ => Self::suffix_queue(kind),
        }
    }

    /// The blocks that a tenure's sealed blocks wait to gather for one write command on a device of `kind`: the
    /// kind's run where a sealed block waits [`suffix_wait_ns`](Self::suffix_wait_ns) for more blocks, and one
    /// block where a command goes at once with the blocks that are sealed then.
    pub(crate) const fn suffix_gathered(kind: DeviceKind) -> u64 {
        match Self::suffix_wait_ns(kind) {
            0 => 1,
            _ => Self::suffix_run(kind),
        }
    }

    /// The journal blocks whose room a checkpoint-unit command on a device of `kind` asks of the recovery share beside
    /// its own, where a journal command carries up to `run` blocks: the kind's run on a volume, and none on the other
    /// kinds and where each command carries one block.
    pub(crate) const fn unit_beside(kind: DeviceKind, run: u32) -> u64 {
        match kind {
            DeviceKind::Ebs if run > 1 => Self::suffix_run(kind),
            DeviceKind::Ebs | DeviceKind::Nvme | DeviceKind::Hdd => 0,
        }
    }

    /// `REGIONS` lists the delta-block limits under which a start plans a volume's recorded layout, in ascending order.
    pub(crate) const REGIONS: [u64; 4] = [16_384, 65_536, 262_144, 1_048_576];

    /// The greatest limit that a new volume takes. A start refuses a record of a limit that its build does not list, so
    /// [`REGIONS`](Self::REGIONS) holds a limit one release ahead of the first volume laid out with it.
    const NEW_REGION_MOST: u64 = 262_144;

    /// [`new_delta_region`](Self::new_delta_region) returns at least `least_region(kind)`.
    pub(crate) const fn least_region(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Nvme | DeviceKind::Hdd => 65_536,
            DeviceKind::Ebs => 16_384,
        }
    }

    /// `maintenance_bytes` returns the larger of `buffer_bytes` and the bytes of `suffix_run(kind)` delta blocks.
    pub(crate) const fn maintenance_bytes(kind: DeviceKind, buffer_bytes: u32) -> u32 {
        let run = Self::suffix_run(kind).saturating_mul(super::super::recovery::UNIT_BYTES);
        if run > buffer_bytes as u64 {
            run as u32
        } else {
            buffer_bytes
        }
    }

    /// The maintenance pool that an arena of this shape on `kind` holds.
    pub(crate) fn maintenance_pool(&self, kind: DeviceKind) -> PoolSpec {
        PoolSpec {
            kind: PoolKind::Maintenance,
            count: self.maintenance(),
            buffer_len: Self::maintenance_bytes(kind, self.buffer_bytes),
        }
    }

    /// `new_delta_region` returns the delta-block limit for a new volume of `volume_bytes` bytes: starting from
    /// [`least_region`](Self::least_region), it moves to the next limit of [`REGIONS`](Self::REGIONS) while two
    /// passes of `pass_ns` nanoseconds at [`journal_blocks`](Self::journal_blocks) let in more blocks than the
    /// limit holds. The next limit must be at most `NEW_REGION_MOST` and take at most `volume_bytes / REGION_SHARE`
    /// bytes, and [`start_bytes`](Self::start_bytes) must cover half of its bytes in `HALF_READ_S` seconds.
    pub(crate) const fn new_delta_region(
        kind: DeviceKind,
        (operations, bytes): (Option<u64>, Option<u64>),
        (pass_ns, pass_units): (u64, u64),
        volume_bytes: u64,
    ) -> u64 {
        let blocks = Self::journal_blocks(kind, operations, bytes);
        let lets = 2 * pass_ns as u128 * blocks as u128 / 1_000_000_000;
        let start_bytes = Self::start_bytes(kind, bytes, volume_bytes);
        let read = 2 * Self::HALF_READ_S as u128 * start_bytes as u128;
        let share = (volume_bytes / Self::REGION_SHARE) as u128;
        let room = if read < share { read } else { share };
        let (mut region, mut at) = (Self::least_region(kind), 0);
        while at < Self::REGIONS.len() {
            let next = Self::REGIONS[at];
            let fits = next <= Self::NEW_REGION_MOST
                && next as u128 * super::super::IO_UNIT as u128 <= room;
            let writes = 2 * pass_units as u128 * Self::PASS_WRITES as u128;
            let costs = !matches!(kind, DeviceKind::Ebs) && writes > region as u128;
            if next > region && (lets > region as u128 || costs) && fits {
                region = next;
            }
            at += 1;
        }
        region
    }

    const fn journal_blocks(kind: DeviceKind, operations: Option<u64>, bytes: Option<u64>) -> u64 {
        const fn tenths(rate: Option<u64>) -> u64 {
            match rate {
                Some(rate) => (rate as u128 * 9 / 10) as u64,
                None => u64::MAX,
            }
        }
        match kind {
            DeviceKind::Nvme => Self::DRIVE_BLOCKS,
            DeviceKind::Hdd => {
                Self::ROTATING_MOST / super::super::IO_UNIT as u64 / Self::FILLS_A_BLOCK
            }
            DeviceKind::Ebs => {
                let run = Self::suffix_run_of(kind, operations.is_some() && bytes.is_some());
                let commands = tenths(operations);
                let commands = if commands < Self::JOURNAL_COMMANDS {
                    commands
                } else {
                    Self::JOURNAL_COMMANDS
                };
                let by_bytes = tenths(bytes) / super::super::IO_UNIT as u64;
                if commands * run < by_bytes {
                    commands * run
                } else {
                    by_bytes
                }
            }
        }
    }

    pub(crate) const fn sealed_blocks(
        kind: DeviceKind,
        (operations, bytes): (Option<u64>, Option<u64>),
    ) -> u64 {
        let blocks = Self::journal_blocks(kind, operations, bytes);
        if blocks < Self::OWNER_BLOCKS {
            blocks
        } else {
            Self::OWNER_BLOCKS
        }
    }

    const fn start_bytes(kind: DeviceKind, bytes: Option<u64>, volume_bytes: u64) -> u64 {
        match (kind, bytes) {
            (DeviceKind::Ebs, Some(bytes)) => bytes,
            (DeviceKind::Ebs, None) => Rest::LEAST_BYTES,
            (DeviceKind::Nvme, _) => Self::pass_share(kind).1,
            (DeviceKind::Hdd, _) => Self::steady_rate(volume_bytes),
        }
    }

    /// Maintenance keeps one object slot free for each `free_slot_share` slots on a device of `kind`.
    pub(crate) const fn free_slot_share(kind: DeviceKind) -> usize {
        match kind {
            DeviceKind::Nvme | DeviceKind::Hdd => 256,
            DeviceKind::Ebs => 1_024,
        }
    }

    pub(crate) const fn suffix_wait_ns(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Hdd => 215_000_000,
            DeviceKind::Nvme | DeviceKind::Ebs => 0,
        }
    }

    /// The most blocks of a tenure's suffix log that are not yet durable on a device of `kind`, the open block
    /// included.
    pub(crate) const fn suffix_queue(kind: DeviceKind) -> usize {
        match kind {
            DeviceKind::Nvme => 128,
            DeviceKind::Hdd => 1_100,
            DeviceKind::Ebs => 32,
        }
    }

    /// Whether a capture pass on a device of `kind` sends a run's read-back beside the write of the run behind it.
    pub(crate) const fn joins_runs(kind: DeviceKind) -> bool {
        match kind {
            DeviceKind::Hdd => true,
            DeviceKind::Nvme | DeviceKind::Ebs => false,
        }
    }

    pub(crate) const fn splits(kind: DeviceKind) -> bool {
        Self::owners_most(kind) > 1
    }

    pub(crate) const NVME_OWNERS: u8 = 8;

    pub(crate) const fn owners_most(kind: DeviceKind) -> u8 {
        match kind {
            DeviceKind::Nvme => Self::NVME_OWNERS,
            DeviceKind::Ebs | DeviceKind::Hdd => 1,
        }
    }

    pub(crate) const RUN_FORM_WRITTEN: u32 = 2;

    /// `RUN_FORM_LONG` is the run form of a command of more than 64 blocks.
    pub(crate) const RUN_FORM_LONG: u32 = 3;

    pub(crate) const RUN_FORMS_READ: (u32, u32) = (0, 4);

    /// `run_form` returns `RUN_FORM_LONG` when `suffix_run(kind)` exceeds 64 blocks and `RUN_FORM_WRITTEN` otherwise.
    pub(crate) const fn run_form(kind: DeviceKind) -> u32 {
        if Self::suffix_run(kind) > 64 {
            Self::RUN_FORM_LONG
        } else {
            Self::RUN_FORM_WRITTEN
        }
    }

    pub(crate) const JOURNAL_COMMANDS: u64 = 3_300;

    pub(crate) const DRIVE_BLOCKS: u64 = 4_800;

    /// `ROTATING_MOST` is the most bytes an `st1` volume carries in a second.
    const ROTATING_MOST: u64 = 500 << 20;

    /// One journal block holds the records of 22 fills that each evict an object.
    const FILLS_A_BLOCK: u64 = 22;

    pub(crate) const OWNER_BLOCKS: u64 = 7_300;

    pub(crate) const REGION_SHARE: u64 = 64;

    pub(crate) const PASS_WRITES: u64 = 4;

    pub(crate) const HALF_READ_S: u64 = 3;

    pub(crate) const fn pass_slot_ns(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Nvme => 4_250,
            DeviceKind::Ebs | DeviceKind::Hdd => 840,
        }
    }

    pub(crate) const SHARED_PASS: (u64, u64) = Self::pass_share(DeviceKind::Ebs);

    pub(crate) const fn pass_share(kind: DeviceKind) -> (u64, u64) {
        match kind {
            DeviceKind::Nvme => (200_000_000, 400_000_000),
            DeviceKind::Ebs => (64 << 20, 256 << 20),
            DeviceKind::Hdd => (64 << 20, 64 << 20),
        }
    }

    pub(crate) fn passes(bytes: Option<u64>) -> [(DeviceKind, (u64, u64)); 3] {
        DeviceKind::ALL.map(|kind| (kind, Self::pass_share_stated(kind, bytes)))
    }

    /// [`pass_share`](Self::pass_share) of a volume that states `bytes` bytes a second: on `ebs` a pressed pass takes
    /// an eighth of them where that is more than the kind's own figure.
    pub(crate) const fn pass_share_stated(kind: DeviceKind, bytes: Option<u64>) -> (u64, u64) {
        let (paced, pressed) = Self::pass_share(kind);
        match (kind, bytes) {
            (DeviceKind::Ebs, Some(bytes)) if bytes / 8 > pressed => (paced, bytes / 8),
            _ => (paced, pressed),
        }
    }

    /// The bytes a second that a pressed pass takes on a volume of `volume_bytes` bytes that states `bytes` bytes a
    /// second. On `hdd` it takes 22 parts in 125 of the rate that the volume's length gives, where that is more than the
    /// kind's own figure. A rotating volume spends almost three of its bytes on each byte of a pass's image: it writes
    /// the unit, reads it back and breaks the order of the uploads for each run. The share is a
    /// cap, set by what was measured beside small uploads. An instance's own rotating disk longer than 9,309 GiB would
    /// take the faster pass as well, and does not carry it. Such a disk reports a volatile write cache, for which its
    /// attach is refused.
    pub(crate) const fn pressed_share(
        kind: DeviceKind,
        bytes: Option<u64>,
        volume_bytes: u64,
    ) -> u64 {
        match kind {
            DeviceKind::Nvme => 533_333_334,
            DeviceKind::Ebs => Self::pass_share_stated(kind, bytes).1,
            DeviceKind::Hdd => {
                let (_, own) = Self::pass_share(kind);
                let by_length = Self::steady_rate(volume_bytes) / 125 * 22;
                if by_length > own { by_length } else { own }
            }
        }
    }

    /// The bytes a second that a capture pass on `kind` takes while nothing waits for it, or `None` where it takes
    /// [`pass_share`](Self::pass_share). A rotating volume carries 500 commands a second to another place than the last,
    /// and a load of fills at nine tenths of its rate leaves some 40: a pass over 480,000 objects at 64 MiB a second
    /// makes 92 in one burst.
    pub(crate) const fn pass_spread(kind: DeviceKind) -> Option<u64> {
        match kind {
            DeviceKind::Hdd => Some(2 << 20),
            DeviceKind::Nvme | DeviceKind::Ebs => None,
        }
    }

    /// The units and the object slots that removals on a device of `kind` hold until the store acknowledges a
    /// certified end above them, over a payload of `units` units and `slots` slots: what the kind's greatest rate of
    /// removals retires in [`Rest::WAIT_MS`] milliseconds, and at most one part in [`Rest::SHARE`] of each count.
    pub(crate) const fn rest(kind: DeviceKind, units: u64, slots: usize) -> Rest {
        Self::rest_over(kind, Rest::WAIT_MS, units, slots)
    }

    /// What the kind's greatest rate of removals retires in `wait_ms` milliseconds, and at most one part in
    /// [`Rest::SHARE`] of each count.
    pub(crate) const fn rest_over(
        kind: DeviceKind,
        wait_ms: u64,
        units: u64,
        slots: usize,
    ) -> Rest {
        // Units and objects a second: 6,000, 4,000 and 540 MB a second in objects of 68.4 kB.
        let (rate_units, rate_slots): (u64, usize) = match kind {
            DeviceKind::Nvme => (1_464_844, 87_700),
            DeviceKind::Ebs => (976_563, 58_480),
            DeviceKind::Hdd => (131_836, 7_895),
        };
        let most_units = rate_units * wait_ms / 1_000;
        let most_slots = rate_slots * wait_ms as usize / 1_000;
        Rest::within(Rest::SHARE, (most_units, most_slots), units, slots)
    }

    /// `rest_stated` sizes the reserve from the volume's configured throughput in bytes per second. It counts the
    /// whole units of `IO_UNIT` bytes and the whole objects that the throughput fills in [`Rest::KEPT_WAIT_MS`]
    /// milliseconds, or in [`Rest::WAIT_MS`] at [`Rest::LEAST_BYTES`] for `None`, and at most
    /// [`Rest::OWNER_REMOVES`] objects a second. An object is one unit where the plan holds `small` places, and
    /// [`Rest::OBJECT_BYTES`] bytes otherwise. `rest_stated` caps the unit count at `units / Rest::STATED_SHARE` and
    /// the slot count at `slots / Rest::STATED_SHARE`, or with small places at the slots that a new layout keeps
    /// above its keys ([`rest_above`](Self::rest_above)) where those are more.
    pub(crate) const fn rest_stated(
        bytes: Option<u64>,
        small: bool,
        units: u64,
        slots: usize,
    ) -> Rest {
        let (bytes, wait_ms) = match bytes {
            Some(bytes) => (bytes, Rest::KEPT_WAIT_MS),
            None => (Rest::LEAST_BYTES, Rest::WAIT_MS),
        };
        let unit = super::super::IO_UNIT as u128;
        let object = if small {
            unit
        } else {
            Rest::OBJECT_BYTES as u128
        };
        let waited = bytes as u128 * wait_ms as u128 / 1_000;
        let most_units = waited / unit;
        let most_units = if most_units > u64::MAX as u128 {
            u64::MAX
        } else {
            most_units as u64
        };
        let removed = Rest::OWNER_REMOVES * wait_ms / 1_000;
        let removed = if waited / object < removed as u128 {
            (waited / object) as usize
        } else {
            removed as usize
        };
        let rest = Rest::within(Rest::STATED_SHARE, (most_units, removed), units, slots);
        let above = if small { Self::rest_above(slots) } else { 0 };
        let above = if above < removed { above } else { removed };
        Rest {
            slots: if rest.slots > above {
                rest.slots
            } else {
                above
            },
            ..rest
        }
    }

    pub(crate) const fn rest_above(slots: usize) -> usize {
        Self::rest(DeviceKind::Nvme, 0, slots).slots
    }

    pub(crate) const fn expected(kind: DeviceKind, chunk: u32) -> Self {
        match Self::select(Self::expected_grant(kind), chunk) {
            Ok(shape) => Self {
                write_join: Self::facts(kind).write_join,
                ..shape
            },
            Err(_) => Self::EBS,
        }
    }

    /// `puts_backed` caps a row's large PUT count by its write buffers, by its free slots and by `most`
    /// ([`KindFacts::puts`]). `None` counts as [`HostGrant::SPARE_SLOTS`] free slots.
    pub fn puts_backed(most: u32, write_buffers: u32, free_slots: Option<u32>) -> u32 {
        let free = free_slots.unwrap_or(HostGrant::SPARE_SLOTS);
        most.min(write_buffers / 2).min(free / SLOTS_A_PUT)
    }

    /// `maintenance()` returns the number of maintenance buffers per arena for this shape.
    pub fn maintenance(&self) -> u32 {
        (READ_DEPTH as u32)
            .min(u32::from(self.table_depth))
            .max(self.metadata_commands)
    }

    /// The shape of a device of `kind` under `driver`'s and `host`'s grants, with the values an owner's start takes
    /// beside it (ONE-RULE). `chunk` is the record chunk length in bytes. A device whose driver states no kind
    /// keeps [`select`](Self::select) of its transfer.
    ///
    /// # Errors
    ///
    /// [`ShapeRefusal::HeaderFit`] as [`select`](Self::select) returns it; then, for a kind that follows its grants,
    /// [`ShapeRefusal::ReportBound`] and [`ShapeRefusal::BelowToday`] in the order [`follow`](Self::follow) gives;
    /// then `BelowToday` of the open writes for a caller's bound of zero, under the one write a PUT needs.
    pub fn derive(
        kind: Option<DeviceKind>,
        driver: &DriverGrant,
        chunk: u32,
        host: &HostGrant,
    ) -> Result<Shaped, ShapeRefusal> {
        let facts = kind.map(Self::facts);
        Self::derive_by(facts.as_ref(), kind, driver, chunk, host)
    }

    /// [`derive`](Self::derive) with `facts` as the row of `kind`. The result's open writes are at most the
    /// caller's [`HostGrant::open_writes`], for a result of today's shape as for a derived one.
    pub(crate) fn derive_by(
        facts: Option<&KindFacts>,
        kind: Option<DeviceKind>,
        driver: &DriverGrant,
        chunk: u32,
        host: &HostGrant,
    ) -> Result<Shaped, ShapeRefusal> {
        let shape = Self::today(kind, driver.transfer, chunk)?;
        let row = facts.map_or((ReadShare::Kept, 1), |facts| {
            (facts.read_share, facts.maintain)
        });
        let today = Shaped::today(shape, driver.report, row);
        let shaped = match facts {
            Some(facts) => Self::follow(facts, today, driver, (host, chunk))?,
            None => today,
        };
        // The caller's bound holds every result, the kind's shape of today among them.
        let beside = kind.and_then(Self::writes_beside_reads);
        let open_writes = (shaped.open_writes)
            .min(host.open_writes.unwrap_or(u32::MAX))
            .min(beside.unwrap_or(u32::MAX));
        if open_writes == 0 {
            return Err(ShapeRefusal::BelowToday {
                member: ShapeMember::OpenWrites,
                derived: 0,
                today: 1,
            });
        }
        let small_puts = match (facts.and_then(|facts| facts.puts_all), host.free_slots) {
            (Some(all), Some(free)) => {
                let room = all.saturating_sub(shaped.puts);
                // Large PUTs have priority. Small PUTs use the free slots above both the spare slots and the
                // large PUTs' slots.
                let large = HostGrant::SPARE_SLOTS.max(shaped.puts.saturating_mul(SLOTS_A_PUT));
                match room.min(free.saturating_sub(large) / SLOTS_A_PUT) {
                    places if places < u32::from(host.clients).max(2) => 0,
                    places => places,
                }
            }
            _ => 0,
        };
        Ok(Shaped {
            open_writes,
            small_puts,
            ..shaped
        })
    }

    /// The rule's body over one kind's row and that kind's `today`.
    ///
    /// A row returns `today` where it does not follow its grants ([`Follows`]): at every grant, where no rate is
    /// stated of the volume, or on a device with Reports whose volume states none, since the bound on that
    /// device's table is computed from the rate. Otherwise:
    ///
    /// - The table holds at most the driver's queue and, on a device with Reports, [`report_bound`] of the
    ///   stated rate.
    /// - A read holds ahead as many commands as the largest object the host admits has beyond its first, those of
    ///   one extent for each of its extents, at most [`MAX_READ_AHEAD`]. The read buffers back a GET for each
    ///   [`AttachShape::BUFFERS_PER_READ`] of them and one for each command ahead.
    /// - The metadata commands and the reservation commands keep their slots. Of the rest the table keeps a
    ///   quarter from the reads, rounded down, and no fewer than a slot for each client and than `today`'s write
    ///   share. The reads take what is left, at most the commands the backed GETs hold at once.
    /// - A PUT takes a write command and a write buffer of its own, at most half the write buffers and the
    ///   row's count ([`KindFacts::puts`]). The writes take the slots the reads leave, at most the write
    ///   buffers the PUTs leave: a write command holds a buffer to its end, so a slot past them would stand
    ///   empty.
    /// - [`puts_backed`](Self::puts_backed) also caps the large PUT count at one PUT per [`SLOTS_A_PUT`] free
    ///   slots of the volume.
    /// - A GET holds one read command at the least, so the GETs are the backed ones, at most the read commands.
    /// - The open writes are the commands the PUTs write at once, one object's for each PUT, and at most what
    ///   the kind's lending gives the derived shares. Where a transfer is cut in several buffers, a large record is
    ///   written in as many commands, and those beyond one a PUT take the write and the metadata shares alone. Its reads
    ///   can be more ([`KindFacts::fine_cut`]).
    ///
    /// # Errors
    ///
    /// In this order: [`ShapeRefusal::ReportBound`] for a bound under `today`'s table; then
    /// [`ShapeRefusal::BelowToday`] for the first of the table depth, the read buffers, the write buffers, the
    /// read operations, the read commands, the write commands and the PUTs that the grants hold under `today`'s.
    fn follow(
        facts: &KindFacts,
        today: Shaped,
        driver: &DriverGrant,
        (host, chunk): (&HostGrant, u32),
    ) -> Result<Shaped, ShapeRefusal> {
        let shape = today.shape;
        let rate = host.commands_a_second(shape.buffer_bytes);
        let granted = host.read_bytes != 0 || host.write_bytes != 0;
        let follows = match facts.follows {
            Follows::Stated => rate.is_some(),
            Follows::Always => rate.is_some() || (granted && driver.report.is_none()),
        };
        if !follows {
            return Ok(today);
        }
        let rated = driver.report.zip(rate);
        let bound = rated.map(|(report, rate)| report_bound(report.deadline_us, rate));
        let floor = u32::from(shape.table_depth);
        if let Some(bound) = bound.filter(|bound| *bound < floor) {
            return Err(ShapeRefusal::ReportBound {
                bound,
                today: floor,
            });
        }
        // The Report shares `today`'s table as well, so the bound stands ahead of the transfers that keep that shape.
        if shape.write_join != facts.write_join && facts.pages_out.is_none() {
            return Ok(today);
        }
        let below = |member, derived: u32, today: u32| match derived < today {
            true => Err(ShapeRefusal::BelowToday {
                member,
                derived,
                today,
            }),
            false => Ok(()),
        };
        below(ShapeMember::TableDepth, driver.queue, floor)?;
        // When `facts.bodies_out` is `Some`, driver queue slots above `facts.queue` provide extra read-command
        // capacity.
        let (queue, beyond) = match facts.bodies_out {
            Some(_) => (
                driver.queue.min(facts.queue),
                driver.queue.saturating_sub(facts.queue),
            ),
            None => (driver.queue, 0),
        };
        let need = rated.map(|(_, rate)| rate_need(host.operations.unwrap_or(rate)).max(floor));
        let bounded = (bound.unwrap_or(u32::MAX))
            .min(need.unwrap_or(u32::MAX))
            .min(u32::from(u16::MAX));
        let table = queue.min(bounded);
        let buffer = u64::from(shape.buffer_bytes.max(1));
        let buffers = |bytes: u64| u32::try_from(bytes / buffer).unwrap_or(u32::MAX);
        let (read_buffers, write_buffers) = (buffers(host.read_bytes), buffers(host.write_bytes));
        below(ShapeMember::ReadBuffers, read_buffers, today.read_buffers)?;
        below(
            ShapeMember::WriteBuffers,
            write_buffers,
            today.write_buffers,
        )?;
        // The commands of the largest object the host admits: those of one extent for each of its extents.
        let commands =
            (EXTENT_CHARGE_LIMIT.div_ceil(buffer)).saturating_mul(u64::from(host.extents.max(1)));
        let commands = u32::try_from(commands).unwrap_or(u32::MAX);
        let ahead = (commands.saturating_sub(1)).min(u32::from(MAX_READ_AHEAD));
        let backed = read_buffers / (Self::BUFFERS_PER_READ + ahead);
        let reserved = driver.report.map_or(0, |report| report.commands);
        let left = table.saturating_sub(shape.metadata_commands.saturating_add(reserved));
        let kept = (left / 4)
            .max(u32::from(host.clients))
            .max(today.write_commands);
        let reads = (backed.saturating_mul(1 + ahead))
            .min(left.saturating_sub(kept))
            .min(facts.reads.unwrap_or(u32::MAX));
        let rest = left - reads;
        let puts = Self::puts_backed(facts.puts, write_buffers, host.free_slots).min(rest);
        let writes = rest.min(write_buffers - puts);
        let gets = backed.min(reads);
        below(ShapeMember::ReadOps, gets, today.gets)?;
        below(ShapeMember::ReadCommands, reads, shape.read_commands)?;
        below(ShapeMember::WriteCommands, writes, today.write_commands)?;
        below(ShapeMember::Puts, puts, today.puts)?;
        let depth = reads + shape.metadata_commands + reserved + writes;
        // A GET counted by bytes holds one read command and one read buffer at the least.
        let count = match facts.bodies_out {
            Some(_) => (reads + beyond.min(bounded - depth)).min(read_buffers),
            None => gets,
        };
        let beyond = count.saturating_sub(reads);
        let parts = read_parts(facts.write_parts, host, shape.buffer_bytes, chunk);
        let cut = match host.is_fast() {
            true => read_parts(facts.read_parts, host, shape.buffer_bytes, chunk),
            false => parts,
        };
        let parted =
            (commands.saturating_mul(cut).saturating_sub(1)).min(u32::from(MAX_READ_AHEAD));
        let shape = Self {
            read_ops: count,
            read_commands: reads + beyond,
            read_ahead: parted as u8,
            table_depth: (depth + beyond) as u16,
            ..shape
        };
        let written = puts.saturating_mul(commands);
        // The further commands of a large record take the write share and the metadata slots, and leave the read share to the reads.
        let further = (written.saturating_mul(parts)).min(writes + shape.metadata_commands);
        let open_writes = lent_to(&shape, writes, facts.read_share).min(written.max(further));
        Ok(Shaped {
            shape,
            write_commands: writes,
            read_buffers: read_buffers.saturating_mul(parts),
            read_buffer_bytes: shape.buffer_bytes / parts,
            write_buffers,
            gets: count,
            get_bytes: (facts.bodies_out).map(|out| out / u64::from(host.owners.max(1))),
            puts,
            small_puts: 0,
            open_writes,
            maintain: today.maintain,
        })
    }

    /// # Errors
    ///
    /// The refusals come in this order: `Table(Geometry(..))` and [`ShapeRefusal::HeaderFit`] from
    /// [`granted`](Self::granted); [`ShapeRefusal::Departs`] for the first member that differs from the selected
    /// shape, in the order of [`ShapeMember`]'s variants; [`ShapeRefusal::Table`] where
    /// [`CommandTable::check_driver`] refuses a table of `depth` slots over the device.
    pub fn admit_granted<P: Platform, D: Disk>(
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        disk: &D,
        depth: u16,
    ) -> Result<Self, ShapeRefusal> {
        let held = ShapeHeld::of(storage, arena);
        let kind = disk.attach_facts().map(|facts| facts.kind);
        Self::admit_granted_held(&held, disk.geometry(), kind, depth)
    }

    /// # Errors
    ///
    /// `admit_granted_held` returns the errors of [`admit_granted`](Self::admit_granted) in the same order.
    pub(crate) fn admit_granted_held(
        held: &ShapeHeld,
        geometry: DeviceGeometry,
        kind: Option<DeviceKind>,
        depth: u16,
    ) -> Result<Self, ShapeRefusal> {
        let shape = Self::granted_over(geometry, kind, held.chunk)?;
        shape.admit(held, geometry, depth)?;
        Ok(shape)
    }

    /// Holds the storage, the arena and `depth` to the shape the start asked of `disk`'s kind under `host`, and
    /// returns the shape the start attaches with: that one, or the lower one of the driver's own answer
    /// (SHAPE-FOLLOWS-GRANT).
    ///
    /// # Errors
    ///
    /// `admit_serving` returns [`ShapeRefusal::Kind`] when the driver's attach facts report `DeviceKind::Nvme`
    /// or `DeviceKind::Hdd` and `serving_selected(kind)` is `false`, before shape validation. For every other driver it
    /// returns the refusals of [`admit_derived`](Self::admit_derived).
    pub fn admit_serving<P: Platform, D: Disk>(
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        disk: &D,
        depth: u16,
        host: &HostGrant,
    ) -> Result<Shaped, ShapeRefusal> {
        Self::admit_kind(disk.attach_facts())?;
        let held = ShapeHeld::of(storage, arena);
        let kind = disk.attach_facts().map(|facts| facts.kind);
        let granted = (disk.geometry(), disk.reservation_limits());
        let shaped = Self::admit_derived(&held, granted, kind, depth, host)?;
        let most = disk
            .attach_facts()
            .map_or(u32::MAX, AttachFacts::open_writes);
        Ok(Shaped {
            open_writes: shaped.open_writes.min(most),
            ..shaped
        })
    }

    /// The comparison of `held` and `depth` with the shape a start asks, member for member, and the shape it
    /// attaches with.
    ///
    /// A start asks the shape [`derive`](Self::derive) gives the queue of its kind's row under the driver's
    /// transfer and reservation limits and under `host`, and asks the driver for that table. Where the driver
    /// keeps the table, the start attaches with the shape it asked. Where the driver keeps fewer commands, the
    /// rule runs again under the driver's own queue, and the start attaches with that result: the same
    /// buffers, and counts at or under the ones it asked. The rule gives the small PUTs the places that the
    /// large ones leave, so its result under fewer large PUTs is held to the asked count of small PUTs.
    ///
    /// # Errors
    ///
    /// In this order: `Table(Geometry(..))` for an invalid geometry; the refusals of [`derive`](Self::derive)
    /// for the asked shape; [`ShapeRefusal::Departs`] for the first member of `held` and `depth` that differs
    /// from the asked shape, in the order of [`ShapeMember`]'s variants; the refusals of `derive` under the
    /// driver's own queue; [`ShapeRefusal::Table`] where [`CommandTable::check_driver`] refuses a table of the
    /// returned shape's depth over the device.
    pub(crate) fn admit_derived(
        held: &ShapeHeld,
        (geometry, reservation): (DeviceGeometry, Option<ReservationLimits>),
        kind: Option<DeviceKind>,
        depth: u16,
        host: &HostGrant,
    ) -> Result<Shaped, ShapeRefusal> {
        let valid = (geometry.validate())
            .map_err(|error| ShapeRefusal::Table(TableError::Geometry(error)))?;
        let driver = DriverGrant::of(valid, reservation);
        let row = DriverGrant {
            queue: kind.map_or(driver.queue, Self::asked),
            ..driver
        };
        let asked = Self::derive(kind, &row, held.chunk, host)?;
        asked.shape.departs(held, depth, asked.read_buffer_bytes)?;
        let kept = match driver.queue < u32::from(depth) {
            true => {
                let kept = Self::derive(kind, &driver, held.chunk, host)?;
                // The arena holds a small buffer for each small PUT of the asked shape.
                Shaped {
                    small_puts: kept.small_puts.min(asked.small_puts),
                    ..kept
                }
            }
            false => asked,
        };
        check_geometry(geometry, kept.shape.table_depth).map_err(ShapeRefusal::Table)?;
        Ok(kept)
    }

    /// # Errors
    ///
    /// `admit_kind` returns [`ShapeRefusal::Kind`] when `facts` report `DeviceKind::Nvme` or `DeviceKind::Hdd`
    /// and `serving_selected(kind)` is `false`.
    pub(crate) fn admit_kind(facts: Option<&AttachFacts>) -> Result<(), ShapeRefusal> {
        match facts.map(|facts| facts.kind) {
            Some(kind @ (DeviceKind::Nvme | DeviceKind::Hdd)) if !serving_selected(kind) => {
                Err(ShapeRefusal::Kind(kind))
            }
            Some(DeviceKind::Ebs | DeviceKind::Nvme | DeviceKind::Hdd) | None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::acceptance_tests::fields_of;
    use super::{AttachShape, Rest, ShapeRefusal};
    use crate::bind::{DeviceKind, identities};

    const CHUNK: u32 = 8192;

    #[test]
    fn a_new_volume_holds_the_least_of_three_regions_that_two_passes_do_not_fill() {
        const EBS: DeviceKind = DeviceKind::Ebs;
        const FAST: Option<u64> = Some(4_000_000_000);
        let region = |kind, rates, pass_ns| {
            AttachShape::new_delta_region(kind, rates, (pass_ns, 0), 64 << 30)
        };
        let edges = [
            (EBS, (None, None), 2_482_575_758, (16_384, 65_536)),
            (EBS, (Some(3_667), None), 2_482_575_758, (16_384, 65_536)),
            (EBS, (Some(256_000), None), 2_482_575_758, (16_384, 65_536)),
            (EBS, (Some(3_000), None), 3_034_259_260, (16_384, 65_536)),
            (EBS, (None, FAST), 2_482_575_758, (16_384, 65_536)),
            (EBS, (None, FAST), 9_929_848_485, (65_536, 262_144)),
            (EBS, (Some(256_000), FAST), 155_160_985, (16_384, 65_536)),
            (EBS, (Some(256_000), FAST), 620_615_531, (65_536, 262_144)),
            (EBS, (Some(3_000), FAST), 189_641_204, (16_384, 65_536)),
            (EBS, (Some(3_000), FAST), 758_530_093, (65_536, 262_144)),
            (
                EBS,
                (Some(3_000), Some(125_000_000)),
                298_288_732,
                (16_384, 65_536),
            ),
            (
                DeviceKind::Nvme,
                (None, None),
                6_826_770_834,
                (65_536, 262_144),
            ),
        ];
        for (kind, rates, pass_ns, held) in edges {
            let found = [pass_ns - 1, pass_ns].map(|pass_ns| region(kind, rates, pass_ns));
            assert_eq!(found, [held.0, held.1], "{kind} {rates:?} {pass_ns}");
        }
        let rotating = |pass_ns| {
            let volume = 12_800 << 30;
            AttachShape::new_delta_region(DeviceKind::Hdd, (None, None), (pass_ns, 0), volume)
        };
        assert_eq!(
            [5_632_261_945, 5_632_261_946].map(rotating),
            [65_536, 262_144],
            "by hand: 128,000 units a second are 5,818 blocks at 22 fills each"
        );
        let ends = [
            (EBS, (None, None), (16_384, 65_536)),
            (EBS, (Some(0), None), (16_384, 16_384)),
            (EBS, (Some(0), FAST), (16_384, 16_384)),
            (EBS, (None, Some(44_739_242)), (16_384, 16_384)),
            (EBS, (None, Some(44_739_243)), (16_384, 65_536)),
            (EBS, (Some(256_000), Some(178_956_970)), (16_384, 65_536)),
            (EBS, (Some(256_000), Some(178_956_971)), (16_384, 262_144)),
            (EBS, (Some(u64::MAX), Some(u64::MAX)), (16_384, 262_144)),
            (DeviceKind::Nvme, (None, None), (65_536, 262_144)),
            (DeviceKind::Hdd, (None, None), (65_536, 65_536)),
        ];
        for (kind, rates, held) in ends {
            let found = [0, u64::MAX].map(|pass_ns| region(kind, rates, pass_ns));
            assert_eq!(found, [held.0, held.1], "{kind} {rates:?}");
        }
    }

    #[test]
    fn a_new_local_volume_takes_a_region_of_which_half_outweighs_four_of_its_passes() {
        const GIB: u64 = 1 << 30;
        let rows = [
            (DeviceKind::Nvme, 64 * GIB, 8_192, 65_536),
            (DeviceKind::Nvme, 64 * GIB, 8_193, 262_144),
            (DeviceKind::Nvme, 64 * GIB, u64::MAX, 262_144),
            (DeviceKind::Nvme, 64 * GIB - 1, u64::MAX, 65_536),
            (DeviceKind::Hdd, 12_800 * GIB, 8_192, 65_536),
            (DeviceKind::Hdd, 12_800 * GIB, 8_193, 262_144),
            // Reading half of 262,144 blocks in 3 s requires at least 178,956,971 bytes/s. `steady_rate` first reaches
            // that rate at 4,691,249,620,583 bytes of capacity.
            (DeviceKind::Hdd, 4_691_249_620_583, u64::MAX, 262_144),
            (DeviceKind::Hdd, 4_691_249_620_582, u64::MAX, 65_536),
            (DeviceKind::Hdd, 64 * GIB, u64::MAX, 65_536),
            (DeviceKind::Ebs, 64 * GIB, u64::MAX, 16_384),
        ];
        let stated = (Some(256_000), Some(4_000_000_000));
        for (kind, bytes, units, region) in rows {
            let found = AttachShape::new_delta_region(kind, stated, (0, units), bytes);
            assert_eq!(
                found, region,
                "{kind} of {bytes} bytes, {units} units a pass"
            );
        }
    }

    #[test]
    fn a_new_volume_gives_a_region_above_its_kind_s_least_at_most_a_64th_of_its_bytes() {
        const GIB: u64 = 1 << 30;
        let stated = (Some(256_000), Some(4_000_000_000));
        let rows = [
            (DeviceKind::Ebs, stated, 0, 16_384),
            (DeviceKind::Ebs, stated, 16 * GIB - 1, 16_384),
            (DeviceKind::Ebs, stated, 16 * GIB, 65_536),
            (DeviceKind::Ebs, stated, 64 * GIB - 1, 65_536),
            (DeviceKind::Ebs, stated, 64 * GIB, 262_144),
            (DeviceKind::Ebs, stated, u64::MAX, 262_144),
            (DeviceKind::Nvme, (None, None), 0, 65_536),
            (DeviceKind::Nvme, (None, None), 64 * GIB - 1, 65_536),
            (DeviceKind::Nvme, (None, None), 64 * GIB, 262_144),
        ];
        for (kind, rates, bytes, region) in rows {
            let found = AttachShape::new_delta_region(kind, rates, (u64::MAX, 0), bytes);
            assert_eq!(found, region, "{kind} of {bytes} bytes");
        }
    }

    #[test]
    fn a_pass_takes_200_and_400_mb_a_second_on_nvme_and_64_mib_on_ebs_and_hdd() {
        let rows = [
            (DeviceKind::Nvme, (200_000_000, 400_000_000)),
            (DeviceKind::Ebs, (67_108_864, 268_435_456)),
            (DeviceKind::Hdd, (67_108_864, 67_108_864)),
        ];
        for (kind, share) in rows {
            assert_eq!(AttachShape::pass_share(kind), share, "{kind}");
            let pressed = match kind {
                DeviceKind::Nvme => 533_333_334,
                DeviceKind::Ebs | DeviceKind::Hdd => share.1,
            };
            assert_eq!(AttachShape::pressed_share(kind, None, 0), pressed, "{kind}");
        }
        assert_eq!(AttachShape::SHARED_PASS, (67_108_864, 268_435_456));
        let spread = rows.map(|(kind, _)| AttachShape::pass_spread(kind));
        assert_eq!(spread, [None, None, Some(2_097_152)]);
    }

    /// Worked by hand: 9,309 GiB give 381,296,640 bytes a second and 9,310 GiB 381,337,600, and 22 parts in 125 of
    /// them are 67,108,206 and 67,115,400 bytes beside the kind's 67,108,864. 12,800 GiB give 524,288,000.
    #[test]
    fn a_pressed_pass_on_hdd_takes_22_parts_in_125_of_its_volume_s_rate_from_9_310_gib_on_and_88_mib_at_the_most()
     {
        const KIND: DeviceKind = DeviceKind::Hdd;
        let pressed = |kind, gib: u64| AttachShape::pressed_share(kind, None, gib << 30);
        for (gib, share) in [
            (0, 67_108_864),
            (1, 67_108_864),
            (9_216, 67_108_864),
            (9_309, 67_108_864),
            (9_310, 67_115_400),
            (12_800, 92_274_688),
            (16_384, 92_274_688),
        ] {
            assert_eq!(pressed(KIND, gib), share, "{gib} GiB");
            assert!(
                share < 3 * AttachShape::pass_share(KIND).0,
                "{gib} GiB: a policy whose fast rate is three times its paced one is graded"
            );
            assert_eq!(
                (
                    pressed(DeviceKind::Ebs, gib),
                    pressed(DeviceKind::Nvme, gib)
                ),
                (268_435_456, 533_333_334),
                "{gib} GiB: the length moves no other kind"
            );
        }
        assert_eq!(
            AttachShape::pass_share_stated(KIND, Some(524_288_000)),
            (67_108_864, 67_108_864),
            "the rule of a volume's region keeps the kind's own figure"
        );
    }

    #[test]
    fn a_pressed_pass_takes_an_eighth_of_the_stated_bytes_on_ebs_and_no_less_than_256_mib() {
        let row = (67_108_864, 268_435_456);
        let rows = [
            (DeviceKind::Ebs, None, row),
            (DeviceKind::Ebs, Some(1_000_000_000), row),
            (DeviceKind::Ebs, Some(2_147_483_655), row),
            (
                DeviceKind::Ebs,
                Some(2_147_483_656),
                (67_108_864, 268_435_457),
            ),
            (
                DeviceKind::Ebs,
                Some(4_194_304_000),
                (67_108_864, 524_288_000),
            ),
            (
                DeviceKind::Nvme,
                Some(4_194_304_000),
                (200_000_000, 400_000_000),
            ),
            (
                DeviceKind::Hdd,
                Some(4_194_304_000),
                (67_108_864, 67_108_864),
            ),
        ];
        for (kind, bytes, share) in rows {
            assert_eq!(
                AttachShape::pass_share_stated(kind, bytes),
                share,
                "{kind} {bytes:?}"
            );
        }
    }

    #[test]
    fn the_row_of_nvme_asks_two_queue_pairs_of_1024_entries_and_every_other_row_one_of_the_layer_s()
    {
        let rows = [
            (DeviceKind::Nvme, 2, Some(1024)),
            (DeviceKind::Ebs, 1, None),
            (DeviceKind::Hdd, 1, None),
        ];
        for (kind, pairs, entries) in rows {
            let row = (
                AttachShape::queue_pairs(kind),
                AttachShape::queue_entries(kind),
            );
            assert_eq!(row, (pairs, entries), "{kind}");
        }
    }

    #[test]
    fn an_nvme_owner_opens_its_second_pair_at_72_commands_and_no_other_kind_waits() {
        let kinds = [DeviceKind::Nvme, DeviceKind::Ebs, DeviceKind::Hdd];
        assert_eq!(kinds.map(AttachShape::second_pair_at), [72, 0, 0]);
    }

    #[test]
    fn the_owners_of_one_drive_keep_four_joined_commands_out_and_each_one_to_three() {
        let owners = [1, 2, 3, 4, 8];
        let pages = |kind| owners.map(|owners| AttachShape::pages_out_of(kind, owners));
        assert_eq!(pages(DeviceKind::Nvme), [3, 2, 1, 1, 1]);
        assert_eq!(pages(DeviceKind::Ebs), [0; 5]);
        assert_eq!(pages(DeviceKind::Hdd), [0; 5]);
    }

    #[test]
    fn the_row_of_nvme_asks_eight_payload_parts_and_the_rows_of_ebs_and_hdd_one() {
        let rows = [
            (DeviceKind::Nvme, 8),
            (DeviceKind::Ebs, 1),
            (DeviceKind::Hdd, 1),
        ];
        for (kind, parts) in rows {
            assert_eq!(AttachShape::payload_parts(kind), parts, "{kind}");
        }
    }

    #[test]
    fn each_kind_s_expected_grant_is_the_largest_command_of_the_identify_fixture_of_each_of_its_rows()
     {
        let rows: Vec<_> = identities().collect();
        assert_eq!(rows.len(), 4, "premise: the identity table's rows");
        for (kind, _, pci) in rows {
            assert_eq!(
                AttachShape::expected_grant(kind),
                fields_of(kind, pci).limits.command,
                "{kind} at {pci:04x?}"
            );
        }
    }

    #[test]
    fn nvme_expects_the_24_command_shape_of_131_072_byte_buffers_ebs_the_ebs_shape_and_hdd_that_shape_with_a_join_of_262_144()
     {
        let nvme = AttachShape {
            read_ops: 8,
            read_commands: 16,
            read_ahead: 1,
            buffer_bytes: 131_072,
            table_depth: 24,
            metadata_commands: 1,
            write_join: 131_072,
        };
        assert_eq!(AttachShape::expected(DeviceKind::Nvme, CHUNK), nvme);
        let of_262_144 = |write_join| AttachShape {
            read_ops: 8,
            read_commands: 8,
            read_ahead: 0,
            buffer_bytes: 262_144,
            table_depth: 16,
            metadata_commands: 1,
            write_join,
        };
        assert_eq!(
            AttachShape::expected(DeviceKind::Ebs, CHUNK),
            of_262_144(262_144)
        );
        assert_eq!(
            AttachShape::expected(DeviceKind::Hdd, CHUNK),
            of_262_144(262_144)
        );
    }

    #[test]
    fn a_kind_whose_expected_grant_holds_no_chunk_expects_the_ebs_shape() {
        assert_eq!(
            AttachShape::select(131_072, 262_144),
            Err(ShapeRefusal::HeaderFit {
                granted: 131_072,
                chunk: 262_144
            }),
            "premise: a 131,072-byte grant holds no chunk of 262,144 bytes"
        );
        assert_eq!(
            AttachShape::expected(DeviceKind::Nvme, 262_144),
            AttachShape::EBS
        );
    }

    /// The rows state a volume's payload units and object slots, then the units and the slots it rests on each
    /// kind. A kind's values are what its rate retires in 80 ms, worked by hand: 6,000 MB a second are 1,464,844
    /// units a second and 87,700 objects, 4,000 MB a second 976,563 units and 58,480 objects, 540 MB a second
    /// 131,836 units and 7,895 objects, each times 80 and divided by 1,000, rounded down. For payload units and
    /// object slots separately, `AttachShape::rest` takes the smaller of the device kind's 80 ms retirement count
    /// and the volume count divided by 16, rounded down. A count below 16 yields zero for that field.
    #[test]
    fn each_kind_rests_what_its_rate_retires_in_80_ms_and_at_most_one_part_in_16_of_the_volume() {
        let rows = [
            (DeviceKind::Nvme, 915_527_343, 1_834_235, 117_187, 7_016),
            (DeviceKind::Ebs, 915_527_343, 1_834_235, 78_125, 4_678),
            (DeviceKind::Hdd, 915_527_343, 1_834_235, 10_546, 631),
            (DeviceKind::Nvme, 1_875_008, 112_272, 117_187, 7_016),
            (DeviceKind::Nvme, 1_874_991, 112_255, 117_186, 7_015),
            (DeviceKind::Ebs, 1_250_000, 74_848, 78_125, 4_678),
            (DeviceKind::Ebs, 1_249_999, 74_847, 78_124, 4_677),
            (DeviceKind::Hdd, 168_736, 10_096, 10_546, 631),
            (DeviceKind::Hdd, 168_735, 10_095, 10_545, 630),
            (DeviceKind::Nvme, 16_384, 32_800, 1_024, 2_050),
            (DeviceKind::Hdd, 4_096, 8_224, 256, 514),
            (DeviceKind::Ebs, 15, 15, 0, 0),
        ];
        for (kind, payload, objects, units, slots) in rows {
            assert_eq!(
                AttachShape::rest(kind, payload, objects),
                Rest { units, slots },
                "{kind} at {payload} units and {objects} slots"
            );
        }
    }

    /// At 4,000,000,000 bytes per second, 172 ms yields 688,000,000 bytes: 167,968 units of 4,096 bytes and 10,058
    /// objects of 68,400 bytes. At 4,194,304,000, 172 ms yields 721,420,288 bytes: 176,128 units and 10,547 objects.
    /// At 131,072,000, 172 ms yields 22,544,384 bytes: 5,504 units and 329 objects. Where the plan holds small
    /// places each object is one unit, and 108,000 of them a second are 18,576, which 442,368,000 bytes a second
    /// fill to the object. With no rate stated, 83,886,080 bytes a second for 80 ms are 6,710,886 bytes: 1,638 units
    /// and 98 objects. A volume rests at most one part in 32 of its own units and slots, rounded down,
    /// or with small places one slot in 16 up to 7,016 where those are more.
    #[test]
    fn a_stated_rate_rests_what_it_fills_in_172_ms_and_at_most_one_part_in_32_of_the_volume() {
        let (whole, keys) = (16_777_216, 1_000_064);
        let rows = [
            (Some(4_000_000_000), false, whole, keys, 167_968, 10_058),
            (Some(4_194_304_000), false, whole, keys, 176_128, 10_547),
            (Some(4_194_304_000), true, whole, keys, 176_128, 18_576),
            (Some(442_368_000), true, whole, keys, 18_576, 18_576),
            (Some(442_367_999), true, whole, keys, 18_575, 18_575),
            (Some(131_072_000), false, whole, 200_064, 5_504, 329),
            (Some(131_072_000), true, whole, 200_064, 5_504, 5_504),
            (
                Some(4_000_000_000),
                false,
                5_374_976,
                321_856,
                167_968,
                10_058,
            ),
            (
                Some(4_000_000_000),
                false,
                5_374_975,
                321_855,
                167_967,
                10_057,
            ),
            (Some(u64::MAX), false, 64, 96, 2, 3),
            (Some(u64::MAX), true, 64, 96, 2, 6),
            (None, false, whole, keys, 1_638, 98),
            (None, true, whole, keys, 1_638, 1_638),
            (None, true, 32_768, 2_048, 1_024, 128),
            (Some(4_194_304_000), true, whole, 200_064, 176_128, 7_016),
            (Some(4_194_304_000), true, whole, 224_544, 176_128, 7_017),
        ];
        for (bytes, small, payload, objects, units, slots) in rows {
            assert_eq!(
                AttachShape::rest_stated(bytes, small, payload, objects),
                Rest { units, slots },
                "{bytes:?} bytes a second at {payload} units and {objects} slots, small places {small}"
            );
        }
    }
}
