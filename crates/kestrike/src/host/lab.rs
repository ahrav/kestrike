//! The lab door: the items a lab build of the owner binary reaches beside the two gates' lab constructors. The
//! module is declared under the lab cfg alone, so no default build compiles it, and each item it names stands
//! under that cfg in the file that declares it.
//!
//! - [`lab_client`]: the client of the state directory's file store, which one host reads and writes. It
//!   refuses a mapping of another reach than `Shared` or than the one its locked directory records, takes the
//!   owner lock exclusively for its life and returns the shared view of it, so a lock has one client at a
//!   time.
//! - [`LabListing`]: the configured listing, which names the configuration's own attachment in place of a
//!   control plane's listing; `Config::listing` is its one constructor.
//! - [`LabStop`]: the guard of the process's SIGTERM and the flag its handler sets, which an incarnation reads
//!   as its stop request. Its caller installs it ahead of its first custody of a device and keeps it until its
//!   last release has ended, since the drop puts back the action the install replaced.
//! - [`lab_clock`]: the fixture clock's fixed trusted reading, for an owner and a standby alike.
//! - [`lab_provision`]: the admission of a configuration's places and of its key file, ahead of the owner lock,
//!   and the value it returns for the two commands that run behind it under the lock. Its `write` is the
//!   provision `init` runs once a host: the principal key file, the host key and the assignment the host signs
//!   itself, each only where absent. Its `reset` is the reset of a cycle's start: it empties the store's
//!   records, its watermark and the volume's local records, keeps the host's identity and seeds nothing. A
//!   restart and a takeover run none, and it leaves the volume's bytes as they are and reads none of them:
//!   the wipe of a volume ahead of a cycle is its operator's, and no code checks it. No
//!   item of the door resets a directory whose places were not admitted, by the device and inode numbers the
//!   admission read of it; the store directory and the key file's directory are resolved by their names at
//!   the reset, so a move of either behind the admission, which the same user or root can make, is not seen.
//!
//! The door is the one path to the client, the stop guard and the lab clock, whose modules are private to the
//! crate. The listing's type also stands in the public module `host::config`, and its constructor is a method
//! of the configuration, so a lab build can name both beside the door; each stands under the lab cfg there.
//!
//! Limits every record of a run under these items states: the fixture clock ran, so a lab owner's portable
//! deadlines do not advance across a restart; the listing is configured; a warm restart counts only with the
//! filled keys covered by a published checkpoint; a volume written under the fixture is wiped before any use
//! outside the lab. No such run is evidence for a trusted clock on aarch64, for expiry across a restart or a
//! takeover, or for a control plane that reports the loss of an attachment.
//!
//! The file store is the soak's, and a run's record states its three limits, which [`lab_client`] states
//! with their reasons:
//!
//! - A record file or the watermark that is bind-mounted into the store directory is not told from the
//!   directory's own files.
//! - A slot whose writeback failed can be read back from the page cache as durable by a later descriptor.
//! - A create whose directory sync failed is followed by exact writes that sync the record's file alone.
//!
//! A store request that ended unknown ends the lab cycle, and the next cycle starts with a reset.
//!
//! A reset ends the store cycle. The store ties a value read through a client, and every witness built on
//! such a value, to no cycle, and a record made behind a reset starts again at its first version, so a
//! value read ahead of a reset can match a record of the next cycle. The caller's duty follows: it discards
//! every value read through a client, and every witness built on one, ahead of the reset, and uses none
//! behind it. No code holds a caller to that duty. What the types hold is the client itself: the client
//! holds its lock's exclusive borrow for its life and the reset takes the lock exclusively, so a reset under
//! a lock whose client still lives does not compile:
//!
//! ```compile_fail,E0499
//! fn live(mut lock: kestrike::bind::OwnerLock, nvme: &kestrike::bind::NvmeBinding) {
//!     let host = kestrike::bind::Host::system();
//!     let config = std::path::Path::new("owner.conf");
//!     let (provision, _) = kestrike::host::lab::lab_provision(config, &host).unwrap();
//!     let client = kestrike::host::lab::lab_client(&mut lock, nvme);
//!     let removed = provision.reset(&mut lock);
//!     drop((client, removed));
//! }
//! ```

pub use super::config::LabListing;
pub use super::provision::lab_provision;
pub use crate::net::serving::LabStop;
pub use crate::soak::store::lab_client;
pub use crate::storage::portable::scripted::lab_clock;
