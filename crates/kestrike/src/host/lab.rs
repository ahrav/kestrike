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
//!
//! Limits every record of a run under these items states: the fixture clock ran, so a lab owner's portable
//! deadlines do not advance across a restart; the listing is configured; a volume written under the fixture is
//! wiped before any use outside the lab. No such run is evidence for a trusted clock on aarch64, for expiry
//! across a restart or a takeover, or for a control plane that reports the loss of an attachment.

pub use super::config::LabListing;
pub use crate::net::serving::LabStop;
pub use crate::soak::store::lab_client;
pub use crate::storage::portable::scripted::lab_clock;
