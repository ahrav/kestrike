use super::{COUNT_MAX, Latency, P50, P99, PhaseName, QUANTILES, Shared, idle, ranked};

#[test]
fn a_count_above_the_limit_of_the_interval_keeps_its_nearest_rank_and_has_no_interval() {
    let (rank, [low, high]) = ranked(1 << 25, P99);
    assert_eq!(rank, 33_218_888);
    assert!(low.is_some_and(|low| low < rank) && high.is_some_and(|high| high > rank));
    assert_eq!(ranked(COUNT_MAX + 1, P99), (33_218_889, [None, None]));
    assert_eq!(ranked(COUNT_MAX + 1, P50), (16_777_217, [None, None]));
}

#[test]
fn an_owner_is_idle_under_one_tenth_of_an_even_share_also_where_most_owners_are() {
    assert_eq!(idle(&[19, 1]), None);
    assert_eq!(idle(&[20, 1]), Some(1));
    assert_eq!(idle(&[800, 1, 1, 1]), Some(1));
    assert_eq!(idle(&[0, 0]), Some(0));
}

#[test]
fn a_window_holds_both_its_ends_and_a_latency_of_no_request_has_no_quantile() {
    let window = Shared {
        name: PhaseName::Steady,
        begin_us: 10,
        end_us: 20,
        bytes: Vec::new(),
    };
    let held = [9, 10, 20, 21].map(|end_us| window.holds(end_us));
    assert_eq!(held, [false, true, true, false]);
    let none = Latency::of(&[], &QUANTILES);
    assert_eq!(
        (none.count, none.submit.len(), none.intended.len()),
        (0, 0, 0)
    );
}
