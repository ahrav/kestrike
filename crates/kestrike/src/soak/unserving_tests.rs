//! These [`SoakFailure::Unserving`] cases use a reserving device and a stepped serving clock to control Report
//! delays.

use std::cell::Cell;
use std::rc::Rc;

use super::bound::{
    SHAPE, arena_with, attach, shape_admitted, storage_config, storage_indexed, tenure,
};
use super::{SMOKE, SMOKE_BOUND, Soak, SoakFailure};
use crate::failover::bounds::Bounds;
use crate::failover::records::Reach;
use crate::failover::serving::Denial;
use crate::storage::device::sim::{SimConfig, media, sim_attached};
use crate::storage::gate_fixture::{self, own};
use crate::storage::owner_fixture::{TestPlatform, set_clock};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::{config_for, facts_for};
use crate::storage::{
    AuthorityRefusal, EngineBudget, ReservationLimits, ServingClock, session_at, test_recovery,
};

/// The serving clock advances by `STEP` microseconds after each soak step that recorded no failure.
const STEP: u64 = 100;

#[derive(Clone)]
struct Stepped(Rc<Cell<u64>>);

impl ServingClock for Stepped {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

/// One run's bounds and Report delay, in microseconds of the stepped clock.
#[derive(Clone, Copy)]
struct Inputs {
    deadline: u64,
    period: u64,
    window: u64,
    /// A Report submitted at or after step `prompt_steps` stays pending this long.
    report: u64,
    prompt_steps: u64,
    steps: u64,
}

fn failure(inputs: Inputs) -> Option<SoakFailure> {
    let limits = ReservationLimits::new(3, 2, inputs.deadline, 1_000_000).unwrap();
    let bounds = Bounds::new(3, 1, inputs.window, inputs.deadline, inputs.period, 1).unwrap();
    let validated = storage_config(&SMOKE, &SMOKE_BOUND, test_recovery()).expect("smoke config");
    let storage = storage_indexed(&validated, &SMOKE_BOUND, TestPlatform::heap(4096)).unwrap();
    set_clock(&storage, &[Some(1)]);
    let arena = arena_with(
        TestPlatform::heap(4096),
        &mut EngineBudget::new(usize::MAX),
        Some(limits),
    )
    .expect("the soak's arena");
    let capacity = SMOKE_BOUND.raw_bytes as u64;
    let (disk, control) = sim_attached(
        SimConfig {
            capacity,
            queue_depth: u32::from(SHAPE.table_depth),
            max_transfer: SHAPE.buffer_bytes,
            ..config_for(7)
        },
        media(capacity),
        facts_for(capacity, SHAPE.buffer_bytes),
    );
    let registry = gate_fixture::registry();
    let disk = gate_fixture::reserving_as(disk, &registry, own(), 10).with_limits(limits);
    shape_admitted(&storage, &arena, &disk).expect("the attach shape");
    let clock = Stepped(Rc::new(Cell::new(1_000_000)));
    let authority = tenure(
        bounds,
        session_at(1, 0),
        own(),
        Box::new(clock.clone()),
        None,
    );
    let volume = attach(&storage, &arena, disk, ScriptedClock::trusted(), authority)
        .map_err(|(error, _)| error)
        .expect("the soak's attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, SMOKE, Vec::new());
    soak.device = Some(control);
    let (mut seen, mut pending_since) = (0, None);
    for step in 0..inputs.steps {
        let _ = soak.step_with(None);
        if soak.failure().is_some() {
            break;
        }
        let reports = registry.borrow().reports();
        if reports > seen && step >= inputs.prompt_steps {
            pending_since = Some(clock.0.get());
            registry.borrow_mut().budget = Some(0);
        }
        seen = reports;
        clock.0.set(clock.0.get() + STEP);
        if pending_since.is_some_and(|since| clock.0.get() - since >= inputs.report) {
            registry.borrow_mut().budget = None;
            pending_since = None;
        }
    }
    registry.borrow_mut().budget = None;
    soak.close().failure
}

const TIMEOUT: SoakFailure = SoakFailure::Unserving {
    refusal: AuthorityRefusal::ReportTimeout,
};
const EXPIRED: SoakFailure = SoakFailure::Unserving {
    refusal: AuthorityRefusal::Admission(Denial::WindowExpired),
};

/// A deadline of 2 ms, a period of 1 ms and a window of 10 ms, with every Report certified in its next step.
const PROMPT: Inputs = Inputs {
    deadline: 2_000,
    period: 1_000,
    window: 10_000,
    report: 0,
    prompt_steps: 0,
    steps: 4_000,
};

#[test]
fn a_run_whose_reports_meet_the_deadline_inside_the_window_records_no_failure() {
    assert_eq!(failure(PROMPT), None);
    let slow = Inputs {
        report: 1_700,
        ..PROMPT
    };
    assert_eq!(failure(slow), None, "1.7 ms a Report under a 10 ms window");
}

#[test]
fn a_gate_report_pending_at_its_deadline_ends_the_run_unserving_with_the_report_timeout() {
    let late = Inputs {
        report: 3_000,
        ..PROMPT
    };
    assert_eq!(failure(late), Some(TIMEOUT));
}

#[test]
fn a_report_pending_at_its_deadline_under_a_serving_volume_ends_the_run_unserving() {
    let late = Inputs {
        report: 3_000,
        prompt_steps: 1_000,
        ..PROMPT
    };
    assert_eq!(failure(late), Some(TIMEOUT));
}

/// The window of 3,002 microseconds is the smallest the bounds admit over a period of 1,000, a deadline of 2,000
/// and a clock error of 1. Each Report takes 1,700 microseconds, so the next one is certified 3,400 microseconds
/// behind the last submission and the window closes in between.
#[test]
fn a_window_that_closes_between_two_reports_inside_their_deadline_ends_the_run_unserving() {
    let slow = Inputs {
        report: 1_700,
        prompt_steps: 1_000,
        ..PROMPT
    };
    let smallest = Inputs {
        window: 3_002,
        ..slow
    };
    assert_eq!(failure(smallest), Some(EXPIRED));
    let twice = Inputs {
        window: 3_900,
        ..slow
    };
    assert_eq!(
        failure(twice),
        None,
        "a window above twice the Report's time"
    );
}

#[test]
fn each_unserving_failure_names_the_input_to_raise_in_its_remedy() {
    let timeout = TIMEOUT.remedy(Reach::Shared).expect("a remedy");
    assert!(timeout.contains("KESTRIKE_T_REPORT"), "{timeout}");
    let expired = EXPIRED.remedy(Reach::Shared).expect("a remedy");
    assert!(expired.contains("KESTRIKE_SERVING_WINDOW_US"), "{expired}");
    assert!(!TIMEOUT.follows_from_not_serving() && !EXPIRED.follows_from_not_serving());
}
