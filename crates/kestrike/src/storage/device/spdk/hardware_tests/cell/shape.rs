//! A shape record configures a measured run's plan, buffer pools and attach. The input check reads it from the file
//! `KESTRIKE_CELL_SHAPE` names and validates the record using the product's attach checks and a driver that
//! refuses each command, ahead of the bind.
//!
//! The build's attach checks, including its read-ahead limit, determine which shape records the input check accepts.

use serde_json::{Value, json};

use super::super::TICK;
use super::device::{limits, requested};
use super::json::{self, Field};
use super::owner::{BUFFER_BYTES, ENGINE_BUDGET, Shape, variant};
use super::tools::sha256_of;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::facts_for;
use crate::storage::{
    AttachFacts, CommandToken, CompletionSink, DeviceGeometry, DeviceRange, Disk, DmaRange,
    QuiesceStatus, RefusalReason, ReservationLimits, ServingAuthority, SubmitRefusal, Volume,
};

pub(crate) const VARIABLE: &str = "KESTRIKE_CELL_SHAPE";
/// A refusal of a record's values starts with this word.
pub(crate) const REFUSED: &str = "shape-record";
pub(crate) const TABLE_DEPTH: u16 = 8;
const READ_COMMANDS: u32 = 4;
const READ_AHEAD: u8 = 0;
const METADATA_COMMANDS: u32 = 1;
const SECTOR: u32 = 512;
const PAGE: usize = 4096;
const DECLINED: SubmitRefusal = SubmitRefusal {
    reason: RefusalReason::DeviceGone,
    code: None,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Values {
    /// The plan's read operations live at once.
    pub(crate) read_ops: u32,
    pub(crate) read_commands: u32,
    pub(crate) read_ahead: u8,
    /// The buffer length of the read, receive and maintenance pools.
    pub(crate) buffer_bytes: u32,
    /// The command table's depth at each attach.
    pub(crate) table_depth: u16,
    /// The plan's metadata commands, and the maintenance pool's count.
    pub(crate) metadata_commands: u32,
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
        }
    }

    /// Each read operation holds one read-pool buffer per command, up to `1 + read_ahead` buffers. The pool holds
    /// that many for every operation at once.
    pub(crate) fn read_buffers(&self) -> Option<u32> {
        let held = (self.read_ops).checked_mul(1 + u32::from(self.read_ahead))?;
        held.max(4).checked_add(4)
    }
}

/// `sha256` is the digest of the record file's bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Record {
    sha256: String,
    values: Values,
}

fn whole<T>(field: &Field<'_>, high: T) -> Result<T, String>
where
    T: TryFrom<u64>,
    u64: From<T>,
{
    let read = field.integer(0, u64::from(high))?;
    T::try_from(read).map_err(|_| field.refuse("is outside its type"))
}

impl Record {
    /// `parse` reads one JSON object with exactly the six members, each a digits-only whole number of its type.
    ///
    /// # Errors
    ///
    /// `parse` prefixes each error with `VARIABLE` and `: `. It refuses text that is no JSON object, a repeated,
    /// unknown or missing member, or a value that violates its member's digits-only format or numeric range.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, String> {
        let read = || {
            let root = json::parse(bytes)?;
            let [
                read_ops,
                read_commands,
                read_ahead,
                buffer_bytes,
                table_depth,
                metadata_commands,
            ] = Field::root(&root).members([
                "read_ops",
                "read_commands",
                "read_ahead",
                "buffer_bytes",
                "table_depth",
                "metadata_commands",
            ])?;
            Ok(Values {
                read_ops: whole(&read_ops, u32::MAX)?,
                read_commands: whole(&read_commands, u32::MAX)?,
                read_ahead: whole(&read_ahead, u8::MAX)?,
                buffer_bytes: whole(&buffer_bytes, u32::MAX)?,
                table_depth: whole(&table_depth, u16::MAX)?,
                metadata_commands: whole(&metadata_commands, u32::MAX)?,
            })
        };
        let values = read().map_err(|error: String| format!("{VARIABLE}: {error}"))?;
        Ok(Self {
            sha256: sha256_of(bytes),
            values,
        })
    }

    pub(crate) fn values(&self) -> Values {
        self.values
    }

    pub(crate) fn json(&self) -> Value {
        let values = &self.values;
        json!({
            "sha256": self.sha256,
            "read_ops": values.read_ops,
            "read_commands": values.read_commands,
            "read_ahead": values.read_ahead,
            "buffer_bytes": values.buffer_bytes,
            "table_depth": values.table_depth,
            "metadata_commands": values.metadata_commands,
        })
    }
}

/// `Dry` states the device rig's geometry, reservation limits and attach facts for a volume of `capacity` bytes and
/// refuses every submission, so `quiesce` always returns `QuiesceStatus::Stopped`.
pub(crate) struct Dry {
    geometry: DeviceGeometry,
    limits: ReservationLimits,
    facts: AttachFacts,
}

impl Dry {
    pub(crate) fn new(capacity: u64, values: &Values, limits: ReservationLimits) -> Self {
        Self {
            geometry: DeviceGeometry {
                capacity,
                max_transfer: values.buffer_bytes,
                block_size: SECTOR,
                queue_depth: requested(values.table_depth).queue_depth,
            },
            limits,
            facts: facts_for(capacity, values.buffer_bytes),
        }
    }
}

// SAFETY: Every submit returns a constant refusal and reads neither range, so `Dry` accepts no command, holds no
// memory and has no completion to report. `quiesce` returns `Stopped` over zero accepted commands, and each submit
// refuses `DeviceGone`. The geometry, limits and facts are owned fields that never change. `dry_checked` lends
// `Dry` to `attach_charge` alone, which submits nothing, so the default reservation submit and report check stay
// uncalled.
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
        Some(self.limits)
    }

    fn pick_completions(&mut self, _: &mut CompletionSink<'_>) {}

    fn quiesce(&mut self) -> QuiesceStatus {
        QuiesceStatus::Stopped
    }

    fn attach_facts(&self) -> Option<&AttachFacts> {
        Some(&self.facts)
    }
}

/// Admission requires `read_ops >= shape.concurrency` and a pass of the product's attach checks. The attach check
/// uses the shape's storage and heap arena, `values.table_depth`, `TICK`, and the limits shared by `Dry` and
/// `ServingAuthority`. `dry_checked` checks pool bookkeeping and the attach charge separately against
/// `ENGINE_BUDGET` and drops the storage and arena before returning.
///
/// # Errors
///
/// Every error starts with `REFUSED`. When `read_ops < shape.concurrency`, the error includes both values. For
/// plan and arena refusals, `dry_checked` appends the error text to the prefix. For attach refusals, it appends
/// the error variant, and `Envelope` for a charge above `ENGINE_BUDGET`.
pub(crate) fn dry_checked(shape: &Shape) -> Result<(), String> {
    let values = shape.values();
    if values.read_ops < shape.concurrency {
        return Err(format!(
            "{REFUSED}: read_ops {} is below rates.concurrency {}",
            values.read_ops, shape.concurrency
        ));
    }
    let refused = |why: String| format!("{REFUSED}: {why}");
    shape.admitted().map_err(refused)?;
    let [_, bookkeeping] = shape.pools().map_err(refused)?.charges();
    if bookkeeping > ENGINE_BUDGET {
        return Err(refused(format!(
            "the buffer pools' records take {bookkeeping} bytes, above {ENGINE_BUDGET}"
        )));
    }
    let storage = shape.storage(false).map_err(refused)?;
    let arena = shape.try_arena(TestPlatform::heap(PAGE)).map_err(refused)?;
    let limits = limits().map_err(|limits| refused(limits.code))?;
    let disk = Dry::new(shape.bytes, &values, limits);
    let authority = ServingAuthority::fixture_limits(limits);
    let charged = Volume::attach_charge(
        &storage,
        &arena,
        &disk,
        &*ScriptedClock::trusted(),
        &authority,
        values.table_depth,
        TICK,
    );
    match charged {
        Ok(charge) if charge > ENGINE_BUDGET => Err(refused("Envelope".to_owned())),
        Ok(_) => Ok(()),
        Err(error) => Err(refused(variant(&error))),
    }
}
