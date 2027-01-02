//! The production storage driver: the SPDK NVMe poll-mode driver on the EBS
//! controller `kestrike-bind` bound to `vfio-pci`, behind [`Disk`](super::Disk).
//!
//! - Once the driver link at the address recorded in the mappings file resolves to `vfio-pci`, attach connects to
//!   that address with the controller option `disable_read_changed_ns_list_log_page` set, re-identifies
//!   the controller (serial, model, PCI identity) and namespace (ID, sector
//!   size, capacity), copies the controller and namespace Identify data
//!   into the driver's [`AttachFacts`](super::AttachFacts) before any later
//!   native call, refuses a namespace with metadata or protection
//!   information, a sector size that does not divide 4 KiB or an optimal
//!   I/O boundary that is no power of two, forms the
//!   [`DeviceAcceptance`](super::DeviceAcceptance) record from that copy.
//! - A submit is refused before SPDK sees it at the admission depth, for a
//!   range past the capacity, a read past the transfer limit or a write
//!   larger than both the driver's `long_write()` and the transfer limit, once the driver is
//!   gone or stopping, and `NotVerified` while no verified arena range is
//!   installed or a failed check left the registration unverified, while an attach authority withholds reads and writes until
//!   a gate pass for the own pair, and for a reservation command naming a key or
//!   pair other than the attach authority's or carrying payload bytes that
//!   do not encode it; a buffer outside the installed range is
//!   `InvalidRange`. SPDK's `-ENOMEM` is `QueueFull`, `-ENXIO` latches
//!   `DeviceGone`, any other error is `InvalidRange`; 0 is accepted custody.
//! - A read on a device of kind `nvme` is accepted custody once staging holds
//!   it, ahead of any native call. The next pick whose sink has room, or the
//!   next `ring`, submits the held reads, the last accepted first. A native
//!   refusal there turns the driver gone and leaves the read in staging until
//!   a proven stop.
//! - Native callbacks write terminals into preallocated staging records. A
//!   pick with a full sink returns before any native call. Otherwise it
//!   delivers at most the sink's room, polls SPDK with a nonzero limit no
//!   larger than that room, and delivers only terminals a healthy poll
//!   observed. A pick reads the phase tag of the next completion entry of
//!   each pair with a command out, and polls the pair when that entry is
//!   posted or a command is unsent. A pick that passes over a pair reads the
//!   controller's failure flag and polls that pair if the flag is set. Every
//!   `PICKS_PER_REMOVAL_READ`th pick calls `read_removal_flag` and polls each
//!   pair with a command out. A service call on a running
//!   driver submits the EBS statistics log-page command once a
//!   [`StatisticsHandle`] asked for it, and polls the admin queue once per
//!   call while that command is outstanding; quiesce polls it during the
//!   disable. Behind each statistics page the driver reads the Changed
//!   Namespace List by a request of its own, which the same polls advance:
//!   SPDK leaves that list unread, so a namespace notice would stay
//!   uncleared and the controller would report no later one. A list that
//!   names the driver's namespace or every namespace
//!   turns the driver gone. A terminal staged during the service call's admin poll turns
//!   the driver gone. A failed poll, a failed
//!   controller, a terminal staged outside a healthy poll, or a Command Abort
//!   Requested or SQ Deletion status turns the driver gone, records the first
//!   such event for `controller_event`, and holds later terminals until a
//!   proven stop. A statistics admin poll can serve a namespace notice,
//!   behind which SPDK reads the namespace again in place: the driver reads
//!   SPDK's cache behind each such poll and turns gone where the namespace
//!   is no longer the one the attach accepted, since its commands are sized
//!   from that geometry. A driver that holds a pair polls its admin queue
//!   nowhere else until its stop: the Host Identifier command refuses it.
//! - Quiesce refuses new work, starts the controller disable, and returns
//!   `Stopped` only after valid register reads show CC.EN = 0 and
//!   CSTS.RDY = 0; only then does it discard every staged
//!   terminal. The driver keeps the raw CC and CSTS words of the latest
//!   disable read, so the proving read is the stop's certificate. A
//!   `Stopped` quiesce publishes `DeviceGone` for the statistics command and
//!   requests. A configuration that names a report threshold registers the
//!   timeout callback, which counts reports and records the last
//!   `(qpair, command ID)`. The disable a quiesce starts is the driver's one
//!   controller reset: the driver binds no other reset and no reconnect. A
//!   controller keeps a host identifier until its reset, and SPDK sends none
//!   again behind a reset where the connect's options held none, so the
//!   identifier that Get Features confirmed, at the attach or at the install
//!   on a withheld attachment, holds for every reservation command of the
//!   driver.
//! - Detach runs only on a stopped driver after the registration was undone,
//!   and a detach SPDK refuses leaves the driver stopped with its address
//!   reserved.
//! - For tests and under the lab cfg alone, `withheld` resets and connects
//!   this host's own controller under no authority, with both host
//!   identifiers zero and the
//!   medium withheld, and installs an authority on that attachment through
//!   the admission the standing attaches run. A default build's one attach
//!   without an authority is the inspection's, whose handle offers the
//!   acceptance record and the stop alone and is never promoted to a driver
//!   that serves; the startup canary and the attach that takes
//!   a pair with no admission compile for tests and under the feature
//!   `measure`, whose binary reaches both, and in no other build.

#[cfg(test)]
test_module! { mod accepted_submit_tests; }
mod admin;
#[cfg(test)]
mod attach_tests;
#[cfg(test)]
test_module! { mod authority_tests; }
mod certify;
mod checks;
#[cfg(test)]
test_module! { mod checks_tests; }
mod completion_ring;
pub mod connect;
#[cfg(test)]
mod connect_tests;
#[cfg(test)]
test_module! { mod ctratt_attach_tests; }
#[cfg(test)]
test_module! { mod deposition_tests; }
#[cfg(test)]
mod device_request_tests;
mod disk;
pub(crate) use disk::LONG_PARTS;
#[cfg(test)]
mod disk_tests;
#[cfg(test)]
mod empty_ring_tests;
#[cfg(any(test, feature = "measure"))]
mod hardware_tests;
mod holder;
#[cfg(test)]
test_module! { mod host_id_tests; }
#[cfg(test)]
test_module! { mod inline_refusal_tests; }
mod limits;
pub(crate) use limits::completion_cap;
#[cfg(test)]
mod limits_tests;
#[cfg(test)]
mod long_write_tests;
#[cfg(any(test, kestrike_lab))]
mod marked_start;
mod native;
#[cfg(test)]
test_module! { mod notice_tests; }
#[cfg(test)]
mod outstanding_tests;
#[cfg(test)]
mod page_list_tests;
// The lines of a statistics page's reading and the ask that takes one compile for tests and under the lab
// cfg alone: outside the cases their one caller is a lab build of the owner binary.
#[cfg(any(test, kestrike_lab))]
pub mod page_reading;
#[cfg(test)]
mod pairs_tests;
mod place;
#[cfg(any(test, feature = "measure", kestrike_lab))]
mod quiet;
#[cfg(any(test, kestrike_lab))]
mod quiet_port;
#[cfg(test)]
mod reach_tests;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
test_module! { mod report_share_tests; }
#[cfg(test)]
mod reservation_tests;
#[cfg(test)]
mod ring_tests;
#[cfg(test)]
mod rollback_tests;
mod staging;
#[cfg(test)]
mod staging_tests;
mod statistics;
#[cfg(test)]
test_module! { mod statistics_picks_tests; }
#[cfg(test)]
mod statistics_tests;
#[cfg(test)]
test_module! { mod stop_register_tests; }
#[cfg(test)]
mod stop_tests;
#[cfg(any(test, feature = "measure", kestrike_lab))]
mod unexchanged;
#[cfg(any(test, kestrike_lab))]
pub(crate) mod withheld;
#[cfg(test)]
mod withheld_tests;

#[cfg(test)]
pub(crate) use attach_tests::{
    Live, bind_driver, grant_transfer, granted_transfer, on_detach, recorded_attach,
    recorded_serving_attach,
};
pub use checks::IdentityPart;
pub(crate) use checks::{Unattached, attaches_binding, recorded_identity, unattached};
#[cfg(test)]
pub(crate) use connect_tests::{isolated, scripted_park};
#[cfg(any(test, kestrike_lab))]
pub use disk::BoundClaim;
#[cfg(test)]
pub use disk::CanaryError;
#[cfg(test)]
pub(super) use disk::DriverWitness;
pub use disk::drive::{
    DRAIN_BOUND_US, Drive, HeadRead, HeadWord, Leased, LendRefusal, Lent, PROOF_BOUND_US, Seat,
    Turn,
};
#[cfg(any(test, kestrike_lab))]
pub(crate) use disk::held;
pub use disk::{DeviceClaim, HostIdFailure, SpdkAttachError, SpdkConfig, SpdkDisk};
#[cfg(test)]
pub(crate) use disk_tests::{
    Call, Medium, Scripted, ScriptedAdmin, calls, pause, refuse_submit_as_gone, scripted_answers,
    scripted_drive, scripted_finished, scripted_finishes_by_address, scripted_freed, scripted_loss,
    scripted_medium, scripted_range, scripted_registrants, scripted_reservations, scripted_writes,
    scripted_written,
};
#[cfg(all(feature = "measure", not(test)))]
#[doc(hidden)]
pub use hardware_tests::measure;
#[cfg(test)]
pub(crate) use hardware_tests::{AbortOnUnwind, cpus_of as cell_cpus_of};
pub use holder::SeatPhase;
pub(crate) use limits::MAX_COMMAND;
pub use limits::{LimitsError, Slice};
#[cfg(any(test, kestrike_lab))]
pub(crate) use marked_start::Proven as QuietProven;
#[cfg(test)]
pub(crate) use marked_start::tests::NextOwner;
#[cfg(any(test, kestrike_lab))]
pub use marked_start::{Ahead as MarkAhead, marked_ahead, quiet_boot};
pub(crate) use native::{Native, Spdk};
#[cfg(test)]
pub(crate) use outstanding_tests::{
    scripted_attached, scripted_connect_host_id, scripted_device_commanded, scripted_hdd_over,
    scripted_qpair_requests, scripted_registers, scripted_silent, scripted_silent_over,
    scripted_table,
};
#[cfg(test)]
pub(crate) use reservation_tests::{scripted_reserving, withdraw_with};
pub use statistics::{
    DeviceNotes, EbsCounters, EbsStatistics, Grown, LatencyBin, LatencyHistogram, Reading,
    StatisticsError, StatisticsFailure, StatisticsHandle, StatisticsReceipt,
};
#[cfg(test)]
pub(crate) use statistics_tests::page as statistics_page;
