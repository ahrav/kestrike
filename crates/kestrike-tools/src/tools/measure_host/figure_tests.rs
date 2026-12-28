use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;

use super::super::unit::in_host_time;
use super::{
    Burst, COUNT_MAX, Latency, P50, P99, PhaseName, QUANTILES, Requests, Shared, idle, ranked,
};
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

fn read(burst: Burst, end_us: u64) -> Option<(u64, u64, Vec<u128>)> {
    let mut shared = Shared {
        name: PhaseName::Load,
        spans: vec![(1_000_000, end_us), (400_000, 40_000_000)],
        bytes: Vec::new(),
        requests: Requests::default(),
        burst,
        settled_bytes: vec![0; 2],
        ended: Vec::new(),
    };
    for (owner, row) in [
        (0, (21_000_000, 40)),
        (1, (1_500_000, 700)),
        (1, (26_000_000, 60)),
        (0, (20_999_999, 200)),
    ] {
        shared.count(owner, 1_000_000, row);
    }
    shared.ordered();
    let settled = shared.settled();
    settled.map(|settled| (settled.begin_us, settled.us, settled.bytes))
}

#[test]
fn a_settled_rate_leaves_out_the_burst_s_seconds_and_asks_five_behind_them() {
    let burst = Burst::Seconds(20);
    assert_eq!(
        read(burst, 26_000_000),
        Some((21_000_000, 5_000_000, vec![40, 60]))
    );
    assert_eq!(read(burst, 25_999_999), None);
    assert_eq!(read(burst, 2_000_000), None);
}

#[test]
fn a_settled_rate_leaves_out_the_burst_s_bytes_in_the_order_in_which_they_ended() {
    let ends = [700, 701, 900, 1_000].map(|bytes| read(Burst::Bytes(bytes), 30_000_000));
    let first = Some((1_500_000, 28_500_000, vec![240, 60]));
    let second = Some((20_999_999, 9_000_001, vec![40, 60]));
    assert_eq!(ends, [first, second.clone(), second, None]);
    assert_eq!(read(Burst::Bytes(1_001), 40_000_000), None);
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

#[test]
fn completions_of_one_instant_are_cut_alike_in_either_order_of_the_owners() {
    let read = |instant: &[(usize, u64)], swapped: usize| {
        let mut shared = Shared {
            name: PhaseName::Load,
            spans: vec![(0, 9_000_000); 2],
            bytes: Vec::new(),
            requests: Requests::default(),
            burst: Burst::Bytes(100),
            settled_bytes: vec![0; 2],
            ended: Vec::new(),
        };
        let instant = instant.iter();
        let instant = instant.map(|(owner, bytes)| (*owner, (2_000_000, *bytes)));
        for (owner, row) in instant.chain([(1, (3_000_000, 7))]) {
            shared.count(owner ^ swapped, 0, row);
        }
        shared.ordered();
        let settled = shared.settled().expect("a settled part");
        let mut bytes = settled.bytes;
        bytes.rotate_left(swapped);
        (settled.begin_us, settled.us, bytes)
    };
    for instant in [
        &[(0, 300), (1, 120)][..],
        &[(0, 120), (1, 120)],
        &[(0, 50), (1, 60), (0, 70)],
    ] {
        for swapped in [0, 1] {
            let settled = read(instant, swapped);
            assert_eq!(settled, (2_000_000, 7_000_000, vec![0, 7]), "{instant:?}");
        }
    }
}
