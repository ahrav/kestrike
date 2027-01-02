use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};

use super::{CLOCK, Cycle, PARK_US, Parking, SLICE_US, STEP_US, Turns, park, reading};
use crate::failover::records::Host;
use crate::failover::retire::Target;
use crate::host::cause::Cause;
use crate::host::cycle::CycleEnd;
use crate::host::exit::Refusal;
use crate::host::incarnation::Opening;
use crate::host::{Exit, Rerun};
use crate::net::ownership::ShardGeneration;
use crate::storage::ServingClock;

struct Suspended {
    detected: Cell<bool>,
    dead: bool,
}

impl ServingClock for Suspended {
    fn now_us(&self) -> Option<u64> {
        (!self.dead && !self.detected.get()).then_some(70)
    }

    fn clear_suspend(&mut self) {
        self.detected.set(false);
    }
}

#[test]
fn a_suspend_is_acknowledged_and_a_dead_clock_steps_on_and_owns_the_stop_it_raised() {
    let mut clock = Suspended {
        detected: Cell::new(true),
        dead: false,
    };
    assert_eq!(
        reading(&mut clock),
        Some(70),
        "the reading behind a suspend"
    );
    clock.dead = true;
    assert_eq!(reading(&mut clock), None);

    for stood in [false, true] {
        let (turns, stop) = (Turns::default(), AtomicBool::new(stood));
        let pauses = RefCell::new(Vec::new());
        let pause = |step| pauses.borrow_mut().push(step);
        assert_eq!(turns.turn(Some(70), &stop, pause), 70);
        assert_eq!(
            turns.turn(Some(60), &stop, pause),
            70,
            "the clock never falls"
        );
        assert_eq!(turns.turn(None, &stop, pause), 70 + STEP_US);
        assert_eq!(
            turns.turn(Some(1 << 40), &stop, pause),
            70 + 2 * STEP_US,
            "a clock that failed once steps on"
        );
        assert_eq!(pauses.borrow().len(), 2, "each step pauses");
        assert!(stop.load(Ordering::Acquire));
        let fault = Exit::Fault(CLOCK.to_owned());
        let own = if stood { Exit::Stopped } else { fault };
        assert_eq!(
            turns.ended(Exit::Stopped, Some(Exit::Stopped)),
            (own.clone(), Some(own)),
            "the stop word stood ahead of the failure: {stood}"
        );
        assert_eq!(turns.ended(Exit::Deposed, None), (Exit::Deposed, None));
    }
}

#[test]
fn a_park_ahead_of_the_stop_ends_the_wait_and_one_behind_it_counts_its_period_and_reads_the_word() {
    let (parking, stop) = (Cell::new(Parking::Unstopped), AtomicBool::new(false));
    let (parked, slept) = (Cell::new(0), Cell::new(0_u64));
    let pause = |slice: std::time::Duration| slept.set(slept.get() + slice.as_micros() as u64);
    assert!(park(&parking, &stop, &parked, 10, pause));
    assert_eq!((parking.get(), slept.get()), (Parking::Standby, 0));
    assert!(
        stop.swap(false, Ordering::AcqRel),
        "the wait's stop is asked"
    );

    parking.set(Parking::Stopped);
    assert!(
        !park(&parking, &stop, &parked, 10, pause),
        "the bound ends it"
    );
    assert_eq!(slept.get(), 10);
    assert!(park(&parking, &stop, &parked, 2 * PARK_US, pause));
    assert_eq!(slept.get(), PARK_US, "the period counts over two calls");
    stop.store(true, Ordering::Release);
    assert!(!park(&parking, &stop, &parked, PARK_US, pause));
    assert_eq!(
        slept.get(),
        PARK_US + SLICE_US,
        "a set word ends it in one slice"
    );
}

#[test]
fn a_cycle_is_whole_only_behind_a_clean_client_exits_that_did_not_unwind_and_no_panic() {
    let (stopped, unwound) = (Exit::Stopped, Exit::Rerun(Rerun::Unwound));
    // A refused open whose cause is an exit that did not unwind: the open of a bring-up that ended cleared.
    let cleared = Opening::Refused(Cause::Exit(Exit::Rerun(Rerun::Cleared)));
    let read = |seen, tallied, exit, left, panicked| {
        Cycle::read(seen, tallied, (exit, &cleared), left, panicked)
    };
    let end = Some(CycleEnd::Unknown);
    assert_eq!(read(None, Some(None), &stopped, None, false), Cycle::Whole);
    for (case, cycle) in [
        ("no client", read(None, None, &stopped, None, false)),
        (
            "an exit unwound",
            read(None, Some(None), &unwound, None, false),
        ),
        (
            "a park unwound",
            read(None, Some(None), &stopped, Some(&unwound), false),
        ),
        ("a panic", read(None, Some(None), &stopped, None, true)),
    ] {
        assert_eq!(cycle, Cycle::Unproven, "{case}");
    }
    for (case, cycle) in [
        ("a turn's end", read(end, Some(None), &stopped, None, true)),
        (
            "the client's own",
            read(None, Some(end), &stopped, None, false),
        ),
    ] {
        assert_eq!(cycle, Cycle::Ended(CycleEnd::Unknown), "{case}");
    }

    // The park of a warm bring-up at the bound of held warm ends, ended by a stop request, with no panic kept. A
    // bring-up that held and one whose turn unwound leave the same exit and the same end of the park, and the
    // refused open alone tells the two: the first is whole and the second is not proven. A reading of the two
    // exits and no open reads the second whole and fails here.
    let target = Target {
        generation: ShardGeneration::new(3).expect("a generation"),
        owner: Host::new(11).expect("a host"),
        attempts: 6,
    };
    let parked = Exit::Refused(Refusal::WarmLoad(target));
    let rose = Opening::Refused(Cause::Exit(unwound.clone()));
    let left = Some(&stopped);
    assert_eq!(read(None, Some(None), &parked, left, false), Cycle::Whole);
    let behind = |seen, tallied| Cycle::read(seen, tallied, (&parked, &rose), left, false);
    assert_eq!(
        behind(None, Some(None)),
        Cycle::Unproven,
        "a parked bring-up that unwound"
    );
    // An end that the tally or a turn names stands ahead of the unwinding.
    assert_eq!(behind(None, Some(end)), Cycle::Ended(CycleEnd::Unknown));
    assert_eq!(behind(end, Some(None)), Cycle::Ended(CycleEnd::Unknown));
}
