//! The `absent-pair` row fires when `entries.absent_pairs` increases in the owner's entry.

use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::{Open, capture_duties_under, policy};
use crate::failover::report::VolumeEntry;
use crate::failover::report::alarm_tests::{controls, fired_on_entries};
use crate::host::Exit;
use crate::host::duties::tests::{Filling, fill_bytes_until};
use crate::host::serve::loop_tests::{TRUSTED, staged_over};
use crate::host::serve::tests::{content, warm_volume_certified};
use crate::storage::FillPublishError;
use crate::storage::owner_fixture::{clock_width, set_clock};
use crate::storage::portable::{Absent, AbsentCounts, Reading, Trust, Untrusted};
use crate::storage::warm_sim::storage;

const ROW: &str = "absent-pair";

/// The FILL deadline uses monotonic nanoseconds.
const LIVE_NS: u64 = 10_000_000_000;

struct Seen {
    fill: Option<Result<(), FillPublishError>>,
    before_and_after: [VolumeEntry; 2],
    absent: AbsentCounts,
}

impl Seen {
    fn counts(&self) -> [u64; 2] {
        self.before_and_after
            .map(|entry| entry.absent_pairs.unwrap())
    }

    fn of(&self, cause: Absent) -> (u64, u64) {
        (self.absent.of(cause), self.absent.total())
    }
}

/// `reading` enters the stage clock queue before the FILL starts. When the FILL is ready, `Some(sample)` sets the
/// storage clock before the publication attempt.
fn filled_under(reading: Reading, sample: Option<u64>) -> Seen {
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = capture_duties_under(&stage, policy());
        let storage = stage.storage;
        let script = stage.clock.clone();
        let payload = content(9, 9);
        let mut filling: Filling<'_> = None;
        let (mut fill, mut before, mut after) = (None, None, None);
        let mut absent = AbsentCounts::default();
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                if duties.open == Open::Opened && fill.is_none() {
                    if before.is_none() {
                        before = owner.report_entry(now, &duties.observed());
                        script.queue(&[reading]);
                    }
                    let ready = (filling.as_ref())
                        .is_some_and(|(fill, _)| owner.fill_progress(fill).is_ready());
                    if let Some(sample) = sample.filter(|_| ready) {
                        set_clock(storage, &[Some(sample), Some(1)]);
                    }
                    fill = fill_bytes_until(owner, storage, &mut filling, (9, &payload), LIVE_NS);
                    if fill.is_some() {
                        after = owner.report_entry(now, &duties.observed());
                        absent = owner.volume_report().clock.absent;
                    }
                }
                let idle = storage.with_suffix(|log| log.idle()).unwrap_or(false);
                ended.set(fill.is_some() && idle);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        Seen {
            fill,
            before_and_after: [before, after].map(|entry| entry.expect("the owner's entry")),
            absent,
        }
    })
}

#[test]
fn a_fill_under_an_untrusted_reading_raises_the_entry_s_count_and_fires_the_row_on_that_report() {
    let untrusted = Reading {
        trust: Trust::Untrusted(Untrusted::Unknown),
        ..TRUSTED
    };
    let seen = filled_under(untrusted, None);
    assert_eq!(seen.fill, Some(Ok(())));
    assert_eq!(seen.of(Absent::Untrusted), (1, 1));
    assert_eq!(seen.counts(), controls::absent_pair().fault);
    assert_eq!(fired_on_entries(ROW, &seen.before_and_after[..1]), 0);
    assert_eq!(fired_on_entries(ROW, &seen.before_and_after), 1);
}

#[test]
fn a_fill_under_a_trusted_reading_inside_the_contract_s_width_leaves_the_count_at_zero_and_the_row_quiet()
 {
    let seen = filled_under(TRUSTED, None);
    assert_eq!(seen.fill, Some(Ok(())));
    assert_eq!(seen.absent, AbsentCounts::default());
    assert_eq!(seen.counts(), controls::absent_pair().clean);
    assert_eq!(fired_on_entries(ROW, &seen.before_and_after), 0);
}

#[test]
fn a_fill_whose_live_deadline_has_passed_at_the_sample_counts_under_its_own_cause_and_leaves_the_field_and_the_row()
 {
    let seen = filled_under(TRUSTED, Some(LIVE_NS));
    assert_eq!(seen.fill, Some(Ok(())));
    assert_eq!(seen.of(Absent::LiveDeadlinePassed), (1, 1));
    assert_eq!(seen.counts(), controls::absent_pair().clean);
    assert_eq!(fired_on_entries(ROW, &seen.before_and_after), 0);
}

#[test]
fn a_fill_under_a_reading_wider_than_the_contract_s_maximum_counts_as_the_untrusted_one_does() {
    let wide = Reading {
        latest: TRUSTED.earliest + clock_width(&storage(1)) + 1,
        ..TRUSTED
    };
    let seen = filled_under(wide, None);
    assert_eq!(seen.fill, Some(Ok(())));
    assert_eq!(seen.of(Absent::WidthExceeded), (1, 1));
    assert_eq!(seen.counts(), controls::absent_pair().fault);
    assert_eq!(fired_on_entries(ROW, &seen.before_and_after[..1]), 0);
    assert_eq!(fired_on_entries(ROW, &seen.before_and_after), 1);
}
