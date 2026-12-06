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
use super::super::lookup_tests::lookup;
use super::super::owner::Storage;
use super::super::portable::{ClockScale, PhysicalClock, Reading};
use super::super::publish_tests::{RETRIES, TRIES, budget, key};
use super::super::readiness::{Event, ReadinessError, State};
use super::super::recovery::MetadataOutcome;
use super::super::test_platform::TestPlatform;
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

/// Each cold-volume test row selects a `Grant`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grant {
    BeginReplay,
    CompleteReplay,
    Format,
}

type Window = (Option<u64>, Option<u64>, Option<u64>);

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

/// The tuple records the Report's submission sample, the serving window, the latest deadline sample and the
/// volume's loss flag. The last three fields reflect the state after the volume applies the Report's terminal.
type Renewed = (u64, Window, u64, bool);

fn report_renewal(latched: bool) -> Renewed {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    let now = Rc::new(Cell::new(10));
    volume.set_serving_clock(exact(&now));
    ticks(&mut volume, &control, 16);
    assert!(
        volume.authority.report.is_none() && volume.serving_window().0.is_some(),
        "premise: the gate's Report renewed the window and no Report is outstanding"
    );
    registry.borrow_mut().budget = Some(0);
    now.set(200);
    tick_until(&mut volume, &control, "a periodic Report", |volume| {
        volume.authority.report.is_some()
    });
    let submitted = volume.authority.report.expect("outstanding").2;
    if latched {
        registry.borrow_mut().gone_at_pick = Some((control.clone(), false));
    }
    registry.borrow_mut().budget = None;
    tick_until(&mut volume, &control, "the Report's terminal", |volume| {
        volume.authority.report.is_none()
    });
    let window = volume.serving_window();
    (submitted, window, volume.authority.now, volume.is_lost())
}

/// The serving window after a naming read on a single-reach attach past its gate, and the volume's loss flag.
fn naming_renewal(latched: bool) -> (Window, bool) {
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
    (volume.serving_window(), volume.is_lost())
}

#[derive(Debug, PartialEq, Eq)]
enum Seen {
    /// A replay step's answer and the volume's loss flag.
    Replay(Result<State, ReadinessError>, bool),
    /// The format's answer, whether a RESET is staged, and the starts of the writes submitted behind it.
    Format(Result<(), MetadataOutcome>, bool, Vec<u64>),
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
        Grant::BeginReplay => {
            let began = volume.begin_replay(storage.feed_contract(), 0);
            Seen::Replay(began, volume.is_lost())
        }
        Grant::CompleteReplay => Seen::Replay(volume.complete_replay(), volume.is_lost()),
        Grant::Format => {
            let formatted = volume.format_from(fixture_format);
            let reset = matches!(volume.metadata.phase, Phase::Reset { .. });
            ticks(&mut volume, &control, 8);
            Seen::Format(formatted, reset, writes(&control)[before..].to_vec())
        }
    }
}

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

/// After the driver latches a loss, a Report's terminal ends the window at the latest sample, a naming read leaves
/// the window in its initial empty state, both replay steps return `Ended(Withheld)`, and format returns
/// `Unformatted`.
#[test]
fn a_window_or_readiness_grant_behind_a_latched_loss_is_refused() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "control"), (true, "witness")] {
        let (submitted, window, now, lost) = report_renewal(latched);
        rows.check(
            row("1 Report renewal (renewed, expired at, lost)", kind),
            (window.0 == Some(submitted), window.2, lost),
            match latched {
                false => (true, None, false),
                true => (false, Some(now), true),
            },
        );
        rows.check(
            row("2 naming renewal (window, lost)", kind),
            naming_renewal(latched),
            match latched {
                false => ((Some(10), Some(10 + WINDOW), None), false),
                true => ((None, None, None), true),
            },
        );
        for (site, grant) in [
            ("3 begin_replay", Grant::BeginReplay),
            ("4 complete_replay", Grant::CompleteReplay),
        ] {
            let expected = match latched {
                false => Seen::Replay(Ok(State::Live), false),
                true => Seen::Replay(Err(ReadinessError::Ended(State::Withheld)), true),
            };
            rows.check(row(site, kind), cold_grant(grant, latched), expected);
        }
        rows.check(
            row("5 format (answer, RESET staged, writes)", kind),
            cold_grant(Grant::Format, latched),
            match latched {
                false => Seen::Format(Ok(()), true, vec![0, 4096]),
                true => Seen::Format(Err(MetadataOutcome::Unformatted), false, Vec::new()),
            },
        );
    }
    rows.hold();
}

/// The payload spans three segments.
fn intake(
    latched: bool,
) -> (
    Result<usize, ReceiveError>,
    Result<usize, ReceiveError>,
    usize,
    usize,
) {
    use super::super::writable_tests::{bytes, reserve, wide};
    let storage = wide(2, 8);
    let buffers = super::super::volume_fixture::arena();
    let mut dev = Device::new(&storage, &buffers);
    let len = 2 * BUFFER as usize + 1000;
    let payload = bytes(len, 2);
    let mut fill = reserve(&storage, &key(2), 16, len - 16).unwrap();
    let segments = 2 * BUFFER as usize - fill.layout().record().header_bytes();
    let accepted = super::super::volume_fixture::writes(&dev.control);
    if latched {
        dev.control.latch_gone_at_accept();
    }
    let first = fill.receive(&mut dev.volume, &payload, &mut ample_io());
    let rest = &payload[*first.as_ref().unwrap_or(&0)..];
    let second = fill.receive(&mut dev.volume, rest, &mut ample_io());
    let accepted = super::super::volume_fixture::writes(&dev.control) - accepted;
    (first, second, segments, accepted)
}

/// A `receive` that latches the loss at the accepted write of the fill's second segment returns the bytes through
/// that segment, and the next `receive` returns `Lost`. When `latched` is false, the first `receive` consumes the
/// whole payload.
#[test]
fn a_fill_behind_a_latched_loss_takes_the_bytes_through_the_latched_segment_alone() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "control"), (true, "witness")] {
        let (first, second, segments, accepted) = intake(latched);
        let len = 2 * BUFFER as usize + 1000;
        rows.check(
            row("6 receive (first, second, accepted writes)", kind),
            (first, second, accepted),
            match latched {
                false => (Ok(len), Ok(0), 3),
                true => (Ok(segments), Err(ReceiveError::Lost), 1),
            },
        );
    }
    rows.hold();
}

fn restart_gate(latched: bool) -> (usize, bool, MetadataOutcome, State, bool) {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed());
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    if latched {
        registry.borrow_mut().gone_at_reach = Some(control.clone());
    }
    ticks(&mut volume, &control, 8);
    let registry = registry.borrow();
    (
        registry.admissions.len(),
        volume.is_lost(),
        volume.metadata_outcome(),
        volume.readiness(),
        registry.medium + medium(&control) > 0,
    )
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

fn publication(latched: bool) -> (Result<(), FillPublishError>, bool) {
    use super::super::portable::scripted::ScriptedClock;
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
    if latched {
        *armed.borrow_mut() = Some(dev.control.clone());
    }
    let published = (fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())).map(drop);
    let mut reader = storage.register().unwrap();
    let visible = lookup(&mut reader, &key(1), RETRIES).is_ok();
    (published, visible)
}

#[test]
fn a_gate_or_a_publication_behind_a_latched_loss_is_refused() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "control"), (true, "witness")] {
        rows.check(
            row(
                "7 gate (admissions, lost, outcome, readiness, medium)",
                kind,
            ),
            restart_gate(latched),
            match latched {
                false => (1, false, MetadataOutcome::Unformatted, State::Loading, true),
                true => (
                    0,
                    true,
                    MetadataOutcome::Bootstrapping,
                    State::Withheld,
                    false,
                ),
            },
        );
        rows.check(
            row("8 publish (answer, visible)", kind),
            publication(latched),
            match latched {
                false => (Ok(()), true),
                true => (Err(FillPublishError::Closed), false),
            },
        );
    }
    rows.hold();
}
