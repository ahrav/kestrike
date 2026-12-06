//! Each bring-up grant checks the driver's latched device loss: window renewal by a Report or a naming read,
//! start and completion of replay, format, medium admission at the gate, further fill intake, and fill
//! publication. Three tables hold one witness row per grant. In each witness row the driver latches the loss
//! directly ahead of the grant, or, for the Report, at the pick that delivers it. Each control row receives its
//! grant with the driver's loss latch clear.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::super::FillPublishError;
use super::super::ReceiveError;
use super::super::device::sim::SimControl;
use super::super::device::{RefusalReason, SubmitRefusal};
use super::super::lookup_tests::lookup;
use super::super::owner::Storage;
use super::super::portable::{ClockScale, PhysicalClock, Reading};
use super::super::publish_tests::{RETRIES, TRIES, budget, key};
use super::super::readiness::{Event, ReadinessError, State};
use super::super::recovery::MetadataOutcome;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::writes as accepted_writes;
use super::super::volume_fixture::{BUFFER, Device, ample_io, device_with, fixture_format};
use super::bootstrap_tests::{arena as plain_arena, attach, attach_with, run, writes};
use super::fence::gated;
use super::gate_fixture::{
    OwnerClock, Strategy, arena as reserving_arena, attach_reserving, bounds_with, limits, medium,
    own, storage as reserving_storage, ticks,
};
use super::metadata::Phase;
use super::volume_tests::storage as plain_storage;
use super::{Basis, Fenced, ServingAuthority};
use crate::failover::serving::Machine;

/// The serving window of a record-basis tenure.
const WINDOW: u64 = 1_000;
const REPORTED: u64 = 200;
const PAYLOAD: usize = 2 * BUFFER as usize + 1000;

/// Each cold-volume test row selects a `Grant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grant {
    BeginReplay,
    CompleteReplay,
    Format,
}

type Window = (Option<u64>, Option<u64>, Option<u64>);

/// `Rows` defers the assertion so one failure names every mismatched row.
#[derive(Default)]
struct Rows(Vec<String>);

impl Rows {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, row: String, seen: T, expected: T) {
        if seen != expected {
            self.0
                .push(format!("{row}: saw {seen:?}, expected {expected:?}"));
        }
    }

    fn hold(self) {
        assert!(self.0.is_empty(), "rows that differ: {:#?}", self.0);
    }
}

fn row(site: &str, kind: &str) -> String {
    format!("{site} {kind}")
}

fn exact(now: &Rc<Cell<u64>>) -> Box<OwnerClock> {
    Box::new(OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(now),
    })
}

fn tick_until<D: super::super::device::Disk>(
    volume: &mut super::Volume<'_, '_, TestPlatform, D>,
    control: &SimControl,
    what: &str,
    done: impl Fn(&super::Volume<'_, '_, TestPlatform, D>) -> bool,
) {
    for _ in 0..8 {
        if done(volume) {
            return;
        }
        ticks(volume, control, 1);
    }
    assert!(done(volume), "premise: {what} within eight ticks");
}

#[derive(Debug, PartialEq, Eq)]
struct Renewal {
    window: Window,
    latched: bool,
}

fn report_renewal(latched: bool) -> Renewal {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    let now = Rc::new(Cell::new(10));
    volume.set_serving_clock(exact(&now));
    ticks(&mut volume, &control, 16);
    assert!(
        volume.authority.report.is_none() && volume.serving_window().0 == Some(10),
        "premise: the gate's Report renewed the window and no Report is outstanding"
    );
    // A zero completion budget keeps the periodic Report pending so the latched case can arm `gone_at_pick` before completion.
    registry.borrow_mut().budget = Some(0);
    now.set(REPORTED);
    tick_until(&mut volume, &control, "a periodic Report", |volume| {
        volume.authority.report.is_some()
    });
    if latched {
        registry.borrow_mut().gone_at_pick = Some((control.clone(), false));
    }
    registry.borrow_mut().budget = None;
    tick_until(&mut volume, &control, "the Report's terminal", |volume| {
        volume.authority.report.is_none()
    });
    assert!(
        volume.authority.polled.is_ok() && registry.borrow().gone_at_pick.is_none(),
        "premise: the pick that latched the loss delivered a Report the volume judged"
    );
    Renewal {
        window: volume.serving_window(),
        latched: volume.lost,
    }
}

fn naming_renewal(latched: bool) -> Renewal {
    let _gated = gated();
    let (arena, storage) = (plain_arena(), plain_storage(2));
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own(), crate::failover::records::Reach::Instance);
    let now = Rc::new(Cell::new(0));
    let session = crate::storage::next_session();
    let bounds = bounds_with(limits(), WINDOW, 0);
    let machine = Machine::issued(bounds, &session, own());
    let authority = ServingAuthority::new(bounds, machine, exact(&now), session);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.window_basis(),
        Some(Basis::Record),
        "premise: the gate passed on the driver's statement"
    );
    now.set(10);
    if latched {
        control.set_gone();
    }
    crate::host::renewal::read_naming(&mut volume);
    Renewal {
        window: volume.serving_window(),
        latched: volume.lost,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Replay {
        answer: Result<State, ReadinessError>,
        latched: bool,
    },
    Format {
        answer: Result<(), MetadataOutcome>,
        reset_staged: bool,
        writes: Vec<u64>,
        latched: bool,
    },
}

/// `grant` on a cold volume over fresh media: a format at `Unformatted`, a replay step once the volume opened.
fn cold_grant(grant: Grant, latched: bool) -> Seen {
    let (arena, storage) = (plain_arena(), plain_storage(2));
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = attach(&storage, &arena, disk);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
    if grant != Grant::Format {
        volume
            .format_from(fixture_format)
            .expect("premise: formats");
        assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
        assert_eq!(volume.readiness(), State::Loaded, "premise: loaded");
    }
    if grant == Grant::CompleteReplay {
        // `BeginReplay` gives `complete_replay` an active replay to finish.
        let began = (volume.storage.readiness).apply(Event::BeginReplay {
            matches: true,
            rows: 1,
        });
        assert_eq!(began, Ok(State::Replaying), "premise: replaying");
    }
    let before = writes(&control).len();
    if latched {
        control.set_gone();
    }
    match grant {
        Grant::BeginReplay => Seen::Replay {
            answer: volume.begin_replay(storage.feed_contract(), 0),
            latched: volume.lost,
        },
        Grant::CompleteReplay => Seen::Replay {
            answer: volume.complete_replay(),
            latched: volume.lost,
        },
        Grant::Format => {
            let answer = volume.format_from(fixture_format);
            let reset_staged = matches!(volume.metadata.phase, Phase::Reset { .. });
            let latched = volume.lost;
            ticks(&mut volume, &control, 8);
            Seen::Format {
                answer,
                reset_staged,
                writes: writes(&control)[before..].to_vec(),
                latched,
            }
        }
    }
}

/// After the driver latches a loss, a Report's terminal ends the window at the latest sample, a naming read leaves
/// the window in its initial empty state, both replay steps return `Ended(Withheld)`, and format returns
/// `Unformatted`.
#[test]
fn a_window_or_readiness_grant_behind_a_latched_loss_is_refused() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "control"), (true, "witness")] {
        rows.check(
            row("1 Report renewal", kind),
            report_renewal(latched),
            match latched {
                false => Renewal {
                    window: (Some(REPORTED), Some(u64::MAX), None),
                    latched: false,
                },
                true => Renewal {
                    window: (Some(10), Some(REPORTED), Some(REPORTED)),
                    latched: true,
                },
            },
        );
        rows.check(
            row("2 naming renewal", kind),
            naming_renewal(latched),
            Renewal {
                window: match latched {
                    false => (Some(10), Some(10 + WINDOW), None),
                    true => (None, None, None),
                },
                latched,
            },
        );
        for (site, grant) in [
            ("3 begin_replay", Grant::BeginReplay),
            ("4 complete_replay", Grant::CompleteReplay),
        ] {
            let answer = match latched {
                false => Ok(State::Live),
                true => Err(ReadinessError::Ended(State::Withheld)),
            };
            let expected = Seen::Replay { answer, latched };
            rows.check(row(site, kind), cold_grant(grant, latched), expected);
        }
        rows.check(
            row("5 format", kind),
            cold_grant(Grant::Format, latched),
            match latched {
                false => Seen::Format {
                    answer: Ok(()),
                    reset_staged: true,
                    writes: vec![0, 4096],
                    latched: false,
                },
                true => Seen::Format {
                    answer: Err(MetadataOutcome::Unformatted),
                    reset_staged: false,
                    writes: Vec::new(),
                    latched: true,
                },
            },
        );
    }
    rows.hold();
}

#[derive(Debug, PartialEq, Eq)]
struct Intake {
    first: Result<usize, ReceiveError>,
    second: Result<usize, ReceiveError>,
    received: u64,
    accepted: usize,
}

/// The third return value counts payload bytes through the end of the second segment.
fn three_segments<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    buffers: &'a super::super::BufferArena<TestPlatform>,
) -> (
    Device<'s, 'a>,
    super::super::WritableFill<'s, 'a, TestPlatform>,
    usize,
) {
    let dev = Device::new(storage, buffers);
    let fill = super::super::writable_tests::reserve(storage, &key(2), 16, PAYLOAD - 16).unwrap();
    let through_second = 2 * BUFFER as usize - fill.layout().record().header_bytes();
    (dev, fill, through_second)
}

fn intake(latched: bool) -> (Intake, usize) {
    use super::super::writable_tests::{bytes, wide};
    let (storage, buffers) = (wide(2, 8), super::super::volume_fixture::arena());
    let (mut dev, mut fill, through_second) = three_segments(&storage, &buffers);
    let payload = bytes(PAYLOAD, 2);
    let before = accepted_writes(&dev.control);
    if latched {
        dev.control.latch_gone_at_accept();
    }
    let first = fill.receive(&mut dev.volume, &payload, &mut ample_io());
    let rest = &payload[*first.as_ref().unwrap_or(&0)..];
    let second = fill.receive(&mut dev.volume, rest, &mut ample_io());
    let seen = Intake {
        first,
        second,
        received: fill.received(),
        accepted: accepted_writes(&dev.control) - before,
    };
    (seen, through_second)
}

/// A `QueueFull` refusal leaves the second segment staged for retry. When `latched` is true, accepting the retry
/// latches the loss.
fn retried_intake(latched: bool) -> (Intake, usize) {
    use super::super::writable_tests::{bytes, wide};
    let (storage, buffers) = (wide(2, 8), super::super::volume_fixture::arena());
    let (mut dev, mut fill, through_second) = three_segments(&storage, &buffers);
    let payload = bytes(PAYLOAD, 3);
    dev.control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    let first = fill.receive(&mut dev.volume, &payload[..through_second], &mut ample_io());
    assert!(
        first == Ok(through_second) && fill.submit_refused(),
        "premise: the second segment is staged behind a refused submit: {first:?}"
    );
    let before = accepted_writes(&dev.control);
    if latched {
        dev.control.latch_gone_at_accept();
    }
    let second = fill.receive(&mut dev.volume, &payload[through_second..], &mut ample_io());
    let seen = Intake {
        first,
        second,
        received: fill.received(),
        accepted: accepted_writes(&dev.control) - before,
    };
    (seen, through_second)
}

/// When accepting a segment write latches the loss, `receive` consumes payload through the end of that segment,
/// and a `receive` whose retried segment latches it returns `Lost`.
#[test]
fn a_fill_behind_a_latched_loss_takes_the_bytes_through_the_latched_segment_alone() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "control"), (true, "witness")] {
        let (seen, through) = intake(latched);
        let expected = match latched {
            false => Intake {
                first: Ok(PAYLOAD),
                second: Ok(0),
                received: PAYLOAD as u64,
                accepted: 3,
            },
            true => Intake {
                first: Ok(through),
                second: Err(ReceiveError::Lost),
                received: through as u64,
                accepted: 1,
            },
        };
        rows.check(row("6 receive", kind), seen, expected);
        let (seen, through) = retried_intake(latched);
        let expected = match latched {
            false => Intake {
                first: Ok(through),
                second: Ok(PAYLOAD - through),
                received: PAYLOAD as u64,
                accepted: 3,
            },
            true => Intake {
                first: Ok(through),
                second: Err(ReceiveError::Lost),
                received: through as u64,
                accepted: 1,
            },
        };
        rows.check(
            row("6 receive behind a retried segment", kind),
            seen,
            expected,
        );
    }
    rows.hold();
}

#[derive(Debug, PartialEq, Eq)]
struct Gate {
    admissions: usize,
    outcome: MetadataOutcome,
    readiness: State,
    latched: bool,
    medium: bool,
}

fn restart_gate(latched: bool) -> Gate {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed());
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    if latched {
        registry.borrow_mut().gone_at_reach = Some(control.clone());
    }
    ticks(&mut volume, &control, 8);
    let registry = registry.borrow();
    assert!(
        registry.gone_at_reach.is_none(),
        "premise: the gate's reach query took the latch"
    );
    Gate {
        admissions: registry.admissions.len(),
        outcome: volume.metadata_outcome(),
        readiness: volume.readiness(),
        latched: volume.lost,
        medium: registry.medium + medium(&control) > 0,
    }
}

struct Latching {
    inner: Box<dyn PhysicalClock>,
    armed: Rc<RefCell<Option<SimControl>>>,
}

impl super::super::portable::clock_seal::Sealed for Latching {}

impl PhysicalClock for Latching {
    fn scale(&self) -> ClockScale {
        self.inner.scale()
    }

    fn read(&mut self) -> Reading {
        if let Some(control) = self.armed.borrow_mut().take() {
            control.set_gone();
        }
        self.inner.read()
    }
}

/// `Clear` selects the control case. `Clock` latches the loss at the first physical-clock read during `publish`,
/// and `Bind` latches it behind the record's bind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latch {
    Clear,
    Clock,
    Bind,
}

fn publication(latch: Latch) -> (Result<(), FillPublishError>, bool) {
    use super::super::portable::scripted::ScriptedClock;
    use super::super::publication::AFTER_BIND;
    use super::super::publication_tests::{DEADLINE, filled, ready_with};
    let storage: Storage<TestPlatform> = ready_with(2, 16, 8);
    let buffers = super::super::volume_fixture::arena_with(4, 5);
    let armed = Rc::new(RefCell::new(None));
    let clock = Latching {
        inner: ScriptedClock::trusted(),
        armed: Rc::clone(&armed),
    };
    let mut dev = Device::clocked(&storage, &buffers, Box::new(clock));
    let fill = filled(&storage, &mut dev, &key(1), &[1; 20]);
    match latch {
        Latch::Clear => {}
        Latch::Clock => *armed.borrow_mut() = Some(dev.control.clone()),
        Latch::Bind => {
            let control = dev.control.clone();
            AFTER_BIND.with(|hook| *hook.borrow_mut() = Some(Box::new(move || control.set_gone())));
        }
    }
    let published = (fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())).map(drop);
    assert!(
        armed.borrow().is_none() && AFTER_BIND.with(|hook| hook.borrow().is_none()),
        "premise: {latch:?}: the publication took its latch"
    );
    let mut reader = storage.register().unwrap();
    let visible = lookup(&mut reader, &key(1), RETRIES).is_ok();
    (published, visible)
}

#[test]
fn a_gate_or_a_publication_behind_a_latched_loss_is_refused() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "control"), (true, "witness")] {
        let expected = match latched {
            false => Gate {
                admissions: 1,
                outcome: MetadataOutcome::Unformatted,
                readiness: State::Loading,
                latched: false,
                medium: true,
            },
            true => Gate {
                admissions: 0,
                outcome: MetadataOutcome::Bootstrapping,
                readiness: State::Withheld,
                latched: true,
                medium: false,
            },
        };
        rows.check(row("7 gate", kind), restart_gate(latched), expected);
        let refused = match latched {
            false => (Ok(()), true),
            true => (Err(FillPublishError::Closed), false),
        };
        for (site, latch) in [
            ("8 publish, latched at the expiry's reading", Latch::Clock),
            ("8 publish, latched behind the bind", Latch::Bind),
        ] {
            let latch = if latched { latch } else { Latch::Clear };
            rows.check(row(site, kind), publication(latch), refused);
        }
    }
    rows.hold();
}
