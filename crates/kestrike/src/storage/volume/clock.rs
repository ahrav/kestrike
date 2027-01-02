//! The volume's physical-clock provider on the publication path: one provider reading and then one monotonic sample, taken outside every gate and shared by the publications of each turn whose own sample reads less than [`PAIR_NS`] past it, whether the reading converts or not, converted into the portable pair `bind` stores, with the absent pairs counted by cause and the provider's trust state and last trusted sample kept as the report the volume copies out.

use super::super::device::Disk;
use super::super::os::Platform;
#[cfg(test)]
use super::super::portable::plant::{Plant, planted};
use super::super::portable::{Absent, ClockReport, PhysicalClock, PortableExpiry, Reading, Trust};
use super::super::slot::deadline_seconds;
use super::attach::Volume;

/// Monotonic nanoseconds a provider reading and its sample serve publications. A publication's lifetime shortens by the clock contract's rate bound times the pair's age, at the full age one nanosecond for each part per million of the bound.
const PAIR_NS: u64 = 1_000_000;

/// [`Volume::expect_publication`] reads the provider again once the volume's tick reads this many microseconds past the last time it did.
const PAIR_AHEAD_US: u64 = PAIR_NS / 2_000;

/// The provider and what its readings showed.
pub(super) struct Clock {
    provider: Box<dyn PhysicalClock>,
    /// The latest provider reading and the monotonic sample after it; `None` until the first reading that is held.
    /// EXPIRY-SHORTENS holds for every deadline converted from a pair whose reading precedes its sample, so a pair serves each publication made within [`PAIR_NS`] of its sample. A reading that converts to no pair, such as one its provider reports untrusted, yields the same absence for each of those publications, so they share it too: publications read the provider at most once in each [`PAIR_NS`] of the monotonic clock while its samples succeed.
    pair: Option<(Reading, Option<u64>)>,
    /// The tick at which [`Volume::expect_publication`] read the provider last.
    expected_at: Option<u64>,
    /// The last conversion under `pair`: the live deadline in whole seconds and what it gave.
    converted: Option<(u32, Result<PortableExpiry, Absent>)>,
    pub(super) report: ClockReport,
    /// The pair of the highest reading among those of the publications that were admitted and those of the rows that the committed load read: each row that it judged, the expired ones included, and each row that a newer entry shadowed there. Absent before the first. It never falls, also when its member leaves. `Volume::admit_start` refuses a start that loads while the latest bound of that start's reading lies below it.
    pub(super) highest: PortableExpiry,
    /// The pair of the highest reading among the rows that a newer entry shadows in the warm load under way, each of which a later load can judge. The load's commit takes it into `highest`.
    pub(super) shadowed: PortableExpiry,
}

impl Clock {
    pub(super) fn new(provider: Box<dyn PhysicalClock>) -> Self {
        Self {
            provider,
            pair: None,
            expected_at: None,
            converted: None,
            report: ClockReport::default(),
            highest: PortableExpiry::ABSENT,
            shadowed: PortableExpiry::ABSENT,
        }
    }

    fn hold(&mut self, pair: (Reading, Option<u64>)) {
        self.pair = Some(pair);
        self.converted = None;
    }

    /// When present, `after` must be a monotonic sample taken after `reading`.
    fn note(&mut self, reading: &Reading, after: Option<u64>) {
        self.report.trust = Some(reading.trust);
        if reading.trust == Trust::Trusted && after.is_some() {
            self.report.last_trusted_at = after;
        }
    }
}

impl<P: Platform, D: Disk> Volume<'_, '_, P, D> {
    /// The portable pair of a publication whose live deadline is `expires_at_ticks`, converted under the storage's clock contract from the latest provider reading and the monotonic sample after it, or [`PortableExpiry::ABSENT`] with its cause counted once. The volume takes a new reading and sample here unless it holds a reading whose sample `turn`, or without one the monotonic clock, reads less than [`PAIR_NS`] past; a reading whose conversion fails stays held on the same terms.
    pub(crate) fn portable_expiry(
        &mut self,
        expires_at_ticks: u64,
        turn: Option<u64>,
    ) -> PortableExpiry {
        let (reading, sample) = match (self.clock.pair).filter(|pair| self.pair_serves(pair, turn))
        {
            Some(pair) => pair,
            None => {
                let pair = self.sample_clock();
                self.clock.hold(pair);
                pair
            }
        };
        self.clock.note(&reading, sample);
        let contract = self.storage.clock;
        #[cfg(test)]
        let contract = if planted(Plant::IgnoreRateBound) {
            super::super::portable::ClockContract {
                rate_error_ppb: 0,
                ..contract
            }
        } else {
            contract
        };
        let live_s = deadline_seconds(expires_at_ticks);
        let converted = match self.clock.converted {
            Some((of, converted)) if of == live_s => converted,
            _ => {
                let converted = PortableExpiry::of(&reading, &contract, sample, live_s);
                self.clock.converted = Some((live_s, converted));
                converted
            }
        };
        match converted {
            #[cfg(test)]
            Ok(expiry) if planted(Plant::ClampAsNever) && expiry.lifetime_ms == u32::MAX => {
                PortableExpiry {
                    deadline_ns: u64::MAX,
                    ..expiry
                }
            }
            Ok(expiry) => expiry,
            Err(cause) => {
                self.clock.report.absent.count(cause);
                PortableExpiry::ABSENT
            }
        }
    }

    /// Sampling before the provider reading keeps a recovered deadline's start at or before the reading's physical instant.
    pub(super) fn recovery_sample(&mut self) -> (Option<u64>, Reading) {
        let before = self.storage.platform.now_ticks();
        let reading = self.clock.provider.read();
        let after = self.storage.platform.now_ticks();
        if self.metadata.running() {
            let high = [before, after].into_iter().flatten().max();
            if let Some(high) = high {
                let floor = super::metadata::floor_of(&self.sample_floor);
                (self.sample_floor).set(super::metadata::Sample::of(Some(floor.max(high))));
            }
        }
        self.clock.note(&reading, after);
        (before, reading)
    }

    /// Whether `pair` serves a publication. With `turn` at `Some(t)` it does when its sample is present and `t.saturating_sub(sample)` is below [`PAIR_NS`], so a pair sampled after `t` serves. With `None` it does when a monotonic reading taken here lies at or above the sample and less than [`PAIR_NS`] past it.
    fn pair_serves(&self, pair: &(Reading, Option<u64>), turn: Option<u64>) -> bool {
        pair.1.is_some_and(|sample| match turn {
            Some(turn) => turn.saturating_sub(sample) < PAIR_NS,
            None => (self.storage.platform.now_ticks())
                .and_then(|now| now.checked_sub(sample))
                .is_some_and(|age| age < PAIR_NS),
        })
    }

    /// Takes the reading and the sample that a publication within [`PAIR_NS`] converts from, off that publication's path. The owner calls it behind the sends of a turn in which a fill took its upload's last fragment. A reading that is untrusted or has no sample behind it leaves the held pair. While the held pair is itself untrusted, the publications alone read the provider. [`portable_expiry`](Self::portable_expiry) alone decides whether a pair serves.
    pub(crate) fn expect_publication(&mut self, now: u64) {
        let recent = |at: u64| now.saturating_sub(at) < PAIR_AHEAD_US;
        let untrusted = |pair: &(Reading, Option<u64>)| pair.0.trust != Trust::Trusted;
        if self.clock.expected_at.is_some_and(recent)
            || self.clock.pair.as_ref().is_some_and(untrusted)
        {
            return;
        }
        self.clock.expected_at = Some(now);
        let pair = self.sample_clock();
        if pair.0.trust == Trust::Trusted && pair.1.is_some() {
            self.clock.hold(pair);
        }
    }

    #[cfg(test)]
    pub(crate) fn expected_at(&self) -> Option<u64> {
        self.clock.expected_at
    }

    /// The provider's reading and the monotonic sample after it.
    fn sample_clock(&mut self) -> (Reading, Option<u64>) {
        #[cfg(test)]
        if planted(Plant::SamplingOrder) {
            let sample = self.storage.platform.now_ticks();
            return (self.clock.provider.read(), sample);
        }
        let reading = self.clock.provider.read();
        (reading, self.storage.platform.now_ticks())
    }
}
