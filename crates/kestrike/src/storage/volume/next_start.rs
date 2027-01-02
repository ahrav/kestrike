//! [`Volume::admit_start`] runs a start's configuration validation and attach admission over a [`NextStart`] and
//! compares the start's load limits with the serving volume's.
//!
//! Invariants:
//!
//! - ONE-ADMISSION: `admit_start` runs the configuration validators in start order ([`StorageConfig::validate`],
//!   [`IndexConfig::validate`], [`BufferConfig::validate`]), then calls `Volume::plan`, the checks of
//!   [`Volume::attach`]. A refusal carries the error the start's own step returns.
//! - FENCER-READY: the reserving fencer requires `next.limits.reported_by(next.reservation)` to be true at its
//!   ready step. A false result makes `admit_reserving` return [`StartRefusal::Unreserved`].
//! - PLAN-KEPT: `admit_start` returns [`StartRefusal::Plan`], with the member and both values, when the start's
//!   load limits hold fewer object slots, fewer payload units, a lower entry cap or a larger clean reserve than
//!   the serving volume's, or a record chunk length different from the serving volume's.
//!   `Composed::load_limits` derives both sides.
//! - SCALE-KEPT: `admit_start` returns [`StartRefusal::Scale`], with both scales, when the start's clock scale
//!   differs from the serving storage's clock scale.
//! - READING-KEPT: where the start loads and its clock reader's wait has ended, `admit_start` returns
//!   [`StartRefusal::Clock`] with the reason `BackwardStep` when [`Recovery::retained`], the load's own judgment of a
//!   stored pair, gives it under the start's reading for the pair of the volume's highest reading (`Clock::highest`).
//!   It gives it while the reading's latest bound lies below the kept reading, and a latest bound at the kept reading
//!   ends that hold. The load refuses by the same comparison only for a pair that it judges. The kept pair stays when
//!   its member leaves, and it can be that of a row which a newer entry shadows at the load, so a start can be refused
//!   whose load would pass. How long a hold lasts is not bounded: a clock can stand, be set back again or repeat a
//!   second, and a later publication can raise the kept reading.
//! - RECORD-HELD: `admit_restart` returns [`StartRefusal::Named`] when `restart::layout_holds` refuses the record
//!   under the bound layout, and [`StartRefusal::PageCap`] when `Fencing::page_bytes` refuses the record.
//! - LOAD-ROUTED: with a warm source, `admit_start` returns [`StartRefusal::Load`] with the outcome that
//!   `warm::destinations` returns for the start's index.
//! - WARM-HELD: `admit_start` charges `next.owner_bytes` and `next.side_list_bytes` to its copy of `next.budget` in
//!   both plans. With a warm source, it returns [`StartRefusal::Load`] of `Unloadable(Memory)` when that budget
//!   holds the attach's cold plan and is short of its warm plan: that start attaches over the cold plan and
//!   refuses its load ahead of the first slot read. When the budget is short of both plans, it returns
//!   [`StartRefusal::Attach`] of `Envelope`.
//! - UNWIND-REFUSES: `admit_start` returns [`StartRefusal::Unwound`] when the driver's or the clock's code
//!   unwinds inside a check.

use super::super::capture::MembersUnread;
use super::super::config::{ConfigError, StorageConfig};
use super::super::device::{
    AttachShape, BufferConfig, BufferConfigError, Disk, Grown, HostGrant, ReservationLimits,
    ShapeRefusal, arena_admitted,
};
use super::super::init::{self, InitError};
use super::super::ledger::EngineBudget;
use super::super::mapping::Region;
use super::super::os::Platform;
use super::super::placement::PlacementConfig;
use super::super::portable::recovery::{Recovery, Withheld};
use super::super::portable::{
    ClockContract, ClockReason, ClockScale, PortableExpiry, ProviderShape, StartReading,
};
use super::super::recovery::{LoadLimits, LoadRefusal, MetadataOutcome};
use super::super::register::RegisterError;
use super::ServingClock;
use super::attach::{Lent, Volume};
use super::composed::{Composed, Counts, Driven, Pooled};
use super::config::{AttachError, TickConfig};
use super::helpers::contain;
use super::warm::Sourced;
use crate::failover::bounds::Bounds;
use crate::index::{GeometryError, IndexConfig, Ratio, ValidatedIndex};

/// A start validates these configurations and passes the attach inputs to [`Volume::attach`].
#[derive(Clone, Copy)]
pub struct NextStart<'c> {
    pub storage: StorageConfig,
    pub placement: PlacementConfig,
    pub index: Option<IndexConfig<'c>>,
    pub buffers: BufferConfig<'c>,
    pub depth: u16,
    /// What the start's host grants its owner and what is stated of its volume. A shaped start's admission
    /// holds the configurations to the shape the start asks under it, and judges the attach under the shape of
    /// `queue_depth`, the start's own driver's answer, where that driver keeps fewer commands than `depth`.
    pub grant: HostGrant,
    pub tick: TickConfig,
    pub clock: ProviderShape,
    pub serving_clock: &'c dyn ServingClock,
    pub arena_budget: EngineBudget,
    pub budget: EngineBudget,
    /// The bytes that the start's owner charges to `budget` (`Owner::charges`).
    pub owner_bytes: usize,
    /// The bytes that the start's capture policy charges to `budget` for its side list.
    pub side_list_bytes: usize,
    pub shaped: bool,
    /// [`Disk::reservation_limits`] reports `reservation`.
    pub reservation: Option<ReservationLimits>,
    pub limits: ReservationLimits,
    /// [`Disk::geometry`] reports `queue_depth`.
    pub queue_depth: u32,
    /// The start's authority serves under `bounds`.
    pub bounds: Bounds,
    /// `intervals` bounds the number of intervals per key on a coverage page; 0 counts as 1.
    pub intervals: usize,
    pub reading: StartReading,
    /// Start admission uses `counted` only when the count is whole and `units` matches the start's `next_units`.
    pub counted: Option<MemberCount>,
}

/// The slots one [`Volume::count_members`] call scans at most.
#[cfg(not(test))]
pub(crate) const MEMBER_VISITS: usize = 4096;
#[cfg(test)]
pub(crate) const MEMBER_VISITS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberCount {
    units: u64,
    stamp: Option<(u64, u64)>,
    cursor: usize,
    whole: bool,
    members: u64,
    largest: Option<(u32, Option<u64>)>,
}

impl MemberCount {
    pub(crate) fn over(units: u64) -> Self {
        Self {
            units,
            stamp: None,
            cursor: 0,
            whole: false,
            members: 0,
            largest: None,
        }
    }

    pub(crate) fn units(&self) -> u64 {
        self.units
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Counted {
    More,
    Whole { current: bool },
    Ended,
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
    /// The count of shards the index enables.
    Shards,
    /// The visible limit of the enabled shard at this position of `ValidatedIndex::enabled`.
    ShardLimit(u32),
    /// `NextStart::intervals`, with 0 counted as 1.
    Intervals,
    /// `Bounds::registrant_max`.
    Registrants,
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

    fn shards(
        serving: Option<&ValidatedIndex>,
        next: Option<&ValidatedIndex>,
        slots: usize,
    ) -> Option<Self> {
        let count = |index: Option<&ValidatedIndex>| index.map_or(0, |index| index.enabled().len());
        let visible = |index: Option<&ValidatedIndex>, position: usize| {
            let index = index?;
            let enabled = index.enabled().get(position)?;
            index.shard(enabled.shard).map(|shard| shard.visible as u64)
        };
        let counts = (count(serving), count(next));
        // Each enabled shard can hold the entire pool when its visible limit is at least `slots`.
        let holds_pool =
            |position| visible(next, position).is_some_and(|next| next >= slots as u64);
        if counts.1 > 0 && (0..counts.1).all(holds_pool) {
            return None;
        }
        if counts.0 != counts.1 {
            return Some(Self {
                member: PlanMember::Shards,
                serving: counts.0 as u64,
                next: counts.1 as u64,
            });
        }
        (0..counts.0).find_map(|position| {
            let (serving, next) = (visible(serving, position)?, visible(next, position)?);
            (next < serving).then_some(Self {
                member: PlanMember::ShardLimit(position as u32),
                serving,
                next,
            })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordShort {
    pub members: u64,
    pub largest_units: u64,
    pub largest_bytes: Option<u64>,
    /// The units of the largest record the start's caps admit.
    pub next_units: u64,
    /// The start's payload cap in bytes.
    pub next_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainMember {
    /// `IndexConfig::load`.
    Load,
    /// `IndexConfig::overflow`.
    Overflow,
    /// `IndexConfig::depth`, over a denominator of 1.
    Depth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainShort {
    pub member: ChainMember,
    pub serving: Ratio,
    pub next: Ratio,
}

impl ChainShort {
    fn between(serving: Option<&ValidatedIndex>, next: Option<&ValidatedIndex>) -> Option<Self> {
        let (serving, next) = (serving?, next?);
        let above = |left: Ratio, right: Ratio| {
            let cross = |a: Ratio, b: Ratio| (a.numerator as u128) * (b.denominator as u128);
            cross(left, right) > cross(right, left)
        };
        let depth = |index: &ValidatedIndex| Ratio {
            numerator: index.depth(),
            denominator: 1,
        };
        let short = |member, serving, next, holds: bool| {
            (!holds).then_some(Self {
                member,
                serving,
                next,
            })
        };
        let load = (serving.load(), next.load());
        let overflow = (serving.overflow(), next.overflow());
        let depth = (depth(serving), depth(next));
        short(ChainMember::Load, load.0, load.1, !above(load.1, load.0))
            .or_else(|| {
                let holds = !above(overflow.0, overflow.1);
                short(ChainMember::Overflow, overflow.0, overflow.1, holds)
            })
            .or_else(|| {
                let holds = depth.1.numerator >= depth.0.numerator;
                short(ChainMember::Depth, depth.0, depth.1, holds)
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefusal {
    Config(ConfigError),
    Index(GeometryError),
    Init(InitError),
    Buffers(BufferConfigError),
    Shape(ShapeRefusal),
    Attach(AttachError),
    Plan(PlanShort),
    Chain(ChainShort),
    /// `PastCap` reports that `suffix::past_cap` holds for the start's slot count under the bound layout's entry
    /// cap.
    PastCap {
        slots: u64,
        entry_cap: u64,
    },
    Scale {
        serving: ClockScale,
        next: ClockScale,
    },
    Clock {
        reason: Option<ClockReason>,
        width_ns: u64,
        bound_ns: u64,
        waits: bool,
    },
    Record(RecordShort),
    Uncounted {
        next_units: u64,
    },
    /// `Named` reports that `restart::layout_holds` rejected the restart record under the bound layout.
    Named,
    /// `PageCap` reports that `Fencing::page_bytes` rejected the restart record.
    PageCap,
    /// `record` and `serving` differ in page count (first tuple element) or page cap in bytes (second tuple element).
    Pages {
        serving: (u16, u64),
        record: (u16, u64),
    },
    /// `Unreserved` reports that `ReservationLimits::reported_by` rejected `driver`, the limits the start's driver
    /// reports, under `fencer`.
    Unreserved {
        driver: Option<ReservationLimits>,
        fencer: ReservationLimits,
    },
    Reserved {
        driver: ReservationLimits,
    },
    Window(u64),
    SequenceArena,
    /// `Load` carries the error `warm::destinations` returns for the start's index.
    Load(MetadataOutcome),
    /// This owner's volume can hold shared tail pages at its end, and the engine budget of the start has no room for
    /// the tables that read them.
    SharedPages {
        lacks_bytes: u64,
    },
    Register(RegisterError),
    Grown(Grown),
    Unsized,
    /// The start admission ends at the attach stage when the volume's command table reaches its proven stop.
    Stopped,
    /// The driver's or the clock's code unwound inside a check.
    Unwound,
    /// The reader of the configuration file that the host's next start loads refused the file, or holds no judgment
    /// of it.
    File,
    Replay,
}

impl StartRefusal {
    pub fn stage(&self) -> &'static str {
        match self {
            Self::Config(_) | Self::Index(_) | Self::Buffers(_) => "validate",
            Self::Init(_) => "initialize",
            Self::Register(_) => "register",
            Self::Grown(_) => "geometry",
            Self::Shape(_) | Self::Attach(_) | Self::Unsized | Self::Stopped | Self::Unwound => {
                "attach"
            }
            Self::Plan(_)
            | Self::Chain(_)
            | Self::PastCap { .. }
            | Self::Scale { .. }
            | Self::Window(_) => "plan",
            Self::Record(_) | Self::Uncounted { .. } => "record",
            Self::Named | Self::PageCap | Self::Pages { .. } => "shard-record",
            Self::Unreserved { .. } | Self::Reserved { .. } => "ready",
            Self::SequenceArena => "capture",
            Self::Load(_) | Self::SharedPages { .. } | Self::Clock { .. } => "load",
            Self::File => "configuration",
            Self::Replay => "replay",
        }
    }
}

impl<'s, 'a, P: Platform, D: Disk> Volume<'s, 'a, P, D> {
    /// # Errors
    ///
    /// `admit_reserving` returns `Unreserved` when `next.limits.reported_by(next.reservation)` is false, then `Plan`
    /// of `PlanMember::Registrants` when the registrant bound of `next.bounds` is below the serving authority's.
    pub(crate) fn admit_reserving(&self, next: &NextStart<'_>) -> Result<(), StartRefusal> {
        if !next.limits.reported_by(next.reservation) {
            return Err(StartRefusal::Unreserved {
                driver: next.reservation,
                fencer: next.limits,
            });
        }
        let bound = |bounds: &Bounds| u64::from(bounds.registrant_max());
        let (serving, lower) = (bound(&self.authority.bounds), bound(&next.bounds));
        if lower < serving {
            return Err(StartRefusal::Plan(PlanShort {
                member: PlanMember::Registrants,
                serving,
                next: lower,
            }));
        }
        Ok(())
    }

    pub(crate) fn granted_queue(&self) -> u32 {
        self.table.geometry().queue_depth()
    }

    pub(crate) fn admit_restart(
        &self,
        next: &NextStart<'_>,
        record: &crate::failover::records::ShardRecord,
        covered: bool,
    ) -> Result<(), StartRefusal> {
        let layout = self.authority.bound_layout();
        let held = layout
            .as_ref()
            .is_none_or(|layout| crate::failover::restart::layout_holds(record, layout));
        if !held {
            return Err(StartRefusal::Named);
        }
        if super::super::cache::coverage::Fencing::page_bytes(record).is_err() {
            return Err(StartRefusal::PageCap);
        }
        let source = match (record.checkpoint, layout.as_ref()) {
            (Some(_), Some(_)) if !covered => return Err(StartRefusal::Unsized),
            (Some(named), Some(layout)) => Some(Sourced {
                layout,
                named,
                cut: record.cut,
                ancestry: record.ancestry.as_slice(),
            }),
            _ => None,
        };
        match (source, layout.is_some()) {
            (None, true) => self.admit_loading(next, None, true),
            _ => self.admit_start(next, source),
        }
    }

    /// `admit_start` checks `next` in start order: storage, index, buffers, then attach admission.
    ///
    /// # Errors
    ///
    /// The first refusing step: `Config`, `Index`, `Init` for the storage, `Buffers`, `Init` for the arena, then
    /// `Attach` with the first failing check
    /// of [`Volume::attach`] from `MissingKind` on, then `Plan` (PLAN-KEPT), `Scale` (SCALE-KEPT) and `Record`.
    /// `Load` of `Unloadable(Memory)` stands directly behind `Attach`: the budget holds the attach's cold plan and not
    /// its warm one, so the start would refuse its load ahead of the first slot read.
    /// `Stopped` when the command table reaches its stop. `Unwound` when the driver's or the clock's code unwinds
    /// inside a check.
    pub(crate) fn admit_start(
        &self,
        next: &NextStart<'_>,
        source: Option<Sourced<'_>>,
    ) -> Result<(), StartRefusal> {
        self.admit_loading(next, source, source.is_some())
    }

    fn admit_loading(
        &self,
        next: &NextStart<'_>,
        source: Option<Sourced<'_>>,
        loads: bool,
    ) -> Result<(), StartRefusal> {
        let config = next.storage.validate().map_err(StartRefusal::Config)?;
        let index = (next.index)
            .map(|index| index.validate(&config))
            .transpose()
            .map_err(StartRefusal::Index)?;
        init::admitted(
            &config,
            index.as_ref(),
            &next.placement,
            &self.storage.platform,
        )
        .map_err(StartRefusal::Init)?;
        let overflow = InitError::ControlLayoutOverflow {
            region: Region::Root,
        };
        let composed =
            Composed::planned(&config, index.as_ref()).ok_or(StartRefusal::Init(overflow))?;
        let buffers = next.buffers.validate().map_err(StartRefusal::Buffers)?;
        arena_admitted(&buffers, self.arena.platform(), &next.arena_budget)
            .map_err(StartRefusal::Init)?;
        let disk = self.table.reached().ok_or(StartRefusal::Stopped)?;
        let authority = &self.authority;
        let lent = Lent {
            warm: source,
            clock_bytes: size_of_val(next.serving_clock),
            label: authority.label,
            of_session: true,
            bounds: &next.bounds,
            machine_bounds: true,
        };
        let pooled = Pooled::planned(&buffers);
        let driven = contain(|| Driven::planned(disk, next.queue_depth, next.reservation))
            .map_err(|_| StartRefusal::Unwound)?;
        // A shaped start attaches with the shape its gate returns: the one it asked, or the lower one of its own
        // driver's queue. The attach's checks below run over that shape's depth and read share.
        let (composed, depth, tick) = match next.shaped {
            true => {
                AttachShape::admit_kind(driven.facts).map_err(StartRefusal::Shape)?;
                let held = composed.shape_held(&pooled);
                let kind = driven.facts.map(|facts| facts.kind);
                let granted = (driven.geometry, driven.reservation);
                let kept =
                    AttachShape::admit_derived(&held, granted, kind, next.depth, &next.grant)
                        .map_err(StartRefusal::Shape)?;
                let counts = Counts::planned(&kept.shape);
                let tick = match counts.depth() < next.depth {
                    true => next.tick.held_to(counts.depth()),
                    false => next.tick,
                };
                (composed.counted(&counts), counts.depth(), tick)
            }
            false => (composed, next.depth, next.tick),
        };
        let mut budget = next.budget;
        let shares = next.owner_bytes.saturating_add(next.side_list_bytes);
        let shares = budget.charge(shares);
        let planned = Self::plan(
            &composed,
            &pooled,
            &driven,
            next.clock,
            &lent,
            depth,
            tick,
            (&budget, 0),
        )
        .and_then(|plan| shares.map(|()| plan).map_err(AttachError::Envelope));
        match planned {
            Ok(plan) if plan.unfit() => {
                let memory = MetadataOutcome::Unloadable(LoadRefusal::Memory);
                return Err(StartRefusal::Load(memory));
            }
            Ok(_) => {}
            Err(refused) => return Err(StartRefusal::Attach(refused)),
        }
        if loads {
            super::warm::destinations(composed.index).map_err(StartRefusal::Load)?;
        }
        if let Some(lacks_bytes) = next.storage.volume.tails_short
            && loads
            && self.storage.pool().tail_units().can_hold_rows()
        {
            return Err(StartRefusal::SharedPages { lacks_bytes });
        }
        let bound = authority.bound_layout().map(|layout| layout.entries);
        let entries = source.map_or(bound.unwrap_or(0), |source| source.layout.entries);
        let serving = Composed::of(self.storage);
        let limits = serving.load_limits(bound.unwrap_or(0));
        if let Some(short) = PlanShort::between(&limits, &composed.load_limits(entries)) {
            return Err(StartRefusal::Plan(short));
        }
        if let Some(cap) = bound.map(u64::from) {
            let past = |slots| super::super::recovery::suffix::past_cap(true, (0, slots), cap);
            if past(composed.slot_count) && !past(serving.slot_count) {
                return Err(StartRefusal::PastCap {
                    slots: composed.slot_count as u64,
                    entry_cap: cap,
                });
            }
        }
        if let Some(short) = PlanShort::shards(serving.index, composed.index, serving.slot_count) {
            return Err(StartRefusal::Plan(short));
        }
        if let Some(short) = ChainShort::between(serving.index, composed.index) {
            return Err(StartRefusal::Chain(short));
        }
        if serving.clock.scale != composed.clock.scale {
            return Err(StartRefusal::Scale {
                serving: serving.clock.scale,
                next: composed.clock.scale,
            });
        }
        let next_units = composed.largest.units(0);
        if !super::warm::fits_largest(self.max_units, next_units) {
            let counted = next
                .counted
                .filter(|count| count.whole && count.units == next_units);
            let Some(count) = counted else {
                return Err(StartRefusal::Uncounted { next_units });
            };
            if let Some((units, bytes)) = count.largest {
                return Err(StartRefusal::Record(RecordShort {
                    members: count.members,
                    largest_units: u64::from(units),
                    largest_bytes: bytes,
                    next_units,
                    next_bytes: (config.metadata_cap() as u64)
                        .saturating_add(config.body_cap() as u64),
                }));
            }
        }
        match loads {
            true => clock_admits(&composed.clock, &next.reading, self.clock.highest),
            false => Ok(()),
        }
    }

    /// Raises the volume's highest reading to the one that `pair` came from, where that is higher. The caller's
    /// publication has just been admitted under `pair`: a slot that is bound and not published gives the next load no row.
    #[inline(always)]
    pub(crate) fn pair_published(&mut self, pair: PortableExpiry) {
        self.clock.highest = self.clock.highest.higher(pair);
    }

    pub(crate) fn count_members(&self, count: &mut MemberCount) -> Counted {
        let (bound, record) = (count.units, self.storage.record);
        let max = match count.whole {
            true => 0,
            false => MEMBER_VISITS,
        };
        let (mut members, mut largest) = (0_u64, count.largest);
        let visited = self
            .storage
            .visit_members(count.cursor, max, |locator, tail| {
                let units = locator.len_units();
                if super::warm::fits_largest(units, bound) {
                    return;
                }
                members += 1;
                if largest.is_none_or(|(held, _)| units > held) {
                    let len = super::super::layout::record_len(units, tail);
                    largest = Some((units, record.payload_of(len)));
                }
            });
        let visited = match visited {
            Ok(visited) => visited,
            Err(MembersUnread::Busy) => return Counted::More,
            Err(MembersUnread::Ended) => return Counted::Ended,
        };
        let stamp = *count.stamp.get_or_insert(visited.stamp);
        count.members = count.members.saturating_add(members);
        (count.largest, count.cursor) = (largest, visited.end);
        count.whole = visited.end >= visited.slots;
        match count.whole {
            true => Counted::Whole {
                current: stamp == visited.stamp,
            },
            false => Counted::More,
        }
    }
}

fn clock_admits(
    next: &ClockContract,
    read: &StartReading,
    highest: PortableExpiry,
) -> Result<(), StartRefusal> {
    let reading = read.reading;
    let recovery = Recovery::new(&next.encode(), next, &reading, read.sample);
    let verdict = match recovery.retained((highest.deadline_ns, highest.lifetime_ms)) {
        Err(Withheld::BackwardStep) if !read.waits => Err(Withheld::BackwardStep),
        _ => recovery.verdict(),
    };
    let reason = match verdict {
        Ok(()) if !read.waits => return Ok(()),
        Ok(()) => None,
        Err(withheld) => ClockReason::of(withheld, &reading),
    };
    Err(StartRefusal::Clock {
        reason,
        width_ns: reading.latest.saturating_sub(reading.earliest),
        bound_ns: next.max_uncertainty_ns,
        waits: read.waits,
    })
}
