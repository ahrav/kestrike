//! After a whole short read of a GET ends, the volume may issue one large following read on the idle device to reduce latency for the next read.
//!
//! A read is *whole* where one command carries its record, and *short* where that command is shorter than three quarters of a following read.
//! A following read starts at the short read's first unit unless it would extend past the payload area; then it starts at the last unit from which it fits.
//!
//! - FOLLOW-SPARES: After the tick applies a whole short read's terminal, the work step may submit one following read. Submission requires a command table that holds following reads alone, an empty waiting set, zero joined write runs or staged metadata commands awaiting submission, available tick submit quota, an open volume, a live device, serving authority that admits a read, and at least two free read-response buffers and two free read-share slots. The work step discards the opportunity if any check fails. At most [`MOST`] following reads can be outstanding; each occupies a read-share slot from accepted submission through terminal application.
//! - FOLLOW-SILENT: A following read's token maps to `Owner::Following`. Its terminal frees its read-share slot and drops its buffer into the pool on every outcome; read records, checksums, [`ReadEvent`](super::ReadEvent)s and the read counters belong to the reads of GETs. The table holds its command as it holds a read's: `close`, a loss and the proven stop wait for its terminal, and a submit whose driver call unwinds loses the volume under the tick's arm and the readiness guard. A `Failed` terminal increments `following_failed` and drops the module's state, which ends following reads for the tenure.

use super::super::device::{AttachFacts, Disk, IO_UNIT, PoolKind, Rejected, Terminal, hdd_on_ebs};
use super::super::os::Platform;
use super::attach::{Owner, Volume, map_token};
use super::tick::{WithdrawOnUnwind, lost};

const LONGEST: u32 = 262_144;

pub(super) const SHORTEST: u32 = 196_608;

pub(super) const MOST: u32 = 3;

/// `close` waits up to one second for outstanding following reads to finish before asking the driver to stop.
pub(super) const CLOSE_WAIT: u64 = 1_000_000;

#[derive(Debug)]
pub(super) struct Following {
    /// `len` ranges from [`SHORTEST`] to [`LONGEST`] bytes.
    len: u32,
    /// `ended` records the starting unit of the most recent whole read command shorter than three quarters of the following read length.
    ended: Option<u64>,
    /// The count of outstanding following reads, at most [`MOST`].
    out: u32,
    closing: Option<u64>,
}

impl Following {
    pub(super) fn on(facts: &AttachFacts, limit: u32) -> Option<Self> {
        let len = limit.min(LONGEST) / IO_UNIT as u32 * IO_UNIT as u32;
        (hdd_on_ebs(facts) && len >= SHORTEST).then_some(Self {
            len,
            ended: None,
            out: 0,
            closing: None,
        })
    }

    /// When a whole read command is shorter than three quarters of the following read length, `ended` records the command's starting unit.
    pub(super) fn read_ended(&mut self, unit: u64, len: u32) {
        if u64::from(len) * 4 < u64::from(self.len) * 3 {
            self.ended = Some(unit);
        }
    }
}

impl<'a, P: Platform, D: Disk> Volume<'_, 'a, P, D> {
    pub(super) fn closing_behind_following(&mut self) -> bool {
        let now = self.recovery.now();
        let Some(following) = self.following.as_mut() else {
            return false;
        };
        if self.lost || following.out == 0 {
            return false;
        }
        let table = self.table.report();
        let held = table.pending + table.abandoned + self.scratch.len() as u32;
        if held != following.out {
            return false;
        }
        let since = *following.closing.get_or_insert(now);
        now.saturating_sub(since) < CLOSE_WAIT
    }

    /// `follow` consumes the send armed by a whole short read's terminal. If FOLLOW-SPARES holds and `quota` is positive, `follow` attempts one following read at the earlier of the short read's first unit and the last start unit that fits the following read in the payload area. It returns the number of commands submitted (0 or 1).
    #[inline]
    pub(super) fn follow(&mut self, quota: u32) -> u32 {
        match (self.following.as_mut()).map(|following| following.ended.take()) {
            Some(Some(unit)) => self.send_following(unit, quota),
            _ => 0,
        }
    }

    #[inline(never)]
    fn send_following(&mut self, unit: u64, quota: u32) -> u32 {
        let Some(&Following { len, out, .. }) = self.following.as_ref() else {
            return 0;
        };
        if out >= MOST
            || quota == 0
            || self.closed
            || self.lost
            || !self.scratch.is_empty()
            || self.waiting.any()
            || !self.open_runs.is_empty()
            || self.metadata.staged > 0
            || self.read_free <= self.borrowed_read_slots() + 1
        {
            return 0;
        }
        let table = self.table.report();
        if table.pending + table.abandoned != out
            || (self.admit_authority(
                crate::failover::serving::Operation::Read,
                self.serving_token(),
            ))
            .is_err()
        {
            return 0;
        }
        let units = u64::from(len) / IO_UNIT as u64;
        let Some(last) = (self.descriptor.geometry.payload_units()).checked_sub(units) else {
            return 0;
        };
        let Some(range) = self.descriptor.device_range(unit.min(last), 0, len) else {
            return 0;
        };
        let pools = self.table.pools();
        if pools.pool(PoolKind::ReadResponse).free_count() < 2 {
            return 0;
        }
        let Ok(buffer) = pools.acquire_unclaimed(PoolKind::ReadResponse) else {
            return 0;
        };
        let withdrawal = WithdrawOnUnwind(&self.storage.readiness);
        let result = self.table.submit_read(buffer, range);
        withdrawal.returned();
        match result {
            Ok(token) => {
                map_token(&mut self.tokens, token, Owner::Following);
                self.read_free -= 1;
                self.report.following_sent += 1;
                if let Some(following) = self.following.as_mut() {
                    following.out += 1;
                }
                self.observe_recorded_loss();
                1
            }
            Err(Rejected { refusal, .. }) => {
                if lost(refusal) {
                    self.lose();
                }
                0
            }
        }
    }

    /// Every following-read terminal releases its read-share slot. A `Failed` terminal also increments `following_failed` and disables following reads for the rest of the tenure.
    /// Dropping `terminal` returns its buffer to the pool.
    pub(super) fn apply_following(&mut self, terminal: Terminal<'a>) {
        debug_assert!(
            self.read_free < self.read_commands,
            "a following read's terminal applies to a command the share counts"
        );
        self.read_free += 1;
        if matches!(terminal, Terminal::Failed { .. }) {
            self.report.following_failed += 1;
            self.following = None;
        } else if let Some(following) = self.following.as_mut() {
            following.out -= 1;
        }
    }
}
