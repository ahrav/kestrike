//! Token-bucket pacing for datagrams: over any interval of `t` seconds a pacer admits at most `burst + rate * t` datagrams; and byte shaping for one endpoint's whole egress, at a rate learned from the host's bandwidth allowance.
//!
//! Tokens are kept in millionths, so a refill over whole microseconds keeps sub-token credit up to the cap; the cap is the burst, which also bounds what a late wake can spend.
//! Every whole datagram sent, first send or retry, takes one token from its destination's pacer.

/// Datagram pacing for one destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pacer {
    /// Datagrams per second; at least 1.
    rate: u64,
    /// Tokens the bucket holds at most, in millionths.
    cap: u64,
    tokens: u64,
    last_us: u64,
}

const SCALE: u64 = 1_000_000;

impl Pacer {
    /// A full bucket of `burst` datagrams refilling at `rate_per_sec`, each taken as at least 1, as of `now_us`.
    pub fn new(rate_per_sec: u64, burst: u64, now_us: u64) -> Self {
        let cap = burst.max(1).saturating_mul(SCALE);
        Self {
            rate: rate_per_sec.max(1),
            cap,
            tokens: cap,
            last_us: now_us,
        }
    }

    #[inline]
    fn refill(&mut self, now_us: u64) {
        if now_us <= self.last_us {
            return;
        }
        let gained = (now_us - self.last_us).saturating_mul(self.rate);
        self.last_us = now_us;
        self.tokens = self.tokens.saturating_add(gained).min(self.cap);
    }

    /// Whether one datagram's token is available at `now_us`; a true answer lets the caller [`spend`](Self::spend) it after the send.
    #[inline]
    pub(super) fn ready(&mut self, now_us: u64) -> bool {
        self.refill(now_us);
        self.tokens >= SCALE
    }

    /// Spends the token [`ready`](Self::ready) reported available at the same instant.
    #[inline]
    pub(super) fn spend(&mut self) {
        debug_assert!(self.tokens >= SCALE, "spend follows a ready check");
        self.tokens -= SCALE;
    }

    /// Takes one datagram's token at `now_us`, or returns false and takes nothing.
    #[inline]
    pub fn take(&mut self, now_us: u64) -> bool {
        self.refill(now_us);
        if self.tokens < SCALE {
            return false;
        }
        self.tokens -= SCALE;
        true
    }

    /// Returns the token of a datagram that was spent and then went unsent, up to the cap.
    pub fn refund(&mut self) {
        self.tokens = self.tokens.saturating_add(SCALE).min(self.cap);
    }

    /// The earliest time at or after `now_us` when one token is available.
    ///
    /// The wait runs from the last forward sample, so a `now_us` before that
    /// sample gets a deadline measured from it. A due time past the clock
    /// saturates at `u64::MAX`, where the bucket can hold less than one token.
    #[inline]
    pub fn ready_at(&mut self, now_us: u64) -> u64 {
        self.refill(now_us);
        if self.tokens >= SCALE {
            return now_us;
        }
        let missing = SCALE - self.tokens;
        self.last_us.saturating_add(missing.div_ceil(self.rate))
    }
}

#[cfg(test)]
impl Pacer {
    /// The full state as `(rate, cap, tokens, last_us)`, with `cap` and
    /// `tokens` in millionths of a token.
    pub(super) fn parts(&self) -> (u64, u64, u64, u64) {
        (self.rate, self.cap, self.tokens, self.last_us)
    }
}

/// Egress shaping for one endpoint: a byte token bucket whose rate follows the share of the host's outbound bandwidth allowance the endpoint can use, learned from the allowance-exceeded count the device reports.
///
/// A new shaper admits everything. Each [`Shaper::CONTROL_US`] the endpoint reports the device's exceeded count: a count that rose shapes an unshaped shaper at seven eighths of its measured egress and otherwise lowers the rate by an eighth, and a count that held raises it: behind a cut the rate follows the line that gains [`Shaper::STEP`] in each [`Shaper::CONTROL_US`] of held intervals, and runs ahead of that line while the line stands below the cut's lead (LEAD), so the rate saws just below the share whose bursts the allowance queues, within [`Shaper::FLOOR`] and [`Shaper::CEILING`] bytes per second; the bucket holds [`Shaper::BURST`] bytes. The egress a shaped interval measures is the shaper's own output, so only the exceeded count moves the rate.
///
/// LEAD: a cut's lead is what the rate gained between the cut before it and that cut, and the lead of the cut that shapes a shaper is zero. With `l` the line's gain over the held intervals behind the cut, the rate stands `lead - (lead - l)^3 / lead^2` above the rate the cut left while `l` is below the lead, and `l` above it from there on. So the rate regains the lead along a cubic that is level where the line reaches the lead, the concave branch of CUBIC's window curve (Ha, Rhee and Xu, *CUBIC: A New TCP-Friendly High-Speed TCP Variant*, 2008, section 3.1), follows the line from there on, and stands at or above the line throughout. Over the span in which the line regains the lead, the rate's mean stands a quarter of the lead below the rate at the span's end, where the line's mean stands half of the lead below it.
///
/// ONE-CUT: a rise that a step reads less than two control periods behind a cut keeps the rate. The interval of the step right behind a cut holds the datagrams that left at the rate before the cut, between the count's read and the cut, and those the allowance still counted while what it had queued drained, so its rise names the excess the cut has answered: a sender lowers its rate at most once for one round of its feedback (Ramakrishnan, Floyd and Black, RFC 3168, section 6.1.2). A caller that makes each step at or after [`Shaper::control_due_us`] steps a control period apart or more, so the rise at its second step behind a cut lowers the rate again, and a rate that stays above its share falls by an eighth each second step.
///
/// Two endpoints converge toward equal shares under six premises: (a) each endpoint's control steps see every shared rise of the count as exactly one cut, or as a rise that ONE-CUT passes over in both; (b) both run equal effective control periods; (c) both are already shaped and backlogged; (d) both rates stay inside [`Shaper::FLOOR`] and [`Shaper::CEILING`] through each step, which needs the fair share inside that range, so the allowance lies between twice the floor and twice the ceiling; and (e) only their shaped egress drives the exceedance. Then each shared cut multiplies the difference of their rates by seven eighths, to within a byte per second per cut, about 5.2 cuts per halving, and between two cuts both gain what one lead and one span of held intervals give, so the difference holds while the sum grows and the shares move toward equal; the two leads, each that gain, are equal again behind the next cut. The sixth premise is (f) both hold the same lead, as two endpoints do behind a cut that each made with no held step since its cut before, where both leads are zero.
///
/// Outside that regime lie idle-then-return demand, whose idle endpoint climbs on held counts and returns above its share; leads that differ, under which the endpoint with the larger lead gains more over the same held intervals until the line has passed both leads; a rise one endpoint's step sees and the other's does not; differing control periods, which the owner's control tick, firing at or after the due time, can produce; a missing count on one endpoint; a step that clamps either rate, the floor holding the lower rate on a cut or the ceiling the higher on a held step; a share below the floor; and exceedance that egress outside the shapers drives.
///
/// The count is per device, so two endpoints see a shared rise only through one device's counter; whether two devices under one instance allowance report a shared rise is outside this crate.
///
/// [`take`](Shaper::take) charges a datagram's bytes to the bucket and to the control interval's egress at staging, and [`refund`](Shaper::refund) returns both for a staged datagram that went unsent, so the interval's egress is exact once every staged datagram settled, which happens before the endpoint's control step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shaper {
    /// The shaped bytes per second, or [`Shaper::UNSHAPED`] until the allowance was first exceeded.
    rate: u64,
    /// Bytes in the bucket; meaningful once shaped.
    tokens: u64,
    /// When the bucket was last refilled; the control step that shapes the shaper sets it, so it is current from the first shaped refill on.
    last_us: u64,
    /// Bytes charged since the control interval began, and when it began.
    window_start_us: u64,
    window_bytes: u64,
    /// The exceeded count of the last control step that recorded one, and that step's time.
    exceeded: Option<(u64, u64)>,
    /// Two control periods behind the last cut: a rise read before this time keeps the rate (ONE-CUT). Zero until the first cut.
    spared_until_us: u64,
    /// The rate the last cut left, the last cut's lead (LEAD), and the microseconds of held intervals behind that cut; meaningful once shaped.
    cut_rate: u64,
    lead: u64,
    held_us: u64,
}

impl Shaper {
    /// Bytes per second the shaper admits at least, whatever it learned.
    pub const FLOOR: u64 = 500_000_000;
    /// Bytes per second the rate rises to at most.
    pub const CEILING: u64 = 12_500_000_000;
    /// Bytes per second the line of a held count gains in each control period of held intervals.
    pub const STEP: u64 = 10_000_000;
    /// Bytes the bucket holds: the most that leaves at line rate above the shaped rate.
    pub const BURST: u64 = 128 << 10;
    /// Microseconds between control steps.
    pub const CONTROL_US: u64 = 20_000;
    /// The age in microseconds from which a recorded count is compared with no later one. Only steps that recorded no count let it grow so old.
    const STALE_US: u64 = 1_000_000;
    /// The rate until the allowance was first exceeded: everything leaves.
    pub const UNSHAPED: u64 = u64::MAX;

    /// An unshaped shaper whose first control interval starts at `now_us`.
    pub fn new(now_us: u64) -> Self {
        Self {
            rate: Self::UNSHAPED,
            tokens: Self::BURST,
            last_us: now_us,
            window_start_us: now_us,
            window_bytes: 0,
            exceeded: None,
            spared_until_us: 0,
            cut_rate: 0,
            lead: 0,
            held_us: 0,
        }
    }

    pub fn rate(&self) -> u64 {
        self.rate
    }

    /// When the next control step is due.
    pub fn control_due_us(&self) -> u64 {
        self.window_start_us.saturating_add(Self::CONTROL_US)
    }

    /// Refills a shaped bucket for the whole microseconds since its last refill. Whole microseconds at a rate of at least the floor refill at least 500 bytes each, so the truncation stays below a byte per refill; a product past `u64` saturates, which fills the bucket, as the exact product would.
    #[inline]
    fn refill(&mut self, now_us: u64) {
        if now_us <= self.last_us {
            return;
        }
        let gained = (now_us - self.last_us).saturating_mul(self.rate) / SCALE;
        self.last_us = now_us;
        self.tokens = self.tokens.saturating_add(gained).min(Self::BURST);
    }

    /// Whether a datagram of `bytes` may stage at `now_us`: always while unshaped, and otherwise once the refilled bucket holds its bytes; a datagram larger than the bucket leaves once the bucket is full.
    #[inline]
    pub fn ready(&mut self, now_us: u64, bytes: u64) -> bool {
        if self.rate == Self::UNSHAPED {
            return true;
        }
        self.refill(now_us);
        self.tokens >= bytes.min(Self::BURST)
    }

    /// Charges `bytes` of a datagram staged at `now_us` to the control interval's egress and, once shaped, to the bucket, or returns false and charges nothing while [`ready`](Self::ready) refuses it.
    #[inline]
    pub fn take(&mut self, now_us: u64, bytes: u64) -> bool {
        if !self.ready(now_us, bytes) {
            return false;
        }
        if self.rate != Self::UNSHAPED {
            self.tokens = self.tokens.saturating_sub(bytes);
        }
        self.window_bytes = self.window_bytes.saturating_add(bytes);
        true
    }

    /// Returns the bytes of a datagram that was taken and then went unsent: to the bucket, up to its size, and from the interval's egress.
    #[inline]
    pub fn refund(&mut self, bytes: u64) {
        if self.rate != Self::UNSHAPED {
            self.tokens = self.tokens.saturating_add(bytes).min(Self::BURST);
        }
        self.window_bytes = self.window_bytes.saturating_sub(bytes);
    }

    /// One control step at `now_us`. It compares the device's cumulative `exceeded` count with the last recorded count: an increase that comes two control periods or more behind the last cut, or ahead of any cut, lowers the rate, from the interval's measured egress when the shaper was unshaped, an increase nearer the last cut keeps it (ONE-CUT), and an unchanged count adds its interval to the held intervals behind the last cut and raises the rate to what they give (LEAD). The first recorded count keeps the rate, and so does a count that comes a second or more behind the last recorded one, which does not say when in that time the allowance was exceeded. `None`, a device that reported no count, keeps the rate and the comparison baseline. Every step starts the next control interval.
    pub fn control(&mut self, now_us: u64, exceeded: Option<u64>) {
        let compared =
            (self.exceeded).filter(|(_, at_us)| now_us.saturating_sub(*at_us) < Self::STALE_US);
        if let (Some((last, _)), Some(count)) = (compared, exceeded) {
            if count > last {
                if now_us >= self.spared_until_us {
                    let from = if self.rate == Self::UNSHAPED {
                        let elapsed = now_us.saturating_sub(self.window_start_us).max(1);
                        self.tokens = Self::BURST;
                        self.last_us = now_us;
                        (u128::from(self.window_bytes) * u128::from(SCALE) / u128::from(elapsed))
                            as u64
                    } else {
                        self.rate
                    };
                    self.lead = match self.rate {
                        Self::UNSHAPED => 0,
                        rate => rate - self.cut_rate,
                    };
                    self.rate = (from - from / 8).clamp(Self::FLOOR, Self::CEILING);
                    self.cut_rate = self.rate;
                    self.held_us = 0;
                    self.spared_until_us = now_us.saturating_add(2 * Self::CONTROL_US);
                }
            } else if self.rate != Self::UNSHAPED {
                let interval_us = now_us.saturating_sub(self.window_start_us);
                self.held_us = self.held_us.saturating_add(interval_us);
                self.rate = self
                    .cut_rate
                    .saturating_add(self.regained())
                    .min(Self::CEILING);
            }
        }
        self.exceeded = exceeded.map(|count| (count, now_us)).or(self.exceeded);
        self.window_start_us = now_us;
        self.window_bytes = 0;
    }

    /// What the rate has gained behind its last cut over `held_us` of held intervals (LEAD): the line's gain, or, while that is below the lead, the lead less the cube of what the line still lacks of it over the lead's square.
    fn regained(&self) -> u64 {
        let line = u128::from(self.held_us) * u128::from(Self::STEP) / u128::from(Self::CONTROL_US);
        let lead = u128::from(self.lead);
        let gained = if line >= lead {
            line
        } else {
            let lacks = lead - line;
            lead - lacks * lacks * lacks / (lead * lead)
        };
        u64::try_from(gained).unwrap_or(u64::MAX)
    }

    /// Drops the comparison baseline and keeps the rate: a count the device reports behind its restart is compared with none from before it, so the next recorded count is a first one.
    pub fn forget_exceeded(&mut self) {
        self.exceeded = None;
    }
}
