//! The report source over the zone's store: it reads each host's report record (`Key::Report`), which the
//! host's writer keeps at the host's newest seal (`host::report_writer`), and answers by the contract of
//! [`ReportSource::latest`]. It opens no seal and holds no report key.
//!
//! Invariants:
//!
//! - ANSWER-PER-HOST: a call gives one answer for each host it was asked for, at that host's place: the
//!   record's bytes as the store holds them, cut at `MAX_LEN + 1` bytes, `None` where the host has no record,
//!   and `Unreachable` where that host's read failed, and for no other host. The reads go out through the
//!   exchange the source was given, in calls of at most [`AT_ONCE`] reads, each read under the exchange's own
//!   deadline. A call of the exchange that panics, or that answers another count of reads than it was asked,
//!   reads `Unreachable` for each host of that call and for none of another. Each call and each failed read
//!   is told to the source's holder ([`Noting`]).
//! - RECORD-AS-READ: the source keeps nothing between two calls, so an answer is the record as this call's
//!   read found it and a failed read is never answered from an earlier one. The exchange's read is strongly
//!   consistent (`Exchange::get`), so a host's answers follow the order of its record's versions, the order
//!   in which the host's writer committed its seals, and the store adds no lag of its own behind a commit.

use std::panic::{AssertUnwindSafe, catch_unwind};

use crate::failover::records::Host;
use crate::failover::report::MAX_LEN;
use crate::failover::zone_loop::sources::{ReportSource, Unreachable};
use crate::storage::store::dynamo::{Exchange, Fault, text};
use crate::storage::store::{AT_ONCE, Item, Key};

/// What the source tells its holder of its reads (ANSWER-PER-HOST).
pub trait Noting {
    /// One call of the exchange returned, which sent `reads` reads.
    fn called(&mut self, reads: u64);

    /// The read of the record under the item key `key` failed with `fault`.
    fn failed(&mut self, key: &str, fault: &Fault);
}

/// The fault code a holder is told for each read of a call of the exchange that panicked.
pub const PANICKED: &str = "Panicked";

/// The report source that reads each host's report record through `exchange` and tells `noting` of its
/// calls.
pub struct StoreReports<X, R> {
    exchange: X,
    noting: R,
}

impl<X, R> StoreReports<X, R> {
    pub fn new(exchange: X, noting: R) -> Self {
        Self { exchange, noting }
    }
}

impl<X: Exchange, R: Noting> ReportSource for StoreReports<X, R> {
    fn latest(&mut self, hosts: &[Host]) -> Vec<Result<Option<Vec<u8>>, Unreachable>> {
        let at_once = self.exchange.at_once().clamp(1, AT_ONCE);
        let mut answers = Vec::with_capacity(hosts.len());
        for group in hosts.chunks(at_once) {
            let keys: Vec<String> = (group.iter())
                .map(|host| text(&Key::Report(*host)))
                .collect();
            // A panic of the call is the failure of each of its reads: it leaves every other call's answers
            // and the caller's tick as they stand.
            let call = catch_unwind(AssertUnwindSafe(|| self.exchange.get_all(&keys)));
            (self.noting).called(u64::try_from(keys.len()).unwrap_or(u64::MAX));
            let items = match call {
                Ok(items) if items.len() == keys.len() => items,
                Ok(_) => keys.iter().map(|_| Err(Fault::Transport)).collect(),
                Err(_) => (keys.iter())
                    .map(|_| Err(Fault::Error(PANICKED.to_owned())))
                    .collect(),
            };
            for (key, item) in keys.iter().zip(items) {
                answers.push(match item {
                    Ok(item) => Ok(item.map(|Item { mut value, .. }| {
                        value.truncate(MAX_LEN + 1);
                        value
                    })),
                    Err(fault) => {
                        self.noting.failed(key, &fault);
                        Err(Unreachable)
                    }
                });
            }
        }
        answers
    }
}

#[cfg(test)]
#[path = "store_reports_tests.rs"]
mod tests;
