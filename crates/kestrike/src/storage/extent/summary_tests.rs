//! The tests use summaries computed directly from 11-unit bitmaps as the oracle for summary updates.
//!
//! The bitmap oracle detects incorrect summaries at ties, node edges, boundary-crossing runs, and nodes extending past the volume.
//!
//! The split sweep accepts a recomputation wherever the split run's part was a longest run of its node, so three splits written out by hand pin which answer comes: `None` for an only longest run that does not cover its node, the two remainders for one that does, and the kept longest run beside a shorter split run.

use super::summary::{Summary, joined, split};

const UNITS: u64 = 11;

/// The summary of units `n0..n1` of `free`, where units past `free`'s length are taken.
fn read(free: &[bool], n0: u64, n1: u64) -> Summary {
    let at = |u: u64| free.get(u as usize).copied().unwrap_or(false);
    let start = (n0..n1).take_while(|&u| at(u)).count() as u64;
    let end = (n0..n1).rev().take_while(|&u| at(u)).count() as u64;
    let (mut max, mut run) = (0, 0);
    for u in n0..n1 {
        run = if at(u) { run + 1 } else { 0 };
        max = max.max(run);
    }
    Summary { start, max, end }
}

fn bitmaps() -> impl Iterator<Item = Vec<bool>> {
    (0..1u32 << UNITS).map(|bits| (0..UNITS).map(|u| bits >> u & 1 == 1).collect())
}

fn runs(free: &[bool]) -> Vec<(u64, u64)> {
    let mut found = Vec::new();
    let mut u = 0;
    while u < free.len() {
        if free[u] {
            let low = u;
            while u < free.len() && free[u] {
                u += 1;
            }
            found.push((low as u64, u as u64));
        }
        u += 1;
    }
    found
}

fn nodes() -> impl Iterator<Item = (u64, u64)> {
    (0..UNITS).flat_map(|n0| (n0 + 1..=UNITS + 2).map(move |n1| (n0, n1)))
}

#[test]
fn a_join_gives_the_summary_of_the_bitmap_after_it_in_every_node_it_overlaps() {
    let (mut crossing, mut edge, mut past_volume) = (0, 0, 0);
    for now in bitmaps() {
        for (low, high) in runs(&now) {
            let width = high - low;
            for taken in 1..1u32 << width {
                let mut was = now.clone();
                for i in 0..width {
                    if taken >> i & 1 == 1 {
                        was[(low + i) as usize] = false;
                    }
                }
                for (n0, n1) in nodes().filter(|&(n0, n1)| low < n1 && n0 < high) {
                    let got = joined(low, high, read(&was, n0, n1), n0, n1);
                    assert_eq!(
                        got,
                        read(&now, n0, n1),
                        "join {low}..{high} over {n0}..{n1} from {was:?}"
                    );
                    crossing += usize::from(low < n0 || high > n1);
                    edge += usize::from(low == n0 || high == n1);
                    past_volume += usize::from(n1 > UNITS);
                }
            }
        }
    }
    assert!(
        crossing > 0 && edge > 0 && past_volume > 0,
        "{crossing} {edge} {past_volume}"
    );
}

#[test]
fn a_split_is_exact_when_it_answers_and_answers_every_node_the_run_covers() {
    let (mut exact, mut covered, mut edge, mut recomputed, mut ties) = (0, 0, 0, 0, 0);
    let (mut crossing, mut past_volume) = (0, 0);
    // A split run whose part was its node's only longest run, where it covered the node and where it did not; one whose part tied with another longest run; and one shorter than its node's longest.
    let (mut only_covering, mut only_partial, mut tied, mut shorter) = (0, 0, 0, 0);
    for was in bitmaps() {
        let all = runs(&was);
        for &(low, high) in &all {
            for start in low..high {
                for end in start + 1..=high {
                    let mut now = was.clone();
                    now[start as usize..end as usize].fill(false);
                    for (n0, n1) in nodes().filter(|&(n0, n1)| start < n1 && n0 < end) {
                        let old = read(&was, n0, n1);
                        let part = high.min(n1) - low.max(n0);
                        edge += usize::from(low == n0 || high == n1);
                        crossing += usize::from(low < n0 || high > n1);
                        past_volume += usize::from(n1 > UNITS);
                        let only_longest = part == old.max && read(&now, n0, n1).max < old.max;
                        let covers = low <= n0 && n1 <= high;
                        only_covering += usize::from(only_longest && covers);
                        only_partial += usize::from(only_longest && !covers);
                        tied += usize::from(part == old.max && !only_longest);
                        shorter += usize::from(part < old.max);
                        match split([low, start, end, high], old, n0, n1) {
                            Some(sum) => {
                                assert_eq!(
                                    sum,
                                    read(&now, n0, n1),
                                    "split {start}..{end} of {low}..{high} over {n0}..{n1} in {was:?}"
                                );
                                exact += 1;
                                covered += usize::from(low <= n0 && n1 <= high);
                            }
                            None => {
                                assert!(
                                    part >= old.max,
                                    "a recomputation follows only a longest run's split"
                                );
                                assert!(
                                    !(low <= n0 && n1 <= high),
                                    "a covered node gets its summary"
                                );
                                recomputed += 1;
                                ties += usize::from(read(&now, n0, n1).max == old.max);
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(
        exact > 0
            && covered > 0
            && edge > 0
            && crossing > 0
            && past_volume > 0
            && recomputed > 0
            && ties > 0,
        "{exact} {covered} {edge} {crossing} {past_volume} {recomputed} {ties}"
    );
    assert!(
        only_covering > 0 && only_partial > 0 && tied > 0 && shorter > 0,
        "{only_covering} {only_partial} {tied} {shorter}"
    );
}

/// The oracle's own reading and run finder agree with a bitmap written out by hand.
#[test]
fn the_oracle_reads_a_bitmap_written_out_by_hand() {
    let free = [
        true, true, false, true, true, true, false, false, true, false,
    ];
    assert_eq!(runs(&free), [(0, 2), (3, 6), (8, 9)]);
    let summary = |start, max, end| Summary { start, max, end };
    assert_eq!(read(&free, 0, 10), summary(2, 3, 0));
    assert_eq!(read(&free, 4, 9), summary(2, 2, 1));
}

/// Taking `start..end` out of the run `low..high` of `was`, seen from the node `n0..n1`: the units of the run inside the node, the node's summary before the split, its unit reading after the split, and the answer of `split`.
fn split_case(
    was: &[bool],
    range: [u64; 4],
    n0: u64,
    n1: u64,
) -> (u64, Summary, Summary, Option<Summary>) {
    let mut now = was.to_vec();
    now[range[1] as usize..range[2] as usize].fill(false);
    let old = read(was, n0, n1);
    let part = range[3].min(n1) - range[0].max(n0);
    (part, old, read(&now, n0, n1), split(range, old, n0, n1))
}

/// Three splits written out by hand, each read against the units.
///
/// In the first the run `0..4` is the only longest run of the node `0..8` and does not cover it, so the summary is the caller's to recompute.
/// In the second the run `0..6` covers the node `2..4`, whose two remainders are all that is left.
/// The third is the sibling without the longest run: the run `6..8` is shorter than the node's longest run `0..4`, which stays.
#[test]
fn an_only_longest_run_is_recomputed_or_leaves_its_two_remainders() {
    let summary = |start, max, end| Summary { start, max, end };

    let was = [true, true, true, true, false, false, true, true];
    let (part, old, after, answer) = split_case(&was, [0, 1, 2, 4], 0, 8);
    assert_eq!((part, old.max), (4, 4), "the run is the node's longest");
    assert_eq!(after, summary(1, 2, 2), "no other run was as long");
    assert_eq!(
        answer, None,
        "the only longest run, cut inside a node it does not cover"
    );

    let was = [true, true, true, true, true, true, false, false];
    let (part, old, after, answer) = split_case(&was, [0, 3, 4, 6], 2, 4);
    assert_eq!((part, old.max), (2, 2), "the run covers the node");
    assert_eq!(after, summary(1, 1, 0));
    assert_eq!(
        answer,
        Some(after),
        "a covered node keeps its two remainders"
    );

    let was = [true, true, true, true, false, false, true, true];
    let (part, old, after, answer) = split_case(&was, [6, 6, 7, 8], 0, 8);
    assert_eq!(
        (part, old.max),
        (2, 4),
        "the run is shorter than the longest"
    );
    assert_eq!(after, summary(4, 4, 1));
    assert_eq!(
        answer,
        Some(after),
        "a shorter run leaves the node's longest run"
    );
}
