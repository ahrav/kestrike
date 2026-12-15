//! The client interface of the measuring driver: the six operations through which the driver
//! reaches a cache. The driver reads time through [`Client::now_us`] and [`Client::unix_us`] alone,
//! and the interface names no type of a client runtime.

use std::collections::BTreeMap;

/// The answer to [`Client::get`] and [`Client::put`]. A call answered `Busy` leaves the client with
/// nothing of the request, so the driver may give the call's token to a later call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Admission {
    Admitted,
    Busy,
}

/// How an admitted request ended. A GET ends as `Hit`, `Miss`, `Refused` or `Failed`, and a PUT as
/// `Published`, `Refused` or `Failed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    Hit { metadata: Vec<u8>, body: Vec<u8> },
    Miss,
    Published,
    Refused,
    Failed,
}

/// One request that a client turn decided. `owner` is the index of the configured owner endpoint
/// that answered, counted from 0, and `None` where none did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decided {
    pub token: u64,
    pub decision: Decision,
    pub owner: Option<u64>,
}

/// A key is the tape's number. Among the requests a client holds admitted, each token names one.
///
/// The driver offers requests between two turns alone and ends a phase when every admitted
/// request has been decided. So a turn returns without waiting for a decision, or a request
/// whose time comes meanwhile is offered late; and one later turn hands over each admitted
/// request, once, or the run does not end.
pub trait Client {
    fn get(&mut self, token: u64, key: u64) -> Admission;

    /// Offers `metadata` and `body` as the object of `key`.
    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission;

    /// Runs one client turn and appends to `decided` each request the turn decided.
    fn poll(&mut self, decided: &mut Vec<Decided>);

    /// The names and whole numbers that the samples header holds as the run's members.
    fn members(&self) -> BTreeMap<String, u64>;

    /// One monotonic clock, in microseconds.
    fn now_us(&self) -> u64;

    /// The client's wall clock, in microseconds since the Unix epoch.
    fn unix_us(&self) -> u64;
}
