//! The production store class: one single-region DynamoDB table, read with strongly consistent reads and written
//! with conditional writes on a `ver` attribute that every write raises by one.
//!
//! Writes create an item or replace one conditioned on `ver = expect`. A replacement fails when the item's `ver`
//! differs from `expect`.
//!
//! Replies map to outcomes by the classification the store qualification recorded for this class with one attempt
//! per request: `ConditionalCheckFailedException`, `ValidationException` and `AccessDeniedException` in a 4xx reply
//! guarantee that the write remains uncommitted ([`Outcome::NotCommitted`]). `ThrottlingException`,
//! `ProvisionedThroughputExceededException` and `RequestLimitExceeded` in a 4xx reply map to
//! [`Outcome::Throttled`]. Every other error code and every
//! timeout or transport failure of a call that may have written a request byte are unknown. The exchange makes at
//! most one attempt per call, because a retried conditional write whose first attempt committed reports
//! `ConditionalCheckFailedException`.
//!
//! The exchange reports [`Fault::Unsent`] when it can establish that the call ended before it sent the first
//! request byte. [`Outcome::Unknown`] applies only when the write request may have reached the service
//! (UNKNOWN-MAY-COMMIT in [`super::contract`]).

use super::{
    AT_ONCE, Ask, CallTimes, ITEM_LIMIT, Item, Key, Outcome, Pace, ReadFailure, Refusal, Store,
    Unavailable, Version, Write,
};
use crate::failover::records::Namespace;

/// A call that returned no success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// A code bare or after its `#` namespace: the service's code from an error reply that cannot follow a commit,
    /// or a refusal code for a write the exchange refused before sending. `classify` reads the code alone, so an
    /// exchange returns `Transport` for a coded reply that can follow a commit, such as a 5xx.
    Error(String),
    /// A timeout or a transport failure of a call that may have written a request byte, or a reply the exchange
    /// could not use. A write that ends here may have committed.
    Transport,
    /// The call ended before its first request byte: its credential refresh or its connection setup failed. An
    /// exchange returns `Unsent` on evidence that it wrote no request byte, and `Transport` for every other call
    /// fault.
    Unsent,
    /// The name that the exchange addresses stands for the table it opened no longer. What a write stored can stand on
    /// another table.
    Gone,
}

/// The `pk` prefix (`shard#`, `volume#`, `page#`, `standbys#`, `replacement#`) selects the record codec. An item holds
/// `pk`, `ver`, `val` (the record's encoded bytes) and `wid` (a 16-byte write ID per write request). An implementation
/// writes [`Write::Create`] at `ver = 1` only when `pk` is absent, and [`Write::Exact`] at `ver = expect + 1` only when
/// the item's `ver` is `expect`. An implementation sends at most one request per `get` or `write`.
pub trait Exchange {
    /// `get` returns the item at `key` from a strongly consistent read, or `None` when the table holds no item at
    /// `key`.
    fn get(&mut self, key: &str) -> Result<Option<Item>, Fault>;

    /// `get_all` applies [`Exchange::get`] to each key and returns the results in input order. An implementation
    /// may send the requests of one call concurrently. This default sends them in order.
    fn get_all(&mut self, keys: &[String]) -> Vec<Result<Option<Item>, Fault>> {
        keys.iter().map(|key| self.get(key)).collect()
    }

    /// On success, `write` derives the committed `ver` from the reply: with `ReturnValues = ALL_OLD`, the old
    /// item's `ver + 1`, or 1 when the reply carries no old item.
    fn write(&mut self, key: &str, write: &Write) -> Result<Version, Fault>;

    /// `write_all` applies [`Exchange::write`] to each element and returns the results in input order. An
    /// implementation may send the requests of one call concurrently. This default sends them in order.
    ///
    /// For an acknowledged element, an implementation may return the `ver` the element's request stores: 1 for
    /// [`Write::Create`] and `expect + 1` for [`Write::Exact`].
    fn write_all(&mut self, writes: &[(String, &Write)]) -> Vec<Result<Version, Fault>> {
        writes
            .iter()
            .map(|(key, write)| self.write(key, write))
            .collect()
    }

    /// `write_asked` is [`Exchange::write_all`] with the last element under the deadline `ask` selects, and
    /// returns that element's [`Pace`] ([`Store::write_asked`]). An exchange reports [`Pace::Silent`] only for an
    /// [`Ask::Short`] element whose result is `Err(Fault::Transport)`.
    fn write_asked(
        &mut self,
        writes: &[(String, &Write)],
        _ask: Ask,
    ) -> (Vec<Result<Version, Fault>>, Pace) {
        (self.write_all(writes), Pace::Slow)
    }

    fn request_us(&self) -> Option<u64>;

    fn call_times(&self) -> Option<CallTimes> {
        None
    }

    /// [`Dynamo`] delegates [`Store::pause`] to this method.
    fn pause(&mut self, _us: u64) -> Option<u64> {
        None
    }

    /// The client uses `at_once` to size batches for [`Store::read_all`] and [`Store::write_all`].
    fn at_once(&self) -> usize {
        AT_ONCE
    }

    fn call_bytes(&self) -> usize {
        usize::MAX
    }

    /// `limit` returns the maximum byte length of `val` for a `write` under `key`.
    fn limit(&self, _key: &str) -> usize {
        ITEM_LIMIT
    }

    /// The store-instance identity of the table the exchange read when it was built, with the contract of
    /// `Store::namespace` for that instance. An exchange that addresses its table by name keeps this value once the
    /// name stands for another table, and ends each write there [`Fault::Gone`].
    fn namespace(&self) -> Namespace;
}

/// The production class over the exchange it holds.
pub struct Dynamo<X>(pub X);

impl<X: Exchange> Store for Dynamo<X> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.read_cause(key).map_err(|_| Unavailable)
    }

    fn read_cause(&mut self, key: &Key) -> Result<Option<Item>, ReadFailure> {
        self.0.get(&text(key)).map_err(|fault| cause(&fault))
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let read = self.read_all_cause(keys).into_iter();
        read.map(|item| item.map_err(|_| Unavailable)).collect()
    }

    fn read_all_cause(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, ReadFailure>> {
        let named: Vec<String> = keys.iter().map(text).collect();
        let mut results = self.0.get_all(&named);
        if results.len() != keys.len() {
            results.clear();
        }
        let mut results = results.into_iter();
        keys.iter()
            .map(|_| match results.next() {
                Some(Ok(item)) => Ok(item),
                Some(Err(fault)) => Err(cause(&fault)),
                None => Err(ReadFailure::Other),
            })
            .collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        outcome(self.0.write(&text(key), write))
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let named = named(writes);
        outcomes(self.0.write_all(&named), writes.len())
    }

    fn write_asked(&mut self, writes: &[(Key, Write)], ask: Ask) -> (Vec<Outcome>, Pace) {
        let named = named(writes);
        let (results, pace) = self.0.write_asked(&named, ask);
        let silent = pace == Pace::Silent
            && results.len() == writes.len()
            && matches!(results.last(), Some(Err(Fault::Transport)));
        let pace = match pace {
            Pace::Silent if !silent => Pace::Slow,
            pace => pace,
        };
        (outcomes(results, writes.len()), pace)
    }

    fn call_times(&self) -> Option<CallTimes> {
        self.0.call_times()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.0.pause(us)
    }

    fn at_once(&self) -> usize {
        self.0.at_once()
    }

    fn call_bytes(&self) -> usize {
        self.0.call_bytes()
    }

    fn limit(&self, key: &Key) -> usize {
        self.0.limit(&text(key))
    }

    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

fn named(writes: &[(Key, Write)]) -> Vec<(String, &Write)> {
    writes
        .iter()
        .map(|(key, write)| (text(key), write))
        .collect()
}

fn outcomes(mut results: Vec<Result<Version, Fault>>, asked: usize) -> Vec<Outcome> {
    if results.len() != asked {
        results.clear();
    }
    let mut results = results.into_iter();
    (0..asked)
        .map(|_| results.next().map_or(Outcome::Unknown, outcome))
        .collect()
}

fn outcome(written: Result<Version, Fault>) -> Outcome {
    match written {
        Ok(version) => Outcome::Committed(version),
        Err(Fault::Error(code)) => classify(&code),
        Err(Fault::Unsent) => Outcome::NotCommitted(Refusal::Unsent),
        Err(Fault::Transport) => Outcome::Unknown,
        Err(Fault::Gone) => Outcome::Gone,
    }
}

/// A read that ended at a transport fault or before its first request byte is lost; a coded reply is the store's
/// refusal.
fn cause(fault: &Fault) -> ReadFailure {
    match fault {
        Fault::Error(_) => ReadFailure::Other,
        Fault::Transport | Fault::Unsent => ReadFailure::Lost,
        Fault::Gone => ReadFailure::Gone,
    }
}

/// Maps an error code to the outcome the store qualification recorded for it.
pub fn classify(code: &str) -> Outcome {
    match code.rsplit_once('#').map_or(code, |(_, bare)| bare) {
        "ConditionalCheckFailedException" => Outcome::NotCommitted(Refusal::Condition),
        "ValidationException" => Outcome::NotCommitted(Refusal::Rejected),
        "AccessDeniedException" => Outcome::NotCommitted(Refusal::Denied),
        "ThrottlingException"
        | "ProvisionedThroughputExceededException"
        | "RequestLimitExceeded" => Outcome::Throttled,
        _ => Outcome::Unknown,
    }
}

/// The item's `pk`.
pub fn text(key: &Key) -> String {
    match key {
        Key::Shard(shard) => format!("shard#{}", shard.get()),
        Key::Volume(volume) => format!("volume#{}", volume.as_str()),
        Key::Page(shard, page) => format!("page#{}#{page}", shard.get()),
        Key::Standbys(zone) => format!("standbys#{}", zone.0),
        Key::Replacement(shard) => format!("replacement#{}", shard.get()),
    }
}
