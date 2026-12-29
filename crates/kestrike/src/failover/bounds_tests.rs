//! Bounds validation tests.

use super::bounds::{Bounds, BoundsError, Parameter};

/// Each zero bound refuses by name, in the order the parameters are listed.
#[test]
fn a_zero_bound_refuses_by_name() {
    for (parameter, args) in [
        (Parameter::RegistrantMax, (0, 2, 100, 10, 20, 5)),
        (Parameter::RetryMax, (8, 0, 100, 10, 20, 5)),
        (Parameter::Window, (8, 2, 0, 10, 20, 5)),
        (Parameter::ReportDeadline, (8, 2, 100, 0, 20, 5)),
        (Parameter::ReportPeriod, (8, 2, 100, 10, 0, 5)),
    ] {
        let (n_reg, n_retry, delta, t_report, p_report, tau) = args;
        assert_eq!(
            Bounds::new(n_reg, n_retry, delta, t_report, p_report, tau),
            Err(BoundsError::Zero(parameter))
        );
    }
}

/// `Bounds::new` requires `delta > max(P_report, T_report) + T_report + tau`. At equality, `WindowTooShort.needed_above` gives the exact threshold.
#[test]
fn the_window_must_exceed_the_larger_of_period_and_deadline_plus_deadline_and_clock_error() {
    assert_eq!(
        Bounds::new(8, 2, 35, 10, 20, 5),
        Err(BoundsError::WindowTooShort {
            window: 35,
            needed_above: 35
        })
    );
    let bounds = Bounds::new(8, 2, 36, 10, 20, 5).unwrap();
    assert_eq!((bounds.window(), bounds.report_deadline()), (36, 10));
    assert_eq!((bounds.registrant_max(), bounds.retry_max()), (8, 2));
    // Because the deadline exceeds the period, it counts twice toward `needed_above`: 20 + 20 + 5 = 45.
    assert_eq!(
        Bounds::new(8, 2, 45, 20, 10, 5),
        Err(BoundsError::WindowTooShort {
            window: 45,
            needed_above: 45
        })
    );
    let bounds = Bounds::new(8, 2, 46, 20, 10, 5).unwrap();
    assert_eq!((bounds.window(), bounds.report_period()), (46, 10));
    assert_eq!(
        Bounds::new(8, 2, u64::MAX, u64::MAX, 1, 0),
        Err(BoundsError::Overflow)
    );
    assert!(Bounds::new(8, 2, 3, 1, 1, 0).is_ok());
    assert_eq!(
        Bounds::new(8, 2, 1, 1, 1, 0),
        Err(BoundsError::WindowTooShort {
            window: 1,
            needed_above: 2
        })
    );
}

#[test]
fn zero_refusal_order_and_clock_error_overflow_are_checked() {
    for (parameter, args) in [
        (Parameter::RegistrantMax, (0, 0, 0, 0, 0, 0)),
        (Parameter::RetryMax, (8, 0, 0, 0, 0, 0)),
        (Parameter::Window, (8, 2, 0, 0, 0, 0)),
        (Parameter::ReportDeadline, (8, 2, 100, 0, 0, 0)),
    ] {
        let (n_reg, n_retry, delta, t_report, p_report, tau) = args;
        assert_eq!(
            Bounds::new(n_reg, n_retry, delta, t_report, p_report, tau),
            Err(BoundsError::Zero(parameter))
        );
    }
    assert_eq!(
        Bounds::new(8, 2, u64::MAX, 1, 1, u64::MAX - 1),
        Err(BoundsError::Overflow)
    );
}

/// `N_reg` covers the recorded pairs exactly when it reaches the record's cap, and the pair cap is the smaller of
/// the two.
#[test]
fn registrant_bound_covers_the_recorded_pairs_at_the_record_cap() {
    let at = |n| Bounds::new(n, 2, 36, 10, 20, 5).unwrap();
    assert!(!at(7).covers_recorded_pairs());
    assert!(at(8).covers_recorded_pairs());
    assert!(at(9).covers_recorded_pairs());
    assert_eq!(
        [
            at(1).pair_cap(),
            at(7).pair_cap(),
            at(8).pair_cap(),
            at(u32::MAX).pair_cap()
        ],
        [1, 7, 8, 8]
    );
}

/// PATIENCE: the patience of each row, worked by hand as the lesser of `(delta - tau - 1) / 2` and
/// `delta - tau - P_report - T_report - 1`, and the deadline where that is less. Rows are
/// `(delta, T_report, P_report, tau, patience)`.
const PATIENT: [(u64, u64, u64, u64, u64); 7] = [
    // 9,999 / 2 = 4,999 beside 10,000 - 100 - 100 - 1 = 9,799.
    (10_000, 100, 100, 0, 4_999),
    // 9,998,999 / 2 = 4,999,499 beside 9,998,999 - 1,000,000 - 100,000 = 8,898,999.
    (10_000_000, 100_000, 1_000_000, 1_000, 4_999_499),
    // A period above half the window: 4,999 beside 9,999 - 6,000 - 100 = 3,899, which is below the period.
    (10_000, 100, 6_000, 0, 3_899),
    // 94 / 2 = 47 beside 94 - 20 - 10 = 64.
    (100, 10, 20, 5, 47),
    // A window one above its bound of 35: 30 / 2 = 15 beside 30 - 20 - 10 = 0, so the deadline stands.
    (36, 10, 20, 5, 10),
    // 249 / 2 = 124 beside 249 - 100 - 100 = 49, below the deadline of 100.
    (250, 100, 100, 0, 100),
    // A deadline above the period: 999 / 2 = 499 beside 999 - 10 - 300 = 689.
    (1_000, 300, 10, 0, 499),
];

/// The two inequalities PATIENCE states for a patience `r`.
fn holds(row: (u64, u64, u64, u64, u64), r: u64) -> bool {
    let (delta, t_report, p_report, tau, _) = row;
    delta > p_report.max(r) + r + tau && delta > p_report + r + t_report + tau
}

#[test]
fn patient_bounds_take_the_greatest_patience_the_window_holds_or_keep_the_deadline() {
    for row in PATIENT {
        let (delta, t_report, p_report, tau, patience) = row;
        let bounds = Bounds::new(8, 2, delta, t_report, p_report, tau).unwrap();
        assert_eq!(
            bounds.report_patience(),
            t_report,
            "{row:?}: bounds as built wait for a Report's deadline"
        );
        let patient = bounds.patient(tau);
        assert_eq!(patient.report_patience(), patience, "{row:?}");
        assert_eq!(
            (
                patient.window(),
                patient.report_deadline(),
                patient.report_period()
            ),
            (delta, t_report, p_report),
            "{row:?}: the patience changes no other bound"
        );
        match patience > t_report {
            true => assert!(
                holds(row, patience) && !holds(row, patience + 1),
                "{row:?}: both inequalities hold at the patience and one fails a unit above it"
            ),
            false => assert!(
                !holds(row, t_report + 1),
                "{row:?}: no patience above the deadline holds both inequalities"
            ),
        }
    }
    assert!(
        PATIENT.iter().any(|row| row.4 == row.1) && PATIENT.iter().any(|row| row.4 < row.2),
        "the rows hold a patience at its deadline and one below its period"
    );
}
