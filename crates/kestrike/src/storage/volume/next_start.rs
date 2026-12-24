//! [`Volume::admit_start`] runs a start's configuration validation and attach admission over a [`NextStart`] and
//! compares the start's load limits with the serving volume's.
//!
//! Invariants:
//!
//! - ONE-ADMISSION: `admit_start` runs the configuration validators in start order ([`StorageConfig::validate`],
//!   [`IndexConfig::validate`], [`BufferConfig::validate`]), then calls `Volume::plan`, the checks of
//!   [`Volume::attach`]. A refusal carries the error the start's own step returns.
//! - READ-ONLY: `admit_start` borrows the volume shared. It reads the driver's `geometry`, `attach_facts` and
//!   `reservation_limits`, the clock's `scale`, and the serving authority's bounds, label and clock size. It
//!   allocates the index geometry that `IndexConfig::validate` returns and frees it at return. Each charge lands
//!   on a copy of `next.budget`.
//! - PLAN-KEPT: `admit_start` returns [`StartRefusal::Plan`], with the member and both values, when the start's
//!   load limits hold fewer object slots, fewer payload units, a lower entry cap or a larger clean reserve than
//!   the serving volume's, or a record chunk length different from the serving volume's.
//!   `Composed::load_limits` derives both sides.
//! - SCALE-KEPT: `admit_start` returns [`StartRefusal::Scale`], with both scales, when the start's clock scale
//!   differs from the serving storage's clock scale.
//! - UNWIND-REFUSES: `admit_start` returns [`StartRefusal::Unwound`] when the driver's or the clock's code
//!   unwinds inside a check.

use super::super::config::{ConfigError, StorageConfig};
use super::super::device::{BufferConfig, BufferConfigError, Disk};
use super::super::ledger::EngineBudget;
use super::super::os::Platform;
use super::super::portable::{ClockScale, PhysicalClock};
use super::super::recovery::LoadLimits;
use super::attach::{Lent, Volume};
use super::composed::{Composed, Pooled};
use super::config::{AttachError, TickConfig};
use super::helpers::contain;
use super::warm::Sourced;
use crate::index::{GeometryError, IndexConfig};

/// A start validates these configurations and passes the attach inputs to [`Volume::attach`].
#[derive(Clone, Copy)]
pub struct NextStart<'c> {
    pub storage: StorageConfig,
    pub index: Option<IndexConfig<'c>>,
    pub buffers: BufferConfig<'c>,
    pub depth: u16,
    pub tick: TickConfig,
    pub clock: &'c dyn PhysicalClock,
    pub budget: EngineBudget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanMember {
    /// `VolumeConfig::slot_count`.
    Slots,
    /// The volume's units less `VolumeConfig::metadata_units`.
    PayloadUnits,
    /// The records layout's entry cap.
    Entries,
    /// `VolumeConfig::reserve_units`.
    Reserve,
    /// `RecordConfig::chunk_len`.
    ChunkLen,
}

/// `serving` and `next` give the values of `member` for the serving volume's storage and the proposed start,
/// respectively.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlanShort {
    pub member: PlanMember,
    pub serving: u64,
    pub next: u64,
}

impl PlanShort {
    fn between(serving: &LoadLimits, next: &LoadLimits) -> Option<Self> {
        let payload = |limits: &LoadLimits| limits.payload_end.saturating_sub(limits.payload_start);
        let short = |member, serving: u64, next: u64, holds: bool| {
            (!holds).then_some(Self {
                member,
                serving,
                next,
            })
        };
        let (slots, entries) = (
            (serving.slot_count as u64, next.slot_count as u64),
            (serving.n_max as u64, next.n_max as u64),
        );
        let (units, reserve) = (
            (payload(serving), payload(next)),
            (serving.reserve_units, next.reserve_units),
        );
        let chunk = (
            serving.record_chunk_len as u64,
            next.record_chunk_len as u64,
        );
        short(PlanMember::Slots, slots.0, slots.1, slots.1 >= slots.0)
            .or_else(|| {
                short(
                    PlanMember::PayloadUnits,
                    units.0,
                    units.1,
                    units.1 >= units.0,
                )
            })
            .or_else(|| {
                short(
                    PlanMember::Entries,
                    entries.0,
                    entries.1,
                    entries.1 >= entries.0,
                )
            })
            .or_else(|| {
                short(
                    PlanMember::Reserve,
                    reserve.0,
                    reserve.1,
                    reserve.1 <= reserve.0,
                )
            })
            .or_else(|| short(PlanMember::ChunkLen, chunk.0, chunk.1, chunk.1 == chunk.0))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordShort {
    /// The units of the largest record the serving volume's caps admit.
    pub serving_units: u64,
    /// The units of the largest record the start's caps admit.
    pub next_units: u64,
    /// The serving volume's payload cap in bytes.
    pub serving_bytes: u64,
    /// The start's payload cap in bytes.
    pub next_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefusal {
    Config(ConfigError),
    Index(GeometryError),
    /// The index's fill records sum above `usize::MAX`, which storage initialization refuses.
    Fills,
    Buffers(BufferConfigError),
    Attach(AttachError),
    Plan(PlanShort),
    Scale {
        serving: ClockScale,
        next: ClockScale,
    },
    Record(RecordShort),
    /// Warm-read admission requires a coverage size.
    Unsized,
    /// The start admission ends at the attach stage when the volume's command table reaches its proven stop.
    Stopped,
    /// The driver's or the clock's code unwound inside a check.
    Unwound,
}

impl StartRefusal {
    pub fn stage(&self) -> &'static str {
        match self {
            Self::Config(_) | Self::Index(_) | Self::Fills | Self::Buffers(_) => "validate",
            Self::Attach(_) | Self::Unsized | Self::Stopped | Self::Unwound => "attach",
            Self::Plan(_) | Self::Scale { .. } => "plan",
            Self::Record(_) => "record",
        }
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// # Errors
    ///
    /// `admit_restart` returns `Unsized` when `record` names a checkpoint, the authority has a bound layout, and
    /// `coverage_bytes` is `None`. Otherwise, [`admit_start`](Self::admit_start) determines the result.
    pub(crate) fn admit_restart(
        &self,
        next: &NextStart<'_>,
        record: &crate::failover::records::ShardRecord,
        coverage_bytes: Option<usize>,
    ) -> Result<(), StartRefusal> {
        let layout = self.authority.bound_layout();
        let source = match (record.checkpoint, layout.as_ref()) {
            (Some(named), Some(layout)) => Some(Sourced {
                layout,
                named,
                cut: record.cut,
                ancestry: record.ancestry.as_slice(),
                coverage_bytes: coverage_bytes.ok_or(StartRefusal::Unsized)?,
            }),
            _ => None,
        };
        self.admit_start(next, source)
    }

    /// `admit_start` checks `next` in start order: storage, index, buffers, then attach admission.
    ///
    /// # Errors
    ///
    /// The first refusing step: `Config`, `Index`, `Fills`, `Buffers`, then `Attach` with the first failing check
    /// of [`Volume::attach`] from `MissingKind` on, then `Plan` (PLAN-KEPT), `Scale` (SCALE-KEPT) and `Record`.
    /// `Stopped` when the command table reaches its stop. `Unwound` when the driver's or the clock's code unwinds
    /// inside a check.
    pub(crate) fn admit_start(
        &self,
        next: &NextStart<'_>,
        source: Option<Sourced<'_>>,
    ) -> Result<(), StartRefusal> {
        let config = next.storage.validate().map_err(StartRefusal::Config)?;
        let index = (next.index)
            .map(|index| index.validate(&config))
            .transpose()
            .map_err(StartRefusal::Index)?;
        let composed = Composed::planned(&config, index.as_ref()).ok_or(StartRefusal::Fills)?;
        let buffers = next.buffers.validate().map_err(StartRefusal::Buffers)?;
        let disk = self.table.reached().ok_or(StartRefusal::Stopped)?;
        let authority = &self.authority;
        let lent = Lent {
            warm: source,
            clock_bytes: size_of_val(&*authority.clock),
            label: authority.label,
            of_session: true,
            bounds: &authority.bounds,
            machine_bounds: true,
        };
        let planned = contain(|| {
            Self::plan(
                &composed,
                &Pooled::planned(&buffers),
                disk,
                next.clock,
                &lent,
                next.depth,
                next.tick,
                &next.budget,
            )
        });
        match planned {
            Ok(Ok(_)) => {}
            Ok(Err(refused)) => return Err(StartRefusal::Attach(refused)),
            Err(_) => return Err(StartRefusal::Unwound),
        }
        let bound = authority.bound_layout().map_or(0, |layout| layout.entries);
        let entries = source.map_or(bound, |source| source.layout.entries);
        let serving = Composed::of(self.storage);
        let limits = serving.load_limits(bound);
        if let Some(short) = PlanShort::between(&limits, &composed.load_limits(entries)) {
            return Err(StartRefusal::Plan(short));
        }
        if serving.clock_scale != composed.clock_scale {
            return Err(StartRefusal::Scale {
                serving: serving.clock_scale,
                next: composed.clock_scale,
            });
        }
        // `max_units` bounds the largest record the next start must accommodate.
        let next_units = composed.largest.units(0);
        match super::warm::fits_largest(self.max_units, next_units) {
            true => Ok(()),
            false => Err(StartRefusal::Record(RecordShort {
                serving_units: u64::from(self.max_units),
                next_units,
                serving_bytes: self.storage.payload_cap() as u64,
                next_bytes: (config.metadata_cap() as u64).saturating_add(config.body_cap() as u64),
            })),
        }
    }
}
