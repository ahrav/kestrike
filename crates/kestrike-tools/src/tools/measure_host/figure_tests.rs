use super::{COUNT_MAX, P50, P99, idle, ranked};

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
