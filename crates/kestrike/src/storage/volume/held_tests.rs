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
        Self::stamped(world, window, || {
            clock.now_us().expect("premise: the clock answers")
        })
    }

    /// One Report, stamped by `read` at its submission and again 3,000 ns later at its certification, opens a
    /// window of `window` microseconds.
    fn stamped(world: &World, window: u64, read: impl Fn() -> u64) -> Self {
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
        let submitted_at = read();
        world.run(3_000);
        let certified_at = read();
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
    let window = clock
        .serves(WINDOW)
        .expect("premise: the charge leaves a span");
    let tenure = Tenure::open(&world, &clock, window);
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
    let clock = steady(&World::new(true));
    assert_eq!(clock.serves(WINDOW), Some(WINDOW - charge));
    assert_eq!(clock.serves(charge), None, "the charge leaves no span");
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

/// An owner on the kernel's clock opens its window while a successor on a held clock starts a wait of `wait`
/// microseconds at the same instant, `phase` ns after a kernel reading. `waited` returns whether the owner
/// still admits a read on the kernel's reading when the successor's wait ends, and how many microseconds
/// past the owner's end the kernel then reads.
fn waited(wait: u64, phase: u64, step: u64) -> (bool, u64) {
    let world = World::new(true);
    let clock = steady(&world);
    world.run(2 * HORIZON_NS);
    assert_eq!(world.below(&clock), Some(0), "premise: a kernel reading");
    world.run(phase);
    let started = clock.now_us().expect("premise: the clock answers");
    let owner = Tenure::stamped(&world, WINDOW, || world.kernel_us());
    loop {
        world.run(step);
        let now = clock.now_us().expect("premise: the clock answers");
        if now - started >= wait {
            break;
        }
    }
    let admits = owner
        .machine
        .admit_at(Operation::Read, owner.token, world.kernel_us())
        .is_ok();
    (admits, world.kernel_us().saturating_sub(owner.end))
}

#[test]
fn a_wait_of_the_window_on_a_held_clock_ends_while_an_owner_on_the_kernels_clock_still_admits() {
    let mut early = 0;
    for phase in (0..HORIZON_NS).step_by(37) {
        for step in [61, 211, 997] {
            early += u32::from(waited(WINDOW, phase, step).0);
        }
    }
    assert!(
        early > 0,
        "a wait that starts on a reused reading starts a unit below its instant"
    );
}

#[test]
fn a_wait_lengthened_by_the_charge_ends_after_an_owner_on_the_kernels_clock_has_stopped() {
    let clock = steady(&World::new(true));
    let wait = clock.waits(WINDOW).expect("premise: the sum fits");
    assert_eq!(wait, WINDOW + clock.charge());
    assert_eq!(clock.waits(u64::MAX), None, "the sum overflows");
    for phase in (0..HORIZON_NS).step_by(37) {
        for step in [61, 211, 997] {
            let (admits, past) = waited(wait, phase, step);
            assert!(!admits, "phase {phase}, step {step}");
            assert!(
                past <= clock.charge() + 2,
                "the wait ends within the charge and two readings of the owner's end, phase {phase}, step {step}"
            );
        }
    }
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

/// The initial kernel reading falls 400 ns into a microsecond.
fn read_twice(first: u64, second: u64) -> ((u64, u64), (u64, u64), Rc<World>, Clock) {
    let world = World::new(true);
    let clock = steady(&world);
    world.run(1_000_400 - world.boot_ns.get() % 1_000);
    assert_eq!(world.below(&clock), Some(0), "premise: a kernel reading");
    world.run(first);
    let one = (
        clock.now_us().expect("premise: the clock answers"),
        world.kernel_us(),
    );
    world.run(second);
    let two = (
        clock.now_us().expect("premise: the clock answers"),
        world.kernel_us(),
    );
    (one, two, world, clock)
}

#[test]
fn a_report_submitted_behind_a_close_renews_on_held_stamps_where_the_kernels_stamps_tie() {
    let ((closed, kernel_closed), (sent, kernel_sent), world, clock) = read_twice(700, 400);
    assert_eq!(
        (closed + 1, kernel_closed, sent),
        (kernel_sent, kernel_sent, kernel_sent),
        "premise: the close reuses a reading one unit below the kernel's, and the Report reads the kernel"
    );
    let mut held = Tenure::open(&world, &clock, WINDOW);
    let mut kernel = Tenure::stamped(&world, WINDOW, || world.kernel_us());
    held.machine.step(Event::Expire { now: closed });
    kernel.machine.step(Event::Expire { now: kernel_closed });
    report(&mut held.machine, held.token, sent, sent);
    report(&mut kernel.machine, kernel.token, kernel_sent, kernel_sent);
    assert_eq!(held.machine.window_start(), Some(sent));
    assert_eq!(
        kernel.machine.window_end(),
        Some(kernel_closed),
        "equal stamps refuse the renewal"
    );
}

/// A machine in `Recovering` whose window opens on naming reads.
fn on_record() -> (Machine, Token) {
    let session = crate::storage::recovery::next_session();
    let pair = super::gate_fixture::own();
    let bounds = Bounds::new(8, 1, WINDOW, 10, 10, 0).expect("premise: the bounds are valid");
    let mut machine = Machine::issued(bounds, &session, pair);
    machine.cross_boundary(&crate::storage::Fenced::assumed_record_for(pair));
    let token = machine
        .token()
        .expect("premise: the machine issued its token");
    machine.step(Event::Readiness(Readiness::ReadReady { token }));
    machine.step(Event::Readiness(Readiness::AllocationReady { token }));
    (machine, token)
}

#[test]
fn a_failed_read_sent_behind_a_naming_read_keeps_the_window_on_held_stamps_where_the_kernels_stamps_close_it()
 {
    let ((named, kernel_named), (failed, kernel_failed), _, _) = read_twice(300, 500);
    assert_eq!(
        (named, failed, kernel_failed),
        (kernel_named, kernel_named, kernel_named + 1),
        "premise: both sends reuse one reading, and the kernel reads the second a unit later"
    );
    let ((mut held, held_token), (mut kernel, kernel_token)) = (on_record(), on_record());
    held.step(Event::Refresh { at: named });
    held.step(Event::ReadFailed { sent_at: failed });
    kernel.step(Event::Refresh { at: kernel_named });
    kernel.step(Event::ReadFailed {
        sent_at: kernel_failed,
    });
    let admits = |machine: &Machine, token| {
        machine
            .admit_at(Operation::Read, token, kernel_failed)
            .is_ok()
    };
    assert!(
        admits(&held, held_token),
        "equal stamps keep the window open"
    );
    assert!(!admits(&kernel, kernel_token));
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
    use super::super::held::{Ground, Held, Processor, Thread, ground};
    use super::HORIZON_NS;
    use core::arch::asm;
    use std::cell::Cell;
    use std::rc::Rc;

    /// Blocks the calling thread, which the kernel switches out, and returns whether the wait ran in full.
    fn block() -> bool {
        let wait = libc::timespec {
            tv_sec: 0,
            tv_nsec: 1_000,
        };
        // SAFETY: `wait` is a live `timespec`, and a null second argument asks for no remainder.
        unsafe { libc::nanosleep(&raw const wait, std::ptr::null_mut()) == 0 }
    }

    /// Whether `thread` keeps a guard that stands behind `mark`.
    fn guarded(thread: &Thread) -> bool {
        (0..1_000).any(|_| {
            thread.mark();
            thread.marked()
        })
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

    const READINGS: u32 = 200_000;

    /// The boot-clock readings that `READINGS` readings in a row take on `thread`.
    fn backing_readings(thread: Thread) -> u32 {
        let backing = Rc::new(Cell::new(0));
        let clock = Held::new(
            Counted(BootClock::default(), Rc::clone(&backing)),
            thread,
            HORIZON_NS,
        );
        for _ in 0..READINGS {
            assert!(clock.now_us().is_some(), "premise: a reading");
        }
        backing.get()
    }

    #[test]
    fn the_kernels_two_statements_give_the_ground() {
        let counter = Some("arch_sys_counter\n");
        assert_eq!(ground(counter, Some("")), Ground::Sleepless);
        assert_eq!(ground(counter, Some("disk\n")), Ground::Mark);
        assert_eq!(ground(counter, Some("freeze mem disk\n")), Ground::Mark);
        assert_eq!(
            ground(counter, None),
            Ground::Mark,
            "an unread list counts as a kernel that can sleep"
        );
        assert_eq!(ground(Some("jiffies\n"), Some("")), Ground::Absent);
        assert_eq!(
            ground(Some("arch_sys_counter"), Some("")),
            Ground::Absent,
            "a statement cut short of its newline"
        );
        assert_eq!(ground(None, Some("")), Ground::Absent);
    }

    #[test]
    fn a_thread_with_no_ground_reads_the_boot_clock_at_every_reading() {
        let thread = Thread::on(Ground::Absent, block);
        assert!(!guarded(&thread));
        assert_eq!(backing_readings(thread), READINGS);
    }

    #[test]
    fn a_mark_that_survives_its_probe_leaves_the_thread_with_no_ground() {
        // The probe's call returns without blocking, as on a kernel that leaves the mark across a block.
        let thread = Thread::on(Ground::Mark, || true);
        assert!(!guarded(&thread));
        assert_eq!(backing_readings(thread), READINGS);
    }

    #[test]
    fn a_thread_whose_mark_fell_across_its_probe_loses_the_mark_at_the_next_block() {
        let thread = Thread::on(Ground::Mark, block);
        if guarded(&thread) {
            thread.mark();
            assert!(block(), "premise: the thread blocked");
            assert!(!thread.marked());
        } else {
            assert_eq!(
                backing_readings(thread),
                READINGS,
                "a kernel that leaves the mark across a block gives no ground"
            );
        }
    }

    #[test]
    fn a_thread_on_a_kernel_that_lists_no_sleep_state_keeps_its_guard_across_a_block() {
        let thread = Thread::on(Ground::Sleepless, block);
        thread.mark();
        assert!(block(), "premise: the thread blocked");
        assert!(thread.marked());
    }

    #[test]
    fn a_second_value_on_the_thread_takes_the_mark_from_the_first() {
        let (first, second) = (
            Thread::on(Ground::Mark, block),
            Thread::on(Ground::Mark, block),
        );
        first.mark();
        second.mark();
        assert!(!first.marked());
    }

    /// Gives up the calling thread's registration of the area the C library registered for it, and returns
    /// whether the kernel took the call.
    fn unregistered() -> bool {
        // SAFETY: the name is NUL-terminated, and `dlsym` returns null or the address of the C library's
        // `ptrdiff_t`, which lives for the process's life.
        let offset =
            unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"__rseq_offset".as_ptr()).cast::<isize>() };
        if offset.is_null() {
            return false;
        }
        let pointer: usize;
        // SAFETY: the instruction reads the thread pointer into a general register.
        unsafe {
            asm!("mrs {pointer}, tpidr_el0", pointer = out(reg) pointer, options(nomem, nostack, preserves_flags));
        }
        // SAFETY: `offset` is non-null.
        let area = pointer.wrapping_add_signed(unsafe { *offset });
        // The kernel takes the call only with the registration's own length and signature; flag 1 unregisters.
        [32_u32, 20].into_iter().any(|length| {
            // SAFETY: the call names the calling thread's own area and changes its registration alone.
            unsafe { libc::syscall(libc::SYS_rseq, area, length, 1_i32, 0xd428_bc00_u32) == 0 }
        })
    }

    #[test]
    fn a_thread_that_gave_up_its_registration_keeps_no_mark() {
        let case = std::thread::spawn(|| {
            let thread = Thread::on(Ground::Mark, block);
            if !guarded(&thread) {
                return;
            }
            assert!(
                unregistered(),
                "premise: the kernel took the unregistration"
            );
            thread.mark();
            assert!(!thread.marked(), "no kernel clears this thread's mark");
        });
        case.join().expect("the case's thread ended");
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

    #[test]
    fn a_reading_in_front_of_the_boot_clock_stands_within_the_charge_of_a_direct_one() {
        let reuses = guarded(&Thread::new());
        let backing = Rc::new(Cell::new(0));
        let clock = Held::new(
            Counted(BootClock::default(), Rc::clone(&backing)),
            Thread::new(),
            HORIZON_NS,
        );
        let direct = BootClock::default();
        let mut last = 0;
        for _ in 0..READINGS {
            let low = direct.now_us().expect("premise: a reading");
            let reading = clock.now_us().expect("premise: a reading");
            let high = direct.now_us().expect("premise: a reading");
            assert!(last <= reading && low <= reading + clock.charge() && reading <= high);
            last = reading;
        }
        if reuses {
            assert!(
                backing.get() < READINGS / 2,
                "a thread with a ground reuses readings"
            );
        } else {
            assert_eq!(backing.get(), READINGS);
        }
    }
}
