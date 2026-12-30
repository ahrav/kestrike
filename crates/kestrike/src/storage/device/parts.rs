//! The driver submits writes above the transfer limit as consecutive parts under the command's one token.
//!
//! - PARTS-ONE-TERMINAL: a long write has one completion, delivered once the last part the device took has posted
//!   its end. Until then the device may move bytes of the command's memory, so the caller's buffer and every place
//!   the command names stay with the command.
//! - PARTS-ALL-WRITTEN: the completion reads success only where the device took every part and every part posted
//!   success, so a posted success covers each byte of a written range.
//! - POSTED-OR-UNSENT: [`PartEnd::Posted`] carries the first status other than success that a part posted. The
//!   device took every part and answered each, so the same bytes may go to the same range again.
//!   [`PartEnd::Unsent`] says that the device took only a prefix of the parts. The driver withheld the rest, so
//!   the status covers the prefix alone and the caller ends the write there.

use super::super::IO_UNIT;
use super::status::DeviceStatus;

/// What the end of one part means for its command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PartEnd {
    /// The token names a command of one transfer.
    Single,
    /// The device still holds a part of the write.
    Out,
    /// The last part ended, the device took every part, and each posted success.
    Whole,
    /// The last part ended and the device took every part. The status is the first other than success.
    Posted(DeviceStatus),
    /// The device took only a prefix of the parts, and every part of that prefix ended.
    Unsent,
}

#[derive(Debug, Clone, Copy)]
struct Long {
    token: u64,
    out: u32,
    failed: Option<DeviceStatus>,
    unsent: bool,
}

/// The long writes a driver holds at its device, at most the count [`holding`](Self::holding) reserved.
#[derive(Debug)]
pub(crate) struct Parts {
    open: Vec<Long>,
}

/// The parts a write of `len` bytes takes where one part carries at most `transfer` bytes; `transfer` is positive.
pub(crate) fn count(len: u32, transfer: u32) -> u32 {
    len.div_ceil(transfer)
}

/// The bytes of each part but the last, where `len` bytes leave in [`count`] parts of at most `most` bytes each:
/// the equal share, rounded up to whole [`IO_UNIT`]s. `most` is a positive number of whole units.
///
/// EVEN-PARTS: no part of a command above `most` holds less than half of `most`. An `st1` volume joins adjoining
/// writes of 32 KiB and more, and counts a shorter one as an operation of its own, of the 500 it gives a second.
/// Parts of a fixed length would leave such an end behind most commands.
pub(crate) fn share(len: u32, most: u32) -> u32 {
    len.div_ceil(count(len, most))
        .next_multiple_of(IO_UNIT as u32)
}

pub(crate) fn of_table(commands: u32, each: u32, long: u32) -> Option<u32> {
    let rest = commands.checked_sub(1)?;
    rest.checked_mul(each)?.checked_add(long.max(each))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shares {
    pub reads: u32,
    pub writes: u32,
    gets: u32,
    each: u32,
}

impl Shares {
    const WRITES: u32 = 16;

    /// `of` budgets `each` slots per read across `gets` reads and reserves `long + 1` slots before dividing the
    /// remaining capacity. It returns `None` when the read share is at most `gets` slots.
    pub(crate) fn of(commands: u32, (gets, each): (u32, u32), long: u32) -> Option<Self> {
        let left = commands.checked_sub(long + 1)?;
        let writes = left.saturating_sub(gets * each).max(Self::WRITES);
        let reads = left.saturating_sub(writes);
        (reads > gets).then_some(Self {
            reads,
            writes,
            gets,
            each,
        })
    }

    pub(crate) fn most(self, len: u32, part: u32, (out, free): (u32, u32)) -> u32 {
        let later = self.gets.saturating_sub(out.div_ceil(self.each) + 1);
        let room = self.reads.saturating_sub(out + later).min(free).max(1);
        let one = len.div_ceil(room).next_multiple_of(IO_UNIT as u32);
        one.max(part)
    }
}

/// The length of the parts of a write, by the rate at which the driver sends bytes of such writes.
///
/// WIDE-NEAR-FULL-RATE: an `st1` volume lends a store of operations above its steady rate, and the parts of a write
/// draw on it. A window of [`Pace::WINDOW_NS`] in which the driver sent `limit` bytes a second or more makes the
/// parts of the writes behind it hold up to twice the kind's length, and a window below it ends that. With no
/// `limit` the parts keep the kind's length.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    limit: Option<u64>,
    since: u64,
    bytes: u64,
    wide: bool,
}

impl Pace {
    pub(crate) const WINDOW_NS: u64 = 250_000_000;

    pub(crate) const fn at(limit: Option<u64>) -> Self {
        Self {
            limit,
            since: 0,
            bytes: 0,
            wide: false,
        }
    }

    /// The most bytes of one part of a write that leaves at `now_ns`, where the kind's parts hold `part` bytes.
    pub(crate) fn most(&mut self, now_ns: u64, part: u32) -> u32 {
        let Some(limit) = self.limit else {
            return part;
        };
        let elapsed = now_ns.saturating_sub(self.since);
        if elapsed >= Self::WINDOW_NS {
            let sent = u128::from(self.bytes) * 1_000_000_000;
            self.wide = sent >= u128::from(limit) * u128::from(elapsed);
            (self.since, self.bytes) = (now_ns, 0);
        }
        part << u32::from(self.wide)
    }

    /// Counts a write of `len` bytes that the device took.
    pub(crate) fn sent(&mut self, len: u32) {
        self.bytes += u64::from(len);
    }
}

impl Parts {
    /// A ledger for `most` long writes at once.
    pub(crate) fn holding(most: usize) -> Self {
        Self {
            open: Vec::with_capacity(most),
        }
    }

    /// Whether the ledger is empty.
    #[inline(always)]
    pub(crate) fn idle(&self) -> bool {
        self.open.is_empty()
    }

    /// Whether the ledger has room for one more long write.
    pub(crate) fn room(&self) -> bool {
        self.open.len() < self.open.capacity()
    }

    /// Records the long write `token` with `taken` parts at the device, one or more. `unsent` says that the driver
    /// withheld a later part of the write. The caller checked [`room`](Self::room).
    pub(crate) fn open(&mut self, token: u64, taken: u32, unsent: bool) {
        debug_assert!(taken > 0 && self.room() && !self.holds(token));
        self.open.push(Long {
            token,
            out: taken,
            failed: None,
            unsent,
        });
    }

    pub(crate) fn holds(&self, token: u64) -> bool {
        self.open.iter().any(|long| long.token == token)
    }

    /// Takes the posted end of one part of `token`'s write. `success` says whether `status` classifies as success
    /// over the part's length. The write leaves the ledger with its last part.
    pub(crate) fn ended(&mut self, token: u64, status: DeviceStatus, success: bool) -> PartEnd {
        let Some(at) = self.open.iter().position(|long| long.token == token) else {
            return PartEnd::Single;
        };
        let long = &mut self.open[at];
        if !success {
            long.failed.get_or_insert(status);
        }
        long.out = long.out.saturating_sub(1);
        if long.out > 0 {
            return PartEnd::Out;
        }
        let long = self.open.swap_remove(at);
        match (long.unsent, long.failed) {
            (true, _) => PartEnd::Unsent,
            (false, Some(status)) => PartEnd::Posted(status),
            (false, None) => PartEnd::Whole,
        }
    }

    /// Empties the ledger behind a proven stop.
    pub(crate) fn clear(&mut self) {
        self.open.clear();
    }
}
