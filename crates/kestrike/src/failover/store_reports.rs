//! The reader of the hosts' report records of the zone's store: it answers each host's record (`Key::Report`)
//! as the store holds it at this call's read. The record is the seal of its host writer's last commit
//! (`host::report_writer`), which the host may have followed by newer seals for a time that nothing bounds
//! (WRITER-LAG there). The reader is therefore no report source of the zone loop: it does not implement
//! `ReportSource`, whose answer is the newest report a host has sealed, and no function of the tree hands it to
//! a loop. It opens no seal and holds no report key.
//!
//! Invariants:
//!
//! - RECORD-PER-HOST: a call gives one answer for each host it was asked for, at that host's place, as it was
//!   asked: the record's bytes as the store holds them, `None` where the host has no record, and the cause
//!   where that host's read gave no answer ([`Unread`]), for no other host. A record longer than a report's
//!   longest length (`MAX_LEN`) is answered by a fresh copy of its first `MAX_LEN + 1` bytes and the buffer that
//!   held it is freed, so an answer keeps at most that many bytes of such a record, one byte more than any
//!   report has. The buffers of one call of the exchange stand until that call's answers are taken.
//! - LOST-BY-CALL: the reads go out through the exchange in the hosts' order, at most [`AT_ONCE`] to a call,
//!   each read under the exchange's own deadline and the whole call of the reader under none. Where the
//!   exchange sends one read at a time (`Exchange::at_once` reads 1), each read is a call of `Exchange::get` of
//!   its own, and a read that unwinds is that host's [`Unread::Unwound`] alone. Where the exchange takes more
//!   reads at once, a group is one call of `Exchange::get_all`, and a call that unwinds, or that answers
//!   another count of reads than it was asked, is lost whole: each host of that call reads
//!   [`Unread::Unwound`] or [`Unread::Miscounted`], and no host of another call. So an exchange that states
//!   more than one read a call and keeps the trait's default `get_all`, which sends its reads one behind the
//!   other, loses its whole call to one read that unwinds. `Exchange::get_all` owes its results in the order
//!   of its keys, which the reader does not check, and `Exchange::at_once` is read outside every catch.
//! - RECORD-AS-READ: the reader keeps nothing between two calls, so an answer is the record as this call's
//!   read found it and a failed read is never answered from an earlier one. The exchange's read is strongly
//!   consistent (`Exchange::get`), so an answer is the record's last commit at the read, and a host that is
//!   named twice in one call has two reads with no order between them.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::failover::records::Host;
use crate::failover::report::MAX_LEN;
use crate::storage::store::dynamo::{Exchange, Fault, text};
use crate::storage::store::{AT_ONCE, Item, Key};

/// Why the read of one host's record gave no answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unread {
    /// The exchange answered the read with this fault.
    Fault(Fault),
    /// The read unwound, or the call of the exchange that carried it did.
    Unwound,
    /// The call of the exchange that carried the read answered another count of reads than it was asked.
    Miscounted,
}

/// One host's record as stored, `None` where the host has none, or why its read gave no answer.
pub type Stored = Result<Option<Vec<u8>>, Unread>;

/// The reader of the hosts' report records through `exchange` (RECORD-PER-HOST).
pub struct StoredRecords<X> {
    exchange: X,
}

impl<X: Exchange> StoredRecords<X> {
    pub fn new(exchange: X) -> Self {
        Self { exchange }
    }

    /// Each host's record as the store holds it at this call's read, at the host's place in `hosts`.
    pub fn read(&mut self, hosts: &[Host]) -> Vec<Stored> {
        let at_once = self.exchange.at_once().clamp(1, AT_ONCE);
        let mut answers = Vec::with_capacity(hosts.len());
        for group in hosts.chunks(at_once) {
            let keys: Vec<String> = (group.iter())
                .map(|host| text(&Key::Report(*host)))
                .collect();
            let items = match at_once {
                1 => keys.iter().map(|key| self.one(key)).collect(),
                _ => self.all(&keys),
            };
            answers.extend(items.into_iter().map(|item| item.map(stored)));
        }
        answers
    }

    /// One read as a call of its own: an unwind of it is this read's alone (LOST-BY-CALL).
    fn one(&mut self, key: &str) -> Result<Option<Item>, Unread> {
        let read = catch_unwind(AssertUnwindSafe(|| self.exchange.get(key)));
        read.map_or(Err(Unread::Unwound), |item| item.map_err(Unread::Fault))
    }

    /// The reads of `keys` as one call of the exchange, which is lost whole where it unwinds or answers another
    /// count of reads (LOST-BY-CALL).
    fn all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Unread>> {
        let lost = |cause: Unread| keys.iter().map(|_| Err(cause.clone())).collect();
        match catch_unwind(AssertUnwindSafe(|| self.exchange.get_all(keys))) {
            Ok(items) if items.len() == keys.len() => {
                let items = items.into_iter();
                items.map(|item| item.map_err(Unread::Fault)).collect()
            }
            Ok(_) => lost(Unread::Miscounted),
            Err(_) => lost(Unread::Unwound),
        }
    }
}

/// The bytes of `item` as the reader answers them: the record where it is no longer than a report's longest
/// length, and otherwise a fresh copy of its first `MAX_LEN + 1` bytes, with the record's own buffer freed here
/// (RECORD-PER-HOST).
fn stored(item: Option<Item>) -> Option<Vec<u8>> {
    let Item { value, .. } = item?;
    Some(match value.len() > MAX_LEN {
        true => value[..=MAX_LEN].to_vec(),
        false => value,
    })
}

#[cfg(test)]
#[path = "store_reports_tests.rs"]
mod tests;
