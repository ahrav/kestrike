//! The records of a planned handoff. The command `handoff` asks the owner of the cycle's last start in
//! `cell-handoff-ask.<ordinal>`, and that owner states in `cell-handoff.<ordinal>`, ahead of its request, what it asks the
//! transfer over. Once the transfer landed and that owner is gone, the command states the store that it left in the same
//! record. Every record is one line of JSON.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::super::super::cell::ledger::Line;
use super::super::successor;
use super::acts::ACTS;
use super::faults::Instant;
use crate::failover::records::ShardRecord;
use crate::net::ownership::session_of;

/// The kinds of the two records' names.
pub(super) const ASK: &str = "handoff-ask";
pub(super) const HANDOFF: &str = "handoff";

/// Whose record a line is: the start, by its ordinal and by `started`, the SHA-256 of its own record, and its tenure's
/// session. So an ask that an earlier launch left under the same ordinal and session is none of a later one's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Of {
    pub(super) form: u64,
    pub(super) run: String,
    pub(super) cycle: u64,
    pub(super) ordinal: u64,
    pub(super) started: String,
    pub(super) session: u64,
}

/// A row of the ledger: an act that the former acknowledged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Row {
    pub(super) seq: u64,
    pub(super) op: String,
    pub(super) key: u64,
    pub(super) version: u64,
}

impl From<&Line> for Row {
    fn from(line: &Line) -> Self {
        Self {
            seq: line.seq,
            op: line.op.word().to_owned(),
            key: line.key,
            version: line.version,
        }
    }
}

/// What `handoff` asks: a transfer to the instance `standby` within `limit_us` of its receipt. `boundary` is the ledger's
/// last row, which the command read under the ledger's lock and holds that lock behind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ask {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) standby: String,
    pub(super) boundary: Row,
    pub(super) limit_us: u32,
    pub(super) transfer: Option<Instant>,
}

/// A file of a store by its name and the SHA-256 of its bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct File {
    pub(super) name: String,
    pub(super) sha256: String,
}

/// `files` lists the store of the state directory `state`, as [`successor::digests`] reads it.
pub(super) fn files(state: &Path) -> Result<Vec<File>, String> {
    let read = successor::digests(state)?.into_iter();
    Ok(read.map(|(name, sha256)| File { name, sha256 }).collect())
}

/// What the owner states once its standby is named, or once an act that names it was refused for good, which `refused`
/// then tells. It repeats the ask's boundary. `tries` counts the tries of each of [`ACTS`]. `store` is null until the
/// command saw the transfer land. It then lists the store as the owner left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Handoff {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) standby: String,
    pub(super) boundary: Row,
    pub(super) tries: [u32; ACTS.len()],
    pub(super) refused: Option<String>,
    pub(super) store: Option<Vec<File>>,
}

/// `stands` holds the shard record to what a transfer of the tenure `former` to the second host left. Where it `lands`,
/// that host owns at the attempt directly above the former's and no standby is named. Where the store refused it, the former
/// still owns at its own attempt beside that standby. The checkpoint is the former's own in both. So a record that a later
/// start of either host moved is neither.
///
/// # Errors
///
/// What the record names.
pub(super) fn stands(record: &ShardRecord, former: u64, lands: bool) -> Result<(), String> {
    let attempt = record.attempts.checked_sub(u32::from(lands));
    let epoch = attempt.and_then(|attempt| attempt.checked_mul(2));
    let before = (u32::try_from(record.generation.get()).ok()).zip(epoch);
    let before = before.map(|(generation, epoch)| session_of(generation, epoch));
    let named = record.checkpoint.map(|named| named.session);
    let holds = (record.owner == successor::host()) == lands
        && record.standby == (!lands).then(successor::host)
        && before == Some(former)
        && named == Some(former);
    match holds {
        true => Ok(()),
        false => Err(format!(
            "the shard record names the owner {} at attempt {}, the standby {:?} and a checkpoint of session {named:?}: \
             that is no {} transfer of session {former}",
            record.owner.get(),
            record.attempts,
            record.standby.map(|host| host.get()),
            if lands { "landed" } else { "refused" },
        )),
    }
}
