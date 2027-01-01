//! After a whole short read of a GET ends, the volume may issue one large following read on the idle device to reduce latency for the next read.
//!
//! A read is *whole* where one command carries its record, and *short* where that command is shorter than three quarters of a following read.
//! A following read starts at the short read's first unit unless it would extend past the payload area; then it starts at the last unit from which it fits. The volume asks the table for it as one read under the name `FOLLOWING`, and the driver sends that as one command where its queue grant fits the parts of the whole table.
//!
//! - FOLLOW-SPARES: After the tick applies a whole short read's terminal, the work step may submit one following read. Submission requires a command table that holds following reads alone, an empty waiting set, zero joined write runs or staged metadata commands awaiting submission, available tick submit quota, an open volume, a live device, serving authority that admits a read, and at least two free read-response buffers and two free read-share slots. The work step discards the opportunity if any check fails. At most [`MOST`] following reads can be outstanding; each occupies a read-share slot from accepted submission through terminal application.
//! - FOLLOW-SILENT: A following read's token maps to `Owner::Following`. Every terminal releases the read-share slot, returns the buffer to the pool, and increments `following_ended`. GET reads own the read records, checksums, [`ReadEvent`](super::ReadEvent)s, and read counters. The table retains the following-read command until its terminal across `close`, loss, and proven stop. A driver unwind during submit loses the volume under the tick's arm and readiness guard. A `Failed` terminal also increments `following_failed` and ends following-read submission for the tenure. The remaining following reads still count toward FOLLOW-CLOSE.
//! - FOLLOW-CLOSE: A `close` returns `Draining` and leaves the driver running while four conditions hold: following reads are the only commands outstanding, the volume is live, `stopping` is unset, and the platform's monotonic clock reads less than [`CLOSE_WAIT_NS`] past its sample at the volume's first `close` that waited (ONE-DEADLINE of `attach`). A `close` whose sample is `None` goes on to the table's quiesce. On a volume armed to take its terminals (CLOSE-TAKES-TERMINALS of `attach`), the wait for those terminals counts from the same sample, a close for the terminals waits here only while it waits for them, and each close of a tenure whose withdrawal named a successor goes on to the quiesce. From the first `close` that reaches the table's quiesce, every later `close` goes on to it.

use super::super::device::{
    AttachFacts, Disk, FOLLOWING, IO_UNIT, PoolKind, Rejected, Terminal, hdd_on_ebs,
};
use super::super::os::Platform;
use super::attach::{Owner, Volume, map_token};
use super::tick::{WithdrawOnUnwind, lost};

const LONGEST: u32 = 262_144;

pub(super) const SHORTEST: u32 = 196_608;

pub(super) const MOST: u32 = 3;

/// `close` measures the 250-millisecond FOLLOW-CLOSE window from the first waiting call's [`Platform::now_ticks`] sample, in nanoseconds.
pub(super) const CLOSE_WAIT_NS: u64 = 250_000_000;

#[derive(Debug)]
pub(super) struct Following {
    /// `len` ranges from [`SHORTEST`] to [`LONGEST`] bytes.
    len: u32,
    /// `ended` records the starting unit of the most recent whole read command shorter than three quarters of the following read length.
    ended: Option<u64>,
    /// The count of outstanding following reads, at most [`MOST`].
    out: u32,
    /// A following read's `Failed` terminal sets `failed`, ending following-read submission for the tenure.
    failed: bool,
    /// A `close` that goes on to the table's quiesce sets `stopping`, and every later `close` goes on to the quiesce.
    stopping: bool,
}

impl Following {
    pub(super) fn on(facts: &AttachFacts, limit: u32) -> Option<Self> {
        let len = limit.min(LONGEST) / IO_UNIT as u32 * IO_UNIT as u32;
        (hdd_on_ebs(facts) && len >= SHORTEST).then_some(Self {
            len,
            ended: None,
            out: 0,
            failed: false,
            stopping: false,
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
    /// Whether every condition of the FOLLOW-CLOSE wait but its bound holds: following reads are the only commands outstanding, the volume is live and `stopping` is unset. The close samples the platform's clock where this holds.
    pub(super) fn follows_alone(&self) -> bool {
        let Some(following) = self.following.as_ref() else {
            return false;
        };
        if following.stopping || self.lost || following.out == 0 {
            return false;
        }
        let table = self.table.report();
        let held = table.pending + table.abandoned + self.scratch.len() as u32;
        held == following.out
    }

    /// Sets `stopping`, which ends the wait of FOLLOW-CLOSE for the tenure.
    pub(crate) fn close_reaches_quiesce(&mut self) {
        if let Some(following) = self.following.as_mut() {
            following.stopping = true;
        }
    }

    pub(crate) fn close_waits(&self) -> bool {
        let waits = |following: &Following| !following.stopping;
        self.closing.is_some() && self.following.as_ref().is_some_and(waits)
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
        let Some(&Following {
            len, out, failed, ..
        }) = self.following.as_ref()
        else {
            return 0;
        };
        if failed
            || out >= MOST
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
        self.table.write_lane(Some(FOLLOWING));
        let result = self.table.submit_read(buffer, range);
        self.table.write_lane(None);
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

    /// Counts one following read as ended, for a case of a caller that reads the count.
    #[cfg(test)]
    pub(crate) fn count_following_end(&mut self) {
        self.report.following_ended += 1;
    }

    /// Every following-read terminal releases its read-share slot, decrements the count of outstanding following reads and increments `following_ended`. A `Failed` terminal also increments `following_failed` and ends following-read submission for the rest of the tenure.
    /// Dropping `terminal` returns its buffer to the pool.
    pub(super) fn apply_following(&mut self, terminal: Terminal<'a>) {
        debug_assert!(
            self.read_free < self.read_commands,
            "a following read's terminal applies to a command the share counts"
        );
        self.read_free += 1;
        self.report.following_ended += 1;
        let failed = matches!(terminal, Terminal::Failed { .. });
        self.report.following_failed += u64::from(failed);
        if let Some(following) = self.following.as_mut() {
            following.out = following.out.saturating_sub(1);
            following.failed |= failed;
        }
    }
}
