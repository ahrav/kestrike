//! The production storage driver: the SPDK NVMe poll-mode driver on the EBS
//! controller `kestrike-bind` bound to `vfio-pci`, behind [`Disk`](super::Disk).
//!
//! - Once the driver link at the address recorded in the mappings file resolves to `vfio-pci`, attach connects to
//!   that address with the controller option `disable_read_changed_ns_list_log_page` set, re-identifies
//!   the controller (serial, model, PCI identity) and namespace (ID, sector
//!   size, capacity), copies the controller and namespace Identify data
//!   into the driver's [`AttachFacts`](super::AttachFacts) before any later
//!   native call, refuses a namespace with metadata or protection
//!   information or a sector size that does not divide 4 KiB, forms the
//!   [`DeviceAcceptance`](super::DeviceAcceptance) record from that copy,
//!   and, once `confirm_host_id` and then `namespace_unchanged` pass, allocates
//!   one I/O qpair sized so every accepted command, split at the namespace's
//!   boundary, fits SPDK's trackers and request pool. Between those two, an
//!   attach whose driver can carry an authority, on a controller that
//!   advertises Namespace Attribute Notices (OAES bit 8), reads the Changed
//!   Namespace List by a request of its own, inside the admin timeout of the
//!   confirmation: a poll of the connect or of the confirmation may have
//!   served a notice, which SPDK leaves uncleared, and a list that does not
//!   spare the namespace, a read that fails and a read still open at the
//!   deadline end the attach ahead of the qpair. An inspection reads none.
//!   The install on a withheld attachment reads the list the same way ahead
//!   of its authority.
//! - A submit is refused before SPDK sees it at the admission depth, for a
//!   range past the capacity or the transfer limit, once the driver is
//!   gone or stopping, and `NotVerified` while no verified arena range is
//!   installed or a failed check left the registration unverified, while an attach authority withholds reads and writes until
//!   a gate pass for the own pair, and for a reservation command naming a key or
//!   pair other than the attach authority's or carrying payload bytes that
//!   do not encode it; a buffer outside the installed range is
//!   `InvalidRange`. SPDK's `-ENOMEM` is `QueueFull`, `-ENXIO` latches
//!   `DeviceGone`, any other error is `InvalidRange`; 0 is accepted custody.
//!   A read, a write or a reservation command that passed those checks is
//!   refused `QueueFull` under the code `EAGAIN`, ahead of the staging
//!   accept, while the driver's hold of submissions stands: its caller
//!   submits it again.
//!   An accepted submit writes its queue entry, and the next completion poll
//!   rings the submission doorbell once for all entries written since the
//!   previous ring.
//! - Native callbacks write terminals into preallocated staging records. A
//!   pick with a full sink returns before any native call. Otherwise it
//!   delivers at most the sink's room, polls SPDK with a nonzero limit no
//!   larger than that room, and delivers only terminals a healthy poll
//!   observed. A pick polls only the I/O qpair. A service call on a running
//!   driver submits the EBS statistics log-page command once a
//!   [`StatisticsHandle`] asked for it, and polls the admin queue once per
//!   call while that command is outstanding; quiesce polls it during the
//!   disable. Behind each statistics page of a controller that advertises
//!   Namespace Attribute Notices (OAES bit 8) the driver reads the Changed
//!   Namespace List by a request of its own, which the same polls advance:
//!   SPDK leaves that list unread, so a namespace notice would stay
//!   uncleared and the controller would report no later one. A list that
//!   names the driver's namespace or every namespace, or a read that fails,
//!   turns the driver gone. On such a controller the driver holds its
//!   submissions from ahead of the first admin poll of a statistics request,
//!   which may serve a notice, until that read spares the namespace, so no
//!   command is sized from a geometry that a change behind the notice may
//!   have replaced. The hold is bounded by the admin timeout of the attach,
//!   read at each withheld submission and ahead of each such poll: at the
//!   bound the driver turns gone, with the outstanding request kept until
//!   the detach. [`StatisticsHandle::list_read_outstanding`] shows a caller
//!   whether the read stands outstanding. A terminal staged during the service call's admin poll turns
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
//!   CSTS.RDY = 0; only then does it free the qpair and discard every staged
//!   terminal. The driver keeps the raw CC and CSTS words of the latest
//!   disable read, so the proving read is the stop's certificate. A
//!   `Stopped` quiesce publishes `DeviceGone` for the statistics command and
//!   requests. The timeout callback counts reports and records the last
//!   `(qpair, command ID)`. The disable a quiesce starts is the driver's one
//!   controller reset: the driver binds no other reset and no reconnect. A
//!   controller keeps a host identifier until its reset, and SPDK sends none
//!   again behind a reset where the connect's options held none, so the
//!   identifier that Get Features confirmed, at the attach or at the install
//!   on a withheld attachment, holds for every reservation command of the
//!   driver only because the driver resets at its stop alone.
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
mod accepted_submit_tests;
mod admin;
#[cfg(test)]
mod attach_tests;
#[cfg(test)]
mod authority_tests;
mod certify;
mod checks;
#[cfg(test)]
mod checks_tests;
pub mod connect;
#[cfg(test)]
mod connect_tests;
#[cfg(test)]
mod ctratt_attach_tests;
#[cfg(test)]
mod deposition_tests;
mod disk;
#[cfg(test)]
mod disk_tests;
#[cfg(any(test, feature = "measure"))]
mod hardware_tests;
#[cfg(test)]
mod host_id_tests;
#[cfg(test)]
mod inline_refusal_tests;
mod limits;
#[cfg(test)]
mod limits_tests;
mod native;
#[cfg(test)]
mod notice_tests;
#[cfg(test)]
mod outstanding_tests;
#[cfg(test)]
mod reach_tests;
#[cfg(test)]
mod record_tests;
#[cfg(test)]
mod report_share_tests;
#[cfg(test)]
mod reservation_tests;
mod staging;
#[cfg(test)]
mod staging_tests;
mod statistics;
#[cfg(test)]
mod statistics_picks_tests;
#[cfg(test)]
mod statistics_tests;
#[cfg(test)]
mod stop_register_tests;
#[cfg(test)]
mod stop_tests;
#[cfg(any(test, kestrike_lab))]
pub(crate) mod withheld;
#[cfg(test)]
mod withheld_tests;

#[cfg(test)]
pub(crate) use attach_tests::{Live, bind_driver, on_detach, recorded_attach};
pub use checks::{IdentityPart, ListVerdict};
pub(crate) use checks::{Unattached, attaches_binding, recorded_identity, unattached};
#[cfg(test)]
pub(crate) use connect_tests::isolated;
#[cfg(any(test, kestrike_lab))]
pub use disk::BoundClaim;
#[cfg(test)]
pub use disk::CanaryError;
#[cfg(test)]
pub(super) use disk::DriverWitness;
pub use disk::{DeviceClaim, HostIdFailure, SpdkAttachError, SpdkConfig, SpdkDisk};
#[cfg(test)]
pub(crate) use disk_tests::{Call, Scripted, calls, pause};
#[cfg(test)]
pub(crate) use hardware_tests::cpus_of as cell_cpus_of;
#[cfg(all(feature = "measure", not(test)))]
#[doc(hidden)]
pub use hardware_tests::measure;
pub use limits::LimitsError;
#[cfg(test)]
pub(super) use limits::MAX_COMMAND;
pub(crate) use native::{Native, Spdk};
#[cfg(test)]
pub(crate) use outstanding_tests::{
    scripted_attached, scripted_connect_host_id, scripted_device_commanded, scripted_registers,
    scripted_silent, scripted_silent_over, scripted_table,
};
#[cfg(test)]
pub(crate) use reservation_tests::{scripted_reserving, withdraw_with};
pub use statistics::{
    EbsStatistics, LatencyBin, LatencyHistogram, Reading, StatisticsError, StatisticsFailure,
    StatisticsHandle,
};
