use std::io::{self, Write};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::{Clocks, System};
use crate::hardware_host::probe::{chosen, role};

/// The monotonic reading advances at least as far as a sleep between two readings, and no further than
/// the time `Instant` counts around them.
#[test]
fn the_monotonic_reading_counts_nanoseconds() {
    let outer = Instant::now();
    let first = System.monotonic_ns().expect("the clock reads");
    thread::sleep(Duration::from_millis(20));
    let second = System.monotonic_ns().expect("the clock reads");
    let around = outer.elapsed();
    let between = Duration::from_nanos(second - first);
    assert!(between >= Duration::from_millis(20), "{between:?}");
    assert!(between <= around, "{between:?} within {around:?}");
}

/// The wall reading is the epoch's seconds.
#[test]
fn the_wall_reading_is_seconds_since_the_epoch() {
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after the epoch");
    let wall = System.wall();
    let after = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after the epoch");
    assert!(before.as_secs_f64() - 1e-6 <= wall && wall <= after.as_secs_f64() + 1e-6);
}

/// The role reads `CLOCK_MONOTONIC` through `clock_gettime` and writes the reading to standard
/// error in whole nanoseconds.
#[test]
fn monotonic_role() {
    if chosen("hardware_host::clock::tests::monotonic_role").is_none() {
        return;
    }
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `now` is a valid, writable `timespec` that outlives the call, and `clock_gettime`
    // writes only that struct.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    assert_eq!(read, 0, "clock_gettime: {}", io::Error::last_os_error());
    let reading = i128::from(now.tv_sec) * 1_000_000_000 + i128::from(now.tv_nsec);
    let written = io::stderr().write_all(reading.to_string().as_bytes());
    written.expect("the reading is written");
}

/// The child reads `CLOCK_MONOTONIC` through `clock_gettime` in the test's time namespace. The
/// test brackets the child's reading with `System.monotonic_ns()` readings to check that both
/// processes read the same clock. The test passes `/` to satisfy the role's admission
/// requirement.
#[test]
fn the_monotonic_reading_is_the_clock_other_processes_read() {
    let role_case = "hardware_host::clock::tests::monotonic_role";
    let (mut command, _start) = role(role_case, Path::new("/"));
    let before = System.monotonic_ns().expect("the clock reads");
    let output = command.output().expect("the role starts");
    let after = System.monotonic_ns().expect("the clock reads");
    assert!(output.status.success());
    let child: u64 = String::from_utf8(output.stderr)
        .expect("UTF-8")
        .trim()
        .parse()
        .expect("a number");
    assert!(
        before <= child && child <= after,
        "{before} <= {child} <= {after}"
    );
}
