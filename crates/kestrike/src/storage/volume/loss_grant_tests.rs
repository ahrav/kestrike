//! Each bring-up grant checks the driver's latched device loss: window renewal by a Report or a naming read,
//! start and completion of replay, format, medium admission at the gate, further fill intake, and fill
//! publication.

use std::cell::{Cell, RefCell};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use super::super::FillPublishError;
use super::super::ReceiveError;
use super::super::device::sim::{SimControl, Unwind};
use super::super::device::{RefusalReason, SubmitRefusal};
use super::super::lookup::LookupError;
use super::super::lookup_tests::lookup;
use super::super::owner::Storage;
use super::super::portable::{ClockScale, PhysicalClock, Reading};
use super::super::probe;
use super::super::publish_tests::{RETRIES, TRIES, budget, key};
use super::super::readiness::{Event, ReadinessError, State};
use super::super::recovery::MetadataOutcome;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::writes as accepted_writes;
use super::super::volume_fixture::{BUFFER, Device, ample_io, device_with, fixture_format};
use super::bootstrap_tests::{arena as plain_arena, attach, attach_with, run, writes};
use super::fence::{GateRefusal, gated};
use super::gate_fixture::{
    Latching, OwnerClock, Registry, Reserving, Strategy, ZeroClock, arena as reserving_arena,
    attach_reserving, bounds_with, foreign, limits, own, storage as reserving_storage, ticks,
};
use super::metadata::Phase;
use super::volume_tests::{TestVolume, storage as plain_storage};
use super::{Basis, Fenced, ServingAuthority};
use crate::failover::evidence::{NotSole, Pair};
use crate::failover::serving::{self, Machine, Outcome};

/// The serving window of a record-basis tenure.
const WINDOW: u64 = 1_000;
const REPORTED: u64 = 200;
const CERTIFIED: u64 = REPORTED + 1;
const DEADLINE_READING: usize = 2;
const NAMING_READING: usize = 1;
const ADMISSION_READING: usize = 1;
const PAYLOAD: usize = 2 * BUFFER as usize + 1000;

/// The readiness step a replay row grants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Begin,
    Complete,
}

type Window = (Option<u64>, Option<u64>, Option<u64>);

/// `Err` holds the text of a caught `&'static str` payload, or `None` for any other payload.
type Ended = Result<(), Option<&'static str>>;

/// `caught` returns `QUERY_UNWOUND` when the registry triggers the scripted loss-query unwind.
const QUERY_UNWOUND: Ended = Err(Some("the loss query unwinds"));
/// `caught` returns `DRIVER_UNWOUND` when the simulated device triggers a scripted unwind.
const DRIVER_UNWOUND: Ended = Err(Some("the driver unwound"));

fn caught<T>(call: impl FnOnce() -> T) -> Ended {
    catch_unwind(AssertUnwindSafe(call))
        .map(drop)
        .map_err(|payload| payload.downcast_ref::<&str>().copied())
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

fn exact(now: &Rc<Cell<u64>>) -> Box<OwnerClock> {
    Box::new(OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(now),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Renewal {
    window: Window,
    latched: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportLatch {
    Clear,
    Pick,
    Deadline,
}

/// A zero completion budget keeps the periodic Report submitted at `REPORTED` pending, so the caller can arm its
/// latch before completion.
fn periodic_report_pending(
    volume: &mut super::Volume<'_, '_, TestPlatform, Reserving>,
    control: &SimControl,
    registry: &RefCell<Registry>,
    now: &Cell<u64>,
) {
    ticks(volume, control, 16);
    assert!(
        volume.authority.report.is_none() && volume.serving_window().0 == Some(10),
        "premise: the gate's Report renewed the window and no Report is outstanding"
    );
    registry.borrow_mut().budget = Some(0);
    now.set(REPORTED);
    for _ in 0..8 {
        if volume.authority.report.is_some() {
            break;
        }
        ticks(volume, control, 1);
    }
    assert!(
        volume.authority.report.is_some(),
        "premise: a periodic Report within eight ticks"
    );
    now.set(CERTIFIED);
}

fn report_renewal(latch: ReportLatch) -> Renewal {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    let now = Rc::new(Cell::new(10));
    let (armed, readings) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    volume.set_serving_clock(Box::new(Latching {
        inner: exact(&now),
        control: control.clone(),
        armed: Rc::clone(&armed),
        readings: Rc::clone(&readings),
    }));
    periodic_report_pending(&mut volume, &control, &registry, &now);
    match latch {
        ReportLatch::Clear => {}
        ReportLatch::Pick => registry.borrow_mut().gone_at_pick = Some((control.clone(), false)),
        ReportLatch::Deadline => armed.set(Some((0, DEADLINE_READING))),
    }
    registry.borrow_mut().budget = None;
    ticks(&mut volume, &control, 1);
    assert!(
        volume.authority.report.is_none(),
        "premise: {latch:?}: the first tick after the release delivers the Report"
    );
    assert!(
        matches!(volume.authority.polled, Some((at, Ok(_))) if at == REPORTED)
            && registry.borrow().gone_at_pick.is_none(),
        "premise: {latch:?}: the volume judged the periodic Report the latched tick delivered"
    );
    assert!(
        latch != ReportLatch::Deadline || readings.get() == DEADLINE_READING,
        "premise: the delivering tick read the serving clock {} times",
        readings.get()
    );
    Renewal {
        window: volume.serving_window(),
        latched: volume.lost,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UnwoundReport {
    ended: Ended,
    window: Window,
    machine: serving::State,
    withdrawal: Option<serving::Cause>,
    flip: bool,
    reads_lost: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportKind {
    Renewing,
    Failed,
    ForeignHolder,
    Unheld,
}

/// When `unwinds` is set, the periodic Report terminal's loss query unwinds. The poll behind the delivering pick asks
/// the driver first and finds no loss, so the terminal's query is the tick's second.
fn unwound_report(kind: ReportKind, unwinds: bool) -> UnwoundReport {
    use crate::failover::evidence::Registrant;
    use crate::storage::device::DeviceStatus;
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    let now = Rc::new(Cell::new(10));
    volume.set_serving_clock(exact(&now));
    periodic_report_pending(&mut volume, &control, &registry, &now);
    {
        let mut registry = registry.borrow_mut();
        match kind {
            ReportKind::Renewing => {}
            ReportKind::Failed => registry.report_status = Some(DeviceStatus::Nvme(0x6 << 1)),
            ReportKind::ForeignHolder => {
                registry.entries.push(Registrant {
                    cntlid: 20,
                    holder: true,
                    pair: foreign(),
                });
                for entry in &mut registry.entries {
                    entry.holder = entry.pair == foreign();
                }
            }
            ReportKind::Unheld => {
                for entry in &mut registry.entries {
                    entry.holder = false;
                }
            }
        }
        registry.budget = None;
        if unwinds {
            registry.lost_unwinds_at = Some(registry.lost_queries + 2);
        }
    }
    let ended = caught(|| ticks(&mut volume, &control, 1));
    let judged = (volume.authority.polled).map(|(at, read)| (at, read.map(drop)));
    let read = match kind {
        ReportKind::Failed => Err(NotSole::Unreadable),
        ReportKind::Renewing | ReportKind::ForeignHolder | ReportKind::Unheld => Ok(()),
    };
    assert_eq!(
        judged,
        Some((REPORTED, read)),
        "premise: {kind:?}, unwinds {unwinds}: the volume judged the periodic Report as its kind reads"
    );
    assert!(
        volume.authority.report.is_none() && registry.borrow().lost_unwinds_at.is_none(),
        "premise: {kind:?}, unwinds {unwinds}: the tick consumed the Report and any scripted unwind"
    );
    assert!(
        !volume.table.recorded_loss(),
        "premise: {kind:?}, unwinds {unwinds}: the tick's poll recorded no loss"
    );
    let report = volume.authority_report();
    UnwoundReport {
        ended,
        window: volume.serving_window(),
        machine: volume.authority.machine.state(),
        withdrawal: report.withdrawal,
        flip: report.flip.is_some(),
        reads_lost: volume.is_lost(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NamingLatch {
    Clear,
    Gone,
    Adoption,
    Unwound,
    Serving,
    ServingGone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NamingSeen {
    outcome: Outcome,
    window: Window,
    readiness: State,
    latched: bool,
}

fn naming_of<P: super::super::Platform, D: super::super::device::Disk>(
    volume: &super::Volume<'_, '_, P, D>,
    sent_at: u64,
) -> crate::storage::store::Naming {
    use crate::storage::store_tests::{client, naming_store};
    let session = volume.tenure();
    let store = naming_store(session);
    let read =
        client(&store).read_sent(crate::storage::store::Key::Shard(session.shard()), sent_at);
    read.expect("premise: an acknowledged read")
        .naming(session)
        .expect("premise: the record names the tenure")
}

const CLOCK_UNWOUND: &str = "the serving clock unwound";

struct UnwindsOnce {
    inner: Box<OwnerClock>,
    unwind: Rc<Cell<bool>>,
}

impl super::super::ServingClock for UnwindsOnce {
    fn now_us(&self) -> Option<u64> {
        if self.unwind.replace(false) {
            std::panic::resume_unwind(Box::new(CLOCK_UNWOUND));
        }
        self.inner.now_us()
    }
}

fn naming_renewal(latch: NamingLatch) -> NamingSeen {
    let _gated = gated();
    let (arena, storage) = (plain_arena(), plain_storage(2));
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own(), crate::failover::records::Reach::Instance);
    let now = Rc::new(Cell::new(0));
    let (armed, readings) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(0)));
    let unwind = Rc::new(Cell::new(false));
    let clock = Box::new(Latching {
        inner: Box::new(UnwindsOnce {
            inner: exact(&now),
            unwind: Rc::clone(&unwind),
        }),
        control: control.clone(),
        armed: Rc::clone(&armed),
        readings: Rc::clone(&readings),
    });
    let session = crate::storage::next_session();
    let bounds = bounds_with(limits(), WINDOW, 0);
    let machine = Machine::issued(bounds, &session, own());
    let authority = ServingAuthority::new(bounds, machine, clock, session);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.window_basis(),
        Some(Basis::Record),
        "premise: the gate passed on the driver's statement"
    );
    now.set(10);
    let mut naming = naming_of(&volume, 10);
    if matches!(latch, NamingLatch::Serving | NamingLatch::ServingGone) {
        let opened = volume.authority_renewal(naming);
        assert!(
            matches!(opened, Outcome::Moved { .. }),
            "premise: the first naming read opened the window: {opened:?}"
        );
        assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
        volume
            .format_from(fixture_format)
            .expect("premise: formats");
        assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
        let live = volume.begin_replay(storage.feed_contract(), 0);
        assert!(
            live == Ok(State::Live) && volume.authority.machine.state() == serving::State::Serving,
            "premise: replay brought the volume live and the tenure serving: {live:?}"
        );
        now.set(20);
        naming = naming_of(&volume, 20);
    }
    match latch {
        NamingLatch::Clear | NamingLatch::Serving => {}
        NamingLatch::Gone | NamingLatch::ServingGone => control.set_gone(),
        NamingLatch::Adoption => armed.set(Some((0, NAMING_READING))),
        NamingLatch::Unwound => {
            unwind.set(true);
            let ended = caught(|| ticks(&mut volume, &control, 1));
            assert!(
                ended == Err(Some(CLOCK_UNWOUND)) && !volume.table.recorded_loss(),
                "premise: the tick unwound at its serving-clock sample and the table recorded no loss: {ended:?}"
            );
        }
    }
    let outcome = volume.authority_renewal(naming);
    assert!(
        latch != NamingLatch::Adoption || readings.get() == NAMING_READING,
        "premise: the renewal's deadline sample took the latch"
    );
    NamingSeen {
        outcome,
        window: volume.serving_window(),
        readiness: volume.readiness(),
        latched: volume.lost,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct PreBoundary {
    outcome: Outcome,
    withhold_kept: bool,
    readiness: State,
    latched: bool,
}

fn pre_boundary_renewal(latched: bool) -> PreBoundary {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    assert_eq!(
        volume.authority.machine.state(),
        serving::State::PreBoundary,
        "premise: the attach has not crossed"
    );
    if latched {
        registry.borrow_mut().gone_at_reach = Some(control);
    }
    let withhold = volume.withhold();
    let outcome = volume.authority_renewal(naming_of(&volume, 0));
    let readiness = volume.readiness();
    assert!(
        registry.borrow().gone_at_reach.is_none(),
        "premise: the renewal's reach query took the latch"
    );
    PreBoundary {
        outcome,
        withhold_kept: volume.withhold() == withhold,
        readiness,
        latched: volume.lost,
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Replayed {
    answer: Result<State, ReadinessError>,
    asked: Vec<State>,
    readiness: State,
    latched: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Formatted {
    answer: Result<(), MetadataOutcome>,
    drew: bool,
    reset_staged: bool,
    readiness: State,
    writes: Vec<u64>,
    latched: bool,
}

/// Bootstrap reaches `Unformatted` on fresh media.
fn unformatted<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a super::super::BufferArena<TestPlatform>,
) -> (TestVolume<'s, 'a>, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = attach(storage, arena, disk);
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Unformatted);
    (volume, control)
}

/// `Step::Begin` starts at `Loaded`; `Step::Complete` starts at `Replaying` so `complete_replay` has an active replay
/// to finish.
fn replaying<'s, 'a>(
    storage: &'s Storage<TestPlatform>,
    arena: &'a super::super::BufferArena<TestPlatform>,
    step: Step,
) -> (TestVolume<'s, 'a>, SimControl) {
    let (mut volume, control) = unformatted(storage, arena);
    volume
        .format_from(fixture_format)
        .expect("premise: formats");
    assert_eq!(run(&mut volume, &control), MetadataOutcome::Open);
    assert_eq!(volume.readiness(), State::Loaded, "premise: loaded");
    match step {
        Step::Begin => {}
        Step::Complete => {
            let began = (volume.storage.readiness).apply(Event::BeginReplay {
                matches: true,
                rows: 1,
            });
            assert_eq!(began, Ok(State::Replaying), "premise: replaying");
        }
    }
    (volume, control)
}

fn replay(
    volume: &mut TestVolume<'_, '_>,
    storage: &Storage<TestPlatform>,
    step: Step,
) -> Result<State, ReadinessError> {
    match step {
        Step::Begin => volume.begin_replay(storage.feed_contract(), 0),
        Step::Complete => volume.complete_replay(),
    }
}

fn format(volume: &mut TestVolume<'_, '_>, control: &SimControl) -> Formatted {
    let before = writes(control).len();
    let drew = Cell::new(false);
    let answer = volume.format_from(|drawn| {
        drew.set(true);
        fixture_format(drawn)
    });
    let reset_staged = matches!(volume.metadata.phase, Phase::Reset { .. });
    let (readiness, latched) = (volume.readiness(), volume.lost);
    ticks(volume, control, 8);
    Formatted {
        answer,
        drew: drew.get(),
        reset_staged,
        readiness,
        writes: writes(control)[before..].to_vec(),
        latched,
    }
}

fn cold_replay(step: Step, latched: bool) -> Replayed {
    let (arena, storage) = (plain_arena(), Rc::new(plain_storage(2)));
    let (mut volume, control) = replaying(&storage, &arena, step);
    if latched {
        control.set_gone();
    }
    let asked = Rc::new(RefCell::new(Vec::new()));
    let (word, read) = (Rc::clone(&storage), Rc::clone(&asked));
    control.at_loss_query(Some(Rc::new(move || {
        read.borrow_mut().push(word.readiness.state());
    })));
    let answer = replay(&mut volume, &storage, step);
    control.at_loss_query(None);
    Replayed {
        answer,
        asked: asked.take(),
        readiness: volume.readiness(),
        latched: volume.lost,
    }
}

/// A replay step behind the end of the serving authority, a close that names no cause among them, withholds the
/// attempt and grants no `Live`. The same step under a standing authority reaches `Live`.
#[test]
fn a_replay_step_behind_an_ended_authority_withholds_the_attempt() {
    let ends = [
        None,
        Some(serving::Event::Close),
        Some(serving::Event::Withdraw(serving::Cause::Planned)),
    ];
    for (end, step) in ends
        .into_iter()
        .flat_map(|end| [(end, Step::Begin), (end, Step::Complete)])
    {
        let (arena, storage) = (plain_arena(), plain_storage(2));
        let (mut volume, _control) = replaying(&storage, &arena, step);
        let before = volume.readiness();
        if let Some(end) = end {
            volume.authority_event(end);
        }
        assert_eq!(
            volume.readiness(),
            before,
            "{end:?}, {step:?}: premise: the end itself leaves the readiness word to its caller"
        );
        let answer = replay(&mut volume, &storage, step);
        let expected = match end {
            None => (Ok(State::Live), State::Live),
            Some(_) => (Err(ReadinessError::Ended(State::Withheld)), State::Withheld),
        };
        assert_eq!((answer, volume.readiness()), expected, "{end:?}, {step:?}");
    }
}

fn cold_format(latched: bool) -> Formatted {
    let (arena, storage) = (plain_arena(), plain_storage(2));
    let (mut volume, control) = unformatted(&storage, &arena);
    if latched {
        control.set_gone();
    }
    format(&mut volume, &control)
}

#[derive(Debug, PartialEq, Eq)]
struct Unwound<T> {
    ended: Ended,
    readiness: State,
    again: T,
    latched: bool,
}

fn unwound<'s, 'a, T>(
    volume: &mut TestVolume<'s, 'a>,
    control: &SimControl,
    mut grant: impl FnMut(&mut TestVolume<'s, 'a>) -> T,
) -> Unwound<T> {
    control.unwind_next(Some(Unwind::LossQuery));
    let ended = caught(|| grant(volume));
    control.unwind_next(None);
    let readiness = volume.readiness();
    let again = grant(volume);
    Unwound {
        ended,
        readiness,
        again,
        latched: volume.lost,
    }
}

fn unwound_replay(step: Step) -> Unwound<Result<State, ReadinessError>> {
    let (arena, storage) = (plain_arena(), plain_storage(2));
    let (mut volume, control) = replaying(&storage, &arena, step);
    unwound(&mut volume, &control, |volume| {
        replay(volume, &storage, step)
    })
}

fn unwound_format() -> Unwound<Formatted> {
    let (arena, storage) = (plain_arena(), plain_storage(2));
    let (mut volume, control) = unformatted(&storage, &arena);
    unwound(&mut volume, &control, |volume| format(volume, &control))
}

/// After the driver latches a loss, a Report's terminal ends the window at the latest sample, a naming read leaves
/// the window in its initial empty state, both replay steps return `Ended(Withheld)`, and format returns
/// `Unformatted`.
#[test]
fn a_window_or_readiness_grant_behind_a_latched_loss_is_refused() {
    let mut rows = Rows::default();
    let foreign_holder =
        serving::ReportTrigger::new(crate::failover::evidence::NotSole::ForeignHolder)
            .map(serving::Cause::Report);
    for (latched, kind) in [(false, "healthy control"), (true, "witness")] {
        let ended = Renewal {
            window: (Some(10), Some(CERTIFIED), Some(CERTIFIED)),
            latched: true,
        };
        match latched {
            false => rows.check(
                row("1 Report renewal", kind),
                report_renewal(ReportLatch::Clear),
                Renewal {
                    window: (Some(REPORTED), Some(u64::MAX), None),
                    latched: false,
                },
            ),
            true => {
                for (site, latch) in [
                    ("1 Report renewal, latched at the pick", ReportLatch::Pick),
                    (
                        "1 Report renewal, latched at the deadline sample",
                        ReportLatch::Deadline,
                    ),
                ] {
                    rows.check(row(site, kind), report_renewal(latch), ended);
                }
            }
        }
        let renewed = (Some(REPORTED), Some(u64::MAX), None);
        let withdrawn = serving::State::Withdrawn;
        for (site, report, window, machine, withdrawal, flip) in [
            (
                "1 Report renewal through the unwind fixture",
                ReportKind::Renewing,
                if latched { ended.window } else { renewed },
                serving::State::Recovering,
                None,
                false,
            ),
            (
                "1 Report whose command fails",
                ReportKind::Failed,
                ended.window,
                serving::State::Recovering,
                None,
                false,
            ),
            (
                "1 Report that names a foreign holder",
                ReportKind::ForeignHolder,
                (None, None, None),
                withdrawn,
                foreign_holder,
                true,
            ),
            (
                "1 Report that shows the reservation unheld",
                ReportKind::Unheld,
                (None, None, None),
                withdrawn,
                Some(serving::Cause::Unheld),
                false,
            ),
        ] {
            let site = match latched {
                false => site.to_owned(),
                true => format!("{site}, its loss query unwinding"),
            };
            rows.check(
                row(&site, kind),
                unwound_report(report, latched),
                UnwoundReport {
                    ended: if latched { QUERY_UNWOUND } else { Ok(()) },
                    window,
                    machine,
                    withdrawal,
                    flip,
                    reads_lost: latched,
                },
            );
        }
        let refused = NamingSeen {
            outcome: Outcome::Rejected(serving::Rejection::Unsupported {
                state: serving::State::Recovering,
            }),
            window: (None, None, None),
            readiness: State::Withheld,
            latched: true,
        };
        match latched {
            false => rows.check(
                row("2 naming renewal", kind),
                naming_renewal(NamingLatch::Clear),
                NamingSeen {
                    outcome: Outcome::Moved {
                        to: serving::State::Recovering,
                        effect: serving::Effect::Renew { until: 10 + WINDOW },
                    },
                    window: (Some(10), Some(10 + WINDOW), None),
                    readiness: State::Loading,
                    latched: false,
                },
            ),
            true => {
                for (site, latch) in [
                    (
                        "2 naming renewal, latched ahead of the call",
                        NamingLatch::Gone,
                    ),
                    (
                        "2 naming renewal, latched at the deadline sample",
                        NamingLatch::Adoption,
                    ),
                    (
                        "2 naming renewal behind a tick that unwound",
                        NamingLatch::Unwound,
                    ),
                ] {
                    rows.check(row(site, kind), naming_renewal(latch), refused);
                }
            }
        }
        rows.check(
            row("2 naming renewal of a serving tenure's open window", kind),
            naming_renewal(match latched {
                false => NamingLatch::Serving,
                true => NamingLatch::ServingGone,
            }),
            match latched {
                false => NamingSeen {
                    outcome: Outcome::Moved {
                        to: serving::State::Serving,
                        effect: serving::Effect::Renew { until: 20 + WINDOW },
                    },
                    window: (Some(20), Some(20 + WINDOW), None),
                    readiness: State::Live,
                    latched: false,
                },
                true => NamingSeen {
                    outcome: Outcome::Rejected(serving::Rejection::Unsupported {
                        state: serving::State::Serving,
                    }),
                    window: (Some(10), Some(10 + WINDOW), None),
                    readiness: State::Withheld,
                    latched: true,
                },
            },
        );
        rows.check(
            row("2 naming renewal before the crossing", kind),
            pre_boundary_renewal(latched),
            PreBoundary {
                outcome: match latched {
                    false => Outcome::Stayed(serving::Reason::Availability),
                    true => Outcome::Rejected(serving::Rejection::Unsupported {
                        state: serving::State::PreBoundary,
                    }),
                },
                withhold_kept: latched,
                readiness: match latched {
                    false => State::Detached,
                    true => State::Withheld,
                },
                latched,
            },
        );
        for (site, step) in [
            ("3 begin_replay", Step::Begin),
            ("4 complete_replay", Step::Complete),
        ] {
            let asked = match step {
                Step::Begin => vec![State::Loaded],
                Step::Complete => vec![State::Replaying],
            };
            let expected = match latched {
                false => Replayed {
                    answer: Ok(State::Live),
                    asked,
                    readiness: State::Live,
                    latched,
                },
                true => Replayed {
                    answer: Err(ReadinessError::Ended(State::Withheld)),
                    asked,
                    readiness: State::Withheld,
                    latched,
                },
            };
            rows.check(row(site, kind), cold_replay(step, latched), expected);
        }
        let refused_format = || Formatted {
            answer: Err(MetadataOutcome::Unformatted),
            drew: false,
            reset_staged: false,
            readiness: State::Withheld,
            writes: Vec::new(),
            latched: true,
        };
        rows.check(
            row("5 format", kind),
            cold_format(latched),
            match latched {
                false => Formatted {
                    answer: Ok(()),
                    drew: true,
                    reset_staged: true,
                    readiness: State::Loading,
                    writes: vec![0, 4096],
                    latched: false,
                },
                true => refused_format(),
            },
        );
        if latched {
            for (site, step) in [
                ("3 begin_replay whose loss query unwinds", Step::Begin),
                ("4 complete_replay whose loss query unwinds", Step::Complete),
            ] {
                rows.check(
                    row(site, kind),
                    unwound_replay(step),
                    Unwound {
                        ended: DRIVER_UNWOUND,
                        readiness: State::Withheld,
                        again: Err(ReadinessError::Ended(State::Withheld)),
                        latched: true,
                    },
                );
            }
            rows.check(
                row("5 format whose loss query unwinds", kind),
                unwound_format(),
                Unwound {
                    ended: DRIVER_UNWOUND,
                    readiness: State::Withheld,
                    again: refused_format(),
                    latched: true,
                },
            );
        }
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

#[derive(Debug, PartialEq, Eq)]
struct Boundary {
    retry: Result<usize, ReceiveError>,
    accepted: usize,
    received: u64,
    released: Result<bool, ReceiveError>,
}

fn extent_boundary(latched: bool) -> (Boundary, usize) {
    use super::super::geometry::EXTENT_PAYLOAD;
    use super::super::sequence_write_tests::{payload, reserve, storage as sequence_storage};
    let storage = sequence_storage();
    let buffers = super::super::volume_fixture::arena_with(4, 4);
    let mut dev = Device::new(&storage, &buffers);
    let payload = payload(2, 9);
    let mut fill = reserve(&storage, &key(3), &payload);
    let end = EXTENT_PAYLOAD as usize;
    super::super::writable_tests::receive_plain(&mut dev, &mut fill, &payload[..end - 1]);
    assert_eq!(
        fill.received() as usize,
        end - 1,
        "premise: the first extent holds all but its last byte"
    );
    super::super::volume_fixture::settle(&mut dev.volume, &dev.control);
    let mut one = super::super::WorkBudget::with_io(0, 1, usize::MAX);
    let last = fill.receive(&mut dev.volume, &payload[end - 1..end], &mut one);
    assert!(
        last == Ok(1) && fill.submit_refused() && fill.received() == end as u64,
        "premise: the first extent's header is staged behind its budget: {last:?}"
    );
    if latched {
        dev.control.latch_gone_at_accept();
    }
    let before = accepted_writes(&dev.control);
    let retry = storage
        .with_pool_gate_held(|| fill.receive(&mut dev.volume, &payload[end..], &mut ample_io()));
    let accepted = accepted_writes(&dev.control) - before;
    let received = fill.received();
    let released = (fill.receive(&mut dev.volume, &payload[end..], &mut ample_io())).map(|n| n > 0);
    let seen = Boundary {
        retry,
        accepted,
        received,
        released,
    };
    (seen, end)
}

/// When accepting a segment write latches the loss, `receive` consumes payload through the end of that segment,
/// and a `receive` whose retried segment latches it returns `Lost`.
#[test]
fn a_fill_behind_a_latched_loss_takes_the_bytes_through_the_latched_segment_alone() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "healthy control"), (true, "witness")] {
        let (seen, end) = extent_boundary(latched);
        let expected = Boundary {
            retry: match latched {
                false => Err(ReceiveError::TableFull),
                true => Err(ReceiveError::Lost),
            },
            accepted: if latched { 1 } else { 2 },
            received: end as u64,
            released: match latched {
                false => Ok(true),
                true => Err(ReceiveError::Lost),
            },
        };
        rows.check(
            row(
                "6 receive behind a retried header at the extent's end",
                kind,
            ),
            seen,
            expected,
        );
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
    machine: serving::State,
    basis: Option<Basis>,
    latched: bool,
    medium: bool,
    phase_ended: bool,
    storage_closed: bool,
}

fn gate_seen(volume: &super::Volume<'_, '_, TestPlatform, Reserving>, registry: &Registry) -> Gate {
    Gate {
        admissions: registry.admissions.len(),
        outcome: volume.metadata_outcome(),
        readiness: volume.readiness(),
        machine: volume.authority.machine.state(),
        basis: volume.window_basis(),
        latched: volume.lost,
        medium: registry.medium > 0,
        phase_ended: matches!(volume.metadata.phase, Phase::Ended),
        storage_closed: volume.storage.is_closed(),
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Gated {
    at_step: Gate,
    settled: Gate,
}

fn gated_by(
    volume: &mut super::Volume<'_, '_, TestPlatform, Reserving>,
    control: &SimControl,
    registry: &RefCell<Registry>,
    decided: impl Fn(&super::Volume<'_, '_, TestPlatform, Reserving>) -> bool,
) -> Gated {
    for _ in 0..8 {
        ticks(volume, control, 1);
        if decided(volume) {
            break;
        }
    }
    assert!(
        decided(volume) && registry.borrow().gone_at_reach.is_none(),
        "premise: a gate step within eight ticks, whose reach query took the latch"
    );
    let at_step = gate_seen(volume, &registry.borrow());
    ticks(volume, control, 8);
    Gated {
        at_step,
        settled: gate_seen(volume, &registry.borrow()),
    }
}

/// The gate step consumes `pending_fence`; when `latched` is true, its reach query consumes `gone_at_reach`.
fn restart_gate(pending: Pair, latched: bool) -> Gated {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed_for(pending));
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    if latched {
        registry.borrow_mut().gone_at_reach = Some(control.clone());
    }
    gated_by(&mut volume, &control, &registry, |volume| {
        volume.authority.pending_fence.is_none()
    })
}

/// When `latched` is true, the reach query for the gate's `Report` verdict consumes `gone_at_reach`.
fn judged_gate(latched: bool) -> Gated {
    let (arena, storage) = (reserving_arena(), reserving_storage());
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, ServingAuthority::fixture());
    for _ in 0..16 {
        if registry.borrow().reports() > 0 {
            break;
        }
        ticks(&mut volume, &control, 1);
    }
    assert!(
        registry.borrow().reports() > 0
            && volume.authority.machine.state() == serving::State::PreBoundary,
        "premise: the gate submitted its Report before the crossing"
    );
    if latched {
        registry.borrow_mut().gone_at_reach = Some(control.clone());
    }
    gated_by(&mut volume, &control, &registry, |volume| {
        volume.authority.report.is_none()
    })
}

struct GoneAtPhysicalRead {
    inner: Box<dyn PhysicalClock>,
    armed: Rc<RefCell<Option<SimControl>>>,
}

impl super::super::portable::clock_seal::Sealed for GoneAtPhysicalRead {}

impl PhysicalClock for GoneAtPhysicalRead {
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
/// `Bind` latches it behind the record's bind, and `Admission` at the serving-clock reading of the bracket's
/// admission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Latch {
    Clear,
    Clock,
    Bind,
    Admission,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Published {
    published: Result<(), FillPublishError>,
    readiness: State,
    lookup: Result<(), LookupError>,
    admissions: Admissions,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Admissions {
    inside: usize,
    outside: usize,
}

const INHIBITED_ONCE: Admissions = Admissions {
    inside: 1,
    outside: 0,
};

struct Placed {
    inner: Box<dyn super::super::ServingClock>,
    seen: Rc<Cell<Admissions>>,
}

impl super::super::ServingClock for Placed {
    fn now_us(&self) -> Option<u64> {
        let (mut seen, log) = (self.seen.get(), probe::events());
        let inhibited = (log.events.iter())
            .any(|event| matches!(event, probe::Event::Inhibit { sequence } if sequence % 2 == 1));
        let sampled = matches!(log.events.last(), Some(probe::Event::Sampled { .. }));
        match inhibited && sampled && !log.overflowed {
            true => seen.inside += 1,
            false => seen.outside += 1,
        }
        self.seen.set(seen);
        self.inner.now_us()
    }

    fn clear_suspend(&mut self) {
        self.inner.clear_suspend();
    }
}

fn publication(latch: Latch) -> Published {
    use super::super::portable::scripted::ScriptedClock;
    use super::super::publication::AFTER_BIND;
    use super::super::publication_tests::{DEADLINE, filled, ready_with};
    let storage: Storage<TestPlatform> = ready_with(2, 16, 8);
    let buffers = super::super::volume_fixture::arena_with(4, 5);
    let armed = Rc::new(RefCell::new(None));
    let clock = GoneAtPhysicalRead {
        inner: ScriptedClock::trusted(),
        armed: Rc::clone(&armed),
    };
    let mut dev = Device::clocked(&storage, &buffers, Box::new(clock));
    let fill = filled(&storage, &mut dev, &key(1), &[1; 20]);
    let serving = Rc::new(Cell::new(None));
    let admissions = Rc::new(Cell::new(Admissions::default()));
    let inner = std::mem::replace(&mut dev.volume.authority.clock, Box::new(ZeroClock));
    dev.volume.set_serving_clock(Box::new(Latching {
        inner: Box::new(Placed {
            inner,
            seen: Rc::clone(&admissions),
        }),
        control: dev.control.clone(),
        armed: Rc::clone(&serving),
        readings: Rc::default(),
    }));
    match latch {
        Latch::Clear => {}
        Latch::Clock => *armed.borrow_mut() = Some(dev.control.clone()),
        Latch::Bind => {
            let control = dev.control.clone();
            AFTER_BIND.with(|hook| *hook.borrow_mut() = Some(Box::new(move || control.set_gone())));
        }
        Latch::Admission => serving.set(Some((0, ADMISSION_READING))),
    }
    probe::arm();
    let published = (fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget())).map(drop);
    let admissions = admissions.get();
    probe::disarm();
    let readiness = dev.volume.readiness();
    assert!(
        armed.borrow().is_none() && AFTER_BIND.with(|hook| hook.borrow().is_none()),
        "premise: {latch:?}: the publication took its latch"
    );
    let mut reader = storage.register().expect("premise: a reader registers");
    let lookup = lookup(&mut reader, &key(1), RETRIES).map(drop);
    Published {
        published,
        readiness,
        lookup,
        admissions,
    }
}

#[test]
fn a_gate_or_a_publication_behind_a_latched_loss_is_refused() {
    let mut rows = Rows::default();
    for (latched, kind) in [(false, "healthy control"), (true, "witness")] {
        let bootstrapping = |machine, readiness, admissions| Gate {
            admissions,
            outcome: MetadataOutcome::Bootstrapping,
            readiness,
            machine,
            basis: (admissions > 0).then_some(Basis::Report),
            latched,
            medium: admissions > 0,
            phase_ended: admissions == 0,
            storage_closed: admissions == 0,
        };
        let refused_gate = || bootstrapping(serving::State::PreBoundary, State::Withheld, 0);
        let admitted = || bootstrapping(serving::State::Recovering, State::Loading, 1);
        let unformatted = |machine, readiness| Gate {
            outcome: MetadataOutcome::Unformatted,
            phase_ended: machine == serving::State::Withdrawn,
            storage_closed: machine == serving::State::Withdrawn,
            ..bootstrapping(machine, readiness, 1)
        };
        let stopped = || Gate {
            phase_ended: true,
            storage_closed: true,
            ..bootstrapping(serving::State::Withdrawn, State::Withheld, 1)
        };
        let not_holder = || Gate {
            outcome: MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            ..refused_gate()
        };
        for (site, seen, at_step, settled) in [
            (
                "7 gate",
                restart_gate(own(), latched),
                admitted(),
                stopped(),
            ),
            (
                "7 gate judged by its own Report",
                judged_gate(latched),
                admitted(),
                unformatted(serving::State::Recovering, State::Loading),
            ),
            (
                "7 gate whose pending value names another pair",
                restart_gate(foreign(), latched),
                not_holder(),
                not_holder(),
            ),
        ] {
            let expected = match latched {
                false => Gated { at_step, settled },
                true => Gated {
                    at_step: refused_gate(),
                    settled: refused_gate(),
                },
            };
            rows.check(row(site, kind), seen, expected);
        }
        if !latched {
            let published = Published {
                published: Ok(()),
                readiness: State::Live,
                lookup: Ok(()),
                admissions: INHIBITED_ONCE,
            };
            rows.check(row("8 publish", kind), publication(Latch::Clear), published);
            continue;
        }
        let refused_publication = Published {
            published: Err(FillPublishError::Closed),
            readiness: State::Withheld,
            lookup: Err(LookupError::Missing),
            admissions: INHIBITED_ONCE,
        };
        for (site, latch) in [
            ("8 publish, latched at the expiry's reading", Latch::Clock),
            ("8 publish, latched behind the bind", Latch::Bind),
            (
                "8 publish, latched at the admission's reading",
                Latch::Admission,
            ),
        ] {
            rows.check(row(site, kind), publication(latch), refused_publication);
        }
    }
    rows.hold();
}
