//! Bounded framing for one held call on a local attachment. An attachment
//! name identifies one admitted caller connection. The launcher must assign each
//! name once because serials restart on open; a retained reply must still
//! name the old attachment. A framing refusal yields no call to the volume.
//!
//! A request, little-endian at fixed offsets: the version `u32` at 0; the call's name, which is the
//! attachment `u64` at 4, the serial `u64` at 12 and the queue tag `u32` at 20; the flag word `u32` at 24
//! with the operation in its low byte (0 read, 1 write, 2 flush, 3 discard, 5 write zeroes); the length
//! `u32` at 28 and the start `u64` at 32, both in sectors of 512 bytes. The body of a write begins at 40,
//! and no other operation has one.
//!
//! A reply is laid out by the version of the request that it answers: the call's name in the same 20 bytes
//! at 0; the code word `u32` at 20, which is the number of the [`Code`], from 0 in its order, with bit 31
//! set where the count of bytes is absent and bit 30 set for a loss beside the terminal; the raw status
//! `u32` at 24; the count of bytes `u32` at 28, zero where it is absent. The body of a `Data` begins at 32.

use std::io::{self, Read};

use super::format::{BLOCK, MAX_BLOCKS, get32, get64, put32, put64};
use crate::storage::SECTOR;

#[cfg(test)]
#[path = "serve_port_tests.rs"]
mod tests;

const SECTORS_PER_BLOCK: u64 = (BLOCK / SECTOR) as u64;
pub const MAX_BODY: usize = MAX_BLOCKS * BLOCK;
/// The first word of a request, at the same place in every version. A change of either layout takes a new
/// number.
const VERSION: u32 = 1;
const ID: usize = 20;
const REQUEST: usize = 40;
const REPLY_HEADER: usize = 32;

/// The name of one admitted caller connection. No connection has the name 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attachment(pub u64);

/// The attachment, serial and queue tag identify a call together. Tags can repeat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallId {
    pub attachment: Attachment,
    pub serial: u64,
    pub tag: u32,
}

impl CallId {
    fn decode(bytes: &[u8]) -> Self {
        Self {
            attachment: Attachment(get64(bytes, 0)),
            serial: get64(bytes, 8),
            tag: get32(bytes, 16),
        }
    }

    fn encode(self, bytes: &mut [u8]) {
        put64(bytes, 0, self.attachment.0);
        put64(bytes, 8, self.serial);
        put32(bytes, 16, self.tag);
    }
}

/// The operation in the low byte of a descriptor's flags. The bits above it change neither the operation
/// nor what [`Code::Done`] says, so no [`Request`] carries them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Read,
    Write,
    Flush,
    Discard,
    WriteZeroes,
}

/// The caller's operation word and range in 512-byte sectors.
#[derive(Clone, Copy, Debug)]
pub struct Descriptor {
    pub op_flags: u32,
    pub sectors: u32,
    pub sector: u64,
}

/// The admitted attachment and its fixed size in whole blocks, supplied by the launcher.
#[derive(Clone, Copy)]
pub struct Export {
    attachment: Attachment,
    blocks: u64,
}

impl Export {
    /// Admits a nonzero attachment and nonempty size whose byte length fits in `u64`.
    pub fn new(attachment: Attachment, blocks: u64) -> Option<Self> {
        blocks.checked_mul(BLOCK as u64)?;
        (attachment.0 != 0 && blocks != 0).then_some(Self { attachment, blocks })
    }

    fn sectors(self) -> u64 {
        self.blocks * SECTORS_PER_BLOCK
    }

    /// Shapes a descriptor against this export.
    ///
    /// # Errors
    ///
    /// `Stale` names a foreign attachment or zero serial. `Shape` names an unknown
    /// operation, a flush with a length, or a range outside the aligned request bounds.
    pub fn request(self, id: CallId, descriptor: Descriptor) -> Result<Request, PortError> {
        if id.attachment != self.attachment || id.serial == 0 {
            return Err(PortError::Stale(id));
        }
        let bad = PortError::Shape(id);
        let op = match descriptor.op_flags & 0xff {
            0 => Op::Read,
            1 => Op::Write,
            2 => Op::Flush,
            3 => Op::Discard,
            5 => Op::WriteZeroes,
            _ => return Err(bad),
        };
        let sector = descriptor.sector;
        let sectors = u64::from(descriptor.sectors);
        let lba = if op == Op::Flush {
            // A flush has no range. The queue may set its unused sector to all ones.
            if sectors != 0 {
                return Err(bad);
            }
            0
        } else {
            let end = sector.checked_add(sectors).ok_or(PortError::Shape(id))?;
            // The admitted export already fits in bytes, so every sector up to its end does too.
            if end > self.sectors()
                || !sector.is_multiple_of(SECTORS_PER_BLOCK)
                || !sectors.is_multiple_of(SECTORS_PER_BLOCK)
                || sectors == 0
                || sectors > (MAX_BODY / SECTOR) as u64
            {
                return Err(bad);
            }
            sector / SECTORS_PER_BLOCK
        };
        Ok(Request {
            id,
            op,
            lba,
            bytes: descriptor.sectors as usize * SECTOR,
        })
    }
}

/// A shaped call: its name, its operation and its range. The range of a flush is empty, at block 0.
#[derive(Clone, Copy, Debug)]
pub struct Request {
    id: CallId,
    op: Op,
    lba: u64,
    bytes: usize,
}

impl Request {
    pub fn id(self) -> CallId {
        self.id
    }
    pub fn op(self) -> Op {
        self.op
    }
    pub fn lba(self) -> u64 {
        self.lba
    }
    pub fn bytes(self) -> usize {
        self.bytes
    }
}

/// The member's terminal code. `Data` names checked read bytes.
/// The member that builds the reply vouches for its code; `Reply::header` writes it unchecked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Code {
    Data,
    /// A full mutation that already survives a crash of the process or the host, and each loss of power that
    /// its device is stated to cover, whatever the flags of the call ask. For a flush, every mutation answered
    /// ahead of it: the flush adds no durability and covers no call that is still open.
    Done,
    RingFull,
    RangeFull,
    Fenced,
    Damage,
    BadRequest,
    Short,
    Failed,
    Lost,
    Uncertain,
}

/// A terminal from the member, without its body: on the wire, bytes may follow only `Data`, and the
/// member writes them. An absent count is distinct from zero bytes, and a concurrent loss does not
/// replace a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reply {
    pub id: CallId,
    pub code: Code,
    pub raw: u32,
    pub transferred: Option<u32>,
    pub loss: bool,
}

impl Reply {
    const COUNT_ABSENT: u32 = 1 << 31;
    const LOSS: u32 = 1 << 30;

    /// Writes the member's verdict and the call's full identity in little-endian fields.
    pub fn header(self) -> [u8; REPLY_HEADER] {
        let mut bytes = [0; REPLY_HEADER];
        self.id.encode(&mut bytes);
        let kind = self.code as u32
            | if self.transferred.is_none() {
                Self::COUNT_ABSENT
            } else {
                0
            };
        let kind = kind | if self.loss { Self::LOSS } else { 0 };
        put32(&mut bytes, ID, kind);
        put32(&mut bytes, 24, self.raw);
        put32(&mut bytes, 28, self.transferred.unwrap_or(0));
        bytes
    }
}

/// Why `Requests` gave no call. `Stream` with `WouldBlock` is a wait; every other one is a refusal or
/// the end of the stream.
#[derive(Debug)]
pub enum PortError {
    Space,
    /// The word that stands where a request names its version. No other field of its header was read.
    Version(u32),
    Shape(CallId),
    Stale(CallId),
    Stream(io::Error),
}

fn read_piece(input: &mut impl Read, piece: &mut [u8]) -> Result<usize, PortError> {
    match input.read(piece) {
        Ok(0) => Err(PortError::Stream(io::ErrorKind::UnexpectedEof.into())),
        Ok(n) => Ok(n),
        // An interrupted read leaves the prefix for the next turn.
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(0),
        Err(error) => Err(PortError::Stream(error)),
    }
}

/// One shaped call and its complete body. Only a write borrows body bytes.
pub struct Call<'a> {
    pub request: Request,
    pub body: &'a [u8],
}

/// An attachment's request reader. Its last serial advances only on a complete call.
pub struct Requests {
    header: [u8; REQUEST],
    body: Box<[u8; MAX_BODY]>,
    used: usize,
    export: Export,
    last: u64,
}

impl Requests {
    /// Reserves the supplied body buffer for subsequent frame turns.
    ///
    /// # Errors
    ///
    /// `Space` if the buffer length differs from `MAX_BODY`.
    pub fn open(export: Export, body: Box<[u8]>) -> Result<Self, PortError> {
        Ok(Self {
            header: [0; REQUEST],
            body: body.try_into().map_err(|_| PortError::Space)?,
            used: 0,
            export,
            last: 0,
        })
    }

    /// Reads at most one chunk of one frame into reserved memory. `None` leaves the partial frame held.
    ///
    /// # Errors
    ///
    /// `Stream` reports EOF or a read error; `WouldBlock` leaves the prefix held.
    /// `Stale` also refuses a serial at or behind the last delivered call.
    /// On `Version`, `Stale` or `Shape`, the caller must close the stream: the bytes behind the
    /// refused header can belong to its body.
    pub fn next(&mut self, input: &mut impl Read) -> Result<Option<Call<'_>>, PortError> {
        let at = self.used;
        if at < REQUEST {
            self.used += read_piece(input, &mut self.header[at..])?;
        }
        // Another version's header can be shorter, so its word is refused without a wait for the rest.
        if self.used >= 4 {
            let version = get32(&self.header, 0);
            if version != VERSION {
                return Err(PortError::Version(version));
            }
        }
        if self.used < REQUEST {
            return Ok(None);
        }
        let id = CallId::decode(&self.header[4..]);
        if id.serial <= self.last {
            return Err(PortError::Stale(id));
        }
        let descriptor = Descriptor {
            op_flags: get32(&self.header, 24),
            sectors: get32(&self.header, 28),
            sector: get64(&self.header, 32),
        };
        let request = self.export.request(id, descriptor)?;
        let len = if request.op == Op::Write {
            request.bytes()
        } else {
            0
        };
        if at >= REQUEST {
            self.used += read_piece(input, &mut self.body[at - REQUEST..len])?;
        }
        if self.used < REQUEST + len {
            return Ok(None);
        }
        self.used = 0;
        self.last = request.id.serial;
        Ok(Some(Call {
            request,
            body: &self.body[..len],
        }))
    }
}
