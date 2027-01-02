//! Serving windows over the volume's metadata prefix, fill custody and reuse gate.
//! Within its deadline, a pending periodic Report holds back the next one until its terminal applies.

use super::super::claim_exit_tests::{FREE, RETIRED, conserved_after_service, conserved_at};
use super::super::volume_fixture::{Device, arena_with};
use super::authority::{AuthorityRefusal, ServingClock};
use super::journal_tests::{poll, storage_with};
use crate::failover::serving::{Cause, Event, State};
use std::cell::Cell;
use std::rc::Rc;

/// A serving clock the test sets.
pub(super) struct Clock(pub(super) Rc<Cell<u64>>);
impl ServingClock for Clock {
    fn now_us(&self) -> Option<u64> {
        Some(self.0.get())
    }
}

/// Counts every serving-clock reading; time stays at zero.
struct Counted(Rc<Cell<u32>>);
impl ServingClock for Counted {
    fn now_us(&self) -> Option<u64> {
        self.0.set(self.0.get() + 1);
        Some(0)
    }
}

/// A reading fails the test: the code under it must decide without the clock.
struct PanicClock;
impl ServingClock for PanicClock {
    fn now_us(&self) -> Option<u64> {
        panic!("clock callback");
    }
}

fn clock(dev: &mut Device<'_, '_>) -> Rc<Cell<u64>> {
    let time = Rc::new(Cell::new(0));
    dev.volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
    time
}

fn expire(dev: &mut Device<'_, '_>) {
    dev.volume.authority_event(Event::Expire { now: 0 });
    assert_eq!(dev.volume.authority_report().state, State::Serving);
    assert_eq!(
        dev.volume.admit_authority(
            crate::failover::serving::Operation::Read,
            dev.volume.serving_token()
        ),
        Err(crate::failover::serving::Denial::WindowExpired)
    );
    assert!(
        !dev.volume.closed,
        "EXCLUSION-BEFORE-REUSE: expiry preserves the close waiver"
    );
}

/// A fill whose window expires before its writes complete fails, and its publication refuses as `Closed` with the
/// key still missing from the index.
#[test]
fn completing_fill_outside_the_window_refuses_publication_as_closed() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let _time = clock(&mut dev);
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
    fill.receive(
        &mut dev.volume,
        &[3; 20],
        &mut super::super::volume_fixture::ample_io(),
    )
    .unwrap();
    fill.receive(
        &mut dev.volume,
        &[],
        &mut super::super::volume_fixture::ample_io(),
    )
    .unwrap();
    assert!(fill.progress(&dev.volume).outstanding_commands > 0);
    expire(&mut dev);
    dev.control.tick(64);
    poll(&mut dev);
    assert!(fill.progress(&dev.volume).failed);
    assert_eq!(dev.volume.report().writes_done, 0);
    assert_eq!(dev.volume.report().writes_failed, 1);
    assert_eq!(
        dev.volume.report().write_errors,
        0,
        "the device wrote the command, and the volume ended it failed"
    );
    assert_eq!(
        fill.publish(
            &mut dev.volume,
            100,
            4,
            &mut super::super::volume_fixture::ample_io()
        )
        .err(),
        Some(crate::storage::FillPublishError::Closed)
    );
    assert!(matches!(
        storage
            .register()
            .unwrap()
            .lookup(&[3; 32], 4, &mut super::super::publish_tests::budget()),
        Err(crate::storage::LookupError::Missing)
    ));
    dev.volume.close();
}

/// `Lost` is judged before the serving authority. A ready fill whose serving
/// window expired refuses publication `Closed` on a live volume and `Lost`
/// once the volume is lost.
/// Each refusal retires the fill's slot with `ABANDONED`, the tables pass the
/// conservation judge, and one service pass frees the slot.
#[test]
fn a_lost_volume_outside_the_window_refuses_publication_as_lost() {
    use crate::storage::FillPublishError;
    for lost in [false, true] {
        let storage = storage_with(|_| {});
        let arena = arena_with(4, 5);
        let mut dev = Device::new(&storage, &arena);
        let _time = clock(&mut dev);
        let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
        dev.fill(&mut fill, &[3; 20]);
        assert!(fill.is_ready(&dev.volume));
        if lost {
            dev.lose();
        }
        assert_eq!(dev.volume.is_lost(), lost);
        expire(&mut dev);
        let slot = fill.id().slot_index();
        assert_eq!(
            fill.publish(
                &mut dev.volume,
                100,
                4,
                &mut super::super::volume_fixture::ample_io()
            )
            .err(),
            Some(if lost {
                FillPublishError::Lost
            } else {
                FillPublishError::Closed
            })
        );
        conserved_at(&storage, slot, RETIRED);
        conserved_after_service(&storage, slot, FREE);
    }
}

/// The authority report takes one serving-clock reading and judges its ages, its admission refusal and its
/// withhold at that reading. Under a clock whose first reading succeeds and whose later readings fail, the report
/// reads the first reading's ages with no refusal, as it reads under a steady clock at the same time; a report that
/// took another reading for an admission would refuse `WindowExpired` beside ages of the first.
#[test]
fn the_authority_report_judges_every_field_at_one_clock_reading() {
    /// The first reading is `at`; every later reading fails.
    struct Once(Cell<bool>, u64);
    impl ServingClock for Once {
        fn now_us(&self) -> Option<u64> {
            (!self.0.replace(true)).then_some(self.1)
        }
    }
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let time = clock(&mut dev);
    dev.volume.authority_event(Event::Refresh { at: 20 });
    time.set(50);
    let steady = dev.volume.authority_report();
    assert_eq!(
        (steady.refusal, steady.withheld, steady.freshness_age_us),
        (None, false, Some(30)),
        "the fixture's tenure serves at 50"
    );
    let count = Rc::new(Cell::new(0));
    dev.volume.authority.clock = Box::new(Counted(Rc::clone(&count)));
    dev.volume.authority_report();
    assert_eq!(count.get(), 1, "one reading per report");
    dev.volume.authority.clock = Box::new(Once(Cell::new(false), 50));
    assert_eq!(dev.volume.authority_report(), steady);
    assert_eq!(
        dev.volume.authority_report().refusal,
        Some(AuthorityRefusal::Admission(
            crate::failover::serving::Denial::WindowExpired
        )),
        "a failed reading refuses"
    );
    dev.volume.authority.clock = Box::new(Clock(Rc::new(Cell::new(0))));
    dev.volume.close();
}

/// The report reads one GET gate for its refusal and its withhold. While the availability withhold holds over an
/// open window, that gate refuses `Withheld` and the read gate admits: the report names the withhold and no
/// refusal.
#[test]
fn the_authority_report_of_a_withheld_tenure_names_no_refusal() {
    use crate::failover::serving::{Denial, Operation};
    use crate::failover::withhold::{M_US, W_US};
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let time = clock(&mut dev);
    let token = dev
        .volume
        .serving_token()
        .expect("the fixture holds a token");
    dev.volume.authority_event(Event::Refresh { at: 1 });
    dev.volume.authority_event(Event::ReadFailed { sent_at: 2 });
    dev.volume.authority_event(Event::Peer {
        read_at: Some(2 + M_US + 1),
    });
    time.set(1 + W_US + 1);
    let report = dev.volume.authority_report();
    assert_eq!(
        (
            report.state,
            report.refusal,
            report.withheld,
            dev.volume.admit_authority(Operation::Read, Some(token)),
            dev.volume.admit_authority(Operation::Get, Some(token)),
        ),
        (State::Serving, None, true, Ok(token), Err(Denial::Withheld)),
        "a withheld tenure admits a read, refuses a GET and reports the withhold alone"
    );
    dev.volume.close();
}

#[test]
fn authority_report_carries_the_freshness_age() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let time = clock(&mut dev);
    time.set(50);
    assert_eq!(dev.volume.authority_report().freshness_age_us, None);
    dev.volume.authority_event(Event::Refresh { at: 20 });
    assert_eq!(dev.volume.authority_report().freshness_age_us, Some(30));
    time.set(80);
    assert_eq!(dev.volume.authority_report().freshness_age_us, Some(60));
    dev.volume.close();
}

#[test]
fn the_authority_report_names_a_refusal_only_while_the_read_gate_refuses() {
    use super::gate_fixture::{arena, attach_reserving, bounds_with, limits, own, storage, ticks};
    use crate::failover::serving::{Denial, Machine, Operation, Readiness};
    const WINDOW: u64 = 1_000;
    let arena = arena();
    let storage = storage();
    let bounds = bounds_with(limits(), WINDOW, 0);
    let session = crate::storage::next_session();
    let time = Rc::new(Cell::new(10));
    let authority = super::ServingAuthority::new(
        bounds,
        Machine::issued(bounds, &session, own()),
        Box::new(Clock(Rc::clone(&time))),
        session,
    );
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    ticks(&mut volume, &control, 8);
    let end = 10 + WINDOW;
    assert_eq!(
        volume.authority.machine.window_end(),
        Some(end),
        "premise: the gate's Report, submitted at 10, opened the window that ends at {end}"
    );
    let token = volume.serving_token().expect("the fixture holds a token");
    volume
        .authority
        .machine
        .step(Event::Readiness(Readiness::ReadReady { token }));
    volume.authority_effects();
    let report = volume.authority_report();
    assert_eq!(
        (
            report.state,
            report.refusal,
            volume.admit_authority(Operation::Read, Some(token))
        ),
        (State::Serving, None, Ok(token)),
        "premise: the tenure serves reads and no cause is stored"
    );

    let period = volume.authority.bounds.report_period();
    let deadline = volume.authority.bounds.report_deadline();
    registry.borrow_mut().budget = Some(0);
    let submitted = 10 + period;
    time.set(submitted);
    ticks(&mut volume, &control, 1);
    assert_eq!(
        volume.authority.report.map(|(_, _, at)| at),
        Some(submitted),
        "premise: the periodic Report is out and its terminal withheld"
    );
    time.set(submitted + deadline + 1);
    ticks(&mut volume, &control, 1);
    assert_eq!(
        volume.authority.refusal,
        Some(AuthorityRefusal::ReportTimeout),
        "premise: the deadline pass stored the cause"
    );
    let report = volume.authority_report();
    assert_eq!(
        (
            report.state,
            report.refusal,
            volume.admit_authority(Operation::Read, Some(token))
        ),
        (State::Serving, None, Ok(token)),
        "past the Report's deadline the read gate admits inside the window and the report names no refusal"
    );
    time.set(end);
    ticks(&mut volume, &control, 1);
    let report = volume.authority_report();
    assert_eq!(
        (
            report.state,
            report.refusal,
            volume.admit_authority(Operation::Read, Some(token))
        ),
        (
            State::Serving,
            Some(AuthorityRefusal::ReportTimeout),
            Err(Denial::WindowExpired)
        ),
        "at the window's end the read gate refuses and the report names the stored cause"
    );

    registry.borrow_mut().budget = None;
    time.set(end + 1);
    let mut rounds = 0;
    while volume.authority.machine.window_start() <= Some(submitted) {
        ticks(&mut volume, &control, 1);
        rounds += 1;
        assert!(
            rounds < 8,
            "the next Report certifies and renews the window"
        );
    }
    assert_eq!(
        volume.authority.refusal,
        Some(AuthorityRefusal::ReportTimeout),
        "premise: the renewal keeps the stored cause"
    );
    let report = volume.authority_report();
    assert_eq!(
        (
            report.state,
            report.refusal,
            volume.admit_authority(Operation::Read, Some(token))
        ),
        (State::Serving, None, Ok(token)),
        "after the renewal the read gate admits and the report names no refusal"
    );
    volume.close();
}

#[test]
fn two_timed_out_reports_fill_the_reserve_and_a_late_terminal_frees_a_buffer_for_the_next_report() {
    use super::super::device::{Admission, PoolKind, Refusal};
    use super::authority::Unsent;
    use super::gate_fixture::{arena, attach_reserving, storage, ticks};
    use crate::failover::serving::{Denial, Operation, Readiness};
    let arena = arena();
    let storage = storage();
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    let time = Rc::new(Cell::new(10));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    ticks(&mut volume, &control, 8);
    let token = volume.serving_token().expect("the fixture holds a token");
    volume
        .authority
        .machine
        .step(Event::Readiness(Readiness::ReadReady { token }));
    volume.authority_effects();
    let period = volume.authority.bounds.report_period();
    let deadline = volume.authority.bounds.report_deadline();
    let stale = volume.report().stale;

    /// What the tenure and its table show at one sample.
    #[derive(Debug, Clone, Copy, PartialEq)]
    struct Shown {
        /// `AuthorityReport::state`, `AuthorityReport::refusal` and the read gate's answer.
        state: State,
        refusal: Option<AuthorityRefusal>,
        read: Result<crate::failover::serving::Token, Denial>,
        /// The submission reading of the Report the volume holds out.
        out: Option<u64>,
        /// Reservation commands the driver logged; the gate logs three.
        logged: usize,
        /// The table's timed-out Reports that wait for their late terminals, its attached reservation commands
        /// and its admission.
        detached: u32,
        attached: u32,
        admission: Admission,
        /// The reserve's quarantined buffers.
        quarantined: u32,
        /// Whether the volume is lost, and the late terminals it counted since the gate.
        lost: bool,
        late: u64,
    }
    let shown = |volume: &super::Volume<'_, '_, _, _>| {
        let report = volume.authority_report();
        let table = volume.table.report();
        Shown {
            state: report.state,
            refusal: report.refusal,
            read: volume.admit_authority(Operation::Read, Some(token)),
            out: volume.authority.report.map(|(_, _, at)| at),
            logged: registry.borrow().log.len(),
            detached: table.abandoned,
            attached: table.reservations,
            admission: table.admission,
            quarantined: arena.report(PoolKind::Reservation).quarantined,
            lost: volume.lost,
            late: volume.report().stale - stale,
        }
    };
    let serving = Shown {
        state: State::Serving,
        refusal: None,
        read: Ok(token),
        out: None,
        logged: 3,
        detached: 0,
        attached: 0,
        admission: Admission::Open,
        quarantined: 0,
        lost: false,
        late: 0,
    };
    assert_eq!(
        shown(&volume),
        serving,
        "premise: the tenure serves reads behind the gate's three commands"
    );

    registry.borrow_mut().budget = Some(0);
    let first = 10 + period;
    time.set(first);
    ticks(&mut volume, &control, 1);
    let out = Shown {
        out: Some(first),
        logged: 4,
        attached: 1,
        ..serving
    };
    assert_eq!(
        shown(&volume),
        out,
        "premise: the first periodic Report is out and its terminal withheld"
    );
    let timed = first + deadline + 1;
    time.set(timed);
    ticks(&mut volume, &control, 1);
    let one = Shown {
        out: Some(timed),
        logged: 5,
        detached: 1,
        attached: 1,
        quarantined: 1,
        ..serving
    };
    assert_eq!(
        shown(&volume),
        one,
        "the first Report timed out: the window and the state stand, the table keeps the Report's slot and its \
         quarantined buffer, and the second Report went out on the other buffer in that turn"
    );
    let full = timed + deadline + 1;
    time.set(full);
    ticks(&mut volume, &control, 1);
    let filled = Shown {
        logged: 5,
        detached: 2,
        quarantined: 2,
        ..serving
    };
    assert_eq!(
        shown(&volume),
        filled,
        "both Reports hold their slots and their buffers behind their timeouts"
    );
    for later in [full + 1, full + period, full + 2 * period + deadline] {
        time.set(later);
        ticks(&mut volume, &control, 1);
        assert_eq!(shown(&volume), filled, "{later}");
        assert!(volume.authority_report_due(), "{later}: a Report is due");
        assert_eq!(
            volume.submit_report(),
            Err(Unsent::Refused(Refusal::TableFull { abandoned: 2 })),
            "{later}: the table refuses the Report for its full reserve"
        );
        assert_eq!(
            shown(&volume),
            filled,
            "{later}: the refusal changed nothing"
        );
    }

    let third = full + 2 * period + deadline + 1;
    time.set(third);
    registry.borrow_mut().budget = Some(1);
    let stood = volume.authority.machine.window_start();
    ticks(&mut volume, &control, 1);
    let freed = Shown {
        out: Some(third),
        logged: 6,
        detached: 1,
        attached: 1,
        quarantined: 1,
        late: 1,
        ..serving
    };
    assert_eq!(
        shown(&volume),
        freed,
        "the first Report's late terminal freed its slot and buffer, and the next Report went out at once"
    );
    assert_eq!(
        volume.authority.machine.window_start(),
        stood,
        "the late terminal renewed nothing"
    );

    // The second Report's late terminal comes alone, inside the third Report's deadline: it meets the third Report
    // outstanding, ends its own custody and is no terminal of that Report.
    registry.borrow_mut().budget = Some(1);
    time.set(third + deadline / 2);
    ticks(&mut volume, &control, 1);
    let alone = Shown {
        detached: 0,
        quarantined: 0,
        late: 2,
        ..freed
    };
    assert_eq!(
        shown(&volume),
        alone,
        "the second Report's late terminal ended the last detached custody and left the third Report out, \
         with reads admitted"
    );
    assert_eq!(
        volume.authority.machine.window_start(),
        stood,
        "a late terminal beside an outstanding Report renewed nothing"
    );

    registry.borrow_mut().budget = None;
    ticks(&mut volume, &control, 1);
    assert_eq!(
        volume.authority.machine.window_start(),
        Some(third),
        "the third Report's own terminal, inside its deadline, renewed the window from its submission"
    );
    let renewed = Shown {
        logged: 6,
        late: 2,
        ..serving
    };
    assert_eq!(
        shown(&volume),
        renewed,
        "the read gate admits behind the third Report's terminal as it did through both timeouts"
    );
    volume.close();
}

#[test]
fn expiry_withholds_hits_reads_fills_and_replies_and_rtype_zero_withdraws() {
    use crate::failover::{
        bounds::Bounds,
        evidence::NotSole,
        serving::{Denial, Machine, Operation, Readiness},
    };
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let time = clock(&mut dev);
    let bounds = Bounds::new(8, 1, 100, 10, 10, 0).unwrap();
    let session = crate::storage::next_session();
    let own = dev.volume.serving_token().unwrap();
    let pair = crate::failover::evidence::Pair {
        key: own.key,
        exhid: own.exhid,
    };
    let mut machine = Machine::issued(bounds, &session, pair);
    machine.cross_boundary(&crate::storage::Fenced::assumed());
    let token = machine.token().unwrap();
    machine.step(Event::Readiness(Readiness::ReadReady { token }));
    machine.step(Event::Readiness(Readiness::AllocationReady { token }));
    dev.volume.authority = super::authority::ServingAuthority::new(
        bounds,
        machine,
        Box::new(Clock(Rc::clone(&time))),
        session,
    );
    time.set(99);
    let operations = [
        Operation::Get,
        Operation::Read,
        Operation::Fill,
        Operation::Reply {
            lineage: token.lineage,
        },
    ];
    for op in operations {
        assert_eq!(dev.volume.admit_authority(op, Some(token)), Ok(token));
    }
    time.set(100);
    for op in operations {
        assert_eq!(
            dev.volume.admit_authority(op, Some(token)),
            Err(Denial::WindowExpired)
        );
    }
    poll(&mut dev);
    assert_eq!(dev.volume.authority_report().state, State::Serving);
    let count = dev.volume.report.metadata_submitted;
    dev.volume.authority_event(Event::Withdraw(Cause::Report(
        crate::failover::serving::ReportTrigger::new(NotSole::ReservationType).unwrap(),
    )));
    assert_eq!(dev.volume.authority_report().state, State::Withdrawn);
    for _ in 0..4 {
        poll(&mut dev);
    }
    assert_eq!(dev.volume.report.metadata_submitted, count);
    assert_eq!(dev.volume.authority_report().report_age_us, None);
    dev.volume.close();
}

thread_local! {
    static PUBLISH_TIME: std::cell::RefCell<Option<Rc<Cell<u64>>>> = const { std::cell::RefCell::new(None) };
}

#[test]
fn publication_rechecks_the_window_inside_the_visibility_bracket() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let time = clock(&mut dev);
    let fill = super::super::publication_tests::filled(&storage, &mut dev, &[3; 32], &[3; 20]);
    PUBLISH_TIME.with(|slot| *slot.borrow_mut() = Some(time));
    super::super::publication::INTERPOSE_BEFORE_INHIBITION.with(|hook| {
        hook.set(Some(|_| {
            PUBLISH_TIME.with(|slot| slot.borrow().as_ref().unwrap().set(u64::MAX));
        }))
    });
    assert_eq!(
        fill.publish(
            &mut dev.volume,
            100,
            4,
            &mut super::super::publish_tests::budget()
        )
        .err(),
        Some(crate::storage::FillPublishError::Closed)
    );
    assert!(
        storage
            .register()
            .unwrap()
            .lookup(&[3; 32], 4, &mut super::super::publish_tests::budget())
            .is_err()
    );
    PUBLISH_TIME.with(|slot| slot.borrow_mut().take());
    dev.volume.close();
}

#[test]
fn a_fill_reserved_before_withdrawal_refuses_after_it() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let _time = clock(&mut dev);
    let mut fill = super::super::publication_tests::filled(&storage, &mut dev, &[3; 32], &[3; 20]);
    dev.volume
        .authority_event(Event::Withdraw(Cause::NewerFence { page: 0, fence: 9 }));
    let writes = dev.volume.report().writes_submitted;
    assert_eq!(
        fill.receive(
            &mut dev.volume,
            &[],
            &mut super::super::volume_fixture::ample_io()
        ),
        Err(crate::storage::ReceiveError::Closed)
    );
    assert_eq!(
        fill.publish(
            &mut dev.volume,
            100,
            4,
            &mut super::super::publish_tests::budget()
        )
        .err(),
        Some(crate::storage::FillPublishError::Closed)
    );
    assert_eq!(dev.volume.report().writes_submitted, writes);
    dev.volume.close();
}

#[test]
fn withdrawn_refuses_reads_fills_and_payload_submission() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
    dev.volume.authority_event(Event::Withdraw(Cause::Report(
        crate::failover::serving::ReportTrigger::new(
            crate::failover::evidence::NotSole::ReservationType,
        )
        .unwrap(),
    )));
    let record =
        super::volume_tests::record(0, 0, super::volume_tests::CHUNK, dev.volume.session, 35);
    assert_eq!(
        dev.volume.read_raw(&record.read, u64::MAX),
        Err(super::ReadRefusal::Closed)
    );
    assert_eq!(
        super::super::writable_tests::reserve(&storage, &[4; 32], 0, 20).err(),
        Some(crate::storage::FillReserveError::Withdrawn)
    );
    assert_eq!(
        fill.receive(
            &mut dev.volume,
            &[3; 20],
            &mut super::super::volume_fixture::ample_io()
        ),
        Err(crate::storage::ReceiveError::Closed)
    );
    dev.volume.close();
}

#[test]
fn invalidations_stay_refused_after_a_withdrawn_machine_or_volume_closes() {
    for close_volume in [false, true] {
        let storage = storage_with(|_| {});
        let arena = arena_with(4, 5);
        let mut dev = Device::new(&storage, &arena);
        let mut budget = crate::storage::WorkBudget::new(1 << 16);
        assert!(storage.invalidate(&[7; 32], 4, &mut budget).is_ok());
        dev.volume.authority_event(Event::Withdraw(Cause::Planned));
        dev.volume.authority_event(Event::Close);
        assert_eq!(dev.volume.authority_report().state, State::Closed);
        if close_volume {
            dev.volume.close();
        }
        assert_eq!(
            storage.invalidate(&[7; 32], 4, &mut budget).err(),
            Some(crate::storage::InvalidateError::Withdrawn),
            "close of the volume: {close_volume}"
        );
        if !close_volume {
            dev.volume.close();
        }
    }
}

#[test]
fn an_expired_window_fences_read_submission_and_arrived_bytes() {
    use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
    for cut in 0..3 {
        let storage = storage(1);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let time = Rc::new(Cell::new(0));
        volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
        let record = record(0, 0, CHUNK, SESSION, 35);
        place(&storage, &control, &record);
        let op = volume.read_raw(&record.read, u64::MAX).unwrap();
        if cut != 0 {
            volume.grant_read(op).unwrap();
        }
        let mut out = Vec::with_capacity(8);
        if cut >= 2 {
            control.tick(64);
            volume.poll_terminals(0, &out);
        }
        volume.authority_event(Event::Expire { now: 0 });
        assert_eq!(
            volume.read_raw(&record.read, u64::MAX),
            Err(super::ReadRefusal::Closed)
        );
        if cut == 0 {
            volume.grant_read(op).unwrap();
        }
        control.tick(64);
        volume.poll_storage(0, &mut out);
        assert_eq!(out.len(), 1, "ResponseInIncarnation: no Chunk at cut {cut}");
        assert!(
            matches!(out.as_slice(), [super::ReadEvent::Done { op: done, status: super::ReadStatus::Quiesced, .. }] if *done == op)
        );
        assert_eq!(volume.reads.live(), 0);
        assert_eq!(volume.table_report().pending, 0);
        volume.close();
    }
}

/// The fencing events of the late-terminal table: three withdrawal causes,
/// and a withdrawal followed by a close.
fn fencing_events() -> [Vec<Event>; 4] {
    use crate::failover::serving::Deposing;
    [
        vec![Event::Withdraw(Cause::Flipped)],
        vec![Event::Withdraw(Cause::NewerFence { page: 0, fence: 9 })],
        vec![Event::Withdraw(Cause::Status(Deposing::Conflict))],
        vec![Event::Withdraw(Cause::Flipped), Event::Close],
    ]
}

/// Applies `events` to `volume`'s serving machine and requires the state
/// each one reaches: `Withdrawn` with its cause after a withdrawal, `Closed`
/// after a close, and `Serving` when there is no event.
fn fence(volume: &mut super::super::volume_fixture::TestVolume<'_, '_>, events: &[Event]) {
    for event in events {
        volume.authority_event(*event);
        match event {
            Event::Withdraw(cause) => {
                assert_eq!(volume.authority_state(), State::Withdrawn, "{event:?}");
                assert_eq!(volume.authority_withdrawal(), Some(*cause), "{event:?}");
            }
            Event::Close => assert_eq!(volume.authority_state(), State::Closed, "{event:?}"),
            _ => unreachable!("{event:?} is no fencing event"),
        }
    }
    if events.is_empty() {
        assert_eq!(volume.authority_state(), State::Serving);
    }
}

/// What a fill's write terminal delivered after `events` left: the write
/// and failed counts the events and one storage poll added, the counts the
/// terminal then added, the custody check's count and held tokens after
/// that poll and before the device runs beside the write's token, the
/// publication's result, the index lookup's result, and the table's
/// pending commands at the end.
#[derive(Debug)]
struct LateWrite {
    /// The events the run applied; they label a judgment's failure.
    events: Vec<Event>,
    fenced: (u64, u64),
    counted: (u64, u64),
    custody: (usize, Vec<crate::storage::CommandToken>),
    write: crate::storage::CommandToken,
    /// The device delivered the write's full-length success completion after the events.
    delivered: bool,
    published: Result<(), crate::storage::FillPublishError>,
    found: Result<(), crate::storage::LookupError>,
    pending: u32,
}

/// A fill's write is outstanding on the device when `events` land; the
/// device then completes it with success, and the test then calls
/// `publish` on the fill.
fn late_write(events: &[Event]) -> LateWrite {
    use super::super::device::custody_witness::judged;
    use super::super::device::sim::Captured;
    use super::super::volume_fixture::ample_io;
    use crate::storage::{Classification, Operation};
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
    fill.receive(&mut dev.volume, &[3; 20], &mut ample_io())
        .unwrap();
    fill.receive(&mut dev.volume, &[], &mut ample_io()).unwrap();
    assert_eq!(fill.progress(&dev.volume).outstanding_commands, 1);
    let write = super::volume_tests::last_submitted(&dev.control);
    let held = dev.control.held();
    let len = held
        .iter()
        .find(|entry| entry.token == write && entry.operation == Operation::Write)
        .map(|entry| entry.len)
        .expect("the device holds the fill's write");
    let before = dev.volume.report();
    fence(&mut dev.volume, events);
    poll(&mut dev);
    let custody = judged(&dev.control, &arena);
    let fenced = dev.volume.report();
    dev.control.clear_capture();
    dev.control.tick(64);
    poll(&mut dev);
    let delivered = dev.control.capture().events.iter().any(|event| {
        matches!(event, Captured::Delivered { token, status }
            if *token == write && status.classify(len) == Classification::Success)
    });
    let after = dev.volume.report();
    let published = fill
        .publish(
            &mut dev.volume,
            super::super::publication_tests::DEADLINE,
            4,
            &mut super::super::publish_tests::budget(),
        )
        .map(|_| ());
    let found = storage
        .register()
        .unwrap()
        .lookup(&[3; 32], 4, &mut super::super::publish_tests::budget())
        .map(|_| ());
    let pending = dev.volume.table_report().pending;
    dev.volume.close();
    LateWrite {
        events: events.to_vec(),
        fenced: (
            fenced.writes_done - before.writes_done,
            fenced.writes_failed - before.writes_failed,
        ),
        counted: (
            after.writes_done - fenced.writes_done,
            after.writes_failed - fenced.writes_failed,
        ),
        custody,
        write,
        delivered,
        published,
        found,
        pending,
    }
}

/// `NoStaleEpochWriteLands`, WITHDRAWN-EXITS-ONLY-TO-CLOSED: a fill's write
/// outstanding when its serving machine withdraws, for each listed cause or
/// with a close after the withdrawal, completes on the device with success
/// and counts nothing as written: the events count nothing, the terminal
/// fails the write set, publication refuses as `Closed` and the key stays
/// missing. The withdrawn volume keeps the command's custody, so after the
/// event and one storage poll the custody check judges the device-held
/// write in storage custody, and after the terminal the table holds no
/// command. With no event the same steps count the write as written and
/// publish the fill.
#[test]
fn a_write_terminal_after_a_withdrawal_counts_nothing_written_and_publishes_nothing() {
    for events in fencing_events() {
        withdrawn(&late_write(&events));
    }
    let sound = late_write(&[]);
    assert!(sound.delivered);
    assert_eq!(sound.pending, 0);
    assert_eq!(sound.fenced, (0, 0));
    assert_eq!(sound.counted, (1, 0));
    assert_eq!(sound.custody, (1, vec![sound.write]));
    assert_eq!(sound.published, Ok(()));
    assert_eq!(sound.found, Ok(()));
}

/// The run with no withdrawal counts its write as written and publishes the
/// fill, so the judgment of a withdrawn run fails on it at the count the
/// terminal added.
#[test]
#[should_panic(expected = "a write terminal after a withdrawal counts as failed, not as written")]
fn negative_control_a_write_terminal_with_no_withdrawal_fails_the_withdrawn_judgment() {
    withdrawn(&late_write(&[]));
}

/// Judges `run` as a write whose terminal followed a withdrawal: the device
/// delivered the write's success, the events counted nothing, the terminal
/// counted one failed write and none written, the custody check judged the
/// device-held write in storage custody before the terminal, publication
/// refused as `Closed`, the key stayed missing and no command stayed pending.
fn withdrawn(run: &LateWrite) {
    let events = &run.events;
    assert!(run.delivered, "{events:?}");
    assert_eq!(run.fenced, (0, 0), "{events:?}");
    assert_eq!(
        run.counted,
        (0, 1),
        "a write terminal after a withdrawal counts as failed, not as written: {events:?}"
    );
    assert_eq!(run.custody, (1, vec![run.write]), "{events:?}");
    assert_eq!(
        run.published,
        Err(crate::storage::FillPublishError::Closed),
        "{events:?}"
    );
    assert_eq!(
        run.found,
        Err(crate::storage::LookupError::Missing),
        "{events:?}"
    );
    assert_eq!(run.pending, 0, "{events:?}");
}

/// What a read delivered when `events` landed at `cut`. The read submits
/// its one command at admission, before the events, and a grant call
/// admits no further command; at cut 0 that call follows the events, at
/// cut 1 it precedes them, and at cut 2 the read's terminal is also applied
/// before the events, its bytes awaiting verification. The row holds the
/// custody check's count and held tokens after the events and before the
/// next device tick, the read terminals counted arrived and failed across
/// that tick and its storage poll, the read's operation and command token,
/// the chunks and every `Done` event the volume then delivered, and the
/// live reads and the table's pending commands at the end.
#[derive(Debug)]
struct LateRead {
    custody: (usize, Vec<crate::storage::CommandToken>),
    terminals: (u64, u64),
    op: super::ReadOp,
    read: crate::storage::CommandToken,
    chunks: usize,
    dones: Vec<(super::ReadOp, super::ReadStatus)>,
    live: u32,
    pending: u32,
}

fn late_read(events: &[Event], cut: u8) -> LateRead {
    use super::super::device::custody_witness::judged;
    use super::lifecycle_tests::dones;
    use super::volume_tests::{
        CHUNK, SESSION, TICK, arena, attach, last_submitted, place, record, storage, submits,
    };
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let record = record(0, 0, CHUNK, SESSION, 35);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, u64::MAX).unwrap();
    let read = last_submitted(&control);
    let submitted = submits(&control);
    if cut != 0 {
        assert_eq!(volume.grant_read(op), Ok(super::Grant::Exhausted));
    }
    let mut out = Vec::with_capacity(8);
    if cut >= 2 {
        control.tick(64);
        volume.poll_terminals(0, &out);
        let stage = &volume
            .reads
            .get(op.slot, op.generation)
            .expect("live")
            .stage;
        assert!(
            matches!(stage, super::read::Stage::Verifying(_)),
            "the read's terminal is applied before the events"
        );
    }
    fence(&mut volume, events);
    if cut == 0 {
        assert_eq!(volume.grant_read(op), Ok(super::Grant::Exhausted));
    }
    assert_eq!(
        submits(&control),
        submitted,
        "neither the events nor a grant submit a command"
    );
    let custody = judged(&control, &arena);
    let before = volume.report();
    control.tick(64);
    volume.poll_storage(0, &mut out);
    let after = volume.report();
    let chunks = out
        .iter()
        .filter(|event| matches!(event, super::ReadEvent::Chunk { .. }))
        .count();
    let dones = dones(&mut out);
    let (live, pending) = (volume.reads.live(), volume.table_report().pending);
    volume.close();
    LateRead {
        custody,
        terminals: (
            after.reads_done - before.reads_done,
            after.reads_failed - before.reads_failed,
        ),
        op,
        read,
        chunks,
        dones,
        live,
        pending,
    }
}

/// `ResponseInIncarnation`, WITHDRAWN-EXITS-ONLY-TO-CLOSED: a read whose
/// serving machine withdraws, for each listed cause or with a close after
/// the withdrawal, hands out no `Chunk` and ends with one `Done` of status
/// `Quiesced`, with no read live and no command pending. The read submits
/// its command at admission, before the event, and a grant call admits no
/// further command; the command is in flight across the event whether that
/// call follows the event (cut 0) or precedes it (cut 1), and at cut 2 its
/// terminal is applied before the event, with its bytes awaiting
/// verification. The withdrawn volume keeps command custody: in cuts 0 and
/// 1 the custody check judges the read's command in storage custody after
/// the event and before the next device tick, and that tick delivers the
/// read's successful terminal. With no event the same steps deliver the
/// chunk and complete.
#[test]
fn a_read_terminal_after_a_withdrawal_delivers_no_chunk() {
    use super::ReadStatus;
    let held = |cut: u8| usize::from(cut < 2);
    for events in fencing_events() {
        for cut in 0..3 {
            let run = late_read(&events, cut);
            assert_eq!(
                run.custody,
                (held(cut), vec![run.read; held(cut)]),
                "{events:?} cut {cut}"
            );
            assert_eq!(run.terminals, (held(cut) as u64, 0), "{events:?} cut {cut}");
            assert_eq!(run.chunks, 0, "{events:?} cut {cut}");
            assert_eq!(
                run.dones,
                [(run.op, ReadStatus::Quiesced)],
                "{events:?} cut {cut}"
            );
            assert_eq!((run.live, run.pending), (0, 0), "{events:?} cut {cut}");
        }
    }
    for cut in 0..3 {
        let sound = late_read(&[], cut);
        assert_eq!(
            sound.custody,
            (held(cut), vec![sound.read; held(cut)]),
            "cut {cut}"
        );
        assert_eq!(sound.terminals, (held(cut) as u64, 0), "cut {cut}");
        assert_eq!(sound.chunks, 1, "cut {cut}");
        assert_eq!(sound.dones, [(sound.op, ReadStatus::Complete)], "cut {cut}");
        assert_eq!((sound.live, sound.pending), (0, 0), "cut {cut}");
    }
}

#[test]
fn applying_a_popped_terminal_keeps_custody_independent_of_clock_callbacks() {
    use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let record = record(0, 0, CHUNK, SESSION, 35);
    place(&storage, &control, &record);
    let op = volume.read_raw(&record.read, u64::MAX).unwrap();
    volume.grant_read(op).unwrap();
    control.tick(64);
    volume.table.poll(&mut volume.scratch);
    assert_eq!(volume.scratch.len(), 1);
    volume.authority.clock = Box::new(PanicClock);
    let terminal = volume.scratch.pop().unwrap();
    volume.apply(terminal, 0);
    volume.authority.clock = Box::new(Clock(Rc::new(Cell::new(0))));
    let mut out = Vec::with_capacity(8);
    volume.poll_storage(0, &mut out);
    assert!(
        matches!(out.last(), Some(super::ReadEvent::Done { op: done, status: super::ReadStatus::Complete, .. }) if *done == op)
    );
    assert_eq!(volume.reads.live(), 0);
    volume.close();
}

#[test]
fn unavailable_or_backward_clock_closes_the_window_and_publishes_refusal_before_admission() {
    struct Source(Rc<Cell<Option<u64>>>);
    impl ServingClock for Source {
        fn now_us(&self) -> Option<u64> {
            self.0.get()
        }
    }
    for next in [None, Some(9)] {
        let storage = storage_with(|_| {});
        let arena = arena_with(4, 5);
        let mut dev = Device::new(&storage, &arena);
        let time = Rc::new(Cell::new(Some(10)));
        dev.volume.authority.clock = Box::new(Source(Rc::clone(&time)));
        dev.volume.authority_deadlines();
        time.set(next);
        assert!(
            dev.volume
                .admit_authority(
                    crate::failover::serving::Operation::Fill,
                    dev.volume.serving_token()
                )
                .is_err()
        );
        dev.volume.authority_deadlines();
        assert_eq!(dev.volume.authority_report().state, State::Serving);
        assert_eq!(
            dev.volume.authority_report().refusal,
            Some(AuthorityRefusal::Clock)
        );
        time.set(Some(10));
        assert_eq!(
            dev.volume.admit_authority(
                crate::failover::serving::Operation::Fill,
                dev.volume.serving_token()
            ),
            Err(crate::failover::serving::Denial::WindowExpired)
        );
        dev.volume.close();
    }
}

/// The serving machine's `BeforeExpiry` rule ("The Report was submitted at or before the window last closed"): a Report in flight when a clock fault closes the window does not renew it. `observed` is whether the authority read the clock between the Report's submission and the fault; the fault is a missing reading or one behind the last.
#[test]
fn a_report_in_flight_across_a_clock_fault_does_not_renew_the_window() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    /// Each reading is one microsecond after the last.
    struct Stepping(Rc<Cell<Option<u64>>>);
    impl ServingClock for Stepping {
        fn now_us(&self) -> Option<u64> {
            let now = self.0.get()?;
            self.0.set(Some(now + 1));
            Some(now)
        }
    }
    let mut reopened: Vec<(bool, Option<u64>, u64, u64)> = Vec::new();
    for (observed, fault) in [
        (true, None),
        (true, Some(0)),
        (false, None),
        (false, Some(0)),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(Some(0)));
        volume.set_serving_clock(Box::new(Stepping(Rc::clone(&time))));
        ticks(&mut volume, &control, 16);
        assert!(volume.authority.report.is_none(), "no Report outstanding");
        registry.borrow_mut().budget = Some(0);
        time.set(Some(200));
        let mut rounds = 0;
        while volume.authority.report.is_none() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "a periodic Report is submitted");
        }
        let submitted = volume.authority.report.expect("outstanding").2;
        if observed {
            volume.authority_deadlines();
            assert!(volume.authority.now > submitted);
        }
        time.set(fault);
        volume.authority_deadlines();
        assert_eq!(
            volume.authority_report().refusal,
            Some(AuthorityRefusal::Clock)
        );
        assert!(
            volume.authority.report.is_some(),
            "the Report stays in flight"
        );
        let machine = &volume.authority.machine;
        assert!(machine.window_end() <= machine.expired_at());
        time.set(Some(submitted + 2));
        registry.borrow_mut().budget = None;
        let mut rounds = 0;
        while volume.authority.report.is_some() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "the Report reaches its terminal");
        }
        let machine = &volume.authority.machine;
        let closed = machine.expired_at().expect("the fault closed the window");
        if machine.window_end().expect("a window") > closed {
            reopened.push((observed, fault, submitted, closed));
        }
        volume.close();
    }
    assert_eq!(
        reopened,
        [],
        "(observed, fault reading, Report submitted at, window closed at) of each Report that reopened the window"
    );
}

/// [`Volume::authority_event`] returns `Rejection::Unsupported` for an own-holder Report on a healthy device and
/// behind a latched device loss. In both cases the ended window keeps its bounds and a read still returns
/// `Denial::WindowExpired`. On the healthy device the Report the volume submits renews the window when the volume
/// judges its terminal. After the volume latches the device's loss, the Report count stays unchanged and the window
/// remains ended.
#[test]
fn the_dispatcher_refuses_an_own_holder_report_that_the_judged_terminal_alone_applies() {
    use super::gate_fixture::{arena, attach_reserving, bounds_with, limits, own, ticks};
    use crate::failover::serving::{
        Denial, Machine, Operation, Outcome, OwnReport, Readiness, Rejection,
    };
    const START: u64 = 10;
    const WINDOW: u64 = 1_000;
    const AFTER: u64 = START + WINDOW + 1;
    let mut refusals = Vec::new();
    let mut renewals = Vec::new();
    for (lost, state) in [
        (false, State::Serving),
        (true, State::Serving),
        (false, State::Recovering),
    ] {
        let bounds = bounds_with(limits(), WINDOW, 0);
        let session = crate::storage::next_session();
        let time = Rc::new(Cell::new(START));
        let authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(Clock(Rc::clone(&time))),
            session,
        );
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        ticks(&mut volume, &control, 8);
        let token = volume.serving_token().expect("the fixture holds a token");
        if state == State::Serving {
            volume
                .authority
                .machine
                .step(Event::Readiness(Readiness::ReadReady { token }));
            volume.authority_effects();
        }
        let window = |volume: &super::Volume<'_, '_, _, _>| {
            let machine = &volume.authority.machine;
            let read = volume.admit_authority(Operation::Read, Some(token));
            (
                machine.state(),
                machine.window_start(),
                machine.window_end(),
                read.map(|_| ()),
            )
        };
        let open = match state {
            State::Serving => Ok(()),
            state => Err(Denial::NotServing(state)),
        };
        assert_eq!(
            (window(&volume), volume.authority.report),
            ((state, Some(START), Some(START + WINDOW), open), None),
            "lost {lost}, {state:?}, premise: the tenure stands inside its window with no Report outstanding"
        );
        if lost {
            control.set_gone();
            ticks(&mut volume, &control, 1);
            assert!(volume.lost, "premise: the volume latched the device's loss");
        }
        let reports = registry.borrow().reports();
        time.set(AFTER);
        let ended = window(&volume);
        let sample = volume.serving_sample();

        // The test dispatches the `Event::OwnHolder` that a judged terminal builds for a sole-holder Report.
        let outcome = volume.authority_event(Event::OwnHolder(OwnReport {
            pair: own(),
            lineage: token.lineage,
            submitted_at: AFTER,
            certified_at: AFTER,
        }));
        let sampled = volume.serving_sample();
        refusals.push((lost, ended, sample, outcome, sampled, window(&volume)));
        if state == State::Serving {
            ticks(&mut volume, &control, 8);
            let submitted = registry.borrow().reports() - reports;
            renewals.push((lost, submitted, window(&volume)));
        }
        volume.close();
    }
    let ended = |state| {
        let read = match state {
            State::Serving => Denial::WindowExpired,
            state => Denial::NotServing(state),
        };
        (state, Some(START), Some(START + WINDOW), Err(read))
    };
    let refused = |lost, state| {
        let outcome = Outcome::Rejected(Rejection::Unsupported { state });
        (lost, ended(state), START, outcome, AFTER, ended(state))
    };
    assert_eq!(
        refusals,
        [
            refused(false, State::Serving),
            refused(true, State::Serving),
            refused(false, State::Recovering)
        ],
        "(lost, the ended window, the deadline sample ahead of the dispatch, the dispatcher's outcome, the sample \
         behind it, the window behind it): the dispatcher takes its deadline sample, refuses with the machine's \
         state and leaves the window ended"
    );
    let renewed = (State::Serving, Some(AFTER), Some(AFTER + WINDOW), Ok(()));
    assert_eq!(
        renewals,
        [(false, 1, renewed), (true, 0, ended(State::Serving))],
        "(lost, Reports submitted by the ticks behind the refusal, the window behind them): the healthy volume's \
         own Report renews the window at its judged terminal, and the lost volume's window stays ended"
    );
}

/// A deadline sweep visits every live read, but only exposing verified bytes
/// needs a fresh serving reading, so reads still in `Reading` add none.
#[test]
fn a_sweep_reads_the_serving_clock_only_for_reads_it_verifies() {
    use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
    let readings = |reading: u64| {
        let storage = storage(4);
        let arena = arena();
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let mut timed = None;
        for read in 0..=reading {
            let record = record(read * 16, 0, CHUNK, SESSION, 35 + read);
            place(&storage, &control, &record);
            let deadline = if read == 0 { 1 } else { u64::MAX };
            let op = volume.read_raw(&record.read, deadline).unwrap();
            volume.grant_read(op).unwrap();
            timed.get_or_insert(op);
        }
        let count = Rc::new(Cell::new(0));
        volume.authority.clock = Box::new(Counted(Rc::clone(&count)));
        let mut out = Vec::with_capacity(8);
        volume.poll_storage(1, &mut out);
        let swept = count.get();
        assert!(
            matches!(out.as_slice(), [super::ReadEvent::Done { op, status: super::ReadStatus::TimedOut, .. }] if Some(*op) == timed)
        );
        for _ in 0..8 {
            control.tick(64);
            out.clear();
            volume.poll_storage(1, &mut out);
        }
        assert_eq!(volume.reads.live(), 0);
        volume.close();
        swept
    };
    assert_eq!(readings(3), readings(0));
}

/// The metadata gate's fresh reading belongs to each device submission; a
/// step with nothing staged submits nothing and reads no serving clock.
#[test]
fn an_idle_metadata_step_reads_no_serving_clock() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    for _ in 0..4 {
        dev.control.tick(64);
        poll(&mut dev);
    }
    assert!(
        dev.volume
            .metadata
            .commands
            .iter()
            .flatten()
            .all(|command| command.buffer.is_none()),
        "nothing staged"
    );
    dev.volume.authority.clock = Box::new(PanicClock);
    assert_eq!(dev.volume.metadata_step(1), 0);
    dev.volume.authority.clock = Box::new(Clock(Rc::new(Cell::new(0))));
    dev.volume.close();
}

/// Custody accounting counts a fill's outstanding commands without judging
/// its authority, so it reads no serving clock.
#[test]
fn a_fill_s_outstanding_commands_read_no_serving_clock() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let _time = clock(&mut dev);
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
    for input in [&[3; 20][..], &[]] {
        fill.receive(
            &mut dev.volume,
            input,
            &mut super::super::volume_fixture::ample_io(),
        )
        .unwrap();
    }
    let outstanding = fill.progress(&dev.volume).outstanding_commands;
    assert!(outstanding > 0);
    dev.volume.authority.clock = Box::new(PanicClock);
    assert_eq!(fill.outstanding_commands(&dev.volume), outstanding);
    let _time = clock(&mut dev);
    dev.control.tick(64);
    poll(&mut dev);
    assert_eq!(fill.outstanding_commands(&dev.volume), 0);
    drop(fill);
    dev.volume.close();
}

/// FRESH-AT-EFFECT: a prepared owner turn with no terminal to apply and no
/// Report due takes one deadline sample, in `poll_terminals`.
#[test]
fn a_prepared_turn_with_nothing_to_apply_takes_one_deadline_sample() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let count = Rc::new(Cell::new(0));
    dev.volume.authority.clock = Box::new(Counted(Rc::clone(&count)));
    let mut out = Vec::with_capacity(8);
    dev.volume.poll_terminals(0, &out);
    assert_eq!(
        count.get(),
        1,
        "the turn's first poll samples the deadlines"
    );
    dev.volume.poll_storage_prepared(0, &mut out);
    assert_eq!(count.get(), 1, "the prepared poll keeps that sample");
    dev.volume.authority.clock = Box::new(Clock(Rc::new(Cell::new(0))));
    dev.volume.close();
}

/// A write that completes after the turn's `poll_terminals` applies in that
/// turn's prepared poll, so its fill advances in the turn the write ended.
#[test]
fn a_write_that_ends_after_the_turns_first_poll_applies_in_the_same_turn() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let _time = clock(&mut dev);
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
    for input in [&[3; 20][..], &[]] {
        fill.receive(
            &mut dev.volume,
            input,
            &mut super::super::volume_fixture::ample_io(),
        )
        .unwrap();
    }
    let outstanding = fill.outstanding_commands(&dev.volume);
    assert!(outstanding > 0, "the fill's writes are in flight");
    let mut out = Vec::with_capacity(8);
    dev.volume.poll_terminals(0, &out);
    assert_eq!(
        fill.outstanding_commands(&dev.volume),
        outstanding,
        "no write ended before the turn's first poll"
    );
    dev.control.tick(64);
    dev.volume.poll_storage_prepared(0, &mut out);
    assert_eq!(
        fill.outstanding_commands(&dev.volume),
        0,
        "the prepared poll applied the writes that ended after the first"
    );
    drop(fill);
    dev.volume.close();
}

/// FRESH-AT-EFFECT: a fill's progress and the precheck of a receive read no
/// serving clock, and each write command a receive submits takes one reading.
#[test]
fn a_fill_reads_the_serving_clock_once_for_each_write_it_submits() {
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let count = Rc::new(Cell::new(0));
    dev.volume.authority.clock = Box::new(Counted(Rc::clone(&count)));
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
    let start = dev.volume.report().writes_submitted;
    let mut submitted = start;
    for input in [&[3; 10][..], &[3; 10], &[]] {
        let before = count.get();
        fill.receive(
            &mut dev.volume,
            input,
            &mut super::super::volume_fixture::ample_io(),
        )
        .unwrap();
        let writes = dev.volume.report().writes_submitted - submitted;
        submitted += writes;
        assert_eq!(
            u64::from(count.get() - before),
            writes,
            "one reading for each write a receive of {} bytes submitted",
            input.len()
        );
    }
    assert!(submitted > start, "the fill submitted its record");
    let before = count.get();
    assert!(fill.progress(&dev.volume).outstanding_commands > 0);
    assert_eq!(count.get(), before, "progress reads no serving clock");
    dev.volume.authority.clock = Box::new(Clock(Rc::new(Cell::new(0))));
    dev.control.tick(64);
    poll(&mut dev);
    drop(fill);
    dev.volume.close();
}

/// FRESH-AT-EFFECT: a serving clock that steps backward between two deadline
/// samples refuses the write a receive submits, on that write's own reading,
/// so nothing reaches the device, while the fill's progress still passes at
/// the latest sample; the next deadline sample fails the progress and
/// refuses a receive at its precheck.
#[test]
fn a_clock_fault_between_deadline_samples_refuses_the_write_before_the_checks_that_read_state() {
    use crate::storage::ReceiveError;
    let storage = storage_with(|_| {});
    let arena = arena_with(4, 5);
    let mut dev = Device::new(&storage, &arena);
    let time = clock(&mut dev);
    time.set(10);
    dev.volume.authority_deadlines();
    let mut fill = super::super::writable_tests::reserve(&storage, &[3; 32], 0, 20).unwrap();
    let mut io = super::super::volume_fixture::ample_io();
    assert_eq!(fill.receive(&mut dev.volume, &[3; 10], &mut io), Ok(10));
    assert_eq!(
        dev.volume.report().writes_submitted,
        0,
        "the first half stays staged"
    );
    time.set(9);
    assert!(
        !fill.progress(&dev.volume).failed,
        "progress passes at the latest deadline sample"
    );
    assert_eq!(
        fill.receive(&mut dev.volume, &[3; 10], &mut io),
        Ok(10),
        "the precheck passes at the latest deadline sample"
    );
    assert_eq!(
        fill.receive(&mut dev.volume, &[], &mut io),
        Err(ReceiveError::Closed),
        "the write is refused on its own reading"
    );
    assert_eq!(dev.volume.report().writes_submitted, 0);
    dev.volume.authority_deadlines();
    assert!(fill.progress(&dev.volume).failed);
    assert_eq!(
        fill.receive(&mut dev.volume, &[], &mut io),
        Err(ReceiveError::Closed),
        "the next deadline sample refuses at the precheck"
    );
    drop(fill);
    dev.volume.close();
}

#[test]
fn a_clock_fault_behind_a_lent_fill_s_admission_refuses_the_segment_s_command_on_its_own_reading() {
    use super::super::volume_fixture::{BUFFER, ample_io};
    use super::super::writable_tests::{bytes, reserve, wide};
    use crate::storage::ReceiveError;
    use crate::storage::device::{IO_UNIT, PoolKind};
    let crc = crate::storage::record::Crc32c::detect();
    let len = 2 * BUFFER as usize + 6000;
    for ahead in [false, true] {
        let storage = wide(2, 8);
        let arena = arena_with(8, 4);
        let mut dev = Device::new(&storage, &arena);
        if ahead {
            dev.volume.replaced();
        }
        let time = clock(&mut dev);
        time.set(10);
        dev.volume.authority_deadlines();
        let payload = bytes(len, 98);
        let mut fill = reserve(&storage, &[5; 32], 0, len).unwrap();
        let first = fill.lends(&dev.volume).unwrap();
        let (mut packets, mut pieces, mut places) = (Vec::new(), Vec::new(), Vec::new());
        let mut at = 0;
        for n in 0..4 {
            let end = at + if n == 0 { first } else { 8192 };
            let fragment = &payload[at..end];
            let mut packet = arena.acquire(PoolKind::ReadResponse).unwrap();
            packet.bytes_mut()[IO_UNIT..IO_UNIT + fragment.len()].copy_from_slice(fragment);
            let piece = packet.source(IO_UNIT..IO_UNIT + fragment.len()).unwrap();
            let checksum = crc.checksum(fragment);
            pieces.push((piece.hold().unwrap(), checksum));
            places.push((at as u64, checksum));
            packets.push(packet);
            at = end;
        }
        let mut io = ample_io();
        let mut offer = pieces.into_iter().enumerate().map(|(n, piece)| {
            if ahead && n == 3 {
                time.set(9);
            }
            piece
        });
        let offered = fill.lend_offer(&mut dev.volume, &mut offer, &mut io);
        assert_eq!(
            (
                offered.map_err(|(taken, _, refusal)| (taken, refusal)),
                fill.submit_refused(),
                dev.volume.report().writes_submitted
            ),
            (Ok(4), true, 0),
            "ahead {ahead}: the offer takes its four pieces and the full segment stays staged"
        );
        time.set(9);
        for (place, checksum) in places {
            assert!(fill.verified(place, checksum), "ahead {ahead}");
        }
        assert!(
            !fill.progress(&dev.volume).failed,
            "ahead {ahead}: progress passes at the latest deadline sample"
        );
        assert_eq!(
            fill.receive(&mut dev.volume, &[], &mut io),
            Err(ReceiveError::Closed),
            "ahead {ahead}: the segment's command is refused on its own reading"
        );
        assert_eq!(dev.volume.report().writes_submitted, 0, "ahead {ahead}");
        drop(fill);
        let mut out = Vec::with_capacity(16);
        let _ = dev.volume.poll_storage(0, &mut out);
        assert!(
            packets.iter().all(|packet| !packet.device_held()),
            "ahead {ahead}: the ended fill's references return"
        );
        dev.volume.close();
    }
}

/// A periodic Report after the fencing boundary with a foreign holder withdraws the tenure. A holder the authority's last volume-record read records withdraws with no flip request (RECORDED-HOLDER-HOLD), beside an unrecorded registrant inside its deferral window as well, which stays pending for the owner poll; an unrecorded holder triggers a flip request naming the tenure's own `(g, owner, E)`. A non-holding registrant outside the pairs of the authority's volume-record read keeps the tenure `Recovering` or `Serving`, renews the window and marks the authority pending for the next owner poll; a recorded one, or the own holder alone, renews the window and leaves nothing pending. An authority with no volume-record read judges by the own pair alone, so the same registrant withdraws it.
#[test]
fn a_foreign_holder_withdraws_and_an_unrecorded_registrant_waits_for_the_poll() {
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, Registrant};
    use crate::failover::serving::ReportTrigger;
    // `stranger` adds an unrecorded non-holding registrant beside the foreign one.
    let unknown = crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new([0x44; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((9 << 32) | 9).unwrap(),
    };
    for (registered, recorded, holds, stranger) in [
        (false, Some(false), false, false),
        (true, None, false, false),
        (true, Some(false), false, false),
        (true, Some(true), false, false),
        (true, Some(true), true, false),
        (true, Some(true), true, true),
        (true, Some(false), true, false),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = recorded.map(|recorded| {
            if recorded {
                Box::new([foreign()]) as Box<[_]>
            } else {
                Box::new([])
            }
        });
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut volume, &control, 64);
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving),
            "the gate passed"
        );
        let reports = registry.borrow().log.len();
        if registered {
            let mut registry = registry.borrow_mut();
            // A type-2 reservation has one holder: a foreign holder took it from the own pair.
            for entry in &mut registry.entries {
                entry.holder &= !holds;
            }
            registry.entries.push(Registrant {
                cntlid: 20,
                holder: holds,
                pair: foreign(),
            });
            if stranger {
                registry.entries.push(Registrant {
                    cntlid: 21,
                    holder: false,
                    pair: unknown,
                });
            }
        }
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 8);
        assert!(
            registry.borrow().log.len() > reports,
            "a periodic Report went out"
        );
        let report = volume.authority_report();
        assert_eq!(
            report.own_records,
            Some(1),
            "{registered} {recorded:?} {holds} {stranger}: one record carries the own host ID"
        );
        // RECORDED-HOLDER-HOLD: a recorded holder withdraws with no flip request; an unrecorded holder or an
        // unrecorded registrant without a volume record retires with the flip.
        let withdrawal = match (registered, recorded, holds) {
            (true, Some(true), true) => Some((Cause::RecordedHolder, None)),
            (true, _, true) => Some((
                Cause::Report(ReportTrigger::new(NotSole::ForeignHolder).unwrap()),
                Some(target),
            )),
            (true, None, false) => Some((
                Cause::Report(ReportTrigger::new(NotSole::ForeignRegistrant).unwrap()),
                Some(target),
            )),
            _ => None,
        };
        let pending = registered && (recorded == Some(false) && !holds || stranger);
        assert_eq!(
            report.pending, pending,
            "{registered} {recorded:?} {holds} {stranger}"
        );
        // The judgment names the verdict, a deferred registrant included, and the hold reads the recorded holder.
        let judgment = match (registered, recorded, holds) {
            (false, ..) => super::RegistrantJudgment::Sole,
            (true, _, true) => super::RegistrantJudgment::Refused(NotSole::ForeignHolder),
            (true, Some(true), false) => super::RegistrantJudgment::Recorded,
            (true, _, false) => super::RegistrantJudgment::Refused(NotSole::ForeignRegistrant),
        };
        let held = matches!(withdrawal, Some((Cause::RecordedHolder, _)));
        assert_eq!(
            (report.registrants, report.hold),
            (
                Some(judgment),
                if held {
                    super::HoldState::Held
                } else {
                    super::HoldState::Clear
                }
            ),
            "{registered} {recorded:?} {holds} {stranger}"
        );
        use crate::failover::report::alarm_tests::controls;
        use crate::failover::report::{Registrants, Withdrawal};
        let labels = (
            report.registrants.map(Registrants::from),
            report.withdrawal.map(Withdrawal::from),
        );
        match (registered, recorded, holds) {
            (false, ..) => assert_eq!(labels, controls::registrant_foreign().clean),
            (true, None | Some(false), true) => {
                assert_eq!(labels, controls::registrant_foreign().fault)
            }
            (true, Some(false), false) => assert_eq!(labels, controls::registrant_deferred()),
            _ => {}
        }
        if let Some((cause, flip)) = withdrawal {
            assert_eq!(
                (report.state, report.withdrawal, report.flip),
                (State::Withdrawn, Some(cause), flip),
                "{registered} {recorded:?} {holds} {stranger}"
            );
        } else {
            assert!(matches!(report.state, State::Recovering | State::Serving));
            assert_eq!((report.withdrawal, report.flip), (None, None));
            assert!(
                volume.metadata_authorized(crate::failover::serving::MetadataKind::CheckpointRoot),
                "{registered} {recorded:?} {holds} {stranger}: the Report renews the window"
            );
            assert_eq!(volume.authority.machine.window_start(), Some(1_000));
            assert_eq!(volume.authority.machine.expired_at(), None);
        }
    }
}

/// NO-HOLDER-HOLD: a periodic Report after the fencing boundary that shows nobody holding, the own pair registered
/// without holding or no reservation, beside the own pair and the pairs of the authority's last volume-record read,
/// withdraws the tenure with `Cause::Unheld` and no flip request: a registration that ended without a preempt shows
/// no volume loss. An unrecorded registrant the cached set omits, a standby enrolled after the last owner poll,
/// withdraws the same way inside its deferral window and stays pending for the owner's poll. A second record of the
/// own pair fails the Report's identity check at parse, before either hold is judged, and withdraws with the
/// `DuplicateOwnRecord` trigger and the flip naming the tenure's own `(g, owner, E)`. An authority with no recorded set
/// judges the hold over the own pair alone after the boundary: an own-only Report withdraws with `Cause::Unheld`, and a
/// non-holding registrant beside it keeps the Report trigger with the flip and nothing pending.
#[test]
fn nobody_holding_beside_recorded_registrants_withdraws_with_no_flip() {
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, Registrant};
    use crate::failover::serving::ReportTrigger;
    let unknown = crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new([0x44; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((9 << 32) | 9).unwrap(),
    };
    // (rtype, extra registrant: 0 foreign(), 1 unknown, 2 a second own record, 3 none; the authority's recorded set
    // holds foreign(), or the authority has none)
    let rows = [(2, 0), (0, 0), (2, 1), (0, 1), (0, 2), (2, 3), (0, 3)]
        .map(|(rtype, extra)| (rtype, extra, true))
        .into_iter()
        .chain([(2, 3, false), (0, 3, false), (2, 0, false), (0, 0, false)]);
    for (rtype, extra, recorded) in rows {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = recorded.then(|| Box::new([foreign()]) as Box<[_]>);
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut volume, &control, 64);
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving),
            "the gate passed"
        );
        let reports = registry.borrow().log.len();
        {
            let mut registry = registry.borrow_mut();
            registry.rtype = rtype;
            for entry in &mut registry.entries {
                entry.holder = false;
            }
            let own = registry.entries[0].pair;
            if extra < 3 {
                registry.entries.push(Registrant {
                    cntlid: 20,
                    holder: false,
                    pair: [foreign(), unknown, own][extra],
                });
            }
        }
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 8);
        assert!(
            registry.borrow().log.len() > reports,
            "a periodic Report went out"
        );
        let trigger = |refusal| Cause::Report(ReportTrigger::new(refusal).unwrap());
        let expected = match (extra, recorded, rtype) {
            (2, ..) => (trigger(NotSole::DuplicateOwnRecord), Some(target)),
            (0, false, 2) => (trigger(NotSole::ForeignRegistrant), Some(target)),
            (0, false, _) => (trigger(NotSole::ReservationType), Some(target)),
            _ => (Cause::Unheld, None),
        };
        let report = volume.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, Some(expected.0), expected.1),
            "rtype {rtype}, extra registrant {extra}, recorded set {recorded}"
        );
        assert_eq!(
            report.pending,
            extra == 1,
            "rtype {rtype}, extra registrant {extra}, recorded set {recorded}"
        );
        assert_eq!(
            report.own_records,
            Some(if extra == 2 { 2 } else { 1 }),
            "rtype {rtype}, extra registrant {extra}, recorded set {recorded}"
        );
        let unheld = expected.0 == Cause::Unheld;
        assert_eq!(
            report.hold,
            if unheld {
                super::HoldState::Held
            } else {
                super::HoldState::Clear
            },
            "rtype {rtype}, extra registrant {extra}, recorded set {recorded}"
        );
        // Nobody holding refuses the judgment: a second own record first, then a type other than 2, then a
        // registrant outside the recorded pairs, and otherwise the missing holder.
        let judgment = match (extra, rtype, recorded) {
            (2, ..) => NotSole::DuplicateOwnRecord,
            (_, 0, _) => NotSole::ReservationType,
            (1, ..) | (0, _, false) => NotSole::ForeignRegistrant,
            _ => NotSole::NotHolder,
        };
        assert_eq!(
            report.registrants,
            Some(super::RegistrantJudgment::Refused(judgment)),
            "rtype {rtype}, extra registrant {extra}, recorded set {recorded}"
        );
    }
}

/// A pair outside the recorded pairs that two controllers register fills two adjacent Report entries and takes one
/// deferral, anchored at the first Report that listed it; the next Report finds that deferral and adds none.
#[test]
fn a_pair_listed_under_two_controllers_takes_one_deferral() {
    use super::gate_fixture::{arena, attach_reserving, foreign, own};
    use crate::failover::evidence::Registrant;
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let mut authority = super::ServingAuthority::fixture();
    authority.recorded = Some(Box::new([own()]));
    let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut dev, &control, 64);
    for cntlid in [20, 21] {
        registry.borrow_mut().entries.push(Registrant {
            cntlid,
            holder: false,
            pair: foreign(),
        });
    }
    for now in [1_000, 2_000] {
        let reports = registry.borrow().log.len();
        time.set(now);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        assert!(registry.borrow().log.len() > reports, "at {now}");
        assert_eq!(dev.authority.pending, [(foreign(), 1_000)], "at {now}");
        let report = dev.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip, report.pending),
            (None, None, true),
            "at {now}"
        );
    }
}

/// Deferrals that two Reports anchor are kept in key order, each with the submission time of the first Report that
/// listed its pair. A pair's window runs from its own anchor: the Report submitted one window after the earlier
/// anchor withdraws with `Cause::Unverified` and no flip request while the later pair is inside its window
/// (LAPSE-UNVERIFIED); every pair stays deferred, and a pair that Report lists first takes its anchor there.
#[test]
fn deferrals_from_two_reports_keep_key_order_and_their_own_anchors() {
    use super::gate_fixture::{ZeroClock, arena, attach_reserving, limits, own};
    use crate::failover::bounds::Bounds;
    use crate::failover::evidence::{Pair, Registrant};
    use crate::failover::identity::{Exhid, Key};
    use crate::failover::serving::Machine;
    let unrecorded = |tag: u8, key: u64| Pair {
        exhid: Exhid::new([tag; 16]).unwrap(),
        key: Key::decode(key).unwrap(),
    };
    let (low, high) = (
        unrecorded(0x31, (2 << 32) | 1),
        unrecorded(0x32, (3 << 32) | 1),
    );
    let registrant = |cntlid, pair| Registrant {
        cntlid,
        holder: false,
        pair,
    };
    let bounds = Bounds::new(limits().registrants(), 1, 1_000, 100, 100, 0).unwrap();
    let session = crate::storage::next_session();
    let mut authority = super::ServingAuthority::new(
        bounds,
        Machine::issued(bounds, &session, own()),
        Box::new(ZeroClock),
        session,
    );
    authority.recorded = Some(Box::new([own()]));
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut dev, &control, 64);
    let mut report_at = |now: u64, added: Option<Registrant>| {
        registry.borrow_mut().entries.extend(added);
        let reports = registry.borrow().log.len();
        time.set(now);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        assert!(registry.borrow().log.len() > reports, "at {now}");
        let report = dev.authority_report();
        (
            dev.authority.pending.clone(),
            report.withdrawal,
            report.flip,
        )
    };
    assert_eq!(
        report_at(1_000, Some(registrant(20, high))),
        (vec![(high, 1_000)], None, None)
    );
    assert_eq!(
        report_at(1_500, Some(registrant(21, low))),
        (vec![(low, 1_500), (high, 1_000)], None, None)
    );
    let mid = unrecorded(0x33, (2 << 32) | 5);
    assert_eq!(
        report_at(2_000, Some(registrant(22, mid))),
        (
            vec![(low, 1_500), (mid, 2_000), (high, 1_000)],
            Some(Cause::Unverified),
            None
        ),
        "the lapsing Report keeps the newcomer it anchors, in key order"
    );
}

/// A standby that enrolls and registers after the tenure's activation keeps the owner serving: each periodic Report
/// before any owner poll certifies, renews the serving window and marks the authority pending. An owner poll replaces
/// the recorded pairs from its volume record and drops the deferral of each pair that record enrolls. Listing both instances with the standby unbound
/// retires `Attachment(Foreign)`; with the standby bound as a peer, a record that enrolls the standby's pair
/// continues and the next Report admits the registrant with nothing pending, and a record without that pair retires
/// with the Report trigger.
#[test]
fn an_owner_poll_admits_a_standby_enrolled_after_activation() {
    use super::gate_fixture::{arena, attach_reserving, foreign, own};
    use crate::failover::attachments::{InstanceId, Mismatch, Peer};
    use crate::failover::evidence::{NotSole, Registrant};
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{enrolled, listed, owner, report_of, serving, volume};
    use crate::failover::records::{EventKind, Host, VolumeState};
    use crate::failover::retire::{Target, Trigger};
    use crate::failover::serving::MetadataKind;
    let holder = owner();
    let standby = Host::new(holder.host.get() + 100).unwrap();
    let standby_instance = InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap();
    let peers = [Peer {
        host: standby,
        instance: standby_instance,
    }];
    let mut attached = volume(VolumeState::Active, holder.host);
    attached.push(EventKind::Attach, standby, 2);
    let admitted = enrolled(
        &attached,
        &[(holder.host, own(), 0), (standby, foreign(), 1)],
    );
    let unenrolled = enrolled(&attached, &[(holder.host, own(), 0)]);
    let registrant = Registrant {
        cntlid: 20,
        holder: false,
        pair: foreign(),
    };
    for record in [&admitted, &unenrolled] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([own()]));
        let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &control, 64);
        assert!(matches!(
            dev.authority_state(),
            State::Recovering | State::Serving
        ));
        registry.borrow_mut().entries.push(registrant);
        for (round, now) in [1_000, 2_000].into_iter().enumerate() {
            let reports = registry.borrow().log.len();
            time.set(now);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            assert!(registry.borrow().log.len() > reports, "round {round}");
            let report = dev.authority_report();
            assert!(matches!(report.state, State::Recovering | State::Serving));
            assert_eq!(
                (report.withdrawal, report.flip, report.pending),
                (None, None, true),
                "round {round}"
            );
            assert!(
                dev.metadata_authorized(MetadataKind::CheckpointRoot),
                "round {round}: the pending Report renews the window"
            );
            assert_eq!(
                dev.authority.machine.window_start(),
                Some(now),
                "round {round}"
            );
            assert_eq!(dev.authority.machine.expired_at(), None, "round {round}");
        }
        let shard = serving();
        let both = listed(&[holder.instance.as_str(), standby_instance.as_str()]);
        let entries = [
            Registrant {
                cntlid: 1,
                holder: true,
                pair: own(),
            },
            registrant,
        ];
        let reads = Reads {
            shard: Some(&shard),
            volume: Some(record),
            listed: Some(&both),
            peers: &[],
        };
        let target = Target::of(&shard);
        let Verdict::Retire(unbound) = dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report_of(&entries)),
            &reads,
            dev.serving_sample(),
        ) else {
            panic!("an unbound standby's listing retires");
        };
        assert_eq!(
            unbound.trigger(),
            &Trigger::Attachment(Mismatch::Foreign(standby_instance.as_str().to_owned()))
        );
        let reads = Reads {
            peers: &peers,
            ..reads
        };
        let verdict = dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report_of(&entries)),
            &reads,
            dev.serving_sample(),
        );
        assert_eq!(
            dev.authority_report().pending,
            !std::ptr::eq(record, &admitted),
            "the poll drops the deferral of a pair its record enrolls and keeps the others"
        );
        if std::ptr::eq(record, &admitted) {
            assert_eq!(verdict, Verdict::Continue);
            time.set(3_000);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            let report = dev.authority_report();
            assert!(matches!(report.state, State::Recovering | State::Serving));
            assert_eq!(
                (report.withdrawal, report.flip, report.pending),
                (None, None, false)
            );
            assert!(dev.metadata_authorized(MetadataKind::CheckpointRoot));
            assert_eq!(dev.authority.machine.expired_at(), None);
            // The standby the poll enrolled becomes the sole holder: the next Report holds on the recorded pairs the
            // poll refreshed and requests no flip.
            for entry in &mut registry.borrow_mut().entries {
                entry.holder = entry.pair == foreign();
            }
            time.set(4_000);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            let report = dev.authority_report();
            assert_eq!(
                (report.state, report.withdrawal, report.flip),
                (
                    State::Withdrawn,
                    Some(crate::failover::serving::Cause::RecordedHolder),
                    None
                ),
                "the refreshed recorded pairs admit the hold"
            );
        } else {
            let Verdict::Retire(retirement) = verdict else {
                panic!("a record without the standby's pair retires: {verdict:?}");
            };
            assert_eq!(
                retirement.trigger(),
                &Trigger::Report(NotSole::ForeignRegistrant)
            );
        }
    }
}

/// ROLE-BOUND after a successor observation: an owner poll without a shard read retires on a listing with an
/// attachment outside the desired state after a deposing status, and is `Deposed` once the authority has observed a
/// later tenure, so the poll requests no retirement naming the deposed `(g, owner, E)`.
#[test]
fn an_owner_poll_after_a_successor_observation_is_deposed() {
    use super::gate_fixture::{arena, attach_reserving, own};
    use crate::failover::evidence::Registrant;
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{listed, owner, report_of, serving, volume};
    use crate::failover::records::VolumeState;
    use crate::failover::retire::Target;
    use crate::failover::serving::Deposing;
    let holder = owner();
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut dev, control, _registry) =
        attach_reserving(&storage, &arena, super::ServingAuthority::fixture());
    super::gate_fixture::ticks(&mut dev, &control, 64);
    let target = Target::of(&serving());
    let sole = [Registrant {
        cntlid: 1,
        holder: true,
        pair: own(),
    }];
    let report = report_of(&sole);
    let record = volume(VolumeState::Active, holder.host);
    let stray = listed(&[holder.instance.as_str(), "i-0ccccccccccccccc0"]);
    let reads = Reads {
        shard: None,
        volume: Some(&record),
        listed: Some(&stray),
        peers: &[],
    };
    dev.authority_event(Event::Withdraw(Cause::Status(Deposing::Conflict)));
    let verdict = dev.owner_poll(
        &holder,
        target,
        own(),
        Ok(&report),
        &reads,
        dev.serving_sample(),
    );
    assert!(
        matches!(verdict, Verdict::Retire(_)),
        "before any successor observation the listing retires: {verdict:?}"
    );
    dev.authority_event(Event::Withdraw(Cause::Flipped));
    assert_eq!(
        dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report),
            &reads,
            dev.serving_sample()
        ),
        Verdict::Deposed,
        "after the successor observation the poll is deposed"
    );
    assert_eq!(dev.authority_report().flip, None);
}

/// TransferRetainsVolume: if `Cause::Planned` withdrew the machine first, an owner poll over a listing with an
/// attachment outside the desired state returns `Withdraw`, and the authority reports no flip. The same poll retires
/// after `Cause::Status(Deposing::Conflict)`, also when `Cause::Planned` follows it. A successor observation after
/// the planned exit deposes the poll.
#[test]
fn an_owner_poll_after_a_planned_withdrawal_requests_no_retirement() {
    use super::gate_fixture::{arena, attach_reserving, own};
    use crate::failover::evidence::Registrant;
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{listed, owner, report_of, volume};
    use crate::failover::records::VolumeState;
    use crate::failover::serving::Deposing;
    let holder = owner();
    let sole = [Registrant {
        cntlid: 1,
        holder: true,
        pair: own(),
    }];
    let report = report_of(&sole);
    let record = volume(VolumeState::Active, holder.host);
    let retired = volume(VolumeState::Retired, holder.host);
    let stray = listed(&[holder.instance.as_str(), "i-0ccccccccccccccc0"]);
    let alone = listed(&[holder.instance.as_str()]);
    let reads = Reads {
        shard: None,
        volume: Some(&record),
        listed: Some(&stray),
        peers: &[],
    };
    let status = Cause::Status(Deposing::Conflict);
    for (withdrawals, retires) in [
        (&[Cause::Planned][..], false),
        (&[status][..], true),
        (&[status, Cause::Planned][..], true),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let target = authority.session().target();
        let (mut dev, control, _registry) = attach_reserving(&storage, &arena, authority);
        super::gate_fixture::ticks(&mut dev, &control, 64);
        for cause in withdrawals {
            dev.authority_event(Event::Withdraw(*cause));
        }
        assert_eq!(
            dev.authority_report().withdrawal,
            withdrawals.first().copied()
        );
        let verdict = dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report),
            &reads,
            dev.serving_sample(),
        );
        if retires {
            let Verdict::Retire(retirement) = verdict else {
                panic!("{withdrawals:?}: the listing retires: {verdict:?}");
            };
            assert_eq!(retirement.target, target, "{withdrawals:?}");
        } else {
            assert_eq!(
                verdict,
                Verdict::Withdraw,
                "{withdrawals:?}: the planned exit keeps the volume"
            );
            assert_eq!(dev.authority_report().flip, None);
            assert!(!dev.authority.machine.superseded());
            let clean = Reads {
                listed: Some(&alone),
                ..reads
            };
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    Ok(&report),
                    &clean,
                    dev.serving_sample()
                ),
                Verdict::Unobserved,
                "a clean poll without the shard read passes through"
            );
            let deposing = Reads {
                volume: Some(&retired),
                ..reads
            };
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    Ok(&report),
                    &deposing,
                    dev.serving_sample()
                ),
                Verdict::Deposed,
                "a retired volume record deposes the planned tenure"
            );
            dev.authority_event(Event::Withdraw(Cause::Flipped));
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    Ok(&report),
                    &reads,
                    dev.serving_sample()
                ),
                Verdict::Deposed,
                "after the successor observation the poll is deposed"
            );
        }
    }
}

/// RECORDED-PAIRS-FOLLOW-READS without allocation: an owner poll whose volume record holds the authority's recorded
/// pairs keeps them and allocates nothing, a record that ends the standby's attach keeps its pair recorded, and the
/// standby's pair holding at the next serving Report then withdraws with `RecordedHolder` and no flip request.
#[test]
fn an_owner_poll_replaces_the_recorded_pairs_only_when_its_volume_record_changes_them() {
    use super::gate_fixture::{arena, attach_reserving, foreign, own};
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::evidence::Registrant;
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{enrolled, listed, owner, report_of, serving, volume};
    use crate::failover::records::{EventKind, Host, VolumeState};
    use crate::failover::retire::Target;
    let holder = owner();
    let standby = Host::new(holder.host.get() + 100).unwrap();
    let peers = [Peer {
        host: standby,
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
    }];
    let mut attached = volume(VolumeState::Active, holder.host);
    attached.push(EventKind::Attach, standby, 2);
    let record = enrolled(
        &attached,
        &[(holder.host, own(), 0), (standby, foreign(), 1)],
    );
    let mut detached = record.clone();
    detached.push(EventKind::Detach, standby, 2);
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let mut authority = super::ServingAuthority::fixture();
    authority.recorded = Some(Box::new([own()]));
    let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut dev, &control, 64);
    let shard = serving();
    let target = Target::of(&shard);
    let own_entry = Registrant {
        cntlid: 1,
        holder: true,
        pair: own(),
    };
    let entries = [
        own_entry,
        Registrant {
            cntlid: 20,
            holder: false,
            pair: foreign(),
        },
    ];
    let both = listed(&[holder.instance.as_str(), peers[0].instance.as_str()]);
    let reads = Reads {
        shard: Some(&shard),
        volume: Some(&record),
        listed: Some(&both),
        peers: &peers,
    };
    let report = report_of(&entries);
    assert_eq!(
        dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report),
            &reads,
            dev.serving_sample()
        ),
        Verdict::Continue
    );
    let pairs =
        |dev: &super::Volume<'_, '_, _, _>| dev.authority.recorded.as_deref().map(<[_]>::to_vec);
    assert_eq!(pairs(&dev), Some(record.recorded_pairs()));
    let allocations = crate::instrument::allocations();
    assert_eq!(
        dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report),
            &reads,
            dev.serving_sample()
        ),
        Verdict::Continue
    );
    assert_eq!(
        crate::instrument::allocations(),
        allocations,
        "a poll whose record matches the held pairs allocates nothing"
    );
    let alone = listed(&[holder.instance.as_str()]);
    let sole = [own_entry];
    let report = report_of(&sole);
    let reads = Reads {
        volume: Some(&detached),
        listed: Some(&alone),
        ..reads
    };
    assert_eq!(
        dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report),
            &reads,
            dev.serving_sample()
        ),
        Verdict::Continue
    );
    assert_eq!(
        pairs(&dev),
        Some(record.recorded_pairs()),
        "the detached standby stays recorded"
    );
    registry.borrow_mut().entries.push(Registrant {
        cntlid: 20,
        holder: true,
        pair: foreign(),
    });
    for entry in &mut registry.borrow_mut().entries {
        entry.holder = entry.pair == foreign();
    }
    time.set(1_000);
    super::gate_fixture::ticks(&mut dev, &control, 8);
    let report = dev.authority_report();
    assert_eq!(
        (report.state, report.withdrawal, report.flip),
        (
            State::Withdrawn,
            Some(crate::failover::serving::Cause::RecordedHolder),
            None
        ),
        "a holder recorded for an ended attach holds with no flip request"
    );
}

/// HOLD-UNDER-NAMED-SHARD at the owner's poll: a volume record that names another shard than the serving session's
/// brings no pair into the authority's recorded pairs, beside a shard read and beside a shard read that returned no
/// value. The poll over both records retires on the name; the poll with no shard read observes nothing. The
/// controls hold the two rules the refresh keeps: the same record with no shard named, as a shard's first volume
/// has it, and with the session's own shard named replaces the held pair with the record's two, beside either
/// shard read, and a poll whose volume read returned no value keeps the held pair.
#[test]
fn an_owner_poll_takes_no_pair_of_a_volume_record_that_names_another_shard() {
    use super::gate_fixture::{arena, attach_reserving, foreign, own};
    use crate::failover::attachments::{InstanceId, Peer};
    use crate::failover::evidence::Registrant;
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{
        enrolled, listed, owner, report_of, retired, serving, volume,
    };
    use crate::failover::records::{EventKind, Host, ShardRecord, VolumeRecord, VolumeState};
    use crate::failover::retire::{Role, Target, Trigger};
    use crate::net::ownership::Shard;
    let holder = owner();
    let standby = Host::new(holder.host.get() + 100).unwrap();
    let peers = [Peer {
        host: standby,
        instance: InstanceId::new("i-0bbbbbbbbbbbbbbb0").unwrap(),
    }];
    let mut attached = volume(VolumeState::Active, holder.host);
    attached.push(EventKind::Attach, standby, 2);
    let record = enrolled(
        &attached,
        &[(holder.host, own(), 0), (standby, foreign(), 1)],
    );
    let entries = [
        Registrant {
            cntlid: 1,
            holder: true,
            pair: own(),
        },
        Registrant {
            cntlid: 20,
            holder: false,
            pair: foreign(),
        },
    ];
    let both = listed(&[holder.instance.as_str(), peers[0].instance.as_str()]);
    let report = report_of(&entries);
    // One poll of a tenure that holds the own pair alone, over the record under the name `named` gives it: the
    // verdict, the pairs the authority holds behind it, and the target the poll judged.
    type Name = fn(Shard) -> Option<Shard>;
    let polled = |named: Name, shard_read: bool, volume_read: bool| {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([own()]));
        let (mut dev, control, _registry) = attach_reserving(&storage, &arena, authority);
        dev.set_serving_clock(Box::new(Clock(Rc::new(Cell::new(0)))));
        super::gate_fixture::ticks(&mut dev, &control, 64);
        let session = dev.tenure().shard();
        let shard = ShardRecord {
            shard: session,
            ..serving()
        };
        let target = Target::of(&shard);
        let read = VolumeRecord {
            shard: named(session),
            ..record.clone()
        };
        let reads = Reads {
            shard: shard_read.then_some(&shard),
            volume: volume_read.then_some(&read),
            listed: Some(&both),
            peers: &peers,
        };
        let verdict = dev.owner_poll(
            &holder,
            target,
            own(),
            Ok(&report),
            &reads,
            dev.serving_sample(),
        );
        let pairs = dev.authority.recorded.as_deref().map(<[_]>::to_vec);
        (verdict, pairs, target)
    };
    let (unnamed, own_name, another): (Name, Name, Name) =
        (|_| None, Some, |session| Shard::new(session.get() + 1));
    let (held, full) = (Some(vec![own()]), Some(record.recorded_pairs()));
    assert_ne!(held, full, "the record holds a pair the authority lacks");
    for shard_read in [true, false] {
        let clean = match shard_read {
            true => Verdict::Continue,
            false => Verdict::Unobserved,
        };
        let rows: [(Name, &str, Verdict); 2] = [
            (unnamed, "no shard", Verdict::Deposed),
            (own_name, "the session's shard", clean),
        ];
        for (kept, name, judged) in rows {
            let (verdict, pairs, _) = polled(kept, shard_read, true);
            assert_eq!(
                (verdict, pairs),
                (judged, full.clone()),
                "naming {name}, shard read {shard_read}: the record's pairs replace the held one"
            );
        }
        let (verdict, pairs, _) = polled(unnamed, shard_read, false);
        assert_eq!(
            (verdict, pairs),
            (Verdict::Unobserved, held.clone()),
            "shard read {shard_read}: a volume read that returned no value keeps the held pair"
        );
        let (verdict, pairs, target) = polled(another, shard_read, true);
        let refused = match shard_read {
            true => retired(&holder, Role::Active, target, Trigger::VolumeState),
            false => Verdict::Unobserved,
        };
        assert_eq!(
            (verdict, pairs),
            (refused, held.clone()),
            "shard read {shard_read}: another shard's name brings no pair in"
        );
    }
}

/// A non-holding registrant whose recorded pair pins its host's live attach reads `Recorded`. Once the owner poll's
/// volume record ends that attach, by a detach event or by the entry's ended mark, the next Report reads `Ended`.
/// Those Reports also list a second standby's recorded pair under its own derived key, which sorts between the own
/// pair's key and the first standby's legacy key: the label reads `Ended` when either standby's attach ends, with the
/// other one live, and `Recorded` while both are live. A last Report, once both standbys' registrations are gone,
/// lists the own pair alone and reads `Sole` beside a record that still ends an attach. Each judgment reads the same
/// while the tenure recovers and while it serves, the state the `registrant-ended` alarm row filters on, and the
/// entry labels of the `Ended` and `Sole` Reports are that row's control values.
#[test]
fn a_registrant_recorded_for_an_ended_attach_reads_ended() {
    for state in [State::Recovering, State::Serving] {
        ended_registrant_rounds(state);
    }
}

/// Passes the attach gate, which leaves the tenure `Recovering`, moves it to `state`, and reads one Report a round:
/// the volume record of the round's owner poll decides which standby's attach ended, and the last round's Report
/// lists the own pair alone.
fn ended_registrant_rounds(state: State) {
    use super::gate_fixture::{arena, attach_reserving, foreign, own};
    use crate::failover::evidence::{Pair, Registrant};
    use crate::failover::identity::Exhid;
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{enrolled, listed, owner, report_of, serving, volume};
    use crate::failover::records::{EventKind, Host, VolumeState};
    use crate::failover::report::Registrants;
    use crate::failover::report::alarm_tests::controls;
    use crate::failover::retire::Target;
    use crate::failover::serving::Readiness;
    let holder = owner();
    let standby = Host::new(holder.host.get() + 100).unwrap();
    let kept_host = Host::new(holder.host.get() + 101).unwrap();
    let mut attached = volume(VolumeState::Active, holder.host);
    attached.push(EventKind::Attach, standby, 2);
    let kept_seq = attached.push(EventKind::Attach, kept_host, 2).unwrap();
    let kept = Pair {
        exhid: Exhid::new([3; 16]).unwrap(),
        key: crate::failover::records::attachment_key(kept_seq).unwrap(),
    };
    assert!(own().key < kept.key && kept.key < foreign().key);
    let live = enrolled(
        &attached,
        &[
            (holder.host, own(), 0),
            (standby, foreign(), 1),
            (kept_host, kept, 2),
        ],
    );
    let mut detached = live.clone();
    detached.push(EventKind::Detach, standby, 2);
    let mut marked = live.clone();
    marked.events[1].kind = EventKind::Ended;
    let mut kept_ended = live.clone();
    kept_ended.events[2].kind = EventKind::Ended;
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let mut authority = super::ServingAuthority::fixture();
    authority.recorded = Some(Box::new([own()]));
    let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut dev, &control, 64);
    if state == State::Serving {
        let token = dev.serving_token().expect("the gate passed");
        dev.authority_event(Event::Readiness(Readiness::ReadReady { token }));
    }
    registry.borrow_mut().entries.extend([
        Registrant {
            cntlid: 20,
            holder: false,
            pair: foreign(),
        },
        Registrant {
            cntlid: 21,
            holder: false,
            pair: kept,
        },
    ]);
    let shard = serving();
    let target = Target::of(&shard);
    let sole = [Registrant {
        cntlid: 1,
        holder: true,
        pair: own(),
    }];
    let alone = listed(&[holder.instance.as_str()]);
    for (round, (record, judgment)) in [
        (&live, super::RegistrantJudgment::Recorded),
        (&detached, super::RegistrantJudgment::Ended),
        (&live, super::RegistrantJudgment::Recorded),
        (&marked, super::RegistrantJudgment::Ended),
        (&live, super::RegistrantJudgment::Recorded),
        (&kept_ended, super::RegistrantJudgment::Ended),
        (&kept_ended, super::RegistrantJudgment::Sole),
    ]
    .into_iter()
    .enumerate()
    {
        if judgment == super::RegistrantJudgment::Sole {
            // Both standbys' registrations are gone, so the Report lists the own pair alone.
            (registry.borrow_mut().entries).retain(|entry| entry.pair == own());
        }
        let reads = Reads {
            shard: Some(&shard),
            volume: Some(record),
            listed: Some(&alone),
            peers: &[],
        };
        let poll = |dev: &mut super::Volume<'_, '_, _, _>| {
            dev.owner_poll(
                &holder,
                target,
                own(),
                Ok(&report_of(&sole)),
                &reads,
                dev.serving_sample(),
            )
        };
        assert_eq!(poll(&mut dev), Verdict::Continue, "round {round}");
        let allocations = crate::instrument::allocations();
        assert_eq!(poll(&mut dev), Verdict::Continue, "round {round}");
        assert_eq!(
            crate::instrument::allocations(),
            allocations,
            "round {round}: a poll whose record matches the held pairs allocates nothing"
        );
        time.set(1_000 * (round as u64 + 1));
        super::gate_fixture::ticks(&mut dev, &control, 8);
        let report = dev.authority_report();
        assert_eq!(
            (report.state, report.registrants),
            (state, Some(judgment)),
            "round {round}"
        );
        assert_eq!(
            (report.withdrawal, report.flip, report.pending),
            (None, None, false),
            "round {round}"
        );
        let label = report.registrants.map(Registrants::from);
        match judgment {
            super::RegistrantJudgment::Ended => {
                assert_eq!(label, controls::registrant_ended().fault, "round {round}")
            }
            super::RegistrantJudgment::Sole => {
                assert_eq!(label, controls::registrant_ended().clean, "round {round}")
            }
            super::RegistrantJudgment::Recorded | super::RegistrantJudgment::Refused(_) => {}
        }
    }
}

/// The label's second case: a non-holding registrant whose pair the volume record no longer holds, under the key of
/// an ended entry, reads `Ended` once an owner poll admits it (`VolumeRecord::admitted`), as a recorded pair of an
/// ended attach does. With the entry still live the record admits no such pair: the poll retires on the foreign
/// registrant's Report and no Report reads `Ended`. The label is an observation of each Report: two Reports, each
/// a new Report command that completes and renews the authority, list the pair and read `Ended` twice from one
/// Register.
#[test]
fn an_unrecorded_registrant_under_an_ended_entry_key_reads_ended() {
    use super::gate_fixture::{arena, attach_reserving, foreign, own};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::identity::{Epoch, Incarnation, Key};
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{enrolled, listed, owner, report_of, serving, volume};
    use crate::failover::records::{EventKind, Host, VolumeState, attachment_key};
    use crate::failover::retire::{Target, Trigger};
    let holder = owner();
    let standby = Host::new(holder.host.get() + 100).unwrap();
    let mut attached = volume(VolumeState::Active, holder.host);
    let seq = attached.push(EventKind::Attach, standby, 2).unwrap();
    let late = Pair {
        key: attachment_key(seq).unwrap(),
        ..foreign()
    };
    let live = enrolled(&attached, &[(holder.host, own(), 0)]);
    let mut ended = live.clone();
    ended.events[1].kind = EventKind::Ended;
    for (record, reads_ended) in [(&live, false), (&ended, true)] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([own()]));
        let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &control, 64);
        let listing = [
            Registrant {
                cntlid: 1,
                holder: true,
                pair: own(),
            },
            Registrant {
                cntlid: 20,
                holder: false,
                pair: late,
            },
        ];
        registry.borrow_mut().entries.push(listing[1]);
        let shard = serving();
        let alone = listed(&[holder.instance.as_str()]);
        let reads = Reads {
            shard: Some(&shard),
            volume: Some(record),
            listed: Some(&alone),
            peers: &[],
        };
        let verdict = dev.owner_poll(
            &holder,
            Target::of(&shard),
            own(),
            Ok(&report_of(&listing)),
            &reads,
            dev.serving_sample(),
        );
        if reads_ended {
            assert_eq!(
                verdict,
                Verdict::Continue,
                "an ended entry's key admits the pair"
            );
        } else {
            let Verdict::Retire(retirement) = verdict else {
                panic!("a live entry's key admits no unrecorded pair: {verdict:?}");
            };
            assert_eq!(
                *retirement.trigger(),
                Trigger::Report(NotSole::ForeignRegistrant),
                "the poll retires on the foreign registrant"
            );
        }
        let expected = if reads_ended {
            super::RegistrantJudgment::Ended
        } else {
            super::RegistrantJudgment::Refused(NotSole::ForeignRegistrant)
        };
        for report in 1..=2 {
            let before = registry.borrow().reports();
            time.set(1_000 * report);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            assert!(
                registry.borrow().reports() > before,
                "Report {report} is a new Report command"
            );
            let judged = dev.authority_report();
            assert_eq!(
                judged.report_age_us,
                Some(0),
                "Report {report} completed and was judged at its own submission"
            );
            assert_eq!(judged.registrants, Some(expected), "Report {report}");
        }
        if reads_ended {
            // A refusal takes precedence over the label: a second non-holding pair that no read admitted, listed
            // beside the admitted ended pair, reads foreign-registrant on the next Report.
            let stranger = Pair {
                key: Key::new(Epoch::new(3).unwrap(), Incarnation::new(1).unwrap()),
                ..late
            };
            registry.borrow_mut().entries.push(Registrant {
                cntlid: 21,
                holder: false,
                pair: stranger,
            });
            let before = registry.borrow().reports();
            time.set(3_000);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            assert!(registry.borrow().reports() > before);
            let judged = dev.authority_report();
            assert_eq!(judged.report_age_us, Some(0));
            assert_eq!(
                judged.registrants,
                Some(super::RegistrantJudgment::Refused(
                    NotSole::ForeignRegistrant
                )),
                "an unadmitted registrant beside the admitted ended one"
            );
        }
    }
}

/// SERVING-DEFERS-UNRECORDED is bounded per pair by one serving window from the first Report that listed it: Reports
/// submitted before it ends certify, each renewing the window from its own submission, a Report without the pair
/// keeps its start, and an owner poll without a volume record, or with a record of another volume, keeps it too. A
/// second unrecorded pair first listed later takes its own window, so the first Report at or past the first pair's
/// end that lists it withdraws with `Cause::Unverified` and no flip request (LAPSE-UNVERIFIED). A Report on which
/// nobody holds beside an unrecorded registrant inside its window withdraws at once under NO-HOLDER-HOLD with
/// `Cause::Unheld`, no flip request and the pair kept pending for the owner's poll to judge. The deferral holds at
/// most `N_reg` pairs: a Report whose new pair would be the ninth under `N_reg = 8` withdraws at once with
/// `ForeignRegistrant` and the tenure's flip, inside every window, and each tick allocates nothing throughout.
#[test]
fn an_unrecorded_registrant_withdraws_after_one_window_or_without_the_own_holding() {
    use super::gate_fixture::{arena, attach_reserving, foreign, limits, own};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::poll::Reads;
    use crate::failover::poll_tests::{owner, serving, volume};
    use crate::failover::records::{VolumeId, VolumeState};
    use crate::failover::retire::Target;
    use crate::failover::serving::{Machine, MetadataKind, ReportTrigger};
    const WINDOW: u64 = 10_000;
    let second = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        ..foreign()
    };
    let second = Pair {
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
        ..second
    };
    // Nine distinct unrecorded pairs, one more than the fixture's `N_reg`.
    let crowd: Vec<Pair> = (0..9u8)
        .map(|at| Pair {
            exhid: crate::failover::identity::Exhid::new([10 + at; 16]).unwrap(),
            key: crate::failover::identity::Key::decode((2 << 32) | (10 + u64::from(at))).unwrap(),
        })
        .collect();
    assert_eq!(limits().registrants(), 8);
    // (time, listed pairs, poll without a record before the Report, the Report certifies)
    type Round<'r> = (u64, &'r [Pair], bool, bool);
    let holding: &[Round<'_>] = &[
        (1_000, &[foreign()], false, true),
        (5_000, &[], true, true),
        (9_000, &[foreign(), second], false, true),
        (10_900, &[second], true, true),
        (11_000, &[second], false, true),
        (11_100, &[foreign(), second], false, false),
    ];
    let unheld: &[Round<'_>] = &[(1_000, &[foreign()], false, false)];
    let capped: &[Round<'_>] = &[
        (1_000, &crowd[..7], false, true),
        (2_000, &crowd[7..8], false, true),
        (3_000, &crowd[8..9], false, false),
    ];
    // A Report at the first anchors' window end relists one of them beside a ninth pair: the list overflows and
    // keeps its trigger and flip, lapse or not.
    let relisted = [crowd[0], crowd[8]];
    let overflowing: &[Round<'_>] = &[
        (1_000, &crowd[..7], false, true),
        (2_000, &crowd[7..8], false, true),
        (1_000 + WINDOW, &relisted, false, false),
    ];
    // (the own pair holds, the withdrawing Report lapses a deferral rather than overflowing the list, rounds)
    for (own_holds, lapses, rounds) in [
        (true, true, holding),
        (false, false, unheld),
        (true, false, capped),
        (true, false, overflowing),
    ] {
        let fixture = super::ServingAuthority::fixture();
        let bounds = crate::failover::bounds::Bounds::new(
            limits().registrants(),
            1,
            WINDOW,
            limits().report_timeout(),
            100,
            0,
        )
        .unwrap();
        let session = fixture.session;
        let mut authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(super::gate_fixture::ZeroClock),
            session,
        );
        authority.recorded = Some(Box::new([own()]));
        let target = authority.session().target();
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &control, 64);
        assert!(matches!(
            dev.authority_state(),
            State::Recovering | State::Serving
        ));
        registry.borrow_mut().entries[0].holder = own_holds;
        let other = crate::failover::records::VolumeRecord {
            volume: VolumeId::new("vol-0b").unwrap(),
            ..volume(VolumeState::Active, owner().host)
        };
        for (round, &(now, listed, poll, certifies)) in rounds.iter().enumerate() {
            {
                let mut registry = registry.borrow_mut();
                registry.entries.truncate(1);
                for (at, pair) in listed.iter().enumerate() {
                    registry.entries.push(Registrant {
                        cntlid: 20 + at as u16,
                        holder: false,
                        pair: *pair,
                    });
                }
            }
            if poll {
                let shard = serving();
                for volume in [None, Some(&other)] {
                    let reads = Reads {
                        shard: Some(&shard),
                        volume,
                        listed: None,
                        peers: &[],
                    };
                    let verdict = dev.owner_poll(
                        &owner(),
                        Target::of(&shard),
                        own(),
                        Err(crate::storage::PolledRefusal::UNREADABLE),
                        &reads,
                        dev.serving_sample(),
                    );
                    assert_eq!(
                        verdict,
                        crate::failover::poll::Verdict::Unobserved,
                        "round {round}"
                    );
                    assert!(
                        dev.authority_report().pending,
                        "round {round}: an unread poll keeps the deferral"
                    );
                }
            }
            time.set(now);
            let mut out = Vec::with_capacity(16);
            for _ in 0..8 {
                control.tick(64);
                let allocations = crate::instrument::allocations();
                let _ = dev.poll_storage(0, &mut out);
                assert_eq!(
                    crate::instrument::allocations(),
                    allocations,
                    "round {round}: the tick allocates nothing while a pair is deferred"
                );
                out.clear();
            }
            let report = dev.authority_report();
            if certifies {
                assert_eq!(
                    (report.withdrawal, report.flip, report.pending),
                    (None, None, true),
                    "round {round}"
                );
                assert!(dev.metadata_authorized(MetadataKind::CheckpointRoot));
                let machine = &dev.authority.machine;
                assert_eq!(
                    (machine.window_start(), machine.window_end()),
                    (Some(now), Some(now + WINDOW)),
                    "round {round}: the Report renews the window from its own submission"
                );
                continue;
            }
            assert_eq!(report.state, State::Withdrawn, "round {round}");
            let expected = match (own_holds, lapses) {
                (true, true) => (Some(Cause::Unverified), None),
                (true, false) => (
                    ReportTrigger::new(NotSole::ForeignRegistrant).map(Cause::Report),
                    Some(target),
                ),
                (false, _) => (Some(Cause::Unheld), None),
            };
            assert_eq!((report.withdrawal, report.flip), expected, "round {round}");
            assert!(report.pending, "round {round}");
        }
    }
}

/// The deferral bound caps both serving holds. With `N_reg = 8` unrecorded pairs deferred while the own pair held,
/// a Report whose ninth unrecorded pair stands beside nobody holding (NO-HOLDER-HOLD) or beside the recorded foreign
/// pair holding (RECORDED-HOLDER-HOLD) withdraws with its Report trigger and the flip naming the tenure's own
/// `(g, owner, E)`, serving or after a lapsed deferral withdrew it with `Cause::Unverified` and no flip request, whose
/// kept periodic Report lists the ninth pair beside the hold.
#[test]
fn a_ninth_unrecorded_pair_beside_a_serving_hold_keeps_its_trigger_and_flip() {
    use super::gate_fixture::{arena, attach_reserving, foreign, limits, own};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::serving::{Machine, ReportTrigger};
    const WINDOW: u64 = 10_000;
    let crowd: Vec<Pair> = (0..9u8)
        .map(|at| Pair {
            exhid: crate::failover::identity::Exhid::new([10 + at; 16]).unwrap(),
            key: crate::failover::identity::Key::decode((2 << 32) | (10 + u64::from(at))).unwrap(),
        })
        .collect();
    assert_eq!(limits().registrants(), 8);
    // (the recorded foreign pair holds, the hold, the trigger past the bound, a lapse withdrew the tenure first)
    let rows = [
        (false, Cause::Unheld, NotSole::ForeignRegistrant, false),
        (false, Cause::Unheld, NotSole::ForeignRegistrant, true),
        (true, Cause::RecordedHolder, NotSole::ForeignHolder, false),
        (true, Cause::RecordedHolder, NotSole::ForeignHolder, true),
    ];
    for (foreign_holds, hold, trigger, lapsed) in rows {
        let row = format!("{hold:?} lapsed first {lapsed}");
        let bounds = crate::storage::gate_fixture::bounds_with(limits(), WINDOW, 0);
        let session = super::ServingAuthority::fixture().session;
        let mut authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(super::gate_fixture::ZeroClock),
            session,
        );
        authority.recorded = Some(Box::new([own(), foreign()]));
        let target = authority.session().target();
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &control, 64);
        // The own pair holds alone, or beside the recorded foreign pair, which holds in the recorded-holder rows.
        let list = |listed: &[Pair], own_holds: bool| {
            let mut registry = registry.borrow_mut();
            registry.entries.truncate(1);
            registry.entries[0].holder = own_holds;
            if !own_holds {
                registry.entries.push(Registrant {
                    cntlid: 19,
                    holder: foreign_holds,
                    pair: foreign(),
                });
            }
            for (at, pair) in listed.iter().enumerate() {
                registry.entries.push(Registrant {
                    cntlid: 20 + at as u16,
                    holder: false,
                    pair: *pair,
                });
            }
        };
        list(&crowd[..7], true);
        time.set(1_000);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        list(&crowd[7..8], true);
        time.set(1_500);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        let report = dev.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip, report.pending),
            (None, None, true),
            "{row}: the own pair holds: eight pairs are deferred"
        );
        let mut now = 3_000;
        if lapsed {
            list(&crowd[..1], true);
            time.set(1_000 + WINDOW);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            let report = dev.authority_report();
            assert_eq!(
                (report.state, report.withdrawal, report.flip),
                (State::Withdrawn, Some(Cause::Unverified), None),
                "{row}: the lapse requests no flip"
            );
            now = 2_000 + WINDOW;
        }
        list(&crowd[8..], false);
        time.set(now);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        let report = dev.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (
                State::Withdrawn,
                ReportTrigger::new(trigger).map(Cause::Report),
                Some(target)
            ),
            "{row}: the ninth pair keeps the trigger and the flip"
        );
    }
}

/// SERVING-DEFERS-UNRECORDED bounds the deferral of an unrecorded pair first listed while the own pair held by one
/// serving window, beside the own holder and in both serving holds. Inside the window the own holder certifies, a
/// Report with nobody holding withdraws with `Cause::Unheld`, and one with the recorded foreign pair holding with
/// `Cause::RecordedHolder`. The same Reports at the window's end withdraw with `Cause::Unverified` and no flip request
/// (LAPSE-UNVERIFIED): no rtype 2 holder, rtype 0 and the recorded holder alike. The pair stays pending until an owner
/// poll enrolls it, and the withdrawn authority keeps its periodic Report, whose later Reports over the same lapsed
/// pair request nothing. A lapsed pair that then holds, an unrecorded holder, requests the flip naming the tenure's
/// own `(g, owner, E)` at once. Control: with `FLIP_AT_LAPSE` planted at the lapse's Report, each lapsed row
/// refuses with its Report trigger and requests the flip.
#[test]
fn a_lapsed_deferral_withdraws_each_serving_hold_unverified_with_no_flip() {
    use super::gate_fixture::{arena, attach_reserving, foreign, limits, own};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::serving::{Machine, ReportTrigger};
    const WINDOW: u64 = 10_000;
    let second = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
    };
    // (rtype, the own pair holds, the recorded foreign pair holds, the withdrawal inside the window)
    let rows = [
        (2, true, false, None),
        (2, false, false, Some(Cause::Unheld)),
        (0, false, false, Some(Cause::Unheld)),
        (2, false, true, Some(Cause::RecordedHolder)),
    ];
    // The control plants `FLIP_AT_LAPSE` at the lapse's Report.
    let cases = [
        (5_000, true, false),
        (1_000 + WINDOW, false, false),
        (1_000 + WINDOW, false, true),
    ];
    for (rtype, own_holds, foreign_holds, hold) in rows {
        for (now, inside, control) in cases {
            let row = format!("{hold:?} rtype {rtype} own {own_holds} at {now} control {control}");
            let fixture = super::ServingAuthority::fixture();
            let bounds = crate::failover::bounds::Bounds::new(
                limits().registrants(),
                1,
                WINDOW,
                limits().report_timeout(),
                100,
                0,
            )
            .unwrap();
            let session = fixture.session;
            let mut authority = super::ServingAuthority::new(
                bounds,
                Machine::issued(bounds, &session, own()),
                Box::new(super::gate_fixture::ZeroClock),
                session,
            );
            authority.recorded = Some(Box::new([own(), foreign()]));
            let target = authority.session().target();
            let arena = arena();
            let storage = super::gate_fixture::storage();
            let (mut dev, device, registry) = attach_reserving(&storage, &arena, authority);
            let time = Rc::new(Cell::new(0));
            dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
            super::gate_fixture::ticks(&mut dev, &device, 64);
            registry.borrow_mut().entries.push(Registrant {
                cntlid: 20,
                holder: false,
                pair: second,
            });
            time.set(1_000);
            super::gate_fixture::ticks(&mut dev, &device, 8);
            let report = dev.authority_report();
            assert_eq!(
                (report.withdrawal, report.flip, report.pending),
                (None, None, true),
                "{row}: the own pair holds: the pair is deferred"
            );
            {
                let mut registry = registry.borrow_mut();
                registry.rtype = rtype;
                registry.entries[0].holder = own_holds;
                registry.entries.push(Registrant {
                    cntlid: 21,
                    holder: foreign_holds,
                    pair: foreign(),
                });
            }
            time.set(now);
            crate::storage::lapse_plant::FLIP_AT_LAPSE.set(control);
            super::gate_fixture::ticks(&mut dev, &device, 8);
            crate::storage::lapse_plant::FLIP_AT_LAPSE.set(false);
            let report = dev.authority_report();
            if control {
                assert_eq!(
                    report.flip,
                    Some(target),
                    "{row}: control: a flip requested at the lapse fails the no-flip check"
                );
                continue;
            }
            if inside && hold.is_none() {
                assert!(
                    matches!(report.state, State::Recovering | State::Serving),
                    "{row}"
                );
                assert_eq!((report.withdrawal, report.flip), (None, None), "{row}");
                continue;
            }
            let expected = if inside {
                hold
            } else {
                Some(Cause::Unverified)
            };
            assert_eq!(report.state, State::Withdrawn, "{row}");
            assert_eq!((report.withdrawal, report.flip), (expected, None), "{row}");
            let label = if inside {
                super::HoldState::Held
            } else {
                super::HoldState::Clear
            };
            assert_eq!(report.hold, label, "{row}: the hold label");
            assert!(
                report.pending,
                "{row}: the pair stays pending for the owner poll"
            );
            if inside {
                continue;
            }
            for later in [2 * WINDOW, 3 * WINDOW] {
                let reports = registry.borrow().log.len();
                time.set(later);
                super::gate_fixture::ticks(&mut dev, &device, 8);
                assert!(
                    registry.borrow().log.len() > reports,
                    "{row}: the unverified withdrawal keeps its periodic Report at {later}"
                );
                let report = dev.authority_report();
                assert_eq!(
                    (report.withdrawal, report.flip, report.hold),
                    (Some(Cause::Unverified), None, super::HoldState::Clear),
                    "{row}: a later Report over the same lapsed pair requests nothing at {later}"
                );
            }
            {
                let mut registry = registry.borrow_mut();
                registry.rtype = 2;
                for entry in &mut registry.entries {
                    entry.holder = entry.pair == second;
                }
            }
            time.set(4 * WINDOW);
            super::gate_fixture::ticks(&mut dev, &device, 8);
            let report = dev.authority_report();
            assert_eq!(
                (report.withdrawal, report.flip),
                (
                    ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
                    Some(target)
                ),
                "{row}: the lapsed pair preempted: an unrecorded holder flips at once"
            );
        }
    }
}

/// The rows that keep the immediate flip at a lapsed deferral: past the window of a non-holding unrecorded pair
/// first listed while the own pair held, a Report in which that pair holds (an unrecorded holder, `ForeignHolder`)
/// or in which a second record carries the own host ID (`DuplicateOwnRecord`) withdraws with the Report trigger and
/// the flip naming the tenure's own `(g, owner, E)`, as it does inside the window.
#[test]
fn a_lapsed_deferral_keeps_the_immediate_flip_of_a_foreign_holder_and_a_duplicate_own_record() {
    use super::gate_fixture::{arena, attach_reserving, limits, own};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::serving::{Machine, ReportTrigger};
    const WINDOW: u64 = 10_000;
    let second = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
    };
    let alias = Pair {
        key: crate::failover::identity::Key::decode((2 << 32) | 11).unwrap(),
        ..own()
    };
    // (the deferred pair holds, an alias of the own host ID registers, the trigger)
    let rows = [
        (true, false, NotSole::ForeignHolder),
        (false, true, NotSole::DuplicateOwnRecord),
    ];
    for (preempts, aliased, trigger) in rows {
        for now in [5_000, 1_000 + WINDOW] {
            let row = format!("{trigger:?} at {now}");
            let fixture = super::ServingAuthority::fixture();
            let bounds = crate::failover::bounds::Bounds::new(
                limits().registrants(),
                1,
                WINDOW,
                limits().report_timeout(),
                100,
                0,
            )
            .unwrap();
            let session = fixture.session;
            let mut authority = super::ServingAuthority::new(
                bounds,
                Machine::issued(bounds, &session, own()),
                Box::new(super::gate_fixture::ZeroClock),
                session,
            );
            authority.recorded = Some(Box::new([own()]));
            let target = authority.session().target();
            let arena = arena();
            let storage = super::gate_fixture::storage();
            let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
            let time = Rc::new(Cell::new(0));
            dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
            super::gate_fixture::ticks(&mut dev, &control, 64);
            registry.borrow_mut().entries.push(Registrant {
                cntlid: 20,
                holder: false,
                pair: second,
            });
            time.set(1_000);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            assert_eq!(dev.authority_report().withdrawal, None, "{row}");
            {
                let mut registry = registry.borrow_mut();
                if preempts {
                    registry.entries[0].holder = false;
                    registry.entries[1].holder = true;
                }
                if aliased {
                    registry.entries.push(Registrant {
                        cntlid: 22,
                        holder: false,
                        pair: alias,
                    });
                }
            }
            time.set(now);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            let report = dev.authority_report();
            assert_eq!(report.state, State::Withdrawn, "{row}");
            assert_eq!(
                (report.withdrawal, report.flip),
                (ReportTrigger::new(trigger).map(Cause::Report), Some(target)),
                "{row}"
            );
        }
    }
}

/// After a lapsed deferral withdrew the tenure with `Cause::Unverified`, a Report of a reservation type NVMe defines
/// other than Exclusive Access (1, 6) shows the reservation held under that type and requests the flip naming the
/// tenure's own `(g, owner, E)`. A Report of a type value NVMe reserves (7, 255) is no observation: the withdrawal
/// keeps `Cause::Unverified` with no flip request, so the owner's poll still judges the lapsed pair. The parse
/// refuses all four types, so no Report is judged and the refusal reads `ReportMalformed` for each.
#[test]
fn a_report_of_a_reserved_reservation_type_after_a_lapse() {
    use super::gate_fixture::{arena, attach_reserving, limits, own};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::serving::{Machine, ReportTrigger};
    const WINDOW: u64 = 10_000;
    let second = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
    };
    for rtype in [1, 6, 7, 255] {
        let row = format!("rtype {rtype}");
        let bounds = crate::storage::gate_fixture::bounds_with(limits(), WINDOW, 0);
        let session = super::ServingAuthority::fixture().session;
        let mut authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(super::gate_fixture::ZeroClock),
            session,
        );
        authority.recorded = Some(Box::new([own()]));
        let target = authority.session().target();
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &control, 64);
        registry.borrow_mut().entries.push(Registrant {
            cntlid: 20,
            holder: false,
            pair: second,
        });
        time.set(1_000);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        time.set(1_000 + WINDOW);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        let report = dev.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, Some(Cause::Unverified), None),
            "{row}: the lapse withdraws with no flip"
        );
        registry.borrow_mut().rtype = rtype;
        time.set(2 * WINDOW);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        let report = dev.authority_report();
        let expected = if rtype <= 6 {
            (
                ReportTrigger::new(NotSole::ReservationType).map(Cause::Report),
                Some(target),
                Some(AuthorityRefusal::ReportMalformed),
            )
        } else {
            (
                Some(Cause::Unverified),
                None,
                Some(AuthorityRefusal::ReportMalformed),
            )
        };
        assert_eq!(
            (report.withdrawal, report.flip, report.refusal),
            expected,
            "{row}"
        );
        assert_eq!(report.state, State::Withdrawn, "{row}");
    }
}

/// A Report with an unrecorded holder follows a deposition observation that requested no flip. After a store
/// regression, which shows no later tenure, the Report's retirement evidence requests the flip. An observation of a
/// later tenure sets the machine's `superseded` flag, so the withdrawal keeps its cause and the Report requests
/// nothing (SupersededRequestsNoFlip).
#[test]
fn a_retiring_report_after_a_deposition_observation_requests_the_flip_only_for_a_live_target() {
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, Registrant};
    use crate::failover::serving::ReportTrigger;
    for observed in [
        Cause::Regression,
        Cause::Flipped,
        Cause::NewerFence { page: 0, fence: 9 },
        Cause::LaterTenure,
        Cause::Planned,
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut volume, &control, 64);
        assert!(matches!(
            volume.authority_state(),
            State::Recovering | State::Serving
        ));
        {
            let mut registry = registry.borrow_mut();
            registry.entries.push(Registrant {
                cntlid: 20,
                holder: true,
                pair: foreign(),
            });
            registry.budget = Some(0);
        }
        let reports = registry.borrow().log.len();
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 2);
        assert!(
            registry.borrow().log.len() > reports,
            "a Report is outstanding"
        );
        volume.authority_event(Event::Withdraw(observed));
        let report = volume.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, Some(observed), None)
        );
        let polled = volume.poll_report();
        let judged = (report.registrants, report.own_records);
        assert!(
            volume.authority.report.is_some(),
            "{observed:?}: the Report is outstanding across the withdrawal"
        );
        let delivered = registry.borrow().log.len();
        registry.borrow_mut().budget = None;
        super::gate_fixture::ticks(&mut volume, &control, 8);
        assert!(
            volume.authority.report.is_none() && volume.authority.expired.is_none(),
            "{observed:?}: the held terminal was delivered and consumed"
        );
        time.set(2_000);
        super::gate_fixture::ticks(&mut volume, &control, 8);
        let report = volume.authority_report();
        let expected = if !matches!(observed, Cause::Regression) {
            assert_eq!(
                (
                    volume.poll_report(),
                    (report.registrants, report.own_records)
                ),
                (polled.clone(), judged),
                "{observed:?}: the late Report leaves the polled Report and the judgment unchanged"
            );
            assert_eq!(
                registry.borrow().log.len(),
                delivered,
                "{observed:?}: no Report follows at the next period"
            );
            (Some(observed), None)
        } else {
            (
                ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
                Some(target),
            )
        };
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, expected.0, expected.1),
            "{observed:?}: the retirement evidence requests the flip only after the store regression; a later tenure \
             (SupersededRequestsNoFlip) and a planned exit (TransferRetainsVolume) keep it closed"
        );
    }
}

#[test]
fn a_report_refused_at_parse_after_the_boundary_withdraws_with_the_flip_request() {
    use super::gate_fixture::{arena, attach_reserving};
    use crate::failover::evidence::NotSole;
    use crate::failover::serving::ReportTrigger;
    use crate::storage::device::ReportError;
    assert_eq!(ReportTrigger::new(NotSole::Unreadable), None);
    for (rtype, check, refusal, own_records) in [
        (1, None, NotSole::ReservationType, None),
        (7, None, NotSole::Unreadable, None),
        (
            2,
            Some(ReportError::Inconclusive { regctl: 9 }),
            NotSole::Excess,
            None,
        ),
        (
            2,
            Some(ReportError::DuplicateKey),
            NotSole::ForeignRegistrant,
            None,
        ),
        (
            2,
            Some(ReportError::OwnHostIdKey),
            NotSole::DuplicateOwnRecord,
            Some(1),
        ),
        (2, Some(ReportError::Truncated), NotSole::Unreadable, None),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut volume, &control, 64);
        assert!(matches!(
            volume.authority_state(),
            State::Recovering | State::Serving
        ));
        assert_eq!(volume.authority_report().own_records, Some(1));
        {
            let mut registry = registry.borrow_mut();
            registry.acquired_rtype = rtype;
            registry.rtype = rtype;
            registry.report_check = check;
        }
        assert!(volume.metadata_authorized(crate::failover::serving::MetadataKind::CheckpointRoot));
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 8);
        let report = volume.authority_report();
        assert_eq!(report.own_records, own_records, "{refusal:?}");
        if refusal == NotSole::Unreadable {
            assert!(
                matches!(report.state, State::Recovering | State::Serving),
                "an unreadable Report keeps the state: {:?}",
                report.state
            );
            assert_eq!(
                (report.withdrawal, report.flip, report.refusal),
                (None, None, Some(AuthorityRefusal::ReportMalformed))
            );
            assert!(
                !volume.metadata_authorized(crate::failover::serving::MetadataKind::CheckpointRoot),
                "an unreadable Report closes the window"
            );
            assert_eq!(
                (
                    volume.authority.machine.expired_at(),
                    volume.authority.machine.window_end()
                ),
                (Some(1_000), Some(1_000))
            );
            continue;
        }
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (
                State::Withdrawn,
                ReportTrigger::new(refusal).map(Cause::Report),
                Some(target)
            ),
            "{refusal:?}"
        );
    }
}

/// A Report the parser refuses is judged against no pair: its registrant judgment is the parser's refusal. Every
/// pair a row lists beside the own pair is recorded. A Report that lists the foreign pair parses and reads
/// `Recorded`. With a second host ID listed under the foreign pair's key, in bytes the driver's check passes, the
/// parser refuses `DuplicateKey` and the judgment reads `Refused(ForeignRegistrant)`, and so does the first row's
/// Report when the driver's check refuses it with `Identity`. Each refused Report counts no own record and
/// withdraws on the `ForeignRegistrant` trigger.
#[test]
fn a_report_the_parser_refuses_for_a_shared_key_or_an_identity_reads_foreign_registrant() {
    use super::RegistrantJudgment;
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::identity::{Exhid, IdentityError};
    use crate::failover::serving::ReportTrigger;
    use crate::storage::device::ReportError;
    let twin = Pair {
        exhid: Exhid::new([3; 16]).unwrap(),
        key: foreign().key,
    };
    let refused = (
        Some(RegistrantJudgment::Refused(NotSole::ForeignRegistrant)),
        None,
        ReportTrigger::new(NotSole::ForeignRegistrant).map(Cause::Report),
    );
    let identity = ReportError::Identity(IdentityError::ExhidZero);
    for (row, shared, check, expected) in [
        (
            "accepted",
            false,
            None,
            (Some(RegistrantJudgment::Recorded), Some(1), None),
        ),
        ("one key under two host IDs", true, None, refused),
        (
            "an identity outside the codec",
            false,
            Some(identity),
            refused,
        ),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([foreign(), twin]));
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut volume, &control, 64);
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving),
            "{row}: the gate passed"
        );
        {
            let mut registry = registry.borrow_mut();
            let listed = [foreign()].into_iter().chain(shared.then_some(twin));
            for (cntlid, pair) in (20..).zip(listed) {
                registry.entries.push(Registrant {
                    cntlid,
                    holder: false,
                    pair,
                });
            }
            registry.report_check = check;
        }
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 8);
        let report = volume.authority_report();
        assert_eq!(
            (report.registrants, report.own_records, report.withdrawal),
            expected,
            "{row}"
        );
    }
}

/// `poll_report` copies the last Report the authority parsed: `Unreadable` before the first, the header and entries
/// of a parsed Report, the refusal of a Report refused at parse, and `Unreadable` once an uncollected Report passes
/// its deadline. A copy taken earlier keeps its contents.
#[test]
fn poll_report_copies_the_last_parsed_report_or_its_refusal() {
    use super::gate_fixture::{arena, attach_reserving};
    use crate::failover::evidence::{NotSole, ReservationType};
    use crate::storage::device::ReportError;
    for check in [
        None,
        Some(ReportError::DuplicateKey),
        Some(ReportError::Truncated),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        assert_eq!(
            volume.poll_report(),
            Err(crate::storage::PolledRefusal::UNREADABLE)
        );
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut volume, &control, 64);
        let gate = volume.poll_report().expect("the gate's Report parsed");
        let entries = registry.borrow().entries.clone();
        assert_eq!(gate.report().entries, &entries[..]);
        assert_eq!(gate.report().rtype, ReservationType::ExclusiveAccess);
        let changed = {
            let mut registry = registry.borrow_mut();
            registry.report_check = check;
            let last = registry.entries.len() - 1;
            registry.entries[last].cntlid += 10;
            registry.entries.clone()
        };
        assert_ne!(changed, entries);
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 8);
        let polled = volume.poll_report();
        match check {
            None => {
                let polled = polled.expect("the periodic Report parsed");
                assert_eq!(polled.report().submitted_at, 1_000);
                assert_eq!(polled.report().entries, &changed[..]);
            }
            Some(ReportError::DuplicateKey) => {
                let refused = polled.expect_err("the parse refused the Report");
                assert_eq!(
                    (refused.refusal(), refused.submitted_at()),
                    (NotSole::ForeignRegistrant, Some(1_000)),
                    "the refusal carries its Report's submission time"
                );
            }
            Some(_) => assert_eq!(polled, Err(crate::storage::PolledRefusal::UNREADABLE)),
        }
        assert_eq!(gate.report().entries, &entries[..], "the copy is owned");
        assert_ne!(gate.report().submitted_at, 1_000);
        if check.is_some() {
            continue;
        }
        registry.borrow_mut().budget = Some(0);
        let due = 1_000 + volume.authority.bounds.report_period();
        time.set(due);
        super::gate_fixture::ticks(&mut volume, &control, 8);
        assert!(
            volume.poll_report().is_ok(),
            "the held Report is within its deadline"
        );
        time.set(due + volume.authority.bounds.report_deadline() + 1);
        super::gate_fixture::ticks(&mut volume, &control, 1);
        assert_eq!(
            volume.poll_report(),
            Err(crate::storage::PolledRefusal::UNREADABLE),
            "an uncollected Report past its deadline leaves no Report to judge"
        );
    }
}

/// After `Cause::Unheld`, `poll_report` returns the last parsed Report while its age at the latest deadline sample
/// is less than one serving window. At one window, it returns `Err(NotSole::Unreadable)`.
#[test]
fn poll_report_returns_no_report_a_serving_window_old() {
    use super::gate_fixture::{arena, attach_reserving, bounds_with, foreign, limits, own};
    use crate::failover::serving::Machine;
    const WINDOW: u64 = 1_000;
    let bounds = bounds_with(limits(), WINDOW, 0);
    let session = crate::storage::next_session();
    let time = Rc::new(Cell::new(0));
    let mut authority = super::ServingAuthority::new(
        bounds,
        Machine::issued(bounds, &session, own()),
        Box::new(Clock(Rc::clone(&time))),
        session,
    );
    authority.recorded = Some(Box::new([foreign()]));
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    super::gate_fixture::ticks(&mut volume, &control, 64);
    assert!(
        matches!(volume.authority_state(), State::Recovering | State::Serving),
        "the gate passed"
    );
    for entry in &mut registry.borrow_mut().entries {
        entry.holder = false;
    }
    time.set(300);
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(volume.authority_report().withdrawal, Some(Cause::Unheld));
    let submitted_at = volume
        .poll_report()
        .expect("the withdrawing Report")
        .report()
        .submitted_at;
    let reports = registry.borrow().log.len();
    time.set(submitted_at + WINDOW - 1);
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert!(
        volume.poll_report().is_ok(),
        "the Report is younger than one window"
    );
    time.set(submitted_at + WINDOW);
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(
        registry.borrow().log.len(),
        reports,
        "the withdrawn tenure submitted no Report"
    );
    assert_eq!(
        volume.poll_report(),
        Err(crate::storage::PolledRefusal::UNREADABLE)
    );
}

/// A serving clock the test sets, which reads `None` while the cell holds `None`.
struct Faulty(Rc<Cell<Option<u64>>>);
impl ServingClock for Faulty {
    fn now_us(&self) -> Option<u64> {
        self.0.get()
    }
}

/// A clock fault, a failed reading or one below the latest deadline sample, retires every Report submitted before it
/// from the owner's poll: the Report parsed before the fault, and the Report outstanding at the fault whose terminal
/// lands after it. `poll_report` returns `Unreadable` while the clock stays failed and after it reads the fault's
/// sample again, and the next Report, submitted past that sample, is the poll's evidence again.
#[test]
fn a_clock_fault_retires_the_parsed_and_the_outstanding_report_from_the_poll() {
    use super::gate_fixture::{arena, attach_reserving};
    use crate::failover::serving::MetadataKind;
    let mut stale = Vec::new();
    for in_flight in [false, true] {
        for fault in [None, Some(900)] {
            for after in [None, Some(1_000)] {
                let case = format!("in flight {in_flight}, fault {fault:?}, then {after:?}");
                let arena = arena();
                let storage = super::gate_fixture::storage();
                let authority = super::ServingAuthority::fixture();
                let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
                let time = Rc::new(Cell::new(Some(0)));
                volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
                super::gate_fixture::ticks(&mut volume, &control, 64);
                assert!(volume.poll_report().is_ok(), "{case}: the gate's Report");
                if in_flight {
                    registry.borrow_mut().budget = Some(0);
                }
                time.set(Some(1_000));
                super::gate_fixture::ticks(&mut volume, &control, 8);
                let submitted = volume.authority.report.map(|(_, _, at)| at);
                if in_flight {
                    assert_eq!(submitted, Some(1_000), "{case}: the Report is outstanding");
                } else {
                    assert_eq!(
                        volume
                            .poll_report()
                            .map(|polled| polled.report().submitted_at),
                        Ok(1_000),
                        "{case}: the periodic Report parsed"
                    );
                }
                time.set(fault);
                super::gate_fixture::ticks(&mut volume, &control, 1);
                assert_eq!(
                    volume.authority_report().refusal,
                    Some(AuthorityRefusal::Clock),
                    "{case}"
                );
                registry.borrow_mut().budget = None;
                time.set(after);
                super::gate_fixture::ticks(&mut volume, &control, 8);
                assert_eq!(
                    volume.authority.report, None,
                    "{case}: every terminal landed"
                );
                assert!(
                    !volume.metadata_authorized(MetadataKind::CheckpointRoot),
                    "{case}: premise, the fault closed the window"
                );
                let polled = volume
                    .poll_report()
                    .map(|polled| polled.report().submitted_at);
                if polled != Err(crate::storage::PolledRefusal::UNREADABLE) {
                    stale.push((case.clone(), polled));
                }
                let due = 1_000 + volume.authority.bounds.report_period();
                time.set(Some(due));
                super::gate_fixture::ticks(&mut volume, &control, 8);
                assert_eq!(
                    volume
                        .poll_report()
                        .map(|polled| polled.report().submitted_at),
                    Ok(due),
                    "{case}: the Report submitted after the fault is the poll's evidence"
                );
                assert!(
                    volume.metadata_authorized(MetadataKind::CheckpointRoot),
                    "{case}: that Report renews the window"
                );
            }
        }
    }
    assert!(
        stale.is_empty(),
        "a Report submitted before the fault is no evidence after it; the poll returned one in {stale:?}"
    );
}

/// A deposing status withdraws the tenure and awaits its rejudge across a clock fault: while the clock stays failed
/// the withdrawn tenure submits no Report and the poll has none, and the first Report submitted after the fault
/// rejudges the status and is the poll's evidence.
#[test]
fn a_status_rejudge_across_a_clock_fault_takes_the_first_report_after_it() {
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving};
    use crate::failover::evidence::RESERVATION_CONFLICT;
    use crate::failover::serving::Deposing;
    use crate::storage::device::DeviceStatus;
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, super::ServingAuthority::fixture());
    let time = Rc::new(Cell::new(Some(0)));
    volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut volume, &control, 64);
    registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1));
    time.set(Some(1_000));
    super::gate_fixture::ticks(&mut volume, &control, 8);
    let report = volume.authority_report();
    assert_eq!(
        (report.state, report.withdrawal, report.hold),
        (
            State::Withdrawn,
            Some(Cause::Status(Deposing::Conflict)),
            HoldState::Pending
        ),
        "premise: the status withdrew the tenure and awaits a later Report"
    );
    time.set(None);
    super::gate_fixture::ticks(&mut volume, &control, 1);
    assert_eq!(
        volume.authority_report().refusal,
        Some(AuthorityRefusal::Clock)
    );
    let reports = registry.borrow().log.len();
    let due = 1_000 + volume.authority.bounds.report_period();
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(
        (registry.borrow().log.len(), volume.poll_report().err()),
        (reports, Some(crate::storage::PolledRefusal::UNREADABLE)),
        "a failed clock submits no Report and the Report before the fault is no evidence"
    );
    time.set(Some(due));
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(
        registry.borrow().log.len(),
        reports + 1,
        "the rejudge Report"
    );
    let report = volume.authority_report();
    assert_eq!(
        (report.state, report.withdrawal, report.hold),
        (
            State::Withdrawn,
            Some(Cause::Status(Deposing::Conflict)),
            HoldState::Clear
        ),
        "the Report after the fault rejudged the status"
    );
    assert_eq!(
        volume
            .poll_report()
            .map(|polled| polled.report().submitted_at),
        Ok(due),
        "and is the poll's evidence"
    );
}

/// A withdrawn tenure awaiting its rejudge submits no Report at a reading equal to the last clock fault's sample,
/// which a Report submitted before the fault can carry: the Report due at the fault waits for the first reading past
/// it, and that Report rejudges the status and is the poll's evidence.
#[test]
fn a_withdrawn_tenure_submits_its_report_only_past_the_fault_sample() {
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving};
    use crate::failover::evidence::RESERVATION_CONFLICT;
    use crate::storage::device::{DeviceStatus, ReportError};
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, super::ServingAuthority::fixture());
    let time = Rc::new(Cell::new(Some(0)));
    volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut volume, &control, 64);
    registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1));
    time.set(Some(1_000));
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(volume.authority_report().hold, HoldState::Pending);
    {
        let mut registry = registry.borrow_mut();
        registry.report_status = None;
        registry.budget = Some(0);
        registry.report_check = Some(ReportError::Truncated);
    }
    time.set(Some(1_100));
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.authority.report.map(|(_, _, at)| at),
        Some(1_100),
        "premise: the rejudge Report is outstanding"
    );
    let reports = registry.borrow().log.len();
    let due = 1_100 + volume.authority.bounds.report_period();
    time.set(Some(due));
    super::gate_fixture::ticks(&mut volume, &control, 2);
    time.set(None);
    super::gate_fixture::ticks(&mut volume, &control, 1);
    assert_eq!(
        volume.authority_report().refusal,
        Some(AuthorityRefusal::Clock),
        "premise: the fault's sample is the due time"
    );
    registry.borrow_mut().budget = None;
    time.set(Some(due));
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(
        (volume.authority.report, registry.borrow().log.len()),
        (None, reports),
        "the held Report landed, unreadable, and no Report went out at the fault's sample"
    );
    assert_eq!(volume.authority_report().hold, HoldState::Pending);
    registry.borrow_mut().report_check = None;
    time.set(Some(due + 1));
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert_eq!(registry.borrow().log.len(), reports + 1);
    assert_eq!(
        volume.authority_report().hold,
        HoldState::Clear,
        "the Report past the fault's sample rejudged the status"
    );
    assert_eq!(
        volume
            .poll_report()
            .map(|polled| polled.report().submitted_at),
        Ok(due + 1),
        "and is the poll's evidence"
    );
}

/// A clock fault invalidates a parse refusal from a Report submitted before the fault. `poll_report` filters the stored refusal; `polled_since_fault`, `owner_poll`, and `owner_reclaim` filter even a copy taken before the fault.
#[test]
fn a_clock_fault_retires_a_refused_report_from_the_poll_and_the_rejudge_stays_owed() {
    a_refusal_across_a_clock_fault(None);
}

#[test]
#[should_panic(expected = "a refusal submitted before the fault is no evidence after it")]
fn negative_control_a_refused_report_before_a_clock_fault_stays_evidence() {
    a_refusal_across_a_clock_fault(Some(&super::authority::fault_plant::KEEP_EARLIER));
}

#[test]
#[should_panic(expected = "the view's copy of the refusal is filtered at the fault")]
fn negative_control_a_copied_refusal_before_a_clock_fault_stays_evidence() {
    a_refusal_across_a_clock_fault(Some(&super::authority::fault_plant::KEEP_COPY));
}

fn a_refusal_across_a_clock_fault(plant: Option<&'static std::thread::LocalKey<Cell<bool>>>) {
    use super::gate_fixture::{arena, attach_reserving, bounds_with, foreign, limits, own, ticks};
    use crate::failover::evidence::{NotSole, Pair, Registrant};
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{owner, serving, volume as volume_record};
    use crate::failover::reconcile::StandbyGate;
    use crate::failover::records::VolumeState;
    use crate::failover::retire::{Target, Trigger};
    use crate::failover::serving::{Deposing, Machine, ReportTrigger};
    use crate::storage::PolledRefusal;
    const WINDOW: u64 = 1_000;
    if let Some(plant) = plant {
        plant.set(true);
    }
    let bounds = bounds_with(limits(), WINDOW, 0);
    let period = bounds.report_period();
    let session = crate::storage::next_session();
    let time = Rc::new(Cell::new(Some(0)));
    let authority = super::ServingAuthority::new(
        bounds,
        Machine::issued(bounds, &session, own()),
        Box::new(Faulty(Rc::clone(&time))),
        session,
    );
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    registry.borrow_mut().entries.push(Registrant {
        cntlid: 10,
        holder: false,
        pair: Pair {
            key: foreign().key,
            ..own()
        },
    });
    ticks(&mut volume, &control, 32);
    let report = volume.authority_report();
    assert_eq!(
        (
            report.state,
            report.withdrawal,
            report.flip,
            registry.borrow().reports()
        ),
        (
            State::Withdrawn,
            Some(Cause::Status(Deposing::Conflict)),
            None,
            1
        ),
        "premise: the Register's status withdrew the tenure and one rejudge Report followed"
    );
    let holder = owner();
    let target = Target::of(&serving());
    let reads = Reads::default();
    let poll = |volume: &mut Reserved<'_, '_>, refused: PolledRefusal| {
        let sample = volume.serving_sample();
        volume.owner_poll(&holder, target, own(), Err(refused), &reads, sample)
    };
    let refused = |volume: &Reserved<'_, '_>| {
        let refused = volume.poll_report().expect_err("no Report parsed");
        (refused.refusal(), refused.submitted_at())
    };
    let copied = volume.poll_report().expect_err("no Report parsed");
    assert_eq!(
        (copied.refusal(), copied.submitted_at()),
        (NotSole::DuplicateOwnRecord, Some(0)),
        "premise: the refusal carries its Report's submission time"
    );
    let unread = poll(&mut volume, PolledRefusal::UNREADABLE);
    assert_eq!(
        unread,
        Verdict::Unobserved,
        "premise: a poll with no Report"
    );
    let retires = |verdict: &Verdict| match verdict {
        Verdict::Retire(retirement) => {
            *retirement.trigger() == Trigger::Report(NotSole::DuplicateOwnRecord)
        }
        _ => false,
    };
    assert!(
        retires(&poll(&mut volume, copied)),
        "control: with no fault the refusal is the poll's evidence"
    );
    let poll_at = |volume: &mut Reserved<'_, '_>, refused: PolledRefusal, sent_at: u64| {
        volume.owner_poll(&holder, target, own(), Err(refused), &reads, sent_at)
    };
    assert!(
        retires(&poll_at(&mut volume, copied, WINDOW - 1)),
        "a copied refusal younger than one serving window at the reads' send sample is evidence"
    );
    assert_eq!(
        poll_at(&mut volume, copied, WINDOW),
        unread,
        "a copied refusal one serving window old at the reads' send sample is no evidence"
    );
    time.set(None);
    ticks(&mut volume, &control, 1);
    assert_eq!(
        (
            volume.authority_report().refusal,
            volume.authority.faulted_at
        ),
        (Some(AuthorityRefusal::Clock), Some(0)),
        "premise: a clock fault at the refused Report's submission reading"
    );
    for after in [None, Some(period - 1)] {
        time.set(after);
        ticks(&mut volume, &control, 4);
        let polled = volume.poll_report().expect_err("no Report parsed");
        assert_eq!(
            (
                polled,
                poll(&mut volume, polled),
                registry.borrow().reports()
            ),
            (PolledRefusal::UNREADABLE, unread.clone(), 1),
            "a refusal submitted before the fault is no evidence after it, at the reading {after:?}"
        );
        assert_eq!(
            volume.polled_since_fault(Err(copied)),
            Err(PolledRefusal::UNREADABLE),
            "the view's copy of the refusal is filtered at the fault, at the reading {after:?}"
        );
        let logged = registry.borrow().log.len();
        let record = volume_record(VolumeState::Active, holder.host);
        assert_eq!(
            (
                poll(&mut volume, copied),
                volume.owner_reclaim(
                    &StandbyGate::qualified(),
                    &holder,
                    &Verdict::Continue,
                    Err(copied),
                    &record
                ),
                registry.borrow().log.len()
            ),
            (unread.clone(), Vec::new(), logged),
            "the poll and the reclaim step judge the unfiltered copy as no Report, at the reading {after:?}"
        );
    }
    time.set(Some(period));
    ticks(&mut volume, &control, 8);
    assert_eq!(
        (registry.borrow().reports(), refused(&volume)),
        (2, (NotSole::DuplicateOwnRecord, Some(period))),
        "the rejudge stays owed, and the Report submitted past the fault's sample is refused again"
    );
    let polled = volume.poll_report().expect_err("no Report parsed");
    assert_eq!(volume.polled_since_fault(Err(polled)), Err(polled));
    assert!(
        retires(&poll(&mut volume, polled)),
        "a refusal submitted above the fault's sample is the poll's evidence"
    );
    assert_eq!(
        poll_at(&mut volume, polled, period - 1),
        unread,
        "a refusal submitted after the reads' send sample is no evidence"
    );
    registry.borrow_mut().budget = Some(0);
    time.set(Some(period + WINDOW - 1));
    ticks(&mut volume, &control, 1);
    assert_eq!(
        (registry.borrow().reports(), refused(&volume)),
        (3, (NotSole::DuplicateOwnRecord, Some(period))),
        "the refusal is evidence while it is younger than one window, with the next Report held in the device"
    );
    time.set(Some(period + WINDOW));
    ticks(&mut volume, &control, 1);
    assert_eq!(
        volume.poll_report(),
        Err(PolledRefusal::UNREADABLE),
        "a refusal one serving window old is no evidence"
    );
    assert_eq!(
        (polled.submitted_at(), volume.serving_sample()),
        (Some(period), period + WINDOW),
        "premise: the authority's own sample stands one serving window past the copied refusal"
    );
    assert!(
        retires(&poll_at(&mut volume, polled, period + WINDOW - 1)),
        "a copied refusal that was younger than one serving window at the reads' send sample is evidence, \
         also where the authority's own sample stands one window past it"
    );
    registry.borrow_mut().budget = None;
    ticks(&mut volume, &control, 8);
    assert_eq!(
        refused(&volume),
        (NotSole::DuplicateOwnRecord, Some(period + WINDOW - 1)),
        "the held Report's refusal is the poll's evidence"
    );
    let polled = volume.poll_report().expect_err("no Report parsed");
    let Verdict::Retire(retirement) = poll(&mut volume, polled) else {
        panic!("the held Report's refusal retires the volume");
    };
    let Trigger::Report(refusal) = *retirement.trigger() else {
        panic!("the retirement names the Report: {retirement:?}");
    };
    assert_eq!(
        (refusal, volume.authority_report().flip),
        (NotSole::DuplicateOwnRecord, None),
        "premise: the poll's verdict names the refusal and no flip is requested ahead of it"
    );
    let trigger = ReportTrigger::new(refusal).expect("an observed refusal");
    volume.authority_event(Event::Withdraw(Cause::Report(trigger)));
    assert!(
        volume.authority_report().flip.is_some(),
        "premise: the trigger the poll's verdict carries requests the flip"
    );
    let reports = registry.borrow().reports();
    time.set(Some(period + WINDOW + 2 * period));
    ticks(&mut volume, &control, 8);
    assert_eq!(
        registry.borrow().reports(),
        reports,
        "the flip request the poll's verdict leads to ends the rejudge"
    );
    if let Some(plant) = plant {
        plant.set(false);
    }
}

#[test]
fn a_rejudge_report_in_flight_across_a_clock_fault_leaves_the_rejudge_owed() {
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::evidence::RESERVATION_CONFLICT;
    use crate::failover::serving::Deposing;
    use crate::storage::PolledRefusal;
    use crate::storage::device::DeviceStatus;
    for dispatched in [false, true] {
        let arm = format!("dispatched {dispatched}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(Some(0)));
        volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        if dispatched {
            time.set(Some(1_000));
            ticks(&mut volume, &control, 8);
            volume.authority_event(Event::Withdraw(Cause::Status(Deposing::Conflict)));
        } else {
            registry.borrow_mut().report_status =
                Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1));
            time.set(Some(1_000));
            ticks(&mut volume, &control, 8);
        }
        let report = volume.authority_report();
        assert_eq!(
            (
                report.state,
                report.withdrawal,
                report.hold,
                volume.authority.report
            ),
            (
                State::Withdrawn,
                Some(Cause::Status(Deposing::Conflict)),
                HoldState::Pending,
                None
            ),
            "{arm}: premise: the status withdrew the tenure and its rejudge is owed"
        );
        registry.borrow_mut().budget = Some(0);
        let due = 1_000 + volume.authority.bounds.report_period();
        time.set(Some(due));
        ticks(&mut volume, &control, 2);
        assert_eq!(
            volume.authority.report.map(|(_, _, at)| at),
            Some(due),
            "{arm}: premise: the rejudge Report is outstanding"
        );
        time.set(None);
        ticks(&mut volume, &control, 1);
        assert_eq!(
            volume.authority.faulted_at,
            Some(due),
            "{arm}: premise: a clock fault at the rejudge Report's submission reading"
        );
        let reports = registry.borrow().reports();
        registry.borrow_mut().budget = None;
        time.set(Some(due));
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                volume.authority.report,
                volume.authority_report().hold,
                volume.poll_report().err(),
                registry.borrow().reports() - reports
            ),
            (None, HoldState::Pending, Some(PolledRefusal::UNREADABLE), 0),
            "{arm}: the own holder's Report submitted at the fault's sample lands, is no evidence for the poll \
             and leaves the rejudge owed"
        );
        let period = volume.authority.bounds.report_period();
        time.set(Some(due + period - 1));
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                registry.borrow().reports() - reports,
                volume.authority_report().hold
            ),
            (0, HoldState::Pending),
            "{arm}: the owed rejudge waits for the Report period that follows the Report in flight"
        );
        time.set(Some(due + period));
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                registry.borrow().reports() - reports,
                volume.authority_report().hold,
                volume
                    .poll_report()
                    .map(|polled| polled.report().submitted_at)
            ),
            (1, HoldState::Clear, Ok(due + period)),
            "{arm}: the Report submitted one Report period later, past the fault's sample, reaches the poll \
             and discharges the rejudge"
        );
    }
}

/// STATUS-IS-DEPOSITION over the reused-key schedule: a recorded attachment's stale preempt aborts the owner's
/// in-flight read (`0x1B`) and its later write fails with `0x83`. Each status withdraws the owner with no flip
/// request, and the Report outstanding at the status then decides: a recorded holder beside recorded registrants
/// holds with no request (`Cause::RecordedHolder`), while an unrecorded holder retires through the Report trigger,
/// emitted once. A Report showing nobody holding beside the recorded pair holds the same way under NO-HOLDER-HOLD.
/// STATUS-REJUDGE: after a hold, one more Report, submitted after the status, judges the holder again and holds;
/// after the flip request no Report follows.
#[test]
fn a_deposing_status_withdraws_without_a_flip_and_the_report_decides_hold_or_retirement() {
    use super::bootstrap_tests::submitted;
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, PREEMPT_ABORTED, RESERVATION_CONFLICT, Registrant};
    use crate::failover::serving::{Deposing, ReportTrigger};
    use crate::storage::device::sim::Fault;
    use crate::storage::device::{DeviceStatus, Operation};
    for (recorded, holds, status, deposing) in [
        (true, true, PREEMPT_ABORTED, Deposing::PreemptAborted),
        (true, true, RESERVATION_CONFLICT, Deposing::Conflict),
        (false, true, PREEMPT_ABORTED, Deposing::PreemptAborted),
        (false, true, RESERVATION_CONFLICT, Deposing::Conflict),
        (true, false, PREEMPT_ABORTED, Deposing::PreemptAborted),
        (true, false, RESERVATION_CONFLICT, Deposing::Conflict),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(if recorded {
            Box::new([foreign()]) as Box<[_]>
        } else {
            Box::new([])
        });
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        // A halted device executes nothing: the gate passes through the reservation double, and the bootstrap's
        // first read stays pending for the fault while the owner's periodic Report goes out and is held.
        hold_the_bootstrap_read(&mut volume, &control);
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving),
            "{recorded} {holds} {status:#x}: the gate passed"
        );
        // The stale preempt took the reservation while a Report of the owner is outstanding.
        {
            let mut registry = registry.borrow_mut();
            for entry in &mut registry.entries {
                entry.holder = false;
            }
            registry.entries.push(Registrant {
                cntlid: 20,
                holder: holds,
                pair: foreign(),
            });
            registry.budget = Some(0);
        }
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 2);
        let reports = registry.borrow().log.len();
        assert!(reports > 0, "a Report is outstanding");
        let read = submitted(&control, Operation::Read)[0].0;
        control.fault(read, Fault::Status(DeviceStatus::Nvme(status << 1)));
        control.set_halted(false);
        super::gate_fixture::ticks(&mut volume, &control, 2);
        let report = volume.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, Some(Cause::Status(deposing)), None),
            "{recorded} {holds} {status:#x}: the status withdraws and requests nothing"
        );
        registry.borrow_mut().budget = None;
        super::gate_fixture::ticks(&mut volume, &control, 8);
        let report = volume.authority_report();
        // Withdrawn keeps the first cause unless a later cause requests the flip: a recorded holder's Report keeps
        // the status as the cause and requests nothing; an unrecorded holder's Report records its trigger and emits
        // the flip request once.
        let expected = if recorded {
            (Some(Cause::Status(deposing)), None)
        } else {
            (
                ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
                Some(target),
            )
        };
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, expected.0, expected.1),
            "{recorded} {holds} {status:#x}: the Report decides"
        );
        // A held tenure awaits the rejudge the status asks; the flip request ends the rejudge and the hold.
        assert_eq!(
            report.hold,
            if recorded {
                super::HoldState::Pending
            } else {
                super::HoldState::Clear
            },
            "{recorded} {holds} {status:#x}: the hold after the Report outstanding at the status"
        );
        assert_eq!(registry.borrow().log.len(), reports);
        if recorded && status == PREEMPT_ABORTED {
            assert_eq!(
                volume.authority_event(Event::Withdraw(Cause::Planned)),
                crate::failover::serving::Outcome::Stayed(
                    crate::failover::serving::Reason::Withdrawn
                )
            );
            let report = volume.authority_report();
            assert_eq!(
                (report.withdrawal, report.flip, report.hold),
                (
                    Some(Cause::Status(deposing)),
                    None,
                    super::HoldState::Pending
                ),
                "{holds} {status:#x}: the planned exit leaves the pending rejudge running"
            );
            assert_eq!(registry.borrow().log.len(), reports);
        }
        for now in [1_200, 1_400] {
            time.set(now);
            super::gate_fixture::ticks(&mut volume, &control, 4);
        }
        let report = volume.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip),
            expected,
            "{recorded} {holds} {status:#x}: the Report after the status judges the holder alike"
        );
        assert_eq!(
            report.hold,
            if recorded {
                super::HoldState::Held
            } else {
                super::HoldState::Clear
            },
            "{recorded} {holds} {status:#x}: the rejudge holds the recorded holder"
        );
        if recorded {
            assert_eq!(
                volume.authority_event(Event::Withdraw(Cause::Planned)),
                crate::failover::serving::Outcome::Stayed(
                    crate::failover::serving::Reason::Withdrawn
                )
            );
            time.set(1_600);
            super::gate_fixture::ticks(&mut volume, &control, 4);
            let report = volume.authority_report();
            assert_eq!(
                (report.withdrawal, report.flip, report.hold),
                (Some(Cause::Status(deposing)), None, super::HoldState::Held),
                "{holds} {status:#x}: the planned exit leaves the held status withdrawal as it is"
            );
            assert_eq!(registry.borrow().log.len(), reports + 1);
        }
        if recorded && status == PREEMPT_ABORTED {
            // With the rejudge done, the status cause alone makes a successor observation supersede the hold.
            volume.authority_event(Event::Withdraw(Cause::Flipped));
            let report = volume.authority_report();
            assert_eq!(
                (report.withdrawal, report.hold),
                (Some(Cause::Status(deposing)), super::HoldState::Superseded),
                "{holds} {status:#x}: the successor observation supersedes the held status withdrawal"
            );
        } else {
            // A flip request ends the hold, and a successor observation after it supersedes nothing.
            if recorded {
                volume.authority_event(Event::Withdraw(Cause::Attachment));
                let report = volume.authority_report();
                assert_eq!(
                    (report.flip, report.hold),
                    (Some(target), super::HoldState::Clear),
                    "{holds} {status:#x}: a retirement trigger's flip ends the held judgment"
                );
            }
            volume.authority_event(Event::Withdraw(Cause::Flipped));
            let report = volume.authority_report();
            assert_eq!(
                (report.flip, report.hold),
                (Some(target), super::HoldState::Clear),
                "{recorded} {holds} {status:#x}: a successor after the flip request supersedes no hold"
            );
        }
        assert_eq!(
            registry.borrow().log.len(),
            reports + usize::from(recorded),
            "{recorded} {holds} {status:#x}: one Report after the status, and none after the flip request"
        );
    }
}

/// STATUS-REJUDGE keeps the periodic Report through a post-status Report that gives no observation: the first
/// Report after the status has its bytes withheld and decides nothing, and the next one judges the unrecorded holder
/// and requests the flip once, after which no Report follows.
#[test]
fn a_post_status_report_without_an_observation_keeps_the_rejudge() {
    use super::bootstrap_tests::submitted;
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, PREEMPT_ABORTED, Registrant};
    use crate::failover::serving::{Deposing, ReportTrigger};
    use crate::storage::device::sim::Fault;
    use crate::storage::device::{DeviceStatus, Operation, ReportError};
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let mut authority = super::ServingAuthority::fixture();
    authority.recorded = Some(Box::new([]));
    let target = authority.session().target();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    hold_the_bootstrap_read(&mut volume, &control);
    let read = submitted(&control, Operation::Read)[0].0;
    control.fault(
        read,
        Fault::Status(DeviceStatus::Nvme(PREEMPT_ABORTED << 1)),
    );
    control.set_halted(false);
    super::gate_fixture::ticks(&mut volume, &control, 2);
    {
        let mut registry = registry.borrow_mut();
        for entry in &mut registry.entries {
            entry.holder = false;
        }
        registry.entries.push(Registrant {
            cntlid: 20,
            holder: true,
            pair: foreign(),
        });
        registry.report_check = Some(ReportError::Truncated);
    }
    let status = Some(Cause::Status(Deposing::PreemptAborted));
    let reports = registry.borrow().log.len();
    time.set(200);
    super::gate_fixture::ticks(&mut volume, &control, 4);
    let report = volume.authority_report();
    assert_eq!(
        (report.state, report.withdrawal, report.flip),
        (State::Withdrawn, status, None),
        "a Report with withheld bytes decides nothing"
    );
    assert_eq!(
        report.hold,
        super::HoldState::Pending,
        "the deposing status awaits its rejudge"
    );
    assert_eq!(
        report.registrants,
        Some(super::RegistrantJudgment::Refused(NotSole::Unreadable)),
        "the parser's refusal of the withheld bytes is the last judgment"
    );
    assert_eq!(registry.borrow().log.len(), reports + 1);
    registry.borrow_mut().report_check = None;
    time.set(400);
    super::gate_fixture::ticks(&mut volume, &control, 4);
    let report = volume.authority_report();
    assert_eq!(
        (report.withdrawal, report.flip),
        (
            ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
            Some(target)
        ),
        "the next Report judges the unrecorded holder"
    );
    assert_eq!(registry.borrow().log.len(), reports + 2);
    for now in [600, 800] {
        time.set(now);
        super::gate_fixture::ticks(&mut volume, &control, 4);
    }
    assert_eq!(
        registry.borrow().log.len(),
        reports + 2,
        "no Report follows the judgment"
    );
}

/// STATUS-REJUDGE: a preempt deposes the serving owner while no Report is outstanding, or while the outstanding
/// Report shows the own pair holding, as it does when that Report ran before the preempt. The deposing status
/// withdraws the owner with no flip request, and Withdrawn keeps the periodic Report until one submitted after the
/// status is judged: an unrecorded holder requests the flip once within the next period, a recorded holder
/// holds with no request, and no Report follows that judgment.
#[test]
fn a_deposing_status_with_no_judging_report_outstanding_takes_one_more_report() {
    use super::bootstrap_tests::submitted;
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, PREEMPT_ABORTED, Registrant};
    use crate::failover::serving::{Deposing, ReportTrigger};
    use crate::storage::device::sim::Fault;
    use crate::storage::device::{DeviceStatus, Operation};
    for (recorded, outstanding) in [(true, false), (false, false), (true, true), (false, true)] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(if recorded {
            Box::new([foreign()]) as Box<[_]>
        } else {
            Box::new([])
        });
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        hold_the_bootstrap_read(&mut volume, &control);
        assert!(
            volume.authority.report.is_none(),
            "no Report is outstanding"
        );
        if outstanding {
            registry.borrow_mut().budget = Some(0);
            time.set(200);
            super::gate_fixture::ticks(&mut volume, &control, 2);
            assert!(volume.authority.report.is_some(), "a Report is outstanding");
        }
        let read = submitted(&control, Operation::Read)[0].0;
        control.fault(
            read,
            Fault::Status(DeviceStatus::Nvme(PREEMPT_ABORTED << 1)),
        );
        control.set_halted(false);
        super::gate_fixture::ticks(&mut volume, &control, 2);
        if outstanding {
            assert!(
                volume.authority.report.is_some(),
                "the status precedes the Report's terminal"
            );
            registry.borrow_mut().budget = None;
            super::gate_fixture::ticks(&mut volume, &control, 2);
        }
        // The preempt's effect on the reservation, after the outstanding Report showed the own pair holding.
        {
            let mut registry = registry.borrow_mut();
            for entry in &mut registry.entries {
                entry.holder = false;
            }
            registry.entries.push(Registrant {
                cntlid: 20,
                holder: true,
                pair: foreign(),
            });
        }
        let report = volume.authority_report();
        let status = Some(Cause::Status(Deposing::PreemptAborted));
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, status, None),
            "{recorded} {outstanding}: the status withdraws and requests nothing"
        );
        assert!(volume.authority.report.is_none());
        let reports = registry.borrow().log.len();
        time.set(time.get() + 200);
        super::gate_fixture::ticks(&mut volume, &control, 4);
        let expected = if recorded {
            (status, None)
        } else {
            (
                ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
                Some(target),
            )
        };
        let report = volume.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, expected.0, expected.1),
            "{recorded} {outstanding}: a recorded holder holds, and an unrecorded holder requests the flip once"
        );
        assert_eq!(registry.borrow().log.len(), reports + 1);
        for _ in 0..2 {
            time.set(time.get() + 200);
            super::gate_fixture::ticks(&mut volume, &control, 4);
        }
        assert_eq!(
            registry.borrow().log.len(),
            reports + 1,
            "{recorded} {outstanding}: no Report follows the judgment"
        );
    }
}

/// SupersededRequestsNoFlip at the driver: a command of the tenure completes with a deposing status, and the
/// reservation then shows a holder outside the recorded pairs. The owner observes a shard record naming a successor
/// before that terminal or after it. Either way the tenure's `(g, owner, E)` is stale, so the withdrawal keeps its
/// first cause, requests no flip, and submits no Report to judge the holder. Without the observation the same
/// terminal is followed by one Report, which requests the flip: the request this rule withholds.
#[test]
fn a_late_driver_terminal_after_a_successor_observation_requests_no_flip() {
    use super::bootstrap_tests::submitted;
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::{NotSole, PREEMPT_ABORTED, Registrant};
    use crate::failover::serving::{Deposing, ReportTrigger};
    use crate::storage::device::sim::Fault;
    use crate::storage::device::{DeviceStatus, Operation};
    for (observed, planned) in [
        (Some(true), false),
        (Some(false), false),
        (None, false),
        (None, true),
    ] {
        let flip_closed = observed.is_some() || planned;
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([]));
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        hold_the_bootstrap_read(&mut volume, &control);
        if observed == Some(true) {
            volume.authority_event(Event::Withdraw(Cause::Flipped));
        }
        if planned {
            volume.authority_event(Event::Withdraw(Cause::Planned));
        }
        let before = registry.borrow().log.len();
        let read = submitted(&control, Operation::Read)[0].0;
        control.fault(
            read,
            Fault::Status(DeviceStatus::Nvme(PREEMPT_ABORTED << 1)),
        );
        control.set_halted(false);
        super::gate_fixture::ticks(&mut volume, &control, 2);
        {
            let mut registry = registry.borrow_mut();
            for entry in &mut registry.entries {
                entry.holder = false;
            }
            registry.entries.push(Registrant {
                cntlid: 20,
                holder: true,
                pair: foreign(),
            });
        }
        let first = if observed == Some(true) {
            Cause::Flipped
        } else if planned {
            Cause::Planned
        } else {
            Cause::Status(Deposing::PreemptAborted)
        };
        assert_eq!(
            volume.authority.refusal,
            Some(super::AuthorityRefusal::PreemptAborted),
            "{observed:?} {planned}: the late terminal reached the authority"
        );
        let report = volume.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip),
            (State::Withdrawn, Some(first), None),
            "{observed:?} {planned}: the late terminal requests nothing"
        );
        let status_first = observed != Some(true) && !planned;
        assert_eq!(
            report.hold,
            if status_first {
                super::HoldState::Pending
            } else {
                super::HoldState::Clear
            },
            "{observed:?} {planned}: a deposing status that withdrew the tenure awaits its rejudge"
        );
        if observed == Some(false) {
            volume.authority_event(Event::Withdraw(Cause::Flipped));
            assert_eq!(
                volume.authority_report().withdrawal,
                Some(first),
                "the withdrawal keeps the status as its cause"
            );
            assert_eq!(
                volume.authority_report().hold,
                super::HoldState::Superseded,
                "the successor observation superseded the status withdrawal"
            );
        }
        let reports = registry.borrow().log.len();
        time.set(time.get() + 200);
        super::gate_fixture::ticks(&mut volume, &control, 4);
        let judged = usize::from(!flip_closed);
        assert_eq!(
            registry.borrow().log.len(),
            reports + judged,
            "{observed:?} {planned}: a Report judges the holder only while the flip is open, which a successor \
             observation (SupersededRequestsNoFlip) and a planned withdrawal (TransferRetainsVolume) end"
        );
        let expected = if flip_closed {
            (Some(first), None)
        } else {
            (
                ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
                Some(target),
            )
        };
        let report = volume.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip),
            expected,
            "{observed:?} {planned}: the Report requests the flip only with no successor observation and no planned \
             withdrawal before it"
        );
        for _ in 0..2 {
            time.set(time.get() + 200);
            super::gate_fixture::ticks(&mut volume, &control, 4);
        }
        assert_eq!(
            registry.borrow().log.len(),
            reports + judged,
            "{observed:?} {planned}: no Report follows the judgment"
        );
        if planned {
            assert_eq!(
                registry.borrow().log.len(),
                before,
                "a deposing status after a planned withdrawal submits no Report"
            );
        }
    }
}

/// WINDOW-IS-AVAILABILITY (`failover/serving.rs` module doc): "a clock fault closes the window without moving the state".
/// The serving clock is the caller's callback, so its second reading inside a deadline sample, the one that follows `clear_suspend`, can unwind. The window closes before the fault is acknowledged, so a caller that survives the unwind is refused `WindowExpired` on its next healthy reading and after its next poll, unless the tick that unwound left the volume lost.
/// `authority_event` runs the sample outside every tick, so there the closed window is the only fence.
#[test]
fn a_clock_fault_whose_second_reading_unwinds_does_not_leave_the_window_open() {
    use crate::failover::serving::{Denial, Operation};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    /// The first reading is a fault, the second unwinds, and every later one reads 10.
    struct Script(Cell<usize>);
    impl ServingClock for Script {
        fn now_us(&self) -> Option<u64> {
            let at = self.0.get();
            self.0.set(at + 1);
            assert_ne!(at, 1, "clock callback");
            (at != 0).then_some(10)
        }
    }
    #[derive(Debug, Clone, Copy)]
    enum Entry {
        Terminals,
        Storage,
        Event,
    }
    let mut open = Vec::new();
    for entry in [Entry::Terminals, Entry::Storage, Entry::Event] {
        let storage = storage_with(|_| {});
        let arena = arena_with(4, 5);
        let mut dev = Device::new(&storage, &arena);
        let mut out = Vec::with_capacity(8);
        let time = clock(&mut dev);
        time.set(10);
        dev.volume.poll_storage(0, &mut out);
        assert_eq!(
            dev.volume
                .admit_authority(Operation::Fill, dev.volume.serving_token())
                .err(),
            None,
            "premise: the window is open before the fault"
        );
        dev.volume.authority.clock = Box::new(Script(Cell::new(0)));
        let unwound = catch_unwind(AssertUnwindSafe(|| match entry {
            Entry::Terminals => dev.volume.poll_terminals(0, &out),
            Entry::Storage => {
                dev.volume.poll_storage(0, &mut out);
            }
            Entry::Event => {
                dev.volume.authority_event(Event::Readiness(
                    crate::failover::serving::Readiness::ReadReady {
                        token: dev.volume.serving_token().unwrap(),
                    },
                ));
            }
        }));
        assert!(
            unwound.is_err(),
            "premise: the second reading unwound {entry:?}"
        );
        let lost = dev.volume.is_lost();
        let admitted = dev
            .volume
            .admit_authority(Operation::Fill, dev.volume.serving_token());
        dev.volume.poll_storage(0, &mut out);
        let after = dev
            .volume
            .admit_authority(Operation::Fill, dev.volume.serving_token());
        assert_eq!(
            dev.volume.authority_report().refusal,
            Some(AuthorityRefusal::Clock),
            "{entry:?}"
        );
        if !lost && (admitted, after) != (Err(Denial::WindowExpired), Err(Denial::WindowExpired)) {
            open.push((entry, admitted.is_ok(), after.is_ok()));
        }
    }
    assert!(
        open.is_empty(),
        "a clock fault leaves the volume lost or its window closed; live and admitted as (entry, at once, after the next poll): {open:?}"
    );
}

/// The read side of the same fault, against the fence [`an_expired_window_fences_read_submission_and_arrived_bytes`] asserts for a window closed without an unwind: after a clock fault whose second reading unwound `poll_storage`, a new read is refused or the volume is lost, and no `Chunk` is handed off.
#[test]
fn a_clock_fault_whose_second_reading_unwinds_hands_off_no_chunk() {
    use super::volume_tests::{CHUNK, SESSION, TICK, arena, attach, place, record, storage};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    /// The first reading is a fault, the second unwinds, and every later one reads 10.
    struct Script(Cell<usize>);
    impl ServingClock for Script {
        fn now_us(&self) -> Option<u64> {
            let at = self.0.get();
            self.0.set(at + 1);
            assert_ne!(at, 1, "clock callback");
            (at != 0).then_some(10)
        }
    }
    let storage = storage(1);
    let arena = arena();
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let time = Rc::new(Cell::new(10));
    volume.authority.clock = Box::new(Clock(Rc::clone(&time)));
    let record = record(0, 0, CHUNK, SESSION, 35);
    place(&storage, &control, &record);
    let mut out = Vec::with_capacity(8);
    volume.poll_storage(0, &mut out);
    volume.authority.clock = Box::new(Script(Cell::new(0)));
    let unwound = catch_unwind(AssertUnwindSafe(|| volume.poll_storage(0, &mut out)));
    assert!(
        unwound.is_err(),
        "premise: the second reading unwound the poll"
    );
    let lost = volume.is_lost();
    let read = volume.read_raw(&record.read, u64::MAX);
    if let Ok(op) = read {
        let _ = volume.grant_read(op);
        for _ in 0..4 {
            control.tick(64);
            volume.poll_storage(0, &mut out);
        }
    }
    let chunks = out
        .iter()
        .filter(|event| matches!(event, super::ReadEvent::Chunk { .. }))
        .count();
    assert!(
        lost || (read.is_err() && chunks == 0),
        "after the fault the volume is lost or reads stay fenced: lost {lost}, read admitted {}, chunks handed off {chunks}",
        read.is_ok()
    );
}

/// The count of Reports in the driver's log of reservation commands.
fn reports(log: &[super::super::device::ReservationCommand]) -> usize {
    use super::super::device::ReservationCommand;
    log.iter()
        .filter(|command| matches!(command, ReservationCommand::Report { .. }))
        .count()
}

/// Passes the attach gate on the reserving fixture, moves the machine to `state`, lets one periodic Report out with
/// its terminal withheld and sets the serving clock exactly to `next_report`, where the Report's age equals its
/// deadline and so has not expired. Two polls there leave the pending Report as it was and submit nothing; the
/// released terminal then clears it, and the next Report is out within two more polls.
fn one_report_at_a_time(state: State) {
    use super::gate_fixture::{arena, attach_reserving, storage, ticks};
    use crate::failover::serving::Readiness;
    let arena = arena();
    let storage = storage();
    let (mut volume, control, registry) = attach_reserving(
        &storage,
        &arena,
        crate::storage::ServingAuthority::fixture(),
    );
    let time = Rc::new(Cell::new(10));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    ticks(&mut volume, &control, 8);
    assert_eq!(registry.borrow().log.len(), 3, "Register, Acquire, Report");
    assert_eq!(reports(&registry.borrow().log), 1, "the gate's Report");
    assert!(
        volume.authority.report.is_none(),
        "the gate's Report applied"
    );
    if state == State::Serving {
        let token = volume.serving_token().expect("the fixture holds a token");
        volume
            .authority
            .machine
            .step(Event::Readiness(Readiness::ReadReady { token }));
        volume.authority_effects();
    }
    assert_eq!(volume.authority_state(), state);

    let period = volume.authority.bounds.report_period();
    let deadline = volume.authority.bounds.report_deadline();
    assert_eq!((period, deadline), (100, 100), "the fixture's bounds");
    registry.borrow_mut().budget = Some(0);
    let submitted = 10 + period;
    time.set(submitted);
    ticks(&mut volume, &control, 1);
    assert_eq!(
        reports(&registry.borrow().log),
        2,
        "{state:?}: the periodic Report"
    );
    let pending = volume.authority.report;
    let (_, triple, at) = pending.expect("the periodic Report is pending");
    assert_eq!((triple, at), (volume.serving_token(), submitted));
    assert_eq!(volume.authority.next_report, submitted + period);

    time.set(volume.authority.next_report);
    assert_eq!(
        time.get() - at,
        deadline,
        "{state:?}: at its deadline, not past it"
    );
    for poll in 0..2 {
        ticks(&mut volume, &control, 1);
        assert_eq!(
            volume.authority.now,
            submitted + period,
            "{state:?}: the clock was read"
        );
        assert!(
            !volume.authority_report_due(),
            "{state:?} poll {poll}: no Report is due while one is pending"
        );
        assert_eq!(
            volume.authority.report, pending,
            "{state:?} poll {poll}: the pending Report keeps its token, triple and time"
        );
        assert_eq!(
            (reports(&registry.borrow().log), registry.borrow().log.len()),
            (2, 4),
            "{state:?} poll {poll}: the driver took one periodic Report"
        );
        assert_eq!(volume.authority_state(), state, "{state:?} poll {poll}");
        assert!(volume.authority.expired.is_none(), "{state:?} poll {poll}");
    }

    registry.borrow_mut().budget = None;
    ticks(&mut volume, &control, 2);
    assert_eq!(volume.authority_state(), state);
    assert_eq!(
        (reports(&registry.borrow().log), registry.borrow().log.len()),
        (3, 5),
        "{state:?}: once the terminal applied, the Report due since `next_report` went out"
    );
    assert_ne!(
        volume.authority.report, pending,
        "{state:?}: the withheld Report is no longer the pending one"
    );
}

/// A volume serves only inside a window that a certified Report opened, and the end of its periodic Reports leaves
/// that so. A Report sent at 200 opens a window of 1,000. With the Reports ended there, none is due at any later
/// period, a read is admitted at 1,199 and refused at 1,200. With one more Report out at the end, sent at 300 and
/// answered behind it, that one still opens its window, once: a read is admitted at 1,299 and refused at 1,300.
/// The control keeps its Reports: one goes out at each period and a read at 1,200 is admitted.
#[test]
fn a_volume_whose_reports_ended_sends_none_and_its_standing_window_ends_at_its_own_time() {
    use super::gate_fixture::{arena, attach_reserving, bounds_with, limits, own, storage, ticks};
    use crate::failover::serving::{Denial, Machine, Operation, Readiness};
    const WINDOW: u64 = 1_000;
    for (ends, out) in [(true, false), (true, true), (false, false)] {
        let bounds = bounds_with(limits(), WINDOW, 0);
        let session = crate::storage::next_session();
        let time = Rc::new(Cell::new(0));
        let authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(Clock(Rc::clone(&time))),
            session,
        );
        let (arena, storage) = (arena(), storage());
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        ticks(&mut volume, &control, 64);
        let token = volume.serving_token().expect("the gate passed");
        (volume.authority.machine).step(Event::Readiness(Readiness::ReadReady { token }));
        volume.authority_effects();
        assert_eq!(volume.authority_state(), State::Serving);
        time.set(200);
        ticks(&mut volume, &control, 8);
        let sent = reports(&registry.borrow().log);
        assert_eq!(
            (volume.authority.report, volume.authority.next_report),
            (None, 300),
            "premise: the Report sent at 200 was certified, and the next is due at 300"
        );
        if out {
            registry.borrow_mut().budget = Some(0);
            time.set(300);
            ticks(&mut volume, &control, 1);
            assert!(volume.authority.report.is_some(), "premise: one is out");
        }
        if ends {
            volume.end_reports();
        }
        registry.borrow_mut().budget = None;
        for at in [300, 400, 500, 600, 700, 800, 900, 1_000, 1_100, 1_199] {
            time.set(at);
            volume.authority_deadlines();
            assert_eq!(volume.authority_report_due(), !ends && at < 1_199, "{at}");
            ticks(&mut volume, &control, 8);
        }
        let more = reports(&registry.borrow().log) - sent;
        let (behind, close) = match (ends, out) {
            (true, false) => (0, 200 + WINDOW),
            (true, true) => (1, 300 + WINDOW),
            (false, _) => (9, 200 + WINDOW),
        };
        assert_eq!(more, behind, "the Reports behind 200");
        let read = |volume: &super::attach::Volume<'_, '_, _, _>| {
            (volume.admit_authority(Operation::Read, volume.serving_token())).map(drop)
        };
        time.set(close - 1);
        assert_eq!(read(&volume), Ok(()), "a read inside the window");
        time.set(close);
        let expected = match ends {
            true => Err(Denial::WindowExpired),
            false => Ok(()),
        };
        assert_eq!(
            read(&volume),
            expected,
            "a read at {close}, Reports ended: {ends}, one out: {out}"
        );
        assert_eq!(volume.authority_state(), State::Serving, "no withdrawal");
    }
}

/// While a recovering volume's periodic Report is pending, a tick at the next Report's time submits none: `authority_report_due` is false, the pending Report keeps its command token, serving token and submit time, and the driver has taken one periodic Report. Once the terminal applies, the next Report goes out.
#[test]
fn a_recovering_volume_submits_no_report_while_one_is_pending() {
    one_report_at_a_time(State::Recovering);
}

/// A serving volume likewise submits no Report while its periodic Report is pending, and submits the next one once the terminal applies.
#[test]
fn a_serving_volume_submits_no_report_while_one_is_pending() {
    one_report_at_a_time(State::Serving);
}

/// A Report of the own pair that completes with no bytes to judge is the last evaluated Report: after a sole own
/// Report, a failed Report reads `Unreadable` with no own-record count, so the judgment, the hold and the count
/// describe the same Report.
#[test]
fn a_failed_report_after_a_sole_one_reads_unreadable() {
    use super::gate_fixture::{arena, attach_reserving};
    use super::{HoldState, RegistrantJudgment};
    use crate::failover::evidence::NotSole;
    use crate::storage::device::DeviceStatus;
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut volume, control, registry) =
        attach_reserving(&storage, &arena, super::ServingAuthority::fixture());
    let time = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut volume, &control, 64);
    let report = volume.authority_report();
    assert_eq!(
        (report.registrants, report.hold, report.own_records),
        (Some(RegistrantJudgment::Sole), HoldState::Clear, Some(1)),
        "the gate's Report shows the own pair alone"
    );
    registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(0x6 << 1));
    let reports = registry.borrow().log.len();
    time.set(1_000);
    super::gate_fixture::ticks(&mut volume, &control, 8);
    assert!(
        registry.borrow().log.len() > reports,
        "a periodic Report went out"
    );
    let report = volume.authority_report();
    assert_eq!(
        (report.registrants, report.hold, report.own_records),
        (
            Some(RegistrantJudgment::Refused(NotSole::Unreadable)),
            HoldState::Clear,
            None
        ),
        "the failed Report replaces the sole judgment"
    );
}

/// The closed snapshot: the judgment, the hold, the own-record count, the deferral flag, the recorded refusal and
/// the submission of the Report the poll reads.
type ClosedSnapshot = (
    Option<super::RegistrantJudgment>,
    super::HoldState,
    Option<u32>,
    bool,
    Option<AuthorityRefusal>,
    Result<u64, crate::storage::PolledRefusal>,
);

fn closed_snapshot(
    volume: &super::Volume<
        '_,
        '_,
        super::super::test_platform::TestPlatform,
        super::gate_fixture::Reserving,
    >,
) -> ClosedSnapshot {
    let report = volume.authority_report();
    (
        report.registrants,
        report.hold,
        report.own_records,
        report.pending,
        report.refusal,
        volume
            .poll_report()
            .map(|polled| polled.report().submitted_at),
    )
}

/// A closed machine keeps the snapshot it closed with: a periodic Report outstanding when the volume closes reaches
/// its terminal afterwards and changes none of the judgment, the hold, the own-record count, the deferral flag, the
/// recorded refusal or the Report the poll reads. The rows: a sole Report, which an open machine takes as the poll's
/// evidence; a failed one, which an open machine reads `Unreadable` with no own-record count and records as
/// `ReportMalformed`; and one listing an unrecorded non-holding registrant, which an open machine defers.
#[test]
fn a_report_that_ends_after_the_close_leaves_the_closed_snapshot() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use super::{HoldState, RegistrantJudgment};
    use crate::failover::evidence::Registrant;
    use crate::storage::device::DeviceStatus;
    let unknown = crate::failover::evidence::Pair {
        exhid: crate::failover::identity::Exhid::new([0x44; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((9 << 32) | 9).unwrap(),
    };
    let mut changed = Vec::new();
    for row in ["sole", "failed", "deferring"] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([]));
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        let report = volume.authority_report();
        assert_eq!(
            (
                report.registrants,
                report.hold,
                report.own_records,
                report.pending
            ),
            (
                Some(RegistrantJudgment::Sole),
                HoldState::Clear,
                Some(1),
                false
            ),
            "{row}: the gate's Report"
        );
        {
            let mut registry = registry.borrow_mut();
            registry.budget = Some(0);
            match row {
                "failed" => registry.report_status = Some(DeviceStatus::Nvme(0x6 << 1)),
                "deferring" => registry.entries.push(Registrant {
                    cntlid: 20,
                    holder: false,
                    pair: unknown,
                }),
                _ => {}
            }
        }
        time.set(1_000);
        let mut rounds = 0;
        while volume.authority.report.is_none() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "{row}: a periodic Report is submitted");
        }
        volume.authority_event(Event::Close);
        assert_eq!(volume.authority_state(), State::Closed);
        let closed = closed_snapshot(&volume);
        registry.borrow_mut().budget = None;
        let mut rounds = 0;
        while volume.authority.report.is_some() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "{row}: the Report reaches its terminal");
        }
        assert_eq!(volume.authority_state(), State::Closed);
        let after = closed_snapshot(&volume);
        if after != closed {
            changed.push((row, closed, after));
        }
    }
    assert_eq!(
        changed,
        [],
        "(row, snapshot at the close, snapshot after the Report's terminal) of each changed snapshot"
    );
}

/// A closed machine keeps a superseded hold. A Report shows nobody holding and withdraws the tenure with
/// `Cause::Unheld`; a deposing status then arrives with no Report outstanding and awaits its rejudge, keeping
/// `Cause::Unheld` as the cause. A Report submitted for that rejudge is outstanding when a successor observation
/// supersedes the hold and the machine closes; its terminal after the close leaves the hold `Superseded`. Control:
/// the same Report on a machine that stays withdrawn leaves it `Superseded` as well.
#[test]
fn a_rejudge_report_that_ends_after_the_close_leaves_the_superseded_hold() {
    use super::HoldState;
    use super::bootstrap_tests::submitted;
    use super::gate_fixture::{arena, attach_reserving, foreign};
    use crate::failover::evidence::PREEMPT_ABORTED;
    use crate::storage::device::sim::Fault;
    use crate::storage::device::{DeviceStatus, Operation};
    let mut changed = Vec::new();
    for close in [true, false] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([foreign()]));
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        // A halted device executes nothing: the gate passes through the reservation double, and the bootstrap's
        // first read stays pending for the status.
        hold_the_bootstrap_read(&mut volume, &control);
        for entry in &mut registry.borrow_mut().entries {
            entry.holder = false;
        }
        time.set(1_000);
        super::gate_fixture::ticks(&mut volume, &control, 4);
        let report = volume.authority_report();
        assert_eq!(
            (report.state, report.withdrawal, report.flip, report.hold),
            (State::Withdrawn, Some(Cause::Unheld), None, HoldState::Held),
            "{close}: nobody holding withdraws with no flip"
        );
        assert!(
            volume.authority.report.is_none(),
            "no Report is outstanding"
        );
        let read = submitted(&control, Operation::Read)[0].0;
        control.fault(
            read,
            Fault::Status(DeviceStatus::Nvme(PREEMPT_ABORTED << 1)),
        );
        control.set_halted(false);
        super::gate_fixture::ticks(&mut volume, &control, 2);
        let report = volume.authority_report();
        assert_eq!(
            (report.withdrawal, report.hold),
            (Some(Cause::Unheld), HoldState::Pending),
            "{close}: the status keeps the first cause and awaits its rejudge"
        );
        registry.borrow_mut().budget = Some(0);
        let mut rounds = 0;
        while volume.authority.report.is_none() {
            time.set(time.get() + 200);
            super::gate_fixture::ticks(&mut volume, &control, 2);
            rounds += 1;
            assert!(rounds < 8, "{close}: the rejudge's Report is submitted");
        }
        volume.authority_event(Event::Withdraw(Cause::Flipped));
        let report = volume.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip, report.hold),
            (Some(Cause::Unheld), None, HoldState::Superseded),
            "{close}: the successor observation supersedes the pending rejudge of a tenure that withdrew unheld"
        );
        if close {
            volume.authority_event(Event::Close);
            assert_eq!(volume.authority_state(), State::Closed);
        }
        let closed = closed_snapshot(&volume);
        registry.borrow_mut().budget = None;
        let mut rounds = 0;
        while volume.authority.report.is_some() {
            super::gate_fixture::ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "{close}: the Report reaches its terminal");
        }
        let after = closed_snapshot(&volume);
        if after != closed {
            changed.push((close, closed, after));
        }
    }
    assert_eq!(
        changed,
        [],
        "(closed, snapshot before the rejudge's terminal, snapshot after it) of each changed snapshot"
    );
}

/// A closed machine keeps the refusal it closed with: a read outstanding at the close that ends with a deposing
/// status (`PREEMPT_ABORTED`) leaves the closed snapshot as it was, while the same status on the open machine records
/// `PreemptAborted` and withdraws the tenure.
#[test]
fn a_deposing_status_after_the_close_leaves_the_closed_snapshot() {
    use super::bootstrap_tests::submitted;
    use super::gate_fixture::{arena, attach_reserving};
    use crate::failover::evidence::PREEMPT_ABORTED;
    use crate::storage::device::sim::Fault;
    use crate::storage::device::{DeviceStatus, Operation};
    let mut changed = Vec::new();
    for close in [true, false] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, _registry) =
            attach_reserving(&storage, &arena, super::ServingAuthority::fixture());
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        hold_the_bootstrap_read(&mut volume, &control);
        if close {
            volume.authority_event(Event::Close);
            assert_eq!(volume.authority_state(), State::Closed);
        }
        let before = closed_snapshot(&volume);
        let read = submitted(&control, Operation::Read)[0].0;
        control.fault(
            read,
            Fault::Status(DeviceStatus::Nvme(PREEMPT_ABORTED << 1)),
        );
        control.set_halted(false);
        super::gate_fixture::ticks(&mut volume, &control, 2);
        let after = closed_snapshot(&volume);
        if after != before {
            changed.push((close, after.4, volume.authority_state()));
        }
    }
    assert_eq!(
        changed,
        [(
            false,
            Some(AuthorityRefusal::PreemptAborted),
            State::Withdrawn
        )],
        "(closed, refusal, state) of each snapshot the status changed: the open machine's alone"
    );
}

/// A serving clock that reads the cell's time, then moves the cell to the armed time: the reading that opens a poll
/// lies before a deadline and every later reading of that poll past it.
struct Stepping {
    time: Rc<Cell<u64>>,
    then: Rc<Cell<Option<u64>>>,
}
impl ServingClock for Stepping {
    fn now_us(&self) -> Option<u64> {
        let now = self.time.get();
        if let Some(then) = self.then.take() {
            self.time.set(then);
        }
        Some(now)
    }
}

struct FaultyStepping {
    time: Rc<Cell<Option<u64>>>,
    then: Rc<Cell<Option<u64>>>,
}
impl ServingClock for FaultyStepping {
    fn now_us(&self) -> Option<u64> {
        let now = self.time.get();
        if let Some(then) = self.then.take() {
            self.time.set(Some(then));
        }
        now
    }
}

/// A closed machine keeps the snapshot it closed with past a Report's deadline. A periodic Report outstanding at
/// the close passes its deadline and leaves the recorded refusal and the Report the poll reads as they were, while
/// the open machine records `ReportTimeout`. The rows: an uncollected Report, which the deadline detaches, which
/// an open machine's poll reads `Unreadable`, and whose late terminal counts stale; and a Report whose terminal the
/// poll collected before the deadline pass that follows the collection, which stays the expired Report until that
/// terminal applies and which an open machine's poll takes as its evidence.
#[test]
fn a_report_that_times_out_after_the_close_leaves_the_closed_snapshot() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    let mut changed = Vec::new();
    for (collected, close) in [(false, true), (false, false), (true, true), (true, false)] {
        let row = (collected, close);
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(Box::new([]));
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        let then = Rc::new(Cell::new(None));
        volume.set_serving_clock(Box::new(Stepping {
            time: Rc::clone(&time),
            then: Rc::clone(&then),
        }));
        ticks(&mut volume, &control, 64);
        assert!(
            volume.poll_report().is_ok(),
            "{row:?}: the gate's Report is the poll's evidence"
        );
        registry.borrow_mut().budget = Some(0);
        time.set(1_000);
        let mut rounds = 0;
        while volume.authority.report.is_none() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "{row:?}: a periodic Report is submitted");
        }
        let (command, _, submitted) = volume.authority.report.expect("the periodic Report");
        if close {
            volume.authority_event(Event::Close);
            assert_eq!(volume.authority_state(), State::Closed);
        }
        let before = closed_snapshot(&volume);
        let stale = volume.report.stale;
        let past = submitted + volume.authority.bounds.report_deadline() + 1;
        if collected {
            // The poll opens within the deadline and collects the terminal; its next deadline pass lies past it.
            registry.borrow_mut().budget = None;
            then.set(Some(past));
            ticks(&mut volume, &control, 1);
            assert_eq!(time.get(), past, "{row:?}: the poll read the clock");
            assert_eq!(
                (
                    volume.authority.report.map(|(_, _, at)| at),
                    volume.authority.expired
                ),
                ((!close).then_some(past), None),
                "{row:?}: the collected terminal consumed the expired Report, and an open machine submitted the \
                 next one in that turn"
            );
            assert_eq!(volume.report.stale, stale, "{row:?}: no stale terminal");
        } else {
            time.set(past);
            ticks(&mut volume, &control, 1);
            assert_eq!(
                (
                    volume.authority.report.map(|(_, _, at)| at),
                    volume.authority.expired
                ),
                ((!close).then_some(past), None),
                "{row:?}: the deadline detaches the uncollected Report, and an open machine submitted the next \
                 one in that turn"
            );
            assert!(
                !volume.table.timeout_report(command),
                "{row:?}: the Report's command is timed out once"
            );
        }
        let after = closed_snapshot(&volume);
        if after != before {
            changed.push((row, after.4, after.5));
        }
        if !collected && close {
            registry.borrow_mut().budget = None;
            ticks(&mut volume, &control, 2);
            assert_eq!(
                volume.report.stale,
                stale + 1,
                "{row:?}: the late terminal counts stale"
            );
            let late = closed_snapshot(&volume);
            if late != after {
                changed.push((row, late.4, late.5));
            }
        }
    }
    assert_eq!(
        changed,
        [
            (
                (false, false),
                Some(AuthorityRefusal::ReportTimeout),
                Err(crate::storage::PolledRefusal::UNREADABLE)
            ),
            (
                (true, false),
                Some(AuthorityRefusal::ReportTimeout),
                Ok(1_000)
            ),
        ],
        "((collected, closed), refusal, the poll's Report) of each snapshot the deadline changed: the open machine's alone"
    );
}

/// On the Report basis, `authority_event` refuses an in-window root read on the same pass that records the clock
/// fault.
#[test]
fn a_root_read_dated_inside_the_window_a_clock_fault_closed_is_refused_on_the_report_basis() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{MetadataKind, Outcome};
    for fault in [None, Some(40)] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, _registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(Some(0)));
        volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        assert_eq!(
            volume.window_basis(),
            Some(crate::storage::Basis::Report),
            "premise: the volume crossed on the Report basis"
        );
        let token = volume.serving_token().expect("a serving token");
        let root = |now| Event::Metadata {
            token,
            now,
            kind: MetadataKind::CheckpointRoot,
        };
        time.set(Some(60));
        assert!(
            matches!(volume.authority_event(root(55)), Outcome::Admitted(_)),
            "{fault:?}: premise: a root read inside the window is admitted"
        );
        time.set(fault);
        let judged = volume.authority_event(root(57));
        assert!(
            !matches!(judged, Outcome::Admitted(_)),
            "{fault:?}: {judged:?}"
        );
        assert_eq!(
            volume.authority_report().refusal,
            Some(AuthorityRefusal::Clock),
            "{fault:?}: the pass recorded the clock fault"
        );
    }
}

fn denial(outcome: crate::failover::serving::Outcome) -> Option<crate::failover::serving::Denial> {
    use crate::failover::serving::{Outcome, Rejection};
    match outcome {
        Outcome::Rejected(Rejection::AuthorityDenied(denial)) => Some(denial),
        _ => None,
    }
}

#[test]
fn a_root_read_dated_before_a_recorded_clock_fault_stays_refused_on_later_passes_of_the_report_basis()
 {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Denial, MetadataKind, Outcome};
    for fault in [None, Some(1_040)] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, _registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(Some(0)));
        volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        assert_eq!(
            volume.window_basis(),
            Some(crate::storage::Basis::Report),
            "premise: the volume crossed on the Report basis"
        );
        let token = volume.serving_token().expect("a serving token");
        let root = |now| Event::Metadata {
            token,
            now,
            kind: MetadataKind::CheckpointRoot,
        };
        let admitted = |outcome: Outcome| matches!(outcome, Outcome::Admitted(_));
        time.set(Some(1_000));
        ticks(&mut volume, &control, 8);
        time.set(Some(1_060));
        assert!(
            admitted(volume.authority_event(root(1_055))),
            "{fault:?}: premise: a root read inside the window is admitted"
        );
        let (start, _, _) = volume.serving_window();
        let start = start.expect("the periodic Report's window");
        assert!(
            start > 0 && start <= 1_055,
            "{fault:?}: premise: the window starts at {start}"
        );
        assert_eq!(
            denial(volume.authority_event(root(start - 1))),
            Some(Denial::WindowNotStarted),
            "{fault:?}: on a healthy clock a root read dated before the window's start is judged at its own date"
        );
        assert_eq!(
            volume.authority.faulted_at, None,
            "{fault:?}: premise: the clock recorded no fault"
        );
        time.set(fault);
        assert!(
            volume.authority_deadlines(),
            "{fault:?}: a pass of its own records the fault"
        );
        let (start, end, _) = volume.serving_window();
        assert_eq!(
            (start <= Some(1_055), end),
            (true, Some(1_060)),
            "{fault:?}: premise: the fault cut the window's end and kept its start"
        );
        time.set(Some(1_061));
        assert!(
            !volume.authority_deadlines(),
            "{fault:?}: premise: the next pass reads a healthy clock"
        );
        for now in [1_055, 1_057, 1_059, 1_060, 1_061] {
            assert_eq!(
                denial(volume.authority_event(root(now))),
                Some(Denial::WindowExpired),
                "{fault:?}: a healthy later pass judges a root read stamped {now} past the cut window's end"
            );
        }
        let due = 1_061 + volume.authority.bounds.report_period();
        time.set(Some(due));
        ticks(&mut volume, &control, 8);
        assert_eq!(
            volume
                .poll_report()
                .map(|polled| polled.report().submitted_at),
            Ok(due),
            "{fault:?}: premise: a Report submitted behind the fault is the poll's evidence"
        );
        let (_, end, _) = volume.serving_window();
        let end = end.expect("the new Report's window");
        assert!(
            admitted(volume.authority_event(root(due))),
            "{fault:?}: the new Report's window admits a root read dated inside it"
        );
        for (now, refused) in [
            (1_055, Denial::WindowNotStarted),
            (1_057, Denial::WindowNotStarted),
            (1_060, Denial::WindowNotStarted),
            (end, Denial::WindowExpired),
            (u64::MAX, Denial::WindowExpired),
        ] {
            assert_eq!(
                denial(volume.authority_event(root(now))),
                Some(refused),
                "{fault:?}: a root read stamped {now} lies outside the new window on the side it was stamped"
            );
        }
    }
}

#[test]
fn a_root_read_stamped_inside_a_window_an_unreadable_report_closed_is_refused() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Denial, MetadataKind, Outcome};
    use crate::storage::device::DeviceStatus;
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(Some(0)));
    volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
    ticks(&mut volume, &control, 64);
    assert_eq!(
        volume.window_basis(),
        Some(crate::storage::Basis::Report),
        "premise: the volume crossed on the Report basis"
    );
    let token = volume.serving_token().expect("a serving token");
    let root = |now| Event::Metadata {
        token,
        now,
        kind: MetadataKind::CheckpointRoot,
    };
    let admitted = |outcome: Outcome| matches!(outcome, Outcome::Admitted(_));
    time.set(Some(1_000));
    ticks(&mut volume, &control, 8);
    let (start, open_end, _) = volume.serving_window();
    let (start, open_end) = (start.expect("a window"), open_end.expect("a window"));
    let bounds = volume.authority.bounds;
    let closed = 1_000 + bounds.report_period();
    assert!(
        closed < open_end,
        "premise: the Report due at {closed} ends inside the window that ends at {open_end}"
    );
    registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(0x6 << 1));
    time.set(Some(closed));
    assert!(
        admitted(volume.authority_event(root(closed))),
        "control: a root read stamped inside the open window is admitted"
    );
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.authority_report().refusal,
        Some(AuthorityRefusal::ReportMalformed),
        "premise: the unreadable Report closed the window"
    );
    let (kept, cut, expired) = volume.serving_window();
    assert_eq!(
        (kept, cut <= Some(closed), expired.is_some()),
        (Some(start), true, true),
        "premise: the close cut the window's end at or before {closed} and kept its start"
    );
    assert_eq!(
        volume.authority.faulted_at, None,
        "premise: the clock recorded no fault"
    );
    let cut = cut.expect("the cut end");
    time.set(Some(closed + 5));
    for now in [start, start + 1, cut - 1, cut, closed, closed + 5] {
        assert_eq!(
            denial(volume.authority_event(root(now))),
            Some(Denial::WindowExpired),
            "a later pass judges a root read stamped {now} past the cut window's end"
        );
    }
    registry.borrow_mut().report_status = None;
    let renewed = closed + 5 + bounds.report_period();
    time.set(Some(renewed));
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume
            .poll_report()
            .map(|polled| polled.report().submitted_at),
        Ok(renewed),
        "premise: a Report submitted behind the close is the poll's evidence"
    );
    assert!(
        admitted(volume.authority_event(root(renewed))),
        "the new Report's window admits a root read stamped inside it"
    );
    for now in [start, cut - 1, cut, closed] {
        assert_eq!(
            denial(volume.authority_event(root(now))),
            Some(Denial::WindowNotStarted),
            "a root read stamped {now}, before the close, lies before the new window's start"
        );
    }
}

#[test]
fn a_root_read_stamped_before_a_report_basis_expiry_recorded_ahead_of_the_own_sample_is_refused() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Denial, MetadataKind, Outcome, Rejection};
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(Some(0)));
    volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
    ticks(&mut volume, &control, 64);
    assert_eq!(
        volume.window_basis(),
        Some(crate::storage::Basis::Report),
        "premise: the volume crossed on the Report basis"
    );
    let token = volume.serving_token().expect("a serving token");
    let root = |now| Event::Metadata {
        token,
        now,
        kind: MetadataKind::CheckpointRoot,
    };
    time.set(Some(1_000));
    ticks(&mut volume, &control, 8);
    let open = volume.serving_window();
    let (Some(start), Some(end), None) = open else {
        panic!("premise: an open window with no close recorded: {open:?}");
    };
    time.set(Some(start + 2));
    assert!(
        !volume.authority_deadlines(),
        "premise: a healthy pass moves the own sample past the window's start"
    );
    let own = volume.authority.now;
    let (inside, close) = (start + 1, own + 2);
    assert!(
        inside < own && close < end && volume.serving_window() == open,
        "premise: the stamp {inside} and the own sample {own} lie inside the window {open:?}, and the close \
         ahead of the sample"
    );
    let state = volume.authority_state();
    assert_eq!(state, State::Recovering, "premise: a recovering volume");
    for now in [inside, own] {
        assert!(
            matches!(volume.authority_event(root(now)), Outcome::Admitted(_)),
            "control: a read stamped {now} is admitted in the open window"
        );
    }
    volume.authority_event(Event::Expire { now: close });
    let closed = (Some(start), Some(own), Some(close));
    assert_eq!(
        (volume.serving_window(), volume.authority.faulted_at),
        (closed, None),
        "premise: the expiry ended the window at the own sample and kept its stamp, with no clock fault"
    );
    for now in [start, inside, own, close - 1] {
        assert_eq!(
            volume.authority_event(root(now)),
            Outcome::Rejected(Rejection::AuthorityDenied(Denial::WindowExpired)),
            "a read stamped {now}, before the recorded close {close}, is refused at the own sample {own}, the \
             window's end"
        );
    }
    assert_eq!(
        (
            volume.serving_window(),
            volume.authority_state(),
            volume.authority.faulted_at,
            volume.authority.now
        ),
        (closed, state, None, own),
        "the refusals change no bound, record no fault and leave the own sample before the close"
    );
    let reports = registry.borrow().reports();
    time.set(Some(close));
    volume.authority.next_report = close;
    ticks(&mut volume, &control, 8);
    assert_eq!(
        (
            registry.borrow().reports() - reports,
            volume.serving_window()
        ),
        (0, closed),
        "premise: a due Report waits at a reading at the close's stamp"
    );
    for now in [inside, close - 1, close] {
        assert_eq!(
            denial(volume.authority_event(root(now))),
            Some(Denial::WindowExpired),
            "a read stamped {now} is refused while the own sample stands at the recorded close {close}"
        );
    }
    time.set(Some(close + 1));
    ticks(&mut volume, &control, 8);
    let (renewed, _, last) = volume.serving_window();
    let renewed = renewed.expect("the renewed window");
    assert!(
        registry.borrow().reports() > reports && renewed > close && last == Some(close),
        "a Report submitted above the stamp starts the window past the recorded close: {:?}",
        volume.serving_window()
    );
    assert!(
        matches!(volume.authority_event(root(renewed)), Outcome::Admitted(_)),
        "the renewed window admits a read stamped at its start {renewed}"
    );
    for now in [start, inside, own, close - 1, close] {
        assert_eq!(
            denial(volume.authority_event(root(now))),
            Some(Denial::WindowNotStarted),
            "a read stamped {now}, at or before the recorded close {close}, lies before the renewed window's start"
        );
    }
}

#[test]
fn the_volume_s_own_admissions_refuse_the_own_sample_before_a_report_basis_expiry_recorded_ahead_of_it()
 {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::MetadataKind;
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, _registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(Some(0)));
    volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
    ticks(&mut volume, &control, 64);
    assert_eq!(
        volume.window_basis(),
        Some(crate::storage::Basis::Report),
        "premise: the volume crossed on the Report basis"
    );
    time.set(Some(1_000));
    ticks(&mut volume, &control, 8);
    let open = volume.serving_window();
    let (Some(start), Some(end), None) = open else {
        panic!("premise: an open window with no close recorded: {open:?}");
    };
    let own = volume.authority.now;
    let close = own + 2;
    assert!(
        start <= own && close < end,
        "premise: the own sample {own} lies inside the window {open:?} and the close ahead of it"
    );
    time.set(Some(own));
    let root = MetadataKind::CheckpointRoot;
    assert_eq!(
        (
            volume.metadata_staging_admitted(),
            volume.metadata_authorized(root)
        ),
        (true, true),
        "control: the open window admits the own sample and the clock's reading"
    );
    volume.authority_event(Event::Expire { now: close });
    assert_eq!(
        (volume.serving_window(), volume.authority.faulted_at),
        ((Some(start), Some(own), Some(close)), None),
        "premise: the expiry ended the window at the own sample and kept its stamp, with no clock fault"
    );
    assert_eq!(
        (
            volume.metadata_staging_admitted(),
            volume.metadata_authorized(root)
        ),
        (false, false),
        "the own sample {own} and the clock's reading lie before the recorded close {close}"
    );
    for reading in [own + 1, close] {
        time.set(Some(reading));
        assert!(
            !volume.metadata_authorized(root),
            "a clock reading at {reading} lies past the window's end at the own sample {own}"
        );
    }
}

type Reserved<'s, 'a> = super::Volume<
    's,
    'a,
    super::super::test_platform::TestPlatform,
    super::gate_fixture::Reserving,
>;

/// The halted device keeps the submitted bootstrap read pending.
fn hold_the_bootstrap_read(
    volume: &mut Reserved<'_, '_>,
    control: &super::super::device::sim::SimControl,
) {
    use super::bootstrap_tests::submitted;
    use crate::storage::device::Operation;
    control.set_halted(true);
    let mut out = Vec::with_capacity(16);
    let mut rounds = 0;
    while submitted(control, Operation::Read).is_empty() {
        volume.poll_storage(0, &mut out);
        rounds += 1;
        assert!(
            rounds < 64,
            "the gate passes and the bootstrap submits a read"
        );
    }
}

/// After sampling deadlines, `stepped_as_given` preserves caller-supplied event timestamps.
fn stepped_as_given(
    volume: &mut Reserved<'_, '_>,
    event: Event,
) -> crate::failover::serving::Outcome {
    volume.authority_deadlines();
    let outcome = volume.authority.machine.step(event);
    volume.authority_effects();
    outcome
}

/// A Report-basis close stamped ahead of the authority's sample makes every gate reject that sample. The volume defers a due Report until the clock reads above the close stamp, when the volume can submit the Report and reopen the window. When `planted` is true, `stepped_as_given` steps the expiry at `close`: the window ends at `close`, but every gate still admits `own`.
fn a_report_basis_expiry_stamped_ahead_closes_every_gate_at_the_own_sample(planted: bool) {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Denial, MetadataKind, Operation, Readiness};
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(Some(0)));
    volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
    ticks(&mut volume, &control, 64);
    assert_eq!(
        volume.window_basis(),
        Some(crate::storage::Basis::Report),
        "premise: the volume crossed on the Report basis"
    );
    let token = volume.serving_token().expect("a serving token");
    for ready in [
        Readiness::ReadReady { token },
        Readiness::AllocationReady { token },
    ] {
        volume.authority.machine.step(Event::Readiness(ready));
    }
    volume.authority_effects();
    time.set(Some(1_000));
    ticks(&mut volume, &control, 8);
    let open = volume.serving_window();
    let (Some(start), Some(end), None) = open else {
        panic!("premise: an open window with no close recorded: {open:?}");
    };
    let own = volume.authority.now;
    let close = own + 2;
    assert!(
        start <= own && close < end,
        "premise: the own sample {own} lies inside the window {open:?} and the close ahead of it"
    );
    time.set(Some(own));
    assert_eq!(
        volume.authority_state(),
        State::Serving,
        "premise: a serving volume"
    );
    let reply = Operation::Reply {
        lineage: token.lineage,
    };
    let operations = [Operation::Read, Operation::Get, Operation::Fill, reply];
    let gates = |volume: &super::Volume<'_, '_, _, _>| {
        let fresh = operations.map(|operation| volume.admit_authority(operation, Some(token)));
        let sampled =
            operations.map(|operation| volume.admit_authority_at_sample(operation, Some(token)));
        let root = MetadataKind::CheckpointRoot;
        let metadata = (
            volume.metadata_staging_admitted(),
            volume.metadata_authorized(root),
        );
        (fresh, sampled, metadata)
    };
    let admitted = ([Ok(token); 4], [Ok(token); 4], (true, true));
    assert_eq!(
        gates(&volume),
        admitted,
        "control: the open window admits the own sample at each gate"
    );
    if planted {
        stepped_as_given(&mut volume, Event::Expire { now: close });
    } else {
        volume.authority_event(Event::Expire { now: close });
    }
    let observed = gates(&volume);
    if planted {
        assert_eq!(
            (volume.serving_window(), observed),
            ((Some(start), Some(close), Some(close)), admitted),
            "premise: the planted dispatcher stepped the expiry at its stamp alone, and every gate admits the own \
             sample"
        );
    }
    let expired = [Err(Denial::WindowExpired); 4];
    assert_eq!(
        observed,
        (expired, expired, (false, false)),
        "the own sample {own} lies before the recorded close {close}"
    );
    let closed = (Some(start), Some(own), Some(close));
    assert_eq!(
        (
            volume.serving_window(),
            volume.authority.faulted_at,
            volume.authority_state(),
            volume.authority.now
        ),
        (closed, None, State::Serving, own),
        "the window ends at the own sample and the close keeps its stamp"
    );
    let reports = registry.borrow().reports();
    for at in [own + 1, close] {
        time.set(Some(at));
        volume.authority.next_report = at;
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                registry.borrow().reports() - reports,
                volume.serving_window()
            ),
            (0, closed),
            "a due Report waits at the reading {at}, at or below the close's stamp"
        );
        assert_eq!(gates(&volume).0, expired, "the reading {at}");
    }
    time.set(Some(close + 1));
    ticks(&mut volume, &control, 8);
    let (renewed, _, last) = volume.serving_window();
    assert!(
        registry.borrow().reports() > reports
            && renewed.is_some_and(|start| start > close)
            && last == Some(close),
        "a Report submitted above the stamp renews the window: {:?}",
        volume.serving_window()
    );
    assert_eq!(gates(&volume), admitted, "the renewed window admits again");
}

#[test]
fn a_report_basis_expiry_stamped_ahead_of_the_own_sample_closes_every_gate_at_that_sample() {
    a_report_basis_expiry_stamped_ahead_closes_every_gate_at_the_own_sample(false);
}

#[test]
#[should_panic(expected = "the own sample 1000 lies before the recorded close 1002")]
fn negative_control_a_report_basis_expiry_stepped_as_given_leaves_every_gate_open_at_the_own_sample()
 {
    a_report_basis_expiry_stamped_ahead_closes_every_gate_at_the_own_sample(true);
}

/// A clock fault on the pass behind a Report-basis close stamped ahead records the last sample as `faulted_at` and keeps the stamp as the recorded close. A due Report waits at each reading at or below the stamp.
#[test]
fn a_clock_fault_behind_a_report_basis_expiry_stamped_ahead_records_the_last_sample_and_keeps_the_stamp_as_the_close()
 {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Denial, MetadataKind, Outcome};
    let arms = [
        (None, false),
        (Some(999), false),
        (None, true),
        (Some(999), true),
    ];
    for (fault, same_pass) in arms {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(Some(0)));
        volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        assert_eq!(
            volume.window_basis(),
            Some(crate::storage::Basis::Report),
            "premise: the volume crossed on the Report basis"
        );
        let token = volume.serving_token().expect("a serving token");
        let root = |now| Event::Metadata {
            token,
            now,
            kind: MetadataKind::CheckpointRoot,
        };
        time.set(Some(1_000));
        ticks(&mut volume, &control, 8);
        let open = volume.serving_window();
        let (Some(start), Some(end), None) = open else {
            panic!("{fault:?}: premise: an open window with no close recorded: {open:?}");
        };
        let own = volume.authority.now;
        let close = own + 2;
        assert!(
            start <= own && close < end && fault.is_none_or(|read| read < own),
            "{fault:?}: premise: the own sample {own} lies inside the window {open:?}, the close ahead of it \
             and the faulty reading below it"
        );
        let closed = (Some(start), Some(own), Some(close));
        if same_pass {
            time.set(fault);
            volume.authority_event(Event::Expire { now: close });
        } else {
            volume.authority_event(Event::Expire { now: close });
            assert_eq!(
                (volume.serving_window(), volume.authority.faulted_at),
                (closed, None),
                "{fault:?}: premise: the expiry ended the window at the own sample and kept its stamp, with no \
                 clock fault"
            );
            time.set(fault);
            assert!(
                volume.authority_deadlines(),
                "{fault:?}: the next pass records the fault"
            );
        }
        assert_eq!(
            (
                volume.authority.faulted_at,
                volume.serving_window(),
                volume.authority.now,
                volume.authority_report().refusal
            ),
            (Some(own), closed, own, Some(AuthorityRefusal::Clock)),
            "{fault:?}, on the expiry's pass {same_pass}: the fault records the last sample {own} as its time, \
             and the recorded close stays {close}, the later of the two"
        );
        let reports = registry.borrow().reports();
        for at in [own + 1, close] {
            time.set(Some(at));
            volume.authority.next_report = at;
            ticks(&mut volume, &control, 8);
            assert_eq!(
                (
                    registry.borrow().reports() - reports,
                    volume.serving_window(),
                    volume.authority.faulted_at
                ),
                (0, closed, Some(own)),
                "{fault:?}: a due Report waits at the reading {at}, above the fault's sample and at or below the \
                 close's stamp"
            );
            for now in [own, at] {
                assert_eq!(
                    denial(volume.authority_event(root(now))),
                    Some(Denial::WindowExpired),
                    "{fault:?}: a read stamped {now} is refused at the reading {at}"
                );
            }
        }
        time.set(Some(close + 1));
        ticks(&mut volume, &control, 8);
        let (renewed, _, last) = volume.serving_window();
        let renewed = renewed.expect("the renewed window");
        assert!(
            registry.borrow().reports() > reports && renewed > close && last == Some(close),
            "{fault:?}: a Report submitted above the stamp starts the window past both: {:?}",
            volume.serving_window()
        );
        assert!(
            matches!(volume.authority_event(root(renewed)), Outcome::Admitted(_)),
            "{fault:?}: the renewed window admits a read stamped at its start {renewed}"
        );
        for now in [own, close] {
            assert_eq!(
                denial(volume.authority_event(root(now))),
                Some(Denial::WindowNotStarted),
                "{fault:?}: a read stamped {now}, at or below the fault's sample or the close's stamp, lies before \
                 the renewed window's start"
            );
        }
    }
}

/// A Report-basis `Event::Expire` at 200 or `u64::MAX`, ahead of the own sample, remains the recorded close across withdrawal. `Machine::renew_after_close` can reopen the window only when the Report's submission reading exceeds the recorded close. When a deposing status arrives on a pending command, tenure becomes `Withdrawn`. In `Withdrawn`, the machine evaluates the Report at 200 and keeps the window closed for all three holders. It requests one flip only for the unrecorded holder.
#[test]
fn a_recorded_close_holds_back_a_serving_tenure_s_report_and_passes_a_withdrawn_tenure_s_rejudge() {
    use super::HoldState;
    use super::bootstrap_tests::submitted;
    use super::gate_fixture::{arena, attach_reserving, foreign, ticks};
    use crate::failover::evidence::{NotSole, PREEMPT_ABORTED, Registrant};
    use crate::failover::serving::{Denial, Deposing, MetadataKind, Readiness, ReportTrigger};
    use crate::storage::device::sim::Fault;
    use crate::storage::device::{DeviceStatus, Operation};
    const DUE: u64 = 200;
    const NEAR: u64 = DUE + 99;
    const FAR: u64 = DUE + 100;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Holder {
        Own,
        Recorded,
        Unrecorded,
    }
    let tenures = [
        (None, false),
        (None, true),
        (Some(Holder::Own), false),
        (Some(Holder::Recorded), false),
        (Some(Holder::Unrecorded), false),
    ];
    for (stamp, (deposed, changed)) in [u64::MAX, DUE, NEAR, FAR]
        .map(|stamp| tenures.map(|tenure| (stamp, tenure)))
        .as_flattened()
    {
        let (stamp, deposed, changed) = (*stamp, *deposed, *changed);
        if changed && stamp < FAR {
            continue;
        }
        let arm = format!("stamp {stamp}, deposed {deposed:?}, holder changed {changed}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let mut authority = super::ServingAuthority::fixture();
        authority.recorded = Some(if deposed == Some(Holder::Recorded) {
            Box::new([foreign()]) as Box<[_]>
        } else {
            Box::new([])
        });
        let target = authority.session().target();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        hold_the_bootstrap_read(&mut volume, &control);
        let token = volume.serving_token().expect("a serving token");
        for ready in [
            Readiness::ReadReady { token },
            Readiness::AllocationReady { token },
        ] {
            volume.authority.machine.step(Event::Readiness(ready));
        }
        volume.authority_effects();
        let own = volume.authority.now;
        let open = volume.serving_window();
        let (Some(start), Some(end), None) = open else {
            panic!("{arm}: premise: an open window with no close recorded: {open:?}");
        };
        assert!(
            start <= own && own < DUE && DUE < end && volume.authority.next_report <= DUE,
            "{arm}: premise: the own sample {own} and the due reading {DUE} lie inside the window {open:?}, and the \
             next Report is due by that reading"
        );
        assert_eq!(
            (
                volume.authority_state(),
                volume.window_basis(),
                volume.authority.report
            ),
            (State::Serving, Some(crate::storage::Basis::Report), None),
            "{arm}: premise: a serving volume on the Report basis with no Report outstanding"
        );
        volume.authority_event(Event::Expire { now: stamp });
        let closed = (Some(start), Some(own), Some(stamp));
        assert_eq!(
            (volume.serving_window(), volume.authority.faulted_at),
            (closed, None),
            "{arm}: premise: the expiry ended the window at the own sample and kept its stamp as the close, with no \
             clock fault"
        );
        let operations = [
            crate::failover::serving::Operation::Read,
            crate::failover::serving::Operation::Get,
            crate::failover::serving::Operation::Fill,
            crate::failover::serving::Operation::Reply {
                lineage: token.lineage,
            },
        ];
        let gates = |volume: &super::Volume<'_, '_, _, _>| {
            let fresh = operations.map(|operation| volume.admit_authority(operation, Some(token)));
            let metadata = (
                volume.metadata_staging_admitted(),
                volume.metadata_authorized(MetadataKind::CheckpointRoot),
            );
            (fresh, metadata)
        };
        if deposed.is_some() {
            let read = submitted(&control, Operation::Read)[0].0;
            control.fault(
                read,
                Fault::Status(DeviceStatus::Nvme(PREEMPT_ABORTED << 1)),
            );
        }
        control.set_halted(false);
        ticks(&mut volume, &control, 2);
        let status = Some(Cause::Status(Deposing::PreemptAborted));
        let withdrawn = (None, None, Some(stamp));
        if let Some(later) = deposed {
            if later != Holder::Own {
                let mut registry = registry.borrow_mut();
                for entry in &mut registry.entries {
                    entry.holder = false;
                }
                registry.entries.push(Registrant {
                    cntlid: 20,
                    holder: true,
                    pair: foreign(),
                });
            }
            let report = volume.authority_report();
            assert_eq!(
                (
                    report.state,
                    report.withdrawal,
                    report.flip,
                    report.hold,
                    volume.serving_window(),
                    volume.authority.report
                ),
                (
                    State::Withdrawn,
                    status,
                    None,
                    HoldState::Pending,
                    withdrawn,
                    None
                ),
                "{arm}: premise: the status withdrew the tenure with no flip request, the withdrawal kept the \
                 recorded close, and the rejudge awaits a Report"
            );
        }
        if changed {
            let mut registry = registry.borrow_mut();
            for entry in &mut registry.entries {
                entry.holder = false;
            }
            registry.entries.push(Registrant {
                cntlid: 20,
                holder: true,
                pair: foreign(),
            });
        }
        let reports = registry.borrow().reports();
        time.set(DUE);
        volume.authority_deadlines();
        assert!(
            volume.authority_report_due()
                && volume.authority.now == DUE
                && volume.authority.bounds.report_period() == 100,
            "{arm}: premise: a Report is due at the sample {DUE}, at or below the close's stamp, under a Report \
             period of 100"
        );
        ticks(&mut volume, &control, 4);
        if changed {
            let report = volume.authority_report();
            assert_eq!(
                (
                    registry.borrow().reports() - reports,
                    report.state,
                    report.withdrawal,
                    report.flip,
                    volume.serving_window(),
                    gates(&volume)
                ),
                (
                    1,
                    State::Withdrawn,
                    ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
                    Some(target),
                    withdrawn,
                    (
                        [Err(Denial::NotServing(State::Withdrawn)); 4],
                        (false, false)
                    )
                ),
                "{arm}: behind a stamp one Report period or more ahead the serving tenure's Report is judged at \
                 the reading {DUE}: an unrecorded holder withdraws the tenure and requests the flip"
            );
            continue;
        }
        let Some(later) = deposed else {
            let (sent, above, total, renews) = match stamp {
                DUE => (0, DUE + 1, 1, true),
                NEAR => (0, NEAR + 1, 1, true),
                FAR => (1, FAR + 1, 2, true),
                u64::MAX => (1, DUE + 100, 2, false),
                _ => panic!("{arm}: a stamp with no stated expectation"),
            };
            assert_eq!(
                (
                    registry.borrow().reports() - reports,
                    volume.authority.report,
                    volume.serving_window(),
                    volume.authority_state()
                ),
                (sent, None, closed, State::Serving),
                "{arm}: at the reading {DUE} a serving tenure's Report waits behind a stamp less than one Report \
                 period ahead, and behind a stamp further ahead it is submitted, judged and renews no window"
            );
            assert_eq!(
                gates(&volume),
                ([Err(Denial::WindowExpired); 4], (false, false)),
                "{arm}: the window stays closed at the reading {DUE}"
            );
            time.set(above);
            ticks(&mut volume, &control, 4);
            let renewed = if renews {
                (Some(above), Some(u64::MAX), Some(stamp))
            } else {
                closed
            };
            assert_eq!(
                (
                    registry.borrow().reports() - reports,
                    volume.serving_window()
                ),
                (total, renewed),
                "{arm}: the next Report, submitted at the reading {above}, renews the window only above the close's \
                 stamp"
            );
            continue;
        };
        let expected = match later {
            Holder::Own => (status, None, HoldState::Clear),
            Holder::Recorded => (status, None, HoldState::Held),
            Holder::Unrecorded => (
                ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
                Some(target),
                HoldState::Clear,
            ),
        };
        let report = volume.authority_report();
        assert_eq!(
            (
                registry.borrow().reports() - reports,
                volume.authority.report,
                volume
                    .poll_report()
                    .map(|polled| polled.report().submitted_at),
            ),
            (1, None, Ok(DUE)),
            "{arm}: a withdrawn tenure's rejudge Report is submitted at the reading {DUE}, at or below the close's \
             stamp, and its terminal is judged"
        );
        assert_eq!(
            (report.state, report.withdrawal, report.flip, report.hold),
            (State::Withdrawn, expected.0, expected.1, expected.2),
            "{arm}: the Report rejudged the status: the own holder and a recorded holder request no flip, and an \
             unrecorded holder requests it once"
        );
        assert_eq!(
            (volume.serving_window(), gates(&volume)),
            (
                withdrawn,
                (
                    [Err(Denial::NotServing(State::Withdrawn)); 4],
                    (false, false)
                )
            ),
            "{arm}: the window stays closed behind the judged Report and the recorded close keeps its stamp"
        );
        for _ in 0..2 {
            time.set(time.get() + DUE);
            ticks(&mut volume, &control, 4);
        }
        assert_eq!(
            (
                registry.borrow().reports() - reports,
                volume.serving_window()
            ),
            (1, withdrawn),
            "{arm}: no Report follows the judgment and no window opens"
        );
    }
}

#[test]
fn a_close_no_reading_can_pass_ends_a_running_bootstrap_held_and_a_passable_close_stays_a_retry() {
    use super::super::readiness::State as Readiness;
    use super::super::recovery::MetadataOutcome;
    use super::gate_fixture::{
        arena, attach_reserving, bounds_of, limits, medium, own, pending_for, ticks,
    };
    use crate::failover::evidence::Registrant;
    #[derive(Debug, Clone, Copy)]
    enum Then {
        Held,
        HeldAt(u64),
        Resumes(u64),
    }
    let bounds = bounds_of(limits());
    let last_submit = u64::MAX - bounds.report_period() - bounds.report_deadline();
    let arms = [
        (u64::MAX, Then::Held),
        (u64::MAX - 1, Then::Held),
        (u64::MAX - 2, Then::HeldAt(u64::MAX)),
        (last_submit - 1, Then::Resumes(last_submit)),
        (1_000, Then::Resumes(1_200)),
    ];
    for (close, then) in arms {
        for after_crossing in [false, true] {
            let arm = format!("close {close}, {then:?}, after the crossing {after_crossing}");
            let arena = arena();
            let storage = super::gate_fixture::storage();
            let (mut volume, control, registry) =
                attach_reserving(&storage, &arena, pending_for(own()));
            {
                let mut registry = registry.borrow_mut();
                registry.rtype = 2;
                registry.entries.push(Registrant {
                    cntlid: 10,
                    holder: true,
                    pair: own(),
                });
            }
            let time = Rc::new(Cell::new(0));
            volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
            if after_crossing {
                ticks(&mut volume, &control, 1);
            }
            assert!(
                volume.metadata.running() && medium(&control) == 0,
                "{arm}: premise: a running bootstrap with no medium command"
            );
            volume.authority_event(Event::Expire { now: close });
            for reading in [1, 1_000] {
                time.set(reading);
                ticks(&mut volume, &control, 16);
            }
            let read = |volume: &Reserved<'_, '_>| {
                (
                    volume.authority_state(),
                    volume.readiness(),
                    volume.metadata.running(),
                    volume.metadata_outcome(),
                    medium(&control),
                )
            };
            let bootstrapping = MetadataOutcome::Bootstrapping;
            let held = (
                State::Recovering,
                Readiness::Withheld,
                false,
                bootstrapping,
                0,
            );
            let waits = (
                State::Recovering,
                Readiness::Loading,
                true,
                bootstrapping,
                0,
            );
            match then {
                Then::Held => {
                    assert_eq!(
                        read(&volume),
                        held,
                        "{arm}: no later reading opens a window, so the bootstrap ends held with no medium command"
                    );
                    let reports = registry.borrow().reports();
                    time.set(u64::MAX);
                    ticks(&mut volume, &control, 16);
                    assert_eq!(
                        (read(&volume), registry.borrow().reports() - reports),
                        (held, 0),
                        "{arm}: the held bootstrap stays held at the last reading, where its tenure submits no \
                         Report"
                    );
                }
                Then::HeldAt(last) => {
                    assert_eq!(
                        read(&volume),
                        waits,
                        "{arm}: a close a later reading passes keeps the bootstrap waiting"
                    );
                    let reports = registry.borrow().reports();
                    time.set(last);
                    ticks(&mut volume, &control, 16);
                    assert_eq!(
                        (read(&volume), registry.borrow().reports() - reports),
                        (held, 0),
                        "{arm}: the clock skipped each reading that opens a window, so the bootstrap ends held \
                         at the reading {last}, where its tenure submits no Report"
                    );
                }
                Then::Resumes(above) => {
                    assert_eq!(
                        read(&volume),
                        waits,
                        "{arm}: a close a later reading passes keeps the bootstrap waiting at a reading at or \
                         below it"
                    );
                    time.set(above);
                    ticks(&mut volume, &control, 16);
                    assert!(
                        volume.serving_window().0 == Some(above)
                            && medium(&control) > 0
                            && volume.readiness() != Readiness::Withheld,
                        "{arm}: the Report submitted at {above}, above the close, opens the window and the \
                         bootstrap goes on: window {:?}, readiness {:?}, {} medium commands",
                        volume.serving_window(),
                        volume.readiness(),
                        medium(&control)
                    );
                }
            }
        }
    }
}

#[test]
fn a_bootstrap_read_outstanding_at_a_close_no_reading_can_pass_is_applied_ahead_of_the_hold() {
    use super::super::readiness::State as Readiness;
    use super::gate_fixture::{arena, attach_reserving, medium, ticks};
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    hold_the_bootstrap_read(&mut volume, &control);
    let (stale, reports) = (volume.report.stale, registry.borrow().reports());
    volume.authority_event(Event::Expire { now: u64::MAX });
    time.set(volume.authority.bounds.report_period());
    let mut out = Vec::with_capacity(16);
    for _ in 0..4 {
        volume.poll_storage(0, &mut out);
        out.clear();
    }
    assert_eq!(
        registry.borrow().reports(),
        reports + 1,
        "premise: a due Report went out, so a turn took its metadata step with the read outstanding"
    );
    let outstanding = |volume: &Reserved<'_, '_>| {
        (volume.metadata.commands.iter().flatten())
            .filter(|command| command.outstanding())
            .count()
    };
    assert_eq!(
        (
            volume.readiness(),
            volume.metadata.running(),
            outstanding(&volume),
            medium(&control)
        ),
        (Readiness::Loading, true, 1, 1),
        "the bootstrap keeps the read the device holds behind the close"
    );
    control.set_halted(false);
    ticks(&mut volume, &control, 8);
    assert_eq!(
        (
            volume.readiness(),
            volume.metadata.running(),
            outstanding(&volume),
            volume.report.stale - stale,
            medium(&control)
        ),
        (Readiness::Withheld, false, 0, 0, 1),
        "the read's terminal applies to its command, and the bootstrap then ends held with no further medium \
         command"
    );
}

#[test]
fn a_probe_outstanding_at_a_close_no_reading_can_pass_keeps_its_foreign_format_verdict() {
    use super::super::device::sim::media;
    use super::super::recovery::{MetadataOutcome, Slot};
    use super::super::volume_fixture::{DEPTH, MEDIA, TICK};
    use super::bootstrap_tests::{over, read_starts, submitted};
    use super::gate_fixture::{arena, medium, reserving, ticks};
    use crate::storage::device::Operation;
    let previous: [(Slot, usize, &[u8]); 2] = [
        (
            Slot::A,
            0,
            include_bytes!("../../sim/fixtures/root-empty-range.block"),
        ),
        (
            Slot::B,
            4096,
            include_bytes!("../../sim/fixtures/root-one-block-range.block"),
        ),
    ];
    let arms = previous
        .into_iter()
        .flat_map(|root| [false, true].map(|held_across| (root, held_across)));
    for ((slot, at, root), held_across) in arms {
        let arm = format!("the root in slot {slot:?}, held across the close {held_across}");
        let foreign = MetadataOutcome::ForeignFormat {
            slot,
            version: 0x8003,
        };
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let store = media(MEDIA);
        store.borrow_mut()[at..at + root.len()].copy_from_slice(root);
        let (disk, control) = over(&store);
        let (disk, registry) = reserving(disk);
        let mut volume = super::Volume::attach(
            &storage,
            &arena,
            disk,
            crate::storage::portable::scripted::ScriptedClock::trusted(),
            super::ServingAuthority::fixture(),
            DEPTH,
            TICK,
            &mut super::super::ledger::EngineBudget::new(1 << 25),
        )
        .map_err(|(error, _)| error)
        .expect("attach");
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        hold_the_bootstrap_read(&mut volume, &control);
        control.set_halted(false);
        control.tick(64);
        control.set_halted(true);
        let mut out = Vec::with_capacity(16);
        let mut rounds = 0;
        while submitted(&control, Operation::Read).len() < 2 {
            volume.poll_storage(0, &mut out);
            out.clear();
            rounds += 1;
            assert!(rounds < 16, "{arm}: premise: the second probe is submitted");
        }
        assert_eq!(
            read_starts(&control),
            [0, 4096],
            "{arm}: premise: the device holds the second probe, which reads slot B's block, where the root \
             of the slot B arm stands"
        );
        let (stale, reports) = (volume.report.stale, registry.borrow().reports());
        if !held_across {
            control.set_halted(false);
            ticks(&mut volume, &control, 4);
        }
        volume.authority_event(Event::Expire { now: u64::MAX });
        time.set(volume.authority.bounds.report_period());
        for _ in 0..4 {
            volume.poll_storage(0, &mut out);
            out.clear();
        }
        assert_eq!(
            registry.borrow().reports(),
            reports + 1,
            "{arm}: premise: a due Report went out, so a turn took its metadata step behind the close"
        );
        control.set_halted(false);
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.metadata.running(),
                volume.report.stale - stale,
                medium(&control)
            ),
            (foreign, false, 0, 2),
            "{arm}: the verdict of the pair stands, which for the root in slot B the held probe's bytes \
             alone give, with no stale terminal and no further medium command"
        );
    }
}

#[test]
fn an_idle_unformatted_bootstrap_behind_a_close_no_reading_can_pass_is_stepped_and_ends_held() {
    use super::super::readiness::State as Readiness;
    use super::super::recovery::MetadataOutcome;
    use super::gate_fixture::{arena, attach_reserving, medium, ticks};
    for (close, held) in [(u64::MAX, true), (1_000, false)] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        assert_eq!(
            (
                volume.metadata_outcome(),
                volume.readiness(),
                volume.authority.report
            ),
            (MetadataOutcome::Unformatted, Readiness::Loading, None),
            "close {close}: premise: an unformatted volume that waits for its format with no command \
             outstanding"
        );
        let idle = (medium(&control), registry.borrow().reports());
        volume.authority_event(Event::Expire { now: close });
        ticks(&mut volume, &control, 4);
        let readiness = if held {
            Readiness::Withheld
        } else {
            Readiness::Loading
        };
        assert_eq!(
            (
                volume.readiness(),
                volume.metadata.running(),
                volume.metadata_outcome(),
                (medium(&control), registry.borrow().reports())
            ),
            (readiness, !held, MetadataOutcome::Unformatted, idle),
            "close {close}: with no Report due and no command outstanding, the idle bootstrap ends held \
             behind a close no reading can pass and waits behind one a reading can pass"
        );
    }
}

#[test]
fn a_running_bootstrap_whose_machine_withdrew_or_closed_ends_held_behind_its_outstanding_command() {
    use super::super::readiness::State as Readiness;
    use super::super::recovery::MetadataOutcome;
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving, foreign, medium, own, pending_for, ticks};
    use crate::failover::evidence::Registrant;
    use crate::failover::serving::Deposing;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Ends {
        Closed,
        ForeignHolder,
        Status,
    }
    let mut observed = Vec::new();
    for ends in [Ends::Closed, Ends::ForeignHolder, Ends::Status] {
        let arm = format!("{ends:?}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, registry) =
            attach_reserving(&storage, &arena, pending_for(own()));
        {
            let mut registry = registry.borrow_mut();
            registry.rtype = 2;
            registry.entries.push(Registrant {
                cntlid: 10,
                holder: true,
                pair: match ends {
                    Ends::ForeignHolder => foreign(),
                    Ends::Closed | Ends::Status => own(),
                },
            });
            registry.budget = Some(0);
        }
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        ticks(&mut volume, &control, 1);
        assert!(
            volume.authority_state() == State::Recovering
                && volume.metadata.running()
                && volume.readiness() == Readiness::Loading
                && medium(&control) == 0,
            "{arm}: premise: a running bootstrap past its gate with no medium command"
        );
        match ends {
            Ends::Closed => {
                volume.authority_event(Event::Close);
            }
            Ends::Status => {
                volume.authority_event(Event::Withdraw(Cause::Status(Deposing::Conflict)));
            }
            Ends::ForeignHolder => {}
        }
        registry.borrow_mut().budget = None;
        for reading in [1, 1_000] {
            time.set(reading);
            ticks(&mut volume, &control, 16);
        }
        let report = volume.authority_report();
        observed.push((
            report.state,
            volume.readiness(),
            volume.metadata.running(),
            volume.metadata_outcome(),
            medium(&control),
            report.flip.is_some(),
            report.hold,
        ));
    }
    let held = |state, flip| {
        (
            state,
            Readiness::Withheld,
            false,
            MetadataOutcome::Bootstrapping,
            0,
            flip,
            HoldState::Clear,
        )
    };
    assert_eq!(
        observed,
        [
            held(State::Closed, false),
            held(State::Withdrawn, true),
            held(State::Withdrawn, false),
        ],
        "behind a close, a foreign holder's Report and a deposing status the machine renews no window, so \
         the bootstrap ends held with no medium command, and the Report of the withdrawn tenure is still \
         judged: the foreign holder's requests the flip, and the own holder's discharges the status's \
         rejudge"
    );
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, _registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    hold_the_bootstrap_read(&mut volume, &control);
    let stale = volume.report.stale;
    volume.authority_event(Event::Close);
    time.set(1_000);
    let mut out = Vec::with_capacity(16);
    for _ in 0..4 {
        volume.poll_storage(0, &mut out);
        out.clear();
    }
    let outstanding = |volume: &Reserved<'_, '_>| {
        (volume.metadata.commands.iter().flatten())
            .filter(|command| command.outstanding())
            .count()
    };
    assert_eq!(
        (
            volume.readiness(),
            volume.metadata.running(),
            outstanding(&volume),
            medium(&control)
        ),
        (Readiness::Loading, true, 1, 1),
        "the bootstrap of a closed machine keeps the read the device holds"
    );
    control.set_halted(false);
    ticks(&mut volume, &control, 8);
    assert_eq!(
        (
            volume.readiness(),
            volume.metadata.running(),
            outstanding(&volume),
            volume.report.stale - stale,
            medium(&control)
        ),
        (Readiness::Withheld, false, 0, 0, 1),
        "the read's terminal applies to its command, and the bootstrap then ends held with no further medium \
         command"
    );
}

/// When a periodic Report submission returns `NotVerified`, the submitter records `ReportMalformed` and waits until the next due reading to retry. After `QueueFull`, the submitter retries on each turn.
#[test]
fn a_report_submit_refused_for_good_is_made_once_a_period_and_a_busy_one_on_each_turn() {
    use super::super::device::RefusalReason;
    use super::gate_fixture::{arena, attach_reserving, ticks};
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(0));
    volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
    ticks(&mut volume, &control, 64);
    let period = volume.authority.bounds.report_period();
    let reports = registry.borrow().reports();
    assert!(
        matches!(volume.authority_state(), State::Recovering | State::Serving)
            && volume.authority.refusal.is_none(),
        "premise: the gate passed and the authority records no refusal"
    );
    registry.borrow_mut().refuse = Some(RefusalReason::NotVerified);
    for due in [1_000, 1_000 + period] {
        let refusals = registry.borrow().refusals;
        time.set(due);
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                registry.borrow().refusals - refusals,
                volume.authority.refusal,
                volume.is_lost()
            ),
            (1, Some(AuthorityRefusal::ReportMalformed), false),
            "a submit refused for good is made once at the reading {due} and names its cause"
        );
        time.set(due + period - 1);
        ticks(&mut volume, &control, 8);
        assert_eq!(
            registry.borrow().refusals - refusals,
            1,
            "no further submit is made at the last reading inside the Report period behind {due}"
        );
    }
    registry.borrow_mut().refuse = Some(RefusalReason::QueueFull);
    let refusals = registry.borrow().refusals;
    time.set(1_000 + 2 * period);
    ticks(&mut volume, &control, 4);
    assert_eq!(
        registry.borrow().refusals - refusals,
        4,
        "a submit refused for a full queue is made again on each turn"
    );
    registry.borrow_mut().refuse = None;
    ticks(&mut volume, &control, 4);
    assert_eq!(
        registry.borrow().reports(),
        reports + 1,
        "the Report goes out once the queue takes it"
    );
}

/// `Logged` reads the cell's time, advances it by `step`, and logs each reading it returns with the driver's count of refused reservation submits. When `fails` is set, the first reading after a further refusal fails once.
struct Logged {
    time: Rc<Cell<u64>>,
    step: Rc<Cell<u64>>,
    fails: Rc<Cell<Option<usize>>>,
    registry: super::gate_fixture::Control,
    log: Rc<std::cell::RefCell<Vec<(u64, usize)>>>,
}
impl ServingClock for Logged {
    fn now_us(&self) -> Option<u64> {
        let refusals = self.registry.borrow().refusals;
        if self.fails.get().is_some_and(|before| refusals > before) {
            self.fails.set(None);
            return None;
        }
        let now = self.time.get();
        self.time.set(now + self.step.get());
        self.log.borrow_mut().push((now, refusals));
        Some(now)
    }
}

#[test]
fn a_refused_report_submit_is_paced_from_the_reading_of_its_own_attempt_which_stays_the_latest_sample()
 {
    use super::super::device::RefusalReason;
    use super::gate_fixture::{arena, attach_reserving, ticks};
    let mut observed = Vec::new();
    for fails in [false, true] {
        let arm = format!("the reading behind the attempt fails: {fails}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let (time, step) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let failing = Rc::new(Cell::new(None));
        let log = Rc::new(std::cell::RefCell::new(Vec::new()));
        volume.set_serving_clock(Box::new(Logged {
            time: Rc::clone(&time),
            step: Rc::clone(&step),
            fails: Rc::clone(&failing),
            registry: Rc::clone(&registry),
            log: Rc::clone(&log),
        }));
        ticks(&mut volume, &control, 64);
        let period = volume.authority.bounds.report_period();
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving)
                && volume.authority.report.is_none(),
            "{arm}: premise: a standing tenure past its gate with no Report outstanding"
        );
        registry.borrow_mut().refuse = Some(RefusalReason::NotVerified);
        let before = registry.borrow().refusals;
        failing.set(fails.then_some(before));
        log.borrow_mut().clear();
        time.set(1_000);
        step.set(10);
        ticks(&mut volume, &control, 1);
        step.set(0);
        let made = |registry: &super::gate_fixture::Control| registry.borrow().refusals - before;
        let readings = log.borrow().clone();
        let ahead: Vec<_> = (readings.iter())
            .filter(|(_, refusals)| *refusals == before)
            .map(|(at, _)| *at)
            .collect();
        let attempt = *ahead.last().expect("a reading ahead of the refused submit");
        assert!(
            made(&registry) == 1 && ahead.len() >= 2 && attempt > ahead[0],
            "{arm}: premise: the turn made one refused submit, at a reading above its first deadline \
             sample: {readings:?}"
        );
        let kept = volume.serving_sample();
        time.set(attempt + period - 1);
        ticks(&mut volume, &control, 4);
        let inside = made(&registry);
        time.set(attempt + period);
        ticks(&mut volume, &control, 4);
        observed.push((kept == attempt, inside, made(&registry)));
    }
    assert_eq!(
        observed,
        [(true, 1, 2), (true, 1, 2)],
        "with a good and with a failed reading behind the refused attempt: the attempt's own reading is the \
         latest sample, no further submit is made at the last reading inside one Report period behind it, and \
         the retry is made one Report period behind it"
    );
}

#[test]
fn a_bring_up_whose_report_submits_the_driver_refuses_for_good_ends_held_behind_its_retries() {
    use super::super::device::RefusalReason;
    use super::super::readiness::State as Readiness;
    use super::gate_fixture::{
        arena, attach_reserving, bounds_of, limits, medium, own, pending_for, ticks,
    };
    use crate::failover::evidence::Registrant;
    const PERIODS: u64 = 40;
    let bounds = bounds_of(limits());
    let period = bounds.report_period();
    assert_eq!(
        bounds.retry_max(),
        1,
        "premise: the fixture's bounds give one retry"
    );
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Refused {
        ForGood(RefusalReason),
        Busy,
        Once(RefusalReason),
    }
    let arms = [
        Refused::ForGood(RefusalReason::NotVerified),
        Refused::ForGood(RefusalReason::InvalidRange),
        Refused::ForGood(RefusalReason::Unsupported),
        Refused::Busy,
        Refused::Once(RefusalReason::NotVerified),
    ];
    for refused in arms {
        let arm = format!("{refused:?}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, registry) =
            attach_reserving(&storage, &arena, pending_for(own()));
        {
            let mut registry = registry.borrow_mut();
            registry.rtype = 2;
            registry.entries.push(Registrant {
                cntlid: 10,
                holder: true,
                pair: own(),
            });
            registry.refuse = Some(match refused {
                Refused::ForGood(reason) | Refused::Once(reason) => reason,
                Refused::Busy => RefusalReason::QueueFull,
            });
        }
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        let mut observed = Vec::new();
        for turn in 0..PERIODS {
            time.set(turn * period);
            ticks(&mut volume, &control, 4);
            observed.push((
                registry.borrow().refusals,
                volume.readiness(),
                volume.metadata.running(),
            ));
            match refused {
                Refused::Once(_) if turn == 0 => {
                    registry.borrow_mut().refuse = Some(RefusalReason::QueueFull);
                }
                Refused::Once(_) if turn == 1 => break,
                _ => {}
            }
        }
        assert_eq!(
            (registry.borrow().reports(), medium(&control)),
            (0, 0),
            "{arm}: premise: the driver took no Report, so no window opened and no medium command went out"
        );
        match refused {
            Refused::ForGood(_) => {
                let expected: Vec<_> = (1..=PERIODS as usize)
                    .map(|made| match made {
                        1 => (made, Readiness::Loading, true),
                        _ => (made, Readiness::Withheld, false),
                    })
                    .collect();
                assert_eq!(
                    observed, expected,
                    "{arm}: one refused submit each Report period, and the bring-up ends held at the \
                     refusal that follows the one retry"
                );
                continue;
            }
            Refused::Busy => {
                let made: Vec<_> = observed.iter().map(|(made, ..)| *made).collect();
                let first = made[0];
                let later: Vec<_> = made.windows(2).map(|pair| pair[1] - pair[0]).collect();
                assert!(
                    (1..=4).contains(&first)
                        && later == [4; PERIODS as usize - 1]
                        && (observed.iter())
                            .all(|(_, readiness, running)| *readiness == Readiness::Loading
                                && *running),
                    "{arm}: a submit the queue refuses is made again on each of a period's four turns, and \
                     the bring-up waits for it across {PERIODS} Report periods: {observed:?}"
                );
            }
            Refused::Once(_) => {
                let made: Vec<_> = observed.iter().map(|(made, ..)| *made).collect();
                assert!(
                    made == [1, 5]
                        && (observed.iter())
                            .all(|(_, readiness, running)| *readiness == Readiness::Loading
                                && *running),
                    "{arm}: one refusal for good, then the queue's on each of the next period's four turns, \
                     leave the bring-up waiting: {observed:?}"
                );
            }
        }
        registry.borrow_mut().refuse = None;
        time.set(PERIODS * period);
        ticks(&mut volume, &control, 16);
        assert!(
            registry.borrow().reports() > 0
                && medium(&control) > 0
                && volume.readiness() != Readiness::Withheld,
            "{arm}: the Report goes out once the driver takes it, its window opens and the bring-up goes \
             on: {} Reports, {} medium commands, readiness {:?}",
            registry.borrow().reports(),
            medium(&control),
            volume.readiness()
        );
        let count = volume.authority.refused;
        let close = PERIODS * period;
        volume.authority_event(Event::Expire { now: close });
        assert_eq!(
            (volume.authority_state(), volume.serving_window().2),
            (State::Recovering, Some(close)),
            "{arm}: premise: a standing tenure behind the recorded close"
        );
        registry.borrow_mut().refuse = Some(RefusalReason::NotVerified);
        let refusals = registry.borrow().refusals;
        let mut behind = Vec::new();
        for turn in 1..=2 {
            time.set((PERIODS + turn) * period);
            ticks(&mut volume, &control, 4);
            behind.push((
                registry.borrow().refusals - refusals,
                volume.readiness(),
                volume.metadata.running(),
            ));
        }
        assert_eq!(
            (count, behind.as_slice()),
            (
                0,
                &[
                    (1, Readiness::Loading, true),
                    (2, Readiness::Withheld, false)
                ][..]
            ),
            "{arm}: the count of refusals for good behind the accepted Report, then the refused submits made, \
             the readiness and whether the bring-up runs after each of two Report periods behind a recorded \
             close: the accepted Report clears the count, so the first refusal for good behind it is the one \
             retry and the bring-up ends held at the second"
        );
    }
}

/// A driver that takes each Report and completes it with Do Not Retry set ends the bring-up as one that refuses the
/// submit does. Without the bit the bring-up waits, and a Report that gives its bytes starts the count anew.
#[test]
fn a_bring_up_whose_reports_complete_as_failed_for_good_ends_held_behind_its_retries() {
    use super::super::device::DeviceStatus;
    use super::super::readiness::State as Readiness;
    use super::gate_fixture::{
        arena, attach_reserving, bounds_of, limits, medium, own, pending_for, ticks,
    };
    use crate::failover::evidence::Registrant;
    const PERIODS: u64 = 12;
    const INTERNAL_ERROR: u16 = 0x06 << 1;
    const DO_NOT_RETRY: u16 = 1 << 15;
    let bounds = bounds_of(limits());
    let period = bounds.report_period();
    assert_eq!(
        bounds.retry_max(),
        1,
        "premise: the fixture's bounds give one retry"
    );
    for (status, for_good) in [
        (INTERNAL_ERROR | DO_NOT_RETRY, true),
        (INTERNAL_ERROR, false),
    ] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, registry) =
            attach_reserving(&storage, &arena, pending_for(own()));
        {
            let mut registry = registry.borrow_mut();
            registry.rtype = 2;
            registry.entries.push(Registrant {
                cntlid: 10,
                holder: true,
                pair: own(),
            });
        }
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        let mut observed = Vec::new();
        for turn in 0..PERIODS {
            time.set(turn * period);
            registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(status));
            ticks(&mut volume, &control, 4);
            observed.push((
                registry.borrow().reports(),
                volume.readiness(),
                volume.metadata.running(),
            ));
        }
        let expected: Vec<_> = (1..=PERIODS as usize)
            .map(|made| match for_good && made > 1 {
                true => (made, Readiness::Withheld, false),
                false => (made, Readiness::Loading, true),
            })
            .collect();
        assert_eq!(
            (medium(&control), registry.borrow().refusals),
            (0, 0),
            "{status:#x}: premise: the driver took each Report, and none opened a window"
        );
        assert_eq!(
            observed, expected,
            "{status:#x}: one Report each period; where its status says that no retry helps, the bring-up \
             ends held at the failure that follows the one retry"
        );
        if for_good {
            continue;
        }
        registry.borrow_mut().report_status =
            Some(DeviceStatus::Nvme(INTERNAL_ERROR | DO_NOT_RETRY));
        time.set(PERIODS * period);
        ticks(&mut volume, &control, 4);
        let failed = volume.authority.refused;
        registry.borrow_mut().report_status = None;
        time.set((PERIODS + 1) * period);
        ticks(&mut volume, &control, 16);
        assert_eq!(
            (failed, volume.authority.refused),
            (1, 0),
            "a Report that gives its bytes starts the count anew"
        );
        assert!(
            medium(&control) > 0 && volume.readiness() != Readiness::Withheld,
            "the window opened and the bring-up went on"
        );
    }
}

#[test]
fn a_report_is_due_and_submitted_only_where_its_period_and_deadline_fit_the_clock_s_range() {
    use super::super::device::RefusalReason;
    use super::gate_fixture::{arena, attach_reserving, bounds_of, limits, ticks};
    let bounds = bounds_of(limits());
    let (period, deadline) = (bounds.report_period(), bounds.report_deadline());
    let last_submit = u64::MAX - period - deadline;
    let arms = [
        (u64::MAX, None, false, false),
        (u64::MAX, None, false, true),
        (u64::MAX - deadline, None, true, false),
        (u64::MAX - period / 2, Some(u64::MAX - 1), false, false),
        (last_submit + 1, None, false, false),
        (last_submit + 1, None, false, true),
        (last_submit, None, true, false),
    ];
    let (mut observed, mut detached) = (Vec::new(), Vec::new());
    for (reading, close, held, refused) in arms {
        let arm = format!("reading {reading}, close {close:?}, held {held}, refused {refused}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving)
                && volume.authority.report.is_none(),
            "{arm}: premise: a standing tenure past its gate with no Report outstanding"
        );
        if let Some(close) = close {
            volume.authority_event(Event::Expire { now: close });
            assert_eq!(
                (volume.authority_state(), volume.serving_window().2),
                (State::Recovering, Some(close)),
                "{arm}: premise: a standing tenure behind the recorded close"
            );
        }
        {
            let mut registry = registry.borrow_mut();
            registry.refuse = refused.then_some(RefusalReason::NotVerified);
            registry.budget = held.then_some(0);
        }
        let counts = |registry: &super::gate_fixture::Control| {
            let registry = registry.borrow();
            (registry.reports(), registry.refusals)
        };
        let before = counts(&registry);
        time.set(reading);
        volume.authority_deadlines();
        let due = volume.authority_report_due();
        ticks(&mut volume, &control, 16);
        let after = counts(&registry);
        let outstanding = volume.authority.report.map(|(_, _, at)| at);
        observed.push((due, after.0 - before.0, after.1 - before.1, outstanding));
        if reading > last_submit {
            continue;
        }
        time.set(u64::MAX);
        ticks(&mut volume, &control, 16);
        detached.push((
            counts(&registry).0 - before.0,
            volume.authority.report.map(|(_, _, at)| at),
            volume.authority.refusal,
        ));
    }
    assert_eq!(
        observed,
        [
            (false, 0, 0, None),
            (false, 0, 0, None),
            (false, 0, 0, None),
            (false, 0, 0, None),
            (false, 0, 0, None),
            (false, 0, 0, None),
            (true, 1, 0, Some(last_submit)),
        ],
        "whether a Report is due at a deadline sample of each reading of {arms:?}, and the Reports submitted, \
         the submits refused and the Report left outstanding by 16 turns there: a reading whose period and \
         deadline pass the clock's range makes no Report due and no submit, \
         a standing tenure's due Report within one Report period of a close of u64::MAX - 1 among them, and \
         the last reading that leaves both inside the range makes one due and submits it"
    );
    assert_eq!(
        detached,
        [(1, None, Some(AuthorityRefusal::ReportTimeout))],
        "the deadline detaches the Report the device holds from the reading {last_submit} at the clock's \
         last reading, and no further Report is submitted there"
    );
}

#[test]
fn a_report_due_at_the_last_reading_that_fits_is_not_submitted_on_a_reading_past_the_clock_s_range()
{
    use super::gate_fixture::{arena, attach_reserving, bounds_of, limits, ticks};
    let bounds = bounds_of(limits());
    let last_submit = u64::MAX - bounds.report_period() - bounds.report_deadline();
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
    let (time, then) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
    volume.set_serving_clock(Box::new(Stepping {
        time: Rc::clone(&time),
        then: Rc::clone(&then),
    }));
    ticks(&mut volume, &control, 64);
    assert!(
        matches!(volume.authority_state(), State::Recovering | State::Serving)
            && volume.authority.report.is_none(),
        "premise: a standing tenure past its gate with no Report outstanding"
    );
    registry.borrow_mut().budget = Some(0);
    let reports = registry.borrow().reports();
    let mut out = Vec::with_capacity(16);
    time.set(last_submit);
    volume.poll_terminals(0, &out);
    assert!(
        volume.authority_report_due(),
        "premise: a Report is due at the turn's deadline sample {last_submit}"
    );
    then.set(Some(last_submit + 1));
    control.tick(64);
    volume.poll_storage_prepared(0, &mut out);
    assert_eq!(
        (
            volume.serving_sample(),
            time.get(),
            registry.borrow().reports() - reports,
            volume.authority.report.map(|(_, _, at)| at)
        ),
        (last_submit, last_submit + 1, 0, None),
        "the prepared poll's deadline sample, the clock behind it, the Reports the driver took and the Report \
         left outstanding: the sample is the last reading that fits and the submit's own reading stands one \
         tick past it, so no Report goes out behind a due answer inside the clock's range"
    );
}

#[test]
fn a_dispatched_status_withdrawal_owes_the_rejudge_the_terminal_s_status_owes() {
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Deposing, Outcome, Reason};
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum At {
        Idle,
        Outstanding,
        Closed,
    }
    for at in [At::Idle, At::Outstanding, At::Closed] {
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving),
            "{at:?}: premise: the gate passed"
        );
        let period = volume.authority.bounds.report_period();
        match at {
            At::Idle => {}
            At::Outstanding => {
                registry.borrow_mut().budget = Some(0);
                time.set(period);
                ticks(&mut volume, &control, 2);
                assert_eq!(
                    volume.authority.report.map(|(_, _, at)| at),
                    Some(period),
                    "{at:?}: premise: a periodic Report is outstanding"
                );
            }
            At::Closed => {
                volume.authority_event(Event::Close);
            }
        }
        let reports = registry.borrow().reports();
        let outcome = volume.authority_event(Event::Withdraw(Cause::Status(Deposing::Conflict)));
        let report = volume.authority_report();
        if at == At::Closed {
            assert_eq!(
                (outcome, report.state, report.hold, volume.authority.refusal),
                (
                    Outcome::Stayed(Reason::Closed),
                    State::Closed,
                    HoldState::Clear,
                    None
                ),
                "a closed machine keeps its snapshot behind a dispatched status"
            );
            continue;
        }
        assert_eq!(
            (
                report.state,
                report.withdrawal,
                report.flip,
                report.hold,
                volume.authority.refusal
            ),
            (
                State::Withdrawn,
                Some(Cause::Status(Deposing::Conflict)),
                None,
                HoldState::Pending,
                Some(AuthorityRefusal::Conflict)
            ),
            "{at:?}: the dispatched status withdraws with no flip request, records its cause and owes a rejudge"
        );
        if at == At::Outstanding {
            registry.borrow_mut().budget = None;
            ticks(&mut volume, &control, 4);
            assert_eq!(
                (
                    volume.authority.report,
                    volume.authority_report().hold,
                    registry.borrow().reports() - reports
                ),
                (None, HoldState::Pending, 0),
                "{at:?}: the own holder's Report that was outstanding at the status is judged and leaves the \
                 rejudge owed"
            );
        }
        time.set(time.get() + period);
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                registry.borrow().reports() - reports,
                volume.authority_report().hold
            ),
            (1, HoldState::Clear),
            "{at:?}: one Report follows the status and its judgment discharges the rejudge"
        );
    }
}

/// In `Withdrawn`, a due Report becomes eligible when the clock reading exceeds the fault sample, regardless of the recorded close.
#[test]
fn a_withdrawn_tenure_s_report_waits_behind_the_fault_sample_alone_whichever_of_close_and_fault_is_later()
 {
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::Deposing;
    use crate::storage::device::ReportError;
    for fault_later in [false, true] {
        let arm = format!("fault later {fault_later}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(Some(0)));
        volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        time.set(Some(1_000));
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (volume.authority.now, volume.authority.report),
            (1_000, None),
            "{arm}: premise: the own sample with no Report outstanding"
        );
        registry.borrow_mut().report_check = Some(ReportError::Truncated);
        let withdraw = Event::Withdraw(Cause::Status(Deposing::Conflict));
        let (close, fault) = if fault_later {
            volume.authority_event(Event::Expire { now: 1_002 });
            volume.authority_event(withdraw);
            time.set(Some(2_000));
            ticks(&mut volume, &control, 8);
            time.set(None);
            ticks(&mut volume, &control, 1);
            (1_002, 2_000)
        } else {
            volume.authority_event(Event::Expire { now: 1_050 });
            time.set(None);
            ticks(&mut volume, &control, 1);
            time.set(Some(1_000));
            volume.authority_event(withdraw);
            (1_050, 1_000)
        };
        let report = volume.authority_report();
        assert_eq!(
            (
                report.state,
                report.hold,
                volume.authority.report,
                volume.serving_window(),
                volume.authority.faulted_at
            ),
            (
                State::Withdrawn,
                HoldState::Pending,
                None,
                (None, None, Some(close)),
                Some(fault)
            ),
            "{arm}: premise: a withdrawn tenure that owes its rejudge behind the close {close} and the fault \
             sample {fault}"
        );
        let reports = registry.borrow().reports();
        for (sent, at) in [fault, fault + 1].into_iter().enumerate() {
            time.set(Some(at));
            volume.authority.next_report = at;
            ticks(&mut volume, &control, 4);
            assert_eq!(
                registry.borrow().reports() - reports,
                sent,
                "{arm}: the Report waits at the fault's sample {fault} and goes out at the first reading above \
                 it, whatever the close {close}: the reading {at}"
            );
        }
    }
}

#[test]
fn a_tenure_withdrawn_in_recovering_or_unverified_submits_its_reports_behind_a_recorded_close() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Deposing, Readiness};
    let status = Cause::Status(Deposing::Conflict);
    let arms = [u64::MAX, 1_199].into_iter().flat_map(|close| {
        [
            (false, status),
            (true, Cause::Unverified),
            (false, Cause::Unverified),
        ]
        .map(|(serving, cause)| (close, serving, cause))
    });
    for (close, serving, cause) in arms {
        let arm = format!("close {close}, serving {serving}, {cause:?}");
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let authority = super::ServingAuthority::fixture();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        volume.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        ticks(&mut volume, &control, 64);
        if serving {
            let token = volume.serving_token().expect("a serving token");
            for ready in [
                Readiness::ReadReady { token },
                Readiness::AllocationReady { token },
            ] {
                volume.authority.machine.step(Event::Readiness(ready));
            }
            volume.authority_effects();
        }
        time.set(1_000);
        ticks(&mut volume, &control, 8);
        let state = if serving {
            State::Serving
        } else {
            State::Recovering
        };
        assert_eq!(
            (volume.authority_state(), volume.authority.report),
            (state, None),
            "{arm}: premise: the state the withdrawal leaves, with no Report outstanding"
        );
        volume.authority_event(Event::Expire { now: close });
        volume.authority_event(Event::Withdraw(cause));
        let withdrawn = (State::Withdrawn, (None, None, Some(close)));
        assert_eq!(
            (volume.authority_state(), volume.serving_window()),
            withdrawn,
            "{arm}: premise: the withdrawal kept the recorded close"
        );
        let reports = registry.borrow().reports();
        let period = volume.authority.bounds.report_period();
        assert_eq!(period, 100, "{arm}: premise: the fixture's Report period");
        for round in 1..=2 {
            time.set(1_000 + round * period);
            ticks(&mut volume, &control, 8);
            let sent = if cause == status { 1 } else { round };
            assert_eq!(
                (
                    registry.borrow().reports() - reports,
                    volume.authority.report,
                    (volume.authority_state(), volume.serving_window())
                ),
                (sent as usize, None, withdrawn),
                "{arm}: the Reports the withdrawn tenure owes go out at the readings 1,100 and 1,200, the \
                 first of them less than one Report period below a close of 1,199, and renew no window, by \
                 round {round}"
            );
        }
    }
}

#[test]
fn a_rejudge_report_applied_one_serving_window_late_leaves_the_rejudge_owed() {
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving, bounds_with, limits, own, ticks};
    use crate::failover::serving::{Deposing, Machine};
    use crate::storage::PolledRefusal;
    const WINDOW: u64 = 1_000;
    let mut observed = Vec::new();
    for age in [WINDOW - 1, WINDOW, WINDOW + 1] {
        let arm = format!("applied {age} after its submission");
        let bounds = bounds_with(limits(), WINDOW, 0);
        let session = crate::storage::next_session();
        let time = Rc::new(Cell::new(0));
        let then = Rc::new(Cell::new(None));
        let authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(Stepping {
                time: Rc::clone(&time),
                then: Rc::clone(&then),
            }),
            session,
        );
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        ticks(&mut volume, &control, 64);
        volume.authority_event(Event::Withdraw(Cause::Status(Deposing::Conflict)));
        assert_eq!(
            (
                volume.authority_report().hold,
                volume.authority.report,
                volume.authority.faulted_at
            ),
            (HoldState::Pending, None, None),
            "{arm}: premise: the status owes a rejudge, with no Report outstanding and no clock fault"
        );
        registry.borrow_mut().budget = Some(0);
        time.set(bounds.report_period());
        let mut rounds = 0;
        while volume.authority.report.is_none() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(
                rounds < 8,
                "{arm}: premise: the rejudge Report is submitted"
            );
        }
        let (_, _, submitted) = volume.authority.report.expect("the rejudge Report");
        let reports = registry.borrow().reports();
        registry.borrow_mut().budget = None;
        then.set(Some(submitted + age));
        ticks(&mut volume, &control, 1);
        assert_eq!(
            (time.get(), volume.authority.expired),
            (submitted + age, None),
            "{arm}: premise: the collected terminal applied at that age"
        );
        observed.push((
            volume.authority.report.map(|(_, _, at)| at - submitted),
            volume.authority_report().hold,
            volume
                .poll_report()
                .map(|polled| polled.report().submitted_at - submitted),
            registry.borrow().reports() - reports,
        ));
        ticks(&mut volume, &control, 8);
        assert_eq!(
            (
                registry.borrow().reports() - reports,
                volume.authority_report().hold,
                volume
                    .poll_report()
                    .map(|polled| polled.report().submitted_at - submitted)
            ),
            (
                usize::from(age >= WINDOW),
                HoldState::Clear,
                Ok(if age < WINDOW { 0 } else { age })
            ),
            "{arm}: the rejudge is discharged by the first Report the poll reads, and no further Report \
             follows it"
        );
    }
    assert_eq!(
        observed,
        [
            (None, HoldState::Clear, Ok(0), 0),
            (
                Some(WINDOW),
                HoldState::Pending,
                Err(PolledRefusal::UNREADABLE),
                1
            ),
            (
                Some(WINDOW + 1),
                HoldState::Pending,
                Err(PolledRefusal::UNREADABLE),
                1
            ),
        ],
        "the own holder's Report whose collected terminal applies one tick inside its serving window is the \
         poll's evidence and discharges the rejudge; applied one serving window after its submission, or one \
         tick later, the Report is no evidence for the poll and leaves the rejudge owed, so the next Report \
         goes out on that turn"
    );
}

#[test]
fn a_report_the_poll_cannot_read_still_requests_the_flip_its_retirement_trigger_carries() {
    use super::gate_fixture::{arena, attach_reserving, bounds_with, foreign, limits, own, ticks};
    use crate::failover::evidence::{NotSole, Registrant};
    use crate::failover::serving::{Machine, ReportTrigger};
    use crate::storage::PolledRefusal;
    const WINDOW: u64 = 1_000;
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Unread {
        AcrossAFault,
        AWindowLate,
    }
    let mut observed = Vec::new();
    for unread in [Unread::AcrossAFault, Unread::AWindowLate] {
        let arm = format!("{unread:?}");
        let bounds = bounds_with(limits(), WINDOW, 0);
        let session = crate::storage::next_session();
        let time = Rc::new(Cell::new(Some(0)));
        let then = Rc::new(Cell::new(None));
        let authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(FaultyStepping {
                time: Rc::clone(&time),
                then: Rc::clone(&then),
            }),
            session,
        );
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        ticks(&mut volume, &control, 64);
        assert!(
            matches!(volume.authority_state(), State::Recovering | State::Serving)
                && volume.authority.report.is_none()
                && volume.authority_report().flip.is_none(),
            "{arm}: premise: a standing tenure with no Report outstanding and no flip request"
        );
        registry.borrow_mut().budget = Some(0);
        time.set(Some(bounds.report_period()));
        let mut rounds = 0;
        while volume.authority.report.is_none() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "{arm}: premise: a periodic Report is submitted");
        }
        let (_, _, submitted) = volume.authority.report.expect("the periodic Report");
        {
            let mut registry = registry.borrow_mut();
            for entry in &mut registry.entries {
                entry.holder = false;
            }
            registry.entries.push(Registrant {
                cntlid: 20,
                holder: true,
                pair: foreign(),
            });
        }
        match unread {
            Unread::AcrossAFault => {
                time.set(None);
                ticks(&mut volume, &control, 1);
                assert_eq!(
                    volume.authority.faulted_at,
                    Some(submitted),
                    "{arm}: premise: a clock fault at the Report's submission reading"
                );
                time.set(Some(submitted));
                registry.borrow_mut().budget = None;
                ticks(&mut volume, &control, 8);
            }
            Unread::AWindowLate => {
                registry.borrow_mut().budget = None;
                then.set(Some(submitted + WINDOW));
                ticks(&mut volume, &control, 1);
            }
        }
        let report = volume.authority_report();
        observed.push((
            volume.poll_report().err(),
            report.state,
            report.withdrawal,
            report.flip.is_some(),
        ));
    }
    let retired = (
        Some(PolledRefusal::UNREADABLE),
        State::Withdrawn,
        ReportTrigger::new(NotSole::ForeignHolder).map(Cause::Report),
        true,
    );
    assert_eq!(
        observed,
        [retired, retired],
        "a Report submitted at a clock fault's sample, and one whose terminal applies one serving window \
         after its submission, is no evidence for the poll, and the unrecorded holder it shows still \
         withdraws the tenure with the flip request"
    );
}

#[test]
fn a_hold_report_the_poll_cannot_read_withdraws_with_no_flip_and_ends_the_reports_of_an_unheld_or_recorded_holder_tenure()
 {
    use super::gate_fixture::{arena, attach_reserving, bounds_with, foreign, limits, own, ticks};
    use crate::failover::evidence::{Pair, Registrant};
    use crate::failover::serving::Machine;
    use crate::storage::PolledRefusal;
    const WINDOW: u64 = 10_000;
    const LISTED: u64 = 1_000;
    let second = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
    };
    let arms = [
        (Cause::Unheld, false, 5_000),
        (Cause::RecordedHolder, true, 5_000),
        (Cause::Unverified, false, LISTED + WINDOW),
    ];
    let mut observed = Vec::new();
    for (cause, foreign_holds, due) in arms {
        let arm = format!("{cause:?}");
        let bounds = bounds_with(limits(), WINDOW, 0);
        let period = bounds.report_period();
        let session = crate::storage::next_session();
        let time = Rc::new(Cell::new(Some(0)));
        let mut authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(Faulty(Rc::clone(&time))),
            session,
        );
        authority.recorded = Some(Box::new([own(), foreign()]));
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
        ticks(&mut volume, &control, 64);
        registry.borrow_mut().entries.push(Registrant {
            cntlid: 20,
            holder: false,
            pair: second,
        });
        time.set(Some(LISTED));
        ticks(&mut volume, &control, 8);
        let report = volume.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip, report.pending),
            (None, None, true),
            "{arm}: premise: the own pair holds and the unrecorded pair is deferred from the reading {LISTED}"
        );
        registry.borrow_mut().budget = Some(0);
        time.set(Some(due));
        let mut rounds = 0;
        while volume.authority.report.is_none() {
            ticks(&mut volume, &control, 1);
            rounds += 1;
            assert!(rounds < 8, "{arm}: premise: a periodic Report is submitted");
        }
        let (_, _, submitted) = volume.authority.report.expect("the periodic Report");
        {
            let mut registry = registry.borrow_mut();
            registry.entries[0].holder = false;
            registry.entries.push(Registrant {
                cntlid: 21,
                holder: foreign_holds,
                pair: foreign(),
            });
        }
        time.set(None);
        ticks(&mut volume, &control, 1);
        assert_eq!(
            (submitted, volume.authority.faulted_at),
            (due, Some(due)),
            "{arm}: premise: a clock fault at the Report's submission reading"
        );
        time.set(Some(submitted));
        registry.borrow_mut().budget = None;
        ticks(&mut volume, &control, 8);
        let report = volume.authority_report();
        let reports = registry.borrow().reports();
        let landed = (
            report.state,
            report.withdrawal,
            report.flip,
            volume.poll_report().err(),
        );
        let mut later = Vec::new();
        for round in 1..=3 {
            time.set(Some(submitted + round * period));
            ticks(&mut volume, &control, 8);
            later.push((
                registry.borrow().reports() - reports,
                volume
                    .poll_report()
                    .map(|polled| polled.report().submitted_at - submitted)
                    .map_err(|refused| refused == PolledRefusal::UNREADABLE),
            ));
        }
        let report = volume.authority_report();
        observed.push((
            landed,
            later,
            (report.state, report.withdrawal, report.flip),
        ));
    }
    let held = |cause: Cause| {
        (
            State::Withdrawn,
            Some(cause),
            None,
            Some(PolledRefusal::UNREADABLE),
        )
    };
    let stays = |cause: Cause| (State::Withdrawn, Some(cause), None);
    let silent = vec![(0, Err(true)); 3];
    assert_eq!(
        observed,
        [
            (held(Cause::Unheld), silent.clone(), stays(Cause::Unheld)),
            (
                held(Cause::RecordedHolder),
                silent,
                stays(Cause::RecordedHolder)
            ),
            (
                held(Cause::Unverified),
                vec![(1, Ok(100)), (2, Ok(200)), (3, Ok(300))],
                stays(Cause::Unverified)
            ),
        ],
        "a Report submitted at a clock fault's sample that shows nobody holding, the recorded pair holding, or \
         either past the deferral's window is no evidence for the poll and still withdraws the tenure with its \
         hold cause and no flip request; over the next three Report periods the tenure withdrawn Unheld or \
         RecordedHolder submits no Report, so the poll reads none, and the tenure withdrawn Unverified \
         submits one each period, which the poll reads"
    );
}

#[test]
fn a_root_read_stamped_inside_the_window_is_refused_once_the_own_sample_stands_at_its_natural_end()
{
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::failover::serving::{Denial, MetadataKind, Outcome};
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let authority = super::ServingAuthority::fixture();
    let (mut volume, control, _registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(Some(0)));
    volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
    ticks(&mut volume, &control, 64);
    assert_eq!(
        volume.window_basis(),
        Some(crate::storage::Basis::Report),
        "premise: the volume crossed on the Report basis"
    );
    let token = volume.serving_token().expect("a serving token");
    let root = |now| Event::Metadata {
        token,
        now,
        kind: MetadataKind::CheckpointRoot,
    };
    time.set(Some(1_000));
    ticks(&mut volume, &control, 8);
    let open = volume.serving_window();
    let (Some(start), Some(end), None) = open else {
        panic!("premise: an open window with no close recorded: {open:?}");
    };
    let state = volume.authority_state();
    time.set(Some(end - 1));
    assert!(
        matches!(volume.authority_event(root(end - 1)), Outcome::Admitted(_)),
        "control: the read is admitted while the own sample lies inside the window"
    );
    time.set(Some(end));
    assert_eq!(
        denial(volume.authority_event(root(end - 1))),
        Some(Denial::WindowExpired),
        "a read stamped inside the window is refused once the own sample stands at the window's end"
    );
    assert_eq!(
        (
            volume.serving_window(),
            volume.authority_state(),
            volume.authority.faulted_at
        ),
        ((Some(start), Some(end), None), state, None),
        "the refusal changes no bound, no state and records no close"
    );
}

/// A closed machine keeps the refusal it closed with through a clock fault, a failed reading or one below the
/// latest deadline sample, whether the close recorded a refusal (a failed Report's `ReportMalformed`) or none, while
/// the open machine records `Clock`. The fault still retires every earlier Report from the poll, closed or open.
#[test]
fn a_clock_fault_after_the_close_leaves_the_closed_refusal() {
    use super::gate_fixture::{arena, attach_reserving, ticks};
    use crate::storage::device::DeviceStatus;
    let mut changed = Vec::new();
    for recorded in [true, false] {
        for fault in [None, Some(500)] {
            for close in [true, false] {
                let row = (recorded, fault, close);
                let arena = arena();
                let storage = super::gate_fixture::storage();
                let mut authority = super::ServingAuthority::fixture();
                authority.recorded = Some(Box::new([]));
                let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority);
                let time = Rc::new(Cell::new(Some(0)));
                volume.set_serving_clock(Box::new(Faulty(Rc::clone(&time))));
                ticks(&mut volume, &control, 64);
                assert!(volume.poll_report().is_ok(), "{row:?}: the gate's Report");
                if recorded {
                    registry.borrow_mut().report_status = Some(DeviceStatus::Nvme(0x6 << 1));
                } else {
                    registry.borrow_mut().budget = Some(0);
                }
                time.set(Some(1_000));
                ticks(&mut volume, &control, 4);
                registry.borrow_mut().budget = Some(0);
                assert_eq!(
                    volume.authority.refusal,
                    recorded.then_some(AuthorityRefusal::ReportMalformed),
                    "{row:?}: the refusal recorded before the close"
                );
                if close {
                    volume.authority_event(Event::Close);
                    assert_eq!(volume.authority_state(), State::Closed);
                }
                let before = closed_snapshot(&volume);
                time.set(fault);
                ticks(&mut volume, &control, 1);
                // The snapshot is read at a healthy reading, the fault's sample.
                time.set(Some(1_000));
                let after = closed_snapshot(&volume);
                assert_eq!(
                    after.5,
                    Err(crate::storage::PolledRefusal::UNREADABLE),
                    "{row:?}: the fault retires every earlier Report from the poll"
                );
                if (after.0, after.1, after.2, after.3, after.4)
                    != (before.0, before.1, before.2, before.3, before.4)
                {
                    changed.push((row, after.4));
                }
            }
        }
    }
    assert_eq!(
        changed,
        [
            ((true, None, false), Some(AuthorityRefusal::Clock)),
            ((true, Some(500), false), Some(AuthorityRefusal::Clock)),
            ((false, None, false), Some(AuthorityRefusal::Clock)),
            ((false, Some(500), false), Some(AuthorityRefusal::Clock)),
        ],
        "((refusal recorded, faulty reading, closed), refusal) of each snapshot the fault changed outside the poll's Report: the open machine's alone"
    );
}

/// ENDED-NEVER-RETIRES between owner polls: a serving Report that lists a registrant under an ended attach's key
/// defers it, and the next `owner_poll`, whose volume record ends that attach, admits it among the authority's
/// recorded pairs, so no Report past the deferral window withdraws. An unreadable Report carries the admitted pair
/// only while the poll's volume record still classes it ended. Control: with no such poll, the first Report past
/// the window withdraws with `Cause::Unverified` and no flip request.
#[test]
fn a_registrant_under_an_ended_key_is_deferred_then_admitted_by_the_owner_poll() {
    use super::gate_fixture::{arena, attach_reserving, limits, own};
    use crate::failover::attachments::InstanceId;
    use crate::failover::evidence::{Pair, Registrant};
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{listed, owner, report_of, serving, volume};
    use crate::failover::records::{
        AttachmentEvent, ERA, EventKind, Host, RecordedPair, VolumeState,
    };
    use crate::failover::retire::Target;
    use crate::failover::serving::Machine;
    const WINDOW: u64 = 10_000;
    let holder = owner();
    let mut record = volume(VolumeState::Active, holder.host);
    record.pairs = vec![RecordedPair {
        host: holder.host,
        pair: own(),
        attach: 0,
        limits: None,
    }];
    record.next = 3;
    record.events.push(AttachmentEvent {
        seq: 2,
        kind: EventKind::Ended,
        host: Host::new(holder.host.get() + 100).unwrap(),
        era: ERA,
        instance: Some(InstanceId::new("i-0eeeeeeeeeeeeeee0").unwrap()),
    });
    let late = Pair {
        exhid: crate::failover::identity::Exhid::new([0x77; 16]).unwrap(),
        key: crate::failover::records::attachment_key(2).unwrap(),
    };
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Arm {
        /// The owner poll's Report lists the late pair.
        Polled,
        /// The owner poll's Report lists the own pair alone.
        Unlisted,
        /// The owner poll lists the late pair, which then holds alone.
        Holds,
        /// No owner poll.
        Unpolled,
    }
    for arm in [Arm::Polled, Arm::Unlisted, Arm::Holds, Arm::Unpolled] {
        let fixture = super::ServingAuthority::fixture();
        let bounds = crate::failover::bounds::Bounds::new(
            limits().registrants(),
            1,
            WINDOW,
            limits().report_timeout(),
            100,
            0,
        )
        .unwrap();
        let session = fixture.session;
        let mut authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(super::gate_fixture::ZeroClock),
            session,
        );
        authority.recorded = Some(Box::new([own()]));
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut dev, control, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &control, 64);
        let own_entry = registry.borrow().entries[0];
        let late_entry = Registrant {
            cntlid: 20,
            holder: false,
            pair: late,
        };
        registry.borrow_mut().entries.push(late_entry);
        time.set(1_000);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        let report = dev.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip, report.pending),
            (None, None, true),
            "{arm:?}: the late registrant is deferred inside its window"
        );
        let shard = serving();
        let target = Target::of(&shard);
        let alone = listed(&[holder.instance.as_str()]);
        let reads = Reads {
            shard: Some(&shard),
            volume: Some(&record),
            listed: Some(&alone),
            peers: &[],
        };
        let entries = [own_entry, late_entry];
        let sole = [own_entry];
        let polled = report_of(&entries);
        let unlisted = report_of(&sole);
        match arm {
            Arm::Polled | Arm::Holds => {
                assert_eq!(
                    dev.owner_poll(
                        &holder,
                        target,
                        own(),
                        Ok(&polled),
                        &reads,
                        dev.serving_sample()
                    ),
                    Verdict::Continue
                );
                assert_eq!(
                    dev.authority.recorded.as_deref(),
                    Some(&[own(), late][..]),
                    "the poll admits the ended attach's registrant"
                );
                assert!(!dev.authority_report().pending);
            }
            Arm::Unlisted => {
                assert_eq!(
                    dev.owner_poll(
                        &holder,
                        target,
                        own(),
                        Ok(&unlisted),
                        &reads,
                        dev.serving_sample()
                    ),
                    Verdict::Continue
                );
                assert_eq!(
                    dev.authority.recorded.as_deref(),
                    Some(&[own()][..]),
                    "a Report that omits the late pair admits only the recorded pairs"
                );
                assert!(
                    !dev.authority_report().pending,
                    "the record classes the deferred pair ended, so its deferral drops"
                );
            }
            Arm::Unpolled => {}
        }
        if arm == Arm::Polled {
            let allocations = crate::instrument::allocations();
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    Ok(&polled),
                    &reads,
                    dev.serving_sample()
                ),
                Verdict::Continue
            );
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    Err(crate::storage::PolledRefusal::UNREADABLE),
                    &reads,
                    dev.serving_sample()
                ),
                Verdict::Unobserved
            );
            assert_eq!(
                crate::instrument::allocations(),
                allocations,
                "an unchanged admitted sequence allocates nothing, an unreadable Report included"
            );
            assert_eq!(
                dev.authority.recorded.as_deref(),
                Some(&[own(), late][..]),
                "an unreadable Report keeps the ended attach's registrant the record still classes ended"
            );
            let inconclusive = crate::failover::evidence::Report {
                regctl: 2,
                ..report_of(&sole)
            };
            let _ = dev.owner_poll(
                &holder,
                target,
                own(),
                Ok(&inconclusive),
                &reads,
                dev.serving_sample(),
            );
            assert_eq!(
                dev.authority.recorded.as_deref(),
                Some(&[own(), late][..]),
                "a Report whose count differs from its entries lends no rows, so the cached pair stays"
            );
        }
        if arm == Arm::Holds {
            {
                let mut registry = registry.borrow_mut();
                registry.entries[0].holder = false;
                registry.entries[1].holder = true;
            }
            time.set(2_000);
            super::gate_fixture::ticks(&mut dev, &control, 8);
            let report = dev.authority_report();
            assert_eq!(
                (report.withdrawal, report.flip.is_some()),
                (
                    Some(Cause::Report(
                        crate::failover::serving::ReportTrigger::new(
                            crate::failover::evidence::NotSole::ForeignHolder
                        )
                        .unwrap()
                    )),
                    true
                ),
                "an admitted ended-key pair that holds retires with the flip, as an unrecorded holder does"
            );
            continue;
        }
        time.set(3 * WINDOW);
        super::gate_fixture::ticks(&mut dev, &control, 8);
        let report = dev.authority_report();
        match arm {
            Arm::Polled | Arm::Unlisted => {
                assert!(
                    matches!(report.state, State::Recovering | State::Serving),
                    "{arm:?}"
                );
                assert_eq!(
                    (report.withdrawal, report.flip),
                    (None, None),
                    "{arm:?}: no withdrawal past the window"
                );
                if arm == Arm::Polled {
                    assert_eq!(
                        report.registrants,
                        Some(super::RegistrantJudgment::Ended),
                        "the admitted late pair reads as an ended registrant"
                    );
                }
                assert_eq!(
                    report.pending,
                    arm == Arm::Unlisted,
                    "{arm:?}: an unadmitted late pair takes a fresh deferral"
                );
                assert!(
                    dev.metadata_authorized(crate::failover::serving::MetadataKind::CheckpointRoot),
                    "{arm:?}: the Report renews the window"
                );
                assert_eq!(dev.authority.machine.window_start(), Some(3 * WINDOW));
            }
            Arm::Unpolled => assert_eq!(
                (report.withdrawal, report.flip),
                (Some(Cause::Unverified), None),
                "control: without the poll the deferral lapses"
            ),
            Arm::Holds => unreachable!(),
        }
        if arm == Arm::Polled {
            use crate::failover::records::{Record, Registration, SuccessorRule};
            let unreadable = Err(crate::storage::PolledRefusal::UNREADABLE);
            let host = Host::new(holder.host.get() + 100).unwrap();
            // A successor of `record`: entry 2 goes, and its host attaches again as entry 3 under entry 3's key with
            // a recorded pair of its own. Entry 2's key stays spent, so the record still classes the late pair ended.
            let fresh = Pair {
                exhid: crate::failover::identity::Exhid::new([0x78; 16]).unwrap(),
                key: crate::failover::records::attachment_key(3).unwrap(),
            };
            let mut reattached = record.clone();
            reattached.next = 4;
            for event in reattached.events.iter_mut().filter(|event| event.seq == 2) {
                event.kind = EventKind::Gone;
            }
            reattached.events.push(AttachmentEvent {
                seq: 3,
                kind: EventKind::Attach,
                host,
                era: ERA,
                instance: Some(InstanceId::new("i-0fffffffffffffff0").unwrap()),
            });
            reattached.pairs.push(RecordedPair {
                host,
                pair: fresh,
                attach: 3,
                limits: None,
            });
            assert_eq!(reattached.succeeds(&record), Ok(()));
            assert_eq!(reattached.registrant(&late), Registration::Ended);
            let reads_reattached = Reads {
                volume: Some(&reattached),
                ..reads
            };
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    unreadable,
                    &reads_reattached,
                    dev.serving_sample()
                ),
                Verdict::Unobserved
            );
            assert_eq!(
                (
                    dev.authority.recorded.as_deref(),
                    dev.authority.ended_admitted
                ),
                (Some(&[own(), fresh, late][..]), 1),
                "an unreadable Report carries the ended tail past the reattach, still ended"
            );
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    Ok(&unlisted),
                    &reads_reattached,
                    dev.serving_sample()
                ),
                Verdict::Continue
            );
            assert_eq!(
                (
                    dev.authority.recorded.as_deref(),
                    dev.authority.ended_admitted
                ),
                (Some(&[own(), fresh][..]), 0),
                "a conclusive Report that omits the late pair clears the ended tail"
            );
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    Ok(&polled),
                    &reads_reattached,
                    dev.serving_sample()
                ),
                Verdict::Continue
            );
            assert_eq!(
                (
                    dev.authority.recorded.as_deref(),
                    dev.authority.ended_admitted
                ),
                (Some(&[own(), fresh, late][..]), 1),
                "a Report that lists the late pair admits it again over the same successor"
            );
            // The carried tail keeps only pairs the read record classes ended. A synthetic read with entry 2 live
            // again and a recorded pair under the late key fails `succeeds` over either earlier record with
            // `SuccessorRule::Events`; it makes the late pair unknown and checks the carried-tail filter in isolation.
            let rekeyed = Pair {
                exhid: crate::failover::identity::Exhid::new([0x79; 16]).unwrap(),
                key: late.key,
            };
            let mut revived = record.clone();
            for event in revived.events.iter_mut().filter(|event| event.seq == 2) {
                event.kind = EventKind::Attach;
            }
            revived.pairs.push(RecordedPair {
                host,
                pair: rekeyed,
                attach: 2,
                limits: None,
            });
            assert_eq!(revived.succeeds(&record), Err(SuccessorRule::Events));
            assert_eq!(revived.succeeds(&reattached), Err(SuccessorRule::Events));
            assert_eq!(revived.registrant(&late), Registration::Unknown);
            let reads_revived = Reads {
                volume: Some(&revived),
                ..reads
            };
            assert_eq!(
                dev.owner_poll(
                    &holder,
                    target,
                    own(),
                    unreadable,
                    &reads_revived,
                    dev.serving_sample()
                ),
                Verdict::Unobserved
            );
            assert_eq!(
                (
                    dev.authority.recorded.as_deref(),
                    dev.authority.ended_admitted
                ),
                (Some(&[own(), rekeyed][..]), 0),
                "an unreadable Report carries no cached pair the record no longer classes ended"
            );
        }
    }
}

/// A serving clock whose reading a test can withhold.
struct Withheld(Rc<Cell<Option<u64>>>);
impl ServingClock for Withheld {
    fn now_us(&self) -> Option<u64> {
        self.0.get()
    }
}

/// The owner's volume record of the lapse tests, which records the own pair alone, and that record with `second`
/// enrolled for a second host's attach.
fn lapse_records(
    second: crate::failover::evidence::Pair,
) -> (
    crate::failover::records::VolumeRecord,
    crate::failover::records::VolumeRecord,
) {
    use super::gate_fixture::own;
    use crate::failover::poll_tests::{owner, volume};
    use crate::failover::records::{
        AttachmentEvent, ERA, EventKind, Host, RecordedPair, VolumeState,
    };
    let holder = owner();
    let mut record = volume(VolumeState::Active, holder.host);
    record.pairs = vec![RecordedPair {
        host: holder.host,
        pair: own(),
        attach: 0,
        limits: None,
    }];
    let mut admitting = record.clone();
    let host = Host::new(holder.host.get() + 77).unwrap();
    let seq = admitting.next;
    admitting.next += 1;
    admitting.events.push(AttachmentEvent {
        seq,
        kind: EventKind::Attach,
        host,
        era: ERA,
        instance: Some(
            crate::failover::attachments::InstanceId::new("i-0777777777777777a").unwrap(),
        ),
    });
    admitting.pairs.push(RecordedPair {
        host,
        pair: second,
        attach: seq,
        limits: None,
    });
    (record, admitting)
}

/// LAPSE-UNVERIFIED's absence cutoff follows every sighting of a pending pair, whichever Report anchored the pair.
/// An owner poll verifies the lapse only if its conclusive Report omits the pending pairs and was submitted after
/// the cutoff. A later Report of the withdrawn machine that lists a newcomer moves the cutoff past the conclusive
/// Report, so the poll keeps the lapse open.
#[test]
fn a_sighting_of_a_pending_pair_after_the_absence_report_voids_it() {
    use super::gate_fixture::{arena, attach_reserving, limits, own};
    use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
    use crate::failover::poll::Reads;
    use crate::failover::poll_tests::{owner, serving};
    use crate::failover::retire::Target;
    use crate::failover::serving::Machine;
    const WINDOW: u64 = 10_000;
    let expired = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
    };
    let newcomer = Pair {
        exhid: crate::failover::identity::Exhid::new([4; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 10).unwrap(),
    };
    for (anchored, sighted) in [(true, true), (true, false), (false, true), (false, false)] {
        let row = format!("anchored {anchored}, sighted {sighted}");
        let bounds = crate::storage::gate_fixture::bounds_with(limits(), WINDOW, 0);
        let session = super::ServingAuthority::fixture().session;
        let mut authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(super::gate_fixture::ZeroClock),
            session,
        );
        authority.recorded = Some(Box::new([own()]));
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut dev, device, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &device, 64);
        let own_entry = registry.borrow().entries[0];
        let listing = |pairs: &[Pair]| {
            let mut registry = registry.borrow_mut();
            registry.entries.truncate(1);
            for (at, pair) in pairs.iter().enumerate() {
                registry.entries.push(Registrant {
                    cntlid: 20 + at as u16,
                    holder: false,
                    pair: *pair,
                });
            }
        };
        listing(&[expired]);
        time.set(1_000);
        super::gate_fixture::ticks(&mut dev, &device, 8);
        let lapsed = 1_000 + WINDOW;
        let listed: &[Pair] = if anchored {
            &[expired, newcomer]
        } else {
            &[expired]
        };
        listing(listed);
        time.set(lapsed);
        super::gate_fixture::ticks(&mut dev, &device, 8);
        let report = dev.authority_report();
        assert_eq!(
            (report.withdrawal, report.flip, report.pending),
            (Some(Cause::Unverified), None, true),
            "{row}: the lapse withdraws with no flip request"
        );
        assert_eq!(
            dev.authority.pending.len(),
            listed.len(),
            "{row}: the lapse anchors each pair it lists"
        );
        let alone = [own_entry];
        let absent = Report {
            submitted_at: lapsed + 100,
            rtype: ReservationType::ExclusiveAccess,
            regctl: 1,
            entries: &alone,
        };
        let sent = lapsed + 150;
        if sighted {
            listing(&[newcomer]);
            time.set(lapsed + 200);
            super::gate_fixture::ticks(&mut dev, &device, 8);
            assert_eq!(
                dev.authority_report().withdrawal,
                Some(Cause::Unverified),
                "{row}: the newcomer inside its own window keeps the withdrawal"
            );
            assert_eq!(
                dev.authority.pending.len(),
                2,
                "{row}: the newcomer holds a deferral behind its sighting"
            );
        }
        let shard = serving();
        let reads = Reads {
            shard: Some(&shard),
            volume: None,
            listed: None,
            peers: &[],
        };
        time.set(lapsed + 300);
        let verdict = dev.owner_poll(
            &owner(),
            Target::of(&shard),
            own(),
            Ok(&absent),
            &reads,
            sent,
        );
        assert_eq!(dev.lapse_verified(), !sighted, "{row}: {verdict:?}");
    }
}

/// Each LAPSE-UNVERIFIED verification arm on a fresh lapse, with the non-holding pair still pending at the poll. A
/// shard read naming the tenure beside a conclusive Report submitted after the lapse that lists none of the pending
/// pairs verifies with no volume record, and the same read beside a Report that still lists the pair verifies
/// nothing. A shard read beside a volume record that admits the pair verifies, and one beside a volume record that
/// does not admit it retires on the Report that lists it.
#[test]
fn each_lapse_verification_arm_verifies_from_a_pending_pair() {
    use super::gate_fixture::{arena, attach_reserving, limits, own};
    use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{owner, serving};
    use crate::failover::retire::Target;
    use crate::failover::serving::Machine;
    const WINDOW: u64 = 10_000;
    let second = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
    };
    let (record, admitting) = lapse_records(second);
    // (row, the poll reads the shard record, its volume record, the Report lists the pair, retires, verifies)
    let rows = [
        ("absence", true, None, false, false, true),
        ("still listed", true, None, true, false, false),
        ("admission", true, Some(&admitting), true, false, true),
        ("not admitted", true, Some(&record), true, true, false),
        (
            "absence with no shard read",
            false,
            None,
            false,
            false,
            false,
        ),
    ];
    for (row, read_shard, volume, listed, retires, verifies) in rows {
        let bounds = crate::storage::gate_fixture::bounds_with(limits(), WINDOW, 0);
        let session = super::ServingAuthority::fixture().session;
        let mut authority = super::ServingAuthority::new(
            bounds,
            Machine::issued(bounds, &session, own()),
            Box::new(super::gate_fixture::ZeroClock),
            session,
        );
        authority.recorded = Some(Box::new([own()]));
        let arena = arena();
        let storage = super::gate_fixture::storage();
        let (mut dev, device, registry) = attach_reserving(&storage, &arena, authority);
        let time = Rc::new(Cell::new(0));
        dev.set_serving_clock(Box::new(Clock(Rc::clone(&time))));
        super::gate_fixture::ticks(&mut dev, &device, 64);
        let entries = [
            registry.borrow().entries[0],
            Registrant {
                cntlid: 20,
                holder: false,
                pair: second,
            },
        ];
        registry.borrow_mut().entries.push(entries[1]);
        time.set(1_000);
        super::gate_fixture::ticks(&mut dev, &device, 8);
        time.set(1_000 + WINDOW);
        super::gate_fixture::ticks(&mut dev, &device, 8);
        let report = dev.authority_report();
        assert_eq!(
            (report.withdrawal, report.pending),
            (Some(Cause::Unverified), true),
            "{row}: the lapse leaves the pair pending"
        );
        let now = 3_000 + WINDOW;
        time.set(now);
        let listing = if listed { &entries[..] } else { &entries[..1] };
        let report = Report {
            submitted_at: now - 1,
            rtype: ReservationType::ExclusiveAccess,
            regctl: listing.len() as u32,
            entries: listing,
        };
        let shard = serving();
        let reads = Reads {
            shard: read_shard.then_some(&shard),
            volume,
            listed: None,
            peers: &[],
        };
        let verdict = dev.owner_poll(
            &owner(),
            Target::of(&shard),
            own(),
            Ok(&report),
            &reads,
            now,
        );
        assert_eq!(
            (matches!(verdict, Verdict::Retire(_)), dev.lapse_verified()),
            (retires, verifies),
            "{row}: {verdict:?}"
        );
    }
}

/// LAPSE-UNVERIFIED at `owner_poll`, over a tenure withdrawn with `Cause::Unverified` for a non-holding pair outside
/// its recorded set. A Report listing the pair, with a shard read naming the tenure and a volume record that does not
/// admit the pair, retires one microsecond inside the Report's window and counts as unread at the window and when
/// the reads were sent before the Report's submission. The window is measured at the send sample of the reads,
/// whatever the clock reads at the poll, a clock with no reading included. A Report whose count does not match its
/// entries, and a conclusive Report
/// submitted no later than the lapse's last Report, show nothing absent. A poll without a shard read, and a poll
/// whose volume record was read by an earlier poll alone, verify nothing; a poll whose shard read names the tenure
/// beside a volume record that admits the pair verifies.
#[test]
fn an_unverified_owner_poll_takes_reports_inside_their_window_and_verifies_on_full_evidence() {
    use super::HoldState;
    use super::gate_fixture::{arena, attach_reserving, limits, own};
    use crate::failover::evidence::{Pair, Registrant, Report, ReservationType};
    use crate::failover::poll::{Reads, Verdict};
    use crate::failover::poll_tests::{owner, serving};
    use crate::failover::retire::Target;
    use crate::failover::serving::Machine;
    const WINDOW: u64 = 10_000;
    let second = Pair {
        exhid: crate::failover::identity::Exhid::new([3; 16]).unwrap(),
        key: crate::failover::identity::Key::decode((2 << 32) | 9).unwrap(),
    };
    let bounds = crate::storage::gate_fixture::bounds_with(limits(), WINDOW, 0);
    let session = super::ServingAuthority::fixture().session;
    let mut authority = super::ServingAuthority::new(
        bounds,
        Machine::issued(bounds, &session, own()),
        Box::new(super::gate_fixture::ZeroClock),
        session,
    );
    authority.recorded = Some(Box::new([own()]));
    let arena = arena();
    let storage = super::gate_fixture::storage();
    let (mut dev, device, registry) = attach_reserving(&storage, &arena, authority);
    let time = Rc::new(Cell::new(Some(0)));
    dev.set_serving_clock(Box::new(Withheld(Rc::clone(&time))));
    super::gate_fixture::ticks(&mut dev, &device, 64);
    let entries = [
        registry.borrow().entries[0],
        Registrant {
            cntlid: 20,
            holder: false,
            pair: second,
        },
    ];
    registry.borrow_mut().entries.push(entries[1]);
    time.set(Some(1_000));
    super::gate_fixture::ticks(&mut dev, &device, 8);
    time.set(Some(1_000 + WINDOW));
    super::gate_fixture::ticks(&mut dev, &device, 8);
    let report = dev.authority_report();
    assert_eq!(
        (report.withdrawal, report.flip, report.hold),
        (Some(Cause::Unverified), None, HoldState::Clear)
    );
    let lapsed = 1_000 + WINDOW;
    let holder = owner();
    let shard = serving();
    let target = Target::of(&shard);
    let (record, admitting) = lapse_records(second);
    let report_at = |submitted_at: u64, regctl: u32, entries| Report {
        submitted_at,
        rtype: ReservationType::ExclusiveAccess,
        regctl,
        entries,
    };
    let mut poll_sent = |sent: u64, now: Option<u64>, report: &Report<'_>, shard, volume| {
        time.set(now);
        let reads = Reads {
            shard,
            volume,
            listed: None,
            peers: &[],
        };
        let verdict = dev.owner_poll(&holder, target, own(), Ok(report), &reads, sent);
        (matches!(verdict, Verdict::Retire(_)), dev.lapse_verified())
    };
    let now = lapsed + 3_000;
    let both = &entries[..];
    // The age is measured at the reads' send sample, whatever the clock reads when the poll runs.
    for (row, at, sent, reading, retires) in [
        (
            "one microsecond inside the window at the send",
            now - WINDOW + 1,
            now,
            Some(now),
            true,
        ),
        (
            "at the window at the send",
            now - WINDOW,
            now,
            Some(now),
            false,
        ),
        (
            "sent before the Report's submission",
            now,
            now - 1,
            Some(now),
            false,
        ),
        (
            "inside the window at the send and two windows past it at the poll",
            now - 1,
            now,
            Some(now + 2 * WINDOW),
            true,
        ),
        (
            "inside the window at the send with no reading at the poll",
            now - WINDOW + 1,
            now,
            None,
            true,
        ),
    ] {
        assert_eq!(
            poll_sent(
                sent,
                reading,
                &report_at(at, 2, both),
                Some(&shard),
                Some(&record)
            ),
            (retires, false),
            "{row}"
        );
    }
    let alone = &entries[..1];
    assert_eq!(
        poll_sent(
            now,
            Some(now),
            &report_at(now - 1, 2, alone),
            Some(&shard),
            None
        ),
        (false, false),
        "a count that does not match the entries shows nothing absent"
    );
    assert_eq!(
        poll_sent(
            now,
            Some(now),
            &report_at(lapsed, 1, alone),
            Some(&shard),
            None
        ),
        (false, false),
        "a Report submitted no later than the lapse's last Report shows nothing absent"
    );
    assert_eq!(
        poll_sent(
            now,
            Some(now),
            &report_at(now - 1, 2, both),
            None,
            Some(&admitting)
        ),
        (false, false),
        "no shard read verifies nothing, though the volume record admits the pair"
    );
    assert_eq!(
        poll_sent(
            now,
            Some(now),
            &report_at(now - 1, 2, both),
            Some(&shard),
            None
        ),
        (false, false),
        "a shard read beside no volume record of this poll verifies nothing"
    );
    assert_eq!(
        poll_sent(
            now,
            Some(now),
            &report_at(now - 1, 2, both),
            Some(&shard),
            Some(&admitting)
        ),
        (false, true),
        "a shard read naming the tenure beside a volume record that admits the pair verifies"
    );
}
