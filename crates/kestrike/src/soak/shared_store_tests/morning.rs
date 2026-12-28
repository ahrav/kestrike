use std::time::{Duration, Instant};

use super::*;
use crate::storage::{ClockScale, PhysicalClock, SegmentV2};

/// The production reader over `segment` and the running host's marker device, opened as the soak's start opens it.
fn reader(segment: &Path) -> (SegmentV2, Duration) {
    let began = Instant::now();
    let marker = Path::new("/dev/vmclock0");
    let clock = SegmentV2::open_waiting(
        segment,
        marker,
        ClockScale::UtcSmeared,
        4,
        1_000_000,
        Duration::from_secs(30),
        || false,
        10_000_000,
    );
    (clock.unwrap(), began.elapsed())
}

#[test]
fn morning_soak_clock() {
    let (state, mut lock) = scratch("morning-clock");
    let (device, table) = (media(MEDIA), registry());
    let segment = state.join("shm0");
    for (what, bytes) in [
        ("no segment", None),
        ("an empty segment of a daemon that is gone", Some([0u8; 80])),
        ("no segment, a second start", None),
    ] {
        let _ = std::fs::remove_file(&segment);
        if let Some(bytes) = bytes {
            std::fs::write(&segment, bytes).unwrap();
        }
        let (mut clock, waited) = reader(&segment);
        let reading = PhysicalClock::read(&mut clock);
        let ran = run_clocked(&mut lock, &device, &table, (own(), 10), Box::new(clock));
        crate::native::morning_env_tests::morning_row(&format!(
            "ROW|soak clock|{what}|waited {waited:?}, read {reading:?}|{ran:?}"
        ));
    }
    let ran = run(&mut lock, &device, &table);
    crate::native::morning_env_tests::morning_row(&format!(
        "ROW|soak clock|a trusted clock behind them|none|{ran:?}"
    ));
    drop(lock);
    remove(&state);
}
