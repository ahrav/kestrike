//! The test-only recovery conversion against hand-computed values, each withheld cause in its order, the local rate bound, the boundary at or below which a pair stays `Expired` under `Recovery::retained`, and a seeded `u128` oracle in true time that every recovery planted control fails by name.

use std::cell::Cell;
use std::rc::Rc;

use super::super::seeded::SplitMix64;
use super::clock::{ClockScale, LEAPS, Leaps, Reading, Trust, Untrusted, next_month};
use super::contract::{CONTRACT_LEN, ClockContract};
use super::expiry::{NANOS_PER_MILLI, NANOS_PER_SECOND};
use super::pair::PortableExpiry;
use super::plant::{Plant, plant};
use super::recovery::{Recovery, Scenario, Withheld, oracle_accepts, recover, recovered_deadline};
use super::scripted::ScriptedClock;

pub(super) const E: u64 = 1_700_000_000 * NANOS_PER_SECOND;
pub(super) const M: u64 = 50 * NANOS_PER_SECOND;

pub(super) fn contract(rate_error_ppb: u32) -> ClockContract {
    ClockContract {
        scale: ClockScale::UtcSmeared,
        max_uncertainty_ns: 4_000_000,
        rate_error_ppb,
        provenance: 7,
    }
}

pub(super) fn root(rate_error_ppb: u32) -> [u8; CONTRACT_LEN] {
    contract(rate_error_ppb).encode()
}

pub(super) fn reading(earliest: u64, latest: u64) -> Reading {
    Reading {
        earliest,
        latest,
        trust: Trust::Trusted,
    }
}

/// The pair a writer stored from `[E, E + 2 ms]` with ten seconds of life.
pub(super) const PAIR: (u64, u32) = (E + 10 * NANOS_PER_SECOND, 10_000);

/// With zero rate error, a recovery reading `[E + 4 s, E + 4.002 s]` after the sample `M` leaves 5.998 s, so the local deadline is `deadline_seconds(M + 5.998 s)`.
#[test]
fn a_recovery_reading_leaves_the_life_after_its_latest_bound() {
    let latest = E + 4 * NANOS_PER_SECOND + 2_000_000;
    let recovered = recovered_deadline(
        PAIR,
        &root(0),
        &contract(0),
        &reading(E + 4 * NANOS_PER_SECOND, latest),
        Some(M),
    );
    assert_eq!(
        recovered,
        Ok(((M + 5_998 * NANOS_PER_MILLI) / NANOS_PER_SECOND) as u32)
    );
}

/// A local rate error of 100 ppm over 5.998 s removes 599,800 ns; the rounded deadline moves below a second boundary only when that margin crosses one, which the sample one millisecond past `M` arranges.
#[test]
fn a_local_rate_error_shortens_by_its_margin() {
    let before = M + 2_001_000;
    let read = reading(
        E + 4 * NANOS_PER_SECOND,
        E + 4 * NANOS_PER_SECOND + 2_000_000,
    );
    // `before + 5.998 s` is `M + 6.000001 s`, one second boundary past `M + 5 s`.
    assert_eq!(
        recovered_deadline(PAIR, &root(0), &contract(0), &read, Some(before)),
        Ok((M / NANOS_PER_SECOND + 6) as u32)
    );
    // Shortened by 599,800 ns the end falls to `M + 5.9994 s`.
    assert_eq!(
        recovered_deadline(PAIR, &root(0), &contract(100_000), &read, Some(before)),
        Ok((M / NANOS_PER_SECOND + 5) as u32)
    );
}

/// Recovery converts through the recovering host's rate bound even when the root's is smaller.
#[test]
fn recovery_uses_the_local_rate_bound_over_the_roots() {
    let before = M + 2_001_000;
    let read = reading(
        E + 4 * NANOS_PER_SECOND,
        E + 4 * NANOS_PER_SECOND + 2_000_000,
    );
    assert_eq!(
        recovered_deadline(PAIR, &root(1_000), &contract(100_000), &read, Some(before)),
        Ok((M / NANOS_PER_SECOND + 5) as u32)
    );
}

/// Each withheld cause refuses by name, in its order: the pair first, then the contract, the reading's trust and width, a backward step and expiry, then the clamp.
#[test]
fn each_withheld_cause_refuses_by_name() {
    let local = contract(0);
    let read = reading(
        E + 4 * NANOS_PER_SECOND,
        E + 4 * NANOS_PER_SECOND + 2_000_000,
    );
    let recover = |pair, root: &[u8; CONTRACT_LEN], reading: &Reading, before| {
        recovered_deadline(pair, root, &local, reading, Some(before))
    };
    assert_eq!(
        recover((E, 0), &root(0), &read, M),
        Err(Withheld::Malformed)
    );
    // A deadline at the lifetime's span would put the earliest bound at zero; the check runs before any subtraction.
    assert_eq!(
        recover((10 * NANOS_PER_SECOND, 10_000), &root(0), &read, M),
        Err(Withheld::Malformed)
    );
    assert_eq!(
        recover((1, u32::MAX), &root(0), &read, M),
        Err(Withheld::Malformed)
    );
    let stepped = ClockContract {
        scale: ClockScale::UtcStepped,
        ..local
    };
    assert_eq!(
        recover(PAIR, &stepped.encode(), &read, M),
        Err(Withheld::ContractMismatch)
    );
    let mut foreign_guarantee = root(0);
    foreign_guarantee[3] = 2;
    assert_eq!(
        recover(PAIR, &foreign_guarantee, &read, M),
        Err(Withheld::ContractMismatch)
    );
    assert_eq!(
        recover(PAIR, &root(0), &Reading::untrusted(Untrusted::Stale), M),
        Err(Withheld::Untrusted)
    );
    assert_eq!(
        recovered_deadline((E, 0), &root(0), &local, &read, None),
        Err(Withheld::Malformed)
    );
    assert_eq!(
        recovered_deadline(PAIR, &root(0), &local, &read, None),
        Err(Withheld::Untrusted)
    );
    let wide = reading(
        E + 4 * NANOS_PER_SECOND,
        E + 4 * NANOS_PER_SECOND + 4_000_001,
    );
    assert_eq!(
        recover(PAIR, &root(0), &wide, M),
        Err(Withheld::WidthExceeded)
    );
    assert_eq!(
        recover(PAIR, &root(0), &reading(E - 3_000_000, E - 1), M),
        Err(Withheld::BackwardStep)
    );
    // The latest bound at the written earliest bound is no backward step.
    assert!(recover(PAIR, &root(0), &reading(E - 2_000_000, E), M).is_ok());
    assert_eq!(
        recover(PAIR, &root(0), &reading(PAIR.0 - 2_000_000, PAIR.0), M),
        Err(Withheld::Expired)
    );
    // One nanosecond of remaining life rounds to no usable local lifetime at a whole-second sample.
    assert_eq!(
        recover(PAIR, &root(0), &reading(PAIR.0 - 2_000_001, PAIR.0 - 1), M),
        Err(Withheld::Expired)
    );
    // Two failures name the earlier: a malformed pair under a foreign contract, and an untrusted reading of excess width.
    assert_eq!(
        recover((E, 0), &stepped.encode(), &read, M),
        Err(Withheld::Malformed)
    );
    assert_eq!(
        recover(
            PAIR,
            &root(0),
            &Reading {
                trust: Trust::Untrusted(Untrusted::Stale),
                ..wide
            },
            M
        ),
        Err(Withheld::Untrusted)
    );
    let far = u64::from(u32::MAX) * NANOS_PER_SECOND;
    assert_eq!(recover(PAIR, &root(0), &read, far), Err(Withheld::Overflow));
}

/// A well-formed pair written in 1970 is long expired under a present-day reading.
#[test]
fn a_well_formed_1970_deadline_withholds_expired() {
    let pair = (10 * NANOS_PER_SECOND + 1, 10_000);
    assert_eq!(
        recovered_deadline(pair, &root(0), &contract(0), &reading(E, E + 1), Some(M)),
        Err(Withheld::Expired)
    );
}

/// A leap second removed at the end of 2016 would skip the stepped label 23:59:59, so the ten stepped seconds from 23:59:55 to the pair's deadline span nine true seconds. The smeared labels skip none there, so ten seconds are left.
///
/// The table in use names the second that was inserted that day. Ten seconds of smeared labels lie between the pair's reading, 23:59:45, and the load's, and hide `10 s / 86,400` = 115,740.7 ns, 115,741 rounded up. So 10 s less 115,741 ns are left, 9.999884259 s, nine whole seconds.
#[test]
fn a_stepped_recovery_ends_within_the_true_life_after_a_removed_leap_second() {
    let at = 1_483_228_795 * NANOS_PER_SECOND;
    let pair = (at + 10 * NANOS_PER_SECOND, 20_000);
    let stepped = ClockContract {
        scale: ClockScale::UtcStepped,
        ..contract(0)
    };
    assert_eq!(
        recovered_deadline(pair, &stepped.encode(), &stepped, &reading(at, at), Some(M)),
        Ok((M / NANOS_PER_SECOND + 9) as u32)
    );
    assert_eq!(
        under(&REMOVED, &contract(0), (at, at), M).deadline(pair),
        Ok((M / NANOS_PER_SECOND + 10) as u32)
    );
    assert_eq!(
        recovered_deadline(pair, &root(0), &contract(0), &reading(at, at), Some(M)),
        Ok((M / NANOS_PER_SECOND + 9) as u32)
    );
}

/// A table that knows every month end and no leap second.
const NONE: Leaps = Leaps {
    seconds: &[],
    known_until: u64::MAX,
};

/// A table in which the leap second at the end of 2016 was removed.
const REMOVED: Leaps = Leaps {
    seconds: &[(1_483_228_800, -1)],
    known_until: u64::MAX,
};

/// A table that knows no month end.
const UNKNOWN: Leaps = Leaps {
    seconds: &[],
    known_until: 0,
};

/// 2016-12-31T12:00:00Z in nanoseconds since the Unix epoch, where the smear of the leap second at the end of 2016 starts.
const SMEAR: u64 = 1_483_185_600 * NANOS_PER_SECOND;

/// A day of labels.
const DAY: u64 = 86_400 * NANOS_PER_SECOND;

/// The recovery under `local` and the month ends of `leaps`, from the reading `[earliest, latest]` after the sample `before`.
fn under(
    leaps: &Leaps<'_>,
    local: &ClockContract,
    (earliest, latest): (u64, u64),
    before: u64,
) -> Recovery {
    let read = reading(earliest, latest);
    Recovery::under(leaps, &local.encode(), local, &read, Some(before))
}

/// The whole seconds behind `M` that the recovery at the label `at` and the sample `M` gives `pair` under the month ends of `leaps`.
fn seconds_left(leaps: &Leaps<'_>, pair: (u64, u32), at: u64) -> Result<u32, Withheld> {
    let given = under(leaps, &contract(0), (at, at), M).deadline(pair);
    given.map(|second| second - (M / NANOS_PER_SECOND) as u32)
}

/// A writer whose steady clock runs fast by its whole rate bound of 200 ppm stores a pair at the start of an inserted second's smear, and a next owner that reads the label of its live deadline withholds it as expired.
///
/// The steady clock counts 36,007.2 seconds in 36,000 true seconds, so a sample at 4.8 seconds puts the live deadline of second 36,012 at 36,000 true seconds. The smear spreads 86,401 true seconds over 86,400 seconds of labels, so the label there is `36,000 * 86,400 / 86,401` = 35,999.583338155... seconds on. The 0.416661844 seconds of labels up to the stored deadline would carry a sample at 50.7 seconds past second 51.
#[test]
fn a_smeared_load_withholds_a_pair_at_its_live_deadline_in_an_inserted_leap_second() {
    let local = contract(200_000);
    let stored = PortableExpiry::of(&reading(SMEAR, SMEAR), &local, Some(4_800_000_000), 36_012);
    let stored = stored.unwrap();
    let pair = (stored.deadline_ns, stored.lifetime_ms);
    assert_eq!(pair, (SMEAR + 36_000 * NANOS_PER_SECOND, 36_000_000));
    let label = SMEAR + 35_999_583_338_156;
    assert_eq!(
        under(&LEAPS, &local, (label, label), 50_700_000_000).deadline(pair),
        Err(Withheld::Expired)
    );
}

/// 86,000 true seconds into the smear of an inserted second a day of life has 400 true seconds left, and its labels say 400.995358851 seconds. In the smear of a removed second they say 399.004618110 seconds. A label one nanosecond later leaves less than 400 seconds.
#[test]
fn a_day_of_life_has_its_true_rest_left_within_the_smear_of_either_leap_second() {
    let pair = (SMEAR + DAY, 86_400_000);
    for (leaps, on) in [(&LEAPS, 85_999_004_641_149), (&REMOVED, 86_000_995_381_890)] {
        assert_eq!(seconds_left(leaps, pair, SMEAR + on), Ok(400), "{leaps:?}");
        assert_eq!(
            seconds_left(leaps, pair, SMEAR + on + 1),
            Ok(399),
            "{leaps:?}"
        );
    }
}

/// A smear that lies ahead of the recovering reading changes nothing. One that has passed since the writer's reading takes an inserted second off the life and gives a removed one back. A month end that the table does not know counts as an inserted second.
#[test]
fn a_smear_counts_once_it_has_passed() {
    let read = SMEAR - 4_000 * NANOS_PER_SECOND;
    let pair = (read + 200_000 * NANOS_PER_SECOND, 200_000_000);
    let behind = SMEAR + DAY + 1_000 * NANOS_PER_SECOND;
    for (leaps, left) in [
        (&NONE, 108_600),
        (&LEAPS, 108_599),
        (&REMOVED, 108_601),
        (&UNKNOWN, 108_599),
    ] {
        assert_eq!(seconds_left(leaps, pair, SMEAR), Ok(196_000), "{leaps:?}");
        assert_eq!(seconds_left(leaps, pair, behind), Ok(left), "{leaps:?}");
    }
}

/// A smear starts twelve hours ahead of its month end and counts from there on. A pair read at 11:59 of the last day and loaded at 23:00 has passed eleven of the smear's 24 hours of labels, which hide 0.458333 seconds, so of 30 seconds of labels 29 whole seconds are left.
#[test]
fn a_smear_that_has_begun_counts_ahead_of_its_month_end() {
    let read = SMEAR - 60 * NANOS_PER_SECOND;
    let at = SMEAR + 11 * 3_600 * NANOS_PER_SECOND;
    let pair = (at + 30 * NANOS_PER_SECOND, 39_690_000);
    assert_eq!(pair.0 - 39_690 * NANOS_PER_SECOND, read);
    for (leaps, left) in [(&LEAPS, 29), (&UNKNOWN, 29), (&NONE, 30), (&REMOVED, 30)] {
        assert_eq!(seconds_left(leaps, pair, at), Ok(left), "{leaps:?}");
    }
}

/// A life of 49 days from the day ahead of the smear at the end of 2016 meets that of the end of January 2017 too. 34 days on, 15 days of labels are left, less a second for each of the two month ends that carries an inserted second or is unknown. A removed second gives one back.
#[test]
fn a_life_over_two_month_ends_gives_up_a_second_for_each() {
    const fn months(december: i64, january: i64) -> [(u64, i64); 2] {
        [(1_483_228_800, december), (1_485_907_200, january)]
    }
    const MONTHS: [[(u64, i64); 2]; 4] =
        [months(1, 1), months(1, -1), months(-1, -1), months(0, 1)];
    let pair = (SMEAR - DAY + 49 * DAY, 49 * 86_400_000);
    for (seconds, hidden) in MONTHS.iter().zip([2, 0, -2, 1]) {
        let leaps = Leaps { seconds, ..NONE };
        let left = seconds_left(&leaps, pair, SMEAR + 33 * DAY);
        assert_eq!(left.map(i64::from), Ok(15 * 86_400 - hidden), "{seconds:?}");
    }
    let left = seconds_left(&UNKNOWN, pair, SMEAR + 33 * DAY);
    assert_eq!(left, Ok(15 * 86_400 - 2));
}

/// The labels of an inserted second's smear hide one part in 86,400 of themselves, and those of a removed one run ahead by as much, from the first nanosecond of its 24 hours to the last and not outside them, whether the writer's reading, the recovering one or both lie inside. The part of a nanosecond that is left counts as time that has passed. A smear drops out of what a pair can have met once the longest lifetime lies between them.
#[test]
fn the_labels_of_a_smear_hide_time_from_its_first_nanosecond_to_its_last() {
    let met = |leaps: &Leaps<'_>, to: u64| leaps.smears(ClockScale::UtcSmeared, to);
    let hidden = |leaps: &Leaps<'_>, from: u64, to: u64| {
        let met = met(leaps, to);
        met.map_or(0, |met| met.hidden_ns(from, to))
    };
    let (noon, end) = (SMEAR + DAY / 2, SMEAR + DAY);
    let second = NANOS_PER_SECOND as i64;
    for (from, to, inserted, removed) in [
        (SMEAR - 1, SMEAR, 0, 0),
        (SMEAR, SMEAR + 1, 1, 0),
        (SMEAR, SMEAR + 86_400, 1, -1),
        (SMEAR, SMEAR + 86_401, 2, -1),
        (end - 1, end, 1, 0),
        (end, end + 1, 0, 0),
        (SMEAR - 5, noon, second / 2, -second / 2),
        (noon, end + 5, second / 2, -second / 2),
        (noon - DAY / 4, noon, second / 4, -second / 4),
        (SMEAR - 1, end + 1, second, -second),
    ] {
        let found = [&LEAPS, &REMOVED].map(|leaps| hidden(leaps, from, to));
        assert_eq!(found, [inserted, removed], "from {from} to {to}");
    }
    assert!(met(&LEAPS, SMEAR).is_none() && met(&LEAPS, SMEAR + 1).is_some());
    let longest = u64::from(u32::MAX) * NANOS_PER_MILLI;
    assert_eq!(hidden(&LEAPS, end - 1, end + longest - 1), 1);
    assert!(met(&LEAPS, end + longest).is_none());
}

/// Behind a removed second a life runs past its stored end by up to a second. A reading one nanosecond below that end gives a day of life the second. A reading at the end finds the pair expired, and a load frees its units where the earliest bound has reached the end too.
#[test]
fn a_removed_leap_second_lengthens_a_life_that_is_read_ahead_of_its_stored_end() {
    let pair = (SMEAR + DAY, 86_400_000);
    assert_eq!(seconds_left(&REMOVED, pair, pair.0 - 1), Ok(1));
    assert_eq!(seconds_left(&REMOVED, pair, pair.0), Err(Withheld::Expired));
    let retained = |earliest| {
        let read = (earliest, pair.0);
        under(&REMOVED, &contract(0), read, M).retained(pair)
    };
    assert_eq!(retained(pair.0), Err(Withheld::Expired));
    assert_eq!(retained(pair.0 - 1), Ok((M / NANOS_PER_SECOND) as u32));
}

/// The table in use knows that the end of May 2027 carries no leap second and does not know the end of June 2027. Up to noon of 30 June no load asks it for a smear.
#[test]
fn the_table_in_use_ends_between_may_and_june_of_2027() {
    let [may, june] = [1_811_764_800, 1_814_356_800].map(|noon| noon * NANOS_PER_SECOND);
    for (read, left) in [(may, 113_600), (june, 113_599)] {
        let pair = (read + 200_000 * NANOS_PER_SECOND, 200_000_000);
        assert_eq!(seconds_left(&LEAPS, pair, read + DAY), Ok(left), "{read}");
    }
    assert!(
        LEAPS.smears(ClockScale::UtcSmeared, E).is_none()
            && LEAPS.smears(ClockScale::UtcSmeared, june).is_none()
    );
    assert!(LEAPS.smears(ClockScale::UtcSmeared, june + 1).is_some());
}

/// From each day of 1970 to 2554, the years that a label can name, the next month starts where a count of the months' days puts it.
#[test]
fn the_next_month_starts_where_a_count_of_days_puts_it() {
    let mut first = 0;
    for year in 1970..2555u64 {
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let february = if leap { 29 } else { 28 };
        for days in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
            for day in first..first + days {
                assert_eq!(next_month(day), first + days, "day {day}, in {year}");
            }
            first += days;
        }
    }
}

/// A deterministic xorshift stream.
struct Seeds(u64);

impl Seeds {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

/// Runs seeded scenarios whose readings hold true time through [`recover`], sampling before reading with a scripted provider, and judges every recovered deadline by the oracle; `Err` names the first violation.
fn oracle_run() -> Result<usize, &'static str> {
    let mut seeds = Seeds(0x2545_F491_4F6C_DD1D);
    let mut judged = 0;
    for _ in 0..40_000 {
        let written_true = E + seeds.below(1 << 50);
        let written_early = seeds.below(2_000_001);
        let earliest = written_true - written_early;
        let lifetime_ms = 1 + seeds.below(10_000_000) as u32;
        let span = u64::from(lifetime_ms) * NANOS_PER_MILLI;
        let elapsed = seeds.below(span + span / 4);
        let recovered_true = written_true + elapsed;
        let (early, late) = (seeds.below(2_000_001), seeds.below(2_000_001));
        let before = NANOS_PER_SECOND + seeds.below(1 << 50);
        let gap = seeds.below(1_000_000);
        let (writer_rho, local_rho) = (seeds.below(500_000) as u32, seeds.below(1_000_000) as u32);
        let scenario = Scenario {
            deadline_ns: earliest + span,
            recovered_true,
            gap,
            before,
        };
        let (mut clock, script) = ScriptedClock::with_script();
        script.queue(&[reading(recovered_true - early, recovered_true + late)]);
        let taken = Rc::new(Cell::new(0usize));
        let counter = taken.clone();
        let mut sample = move || {
            counter.set(counter.get() + 1);
            before
        };
        let observed = taken.clone();
        let order = Cell::new(None);
        let result = {
            let probe = &order;
            struct Probe<'p> {
                inner: &'p mut dyn super::clock::PhysicalClock,
                taken: Rc<Cell<usize>>,
                seen: &'p Cell<Option<usize>>,
            }
            impl super::clock::sealed::Sealed for Probe<'_> {}
            impl super::clock::PhysicalClock for Probe<'_> {
                fn scale(&self) -> ClockScale {
                    self.inner.scale()
                }
                fn read(&mut self) -> Reading {
                    self.seen.set(Some(self.taken.get()));
                    self.inner.read()
                }
            }
            let mut probed = Probe {
                inner: &mut *clock,
                taken: observed,
                seen: probe,
            };
            recover(
                (earliest + span, lifetime_ms),
                &root(writer_rho),
                &contract(local_rho),
                &mut probed,
                &mut sample,
            )
        };
        if order.get() != Some(1) {
            return Err("the monotonic sample followed the reading");
        }
        if let Ok(seconds) = result {
            judged += 1;
            if !oracle_accepts(&scenario, local_rho, seconds) {
                return Err("a recovered deadline outlives the pair's deadline in true time");
            }
        }
    }
    Ok(judged)
}

/// Over seeded scenarios in true time, no recovered deadline ends after the pair's deadline, so no recovered lifetime exceeds the written lifetime minus the elapsed physical time.
#[test]
fn the_seeded_oracle_never_finds_a_recovered_deadline_past_the_pairs() {
    let judged = oracle_run().expect("every recovery shortens");
    assert!(judged > 10_000, "the seeds reach recovered deadlines");
}

/// Planted `RederiveTtl`: a deadline of the latest bound plus the stored lifetime ignores the elapsed time and fails the oracle.
#[test]
fn a_recovery_that_rederives_the_ttl_fails_the_oracle() {
    let _planted = plant(Plant::RederiveTtl);
    assert_eq!(
        oracle_run(),
        Err("a recovered deadline outlives the pair's deadline in true time")
    );
}

/// Planted `EarliestAtRecovery`: converting from the earliest bound counts the reading's width as life and fails the oracle.
#[test]
fn a_recovery_from_the_earliest_bound_fails_the_oracle() {
    let _planted = plant(Plant::EarliestAtRecovery);
    assert_eq!(
        oracle_run(),
        Err("a recovered deadline outlives the pair's deadline in true time")
    );
}

/// Planted `WriterRateAtRecovery`: converting through the writer's smaller rate bound on a host whose bound is larger fails the oracle.
#[test]
fn a_recovery_through_the_writers_rate_bound_fails_the_oracle() {
    let _planted = plant(Plant::WriterRateAtRecovery);
    assert_eq!(
        oracle_run(),
        Err("a recovered deadline outlives the pair's deadline in true time")
    );
}

/// Where no month end in reach of the longest life behind the reading carries a leap second or is unknown to the table, a load takes the label time up to the stored deadline as the life that is left. Over seeded readings between March 2017 and the end of June 2027 the table in use gives what `floor(rest * (1e9 - rho) / 1e9)` past the sample gives, in `u128` arithmetic.
#[test]
fn a_load_with_no_leap_second_in_reach_takes_the_labels_as_they_are() {
    const GIGA: u128 = NANOS_PER_SECOND as u128;
    let first = SMEAR + 60 * DAY;
    let last = 1_814_356_800 * NANOS_PER_SECOND;
    let mut seeds = Seeds(0x2545_F491_4F6C_DD1D);
    let mut alive = 0;
    for _ in 0..40_000 {
        let latest = first + seeds.below(last - first + 1);
        let lifetime_ms = 1 + seeds.below(u64::from(u32::MAX)) as u32;
        let span = u64::from(lifetime_ms) * NANOS_PER_MILLI;
        let rest = seeds.below(span + 1);
        let (rho, before) = (seeds.below(1_000_000) as u32, seeds.below(1 << 60));
        assert!(
            LEAPS.smears(ClockScale::UtcSmeared, latest).is_none(),
            "{latest}"
        );
        let found = under(&LEAPS, &contract(rho), (latest, latest), before)
            .deadline((latest + rest, lifetime_ms));
        let local = u128::from(rest) * (GIGA - u128::from(rho)) / GIGA;
        let second = (u128::from(before) + local) / GIGA;
        let expected = if second * GIGA <= u128::from(before) {
            Err(Withheld::Expired)
        } else {
            Ok(second as u32)
        };
        assert_eq!(
            found, expected,
            "{latest} {rest} {lifetime_ms} {before} {rho}"
        );
        alive += usize::from(found.is_ok());
    }
    assert!(
        alive > 30_000,
        "the seeds reach {alive} recovered deadlines"
    );
}

/// The label that a smeared clock shows `true_ns` of true time behind the day ahead of [`SMEAR`], rounded down and up, where `leap` seconds are inserted at the end of 2016: 86,400 seconds of labels pass in `86,400 + leap` true seconds.
fn label(leap: i64, true_ns: u64) -> [u64; 2] {
    let Some(true_ns) = true_ns.checked_sub(DAY) else {
        return [SMEAR - DAY + true_ns; 2];
    };
    let smear = 86_400_u64.saturating_add_signed(leap);
    if true_ns >= smear * NANOS_PER_SECOND {
        return [(SMEAR + true_ns).saturating_add_signed(-leap * NANOS_PER_SECOND as i64); 2];
    }
    let parts = u128::from(true_ns) * 86_400;
    let smear = u128::from(smear);
    [parts / smear, parts.div_ceil(smear)].map(|on| SMEAR + on as u64)
}

/// Runs seeded scenarios around the smear at the end of 2016, whose labels `leap` seconds slow or hurry, through the recovery under `leaps`, and judges each in true time. A recovered deadline may not outlive the writer's instant plus the lifetime. Where the stored end has not passed by the latest bound, it may end ahead of that by no more than the widths of the two readings in true time, which inside a smear last up to one part in 86,400 longer than their labels say, `spare` nanoseconds, the rate bound and the rounding. A pair that a load drops for good may be alive at no later reading, whatever the later table says. Returns how many deadlines and how many dropped pairs it judged, or the first violation.
fn smeared_run(leaps: &Leaps<'_>, leap: i64, spare: u64) -> Result<[usize; 2], &'static str> {
    let mut seeds = Seeds(0x9E37_79B9_7F4A_7C15);
    let [mut judged, mut dropped] = [0; 2];
    for _ in 0..40_000 {
        let written = seeds.below(3 * DAY);
        let longest_ms = [10_000, 1_000_000, 200_000_000][seeds.below(3) as usize];
        let lifetime_ms = 1 + seeds.below(longest_ms) as u32;
        let span = u64::from(lifetime_ms) * NANOS_PER_MILLI;
        let elapsed = seeds.below(span + span / 4);
        // A quarter of the readings lie within the last two seconds of the life, where a smear decides.
        let recovered = match seeds.below(4) {
            0 => written + span.saturating_sub(elapsed % (2 * NANOS_PER_SECOND)),
            _ => written + elapsed,
        };
        let [written_early, early, late] = [(); 3].map(|()| seeds.below(2_000_001));
        let (rho, gap) = (seeds.below(1_000_000) as u32, seeds.below(1_000_000));
        let before = NANOS_PER_SECOND + seeds.below(1 << 50);
        let pair = (label(leap, written)[0] - written_early + span, lifetime_ms);
        let read = |at: u64, leaps: &Leaps<'_>| {
            let [below, above] = label(leap, at);
            under(leaps, &contract(rho), (below - early, above + late), before)
        };
        let recovery = read(recovered, leaps);
        let scenario = Scenario {
            deadline_ns: written + span,
            recovered_true: recovered + gap,
            gap,
            before,
        };
        let passed = label(leap, recovered)[1] + late >= pair.0;
        let widths = written_early + late;
        let widths = widths + widths.div_ceil(86_400);
        let rest = (written + span).saturating_sub(recovered + widths + spare);
        let rest = if passed { 0 } else { rest };
        let least = u128::from(rest) * u128::from(NANOS_PER_SECOND - u64::from(rho));
        let least = before + (least / u128::from(NANOS_PER_SECOND)) as u64;
        match recovery.deadline(pair) {
            Ok(seconds) if !oracle_accepts(&scenario, rho, seconds) => {
                return Err("a recovered deadline outlives the pair's deadline in true time");
            }
            Ok(seconds) if u64::from(seconds) < least / NANOS_PER_SECOND => {
                return Err("a recovered deadline gives up life for a leap second");
            }
            Ok(_) => judged += 1,
            Err(Withheld::Expired) if least / NANOS_PER_SECOND > before / NANOS_PER_SECOND => {
                return Err("a recovery withholds a pair for a leap second");
            }
            Err(Withheld::Expired | Withheld::BackwardStep) => {}
            Err(other) => panic!("{other:?}"),
        }
        if recovery.retained(pair) == Err(Withheld::Expired) {
            dropped += 1;
            let later = recovered + seeds.below(2 * NANOS_PER_SECOND);
            let alive = |leaps: &&Leaps<'_>| read(later, leaps).deadline(pair).is_ok();
            if [&LEAPS, &REMOVED, &NONE, &UNKNOWN].iter().any(alive) {
                return Err("a later recovery judges a dropped pair alive");
            }
        }
    }
    Ok([judged, dropped])
}

/// Under a table that names the leap second at the end of 2016, of either sign, or knows that there is none, no recovered deadline outlives the life in true time and none gives up a part of it for the smear, but for the two nanoseconds that whole labels round away. A table that does not know the month end gives up at most one second where none came, and two where one was removed. No pair that a load drops for good is alive later.
#[test]
fn the_seeded_oracle_finds_no_life_gained_and_none_lost_around_a_smear() {
    for (leaps, leap, spare) in [
        (&LEAPS, 1, 2),
        (&NONE, 0, 2),
        (&REMOVED, -1, 2),
        (&UNKNOWN, 1, 2),
        (&UNKNOWN, 0, NANOS_PER_SECOND + 2),
        (&UNKNOWN, -1, 2 * NANOS_PER_SECOND + 2),
    ] {
        let found = smeared_run(leaps, leap, spare);
        assert!(
            found.is_ok_and(|[judged, dropped]| judged > 10_000 && dropped > 1_000),
            "{leaps:?} over {leap} seconds: {found:?}"
        );
    }
}

/// Planted `IgnoreSmear`: converting the labels that passed as true time outlives a pair behind an inserted second and gives up life behind a removed one, and fails the oracle on each.
#[test]
fn a_recovery_that_ignores_the_smear_fails_the_oracle() {
    let _planted = plant(Plant::IgnoreSmear);
    assert_eq!(
        smeared_run(&LEAPS, 1, 2),
        Err("a recovered deadline outlives the pair's deadline in true time")
    );
    assert_eq!(
        smeared_run(&REMOVED, -1, 2),
        Err("a recovered deadline gives up life for a leap second")
    );
}

/// Planted `SamplingOrder`: a recovery that reads before it samples fails the ordering check.
#[test]
fn a_recovery_that_reads_before_it_samples_fails_the_ordering_check() {
    let _planted = plant(Plant::SamplingOrder);
    assert_eq!(
        oracle_run(),
        Err("the monotonic sample followed the reading")
    );
}

/// The local lifetime recovery grants for `pair` from a reading whose latest bound lies one second below the written earliest bound, or the cause it withholds.
fn backward_step() -> Result<(), &'static str> {
    let read = reading(E - NANOS_PER_SECOND - 2_000_000, E - NANOS_PER_SECOND);
    match recovered_deadline(PAIR, &root(0), &contract(0), &read, Some(M)) {
        Err(Withheld::BackwardStep) => Ok(()),
        Ok(seconds) if u64::from(seconds) * NANOS_PER_SECOND - M > 10 * NANOS_PER_SECOND => {
            Err("a backward step extended the lifetime")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_backward_step_withholds() {
    assert_eq!(backward_step(), Ok(()));
}

/// Planted `ExtendOnBackwardStep`: converting a reading below the written earliest bound grants more than the written lifetime.
#[test]
fn a_recovery_that_converts_a_backward_step_extends_the_lifetime() {
    let _planted = plant(Plant::ExtendOnBackwardStep);
    assert_eq!(
        backward_step(),
        Err("a backward step extended the lifetime")
    );
}

/// The labels at which the smears of the table in use start, by a count of the days of each month from 1970 to 2554: twelve hours ahead of each month's start that the table gives an inserted second or does not know.
fn smears_in_use() -> Vec<u64> {
    let mut month = 0;
    let months = (0..585 * 12u64).map(|at| {
        let year = 1970 + at / 12;
        let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
        let days = match at % 12 {
            1 => 28 + u64::from(leap),
            3 | 5 | 8 | 10 => 30,
            _ => 31,
        };
        month += days * 86_400;
        month
    });
    let smeared = |at: &u64| LEAPS.seconds.contains(&(*at, 1)) || *at > LEAPS.known_until;
    let noon = |at: u64| (at - 43_200).checked_mul(NANOS_PER_SECOND);
    months.filter(smeared).filter_map(noon).collect()
}

/// The nanoseconds that `smears`, each of an inserted second, hide between the labels `from` and `to`: one part in 86,400 of the labels inside them, rounded up, and none where no smear meets the span.
fn hidden_by(smears: &[u64], from: u64, to: u64) -> u64 {
    let first = smears.partition_point(|noon| noon.saturating_add(DAY) <= from);
    let met = smears[first..].iter().take_while(|noon| **noon < to);
    let inside = met.map(|noon| to.min(noon.saturating_add(DAY)) - from.max(*noon));
    inside.sum::<u64>().div_ceil(86_400)
}

/// The conversion, which takes its floor in `u64` arithmetic, gives the `u128` formula's outcome, `floor(remaining * (1e9 - rho) / 1e9)` added to the sample in nanoseconds, over seeded pairs, readings, samples and rate bounds that reach the overflow, expiry and second boundaries.
///
/// The same pairs run through the default entry, which counts by the table in use. Wherever no smear of that table meets the labels from the pair's reading to the load's, the outcome is the formula's too. Elsewhere it is the formula's for a deadline that stands ahead by what the smears hide.
#[test]
fn the_conversion_matches_the_widened_formula() {
    let giga = u128::from(NANOS_PER_SECOND);
    let formula = |(deadline_ns, _): (u64, u32), latest: u64, before: u64, rho: u32| {
        let remaining = u128::from(deadline_ns - latest);
        let instant = u128::from(before) + remaining * (giga - u128::from(rho)) / giga;
        let seconds = instant / giga;
        if seconds * giga <= u128::from(before) {
            Err(Withheld::Expired)
        } else if seconds >= u128::from(u32::MAX) {
            Err(Withheld::Overflow)
        } else {
            Ok(seconds as u32)
        }
    };
    let mut rng = SplitMix64::new(1151);
    let mut next = || rng.next_u64();
    let mut outcomes = [0usize; 3];
    let smears = smears_in_use();
    let mut met = [0usize; 2];
    for round in 0..200_000u64 {
        let rho = match round % 4 {
            0 => 0,
            1 => 999_999_999,
            _ => (next() % 1_000_000_000) as u32,
        };
        let lifetime_ms = 1 + (next() % u64::from(u32::MAX)) as u32;
        let span = u64::from(lifetime_ms) * NANOS_PER_MILLI;
        let latest = span + next() % (u64::MAX - 2 * span);
        let deadline_ns = latest + 1 + next() % span.min(u64::MAX - latest);
        let before = match round % 3 {
            0 => next(),
            1 => next() % (u64::from(u32::MAX) * NANOS_PER_SECOND),
            _ => (next() % u64::from(u32::MAX)) * NANOS_PER_SECOND,
        };
        let pair = (deadline_ns, lifetime_ms);
        let local = contract(rho);
        let found = under(&NONE, &local, (latest, latest), before).deadline(pair);
        assert_eq!(
            found,
            formula(pair, latest, before, rho),
            "{pair:?} {latest} {before} {rho}"
        );
        let hidden = hidden_by(&smears, deadline_ns - span, latest);
        let ahead = (deadline_ns - hidden).max(latest);
        let read = reading(latest, latest);
        assert_eq!(
            recovered_deadline(pair, &root(rho), &local, &read, Some(before)),
            formula((ahead, lifetime_ms), latest, before, rho),
            "{hidden} hidden from {pair:?} {latest} {before} {rho}"
        );
        met[usize::from(hidden > 0)] += 1;
        outcomes[match found {
            Ok(_) => 0,
            Err(Withheld::Overflow) => 1,
            Err(_) => 2,
        }] += 1;
    }
    assert!(outcomes.iter().all(|&seen| seen > 1000), "{outcomes:?}");
    assert!(met.iter().all(|&seen| seen > 50_000), "{met:?}");
}

/// A pair that meets two refusals at once, a local deadline that rounds to a second at or before the sample and the `u32::MAX` whole-second clamp, withholds `Expired`: `Withheld` lists it ahead of `Overflow`, and the conversion refuses by the first cause in that order.
#[test]
fn a_deadline_that_rounds_to_the_sample_at_the_clamp_withholds_expired() {
    let clamp = u64::from(u32::MAX) * NANOS_PER_SECOND;
    // The deadline recovered at the sample `before` from a trusted reading whose latest bound leaves `remaining` nanoseconds before `PAIR`'s deadline.
    let recovered = |remaining: u64, before: u64| {
        let latest = PAIR.0 - remaining;
        recovered_deadline(
            PAIR,
            &root(0),
            &contract(0),
            &reading(latest - 1_000_000, latest),
            Some(before),
        )
    };
    // Each cause alone: 100 ns of life rounds down to the sample's own second, and five seconds of life from the clamp's instant pass the clamp.
    assert_eq!(
        recovered(100, clamp - NANOS_PER_SECOND + 5),
        Err(Withheld::Expired),
        "the rounded deadline at the sample's second, below the clamp"
    );
    assert_eq!(
        recovered(5 * NANOS_PER_SECOND, clamp),
        Err(Withheld::Overflow),
        "a deadline five seconds past the clamp's instant"
    );
    // Both at once: the sample lies five nanoseconds past the clamp's instant and 100 ns of life remain, so the local deadline rounds to the clamp's second, at or before the sample.
    assert_eq!(
        recovered(100, clamp + 5),
        Err(Withheld::Expired),
        "the first cause in `Withheld`'s order"
    );
    // Both again at the largest sample: 100 ns past `u64::MAX` nanoseconds lies past the clamp and rounds to the sample's own second, 18_446_744_073.
    assert_eq!(
        recovered(100, u64::MAX),
        Err(Withheld::Expired),
        "a sum past `u64::MAX` nanoseconds that rounds to the sample's second"
    );
    // The boundary, five nanoseconds into a second: `1e9 - 6` ns of life end one nanosecond before the next second and `1e9 - 5` ns end on it.
    assert_eq!(
        recovered(NANOS_PER_SECOND - 6, clamp + 5),
        Err(Withheld::Expired),
        "a life one nanosecond short of the sample's next second"
    );
    assert_eq!(
        recovered(NANOS_PER_SECOND - 5, clamp + 5),
        Err(Withheld::Overflow),
        "a life that reaches the sample's next second, past the clamp"
    );
    // Two seconds below the clamp the same life reaches second `u32::MAX - 1`, the largest that converts.
    assert_eq!(
        recovered(NANOS_PER_SECOND - 5, clamp - 2 * NANOS_PER_SECOND + 5),
        Ok(u32::MAX - 1),
        "a life that reaches the last second below the clamp"
    );
}

/// [`Recovery::retained`] keeps `Expired` only a pair whose deadline lies at or below the reading's earliest bound, less one second on a stepped scale: the pair every later recovery judges expired too. A pair one nanosecond above that boundary, which the reading's width or the sample's rounding alone expires, takes the sample's own whole second; an alive pair keeps [`Recovery::deadline`]'s answer; and a pair given the sample's second withholds `Overflow` at a sample whose whole second reaches the `u32::MAX` clamp.
#[test]
fn retained_keeps_expired_only_a_pair_at_or_below_the_earliest_bound() {
    let second = (M / NANOS_PER_SECOND) as u32;
    // The retained deadline of a pair that ends at `deadline`, under `local` from the reading `[earliest, latest]` after the sample `before`.
    let retained =
        |local: &ClockContract, (earliest, latest): (u64, u64), before: u64, deadline: u64| {
            let reading = reading(earliest, latest);
            Recovery::new(&local.encode(), local, &reading, Some(before))
                .retained((deadline, 10_000))
        };
    let smeared = contract(0);
    // A reading of zero width: a pair that ends at the reading expires there, and the rounding at `M` expires a pair with one nanosecond of life.
    assert_eq!(
        retained(&smeared, (E, E), M, E),
        Err(Withheld::Expired),
        "a deadline at the earliest bound"
    );
    assert_eq!(
        retained(&smeared, (E, E), M, E + 1),
        Ok(second),
        "a deadline one nanosecond above the earliest bound"
    );
    // A reading 2 ms wide: its latest bound expires both pairs, and the earliest bound alone decides which stays `Expired`.
    let wide = (E, E + 2 * NANOS_PER_MILLI);
    assert_eq!(
        retained(&smeared, wide, M, E),
        Err(Withheld::Expired),
        "a deadline at the earliest bound of a wide reading"
    );
    assert_eq!(
        retained(&smeared, wide, M, E + 1),
        Ok(second),
        "a deadline inside a wide reading"
    );
    // A stepped scale's labels repeat one second at an inserted leap second, so the boundary lies one second lower.
    let stepped = ClockContract {
        scale: ClockScale::UtcStepped,
        ..contract(0)
    };
    assert_eq!(
        retained(&stepped, (E, E), M, E - NANOS_PER_SECOND),
        Err(Withheld::Expired),
        "a stepped deadline one second below the earliest bound"
    );
    assert_eq!(
        retained(&stepped, (E, E), M, E - NANOS_PER_SECOND + 1),
        Ok(second),
        "a stepped deadline inside the repeated second"
    );
    assert_eq!(
        retained(&smeared, (E, E), M, PAIR.0),
        Ok(second + 10),
        "an alive pair keeps its converted deadline"
    );
    // A pair given the sample's own second names that second, and every deadline lies below the clamp's second.
    let clamp = u64::from(u32::MAX) * NANOS_PER_SECOND;
    assert_eq!(
        retained(&smeared, (E, E), clamp - NANOS_PER_SECOND, E + 1),
        Ok(u32::MAX - 1),
        "a sample in the last second below the clamp"
    );
    assert_eq!(
        retained(&smeared, (E, E), clamp, E + 1),
        Err(Withheld::Overflow),
        "a sample in the clamp's second"
    );
    assert_eq!(
        retained(&smeared, (E, E), clamp, E),
        Err(Withheld::Expired),
        "a pair at the earliest bound stays `Expired` at the clamp"
    );
}
