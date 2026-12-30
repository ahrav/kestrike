//! The witness file of a lab nomination, in the state directory of a standby's owner: the one witness that a
//! lab command of the standby's host wrote for the owner process of that directory, and that process's take
//! of it into its link's inbox, where the standby's wait reads its nominations.
//!
//! Invariants owned by this module:
//!
//! - CODEC-BYTES: the file holds one `Nominate` message of the link codec, its [`NOMINATE_LEN`] bytes and
//!   no other byte. [`witnessed`] writes what `link::encode` gives, at the link's version, and
//!   [`delivered`] takes what `link::decode` reads as a nomination, at any version the link reads, whose
//!   nomination has one layout: a file of another length or kind, of a version outside those the link
//!   reads, or one a field of which lies outside its type, is refused and stays. No build wrote a
//!   witness at an earlier version than the link's own.
//! - WHOLE-OR-EARLIER: [`witnessed`] replaces the file through the staged rename that the open file's one
//!   writer uses, so a reader finds the earlier witness or the new one, whole. It takes no lock, the owner
//!   lock least of all, which the standby's owner holds for its whole run: its caller runs one nomination at
//!   a time over a state directory, as it runs one kill at a time.
//! - KEPT-UNTIL-DELIVERED: [`delivered`] removes the file only behind a delivery into the inbox that
//!   returned true. A delivery the inbox refused, held by its other side or full, leaves the file as it
//!   stood for the next look.
//! - USED-ONCE: the look that delivered a witness removes its file in the same call, so no later look
//!   delivers that witness again. It removes the file only while the file's name still links the file it
//!   read: a nomination that replaced the file behind the read left another witness there, which no look has
//!   delivered, and that one stays. The look-up of the name and the removal are two calls, and a
//!   nomination that replaces the file between them loses its witness to the removal. No nomination
//!   reads whether its witness was taken: it waits for the witness's expiry, and the mark of its fence
//!   starts the takeover whatever witness the wait took. Where the look-up
//!   or the removal fails the call returns its error behind the delivery, and its caller looks at the file
//!   no more: a second look would deliver the same witness.
//! - NO-AUTHORITY: a witness starts a takeover sequence and decides nothing of it. The standby's wait takes
//!   a witness only while the records name its host the enrolled standby, holds its target to the shard's
//!   record and its expiry to the host's boot clock, and the sequence's first step and compare-and-swap
//!   decide. A reset of the store keeps the file, so the first look of the next waiting owner delivers
//!   a witness of an earlier run. The wait judges it as any other, by those conditions: a new seed's
//!   record can hold its target again, and a later boot's clock may not have reached its expiry. A
//!   witness that the wait so takes as live starts an attempt, which is refused with no write and no
//!   device command while the fence's mark is missing, and the next nomination replaces the file.
//!
//! An empty file is no witness and stays: [`delivered`] answers as for a state directory with no file.

use std::ffi::OsStr;
use std::io;
use std::path::Path;

use super::super::held_directory::HeldDirectory;
use super::super::host::Host;
use super::super::lock::OwnerLock;
use super::record::replaced;
use crate::failover::detect::host::Revalidated;
use crate::host::link::{self, Inbound, Inbox, Message, NOMINATE_LEN};

/// The name of the witness file in the state directory.
pub const WITNESS_NAME: &str = "witness";

/// The life of a lab witness, in microseconds of the standby host's boot clock: a nomination sets a witness's
/// expiry this far behind its reading of that clock, and the standby's owner tells its wait the same span as
/// the window of the witnesses it takes, so the wait looks for a witness twice in that span at the
/// least. The span counts from the nomination's reading ahead of the file's write: a write that takes time
/// leaves the wait less of it to take the witness in, down to none.
pub const WITNESS_US: u64 = 4_000_000;

/// Replaces the witness file of the state directory `state` with `witness`, as the link codec's `Nominate`
/// bytes (CODEC-BYTES, WHOLE-OR-EARLIER). It takes no lock and reads nothing of the directory's owner.
///
/// # Errors
///
/// The error of the state directory's open, of the removal of an earlier replacement's staging entry, and
/// of the write.
pub fn witnessed(state: &Path, witness: &Revalidated) -> io::Result<()> {
    let state = HeldDirectory::open(state)?;
    let mut bytes = [0; NOMINATE_LEN];
    let length = link::encode(&Inbound::Nominate(*witness), link::VERSION, &mut bytes);
    // Invariant: the buffer has the layout's length and the version is the link's own.
    let length = length.expect("a nomination of the link's version fits its layout's length");
    replaced(&state, OsStr::new(WITNESS_NAME), &bytes[..length])
}

/// Delivers the witness of the state directory under `lock` into `inbox` and removes its file behind a
/// delivery that returned true (KEPT-UNTIL-DELIVERED, USED-ONCE). Returns whether a witness was delivered:
/// `false` where no file stands, where the file is empty, and where the inbox refused the delivery, which
/// leaves the file. The owner of the state directory calls it, under its lock, from the thread that holds
/// the link.
///
/// # Errors
///
/// The error of the file's open, other than for a state directory with no witness file, and of its read;
/// `InvalidData` for a file that holds no nomination of the link codec, which stays (CODEC-BYTES); and,
/// behind a delivery that returned true, the error of the look-up of the file's name or of the file's
/// removal, behind which the caller looks no more (USED-ONCE).
pub fn delivered(lock: &OwnerLock, inbox: &Inbox) -> io::Result<bool> {
    let name = OsStr::new(WITNESS_NAME);
    let state = lock.directory();
    let file = match state.regular(name, false) {
        Ok(file) => file,
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    let unread = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the witness file holds no nomination",
        )
    };
    let bytes = Host::bytes_within(&file, NOMINATE_LEN as u64)?.ok_or_else(unread)?;
    if bytes.is_empty() {
        return Ok(false);
    }
    let Ok(Message::Inbound(witness @ Inbound::Nominate(_))) = link::decode(&bytes) else {
        return Err(unread());
    };
    if !inbox.deliver(witness) {
        return Ok(false);
    }
    match state.links(name, &file) {
        Ok(true) => state.unlink(name).map(|()| true),
        // The name links another file, or none: the witness that was read is gone from it already.
        Ok(false) => Ok(true),
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(error) => Err(error),
    }
}
