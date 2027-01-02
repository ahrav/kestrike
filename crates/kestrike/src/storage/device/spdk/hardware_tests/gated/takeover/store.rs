//! The listings of the former's store in a takeover on a made mark. The former serves up to the fence, so nothing holds
//! its store quiet, while the successor reads a copy of it. The former's side lists the store directory twice, at the
//! pending record that answers an ask and at the first record of that stream's end, and the successor lists its copy
//! ahead of its first store call. [`unchanged`] compares the three. A listing reads one file behind the other while the
//! former serves, so it states each file's bytes as that read found them and no one instant of the store.
//!
//! Limit: equal listings show the same names and bytes at those three readings and no more.

use std::path::Path;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::super::super::cell::state::TEXT_LIMIT;
use super::super::instants::line;
use super::super::successor::{STORE_FILES, digests, filed};

/// Half of a record file. A pending record states its listing beside its other members, and has the other half for them.
const LISTED: usize = TEXT_LIMIT / 2;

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

/// `listed` lists the store of the state directory `dir` for a pending record, with the reason beside a listing that
/// was not read whole. It reads under the bounds of [`digests`]. Its rows take [`LISTED`] bytes of the record at the
/// most, so the record stays one that a reader takes.
pub(super) fn listed(dir: &Path) -> (Listing, Option<String>) {
    let filed = |(name, sha256)| Filed { name, sha256 };
    let files = match digests(dir) {
        Ok(files) => files.into_iter().map(filed).collect::<Vec<_>>(),
        Err(why) => return (None, Some(why)),
    };
    if rows(&files) > LISTED {
        let why = format!("the store directory's listing passes {LISTED} bytes of a record");
        return (None, Some(why));
    }
    (Some(files), None)
}

/// The bytes that the rows of `files` take in a record. A row's line ends in a line feed where the record has the comma
/// behind the row.
fn rows(files: &[Filed]) -> usize {
    files.iter().map(|file| line(file).len()).sum()
}

/// `stated` reads a member that can hold null, as a listing does that was not read whole, so an absent member alone reads
/// as none.
pub(super) fn stated<'de, D, T>(from: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(from).map(Some)
}

/// Whether `files` lists a store as the reader of the successor's record takes one: the names rise, and each digest is
/// whole ([`filed`]).
pub(super) fn whole(files: &[Filed]) -> bool {
    let mut last = "";
    files.iter().all(|file| {
        let ahead = std::mem::replace(&mut last, &file.name);
        filed(ahead, (&file.name, &file.sha256)).is_ok()
    })
}

/// Whether `files` is a listing that [`listed`] gives to a pending record: a [`whole`] one of no more files and of no
/// more bytes than it takes.
pub(super) fn given(files: &[Filed]) -> bool {
    whole(files) && files.len() <= STORE_FILES && rows(files) <= LISTED
}

/// `unchanged` holds the store to one content at three readings: `running` and `closing` are the member `store_files` of
/// the former's pending record as it answered the ask and as it first stated the stream's end, and `carried` is that
/// member of the successor's record.
///
/// # Errors
///
/// The member that holds no whole listing, the pending record's two under the bounds of its writer ([`given`]); and the
/// first name, in the order of the names, whose file stands in one listing alone or with another digest, with the two
/// instants between which it changed.
pub(super) fn unchanged(running: &Value, carried: &Value, closing: &Value) -> Result<(), String> {
    let listing = |at: &str, listing: &Value, takes: fn(&[Filed]) -> bool| {
        let read = serde_json::from_value::<Listing>(listing.clone())
            .ok()
            .flatten();
        (read.filter(|files| takes(files)))
            .ok_or_else(|| format!("{at} holds no whole listing of the store"))
    };
    let [running, carried, closing] = [
        listing("the pending record", running, given)?,
        listing("the successor's record", carried, whole)?,
        listing("the record of the stream's end", closing, given)?,
    ];
    let spans = [
        (&running, &carried, "the pending record and the copy"),
        (&carried, &closing, "the copy and the stream's end"),
    ];
    for (before, after, between) in spans {
        let same = before.iter().zip(after).take_while(|(a, b)| a == b).count();
        let differ = [before, after].into_iter().filter_map(|all| all.get(same));
        if let Some(changed) = differ.map(|file| &file.name).min() {
            return Err(format!(
                "the former's store changed between {between}: {changed}"
            ));
        }
    }
    Ok(())
}
