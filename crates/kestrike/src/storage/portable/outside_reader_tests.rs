//! The probe tests how the delay after reader construction affects trust in a protocol v2 reading. [`Daemon`]
//! rewrites an 80-byte segment file in place once a period, and each trial takes one reading at a set delay after it
//! constructs its readers.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::super::os::{clock_ticks, read_at};
use super::clock::{ClockScale, PhysicalClock, Reading, Trust, Untrusted};
use super::expiry::NANOS_PER_SECOND;
use super::segment_v2::{BODY_LEN, ClockId, HEADER_LEN, Host, MARKER_LEN, Reader, SegmentV2};

const MAGIC: [u8; 8] = [0x4E, 0x5A, 0x4D, 0x41, 0x00, 0x02, 0x42, 0x43];
const MARKER_MAGIC: u32 = 0x4B4C_4356;
const MARKER: u64 = 0xD15C;
const SYNCHRONIZED: i32 = 1;
const FREE_RUNNING: i32 = 2;
const BOUND_NS: i64 = 500_000;
const DRIFT_PPB: u32 = 1_000;
const VOID_AFTER_NS: u64 = 1_000 * NANOS_PER_SECOND;
const ATTEMPTS: u32 = 4;
const BRACKET_NS: u64 = 1_000_000;

pub(crate) struct Daemon {
    stop: Arc<AtomicBool>,
    frozen: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<u64>>,
    pub(crate) segment: PathBuf,
    pub(crate) marker: PathBuf,
}

impl Daemon {
    pub(crate) fn start(directory: &Path, period: Duration) -> Self {
        let (segment, marker) = (directory.join("shm0"), directory.join("vmclock0"));
        let mut device = [0; MARKER_LEN];
        device[..4].copy_from_slice(&MARKER_MAGIC.to_le_bytes());
        device[16..24].copy_from_slice(&MARKER.to_le_bytes());
        std::fs::write(&marker, device).expect("the marker file");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&segment)
            .expect("the segment file");
        let mut generation = 0;
        let mut as_of = update(&file, &mut generation, None);
        let stop = Arc::new(AtomicBool::new(false));
        let frozen = Arc::new(AtomicBool::new(false));
        let (stopped, held) = (Arc::clone(&stop), Arc::clone(&frozen));
        let thread = std::thread::spawn(move || {
            let started = Instant::now();
            let mut updates = 1_u64;
            while !stopped.load(Ordering::Relaxed) {
                let due = period * u32::try_from(updates).expect("a count of updates");
                if let Some(wait) = due.checked_sub(started.elapsed()) {
                    std::thread::sleep(wait.min(Duration::from_millis(20)));
                    continue;
                }
                let keep = held.load(Ordering::Relaxed).then_some(as_of);
                as_of = update(&file, &mut generation, keep);
                updates += 1;
            }
            updates
        });
        Self {
            stop,
            frozen,
            thread: Some(thread),
            segment,
            marker,
        }
    }

    /// Once the writer observes `frozen`, each snapshot retains the previous `as_of` and reports `FREE_RUNNING`.
    pub(crate) fn freeze(&self) {
        self.frozen.store(true, Ordering::Relaxed);
    }

    /// Returns the count of snapshots the writer wrote.
    pub(crate) fn stop(mut self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        let thread = self.thread.take().expect("the writer thread");
        thread.join().expect("the writer ended")
    }
}

/// An odd generation marks a snapshot update in progress; the even generation marks its completion.
fn update(file: &File, generation: &mut u16, keep: Option<u64>) -> u64 {
    let odd = *generation | 1;
    let mut header = [0; HEADER_LEN];
    header[..8].copy_from_slice(&MAGIC);
    header[8..12].copy_from_slice(&80_u32.to_le_bytes());
    header[12..14].copy_from_slice(&2_u16.to_le_bytes());
    header[14..16].copy_from_slice(&odd.to_le_bytes());
    file.write_all_at(&header, 0).expect("the odd generation");
    let now = clock_ticks(libc::CLOCK_MONOTONIC_COARSE).expect("the coarse clock");
    let as_of = keep.unwrap_or(now);
    let status = if keep.is_some() {
        FREE_RUNNING
    } else {
        SYNCHRONIZED
    };
    let void_after = as_of + VOID_AFTER_NS;
    let mut body = [0; BODY_LEN];
    let instant = |at: u64| {
        (
            (at / NANOS_PER_SECOND) as i64,
            (at % NANOS_PER_SECOND) as i64,
        )
    };
    for (offset, word) in [
        (0, instant(as_of).0),
        (8, instant(as_of).1),
        (16, instant(void_after).0),
        (24, instant(void_after).1),
        (32, BOUND_NS),
        (40, MARKER as i64),
    ] {
        body[offset..offset + 8].copy_from_slice(&word.to_le_bytes());
    }
    body[48..52].copy_from_slice(&DRIFT_PPB.to_le_bytes());
    body[52..56].copy_from_slice(&status.to_le_bytes());
    body[56] = 1;
    file.write_all_at(&body, HEADER_LEN as u64)
        .expect("the body");
    let even = match odd.wrapping_add(1) {
        0 => 2,
        even => even,
    };
    file.write_all_at(&even.to_le_bytes(), 14)
        .expect("the even generation");
    *generation = even;
    as_of
}

struct Ordered {
    segment: File,
    marker: File,
}

impl Host for Ordered {
    fn segment(&mut self, at: u64, bytes: &mut [u8]) -> Option<usize> {
        read_at(&self.segment, bytes, at)
    }

    fn marker(&mut self, bytes: &mut [u8]) -> Option<usize> {
        read_at(&self.marker, bytes, 0)
    }

    fn clock(&mut self, clock: ClockId) -> Option<u64> {
        clock_ticks(match clock {
            ClockId::Realtime => libc::CLOCK_REALTIME,
            ClockId::Monotonic => libc::CLOCK_MONOTONIC,
            ClockId::Boottime => libc::CLOCK_BOOTTIME,
        })
    }

    fn writer_stores_ordered(&self) -> bool {
        true
    }
}

pub(crate) struct OrderedClock(Reader<Ordered>);

impl OrderedClock {
    pub(crate) fn open(segment: &Path, marker: &Path) -> Self {
        let host = Ordered {
            segment: File::open(segment).expect("the segment"),
            marker: File::open(marker).expect("the marker"),
        };
        Self(Reader::new(host, ClockScale::UtcSmeared, ATTEMPTS, BRACKET_NS).expect("a reader"))
    }
}

impl super::clock_seal::Sealed for OrderedClock {}

impl PhysicalClock for OrderedClock {
    fn scale(&self) -> ClockScale {
        ClockScale::UtcSmeared
    }

    fn read(&mut self) -> Reading {
        self.0.read()
    }
}

pub(crate) fn shipped(segment: &Path, marker: &Path) -> SegmentV2 {
    SegmentV2::open(
        segment,
        marker,
        ClockScale::UtcSmeared,
        ATTEMPTS,
        BRACKET_NS,
    )
    .expect("a reader")
}

pub(crate) fn number(name: &str, default: u64) -> u64 {
    std::env::var(name).map_or(default, |text| text.parse().expect("a decimal number"))
}

fn coarse_step_ns() -> u64 {
    let read = || clock_ticks(libc::CLOCK_MONOTONIC_COARSE).expect("the coarse clock");
    let first = read();
    let second = std::iter::repeat_with(read)
        .find(|at| *at != first)
        .expect("a step");
    let third = std::iter::repeat_with(read)
        .find(|at| *at != second)
        .expect("a step");
    third - second
}

#[derive(Default)]
struct Tally {
    trusted: u32,
    no_update: u32,
    unordered: u32,
    other: Vec<Untrusted>,
}

impl Tally {
    fn count(&mut self, trust: Trust) {
        match trust {
            Trust::Trusted => self.trusted += 1,
            Trust::Untrusted(Untrusted::NoWriterUpdate) => self.no_update += 1,
            Trust::Untrusted(Untrusted::UnorderedWriter) => self.unordered += 1,
            Trust::Untrusted(cause) => self.other.push(cause),
        }
    }
}

/// `OUTSIDE_CLOCK_DIR` names the directory containing the segment and marker files.
#[test]
fn outside_probe_one_reading_at_a_delay_after_construction() {
    let Some(directory) = std::env::var_os("OUTSIDE_CLOCK_DIR").map(PathBuf::from) else {
        return;
    };
    let period = Duration::from_millis(number("OUTSIDE_CLOCK_PERIOD_MS", 1000));
    let trials = number("OUTSIDE_CLOCK_TRIALS", 240);
    let shift = number("OUTSIDE_CLOCK_SHIFT", 0);
    let poll = std::env::var_os("OUTSIDE_CLOCK_POLL").is_some();
    let delays = std::env::var("OUTSIDE_CLOCK_DELAYS_MS").unwrap_or_else(|_| "0,220,1100".into());
    let daemon = Daemon::start(&directory, period);
    println!(
        "OUTSIDE clock period_ms={} trials={trials} shift={shift} coarse_step_ns={}",
        period.as_millis(),
        coarse_step_ns()
    );
    for delay in delays.split(',') {
        let delay = Duration::from_millis(delay.parse().expect("a delay in milliseconds"));
        let base = Instant::now() + Duration::from_millis(100);
        let threads: Vec<_> = (0..trials)
            .map(|trial| {
                let (segment, marker) = (daemon.segment.clone(), daemon.marker.clone());
                std::thread::spawn(move || {
                    let part = (trial as f64 + shift as f64 / 3.0) / trials as f64;
                    let start = base + period.mul_f64(part);
                    std::thread::sleep(start.saturating_duration_since(Instant::now()));
                    let mut production = shipped(&segment, &marker);
                    let mut ordered = OrderedClock::open(&segment, &marker);
                    let built = Instant::now();
                    std::thread::sleep(delay);
                    let first = (production.read().trust, ordered.read().trust);
                    let mut waited = None;
                    while poll && waited.is_none() && built.elapsed() < 3 * period {
                        if ordered.read().trust == Trust::Untrusted(Untrusted::NoWriterUpdate) {
                            std::thread::sleep(Duration::from_micros(500));
                        } else {
                            waited = Some(built.elapsed());
                        }
                    }
                    (first, waited)
                })
            })
            .collect();
        let (mut production, mut ordered) = (Tally::default(), Tally::default());
        let mut waits = Vec::new();
        for thread in threads {
            let (first, waited) = thread.join().expect("a trial");
            production.count(first.0);
            ordered.count(first.1);
            waits.extend(waited.map(|wait| wait.as_micros() as u64));
        }
        println!(
            "OUTSIDE clock delay_ms={} shipped no_writer_update={} unordered_writer={} trusted={} other={:?} \
             ordered trusted={} no_writer_update={} other={:?}",
            delay.as_millis(),
            production.no_update,
            production.unordered,
            production.trusted,
            production.other,
            ordered.trusted,
            ordered.no_update,
            ordered.other
        );
        if !waits.is_empty() {
            waits.sort_unstable();
            let at = |part: usize| waits[(waits.len() - 1) * part / 100];
            println!(
                "OUTSIDE clock delay_ms={} waited count={} us min={} p50={} p90={} max={} mean={}",
                delay.as_millis(),
                waits.len(),
                at(0),
                at(50),
                at(90),
                at(100),
                waits.iter().sum::<u64>() / waits.len() as u64
            );
        }
    }
    println!("OUTSIDE clock snapshots={}", daemon.stop());
}

#[test]
fn outside_probe_readers_on_either_side_of_a_frozen_snapshot() {
    let (Some(directory), Some(_)) = (
        std::env::var_os("OUTSIDE_CLOCK_DIR").map(PathBuf::from),
        std::env::var_os("OUTSIDE_CLOCK_FREEZE"),
    ) else {
        return;
    };
    let period = Duration::from_millis(number("OUTSIDE_CLOCK_PERIOD_MS", 100));
    let trials = number("OUTSIDE_CLOCK_TRIALS", 20);
    let daemon = Daemon::start(&directory, period);
    let open = || {
        (
            shipped(&daemon.segment, &daemon.marker),
            OrderedClock::open(&daemon.segment, &daemon.marker),
        )
    };
    let mut early: Vec<_> = (0..trials).map(|_| open()).collect();
    std::thread::sleep(3 * period);
    let read = |readers: &mut Vec<(SegmentV2, OrderedClock)>| {
        let (mut production, mut ordered) = (Tally::default(), Tally::default());
        for (first, second) in readers.iter_mut() {
            production.count(first.read().trust);
            ordered.count(second.read().trust);
        }
        format!(
            "shipped no_writer_update={} unordered_writer={} other={:?} ordered trusted={} no_writer_update={} \
             other={:?}",
            production.no_update,
            production.unordered,
            production.other,
            ordered.trusted,
            ordered.no_update,
            ordered.other
        )
    };
    println!("OUTSIDE freeze early before {}", read(&mut early));
    daemon.freeze();
    std::thread::sleep(3 * period);
    let mut late: Vec<_> = (0..trials).map(|_| open()).collect();
    for wait in [0, 3, 30] {
        std::thread::sleep(period * wait);
        println!("OUTSIDE freeze periods={wait} early {}", read(&mut early));
        println!("OUTSIDE freeze periods={wait} late {}", read(&mut late));
    }
    println!("OUTSIDE freeze snapshots={}", daemon.stop());
}
