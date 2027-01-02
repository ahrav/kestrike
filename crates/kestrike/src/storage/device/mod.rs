//! The storage-device substrate: host memory a storage device may read and write.
//! The buffer arena maps memory apart from every [`Storage`](super::Storage) region.
//!
//! Invariants owned by this module:
//!
//! - A [`ValidatedBufferConfig`] has a non-empty node mask and names each [`PoolKind`] exactly once, with a positive buffer count.
//! - Every buffer length is a positive multiple of [`IO_UNIT`].
//! - The backing size is the pools' summed bytes rounded up to the hugepage size.
//!   Validation computes the backing size with checked arithmetic and bounds it by `isize::MAX`.
//! - A [`BufferArena`] exists only after its hugepage mapping, labeled [`Region::Buffers`](super::Region::Buffers), passes the following checks:
//!   The backing and the pool metadata were charged to a copy of the caller's engine budget before mapping.
//!   The mapped base address is aligned to the hugepage size.
//!   The platform accepted the fork advice over the mapping's base and full extent ahead of the bind; under the Linux binding that is `MADV_DONTFORK`, and a child forked behind it does not inherit the arena's own range.
//!   The validated node mask was bound to the mapping before the first touch.
//!   Every backing page was populated, found resident, and found on a node in the mask.
//! - A failed initialization releases the mapping once at its full extent, or reports the mapping retained and charged.
//!   The caller's budget changes only on success or a retained rollback.
//! - The backing is carved into the configured pools contiguously in [`PoolKind::ALL`] order: the storage kinds a volume uses, the packet kinds a network endpoint receives frames into and builds transmit headers in, and the reservation-command reserve.
//!   Buffers are [`IO_UNIT`] aligned and pairwise disjoint, each inside its pool's span; the tail holds none.
//! - A [`Buffer`] handle is the only safe access to its buffer's bytes, and at most one handle names a buffer.
//!   Per pool, `free + application + storage + quarantined + posted + nic_held + retired = count` after every call.
//!   A buffer a device still reads after its handle dropped holds a [`NicHold`] per device reference and returns to its free stack only after the last one, and a receive buffer posted to a device has no CPU byte view until the device finished writing it.
//!   Acquire takes any free buffer of the kind, most recently freed first, and neither acquire nor drop allocates.
//! - The arena unmaps only through [`BufferArena::release`], at most once, and reports whether the kernel refused.
//!   Release refuses and returns the arena with its holders while any buffer is held, including one whose handle was leaked.
//!   Dropping the arena abandons the mapping.
//!   An [`ArenaBacking`], [`RegistrationHold`] or [`Buffer`] borrows the arena, so release cannot run while one lives.
//!   Release also refuses while a registration hold has not ended, including one dropped or forgotten.
//! - The arena and its pools are neither `Send` nor `Sync`, and neither a [`Buffer`] nor a [`CommandTable`] is `Send`.
//! - A driver implements the `unsafe` [`Disk`] seam, whose `# Safety` section states the guarantees safe code relies on to free and reuse buffers.
//!   Submission takes a [`CommandToken`], a [`DeviceRange`] and a [`DmaRange`] and is `unsafe` for its caller; picking completions and quiescing are safe.
//!   Only a [`CommandTable`] calls the unsafe submits in safe code.
//! - A [`CommandTable`] owns one driver, until the table is consumed with none of its commands outstanding, and every buffer its commands hold: a submitted buffer comes back only in its command's [`Terminal`] event, and a refused one comes back at once with nothing outstanding.
//!   Cancel quarantines and never frees; timeouts and dropped requests free nothing; quiesce is proven only when every command returned or the driver proved a stop.
//!   Its `free_slots + pending + abandoned + retired = depth`, and with one table over one arena its pending and abandoned commands equal the pools' storage and quarantined buffers.
//! - Callers of the substrate uphold three rules: a [`ReadDone`] is the only evidence of device-written bytes and covers exactly the requested length of a successful read; a failed or quiesced write leaves the device's contents unknown; and a freshly acquired buffer holds whatever its previous holder left there, which before its first use is the hugepage's zero fill.
//! - A [`DeviceRange`] and a [`ValidDeviceGeometry`] exist only after their unit, sector and limit checks passed.
//!   [`DeviceStatus::classify`] is the one rule that turns raw status into success, a short transfer or a failure.
//! - A [`CompletionSink`] never accepts more than its vector's spare capacity, and counts every push it refuses.
//! - Hugepage backing proves the CPU mapping and host population only.
//!   A driver that registers the arena with a device owns the device address translation, mapping and reach for it.
//! - An [`IdentifySnapshot`] owns the Identify bytes a driver captured at attach and decodes them only through [`IdentifyFacts::decode`]; [`completion_is_durable`] admits the `completion-without-volatile-cache` profile only for whole, decodable evidence that matches the attached device and reports no volatile write cache, and [`PersistenceProfile::derive`] builds that profile from the [`AttachFacts`] the driver returned.

mod acceptance;
#[cfg(test)]
mod acceptance_tests;
mod area;
#[cfg(kani)]
mod area_kani;
mod arena;
#[cfg(test)]
mod arena_tests;
mod config;
mod custody;
#[cfg(test)]
pub(crate) mod custody_witness;
#[cfg(test)]
mod custody_witness_tests;
#[cfg(test)]
mod device_answer_bytes_tests;
mod disk;
#[cfg(test)]
mod disk_contract;
#[cfg(test)]
mod disk_contract_control_tests;
#[cfg(test)]
test_module! { mod dropped_posting_tests; }
#[cfg(test)]
mod fault_tests;
mod fenced;
#[cfg(test)]
mod fidelity_tests;
#[cfg(test)]
test_module! { mod fit_tests; }
mod geometry;
mod identify;
#[cfg(test)]
mod identify_bytes_tests;
#[cfg(test)]
mod identify_capture_tests;
#[cfg(any(test, feature = "measure"))]
pub(crate) mod identify_fixture;
#[cfg(test)]
mod identify_saved_pages_tests;
#[cfg(test)]
mod identify_tests;
#[cfg(test)]
pub(crate) mod loss_pairing;
#[cfg(test)]
test_module! { mod nic_held_return_tests; }
#[cfg(test)]
mod nic_tests;
#[cfg(test)]
test_module! { mod nvme_status_table_tests; }
#[cfg(test)]
test_module! { mod own_record_count_tests; }
mod packet;
mod parts;
#[cfg(test)]
mod persistence_contract;
#[cfg(test)]
test_module! { mod persistence_tests; }
mod pool;
#[cfg(test)]
test_module! { mod pool_census_tests; }
#[cfg(test)]
mod pool_replay_tests;
#[cfg(test)]
mod pool_tests;
#[cfg(test)]
mod power_cut_tests;
mod profile;
#[cfg(test)]
mod profile_tests;
mod reach;
#[cfg(test)]
test_module! { mod refused_report_bytes_tests; }
#[cfg(test)]
test_module! { mod report_over_bound_tests; }
mod reservation;
#[cfg(test)]
test_module! { mod reserved_completion_tests; }
mod shape;
#[cfg(test)]
mod shape_tests;
#[cfg(test)]
pub(crate) mod sim;
#[cfg(test)]
mod sim_range_tests;
#[cfg(test)]
mod sim_tests;
#[allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the simulator supplies a Disk in place of the SPDK driver"
)]
mod spdk;
mod status;
mod table;
#[cfg(test)]
test_module! { mod table_admit_tests; }
#[cfg(test)]
mod table_cancel_closed_tests;
#[cfg(test)]
test_module! { mod table_capacity_tests; }
#[cfg(test)]
mod table_charge_tests;
#[cfg(test)]
test_module! { mod table_custody_tests; }
#[cfg(test)]
test_module! { mod table_driver_refusal_tests; }
#[cfg(test)]
mod table_long_write_tests;
#[cfg(test)]
test_module! { mod table_owed_tests; }
#[cfg(test)]
test_module! { mod table_stopped_drain_tests; }
#[cfg(test)]
mod table_tests;
#[cfg(test)]
test_module! { mod table_unaligned_tests; }
mod torn_write;
#[cfg(test)]
mod write_cache;

use crate::failover::{bounds, evidence, identity as key};
#[cfg(test)]
pub(crate) use acceptance::assume_supplies;
pub(crate) use acceptance::attaches_kind;
pub(crate) use acceptance::hdd_on_ebs;
pub(crate) use acceptance::kind_block_write;
pub(crate) use acceptance::mechanism;
pub(crate) use acceptance::one_queue;
pub(crate) use acceptance::serves_kind;
pub(crate) use acceptance::soaks_kind;
pub use acceptance::{
    AcceptanceReport, AcceptedIdentity, AtomicReading, CacheReading, DeviceAcceptance, LossReading,
    LossState, Mechanism, Observation, OwnershipReading, Provenance, Supply, SupplyRefusal,
    SupplySlot, SupplyVerdict,
};
#[cfg(any(test, feature = "measure"))]
pub(crate) use acceptance::{Assumed, assume_label};
pub use acceptance::{Exclusion, exclusion};
pub(crate) use acceptance::{Named, OpenReport, Unreported};
pub(crate) use arena::{ARENA, admitted as arena_admitted};
pub use arena::{
    ArenaBacking, ArenaFailure, BufferArena, RegistrationHold, ReleaseBlocked, Released,
};
pub use config::{
    BufferConfig, BufferConfigError, IO_UNIT, PoolKind, PoolSpec, SECTOR, ValidatedBufferConfig,
};
pub(crate) use custody::{source_frees, source_writable};
pub(crate) use disk::FOLLOWING;
pub use disk::{
    CommandToken, Completion, CompletionSink, Disk, DmaRange, LossLatch, LossWord, QuiesceStatus,
    RefusalReason, SubmitRefusal,
};
pub use fenced::{Basis, Fenced};
pub use geometry::{
    DeviceGeometry, DeviceGeometryError, DeviceRange, DeviceRangeError, ValidDeviceGeometry,
};
pub use identify::{
    AttachFacts, AttachedIdentity, BlockWrite, IDENTIFY_LEN, IdentifyFacts, IdentifyMalformed,
    IdentifyRaw, IdentifyRecord, IdentifySnapshot, NamespaceAtomics, NvmeVersion, QueueGrant,
    ReadShare, TransferLimits, VolatileWriteCache,
};
pub(crate) use packet::{MEMPOOL_FLAGS, object_overhead};
pub use packet::{PRIVATE, PacketLayout, RECEIVE_DATA, RECEIVE_PRIVATE};
pub(crate) use pool::PoolAnchor;
pub use pool::{
    Buffer, BufferPoolReport, HoldError, NicHold, PoolExhausted, RxPosted, SourceRange, SpanError,
};
pub(crate) use pool::{Pool, Pools, Postings};
pub use profile::{
    AtomicsRefusal, Boundary, DeriveRefusal, PersistenceProfile, ProfileKind, ProfileRefusal,
    UnitSource, completion_is_durable,
};
pub use reach::{Reach, SingleReach};
pub(crate) use reservation::KEY_DATA_BYTES;
#[cfg(test)]
pub(crate) use reservation::check_report_identity;
pub(crate) use reservation::{
    AboveBound, EndedRecords, held_by_recorded, own_record, parse_above_bound,
    unheld_among_recorded,
};
pub use reservation::{
    EndedPreempt, EndedRefusal, HolderRefusal, LineagePreempt, ReportError, ReservationCommand,
    ReservationLimits, ReservationLimitsError, SelfPreempt, check_own_record,
    parse_extended_report, report_exhid,
};
pub(crate) use shape::ShapeHeld;
pub use shape::{
    AttachShape, DriverGrant, HostGrant, PUTS_MAX, PutClass, RATE_NEED_US, REPORT_SERVICE_US,
    ReportShare, Rest, SMALL_EXTENT, ShapeMember, ShapeRefusal, Shaped,
};
pub(crate) use shape::{FewWrites, Follows, KindFacts, PUTS_MOST, WALK_SLOTS_MOST};
#[cfg(any(test, kestrike_lab))]
pub use spdk::BoundClaim;
#[cfg(test)]
pub use spdk::CanaryError;
#[cfg(any(test, kestrike_lab))]
pub(crate) use spdk::QuietProven;
pub use spdk::connect;
#[cfg(any(test, kestrike_lab))]
pub(crate) use spdk::held;
#[cfg(all(feature = "measure", not(test)))]
#[doc(hidden)]
pub use spdk::measure;
#[cfg(any(test, kestrike_lab))]
pub use spdk::page_reading;
#[cfg(kestrike_lab)]
pub(crate) use spdk::withheld;
#[cfg(test)]
pub(crate) use spdk::{
    AbortOnUnwind, Call, Live, Medium, NextOwner, Scripted, ScriptedAdmin, Stands, bind_driver,
    calls, cell_cpus_of, grant_transfer, granted_transfer, isolated, on_detach, pause,
    recorded_attach, recorded_serving_attach, refuse_submit_as_gone, scripted_after,
    scripted_answers, scripted_attached, scripted_connect_host_id, scripted_device_commanded,
    scripted_drive, scripted_finished, scripted_finishes_by_address, scripted_freed,
    scripted_hdd_over, scripted_loss, scripted_medium, scripted_park, scripted_pause,
    scripted_qpair_requests, scripted_range, scripted_registers, scripted_registrants,
    scripted_reservations, scripted_reserving, scripted_silent, scripted_silent_over,
    scripted_table, scripted_writes, scripted_written, statistics_page, withdraw_with,
};
pub use spdk::{
    DRAIN_BOUND_US, DeviceClaim, DeviceNotes, Drive, EbsCounters, EbsStatistics, Grown, HeadRead,
    HeadWord, HostIdFailure, IdentityPart, LatencyBin, LatencyHistogram, Leased, LendRefusal, Lent,
    LimitsError, PROOF_BOUND_US, Reading, Seat, SeatPhase, Slice, SpdkAttachError, SpdkConfig,
    SpdkDisk, StatisticsError, StatisticsFailure, StatisticsHandle, StatisticsReceipt, Turn,
};
pub(crate) use spdk::{MAX_COMMAND, Native, Spdk};
#[cfg(any(test, kestrike_lab))]
pub use spdk::{MarkAhead, marked_ahead, quiet_boot};
pub(crate) use spdk::{Unattached, attaches_binding, recorded_identity, unattached};
pub use status::{Classification, ControllerEvent, DeviceStatus};
pub use table::{
    Admission, CommandTable, Failure, LIST_HOLDS, ListRun, Operation, PollReport, QuiesceProgress,
    Quiesced, ReadDone, Refusal, Rejected, Stale, TableError, TableReport, Terminal,
};
pub(crate) use table::{
    BorrowUntilDrop, Listing, check_geometry, check_reserve, reservation_slot_bytes, slot_of,
};
pub use torn_write::TornWriteFields;
