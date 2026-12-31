//! The frame of a stream between two members, and the check that takes one in.
//!
//! Layout, little-endian at fixed offsets: the length of the body `u32` at 0, the family at 4 (4 bytes), the version `u16` at 8, the lineage at 10 (16 bytes), the sending seat `u8` at 26, the run `u64` at 27, the serial `u64` at 35, and at 43 the CRC-32C of the header ahead of it and of the body, which begins at 47.
//!
//! Only a frame that fits in each field lends its body. The seal finds damage. It proves neither who sent the frame nor that the run in it is the sender's present life.

use super::super::format::Lineage;
use crate::storage::Crc32c;

pub const FAMILY: &[u8; 4] = b"KSLK";
/// The dialler's first frame on its dial: a caller's body, and the serial is the dialler's ask.
pub const BEAT: &[u8; 4] = b"KSLD";
/// The link's own frames, a header alone, which no caller made and none is handed: an ask, whose
/// serial is its number, and the answer, whose serial names the ask.
pub const ASK: &[u8; 4] = b"KSLQ";
pub const ANSWER: &[u8; 4] = b"KSLA";
const VERSION: u16 = 1;
const PREFIX: usize = 43;
pub const HEADER: usize = PREFIX + 4;

/// The number by which the roster knows one end. A frame names its sender by it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Seat(pub u8);

/// A sending within one process run. On the wire this id stands beside the sending seat.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameId {
    pub run: u64,
    pub serial: u64,
}

/// The name of one sending and the seat that it goes to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    pub to: Seat,
    pub id: FrameId,
}

/// The field by which a frame does not fit. A length over the limit and a failed seal end the stream, since no boundary behind either can be trusted.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    OverLimit,
    Family,
    Version,
    Lineage,
    Seat,
    Seal,
    Control,
}

impl Reject {
    /// Whether the length by which the frame ends is itself in doubt.
    pub fn loses_boundary(self) -> bool {
        matches!(self, Reject::OverLimit | Reject::Seal)
    }
}

/// What one end writes into each header, and what it holds each frame against that comes in.
#[derive(Clone, Copy)]
pub struct Format {
    pub crc: Crc32c,
    pub local: Seat,
    pub lineage: Lineage,
    pub run: u64,
    pub max_body: usize,
}

/// Allocated from the run's serials; a dial beat uses its ticket serial as its ask.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub struct Ask(pub u64);

#[derive(Clone, Copy)]
pub enum Kind {
    Member,
    Beat,
    Ask,
    Answer,
}

#[derive(Clone, Copy)]
pub struct Checked {
    pub id: FrameId,
    pub kind: Kind,
}

impl Checked {
    pub fn question(self) -> Option<Ask> {
        matches!(self.kind, Kind::Beat | Kind::Ask).then_some(Ask(self.id.serial))
    }
}

pub fn next_serial(last: &mut u64) -> Option<u64> {
    *last = last.checked_add(1)?;
    Some(*last)
}

impl Format {
    pub fn ticket(self, to: Seat, serial: u64) -> Ticket {
        Ticket {
            to,
            id: FrameId {
                run: self.run,
                serial,
            },
        }
    }

    fn seal(self, prefix: &[u8], body: &[u8]) -> [u8; 4] {
        let mut crc = self.crc.start();
        crc.update(prefix);
        crc.update(body);
        crc.finish().to_le_bytes()
    }

    /// Encodes an admitted body. Its length must fit the wire's `u32` and the receiver's limit.
    pub fn header(self, family: &[u8; 4], id: FrameId, body: &[u8]) -> [u8; HEADER] {
        let mut head = [0; HEADER];
        head[..4].copy_from_slice(&(body.len() as u32).to_le_bytes());
        head[4..8].copy_from_slice(family);
        head[8..10].copy_from_slice(&VERSION.to_le_bytes());
        head[10..26].copy_from_slice(&self.lineage.0);
        head[26] = self.local.0;
        head[27..35].copy_from_slice(&id.run.to_le_bytes());
        head[35..PREFIX].copy_from_slice(&id.serial.to_le_bytes());
        let seal = self.seal(&head[..PREFIX], body);
        head[PREFIX..].copy_from_slice(&seal);
        head
    }

    pub fn extent(self, bytes: &[u8]) -> Option<Result<usize, Reject>> {
        let len = u32::from_le_bytes(*bytes.first_chunk()?) as usize;
        if len > self.max_body {
            return Some(Err(Reject::OverLimit));
        }
        (bytes.len() >= HEADER + len).then_some(Ok(HEADER + len))
    }

    pub fn whole(self, bytes: &[u8]) -> bool {
        matches!(self.extent(bytes), Some(Ok(_)))
    }

    /// Checks the fields after `extent` returns `Some(Ok(n))`. Pass exactly those first `n` bytes;
    /// `extent` owns the length check. The seal goes first: no other field, and not the length,
    /// is known to be the sender's without it.
    pub fn check(self, from: Seat, frame: &[u8]) -> Result<Checked, Reject> {
        let (head, body) = frame.split_at(HEADER);
        if head[PREFIX..] != self.seal(&head[..PREFIX], body) {
            return Err(Reject::Seal);
        }
        let kind = match &head[4..8] {
            kind if kind == FAMILY => Kind::Member,
            kind if kind == BEAT => Kind::Beat,
            kind if kind == ASK => Kind::Ask,
            kind if kind == ANSWER => Kind::Answer,
            _ => return Err(Reject::Family),
        };
        if head[8..10] != VERSION.to_le_bytes() {
            return Err(Reject::Version);
        }
        if head[10..26] != self.lineage.0 {
            return Err(Reject::Lineage);
        }
        if head[26] != from.0 {
            return Err(Reject::Seat);
        }
        let id = FrameId {
            run: u64::from_le_bytes(head[27..35].try_into().unwrap()),
            serial: u64::from_le_bytes(head[35..PREFIX].try_into().unwrap()),
        };
        if (matches!(kind, Kind::Ask | Kind::Answer) && !body.is_empty())
            || (!matches!(kind, Kind::Member) && id.serial == 0)
        {
            return Err(Reject::Control);
        }
        Ok(Checked { id, kind })
    }
}
