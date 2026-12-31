//! [`Pace`] selects the payload-write hold from the volume's measured write rate.
//!
//! [`Pace::hold`] returns [`HOLD_NEAR_FULL`] if the last closed window's write rate met or exceeded the limit that `AttachShape::near_full_rate` gives the device's kind and length; otherwise it returns [`HOLD_WRITES`].
//! [`Pace::begin_turn`] closes a window of at least [`Pace::WINDOW_US`]; the hold changes there alone.

pub(super) const HOLD_WRITES: u32 = 2;

pub(super) const HOLD_NEAR_FULL: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pace {
    limit: Option<u64>,
    /// [`begin_turn`](Self::begin_turn) records `now_us` here when it opens a window. `None` means no window has opened.
    since_us: Option<u64>,
    bytes: u64,
    near: bool,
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
            near: false,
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
            let sent = u128::from(self.bytes) * 1_000_000;
            self.near = sent >= u128::from(limit) * u128::from(elapsed);
        }
        (self.since_us, self.bytes) = (Some(now_us), 0);
    }

    pub(super) fn sent(&mut self, len: u32) {
        self.bytes += u64::from(len);
    }

    pub(super) const fn hold(&self) -> u32 {
        match self.near {
            true => HOLD_NEAR_FULL,
            false => HOLD_WRITES,
        }
    }
}
