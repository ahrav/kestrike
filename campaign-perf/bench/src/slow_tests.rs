use std::io;
use std::time::{Duration, Instant};

use crate::slow::{MAX_FACTOR, factor, patience, processor_ns, spent, stretch_ns};

#[test]
fn the_factor_is_a_decimal_above_0_and_at_most_the_bound() {
    assert_eq!(factor("0.9"), Ok(0.9));
    assert_eq!(factor("0.007556675062972292"), Ok(0.007556675062972292));
    assert_eq!(factor("1"), Ok(MAX_FACTOR));
    assert_eq!(factor("1.0"), Ok(1.0));
    let refused = [
        "", "0", "0.0", "1.5", "2", "-0.5", "+0.5", "1e-2", ".5", "5.", "nan", "inf", " 0.5",
        "0.5 ", "0.5.1", "0,5",
    ];
    for text in refused {
        assert!(factor(text).is_err(), "{text}");
    }
}

#[test]
fn the_stretch_is_the_factor_s_share_of_the_busy_time_rounded_up() {
    assert_eq!(stretch_ns(54_668_971_000, 0.9), Some(49_202_073_900));
    assert_eq!(stretch_ns(1_000, 0.0075), Some(8));
    assert_eq!(stretch_ns(1, 0.5), Some(1));
    assert_eq!(stretch_ns(0, 0.9), None);
    assert_eq!(stretch_ns(u64::MAX, 1.0), None);
}

#[test]
fn the_spend_ends_at_the_first_reading_that_holds_the_stretch() {
    let mut now = 1_000u64;
    let mut clock = || {
        now += 400;
        Ok(now)
    };
    assert_eq!(spent(1_000, Duration::from_secs(60), &mut clock), Ok(1_200));
    assert_eq!(now, 1_000 + 4 * 400);
}

#[test]
fn a_clock_that_fails_falls_or_stands_still_ends_the_spend_with_its_reason() {
    let mut failing = || Err(io::Error::other("no clock"));
    let said = spent(1, Duration::from_secs(60), &mut failing).expect_err("refused");
    assert!(said.contains("cannot be read: no clock"), "{said}");
    let mut readings = [9u64, 5].into_iter();
    let mut falling = || Ok(readings.next().expect("two readings"));
    let said = spent(1, Duration::from_secs(60), &mut falling).expect_err("refused");
    assert!(said.contains("fell"), "{said}");
    let mut still = || Ok(7);
    let begun = Instant::now();
    let said = spent(1_000, Duration::from_millis(50), &mut still).expect_err("refused");
    assert!(said.starts_with("0 of the stretch's 1000 ns"), "{said}");
    assert!(begun.elapsed() >= Duration::from_millis(50));
    assert!(begun.elapsed() < Duration::from_secs(30));
}

#[test]
fn the_process_s_clock_counts_the_processor_time_the_spend_takes() {
    let ahead = processor_ns().expect("the clock reads");
    let stretch = 20_000_000;
    let took = spent(stretch, patience(stretch), &mut processor_ns).expect("spent");
    let behind = processor_ns().expect("the clock reads");
    assert!(took >= stretch, "{took}");
    assert!(behind - ahead >= took, "{ahead} {behind} {took}");
    assert_eq!(patience(stretch), Duration::from_millis(60_200));
}
