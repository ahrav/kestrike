use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;

use super::super::unit::in_host_time;
use super::{COUNT_MAX, Latency, P50, P99, QUANTILES, idle, ranked};
use crate::paths::tests::Scratch;

#[test]
fn a_count_above_the_limit_of_the_interval_keeps_its_nearest_rank_and_has_no_interval() {
    let [rank, low, high] = ranked(1 << 25, P99);
    assert_eq!(rank, Some(33_218_888));
    assert!(low.is_some() && low < rank && high > rank);
    let above = Some(33_218_889);
    assert_eq!(ranked(COUNT_MAX + 1, P99), [above, None, None]);
    let above = Some(16_777_217);
    assert_eq!(ranked(COUNT_MAX + 1, P50), [above, None, None]);
}

#[test]
fn an_owner_is_idle_under_one_tenth_of_an_even_share_also_where_most_owners_are() {
    assert_eq!(idle(&[19, 1]), None);
    assert_eq!(idle(&[20, 1]), Some(1));
    assert_eq!(idle(&[800, 1, 1, 1]), Some(1));
    assert_eq!(idle(&[0, 0]), Some(0));
}

#[test]
fn a_latency_of_no_request_has_no_quantile() {
    let none = Latency::of("fill-latency", &[], &QUANTILES, |_| true);
    let quantiles = none.submit_intended.map(|side| side.len());
    assert_eq!((none.count, quantiles), (0, [0, 0]));
}

#[test]
fn a_process_reads_the_host_s_clocks_in_the_first_time_namespace_or_on_a_kernel_with_none() {
    let scratch = Scratch::new("measure-host-namespaces");
    let (time, uts) = (scratch.0.join("time"), scratch.0.join("uts"));
    let kind = || in_host_time(&scratch.0).map_err(|error| error.kind());
    assert_eq!(kind(), Err(ErrorKind::NotFound));
    fs::write(&uts, "").expect("the entry is made");
    assert_eq!(kind(), Ok(true));
    fs::write(&time, "").expect("the entry is made");
    assert_eq!(kind(), Ok(false));
    fs::remove_file(&time).expect("the entry goes");
    symlink(scratch.0.join("absent"), &time).expect("the link is made");
    assert_eq!(kind(), Err(ErrorKind::NotFound));
}
