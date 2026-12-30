//! What the former's side of a takeover on a made mark reads of its state directory: the listings of the store, and the
//! ledger's length and SHA-256. The former serves up to the fence, so nothing holds its store quiet, while the
//! successor reads a copy of it. The former's side lists the store directory twice, at the pending record that answers
//! an ask and at the first record of that stream's end, and the successor lists its copy ahead of its first store call.
//! [`unchanged`] compares the three. The ledger is read at the answers alone, so a line behind that length is one that
//! the former acknowledged behind the answer.
//!
//! Limit: equal listings show the same names and bytes at those three instants and no more.

use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::super::super::cell::boundary::closed;
use super::super::super::cell::ledger::LEDGER;
use super::super::successor::digests;

/// One file of a store directory as a record lists it: its name, and the SHA-256 of its bytes as 64 lowercase
/// hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Filed {
    name: String,
    sha256: String,
}

/// The files of one listing in the order of their names, or `None` where the store directory was not read whole.
pub(super) type Listing = Option<Vec<Filed>>;

/// `listed` lists the store of the state directory `dir`, with the reason beside a listing that was not read whole. It
/// reads under the bounds of [`digests`].
pub(super) fn listed(dir: &Path) -> (Listing, Option<String>) {
    let filed = |(name, sha256)| Filed { name, sha256 };
    match digests(dir) {
        Ok(files) => (Some(files.into_iter().map(filed).collect()), None),
        Err(why) => (None, Some(why)),
    }
}

/// The state directory's ledger as a record states it: the length of its file and the SHA-256 of those bytes, as 64
/// lowercase hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Closed {
    pub(super) bytes: u64,
    pub(super) sha256: String,
}

/// `ledger` reads the ledger of the state directory `dir`, or gives the reason why it did not read. It takes no lock: a
/// line that is being written can be cut, and no row then ends at the length.
pub(super) fn ledger(dir: &Path) -> (Option<Closed>, Option<String>) {
    match closed(&dir.join(LEDGER)) {
        Ok((bytes, sha256)) => (Some(Closed { bytes, sha256 }), None),
        Err(error) => (None, Some(format!("{:?}", error.kind()))),
    }
}

/// `stated` reads a member that can be null for a reading that failed, so an absent member alone reads as none.
pub(super) fn stated<'de, D, T>(from: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(from).map(Some)
}

/// `unchanged` holds the store to one content at three instants: `running` and `closing` are the member `store_files` of
/// the former's pending record as it answered the ask and as it first stated the stream's end, and `carried` is that
/// member of the successor's record.
///
/// # Errors
///
/// The member that holds no whole listing; and the first name, in the order of the names, whose file stands in one
/// listing alone or with another digest, with the two instants between which it changed.
pub(super) fn unchanged(running: &Value, carried: &Value, closing: &Value) -> Result<(), String> {
    let listing = |at: &str, listing: &Value| -> Result<Vec<Filed>, String> {
        let read = serde_json::from_value::<Listing>(listing.clone())
            .ok()
            .flatten();
        read.ok_or_else(|| format!("{at} holds no whole listing of the store"))
    };
    let [running, carried, closing] = [
        listing("the pending record", running)?,
        listing("the successor's record", carried)?,
        listing("the record of the stream's end", closing)?,
    ];
    let spans = [
        (&running, &carried, "the pending record and the copy"),
        (&carried, &closing, "the copy and the stream's end"),
    ];
    for (before, after, between) in spans {
        let alone = |file: &&Filed| before.contains(file) != after.contains(file);
        if let Some(changed) = before
            .iter()
            .chain(after)
            .filter(alone)
            .map(|file| &file.name)
            .min()
        {
            return Err(format!(
                "the former's store changed between {between}: {changed}"
            ));
        }
    }
    Ok(())
}
