//! On both window bases, the authority refuses a serving-clock reading below a previously accepted reading.

use std::cell::Cell;
use std::rc::Rc;

use super::super::device::Disk;
use super::super::test_platform::TestPlatform;
use super::super::volume_fixture::{BUFFER, device_with};
use super::Volume;
use super::authority::{AuthorityRefusal, ServingClock};
use super::authority_tests::Clock;
use super::gate_fixture::{attach_reserving, bounds_with, limits, own, ticks};
use crate::failover::serving::{Event, Machine, MetadataKind, Outcome, Rejection, State};
use crate::storage::{Basis, ServingAuthority};

const WINDOW: u64 = 1_000;
const ROOT: MetadataKind = MetadataKind::CheckpointRoot;

/// `Asking` consumes `later` before reentering `authority`, so the nested read observes `later` and the outer read returns the original `time`.
struct Asking {
    time: Rc<Cell<u64>>,
    later: Rc<Cell<Option<u64>>>,
    authority: Rc<std::cell::OnceCell<std::rc::Weak<ServingAuthority>>>,
}
impl ServingClock for Asking {
    fn now_us(&self) -> Option<u64> {
        let own = self.time.get();
        if let Some(later) = self.later.take() {
            let authority = self.authority.get().and_then(std::rc::Weak::upgrade);
            self.time.set(later);
            let nested = authority.expect("the authority").reading();
            assert_eq!(nested, Some(later), "premise: the nested reading");
            self.time.set(own);
        }
        Some(own)
    }
}

struct Watched {
    clock: crate::storage::BootClock,
    failed: Rc<Cell<bool>>,
}
impl ServingClock for Watched {
    fn now_us(&self) -> Option<u64> {
        let read = self.clock.now_us();
        self.failed.set(self.failed.get() || read.is_none());
        read
    }

    fn clear_suspend(&mut self) {
        self.clock.clear_suspend();
    }
}

fn authority(time: &Rc<Cell<u64>>) -> ServingAuthority {
    let bounds = bounds_with(limits(), WINDOW, 0);
    let session = crate::storage::next_session();
    let machine = Machine::issued(bounds, &session, own());
    ServingAuthority::new(bounds, machine, Box::new(Clock(Rc::clone(time))), session)
}

fn on_each_basis(history: impl Fn(Basis, &mut dyn Tenure, &Cell<u64>)) {
    {
        let time = Rc::new(Cell::new(0));
        let (arena, storage) = (super::gate_fixture::arena(), super::gate_fixture::storage());
        let (mut volume, control, _registry) = attach_reserving(&storage, &arena, authority(&time));
        ticks(&mut volume, &control, 64);
        assert_eq!(volume.window_basis(), Some(Basis::Report), "premise");
        history(Basis::Report, &mut volume, &time);
    }
    let _gated = super::fence::gated();
    let time = Rc::new(Cell::new(0));
    let (arena, storage) = (
        super::bootstrap_tests::arena(),
        super::volume_tests::storage(2),
    );
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own(), crate::failover::records::Reach::Instance);
    let mut volume = super::bootstrap_tests::attach_with(&storage, &arena, disk, authority(&time));
    ticks(&mut volume, &control, 32);
    assert_eq!(volume.window_basis(), Some(Basis::Record), "premise");
    time.set(10);
    crate::host::renewal::read_naming(&mut volume);
    history(Basis::Record, &mut volume, &time);
}

trait Tenure {
    fn pass(&mut self) -> bool;
    fn check(&self) -> bool;
    fn dispatch(&mut self, stamp: u64) -> Outcome;
    fn state(&self) -> State;
    fn standing(&self) -> Standing;
}

/// The refusal, the window's start, end and recorded close, the fault's sample and the latest deadline sample.
type Standing = (
    Option<AuthorityRefusal>,
    (Option<u64>, Option<u64>, Option<u64>),
    Option<u64>,
    u64,
);

impl<D: Disk> Tenure for Volume<'_, '_, TestPlatform, D> {
    fn pass(&mut self) -> bool {
        self.authority_deadlines()
    }

    fn check(&self) -> bool {
        self.metadata_authorized(ROOT)
    }

    fn dispatch(&mut self, stamp: u64) -> Outcome {
        let token = self.serving_token().expect("a serving token");
        self.authority_event(Event::Metadata {
            token,
            now: stamp,
            kind: ROOT,
        })
    }

    fn state(&self) -> State {
        self.authority_state()
    }

    fn standing(&self) -> Standing {
        let a = &self.authority;
        (a.refusal, self.serving_window(), a.faulted_at, a.now)
    }
}

fn sampled(basis: Basis, volume: &mut dyn Tenure, time: &Cell<u64>) -> (u64, u64, u64) {
    let (_, (start, end, close), _, _) = volume.standing();
    let (Some(start), Some(end), None) = (start, end, close) else {
        panic!("{basis:?}: premise: an open window with no close: {start:?} {end:?} {close:?}");
    };
    assert_eq!(
        end - start,
        WINDOW,
        "{basis:?}: premise: the window's length"
    );
    let sample = start + 2;
    time.set(sample);
    assert!(!volume.pass(), "{basis:?}: premise: a healthy pass");
    assert_eq!(
        volume.standing(),
        (None, (Some(start), Some(end), None), None, sample),
        "{basis:?}: premise: the sample stands with no refusal"
    );
    (start, end, sample)
}

#[test]
fn a_check_that_read_the_window_s_end_keeps_it_ended_when_the_clock_steps_back_above_the_last_sample()
 {
    on_each_basis(|basis, volume, time| {
        let (start, end, sample) = sampled(basis, volume, time);
        time.set(end - 1);
        assert!(
            volume.check(),
            "{basis:?}: control: a check inside the window"
        );
        time.set(end);
        assert!(!volume.check(), "{basis:?}: premise: a check at the end");
        time.set(end - 1);
        assert!(
            !volume.check(),
            "{basis:?}: a check at {} behind one at {end} is refused, above the sample {sample}",
            end - 1
        );
        assert_eq!(
            volume.standing(),
            (None, (Some(start), Some(end), None), None, sample),
            "{basis:?}: the refused checks record no refusal, no close and no fault, and leave the deadline sample"
        );
        assert!(volume.pass(), "{basis:?}: the pass on that reading faults");
        assert_eq!(
            volume.standing(),
            (
                Some(AuthorityRefusal::Clock),
                (Some(start), Some(end), Some(end)),
                Some(sample),
                end
            ),
            "{basis:?}: the fault closes the window at the reading the check took and keeps the last sample"
        );
        assert!(!volume.check(), "{basis:?}: refused behind the pass");
    });
}

#[test]
fn a_metadata_event_stamped_above_the_pass_s_sample_is_rejected_and_raises_no_floor() {
    on_each_basis(|basis, volume, time| {
        let (start, end, sample) = sampled(basis, volume, time);
        let state = volume.state();
        time.set(sample + 10);
        assert_eq!(
            volume.dispatch(sample + 20),
            Outcome::Rejected(Rejection::Unsupported { state }),
            "{basis:?}: a stamp of {} above the fresh reading {}, both inside the window",
            sample + 20,
            sample + 10
        );
        assert_eq!(
            volume.standing(),
            (None, (Some(start), Some(end), None), None, sample + 10),
            "{basis:?}: the stamp records no fault and closes no window"
        );
        time.set(sample + 15);
        assert!(
            volume.check(),
            "{basis:?}: a check at {}, below the stamp, is admitted",
            sample + 15
        );
        assert!(
            matches!(volume.dispatch(sample + 15), Outcome::Admitted(_)),
            "{basis:?}: control: a stamp at the fresh reading is admitted"
        );
    });
}

#[test]
fn a_dispatch_that_reads_below_a_check_s_reading_refuses_and_records_the_clock_fault() {
    on_each_basis(|basis, volume, time| {
        let (start, _, sample) = sampled(basis, volume, time);
        time.set(sample + 40);
        assert!(volume.check(), "{basis:?}: premise: the caller's check");
        time.set(sample + 30);
        let judged = volume.dispatch(sample + 40);
        assert!(
            !matches!(judged, Outcome::Admitted(_)),
            "{basis:?}: the dispatch reads {} behind the check's {}: {judged:?}",
            sample + 30,
            sample + 40
        );
        assert_eq!(
            volume.standing(),
            (
                Some(AuthorityRefusal::Clock),
                (Some(start), Some(sample + 40), Some(sample + 40)),
                Some(sample),
                sample + 40
            ),
            "{basis:?}: the pass closes the window at the check's reading"
        );
    });
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Submit {
    Register,
    Acquire,
    GateReport,
    Periodic,
}

/// A clock reading from `authority_report` sets a lower bound for reservation submission. A submit reading strictly between the latest deadline sample and that bound defers the command and preserves the gate phase, Report presence, and deadline sample. At the bound, the submit sends the command.
#[test]
fn a_reservation_submit_that_reads_below_a_report_s_reading_and_above_the_last_sample_sends_nothing()
 {
    use super::fence::GateStep;
    use super::metadata::Phase;
    for submit in [
        Submit::Register,
        Submit::Acquire,
        Submit::GateReport,
        Submit::Periodic,
    ] {
        let time = Rc::new(Cell::new(0));
        let (arena, storage) = (super::gate_fixture::arena(), super::gate_fixture::storage());
        let (mut volume, control, registry) = attach_reserving(&storage, &arena, authority(&time));
        let step = match submit {
            Submit::Register => Some(GateStep::Register),
            Submit::Acquire => Some(GateStep::Acquire),
            Submit::GateReport => Some(GateStep::Report),
            Submit::Periodic => None,
        };
        let at_the_step = |volume: &Volume<'_, '_, TestPlatform, _>| match step {
            Some(step) => {
                volume.metadata.phase
                    == Phase::Gate {
                        step,
                        pending: None,
                    }
            }
            None => {
                volume.window_basis() == Some(Basis::Report) && volume.authority.report.is_none()
            }
        };
        let mut out = Vec::with_capacity(16);
        for _ in 0..64 {
            if at_the_step(&volume) {
                break;
            }
            control.tick(64);
            volume.poll_terminals(0, &out);
            if at_the_step(&volume) {
                break;
            }
            let _ = volume.poll_storage(0, &mut out);
            out.clear();
        }
        assert!(at_the_step(&volume), "{submit:?}: premise: the stage");
        if submit == Submit::Periodic {
            time.set(volume.authority.next_report);
            assert!(!volume.pass(), "{submit:?}: premise: a healthy pass");
            assert!(
                volume.authority_report_due(),
                "{submit:?}: premise: a Report is due"
            );
        }
        let act = |volume: &mut Volume<'_, '_, TestPlatform, _>| match submit {
            Submit::Periodic => volume.authority_reports(),
            _ => volume.gate_step(),
        };
        let standing = |volume: &Volume<'_, '_, TestPlatform, _>| {
            let a = &volume.authority;
            (
                (a.now, a.refusal, a.faulted_at, a.report.is_some()),
                (volume.metadata.phase.clone(), volume.metadata.gate_since),
                registry.borrow().log.len(),
            )
        };
        let sample = volume.authority.now;
        let before = standing(&volume);
        let (stale, taken) = (sample + 30, sample + 40);

        time.set(taken);
        let _ = volume.authority_report();
        assert_eq!(
            standing(&volume),
            before,
            "{submit:?}: premise: the report at {taken} moves neither the sample nor a command"
        );
        time.set(stale);
        assert_eq!(
            (act(&mut volume), standing(&volume)),
            (0, before.clone()),
            "{submit:?}: a submit that reads {stale}, above the sample {sample} and below {taken}, sends nothing"
        );

        time.set(taken);
        assert_eq!(
            act(&mut volume),
            1,
            "{submit:?}: control: the submit sends on {taken}"
        );
        let sent = registry.borrow().log.last().copied();
        let gate = super::gate_fixture::gate_log();
        let named = match submit {
            Submit::Register => sent == Some(gate[0]),
            Submit::Acquire => sent == Some(gate[1]),
            Submit::GateReport => sent == Some(gate[2]),
            Submit::Periodic => sent.is_some_and(|command| command.is_report()),
        };
        assert!(
            named && registry.borrow().log.len() == before.2 + 1,
            "{submit:?}: control: the one command of this submit reached the driver: {sent:?}"
        );
        assert_eq!(
            (volume.authority.now, volume.authority.report.is_some()),
            (taken, step.is_none_or(|step| step == GateStep::Report)),
            "{submit:?}: control: the submit's reading is the deadline sample"
        );
        if let Some(step) = step {
            assert!(
                matches!(volume.metadata.phase, Phase::Gate { step: at, pending: Some(_) } if at == step),
                "{submit:?}: control: the gate holds the submitted command"
            );
            assert_eq!(
                volume.metadata.gate_since, taken,
                "{submit:?}: control"
            );
        }
    }
}

#[test]
fn a_reading_that_returns_behind_a_later_one_taken_inside_its_own_clock_read_is_refused() {
    let (time, later) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(None)));
    let slot = Rc::new(std::cell::OnceCell::new());
    let clock = Asking {
        time: Rc::clone(&time),
        later: Rc::clone(&later),
        authority: Rc::clone(&slot),
    };
    let bounds = bounds_with(limits(), WINDOW, 0);
    let session = crate::storage::next_session();
    let machine = Machine::issued(bounds, &session, own());
    let authority = Rc::new(ServingAuthority::new(
        bounds,
        machine,
        Box::new(clock),
        session,
    ));
    slot.set(Rc::downgrade(&authority)).expect("an empty slot");
    time.set(10);
    assert_eq!(authority.reading(), Some(10), "premise: a plain reading");
    time.set(99);
    later.set(Some(100));
    assert_eq!(
        authority.reading(),
        None,
        "the read of 99 returns behind the nested reading of 100"
    );
    assert_eq!(later.get(), None, "premise: the nested reading ran");
    assert_eq!(authority.reading(), None, "99 stays below the nested 100");
    time.set(100);
    assert_eq!(authority.reading(), Some(100), "control: the nested value");
}

#[test]
fn the_boot_clock_s_readings_are_accepted_at_every_owner_turn_pass_and_check() {
    const TURNS: usize = 4_096;
    let _gated = super::fence::gated();
    let bounds = super::gate_fixture::bounds_of(limits());
    let session = crate::storage::next_session();
    let machine = Machine::issued(bounds, &session, own());
    let failed = Rc::new(Cell::new(false));
    let clock = Box::new(Watched {
        clock: crate::storage::BootClock::default(),
        failed: Rc::clone(&failed),
    });
    let authority = ServingAuthority::new(bounds, machine, clock, session);
    let (arena, storage) = (
        super::bootstrap_tests::arena(),
        super::volume_tests::storage(2),
    );
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own(), crate::failover::records::Reach::Instance);
    let mut volume = super::bootstrap_tests::attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert_eq!(volume.window_basis(), Some(Basis::Record), "premise");
    crate::host::renewal::read_naming(&mut volume);
    let mut refused = Vec::new();
    let mut last = volume.serving_sample();
    let mut judged = 0;
    for turn in 0..TURNS {
        ticks(&mut volume, &control, 1);
        let checks = [
            volume.check(),
            !volume.pass(),
            volume.check(),
            volume.authority_report().freshness_age_us.is_some(),
            volume.check(),
        ];
        let sample = volume.serving_sample();
        if failed.get() {
            break;
        }
        judged += 1;
        if checks != [true; 5] || sample < last {
            refused.push((turn, checks, last, sample));
        }
        last = sample;
    }
    assert!(
        judged > 0,
        "the host's boot clock refused a read in the first turn, so no turn is judged"
    );
    assert_eq!(
        refused,
        [],
        "(turn, [check, pass, check, report, check], the sample before, the sample) of each turn that refused"
    );
    if !failed.get() {
        let (refusal, _, faulted_at, _) = volume.standing();
        assert_eq!((refusal, faulted_at), (None, None), "no fault is recorded");
    }
}
