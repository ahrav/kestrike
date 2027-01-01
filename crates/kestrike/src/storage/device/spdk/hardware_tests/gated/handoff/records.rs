//! The records of a planned handoff. The command `handoff` asks the owner of the cycle's last start in
//! `cell-handoff-ask.<ordinal>`, and that owner states in `cell-handoff.<ordinal>`, ahead of its request, what it asks the
//! transfer over. Once that owner is gone behind its transfer, landed or faulted, and the shard record is the one that this
//! outcome leaves, the command states what the owner left in the same record. Every record is one line of JSON.

use std::path::Path;

use serde::{Deserialize, Serialize};

use super::super::super::cell::ledger::{Ledger, Line};
use super::super::super::cell::tools::sha256_of;
use super::super::instants::line;
use super::super::successor;
use super::acts::ACTS;
use super::faults::Instant;
use crate::failover::records::ShardRecord;
use crate::net::ownership::session_of;
use crate::soak::store::HOST;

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

/// What `handoff` asks: a transfer to the instance `standby` within `limit_us` of its receipt, by a request that leaves
/// ahead of the reading `ends_us` of the cell's clock. `boundary` is the ledger's last row, which the command read under the
/// ledger's lock and holds that lock behind. `transfer` is the scripted fault of the transfer's own store write, where the
/// command was given one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Ask {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) standby: String,
    pub(super) boundary: Row,
    pub(super) limit_us: u32,
    pub(super) ends_us: u64,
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

/// `rows_sha256` is the SHA-256 of the header of `ledger` and of its first `rows` rows.
pub(super) fn rows_sha256(ledger: &Ledger, rows: usize) -> String {
    let rows = ledger.lines[..rows].iter().map(line);
    let text: String = std::iter::once(line(&ledger.header)).chain(rows).collect();
    sha256_of(text.as_bytes())
}

/// What the command `handoff` found behind the owner's end: the fault that the transfer's write took, or none for a landed
/// one, the store as the owner left it, the digest of the ledger up to the boundary ([`rows_sha256`]), and that of the
/// workload which the cycle's `fill` ran under. It stands ahead of the command's line, so it does not show that the command
/// exited 0.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Left {
    pub(super) transfer: Option<Instant>,
    pub(super) store: Vec<File>,
    pub(super) ledger_sha256: String,
    pub(super) workload_sha256: String,
}

/// What the owner states once its standby is named, or once an act that names it was refused for good, which `refused`
/// then tells. It repeats the ask's boundary. `tries` counts the tries of each of [`ACTS`]. `left` is null until the
/// command saw the outcome that it asked for: a landed transfer, or what the ask's fault leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Handoff {
    #[serde(flatten)]
    pub(super) of: Of,
    pub(super) standby: String,
    pub(super) boundary: Row,
    pub(super) tries: [u32; ACTS.len()],
    pub(super) refused: Option<String>,
    pub(super) left: Option<Left>,
}

/// `landed` tells the two forms of the shard record apart that a transfer of the tenure `former` to the second host leaves.
/// In the landed one, `true`, that host owns at the attempt directly above the former's and no standby is named. In the
/// other, the first host still owns at its own attempt beside that standby. The checkpoint is the former's own in both. So
/// a record that a later start of either host moved is neither. The second form is also that of a store between the
/// designation of the standby and the transfer, so it does not show that a transfer was tried.
///
/// # Errors
///
/// What a record of neither form names.
pub(super) fn landed(record: &ShardRecord, former: u64) -> Result<bool, String> {
    let lands = record.owner == successor::host();
    let attempt = record.attempts.checked_sub(u32::from(lands));
    let epoch = attempt.and_then(|attempt| attempt.checked_mul(2));
    let before = (u32::try_from(record.generation.get()).ok()).zip(epoch);
    let before = before.map(|(generation, epoch)| session_of(generation, epoch));
    let named = record.checkpoint.map(|named| named.session);
    let holds = (lands || record.owner.get() == HOST)
        && record.standby == (!lands).then(successor::host)
        && before == Some(former)
        && named == Some(former);
    match holds {
        true => Ok(lands),
        false => Err(format!(
            "the shard record names the owner {} at attempt {}, the standby {:?} and a checkpoint of session {named:?}: \
             that is what no landed and no refused transfer of session {former} leaves",
            record.owner.get(),
            record.attempts,
            record.standby.map(|host| host.get()),
        )),
    }
}
