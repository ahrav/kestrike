//! The memory of one peer's connections: the bank of a read, the queue of sends, and the controls that wait on a stream. Each has its room from the open on and allocates nothing behind it.
//!
//! The owner checks the budget before opening the banks and closes `Pass::open` while any bank holds a whole frame, so that frames leave in the order in which they came whole. A bank cannot see the other streams.

use super::caller::{Fault, OpenError};
use super::frame::{ANSWER, ASK, Ask, Format, FrameId, HEADER};
use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, Instant};

pub fn reserve<T>(n: usize) -> Result<Vec<T>, OpenError> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(n).map_err(|_| OpenError::Memory)?;
    Ok(bytes)
}

pub fn bank(n: usize) -> Result<Vec<u8>, OpenError> {
    let mut bytes = reserve(n)?;
    bytes.resize(n, 0);
    Ok(bytes)
}

pub struct Receive {
    pub bytes: Vec<u8>,
    pub start: usize,
    end: usize,
    /// Where reads end. The bytes behind it hold this end's own beat until the stream has it.
    pub limit: usize,
    /// When the last read brought bytes.
    pub seen: Option<Instant>,
    /// The first of the reads in a row that each brought bytes, and on the route no sound frame.
    /// An empty read ends the row. A bound without a read starts a new one on the next bytes.
    pub coming: Option<Instant>,
    /// Start of the first full read in the row. Any bytes qualify once the answer is late.
    full: Option<Instant>,
    /// Start of the last positive read. Its return may precede the post-read clock by a deschedule.
    sampled: Option<Instant>,
    /// The last read that found nothing, or that ended a bound of the reads that `full` counts. Behind
    /// one of the second kind the stream may still have unread bytes.
    pub dry: Option<Instant>,
    /// Only the last read can straddle a deadline. No second read can follow it under that cutoff.
    deferred: Option<(usize, Instant)>,
}

impl Receive {
    pub fn open(len: usize) -> Result<Self, OpenError> {
        Ok(Self {
            bytes: bank(len)?,
            start: 0,
            end: 0,
            limit: len,
            seen: None,
            coming: None,
            full: None,
            sampled: None,
            dry: None,
            deferred: None,
        })
    }

    pub fn reset(&mut self, bytes: &[u8]) {
        self.bytes[..bytes.len()].copy_from_slice(bytes);
        self.start = 0;
        self.end = bytes.len();
        self.coming = None;
        self.deferred = None;
    }

    pub fn due(&self) -> &[u8] {
        &self.bytes[self.start..self.deferred.map_or(self.end, |(end, _)| end)]
    }

    pub fn all(&self) -> &[u8] {
        &self.bytes[self.start..self.end]
    }

    /// The route (`self`) holds at most part of one frame, and no beat waits in `other`.
    /// The route's prefix fits in the first `other.limit` bytes, and both inputs must fit
    /// together in the first `self.limit` bytes. Each cutoff follows its bytes to the
    /// other bank. The reads in a row begin anew on both.
    pub fn exchange(&mut self, other: &mut Self) {
        self.bytes.copy_within(self.start..self.end, 0);
        let (own, theirs) = (self.all().len(), other.all().len());
        self.bytes[own..own + theirs].copy_from_slice(other.all());
        other.bytes[..own].copy_from_slice(&self.bytes[..own]);
        let held = other
            .deferred
            .map(|(end, seen)| (own + end - other.start, seen));
        let prefix = self.deferred.map(|(end, seen)| (end - self.start, seen));
        (self.start, self.end, self.deferred) = (own, own + theirs, held);
        (other.start, other.end, other.deferred) = (0, own, prefix);
        (self.coming, other.coming) = (None, None);
        (self.full, other.full) = (None, None);
        std::mem::swap(&mut self.seen, &mut other.seen);
    }

    /// Frames that a cutoff held back are ahead of a later one.
    pub fn release(&mut self, cutoff: Instant) {
        self.deferred = self.deferred.filter(|(_, seen)| *seen >= cutoff);
    }

    /// Reads once, behind the last whole frame, and lets at most `room` frames come whole: the
    /// one under way, and behind it one for each header that fits. With no room it brings a part
    /// of one frame, or says that nothing is there. Gives what is left unread.
    pub fn fill(
        &mut self,
        stream: &mut impl Read,
        room: usize,
        pass: &mut Pass,
        now: &mut impl FnMut() -> Instant,
    ) -> Result<Left, Fault> {
        if !pass.open || self.deferred.is_some() {
            return Ok(Left::Unread);
        }
        let at = now();
        if at >= pass.cutoff {
            return Ok(Left::Unread);
        }
        // The tail has no whole frame and fits below one frame's reserved span.
        self.bytes.copy_within(self.start..self.end, 0);
        self.end -= self.start;
        self.start = 0;
        let body = self
            .all()
            .first_chunk()
            .map_or(0, |n| u32::from_le_bytes(*n));
        let first = HEADER + body as usize;
        let most = (first - 1).saturating_add(room.saturating_mul(HEADER));
        let most = most.min(self.limit);
        if self.end == most {
            return Ok(Left::More);
        }
        pass.read = Some(at);
        let n = match stream.read(&mut self.bytes[self.end..most]) {
            Ok(0) => return Err(Fault::Eof),
            Ok(n) => n,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                self.coming = None;
                (self.full, self.dry) = (None, Some(at));
                return Ok(Left::Nothing);
            }
            Err(error) => return Err(Fault::Read(error)),
        };
        pass.brought = true;
        let observed = now();
        let since = |then| at.saturating_duration_since(then);
        let last = self.sampled.replace(at);
        if last.is_some_and(|last| since(last) >= pass.owed) {
            (self.coming, self.full) = (None, None);
        }
        self.coming.get_or_insert(at);
        self.seen = Some(observed);
        if observed >= pass.cutoff {
            self.deferred = Some((self.end, observed));
        }
        self.end += n;
        if self.end < most && pass.asked.is_none_or(|asked| since(asked) < pass.owed) {
            self.full = None;
        } else if since(*self.full.get_or_insert(at)) >= pass.owed {
            self.dry = Some(at);
        }
        Ok(Left::More)
    }
}

/// What a visit to a stream left there.
#[derive(Clone, Copy)]
pub enum Left {
    /// The stream said so itself.
    Nothing,
    /// More can be there: the read brought bytes, or there was no room for any.
    More,
    /// It was not read: the turn's time was used, or a whole frame waits to go ahead.
    Unread,
}

#[derive(Clone, Copy, Default)]
pub struct Entry {
    pub serial: u64,
    len: usize,
}

pub struct SendQueue {
    pub bytes: Vec<u8>,
    pub entries: Vec<Entry>,
    pub span: usize,
    pub first: usize,
    pub count: usize,
    pub sent: usize,
}

impl SendQueue {
    pub fn full(&self) -> bool {
        self.count == self.entries.len()
    }

    /// Copies an admitted frame. The caller checks that an entry is free and the frame fits its
    /// span before assigning the serial. This operation does not test admission again.
    pub fn push(&mut self, serial: u64, header: [u8; HEADER], body: &[u8]) {
        let tail = (self.first + self.count) % self.entries.len();
        let at = tail * self.span;
        self.bytes[at..at + HEADER].copy_from_slice(&header);
        self.bytes[at + HEADER..at + HEADER + body.len()].copy_from_slice(body);
        self.entries[tail] = Entry {
            serial,
            len: HEADER + body.len(),
        };
        self.count += 1;
    }

    pub fn pop(&mut self) {
        self.first = (self.first + 1) % self.entries.len();
        self.count -= 1;
        self.sent = 0;
    }

    pub fn head(&self) -> &[u8] {
        let at = self.first * self.span;
        &self.bytes[at..at + self.entries[self.first].len]
    }
}

/// One write. A stream with no room takes 0 bytes.
pub fn put(stream: &mut impl Write, bytes: &[u8]) -> Result<usize, Fault> {
    match stream.write(bytes) {
        Ok(0) => Err(Fault::Write(ErrorKind::WriteZero.into())),
        Ok(n) => Ok(n),
        Err(error) if error.kind() == ErrorKind::WouldBlock => Ok(0),
        Err(error) => Err(Fault::Write(error)),
    }
}

/// The link's own frames that wait on one stream: at most one ask of this end and one answer.
#[derive(Default)]
pub struct Control {
    /// This end's ask until the stream has taken it whole.
    pub ask: Option<Ask>,
    /// The peer's ask that is still to be answered.
    pub answer: Option<Ask>,
    /// The peer's newest ask that an answer was booked for. An older or repeated one gets none.
    pub answered: Option<Ask>,
    /// Bytes that the stream has taken of the control under way, and which of the two that is.
    pub sent: usize,
    pub answering: bool,
    /// Whether a frame waits in the queue, and whether an ask and an answer have gone ahead of it. A send at
    /// once that came back does not count: its caller may never offer it again, and an answer that goes
    /// ahead of an ask for its sake makes the peer ask anew, without end where both hosts do so.
    pub waits: bool,
    pub ahead: [bool; 2],
}

impl Control {
    /// A frame waits in the queue from here on, where none did.
    pub fn hold(&mut self) {
        if !self.waits {
            (self.waits, self.ahead) = (true, [false; 2]);
        }
    }

    /// The head of the queue went out whole. Another one waits behind it or not.
    pub fn went(&mut self, waits: bool) {
        (self.waits, self.ahead) = (waits, [false; 2]);
    }

    /// Whether the next bytes of the stream are a control's: of one that is half written, or of one
    /// whose kind has not gone ahead of the frame that waits.
    pub fn first(&self) -> bool {
        let of = |control: Option<Ask>, ahead| control.is_some() && !(self.waits && ahead);
        self.sent != 0 || of(self.ask, self.ahead[0]) || of(self.answer, self.ahead[1])
    }

    /// Books the answer to an ask of the peer. An ask that it sent again while the answer is
    /// still here takes the place of the older one, but for an answer that is half written.
    pub fn reply(&mut self, ask: Ask) {
        if self.answered.is_none_or(|last| ask > last) && !(self.answering && self.sent != 0) {
            self.answered = Some(ask);
            self.answer = Some(ask);
        }
    }

    pub fn pending(&self) -> bool {
        self.ask.is_some() || self.answer.is_some()
    }

    /// Writes at most one control. Some where it went out whole, with true for this end's ask.
    pub fn flush(
        &mut self,
        stream: &mut impl Write,
        format: Format,
    ) -> Result<Option<bool>, Fault> {
        if self.sent == 0 {
            let passed = self.waits && self.ahead[0] && self.answer.is_some();
            self.answering = self.ask.is_none() || passed;
        }
        let (slot, family) = if self.answering {
            (&mut self.answer, ANSWER)
        } else {
            (&mut self.ask, ASK)
        };
        let Some(Ask(serial)) = *slot else {
            return Ok(None);
        };
        let id = FrameId {
            run: format.run,
            serial,
        };
        let head = format.header(family, id, b"");
        self.sent += put(stream, &head[self.sent..])?;
        if self.sent == HEADER {
            *slot = None;
            self.sent = 0;
            self.ahead[usize::from(self.answering)] = true;
            return Ok(Some(!self.answering));
        }
        Ok(None)
    }
}

pub struct Path<S> {
    pub stream: S,
    pub control: Control,
}

/// What the visits of one turn share.
pub struct Pass {
    pub cutoff: Instant,
    /// How long the reads of a stream may bring no sound frame, or no answer to this end's ask, before it counts as silent. The owner sets it for the turn and holds `Receive::coming` against it.
    pub owed: Duration,
    /// No whole frame waits anywhere, so a stream may be read.
    pub open: bool,
    /// When this end asked on the stream under way, where that is the route and owes the answer.
    pub asked: Option<Instant>,
    /// The clock ahead of the last read of the peer under way.
    pub read: Option<Instant>,
    pub brought: bool,
}
