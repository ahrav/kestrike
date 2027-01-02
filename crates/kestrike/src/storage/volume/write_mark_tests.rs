//! Only device failures and short writes set `WRITE_FAILED` on every live member's slot word in a joined write.

use super::super::super::budget::WorkBudget;
use super::super::super::extent::ExtentLocator;
use super::super::super::gate::GateError;
use super::super::super::owner_fixture::held_units;
use super::super::super::volume_fixture::settle;
use super::super::super::word::{RANGE_DROPPED, WRITE_FAILED, WRITE_MARKS, refs};
use super::super::volume_tests::last_submitted;
use super::*;
use crate::failover::evidence::RESERVATION_CONFLICT;
use crate::failover::planned::Writes;
use crate::storage::device::sim::QuiesceMode;
use crate::storage::device::{CommandToken, QuiesceProgress};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Fault(Fault),
    Written,
    WrittenUnderALaterTenure,
    WrittenOnLostDevice,
    LostAheadOfTheFlush,
    WithdrawnAheadOfTheFlush,
    RefusedAtTheFlush,
    Closed,
    Unwound,
    Quiesced,
}

const EIO: DeviceStatus = DeviceStatus::Kernel(-5);

fn marked(
    storage: &Storage<TestPlatform>,
    reservation: &ExtentReservation<'_, TestPlatform>,
) -> bool {
    let pool = storage.live_pool().expect("live");
    pool.word(reservation.id().slot_index()) & WRITE_FAILED != 0
}

fn recorded(
    storage: &Storage<TestPlatform>,
    reservation: &ExtentReservation<'_, TestPlatform>,
) -> bool {
    let (start, len) = held_units(storage, reservation.id());
    let extent = ExtentLocator::new(start, len).expect("a held extent");
    let pool = storage.live_pool().expect("live");
    pool.failed_writes.take(extent)
}

fn quiesce<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
) {
    control.set_quiesce(QuiesceMode::Reset);
    let mut progress = volume.close();
    for _ in 0..4 {
        poll(volume, out);
        progress = volume.close();
    }
    assert!(
        matches!(progress, QuiesceProgress::Quiesced(_)),
        "premise: the stop is proven: {progress:?}"
    );
    poll(volume, out);
}

fn submit<'a>(
    volume: &mut TestVolume<'_, 'a>,
    control: &SimControl,
    out: &mut Vec<ReadEvent<'a>>,
) -> CommandToken {
    poll(volume, out);
    assert_eq!(
        accepted_writes(control).len(),
        1,
        "premise: one joined command is at the device"
    );
    assert_eq!(volume.tenure_writes(), Writes::Open);
    last_submitted(control)
}

/// Each result reports whether the corresponding one-unit member's slot word holds `WRITE_FAILED` after `end`, and whether a failed range is recorded on its extent.
fn marks_behind(end: End) -> ([(bool, bool); 2], Writes) {
    let storage = joined_storage(JOIN);
    let arena = arena_with(4, 8);
    let (mut volume, control, sets) = joined_pair(&storage, &arena);
    let mut out = Vec::with_capacity(8);
    assert_eq!(
        volume.tenure_writes(),
        Writes::Open,
        "{end:?}: a run that waits for its flush is an open write"
    );
    match end {
        End::Fault(fault) => {
            let token = submit(&mut volume, &control, &mut out);
            control.fault(token, fault);
            settle(&mut volume, &control);
        }
        End::Written => {
            submit(&mut volume, &control, &mut out);
            settle(&mut volume, &control);
        }
        End::WrittenUnderALaterTenure => {
            submit(&mut volume, &control, &mut out);
            volume.serve_later_tenure();
            settle(&mut volume, &control);
        }
        End::WrittenOnLostDevice => {
            submit(&mut volume, &control, &mut out);
            control.tick(64);
            control.set_gone();
            volume.table.poll(&mut volume.scratch);
            assert!(
                volume.scratch.len() == 1 && volume.table.recorded_loss(),
                "premise: the poll took the command's terminal and recorded the loss"
            );
            poll(&mut volume, &mut out);
            assert!(
                volume.lost && volume.scratch.is_empty(),
                "premise: the lost volume applied its taken terminal"
            );
        }
        End::LostAheadOfTheFlush => {
            control.set_gone();
            assert!(volume.is_lost(), "premise: the receive path reads the loss");
            poll(&mut volume, &mut out);
            assert_eq!(accepted_writes(&control), [], "premise: nothing is written");
        }
        End::WithdrawnAheadOfTheFlush => {
            let _ = storage.withdraw();
            poll(&mut volume, &mut out);
            assert_eq!(accepted_writes(&control), [], "premise: nothing is written");
        }
        End::RefusedAtTheFlush => {
            control.refuse_next(SubmitRefusal {
                reason: RefusalReason::InvalidRange,
                code: None,
            });
            poll(&mut volume, &mut out);
            assert_eq!(accepted_writes(&control), [], "premise: nothing is written");
        }
        End::Closed => {
            let _ = volume.close();
            assert_eq!(
                volume.open_runs.len(),
                0,
                "premise: close ends the open run"
            );
        }
        End::Unwound => {
            control.unwind_next(Some(Unwind::Submit));
            let unwound = catch_unwind(AssertUnwindSafe(|| volume.poll_storage(0, &mut out)));
            control.unwind_next(None);
            assert!(unwound.is_err(), "premise: the submit unwinds");
            quiesce(&mut volume, &control, &mut out);
        }
        End::Quiesced => {
            let token = submit(&mut volume, &control, &mut out);
            control.hold(token);
            quiesce(&mut volume, &control, &mut out);
        }
    }
    if end == End::Written {
        for (index, (reservation, set)) in sets.iter().enumerate() {
            let progress = volume.write_progress(*set).expect("live");
            assert!(progress.is_ready(), "premise: set {index}: {progress:?}");
            assert_eq!(slot_refs(&storage, reservation), 0, "premise: set {index}");
        }
    } else {
        every_member_failed(&storage, &volume, &sets, &format!("premise: {end:?}"));
    }
    let marks = [0, 1].map(|index| {
        let member = &sets[index].0;
        (marked(&storage, member), recorded(&storage, member))
    });
    (marks, volume.tenure_writes())
}

#[test]
fn a_device_or_short_failure_marks_every_member_and_each_other_ending_marks_none() {
    let deposed = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
    for (end, mark, writes) in [
        (End::Fault(Fault::Status(EIO)), true, Writes::Strayed),
        (End::Fault(Fault::Short { units: 1 }), true, Writes::Strayed),
        (End::Fault(Fault::Status(deposed)), false, Writes::Strayed),
        (End::Written, false, Writes::Ended),
        (End::WrittenUnderALaterTenure, false, Writes::Ended),
        (End::WrittenOnLostDevice, false, Writes::Strayed),
        (End::LostAheadOfTheFlush, false, Writes::Ended),
        (End::WithdrawnAheadOfTheFlush, false, Writes::Ended),
        (End::RefusedAtTheFlush, false, Writes::Ended),
        (End::Closed, false, Writes::Ended),
        (End::Unwound, false, Writes::Strayed),
        (End::Quiesced, false, Writes::Strayed),
    ] {
        assert_eq!(
            marks_behind(end),
            ([(mark, false); 2], writes),
            "{end:?}: a member of one extent records no range"
        );
    }
}

#[test]
fn a_failed_joined_command_records_the_own_span_of_each_member_of_several_extents_or_sets_the_dropped_range_bit()
 {
    use super::super::super::failed_writes::FAILED_WRITE_LIMIT;
    for (full, order) in [false, true]
        .into_iter()
        .flat_map(|full| [[1, 0], [0, 1]].map(|order| (full, order)))
    {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = joined_pair(&storage, &arena);
        for (_, set) in &sets {
            let record = (volume.writes.get_mut(set.slot, set.generation))
                .expect("premise: the member's set is live");
            record.progress.len_units += 1;
        }
        let pool = storage.live_pool().expect("live");
        if full {
            for entry in 0..FAILED_WRITE_LIMIT as u64 {
                let far = ExtentLocator::new((1 << 20) + entry, 1).expect("a locator");
                assert!(
                    pool.failed_writes.record(far),
                    "premise: a range far from the members takes entry {entry}"
                );
            }
        }
        let mut out = Vec::with_capacity(8);
        let token = submit(&mut volume, &control, &mut out);
        // Each fill goes on to its next extent while its command is at the device.
        let later = |index: u64| ExtentLocator::new((1 << 21) + index, 1).expect("a locator");
        for (index, (_, set)) in (0..).zip(&sets) {
            volume.next_extent(*set, later(index));
        }
        control.fault(token, Fault::Status(EIO));
        settle(&mut volume, &control);
        every_member_failed(&storage, &volume, &sets, &format!("premise: full {full}"));
        assert!(
            [0, 1]
                .map(later)
                .iter()
                .all(|next| !pool.failed_writes.take(*next)),
            "full {full}: no range on the extent that a member took behind the command"
        );
        let found = order.map(|index| {
            let member = &sets[index].0;
            let marks = pool.word(member.id().slot_index()) & WRITE_MARKS;
            (index, marks, recorded(&storage, member))
        });
        let (marks, range) = if full {
            (WRITE_MARKS, false)
        } else {
            (WRITE_FAILED, true)
        };
        assert_eq!(
            found,
            order.map(|index| (index, marks, range)),
            "full {full}: each member's slot word and the range on its own extent, the members' ranges taken in the order {order:?}"
        );
    }
}

/// A device failure sets `WRITE_FAILED` only on live members' slot words.
#[test]
fn a_failed_command_marks_its_live_member_and_leaves_a_stale_member_s_slot_unmarked() {
    for plant in ["generation", "incarnation"] {
        let storage = joined_storage(JOIN);
        let arena = arena_with(4, 8);
        let (mut volume, control, sets) = joined_pair(&storage, &arena);
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        let token = last_submitted(&control);
        stale_member(&mut volume, sets[0].1, plant);
        let stale = volume.report().stale;
        control.fault(token, Fault::Status(EIO));
        settle(&mut volume, &control);
        assert_eq!(
            volume.report().stale,
            stale + 1,
            "{plant}: premise: the planted member is stale"
        );
        assert_eq!(
            slot_refs(&storage, &sets[0].0),
            1,
            "{plant}: premise: the stale member's record keeps its right"
        );
        assert_eq!(
            [0, 1].map(|index| {
                let member = &sets[index].0;
                (marked(&storage, member), recorded(&storage, member))
            }),
            [(false, false), (true, false)],
            "{plant}"
        );
    }
}

#[test]
fn a_failed_terminal_under_a_token_the_volume_no_longer_maps_is_stale_and_marks_nothing() {
    for join in [0, JOIN] {
        let storage = joined_storage(join);
        let arena = arena_with(4, 8);
        let (mut volume, control) = attach(&storage, &arena, TICK);
        let (reservation, set) = write_set(&storage, &mut volume, 1);
        assert_eq!(segment(&mut volume, &arena, set, 0, 1), Ok(()));
        let mut out = Vec::with_capacity(8);
        poll(&mut volume, &mut out);
        let token = last_submitted(&control);
        let mapped = (volume.tokens.iter_mut().flatten())
            .find(|mapped| mapped.token == token)
            .expect("premise: the volume maps the write command's token");
        mapped.token = CommandToken::from_raw(token.raw() + (1 << 16));
        let stale = volume.report().stale;
        control.fault(token, Fault::Status(EIO));
        settle(&mut volume, &control);
        assert!(
            !marked(&storage, &reservation) && !recorded(&storage, &reservation),
            "join {join}: the stale terminal marks nothing"
        );
        assert_eq!(
            (
                volume.write_outstanding(set),
                slot_refs(&storage, &reservation)
            ),
            (Some(1), 1),
            "join {join}: the set keeps its command and its right"
        );
        assert_eq!(
            volume.report().stale,
            stale + 1,
            "join {join}: the terminal is counted stale"
        );
    }
}

fn panic_text(payload: Box<dyn std::any::Any + Send>) -> String {
    (payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned()))
    .or_else(|| payload.downcast_ref::<String>().cloned())
    .expect("a panic with a text")
}

/// The terminal of a failed command panics on a slot word that holds `RANGE_DROPPED` with no `WRITE_FAILED`, and
/// preserves the word and the set's write right. `service` then panics on the same word and poisons the pool gate.
#[test]
fn a_failed_terminal_over_a_lone_dropped_range_bit_keeps_the_word_and_the_right_and_service_poisons_the_gate()
 {
    const MALFORMED: &str = "a slot word with the dropped-range bit and no failed-write mark";
    let storage = joined_storage(0);
    let arena = arena_with(4, 8);
    let (mut volume, control) = attach(&storage, &arena, TICK);
    let (reservation, set) = write_set(&storage, &mut volume, 1);
    assert_eq!(segment(&mut volume, &arena, set, 0, 1), Ok(()));
    let mut out = Vec::with_capacity(8);
    poll(&mut volume, &mut out);
    let token = last_submitted(&control);
    let pool = storage.live_pool().expect("live");
    let slot = reservation.id().slot_index();
    drop(reservation);
    assert_eq!(
        (refs(pool.word(slot)), pool.word(slot) & WRITE_MARKS),
        (1, 0),
        "premise: the parked slot holds the set's write right and no write mark"
    );
    pool.edit_word(slot, |word| word | RANGE_DROPPED);
    let planted = pool.word(slot);
    control.fault(token, Fault::Status(EIO));
    control.tick(64);
    let ended = catch_unwind(AssertUnwindSafe(|| volume.poll_storage(0, &mut out)));
    assert_eq!(
        ended.err().map(panic_text).as_deref(),
        Some(MALFORMED),
        "the failed command's terminal panics on the word it would mark"
    );
    assert_eq!(
        pool.word(slot),
        planted,
        "the terminal leaves the word, its right and its incarnation as they stood"
    );
    let served = catch_unwind(AssertUnwindSafe(|| {
        storage.service(&mut WorkBudget::new(1 << 12)).map(|_| ())
    }));
    assert_eq!(
        served.err().map(panic_text).as_deref(),
        Some(MALFORMED),
        "service panics on the word"
    );
    assert!(
        matches!(pool.try_lock_quiet().err(), Some(GateError::Poisoned)),
        "the panic poisons the pool gate"
    );
}
