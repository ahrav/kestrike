//! These cases check that the volume keeps serving under `bounds` while each Report meets its deadline. A
//! reserving double holds Reports pending from step `PROMPT_STEPS` onward, and the case advances the serving
//! clock after each soak step.

use std::cell::Cell;
use std::rc::Rc;

use super::bound::{
    SMOKE_BOUND, arena_with, attach, shape_admitted, storage_config, storage_indexed, tenure,
};
use super::{SMOKE, Soak, SoakFailure};
use crate::bind::DeviceKind;
use crate::failover::bounds::{Bounds, BoundsError};
use crate::storage::device::sim::{SimConfig, media, sim_attached};
use crate::storage::gate_fixture::{self, own};
use crate::storage::owner_fixture::{TestPlatform, set_clock};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::volume_fixture::{config_for, facts_for};
use crate::storage::{AttachShape, ReservationLimits, ServingClock, session_at, test_recovery};

const SHAPE: AttachShape = AttachShape::expected(DeviceKind::Ebs, 8192);

/// The serving clock advances by `STEP` microseconds after each soak step.
const STEP: u64 = 10;

/// The first `PROMPT_STEPS` steps give the volume time to start serving before the double holds a Report.
const PROMPT_STEPS: u64 = 1_000;

const STEPS: u64 = 8_000;

const DEADLINE: u64 = 2_000;
const PERIOD: u64 = 1_000;
const CLOCK_ERROR: u64 = 1;

#[derive(Clone)]
struct Stepped(Rc<Cell<u64>>);

impl ServingClock for Stepped {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

/// The soak stops at the first failure or after `STEPS` steps. From step `PROMPT_STEPS` on, the double holds
/// each Report pending until the stepped clock has advanced `report` microseconds. The first returned count is
/// the number of held Reports the double released. The second counts those whose release found the window of the
/// certificate before theirs open, with its end past the stepped clock and no close recorded.
fn run(bounds: Bounds, report: u64) -> (Option<SoakFailure>, u32, u32) {
    let limits = ReservationLimits::new(3, 2, bounds.report_deadline(), 1_000_000).unwrap();
    let validated =
        storage_config(&SMOKE, &SMOKE_BOUND, test_recovery(), &SHAPE).expect("smoke config");
    let storage = storage_indexed(&validated, &SMOKE_BOUND, TestPlatform::heap(4096)).unwrap();
    set_clock(&storage, &[Some(1)]);
    let arena = arena_with(
        TestPlatform::heap(4096),
        Some(limits),
        SHAPE.maintenance_pool(DeviceKind::Ebs),
        &SHAPE,
        None,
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
    shape_admitted(&storage, &arena, &disk, &SHAPE).expect("the attach shape");
    let clock = Stepped(Rc::new(Cell::new(1_000_000)));
    let authority = tenure(
        bounds,
        session_at(1, 0),
        own(),
        Box::new(clock.clone()),
        None,
    );
    let volume = attach(
        &storage,
        &arena,
        disk,
        ScriptedClock::trusted(),
        authority,
        SHAPE.table_depth,
    )
    .map_err(|(error, _)| error)
    .expect("the soak's attach");
    let reader = storage.register().unwrap();
    let mut soak = Soak::new(&storage, volume, reader, SMOKE, Vec::new());
    soak.device = Some(control);
    let (mut seen, mut pending_since, mut held, mut open) = (0, None, 0, 0);
    for step in 0..STEPS {
        let _ = soak.step_with(None);
        if soak.failure().is_some() {
            break;
        }
        let reports = registry.borrow().reports();
        if reports > seen && step >= PROMPT_STEPS {
            pending_since = Some(clock.0.get());
            registry.borrow_mut().budget = Some(0);
        }
        seen = reports;
        clock.0.set(clock.0.get() + STEP);
        if pending_since.is_some_and(|since| clock.0.get() - since >= report) {
            let (_, end, closed) = soak.volume.serving_window();
            let stands = closed.is_none() && end.is_some_and(|end| clock.0.get() < end);
            open += u32::from(stands);
            registry.borrow_mut().budget = None;
            pending_since = None;
            held += 1;
        }
    }
    registry.borrow_mut().budget = None;
    (soak.close().failure, held, open)
}

/// From step `PROMPT_STEPS` on the double holds Reports for 1.95 ms, inside the 2 ms deadline and past the 1 ms
/// period.
#[test]
fn a_window_that_closes_between_two_reports_inside_their_deadline_is_refused_at_construction() {
    let bounds = |window| Bounds::new(3, 1, window, DEADLINE, PERIOD, CLOCK_ERROR);
    for window in [3_002, 3_900] {
        assert_eq!(
            bounds(window),
            Err(BoundsError::WindowTooShort {
                window,
                needed_above: 4_001,
            })
        );
    }
    let least = (1..=10_000)
        .find_map(|window| bounds(window).ok())
        .expect("a window the bounds admit");
    assert_eq!(least.window(), 4_002);
    let (failure, held, open) = run(least, 1_950);
    assert_eq!(
        open, held,
        "each held Report's certificate came while the window of the certificate before it stood open"
    );
    assert_eq!(failure, None);
    assert!(held >= 2, "the double held {held} Reports for 1.95 ms each");
}
