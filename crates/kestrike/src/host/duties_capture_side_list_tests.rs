use std::cell::Cell;
use std::sync::atomic::Ordering;

use super::{
    ADMIT_SIDE_LIST, CaptureDuties, Open, Pass, capture_duties_under, fresh_store, policy_sized,
    published, shard_record,
};
use crate::failover::report::VolumeEntry;
use crate::host::Exit;
use crate::host::duties::step_tests::NEVER;
use crate::host::duties::tests::{Filling, fill_bytes_until};
use crate::host::serve::loop_tests::{Stage, staged_fresh};
use crate::host::serve::tests::content;
use crate::storage::owner_fixture::{residents, set_clock, try_reserve_at};
use crate::storage::warm_sim::object_key;
use crate::storage::{CaptureError, EngineBudget, FillPublishError, WorkBudget};

const RESIDENTS: u8 = 55;
const BURST: u8 = 18;
/// Each FILL of a sweep expires at `DEADLINE_NS` on the storage clock, which reads 1 until the sweep sets it to
/// this value.
const DEADLINE_NS: u64 = 3_000_000_000;

/// `judged_under` returns after the pass ends.
/// `marked` is the storage's side-list mark of the pass on its start turn, behind the removals. `published` counts
/// the Publishes from the pass's start on. `saved` is the most entries the side list held on a turn of the walk,
/// and `left` the residents at the end. `named` tells whether the shard record names the pass's checkpoint.
#[derive(Debug, PartialEq, Eq)]
struct Judged {
    removed: usize,
    marked: Result<bool, CaptureError>,
    abandoned: u64,
    published: u64,
    side_list: bool,
    saved: usize,
    left: usize,
    named: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Removals {
    /// [`BURST`] INVALIDATEs on the turn the judged pass starts.
    Burst,
    /// One expiry step a turn from the turn the judged pass starts.
    Sweep,
    /// The case sets the capture budget to zero on the pass's start turn and preserves every resident.
    Budget,
    /// The tenure starts with [`Removals::Burst`] and runs its second pass with a zero capture budget.
    BurstThenBudget,
    /// A unit submit that panics abandons the storage's pass on the turn the pass starts.
    Unwound,
}

fn duties_with_side<'w>(stage: &Stage<'w>, q_cap: usize) -> CaptureDuties<'w> {
    ADMIT_SIDE_LIST.with(|admit| admit.set(true));
    let policy = policy_sized(NEVER, (1 << 12, 1 << 12), q_cap);
    let duties = capture_duties_under(stage, policy);
    ADMIT_SIDE_LIST.with(|admit| admit.set(false));
    duties
}

fn judged_under(q_cap: usize, removals: Removals) -> Judged {
    tenure_under(q_cap, removals).0
}

/// The tenure's passes start on the byte trigger alone, which `tenure_under` feeds: once to open the suffix log,
/// once more where the log refuses a FILL at its bound, and once for the judged pass behind the last FILL. The
/// second value is the owner's report entry over the duties' values on the tenure's last turn.
fn tenure_under(q_cap: usize, removals: Removals) -> (Judged, Option<VolumeEntry>) {
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = duties_with_side(&stage, q_cap);
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut filled, mut removed, mut saved) = (0u8, 0usize, 0usize);
        let (mut asked, mut judged) = (0u64, None);
        let mut marked = Err(CaptureError::Idle);
        let mut entry = None;
        let (mut was_idle, mut sweeping) = (true, false);
        let mut second = false;
        let ended = Cell::new(false);
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                // The stage's watermark configuration makes owner maintenance return `NotConfigured`. The case
                // services the fill tables and runs the one expiry step of a maintenance call itself.
                for shard in 0..2 {
                    let mut budget = WorkBudget::new(1 << 12);
                    let _ = storage.service_fills(crate::index::ShardIndex(shard), 2, &mut budget);
                }
                if sweeping {
                    let _ = storage.expire_step(&mut WorkBudget::new(1 << 20));
                }
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_mut().unwrap();
                let (idle, walking) = match capture.pass {
                    Pass::Idle => (true, None),
                    Pass::Walking { counter, .. } => (false, Some(counter)),
                    _ => (false, None),
                };
                if let Some(counter) = walking
                    && let Ok(held) = storage.capture_side_len(counter)
                {
                    saved = saved.max(held);
                }
                let settled = idle && capture.published == asked;
                if duties.open != Open::Opened {
                } else if asked == 0 {
                    capture.policy.changed_bytes(u64::MAX);
                    asked = 1;
                } else if filled < RESIDENTS {
                    let n = filled + 1;
                    if settled && filling.is_none() {
                        let reserved = try_reserve_at(storage, &object_key(n), 4, 40);
                        filling = reserved.map(|fill| (fill, 0));
                    }
                    if settled && filling.is_some() {
                        let deadline = match removals {
                            Removals::Sweep => DEADLINE_NS,
                            _ => u64::MAX,
                        };
                        let fill = (n, &content(n, n)[..]);
                        match fill_bytes_until(owner, storage, &mut filling, fill, deadline) {
                            None => {}
                            Some(Ok(())) => filled = n,
                            Some(Err(FillPublishError::History)) => {
                                capture.policy.changed_bytes(u64::MAX);
                                asked += 1;
                            }
                            Some(Err(other)) => panic!("the FILL of object {n}: {other:?}"),
                        }
                    }
                } else if judged.is_none() && settled {
                    capture.policy.changed_bytes(u64::MAX);
                    asked += 1;
                } else if let (None, true, Some(counter)) = (judged, was_idle, walking) {
                    judged = Some((counter, capture.published, capture.abandoned));
                    match removals {
                        Removals::Burst | Removals::BurstThenBudget => {
                            let mut budget = WorkBudget::new(1 << 20);
                            for n in 1..=BURST {
                                let invalidated = owner.invalidate(&object_key(n), 4, &mut budget);
                                removed += usize::from(invalidated.is_ok());
                            }
                        }
                        Removals::Sweep => {
                            set_clock(storage, &[Some(DEADLINE_NS)]);
                            sweeping = true;
                        }
                        Removals::Budget => capture.budget = EngineBudget::new(0),
                        Removals::Unwound => {
                            let unwound =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    let _ = storage
                                        .submit_capture_unit(counter, || panic!("submission cut"));
                                }));
                            assert!(unwound.is_err(), "the submit unwinds");
                            assert_eq!(
                                storage.capture_side_len(counter),
                                Err(CaptureError::Abandoned),
                                "the storage abandoned the pass ahead of the walk"
                            );
                        }
                    }
                    marked = storage.capture_side_overflowed(counter);
                } else if judged.is_some() && idle {
                    let owed = removals == Removals::BurstThenBudget && capture.abandoned < 2;
                    if owed && !second {
                        capture.budget = EngineBudget::new(0);
                        capture.policy.changed_bytes(u64::MAX);
                        second = true;
                    } else if !owed {
                        entry = owner.report_entry(now, &duties.observed());
                        ended.set(true);
                    }
                }
                was_idle = idle;
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(filled, RESIDENTS, "every FILL published");
        let (counter, published_before, abandoned_before) =
            judged.expect("a pass started behind the FILLs");
        assert_eq!(
            abandoned_before, 0,
            "no pass ended abandoned ahead of the judged one"
        );
        let capture = duties.capture.as_ref().unwrap();
        let named = shard_record(&stage.store).checkpoint;
        let judged = Judged {
            removed,
            marked,
            abandoned: capture.abandoned,
            published: published(&duties) - published_before,
            side_list: capture.side_list,
            saved,
            left: residents(storage),
            named: named.is_some_and(|named| named.capture == counter),
        };
        (judged, entry)
    })
}

/// Eighteen INVALIDATEs ahead of the walk overflow a side list of two at the third.
/// The pass ends abandoned with the tenure's flag set; `named` is false.
#[test]
fn eighteen_invalidates_abandon_a_pass_at_a_side_list_of_two_and_publish_at_4096() {
    assert_eq!(
        judged_under(2, Removals::Burst),
        Judged {
            removed: 18,
            marked: Ok(true),
            abandoned: 1,
            published: 0,
            side_list: true,
            saved: 0,
            left: 37,
            named: false,
        }
    );
    assert_eq!(
        judged_under(1 << 12, Removals::Burst),
        Judged {
            removed: 18,
            marked: Ok(false),
            abandoned: 0,
            published: 1,
            side_list: false,
            saved: 18,
            left: 37,
            named: true,
        }
    );
}

/// Each sweep turn removes at most one resident, and at 41 slots a turn the walk covers 64 slots in two turns. So
/// at most two removals lie ahead of the cursor, and the pass publishes at a side list of two with the flag clear.
#[test]
fn an_expiry_sweep_of_55_residents_publishes_at_a_side_list_of_two() {
    let swept = judged_under(2, Removals::Sweep);
    assert!(
        (1..=2).contains(&swept.saved),
        "the side list held {} entries",
        swept.saved
    );
    assert!(
        swept.left < usize::from(RESIDENTS),
        "the sweep removed residents"
    );
    assert_eq!(
        (swept.abandoned, swept.published, swept.side_list),
        (0, 1, false)
    );
    assert!(
        swept.named,
        "the shard record names the pass as its checkpoint"
    );
}

/// A pass whose walk the capture budget refuses ends abandoned with the side-list flag clear.
#[test]
fn a_pass_abandoned_by_its_budget_leaves_the_side_list_flag_clear() {
    assert_eq!(
        judged_under(2, Removals::Budget),
        Judged {
            removed: 0,
            marked: Ok(false),
            abandoned: 1,
            published: 0,
            side_list: false,
            saved: 0,
            left: 55,
            named: false,
        }
    );
}

/// For `capture-side-list`, a burst that reaches the side-list bound and abandons the pass supplies the fault
/// value; capture-budget abandonment supplies the clean value.
#[test]
fn an_overflow_gives_the_capture_side_list_row_and_a_budget_refusal_its_twin() {
    use crate::failover::report::alarm_tests::{controls, fired_on_entries};
    let (_, fault) = tenure_under(2, Removals::Burst);
    let (_, clean) = tenure_under(2, Removals::Budget);
    let fault = fault.expect("the owner's entry behind the burst");
    let clean = clean.expect("the owner's entry behind the budget refusal");
    let twin = controls::Twin {
        fault: fault.captures,
        clean: clean.captures,
    };
    assert_eq!(twin, controls::capture_side_list(), "capture-side-list");
    assert_eq!(fired_on_entries("capture-side-list", &[fault; 3]), 1);
    assert_eq!(fired_on_entries("capture-side-list", &[clean; 3]), 0);
}

/// The second, zero-budget pass raises `abandoned` to two and preserves the tenure's `side_list` flag.
#[test]
fn a_later_abandoned_pass_keeps_the_side_list_flag_of_its_tenure() {
    let (judged, entry) = tenure_under(2, Removals::BurstThenBudget);
    assert_eq!(
        judged,
        Judged {
            removed: 18,
            marked: Ok(true),
            abandoned: 2,
            published: 0,
            side_list: true,
            saved: 0,
            left: 37,
            named: false,
        }
    );
    let captures = entry
        .expect("the owner's entry behind the second pass")
        .captures;
    assert_eq!((captures.abandoned, captures.side_list), (Some(2), true));
}

/// After `submit_capture_unit` panics, `capture_side_len` returns `Err(CaptureError::Abandoned)`. With the pass's
/// mark clear, the walk leaves `side_list` false.
#[test]
fn a_pass_the_storage_abandoned_with_its_mark_clear_leaves_the_flag_clear() {
    use crate::failover::report::alarm_tests::{controls, fired_on_entries};
    let (judged, entry) = tenure_under(2, Removals::Unwound);
    assert_eq!(
        judged,
        Judged {
            removed: 0,
            marked: Ok(false),
            abandoned: 1,
            published: 0,
            side_list: false,
            saved: 0,
            left: 55,
            named: false,
        }
    );
    let entry = entry.expect("the owner's entry behind the abandoned pass");
    assert_eq!(entry.captures, controls::capture_side_list().clean);
    assert_eq!(fired_on_entries("capture-side-list", &[entry; 3]), 0);
}

#[test]
fn a_busy_mark_read_keeps_the_walk_and_a_failed_one_ends_it_with_the_flag_clear() {
    use super::super::capture::{Walked, marked};
    use crate::storage::checkpoint::Cut;
    let outcome = |mark: Result<bool, CaptureError>| match marked(Cut::new(), mark) {
        Walked::More(_) => None,
        Walked::Abandoned(_, bound) => Some(bound),
        Walked::Done(..) => panic!("a mark read ends no walk as done"),
    };
    assert_eq!(outcome(Ok(true)), Some(true));
    assert_eq!(outcome(Ok(false)), Some(false));
    assert_eq!(outcome(Err(CaptureError::Unavailable)), None);
    for refused in [
        CaptureError::Poisoned,
        CaptureError::Closed,
        CaptureError::Idle,
        CaptureError::Superseded,
    ] {
        assert_eq!(outcome(Err(refused)), Some(false), "{refused:?}");
    }
}
