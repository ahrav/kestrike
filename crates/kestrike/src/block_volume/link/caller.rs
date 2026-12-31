//! What a link tells its caller: why a stream ends and why an open is refused.

use crate::storage::EngineBudgetExceeded;
use std::io;

/// Why a stream ends, or the sending of this end on it.
#[derive(Debug)]
pub enum Fault {
    BadFrame,
    Eof,
    Read(io::Error),
    Write(io::Error),
    Superseded,
    AbortedSend,
    /// A connection beside the route brought no answer to this end's ask within the bound.
    Unanswered,
    /// No serial is left for a second ask on a connection.
    NoSerial,
}

/// Why an open is refused. Nothing is charged then.
#[derive(Debug)]
pub enum OpenError {
    Roster,
    Bounds,
    Heap(EngineBudgetExceeded),
    Memory,
}
