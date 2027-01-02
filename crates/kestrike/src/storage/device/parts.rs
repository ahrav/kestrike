//! The driver submits writes and reads above the transfer limit as consecutive parts under the command's one token.
//!
//! - PARTS-ONE-TERMINAL: a long write has one completion, delivered once the last part the device took has posted
//!   its end. Until then the device may move bytes of the command's memory, so the caller's buffer and every place
//!   the command names stay with the command.
//! - PARTS-ALL-WRITTEN: the completion reads success only where the device took every part and every part posted
//!   success, so a posted success covers each byte of a written range.
//! - POSTED-OR-UNSENT: [`PartEnd::Posted`] carries a status other than success that a part posted, also where the
//!   driver withheld a later part: bytes of a part that posted an error can still land, so the caller keeps the
//!   range as it does behind any posted error. The device holds no part and answered each that it took, so the same
//!   bytes may go to the same range again, except where the status deposes the owner: that owner writes nothing more,
//!   and the status says nothing of the parts that the driver sent or withheld behind it.
//!   [`PartEnd::Unsent`] says that the device took only a prefix of the parts and that each of them posted success.
//!   The driver withheld the rest, so the status covers the prefix alone and the caller ends the write there.
//! - DEPOSED-FIRST: of the statuses that the parts posted, the first that [`deposes`](DeviceStatus::deposes) goes
//!   ahead of every other, so the owner learns of its removal from the command that met it.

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
    /// The last part ended. The status is the first that deposes the owner, or, where none does, the first other
    /// than success.
    Posted(DeviceStatus),
    /// The device took only a prefix of the parts, and every part of that prefix posted success.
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

/// A write shorter than this counts on an `st1` volume as an operation of its own, of the 500 it gives a second; an adjoining
/// write of this length or more joins the one before it.
pub(crate) const JOINS_FROM: u32 = 32 << 10;

/// The bytes of each part but the last, where `len` bytes leave in [`count`] parts of at most `most` bytes each: the equal
/// share rounded up to whole [`IO_UNIT`]s, and at least the lesser of `most` and [`JOINS_FROM`]. `most` is a positive number
/// of whole units.
///
/// EVEN-PARTS: at most the last part of a command holds less than [`JOINS_FROM`], and at a `most` of 65,536 or more no part
/// does. Parts of a fixed 65,536 bytes would leave such an end behind most commands.
pub(crate) fn share(len: u32, most: u32) -> u32 {
    len.div_ceil(count(len, most))
        .next_multiple_of(IO_UNIT as u32)
        .max(most.min(JOINS_FROM))
}

/// [`fine`](Self::fine) keeps each piece of a split read at least seven eighths of `part`, since an `st1` volume
/// charges a read of 15 KB as a whole operation.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cut {
    pub(crate) parts: u32,
    one: Option<u32>,
}

impl Cut {
    pub(crate) fn at_most(len: u32, most: u32) -> Self {
        Self {
            parts: count(len, most),
            one: Some(share(len, most)),
        }
    }

    pub(crate) fn fine(len: u32, part: u32) -> Self {
        let (pages, first) = (len / IO_UNIT as u32, part / IO_UNIT as u32);
        let most = pages.saturating_sub(1) / (first - 1).max(1);
        Self {
            parts: count(len, part).min(most).max(1),
            one: None,
        }
    }

    pub(crate) fn within(len: u32, parts: u32, part: u32) -> Self {
        let one = len.div_ceil(parts).next_multiple_of(IO_UNIT as u32);
        Self::at_most(len, one.max(part))
    }

    pub(crate) fn next(self, rest: u32, left: u32) -> u32 {
        let pages = (rest / IO_UNIT as u32).div_ceil(left) * IO_UNIT as u32;
        match (self.one, left) {
            (Some(one), _) => one.min(rest),
            (None, 1) => rest,
            (None, _) => pages,
        }
    }
}

pub(crate) fn of_table(commands: u32, each: u32, long: u32) -> Option<u32> {
    let rest = commands.checked_sub(1)?;
    rest.checked_mul(each)?.checked_add(long.max(each))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shares {
    pub shared: u32,
    pub writes: u32,
    kept: u32,
    pub(crate) gets: u32,
    each: u32,
}

impl Shares {
    const WRITES: u32 = 16;

    /// The places for gets and fills where `kept` of the `commands` stay free for the long commands.
    pub(crate) fn of(commands: u32, (gets, each): (u32, u32), kept: u32) -> Option<Self> {
        let shared = commands.checked_sub(kept)?;
        let writes = shared.saturating_sub(gets * each).max(Self::WRITES);
        (shared >= gets + writes).then_some(Self {
            shared,
            writes,
            kept,
            gets,
            each,
        })
    }

    pub(crate) fn of_read(self, (standing, free): (u32, u32)) -> u32 {
        let later = self.gets.saturating_sub(standing + 1);
        free.saturating_sub(self.kept + later).clamp(1, self.each)
    }

    pub(crate) fn of_write(self, (standing, free): (u32, u32)) -> Option<u32> {
        let later = self.gets.saturating_sub(standing);
        let left = free
            .checked_sub(self.kept + later)
            .filter(|&left| left > 0)?;
        let whole = later.min(standing + 1) * (self.each - 1);
        Some(left.saturating_sub(whole).clamp(1, self.each))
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
        if !success && (long.failed).is_none_or(|kept| status.deposes() && !kept.deposes()) {
            long.failed = Some(status);
        }
        long.out = long.out.saturating_sub(1);
        if long.out > 0 {
            return PartEnd::Out;
        }
        let long = self.open.swap_remove(at);
        match (long.unsent, long.failed) {
            (_, Some(status)) => PartEnd::Posted(status),
            (true, None) => PartEnd::Unsent,
            (false, None) => PartEnd::Whole,
        }
    }

    /// Empties the ledger behind a proven stop.
    pub(crate) fn clear(&mut self) {
        self.open.clear();
    }
}
