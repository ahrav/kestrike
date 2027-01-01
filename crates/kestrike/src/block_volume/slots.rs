//! The local monotonic schedule never moves its phase or replays unused ticks.

use std::time::{Duration, Instant};

/// One observed start. `late_by` is measured from this sequence's deadline,
/// including time spent taking arrivals buffered before it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SlotStart {
    pub sequence: u64,
    pub late_by: Duration,
}

#[derive(Debug, Eq, PartialEq)]
pub enum SlotError {
    ZeroPeriod,
    Exhausted,
}

pub struct Slots {
    deadline: Instant,
    period: Duration,
    sequence: u64,
}

impl Slots {
    pub fn open(first: Instant, period: Duration) -> Result<Self, SlotError> {
        if period.is_zero() {
            return Err(SlotError::ZeroPeriod);
        }
        Ok(Self {
            deadline: first,
            period,
            sequence: 1,
        })
    }

    /// The deadline for the driver's one timer and the receive cutoff for that slot.
    pub fn deadline(&self) -> Instant {
        self.deadline
    }

    /// After taking arrivals due before `deadline`, sample `now` on the same
    /// monotonic clock. A late observation gives the pending number once and
    /// advances directly to the next future edge on the original schedule.
    pub fn take(&mut self, now: Instant) -> Result<Option<SlotStart>, SlotError> {
        let Some(late_by) = now.checked_duration_since(self.deadline) else {
            return Ok(None);
        };
        let nanos = late_by.as_nanos();
        let period = self.period.as_nanos();
        let skipped = u64::try_from(nanos / period).map_err(|_| SlotError::Exhausted)?;
        let sequence = self
            .sequence
            .checked_add(skipped)
            .and_then(|n| n.checked_add(1))
            .ok_or(SlotError::Exhausted)?;
        let rest = nanos % period;
        let remainder = Duration::new((rest / 1_000_000_000) as u64, (rest % 1_000_000_000) as u32);
        let next = now
            .checked_add(self.period - remainder)
            .ok_or(SlotError::Exhausted)?;
        let start = SlotStart {
            sequence: self.sequence,
            late_by,
        };
        self.sequence = sequence;
        self.deadline = next;
        Ok(Some(start))
    }
}
