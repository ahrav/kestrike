use std::time::{Duration, Instant};

use super::*;
use crate::storage::portable::outside_reader_tests::{Daemon, OrderedClock, number};

#[test]
fn outside_probe_restart_incarnations_read_the_segment() {
    let (Some(directory), Some(_)) = (
        std::env::var_os("OUTSIDE_CLOCK_DIR").map(std::path::PathBuf::from),
        std::env::var_os("OUTSIDE_CLOCK_STARTS"),
    ) else {
        return;
    };
    let period = Duration::from_millis(number("OUTSIDE_CLOCK_PERIOD_MS", 100));
    let delay = Duration::from_millis(number("OUTSIDE_CLOCK_DELAY_MS", 0));
    let first = Duration::from_millis(number("OUTSIDE_CLOCK_BACKOFF_MS", 1000));
    let cap = number("OUTSIDE_CLOCK_STARTS", 40);
    let (shift, steps) = (
        number("OUTSIDE_CLOCK_SHIFT", 0),
        number("OUTSIDE_CLOCK_TRIALS", 20),
    );
    let daemon = Daemon::start(&directory, period);
    std::thread::sleep(3 * period + period.mul_f64(shift as f64 / steps as f64));
    let (store, media) = warm_volume();
    let registry = own_holds();
    let before = shard_now(&store);
    let world = (&store, &registry, &media);
    let began = Instant::now();
    let (mut starts, mut live, mut backoff) = (0_u64, false, Duration::ZERO);
    let mut held = std::collections::BTreeMap::<String, u32>::new();
    while !live && starts < cap {
        let wait = first * (1_u32 << starts.saturating_sub(1).min(3));
        if starts > 0 {
            std::thread::sleep(wait);
            backoff += wait;
        }
        starts += 1;
        let clock = Box::new(OrderedClock::open(&daemon.segment, &daemon.marker));
        std::thread::sleep(delay);
        live = incarnation_clocked(world, None, clock, |brought, _, _| match brought {
            Ok(_) => true,
            Err(unbrought) => {
                let reason = owner(unbrought).open_reason().to_string();
                *held.entry(reason).or_default() += 1;
                false
            }
        });
    }
    println!(
        "OUTSIDE starts period_ms={} delay_ms={} shift={shift} starts={starts} live={live} attempts={} \
         backoff_ms={} took_ms={} held={held:?}",
        period.as_millis(),
        delay.as_millis(),
        shard_now(&store).attempts - before.attempts,
        backoff.as_millis(),
        began.elapsed().as_millis()
    );
    daemon.stop();
}
