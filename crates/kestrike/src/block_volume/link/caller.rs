//! What a link and its caller tell each other: the bounds of an open, what a turn hands out and leaves, and each refusal.

use super::frame::{Checked, Format, FrameId, HEADER, Kind, Reject, Seat, Ticket};
use crate::storage::EngineBudgetExceeded;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::num::NonZeroU32;

/// The receiver lends the body for the duration of its callback, not across turns.
#[derive(Debug)]
pub struct Packet<'a> {
    pub from: Seat,
    pub to: Seat,
    pub id: FrameId,
    pub body: &'a [u8],
}

/// Why a stream ends, or the sending of this end on it.
#[derive(Debug)]
pub enum Fault {
    /// A frame was rejected: on the route one behind which no next frame can be found, on a connection beside it any.
    BadFrame,
    Eof,
    Read(io::Error),
    Write(io::Error),
    /// The peer's route is another connection, which took over from this one or was kept when this one was ready.
    Superseded,
    /// This end gave up a frame that the stream had not taken whole.
    AbortedSend,
    /// A connection beside the route brought no answer to this end's ask within the bound.
    Unanswered,
    /// No serial is left for a second ask on a connection.
    NoSerial,
}

#[derive(Debug)]
pub enum Event<'a> {
    Packet(Packet<'a>),
    /// Exactly one event per rejected frame, in place of a packet.
    Rejected(Seat, Reject),
    /// The socket took all the bytes; the receiver has not necessarily read them.
    Sent(Ticket),
    /// Bytes the socket has taken so far for this ticket.
    PartialSend(Ticket, usize),
    /// A closed path did not take the frame whole. The body is returned to the caller, not replayed.
    NotSent(Ticket, usize, &'a [u8]),
    PartialInput(Seat, usize),
    /// This end sends nothing more on the route. It is not the end of the peer's input: packets
    /// that the peer sent there can still follow, and no event says that none will.
    SendsEnd(Seat, Fault),
    /// The same of a connection on trial.
    CandidateSendsEnd(Seat, Fault),
    /// The route moved to a connection that the run named here showed both ways. That is
    /// passage, and tells nothing of the run's authority or of its being the peer's present
    /// life.
    Promoted(Seat, u64),
    /// The packet that `send_now` is about to write. What becomes of it is that call's result.
    Sending(Ticket),
    /// The beat of a dial, once, ahead of its first write. It ends as `Sent` or `NotSent`.
    Dialling(Ticket),
}

/// A set of seats.
#[derive(Debug, Default)]
pub struct Seats([u64; 4]);

impl Seats {
    pub(super) fn add(&mut self, Seat(seat): Seat) {
        self.0[usize::from(seat / 64)] |= 1 << (seat % 64);
    }

    pub fn contains(&self, Seat(seat): Seat) -> bool {
        self.0[usize::from(seat / 64)] & (1 << (seat % 64)) != 0
    }

    pub fn is_empty(&self) -> bool {
        self.0 == [0; 4]
    }
}

/// What a turn leaves to the caller and to the next turn.
#[derive(Debug, Default)]
pub struct Turn {
    /// Seats with a whole frame still in the link's receive memory, including deferred arrivals.
    pub waiting: Seats,
    /// Seats with a whole frame or invalid length prefix from before the deadline still to take, since the turn's time was used, or since the prefix has no place. The next turn that has time takes them ahead of every read, and such a prefix where it has a place as well.
    pub due: Seats,
    /// Seats without a path, and seats whose route brought no whole frame for the bound, or not the answer to this end's ask, by what its last read found. The caller starts one dial to each, beside the path that it may have. A seat comes back here once a bound while that lasts and no dial to it is on trial.
    pub dial: Seats,
    /// A read brought bytes, of a whole frame or not. More of them can be there with no new word of the poller.
    pub brought: bool,
}

/// Why an open is refused. Nothing is charged then.
#[derive(Debug)]
pub enum OpenError {
    /// A seat stands in the roster twice or is the local one.
    Roster,
    /// A send queue or a read has room for no frame, or the bytes pass `usize`.
    Bounds,
    /// The budget has less left than the open charges.
    Heap(EngineBudgetExceeded),
    /// The allocator refused.
    Memory,
}

/// Why a stream is not taken on trial. It is closed then.
#[derive(Debug)]
pub enum AttachError {
    UnknownSeat,
    CandidateBusy,
    /// No instant lies one bound behind the handoff.
    Deadline,
    /// No serial is left for the ask of this connection.
    NoSerial,
    Beat(SendRefusal),
    Stream(io::Error),
}

/// Why a sending gets no ticket. Nothing of it went out.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendRefusal {
    UnknownSeat,
    Disconnected,
    OverLimit,
    Full,
    NoSerial,
}

/// Why an immediate send did not go whole: refused ahead of its name, or dropped under it.
#[derive(Debug)]
pub enum NowError {
    Refused(SendRefusal),
    Dropped(Ticket, Unsent),
}

/// What kept a named packet from going whole.
#[derive(Debug)]
pub enum Unsent {
    InProgress,
    Blocked,
    /// The stream took this many bytes. Above 0 it ends, so that no later turn completes the packet.
    Short(usize),
    Stream(io::Error),
}

/// A sole stream owner with close on drop. `prepare` makes its I/O nonblocking. It sets no
/// timeout that ends the stream: a path that is silent for the bound may be the only one that works.
pub trait Stream: Read + Write {
    fn prepare(&self) -> io::Result<()>;
}

impl Stream for TcpStream {
    fn prepare(&self) -> io::Result<()> {
        self.set_nonblocking(true)?;
        self.set_nodelay(true)
    }
}

/// The bounds of a link, fixed at its open.
#[derive(Clone, Copy)]
pub struct Limits {
    pub max_body: u32,
    pub queued: usize,
    /// One read of a route has room for this many of the longest frames and one more. How many shorter ones it brings is bounded by the caller's places and by the bytes that the receive memory holds.
    pub frames_per_turn: usize,
    /// How long reads may find no whole frame, or no answer, on a peer's route before a dial starts beside it, and the age from which a trial without an answer to this end's ask ends with the first read that finds nothing. Bytes that come at that age have the same time once more. The caller that owns the slots has to refuse a bound that does not cover a round trip by the clock of the faster host, with the turns between two reads of one connection at each end. The link knows no slot and cannot check that. Below it one sound dial after the other can end ahead of its answer. The bound has to be longer than the time between two such reads as well: where each read is full and comes a bound behind the last one, each begins the count anew, and no lost answer is ever noticed.
    pub owed_ms: NonZeroU32,
}

impl Format {
    /// Lends member data from either a trial or the route; controls have no caller body.
    pub fn hand(self, from: Seat, word: Checked, frame: &[u8], hear: &mut impl FnMut(Event<'_>)) {
        if matches!(word.kind, Kind::Member | Kind::Beat) {
            hear(Event::Packet(Packet {
                from,
                to: self.local,
                id: word.id,
                body: &frame[HEADER..],
            }));
        }
    }
}
