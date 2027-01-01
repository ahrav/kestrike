//! The lab door: the items a lab build of the owner binary reaches beside the two gates' lab constructors. The
//! module is declared under the lab cfg alone, so no default build compiles it, and each item it names stands
//! under that cfg in the file that declares it.
//!
//! - [`lab_store`], [`lab_seed`], [`lab_layout`], [`lab_mapped`] and [`lab_paged`]: the owner's store session over the store its caller built
//!   and hands in, the one two owner hosts read. `lab_store` opens the session's client under the watermark
//!   log of the locked state directory. It refuses a mapping of a single reach that this build's device
//!   acceptance does not serve, and one that is not the one
//!   its locked directory records, takes the owner lock exclusively for the client's life and returns the
//!   shared view of it, so a lock has one client at a time; it records no watermark, and over a state
//!   directory with no log it is refused. The lock keeps another process of this host off the log only
//!   while the state directory's `bind.lock` entry stays bound to the file the lock was taken on, from the
//!   acquisition's open until no guard of the lock is held, which is the caller's to hold and held by no
//!   type; the store's own conditional writes are what two hosts share.
//!   Each request of the session's client takes at least the microseconds that its caller gives, on the thread that
//!   makes it: the key `store_call_us` of the configuration. A start makes requests on the owner's thread ahead of
//!   its lane and behind the lane's end, in its role reads, its sequence and its park. While the owner serves, the
//!   thread `store-lane` holds the client and makes every request. `lab_seed` is the seed of a cycle's start, behind the reset: it
//!   opens over the watermark log the reset recorded and creates the volume's record and the shard's, with
//!   the host number it is given as the shard's owner. `lab_layout` sends the store one read of the volume's record and returns
//!   its layout, with no client, no watermark and no lock, for a plan ahead of the lock. `lab_mapped` asks
//!   the seed's three mapping refusals alone, under the lock and with no log and no store read, for the
//!   seed word, which asks them ahead of its reset's first removal. `lab_paged` asks whether the seed's
//!   keys have coverage pages that the shard record's create admits, with no request and no lock, for the
//!   seed word ahead of the lock.
//! - [`lab_shard`]: one read of the record of the cell's one shard through the store its caller built,
//!   with no client, no watermark and no lock: its version, the owner it names, its attempt counter and
//!   its active volume, held to the shard of its key and to the store read,
//!   for the word `shard`, which runs beside a unit's child and writes nothing.
//! - [`lab_nominate`]: the nomination of a standby on a lab pair's second owner host, beside that host's
//!   waiting owner: the reconciler's three standby writes through the reconciler's own functions, under the
//!   standby gate its caller passes, over the store its caller built and hands in, the witness of the
//!   nomination as a file of the standby's state directory, and, once that witness expired,
//!   the takeover fence of the owner the shard's record names, through the
//!   reconciler's own functions in the zone loop's order: the end of that owner's attach entry and,
//!   behind two listings stated from the configured listing a settle time apart, its mark. It takes no
//!   owner lock and works under a watermark log of its own, which it records empty at its start.
//! - [`lab_unlocked_assignment`]: the verified assignment of a state directory, read under no owner lock
//!   through the function the lock's own read calls, so the directory's check, the private reads of the host
//!   key and of the assignment and the tag's verification are the lock's. It is the read of a nomination,
//!   which runs beside the standby's owner while that owner holds the lock, and it returns the verified
//!   assignment alone.
//! - [`lab_recorded`]: the children of a state directory's supervisor record under the rule of the
//!   kill's reader, whether the record's last start line reads as the last of them, and the open file's
//!   bytes, through one hold of the directory, for the two words of an
//!   orderly owner change, which ask the unit by what they read.
//! - [`LabListing`]: the configured listing, which names the configuration's own attachment in place of a
//!   control plane's listing; `Config::listing` is its one constructor.
//! - [`LabStop`]: the guard of the process's SIGTERM and the flag its handler sets, which an incarnation reads
//!   as its stop request. Its caller installs it ahead of its first custody of a device and keeps it until its
//!   last release has ended: the drop tries to put back the action the install replaced and reports no
//!   failure. Where that took effect, a later SIGTERM meets that action, whatever it was: the default one
//!   ends the process where it stands once a thread has the signal open, and a handler runs, the close
//!   handler among them where an earlier guard's refused restore left it, which still sets the request word.
//! - [`lab_clock`]: the fixture clock's fixed trusted reading, for an owner and a standby alike. A lab owner
//!   reads it where the key `clock` of its configuration reads `fixture` or is absent. Where the key reads
//!   `segment`, the owner binary builds its two providers from `SegmentV2`, which is no item of this door:
//!   it is the production reader, public under `storage::portable`.
//! - [`lab_provision`]: the admission of a configuration's places and of its key file, ahead of the owner lock,
//!   and the value it returns for the two commands that run behind it under the lock. Its `write` is the
//!   provision `init` runs once a host: the principal key file, the host key and the assignment the host signs
//!   itself, each only where absent. Its `reset` is the reset of a cycle's start: it removes the store
//!   session's watermark log and the volume's local records, empties the file store's directory, empties in
//!   place the supervisor's record, the open file and the registrant file where they stand, records the
//!   session's empty watermark last, the log's first record, so a host that seeds nothing opens its
//!   session behind its reset, keeps the host's identity and seeds no record of the store; the seed is
//!   `lab_seed`, which the binary's `reset --config FILE fresh` runs behind it under the same lock. A
//!   restart and a takeover run none, and it leaves the volume's bytes as they are and reads none of them:
//!   the wipe of a volume ahead of a cycle is its operator's, and no code checks it. The
//!   provision holds the admitted
//!   state directory by a descriptor from its admission on and compares the lock's directory with it, so no
//!   item of the door writes or resets under another state directory's lock. Where a store directory stood
//!   at the admission, a reset compares the directory under the store's name with the identity the admission
//!   read of it and removes nothing under another one; a store directory made where none stood was judged
//!   against no place. In either, and among the local records, a reset removes no entry that is the
//!   configuration or the key file under another name: it compares each entry it is about to remove with
//!   both, by device and inode, ahead of its first removal. The store directory and the key
//!   file's directory are resolved by name at
//!   the reset, so a move of either behind the reset's comparison, which the same user or root can make, is
//!   not seen.
//! - [`lab_withheld_attach`]: the attach of the volume's controller that the owner's stage runs ahead of the
//!   ownership sequence's records. It resets and connects this host's own controller, with both host identifiers
//!   zero, no authority and the medium withheld, and sends no reservation command and no read or write (the
//!   WITHHELD invariant of `storage::device::spdk::withheld`). It connects only under the bound claim of the
//!   device entry, which the stage takes ahead of the environment's initialization
//!   (`storage::device::BoundClaim::acquire`): under the device lock the PCI pair and the mark of the function
//!   at the recorded address read as the entry's, and the mark is the one the entry's bind recorded of the
//!   instance it bound. A record of mappings format 5, which a bind writes, holds that mark. The claim of an
//!   entry of a record of format 4, which holds none, is refused ahead of every lock and native call, so no
//!   stage reaches the attach over such a record. The claim is no item of the door: it holds a device lock
//!   and gives no access to the device. It
//!   returns a [`LabPending`], on which the sequence's connect installs its authority, once, through the
//!   admission the standing attach runs. Every end gives the controller to one stop as a [`LabHanded`], whose
//!   proven stop is a [`LabStopped`] that detaches against the proof of the registration's undo.
//!   The handle's `check` records the verified registration's range, and an install on a handle that recorded
//!   none refuses as not verified, whatever the registration's own state.
//!   The door re-exports neither the value an unproven stop returns nor its cause's type: a caller binds that
//!   value by inference and reads its cause through `Display`.
//!
//! In the tree as it stands the door is the one path to the store session's six functions, the read of
//! the assignment under no lock, the read of a state directory's supervisor record, the
//! nomination, the stop guard, the lab clock and the withheld attach with its three types, whose
//! modules are private to the crate. The closed-gates rule reads the items' names and this file's contents, so
//! it holds the door's re-exports and not that no other path exists: a public glob re-export of one of those
//! modules or of this one, and a wider visibility of `host::owner_store`, of `net::serving` or of the withheld
//! attach's module, would give an item a
//! second public path and pass the rule. The listing's type also stands in the public module `host::config`,
//! and its constructor is a method of the configuration, so a lab build can name both beside the door; each
//! stands under the lab cfg there.
//!
//! Limits every record of a run under these items states: which clock ran, by the line in which the owner's
//! start names the clock source it loaded, `fixture` where its file holds no `clock` line; the listing is
//! configured; a warm restart counts only with the filled keys covered by a published checkpoint. Under the
//! fixture a lab owner's portable deadlines do not advance across a restart, and a volume written under it
//! is wiped before any use outside the lab. No run under the fixture is evidence for a trusted clock or for
//! expiry across a restart or a takeover, and no run under these items is evidence for a control plane that
//! reports the loss of an attachment.
//!
//! The limit of a nomination's fence, which every record of a lab takeover states in these words: the
//! fence's mark is a lab command's; no detach was asked of a control plane; the former owner's instance
//! kept its attachment; the listings behind the mark were stated and not read; what stood between the
//! former owner and the volume was its end and the device's reservation, which was the former owner's own
//! until the next start's preempt; no run under it is evidence for the fence, for a control plane's detach,
//! or for FENCE-EXCLUSION or FENCE-RETENTION of docs/storage-assumptions.md.
//!
//! The wipe holds inside the lab as well, wherever the provider changes. A lab owner reads `SegmentV2` where
//! the key `clock` of its configuration reads `segment`, the soak's bound run reads it in every build, and
//! no record names the provider that wrote a deadline. A root carries the clock contract of its generation,
//! whose provider field names `SegmentV2` under every writer, and no load judges those bytes: a checkpoint
//! carries no contract of its writer, and the warm conversion compares the local contract's own encoding
//! with the local contract. The one check of a provider is the attachment's, which refuses a provider whose
//! scale is another than the local contract's (`AttachError::ClockScale`) and tells no provider of that
//! scale from another. So every tenure that loads a retained checkpoint and its suffixes, a restart's, a
//! takeover's or another program's over the same state directory, must read under the provider that wrote
//! them, which no code checks: a new cycle is the rule for it, the wipe of the volume with, for one
//! owner, the emptying of the table's records of the volume and the seed behind the `reset`, and for
//! several owners of one drive the `reset`, which empties their file store. That covers a
//! deadline a newer checkpoint carries over from an older one. What a load under the other provider does
//! stands behind that load's own clock checks, which come ahead of every entry: an untrusted reading, a
//! reading wider than the host's bound and a load with no monotonic sample ahead of its reading each refuse,
//! for its clock, a warm load that may hold a present pair, in an entry the replay kept or dropped or on a
//! failed or lost data unit, and no other load, since the conversion omits an absent pair at every
//! reading. On aarch64 `SegmentV2` reads untrusted wherever the attempt that supplied its snapshot found the
//! segment's writer to be no audited build (`AUDITED_WRITERS`). The writer is judged at that attempt: a
//! reader can use an ordered snapshot again for under 100 ms with no new check of the writer's process, so
//! it can read trusted just behind a change of the writer. Past those checks a `SegmentV2` reader holds the
//! fixture's deadlines, which lie
//! within one lifetime of the fixture's fixed instant, against its own reading: where that reading's earliest
//! bound has reached such a deadline, as a trusted reading of the true time has, it omits the entry from its
//! warm load as expired, with no refusal. Past the same checks the lab clock refuses, as a backward step,
//! each pair that was written from an earliest bound later than the lab clock's latest bound, as every pair
//! is that `SegmentV2` wrote from a trusted reading of the true time. Where its condition holds, neither
//! direction extends an entry's life. No load detects the change of provider, whichever of these it
//! answers: a change of provider, a change of the word of the key `clock` over a kept volume among them, and
//! a volume whose history is not known, start on a wiped volume and an emptied store.
//!
//! Before each cycle, the operator wipes the volume's entire metadata prefix.
//!
//! A store request that ended unknown ends the lab cycle, and the next cycle starts with a reset.
//!
//! A reset ends the store cycle. The store ties a value read through a client, and every witness built on
//! such a value, to no cycle, and a record made behind a reset and the cell's emptying of the table's
//! records, which a reset does not do, starts again at its first version, so a value read ahead of a reset
//! can match a record of the next cycle. The caller's duty follows: it discards
//! every value read through a client, and every witness built on one, ahead of the reset, and uses none
//! behind it. No code holds a caller to that duty. What the types hold is the client itself: the client
//! holds its lock's exclusive borrow for its life and the reset takes the lock exclusively, so a reset under
//! a lock whose client still lives does not compile:
//!
//! ```compile_fail,E0499
//! fn live<S: kestrike::storage::store::Store + Send>(
//!     mut lock: kestrike::bind::OwnerLock,
//!     nvme: &kestrike::bind::NvmeBinding,
//!     store: S,
//! ) {
//!     let host = kestrike::bind::Host::system();
//!     let config = std::path::Path::new("owner.conf");
//!     let (provision, _) = kestrike::host::lab::lab_provision(config, &host).unwrap();
//!     let Ok((_, client, _)) = kestrike::host::lab::lab_store(&mut lock, nvme, store, 0) else {
//!         return;
//!     };
//!     let removed = provision.reset(&mut lock);
//!     drop((client, removed));
//! }
//! ```

pub use super::config::LabListing;
pub use super::nominate::lab_nominate;
pub use super::owner_store::lab_layout;
pub use super::owner_store::lab_mapped;
pub use super::owner_store::lab_paged;
pub use super::owner_store::lab_seed;
pub use super::owner_store::lab_shard;
pub use super::owner_store::lab_store;
pub use super::provision::lab_provision;
pub use crate::bind::authority::lab_unlocked_assignment;
pub use crate::bind::supervise::reader::lab_recorded;
pub use crate::net::serving::LabStop;
pub use crate::soak::store::LabRangesStore;
pub use crate::storage::device::held::LabHeldDrive;
pub use crate::storage::device::withheld::LabHanded;
pub use crate::storage::device::withheld::LabPending;
pub use crate::storage::device::withheld::LabStopped;
pub use crate::storage::device::withheld::lab_withheld_attach;
pub use crate::storage::portable::scripted::lab_clock;
