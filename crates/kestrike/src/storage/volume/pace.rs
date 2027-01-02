//! [`Pace`] selects the payload-write hold from the rate of the volume's own commands.
//!
//! A run with room left waits while at least [`Pace::hold`] payload writes stand at the device. The hold is never zero, so it keeps no run waiting once no payload write stands at the device.
//! On a device whose kind and length have an edge by `AttachShape::near_full_rate`, the last closed window of at least [`Pace::WINDOW_US`] selects the hold:
//!
//! - [`HOLD_NEAR_FULL`] where the window's written bytes reach that edge;
//! - [`HOLD_EASY`] below it, where the window's upload segments fill more than half of the parts they count, and its work stays below the easy edge of [`EASY_TWENTIETHS`];
//! - [`HOLD_WRITES`] for every other window.
//!
//! The work of a window is what its commands take of the volume's bytes (WORK-AS-CARRIED):
//!
//! - a segment of an upload takes whole parts of [`PART_BYTES`], counted where a run takes the segment, so the count is the same at every hold;
//! - another write, of the journal or of a checkpoint pass, takes [`BESIDE`] times its bytes;
//! - a read of an object takes [`READ_BYTES`].
//!
//! [`Pace::begin_turn`] alone changes the hold, and only where it closes a window.
//! The sums grow in an open window alone, so a volume that opens none adds nothing up, however long its attachment lasts.
//! Every other volume, and one that no owner turn drives, holds at [`HOLD_WRITES`].

/// The writes at the device behind which a run waits where the volume has room and the uploads fill their parts. An `st1` volume counts each short write that no other joins as an operation of its own. Small uploads behind four writes leave as so many short writes that the volume holds them back; behind two writes more of them join.
pub(super) const HOLD_EASY: u32 = 4;

pub(super) const HOLD_WRITES: u32 = 2;

pub(super) const HOLD_NEAR_FULL: u32 = 1;

/// The easy edge in twentieths of the full rate. Work counts each segment as if it left alone. Where runs join at [`HOLD_EASY`] fewer commands leave than it counts, so the edge lies above the full rate. It reads what the uploads ask for and bounds no command.
const EASY_TWENTIETHS: u64 = 22;

/// The edge of `AttachShape::near_full_rate` in the same twentieths.
const NEAR_TWENTIETHS: u64 = 15;

/// The longest part that the driver sends of a write on an `st1` volume, and the least that the volume counts a write for.
const PART_BYTES: u32 = 65_536;

/// A write beside the uploads breaks their order twice, and a checkpoint unit is read back as well: its bytes cost the volume almost three times their count.
const BESIDE: u64 = 3;

/// What a read of an object costs the volume: two breaks in the order of the writes and the seek.
const READ_BYTES: u64 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pace {
    /// The bytes a second of the edge near the full rate.
    limit: Option<u64>,
    /// [`begin_turn`](Self::begin_turn) records `now_us` here when it opens a window. `None` means no window has opened.
    since_us: Option<u64>,
    bytes: u64,
    work: u64,
    /// Twice the bytes of the window's upload segments, less the whole parts that they count: above zero where they fill more than half of the parts.
    fill: i64,
    /// The volume's reads up to the last call of [`reads`](Self::reads).
    reads: u64,
    hold: u32,
}

impl Pace {
    pub(super) const WINDOW_US: u64 = 250_000;

    /// The pace of a volume on a device of `length` bytes whose kind has the full-rate edge `near_full_rate`. The length is the whole device's, also where the driver serves a part of it.
    pub(super) fn of(near_full_rate: impl FnOnce(u64) -> Option<u64>, length: u64) -> Self {
        #[cfg(test)]
        let length = super::super::volume_fixture::RateOf::length(length);
        Self::at(near_full_rate(length))
    }

    pub(super) const fn at(limit: Option<u64>) -> Self {
        Self {
            limit,
            since_us: None,
            bytes: 0,
            work: 0,
            fill: 0,
            reads: 0,
            hold: HOLD_WRITES,
        }
    }

    pub(super) fn begin_turn(&mut self, now_us: u64) {
        let Some(limit) = self.limit else {
            return;
        };
        if let Some(since) = self.since_us {
            let elapsed = now_us.saturating_sub(since);
            if elapsed < Self::WINDOW_US {
                return;
            }
            self.hold = if reaches(self.bytes, limit, elapsed) {
                HOLD_NEAR_FULL
            } else if self.eases(limit, elapsed) {
                HOLD_EASY
            } else {
                HOLD_WRITES
            };
        }
        (self.since_us, self.bytes, self.work, self.fill) = (Some(now_us), 0, 0, 0);
    }

    /// Whether the window's uploads fill more than half of their parts and its work over `elapsed_us` stays below the easy edge.
    fn eases(&self, limit: u64, elapsed_us: u64) -> bool {
        let edge = limit * EASY_TWENTIETHS / NEAR_TWENTIETHS;
        self.fill > 0 && !reaches(self.work, edge, elapsed_us)
    }

    /// Counts one write command beside the uploads.
    pub(super) fn sent(&mut self, len: u32) {
        self.count(u64::from(len), BESIDE * u64::from(len), 0);
    }

    /// Counts the bytes of one write command of uploads. [`took_segment`](Self::took_segment) counts its work.
    pub(super) fn sent_upload(&mut self, len: u32) {
        self.count(u64::from(len), 0, 0);
    }

    /// Counts the work of one segment of an upload, `len` bytes that a run took or that left as their own command.
    pub(super) fn took_segment(&mut self, len: u32) {
        let parts = i64::from(len.div_ceil(PART_BYTES)) * i64::from(PART_BYTES);
        self.count(0, parts.cast_unsigned(), 2 * i64::from(len) - parts);
    }

    /// Counts the work of the volume's reads since the last call, from their count since the attach.
    pub(super) fn reads(&mut self, submitted: u64) {
        let since = submitted.saturating_sub(self.reads);
        self.reads = submitted;
        self.count(0, since.saturating_mul(READ_BYTES), 0);
    }

    /// Adds to the open window, and to nothing where none is open.
    fn count(&mut self, bytes: u64, work: u64, fill: i64) {
        if self.since_us.is_some() {
            self.bytes += bytes;
            self.work += work;
            self.fill += fill;
        }
    }

    pub(super) const fn hold(&self) -> u32 {
        self.hold
    }
}

/// Whether `bytes` over `elapsed_us` come to `rate` bytes a second or more.
fn reaches(bytes: u64, rate: u64, elapsed_us: u64) -> bool {
    u128::from(bytes) * 1_000_000 >= u128::from(rate) * u128::from(elapsed_us)
}
