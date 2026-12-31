use super::super::device::sim::{Origin, SimControl, SimDisk};
use super::super::readiness::State;
use super::super::recovery::MetadataOutcome;
use super::super::volume_fixture::{BUFFER, DEPTH, MEDIA, TICK, device_with, fixture_format};
use super::bootstrap_tests::{arena, attach_with, over, read_starts, run, writes};
use super::fence::{UNGATED, gated};
use super::gate_fixture::{medium, reserving, ticks};
use super::volume_tests::storage as plain;
use super::{Fenced, GateRefusal};
use crate::storage::ServingAuthority;

fn single_reach() -> (SimDisk, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(
        super::gate_fixture::own(),
        crate::failover::records::Reach::Instance,
    );
    (disk, control)
}

fn passes_then_formats(disk: SimDisk, control: &SimControl) {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    ticks(&mut volume, control, 32);
    assert!(volume.metadata.fenced.is_some(), "the gate passed");
    assert!(
        read_starts(control).is_empty(),
        "no probe precedes the first naming read"
    );
    volume.authority_event(crate::failover::serving::Event::Refresh { at: 0 });
    assert_eq!(volume.serving_window().0, None);
    ticks(&mut volume, control, 32);
    assert!(
        read_starts(control).is_empty(),
        "a bare refresh starts no probe"
    );
    crate::host::renewal::read_naming(&mut volume);
    assert_eq!(run(&mut volume, control), MetadataOutcome::Unformatted);
    assert_eq!(volume.readiness(), State::Loading);
    assert_eq!(
        control.refused(Origin::Model),
        0,
        "no medium command reached the device before the gate's admission"
    );
    assert_eq!(
        read_starts(control),
        [0, 4096, 0, 4096],
        "the probes and their second reads follow the gate"
    );
    assert_eq!(control.admissions(), 1, "the gate pass admits the medium");
    volume.format_from(fixture_format).expect("formats");
    assert_eq!(run(&mut volume, control), MetadataOutcome::Open);
    assert_eq!(writes(control), [0, 4096]);
    assert_eq!(
        control.admissions(),
        1,
        "the format and the open admit nothing further"
    );
}

#[test]
fn a_single_reach_driver_passes_the_gate_with_the_ungated_pass_cleared() {
    let (disk, control) = single_reach();
    passes_then_formats(disk, &control);
}

const ROOT_SEED: u64 = 0x0705_5eed_0000_0001;

fn arbitrary_roots(seed: u64) -> super::super::device::sim::Media {
    let store = super::super::device::sim::media(MEDIA);
    let mut stream = crate::storage::seeded::SplitMix64::new(seed);
    for word in store.borrow_mut()[..2 * 4096].as_chunks_mut::<8>().0 {
        *word = stream.next_u64().to_le_bytes();
    }
    store
}

#[test]
fn a_single_reach_driver_over_root_slots_of_arbitrary_bytes_formats_as_over_zeroed_media() {
    let store = arbitrary_roots(ROOT_SEED);
    assert!(store.borrow()[..2 * 4096].iter().any(|&byte| byte != 0));
    let (disk, control) = over(&store);
    control.state_single_reach(
        super::gate_fixture::own(),
        crate::failover::records::Reach::Instance,
    );
    passes_then_formats(disk, &control);
}

#[test]
fn a_single_reach_gate_passes_the_pending_value_the_authority_holds() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut authority = ServingAuthority::fixture_pre_boundary();
    authority.pending_fence = Some(Fenced::assumed_record_for(super::gate_fixture::own()));
    let mut volume = attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert!(volume.metadata.fenced.is_some(), "the gate passed");
    assert_eq!(volume.readiness(), State::Loading);
    assert_eq!(control.refused(Origin::Model), 0);
}

struct At(u64);
impl super::ServingClock for At {
    fn now_us(&self) -> Option<u64> {
        Some(self.0)
    }
}

const SAMPLE: u64 = 7;

fn under_a_pending_fence(
    record: bool,
    event: crate::failover::serving::Event,
) -> (Option<u64>, u64, Option<u64>) {
    let (arena, storage) = (arena(), plain(2));
    let (disk, _control) = device_with(7, BUFFER);
    let mut authority = ServingAuthority::fixture_pre_boundary();
    let own = super::gate_fixture::own();
    authority.pending_fence = Some(match record {
        true => Fenced::assumed_record_for(own),
        false => Fenced::assumed_for(own),
    });
    let mut volume = attach_with(&storage, &arena, disk, authority);
    volume.set_serving_clock(Box::new(At(SAMPLE)));
    volume.authority_event(event);
    let (_, _, expired) = volume.serving_window();
    let failed_at = volume.withhold().failed_at();
    (expired, volume.serving_sample(), failed_at)
}

#[test]
fn a_future_expiry_under_a_pending_record_fence_is_held_to_the_authority_s_sample() {
    use crate::failover::serving::Event;
    assert_eq!(
        under_a_pending_fence(true, Event::Expire { now: u64::MAX }),
        (Some(SAMPLE), SAMPLE, None),
        "a pending record fence records the close at the authority's sample, and an expiry marks no failed read"
    );
    assert_eq!(
        under_a_pending_fence(false, Event::Expire { now: u64::MAX }),
        (Some(u64::MAX), SAMPLE, None),
        "control: a pending report fence keeps the expiry's stamp as the recorded close"
    );
}

#[test]
fn a_future_failed_read_under_a_pending_record_fence_records_the_close_at_the_authority_s_sample() {
    use crate::failover::serving::Event;
    assert_eq!(
        under_a_pending_fence(true, Event::ReadFailed { sent_at: u64::MAX }),
        (Some(SAMPLE), SAMPLE, Some(SAMPLE)),
        "a pending record fence steps the failed read and its expiry at the authority's sample, which the withhold keeps as the failed read's mark"
    );
    assert_eq!(
        under_a_pending_fence(false, Event::ReadFailed { sent_at: u64::MAX }),
        (None, SAMPLE, Some(u64::MAX)),
        "control: a pending report fence steps the failed read as given, which records no close and marks the read's own stamp"
    );
}

/// In `PreBoundary` with `pending_fence` set to `None`, the dispatcher reads the driver's single-reach statement once per `Expire`. A statement present at that read holds a future expiry to the authority's sample even if the statement ends immediately afterward; a statement that ended before the read leaves the expiry at its supplied stamp.
#[test]
fn a_future_expiry_with_no_fence_reads_the_driver_s_single_reach_statement_once() {
    use crate::failover::serving::{Event, State as Serving};
    struct EndsReach(crate::storage::device::sim::SimControl);
    impl crate::storage::ServingClock for EndsReach {
        fn now_us(&self) -> Option<u64> {
            self.0.end_single_reach();
            Some(SAMPLE)
        }
    }
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Ends {
        BehindRead,
        InsidePass,
        Ahead,
    }
    for ends in [Ends::BehindRead, Ends::InsidePass, Ends::Ahead] {
        let ends_behind_read = ends == Ends::BehindRead;
        let (arena, storage) = (super::gate_fixture::arena(), super::gate_fixture::storage());
        let (mut volume, control, registry) =
            super::gate_fixture::attach_reserving(&storage, &arena, ServingAuthority::fixture());
        control.state_single_reach(
            super::gate_fixture::own(),
            crate::failover::records::Reach::Instance,
        );
        assert_eq!(
            (
                volume.authority_state(),
                volume.window_basis(),
                volume.authority.pending_fence.is_none(),
                volume.table.single_reach().is_some()
            ),
            (Serving::PreBoundary, None, true, true),
            "premise: before the crossing with no pending fence, the driver's statement is the basis"
        );
        match ends {
            Ends::BehindRead => {
                registry.borrow_mut().reach_ends_behind_read = Some(control.clone());
            }
            Ends::InsidePass => volume.set_serving_clock(Box::new(EndsReach(control.clone()))),
            Ends::Ahead => control.end_single_reach(),
        }
        if ends != Ends::InsidePass {
            volume.set_serving_clock(Box::new(At(SAMPLE)));
        }
        let reads = control.statement_reads();
        volume.authority_event(Event::Expire { now: u64::MAX });
        let (_, _, expired) = volume.serving_window();
        let own = volume.serving_sample();
        assert_eq!(own, SAMPLE, "premise: the pass took the clock's reading");
        assert_eq!(
            (control.statement_reads() - reads, expired),
            (1, Some(if ends_behind_read { own } else { u64::MAX })),
            "{ends:?}: one read of the statement, behind the deadline pass, decides the basis: a statement that \
             stood at that read holds the expiry to the own sample {own}, and one that had ended, ahead of the \
             dispatch or inside the pass, keeps the stamp as the recorded close"
        );
        assert!(
            volume.table.single_reach().is_none()
                && registry.borrow().reach_ends_behind_read.is_none(),
            "{ends:?}: the statement ended in each arm, behind the counted read where the fixture ends it there"
        );
    }
}

#[test]
fn the_read_function_closes_a_record_basis_volume_s_window_on_a_failed_read_and_withdraws_it_on_a_later_tenure()
 {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::gate_fixture::{OwnerClock, Strategy, bounds_with, limits, own};
    use crate::failover::records::{Record, ShardRecord};
    use crate::failover::serving::{Cause, Machine, State as Serving};
    use crate::host::renewal::Renewal;
    use crate::storage::store::sim::Arm;
    use crate::storage::store::{Key, Outcome, Store, StoreError, Write};
    const WINDOW: u64 = 1_000;
    let _gated = gated();
    for reach in [
        crate::failover::records::Reach::Instance,
        crate::failover::records::Reach::Attached,
    ] {
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = single_reach();
        let now = Rc::new(Cell::new(0));
        let clock = OwnerClock {
            strategy: Strategy::Honest {
                offset_us: 0,
                error_us: 0,
            },
            now: Rc::clone(&now),
        };
        let session = crate::storage::next_session();
        let bounds = bounds_with(limits(), WINDOW, 0);
        let machine = Machine::issued(bounds, &session, own());
        let authority = ServingAuthority::new(bounds, machine, Box::new(clock), session);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.window_basis(),
            Some(super::Basis::Record),
            "premise: the gate passed on the driver's statement"
        );
        let state = volume.authority_state();
        assert!(matches!(state, Serving::Recovering | Serving::Serving));
        let tenure = volume.tenure();
        let (target, active) = (tenure.target(), tenure.active());
        let naming = ShardRecord {
            shard: tenure.shard(),
            generation: target.generation,
            owner: target.owner,
            attempts: target.attempts,
            active,
            ..crate::storage::store_tests::record()
        };
        let naming = ShardRecord {
            reach,
            ..crate::storage::store_tests::instance_reach(naming)
        };
        let key = Key::Shard(naming.shard);
        let store = crate::storage::store_tests::planted(&naming);
        let mut client = crate::storage::store_tests::client(&store);
        let replace = |record: ShardRecord| {
            let current = (store.0.borrow().current(&key)).map(|item| item.version);
            let write = Write::Exact {
                expect: current.expect("the shard record"),
                value: record.encode(),
            };
            let outcome = store.clone().write(&key, &write);
            assert!(matches!(outcome, Outcome::Committed(_)), "{outcome:?}");
        };
        let mut renewal = Renewal::new(&mut client);
        now.set(10);
        assert_eq!(renewal.read(&mut volume, 0), Ok(()));
        assert_eq!(
            volume.serving_window(),
            (Some(10), Some(10 + WINDOW), None),
            "a naming read opens the window at its sent_at"
        );
        store.schedule(Arm::Unavailable);
        assert_eq!(renewal.read(&mut volume, 0), Err(StoreError::Unavailable));
        assert_eq!(
            volume.serving_window(),
            (Some(10), Some(10 + WINDOW), None),
            "a failed read sent at the window's start changes nothing"
        );
        now.set(30);
        store.schedule(Arm::Unavailable);
        assert_eq!(renewal.read(&mut volume, 0), Err(StoreError::Unavailable));
        assert_eq!(
            volume.serving_window(),
            (Some(10), Some(30), Some(30)),
            "a failed read closes the window at its own sent_at"
        );
        assert_eq!(volume.withhold().failed_at(), Some(30));
        assert_eq!(volume.authority_state(), state, "the state stays");
        assert_eq!(renewal.read(&mut volume, 0), Ok(()));
        assert_eq!(
            volume.serving_window(),
            (Some(10), Some(30), Some(30)),
            "a naming read sent at the reading of the close renews nothing"
        );
        now.set(50);
        assert_eq!(renewal.read(&mut volume, 0), Ok(()));
        assert_eq!(
            volume.serving_window(),
            (Some(50), Some(50 + WINDOW), Some(30)),
            "a naming read sent after the close reopens the window"
        );
        let kept = crate::storage::store_tests::client(&store).read_sent::<ShardRecord>(key, 40);
        volume.authority_renewal(kept.unwrap().naming(volume.tenure()).expect("a naming"));
        assert_eq!(
            volume.serving_window(),
            (Some(50), Some(50 + WINDOW), Some(30)),
            "a naming read kept from an earlier reading moves neither bound back"
        );
        let token = volume.serving_token().expect("a serving token");
        let root = |now| crate::failover::serving::Event::Metadata {
            token,
            now,
            kind: crate::failover::serving::MetadataKind::CheckpointRoot,
        };
        now.set(60);
        assert!(
            matches!(
                volume.authority_event(root(55)),
                crate::failover::serving::Outcome::Admitted(_)
            ),
            "premise: a root read inside the window is admitted"
        );
        now.set(40);
        let regressed = volume.authority_event(root(57));
        assert!(
            !matches!(regressed, crate::failover::serving::Outcome::Admitted(_)),
            "a root read dated by a regressed clock is judged at the authority's own sample: {regressed:?}"
        );
        now.set(70);
        assert_eq!(renewal.read(&mut volume, 0), Ok(()));
        replace(ShardRecord {
            attempts: naming.attempts + 1,
            ..naming
        });
        now.set(70);
        assert_eq!(renewal.read(&mut volume, 0), Ok(()));
        assert_eq!(
            (volume.authority_state(), volume.authority_withdrawal()),
            (Serving::Withdrawn, Some(Cause::Flipped)),
            "a record of a later attempt withdraws the volume's machine"
        );
        assert_eq!(volume.authority_flip(), None, "no flip request");
        replace(naming);
        now.set(90);
        let mut fresh = crate::storage::store_tests::client(&store);
        assert_eq!(Renewal::new(&mut fresh).read(&mut volume, 0), Ok(()));
        assert_eq!(
            volume.authority_state(),
            Serving::Withdrawn,
            "no later naming read reopens a withdrawn machine"
        );
    }
}

#[test]
fn a_record_basis_volume_refuses_a_metadata_admission_at_the_window_s_end_and_admits_it_behind_a_naming_read()
 {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::gate_fixture::{OwnerClock, Strategy, bounds_with, limits, own};
    use crate::failover::serving::Machine;
    use crate::host::renewal::read_naming;
    const WINDOW: u64 = 1_000;
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let now = Rc::new(Cell::new(0));
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(&now),
    };
    let session = crate::storage::next_session();
    let bounds = bounds_with(limits(), WINDOW, 0);
    let machine = Machine::issued(bounds, &session, own());
    let authority = ServingAuthority::new(bounds, machine, Box::new(clock), session);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.window_basis(),
        Some(super::Basis::Record),
        "premise: the gate passed"
    );
    now.set(10);
    assert!(
        !volume.record_window_open(),
        "no admission before a naming read"
    );
    read_naming(&mut volume);
    let token = volume.serving_token().expect("a serving token");
    let root = |now| crate::failover::serving::Event::Metadata {
        token,
        now,
        kind: crate::failover::serving::MetadataKind::CheckpointRoot,
    };
    now.set(12);
    let below = volume.authority_event(root(9));
    assert!(
        matches!(below, crate::failover::serving::Outcome::Admitted(_)),
        "on a healthy clock a root read dated below the window's start is judged at the authority's own sample, inside the window: {below:?}"
    );
    assert_eq!(
        volume.authority.faulted_at, None,
        "the clock stayed healthy, so the record basis alone raised the timestamp"
    );
    now.set(10 + WINDOW - 1);
    assert!(volume.record_window_open(), "admitted inside the window");
    let state = volume.authority_state();
    now.set(10 + WINDOW);
    assert!(!volume.record_window_open(), "refused at the window's end");
    let inside = volume.authority_event(root(10 + WINDOW - 1));
    assert!(
        !matches!(inside, crate::failover::serving::Outcome::Admitted(_)),
        "on a healthy clock a root read dated inside the window is judged at the authority's own sample: {inside:?}"
    );
    assert_eq!(
        volume.authority.faulted_at, None,
        "the clock stayed healthy to the window's end"
    );
    assert_eq!(
        (volume.serving_window(), volume.authority_state()),
        ((Some(10), Some(10 + WINDOW), None), state),
        "the end refuses, records no close and keeps the state"
    );
    read_naming(&mut volume);
    assert!(
        volume.record_window_open(),
        "admitted behind the naming read"
    );
    assert_eq!(
        volume.serving_window(),
        (Some(10 + WINDOW), Some(10 + 2 * WINDOW), None),
        "the naming read sent at the window's end opens [end, end + window)"
    );
}

type Dispatch = fn(
    &mut super::volume_tests::TestVolume<'_, '_>,
    crate::failover::serving::Event,
) -> crate::failover::serving::Outcome;

const RECORD_WINDOW: u64 = 1_000;

fn dispatched(
    volume: &mut super::volume_tests::TestVolume<'_, '_>,
    event: crate::failover::serving::Event,
) -> crate::failover::serving::Outcome {
    volume.authority_event(event)
}

/// After sampling deadlines, `stepped_as_given` preserves caller-supplied event timestamps.
fn stepped_as_given(
    volume: &mut super::volume_tests::TestVolume<'_, '_>,
    event: crate::failover::serving::Event,
) -> crate::failover::serving::Outcome {
    volume.authority_deadlines();
    let outcome = volume.authority.machine.step(event);
    volume.authority_effects();
    outcome
}

/// The dispatcher caps `ReadFailed.sent_at` at the serving sample and dispatches `ReadFailed` alone.
fn failed_read_held_without_its_expiry(
    volume: &mut super::volume_tests::TestVolume<'_, '_>,
    event: crate::failover::serving::Event,
) -> crate::failover::serving::Outcome {
    use crate::failover::serving::Event;
    match event {
        Event::ReadFailed { sent_at } => {
            volume.authority_deadlines();
            let own = volume.serving_sample();
            volume.authority_event(Event::ReadFailed {
                sent_at: sent_at.min(own),
            })
        }
        event => volume.authority_event(event),
    }
}

/// `check` starts with a record-basis window that a naming read opened at serving sample 10.
fn on_a_record_window_opened_at_ten(
    check: impl FnOnce(&mut super::volume_tests::TestVolume<'_, '_>),
) {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::gate_fixture::{OwnerClock, Strategy, bounds_with, limits, own};
    use crate::failover::serving::Machine;
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let now = Rc::new(Cell::new(0));
    let clock = OwnerClock {
        strategy: Strategy::Honest {
            offset_us: 0,
            error_us: 0,
        },
        now: Rc::clone(&now),
    };
    let session = crate::storage::next_session();
    let bounds = bounds_with(limits(), RECORD_WINDOW, 0);
    let machine = Machine::issued(bounds, &session, own());
    let authority = ServingAuthority::new(bounds, machine, Box::new(clock), session);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.window_basis(),
        Some(super::Basis::Record),
        "premise: the gate passed on the record basis"
    );
    now.set(10);
    crate::host::renewal::read_naming(&mut volume);
    assert_eq!(
        (volume.serving_window(), volume.serving_sample()),
        ((Some(10), Some(10 + RECORD_WINDOW), None), 10),
        "premise: the naming read opened the window at its send sample, the authority's own sample"
    );
    check(&mut volume);
}

fn a_failed_read_sent_ahead_closes_the_window_at_the_own_sample(dispatch: Dispatch) {
    use crate::failover::serving::{Event, Outcome, Reason};
    on_a_record_window_opened_at_ten(|volume| {
        let state = volume.authority_state();
        let outcome = dispatch(volume, Event::ReadFailed { sent_at: 10 + 500 });
        assert_eq!(
            (
                volume.serving_window(),
                volume.withhold().failed_at(),
                volume.authority_state()
            ),
            ((Some(10), Some(10), Some(10)), None, state),
            "a failed read sent ahead closes the window at the own sample 10, the window's start, and keeps the \
             state; the withhold takes the failure at that sample, which the naming read's refresh at 10 answers"
        );
        assert!(
            !volume.record_window_open(),
            "no admission behind the close"
        );
        assert_eq!(
            outcome,
            Outcome::Stayed(Reason::WindowClosed),
            "the dispatcher returns the outcome of the expiry at the own sample"
        );
    });
}

#[test]
fn a_record_basis_failed_read_sent_ahead_of_the_own_sample_closes_the_window_at_that_sample_from_its_start()
 {
    a_failed_read_sent_ahead_closes_the_window_at_the_own_sample(dispatched);
}

#[test]
#[should_panic(expected = "a failed read sent ahead closes the window at the own sample 10")]
fn negative_control_a_failed_read_stepped_at_its_own_send_time_keeps_the_window_open_past_the_own_sample()
 {
    a_failed_read_sent_ahead_closes_the_window_at_the_own_sample(stepped_as_given);
}

#[test]
#[should_panic(expected = "a failed read sent ahead closes the window at the own sample 10")]
fn negative_control_a_failed_read_held_to_the_own_sample_with_no_expiry_keeps_a_window_opened_at_that_sample()
 {
    a_failed_read_sent_ahead_closes_the_window_at_the_own_sample(
        failed_read_held_without_its_expiry,
    );
}

#[test]
fn a_clock_fault_s_second_reading_past_the_last_sample_records_the_close_there_and_becomes_the_own_sample()
 {
    use crate::failover::serving::{Event, OwnReport};
    struct UnreadableUntilAcknowledged(bool);
    impl super::ServingClock for UnreadableUntilAcknowledged {
        fn now_us(&self) -> Option<u64> {
            self.0.then_some(60)
        }
        fn clear_suspend(&mut self) {
            self.0 = true;
        }
    }
    on_a_record_window_opened_at_ten(|volume| {
        let token = volume.serving_token().expect("a serving token");
        volume.authority.clock = Box::new(UnreadableUntilAcknowledged(false));
        volume.authority_event(Event::OwnHolder(OwnReport {
            pair: super::gate_fixture::own(),
            lineage: token.lineage,
            submitted_at: 10,
            certified_at: 10,
        }));
        assert_eq!(
            (volume.serving_window(), volume.serving_sample()),
            ((Some(10), Some(10), Some(60)), 60),
            "the fault's pass cuts the window's end to the last sample 10, acknowledges the fault to its clock, \
             which reads 60 only behind that acknowledgement, and records the close at that second reading, \
             which becomes the own sample"
        );
    });
}

fn an_own_holder_report_is_rejected_in_each_state(dispatch: Dispatch) {
    use crate::failover::serving::{
        Cause, Event, OwnReport, Readiness, Rejection, State as Serving,
    };
    on_a_record_window_opened_at_ten(|volume| {
        let token = volume.serving_token().expect("a serving token");
        let now = std::rc::Rc::new(std::cell::Cell::new(10));
        volume.authority.clock = Box::new(super::gate_fixture::OwnerClock {
            strategy: super::gate_fixture::Strategy::Honest {
                offset_us: 0,
                error_us: 0,
            },
            now: std::rc::Rc::clone(&now),
        });
        let report = |at| {
            Event::OwnHolder(OwnReport {
                pair: super::gate_fixture::own(),
                lineage: token.lineage,
                submitted_at: at,
                certified_at: at,
            })
        };
        let judge = |volume: &mut super::volume_tests::TestVolume<'_, '_>, at| {
            now.set(at);
            let (state, window) = (volume.authority_state(), volume.serving_window());
            let outcome = dispatch(volume, report(at));
            let kept = (volume.authority_state(), volume.serving_window()) == (state, window);
            (state, outcome, kept)
        };
        assert_eq!(
            volume.authority_state(),
            Serving::Recovering,
            "premise: the crossing left the machine recovering"
        );
        let mut judged = vec![judge(volume, 11)];
        let ready = volume.authority_event(Event::Readiness(Readiness::ReadReady { token }));
        assert_eq!(
            volume.authority_state(),
            Serving::Serving,
            "premise: the read readiness under the same token moved the machine to Serving: {ready:?}"
        );
        judged.push(judge(volume, 12));
        volume.authority_event(Event::Withdraw(Cause::Planned));
        judged.push(judge(volume, 13));
        volume.authority_event(Event::Close);
        judged.push(judge(volume, 14));
        let rejected = |state| {
            (
                state,
                crate::failover::serving::Outcome::Rejected(Rejection::Unsupported { state }),
                true,
            )
        };
        assert_eq!(
            judged,
            [
                rejected(Serving::Recovering),
                rejected(Serving::Serving),
                rejected(Serving::Withdrawn),
                rejected(Serving::Closed)
            ],
            "(state, outcome, window and state kept) of each own-holder Report, each submitted at a sample of \
             its own past the window's opening sample, which the serving clock reads at its dispatch: the \
             record-basis dispatcher rejects every own-holder Report as unsupported in each state past the \
             crossing"
        );
    });
}

fn renewed_at_the_own_sample(
    volume: &mut super::volume_tests::TestVolume<'_, '_>,
    event: crate::failover::serving::Event,
) -> crate::failover::serving::Outcome {
    use crate::failover::serving::{Event, Outcome, Rejection};
    let Event::OwnHolder(report) = event else {
        return volume.authority_event(event);
    };
    volume.authority_deadlines();
    let state = volume.authority_state();
    let at = report.submitted_at.min(volume.serving_sample());
    volume.authority.machine.step(Event::Refresh { at });
    volume.authority_effects();
    Outcome::Rejected(Rejection::Unsupported { state })
}

#[test]
fn a_record_basis_dispatcher_rejects_an_own_holder_report_in_each_state_past_the_crossing() {
    an_own_holder_report_is_rejected_in_each_state(dispatched);
}

#[test]
#[should_panic(expected = "the record-basis dispatcher rejects every own-holder Report")]
fn negative_control_an_own_holder_report_stepped_as_given_stays_in_withdrawn_and_closed() {
    an_own_holder_report_is_rejected_in_each_state(stepped_as_given);
}

#[test]
#[should_panic(expected = "the record-basis dispatcher rejects every own-holder Report")]
fn negative_control_an_own_holder_report_that_renews_at_the_own_sample_moves_the_window() {
    an_own_holder_report_is_rejected_in_each_state(renewed_at_the_own_sample);
}

#[test]
fn a_pending_value_of_the_other_basis_ends_unfenced_unsupported_on_either_driver() {
    let own = super::gate_fixture::own();
    let single = || {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_for(own));
        let (disk, control) = single_reach();
        (authority, disk, control)
    };
    let held = || {
        let (disk, control) = single_reach();
        let authority = pending_under_a_token_of(own, Fenced::assumed_for(own));
        (authority, disk, control)
    };
    for (authority, disk, control) in [single(), held()] {
        let _gated = gated();
        let (arena, storage) = (arena(), plain(2));
        let mut volume = attach_with(&storage, &arena, disk, authority);
        let token = volume.serving_token().map(|token| (token.exhid, token.key));
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::Unsupported),
            "token {token:?}"
        );
        assert!(volume.metadata.fenced.is_none());
        assert_eq!(
            (volume.authority_state(), volume.window_basis()),
            (crate::failover::serving::State::PreBoundary, None),
            "token {token:?}: the machine crossed no boundary"
        );
        assert_eq!(control.admissions(), 0, "token {token:?}");
        assert_eq!(medium(&control), 0);
    }
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (mut volume, control, registry) = super::gate_fixture::attach_reserving(
        &storage,
        &arena,
        pending_under_a_token_of(own, Fenced::assumed_record_for(own)),
    );
    let token = volume.serving_token().map(|token| (token.exhid, token.key));
    assert_eq!(token, Some((own.exhid, own.key)), "premise: the own pair");
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported),
        "a record-basis value under a held token of the same pair on the reservation arm"
    );
    assert!(volume.metadata.fenced.is_none());
    assert_eq!(
        (volume.authority_state(), volume.window_basis()),
        (crate::failover::serving::State::PreBoundary, None),
        "the machine crossed no boundary"
    );
    assert!(registry.borrow().admissions.is_empty());
    assert!(registry.borrow().log.is_empty());
    assert_eq!(medium(&control), 0);
    let pending = |fenced| {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(fenced);
        authority
    };
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (mut volume, control, registry) = super::gate_fixture::attach_reserving(
        &storage,
        &arena,
        pending(Fenced::assumed_record_for(own)),
    );
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported),
        "a driver that states reservation limits refuses a pending record-basis value"
    );
    assert!(volume.metadata.fenced.is_none());
    assert_eq!(
        (volume.authority_state(), volume.window_basis()),
        (crate::failover::serving::State::PreBoundary, None),
        "no boundary was crossed"
    );
    assert_eq!(medium(&control), 0);
    assert!(registry.borrow().admissions.is_empty());
    assert!(
        registry.borrow().log.is_empty(),
        "the refusal issues no reservation command"
    );
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (mut volume, control, _registry) =
        super::gate_fixture::attach_reserving(&storage, &arena, pending(Fenced::assumed_for(own)));
    ticks(&mut volume, &control, 32);
    assert!(
        volume.metadata.fenced.is_some(),
        "the twin: the same driver passes a pending Report-basis value"
    );
    assert_eq!(volume.window_basis(), Some(super::Basis::Report));
}

#[test]
fn a_single_reach_gate_waits_while_the_authority_holds_neither_a_token_nor_a_pending_value() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture_standby());
    ticks(&mut volume, &control, 32);
    assert!(volume.table.single_reach().is_some());
    assert_eq!(
        volume.gate_step(),
        0,
        "a gate step under neither a token nor a pending value waits"
    );
    assert!(
        volume.metadata.fenced.is_none(),
        "a waiting gate mints nothing"
    );
    assert!(
        !volume.metadata_ready(),
        "a waiting single-reach gate reports no metadata work"
    );
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
    assert_eq!(volume.readiness(), State::Detached);
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_driver_that_states_reservation_limits_and_single_reach_ends_unfenced_unsupported() {
    both_statements_refuse_unsupported(ServingAuthority::fixture());
    both_statements_refuse_unsupported(ServingAuthority::fixture_pre_boundary());
    both_statements_refuse_unsupported(ServingAuthority::fixture_standby());
}

#[test]
fn a_single_reach_gate_ends_not_holder_for_a_pending_value_or_token_of_another_pair() {
    let own = super::gate_fixture::own();
    let foreign = super::gate_fixture::foreign();
    let other_key = crate::failover::evidence::Pair {
        key: foreign.key,
        ..own
    };
    let other_host = crate::failover::evidence::Pair {
        exhid: foreign.exhid,
        ..own
    };
    let pending = |pair| {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_record_for(pair));
        authority
    };
    let reported = |pair| {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_for(pair));
        authority
    };
    let cases = [
        (pending(other_key), own),
        (pending(other_host), own),
        (reported(other_key), own),
        (reported(other_host), own),
        (
            pending_under_a_token_of(other_key, Fenced::assumed_for(other_key)),
            own,
        ),
        (
            pending_under_a_token_of(other_host, Fenced::assumed_for(other_host)),
            own,
        ),
        (ServingAuthority::fixture(), other_key),
        (ServingAuthority::fixture(), other_host),
        (
            pending_under_a_token_of(other_key, Fenced::assumed_record_for(own)),
            own,
        ),
        (
            pending_under_a_token_of(other_host, Fenced::assumed_record_for(own)),
            own,
        ),
        (
            pending_under_a_token_of(other_key, Fenced::assumed_record_for(other_key)),
            own,
        ),
        (
            pending_under_a_token_of(other_host, Fenced::assumed_record_for(other_host)),
            own,
        ),
        (
            pending_under_a_token_of(other_key, Fenced::assumed_for(own)),
            own,
        ),
        (
            pending_under_a_token_of(other_host, Fenced::assumed_for(own)),
            own,
        ),
    ];
    for (authority, stated) in cases {
        let _gated = gated();
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = device_with(7, BUFFER);
        control.state_single_reach(stated, crate::failover::records::Reach::Instance);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        let stated = volume.table.single_reach().map(|reach| reach.own());
        let token = volume.serving_token().map(|token| (token.exhid, token.key));
        let pending = volume.authority.pending_fence.as_ref().map(Fenced::own);
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            "statement {stated:?}, token {token:?}, pending {pending:?}"
        );
        assert!(volume.metadata.fenced.is_none());
        assert_eq!(
            volume.authority_state(),
            crate::failover::serving::State::PreBoundary,
            "statement {stated:?}, token {token:?}, pending {pending:?}: the machine crossed no boundary"
        );
        assert_eq!(
            control.admissions(),
            0,
            "statement {stated:?}, token {token:?}, pending {pending:?}"
        );
        assert_eq!(medium(&control), 0);
    }
}

fn pending_under_a_token_of(
    held: crate::failover::evidence::Pair,
    pending: Fenced,
) -> ServingAuthority {
    let mut authority = ServingAuthority::fixture_pair_under(
        super::gate_fixture::limits(),
        crate::storage::next_session(),
        held,
    );
    authority.pending_fence = Some(pending);
    authority
}

#[test]
fn a_pending_value_under_a_held_token_of_another_pair_ends_not_holder_on_the_reservation_arm() {
    let own = super::gate_fixture::own();
    let foreign = super::gate_fixture::foreign();
    let others = [
        crate::failover::evidence::Pair {
            key: foreign.key,
            ..own
        },
        crate::failover::evidence::Pair {
            exhid: foreign.exhid,
            ..own
        },
    ];
    let bases: [fn(crate::failover::evidence::Pair) -> Fenced; 2] =
        [Fenced::assumed_for, Fenced::assumed_record_for];
    for (held, pending) in others
        .into_iter()
        .flat_map(|held| bases.map(|of| (held, of)))
    {
        let pending = pending(own);
        let case = format!("token {held:?}, pending on {:?}", pending.basis());
        let (arena, storage) = (super::gate_fixture::arena(), plain(2));
        let (mut volume, control, registry) = super::gate_fixture::attach_reserving(
            &storage,
            &arena,
            pending_under_a_token_of(held, pending),
        );
        assert!(volume.table.reservation_limits().is_some());
        assert!(volume.table.single_reach().is_none());
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            "{case}"
        );
        assert!(volume.metadata.fenced.is_none(), "{case}");
        assert_eq!(
            volume.authority_state(),
            crate::failover::serving::State::PreBoundary,
            "{case}: the machine crossed no boundary"
        );
        assert!(
            registry.borrow().admissions.is_empty(),
            "{case}: the refused gate admits nothing"
        );
        assert!(registry.borrow().log.is_empty(), "{case}");
        assert_eq!(medium(&control), 0, "{case}");
    }
}

#[test]
fn a_pending_value_under_a_held_token_of_another_pair_ends_not_holder_on_the_ungated_branch() {
    let own = super::gate_fixture::own();
    let foreign = super::gate_fixture::foreign();
    let others = [
        crate::failover::evidence::Pair {
            key: foreign.key,
            ..own
        },
        crate::failover::evidence::Pair {
            exhid: foreign.exhid,
            ..own
        },
    ];
    for held in others {
        assert!(UNGATED.get(), "the test-only ungated pass is set");
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = device_with(7, BUFFER);
        let mut volume = attach_with(
            &storage,
            &arena,
            disk,
            pending_under_a_token_of(held, Fenced::assumed_for(own)),
        );
        assert!(volume.table.reservation_limits().is_none());
        assert!(volume.table.single_reach().is_none());
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::NotHolder),
            "token {held:?}"
        );
        assert!(volume.metadata.fenced.is_none(), "token {held:?}");
        assert_eq!(
            volume.authority_state(),
            crate::failover::serving::State::PreBoundary,
            "token {held:?}: the machine crossed no boundary"
        );
        assert_eq!(control.admissions(), 0, "token {held:?}");
        assert_eq!(medium(&control), 0, "token {held:?}");
    }
}

#[test]
fn the_ungated_pass_under_a_held_token_of_another_pair_passes_for_that_pair_and_admits_once() {
    let held = super::gate_fixture::foreign();
    assert_ne!(held, super::gate_fixture::own());
    assert!(UNGATED.get(), "the test-only ungated pass is set");
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    let authority = ServingAuthority::fixture_pair_under(
        super::gate_fixture::limits(),
        crate::storage::next_session(),
        held,
    );
    assert!(authority.pending_fence.is_none());
    let mut volume = attach_with(&storage, &arena, disk, authority);
    assert!(volume.table.reservation_limits().is_none());
    assert!(volume.table.single_reach().is_none());
    ticks(&mut volume, &control, 32);
    assert!(
        !matches!(volume.metadata_outcome(), MetadataOutcome::Unfenced(_)),
        "{:?}",
        volume.metadata_outcome()
    );
    assert_eq!(
        volume.metadata.fenced.as_ref().map(Fenced::own),
        Some(held),
        "the gate passed for the held token's pair"
    );
    assert_eq!(control.admissions(), 1);
}

#[test]
fn the_driver_s_admission_follows_the_machine_s_boundary_crossing() {
    use crate::failover::serving::State as Serving;
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (mut volume, control, registry) =
        super::gate_fixture::attach_reserving(&storage, &arena, ServingAuthority::fixture());
    registry.borrow_mut().admission_panics = true;
    assert_eq!(volume.authority_state(), Serving::PreBoundary);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        ticks(&mut volume, &control, 32);
    }));
    assert!(unwound.is_err(), "the gate reached the driver's admission");
    assert_eq!(registry.borrow().admissions.len(), 1);
    assert_eq!(
        volume.authority_state(),
        Serving::Recovering,
        "the machine crossed its boundary ahead of the driver's admission"
    );
}

#[test]
fn a_statement_that_begins_while_the_gate_s_report_is_outstanding_ends_unfenced_unsupported() {
    use super::metadata::Phase;
    for owner_turn in [false, true] {
        let (arena, storage) = (super::gate_fixture::arena(), plain(2));
        let (mut volume, control, registry) =
            super::gate_fixture::attach_reserving(&storage, &arena, ServingAuthority::fixture());
        registry.borrow_mut().budget = Some(2);
        ticks(&mut volume, &control, 32);
        assert!(
            matches!(
                volume.metadata.phase,
                Phase::Gate {
                    step: super::GateStep::Report,
                    pending: Some(_),
                }
            ),
            "the Register and the Acquire completed and the Report is outstanding: {:?}",
            registry.borrow().log
        );
        assert!(volume.table.single_reach().is_none());
        {
            let mut registry = registry.borrow_mut();
            registry.reach_at_report = Some((control.clone(), super::gate_fixture::own()));
            registry.budget = None;
        }
        let mut out = Vec::with_capacity(16);
        control.tick(64);
        if owner_turn {
            volume.poll_terminals(0, &out);
        } else {
            let _ = volume.poll_storage(0, &mut out);
        }
        assert!(
            registry.borrow().reach_at_report.is_none(),
            "owner turn {owner_turn}: the statement began inside the poll that delivered the Report"
        );
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::Unsupported),
            "owner turn {owner_turn}: the verdict reads the statement as it stands at the verdict"
        );
        ticks(&mut volume, &control, 32);
        assert_eq!(
            volume.metadata_outcome(),
            MetadataOutcome::Unfenced(GateRefusal::Unsupported)
        );
        assert!(volume.metadata.fenced.is_none());
        assert!(
            registry.borrow().admissions.is_empty(),
            "the refused gate admits nothing"
        );
        assert_eq!(
            registry.borrow().log,
            super::gate_fixture::gate_log(),
            "the gate issued its three commands and no other"
        );
        assert_eq!(medium(&control), 0);
    }
}

fn both_statements_refuse_unsupported(authority: ServingAuthority) {
    let (arena, storage) = (super::gate_fixture::arena(), plain(2));
    let (disk, control) = single_reach();
    let (disk, registry) = reserving(disk);
    let volume = super::Volume::attach(
        &storage,
        &arena,
        disk,
        crate::storage::portable::scripted::ScriptedClock::trusted(),
        authority,
        DEPTH,
        TICK,
        &mut super::super::ledger::EngineBudget::new(1 << 25),
    );
    let mut volume = volume.map_err(|(error, _)| error).expect("attach");
    ticks(&mut volume, &control, 32);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported)
    );
    assert!(registry.borrow().log.is_empty(), "no Register is issued");
    assert!(
        registry.borrow().admissions.is_empty(),
        "the refused gate admits nothing"
    );
    assert_eq!(medium(&control), 0);
    assert_eq!(volume.readiness(), State::Withheld);
}

#[test]
fn a_statement_that_ends_before_the_gate_step_refuses_unsupported_with_no_medium_command() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed_record_for(super::gate_fixture::own()));
    let mut volume = attach_with(&storage, &arena, disk, authority);
    control.end_single_reach();
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported)
    );
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_device_gone_before_the_gate_step_loses_the_volume_with_no_medium_command() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed_record_for(super::gate_fixture::own()));
    let mut volume = attach_with(&storage, &arena, disk, authority);
    control.set_gone();
    ticks(&mut volume, &control, 8);
    assert!(volume.is_lost(), "the first poll reads the loss");
    assert_eq!(volume.metadata_outcome(), MetadataOutcome::Bootstrapping);
    assert_eq!(volume.readiness(), State::Withheld);
    assert_eq!(control.admissions(), 0);
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_device_gone_before_a_gate_step_with_no_room_for_a_pick_admits_no_medium() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut authority = ServingAuthority::fixture();
    authority.pending_fence = Some(Fenced::assumed_record_for(super::gate_fixture::own()));
    let mut volume = attach_with(&storage, &arena, disk, authority);
    control.set_gone();
    for _ in 0..8 {
        control.tick(64);
        let _ = volume.poll_storage(0, &mut Vec::with_capacity(1));
    }
    let ended = (
        volume.readiness(),
        control.admissions(),
        medium(&control),
        volume.metadata_outcome(),
    );
    assert_eq!(
        ended,
        (State::Withheld, 0, 0, MetadataOutcome::Bootstrapping),
        "(readiness, medium admissions, medium commands, outcome)"
    );
}

#[test]
fn a_single_reach_gate_admits_the_medium_once_on_a_pass_and_never_on_a_wait_or_a_refusal() {
    let (own, foreign) = (super::gate_fixture::own(), super::gate_fixture::foreign());
    let (disk, control) = single_reach();
    passes_then_formats(disk, &control);
    let pending = |pair| {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_record_for(pair));
        authority
    };
    let reported = |pair| {
        let mut authority = ServingAuthority::fixture_pre_boundary();
        authority.pending_fence = Some(Fenced::assumed_for(pair));
        authority
    };
    let (not_holder, unsupported) = (GateRefusal::NotHolder, GateRefusal::Unsupported);
    let cases = [
        ("a pending value", pending(own), own, false, Ok(1)),
        (
            "neither",
            ServingAuthority::fixture_standby(),
            own,
            false,
            Ok(0),
        ),
        (
            "another pair's pending value",
            pending(foreign),
            own,
            false,
            Err(not_holder),
        ),
        (
            "another pair's pending value on the Report basis",
            reported(foreign),
            own,
            false,
            Err(not_holder),
        ),
        (
            "another pair's token",
            ServingAuthority::fixture(),
            foreign,
            false,
            Err(not_holder),
        ),
        (
            "an ended statement under a token",
            ServingAuthority::fixture(),
            own,
            true,
            Err(unsupported),
        ),
        (
            "an ended statement under a pending value",
            pending(own),
            own,
            true,
            Err(unsupported),
        ),
    ];
    for (case, authority, stated, ends, expected) in cases {
        let _gated = gated();
        let (arena, storage) = (arena(), plain(2));
        let (disk, control) = device_with(7, BUFFER);
        control.state_single_reach(stated, crate::failover::records::Reach::Instance);
        let mut volume = attach_with(&storage, &arena, disk, authority);
        if ends {
            control.end_single_reach();
        }
        ticks(&mut volume, &control, 32);
        let _ = volume.gate_step();
        let refusal = match volume.metadata_outcome() {
            MetadataOutcome::Unfenced(refusal) => Some(refusal),
            _ => None,
        };
        assert_eq!(refusal, expected.err(), "{case}");
        let admissions = expected.unwrap_or(0);
        assert_eq!(control.admissions(), admissions, "{case}");
        assert_eq!(volume.metadata.fenced.is_some(), admissions == 1, "{case}");
        assert_eq!(medium(&control), 0, "{case}");
    }
}

#[test]
fn a_single_reach_gate_passes_a_pending_value_under_a_held_token_of_the_same_pair() {
    let _gated = gated();
    let own = super::gate_fixture::own();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = single_reach();
    let mut volume = attach_with(
        &storage,
        &arena,
        disk,
        pending_under_a_token_of(own, Fenced::assumed_record_for(own)),
    );
    let token = volume.serving_token().map(|token| (token.exhid, token.key));
    assert_eq!(token, Some((own.exhid, own.key)));
    let reads = control.statement_reads();
    let _ = volume.gate_step();
    assert!(volume.metadata.fenced.is_some(), "the gate step passed");
    assert!(
        volume.authority.pending_fence.is_none(),
        "the gate step took the pending value"
    );
    assert_eq!(
        control.statement_reads() - reads,
        1,
        "the pending arm reads the statement once to compare the pairs, and a mint would read it again"
    );
    ticks(&mut volume, &control, 32);
    assert_eq!(control.admissions(), 1);
    assert_eq!(
        control.refused(Origin::Model),
        0,
        "no medium command reached the device before the gate's admission"
    );
    assert!(
        read_starts(&control).is_empty(),
        "no probe precedes the first naming read"
    );
    crate::host::renewal::read_naming(&mut volume);
    ticks(&mut volume, &control, 32);
    assert_eq!(
        read_starts(&control),
        [0, 4096, 0, 4096],
        "the probes and their second reads follow the gate and the first naming read"
    );
}

#[test]
fn a_standby_over_a_driver_that_states_neither_ends_unfenced_unsupported() {
    let _gated = gated();
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture_standby());
    assert!(volume.serving_token().is_none() && volume.authority.pending_fence.is_none());
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported)
    );
    assert!(volume.metadata.fenced.is_none());
    assert_eq!(medium(&control), 0);
}

#[test]
fn a_single_reach_statement_is_judged_ahead_of_the_ungated_pass() {
    assert!(UNGATED.get(), "premise: the ungated pass holds");
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(
        super::gate_fixture::foreign(),
        crate::failover::records::Reach::Instance,
    );
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::NotHolder)
    );
    assert!(volume.metadata.fenced.is_none());
    assert_eq!(medium(&control), 0);
}

#[test]
#[should_panic(expected = "a driver that states neither statement refuses Unsupported")]
fn negative_control_the_ungated_pass_left_set_passes_a_driver_that_states_neither() {
    let _gated = gated();
    UNGATED.set(true);
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = device_with(7, BUFFER);
    let mut volume = attach_with(&storage, &arena, disk, ServingAuthority::fixture());
    ticks(&mut volume, &control, 8);
    assert_eq!(
        volume.metadata_outcome(),
        MetadataOutcome::Unfenced(GateRefusal::Unsupported),
        "a driver that states neither statement refuses Unsupported"
    );
    assert_eq!(medium(&control), 0);
}

/// `refuses_both` submits one read, checks its refusal, then one write over the same range and checks its refusal.
fn refuses_both(
    disk: &mut SimDisk,
    device: super::super::device::DeviceRange,
    memory: super::super::device::DmaRange,
) {
    use super::super::device::{CommandToken, Disk, RefusalReason};
    // SAFETY: a refused read leaves `memory` with the caller, and the assertion ends the test before a second
    // command reaches the range; the caller's page outlives the disk.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(1), device, memory) };
    assert_eq!(
        read.map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified)
    );
    // SAFETY: as above.
    let write = unsafe { disk.submit_write(CommandToken::from_raw(2), device, memory) };
    assert_eq!(
        write.map_err(|refusal| refusal.reason),
        Err(RefusalReason::NotVerified)
    );
}

#[test]
fn the_simulated_disk_stating_single_reach_refuses_the_medium_until_its_admission() {
    use super::super::device::sim::QuiesceMode;
    use super::super::device::{CommandToken, DeviceRange, Disk, DmaRange, QuiesceStatus};
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(std::ptr::NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    let (mut disk, control) = single_reach();
    refuses_both(&mut disk, device, memory);
    assert_eq!(control.refused(Origin::Model), 2);
    let own = super::gate_fixture::own();
    assert_eq!(disk.single_reach().map(|reach| reach.own()), Some(own));
    disk.admit_medium(&Fenced::assumed_for(own));
    // SAFETY: `page` outlives the accepted read: the reset quiesce below returns `Stopped` and clears it before the
    // test ends, and `page` is declared ahead of the disk.
    let read = unsafe { disk.submit_read(CommandToken::from_raw(3), device, memory) };
    assert_eq!(read.map_err(|refusal| refusal.reason), Ok(()));
    assert_eq!(disk.single_reach().map(|reach| reach.own()), Some(own));
    assert_eq!(disk.quiesce(), QuiesceStatus::Pending);
    assert!(
        disk.single_reach().is_none(),
        "a quiesce ends the statement"
    );
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
}

#[test]
fn the_simulated_disk_keeps_its_medium_closed_after_a_quiesce_or_a_foreign_admission() {
    use super::super::device::{DeviceRange, Disk, DmaRange};
    let mut page = [0u8; 4096];
    let memory = DmaRange::new(std::ptr::NonNull::from(&mut page).cast(), 0, 4096);
    let device = DeviceRange::new(0, 4096).unwrap();
    let (mut disk, control) = single_reach();
    let _ = disk.quiesce();
    let _ = disk.quiesce();
    assert!(disk.single_reach().is_none());
    disk.admit_medium(&Fenced::assumed_for(super::gate_fixture::own()));
    refuses_both(&mut disk, device, memory);
    let (mut foreign, _) = single_reach();
    foreign.admit_medium(&Fenced::assumed_for(super::gate_fixture::foreign()));
    refuses_both(&mut foreign, device, memory);
    assert_eq!(control.refused(Origin::Model), 2);
    let (own, other) = (super::gate_fixture::own(), super::gate_fixture::foreign());
    let near = [
        crate::failover::evidence::Pair {
            key: other.key,
            ..own
        },
        crate::failover::evidence::Pair {
            exhid: other.exhid,
            ..own
        },
    ];
    let (mut held, control) = single_reach();
    for (admissions, pair) in near.into_iter().enumerate() {
        held.admit_medium(&Fenced::assumed_for(pair));
        refuses_both(&mut held, device, memory);
        assert_eq!(
            control.refused(Origin::Model),
            2 * (admissions + 1),
            "{pair:?}"
        );
        assert_eq!(held.single_reach().map(|reach| reach.own()), Some(own));
    }
}

/// `fence_uses` classifies the token patterns of `text` that read as a `.fenced` field access: `set` before
/// `= Some(`, `present` before `.is_some()` or `.is_none()`, and otherwise up to four following tokens joined by
/// spaces. It skips a `.fenced(` call and a `..fenced` range.
fn fence_uses(text: &str) -> Vec<String> {
    let tokens = crate::oracle::guard_tests::tokens(text);
    let mut uses = Vec::new();
    for at in 0..tokens.len() {
        let field = tokens[at] == "." && tokens.get(at + 1) == Some(&"fenced");
        if !field || (at > 0 && tokens[at - 1] == ".") {
            continue;
        }
        match &tokens[at + 2..] {
            ["(", ..] => {}
            ["=", "Some", "(", ..] => uses.push("set".to_owned()),
            [".", "is_some" | "is_none", "(", ")", ..] => uses.push("present".to_owned()),
            rest => uses.push(rest.iter().take(4).copied().collect::<Vec<_>>().join(" ")),
        }
    }
    uses
}

/// `production_sources` returns production `.rs` sources under `root`, nested directories included, as sorted
/// pairs of the path below `root` and the text. It opens each file with `O_NOFOLLOW` and reads the text through
/// that descriptor after its metadata identifies the opened file as a regular file.
///
/// # Errors
///
/// The walk accepts directories and regular files. Type violations (including links) and I/O errors report the
/// affected path.
fn production_sources(root: &std::path::Path) -> Result<Vec<(String, String)>, String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let named =
        |path: &std::path::Path, error: std::io::Error| format!("{}: {error}", path.display());
    let irregular = |path: &std::path::Path| {
        format!(
            "{} is neither a directory nor a regular file",
            path.display()
        )
    };
    let (mut pending, mut found) = (vec![root.to_path_buf()], Vec::new());
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).map_err(|error| named(&dir, error))? {
            let path = entry.map_err(|error| named(&dir, error))?.path();
            let kind = std::fs::symlink_metadata(&path)
                .map_err(|error| named(&path, error))?
                .file_type();
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if !kind.is_file() {
                return Err(irregular(&path));
            }
            let name = (path
                .strip_prefix(root)
                .expect("the walk stays under its root"))
            .to_string_lossy()
            .into_owned();
            if !name.ends_with(".rs") || crate::oracle::guard_tests::test_source(&name) {
                continue;
            }
            let mut file = std::fs::OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                .open(&path)
                .map_err(|error| named(&path, error))?;
            let opened = file.metadata().map_err(|error| named(&path, error))?;
            if !opened.is_file() {
                return Err(irregular(&path));
            }
            let mut text = String::new();
            file.read_to_string(&mut text)
                .map_err(|error| named(&path, error))?;
            found.push((name, text));
        }
    }
    found.sort();
    Ok(found)
}

/// `fence_findings` treats `set` and `present` as allowed forms. It returns path-labeled violations and the
/// sorted set of forms `fence_uses` found.
fn fence_findings(sources: &[(String, String)]) -> (Vec<String>, Vec<String>) {
    let (mut wrong, mut forms) = (Vec::new(), std::collections::BTreeSet::new());
    for (name, text) in sources {
        for form in fence_uses(text) {
            if form != "set" && form != "present" {
                wrong.push(format!("{name}: .fenced {form}"));
            }
            forms.insert(form);
        }
    }
    (wrong, forms.into_iter().collect())
}

#[test]
fn the_volume_s_sources_only_set_the_fence_value_and_test_its_presence() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/storage/volume");
    let sources = production_sources(&dir)
        .expect("the volume's directory holds directories and regular files");
    let (wrong, forms) = fence_findings(&sources);
    assert_eq!(wrong, Vec::<String>::new());
    assert_eq!(
        forms,
        ["present", "set"],
        "the scan read a set and a presence test, and no other form"
    );
}

#[test]
fn the_fence_scan_reads_field_accesses_by_token_under_nested_directories_and_refuses_a_link() {
    let rows: [(&str, &[&str]); 12] = [
        ("a.metadata.fenced = Some(x);", &["set"]),
        ("a.metadata.fenced.is_some()", &["present"]),
        ("a.metadata . fenced\n    . is_none ( )", &["present"]),
        ("a.metadata . fenced.clone()", &[". clone ( )"]),
        ("a.metadata.fenced /* held */ .take()", &[". take ( )"]),
        (
            "let m = &mut a.metadata; m.fenced.as_ref()",
            &[". as_ref ( )"],
        ),
        ("a.metadata.fenced == Some(x)", &["= = Some ("]),
        ("keep(a.metadata.fenced)", &[")"]),
        ("a.fenced()", &[]),
        ("for at in 0..fenced {}", &[]),
        ("Metadata { fenced: None }", &[]),
        (
            "// a.metadata.fenced.take()\nlet s = \"a.metadata.fenced.take()\";",
            &[],
        ),
    ];
    for (text, uses) in rows {
        assert_eq!(fence_uses(text), uses, "{text}");
    }

    let root = crate::scratch::own_dir(&std::env::temp_dir(), "fence-scan", 0o700);
    let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
    std::fs::create_dir_all(root.join("nested/deeper")).unwrap();
    std::fs::create_dir(root.join("cases_tests")).unwrap();
    write("top.rs", "a.metadata.fenced = Some(x);");
    write("nested/deeper/inner.rs", "a.metadata.fenced.take()");
    write("top_tests.rs", "a.metadata.fenced.take()");
    write("cases_tests/case.rs", "a.metadata.fenced.take()");
    write("notes.txt", "a.metadata.fenced.take()");
    let read = production_sources(&root);
    let walked = read.as_ref().is_ok_and(|sources| {
        let names = sources.iter().map(|(name, _)| name.as_str());
        names.eq(["nested/deeper/inner.rs", "top.rs"])
    });
    let findings = read.as_deref().map(fence_findings);
    let target = root.join("top.rs");
    std::os::unix::fs::symlink(&target, root.join("nested/linked.rs")).unwrap();
    let linked = production_sources(&root);
    std::fs::remove_dir_all(&root).unwrap();
    assert!(walked, "{read:?}");
    assert_eq!(
        findings,
        Ok((
            vec!["nested/deeper/inner.rs: .fenced . take ( )".to_owned()],
            vec![". take ( )".to_owned(), "set".to_owned()],
        ))
    );
    assert!(
        linked.as_ref().is_err_and(
            |error| error.contains("linked.rs is neither a directory nor a regular file")
        ),
        "{linked:?}"
    );
}
