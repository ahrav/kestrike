//! The client interface of the measuring driver: the six operations through which the driver
//! reaches a cache. The driver reads time through [`Client::now_us`] and [`Client::unix_us`] alone,
//! and the interface names no type of a client runtime.

use std::collections::BTreeMap;

/// The answer to [`Client::get`] and [`Client::put`]. A call answered `Busy` leaves the client with
/// nothing of the request, so the driver may give the call's token to a later call.
///
/// `Busy` names a lack of room that a later turn clears: the driver offers the call again at
/// every turn until it is admitted, for as long as its phase offers calls. A client that cannot
/// serve a request admits it and hands it over as `Refused` or `Failed`, or the run does not end.
/// The saturation offers no call once its span has passed, so a GET answered `Busy` in the span's
/// last turn is not offered again, and the phase ends behind the requests the client had admitted.
#[must_use = "a call answered busy left the client with nothing of the request"]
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
/// that answered, counted from 0, and `None` where none did. `engine_us` is the instant at which
/// the client's engine admitted the request, on the clock of [`Client::now_us`], and `None` where
/// the client reports none: the driver writes it into the request's row as the client gave it,
/// less the run's zero, and holds it to no other stamp. An instant ahead of the reading that is
/// the run's zero is of no request of the run: it breaks the interface and stops the run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decided {
    pub token: u64,
    pub decision: Decision,
    pub owner: Option<u64>,
    pub engine_us: Option<u64>,
}

/// A key is the tape's number. Among the requests a client holds admitted, each token names one.
///
/// A run takes a client of its own: as the run starts the client holds no admitted request and
/// no decision to hand over, and a run that stops leaves it with the requests it had admitted, so
/// that client serves no later run.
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

    /// The names and whole numbers that the samples header holds as the run's members. No name
    /// is `no_install`, `no_digests` or `owner_unstated`: `measure-pair lines` gives those names
    /// to its lines as its own marks and refuses a header whose members name one, at any number.
    fn members(&self) -> BTreeMap<String, u64>;

    /// One monotonic clock, in microseconds, read at the call: the driver stamps a request with
    /// the reading it takes, so a time the client saved at an earlier turn is no reading. The
    /// clock goes on as the driver takes turns, with requests in flight or with none: a steady
    /// request comes due and a saturation's span ends by this clock alone, and a saturation keeps
    /// requests in flight until its span has passed, so a clock that stands while requests are in
    /// flight never ends it. Two readings may be equal. The clock leaves room below the top of
    /// its range for the run: the driver stops ahead of a phase whose last intended send, or the
    /// end of whose span, is a time the clock cannot read.
    fn now_us(&self) -> u64;

    /// The client's wall clock, in microseconds since the Unix epoch, read at the call: the
    /// driver reads it once, as the run starts, in the call directly behind the reading of
    /// [`Client::now_us`] that is the sample clock's zero. The header's `zero_unix_us` is that
    /// later reading, and not the wall clock at the instant the sample clock reads 0.
    fn unix_us(&self) -> u64;
}
