use std::cell::Cell;
use std::rc::Rc;

use super::super::device::sim::{SimControl, SimDisk};
use super::super::readiness::State;
use super::super::recovery::{FormatId, Labeled, MetadataOutcome, Session};
use super::super::volume_fixture::{BUFFER, device_with};
use super::bootstrap_tests::{arena, attach_with, read_starts, run};
use super::fence::gated;
use super::gate_fixture::{bounds_with, limits, own, ticks};
use super::volume_tests::{TestVolume, storage as plain};
use super::{Fenced, ServingAuthority, ServingClock};
use crate::failover::records::Reach;
use crate::failover::serving::{Event, Machine, State as Serving};
use crate::host::renewal::read_naming;
use crate::storage::session_at;

const WINDOW: u64 = 10_000_000;
const CROSSED: u64 = 1_000;
const MARK: u64 = 20_001_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Arm {
    Pending,
    Minted,
}

#[derive(Clone, Default)]
struct ByHand {
    now: Rc<Cell<u64>>,
    unreadable: Rc<Cell<bool>>,
    behind_the_fault: Rc<Cell<Option<u64>>>,
}

impl ServingClock for ByHand {
    fn now_us(&self) -> Option<u64> {
        (!self.unreadable.get()).then(|| self.now.get())
    }
    fn clear_suspend(&mut self) {
        if let Some(now) = self.behind_the_fault.take() {
            self.now.set(now);
            self.unreadable.set(false);
        }
    }
}

fn authority(arm: Arm, session: Session, label: Labeled, clock: &ByHand) -> ServingAuthority {
    let bounds = bounds_with(limits(), WINDOW, 0);
    let machine = match arm {
        Arm::Pending => Machine::new(bounds, &session),
        Arm::Minted => Machine::gated(bounds, &session, own()),
    };
    let mut authority = ServingAuthority::new(bounds, machine, Box::new(clock.clone()), session);
    if arm == Arm::Pending {
        authority.pending_fence = Some(Fenced::assumed_record_for(own()));
    }
    authority.labeled(label)
}

fn disk(reach: Reach) -> (SimDisk, SimControl) {
    let (disk, control) = device_with(7, BUFFER);
    control.state_single_reach(own(), reach);
    (disk, control)
}

fn attached(
    (arm, reach): (Arm, Reach),
    (session, label): (Session, Labeled),
    check: impl FnOnce(&mut TestVolume<'_, '_>, &SimControl, &ByHand),
) {
    let _gated = gated();
    let clock = ByHand::default();
    clock.now.set(CROSSED);
    let (arena, storage) = (arena(), plain(2));
    let (disk, control) = disk(reach);
    let authority = authority(arm, session, label, &clock);
    let mut volume = attach_with(&storage, &arena, disk, authority);
    check(&mut volume, &control, &clock);
}

fn waiting(check: impl FnOnce(&mut TestVolume<'_, '_>, &SimControl, &ByHand)) {
    let row = (Arm::Pending, Reach::Instance);
    attached(
        row,
        (session_at(2, 0), Labeled::Unlabeled),
        |volume, control, clock| {
            ticks(volume, control, 32);
            assert_eq!(volume.serving_window(), (None, None, Some(MARK)), "premise");
            check(volume, control, clock);
        },
    );
}

fn read_at(volume: &mut TestVolume<'_, '_>, clock: &ByHand, now: u64) {
    clock.now.set(now);
    read_naming(volume);
}

#[test]
fn a_new_generation_s_window_opens_on_a_naming_read_sent_behind_the_wait_and_on_none_sent_at_its_mark()
 {
    for row in [
        (Arm::Pending, Reach::Instance),
        (Arm::Minted, Reach::Instance),
        (Arm::Minted, Reach::Attached),
    ] {
        attached(
            row,
            (session_at(2, 0), Labeled::Unlabeled),
            |volume, control, clock| {
                ticks(volume, control, 32);
                assert_eq!(volume.authority_state(), Serving::Recovering, "{row:?}");
                for sent_at in [CROSSED, MARK - 1, MARK] {
                    read_at(volume, clock, sent_at);
                    ticks(volume, control, 32);
                    assert_eq!(
                        (volume.serving_window(), volume.record_window_open()),
                        ((None, None, Some(MARK)), false),
                        "{row:?}: a naming read sent at {sent_at} opens nothing"
                    );
                    assert_eq!(volume.readiness(), State::Loading, "{row:?}");
                    assert!(
                        read_starts(control).is_empty(),
                        "{row:?}: no root is read inside the wait"
                    );
                }
                read_at(volume, clock, MARK + 1);
                assert_eq!(
                    volume.serving_window(),
                    (Some(20_001_001), Some(30_001_001), Some(MARK)),
                    "{row:?}: a naming read sent one microsecond behind the mark opens the window"
                );
                assert_eq!(run(volume, control), MetadataOutcome::Unformatted);
                assert_eq!(read_starts(control)[..2], [0, 4096], "{row:?}");
            },
        );
    }
}

#[test]
fn a_tenure_of_generation_1_and_one_whose_record_holds_a_label_cross_with_no_wait() {
    let id = FormatId([0x5c; 16]);
    for arm in [Arm::Pending, Arm::Minted] {
        for (generation, label) in [
            (1, Labeled::Unlabeled),
            (2, Labeled::Pending(id)),
            (2, Labeled::Committed(id)),
            (2, Labeled::Shared),
        ] {
            attached(
                (arm, Reach::Instance),
                (session_at(generation, 0), label),
                |volume, control, clock| {
                    ticks(volume, control, 32);
                    assert_eq!(
                        (volume.authority_state(), volume.serving_window()),
                        (Serving::Recovering, (None, None, None)),
                        "{arm:?}, generation {generation}, {label:?}"
                    );
                    read_at(volume, clock, CROSSED);
                    assert!(
                        volume.record_window_open(),
                        "{arm:?}, generation {generation}, {label:?}: the first naming read opens"
                    );
                },
            );
        }
    }
}

#[test]
fn a_failed_read_and_a_clock_fault_inside_the_wait_keep_its_mark() {
    waiting(|volume, _, clock| {
        clock.now.set(5_000_000);
        volume.authority_event(Event::ReadFailed { sent_at: 5_000_000 });
        assert_eq!(volume.withhold().failed_at(), Some(5_000_000), "premise");
        read_at(volume, clock, 5_000_001);
        assert_eq!(
            volume.serving_window(),
            (None, None, Some(MARK)),
            "a naming read behind a failed one opens nothing inside the wait"
        );
        clock.unreadable.set(true);
        clock.behind_the_fault.set(Some(6_000_000));
        assert_eq!(volume.serving_now(), 6_000_000, "premise: the fault passed");
        read_at(volume, clock, 6_000_001);
        assert_eq!(
            volume.serving_window(),
            (None, None, Some(MARK)),
            "a naming read behind a clock fault opens nothing inside the wait"
        );
    });
}

#[test]
fn a_suspend_that_outlasts_the_wait_moves_its_mark_to_the_resumed_reading() {
    waiting(|volume, _, clock| {
        clock.unreadable.set(true);
        clock.behind_the_fault.set(Some(30_000_000));
        assert_eq!(volume.serving_now(), 30_000_000, "premise: the resume");
        read_at(volume, clock, 30_000_000);
        assert_eq!(volume.serving_window(), (None, None, Some(30_000_000)));
        read_at(volume, clock, 30_000_001);
        assert!(volume.record_window_open());
    });
}

#[test]
fn an_unreadable_clock_at_the_crossing_leaves_the_pending_fence_until_a_reading_starts_the_wait() {
    let row = (Arm::Pending, Reach::Instance);
    let tenure = (session_at(2, 0), Labeled::Unlabeled);
    attached(row, tenure, |volume, control, clock| {
        clock.unreadable.set(true);
        ticks(volume, control, 32);
        assert_eq!(
            (
                volume.authority_state(),
                volume.authority.pending_fence.is_some(),
                control.admissions()
            ),
            (Serving::PreBoundary, true, 0),
            "no crossing and no medium admission without a reading"
        );
        clock.unreadable.set(false);
        clock.now.set(7_000_000);
        ticks(volume, control, 32);
        assert_eq!(volume.authority_state(), Serving::Recovering);
        assert_eq!(
            volume.serving_window(),
            (None, None, Some(27_000_000)),
            "the count starts at the reading that crossed"
        );
    });
}
