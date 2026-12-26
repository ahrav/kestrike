//! `coverage-page-near-cap` fires once per run, on the third consecutive report in which the shard's largest
//! coverage page holds at least nine tenths of the page capacity.

use super::controls::Step;
use super::{catalog, controls, fired, report, row};
use crate::failover::report::{Coverage, Gauge, VolumeEntry};

const NEAR: &str = "coverage-page-near-cap";

fn reports(largest: &[Gauge]) -> Vec<Step> {
    (largest.iter())
        .map(|&largest| {
            report(VolumeEntry {
                coverage: Coverage {
                    saturated: Gauge::known(0, 8),
                    largest,
                },
                ..controls::owner()
            })
        })
        .collect()
}

fn firings(largest: &[Gauge]) -> usize {
    fired(&row(&catalog(), NEAR), &reports(largest)).len()
}

#[test]
fn the_row_fires_on_the_third_consecutive_report_at_nine_tenths_of_the_page_capacity() {
    let (at, below) = (Gauge::known(9, 10), Gauge::known(899, 1_000));
    assert_eq!(firings(&[at, at]), 0, "two reports at nine tenths");
    assert_eq!(firings(&[at, at, at]), 1, "three reports at nine tenths");
    assert_eq!(firings(&[at; 9]), 1, "one firing for one run");
    assert_eq!(firings(&[below; 9]), 0, "899 of 1,000 bytes");
    assert_eq!(
        firings(&[at, at, below, at, at]),
        0,
        "a reading below ends the run"
    );
    assert_eq!(
        firings(&[Gauge::known(10, 10); 3]),
        1,
        "a full page that is not saturated"
    );
}

#[test]
fn a_page_gauge_that_reads_unavailable_fires_nothing_and_ends_a_run() {
    let (at, unread) = (Gauge::known(9, 10), Gauge::Unavailable);
    assert_eq!(firings(&[unread; 9]), 0);
    assert_eq!(firings(&[at, at, unread, at, at]), 0);
    assert_eq!(firings(&[at, at, unread, at, at, at]), 1);
}
