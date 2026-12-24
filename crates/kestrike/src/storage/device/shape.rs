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

impl AttachShape {
    /// The `ebs` shape serves 32 whole-object reads of single-extent objects that one client holds live at once.
    ///
    /// - `buffer_bytes` matches [`EXTENT_CHARGE_LIMIT`] (256 KiB), so one buffer holds a whole extent and one table
    ///   command of at most 256 KiB reads or writes it.
    /// - `read_ops`, 40: one read operation record for each live read. An owner admits a GET only while its live
    ///   GET records, the draining ones among them, number fewer than the reads its volume backs, so 32 records
    ///   serve a client's 32 GETs in flight and 8 serve the records that drain while its next GETs arrive. Nothing
    ///   holds the draining records to 8: a GET that finds 40 GET records live is refused for request pressure.
    /// - `read_commands`, 32: each single-extent read needs one table slot, so 32 reads hold a command at once and a read past them holds its read operation and waits for a slot. [`Volume::write_room`](crate::storage::Volume::write_room) counts lent read slots toward fill-write capacity, 37 slots at the most on an idle volume.
    /// - `read_ahead`, 0: a read's one command carries its whole extent.
    /// - `metadata_commands`, 1: the least attach admits.
    /// - `write_join`, 0: disables write joining.
    /// - `table_depth`, 40: 32 read slots, one metadata slot, two reservation slots (the minimum
    ///   [`ReservationLimits::new`](super::ReservationLimits::new) accepts) and five write slots, the
    ///   `depth - read_commands - metadata_commands - report_commands` that attach gives fills' writes. A device
    ///   whose queue grants fewer than 40 commands is refused before the attach.
    ///
    /// The cost stands in the arena: an owner's start holds [`BUFFERS_PER_READ`](crate::net::BUFFERS_PER_READ)
    /// response buffers for each request slot a read backs ([`OwnerError::Capacity`](crate::net::OwnerError::Capacity)),
    /// so the arena that backs the 40 read operations holds 80 read-response buffers, 20,971,520 bytes. A PUT's
    /// record holds a slot of the owner's request table and no read operation record, so under an owner's request
    /// table of 40 slots each PUT in flight leaves one slot fewer for GETs.
    pub const EBS: Self = Self {
        read_ops: 40,
        read_commands: 32,
        read_ahead: 0,
        buffer_bytes: EXTENT_CHARGE_LIMIT as u32,
        table_depth: 40,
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
            (ShapeMember::WriteJoin, storage.write_join, self.write_join),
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
}
