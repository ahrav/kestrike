//! Cases of the reply gap: each expected time is worked by hand from the window the module states, `e + g / 2` to `e + max(2 g, g / 2 + 100)` for the gap `g` and the event `e`, entered one outstanding period of 100 microseconds ahead of its start.

use super::gap::{GAP_CAP_US, ReplyGap};
use super::runtime::OUTSTANDING_PERIOD_US;

/// A gap that learned `first` from one request started at 0 and answered at `first`, which that answer ended. The last argument of each `turned` counts the requests its turn leaves awaited.
fn learned(first: u64) -> ReplyGap {
    let mut gap = ReplyGap::new();
    gap.turned(0, true, 0, 1);
    gap.turned(first, false, 1, 0);
    gap
}

#[test]
fn a_thread_that_holds_no_request_waits_to_its_period_s_end() {
    let mut gap = ReplyGap::new();
    assert_eq!(gap.within(1_000, 5_000), 6_000);
    // A datagram with no request held is no answer: it gives no event and no sample.
    gap.turned(1_000, false, 3, 0);
    assert_eq!(gap.within(1_000, 5_000), 6_000);
    gap.turned(2_000, true, 3, 1);
    assert_eq!(gap.within(2_099, 100), 2_099, "nothing was learned");
    assert_eq!(gap.within(2_100, 100), 2_200);
    // A request that ends with no answer, at its deadline, leaves no event behind it.
    gap.turned(2_050, false, 3, 0);
    assert_eq!(gap.within(2_060, 5_000), 7_060);
}

#[test]
fn with_nothing_learned_a_started_request_is_turned_for_through_one_outstanding_period() {
    let mut gap = ReplyGap::new();
    gap.turned(1_000, true, 0, 1);
    assert_eq!(gap.within(1_000, 100), 1_000);
    gap.turned(1_099, false, 0, 1);
    assert_eq!(gap.within(1_099, 100), 1_099);
    gap.turned(1_100, false, 0, 1);
    assert_eq!(gap.within(1_100, 100), 1_200);
}

#[test]
fn the_first_answer_is_the_gap_and_its_window_runs_from_half_the_gap_to_twice_it() {
    // The gap is 600: the window of an event at 10,000 runs from 10,300 to 11,200 and is entered at 10,200.
    let mut gap = learned(600);
    gap.turned(10_000, true, 1, 1);
    assert_eq!(gap.within(10_000, 100), 10_100);
    assert_eq!(gap.within(10_199, 100), 10_299);
    assert_eq!(gap.within(10_200, 100), 10_200);
    assert_eq!(gap.within(11_199, 100), 11_199);
    assert_eq!(gap.within(11_200, 100), 11_300);
    // A period under the outstanding one is asked for as it stands outside the window.
    assert_eq!(gap.within(10_199, 40), 10_239);
    assert_eq!(gap.within(11_200, 40), 11_240);
}

#[test]
fn a_later_answer_moves_the_gap_an_eighth_of_the_way() {
    // 600 and then 200: (7 × 600 + 200 + 4) / 8 = 550, whose window runs from 275 to 1,100 behind its event and is entered at 175.
    let mut gap = learned(600);
    gap.turned(10_000, true, 1, 1);
    gap.turned(10_200, false, 2, 0);
    gap.turned(20_000, true, 2, 1);
    assert_eq!(gap.within(20_174, 100), 20_274);
    assert_eq!(gap.within(20_175, 100), 20_175);
    assert_eq!(gap.within(21_099, 100), 21_099);
    assert_eq!(gap.within(21_100, 100), 21_200);
}

#[test]
fn an_answer_slower_than_the_cap_teaches_nothing_and_one_at_the_cap_is_learned() {
    // 400 stands behind an answer of 1,001: the window runs from 200 to 800 and is entered at 100.
    let mut slow = learned(400);
    slow.turned(10_000, true, 1, 1);
    slow.turned(10_000 + GAP_CAP_US + 1, false, 2, 0);
    slow.turned(20_000, true, 2, 1);
    assert_eq!(slow.within(20_099, 100), 20_199);
    assert_eq!(slow.within(20_100, 100), 20_100);
    assert_eq!(slow.within(20_799, 100), 20_799);
    assert_eq!(slow.within(20_800, 100), 20_900);
    // 400 and then 1,000: (7 × 400 + 1,000 + 4) / 8 = 475, whose window runs from 237 to 950 and is entered at 137.
    let mut capped = learned(400);
    capped.turned(10_000, true, 1, 1);
    capped.turned(10_000 + GAP_CAP_US, false, 2, 0);
    capped.turned(20_000, true, 2, 1);
    assert_eq!(capped.within(20_136, 100), 20_236);
    assert_eq!(capped.within(20_137, 100), 20_137);
    assert_eq!(capped.within(20_949, 100), 20_949);
    assert_eq!(capped.within(20_950, 100), 21_050);
}

#[test]
fn an_answer_is_the_next_event_while_its_request_is_held() {
    let mut gap = ReplyGap::new();
    gap.turned(0, true, 0, 1);
    // The first answer comes at 300 and leaves the request held: the gap is 300 and the event 300, so the window runs from 450 to 900 and is entered at 350.
    gap.turned(300, false, 1, 1);
    assert_eq!(gap.within(349, 100), 449);
    assert_eq!(gap.within(350, 100), 350);
    assert_eq!(gap.within(899, 100), 899);
    assert_eq!(gap.within(900, 100), 1_000);
    // The second comes 260 behind the first: (7 × 300 + 260 + 4) / 8 = 295, and the event is 560, so the window runs from 707 to 1,150 and is entered at 607.
    gap.turned(560, false, 2, 1);
    assert_eq!(gap.within(606, 100), 706);
    assert_eq!(gap.within(607, 100), 607);
    assert_eq!(gap.within(1_149, 100), 1_149);
    assert_eq!(gap.within(1_150, 100), 1_250);
}

#[test]
fn several_awaited_requests_open_the_window_at_the_event_and_teach_nothing() {
    // The gap is 600. A second request starts at 10,150 beside the one started at 10,000: the event is 10,150 and the window is entered there, in place of 10,350, and ends at 11,350.
    let mut gap = learned(600);
    gap.turned(10_000, true, 1, 1);
    assert_eq!(gap.within(10_100, 100), 10_200);
    gap.turned(10_150, true, 1, 2);
    assert_eq!(gap.within(10_150, 100), 10_150);
    assert_eq!(gap.within(11_349, 100), 11_349);
    assert_eq!(gap.within(11_350, 100), 11_450);
    // An answer at 10,250 ends one of the two, 100 behind the event. With two awaited it is no sample: the gap stays 600, and the one request left sleeps to 10,450, a period ahead of its window's start at 10,550.
    gap.turned(10_250, false, 2, 1);
    assert_eq!(gap.within(10_449, 100), 10_549);
    assert_eq!(gap.within(10_450, 100), 10_450);
    assert_eq!(gap.within(11_449, 100), 11_449);
    assert_eq!(gap.within(11_450, 100), 11_550);
}

#[test]
fn a_wait_stands_from_its_turn_to_its_period_s_end_whatever_was_learned() {
    for (first, awaited) in [0, 1, 99, 100, 250, GAP_CAP_US]
        .into_iter()
        .zip([1, 2].into_iter().cycle())
    {
        let mut gap = learned(first);
        gap.turned(5_000, true, 1, awaited);
        for period_us in [0, 50, OUTSTANDING_PERIOD_US, 5_000] {
            for now_us in (5_000..5_000 + 3 * GAP_CAP_US).step_by(7) {
                let within = gap.within(now_us, period_us);
                assert!(
                    (now_us..=now_us + period_us).contains(&within),
                    "a gap of {first} at {now_us} under a period of {period_us} waits to {within}"
                );
            }
        }
    }
}
