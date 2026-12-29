//! After a whole read of a GET verifies, the volume may write the read's verified bytes back to the units it read them from. No attach turns that on: [`Volume::refresh_every`] and [`Volume::refresh_counted`] are its switches.
//!
//! The sizing guide records, under "On a local NVMe device", that a local drive can read a volume at 0.6 to 0.9 of its rate once the volume was read some 50 to 200 times since its bytes were written, that writing the bytes anew brought the rate back, and that the owner leaves an object at its place however often it is read. A refresh is that write for the places reads return to: it changes no byte of the device and no record of the storage.
//!
//! - REFRESH-VERIFIED: A refresh writes only bytes that the volume's own verification passed. It is taken for a read that is *whole*, one whose single command carries its record from the record's first byte, the copy into the write's buffer is made at that command's terminal, from the bytes the verification then reads, which nothing writes between the terminal and their hand-off, and the write is sent only once the header's and the last chunk's verification set the read `Complete`. The write covers the bytes the command read, from the record's first byte: the record, and behind its end the bytes up to the command's end, which go back as they were read and which no read exposes. A read that fails a check returns the buffer to its pool with no write.
//! - REFRESH-RIGHT: A refresh holds one right of its own in its object's slot count from ahead of its submit to its terminal or a definite refusal. The submit takes it while the read's right is still counted, so the count is positive at the take, and service returns an extent only at a zero count: an eviction or an invalidation that retires the object while the write is outstanding keeps the extent until the write ended, as it does for a read. A submit whose driver call unwinds leaves the right and the write slot counted for the volume's life, so that extent never returns.
//! - REFRESH-ROOM: A refresh takes one receive-write buffer and one slot of the write share, counted in `write_held`, and is taken only while the write room holds [`ROOM`] slots or more, the pool holds a free buffer, no joined run or staged metadata command waits, the volume is open and live, payload writes are admitted, the serving authority admits a fill, fewer than [`MOST`] refreshes are outstanding and no other read's refresh waits for its verification. A refresh that finds none of that is skipped, and its read is as any other.
//! - REFRESH-SILENT: A refresh's token maps to `Owner::Refresh`. Its terminal releases the write slot and the right, returns the buffer to its pool and counts `refresh_ended`. A `Failed` terminal also counts `refresh_failed` and ends refreshes for the tenure: the units then hold the bytes they held, the bytes written, or what the device left of a failed write, and every later read of them verifies as every read does. No read event, read counter or write-set counter moves for a refresh.
//! - Which read: under [`Volume::refresh_every`] a draw from the count of whole reads considered picks one in `every`, with no word kept for a slot, so an object is refreshed about once for each `every` of its own reads; under [`Volume::refresh_counted`] a count kept for each slot picks the read that is the `every`th of its object since the object's last pick, or the object's first read behind it that finds room. The counts are a vector the switch allocates, outside the engine's charge.

use std::sync::atomic::Ordering;

use super::super::allocation::AllocationId;
use super::super::device::{Buffer, Disk, PoolKind, Rejected, Terminal};
use super::super::lease::release_right;
use super::super::os::Platform;
use super::super::word;
use super::attach::{Owner, Volume, map_token};
use super::read::ReadOp;
use super::tick::{WithdrawOnUnwind, lost};

/// The most refresh writes outstanding at once.
pub(super) const MOST: u32 = 2;

/// The write slots a refresh leaves to the fills: it is taken only while the write room holds this many.
const ROOM: u32 = 2;

/// The kind of pool a refresh takes its buffer from.
pub(super) const POOL: PoolKind = PoolKind::ReceiveWrite;

#[derive(Debug)]
pub(super) struct Refreshing<'a> {
    /// One whole read in `every` is refreshed, and none at zero, which a switch back to off leaves while a write is outstanding.
    every: u32,
    /// The whole reads considered so far: the draw's input.
    considered: u64,
    /// Under [`Volume::refresh_counted`], for each object slot the incarnation its count is of, in the high half, and that incarnation's whole reads since its last pick; `None` under the draw of [`Volume::refresh_every`].
    counts: Option<Box<[u64]>>,
    /// The read a refresh was picked for, the buffer that holds the copy of its command's bytes and their count, from the read command's terminal until its verification ended; one at a time.
    pub(super) pending: Option<(ReadOp, Buffer<'a>, u32)>,
    /// The object of each refresh write outstanding, whose right the write holds: a write's token names its place here.
    rights: [Option<AllocationId>; MOST as usize],
    /// A refresh's `Failed` terminal sets `failed`, which ends refreshes for the tenure.
    failed: bool,
}

impl<'a> Refreshing<'a> {
    /// Takes the copy of the refresh picked for `op`, with its length, where one is pending for that read.
    pub(super) fn pending_of(&mut self, op: ReadOp) -> Option<(Buffer<'a>, u32)> {
        match self.pending {
            Some((of, _, _)) if of == op => (self.pending.take()).map(|(_, copy, len)| (copy, len)),
            _ => None,
        }
    }

    /// Whether the whole read of `id` that just arrived is refreshed, on a volume whose REFRESH-ROOM holds or does not, by `room`.
    /// Under the count every call counts its read, and a read that is due with no room, with another read's refresh pending or with [`MOST`] writes out leaves its object due, so the object's next read with room is picked.
    /// The draw is SplitMix64's output function over the count of whole reads considered with room, reduced to `every`: the picks of a volume repeat from run to run and follow no period of its reads.
    pub(super) fn picks(&mut self, id: AllocationId, room: bool) -> bool {
        if self.every == 0 || self.failed {
            return false;
        }
        let room = room && self.pending.is_none() && self.rights.iter().any(Option::is_none);
        let Some(counts) = self.counts.as_mut() else {
            if !room {
                return false;
            }
            self.considered = self.considered.wrapping_add(1);
            let mut z = self.considered.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            return (z ^ (z >> 31)).is_multiple_of(u64::from(self.every));
        };
        let Some(word) = counts.get_mut(id.slot().0) else {
            return false;
        };
        let of = u64::from(id.incarnation()) << 32;
        let count = if *word & !u64::from(u32::MAX) == of {
            (*word as u32).saturating_add(1)
        } else {
            1
        };
        let picked = room && count >= self.every;
        *word = of | u64::from(if picked { 0 } else { count });
        picked
    }
}

impl<'a, P: Platform, D: Disk> Volume<'_, 'a, P, D> {
    /// Turns refreshes on at one whole read in `every`, picked by a draw with no word kept for a slot, or off at an `every` of zero. A refresh outstanding at the call keeps its slot and its right to its terminal.
    pub fn refresh_every(&mut self, every: u32) {
        self.refresh(every, false);
    }

    /// Turns refreshes on at the `every`th whole read of each object since the object's last pick, or since its slot took it, by a count kept for each slot; off at an `every` of zero.
    pub fn refresh_counted(&mut self, every: u32) {
        self.refresh(every, true);
    }

    fn refresh(&mut self, every: u32, counted: bool) {
        let slots = self.storage.pool().records().len();
        let counts = (counted && every > 0).then(|| vec![0; slots].into_boxed_slice());
        match self.refreshing.as_mut() {
            Some(refreshing) => {
                refreshing.every = every;
                refreshing.considered = 0;
                refreshing.counts = counts;
                if every == 0 {
                    // The buffer of a read picked ahead of the switch returns to its pool, so that read sends no write.
                    refreshing.pending = None;
                }
            }
            None if every > 0 => {
                self.refreshing = Some(Refreshing {
                    every,
                    considered: 0,
                    counts,
                    pending: None,
                    rights: [None; MOST as usize],
                    failed: false,
                });
            }
            None => {}
        }
    }

    /// Whether a refresh of `len` bytes may be submitted now, by REFRESH-ROOM's conditions of the volume: its state and its write room.
    #[inline]
    pub(super) fn refresh_room(&self, len: u32) -> bool {
        self.refreshing.is_some()
            && !self.closed
            && !self.lost
            && len <= self.write_max
            && self.open_runs.is_empty()
            && self.metadata.staged == 0
            && self.metadata.is_open()
            && self.write_room() >= ROOM
    }

    /// [`refresh_room`](Self::refresh_room) with a free buffer of [`POOL`] beside it: what a pick asks, ahead of the buffer it takes.
    #[inline]
    pub(super) fn refresh_pick_room(&self) -> bool {
        self.refresh_room(0) && self.table.pools().pool(POOL).free_count() > 0
    }

    /// Submits the refresh write of `buffer`'s first `len` bytes to the units from `start_unit`, for the object `id` whose read's right is still counted (REFRESH-RIGHT). Returns whether the table accepted it; every other outcome returns the buffer to its pool with nothing held.
    #[inline(never)]
    pub(super) fn submit_refresh(
        &mut self,
        id: AllocationId,
        buffer: Buffer<'a>,
        start_unit: u64,
        len: u32,
    ) -> bool {
        let fill = crate::failover::serving::Operation::Fill;
        let range = if self.refresh_room(len)
            && (self.admit_authority(fill, self.serving_token())).is_ok()
        {
            self.descriptor.device_range(start_unit, 0, len)
        } else {
            None
        };
        // The place of the write's right: `picks` left one free for the read it picked.
        let place = (self.refreshing.as_ref())
            .and_then(|refreshing| refreshing.rights.iter().position(Option::is_none));
        let (Some(range), Some(place)) = (range, place) else {
            self.report.refresh_skipped += 1;
            return false;
        };
        // REFRESH-RIGHT: the read's right keeps the count positive and the word on `id`'s incarnation, so the exchange adds one right.
        let slot = id.slot().0;
        assert!(
            slot < self.storage.pool().records().len(),
            "a refresh outside the slot table"
        );
        // SAFETY: `slot < O`, checked above.
        let slot_word = unsafe { self.storage.pool().slot_word(slot) };
        let mut current = slot_word.load(Ordering::Relaxed);
        loop {
            let counted = word::counted(current, id.incarnation())
                .filter(|_| word::refs(current) < word::REFS_MAX);
            let Some(next) = counted else {
                self.report.refresh_skipped += 1;
                return false;
            };
            match slot_word.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(seen) => current = seen,
            }
        }
        debug_assert!(self.scratch.is_empty(), "terminals apply before submits");
        self.write_held += 1;
        let withdrawal = WithdrawOnUnwind(&self.storage.readiness);
        let result = self.table.submit_write(buffer, range);
        withdrawal.returned();
        match result {
            Ok(token) => {
                if let Some(refreshing) = self.refreshing.as_mut() {
                    refreshing.rights[place] = Some(id);
                }
                map_token(&mut self.tokens, token, Owner::Refresh(place as u32));
                self.report.refresh_sent += 1;
                self.observe_recorded_loss();
                true
            }
            Err(Rejected { refusal, .. }) => {
                self.write_held -= 1;
                release_right(self.storage, id);
                self.report.refresh_skipped += 1;
                if lost(refusal) {
                    self.lose();
                }
                false
            }
        }
    }

    /// Every refresh terminal releases its write slot and the right kept at `place` and counts `refresh_ended`; a `Failed` terminal also counts `refresh_failed` and ends refreshes for the tenure (REFRESH-SILENT).
    /// Dropping `terminal` returns its buffer to the pool.
    pub(super) fn apply_refresh(&mut self, place: u32, terminal: Terminal<'a>) {
        debug_assert!(
            self.write_held > 0,
            "a refresh's terminal applies to a write the share counts"
        );
        self.write_held -= 1;
        self.write_ends += 1;
        self.report.refresh_ended += 1;
        let failed = matches!(terminal, Terminal::Failed { .. });
        self.report.refresh_failed += u64::from(failed);
        drop(terminal);
        let right = self.refreshing.as_mut().and_then(|refreshing| {
            refreshing.failed |= failed;
            refreshing.rights.get_mut(place as usize)?.take()
        });
        match right {
            Some(id) => release_right(self.storage, id),
            None => debug_assert!(false, "a refresh's terminal finds its right at its place"),
        }
    }
}
