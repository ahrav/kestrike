use super::super::device::AttachShape;
use super::pace::{HOLD_NEAR_FULL, HOLD_WRITES, Pace};
use crate::bind::DeviceKind;

const WINDOW: u64 = Pace::WINDOW_US;

const LIMIT: u64 = 400_000_000;

const AT_THE_LIMIT: u32 = 100_000_000;

fn sends(pace: &mut Pace, bytes: u32, end_us: u64) -> u32 {
    pace.sent(bytes);
    pace.begin_turn(end_us);
    pace.hold()
}

#[test]
fn a_window_at_the_limit_sets_the_hold_to_one_write_and_a_window_one_byte_below_it_to_two() {
    let mut pace = Pace::at(Some(LIMIT));
    pace.begin_turn(0);
    assert_eq!(pace.hold(), HOLD_WRITES);
    assert_eq!(
        sends(&mut pace, AT_THE_LIMIT, WINDOW - 1),
        HOLD_WRITES,
        "the window is open"
    );
    assert_eq!(sends(&mut pace, 0, WINDOW), HOLD_NEAR_FULL, "at the limit");
    assert_eq!(
        sends(&mut pace, AT_THE_LIMIT - 1, 2 * WINDOW - 1),
        HOLD_NEAR_FULL,
        "the next window is open"
    );
    assert_eq!(
        sends(&mut pace, 0, 2 * WINDOW),
        HOLD_WRITES,
        "one byte below"
    );
    assert_eq!(
        sends(&mut pace, 2 * AT_THE_LIMIT - 1, 4 * WINDOW),
        HOLD_WRITES,
        "one byte below over a window of twice the length"
    );
    assert_eq!(
        sends(&mut pace, 2 * AT_THE_LIMIT, 6 * WINDOW),
        HOLD_NEAR_FULL,
        "at the limit over a window of twice the length"
    );
}

#[test]
fn the_edge_is_three_quarters_of_the_rate_of_an_st1_volume_of_the_length_and_no_other_kind_has_one()
{
    const GIB: u64 = 1 << 30;
    let behind = |kind, length: u64, bytes: u32| {
        let near = |length| AttachShape::near_full_rate(kind, length);
        let mut pace = Pace::of(near, length);
        pace.begin_turn(7);
        sends(&mut pace, bytes, 7 + WINDOW)
    };
    for (gib, quarter) in [(5_120, 39_321_600), (12_800, 98_304_000)] {
        let hdd = |bytes| behind(DeviceKind::Hdd, gib * GIB, bytes);
        assert_eq!(hdd(quarter), HOLD_NEAR_FULL, "{gib} GiB");
        assert_eq!(hdd(quarter - 1), HOLD_WRITES, "{gib} GiB");
        for kind in [DeviceKind::Ebs, DeviceKind::Nvme] {
            assert_eq!(behind(kind, gib * GIB, u32::MAX), HOLD_WRITES, "{kind:?}");
        }
    }
}

#[test]
fn the_first_turn_opens_the_first_window_whatever_its_time_and_the_bytes_ahead_of_it_count_in_none()
{
    for first in [0, WINDOW, 1 << 50] {
        let mut pace = Pace::at(Some(LIMIT));
        assert_eq!(sends(&mut pace, u32::MAX, first), HOLD_WRITES, "{first}");
        assert_eq!(
            sends(&mut pace, AT_THE_LIMIT - 1, first + WINDOW),
            HOLD_WRITES,
            "{first}: the window holds its own bytes alone"
        );
        assert_eq!(
            sends(&mut pace, AT_THE_LIMIT, first + 2 * WINDOW),
            HOLD_NEAR_FULL,
            "{first}"
        );
    }
    let mut undriven = Pace::at(Some(1));
    undriven.sent(u32::MAX);
    assert_eq!(undriven.hold(), HOLD_WRITES, "no turn began");
}

#[test]
fn a_turn_whose_time_lies_before_the_window_s_start_leaves_the_window_open() {
    let mut pace = Pace::at(Some(LIMIT));
    pace.begin_turn(4 * WINDOW);
    assert_eq!(
        sends(&mut pace, AT_THE_LIMIT, WINDOW),
        HOLD_WRITES,
        "a step back"
    );
    assert_eq!(sends(&mut pace, 0, 5 * WINDOW), HOLD_NEAR_FULL);
}

#[test]
fn behind_a_second_with_no_write_the_hold_is_two_until_a_window_shows_the_rate_again() {
    const TURN: u64 = 1_000;
    const SECOND: u64 = 1_000_000;
    const A_TURN: u32 = (524_288_000 / 1_000) as u32;
    for turns_in_the_rest in [false, true] {
        for rest_from in [0, 100, 200] {
            let mut pace = Pace::at(Some(LIMIT));
            let mut now = 0;
            pace.begin_turn(now);
            for _ in 0..250 + rest_from {
                now += TURN;
                sends(&mut pace, A_TURN, now);
            }
            assert_eq!(pace.hold(), HOLD_NEAR_FULL, "premise: the full rate");
            let rested = now + SECOND;
            while turns_in_the_rest && now + TURN < rested {
                now += TURN;
                pace.begin_turn(now);
            }
            pace.begin_turn(rested);
            assert_eq!(pace.hold(), HOLD_WRITES, "behind the rest");
            let near = (1..=500)
                .find(|turn| sends(&mut pace, A_TURN, rested + turn * TURN) == HOLD_NEAR_FULL)
                .expect("two windows show the rate");
            let least = if turns_in_the_rest { 188 } else { 250 };
            assert!(
                (least..438).contains(&near),
                "the hold is one again behind {near} ms of the full rate"
            );
        }
    }
}
