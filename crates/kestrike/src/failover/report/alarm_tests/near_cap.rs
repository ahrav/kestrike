//! `coverage-page-near-cap` fires once per run, on the first report in which the shard's largest coverage page
//! holds at least nine tenths of the page capacity.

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
fn the_row_fires_on_the_first_report_at_nine_tenths_of_the_page_capacity() {
    let (at, below) = (Gauge::known(9, 10), Gauge::known(899, 1_000));
    assert_eq!(firings(&[at]), 1, "one report at nine tenths");
    assert_eq!(firings(&[at; 9]), 1, "one firing for one run");
    assert_eq!(firings(&[below; 9]), 0, "899 of 1,000 bytes");
    assert_eq!(
        firings(&[at, at, below, at, at]),
        2,
        "a reading below ends the run"
    );
    let rising = [89, 92, 97, 10].map(|used| Gauge::known(used, 100));
    assert_eq!(firings(&rising[..1]), 0, "89 of 100 bytes");
    assert_eq!(
        (firings(&rising[..2]), firings(&rising)),
        (1, 1),
        "a page that reads 92 and 97 of 100 bytes and then saturates fires on the first of its two reports"
    );
    assert_eq!(
        firings(&[Gauge::known(10, 10)]),
        1,
        "a full page that is not saturated"
    );
}

#[test]
fn a_page_gauge_that_reads_unavailable_fires_nothing_and_ends_a_run() {
    let (at, unread) = (Gauge::known(9, 10), Gauge::Unavailable);
    assert_eq!(firings(&[unread; 9]), 0);
    assert_eq!(firings(&[at, at, unread, at, at]), 2);
}
