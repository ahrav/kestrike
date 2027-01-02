//! The bounded physical-clock reading a volume's provider returns, and the provider trait.
//!
//! A reading names an interval `[earliest, latest]` of nanoseconds since the Unix epoch on the provider's scale, which holds true time when the provider reports it trusted, and otherwise one typed cause from a closed set.

use super::expiry::NANOS_PER_SECOND;
use super::leap_list::LeapTable;

/// One leap second, in nanoseconds.
const LEAP_NS: u128 = NANOS_PER_SECOND as u128;

/// The shortest UTC month, a February of 28 days with no leap second, in nanoseconds: the spacing of its two month ends, which a second removed at its own end shortens by [`LEAP_NS`].
const MONTH_END_SPACING_NS: u128 = 28 * 86_400 * LEAP_NS;

/// The seconds in the 24 hours around a month end over which a smeared scale spreads its leap second.
const SMEAR_SECONDS: u64 = 86_400;

const HALF_SMEAR_NS: u64 = SMEAR_SECONDS / 2 * NANOS_PER_SECOND;

/// What the announcements of leap seconds say of the UTC month ends, the only instants at which a leap second falls.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Leaps<'a> {
    /// Each month end that carries a leap second, by the second since the Unix epoch at which the next month starts, and 1 for an inserted second or -1 for a removed one.
    pub(crate) seconds: &'a [(u64, i64)],
    /// Every other month end up to this second since the Unix epoch carries none. Of a later one nothing is known.
    pub(crate) known_until: u64,
}

/// The list `leap-seconds.list` of the International Earth Rotation and Reference Systems Service in its edition of 6 July 2026, which expires on 28 June 2027. Its leap seconds before 2016 are left out, since no clock that reads true time meets them again.
pub(crate) const LEAPS: Leaps<'static> = Leaps {
    seconds: &[(1_483_228_800, 1)],
    known_until: 1_814_140_800,
};

/// The smears that a life still running at a label can have met, each by the label at which it starts and its leap second: 1 inserted, -1 removed, 0 none.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Smears([(u64, i64); 3]);

impl Leaps<'_> {
    /// The smears that a pair whose stored deadline lies past `label` of `scale` can have met by then, or `None` where no month end among them carries a leap second and on a stepped scale. A month end that the table does not know counts as an inserted second.
    ///
    /// Such a pair was read at most `u32::MAX` ms before `label`. From half a smear ahead of that to half a smear behind `label` lie less than 51 days, which hold at most two month ends.
    pub(crate) fn smears(&self, scale: ClockScale, label: u64) -> Option<Smears> {
        if scale == ClockScale::UtcStepped {
            return None;
        }
        let oldest = label.saturating_sub(u32::MAX as u64 * 1_000_000 + HALF_SMEAR_NS);
        let mut day = oldest / (SMEAR_SECONDS * NANOS_PER_SECOND);
        let met = [(); 3].map(|()| {
            day = next_month(day);
            let end = day * SMEAR_SECONDS;
            let start = (end.saturating_mul(NANOS_PER_SECOND)).saturating_sub(HALF_SMEAR_NS);
            let leap = match self.seconds.iter().find(|(at, _)| *at == end) {
                _ if start >= label => 0,
                Some((_, leap)) => *leap,
                None => i64::from(end > self.known_until),
            };
            (start, leap)
        });
        met.iter()
            .any(|(_, leap)| *leap != 0)
            .then_some(Smears(met))
    }
}

impl Smears {
    /// The true time from the label `from` to the label `to` less the label time between them, in nanoseconds, rounded up, and below zero where removed seconds outweigh inserted ones: each label second of a smear lasts one part in 86,400 longer or shorter than a second.
    pub(crate) fn hidden_ns(&self, from: u64, to: u64) -> i64 {
        let met = |&(start, leap): &(u64, i64)| {
            let end = start.saturating_add(2 * HALF_SMEAR_NS);
            leap * to.min(end).saturating_sub(from.max(start)) as i64
        };
        let parts: i64 = self.0.iter().map(met).sum();
        -(-parts).div_euclid(SMEAR_SECONDS as i64)
    }
}

/// The day, counted from the Unix epoch, on which the month behind that of `day` starts, in years that start in March (Hinnant, *chrono-Compatible Low-Level Date Algorithms*, 2013).
pub(super) const fn next_month(day: u64) -> u64 {
    const fn start(year: u64, month: u64) -> u64 {
        year * 365 + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5
    }
    let days = day + 719_468;
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - start(year, 0);
    let (year, month) = (era * 400 + year, (5 * of_year + 2) / 153);
    let (year, month) = if month == 11 {
        (year + 1, 0)
    } else {
        (year, month + 1)
    };
    start(year, month) - 719_468
}

/// A physical time scale with its leap-second profile, in nanoseconds since the Unix epoch, as a clock contract and a provider name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClockScale {
    /// UTC with each leap second smeared linearly over the 24 hours around it, from noon UTC ahead of the month end to noon behind it. A host whose time source smears over other hours can have a load count a part of the second too little, and serve an object past its life by at most one second.
    UtcSmeared,
    /// UTC with each leap second stepped: an inserted leap second repeats one label and a removed one skips a label.
    UtcStepped,
}

impl ClockScale {
    /// The scale's byte in a root's clock contract.
    pub(crate) const fn code(self) -> u8 {
        match self {
            Self::UtcSmeared => 1,
            Self::UtcStepped => 2,
        }
    }

    /// On a stepped scale `span_ns` less this allowance, in nanoseconds, is a lower bound on the labels that pass in `span_ns` of true time, and on the true time that passes in `span_ns` of labels.
    ///
    /// A smeared scale repeats and skips no label, so its allowance is zero, and [`Smears::hidden_ns`] counts the true time that its labels hide or add.
    /// A stepped scale moves by one second at each leap second, and a leap second falls only at the end of a UTC month, so the allowance is one second for each month end that a span can hold.
    /// Two consecutive month ends lie at least 28 days less one second apart, a February of 28 days less the second removed at its end, so a shorter span holds at most one.
    /// Two consecutive months last at least 59 days less two seconds, so `k` consecutive months, for `k` of two or more, last at least `28 k` days, and every other span holds at most `max(2, span_ns / 28 days + 1)`.
    pub(crate) const fn leap_allowance_ns(self, span_ns: u128) -> u128 {
        match self {
            Self::UtcSmeared => 0,
            Self::UtcStepped if span_ns < MONTH_END_SPACING_NS - LEAP_NS => LEAP_NS,
            Self::UtcStepped if span_ns < MONTH_END_SPACING_NS => 2 * LEAP_NS,
            Self::UtcStepped => (span_ns / MONTH_END_SPACING_NS + 1) * LEAP_NS,
        }
    }

    pub(crate) const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::UtcSmeared),
            2 => Some(Self::UtcStepped),
            _ => None,
        }
    }
}

/// Why a provider reports a reading untrusted; the closed set every provider maps its conditions onto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Untrusted {
    /// The provider's source reports its clock status unknown, or a status this build does not name.
    Unknown,
    /// The source reports the clock disrupted, so its accuracy has no bound.
    Disrupted,
    /// The monotonic sample lies past the snapshot's void-after instant.
    Stale,
    /// The source carries a layout version this build does not read.
    Unsupported,
    /// The source holds a field outside its domain: a negative bound, a drift rate of at least one part per one, an invalid time value, a support flag other than 0 or 1, a bound past `u64`, or an instant after the provider's own later monotonic sample.
    Malformed,
    /// The source is absent or shorter than its layout.
    Missing,
    /// The source reports disruption detection disabled, so a disruption would go unseen.
    DisruptionSupportOff,
    /// The hypervisor's disruption marker cannot be read.
    MarkerUnavailable,
    /// The hypervisor's disruption marker differs from the one the source recorded.
    MarkerMismatch,
    /// A boot-time offset bracket showed a suspend after the snapshot was written.
    Suspended,
    /// Every attempt failed and no consistent snapshot was ever read.
    NoSnapshot,
    /// The snapshot shows no write at or after the provider's floor: its `as_of` is earlier than the floor, or it is the snapshot that a reading last found ahead of the clock.
    NoWriterUpdate,
    /// Every suspend bracket was wider than the provider's validated limit, or a clock read failed.
    UnboundedBracket,
    /// The source's writer can make its body stores visible to this CPU before the odd generation store that opens an update, so a snapshot read between two equal even generations may mix two updates.
    UnorderedWriter,
}

/// A provider's verdict on one reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Trust {
    Trusted,
    Untrusted(Untrusted),
}

/// One bounded physical-clock reading; the bounds are meaningful only when `trust` is [`Trust::Trusted`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reading {
    pub earliest: u64,
    pub latest: u64,
    pub trust: Trust,
}

impl Reading {
    /// An untrusted reading with no bounds.
    pub const fn untrusted(cause: Untrusted) -> Self {
        Self {
            earliest: 0,
            latest: 0,
            trust: Trust::Untrusted(cause),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartReading {
    pub sample: Option<u64>,
    pub reading: Reading,
    pub waits: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderShape {
    pub scale: ClockScale,
    /// `bytes` measures the size of the concrete [`PhysicalClock`] value behind the trait object.
    pub bytes: usize,
}

impl ProviderShape {
    pub fn of(clock: &dyn PhysicalClock) -> Self {
        Self {
            scale: clock.scale(),
            bytes: size_of_val(clock),
        }
    }
}

/// The seal that keeps every provider inside this crate: the volume reads exactly one provider kind in production.
pub(crate) mod sealed {
    pub trait Sealed {}
}

/// A bounded physical-clock provider a volume owns on its owner thread; [`SegmentV2`](super::SegmentV2) is its one production implementation.
///
/// [`read`](Self::read) runs on the publication path outside every storage gate; an implementation never blocks, allocates or calls into storage, and does constant work per call.
///
/// The contract admits a bounded number of system calls per `read` that the kernel answers from its own memory: clock samples, positioned reads of a memory-backed file or a device page, and opens, reads and stats of memory-backed files such as those under `/proc` and `/run`.
pub trait PhysicalClock: sealed::Sealed {
    /// The scale every reading of this provider names.
    fn scale(&self) -> ClockScale;

    /// One bounded reading, trusted or untrusted with one cause.
    fn read(&mut self) -> Reading;

    /// The month ends that a load counts by, the build's table by default. A volume asks once, at its attach, ahead of its load and its first publication, so an implementation may block here.
    fn leaps(&mut self) -> LeapTable {
        LeapTable::build(None)
    }
}
