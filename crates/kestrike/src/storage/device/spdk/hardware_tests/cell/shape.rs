//! A shape record configures a measured run's plan, buffer pools and attach. The input check reads it from the file
//! `KESTRIKE_CELL_SHAPE` names and validates the record using the product's attach checks and a driver that
//! refuses each command, ahead of the bind.
//!
//! The build's attach checks, including its read-ahead limit, determine which shape records the input check accepts.

use serde_json::{Value, json};

use super::super::super::limits::{Limits, NamespaceFacts};
use super::super::TICK;
use super::binding::{Rated, session_at};
use super::device::{limits, queue_depth};
use super::json::{self, Field};
use super::owner::{BUFFER_BYTES, ENGINE_BUDGET, OwnerFile, Shape, sourced, variant};
use super::tools::sha256_of;
use crate::failover::records::{Layout, NamedCheckpoint, slot_units};
use crate::storage::device::{BufferConfig, PoolKind, PoolSpec};
use crate::storage::placement::NodeMask;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::recovery::Session;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::facts_for;
use crate::storage::warm_cycle::{Captured, warmed};
use crate::storage::{
    AttachError, AttachFacts, BufferArena, CommandToken, CompletionSink, DeviceGeometry,
    DeviceRange, Disk, DmaRange, EngineBudget, IO_UNIT, KeptBytes, QuiesceStatus, RefusalReason,
    ReservationCommand, ReservationLimits, ServingAuthority, SubmitRefusal, TickConfig,
    ValidatedBufferConfig, Volume,
};

pub(crate) const VARIABLE: &str = "KESTRIKE_CELL_SHAPE";
/// A refusal of a record's values starts with this word.
pub(crate) const REFUSED: &str = "shape-record";
pub(crate) const TABLE_DEPTH: u16 = 8;
/// `charged` refuses pools whose backing exceeds 32 GiB before it builds the heap arena.
pub(crate) const DRY_BACKING: usize = 1 << 35;
const READ_COMMANDS: u32 = 4;
const READ_AHEAD: u8 = 0;
const METADATA_COMMANDS: u32 = 1;
const SECTOR: u32 = 512;
const PAGE: usize = 4096;
const DECLINED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::DeviceGone,
    code: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub(crate) struct Values {
    /// The plan's read operations live at once.
    pub(crate) read_ops: u32,
    pub(crate) read_commands: u32,
    pub(crate) read_ahead: u8,
    /// The buffer length of the read, receive and maintenance pools.
    pub(crate) buffer_bytes: u32,
    /// The command table's depth at each attach.
    pub(crate) table_depth: u16,
    /// The maintenance pool holds at least `metadata_commands` buffers.
    pub(crate) metadata_commands: u32,
    /// A zero `write_join` preserves the six-member JSON form.
    #[serde(skip_serializing_if = "is_zero")]
    pub(crate) write_join: u32,
    #[serde(skip_serializing_if = "is_unset")]
    pub(crate) best_fit: bool,
    #[serde(skip_serializing_if = "is_unset")]
    pub(crate) hold_full: bool,
    /// The buffers of the read and the write pool, where the host's plan states them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) read_buffers: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) write_buffers: Option<u32>,
    /// The read pool uses the host plan's `read_buffer_bytes` value when present and `buffer_bytes` otherwise.
    #[serde(skip)]
    pub(crate) read_buffer_bytes: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) fills: Option<u32>,
    #[serde(skip_serializing)]
    pub(crate) gets: Option<u32>,
    #[serde(skip_serializing)]
    pub(crate) packets: Option<u32>,
    /// `kept_tails` reports whether the host's plan configures kept tails for the volume's kind, regardless of the place count.
    #[serde(skip)]
    pub(crate) kept_tails: bool,
    #[serde(skip)]
    pub(crate) shared_tails: bool,
    #[serde(skip)]
    pub(crate) short_removals: bool,
    #[serde(skip)]
    pub(crate) kept_bytes: KeptBytes,
}

fn is_unset(value: &bool) -> bool {
    !*value
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl Values {
    pub(crate) fn absent(concurrency: u32) -> Self {
        Self {
            read_ops: concurrency.max(2),
            read_commands: READ_COMMANDS,
            read_ahead: READ_AHEAD,
            buffer_bytes: BUFFER_BYTES,
            table_depth: TABLE_DEPTH,
            metadata_commands: METADATA_COMMANDS,
            write_join: 0,
            best_fit: false,
            hold_full: false,
            read_buffers: None,
            write_buffers: None,
            read_buffer_bytes: None,
            fills: None,
            gets: None,
            packets: None,
            kept_tails: false,
            shared_tails: false,
            short_removals: false,
            kept_bytes: KeptBytes::NONE,
        }
    }

    /// Each read operation holds one read-pool buffer per command, up to `1 + read_ahead` buffers. The pool holds
    /// that many for every operation at once.
    pub(crate) fn read_buffers(&self) -> Option<u32> {
        if self.read_buffers.is_some() {
            return self.read_buffers;
        }
        let held = (self.read_ops).checked_mul(1 + u32::from(self.read_ahead))?;
        held.max(4).checked_add(4)
    }

    /// The plan uses `table_depth` to bound warm-read demand on the maintenance pool, at most [`READ_DEPTH`] reads.
    ///
    /// [`READ_DEPTH`]: crate::storage::checkpoint::READ_DEPTH
    pub(crate) fn warm_reads(&self) -> u32 {
        (crate::storage::checkpoint::READ_DEPTH as u32).min(u32::from(self.table_depth))
    }

    /// The measurement cell reserves enough maintenance buffers for either metadata commands or warm reads.
    pub(crate) fn maintenance(&self) -> u32 {
        self.metadata_commands.max(self.warm_reads())
    }

    #[cfg(test)]
    pub(crate) fn pools(&self, node: u32) -> Option<Result<ValidatedBufferConfig, String>> {
        self.pools_holding(self.metadata_commands, node)
    }

    pub(crate) fn cell_pools(&self, node: u32) -> Option<Result<ValidatedBufferConfig, String>> {
        self.pools_holding(self.maintenance(), node)
    }

    /// `pools_holding` returns `None` if the `ReadResponse` or `ReceiveWrite` buffer count exceeds `u32::MAX`.
    ///
    /// # Errors
    ///
    /// `pools_holding` returns `Some(Err(_))` if `node` lies outside a [`NodeMask`] or `BufferConfig::validate` rejects the configuration.
    fn pools_holding(
        &self,
        maintenance: u32,
        node: u32,
    ) -> Option<Result<ValidatedBufferConfig, String>> {
        use crate::storage::device::{BufferConfig, PoolKind, PoolSpec};
        let slots = self.read_buffers()?;
        let receive = self.write_buffers.or(slots.checked_mul(2))?;
        let pool = |kind, count, buffer_len| PoolSpec {
            kind,
            count,
            buffer_len,
        };
        let read_len = self.read_buffer_bytes.unwrap_or(self.buffer_bytes);
        let pools = [
            pool(PoolKind::ReadResponse, slots, read_len),
            pool(PoolKind::ReceiveWrite, receive, self.buffer_bytes),
            pool(PoolKind::Maintenance, maintenance, self.buffer_bytes),
            pool(PoolKind::Reservation, 2, IO_UNIT as u32),
            pool(
                PoolKind::PacketReceive,
                self.packets.unwrap_or(0),
                BUFFER_BYTES,
            ),
        ];
        let pools = &pools[..pools.len() - usize::from(self.packets.is_none())];
        let nodes = match mask_of(node) {
            Ok(nodes) => nodes,
            Err(refused) => return Some(Err(format!("arena: {refused}"))),
        };
        let config = BufferConfig {
            hugepage: crate::storage::os::HugepageSize::TwoMiB,
            nodes,
            pools,
        };
        let validated = config.validate();
        Some(validated.map_err(|error| format!("arena config: {error:?}")))
    }
}

pub(crate) fn mask_of(node: u32) -> Result<NodeMask, String> {
    NodeMask::from_nodes(&[node as usize]).ok_or_else(|| format!("node {node}"))
}

pub(crate) fn share_json(share: crate::storage::HostShare) -> Value {
    json!({"bytes": share.bytes, "interval": share.interval, "owners": share.owners})
}

pub(crate) fn arena_pages(pools: &ValidatedBufferConfig) -> u64 {
    let page = crate::storage::os::HugepageSize::TwoMiB.bytes();
    pools.backing_len().div_ceil(page) as u64
}

/// `sha256` is the digest of the record file's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    sha256: String,
    values: Values,
    tick: TickConfig,
    journal: Option<u64>,
    /// The most delta blocks of the journal's region on the volume's kind, where the volume holds a journal.
    region: Option<u64>,
    share: Option<crate::storage::HostShare>,
    parts: Option<u32>,
    budget: Option<usize>,
}

fn whole<T>(field: &Field<'_>, high: T) -> Result<T, String>
where
    T: TryFrom<u64>,
    u64: From<T>,
{
    let read = field.integer(0, u64::from(high))?;
    let converted = T::try_from(read);
    Ok(converted
        .unwrap_or_else(|_| unreachable!("`integer` bounds {read} by `high`, a value of the type")))
}

impl Record {
    /// `parse` reads one JSON object with exactly the six members and an optional seventh, `write_join`, each a
    /// digits-only whole number of its type. An absent `write_join` reads 0.
    ///
    /// # Errors
    ///
    /// `parse` prefixes each error with `VARIABLE` and `: `. It refuses text that is no JSON object, a repeated,
    /// unknown or missing member, or a value that violates its member's digits-only format or numeric range.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let read = || {
            let root = json::parse(bytes)?;
            let (
                [
                    read_ops,
                    read_commands,
                    read_ahead,
                    buffer_bytes,
                    table_depth,
                    metadata_commands,
                ],
                [write_join, best_fit, hold_full],
            ) = Field::root(&root).members_with(
                [
                    "read_ops",
                    "read_commands",
                    "read_ahead",
                    "buffer_bytes",
                    "table_depth",
                    "metadata_commands",
                ],
                ["write_join", "best_fit", "hold_full"],
            )?;
            Ok(Values {
                read_ops: whole(&read_ops, u32::MAX)?,
                read_commands: whole(&read_commands, u32::MAX)?,
                read_ahead: whole(&read_ahead, u8::MAX)?,
                buffer_bytes: whole(&buffer_bytes, u32::MAX)?,
                table_depth: whole(&table_depth, u16::MAX)?,
                metadata_commands: whole(&metadata_commands, u32::MAX)?,
                write_join: write_join.map_or(Ok(0), |join| whole(&join, u32::MAX))?,
                best_fit: best_fit.map_or(Ok(false), |field| field.boolean())?,
                hold_full: hold_full.map_or(Ok(false), |field| field.boolean())?,
                read_buffers: None,
                write_buffers: None,
                read_buffer_bytes: None,
                fills: None,
                gets: None,
                packets: None,
                kept_tails: false,
                shared_tails: false,
                short_removals: false,
                kept_bytes: KeptBytes::NONE,
            })
        };
        let values = read().map_err(|error: String| format!("{VARIABLE}: {error}"))?;
        Ok(Self {
            sha256: sha256_of(bytes),
            values,
            tick: TICK,
            journal: None,
            region: None,
            share: None,
            parts: None,
            budget: None,
        })
    }

    fn absent(concurrency: u32) -> Self {
        Self {
            sha256: String::new(),
            values: Values::absent(concurrency),
            tick: TICK,
            journal: None,
            region: None,
            share: None,
            parts: None,
            budget: None,
        }
    }

    pub(crate) fn journaled(record: Option<Self>, concurrency: u32, kind: &str) -> Self {
        Self {
            journal: Some(super::binding::paced(kind)),
            region: Some(super::binding::region(kind)),
            ..record.unwrap_or_else(|| Self::absent(concurrency))
        }
    }

    /// The bytes a second of a capture pass where the volume holds a journal.
    pub(crate) fn journal(&self) -> Option<u64> {
        self.journal
    }

    pub(crate) fn parts(&self) -> Option<u32> {
        self.parts
    }

    pub(crate) fn region(&self) -> Option<u64> {
        self.region
    }

    /// The shape, the storage poll and the buffers of the host's plan for a volume of `kind`, at the rates and under the limits of `rated` where the run states its volume's rates.
    ///
    /// # Errors
    ///
    /// The plan's refusal of that start, in the plan's words, and the errors of [`parse`](Self::parse).
    pub(crate) fn selected(kind: &str, rated: Option<&Rated>) -> Result<Option<Self>, String> {
        let members = super::binding::selected(kind, rated)?;
        let read = |members: Value| Self::parse(members.to_string().as_bytes());
        let record = members.map(read).transpose()?;
        let (read_buffers, write_buffers) = super::binding::buffers(kind, rated)?.unzip();
        let read_buffer_bytes = super::binding::read_buffer(kind, rated)?;
        let tick = super::binding::tick(kind, rated)?;
        let kept_tails = super::binding::keeps(kind, rated)?;
        let shared_tails = super::binding::shares(kind, rated)?;
        let (best_fit, hold_full) = super::binding::fit(kind);
        Ok(record.map(|record| Self {
            parts: Some(super::binding::parts(kind)),
            tick,
            values: Values {
                read_buffers,
                write_buffers,
                read_buffer_bytes,
                kept_tails,
                shared_tails,
                short_removals: super::binding::shortens(kind),
                kept_bytes: super::binding::kept_bytes(kind, KeptBytes::NONE),
                best_fit,
                hold_full,
                ..record.values
            },
            ..record
        }))
    }

    pub(crate) fn values(&self) -> Values {
        self.values
    }

    #[cfg(test)]
    pub(crate) fn sharing_tails(mut self) -> Self {
        self.values.shared_tails = true;
        self
    }

    pub(crate) fn filling(&self, fills: u32) -> Self {
        let values = Values {
            fills: Some(fills),
            ..self.values
        };
        Self {
            values,
            ..self.clone()
        }
    }

    pub(crate) fn lending(record: Option<Self>, concurrency: u32, packets: u32) -> Self {
        let record = record.unwrap_or_else(|| Self::absent(concurrency));
        let values = Values {
            packets: Some(packets),
            ..record.values
        };
        Self { values, ..record }
    }

    /// The storage of a plan over the record validates under `bytes`, where a plan over any other takes [`ENGINE_BUDGET`].
    pub(crate) fn budgeted(record: Option<Self>, concurrency: u32, bytes: usize) -> Self {
        Self {
            budget: Some(bytes),
            ..record.unwrap_or_else(|| Self::absent(concurrency))
        }
    }

    pub(crate) fn budget(&self) -> Option<usize> {
        self.budget
    }

    /// The record with a receive buffer for each of `fills` fills in flight and one more, where the host's plan states fewer: the attach asks that many of the receive pool. A record whose receive pool no plan states is returned as it is.
    pub(crate) fn receiving(&self, fills: u32) -> Self {
        let least = fills.saturating_add(1);
        let values = Values {
            write_buffers: self.values.write_buffers.map(|held| held.max(least)),
            ..self.values
        };
        Self {
            values,
            ..self.clone()
        }
    }

    pub(crate) fn hitting(&self, gets: u32) -> Self {
        let values = Values {
            gets: Some(gets),
            ..self.values
        };
        Self {
            values,
            ..self.clone()
        }
    }

    pub(crate) fn tick(&self) -> TickConfig {
        self.tick
    }

    pub(crate) fn shared(self, share: Option<crate::storage::HostShare>) -> Self {
        Self { share, ..self }
    }

    pub(crate) fn share(&self) -> Option<crate::storage::HostShare> {
        self.share
    }

    pub(crate) fn json(&self) -> Value {
        let mut object = json!(self.values);
        object["sha256"] = json!(self.sha256);
        object
    }
}

impl Shape {
    /// A named record polls as the harness did ahead of the product's shapes ([`TICK`]).
    pub(crate) fn tick(&self) -> TickConfig {
        self.record.as_ref().map_or(TICK, Record::tick)
    }

    /// Whether the run holds the open writes of the host's plan, as every shape of [`Record::selected`] does.
    pub(crate) fn bounded(&self) -> bool {
        self.values().write_buffers.is_some()
    }
}

/// `Dry` supplies device reports to `Volume::attach_charge`: `charged` uses the shape's description, and `planned` uses the driver's reports.
pub(crate) struct Dry {
    geometry: DeviceGeometry,
    limits: Option<ReservationLimits>,
    facts: Option<AttachFacts>,
}

/// `IO_QUEUE` counts SPDK qpair entries, including completion headroom.
pub(crate) const IO_QUEUE: u32 = 256;

/// `granted` rounds `capacity` down to a multiple of `SECTOR` bytes when computing namespace limits.
///
/// # Errors
///
/// `granted` returns the debug form of the `LimitsError` from `NamespaceFacts::limits`.
pub(crate) fn granted(capacity: u64, values: &Values) -> Result<Limits, String> {
    let namespace = NamespaceFacts {
        active: true,
        sector_size: SECTOR,
        sectors: capacity / u64::from(SECTOR),
        metadata_size: 0,
        protection_type: 0,
        max_transfer: values.buffer_bytes,
        boundary: 0,
        max_queue_size: IO_QUEUE,
    };
    let granted = namespace.limits(queue_depth(values.table_depth));
    granted.map_err(|error| format!("{error:?}"))
}

impl Dry {
    /// # Errors
    ///
    /// `new` returns the debug form of the `LimitsError` from `NamespaceFacts::limits`.
    pub(crate) fn new(
        capacity: u64,
        values: &Values,
        limits: ReservationLimits,
    ) -> Result<Self, String> {
        let granted = granted(capacity, values)?;
        Ok(Self {
            geometry: DeviceGeometry {
                capacity,
                max_transfer: granted.transfer,
                block_size: SECTOR,
                queue_depth: granted.depth,
            },
            limits: Some(limits),
            facts: Some(facts_for(capacity, granted.transfer)),
        })
    }

    #[cfg(test)]
    pub(crate) fn of(disk: &impl Disk) -> Self {
        Self {
            geometry: disk.geometry(),
            limits: disk.reservation_limits(),
            facts: disk.attach_facts().cloned(),
        }
    }

    /// `attached` captures the geometry exposed by `volume`'s command table after validation.
    pub(crate) fn attached<D: Disk>(volume: &mut Volume<'_, '_, TestPlatform, D>) -> Self {
        let table = volume.table_mut();
        let valid = table.geometry();
        Self {
            geometry: DeviceGeometry {
                capacity: valid.capacity(),
                max_transfer: valid.max_transfer(),
                block_size: valid.block_size(),
                queue_depth: valid.queue_depth(),
            },
            limits: table.reservation_limits(),
            facts: table.attach_facts().cloned(),
        }
    }
}

// SAFETY: `Dry` returns `DeviceGone` for every read, write and reservation submission before accessing either
// range, so it accepts no command, holds no memory and has no completion to report. `quiesce` returns `Stopped`
// over zero accepted commands. The geometry, limits and facts are owned fields that never change.
// `Dry::submit_reservation` refuses every `Report` before completion, so the default `check_reservation_report`
// receives no report bytes.
unsafe impl Disk for Dry {
    fn geometry(&self) -> DeviceGeometry {
        self.geometry
    }

    unsafe fn submit_read(
        &mut self,
        _: CommandToken,
        _: DeviceRange,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        Err(DECLINED)
    }

    unsafe fn submit_write(
        &mut self,
        _: CommandToken,
        _: DeviceRange,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        Err(DECLINED)
    }

    fn reservation_limits(&self) -> Option<ReservationLimits> {
        self.limits
    }

    unsafe fn submit_reservation(
        &mut self,
        _: CommandToken,
        _: ReservationCommand,
        _: DmaRange,
    ) -> Result<(), SubmitRefusal> {
        Err(DECLINED)
    }

    fn pick_completions(&mut self, _: &mut CompletionSink<'_>) {}

    fn quiesce(&mut self) -> QuiesceStatus {
        QuiesceStatus::Stopped
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        self.facts.as_ref()
    }

    super::binding::dry_ring!();
}

pub(crate) struct Planner {
    pub(crate) table_depth: u16,
    pub(crate) tick: TickConfig,
    /// `budget` measures the attach budget in bytes.
    pub(crate) budget: usize,
}

/// `planned` computes the warm-attach charge using `disk`'s reports and a fresh heap arena on node 0 that holds `pools`' nonempty pools and hugepage size, with every buffer free.
///
/// # Errors
///
/// `planned` propagates the warm storage error first, prefixes arena initialization errors with `arena: `, and propagates `sourced` errors before calling `Volume::attach_charge`. An `attach_charge` error maps through `variant`, as does `AttachError::Envelope` when `EngineBudget::charge` fails.
pub(crate) fn planned(
    (planner, pools): (Planner, &ValidatedBufferConfig),
    disk: &Dry,
    (shape, layout): (&Shape, Layout),
    file: &OwnerFile,
    session: Session,
) -> Result<usize, String> {
    let storage = shape.storage(true)?;
    storage.platform.returning();
    let specs: Vec<PoolSpec> = (PoolKind::ALL.into_iter())
        .map(|kind| pools.pool(kind))
        .filter(|spec| spec.count > 0)
        .collect();
    let fresh = BufferConfig {
        hugepage: pools.hugepage(),
        nodes: NodeMask::from_nodes(&[0]).ok_or("arena: node 0")?,
        pools: &specs,
    }
    .validate()
    .map_err(|error| format!("arena config: {error:?}"))?;
    let free = unbudgeted_arena(&fresh, TestPlatform::heap(PAGE))?;
    let authority = match disk.reservation_limits() {
        Some(limits) => ServingAuthority::fixture_limits_under(limits, session),
        None => ServingAuthority::fixture_under(session),
    };
    let source = sourced(layout, file, &authority)?;
    let authority = warmed(authority, source);
    let charge = Volume::attach_charge(
        &storage,
        &free,
        disk,
        &*ScriptedClock::trusted(),
        &authority,
        planner.table_depth,
        planner.tick,
    )
    .map_err(|error| variant(&error))?;
    let mut budget = EngineBudget::new(planner.budget);
    (budget.charge(charge)).map_err(|over| variant(&AttachError::Envelope(over)))?;
    Ok(charge)
}

pub(crate) fn unbudgeted_arena(
    config: &ValidatedBufferConfig,
    platform: TestPlatform,
) -> Result<BufferArena<TestPlatform>, String> {
    BufferArena::initialize(config, platform, &mut EngineBudget::new(usize::MAX))
        .map_err(|error| format!("arena: {error:?}"))
}

/// `stopped` uses `DRY_NONCE` as a fixed-width nonce placeholder to size a dry charge.
const DRY_NONCE: u128 = 0;

/// A dry charge models the clean stop's checkpoint size as `slot_units(shape.keys)` units.
pub(crate) fn stop_units(shape: &Shape) -> Result<u32, String> {
    u32::try_from(slot_units(shape.keys)).map_err(|_| "keys: slot units".to_owned())
}

/// The checkpoint's session 0 precedes the `session_at(1, 0)` session that `charged` passes to [`planned`].
fn stopped(units: u32) -> OwnerFile {
    let named = NamedCheckpoint {
        units,
        ..NamedCheckpoint::default()
    };
    OwnerFile {
        serial: String::new(),
        session: 0,
        captured: Captured { named, entries: 0 },
        nonce: DRY_NONCE,
        format: None,
    }
}

pub(crate) fn budgeted(pools: &ValidatedBufferConfig) -> Result<(), String> {
    let [backing, bookkeeping] = pools.charges();
    if bookkeeping > ENGINE_BUDGET {
        return Err(format!(
            "the buffer pools' records take {bookkeeping} bytes, above {ENGINE_BUDGET}"
        ));
    }
    if backing > DRY_BACKING {
        return Err(format!(
            "the buffer pools take {backing} bytes, above the input check's {DRY_BACKING}"
        ));
    }
    Ok(())
}

/// Input checks must calculate the dry attach charge and hugepage count for the arena the run builds: `Cell` for `device::cell_arena`, `Stand` for `device::arena`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Arena {
    Cell,
    #[cfg(test)]
    Stand,
}

impl Arena {
    pub(crate) fn pools(self, shape: &Shape) -> Result<ValidatedBufferConfig, String> {
        match self {
            Self::Cell => shape.cell_pools(),
            #[cfg(test)]
            Self::Stand => shape.pools(),
        }
    }

    pub(crate) fn pooled(self, values: &Values) -> Option<Result<ValidatedBufferConfig, String>> {
        match self {
            Self::Cell => values.cell_pools(0),
            #[cfg(test)]
            Self::Stand => values.pools(0),
        }
    }

    pub(crate) fn of(kind: &str) -> Self {
        #[cfg(test)]
        if kind == "io2" {
            return Self::Stand;
        }
        let _ = kind;
        Self::Cell
    }
}

/// `charged` returns the bytes `Volume::attach_charge` computes for a storage of the shape's plan, a heap arena
/// of the pools `arena` selects and a [`Dry`] driver. With a warm guard, `charged` returns [`planned`]'s charge
/// for a checkpoint of [`stop_units`] units. When `shape.guard()?` yields `None`, `charged` returns the cold
/// attach charge from `Volume::attach_charge`.
///
/// # Errors
///
/// `charged` returns validation errors from the plan, pools or arena, errors from [`budgeted`], or the
/// attach error variant. `held` prefixes these errors with `REFUSED` and `: `.
pub(crate) fn charged(shape: &Shape, arena: Arena) -> Result<usize, String> {
    let values = shape.values();
    let layout = shape.admitted()?;
    let pools = arena.pools(shape)?;
    budgeted(&pools)?;
    let limits = limits().map_err(|limits| limits.code)?;
    let disk = Dry::new(shape.bytes, &values, limits)?;
    let session = session_at(1, 0);
    if shape.guard()?.is_some() {
        let planner = Planner {
            table_depth: values.table_depth,
            tick: shape.tick(),
            budget: usize::MAX,
        };
        let file = stopped(stop_units(shape)?);
        return planned((planner, &pools), &disk, (shape, layout), &file, session);
    }
    let storage = shape.storage(false)?;
    storage.platform.returning();
    let arena = unbudgeted_arena(&pools, shape.platform())?;
    arena.platform().returning();
    let authority = ServingAuthority::fixture_limits_under(limits, session);
    let charged = Volume::attach_charge(
        &storage,
        &arena,
        &disk,
        &*ScriptedClock::trusted(),
        &authority,
        values.table_depth,
        shape.tick(),
    );
    charged.map_err(|error| variant(&error))
}

/// The charge that the input check reads for `shape` and the bytes that it admits of an attach budget of `budget` bytes: the budget less a hundredth, rounded up.
fn weighed_under(shape: &Shape, budget: usize, arena: Arena) -> Result<(usize, usize), String> {
    let charge = weighed(shape, arena)?;
    let admitted = budget - budget.div_ceil(100);
    Ok((charge, admitted))
}

/// The attach that the input check charges `shape` with and its charge of `charge` bytes, in the words of a refusal.
fn charge_said(shape: &Shape, charge: usize) -> String {
    let warm = shape.guard().ok().flatten().and(stop_units(shape).ok());
    let attach = warm.map_or_else(
        || "the cold attach".to_owned(),
        |units| format!("the warm attach behind a clean stop's checkpoint of {units} units"),
    );
    format!("{attach} charges {charge} bytes")
}

/// Admission requires the charge returned by `weighed` to be at most `budget - budget.div_ceil(100)` bytes.
///
/// # Errors
///
/// Every error starts with `REFUSED`.
pub(crate) fn dry_checked(shape: &Shape, budget: usize, arena: Arena) -> Result<(), String> {
    let (charge, admitted) = weighed_under(shape, budget, arena)?;
    let Err(over) = EngineBudget::new(admitted).charge(charge) else {
        return Ok(());
    };
    let code = variant(&AttachError::Envelope(over));
    let charged = charge_said(shape, charge);
    Err(format!(
        "{REFUSED}: {code}: {charged}, and the input check admits {admitted} of the attach budget's {budget}"
    ))
}

/// Whether the input check of the measure command reads the sized plan of a run of `kind` itself, from the tape that the pinned tools print for the run's seed, where the run names no shape file. On the kind's tracked workload the sized plan charges each record that the product selects above what the check admits of the kind's attach budget, and a run that learns it behind the bind has bound its device for nothing.
pub(crate) fn sized_ahead(kind: &str) -> bool {
    kind == "ebs"
}

/// `sized_checked` applies the checks of [`dry_checked`] to `shape` at `sized` keys, the keys of the run's sized plan, which the check behind the bind reads again.
///
/// # Errors
///
/// Every error starts with `REFUSED`. A charge above the bytes admitted is refused in one line that states the charge at the sized plan, the charge at the shape's own keys, which are the workload's population, and the bytes admitted of the budget.
pub(crate) fn sized_checked(
    shape: &Shape,
    sized: u64,
    budget: usize,
    arena: Arena,
) -> Result<(), String> {
    let grown = Shape {
        keys: sized,
        ..shape.clone()
    };
    let (most, admitted) = weighed_under(&grown, budget, arena)?;
    let Err(over) = EngineBudget::new(admitted).charge(most) else {
        return Ok(());
    };
    let code = variant(&AttachError::Envelope(over));
    let least = weighed(shape, arena)?;
    Err(format!(
        "{REFUSED}: {code}: at the sized plan's {sized} keys {}, at the population's {} keys {}, and the input check admits {admitted} of the attach budget's {budget}",
        charge_said(&grown, most),
        shape.keys,
        charge_said(shape, least)
    ))
}

/// `held` applies the checks of [`dry_checked`] with an attach budget of `budget` bytes.
#[cfg(test)]
pub(crate) fn held(shape: &Shape, budget: usize, arena: Arena) -> Result<(), String> {
    let charge = EngineBudget::new(budget).charge(weighed(shape, arena)?);
    charge.map_err(|over| format!("{REFUSED}: {}", variant(&AttachError::Envelope(over))))
}

fn weighed(shape: &Shape, arena: Arena) -> Result<usize, String> {
    let read_ops = shape.values().read_ops;
    let refused = |why: String| format!("{REFUSED}: {why}");
    if let Some(gets) = shape.values().gets.filter(|&gets| read_ops < gets) {
        return Err(refused(format!(
            "read_ops {read_ops} is below the {gets} gets in flight"
        )));
    }
    if shape.values().gets.is_none() && read_ops < shape.concurrency {
        let floor = shape.concurrency;
        return Err(refused(format!(
            "read_ops {read_ops} is below rates.concurrency {floor}"
        )));
    }
    charged(shape, arena).map_err(refused)
}
