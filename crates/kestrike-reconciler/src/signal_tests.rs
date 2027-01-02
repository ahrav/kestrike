//! These tests read the lengths [`wait_until`] asks of the sleep it is given, over a clock the sleep steps.

use std::cell::{Cell, RefCell};
use std::io;
use std::time::Duration;

use super::wait_until;

/// The lengths `wait_until` asks while it waits 250 ms from a reading of 7 s, in the order asked, and the
/// clock's last reading. Each sleep steps the clock by the length asked and by `late_us`, the wake's delay.
///
/// No wait of these cases needs more than three sleeps and four readings, so the clock fails the case at a fifth
/// reading and the sleep at a fourth call. A wait that sleeps by a call of its own leaves this clock at 7 s
/// and would read it without end.
fn asked_over(late_us: u64) -> (Vec<Duration>, u64) {
    let now_us = Cell::new(7_000_000_u64);
    let (asked, readings) = (RefCell::new(Vec::new()), Cell::new(0));
    let clock = || {
        readings.set(readings.get() + 1);
        let asked = asked.borrow();
        assert!(
            readings.get() <= 4,
            "the wait read its clock a fifth time, behind the sleeps {asked:?}"
        );
        Ok(now_us.get())
    };
    let sleep = |length: Duration| {
        let mut asked = asked.borrow_mut();
        assert!(
            asked.len() < 3,
            "the wait asked for a fourth sleep, of {length:?}, behind {asked:?}"
        );
        asked.push(length);
        now_us.set(now_us.get() + u64::try_from(length.as_micros()).unwrap() + late_us);
    };
    let stopped = wait_until(7_250_000, clock, sleep).unwrap();
    assert!(!stopped);
    (asked.into_inner(), now_us.get())
}

/// A wait of 250 ms asks for 100 ms, 100 ms and 50 ms and ends with the clock at its deadline. A wait that asks
/// for the whole rest at once asks for 250 ms, and one that asks for 100 ms each time ends 50 ms late.
#[test]
fn a_wait_asks_for_what_is_left_to_its_deadline_in_sleeps_of_100_ms_at_most() {
    let (asked, ended_us) = asked_over(0);
    assert_eq!(asked, [100, 100, 50].map(Duration::from_millis));
    assert_eq!(ended_us, 7_250_000);
}

/// Where each wake comes 20 ms late, the clock reads 120 ms and 240 ms behind the wait's start, so the third
/// sleep is for the 10 ms that are left. A wait that counts down the lengths it asked for asks for 50 ms there.
///
/// Where each wake comes 24,750 us late, 500 us are left behind the second sleep, and the third sleep is for
/// them. A wait that ends once less than a millisecond is left asks twice and ends ahead of its deadline.
///
/// Where each wake comes 30 ms late, the clock reads 130 ms and 260 ms behind the wait's start, so the wait asks
/// twice and ends 10 ms behind its deadline. A wait that takes its end from the lengths it asked for asks a
/// third time.
#[test]
fn a_wait_asks_each_sleep_from_a_new_reading_of_its_clock() {
    let (asked, ended_us) = asked_over(20_000);
    assert_eq!(asked, [100, 100, 10].map(Duration::from_millis));
    assert_eq!(ended_us, 7_270_000);
    let (asked, ended_us) = asked_over(24_750);
    assert_eq!(asked, [100_000, 100_000, 500].map(Duration::from_micros));
    assert_eq!(ended_us, 7_274_750);
    let (asked, ended_us) = asked_over(30_000);
    assert_eq!(asked, [100, 100].map(Duration::from_millis));
    assert_eq!(ended_us, 7_260_000);
}

#[test]
fn a_wait_asks_for_no_sleep_at_its_deadline_or_behind_a_reading_that_fails() {
    let unasked = |_: Duration| panic!("the wait asked for a sleep");
    for now_us in [7_250_000, 7_250_001] {
        assert!(!wait_until(7_250_000, || Ok(now_us), unasked).unwrap());
    }
    let failed = wait_until(7_250_000, || Err(io::Error::other("no reading")), unasked);
    assert_eq!(failed.unwrap_err().to_string(), "no reading");
}
