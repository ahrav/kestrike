//! [`bounded_by_work`] holds a child to a limit on a clock of the child's own work. The clock
//! counts processor time reported by [`used`] for the child's PID, and each stretch of more than
//! [`GRACE`] between observed processor-time increases, less [`GRACE`]. Each increase takes its
//! length off the sum of the counted stretches, down to zero.

use std::cell::{Cell, RefCell};
use std::fs;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

use super::bounded::{KEPT, bounded_with, watch};

/// The longest stretch without new processor time that the clock leaves uncounted.
pub(super) const GRACE: Duration = Duration::from_secs(5);

/// `used` reads `/proc/<id>/stat` and returns the sum of its fields `utime`, `stime`, `cutime`
/// and `cstime`: the processor time of the process `id` and of the children it has waited for,
/// each with the time of the children that child waited for. It returns `None` where the
/// read or field parsing fails, the tick sum or its product with 1_000_000_000 overflows `u64`,
/// or `sysconf(_SC_CLK_TCK)` returns a nonpositive rate.
fn used(id: libc::pid_t) -> Option<Duration> {
    let stat = fs::read(format!("/proc/{id}/stat")).ok()?;
    // SAFETY: `sysconf` takes a constant name and reads no memory of the caller.
    let hertz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
    summed(&stat, hertz)
}

fn summed(stat: &[u8], hertz: u64) -> Option<Duration> {
    let name_end = stat.iter().rposition(|byte| *byte == b')')?;
    let fields = std::str::from_utf8(stat.get(name_end + 1..)?).ok()?;
    let fields: Vec<&str> = fields.strip_prefix(' ')?.split(' ').collect();
    let mut ticks = 0_u64;
    for field in fields.get(11..15)? {
        ticks = ticks.checked_add(field.parse().ok()?)?;
    }
    let nanos = ticks.checked_mul(1_000_000_000)?.checked_div(hertz)?;
    Some(Duration::from_nanos(nanos))
}

struct State {
    used: Duration,
    advanced: Instant,
    stood: Duration,
}

pub(super) struct Work<'a> {
    base: Instant,
    id: Cell<Option<libc::pid_t>>,
    state: RefCell<State>,
    used: &'a dyn Fn(libc::pid_t) -> Option<Duration>,
    wall: &'a dyn Fn() -> Instant,
}

impl<'a> Work<'a> {
    pub(super) fn new(
        used: &'a dyn Fn(libc::pid_t) -> Option<Duration>,
        wall: &'a dyn Fn() -> Instant,
    ) -> Self {
        let base = wall();
        let state = State {
            used: Duration::ZERO,
            advanced: base,
            stood: Duration::ZERO,
        };
        Self {
            base,
            id: Cell::new(None),
            state: RefCell::new(state),
            used,
            wall,
        }
    }

    pub(super) fn started(&self, id: libc::pid_t) {
        self.state.borrow_mut().advanced = (self.wall)();
        self.id.set(Some(id));
    }

    /// `now` returns the base before [`Work::started`]. Afterward, `now` returns the base plus
    /// the greatest processor time `used` has given and the counted stretches. A read that
    /// fails or gives no greater time leaves the current stretch running. A greater read takes
    /// its gain off the sum of the counted stretches, down to zero: the time of a waited-for
    /// descendant arrives when the child reaps it, and the clock estimates that the descendant ran
    /// during the stretches counted so far. The child's own later processor time cancels an
    /// earlier counted wait the same way.
    ///
    /// # Panics
    ///
    /// `now` panics if the sum exceeds the range of `Instant`.
    pub(super) fn now(&self) -> Instant {
        let Some(id) = self.id.get() else {
            return self.base;
        };
        let wall = (self.wall)();
        let mut state = self.state.borrow_mut();
        let stretch = wall
            .saturating_duration_since(state.advanced)
            .saturating_sub(GRACE);
        let mut counted = state.stood.saturating_add(stretch);
        if let Some(read) = (self.used)(id).filter(|read| *read > state.used) {
            let gain = read.saturating_sub(state.used);
            counted = counted.saturating_sub(gain);
            state.used = read;
            state.stood = counted;
            state.advanced = wall;
        }
        self.base
            .checked_add(state.used.saturating_add(counted))
            .expect("the work clock's reading is an instant")
    }
}

/// `bounded_by_work` measures `limit` with the [`Work`] clock over [`used`]. The child must exit
/// and close both streams before that clock advances by `limit`.
///
/// # Panics
///
/// `bounded_by_work` panics where [`super::bounded`] panics.
pub(crate) fn bounded_by_work(command: Command, limit: Duration) -> Output {
    let work = Work::new(&used, &Instant::now);
    let open = |id: libc::pid_t| {
        work.started(id);
        watch(id)
    };
    bounded_with(command, limit, KEPT, &|| work.now(), &open)
}

#[test]
fn the_work_clock_counts_processor_time_and_each_stretch_past_the_grace() {
    let start = Instant::now();
    let (wall, given) = (Cell::new(start), Cell::new(None));
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    let (read, clock) = (|_: libc::pid_t| given.get(), || wall.get());
    let work = Work::new(&read, &clock);
    let mut found = Vec::new();
    let steps: [(u64, Option<u64>); 10] = [
        (3, None),
        (4, Some(1)),
        (12, Some(1)),
        (12, Some(2)),
        (14, Some(1)),
        (19, Some(2)),
        (30, None),
        (40, Some(20)),
        (50, Some(60)),
        (95, Some(100)),
    ];
    wall.set(at(1));
    found.push(work.now());
    work.started(1);
    for (seconds, used) in steps {
        wall.set(at(seconds));
        given.set(used.map(Duration::from_secs));
        found.push(work.now());
    }
    assert_eq!(found, [0, 0, 1, 4, 4, 4, 6, 17, 27, 60, 100].map(at));
}

#[test]
fn the_work_clock_charges_a_reaped_descendant_once_behind_an_earlier_gain() {
    let start = Instant::now();
    let (wall, given) = (Cell::new(start), Cell::new(None));
    let (read, clock) = (|_: libc::pid_t| given.get(), || wall.get());
    let work = Work::new(&read, &clock);
    work.started(1);
    let mut found = Vec::new();
    let reads = [(50_000, 10), (100_000, 90_010)]
        .map(|(wall, used): (u64, u64)| (Duration::from_millis(wall), Duration::from_millis(used)));
    for (elapsed, used) in reads {
        wall.set(start + elapsed);
        given.set(Some(used));
        let reading = work.now().duration_since(start);
        assert!(reading <= elapsed.max(used), "{reading:?} at {elapsed:?}");
        found.push(reading);
    }
    assert_eq!(found, [45_000, 90_010].map(Duration::from_millis));
}

#[test]
fn the_processor_time_of_a_status_line_is_the_sum_of_its_four_time_fields() {
    let line =
        |name: &[u8], fields: &str| [&b"77 ("[..], name, &b") "[..], fields.as_bytes()].concat();
    let fields = "S 1 77 77 0 -1 4194560 31 32 33 34 1 2 4 8 16 0 1 0";
    let name = b"a) b \xff (c";
    assert_eq!(
        [
            summed(&line(name, fields), 100),
            summed(&line(name, fields), 1000),
            summed(&line(name, "S 1 77 77 0 -1 4194560 31 32 33 34 1 2 4"), 100),
            summed(
                &line(name, "S 1 77 77 0 -1 4194560 31 32 33 34 1 x 4 8 16"),
                100
            ),
            summed(&line(name, fields), 0),
            summed(b"77 (name S 1 77", 100),
        ],
        [
            Some(Duration::from_millis(150)),
            Some(Duration::from_millis(15)),
            None,
            None,
            None,
            None,
        ]
    );
}

#[test]
fn the_processor_time_of_a_process_grows_as_it_runs_and_an_absent_process_has_none() {
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits");
    let before = used(own).expect("the test process has a status line");
    let began = Instant::now();
    let mut spun = 0_u64;
    while used(own).is_some_and(|read| read == before) {
        assert!(
            began.elapsed() < Duration::from_secs(120),
            "the processor time stood at {before:?} over {spun} turns"
        );
        spun = std::hint::black_box(spun.wrapping_add(1));
    }
    assert!(used(own).is_some_and(|read| read > before));
    assert_eq!(used(libc::pid_t::MAX), None);
}

#[test]
fn a_child_that_ends_inside_its_limit_returns_and_one_that_sleeps_runs_past_it() {
    let shell = |script: &str| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    };
    let ended = bounded_by_work(shell("printf out; exit 7"), Duration::from_secs(60));
    assert_eq!(
        (ended.status.code(), ended.stdout),
        (Some(7), b"out".to_vec())
    );
    let limit = Duration::from_secs(1);
    let began = Instant::now();
    let refused = std::panic::catch_unwind(|| bounded_by_work(shell("exec sleep 600"), limit))
        .expect_err("a child that sleeps past its limit is stopped");
    let words = refused
        .downcast_ref::<String>()
        .expect("the stop names its reason");
    assert!(words.contains("ran past 1s"), "{words}");
    assert!(began.elapsed() >= limit + GRACE, "{:?}", began.elapsed());
}
