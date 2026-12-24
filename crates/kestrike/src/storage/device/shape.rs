//! SHAPE-IS-EXACT: [`AttachShape::admit`] requires the storage bounds, both arena buffer lengths, and the table
//! depth to match the shape exactly.
//!
//! DEVICE-GRANTS-SHAPE: [`AttachShape::admit`] requires [`CommandTable::check_driver`] to accept a table of
//! `table_depth` slots over the device, and the device's largest usable transfer to be at least `buffer_bytes`.

use super::super::geometry::EXTENT_CHARGE_LIMIT;
use super::super::os::Platform;
use super::super::owner::Storage;
use super::arena::BufferArena;
use super::config::PoolKind;
use super::disk::Disk;
use super::geometry::DeviceGeometry;
use super::table::{TableError, check_geometry};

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeRefusal {
    /// The attach's inputs give `held` for `member`; the shape holds `shape`.
    Departs {
        member: ShapeMember,
        held: u32,
        shape: u32,
    },
    /// [`CommandTable::check_driver`] refused a table of the attach's depth over the device.
    Table(TableError),
    /// The device's largest usable transfer (`granted` bytes) falls below the shape's buffer length (`buffer`
    /// bytes).
    Transfer { granted: u32, buffer: u32 },
}

/// `ShapeHeld` carries the [`ShapeMember`] values supplied by storage and the arena. Callers pass table depth
/// separately as `depth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShapeHeld {
    pub(crate) read_ops: u32,
    pub(crate) read_commands: u32,
    pub(crate) read_ahead: u8,
    pub(crate) read_buffer: u32,
    pub(crate) receive_buffer: u32,
    pub(crate) metadata_commands: u32,
    pub(crate) write_join: u32,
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

    /// The check uses only the inputs to [`Volume::attach`](crate::storage::Volume::attach).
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
        let held = ShapeHeld {
            read_ops: storage.read_ops,
            read_commands: storage.read_commands,
            read_ahead: storage.read_ahead,
            read_buffer: pools.pool(PoolKind::ReadResponse).buffer_len,
            receive_buffer: pools.pool(PoolKind::ReceiveWrite).buffer_len,
            metadata_commands: storage.metadata_commands,
            write_join: storage.write_join,
        };
        self.admit_held(&held, disk.geometry(), depth)
    }

    /// # Errors
    ///
    /// `admit_held` returns the errors of [`admit`](Self::admit) in the same order.
    pub(crate) fn admit_held(
        &self,
        held: &ShapeHeld,
        geometry: DeviceGeometry,
        depth: u16,
    ) -> Result<(), ShapeRefusal> {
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
            (ShapeMember::ReadBuffer, held.read_buffer, self.buffer_bytes),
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
        let geometry = check_geometry(geometry, depth).map_err(ShapeRefusal::Table)?;
        if geometry.max_transfer() < self.buffer_bytes {
            return Err(ShapeRefusal::Transfer {
                granted: geometry.max_transfer(),
                buffer: self.buffer_bytes,
            });
        }
        Ok(())
    }
}
