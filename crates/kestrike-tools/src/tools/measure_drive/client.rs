//! The client interface of the measuring driver: the eight operations through which the driver
//! reaches a cache. The driver reads time through [`Client::now_us`] and [`Client::unix_us`] alone,
//! and the interface names no type of a client runtime.

use std::collections::BTreeMap;

use super::samples::Phase;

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

/// Which of a phase's two bounds the driver stands at: ahead of the read of the phase's begin,
/// or behind the read of its end. Both stand outside the phase's span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Begin,
    End,
}

/// What a client counted as the driver stands at a phase's bound.
///
/// `port` holds six counts of the client's dataplane port, each under its own name. A count
/// is `None` where the client cannot give it: a count that is missing is never 0.
///
/// `handle` holds the client's own counters, each under the name the client gives it, as
/// [`Client::members`] names the header's members. A counter the client does not have is
/// absent from the map and never present as 0. A client that counts the GET retries that
/// fell due and were queued to be sent again, whether or not a transport then took the frame,
/// names that counter `fetch.get_retries`: the reader of a driver's
/// file states its rise over the steady phase beside each latency line, and reads no other
/// name. A phase line, whole and ahead of its line feed, holds at most
/// [`NAMED_LINE_MAX_BYTES`](super::samples::NAMED_LINE_MAX_BYTES) bytes, the most the reader
/// of a driver's file takes, so a client whose names and counts carry a line past that bound
/// stops the run at that line, of which the driver writes no byte.
///
/// `poll` names the thread that turns the client's poll, which decides whose count of the
/// poll's turns the phase line states as [`POLL_TURNS`], or states neither thread. The line
/// holds no such member where `poll` states neither thread or a runtime that gives no count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Counters {
    pub port: Port,
    pub handle: BTreeMap<String, u64>,
    pub poll: Poll,
}

/// Six counts of a client's dataplane port: the port's five allowance counts, each the count
/// of packets the port's allowance of that name held back or dropped, and the receiving
/// port's count of missed frames. Each is `None` where the client cannot give it. A phase line
/// states the six in the order of these fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Port {
    /// The allowance of inbound bandwidth.
    pub bw_in_allowance_exceeded: Option<u64>,
    /// The allowance of outbound bandwidth.
    pub bw_out_allowance_exceeded: Option<u64>,
    /// The allowance of packets a second.
    pub pps_allowance_exceeded: Option<u64>,
    /// The allowance of tracked connections.
    pub conntrack_allowance_exceeded: Option<u64>,
    /// The allowance of traffic to link-local services.
    pub linklocal_allowance_exceeded: Option<u64>,
    /// The frames the receiving port missed.
    pub rx_missed_frames: Option<u64>,
}

/// The member of a phase's opening and closing line that states the cumulative count of turns
/// of the thread that turns the client's poll, read at the line's bound: a whole number, absent
/// where the client states no thread or no count is available, and never 0 in a missing
/// count's place. It stands beside the
/// port's counts and the client's own counters and inside neither, and it is no member of the
/// header.
pub const POLL_TURNS: &str = "poll_turns";

/// The thread that turns a client's poll, as the client states it. The header's `caller` reads
/// `polling` under each variant: that word states the driver's loop of calls of
/// [`Client::poll`], which neither sleeps nor waits blocked between two calls, and says
/// nothing of which thread advances a client's runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    /// The client states neither thread, so no count of the poll's turns is its own to name:
    /// the phase line holds no [`POLL_TURNS`].
    Unstated,
    /// The driver's own thread: each call of [`Client::poll`] is one turn of the poll and
    /// nothing else turns it. The driver states its own count of those calls.
    Driver,
    /// A thread of the client's runtime: the runtime's cumulative count of that thread's turns
    /// as the client reads it at the call, or `None` where the runtime gives no count. A call of
    /// [`Client::poll`] is no turn of such a poll, so the driver's count says nothing of it.
    Runtime(Option<u64>),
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
    /// No name is [`POLL_TURNS`] either: that count belongs to a phase's bound, and the same
    /// reader refuses a header that names it. The header holds at most
    /// [`NAMED_LINE_MAX_BYTES`](super::samples::NAMED_LINE_MAX_BYTES) bytes, as a phase line
    /// does, so members whose names and numbers pass that bound stop the run ahead of the
    /// file's first byte.
    fn members(&self) -> BTreeMap<String, u64>;

    /// One monotonic clock, in microseconds, read at the call: the driver stamps a request with
    /// the reading it takes, so a time the client saved at an earlier turn is no reading. The
    /// clock goes on as the driver takes turns, with requests in flight or with none: a steady
    /// request comes due and a saturation's span ends by this clock alone. A saturation offers its
    /// next GET ahead of each turn that has a slot free, whether the client admits that GET or
    /// answers `busy`, until its span has passed or it has admitted its row budget. So under a
    /// clock that stands the phase never closes: the run takes turns without end or stops at
    /// that budget. Two
    /// readings may be equal. The clock leaves room below the top of
    /// its range for the run: the driver stops ahead of a phase whose last intended send, or the
    /// end of whose span, is a time the clock cannot read.
    fn now_us(&self) -> u64;

    /// The client's wall clock, in microseconds since the Unix epoch, read at the call: the
    /// driver reads it once, as the run starts, in the call directly behind the reading of
    /// [`Client::now_us`] that is the sample clock's zero. The header's `zero_unix_us` is that
    /// later reading, and not the wall clock at the instant the sample clock reads 0.
    fn unix_us(&self) -> u64;

    /// The client's counters at the bound `bound` of `phase`. The driver calls this once ahead
    /// of the reading that is a phase's begin and once behind the reading that is its end, the
    /// read-back's among the phases, so the call and the time it takes stand outside every
    /// phase's span, and it offers no request between the call and that reading. The call is no
    /// turn: the client decides no request in it. The driver asks the end's bound of a phase
    /// that stopped as well: the client may still hold admitted requests then, and the answer
    /// reaches no line, since a phase that stopped writes no closing line. An answer that
    /// reaches a line stands in it under the bound of a phase line that [`Counters`] states.
    ///
    /// The provided body answers each of the six counts of the port as missing, no counter of
    /// the client's own, and neither thread as the one that turns the poll, so the phase lines
    /// of a client that keeps it hold no [`POLL_TURNS`]. A client that takes its turns in
    /// [`Client::poll`] alone, as the stand-in does, answers [`Poll::Driver`] in a body of its
    /// own, and one whose runtime turns its poll on a thread of its own answers
    /// [`Poll::Runtime`].
    fn bound(&mut self, _phase: Phase, _bound: Bound) -> Counters {
        Counters {
            port: Port::default(),
            handle: BTreeMap::new(),
            poll: Poll::Unstated,
        }
    }

    /// One reading of the volume's statistics page, asked at `bound` of the saturation's span:
    /// its lines for the samples file, each without its line feed, or `None` from a client
    /// that has no volume to ask, which returns at once. A reading is the three lines of a
    /// page or the one line of a reading that gave none, in the forms the raw volume case
    /// writes, with `open` as its word at [`Bound::Begin`] and `close` at [`Bound::End`]; the
    /// driver writes the lines as given and reads none of them. It holds an answer to one, two
    /// or three lines with no line feed inside one: another answer breaks the interface and
    /// stops the run.
    ///
    /// The driver holds an answer to nothing more, so the form of the lines is the client's to
    /// keep. A client that answers gives lines that the reader of a driver's file takes: a
    /// whole group in the raw volume case's forms, each line, ahead of its line feed, inside
    /// that reader's bound of 65,536 bytes
    /// ([`NAMED_LINE_MAX_BYTES`](super::samples::NAMED_LINE_MAX_BYTES)). For an answer it
    /// cannot give in that form it gives the one line of a reading that gave none. A file
    /// whose group that reader refuses gives no line and no record for any phase.
    ///
    /// The driver asks the saturation's open ahead of the call of [`Client::bound`] that
    /// stands ahead of the phase's begin, and its close behind the call that stands behind
    /// the phase's end, so neither ask and none of the time it takes stands inside the span.
    /// That is a sentence on the two calls. It says nothing of the work a call started: the
    /// driver starts the span as the open returns, so a client that answers returns from the
    /// open only once no work it started for the open can still be served inside the span,
    /// and where it cannot establish that, it stops the run. The driver asks the close of no
    /// phase that stopped and nothing of another phase. The call is no turn: the client
    /// decides no request in it.
    ///
    /// The reader of the file states the two readings as a pair where they are consistent as
    /// the file states them, and nothing in the file shows that both are of one volume, of
    /// one owner's clock or of one run of the device's driver. So a client that answers asks
    /// one volume for both readings, stamps both on one clock, and answers a reading that
    /// gave none where it cannot.
    ///
    /// The provided body answers `None`, and the file of a client that keeps it holds no line
    /// of a page.
    fn page(&mut self, _bound: Bound) -> Option<Vec<String>> {
        None
    }
}
