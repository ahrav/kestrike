//! `Kernel::now_us` returns boot time in microseconds. After `World::sleep`, it returns `None` until
//! `clear_suspend`. By default, `World::run` adds one count per nanosecond.

use std::cell::Cell;
use std::rc::Rc;

use super::authority::ServingClock;
use super::held::{Held, Processor};
use crate::failover::bounds::Bounds;
use crate::failover::serving::{Event, Machine, Operation, OwnReport, Readiness, Token};

const SECOND: u64 = 1_000_000_000;
const HOUR: u64 = 3_600 * SECOND;
const HORIZON_NS: u64 = 1_000;
/// Serving window in microseconds.
const WINDOW: u64 = 100;

struct World {
    boot_ns: Cell<u64>,
    /// `sleep` sets `slept`, causing `Kernel::now_us` to return `None` until `clear_suspend`.
    slept: Cell<bool>,
    count: Cell<u64>,
    /// Counts added per second of `run`.
    runs_at: Cell<u64>,
    /// `Core::marked` returns `true` for an unwatched thread.
    watched: bool,
    /// The `Core` whose mark stands, zero when the kernel cleared it.
    marked: Cell<u8>,
    kernel_readings: Cell<u32>,
    /// `Kernel::now_us` clears the mark once, modeling a switch-out inside the reading.
    switch_in_reading: Cell<bool>,
}

impl World {
    fn new(watched: bool) -> Rc<Self> {
        Rc::new(Self {
            boot_ns: Cell::new(5 * SECOND),
            slept: Cell::new(false),
            count: Cell::new(77 * SECOND),
            runs_at: Cell::new(SECOND),
            watched,
            marked: Cell::new(0),
            kernel_readings: Cell::new(0),
            switch_in_reading: Cell::new(false),
        })
    }

    fn run(&self, ns: u64) {
        self.boot_ns.set(self.boot_ns.get() + ns);
        let counts = u128::from(ns) * u128::from(self.runs_at.get()) / u128::from(SECOND);
        self.count.set(self.count.get().wrapping_add(counts as u64));
    }

    /// Clearing `marked` models a thread switch-out during suspend.
    fn sleep(&self, ns: u64, counted: bool) {
        self.boot_ns.set(self.boot_ns.get() + ns);
        self.slept.set(true);
        self.marked.set(0);
        if counted {
            self.count.set(self.count.get().wrapping_add(ns));
        }
    }

    fn kernel_us(&self) -> u64 {
        self.boot_ns.get() / 1_000
    }
}

struct Kernel(Rc<World>);

impl ServingClock for Kernel {
    fn now_us(&self) -> Option<u64> {
        let world = &self.0;
        world.kernel_readings.set(world.kernel_readings.get() + 1);
        if world.switch_in_reading.take() {
            world.marked.set(0);
        }
        (!world.slept.get()).then(|| world.kernel_us())
    }

    fn clear_suspend(&mut self) {
        self.0.slept.set(false);
    }
}

struct Core(Rc<World>, u8);

impl Processor for Core {
    fn count(&self) -> u64 {
        self.0.count.get()
    }

    fn rate(&self) -> u64 {
        SECOND
    }

    fn mark(&self) {
        self.0.marked.set(self.1);
    }

    fn marked(&self) -> bool {
        !self.0.watched || self.0.marked.get() == self.1
    }
}

type Clock = Held<Kernel, Core>;

/// A clock whose rate check passed.
fn steady(world: &Rc<World>) -> Clock {
    let clock = Held::new(
        Kernel(Rc::clone(world)),
        Core(Rc::clone(world), 1),
        HORIZON_NS,
    );
    for _ in 0..3 {
        assert!(clock.now_us().is_some(), "premise: the kernel answers");
        world.run(1_100_000);
    }
    let readings = world.kernel_readings.get();
    let first = clock.now_us();
    world.run(10);
    assert_eq!(clock.now_us(), first, "premise: the clock reuses a reading");
    assert_eq!(
        world.kernel_readings.get(),
        readings + 1,
        "premise: the reuse read no kernel clock"
    );
    clock
}

struct Tenure {
    machine: Machine,
    token: Token,
    /// `World::kernel_us` at the Report's submission plus `WINDOW`.
    end: u64,
}

impl Tenure {
    /// One Report stamped on `clock` opens a window of `window` microseconds.
    fn open(world: &World, clock: &Clock, window: u64) -> Self {
        let session = crate::storage::recovery::next_session();
        let pair = super::gate_fixture::own();
        let bounds = Bounds::new(8, 1, window, 10, 10, 0).expect("premise: the bounds are valid");
        let mut machine = Machine::issued(bounds, &session, pair);
        machine.cross_boundary(&crate::storage::Fenced::assumed());
        let token = machine
            .token()
            .expect("premise: the machine issued its token");
        machine.step(Event::Readiness(Readiness::ReadReady { token }));
        machine.step(Event::Readiness(Readiness::AllocationReady { token }));
        let end = world.kernel_us() + WINDOW;
        let submitted_at = clock.now_us().expect("premise: the clock answers");
        world.run(3_000);
        let certified_at = clock.now_us().expect("premise: the clock answers");
        machine.step(Event::OwnHolder(OwnReport {
            pair,
            lineage: token.lineage,
            submitted_at,
            certified_at,
        }));
        Self {
            machine,
            token,
            end,
        }
    }

    fn admits(&self, clock: &Clock) -> bool {
        clock.now_us().is_some_and(|now| {
            self.machine
                .admit_at(Operation::Read, self.token, now)
                .is_ok()
        })
    }
}

/// An hour's suspend 200 ns after a kernel reading, then 100 ns of running, under the charged window.
fn suspended(watched: bool, counted: bool) -> (Rc<World>, Clock, Tenure) {
    let world = World::new(watched);
    let clock = steady(&world);
    let tenure = Tenure::open(&world, &clock, WINDOW - clock.charge());
    world.run(200);
    assert!(
        tenure.admits(&clock),
        "premise: a read inside the window is admitted"
    );
    world.sleep(HOUR, counted);
    world.run(100);
    assert!(
        world.kernel_us() - tenure.end >= 3_599_000_000,
        "premise: the window ended an hour ago"
    );
    (world, clock, tenure)
}

#[test]
fn a_marked_thread_reads_the_kernel_after_a_suspend_that_left_the_count_still() {
    let (_, clock, tenure) = suspended(true, false);
    assert!(!tenure.admits(&clock));
    assert_eq!(clock.now_us(), None, "the suspend reaches the caller");
}

#[test]
fn an_unmarked_thread_admits_a_read_an_hour_past_the_window_after_a_suspend_that_left_the_count_still()
 {
    let (world, clock, tenure) = suspended(false, false);
    assert!(
        tenure.admits(&clock),
        "a charge of {} units covers no sleep",
        clock.charge()
    );
    world.run(HORIZON_NS);
    assert_eq!(clock.now_us(), None, "the horizon ends the reuse");
}

#[test]
fn an_unmarked_thread_reads_the_kernel_after_a_suspend_that_moved_the_count() {
    let (_, clock, tenure) = suspended(false, true);
    assert!(!tenure.admits(&clock));
    assert_eq!(clock.now_us(), None, "the suspend reaches the caller");
}

fn charge() -> u64 {
    steady(&World::new(true)).charge()
}

/// Steps a tenure to four units past `Tenure::end` and returns the reads admitted at or past that end on the
/// kernel's clock, the kernel's reading at the last admitted read, the end, and the machine's own window end.
fn walked(window: u64, phase: u64, step: u64) -> (u32, u64, u64, Option<u64>) {
    let world = World::new(true);
    let clock = steady(&world);
    world.run(phase);
    let tenure = Tenure::open(&world, &clock, window);
    let (mut past, mut last) = (0, 0);
    while world.kernel_us() < tenure.end + 4 {
        world.run(step);
        if tenure.admits(&clock) {
            last = world.kernel_us();
            past += u32::from(last >= tenure.end);
        }
    }
    (past, last, tenure.end, tenure.machine.window_end())
}

#[test]
fn a_window_shortened_by_the_charge_admits_no_read_once_the_kernel_reads_its_uncharged_end() {
    let charge = charge();
    assert_eq!(
        charge, 2,
        "nine eighths of 1,000 ns and 999 ns of truncation"
    );
    for phase in (0..2_000).step_by(37) {
        for step in [61, 211, 997] {
            let (past, last, end, until) = walked(WINDOW - charge, phase, step);
            assert_eq!(past, 0, "phase {phase}, step {step}");
            assert!(
                until.is_some_and(|until| until + charge <= end),
                "the machine's window ends at least the charge inside, phase {phase}, step {step}"
            );
            assert!(
                last + 2 * charge + 3 >= end,
                "reads are admitted up to the shortened end, phase {phase}, step {step}"
            );
        }
    }
}

#[test]
fn an_uncharged_window_admits_a_read_after_the_kernel_reads_its_end_by_at_most_the_charge() {
    let mut worst = 0;
    for phase in (0..2_000).step_by(37) {
        for step in [61, 211, 997] {
            let (past, last, end, until) = walked(WINDOW, phase, step);
            assert!(
                until.is_some_and(|until| until <= end),
                "a stamp is a lower bound"
            );
            if past > 0 {
                worst = worst.max(last + 1 - end);
            }
        }
    }
    assert_eq!(worst, 1, "a reuse crosses one unit at the scripted rate");
    assert!(worst <= charge());
}

#[test]
fn a_reused_reading_stands_at_most_the_charge_below_the_kernel_and_never_steps_back() {
    let world = World::new(true);
    let clock = steady(&world);
    let readings = world.kernel_readings.get();
    let (mut seed, mut last, mut below) = (0x9e37_79b9_7f4a_7c15_u64, 0, 0);
    for _ in 0..200_000 {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        world.run(seed >> 54);
        let reading = clock.now_us().expect("premise: the kernel answers");
        let kernel = world.kernel_us();
        assert!(last <= reading && reading <= kernel);
        below = below.max(kernel - reading);
        last = reading;
    }
    assert_eq!(below, 1, "a reuse crosses one unit at the scripted rate");
    assert!(below <= clock.charge());
    assert!(
        world.kernel_readings.get() - readings < 150_000,
        "premise: readings were reused"
    );
}

/// A Report submitted on a unit boundary and certified 11.1 units later by the kernel, 600 ns after a kernel
/// reading of 10 units: returns the certification reading, the kernel's, and the machine before the Report.
fn certified_late() -> (u64, u64, u64, Machine, Token) {
    let world = World::new(true);
    let clock = steady(&world);
    let tenure = Tenure::open(&world, &clock, WINDOW);
    world.run(1_000_000 - world.boot_ns.get() % 1_000);
    let submitted_at = clock.now_us().expect("premise: the clock answers");
    assert_eq!(submitted_at, world.kernel_us(), "premise: a kernel reading");
    world.run(10_500);
    assert_eq!(clock.now_us(), Some(submitted_at + 10), "premise");
    world.run(600);
    let certified_at = clock.now_us().expect("premise: the clock answers");
    (
        submitted_at,
        certified_at,
        world.kernel_us(),
        tenure.machine,
        tenure.token,
    )
}

fn report(machine: &mut Machine, token: Token, submitted_at: u64, certified_at: u64) {
    machine.step(Event::OwnHolder(OwnReport {
        pair: super::gate_fixture::own(),
        lineage: token.lineage,
        submitted_at,
        certified_at,
    }));
}

#[test]
fn a_report_the_kernel_reads_past_its_deadline_renews_the_window_on_a_reused_certification() {
    let (submitted_at, certified_at, kernel, mut machine, token) = certified_late();
    assert_eq!(
        (certified_at, kernel),
        (submitted_at + 10, submitted_at + 11)
    );
    report(&mut machine, token, submitted_at, certified_at);
    assert_eq!(machine.window_start(), Some(submitted_at));
}

#[test]
fn a_report_the_kernel_reads_past_its_deadline_renews_nothing_when_its_certification_carries_the_charge()
 {
    let (submitted_at, certified_at, _, mut machine, token) = certified_late();
    let before = machine.window_start();
    report(&mut machine, token, submitted_at, certified_at + charge());
    assert_eq!(machine.window_start(), before);
    assert!(before.is_some_and(|start| start < submitted_at));
}

impl World {
    /// Adds `counts` to the count: a move to a processor whose count differs, or a step of the count under
    /// the instance. A move clears the mark.
    fn shift(&self, counts: i64, moved: bool) {
        self.count.set(self.count.get().wrapping_add_signed(counts));
        if moved {
            self.marked.set(0);
        }
    }

    fn below(&self, clock: &Clock) -> Option<u64> {
        clock.now_us().map(|reading| self.kernel_us() - reading)
    }
}

/// A kernel reading on a unit boundary, then four rounds of 900 ns of running and a move to a processor
/// whose count stands 900 lower: returns how far the clock's next reading stands below the kernel's.
fn moved_down_a_chain(watched: bool) -> Option<u64> {
    let world = World::new(watched);
    let clock = steady(&world);
    world.run(1_000_000 - world.boot_ns.get() % 1_000);
    assert_eq!(world.below(&clock), Some(0), "premise: a kernel reading");
    for _ in 0..4 {
        world.run(900);
        world.shift(-900, true);
    }
    world.run(50);
    world.below(&clock)
}

#[test]
fn a_marked_thread_reads_the_kernel_after_a_move_to_a_processor_whose_count_stands_lower() {
    assert_eq!(moved_down_a_chain(true), Some(0));
}

#[test]
fn an_unmarked_thread_reuses_a_reading_past_the_charge_down_a_chain_of_lower_counts() {
    assert_eq!(moved_down_a_chain(false), Some(3));
    assert!(charge() < 3);
}

/// A step of the count under the instance 600 ns after a kernel reading on a unit boundary, then `run` ns.
fn stepped(counts: i64, run: u64) -> (Option<u64>, u32) {
    let world = World::new(true);
    let clock = steady(&world);
    world.run(1_000_000 - world.boot_ns.get() % 1_000);
    assert_eq!(world.below(&clock), Some(0), "premise: a kernel reading");
    world.run(600);
    world.shift(counts, false);
    world.run(run);
    let readings = world.kernel_readings.get();
    (world.below(&clock), world.kernel_readings.get() - readings)
}

#[test]
fn a_count_that_stepped_back_below_its_held_value_ends_the_reuse() {
    assert_eq!(stepped(-601, 0), (Some(0), 1));
    assert_eq!(stepped(-(1 << 40), 0), (Some(0), 1));
}

#[test]
fn a_count_that_stepped_forward_by_the_horizon_ends_the_reuse() {
    assert_eq!(stepped(400, 0), (Some(0), 1));
}

#[test]
fn a_count_that_stepped_back_inside_the_reuse_keeps_the_reading_within_the_charge() {
    let (below, readings) = stepped(-599, 990);
    assert_eq!(
        (below, readings),
        (Some(1), 0),
        "1,590 ns after the reading"
    );
    assert!(below <= Some(charge()));
}

#[test]
fn a_count_that_runs_at_a_quarter_of_its_stated_rate_is_never_reused() {
    let world = World::new(true);
    world.runs_at.set(SECOND / 4);
    let clock = Held::new(
        Kernel(Rc::clone(&world)),
        Core(Rc::clone(&world), 1),
        HORIZON_NS,
    );
    for _ in 0..5_000 {
        world.run(700);
        assert_eq!(world.below(&clock), Some(0));
    }
    assert_eq!(world.kernel_readings.get(), 5_000);
}

#[test]
fn a_count_that_slows_to_a_quarter_is_reused_until_the_next_rate_check_and_no_longer() {
    let world = World::new(true);
    let clock = steady(&world);
    world.runs_at.set(SECOND / 4);
    let mut worst = 0;
    for _ in 0..2_000 {
        world.run(700);
        worst = worst.max(world.below(&clock).expect("premise: the kernel answers"));
    }
    assert_eq!(
        worst, 4,
        "a reuse of 1,000 counts spans 4,000 ns before the check"
    );
    let readings = world.kernel_readings.get();
    for _ in 0..2_000 {
        world.run(700);
        assert_eq!(world.below(&clock), Some(0));
    }
    assert_eq!(world.kernel_readings.get() - readings, 2_000);
}

#[test]
fn clear_suspend_makes_the_next_reading_the_backing_clocks_own() {
    let world = World::new(true);
    let mut clock = steady(&world);
    world.run(100);
    let readings = world.kernel_readings.get();
    assert!(clock.now_us().is_some());
    assert_eq!(world.kernel_readings.get(), readings, "premise: a reuse");
    clock.clear_suspend();
    assert!(clock.now_us().is_some());
    assert_eq!(world.kernel_readings.get(), readings + 1);
}

#[test]
fn a_switch_out_inside_the_backing_reading_ends_that_readings_reuse() {
    let world = World::new(true);
    let clock = steady(&world);
    world.run(2 * HORIZON_NS);
    world.switch_in_reading.set(true);
    let readings = world.kernel_readings.get();
    assert!(clock.now_us().is_some());
    world.run(100);
    assert!(clock.now_us().is_some());
    assert_eq!(world.kernel_readings.get(), readings + 2);
}

#[test]
fn a_second_clock_on_the_thread_takes_the_mark_so_the_first_reads_the_kernel_after_a_suspend() {
    let world = World::new(true);
    let first = steady(&world);
    let mut second = Held::new(
        Kernel(Rc::clone(&world)),
        Core(Rc::clone(&world), 2),
        HORIZON_NS,
    );
    world.run(2 * HORIZON_NS);
    assert!(first.now_us().is_some());
    world.run(100);
    world.sleep(HOUR, false);
    assert_eq!(second.now_us(), None);
    second.clear_suspend();
    assert!(second.now_us().is_some());
    let readings = world.kernel_readings.get();
    assert_eq!(first.now_us(), Some(world.kernel_us()));
    assert_eq!(world.kernel_readings.get(), readings + 1);
}

#[cfg(all(target_arch = "aarch64", target_os = "linux", not(miri)))]
mod thread {
    use super::super::authority::{BootClock, ServingClock};
    use super::super::held::{Held, Processor, Thread};
    use super::HORIZON_NS;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Blocks the calling thread, which the kernel switches out.
    fn block() {
        let wait = libc::timespec {
            tv_sec: 0,
            tv_nsec: 1_000,
        };
        // SAFETY: `wait` is a live `timespec`, and a null second argument asks for no remainder.
        unsafe { libc::nanosleep(&wait, std::ptr::null_mut()) };
    }

    #[test]
    fn the_kernel_clears_the_mark_when_it_switches_the_thread_out() {
        let thread = Thread::new();
        assert!(
            (0..1_000).any(|_| {
                thread.mark();
                thread.marked()
            }),
            "the C library registered an area for this thread"
        );
        thread.mark();
        block();
        assert!(!thread.marked());
    }

    #[test]
    fn a_second_value_on_the_thread_takes_the_mark_from_the_first() {
        let (first, second) = (Thread::new(), Thread::new());
        first.mark();
        second.mark();
        assert!(!first.marked());
    }

    #[test]
    fn the_count_advances_at_its_stated_rate_against_the_boot_clock() {
        let (thread, clock) = (Thread::new(), BootClock::default());
        let rate = u128::from(thread.rate());
        assert!(rate > 0);
        let (from, at) = (thread.count(), clock.now_us().expect("premise: a reading"));
        let mut read = 0;
        while read < 20_000 {
            read = clock.now_us().expect("premise: a reading") - at;
        }
        let counted = u128::from(thread.count().wrapping_sub(from)) * 1_000_000 / rate;
        assert!(counted.abs_diff(u128::from(read)) * 8 <= u128::from(read));
    }

    struct Counted(BootClock, Rc<Cell<u32>>);

    impl ServingClock for Counted {
        fn now_us(&self) -> Option<u64> {
            self.1.set(self.1.get() + 1);
            self.0.now_us()
        }

        fn clear_suspend(&mut self) {
            self.0.clear_suspend();
        }
    }

    #[test]
    fn a_reading_in_front_of_the_boot_clock_stands_within_the_charge_of_a_direct_one() {
        let backing = Rc::new(Cell::new(0));
        let clock = Held::new(
            Counted(BootClock::default(), Rc::clone(&backing)),
            Thread::new(),
            HORIZON_NS,
        );
        let direct = BootClock::default();
        let mut last = 0;
        for _ in 0..200_000 {
            let low = direct.now_us().expect("premise: a reading");
            let reading = clock.now_us().expect("premise: a reading");
            let high = direct.now_us().expect("premise: a reading");
            assert!(last <= reading && low <= reading + clock.charge() && reading <= high);
            last = reading;
        }
        assert!(backing.get() < 100_000, "premise: readings were reused");
    }
}
