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

use super::super::geometry::EXTENT_CHARGE_LIMIT;
use super::super::os::Platform;
use super::super::owner::Storage;
use super::acceptance::serving_selected;
use super::arena::BufferArena;
use super::config::PoolKind;
use super::disk::Disk;
use super::geometry::DeviceGeometry;
use super::identify::AttachFacts;
use super::table::{TableError, check_geometry};
use crate::bind::DeviceKind;
use crate::failover::records::UNIT_ENTRIES;

/// The most slots one walk turn of a capture pass visits, whatever the device kind.
pub(crate) const WALK_SLOTS_MOST: u32 = 10 * UNIT_ENTRIES as u32;
const _: () = assert!(WALK_SLOTS_MOST == 410);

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

    /// `HDD` limits each joined write command to one buffer (256 KiB).
    pub const HDD: Self = Self {
        write_join: EXTENT_CHARGE_LIMIT as u32,
        ..Self::EBS
    };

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
        check_geometry(geometry, depth).map_err(ShapeRefusal::Table)?;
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
        let granted = geometry.max_transfer();
        let of_kind = kind.map(|kind| Self::expected(kind, chunk));
        match of_kind.filter(|shape| granted >= shape.buffer_bytes) {
            Some(shape) => Ok(shape),
            None => Self::select(granted, chunk),
        }
    }

    /// The grant is the largest usable transfer expected for `kind`, in bytes.
    pub(crate) const fn expected_grant(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => 131_072,
            DeviceKind::Ebs | DeviceKind::Hdd => 262_144,
        }
    }

    pub(crate) const fn queue_pairs(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => 2,
            DeviceKind::Ebs | DeviceKind::Hdd => 1,
        }
    }

    pub(crate) const fn queue_entries(kind: DeviceKind) -> Option<u32> {
        match kind {
            DeviceKind::Nvme => Some(1024),
            DeviceKind::Ebs | DeviceKind::Hdd => None,
        }
    }

    pub(crate) const SHARED_FLUSH_NS: u64 = Self::suffix_flush_ns(DeviceKind::Ebs);

    pub(crate) const fn suffix_flush_ns(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Nvme => 250_000,
            DeviceKind::Ebs => 1_000_000,
            DeviceKind::Hdd => 1,
        }
    }

    /// The most blocks a tenure's suffix log holds above its certified end on a device of `kind`.
    pub(crate) const fn suffix_uncertified(kind: DeviceKind) -> u64 {
        match kind {
            DeviceKind::Nvme => 256,
            DeviceKind::Ebs | DeviceKind::Hdd => 64,
        }
    }

    /// The slots one walk turn of a capture pass visits on a device of `kind`: the entries of ten checkpoint units
    /// on an instance NVMe drive and of one unit on a volume and on a rotating disk.
    pub(crate) const fn walk_slots(kind: DeviceKind) -> u32 {
        match kind {
            DeviceKind::Nvme => WALK_SLOTS_MOST,
            DeviceKind::Ebs | DeviceKind::Hdd => UNIT_ENTRIES as u32,
        }
    }

    pub(crate) const SHARED_PASS: (u64, u64) = Self::pass_share(DeviceKind::Ebs);

    pub(crate) const fn pass_share(kind: DeviceKind) -> (u64, u64) {
        match kind {
            DeviceKind::Nvme => (200_000_000, 400_000_000),
            DeviceKind::Ebs | DeviceKind::Hdd => (64 << 20, 64 << 20),
        }
    }

    pub(crate) const fn expected(kind: DeviceKind, chunk: u32) -> Self {
        match (kind, Self::select(Self::expected_grant(kind), chunk)) {
            (DeviceKind::Hdd, Ok(_)) => Self::HDD,
            (_, Ok(shape)) => shape,
            (_, Err(_)) => Self::EBS,
        }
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
        let pools = arena.config();
        let held = ShapeHeld {
            read_ops: storage.read_ops,
            read_commands: storage.read_commands,
            read_ahead: storage.read_ahead,
            read_buffer: pools.pool(PoolKind::ReadResponse).buffer_len,
            receive_buffer: pools.pool(PoolKind::ReceiveWrite).buffer_len,
            metadata_commands: storage.metadata_commands,
            write_join: storage.write_join,
            chunk: storage.record.chunk_len(),
        };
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

    /// # Errors
    ///
    /// `admit_serving` returns [`ShapeRefusal::Kind`] when the driver's attach facts report `DeviceKind::Nvme`
    /// or `DeviceKind::Hdd` and `serving_selected(kind)` is `false`, before shape validation. For every other driver it
    /// returns the refusals of [`admit_granted`](Self::admit_granted).
    pub fn admit_serving<P: Platform, D: Disk>(
        storage: &Storage<P>,
        arena: &BufferArena<P>,
        disk: &D,
        depth: u16,
    ) -> Result<Self, ShapeRefusal> {
        Self::admit_kind(disk.attach_facts())?;
        Self::admit_granted(storage, arena, disk, depth)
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
    use super::{AttachShape, ShapeRefusal};
    use crate::bind::{DeviceKind, identities};

    const CHUNK: u32 = 8192;

    #[test]
    fn a_pass_takes_200_and_400_mb_a_second_on_nvme_and_64_mib_on_ebs_and_hdd() {
        let rows = [
            (DeviceKind::Nvme, (200_000_000, 400_000_000)),
            (DeviceKind::Ebs, (67_108_864, 67_108_864)),
            (DeviceKind::Hdd, (67_108_864, 67_108_864)),
        ];
        for (kind, share) in rows {
            assert_eq!(AttachShape::pass_share(kind), share, "{kind}");
        }
        assert_eq!(AttachShape::SHARED_PASS, (67_108_864, 67_108_864));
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
            write_join: 0,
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
        assert_eq!(AttachShape::expected(DeviceKind::Ebs, CHUNK), of_262_144(0));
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
}
