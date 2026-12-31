//! What a link tells its caller: why a stream ends and why an open is refused.

use crate::storage::EngineBudgetExceeded;
use std::io;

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
