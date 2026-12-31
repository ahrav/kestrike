//! [`Pace`] tells from a count over closed windows whether a volume is near its full rate.
//!
//! The payload bytes of a rotating volume select its hold: [`Pace::hold`] returns [`HOLD_NEAR_FULL`] if the last closed window's write rate met or exceeded the limit that `AttachShape::near_full_rate` gives the device's kind and length; otherwise it returns [`HOLD_WRITES`].
//! The operations of a volume that states them select whether a run waits for company ([`Pace::over_operations`]).
//! [`Pace::begin_turn`] closes a window once the pace's window length has passed; what the pace tells changes there alone.

pub(super) const HOLD_WRITES: u32 = 2;

pub(super) const HOLD_NEAR_FULL: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Pace {
    limit: Option<u64>,
    window_us: u64,
    /// [`begin_turn`](Self::begin_turn) records `now_us` here when it opens a window. `None` means no window has opened.
    since_us: Option<u64>,
    count: u64,
    /// The running total that the last [`begin_turn_at`](Self::begin_turn_at) read.
    total: u64,
    near: bool,
}

impl Pace {
    pub(super) const WINDOW_US: u64 = 250_000;

    /// The window of the operations: a load that comes near the stated count waits for company one or two of these later, and the count of one at a few thousand operations a second still tells a half from three quarters.
    pub(super) const OPERATIONS_US: u64 = 10_000;

    /// The pace of a volume on a device of `length` bytes whose kind has the full-rate edge `near_full_rate`. The length is the whole device's, also where the driver serves a part of it.
    pub(super) fn of(near_full_rate: impl FnOnce(u64) -> Option<u64>, length: u64) -> Self {
        #[cfg(test)]
        let length = super::super::volume_fixture::RateOf::length(length);
        Self::at(near_full_rate(length))
    }

    pub(super) const fn at(limit: Option<u64>) -> Self {
        Self::over(limit, Self::WINDOW_US)
    }

    /// The pace of a volume's operations. `limit` is the count a second from which on they are near the stated one.
    pub(super) const fn over_operations(limit: Option<u64>) -> Self {
        Self::over(limit, Self::OPERATIONS_US)
    }

    const fn over(limit: Option<u64>, window_us: u64) -> Self {
        Self {
            limit,
            window_us,
            since_us: None,
            count: 0,
            total: 0,
            near: false,
        }
    }

    pub(super) fn begin_turn(&mut self, now_us: u64) {
        let Some(limit) = self.limit else {
            return;
        };
        if let Some(since) = self.since_us {
            let elapsed = now_us.saturating_sub(since);
            if elapsed < self.window_us {
                return;
            }
            let sent = u128::from(self.count) * 1_000_000;
            self.near = sent >= u128::from(limit) * u128::from(elapsed);
        }
        (self.since_us, self.count) = (Some(now_us), 0);
    }

    pub(super) fn sent(&mut self, len: u32) {
        self.count += u64::from(len);
    }

    /// [`begin_turn`](Self::begin_turn) behind what a running `total` rose by since the last call, read where the pace has a limit alone.
    pub(super) fn begin_turn_at(&mut self, total: impl FnOnce() -> u64, now_us: u64) {
        if self.limit.is_some() {
            let total = total();
            self.count += total - self.total;
            self.total = total;
            self.begin_turn(now_us);
        }
    }

    /// Whether the last closed window came near the limit. A pace with no limit tells nothing and answers `true`.
    pub(super) const fn is_near(&self) -> bool {
        self.near || self.limit.is_none()
    }

    pub(super) const fn hold(&self) -> u32 {
        match self.near {
            true => HOLD_NEAR_FULL,
            false => HOLD_WRITES,
        }
    }
}
