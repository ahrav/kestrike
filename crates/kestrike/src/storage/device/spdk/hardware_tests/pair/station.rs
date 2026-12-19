//! What both cases of the pair stand on and print through.
//!
//! A run is a function generic over the native layer, so the scripted layer holds each line's form and the ignored
//! cases run the same function over the library. It takes its time from a clock the caller gives and hands each
//! line, whole, to the caller's sink: the ignored cases write each line as it is formed, so a run that is killed
//! or stalls has printed everything up to there.

use std::time::Duration;

use super::super::super::disk::SpdkConfig;
use crate::bind::{Host, OwnerLock};
use crate::native::ArenaRegistration;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{BufferArena, ReservationLimits};

/// The host, its owner lock over the bound volume, the arena and the registration a run's controller is leased
/// from.
pub(super) struct Station<'r, 'a, 'l> {
    pub(super) host: &'r Host,
    pub(super) lock: &'l OwnerLock,
    pub(super) arena: &'a BufferArena<TestPlatform>,
    pub(super) registration: ArenaRegistration<'a>,
    pub(super) config: SpdkConfig,
    pub(super) limits: ReservationLimits,
}

/// What a run prints through and reads its time from.
pub(super) struct Console<'c> {
    /// The wall clock at the run's start, in milliseconds since the Unix epoch: the run's first line carries it,
    /// and every later line carries the milliseconds since the start, so lines of two hosts order by their sum.
    pub(super) unix_ms: u128,
    /// The time since the run's start.
    pub(super) clock: &'c mut dyn FnMut() -> Duration,
    pub(super) say: &'c mut dyn FnMut(String),
}

impl Console<'_> {
    /// The milliseconds since the run's start.
    pub(super) fn ms(&mut self) -> u128 {
        (self.clock)().as_millis()
    }

    pub(super) fn say(&mut self, line: String) {
        (self.say)(line);
    }
}

/// The reservation limits both cases attach under: room for eight registrant rows in a Report, so the rows of
/// both hosts and of earlier runs on the volume print, and the two reservation commands a table keeps.
pub(super) fn limits() -> ReservationLimits {
    ReservationLimits::new(8, 2, 10, 10).expect("limits within the validated ranges")
}

/// Runs `run` with a console over the process's clocks that writes each line to standard error as it is formed.
/// A line whose write fails is dropped, so a closed stream never unwinds a run that holds a controller.
pub(super) fn on_stderr<T>(run: impl FnOnce(&mut Console<'_>) -> T) -> T {
    use std::io::Write as _;
    let started = std::time::Instant::now();
    let unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis());
    let mut clock = move || started.elapsed();
    let mut say = |line: String| {
        let _ = writeln!(std::io::stderr(), "{line}");
    };
    run(&mut Console {
        unix_ms,
        clock: &mut clock,
        say: &mut say,
    })
}

/// The time between two readings of a scripted console's clock.
pub(super) const STEP: Duration = Duration::from_millis(100);
/// The wall clock a scripted console starts at.
pub(super) const UNIX_MS: u128 = 1_700_000_000_000;

/// Runs `run` with a console for a scripted case and returns the lines it said. The clock reads [`STEP`] later at
/// each reading and first calls `at` with the reading's number, from 1, so a case changes its script at a reading
/// it names and a run says the same lines every time. Each line also goes to standard error, which the test
/// harness shows under `--nocapture`.
pub(super) fn scripted<T>(
    mut at: impl FnMut(u32),
    run: impl FnOnce(&mut Console<'_>) -> T,
) -> (Vec<String>, T) {
    let mut lines = Vec::new();
    let mut readings = 0;
    let mut clock = || {
        readings += 1;
        at(readings);
        STEP * readings
    };
    let mut say = |line: String| {
        eprintln!("{line}");
        lines.push(line);
    };
    let ran = run(&mut Console {
        unix_ms: UNIX_MS,
        clock: &mut clock,
        say: &mut say,
    });
    (lines, ran)
}
