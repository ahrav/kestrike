//! The lab door: the items a lab build of the owner binary reaches beside the two gates' lab constructors. The
//! module is declared under the lab cfg alone, so no default build compiles it, and each item it names stands
//! under that cfg in the file that declares it.
//!
//! - [`lab_client`]: the client of the state directory's file store, which one host reads and writes. It
//!   refuses a mapping of another reach than `Shared`.
//! - [`LabListing`]: the configured listing, which names the configuration's own attachment in place of a
//!   control plane's listing; `Config::listing` is its one constructor.
//! - [`LabStop`]: the guard of the process's SIGTERM and the flag its handler sets, which an incarnation reads
//!   as its stop request.
//! - [`lab_clock`]: the fixture clock's fixed trusted reading, for an owner and a standby alike.
//! - [`lab_provision`]: the provision `init` runs once a host: it admits the places of a configuration and of
//!   its key file ahead of the owner lock, and under the lock writes the principal key file, the host key and
//!   the assignment the host signs itself, each only where absent.
//! - [`lab_reset`]: the reset of a cycle's start, which empties the store's records, its watermark and the
//!   volume's local records under the owner lock, keeps the host's identity and seeds nothing.
//! - [`lab_withheld_attach`]: the attach of the volume's controller that the owner's stage runs ahead of the
//!   ownership sequence's records, with both host identifiers zero, no authority and the medium withheld. It
//!   returns a [`LabPending`], on which the sequence's connect installs its authority, once, through the
//!   admission the standing attach runs. Every end gives the controller to one stop as a [`LabHanded`], whose
//!   proven stop is a [`LabStopped`] that detaches against the proof of the registration's undo.
//!
//! Limits every record of a run under these items states: the fixture clock ran, so a lab owner's portable
//! deadlines do not advance across a restart; the listing is configured; a volume written under the fixture is
//! wiped before any use outside the lab. No such run is evidence for a trusted clock on aarch64, for expiry
//! across a restart or a takeover, or for a control plane that reports the loss of an attachment.

pub use super::config::LabListing;
pub use super::provision::lab_provision;
pub use crate::net::serving::LabStop;
pub use crate::soak::store::lab_client;
pub use crate::soak::store::lab_reset;
pub use crate::storage::device::withheld::LabHanded;
pub use crate::storage::device::withheld::LabPending;
pub use crate::storage::device::withheld::LabStopped;
pub use crate::storage::device::withheld::lab_withheld_attach;
pub use crate::storage::portable::scripted::lab_clock;
