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
//! - [`lab_provision`]: the admission of a configuration's places and of its key file, ahead of the owner lock,
//!   and the value it returns for the two commands that run behind it under the lock. Its `write` is the
//!   provision `init` runs once a host: the principal key file, the host key and the assignment the host signs
//!   itself, each only where absent. Its `reset` is the reset of a cycle's start: it empties the store's
//!   records, its watermark and the volume's local records, keeps the host's identity and seeds nothing. A
//!   restart and a takeover run none, and it leaves the volume's bytes as they are. No
//!   item of the door resets a directory whose places were not admitted.
//!
//! Limits every record of a run under these items states: the fixture clock ran, so a lab owner's portable
//! deadlines do not advance across a restart; the listing is configured; a volume written under the fixture is
//! wiped before any use outside the lab. No such run is evidence for a trusted clock on aarch64, for expiry
//! across a restart or a takeover, or for a control plane that reports the loss of an attachment.

pub use super::config::LabListing;
pub use super::provision::lab_provision;
pub use crate::net::serving::LabStop;
pub use crate::soak::store::lab_client;
pub use crate::storage::portable::scripted::lab_clock;
