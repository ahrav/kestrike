//! What a link tells its caller: each event of a turn, why a stream ends and why an open is refused.

use super::frame::{Checked, Format, FrameId, HEADER, Kind, Reject, Seat, Ticket};
use crate::storage::EngineBudgetExceeded;
use std::io::{self, Read, Write};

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
    /// The beat of a dial, once, ahead of its first write. It ends as `Sent` or `NotSent`.
    Dialling(Ticket),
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

/// A sole stream owner with close on drop. `prepare` makes its I/O nonblocking. It sets no
/// timeout that ends the stream: a path that is silent for the bound may be the only one that works.
pub trait Stream: Read + Write {
    fn prepare(&self) -> io::Result<()>;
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
