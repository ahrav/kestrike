//! SHAPE-IS-EXACT: [`AttachShape::admit`] requires the storage bounds, both arena buffer lengths, and the table
//! depth to match the shape exactly.
//!
//! DEVICE-GRANTS-SHAPE: [`AttachShape::admit`] requires [`CommandTable::check_driver`] to accept a table of
//! `table_depth` slots over the device, and the device's largest usable transfer to be at least `buffer_bytes`.
//! [`AttachShape::select`] bounds `buffer_bytes` by its `granted` argument.

use super::super::geometry::EXTENT_CHARGE_LIMIT;
use super::super::os::Platform;
use super::super::owner::Storage;
use super::arena::BufferArena;
use super::config::PoolKind;
use super::disk::Disk;
use super::table::{CommandTable, TableError};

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
    /// `VolumeConfig::metadata_commands`: table slots the metadata commands hold together.
    pub metadata_commands: u32,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeRefusal {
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
    /// The device's largest usable transfer (`granted` bytes) falls below the shape's buffer length (`buffer`
    /// bytes).
    Transfer { granted: u32, buffer: u32 },
}

impl AttachShape {
    /// The `ebs` shape supports eight concurrent whole-object reads of single-extent objects.
    ///
    /// - `buffer_bytes` matches [`EXTENT_CHARGE_LIMIT`] (256 KiB), so one buffer holds a whole extent and one table
    ///   command of at most 256 KiB reads or writes it.
    /// - `read_ops`, 8: one read operation record for each live read.
    /// - `read_commands`, 8: each single-extent read needs one table slot. [`Volume::write_room`](crate::storage::Volume::write_room) counts lent read slots toward fill-write capacity.
    /// - `read_ahead`, 0: a read's one command carries its whole extent.
    /// - `metadata_commands`, 1: the least attach admits.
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
    };

    /// [`admit_granted`](Self::admit_granted) checks the shape that [`granted`](Self::granted) returns, so the
    /// serving gate's refusals come in this order: `Table(Geometry(..))`, [`ShapeRefusal::HeaderFit`], then the
    /// refusals below.
    ///
    /// # Errors
    ///
    /// [`ShapeRefusal::Departs`] for the first member that differs from the shape, in the order of
    /// [`ShapeMember`]'s variants; then [`ShapeRefusal::Table`]; then [`ShapeRefusal::Transfer`].
    pub fn admit<P: Platform, D: Disk>(
        &self,
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        disk: &D,
        depth: u16,
    ) -> Result<(), ShapeRefusal> {
        let pools = arena.config();
        let members = [
            (ShapeMember::ReadOps, storage.read_ops, self.read_ops),
            (
                ShapeMember::ReadCommands,
                storage.read_commands,
                self.read_commands,
            ),
            (
                ShapeMember::ReadAhead,
                u32::from(storage.read_ahead),
                u32::from(self.read_ahead),
            ),
            (
                ShapeMember::ReadBuffer,
                pools.pool(PoolKind::ReadResponse).buffer_len,
                self.buffer_bytes,
            ),
            (
                ShapeMember::ReceiveBuffer,
                pools.pool(PoolKind::ReceiveWrite).buffer_len,
                self.buffer_bytes,
            ),
            (
                ShapeMember::TableDepth,
                u32::from(depth),
                u32::from(self.table_depth),
            ),
            (
                ShapeMember::MetadataCommands,
                storage.metadata_commands,
                self.metadata_commands,
            ),
        ];
        if let Some(&(member, held, shape)) = members.iter().find(|(_, held, shape)| held != shape)
        {
            return Err(ShapeRefusal::Departs {
                member,
                held,
                shape,
            });
        }
        let geometry = CommandTable::<D>::check_driver(disk, depth).map_err(ShapeRefusal::Table)?;
        if geometry.max_transfer() < self.buffer_bytes {
            return Err(ShapeRefusal::Transfer {
                granted: geometry.max_transfer(),
                buffer: self.buffer_bytes,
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
        })
    }

    /// # Errors
    ///
    /// Invalid geometry yields `Table(Geometry(..))`. With valid geometry, [`select`](Self::select) can return
    /// [`ShapeRefusal::HeaderFit`].
    pub fn granted<D: Disk>(disk: &D, chunk: u32) -> Result<Self, ShapeRefusal> {
        let geometry = (disk.geometry().validate())
            .map_err(|error| ShapeRefusal::Table(TableError::Geometry(error)))?;
        Self::select(geometry.max_transfer(), chunk)
    }

    /// # Errors
    ///
    /// A refusal from [`granted`](Self::granted) takes precedence. If selection succeeds, [`admit`](Self::admit)
    /// determines the refusal.
    pub fn admit_granted<P: Platform, D: Disk>(
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        disk: &D,
        depth: u16,
    ) -> Result<Self, ShapeRefusal> {
        let shape = Self::granted(disk, storage.record.chunk_len())?;
        shape.admit(storage, arena, disk, depth)?;
        Ok(shape)
    }
}
