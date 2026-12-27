//! Attach checks read storage values from [`Composed`], arena values from [`Pooled`] and driver values from
//! [`Driven`].
//!
//! Invariants:
//!
//! - ONE-ADMISSION: [`Volume::attach`](super::Volume::attach) and
//!   [`Volume::admit_start`](super::Volume::admit_start) call `Volume::plan`, which reads a [`Composed`] and a
//!   [`Pooled`]. An attach builds both from its storage and its arena ([`Composed::of`], [`Pooled::of`]). A start
//!   builds both from its validated configurations ([`Composed::planned`], [`Pooled::planned`]).
//! - SAME-VALUES: `Composed::planned` returns the values `Composed::of` reads from the storage that the same
//!   validated configuration initializes. `Pooled::planned` returns the values `Pooled::of` reads from the arena
//!   that the same buffer configuration initializes, while every buffer of that arena is free.
//! - READ-ONLY: each constructor reads its inputs through shared borrows, and `Pooled::of` reads each pool's
//!   counters once.

use super::super::config::ValidatedConfig;
use super::super::device::{
    AttachFacts, BufferArena, DeviceGeometry, Disk, PoolKind, ReservationLimits,
    ValidatedBufferConfig,
};
use super::super::layout::ObjectGeometry;
use super::super::os::Platform;
use super::super::owner::Storage;
use super::super::portable::ClockContract;
use super::super::record::ValidRecordConfig;
use super::super::recovery::LoadLimits;
use super::config::VolumeGeometry;
use super::helpers::RecoveryLimits;
use crate::index::ValidatedIndex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Composed<'v> {
    pub(super) geometry: VolumeGeometry,
    pub(super) slot_count: usize,
    pub(super) reserve_units: u64,
    pub(super) read_ops: u32,
    pub(super) read_commands: u32,
    pub(super) read_ahead: u8,
    pub(super) metadata_commands: u32,
    pub(super) metadata_retries: u32,
    pub(super) write_join: u32,
    pub(super) recovery: RecoveryLimits,
    pub(super) clock: ClockContract,
    pub(super) record: ValidRecordConfig,
    pub(super) largest: ObjectGeometry,
    /// Fill records over every index shard, `sum(F[s])`.
    pub(super) fill_records: usize,
    pub(super) index: Option<&'v ValidatedIndex>,
}

impl<'v> Composed<'v> {
    pub(crate) fn of<P: Platform>(storage: &'v Storage<P>) -> Self {
        let descriptor = storage.pool().descriptor();
        Self {
            geometry: descriptor.geometry,
            slot_count: descriptor.slot_count,
            reserve_units: storage
                .live_pool()
                .map_or(0, |pool| pool.image.reserve_units),
            read_ops: storage.read_ops,
            read_commands: storage.read_commands,
            read_ahead: storage.read_ahead,
            metadata_commands: storage.metadata_commands,
            metadata_retries: storage.metadata_retries,
            write_join: storage.write_join,
            recovery: storage.recovery,
            clock: storage.clock,
            record: storage.record,
            largest: storage.pool.image.largest,
            fill_records: storage.fill_records,
            index: storage.index().map(|index| &index.geometry),
        }
    }

    /// `planned` returns the values of a storage initialized from `config` and `index` (SAME-VALUES). It returns
    /// `None` when the index's fill records sum above `usize::MAX`, a sum that storage initialization refuses.
    pub(crate) fn planned(
        config: &ValidatedConfig,
        index: Option<&'v ValidatedIndex>,
    ) -> Option<Self> {
        let volume = config.volume();
        Some(Self {
            geometry: config.geometry(),
            slot_count: volume.slot_count,
            reserve_units: volume.reserve_units,
            read_ops: volume.read_ops,
            read_commands: volume.read_commands,
            read_ahead: volume.read_ahead,
            metadata_commands: volume.metadata_commands,
            metadata_retries: volume.metadata_retries,
            write_join: volume.write_join,
            recovery: volume.recovery,
            clock: volume.clock,
            record: config.record(),
            largest: config.largest_geometry(),
            fill_records: super::super::init::fill_records(index)?,
            index,
        })
    }

    /// `load_limits` returns the limits a warm read checks a checkpoint's entries against, with `entries` as the
    /// entry cap of the records layout.
    pub(super) fn load_limits(&self, entries: u32) -> LoadLimits {
        LoadLimits {
            payload_start: 0,
            payload_end: self.geometry.payload_units(),
            reserve_units: self.reserve_units,
            slot_count: self.slot_count,
            n_max: entries as usize,
            record_chunk_len: self.record.chunk_len(),
        }
    }

    pub(super) fn shape_held(&self, pooled: &Pooled) -> super::super::device::ShapeHeld {
        let maintenance = pooled.pool(PoolKind::Maintenance);
        super::super::device::ShapeHeld {
            read_ops: self.read_ops,
            read_commands: self.read_commands,
            read_ahead: self.read_ahead,
            read_buffer: pooled.pool(PoolKind::ReadResponse).buffer_len,
            receive_buffer: pooled.pool(PoolKind::ReceiveWrite).buffer_len,
            metadata_commands: self.metadata_commands,
            write_join: self.write_join,
            maintenance_buffers: maintenance.count,
            maintenance_buffer: maintenance.buffer_len,
            chunk: self.record.chunk_len(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pool {
    pub(crate) count: u32,
    pub(crate) buffer_len: u32,
    pub(crate) free: u32,
    pub(crate) retired: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pooled([Pool; PoolKind::ALL.len()]);

impl Pooled {
    pub(crate) fn of<P: Platform>(arena: &BufferArena<P>) -> Self {
        Self(PoolKind::ALL.map(|kind| {
            let (spec, report) = (arena.config().pool(kind), arena.report(kind));
            Pool {
                count: spec.count,
                buffer_len: spec.buffer_len,
                free: report.free,
                retired: report.retired,
            }
        }))
    }

    /// `planned` returns the pools of an arena initialized from `buffers`, each with every buffer free and a
    /// retired count of zero (SAME-VALUES).
    pub(crate) fn planned(buffers: &ValidatedBufferConfig) -> Self {
        Self(PoolKind::ALL.map(|kind| {
            let spec = buffers.pool(kind);
            Pool {
                count: spec.count,
                buffer_len: spec.buffer_len,
                free: spec.count,
                retired: 0,
            }
        }))
    }

    /// A kind the arena leaves out has a count of zero.
    pub(crate) fn pool(&self, kind: PoolKind) -> Pool {
        self.0[kind.index()]
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Driven<'d> {
    pub(super) geometry: DeviceGeometry,
    pub(super) reservation: Option<ReservationLimits>,
    pub(super) facts: Option<&'d AttachFacts>,
}

impl<'d> Driven<'d> {
    pub(crate) fn of<D: Disk>(disk: &'d D) -> Self {
        Self {
            geometry: disk.geometry(),
            reservation: disk.reservation_limits(),
            facts: disk.attach_facts(),
        }
    }

    pub(crate) fn planned<D: Disk>(
        serving: &'d D,
        queue_depth: u32,
        reservation: Option<ReservationLimits>,
    ) -> Self {
        Self {
            geometry: DeviceGeometry {
                queue_depth,
                ..serving.geometry()
            },
            reservation,
            facts: serving.attach_facts(),
        }
    }
}
