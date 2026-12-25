//! The round trip of a client's GETs on one session, from a GET's admission to the START that answers it, kept as TCP keeps the inputs of its retransmission timer (Jacobson, *Congestion Avoidance and Control*, 1988, Appendix A; Paxson et al., *Computing TCP's Retransmission Timer*, RFC 6298, 2011, section 2).
//!
//! Invariants owned by this module:
//!
//! - The estimate belongs to one session epoch. A sample under another epoch discards it and starts it from that sample, and [`RoundTrip::bound`] answers only for the epoch of its samples, so a request reads a bound learned on the session it runs on.
//! - The first sample `r` sets the smoothed round trip to `r` and the mean deviation to `r / 2`. Each later sample moves the deviation a quarter of the way to the sample's distance from the smoothed round trip, and then moves the smoothed round trip an eighth of the way to the sample.
//! - [`RoundTrip::bound`] is the smoothed round trip plus four mean deviations, and `None` before the epoch's first sample. A run of equal samples brings it down to their value, and one sample above the smoothed round trip lifts it above that sample, so a session whose round trips vary keeps a bound above most of them.
//! - Both terms are kept scaled, the smoothed round trip eightfold and the deviation fourfold, so a step's division drops less than one microsecond of either.
//!
//! The caller samples a round trip that one GET started and START ended. A START that follows a second GET of its request answers either, and its time measures neither (Karn and Partridge, *Improving Round-Trip Time Estimates in Reliable Transport Protocols*, 1987). The caller also samples the wait a request's first retry ends, a time the request's round trip has outlasted, which keeps the bound of a session that answers later than its retries from resting on its early answers alone.

/// One session's smoothed GET round trip and its mean deviation, in microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct RoundTrip {
    /// The session epoch of the samples, or `None` before the first.
    epoch: Option<u64>,
    /// Eight times the smoothed round trip.
    smoothed8: u64,
    /// Four times the mean deviation.
    deviation4: u64,
}

impl RoundTrip {
    /// Takes one round trip of a GET under session `epoch`.
    pub(super) fn sample(&mut self, epoch: u64, round_trip_us: u64) {
        if self.epoch != Some(epoch) {
            *self = Self {
                epoch: Some(epoch),
                smoothed8: round_trip_us.saturating_mul(8),
                deviation4: round_trip_us.saturating_mul(2),
            };
            return;
        }
        let smoothed = self.smoothed8 / 8;
        self.deviation4 = (self.deviation4 - self.deviation4 / 4)
            .saturating_add(smoothed.abs_diff(round_trip_us));
        self.smoothed8 = (self.smoothed8 - smoothed).saturating_add(round_trip_us);
    }

    /// The time within which START answers a GET under session `epoch`, as the samples so far place it: the smoothed round trip plus four mean deviations.
    pub(super) fn bound(&self, epoch: u64) -> Option<u64> {
        (self.epoch == Some(epoch)).then(|| (self.smoothed8 / 8).saturating_add(self.deviation4))
    }
}
