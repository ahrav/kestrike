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
use crate::host::serve::loop_tests::{ROUND_US, Stage, staged_fresh};
use crate::host::serve::tests::content;
use crate::storage::checkpoint::Cut;
use crate::storage::owner_fixture::{ask_sweep, residents, set_clock, try_reserve_at};
use crate::storage::warm_sim::object_key;
use crate::storage::{CaptureError, EngineBudget, FillPublishError, WorkBudget};

const RESIDENTS: u8 = 55;
const BURST: u8 = 18;
/// Each FILL of a sweep expires at `DEADLINE_NS` on the storage clock, which reads 1 until the sweep sets it to
/// this value.
const DEADLINE_NS: u64 = 3_000_000_000;

/// [`tenure_under`] records results through the end of the tenure's last pass.
/// `removed` counts the INVALIDATEs that succeeded on the judged pass's start turn, and `marked` is the storage's
/// side-list mark of that pass on the same turn, behind the removals. `abandoned` and `side_list` are the tenure's
/// count and flag at the end. `published` counts the Publishes from the judged pass's start on. `saved` is the most
/// entries the side list held on a turn of a walk, and `left` the residents at the end. `named` tells whether the
/// shard record names the judged pass's checkpoint.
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
    /// The tenure starts with [`Removals::Burst`] and runs a second pass over an empty spare cut and a zero capture
    /// budget.
    BurstThenBudget,
    /// The second pass publishes after the [`Removals::Burst`] pass.
    BurstThenPublish,
    /// A unit submit that panics abandons the storage's pass on the turn the pass starts.
    Unwound,
    /// [`Removals::Burst`], then a holder unwinds with the capture mutex held on the same turn.
    BurstThenPoison,
    /// The storage clock advances 20 us per walk batch.
    Resting,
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

/// The tenure's first pass starts at its open, which owes the cold tenure's first publication, and that pass's
/// Publish opens the suffix log; `tenure_under` feeds no bytes for it. Every later pass starts on the byte trigger
/// alone, which `tenure_under` feeds: for the judged pass behind the last FILL, for the second pass of
/// [`Removals::BurstThenBudget`] and [`Removals::BurstThenPublish`], and for one more pass wherever the log
/// refuses a FILL `History`. The second value is the owner's report entry over the duties' values on the tenure's
/// last turn.
fn tenure_under(q_cap: usize, removals: Removals) -> (Judged, Option<VolumeEntry>) {
    staged_fresh(fresh_store(), |mut stage| {
        let mut duties = duties_with_side(&stage, q_cap);
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (mut filled, mut removed, mut saved) = (0u8, 0usize, 0usize);
        // The pass at the open is the first one counted.
        let (mut asked, mut judged) = (1u64, None);
        let mut marked = Err(CaptureError::Idle);
        let mut entry = None;
        let (mut was_idle, mut sweeping) = (true, false);
        let mut resting = None;
        let mut second = false;
        let mut second_ran = false;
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
                    ask_sweep(storage);
                    let _ = storage.expire_step(&mut WorkBudget::new(1 << 20));
                }
                if resting.is_some() {
                    set_clock(storage, &[Some(now * 1_000), Some(now * 1_000 + 20_000)]);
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
                second_ran |= second && !idle;
                if duties.open != Open::Opened {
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
                            Some(Err(FillPublishError::History(_))) => {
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
                        Removals::Burst
                        | Removals::BurstThenBudget
                        | Removals::BurstThenPublish
                        | Removals::BurstThenPoison => {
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
                        Removals::Resting => resting = Some(now),
                        Removals::Budget => {
                            capture.budget = EngineBudget::new(0);
                            if let Pass::Walking { cut, .. } = &mut capture.pass {
                                *cut = Cut::new();
                            }
                        }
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
                    if removals == Removals::BurstThenPoison {
                        let unwound =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                storage.with_suffix(|_| panic!("capture lock cut"))
                            }));
                        assert!(unwound.is_err(), "the holder unwinds");
                        assert_eq!(
                            storage.capture_side_len(counter),
                            Err(CaptureError::Poisoned),
                            "the capture mutex is poisoned ahead of the next visit"
                        );
                    }
                } else if let (Some(counter), Some(start)) = (walking, resting)
                    && now == start + 2 * ROUND_US
                {
                    let mut budget = WorkBudget::new(1 << 20);
                    let Pass::Walking { cut, .. } = &capture.pass else {
                        panic!("the walk rests in place: {:?}", capture.pass);
                    };
                    let copied = cut.len();
                    for n in 1..=RESIDENTS {
                        let invalidated = owner.invalidate(&object_key(n), 4, &mut budget);
                        removed += usize::from(invalidated.is_ok());
                    }
                    marked = storage.capture_side_overflowed(counter);
                    if let Ok(held) = storage.capture_side_len(counter) {
                        assert_eq!(
                            held,
                            usize::from(RESIDENTS) - copied,
                            "the side list holds every member that the walk has yet to copy"
                        );
                        saved = held;
                    }
                } else if judged.is_some() && idle {
                    let twice = matches!(
                        removals,
                        Removals::BurstThenBudget | Removals::BurstThenPublish
                    );
                    if twice && !second {
                        if removals == Removals::BurstThenBudget {
                            (capture.budget, capture.spare) = (EngineBudget::new(0), Cut::new());
                        }
                        capture.policy.changed_bytes(u64::MAX);
                        second = true;
                    } else if !twice || second_ran {
                        entry = owner.report_entry(now, &duties.observed());
                        ended.set(true);
                    }
                }
                was_idle = idle;
                exit
            },
        );
        let stopped = match removals {
            Removals::BurstThenPoison => Exit::Fault(crate::host::serve::TAIL_UNREAD.to_owned()),
            _ => Exit::Stopped,
        };
        assert_eq!(
            served.exit, stopped,
            "a poisoned capture mutex gives the stop no count of its pending records"
        );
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

/// Eighteen INVALIDATEs arrive on the pass's start turn. At a side list of two the third overflows and the pass
/// ends abandoned with the tenure's flag set. At a side list of 4,096 the walk saves all eighteen, and the pass
/// publishes with the flag clear.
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

#[test]
fn invalidates_on_a_resting_turn_of_a_walk_are_saved_ahead_of_its_cursor_and_abandon_the_pass_at_a_side_list_of_two()
 {
    assert_eq!(
        judged_under(2, Removals::Resting),
        Judged {
            removed: 55,
            marked: Ok(true),
            abandoned: 1,
            published: 0,
            side_list: true,
            saved: 0,
            left: 0,
            named: false,
        },
        "the walk's first batch of 41 slots rests three turns: on the second, 14 residents or more lie ahead of \
         its cursor, and the third of them overflows a side list of two"
    );
    let roomy = judged_under(1 << 12, Removals::Resting);
    assert!(
        (14..55).contains(&roomy.saved),
        "41 slots hold at most 41 of the 55 residents: {} saved",
        roomy.saved
    );
    assert_eq!(
        roomy,
        Judged {
            removed: 55,
            marked: Ok(false),
            abandoned: 0,
            published: 1,
            side_list: false,
            saved: roomy.saved,
            left: 0,
            named: true,
        }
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

#[test]
fn a_later_published_pass_keeps_the_side_list_flag_of_its_tenure() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    let (judged, entry) = tenure_under(2, Removals::BurstThenPublish);
    assert_eq!(
        judged,
        Judged {
            removed: 18,
            marked: Ok(true),
            abandoned: 1,
            published: 1,
            side_list: true,
            saved: 0,
            left: 37,
            named: false,
        }
    );
    let entry = entry.expect("the owner's entry behind the second pass");
    assert_eq!(
        (entry.captures.abandoned, entry.captures.side_list),
        (Some(1), true)
    );
    assert_eq!(fired_on_entries("capture-side-list", &[entry; 3]), 1);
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
fn an_overflow_behind_a_poisoned_capture_mutex_sets_the_flag_and_fires_the_row() {
    use crate::failover::report::alarm_tests::fired_on_entries;
    let (judged, entry) = tenure_under(2, Removals::BurstThenPoison);
    assert_eq!(
        judged,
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
    let entry = entry.expect("the owner's entry behind the abandoned pass");
    assert_eq!(
        (entry.captures.abandoned, entry.captures.side_list),
        (Some(1), true)
    );
    assert_eq!(fired_on_entries("capture-side-list", &[entry; 3]), 1);
}

#[test]
fn a_walk_turn_ends_a_pass_with_the_mark_its_visit_read_and_raises_the_flag_for_an_unread_one() {
    use super::super::capture::{Walked, walk_turn};
    use crate::storage::{
        CaptureStanding as Standing, CaptureStood as Stood, capture_pass_standing,
        finish_test_capture,
    };
    let walked = |walked: Walked| match walked {
        Walked::More(_) => None,
        Walked::Abandoned { side_list, .. } => Some(side_list),
        Walked::Done(..) => panic!("the first turn of a walk takes no side list"),
    };
    let turn = |storage: &_, counter| {
        walked(walk_turn(
            storage,
            EngineBudget::unlimited(),
            (counter, crate::failover::records::UNIT_ENTRIES as usize),
            Cut::new(),
        ))
    };
    let cases = [
        (Stood::Active, Standing::Free, None),
        (Stood::Active, Standing::CaptureHeld, None),
        (Stood::Active, Standing::CapturePoisoned, Some(false)),
        (Stood::Active, Standing::GateHeld, None),
        (Stood::Active, Standing::GatePoisoned, Some(false)),
        (Stood::Active, Standing::Closed, Some(true)),
        (Stood::Overflowed, Standing::Free, Some(true)),
        (Stood::Overflowed, Standing::CaptureHeld, None),
        (Stood::Overflowed, Standing::CapturePoisoned, Some(true)),
        (Stood::Overflowed, Standing::GateHeld, Some(true)),
        (Stood::Overflowed, Standing::GatePoisoned, Some(true)),
        (Stood::Overflowed, Standing::Closed, Some(true)),
        (Stood::Unwound, Standing::Free, Some(false)),
        (Stood::Unwound, Standing::CaptureHeld, None),
        (Stood::Unwound, Standing::CapturePoisoned, Some(false)),
        (Stood::Unwound, Standing::GateHeld, Some(false)),
        (Stood::Unwound, Standing::GatePoisoned, Some(false)),
        (Stood::Unwound, Standing::Closed, Some(true)),
    ];
    let got = cases.map(|(stood, standing, _)| {
        let flag = capture_pass_standing(stood, standing, turn);
        (stood, standing, flag)
    });
    assert_eq!(got, cases);
    let later = capture_pass_standing(Stood::Overflowed, Standing::Free, |storage, counter| {
        turn(storage, counter + 1)
    });
    assert_eq!(later, Some(true), "a counter the storage has not reached");
    let ended = capture_pass_standing(Stood::Overflowed, Standing::Free, |storage, counter| {
        finish_test_capture(storage, counter).unwrap();
        turn(storage, counter)
    });
    assert_eq!(ended, Some(true), "a pass the storage ended");
}

/// Each removal counts the entry it saves, so the turn that takes the side list counts none: a walk turn counts at
/// most the members of its [`UNIT_ENTRIES`](crate::failover::records::UNIT_ENTRIES) slots.
#[test]
fn the_turn_that_takes_the_side_list_counts_none_of_its_entries() {
    use super::super::capture::{Walked, walk_turn};
    use crate::failover::records::UNIT_ENTRIES;
    use crate::storage::{RECOVERY_COUNTED, capture_pass_removed};
    const MEMBERS: u8 = 205;
    const REMOVED: u8 = 164;
    let counted = || RECOVERY_COUNTED.with(Cell::get);
    let before = counted();
    let (saves, turns, cut) = capture_pass_removed(MEMBERS, REMOVED, |storage, counter| {
        let saves = counted() - before;
        let (mut turns, mut cut) = (Vec::new(), Cut::new());
        let done = loop {
            let at = counted();
            let at_most = (counter, UNIT_ENTRIES as usize);
            let walked = walk_turn(storage, EngineBudget::unlimited(), at_most, cut);
            turns.push(counted() - at);
            match walked {
                Walked::More(more) => cut = more,
                Walked::Done(done, _) => break done,
                Walked::Abandoned { .. } => panic!("premise: the walk ends with its side list"),
            }
        };
        (saves, turns, done)
    });
    let most = turns.iter().copied().max();
    assert!(
        most <= Some(UNIT_ENTRIES),
        "a walk turn counted {most:?} entries: {turns:?}"
    );
    assert_eq!(turns.len(), 6, "five turns of 41 slots, then the side list");
    assert_eq!(turns[5], 0);
    assert_eq!(turns.iter().sum::<u64>(), u64::from(MEMBERS - REMOVED));
    assert_eq!(saves, u64::from(REMOVED));
    assert_eq!((cut.len(), cut.counted().rows), (205, 205));
}
