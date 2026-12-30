//! [`bounded_from`] holds a child to a limit that begins at the child's own report. The clock
//! stands at its first reading until the report is seen, so the time the child takes to start and
//! to reach its report stands outside the limit, and from that look on it runs with the wall
//! clock. A child that makes no report is stopped by the clock's own bound, [`REPORT`].

use std::cell::Cell;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use super::bounded::bounded_by;

/// The longest wait for a child's report, on the wall clock from the clock's first reading. It is
/// a stop for a child that hangs ahead of its report and no measure of a start.
const REPORT: Duration = Duration::from_secs(600);

/// A clock that reads its first reading until `reported` first answers `true`, and behind that
/// look the first reading plus the wall time since that look.
struct Reported<'a> {
    first: Instant,
    seen: Cell<Option<Instant>>,
    reported: &'a dyn Fn() -> bool,
    wall: &'a dyn Fn() -> Instant,
}

impl<'a> Reported<'a> {
    fn new(reported: &'a dyn Fn() -> bool, wall: &'a dyn Fn() -> Instant) -> Self {
        Self {
            first: wall(),
            seen: Cell::new(None),
            reported,
            wall,
        }
    }

    /// `now` reads `wall` once. Behind the look that saw the report it returns the first reading
    /// plus the wall time since that look, and `reported` is asked no more. Ahead of it, a look
    /// that sees the report returns the first reading, whatever the wall clock reads, and any
    /// other look returns the first reading while the wall clock stands less than [`REPORT`]
    /// behind it.
    ///
    /// # Panics
    ///
    /// `now` panics where a look sees no report and the wall clock stands [`REPORT`] or more
    /// behind the first reading, and where the sum exceeds the range of `Instant`.
    fn now(&self) -> Instant {
        let wall = (self.wall)();
        if let Some(seen) = self.seen.get() {
            return self
                .first
                .checked_add(wall.saturating_duration_since(seen))
                .expect("the report clock's reading is an instant");
        }
        if (self.reported)() {
            self.seen.set(Some(wall));
            return self.first;
        }
        assert!(
            wall.saturating_duration_since(self.first) < REPORT,
            "the child made no report within {REPORT:?} of the first reading"
        );
        self.first
    }
}

/// `bounded_from` is [`super::bounded`] with a limit that begins when the file `report` is first
/// seen: the child must exit and close both streams within `limit` of that look. The limit leaves
/// out the child's start and all it does ahead of the report, and the time from the report's
/// making to the look that sees it, one pause of the runner or longer where the calling thread is
/// held. A `report` that stands at the first reading starts the limit there.
///
/// # Panics
///
/// `bounded_from` panics where [`super::bounded`] panics, and where no `report` stands within
/// [`REPORT`] of the reading taken ahead of the start: that panic unwinds through the run, whose
/// drop sends the child's group `SIGKILL` and reaps the child.
pub(crate) fn bounded_from(command: Command, limit: Duration, report: &Path) -> Output {
    let reported = || fs::symlink_metadata(report).is_ok();
    let clock = Reported::new(&reported, &Instant::now);
    bounded_by(command, limit, &|| clock.now())
}

/// The readings stand at the first one until a look sees the report, the look that sees it
/// included, and count from that look. The case rejects a clock that counts from the start, which
/// reads 7 s at the second look, and one that begins again at each look, which reads 2 s at the
/// sixth. The last look stands past [`REPORT`]: behind a report the clock has no bound of its own.
#[test]
fn the_report_clock_stands_at_its_first_reading_until_the_report_and_counts_from_it() {
    let start = Instant::now();
    let (wall, made) = (Cell::new(start), Cell::new(false));
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    let (reported, clock) = (|| made.get(), || wall.get());
    let waited = Reported::new(&reported, &clock);
    let looks = [
        (0, false),
        (7, false),
        (599, false),
        (599, true),
        (602, true),
        (604, false),
        (1300, true),
    ];
    let found = looks.map(|(seconds, report)| {
        wall.set(at(seconds));
        made.set(report);
        waited.now()
    });
    assert_eq!(found, [0, 0, 0, 0, 3, 5, 701].map(at));
}

/// A look with no report returns the first reading one nanosecond short of [`REPORT`] and panics
/// at it; a look that sees the report there returns. The case rejects a clock that waits for a
/// report for ever and one that gives a late report up.
#[test]
fn the_report_clock_panics_once_no_report_came_within_its_wait() {
    let start = Instant::now();
    let (wall, made) = (Cell::new(start), Cell::new(false));
    let (reported, clock) = (|| made.get(), || wall.get());
    let waited = Reported::new(&reported, &clock);
    wall.set(start + REPORT - Duration::from_nanos(1));
    assert_eq!(waited.now(), start);
    wall.set(start + REPORT);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| waited.now()))
        .expect_err("a look with no report at the bound panics");
    let words = refused
        .downcast_ref::<String>()
        .expect("the panic names its reason");
    assert_eq!(
        words,
        "the child made no report within 600s of the first reading"
    );
    made.set(true);
    assert_eq!(waited.now(), start, "a report seen at the bound is taken");
}

/// A shell that makes its report and then sleeps is stopped by a limit of 1 s, and its report
/// stands. The case rejects a run that never starts its limit.
#[test]
fn a_child_that_sleeps_behind_its_report_runs_past_a_limit_that_begins_there() {
    let scratch = super::run::Removed::new("reported");
    let report = scratch.0.join("report");
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", ": > \"$1\" && exec sleep 600", "sh"])
        .arg(&report);
    let limit = Duration::from_secs(1);
    let began = Instant::now();
    let stopped = std::panic::AssertUnwindSafe(|| bounded_from(command, limit, &report));
    let refused = std::panic::catch_unwind(stopped).expect_err("a child that sleeps is stopped");
    let words = refused
        .downcast_ref::<String>()
        .expect("the stop names its reason");
    assert!(words.contains(" ran past 1s; "), "{words}");
    assert!(report.exists(), "the child made its report");
    assert!(began.elapsed() >= limit, "{:?}", began.elapsed());
}
